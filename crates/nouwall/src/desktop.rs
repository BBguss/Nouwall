//! Attaching windows behind the desktop icons.
//!
//! Sending the undocumented message 0x052C to Progman makes Explorer create a
//! WorkerW window between the wallpaper and the icon layer. Before Windows 11
//! 24H2 that WorkerW is a top-level window right after the one holding
//! `SHELLDLL_DefView`; on 24H2 and later both are children of Progman, and our
//! window must become a layered child of Progman between them. Which window goes
//! where is decided in `nouwall_core::layers`.

use std::sync::OnceLock;

use nouwall_core::layers::{self, Layer, Place};
use nouwall_core::pause::AppWindow;
use nouwall_core::MonitorInfo;
use windows::core::{w, PCWSTR};
use windows::core::BOOL;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MapWindowPoints, MonitorFromWindow, RedrawWindow, MONITORINFO, MONITOR_DEFAULTTONULL, RDW_ALLCHILDREN, RDW_ERASE,
    RDW_INVALIDATE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::render::site;
use crate::util::{from_wide, wide};

pub const HOST_CLASS: PCWSTR = w!("nouwall-host");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Pre-24H2: our windows are children of a top-level WorkerW.
    Classic,
    /// 24H2+: children of Progman, below the icons and above its WorkerW child.
    Raised,
}

#[derive(Debug, Clone, Copy)]
pub struct Desktop {
    pub parent: HWND,
    pub layout: Layout,
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        site::WM_FILES => {
            site::answer();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn register_host_class() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_proc),
            hInstance: hinstance,
            lpszClassName: HOST_CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

/// Find (or ask Explorer to create) the window wallpapers attach to.
pub fn find() -> Option<Desktop> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok()?;
        let mut result = 0usize;
        let _ = SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(0x1), SMTO_NORMAL, 1000, Some(&mut result));

        // 24H2+: WorkerW lives inside Progman.
        if layers::is_raised(GetWindowLongPtrW(progman, GWL_EXSTYLE) as u32, &children(progman)) {
            return Some(Desktop { parent: progman, layout: Layout::Raised });
        }

        unsafe extern "system" fn find_worker(top: HWND, out: LPARAM) -> BOOL {
            if FindWindowExW(Some(top), None, w!("SHELLDLL_DefView"), None).is_ok() {
                if let Ok(worker) = FindWindowExW(None, Some(top), w!("WorkerW"), None) {
                    *(out.0 as *mut HWND) = worker;
                }
            }
            TRUE
        }
        let mut worker = HWND::default();
        let _ = EnumWindows(Some(find_worker), LPARAM(&mut worker as *mut _ as isize));
        if !worker.is_invalid() {
            return Some(Desktop { parent: worker, layout: Layout::Classic });
        }
        // Some setups (icons hidden, third-party shells) only have Progman.
        Some(Desktop { parent: progman, layout: Layout::Classic })
    }
}

/// The windows directly inside `parent`, from top to bottom.
fn children(parent: HWND) -> Vec<(HWND, Layer)> {
    // Explorer may move them while we look; never go round in circles.
    const MOST: usize = 200;
    let ours = unsafe { HOST_CLASS.to_string() }.unwrap_or_default();
    let mut out = Vec::new();
    let mut next = unsafe { GetWindow(parent, GW_CHILD) };
    while let Some(w) = next.ok().filter(|w| !w.is_invalid() && out.len() < MOST) {
        out.push((w, Layer::of(&class_name(w), &ours)));
        next = unsafe { GetWindow(w, GW_HWNDNEXT) };
    }
    out
}

fn put(window: HWND, place: Place<HWND>, extra: SET_WINDOW_POS_FLAGS) -> windows::core::Result<()> {
    let after = match place {
        Place::Top => HWND_TOP,
        Place::Below(other) => other,
        Place::Bottom => HWND_BOTTOM,
    };
    unsafe { SetWindowPos(window, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | extra) }
}

/// Monitor rectangle converted into the parent window's client coordinates.
pub fn monitor_rect_in(parent: HWND, m: &MonitorInfo) -> RECT {
    let mut pts = [POINT { x: m.x, y: m.y }, POINT { x: m.x + m.width as i32, y: m.y + m.height as i32 }];
    unsafe {
        MapWindowPoints(None, Some(parent), &mut pts);
    }
    RECT { left: pts[0].x, top: pts[0].y, right: pts[1].x, bottom: pts[1].y }
}

impl Desktop {
    /// False once Explorer replaced the windows we attached to.
    pub fn is_alive(&self) -> bool {
        unsafe { IsWindow(Some(self.parent)) }.as_bool()
    }

    /// Raised layout: get our windows back between the icons and the static
    /// wallpaper. True when they were not, because Explorer made one of its windows
    /// again or moved it.
    pub fn repair_order(&self) -> bool {
        if self.layout != Layout::Raised {
            return false;
        }
        let moves = layers::repairs(&children(self.parent));
        for (window, place) in &moves {
            // Do not wait for Explorer, whose window this may be.
            if let Err(e) = put(*window, *place, SWP_ASYNCWINDOWPOS) {
                log::warn!("window order: {e}");
            }
        }
        !moves.is_empty()
    }
}

/// Move an existing host window onto `monitor` after the layout changed.
pub fn place_host(desktop: &Desktop, hwnd: HWND, monitor: &MonitorInfo) -> windows::core::Result<()> {
    let r = monitor_rect_in(desktop.parent, monitor);
    unsafe { SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_NOZORDER) }
}

/// Put a host window right below another one.
pub fn place_below(hwnd: HWND, above: HWND) {
    if let Err(e) = put(hwnd, Place::Below(above), SET_WINDOW_POS_FLAGS(0)) {
        log::warn!("window order: {e}");
    }
}

/// Let a host window become see-through. It is invisible until `set_opacity`, and
/// may have lost its picture.
pub fn begin_fade(hwnd: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if style & WS_EX_LAYERED.0 as isize == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
        }
    }
}

/// 0 = invisible, 1 = opaque. Fails when Windows does not support it here.
pub fn set_opacity(hwnd: HWND, opacity: f32) -> windows::core::Result<()> {
    unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), (opacity.clamp(0.0, 1.0) * 255.0).round() as u8, LWA_ALPHA) }
}

/// Create a borderless child window covering `monitor` behind the icons.
pub fn create_host(desktop: &Desktop, monitor: &MonitorInfo) -> windows::core::Result<HWND> {
    register_host_class();
    let r = monitor_rect_in(desktop.parent, monitor);
    let title = wide(&format!("nouwall {}", monitor.index));
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();
        let ex = match desktop.layout {
            Layout::Classic => WS_EX_NOACTIVATE,
            Layout::Raised => WS_EX_NOACTIVATE | WS_EX_LAYERED,
        };
        let hwnd = CreateWindowExW(
            ex,
            HOST_CLASS,
            PCWSTR(title.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            Some(desktop.parent),
            None,
            Some(hinstance),
            None,
        )?;
        if desktop.layout == Layout::Raised {
            // A new window is on top, but does not show before it has an opacity.
            if let Err(e) = put(hwnd, layers::place(&children(desktop.parent)), SET_WINDOW_POS_FLAGS(0)) {
                log::warn!("window order: {e}");
            }
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        Ok(hwnd)
    }
}

/// Ask the windows of the desktop to paint themselves again after ours are gone.
/// Waits for nobody. The raised desktop needs no help: its static wallpaper was
/// there below ours all the time, and is said to go black when it is asked.
pub fn redraw(desktop: Option<Desktop>) {
    if desktop.is_some_and(|d| d.layout == Layout::Raised) {
        return;
    }
    let progman = unsafe { FindWindowW(w!("Progman"), None) }.ok();
    for window in [desktop.map(|d| d.parent), progman].into_iter().flatten() {
        unsafe {
            let _ = RedrawWindow(Some(window), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
        }
    }
}

/// Set the current picture once more if it is `picture`. Tells every window about
/// it, and waits for those that hang.
pub fn set_again(picture: &str) -> bool {
    let mut buf = [0u16; 520];
    let path = Some(buf.as_mut_ptr() as *mut _);
    unsafe {
        let known = SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, path, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok();
        known && from_wide(&buf).eq_ignore_ascii_case(picture) && SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, path, SPIF_SENDCHANGE).is_ok()
    }
}

/// No picture on any monitor, only the background colour.
pub fn clear_static_wallpaper() {
    let mut path = wide("");
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(path.as_mut_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

pub fn is_shell_or_own(hwnd: HWND) -> bool {
    let class = class_name(hwnd);
    matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") || class.starts_with("nouwall")
}

pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, size) }.is_ok();
    ok && cloaked != 0
}

/// Overlays (recorders, chat, screen tools) often span a whole monitor while
/// being invisible; none of them hides the wallpaper.
pub fn is_see_through(hwnd: HWND) -> bool {
    unsafe {
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        let skip = WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        if ex & skip != WINDOW_EX_STYLE(0) {
            return true;
        }
        if !ex.contains(WS_EX_LAYERED) {
            return false;
        }
        // Fails for windows with per-pixel transparency.
        let (mut alpha, mut flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
        GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_err()
            || flags.contains(LWA_COLORKEY)
            || (flags.contains(LWA_ALPHA) && alpha < 255)
    }
}

fn app_window(hwnd: HWND) -> Option<AppWindow> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
    Some(AppWindow { left: r.left, top: r.top, right: r.right, bottom: r.bottom, maximized })
}

/// The monitor a window is on, as a window that fills it.
fn whole_monitor(hwnd: HWND) -> Option<AppWindow> {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let hm = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        if hm.is_invalid() || !GetMonitorInfoW(hm, &mut info).as_bool() {
            return None;
        }
    }
    let r = info.rcMonitor;
    Some(AppWindow { left: r.left, top: r.top, right: r.right, bottom: r.bottom, maximized: false })
}

/// Windows that may hide a wallpaper on any monitor (see `pause::coverage`).
/// The foreground window always counts; others only when they are opaque.
pub fn app_windows() -> Vec<AppWindow> {
    unsafe extern "system" fn collect(hwnd: HWND, out: LPARAM) -> BOOL {
        let out = &mut *(out.0 as *mut Vec<AppWindow>);
        if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
            // Cheap checks first: small windows never matter.
            let big = app_window(hwnd).filter(|w| w.maximized || (w.right - w.left >= 640 && w.bottom - w.top >= 480));
            if let Some(w) = big.filter(|_| !is_see_through(hwnd) && !is_cloaked(hwnd) && !is_shell_or_own(hwnd)) {
                out.push(w);
            }
        }
        TRUE
    }
    let mut out = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut out as *mut _ as isize));
        let fg = GetForegroundWindow();
        if !fg.is_invalid() && IsWindowVisible(fg).as_bool() && !is_shell_or_own(fg) {
            out.extend(app_window(fg));
        }
        // Exclusive fullscreen: only the monitor holding the foreground window.
        if let Ok(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE) = SHQueryUserNotificationState() {
            out.extend(whole_monitor(fg));
        }
    }
    out
}
