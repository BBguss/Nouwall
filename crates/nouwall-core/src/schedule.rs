//! Schedule rules: which wallpaper or playlist to show at a time of day, on
//! certain weekdays, or while Windows uses the light or dark theme.

use serde::{Deserialize, Serialize};

use crate::config::{targets, MonitorTarget};
use crate::hardware::MonitorInfo;
use crate::tr;

/// Local wall-clock time as far as schedules care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub day: Day,
    /// Minutes since midnight, `0..1440`.
    pub minute: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Day {
    pub const ALL: [Day; 7] = [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri, Day::Sat, Day::Sun];

    /// From a Sunday-based number (0 = Sunday), as Windows reports it.
    pub fn from_sunday_based(n: u16) -> Day {
        Day::ALL[(usize::from(n) + 6) % 7]
    }

    fn previous(self) -> Day {
        Day::ALL[(self as usize + 6) % 7]
    }
}

/// The Windows "choose your default app mode" setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
}

/// Every condition that is set must hold. The first matching rule wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleRule {
    pub enabled: bool,
    pub monitor: MonitorTarget,
    /// Id of that monitor, filled in by the engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Start of the window, `"HH:MM"`; midnight when missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// End of the window (not included), `"HH:MM"`; may be earlier than `from`
    /// to cross midnight.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Weekdays on which the window starts; empty = every day.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<Day>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    /// Library id to show. Ignored when `playlist` is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<String>,
    /// Playlist id to run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playlist: Option<String>,
}

impl Default for ScheduleRule {
    fn default() -> Self {
        Self {
            enabled: true,
            monitor: MonitorTarget::ALL,
            device: None,
            from: None,
            to: None,
            days: Vec::new(),
            theme: None,
            wallpaper: None,
            playlist: None,
        }
    }
}

/// Why a rule can never apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleProblem {
    /// `from` or `to` is not `HH:MM`.
    BadTime,
    /// Neither a time, a weekday nor a theme is set.
    NoCondition,
    /// Neither a wallpaper nor a playlist is set.
    NothingToShow,
}

impl std::fmt::Display for RuleProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&match self {
            RuleProblem::BadTime => tr!("write times as HH:MM", "tulis jam sebagai HH:MM"),
            RuleProblem::NoCondition => tr!("it has no time, weekday or theme", "belum ada jam, hari, atau tema"),
            RuleProblem::NothingToShow => tr!("it names no wallpaper or playlist", "belum menyebut wallpaper atau playlist"),
        })
    }
}

/// Parse `"7:05"` / `"23:59"` into minutes since midnight.
pub fn parse_time(s: &str) -> Option<u16> {
    let (h, m) = s.trim().split_once(':')?;
    if m.len() != 2 || h.is_empty() || h.len() > 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

impl ScheduleRule {
    pub fn problem(&self) -> Option<RuleProblem> {
        if [&self.from, &self.to].into_iter().flatten().any(|t| parse_time(t).is_none()) {
            return Some(RuleProblem::BadTime);
        }
        if self.from.is_none() && self.to.is_none() && self.days.is_empty() && self.theme.is_none() {
            return Some(RuleProblem::NoCondition);
        }
        if self.wallpaper.is_none() && self.playlist.is_none() {
            return Some(RuleProblem::NothingToShow);
        }
        None
    }

    fn on(&self, day: Day) -> bool {
        self.days.is_empty() || self.days.contains(&day)
    }

    pub fn matches(&self, now: LocalTime, theme: Option<Theme>) -> bool {
        if !self.enabled || self.problem().is_some() {
            return false;
        }
        if self.theme.is_some() && self.theme != theme {
            return false;
        }
        let from = self.from.as_deref().and_then(parse_time).unwrap_or(0);
        let to = self.to.as_deref().and_then(parse_time).unwrap_or(0);
        if from < to {
            return self.on(now.day) && (from..to).contains(&now.minute);
        }
        // Crosses midnight (or lasts exactly one day): the part after midnight
        // belongs to the day the window started on.
        (now.minute >= from && self.on(now.day)) || (now.minute < to && self.on(now.day.previous()))
    }
}

/// Index of the rule in effect on monitor `m`.
pub fn active_rule(rules: &[ScheduleRule], m: &MonitorInfo, connected: &[MonitorInfo], now: LocalTime, theme: Option<Theme>) -> Option<usize> {
    rules.iter().position(|r| targets(&r.monitor, r.device.as_deref(), m, connected) && r.matches(now, theme))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(from: &str, to: &str) -> ScheduleRule {
        ScheduleRule { from: Some(from.into()), to: Some(to.into()), wallpaper: Some("a".into()), ..Default::default() }
    }

    fn at(day: Day, h: u16, m: u16) -> LocalTime {
        LocalTime { day, minute: h * 60 + m }
    }

    #[test]
    fn times_parse_strictly() {
        assert_eq!(parse_time("00:00"), Some(0));
        assert_eq!(parse_time("7:05"), Some(425));
        assert_eq!(parse_time("23:59"), Some(1439));
        for bad in ["24:00", "7", "7:5", "12:60", "-1:00", "+1:00", "aa:bb", "", "012:00"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn end_is_exclusive() {
        let r = rule("08:00", "17:00");
        assert!(!r.matches(at(Day::Mon, 7, 59), None));
        assert!(r.matches(at(Day::Mon, 8, 0), None));
        assert!(r.matches(at(Day::Mon, 16, 59), None));
        assert!(!r.matches(at(Day::Mon, 17, 0), None));
    }

    #[test]
    fn overnight_window_belongs_to_its_start_day() {
        let mut r = rule("22:00", "06:00");
        assert!(r.matches(at(Day::Wed, 23, 0), None) && r.matches(at(Day::Wed, 5, 59), None));
        assert!(!r.matches(at(Day::Wed, 12, 0), None));
        r.days = vec![Day::Fri];
        assert!(r.matches(at(Day::Fri, 22, 30), None));
        assert!(r.matches(at(Day::Sat, 3, 0), None));
        assert!(!r.matches(at(Day::Fri, 3, 0), None));
        assert!(!r.matches(at(Day::Sat, 22, 30), None));
    }

    #[test]
    fn same_start_and_end_is_a_full_day() {
        let r = ScheduleRule { days: vec![Day::Sun], ..rule("06:00", "06:00") };
        assert!(r.matches(at(Day::Sun, 6, 0), None) && r.matches(at(Day::Mon, 5, 59), None));
        assert!(!r.matches(at(Day::Sun, 5, 59), None) && !r.matches(at(Day::Mon, 6, 0), None));
    }

    #[test]
    fn open_ends_run_to_and_from_midnight() {
        let r = ScheduleRule { to: None, ..rule("18:00", "") };
        assert!(r.matches(at(Day::Tue, 23, 59), None) && !r.matches(at(Day::Tue, 0, 0), None));
        let r = ScheduleRule { from: None, ..rule("", "06:00") };
        assert!(r.matches(at(Day::Tue, 0, 0), None) && !r.matches(at(Day::Tue, 6, 0), None));
    }

    #[test]
    fn days_alone_cover_the_whole_day() {
        let r = ScheduleRule { days: vec![Day::Sat, Day::Sun], wallpaper: Some("a".into()), ..Default::default() };
        assert!(r.matches(at(Day::Sat, 0, 0), None) && r.matches(at(Day::Sun, 23, 59), None));
        assert!(!r.matches(at(Day::Mon, 0, 0), None));
    }

    #[test]
    fn theme_rules_follow_windows() {
        let r = ScheduleRule { theme: Some(Theme::Dark), playlist: Some("night".into()), ..Default::default() };
        let now = at(Day::Mon, 12, 0);
        assert!(r.matches(now, Some(Theme::Dark)));
        assert!(!r.matches(now, Some(Theme::Light)));
        assert!(!r.matches(now, None));
    }

    #[test]
    fn broken_rules_never_match_and_say_why() {
        assert_eq!(rule("8am", "9:00").problem(), Some(RuleProblem::BadTime));
        assert_eq!(ScheduleRule { wallpaper: Some("a".into()), ..Default::default() }.problem(), Some(RuleProblem::NoCondition));
        assert_eq!(ScheduleRule { theme: Some(Theme::Dark), ..Default::default() }.problem(), Some(RuleProblem::NothingToShow));
        assert!(!rule("8am", "9:00").matches(at(Day::Mon, 8, 30), None));
        assert!(!ScheduleRule { enabled: false, ..rule("00:00", "00:00") }.matches(at(Day::Mon, 8, 30), None));
    }

    #[test]
    fn first_matching_rule_for_the_monitor_wins() {
        let mut second = rule("08:00", "17:00");
        second.monitor = MonitorTarget::Index(1);
        let rules = vec![second, rule("00:00", "00:00")];
        let active = |index, now| active_rule(&rules, &crate::testing::monitor(index), &[], now, None);
        assert_eq!(active(0, at(Day::Mon, 9, 0)), Some(1));
        assert_eq!(active(1, at(Day::Mon, 9, 0)), Some(0));
        assert_eq!(active(1, at(Day::Mon, 18, 0)), Some(1));
    }

    #[test]
    fn windows_weekday_numbers() {
        assert_eq!(Day::from_sunday_based(0), Day::Sun);
        assert_eq!(Day::from_sunday_based(1), Day::Mon);
        assert_eq!(Day::from_sunday_based(6), Day::Sat);
    }
}
