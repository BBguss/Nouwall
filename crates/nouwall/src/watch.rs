//! Keeps the engine quiet: Windows says when another window comes to the front,
//! moves or is minimized, so the engine can look less often by itself, and an
//! engine with nothing to show runs in the efficiency mode of Windows.

use std::cell::Cell;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{
    GetCurrentProcess, ProcessPowerThrottling, SetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, EVENT_OBJECT_REORDER, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART,
    EVENT_SYSTEM_MOVESIZEEND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

thread_local! {
    static CHANGED: Cell<bool> = const { Cell::new(false) };
    /// The window whose children `DesktopEvents` is about.
    static PROGMAN: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    CHANGED.with(|c| c.set(true));
}

unsafe extern "system" fn on_reorder(_: HWINEVENTHOOK, _: u32, window: HWND, _: i32, _: i32, _: u32, _: u32) {
    if window == PROGMAN.with(Cell::get) {
        CHANGED.with(|c| c.set(true));
    }
}

/// Counts as a change for `WindowEvents` when Explorer orders the windows inside
/// Progman in another way.
pub struct DesktopEvents(HWINEVENTHOOK);

impl DesktopEvents {
    /// `None` when Windows refused. Somebody has to look from time to time anyway.
    pub fn new(progman: HWND) -> Option<Self> {
        PROGMAN.with(|p| p.set(progman));
        let mut process = 0;
        // SAFETY: the callback only touches thread-local values of this thread. Only
        // the thread of the desktop is watched, so this is quiet.
        let hook = unsafe {
            let thread = GetWindowThreadProcessId(progman, Some(&mut process));
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            SetWinEventHook(EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, None, Some(on_reorder), process, thread, flags)
        };
        (!hook.is_invalid()).then_some(Self(hook))
    }
}

impl Drop for DesktopEvents {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

/// Events about the windows of other programs. They arrive through the message
/// loop of the thread that made this.
pub struct WindowEvents {
    hooks: Vec<HWINEVENTHOOK>,
}

impl WindowEvents {
    pub fn new() -> Self {
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        ];
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let hooks = ranges.map(|(min, max)| {
            // SAFETY: the callback only touches a thread-local value of this thread.
            unsafe { SetWinEventHook(min, max, None, Some(on_event), 0, 0, flags) }
        });
        Self { hooks: hooks.into_iter().filter(|h| !h.is_invalid()).collect() }
    }

    /// False when Windows refused some of the events.
    pub fn is_complete(&self) -> bool {
        self.hooks.len() == 3
    }

    /// True when something happened since the last call.
    pub fn take_changed(&self) -> bool {
        CHANGED.with(|c| c.take())
    }
}

impl Default for WindowEvents {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WindowEvents {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

/// Efficiency mode for the whole process: slower, cooler cores, and requests for
/// a finer system timer (by us or a library) do not count. `false` leaves the
/// decision to Windows again.
pub fn set_efficient(on: bool) {
    let set = |mask: u32| {
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: mask,
            StateMask: mask,
        };
        // SAFETY: the structure and its size belong together.
        unsafe {
            SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const state).cast(), std::mem::size_of_val(&state) as u32)
        }
    };
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    let done = match on {
        // Windows 10 does not know the part about the timer.
        true => set(speed | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION).or_else(|_| set(speed)),
        false => set(0),
    };
    match done {
        Ok(()) => log::debug!("efficiency mode: {on}"),
        Err(e) => log::debug!("efficiency mode is not available: {e}"),
    }
}
