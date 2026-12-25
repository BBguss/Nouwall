//! The cross-fade from one wallpaper to the next.

use std::time::{Duration, Instant};

use crate::hardware::PowerSource;
use crate::tier::Tier;

/// Seconds for a change that does not come from a playlist.
pub const SECONDS: f32 = 1.0;
pub const MAX_SECONDS: f32 = 10.0;

/// How long a change takes. Zero replaces the old picture at once: on battery,
/// on the low tier, where two wallpapers at a time are too much, and when the
/// user switched fades off.
pub fn duration(seconds: f32, enabled: bool, tier: Tier, power: PowerSource) -> Duration {
    if !enabled || tier == Tier::Low || power == PowerSource::Battery {
        return Duration::ZERO;
    }
    Duration::from_secs_f32(if seconds.is_finite() { seconds.clamp(0.0, MAX_SECONDS) } else { SECONDS })
}

/// How much of the new picture shows after `elapsed`: 0 to 1, slow at both ends.
pub fn progress(elapsed: Duration, total: Duration) -> f32 {
    if elapsed >= total {
        return 1.0;
    }
    let t = elapsed.as_secs_f32() / total.as_secs_f32();
    t * t * (3.0 - 2.0 * t)
}

/// One change of wallpaper: the old one stays until the new one has a picture.
#[derive(Debug)]
pub struct Change {
    total: Duration,
    /// Go on without a picture then.
    give_up: Instant,
    since: Option<Instant>,
}

impl Change {
    const PATIENCE: Duration = Duration::from_secs(10);

    pub fn new(now: Instant, total: Duration) -> Self {
        Self { total, give_up: now + Self::PATIENCE, since: None }
    }

    /// How much of the new wallpaper should show, 1 when the change is over.
    /// `None` while it is not `ready`.
    pub fn share(&mut self, now: Instant, ready: bool) -> Option<f32> {
        if self.since.is_none() && now >= self.give_up {
            return Some(1.0);
        }
        if self.since.is_none() && ready {
            self.since = Some(now);
        }
        self.since.map(|s| progress(now.saturating_duration_since(s), self.total))
    }

    pub fn has_started(&self) -> bool {
        self.since.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_wallpaper_waits_for_the_new_one() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut c = Change::new(t, Duration::from_secs(1));
        assert_eq!(c.share(ms(400), false), None);
        assert_eq!(c.share(ms(500), true), Some(0.0));
        assert!(c.has_started());
        assert_eq!(c.share(ms(1000), true), Some(0.5));
        assert_eq!(c.share(ms(1500), true), Some(1.0));
        // Without a fade it is replaced as soon as there is a picture.
        assert_eq!(Change::new(t, Duration::ZERO).share(t, true), Some(1.0));
        // A page that never loads.
        let mut stuck = Change::new(t, Duration::from_secs(1));
        assert_eq!((stuck.share(ms(9_999), false), stuck.share(ms(10_000), false)), (None, Some(1.0)));
    }

    #[test]
    fn off_on_battery_and_the_low_tier() {
        let on = |seconds, tier, power| duration(seconds, true, tier, power);
        assert_eq!(on(1.5, Tier::Mid, PowerSource::Ac), Duration::from_millis(1500));
        assert_eq!(on(1.5, Tier::Low, PowerSource::Ac), Duration::ZERO);
        assert_eq!(on(1.5, Tier::High, PowerSource::Battery), Duration::ZERO);
        assert_eq!(duration(1.5, false, Tier::High, PowerSource::Ac), Duration::ZERO);
    }

    #[test]
    fn odd_numbers_from_a_file_are_harmless() {
        for (given, used) in [(f32::NAN, SECONDS), (-3.0, 0.0), (1e9, MAX_SECONDS), (f32::INFINITY, SECONDS)] {
            assert_eq!(duration(given, true, Tier::High, PowerSource::Ac), Duration::from_secs_f32(used));
        }
    }

    #[test]
    fn progress_runs_from_nothing_to_all() {
        let total = Duration::from_secs(2);
        assert_eq!(progress(Duration::ZERO, total), 0.0);
        assert_eq!(progress(Duration::from_secs(1), total), 0.5);
        assert_eq!(progress(total, total), 1.0);
        assert_eq!(progress(Duration::ZERO, Duration::ZERO), 1.0);
        let steps: Vec<f32> = (0..=20).map(|i| progress(total * i / 20, total)).collect();
        assert!(steps.windows(2).all(|w| w[0] < w[1]), "{steps:?}");
    }
}
