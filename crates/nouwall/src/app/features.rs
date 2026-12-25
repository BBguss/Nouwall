//! Playlists, schedule, per-app rules, hotkeys, live reload, saved frames and
//! file jobs, plugged into the engine. The decisions themselves are in
//! `nouwall_core`; this is the glue.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use nouwall_core::package::title_from;
use nouwall_core::place::Place;
use nouwall_core::shader_job::Answer;
use nouwall_core::shader_source::reads_audio_levels;
use nouwall_core::watch::Watch;
use nouwall_core::{
    search, status::Decoder, write_atomic, Adjust, Director, HotkeyProblem, MonitorStatus, Motion, Param, Playback, Playlist, Query, Recent, ShaderError,
    Showing, Slideshow, Status, Step, Values,
};
use serde::de::DeserializeOwned;

use super::*;
use crate::commands::Shader;
use crate::render::compile;
use crate::{environment, hotkeys, stills};

mod page;

/// How often a running import or export reports.
const REPORT: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct Features {
    director: Director,
    /// The director as last written to disk.
    rotation: String,
    /// Decision per monitor index.
    showing: BTreeMap<usize, Showing>,
    recent: Recent,
    hotkey_problems: Vec<HotkeyProblem>,
    /// Files of the shaders on screen, by library id.
    watches: BTreeMap<String, Watch>,
    shader_errors: BTreeMap<String, Vec<ShaderError>>,
    /// When a shader was reloaded because its files changed, in Unix seconds.
    reloaded: BTreeMap<String, u64>,
    shaders: BTreeMap<String, ShaderFacts>,
    /// Edited shaders that are being compiled, with the number of the edit.
    checks: BTreeMap<String, (u64, compile::Job)>,
    edits: u64,
    /// Set to stop the import or export that is running.
    job: Option<Arc<AtomicBool>>,
    /// Where the settings page goes when it asks for the state the first time.
    pub(super) place: Option<Place>,
}

/// What the settings page needs to know about a shader, from its files.
struct ShaderFacts {
    params: Vec<Param>,
    /// Pictures and sound for the preview.
    channels: [Option<channels::Preview>; channels::COUNT],
    /// It moves with the sound the computer plays.
    sound: bool,
}

impl ShaderFacts {
    fn read(e: &Entry) -> Option<Self> {
        let shader = Shader::read(e).ok()?;
        let channels = channels::previews(&e.dir, &e.manifest.channels);
        let heard = channels.iter().flatten().any(|c| c.file.is_none());
        Some(Self { sound: heard || reads_audio_levels(&shader.source), params: shader.params, channels })
    }
}

impl Features {
    pub(super) fn load() -> Self {
        let rotation = std::fs::read_to_string(paths::rotation_file()).unwrap_or_default();
        let recent = std::fs::read_to_string(paths::recent_file()).unwrap_or_default();
        Self { director: Director::parse(&rotation), rotation, recent: Recent::parse(&recent), ..Self::default() }
    }

    /// The latest decision for a monitor.
    pub(super) fn showing(&self, monitor: usize) -> Option<&Showing> {
        self.showing.get(&monitor)
    }

    pub(super) fn wallpaper(&self, monitor: usize) -> Option<&str> {
        self.showing(monitor)?.wallpaper.as_deref()
    }

    pub(super) fn muted(&self, monitor: usize) -> bool {
        self.showing(monitor).is_some_and(|s| s.muted)
    }

    /// Hotkeys that do not work, with the reason.
    pub(super) fn hotkey_problems(&self) -> &[HotkeyProblem] {
        &self.hotkey_problems
    }

    /// Remember why the new version of a wallpaper is not used.
    pub(super) fn keep_error(&mut self, id: String, message: String) {
        self.shader_errors.insert(id, vec![ShaderError::whole(message)]);
    }

    /// An import or export is running.
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Read every shader once per library scan.
    pub(super) fn read_shaders(&mut self, entries: &[Entry]) {
        let shaders = entries.iter().filter(|e| e.manifest.kind == Kind::Shader);
        self.shaders = shaders.filter_map(|e| Some((e.id.clone(), ShaderFacts::read(e)?))).collect();
    }

    /// What the settings page needs to know about a wallpaper on top of the basics.
    pub(super) fn describe(&self, e: &Entry) -> Value {
        let (m, shader) = (&e.manifest, self.shaders.get(&e.id));
        json!({
            "tags": m.tags,
            "favourite": m.favourite,
            "added": m.added,
            "used": self.recent.last_used(&e.id),
            "adjust": m.adjust,
            "can_adjust": Adjust::supported(m.kind).colours,
            "can_blur": Adjust::supported(m.kind).blur,
            "playback": m.playback,
            "motion": m.motion,
            "slideshow": m.slideshow,
            "params": shader.map(|s| &s.params),
            "channels": shader.map(|s| &s.channels),
            "sound": shader.is_some_and(|s| s.sound),
            "values": m.values,
            "errors": self.shader_errors.get(&e.id),
            "reloaded": self.reloaded.get(&e.id),
        })
    }
}

/// An IPC argument as the type the command needs.
fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(args.get(name).cloned().unwrap_or_default()).map_err(|e| format!("{name}: {e}"))
}

impl App {
    /// Work out what every monitor should show now.
    pub(super) fn decide(&mut self) {
        let now = environment::moment(&self.config);
        let exists = |id: &str| self.entries.iter().any(|e| e.id == id);
        let director = &mut self.features.director;
        let all = &self.hw.monitors;
        // A playlist waits while nobody can see it.
        let showing = self.hosts.iter().map(|h| (h.monitor.index, director.decide(&self.config, &h.monitor, all, &now, h.paused.is_none(), &exists)));
        self.features.showing = showing.collect();
        self.save_rotation();
    }

    fn save_rotation(&mut self) {
        let text = self.features.director.to_toml();
        if text != self.features.rotation {
            if let Err(e) = write_atomic(&paths::rotation_file(), text.as_bytes()) {
                log::warn!("rotation.toml: {e}");
            }
            self.features.rotation = text;
        }
    }

    /// Remember when a wallpaper came to a monitor. Saves once per change.
    pub(super) fn note_used(&mut self) {
        let shown = self.hosts.iter().filter_map(|h| h.wallpaper.as_deref());
        let recent = &mut self.features.recent;
        if recent.note(shown, commands::unix_now(), |id| self.entries.iter().any(|e| e.id == id)) {
            if let Err(e) = write_atomic(&paths::recent_file(), recent.to_toml().as_bytes()) {
                log::warn!("recent.toml: {e}");
            }
        }
    }

    /// Called with every tick of the engine.
    pub(super) fn features_tick(&mut self) {
        self.tell_view();
        self.live_reload();
        let muted = |app: &App| app.hosts.iter().map(|h| app.features.muted(h.monitor.index)).collect::<Vec<_>>();
        let before = muted(self);
        self.decide();
        // Nobody sees the change behind a game or on a locked screen: wait.
        let hidden = |h: &Host| h.paused.as_ref().is_some_and(|p| p.hidden);
        if self.hosts.iter().any(|h| !hidden(h) && h.wallpaper.as_deref() != self.features.wallpaper(h.monitor.index)) {
            self.load_wallpapers(false);
            self.refresh_tray();
            self.push_state();
        }
        if muted(self) != before {
            self.update_renderers();
        }
    }

    /// Take over rules, playlists and hotkeys after the settings changed.
    pub(super) fn apply_rules(&mut self) {
        self.features.director.prune(&self.config);
        self.features.hotkey_problems = hotkeys::register(self.controller, &self.config.hotkeys);
    }

    pub(super) fn feature_problems(&self) -> Vec<String> {
        let f = &self.features;
        let mut out: Vec<String> = f.hotkey_problems().iter().map(ToString::to_string).collect();
        out.extend(self.config.rule_problems());
        for (id, errors) in &f.shader_errors {
            if let Some(e) = errors.first() {
                out.push(tr!("Shader \"{id}\", {e}", "Shader \"{id}\", {e}"));
            }
        }
        out
    }

    /// The user chose something for `target`: that wins over a schedule rule
    /// which is active right now.
    pub(super) fn picked(&mut self, target: &MonitorTarget) {
        self.features.director.picked(&self.config, target, &self.hw.monitors, &environment::moment(&self.config));
    }

    /// Next or previous wallpaper of the playlists on `target`.
    pub(super) fn step(&mut self, step: Step, target: &MonitorTarget) -> bool {
        let exists = |id: &str| self.entries.iter().any(|e| e.id == id);
        let now = environment::moment(&self.config);
        // One wallpaper over all monitors is the one of the first.
        let target = if self.spanned { &MonitorTarget::Index(0) } else { target };
        let moved = self.features.director.step(&self.config, target, &self.hw.monitors, step, &now, &exists);
        if moved {
            self.load_wallpapers(false);
            self.refresh_tray();
            self.push_state();
            return true;
        }
        let mut stepped = false;
        for host in self.hosts.iter_mut().filter(|h| target.matches(h.monitor.index)) {
            if host.renderer.as_mut().is_some_and(|r| r.step(step)) {
                (host.next, stepped) = (Some(Instant::now()), true);
            }
        }
        if !stepped {
            log::info!("{step:?}: no playlist or slideshow is running");
        }
        stepped
    }

    /// Commands from `nouwallctl` and hotkeys. False when it is not one of these.
    pub(super) fn feature_control(&mut self, cmd: &str, rest: Option<&str>) -> bool {
        let target = || rest.and_then(|n| n.parse().ok()).map_or(MonitorTarget::ALL, MonitorTarget::Index);
        match cmd {
            "next" => drop(self.step(Step::Next, &target())),
            "previous" => drop(self.step(Step::Previous, &target())),
            "picked" => {
                self.picked(&target());
                self.load_wallpapers(false);
                let chosen: Vec<String> = self.hosts.iter().filter(|h| target().matches(h.monitor.index)).filter_map(|h| h.wallpaper.clone()).collect();
                chosen.iter().for_each(|id| self.try_again(id));
                self.push_state();
            }
            "status" => {
                // Only a number: it becomes part of a file name.
                if let Some(token) = rest.and_then(|t| t.parse::<u32>().ok()) {
                    let json = serde_json::to_vec(&self.status()).unwrap_or_default();
                    if let Err(e) = write_atomic(&paths::status_file(token), &json) {
                        log::error!("status: {e}");
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn status(&self) -> Status {
        let monitor = |m: &MonitorInfo| {
            let h = self.host_of(m.index)?;
            let entry = h.wallpaper.as_ref().and_then(|id| self.entries.iter().find(|e| e.id == *id));
            let showing = self.features.showing(h.monitor.index);
            Some(MonitorStatus {
                index: m.index,
                width: m.width,
                height: m.height,
                refresh_hz: m.refresh_hz,
                primary: m.primary,
                wallpaper: h.wallpaper.clone(),
                title: entry.map(|e| e.manifest.title.clone()),
                kind: entry.map(|e| e.manifest.kind),
                source: showing.map_or(nouwall_core::Source::None, |s| s.source.clone()),
                paused: h.paused.as_ref().map(|p| p.reason),
                paused_by: showing.and_then(|s| s.paused_by.clone()),
                released: h.renderer.as_ref().is_some_and(|r| r.released()),
                muted: showing.is_some_and(|s| s.muted),
                renderer: h.renderer.as_ref().map(|r| r.status()).unwrap_or_default(),
                decoder: entry.and_then(|e| e.manifest.video.as_ref()).and_then(|v| Decoder::of(v, &self.hw)),
                colour_pass: h.renderer.as_ref().is_some_and(|r| r.colour_pass()),
            })
        };
        Status {
            version: env!("CARGO_PKG_VERSION").into(),
            tier: self.report.tier,
            paused: self.user_paused,
            monitors: self.hw.monitors.iter().filter_map(monitor).collect(),
            problems: self.problems(),
            stats: self.stats(),
        }
    }

    // ---------- live reload ----------

    /// Watch the files of the shaders that are on screen now.
    pub(super) fn watch_shaders(&mut self) {
        let shown: Vec<&Entry> = self.entries.iter().filter(|e| self.hosts.iter().any(|h| h.wallpaper.as_ref() == Some(&e.id))).collect();
        let mut old = std::mem::take(&mut self.features.watches);
        for e in shown.into_iter().filter(|e| e.manifest.kind == Kind::Shader && e.entry_path().is_ok()) {
            let mut files = e.files();
            files.push(e.dir.join(nouwall_core::library::MANIFEST_FILE));
            let watch = old.remove(&e.id).filter(|w| w.files() == files).unwrap_or_else(|| Watch::new(files));
            self.features.watches.insert(e.id.clone(), watch);
        }
        let watches = &self.features.watches;
        self.features.checks.retain(|id, _| watches.contains_key(id));
    }

    fn live_reload(&mut self) {
        let now = Instant::now();
        let visible = |id: &String| self.hosts.iter().any(|h| h.paused.is_none() && h.wallpaper.as_ref() == Some(id));
        let watches = self.features.watches.iter_mut().filter(|(id, _)| visible(id));
        let changed: Vec<String> = watches.filter_map(|(id, w)| w.poll(now).then(|| id.clone())).collect();
        for id in changed {
            self.reload_shader(&id);
        }
        if self.features.watches.values().any(Watch::is_settling) {
            self.next_tick = self.next_tick.min(now + nouwall_core::watch::QUIET);
        }
    }

    /// Compile the edited shader while the running one goes on. A newer edit takes
    /// the place of one that is still being compiled.
    fn reload_shader(&mut self, id: &str) {
        self.features.checks.remove(id);
        self.features.edits += 1;
        let (edit, report) = (self.features.edits, self.reporter());
        let read = self.library.get(id).map_err(|e| e.to_string()).and_then(|e| Shader::read(&e));
        let started = read.and_then(|shader| {
            let (name, mistakes) = (id.to_string(), shader.mistakes.clone());
            compile::start(shader.full(), move |answer: Answer| {
                let errors: Vec<ShaderError> = mistakes.into_iter().chain(answer.err().unwrap_or_default()).collect();
                let finish = move |app: &mut App, errors| {
                    // What an older edit left behind means nothing any more.
                    if app.features.checks.get(&name).is_some_and(|(latest, _)| *latest == edit) {
                        app.shader_checked(&name, errors);
                    }
                };
                report(Done::then(finish, errors));
            })
        });
        match started {
            Ok(job) => drop(self.features.checks.insert(id.into(), (edit, job))),
            Err(e) => self.shader_checked(id, vec![ShaderError::whole(e)]),
        }
    }

    /// Show the edited shader, or keep the running one when it does not compile.
    fn shader_checked(&mut self, id: &str, errors: Vec<ShaderError>) {
        self.features.checks.remove(id);
        if errors.is_empty() {
            log::info!("{id} changed on disk, reloading");
            self.features.shader_errors.remove(id);
            self.features.reloaded.insert(id.into(), commands::unix_now());
            self.rescan_library();
            self.restart(id);
        } else {
            for e in &errors {
                log::warn!("{id}: {e}");
            }
            self.features.shader_errors.insert(id.into(), errors);
        }
        self.push_state();
    }

    /// The user wants to see a wallpaper, also when it is held back.
    pub(super) fn try_again(&mut self, id: &str) {
        if self.trials.try_again(id) {
            self.restart(id);
        }
    }

    /// Start a wallpaper again wherever it is showing.
    pub(super) fn restart(&mut self, id: &str) {
        for h in self.hosts.iter_mut().filter(|h| h.wallpaper.as_deref() == Some(id)) {
            h.restart = true;
        }
        self.load_wallpapers(false);
    }

    /// Take over a changed `wallpaper.toml` where the wallpaper is showing. Values,
    /// colours and placement change while it runs; anything else starts it again.
    pub(super) fn refresh_wallpaper(&mut self, id: &str) {
        let (Ok(new), Some(at)) = (self.library.get(id), self.entries.iter().position(|e| e.id == id)) else {
            return self.rescan_library();
        };
        let old = std::mem::replace(&mut self.entries[at], new);
        let new = self.entries[at].manifest.clone();
        // This is not an edit to reload.
        self.features.watches.remove(id);
        if old.manifest.restarts_for(&new) {
            self.rescan_library();
            return self.restart(id);
        }
        for i in 0..self.hosts.len() {
            if self.hosts[i].wallpaper.as_deref() != Some(id) {
                continue;
            }
            let opts = self.options(&self.hosts[i].monitor, Some(&new));
            if let Some(r) = self.hosts[i].renderer.as_mut() {
                r.update(&opts);
                r.set_display(&new.display.sanitized(), &opts);
                r.set_manifest(&new);
                self.hosts[i].next = Some(Instant::now());
            }
        }
        self.watch_shaders();
    }

    // ---------- work away from the engine loop ----------

    /// Commands that answer when their work is done. `None` for all others.
    pub(super) fn start_work(&mut self, id: u64, cmd: &str, args: &Value) -> Option<Result<(), String>> {
        Some(match cmd {
            "import" => self.import_dialog(id, false),
            "import_folder" => self.import_dialog(id, true),
            "slideshow_folder" => arg(args, "slideshow").and_then(|show| self.slideshow_dialog(id, show)),
            "export" => arg(args, "id").and_then(|wallpaper: String| self.export_dialog(id, &wallpaper)),
            "still_save" => self.in_background("still", move || Done::then(move |app, result| app.answer(id, result), stills::save(|_| ()))),
            "still_restore" => self.in_background("still", move || Done::then(move |app, result| app.answer(id, result), stills::restore())),
            _ => return self.start_page_work(id, cmd, args),
        })
    }

    fn answer(&mut self, id: u64, result: Result<impl serde::Serialize, String>) {
        self.reply(id, result.map(|v| json!(v)));
        self.push_state();
    }

    /// Send an event to the settings page, when it is open.
    pub(super) fn emit(&self, event: &str, data: &Value) {
        if let Some(s) = &self.settings {
            s.send(&format!("window.__nouwall && window.__nouwall.emit('{event}', {data})"));
        }
    }

    /// Run a file job. Only one at a time; the settings page gets `progress`
    /// events and can send `cancel`. `finish` is told whether that happened.
    fn start_job<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut dyn FnMut(&str, u64, u64) -> bool) -> T + Send + 'static,
        finish: impl FnOnce(&mut App, T, bool) + Send + 'static,
    ) -> Result<(), String> {
        if self.features.job.is_some() {
            return Err(tr!("Another import or export is still running", "Impor atau ekspor lain masih berjalan"));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, report) = (stop.clone(), self.reporter());
        self.in_background("files", move || {
            let mut last: Option<Instant> = None;
            let result = work(&mut |name, done, total| {
                if last.is_none_or(|t| t.elapsed() >= REPORT) {
                    last = Some(Instant::now());
                    report(Done::Progress(json!({ "name": name, "done": done, "total": total })));
                }
                !stopped.load(Ordering::Relaxed)
            });
            let end = move |app: &mut App, result: T| {
                let cancelled = app.features.job.take().is_some_and(|s| s.load(Ordering::Relaxed));
                app.update_efficiency();
                app.emit("progress", &Value::Null);
                finish(app, result, cancelled);
                app.push_state();
            };
            Done::then(end, result)
        })?;
        self.features.job = Some(stop);
        self.update_efficiency();
        Ok(())
    }

    /// Ask for a file or folder and copy it into the library.
    fn import_dialog(&mut self, id: u64, folder: bool) -> Result<(), String> {
        let mut dialog = rfd::FileDialog::new();
        if folder {
            dialog = dialog.set_title(tr!("Choose a wallpaper folder", "Pilih folder wallpaper"));
        } else {
            const VIDEO: [&str; 6] = ["mp4", "m4v", "mov", "webm", "mkv", "wmv"];
            const SHADER: [&str; 3] = ["glsl", "frag", "wgsl"];
            const PICTURE: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
            const PAGE: [&str; 2] = ["html", "htm"];
            dialog = dialog
                .set_title(tr!("Import wallpaper", "Impor wallpaper"))
                .add_filter("Wallpaper", &[&VIDEO[..], &SHADER, &PICTURE, &PAGE, &["zip"]].concat())
                .add_filter("Video", &VIDEO)
                .add_filter("Shader", &SHADER)
                .add_filter(tr!("Picture", "Gambar"), &PICTURE)
                .add_filter(tr!("Web page", "Halaman web"), &PAGE)
                .add_filter(tr!("Exported wallpaper", "Wallpaper hasil ekspor"), &["zip"]);
        }
        let dialog = self.with_parent(dialog);
        let library = self.library.clone();
        self.start_job(
            move |progress| {
                let path = if folder { dialog.pick_folder() } else { dialog.pick_file() };
                path.map(|p| commands::import_path(&library, &p, &mut |done, total| progress(&title_from(&p), done, total))).transpose()
            },
            move |app, result, cancelled| {
                let answer = match result {
                    Ok(Some(entry)) => app.after_import(entry),
                    Err(e) if !cancelled => Err(e),
                    _ => Ok(Value::Null),
                };
                app.reply(id, answer);
            },
        )
    }

    /// Import files dropped on the settings window, one after the other.
    pub(super) fn import_dropped(&mut self, files: Vec<PathBuf>) {
        let library = self.library.clone();
        let started = self.start_job(
            move |progress| {
                let mut import = |p: &PathBuf| commands::import_path(&library, p, &mut |done, total| progress(&title_from(p), done, total));
                files.iter().map(|p| import(p).map_err(|e| format!("{}: {e}", title_from(p)))).collect::<Vec<_>>()
            },
            |app, results, cancelled| {
                for result in results {
                    match result.and_then(|e| app.after_import(e)) {
                        Ok(v) => app.emit("imported", &v),
                        Err(e) if !cancelled => app.emit("failed", &json!(e)),
                        Err(_) => {}
                    }
                }
            },
        );
        if let Err(e) = started {
            self.emit("failed", &json!(e));
        }
    }

    fn slideshow_dialog(&mut self, id: u64, show: Option<Slideshow>) -> Result<(), String> {
        let dialog = self.with_parent(rfd::FileDialog::new().set_title(tr!("Choose a folder with pictures", "Pilih folder berisi gambar")));
        let library = self.library.clone();
        self.start_job(
            move |_| {
                let folder = dialog.pick_folder();
                folder.map(|f| commands::add_slideshow(&library, &f, show.unwrap_or_default()).map(|e| (e, f))).transpose()
            },
            move |app, result, _| {
                let answer = result.and_then(|made| {
                    let Some((entry, folder)) = made else { return Ok(Value::Null) };
                    app.config.slideshow_folders.insert(entry.id.clone(), folder.to_string_lossy().into_owned());
                    app.save_config();
                    app.after_import(entry)
                });
                app.reply(id, answer);
            },
        )
    }

    fn export_dialog(&mut self, id: u64, wallpaper: &str) -> Result<(), String> {
        let entry = self.library.get(wallpaper).map_err(|e| e.to_string())?;
        let dialog = rfd::FileDialog::new()
            .set_title(tr!("Export wallpaper", "Ekspor wallpaper"))
            .set_file_name(format!("{wallpaper}.zip"))
            .add_filter(tr!("Zip file", "File zip"), &["zip"]);
        let dialog = self.with_parent(dialog);
        let config = self.config.clone();
        self.start_job(
            move |progress| {
                let path = dialog.save_file();
                let export = |p: PathBuf| {
                    commands::export(&entry, &config, &p, &mut |done, total| progress(&entry.manifest.title, done, total)).map(|()| p)
                };
                path.map(export).transpose()
            },
            move |app, result, cancelled| app.reply(id, if cancelled { Ok(Value::Null) } else { result.map(|p| json!(p)) }),
        )
    }

    fn with_parent(&self, dialog: rfd::FileDialog) -> rfd::FileDialog {
        match self.parent_hwnd() {
            Some(p) => dialog.set_parent(&p),
            None => dialog,
        }
    }

    // ---------- commands of the settings page ----------

    /// `None` when the command is not one of these.
    pub(super) fn feature_command(&mut self, cmd: &str, args: &Value) -> Option<Result<Value, String>> {
        let target = Self::parse_target(args);
        Some(match cmd {
            "next" => Ok(json!(self.step(Step::Next, &target))),
            "previous" => Ok(json!(self.step(Step::Previous, &target))),
            "status" => Ok(json!(self.status())),
            "cancel" => {
                if let Some(stop) = &self.features.job {
                    stop.store(true, Ordering::Relaxed);
                }
                Ok(Value::Null)
            }
            "search" => serde_json::from_value::<Query>(args.clone())
                .map(|q| json!(q.run(&self.entries, &self.features.recent).iter().map(|e| &e.id).collect::<Vec<_>>()))
                .map_err(|e| e.to_string()),
            "shader" => self.shader_code(args),
            "playlist_set" => self.change_config(|c| Ok(json!(c.set_playlist(arg::<Playlist>(args, "playlist")?)))),
            "playlist_remove" => self.change_config(|c| Ok(json!(c.remove_playlist(&arg::<String>(args, "id")?)))),
            "playlist_apply" => self.apply_playlist(args, target),
            "schedule" => self.change_config(|c| arg(args, "rules").map(|r| c.schedule = r).map(|()| Value::Null)),
            "app_rules" => self.change_config(|c| arg(args, "rules").map(|r| c.app_rules = r).map(|()| Value::Null)),
            "hotkeys" => self.change_config(|c| arg(args, "hotkeys").map(|h| c.hotkeys = h).map(|()| Value::Null)),
            "display" => self.change_entry(args, |m| arg(args, "display").map(|d: Display| m.display = d.sanitized())),
            "favourite" => self.change_entry(args, |m| arg(args, "on").map(|on| m.favourite = on)),
            "tags" => self.change_entry(args, |m| arg(args, "tags").map(|t: Vec<String>| m.tags = search::clean_tags(t))),
            "adjust" => self.change_entry(args, |m| arg(args, "adjust").map(|a: Adjust| m.adjust = a.sanitized())),
            "motion" => self.change_entry(args, |m| arg(args, "motion").map(|v: Motion| m.motion = v.sanitized())),
            "playback" => self.change_entry(args, |m| arg::<Playback>(args, "playback").map(|p| m.playback = p)),
            "slideshow" => self.change_entry(args, |m| arg::<Slideshow>(args, "slideshow").map(|s| m.slideshow = Some(s))),
            "values" => self.set_values(args),
            _ => return self.page_command(cmd, args),
        })
    }

    pub(super) fn change_config(&mut self, change: impl FnOnce(&mut Config) -> Result<Value, String>) -> Result<Value, String> {
        let result = change(&mut self.config)?;
        self.config.bind_monitors(&self.hw.monitors);
        self.apply_rules();
        self.save_config();
        self.load_wallpapers(false);
        self.update_renderers();
        self.refresh_tray();
        Ok(result)
    }

    fn apply_playlist(&mut self, args: &Value, target: MonitorTarget) -> Result<Value, String> {
        let id: String = arg(args, "id")?;
        let monitors = self.hw.monitors.clone();
        self.change_config(|c| {
            let found = c.assign_playlist(target.clone(), &monitors, &id);
            found.then_some(Value::Null).ok_or_else(|| tr!("The playlist is empty or gone", "Playlist kosong atau sudah tidak ada"))
        })?;
        self.picked(&target);
        self.load_wallpapers(false);
        Ok(Value::Null)
    }

    fn change_entry(&mut self, args: &Value, change: impl FnOnce(&mut Manifest) -> Result<(), String>) -> Result<Value, String> {
        let id: String = arg(args, "id")?;
        commands::edit_manifest(&self.library, &id, change)?;
        self.refresh_wallpaper(&id);
        Ok(Value::Null)
    }

    fn set_values(&mut self, args: &Value) -> Result<Value, String> {
        let shader = Shader::read(&self.library.get(&arg::<String>(args, "id")?).map_err(|e| e.to_string())?)?;
        self.change_entry(args, |m| shader.merge(&mut m.values, arg(args, "values")?))
    }

    /// Source of a shader for the preview, with the saved values or the ones given.
    fn shader_code(&self, args: &Value) -> Result<Value, String> {
        let entry = self.library.get(&arg::<String>(args, "id")?).map_err(|e| e.to_string())?;
        let values = arg::<Option<Values>>(args, "values")?.unwrap_or_else(|| entry.manifest.values.clone());
        Shader::read(&entry).map(|s| json!(s.with_values(&values)))
    }
}
