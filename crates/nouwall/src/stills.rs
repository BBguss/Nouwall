//! Saves the frame on screen as the normal Windows wallpaper, so the desktop
//! looks right when nouwall is closed, and puts the user's own wallpaper back.

use std::path::{Path, PathBuf};

use nouwall_core::still::{frame_file, outdated, shared_picture, Background, Journal, Picture, Shown};
use nouwall_core::tr;
use windows::core::PWSTR;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper, DESKTOP_WALLPAPER_POSITION, DWPOS_FILL, DWPOS_SPAN, DWPOS_TILE};

use crate::commands::unix_now;
use crate::util::hstring;
use crate::{capture, desktop, paths, probe};

fn folder() -> PathBuf {
    paths::local_dir().join("stills")
}

/// Copies of the user's own pictures. Not in `folder`: once one is put back it is
/// the wallpaper of the user again.
fn copies() -> PathBuf {
    paths::local_dir().join("wallpaper-before")
}

/// Remembers the wallpaper from before the first saved frame.
fn journal_file() -> PathBuf {
    paths::local_dir().join("still.toml")
}

pub fn can_restore() -> bool {
    Journal::load(&journal_file()).can_restore()
}

unsafe fn take_string(s: PWSTR) -> String {
    let text = s.to_string().unwrap_or_default();
    CoTaskMemFree(Some(s.0 as *const _));
    text
}

fn connect() -> windows::core::Result<IDesktopWallpaper> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
}

/// Names Windows uses for the connected monitors.
fn monitor_names(d: &IDesktopWallpaper) -> windows::core::Result<Vec<String>> {
    unsafe { (0..d.GetMonitorDevicePathCount()?).map(|i| Ok(take_string(d.GetMonitorDevicePathAt(i)?))).collect() }
}

fn current(d: &IDesktopWallpaper, monitor: &str) -> windows::core::Result<Picture> {
    let path = unsafe { take_string(d.GetWallpaper(&hstring(monitor))?) };
    Ok(Picture::new(monitor, path))
}

/// Set the picture that Windows shows once more, so that it is surely painted
/// again. Returns false and changes nothing for a plain colour, a slideshow, a
/// picture whose file is gone, or when Windows does not say. Needs COM, and waits
/// for Explorer and every other window that is told about it.
pub fn set_again() -> bool {
    let Ok(d) = connect() else { return false };
    if background(&d) != Some(Background::Pictures) {
        return false;
    }
    let shown = monitor_names(&d).and_then(|names| names.iter().map(|n| current(&d, n)).collect::<windows::core::Result<Vec<_>>>());
    shown.is_ok_and(|s| shared_picture(&s, Path::is_file).is_some_and(desktop::set_again))
}

fn background(d: &IDesktopWallpaper) -> Option<Background> {
    unsafe { d.GetStatus() }.ok().map(|s| Background::of(s.0))
}

/// Delete the frames and copies that Windows does not use, other than `needed`.
/// Monitors that are not connected right now may still use one.
fn tidy(d: &IDesktopWallpaper, needed: impl IntoIterator<Item = PathBuf>) {
    let used = monitor_names(d).and_then(|names| names.iter().map(|n| Ok(current(d, n)?.path.into())).collect());
    let Ok::<Vec<PathBuf>, windows::core::Error>(mut keep) = used else { return };
    keep.extend(needed);
    for old in [folder(), copies()].iter().flat_map(|dir| outdated(dir, &keep)) {
        let _ = std::fs::remove_file(old);
    }
}

/// Make what every monitor shows of the wallpapers now its Windows wallpaper.
/// Returns the number of monitors. `step` hears what is done, a few times per
/// monitor. Works from any process; needs COM.
pub fn save(step: impl FnMut(&str)) -> Result<usize, String> {
    save_on(|_| true, step).map(|monitors| monitors.len())
}

/// The same for some monitors, by index; the others keep their Windows wallpaper.
/// Returns the monitors that got a new one. Needs COM.
pub fn save_on(wanted: impl Fn(usize) -> bool, mut step: impl FnMut(&str)) -> Result<Vec<usize>, String> {
    let d = connect().map_err(|e| e.to_string())?;
    let background = background(&d);
    // Setting a picture would end the slideshow, and it could not be put back.
    if background == Some(Background::Slideshow) {
        return Err(tr!(
            "Windows is showing its own slideshow. Choose a single picture in the Windows settings first.",
            "Windows sedang memakai slideshow miliknya. Pilih satu gambar dulu di pengaturan Windows."
        ));
    }
    let names = monitor_names(&d).map_err(|e| e.to_string())?;
    let mut frames: Vec<(String, PathBuf)> = Vec::new();
    let mut monitors = Vec::new();
    for (m, frame) in capture::monitors(wanted) {
        let frame = frame?;
        let Some(name) = names.iter().find(|n| n.eq_ignore_ascii_case(&m.id)) else { continue };
        if frame.is_plain() {
            log::warn!("still: monitor {} shows nothing", m.index);
            continue;
        }
        let file = frame_file(&folder(), m.index, unix_now());
        frame.save_png(&file).map_err(|e| e.to_string())?;
        step(&format!("frame of monitor {} saved", m.index));
        frames.push((name.clone(), file));
        monitors.push(m.index);
    }
    if frames.is_empty() {
        return Err(tr!("No wallpaper is visible right now", "Tidak ada wallpaper yang terlihat saat ini"));
    }
    let position = unsafe { d.GetPosition() }.ok();
    // The background is on or off for all monitors at once.
    let plain = background == Some(Background::Plain);
    let changing = names.iter().filter(|n| plain || frames.iter().any(|(name, _)| name == *n));
    let before = Shown { pictures: changing.filter_map(|n| current(&d, n).ok()).collect(), position: position.map(|p| p.0), plain };
    let mut journal = Journal::load(&journal_file());
    if journal.remember(&before, &folder(), &copies()) {
        journal.save(&journal_file()).map_err(|e| e.to_string())?;
    }
    if plain {
        // The other monitors keep the colour when the background is on again.
        desktop::clear_static_wallpaper();
        if let Err(e) = unsafe { d.Enable(true) } {
            log::warn!("still: turn the background on: {e}");
        }
        step("background turned on");
    }
    // A frame is as large as its monitor, so only these two show it wrong. The
    // pictures of other monitors keep the way they are fitted.
    let wrong = position.is_none_or(|p| p == DWPOS_TILE || p == DWPOS_SPAN);
    unsafe {
        if wrong || frames.len() == probe::monitors().len() {
            let _ = d.SetPosition(DWPOS_FILL);
        }
        for (name, file) in &frames {
            d.SetWallpaper(&hstring(name), &hstring(&file.to_string_lossy())).map_err(|e| e.to_string())?;
            step("frame set as Windows wallpaper");
        }
    }
    tidy(&d, frames.iter().map(|(_, f)| f.clone()).chain(journal.before.iter().map(|b| b.copy.clone().into())));
    log::info!("saved the current frame of {} monitors as Windows wallpaper", frames.len());
    Ok(monitors)
}

/// Pictures on monitors that never got a frame from here.
fn untouched(d: &IDesktopWallpaper, journal: &Journal) -> Vec<Picture> {
    let ours = |name: &String| journal.before.iter().any(|b| b.monitor.eq_ignore_ascii_case(name));
    let others = monitor_names(d).unwrap_or_default().into_iter().filter(|n| !ours(n));
    others.filter_map(|n| current(d, &n).ok()).filter(|p| !p.path.is_empty()).collect()
}

/// Put back the wallpaper from before the first saved frame.
pub fn restore() -> Result<(), String> {
    let mut journal = Journal::load(&journal_file());
    if !journal.can_restore() {
        return Err(tr!("There is no earlier Windows wallpaper to put back", "Tidak ada wallpaper Windows sebelumnya untuk dikembalikan"));
    }
    let d = connect().map_err(|e| e.to_string())?;
    let forget = || {
        let _ = std::fs::remove_file(journal_file());
        tidy(&d, []);
    };
    let background = background(&d);
    if background == Some(Background::Slideshow) {
        // Chosen after the frame was saved, so the older picture is history.
        forget();
        return Err(tr!(
            "Windows is showing its own slideshow now, so there is nothing to put back",
            "Windows sekarang memakai slideshow miliknya, jadi tidak ada yang perlu dikembalikan"
        ));
    }
    let set = |p: &Picture, file: &Path| unsafe { d.SetWallpaper(&hstring(&p.monitor), &hstring(&file.to_string_lossy())) };
    if journal.before.iter().any(|p| p.path.is_empty()) {
        // A plain colour can only be set for all monitors at once, so pictures that
        // others have by now are set again.
        let others = untouched(&d, &journal);
        desktop::clear_static_wallpaper();
        for p in others {
            if let Err(e) = set(&p, Path::new(&p.path)) {
                log::warn!("{}: {e}", p.path);
            }
        }
    }
    let mut failed = Vec::new();
    journal.before.retain(|p| {
        let done = p.path.is_empty() || p.file().is_some_and(|f| set(p, f).inspect_err(|e| log::warn!("{}: {e}", f.display())).is_ok());
        if !done {
            failed.push(p.path.clone());
        }
        !done
    });
    unsafe {
        if let Some(position) = journal.position {
            let _ = d.SetPosition(DESKTOP_WALLPAPER_POSITION(position));
        }
        if journal.plain || background == Some(Background::Plain) {
            if let Err(e) = d.Enable(!journal.plain) {
                log::warn!("still: turn the background on or off: {e}");
            }
        }
    }
    // It was not on the screen anyway.
    if failed.is_empty() || journal.plain {
        forget();
        return Ok(());
    }
    journal.save(&journal_file()).map_err(|e| e.to_string())?;
    let failed = failed.join(", ");
    Err(tr!("This picture could not be put back: {failed}", "Gambar ini tidak bisa dikembalikan: {failed}"))
}
