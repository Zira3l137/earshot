//! The global record hotkey: turning a pressed key combo into a [`HotKey`],
//! showing it to people, and registering it with the OS.

use std::fmt::Write as _;
use std::str::FromStr as _;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

pub const DEFAULT: &str = "control+alt+KeyR";

/// A key combo as GPUI reports it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Combo<'a> {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// GPUI's key name: `"r"`, `"f5"`, `"space"`, `"pageup"`, `"-"`...
    pub key: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rejected {
    /// Letters on a non-Latin layout. GPUI can't tell us the physical key.
    NonLatinKey,
    UnknownKey,
    /// A plain or Shift-only key would fire while typing.
    NeedsModifier,
}

impl Rejected {
    pub fn message(&self) -> &'static str {
        match self {
            Rejected::NonLatinKey => "Switch to an English layout to set this key",
            Rejected::UnknownKey => "That key can't be a hotkey",
            Rejected::NeedsModifier => "Add Ctrl, Alt or Win (F-keys work alone)",
        }
    }
}

impl Combo<'_> {
    pub fn to_hotkey(self) -> Result<HotKey, Rejected> {
        let mut shift = self.shift;
        // GPUI reports Shift+- as "_" with Shift cleared. Undo that (US layout).
        let key = match self.key {
            "~" => "`",
            "_" => "-",
            "+" => "=",
            "{" => "[",
            "}" => "]",
            "|" => "\\",
            ":" => ";",
            "\"" => "'",
            "<" => ",",
            ">" => ".",
            "?" => "/",
            other => {
                if other.chars().count() == 1 && !other.is_ascii() {
                    return Err(Rejected::NonLatinKey);
                }
                other
            }
        };
        if key != self.key {
            shift = true;
        }

        let is_function_key = key.len() > 1
            && key.starts_with('f')
            && key[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n));
        if !(self.control || self.alt || self.win || is_function_key) {
            return Err(Rejected::NeedsModifier);
        }

        let mut text = String::new();
        for (on, name) in [
            (self.control, "control"),
            (self.alt, "alt"),
            (shift, "shift"),
            (self.win, "super"),
        ] {
            if on {
                write!(text, "{name}+").ok();
            }
        }
        text.push_str(key);
        HotKey::from_str(&text).map_err(|_| Rejected::UnknownKey)
    }
}

/// "Ctrl + Alt + R"
pub fn label(hotkey: &HotKey) -> String {
    let mut parts = Vec::new();
    for (modifier, name) in [
        (Modifiers::CONTROL, "Ctrl"),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::META, "Win"),
    ] {
        if hotkey.mods.contains(modifier) {
            parts.push(name.to_string());
        }
    }
    parts.push(key_label(hotkey.key));
    parts.join(" + ")
}

fn key_label(code: Code) -> String {
    let symbol = match code {
        Code::Backquote => "`",
        Code::Minus => "-",
        Code::Equal => "=",
        Code::BracketLeft => "[",
        Code::BracketRight => "]",
        Code::Backslash => "\\",
        Code::Semicolon => ";",
        Code::Quote => "'",
        Code::Comma => ",",
        Code::Period => ".",
        Code::Slash => "/",
        Code::ArrowUp => "Up",
        Code::ArrowDown => "Down",
        Code::ArrowLeft => "Left",
        Code::ArrowRight => "Right",
        Code::PageUp => "Page Up",
        Code::PageDown => "Page Down",
        _ => "",
    };
    if !symbol.is_empty() {
        return symbol.to_string();
    }
    let name = code.to_string();
    name.strip_prefix("Key")
        .or_else(|| name.strip_prefix("Digit"))
        .unwrap_or(&name)
        .to_string()
}

/// Owns the OS registration of the one record hotkey.
pub struct Binding {
    manager: GlobalHotKeyManager,
    current: Option<HotKey>,
}

impl Binding {
    /// `on_press` runs on the UI thread's message loop, outside GPUI.
    pub fn new(on_press: impl Fn() + Send + Sync + 'static) -> anyhow::Result<Self> {
        let manager = GlobalHotKeyManager::new()?;
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state == HotKeyState::Pressed {
                on_press();
            }
        }));
        Ok(Self {
            manager,
            current: None,
        })
    }

    pub fn current(&self) -> Option<HotKey> {
        self.current
    }

    /// Registers `hotkey` in place of the current one. On failure the old one stays.
    pub fn set(&mut self, hotkey: HotKey) -> anyhow::Result<()> {
        if self.current.is_some_and(|current| current == hotkey) {
            return Ok(());
        }
        self.manager
            .register(hotkey)
            .map_err(|_| anyhow::anyhow!("{} is taken by another app", label(&hotkey)))?;
        if let Some(old) = self.current.replace(hotkey) {
            self.manager.unregister(old).ok();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(key: &str) -> Combo<'_> {
        Combo {
            key,
            ..Combo::default()
        }
    }

    #[test]
    fn default_round_trips() {
        let hotkey = HotKey::from_str(DEFAULT).unwrap();
        assert_eq!(label(&hotkey), "Ctrl + Alt + R");
        assert_eq!(HotKey::from_str(&hotkey.into_string()).unwrap(), hotkey);
    }

    #[test]
    fn letters_and_named_keys() {
        let hotkey = Combo {
            control: true,
            shift: true,
            ..combo("r")
        }
        .to_hotkey()
        .unwrap();
        assert_eq!(label(&hotkey), "Ctrl + Shift + R");

        let hotkey = Combo {
            alt: true,
            ..combo("pageup")
        }
        .to_hotkey()
        .unwrap();
        assert_eq!(label(&hotkey), "Alt + Page Up");

        let hotkey = Combo {
            win: true,
            ..combo("space")
        }
        .to_hotkey()
        .unwrap();
        assert_eq!(label(&hotkey), "Win + Space");
    }

    #[test]
    fn function_keys_work_alone() {
        assert_eq!(label(&combo("f9").to_hotkey().unwrap()), "F9");
        assert_eq!(label(&combo("f24").to_hotkey().unwrap()), "F24");
    }

    #[test]
    fn shifted_symbols_map_back() {
        let hotkey = Combo {
            control: true,
            ..combo("_")
        }
        .to_hotkey()
        .unwrap();
        assert_eq!(label(&hotkey), "Ctrl + Shift + -");
    }

    #[test]
    fn rejects() {
        assert_eq!(combo("r").to_hotkey(), Err(Rejected::NeedsModifier));
        let shift_only = Combo {
            shift: true,
            ..combo("r")
        };
        assert_eq!(shift_only.to_hotkey(), Err(Rejected::NeedsModifier));
        let cyrillic = Combo {
            control: true,
            ..combo("к")
        };
        assert_eq!(cyrillic.to_hotkey(), Err(Rejected::NonLatinKey));
        let unknown = Combo {
            control: true,
            ..combo("menu")
        };
        assert_eq!(unknown.to_hotkey(), Err(Rejected::UnknownKey));
    }
}
