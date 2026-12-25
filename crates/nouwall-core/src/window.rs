//! Size and position of the settings window. Sizes are meant for 96 dpi and grow
//! with the display scale, but never past the free area of the monitor.

/// Wide enough for the preview next to its controls.
const PREFERRED: (i32, i32) = (1240, 800);
/// Below this the page no longer fits.
const MINIMUM: (i32, i32) = (760, 520);

/// A rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

fn fit(size: (i32, i32), dpi: u32, free: Area) -> (i32, i32) {
    let dpi = dpi.max(96) as i32;
    ((size.0 * dpi / 96).min(free.width), (size.1 * dpi / 96).min(free.height))
}

/// Where the window opens: centred in the free area (the monitor without the taskbar).
pub fn initial(dpi: u32, free: Area) -> Area {
    let (width, height) = fit(PREFERRED, dpi, free);
    Area { x: free.x + (free.width - width) / 2, y: free.y + (free.height - height) / 2, width, height }
}

/// The part of `a` inside `b`.
fn common(a: Area, b: Area) -> Option<Area> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (width, height) = ((a.x + a.width).min(b.x + b.width) - x, (a.y + a.height).min(b.y + b.height) - y);
    (width > 0 && height > 0).then_some(Area { x, y, width, height })
}

/// What is left of `a` when `b` lies on it: above, below, to the left and to the right.
fn without(a: Area, b: Area) -> impl Iterator<Item = Area> {
    let hole = common(a, b);
    let (right, bottom) = (a.x + a.width, a.y + a.height);
    let rest = match hole {
        None => [Some(a), None, None, None],
        Some(h) => [
            common(a, Area { height: h.y - a.y, ..a }),
            common(a, Area { y: h.y + h.height, height: bottom - h.y - h.height, ..a }),
            common(a, Area { width: h.x - a.x, y: h.y, height: h.height, ..a }),
            common(a, Area { x: h.x + h.width, width: right - h.x - h.width, y: h.y, height: h.height }),
        ],
    };
    rest.into_iter().flatten()
}

/// Whether nobody can see the window: each part of it on one of the `screens` lies
/// below one of the windows `above` it.
pub fn is_covered(window: Area, screens: &[Area], above: &[Area]) -> bool {
    let mut seen: Vec<Area> = screens.iter().filter_map(|s| common(window, *s)).collect();
    for a in above {
        if seen.is_empty() {
            break;
        }
        seen = seen.into_iter().flat_map(|part| without(part, *a)).collect();
    }
    seen.is_empty()
}

/// The smallest size the user can drag the window to.
pub fn minimum(dpi: u32, free: Area) -> (i32, i32) {
    fit(MINIMUM, dpi, free)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn area(x: i32, y: i32, width: i32, height: i32) -> Area {
        Area { x, y, width, height }
    }

    #[test]
    fn centred_and_scaled() {
        assert_eq!(initial(96, area(0, 0, 1920, 1040)), area(340, 120, 1240, 800));
        assert_eq!(initial(144, area(0, 0, 3840, 2088)), area(990, 444, 1860, 1200));
    }

    #[test]
    fn stays_inside_the_free_area() {
        // A 1366x768 laptop, and Full HD at 150 %: the old window was larger than both.
        assert_eq!(initial(96, area(0, 0, 1366, 728)), area(63, 0, 1240, 728));
        assert_eq!(initial(144, area(0, 48, 1920, 1032)), area(30, 48, 1860, 1032));
        // A second monitor to the left of and above the first one.
        assert_eq!(initial(96, area(-1920, -200, 1920, 1080)), area(-1580, -60, 1240, 800));
    }

    #[test]
    fn covered_only_when_nothing_shows() {
        let (left, right) = (area(0, 0, 1920, 1040), area(1920, 0, 1920, 1080));
        let window = area(340, 120, 1240, 800);
        let on = |window, above: &[Area]| is_covered(window, &[left, right], above);
        assert!(!on(window, &[]));
        assert!(on(window, &[left]));
        assert!(on(window, &[window]));
        assert!(!on(window, &[area(341, 120, 1240, 800)]), "one column shows");
        assert!(!on(window, &[area(500, 300, 100, 100)]), "a small one in the middle");
        assert!(!on(window, &[right]), "on the other monitor");
        // Two windows side by side, and four that leave a gap in the middle.
        assert!(on(window, &[area(0, 0, 960, 1040), area(960, 0, 960, 1040)]));
        assert!(!on(window, &[area(0, 0, 950, 1040), area(960, 0, 960, 1040)]));
        assert!(!on(window, &[area(0, 0, 1920, 400), area(0, 410, 1920, 630), area(0, 0, 900, 1040), area(910, 0, 1010, 1040)]));
        assert!(on(window, &[area(0, 0, 1920, 400), area(0, 410, 1920, 630), area(0, 0, 900, 1040), area(900, 0, 1020, 1040)]));
        // Partly on the other monitor, or behind the taskbar, or not on any screen.
        let wide = area(1500, 100, 800, 600);
        assert!(!on(wide, &[left]));
        assert!(on(wide, &[left, right]));
        assert!(on(area(100, 500, 800, 580), &[left]));
        assert!(on(area(5000, 100, 800, 600), &[]));
    }

    #[test]
    fn smallest_size_follows_the_scale() {
        assert_eq!(minimum(96, area(0, 0, 1920, 1040)), (760, 520));
        assert_eq!(minimum(192, area(0, 0, 3840, 2088)), (1520, 1040));
        // Never larger than what is free, or the window could not be moved into view.
        assert_eq!(minimum(192, area(0, 0, 1366, 728)), (1366, 728));
        assert_eq!(minimum(0, area(0, 0, 1920, 1040)), (760, 520));
    }
}
