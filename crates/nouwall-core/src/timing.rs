//! Small time-based helpers for the engine. All of them take the current time as
//! an argument, so they can be tested without waiting.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

/// Lets a repeated message through once per period and counts the rest, so an
/// error on every frame cannot fill the log.
#[derive(Debug)]
pub struct RepeatFilter<K> {
    every: Duration,
    seen: HashMap<K, (Instant, u32)>,
}

impl<K: Hash + Eq> RepeatFilter<K> {
    const MAX_KEYS: usize = 256;

    pub fn new(every: Duration) -> Self {
        Self { every, seen: HashMap::new() }
    }

    /// `Some(n)` when the message should be written; `n` is how many times it
    /// was held back since the last time it was written.
    pub fn pass(&mut self, key: K, now: Instant) -> Option<u32> {
        if let Some((last, held)) = self.seen.get_mut(&key) {
            if now.saturating_duration_since(*last) < self.every {
                *held = held.saturating_add(1);
                return None;
            }
            *last = now;
            return Some(std::mem::take(held));
        }
        if self.seen.len() >= Self::MAX_KEYS {
            let every = self.every;
            self.seen.retain(|_, (last, _)| now.saturating_duration_since(*last) < every);
            if self.seen.len() >= Self::MAX_KEYS {
                self.seen.clear();
            }
        }
        self.seen.insert(key, (now, 0));
        Some(0)
    }
}

/// Waits until a burst of events is over.
#[derive(Debug)]
pub struct Debounce {
    quiet: Duration,
    due: Option<Instant>,
}

impl Debounce {
    pub fn new(quiet: Duration) -> Self {
        Self { quiet, due: None }
    }

    /// Note an event; the action becomes due after a quiet period from now.
    pub fn trigger(&mut self, now: Instant) {
        self.due = Some(now + self.quiet);
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// True once per burst, when its quiet period has passed.
    pub fn take(&mut self, now: Instant) -> bool {
        let ready = self.due.is_some_and(|d| now >= d);
        if ready {
            self.due = None;
        }
        ready
    }
}

/// When to try again after something keeps failing.
#[derive(Debug, Default)]
pub struct Backoff {
    failures: usize,
    last: Option<Instant>,
}

impl Backoff {
    const DELAYS: [u64; 8] = [1, 2, 5, 10, 30, 60, 60, 60];
    /// Working this long after an attempt means the problem is gone.
    const STABLE: Duration = Duration::from_secs(120);

    /// Note a failure. Returns the time of the next attempt, or `None` when it
    /// failed too often in a row.
    pub fn failed(&mut self, now: Instant) -> Option<Instant> {
        if self.last.is_some_and(|t| now.saturating_duration_since(t) >= Self::STABLE) {
            self.failures = 0;
        }
        let delay = Duration::from_secs(*Self::DELAYS.get(self.failures)?);
        self.failures += 1;
        self.last = Some(now + delay);
        self.last
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// What to do after the graphics device stopped working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    RetryAt(Instant),
    GiveUp,
}

/// Spaces out attempts to use the GPU again after its device was lost.
#[derive(Debug, Default)]
pub struct DeviceLoss {
    backoff: Backoff,
    hangs: usize,
    last_hang: Option<Instant>,
}

impl DeviceLoss {
    /// Windows gives up on the whole system after five hangs in a minute.
    const MAX_HANGS: usize = 3;
    const HANG_WINDOW: Duration = Duration::from_secs(600);

    /// Note a loss. `hang` means our own work was too much for the GPU; anything
    /// else (driver update, sleep, another program) deserves more patience.
    pub fn lost(&mut self, now: Instant, hang: bool) -> Recovery {
        if hang {
            if self.last_hang.is_some_and(|t| now.saturating_duration_since(t) >= Self::HANG_WINDOW) {
                self.hangs = 0;
            }
            self.hangs += 1;
            self.last_hang = Some(now);
            if self.hangs >= Self::MAX_HANGS {
                return Recovery::GiveUp;
            }
        }
        self.backoff.failed(now).map_or(Recovery::GiveUp, Recovery::RetryAt)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Shadertoy's `iDate`: year, month counted from 0, day of the month counted
/// from 1, and seconds since local midnight. `month` is 1 to 12.
pub fn shader_date(year: u16, month: u16, day: u16, since_midnight: Duration) -> [f32; 4] {
    [f32::from(year), f32::from(month.saturating_sub(1)), f32::from(day), since_midnight.as_secs_f32()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);

    #[test]
    fn repeats_are_held_back_and_counted() {
        let t = Instant::now();
        let mut f = RepeatFilter::new(60 * SEC);
        assert_eq!(f.pass("lost", t), Some(0));
        for i in 1..=59 {
            assert_eq!(f.pass("lost", t + i * SEC), None);
        }
        assert_eq!(f.pass("other", t + 30 * SEC), Some(0));
        assert_eq!(f.pass("lost", t + 60 * SEC), Some(59));
        assert_eq!(f.pass("lost", t + 61 * SEC), None);
    }

    #[test]
    fn filter_memory_is_bounded() {
        let t = Instant::now();
        let mut f = RepeatFilter::new(60 * SEC);
        for i in 0..10_000 {
            assert_eq!(f.pass(i, t), Some(0));
        }
        assert!(f.seen.len() <= RepeatFilter::<i32>::MAX_KEYS);
    }

    #[test]
    fn burst_fires_once_after_it_ends() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Debounce::new(ms(400));
        assert!(!d.take(t));
        for i in 0..10 {
            d.trigger(t + ms(i * 100));
            assert!(!d.take(t + ms(i * 100)));
        }
        assert!(!d.take(t + ms(1299)));
        assert!(d.take(t + ms(1300)));
        assert!(!d.take(t + ms(5000)));
    }

    #[test]
    fn backoff_grows_gives_up_and_forgives() {
        let mut t = Instant::now();
        let mut b = Backoff::default();
        let mut waits = Vec::new();
        while let Some(next) = b.failed(t) {
            waits.push((next - t).as_secs());
            t = next;
        }
        assert_eq!(waits, [1, 2, 5, 10, 30, 60, 60, 60]);
        // It worked for a while in between, so start over.
        assert_eq!(b.failed(t + 120 * SEC), Some(t + 121 * SEC));
    }

    #[test]
    fn date_matches_shadertoy() {
        let noon = Duration::from_millis(43_200_500);
        assert_eq!(shader_date(2026, 12, 25, noon), [2026.0, 11.0, 25.0, 43_200.5]);
        assert_eq!(shader_date(2027, 1, 1, Duration::ZERO), [2027.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_lost_device_is_tried_again_but_hangs_stop_early() {
        let t = Instant::now();
        let mut d = DeviceLoss::default();
        assert_eq!(d.lost(t, false), Recovery::RetryAt(t + SEC));
        assert_eq!(d.lost(t + 2 * SEC, true), Recovery::RetryAt(t + 4 * SEC));
        assert!(matches!(d.lost(t + 5 * SEC, true), Recovery::RetryAt(_)));
        assert_eq!(d.lost(t + 12 * SEC, true), Recovery::GiveUp);
        d.reset();
        assert_eq!(d.lost(t + 13 * SEC, true), Recovery::RetryAt(t + 14 * SEC));
        // Hangs far apart are not the same problem.
        assert!(matches!(d.lost(t + 1000 * SEC, true), Recovery::RetryAt(_)));
        assert!(matches!(d.lost(t + 2000 * SEC, true), Recovery::RetryAt(_)));
        assert!(matches!(d.lost(t + 3000 * SEC, true), Recovery::RetryAt(_)));
    }
}
