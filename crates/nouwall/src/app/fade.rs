//! Changing a wallpaper without a black flash. The new one starts in its own
//! window below the old one, which stays until there is a picture and then fades.

use nouwall_core::fade::Change;

use super::*;

/// How often to look whether the new wallpaper has a picture.
const WAIT: Duration = Duration::from_millis(30);
const FADE_STEP: Duration = Duration::from_micros(16_667);

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// A wallpaper on its way out, above the new one.
pub(super) struct Leaving {
    // Goes before its window, which its swap chain needs.
    renderer: Box<dyn Renderer>,
    window: Window,
    next: Option<Instant>,
    wallpaper: Option<String>,
    change: Change,
    check: Instant,
    see_through: bool,
}

impl Host {
    /// Go on in a new window. With `overlap` what is on the screen stays above it
    /// until the new wallpaper has a picture, and then fades for `total`.
    pub(super) fn change_window(&mut self, hwnd: HWND, overlap: bool, total: Duration) {
        let now = Instant::now();
        let window = Window(std::mem::replace(&mut self.hwnd, hwnd));
        let (renderer, next, wallpaper) = (self.renderer.take(), self.next.take(), self.wallpaper.take());
        if let Some(renderer) = renderer.filter(|r| overlap && r.ready()) {
            self.leaving = Some(Leaving { renderer, window, next, wallpaper, change: Change::new(now, total), check: now, see_through: false });
        } else if !overlap {
            self.leaving = None;
        }
        // One that never had a picture is gone now; what was above it stays.
        if let Some(l) = &mut self.leaving {
            l.change = Change::new(now, total);
            desktop::place_below(hwnd, l.window.0);
        }
    }

    /// Give up the new version of a wallpaper and keep the one that still shows.
    /// Returns its id.
    pub(super) fn go_back(&mut self) -> Option<String> {
        let l = self.leaving.take_if(|l| l.wallpaper == self.wallpaper && !l.change.has_started())?;
        let mut window = l.window;
        std::mem::swap(&mut self.hwnd, &mut window.0);
        self.renderer = Some(l.renderer);
        self.next = Some(Instant::now());
        self.wallpaper.clone()
    }

    /// End a change at once.
    pub(super) fn finish_change(&mut self) {
        let Some(l) = self.leaving.take() else { return };
        // The windows share one picture inside the desktop, and what was covered
        // is not in it yet: first cover the old one, then remove it.
        desktop::place_below(l.window.0, self.hwnd);
        if let Some(r) = &self.renderer {
            r.show_again();
        }
    }

    /// Let the wallpaper that leaves go on: its frames, and how much of it shows.
    pub(super) fn fade(&mut self, now: Instant) {
        let Some(l) = &mut self.leaving else { return };
        if l.next.is_some_and(|t| t <= now) {
            l.next = l.renderer.frame(now);
        }
        if l.check > now {
            return;
        }
        let ready = self.renderer.as_ref().is_some_and(|r| r.ready());
        let Some(share) = l.change.share(now, ready) else {
            l.check = now + WAIT;
            return;
        };
        l.check = now + FADE_STEP;
        let first = !std::mem::replace(&mut l.see_through, true);
        if share >= 1.0 || !l.show(1.0 - share, first) {
            self.finish_change();
        } else if let Some(r) = self.renderer.as_ref().filter(|_| first) {
            // Nothing covers it any more.
            r.show_again();
        }
    }
}

impl Leaving {
    /// False when it cannot be see-through. Web pages draw past their window.
    fn show(&mut self, opacity: f32, first: bool) -> bool {
        if self.renderer.kind() == Some(Kind::Web) {
            return false;
        }
        if first {
            desktop::begin_fade(self.window.0);
            self.renderer.show_again();
        }
        desktop::set_opacity(self.window.0, opacity).inspect_err(|e| log::warn!("no fade: {e}")).is_ok()
    }

    pub(super) fn deadline(&self) -> Instant {
        self.next.map_or(self.check, |n| n.min(self.check))
    }
}
