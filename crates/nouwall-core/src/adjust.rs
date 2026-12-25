//! Colour adjustments for one wallpaper. The maths follows the CSS filter
//! functions, so shaders, images and web pages look the same.

use serde::{Deserialize, Serialize};

use crate::manifest::Kind;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjust {
    /// 1.0 = unchanged, up to 2.0.
    pub brightness: f32,
    pub contrast: f32,
    /// 0.0 = grey.
    pub saturation: f32,
    /// 0.0 = off, 0.9 = nearly black.
    pub dim: f32,
    /// Blur as standard deviation in percent of the monitor height, up to 5.
    pub blur: f32,
}

impl Default for Adjust {
    fn default() -> Self {
        Self { brightness: 1.0, contrast: 1.0, saturation: 1.0, dim: 0.0, blur: 0.0 }
    }
}

pub const MAX_BLUR: f32 = 5.0;

/// What can be adjusted for a kind of wallpaper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Supported {
    /// Brightness, contrast, saturation and dimming.
    pub colours: bool,
    pub blur: bool,
}

impl Adjust {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Video frames go from the decoder straight to the window. Colours take one
    /// more pass on the graphics card, only for videos that have some; a blur
    /// would take three for every frame.
    pub fn supported(kind: Kind) -> Supported {
        Supported { colours: true, blur: kind != Kind::Video }
    }

    /// Without what this kind cannot show.
    pub fn for_kind(self, kind: Kind) -> Self {
        let blur = if Self::supported(kind).blur { self.blur } else { 0.0 };
        Self { blur, ..self }
    }

    /// False when every pixel keeps its colour.
    pub fn changes_colours(self) -> bool {
        self.uniform() != [1.0; 4]
    }

    /// Bring hand-edited values into range.
    pub fn sanitized(self) -> Self {
        let fix = |v: f32, max: f32, default: f32| if v.is_finite() { v.clamp(0.0, max) } else { default };
        Self {
            brightness: fix(self.brightness, 2.0, 1.0),
            contrast: fix(self.contrast, 2.0, 1.0),
            saturation: fix(self.saturation, 2.0, 1.0),
            dim: fix(self.dim, 0.9, 0.0),
            blur: fix(self.blur, MAX_BLUR, 0.0),
        }
    }

    /// Brightness, contrast, saturation and the dimming factor for the shader.
    pub fn uniform(self) -> [f32; 4] {
        let a = self.sanitized();
        [a.brightness, a.contrast, a.saturation, 1.0 - a.dim]
    }

    /// Value for the CSS `filter` property, `"none"` when nothing changes.
    pub fn css_filter(self) -> String {
        let a = self.sanitized();
        let mut parts = Vec::new();
        for (name, v) in [("brightness", a.brightness), ("contrast", a.contrast), ("saturate", a.saturation), ("brightness", 1.0 - a.dim)] {
            if (v - 1.0).abs() > 0.001 {
                parts.push(format!("{name}({v:.3})"));
            }
        }
        if a.blur > 0.0 {
            parts.push(format!("blur({:.3}vh)", a.blur));
        }
        if parts.is_empty() {
            "none".into()
        } else {
            parts.join(" ")
        }
    }

    /// The same maths on the CPU, for tests and previews.
    pub fn apply(self, rgb: [f32; 3]) -> [f32; 3] {
        let [b, c, s, d] = self.uniform();
        let v = rgb.map(|x| ((x * b).clamp(0.0, 1.0) - 0.5).mul_add(c, 0.5).clamp(0.0, 1.0));
        let l = v[0] * 0.213 + v[1] * 0.715 + v[2] * 0.072;
        v.map(|x| (l + (x - l) * s).clamp(0.0, 1.0) * d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_changes_nothing() {
        let a = Adjust::default();
        assert_eq!(a.css_filter(), "none");
        for (x, y) in a.apply([0.2, 0.5, 0.9]).iter().zip([0.2, 0.5, 0.9]) {
            assert!((x - y).abs() < 1e-5);
        }
    }

    #[test]
    fn grey_dim_and_contrast() {
        let grey = Adjust { saturation: 0.0, ..Default::default() }.apply([1.0, 0.0, 0.0]);
        assert!((grey[0] - 0.213).abs() < 1e-5 && grey[0] == grey[2]);
        let dim = Adjust { dim: 0.5, ..Default::default() }.apply([1.0, 1.0, 1.0]);
        assert!((dim[0] - 0.5).abs() < 1e-5);
        let flat = Adjust { contrast: 0.0, ..Default::default() }.apply([0.9, 0.1, 0.3]);
        assert!(flat.iter().all(|v| (v - 0.5).abs() < 1e-5));
    }

    #[test]
    fn values_from_a_text_editor_are_clamped() {
        let a = Adjust { brightness: 99.0, contrast: f32::NAN, saturation: -1.0, dim: 1.0, blur: 80.0 }.sanitized();
        assert_eq!(a, Adjust { brightness: 2.0, contrast: 1.0, saturation: 0.0, dim: 0.9, blur: MAX_BLUR });
    }

    #[test]
    fn css_lists_only_what_changed() {
        let a = Adjust { brightness: 1.2, dim: 0.25, blur: 1.0, ..Default::default() };
        assert_eq!(a.css_filter(), "brightness(1.200) brightness(0.750) blur(1.000vh)");
    }

    #[test]
    fn a_video_has_colours_but_no_blur() {
        let a = Adjust { saturation: 0.5, blur: 2.0, ..Default::default() };
        assert_eq!(a.for_kind(Kind::Video), Adjust { blur: 0.0, ..a });
        assert_eq!(a.for_kind(Kind::Web), a);
        assert_eq!(Adjust::supported(Kind::Video), Supported { colours: true, blur: false });
    }

    #[test]
    fn only_changed_colours_need_work() {
        let colours = |a: Adjust| a.changes_colours();
        assert!(!colours(Adjust::default()));
        assert!(!colours(Adjust { blur: 3.0, ..Default::default() }));
        // Out of range, and back to neutral when it is brought into range.
        assert!(!colours(Adjust { contrast: f32::NAN, dim: -1.0, ..Default::default() }));
        for a in [
            Adjust { brightness: 1.1, ..Default::default() },
            Adjust { contrast: 0.9, ..Default::default() },
            Adjust { saturation: 0.0, ..Default::default() },
            Adjust { dim: 0.1, ..Default::default() },
        ] {
            assert!(colours(a), "{a:?}");
        }
    }
}
