//! File operations shared by the config and the library.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// `path` with something added to its file name.
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Replace a file in one step: after a crash or a power cut it holds either the
/// old or the new content, never a part.
pub fn write_atomic(path: &Path, content: &[u8]) -> io::Result<()> {
    // The process id keeps the engine and nouwallctl out of each other's way.
    let tmp = with_suffix(path, &format!(".{}.tmp", std::process::id()));
    let written = fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(content)?;
        f.sync_all()
    });
    written.and_then(|()| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}
