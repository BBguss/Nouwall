//! `nouwallctl capture <dir>`: save what each monitor shows of the wallpapers as
//! BMP, for checking a running wallpaper without uncovering the desktop.

use std::fs;
use std::path::Path;

use nouwall_core::picture::Picture;
use nouwall_core::shown::{shown_on, WallpaperWindow};
use nouwall_core::window::Area;
use nouwall_core::MonitorInfo;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, FindWindowW, GetClassNameW, GetClientRect, GetLayeredWindowAttributes, GetWindowRect,
    LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA,
};

use crate::probe;

const PW_RENDERFULLCONTENT: u32 = 2;

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

unsafe extern "system" fn collect_child(hwnd: HWND, out: LPARAM) -> BOOL {
    if class_name(hwnd) == "nouwall-host" {
        (*(out.0 as *mut Vec<HWND>)).push(hwnd);
    }
    TRUE
}

unsafe extern "system" fn collect_top(hwnd: HWND, out: LPARAM) -> BOOL {
    let _ = EnumChildWindows(Some(hwnd), Some(collect_child), out);
    TRUE
}

/// Every wallpaper window, from the top one to the lowest: Windows lists windows
/// that lie on each other in this order.
fn wallpaper_windows() -> Vec<(HWND, WallpaperWindow)> {
    let mut found: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect_top), LPARAM(&mut found as *mut _ as isize));
    }
    found.dedup();
    let place = |hwnd: HWND| {
        let mut r = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
        let area = Area { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top };
        Some((hwnd, WallpaperWindow { area, fading: is_fading(hwnd) }))
    };
    found.into_iter().filter_map(place).collect()
}

fn is_fading(hwnd: HWND) -> bool {
    let (mut opacity, mut flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    // An error means that it cannot be see-through.
    let known = unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut opacity), Some(&mut flags)) }.is_ok();
    known && flags.contains(LWA_ALPHA) && opacity < 128
}

/// What the wanted monitors (by index) show of the wallpapers. Monitors without
/// one are left out. Works from any process. Takes each picture when it is asked
/// for, so they are not all in memory at once.
pub fn monitors(wanted: impl Fn(usize) -> bool) -> impl Iterator<Item = (MonitorInfo, Result<Picture, String>)> {
    let connected: Vec<MonitorInfo> = probe::monitors().into_iter().filter(|m| wanted(m.index)).collect();
    let (handles, windows): (Vec<HWND>, Vec<WallpaperWindow>) = wallpaper_windows().into_iter().unzip();
    let mut shown: Vec<(HWND, Vec<_>)> = Vec::new();
    for (i, hwnd) in handles.into_iter().enumerate() {
        // One window can cover every monitor.
        let here = connected.iter().filter_map(|m| Some((m.clone(), shown_on(m, &windows).filter(|(n, _)| *n == i)?.1)));
        let here: Vec<_> = here.collect();
        if !here.is_empty() {
            shown.push((hwnd, here));
        }
    }
    shown.sort_by_key(|(_, here)| here[0].0.index);
    shown.into_iter().flat_map(|(hwnd, here)| {
        let whole = picture(hwnd);
        here.into_iter().map(move |(m, (x, y))| {
            let part = whole.as_ref().map(|p| p.crop(x, y, m.width, m.height)).map_err(Clone::clone);
            (m, part)
        })
    })
}

/// What a window shows.
fn picture(hwnd: HWND) -> Result<Picture, String> {
    unsafe {
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r).map_err(|e| e.to_string())?;
        let (w, h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let ok = PrintWindow(hwnd, mem, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool();
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        GetDIBits(mem, bmp, 0, h as u32, Some(pixels.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if !ok {
            return Err("PrintWindow failed".into());
        }
        Ok(Picture::from_bitmap(w as u32, h as u32, &pixels))
    }
}

fn save_bmp(picture: &Picture, path: &Path) -> Result<String, String> {
    let pixels = picture.to_bitmap();
    // BMP file: 14-byte file header + 40-byte info header + bottom-up BGRA rows.
    let mut file = Vec::with_capacity(54 + pixels.len());
    let size = 54 + pixels.len() as u32;
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes());
    file.extend_from_slice(&54u32.to_le_bytes());
    file.extend_from_slice(&40u32.to_le_bytes());
    file.extend_from_slice(&picture.width.to_le_bytes());
    file.extend_from_slice(&picture.height.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&32u16.to_le_bytes());
    file.extend_from_slice(&[0u8; 24]);
    file.extend_from_slice(&pixels);
    fs::write(path, file).map_err(|e| e.to_string())?;
    Ok(format!("{} ({}x{})", path.display(), picture.width, picture.height))
}

/// Capture what each monitor shows into `dir\monitor-N.bmp`, plus the settings
/// window (`settings.bmp`) when it is open.
pub fn capture_all(dir: &Path) -> Vec<Result<String, String>> {
    let _ = fs::create_dir_all(dir);
    let shown = monitors(|_| true).map(|(m, picture)| (picture, format!("monitor-{}.bmp", m.index)));
    let settings = unsafe { FindWindowW(windows::core::w!("nouwall-settings"), None) }.ok();
    let settings = settings.map(|h| (picture(h), "settings.bmp".to_string()));
    shown.chain(settings).map(|(picture, name)| save_bmp(&picture?, &dir.join(name))).collect()
}
