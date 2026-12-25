//! Paths taken from files other people wrote (`wallpaper.toml`).
//!
//! A wallpaper folder can come from anywhere, so a path inside it must never be
//! able to name something outside it: another folder, another drive or a
//! network share (which Windows would contact with the user's credentials).

use std::path::{Path, PathBuf};

/// Turn a relative path from a manifest into a `PathBuf`, or `None` when it is
/// not a plain path below its folder. Both `/` and `\` separate components, on
/// every platform, so the answer does not depend on where the check runs.
pub fn relative(path: &str) -> Option<PathBuf> {
    if path.starts_with(['/', '\\']) {
        return None;
    }
    let mut out = PathBuf::new();
    for part in path.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if !is_plain_name(part) {
            return None;
        }
        out.push(part);
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Resolve `path` below `dir`. Links that lead out of `dir` are refused too.
pub fn inside(dir: &Path, path: &str) -> Option<PathBuf> {
    let full = dir.join(relative(path)?);
    if let (Ok(real), Ok(root)) = (full.canonicalize(), dir.canonicalize()) {
        if !real.starts_with(root) {
            return None;
        }
    }
    Some(full)
}

/// Like [`inside`], but only for a file that exists.
pub fn file_inside(dir: &Path, path: &str) -> Option<PathBuf> {
    inside(dir, path).filter(|p| p.is_file())
}

/// Like [`inside`], but only for a folder that exists. `"."` is `dir` itself.
pub fn folder_inside(dir: &Path, path: &str) -> Option<PathBuf> {
    if path == "." {
        return Some(dir.to_path_buf());
    }
    inside(dir, path).filter(|p| p.is_dir())
}

/// One file or folder name without a special meaning to Windows: no `..`, drive
/// letter, alternate data stream, device name, or trailing dot or space (which
/// Win32 strips, so `".. "` would turn into `".."`).
pub fn is_plain_name(name: &str) -> bool {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    if name.is_empty() || name.ends_with(['.', ' ']) {
        return false;
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':')) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let numbered = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).is_some_and(|n| {
        let mut chars = n.chars();
        matches!((chars.next(), chars.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
    });
    !DEVICES.contains(&stem.as_str()) && !numbered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_paths_pass() {
        assert_eq!(relative("main.glsl"), Some(PathBuf::from("main.glsl")));
        assert_eq!(relative("./site//index.html"), Some(PathBuf::from("site").join("index.html")));
        assert_eq!(relative(r"site\img\a.png"), Some(PathBuf::from("site").join("img").join("a.png")));
        assert!(relative("com10.mp4").is_some());
        assert!(relative("console.html").is_some());
    }

    #[test]
    fn special_names_are_refused() {
        for p in ["", ".", "/", "..", ".. /x", "a/..", "a/.../b", "C:x", "a:b", "NUL", "nul.txt", "a/CON", "com1.mp4", "lpt9", "x\0y", "trailing "] {
            assert_eq!(relative(p), None, "{p:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_out_of_the_folder_are_refused() {
        let root = std::env::temp_dir().join(format!("nouwall-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("wallpaper");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(root.join("secret.mp4"), b"x").unwrap();
        std::fs::write(dir.join("ok.mp4"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("secret.mp4"), dir.join("link.mp4")).unwrap();
        assert!(inside(&dir, "ok.mp4").is_some());
        assert!(inside(&dir, "missing.mp4").is_some());
        assert_eq!(inside(&dir, "link.mp4"), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
