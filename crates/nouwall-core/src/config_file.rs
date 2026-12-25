//! Reading and writing `config.toml` without losing what is on disk.
//!
//! People edit this file by hand while Nouwall runs. A typo must not throw
//! their settings away: loading reports what is wrong instead of returning
//! defaults, and saving first keeps a copy of a file it could not understand.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::config::Config;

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
            Ok(_) => None,
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        // The process id keeps the engine and nouwallctl out of each other's way.
        let tmp = self.sibling(&format!(".{}.tmp", std::process::id()));
        let written = fs::File::create(&tmp).and_then(|mut f| {
            f.write_all(config.to_toml().as_bytes())?;
            f.sync_all()
        });
        if let Err(e) = written.and_then(|()| fs::rename(&tmp, &self.path)) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(kept)
    }

    /// Copy to `config.toml.bak`, `config.toml.bak2`, ... without overwriting
    /// an earlier copy that has different content.
    fn keep_copy(&self, content: &[u8]) -> io::Result<PathBuf> {
        for n in 1..1000 {
            let path = self.sibling(&if n == 1 { ".bak".to_string() } else { format!(".bak{n}") });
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

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = self.path.as_os_str().to_os_string();
        name.push(suffix);
        PathBuf::from(name)
    }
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
