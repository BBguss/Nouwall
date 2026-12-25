//! Platform-independent logic for nouwall: configuration, wallpaper manifests,
//! hardware tier classification, warning policy, pause decisions and the
//! frame-time governor. Everything here is pure and unit-tested on any OS.

pub mod autostart;
pub mod cache;
pub mod config;
pub mod config_file;
pub mod display;
mod file_util;
pub mod governor;
pub mod hardware;
pub mod i18n;
pub mod library;
pub mod manifest;
pub mod memory;
pub mod page;
pub mod params;
pub mod pause;
pub mod policy;
pub mod safe_path;
pub mod shader;
pub mod shader_source;
pub mod stats;
pub mod tier;
pub mod timing;
pub mod update;
pub mod window;

pub use display::{Display, Fit, NormRect, Placement};
pub use config_file::{ConfigError, ConfigFile};
pub use config::{Assignment, Config, GeneralSettings, MonitorTarget};
pub use governor::Governor;
pub use i18n::{Lang, Language};
pub use hardware::{Codec, DecodeCaps, GpuInfo, GpuKind, HardwareInfo, MonitorInfo, PowerSource};
pub use manifest::{Kind, Manifest, VideoMeta};
pub use library::{Entry, Library, LibraryError};
pub use params::{Param, ParamValue, Values};
pub use pause::{Coverage, PauseInputs, PauseReason};
pub use policy::{Severity, Warning, WarningCode};
pub use shader_source::{ShaderError, ShaderLang};
pub use tier::{Budget, Profiles, Tier, TierReport};
