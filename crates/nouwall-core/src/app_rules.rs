//! Per-app rules: pause, mute or switch the wallpaper while a program runs.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::config::{targets, MonitorTarget};
use crate::hardware::MonitorInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppAction {
    #[default]
    Pause,
    Mute,
    /// Show `wallpaper` instead.
    Switch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppWhen {
    /// As long as the program runs.
    #[default]
    Running,
    /// Only while one of its windows is in front.
    Focused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppRule {
    pub enabled: bool,
    /// Program file name such as `game.exe`; a full path or a name without
    /// `.exe` works too.
    pub program: String,
    pub action: AppAction,
    pub when: AppWhen,
    pub monitor: MonitorTarget,
    /// Id of that monitor, filled in by the engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Library id for `switch`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<String>,
}

impl Default for AppRule {
    fn default() -> Self {
        Self {
            enabled: true,
            program: String::new(),
            action: AppAction::Pause,
            when: AppWhen::Running,
            monitor: MonitorTarget::ALL,
            device: None,
            wallpaper: None,
        }
    }
}

/// Lower-case file name with an extension: `C:\Games\Foo.EXE` -> `foo.exe`.
pub fn program_name(s: &str) -> String {
    let name = s.trim().trim_matches('"').rsplit(['/', '\\']).next().unwrap_or("").trim().to_lowercase();
    if name.is_empty() || name.contains('.') {
        name
    } else {
        name + ".exe"
    }
}

/// Programs seen by the last check, by [`program_name`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Programs {
    running: BTreeSet<String>,
    focused: Option<String>,
}

impl Programs {
    pub fn new<S: AsRef<str>>(running: impl IntoIterator<Item = S>, focused: Option<&str>) -> Self {
        Self { running: running.into_iter().map(|s| program_name(s.as_ref())).collect(), focused: focused.map(program_name) }
    }
}

/// What the matching rules ask for on one monitor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppEffect {
    /// Program whose rule pauses the wallpaper.
    pub pause: Option<String>,
    pub mute: bool,
    /// Wallpaper to show and the program that asked for it.
    pub switch: Option<(String, String)>,
}

impl AppRule {
    /// Whether the rule could ever do something.
    pub fn is_complete(&self) -> bool {
        !program_name(&self.program).is_empty() && (self.action != AppAction::Switch || self.wallpaper.is_some())
    }

    fn matches(&self, programs: &Programs) -> bool {
        let name = program_name(&self.program);
        match self.when {
            AppWhen::Running => programs.running.contains(&name),
            AppWhen::Focused => programs.focused.as_deref() == Some(&name),
        }
    }
}

/// Combine every matching rule for monitor `m`; the first `switch` wins.
pub fn effect(rules: &[AppRule], m: &MonitorInfo, connected: &[MonitorInfo], programs: &Programs) -> AppEffect {
    let mut out = AppEffect::default();
    let here = |r: &AppRule| targets(&r.monitor, r.device.as_deref(), m, connected);
    for r in rules.iter().filter(|r| r.enabled && r.is_complete() && here(r) && r.matches(programs)) {
        let name = program_name(&r.program);
        match r.action {
            AppAction::Pause => out.pause = out.pause.or(Some(name)),
            AppAction::Mute => out.mute = true,
            AppAction::Switch => {
                if out.switch.is_none() {
                    out.switch = r.wallpaper.clone().map(|w| (w, name));
                }
            }
        }
    }
    out
}

/// Whether checking the process list is worth it at all.
pub fn needs_process_list(rules: &[AppRule]) -> bool {
    needs(rules, AppWhen::Running)
}

/// Whether it matters which program is in front.
pub fn needs_focus(rules: &[AppRule]) -> bool {
    needs(rules, AppWhen::Focused)
}

fn needs(rules: &[AppRule], when: AppWhen) -> bool {
    rules.iter().any(|r| r.enabled && r.is_complete() && r.when == when)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::monitor;

    fn effect(rules: &[AppRule], index: usize, programs: &Programs) -> AppEffect {
        super::effect(rules, &monitor(index), &[], programs)
    }

    fn rule(program: &str, action: AppAction) -> AppRule {
        AppRule { program: program.into(), action, ..Default::default() }
    }

    #[test]
    fn names_are_normalised() {
        assert_eq!(program_name(r"C:\Games\Foo.EXE"), "foo.exe");
        assert_eq!(program_name("\"C:/x y/Blender.exe\""), "blender.exe");
        assert_eq!(program_name(" obs64 "), "obs64.exe");
        assert_eq!(program_name(""), "");
    }

    #[test]
    fn running_and_focused() {
        let p = Programs::new(["Game.exe", "obs64.exe"], Some("obs64.exe"));
        let mut r = rule("game", AppAction::Pause);
        assert_eq!(effect(std::slice::from_ref(&r), 0, &p).pause.as_deref(), Some("game.exe"));
        r.when = AppWhen::Focused;
        assert_eq!(effect(std::slice::from_ref(&r), 0, &p), AppEffect::default());
        r.program = "OBS64.exe".into();
        assert!(effect(&[r], 0, &p).pause.is_some());
    }

    #[test]
    fn effects_combine_and_first_switch_wins() {
        let p = Programs::new(["a.exe", "b.exe"], None);
        let switch = |prog: &str, wp: &str| AppRule { wallpaper: Some(wp.into()), ..rule(prog, AppAction::Switch) };
        let e = effect(&[rule("a", AppAction::Mute), switch("b", "calm"), switch("a", "other")], 0, &p);
        assert_eq!(e, AppEffect { pause: None, mute: true, switch: Some(("calm".into(), "b.exe".into())) });
    }

    #[test]
    fn other_monitors_disabled_and_incomplete_rules_do_nothing() {
        let p = Programs::new(["a.exe"], None);
        let other = AppRule { monitor: MonitorTarget::Index(1), ..rule("a", AppAction::Pause) };
        let off = AppRule { enabled: false, ..rule("a", AppAction::Pause) };
        let rules = [other, off, rule("a", AppAction::Switch), rule("", AppAction::Pause)];
        assert_eq!(effect(&rules, 0, &p), AppEffect::default());
        assert!(effect(&rules, 1, &p).pause.is_some());
        assert!(needs_process_list(&rules));
        assert!(!needs_process_list(&rules[1..]));
    }
}
