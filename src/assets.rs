//! Icons and images compiled into the binary.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

pub const ICON: &str = "icon-64.png";

pub mod icons {
    pub const BACK: &str = "icons/back.svg";
    pub const CHECK: &str = "icons/check.svg";
    pub const CHEVRON_DOWN: &str = "icons/chevron-down.svg";
    pub const CLOSE: &str = "icons/close.svg";
    pub const FOLDER: &str = "icons/folder.svg";
    pub const MINIMIZE: &str = "icons/minimize.svg";
    pub const PAUSE: &str = "icons/pause.svg";
    pub const PLAY: &str = "icons/play.svg";
    pub const SCISSORS: &str = "icons/scissors.svg";
    pub const SETTINGS: &str = "icons/settings.svg";
    pub const STOP: &str = "icons/stop.svg";
    pub const X: &str = "icons/x.svg";
}

macro_rules! embedded {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_bytes!(concat!("../assets/", $path)))),*]
    };
}

const FILES: &[(&str, &[u8])] = embedded![
    "icon-64.png",
    "icons/back.svg",
    "icons/check.svg",
    "icons/chevron-down.svg",
    "icons/close.svg",
    "icons/folder.svg",
    "icons/minimize.svg",
    "icons/pause.svg",
    "icons/play.svg",
    "icons/scissors.svg",
    "icons/settings.svg",
    "icons/stop.svg",
    "icons/x.svg",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(FILES
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_constant_is_embedded() {
        use icons::*;
        for path in [
            ICON,
            BACK,
            CHECK,
            CHEVRON_DOWN,
            CLOSE,
            FOLDER,
            MINIMIZE,
            PAUSE,
            PLAY,
            SCISSORS,
            SETTINGS,
            STOP,
            X,
        ] {
            assert!(Assets.load(path).unwrap().is_some(), "{path} is missing");
        }
    }
}
