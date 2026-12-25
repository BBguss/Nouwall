//! Slideshow from a folder of images.
//!
//! The folder named in `wallpaper.toml` is always inside the wallpaper. A folder
//! elsewhere on the computer is the user's own choice and therefore lives in
//! `config.toml` (`Config::slideshow_folders`), never in a file that can be shared.

use std::fs::ReadDir;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manifest::Kind;
use crate::playlist::{Order, Rng, Rotation, Step};
use crate::safe_path;

pub const MIN_INTERVAL: u32 = 5;
/// Of more pictures than this only some are used, from all over the folder.
pub const MAX_IMAGES: usize = 5000;
const MAX_DEPTH: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Slideshow {
    /// Folder inside the wallpaper; `"."` is the wallpaper folder itself.
    pub folder: String,
    pub interval_seconds: u32,
    pub order: Order,
    pub subfolders: bool,
}

impl Default for Slideshow {
    fn default() -> Self {
        Self { folder: ".".into(), interval_seconds: 300, order: Order::Sequence, subfolders: false }
    }
}

fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).and_then(Kind::from_extension) == Some(Kind::Image)
}

/// Compare names the way a file manager does: `img2` before `img10`.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.as_str(), b.as_str());
    loop {
        let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let (dx, dy) = (digits(x), digits(y));
        if dx > 0 && dy > 0 {
            let (nx, ny) = (x[..dx].trim_start_matches('0'), y[..dy].trim_start_matches('0'));
            let order = nx.len().cmp(&ny.len()).then_with(|| nx.cmp(ny));
            if order != Ordering::Equal {
                return order;
            }
            (x, y) = (&x[dx..], &y[dy..]);
            continue;
        }
        match (x.chars().next(), y.chars().next()) {
            (Some(p), Some(q)) if p == q => (x, y) = (&x[p.len_utf8()..], &y[q.len_utf8()..]),
            (p, q) => return p.cmp(&q).then_with(|| a.cmp(&b)),
        }
    }
}

/// What a folder of pictures holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    /// Paths relative to the folder, in natural order; at most [`MAX_IMAGES`].
    pub files: Vec<String>,
    /// How many there are in the folder.
    pub total: usize,
}

/// Takes in any number of items and keeps some, each with the same chance.
struct Sample {
    max: usize,
    rng: Rng,
    kept: Listing,
}

impl Sample {
    fn add(&mut self, item: String) {
        self.kept.total += 1;
        if self.kept.files.len() < self.max {
            self.kept.files.push(item);
        } else if let Some(old) = self.kept.files.get_mut(self.rng.below(self.kept.total)) {
            *old = item;
        }
    }
}

/// Images below `dir`. Hidden files and links are skipped. When there are too many,
/// `seed` decides which ones are used. Fails when the folder cannot be opened.
pub fn list_images(dir: &Path, subfolders: bool, seed: u64) -> io::Result<Listing> {
    fn walk(read: ReadDir, prefix: &str, depth: usize, out: &mut Sample) {
        for e in read.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(ty) = e.file_type() else { continue };
            if name.starts_with('.') {
                continue;
            }
            if ty.is_dir() && depth > 0 {
                if let Ok(read) = std::fs::read_dir(e.path()) {
                    walk(read, &format!("{prefix}{name}/"), depth - 1, out);
                }
            } else if ty.is_file() && is_image(Path::new(&name)) {
                out.add(format!("{prefix}{name}"));
            }
        }
    }
    let mut out = Sample { max: MAX_IMAGES, rng: Rng::new(seed), kept: Listing::default() };
    walk(std::fs::read_dir(dir)?, "", if subfolders { MAX_DEPTH } else { 0 }, &mut out);
    let mut found = out.kept;
    found.files.sort_by(|a, b| natural(a, b));
    Ok(found)
}

impl Slideshow {
    /// The folder with the pictures: the user's own choice, or the one inside
    /// the wallpaper.
    pub fn root(&self, wallpaper_dir: &Path, chosen: Option<&Path>) -> Option<PathBuf> {
        match chosen {
            Some(p) => p.is_dir().then(|| p.to_path_buf()),
            None => safe_path::folder_inside(wallpaper_dir, &self.folder),
        }
    }

    pub fn interval_secs(&self) -> u64 {
        u64::from(self.interval_seconds.max(MIN_INTERVAL))
    }
}

/// Runs one slideshow. Time is counted in seconds the slideshow was visible, so
/// a pause does not skip pictures.
#[derive(Debug, Clone)]
pub struct Slides {
    root: PathBuf,
    files: Vec<String>,
    order: Order,
    interval: u64,
    rotation: Rotation,
}

impl Slides {
    pub fn open(show: &Slideshow, wallpaper_dir: &Path, chosen: Option<&Path>, seed: u64) -> Option<Slides> {
        let root = show.root(wallpaper_dir, chosen)?;
        let files = list_images(&root, show.subfolders, seed).unwrap_or_default().files;
        let mut rotation = Rotation::new(seed);
        rotation.sync(&files, show.order, 0);
        rotation.current()?;
        Some(Slides { root, files, order: show.order, interval: show.interval_secs(), rotation })
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn current(&self) -> Option<PathBuf> {
        self.rotation.current().map(|f| self.root.join(f))
    }

    /// The picture to decode ahead of time. `None` when there is only one.
    pub fn upcoming(&mut self) -> Option<PathBuf> {
        if self.files.len() < 2 {
            return None;
        }
        self.rotation.peek(&self.files, self.order).map(|f| self.root.join(f))
    }

    /// Seconds until the next picture is due, 0 when it is late. `None` when
    /// there is only one.
    pub fn remaining(&self, visible: u64) -> Option<u64> {
        let since = visible.saturating_sub(self.rotation.changed_at());
        (self.files.len() > 1).then(|| self.interval.saturating_sub(since))
    }

    /// Which picture this is in the folder, counted from 1.
    pub fn position(&self) -> usize {
        self.files.iter().position(|f| Some(f.as_str()) == self.rotation.current()).map_or(1, |i| i + 1)
    }

    pub fn step(&mut self, step: Step, visible: u64) -> Option<PathBuf> {
        self.rotation.step(&self.files, self.order, step, visible)?;
        self.current()
    }

    /// Leave out a picture that cannot be decoded.
    pub fn drop_broken(&mut self, path: &Path, visible: u64) {
        self.files.retain(|f| self.root.join(f) != path);
        self.rotation.sync(&self.files, self.order, visible);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::tmp;

    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let dir = tmp(name);
        for f in files {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        dir
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["img10.png", "IMG2.png", "img1.png", "a.png", "img02b.png", "img2a.png"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a.png", "img1.png", "IMG2.png", "img2a.png", "img02b.png", "img10.png"]);
    }

    #[test]
    fn lists_images_only() {
        let dir = folder("slides", &["b.jpg", "a.PNG", "notes.txt", ".hidden.png", "sub/c.webp", "wallpaper.toml"]);
        assert_eq!(list_images(&dir, false, 1).unwrap().files, ["a.PNG", "b.jpg"]);
        let all = list_images(&dir, true, 1).unwrap();
        assert_eq!((all.total, all.files.join(" ").as_str()), (3, "a.PNG b.jpg sub/c.webp"));
        assert!(list_images(&dir.join("missing"), true, 1).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn too_many_pictures_are_taken_from_all_over_the_folder() {
        let pick = |seed| {
            let mut s = Sample { max: 100, rng: Rng::new(seed), kept: Listing::default() };
            (0..1000).for_each(|i| s.add(format!("{i:03}")));
            s.kept
        };
        let one = pick(1);
        assert_eq!((one.files.len(), one.total), (100, 1000));
        let unique: std::collections::BTreeSet<_> = one.files.iter().collect();
        assert_eq!(unique.len(), 100);
        for part in 0..4 {
            let here = one.files.iter().filter(|f| f.parse::<usize>().unwrap() / 250 == part).count();
            assert!((10..=40).contains(&here), "{here} from part {part}");
        }
        assert_eq!(pick(1), one, "the same ones when the folder is listed again");
        assert_ne!(pick(2), one);
    }

    #[test]
    fn folder_stays_inside_unless_the_user_chose_one() {
        let dir = folder("slides-root", &["wp/pics/a.png", "mine/b.png"]);
        let wp = dir.join("wp");
        let show = |f: &str| Slideshow { folder: f.into(), ..Default::default() };
        assert_eq!(show("pics").root(&wp, None), Some(wp.join("pics")));
        assert_eq!(show(".").root(&wp, None), Some(wp.clone()));
        assert_eq!(show("../mine").root(&wp, None), None);
        assert_eq!(show(dir.join("mine").to_str().unwrap()).root(&wp, None), None);
        assert_eq!(show("pics").root(&wp, Some(&dir.join("mine"))), Some(dir.join("mine")));
        assert_eq!(show("pics").root(&wp, Some(&dir.join("gone"))), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pictures_change_when_due_and_the_next_one_is_known() {
        let dir = folder("slides-run", &["1.png", "2.png", "3.png"]);
        let show = Slideshow { interval_seconds: 10, ..Default::default() };
        let mut s = Slides::open(&show, &dir, None, 1).unwrap();
        assert_eq!((s.current(), s.upcoming()), (Some(dir.join("1.png")), Some(dir.join("2.png"))));
        assert_eq!((s.remaining(9), s.remaining(10), s.position()), (Some(1), Some(0), 1));
        assert_eq!(s.step(Step::Next, 10), Some(dir.join("2.png")));
        assert_eq!((s.remaining(19), s.remaining(25), s.position()), (Some(1), Some(0), 2));
        s.drop_broken(&dir.join("3.png"), 12);
        assert_eq!(s.upcoming(), Some(dir.join("1.png")));
        s.drop_broken(&dir.join("2.png"), 12);
        assert_eq!((s.current(), s.upcoming(), s.remaining(999)), (Some(dir.join("1.png")), None, None));
        s.drop_broken(&dir.join("1.png"), 12);
        assert_eq!(s.current(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_empty_folder_is_no_slideshow() {
        let dir = folder("slides-empty", &["notes.txt"]);
        assert!(Slides::open(&Slideshow::default(), &dir, None, 1).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn short_intervals_are_raised() {
        assert_eq!(Slideshow { interval_seconds: 0, ..Default::default() }.interval_secs(), 5);
    }
}
