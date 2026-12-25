//! Shader wallpapers: translated by `nouwall_core::shader`, compiled on a worker
//! thread (`hlsl`) and drawn straight into the surface of the window (`gpu`).
//!
//! The surface has the governor's render scale; DXGI stretches it.

use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use nouwall_core::governor::Change;
use nouwall_core::params::pack;
use nouwall_core::shader::{Reads, CHANNELS};
use nouwall_core::shader_source::{assemble, Extras, FrameUniforms};
use nouwall_core::sound::Sound;
use nouwall_core::stats::{FrameMeter, FrameStats};
use nouwall_core::timing::shader_date;
use nouwall_core::{tr, Adjust, Display, Governor, Kind, Manifest, Param, ShaderLang, Values};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11PixelShader};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use super::blur::Blur;
use super::channels::{self, Channel, Inputs, Loading};
use super::gpu::{Finished, FrameTimer, Gpu, Pass, Sampler, Surface, Target};
use super::hlsl::{self, Compiled};
use super::{Health, RenderOptions, Renderer};
use crate::util::spawn_worker;

/// How often to look whether the worker is done.
const COMPILE_POLL: Duration = Duration::from_millis(15);
/// How often to look whether the GPU finished a late frame.
const LATE_POLL: Duration = Duration::from_millis(2);
/// How often to look at the cursor when only the cursor changes the picture and
/// it has not moved for a while.
const CURSOR_POLL: Duration = Duration::from_millis(100);

/// Text of a shader wallpaper with the parameters it declares.
#[derive(Clone)]
pub struct Source {
    pub lang: ShaderLang,
    pub text: String,
    pub params: Vec<Param>,
    pub channels: Inputs,
}

struct Ready {
    shader: ID3D11PixelShader,
    uniforms: ID3D11Buffer,
    extras: ID3D11Buffer,
    reads: Reads,
}

enum Stage {
    Compiling(Receiver<Result<Compiled, String>>),
    Ready(Ready),
    Failed(String),
}

pub struct ShaderRenderer {
    surface: Surface,
    timer: Option<FrameTimer>,
    gpu: Rc<Gpu>,
    source: Source,
    stage: Stage,
    /// The driver refused cached bytecode once already.
    recompiled: bool,
    params: Option<ID3D11Buffer>,
    channels: [Option<Channel>; CHANNELS],
    /// Pictures for the channels that are still on their way.
    loading: Option<Loading>,
    /// Channels that stay black, and why.
    problems: Vec<String>,
    /// Textures were given back during a long pause.
    released: bool,
    adjust: Adjust,
    blur: Option<Blur>,
    audio: [f32; 4],
    /// Window (monitor) size.
    size: (u32, u32),
    monitor_origin: (i32, i32),
    governor: Governor,
    auto_downgrade: bool,
    /// Something other than time changed since the last frame.
    dirty: bool,
    cursor: (i32, i32),
    cursor_moved: Instant,
    /// Time the app thread spent on the frame the GPU is working on.
    cpu_time: Duration,
    start: Instant,
    last: Instant,
    next: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
    frame: i32,
    meter: FrameMeter,
}

fn compile(source: &Source) -> Stage {
    let (tx, rx) = std::sync::mpsc::channel();
    let source = source.clone();
    let started = spawn_worker("shader compiler", move || {
        let _ = tx.send(hlsl::wallpaper(&assemble(source.lang, &source.text, &source.params)));
    });
    match started {
        Ok(()) => Stage::Compiling(rx),
        Err(e) => Stage::Failed(e.to_string()),
    }
}

impl ShaderRenderer {
    /// Starts compiling and returns at once. A broken shader shows up in
    /// `health` a moment later.
    pub fn new(gpu: &Rc<Gpu>, hwnd: HWND, size: (u32, u32), source: Source, opts: RenderOptions) -> windows::core::Result<Self> {
        let size = (size.0.max(1), size.1.max(1));
        let governor = Governor::new(opts.fps, opts.render_scale);
        let now = Instant::now();
        let params = match source.params.is_empty() {
            true => None,
            false => {
                let defaults = pack(&source.params, &Values::default());
                let buffer = gpu.constants(defaults.len())?;
                gpu.write(&buffer, &defaults);
                Some(buffer)
            }
        };
        Ok(Self {
            surface: Surface::new(gpu, hwnd, scaled(size, governor.quality().render_scale))?,
            timer: FrameTimer::new(gpu).inspect_err(|e| log::warn!("cannot measure GPU time: {e}")).ok(),
            gpu: gpu.clone(),
            stage: compile(&source),
            source,
            recompiled: false,
            params,
            channels: Default::default(),
            loading: None,
            problems: Vec::new(),
            released: false,
            adjust: opts.adjust,
            blur: None,
            audio: [0.0; 4],
            size,
            monitor_origin: (opts.monitor_x, opts.monitor_y),
            governor,
            auto_downgrade: opts.auto_downgrade,
            dirty: true,
            cursor: (0, 0),
            cursor_moved: now,
            cpu_time: Duration::ZERO,
            start: now,
            last: now,
            next: now,
            paused_at: None,
            paused_total: Duration::ZERO,
            frame: 0,
            meter: FrameMeter::default(),
        })
    }

    /// Set the parameters of `Source::params`; the others get their default.
    /// Call `frame` soon afterwards.
    pub fn set_params(&mut self, values: &Values) {
        if let Some(b) = &self.params {
            self.gpu.write(b, &pack(&self.source.params, values));
            self.dirty = true;
        }
    }

    /// The channels with the sound, and whether the shader reads the levels too.
    fn sound_inputs(&self) -> (Vec<usize>, bool) {
        let Stage::Ready(r) = &self.stage else { return (Vec::new(), false) };
        (channels::sounds(&self.source.channels, r.reads.channels).map(|(i, _)| i).collect(), r.reads.audio)
    }

    /// Take over the pictures that are decoded. False while some are missing.
    fn load_channels(&mut self) -> bool {
        while let Some(rx) = &self.loading {
            let (i, picture) = match rx.try_recv() {
                Ok(p) => p,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {
                    self.loading = None;
                    break;
                }
            };
            let Some(input) = &self.source.channels[i] else { continue };
            match picture.and_then(|p| channels::connect(&self.gpu, input, &p).map_err(|e| e.to_string())) {
                Ok(c) => self.channels[i] = Some(c),
                Err(e) => {
                    log::warn!("iChannel{i}: {e}");
                    self.problems.push(format!("iChannel{i}: {e}"));
                }
            }
        }
        true
    }

    /// Get what the shader reads as channels. Pictures arrive a little later.
    fn connect_channels(&mut self, reads: [bool; CHANNELS]) {
        self.problems.clear();
        let loading = channels::load(&self.source.channels, reads, self.size.0.max(self.size.1));
        self.loading = loading.inspect_err(|e| log::warn!("shader pictures: {e}")).ok();
        for (i, input) in channels::sounds(&self.source.channels, reads) {
            self.channels[i] = channels::connect_sound(&self.gpu, input).inspect_err(|e| log::warn!("iChannel{i}: {e}")).ok();
        }
    }

    /// Time starts with the first frame.
    fn begin(&mut self, now: Instant) {
        (self.start, self.last, self.next, self.paused_total) = (now, now, now, Duration::ZERO);
        self.paused_at = self.paused_at.map(|_| now);
    }

    fn apply_scale(&mut self) {
        if let Err(e) = self.surface.resize(scaled(self.size, self.governor.quality().render_scale)) {
            log::warn!("shader resize: {e}");
        }
        self.fit_blur();
        self.dirty = true;
    }

    fn fit_blur(&mut self) {
        if self.released {
            return;
        }
        Blur::fit(&mut self.blur, &self.gpu, self.surface.size(), self.adjust.blur);
    }

    /// Where the shader draws: into the surface, or a texture to blur.
    fn target(&self) -> Result<Target, String> {
        self.blur.as_ref().map_or_else(|| self.surface.target().map_err(|e| e.to_string()), |b| Ok(b.target().clone()))
    }

    fn uniforms(&self, now: Instant, (width, height): (u32, u32)) -> FrameUniforms {
        let time = (now - self.start).saturating_sub(self.paused_total).as_secs_f32();
        let scale = width as f32 / self.size.0 as f32;
        let mouse_x = (self.cursor.0 - self.monitor_origin.0) as f32 * scale;
        let mouse_y = height as f32 - (self.cursor.1 - self.monitor_origin.1) as f32 * scale;
        let t = unsafe { GetLocalTime() };
        let since_midnight = Duration::from_secs(u64::from(t.wHour) * 3600 + u64::from(t.wMinute) * 60 + u64::from(t.wSecond))
            + Duration::from_millis(u64::from(t.wMilliseconds));
        FrameUniforms {
            resolution: [width as f32, height as f32, 1.0],
            time,
            mouse: [mouse_x, mouse_y, 0.0, 0.0],
            time_delta: (now - self.last).as_secs_f32(),
            frame: self.frame,
            frame_rate: self.governor.quality().fps as f32,
            pad: 0.0,
            date: shader_date(t.wYear, t.wMonth, t.wDay, since_midnight),
        }
    }

    fn extras(&self) -> Extras {
        let resolution = |c: &Channel| {
            let (w, h) = c.texture.size();
            [w as f32, h as f32, 1.0, 0.0]
        };
        Extras {
            adjust: self.adjust.uniform(),
            audio: self.audio,
            channel_resolution: std::array::from_fn(|i| self.channels[i].as_ref().map_or([0.0; 4], resolution)),
        }
    }

    fn render(&mut self, now: Instant) -> Result<(), String> {
        let target = self.target()?;
        let u = self.uniforms(now, target.size);
        let Stage::Ready(r) = &self.stage else { return Ok(()) };
        self.gpu.write(&r.uniforms, u.as_bytes());
        self.gpu.write(&r.extras, self.extras().as_bytes());
        let mut samplers = [None, None, None, None];
        for (slot, c) in samplers.iter_mut().zip(&self.channels) {
            // A shader may use a channel nothing is connected to: it reads black.
            let kind = c.as_ref().map_or(Sampler::default(), |c| c.sampler);
            *slot = Some(self.gpu.sampler(kind).map_err(|e| e.to_string())?);
        }
        let pass = Pass {
            shader: &r.shader,
            constants: [Some(r.uniforms.clone()), Some(r.extras.clone()), self.params.clone()],
            textures: std::array::from_fn(|i| self.channels[i].as_ref().map(|c| c.texture.view().clone())),
            samplers,
        };
        if let Some(t) = &mut self.timer {
            t.begin(&self.gpu);
        }
        let blur = || self.blur.as_ref().map_or(Ok(()), |b| b.finish(&self.gpu, &self.surface));
        let drawn = self.gpu.draw(&target.view, target.area(), &pass).and_then(|()| blur());
        if let Some(t) = &mut self.timer {
            t.end(&self.gpu);
        }
        drawn?;
        self.surface.present().map_err(|e| e.to_string())?;
        self.meter.frame(now, self.governor.frame_budget());
        if !r.reads.animated() {
            self.meter.rest();
        }
        self.frame = self.frame.wrapping_add(1);
        self.last = now;
        self.dirty = false;
        Ok(())
    }

    fn start(&mut self, c: Compiled) {
        let made = self.gpu.pixel_shader(&c.code).and_then(|shader| {
            let buffer = |size| self.gpu.constants(size).map_err(|e| e.to_string());
            Ok(Ready { shader, uniforms: buffer(std::mem::size_of::<FrameUniforms>())?, extras: buffer(Extras::SIZE)?, reads: c.reads })
        });
        self.stage = match made {
            Ok(r) => {
                self.connect_channels(r.reads.channels);
                Stage::Ready(r)
            }
            Err(e) if self.recompiled || self.gpu.is_lost() => Stage::Failed(e),
            Err(e) => {
                log::warn!("compiled shader refused, compiling again: {e}");
                hlsl::forget(&c.key);
                self.recompiled = true;
                compile(&self.source)
            }
        };
    }

    /// Feed the governor with the frame that was just finished.
    fn record(&mut self, gpu_time: Option<Duration>) {
        let took = std::mem::take(&mut self.cpu_time).max(gpu_time.unwrap_or_default());
        if took.is_zero() {
            return;
        }
        self.meter.work(took);
        if !self.auto_downgrade {
            return;
        }
        match self.governor.record(took) {
            Some(Change::RenderScale { from, to }) => {
                log::info!("governor: render scale {:.0}% -> {:.0}%", from * 100.0, to * 100.0);
                self.apply_scale();
            }
            Some(Change::Fps { from, to }) => log::info!("governor: fps {from} -> {to}"),
            None => {}
        }
    }

    fn watch_cursor(&mut self, now: Instant) -> bool {
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() || (p.x, p.y) == self.cursor {
            return false;
        }
        self.cursor = (p.x, p.y);
        self.cursor_moved = now;
        true
    }
}

fn scaled(size: (u32, u32), scale: f32) -> (u32, u32) {
    let scale = scale.clamp(0.25, 1.0);
    (((size.0 as f32 * scale) as u32).max(1), ((size.1 as f32 * scale) as u32).max(1))
}

impl Renderer for ShaderRenderer {
    fn kind(&self) -> Option<Kind> {
        Some(Kind::Shader)
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
        self.apply_scale();
    }

    fn set_paused(&mut self, paused: bool) {
        let now = Instant::now();
        match (paused, self.paused_at) {
            (true, None) => {
                self.paused_at = Some(now);
                self.meter.rest();
            }
            (false, Some(at)) => {
                self.paused_total += now - at;
                self.paused_at = None;
                self.last = now;
                self.next = now;
                self.dirty = true;
                if std::mem::take(&mut self.released) {
                    self.fit_blur();
                    if let Stage::Ready(r) = &self.stage {
                        self.connect_channels(r.reads.channels);
                    }
                }
            }
            _ => {}
        }
    }

    fn rest(&mut self) {
        let has_textures = self.blur.is_some() || self.channels.iter().any(Option::is_some);
        if self.paused_at.is_some() && self.ready() && self.loading.is_none() && has_textures {
            (self.blur, self.channels) = (None, Default::default());
            self.released = true;
        }
    }

    fn released(&self) -> bool {
        self.released
    }

    fn frame(&mut self, now: Instant) -> Option<Instant> {
        if let Stage::Compiling(rx) = &self.stage {
            match rx.try_recv() {
                Ok(Ok(c)) => {
                    self.start(c);
                    self.fit_blur();
                    self.begin(now);
                }
                Ok(Err(e)) => self.stage = Stage::Failed(e),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.stage = Stage::Failed("the shader compiler stopped".into()),
            }
        }
        let reads = match &self.stage {
            Stage::Ready(r) => r.reads,
            Stage::Compiling(_) => return Some(now + COMPILE_POLL),
            Stage::Failed(_) => return None,
        };
        if self.loading.is_some() {
            if !self.load_channels() {
                return Some(now + COMPILE_POLL);
            }
            // After a pause it goes on where it was.
            if self.frame == 0 {
                self.begin(now);
            }
        }
        // A wallpaper that starts paused still shows its first frame.
        if self.gpu.is_lost() || (self.paused_at.is_some() && self.ready()) {
            return None;
        }
        if now < self.next {
            return Some(self.next);
        }
        if let Some(t) = &mut self.timer {
            match t.finished(&self.gpu) {
                Finished::NotYet => return Some(now + LATE_POLL),
                Finished::Yes(time) => self.record(time),
            }
        }
        let moved = reads.mouse && self.watch_cursor(now);
        let budget = self.governor.frame_budget();
        if !(reads.animated() || moved || self.dirty) {
            // Nothing changed, so the picture on the screen is still right.
            let wait = if now - self.cursor_moved < Duration::from_secs(1) { budget } else { budget.max(CURSOR_POLL) };
            return reads.mouse.then(|| now + wait);
        }
        let started = Instant::now();
        if let Err(e) = self.render(now) {
            log::warn!("shader frame: {e}");
        }
        self.cpu_time = started.elapsed();
        // Schedule from the previous deadline to keep a steady cadence.
        self.next = (self.next + budget).max(now + budget / 4);
        (reads.animated() || reads.mouse || self.dirty).then_some(self.next)
    }

    fn update(&mut self, opts: &RenderOptions) {
        let mut changed = self.governor.set_limits(opts.fps, opts.render_scale);
        if self.auto_downgrade && !opts.auto_downgrade {
            changed |= self.governor.reset();
        }
        self.auto_downgrade = opts.auto_downgrade;
        self.monitor_origin = (opts.monitor_x, opts.monitor_y);
        changed |= self.adjust.blur != opts.adjust.blur;
        self.dirty |= self.adjust != opts.adjust;
        self.adjust = opts.adjust;
        if changed {
            self.apply_scale();
        }
    }

    fn set_display(&mut self, _display: &Display, opts: &RenderOptions) {
        // Only the resolution matters here, and it is part of the render scale.
        self.update(opts);
    }

    fn wants_sound(&self) -> bool {
        self.paused_at.is_none() && matches!(self.sound_inputs(), (c, levels) if levels || !c.is_empty())
    }

    fn set_sound(&mut self, sound: &Sound) {
        let (inputs, levels) = self.sound_inputs();
        for c in inputs.into_iter().filter_map(|i| self.channels[i].as_ref()) {
            self.dirty = true;
            if let Err(e) = channels::write_sound(&self.gpu, c, sound) {
                log::warn!("sound: {e}");
            }
        }
        self.dirty |= levels && self.audio != sound.levels;
        self.audio = sound.levels;
    }

    fn set_manifest(&mut self, manifest: &Manifest) {
        self.set_params(&manifest.values);
    }

    fn health(&self) -> Health {
        match &self.stage {
            _ if self.gpu.is_lost() => Health::DeviceLost,
            Stage::Failed(e) => Health::Failed(e.clone()),
            _ => Health::Ok,
        }
    }

    fn stats(&self, monitor: usize) -> Option<FrameStats> {
        Some(self.meter.stats(monitor, self.surface.size(), Instant::now()))
    }

    fn ready(&self) -> bool {
        self.frame != 0
    }

    fn show_again(&self) {
        let _ = self.surface.present();
    }

    fn status(&self) -> String {
        let q = self.governor.quality();
        match &self.stage {
            Stage::Failed(e) => tr!("error: {e}", "galat: {e}"),
            Stage::Ready(_) if !self.problems.is_empty() => self.problems.join("; "),
            _ if self.paused_at.is_some() => tr!("paused", "dijeda"),
            Stage::Compiling(_) => tr!("preparing the shader", "menyiapkan shader"),
            Stage::Ready(r) if !r.reads.animated() => tr!("still picture, scale {:.0}%", "gambar diam, skala {:.0}%", q.render_scale * 100.0),
            Stage::Ready(_) => tr!("{} fps, scale {:.0}%", "{} fps, skala {:.0}%", q.fps, q.render_scale * 100.0),
        }
    }
}
