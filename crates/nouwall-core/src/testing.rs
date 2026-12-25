//! Helpers shared by unit tests.

use crate::hardware::MonitorInfo;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// A folder path that does not exist yet, unique per call.
pub fn tmp(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("nouwall-test-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

/// A monitor whose id is unknown.
pub fn monitor(index: usize) -> MonitorInfo {
    MonitorInfo { index, primary: index == 0, ..MonitorInfo::placeholder() }
}
