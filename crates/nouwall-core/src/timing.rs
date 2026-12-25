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

    /// Like `failed`, for something that may come back at any time: goes on with the
    /// longest delay instead of giving up.
    pub fn keep_trying(&mut self, now: Instant) -> Instant {
        self.failed(now).unwrap_or_else(|| {
            let next = now + Duration::from_secs(Self::DELAYS[Self::DELAYS.len() - 1]);
            self.last = Some(next);
            next
        })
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

    /// Note a loss. `hang` means our own work was too much for the GPU, or a page
    /// broke its browser; anything else (driver update, sleep, another program)
    /// deserves more patience.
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

/// Decides when to look for the next frame of a video, so the app wakes up about
/// once per frame. The decoder has the clock; this only follows it.
#[derive(Debug)]
pub struct VideoPacer {
    /// Time between two frames in the file.
    period: Duration,
    rate: f64,
    last: Option<i64>,
    misses: u32,
}

impl VideoPacer {
    const MIN: Duration = Duration::from_micros(4_166);
    const MAX: Duration = Duration::from_secs(1);
    /// Look a little earlier each time to stay close to the moment a frame
    /// appears, and only this much later after coming too early.
    const EARLY: Duration = Duration::from_micros(500);
    const AGAIN: Duration = Duration::from_millis(2);
    /// The video is stuck: seeking, waiting for the disk, or still loading.
    const STUCK: Duration = Duration::from_millis(15);
    const STUCK_AFTER: u32 = 25;

    /// `fps` from the file's description, 0 when unknown.
    pub fn new(fps: u32) -> Self {
        let fps = if fps == 0 { 30 } else { fps.clamp(1, 240) };
        Self { period: Duration::from_secs(1) / fps, rate: 1.0, last: None, misses: 0 }
    }

    /// Time between two frames on the screen.
    pub fn period(&self) -> Duration {
        self.period.div_f64(self.rate).max(Self::MIN)
    }

    /// Playback speed, 1.0 = normal.
    pub fn set_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() { rate.clamp(0.05, 16.0) } else { 1.0 };
    }

    /// There was a new frame with this time stamp (100 ns units). Returns when to
    /// look for the next one.
    pub fn hit(&mut self, now: Instant, time: i64) -> Instant {
        // Negative when the video starts over.
        let step = self.last.and_then(|l| u64::try_from(time - l).ok()).map(|t| Duration::from_nanos(t.saturating_mul(100)));
        if let Some(step) = step.filter(|s| (Self::MIN..=Self::MAX).contains(s)) {
            // Frames may have been skipped unless we were already waiting.
            if step < self.period || (1..Self::STUCK_AFTER).contains(&self.misses) {
                self.period = step;
            }
        }
        self.last = Some(time);
        let early = if self.misses == 0 { Self::EARLY } else { Duration::ZERO };
        self.misses = 0;
        now + self.period() - early
    }

    /// There was no new frame. Returns when to look again.
    pub fn miss(&mut self, now: Instant) -> Instant {
        self.misses = self.misses.saturating_add(1);
        now + if self.misses < Self::STUCK_AFTER { Self::AGAIN } else { Self::STUCK }
    }
}

/// Time a wallpaper was visible: stands still during a pause.
#[derive(Debug)]
pub struct PlayClock {
    start: Instant,
    paused_at: Option<Instant>,
    lost: Duration,
}

impl PlayClock {
    pub fn new(now: Instant) -> Self {
        Self { start: now, paused_at: None, lost: Duration::ZERO }
    }

    pub fn set_paused(&mut self, now: Instant, paused: bool) {
        match (paused, self.paused_at) {
            (true, None) => self.paused_at = Some(now),
            (false, Some(at)) => {
                self.lost += now.saturating_duration_since(at);
                self.paused_at = None;
            }
            _ => {}
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        self.paused_at.unwrap_or(now).saturating_duration_since(self.start).saturating_sub(self.lost)
    }
}

/// `iTime` and `iFrame` of a shader. Shaders get the time in single precision, whose
/// steps grow until movement is no longer smooth. So the time starts over: after
/// a pause when it is late enough, where a jump is hard to see, and at last
/// without one.
#[derive(Debug)]
pub struct ShaderClock {
    clock: PlayClock,
    frame: i32,
}

impl ShaderClock {
    /// From here on a pause starts over. Steps are 1 ms at this time.
    const LATE: Duration = Duration::from_secs(4 * 3600);

    pub fn new(now: Instant) -> Self {
        Self { clock: PlayClock::new(now), frame: 0 }
    }

    /// Start over without a pause at about nine hours, where steps reach 2 ms.
    /// `sin(iTime * x)` has no jump there when `x` has at most two decimals.
    fn lap() -> Duration {
        Duration::from_secs_f64(5200.0 * std::f64::consts::TAU)
    }

    /// Count from `now`. A pause stays a pause.
    pub fn begin(&mut self, now: Instant) {
        let paused = self.is_paused();
        *self = Self::new(now);
        self.clock.set_paused(now, paused);
    }

    pub fn set_paused(&mut self, now: Instant, paused: bool) {
        self.clock.set_paused(now, paused);
        if !paused && self.clock.elapsed(now) >= Self::LATE {
            self.begin(now);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.clock.is_paused()
    }

    /// Frames since the start.
    pub fn frames(&self) -> i32 {
        self.frame
    }

    /// Time and number of the frame drawn now.
    pub fn next_frame(&mut self, now: Instant) -> (f32, i32) {
        let lap = Self::lap();
        while self.clock.elapsed(now) >= lap {
            self.clock.lost += lap;
            self.frame = 0;
        }
        let frame = self.frame;
        self.frame = frame.wrapping_add(1);
        (self.clock.elapsed(now).as_secs_f32(), frame)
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
    fn shader_time_stays_fine_for_days() {
        let t = Instant::now();
        let mut c = ShaderClock::new(t);
        let frame = Duration::from_micros(6944);
        for hour in 0..100 {
            let now = t + hour * 3600 * SEC;
            let ((a, _), (b, _)) = (c.next_frame(now), c.next_frame(now + frame));
            assert!((0.0..32768.0).contains(&a), "{a} after {hour} h");
            assert!((b - a - 0.006944).abs() < 0.002, "a step of {} after {hour} h", b - a);
        }
    }

    #[test]
    fn shader_time_goes_over_the_wrap_without_a_jump_in_sines() {
        let t = Instant::now();
        let end = t + ShaderClock::lap();
        for speed in [0.01, 0.35, 1.0, 2.0, 7.25] {
            let mut c = ShaderClock::new(t);
            let (before, one) = c.next_frame(end - Duration::from_millis(1));
            let (after, two) = c.next_frame(end + Duration::from_millis(1));
            assert!(before > 32_000.0 && after < 0.01, "{before} {after}");
            assert_eq!((one, two, c.next_frame(end + SEC).1), (0, 0, 1), "frames are counted from the start again");
            let wave = |time: f32| (f64::from(time) * speed).sin();
            assert!((wave(before) - wave(after)).abs() < 0.04, "a jump at speed {speed}");
        }
    }

    #[test]
    fn a_late_pause_starts_the_shader_over() {
        let t = Instant::now();
        let mut c = ShaderClock::new(t);
        c.next_frame(t);
        c.set_paused(t + 100 * SEC, true);
        c.set_paused(t + 200 * SEC, false);
        assert_eq!(c.next_frame(t + 201 * SEC), (101.0, 1), "an early one goes on");
        let late = t + 5 * 3600 * SEC;
        c.set_paused(late, true);
        assert_eq!(c.frames(), 2, "nothing changes during the pause");
        c.set_paused(late + 9 * SEC, false);
        assert_eq!(c.next_frame(late + 10 * SEC), (1.0, 0));
        c.set_paused(late + 20 * SEC, true);
        c.begin(late + 30 * SEC);
        assert!(c.is_paused());
        assert_eq!(c.next_frame(late + 40 * SEC), (0.0, 0));
    }

    #[test]
    fn the_play_clock_stands_still_during_a_pause() {
        let t = Instant::now();
        let mut c = PlayClock::new(t);
        assert_eq!(c.elapsed(t + 5 * SEC), 5 * SEC);
        c.set_paused(t + 5 * SEC, true);
        c.set_paused(t + 8 * SEC, true);
        assert!(c.is_paused());
        assert_eq!(c.elapsed(t + 60 * SEC), 5 * SEC);
        c.set_paused(t + 60 * SEC, false);
        c.set_paused(t + 61 * SEC, false);
        assert_eq!(c.elapsed(t + 62 * SEC), 7 * SEC);
    }

    /// Follow a video for some seconds. Returns looks per frame, frames missed
    /// and the longest delay after a frame appeared.
    fn play(pacer: &mut VideoPacer, period: Duration, rate: f64) -> (f64, u64, Duration) {
        let start = Instant::now();
        let shown = period.div_f64(rate);
        let (mut now, mut looks, mut last, mut skipped, mut late) = (start + SEC / 7, 0u32, None, 0, Duration::ZERO);
        let (mut frames, end) = (0u32, start + 20 * SEC);
        while now < end {
            let i = ((now - start).as_nanos() / shown.as_nanos()) as u64;
            looks += 1;
            now = if last == Some(i) {
                pacer.miss(now)
            } else {
                // Give it two seconds to find the rhythm.
                if now > start + 2 * SEC {
                    skipped += i - last.unwrap_or(i) - 1;
                    late = late.max(now - start - shown * i as u32);
                }
                frames += 1;
                last = Some(i);
                pacer.hit(now, (period.as_nanos() as u64 * i / 100) as i64)
            };
        }
        (f64::from(looks) / f64::from(frames), skipped, late)
    }

    #[test]
    fn video_is_checked_about_once_per_frame() {
        // Described and real frame rate, playback speed.
        for (described, real, rate) in [(30, 30.0, 1.0), (30, 29.97, 1.0), (24, 23.976, 1.0), (0, 25.0, 1.0), (0, 60.0, 1.0), (60, 60.0, 1.0), (30, 24.0, 1.0), (24, 30.0, 1.0), (30, 30.0, 2.0), (30, 30.0, 0.5)] {
            let mut p = VideoPacer::new(described);
            p.set_rate(rate);
            let (looks, skipped, late) = play(&mut p, Duration::from_secs_f64(1.0 / real), rate);
            assert!(looks < 1.6, "{real} fps at {rate}: {looks} looks per frame");
            assert_eq!(skipped, 0, "{real} fps at {rate}");
            assert!(late <= Duration::from_micros(2_600), "{real} fps at {rate}: {late:?} late");
        }
    }

    #[test]
    fn a_stuck_video_is_checked_less_often() {
        let t = Instant::now();
        let mut p = VideoPacer::new(30);
        p.hit(t, 0);
        assert_eq!(p.miss(t), t + Duration::from_millis(2));
        for _ in 0..40 {
            p.miss(t);
        }
        assert_eq!(p.miss(t), t + Duration::from_millis(15));
        // A gap or a new start says nothing about the frame rate.
        for time in [90_000_000, 0] {
            assert_eq!(p.hit(t, time).duration_since(t).as_millis() / 2, 16);
            p.miss(t);
        }
        p.set_rate(f64::NAN);
        assert_eq!(p.rate, 1.0);
    }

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
    fn backoff_can_go_on_for_ever() {
        let mut t = Instant::now();
        let mut b = Backoff::default();
        for i in 0..100 {
            let next = b.keep_trying(t);
            assert!(next > t && (i < 5 || next == t + 60 * SEC), "attempt {i}");
            t = next;
        }
        assert_eq!(b.keep_trying(t + 120 * SEC), t + 121 * SEC);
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
