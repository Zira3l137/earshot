//! Notification-area icon and its menu.
//!
//! `tray-icon` creates a hidden window on this thread. GPUI's message loop
//! delivers its messages, so clicks arrive without a loop of our own.

use std::sync::Arc;

use anyhow::{Result, ensure};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::app::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Recording,
    Paused,
}

pub struct Tray {
    icon: TrayIcon,
    toggle: MenuItem,
    pause: MenuItem,
    state: State,
    tooltip: String,
}

impl Tray {
    /// `send` runs on the UI thread's message loop, outside GPUI.
    pub fn new(send: impl Fn(Command) + Send + Sync + 'static) -> Result<Self> {
        let toggle = MenuItem::with_id("toggle", "Start recording", true, None);
        let pause = MenuItem::with_id("pause", "Pause", false, None);
        let show = MenuItem::with_id("show", "Open Earshot", true, None);
        let folder = MenuItem::with_id("folder", "Open recordings folder", true, None);
        let quit = MenuItem::with_id("quit", "Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &toggle,
            &pause,
            &PredefinedMenuItem::separator(),
            &show,
            &folder,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(load_icon(State::Idle)?)
            .with_tooltip("Earshot")
            .build()?;

        let send = Arc::new(send);
        TrayIconEvent::set_event_handler(Some({
            let send = send.clone();
            move |event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    send(Command::Show);
                }
            }
        }));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let command = match event.id.0.as_str() {
                "toggle" => Command::Toggle,
                "pause" => Command::Pause,
                "show" => Command::Show,
                "folder" => Command::OpenFolder,
                "quit" => Command::Quit,
                _ => return,
            };
            send(command);
        })));

        Ok(Self {
            icon,
            toggle,
            pause,
            state: State::Idle,
            tooltip: String::new(),
        })
    }

    pub fn update(&mut self, state: State, tooltip: &str) {
        if state != self.state {
            self.state = state;
            let recording = state != State::Idle;
            self.toggle.set_text(if recording {
                "Stop recording"
            } else {
                "Start recording"
            });
            self.pause.set_enabled(recording);
            self.pause.set_text(if state == State::Paused {
                "Resume"
            } else {
                "Pause"
            });
            match load_icon(state) {
                Ok(icon) => {
                    if let Err(err) = self.icon.set_icon(Some(icon)) {
                        log::warn!("can't update tray icon: {err}");
                    }
                }
                Err(err) => log::warn!("can't load tray icon: {err}"),
            }
        }
        if tooltip != self.tooltip {
            self.tooltip = tooltip.to_string();
            self.icon.set_tooltip(Some(tooltip)).ok();
        }
    }
}

/// The app icon while idle; a dark variant with a red dot while recording,
/// or amber bars while paused.
fn load_icon(state: State) -> Result<Icon> {
    let png: &[u8] = match state {
        State::Idle => include_bytes!("../assets/tray/idle.png"),
        State::Recording => include_bytes!("../assets/tray/recording.png"),
        State::Paused => include_bytes!("../assets/tray/paused.png"),
    };
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info()?;
    let mut rgba = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut rgba)?;
    ensure!(
        info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight,
        "tray icons must be 8-bit RGBA"
    );
    rgba.truncate(info.buffer_size());
    Ok(Icon::from_rgba(rgba, info.width, info.height)?)
}
