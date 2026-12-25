//! Global hotkeys, sent as `WM_HOTKEY` to the controller window. The rules for
//! writing them are in `nouwall_core::hotkeys`.

use nouwall_core::hotkeys::{HotkeyAction, HotkeyProblem, Hotkeys};
use nouwall_core::tr;
use windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT};

const ACTIONS: [(HotkeyAction, &str); 3] =
    [(HotkeyAction::Next, "next"), (HotkeyAction::Previous, "previous"), (HotkeyAction::Pause, "toggle")];

fn id(action: HotkeyAction) -> i32 {
    ACTIONS.iter().position(|(a, _)| *a == action).map_or(0, |i| i as i32 + 1)
}

/// Engine command for the hotkey id in `WM_HOTKEY`.
pub fn command(id: usize) -> Option<&'static str> {
    ACTIONS.get(id.checked_sub(1)?).map(|(_, c)| *c)
}

/// Replace the registered hotkeys by the ones in `keys`. Must run on the thread
/// of `window`. Returns what the user should know: typos and combinations that
/// another program already has.
pub fn register(window: HWND, keys: &Hotkeys) -> Vec<HotkeyProblem> {
    for (action, _) in ACTIONS {
        unsafe {
            let _ = UnregisterHotKey(Some(window), id(action));
        }
    }
    if !keys.enabled {
        return Vec::new();
    }
    let mut problems = Vec::new();
    for b in keys.bindings() {
        let result = match &b.combo {
            Err(e) => Err(e.to_string()),
            Ok(c) => unsafe { RegisterHotKey(Some(window), id(b.action), HOT_KEY_MODIFIERS(c.modifiers) | MOD_NOREPEAT, c.key) }.map_err(|e| {
                if e.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
                    tr!("another program already uses it", "sudah dipakai program lain")
                } else {
                    e.to_string()
                }
            }),
        };
        if let Err(message) = result {
            let problem = HotkeyProblem { action: b.action, text: b.text.clone(), message };
            log::warn!("{problem}");
            problems.push(problem);
        }
    }
    problems
}
