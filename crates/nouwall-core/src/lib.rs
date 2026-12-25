//! Platform-independent logic for nouwall: configuration, wallpaper manifests,
//! hardware tier classification, warning policy, pause decisions and the
//! frame-time governor. Everything here is pure and unit-tested on any OS.

pub mod adjust;
pub mod app_rules;
pub mod autostart;
pub mod cache;
pub mod channels;
pub mod config;
pub mod config_file;
pub mod director;
pub mod display;
pub mod fade;
mod file_util;
pub mod governor;
pub mod hardware;
pub mod hotkeys;
pub mod i18n;
pub mod library;
pub mod manifest;
pub mod memory;
pub mod motion;
pub mod package;
pub mod page;
pub mod params;
pub mod pause;
pub mod picture;
pub mod plan;
pub mod playback;
pub mod playlist;
pub mod policy;
pub mod safe_path;
pub mod schedule;
pub mod search;
pub mod shader;
pub mod shader_source;
pub mod slideshow;
pub mod span;
pub mod stats;
pub mod status;
pub mod still;
pub mod tier;
pub mod timing;
pub mod tune;
pub mod update;
pub mod watch;
pub mod window;

#[cfg(test)]
mod testing;

pub use adjust::Adjust;
pub use app_rules::{AppAction, AppRule, AppWhen, Programs};
pub use director::{Director, Moment, Showing, Source};
pub use display::{Display, Fit, NormRect, Placement};
pub use config_file::{ConfigError, ConfigFile};
pub use config::{Assignment, Config, GeneralSettings, MonitorTarget};
pub use governor::Governor;
pub use hotkeys::{HotkeyAction, HotkeyProblem, Hotkeys};
pub use i18n::{Lang, Language};
pub use file_util::{write_atomic, Progress, Stopped};
pub use hardware::{Codec, DecodeCaps, GpuInfo, GpuKind, HardwareInfo, MonitorInfo, PowerSource};
pub use manifest::{Kind, Manifest, VideoMeta};
pub use library::{Entry, Library, LibraryError};
pub use motion::Motion;
pub use params::{Param, ParamValue, Values};
pub use pause::{Coverage, PauseInputs, PauseReason};
pub use plan::Plan;
pub use playback::Playback;
pub use playlist::{Order, Playlist, Step};
pub use policy::{Severity, Warning, WarningCode};
pub use schedule::{ScheduleRule, Theme};
pub use search::{Query, Sort};
pub use shader_source::{ShaderError, ShaderLang};
pub use slideshow::{Slides, Slideshow};
pub use status::{MonitorStatus, Status};
pub use tier::{Budget, Profiles, Tier, TierReport};
pub use tune::Tune;
