//! Preferences that survive restarts, stored as JSON in Application Support.

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::layers::LayerSelection;

const SETTINGS_FILE: &str = "settings.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLocation {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub elevation_m: f64,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeFormat {
    #[default]
    TwentyFourHour,
    TwelveHour,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordinateFormat {
    #[default]
    Sexagesimal,
    Decimal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameRateLimit {
    #[default]
    Display,
    Sixty,
    Thirty,
}

impl FrameRateLimit {
    pub fn minimum_frame_seconds(self) -> f64 {
        match self {
            Self::Display => 0.0,
            Self::Sixty => 1.0 / 60.0,
            Self::Thirty => 1.0 / 30.0,
        }
    }
}

/// How the sky looks and how the app behaves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub star_brightness: f64,
    pub milky_way_brightness: f64,
    pub bloom_strength: f64,
    pub are_diffraction_spikes_enabled: bool,
    pub render_scale: f64,
    pub frame_rate_limit: FrameRateLimit,
    pub time_format: TimeFormat,
    pub coordinate_format: CoordinateFormat,
    pub satellite_groups: Vec<String>,
    pub usage: crate::sky_view::Usage,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            star_brightness: 1.0,
            milky_way_brightness: 1.0,
            bloom_strength: 1.0,
            are_diffraction_spikes_enabled: true,
            render_scale: 1.0,
            frame_rate_limit: FrameRateLimit::Display,
            time_format: TimeFormat::TwentyFourHour,
            coordinate_format: CoordinateFormat::Sexagesimal,
            usage: crate::sky_view::Usage::default(),
            satellite_groups: vec!["visual".to_owned(), "stations".to_owned()],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub location: Option<SavedLocation>,
    pub layers: LayerSelection,
    pub is_night_vision_enabled: bool,
    /// How far above the ground the observer's eyes are, on a roof or a tower.
    pub height_above_ground_m: f64,
    pub has_completed_onboarding: bool,
    pub preferences: Preferences,
}

fn settings_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("stargaze").join(SETTINGS_FILE))
}

impl Settings {
    pub fn load() -> Self {
        settings_path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|json| match serde_json::from_str(&json) {
                Ok(settings) => Some(settings),
                Err(error) => {
                    log::warn!("ignoring unreadable settings: {error}");
                    None
                }
            })
            .map(|mut settings: Self| {
                settings.layers.adopt_new_layers();
                settings
            })
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = settings_path() else {
            return;
        };
        let result = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;

                fs::write(&path, json)
            });

        if let Err(error) = result {
            log::warn!("could not save settings: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_through_json() {
        let settings = Settings {
            location: Some(SavedLocation {
                latitude_deg: 45.8,
                longitude_deg: 15.97,
                elevation_m: 120.0,
                name: "Zagreb".to_owned(),
            }),
            layers: LayerSelection::default(),
            is_night_vision_enabled: true,
            height_above_ground_m: 12.0,
            has_completed_onboarding: true,
            preferences: Preferences::default(),
        };
        let json = serde_json::to_string(&settings).expect("serializable");

        assert_eq!(
            serde_json::from_str::<Settings>(&json).expect("parsable"),
            settings
        );
        assert_eq!(
            serde_json::from_str::<Settings>("{}").expect("defaults"),
            Settings::default()
        );
    }
}
