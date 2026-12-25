//! Saves the frame on screen as the normal Windows wallpaper, so the desktop
//! looks right when nouwall is closed, and puts the user's own wallpaper back.

use std::path::{Path, PathBuf};

use nouwall_core::picture;
use nouwall_core::still::{
    cached, colour_copy, colour_frame, frame_file, outdated, shared_picture, Background, Cached, Journal, NoCopy, Picture, Shown,
};
use nouwall_core::tr;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD};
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

fn journal() -> Result<Journal, String> {
    Journal::load(&journal_file()).map_err(|e| format!("{}: {e}", journal_file().display()))
}

pub fn can_restore() -> bool {
    journal().is_ok_and(|j| j.can_restore())
}

unsafe fn take_string(s: PWSTR) -> String {
    let text = s.to_string().unwrap_or_default();
    CoTaskMemFree(Some(s.0 as *const _));
    text
}

fn connect() -> windows::core::Result<IDesktopWallpaper> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
}

/// Names Windows uses for the monitors: the connected ones, and others that it
/// still has a wallpaper for.
fn monitor_names(d: &IDesktopWallpaper) -> windows::core::Result<Vec<String>> {
    unsafe { (0..d.GetMonitorDevicePathCount()?).map(|i| Ok(take_string(d.GetMonitorDevicePathAt(i)?))).collect() }
}

fn current(d: &IDesktopWallpaper, monitor: &str) -> windows::core::Result<Picture> {
    let path = unsafe { take_string(d.GetWallpaper(&hstring(monitor))?) };
    Ok(Picture::new(monitor, path))
}

fn set(d: &IDesktopWallpaper, monitor: &str, file: &Path) -> Result<(), String> {
    unsafe { d.SetWallpaper(&hstring(monitor), &hstring(&file.to_string_lossy())) }.map_err(|e| format!("{}: {e}", file.display()))
}

fn enable(d: &IDesktopWallpaper, on: bool) {
    if let Err(e) = unsafe { d.Enable(on) } {
        log::warn!("still: turn the background on or off: {e}");
    }
}

/// The colour behind the pictures, as `0xBBGGRR`.
fn colour(d: &IDesktopWallpaper) -> Result<u32, String> {
    unsafe { d.GetBackgroundColor() }.map(|c| c.0).map_err(|e| e.to_string())
}

/// Set the picture that Windows shows once more, so that it is surely painted
/// again. Returns false and changes nothing for a plain colour, a slideshow,
/// Spotlight, a picture whose file is gone, or when Windows does not say. Needs
/// COM, and waits for Explorer and every other window that is told about it.
pub fn set_again() -> bool {
    let Ok(d) = connect() else { return false };
    if background(&d) != Some(Background::Pictures) {
        return false;
    }
    let shown = monitor_names(&d).and_then(|names| names.iter().map(|n| current(&d, n)).collect::<windows::core::Result<Vec<_>>>());
    shown.is_ok_and(|s| shared_picture(&s, Path::is_file).is_some_and(desktop::set_again))
}

fn background(d: &IDesktopWallpaper) -> Option<Background> {
    let kind = registry(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers"), "BackgroundType", RRF_RT_REG_DWORD);
    let kind = kind.and_then(|v| v.try_into().ok()).map(u32::from_le_bytes);
    unsafe { d.GetStatus() }.ok().map(|s| Background::of(s.0, kind))
}

/// A value from the settings of the user.
fn registry(key: PCWSTR, name: &str, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let name = hstring(name);
    let read = |data: Option<*mut _>, size: &mut u32| unsafe { RegGetValueW(HKEY_CURRENT_USER, key, &name, kind, None, data, Some(size)) }.is_ok();
    let mut size = 0;
    let mut data = read(None, &mut size).then(|| vec![0u8; size as usize])?;
    let read = read(Some(data.as_mut_ptr().cast()), &mut size);
    data.truncate(size as usize);
    read.then_some(data)
}

/// The copies that Windows has of the wallpaper: one for all monitors, or one each.
fn windows_copies() -> Vec<Cached> {
    let each = (0..16).map(|n| (format!("TranscodedImageCache_{n:03}"), format!("Transcoded_{n:03}")));
    let all = std::iter::once(("TranscodedImageCache".to_string(), "TranscodedWallpaper".to_string())).chain(each);
    let read = |(value, file): (String, String)| {
        let about = registry(w!(r"Control Panel\Desktop"), &value, RRF_RT_REG_BINARY)?;
        Some(Cached::new(paths::windows_themes_dir().join(file), &about))
    };
    all.filter_map(read).collect()
}

/// Delete the frames and copies that neither Windows nor the journal uses, other
/// than `needed`.
fn tidy(d: &IDesktopWallpaper, needed: impl IntoIterator<Item = PathBuf>) {
    let used = monitor_names(d).and_then(|names| names.iter().map(|n| Ok(current(d, n)?.path.into())).collect());
    let Ok::<Vec<PathBuf>, windows::core::Error>(mut keep) = used else { return };
    let Ok(journal) = journal() else { return };
    keep.extend(journal.before.into_iter().chain(journal.behind).map(|b| b.copy.into()));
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
    let saved = save_frames(&d, wanted, &mut step);
    tidy(&d, saved.iter().flatten().map(|f| f.file.clone()));
    let frames = saved?;
    log::info!("saved the current frame of {} monitors as Windows wallpaper", frames.len());
    Ok(frames.iter().map(|f| f.index).collect())
}

struct Frame {
    /// Of the monitor.
    index: usize,
    monitor: String,
    picture: picture::Picture,
    file: PathBuf,
}

fn save_frames(d: &IDesktopWallpaper, wanted: impl Fn(usize) -> bool, mut step: impl FnMut(&str)) -> Result<Vec<Frame>, String> {
    let background = background(d).unwrap_or(Background::Pictures);
    if background == Background::Changing {
        return Err(tr!(
            "Windows is changing its wallpaper by itself (slideshow or Spotlight). Choose a single picture in the Windows settings first.",
            "Windows sedang mengganti wallpapernya sendiri (slideshow atau Spotlight). Pilih satu gambar dulu di pengaturan Windows."
        ));
    }
    let names = monitor_names(d).map_err(|e| e.to_string())?;
    let mut frames: Vec<Frame> = Vec::new();
    for (m, picture) in capture::monitors(wanted) {
        let picture = picture?;
        let Some(name) = names.iter().find(|n| n.eq_ignore_ascii_case(&m.id)) else { continue };
        if picture.is_plain() {
            log::warn!("still: monitor {} shows nothing", m.index);
            continue;
        }
        frames.push(Frame { index: m.index, monitor: name.clone(), picture, file: frame_file(&folder(), m.index, unix_now()) });
        step(&format!("picture of monitor {} taken", m.index));
    }
    if frames.is_empty() {
        return Err(tr!("No wallpaper is visible right now", "Tidak ada wallpaper yang terlihat saat ini"));
    }
    let position = unsafe { d.GetPosition() }.ok();
    // The background is on or off for all monitors at once.
    let plain = background == Background::Plain;
    let changing = names.iter().filter(|n| plain || frames.iter().any(|f| f.monitor == **n));
    let pictures = changing.map(|n| current(d, n)).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    let before = Shown { pictures, position: position.map(|p| p.0), background };
    let mut journal = journal()?;
    let kept = windows_copies();
    let changed = journal.remember(&before, &folder(), &copies(), |p| cached(p, &kept).map(Path::to_path_buf)).map_err(no_copy)?;
    step("earlier wallpaper remembered");
    for f in &frames {
        f.picture.save_png(&f.file).map_err(|e| e.to_string())?;
        step(&format!("frame of monitor {} saved", f.index));
    }
    let mut files: Vec<(&str, &Path)> = frames.iter().map(|f| (f.monitor.as_str(), f.file.as_path())).collect();
    // Once the background is on, Windows shows some older picture on a monitor that
    // gets none from here. A picture of the colour looks the same as before.
    let blank = if plain { Some(colour_frame(&folder(), colour(d)?).map_err(|e| e.to_string())?) } else { None };
    if let Some(blank) = &blank {
        files.extend(names.iter().filter(|n| frames.iter().all(|f| f.monitor != **n)).map(|n| (n.as_str(), blank.as_path())));
    }
    if changed {
        journal.save(&journal_file()).map_err(|e| e.to_string())?;
    }
    if plain {
        // Also before it is on, so the older picture is not seen in between.
        for (monitor, file) in &files {
            let _ = set(d, monitor, file);
            step("frame set before the background is on");
        }
        enable(d, true);
        step("background turned on");
    }
    // A frame is as large as its monitor, so only these two show it wrong. The
    // pictures of other monitors keep the way they are fitted.
    let wrong = position.is_none_or(|p| p == DWPOS_TILE || p == DWPOS_SPAN);
    let connected = probe::monitors();
    if wrong || frames.len() == connected.len() {
        let _ = unsafe { d.SetPosition(DWPOS_FILL) };
    }
    for (monitor, file) in &files {
        match set(d, monitor, file) {
            Err(e) if connected.iter().any(|m| m.id.eq_ignore_ascii_case(monitor)) => return Err(e),
            Err(e) => log::info!("still: a monitor that is not connected: {e}"),
            Ok(()) => step("frame set as Windows wallpaper"),
        }
    }
    Ok(frames)
}

fn no_copy(e: NoCopy) -> String {
    let NoCopy { path, source } = e;
    tr!(
        "The current Windows wallpaper could not be put back later, because its file cannot be copied ({path}: {source}). Choose a picture in the Windows settings and try again.",
        "Wallpaper Windows saat ini nanti tidak bisa dikembalikan, karena filenya tidak bisa disalin ({path}: {source}). Pilih gambar di pengaturan Windows lalu coba lagi."
    )
}

/// Give a monitor what it had before.
fn set_back(d: &IDesktopWallpaper, p: &Picture) -> Result<(), String> {
    if p.path.is_empty() {
        // Without any picture the others would lose theirs as well.
        let file = colour_copy(&copies(), colour(d)?).map_err(|e| e.to_string())?;
        return set(d, &p.monitor, &file);
    }
    set(d, &p.monitor, p.file().ok_or_else(|| format!("{} is gone", p.path))?)
}

/// Turn the background off, and then set the pictures again that were behind the
/// colour. Nobody may see them: with the background on none is set. Returns false when
/// it stays on.
fn turn_off(d: &IDesktopWallpaper, behind: &[Picture]) -> bool {
    let is_off = || background(d) == Some(Background::Plain);
    enable(d, false);
    if !is_off() {
        return false;
    }
    let failed = |e: String| log::warn!("still: behind the colour: {e}");
    // Should Windows turn the background on for a picture, it is one of the colour: every
    // monitor gets that first, and the pictures of the user only if the background is off.
    let blank = colour(d).and_then(|c| colour_frame(&folder(), c).map_err(|e| e.to_string()));
    let tried = |p: &&Picture| blank.clone().and_then(|b| set(d, &p.monitor, &b)).map_err(failed).is_ok();
    let ready: Vec<&Picture> = behind.iter().filter(tried).collect();
    for p in ready {
        if !is_off() {
            break;
        }
        let _ = set_back(d, p).map_err(failed);
    }
    if is_off() {
        return true;
    }
    log::warn!("still: Windows turned the background on, so nothing is set behind the colour");
    desktop::clear_static_wallpaper();
    enable(d, false);
    is_off()
}

/// Put back the wallpaper from before the first saved frame, on every monitor that
/// still shows a frame.
pub fn restore() -> Result<(), String> {
    let mut journal = journal()?;
    if !journal.can_restore() {
        return Err(tr!("There is no earlier Windows wallpaper to put back", "Tidak ada wallpaper Windows sebelumnya untuk dikembalikan"));
    }
    let d = connect().map_err(|e| e.to_string())?;
    let names = monitor_names(&d).map_err(|e| e.to_string())?;
    let pictures = names.iter().map(|n| current(&d, n)).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    let now = Shown { pictures, position: None, background: background(&d).unwrap_or(Background::Pictures) };
    let connected = probe::monitors();
    let back = journal.put_back(&now, &folder(), |name| connected.iter().any(|m| m.id.eq_ignore_ascii_case(name)));
    let (mut failed, mut away) = (Vec::new(), Vec::new());
    if back.clear {
        desktop::clear_static_wallpaper();
    } else {
        for p in &back.monitors {
            let Err(e) = set_back(&d, p) else { continue };
            log::warn!("still: put back: {e}");
            let here = connected.iter().any(|m| p.is_on(&m.id));
            if here { &mut failed } else { &mut away }.push(p.clone());
        }
    }
    if let Some(position) = back.position {
        let _ = unsafe { d.SetPosition(DESKTOP_WALLPAPER_POSITION(position)) };
    }
    // Last, so that nothing after it can turn the background on.
    let is_on = back.clear && journal.plain && !turn_off(&d, &back.behind);
    let nothing_done = !back.clear && back.monitors.len() == failed.len() + away.len();
    let waiting = !away.is_empty();
    let name = |p: &Picture| if p.path.is_empty() { tr!("plain colour", "warna polos") } else { p.path.clone() };
    let lost = failed.iter().map(name).collect::<Vec<_>>().join(", ");
    // What is left can be tried again: a drive or a monitor may come back.
    let set: Vec<PathBuf> = back.behind.iter().flat_map(|p| [&p.path, &p.copy]).map(PathBuf::from).collect();
    if is_on && !back.behind.is_empty() {
        journal.behind = back.behind;
    } else {
        journal.before = [failed, away, back.hidden].concat();
        journal.behind = Vec::new();
    }
    if journal.before.is_empty() {
        let _ = std::fs::remove_file(journal_file());
    } else {
        journal.save(&journal_file()).map_err(|e| e.to_string())?;
    }
    tidy(&d, set);
    if !lost.is_empty() {
        return Err(tr!("This picture could not be put back: {lost}", "Gambar ini tidak bisa dikembalikan: {lost}"));
    }
    if nothing_done && waiting {
        return Err(tr!("The monitor with the saved frame is not connected right now", "Monitor dengan frame yang disimpan sedang tidak tersambung"));
    }
    if nothing_done && back.kept {
        return Err(tr!(
            "You chose another Windows wallpaper since then, so there is nothing to put back",
            "Wallpaper Windows sudah Anda ganti sejak itu, jadi tidak ada yang perlu dikembalikan"
        ));
    }
    Ok(())
}
