//! What schedule and per-app rules look at: the clock, the light/dark setting of
//! Windows and the programs that run.

use std::collections::BTreeSet;

use nouwall_core::schedule::{Day, LocalTime};
use nouwall_core::{app_rules, Config, Moment, Programs, Theme};
use windows::core::{w, BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HWND, LPARAM, TRUE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
};

use crate::commands::unix_now;
use crate::desktop;
use crate::util::from_wide;

fn local_time() -> LocalTime {
    let t = unsafe { GetLocalTime() };
    LocalTime { day: Day::from_sunday_based(t.wDayOfWeek), minute: t.wHour * 60 + t.wMinute }
}

/// "Choose your mode" for apps in the Windows settings.
pub fn theme() -> Option<Theme> {
    let (mut light, mut size) = (0u32, 4u32);
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    (found == ERROR_SUCCESS).then_some(if light == 0 { Theme::Dark } else { Theme::Light })
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn running() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Handle) else { return out };
        let mut p = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list.0, &mut p).is_ok();
        while more {
            out.push(from_wide(&p.szExeFile));
            more = Process32NextW(list.0, &mut p).is_ok();
        }
    }
    out
}

/// File of the program that owns a window.
fn program_of(window: HWND) -> Option<String> {
    unsafe {
        let mut id = 0u32;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?);
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// File names of the programs with a window on the screen or the taskbar, for
/// choosing one in an app rule.
pub fn open_programs() -> Vec<String> {
    unsafe extern "system" fn collect(window: HWND, out: LPARAM) -> BOOL {
        // SAFETY: `out` is the set below, which outlives the enumeration.
        let out = &mut *(out.0 as *mut BTreeSet<String>);
        if IsWindowVisible(window).as_bool() && GetWindowTextLengthW(window) > 0 && !desktop::is_shell_or_own(window) && !desktop::is_cloaked(window) {
            out.extend(program_of(window).map(|p| app_rules::program_name(&p)));
        }
        TRUE
    }
    let mut out: BTreeSet<String> = BTreeSet::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&raw mut out as isize));
    }
    out.into_iter().filter(|p| !p.starts_with("nouwall")).collect()
}

/// The situation right now. Programs are only looked up when a rule asks.
pub fn moment(config: &Config) -> Moment {
    let rules = &config.app_rules;
    let list = if app_rules::needs_process_list(rules) { running() } else { Vec::new() };
    let front = if app_rules::needs_focus(rules) { program_of(unsafe { GetForegroundWindow() }) } else { None };
    Moment { time: local_time(), unix: unix_now(), theme: theme(), programs: Programs::new(list, front.as_deref()) }
}
