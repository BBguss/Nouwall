//! `config.toml`: user settings and which wallpaper runs on which monitor.

use serde::{Deserialize, Serialize};

use crate::app_rules::AppRule;
use crate::hotkeys::Hotkeys;
use crate::i18n::Language;
use crate::playlist::Playlist;
use crate::schedule::ScheduleRule;
use crate::tier::Tier;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    /// Upper frame rate for shader wallpapers; the tier budget may lower it further.
    pub fps_cap: u32,
    pub pause_on_fullscreen: bool,
    pub pause_on_maximized: bool,
    pub pause_on_battery: bool,
    /// Halve the frame rate on battery when not pausing.
    pub battery_saver: bool,
    pub mute: bool,
    pub volume: f32,
    pub autostart: bool,
    /// Let the governor lower fps / render scale when frames run late.
    pub auto_downgrade: bool,
    /// Skip warnings for this hardware and always apply.
    pub suppress_warnings: bool,
    pub tier_override: Option<Tier>,
    /// Interface language; `auto` follows Windows.
    pub language: Language,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            fps_cap: 60,
            pause_on_fullscreen: true,
            pause_on_maximized: false,
            pause_on_battery: false,
            battery_saver: true,
            mute: true,
            volume: 0.5,
            autostart: false,
            auto_downgrade: true,
            suppress_warnings: false,
            tier_override: None,
            language: Language::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", untagged)]
pub enum MonitorTarget {
    /// `"all"`
    All(AllMonitors),
    /// Monitor index as enumerated at startup (0 = first).
    Index(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AllMonitors {
    All,
}

impl MonitorTarget {
    pub const ALL: MonitorTarget = MonitorTarget::All(AllMonitors::All);

    pub fn matches(&self, index: usize) -> bool {
        match self {
            MonitorTarget::All(_) => true,
            MonitorTarget::Index(i) => *i == index,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub monitor: MonitorTarget,
    /// Library id (folder name). With a playlist: its first wallpaper, used when
    /// the playlist is gone.
    pub wallpaper: String,
    /// Playlist id to rotate through instead of showing one wallpaper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: GeneralSettings,
    #[serde(skip_serializing_if = "is_default")]
    pub hotkeys: Hotkeys,
    #[serde(rename = "assign")]
    pub assignments: Vec<Assignment>,
    #[serde(rename = "playlist", skip_serializing_if = "Vec::is_empty")]
    pub playlists: Vec<Playlist>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub schedule: Vec<ScheduleRule>,
    #[serde(rename = "app_rule", skip_serializing_if = "Vec::is_empty")]
    pub app_rules: Vec<AppRule>,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("config serializes")
    }

    /// Assignment for a monitor: a specific index wins over `"all"`.
    pub fn assignment_for(&self, index: usize) -> Option<&Assignment> {
        self.assignments
            .iter()
            .find(|a| a.monitor == MonitorTarget::Index(index))
            .or_else(|| self.assignments.iter().find(|a| a.monitor == MonitorTarget::ALL))
    }

    /// Wallpaper for a monitor: a specific index wins over `"all"`.
    pub fn wallpaper_for(&self, index: usize) -> Option<&str> {
        self.assignment_for(index).map(|a| a.wallpaper.as_str())
    }

    pub fn playlist(&self, id: &str) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    /// Rotate through a playlist on a monitor. False when it is unknown or empty.
    pub fn assign_playlist(&mut self, monitor: MonitorTarget, id: &str) -> bool {
        let Some(first) = self.playlist(id).and_then(|p| p.items.first().cloned()) else { return false };
        self.assign(monitor.clone(), first);
        if let Some(a) = self.assignments.iter_mut().find(|a| a.monitor == monitor) {
            a.playlist = Some(id.to_string());
        }
        true
    }

    /// Assign a wallpaper. Assigning to all monitors clears per-monitor entries.
    pub fn assign(&mut self, monitor: MonitorTarget, wallpaper: impl Into<String>) {
        if monitor == MonitorTarget::ALL {
            self.assignments.clear();
        } else {
            self.assignments.retain(|a| a.monitor != monitor);
        }
        self.assignments.push(Assignment { monitor, wallpaper: wallpaper.into(), playlist: None });
    }

    /// Drop every assignment that points at `wallpaper` (used when it is deleted).
    pub fn unassign_wallpaper(&mut self, wallpaper: &str) {
        for p in &mut self.playlists {
            p.items.retain(|i| i != wallpaper);
        }
        // A playlist assignment moves on to its next item instead of ending.
        for i in 0..self.assignments.len() {
            let a = &self.assignments[i];
            if a.wallpaper == wallpaper {
                if let Some(next) = a.playlist.as_deref().and_then(|p| self.playlist(p)).and_then(|p| p.items.first().cloned()) {
                    self.assignments[i].wallpaper = next;
                }
            }
        }
        self.assignments.retain(|a| a.wallpaper != wallpaper);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_when_empty() {
        let c = Config::parse("").unwrap();
        assert_eq!(c, Config::default());
        assert!(c.general.pause_on_fullscreen);
    }

    #[test]
    fn specific_monitor_overrides_all() {
        let mut c = Config::default();
        c.assign(MonitorTarget::ALL, "waves");
        c.assign(MonitorTarget::Index(1), "ocean");
        assert_eq!(c.wallpaper_for(0), Some("waves"));
        assert_eq!(c.wallpaper_for(1), Some("ocean"));
        c.assign(MonitorTarget::ALL, "aurora");
        assert_eq!(c.wallpaper_for(1), Some("aurora"));
    }

    #[test]
    fn toml_roundtrip_with_all_and_index() {
        let mut c = Config::default();
        c.general.tier_override = Some(Tier::Low);
        c.assign(MonitorTarget::ALL, "waves");
        c.assign(MonitorTarget::Index(2), "ocean");
        let text = c.to_toml();
        assert!(text.contains("monitor = \"all\""), "{text}");
        assert!(text.contains("monitor = 2"), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn partial_general_section_keeps_defaults() {
        let c = Config::parse("[general]\nfps_cap = 30\n").unwrap();
        assert_eq!(c.general.fps_cap, 30);
        assert!(c.general.mute);
    }

    #[test]
    fn a_config_from_0_1_0_loads_unchanged() {
        let text = r#"
[general]
fps_cap = 60
pause_on_fullscreen = true
pause_on_maximized = false
pause_on_battery = true
battery_saver = true
mute = true
volume = 0.5
autostart = false
auto_downgrade = true
suppress_warnings = false
tier_override = "mid"
language = "id"

[[assign]]
monitor = "all"
wallpaper = "aurora"

[[assign]]
monitor = 1
wallpaper = "jam-kaca"
"#;
        let c = Config::parse(text).unwrap();
        assert!(c.general.pause_on_battery);
        assert_eq!((c.general.tier_override, c.general.language), (Some(Tier::Mid), Language::Id));
        assert_eq!((c.wallpaper_for(0), c.wallpaper_for(1)), (Some("aurora"), Some("jam-kaca")));
        assert!(c.playlists.is_empty() && c.schedule.is_empty() && c.app_rules.is_empty() && !c.hotkeys.enabled);
        // Nothing about the new features is written until one is used.
        let out = c.to_toml();
        for key in ["playlist", "schedule", "app_rule", "hotkeys"] {
            assert!(!out.contains(key), "{key} in {out}");
        }
    }

    #[test]
    fn playlists_rules_and_hotkeys_roundtrip() {
        let mut c = Config::default();
        c.playlists.push(Playlist { id: "calm".into(), name: "Calm".into(), items: vec!["a".into(), "b".into()], ..Default::default() });
        assert!(c.assign_playlist(MonitorTarget::Index(0), "calm"));
        assert!(!c.assign_playlist(MonitorTarget::ALL, "missing"));
        c.schedule.push(ScheduleRule { from: Some("20:00".into()), theme: Some(crate::schedule::Theme::Dark), playlist: Some("calm".into()), ..Default::default() });
        c.app_rules.push(AppRule { program: "game.exe".into(), ..Default::default() });
        c.hotkeys.enabled = true;
        assert_eq!(Config::parse(&c.to_toml()).unwrap(), c);
        assert_eq!(c.wallpaper_for(0), Some("a"));
    }

    #[test]
    fn deleting_a_wallpaper_keeps_the_playlist_running() {
        let mut c = Config::default();
        c.playlists.push(Playlist { id: "p".into(), items: vec!["a".into(), "b".into()], ..Default::default() });
        c.assign_playlist(MonitorTarget::ALL, "p");
        c.unassign_wallpaper("a");
        assert_eq!((c.wallpaper_for(0), c.assignment_for(0).unwrap().playlist.as_deref()), (Some("b"), Some("p")));
        c.unassign_wallpaper("b");
        assert_eq!(c.wallpaper_for(0), None);
    }

    #[test]
    fn unassign_removes_entries() {
        let mut c = Config::default();
        c.assign(MonitorTarget::Index(0), "a");
        c.assign(MonitorTarget::Index(1), "b");
        c.unassign_wallpaper("a");
        assert_eq!(c.wallpaper_for(0), None);
        assert_eq!(c.wallpaper_for(1), Some("b"));
    }
}
