//! Blur over a finished picture: how small to draw it first, and the weights of
//! the two passes (along the rows, then along the columns).

/// Reads on each side of a pixel. Every read covers two pixels.
pub const SIDE: usize = 6;
/// Largest standard deviation, in pixels, that `SIDE` reads can show.
const MAX_SIGMA: f32 = 4.0;
/// Below this nobody sees a difference.
const MIN_SIGMA: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Size to draw the picture at. A strong blur leaves no detail, so a small
    /// picture looks the same and costs less.
    pub size: (u32, u32),
    /// Distance in pixels and weight, for each side. The first is the pixel itself.
    pub taps: [[f32; 2]; SIDE + 1],
}

/// `percent` is the standard deviation in percent of the height, as in
/// `Adjust::blur`. `None` when there is nothing to do.
pub fn plan(surface: (u32, u32), percent: f32) -> Option<Plan> {
    let sigma = percent / 100.0 * surface.1 as f32;
    if !sigma.is_finite() || sigma < MIN_SIGMA {
        return None;
    }
    let shrink = (sigma / MAX_SIGMA).max(1.0);
    let small = |v: u32| ((v as f32 / shrink).round() as u32).max(1);
    Some(Plan { size: (small(surface.0), small(surface.1)), taps: taps(sigma / shrink) })
}

fn taps(sigma: f32) -> [[f32; 2]; SIDE + 1] {
    let weight = |x: usize| (-0.5 * (x as f32 / sigma).powi(2)).exp();
    let mut out = [[0.0, 1.0]; SIDE + 1];
    for (i, tap) in out.iter_mut().enumerate().skip(1) {
        // One read between two pixels returns both, mixed by the distance.
        let (near, far) = (weight(2 * i - 1), weight(2 * i));
        let both = near + far;
        let shift = if both > 0.0 { far / both } else { 0.0 };
        *tap = [(2 * i - 1) as f32 + shift, both];
    }
    let total = 1.0 + 2.0 * out[1..].iter().map(|t| t[1]).sum::<f32>();
    out.map(|[distance, w]| [distance, w / total])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Standard deviation of what the reads do to one bright pixel.
    fn spread(taps: &[[f32; 2]]) -> f32 {
        // A read at 1.3 is 0.7 of pixel 1 and 0.3 of pixel 2.
        let square = |d: f32| (1.0 - d.fract()) * d.floor().powi(2) + d.fract() * d.ceil().powi(2);
        (2.0 * taps[1..].iter().map(|[d, w]| w * square(*d)).sum::<f32>()).sqrt()
    }

    #[test]
    fn keeps_the_brightness_and_the_width() {
        for sigma in [0.5, 1.0, 2.5, 4.0] {
            let t = taps(sigma);
            let sum = t[0][1] + 2.0 * t[1..].iter().map(|t| t[1]).sum::<f32>();
            assert!((sum - 1.0).abs() < 1e-5, "{sigma}: {sum}");
            assert!((spread(&t) - sigma).abs() < 0.03 + sigma * 0.05, "{sigma}: {}", spread(&t));
            assert!(t.iter().flatten().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn a_strong_blur_draws_fewer_pixels() {
        assert_eq!(plan((1920, 1080), 0.0), None);
        assert_eq!(plan((1920, 1080), 0.02), None);
        assert_eq!(plan((1920, 1080), f32::NAN), None);
        assert_eq!(plan((1920, 1080), 0.2).unwrap().size, (1920, 1080));
        let strong = plan((1920, 1080), 5.0).unwrap();
        assert_eq!(strong.size, (142, 80));
        assert!((spread(&strong.taps) - 4.0).abs() < 0.25);
    }
}
