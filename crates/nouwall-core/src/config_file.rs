//! Reading and writing `config.toml` without losing what is on disk.
//!
//! People edit this file by hand while Nouwall runs. A typo must not throw
//! their settings away: loading reports what is wrong instead of returning
//! defaults, and saving first keeps a copy of a file it could not understand.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;
use toml::{Table, Value};

use crate::config::Config;
use crate::file_util::{with_suffix, write_atomic};
use crate::upgrade::keep_old_config;

#[derive(Debug, Error)]
pub enum ConfigError {
    /// The file may be fine but cannot be read right now; worth another try.
    #[error("cannot read config.toml: {0}")]
    Read(#[source] io::Error),
    #[error("config.toml is empty")]
    Empty,
    #[error("config.toml, line {line}: {message}")]
    Invalid { line: usize, message: String },
}

#[derive(Debug, Clone)]
pub struct ConfigFile {
    path: PathBuf,
}

impl ConfigFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    /// Read the settings. A missing file means a first start: defaults.
    pub fn load(&self) -> Result<Config, ConfigError> {
        match fs::read(&self.path) {
            Ok(bytes) => parse(&bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(ConfigError::Read(e)),
        }
    }

    /// Replace the file in one step. A file with content that does not load is
    /// copied next to it first; returns the path of that copy.
    pub fn save(&self, config: &Config) -> io::Result<Option<PathBuf>> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let kept = match fs::read(&self.path) {
            Ok(old) if matches!(parse(&old), Err(ConfigError::Invalid { .. })) => Some(self.keep_copy(&old)?),
            Ok(old) => {
                keep_old_config(&self.path, &old)?;
                None
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        write_atomic(&self.path, config.to_toml().as_bytes())?;
        Ok(kept)
    }

    /// Save `mine`, which started as `base`. When somebody else changed the file
    /// since `base` was read, their changes stay and only the differences between
    /// `base` and `mine` are added. Returns what the file holds now, and the copy
    /// of a file that did not load.
    pub fn save_changes(&self, base: &Config, mine: &Config) -> io::Result<(Config, Option<PathBuf>)> {
        let theirs = if self.exists() { self.load().ok() } else { None };
        let merged = theirs.filter(|t| t != base).and_then(|t| merge(base, mine, &t)).unwrap_or_else(|| mine.clone());
        let kept = self.save(&merged)?;
        Ok((merged, kept))
    }

    /// Copy to `config.toml.bak`, `config.toml.bak2`, ... without overwriting
    /// an earlier copy that has different content.
    fn keep_copy(&self, content: &[u8]) -> io::Result<PathBuf> {
        for n in 1..1000 {
            let path = with_suffix(&self.path, &if n == 1 { ".bak".to_string() } else { format!(".bak{n}") });
            match fs::read(&path) {
                Ok(old) if old == content => return Ok(path),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::write(&path, content)?;
                    return Ok(path);
                }
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("too many copies of config.toml"))
    }
}

/// `theirs` with everything that `mine` changed since `base`.
fn merge(base: &Config, mine: &Config, theirs: &Config) -> Option<Config> {
    let table = |c: &Config| Table::try_from(c).ok();
    merge_tables(&table(base)?, &table(mine)?, table(theirs)?).try_into().ok()
}

/// Lists count as one value: half of a playlist from each side is of no use.
fn merge_tables(base: &Table, mine: &Table, mut theirs: Table) -> Table {
    let empty = Table::new();
    for name in base.keys().chain(mine.keys().filter(|k| !base.contains_key(*k))) {
        let (old, new) = (base.get(name), mine.get(name));
        if old == new {
            continue;
        }
        let merged = match (new, theirs.remove(name)) {
            (Some(Value::Table(new)), Some(Value::Table(t))) => {
                Some(Value::Table(merge_tables(old.and_then(Value::as_table).unwrap_or(&empty), new, t)))
            }
            (new, _) => new.cloned(),
        };
        if let Some(v) = merged {
            theirs.insert(name.clone(), v);
        }
    }
    theirs
}

fn parse(bytes: &[u8]) -> Result<Config, ConfigError> {
    let text = std::str::from_utf8(bytes).map_err(|e| ConfigError::Invalid {
        line: line_at(bytes, e.valid_up_to()),
        message: "not UTF-8 text".into(),
    })?;
    // Notepad may add a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Err(ConfigError::Empty);
    }
    Config::parse(text).map_err(|e| ConfigError::Invalid {
        line: line_at(text.as_bytes(), e.span().map_or(0, |s| s.start)),
        message: e.message().to_string(),
    })
}

fn line_at(text: &[u8], offset: usize) -> usize {
    text.iter().take(offset).filter(|b| **b == b'\n').count() + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MonitorTarget;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("nouwall-config-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            Dir(d)
        }
        fn file(&self) -> ConfigFile {
            ConfigFile::new(self.0.join("nouwall").join("config.toml"))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn waves() -> Config {
        let mut c = Config::default();
        c.general.fps_cap = 30;
        c.assign(MonitorTarget::ALL, "waves");
        c
    }

    #[test]
    fn missing_file_is_a_first_start() {
        let d = Dir::new("missing");
        assert_eq!(d.file().load().unwrap(), Config::default());
        assert_eq!(d.file().save(&waves()).unwrap(), None);
        assert_eq!(d.file().load().unwrap(), waves());
        let names: Vec<_> = fs::read_dir(d.0.join("nouwall")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["config.toml"], "no temporary file left");
    }

    #[test]
    fn a_typo_is_reported_with_its_line_and_the_file_stays() {
        let d = Dir::new("typo");
        d.file().save(&waves()).unwrap();
        let broken = "[general]\nfps_cap = 30\nmute = yes\n";
        fs::write(d.file().path(), broken).unwrap();
        match d.file().load() {
            Err(ConfigError::Invalid { line, .. }) => assert_eq!(line, 3),
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_to_string(d.file().path()).unwrap(), broken);
    }

    #[test]
    fn saving_over_a_broken_file_keeps_every_different_copy() {
        let d = Dir::new("copies");
        d.file().save(&waves()).unwrap();
        let mut kept = Vec::new();
        for broken in ["first =", "second =", "first ="] {
            fs::write(d.file().path(), broken).unwrap();
            let copy = d.file().save(&waves()).unwrap().expect("a copy");
            assert_eq!(fs::read_to_string(&copy).unwrap(), broken);
            assert_eq!(d.file().load().unwrap(), waves());
            kept.push(copy.file_name().unwrap().to_string_lossy().into_owned());
        }
        assert_eq!(kept, ["config.toml.bak", "config.toml.bak2", "config.toml.bak"]);
    }

    #[test]
    fn a_hand_edit_since_the_last_look_survives_a_save() {
        let d = Dir::new("both");
        let base = waves();
        d.file().save(&base).unwrap();
        // In the editor: another frame rate, a hotkey and a picture folder.
        let mut theirs = base.clone();
        theirs.general.fps_cap = 24;
        theirs.hotkeys.next = "Ctrl+Alt+N".into();
        theirs.slideshow_folders.insert("trip".into(), "D:/trip".into());
        fs::write(d.file().path(), theirs.to_toml()).unwrap();
        // In the settings window: another wallpaper, no sound, one more folder.
        let mut mine = base.clone();
        mine.general.mute = !base.general.mute;
        mine.assign(MonitorTarget::ALL, "silk");
        mine.slideshow_folders.insert("home".into(), "D:/home".into());

        let (now, kept) = d.file().save_changes(&base, &mine).unwrap();
        assert_eq!((d.file().load().unwrap(), kept), (now.clone(), None));
        assert_eq!((now.general.fps_cap, now.general.mute), (24, mine.general.mute));
        assert_eq!((now.assignments, now.hotkeys), (mine.assignments, theirs.hotkeys));
        assert_eq!(now.slideshow_folders.keys().collect::<Vec<_>>(), ["home", "trip"]);
    }

    #[test]
    fn the_last_change_of_one_setting_wins_and_removed_ones_stay_away() {
        let d = Dir::new("same");
        let mut base = waves();
        base.slideshow_folders.insert("trip".into(), "D:/trip".into());
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        (mine.general.fps_cap, theirs.general.fps_cap) = (60, 24);
        mine.slideshow_folders.clear();
        theirs.general.mute = !base.general.mute;
        assert_eq!(merge(&base, &mine, &theirs).unwrap(), {
            let mut both = mine.clone();
            both.general.mute = theirs.general.mute;
            both
        });
        assert_eq!(merge(&base, &base, &theirs).unwrap(), theirs);
        // Nobody else touched it, it is gone, or it does not load.
        d.file().save(&base).unwrap();
        assert_eq!(d.file().save_changes(&base, &mine).unwrap(), (mine.clone(), None));
        fs::remove_file(d.file().path()).unwrap();
        assert_eq!(d.file().save_changes(&base, &mine).unwrap(), (mine.clone(), None));
        fs::write(d.file().path(), "fps_cap =").unwrap();
        let (now, kept) = d.file().save_changes(&base, &mine).unwrap();
        assert_eq!(now, mine);
        assert_eq!(fs::read_to_string(kept.unwrap()).unwrap(), "fps_cap =");
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_overwritten() {
        let d = Dir::new("unreadable");
        // A folder in its place stands in for any read error.
        fs::create_dir_all(d.file().path()).unwrap();
        assert!(matches!(d.file().load(), Err(ConfigError::Read(_))));
        assert!(d.file().save(&waves()).is_err());
    }

    #[test]
    fn half_written_and_oddly_encoded_files() {
        assert!(matches!(parse(b""), Err(ConfigError::Empty)));
        assert!(matches!(parse(b" \r\n"), Err(ConfigError::Empty)));
        assert!(matches!(parse(&[0; 64]), Err(ConfigError::Invalid { .. })), "zeros after a power cut");
        assert!(matches!(parse(b"[general]\n\xff"), Err(ConfigError::Invalid { line: 2, .. })));
        assert_eq!(parse("\u{feff}[general]\r\nfps_cap = 24\r\n".as_bytes()).unwrap().general.fps_cap, 24);
    }

    #[test]
    fn loads_a_config_from_0_1_0() {
        let text = include_str!("../tests/data/config-0.1.0.toml");
        let c = parse(text.as_bytes()).unwrap();
        assert_eq!(c.general.fps_cap, 30);
        assert!(!c.general.mute);
        assert_eq!(c.general.tier_override, Some(crate::Tier::Mid));
        assert_eq!(c.assignments.len(), 2);
    }
}
