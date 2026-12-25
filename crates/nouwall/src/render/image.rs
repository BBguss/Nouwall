//! Pictures: one on its own, or a slideshow from a folder.
//!
//! Files are decoded on a worker thread, no larger than the monitor needs. A
//! picture that does not move is drawn once and its memory is given back; a
//! slideshow keeps one picture, and the next one from a moment before it is due
//! until the fade is over.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use nouwall_core::picture::{self, Picture};
use nouwall_core::slideshow::Slides;
use nouwall_core::stats::{FrameMeter, FrameStats};
use nouwall_core::timing::PlayClock;
use nouwall_core::{fade, tr, Adjust, Display, Kind, Manifest, Motion, Slideshow, Step};
use windows::Win32::Foundation::HWND;

use super::blur::Blur;
use super::gpu::{Gpu, PixelFormat, Surface, Texture};
use super::{Health, RenderOptions, Renderer};
use crate::commands::unix_now;
use crate::util::spawn_worker;

/// How often to look whether the worker is done.
const LOAD_POLL: Duration = Duration::from_millis(30);
/// The next picture of a slideshow is decoded this many seconds early.
const EARLY: u64 = 3;
/// A slow pan or zoom is smooth at this rate.
const MOTION_FPS: u32 = 30;
/// A picture that stands still stays in memory this long, so that settings can
/// be tried without decoding it again.
const KEEP: Duration = Duration::from_secs(10);

/// Where the pictures come from.
pub enum Source {
    File(PathBuf),
    /// The folder is inside the wallpaper, or `chosen` by the user.
    Folder { show: Slideshow, dir: PathBuf, chosen: Option<PathBuf> },
}

struct Shown {
    path: PathBuf,
    /// Size of the file, not of the texture.
    natural: (u32, u32),
    texture: Texture,
}

enum Answer {
    Slides(Option<Slides>),
    Picture { path: PathBuf, result: Result<(Picture, (u32, u32)), String> },
}

pub struct ImageRenderer {
    surface: Surface,
    gpu: Rc<Gpu>,
    size: (u32, u32),
    display: Display,
    motion: Motion,
    adjust: Adjust,
    blur: Option<Blur>,
    fps: u32,
    fade: Duration,
    /// The picture that should be on the screen.
    want: Option<PathBuf>,
    current: Option<Shown>,
    next: Option<Shown>,
    /// When `next` started to cover `current`.
    fading: Option<Instant>,
    slides: Option<Slides>,
    worker: Option<Receiver<Answer>>,
    clock: PlayClock,
    dirty: bool,
    last_change: Instant,
    due: Instant,
    meter: FrameMeter,
    failed: Option<String>,
}

fn start(work: impl FnOnce() -> Answer + Send + 'static) -> Result<Receiver<Answer>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let run = move || {
        let _ = tx.send(work());
    };
    spawn_worker("picture", run).map(|()| rx).map_err(|e| e.to_string())
}

impl ImageRenderer {
    /// Returns at once; the picture appears when it is decoded.
    pub fn new(gpu: &Rc<Gpu>, hwnd: HWND, size: (u32, u32), source: Source, manifest: &Manifest, opts: RenderOptions) -> windows::core::Result<Self> {
        let size = (size.0.max(1), size.1.max(1));
        let display = manifest.display.sanitized();
        let now = Instant::now();
        let mut r = Self {
            surface: Surface::new(gpu, hwnd, display.render_size(size))?,
            gpu: gpu.clone(),
            size,
            display,
            motion: manifest.motion,
            adjust: opts.adjust,
            blur: None,
            fps: opts.fps,
            fade: opts.fade,
            want: None,
            current: None,
            next: None,
            fading: None,
            slides: None,
            worker: None,
            clock: PlayClock::new(now),
            dirty: true,
            last_change: now,
            due: now,
            meter: FrameMeter::default(),
            failed: None,
        };
        match source {
            Source::File(path) => r.want = Some(path),
            Source::Folder { show, dir, chosen } => {
                let open = move || Answer::Slides(Slides::open(&show, &dir, chosen.as_deref(), unix_now()));
                r.watch(start(open));
            }
        }
        Ok(r)
    }

    fn watch(&mut self, started: Result<Receiver<Answer>, String>) {
        match started {
            Ok(rx) => self.worker = Some(rx),
            Err(e) => self.failed = Some(e),
        }
    }

    fn load(&mut self, path: &Path) {
        let (path, display, motion, size) = (path.to_path_buf(), self.display, self.motion, self.size);
        self.watch(start(move || {
            let mut natural = (0, 0);
            let picture = picture::load(&path, |source| {
                natural = source;
                picture::needed(&display, &motion, source, size)
            });
            Answer::Picture { path, result: picture.map(|p| (p, natural)) }
        }));
    }

    fn seconds(&self, now: Instant) -> u64 {
        self.clock.elapsed(now).as_secs()
    }

    /// Take over what the worker finished.
    fn receive(&mut self, now: Instant) {
        let Some(rx) = &self.worker else { return };
        let answer = match rx.try_recv() {
            Ok(a) => a,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.worker = None;
                self.failed = Some(tr!("the picture could not be read", "gambar tidak bisa dibaca"));
                return;
            }
        };
        self.worker = None;
        match answer {
            Answer::Slides(slides) => {
                self.want = slides.as_ref().and_then(Slides::current);
                self.slides = slides;
                if self.want.is_none() {
                    self.failed = Some(tr!("there are no pictures in the folder", "tidak ada gambar di folder"));
                }
            }
            Answer::Picture { path, result } => match result.and_then(|(p, natural)| self.upload(&p, &path, natural)) {
                Ok(shown) if self.current.as_ref().is_none_or(|c| c.path == path) => {
                    self.current = Some(shown);
                    self.touch(now);
                }
                Ok(shown) => self.next = Some(shown),
                Err(e) => self.skip(&path, e, now),
            },
        }
    }

    fn upload(&self, p: &Picture, path: &Path, natural: (u32, u32)) -> Result<Shown, String> {
        let make = || {
            let texture = self.gpu.texture((p.width, p.height), PixelFormat::Rgba8, false)?;
            self.gpu.upload(&texture, &p.rgba, p.width * 4)?;
            Ok(Shown { path: path.into(), natural, texture })
        };
        make().map_err(|e: windows::core::Error| e.to_string())
    }

    /// Go on without a picture that cannot be shown.
    fn skip(&mut self, path: &Path, problem: String, now: Instant) {
        log::warn!("picture {}: {problem}", path.display());
        let seconds = self.seconds(now);
        let left = self.slides.as_mut().and_then(|s| {
            s.drop_broken(path, seconds);
            s.current()
        });
        if left.is_none() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.failed = Some(format!("{name}: {problem}"));
        }
        self.want = left;
    }

    /// Something changed that the next frame has to show.
    fn touch(&mut self, now: Instant) {
        self.dirty = true;
        self.last_change = now;
        self.due = now;
    }

    /// Whether the decoded picture has fewer pixels than the settings ask for now.
    fn too_small(&self, shown: &Shown) -> bool {
        let needed = picture::needed(&self.display, &self.motion, shown.natural, self.size);
        needed.0 > shown.texture.size().0 + 1 || needed.1 > shown.texture.size().1 + 1
    }

    /// Go on when a picture was visible long enough.
    fn follow_slides(&mut self, now: Instant) {
        let seconds = self.seconds(now);
        let Some(slides) = &mut self.slides else { return };
        if self.fading.is_none() && slides.remaining(seconds) == Some(0) {
            self.want = slides.step(Step::Next, seconds);
        }
    }

    /// Decode what is missing. One at a time, so there are never more than two.
    fn load_missing(&mut self, now: Instant) {
        if self.worker.is_some() || self.fading.is_some() {
            return;
        }
        let Some(want) = self.want.clone() else { return };
        let shows = |s: &Option<Shown>| s.as_ref().is_some_and(|s| s.path == want);
        if !shows(&self.current) && self.current.is_some() {
            if shows(&self.next) {
                self.fading = Some(now);
                self.touch(now);
            } else {
                self.next = None;
                self.load(&want);
            }
            return;
        }
        // The picture itself: it was given back, or is too small for the settings.
        let reload = match &self.current {
            Some(c) => self.too_small(c),
            None => self.dirty,
        };
        if reload {
            return self.load(&want);
        }
        let seconds = self.seconds(now);
        let soon = self.slides.as_mut().filter(|s| s.remaining(seconds).is_some_and(|r| r <= EARLY)).and_then(Slides::upcoming);
        if let Some(path) = soon.filter(|p| self.next.as_ref().is_none_or(|n| n.path != *p)) {
            self.next = None;
            self.load(&path);
        }
    }

    fn draw(&mut self, now: Instant) -> Result<(), String> {
        Blur::fit(&mut self.blur, &self.gpu, self.surface.size(), self.adjust.blur);
        let Some(current) = &self.current else { return Ok(()) };
        let at = self.motion.at(self.display, self.clock.elapsed(now).as_secs_f64());
        // Bars around a picture come out black by themselves.
        let place = |s: &Shown| at.place(s.natural, self.size).map_or([2.0, 2.0, 0.0, 0.0], |p| p.map());
        // Without a fade while paused: nothing moves then.
        let total = if self.clock.is_paused() { Duration::ZERO } else { self.fade };
        let share = self.fading.map_or(0.0, |since| fade::progress(now - since, total));
        let first = (&current.texture, place(current));
        let second = self.next.as_ref().filter(|_| self.fading.is_some()).map(|n| (&n.texture, place(n)));
        let target = match &self.blur {
            Some(b) => b.target().clone(),
            None => self.surface.target().map_err(|e| e.to_string())?,
        };
        self.gpu.draw_pictures(&target, first, second, share, self.adjust.uniform())?;
        if let Some(b) = &self.blur {
            b.finish(&self.gpu, &self.surface)?;
        }
        self.surface.present().map_err(|e| e.to_string())?;
        if self.fading.is_some() && share >= 1.0 {
            self.fading = None;
            self.current = self.next.take();
        }
        Ok(())
    }

    fn frame_time(&self) -> Duration {
        let fps = if self.fading.is_some() { self.fps } else { self.fps.min(MOTION_FPS) };
        Duration::from_secs(1) / fps.max(1)
    }

    /// When something happens without a change of settings.
    fn next_event(&self, now: Instant) -> Option<Instant> {
        let slides = self.slides.as_ref().and_then(|s| s.remaining(self.seconds(now)));
        let early = if self.next.is_none() { EARLY } else { 0 };
        let change = slides.map(|s| now + Duration::from_secs(s.saturating_sub(early).max(1)));
        let give_back = self.current.is_some() && self.slides.is_none();
        change.into_iter().chain(give_back.then(|| self.last_change + KEEP)).min()
    }

    fn redraw(&mut self) {
        if let Err(e) = self.surface.resize(self.display.render_size(self.size)) {
            log::warn!("picture resize: {e}");
        }
        self.touch(Instant::now());
    }
}

impl Renderer for ImageRenderer {
    fn kind(&self) -> Option<Kind> {
        Some(Kind::Image)
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width.max(1), height.max(1));
        self.redraw();
    }

    fn set_paused(&mut self, paused: bool) {
        self.clock.set_paused(Instant::now(), paused);
        self.meter.rest();
        // `rest` gave it back, and it is needed to go on.
        self.dirty |= !paused && self.current.is_none() && (self.slides.is_some() || self.motion.is_moving());
    }

    fn rest(&mut self) {
        // Not while something still has to be drawn.
        if self.worker.is_none() && !self.dirty && self.fading.is_none() {
            (self.current, self.next, self.blur) = (None, None, None);
        }
    }

    fn frame(&mut self, now: Instant) -> Option<Instant> {
        self.receive(now);
        if self.failed.is_some() || self.gpu.is_lost() {
            return None;
        }
        // A wallpaper that starts paused still shows its picture, and settings
        // changed during a pause show at once.
        let paused = self.clock.is_paused();
        if !paused {
            self.follow_slides(now);
        }
        let behind = self.current.as_ref().is_some_and(|c| Some(&c.path) != self.want.as_ref());
        if !paused || self.dirty || behind {
            self.load_missing(now);
        }
        let moving = self.fading.is_some() || (!paused && self.motion.is_moving());
        if self.current.is_some() && (self.dirty || moving) && now >= self.due {
            let started = Instant::now();
            if let Err(e) = self.draw(now) {
                self.failed = Some(e);
            }
            self.meter.work(started.elapsed());
            self.meter.frame(now, self.frame_time());
            if !moving {
                self.meter.rest();
            }
            self.dirty = false;
            self.due = (self.due + self.frame_time()).max(now + self.frame_time() / 4);
        }
        if self.worker.is_some() {
            return Some(if moving { self.due.min(now + LOAD_POLL) } else { now + LOAD_POLL });
        }
        if moving {
            return Some(self.due);
        }
        if paused {
            return None;
        }
        if self.slides.is_none() && now >= self.last_change + KEEP {
            (self.current, self.blur) = (None, None);
        }
        self.next_event(now)
    }

    fn step(&mut self, step: Step) -> bool {
        let seconds = self.seconds(Instant::now());
        let Some(path) = self.slides.as_mut().and_then(|s| s.step(step, seconds)) else { return false };
        self.want = Some(path);
        self.touch(Instant::now());
        true
    }

    fn update(&mut self, opts: &RenderOptions) {
        (self.fps, self.fade) = (opts.fps, opts.fade);
        if self.adjust != opts.adjust {
            self.adjust = opts.adjust;
            self.touch(Instant::now());
        }
    }

    fn set_display(&mut self, display: &Display, _opts: &RenderOptions) {
        let display = display.sanitized();
        if self.display != display {
            self.display = display;
            self.redraw();
        }
    }

    fn set_manifest(&mut self, manifest: &Manifest) {
        if self.motion != manifest.motion {
            self.motion = manifest.motion;
            self.touch(Instant::now());
        }
    }

    fn health(&self) -> Health {
        match &self.failed {
            _ if self.gpu.is_lost() => Health::DeviceLost,
            Some(e) => Health::Failed(e.clone()),
            None => Health::Ok,
        }
    }

    fn stats(&self, monitor: usize) -> Option<FrameStats> {
        Some(self.meter.stats(monitor, self.surface.size(), Instant::now()))
    }

    fn released(&self) -> bool {
        self.clock.is_paused() && self.ready() && self.current.is_none()
    }

    fn ready(&self) -> bool {
        self.meter.count() != 0
    }

    fn show_again(&self) {
        let _ = self.surface.present();
    }

    fn status(&self) -> String {
        let (w, h) = self.surface.size();
        match (&self.failed, &self.slides) {
            (Some(e), _) => tr!("error: {e}", "galat: {e}"),
            _ if !self.ready() => tr!("loading", "memuat"),
            (_, Some(s)) => tr!("picture {} of {}, {w}x{h}", "gambar {} dari {}, {w}x{h}", s.position(), s.len()),
            _ => tr!("picture, {w}x{h}", "gambar, {w}x{h}"),
        }
    }
}
