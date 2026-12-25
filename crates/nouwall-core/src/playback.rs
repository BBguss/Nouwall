//! Speed and trim of video wallpapers.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playback {
    /// 1.0 = normal, `MIN_SPEED..=MAX_SPEED`.
    pub speed: f64,
    /// First second to play.
    pub start: f64,
    /// Last second to play; the end of the file when missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
}

pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 4.0;
/// Shortest part that can be looped, in seconds.
pub const MIN_LENGTH: f64 = 0.5;

impl Default for Playback {
    fn default() -> Self {
        Self { speed: 1.0, start: 0.0, end: None }
    }
}

/// The part that is played, for one file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trim {
    pub start: f64,
    pub end: f64,
    /// Nothing is cut off, so the player's own gapless loop can be used.
    pub whole: bool,
}

impl Playback {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn speed(&self) -> f64 {
        if self.speed.is_finite() {
            self.speed.clamp(MIN_SPEED, MAX_SPEED)
        } else {
            1.0
        }
    }

    /// Resolve against the length of the file. A trim that makes no sense for
    /// it (start after the end, too short) is ignored.
    pub fn trim(&self, duration: f64) -> Trim {
        let whole = Trim { start: 0.0, end: duration, whole: true };
        if !duration.is_finite() || duration <= 0.0 {
            return Trim { end: f64::INFINITY, ..whole };
        }
        let start = if self.start.is_finite() { self.start.max(0.0) } else { 0.0 };
        let end = self.end.filter(|e| e.is_finite()).map_or(duration, |e| e.min(duration));
        if end - start < MIN_LENGTH.min(duration) {
            return whole;
        }
        // Less than a frame cut off is not worth leaving the gapless loop for.
        Trim { start, end, whole: start < 0.01 && duration - end < 0.01 }
    }
}

impl Trim {
    /// Whether to jump back to the start. `position` is what is on screen and
    /// `frame` the time one source frame lasts: jumping half a frame early keeps
    /// the first cut-off frame from flashing up.
    pub fn wants_restart(&self, position: f64, frame: f64) -> bool {
        !self.whole && (position >= self.end - frame.clamp(0.0, 0.1) * 0.5 || position + 0.25 < self.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_videos_use_the_native_loop() {
        let t = Playback::default().trim(12.0);
        assert!(t.whole && !t.wants_restart(11.999, 0.033));
        assert!(Playback { end: Some(12.0), ..Default::default() }.trim(12.0).whole);
        // The length is not known yet.
        assert!(!Playback { start: 3.0, ..Default::default() }.trim(f64::NAN).wants_restart(1e9, 0.03));
    }

    #[test]
    fn trimmed_videos_restart_at_the_cut() {
        let t = Playback { start: 2.0, end: Some(5.0), ..Default::default() }.trim(10.0);
        assert_eq!((t.start, t.end, t.whole), (2.0, 5.0, false));
        assert!(!t.wants_restart(4.9, 0.033));
        assert!(t.wants_restart(4.99, 0.033) && t.wants_restart(5.2, 0.033));
        // Playing before the cut (first start): go to it.
        assert!(t.wants_restart(0.0, 0.033) && !t.wants_restart(1.95, 0.033));
    }

    #[test]
    fn senseless_trims_play_everything() {
        for (start, end) in [(8.0, Some(3.0)), (20.0, None), (1.0, Some(1.1)), (f64::NAN, Some(f64::NAN)), (-5.0, None)] {
            assert!(Playback { start, end, ..Default::default() }.trim(10.0).whole, "{start} {end:?}");
        }
        // Very short clips can still be trimmed to nothing less than themselves.
        assert!(Playback::default().trim(0.2).whole);
    }

    #[test]
    fn speed_is_limited() {
        assert_eq!(Playback { speed: 99.0, ..Default::default() }.speed(), MAX_SPEED);
        assert_eq!(Playback { speed: 0.0, ..Default::default() }.speed(), MIN_SPEED);
        assert_eq!(Playback { speed: f64::NAN, ..Default::default() }.speed(), 1.0);
    }
}
