//! Image channels for shaders: `iChannel0`..`iChannel3` from files in the
//! wallpaper folder, or from the sound the computer plays.
//!
//! A file called `iChannel0.png` (jpg, jpeg, webp) is picked up by itself. Other
//! names and options go into `wallpaper.toml`:
//!
//! ```toml
//! [[channel]]
//! index = 1
//! source = "noise.png"   # or "audio"
//! filter = "nearest"     # linear
//! wrap = "clamp"         # repeat, mirror
//! ```

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::safe_path;
use crate::tr;

pub const COUNT: usize = 4;
/// `source` value for the sound spectrum (512x2: spectrum, then waveform).
pub const AUDIO: &str = "audio";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Filter {
    #[default]
    Linear,
    Nearest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wrap {
    #[default]
    Repeat,
    Clamp,
    Mirror,
}

/// `[[channel]]` in `wallpaper.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub index: usize,
    /// Image file in the wallpaper folder, or `"audio"`.
    pub source: String,
    #[serde(default)]
    pub filter: Filter,
    #[serde(default)]
    pub wrap: Wrap,
    /// Put the origin at the bottom left, as Shadertoy does.
    #[serde(default = "yes")]
    pub flip: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Image { path: PathBuf, flip: bool },
    Audio,
}

/// One channel, ready to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    pub input: Input,
    pub filter: Filter,
    pub wrap: Wrap,
}

/// A channel as the preview in the settings window needs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preview {
    /// Picture in the wallpaper folder; `None` is the sound.
    pub file: Option<String>,
    pub filter: Filter,
    pub wrap: Wrap,
    pub flip: bool,
}

/// What [`resolve`] finds, with file names relative to `dir`.
pub fn previews(dir: &Path, declared: &[Channel]) -> [Option<Preview>; COUNT] {
    resolve(dir, declared).0.map(|bound| {
        let Bound { input, filter, wrap } = bound?;
        let (file, flip) = match input {
            Input::Image { path, flip } => (Some(path.strip_prefix(dir).ok()?.to_str()?.replace('\\', "/")), flip),
            Input::Audio => (None, false),
        };
        Some(Preview { file, filter, wrap, flip })
    })
}

/// Find the input of every channel. Problems are messages for the user; the
/// channel in question stays black.
pub fn resolve(dir: &Path, declared: &[Channel]) -> ([Option<Bound>; COUNT], Vec<String>) {
    let mut out: [Option<Bound>; COUNT] = Default::default();
    let mut problems = Vec::new();
    for c in declared {
        let Some(slot) = out.get_mut(c.index) else {
            problems.push(tr!("channel {}: only 0 to 3 exist", "channel {}: hanya ada 0 sampai 3", c.index));
            continue;
        };
        let input = if c.source.eq_ignore_ascii_case(AUDIO) {
            Input::Audio
        } else if let Some(path) = safe_path::file_inside(dir, &c.source) {
            Input::Image { path, flip: c.flip }
        } else {
            problems.push(tr!("channel {}: {} not found", "channel {}: {} tidak ditemukan", c.index, c.source));
            continue;
        };
        *slot = Some(Bound { input, filter: c.filter, wrap: c.wrap });
    }
    for (i, slot) in out.iter_mut().enumerate() {
        if slot.is_some() || declared.iter().any(|c| c.index == i) {
            continue;
        }
        let found = ["png", "jpg", "jpeg", "webp"].iter().find_map(|ext| safe_path::file_inside(dir, &format!("iChannel{i}.{ext}")));
        *slot = found.map(|path| Bound {
            input: Input::Image { path, flip: true },
            filter: Filter::Linear,
            wrap: Wrap::Repeat,
        });
    }
    (out, problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::tmp;

    fn channel(index: usize, source: &str) -> Channel {
        Channel { index, source: source.into(), filter: Filter::Linear, wrap: Wrap::Repeat, flip: true }
    }

    #[test]
    fn files_are_found_by_name_or_declaration() {
        let dir = tmp("channels");
        std::fs::create_dir_all(dir.join("img")).unwrap();
        std::fs::write(dir.join("iChannel0.jpg"), b"x").unwrap();
        std::fs::write(dir.join("iChannel1.png"), b"x").unwrap();
        std::fs::write(dir.join("img/noise.png"), b"x").unwrap();
        let (c, problems) = resolve(&dir, &[channel(1, "img/noise.png"), channel(3, "Audio")]);
        assert!(problems.is_empty(), "{problems:?}");
        let path = |i: usize| match &c[i].as_ref().unwrap().input {
            Input::Image { path, .. } => path.file_name().unwrap().to_str().unwrap().to_string(),
            Input::Audio => "audio".into(),
        };
        assert_eq!((path(0).as_str(), path(1).as_str(), path(3).as_str()), ("iChannel0.jpg", "noise.png", "audio"));
        assert!(c[2].is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bad_declarations_are_reported_and_stay_empty() {
        let dir = tmp("channels-bad");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("iChannel0.png"), b"x").unwrap();
        let (c, problems) = resolve(&dir, &[channel(0, "../secret.png"), channel(2, "gone.png"), channel(9, "audio")]);
        assert_eq!(problems.len(), 3);
        assert!(c.iter().all(Option::is_none));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_preview_gets_names_inside_the_folder() {
        let dir = tmp("channels-preview");
        std::fs::create_dir_all(dir.join("img")).unwrap();
        std::fs::write(dir.join("img/noise 1.png"), b"x").unwrap();
        std::fs::write(dir.join("iChannel3.png"), b"x").unwrap();
        let noise = Channel { filter: Filter::Nearest, wrap: Wrap::Mirror, flip: false, ..channel(0, "img/noise 1.png") };
        let shown = previews(&dir, &[noise, channel(1, "audio"), channel(2, "../secret.png")]);
        let text = |i: usize| serde_json::to_string(&shown[i]).unwrap();
        assert_eq!(text(0), r#"{"file":"img/noise 1.png","filter":"nearest","wrap":"mirror","flip":false}"#);
        assert_eq!(text(1), r#"{"file":null,"filter":"linear","wrap":"repeat","flip":false}"#);
        assert_eq!(text(2), "null");
        assert_eq!(shown[3].as_ref().unwrap().file.as_deref(), Some("iChannel3.png"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn manifest_defaults() {
        let c: Channel = toml::from_str("index = 2\nsource = \"a.png\"").unwrap();
        assert_eq!(c, channel(2, "a.png"));
    }
}
