//! When each wallpaper last came to a monitor, for sorting the library by use.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    /// What the monitors show. On disk too: showing the same after a restart is
    /// not a new use.
    shown: BTreeSet<String>,
    /// Unix seconds per library id.
    used: BTreeMap<String, u64>,
}

impl Recent {
    /// A broken file only costs the order of a list.
    pub fn parse(text: &str) -> Self {
        toml::from_str(text).unwrap_or_default()
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    /// Unix seconds, `None` when it was never on a monitor.
    pub fn last_used(&self, id: &str) -> Option<u64> {
        self.used.get(id).copied()
    }

    /// Take note of what the monitors show now. Returns true when a wallpaper came
    /// up that was not there before: only then there is something to save.
    pub fn note<'a>(&mut self, shown: impl IntoIterator<Item = &'a str>, now: u64, exists: impl Fn(&str) -> bool) -> bool {
        let shown: BTreeSet<String> = shown.into_iter().map(str::to_string).collect();
        // No monitor at all, for example while Explorer starts again.
        if shown.is_empty() {
            return false;
        }
        let new: Vec<String> = shown.difference(&self.shown).cloned().collect();
        self.shown = shown;
        if new.is_empty() {
            return false;
        }
        self.used.retain(|id, _| exists(id));
        self.used.extend(new.into_iter().map(|id| (id, now)));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every(_: &str) -> bool {
        true
    }

    #[test]
    fn a_change_is_noted_once() {
        let mut r = Recent::default();
        assert!(r.note(["silk", "dunes"], 100, every));
        // Every other look at the same wallpapers has nothing to save.
        assert!(!r.note(["dunes", "silk"], 160, every));
        assert!(r.note(["silk", "bokeh"], 200, every));
        assert_eq!(["silk", "dunes", "bokeh", "ocean"].map(|id| r.last_used(id)), [Some(100), Some(100), Some(200), None]);
        // The second monitor shows the same as the first now.
        assert!(!r.note(["silk", "silk"], 300, every));
        // And later the other one again.
        assert!(r.note(["silk", "bokeh"], 400, every));
        assert_eq!((r.last_used("silk"), r.last_used("bokeh")), (Some(100), Some(400)));
    }

    #[test]
    fn a_restart_is_not_a_new_use() {
        let mut r = Recent::default();
        r.note(["silk"], 100, every);
        let mut later = Recent::parse(&r.to_toml());
        assert_eq!(later, r);
        // The desktop is not there for a moment.
        assert!(!later.note([], 200, every));
        assert!(!later.note(["silk"], 201, every));
        assert_eq!(later.last_used("silk"), Some(100));
    }

    #[test]
    fn deleted_wallpapers_and_broken_files_leave_nothing_behind() {
        let mut r = Recent::default();
        r.note(["old"], 100, every);
        assert!(r.note(["silk"], 200, |id| id != "old"));
        assert_eq!(r.last_used("old"), None);
        assert_eq!(Recent::parse("used = 5"), Recent::default());
        assert_eq!(Recent::parse(""), Recent::default());
    }
}
