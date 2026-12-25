//! Saving the current frame as the normal Windows wallpaper.
//!
//! The journal remembers the wallpaper the user had before, so it can be put
//! back. Our own saved frames never replace that memory, however often the
//! frame is saved.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The Windows wallpaper of one monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    /// Monitor id as Windows names it for wallpapers; empty = all monitors.
    #[serde(default)]
    pub monitor: String,
    /// Path of the image; empty = a plain colour.
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Journal {
    /// What was set before nouwall saved its first frame.
    pub before: Vec<Picture>,
    /// How Windows fitted the image before (`DESKTOP_WALLPAPER_POSITION`).
    pub position: Option<i32>,
}

/// Compare paths the way Windows does.
fn same_folder(path: &str, dir: &Path) -> bool {
    let norm = |s: &str| s.replace('/', "\\").trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase();
    let (path, dir) = (norm(path), norm(&dir.to_string_lossy()));
    path.strip_prefix(&dir).is_some_and(|rest| rest.starts_with('\\'))
}

impl Journal {
    pub fn load(file: &Path) -> Self {
        std::fs::read_to_string(file).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, file)
    }

    /// Whether there is something to put back.
    pub fn can_restore(&self) -> bool {
        !self.before.is_empty()
    }

    /// Note what is set now, before a frame saved in `ours` replaces it. Returns
    /// true when the journal changed and must be saved *before* the wallpaper is
    /// touched.
    pub fn remember(&mut self, now: &[Picture], position: Option<i32>, ours: &Path) -> bool {
        let mut changed = false;
        for p in now.iter().filter(|p| !same_folder(&p.path, ours)) {
            // The user picked another wallpaper since: that one is theirs now.
            match self.before.iter_mut().find(|b| b.monitor == p.monitor) {
                Some(b) if b == p => {}
                Some(b) => {
                    b.clone_from(p);
                    changed = true;
                }
                None => {
                    self.before.push(p.clone());
                    changed = true;
                }
            }
        }
        if changed {
            self.position = position;
        }
        changed
    }
}

/// The picture that every monitor shows, when its file is still there. Setting it
/// once more changes nothing for the user; with anything else it would.
pub fn shared_picture(shown: &[Picture], exists: impl Fn(&Path) -> bool) -> Option<&str> {
    let path = shown.first()?.path.as_str();
    let same = shown.iter().all(|p| p.path.eq_ignore_ascii_case(path));
    (same && !path.is_empty() && exists(Path::new(path))).then_some(path)
}

/// File for the saved frame of one monitor. The name changes with every save:
/// Windows does not reload an image whose path stays the same.
pub fn frame_file(dir: &Path, monitor: usize, unix: u64) -> PathBuf {
    dir.join(format!("still-{monitor}-{unix}.png"))
}

/// Saved frames in `dir` that are not in `keep` any more.
pub fn outdated(dir: &Path, keep: &[PathBuf]) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let ours = |p: &PathBuf| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        name.starts_with("still-") && name.ends_with(".png") && !keep.contains(p)
    };
    read.flatten().map(|e| e.path()).filter(ours).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::tmp;

    const OURS: &str = r"C:\Users\a\AppData\Local\nouwall\stills";

    fn pic(monitor: &str, path: &str) -> Picture {
        Picture { monitor: monitor.into(), path: path.into() }
    }

    #[test]
    fn only_a_picture_on_every_monitor_can_be_set_again() {
        let beach = r"C:\Pictures\beach.jpg";
        let both = [pic("m1", beach), pic("m2", &beach.to_uppercase())];
        assert_eq!(shared_picture(&both, |p| p == Path::new(beach)), Some(beach));
        // The file is gone: Windows would show a plain colour instead.
        assert_eq!(shared_picture(&both, |_| false), None);
        // A plain colour, on every monitor or on one.
        assert_eq!(shared_picture(&[pic("m1", "")], |_| true), None);
        assert_eq!(shared_picture(&[pic("m1", beach), pic("m2", "")], |_| true), None);
        // Each monitor has its own: one picture would replace them all.
        assert_eq!(shared_picture(&[pic("m1", beach), pic("m2", r"C:\b.jpg")], |_| true), None);
        assert_eq!(shared_picture(&[], |_| true), None);
    }

    #[test]
    fn the_first_original_is_kept() {
        let mut j = Journal::default();
        let beach = [pic("m1", r"C:\Pictures\beach.jpg"), pic("m2", "")];
        assert!(j.remember(&beach, Some(4), Path::new(OURS)));
        // Saved again while our own frame is the wallpaper.
        let ours = [pic("m1", r"c:\users\A\appdata\local\nouwall\STILLS\still-0-1.png"), pic("m2", &format!(r"{OURS}\still-1-1.png"))];
        assert!(!j.remember(&ours, Some(2), Path::new(OURS)));
        assert_eq!((j.before.as_slice(), j.position), (beach.as_slice(), Some(4)));
    }

    #[test]
    fn a_new_choice_of_the_user_replaces_it() {
        let mut j = Journal::default();
        j.remember(&[pic("m1", r"C:\a.jpg")], Some(4), Path::new(OURS));
        assert!(j.remember(&[pic("m1", r"C:\b.jpg")], Some(3), Path::new(OURS)));
        assert_eq!((j.before.as_slice(), j.position), ([pic("m1", r"C:\b.jpg")].as_slice(), Some(3)));
    }

    #[test]
    fn similar_folder_names_are_not_ours() {
        assert!(!same_folder(&format!("{OURS}-mine\\a.png"), Path::new(OURS)));
        assert!(same_folder(&format!(r"\\?\{OURS}\a.png"), Path::new(OURS)));
    }

    #[test]
    fn journal_and_old_frames_on_disk() {
        let dir = tmp("still");
        let file = dir.join("still.toml");
        assert!(!Journal::load(&file).can_restore());
        let mut j = Journal::default();
        j.remember(&[pic("m1", r"C:\a.jpg")], None, &dir);
        j.save(&file).unwrap();
        assert_eq!(Journal::load(&file), j);
        std::fs::write(&file, "before = 3").unwrap();
        assert_eq!(Journal::load(&file), Journal::default());
        let (old, new) = (frame_file(&dir, 0, 1), frame_file(&dir, 0, 2));
        std::fs::write(&old, b"").unwrap();
        std::fs::write(&new, b"").unwrap();
        assert_eq!(outdated(&dir, &[new]), [old]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
