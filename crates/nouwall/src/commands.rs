//! Operations shared by the CLI, the tray and the settings window.

use std::fs;
use std::path::Path;

use nouwall_core::policy::{self, Warning};
use nouwall_core::tier::{classify, TierReport};
use nouwall_core::{Config, ConfigFile, Entry, HardwareInfo, Kind, Library, Manifest, MonitorInfo, MonitorTarget, Profiles};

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

pub fn save_config(config: &Config) -> std::io::Result<()> {
    if let Some(copy) = config_file().save(config)? {
        log::warn!("config.toml had an error; it was kept as {}", copy.display());
    }
    Ok(())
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

fn title_from(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().replace(['_', '-'], " "))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Wallpaper".into())
}

/// Import a file (shader / video / html) or a folder containing `index.html`.
pub fn import_path(lib: &Library, path: &Path) -> Result<Entry, String> {
    if path.is_dir() {
        let index = ["index.html", "index.htm"].iter().find(|n| path.join(n).exists()).ok_or_else(|| tr!("the folder has no index.html", "folder tidak berisi index.html"))?;
        let manifest = Manifest {
            title: title_from(path),
            kind: Kind::Web,
            entry: (*index).into(),
            author: String::new(),
            description: String::new(),
            video: None,
            shader_cost: None,
            display: Default::default(),
        };
        return lib.import_dir(path, manifest).map_err(|e| e.to_string());
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let kind = Kind::from_extension(ext).ok_or_else(|| tr!(".{ext} files are not supported", "format .{ext} tidak didukung"))?;
    let video = if kind == Kind::Video {
        match media_info::read(path) {
            Ok(v) => Some(v),
            Err(e) => {
                log::warn!("cannot read video info for {}: {e}", path.display());
                None
            }
        }
    } else {
        None
    };
    let manifest = Manifest {
        title: title_from(path),
        kind,
        entry: String::new(),
        author: String::new(),
        description: String::new(),
        video,
        shader_cost: (kind == Kind::Shader).then_some(2),
        display: Default::default(),
    };
    lib.import_file(path, manifest).map_err(|e| e.to_string())
}

pub fn import_url(lib: &Library, url: &str, title: &str) -> Result<Entry, String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(tr!("The URL must start with http:// or https://", "URL harus diawali http:// atau https://"));
    }
    let title = if title.trim().is_empty() { url.to_string() } else { title.trim().to_string() };
    let manifest = Manifest {
        title: title.clone(),
        kind: Kind::Web,
        entry: url.into(),
        author: String::new(),
        description: String::new(),
        video: None,
        shader_cost: None,
        display: Default::default(),
    };
    let id = lib.free_id(&title);
    lib.create(&id, &manifest, &[]).map_err(|e| e.to_string())
}

/// Re-read video metadata for entries imported before the info was available.
pub fn refresh_video_meta(lib: &Library, entry: &mut Entry) {
    if entry.manifest.kind != Kind::Video || entry.manifest.video.is_some() {
        return;
    }
    let Ok(path) = entry.entry_path() else { return };
    if let Ok(v) = media_info::read(&path) {
        entry.manifest.video = Some(v);
        let _ = lib.update_manifest(&entry.id, &entry.manifest);
    }
}
