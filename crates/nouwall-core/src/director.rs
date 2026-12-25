//! Decides what each monitor shows right now: the assigned wallpaper or
//! playlist, unless a schedule rule or a per-app rule asks for something else.
//!
//! Order of precedence: app rule > schedule rule > assignment. Picking a
//! wallpaper by hand while a schedule rule is active wins until that rule ends.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::app_rules::{self, Programs};
use crate::config::{Config, MonitorTarget};
use crate::hardware::MonitorInfo;
use crate::playlist::{Playlist, Rotation, Step};
use crate::schedule::{active_rule, LocalTime, ScheduleRule, Theme};

/// Everything outside the config that a decision depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    pub time: LocalTime,
    /// Unix seconds.
    pub unix: u64,
    pub theme: Option<Theme>,
    pub programs: Programs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind")]
pub enum Source {
    /// Nothing is configured for this monitor.
    None,
    Assigned,
    Playlist { id: String },
    Schedule { rule: usize, playlist: Option<String> },
    App { program: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Showing {
    /// Library id. May name a wallpaper that no longer exists.
    pub wallpaper: Option<String>,
    pub source: Source,
    /// An app rule mutes this monitor.
    pub muted: bool,
    /// Program whose rule pauses this monitor.
    pub paused_by: Option<String>,
}

/// Name for a monitor that survives a new order; its position when it has no id.
fn name(m: &MonitorInfo) -> String {
    if m.id.is_empty() {
        m.index.to_string()
    } else {
        m.id.clone()
    }
}

/// Where a rotation belongs to: monitors that share an `all` assignment share
/// one position, monitors with their own assignment have their own.
fn key(target: &MonitorTarget, m: &MonitorInfo, playlist: &str) -> String {
    match target {
        MonitorTarget::Index(_) => format!("{playlist}@{}", name(m)),
        MonitorTarget::All(_) => format!("{playlist}@all"),
    }
}

/// A different start for every rotation, so two shuffled monitors differ.
fn seed(key: &str, unix: u64) -> u64 {
    key.bytes().fold(unix ^ 0xCBF2_9CE4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3))
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Director {
    rotations: BTreeMap<String, Rotation>,
    /// Monitors where the user overruled a schedule rule, with that rule.
    #[serde(skip)]
    held: BTreeMap<String, ScheduleRule>,
}

/// What rotates on a monitor: the playlist and the target its position is kept for.
struct Rotating<'a> {
    playlist: &'a Playlist,
    key: String,
}

impl Director {
    pub fn parse(text: &str) -> Self {
        toml::from_str(text).unwrap_or_default()
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    /// The schedule rule in effect, taking a manual choice into account.
    fn rule<'a>(&mut self, cfg: &'a Config, m: &MonitorInfo, connected: &[MonitorInfo], at: &Moment) -> Option<(usize, &'a ScheduleRule)> {
        let found = active_rule(&cfg.schedule, m, connected, at.time, at.theme).map(|i| (i, &cfg.schedule[i]));
        let monitor = name(m);
        if let Some(held) = self.held.get(&monitor) {
            if found.is_some_and(|(_, r)| r == held) {
                return None;
            }
            self.held.remove(&monitor);
        }
        found
    }

    fn rotating<'a>(cfg: &'a Config, rule: Option<(usize, &'a ScheduleRule)>, m: &MonitorInfo, connected: &[MonitorInfo]) -> Option<Rotating<'a>> {
        let (target, playlist) = match rule {
            Some((_, r)) => (&r.monitor, r.playlist.as_deref()?),
            None => {
                let a = cfg.assignment_for(m, connected)?;
                (&a.monitor, a.playlist.as_deref()?)
            }
        };
        let playlist = cfg.playlist(playlist)?;
        Some(Rotating { playlist, key: key(target, m, &playlist.id) })
    }

    /// What monitor `m` should show. `advance` is false while the monitor is
    /// paused or covered: then a playlist keeps its place instead of loading a
    /// wallpaper nobody sees.
    pub fn decide(
        &mut self,
        cfg: &Config,
        m: &MonitorInfo,
        connected: &[MonitorInfo],
        at: &Moment,
        advance: bool,
        exists: &dyn Fn(&str) -> bool,
    ) -> Showing {
        let effect = app_rules::effect(&cfg.app_rules, m, connected, &at.programs);
        let muted = effect.mute;
        let paused_by = effect.pause;
        if let Some((wallpaper, program)) = effect.switch.filter(|(w, _)| exists(w)) {
            return Showing { wallpaper: Some(wallpaper), source: Source::App { program }, muted, paused_by };
        }
        let rule = self.rule(cfg, m, connected, at);
        if let Some(r) = Self::rotating(cfg, rule, m, connected) {
            let items = r.playlist.playable(exists);
            if !items.is_empty() {
                let new = Rotation::new(seed(&r.key, at.unix));
                let rot = self.rotations.entry(r.key).or_insert(new);
                let interval = if advance { r.playlist.interval_secs() } else { 0 };
                let wallpaper = rot.tick(&items, r.playlist.order, interval, at.unix).map(str::to_string);
                let id = r.playlist.id.clone();
                let source = match rule {
                    Some((i, _)) => Source::Schedule { rule: i, playlist: Some(id) },
                    None => Source::Playlist { id },
                };
                return Showing { wallpaper, source, muted, paused_by };
            }
        }
        if let Some((i, r)) = rule {
            if let Some(w) = r.wallpaper.as_deref().filter(|w| exists(w)) {
                return Showing { wallpaper: Some(w.into()), source: Source::Schedule { rule: i, playlist: None }, muted, paused_by };
            }
        }
        match cfg.wallpaper_for(m, connected) {
            Some(w) => Showing { wallpaper: Some(w.into()), source: Source::Assigned, muted, paused_by },
            None => Showing { wallpaper: None, source: Source::None, muted, paused_by },
        }
    }

    /// Next / previous by hand. Returns false when no playlist runs on any of
    /// the target monitors.
    pub fn step(
        &mut self,
        cfg: &Config,
        target: &MonitorTarget,
        connected: &[MonitorInfo],
        step: Step,
        at: &Moment,
        exists: &dyn Fn(&str) -> bool,
    ) -> bool {
        let mut done: Vec<String> = Vec::new();
        for m in connected.iter().filter(|m| target.matches(m.index)) {
            let rule = self.rule(cfg, m, connected, at);
            let Some(r) = Self::rotating(cfg, rule, m, connected) else { continue };
            // Monitors that share a rotation move together, but only one step.
            if done.contains(&r.key) {
                continue;
            }
            let items = r.playlist.playable(exists);
            if items.is_empty() {
                continue;
            }
            let new = Rotation::new(seed(&r.key, at.unix));
            let rot = self.rotations.entry(r.key.clone()).or_insert(new);
            rot.step(&items, r.playlist.order, step, at.unix);
            done.push(r.key);
        }
        !done.is_empty()
    }

    /// The user picked something for `target`: overrule the schedule rule that is
    /// active there now, until it ends.
    pub fn picked(&mut self, cfg: &Config, target: &MonitorTarget, connected: &[MonitorInfo], at: &Moment) {
        for m in connected.iter().filter(|m| target.matches(m.index)) {
            match active_rule(&cfg.schedule, m, connected, at.time, at.theme) {
                Some(r) => self.held.insert(name(m), cfg.schedule[r].clone()),
                None => self.held.remove(&name(m)),
            };
        }
    }

    /// The schedule of monitor `m` was changed by hand: it counts from now on.
    pub fn release(&mut self, m: &MonitorInfo) {
        self.held.remove(&name(m));
    }

    /// Drop saved positions of playlists that no longer exist.
    pub fn prune(&mut self, cfg: &Config) {
        self.rotations.retain(|k, _| k.split_once('@').is_some_and(|(id, _)| cfg.playlist(id).is_some()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_rules::{AppAction, AppRule};
    use crate::playlist::Order;
    use crate::schedule::Day;
    use crate::testing::monitor;

    fn screens(n: usize) -> Vec<MonitorInfo> {
        (0..n).map(monitor).collect()
    }

    fn decide(d: &mut Director, cfg: &Config, i: usize, m: &Moment, advance: bool, exists: &dyn Fn(&str) -> bool) -> Showing {
        d.decide(cfg, &monitor(i), &screens(3), m, advance, exists)
    }

    fn at(minute: u16, unix: u64) -> Moment {
        Moment { time: LocalTime { day: Day::Mon, minute }, unix, theme: None, programs: Programs::default() }
    }

    fn all(_: &str) -> bool {
        true
    }

    fn playlist(id: &str, items: &[&str], minutes: u32) -> Playlist {
        Playlist { id: id.into(), name: id.into(), items: items.iter().map(|s| s.to_string()).collect(), order: Order::Sequence, interval_minutes: minutes }
    }

    fn shown(d: &mut Director, cfg: &Config, i: usize, m: &Moment) -> String {
        decide(d, cfg, i, m, true, &all).wallpaper.unwrap()
    }

    #[test]
    fn plain_assignment_is_unchanged() {
        let mut cfg = Config::default();
        let mut d = Director::default();
        assert_eq!(decide(&mut d, &cfg, 0, &at(0, 0), true, &all).source, Source::None);
        cfg.assign(MonitorTarget::ALL, "a");
        let s = decide(&mut d, &cfg, 0, &at(0, 0), true, &all);
        assert_eq!((s.wallpaper.as_deref(), s.source), (Some("a"), Source::Assigned));
    }

    #[test]
    fn playlists_rotate_per_monitor() {
        let mut cfg = Config { playlists: vec![playlist("p", &["a", "b", "c"], 1)], ..Default::default() };
        cfg.assign_playlist(MonitorTarget::ALL, &screens(3), "p");
        cfg.assign_playlist(MonitorTarget::Index(1), &screens(3), "p");
        let mut d = Director::default();
        assert_eq!((shown(&mut d, &cfg, 0, &at(0, 0)), shown(&mut d, &cfg, 1, &at(0, 0))), ("a".into(), "a".into()));
        assert!(d.step(&cfg, &MonitorTarget::Index(1), &screens(2), Step::Next, &at(0, 30), &all));
        assert_eq!((shown(&mut d, &cfg, 0, &at(0, 30)), shown(&mut d, &cfg, 1, &at(0, 30))), ("a".into(), "b".into()));
        assert_eq!((shown(&mut d, &cfg, 0, &at(1, 60)), shown(&mut d, &cfg, 1, &at(1, 60))), ("b".into(), "b".into()));
    }

    #[test]
    fn monitors_sharing_an_assignment_step_once() {
        let mut cfg = Config { playlists: vec![playlist("p", &["a", "b", "c"], 0)], ..Default::default() };
        cfg.assign_playlist(MonitorTarget::ALL, &screens(3), "p");
        let mut d = Director::default();
        assert_eq!(shown(&mut d, &cfg, 0, &at(0, 0)), "a");
        assert!(d.step(&cfg, &MonitorTarget::ALL, &screens(3), Step::Next, &at(0, 1), &all));
        for i in 0..3 {
            assert_eq!(shown(&mut d, &cfg, i, &at(0, 1)), "b");
        }
        assert!(!d.step(&Config::default(), &MonitorTarget::ALL, &screens(3), Step::Next, &at(0, 1), &all));
    }

    #[test]
    fn hidden_monitors_do_not_rotate() {
        let mut cfg = Config { playlists: vec![playlist("p", &["a", "b"], 1)], ..Default::default() };
        cfg.assign_playlist(MonitorTarget::ALL, &screens(3), "p");
        let mut d = Director::default();
        shown(&mut d, &cfg, 0, &at(0, 0));
        assert_eq!(decide(&mut d, &cfg, 0, &at(9, 600), false, &all).wallpaper.as_deref(), Some("a"));
        assert_eq!(shown(&mut d, &cfg, 0, &at(9, 601)), "b");
    }

    #[test]
    fn deleted_wallpapers_and_playlists_fall_back() {
        let mut cfg = Config { playlists: vec![playlist("p", &["gone", "b"], 1)], ..Default::default() };
        cfg.assign_playlist(MonitorTarget::ALL, &screens(3), "p");
        let mut d = Director::default();
        assert_eq!(decide(&mut d, &cfg, 0, &at(0, 0), true, &|w| w != "gone").wallpaper.as_deref(), Some("b"));
        // Playlist deleted: its first wallpaper, kept in the assignment, stays.
        cfg.playlists.clear();
        let s = decide(&mut d, &cfg, 0, &at(0, 0), true, &all);
        assert_eq!((s.wallpaper.as_deref(), s.source), (Some("gone"), Source::Assigned));
        d.prune(&cfg);
        assert_eq!(d, Director::default());
    }

    #[test]
    fn schedule_overrides_until_it_ends() {
        let mut cfg = Config::default();
        cfg.assign(MonitorTarget::ALL, "day");
        cfg.schedule = vec![ScheduleRule { from: Some("20:00".into()), to: Some("06:00".into()), wallpaper: Some("night".into()), ..Default::default() }];
        let mut d = Director::default();
        assert_eq!(shown(&mut d, &cfg, 0, &at(19 * 60, 0)), "day");
        assert_eq!(shown(&mut d, &cfg, 0, &at(20 * 60, 0)), "night");
        assert_eq!(shown(&mut d, &cfg, 0, &at(6 * 60, 0)), "day");
        // A rule whose wallpaper was deleted is skipped.
        assert_eq!(decide(&mut d, &cfg, 0, &at(21 * 60, 0), true, &|w| w != "night").wallpaper.as_deref(), Some("day"));
    }

    #[test]
    fn a_manual_choice_beats_the_active_rule_until_it_ends() {
        let schedule = vec![
            ScheduleRule { from: Some("20:00".into()), to: Some("23:00".into()), wallpaper: Some("night".into()), ..Default::default() },
            ScheduleRule { from: Some("23:00".into()), to: Some("06:00".into()), wallpaper: Some("late".into()), ..Default::default() },
        ];
        let mut cfg = Config { schedule, ..Default::default() };
        let mut d = Director::default();
        cfg.assign(MonitorTarget::Index(0), "mine");
        cfg.assign(MonitorTarget::Index(1), "other");
        d.picked(&cfg, &MonitorTarget::Index(0), &screens(2), &at(21 * 60, 0));
        assert_eq!(shown(&mut d, &cfg, 0, &at(21 * 60, 0)), "mine");
        assert_eq!(shown(&mut d, &cfg, 1, &at(21 * 60, 0)), "night");
        assert_eq!(shown(&mut d, &cfg, 0, &at(23 * 60, 0)), "late");
        assert_eq!(shown(&mut d, &cfg, 0, &at(21 * 60, 0)), "night");
    }

    #[test]
    fn scheduled_playlists_rotate_and_step() {
        let mut cfg = Config { playlists: vec![playlist("night", &["x", "y"], 10)], ..Default::default() };
        cfg.assign(MonitorTarget::ALL, "day");
        cfg.schedule = vec![ScheduleRule { theme: Some(Theme::Dark), playlist: Some("night".into()), ..Default::default() }];
        let dark = |unix| Moment { theme: Some(Theme::Dark), ..at(0, unix) };
        let mut d = Director::default();
        assert_eq!(shown(&mut d, &cfg, 0, &dark(0)), "x");
        assert_eq!(shown(&mut d, &cfg, 0, &dark(600)), "y");
        assert!(d.step(&cfg, &MonitorTarget::ALL, &screens(1), Step::Previous, &dark(601), &all));
        let s = decide(&mut d, &cfg, 0, &dark(601), true, &all);
        assert_eq!((s.wallpaper.as_deref(), s.source), (Some("x"), Source::Schedule { rule: 0, playlist: Some("night".into()) }));
        assert_eq!(shown(&mut d, &cfg, 0, &at(0, 601)), "day");
    }

    #[test]
    fn app_rules_come_first() {
        let mut cfg = Config::default();
        cfg.assign(MonitorTarget::ALL, "a");
        cfg.app_rules = vec![
            AppRule { program: "obs".into(), action: AppAction::Switch, wallpaper: Some("plain".into()), ..Default::default() },
            AppRule { program: "obs".into(), action: AppAction::Mute, ..Default::default() },
            AppRule { program: "game".into(), ..Default::default() },
        ];
        let mut d = Director::default();
        let m = Moment { programs: Programs::new(["obs.exe", "game.exe"], None), ..at(0, 0) };
        let s = decide(&mut d, &cfg, 0, &m, true, &all);
        assert_eq!(s, Showing { wallpaper: Some("plain".into()), source: Source::App { program: "obs.exe".into() }, muted: true, paused_by: Some("game.exe".into()) });
        assert_eq!(decide(&mut d, &cfg, 0, &m, true, &|w| w != "plain").wallpaper.as_deref(), Some("a"));
    }

    #[test]
    fn a_position_follows_its_monitor() {
        let named = |index: usize, id: &str| MonitorInfo { id: id.into(), ..monitor(index) };
        let (one, two) = ([named(0, "a#A#1"), named(1, "b#B#1")], [named(0, "b#B#1"), named(1, "a#A#1")]);
        let mut cfg = Config { playlists: vec![playlist("p", &["x", "y", "z"], 0)], ..Default::default() };
        cfg.assign_playlist(MonitorTarget::Index(0), &one, "p");
        cfg.assign_playlist(MonitorTarget::Index(1), &one, "p");
        let mut d = Director::default();
        assert!(d.step(&cfg, &MonitorTarget::Index(1), &one, Step::Next, &at(0, 0), &all));
        let show = |d: &mut Director, s: &[MonitorInfo], i: usize| d.decide(&cfg, &s[i], s, &at(0, 1), true, &all).wallpaper.unwrap();
        assert_eq!((show(&mut d, &one, 0), show(&mut d, &one, 1)), ("x".into(), "y".into()));
        assert_eq!((show(&mut d, &two, 0), show(&mut d, &two, 1)), ("y".into(), "x".into()));
    }

    #[test]
    fn positions_survive_a_restart() {
        let mut cfg = Config { playlists: vec![playlist("p", &["a", "b", "c"], 0)], ..Default::default() };
        cfg.assign_playlist(MonitorTarget::ALL, &screens(3), "p");
        let mut d = Director::default();
        shown(&mut d, &cfg, 0, &at(0, 0));
        d.step(&cfg, &MonitorTarget::ALL, &screens(1), Step::Next, &at(0, 5), &all);
        let mut back = Director::parse(&d.to_toml());
        assert_eq!(shown(&mut back, &cfg, 0, &at(0, 9)), "b");
        assert_eq!(Director::parse("garbage = ["), Director::default());
    }
}
