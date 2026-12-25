//! Commands that only the screens of the settings page need.

use nouwall_core::plan::PlanMode;
use nouwall_core::slideshow::list_images;
use nouwall_core::{Plan, Source, Tune};

use super::*;
use crate::settings::{self, View};
use crate::ui_server;

/// Shader files that may be handed to the program Windows opens them with.
/// Anything else could be something Windows runs.
const EDITABLE: [&str; 5] = ["glsl", "frag", "fs", "wgsl", "txt"];

impl App {
    /// Whether the page needs the new state after a command. Not when it only
    /// reads or opens something, or sends the state itself after a change. The
    /// page asks for shaders many times a second, and with a large library the
    /// state is long.
    pub(in crate::app) fn changes_state(cmd: &str) -> bool {
        const READS: [&str; 6] = ["state", "shader", "search", "status", "look", "cancel"];
        const OPENS: [&str; 4] = ["open_library", "open_log", "open_url", "edit_shader"];
        const SENDS_IT: [&str; 3] = ["next", "previous", "pause"];
        ![&READS[..], &OPENS, &SENDS_IT].iter().any(|list| list.contains(&cmd))
    }

    /// What the screens show on top of the state of the engine.
    pub(in crate::app) fn page_state(&self) -> Value {
        let all = &self.hw.monitors;
        let monitor = |m: &MonitorInfo| {
            json!({
                "plan": self.config.plan(m, all),
                "other_rules": self.config.rules_beside_plan(m, all),
                "scale": settings::scale_at(m.x, m.y),
            })
        };
        json!({
            "window": self.view(),
            "monitors": all.iter().map(monitor).collect::<Vec<_>>(),
            "windows_theme": environment::theme(),
            "hotkey_problems": self.features.hotkey_problems(),
        })
    }

    /// Open the settings window, on a screen when one is named: `library aurora`.
    pub(in crate::app) fn open_place(&mut self, place: &str) {
        let place = Place::parse(place).unwrap_or_else(|e| {
            log::warn!("{e}");
            None
        });
        match place {
            Some(place) if self.settings.as_ref().is_some_and(|s| s.listens.get()) => self.emit("open", &json!(place)),
            // The page takes it with its first state.
            Some(place) => self.features.place = Some(place),
            None => {}
        }
        self.open_settings();
    }

    fn view(&self) -> Option<View> {
        let mut view = self.settings.as_ref()?.view();
        view.covered |= self.locked || self.display_off;
        Some(view)
    }

    /// Tell the page when its window goes behind others and comes back, so that
    /// nothing moves on it while nobody looks.
    pub(super) fn tell_view(&self) {
        let news = self.view().filter(|v| self.settings.as_ref().is_some_and(|s| s.is_news(*v)));
        if let Some(view) = news {
            self.emit("window", &json!(view));
        }
    }

    /// Whether the settings window opens with light colours.
    pub(in crate::app) fn light_page(&self) -> bool {
        self.config.general.appearance.is_light(environment::theme())
    }

    /// The page tells which colours it uses, also when Windows changes them.
    fn look(&self, args: &Value) -> Result<Value, String> {
        let light = arg(args, "light")?;
        if let Some(s) = &self.settings {
            s.look(light);
        }
        Ok(Value::Null)
    }

    /// Commands that answer when their work is done. `None` for all others.
    pub(super) fn start_page_work(&mut self, id: u64, cmd: &str, args: &Value) -> Option<Result<(), String>> {
        Some(match cmd {
            "pictures" => self.list_pictures(id, args),
            "still_of" => self.still_of(id, args),
            "remove" => self.remove(id, args),
            // Programs with a window, to choose from in an app rule.
            "programs" => self.in_background("programs", move || {
                Done::then(move |app: &mut App, names: Vec<String>| app.reply(id, Ok(json!(names))), environment::open_programs())
            }),
            // Asked every second, so it does not send the whole state again.
            "performance" => {
                self.reply(id, Ok(self.performance()));
                Ok(())
            }
            _ => return None,
        })
    }

    /// Take a wallpaper off the monitors and out of the settings, then delete it.
    fn remove(&mut self, id: u64, args: &Value) -> Result<(), String> {
        let entry = self.library.get(&arg::<String>(args, "id")?).map_err(|e| e.to_string())?;
        self.config.unassign_wallpaper(&entry.id);
        self.save_config();
        self.load_wallpapers(false);
        // It must not go on behind the one that fades in.
        self.hosts.iter_mut().for_each(Host::finish_change);
        let library = self.library.clone();
        self.in_background("remove", move || {
            // Browser and decoder let go of their files a moment after they end.
            let removed = library.remove(&entry.id, Duration::from_secs(5)).map_err(|e| {
                log::warn!("remove {}: {e}", entry.id);
                let title = &entry.manifest.title;
                tr!(
                    "\"{title}\" is no longer on any monitor, but its folder could not be deleted ({e}). Close programs that use it and delete it again",
                    "\"{title}\" sudah tidak dipasang di monitor mana pun, tetapi foldernya tidak bisa dihapus ({e}). Tutup program yang memakainya lalu hapus lagi"
                )
            });
            let finish = move |app: &mut App, removed| {
                app.rescan_library();
                app.refresh_tray();
                app.answer(id, removed);
            };
            Done::then(finish, removed)
        })
    }

    /// Make what one wallpaper shows now the Windows wallpaper of its monitors.
    fn still_of(&mut self, id: u64, args: &Value) -> Result<(), String> {
        let wallpaper: String = arg(args, "id")?;
        let shows = |h: &&Host| h.wallpaper.as_ref() == Some(&wallpaper) && h.failure.is_none() && h.renderer.as_ref().is_some_and(|r| r.ready());
        let mut monitors: Vec<usize> = self.hosts.iter().filter(shows).map(|h| h.monitor.index).collect();
        if monitors.is_empty() {
            return Err(tr!("This wallpaper is not on a monitor right now", "Wallpaper ini sedang tidak ada di monitor"));
        }
        // The wallpaper it replaces must not be in the picture.
        self.hosts.iter_mut().filter(|h| monitors.contains(&h.monitor.index)).for_each(Host::finish_change);
        if self.spanned {
            monitors = self.hw.monitors.iter().map(|m| m.index).collect();
        }
        let save = move || stills::save_on(|i| monitors.contains(&i), |_| ());
        self.in_background("still", move || Done::then(move |app: &mut App, got| app.answer(id, got), save()))
    }

    /// What the engine measures, and per wallpaper whether it lowered the quality
    /// and what decodes the video.
    fn performance(&self) -> Value {
        let stats = self.stats();
        let wallpaper = |h: &Host| {
            let entry = h.wallpaper.as_ref().and_then(|id| self.entries.iter().find(|e| e.id == *id))?;
            let (m, asked) = (&entry.manifest, self.options(&h.monitor, Some(&entry.manifest)));
            let frames = stats.frames.iter().find(|f| f.monitor == h.monitor.index);
            let lowered = frames.is_some_and(|f| f.lowered(asked.fps, h.monitor.width as f32 * asked.render_scale));
            Some(json!({
                "monitor": h.monitor.index,
                "lowered": m.kind == Kind::Shader && lowered,
                "decoder": m.video.as_ref().and_then(|v| Decoder::of(v, &self.hw)),
            }))
        };
        let wallpapers: Vec<Value> = self.hosts.iter().filter_map(wallpaper).collect();
        json!({ "stats": stats, "wallpapers": wallpapers })
    }

    /// `None` when the command is not one of these.
    pub(super) fn page_command(&mut self, cmd: &str, args: &Value) -> Option<Result<Value, String>> {
        Some(match cmd {
            "tune" => self.tune(args),
            "edit_shader" => self.edit_shader(args),
            "plan" => self.set_plan(args),
            "look" => self.look(args),
            "try_again" => arg::<String>(args, "id").map(|id| self.try_again(&id)).map(|()| Value::Null),
            _ => return None,
        })
    }

    /// Save everything that was changed under the preview.
    fn tune(&mut self, args: &Value) -> Result<Value, String> {
        let change: Tune = arg(args, "change")?;
        let shader = match change.values.is_empty() {
            true => None,
            false => Some(Shader::read(&self.library.get(&arg::<String>(args, "id")?).map_err(|e| e.to_string())?)?),
        };
        self.change_entry(args, |m| {
            change.apply(m);
            shader.map_or(Ok(()), |s| s.merge(&mut m.values, change.values))
        })
    }

    /// The pictures of a slideshow, with an address where the page can load them.
    fn list_pictures(&mut self, id: u64, args: &Value) -> Result<(), String> {
        let entry = self.library.get(&arg::<String>(args, "id")?).map_err(|e| e.to_string())?;
        let show = entry.manifest.slideshow.clone().ok_or_else(|| tr!("This is not a slideshow", "Ini bukan slideshow"))?;
        let chosen = self.config.slideshow_folders.get(&entry.id).map(PathBuf::from);
        // The page also asks for the list before the choice is saved.
        let subfolders = arg::<Option<bool>>(args, "subfolders")?.unwrap_or(show.subfolders);
        self.in_background("pictures", move || {
            let root = show.root(&entry.dir, chosen.as_deref());
            let found = root.and_then(|r| Some((list_images(&r, subfolders, 0).ok()?, r)));
            let answer = found.map(|(l, r)| json!({ "files": l.files, "total": l.total, "folder": r, "url": ui_server::share(&r) }));
            let answer = answer.ok_or_else(|| tr!("The folder with the pictures is not there", "Folder gambarnya tidak ada"));
            Done::then(move |app: &mut App, a| app.reply(id, a), answer)
        })
    }

    /// Change what one monitor shows over time.
    fn set_plan(&mut self, args: &Value) -> Result<Value, String> {
        let (plan, target): (Plan, _) = (arg(args, "plan")?, Self::parse_target(args));
        let monitors = self.hw.monitors.clone();
        let one = monitors.iter().find(|m| target == MonitorTarget::Index(m.index));
        let m = one.ok_or_else(|| tr!("This monitor is not connected", "Monitor ini tidak terhubung"))?;
        // Without a playlist the monitor stays with what it shows now.
        let now = self.features.showing(m.index).filter(|s| matches!(s.source, Source::Playlist { .. })).and_then(|s| s.wallpaper.clone());
        self.change_config(|c| c.set_plan(m, &monitors, &plan, now.as_deref()).map(|()| Value::Null))?;
        // A wallpaper picked by hand before does not hold the new plan back.
        if plan.mode == PlanMode::Interval {
            self.picked(&target);
        } else {
            self.features.director.release(m);
        }
        self.load_wallpapers(false);
        Ok(Value::Null)
    }

    /// Open the shader file in the program the user edits such files with.
    fn edit_shader(&self, args: &Value) -> Result<Value, String> {
        let entry = self.library.get(&arg::<String>(args, "id")?).map_err(|e| e.to_string())?;
        let path = entry.entry_path().map_err(|e| e.to_string())?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if entry.manifest.kind != Kind::Shader || !EDITABLE.contains(&ext.as_str()) {
            return Err(tr!("This file cannot be opened from here", "Berkas ini tidak bisa dibuka dari sini"));
        }
        let file = path.to_string_lossy();
        // More than 32 means that it worked.
        let open = |program: &str, args: &str| unsafe {
            ShellExecuteW(None, w!("open"), &hstring(program), &hstring(args), None, SW_SHOWNORMAL).0 as isize > 32
        };
        // Many computers have no program for shader files.
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        if open(&file, "") || open(&format!(r"{windows}\System32\notepad.exe"), &format!("\"{file}\"")) {
            Ok(Value::Null)
        } else {
            Err(tr!("No program opened {file}", "Tidak ada program yang membuka {file}"))
        }
    }
}
