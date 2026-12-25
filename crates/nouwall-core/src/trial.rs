//! Keeps a wallpaper that ends nouwall from doing it again at every start.
//!
//! A driver or a decoder can crash in a way nothing can catch. So before a
//! wallpaper starts for the first time, or after its files changed, its name goes
//! to disk; it goes away when the wallpaper shows. A name that is still there at
//! the next start belongs to a wallpaper that is held back until the user wants
//! to try again.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::cache::content_key;
use crate::file_util::write_atomic;
use crate::library::Entry;
use crate::manifest::Manifest;
use crate::watch::stamp;

/// What makes a wallpaper start in another way than before: its files, nouwall
/// itself and `system`, such as the graphics driver.
pub fn version(e: &Entry, system: &str) -> String {
    let m = &e.manifest;
    let mut parts = Manifest::new("", m.kind, m.entry.clone());
    (parts.params, parts.channels, parts.slideshow) = (m.params.clone(), m.channels.clone(), m.slideshow.clone());
    let files: Vec<_> = e.files().iter().map(|f| stamp(f)).collect();
    content_key(&[env!("CARGO_PKG_VERSION").as_bytes(), system.as_bytes(), parts.to_toml().as_bytes(), format!("{files:?}").as_bytes()])
}

/// A version of each wallpaper, by library id.
type Versions = BTreeMap<String, String>;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Starting now, for the first time.
    trying: Versions,
    /// Being read for the library.
    reading: Versions,
    /// nouwall ended while these started.
    held: Versions,
    /// nouwall ended while these were read. They may still play.
    unreadable: Versions,
    /// Proved to work.
    works: Versions,
    /// The end of nouwall means nothing any more.
    #[serde(skip)]
    closed: bool,
}

pub struct Trials {
    path: PathBuf,
    state: Mutex<State>,
    /// Hears about a file that cannot be written.
    warn: fn(String),
}

impl Trials {
    /// Take over what the last run left behind. A file that cannot be read only
    /// costs another trial.
    pub fn open(path: PathBuf, warn: fn(String)) -> Self {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut state: State = toml::from_str(&text).unwrap_or_default();
        let (trying, reading) = (std::mem::take(&mut state.trying), std::mem::take(&mut state.reading));
        let unfinished = !(trying.is_empty() && reading.is_empty());
        state.unreadable.extend(reading);
        state.held.extend(trying);
        let trials = Self { path, state: Mutex::new(state), warn };
        if unfinished {
            trials.save(&trials.lock());
        }
        trials
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, state: &State) {
        // Without the file there is no protection, but the wallpaper still works.
        if let Err(e) = write_atomic(&self.path, toml::to_string(state).unwrap_or_default().as_bytes()) {
            (self.warn)(format!("{}: {e}", self.path.display()));
        }
    }

    /// May this version of a wallpaper start? The first time its name is on disk
    /// before this returns.
    pub fn start(&self, id: &str, version: &str) -> bool {
        let mut s = self.lock();
        let is = |list: &Versions| list.get(id).is_some_and(|v| v == version);
        if is(&s.held) {
            return false;
        }
        if !is(&s.works) && !is(&s.trying) {
            // Another version than the one that was held back gets its chance.
            s.held.remove(id);
            s.trying.insert(id.into(), version.into());
            self.save(&s);
        }
        true
    }

    /// The same before its files are read for the library. Trying again does not
    /// help here: it would only take nouwall down once more. The library goes
    /// without what it would have learned.
    pub fn read(&self, id: &str, version: &str) -> bool {
        let mut s = self.lock();
        if s.closed || s.unreadable.get(id).is_some_and(|v| v == version) {
            return false;
        }
        s.unreadable.remove(id);
        s.reading.insert(id.into(), version.into());
        self.save(&s);
        true
    }

    /// It shows a picture.
    pub fn works(&self, id: &str) {
        let mut s = self.lock();
        if let Some(version) = s.trying.remove(id) {
            s.works.insert(id.into(), version);
            self.save(&s);
        }
    }

    /// It does not start any more: it reported an error, or something else is shown.
    pub fn gave_up(&self, id: &str) {
        let mut s = self.lock();
        if s.trying.remove(id).is_some() {
            self.save(&s);
        }
    }

    pub fn read_done(&self, id: &str) {
        let mut s = self.lock();
        if s.reading.remove(id).is_some() {
            self.save(&s);
        }
    }

    pub fn trying(&self) -> Vec<String> {
        self.lock().trying.keys().cloned().collect()
    }

    pub fn is_held(&self, id: &str) -> bool {
        self.lock().held.contains_key(id)
    }

    /// The user wants to see it. True when it was held back.
    pub fn try_again(&self, id: &str) -> bool {
        let mut s = self.lock();
        let held = s.held.remove(id).is_some();
        if held {
            self.save(&s);
        }
        held
    }

    /// Forget wallpapers that are gone. Goes to disk with the next change.
    pub fn keep(&self, exists: impl Fn(&str) -> bool) {
        let s = &mut *self.lock();
        for list in [&mut s.held, &mut s.unreadable, &mut s.works] {
            list.retain(|id, _| exists(id));
        }
    }

    /// nouwall ends in good order.
    pub fn close(&self) {
        let mut s = self.lock();
        s.closed = true;
        if !(s.trying.is_empty() && s.reading.is_empty()) {
            s.trying.clear();
            s.reading.clear();
            self.save(&s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::tmp;
    use std::path::Path;

    fn open(path: &Path) -> Trials {
        Trials::open(path.into(), |_| ())
    }

    fn folder() -> PathBuf {
        let dir = tmp("trial");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("trial.toml")
    }

    #[test]
    fn a_wallpaper_that_ended_nouwall_does_not_start_again() {
        let path = folder();
        let first = open(&path);
        assert!(first.start("bad", "1"));
        // No other call: the process is gone. This holds for every later start.
        for _ in 0..3 {
            let next = open(&path);
            assert!(next.is_held("bad") && !next.start("bad", "1"));
            assert!(next.start("good", "1"));
            next.works("good");
        }
        // One click, and it gets one more chance.
        let next = open(&path);
        assert!(next.try_again("bad") && !next.try_again("bad"));
        assert!(next.start("bad", "1") && !next.is_held("bad"));
        assert!(open(&path).is_held("bad"));
    }

    #[test]
    fn a_wallpaper_that_works_is_only_tried_once() {
        let path = folder();
        let first = open(&path);
        assert!(first.start("a", "1") && first.start("a", "1"));
        assert_eq!(first.trying(), ["a"]);
        first.works("a");
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        // Later starts do not even write.
        let next = open(&path);
        assert!(next.start("a", "1") && next.trying().is_empty());
        next.close();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), written);
        assert!(!open(&path).is_held("a"));
        // Changed files are something new.
        assert!(next.start("a", "2"));
        assert!(open(&path).is_held("a"));
    }

    #[test]
    fn a_changed_wallpaper_gets_another_chance() {
        let path = folder();
        open(&path).start("a", "1");
        let next = open(&path);
        assert!(!next.start("a", "1"));
        assert!(next.start("a", "2") && !next.is_held("a"));
    }

    #[test]
    fn errors_changes_and_a_normal_end_hold_nothing_back() {
        let path = folder();
        let first = open(&path);
        assert!(first.start("a", "1") && first.start("b", "1") && first.read("c", "1") && first.read("d", "1"));
        first.gave_up("a");
        first.read_done("c");
        assert!(open(&path).is_held("b"));
        // "a" did not show either, so it is still new.
        first.close();
        assert!(!first.read("e", "1"));
        let next = open(&path);
        assert!(["a", "b", "c", "d", "e"].iter().all(|id| !next.is_held(id)));
        assert!(next.start("a", "1"));
        assert_eq!(next.trying(), ["a"]);
    }

    #[test]
    fn reading_a_file_can_end_nouwall_too() {
        let path = folder();
        assert!(open(&path).read("film", "1"));
        let next = open(&path);
        // It may play although it cannot be read.
        assert!(!next.read("film", "1") && !next.is_held("film") && next.start("film", "1"));
        next.works("film");
        let next = open(&path);
        assert!(next.start("film", "1") && !next.read("film", "1"));
        assert!(next.read("film", "2"));
        // Starting it at the same time is a trial of its own.
        assert!(next.start("film", "2"));
        let next = open(&path);
        assert!(next.is_held("film") && !next.start("film", "2") && !next.read("film", "2"));
    }

    #[test]
    fn a_version_follows_what_a_start_depends_on() {
        let dir = folder().parent().unwrap().to_path_buf();
        std::fs::write(dir.join("a.glsl"), "1").unwrap();
        let entry = Entry { id: "a".into(), dir: dir.clone(), manifest: Manifest::new("A", crate::Kind::Shader, "a.glsl") };
        let first = version(&entry, "driver 1");
        let mut same = entry.clone();
        (same.manifest.title, same.manifest.favourite) = ("B".into(), true);
        assert_eq!(version(&same, "driver 1"), first);
        assert_ne!(version(&entry, "driver 2"), first);
        std::fs::write(dir.join("iChannel0.png"), "").unwrap();
        let picture = version(&entry, "driver 1");
        assert_ne!(picture, first);
        std::fs::write(dir.join("a.glsl"), "12").unwrap();
        assert_ne!(version(&entry, "driver 1"), picture);
    }

    #[test]
    fn a_broken_file_and_a_folder_without_access_do_not_stop_anything() {
        let path = folder();
        std::fs::write(&path, "trying = 3 [").unwrap();
        assert!(open(&path).start("a", "1"));
        assert!(open(Path::new("/no/such/folder/trial.toml")).start("a", "1"));
    }

    #[test]
    fn removed_wallpapers_are_forgotten() {
        let path = folder();
        open(&path).start("a", "1");
        let next = open(&path);
        next.keep(|id| id != "a");
        assert!(!next.is_held("a") && next.start("a", "1"));
    }
}
