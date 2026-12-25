//! Which wallpaper window shows on which monitor.

use crate::hardware::MonitorInfo;
use crate::window::Area;

/// A wallpaper window, in screen pixels.
#[derive(Debug, Clone, Copy)]
pub struct WallpaperWindow {
    pub area: Area,
    /// More than half see-through: what lies under it shows better.
    pub fading: bool,
}

/// Where a monitor begins inside a window that covers all of it.
fn place_in(window: Area, m: &MonitorInfo) -> Option<(u32, u32)> {
    let ends = m.x + m.width as i32 <= window.x + window.width && m.y + m.height as i32 <= window.y + window.height;
    let (x, y) = (u32::try_from(m.x - window.x).ok()?, u32::try_from(m.y - window.y).ok()?);
    ends.then_some((x, y))
}

/// The window that shows on a monitor, by its place in the list, and where the
/// monitor begins in it. The list goes from the top window to the lowest: while a
/// wallpaper changes, the old one lies above the new one.
pub fn shown_on(m: &MonitorInfo, windows: &[WallpaperWindow]) -> Option<(usize, (u32, u32))> {
    windows.iter().enumerate().filter(|(_, w)| !w.fading).find_map(|(i, w)| Some((i, place_in(w.area, m)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn window(x: i32, width: i32) -> WallpaperWindow {
        WallpaperWindow { area: Area { x, y: 0, width, height: 1080 }, fading: false }
    }

    fn monitors() -> [MonitorInfo; 2] {
        let first = MonitorInfo { x: 0, y: 0, width: 1920, height: 1080, ..MonitorInfo::placeholder() };
        [first.clone(), MonitorInfo { index: 1, x: -1920, ..first }]
    }

    #[test]
    fn each_monitor_has_its_window() {
        let [first, left] = monitors();
        let windows = [window(-1920, 1920), window(0, 1920)];
        assert_eq!(shown_on(&first, &windows), Some((1, (0, 0))));
        assert_eq!(shown_on(&left, &windows), Some((0, (0, 0))));
        assert_eq!(shown_on(&left, &windows[1..]), None);
    }

    #[test]
    fn one_window_can_cover_every_monitor() {
        let [first, left] = monitors();
        assert_eq!(shown_on(&first, &[window(-1920, 3840)]), Some((0, (1920, 0))));
        assert_eq!(shown_on(&left, &[window(-1920, 3840)]), Some((0, (0, 0))));
    }

    #[test]
    fn the_old_wallpaper_shows_until_it_fades() {
        let [first, _] = monitors();
        let (mut old, new) = (window(0, 1920), window(0, 1920));
        assert_eq!(shown_on(&first, &[old, new]), Some((0, (0, 0))));
        old.fading = true;
        assert_eq!(shown_on(&first, &[old, new]), Some((1, (0, 0))));
    }
}
