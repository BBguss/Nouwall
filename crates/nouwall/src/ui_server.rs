//! `http://nouwall.localhost/`: the custom protocol behind the settings window.
//!
//! `/` serves the embedded page, `/ui/` its styles and scripts, and `/lib/<id>/<file>` files from the
//! wallpaper library so the page can preview videos, shaders and web pages.
//! `/pictures/<name>/<file>` serves pictures of slideshow folders elsewhere, see [`share`].
//! Byte ranges are honoured so large videos stream instead of loading whole.
//! Files are read away from the main thread: a drive can take seconds to answer.

use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nouwall_core::pool::Pool;
use nouwall_core::{safe_path, Kind};
use wry::http::{header, Request, Response, StatusCode};
use wry::RequestAsyncResponder;

use crate::paths;

pub const SCHEME: &str = "nouwall";
/// URL the settings page is loaded from (wry maps custom schemes to this on Windows).
pub const ORIGIN: &str = "http://nouwall.localhost/";

/// Everything the settings page is made of, embedded in the program: path, type, content.
const PAGE: &[(&str, &str, &[u8])] = &[
    ("/", "text/html; charset=utf-8", include_bytes!("../assets/ui/settings.html")),
    ("/index.html", "text/html; charset=utf-8", include_bytes!("../assets/ui/settings.html")),
    ("/logo.png", "image/png", include_bytes!("../assets/icon/logo.png")),
    ("/ui/settings.css", "text/css; charset=utf-8", include_bytes!("../assets/ui/settings.css")),
    ("/ui/hardware.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/hardware.js")),
    ("/ui/library.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/library.js")),
    ("/ui/logic.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/logic.js")),
    ("/ui/monitors.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/monitors.js")),
    ("/ui/page.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/page.js")),
    ("/ui/performance.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/performance.js")),
    ("/ui/playlists.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/playlists.js")),
    ("/ui/prefs.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/prefs.js")),
    ("/ui/preview.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/preview.js")),
    ("/ui/settings.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/settings.js")),
    ("/ui/strings.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/strings.js")),
    ("/ui/theme.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/theme.js")),
    ("/ui/tune.js", "text/javascript; charset=utf-8", include_bytes!("../assets/ui/tune.js")),
];
/// Largest slice returned for one range request.
const MAX_CHUNK: u64 = 4 * 1024 * 1024;
/// Largest file returned whole. Videos are asked for in ranges.
const MAX_WHOLE: u64 = 128 * 1024 * 1024;
/// Files read at the same time.
const READERS: usize = 4;

type Resp = Response<Cow<'static, [u8]>>;

/// The files being read for one window.
pub type Files = Pool<RequestAsyncResponder, Resp>;

/// `wake` is called on any thread when `answer` has something to do.
pub fn files(wake: impl Fn() + Send + Sync + 'static) -> Arc<Files> {
    Pool::new(READERS, wake)
}

pub fn handle(files: &Arc<Files>, request: Request<Vec<u8>>, responder: RequestAsyncResponder) {
    match PAGE.iter().find(|(p, ..)| *p == request.uri().path()) {
        Some((_, mime, body)) => responder.respond(respond(StatusCode::OK, mime, Cow::Borrowed(body))),
        None => files.add(responder, move || read(&request)),
    }
}

/// Hand the files that were read to the page, on the thread of its window.
pub fn answer(files: &Files) {
    for (responder, response) in files.finished() {
        responder.respond(response);
    }
}

fn read(request: &Request<Vec<u8>>) -> Resp {
    let path = request.uri().path();
    let file = match (path.strip_prefix("/lib/"), path.strip_prefix("/pictures/")) {
        (Some(rest), _) => resolve(&paths::library_dir(), &percent_decode(rest)),
        (_, Some(rest)) => shared_picture(rest),
        _ => None,
    };
    let Some(file) = file else {
        return not_found();
    };
    let range = request.headers().get(header::RANGE).and_then(|v| v.to_str().ok()).map(str::to_string);
    match serve_file(&file, range.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            log::debug!("ui_server {}: {e}", file.display());
            not_found()
        }
    }
}

/// Folders of slideshows the page may show. Each has a random name, so a web
/// wallpaper in the preview cannot ask for them.
static SHARED: Mutex<Vec<(String, PathBuf)>> = Mutex::new(Vec::new());

/// Let the page load the pictures in `folder`; returns the address in front of
/// their file names. Nothing but pictures is served from it.
pub fn share(folder: &Path) -> String {
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let known = shared.iter().position(|(_, f)| f == folder);
    let at = known.unwrap_or_else(|| {
        shared.push((random_name(), folder.to_path_buf()));
        shared.len() - 1
    });
    format!("/pictures/{}/", shared[at].0)
}

/// 128 random bits. The standard library seeds its hash maps from Windows.
fn random_name() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let part = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

fn shared_picture(rest: &str) -> Option<PathBuf> {
    let (name, file) = rest.split_once('/')?;
    let folder = SHARED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(n, _)| n == name)?.1.clone();
    let file = safe_path::file_inside(&folder, &percent_decode(file))?;
    let kind = file.extension().and_then(|e| e.to_str()).and_then(Kind::from_extension);
    (kind == Some(Kind::Image)).then_some(file)
}

fn respond(status: StatusCode, mime: &str, body: Cow<'static, [u8]>) -> Resp {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "no-cache")
        .body(body)
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}

fn not_found() -> Resp {
    respond(StatusCode::NOT_FOUND, "text/plain", Cow::Borrowed(b"not found"))
}

/// Map `<id>/<relative path>` into the library, refusing anything that could
/// escape it (`..`, absolute paths, drive letters, alternate data streams).
fn resolve(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    let mut parts = 0;
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        if part == "." || part == ".." || part.contains(['\\', ':']) {
            return None;
        }
        out.push(part);
        parts += 1;
    }
    if parts < 2 {
        return None;
    }
    let canon = out.canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    (canon.starts_with(&root) && canon.is_file()).then_some(canon)
}

fn serve_file(path: &Path, range: Option<&str>) -> std::io::Result<Resp> {
    let mime = mime_for(path);
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let Some((start, end)) = range.and_then(|r| parse_range(r, len)) else {
        if range.is_some() {
            return Ok(Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Cow::Borrowed(&[][..]))
                .unwrap_or_else(|_| not_found()));
        }
        if len > MAX_WHOLE {
            log::warn!("ui_server {}: too large to be sent whole", path.display());
            return Ok(respond(StatusCode::PAYLOAD_TOO_LARGE, "text/plain", Cow::Borrowed(b"too large")));
        }
        let mut body = Vec::with_capacity(len as usize);
        // Not more than that when it grows meanwhile.
        f.take(len).read_to_end(&mut body)?;
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Cow::Owned(body))
            .unwrap_or_else(|_| not_found()));
    };
    let end = end.min(start + MAX_CHUNK - 1);
    let mut body = vec![0u8; (end - start + 1) as usize];
    f.seek(SeekFrom::Start(start))?;
    f.read_exact(&mut body)?;
    Ok(Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
        .body(Cow::Owned(body))
        .unwrap_or_else(|_| not_found()))
}

/// Parse a single `bytes=` range into inclusive offsets within `len`.
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    if len == 0 {
        return None;
    }
    let (start, end) = if a.is_empty() {
        // Suffix range: the last N bytes.
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len - 1)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() { len - 1 } else { b.parse::<u64>().ok()?.min(len - 1) };
        (start, end)
    };
    (start <= end && start < len).then_some((start, end))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("glsl" | "frag" | "fs" | "wgsl" | "txt" | "toml") => "text/plain; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("wasm") => "application/wasm",
        Some("mp4" | "m4v" | "mov") => "video/mp4",
        Some("webm" | "mkv") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
    }

    /// Every file the page asks for is embedded, so a new script cannot be forgotten here.
    #[test]
    fn page_files_are_embedded() {
        let get = |path: &str| PAGE.iter().find(|(p, ..)| *p == path).map(|(_, _, body)| std::str::from_utf8(body).unwrap_or(""));
        let html = get("/").unwrap();
        let mut wanted: Vec<String> = html.split('"').filter(|s| s.starts_with("/ui/")).map(str::to_string).collect();
        assert!(wanted.len() >= 2, "{wanted:?}");
        let mut seen = 0;
        while seen < wanted.len() {
            let body = get(&wanted[seen]).unwrap_or_else(|| panic!("{} is not embedded", wanted[seen]));
            for line in body.lines().filter(|l| l.contains("from './")) {
                let name = line.split("from './").nth(1).and_then(|r| r.split('\'').next()).unwrap();
                let path = format!("/ui/{name}");
                if !wanted.contains(&path) {
                    wanted.push(path);
                }
            }
            seen += 1;
        }
    }

    #[test]
    fn large_files_only_come_in_parts() {
        let path = std::env::temp_dir().join(format!("nouwall-large-{}.mp4", std::process::id()));
        File::create(&path).unwrap().set_len(MAX_WHOLE + 1).unwrap();
        let get = |range| serve_file(&path, range).map(|r| (r.status().as_u16(), r.body().len() as u64)).unwrap();
        assert_eq!(get(None).0, 413);
        assert_eq!(get(Some("bytes=0-")), (206, MAX_CHUNK));
        assert_eq!(get(Some("bytes=5-9")), (206, 5));
        File::create(&path).unwrap().set_len(1000).unwrap();
        assert_eq!(get(None), (200, 1000));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn decode() {
        assert_eq!(percent_decode("my%20clip.mp4"), "my clip.mp4");
        assert_eq!(percent_decode("a%2"), "a%2");
    }

    #[test]
    fn rejects_escapes() {
        let root = std::env::temp_dir();
        assert!(resolve(&root, "../x/y").is_none());
        assert!(resolve(&root, "a/../../y").is_none());
        assert!(resolve(&root, "C:/Windows/win.ini").is_none());
        assert!(resolve(&root, "only-one-part").is_none());
    }

    #[test]
    fn shares_only_pictures_of_a_chosen_folder() {
        let root = std::env::temp_dir().join(format!("nouwall-shared-{}", std::process::id()));
        std::fs::create_dir_all(root.join("trip")).unwrap();
        for f in ["trip/a b.jpg", "notes.txt"] {
            std::fs::write(root.join(f), b"x").unwrap();
        }
        let address = share(&root);
        assert_eq!(address, share(&root), "asking again gives the same address");
        let rest = address.strip_prefix("/pictures/").unwrap();
        assert_eq!(rest.len(), 33);
        let get = |file: &str| shared_picture(&format!("{rest}{file}"));
        assert!(get("trip/a%20b.jpg").is_some());
        assert!(get("notes.txt").is_none(), "not a picture");
        assert!(get("../a.jpg").is_none());
        assert!(get("trip%2F..%2F..%2Fa.jpg").is_none());
        assert!(shared_picture("0/trip/a%20b.jpg").is_none(), "unknown name");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
