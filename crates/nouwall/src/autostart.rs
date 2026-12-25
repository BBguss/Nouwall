//! "Start with Windows" through `HKCU\...\CurrentVersion\Run`.

use std::path::PathBuf;

use nouwall_core::autostart;
use windows::core::w;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

use crate::util::{from_wide, pcwstr, wide};

const RUN_KEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: windows::core::PCWSTR = w!("nouwall");

pub fn is_enabled() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

/// `nouwall.exe`, also when `nouwallctl.exe` started the engine.
fn engine_exe() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let engine = exe.with_file_name("nouwall.exe");
    Ok(if engine.is_file() { engine } else { exe })
}

fn read() -> Option<String> {
    let mut buf = vec![0u16; 2048];
    let mut bytes = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut bytes)) };
    r.is_ok().then(|| from_wide(&buf))
}

fn write(command: &str) -> Result<(), String> {
    let data = wide(command);
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, REG_SZ.0, Some(pcwstr(&data).0 as *const _), (data.len() * 2) as u32) }
        .ok()
        .map_err(|e| e.to_string())
}

pub fn set(enabled: bool) -> Result<(), String> {
    if enabled {
        return write(&autostart::command(&engine_exe().map_err(|e| e.to_string())?));
    }
    let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) };
    if r.is_ok() || r.0 == 2 {
        Ok(())
    } else {
        Err(format!("registry error {}", r.0))
    }
}

/// When "Start with Windows" is on but starts another copy (the folder was moved,
/// or a new version was unpacked next to the old one), let it start this one.
pub fn repair() {
    let (Some(stored), Ok(exe)) = (read(), engine_exe()) else { return };
    // Explorer runs programs inside a zip from a temporary folder.
    if cfg!(debug_assertions) || exe.starts_with(std::env::temp_dir()) {
        return;
    }
    if let Some(command) = autostart::repaired(&stored, &exe) {
        match write(&command) {
            Ok(()) => log::info!("start with Windows now runs {}", exe.display()),
            Err(e) => log::warn!("start with Windows still runs {stored}: {e}"),
        }
    }
}
