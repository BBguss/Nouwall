//! Operations shared by the CLI, the tray and the settings window.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use nouwall_core::policy::{self, Warning};
use nouwall_core::tier::{classify, TierReport};
use nouwall_core::library::{inspect_folder, FolderContent, FolderError, LibraryError};
use nouwall_core::package::{self, title_from, Limits, PackageError};
use nouwall_core::shader_limits;
use nouwall_core::shader_source::{assemble, standalone, FullShader};
use nouwall_core::{
    params, picture, slideshow, Config, ConfigFile, Entry, HardwareInfo, Kind, Library, Manifest, MonitorInfo, MonitorTarget, Param,
    ParamValue, Profiles, Progress, ShaderError, ShaderLang, Slideshow, Values, VideoMeta,
};
use nouwall_core::{i18n, tr, Lang};

use crate::{media_info, paths};

pub fn library() -> Library {
    Library::new(paths::library_dir())
}

pub fn config_file() -> ConfigFile {
    ConfigFile::new(paths::config_file())
}

/// For commands that only read settings: defaults when the file is unusable.
/// Never save the result; see `ConfigFile::load` for that.
pub fn config_or_default() -> Config {
    config_file().load().unwrap_or_else(|e| {
        log::error!("{e}; using defaults");
        Config::default()
    })
}

/// Save settings that were read a moment ago.
pub fn save_config(config: &Config) -> std::io::Result<()> {
    config_file().save(config).map(tell_kept)
}

/// Save settings that started as `base`, and return them with what somebody else
/// changed in the file since then.
pub fn save_changes(base: &Config, config: &Config) -> std::io::Result<Config> {
    let (now, kept) = config_file().save_changes(base, config)?;
    tell_kept(kept);
    Ok(now)
}

fn tell_kept(copy: Option<std::path::PathBuf>) {
    if let Some(copy) = copy {
        log::warn!("config.toml had an error; it was kept as {}", copy.display());
    }
}

pub fn load_profiles() -> Profiles {
    match fs::read_to_string(paths::profiles_file()) {
        Ok(text) => Profiles::with_override(&text).unwrap_or_else(|e| {
            log::error!("profiles.toml is invalid: {e}");
            Profiles::builtin()
        }),
        Err(_) => Profiles::builtin(),
    }
}

/// Windows display language as a tag ("id", "en", ...).
fn system_language() -> &'static str {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    // Primary language id 0x21 is Indonesian.
    if unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x21 {
        "id"
    } else {
        "en"
    }
}

/// Make the configured language active for every string built from now on.
pub fn apply_language(config: &Config) -> Lang {
    let lang = config.general.language.resolve(system_language());
    i18n::set(lang);
    lang
}

pub fn tier_report(hw: &HardwareInfo, profiles: &Profiles, config: &Config) -> TierReport {
    classify(hw, profiles, config.general.tier_override)
}

/// Monitor a warning check is made against: the chosen one, or the largest.
pub fn target_monitor(hw: &HardwareInfo, target: &MonitorTarget) -> Option<MonitorInfo> {
    match target {
        MonitorTarget::Index(i) => hw.monitors.get(*i).cloned(),
        MonitorTarget::All(_) => hw.monitors.iter().max_by_key(|m| u64::from(m.width) * u64::from(m.height)).cloned(),
    }
    .or_else(|| hw.monitors.first().cloned())
}

/// Put a wallpaper on all monitors, or on one of the connected ones.
pub fn assign(config: &mut Config, hw: &HardwareInfo, target: MonitorTarget, id: &str) {
    match &target {
        MonitorTarget::Index(i) => match hw.monitors.get(*i) {
            Some(m) => config.assign_to(m, id),
            None => config.assign(target, id),
        },
        MonitorTarget::All(_) => config.assign(target, id),
    }
}

/// The wallpaper on the primary monitor.
pub fn primary_wallpaper<'a>(config: &'a Config, monitors: &[MonitorInfo]) -> Option<&'a str> {
    config.wallpaper_for(monitors.first()?, monitors)
}

pub fn warnings(entry: &Entry, hw: &HardwareInfo, report: &TierReport, target: &MonitorTarget) -> Vec<Warning> {
    let monitor = target_monitor(hw, target).unwrap_or_else(MonitorInfo::placeholder);
    policy::evaluate(&entry.manifest, hw, report, &monitor)
}

/// Resolution, frame rate and codec; without them the wallpaper still works.
fn video_info(path: &Path) -> Option<VideoMeta> {
    media_info::read(path).map_err(|e| log::warn!("cannot read video info for {}: {e}", path.display())).ok()
}

fn folder_error(e: FolderError) -> String {
    match e {
        FolderError::Nothing => tr!(
            "There is no index.html, wallpaper.toml, video, shader or picture in it",
            "Tidak ada index.html, wallpaper.toml, video, shader, atau gambar di dalamnya"
        ),
        FolderError::Several(names) => {
            let names = names.join(", ");
            tr!("The folder has several videos or shaders ({names}). Import the one you want as a file.", "Folder berisi beberapa video atau shader ({names}). Impor salah satunya sebagai file.")
        }
        FolderError::EntryMissing(entry) => tr!("The file \"{entry}\" named in wallpaper.toml is not in the folder", "File \"{entry}\" yang disebut di wallpaper.toml tidak ada di folder"),
        FolderError::Manifest(e) => tr!("The wallpaper.toml in the folder has an error: {e}", "wallpaper.toml di folder itu bermasalah: {e}"),
        FolderError::Io(e) => tr!("The folder cannot be read: {e}", "Folder tidak bisa dibaca: {e}"),
    }
}

fn import_error(e: LibraryError) -> String {
    match e {
        LibraryError::ContainsLibrary => tr!("This folder contains the nouwall library itself. Choose a smaller folder.", "Folder ini memuat library nouwall sendiri. Pilih folder yang lebih kecil."),
        LibraryError::Io(e) => tr!("The files could not be copied: {e}", "File gagal disalin: {e}"),
        e => e.to_string(),
    }
}

fn package_error(e: PackageError) -> String {
    match e {
        PackageError::Folder(e) => folder_error(e),
        PackageError::Library(e) => import_error(e),
        e => tr!("The zip file was not imported: {e}", "File zip tidak diimpor: {e}"),
    }
}

/// Seconds since 1970, for "added" and saved frames.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Import a file (shader, video, html, picture or zip) or a folder: one with a
/// `wallpaper.toml`, an `index.html`, a single video or shader, or pictures. May
/// copy a lot; the engine calls it on a worker thread.
pub fn import_path(lib: &Library, path: &Path, progress: Progress) -> Result<Entry, String> {
    if path.is_dir() {
        let manifest = match inspect_folder(path).map_err(folder_error)? {
            FolderContent::SingleFile(file) => return import_path(lib, &file, progress),
            content => {
                let mut m = content.into_manifest(&title_from(path));
                m.display = m.display.sanitized();
                m.added = unix_now();
                if m.kind == Kind::Video && m.video.is_none() {
                    m.video = video_info(&path.join(&m.entry));
                }
                m
            }
        };
        return lib.import_dir(path, manifest, progress).map_err(import_error);
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("zip") {
        let done = package::import_zip(lib, path, unix_now(), Limits::default(), progress).map_err(package_error)?;
        if done.skipped > 0 {
            log::warn!("{}: {} files left out (programs or hidden files)", done.entry.id, done.skipped);
        }
        let mut entry = done.entry;
        refresh_video_meta(lib, &mut entry);
        return Ok(entry);
    }
    let kind = Kind::from_extension(ext).ok_or_else(|| tr!(".{ext} files are not supported", "format .{ext} tidak didukung"))?;
    let mut manifest = FolderContent::SingleFile(path.into()).into_manifest(&title_from(path));
    manifest.added = unix_now();
    if kind == Kind::Video {
        manifest.video = video_info(path);
    }
    lib.import_file(path, manifest, progress).map_err(import_error)
}

/// Add a slideshow of the pictures in a folder that stays where it is. The
/// library only gets a small cover; the caller notes the folder in
/// `Config::slideshow_folders`.
pub fn add_slideshow(lib: &Library, folder: &Path, show: Slideshow) -> Result<Entry, String> {
    let found = slideshow::list_images(folder, show.subfolders, 0).map_err(|e| folder_error(e.into()))?;
    let Some(first) = found.files.first() else {
        return Err(tr!("There are no pictures (png, jpg, webp) in this folder", "Tidak ada gambar (png, jpg, webp) di folder ini"));
    };
    let manifest = Manifest { added: unix_now(), slideshow: Some(show), ..Manifest::new(title_from(folder), Kind::Image, "cover.jpg") };
    lib.install(&manifest, |dir| picture::save_cover(&folder.join(first), &dir.join("cover.jpg")).map_err(std::io::Error::other)).map_err(import_error)
}

/// Write a wallpaper to a zip that `import_path` reads back.
pub fn export(entry: &Entry, config: &Config, out: &Path, progress: Progress) -> Result<(), String> {
    let pictures = config.slideshow_folders.get(&entry.id).map(Path::new);
    package::export(entry, pictures, out, progress).map_err(|e| tr!("The wallpaper was not exported: {e}", "Wallpaper tidak diekspor: {e}"))
}

pub fn import_url(lib: &Library, url: &str, title: &str) -> Result<Entry, String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(tr!("The URL must start with http:// or https://", "URL harus diawali http:// atau https://"));
    }
    let title = if title.trim().is_empty() { url } else { title.trim() };
    lib.install(&Manifest { added: unix_now(), ..Manifest::new(title, Kind::Web, url) }, |_| Ok(())).map_err(import_error)
}

/// Change the `wallpaper.toml` of a wallpaper.
pub fn edit_manifest(lib: &Library, id: &str, edit: impl FnOnce(&mut Manifest) -> Result<(), String>) -> Result<Entry, String> {
    let mut entry = lib.get(id).map_err(|e| e.to_string())?;
    edit(&mut entry.manifest)?;
    lib.update_manifest(id, &entry.manifest).map_err(|e| e.to_string())?;
    Ok(entry)
}

/// Source and parameters of a shader wallpaper.
pub struct Shader {
    pub lang: ShaderLang,
    pub source: String,
    pub params: Vec<Param>,
    /// `@param` lines that cannot be used.
    pub mistakes: Vec<ShaderError>,
}

impl Shader {
    pub fn read(entry: &Entry) -> Result<Self, String> {
        let path = entry.entry_path().map_err(|e| e.to_string())?;
        if fs::metadata(&path).is_ok_and(|m| m.len() > shader_limits::MAX_BYTES as u64) {
            return Err(shader_limits::too_long());
        }
        let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (params, mistakes) = params::collect(&source, &entry.manifest.params);
        let mistakes = mistakes.into_iter().map(|e| ShaderError { line: e.line, column: 0, message: e.message }).collect();
        Ok(Self { lang: ShaderLang::from_path(&path), source, params, mistakes })
    }

    /// What the compiler gets.
    pub fn full(&self) -> FullShader {
        assemble(self.lang, &self.source, &self.params)
    }

    /// The source with `values` filled in.
    pub fn with_values(&self, values: &Values) -> String {
        standalone(self.lang, &self.source, &self.params, values)
    }

    /// Check `values` against the declared parameters and merge them into
    /// `saved`. `None` puts a parameter back to its default.
    pub fn merge(&self, saved: &mut Values, values: BTreeMap<String, Option<ParamValue>>) -> Result<(), String> {
        for (name, value) in values {
            let p = self.params.iter().find(|p| p.name == name);
            let p = p.ok_or_else(|| tr!("This wallpaper has no parameter \"{name}\"", "Wallpaper ini tidak punya parameter \"{name}\""))?;
            match value {
                None => drop(saved.remove(&name)),
                Some(v) if p.accepts(&v) => drop(saved.insert(name, v)),
                Some(_) => return Err(tr!("This value does not fit \"{name}\"", "Nilai ini tidak cocok untuk \"{name}\"")),
            }
        }
        // Values of parameters that no longer exist.
        saved.retain(|name, _| self.params.iter().any(|p| p.name == *name));
        Ok(())
    }
}

/// Re-read video metadata for entries imported before the info was available.
pub fn refresh_video_meta(lib: &Library, entry: &mut Entry) {
    if entry.manifest.kind != Kind::Video || entry.manifest.video.is_some() {
        return;
    }
    let Ok(path) = entry.entry_path() else { return };
    if let Some(v) = video_info(&path) {
        // Reading takes a moment, and the manifest may have changed meanwhile.
        if let Ok(now) = lib.get(&entry.id) {
            entry.manifest = now.manifest;
        }
        entry.manifest.video = Some(v);
        let _ = lib.update_manifest(&entry.id, &entry.manifest);
    }
}
