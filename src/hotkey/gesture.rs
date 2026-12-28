//! Hotkey gesture: a set of modifiers plus one key (keyboard virtual-key or
//! mouse button). Pure data + parsing/formatting; no Win32 here.

use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const CTRL: Modifiers = Modifiers(1 << 0);
    pub const ALT: Modifiers = Modifiers(1 << 1);
    pub const SHIFT: Modifiers = Modifiers(1 << 2);
    pub const WIN: Modifiers = Modifiers(1 << 3);

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn from_bits(bits: u8) -> Modifiers {
        Modifiers(bits & 0x0F)
    }

    pub const fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Modifiers) -> Modifiers {
        Modifiers(self.0 | other.0)
    }

    fn names(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.contains(Modifiers::CTRL) {
            out.push("Ctrl");
        }
        if self.contains(Modifiers::ALT) {
            out.push("Alt");
        }
        if self.contains(Modifiers::SHIFT) {
            out.push("Shift");
        }
        if self.contains(Modifiers::WIN) {
            out.push("Win");
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    /// Keyboard virtual-key code (Win32 `VK_*`).
    Vk(u16),
    MouseLeft,
    MouseRight,
    MouseMiddle,
    MouseX1,
    MouseX2,
}

impl Key {
    pub fn parse(token: &str) -> Result<Self, String> {
        let lower = token.to_lowercase();
        let named = match lower.as_str() {
            "space" => Some(0x20),
            "enter" | "return" => Some(0x0D),
            "tab" => Some(0x09),
            "esc" | "escape" => Some(0x1B),
            "backspace" => Some(0x08),
            "insert" | "ins" => Some(0x2D),
            "delete" | "del" => Some(0x2E),
            "home" => Some(0x24),
            "end" => Some(0x23),
            "pgup" | "pageup" => Some(0x21),
            "pgdn" | "pagedown" => Some(0x22),
            "up" => Some(0x26),
            "down" => Some(0x28),
            "left" => Some(0x25),
            "right" => Some(0x27),
            "capslock" => Some(0x14),
            "numlock" => Some(0x90),
            "scrolllock" => Some(0x91),
            "printscreen" | "prtsc" => Some(0x2C),
            "pause" => Some(0x13),
            "apps" => Some(0x5D),
            "volumemute" => Some(0xAD),
            "volumedown" => Some(0xAE),
            "volumeup" => Some(0xAF),
            "medianext" => Some(0xB0),
            "mediaprev" => Some(0xB1),
            "mediastop" => Some(0xB2),
            "mediaplaypause" | "playpause" => Some(0xB3),
            _ => None,
        };
        if let Some(vk) = named {
            return Ok(Key::Vk(vk));
        }

        if let Some(rest) = lower.strip_prefix('f') {
            if let Ok(n) = rest.parse::<u16>() {
                if (1..=24).contains(&n) {
                    return Ok(Key::Vk(0x70 + n - 1));
                }
            }
        }

        let chars: Vec<char> = token.chars().collect();
        if chars.len() == 1 {
            let c = chars[0];
            if c.is_ascii_alphanumeric() {
                return Ok(Key::Vk(c.to_ascii_uppercase() as u16));
            }
            let symbol = match c {
                ';' => Some(0xBA),
                '=' => Some(0xBB),
                ',' => Some(0xBC),
                '-' => Some(0xBD),
                '.' => Some(0xBE),
                '/' => Some(0xBF),
                '`' => Some(0xC0),
                '[' => Some(0xDB),
                '\\' => Some(0xDC),
                ']' => Some(0xDD),
                '\'' => Some(0xDE),
                _ => None,
            };
            if let Some(vk) = symbol {
                return Ok(Key::Vk(vk));
            }
        }

        let mouse = match lower.as_str() {
            "mouseleft" | "lbutton" | "lmb" => Some(Key::MouseLeft),
            "mouseright" | "rbutton" | "rmb" => Some(Key::MouseRight),
            "mousemiddle" | "mbutton" | "mmb" => Some(Key::MouseMiddle),
            "xbutton1" | "x1" | "mouse4" => Some(Key::MouseX1),
            "xbutton2" | "x2" | "mouse5" => Some(Key::MouseX2),
            _ => None,
        };
        if let Some(k) = mouse {
            return Ok(k);
        }
        Err(format!("unknown key: `{token}`"))
    }

    pub fn label(self) -> String {
        match self {
            Key::Vk(vk) => match vk {
                0x08 => "Backspace".into(),
                0x09 => "Tab".into(),
                0x0D => "Enter".into(),
                0x13 => "Pause".into(),
                0x14 => "CapsLock".into(),
                0x1B => "Esc".into(),
                0x20 => "Space".into(),
                0x21 => "PageUp".into(),
                0x22 => "PageDown".into(),
                0x23 => "End".into(),
                0x24 => "Home".into(),
                0x25 => "Left".into(),
                0x26 => "Up".into(),
                0x27 => "Right".into(),
                0x28 => "Down".into(),
                0x2C => "PrintScreen".into(),
                0x2D => "Insert".into(),
                0x2E => "Delete".into(),
                0x5D => "Apps".into(),
                0x90 => "NumLock".into(),
                0x91 => "ScrollLock".into(),
                0xAD => "VolumeMute".into(),
                0xAE => "VolumeDown".into(),
                0xAF => "VolumeUp".into(),
                0xB0 => "MediaNext".into(),
                0xB1 => "MediaPrev".into(),
                0xB2 => "MediaStop".into(),
                0xB3 => "MediaPlayPause".into(),
                0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
                0x70..=0x87 => format!("F{}", vk - 0x6F),
                0xBA => ";".into(),
                0xBB => "=".into(),
                0xBC => ",".into(),
                0xBD => "-".into(),
                0xBE => ".".into(),
                0xBF => "/".into(),
                0xC0 => "`".into(),
                0xDB => "[".into(),
                0xDC => "\\".into(),
                0xDD => "]".into(),
                0xDE => "'".into(),
                other => format!("Vk{other:#04X}"),
            },
            Key::MouseLeft => "MouseLeft".into(),
            Key::MouseRight => "MouseRight".into(),
            Key::MouseMiddle => "MouseMiddle".into(),
            Key::MouseX1 => "XButton1".into(),
            Key::MouseX2 => "XButton2".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct HotkeyGesture {
    pub modifiers: Modifiers,
    pub key: Key,
}

impl HotkeyGesture {
    /// Parses `Ctrl+Shift+M`, `Alt+XButton1`, `F11`, `MediaPlayPause`, ...
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty hotkey gesture".into());
        }
        let mut modifiers = Modifiers::NONE;
        let mut key: Option<Key> = None;
        for raw in text.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                return Err(format!("empty token in hotkey gesture: `{text}`"));
            }
            let lower = token.to_lowercase();
            let modifier = match lower.as_str() {
                "ctrl" | "control" => Some(Modifiers::CTRL),
                "alt" => Some(Modifiers::ALT),
                "shift" => Some(Modifiers::SHIFT),
                "win" | "windows" | "super" | "meta" => Some(Modifiers::WIN),
                _ => None,
            };
            if let Some(m) = modifier {
                modifiers = modifiers.union(m);
                continue;
            }
            if key.is_some() {
                return Err(format!("more than one key in hotkey gesture: `{text}`"));
            }
            key = Some(Key::parse(token)?);
        }
        let key = key.ok_or_else(|| format!("hotkey gesture has no key: `{text}`"))?;
        Ok(Self { modifiers, key })
    }

    /// True when a raw input event matches this gesture.
    ///
    /// Modifier sets must match exactly unless `ignore_modifiers` is set.
    pub fn matches(&self, key: Key, modifiers: Modifiers, ignore_modifiers: bool) -> bool {
        self.key == key && (ignore_modifiers || self.modifiers.bits() == modifiers.bits())
    }
}

impl fmt::Display for HotkeyGesture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for name in self.modifiers.names() {
            write!(f, "{name}+")?;
        }
        write!(f, "{}", self.key.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vk(g: &str) -> HotkeyGesture {
        HotkeyGesture::parse(g).unwrap()
    }

    #[test]
    fn parses_modifiers_case_insensitively() {
        let g = vk("ctrl+SHIFT+m");
        assert_eq!(g.modifiers, Modifiers::CTRL.union(Modifiers::SHIFT));
        assert_eq!(g.key, Key::Vk(b'M' as u16));
        assert_eq!(g.to_string(), "Ctrl+Shift+M");
    }

    #[test]
    fn parses_every_modifier() {
        let g = vk("Control+Alt+Win+Delete");
        assert!(g.modifiers.contains(Modifiers::CTRL));
        assert!(g.modifiers.contains(Modifiers::ALT));
        assert!(g.modifiers.contains(Modifiers::WIN));
        assert_eq!(g.key, Key::Vk(0x2E));
        assert_eq!(g.to_string(), "Ctrl+Alt+Win+Delete");
    }

    #[test]
    fn parses_function_keys_and_mouse_buttons() {
        assert_eq!(vk("F12").key, Key::Vk(0x7B));
        assert_eq!(vk("f1").key, Key::Vk(0x70));
        assert_eq!(vk("F24").key, Key::Vk(0x87));
        assert_eq!(vk("XButton1").key, Key::MouseX1);
        assert_eq!(vk("ctrl+xbutton2").key, Key::MouseX2);
        assert_eq!(vk("MouseMiddle").key, Key::MouseMiddle);
        assert_eq!(vk("mediaplaypause").key, Key::Vk(0xB3));
        assert_eq!(vk("-").key, Key::Vk(0xBD));
    }

    #[test]
    fn rejects_malformed_gestures() {
        assert!(HotkeyGesture::parse("").is_err());
        assert!(HotkeyGesture::parse("Ctrl").is_err());
        assert!(HotkeyGesture::parse("Ctrl+").is_err());
        assert!(HotkeyGesture::parse("Ctrl+A+B").is_err());
        assert!(HotkeyGesture::parse("Ctrl+NotAKey").is_err());
        assert!(HotkeyGesture::parse("F25").is_err());
        assert!(HotkeyGesture::parse("F0").is_err());
        assert!(HotkeyGesture::parse("++").is_err());
    }

    #[test]
    fn display_roundtrips_through_parse() {
        for text in [
            "Ctrl+Alt+Shift+Win+F9",
            "Shift+XButton1",
            "MediaPlayPause",
            "MouseRight",
            "Ctrl+;",
        ] {
            let g = vk(text);
            assert_eq!(vk(&g.to_string()), g);
        }
    }

    #[test]
    fn matches_exact_modifiers_unless_ignored() {
        let g = vk("Ctrl+M");
        let m = Key::Vk(b'M' as u16);
        assert!(g.matches(m, Modifiers::CTRL, false));
        assert!(!g.matches(m, Modifiers::CTRL.union(Modifiers::SHIFT), false));
        assert!(!g.matches(m, Modifiers::NONE, false));
        assert!(g.matches(m, Modifiers::CTRL.union(Modifiers::ALT), true));
        assert!(!g.matches(Key::Vk(b'N' as u16), Modifiers::CTRL, true));
    }

    #[test]
    fn unknown_vk_formats_and_parses_stable_label() {
        // Not parseable back (by design), but the label must not panic.
        assert_eq!(Key::Vk(0x10).label(), "Vk0x10");
    }
}
