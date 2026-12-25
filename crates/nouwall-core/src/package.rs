//! Wallpapers as single files: import from `.zip`, from a folder or from one
//! media file, and export to a `.zip` that imports back.
//!
//! A shared zip is not trusted. Files go to a staging folder first, every name
//! is checked, sizes are counted while unpacking (not read from the archive),
//! and only a complete, valid wallpaper is moved into the library.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::channels;
use crate::library::{Entry, Library, LibraryError, MANIFEST_FILE};
use crate::manifest::{Kind, Manifest};
use crate::safe_path;
use crate::slideshow::{self, Slideshow};
use crate::tr;

const STAGING: &str = ".import-";
/// Folder inside a package that holds pictures from outside the wallpaper.
const PICTURES: &str = "pictures";
const MANIFEST_MAX: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub files: usize,
    /// All files together, unpacked.
    pub total: u64,
    /// Unpacked size allowed per packed byte, once more than 64 MB came out.
    pub ratio: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { files: 5000, total: 4 << 30, ratio: 100 }
    }
}

#[derive(Debug)]
pub enum PackageError {
    Io(io::Error),
    /// Not a zip file, damaged, or using features nouwall does not read.
    Archive(String),
    Encrypted,
    TooManyFiles(usize),
    TooLarge(u64),
    /// Unpacks to far more than its size.
    Bomb,
    /// A name that could end up outside the wallpaper, or twice in it.
    BadName(String),
    NoWallpaper,
    Manifest(String),
    Library(LibraryError),
    Cancelled,
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        use PackageError::*;
        f.write_str(&match self {
            Io(e) if e.kind() == io::ErrorKind::StorageFull => tr!("the disk is full", "disk penuh"),
            Io(e) => e.to_string(),
            Archive(e) => tr!("the zip file cannot be read ({e})", "file zip tidak bisa dibaca ({e})"),
            Encrypted => tr!("zip files with a password are not supported", "file zip dengan kata sandi tidak didukung"),
            TooManyFiles(n) => tr!("more than {n} files", "lebih dari {n} file"),
            TooLarge(n) => tr!("larger than {} MB", "lebih besar dari {} MB", n >> 20),
            Bomb => tr!("the zip file unpacks to far more than its size", "isi file zip jauh lebih besar dari ukurannya"),
            BadName(n) => tr!("the file name \"{n}\" is not allowed", "nama file \"{n}\" tidak diizinkan"),
            NoWallpaper => tr!("no wallpaper found in it", "tidak ada wallpaper di dalamnya"),
            Manifest(e) => tr!("wallpaper.toml is not valid: {e}", "wallpaper.toml tidak valid: {e}"),
            Library(e) => e.to_string(),
            Cancelled => tr!("cancelled", "dibatalkan"),
        })
    }
}

impl std::error::Error for PackageError {}

impl From<io::Error> for PackageError {
    fn from(e: io::Error) -> Self {
        PackageError::Io(e)
    }
}

impl From<LibraryError> for PackageError {
    fn from(e: LibraryError) -> Self {
        PackageError::Library(e)
    }
}

impl From<zip::result::ZipError> for PackageError {
    fn from(e: zip::result::ZipError) -> Self {
        match e {
            zip::result::ZipError::Io(e) => PackageError::Io(e),
            other => PackageError::Archive(other.to_string()),
        }
    }
}

type Result<T> = std::result::Result<T, PackageError>;

/// Called with bytes done and bytes expected; return false to stop.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64) -> bool;

#[derive(Debug)]
pub struct Imported {
    pub entry: Entry,
    /// Files left out because a wallpaper has no use for them (programs, hidden files).
    pub skipped: usize,
}

/// Programs and shortcuts have no place in a wallpaper.
fn is_unwanted(path: &Path) -> bool {
    const EXTENSIONS: &[&str] = &[
        "exe", "dll", "scr", "com", "pif", "cpl", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "wsf", "wsh", "hta", "msi", "msp", "reg", "jar",
        "lnk", "url", "scf", "inf", "sys", "appref-ms", "application", "library-ms", "search-ms",
    ];
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    EXTENSIONS.contains(&ext)
        || matches!(name.as_str(), "thumbs.db" | "desktop.ini")
        || path.components().any(|c| {
            let c = c.as_os_str().to_string_lossy();
            c.starts_with('.') || c == "__MACOSX"
        })
}

/// A folder in the library that disappears again unless it is kept.
struct Staging {
    dir: PathBuf,
}

impl Staging {
    fn new(lib: &Library) -> Result<Self> {
        fs::create_dir_all(lib.root())?;
        for n in 0..1000 {
            let dir = lib.root().join(format!("{STAGING}{}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Self { dir }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists).into())
    }

    /// Write the manifest and move everything into the library.
    fn keep(self, lib: &Library, manifest: &Manifest) -> Result<Entry> {
        fs::write(self.dir.join(MANIFEST_FILE), manifest.to_toml())?;
        let id = lib.free_id(&manifest.title);
        fs::rename(&self.dir, lib.root().join(&id))?;
        Ok(lib.get(&id)?)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Remove what an import that was cut off (crash, power loss) left behind.
/// Only call this while no import is running.
pub fn clean_staging(lib: &Library) {
    let Ok(read) = fs::read_dir(lib.root()) else { return };
    for e in read.flatten() {
        if e.file_name().to_string_lossy().starts_with(STAGING) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// Copies bytes while enforcing the limits and reporting progress.
struct Meter<'a> {
    done: u64,
    expected: u64,
    packed: u64,
    limits: Limits,
    progress: Progress<'a>,
}

impl Meter<'_> {
    fn copy(&mut self, from: &mut dyn Read, to: &mut dyn Write) -> Result<()> {
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::InvalidData => return Err(PackageError::Archive(e.to_string())),
                Err(e) => return Err(e.into()),
            };
            self.done += n as u64;
            if self.done > self.limits.total {
                return Err(PackageError::TooLarge(self.limits.total));
            }
            if self.done > 64 << 20 && self.done > self.packed.saturating_mul(self.limits.ratio) {
                return Err(PackageError::Bomb);
            }
            to.write_all(&buf[..n])?;
            self.tick()?;
        }
    }

    fn tick(&mut self) -> Result<()> {
        if (self.progress)(self.done, self.expected.max(self.done)) {
            Ok(())
        } else {
            Err(PackageError::Cancelled)
        }
    }

    fn file(&mut self, from: &mut dyn Read, to: &Path) -> Result<()> {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        // create_new: two names that Windows sees as one must not overwrite each other.
        let out = File::options().write(true).create_new(true).open(to).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => PackageError::BadName(to.file_name().unwrap_or_default().to_string_lossy().into_owned()),
            _ => PackageError::Io(e),
        })?;
        let mut out = BufWriter::new(out);
        self.copy(from, &mut out)?;
        out.flush()?;
        Ok(())
    }
}

/// Import a zip made by [`export`], or any zip with a web page, a shader, a
/// video or pictures in it. `now` is the Unix time stored as import time.
pub fn import_zip(lib: &Library, zip: &Path, now: u64, limits: Limits, progress: Progress) -> Result<Imported> {
    let file = File::open(zip)?;
    let packed = file.metadata()?.len();
    let mut archive = ZipArchive::new(BufReader::new(file))?;
    if archive.len() > limits.files {
        return Err(PackageError::TooManyFiles(limits.files));
    }
    if archive.has_overlapping_files()? {
        return Err(PackageError::Bomb);
    }

    // Look at every name before writing anything.
    let mut plan: Vec<(usize, PathBuf)> = Vec::new();
    let mut names = HashSet::new();
    let (mut skipped, mut expected) = (0, 0u64);
    for i in 0..archive.len() {
        let f = archive.by_index_raw(i)?;
        let name = f.name()?.into_owned();
        if f.is_dir() {
            continue;
        }
        let bad = || PackageError::BadName(name.chars().take(80).collect());
        if f.is_symlink() {
            return Err(bad());
        }
        let path = safe_path::relative(&name).filter(|p| p.components().count() <= 16 && name.len() <= 240).ok_or_else(bad)?;
        if name.contains(['*', '?', '"', '<', '>', '|']) || !names.insert(path.to_string_lossy().to_lowercase()) {
            return Err(bad());
        }
        if f.encrypted() {
            return Err(PackageError::Encrypted);
        }
        if is_unwanted(&path) {
            skipped += 1;
            continue;
        }
        expected = expected.saturating_add(f.size());
        plan.push((i, path));
    }
    if expected > limits.total {
        return Err(PackageError::TooLarge(limits.total));
    }

    // Everything may sit in one top folder, as file managers pack it.
    let top = plan.first().and_then(|(_, p)| p.components().next()).map(|c| PathBuf::from(c.as_os_str()));
    let top = top.filter(|t| plan.iter().all(|(_, p)| p.components().count() > 1 && p.starts_with(t)));

    let staging = Staging::new(lib)?;
    let mut meter = Meter { done: 0, expected, packed, limits, progress };
    for (i, path) in plan {
        let inner = top.as_ref().and_then(|t| path.strip_prefix(t).ok()).unwrap_or(&path);
        let mut from = archive.by_index(i)?;
        meter.file(&mut from, &staging.dir.join(inner))?;
    }
    let title = title_from(zip);
    let manifest = inspect(&staging.dir, &title, now)?;
    Ok(Imported { entry: staging.keep(lib, &manifest)?, skipped })
}

/// Import a folder by copying it. It may hold a `wallpaper.toml`, a web page or
/// loose media files.
pub fn import_folder(lib: &Library, dir: &Path, now: u64, limits: Limits, progress: Progress) -> Result<Imported> {
    let (files, skipped) = walk(dir, limits.files)?;
    let expected = files.iter().map(|f| f.1).sum();
    let staging = Staging::new(lib)?;
    let mut meter = Meter { done: 0, expected, packed: u64::MAX, limits, progress };
    for (path, _) in &files {
        meter.file(&mut File::open(dir.join(path))?, &staging.dir.join(path))?;
    }
    let manifest = inspect(&staging.dir, &title_from(dir), now)?;
    Ok(Imported { entry: staging.keep(lib, &manifest)?, skipped })
}

/// Import one shader, video, page or picture. `manifest` has the title and what
/// is known about the file; its entry is set here.
pub fn import_file(lib: &Library, file: &Path, mut manifest: Manifest, progress: Progress) -> Result<Entry> {
    let name = file.file_name().ok_or(PackageError::NoWallpaper)?.to_string_lossy().into_owned();
    if !safe_path::is_plain_name(&name) {
        return Err(PackageError::BadName(name));
    }
    let mut from = File::open(file)?;
    let expected = from.metadata()?.len();
    let staging = Staging::new(lib)?;
    let mut meter = Meter { done: 0, expected, packed: u64::MAX, limits: Limits { total: u64::MAX, ..Default::default() }, progress };
    meter.file(&mut from, &staging.dir.join(&name))?;
    manifest.entry = name;
    staging.keep(lib, &manifest)
}

pub fn title_from(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().replace(['_', '-'], " ").trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Wallpaper".into())
}

/// Files below `dir` with their sizes. Links are not followed.
fn walk(dir: &Path, max: usize) -> Result<(Vec<(PathBuf, u64)>, usize)> {
    let (mut out, mut skipped) = (Vec::new(), 0);
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        for e in fs::read_dir(dir.join(&rel))? {
            let e = e?;
            let path = rel.join(e.file_name());
            let ty = e.file_type()?;
            if is_unwanted(&path) {
                skipped += 1;
            } else if ty.is_dir() {
                if path.components().count() < 16 {
                    todo.push(path);
                }
            } else if ty.is_file() {
                if out.len() >= max {
                    return Err(PackageError::TooManyFiles(max));
                }
                out.push((path, e.metadata()?.len()));
            }
        }
    }
    out.sort();
    Ok((out, skipped))
}

/// Work out the manifest of an unpacked wallpaper and check it.
fn inspect(dir: &Path, title: &str, now: u64) -> Result<Manifest> {
    let path = dir.join(MANIFEST_FILE);
    let mut m = if path.is_file() {
        if fs::metadata(&path)?.len() > MANIFEST_MAX {
            return Err(PackageError::Manifest(tr!("too long", "terlalu panjang")));
        }
        let text = fs::read_to_string(&path).map_err(|e| PackageError::Manifest(e.to_string()))?;
        Manifest::parse(&text).map_err(|e| PackageError::Manifest(e.message().to_string()))?
    } else {
        guess(dir, title)?
    };
    let invalid = |what: &str| PackageError::Manifest(tr!("{what} must name a file in the wallpaper", "{what} harus menunjuk file di dalam wallpaper"));
    if !m.is_remote() && safe_path::file_inside(dir, &m.entry).is_none() {
        return Err(invalid("entry"));
    }
    for c in &m.channels {
        if !c.source.eq_ignore_ascii_case(channels::AUDIO) && safe_path::file_inside(dir, &c.source).is_none() {
            return Err(invalid("channel"));
        }
    }
    if let Some(s) = &m.slideshow {
        if safe_path::folder_inside(dir, &s.folder).is_none() {
            return Err(invalid("slideshow"));
        }
    }
    if m.title.trim().is_empty() {
        m.title = title.to_string();
    }
    m.title = m.title.chars().filter(|c| !c.is_control()).take(120).collect();
    m.favourite = false;
    m.added = now;
    Ok(m)
}

/// A manifest for a folder that has none.
fn guess(dir: &Path, title: &str) -> Result<Manifest> {
    for index in ["index.html", "index.htm"] {
        if dir.join(index).is_file() {
            return Ok(Manifest::new(title, Kind::Web, index));
        }
    }
    let mut found: Vec<(Kind, String)> = Vec::new();
    for e in fs::read_dir(dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let kind = Path::new(&name).extension().and_then(|x| x.to_str()).and_then(Kind::from_extension);
        if let (Some(kind), true) = (kind, e.path().is_file()) {
            found.push((kind, name));
        }
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    let of = |kind: Kind| found.iter().filter(move |f| f.0 == kind).map(|f| f.1.clone()).collect::<Vec<_>>();
    let (shaders, videos, images, pages) = (of(Kind::Shader), of(Kind::Video), of(Kind::Image), of(Kind::Web));
    // A shader may come with pictures for its channels.
    match (shaders.as_slice(), videos.as_slice(), pages.as_slice(), images.as_slice()) {
        ([one], [], _, _) => Ok(Manifest { shader_cost: Some(2), ..Manifest::new(title, Kind::Shader, one) }),
        ([], [one], _, _) => Ok(Manifest::new(title, Kind::Video, one)),
        ([], [], [one], _) => Ok(Manifest::new(title, Kind::Web, one)),
        ([], [], [], [one]) => Ok(Manifest::new(title, Kind::Image, one)),
        ([], [], [], [_, ..]) => {
            let first = slideshow::list_images(dir, false).into_iter().next().ok_or(PackageError::NoWallpaper)?;
            Ok(Manifest { slideshow: Some(Slideshow::default()), ..Manifest::new(title, Kind::Image, first) })
        }
        _ => Err(PackageError::NoWallpaper),
    }
}

/// Write a wallpaper to `out` as a zip that others can import. Personal details
/// stay out: no favourite mark, no import time, and no path of a picture folder
/// elsewhere on this computer (`pictures`); its images are packed instead.
pub fn export(entry: &Entry, pictures: Option<&Path>, out: &Path, progress: Progress) -> Result<()> {
    let limits = Limits::default();
    let mut m = Manifest { favourite: false, added: 0, ..entry.manifest.clone() };
    let mut files: Vec<(PathBuf, String, u64)> = Vec::new();
    for (path, size) in walk(&entry.dir, limits.files)?.0 {
        if path != Path::new(MANIFEST_FILE) {
            files.push((entry.dir.join(&path), path.to_string_lossy().replace('\\', "/"), size));
        }
    }
    if let (Some(show), Some(root)) = (m.slideshow.as_mut(), pictures) {
        for rel in slideshow::list_images(root, show.subfolders) {
            let from = root.join(&rel);
            let size = fs::metadata(&from)?.len();
            files.push((from, format!("{PICTURES}/{rel}"), size));
        }
        show.folder = PICTURES.into();
    }
    if files.len() >= limits.files {
        return Err(PackageError::TooManyFiles(limits.files));
    }

    let tmp = out.with_extension("zip.part");
    let written = write_zip(&tmp, &m, &files, limits, progress);
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return written;
    }
    fs::rename(&tmp, out).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.into()
    })
}

fn write_zip(to: &Path, m: &Manifest, files: &[(PathBuf, String, u64)], limits: Limits, progress: Progress) -> Result<()> {
    let expected = files.iter().map(|f| f.2).sum();
    let mut meter = Meter { done: 0, expected, packed: u64::MAX, limits, progress };
    let mut zip = ZipWriter::new(BufWriter::new(File::create(to)?));
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(MANIFEST_FILE, deflated)?;
    zip.write_all(m.to_toml().as_bytes())?;
    for (path, name, size) in files {
        // Media is compressed already.
        let kind = Path::new(name).extension().and_then(|e| e.to_str()).and_then(Kind::from_extension);
        let options = match kind {
            Some(Kind::Video | Kind::Image) => deflated.compression_method(CompressionMethod::Stored),
            _ => deflated,
        };
        zip.start_file(name.as_str(), options.large_file(*size >= u64::from(u32::MAX)))?;
        meter.copy(&mut File::open(path)?, &mut zip)?;
    }
    zip.finish()?.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::tmp;

    fn go(_: u64, _: u64) -> bool {
        true
    }

    struct Fixture {
        root: PathBuf,
        lib: Library,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = tmp(name);
            fs::create_dir_all(&root).unwrap();
            Self { lib: Library::new(root.join("library")), root }
        }

        fn zip(&self, files: &[(&str, &[u8])]) -> PathBuf {
            let path = self.root.join("My_pack.zip");
            let mut z = ZipWriter::new(File::create(&path).unwrap());
            for (name, bytes) in files {
                z.start_file(*name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
                z.write_all(bytes).unwrap();
            }
            z.finish().unwrap();
            path
        }

        fn import(&self, files: &[(&str, &[u8])]) -> Result<Imported> {
            import_zip(&self.lib, &self.zip(files), 77, Limits::default(), &mut go)
        }

        /// Nothing may be left in or next to the library after a refused import.
        fn assert_clean(&self) {
            let left: Vec<_> = fs::read_dir(self.lib.root()).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
            assert!(left.is_empty(), "{left:?}");
            assert!(!self.root.join("evil.txt").exists() && !self.root.parent().unwrap().join("evil.txt").exists());
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    const SHADER: &[u8] = b"void mainImage(out vec4 c, in vec2 p) { c = vec4(1.0); }";
    const TOML: &[u8] = b"title = \"Rain\"\nkind = \"shader\"\nentry = \"rain.glsl\"\nfavourite = true\nadded = 5\n";

    #[test]
    fn a_package_with_a_manifest() {
        let f = Fixture::new("pkg-manifest");
        let i = f.import(&[("wallpaper.toml", TOML), ("rain.glsl", SHADER), ("img/a.png", b"x"), ("setup.exe", b"MZ"), (".hidden", b"")]).unwrap();
        assert_eq!((i.entry.id.as_str(), i.skipped), ("rain", 2));
        assert_eq!((i.entry.manifest.favourite, i.entry.manifest.added), (false, 77));
        assert!(i.entry.dir.join("img/a.png").is_file() && !i.entry.dir.join("setup.exe").exists());
        assert_eq!(f.lib.scan().0.len(), 1);
        assert!(f.lib.scan().1.is_empty());
    }

    #[test]
    fn a_top_folder_is_removed() {
        let f = Fixture::new("pkg-top");
        let i = f.import(&[("Rain/wallpaper.toml", TOML), ("Rain/rain.glsl", SHADER), ("__MACOSX/Rain/._rain.glsl", b"x")]).unwrap();
        assert!(i.entry.dir.join("rain.glsl").is_file());
    }

    #[test]
    fn packages_without_a_manifest_are_recognised() {
        let f = Fixture::new("pkg-guess");
        let kind = |files: &[(&str, &[u8])]| {
            let m = f.import(files).unwrap().entry.manifest;
            (m.kind, m.entry, m.slideshow.is_some(), m.title)
        };
        assert_eq!(kind(&[("site/index.html", b""), ("site/a.js", b"")]), (Kind::Web, "index.html".into(), false, "My pack".into()));
        assert_eq!(kind(&[("a.glsl", SHADER), ("iChannel0.png", b"")]), (Kind::Shader, "a.glsl".into(), false, "My pack".into()));
        assert_eq!(kind(&[("b10.jpg", b""), ("b2.jpg", b"")]), (Kind::Image, "b2.jpg".into(), true, "My pack".into()));
        assert_eq!(kind(&[("one.webp", b""), ("readme.txt", b"")]), (Kind::Image, "one.webp".into(), false, "My pack".into()));
        assert!(matches!(f.import(&[("readme.txt", b"")]), Err(PackageError::NoWallpaper)));
        assert!(matches!(f.import(&[("a.mp4", b""), ("b.mp4", b"")]), Err(PackageError::NoWallpaper)));
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        let f = Fixture::new("pkg-names");
        for name in ["../evil.txt", "a/../../evil.txt", "/evil.txt", "..\\evil.txt", "C:\\evil.txt", "a:b.txt", "nul.txt", "a./b", "a?b"] {
            let r = f.import(&[("wallpaper.toml", TOML), ("rain.glsl", SHADER), (name, b"x")]);
            assert!(matches!(r, Err(PackageError::BadName(_))), "{name}: {r:?}");
            f.assert_clean();
        }
    }

    #[test]
    fn links_and_double_names_are_refused() {
        let f = Fixture::new("pkg-links");
        let path = f.root.join("link.zip");
        let mut z = ZipWriter::new(File::create(&path).unwrap());
        z.start_file("rain.glsl", SimpleFileOptions::default()).unwrap();
        z.add_symlink("img", "/etc", SimpleFileOptions::default()).unwrap();
        z.finish().unwrap();
        assert!(matches!(import_zip(&f.lib, &path, 0, Limits::default(), &mut go), Err(PackageError::BadName(_))));
        assert!(matches!(f.import(&[("rain.glsl", SHADER), ("Rain.GLSL", SHADER)]), Err(PackageError::BadName(_))));
        // A file that is also used as a folder.
        assert!(f.import(&[("a.glsl", SHADER), ("a.glsl/b.png", b"x")]).is_err());
        f.assert_clean();
    }

    #[test]
    fn size_and_count_limits_hold() {
        let f = Fixture::new("pkg-limits");
        let zeros = vec![0u8; 3 << 20];
        let path = f.zip(&[("a.glsl", SHADER), ("b.txt", &zeros), ("c.txt", b"")]);
        let run = |limits| import_zip(&f.lib, &path, 0, limits, &mut go);
        assert!(matches!(run(Limits { files: 2, ..Default::default() }), Err(PackageError::TooManyFiles(2))));
        assert!(matches!(run(Limits { total: 1 << 20, ..Default::default() }), Err(PackageError::TooLarge(_))));
        f.assert_clean();
        assert!(run(Limits::default()).is_ok());
    }

    #[test]
    fn a_wrong_size_in_the_archive_does_not_help() {
        let f = Fixture::new("pkg-lie");
        let real = 3u32 << 20;
        let path = f.zip(&[("a.glsl", SHADER), ("b.txt", &vec![0u8; real as usize])]);
        // Claim 10 bytes in every header that has the real size.
        let mut bytes = fs::read(&path).unwrap();
        let (from, to) = (real.to_le_bytes(), 10u32.to_le_bytes());
        for i in 0..bytes.len() - 4 {
            if bytes[i..i + 4] == from {
                bytes[i..i + 4].copy_from_slice(&to);
            }
        }
        fs::write(&path, bytes).unwrap();
        let r = import_zip(&f.lib, &path, 0, Limits { total: 1 << 20, ..Default::default() }, &mut go);
        assert!(matches!(r, Err(PackageError::TooLarge(_) | PackageError::Archive(_))), "{r:?}");
        f.assert_clean();
    }

    #[test]
    fn bombs_are_stopped_early() {
        let f = Fixture::new("pkg-bomb");
        let path = f.zip(&[("a.glsl", SHADER), ("b.txt", &vec![0u8; 80 << 20])]);
        let mut most = 0;
        let r = import_zip(&f.lib, &path, 0, Limits::default(), &mut |done, _| {
            most = done;
            true
        });
        assert!(matches!(r, Err(PackageError::Bomb)), "{r:?}");
        assert!(most <= 65 << 20);
        f.assert_clean();
    }

    #[test]
    fn encrypted_and_damaged_files_are_refused() {
        let f = Fixture::new("pkg-damaged");
        let path = f.zip(&[("rain.glsl", SHADER)]);
        let good = fs::read(&path).unwrap();
        // Set the "encrypted" bit in the local and the central header.
        let mut bytes = good.clone();
        let central = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        bytes[6] |= 1;
        bytes[central + 8] |= 1;
        fs::write(&path, bytes).unwrap();
        let r = import_zip(&f.lib, &path, 0, Limits::default(), &mut go);
        assert!(matches!(r, Err(PackageError::Encrypted)), "{r:?}");
        for cut in [0, 10, good.len() / 2, good.len() - 5] {
            fs::write(&path, &good[..cut]).unwrap();
            assert!(import_zip(&f.lib, &path, 0, Limits::default(), &mut go).is_err(), "{cut}");
        }
        let mut bytes = good;
        bytes[45] ^= 0xff;
        fs::write(&path, bytes).unwrap();
        assert!(import_zip(&f.lib, &path, 0, Limits::default(), &mut go).is_err());
        f.assert_clean();
    }

    #[test]
    fn manifests_that_point_elsewhere_are_refused() {
        let f = Fixture::new("pkg-toml");
        for extra in [
            "entry = \"../evil.glsl\"",
            "entry = \"missing.glsl\"",
            "entry = \"rain.glsl\"\n[[channel]]\nindex = 0\nsource = \"\\\\\\\\host\\\\share\\\\a.png\"",
            "entry = \"rain.glsl\"\n[slideshow]\nfolder = \"C:/Users\"",
            "entry = 5",
        ] {
            let toml = format!("title = \"x\"\nkind = \"shader\"\n{extra}\n");
            let r = f.import(&[("wallpaper.toml", toml.as_bytes()), ("rain.glsl", SHADER)]);
            assert!(matches!(r, Err(PackageError::Manifest(_))), "{extra}: {r:?}");
            f.assert_clean();
        }
    }

    #[test]
    fn cancelling_leaves_nothing_behind() {
        let f = Fixture::new("pkg-cancel");
        let path = f.zip(&[("a.glsl", SHADER)]);
        assert!(matches!(import_zip(&f.lib, &path, 0, Limits::default(), &mut |_, _| false), Err(PackageError::Cancelled)));
        f.assert_clean();
        fs::create_dir_all(f.lib.root().join(".import-1-0")).unwrap();
        assert!(f.lib.scan().1.is_empty());
        clean_staging(&f.lib);
        f.assert_clean();
    }

    #[test]
    fn export_imports_back() {
        let f = Fixture::new("pkg-roundtrip");
        let first = f.import(&[("wallpaper.toml", TOML), ("rain.glsl", SHADER), ("img/a.png", b"data")]).unwrap().entry;
        fs::write(first.dir.join(".builtin"), b"").unwrap();
        let out = f.root.join("Rain.zip");
        let mut seen = (0, 0);
        export(&first, None, &out, &mut |d, t| {
            seen = (d, t);
            true
        })
        .unwrap();
        assert!(seen.0 == seen.1 && seen.0 > 0);
        assert!(!f.root.join("Rain.zip.part").exists());
        let second = import_zip(&f.lib, &out, 99, Limits::default(), &mut go).unwrap();
        assert_eq!((second.entry.id.as_str(), second.skipped, second.entry.manifest.added), ("rain-2", 0, 99));
        assert_eq!(fs::read(second.entry.dir.join("img/a.png")).unwrap(), b"data");
        assert_eq!(second.entry.manifest.entry, "rain.glsl");
    }

    #[test]
    fn export_packs_pictures_from_outside_without_their_path() {
        let f = Fixture::new("pkg-pictures");
        let mine = f.root.join("Private Pictures");
        fs::create_dir_all(mine.join("sub")).unwrap();
        fs::write(mine.join("1.jpg"), b"one").unwrap();
        fs::write(mine.join("sub/2.jpg"), b"two").unwrap();
        let m = Manifest { slideshow: Some(Slideshow { subfolders: true, ..Default::default() }), ..Manifest::new("Trip", Kind::Image, "cover.jpg") };
        let e = f.lib.create("trip", &m, &[("cover.jpg", b"c")]).unwrap();
        let out = f.root.join("trip.zip");
        export(&e, Some(&mine), &out, &mut go).unwrap();
        let raw = fs::read(&out).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"Private"));
        let back = import_zip(&f.lib, &out, 1, Limits::default(), &mut go).unwrap().entry;
        assert_eq!(back.manifest.slideshow.as_ref().unwrap().folder, "pictures");
        assert_eq!(fs::read(back.dir.join("pictures/sub/2.jpg")).unwrap(), b"two");
    }

    #[test]
    fn folders_and_single_files() {
        let f = Fixture::new("pkg-folder");
        let src = f.root.join("My site");
        fs::create_dir_all(src.join("js")).unwrap();
        fs::write(src.join("index.html"), b"<html>").unwrap();
        fs::write(src.join("js/a.js"), b"1").unwrap();
        fs::write(src.join("run.bat"), b"1").unwrap();
        let i = import_folder(&f.lib, &src, 3, Limits::default(), &mut go).unwrap();
        assert_eq!((i.entry.id.as_str(), i.skipped, i.entry.manifest.kind), ("my-site", 1, Kind::Web));
        let clip = f.root.join("ocean clip.mp4");
        fs::write(&clip, b"data").unwrap();
        let e = import_file(&f.lib, &clip, Manifest::new(title_from(&clip), Kind::Video, ""), &mut go).unwrap();
        assert_eq!((e.id.as_str(), e.manifest.entry.as_str()), ("ocean-clip", "ocean clip.mp4"));
        assert!(import_folder(&f.lib, &f.root.join("missing"), 0, Limits::default(), &mut go).is_err());
    }
}
