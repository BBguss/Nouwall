//! Slow pan or zoom for still images.

use serde::{Deserialize, Serialize};

use crate::display::Display;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    #[default]
    None,
    /// Slowly closer and back.
    Zoom,
    /// Slowly from side to side.
    Pan,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Motion {
    pub style: Style,
    /// How far, as a share of the picture: 0.02 to 0.3.
    pub amount: f32,
    /// Seconds for the way there and back, 10 to 600.
    pub seconds: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self { style: Style::None, amount: 0.08, seconds: 60.0 }
    }
}

impl Motion {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// A picture without motion is drawn once and then costs nothing.
    pub fn is_moving(&self) -> bool {
        self.style != Style::None
    }

    pub fn sanitized(self) -> Self {
        let fix = |v: f32, min: f32, max: f32, default: f32| if v.is_finite() { v.clamp(min, max) } else { default };
        let d = Self::default();
        Self { style: self.style, amount: fix(self.amount, 0.02, 0.3, d.amount), seconds: fix(self.seconds, 10.0, 600.0, d.seconds) }
    }

    /// Largest magnification during the motion; pictures are decoded for this.
    pub fn max_zoom(&self) -> f32 {
        if self.is_moving() {
            1.0 + self.sanitized().amount
        } else {
            1.0
        }
    }

    /// Placement after `t` seconds. Starts at the user's placement, moves
    /// smoothly and comes back to it, so it can run for ever.
    pub fn at(self, base: Display, t: f64) -> Display {
        let m = self.sanitized();
        let angle = (t / f64::from(m.seconds)).fract() * std::f64::consts::TAU;
        let mut d = base.sanitized();
        match m.style {
            Style::None => {}
            Style::Zoom => d.zoom *= 1.0 + m.amount * (0.5 - 0.5 * angle.cos()) as f32,
            Style::Pan => {
                // The extra size gives the picture room to move without showing its edge.
                d.zoom *= 1.0 + m.amount;
                d.pan_x = (d.pan_x + angle.sin() as f32).clamp(-1.0, 1.0);
                d.pan_y = (d.pan_y + 0.4 * (angle * 2.0).sin() as f32).clamp(-1.0, 1.0);
            }
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_motion_keeps_the_placement() {
        let base = Display { zoom: 1.2, pan_x: 0.3, ..Default::default() };
        assert_eq!(Motion::default().at(base, 12.0), base);
        assert_eq!(Motion::default().max_zoom(), 1.0);
    }

    #[test]
    fn motion_is_smooth_and_periodic() {
        for style in [Style::Zoom, Style::Pan] {
            let m = Motion { style, amount: 0.1, seconds: 20.0 };
            let first = m.at(Display::default(), 0.0);
            let mut last = first;
            for i in 1..=1200 {
                let d = m.at(Display::default(), f64::from(i) / 60.0);
                assert!((d.zoom - last.zoom).abs() < 0.001 && (d.pan_x - last.pan_x).abs() < 0.01, "{style:?} jumps at {i}");
                assert!(d.zoom >= 1.0 && d.zoom <= m.max_zoom() + 1e-6);
                last = d;
            }
            assert!((last.zoom - first.zoom).abs() < 1e-3 && (last.pan_x - first.pan_x).abs() < 1e-2);
        }
    }

    #[test]
    fn a_covering_picture_never_shows_its_edge() {
        let m = Motion { style: Style::Pan, ..Default::default() };
        for i in 0..600 {
            let p = m.at(Display::default(), f64::from(i) * 0.1).place((3000, 2000), (1920, 1080)).unwrap();
            assert!(p.dst.is_full(), "{i}: {p:?}");
        }
    }

    #[test]
    fn long_runs_do_not_lose_precision() {
        let m = Motion { style: Style::Zoom, amount: 0.1, seconds: 60.0 };
        let week = 7.0 * 86_400.0;
        let (a, b) = (m.at(Display::default(), week + 10.0), m.at(Display::default(), 10.0));
        assert!((a.zoom - b.zoom).abs() < 1e-5);
    }

    #[test]
    fn garbage_is_clamped() {
        let m = Motion { style: Style::Zoom, amount: f32::NAN, seconds: 0.0 }.sanitized();
        assert_eq!((m.amount, m.seconds), (0.08, 10.0));
    }
}
