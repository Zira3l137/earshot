//! Colors and window backdrop, picked from the appearance settings.

use gpui::{Hsla, Rgba, WindowAppearance, WindowBackgroundAppearance, rgb, rgba};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Follow the Windows light/dark setting.
    #[default]
    System,
    Dark,
    Light,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::System, Self::Dark, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backdrop {
    /// Windows 11 material tinted by the desktop wallpaper.
    #[default]
    Mica,
    /// A stronger wallpaper tint, as used for tabbed windows.
    MicaAlt,
    Solid,
}

impl Backdrop {
    pub const ALL: [Self; 3] = [Self::Mica, Self::MicaAlt, Self::Solid];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mica => "Mica",
            Self::MicaAlt => "Mica Alt",
            Self::Solid => "Solid",
        }
    }

    pub fn window_background(self) -> WindowBackgroundAppearance {
        match self {
            Self::Mica => WindowBackgroundAppearance::MicaBackdrop,
            Self::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
            Self::Solid => WindowBackgroundAppearance::Opaque,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Accent {
    #[default]
    Rose,
    Red,
    Orange,
    Amber,
    Green,
    Teal,
    Blue,
    Violet,
}

impl Accent {
    pub const ALL: [Self; 8] = [
        Self::Rose,
        Self::Red,
        Self::Orange,
        Self::Amber,
        Self::Green,
        Self::Teal,
        Self::Blue,
        Self::Violet,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rose => "Rose",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Amber => "Amber",
            Self::Green => "Green",
            Self::Teal => "Teal",
            Self::Blue => "Blue",
            Self::Violet => "Violet",
        }
    }

    pub fn color(self) -> Rgba {
        rgb(match self {
            Self::Rose => 0xf43f5e,
            Self::Red => 0xef4444,
            Self::Orange => 0xf97316,
            Self::Amber => 0xf59e0b,
            Self::Green => 0x22c55e,
            Self::Teal => 0x14b8a6,
            Self::Blue => 0x3b82f6,
            Self::Violet => 0x8b5cf6,
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub mode: Mode,
    pub backdrop: Backdrop,
    pub accent: Accent,
}

/// Every color the UI uses. Surfaces are translucent over Mica, opaque otherwise.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub background: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub raised_hover: Hsla,
    pub border: Hsla,
    /// Menus stay opaque over Mica so their items stay readable.
    pub popover: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub on_accent: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    pub meter_ok: Hsla,
}

impl Theme {
    pub fn new(appearance: Appearance, system: WindowAppearance) -> Self {
        let dark = match appearance.mode {
            Mode::System => matches!(
                system,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            Mode::Dark => true,
            Mode::Light => false,
        };
        // Mica follows the system theme. When the app overrides it, tint the
        // backdrop harder so text stays readable on the "wrong" material.
        let follows_system = appearance.mode == Mode::System;
        let translucent = appearance.backdrop != Backdrop::Solid;
        let tint = if follows_system { 0x40 } else { 0xb0 };

        let accent: Hsla = appearance.accent.color().into();
        let accent_hover = Hsla {
            l: (accent.l + if dark { 0.06 } else { -0.06 }).clamp(0.0, 1.0),
            ..accent
        };

        if dark {
            Self {
                background: if translucent {
                    rgba(0x16171b00 | tint).into()
                } else {
                    rgb(0x16171b).into()
                },
                surface: pick(translucent, 0xffffff0d, 0x1f2026),
                raised: pick(translucent, 0xffffff14, 0x2a2c34),
                raised_hover: pick(translucent, 0xffffff1f, 0x353842),
                border: pick(translucent, 0xffffff14, 0x2c2e36),
                popover: rgb(0x26272e).into(),
                text: rgb(0xe8e8ec).into(),
                muted: rgb(0x9a9ca8).into(),
                accent,
                accent_hover,
                on_accent: rgb(0xffffff).into(),
                danger: rgb(0xf87171).into(),
                warning: rgb(0xfbbf24).into(),
                meter_ok: rgb(0x22c55e).into(),
            }
        } else {
            Self {
                background: if translucent {
                    rgba(0xf3f3f500 | tint).into()
                } else {
                    rgb(0xf3f3f5).into()
                },
                surface: pick(translucent, 0xffffffa0, 0xffffff),
                raised: pick(translucent, 0x0000000d, 0xececf0),
                raised_hover: pick(translucent, 0x00000017, 0xe2e2e8),
                border: pick(translucent, 0x00000014, 0xdcdce2),
                popover: rgb(0xffffff).into(),
                text: rgb(0x1b1b1f).into(),
                muted: rgb(0x62626d).into(),
                accent,
                accent_hover,
                on_accent: rgb(0xffffff).into(),
                danger: rgb(0xdc2626).into(),
                warning: rgb(0xb45309).into(),
                meter_ok: rgb(0x16a34a).into(),
            }
        }
    }
}

fn pick(translucent: bool, translucent_rgba: u32, solid_rgb: u32) -> Hsla {
    if translucent {
        rgba(translucent_rgba).into()
    } else {
        rgb(solid_rgb).into()
    }
}
