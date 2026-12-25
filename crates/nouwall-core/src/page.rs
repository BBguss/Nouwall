//! What a web wallpaper does while it is paused: the page goes to sleep behind a
//! picture of itself, and the picture stays a moment after the page wakes up, so
//! there is no flash.

use std::time::{Duration, Instant};

/// A page needs a moment after loading before it looks like something.
const SETTLE: Duration = Duration::from_secs(1);
/// Do not wait longer than this for a page that never finishes loading.
const LOAD_LIMIT: Duration = Duration::from_secs(15);
const CAPTURE_LIMIT: Duration = Duration::from_secs(2);
const LOAD_POLL: Duration = Duration::from_millis(250);
const CAPTURE_POLL: Duration = Duration::from_millis(20);
/// How long the picture covers a page that just woke up.
const COVER: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Awake,
    Capturing { until: Instant },
    /// `covered` by a picture, or nobody could see the page anyway.
    Asleep { covered: bool },
    /// There is no picture, so the page stays visible.
    Stuck,
    Waking { until: Instant },
}

/// What the renderer has to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing. Ask again at this time, or after the next change.
    Wait(Option<Instant>),
    /// Stop the media of the page and start taking a picture.
    Capture,
    /// Put the page to sleep, behind the picture if there is one.
    Sleep { covered: bool },
    /// Let the page go on, behind the picture if there is one.
    Wake,
    /// Take the picture away.
    Uncover,
}

/// How far the picture is that `Step::Capture` asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    Running,
    Done,
    Failed,
}

#[derive(Debug)]
pub struct Page {
    stage: Stage,
    paused: bool,
    hidden: bool,
    created: Instant,
    loaded: Option<Instant>,
}

impl Page {
    pub fn new(now: Instant) -> Self {
        Self { stage: Stage::Awake, paused: false, hidden: false, created: now, loaded: None }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Nobody can see the wallpaper: it is covered, or the screen is locked or off.
    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    /// The page finished loading. Only the first time counts.
    pub fn loaded(&mut self, now: Instant) {
        self.loaded.get_or_insert(now);
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded.is_some()
    }

    /// It had enough time to load, but did not.
    pub fn is_overdue(&self, now: Instant) -> bool {
        !self.is_loaded() && now >= self.created + LOAD_LIMIT
    }

    pub fn is_asleep(&self) -> bool {
        matches!(self.stage, Stage::Asleep { .. })
    }

    /// The picture cannot be shown after all.
    pub fn failed(&mut self) {
        self.stage = Stage::Stuck;
    }

    /// Try again to take a picture if that failed before.
    pub fn retry(&mut self) {
        if self.stage == Stage::Stuck {
            self.stage = Stage::Awake;
        }
    }

    /// The next thing to do. Call again until it says `Wait`.
    pub fn step(&mut self, now: Instant, capture: Capture) -> Step {
        let ready = self.loaded.map_or(self.created + LOAD_LIMIT, |t| t + SETTLE);
        let (stage, step) = match (self.stage, self.paused) {
            (Stage::Awake | Stage::Waking { .. }, true) if now >= ready => {
                (Stage::Capturing { until: now + CAPTURE_LIMIT }, Step::Capture)
            }
            (s @ (Stage::Awake | Stage::Waking { .. }), true) => (s, Step::Wait(Some(now + LOAD_POLL))),
            (Stage::Capturing { until }, true) => match capture {
                Capture::Done => (Stage::Asleep { covered: true }, Step::Sleep { covered: true }),
                Capture::Running if now < until => (Stage::Capturing { until }, Step::Wait(Some(now + CAPTURE_POLL))),
                Capture::Running | Capture::Failed => {
                    self.stage = Stage::Stuck;
                    return self.step(now, capture);
                }
            },
            (Stage::Stuck, true) if self.hidden => (Stage::Asleep { covered: false }, Step::Sleep { covered: false }),
            (Stage::Asleep { covered: false }, true) if !self.hidden => (Stage::Waking { until: now + COVER }, Step::Wake),
            (Stage::Capturing { .. } | Stage::Asleep { .. } | Stage::Stuck, false) => (Stage::Waking { until: now + COVER }, Step::Wake),
            (Stage::Waking { until }, false) if now < until => (Stage::Waking { until }, Step::Wait(Some(until))),
            (Stage::Waking { .. }, false) => (Stage::Awake, Step::Uncover),
            (s, _) => (s, Step::Wait(None)),
        };
        self.stage = stage;
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// A page that is loaded and running.
    fn running() -> (Page, Instant) {
        let t = Instant::now();
        let mut p = Page::new(t);
        assert_eq!(p.step(t, Capture::Running), Step::Wait(None));
        p.loaded(t);
        (p, t + SETTLE)
    }

    #[test]
    fn sleeps_behind_its_picture_and_wakes_under_it() {
        let (mut p, t) = running();
        p.set_paused(true);
        assert_eq!(p.step(t, Capture::Running), Step::Capture);
        assert_eq!(p.step(t, Capture::Running), Step::Wait(Some(t + 20 * MS)));
        assert_eq!(p.step(t + 60 * MS, Capture::Done), Step::Sleep { covered: true });
        assert!(p.is_asleep());
        assert_eq!(p.step(t + 60 * MS, Capture::Done), Step::Wait(None));
        p.set_paused(false);
        let t = t + 10_000 * MS;
        assert_eq!(p.step(t, Capture::Done), Step::Wake);
        assert_eq!(p.step(t, Capture::Done), Step::Wait(Some(t + COVER)));
        assert_eq!(p.step(t + COVER, Capture::Done), Step::Uncover);
        assert_eq!(p.step(t + COVER, Capture::Done), Step::Wait(None));
    }

    #[test]
    fn a_page_that_starts_paused_loads_first() {
        let t = Instant::now();
        let mut p = Page::new(t);
        p.set_paused(true);
        assert_eq!(p.step(t, Capture::Running), Step::Wait(Some(t + LOAD_POLL)));
        p.loaded(t + 3000 * MS);
        // Later pages (a redirect, a reload) do not start this over.
        p.loaded(t + 3900 * MS);
        assert_eq!(p.step(t + 3900 * MS, Capture::Running), Step::Wait(Some(t + 4150 * MS)));
        assert_eq!(p.step(t + 4000 * MS, Capture::Running), Step::Capture);
        let mut never = Page::new(t);
        never.set_paused(true);
        assert_eq!(never.step(t + LOAD_LIMIT, Capture::Running), Step::Capture);
    }

    #[test]
    fn a_page_without_a_network_is_not_waited_for_forever() {
        let t = Instant::now();
        let mut p = Page::new(t);
        assert!(!p.is_overdue(t) && !p.is_overdue(t + LOAD_LIMIT - MS));
        assert!(p.is_overdue(t + LOAD_LIMIT));
        p.loaded(t + LOAD_LIMIT + MS);
        assert!(!p.is_overdue(t + 2 * LOAD_LIMIT));
    }

    #[test]
    fn without_a_picture_the_page_stays_visible() {
        for (after, capture) in [(CAPTURE_LIMIT, Capture::Running), (MS, Capture::Failed)] {
            let (mut p, t) = running();
            p.set_paused(true);
            assert_eq!(p.step(t, Capture::Running), Step::Capture);
            assert_eq!(p.step(t + after, capture), Step::Wait(None));
            assert!(!p.is_asleep());
            p.retry();
            assert_eq!(p.step(t + 5000 * MS, Capture::Running), Step::Capture);
            p.failed();
            p.set_paused(false);
            assert_eq!(p.step(t + 5000 * MS, Capture::Running), Step::Wake);
        }
    }

    #[test]
    fn a_page_nobody_sees_sleeps_without_a_picture() {
        let (mut p, t) = running();
        p.set_hidden(true);
        p.set_paused(true);
        assert_eq!(p.step(t, Capture::Running), Step::Capture);
        assert_eq!(p.step(t + CAPTURE_LIMIT, Capture::Running), Step::Sleep { covered: false });
        assert!(p.is_asleep());
        assert_eq!(p.step(t + CAPTURE_LIMIT, Capture::Failed), Step::Wait(None));
        // Unlocked, but still paused: the page has to be there to be seen.
        p.set_hidden(false);
        let t = t + 5000 * MS;
        assert_eq!(p.step(t, Capture::Failed), Step::Wake);
        assert_eq!(p.step(t, Capture::Failed), Step::Capture);
        assert_eq!(p.step(t, Capture::Failed), Step::Wait(None));
        assert!(!p.is_asleep());
        p.set_hidden(true);
        assert_eq!(p.step(t, Capture::Failed), Step::Sleep { covered: false });
        // A picture stays good whatever happens in front of it.
        let (mut p, t) = running();
        p.set_paused(true);
        p.step(t, Capture::Running);
        assert_eq!(p.step(t, Capture::Done), Step::Sleep { covered: true });
        p.set_hidden(true);
        assert_eq!(p.step(t, Capture::Done), Step::Wait(None));
        p.set_hidden(false);
        assert_eq!(p.step(t, Capture::Done), Step::Wait(None));
    }

    #[test]
    fn quick_changes_end_in_the_right_state() {
        let (mut p, t) = running();
        p.set_paused(true);
        assert_eq!(p.step(t, Capture::Running), Step::Capture);
        p.set_paused(false);
        assert_eq!(p.step(t + MS, Capture::Running), Step::Wake);
        // Paused again while the old picture is still up.
        p.set_paused(true);
        assert_eq!(p.step(t + 2 * MS, Capture::Running), Step::Capture);
        assert_eq!(p.step(t + 3 * MS, Capture::Done), Step::Sleep { covered: true });
        p.set_paused(true);
        p.retry();
        assert_eq!(p.step(t + 4 * MS, Capture::Done), Step::Wait(None));
    }
}
