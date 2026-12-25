//! Settings window: a top-level Win32 window hosting the embedded HTML UI in
//! WebView2. Messages from the page are queued and handled by the app loop.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use nouwall_core::window::{self, Area};
use serde::Serialize;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, FALSE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HGDIOBJ, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;
use wry::{DragDropEvent, NewWindowResponse, WebContext, WebView};

use crate::desktop;
use crate::render::web;
use crate::ui_server::{self, Files};
use crate::util::{rect_size, Hwnd, Window};

const CLASS: PCWSTR = w!("nouwall-settings");
/// Files were read for the page.
const WM_FILES: u32 = WM_APP + 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowEvent {
    Resized,
    /// It came to the front, went behind another window or was moved.
    Moved,
    Closed,
    /// Files are being dragged over the window, or no longer.
    Dragging(bool),
    Dropped(Vec<PathBuf>),
}

thread_local! {
    static EVENTS: RefCell<Vec<WindowEvent>> = const { RefCell::new(Vec::new()) };
    /// Of the open window.
    static FILES: RefCell<Option<Arc<Files>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            EVENTS.with(|e| e.borrow_mut().push(WindowEvent::Resized));
            LRESULT(0)
        }
        WM_ACTIVATE | WM_EXITSIZEMOVE => {
            EVENTS.with(|e| e.borrow_mut().push(WindowEvent::Moved));
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(l.0 as *mut MINMAXINFO);
            let free = work_area(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
            (info.ptMinTrackSize.x, info.ptMinTrackSize.y) = window::minimum(GetDpiForWindow(hwnd), free);
            LRESULT(0)
        }
        // Moved to a monitor with another scale, or the scale was changed: Windows
        // suggests a rectangle that looks the same size.
        WM_DPICHANGED => {
            let r = &*(l.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            LRESULT(0)
        }
        WM_FILES => {
            let files = FILES.with(|f| f.borrow().clone());
            if let Some(files) = files {
                ui_server::answer(&files);
            }
            LRESULT(0)
        }
        // The window goes later, after its page.
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            EVENTS.with(|e| e.borrow_mut().push(WindowEvent::Closed));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// The monitor without the taskbar.
fn work_area(monitor: HMONITOR) -> Area {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let r = unsafe {
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }
        }
    };
    area(&r)
}

fn area(r: &RECT) -> Area {
    Area { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top }
}

fn dpi_of(monitor: HMONITOR) -> u32 {
    let (mut dpi, mut dpi_y) = (96, 96);
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) };
    dpi
}

/// The scale Windows uses on the monitor with this pixel, 1.25 for 125 %.
pub fn scale_at(x: i32, y: i32) -> f64 {
    f64::from(dpi_of(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) })) / 96.0
}

/// Where to open: on the primary monitor, at its scale.
fn initial_area() -> Area {
    let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    window::initial(dpi_of(monitor), work_area(monitor))
}

/// What the page has to know so that it can rest while nobody looks at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct View {
    /// The window, or a dialog of it, is the one in use.
    pub front: bool,
    /// Nothing of it can be seen.
    pub covered: bool,
}

/// The rectangle a window fills, without its shadow.
fn drawn_area(hwnd: HWND) -> Option<Area> {
    let mut r = RECT::default();
    // SAFETY: writes one rectangle.
    let done = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), std::mem::size_of::<RECT>() as u32) };
    done.ok().map(|()| area(&r))
}

/// Whether other windows hide all of this one. When in doubt they do not.
fn is_covered(hwnd: HWND) -> bool {
    struct Above {
        window: HWND,
        found: bool,
        areas: Vec<Area>,
    }
    // Windows lists them from the top down.
    unsafe extern "system" fn collect(hwnd: HWND, out: LPARAM) -> BOOL {
        let out = &mut *(out.0 as *mut Above);
        if hwnd == out.window {
            out.found = true;
            return FALSE;
        }
        if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() && !desktop::is_see_through(hwnd) && !desktop::is_cloaked(hwnd) {
            out.areas.extend(drawn_area(hwnd));
        }
        TRUE
    }
    unsafe extern "system" fn screen(monitor: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        (*(out.0 as *mut Vec<Area>)).push(work_area(monitor));
        TRUE
    }
    let mut above = Above { window: hwnd, found: false, areas: Vec::new() };
    let mut screens: Vec<Area> = Vec::new();
    // SAFETY: both only write to the values above, before the calls return.
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&raw mut above as isize));
        let _ = EnumDisplayMonitors(None, None, Some(screen), LPARAM(&raw mut screens as isize));
    }
    let known = above.found && !screens.is_empty();
    known && drawn_area(hwnd).is_some_and(|w| window::is_covered(w, &screens, &above.areas))
}

fn register_class() -> HINSTANCE {
    static ONCE: OnceLock<isize> = OnceLock::new();
    let h = *ONCE.get_or_init(|| unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: hinstance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: app_icon(GetSystemMetrics(SM_CXICON)),
            hIconSm: app_icon(GetSystemMetrics(SM_CXSMICON)),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        hinstance.0 as isize
    });
    HINSTANCE(h as *mut _)
}

/// The embedded application icon (resource 1, see build.rs) at `size` pixels.
pub fn app_icon(size: i32) -> HICON {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        LoadImageW(Some(hinstance), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    }
}

pub struct SettingsWindow {
    // Closed first, while its window still exists.
    webview: WebView,
    window: Window,
    files: Arc<Files>,
    /// What the page was told last.
    told: Cell<Option<View>>,
    /// The page asked for the state, so it hears events from now on.
    pub listens: Cell<bool>,
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        FILES.with(|f| f.take());
        // What the page still waits for belongs to this thread.
        self.files.clear();
    }
}

impl SettingsWindow {
    pub fn open(ctx: &Rc<RefCell<WebContext>>, queue: Rc<RefCell<Vec<String>>>, light: bool) -> Result<Self, String> {
        let hinstance = register_class();
        let area = initial_area();
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!("nouwall"),
                WS_OVERLAPPEDWINDOW,
                area.x,
                area.y,
                area.width,
                area.height,
                None,
                None,
                Some(hinstance),
                None,
            )
            .map(Window)
            .map_err(|e| e.to_string())?
        };
        let hwnd = window.0;
        set_look(hwnd, light);
        let (cw, ch) = client_size(hwnd);
        let target = Hwnd(hwnd);
        let files = ui_server::files(move || {
            let target = &target;
            let _ = unsafe { PostMessageW(Some(target.0), WM_FILES, WPARAM(0), LPARAM(0)) };
        });
        FILES.with(|f| f.replace(Some(files.clone())));
        let reading = files.clone();
        let webview = {
            let mut ctx = ctx.borrow_mut();
            web::builder(&mut ctx)
                .with_asynchronous_custom_protocol(ui_server::SCHEME.into(), move |_id, req, responder| ui_server::handle(&reading, req, responder))
                // For the preview of a web wallpaper, which is a frame inside the page.
                .with_initialization_script_for_main_only(include_str!("../assets/ui/frames.js"), false)
                .with_url(ui_server::ORIGIN)
                .with_bounds(web::bounds(cw, ch))
                // The page can control the engine, so nothing else may take its place.
                .with_navigation_handler(|url| url.starts_with(ui_server::ORIGIN))
                .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
                .with_drag_drop_handler(|event| {
                    let event = match event {
                        DragDropEvent::Enter { .. } => WindowEvent::Dragging(true),
                        DragDropEvent::Leave => WindowEvent::Dragging(false),
                        DragDropEvent::Drop { paths, .. } => WindowEvent::Dropped(paths),
                        _ => return true,
                    };
                    EVENTS.with(|e| e.borrow_mut().push(event));
                    true
                })
                .with_ipc_handler(move |req| {
                    if req.uri().to_string().starts_with(ui_server::ORIGIN) {
                        queue.borrow_mut().push(req.body().clone());
                    }
                })
                .build_as_child(&Hwnd(hwnd))
                .map_err(|e| e.to_string())?
        };
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(Self { webview, window, files, told: Cell::new(None), listens: Cell::new(false) })
    }

    pub fn view(&self) -> View {
        let front = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) } == self.window.0;
        View { front, covered: !front && is_covered(self.window.0) }
    }

    /// True when the page was told something else before.
    pub fn is_news(&self, view: View) -> bool {
        self.told.replace(Some(view)) != Some(view)
    }

    pub fn hwnd(&self) -> HWND {
        self.window.0
    }

    /// Follow the colours of the page.
    pub fn look(&self, light: bool) {
        set_look(self.window.0, light);
    }

    pub fn focus(&self) {
        unsafe {
            if IsIconic(self.window.0).as_bool() {
                let _ = ShowWindow(self.window.0, SW_RESTORE);
            }
            let _ = SetForegroundWindow(self.window.0);
        }
    }

    /// Called when the size changed, also when the window was minimised.
    pub fn fit(&self) {
        let hidden = unsafe { IsIconic(self.window.0).as_bool() };
        // The page then sees `document.hidden` and stops the preview.
        let _ = self.webview.set_visible(!hidden);
        if !hidden {
            let (w, h) = client_size(self.window.0);
            let _ = self.webview.set_bounds(web::bounds(w, h));
        }
    }

    pub fn send(&self, script: &str) {
        if let Err(e) = self.webview.evaluate_script(script) {
            log::warn!("settings script: {e}");
        }
    }
}

/// Title bar and background, which shows until the page is drawn.
fn set_look(hwnd: HWND, light: bool) {
    let dark = i32::from(!light);
    // The same as `--bg` in settings.css.
    let background = COLORREF(if light { 0x00F7_F4F2 } else { 0x0011_0D0C });
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), std::mem::size_of::<i32>() as u32);
        let old = SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, CreateSolidBrush(background).0 as isize);
        if old != 0 {
            let _ = DeleteObject(HGDIOBJ(old as *mut _));
        }
    }
}

fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    rect_size(&r)
}

pub fn take_events() -> Vec<WindowEvent> {
    EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}
