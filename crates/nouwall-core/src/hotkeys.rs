//! Global hotkeys as text (`Ctrl+Alt+Shift+Right`). Off by default, because a
//! registered combination is taken away from every other program.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::tr;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub enabled: bool,
    /// An empty string leaves the action without a hotkey.
    pub next: String,
    pub previous: String,
    pub pause: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            enabled: false,
            next: "Ctrl+Alt+Shift+Right".into(),
            previous: "Ctrl+Alt+Shift+Left".into(),
            pause: "Ctrl+Alt+Shift+P".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HotkeyAction {
    Next,
    Previous,
    Pause,
}

/// A hotkey that does not work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HotkeyProblem {
    pub action: HotkeyAction,
    /// The combination as the user wrote it.
    pub text: String,
    /// Why, as the end of a sentence.
    pub message: String,
}

impl fmt::Display for HotkeyProblem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self { text, message, .. } = self;
        f.write_str(&tr!("Hotkey {text} does not work: {message}", "Hotkey {text} tidak berfungsi: {message}"))
    }
}

/// Modifier bits as `RegisterHotKey` takes them.
pub const MOD_ALT: u32 = 1;
pub const MOD_CTRL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Combo {
    pub modifiers: u32,
    /// Windows virtual-key code.
    pub key: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    UnknownKey(String),
    /// Only modifiers, or two ordinary keys.
    NotOneKey,
    /// Ordinary keys need Ctrl, Alt or Win, or typing would trigger them.
    NeedsModifier,
    /// Another nouwall action uses the same combination.
    Duplicate(HotkeyAction),
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let s = match self {
            HotkeyError::UnknownKey(k) => tr!("unknown key \"{k}\"", "tombol \"{k}\" tidak dikenal"),
            HotkeyError::NotOneKey => tr!("use modifiers plus exactly one key", "pakai tombol pengubah dan tepat satu tombol"),
            HotkeyError::NeedsModifier => tr!("add Ctrl, Alt or Win", "tambahkan Ctrl, Alt, atau Win"),
            HotkeyError::Duplicate(_) => tr!("already used by another nouwall action", "sudah dipakai aksi nouwall lain"),
        };
        f.write_str(&s)
    }
}

const NAMED: &[(&str, u32)] = &[
    ("space", 0x20),
    ("pageup", 0x21),
    ("pagedown", 0x22),
    ("end", 0x23),
    ("home", 0x24),
    ("left", 0x25),
    ("up", 0x26),
    ("right", 0x27),
    ("down", 0x28),
    ("insert", 0x2D),
    ("delete", 0x2E),
    ("numpad0", 0x60),
    ("numpad1", 0x61),
    ("numpad2", 0x62),
    ("numpad3", 0x63),
    ("numpad4", 0x64),
    ("numpad5", 0x65),
    ("numpad6", 0x66),
    ("numpad7", 0x67),
    ("numpad8", 0x68),
    ("numpad9", 0x69),
];

fn key_code(name: &str) -> Option<u32> {
    if let [c] = name.as_bytes() {
        if c.is_ascii_alphanumeric() {
            return Some(u32::from(c.to_ascii_uppercase()));
        }
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        return (1..=24).contains(&n).then_some(0x70 + n - 1);
    }
    NAMED.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
}

pub fn parse(text: &str) -> Result<Combo, HotkeyError> {
    let mut modifiers = 0;
    let mut key = None;
    for part in text.split('+') {
        let name = part.trim().to_ascii_lowercase().replace([' ', '_'], "");
        match name.as_str() {
            "ctrl" | "control" => modifiers |= MOD_CTRL,
            "alt" => modifiers |= MOD_ALT,
            "shift" => modifiers |= MOD_SHIFT,
            "win" | "super" | "meta" => modifiers |= MOD_WIN,
            _ => {
                let code = key_code(&name).ok_or_else(|| HotkeyError::UnknownKey(part.trim().to_string()))?;
                if key.replace(code).is_some() {
                    return Err(HotkeyError::NotOneKey);
                }
            }
        }
    }
    let key = key.ok_or(HotkeyError::NotOneKey)?;
    let function_key = (0x70..=0x87).contains(&key);
    if modifiers & (MOD_CTRL | MOD_ALT | MOD_WIN) == 0 && !function_key {
        return Err(HotkeyError::NeedsModifier);
    }
    Ok(Combo { modifiers, key })
}

/// One configured hotkey and whether it can be registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub action: HotkeyAction,
    pub text: String,
    pub combo: Result<Combo, HotkeyError>,
}

impl Hotkeys {
    /// Every action with a hotkey, checked for typos and for clashes with each
    /// other. Clashes with other programs only show when registering.
    pub fn bindings(&self) -> Vec<Binding> {
        let mut out: Vec<Binding> = Vec::new();
        for (action, text) in
            [(HotkeyAction::Next, &self.next), (HotkeyAction::Previous, &self.previous), (HotkeyAction::Pause, &self.pause)]
        {
            if text.trim().is_empty() {
                continue;
            }
            let mut combo = parse(text);
            if let Ok(c) = combo {
                if let Some(first) = out.iter().find(|b| b.combo == Ok(c)) {
                    combo = Err(HotkeyError::Duplicate(first.action));
                }
            }
            out.push(Binding { action, text: text.trim().to_string(), combo });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_spellings() {
        assert_eq!(parse("Ctrl+Alt+Shift+Right"), Ok(Combo { modifiers: MOD_CTRL | MOD_ALT | MOD_SHIFT, key: 0x27 }));
        assert_eq!(parse(" control + alt + n "), Ok(Combo { modifiers: MOD_CTRL | MOD_ALT, key: 0x4E }));
        assert_eq!(parse("Win+Page Down"), Ok(Combo { modifiers: MOD_WIN, key: 0x22 }));
        assert_eq!(parse("F13"), Ok(Combo { modifiers: 0, key: 0x7C }));
        assert_eq!(parse("Alt+7"), Ok(Combo { modifiers: MOD_ALT, key: 0x37 }));
    }

    #[test]
    fn refuses_unusable_combinations() {
        assert_eq!(parse("Shift+A"), Err(HotkeyError::NeedsModifier));
        assert_eq!(parse("N"), Err(HotkeyError::NeedsModifier));
        assert_eq!(parse("Ctrl+Alt"), Err(HotkeyError::NotOneKey));
        assert_eq!(parse("Ctrl+A+B"), Err(HotkeyError::NotOneKey));
        assert_eq!(parse("Ctrl+Foo"), Err(HotkeyError::UnknownKey("Foo".into())));
        assert_eq!(parse("Ctrl+F25"), Err(HotkeyError::UnknownKey("F25".into())));
        assert_eq!(parse("Ctrl++"), Err(HotkeyError::UnknownKey("".into())));
    }

    #[test]
    fn defaults_are_off_and_valid() {
        let h = Hotkeys::default();
        assert!(!h.enabled);
        let b = h.bindings();
        assert_eq!(b.len(), 3);
        assert!(b.iter().all(|b| b.combo.is_ok()));
    }

    #[test]
    fn own_duplicates_are_reported_on_the_second_one() {
        let h = Hotkeys { next: "Ctrl+Alt+N".into(), previous: "alt+ctrl+n".into(), pause: " ".into(), ..Default::default() };
        let b = h.bindings();
        assert_eq!(b.len(), 2);
        assert!(b[0].combo.is_ok());
        assert_eq!(b[1].combo, Err(HotkeyError::Duplicate(HotkeyAction::Next)));
    }
}
