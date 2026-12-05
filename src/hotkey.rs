//! Global hotkeys: turning a pressed key combo into a [`HotKey`], showing
//! it to people, and registering one per action with the OS.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::str::FromStr as _;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde::{Deserialize, Serialize};

pub const DEFAULT_RECORD: &str = "control+alt+KeyR";
pub const DEFAULT_PAUSE: &str = "control+alt+KeyP";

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

/// What a hotkey does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Start recording, or stop if recording.
    Record,
    /// Pause or resume the current recording.
    Pause,
    /// Stop the current recording.
    Stop,
}

impl Action {
    pub const ALL: [Self; 3] = [Self::Record, Self::Pause, Self::Stop];

    pub fn label(self) -> &'static str {
        match self {
            Self::Record => "Start / stop recording",
            Self::Pause => "Pause / resume",
            Self::Stop => "Stop recording",
        }
    }
}

/// The saved combo for each action, in `global_hotkey` syntax. `None` means unset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub record: Option<String>,
    pub pause: Option<String>,
    pub stop: Option<String>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            record: Some(DEFAULT_RECORD.into()),
            pause: Some(DEFAULT_PAUSE.into()),
            stop: None,
        }
    }
}

impl Hotkeys {
    pub fn get(&self, action: Action) -> Option<&str> {
        match action {
            Action::Record => self.record.as_deref(),
            Action::Pause => self.pause.as_deref(),
            Action::Stop => self.stop.as_deref(),
        }
    }

    pub fn set(&mut self, action: Action, hotkey: Option<HotKey>) {
        let slot = match action {
            Action::Record => &mut self.record,
            Action::Pause => &mut self.pause,
            Action::Stop => &mut self.stop,
        };
        *slot = hotkey.map(HotKey::into_string);
    }
}

/// Owns the OS registration of every action's hotkey.
pub struct Bindings {
    manager: GlobalHotKeyManager,
    current: HashMap<Action, HotKey>,
}

impl Bindings {
    /// `on_press` gets the pressed hotkey's id. It runs on the UI thread's
    /// message loop, outside GPUI.
    pub fn new(on_press: impl Fn(u32) + Send + Sync + 'static) -> anyhow::Result<Self> {
        let manager = GlobalHotKeyManager::new()?;
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state == HotKeyState::Pressed {
                on_press(event.id);
            }
        }));
        Ok(Self {
            manager,
            current: HashMap::new(),
        })
    }

    pub fn get(&self, action: Action) -> Option<HotKey> {
        self.current.get(&action).copied()
    }

    pub fn action(&self, id: u32) -> Option<Action> {
        self.current
            .iter()
            .find(|(_, hotkey)| hotkey.id() == id)
            .map(|(action, _)| *action)
    }

    /// Registers `hotkey` for `action` in place of its current one, or clears
    /// it with `None`. On failure the old one stays.
    pub fn set(&mut self, action: Action, hotkey: Option<HotKey>) -> anyhow::Result<()> {
        if self.get(action) == hotkey {
            return Ok(());
        }
        if let Some(hotkey) = hotkey {
            if let Some(other) = self.action(hotkey.id()) {
                anyhow::bail!("{} is already the {} hotkey", label(&hotkey), other.label());
            }
            self.manager
                .register(hotkey)
                .map_err(|_| anyhow::anyhow!("{} is taken by another app", label(&hotkey)))?;
        }
        let old = match hotkey {
            Some(hotkey) => self.current.insert(action, hotkey),
            None => self.current.remove(&action),
        };
        if let Some(old) = old {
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
        let hotkey = HotKey::from_str(DEFAULT_RECORD).unwrap();
        assert_eq!(label(&hotkey), "Ctrl + Alt + R");
        let pause = HotKey::from_str(DEFAULT_PAUSE).unwrap();
        assert_eq!(label(&pause), "Ctrl + Alt + P");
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
    fn hotkeys_save_and_clear() {
        let mut hotkeys = Hotkeys::default();
        assert_eq!(hotkeys.get(Action::Stop), None);
        let f9 = combo("f9").to_hotkey().unwrap();
        hotkeys.set(Action::Stop, Some(f9));
        assert_eq!(
            HotKey::from_str(hotkeys.get(Action::Stop).unwrap()).unwrap(),
            f9
        );
        hotkeys.set(Action::Record, None);
        assert_eq!(hotkeys.get(Action::Record), None);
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
