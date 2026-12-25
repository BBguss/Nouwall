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
    fn smallest_size_follows_the_scale() {
        assert_eq!(minimum(96, area(0, 0, 1920, 1040)), (760, 520));
        assert_eq!(minimum(192, area(0, 0, 3840, 2088)), (1520, 1040));
        // Never larger than what is free, or the window could not be moved into view.
        assert_eq!(minimum(192, area(0, 0, 1366, 728)), (1366, 728));
        assert_eq!(minimum(0, area(0, 0, 1920, 1040)), (760, 520));
    }
}
