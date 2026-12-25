//! Command-line handling shared by `nouwall.exe` (GUI) and `nouwallctl.exe` (console).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use nouwall_core::place::Place;
use nouwall_core::{tr, MonitorTarget, Recent, Severity};
use serde_json::json;
use windows::core::w;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND};

mod manage;
use manage::Args;

use crate::instance::InstanceLock;
use crate::render::{compile, hlsl};
use crate::util::hstring;
use crate::{app, builtin, commands, instance, logging, paths, probe, quit};

/// How long to wait for a nouwall that is closing. One that hangs ends itself
/// after `quit::STEP_LIMIT`.
const CLOSING_LIMIT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Frontend {
    Gui,
    Console,
}

const HELP_EN: &str = "nouwall - live wallpapers for Windows

Usage:
  nouwall                      run the engine (tray icon)
  nouwallctl status [--json]   what every monitor shows, and why it is paused
  nouwallctl probe [--json]    show hardware, tier and decode support
  nouwallctl settings [library|playlists|monitors|hardware|settings|about]
                               open the settings window, on this screen
  nouwallctl settings library <id>
                               open it with this wallpaper selected
  nouwallctl pause | resume | toggle | reload | quit

Library:
  nouwallctl list [--search TEXT] [--tag TAG] [--kind video|shader|web|image] [--favourites]
                  [--sort title|added|used|kind|favourite] [--reverse] [--json]
  nouwallctl apply <id> [--monitor N] [--force]
                               apply a wallpaper (all monitors unless --monitor is given)
  nouwallctl import <file|folder>
                               import a video, shader (.glsl/.frag/.wgsl), picture, web page,
                               a folder, or an exported .zip
  nouwallctl slideshow <folder> [--seconds N] [--shuffle] [--subfolders]
                               show the pictures of a folder that stays where it is
  nouwallctl export <id> [file.zip]
                               save a wallpaper as a .zip to share
  nouwallctl tag <id> [tag ...]   replace the tags of a wallpaper
  nouwallctl favourite <id> [on|off]
  nouwallctl params <id>       show the parameters of a shader
  nouwallctl set <id> name=value ...
                               change them (name= puts back the default)

Playlists:
  nouwallctl playlist [list]
  nouwallctl playlist set <name> <id> ... [--every MINUTES] [--fade SECONDS] [--shuffle]
  nouwallctl playlist apply <playlist> [--monitor N]
  nouwallctl playlist remove <playlist>
  nouwallctl next | previous [--monitor N]

Other:
  nouwallctl still save | restore
                               keep the current frame as Windows wallpaper, or put the old one back
  nouwallctl paths             config, library and log locations
  nouwallctl capture [folder]  save wallpaper windows as BMP (diagnostics)
  nouwallctl --version
";

fn help() -> &'static str {
    match nouwall_core::i18n::current() {
        nouwall_core::Lang::Id => HELP_ID,
        nouwall_core::Lang::En => HELP_EN,
    }
}

const HELP_ID: &str = "nouwall - live wallpaper untuk Windows

Pemakaian:
  nouwall                      jalankan engine (tray icon)
  nouwallctl status [--json]   isi tiap monitor, dan alasan bila dijeda
  nouwallctl probe [--json]    tampilkan hardware, tier dan kemampuan decode
  nouwallctl settings [library|playlists|monitors|hardware|settings|about]
                               buka jendela pengaturan, di layar ini
  nouwallctl settings library <id>
                               buka dengan wallpaper ini terpilih
  nouwallctl pause | resume | toggle | reload | quit

Library:
  nouwallctl list [--search TEKS] [--tag TAG] [--kind video|shader|web|image] [--favourites]
                  [--sort title|added|used|kind|favourite] [--reverse] [--json]
  nouwallctl apply <id> [--monitor N] [--force]
                               pasang wallpaper (semua monitor bila --monitor tidak diberikan)
  nouwallctl import <file|folder>
                               impor video, shader (.glsl/.frag/.wgsl), gambar, halaman web,
                               folder, atau .zip hasil ekspor
  nouwallctl slideshow <folder> [--seconds N] [--shuffle] [--subfolders]
                               tampilkan gambar dari folder yang tetap di tempatnya
  nouwallctl export <id> [file.zip]
                               simpan wallpaper sebagai .zip untuk dibagikan
  nouwallctl tag <id> [tag ...]   ganti tag sebuah wallpaper
  nouwallctl favourite <id> [on|off]
  nouwallctl params <id>       tampilkan parameter shader
  nouwallctl set <id> nama=nilai ...
                               ubah parameter (nama= mengembalikan nilai bawaan)

Playlist:
  nouwallctl playlist [list]
  nouwallctl playlist set <nama> <id> ... [--every MENIT] [--fade DETIK] [--shuffle]
  nouwallctl playlist apply <playlist> [--monitor N]
  nouwallctl playlist remove <playlist>
  nouwallctl next | previous [--monitor N]

Lainnya:
  nouwallctl still save | restore
                               pakai frame saat ini sebagai wallpaper Windows, atau kembalikan yang lama
  nouwallctl paths             lokasi config, library dan log
  nouwallctl capture [folder]  simpan isi jendela wallpaper sebagai BMP (diagnostik)
  nouwallctl --version
";

pub struct Out(Frontend);

impl Out {
    fn line(&self, s: impl AsRef<str>) {
        if self.0 == Frontend::Console {
            println!("{}", s.as_ref());
        } else {
            log::info!("{}", s.as_ref());
        }
    }

    /// The user waits for something that will not happen.
    fn alert(&self, s: impl AsRef<str>) {
        self.line(s.as_ref());
        if self.0 == Frontend::Gui {
            // SAFETY: both texts live until the box is closed.
            unsafe { MessageBoxW(None, &hstring(s.as_ref()), w!("nouwall"), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND) };
        }
    }
}

fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

pub fn main(frontend: Frontend) -> i32 {
    // This process only compiles one shader for the engine.
    if std::env::args().nth(1).as_deref() == Some(compile::ARGUMENT) {
        return hlsl::serve();
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "--verbose" || a == "-v");
    let args: Vec<String> = args.into_iter().filter(|a| a != "--verbose" && a != "-v").collect();
    logging::init(frontend == Frontend::Console && verbose, verbose);
    let out = Out(frontend);
    commands::apply_language(&commands::config_or_default());

    let cmd = args.first().map(String::as_str).unwrap_or(if frontend == Frontend::Gui { "run" } else { "help" });
    match cmd {
        "run" => run_engine(&out, None),
        "help" | "--help" | "-h" => {
            out.line(help());
            0
        }
        "--version" | "version" => {
            out.line(format!("nouwall {}", env!("CARGO_PKG_VERSION")));
            0
        }
        "paths" => {
            out.line(format!("config  : {}", paths::config_file().display()));
            out.line(format!("profiles: {}", paths::profiles_file().display()));
            out.line(format!("library : {}", paths::library_dir().display()));
            out.line(format!("log     : {}", paths::log_file().display()));
            0
        }
        "probe" | "tier" => {
            init_com();
            probe_cmd(&out, args.iter().any(|a| a == "--json"))
        }
        "list" => {
            init_com();
            list_cmd(&out, &Args(&args[1..]))
        }
        "apply" => {
            init_com();
            apply_cmd(&out, &args[1..])
        }
        "import" => {
            init_com();
            let Some(p) = args.get(1) else {
                out.line(tr!("usage: nouwallctl import <file|folder>", "pemakaian: nouwallctl import <file|folder>"));
                return 2;
            };
            let lib = commands::library();
            match commands::import_path(&lib, &PathBuf::from(p), &mut |_, _| true) {
                Ok(e) => {
                    out.line(tr!("imported as \"{}\" ({})", "diimpor sebagai \"{}\" ({})", e.id, e.manifest.kind.label()));
                    if instance::is_running() {
                        instance::send("reload");
                    }
                    0
                }
                Err(e) => {
                    out.line(tr!("failed: {e}", "gagal: {e}"));
                    1
                }
            }
        }
        "capture" => {
            let dir = args.get(1).map(PathBuf::from).unwrap_or_else(|| paths::local_dir().join("capture"));
            let results = crate::capture::capture_all(&dir);
            if results.is_empty() {
                out.line(tr!("no wallpaper windows (is nouwall running?)", "tidak ada jendela wallpaper (nouwall tidak berjalan?)"));
                return 1;
            }
            for r in results {
                match r {
                    Ok(p) => out.line(tr!("saved {p}", "disimpan {p}")),
                    Err(e) => out.line(tr!("failed: {e}", "gagal: {e}")),
                }
            }
            0
        }
        "settings" => settings_cmd(&out, &args[1..].join(" ")),
        "pause" | "resume" | "toggle" | "reload" | "quit" => {
            if instance::send(cmd) {
                0
            } else {
                out.line(tr!("nouwall is not running", "nouwall tidak sedang berjalan"));
                1
            }
        }
        other => {
            init_com();
            if let Some(code) = manage::run(&out, other, &args[1..]) {
                return code;
            }
            out.line(tr!("unknown command: {other}\n\n{}", "perintah tidak dikenal: {other}\n\n{}", help()));
            2
        }
    }
}

fn settings_cmd(out: &Out, place: &str) -> i32 {
    let named = match Place::parse(place) {
        Ok(p) => p.and_then(|p| p.wallpaper),
        Err(e) => {
            out.line(e);
            return 2;
        }
    };
    if let Some(Err(e)) = named.map(|id| commands::library().get(&id)) {
        out.line(e.to_string());
        return 1;
    }
    run_engine(out, Some(place))
}

/// The right to be the engine. One that runs gets `command` instead; one that is
/// closing is waited for. Otherwise returns the exit code.
fn engine_lock(out: &Out, command: &str) -> Result<InstanceLock, i32> {
    let until = Instant::now() + CLOSING_LIMIT;
    loop {
        if let Some(lock) = instance::acquire() {
            return Ok(lock);
        }
        if instance::send(command) {
            return Err(0);
        }
        if Instant::now() >= until {
            out.alert(tr!(
                "nouwall is still closing, or it does not answer. Try again in a moment, or end it in the Task Manager.",
                "nouwall masih menutup atau tidak merespons. Coba lagi sebentar lagi, atau akhiri lewat Task Manager."
            ));
            return Err(1);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// `place` is where the settings window opens. Without one it only opens when the
/// engine runs already, or by itself when no wallpaper is chosen yet.
fn run_engine(out: &Out, place: Option<&str>) -> i32 {
    let command = format!("settings {}", place.unwrap_or_default());
    let _lock = match engine_lock(out, command.trim_end()) {
        Ok(lock) => lock,
        Err(code) => return code,
    };
    init_com();
    log::info!("nouwall {} starting", env!("CARGO_PKG_VERSION"));
    match app::App::new() {
        Ok(mut a) => {
            if let Some(place) = place {
                a.open_place(place);
            }
            let mut steps = a.run();
            steps.done("everything else released");
            quit::end(0)
        }
        Err(e) => {
            log::error!("cannot start: {e}");
            1
        }
    }
}

fn probe_cmd(out: &Out, as_json: bool) -> i32 {
    let hw = probe::probe_all();
    let profiles = commands::load_profiles();
    let config = commands::config_or_default();
    let report = commands::tier_report(&hw, &profiles, &config);
    if as_json {
        out.line(serde_json::to_string_pretty(&json!({ "hardware": hw, "tier": report })).unwrap_or_default());
        return 0;
    }
    out.line(format!("GPU      : {} ({:?}, VRAM {} MB, vendor 0x{:04x}, FL 0x{:x})", hw.gpu.name, hw.gpu.kind, hw.gpu.dedicated_vram_mb, hw.gpu.vendor_id, hw.gpu.feature_level));
    out.line(format!("CPU/RAM  : {} thread, {} MB", hw.logical_cpus, hw.ram_mb));
    out.line(format!(
        "{}: {:?}{}",
        tr!("Power    ", "Daya     "),
        hw.power,
        hw.battery_percent.map(|p| tr!(" (battery {p}%)", " (baterai {p}%)")).unwrap_or_default()
    ));
    out.line(format!("Windows  : build {}", hw.os_build));
    for m in &hw.monitors {
        out.line(format!(
            "Monitor {}: {}x{} @ {} Hz{} {}",
            m.index,
            m.width,
            m.height,
            m.refresh_hz,
            if m.primary { tr!(" (primary)", " (utama)") } else { String::new() },
            m.device
        ));
    }
    if hw.decode.is_empty() {
        out.line(tr!("Decode   : no hardware decoder found", "Decode   : tidak ada decoder hardware terdeteksi"));
    }
    for d in &hw.decode {
        out.line(tr!("Decode   : {:<5} up to {}x{}", "Decode   : {:<5} hingga {}x{}", d.codec.label(), d.max_width, d.max_height));
    }
    out.line(format!("Tier     : {}{}", report.tier.label(), if report.overridden { tr!(" (detected {})", " (terdeteksi {})", report.detected.label()) } else { String::new() }));
    for r in &report.reasons {
        out.line(format!("           - {r}"));
    }
    let b = report.budget;
    out.line(format!(
        "Budget   : video <= {}x{}@{}, shader {} fps, render scale {:.0}%",
        b.max_video_width,
        b.max_video_height,
        b.max_video_fps,
        b.shader_fps,
        b.render_scale * 100.0
    ));
    0
}

/// A wallpaper picked by hand wins over a schedule rule that is active now.
fn tell_picked(target: &MonitorTarget) {
    match target {
        MonitorTarget::Index(n) => instance::send(&format!("picked {n}")),
        MonitorTarget::All(_) => instance::send("picked"),
    };
}

fn list_cmd(out: &Out, args: &Args) -> i32 {
    let query = match manage::query(args) {
        Ok(q) => q,
        Err(e) => {
            out.line(e);
            return 2;
        }
    };
    let lib = commands::library();
    let loaded = commands::config_file().load();
    let usable = loaded.is_ok();
    let mut config = loaded.unwrap_or_default();
    if builtin::install(&lib, &mut config) && usable {
        let _ = commands::save_config(&config);
    }
    let (entries, errors) = lib.scan();
    let current = commands::primary_wallpaper(&config, &probe::monitors()).map(str::to_string);
    let recent = Recent::parse(&std::fs::read_to_string(paths::recent_file()).unwrap_or_default());
    let found = query.run(&entries, &recent);
    if args.flag("--json") {
        out.line(serde_json::to_string_pretty(&found).unwrap_or_default());
        return 0;
    }
    for e in found {
        let mark = if current.as_deref() == Some(e.id.as_str()) { "*" } else { " " };
        let extra = match &e.manifest.video {
            Some(v) => format!(
                " {}x{}@{} {}",
                v.width,
                v.height,
                v.fps,
                v.codec.map(|c| c.label()).unwrap_or("?")
            ),
            None => String::new(),
        };
        let star = if e.manifest.favourite { tr!(" (favourite)", " (favorit)") } else { String::new() };
        let tags: String = e.manifest.tags.iter().map(|t| format!(" #{}", t.replace(' ', "-"))).collect();
        out.line(format!("{mark} {:<24} {:<7} {}{star}{extra}{tags}", e.id, e.manifest.kind.label(), e.manifest.title));
    }
    for e in errors {
        out.line(format!("! {e}"));
    }
    0
}

fn apply_cmd(out: &Out, args: &[String]) -> i32 {
    let Some(id) = args.first() else {
        out.line(tr!("usage: nouwallctl apply <id> [--monitor N] [--force]", "pemakaian: nouwallctl apply <id> [--monitor N] [--force]"));
        return 2;
    };
    let force = args.iter().any(|a| a == "--force");
    let target = match Args(args).monitor() {
        Ok(t) => t,
        Err(e) => {
            out.line(e);
            return 2;
        }
    };
    let lib = commands::library();
    let mut entry = match lib.get(id) {
        Ok(e) => e,
        Err(e) => {
            out.line(tr!("failed: {e}", "gagal: {e}"));
            return 1;
        }
    };
    commands::refresh_video_meta(&lib, &mut entry);
    let hw = probe::probe_all();
    let mut config = match commands::config_file().load() {
        Ok(c) => c,
        Err(e) => {
            out.line(tr!("Not applied: {e}", "Tidak dipasang: {e}"));
            return 1;
        }
    };
    let report = commands::tier_report(&hw, &commands::load_profiles(), &config);
    let warnings = commands::warnings(&entry, &hw, &report, &target);
    for w in &warnings {
        let tag = match w.severity {
            Severity::Critical => tr!("CRITICAL", "KRITIS"),
            Severity::Warn => tr!("WARNING", "PERINGATAN"),
            Severity::Info => "info".to_string(),
        };
        out.line(format!("[{tag}] {}\n         {}", w.title, w.message));
    }
    if warnings.iter().any(|w| w.severity >= Severity::Warn) && !force && !config.general.suppress_warnings {
        out.line(tr!("Not applied. Run again with --force to use this wallpaper anyway.", "Tidak dipasang. Ulangi dengan --force untuk tetap memakai wallpaper ini."));
        return 3;
    }
    config.bind_monitors(&hw.monitors);
    commands::assign(&mut config, &hw, target.clone(), id);
    if let Err(e) = commands::save_config(&config) {
        out.line(tr!("cannot save config: {e}", "gagal menyimpan config: {e}"));
        return 1;
    }
    if instance::send("reload") {
        tell_picked(&target);
        out.line(tr!("\"{}\" applied", "\"{}\" dipasang", entry.manifest.title));
    } else {
        // The engine may run in another session (e.g. when called over SSH);
        // it looks at config.toml regularly and picks the change up by itself.
        out.line(tr!("\"{}\" saved; the running engine picks it up automatically", "\"{}\" disimpan; engine yang berjalan memuatnya otomatis", entry.manifest.title));
    }
    0
}
