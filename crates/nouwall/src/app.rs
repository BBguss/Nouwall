//! The engine: one hidden controller window, one host window per monitor and a
//! message loop that wakes for window messages or the next frame deadline.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

use nouwall_core::fade::{duration as fade_time, SECONDS as FADE_SECONDS};
use nouwall_core::hardware::unchanged_monitors;
use nouwall_core::memory::MemoryGuard;
use nouwall_core::pause::{self, Coverage, PauseInputs};
use nouwall_core::sound::Sound;
use nouwall_core::site::Site;
use nouwall_core::span;
use nouwall_core::stats::{CpuLoad, Rate, Stats};
use nouwall_core::tier::effective_shader_fps;
use nouwall_core::timing::{Debounce, DeviceLoss, Recovery};
use nouwall_core::trial::{self, Trials};
use nouwall_core::update::Version;
use nouwall_core::{
    Codec, Config, ConfigError, Display, Entry, GeneralSettings, HardwareInfo, Kind, Library, Manifest, MonitorInfo, MonitorTarget,
    PauseReason, PowerSource, Profiles, Severity, TierReport,
};
use nouwall_core::{channels, i18n, session, tr};
use serde::Deserialize;
use serde_json::{json, Value};
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{RegisterPowerSettingNotification, POWERBROADCAST_SETTING};
use windows::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::{
    CancelWaitableTimer, CreateWaitableTimerExW, SetWaitableTimer, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use wry::WebContext;

use crate::render::gpu::GpuPool;
use crate::render::image::{self, ImageRenderer};
use crate::render::shader::{ShaderRenderer, Source};
use crate::render::solid::Solid;
use crate::render::sound::Listener;
use crate::render::video::{VideoPool, VideoRenderer};
use crate::render::web::WebRenderer;
use crate::render::{Health, RenderOptions, Renderer};
use crate::quit::{self, Steps};
use crate::settings::{self, SettingsWindow};
use crate::tray::{Tray, TrayAction};
use crate::usage::{self, LowMemory};
use crate::util::{hstring, lower_priority, Hwnd};
use crate::watch::{self, DesktopEvents, WindowEvents};
use crate::{autostart, builtin, commands, desktop, hotkeys, instance, media_info, paths, probe, stills, update};

mod fade;
mod features;
use fade::Leaving;
use features::Features;

/// A window that comes to the front or is minimized needs a moment to get there.
const WINDOW_DELAY: Duration = Duration::from_millis(100);
/// Up to here a frame could be late by a visible amount with a normal timeout.
const PRECISE_WAIT: Duration = Duration::from_millis(50);
/// How long Explorer and other programs get to show the desktop when we quit.
const REPAINT_LIMIT: Duration = Duration::from_secs(3);
const MEMORY_CHECK: Duration = Duration::from_secs(5);
const ORDER_PAUSE: Duration = Duration::from_secs(1);
/// How often to look whether a wallpaper that starts for the first time works.
const TRIAL_CHECK: Duration = Duration::from_secs(1);
/// Unfinished imports older than this are not running any more.
const LEFTOVER_AGE: Duration = Duration::from_secs(3600);
/// After sign-in the network needs a moment.
const UPDATE_DELAY: Duration = Duration::from_secs(60);
const UPDATE_INTERVAL: Duration = Duration::from_secs(24 * 3600);
const UPDATE_RETRY: Duration = Duration::from_secs(3600);
const WTS_SESSION_LOCK: usize = 0x7;
const WTS_SESSION_UNLOCK: usize = 0x8;

#[derive(Debug)]
enum ControllerEvent {
    Command(String),
    DisplayChanged,
    ExplorerRestarted,
    Locked(bool),
    DisplayOn(bool),
    PowerChanged,
}

thread_local! {
    static EVENTS: RefCell<Vec<ControllerEvent>> = const { RefCell::new(Vec::new()) };
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn push(ev: ControllerEvent) {
    EVENTS.with(|e| e.borrow_mut().push(ev));
}

unsafe extern "system" fn controller_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg != 0 && msg == TASKBAR_CREATED.with(|c| c.get()) {
        push(ControllerEvent::ExplorerRestarted);
        return LRESULT(0);
    }
    match msg {
        WM_COPYDATA => {
            let data = &*(l.0 as *const COPYDATASTRUCT);
            if data.dwData == instance::COPYDATA_TAG && !data.lpData.is_null() {
                let bytes = std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
                push(ControllerEvent::Command(String::from_utf8_lossy(bytes).into_owned()));
            }
            LRESULT(1)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            push(ControllerEvent::DisplayChanged);
            LRESULT(0)
        }
        WM_SETTINGCHANGE if w.0 == SPI_SETWORKAREA.0 as usize => {
            push(ControllerEvent::DisplayChanged);
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            match w.0 {
                WTS_SESSION_LOCK => push(ControllerEvent::Locked(true)),
                WTS_SESSION_UNLOCK => push(ControllerEvent::Locked(false)),
                _ => {}
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if w.0 == PBT_APMPOWERSTATUSCHANGE as usize {
                push(ControllerEvent::PowerChanged);
            }
            if w.0 == PBT_POWERSETTINGCHANGE as usize {
                let s = &*(l.0 as *const POWERBROADCAST_SETTING);
                if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                    push(ControllerEvent::DisplayOn(s.Data[0] != 0));
                }
            }
            LRESULT(1)
        }
        WM_ENDSESSION => {
            if session::ends(w.0) {
                push(ControllerEvent::Command("shutdown".into()));
            } else {
                // Nothing to undo: we do nothing yet when Windows only asks.
                log::info!("the sign-out was cancelled, going on");
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if let Some(c) = hotkeys::command(w.0) {
                push(ControllerEvent::Command(c.into()));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn create_controller() -> windows::core::Result<HWND> {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(controller_proc),
            hInstance: hinstance,
            lpszClassName: instance::CONTROLLER_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        // A hidden top-level window (not message-only) so broadcasts reach it.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            instance::CONTROLLER_CLASS,
            w!("nouwall controller"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance),
            None,
        )?;
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let _ = RegisterPowerSettingNotification(HANDLE(hwnd.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
        Ok(hwnd)
    }
}

struct Host {
    hwnd: HWND,
    monitor: MonitorInfo,
    wallpaper: Option<String>,
    renderer: Option<Box<dyn Renderer>>,
    paused: Option<Pause>,
    next: Option<Instant>,
    failure: Option<Failure>,
    /// What the renderer misses while it goes on.
    trouble: Option<String>,
    /// The wallpaper before this one, while it still shows.
    leaving: Option<Leaving>,
    /// Start the wallpaper again, although it is the same.
    restart: bool,
}

struct Pause {
    reason: PauseReason,
    /// Nobody can see the wallpaper.
    hidden: bool,
    since: Instant,
    /// The renderer gave back what it does not need for a while.
    resting: bool,
}

/// Why a window shows a plain colour instead of its wallpaper.
struct Failure {
    text: String,
    /// The graphics device was the problem, not the wallpaper.
    device: bool,
}

/// Why a renderer could not be made.
enum LoadError {
    /// The graphics device does not work right now; worth another try.
    Device(windows::core::Error),
    Wallpaper(String),
}

impl Host {
    fn new(desk: &desktop::Desktop, monitor: MonitorInfo) -> Option<Host> {
        match desktop::create_host(desk, &monitor) {
            Ok(hwnd) => Some(Host {
                hwnd,
                monitor,
                wallpaper: None,
                renderer: None,
                paused: None,
                next: None,
                failure: None,
                trouble: None,
                leaving: None,
                restart: false,
            }),
            Err(e) => {
                log::error!("host monitor {}: {e}", monitor.index);
                None
            }
        }
    }

    fn size(&self) -> (u32, u32) {
        (self.monitor.width, self.monitor.height)
    }

    fn hear(&mut self, sound: &Sound, now: Instant) {
        if let Some(r) = &mut self.renderer {
            r.set_sound(sound);
            // The renderer keeps to its frame rate by itself.
            self.next = Some(now);
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // Renderer first: it holds the swap chain / surface of this window.
        self.renderer = None;
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[derive(Deserialize)]
struct IpcRequest {
    id: u64,
    cmd: String,
    #[serde(default)]
    args: Value,
}

/// Work that ran on another thread, handed back to the engine loop.
enum Done {
    /// How far a file job is, for the settings page.
    Progress(Value),
    /// What to do with the result, on the engine loop.
    Then(Box<dyn FnOnce(&mut App) + Send>),
    /// The version of the latest release on GitHub.
    Latest(Result<Version, String>),
    /// Videos with the information that was missing, and the codecs Windows has
    /// no decoder for.
    Videos { entries: Vec<Entry>, missing: Option<Vec<Codec>> },
}

impl Done {
    fn then<T: Send + 'static>(finish: impl FnOnce(&mut App, T) + Send + 'static, result: T) -> Self {
        Done::Then(Box::new(move |app| finish(app, result)))
    }
}

pub struct App {
    controller: HWND,
    timer: HANDLE,
    desktop: Option<desktop::Desktop>,
    hosts: Vec<Host>,
    /// One window covers all monitors.
    spanned: bool,
    hw: HardwareInfo,
    profiles: Profiles,
    report: TierReport,
    config: Config,
    /// What `config.toml` held when it was last read or written.
    config_base: Config,
    config_mtime: Option<SystemTime>,
    /// Why `config.toml` is not in use right now, for the settings window.
    config_error: Option<String>,
    library: Library,
    entries: Vec<Entry>,
    /// Videos whose information was read, or could not be read.
    videos_read: BTreeSet<String>,
    codecs_read: bool,
    gpus: GpuPool,
    videos: VideoPool,
    memory: MemoryGuard,
    low_memory: LowMemory,
    /// Listens while a visible shader reacts to sound.
    listener: Option<Listener>,
    /// What `low_memory` said at the last check.
    memory_low: bool,
    next_memory_check: Instant,
    device_loss: DeviceLoss,
    /// Which wallpapers are known to work, and which ended nouwall.
    trials: Arc<Trials>,
    /// When to start wallpapers again that stopped with the graphics device.
    retry_at: Option<Instant>,
    web_ctx: Rc<RefCell<WebContext>>,
    settings: Option<SettingsWindow>,
    ipc: Rc<RefCell<Vec<String>>>,
    done: (mpsc::Sender<Done>, mpsc::Receiver<Done>),
    features: Features,
    /// Latest release, once the check (off by default) got an answer.
    latest: Option<Version>,
    next_update_check: Instant,
    tray: Option<Tray>,
    user_paused: bool,
    locked: bool,
    display_off: bool,
    display_changed: Debounce,
    power: PowerSource,
    quit: bool,
    /// Windows is signing out or shutting down.
    ending: bool,
    wakeups: Rate,
    cpu: CpuLoad,
    windows: WindowEvents,
    /// Only since Windows 11 24H2, where our windows have neighbours.
    desktop_events: Option<DesktopEvents>,
    /// Not before this do we put our windows in order again.
    next_order: Instant,
    /// Efficiency mode is on.
    efficient: bool,
    /// How often `periodic` runs right now.
    tick: Duration,
    next_tick: Instant,
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn config_problem(e: &ConfigError) -> String {
    tr!("Your last working settings stay active. {e}", "Pengaturan terakhir yang benar tetap dipakai. {e}")
}

impl App {
    pub fn new() -> Result<Self, String> {
        let controller = create_controller().map_err(|e| format!("controller window: {e}"))?;
        let timer = unsafe {
            CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)
                .or_else(|_| CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS.0))
                .map_err(|e| format!("timer: {e}"))?
        };
        let hw = probe::probe();
        let profiles = commands::load_profiles();
        let modified = mtime(&paths::config_file());
        let loaded = commands::config_file().load();
        // A file that could not be read is tried again on the next check.
        let mut config_mtime = if matches!(loaded, Err(ConfigError::Read(_))) { None } else { modified };
        commands::apply_language(loaded.as_ref().unwrap_or(&Config::default()));
        let (mut config, config_error) = match loaded {
            Ok(c) => (c, None),
            Err(e) => {
                log::error!("{e}; starting with defaults");
                (Config::default(), Some(config_problem(&e)))
            }
        };
        let mut config_base = config.clone();
        let library = commands::library();
        library.clean_up(LEFTOVER_AGE);
        autostart::repair();
        let changed = builtin::install(&library, &mut config) | config.bind_monitors(&hw.monitors);
        // Never write over a file that could not be read.
        if changed && config_error.is_none() {
            if let Ok(now) = commands::save_changes(&config_base, &config) {
                (config_base, config) = (now.clone(), now);
                config_mtime = mtime(&paths::config_file());
            }
        }
        let report = commands::tier_report(&hw, &profiles, &config);
        log::info!(
            "GPU {} ({:?}, {} MB), tier {} [{}], {} monitor",
            hw.gpu.name,
            hw.gpu.kind,
            hw.gpu.dedicated_vram_mb,
            report.tier.label(),
            report.reasons.join("; "),
            hw.monitors.len()
        );
        let _ = std::fs::create_dir_all(paths::webview_dir());
        let web_ctx = Rc::new(RefCell::new(WebContext::new(Some(paths::webview_dir()))));
        let power = hw.power;
        let mut app = Self {
            controller,
            timer,
            desktop: None,
            hosts: Vec::new(),
            spanned: false,
            hw,
            profiles,
            report,
            config,
            config_base,
            config_mtime,
            config_error,
            library,
            entries: Vec::new(),
            videos_read: BTreeSet::new(),
            codecs_read: false,
            gpus: GpuPool::default(),
            videos: VideoPool::default(),
            memory: MemoryGuard::default(),
            low_memory: LowMemory::new(),
            listener: None,
            memory_low: false,
            next_memory_check: Instant::now(),
            device_loss: DeviceLoss::default(),
            trials: Arc::new(Trials::open(paths::trial_file(), |e| log::warn!("{e}"))),
            retry_at: None,
            web_ctx,
            settings: None,
            ipc: Rc::new(RefCell::new(Vec::new())),
            done: mpsc::channel(),
            features: Features::load(),
            latest: None,
            next_update_check: Instant::now() + UPDATE_DELAY,
            tray: None,
            user_paused: false,
            locked: false,
            display_off: false,
            display_changed: Debounce::new(Duration::from_millis(400)),
            power,
            quit: false,
            ending: false,
            wakeups: Rate::new(Instant::now()),
            cpu: CpuLoad::default(),
            windows: WindowEvents::new(),
            desktop_events: None,
            next_order: Instant::now(),
            efficient: false,
            tick: Duration::from_secs(1),
            next_tick: Instant::now(),
        };
        if !app.windows.is_complete() {
            log::warn!("Windows does not report changes of other windows, checking more often");
        }
        app.rescan_library();
        app.apply_rules();
        // The wallpaper first: right after signing in the tray can take a while.
        app.attach();
        app.tray = match Tray::new(&app.entries, app.current_all(), false, autostart::is_enabled()) {
            Ok(t) => Some(t),
            Err(e) => {
                log::error!("tray: {e}");
                None
            }
        };
        Ok(app)
    }

    fn current_all(&self) -> Option<&str> {
        self.features.wallpaper(0).or_else(|| commands::primary_wallpaper(&self.config, &self.hw.monitors))
    }

    fn rescan_library(&mut self) {
        let (entries, errors) = self.library.scan();
        for e in errors {
            log::warn!("library: {e}");
        }
        self.features.read_shaders(&entries);
        self.trials.keep(|id| entries.iter().any(|e| e.id == id));
        self.entries = entries;
        self.read_videos();
    }

    /// Look up in the background what is not known yet about the videos. Without
    /// one in the library, Media Foundation is not even loaded.
    fn read_videos(&mut self) {
        let videos = || self.entries.iter().filter(|e| e.manifest.kind == Kind::Video);
        let mut unknown: Vec<Entry> =
            videos().filter(|e| e.manifest.video.is_none() && !self.videos_read.contains(&e.id)).cloned().collect();
        let codecs = !self.codecs_read && videos().next().is_some();
        if unknown.is_empty() && !codecs {
            return;
        }
        self.codecs_read |= codecs;
        self.videos_read.extend(unknown.iter().map(|e| e.id.clone()));
        let (library, trials, system) = (self.library.clone(), self.trials.clone(), self.system());
        let started = self.in_background("video info", move || {
            lower_priority();
            let missing = codecs.then(media_info::missing_decoders);
            for e in &mut unknown {
                if trials.read(&e.id, &trial::version(e, &system)) {
                    commands::refresh_video_meta(&library, e);
                    trials.read_done(&e.id);
                }
            }
            Done::Videos { entries: unknown, missing }
        });
        if let Err(e) = started {
            log::warn!("video info: {e}");
        }
    }

    fn refresh_tray(&self) {
        if let Some(t) = &self.tray {
            t.update(&self.entries, self.current_all(), self.user_paused, autostart::is_enabled());
        }
    }

    /// What gets a window of its own: every monitor, or all of them together.
    fn areas(&self) -> Vec<MonitorInfo> {
        let all = self.config.general.span.then(|| span::canvas(&self.hw.monitors)).flatten();
        all.map_or_else(|| self.hw.monitors.clone(), |canvas| vec![canvas])
    }

    /// The window that covers a monitor.
    fn host_of(&self, monitor: usize) -> Option<&Host> {
        self.hosts.iter().find(|h| self.spanned || h.monitor.index == monitor)
    }

    fn is_spanned(&self) -> bool {
        self.config.general.span && self.hw.monitors.len() > 1
    }

    /// Start or stop to cover all monitors with one window after a change of the
    /// settings.
    fn follow_span(&mut self) {
        if self.spanned != self.is_spanned() {
            self.place_hosts();
        }
    }

    /// Find the desktop and (re)create every host.
    fn attach(&mut self) {
        self.hosts.clear();
        self.desktop = desktop::find();
        let Some(desk) = self.desktop else {
            log::warn!("desktop (Progman/WorkerW) not found yet, retrying");
            return;
        };
        log::info!("desktop layout {:?}", desk.layout);
        self.desktop_events = (desk.layout == desktop::Layout::Raised).then(|| DesktopEvents::new(desk.parent)).flatten();
        self.spanned = self.is_spanned();
        for area in self.areas() {
            self.hosts.extend(Host::new(&desk, area));
        }
        self.load_wallpapers(true);
    }

    /// Follow a change of the monitor layout. Wallpapers on monitors that kept
    /// their size go on without a restart.
    fn sync_hosts(&mut self) {
        let before = self.hw.monitors.clone();
        self.reprobe(false);
        if self.hw.monitors.is_empty() {
            // Every display is asleep or being switched: another event follows.
            self.hw.monitors = before;
            return;
        }
        if self.hw.monitors != before {
            log::info!("monitors changed: {} connected", self.hw.monitors.len());
        }
        self.place_hosts();
    }

    /// Make the windows fit the monitors and the settings. The ones that still fit
    /// go on.
    fn place_hosts(&mut self) {
        let Some(desk) = self.desktop.filter(|d| d.is_alive()) else { return self.attach() };
        self.hosts.iter_mut().for_each(Host::finish_change);
        self.spanned = self.is_spanned();
        let areas = self.areas();
        let shown: Vec<MonitorInfo> = self.hosts.iter().map(|h| h.monitor.clone()).collect();
        let mut old: Vec<Option<Host>> = std::mem::take(&mut self.hosts).into_iter().map(Some).collect();
        let kept = unchanged_monitors(&shown, &areas);
        for (m, same) in areas.into_iter().zip(kept) {
            let host = same.and_then(|i| old[i].take()).filter(|h| desktop::place_host(&desk, h.hwnd, &m).is_ok());
            match host {
                Some(mut h) => {
                    h.monitor = m;
                    self.hosts.push(h);
                }
                None => self.hosts.extend(Host::new(&desk, m)),
            }
        }
        drop(old);
        self.load_wallpapers(false);
        self.update_renderers();
    }

    /// Hand the current settings to the running wallpapers.
    fn update_renderers(&mut self) {
        for i in 0..self.hosts.len() {
            let host = &self.hosts[i];
            let entry = host.wallpaper.as_ref().and_then(|id| self.entries.iter().find(|e| e.id == *id));
            let opts = self.options(&host.monitor, entry.map(|e| &e.manifest));
            let host = &mut self.hosts[i];
            if let Some(r) = host.renderer.as_mut() {
                r.update(&opts);
                host.next = Some(Instant::now());
            }
        }
    }

    fn options(&self, m: &MonitorInfo, wallpaper: Option<&Manifest>) -> RenderOptions {
        let g = &self.config.general;
        let display = wallpaper.map(|w| w.display.sanitized()).unwrap_or_default();
        RenderOptions {
            fps: effective_shader_fps(&self.report, g.fps_cap.min(m.refresh_hz.max(1)), self.power, g.battery_saver),
            // An explicit resolution replaces the tier's default render scale;
            // the governor may still lower it when frames run late.
            render_scale: self.memory.scale()
                * display
                    .resolution
                    .map_or(self.report.budget.render_scale, |r| (r as f32 / m.height.max(1) as f32).clamp(0.25, 1.0)),
            auto_downgrade: g.auto_downgrade,
            mute: g.mute || self.features.muted(m.index),
            volume: g.volume,
            monitor_x: m.x,
            monitor_y: m.y,
            save_memory: self.memory_low,
            adjust: wallpaper.map(|w| w.adjust.sanitized().for_kind(w.kind)).unwrap_or_default(),
            fade: fade_time(FADE_SECONDS, g.crossfade, self.report.tier, self.power),
        }
    }

    /// What may change how wallpapers work besides their files.
    fn system(&self) -> String {
        format!("{} {} {}", self.hw.gpu.name, self.hw.gpu.driver, self.hw.os_build)
    }

    fn make_renderer(&mut self, idx: usize, id: &str) -> Result<Box<dyn Renderer>, LoadError> {
        let hwnd = self.hosts[idx].hwnd;
        let size = self.hosts[idx].size();
        let entry = self.library.get(id).map_err(|e| LoadError::Wallpaper(e.to_string()))?;
        let path = match entry.entry_path() {
            Ok(p) => p,
            Err(_) if entry.manifest.is_remote() => PathBuf::new(),
            Err(e) => return Err(LoadError::Wallpaper(e.to_string())),
        };
        if !self.trials.start(id, &trial::version(&entry, &self.system())) {
            return Err(LoadError::Wallpaper(tr!(
                "nouwall ended while it was starting, so it stays off. \"Try again\" in the settings, or applying it again, starts it",
                "nouwall berhenti saat wallpaper ini dimulai, jadi tidak dimulai lagi. \"Coba lagi\" di pengaturan, atau memasangnya lagi, akan memulainya"
            )));
        }
        let display = entry.manifest.display.sanitized();
        let opts = self.options(&self.hosts[idx].monitor, Some(&entry.manifest));
        let device = &self.hosts[idx].monitor.device;
        let renderer: Box<dyn Renderer> = match entry.manifest.kind {
            Kind::Shader => {
                let shader = commands::Shader::read(&entry).map_err(LoadError::Wallpaper)?;
                let (channels, problems) = channels::resolve(&entry.dir, &entry.manifest.channels);
                problems.iter().for_each(|p| log::warn!("{id}: {p}"));
                let source = Source { shader: shader.full(), params: shader.params, channels };
                let gpu = self.gpus.get(device).map_err(LoadError::Device)?;
                let mut r = ShaderRenderer::new(&gpu, hwnd, size, source, opts).map_err(LoadError::Device)?;
                r.set_params(&entry.manifest.values);
                Box::new(r)
            }
            Kind::Video => {
                let gpu = self.gpus.get(device).map_err(LoadError::Device)?;
                let stream = self.videos.open(&gpu, &path, entry.manifest.video.as_ref());
                Box::new(VideoRenderer::new(stream, hwnd, size, &entry.manifest, opts).map_err(LoadError::Device)?)
            }
            Kind::Image => {
                let source = match entry.manifest.slideshow.clone() {
                    Some(show) => {
                        let chosen = self.config.slideshow_folders.get(id).map(PathBuf::from);
                        image::Source::Folder(image::Folder { show, dir: entry.dir.clone(), chosen, seed: commands::unix_now() })
                    }
                    None => image::Source::File(path),
                };
                let gpu = self.gpus.get(device).map_err(LoadError::Device)?;
                Box::new(ImageRenderer::new(&gpu, hwnd, size, source, &entry.manifest, opts).map_err(LoadError::Device)?)
            }
            Kind::Web => {
                let site = (!entry.manifest.is_remote()).then(|| Site::new(id, &entry.dir));
                let url = site.as_ref().map_or_else(|| entry.manifest.entry.clone(), |s| s.address(&entry.manifest.entry));
                Box::new(WebRenderer::new(&self.web_ctx, Hwnd(hwnd), size, &url, site, display.zoom, opts).map_err(LoadError::Wallpaper)?)
            }
        };
        log::info!("monitor {}: {} ({})", idx, entry.manifest.title, entry.manifest.kind.label());
        Ok(renderer)
    }

    /// The wallpaper does not work. A new version of the one that still shows is
    /// dropped, anything else is replaced by a plain colour.
    fn failed(&mut self, idx: usize, text: String) {
        if let Some(id) = &self.hosts[idx].wallpaper {
            self.trials.gave_up(id);
        }
        match self.hosts[idx].go_back() {
            Some(id) => {
                log::warn!("{id}: the new version does not work: {text}");
                self.features.keep_error(id, text);
            }
            None => self.show_failure(idx, text, false),
        }
    }

    /// Show a plain colour instead of a wallpaper that does not work.
    fn show_failure(&mut self, idx: usize, text: String, device: bool) {
        let host = &mut self.hosts[idx];
        log::error!("monitor {idx}: cannot show {}: {text}", host.wallpaper.as_deref().unwrap_or("-"));
        host.renderer = None;
        host.renderer = Some(Box::new(Solid::new(host.hwnd, tr!("error: {text}", "galat: {text}"))));
        host.next = None;
        host.failure = Some(Failure { text, device });
    }

    /// Replace renderers that cannot go on. When the graphics device or the
    /// browser was lost their wallpapers start again a little later.
    fn check_health(&mut self) {
        let hang = self.gpus.take_lost();
        let mut stopped = Vec::new();
        let (mut failed, mut crash) = (false, false);
        for i in 0..self.hosts.len() {
            let host = &mut self.hosts[i];
            let trouble = host.renderer.as_ref().and_then(|r| r.problem());
            failed |= host.trouble != trouble;
            host.trouble = trouble;
            match self.hosts[i].renderer.as_ref().map_or(Health::Ok, |r| r.health()) {
                Health::Ok => {}
                h @ (Health::DeviceLost | Health::Crashed) => {
                    crash |= h == Health::Crashed;
                    self.hosts[i].renderer = None;
                    self.hosts[i].leaving = None;
                    self.hosts[i].next = None;
                    stopped.push(i);
                }
                Health::Failed(e) => {
                    self.failed(i, e);
                    failed = true;
                }
            }
        }
        if !stopped.is_empty() || hang.is_some() {
            failed |= self.device_lost(&stopped, crash || hang.unwrap_or(false));
        }
        if failed {
            self.push_state();
        }
    }

    /// Tell what became of the wallpapers that started for the first time.
    fn settle_trials(&self) {
        let now = Instant::now();
        for id in self.trials.trying() {
            let hosts: Vec<&Host> = self.hosts.iter().filter(|h| h.wallpaper.as_ref() == Some(&id)).collect();
            if hosts.iter().any(|h| h.failure.is_none() && h.renderer.as_ref().is_some_and(|r| r.started(now))) {
                self.trials.works(&id);
            } else if hosts.iter().all(|h| h.failure.is_some() || h.trouble.is_some()) {
                // Another wallpaper took its place, or it cannot be shown, or not yet.
                self.trials.gave_up(&id);
            }
        }
    }

    /// Plan the next attempt. Returns true when there will not be one.
    fn device_lost(&mut self, stopped: &[usize], hang: bool) -> bool {
        match self.device_loss.lost(Instant::now(), hang) {
            Recovery::RetryAt(t) => {
                self.retry_at = Some(t);
                false
            }
            Recovery::GiveUp => {
                for i in stopped {
                    let text = tr!("it keeps stopping, so it was not started again", "terus berhenti, jadi tidak dimulai lagi");
                    self.show_failure(*i, text, true);
                }
                true
            }
        }
    }

    /// The device may work again after the screen or the session came back.
    fn retry_failed_devices(&mut self) {
        let mut again = false;
        for h in self.hosts.iter_mut().filter(|h| h.failure.as_ref().is_some_and(|f| f.device)) {
            h.renderer = None;
            again = true;
        }
        if again {
            self.device_loss.reset();
            self.load_wallpapers(false);
        }
    }

    /// How long the change to the wallpaper of a monitor takes.
    fn fade_time(&self, monitor: usize) -> Duration {
        // A paused wallpaper does not move, so it does not fade either.
        if self.hosts.iter().any(|h| h.monitor.index == monitor && h.paused.is_some()) {
            return Duration::ZERO;
        }
        let seconds = self.features.showing(monitor).map_or(FADE_SECONDS, |s| self.config.fade_seconds(&s.source));
        fade_time(seconds, self.config.general.crossfade, self.report.tier, self.power)
    }

    /// Start the configured wallpaper on every host whose assignment changed
    /// (or on all of them with `force`).
    fn load_wallpapers(&mut self, force: bool) {
        self.decide();
        for i in 0..self.hosts.len() {
            let want = self.features.wallpaper(self.hosts[i].monitor.index).map(str::to_string);
            let same = want == self.hosts[i].wallpaper;
            if !force && same && !self.hosts[i].restart && self.hosts[i].renderer.is_some() {
                continue;
            }
            let total = if same { Duration::ZERO } else { self.fade_time(self.hosts[i].monitor.index) };
            let host = &mut self.hosts[i];
            (host.failure, host.restart) = (None, false);
            // Two wallpapers at a time only when somebody can see it.
            let overlap = !self.memory_low && !host.paused.as_ref().is_some_and(|p| p.hidden);
            // Swap chains, WebView2 and GDI do not mix well in one window, so
            // every renderer gets a fresh one.
            if let Some(desk) = self.desktop {
                match desktop::create_host(&desk, &host.monitor) {
                    Ok(hwnd) => host.change_window(hwnd, overlap, total),
                    Err(e) => {
                        log::error!("host monitor {}: {e}", host.monitor.index);
                        host.renderer = None;
                    }
                }
            }
            let made = match &want {
                Some(id) => self.make_renderer(i, id),
                None => Ok(Box::new(Solid::new(self.hosts[i].hwnd, tr!("no wallpaper", "tidak ada wallpaper"))) as Box<dyn Renderer>),
            };
            let host = &mut self.hosts[i];
            host.wallpaper = want;
            host.paused = None;
            host.next = Some(Instant::now());
            match made {
                Ok(r) => host.renderer = Some(r),
                Err(LoadError::Wallpaper(e)) => self.failed(i, e),
                Err(LoadError::Device(e)) => {
                    log::error!("monitor {i}: graphics device: {e}");
                    host.next = None;
                    self.device_lost(&[i], false);
                }
            }
        }
        self.note_used();
        self.update_pause();
        self.watch_shaders();
    }

    fn update_pause(&mut self) {
        let g = self.config.general.clone();
        let windows = if g.pause_on_fullscreen || g.pause_on_maximized { desktop::app_windows() } else { Vec::new() };
        let covers: Vec<Coverage> = self.hw.monitors.iter().map(|m| pause::coverage(m, &windows)).collect();
        let now = Instant::now();
        let mut rested = false;
        let mut states = Vec::with_capacity(self.hosts.len());
        for host in self.hosts.iter_mut() {
            let inputs = PauseInputs {
                coverage: match self.spanned {
                    true => span::coverage(&covers),
                    false => pause::coverage(&host.monitor, &windows),
                },
                fullscreen_somewhere: covers.contains(&Coverage::Fullscreen),
                power: Some(self.power),
                session_locked: self.locked,
                display_off: self.display_off,
                user_paused: self.user_paused,
                app: self.features.showing(host.monitor.index).is_some_and(|s| s.paused_by.is_some()),
                memory_low: self.memory_low,
            };
            let reason = pause::decide(&inputs, &g);
            states.push((inputs, reason));
            let hidden = inputs.is_hidden();
            if reason.map(|r| (r, hidden)) != host.paused.as_ref().map(|p| (p.reason, p.hidden)) {
                log::info!("monitor {} pause: {:?}", host.monitor.index, reason);
                let before = host.paused.take();
                host.paused = reason.map(|reason| match before {
                    Some(p) => Pause { reason, hidden, ..p },
                    None => Pause { reason, hidden, since: now, resting: false },
                });
                if hidden {
                    host.finish_change();
                }
                if let Some(r) = host.renderer.as_mut() {
                    r.set_hidden(hidden);
                    r.set_paused(reason.is_some());
                }
                host.next = Some(now);
            }
            if let (Some(p), Some(r)) = (&mut host.paused, host.renderer.as_mut()) {
                if !p.resting && now - p.since >= pause::rest_after(&inputs) {
                    (p.resting, rested) = (true, true);
                    r.rest();
                    host.next = Some(now);
                }
            }
        }
        if rested && self.hosts.iter().all(|h| h.paused.as_ref().is_some_and(|p| p.resting)) {
            self.gpus.iter().for_each(|g| g.trim());
        }
        self.tick = pause::check_every(&states, self.windows.is_complete());
        if !self.trials.trying().is_empty() {
            self.tick = self.tick.min(TRIAL_CHECK);
        }
        self.next_tick = self.next_tick.min(now + self.tick);
        self.update_efficiency();
    }

    /// Be modest while there is nothing to see of us.
    fn update_efficiency(&mut self) {
        let idle = !self.hosts.is_empty() && self.hosts.iter().all(|h| h.paused.is_some());
        let on = idle && self.settings.is_none() && !self.features.busy();
        if on != self.efficient {
            self.efficient = on;
            watch::set_efficient(on);
        }
    }

    fn reprobe(&mut self, full: bool) {
        if full {
            self.hw = probe::probe();
            // Somebody may have installed a decoder.
            self.codecs_read = false;
            self.read_videos();
        } else {
            self.hw.monitors = probe::monitors();
        }
        self.config.bind_monitors(&self.hw.monitors);
        self.report = commands::tier_report(&self.hw, &self.profiles, &self.config);
    }

    fn periodic(&mut self) {
        // Power source: shader fps depends on it.
        let (power, percent) = probe::power_status();
        self.hw.battery_percent = percent;
        if power != self.power {
            log::info!("power: {:?} -> {:?}", self.power, power);
            self.power = power;
            self.hw.power = power;
            self.update_renderers();
        }
        self.gpus.tidy(Instant::now());
        self.check_health();
        self.settle_trials();
        if self.desktop.is_none() || self.hosts.is_empty() {
            self.attach();
        } else if self.desktop.is_some_and(|d| !d.is_alive()) {
            log::warn!("desktop window gone, attaching again");
            self.attach();
        }
        self.keep_order();
        // Config edited by hand or by `nouwallctl`.
        if mtime(&paths::config_file()) != self.config_mtime {
            self.reload_config();
        }
        self.check_memory();
        self.features_tick();
        self.update_pause();
        self.check_for_update();
    }

    /// Follow Explorer when it changes the order of the windows on the desktop.
    fn keep_order(&mut self) {
        let now = Instant::now();
        if now >= self.next_order && self.desktop.is_some_and(|d| d.repair_order()) {
            log::info!("the desktop was in another order, wallpapers put back below the icons");
            // Never argue with another program without a break.
            self.next_order = now + ORDER_PAUSE;
        }
    }

    /// Use less before Windows has to move memory to the disk.
    fn check_memory(&mut self) {
        let now = Instant::now();
        if now < self.next_memory_check {
            return;
        }
        self.next_memory_check = now + MEMORY_CHECK;
        self.cpu.sample(now, usage::processor_time(), std::thread::available_parallelism().map_or(1, Into::into));
        let (low, scale) = (self.low_memory.is_low(), self.memory.scale());
        let rescaled = self.memory.check(now, self.gpus.iter().filter_map(|g| g.memory()));
        if !rescaled && low == self.memory_low {
            return;
        }
        log::info!("memory: main memory low {} -> {low}, render scale x{scale} -> x{}", self.memory_low, self.memory.scale());
        if low || self.memory.scale() < scale {
            self.gpus.iter().for_each(|g| g.trim());
        }
        self.memory_low = low;
        self.update_renderers();
    }

    fn check_for_update(&mut self) {
        let now = Instant::now();
        if !self.config.general.check_updates || now < self.next_update_check {
            return;
        }
        self.next_update_check = now + UPDATE_INTERVAL;
        if let Err(e) = self.in_background("update", || Done::Latest(update::latest())) {
            log::warn!("update check: {e}");
        }
    }

    /// Take over `config.toml` after it changed on disk. When it cannot be used
    /// the current settings stay active and the settings window says why.
    fn reload_config(&mut self) {
        let modified = mtime(&paths::config_file());
        let file = commands::config_file();
        if !file.exists() {
            // Some editors replace the file by deleting it first.
            self.config_mtime = modified;
            return;
        }
        match file.load() {
            Ok(c) => (self.config_base, self.config) = (c.clone(), c),
            // Probably still open in the editor: try again on the next check.
            Err(e @ ConfigError::Read(_)) => return log::warn!("{e}"),
            Err(e) => {
                log::error!("{e}; keeping the current settings");
                self.config_mtime = modified;
                self.config_error = Some(config_problem(&e));
                self.push_state();
                return;
            }
        }
        self.config_mtime = modified;
        self.config_error = None;
        self.config.bind_monitors(&self.hw.monitors);
        commands::apply_language(&self.config);
        self.report = commands::tier_report(&self.hw, &self.profiles, &self.config);
        self.rescan_library();
        self.apply_rules();
        self.follow_span();
        self.load_wallpapers(false);
        self.update_renderers();
        self.refresh_tray();
        self.push_state();
    }

    fn save_config(&mut self) {
        self.config_error = None;
        self.config_mtime = mtime(&paths::config_file());
        match commands::save_changes(&self.config_base, &self.config) {
            Ok(now) if now == self.config => {
                self.config_base = now;
                self.config_mtime = mtime(&paths::config_file());
            }
            Ok(now) => {
                log::info!("config.toml was changed at the same time, both changes are kept");
                (self.config_base, self.config) = (now.clone(), now);
                // The next check takes over what is new in it.
                (self.config_mtime, self.next_tick) = (None, Instant::now());
            }
            Err(e) => {
                log::error!("save config: {e}");
                self.config_error = Some(tr!("The settings could not be saved: {e}", "Pengaturan gagal disimpan: {e}"));
            }
        }
    }

    fn set_user_paused(&mut self, paused: bool) {
        self.user_paused = paused;
        self.update_pause();
        self.refresh_tray();
        self.push_state();
    }

    fn apply(&mut self, id: &str, target: MonitorTarget, force: bool) -> Result<Value, String> {
        let entry = self.library.get(id).map_err(|e| e.to_string())?;
        let warnings = commands::warnings(&entry, &self.hw, &self.report, &target);
        let serious = warnings.iter().any(|w| w.severity >= Severity::Warn);
        if serious && !force && !self.config.general.suppress_warnings {
            return Ok(json!({ "applied": false, "warnings": warnings }));
        }
        commands::assign(&mut self.config, &self.hw, target.clone(), id);
        self.picked(&target);
        self.save_config();
        self.try_again(id);
        self.load_wallpapers(false);
        self.refresh_tray();
        Ok(json!({ "applied": true, "warnings": warnings }))
    }

    fn open_settings(&mut self) {
        if let Some(s) = &self.settings {
            s.focus();
            return;
        }
        match SettingsWindow::open(&self.web_ctx, self.ipc.clone(), self.light_page()) {
            Ok(s) => self.settings = Some(s),
            Err(e) => log::error!("settings window: {e}"),
        }
        self.update_efficiency();
    }

    fn open_path(&self, path: &Path) {
        let _ = std::fs::create_dir_all(path);
        unsafe {
            ShellExecuteW(None, w!("open"), &hstring(&path.to_string_lossy()), None, None, SW_SHOWNORMAL);
        }
    }

    fn state(&self) -> Value {
        let target = MonitorTarget::ALL;
        let library: Vec<Value> = self
            .entries
            .iter()
            .map(|e| {
                let mut entry = self.features.describe(e);
                let basics = json!({
                    "id": e.id,
                    "title": e.manifest.title,
                    "kind": e.manifest.kind,
                    "entry": e.manifest.entry,
                    "display": e.manifest.display,
                    "author": e.manifest.author,
                    "description": e.manifest.description,
                    "video": e.manifest.video,
                    "shader_cost": e.manifest.shader_cost,
                    "held": self.trials.is_held(&e.id),
                    "remote": e.manifest.is_remote(),
                    "warnings": commands::warnings(e, &self.hw, &self.report, &target),
                });
                if let (Value::Object(all), Value::Object(basics)) = (&mut entry, basics) {
                    all.extend(basics);
                }
                entry
            })
            .collect();
        let monitors: Vec<Value> = self
            .hw
            .monitors
            .iter()
            .map(|m| {
                let host = self.host_of(m.index);
                let shown = host.map_or(m.index, |h| h.monitor.index);
                json!({
                    "index": m.index,
                    "device": m.device,
                    "x": m.x,
                    "y": m.y,
                    "width": m.width,
                    "height": m.height,
                    "refresh_hz": m.refresh_hz,
                    "primary": m.primary,
                    "wallpaper": self.features.wallpaper(shown).or_else(|| self.config.wallpaper_for(m, &self.hw.monitors)),
                    "showing": self.features.showing(shown),
                    "status": host.and_then(|h| h.renderer.as_ref()).map(|r| r.status()).unwrap_or_default(),
                    "paused": host.and_then(|h| h.paused.as_ref()).map(|p| p.reason),
                })
            })
            .collect();
        let latest = self.latest.filter(|_| self.config.general.check_updates).map(|v| {
            let newer = Version::parse(env!("CARGO_PKG_VERSION")).is_some_and(|current| v > current);
            json!({ "version": v.to_string(), "newer": newer, "url": v.release_page() })
        });
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "latest": latest,
            "lang": i18n::current(),
            "hardware": self.hw,
            "tier": self.report,
            "monitors": monitors,
            "library": library,
            "config": self.config,
            "autostart": autostart::is_enabled(),
            "paused": self.user_paused,
            "attached": self.desktop.is_some(),
            "problems": self.problems(),
            "still": stills::can_restore(),
            "page": self.page_state(),
            "paths": { "library": paths::library_dir(), "log": paths::log_file(), "config": paths::config_file() },
        })
    }

    /// What the engine measures about itself.
    pub fn stats(&self) -> Stats {
        let mut s = Stats {
            wakeups_per_second: self.wakeups.per_second(Instant::now()),
            cpu_percent: self.cpu.percent(),
            ..Default::default()
        };
        for g in self.gpus.iter() {
            let memory = g.memory().unwrap_or_default();
            s.video_memory += memory.used;
            s.video_memory_budget += memory.budget;
            s.cpu_copies += g.uploads();
        }
        s.frames = self.hosts.iter().filter_map(|h| h.renderer.as_ref()?.stats(h.monitor.index)).collect();
        usage::measure(&mut s);
        s
    }

    /// What the user should know about; the settings window shows each once.
    fn problems(&self) -> Vec<String> {
        let failures = self.hosts.iter().filter_map(|h| {
            let text = h.failure.as_ref().map(|f| &f.text).or(h.trouble.as_ref())?;
            let id = h.wallpaper.as_deref().unwrap_or_default();
            let title = self.entries.iter().find(|e| e.id == id).map_or(id, |e| e.manifest.title.as_str());
            Some(format!("{title}: {text}"))
        });
        self.config_error.iter().cloned().chain(failures).chain(self.feature_problems()).collect()
    }

    fn push_state(&self) {
        if self.settings.is_some() {
            self.emit("state", &self.state());
        }
    }

    fn handle_ipc(&mut self, raw: &str) {
        let req: IpcRequest = match serde_json::from_str(raw) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("ipc: {e}");
                return;
            }
        };
        if let Some(started) = self.start_work(req.id, &req.cmd, &req.args) {
            if let Err(e) = started {
                self.reply(req.id, Err(e));
            }
            return;
        }
        let result = self.ipc_command(&req.cmd, &req.args);
        self.reply(req.id, result);
        if Self::changes_state(&req.cmd) {
            self.push_state();
        }
    }

    fn reply(&self, id: u64, result: Result<Value, String>) {
        let (ok, payload) = match result {
            Ok(v) => (true, v),
            Err(e) => (false, json!(e)),
        };
        if let Some(s) = &self.settings {
            s.send(&format!("window.__nouwall && window.__nouwall.resolve({id}, {ok}, {payload})"));
        }
    }

    /// Hands a result to `finish` from any thread.
    fn reporter(&self) -> impl Fn(Done) + Send + 'static {
        let done = self.done.0.clone();
        let controller = Hwnd(self.controller);
        move |result| {
            let controller = &controller;
            let _ = done.send(result);
            unsafe {
                // Any message wakes the loop.
                let _ = PostMessageW(Some(controller.0), WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Run something slow away from the engine loop, so wallpapers keep moving.
    /// `finish` gets the result.
    fn in_background(&self, name: &str, work: impl FnOnce() -> Done + Send + 'static) -> Result<(), String> {
        let report = self.reporter();
        let run = move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let done = work();
            unsafe {
                CoUninitialize();
            }
            report(done);
        };
        std::thread::Builder::new().name(name.into()).spawn(run).map(|_| ()).map_err(|e| e.to_string())
    }

    fn finish(&mut self, done: Done) {
        match done {
            Done::Progress(p) => self.emit("progress", &p),
            Done::Then(finish) => finish(self),
            Done::Latest(Ok(version)) => {
                log::info!("latest release: {version}");
                self.latest = Some(version);
                self.push_state();
            }
            Done::Videos { entries, missing } => {
                for new in entries {
                    if let Some(e) = self.entries.iter_mut().find(|e| e.id == new.id) {
                        e.manifest.video = e.manifest.video.take().or(new.manifest.video);
                    }
                }
                if let Some(m) = missing {
                    self.hw.missing_decoders = m;
                }
                self.push_state();
            }
            Done::Latest(Err(e)) => {
                log::warn!("update check: {e}");
                self.next_update_check = Instant::now() + UPDATE_RETRY;
            }
        }
    }

    fn parse_target(args: &Value) -> MonitorTarget {
        match args.get("monitor") {
            Some(Value::Number(n)) => MonitorTarget::Index(n.as_u64().unwrap_or(0) as usize),
            _ => MonitorTarget::ALL,
        }
    }

    fn parent_hwnd(&self) -> Option<Hwnd> {
        self.settings.as_ref().map(|s| Hwnd(s.hwnd()))
    }

    fn ipc_command(&mut self, cmd: &str, args: &Value) -> Result<Value, String> {
        let str_arg = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        match cmd {
            "state" => {
                let mut state = self.state();
                state["open"] = json!(self.features.place.take());
                if let Some(s) = &self.settings {
                    s.listens.set(true);
                }
                Ok(state)
            }
            "apply" => {
                let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
                self.apply(&str_arg("id"), Self::parse_target(args), force)
            }
            "import_url" => {
                let entry = commands::import_url(&self.library, &str_arg("url"), &str_arg("title"))?;
                self.after_import(entry)
            }
            "settings" => {
                let general: GeneralSettings =
                    serde_json::from_value(args.get("general").cloned().unwrap_or_default()).map_err(|e| e.to_string())?;
                if general.check_updates && !self.config.general.check_updates {
                    self.next_update_check = Instant::now();
                }
                if general.autostart != autostart::is_enabled() {
                    autostart::set(general.autostart)?;
                }
                self.config.general = general;
                commands::apply_language(&self.config);
                self.report = commands::tier_report(&self.hw, &self.profiles, &self.config);
                self.save_config();
                self.follow_span();
                self.update_renderers();
                self.update_pause();
                self.refresh_tray();
                Ok(Value::Null)
            }
            "pause" => {
                let paused = args.get("paused").and_then(Value::as_bool).unwrap_or(!self.user_paused);
                self.set_user_paused(paused);
                Ok(json!(paused))
            }
            "rescan" => {
                self.profiles = commands::load_profiles();
                self.reprobe(true);
                self.rescan_library();
                self.sync_hosts();
                Ok(Value::Null)
            }
            "open_library" => {
                self.open_path(&paths::library_dir());
                Ok(Value::Null)
            }
            "open_log" => {
                unsafe {
                    ShellExecuteW(None, w!("open"), &hstring(&paths::log_file().to_string_lossy()), None, None, SW_SHOWNORMAL);
                }
                Ok(Value::Null)
            }
            "open_url" => {
                let url = str_arg("url");
                if url.starts_with("https://") {
                    unsafe {
                        ShellExecuteW(None, w!("open"), &hstring(&url), None, None, SW_SHOWNORMAL);
                    }
                }
                Ok(Value::Null)
            }
            "quit" => {
                self.quit = true;
                Ok(Value::Null)
            }
            other => {
                let done = self.feature_command(other, args);
                done.unwrap_or_else(|| Err(tr!("unknown command: {other}", "perintah tidak dikenal: {other}")))
            }
        }
    }

    fn after_import(&mut self, entry: Entry) -> Result<Value, String> {
        log::info!("import {} ({})", entry.id, entry.manifest.kind.label());
        let warnings = commands::warnings(&entry, &self.hw, &self.report, &MonitorTarget::ALL);
        self.rescan_library();
        self.refresh_tray();
        Ok(json!({ "id": entry.id, "title": entry.manifest.title, "warnings": warnings }))
    }

    fn handle_command(&mut self, cmd: &str) {
        log::info!("command: {cmd}");
        let mut parts = cmd.split_whitespace();
        match parts.next().unwrap_or("") {
            "settings" => self.open_place(cmd.split_once(' ').map_or("", |(_, place)| place)),
            "pause" => self.set_user_paused(true),
            "resume" => self.set_user_paused(false),
            "toggle" => self.set_user_paused(!self.user_paused),
            "reload" => self.reload_config(),
            "quit" => self.quit = true,
            "shutdown" => (self.quit, self.ending) = (true, true),
            other => {
                if !self.feature_control(other, parts.next()) {
                    log::warn!("unknown command: {other}");
                }
            }
        }
    }

    fn handle_tray(&mut self, action: TrayAction) {
        match action {
            TrayAction::OpenSettings => self.open_settings(),
            TrayAction::TogglePause => self.set_user_paused(!self.user_paused),
            TrayAction::Apply(id) => match self.apply(&id, MonitorTarget::ALL, false) {
                Ok(v) if v["applied"] == json!(false) => {
                    // Needs confirmation: open the settings window with the warning dialog.
                    self.open_settings();
                    self.emit("confirm", &json!({ "id": id, "monitor": "all", "warnings": v["warnings"] }));
                }
                Ok(_) => self.push_state(),
                Err(e) => log::error!("apply {id}: {e}"),
            },
            TrayAction::ToggleAutostart => {
                if let Err(e) = autostart::set(!autostart::is_enabled()) {
                    log::error!("autostart: {e}");
                }
                self.config.general.autostart = autostart::is_enabled();
                self.save_config();
                self.refresh_tray();
                self.push_state();
            }
            TrayAction::OpenLibrary => self.open_path(&paths::library_dir()),
            TrayAction::Quit => self.quit = true,
        }
    }

    fn drain_events(&mut self) {
        for ev in EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut())) {
            match ev {
                ControllerEvent::Command(c) => self.handle_command(&c),
                // One change sends a burst of these; act when it is over.
                ControllerEvent::DisplayChanged => self.display_changed.trigger(Instant::now()),
                ControllerEvent::ExplorerRestarted => {
                    log::info!("Explorer restarted, attaching again");
                    self.attach();
                }
                ControllerEvent::PowerChanged => self.next_tick = Instant::now(),
                ControllerEvent::Locked(l) => {
                    self.locked = l;
                    self.update_pause();
                    if !l {
                        self.retry_failed_devices();
                    }
                }
                ControllerEvent::DisplayOn(on) => {
                    self.display_off = !on;
                    self.update_pause();
                    if on {
                        self.retry_failed_devices();
                    }
                }
            }
        }
        if self.windows.take_changed() {
            self.next_tick = self.next_tick.min(Instant::now() + WINDOW_DELAY);
        }
        for ev in settings::take_events() {
            match ev {
                settings::WindowEvent::Resized => {
                    if let Some(s) = &self.settings {
                        s.fit();
                    }
                }
                // Windows is not done yet when it says so.
                settings::WindowEvent::Moved => self.next_tick = self.next_tick.min(Instant::now() + WINDOW_DELAY),
                settings::WindowEvent::Closed => {
                    self.settings = None;
                    log::info!("settings window closed");
                    self.update_efficiency();
                }
                settings::WindowEvent::Dragging(over) => self.emit("drag", &json!(over)),
                settings::WindowEvent::Dropped(files) => {
                    self.emit("drag", &json!(false));
                    self.import_dropped(files);
                }
            }
        }
        let pending: Vec<String> = std::mem::take(&mut *self.ipc.borrow_mut());
        for raw in pending {
            self.handle_ipc(&raw);
        }
        while let Ok(done) = self.done.1.try_recv() {
            self.finish(done);
        }
        let actions = self.tray.as_ref().map(|t| t.poll()).unwrap_or_default();
        for a in actions {
            self.handle_tray(a);
        }
    }

    /// Hand the sound the computer plays to the shaders that react to it.
    fn listen(&mut self, now: Instant) {
        let on = self.config.general.sound_reaction;
        let mut shaders: Vec<&mut Host> =
            self.hosts.iter_mut().filter(|h| on && h.renderer.as_ref().is_some_and(|r| r.wants_sound())).collect();
        if shaders.is_empty() {
            if self.listener.take().is_some() {
                log::info!("no longer listening");
                // What was heard last does not stay on the screen.
                for h in self.hosts.iter_mut() {
                    h.hear(&Sound::default(), now);
                }
            }
            return;
        }
        let g = &self.config.general;
        let fps = effective_shader_fps(&self.report, g.fps_cap, self.power, g.battery_saver).max(1);
        if let Some(sound) = self.listener.get_or_insert_with(|| Listener::new(now)).poll(now, Duration::from_secs(1) / fps) {
            shaders.iter_mut().for_each(|h| h.hear(sound, now));
        }
    }

    fn render_due(&mut self, now: Instant) {
        if self.retry_at.is_some_and(|t| t <= now) {
            self.retry_at = None;
            self.load_wallpapers(false);
        }
        self.listen(now);
        let mut trouble = false;
        for host in self.hosts.iter_mut() {
            if let (Some(next), Some(r)) = (host.next, host.renderer.as_mut()) {
                if next <= now {
                    host.next = r.frame(now);
                    trouble |= r.health() != Health::Ok;
                }
            }
            host.fade(now);
        }
        if trouble {
            self.check_health();
        }
    }

    fn next_deadline(&self) -> Instant {
        let others = self.retry_at.into_iter().chain(self.display_changed.due());
        let others = others.chain(self.listener.as_ref().map(Listener::next));
        let leaving = self.hosts.iter().filter_map(|h| h.leaving.as_ref()).map(Leaving::deadline);
        self.hosts.iter().filter_map(|h| h.next).chain(leaving).chain(others).fold(self.next_tick, Instant::min)
    }

    fn wait_until(&self, deadline: Instant) {
        let now = Instant::now();
        if deadline <= now {
            return;
        }
        let wait = deadline - now;
        // Negative = relative time in 100 ns units.
        let due = -((wait.as_nanos() / 100) as i64).max(1);
        unsafe {
            // The precise timer costs power, so only frames use it.
            if wait <= PRECISE_WAIT && SetWaitableTimer(self.timer, &due, 0, None, None, false).is_ok() {
                let woken = MsgWaitForMultipleObjectsEx(Some(&[self.timer]), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                if woken != WAIT_OBJECT_0 {
                    let _ = CancelWaitableTimer(self.timer);
                }
            } else {
                // Rounded up, so the loop does not come back a moment too early.
                let ms = wait.as_millis().min(u128::from(INFINITE - 2)) as u32 + 1;
                MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
    }

    fn pump(&mut self) {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    self.quit = true;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    /// Everything of the app is gone when this returns, except the process.
    pub fn run(mut self) -> Steps {
        if self.config.assignments.is_empty() || self.entries.is_empty() {
            self.open_settings();
        }
        while !self.quit {
            self.wait_until(self.next_deadline());
            self.wakeups.hit(Instant::now());
            self.pump();
            self.drain_events();
            if self.quit {
                break;
            }
            let now = Instant::now();
            if self.display_changed.take(now) {
                self.sync_hosts();
                self.push_state();
            }
            if now >= self.next_tick {
                // Set first: `periodic` may want to come back sooner.
                self.next_tick = now + Duration::from_secs(60);
                self.periodic();
            }
            self.render_due(Instant::now());
        }
        self.trials.close();
        let mut steps = Steps::begin();
        // From here on a new nouwall waits for the end of this one instead of
        // sending it commands.
        unsafe {
            let _ = DestroyWindow(self.controller);
        }
        self.settings = None;
        steps.done("settings window closed");
        self.hosts.iter_mut().for_each(Host::finish_change);
        // There is no time for this when Windows signs out.
        let keep = self.config.general.still_on_quit && !self.ending;
        let saved = keep && stills::save(|what| steps.done(what)).inspect_err(|e| log::warn!("still: {e}")).is_ok();
        steps.done(if saved { "frame kept as Windows wallpaper" } else { "no frame kept" });
        self.hosts.clear();
        steps.done("wallpapers closed");
        self.tray = None;
        steps.done("tray icon removed");
        // The desktop goes away with the session.
        if !saved && !self.ending {
            desktop::redraw(self.desktop);
            steps.done(match quit::within(REPAINT_LIMIT, stills::set_again) {
                Some(true) => "desktop shows its picture again",
                Some(false) => "desktop paints itself again",
                None => "desktop paints itself again, another program did not answer in time",
            });
        }
        steps
    }
}
