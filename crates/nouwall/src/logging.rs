//! Minimal file logger (`%LOCALAPPDATA%\nouwall\nouwall.log`), also echoed to
//! stderr for the console front-end.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};
use nouwall_core::timing::RepeatFilter;

use crate::paths;

const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// The same warning or error is written at most once in this period.
const REPEAT_EVERY: Duration = Duration::from_secs(60);

struct LogFile {
    path: PathBuf,
    file: Option<File>,
    written: u64,
}

impl LogFile {
    fn open(path: PathBuf) -> Self {
        let mut log = Self { path, file: None, written: 0 };
        if fs::metadata(&log.path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
            log.rotate();
        }
        log.reopen();
        log
    }

    fn reopen(&mut self) {
        self.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        self.written = self.file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
    }

    fn rotate(&mut self) {
        self.file = None;
        let _ = fs::rename(&self.path, old_log(&self.path));
    }

    fn write(&mut self, line: &str) {
        if self.written > MAX_LOG_BYTES {
            self.rotate();
            self.reopen();
            // If another process holds the file, keep using it and try again later.
            self.written = 0;
        }
        if let Some(f) = self.file.as_mut() {
            if f.write_all(line.as_bytes()).is_ok() {
                self.written += line.len() as u64;
            }
        }
    }
}

fn old_log(path: &Path) -> PathBuf {
    path.with_extension("log.old")
}

struct Logger {
    file: Mutex<LogFile>,
    repeats: Mutex<RepeatFilter<u64>>,
    echo: bool,
}

impl Logger {
    /// How many times this record was held back, or `None` to hold it back too.
    fn held_back(&self, r: &Record) -> Option<u32> {
        if r.level() > log::Level::Warn {
            return Some(0);
        }
        let mut h = DefaultHasher::new();
        (r.level(), r.target(), r.args().to_string()).hash(&mut h);
        self.repeats.lock().map_or(Some(0), |mut f| f.pass(h.finish(), Instant::now()))
    }
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        m.level() <= log::Level::Debug && (m.target().starts_with("nouwall") || m.level() <= log::Level::Warn)
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let Some(held) = self.held_back(r) else { return };
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
        let again = if held > 0 { format!(" (and {held} more times)") } else { String::new() };
        let line = format!("{h:02}:{m:02}:{s:02}Z {:<5} {}: {}{again}\n", r.level(), r.target(), r.args());
        if let Ok(mut f) = self.file.lock() {
            f.write(&line);
        }
        if self.echo {
            eprint!("{line}");
        }
    }

    fn flush(&self) {
        if let Ok(mut f) = self.file.lock() {
            if let Some(f) = f.file.as_mut() {
                let _ = f.flush();
            }
        }
    }
}

pub fn init(echo: bool, verbose: bool) {
    let path = paths::log_file();
    let _ = fs::create_dir_all(paths::local_dir());
    let logger = Box::new(Logger {
        file: Mutex::new(LogFile::open(path)),
        repeats: Mutex::new(RepeatFilter::new(REPEAT_EVERY)),
        echo,
    });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(if verbose { LevelFilter::Debug } else { LevelFilter::Info });
    }
    std::panic::set_hook(Box::new(|info| {
        log::error!("panic: {info}");
        log::logger().flush();
    }));
}
