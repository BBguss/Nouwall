//! Video wallpapers through the Media Foundation Media Engine in frame-server
//! mode: the engine decodes on the shared graphics device, and every monitor
//! copies each new frame into the surface of its window, placed according to the
//! wallpaper's display settings (fit, zoom, pan). The surface may be smaller
//! than the monitor (`Display::resolution`); DXGI stretches it to the window.
//! Changed colours take a pass of their own (`super::colours`).
//!
//! Monitors on the same graphics card that show the same file share one decoder
//! (`Stream`).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nouwall_core::policy::missing_decoder;
use nouwall_core::stats::{FrameMeter, FrameStats};
use nouwall_core::timing::VideoPacer;
use nouwall_core::playback::{Playback, Trim};
use nouwall_core::{tr, Adjust, Codec, Display, Kind, Manifest, VideoMeta};
use windows::core::{implement, Error, Interface, Result, BSTR, HRESULT};
use windows::Win32::Foundation::{E_FAIL, HWND, RECT, S_OK};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VT_CLSID;

use super::colours::Colours;
use super::gpu::{Gpu, Surface, Target, FORMAT};
use super::{Health, RenderOptions, Renderer};
use crate::media_info;

/// How often to look while the file is opened.
const LOAD_POLL: Duration = Duration::from_millis(15);
/// Go on without the exact position when finding it takes this long.
const SEEK_LIMIT: Duration = Duration::from_secs(3);

/// Written by threads of the engine.
#[derive(Default)]
struct Signals {
    /// Last MF_MEDIA_ENGINE_ERR code (0 = none).
    error: AtomicU32,
    hresult: AtomicI32,
    loaded: AtomicBool,
    seeked: AtomicBool,
}

#[implement(IMFMediaEngineNotify)]
struct Notify {
    signals: Arc<Signals>,
}

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> Result<()> {
        match MF_MEDIA_ENGINE_EVENT(event as i32) {
            MF_MEDIA_ENGINE_EVENT_ERROR => {
                self.signals.hresult.store(param2 as i32, Ordering::Relaxed);
                self.signals.error.store(param1 as u32, Ordering::Release);
            }
            MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => self.signals.loaded.store(true, Ordering::Release),
            MF_MEDIA_ENGINE_EVENT_SEEKED => self.signals.seeked.store(true, Ordering::Release),
            _ => {}
        }
        Ok(())
    }
}

/// An open video file with its decoder.
struct Engine {
    engine: IMFMediaEngine,
    /// The sound track that is switched off.
    silenced: Cell<Option<u32>>,
    _manager: IMFDXGIDeviceManager,
    signals: Arc<Signals>,
}

impl Engine {
    fn open(gpu: &Gpu, path: &Path) -> Result<Self> {
        media_info::startup();
        let missing = || Error::from_hresult(E_FAIL);
        unsafe {
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.ok_or_else(missing)?;
            manager.ResetDevice(gpu.device(), token)?;

            let signals = Arc::new(Signals::default());
            let notify: IMFMediaEngineNotify = Notify { signals: signals.clone() }.into();
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.ok_or_else(missing)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, FORMAT.0 as u32)?;

            let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            // From here on Drop shuts the engine down when something fails.
            let e = Self { engine: factory.CreateInstance(0, &attrs)?, silenced: Cell::new(None), _manager: manager, signals };
            e.engine.SetLoop(true)?;
            e.engine.SetAutoPlay(false)?;
            e.engine.SetMuted(true)?;
            e.engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;
            Ok(e)
        }
    }

    /// Play the sound track of the file or leave it out. Muting alone keeps an
    /// audio stream open and decodes what nobody hears.
    fn select_sound(&self, on: bool) -> Result<()> {
        if on == self.silenced.get().is_none() {
            return Ok(());
        }
        let engine: IMFMediaEngineEx = self.engine.cast()?;
        // SAFETY: plain calls on a live engine whose file is open.
        unsafe {
            if let Some(track) = self.silenced.take() {
                engine.SetStreamSelection(track, true)?;
                return engine.ApplyStreamSelections();
            }
            for i in 0..engine.GetNumberOfStreams()? {
                if is_audio(&engine.GetStreamAttribute(i, &MF_MT_MAJOR_TYPE)?) && engine.GetStreamSelection(i)?.as_bool() {
                    engine.SetStreamSelection(i, false)?;
                    self.silenced.set(Some(i));
                    return engine.ApplyStreamSelections();
                }
            }
        }
        Ok(())
    }

    /// Time stamp of a frame that has not been shown yet.
    fn new_frame(&self) -> Option<i64> {
        let mut time = 0;
        // The wrapper in the windows crate cannot tell S_FALSE (no new frame)
        // from S_OK, so call the method directly.
        // SAFETY: the interface is alive and `time` outlives the call.
        let hr = unsafe { (Interface::vtable(&self.engine).OnVideoStreamTick)(self.engine.as_raw(), &mut time) };
        (hr == S_OK && time >= 0).then_some(time)
    }

    fn size(&self) -> Option<(u32, u32)> {
        let (mut w, mut h) = (0, 0);
        unsafe { self.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)) }.ok()?;
        (w > 0 && h > 0).then_some((w, h))
    }

    fn position(&self) -> f64 {
        let p = unsafe { self.engine.GetCurrentTime() };
        if p.is_finite() { p.max(0.0) } else { 0.0 }
    }

    /// Whether it plays what the user cut off.
    fn cut_off(&self, trim: &Trim, pacer: &VideoPacer, speed: f64) -> bool {
        let frame = pacer.period().as_secs_f64() * speed;
        trim.wants_restart(self.position(), frame) && !unsafe { self.engine.IsSeeking() }.as_bool()
    }

    /// The file is open: decide where to begin. False for the very beginning.
    fn starts_later(&self, playback: &Playback, position: &mut f64) -> bool {
        let trim = playback.trim(unsafe { self.engine.GetDuration() });
        if trim.wants_restart(*position, 0.0) {
            *position = trim.start;
        }
        *position > 0.0
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // The engine keeps the callback until it is told to stop.
        unsafe {
            let _ = self.engine.Shutdown();
        }
    }
}

/// Whether the major type of a stream is audio.
fn is_audio(major: &PROPVARIANT) -> bool {
    // SAFETY: the type says which member of the union is set.
    unsafe {
        let v = &major.Anonymous.Anonymous;
        v.vt == VT_CLSID && v.Anonymous.puuid.as_ref().is_some_and(|id| *id == MFMediaType_Audio)
    }
}

fn error_name(code: u32) -> String {
    match code {
        1 => tr!("aborted", "dibatalkan"),
        2 => tr!("network", "jaringan"),
        3 => tr!("decode failed", "gagal decode"),
        4 => tr!("format not supported", "format tidak didukung"),
        5 => tr!("encrypted", "terenkripsi"),
        _ => tr!("unknown", "tidak diketahui"),
    }
}

/// What a monitor needs from the decoder. The largest wish of all counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Wish {
    /// Nothing: the picture on the screen is enough.
    Rest,
    /// Paused, but ready to go on at once.
    Hold,
    /// Paused, but there is no picture yet: run silently until the next frame.
    Picture,
    Play,
}

enum Stage {
    Loading,
    Seeking { until: Instant },
    Running,
}

struct State {
    engine: Option<Engine>,
    stage: Stage,
    playing: bool,
    /// Where to go on when the file is opened again, in seconds.
    position: f64,
    pacer: VideoPacer,
    playback: Playback,
    /// What `playback` means for this file, once its length is known.
    trim: Trim,
    next: Instant,
    /// Counts frames; 0 means that this decoder has not delivered any.
    frame: u64,
    size: (u32, u32),
    views: Vec<(usize, Wish)>,
    next_view: usize,
    sound: (bool, f64),
    failed: Option<String>,
}

/// One video file with its decoder, shown on one or more monitors.
pub struct Stream {
    gpu: Rc<Gpu>,
    path: PathBuf,
    codec: Option<Codec>,
    fps: u32,
    state: RefCell<State>,
}

impl Stream {
    fn new(gpu: &Rc<Gpu>, path: &Path, meta: Option<&VideoMeta>) -> Self {
        let fps = meta.map_or(0, |m| m.fps);
        let state = State {
            engine: None,
            stage: Stage::Loading,
            playing: false,
            position: 0.0,
            pacer: VideoPacer::new(fps),
            playback: Playback::default(),
            trim: Playback::default().trim(f64::NAN),
            next: Instant::now(),
            frame: 0,
            size: (0, 0),
            views: Vec::new(),
            next_view: 0,
            sound: (true, 0.0),
            failed: None,
        };
        Self { gpu: gpu.clone(), path: path.into(), codec: meta.and_then(|m| m.codec), fps, state: RefCell::new(state) }
    }

    fn join(&self) -> usize {
        let mut s = self.state.borrow_mut();
        s.next_view += 1;
        s.next_view
    }

    /// Tell what monitor `view` needs, or that it is gone.
    fn want(&self, view: usize, wish: Option<Wish>) {
        let mut s = self.state.borrow_mut();
        s.views.retain(|(v, _)| *v != view);
        s.views.extend(wish.map(|w| (view, w)));
        self.settle(&mut s);
    }

    fn set_sound(&self, mute: bool, volume: f32) {
        let mut s = self.state.borrow_mut();
        s.sound = (mute, f64::from(volume.clamp(0.0, 1.0)));
        self.settle(&mut s);
    }

    /// Speed and the part to play. Takes effect at once, on every monitor.
    fn set_playback(&self, playback: Playback) {
        let mut s = self.state.borrow_mut();
        if s.playback != playback {
            s.playback = playback;
            self.settle(&mut s);
        }
    }

    /// Make the decoder do what the monitors need.
    fn settle(&self, s: &mut State) {
        let wish = s.views.iter().map(|(_, w)| *w).max().unwrap_or(Wish::Rest);
        if wish == Wish::Rest {
            if let Some(e) = s.engine.take() {
                if matches!(s.stage, Stage::Running) {
                    s.position = e.position();
                }
                log::debug!("video decoder released at {:.1} s", s.position);
            }
            (s.playing, s.frame) = (false, 0);
            return;
        }
        if s.failed.is_some() {
            return;
        }
        if s.engine.is_none() {
            match self.gpu.check(Engine::open(&self.gpu, &self.path)) {
                Ok(e) => s.engine = Some(e),
                Err(e) => {
                    s.failed = Some(e.to_string());
                    return;
                }
            }
            (s.stage, s.playing, s.frame) = (Stage::Loading, false, 0);
            s.pacer = VideoPacer::new(self.fps);
            s.next = Instant::now() + LOAD_POLL;
        }
        let Some(e) = &s.engine else { return };
        if !matches!(s.stage, Stage::Running) {
            return;
        }
        let play = wish >= Wish::Picture;
        if let Err(e) = e.select_sound(!s.sound.0 && s.sound.1 > 0.0) {
            log::warn!("video sound: {e}");
        }
        // SAFETY: plain calls on a live engine.
        unsafe {
            let _ = e.engine.SetMuted(s.sound.0 || wish != Wish::Play);
            let _ = e.engine.SetVolume(s.sound.1);
            s.trim = s.playback.trim(e.engine.GetDuration());
            let speed = s.playback.speed();
            if e.engine.GetPlaybackRate() != speed {
                if let Err(e) = e.engine.SetPlaybackRate(speed) {
                    log::warn!("video speed: {e}");
                }
            }
            s.pacer.set_rate(speed);
            if play != s.playing {
                let changed = if play { e.engine.Play() } else { e.engine.Pause() };
                if let Err(e) = changed {
                    log::warn!("video: {e}");
                }
            }
        }
        if play && !s.playing {
            s.next = Instant::now();
        }
        s.playing = play;
    }

    /// Look for a new frame when it is time. Returns when to look again.
    fn poll(&self, now: Instant) -> Option<Instant> {
        let mut s = self.state.borrow_mut();
        let s = &mut *s;
        let e = s.engine.as_ref()?;
        let code = e.signals.error.load(Ordering::Acquire);
        if code != 0 && s.failed.is_none() {
            let hr = HRESULT(e.signals.hresult.load(Ordering::Relaxed));
            s.failed = Some(self.explain(code, hr));
        }
        if s.failed.is_some() {
            return None;
        }
        if now < s.next {
            return Some(s.next);
        }
        match s.stage {
            Stage::Loading if !e.signals.loaded.load(Ordering::Acquire) => {
                s.next = now + LOAD_POLL;
            }
            Stage::Loading if e.starts_later(&s.playback, &mut s.position) && unsafe { e.engine.SetCurrentTime(s.position) }.is_ok() => {
                s.stage = Stage::Seeking { until: now + SEEK_LIMIT };
                s.next = now + LOAD_POLL;
            }
            Stage::Seeking { until } if now < until && !e.signals.seeked.load(Ordering::Acquire) => {
                s.next = now + LOAD_POLL;
            }
            Stage::Loading | Stage::Seeking { .. } => {
                s.stage = Stage::Running;
                self.settle(s);
            }
            Stage::Running if !s.playing => return None,
            Stage::Running if e.cut_off(&s.trim, &s.pacer, s.playback.speed()) => {
                // The last picture stays until the first one of the part is there.
                if let Err(e) = unsafe { e.engine.SetCurrentTime(s.trim.start) } {
                    log::warn!("video loop: {e}");
                    s.trim.whole = true;
                }
                s.next = now + LOAD_POLL;
            }
            Stage::Running => match (e.new_frame(), e.size()) {
                (Some(time), Some(size)) => {
                    s.frame += 1;
                    s.size = size;
                    s.next = s.pacer.hit(now, time);
                }
                _ => s.next = s.pacer.miss(now),
            },
        }
        Some(s.next)
    }

    /// Copy the current frame into a texture.
    fn copy(&self, texture: &ID3D11Texture2D, target: &Target, display: &Display, monitor: (u32, u32)) -> Result<()> {
        let s = self.state.borrow();
        let Some(e) = &s.engine else { return Err(E_FAIL.into()) };
        let place = display.place(s.size, monitor);
        // Bars (contain, zoom out, centre) must be black, not last frame's pixels.
        if place.is_none_or(|p| !p.dst.is_full()) {
            self.gpu.clear(target);
        }
        if let Some(p) = place {
            let (w, h) = (target.size.0 as f32, target.size.1 as f32);
            let src = MFVideoNormalizedRect { left: p.src.left, top: p.src.top, right: p.src.right, bottom: p.src.bottom };
            let dst = RECT {
                left: (p.dst.left * w).round() as i32,
                top: (p.dst.top * h).round() as i32,
                right: (p.dst.right * w).round() as i32,
                bottom: (p.dst.bottom * h).round() as i32,
            };
            let border = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
            self.gpu.check(unsafe { e.engine.TransferVideoFrame(texture, Some(&src), &dst, Some(&border)) })?;
        }
        Ok(())
    }

    /// Text for the user about an error of the engine.
    fn explain(&self, code: u32, hr: HRESULT) -> String {
        // A lost device shows up here first when only video is running.
        let _ = self.gpu.check::<()>(Err(hr.into()));
        let unknown_format = code == MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED.0 as u32 || hr == MF_E_TOPO_CODEC_NOT_FOUND;
        match self.codec {
            Some(c) if unknown_format && media_info::missing_decoders().contains(&c) => missing_decoder(c),
            _ => tr!(
                "the video cannot be played: {} (0x{:08x})",
                "video tidak bisa diputar: {} (0x{:08x})",
                error_name(code),
                hr.0 as u32
            ),
        }
    }

    fn health(&self) -> Health {
        match &self.state.borrow().failed {
            _ if self.gpu.is_lost() => Health::DeviceLost,
            Some(e) => Health::Failed(e.clone()),
            None => Health::Ok,
        }
    }
}

/// The videos that are open.
#[derive(Default)]
pub struct VideoPool {
    streams: Vec<Weak<Stream>>,
}

impl VideoPool {
    /// The stream for a file, shared with monitors that show it already.
    pub fn open(&mut self, gpu: &Rc<Gpu>, path: &Path, meta: Option<&VideoMeta>) -> Rc<Stream> {
        self.streams.retain(|s| s.strong_count() > 0);
        let same = |s: &Rc<Stream>| Rc::ptr_eq(&s.gpu, gpu) && s.path == path && s.health() == Health::Ok;
        if let Some(s) = self.streams.iter().filter_map(Weak::upgrade).find(same) {
            return s;
        }
        let stream = Rc::new(Stream::new(gpu, path, meta));
        self.streams.push(Rc::downgrade(&stream));
        stream
    }
}

/// A video on one monitor.
pub struct VideoRenderer {
    surface: Surface,
    stream: Rc<Stream>,
    view: usize,
    /// Window (monitor) size; placement is computed against it.
    size: (u32, u32),
    display: Display,
    adjust: Adjust,
    /// Only for a video whose colours were changed.
    colours: Option<Colours>,
    /// This graphics card cannot change them.
    no_colours: bool,
    /// Frame of the stream that is on the screen.
    shown: u64,
    /// The picture on the screen does not fit the settings any more, or there is none.
    stale: bool,
    paused: bool,
    resting: bool,
    meter: FrameMeter,
}

impl VideoRenderer {
    pub fn new(stream: Rc<Stream>, hwnd: HWND, size: (u32, u32), manifest: &Manifest, opts: RenderOptions) -> Result<Self> {
        let display = manifest.display.sanitized();
        stream.set_playback(manifest.playback);
        let surface = Surface::new(&stream.gpu, hwnd, display.render_size(size))?;
        let view = stream.join();
        stream.set_sound(opts.mute, opts.volume);
        let v = Self {
            surface,
            stream,
            view,
            size,
            display,
            adjust: opts.adjust,
            colours: None,
            no_colours: false,
            shown: 0,
            stale: true,
            paused: false,
            resting: false,
            meter: FrameMeter::default(),
        };
        v.settle();
        Ok(v)
    }

    fn settle(&self) {
        let wish = match (self.paused, self.stale, self.resting) {
            (false, ..) => Wish::Play,
            (true, true, _) => Wish::Picture,
            (true, false, false) => Wish::Hold,
            (true, false, true) => Wish::Rest,
        };
        self.stream.want(self.view, Some(wish));
    }

    /// Show the current frame of the stream.
    fn draw(&mut self) -> Result<()> {
        let gpu = &self.stream.gpu;
        if !self.no_colours {
            Colours::fit(&mut self.colours, gpu, self.surface.size(), self.adjust);
        }
        if let Some(c) = &self.colours {
            let (texture, target) = c.scene();
            self.stream.copy(texture.pixels(), target, &self.display, self.size)?;
            match c.finish(gpu, &self.surface, self.adjust) {
                Ok(()) => return self.surface.present(),
                Err(e) => {
                    log::warn!("the video keeps its own colours: {e}");
                    (self.colours, self.no_colours) = (None, true);
                }
            }
        }
        self.stream.copy(self.surface.texture()?, &self.surface.target()?, &self.display, self.size)?;
        self.surface.present()
    }

    /// The surface or the placement changed: show the picture again.
    fn redraw(&mut self) {
        if let Err(e) = self.surface.resize(self.display.render_size(self.size)) {
            log::warn!("video resize: {e}");
        }
        self.stale = true;
        self.settle();
    }
}

impl Renderer for VideoRenderer {
    fn kind(&self) -> Option<Kind> {
        Some(Kind::Video)
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
        self.redraw();
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.resting &= paused;
        self.meter.rest();
        self.settle();
    }

    fn rest(&mut self) {
        self.resting = self.paused;
        if !self.stale {
            self.colours = None;
        }
        self.settle();
    }

    fn frame(&mut self, now: Instant) -> Option<Instant> {
        if self.paused && !self.stale {
            return None;
        }
        let next = self.stream.poll(now);
        let (frame, period) = {
            let s = self.stream.state.borrow();
            (s.frame, s.pacer.period())
        };
        if frame != 0 && (self.stale || frame != self.shown) {
            self.shown = frame;
            let started = Instant::now();
            match self.draw() {
                Ok(()) => {
                    self.meter.work(started.elapsed());
                    self.meter.frame(now, period);
                    self.stale = false;
                }
                Err(e) => log::warn!("video frame: {e}"),
            }
            if self.paused && !self.stale {
                if self.resting {
                    self.colours = None;
                }
                self.settle();
                return None;
            }
        }
        next
    }

    fn show_again(&self) {
        let _ = self.surface.present();
    }

    fn status(&self) -> String {
        if let Health::Failed(e) = self.stream.health() {
            tr!("error: {e}", "galat: {e}")
        } else if self.paused {
            tr!("paused", "dijeda")
        } else if !self.ready() {
            tr!("loading", "memuat")
        } else {
            let (w, h) = self.surface.size();
            tr!("playing ({} frames, render {w}x{h})", "diputar ({} frame, render {w}x{h})", self.meter.count())
        }
    }

    fn set_display(&mut self, display: &Display, _opts: &RenderOptions) {
        self.display = display.sanitized();
        self.redraw();
    }

    fn set_manifest(&mut self, manifest: &Manifest) {
        self.stream.set_playback(manifest.playback);
    }

    fn update(&mut self, opts: &RenderOptions) {
        self.stream.set_sound(opts.mute, opts.volume);
        if self.adjust != opts.adjust {
            self.adjust = opts.adjust;
            self.stale = true;
            self.settle();
        }
    }

    fn health(&self) -> Health {
        self.stream.health()
    }

    fn stats(&self, monitor: usize) -> Option<FrameStats> {
        Some(self.meter.stats(monitor, self.surface.size(), Instant::now()))
    }

    fn released(&self) -> bool {
        self.resting
    }

    fn colour_pass(&self) -> bool {
        self.colours.is_some()
    }

    fn ready(&self) -> bool {
        self.meter.count() != 0
    }
}

impl Drop for VideoRenderer {
    fn drop(&mut self) {
        self.stream.want(self.view, None);
    }
}
