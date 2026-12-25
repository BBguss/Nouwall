//! Wallpaper renderers. Each host window owns one renderer; the app loop calls
//! `frame` whenever the renderer's deadline passes.

use std::time::{Duration, Instant};

use nouwall_core::sound::Sound;
use nouwall_core::stats::FrameStats;
use nouwall_core::{Adjust, Display, Kind, Manifest, Step};

pub mod blur;
pub mod channels;
pub mod colours;
pub mod compile;
pub mod gpu;
pub mod hlsl;
pub mod image;
pub mod shader;
pub mod site;
pub mod solid;
pub mod sound;
pub mod still;
pub mod video;
pub mod web;

/// Whether a renderer can go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    Ok,
    /// The graphics device is gone: make a new renderer later.
    DeviceLost,
    /// The process that shows the page is gone: make a new renderer later.
    Crashed,
    /// The wallpaper itself does not work, with the reason for the user.
    Failed(String),
}

pub trait Renderer {
    fn kind(&self) -> Option<Kind>;
    fn resize(&mut self, width: u32, height: u32);
    /// The app calls `frame` once after this.
    fn set_paused(&mut self, paused: bool);
    /// Whether anybody can see the wallpaper while it is paused: `true` when it is
    /// covered, or the screen is locked or off. Comes before `set_paused`.
    fn set_hidden(&mut self, _hidden: bool) {}
    /// The pause takes longer: give back what can be built again, such as a video
    /// decoder. The picture stays on the screen; `set_paused(false)` ends this.
    fn rest(&mut self) {}
    /// Render if due. Returns the next time `frame` should be called, or `None`
    /// when nothing will change by itself: the renderer is paused, shows a still
    /// picture or drives itself (web).
    fn frame(&mut self, now: Instant) -> Option<Instant>;
    /// The window lost the picture: hand it the last one again.
    fn show_again(&self) {}
    /// Short human-readable status for the settings window.
    fn status(&self) -> String;
    /// Take new settings without restarting. The app calls `frame` once after this.
    fn update(&mut self, _opts: &RenderOptions) {}
    /// Take new display settings of the wallpaper (fit, size, position,
    /// resolution) without restarting. `opts` already matches them.
    fn set_display(&mut self, _display: &Display, _opts: &RenderOptions) {}
    /// Take new settings of the wallpaper that `set_display` and `update` do not
    /// cover, such as the parameters of a shader. The app calls `frame` once
    /// after this.
    fn set_manifest(&mut self, _manifest: &Manifest) {}
    /// Show the next or previous picture of a slideshow. False when this is none.
    fn step(&mut self, _step: Step) -> bool {
        false
    }
    /// It is visible and reacts to the sound the computer plays.
    fn wants_sound(&self) -> bool {
        false
    }
    /// The sound changed. The app calls `frame` once after this.
    fn set_sound(&mut self, _sound: &Sound) {}
    /// Problems that appear after the start.
    fn health(&self) -> Health {
        Health::Ok
    }
    /// Something is missing that may come back. The renderer goes on by itself.
    fn problem(&self) -> Option<String> {
        None
    }
    /// Counters for monitor `monitor`, when this renderer draws frames itself.
    fn stats(&self, _monitor: usize) -> Option<FrameStats> {
        None
    }
    /// True while a paused wallpaper has given back what it used.
    fn released(&self) -> bool {
        false
    }
    /// True while the frames of a video take an extra pass for their colours.
    fn colour_pass(&self) -> bool {
        false
    }
    /// True once there is a picture on the screen.
    fn ready(&self) -> bool {
        true
    }
    /// True once it is clear that starting this did not end nouwall.
    fn started(&self, _now: Instant) -> bool {
        self.ready()
    }
}

/// Options every renderer is created with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderOptions {
    pub fps: u32,
    pub render_scale: f32,
    pub auto_downgrade: bool,
    pub mute: bool,
    pub volume: f32,
    pub monitor_x: i32,
    pub monitor_y: i32,
    /// Main memory is short: do without what can be loaded again.
    pub save_memory: bool,
    /// Colours and blur of the finished picture.
    pub adjust: Adjust,
    /// How long one picture takes to turn into the next; zero for no fade.
    pub fade: Duration,
}
