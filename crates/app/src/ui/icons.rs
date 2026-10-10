use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Layers,
    Earth,
    Clock,
    Night,
    Search,
    Help,
    Settings,
    Atmosphere,
    LightPollution,
    Play,
    Pause,
    Slower,
    Faster,
    Satellite,
}

impl Icon {
    pub fn path(self) -> &'static str {
        match self {
            Self::Layers => "icons/layers.svg",
            Self::Earth => "icons/earth.svg",
            Self::Clock => "icons/clock.svg",
            Self::Night => "icons/night.svg",
            Self::Search => "icons/search.svg",
            Self::Help => "icons/help.svg",
            Self::Settings => "icons/settings.svg",
            Self::Atmosphere => "icons/atmosphere.svg",
            Self::LightPollution => "icons/light-pollution.svg",
            Self::Play => "icons/play.svg",
            Self::Pause => "icons/pause.svg",
            Self::Slower => "icons/slower.svg",
            Self::Faster => "icons/faster.svg",
            Self::Satellite => "icons/satellite.svg",
        }
    }
}

const ICON_FILES: [(&str, &[u8]); 14] = [
    (
        "icons/layers.svg",
        include_bytes!("../../../../assets/icons/layers.svg"),
    ),
    (
        "icons/earth.svg",
        include_bytes!("../../../../assets/icons/earth.svg"),
    ),
    (
        "icons/clock.svg",
        include_bytes!("../../../../assets/icons/clock.svg"),
    ),
    (
        "icons/night.svg",
        include_bytes!("../../../../assets/icons/night.svg"),
    ),
    (
        "icons/search.svg",
        include_bytes!("../../../../assets/icons/search.svg"),
    ),
    (
        "icons/help.svg",
        include_bytes!("../../../../assets/icons/help.svg"),
    ),
    (
        "icons/settings.svg",
        include_bytes!("../../../../assets/icons/settings.svg"),
    ),
    (
        "icons/atmosphere.svg",
        include_bytes!("../../../../assets/icons/atmosphere.svg"),
    ),
    (
        "icons/light-pollution.svg",
        include_bytes!("../../../../assets/icons/light-pollution.svg"),
    ),
    (
        "icons/play.svg",
        include_bytes!("../../../../assets/icons/play.svg"),
    ),
    (
        "icons/pause.svg",
        include_bytes!("../../../../assets/icons/pause.svg"),
    ),
    (
        "icons/slower.svg",
        include_bytes!("../../../../assets/icons/slower.svg"),
    ),
    (
        "icons/faster.svg",
        include_bytes!("../../../../assets/icons/faster.svg"),
    ),
    (
        "icons/satellite.svg",
        include_bytes!("../../../../assets/icons/satellite.svg"),
    ),
];

/// Serves the embedded icons to GPUI's SVG renderer.
pub struct IconAssets;

impl AssetSource for IconAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICON_FILES
            .iter()
            .find(|(icon_path, _)| *icon_path == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICON_FILES
            .iter()
            .filter(|(icon_path, _)| icon_path.starts_with(path))
            .map(|(icon_path, _)| SharedString::from(*icon_path))
            .collect())
    }
}
