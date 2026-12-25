//! Saving the current frame as the normal Windows wallpaper.
//!
//! The journal remembers the wallpaper the user had before, so it can be put
//! back. Our own saved frames never replace that memory, however often the
//! frame is saved. It comes with a copy of the picture: Windows often names a file
//! that it overwrites with the next wallpaper.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::file_util::write_atomic;

/// How the names of our files start.
const FRAME: &str = "still-";
const COPY: &str = "picture-";

/// What Windows shows behind the windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Pictures,
    /// Turned off: a plain colour on every monitor, whatever pictures are set.
    Plain,
    Slideshow,
}

impl Background {
    /// From the flags of `IDesktopWallpaper::GetStatus`.
    pub fn of(status: i32) -> Self {
        match status {
            0 => Background::Plain,
            s if s & 2 != 0 => Background::Slideshow,
            _ => Background::Pictures,
        }
    }
}

/// The Windows wallpaper of one monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    /// Monitor id as Windows names it for wallpapers; empty = all monitors.
    #[serde(default)]
    pub monitor: String,
    /// Path of the image; empty = a plain colour.
    #[serde(default)]
    pub path: String,
    /// Our copy of it; empty when there is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub copy: String,
}

impl Picture {
    pub fn new(monitor: &str, path: String) -> Self {
        Self { monitor: monitor.into(), path, copy: String::new() }
    }

    /// The file that still has this picture.
    pub fn file(&self) -> Option<&Path> {
        let (path, copy) = (Path::new(&self.path), Path::new(&self.copy));
        if copy.is_file() && !same_content(path, copy) {
            return Some(copy);
        }
        path.is_file().then_some(path)
    }
}

/// What Windows shows now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shown {
    pub pictures: Vec<Picture>,
    pub position: Option<i32>,
    /// See [`Background::Plain`].
    pub plain: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Journal {
    /// What was set before nouwall saved its first frame.
    pub before: Vec<Picture>,
    /// How Windows fitted the image before (`DESKTOP_WALLPAPER_POSITION`).
    pub position: Option<i32>,
    /// The background was turned off.
    pub plain: bool,
}

/// Paths that are the same to Windows are equal afterwards.
fn normal(path: &str) -> String {
    path.replace('/', "\\").trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase()
}

fn same_folder(path: &str, dir: &Path) -> bool {
    normal(path).strip_prefix(&normal(&dir.to_string_lossy())).is_some_and(|rest| rest.starts_with('\\'))
}

fn same_content(a: &Path, b: &Path) -> bool {
    let len = |p: &Path| p.metadata().ok().map(|m| m.len());
    len(a).is_some() && len(a) == len(b) && matches!((std::fs::read(a), std::fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

/// Copy a picture into `dir`, unless it is there already.
fn copy_picture(path: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    let data = std::fs::read(path)?;
    // Windows has pictures without an extension, but does not take them so.
    let kind = image::guess_format(&data).ok().and_then(|f| f.extensions_str().first().copied());
    let kind = kind.or(path.extension().and_then(|e| e.to_str())).unwrap_or("jpg");
    std::fs::create_dir_all(dir)?;
    let mut n = 1;
    loop {
        let copy = dir.join(format!("{COPY}{n}.{kind}"));
        if !copy.exists() {
            write_atomic(&copy, &data)?;
            return Ok(copy);
        }
        if same_content(&copy, path) {
            return Ok(copy);
        }
        n += 1;
    }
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
        !self.before.is_empty() || self.plain
    }

    /// Note what is set now, before a frame saved in `ours` replaces it, with a copy
    /// of the pictures in `copies`. Returns true when the journal changed and must
    /// be saved *before* the wallpaper is touched.
    pub fn remember(&mut self, now: &Shown, ours: &Path, copies: &Path) -> bool {
        // Turning the background off is a choice of the user as well.
        let mut changed = now.plain && !self.plain;
        for p in &now.pictures {
            let frame = same_folder(&p.path, ours);
            if frame && !now.plain {
                continue;
            }
            let path = if frame { String::new() } else { p.path.clone() };
            let file = Path::new(&path);
            let known = self.before.iter().position(|b| b.monitor == p.monitor);
            if known.is_some_and(|i| {
                let b = &self.before[i];
                b.path == path && (!file.is_file() || same_content(file, Path::new(&b.copy)))
            }) {
                continue;
            }
            // The user picked another wallpaper since: that one is theirs now.
            // Without a copy its path is better than nothing.
            let copy = copy_picture(file, copies).map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
            let new = Picture { monitor: p.monitor.clone(), path, copy };
            match known {
                Some(i) => self.before[i] = new,
                None => self.before.push(new),
            }
            changed = true;
        }
        if changed {
            (self.position, self.plain) = (now.position, now.plain);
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
    dir.join(format!("{FRAME}{monitor}-{unix}.png"))
}

/// Saved frames or copies in `dir` that are not in `keep` any more.
pub fn outdated(dir: &Path, keep: &[PathBuf]) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let keep: Vec<String> = keep.iter().map(|k| normal(&k.to_string_lossy())).collect();
    let ours = |p: &PathBuf| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let frame = name.starts_with(FRAME) && name.ends_with(".png");
        (frame || name.starts_with(COPY)) && !keep.contains(&normal(&p.to_string_lossy()))
    };
    read.flatten().map(|e| e.path()).filter(ours).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::tmp;

    const OURS: &str = r"C:\Users\a\AppData\Local\nouwall\stills";

    fn pic(monitor: &str, path: &str) -> Picture {
        Picture::new(monitor, path.into())
    }

    fn shown(pictures: &[Picture], position: i32) -> Shown {
        Shown { pictures: pictures.to_vec(), position: Some(position), plain: false }
    }

    /// Where no copies are made: the pictures in these tests are not there.
    fn nowhere() -> PathBuf {
        PathBuf::from("/nowhere")
    }

    #[test]
    fn a_plain_colour_and_a_slideshow_are_not_pictures() {
        assert_eq!([0, 1, 2, 3, 4, 7].map(Background::of), {
            use Background::*;
            [Plain, Pictures, Slideshow, Slideshow, Pictures, Slideshow]
        });
    }

    #[test]
    fn a_picture_that_windows_overwrites_can_be_put_back() {
        let dir = tmp("still-copy");
        let (ours, copies) = (dir.join("stills"), dir.join("before"));
        std::fs::create_dir_all(&dir).unwrap();
        // The file has no extension, but is a PNG.
        let (beach, other) = (b"\x89PNG\r\n\x1a\nbeach".as_slice(), b"\xFF\xD8\xFFother".as_slice());
        let theirs = dir.join("TranscodedWallpaper");
        std::fs::write(&theirs, beach).unwrap();
        let path = theirs.to_string_lossy().into_owned();
        let both = shown(&[pic("m1", &path), pic("m2", &path)], 4);
        let mut j = Journal::default();
        assert!(j.remember(&both, &ours, &copies));
        let copy = copies.join("picture-1.png");
        assert_eq!((j.before[0].copy.as_str(), &j.before[1].copy), (copy.to_str().unwrap(), &j.before[0].copy));
        assert_eq!(j.before[0].file(), Some(theirs.as_path()), "the file of the user, as long as it is the same");
        assert!(!j.remember(&both, &ours, &copies), "nothing new");

        std::fs::write(&theirs, b"our frame").unwrap();
        assert_eq!(j.before[0].file(), Some(copy.as_path()));
        std::fs::remove_file(&theirs).unwrap();
        assert_eq!(std::fs::read(j.before[0].file().unwrap()).unwrap(), beach);
        assert!(!j.remember(&both, &ours, &copies), "the copy is not lost with the file");

        // Another picture under the same name.
        std::fs::write(&theirs, other).unwrap();
        assert!(j.remember(&shown(&[pic("m1", &path)], 4), &ours, &copies));
        assert_eq!(j.before[0].copy, copies.join("picture-1.jpg").to_string_lossy());
        assert_eq!(outdated(&copies, &[PathBuf::from(&j.before[0].copy)]), [copy.as_path()]);

        // Put back from the copy, which is then what Windows shows.
        let path = copy.to_string_lossy().into_owned();
        let mut j = Journal::default();
        assert!(j.remember(&shown(&[pic("m1", &path)], 4), &ours, &copies));
        assert_eq!((&j.before[0].path, &j.before[0].copy), (&path, &path), "no copy of the copy");
        std::fs::remove_file(&copy).unwrap();
        assert_eq!(j.before[0].file(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_background_that_is_off_is_remembered_as_that() {
        let mut j = Journal::default();
        let ours = format!(r"{OURS}\still-0-1.png");
        let off = |path: &str| Shown { plain: true, ..shown(&[pic("m1", path)], 4) };
        assert!(j.remember(&off(r"C:\old.jpg"), Path::new(OURS), &nowhere()));
        assert!(j.plain && j.before[0].path == r"C:\old.jpg");
        assert!(!j.remember(&shown(&[pic("m1", &ours)], 4), Path::new(OURS), &nowhere()));
        assert!(j.plain, "our own frame does not change it");
        assert!(j.remember(&shown(&[pic("m1", r"C:\new.jpg")], 4), Path::new(OURS), &nowhere()));
        assert!(!j.plain, "a new picture does");
        // Turned off while our frame was the wallpaper.
        assert!(j.remember(&off(&ours), Path::new(OURS), &nowhere()));
        assert!(j.plain && j.before == [pic("m1", "")]);
    }

    #[test]
    fn journals_without_copies_still_load() {
        let dir = tmp("still-old");
        std::fs::create_dir_all(&dir).unwrap();
        let (file, beach) = (dir.join("still.toml"), dir.join("beach.jpg"));
        std::fs::write(&beach, b"beach").unwrap();
        std::fs::write(&file, format!("position = 4\n\n[[before]]\nmonitor = \"m1\"\npath = '{}'\n", beach.display())).unwrap();
        let j = Journal::load(&file);
        assert_eq!((j.position, j.plain, j.before[0].file()), (Some(4), false, Some(beach.as_path())));
        std::fs::remove_dir_all(dir).unwrap();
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
        assert!(j.remember(&shown(&beach, 4), Path::new(OURS), &nowhere()));
        // Saved again while our own frame is the wallpaper.
        let ours = [pic("m1", r"c:\users\A\appdata\local\nouwall\STILLS\still-0-1.png"), pic("m2", &format!(r"{OURS}\still-1-1.png"))];
        assert!(!j.remember(&shown(&ours, 2), Path::new(OURS), &nowhere()));
        assert_eq!((j.before.as_slice(), j.position), (beach.as_slice(), Some(4)));
    }

    #[test]
    fn a_new_choice_of_the_user_replaces_it() {
        let mut j = Journal::default();
        j.remember(&shown(&[pic("m1", r"C:\a.jpg")], 4), Path::new(OURS), &nowhere());
        assert!(j.remember(&shown(&[pic("m1", r"C:\b.jpg")], 3), Path::new(OURS), &nowhere()));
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
        j.remember(&Shown { plain: true, ..shown(&[pic("m1", r"C:\a.jpg")], 4) }, &dir, &nowhere());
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
