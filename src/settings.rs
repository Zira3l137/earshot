use std::path::PathBuf;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::capture::encode::Output;
use crate::capture::{AppChoice, DeviceChoice, Target};
use crate::hotkey;
use crate::theme::Appearance;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub device: DeviceChoice,
    /// When set, record only this app and ignore `device`.
    pub app: Option<AppChoice>,
    /// In `global_hotkey` syntax, e.g. `control+alt+KeyR`.
    pub hotkey: String,
    pub folder: PathBuf,
    pub output: Output,
    /// The close button hides the window instead of quitting.
    pub close_to_tray: bool,
    pub appearance: Appearance,
}

impl Default for Settings {
    fn default() -> Self {
        let music = dirs::audio_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            device: DeviceChoice::default(),
            app: None,
            hotkey: hotkey::DEFAULT.into(),
            folder: music.join("Earshot"),
            output: Output::default(),
            close_to_tray: true,
            appearance: Appearance::default(),
        }
    }
}

impl Settings {
    pub fn target(&self) -> Target {
        match &self.app {
            Some(app) => Target::App(app.clone()),
            None => Target::Device(self.device.clone()),
        }
    }

    /// Falls back to defaults if the file is missing or broken.
    pub fn load() -> Self {
        let Some(path) = file() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|err| {
                log::warn!("ignoring broken {}: {err}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = file().context("no config directory")?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, toml::to_string_pretty(self)?)
            .with_context(|| format!("can't write {}", path.display()))
    }
}

pub fn app_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("Earshot"))
}

fn file() -> Option<PathBuf> {
    app_dir().map(|dir| dir.join("settings.toml"))
}
