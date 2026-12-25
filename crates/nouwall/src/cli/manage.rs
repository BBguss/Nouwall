//! Commands that look after the library, playlists and the running engine.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use nouwall_core::params::{ParamKind, Resolved};
use nouwall_core::{search, tr, Entry, Kind, MonitorTarget, Order, Playlist, Query, Slideshow, Sort, Status};

use super::Out;
use crate::commands::{self, Shader};
use crate::{instance, paths, probe, stills};

/// Exit codes: 0 done, 1 failed, 2 wrong usage.
type Done = Result<i32, String>;

pub struct Args<'a>(pub &'a [String]);

impl<'a> Args<'a> {
    /// Options followed by a value.
    const VALUES: [&'static str; 8] = ["--monitor", "--search", "--tag", "--kind", "--sort", "--every", "--seconds", "--fade"];

    pub fn flag(&self, name: &str) -> bool {
        self.0.iter().any(|a| a == name)
    }

    pub fn value(&self, name: &str) -> Option<&'a str> {
        let at = self.0.iter().position(|a| a == name)?;
        self.0.get(at + 1).map(String::as_str)
    }

    /// Everything that is not an option.
    pub fn words(&self) -> Vec<&'a str> {
        let follows = |i: usize| i > 0 && Self::VALUES.contains(&self.0[i - 1].as_str());
        self.0.iter().enumerate().filter(|(i, a)| !a.starts_with("--") && !follows(*i)).map(|(_, a)| a.as_str()).collect()
    }

    fn number<T: FromStr>(&self, name: &str) -> Result<Option<T>, String> {
        let Some(text) = self.value(name) else { return Ok(None) };
        text.parse().map(Some).map_err(|_| tr!("{name} needs a number, not \"{text}\"", "{name} perlu angka, bukan \"{text}\""))
    }

    pub fn monitor(&self) -> Result<MonitorTarget, String> {
        Ok(self.number("--monitor")?.map_or(MonitorTarget::ALL, MonitorTarget::Index))
    }
}

pub fn query(args: &Args) -> Result<Query, String> {
    let unknown = |what: &str| tr!("unknown value \"{what}\"", "nilai \"{what}\" tidak dikenal");
    let kind = match args.value("--kind") {
        None => None,
        Some("video") => Some(Kind::Video),
        Some("shader") => Some(Kind::Shader),
        Some("web") => Some(Kind::Web),
        Some("image" | "picture") => Some(Kind::Image),
        Some(k) => return Err(unknown(k)),
    };
    let sort = match args.value("--sort") {
        None | Some("title") => Sort::Title,
        Some("added") => Sort::Added,
        Some("kind") => Sort::Kind,
        Some("favourite") => Sort::Favourite,
        Some("used") => Sort::Used,
        Some(s) => return Err(unknown(s)),
    };
    Ok(Query {
        text: args.value("--search").unwrap_or("").into(),
        kind,
        tag: args.value("--tag").map(Into::into),
        favourites: args.flag("--favourites"),
        sort,
        reverse: args.flag("--reverse"),
    })
}

/// Run one of the commands in this file. `None` when `cmd` is not one.
pub fn run(out: &Out, cmd: &str, args: &[String]) -> Option<i32> {
    let args = Args(args);
    let result = match cmd {
        "next" | "previous" => step(out, cmd, &args),
        "status" => status(out, args.flag("--json")),
        "slideshow" => slideshow(out, &args),
        "export" => export(out, &args),
        "params" => show_params(out, &args),
        "set" => set(out, &args),
        "tag" => tag(out, &args),
        "favourite" => favourite(out, &args),
        "playlist" => playlist(out, &args),
        "still" => still(out, &args),
        _ => return None,
    };
    Some(result.unwrap_or_else(|e| {
        out.line(tr!("failed: {e}", "gagal: {e}"));
        1
    }))
}

fn usage(out: &Out, text: &str) -> Done {
    out.line(tr!("usage: nouwallctl {text}", "pemakaian: nouwallctl {text}"));
    Ok(2)
}

fn send(out: &Out, command: &str) -> Done {
    if instance::send(command) {
        return Ok(0);
    }
    out.line(tr!("nouwall is not running", "nouwall tidak sedang berjalan"));
    Ok(1)
}

fn step(out: &Out, cmd: &str, args: &Args) -> Done {
    match args.monitor()? {
        MonitorTarget::Index(n) => send(out, &format!("{cmd} {n}")),
        MonitorTarget::All(_) => send(out, cmd),
    }
}

fn status(out: &Out, json: bool) -> Done {
    let token = std::process::id();
    let file = paths::status_file(token);
    let _ = std::fs::remove_file(&file);
    let sent = send(out, &format!("status {token}"))?;
    if sent != 0 {
        return Ok(sent);
    }
    // The engine answers between two frames.
    let answer = (0..100).find_map(|_| {
        std::thread::sleep(Duration::from_millis(50));
        std::fs::read_to_string(&file).ok()
    });
    let _ = std::fs::remove_file(&file);
    let text = answer.ok_or_else(|| tr!("nouwall does not answer", "nouwall tidak menjawab"))?;
    let status: Status = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    out.line(if json { serde_json::to_string_pretty(&status).unwrap_or(text) } else { status.to_string().trim_end().into() });
    Ok(0)
}

fn slideshow(out: &Out, args: &Args) -> Done {
    let [folder] = args.words()[..] else {
        return usage(out, "slideshow <folder> [--seconds N] [--shuffle] [--subfolders]");
    };
    let folder = std::path::absolute(folder).map_err(|e| e.to_string())?;
    let default = Slideshow::default();
    let show = Slideshow {
        interval_seconds: args.number("--seconds")?.unwrap_or(default.interval_seconds),
        order: if args.flag("--shuffle") { Order::Shuffle } else { Order::Sequence },
        subfolders: args.flag("--subfolders"),
        ..default
    };
    let base = commands::config_file().load().map_err(|e| e.to_string())?;
    let entry = commands::add_slideshow(&commands::library(), &folder, show)?;
    let mut config = base.clone();
    config.slideshow_folders.insert(entry.id.clone(), folder.to_string_lossy().into_owned());
    commands::save_changes(&base, &config).map_err(|e| e.to_string())?;
    instance::send("reload");
    out.line(tr!("added as \"{}\"", "ditambahkan sebagai \"{}\"", entry.id));
    Ok(0)
}

fn find(id: &str) -> Result<Entry, String> {
    commands::library().get(id).map_err(|e| e.to_string())
}

fn export(out: &Out, args: &Args) -> Done {
    let (id, file) = match args.words()[..] {
        [id] => (id, PathBuf::from(format!("{id}.zip"))),
        [id, file] => (id, PathBuf::from(file)),
        _ => return usage(out, "export <id> [file.zip]"),
    };
    commands::export(&find(id)?, &commands::config_or_default(), &file, &mut |_, _| true)?;
    out.line(tr!("saved {}", "disimpan {}", Path::new(&file).display()));
    Ok(0)
}

fn show_params(out: &Out, args: &Args) -> Done {
    let [id] = args.words()[..] else { return usage(out, "params <id>") };
    let entry = find(id)?;
    if entry.manifest.kind != Kind::Shader {
        return Err(tr!("only shaders have parameters", "hanya shader yang punya parameter"));
    }
    let shader = Shader::read(&entry)?;
    for p in &shader.params {
        let value = match (p.resolve(entry.manifest.values.get(&p.name)), &p.kind) {
            (Resolved::Float(v), _) => format!("{v}"),
            (Resolved::Color(c), _) => {
                let [r, g, b] = c.map(|c| (c * 255.0).round() as u8);
                format!("#{r:02x}{g:02x}{b:02x}")
            }
            (Resolved::Int(i), ParamKind::Choice { options, .. }) => options.get(i as usize).cloned().unwrap_or_default(),
            (Resolved::Int(i), _) => (i != 0).to_string(),
        };
        let allowed = match &p.kind {
            ParamKind::Float { min, max, .. } => format!("{min} .. {max}"),
            ParamKind::Color { .. } => "#rrggbb".into(),
            ParamKind::Bool { .. } => "true | false".into(),
            ParamKind::Choice { options, .. } => options.join(" | "),
        };
        out.line(format!("{:<16} {value:<12} {allowed:<24} {}", p.name, p.text()));
    }
    if shader.params.is_empty() {
        out.line(tr!("this shader has no parameters", "shader ini tidak punya parameter"));
    }
    Ok(0)
}

fn set(out: &Out, args: &Args) -> Done {
    let words = args.words();
    let (Some(id), true) = (words.first(), words.len() > 1) else {
        return usage(out, "set <id> name=value ... (name= : default)");
    };
    let shader = Shader::read(&find(id)?)?;
    let mut values = std::collections::BTreeMap::new();
    for word in &words[1..] {
        let (name, text) = word.split_once('=').ok_or_else(|| tr!("write name=value, not \"{word}\"", "tulis nama=nilai, bukan \"{word}\""))?;
        let value = match shader.params.iter().find(|p| p.name == name) {
            Some(p) if !text.is_empty() => Some(p.parse_value(text)?),
            _ => None,
        };
        values.insert(name.to_string(), value);
    }
    commands::edit_manifest(&commands::library(), id, |m| shader.merge(&mut m.values, values))?;
    instance::send("reload");
    Ok(0)
}

fn tag(out: &Out, args: &Args) -> Done {
    let words = args.words();
    let Some(id) = words.first() else { return usage(out, "tag <id> [tag ...]") };
    let entry = commands::edit_manifest(&commands::library(), id, |m| {
        m.tags = search::clean_tags(&words[1..]);
        Ok(())
    })?;
    instance::send("reload");
    out.line(tr!("tags: {}", "tag: {}", entry.manifest.tags.join(", ")));
    Ok(0)
}

fn favourite(out: &Out, args: &Args) -> Done {
    let (id, on) = match args.words()[..] {
        [id] | [id, "on"] => (id, true),
        [id, "off"] => (id, false),
        _ => return usage(out, "favourite <id> [on|off]"),
    };
    commands::edit_manifest(&commands::library(), id, |m| {
        m.favourite = on;
        Ok(())
    })?;
    instance::send("reload");
    Ok(0)
}

fn playlist(out: &Out, args: &Args) -> Done {
    let mut config = commands::config_file().load().map_err(|e| e.to_string())?;
    let words = args.words();
    match words[..] {
        [] | ["list"] => {
            for p in &config.playlists {
                let every = if p.interval_minutes == 0 { tr!("by hand", "manual") } else { tr!("every {} min", "tiap {} menit", p.interval_minutes) };
                let order = if p.order == Order::Shuffle { tr!(", shuffled", ", acak") } else { String::new() };
                out.line(format!("{:<20} {} ({every}{order}): {}", p.id, p.name, p.items.join(", ")));
            }
            return Ok(0);
        }
        ["set", name, ref items @ ..] if !items.is_empty() => {
            let library = commands::library();
            for id in items {
                library.get(id).map_err(|e| e.to_string())?;
            }
            // The same name changes the list instead of adding a second one.
            let same = config.playlists.iter().find(|p| p.name == name || p.id == name);
            let old = same.cloned().unwrap_or_else(|| Playlist { name: name.into(), ..Playlist::default() });
            let id = config.set_playlist(Playlist {
                items: items.iter().map(ToString::to_string).collect(),
                order: if args.flag("--shuffle") { Order::Shuffle } else { Order::Sequence },
                interval_minutes: args.number("--every")?.unwrap_or(old.interval_minutes),
                fade_seconds: args.number("--fade")?.unwrap_or(old.fade_seconds),
                ..old
            });
            out.line(tr!("playlist \"{id}\" saved", "playlist \"{id}\" disimpan"));
        }
        ["apply", id] => {
            let monitors = probe::monitors();
            config.bind_monitors(&monitors);
            if !config.assign_playlist(args.monitor()?, &monitors, id) {
                return Err(tr!("there is no playlist \"{id}\"", "tidak ada playlist \"{id}\""));
            }
        }
        ["remove", id] => {
            if !config.remove_playlist(id) {
                return Err(tr!("there is no playlist \"{id}\"", "tidak ada playlist \"{id}\""));
            }
        }
        _ => {
            return usage(
                out,
                "playlist [list] | set <name> <id> ... [--every MINUTES] [--fade SECONDS] [--shuffle] | apply <playlist> [--monitor N] | remove <playlist>",
            )
        }
    }
    commands::save_config(&config).map_err(|e| e.to_string())?;
    instance::send("reload");
    if words[0] == "apply" {
        super::tell_picked(&args.monitor()?);
    }
    Ok(0)
}

fn still(out: &Out, args: &Args) -> Done {
    match args.words()[..] {
        ["save"] => {
            let n = stills::save(|_| ())?;
            out.line(tr!("saved as Windows wallpaper on {n} monitor(s)", "disimpan sebagai wallpaper Windows di {n} monitor"));
        }
        ["restore"] => stills::restore()?,
        _ => return usage(out, "still save | restore"),
    }
    Ok(0)
}
