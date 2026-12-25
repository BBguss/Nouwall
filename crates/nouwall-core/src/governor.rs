//! Frame-time governor: when frames keep running late, lower the render scale
//! first and then the frame rate. After a quiet period it tries the previous
//! step again, and waits longer each time that turns out to be too much.

use std::time::Duration;

/// Length of one measuring window.
const WINDOW: Duration = Duration::from_secs(3);
/// Calm windows before the first attempt to step back up (30 seconds).
const CALM_WINDOWS: u32 = 10;
/// Upper limit when attempts keep failing (10 minutes).
const MAX_CALM_WINDOWS: u32 = 200;
/// A step up counts as failed when it is undone within this many windows.
const TRIAL_WINDOWS: u32 = 20;
/// Step up only when the next step is expected to use less of its budget than this.
const HEADROOM: f64 = 0.7;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quality {
    pub fps: u32,
    pub render_scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    RenderScale { from: f32, to: f32 },
    Fps { from: u32, to: u32 },
}

#[derive(Debug, Clone)]
pub struct Governor {
    /// What the settings and the tier ask for.
    limits: Quality,
    quality: Quality,
    elapsed: Duration,
    /// Time spent rendering in this window.
    busy: Duration,
    late: u32,
    frames: u32,
    /// Windows in a row with room for the next step up.
    calm: u32,
    calm_needed: u32,
    /// Windows since the last step up, while it is still on trial.
    trial: Option<u32>,
    pub min_scale: f32,
    pub min_fps: u32,
}

impl Governor {
    pub fn new(fps: u32, render_scale: f32) -> Self {
        let limits = Quality { fps: fps.max(1), render_scale };
        Self {
            limits,
            quality: limits,
            elapsed: Duration::ZERO,
            busy: Duration::ZERO,
            late: 0,
            frames: 0,
            calm: 0,
            calm_needed: CALM_WINDOWS,
            trial: None,
            min_scale: 0.5,
            min_fps: 15,
        }
    }

    pub fn quality(&self) -> Quality {
        self.quality
    }

    /// Set new upper limits. Unchanged limits keep the current (possibly
    /// lowered) quality; changed ones start over from the new limits.
    /// Returns true when the quality changed.
    pub fn set_limits(&mut self, fps: u32, render_scale: f32) -> bool {
        let limits = Quality { fps: fps.max(1), render_scale };
        if limits == self.limits {
            return false;
        }
        let before = self.quality;
        *self = Self { min_scale: self.min_scale, min_fps: self.min_fps, ..Self::new(fps, render_scale) };
        self.quality != before
    }

    /// Go back to the limits, for when automatic lowering is switched off.
    /// Returns true when the quality changed.
    pub fn reset(&mut self) -> bool {
        let before = self.quality;
        *self = Self { min_scale: self.min_scale, min_fps: self.min_fps, ..Self::new(self.limits.fps, self.limits.render_scale) };
        self.quality != before
    }

    pub fn frame_budget(&self) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(self.quality.fps))
    }

    /// Record how long rendering one frame took (CPU submit + GPU present).
    /// Returns a change when the last window had too many late frames, or when
    /// there has been room for more quality for a while.
    pub fn record(&mut self, frame_time: Duration) -> Option<Change> {
        let budget = self.frame_budget();
        self.frames += 1;
        if frame_time.as_secs_f64() > budget.as_secs_f64() * 1.5 {
            self.late += 1;
        }
        self.busy += frame_time;
        self.elapsed += budget.max(frame_time);
        if self.elapsed < WINDOW {
            return None;
        }
        let frames = f64::from(self.frames.max(1));
        let late_ratio = f64::from(self.late) / frames;
        let average = self.busy.as_secs_f64() / frames;
        self.elapsed = Duration::ZERO;
        self.busy = Duration::ZERO;
        self.late = 0;
        self.frames = 0;

        if late_ratio >= 0.5 {
            self.calm = 0;
            if self.trial.take().is_some() {
                self.calm_needed = (self.calm_needed * 2).min(MAX_CALM_WINDOWS);
            }
            return self.step_down();
        }
        if let Some(windows) = self.trial.as_mut() {
            *windows += 1;
            if *windows >= TRIAL_WINDOWS {
                self.trial = None;
                self.calm_needed = CALM_WINDOWS;
            }
        }
        match self.next_step_up() {
            Some((next, cost)) if average * cost < HEADROOM / f64::from(next.fps) => self.calm += 1,
            _ => self.calm = 0,
        }
        if self.calm < self.calm_needed {
            return None;
        }
        self.calm = 0;
        self.step_up()
    }

    fn step_down(&mut self) -> Option<Change> {
        let q = &mut self.quality;
        if q.render_scale > self.min_scale + f32::EPSILON {
            let from = q.render_scale;
            q.render_scale = (q.render_scale - 0.25).max(self.min_scale);
            return Some(Change::RenderScale { from, to: q.render_scale });
        }
        if q.fps > self.min_fps {
            let from = q.fps;
            q.fps = (q.fps / 2).max(self.min_fps);
            return Some(Change::Fps { from, to: q.fps });
        }
        None
    }

    /// The next step back towards the limits (frame rate first, the reverse of
    /// `step_down`) and how much more one frame is expected to cost there.
    fn next_step_up(&self) -> Option<(Quality, f64)> {
        let q = self.quality;
        if q.fps < self.limits.fps {
            return Some((Quality { fps: (q.fps * 2).min(self.limits.fps), ..q }, 1.0));
        }
        if q.render_scale + f32::EPSILON < self.limits.render_scale {
            let render_scale = (q.render_scale + 0.25).min(self.limits.render_scale);
            let ratio = f64::from(render_scale / q.render_scale);
            return Some((Quality { render_scale, ..q }, ratio * ratio));
        }
        None
    }

    fn step_up(&mut self) -> Option<Change> {
        let (next, _) = self.next_step_up()?;
        let from = std::mem::replace(&mut self.quality, next);
        self.trial = Some(0);
        Some(if next.fps != from.fps {
            Change::Fps { from: from.fps, to: next.fps }
        } else {
            Change::RenderScale { from: from.render_scale, to: next.render_scale }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(g: &mut Governor, ms: u64, n: usize) -> Vec<Change> {
        (0..n).filter_map(|_| g.record(Duration::from_millis(ms))).collect()
    }

    #[test]
    fn fast_frames_never_change() {
        let mut g = Governor::new(60, 1.0);
        assert!(run(&mut g, 5, 1000).is_empty());
    }

    #[test]
    fn slow_frames_drop_scale_then_fps() {
        let mut g = Governor::new(60, 1.0);
        let changes = run(&mut g, 50, 400);
        assert_eq!(changes[0], Change::RenderScale { from: 1.0, to: 0.75 });
        assert_eq!(changes[1], Change::RenderScale { from: 0.75, to: 0.5 });
        assert_eq!(changes[2], Change::Fps { from: 60, to: 30 });
        assert_eq!(g.quality(), Quality { fps: 15, render_scale: 0.5 });
    }

    /// Feed `secs` of frames whose cost depends on the current quality.
    fn run_for(g: &mut Governor, secs: u64, cost_ms: impl Fn(Quality) -> f64) -> Vec<Change> {
        let mut left = Duration::from_secs(secs);
        let mut changes = Vec::new();
        while left > Duration::ZERO {
            let took = Duration::from_secs_f64(cost_ms(g.quality()) / 1000.0);
            left = left.saturating_sub(g.frame_budget().max(took));
            changes.extend(g.record(took));
        }
        changes
    }

    #[test]
    fn quality_comes_back_after_a_quiet_period() {
        let mut g = Governor::new(60, 1.0);
        run(&mut g, 50, 400);
        assert_eq!(g.quality(), Quality { fps: 15, render_scale: 0.5 });
        assert!(run_for(&mut g, 25, |_| 2.0).is_empty(), "too early");
        run_for(&mut g, 135, |_| 2.0);
        assert_eq!(g.quality(), Quality { fps: 60, render_scale: 1.0 });
        assert!(run_for(&mut g, 600, |_| 2.0).is_empty(), "never above the limits");
    }

    #[test]
    fn does_not_step_up_without_headroom() {
        // Half scale takes 12 ms at 60 fps, the next step would take 27 ms.
        let mut g = Governor::new(60, 1.0);
        let cost = |q: Quality| 48.0 * f64::from(q.render_scale).powi(2);
        run_for(&mut g, 60, cost);
        assert_eq!(g.quality(), Quality { fps: 60, render_scale: 0.5 });
        assert!(run_for(&mut g, 3600, cost).is_empty());
    }

    #[test]
    fn failed_attempts_become_rare() {
        // Looks cheap at half scale but is far too slow above it.
        let mut g = Governor::new(60, 1.0);
        let cost = |q: Quality| if q.render_scale > 0.5 { 40.0 } else { 2.0 };
        run_for(&mut g, 60, cost);
        let first = run_for(&mut g, 600, cost).len();
        run_for(&mut g, 3600, cost);
        let later = run_for(&mut g, 3600, cost).len();
        assert!(first >= 4, "it keeps trying: {first}");
        assert!(later <= 12, "at most one attempt every ten minutes: {later}");
        run_for(&mut g, 900, |_| 2.0);
        assert_eq!(g.quality(), Quality { fps: 60, render_scale: 1.0 }, "and still recovers");
    }

    #[test]
    fn new_limits_start_over_but_equal_limits_keep_the_state() {
        let mut g = Governor::new(60, 1.0);
        run(&mut g, 50, 60);
        let lowered = g.quality();
        assert!(lowered.render_scale < 1.0);
        assert!(!g.set_limits(60, 1.0));
        assert_eq!(g.quality(), lowered);
        assert!(g.set_limits(30, 1.0));
        assert_eq!(g.quality(), Quality { fps: 30, render_scale: 1.0 });
        run(&mut g, 100, 60);
        assert!(g.quality().render_scale < 1.0);
        assert!(g.reset());
        assert_eq!(g.quality(), Quality { fps: 30, render_scale: 1.0 });
    }

    #[test]
    fn occasional_spikes_are_tolerated() {
        let mut g = Governor::new(30, 1.0);
        let changes: Vec<_> = (0..600)
            .filter_map(|i| g.record(Duration::from_millis(if i % 10 == 0 { 100 } else { 10 })))
            .collect();
        assert!(changes.is_empty());
    }
}
