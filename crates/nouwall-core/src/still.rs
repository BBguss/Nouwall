//! Saving the current frame as the normal Windows wallpaper.
//!
//! The journal remembers the wallpaper the user had before, so it can be put
//! back. Our own saved frames never replace that memory, however often the
//! frame is saved. It comes with a copy of the picture: Windows often names a file
//! that it overwrites with the next wallpaper, or one that is not there any more.

use std::io;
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
    /// A slideshow or Spotlight. Setting a picture would end it, and it could not
    /// be put back.
    Changing,
}

impl Background {
    /// From the flags of `IDesktopWallpaper::GetStatus` and the `BackgroundType` of
    /// the registry: only that one tells Spotlight from a picture.
    pub fn of(status: i32, kind: Option<u32>) -> Self {
        match status {
            _ if kind == Some(3) => Background::Changing,
            s if s & 2 != 0 => Background::Changing,
            0 => Background::Plain,
            _ => Background::Pictures,
        }
    }
}

/// The Windows wallpaper of one monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    /// Monitor id as Windows names it for wallpapers.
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

    pub fn is_on(&self, monitor: &str) -> bool {
        self.monitor.eq_ignore_ascii_case(monitor)
    }

    /// A picture of the user, not a frame from `ours`.
    fn is_own(&self, ours: &Path) -> bool {
        !self.path.is_empty() && !same_folder(&self.path, ours)
    }

    /// It has a copy of what is at `path`, or was there before the file went away.
    fn is_copy_of(&self, path: &str) -> bool {
        let (file, copy) = (Path::new(path), Path::new(&self.copy));
        self.path == path && copy.is_file() && (!file.is_file() || same_content(file, copy))
    }
}

/// What Windows shows now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub pictures: Vec<Picture>,
    pub position: Option<i32>,
    pub background: Background,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Journal {
    /// What was set before nouwall saved its first frame.
    pub before: Vec<Picture>,
    /// Pictures that were set as well, but not seen: the background was turned off.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub behind: Vec<Picture>,
    /// How Windows fitted the image before (`DESKTOP_WALLPAPER_POSITION`).
    pub position: Option<i32>,
    /// The background was turned off.
    pub plain: bool,
}

/// The wallpaper of the user cannot be copied, so it could not be put back later.
#[derive(Debug, thiserror::Error)]
#[error("{path}: {source}")]
pub struct NoCopy {
    pub path: String,
    pub source: io::Error,
}

/// What to do to put the earlier wallpaper back.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PutBack {
    /// Take the pictures off every monitor: all of them had the colour. When the
    /// background was off, turn it off again.
    pub clear: bool,
    /// Otherwise what these monitors had. The others stay as they are.
    pub monitors: Vec<Picture>,
    /// Set these again once the background is off, so that nobody sees them.
    pub behind: Vec<Picture>,
    pub position: Option<i32>,
    /// The user chose something else for a monitor since, and that stays.
    pub kept: bool,
    /// For later: these have our frame, but the background is turned off.
    pub hidden: Vec<Picture>,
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
fn copy_picture(path: &Path, dir: &Path) -> io::Result<PathBuf> {
    let data = std::fs::read(path)?;
    if same_folder(&path.to_string_lossy(), dir) {
        return Ok(path.into());
    }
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

/// A copy that Windows itself keeps of a wallpaper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cached {
    file: PathBuf,
    names: Vec<String>,
}

impl Cached {
    /// `value` is what the registry says about `file`: a few numbers, the path of
    /// the picture and, when every monitor has its own, the name of the monitor.
    pub fn new(file: PathBuf, value: &[u8]) -> Self {
        let text: Vec<u16> = value.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let names = text.split(|c| *c == 0).filter(|s| !s.is_empty()).map(|s| normal(&String::from_utf16_lossy(s)));
        Self { file, names: names.collect() }
    }

    /// A number may stand right in front of a name.
    fn names(&self, what: &str) -> bool {
        !what.is_empty() && self.names.iter().any(|n| n.ends_with(&normal(what)))
    }
}

/// The copy that Windows has of this picture, if possible the one for its monitor.
pub fn cached<'a>(p: &Picture, all: &'a [Cached]) -> Option<&'a Path> {
    let of_it = || all.iter().filter(|c| c.names(&p.path) && c.file.is_file());
    of_it().find(|c| c.names(&p.monitor)).or_else(|| of_it().next()).map(|c| c.file.as_path())
}

impl Journal {
    /// Empty when there is no file. An error means that it may be fine but cannot be
    /// read now: nothing it names may be deleted or written over.
    pub fn load(file: &Path) -> io::Result<Self> {
        match std::fs::read(file) {
            Ok(text) => Ok(toml::from_str::<Self>(&String::from_utf8_lossy(&text)).unwrap_or_default().sorted()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Older journals have the pictures behind the colour among those that were seen.
    fn sorted(mut self) -> Self {
        for b in self.before.iter_mut().filter(|b| self.plain && !b.path.is_empty()) {
            let seen = Picture::new(&b.monitor, String::new());
            self.behind.push(std::mem::replace(b, seen));
        }
        self
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_atomic(file, toml::to_string_pretty(self).map_err(io::Error::other)?.as_bytes())
    }

    /// Whether there is something to put back.
    pub fn can_restore(&self) -> bool {
        !self.before.is_empty() || self.plain
    }

    /// Note what is set now, before a frame saved in `ours` replaces it, with a copy
    /// of the pictures in `copies`; `cached` finds the one Windows has when the file
    /// is gone. Returns true when the journal changed and must be saved *before* the
    /// wallpaper is touched. With an error it stays as it was, and so must the wallpaper.
    pub fn remember(&mut self, now: &Shown, ours: &Path, copies: &Path, cached: impl Fn(&Picture) -> Option<PathBuf>) -> Result<bool, NoCopy> {
        let plain = now.background == Background::Plain;
        // Turning the background off is a choice of the user as well, for all monitors.
        let mut before = if plain && !self.plain { Vec::new() } else { self.before.clone() };
        let copy = |p: &Picture| {
            let copy = copy_picture(Path::new(&p.path), copies).or_else(|e| cached(p).map_or(Err(e), |c| copy_picture(&c, copies)));
            copy.map(|c| Picture { copy: c.to_string_lossy().into_owned(), ..p.clone() })
        };
        for p in &now.pictures {
            if !plain && same_folder(&p.path, ours) {
                continue;
            }
            let known = before.iter().position(|b| b.is_on(&p.monitor));
            let mut new = Picture::new(&p.monitor, String::new());
            if !plain && !p.path.is_empty() {
                if known.is_some_and(|i| before[i].is_copy_of(&p.path)) {
                    continue;
                }
                // The user picked another wallpaper since: that one is theirs now.
                new = copy(p).map_err(|source| NoCopy { path: p.path.clone(), source })?;
            }
            match known {
                Some(i) => before[i] = new,
                None => before.push(new),
            }
        }
        let chosen = (plain && !self.plain) || before != self.before;
        let behind = match plain {
            true => self.behind_colour(now, ours, copy),
            // With a picture on the screen, what was behind the colour is history.
            false if chosen => Vec::new(),
            false => self.behind.clone(),
        };
        let changed = chosen || behind != self.behind;
        if changed {
            let position = if chosen { now.position } else { self.position };
            *self = Self { before, behind, position, plain };
        }
        Ok(changed)
    }

    /// The pictures of the user that are set while the background is off. Nobody sees
    /// them, so one that cannot be copied is no reason to refuse.
    fn behind_colour(&self, now: &Shown, ours: &Path, copy: impl Fn(&Picture) -> io::Result<Picture>) -> Vec<Picture> {
        // Where Windows has our frame or names nothing, it is what we know already.
        let known = if self.plain { &self.behind } else { &self.before };
        let mut behind: Vec<Picture> = known.iter().filter(|b| !b.path.is_empty()).cloned().collect();
        for p in now.pictures.iter().filter(|p| p.is_own(ours)) {
            let known = behind.iter().position(|b| b.is_on(&p.monitor));
            if known.is_some_and(|i| behind[i].is_copy_of(&p.path)) {
                continue;
            }
            let new = copy(p).unwrap_or_else(|_| p.clone());
            match known {
                Some(i) => behind[i] = new,
                None => behind.push(new),
            }
        }
        behind
    }

    /// How to put back what was there. `now` has every monitor that Windows knows;
    /// only those that show a frame from `ours` change. When the background was off, a
    /// monitor that is not `connected` has no say in turning it off again.
    pub fn put_back(&self, now: &Shown, ours: &Path, connected: impl Fn(&str) -> bool) -> PutBack {
        let is_frame = |p: &Picture| now.background == Background::Pictures && same_folder(&p.path, ours);
        let any = now.pictures.iter().any(|p| connected(&p.monitor));
        let is_away = |p: &Picture| self.plain && any && !connected(&p.monitor);
        let mut back = PutBack::default();
        for old in &self.before {
            // Windows forgot this monitor, and our frame with it.
            let Some(shown) = now.pictures.iter().find(|p| p.is_on(&old.monitor)) else { continue };
            if is_frame(shown) {
                back.monitors.push(old.clone());
                continue;
            }
            // Perhaps the last attempt came this far.
            let is_back = match now.background {
                Background::Pictures => {
                    let same = |p: &str| normal(p) == normal(&shown.path);
                    same(&old.path) || !old.copy.is_empty() && same(&old.copy)
                }
                Background::Plain => old.path.is_empty(),
                Background::Changing => false,
            };
            back.kept |= !is_back && !is_away(shown);
            if !is_back && now.background == Background::Plain && same_folder(&shown.path, ours) {
                back.hidden.push(old.clone());
            }
        }
        // The colour without any picture is there for all monitors or for none.
        let free = now.pictures.iter().all(|p| p.path.is_empty() || is_frame(p) || is_away(p));
        back.clear = !back.monitors.is_empty() && back.monitors.iter().all(|m| m.path.is_empty()) && free;
        // Whatever is set may be seen for a moment, so nothing of the user can stay.
        let empty = now.background != Background::Changing && now.pictures.iter().all(|p| !p.is_own(ours));
        if self.plain && (back.clear || empty) {
            let behind = now.pictures.iter().filter_map(|p| {
                let known = self.behind.iter().find(|b| b.is_on(&p.monitor));
                match p.is_own(ours) {
                    false => known,
                    // Of a monitor that is away: it is cleared with the others.
                    true => known.filter(|b| normal(&b.path) == normal(&p.path)).or(Some(p)),
                }
            });
            back.behind = behind.cloned().collect();
            back.clear |= !back.behind.is_empty();
        }
        // The way pictures are fitted is the same everywhere, also for what stays.
        back.position = self.position.filter(|_| !back.kept);
        back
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

/// A picture of nothing but `colour` (`0xBBGGRR`) for a monitor without a wallpaper,
/// while another one shows our frame. It belongs to the frames in `dir`.
pub fn colour_frame(dir: &Path, colour: u32) -> io::Result<PathBuf> {
    save_colour(dir.join(format!("{FRAME}colour-{colour:06x}.png")), colour)
}

/// The same for a monitor that gets its colour back while another one has a picture
/// of the user. It belongs to the copies in `dir` and is the wallpaper of the user.
pub fn colour_copy(dir: &Path, colour: u32) -> io::Result<PathBuf> {
    save_colour(dir.join(format!("{COPY}colour-{colour:06x}.png")), colour)
}

fn save_colour(file: PathBuf, colour: u32) -> io::Result<PathBuf> {
    const SIDE: u32 = 64;
    let [r, g, b, _] = colour.to_le_bytes();
    let rgba = [r, g, b, 255].repeat((SIDE * SIDE) as usize);
    crate::picture::Picture { width: SIDE, height: SIDE, rgba }.save_png(&file)?;
    Ok(file)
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

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nbeach";
    const JPG: &[u8] = b"\xFF\xD8\xFFother";

    /// The folders on disk, and what Windows shows.
    struct Desk {
        dir: PathBuf,
        journal: Journal,
    }

    impl Desk {
        fn new(name: &str) -> Self {
            let dir = tmp(name);
            std::fs::create_dir_all(&dir).unwrap();
            Self { dir, journal: Journal::default() }
        }

        fn ours(&self) -> PathBuf {
            self.dir.join("stills")
        }

        fn copies(&self) -> PathBuf {
            self.dir.join("before")
        }

        /// A picture of the user.
        fn file(&self, name: &str, data: &[u8]) -> String {
            let path = self.dir.join(name);
            std::fs::write(&path, data).unwrap();
            path.to_string_lossy().into_owned()
        }

        fn frame(&self, n: usize) -> String {
            frame_file(&self.ours(), n, 1).to_string_lossy().into_owned()
        }

        fn remember(&mut self, now: &Shown) -> Result<bool, NoCopy> {
            let (ours, copies) = (self.ours(), self.copies());
            self.journal.remember(now, &ours, &copies, |_| None)
        }

        fn put_back(&self, now: &Shown) -> PutBack {
            self.put_back_on(now, &["m1", "m2", "m3"])
        }

        fn put_back_on(&self, now: &Shown, connected: &[&str]) -> PutBack {
            self.journal.put_back(now, &self.ours(), |m| connected.contains(&m))
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn pic(monitor: &str, path: &str) -> Picture {
        Picture::new(monitor, path.into())
    }

    fn shown(pictures: &[(&str, &str)], position: i32) -> Shown {
        let pictures = pictures.iter().map(|(m, p)| pic(m, p)).collect();
        Shown { pictures, position: Some(position), background: Background::Pictures }
    }

    fn off(monitors: &[&str]) -> Shown {
        let pictures = monitors.iter().map(|m| pic(m, "")).collect();
        Shown { pictures, position: Some(4), background: Background::Plain }
    }

    fn paths(pictures: &[Picture]) -> Vec<(&str, &str)> {
        pictures.iter().map(|p| (p.monitor.as_str(), p.path.as_str())).collect()
    }

    #[test]
    fn a_colour_a_slideshow_and_spotlight_are_not_pictures() {
        use Background::*;
        let of = |status| Background::of(status, Some(0));
        assert_eq!([0, 1, 2, 3, 4, 7].map(of), [Plain, Pictures, Changing, Changing, Pictures, Changing]);
        assert_eq!([None, Some(1), Some(3)].map(|kind| Background::of(1, kind)), [Pictures, Pictures, Changing]);
    }

    #[test]
    fn a_picture_that_windows_overwrites_can_be_put_back() {
        let mut d = Desk::new("still-copy");
        // The file has no extension, but is a PNG.
        let path = d.file("TranscodedWallpaper", PNG);
        let theirs = PathBuf::from(&path);
        let both = shown(&[("m1", &path), ("m2", &path)], 4);
        assert!(d.remember(&both).unwrap());
        let copy = d.copies().join("picture-1.png");
        assert_eq!((d.journal.before[0].copy.as_str(), &d.journal.before[1].copy), (copy.to_str().unwrap(), &d.journal.before[0].copy));
        assert_eq!(d.journal.before[0].file(), Some(theirs.as_path()), "the file of the user, as long as it is the same");
        assert!(!d.remember(&both).unwrap(), "nothing new");

        std::fs::write(&theirs, b"our frame").unwrap();
        assert_eq!(d.journal.before[0].file(), Some(copy.as_path()));
        std::fs::remove_file(&theirs).unwrap();
        assert_eq!(std::fs::read(d.journal.before[0].file().unwrap()).unwrap(), PNG);
        assert!(!d.remember(&both).unwrap(), "the copy is not lost with the file");

        // Another picture under the same name.
        std::fs::write(&theirs, JPG).unwrap();
        assert!(d.remember(&shown(&[("m1", &path)], 4)).unwrap());
        assert_eq!(d.journal.before[0].copy, d.copies().join("picture-1.jpg").to_string_lossy());
        assert_eq!(outdated(&d.copies(), &[PathBuf::from(&d.journal.before[0].copy)]), [copy.as_path()]);

        // Put back from the copy, which is then what Windows shows.
        let path = copy.to_string_lossy().into_owned();
        d.journal = Journal::default();
        assert!(d.remember(&shown(&[("m1", &path)], 4)).unwrap());
        assert_eq!((&d.journal.before[0].path, &d.journal.before[0].copy), (&path, &path), "no copy of the copy");
        std::fs::remove_file(&copy).unwrap();
        assert_eq!(d.journal.before[0].file(), None);
    }

    #[test]
    fn a_picture_whose_file_is_gone_comes_from_the_copy_of_windows() {
        let mut d = Desk::new("still-gone");
        let (ours, copies) = (d.ours(), d.copies());
        let gone = d.dir.join("deleted.png").to_string_lossy().into_owned();
        let kept = PathBuf::from(d.file("Transcoded_000", JPG));
        let now = shown(&[("m1", &gone)], 4);
        let e = d.remember(&now).unwrap_err();
        assert_eq!((e.path.as_str(), e.source.kind()), (gone.as_str(), io::ErrorKind::NotFound));
        assert_eq!(d.journal, Journal::default(), "nothing is noted that cannot be put back");

        // A journal that was written without the copy gets one now.
        d.journal = Journal { before: vec![pic("m1", &gone)], position: Some(4), ..Journal::default() };
        assert!(d.journal.remember(&now, &ours, &copies, |_| Some(kept.clone())).unwrap());
        std::fs::remove_file(&kept).unwrap();
        let back = d.put_back(&shown(&[("m1", &d.frame(0))], 4));
        assert_eq!(std::fs::read(back.monitors[0].file().unwrap()).unwrap(), JPG);
        assert!(!d.remember(&now).unwrap());

        // One of two monitors is enough to refuse, also when the other one is fine.
        let there = d.file("there.png", PNG);
        let old = d.journal.clone();
        assert!(d.remember(&shown(&[("m1", &there), ("m2", "Z:/other.png")], 4)).is_err());
        assert_eq!(d.journal, old);
    }

    #[test]
    fn the_registry_says_which_copy_is_of_which_picture() {
        let d = Desk::new("still-cache");
        let value = |path: &str, monitor: &str| {
            // Numbers first, the last one right in front of the path.
            let mut v = vec![0x7a, 0xc3, 1, 0, 0x20, 3, 0, 0, 0x34, 0x12];
            for (text, room) in [(path, 260), (monitor, 128)] {
                let text = text.encode_utf16().chain(std::iter::repeat(0)).take(room);
                v.extend(text.flat_map(u16::to_le_bytes));
            }
            v
        };
        let (beach, wood) = (r"C:\Pictures\beach.jpg", r"\\nas\photos\wood.png");
        let (m1, m2) = (r"\\?\DISPLAY#A#1", r"\\?\DISPLAY#B#2");
        let new = |name: &str, v: &[u8]| Cached::new(d.file(name, JPG).into(), v);
        let all = [
            new("all", &value(beach, "")),
            new("0", &value(beach, m1)),
            new("1", &value(&wood.to_uppercase(), m2)),
            Cached::new(d.dir.join("not there"), &value(r"C:\gone.jpg", m1)),
            new("empty", &[]),
        ];
        let of = |m: &str, path: &str| cached(&pic(m, path), &all).map(|p| p.file_name().unwrap().to_str().unwrap().to_string());
        assert_eq!(of(m1, beach).as_deref(), Some("0"), "the one for this monitor");
        assert_eq!(of(m2, beach).as_deref(), Some("all"));
        assert_eq!(of(m2, wood).as_deref(), Some("1"));
        assert_eq!([of(m1, r"C:\gone.jpg"), of(m1, r"C:\new.jpg"), of(m1, "")], [None, None, None], "no other picture instead");
    }

    #[test]
    fn a_background_that_is_off_is_remembered_as_that() {
        let mut d = Desk::new("still-off");
        let frames = [d.frame(0), d.frame(1)];
        let ours = shown(&[("m1", &frames[0]), ("m2", &frames[1])], 4);
        assert!(d.remember(&off(&["m1", "m2"])).unwrap());
        assert!(d.journal.plain && paths(&d.journal.before) == [("m1", ""), ("m2", "")]);
        assert!(!d.remember(&ours).unwrap());
        assert!(d.journal.plain, "our own frame does not change it");
        assert_eq!(d.put_back(&ours), PutBack { clear: true, monitors: d.journal.before.clone(), position: Some(4), ..PutBack::default() });

        // A new picture on one of them does. The other one had the colour.
        let new = d.file("new.png", PNG);
        let one = shown(&[("m1", &new), ("m2", &frames[1])], 4);
        assert!(!d.put_back(&one).clear, "the new picture would go as well");
        assert!(d.remember(&one).unwrap());
        assert!(!d.journal.plain && paths(&d.journal.before) == [("m1", new.as_str()), ("m2", "")]);
        let back = d.put_back(&ours);
        assert_eq!((back.clear, paths(&back.monitors)), (false, vec![("m1", new.as_str()), ("m2", "")]));

        // Turned off while our frame was the wallpaper, on one monitor only.
        assert!(d.remember(&off(&["m2"])).unwrap());
        assert!(d.journal.plain && paths(&d.journal.before) == [("m2", "")]);
    }

    #[test]
    fn a_picture_behind_the_colour_is_remembered_and_never_seen() {
        let mut d = Desk::new("still-behind");
        let (a, new) = (d.file("a.png", PNG), d.file("new.jpg", JPG));
        let gone = d.dir.join("gone.png").to_string_lossy().into_owned();
        let frames = [d.frame(0), d.frame(1)];
        let plain = |now| Shown { background: Background::Plain, ..now };
        let ours = shown(&[("m1", &frames[0]), ("m2", &frames[1]), ("m3", &frames[1])], 4);

        // One that is gone was not on the screen, so it is no reason to refuse.
        assert!(d.remember(&plain(shown(&[("m1", &a), ("m2", ""), ("m3", &gone)], 4))).unwrap());
        assert!(d.journal.plain && paths(&d.journal.before) == [("m1", ""), ("m2", ""), ("m3", "")]);
        assert_eq!(paths(&d.journal.behind), [("m1", a.as_str()), ("m3", &gone)]);
        assert_eq!(std::fs::read(&d.journal.behind[0].copy).unwrap(), PNG);
        let file = d.dir.join("still.toml");
        d.journal.save(&file).unwrap();
        assert_eq!(Journal::load(&file).unwrap(), d.journal);

        // Saved again, also after the background was turned off over our frames.
        let first = d.journal.clone();
        assert!(!d.remember(&ours).unwrap());
        assert!(!d.remember(&plain(shown(&[("m1", &frames[0]), ("m2", &frames[1]), ("m3", "")], 4))).unwrap());
        assert_eq!(d.journal, first);

        // The pictures are never among those that are set while the background is on.
        let all = PutBack { clear: true, monitors: first.before.clone(), behind: first.behind.clone(), position: Some(4), ..PutBack::default() };
        assert_eq!(d.put_back(&ours), all);
        // The last attempt stopped after the clear, with the background on or off.
        let rest = PutBack { monitors: Vec::new(), ..all };
        let empty = [("m1", ""), ("m2", ""), ("m3", "")];
        assert_eq!((d.put_back(&shown(&empty, 4)), d.put_back(&plain(shown(&empty, 4)))), (rest.clone(), rest));
        // The user has another one behind the colour now, which would be cleared.
        let back = d.put_back(&plain(shown(&[("m1", &new), ("m2", &frames[1]), ("m3", "")], 4)));
        assert_eq!((back.clear, back.kept, back.behind), (false, false, vec![]));

        // A picture that is seen again: what was behind the colour is history.
        let one = shown(&[("m1", &new), ("m2", &frames[1]), ("m3", &frames[1])], 4);
        let back = d.put_back(&one);
        assert_eq!((back.clear, back.kept, back.behind), (false, true, vec![]));
        assert!(d.remember(&one).unwrap());
        assert!(!d.journal.plain && d.journal.behind.is_empty());

        // Turned off over a frame: the picture from before it is behind the colour now.
        assert!(d.remember(&plain(shown(&[("m1", &frames[0]), ("m2", "")], 4))).unwrap());
        assert_eq!((paths(&d.journal.before), paths(&d.journal.behind)), (vec![("m1", ""), ("m2", "")], vec![("m1", new.as_str())]));
        // Another one behind it says nothing about how the first ones were fitted.
        assert!(d.remember(&plain(shown(&[("m1", &frames[0]), ("m2", &a)], 3))).unwrap());
        assert_eq!((paths(&d.journal.behind), d.journal.position), (vec![("m1", new.as_str()), ("m2", &a)], Some(4)));
    }

    #[test]
    fn a_monitor_that_is_not_connected_does_not_keep_the_background_on() {
        let mut d = Desk::new("still-away");
        let a = d.file("a.png", PNG);
        d.remember(&off(&["m1", "m2"])).unwrap();
        // It has a picture of its own, and would not take ours.
        let now = shown(&[("m1", &d.frame(0)), ("m2", &a)], 3);
        let back = d.put_back_on(&now, &["m1"]);
        assert_eq!((back.clear, back.kept, back.position), (true, false, Some(4)));
        assert_eq!(paths(&back.behind), [("m2", a.as_str())], "it is cleared with the others");
        // Connected, the user sees that picture.
        let back = d.put_back(&now);
        assert_eq!((back.clear, back.kept, back.position, back.behind), (false, true, None, vec![]));
        // Without any name of a connected monitor nothing says which one is away.
        assert_eq!(d.put_back_on(&now, &[]), d.put_back(&now));
        // The background was on: the picture would be lost.
        d.journal = Journal { before: vec![pic("m1", "")], ..Journal::default() };
        let back = d.put_back_on(&now, &["m1"]);
        assert_eq!((back.clear, paths(&back.monitors), back.behind), (false, vec![("m1", "")], vec![]));
    }

    #[test]
    fn journals_that_mix_the_colour_with_what_is_behind_it_still_load() {
        let mut d = Desk::new("still-mixed");
        let (file, a) = (d.dir.join("still.toml"), d.file("a.png", PNG));
        let write = |path: &str| std::fs::write(&file, format!("position = 4\nplain = true\n\n[[before]]\nmonitor = \"m1\"\npath = '{path}'\ncopy = '{path}'\n")).unwrap();
        write(&a);
        d.journal = Journal::load(&file).unwrap();
        let back = d.put_back(&shown(&[("m1", &d.frame(0))], 4));
        assert_eq!((back.clear, paths(&back.monitors), paths(&back.behind)), (true, vec![("m1", "")], vec![("m1", a.as_str())]));
        write("");
        let j = Journal::load(&file).unwrap();
        assert_eq!((j.plain, paths(&j.before), j.behind), (true, vec![("m1", "")], vec![]));
    }

    #[test]
    fn what_the_user_chose_later_stays() {
        let mut d = Desk::new("still-later");
        let (a, b, new) = (d.file("a.png", PNG), d.file("b.jpg", JPG), d.file("new.png", b"new"));
        let frames = [d.frame(0), d.frame(1)];
        d.remember(&shown(&[("m1", &a), ("m2", &b)], 0)).unwrap();
        // The third monitor never got a frame.
        let back = d.put_back(&shown(&[("m1", &frames[0]), ("M2", &frames[1]), ("m3", &new)], 4));
        assert_eq!((paths(&back.monitors), back.position, back.clear, back.kept), (vec![("m1", a.as_str()), ("m2", &b)], Some(0), false, false));
        // Another picture on the second: it also keeps the way it is fitted.
        let back = d.put_back(&shown(&[("m1", &frames[0]), ("m2", &new)], 4));
        assert_eq!((paths(&back.monitors), back.position, back.kept), (vec![("m1", a.as_str())], None, true));
        // Everything is of the user again.
        let nothing = PutBack { kept: true, ..PutBack::default() };
        assert_eq!(d.put_back(&shown(&[("m1", &new), ("m2", "")], 4)), nothing);
        assert_eq!(d.put_back(&off(&["m1", "m2"])), nothing);
        let changing = Shown { background: Background::Changing, ..shown(&[("m1", &frames[0]), ("m2", &a)], 4) };
        assert_eq!(d.put_back(&changing), nothing);
        // The frame is still set and comes back when the background is on again.
        let hidden = Shown { background: Background::Plain, ..shown(&[("m1", &frames[0]), ("m2", "")], 4) };
        assert_eq!(d.put_back(&hidden), PutBack { hidden: vec![d.journal.before[0].clone()], ..nothing });
    }

    #[test]
    fn putting_back_goes_on_where_it_stopped() {
        let mut d = Desk::new("still-again");
        let (a, b) = (d.file("a.png", PNG), d.file("b.jpg", JPG));
        d.remember(&shown(&[("m1", &a), ("m2", &b), ("m3", "")], 0)).unwrap();
        // The first is back from its copy, the third with the colour.
        let copy = d.journal.before[0].copy.clone();
        let back = d.put_back(&shown(&[("m1", &copy), ("m2", &d.frame(1)), ("m3", "")], 4));
        assert_eq!((paths(&back.monitors), back.position, back.kept), (vec![("m2", b.as_str())], Some(0), false));
        let back = d.put_back(&shown(&[("m1", &a.to_uppercase()), ("m2", &b), ("m3", "")], 4));
        assert_eq!(back, PutBack { position: Some(0), ..PutBack::default() });
    }

    #[test]
    fn a_monitor_that_windows_forgot_needs_nothing() {
        let mut d = Desk::new("still-unplugged");
        let a = d.file("a.png", PNG);
        d.remember(&shown(&[("m1", &a), ("m2", &a)], 4)).unwrap();
        let back = d.put_back(&shown(&[("m1", &d.frame(0))], 4));
        assert_eq!((paths(&back.monitors), back.kept), (vec![("m1", a.as_str())], false));
        // The colour of the only monitor left.
        d.journal = Journal { before: vec![pic("m1", ""), pic("m2", &a)], ..Journal::default() };
        assert!(d.put_back(&shown(&[("m1", &d.frame(0))], 4)).clear);
        assert!(!d.put_back(&shown(&[("m1", &d.frame(0)), ("m3", &a)], 4)).clear, "a picture that is not ours");
    }

    #[test]
    fn a_picture_can_stand_for_a_colour() {
        let mut d = Desk::new("still-colour");
        let (frame, copy) = (colour_frame(&d.ours(), 0x20_40_FF).unwrap(), colour_copy(&d.copies(), 0x20_40_FF).unwrap());
        for file in [&frame, &copy] {
            let p = crate::picture::load(file, |size| size).unwrap();
            assert!(p.rgba.as_chunks::<4>().0.iter().all(|c| *c == [0xFF, 0x40, 0x20, 255]));
        }
        let now = shown(&[("m1", frame.to_str().unwrap()), ("m2", copy.to_str().unwrap())], 4);
        assert!(d.remember(&now).unwrap());
        assert_eq!(paths(&d.journal.before), [("m2", copy.to_str().unwrap())], "only the copy is of the user");
        assert_eq!(d.journal.before[0].copy, copy.to_string_lossy(), "and is not copied again");
        assert_eq!((outdated(&d.ours(), &[]), outdated(&d.copies(), &[])), (vec![frame], vec![copy]));
    }

    #[test]
    fn journals_without_copies_still_load() {
        let d = Desk::new("still-old");
        let (file, beach) = (d.dir.join("still.toml"), d.file("beach.jpg", b"beach"));
        std::fs::write(&file, format!("position = 4\n\n[[before]]\nmonitor = \"m1\"\npath = '{beach}'\n")).unwrap();
        let j = Journal::load(&file).unwrap();
        assert_eq!((j.position, j.plain, j.before[0].file()), (Some(4), false, Some(Path::new(&beach))));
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
        let mut d = Desk::new("still-first");
        let beach = d.file("beach.png", PNG);
        assert!(d.remember(&shown(&[("m1", &beach), ("m2", "")], 4)).unwrap());
        // Saved again while our own frame is the wallpaper.
        assert!(!d.remember(&shown(&[("m1", &d.frame(0).to_uppercase()), ("m2", &d.frame(1))], 2)).unwrap());
        assert_eq!((paths(&d.journal.before), d.journal.position), (vec![("m1", beach.as_str()), ("m2", "")], Some(4)));
    }

    #[test]
    fn a_new_choice_of_the_user_replaces_it() {
        let mut d = Desk::new("still-new");
        let (a, b) = (d.file("a.png", PNG), d.file("b.jpg", JPG));
        d.remember(&shown(&[("m1", &a)], 4)).unwrap();
        assert!(d.remember(&shown(&[("m1", &b)], 3)).unwrap());
        assert_eq!((paths(&d.journal.before), d.journal.position), (vec![("m1", b.as_str())], Some(3)));
    }

    #[test]
    fn similar_folder_names_are_not_ours() {
        const OURS: &str = r"C:\Users\a\AppData\Local\nouwall\stills";
        assert!(!same_folder(&format!("{OURS}-mine\\a.png"), Path::new(OURS)));
        assert!(same_folder(&format!(r"\\?\{OURS}\a.png"), Path::new(OURS)));
    }

    #[test]
    fn journal_and_old_frames_on_disk() {
        let mut d = Desk::new("still");
        let file = d.dir.join("still.toml");
        assert!(!Journal::load(&file).unwrap().can_restore());
        d.remember(&off(&["m1"])).unwrap();
        d.journal.save(&file).unwrap();
        assert_eq!(Journal::load(&file).unwrap(), d.journal);
        let names: Vec<_> = std::fs::read_dir(&d.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["still.toml"], "no temporary file left");
        std::fs::write(&file, "before = 3").unwrap();
        assert_eq!(Journal::load(&file).unwrap(), Journal::default());
        assert!(Journal::load(&d.dir).is_err(), "something that cannot be read is not an empty journal");
        let (old, new) = (frame_file(&d.dir, 0, 1), frame_file(&d.dir, 0, 2));
        std::fs::write(&old, b"").unwrap();
        std::fs::write(&new, b"").unwrap();
        assert_eq!(outdated(&d.dir, &[new]), [old]);
    }
}
