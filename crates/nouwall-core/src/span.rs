//! One wallpaper stretched across all monitors: the engine then uses a single
//! host window that covers every monitor instead of one window per monitor.

use crate::hardware::MonitorInfo;
use crate::pause::Coverage;

/// Smallest rectangle around all monitors, described as if it were one monitor.
/// `None` with fewer than two monitors, where spanning means nothing.
pub fn canvas(monitors: &[MonitorInfo]) -> Option<MonitorInfo> {
    if monitors.len() < 2 {
        return None;
    }
    let left = monitors.iter().map(|m| m.x).min()?;
    let top = monitors.iter().map(|m| m.y).min()?;
    let right = monitors.iter().map(|m| m.x + m.width as i32).max()?;
    let bottom = monitors.iter().map(|m| m.y + m.height as i32).max()?;
    let first = monitors.iter().find(|m| m.primary).unwrap_or(&monitors[0]);
    Some(MonitorInfo {
        index: 0,
        x: left,
        y: top,
        width: (right - left).max(1) as u32,
        height: (bottom - top).max(1) as u32,
        // The slowest monitor sets the pace: anything faster is not visible on it.
        refresh_hz: monitors.iter().map(|m| m.refresh_hz).filter(|r| *r > 0).min().unwrap_or(60),
        ..first.clone()
    })
}

/// A spanned wallpaper is hidden only when every monitor is covered.
pub fn coverage(all: &[Coverage]) -> Coverage {
    let rank = |c: &Coverage| match c {
        Coverage::None => 0,
        Coverage::Maximized => 1,
        Coverage::Fullscreen => 2,
    };
    all.iter().copied().min_by_key(rank).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::monitor;

    fn at(index: usize, x: i32, y: i32, width: u32, height: u32, refresh_hz: u32) -> MonitorInfo {
        MonitorInfo { x, y, width, height, refresh_hz, id: format!("id{index}"), ..monitor(index) }
    }

    #[test]
    fn canvas_covers_every_monitor() {
        // A laptop screen with a larger one to the left, standing higher.
        let c = canvas(&[at(0, 0, 0, 1920, 1080, 144), at(1, -2560, -300, 2560, 1440, 60)]).unwrap();
        assert_eq!((c.x, c.y, c.width, c.height, c.refresh_hz), (-2560, -300, 4480, 1440, 60));
        assert_eq!((c.index, c.id.as_str(), c.primary), (0, "id0", true));
    }

    #[test]
    fn one_monitor_is_not_spanned() {
        assert!(canvas(&[at(0, 0, 0, 1920, 1080, 60)]).is_none());
        assert!(canvas(&[]).is_none());
    }

    #[test]
    fn hidden_only_when_all_are_covered() {
        use Coverage::*;
        assert_eq!(coverage(&[Fullscreen, None]), None);
        assert_eq!(coverage(&[Fullscreen, Maximized]), Maximized);
        assert_eq!(coverage(&[Fullscreen, Fullscreen]), Fullscreen);
        assert_eq!(coverage(&[]), None);
    }
}
