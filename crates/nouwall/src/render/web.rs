//! Web wallpapers in WebView2 (through wry).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use nouwall_core::page::{Capture, Page, Step};
use nouwall_core::site::Site;
use nouwall_core::{tr, Adjust, Display, Kind};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_3, ICoreWebView2_8, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
};
use webview2_com::{CapturePreviewCompletedHandler, ProcessFailedEventHandler, TrySuspendCompletedHandler};
use windows::core::{Error, Interface};
use windows::Win32::Foundation::{E_OUTOFMEMORY, HWND};
use windows::Win32::System::Com::IStream;
use windows::Win32::UI::Shell::SHCreateMemStream;
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{
    MemoryUsageLevel, PageLoadEvent, PermissionKind, PermissionResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewExtWindows,
};

use super::still::Still;
use super::{site, Health, RenderOptions, Renderer};
use crate::util::Hwnd;

const PAUSE_SCRIPT: &str = "document.querySelectorAll('video,audio').forEach(e => { e.dataset.nouwallPlaying = String(!e.paused); e.pause(); }); window.dispatchEvent(new CustomEvent('nouwall:pause'));";
const RESUME_SCRIPT: &str = "document.querySelectorAll('video,audio').forEach(e => { if (e.dataset.nouwallPlaying === 'true') e.play(); }); window.dispatchEvent(new CustomEvent('nouwall:resume'));";

/// Colours of the whole page. On the root element a filter covers the background
/// and leaves fixed elements where they are. Before the page is read there may be
/// no root element yet. Frames inside the page run it too, but are covered already.
fn filter_script(adjust: Adjust) -> String {
    format!(
        "(() => {{ if (window !== window.top) return; const set = () => {{ const e = document.documentElement; if (e) e.style.setProperty('filter', '{}', 'important'); return !!e; }}; if (!set()) new MutationObserver((_, o) => {{ if (set()) o.disconnect(); }}).observe(document, {{ childList: true }}); }})()",
        adjust.css_filter()
    )
}

/// Builder options shared by every WebView2 in the process. WebView2 refuses a
/// second environment with different options on the same data folder, so the
/// settings window uses exactly the same ones.
pub fn builder(ctx: &mut WebContext) -> WebViewBuilder<'_> {
    WebViewBuilder::new_with_web_context(ctx).with_autoplay(true).with_devtools(cfg!(debug_assertions))
}

pub fn bounds(width: u32, height: u32) -> Rect {
    Rect { position: PhysicalPosition::new(0, 0).into(), size: PhysicalSize::new(width, height).into() }
}

pub struct WebRenderer {
    // Closed first, so that nothing asks for files any more.
    webview: WebView,
    _reading: Option<site::Reading>,
    host: HWND,
    page: Page,
    /// Set when the page finished loading.
    loaded: Rc<Cell<bool>>,
    /// Set when the process behind the page is gone.
    crashed: Rc<Cell<bool>>,
    /// The picture that is being taken, and its result.
    capture: Option<(IStream, Rc<Cell<Capture>>)>,
    still: Option<Still>,
    paused: bool,
    save_memory: bool,
    size: (u32, u32),
    zoom: f64,
    adjust: Adjust,
    url: String,
}

impl WebRenderer {
    /// `site` holds the files of a page from the library.
    pub fn new(
        ctx: &Rc<RefCell<WebContext>>,
        hwnd: Hwnd,
        size: (u32, u32),
        url: &str,
        site: Option<Site>,
        zoom: f32,
        opts: RenderOptions,
    ) -> Result<Self, String> {
        let loaded = Rc::new(Cell::new(false));
        let done = loaded.clone();
        let mut ctx = ctx.borrow_mut();
        // New windows are refused when there is no handler for them.
        let mut page = builder(&mut ctx)
            .with_download_started_handler(|_, _| {
                log::info!("web wallpaper: download refused");
                false
            })
            // Nobody could answer a question that opens behind the desktop.
            .with_permission_handler(|kind| match kind {
                PermissionKind::Autoplay => PermissionResponse::Default,
                _ => PermissionResponse::Deny,
            });
        let mut reading = None;
        if let Some(site) = site {
            let (on_site, files) = site::stay_on(site, page, hwnd);
            (page, reading) = (on_site, Some(files));
        }
        if opts.adjust != Adjust::default() {
            page = page.with_initialization_script(filter_script(opts.adjust));
        }
        let webview = page
            .with_url(url)
            .with_bounds(bounds(size.0, size.1))
            .with_focused(false)
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, PageLoadEvent::Finished) {
                    done.set(true);
                }
            })
            .build_as_child(&hwnd)
            .map_err(|e| e.to_string())?;
        let r = Self {
            webview,
            _reading: reading,
            host: hwnd.0,
            page: Page::new(Instant::now()),
            loaded,
            crashed: Rc::new(Cell::new(false)),
            capture: None,
            still: None,
            paused: false,
            save_memory: opts.save_memory,
            size,
            zoom: f64::from(zoom),
            adjust: opts.adjust,
            url: url.to_string(),
        };
        r.set_muted(opts.mute);
        r.watch_processes();
        if (r.zoom - 1.0).abs() > 0.01 {
            r.apply_layout();
        }
        Ok(r)
    }

    /// Notice when the browser or the process of the page ends. The other
    /// processes come back by themselves.
    fn watch_processes(&self) {
        let crashed = self.crashed.clone();
        let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
            if let Some(a) = args {
                // SAFETY: writes one value of this type.
                unsafe { a.ProcessFailedKind(&mut kind) }?;
            }
            log::warn!("web page: process failed ({})", kind.0);
            if [COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED].contains(&kind) {
                crashed.set(true);
            }
            Ok(())
        }));
        let mut token = 0;
        // The page is closed before the handler matters, so the token is not kept.
        if let Err(e) = unsafe { self.webview.webview().add_ProcessFailed(&handler, &mut token) } {
            log::warn!("cannot watch the web page: {e}");
        }
    }

    /// All sound of the page, whatever makes it.
    fn set_muted(&self, mute: bool) {
        let set = self.webview.webview().cast::<ICoreWebView2_8>().and_then(|w| unsafe { w.SetIsMuted(mute) });
        if let Err(e) = set {
            log::warn!("cannot mute the page: {e}");
        }
    }

    fn set_memory_level(&self, asleep: bool) {
        let level = if asleep || self.save_memory { MemoryUsageLevel::Low } else { MemoryUsageLevel::Normal };
        // Old versions of WebView2 do not have it.
        let _ = self.webview.set_memory_usage_level(level);
    }

    fn apply_layout(&self) {
        let _ = self.webview.set_bounds(bounds(self.size.0, self.size.1));
        let _ = self.webview.zoom(self.zoom);
    }

    fn run(&self, script: &str) {
        if let Err(e) = self.webview.evaluate_script(script) {
            log::warn!("web page: {e}");
        }
    }

    fn start_capture(&mut self) {
        let result = Rc::new(Cell::new(Capture::Running));
        let done = result.clone();
        // Runs later, from the message loop.
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
            done.set(if hr.is_ok() { Capture::Done } else { Capture::Failed });
            Ok(())
        }));
        // SAFETY: plain COM calls; WebView2 keeps the stream until it is done.
        let started = unsafe { SHCreateMemStream(None) }.ok_or_else(|| Error::from_hresult(E_OUTOFMEMORY)).and_then(|image| {
            unsafe { self.webview.webview().CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &image, &handler) }?;
            Ok(image)
        });
        match started {
            Ok(image) => self.capture = Some((image, result)),
            Err(e) => {
                log::warn!("picture of the page: {e}");
                self.capture = None;
            }
        }
    }

    /// Let the page sleep, `covered` by the picture that was taken.
    fn sleep(&mut self, covered: bool) {
        self.still = None;
        let image = self.capture.take().filter(|_| covered);
        if let Some((image, _)) = image {
            match Still::show(self.host, self.size, image) {
                Ok(still) => self.still = Some(still),
                Err(e) => {
                    log::warn!("picture of the page: {e}");
                    return self.page.failed();
                }
            }
        }
        let _ = self.webview.set_visible(false);
        self.set_memory_level(true);
        let handler = TrySuspendCompletedHandler::create(Box::new(|hr, done| {
            log::debug!("web page suspended: {done} {hr:?}");
            Ok(())
        }));
        let suspended = self.webview.webview().cast::<ICoreWebView2_3>().and_then(|w| unsafe { w.TrySuspend(&handler) });
        if let Err(e) = suspended {
            log::debug!("web page stays in memory: {e}");
        }
    }

    fn wake(&mut self) {
        self.capture = None;
        // Resume is an error when the page was not suspended.
        let _ = self.webview.webview().cast::<ICoreWebView2_3>().and_then(|w| unsafe { w.Resume() });
        self.set_memory_level(false);
        self.apply_layout();
        let _ = self.webview.set_visible(true);
        if let Some(s) = &self.still {
            s.keep_on_top();
        }
        self.run(&filter_script(self.adjust));
        self.run(RESUME_SCRIPT);
    }
}

impl Renderer for WebRenderer {
    fn kind(&self) -> Option<Kind> {
        Some(Kind::Web)
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
        if let Some(s) = &self.still {
            s.resize(self.size);
        }
        // Touching a page that sleeps would wake it up; `wake` does it then.
        if !self.page.is_asleep() {
            self.apply_layout();
        }
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.page.set_paused(paused);
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.page.set_hidden(hidden);
    }

    fn rest(&mut self) {
        self.page.retry();
    }

    fn frame(&mut self, now: Instant) -> Option<Instant> {
        if self.loaded.get() {
            self.page.loaded(now);
        }
        loop {
            let capture = self.capture.as_ref().map_or(Capture::Failed, |(_, c)| c.get());
            match self.page.step(now, capture) {
                Step::Wait(until) => return until,
                Step::Capture => {
                    self.run(PAUSE_SCRIPT);
                    self.start_capture();
                }
                Step::Sleep { covered } => self.sleep(covered),
                Step::Wake => self.wake(),
                Step::Uncover => self.still = None,
            }
        }
    }

    fn set_display(&mut self, display: &Display, _opts: &RenderOptions) {
        self.zoom = f64::from(display.sanitized().zoom);
        if !self.page.is_asleep() {
            self.apply_layout();
        }
    }

    fn update(&mut self, opts: &RenderOptions) {
        self.set_muted(opts.mute);
        if self.adjust != opts.adjust {
            self.adjust = opts.adjust;
            if !self.page.is_asleep() {
                self.run(&filter_script(self.adjust));
            }
        }
        self.save_memory = opts.save_memory;
        self.set_memory_level(self.page.is_asleep());
    }

    fn health(&self) -> Health {
        if self.crashed.get() {
            Health::Crashed
        } else {
            Health::Ok
        }
    }

    fn released(&self) -> bool {
        self.page.is_asleep()
    }

    fn ready(&self) -> bool {
        self.loaded.get()
    }

    /// Without a network a page may never load, which harms nobody.
    fn started(&self, now: Instant) -> bool {
        self.ready() || self.page.is_overdue(now)
    }

    fn status(&self) -> String {
        if self.paused {
            tr!("paused", "dijeda")
        } else {
            let page = self.url.rsplit(['/', '\\']).next().unwrap_or("");
            tr!("page {page}", "halaman {page}")
        }
    }
}
