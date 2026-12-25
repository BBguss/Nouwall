//! `wallpaper.toml`: the manifest stored next to every wallpaper in the library.

use serde::{Deserialize, Serialize};

use crate::adjust::Adjust;
use crate::channels::Channel;
use crate::display::Display;
use crate::hardware::Codec;
use crate::motion::Motion;
use crate::params::{Param, Values};
use crate::playback::Playback;
use crate::safe_path::is_plain_name;
use crate::slideshow::Slideshow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Shader,
    Video,
    Web,
    /// One picture, or a slideshow of a folder of pictures.
    Image,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Shader => "Shader",
            Kind::Video => "Video",
            Kind::Web => "Web",
            Kind::Image => "Image",
        }
    }

    /// Guess the kind from a file name extension.
    pub fn from_extension(ext: &str) -> Option<Kind> {
        match ext.to_ascii_lowercase().as_str() {
            "glsl" | "frag" | "fs" | "wgsl" => Some(Kind::Shader),
            "mp4" | "m4v" | "mov" | "webm" | "mkv" | "wmv" | "avi" => Some(Kind::Video),
            "html" | "htm" => Some(Kind::Web),
            "png" | "jpg" | "jpeg" | "webp" => Some(Kind::Image),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoMeta {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub fps: u32,
    #[serde(default)]
    pub codec: Option<Codec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub title: String,
    pub kind: Kind,
    /// File relative to the wallpaper folder, or an `https://` URL for web wallpapers.
    pub entry: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    /// Words the user (or the author) sorts wallpapers by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favourite: bool,
    /// Unix time of the import; 0 when unknown.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub added: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoMeta>,
    /// Shader cost hint from the author: 1 (trivial) .. 5 (very heavy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader_cost: Option<u8>,
    /// Placement and render resolution chosen by the user.
    #[serde(default, skip_serializing_if = "Display::is_default")]
    pub display: Display,
    #[serde(default, skip_serializing_if = "Adjust::is_default")]
    pub adjust: Adjust,
    /// Speed and trim of a video.
    #[serde(default, skip_serializing_if = "Playback::is_default")]
    pub playback: Playback,
    /// Slow pan or zoom of an image.
    #[serde(default, skip_serializing_if = "Motion::is_default")]
    pub motion: Motion,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slideshow: Option<Slideshow>,
    /// Saved values of the shader parameters.
    #[serde(default, skip_serializing_if = "Values::is_empty")]
    pub values: Values,
    #[serde(default, rename = "param", skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Param>,
    #[serde(default, rename = "channel", skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<Channel>,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("manifest serializes")
    }

    /// A manifest with nothing but the required fields.
    pub fn new(title: impl Into<String>, kind: Kind, entry: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            kind,
            entry: entry.into(),
            author: String::new(),
            description: String::new(),
            tags: Vec::new(),
            favourite: false,
            added: 0,
            video: None,
            shader_cost: None,
            display: Display::default(),
            adjust: Adjust::default(),
            playback: Playback::default(),
            motion: Motion::default(),
            slideshow: None,
            values: Values::new(),
            params: Vec::new(),
            channels: Vec::new(),
        }
    }

    /// Whether a running wallpaper has to start again to show `new`. Everything
    /// else (values, colours, placement, speed) changes while it runs.
    pub fn restarts_for(&self, new: &Manifest) -> bool {
        let source = |m: &Manifest| (m.kind, m.entry.clone(), m.params.clone(), m.channels.clone(), m.slideshow.clone());
        source(self) != source(new)
    }

    /// Only web wallpapers may name a URL; for other kinds it is not a valid entry.
    pub fn is_remote(&self) -> bool {
        self.kind == Kind::Web && (self.entry.starts_with("https://") || self.entry.starts_with("http://"))
    }
}

/// Turn a title or file name into a folder-safe id: lowercase ascii, digits and
/// dashes, short enough for a suffix, and not a name Windows reserves.
pub fn slugify(name: &str) -> String {
    const MAX: usize = 64;
    let mut out = String::with_capacity(name.len().min(MAX));
    let mut dash = false;
    for ch in name.chars() {
        if out.len() >= MAX {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "wallpaper".into()
    } else if !is_plain_name(&out) {
        format!("wallpaper-{out}")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_video_manifest() {
        let m = Manifest::parse(
            r#"
            title = "Ocean"
            kind = "video"
            entry = "ocean.mp4"
            [video]
            width = 3840
            height = 2160
            fps = 30
            codec = "hevc"
            "#,
        )
        .unwrap();
        assert_eq!(m.kind, Kind::Video);
        let v = m.video.unwrap();
        assert_eq!((v.width, v.height, v.codec), (3840, 2160, Some(Codec::Hevc)));
    }

    #[test]
    fn roundtrip() {
        let m = Manifest { author: "nou".into(), shader_cost: Some(2), ..Manifest::new("Waves", Kind::Shader, "waves.glsl") };
        assert_eq!(Manifest::parse(&m.to_toml()).unwrap(), m);
    }

    #[test]
    fn only_a_new_source_needs_a_restart() {
        let old = Manifest::new("Waves", Kind::Shader, "waves.glsl");
        let mut new = Manifest { favourite: true, tags: vec!["calm".into()], ..old.clone() };
        new.display.zoom = 1.5;
        new.adjust.dim = 0.4;
        new.playback.speed = 0.5;
        new.values.insert("speed".into(), crate::ParamValue::Text("fast".into()));
        assert!(!old.restarts_for(&new));
        assert!(old.restarts_for(&Manifest { entry: "b.glsl".into(), ..old.clone() }));
        assert!(old.restarts_for(&Manifest { slideshow: Some(Slideshow::default()), ..old.clone() }));
    }

    #[test]
    fn a_manifest_from_0_1_0_loads_and_stays_small() {
        let text = "title = \"Waves\"\nkind = \"shader\"\nentry = \"waves.glsl\"\nauthor = \"nou\"\ndescription = \"\"\nshader_cost = 2\n\n[display]\nfit = \"contain\"\nzoom = 1.5\npan_x = 0.0\npan_y = 0.0\n";
        let m = Manifest::parse(text).unwrap();
        assert_eq!((m.shader_cost, m.display.zoom), (Some(2), 1.5));
        assert!(m.tags.is_empty() && !m.favourite && m.values.is_empty() && m.adjust.is_default());
        // Settings that are not used are not written, so 0.1.0 can still read it.
        assert_eq!(m.to_toml(), text);
    }

    #[test]
    fn new_settings_roundtrip() {
        use crate::{params::ParamKind, playlist::Order, ParamValue};
        let mut m = Manifest::new("All", Kind::Image, "cover.jpg");
        m.tags = vec!["calm".into()];
        m.favourite = true;
        m.added = 1_798_000_000;
        m.adjust.dim = 0.25;
        m.playback.speed = 0.5;
        m.motion.style = crate::motion::Style::Zoom;
        m.slideshow = Some(Slideshow { order: Order::Shuffle, ..Default::default() });
        m.values.insert("speed".into(), ParamValue::Float(2.0));
        m.values.insert("rain".into(), ParamValue::Bool(true));
        m.params = vec![Param { name: "speed".into(), label: "Speed".into(), label_id: String::new(), kind: ParamKind::Float { default: 1.0, min: 0.0, max: 2.0 } }];
        m.channels = vec![Channel { index: 0, source: "audio".into(), filter: Default::default(), wrap: Default::default(), flip: true }];
        assert_eq!(Manifest::parse(&m.to_toml()).unwrap(), m, "{}", m.to_toml());
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("My Ocean (4K).mp4"), "my-ocean-4k-mp4");
        assert_eq!(slugify("***"), "wallpaper");
        assert_eq!(slugify("Nul"), "wallpaper-nul");
        assert_eq!(slugify(&"long title ".repeat(30)).len(), 64);
        assert_eq!(Kind::from_extension("MP4"), Some(Kind::Video));
        assert_eq!(Kind::from_extension("frag"), Some(Kind::Shader));
        assert_eq!(Kind::from_extension("JPEG"), Some(Kind::Image));
    }
}
