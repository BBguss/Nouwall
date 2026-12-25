//! Hands the files of a local web wallpaper to its page.

use std::cell::RefCell;
use std::sync::Arc;

use nouwall_core::site::{content_type, Site};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use wry::http::{header, HeaderValue, Request, StatusCode};
use wry::{PermissionKind, PermissionResponse, WebViewBuilder};

use crate::ui_server::{self, Files};
use crate::util::Hwnd;

/// Files were read for a page. Goes to the window behind it.
pub const WM_FILES: u32 = WM_APP + 1;

thread_local! {
    /// Of every open page. Pages and their windows belong to this thread.
    static OPEN: RefCell<Vec<Arc<Files>>> = const { RefCell::new(Vec::new()) };
}

/// The files a page waits for. They are forgotten when this goes, so nothing is
/// sent to a page that is closed.
pub struct Reading(Arc<Files>);

impl Reading {
    /// For a page in `window`.
    fn new(window: Hwnd) -> Self {
        let files = ui_server::files(move || {
            let window = &window;
            // SAFETY: only posts a message, which Windows allows from any thread.
            let _ = unsafe { PostMessageW(Some(window.0), WM_FILES, WPARAM(0), LPARAM(0)) };
        });
        OPEN.with(|o| o.borrow_mut().push(files.clone()));
        Self(files)
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        OPEN.with(|o| o.borrow_mut().retain(|f| !Arc::ptr_eq(f, &self.0)));
        self.0.clear();
    }
}

/// Hand the files that were read to the pages that asked for them.
pub fn answer() {
    // An answer may make a page ask for the next file.
    let open = OPEN.with(|o| o.borrow().clone());
    open.iter().for_each(|files| ui_server::answer(files));
}

/// Keep `page`, which goes into `window`, on `site`: its files, its pages, and
/// nothing that asks the user. The page must close before what is returned with it.
pub fn stay_on(site: Site, page: WebViewBuilder<'_>, window: Hwnd) -> (WebViewBuilder<'_>, Reading) {
    let home = site.clone();
    let reading = Reading::new(window);
    let files = reading.0.clone();
    let page = page
        // Reading may take long, and the engine has frames to show.
        .with_asynchronous_custom_protocol(site.name().into(), move |_, request, to| {
            let site = site.clone();
            files.add(to, move || self::file(&site, &request));
        })
        .with_navigation_handler(move |url| {
            let ok = home.may_open(&url);
            if !ok {
                log::warn!("a web wallpaper wanted to leave its page; that is not possible");
            }
            ok
        })
        // Nobody could answer a question that opens behind the desktop.
        .with_permission_handler(|kind| match kind {
            PermissionKind::Autoplay => PermissionResponse::Default,
            _ => PermissionResponse::Deny,
        });
    (page, reading)
}

fn file(site: &Site, request: &Request<Vec<u8>>) -> ui_server::Resp {
    let Some(file) = site.file(request.uri().path()) else { return ui_server::not_found() };
    let mut response = ui_server::file(&file, request);
    let mime = response.headers().get(header::CONTENT_TYPE).and_then(|m| m.to_str().ok()).unwrap_or_default().to_string();
    if response.status() == StatusCode::OK {
        if let Ok(mime) = HeaderValue::from_str(content_type(&mime, response.body())) {
            response.headers_mut().insert(header::CONTENT_TYPE, mime);
        }
    }
    response
}
