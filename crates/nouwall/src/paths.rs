//! Per-user locations: `%APPDATA%\nouwall` for config and library,
//! `%LOCALAPPDATA%\nouwall` for logs and the WebView2 cache.

use std::path::PathBuf;

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

pub fn config_dir() -> PathBuf {
    env_dir("APPDATA").join("nouwall")
}

pub fn local_dir() -> PathBuf {
    env_dir("LOCALAPPDATA").join("nouwall")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn profiles_file() -> PathBuf {
    config_dir().join("profiles.toml")
}

pub fn library_dir() -> PathBuf {
    config_dir().join("library")
}

pub fn log_file() -> PathBuf {
    local_dir().join("nouwall.log")
}

/// Where playlists are, so they go on after a restart.
pub fn rotation_file() -> PathBuf {
    local_dir().join("rotation.toml")
}

/// When each wallpaper was last on a monitor.
pub fn recent_file() -> PathBuf {
    local_dir().join("recent.toml")
}

/// Which wallpapers are known to work, see `nouwall_core::trial`.
pub fn trial_file() -> PathBuf {
    local_dir().join("trial.toml")
}

/// The engine's answer to `status <token>`, read and deleted by `nouwallctl`.
pub fn status_file(token: u32) -> PathBuf {
    local_dir().join(format!("status-{token}.json"))
}

/// Where Windows keeps its own copies of the wallpaper.
pub fn windows_themes_dir() -> PathBuf {
    env_dir("APPDATA").join(r"Microsoft\Windows\Themes")
}

pub fn webview_dir() -> PathBuf {
    local_dir().join("webview2")
}

/// Compiled shaders; can be deleted at any time.
pub fn shader_cache_dir() -> PathBuf {
    local_dir().join("shader-cache")
}

/// Folder holding the running executable (release zips ship `samples\` next to it).
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(PathBuf::from)
}
