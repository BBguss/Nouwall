//! Keeps wallpapers inside the video memory Windows grants the process. Beyond it
//! Windows starts to move graphics memory around, and everything stutters.

use std::time::{Duration, Instant};

/// Video memory of one graphics card, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoMemory {
    pub used: u64,
    /// What Windows lets the process use right now; it changes with other programs.
    pub budget: u64,
}

impl VideoMemory {
    fn share(&self) -> f64 {
        if self.budget == 0 {
            0.0
        } else {
            self.used as f64 / self.budget as f64
        }
    }
}

/// Decides on a factor for the render resolution.
#[derive(Debug, Default)]
pub struct MemoryGuard {
    step: usize,
    calm_since: Option<Instant>,
}

impl MemoryGuard {
    const SCALES: [f32; 3] = [1.0, 0.75, 0.5];
    const FULL: f64 = 0.9;
    /// Going back up needs clear room, or it would fill up again.
    const ROOM: f64 = 0.6;
    const CALM: Duration = Duration::from_secs(60);

    pub fn scale(&self) -> f32 {
        Self::SCALES[self.step]
    }

    /// Look at the fullest card. Returns true when `scale` changed.
    pub fn check(&mut self, now: Instant, cards: impl IntoIterator<Item = VideoMemory>) -> bool {
        let share = cards.into_iter().map(|c| c.share()).fold(0.0, f64::max);
        if share >= Self::FULL {
            self.calm_since = None;
            let next = (self.step + 1).min(Self::SCALES.len() - 1);
            return std::mem::replace(&mut self.step, next) != next;
        }
        if share > Self::ROOM || self.step == 0 {
            self.calm_since = None;
            return false;
        }
        if now.saturating_duration_since(*self.calm_since.get_or_insert(now)) < Self::CALM {
            return false;
        }
        self.calm_since = None;
        self.step -= 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);

    fn at(percent: u64) -> [VideoMemory; 1] {
        [VideoMemory { used: percent, budget: 100 }]
    }

    #[test]
    fn lowers_in_steps_and_comes_back_with_room() {
        let (mut g, t) = (MemoryGuard::default(), Instant::now());
        assert!(!g.check(t, at(89)));
        assert!(g.check(t, at(95)));
        assert_eq!(g.scale(), 0.75);
        assert!(g.check(t + 5 * SEC, at(95)));
        assert_eq!(g.scale(), 0.5);
        assert!(!g.check(t + 10 * SEC, at(200)), "there is an end");
        // Some room is not enough, and it has to last.
        assert!(!g.check(t + 100 * SEC, at(75)));
        assert!(!g.check(t + 200 * SEC, at(50)));
        assert!(!g.check(t + 230 * SEC, at(70)));
        assert!(!g.check(t + 240 * SEC, at(50)));
        assert!(!g.check(t + 299 * SEC, at(50)));
        assert!(g.check(t + 300 * SEC, at(50)));
        assert_eq!(g.scale(), 0.75);
    }

    #[test]
    fn the_fullest_card_counts_and_unknown_budgets_do_not() {
        let mut g = MemoryGuard::default();
        let unknown = VideoMemory { used: 500, budget: 0 };
        assert!(!g.check(Instant::now(), [unknown]));
        assert!(!g.check(Instant::now(), []));
        assert!(g.check(Instant::now(), [unknown, at(10)[0], at(91)[0]]));
    }
}
