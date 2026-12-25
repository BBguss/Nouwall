//! Saves the frame on screen as the normal Windows wallpaper, so the desktop
//! looks right when nouwall is closed, and puts the user's own wallpaper back.

use std::path::{Path, PathBuf};

use nouwall_core::still::{frame_file, outdated, shared_picture, Journal, Picture};
use nouwall_core::{tr, MonitorInfo};
use windows::core::PWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper, DESKTOP_WALLPAPER_POSITION, DSS_SLIDESHOW, DWPOS_FILL, DWPOS_SPAN, DWPOS_TILE};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::commands::unix_now;
use crate::util::{hstring, Hwnd};
use crate::{capture, desktop, paths, probe};

fn folder() -> PathBuf {
    paths::local_dir().join("stills")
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
    Ok(Picture { monitor: monitor.into(), path })
}

/// Set the picture that Windows shows once more, so that it is surely painted
/// again. Returns false and changes nothing for a plain colour, a slideshow, a
/// picture whose file is gone, or when Windows does not say. Needs COM, and waits
/// for Explorer and every other window that is told about it.
pub fn set_again() -> bool {
    let Ok(d) = connect() else { return false };
    if slideshow(&d) {
        return false;
    }
    let shown = monitor_names(&d).and_then(|names| names.iter().map(|n| current(&d, n)).collect::<windows::core::Result<Vec<_>>>());
    shown.is_ok_and(|s| shared_picture(&s, Path::is_file).is_some_and(desktop::set_again))
}

fn slideshow(d: &IDesktopWallpaper) -> bool {
    unsafe { d.GetStatus() }.is_ok_and(|s| s.0 & DSS_SLIDESHOW.0 != 0)
}

/// Whether a wallpaper window covers a monitor, and where the monitor begins in it.
fn place_in(window: &RECT, m: &MonitorInfo) -> Option<(u32, u32)> {
    let ends = m.x + m.width as i32 <= window.right && m.y + m.height as i32 <= window.bottom;
    let (x, y) = (u32::try_from(m.x - window.left).ok()?, u32::try_from(m.y - window.top).ok()?);
    ends.then_some((x, y))
}

/// Make what every wallpaper window shows now the Windows wallpaper of its
/// monitor. Returns the number of monitors. Works from any process; needs COM.
pub fn save() -> Result<usize, String> {
    save_frames(capture::host_windows()).map(|monitors| monitors.len())
}

/// The same for some of the wallpaper windows; the other monitors keep their
/// Windows wallpaper. Returns the monitors that got a new one. Needs COM.
pub fn save_of(windows: &[Hwnd]) -> Result<Vec<usize>, String> {
    save_frames(windows.iter().map(|w| w.0).collect())
}

fn save_frames(windows: Vec<HWND>) -> Result<Vec<usize>, String> {
    let d = connect().map_err(|e| e.to_string())?;
    // Setting a picture would end the slideshow, and it could not be put back.
    if slideshow(&d) {
        return Err(tr!(
            "Windows is showing its own slideshow. Choose a single picture in the Windows settings first.",
            "Windows sedang memakai slideshow miliknya. Pilih satu gambar dulu di pengaturan Windows."
        ));
    }
    let names = monitor_names(&d).map_err(|e| e.to_string())?;
    let connected = probe::monitors();
    let mut frames: Vec<(String, PathBuf)> = Vec::new();
    let mut monitors = Vec::new();
    for window in windows {
        let mut r = RECT::default();
        if unsafe { GetWindowRect(window, &mut r) }.is_err() {
            continue;
        }
        let whole = capture::picture(window)?;
        // One window can cover every monitor.
        for m in &connected {
            let Some((x, y)) = place_in(&r, m) else { continue };
            let Some(name) = names.iter().find(|n| n.eq_ignore_ascii_case(&m.id)) else { continue };
            let frame = whole.crop(x, y, m.width, m.height);
            if frame.is_plain() {
                log::warn!("still: monitor {} shows nothing", m.index);
                continue;
            }
            let file = frame_file(&folder(), m.index, unix_now());
            frame.save_png(&file).map_err(|e| e.to_string())?;
            frames.push((name.clone(), file));
            monitors.push(m.index);
        }
    }
    if frames.is_empty() {
        return Err(tr!("No wallpaper is visible right now", "Tidak ada wallpaper yang terlihat saat ini"));
    }
    let before: Vec<Picture> = frames.iter().filter_map(|(name, _)| current(&d, name).ok()).collect();
    let position = unsafe { d.GetPosition() }.ok();
    let mut journal = Journal::load(&journal_file());
    if journal.remember(&before, position.map(|p| p.0), &folder()) {
        journal.save(&journal_file()).map_err(|e| e.to_string())?;
    }
    // A frame is as large as its monitor, so only these two show it wrong. The
    // pictures of other monitors keep the way they are fitted.
    let wrong = position.is_none_or(|p| p == DWPOS_TILE || p == DWPOS_SPAN);
    unsafe {
        if wrong || frames.len() == connected.len() {
            let _ = d.SetPosition(DWPOS_FILL);
        }
        for (name, file) in &frames {
            d.SetWallpaper(&hstring(name), &hstring(&file.to_string_lossy())).map_err(|e| e.to_string())?;
        }
    }
    // Monitors that are not connected right now may still use an older frame.
    let mut keep: Vec<PathBuf> = frames.iter().map(|(_, f)| f.clone()).collect();
    keep.extend(names.iter().filter_map(|n| current(&d, n).ok()).map(|p| p.path.into()));
    for old in outdated(&folder(), &keep) {
        let _ = std::fs::remove_file(old);
    }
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
    let mut failed = Vec::new();
    if journal.before.iter().all(|p| p.path.is_empty()) {
        // It was a plain colour. That can only be set for all monitors at once, so
        // pictures that others have by now are set again.
        let d = connect().ok();
        let others = d.as_ref().map(|d| untouched(d, &journal)).unwrap_or_default();
        desktop::clear_static_wallpaper();
        for (d, p) in d.iter().flat_map(|d| others.iter().map(move |p| (d, p))) {
            if let Err(e) = unsafe { d.SetWallpaper(&hstring(&p.monitor), &hstring(&p.path)) } {
                log::warn!("{}: {e}", p.path);
            }
        }
        journal.before.clear();
    } else {
        let d = connect().map_err(|e| e.to_string())?;
        journal.before.retain(|p| {
            if p.path.is_empty() {
                return false;
            }
            let done = Path::new(&p.path).is_file() && unsafe { d.SetWallpaper(&hstring(&p.monitor), &hstring(&p.path)) }.is_ok();
            if !done {
                failed.push(p.path.clone());
            }
            !done
        });
        if let Some(position) = journal.position {
            unsafe {
                let _ = d.SetPosition(DESKTOP_WALLPAPER_POSITION(position));
            }
        }
    }
    if failed.is_empty() {
        let _ = std::fs::remove_file(journal_file());
        for old in outdated(&folder(), &[]) {
            let _ = std::fs::remove_file(old);
        }
        return Ok(());
    }
    journal.save(&journal_file()).map_err(|e| e.to_string())?;
    let failed = failed.join(", ");
    Err(tr!("This picture could not be put back: {failed}", "Gambar ini tidak bisa dikembalikan: {failed}"))
}
