//! Hands the files of a local web wallpaper to its page.

use std::sync::mpsc;

use nouwall_core::site::{content_type, Site};
use wry::http::{header, HeaderValue, Request, StatusCode};
use wry::{PermissionKind, PermissionResponse, RequestAsyncResponder, WebViewBuilder};

use crate::ui_server;

/// Keep `page` on `site`: its files, its pages, and nothing that asks the user.
pub fn stay_on(site: Site, page: WebViewBuilder<'_>) -> Result<WebViewBuilder<'_>, String> {
    let (requests, waiting) = mpsc::channel::<(Request<Vec<u8>>, RequestAsyncResponder)>();
    // Reading may take long, and the engine has frames to show. The thread ends
    // with the page.
    let files = site.clone();
    let read = move || waiting.iter().for_each(|(request, to)| to.respond(answer(&files, &request)));
    std::thread::Builder::new().name("page files".into()).spawn(read).map_err(|e| e.to_string())?;
    let home = site.clone();
    Ok(page
        .with_asynchronous_custom_protocol(site.name().into(), move |_, request, to| drop(requests.send((request, to))))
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
        }))
}

fn answer(site: &Site, request: &Request<Vec<u8>>) -> ui_server::Resp {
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
