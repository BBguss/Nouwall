//! Slideshow from a folder of images.
//!
//! The folder named in `wallpaper.toml` is always inside the wallpaper. A folder
//! elsewhere on the computer is the user's own choice and therefore lives in
//! `config.toml` (`Config::slideshow_folders`), never in a file that can be shared.

use std::fs::ReadDir;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::manifest::Kind;
use crate::playlist::{Order, Rng, Rotation, Step};
use crate::safe_path;
use crate::timing::Backoff;
use crate::tr;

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

/// Why a slideshow has nothing to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoPictures {
    /// The folder is not there: a drive that is not connected, or not yet.
    Missing,
    Empty,
    /// It has pictures, but they cannot be read.
    Unreadable,
}

impl NoPictures {
    pub fn text(self) -> String {
        match self {
            NoPictures::Missing => tr!(
                "the folder with the pictures cannot be reached; Nouwall keeps looking for it",
                "folder gambarnya tidak bisa dibuka; Nouwall terus mencarinya"
            ),
            NoPictures::Empty => tr!("there are no pictures in the folder", "tidak ada gambar di folder"),
            NoPictures::Unreadable => tr!("the pictures in the folder cannot be read", "gambar di folder tidak bisa dibaca"),
        }
    }
}

/// The pictures of a slideshow, as they are in its folder now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pictures {
    root: PathBuf,
    files: Vec<String>,
}

/// Runs one slideshow. Time is counted in seconds the slideshow was visible, so
/// a pause does not skip pictures.
///
/// The folder can be on a drive that comes and goes. While it is away nothing
/// changes, and the caller lists it again when `look_at` says so.
#[derive(Debug)]
pub struct Slides {
    root: PathBuf,
    files: Vec<String>,
    order: Order,
    interval: u64,
    rotation: Rotation,
    problem: Option<NoPictures>,
    /// When to list the folder again.
    look_at: Option<Instant>,
    backoff: Backoff,
    /// Pictures left out since the folder was listed.
    left_out: usize,
}

impl Slides {
    /// A picture that cannot be read gets another chance after this time.
    const SECOND_CHANCE: Duration = Duration::from_secs(3600);
    /// When this many pictures cannot be read, wait instead of trying them all.
    const TOO_MANY: usize = 10;

    /// Without pictures until the folder is `listed`.
    pub fn new(show: &Slideshow, seed: u64) -> Slides {
        Slides {
            root: PathBuf::new(),
            files: Vec::new(),
            order: show.order,
            interval: show.interval_secs(),
            rotation: Rotation::new(seed),
            problem: None,
            look_at: None,
            backoff: Backoff::default(),
            left_out: 0,
        }
    }

    /// Look into the folder. Can take long when it is on a network.
    pub fn list(show: &Slideshow, wallpaper_dir: &Path, chosen: Option<&Path>, seed: u64) -> Result<Pictures, NoPictures> {
        let root = show.root(wallpaper_dir, chosen).ok_or(NoPictures::Missing)?;
        let files = list_images(&root, show.subfolders, seed).map_err(|_| NoPictures::Missing)?.files;
        if files.is_empty() {
            return Err(NoPictures::Empty);
        }
        Ok(Pictures { root, files })
    }

    /// Go on with what `list` found.
    pub fn listed(&mut self, found: Result<Pictures, NoPictures>, visible: u64, now: Instant) {
        match found {
            Ok(p) => {
                (self.root, self.files) = (p.root, p.files);
                (self.problem, self.look_at, self.left_out) = (None, None, 0);
                self.rotation.sync(&self.files, self.order, visible);
            }
            Err(e) => self.wait(e, now),
        }
    }

    fn wait(&mut self, problem: NoPictures, now: Instant) {
        self.problem = Some(problem);
        self.look_at = Some(self.backoff.keep_trying(now));
    }

    /// A picture could not be read. It is left out for a while, but only when the
    /// folder itself is there.
    pub fn unreadable(&mut self, path: &Path, folder_is_there: bool, visible: u64, now: Instant) {
        if !folder_is_there {
            return self.wait(NoPictures::Missing, now);
        }
        if self.current().as_deref() == Some(path) {
            // Before it is gone from the list, so that the order goes on from here.
            self.rotation.step(&self.files, self.order, Step::Next, visible);
        }
        self.files.retain(|f| self.root.join(f) != path);
        self.rotation.sync(&self.files, self.order, visible);
        self.left_out += 1;
        if self.files.is_empty() || self.left_out >= Self::TOO_MANY {
            self.wait(NoPictures::Unreadable, now);
        } else {
            self.look_at.get_or_insert(now + Self::SECOND_CHANCE);
        }
    }

    /// Why no other picture can be shown now.
    pub fn problem(&self) -> Option<NoPictures> {
        self.problem
    }

    /// When the folder should be listed again.
    pub fn look_at(&self) -> Option<Instant> {
        self.look_at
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

    fn moves(&self) -> bool {
        self.files.len() > 1 && self.problem.is_none()
    }

    /// The picture to decode ahead of time. `None` when there is only one, or none
    /// can be read now.
    pub fn upcoming(&mut self) -> Option<PathBuf> {
        if !self.moves() {
            return None;
        }
        self.rotation.peek(&self.files, self.order).map(|f| self.root.join(f))
    }

    /// Seconds until the next picture is due, 0 when it is late. `None` when
    /// there is only one, or none can be read now.
    pub fn remaining(&self, visible: u64) -> Option<u64> {
        let since = visible.saturating_sub(self.rotation.changed_at());
        self.moves().then(|| self.interval.saturating_sub(since))
    }

    /// Which picture this is in the folder, counted from 1.
    pub fn position(&self) -> usize {
        self.files.iter().position(|f| Some(f.as_str()) == self.rotation.current()).map_or(1, |i| i + 1)
    }

    pub fn step(&mut self, step: Step, visible: u64) -> Option<PathBuf> {
        if self.files.is_empty() {
            return None;
        }
        self.rotation.step(&self.files, self.order, step, visible)?;
        self.current()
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

    const SEC: Duration = Duration::from_secs(1);

    /// A slideshow that listed its folder.
    fn running(dir: &Path, order: Order) -> (Slides, Instant) {
        let show = Slideshow { interval_seconds: 10, order, ..Default::default() };
        let (mut s, now) = (Slides::new(&show, 1), Instant::now());
        s.listed(Slides::list(&show, dir, None, 1), 0, now);
        (s, now)
    }

    #[test]
    fn pictures_change_when_due_and_the_next_one_is_known() {
        let dir = folder("slides-run", &["1.png", "2.png", "3.png"]);
        let (mut s, now) = running(&dir, Order::Sequence);
        assert_eq!((s.current(), s.upcoming()), (Some(dir.join("1.png")), Some(dir.join("2.png"))));
        assert_eq!((s.remaining(9), s.remaining(10), s.position()), (Some(1), Some(0), 1));
        assert_eq!(s.step(Step::Next, 10), Some(dir.join("2.png")));
        assert_eq!((s.remaining(19), s.remaining(25), s.position()), (Some(1), Some(0), 2));
        s.unreadable(&dir.join("3.png"), true, 12, now);
        assert_eq!((s.upcoming(), s.problem()), (Some(dir.join("1.png")), None));
        s.unreadable(&dir.join("2.png"), true, 12, now);
        assert_eq!((s.current(), s.upcoming(), s.remaining(999)), (Some(dir.join("1.png")), None, None));
        s.unreadable(&dir.join("1.png"), true, 12, now);
        assert_eq!((s.current(), s.problem()), (None, Some(NoPictures::Unreadable)));
        assert_eq!(s.step(Step::Next, 13), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_that_was_not_there_is_found_later() {
        let dir = tmp("slides-late");
        let (mut s, t) = running(&dir, Order::Sequence);
        assert_eq!((s.problem(), s.current(), s.look_at()), (Some(NoPictures::Missing), None, Some(t + SEC)));
        let look = |dir: &Path| Slides::list(&Slideshow::default(), dir, None, 1);
        // The drive is there, but not its content.
        std::fs::create_dir_all(&dir).unwrap();
        s.listed(look(&dir), 0, t + SEC);
        assert_eq!((s.problem(), s.look_at()), (Some(NoPictures::Empty), Some(t + 3 * SEC)));
        std::fs::write(dir.join("a.png"), b"x").unwrap();
        s.listed(look(&dir), 0, t + 3 * SEC);
        assert_eq!((s.problem(), s.current(), s.look_at()), (None, Some(dir.join("a.png")), None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_that_goes_away_loses_nothing() {
        for order in [Order::Sequence, Order::Shuffle] {
            let dir = folder("slides-away", &["1.png", "2.png", "3.png", "4.png"]);
            let (mut s, t) = running(&dir, order);
            let want = s.step(Step::Next, 10).unwrap();
            let after = s.clone_order();
            s.unreadable(&want, false, 10, t);
            assert_eq!((s.problem(), s.current(), s.len()), (Some(NoPictures::Missing), Some(want.clone()), 4));
            assert_eq!((s.remaining(1000), s.upcoming()), (None, None), "nothing moves meanwhile");
            // For a day.
            let mut now = t;
            for _ in 0..1440 {
                now = s.look_at().unwrap();
                s.listed(Err(NoPictures::Missing), 10, now);
            }
            assert_eq!(s.look_at(), Some(now + 60 * SEC));
            s.listed(Slides::list(&Slideshow::default(), &dir, None, 1), 10, now);
            assert_eq!((s.problem(), s.current(), s.clone_order()), (None, Some(want), after));
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    impl Slides {
        /// The pictures still to come in this round.
        fn clone_order(&self) -> Vec<Option<PathBuf>> {
            let (files, mut rotation) = (self.files.clone(), self.rotation.clone());
            (0..2).map(|_| rotation.step(&files, self.order, Step::Next, 0).map(|f| self.root.join(f))).collect()
        }
    }

    #[test]
    fn a_broken_picture_does_not_start_the_order_over() {
        let dir = folder("slides-broken", &["1.png", "2.png", "3.png", "4.png"]);
        let (mut s, t) = running(&dir, Order::Sequence);
        s.step(Step::Next, 10);
        s.unreadable(&dir.join("2.png"), true, 10, t);
        assert_eq!((s.current(), s.look_at()), (Some(dir.join("3.png")), Some(t + Slides::SECOND_CHANCE)));
        s.unreadable(&dir.join("4.png"), true, 10, t + 5 * SEC);
        assert_eq!((s.len(), s.look_at()), (2, Some(t + Slides::SECOND_CHANCE)));
        s.listed(Slides::list(&Slideshow::default(), &dir, None, 1), 20, t + Slides::SECOND_CHANCE);
        assert_eq!((s.len(), s.upcoming(), s.look_at()), (4, Some(dir.join("4.png")), None), "all have another chance");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn many_broken_pictures_are_not_tried_all_at_once() {
        let names: Vec<String> = (0..25).map(|i| format!("{i}.png")).collect();
        let dir = folder("slides-many", &names.iter().map(String::as_str).collect::<Vec<_>>());
        let (mut s, mut now) = running(&dir, Order::Sequence);
        let mut tried = Vec::new();
        while tried.len() < 24 {
            if s.problem().is_some() {
                assert_eq!(tried.len() % Slides::TOO_MANY, 0);
                now = s.look_at().unwrap();
                s.listed(Slides::list(&Slideshow::default(), &dir, None, 1), 0, now);
            }
            tried.push(s.current().unwrap());
            s.unreadable(tried.last().unwrap(), true, 0, now);
        }
        assert_eq!(s.current(), Some(dir.join("24.png")), "the only good one is found");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn short_intervals_are_raised() {
        assert_eq!(Slideshow { interval_seconds: 0, ..Default::default() }.interval_secs(), 5);
    }
}
