//! Playlists: an ordered or shuffled list of wallpapers that changes on a timer
//! or by hand. The same rotation logic drives image slideshows.

use std::collections::{HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::fade;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    #[default]
    Sequence,
    /// Random, but every item is shown once before any repeats.
    Shuffle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    /// Folder-safe id that assignments and schedule rules refer to.
    pub id: String,
    pub name: String,
    /// Library ids. An id that is no longer in the library is skipped.
    pub items: Vec<String>,
    pub order: Order,
    /// Minutes between changes; 0 = only change by hand.
    pub interval_minutes: u32,
    /// Seconds the cross-fade to the next wallpaper takes; 0 = none, at most 10.
    pub fade_seconds: f32,
}

impl Default for Playlist {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            items: Vec::new(),
            order: Order::Sequence,
            interval_minutes: 30,
            fade_seconds: fade::SECONDS,
        }
    }
}

impl Playlist {
    /// Items that can be shown: still in the library, each listed once.
    pub fn playable(&self, exists: &dyn Fn(&str) -> bool) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(self.items.len());
        for i in &self.items {
            if !out.contains(i) && exists(i) {
                out.push(i.clone());
            }
        }
        out
    }

    pub fn interval_secs(&self) -> u64 {
        u64::from(self.interval_minutes) * 60
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

const MAX_PAST: usize = 64;

/// Small deterministic generator (SplitMix64); quality is plenty for shuffling.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Rng(u64);

impl Rng {
    const MASK: u64 = u64::MAX >> 1;

    pub fn new(seed: u64) -> Self {
        // TOML integers are signed 64-bit, so keep the stored state below that.
        Self(seed & Self::MASK)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15) & Self::MASK;
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

/// Where a playlist currently is. Saved between runs, so a daily playlist keeps
/// its place and a shuffle does not start over at every login.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rotation {
    current: Option<String>,
    upcoming: VecDeque<String>,
    past: Vec<String>,
    /// Unix seconds of the last change.
    changed_at: u64,
    rng: Rng,
}

impl Rotation {
    pub fn new(seed: u64) -> Self {
        Self { rng: Rng::new(seed), ..Default::default() }
    }

    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// When the current item was chosen, in the caller's clock.
    pub fn changed_at(&self) -> u64 {
        self.changed_at
    }

    /// Bring the state in line with `items` (edited list, deleted wallpapers)
    /// and pick a first item when there is none.
    pub fn sync(&mut self, items: &[String], order: Order, now: u64) {
        if now < self.changed_at {
            // The clock was set back; do not freeze the playlist until it catches up.
            self.changed_at = now;
        }
        if items.is_empty() {
            self.current = None;
            self.upcoming.clear();
            self.past.clear();
            return;
        }
        let known: HashSet<&str> = items.iter().map(String::as_str).collect();
        self.past.retain(|p| known.contains(p.as_str()));
        match &self.current {
            Some(c) if known.contains(c.as_str()) => match order {
                Order::Sequence => self.follow_sequence(items),
                Order::Shuffle => {
                    self.upcoming.retain(|u| known.contains(u.as_str()));
                    // Items added since: somewhere in what is left of this round.
                    let seen: HashSet<&String> = self.upcoming.iter().chain(&self.past).chain(&self.current).collect();
                    let new: Vec<String> = items.iter().filter(|i| !seen.contains(i)).cloned().collect();
                    for item in new {
                        let at = self.rng.below(self.upcoming.len() + 1);
                        self.upcoming.insert(at, item);
                    }
                }
            },
            _ => {
                self.current = None;
                self.upcoming.clear();
                self.advance(items, order, now);
            }
        }
    }

    /// In sequence order the upcoming items always follow from the current one.
    fn follow_sequence(&mut self, items: &[String]) {
        let at = self.current.as_ref().and_then(|c| items.iter().position(|i| i == c));
        self.upcoming = items.iter().skip(at.map_or(0, |i| i + 1)).cloned().collect();
    }

    fn refill(&mut self, items: &[String], order: Order) {
        let mut seen = HashSet::new();
        let mut round: Vec<String> = items.iter().filter(|i| seen.insert(i.as_str())).cloned().collect();
        if order == Order::Shuffle {
            self.rng.shuffle(&mut round);
            // The last item of one round must not open the next one.
            if round.len() > 1 && round.first() == self.current.as_ref() {
                let other = 1 + self.rng.below(round.len() - 1);
                round.swap(0, other);
            }
        }
        self.upcoming = round.into();
    }

    fn advance(&mut self, items: &[String], order: Order, now: u64) {
        if self.upcoming.is_empty() {
            self.refill(items, order);
            // A new shuffle round: forget the old one, or added items would be missed.
            if order == Order::Shuffle {
                self.past.clear();
            }
        }
        if let Some(next) = self.upcoming.pop_front() {
            if let Some(old) = self.current.replace(next) {
                self.past.push(old);
                if self.past.len() > MAX_PAST.max(items.len()) {
                    self.past.remove(0);
                }
            }
        }
        self.changed_at = now;
    }

    fn back(&mut self, items: &[String], order: Order, now: u64) {
        let target = match order {
            Order::Sequence => {
                let at = self.current.as_ref().and_then(|c| items.iter().position(|i| i == c)).unwrap_or(0);
                items.get((at + items.len() - 1) % items.len()).cloned()
            }
            Order::Shuffle => self.past.pop(),
        };
        if let Some(t) = target {
            if let Some(old) = self.current.replace(t) {
                self.upcoming.push_front(old);
            }
            if order == Order::Sequence {
                self.follow_sequence(items);
            }
        }
        self.changed_at = now;
    }

    /// The item after the current one, so it can be prepared ahead of time.
    pub fn peek(&mut self, items: &[String], order: Order) -> Option<&str> {
        if self.upcoming.is_empty() && !items.is_empty() {
            self.refill(items, order);
        }
        self.upcoming.front().map(String::as_str)
    }

    /// Move by hand. Restarts the interval. Returns the item now current.
    pub fn step(&mut self, items: &[String], order: Order, step: Step, now: u64) -> Option<&str> {
        self.sync(items, order, now);
        if !items.is_empty() {
            match step {
                Step::Next => self.advance(items, order, now),
                Step::Previous => self.back(items, order, now),
            }
        }
        self.current()
    }

    /// Change to the next item when `interval_secs` have passed (0 = never).
    pub fn tick(&mut self, items: &[String], order: Order, interval_secs: u64, now: u64) -> Option<&str> {
        self.sync(items, order, now);
        if interval_secs > 0 && items.len() > 1 && now.saturating_sub(self.changed_at) >= interval_secs {
            self.advance(items, order, now);
        }
        self.current()
    }

    /// Jump to one item (the user picked it from the list).
    pub fn jump(&mut self, items: &[String], order: Order, item: &str, now: u64) {
        self.sync(items, order, now);
        if self.current.as_deref() == Some(item) || !items.iter().any(|i| i == item) {
            return;
        }
        if let Some(old) = self.current.replace(item.to_string()) {
            self.past.push(old);
        }
        self.upcoming.retain(|u| u != item);
        if order == Order::Sequence {
            self.follow_sequence(items);
        }
        self.changed_at = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn next(r: &mut Rotation, items: &[String], order: Order) -> String {
        r.step(items, order, Step::Next, 0).unwrap().to_string()
    }

    #[test]
    fn sequence_wraps_both_ways() {
        let items = list(&["a", "b", "c"]);
        let mut r = Rotation::new(1);
        assert_eq!(r.tick(&items, Order::Sequence, 60, 100), Some("a"));
        let seen: Vec<String> = (0..4).map(|_| next(&mut r, &items, Order::Sequence)).collect();
        assert_eq!(seen, ["b", "c", "a", "b"]);
        assert_eq!(r.step(&items, Order::Sequence, Step::Previous, 0), Some("a"));
        assert_eq!(r.step(&items, Order::Sequence, Step::Previous, 0), Some("c"));
        assert_eq!(next(&mut r, &items, Order::Sequence), "a");
    }

    #[test]
    fn shuffle_shows_everything_before_repeating() {
        let items = list(&["a", "b", "c", "d", "e", "f", "g"]);
        for seed in 0..200 {
            let mut r = Rotation::new(seed * 7919);
            let mut last = r.tick(&items, Order::Shuffle, 60, 0).unwrap().to_string();
            for round in 0..4 {
                let mut seen = BTreeSet::new();
                let n = if round == 0 { seen.insert(last.clone()); items.len() - 1 } else { items.len() };
                for _ in 0..n {
                    let now = next(&mut r, &items, Order::Shuffle);
                    assert_ne!(now, last, "seed {seed}: shown twice in a row");
                    assert!(seen.insert(now.clone()), "seed {seed}: {now} repeated within a round");
                    last = now;
                }
                assert_eq!(seen.len(), items.len());
            }
        }
    }

    #[test]
    fn shuffle_goes_back_through_what_was_shown() {
        let items = list(&["a", "b", "c", "d", "e"]);
        let mut r = Rotation::new(42);
        let first = r.tick(&items, Order::Shuffle, 0, 0).unwrap().to_string();
        let second = next(&mut r, &items, Order::Shuffle);
        let third = next(&mut r, &items, Order::Shuffle);
        assert_eq!(r.step(&items, Order::Shuffle, Step::Previous, 0), Some(second.as_str()));
        assert_eq!(r.step(&items, Order::Shuffle, Step::Previous, 0), Some(first.as_str()));
        // Nothing earlier: stay, then the same order again.
        assert_eq!(r.step(&items, Order::Shuffle, Step::Previous, 0), Some(first.as_str()));
        assert_eq!(next(&mut r, &items, Order::Shuffle), second);
        assert_eq!(next(&mut r, &items, Order::Shuffle), third);
    }

    #[test]
    fn timer_changes_only_when_due() {
        let items = list(&["a", "b"]);
        let mut r = Rotation::new(1);
        assert_eq!(r.tick(&items, Order::Sequence, 60, 1000), Some("a"));
        assert_eq!(r.tick(&items, Order::Sequence, 60, 1059), Some("a"));
        assert_eq!(r.tick(&items, Order::Sequence, 60, 1060), Some("b"));
        // A manual step restarts the interval.
        assert_eq!(r.step(&items, Order::Sequence, Step::Next, 1100), Some("a"));
        assert_eq!(r.tick(&items, Order::Sequence, 60, 1130), Some("a"));
        // Interval 0 never changes; a clock set back does not block it either.
        assert_eq!(r.tick(&items, Order::Sequence, 0, 99_999), Some("a"));
        assert_eq!(r.tick(&items, Order::Sequence, 60, 10), Some("a"));
        assert_eq!(r.tick(&items, Order::Sequence, 60, 70), Some("b"));
    }

    #[test]
    fn one_item_never_changes() {
        let items = list(&["a"]);
        let mut r = Rotation::new(1);
        for t in 0..5 {
            assert_eq!(r.tick(&items, Order::Shuffle, 1, t * 100), Some("a"));
        }
    }

    #[test]
    fn edits_keep_the_current_item() {
        let mut r = Rotation::new(5);
        let items = list(&["a", "b", "c"]);
        r.tick(&items, Order::Sequence, 0, 0);
        next(&mut r, &items, Order::Sequence);
        // Reordered with an addition: carry on after "b".
        let items = list(&["b", "d", "a"]);
        assert_eq!(r.tick(&items, Order::Sequence, 0, 0), Some("b"));
        assert_eq!(next(&mut r, &items, Order::Sequence), "d");
        // Current item removed: start with the first one.
        let items = list(&["x", "y"]);
        assert_eq!(r.tick(&items, Order::Sequence, 0, 0), Some("x"));
        assert_eq!(r.tick(&[], Order::Sequence, 0, 0), None);
    }

    #[test]
    fn added_items_join_the_running_shuffle_round() {
        let items = list(&["a", "b", "c", "d"]);
        let mut r = Rotation::new(9);
        r.tick(&items, Order::Shuffle, 0, 0);
        next(&mut r, &items, Order::Shuffle);
        let more = list(&["a", "b", "c", "d", "new"]);
        let rest: Vec<String> = (0..3).map(|_| next(&mut r, &more, Order::Shuffle)).collect();
        assert!(rest.contains(&"new".to_string()), "{rest:?}");
    }

    #[test]
    fn peek_tells_what_comes_next() {
        let items = list(&["a", "b", "c", "d"]);
        for order in [Order::Sequence, Order::Shuffle] {
            let mut r = Rotation::new(11);
            r.tick(&items, order, 0, 0);
            for i in 0..12 {
                let expected = r.peek(&items, order).unwrap().to_string();
                assert_ne!(Some(expected.as_str()), r.current(), "{order:?} {i}");
                assert_eq!(next(&mut r, &items, order), expected, "{order:?} {i}");
            }
        }
    }

    #[test]
    fn jump_keeps_history_and_round() {
        let items = list(&["a", "b", "c"]);
        let mut r = Rotation::new(3);
        r.tick(&items, Order::Sequence, 0, 0);
        r.jump(&items, Order::Sequence, "c", 5);
        assert_eq!(r.current(), Some("c"));
        assert_eq!(next(&mut r, &items, Order::Sequence), "a");
        r.jump(&items, Order::Sequence, "missing", 5);
        assert_eq!(r.current(), Some("a"));
    }

    #[test]
    fn state_survives_a_restart() {
        let items = list(&["a", "b", "c", "d"]);
        let mut r = Rotation::new(u64::MAX);
        r.tick(&items, Order::Shuffle, 0, 77);
        next(&mut r, &items, Order::Shuffle);
        let text = toml::to_string(&r).unwrap();
        let mut back: Rotation = toml::from_str(&text).unwrap();
        assert_eq!(back, r);
        assert_eq!(next(&mut back, &items, Order::Shuffle), next(&mut r, &items, Order::Shuffle));
    }
}
