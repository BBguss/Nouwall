//! Wallpaper library on disk: one folder per wallpaper holding `wallpaper.toml`
//! and its assets.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::channels::{self, Input};
use crate::file_util::{self, Meter, Progress};
use crate::manifest::{slugify, Kind, Manifest};
use crate::safe_path;
use crate::slideshow::{list_images, Slideshow};

pub const MANIFEST_FILE: &str = "wallpaper.toml";

/// New wallpapers are put together in a hidden folder with this prefix and
/// renamed when complete, so the library never shows half of one.
const STAGING_PREFIX: &str = ".import-";

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Entry {
    /// Absolute path of the entry file. Fails for remote web wallpapers and for
    /// anything that would leave the wallpaper folder.
    pub fn entry_path(&self) -> Result<PathBuf, LibraryError> {
        safe_path::inside(&self.dir, &self.manifest.entry).ok_or_else(|| LibraryError::EntryOutside(self.id.clone()))
    }

    /// The files it starts with: the entry file first, then the pictures of a shader.
    pub fn files(&self) -> Vec<PathBuf> {
        let pictures = channels::resolve(&self.dir, &self.manifest.channels).0.into_iter().flatten().filter_map(|c| match c.input {
            Input::Image { path, .. } => Some(path),
            Input::Audio => None,
        });
        self.entry_path().into_iter().chain(pictures).collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("{path}: {source}")]
    Manifest { path: PathBuf, source: toml::de::Error },
    #[error("wallpaper \"{0}\" not found")]
    NotFound(String),
    #[error("invalid id \"{0}\"")]
    InvalidId(String),
    #[error("there is already something named \"{0}\" in the library")]
    Exists(String),
    #[error("wallpaper \"{0}\": the entry must be a file inside the wallpaper folder")]
    EntryOutside(String),
    #[error("the folder contains the library itself")]
    ContainsLibrary,
}

/// For those that only show it.
impl From<LibraryError> for String {
    fn from(e: LibraryError) -> Self {
        e.to_string()
    }
}

/// What a folder chosen for import turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum FolderContent {
    /// It has its own `wallpaper.toml` with an entry that exists.
    Wallpaper(Box<Manifest>),
    /// A web page; the name of its index file.
    WebPage(String),
    /// Exactly one video, shader or picture; only that file is of interest.
    SingleFile(PathBuf),
    /// One shader and pictures it may use as channels; the name of the shader.
    ShaderWithImages(String),
    /// Nothing but pictures: a slideshow; the name of the first one.
    Pictures(String),
}

impl FolderContent {
    /// The manifest of a wallpaper made from everything in the folder.
    pub fn into_manifest(self, title: &str) -> Manifest {
        let new = |kind, entry: String| Manifest { shader_cost: (kind == Kind::Shader).then_some(2), ..Manifest::new(title, kind, entry) };
        match self {
            FolderContent::Wallpaper(m) if m.title.trim().is_empty() => Manifest { title: title.into(), ..*m },
            FolderContent::Wallpaper(m) => *m,
            FolderContent::WebPage(index) => new(Kind::Web, index),
            FolderContent::SingleFile(path) => {
                let kind = path.extension().and_then(|e| e.to_str()).and_then(Kind::from_extension);
                new(kind.unwrap_or(Kind::Shader), path.file_name().unwrap_or_default().to_string_lossy().into_owned())
            }
            FolderContent::ShaderWithImages(name) => new(Kind::Shader, name),
            FolderContent::Pictures(first) => Manifest { slideshow: Some(Slideshow::default()), ..new(Kind::Image, first) },
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error("no wallpaper found")]
    Nothing,
    /// Several candidates and nothing that says which one is meant.
    #[error("several videos or shaders: {}", .0.join(", "))]
    Several(Vec<String>),
    #[error("the entry \"{0}\" of wallpaper.toml is missing")]
    EntryMissing(String),
    #[error("wallpaper.toml: {0}")]
    Manifest(String),
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// Look at a folder before importing it. An own `wallpaper.toml` wins over an
/// `index.html`, which wins over a single video or shader, which wins over pictures.
pub fn inspect_folder(dir: &Path) -> Result<FolderContent, FolderError> {
    match fs::read_to_string(dir.join(MANIFEST_FILE)) {
        Ok(text) => {
            let m = Manifest::parse(&text).map_err(|e| FolderError::Manifest(e.message().to_string()))?;
            let exists = || safe_path::inside(dir, &m.entry).is_some_and(|p| p.is_file());
            return if m.is_remote() || exists() { Ok(FolderContent::Wallpaper(Box::new(m))) } else { Err(FolderError::EntryMissing(m.entry)) };
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    if let Some(index) = ["index.html", "index.htm"].into_iter().find(|n| dir.join(n).is_file()) {
        return Ok(FolderContent::WebPage(index.into()));
    }
    let mut found = Vec::new();
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        let kind = path.extension().and_then(|e| e.to_str()).and_then(Kind::from_extension);
        if path.is_file() && matches!(kind, Some(Kind::Video | Kind::Shader)) {
            found.push(path);
        }
    }
    let images = list_images(dir, false, 0)?.files;
    match found.len() {
        0 => match images.as_slice() {
            [] => Err(FolderError::Nothing),
            [one] => Ok(FolderContent::SingleFile(dir.join(one))),
            [first, ..] => Ok(FolderContent::Pictures(first.clone())),
        },
        1 => {
            let one = found.remove(0);
            let shader = one.extension().and_then(|e| e.to_str()).and_then(Kind::from_extension) == Some(Kind::Shader);
            let name = one.file_name().unwrap_or_default().to_string_lossy().into_owned();
            Ok(if shader && !images.is_empty() { FolderContent::ShaderWithImages(name) } else { FolderContent::SingleFile(one) })
        }
        _ => {
            let mut names: Vec<_> = found.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
            names.sort();
            Err(FolderError::Several(names))
        }
    }
}

#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// All readable wallpapers sorted by title. Broken folders are reported separately.
    pub fn scan(&self) -> (Vec<Entry>, Vec<LibraryError>) {
        let mut entries = Vec::new();
        let mut errors = Vec::new();
        let dirs = match fs::read_dir(&self.root) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (entries, errors),
            Err(e) => return (entries, vec![e.into()]),
        };
        for dir in dirs.flatten() {
            if !dir.path().is_dir() {
                continue;
            }
            let id = dir.file_name().to_string_lossy().into_owned();
            if id.starts_with('.') {
                continue;
            }
            match self.get(&id) {
                Ok(e) => entries.push(e),
                Err(LibraryError::NotFound(_)) => {}
                Err(e) => errors.push(e),
            }
        }
        entries.sort_by_key(|e| e.manifest.title.to_lowercase());
        (entries, errors)
    }

    pub fn get(&self, id: &str) -> Result<Entry, LibraryError> {
        validate_id(id)?;
        let dir = self.root.join(id);
        let path = dir.join(MANIFEST_FILE);
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(LibraryError::NotFound(id.into())),
            Err(e) => return Err(e.into()),
        };
        let manifest = Manifest::parse(&text).map_err(|source| LibraryError::Manifest { path, source })?;
        if !manifest.is_remote() && safe_path::relative(&manifest.entry).is_none() {
            return Err(LibraryError::EntryOutside(id.into()));
        }
        Ok(Entry { id: id.into(), dir, manifest })
    }

    /// Create a wallpaper folder, write the manifest and return the entry.
    /// `files` are `(name inside folder, bytes)`. Never writes into something that
    /// is already there: that is an [`LibraryError::Exists`].
    pub fn create(&self, id: &str, manifest: &Manifest, files: &[(&str, &[u8])]) -> Result<Entry, LibraryError> {
        validate_id(id)?;
        let target = self.root.join(id);
        if is_taken(&target) {
            return Err(LibraryError::Exists(id.into()));
        }
        self.in_staging(|dir| {
            for (name, bytes) in files {
                fs::write(dir.join(name), bytes)?;
            }
            fs::write(dir.join(MANIFEST_FILE), manifest.to_toml())?;
            if claim(dir, &target)? { self.get(id) } else { Err(LibraryError::Exists(id.into())) }
        })
    }

    /// Add a wallpaper under a free id derived from the title (`-2`, `-3`, ...
    /// on collision). `fill` puts the files into the folder it is given. When
    /// anything fails, nothing is left behind.
    pub fn install(&self, manifest: &Manifest, fill: impl FnOnce(&Path) -> io::Result<()>) -> Result<Entry, LibraryError> {
        if !manifest.is_remote() && safe_path::relative(&manifest.entry).is_none() {
            return Err(LibraryError::EntryOutside(manifest.title.clone()));
        }
        self.stage(|dir| fill(dir).map(|()| manifest.clone()).map_err(LibraryError::Io))
    }

    /// Like `install`, for a wallpaper whose manifest is known only when its
    /// files are there. `fill` must check the entry.
    pub(crate) fn stage<E: From<LibraryError>>(&self, fill: impl FnOnce(&Path) -> Result<Manifest, E>) -> Result<Entry, E> {
        self.in_staging(|dir| {
            let m = fill(dir)?;
            fs::write(dir.join(MANIFEST_FILE), m.to_toml()).map_err(LibraryError::Io)?;
            Ok(self.adopt(dir, &m.title)?)
        })
    }

    /// `work` puts a folder together and moves it into the library. The folder is
    /// removed when that fails.
    fn in_staging<E: From<LibraryError>>(&self, work: impl FnOnce(&Path) -> Result<Entry, E>) -> Result<Entry, E> {
        let staging = self.staging_dir().map_err(LibraryError::Io)?;
        let result = work(&staging);
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }

    /// Another path each time. Folders with such a name are never shown.
    fn hidden_name(&self) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        self.root.join(format!("{STAGING_PREFIX}{}-{n}", std::process::id()))
    }

    /// A new, empty, hidden folder in the library to put a wallpaper together in.
    fn staging_dir(&self) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.root)?;
        loop {
            let dir = self.hidden_name();
            match fs::create_dir(&dir) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                result => return result.map(|()| dir),
            }
        }
    }

    /// Take a finished folder (with its manifest) from inside the library folder
    /// into the library, under a free id derived from the title.
    pub fn adopt(&self, folder: &Path, title: &str) -> Result<Entry, LibraryError> {
        let base = slugify(title);
        let mut n = 1;
        loop {
            let id = if n == 1 { base.to_string() } else { format!("{base}-{n}") };
            if claim(folder, &self.root.join(&id))? {
                return self.get(&id);
            }
            n += 1;
        }
    }

    /// Remove what an interrupted import left behind. Folders younger than
    /// `min_age` may belong to an import that is still running.
    pub fn clean_up(&self, min_age: Duration) {
        for dir in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let ours = dir.file_name().to_string_lossy().starts_with(STAGING_PREFIX);
            let age = dir.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if ours && age.is_some_and(|a| a >= min_age) {
                let _ = fs::remove_dir_all(dir.path());
            }
        }
    }

    /// Import a single file by copying it into a new folder.
    pub fn import_file(&self, source: &Path, mut manifest: Manifest, progress: Progress) -> Result<Entry, LibraryError> {
        let file_name = source
            .file_name()
            .ok_or_else(|| LibraryError::InvalidId(source.display().to_string()))?
            .to_string_lossy()
            .into_owned();
        manifest.entry = file_name;
        let mut meter = Meter::new(fs::metadata(source)?.len(), progress);
        self.install(&manifest, |dir| meter.copy_file(source, &dir.join(&manifest.entry)))
    }

    /// Import a folder (e.g. an HTML wallpaper with assets) by copying it recursively.
    pub fn import_dir(&self, source: &Path, manifest: Manifest, progress: Progress) -> Result<Entry, LibraryError> {
        fs::create_dir_all(&self.root)?;
        if self.root.canonicalize()?.starts_with(source.canonicalize()?) {
            return Err(LibraryError::ContainsLibrary);
        }
        let mut meter = Meter::new(dir_size(source)?, progress);
        self.install(&manifest, |dir| copy_dir(source, dir, &mut meter))
    }

    /// Take a wallpaper out of the library. Its folder is moved aside in one step
    /// before anything is deleted, so it goes as a whole or stays as it is.
    /// Programs that still use one of its files get `patience` to close it.
    pub fn remove(&self, id: &str, patience: Duration) -> Result<(), LibraryError> {
        validate_id(id)?;
        let dir = self.root.join(id);
        if !dir.join(MANIFEST_FILE).exists() {
            return Err(LibraryError::NotFound(id.into()));
        }
        let give_up = Instant::now() + patience;
        let aside = loop {
            let aside = self.hidden_name();
            match fs::rename(&dir, &aside) {
                Ok(()) => break aside,
                Err(e) if e.kind() == io::ErrorKind::NotFound || Instant::now() >= give_up => return Err(e.into()),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        // What is left now is nobody's wallpaper; `clean_up` takes it later.
        let _ = fs::remove_dir_all(aside);
        Ok(())
    }

    /// Change the manifest of a wallpaper. Nothing is written when `change` fails.
    /// Changes from several threads wait for each other, so none of them is lost;
    /// `change` must not call this again.
    pub fn edit<E: From<LibraryError>>(&self, id: &str, change: impl FnOnce(&mut Manifest) -> Result<(), E>) -> Result<Entry, E> {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let mut entry = self.get(id)?;
        change(&mut entry.manifest)?;
        file_util::write_atomic(&entry.dir.join(MANIFEST_FILE), entry.manifest.to_toml().as_bytes()).map_err(LibraryError::Io)?;
        Ok(entry)
    }
}

/// Also for a file or a link that leads nowhere.
fn is_taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Move a finished folder to its place. False when the place is taken. The rename
/// itself decides, so two at once cannot end up in one folder.
fn claim(folder: &Path, target: &Path) -> io::Result<bool> {
    let mut retries = 0;
    loop {
        if is_taken(target) {
            return Ok(false);
        }
        match fs::rename(folder, target) {
            Ok(()) => return Ok(true),
            Err(_) if is_taken(target) => {}
            // Virus scanners keep new files open for a moment.
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && retries < 20 => {
                retries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e),
        }
    }
}

fn validate_id(id: &str) -> Result<(), LibraryError> {
    let ok = !id.is_empty()
        && id.len() <= 96
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !id.starts_with('-');
    if ok {
        Ok(())
    } else {
        Err(LibraryError::InvalidId(id.into()))
    }
}

fn dir_size(dir: &Path) -> io::Result<u64> {
    let mut size = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            size += dir_size(&entry.path())?;
        } else if ty.is_file() {
            size += entry.metadata()?.len();
        }
    }
    Ok(size)
}

fn copy_dir(from: &Path, to: &Path, meter: &mut Meter) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_dir(&entry.path(), &target, meter)?;
        } else if ty.is_file() {
            meter.copy_file(&entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Kind;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("nouwall-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    fn shader(title: &str) -> Manifest {
        Manifest::new(title, Kind::Shader, "main.glsl")
    }

    #[test]
    fn create_scan_remove() {
        let root = tmp("lib");
        let lib = Library::new(&root);
        assert!(lib.scan().0.is_empty());
        lib.create("b-waves", &shader("Waves"), &[("main.glsl", b"void mainImage(){}")]).unwrap();
        lib.create("a-aurora", &shader("aurora"), &[("main.glsl", b"")]).unwrap();
        fs::create_dir_all(root.join("broken")).unwrap();
        fs::write(root.join("broken").join(MANIFEST_FILE), "kind = 3").unwrap();
        let (entries, errors) = lib.scan();
        assert_eq!(entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a-aurora", "b-waves"]);
        assert_eq!(errors.len(), 1);
        lib.remove("b-waves", Duration::ZERO).unwrap();
        assert!(matches!(lib.get("b-waves"), Err(LibraryError::NotFound(_))));
        assert_eq!(names(&root), ["a-aurora", "broken"], "nothing left, not even hidden");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_folder_in_use_stays_whole_until_it_is_free() {
        use std::os::unix::fs::PermissionsExt;
        let root = tmp("in-use");
        let lib = Library::new(&root);
        lib.create("clip", &shader("Clip"), &[("main.glsl", b"a"), ("more.png", b"b")]).unwrap();
        // Stands in for a file that is open on Windows: the folder cannot move.
        let lock = |mode| fs::set_permissions(&root, fs::Permissions::from_mode(mode)).unwrap();
        lock(0o555);
        assert!(matches!(lib.remove("clip", Duration::from_millis(150)), Err(LibraryError::Io(_))));
        assert_eq!(names(&root.join("clip")), ["main.glsl", "more.png", MANIFEST_FILE]);
        std::thread::scope(|s| {
            let removed = s.spawn(|| lib.remove("clip", Duration::from_secs(20)));
            std::thread::sleep(Duration::from_millis(150));
            lock(0o755);
            removed.join().unwrap().unwrap();
        });
        assert!(names(&root).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn create_never_writes_into_an_existing_folder() {
        let root = tmp("taken");
        let lib = Library::new(&root);
        lib.create("waves", &shader("Mine"), &[("main.glsl", b"mine")]).unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        for id in ["waves", "empty"] {
            let again = lib.create(id, &shader("Theirs"), &[("main.glsl", b"theirs"), ("more.png", b"")]);
            assert!(matches!(again, Err(LibraryError::Exists(_))), "{id}");
        }
        assert_eq!(names(&root.join("waves")), ["main.glsl", MANIFEST_FILE]);
        assert_eq!(fs::read(root.join("waves/main.glsl")).unwrap(), b"mine");
        assert_eq!(lib.get("waves").unwrap().manifest.title, "Mine");
        assert_eq!(names(&root), ["empty", "waves"]);
        fs::remove_dir_all(root).unwrap();
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut n: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    }

    #[test]
    fn a_failed_import_leaves_nothing_behind() {
        let root = tmp("failed");
        let lib = Library::new(&root);
        let half = lib.install(&shader("Waves"), |dir| {
            fs::write(dir.join("main.glsl"), b"half")?;
            assert!(lib.scan().0.is_empty() && lib.scan().1.is_empty(), "not visible while copying");
            Err(io::Error::other("disk full"))
        });
        assert!(half.is_err());
        assert!(lib.import_file(&root.join("missing.glsl"), shader("Missing"), &mut |_, _| true).is_err());
        assert!(names(&root).is_empty(), "{:?}", names(&root));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imports_at_the_same_time_get_their_own_folder() {
        let root = tmp("race");
        let lib = Library::new(&root);
        let mut ids: Vec<String> = std::thread::scope(|s| {
            let work: Vec<_> = (0..16)
                .map(|i| {
                    let lib = &lib;
                    s.spawn(move || {
                        let e = lib.install(&shader("Same Title"), |dir| fs::write(dir.join("main.glsl"), i.to_string())).unwrap();
                        assert_eq!(fs::read_to_string(e.entry_path().unwrap()).unwrap(), i.to_string());
                        e.id
                    })
                })
                .collect();
            work.into_iter().map(|w| w.join().unwrap()).collect()
        });
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 16);
        assert_eq!(names(&root), ids);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_leftovers_are_removed() {
        let root = tmp("leftovers");
        let lib = Library::new(&root);
        lib.create("waves", &shader("Waves"), &[("main.glsl", b"")]).unwrap();
        fs::create_dir_all(root.join(".import-1-0")).unwrap();
        lib.clean_up(Duration::from_secs(3600));
        assert_eq!(names(&root), [".import-1-0", "waves"], "may still be running");
        lib.clean_up(Duration::ZERO);
        assert_eq!(names(&root), ["waves"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_around_the_library_is_refused() {
        let root = tmp("around");
        let lib = Library::new(root.join("nouwall").join("library"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("index.html"), b"").unwrap();
        let page = Manifest { kind: Kind::Web, entry: "index.html".into(), ..shader("Page") };
        assert!(matches!(lib.import_dir(&root, page, &mut |_, _| true), Err(LibraryError::ContainsLibrary)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folders_are_recognised() {
        let root = tmp("inspect");
        let folder = |name: &str, files: &[(&str, &str)]| {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            for (file, text) in files {
                fs::write(dir.join(file), text).unwrap();
            }
            inspect_folder(&dir)
        };
        let mine = Manifest { author: "someone".into(), ..shader("Mine") };
        let toml = mine.to_toml();
        assert_eq!(folder("own", &[(MANIFEST_FILE, &toml), ("main.glsl", ""), ("index.html", "")]).unwrap(), FolderContent::Wallpaper(Box::new(mine)));
        assert!(matches!(folder("no-entry", &[(MANIFEST_FILE, &toml)]), Err(FolderError::EntryMissing(_))));
        let outside = Manifest { entry: "../own/main.glsl".into(), ..shader("Outside") }.to_toml();
        assert!(matches!(folder("outside", &[(MANIFEST_FILE, &outside)]), Err(FolderError::EntryMissing(_))));
        assert!(matches!(folder("broken", &[(MANIFEST_FILE, "title =")]), Err(FolderError::Manifest(_))));
        assert_eq!(folder("page", &[("index.htm", ""), ("clip.mp4", "")]).unwrap(), FolderContent::WebPage("index.htm".into()));
        assert_eq!(folder("one", &[("Clip.MP4", ""), ("notes.txt", "")]).unwrap(), FolderContent::SingleFile(root.join("one").join("Clip.MP4")));
        match folder("many", &[("b.mp4", ""), ("a.glsl", "")]) {
            Err(FolderError::Several(names)) => assert_eq!(names, ["a.glsl", "b.mp4"]),
            other => panic!("{other:?}"),
        }
        assert!(matches!(folder("empty", &[("notes.txt", "")]), Err(FolderError::Nothing)));
        assert_eq!(folder("picture", &[("a.png", "")]).unwrap(), FolderContent::SingleFile(root.join("picture").join("a.png")));
        assert_eq!(folder("pictures", &[("b10.png", ""), ("b2.jpg", "")]).unwrap(), FolderContent::Pictures("b2.jpg".into()));
        assert_eq!(folder("textured", &[("a.glsl", ""), ("iChannel0.png", "")]).unwrap(), FolderContent::ShaderWithImages("a.glsl".into()));
        assert!(matches!(folder("thumbnail", &[("a.mp4", ""), ("a.jpg", "")]).unwrap(), FolderContent::SingleFile(_)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_path_traversal() {
        let lib = Library::new(tmp("trav"));
        assert!(matches!(lib.get("../etc"), Err(LibraryError::InvalidId(_))));
        assert!(matches!(lib.remove("..", Duration::ZERO), Err(LibraryError::InvalidId(_))));
    }

    #[test]
    fn rejects_entries_outside_the_wallpaper_folder() {
        let root = tmp("outside");
        let lib = Library::new(&root);
        for (i, entry) in [
            "../other/clip.mp4",
            "sub/../../other/clip.mp4",
            r"..\..\secret.mp4",
            "/etc/passwd",
            r"C:\Windows\win.ini",
            "C:relative.mp4",
            r"\\server\share\clip.mp4",
            "//server/share/clip.mp4",
            r"\\?\C:\clip.mp4",
            "clip.mp4:stream",
            "http://example.com/clip.mp4",
            "",
        ]
        .iter()
        .enumerate()
        {
            for kind in [Kind::Video, Kind::Shader, Kind::Web] {
                // Only web wallpapers may name a URL.
                if kind == Kind::Web && entry.starts_with("http") {
                    continue;
                }
                let id = format!("w{i}-{}", kind.label().to_lowercase());
                let m = Manifest { kind, entry: entry.to_string(), ..shader("Evil") };
                fs::create_dir_all(root.join(&id)).unwrap();
                fs::write(root.join(&id).join(MANIFEST_FILE), m.to_toml()).unwrap();
                assert!(lib.get(&id).is_err(), "{kind:?} entry {entry:?} was accepted");
            }
        }
        assert!(lib.scan().0.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn accepts_nested_and_remote_entries() {
        let root = tmp("nested");
        let lib = Library::new(&root);
        for (id, kind, entry) in [
            ("plain", Kind::Shader, "main.glsl"),
            ("nested", Kind::Web, "site/index.html"),
            ("backslash", Kind::Web, r"site\index.html"),
            ("dotted", Kind::Web, "./index.html"),
            ("odd-name", Kind::Video, "my clip (4K) v1..2 #1.mp4"),
            ("remote", Kind::Web, "https://example.com/"),
        ] {
            let m = Manifest { kind, entry: entry.into(), ..shader("Fine") };
            assert!(lib.create(id, &m, &[]).is_ok(), "{entry:?} was rejected");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn changes_from_several_threads_all_stay() {
        let root = tmp("edits");
        let lib = Library::new(&root);
        lib.create("clip", &shader("Clip"), &[]).unwrap();
        std::thread::scope(|s| {
            for n in 0..8 {
                let lib = &lib;
                s.spawn(move || {
                    for i in 0..20 {
                        let add = |m: &mut Manifest| {
                            m.tags.push(format!("{n}-{i}"));
                            Ok::<_, LibraryError>(())
                        };
                        lib.edit("clip", add).unwrap();
                    }
                });
            }
        });
        assert_eq!(lib.get("clip").unwrap().manifest.tags.len(), 160);
        let refused = lib.edit("clip", |m| {
            m.tags.clear();
            Err("no".to_string())
        });
        assert_eq!((refused.unwrap_err().as_str(), lib.get("clip").unwrap().manifest.tags.len()), ("no", 160));
        assert!(matches!(lib.edit("other", |_| Ok(())), Err(LibraryError::NotFound(_))));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn import_file_copies_and_dedupes_id() {
        let root = tmp("imp");
        let src = tmp("src");
        fs::create_dir_all(&src).unwrap();
        let file = src.join("clip.mp4");
        fs::write(&file, b"data").unwrap();
        let lib = Library::new(&root);
        let mut m = shader("Clip");
        m.kind = Kind::Video;
        let mut seen = (0, 0);
        let mut progress = |done, total| {
            seen = (done, total);
            true
        };
        let a = lib.import_file(&file, m.clone(), &mut progress).unwrap();
        let b = lib.import_file(&file, m.clone(), &mut progress).unwrap();
        assert_eq!(seen, (4, 4));
        assert!(lib.import_file(&file, m, &mut |_, _| false).is_err(), "cancelled");
        assert_eq!(names(&root), ["clip", "clip-2"]);
        assert_eq!((a.id.as_str(), b.id.as_str()), ("clip", "clip-2"));
        assert_eq!(fs::read(b.entry_path().unwrap()).unwrap(), b"data");
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(src).unwrap();
    }
}
