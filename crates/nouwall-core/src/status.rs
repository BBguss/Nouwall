//! What the running engine reports: `nouwallctl status` and the settings page.

use serde::{Deserialize, Serialize};

use crate::director::Source;
use crate::manifest::Kind;
use crate::pause::PauseReason;
use crate::stats::Stats;
use crate::tier::Tier;
use crate::tr;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub tier: Tier,
    /// Paused by the user, on every monitor.
    pub paused: bool,
    pub monitors: Vec<MonitorStatus>,
    /// What the user should know about: settings or shaders with an error.
    pub problems: Vec<String>,
    /// What the engine measures about itself.
    #[serde(default)]
    pub stats: Stats,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorStatus {
    pub index: usize,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    pub primary: bool,
    /// Library id of the wallpaper on screen.
    pub wallpaper: Option<String>,
    pub title: Option<String>,
    pub kind: Option<Kind>,
    /// Why this wallpaper: assignment, playlist, schedule or app rule.
    pub source: Source,
    /// Why it stands still; `None` while it moves.
    pub paused: Option<PauseReason>,
    /// Program whose rule pauses it.
    pub paused_by: Option<String>,
    /// While paused: the video decoder is closed, or the web page is asleep. A
    /// shader has nothing to give back.
    #[serde(default)]
    pub released: bool,
    pub muted: bool,
    /// Short text from the renderer, such as its resolution.
    pub renderer: String,
}

impl PauseReason {
    pub fn text(self) -> String {
        match self {
            PauseReason::User => tr!("paused by you", "dijeda olehmu"),
            PauseReason::Locked => tr!("paused, screen locked", "dijeda, layar terkunci"),
            PauseReason::DisplayOff => tr!("paused, display off", "dijeda, layar mati"),
            PauseReason::Fullscreen => tr!("paused behind a fullscreen window", "dijeda di balik jendela layar penuh"),
            PauseReason::Maximized => tr!("paused behind a maximized window", "dijeda di balik jendela maksimal"),
            PauseReason::Battery => tr!("paused on battery", "dijeda saat memakai baterai"),
            PauseReason::App => tr!("paused by an app rule", "dijeda oleh aturan aplikasi"),
        }
    }
}

impl MonitorStatus {
    fn reason(&self) -> Option<String> {
        Some(match &self.source {
            Source::None | Source::Assigned => return None,
            Source::Playlist { id } | Source::Schedule { playlist: Some(id), .. } => tr!("playlist {id}", "playlist {id}"),
            Source::Schedule { .. } => tr!("schedule", "jadwal"),
            Source::App { program } => tr!("because {program} runs", "karena {program} berjalan"),
        })
    }
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        writeln!(f, "nouwall {}, tier {}", self.version, self.tier.label())?;
        for m in &self.monitors {
            let title = m.title.clone().or_else(|| m.wallpaper.clone()).unwrap_or_else(|| tr!("no wallpaper", "tidak ada wallpaper"));
            write!(f, "Monitor {} ({}x{} @ {} Hz): {title}", m.index, m.width, m.height, m.refresh_hz)?;
            let state = match (&m.paused, &m.paused_by) {
                (Some(PauseReason::App), Some(program)) => Some(tr!("paused while {program} runs", "dijeda selama {program} berjalan")),
                (Some(p), _) => Some(p.text()),
                (None, _) => None,
            };
            let muted = m.muted.then(|| tr!("muted by an app rule", "dibisukan oleh aturan aplikasi"));
            let renderer = Some(m.renderer.clone()).filter(|r| !r.is_empty());
            for extra in [m.reason(), state, muted, renderer].into_iter().flatten() {
                write!(f, ", {extra}")?;
            }
            writeln!(f)?;
        }
        for p in &self.problems {
            writeln!(f, "! {p}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Status {
        Status {
            version: "0.2.0".into(),
            tier: Tier::Mid,
            paused: false,
            monitors: vec![
                MonitorStatus {
                    index: 0,
                    width: 2560,
                    height: 1440,
                    refresh_hz: 144,
                    primary: true,
                    wallpaper: Some("silk".into()),
                    title: Some("Silk".into()),
                    kind: Some(Kind::Shader),
                    source: Source::Schedule { rule: 1, playlist: Some("evening".into()) },
                    paused: Some(PauseReason::App),
                    paused_by: Some("game.exe".into()),
                    released: true,
                    muted: true,
                    renderer: String::new(),
                },
                MonitorStatus {
                    index: 1,
                    width: 1920,
                    height: 1080,
                    refresh_hz: 60,
                    primary: false,
                    wallpaper: None,
                    title: None,
                    kind: None,
                    source: Source::None,
                    paused: None,
                    paused_by: None,
                    released: false,
                    muted: false,
                    renderer: String::new(),
                },
            ],
            problems: vec!["config.toml line 3".into()],
            stats: Stats::default(),
        }
    }

    #[test]
    fn survives_json() {
        let json = serde_json::to_string(&status()).unwrap();
        assert!(json.contains(r#""source":{"kind":"schedule","rule":1,"playlist":"evening"}"#), "{json}");
        assert!(json.contains(r#""paused":"app""#));
        assert_eq!(serde_json::from_str::<Status>(&json).unwrap(), status());
    }

    #[test]
    fn reads_as_text() {
        let text = status().to_string();
        assert_eq!(
            text,
            format!(
                "nouwall 0.2.0, tier {}\n\
                 Monitor 0 (2560x1440 @ 144 Hz): Silk, playlist evening, paused while game.exe runs, muted by an app rule\n\
                 Monitor 1 (1920x1080 @ 60 Hz): no wallpaper\n\
                 ! config.toml line 3\n",
                Tier::Mid.label()
            )
        );
    }
}
