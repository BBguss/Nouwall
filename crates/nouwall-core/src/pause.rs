//! When a wallpaper on one monitor should stop rendering.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::GeneralSettings;
use crate::hardware::{MonitorInfo, PowerSource};

/// How much of a monitor is hidden behind other windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Coverage {
    #[default]
    None,
    Maximized,
    Fullscreen,
}

/// A visible window of another program, in screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppWindow {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub maximized: bool,
}

/// How `windows` cover one monitor. The order does not matter: a window that
/// fills the monitor hides the wallpaper even when it is behind another one.
pub fn coverage(monitor: &MonitorInfo, windows: &[AppWindow]) -> Coverage {
    let (left, top) = (monitor.x, monitor.y);
    let (right, bottom) = (left + monitor.width as i32, top + monitor.height as i32);
    let fills = |w: &AppWindow| w.left <= left && w.top <= top && w.right >= right && w.bottom >= bottom;
    // A maximized window reaches a little past its monitor, so go by its centre.
    let centred = |w: &AppWindow| {
        let (x, y) = (w.left + (w.right - w.left) / 2, w.top + (w.bottom - w.top) / 2);
        (left..right).contains(&x) && (top..bottom).contains(&y)
    };
    if windows.iter().any(fills) {
        Coverage::Fullscreen
    } else if windows.iter().any(|w| w.maximized && centred(w)) {
        Coverage::Maximized
    } else {
        Coverage::None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PauseInputs {
    pub coverage: Coverage,
    /// A full-screen app covers one of the monitors, no matter which.
    pub fullscreen_somewhere: bool,
    pub power: Option<PowerSource>,
    pub session_locked: bool,
    pub display_off: bool,
    /// User paused from the tray.
    pub user_paused: bool,
    /// Windows runs out of main memory.
    pub memory_low: bool,
    /// A per-app rule pauses this monitor.
    pub app: bool,
}

impl PauseInputs {
    /// Nobody can see this wallpaper right now, whether it is paused or not.
    pub fn is_hidden(&self) -> bool {
        self.session_locked || self.display_off || self.coverage != Coverage::None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseReason {
    User,
    Locked,
    DisplayOff,
    Fullscreen,
    Maximized,
    Battery,
    /// A program with a per-app rule is running.
    App,
}

/// How long a paused wallpaper keeps what it needs to go on at once, such as a
/// video decoder. Nobody waits in front of a locked or dark screen, and somebody
/// else needs the memory when it is short.
pub fn rest_after(inputs: &PauseInputs) -> Duration {
    if inputs.session_locked || inputs.display_off || inputs.memory_low {
        Duration::ZERO
    } else {
        Duration::from_secs(60)
    }
}

/// How often to look at what sends no event: a window that went fullscreen without
/// moving to the front, or an edited settings file. `inputs` and the pause reason
/// come from each monitor. `events` says that Windows reports other changes.
pub fn check_every(monitors: &[(PauseInputs, Option<PauseReason>)], events: bool) -> Duration {
    let all = |f: fn(&PauseInputs, PauseReason) -> bool| monitors.iter().all(|(i, r)| r.is_some_and(|r| f(i, r)));
    if monitors.is_empty() {
        // The desktop is not there yet.
        Duration::from_secs(2)
    } else if all(|i, _| i.session_locked || i.display_off) {
        // Coming back is an event.
        Duration::from_secs(60)
    } else if all(|_, r| matches!(r, PauseReason::User | PauseReason::Battery)) {
        Duration::from_secs(5)
    } else if events {
        Duration::from_secs(1)
    } else {
        Duration::from_millis(500)
    }
}

pub fn decide(inputs: &PauseInputs, settings: &GeneralSettings) -> Option<PauseReason> {
    if inputs.user_paused {
        return Some(PauseReason::User);
    }
    if inputs.session_locked {
        return Some(PauseReason::Locked);
    }
    if inputs.display_off {
        return Some(PauseReason::DisplayOff);
    }
    match inputs.coverage {
        Coverage::Fullscreen if settings.pause_on_fullscreen => return Some(PauseReason::Fullscreen),
        Coverage::Maximized if settings.pause_on_maximized => return Some(PauseReason::Maximized),
        _ => {}
    }
    if inputs.fullscreen_somewhere && settings.pause_on_fullscreen && settings.pause_others {
        return Some(PauseReason::Fullscreen);
    }
    if inputs.app {
        return Some(PauseReason::App);
    }
    if settings.pause_on_battery && inputs.power == Some(PowerSource::Battery) {
        return Some(PauseReason::Battery);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(left: i32, top: i32, right: i32, bottom: i32) -> AppWindow {
        AppWindow { left, top, right, bottom, maximized: false }
    }

    #[test]
    fn each_monitor_is_judged_on_its_own() {
        let first = MonitorInfo::placeholder();
        let second = MonitorInfo { index: 1, x: 1920, width: 2560, height: 1440, ..MonitorInfo::placeholder() };
        let small = window(100, 100, 900, 700);
        let film = window(1920, 0, 4480, 1440);
        // A film on the second monitor while a small window on the first has the focus.
        assert_eq!(coverage(&first, &[small, film]), Coverage::None);
        assert_eq!(coverage(&second, &[small, film]), Coverage::Fullscreen);
        // One window across both, as with a game on several screens.
        let wide = [window(0, 0, 4480, 1440)];
        assert_eq!((coverage(&first, &wide), coverage(&second, &wide)), (Coverage::Fullscreen, Coverage::Fullscreen));
        assert_eq!(coverage(&first, &[]), Coverage::None);
    }

    #[test]
    fn decoders_go_at_once_when_nobody_can_look() {
        let covered = PauseInputs { coverage: Coverage::Fullscreen, ..Default::default() };
        assert_eq!(rest_after(&covered), Duration::from_secs(60));
        // Also when the user had paused before.
        let locked = PauseInputs { session_locked: true, user_paused: true, ..covered };
        for i in [locked, PauseInputs { display_off: true, ..covered }, PauseInputs { memory_low: true, ..covered }] {
            assert_eq!(rest_after(&i), Duration::ZERO);
        }
    }

    #[test]
    fn hidden_is_about_the_screen_not_the_reason() {
        let user = PauseInputs { user_paused: true, power: Some(PowerSource::Battery), ..Default::default() };
        assert!(!user.is_hidden());
        assert!(PauseInputs { session_locked: true, ..user }.is_hidden());
        assert!(PauseInputs { display_off: true, ..user }.is_hidden());
        assert!(PauseInputs { coverage: Coverage::Maximized, ..Default::default() }.is_hidden());
    }

    #[test]
    fn looks_less_often_when_little_can_change() {
        let run = (PauseInputs::default(), None);
        let user = (PauseInputs { user_paused: true, ..Default::default() }, Some(PauseReason::User));
        let film = (PauseInputs { coverage: Coverage::Fullscreen, ..Default::default() }, Some(PauseReason::Fullscreen));
        let away = (PauseInputs { session_locked: true, ..user.0 }, Some(PauseReason::User));
        let secs = |m: &[_]| check_every(m, true).as_secs();
        assert_eq!((secs(&[run]), secs(&[film]), secs(&[user, film])), (1, 1, 1));
        assert_eq!((secs(&[user, user]), secs(&[away, away]), secs(&[])), (5, 60, 2));
        assert_eq!(check_every(&[run], false), Duration::from_millis(500));
        // The settings may say to go on behind a locked screen some day.
        assert_eq!(secs(&[(away.0, None)]), 1);
    }

    #[test]
    fn maximized_belongs_to_one_monitor() {
        let first = MonitorInfo::placeholder();
        let left = MonitorInfo { index: 1, x: -1920, ..MonitorInfo::placeholder() };
        // Windows lets a maximized window overlap its neighbours by 8 pixels.
        let max = AppWindow { maximized: true, ..window(-8, -8, 1928, 1040) };
        assert_eq!(coverage(&first, &[max]), Coverage::Maximized);
        assert_eq!(coverage(&left, &[max]), Coverage::None);
        // The taskbar hides itself: nothing of the wallpaper is left to see.
        let over_taskbar = AppWindow { bottom: 1088, ..max };
        assert_eq!(coverage(&first, &[over_taskbar]), Coverage::Fullscreen);
        // Almost, but not quite.
        assert_eq!(coverage(&first, &[window(0, 0, 1920, 1079)]), Coverage::None);
    }

    #[test]
    fn fullscreen_pauses_by_default() {
        let s = GeneralSettings::default();
        let i = PauseInputs { coverage: Coverage::Fullscreen, ..Default::default() };
        assert_eq!(decide(&i, &s), Some(PauseReason::Fullscreen));
    }

    #[test]
    fn a_game_can_pause_the_other_monitors_too() {
        let beside = PauseInputs { fullscreen_somewhere: true, ..Default::default() };
        let covered = PauseInputs { coverage: Coverage::Fullscreen, ..beside };
        let s = GeneralSettings::default();
        assert_eq!((decide(&covered, &s), decide(&beside, &s)), (Some(PauseReason::Fullscreen), None));
        let s = GeneralSettings { pause_others: true, ..s };
        assert_eq!((decide(&covered, &s), decide(&beside, &s)), (Some(PauseReason::Fullscreen), Some(PauseReason::Fullscreen)));
        assert_eq!(decide(&PauseInputs::default(), &s), None);
        // It belongs to the pause for full-screen apps.
        let s = GeneralSettings { pause_on_fullscreen: false, ..s };
        assert_eq!((decide(&covered, &s), decide(&beside, &s)), (None, None));
        // The picture on the other monitor can still be seen.
        assert!(!beside.is_hidden());
    }

    #[test]
    fn maximized_runs_by_default() {
        let s = GeneralSettings::default();
        let i = PauseInputs { coverage: Coverage::Maximized, ..Default::default() };
        assert_eq!(decide(&i, &s), None);
        let s = GeneralSettings { pause_on_maximized: true, ..s };
        assert_eq!(decide(&i, &s), Some(PauseReason::Maximized));
    }

    #[test]
    fn battery_only_when_enabled() {
        let i = PauseInputs { power: Some(PowerSource::Battery), ..Default::default() };
        assert_eq!(decide(&i, &GeneralSettings::default()), None);
        let s = GeneralSettings { pause_on_battery: true, ..Default::default() };
        assert_eq!(decide(&i, &s), Some(PauseReason::Battery));
    }

    #[test]
    fn app_rules_pause() {
        let i = PauseInputs { app: true, ..Default::default() };
        assert_eq!(decide(&i, &GeneralSettings::default()), Some(PauseReason::App));
        let i = PauseInputs { user_paused: true, ..i };
        assert_eq!(decide(&i, &GeneralSettings::default()), Some(PauseReason::User));
    }

    #[test]
    fn user_and_lock_take_priority() {
        let s = GeneralSettings::default();
        let i = PauseInputs { coverage: Coverage::Fullscreen, session_locked: true, ..Default::default() };
        assert_eq!(decide(&i, &s), Some(PauseReason::Locked));
        let i = PauseInputs { user_paused: true, ..i };
        assert_eq!(decide(&i, &s), Some(PauseReason::User));
    }
}
