//! The cross-fade from one wallpaper to the next.

use std::time::Duration;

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

#[cfg(test)]
mod tests {
    use super::*;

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
