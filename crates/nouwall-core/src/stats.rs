//! What the engine measures about itself, for `nouwallctl status --json`.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The engine process. Web pages run in processes of WebView2 that are not in here.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Stats {
    /// How often the engine loop woke up, over the last few seconds.
    pub wakeups_per_second: f32,
    /// Processor time, in percent of the whole computer, over the last few seconds.
    pub cpu_percent: f32,
    /// Pictures that went from main memory to the graphics card since the start.
    /// Shaders and videos do not need any.
    pub cpu_copies: u64,
    /// Graphics memory in use, and how much Windows grants right now, in bytes.
    pub video_memory: u64,
    pub video_memory_budget: u64,
    /// Processor time since the start, over all cores. Two readings give the load.
    pub cpu_ms: u64,
    pub private_bytes: u64,
    pub handles: u32,
    pub gdi_objects: u32,
    pub user_objects: u32,
    /// One per monitor whose wallpaper draws frames itself; not web pages.
    pub frames: Vec<FrameStats>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct FrameStats {
    pub monitor: usize,
    /// Pixels that are drawn; Windows stretches them to the monitor.
    pub width: u32,
    pub height: u32,
    /// Frames per second lately, and how many there should be. 0 while the
    /// wallpaper is paused or has nothing that moves.
    pub fps: f32,
    pub target_fps: f32,
    /// Frames and late frames since the wallpaper started.
    pub frames: u64,
    pub late: u64,
    /// Time between two frames, over the latest 300: on average, and the times
    /// that 95 and 99 of 100 frames stay within.
    pub average_ms: f32,
    pub p95_ms: f32,
    pub p99_ms: f32,
    /// What one frame costs the app thread or the graphics card, whichever is more.
    pub work_ms: f32,
}

impl FrameStats {
    /// Whether the frame-time governor draws less than `fps` frames or pixels
    /// than `width` asks for.
    pub fn lowered(&self, fps: u32, width: f32) -> bool {
        self.target_fps > 0.0 && (self.target_fps < fps as f32 * 0.95 || (self.width as f32) < width * 0.95)
    }
}

/// Follows the frames of one wallpaper.
#[derive(Debug, Default)]
pub struct FrameMeter {
    frames: u64,
    late: u64,
    last: Option<Instant>,
    expected: Duration,
    /// Between frames and per frame, latest last.
    gaps: VecDeque<Duration>,
    work: VecDeque<Duration>,
}

fn keep(list: &mut VecDeque<Duration>, value: Duration) {
    if list.len() == FrameMeter::KEEP {
        list.pop_front();
    }
    list.push_back(value);
}

fn average_ms(list: &VecDeque<Duration>) -> f32 {
    list.iter().sum::<Duration>().as_secs_f32() * 1000.0 / list.len().max(1) as f32
}

impl FrameMeter {
    /// Five seconds at 60 fps.
    const KEEP: usize = 300;
    const STUCK: Duration = Duration::from_secs(2);

    /// A frame was drawn. It is late when the time since the one before is more
    /// than half a frame over `expected`.
    pub fn frame(&mut self, now: Instant, expected: Duration) {
        self.frames += 1;
        self.expected = expected;
        if let Some(last) = self.last.replace(now) {
            let gap = now.saturating_duration_since(last);
            self.late += u64::from(gap > expected.mul_f32(1.5));
            keep(&mut self.gaps, gap);
        }
    }

    /// The wallpaper stands still on purpose; the time until the next frame says
    /// nothing.
    pub fn rest(&mut self) {
        self.last = None;
    }

    pub fn work(&mut self, took: Duration) {
        keep(&mut self.work, took);
    }

    /// Frames since the start.
    pub fn count(&self) -> u64 {
        self.frames
    }

    pub fn stats(&self, monitor: usize, (width, height): (u32, u32), now: Instant) -> FrameStats {
        let mut sorted: Vec<Duration> = self.gaps.iter().copied().collect();
        sorted.sort_unstable();
        // The smallest value that at least this share of all is not above.
        let within = |percent: usize| {
            let at = (sorted.len() * percent).div_ceil(100).saturating_sub(1);
            sorted.get(at).map_or(0.0, |d| d.as_secs_f32() * 1000.0)
        };
        let average = average_ms(&self.gaps);
        // A video that got stuck must not keep the rate it had.
        let moving = average > 0.0 && self.last.is_some_and(|t| now.saturating_duration_since(t) < Self::STUCK);
        FrameStats {
            monitor,
            width,
            height,
            fps: if moving { 1000.0 / average } else { 0.0 },
            target_fps: if moving { 1.0 / self.expected.as_secs_f32().max(0.001) } else { 0.0 },
            frames: self.frames,
            late: self.late,
            average_ms: average,
            p95_ms: within(95),
            p99_ms: within(99),
            work_ms: average_ms(&self.work),
        }
    }
}

/// Counts events and tells how many there were per second lately.
#[derive(Debug)]
pub struct Rate {
    since: Instant,
    count: u32,
    previous: f32,
}

impl Rate {
    const WINDOW: Duration = Duration::from_secs(5);

    pub fn new(now: Instant) -> Self {
        Self { since: now, count: 0, previous: 0.0 }
    }

    fn current(&self, now: Instant) -> f32 {
        self.count as f32 / now.saturating_duration_since(self.since).as_secs_f32().max(0.001)
    }

    pub fn hit(&mut self, now: Instant) {
        if now.saturating_duration_since(self.since) >= Self::WINDOW {
            *self = Self { since: now, count: 0, previous: self.current(now) };
        }
        self.count += 1;
    }

    pub fn per_second(&self, now: Instant) -> f32 {
        // A window that just began would be a poor sample.
        if now.saturating_duration_since(self.since) >= Self::WINDOW {
            self.current(now)
        } else {
            self.previous
        }
    }
}

/// Processor time of the process as a share of what the computer has.
#[derive(Debug, Default)]
pub struct CpuLoad {
    last: Option<(Instant, Duration)>,
    percent: f32,
}

impl CpuLoad {
    /// `used` is the processor time since the start of the process.
    pub fn sample(&mut self, now: Instant, used: Duration, processors: usize) {
        if let Some((then, before)) = self.last.replace((now, used)) {
            let available = now.saturating_duration_since(then).as_secs_f32() * processors.max(1) as f32;
            self.percent = used.saturating_sub(before).as_secs_f32() / available.max(0.001) * 100.0;
        }
    }

    pub fn percent(&self) -> f32 {
        self.percent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn frames_late_and_percentile() {
        let (mut m, mut t) = (FrameMeter::default(), Instant::now());
        m.frame(t, 16 * MS);
        for i in 1..=100 {
            // Every tenth frame takes two turns.
            t += if i % 10 == 0 { 32 * MS } else { 16 * MS };
            m.frame(t, 16 * MS);
            m.work(4 * MS);
        }
        let s = m.stats(1, (1280, 720), t);
        assert_eq!((s.monitor, s.width, s.height, s.frames, s.late), (1, 1280, 720, 101, 10));
        assert!((s.average_ms - 17.6).abs() < 0.01 && (s.p95_ms - 32.0).abs() < 0.01 && (s.p99_ms - 32.0).abs() < 0.01, "{s:?}");
        assert!((s.fps - 1000.0 / 17.6).abs() < 0.01 && (s.target_fps - 62.5).abs() < 0.01, "{s:?}");
        assert!((s.work_ms - 4.0).abs() < 0.01);
        // No frame for a while: stuck, not running at the old rate.
        let s = m.stats(1, (1280, 720), t + 3000 * MS);
        assert_eq!((s.fps, s.target_fps, s.frames), (0.0, 0.0, 101));
    }

    #[test]
    fn a_lowered_quality_shows() {
        let f = FrameStats { width: 1280, height: 720, target_fps: 59.9, ..Default::default() };
        assert!(!f.lowered(60, 1280.0));
        assert!(f.lowered(60, 1920.0) && f.lowered(120, 1280.0));
        assert!(!FrameStats { target_fps: 0.0, ..f }.lowered(60, 1920.0), "paused");
    }

    #[test]
    fn a_pause_is_not_a_late_frame() {
        let (mut m, t) = (FrameMeter::default(), Instant::now());
        m.frame(t, 16 * MS);
        m.rest();
        m.frame(t + 90_000 * MS, 16 * MS);
        m.frame(t + 90_016 * MS, 16 * MS);
        let s = m.stats(0, (0, 0), t + 90_020 * MS);
        assert_eq!((s.frames, s.late), (3, 0));
        assert!((s.p95_ms - 16.0).abs() < 0.01 && s.fps > 62.0);
        m.rest();
        assert_eq!(m.stats(0, (0, 0), t + 90_020 * MS).fps, 0.0);
        assert_eq!(FrameMeter::default().stats(0, (0, 0), t), FrameStats::default());
    }

    #[test]
    fn only_the_latest_frames_count_for_the_times() {
        let (mut m, mut t) = (FrameMeter::default(), Instant::now());
        for i in 0..1000 {
            t += if i < 600 { 100 * MS } else { 10 * MS };
            m.frame(t, 10 * MS);
        }
        assert_eq!(m.gaps.len(), FrameMeter::KEEP);
        assert!((m.stats(0, (0, 0), t).average_ms - 10.0).abs() < 0.01);
    }

    #[test]
    fn processor_time_is_a_share_of_all_processors() {
        let (mut load, t) = (CpuLoad::default(), Instant::now());
        load.sample(t, 700 * MS, 8);
        assert_eq!(load.percent(), 0.0, "one sample says nothing");
        load.sample(t + 5000 * MS, 1100 * MS, 8);
        assert!((load.percent() - 1.0).abs() < 0.001, "{}", load.percent());
        load.sample(t + 10_000 * MS, 1100 * MS, 8);
        assert_eq!(load.percent(), 0.0);
    }

    #[test]
    fn rate_follows_the_last_window() {
        let t = Instant::now();
        let mut r = Rate::new(t);
        // 60 per second for 5 seconds, then one per second.
        (0..300).for_each(|i| r.hit(t + i * 1000 * MS / 60));
        assert_eq!(r.per_second(t + 4900 * MS), 0.0, "nothing to tell yet");
        (0..6).for_each(|i| r.hit(t + (5000 + i * 1000) * MS));
        assert!((r.per_second(t + 10_000 * MS) - 1.0).abs() < 0.3, "{}", r.per_second(t + 10_000 * MS));
        // Asleep since then: the rate goes down by itself.
        assert!(r.per_second(t + 70_000 * MS) < 0.1);
    }
}
