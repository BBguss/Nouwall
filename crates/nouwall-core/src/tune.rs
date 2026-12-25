//! Every setting of one wallpaper that the settings page can change, in one go:
//! the file is written once and the wallpaper starts again once.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{Adjust, Display, Manifest, Motion, ParamValue, Playback, Slideshow};

/// What is missing stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tune {
    pub display: Option<Display>,
    pub adjust: Option<Adjust>,
    pub motion: Option<Motion>,
    pub playback: Option<Playback>,
    pub slideshow: Option<Slideshow>,
    /// Shader parameters by name; `None` puts one back to its default.
    pub values: BTreeMap<String, Option<ParamValue>>,
}

impl Tune {
    /// Everything but `values`, which have to be checked against the shader.
    pub fn apply(&self, m: &mut Manifest) {
        if let Some(d) = self.display {
            m.display = d.sanitized();
        }
        if let Some(a) = self.adjust {
            m.adjust = a.sanitized();
        }
        if let Some(v) = self.motion {
            m.motion = v.sanitized();
        }
        if let Some(p) = self.playback {
            m.playback = p;
        }
        if let (Some(new), Some(old)) = (&self.slideshow, &mut m.slideshow) {
            // The folder was chosen with a dialog; the page cannot point it elsewhere.
            *old = Slideshow { folder: std::mem::take(&mut old.folder), ..new.clone() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playlist::Order;
    use crate::Kind;

    fn tune(json: &str) -> Tune {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn changes_only_what_is_given() {
        let mut m = Manifest::new("Aurora", Kind::Shader, "aurora.glsl");
        m.display.zoom = 1.5;
        tune(r#"{"adjust":{"brightness":0.5}}"#).apply(&mut m);
        assert_eq!(m.adjust, Adjust { brightness: 0.5, ..Adjust::default() });
        assert_eq!(m.display.zoom, 1.5);
    }

    #[test]
    fn brings_values_into_range() {
        let mut m = Manifest::new("Photo", Kind::Image, "photo.jpg");
        tune(r#"{"display":{"zoom":9},"adjust":{"blur":99},"motion":{"style":"pan","seconds":1}}"#).apply(&mut m);
        assert_eq!(m.display.zoom, 2.0);
        assert_eq!(m.adjust.blur, crate::adjust::MAX_BLUR);
        assert_eq!(m.motion.seconds, 10.0);
    }

    #[test]
    fn the_folder_of_a_slideshow_stays() {
        let mut m = Manifest::new("Holiday", Kind::Image, "cover.jpg");
        let change = tune(r#"{"slideshow":{"folder":"../elsewhere","interval_seconds":60,"order":"shuffle"}}"#);
        change.apply(&mut m);
        assert_eq!(m.slideshow, None, "an ordinary picture does not become a slideshow");
        m.slideshow = Some(Slideshow { folder: "pictures".into(), ..Slideshow::default() });
        change.apply(&mut m);
        let show = m.slideshow.unwrap();
        assert_eq!((show.folder.as_str(), show.interval_seconds, show.order), ("pictures", 60, Order::Shuffle));
    }

    #[test]
    fn unknown_parts_are_refused() {
        assert!(serde_json::from_str::<Tune>(r#"{"entry":"C:/Windows/notepad.exe"}"#).is_err());
        assert_eq!(tune(r#"{"values":{"speed":2.5,"tint":null}}"#).values.len(), 2);
    }
}
