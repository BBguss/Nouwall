//! What one monitor shows over time, as the Playlists screen edits it. A plan is
//! only a view of the config: a playlist with its assignment, or schedule rules
//! for that monitor. Rules a plan cannot express are left as they are.

use serde::{Deserialize, Serialize};

use crate::config::{targets, Config, MonitorTarget};
use crate::hardware::MonitorInfo;
use crate::playlist::{Order, Playlist};
use crate::schedule::{parse_time, ScheduleRule, Theme};
use crate::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanMode {
    /// One wallpaper all the time.
    #[default]
    Off,
    Interval,
    /// Wallpapers that start at a time of day.
    Time,
    /// One for the light and one for the dark theme of Windows.
    Theme,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    /// `"HH:MM"`; it lasts until the next slot starts.
    pub from: String,
    pub wallpaper: String,
}

/// The parts that do not belong to the mode in use are kept for later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    pub mode: PlanMode,
    pub items: Vec<String>,
    pub order: Order,
    pub interval_minutes: u32,
    /// Seconds one wallpaper takes to turn into the next one of `items`.
    pub fade_seconds: f32,
    pub slots: Vec<Slot>,
    pub light: Option<String>,
    pub dark: Option<String>,
}

impl Default for Plan {
    fn default() -> Self {
        let Playlist { items, order, interval_minutes, fade_seconds, .. } = Playlist::default();
        Self { mode: PlanMode::Off, items, order, interval_minutes, fade_seconds, slots: Vec::new(), light: None, dark: None }
    }
}

impl Plan {
    /// Slots by time. An error when a time is wrong or used twice.
    fn sorted_slots(&self) -> Result<Vec<(u16, &str)>, String> {
        let mut out = Vec::with_capacity(self.slots.len());
        for s in &self.slots {
            let from = parse_time(&s.from).ok_or_else(|| tr!("Write times as HH:MM", "Tulis jam sebagai HH:MM"))?;
            out.push((from, s.wallpaper.as_str()));
        }
        out.sort_by_key(|s| s.0);
        if out.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(tr!("Two wallpapers start at the same time", "Dua wallpaper mulai pada jam yang sama"));
        }
        Ok(out)
    }

    fn check(&self) -> Result<(), String> {
        let empty = match self.mode {
            PlanMode::Off => false,
            PlanMode::Interval => self.items.is_empty(),
            PlanMode::Time => self.sorted_slots()?.is_empty(),
            PlanMode::Theme => self.light.is_none() && self.dark.is_none(),
        };
        if empty {
            return Err(tr!("Add at least one wallpaper first", "Tambahkan minimal satu wallpaper dulu"));
        }
        Ok(())
    }
}

/// The schedule rules that make up the plan of a monitor, by position.
#[derive(Default)]
struct Own {
    /// By start time; together they cover the whole day.
    slots: Vec<usize>,
    light: Option<usize>,
    dark: Option<usize>,
}

impl Own {
    fn find(rules: &[ScheduleRule], m: &MonitorInfo, connected: &[MonitorInfo]) -> Self {
        let simple = |r: &ScheduleRule| {
            r.monitor != MonitorTarget::ALL
                && targets(&r.monitor, r.device.as_deref(), m, connected)
                && r.days.is_empty()
                && r.playlist.is_none()
                && r.wallpaper.is_some()
        };
        let mine = || rules.iter().enumerate().filter(|(_, r)| simple(r));
        let themed = |t| mine().find(|(_, r)| r.theme == Some(t) && r.from.is_none() && r.to.is_none()).map(|(i, _)| i);

        let time = |t: &Option<String>| t.as_deref().and_then(parse_time);
        let mut slots: Vec<(u16, u16, usize)> =
            mine().filter(|(_, r)| r.theme.is_none()).filter_map(|(i, r)| Some((time(&r.from)?, time(&r.to)?, i))).collect();
        slots.sort_unstable();
        let next = |k: usize| slots[(k + 1) % slots.len()];
        let whole_day = slots.windows(2).all(|w| w[0].0 < w[1].0)
            && (0..slots.len()).all(|k| slots[k].1 == next(k).0 && rules[slots[k].2].enabled == rules[next(k).2].enabled);
        let slots = if whole_day { slots.into_iter().map(|s| s.2).collect() } else { Vec::new() };
        Self { slots, light: themed(Theme::Light), dark: themed(Theme::Dark) }
    }

    fn all(&self) -> impl Iterator<Item = usize> + '_ {
        self.slots.iter().copied().chain(self.light).chain(self.dark)
    }

    fn has(&self, rule: usize) -> bool {
        self.all().any(|i| i == rule)
    }
}

/// Playlist id for the plan of a monitor; the same every time.
fn plan_id(m: &MonitorInfo) -> String {
    let name = if m.id.is_empty() { m.index.to_string() } else { m.id.clone() };
    let hash = name.bytes().fold(0x811C_9DC5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    format!("screen-{hash:08x}")
}

fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

impl Config {
    pub fn plan(&self, m: &MonitorInfo, connected: &[MonitorInfo]) -> Plan {
        let own = Own::find(&self.schedule, m, connected);
        let assigned = self.assignment_for(m, connected).and_then(|a| a.playlist.as_deref()).and_then(|p| self.playlist(p));
        let list = assigned.or_else(|| self.playlist(&plan_id(m))).cloned().unwrap_or_default();
        let wallpaper = |i: usize| self.schedule[i].wallpaper.clone().unwrap_or_default();
        let slot = |&i: &usize| Slot { from: self.schedule[i].from.clone().unwrap_or_default(), wallpaper: wallpaper(i) };
        // The first rule that is on decides.
        let mode = match own.all().filter(|&i| self.schedule[i].enabled).min() {
            Some(i) if own.slots.contains(&i) => PlanMode::Time,
            Some(_) => PlanMode::Theme,
            None if assigned.is_some() => PlanMode::Interval,
            None => PlanMode::Off,
        };
        Plan {
            mode,
            items: list.items,
            order: list.order,
            interval_minutes: list.interval_minutes,
            fade_seconds: list.fade_seconds,
            slots: own.slots.iter().map(slot).collect(),
            light: own.light.map(wallpaper),
            dark: own.dark.map(wallpaper),
        }
    }

    /// Schedule rules for this monitor that its plan does not show.
    pub fn rules_beside_plan(&self, m: &MonitorInfo, connected: &[MonitorInfo]) -> usize {
        let own = Own::find(&self.schedule, m, connected);
        let applies = |r: &ScheduleRule| r.enabled && r.problem().is_none() && targets(&r.monitor, r.device.as_deref(), m, connected);
        self.schedule.iter().enumerate().filter(|(i, r)| !own.has(*i) && applies(r)).count()
    }

    /// Replace the plan of a monitor. `now` is the wallpaper to stay with when it
    /// does not rotate any more.
    pub fn set_plan(&mut self, m: &MonitorInfo, connected: &[MonitorInfo], plan: &Plan, now: Option<&str>) -> Result<(), String> {
        plan.check()?;
        self.set_plan_rules(m, connected, plan);
        let id = self.set_plan_playlist(m, connected, plan);
        if plan.mode == PlanMode::Interval {
            self.assign_to(m, plan.items[0].clone());
            if let Some(a) = self.assignments.last_mut() {
                a.playlist = Some(id);
            }
            return Ok(());
        }
        let keep = match self.assignment_for(m, connected) {
            Some(a) if a.playlist.is_some() => Some(now.unwrap_or(&a.wallpaper).to_string()),
            None if plan.mode == PlanMode::Off => now.map(str::to_string),
            _ => None,
        };
        if let Some(wallpaper) = keep {
            self.assign_to(m, wallpaper);
        }
        Ok(())
    }

    fn set_plan_rules(&mut self, m: &MonitorInfo, connected: &[MonitorInfo], plan: &Plan) {
        let own = Own::find(&self.schedule, m, connected);
        let rule = |on: PlanMode, wallpaper: &str| ScheduleRule {
            enabled: plan.mode == on,
            monitor: MonitorTarget::Index(m.index),
            device: (!m.id.is_empty()).then(|| m.id.clone()),
            wallpaper: Some(wallpaper.to_string()),
            ..Default::default()
        };
        let slots = plan.sorted_slots().unwrap_or_default();
        let mut rules: Vec<ScheduleRule> = Vec::new();
        for (k, (from, wallpaper)) in slots.iter().enumerate() {
            let to = slots[(k + 1) % slots.len()].0;
            rules.push(ScheduleRule { from: Some(clock(*from)), to: Some(clock(to)), ..rule(PlanMode::Time, wallpaper) });
        }
        for (theme, wallpaper) in [(Theme::Light, &plan.light), (Theme::Dark, &plan.dark)] {
            if let Some(w) = wallpaper {
                rules.push(ScheduleRule { theme: Some(theme), ..rule(PlanMode::Theme, w) });
            }
        }
        // They stay where they were: the order against other rules matters.
        let at = own.all().min().unwrap_or(self.schedule.len());
        let mut i = 0;
        self.schedule.retain(|_| {
            i += 1;
            !own.has(i - 1)
        });
        self.schedule.splice(at..at, rules);
    }

    /// Returns the id of the playlist, which is gone when the plan has no items.
    fn set_plan_playlist(&mut self, m: &MonitorInfo, connected: &[MonitorInfo], plan: &Plan) -> String {
        let own = self.assignment_for(m, connected).filter(|a| a.monitor != MonitorTarget::ALL).and_then(|a| a.playlist.clone());
        // A playlist that something else uses too is copied, not changed.
        let users = |id: &str| {
            let rules = self.schedule.iter().filter(|r| r.playlist.as_deref() == Some(id)).count();
            rules + self.assignments.iter().filter(|a| a.playlist.as_deref() == Some(id)).count()
        };
        let id = own.filter(|id| users(id) == 1 && self.playlist(id).is_some()).unwrap_or_else(|| plan_id(m));
        if plan.items.is_empty() {
            self.playlists.retain(|p| p.id != id);
            return id;
        }
        let name = self.playlist(&id).map_or_else(|| format!("Monitor {}", m.index + 1), |p| p.name.clone());
        let items = plan.items.clone();
        self.set_playlist(Playlist { id, name, items, order: plan.order, interval_minutes: plan.interval_minutes, fade_seconds: plan.fade_seconds })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(index: usize) -> MonitorInfo {
        MonitorInfo {
            index,
            device: format!(r"\\.\DISPLAY{index}"),
            id: format!(r"\\?\DISPLAY#ABC000{index}#5&1&0&UID{index}#{{e6}}"),
            x: 1920 * index as i32,
            y: 0,
            width: 1920,
            height: 1080,
            refresh_hz: 60,
            primary: index == 0,
        }
    }

    fn slot(from: &str, wallpaper: &str) -> Slot {
        Slot { from: from.into(), wallpaper: wallpaper.into() }
    }

    /// Save, write the file, read it again.
    fn saved(c: &mut Config, m: usize, plan: &Plan, now: Option<&str>) -> Plan {
        let all = [monitor(0), monitor(1)];
        c.set_plan(&all[m], &all, plan, now).unwrap();
        *c = Config::parse(&c.to_toml()).unwrap();
        c.plan(&all[m], &all)
    }

    #[test]
    fn every_mode_survives_and_keeps_the_others() {
        let mut c = Config::default();
        let mut plan = Plan {
            mode: PlanMode::Interval,
            items: vec!["a".into(), "b".into()],
            order: Order::Shuffle,
            interval_minutes: 5,
            fade_seconds: 2.5,
            slots: vec![slot("07:00", "a"), slot("19:30", "b")],
            light: Some("a".into()),
            dark: Some("b".into()),
        };
        for mode in [PlanMode::Interval, PlanMode::Time, PlanMode::Theme, PlanMode::Off] {
            plan.mode = mode;
            assert_eq!(saved(&mut c, 0, &plan, Some("a")), plan);
            assert_eq!((c.schedule.len(), c.playlists.len()), (4, 1), "nothing piles up");
            assert!(c.rule_problems().is_empty());
        }
        assert_eq!(c.plan(&monitor(1), &[monitor(0), monitor(1)]), Plan::default(), "the other monitor is untouched");
    }

    #[test]
    fn times_are_sorted_and_cover_the_day() {
        let mut c = Config::default();
        let plan = Plan { mode: PlanMode::Time, slots: vec![slot("20:00", "night"), slot("6:30", "day")], ..Default::default() };
        assert_eq!(saved(&mut c, 0, &plan, None).slots, [slot("06:30", "day"), slot("20:00", "night")]);
        let window = |r: &ScheduleRule| (r.from.clone().unwrap(), r.to.clone().unwrap());
        assert_eq!(c.schedule.iter().map(window).collect::<Vec<_>>(), [("06:30".into(), "20:00".into()), ("20:00".into(), "06:30".into())]);
        // One slot lasts the whole day.
        let one = Plan { slots: vec![slot("08:00", "x")], ..plan.clone() };
        assert_eq!(saved(&mut c, 0, &one, None), one);
        let twice = Plan { slots: vec![slot("8:00", "x"), slot("08:00", "y")], ..plan };
        assert!(c.set_plan(&monitor(0), &[monitor(0)], &twice, None).is_err());
        assert_eq!(c.schedule.len(), 1, "a refused plan changes nothing");
    }

    #[test]
    fn a_mode_without_wallpapers_is_refused() {
        for mode in [PlanMode::Interval, PlanMode::Time, PlanMode::Theme] {
            assert!(Config::default().set_plan(&monitor(0), &[monitor(0)], &Plan { mode, ..Default::default() }, None).is_err());
        }
    }

    #[test]
    fn rules_it_cannot_show_stay() {
        let text = r#"
            [[schedule]]
            monitor = 0
            from = "09:00"
            to = "17:00"
            wallpaper = "work"
            [[schedule]]
            days = ["sat", "sun"]
            playlist = "weekend"
            [[playlist]]
            id = "weekend"
            items = ["a"]
        "#;
        let mut c = Config::parse(text).unwrap();
        let all = [monitor(0), monitor(1)];
        assert_eq!(c.plan(&all[0], &all), Plan::default(), "a rule with a gap is no plan");
        assert_eq!((c.rules_beside_plan(&all[0], &all), c.rules_beside_plan(&all[1], &all)), (2, 1));
        let before = c.schedule.clone();
        let plan = Plan { mode: PlanMode::Theme, dark: Some("b".into()), ..Default::default() };
        assert_eq!(saved(&mut c, 0, &plan, None), plan);
        assert_eq!(c.schedule[..2], before[..]);
    }

    #[test]
    fn a_shared_playlist_is_copied() {
        let text = r#"
            [[assign]]
            monitor = "all"
            wallpaper = "a"
            playlist = "mine"
            [[playlist]]
            id = "mine"
            name = "Mine"
            items = ["a", "b"]
            interval_minutes = 60
        "#;
        let mut c = Config::parse(text).unwrap();
        let all = [monitor(0), monitor(1)];
        let mut plan = c.plan(&all[1], &all);
        assert_eq!((plan.mode, plan.items.len(), plan.interval_minutes), (PlanMode::Interval, 2, 60));
        plan.items.push("c".into());
        assert_eq!(saved(&mut c, 1, &plan, None), plan);
        assert_eq!(c.plan(&all[0], &all).items, ["a", "b"]);
        // From now on it is its own and is changed in place.
        plan.items.push("d".into());
        assert_eq!(saved(&mut c, 1, &plan, None), plan);
        assert_eq!(c.playlists.len(), 2);
    }

    #[test]
    fn switched_off_keeps_the_list_and_the_wallpaper_on_screen() {
        let mut c = Config::default();
        let all = [monitor(0), monitor(1)];
        let mut plan = Plan { mode: PlanMode::Interval, items: vec!["a".into(), "b".into()], ..Default::default() };
        saved(&mut c, 0, &plan, None);
        plan.mode = PlanMode::Off;
        assert_eq!(saved(&mut c, 0, &plan, Some("b")), plan);
        assert_eq!(c.wallpaper_for(&all[0], &all), Some("b"));
        // Picking a wallpaper by hand switches it off too.
        plan.mode = PlanMode::Interval;
        saved(&mut c, 0, &plan, None);
        c.assign_to(&all[0], "z");
        assert_eq!(c.plan(&all[0], &all), Plan { mode: PlanMode::Off, ..plan });
    }

    #[test]
    fn a_removed_wallpaper_leaves_no_hole() {
        let mut c = Config::default();
        let all = [monitor(0), monitor(1)];
        let plan = Plan { mode: PlanMode::Time, slots: vec![slot("06:00", "a"), slot("12:00", "b"), slot("18:00", "c")], ..Default::default() };
        saved(&mut c, 0, &plan, None);
        c.unassign_wallpaper("b");
        assert_eq!(c.plan(&all[0], &all).slots, [slot("06:00", "a"), slot("18:00", "c")]);
        c.unassign_wallpaper("a");
        assert_eq!(c.plan(&all[0], &all).slots, [slot("18:00", "c")]);
        assert_eq!(c.rules_beside_plan(&all[0], &all), 0);
    }
}
