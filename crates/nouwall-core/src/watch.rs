//! Notices when files of the wallpaper being edited change on disk. Editors
//! write in several steps, so a change counts once the files stayed the same
//! for a moment.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// How long the files must be quiet.
pub const QUIET: Duration = Duration::from_millis(250);

pub(crate) type Stamp = Option<(SystemTime, u64)>;

pub(crate) fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

#[derive(Debug)]
pub struct Watch {
    files: Vec<PathBuf>,
    /// State the running wallpaper was built from.
    used: Vec<Stamp>,
    /// Newer state and since when it is unchanged.
    seen: Option<(Vec<Stamp>, Instant)>,
}

impl Watch {
    /// `files` must be the ones just loaded; the first one is the entry file.
    pub fn new(files: Vec<PathBuf>) -> Self {
        let used = files.iter().map(|f| stamp(f)).collect();
        Self { files, used, seen: None }
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// True once for every finished change.
    pub fn poll(&mut self, now: Instant) -> bool {
        let stamps: Vec<Stamp> = self.files.iter().map(|f| stamp(f)).collect();
        self.update(stamps, now)
    }

    /// A change was seen and has not settled yet.
    pub fn is_settling(&self) -> bool {
        self.seen.is_some()
    }

    fn update(&mut self, stamps: Vec<Stamp>, now: Instant) -> bool {
        // Some editors delete the file and write a new one: wait for it.
        if stamps == self.used || stamps.first().is_none_or(Option::is_none) {
            self.seen = None;
            return false;
        }
        match &self.seen {
            Some((s, since)) if *s == stamps => {
                if now.saturating_duration_since(*since) < QUIET {
                    return false;
                }
                self.used = stamps;
                self.seen = None;
                true
            }
            _ => {
                self.seen = Some((stamps, now));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Stamp {
        Some((SystemTime::UNIX_EPOCH + Duration::from_secs(n), n))
    }

    fn watch() -> Watch {
        Watch { files: Vec::new(), used: vec![s(1), None], seen: None }
    }

    #[test]
    fn reports_a_change_once_after_it_settled() {
        let (mut w, t) = (watch(), Instant::now());
        let ms = |n| t + Duration::from_millis(n);
        assert!(!w.update(vec![s(1), None], ms(0)));
        assert!(!w.is_settling());
        assert!(!w.update(vec![s(2), None], ms(100)));
        assert!(w.is_settling());
        // Still being written.
        assert!(!w.update(vec![s(3), None], ms(300)));
        assert!(!w.update(vec![s(3), None], ms(400)));
        assert!(w.update(vec![s(3), None], ms(560)));
        assert!(!w.update(vec![s(3), None], ms(900)));
        // A channel image appeared.
        assert!(!w.update(vec![s(3), s(4)], ms(1000)));
        assert!(w.update(vec![s(3), s(4)], ms(1300)));
    }

    #[test]
    fn a_missing_or_restored_file_is_no_change() {
        let (mut w, t) = (watch(), Instant::now());
        for i in 0..5 {
            assert!(!w.update(vec![None, None], t + Duration::from_secs(i)));
        }
        assert!(!w.update(vec![s(1), None], t + Duration::from_secs(9)));
    }

    #[test]
    fn reads_real_files() {
        let dir = crate::testing::tmp("watch");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.glsl");
        std::fs::write(&f, b"1").unwrap();
        let mut w = Watch::new(vec![f.clone()]);
        let t = Instant::now();
        assert!(!w.poll(t));
        std::fs::write(&f, b"longer").unwrap();
        assert!(!w.poll(t));
        assert!(w.poll(t + QUIET));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
