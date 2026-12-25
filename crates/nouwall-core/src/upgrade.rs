//! Going from 0.1.0 to a newer version, and back.

use std::fs;
use std::io;
use std::path::Path;

/// Name of the copy, next to `config.toml`.
const COPY: &str = "config-0.1.0.toml";

/// Keep the `config.toml` that 0.1.0 wrote before the first change to it. `old`
/// is what the file at `path` holds. An earlier copy stays as it is.
pub fn keep_old_config(path: &Path, old: &[u8]) -> io::Result<()> {
    let copy = path.with_file_name(COPY);
    if copy.exists() || !is_from_0_1_0(old) {
        return Ok(());
    }
    fs::write(copy, old)
}

/// The file names no version, but every newer one also writes `appearance`.
fn is_from_0_1_0(config: &[u8]) -> bool {
    let table = std::str::from_utf8(config).ok().and_then(|t| t.trim_start_matches('\u{feff}').parse::<toml::Table>().ok());
    let general = table.as_ref().and_then(|t| t.get("general")?.as_table());
    general.is_some_and(|g| g.contains_key("fps_cap") && !g.contains_key("appearance"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, ConfigFile};

    const OLD: &str = include_str!("../tests/data/config-0.1.0.toml");

    #[test]
    fn tells_the_versions_apart() {
        assert!(is_from_0_1_0(OLD.as_bytes()));
        assert!(is_from_0_1_0(format!("\u{feff}{OLD}").as_bytes()));
        assert!(!is_from_0_1_0(Config::default().to_toml().as_bytes()));
        for other in ["", "[general", "general = 1", "[[assign]]\nmonitor = \"all\"\nwallpaper = \"a\"", "[general]\nspan = true"] {
            assert!(!is_from_0_1_0(other.as_bytes()), "{other}");
        }
    }

    #[test]
    fn the_first_save_keeps_the_old_file_once() {
        let dir = std::env::temp_dir().join(format!("nouwall-upgrade-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (file, copy) = (ConfigFile::new(dir.join("config.toml")), dir.join(COPY));
        fs::write(file.path(), OLD).unwrap();
        let config = file.load().unwrap();
        assert!(!copy.exists(), "reading changes nothing");
        assert_eq!(file.save(&config).unwrap(), None);
        assert_eq!(fs::read_to_string(&copy).unwrap(), OLD);
        // 0.1.0 ran again, and then the newer version.
        fs::write(file.path(), OLD.replace("fps_cap = 30", "fps_cap = 15")).unwrap();
        file.save(&config).unwrap();
        file.save(&config).unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), OLD, "the first copy stays");
        fs::remove_dir_all(&dir).unwrap();
    }
}
