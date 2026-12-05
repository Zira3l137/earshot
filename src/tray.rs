//! Notification-area icon and its menu.
//!
//! `tray-icon` creates a hidden window on this thread. GPUI's message loop
//! delivers its messages, so clicks arrive without a loop of our own.

use std::sync::Arc;

use anyhow::Result;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::app::Command;

const SIZE: u32 = 32;

pub struct Tray {
    icon: TrayIcon,
    toggle: MenuItem,
    recording: bool,
    tooltip: String,
}

impl Tray {
    /// `send` runs on the UI thread's message loop, outside GPUI.
    pub fn new(send: impl Fn(Command) + Send + Sync + 'static) -> Result<Self> {
        let toggle = MenuItem::with_id("toggle", "Start recording", true, None);
        let show = MenuItem::with_id("show", "Open Earshot", true, None);
        let folder = MenuItem::with_id("folder", "Open recordings folder", true, None);
        let quit = MenuItem::with_id("quit", "Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &toggle,
            &show,
            &folder,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(draw_icon(false)?)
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
            recording: false,
            tooltip: String::new(),
        })
    }

    pub fn update(&mut self, recording: bool, tooltip: &str) {
        if recording != self.recording {
            self.recording = recording;
            self.toggle.set_text(if recording {
                "Stop recording"
            } else {
                "Start recording"
            });
            match draw_icon(recording) {
                Ok(icon) => {
                    if let Err(err) = self.icon.set_icon(Some(icon)) {
                        log::warn!("can't update tray icon: {err}");
                    }
                }
                Err(err) => log::warn!("can't draw tray icon: {err}"),
            }
        }
        if tooltip != self.tooltip {
            self.tooltip = tooltip.to_string();
            self.icon.set_tooltip(Some(tooltip)).ok();
        }
    }
}

/// A ring with a dot while idle, a solid red disc while recording.
fn draw_icon(recording: bool) -> Result<Icon> {
    let center = SIZE as f32 / 2.0;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let distance =
                ((x as f32 + 0.5 - center).powi(2) + (y as f32 + 0.5 - center).powi(2)).sqrt();
            // Coverage of a disc edge, antialiased over one pixel.
            let disc = |radius: f32| (radius - distance + 0.5).clamp(0.0, 1.0);
            let (color, alpha) = if recording {
                ([0xef, 0x44, 0x44], disc(14.0))
            } else {
                let ring = disc(14.0) - disc(11.5);
                let dot = disc(6.0);
                if dot > 0.0 {
                    ([0xef, 0x44, 0x44], dot)
                } else {
                    ([0xe6, 0xe6, 0xea], ring)
                }
            };
            rgba.extend_from_slice(&color);
            rgba.push((alpha * 255.0).round() as u8);
        }
    }
    Ok(Icon::from_rgba(rgba, SIZE, SIZE)?)
}
