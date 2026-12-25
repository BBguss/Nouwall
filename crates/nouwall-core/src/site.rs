//! The files of a web wallpaper as a small website of its own.
//!
//! A page opened from `file://` may name any file, also on another computer, and
//! Windows then signs in there. Under an address of its own a page only has what
//! is in its folder. The address stays the same between starts, so a page finds
//! again what it stored in the browser.

use std::path::{Path, PathBuf};

use crate::cache::content_key;
use crate::safe_path;

#[derive(Debug, Clone)]
pub struct Site {
    name: String,
    folder: PathBuf,
}

impl Site {
    /// For the wallpaper `id` with its files in `folder`.
    pub fn new(id: &str, folder: &Path) -> Self {
        Site { name: format!("w{}", content_key(&[b"site", id.as_bytes()])), folder: folder.to_path_buf() }
    }

    /// The first part of the host name.
    pub fn name(&self) -> &str {
        &self.name
    }

    fn origin(&self) -> String {
        format!("http://{}.localhost/", self.name)
    }

    /// Address of `entry`, a path as it stands in `wallpaper.toml`.
    pub fn address(&self, entry: &str) -> String {
        let mut out = self.origin();
        for b in entry.replace('\\', "/").trim_start_matches('/').bytes() {
            match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b'~' => out.push(b.into()),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
        out
    }

    /// Whether the page may go to `url`: only to other pages of its own.
    pub fn may_open(&self, url: &str) -> bool {
        url == "about:blank" || url.strip_prefix("blob:").unwrap_or(url).starts_with(&self.origin())
    }

    /// The file behind the path of an address, when it is inside the folder.
    pub fn file(&self, path: &str) -> Option<PathBuf> {
        safe_path::file_inside(&self.folder, &percent_decode(path.strip_prefix('/')?))
    }
}

/// Undo `%20` and the like.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let digit = |at: usize| bytes.get(at).and_then(|b| char::from(*b).to_digit(16));
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], digit(i + 1), digit(i + 2)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `mime` for this content. Pages in an older encoding name it themselves, and a
/// `charset` from here would win over that.
pub fn content_type<'a>(mime: &'a str, content: &[u8]) -> &'a str {
    match mime.split_once(';') {
        Some((plain, _)) if std::str::from_utf8(content).is_err() => plain,
        _ => mime,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn every_wallpaper_has_an_address_of_its_own() {
        let site = |id| Site::new(id, Path::new("x"));
        assert_eq!(site("clock").name(), site("clock").name());
        assert_ne!(site("clock").name(), site("rain").name());
        let name = site("clock").name().to_string();
        assert!(name.len() == 33 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()), "{name}");
        assert_eq!(site("clock").address("sub\\my page#1.html"), format!("http://{name}.localhost/sub/my%20page%231.html"));
        assert_eq!(site("clock").address("jam é.html"), format!("http://{name}.localhost/jam%20%C3%A9.html"));
    }

    #[test]
    fn a_page_stays_on_its_own_address() {
        let site = Site::new("clock", Path::new("x"));
        let home = site.address("");
        for ok in [&home, &format!("{home}two.html?a=1#b"), &format!("blob:{home}1-2"), "about:blank"] {
            assert!(site.may_open(ok), "{ok}");
        }
        let other = Site::new("rain", Path::new("x")).address("index.html");
        let longer = home.replace(".localhost/", ".localhost.example.com/");
        for no in [&other, &longer, &format!("http://{}.localhost@example.com/", site.name()), "https://example.com/", "file://server/share/x.png"] {
            assert!(!site.may_open(no), "{no}");
        }
    }

    #[test]
    fn only_files_of_the_folder_are_served() {
        let root = std::env::temp_dir().join(format!("nouwall-site-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("page/font s")).unwrap();
        fs::write(root.join("secret.txt"), "x").unwrap();
        fs::write(root.join("page/index.html"), "x").unwrap();
        fs::write(root.join("page/font s/é.woff2"), "x").unwrap();
        let site = Site::new("page", &root.join("page"));
        assert_eq!(site.file("/index.html"), Some(root.join("page/index.html")));
        assert_eq!(site.file("/font%20s/%C3%A9.woff2"), Some(root.join("page/font s/é.woff2")));
        for no in ["/", "", "/none.html", "/font%20s", "/../secret.txt", "/%2e%2e/secret.txt", "/font%20s/..%5C..%5C..%5Csecret.txt", "//server/share/x.png", "/C:/x"] {
            assert_eq!(site.file(no), None, "{no}");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn decodes() {
        assert_eq!(percent_decode("my%20clip.mp4"), "my clip.mp4");
        assert_eq!(percent_decode("%41"), "A");
        for broken in ["a%2", "%", "%zz", "%aé", "100%"] {
            assert_eq!(percent_decode(broken), broken);
        }
    }

    #[test]
    fn an_old_encoding_is_left_to_the_page() {
        let html = "text/html; charset=utf-8";
        assert_eq!(content_type(html, "é".as_bytes()), html);
        assert_eq!(content_type(html, b"<meta charset=iso-8859-1>\xe9"), "text/html");
        assert_eq!(content_type("image/png", b"\x89PNG"), "image/png");
    }
}
