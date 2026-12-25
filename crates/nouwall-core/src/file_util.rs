//! File operations shared by the config and the library.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// `path` with something added to its file name.
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Where to write a file before it takes the place of `path`. Another name each
/// time: two threads, or the engine and nouwallctl, may write the same file at once.
pub fn temp_name(path: &Path) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    with_suffix(path, &format!(".{}-{n}.tmp", std::process::id()))
}

/// Replace a file in one step: after a crash or a power cut it holds either the
/// old or the new content, never a part.
pub fn write_atomic(path: &Path, content: &[u8]) -> io::Result<()> {
    let tmp = temp_name(path);
    let written = fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(content)?;
        f.sync_all()
    });
    written.and_then(|()| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Called with bytes done and bytes expected; return false to stop.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64) -> bool;

/// Why a [`Meter`] stopped; carried inside an `io::Error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Stopped {
    #[error("cancelled")]
    Cancelled,
    #[error("too large")]
    TooLarge,
    /// Far more data came out than an honest archive holds.
    #[error("unpacks to far more than its size")]
    Inflated,
}

impl Stopped {
    pub fn of(e: &io::Error) -> Option<Stopped> {
        e.get_ref()?.downcast_ref().copied()
    }
}

/// Copies files, reports progress and stops at the limits. It counts the bytes
/// that really pass, not what an archive says about itself.
pub struct Meter<'a> {
    done: u64,
    expected: u64,
    /// No more than this in total.
    pub max: u64,
    /// No more than this once the first 64 MB are through.
    pub max_from_archive: u64,
    progress: Progress<'a>,
}

impl<'a> Meter<'a> {
    pub fn new(expected: u64, progress: Progress<'a>) -> Self {
        Self { done: 0, expected, max: u64::MAX, max_from_archive: u64::MAX, progress }
    }

    pub fn copy(&mut self, from: &mut dyn Read, to: &mut dyn Write) -> io::Result<()> {
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = match from.read(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            self.done += n as u64;
            if self.done > self.max {
                return Err(io::Error::other(Stopped::TooLarge));
            }
            if self.done > (64 << 20) && self.done > self.max_from_archive {
                return Err(io::Error::other(Stopped::Inflated));
            }
            to.write_all(&buf[..n])?;
            if !(self.progress)(self.done, self.expected.max(self.done)) {
                return Err(io::Error::other(Stopped::Cancelled));
            }
            if n == 0 {
                return Ok(());
            }
        }
    }

    /// Write a new file. Fails when it exists: two names that Windows sees as
    /// one must not overwrite each other.
    pub fn write_file(&mut self, from: &mut dyn Read, to: &Path) -> io::Result<()> {
        let mut out = BufWriter::new(File::options().write(true).create_new(true).open(to)?);
        self.copy(from, &mut out)?;
        out.flush()
    }

    pub fn copy_file(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        self.write_file(&mut File::open(from)?, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::tmp;

    #[test]
    fn several_threads_can_replace_the_same_file() {
        let dir = tmp("atomic");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.toml");
        std::thread::scope(|s| {
            for n in 0..8u8 {
                let file = &file;
                // Windows may refuse while another one replaces it, but no thread
                // takes away the temporary file of another.
                let gone = |r: io::Result<()>| r.is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
                s.spawn(move || (0..50).for_each(|_| assert!(!gone(write_atomic(file, &[n; 5000])))));
            }
        });
        let last = fs::read(&file).unwrap();
        assert!(last.len() == 5000 && last.iter().all(|b| *b == last[0]), "from one of them, not a mixture");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temporary file left");
        fs::remove_dir_all(dir).unwrap();
    }
}
