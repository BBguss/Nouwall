//! Helpers shared by unit tests.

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

pub fn manifest(title: &str, kind: crate::Kind, entry: &str) -> crate::Manifest {
    crate::Manifest::new(title, kind, entry)
}
