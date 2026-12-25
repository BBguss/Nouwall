//! `config.toml`: user settings and which wallpaper runs on which monitor.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::app_rules::{AppAction, AppRule};
use crate::director::Source;
use crate::fade;
use crate::hardware::MonitorInfo;
use crate::hotkeys::Hotkeys;
use crate::i18n::Language;
use crate::manifest::slugify;
use crate::playlist::Playlist;
use crate::schedule::{ScheduleRule, Theme};
use crate::tier::Tier;
use crate::tr;

/// Colours of the settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    Dark,
    Light,
    /// As Windows shows apps.
    Auto,
}

impl Appearance {
    pub fn is_light(self, windows: Option<Theme>) -> bool {
        match self {
            Appearance::Dark => false,
            Appearance::Light => true,
            Appearance::Auto => windows == Some(Theme::Light),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    /// Upper frame rate for shader wallpapers; the tier budget may lower it further.
    pub fps_cap: u32,
    pub pause_on_fullscreen: bool,
    /// A full-screen app pauses the wallpapers on the other monitors too.
    pub pause_others: bool,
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
    pub appearance: Appearance,
    /// Ask GitHub once a day whether there is a newer release.
    pub check_updates: bool,
    /// Save the frame on screen as the normal Windows wallpaper when nouwall is
    /// closed from the tray.
    pub still_on_quit: bool,
    /// Fade from one wallpaper to the next; never on battery or the low tier.
    pub crossfade: bool,
    /// Stretch the wallpaper of the primary monitor over all monitors.
    pub span: bool,
    /// Let shaders react to the sound the computer plays. Nothing is stored.
    pub sound_reaction: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            fps_cap: 60,
            pause_on_fullscreen: true,
            pause_others: false,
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
            appearance: Appearance::Dark,
            check_updates: false,
            still_on_quit: false,
            crossfade: true,
            span: false,
            sound_reaction: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", untagged)]
pub enum MonitorTarget {
    /// `"all"`
    All(AllMonitors),
    /// Monitor index (0 = primary) at the time of the assignment.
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
    /// `MonitorInfo::id` of that monitor, so the wallpaper stays with it when
    /// the order changes. Missing in files written by 0.1.0 or by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Library id (folder name). With a playlist: its first wallpaper, used when
    /// the playlist is gone.
    pub wallpaper: String,
    /// Playlist id to rotate through instead of showing one wallpaper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist: Option<String>,
}

/// The model part of a monitor id (`GSM5B09`); the rest names the connector.
fn model(id: &str) -> Option<&str> {
    id.split('#').nth(1).filter(|m| !m.is_empty())
}

/// Whether a rule for `target` (bound to the monitor id `device`, if any) is
/// meant for monitor `m`.
pub fn targets(target: &MonitorTarget, device: Option<&str>, m: &MonitorInfo, connected: &[MonitorInfo]) -> bool {
    match (target, device) {
        (MonitorTarget::All(_), _) => true,
        (MonitorTarget::Index(i), None) => *i == m.index,
        (MonitorTarget::Index(_), Some(d)) => {
            let gone = || !connected.iter().any(|c| c.id == d);
            d == m.id || (model(d).is_some() && model(d) == model(&m.id) && gone())
        }
    }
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
    /// Picture folders the user chose for slideshows, by library id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub slideshow_folders: BTreeMap<String, String>,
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

    /// The entry that applies to one of the `connected` monitors. In order:
    /// 1. the entry for exactly this monitor,
    /// 2. an entry for the same model that is not connected any more (the cable
    ///    went into another port, which changes the id),
    /// 3. an entry by index without a device (from 0.1.0 or written by hand),
    /// 4. `"all"`,
    /// 5. an entry for a disconnected monitor that had this index.
    pub fn assignment_for(&self, m: &MonitorInfo, connected: &[MonitorInfo]) -> Option<&Assignment> {
        let find = |f: &dyn Fn(&Assignment) -> bool| self.assignments.iter().find(|a| f(a));
        let by_index = MonitorTarget::Index(m.index);
        let gone = |a: &Assignment| a.device.as_ref().is_some_and(|d| !connected.iter().any(|c| c.id == *d));
        let same_model = |a: &Assignment| {
            let of = a.device.as_deref().and_then(model);
            of.is_some() && of == model(&m.id)
        };
        find(&|a| !m.id.is_empty() && a.device.as_deref() == Some(m.id.as_str()))
            .or_else(|| find(&|a| gone(a) && same_model(a)))
            .or_else(|| find(&|a| a.device.is_none() && a.monitor == by_index))
            .or_else(|| find(&|a| a.monitor == MonitorTarget::ALL))
            .or_else(|| find(&|a| gone(a) && a.monitor == by_index))
    }

    /// The wallpaper assigned to a monitor, see [`Self::assignment_for`]. What it
    /// shows right now can differ: that is up to the `Director`.
    pub fn wallpaper_for(&self, m: &MonitorInfo, connected: &[MonitorInfo]) -> Option<&str> {
        self.assignment_for(m, connected).map(|a| a.wallpaper.as_str())
    }

    pub fn playlist(&self, id: &str) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    /// Seconds the fade to a wallpaper chosen by `source` takes.
    pub fn fade_seconds(&self, source: &Source) -> f32 {
        let playlist = match source {
            Source::Playlist { id } => Some(id),
            Source::Schedule { playlist, .. } => playlist.as_ref(),
            Source::None | Source::Assigned | Source::App { .. } => None,
        };
        playlist.and_then(|id| self.playlist(id)).map_or(fade::SECONDS, |p| p.fade_seconds)
    }

    /// Add a playlist, or replace the one with the same id. An empty id becomes a
    /// free one made from the name. Returns the id.
    pub fn set_playlist(&mut self, mut p: Playlist) -> String {
        p.id = if p.id.is_empty() {
            let base = slugify(if p.name.trim().is_empty() { "playlist" } else { &p.name });
            let numbered = (2..).map(|n| format!("{base}-{n}"));
            std::iter::once(base.clone()).chain(numbered).find(|id| self.playlist(id).is_none()).unwrap_or(base)
        } else {
            slugify(&p.id)
        };
        let id = p.id.clone();
        match self.playlists.iter_mut().find(|old| old.id == id) {
            Some(old) => *old = p,
            None => self.playlists.push(p),
        }
        id
    }

    /// Delete a playlist. Monitors that used it keep one of its wallpapers.
    pub fn remove_playlist(&mut self, id: &str) -> bool {
        let before = self.playlists.len();
        self.playlists.retain(|p| p.id != id);
        for a in self.assignments.iter_mut().filter(|a| a.playlist.as_deref() == Some(id)) {
            a.playlist = None;
        }
        self.schedule.retain(|r| r.playlist.as_deref() != Some(id) || r.wallpaper.is_some());
        for r in self.schedule.iter_mut().filter(|r| r.playlist.as_deref() == Some(id)) {
            r.playlist = None;
        }
        self.playlists.len() < before
    }

    /// Rotate through a playlist on all monitors or one of the `connected` ones.
    /// False when it is unknown or empty.
    pub fn assign_playlist(&mut self, target: MonitorTarget, connected: &[MonitorInfo], id: &str) -> bool {
        let Some(first) = self.playlist(id).and_then(|p| p.items.first().cloned()) else { return false };
        match &target {
            MonitorTarget::Index(i) if *i < connected.len() => self.assign_to(&connected[*i], first),
            _ => self.assign(target, first),
        }
        if let Some(a) = self.assignments.last_mut() {
            a.playlist = Some(id.to_string());
        }
        true
    }

    /// Give entries that only have an index the id of the monitor that has this
    /// index now. Returns true when something changed.
    pub fn bind_monitors(&mut self, connected: &[MonitorInfo]) -> bool {
        let mut changed = false;
        for m in connected.iter().filter(|m| !m.id.is_empty()) {
            if self.assignments.iter().any(|a| a.device.as_deref() == Some(m.id.as_str())) {
                continue;
            }
            let entry = self.assignments.iter_mut().find(|a| a.device.is_none() && a.monitor == MonitorTarget::Index(m.index));
            if let Some(a) = entry {
                a.device = Some(m.id.clone());
                changed = true;
            }
        }
        // Rules for one monitor stay with it the same way.
        let targets = self.schedule.iter_mut().map(|r| (&r.monitor, &mut r.device));
        for (monitor, device) in targets.chain(self.app_rules.iter_mut().map(|r| (&r.monitor, &mut r.device))) {
            if let (MonitorTarget::Index(i), None) = (monitor, device.as_ref()) {
                if let Some(m) = connected.iter().find(|m| m.index == *i && !m.id.is_empty()) {
                    *device = Some(m.id.clone());
                    changed = true;
                }
            }
        }
        changed
    }

    /// Assign a wallpaper to one monitor.
    pub fn assign_to(&mut self, m: &MonitorInfo, wallpaper: impl Into<String>) {
        let device = (!m.id.is_empty()).then(|| m.id.clone());
        let monitor = MonitorTarget::Index(m.index);
        self.assignments.retain(|a| match &a.device {
            Some(d) => Some(d) != device.as_ref(),
            None => a.monitor != monitor,
        });
        self.assignments.push(Assignment { monitor, device, wallpaper: wallpaper.into(), playlist: None });
    }

    /// Assign a wallpaper. Assigning to all monitors clears per-monitor entries.
    pub fn assign(&mut self, monitor: MonitorTarget, wallpaper: impl Into<String>) {
        if monitor == MonitorTarget::ALL {
            self.assignments.clear();
        } else {
            self.assignments.retain(|a| a.monitor != monitor);
        }
        self.assignments.push(Assignment { monitor, device: None, wallpaper: wallpaper.into(), playlist: None });
    }

    /// The time slot before a removed one lasts until the next one starts.
    fn close_gaps(&mut self, wallpaper: &str) {
        let slot = |r: &ScheduleRule| r.days.is_empty() && r.theme.is_none() && r.playlist.is_none() && r.from.is_some() && r.to.is_some();
        while let Some(i) = self.schedule.iter().position(|r| slot(r) && r.wallpaper.as_deref() == Some(wallpaper)) {
            let gone = self.schedule.remove(i);
            let before = |r: &&mut ScheduleRule| slot(r) && r.to == gone.from && (&r.monitor, &r.device, r.enabled) == (&gone.monitor, &gone.device, gone.enabled);
            if let Some(r) = self.schedule.iter_mut().find(before) {
                r.to = gone.to;
            }
        }
    }

    /// Drop every assignment that points at `wallpaper` (used when it is deleted).
    pub fn unassign_wallpaper(&mut self, wallpaper: &str) {
        self.slideshow_folders.remove(wallpaper);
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
        self.close_gaps(wallpaper);
        // Rules that could only show this wallpaper have nothing left to do.
        self.schedule.retain(|r| r.playlist.is_some() || r.wallpaper.as_deref() != Some(wallpaper));
        self.app_rules.retain(|r| r.action != AppAction::Switch || r.wallpaper.as_deref() != Some(wallpaper));
    }

    /// Mistakes in hand-written rules, for the user.
    pub fn rule_problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (n, r) in (1..).zip(&self.schedule) {
            if let Some(p) = r.problem().filter(|_| r.enabled) {
                out.push(tr!("Schedule rule {n}: {p}", "Aturan jadwal {n}: {p}"));
            }
        }
        for (n, r) in (1..).zip(&self.app_rules) {
            if r.enabled && !r.is_complete() {
                out.push(tr!("App rule {n} names no program or no wallpaper", "Aturan aplikasi {n} belum menyebut program atau wallpaper"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: &str = r"\\?\DISPLAY#BOE0687#4&1a2b3c&0&UID8388688#{guid}";
    const DESK: &str = r"\\?\DISPLAY#GSM5B09#4&1a2b3c&0&UID4352#{guid}";
    const DESK_OTHER_PORT: &str = r"\\?\DISPLAY#GSM5B09#4&1a2b3c&0&UID4357#{guid}";
    const TV: &str = r"\\?\DISPLAY#SAM0F13#4&1a2b3c&0&UID4358#{guid}";

    /// Monitors in the order Windows reports them, first one primary.
    fn setup(ids: &[&str]) -> Vec<MonitorInfo> {
        let monitor = |(index, id): (usize, &&str)| MonitorInfo { index, id: id.to_string(), primary: index == 0, ..MonitorInfo::placeholder() };
        ids.iter().enumerate().map(monitor).collect()
    }

    fn shown(c: &Config, ids: &[&str]) -> Vec<Option<String>> {
        let all = setup(ids);
        all.iter().map(|m| c.wallpaper_for(m, &all).map(str::to_string)).collect()
    }

    fn some(ids: &[&str]) -> Vec<Option<String>> {
        ids.iter().map(|s| Some(s.to_string())).collect()
    }

    #[test]
    fn wallpapers_follow_their_monitor() {
        let mut c = Config::default();
        let all = setup(&[LAPTOP, DESK]);
        c.assign_to(&all[0], "waves");
        c.assign_to(&all[1], "ocean");
        assert_eq!(shown(&c, &[LAPTOP, DESK]), some(&["waves", "ocean"]));
        // The other monitor became the primary one.
        assert_eq!(shown(&c, &[DESK, LAPTOP]), some(&["ocean", "waves"]));
        // Lid closed: only the second monitor is left, now with index 0.
        assert_eq!(shown(&c, &[DESK]), some(&["ocean"]));
        assert_eq!(shown(&c, &[LAPTOP]), some(&["waves"]));
        assert_eq!(shown(&c, &[LAPTOP, DESK_OTHER_PORT]), some(&["waves", "ocean"]));
    }

    #[test]
    fn a_new_monitor_gets_the_wallpaper_for_all() {
        let mut c = Config::default();
        c.assign(MonitorTarget::ALL, "waves");
        c.assign_to(&setup(&[LAPTOP, DESK])[1], "ocean");
        assert_eq!(shown(&c, &[LAPTOP, TV]), some(&["waves", "waves"]));
        // Without "all" the disconnected monitor's wallpaper beats an empty screen.
        c.assignments.remove(0);
        assert_eq!(shown(&c, &[LAPTOP, TV]), [None, Some("ocean".into())]);
        assert_eq!(shown(&c, &[LAPTOP, DESK, TV]), [None, Some("ocean".into()), None]);
    }

    #[test]
    fn two_monitors_of_the_same_model_stay_apart() {
        let mut c = Config::default();
        let all = setup(&[DESK, DESK_OTHER_PORT]);
        c.assign_to(&all[0], "waves");
        assert_eq!(shown(&c, &[DESK, DESK_OTHER_PORT]), [Some("waves".into()), None]);
        c.assign_to(&all[1], "ocean");
        assert_eq!(shown(&c, &[DESK_OTHER_PORT, DESK]), some(&["ocean", "waves"]));
    }

    #[test]
    fn a_0_1_0_file_is_bound_to_the_connected_monitors() {
        let mut c = Config::parse("[[assign]]\nmonitor = \"all\"\nwallpaper = \"aurora\"\n[[assign]]\nmonitor = 1\nwallpaper = \"starfield\"\n").unwrap();
        assert_eq!(shown(&c, &[LAPTOP, DESK]), some(&["aurora", "starfield"]));
        assert!(!c.bind_monitors(&setup(&[LAPTOP])), "that monitor is not connected");
        assert!(c.bind_monitors(&setup(&[LAPTOP, DESK])));
        assert!(!c.bind_monitors(&setup(&[LAPTOP, DESK])));
        assert_eq!(shown(&c, &[DESK, LAPTOP]), some(&["starfield", "aurora"]));
        // 0.1.0 reads the new file: it ignores `device` and still finds the index.
        let text = c.to_toml();
        assert!(text.contains("monitor = 1"), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn assigning_replaces_only_this_monitor() {
        let mut c = Config::default();
        c.assign(MonitorTarget::Index(0), "by-hand");
        let all = setup(&[LAPTOP, DESK]);
        c.assign_to(&all[0], "waves");
        c.assign_to(&all[1], "ocean");
        c.assign_to(&all[1], "aurora");
        assert_eq!(c.assignments.len(), 2);
        assert_eq!(shown(&c, &[LAPTOP, DESK]), some(&["waves", "aurora"]));
        // Unknown ids fall back to the index.
        let unknown = setup(&["", ""]);
        c.assign_to(&unknown[1], "x");
        c.assign_to(&unknown[1], "y");
        assert_eq!(shown(&c, &["", ""]), some(&["waves", "y"]));
    }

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
        assert_eq!(shown(&c, &[LAPTOP, DESK]), some(&["waves", "ocean"]));
        c.assign(MonitorTarget::ALL, "aurora");
        assert_eq!(shown(&c, &[LAPTOP, DESK]), some(&["aurora", "aurora"]));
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
        assert_eq!(shown(&c, &[LAPTOP, DESK]), some(&["aurora", "jam-kaca"]));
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
        assert!(c.assign_playlist(MonitorTarget::Index(0), &setup(&[LAPTOP]), "calm"));
        assert!(!c.assign_playlist(MonitorTarget::ALL, &[], "missing"));
        c.schedule.push(ScheduleRule { from: Some("20:00".into()), theme: Some(crate::schedule::Theme::Dark), playlist: Some("calm".into()), ..Default::default() });
        c.app_rules.push(AppRule { program: "game.exe".into(), ..Default::default() });
        c.hotkeys.enabled = true;
        assert_eq!(Config::parse(&c.to_toml()).unwrap(), c);
        assert_eq!(shown(&c, &[LAPTOP, DESK]), [Some("a".into()), None]);
        assert_eq!(shown(&c, &[DESK, LAPTOP]), [None, Some("a".into())]);
    }

    #[test]
    fn rules_stay_with_their_monitor() {
        let mut c = Config::default();
        c.schedule.push(ScheduleRule { monitor: MonitorTarget::Index(1), ..Default::default() });
        c.app_rules.push(AppRule { monitor: MonitorTarget::Index(1), ..Default::default() });
        assert!(c.bind_monitors(&setup(&[LAPTOP, DESK])));
        assert_eq!((c.schedule[0].device.as_deref(), c.app_rules[0].device.as_deref()), (Some(DESK), Some(DESK)));
        let hit = |ids: &[&str]| {
            let all = setup(ids);
            all.iter().map(|m| targets(&c.schedule[0].monitor, c.schedule[0].device.as_deref(), m, &all)).collect::<Vec<_>>()
        };
        assert_eq!(hit(&[DESK, LAPTOP]), [true, false]);
        assert_eq!(hit(&[LAPTOP, DESK_OTHER_PORT]), [false, true]);
        assert_eq!(hit(&[LAPTOP, TV]), [false, false]);
    }

    #[test]
    fn deleting_a_wallpaper_keeps_the_playlist_running() {
        let mut c = Config::default();
        c.playlists.push(Playlist { id: "p".into(), items: vec!["a".into(), "b".into()], ..Default::default() });
        c.assign_playlist(MonitorTarget::ALL, &[], "p");
        c.unassign_wallpaper("a");
        assert_eq!((shown(&c, &[LAPTOP]), c.assignments[0].playlist.as_deref()), (some(&["b"]), Some("p")));
        c.unassign_wallpaper("b");
        assert!(c.assignments.is_empty());
    }

    #[test]
    fn the_window_stays_dark_until_the_user_changes_it() {
        let old = Config::parse("[general]\nlanguage = \"en\"\n").unwrap().general.appearance;
        assert_eq!(old, Appearance::Dark);
        assert!(!old.is_light(Some(Theme::Light)));
        let auto = Config::parse("[general]\nappearance = \"auto\"\n").unwrap().general.appearance;
        assert_eq!([Some(Theme::Light), Some(Theme::Dark), None].map(|w| auto.is_light(w)), [true, false, false]);
        assert!(Appearance::Light.is_light(None));
    }

    #[test]
    fn playlists_choose_their_own_fade() {
        let mut c = Config::parse("[[playlist]]\nid = \"slow\"\nfade_seconds = 4\n[[playlist]]\nid = \"old\"\n").unwrap();
        c.playlists.push(Playlist { id: "cut".into(), fade_seconds: 0.0, ..Default::default() });
        let list = |id: &str| Source::Playlist { id: id.into() };
        assert_eq!(["slow", "old", "cut", "gone"].map(|id| c.fade_seconds(&list(id))), [4.0, 1.0, 0.0, 1.0]);
        assert_eq!(c.fade_seconds(&Source::Schedule { rule: 0, playlist: Some("slow".into()) }), 4.0);
        assert_eq!(c.fade_seconds(&Source::Assigned), 1.0);
    }

    #[test]
    fn playlists_get_free_ids_and_leave_cleanly() {
        let mut c = Config::default();
        let list = |id: &str, name: &str, item: &str| Playlist { id: id.into(), name: name.into(), items: vec![item.into()], ..Default::default() };
        assert_eq!(c.set_playlist(list("", "Calm nights", "a")), "calm-nights");
        assert_eq!(c.set_playlist(list("", "Calm Nights", "b")), "calm-nights-2");
        assert_eq!(c.set_playlist(list("", " ", "b")), "playlist");
        assert_eq!(c.set_playlist(list("calm-nights", "Calm", "c")), "calm-nights");
        assert_eq!((c.playlists.len(), c.playlists[0].items[0].as_str()), (3, "c"));

        c.assign_playlist(MonitorTarget::ALL, &[], "calm-nights");
        let rule = ScheduleRule { playlist: Some("calm-nights".into()), ..Default::default() };
        c.schedule = vec![rule.clone(), ScheduleRule { wallpaper: Some("a".into()), ..rule }];
        assert!(c.remove_playlist("calm-nights"));
        assert!(!c.remove_playlist("calm-nights"));
        assert_eq!((shown(&c, &[LAPTOP]), &c.assignments[0].playlist), (some(&["c"]), &None));
        assert_eq!((c.schedule.len(), &c.schedule[0].playlist), (1, &None));
    }

    #[test]
    fn mistakes_in_rules_are_named() {
        let mut c = Config::default();
        c.schedule.push(ScheduleRule { from: Some("8:00".into()), wallpaper: Some("a".into()), ..Default::default() });
        c.schedule.push(ScheduleRule { from: Some("8".into()), wallpaper: Some("a".into()), ..Default::default() });
        c.app_rules.push(AppRule { program: "game".into(), wallpaper: Some("a".into()), ..Default::default() });
        c.app_rules.push(AppRule { action: AppAction::Switch, ..c.app_rules[0].clone() });
        c.app_rules.push(AppRule::default());
        assert_eq!(c.rule_problems(), ["Schedule rule 2: write times as HH:MM", "App rule 3 names no program or no wallpaper"]);
        c.unassign_wallpaper("a");
        assert_eq!((c.schedule.len(), c.app_rules.len()), (0, 2));
    }

    #[test]
    fn unassign_removes_entries() {
        let mut c = Config::default();
        c.assign(MonitorTarget::Index(0), "a");
        c.assign(MonitorTarget::Index(1), "b");
        c.unassign_wallpaper("a");
        assert_eq!(shown(&c, &[LAPTOP, DESK]), [None, Some("b".into())]);
    }
}
