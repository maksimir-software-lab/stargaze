//! What is drawn. Every layer fades in and out instead of popping.

use serde::{Deserialize, Serialize};

use crate::animation::Smoothed;

const FADE_RATE_PER_SECOND: f64 = 14.0;
const VISIBLE_THRESHOLD: f64 = 1e-3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Stars,
    Galaxies,
    Nebulae,
    Planets,
    Satellites,
    SatelliteTrails,
    MilkyWay,
    Atmosphere,
    LightPollution,
    Ground,
    Landscape,
    Grid,
    Refraction,
    Labels,
}

pub const LAYER_COUNT: usize = 14;
/// Layers introduced together with `LayerSelection::known`; selections saved before it
/// knew every other layer.
const LAYERS_ADDED_WITH_TRACKING: [Layer; 1] = [Layer::Landscape];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerSection {
    Sky,
    Environment,
    Display,
}

impl Layer {
    pub const ALL: [Self; LAYER_COUNT] = [
        Self::Stars,
        Self::Galaxies,
        Self::Nebulae,
        Self::Planets,
        Self::Satellites,
        Self::SatelliteTrails,
        Self::MilkyWay,
        Self::Atmosphere,
        Self::LightPollution,
        Self::Ground,
        Self::Landscape,
        Self::Grid,
        Self::Refraction,
        Self::Labels,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stars => "Stars",
            Self::Galaxies => "Galaxies",
            Self::Nebulae => "Nebulae & clusters",
            Self::Planets => "Sun, Moon & planets",
            Self::Satellites => "Satellites",
            Self::SatelliteTrails => "Satellite trails",
            Self::MilkyWay => "Milky Way",
            Self::Atmosphere => "Atmosphere",
            Self::LightPollution => "Light pollution",
            Self::Ground => "Ground",
            Self::Landscape => "Landscape",
            Self::Grid => "Ground grid",
            Self::Refraction => "Refraction",
            Self::Labels => "Labels",
        }
    }

    pub fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::Stars => Some("1"),
            Self::Galaxies => Some("2"),
            Self::Nebulae => Some("3"),
            Self::Planets => Some("4"),
            Self::Satellites => Some("5"),
            Self::MilkyWay => Some("6"),
            Self::Atmosphere => Some("7"),
            Self::LightPollution => Some("8"),
            Self::Ground => Some("9"),
            Self::Grid => Some("0"),
            Self::SatelliteTrails | Self::Landscape | Self::Refraction | Self::Labels => None,
        }
    }

    pub fn section(self) -> LayerSection {
        match self {
            Self::Stars
            | Self::Galaxies
            | Self::Nebulae
            | Self::Planets
            | Self::Satellites
            | Self::SatelliteTrails
            | Self::MilkyWay => LayerSection::Sky,
            Self::Atmosphere
            | Self::LightPollution
            | Self::Ground
            | Self::Landscape
            | Self::Grid => LayerSection::Environment,
            Self::Refraction | Self::Labels => LayerSection::Display,
        }
    }

    /// Layers switched from the toolbar instead of the layers panel.
    pub fn is_in_toolbar(self) -> bool {
        matches!(self, Self::Atmosphere | Self::LightPollution)
    }

    fn is_enabled_by_default(self) -> bool {
        !matches!(self, Self::LightPollution | Self::Grid)
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|layer| *layer == self)
            .unwrap_or_default()
    }
}

/// Which layers the user has switched on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerSelection {
    enabled: Vec<Layer>,
    /// Layers this selection has been offered, so layers added in later versions start
    /// with their defaults.
    #[serde(default)]
    known: Vec<Layer>,
}

impl Default for LayerSelection {
    fn default() -> Self {
        Self {
            enabled: Layer::ALL
                .into_iter()
                .filter(|layer| layer.is_enabled_by_default())
                .collect(),
            known: Layer::ALL.to_vec(),
        }
    }
}

impl LayerSelection {
    pub fn is_enabled(&self, layer: Layer) -> bool {
        self.enabled.contains(&layer)
    }

    /// Switches on default layers that did not exist when this selection was saved, keeping
    /// every choice the user made about the others.
    pub fn adopt_new_layers(&mut self) {
        let known: Vec<Layer> = if self.known.is_empty() {
            Layer::ALL
                .into_iter()
                .filter(|layer| !LAYERS_ADDED_WITH_TRACKING.contains(layer))
                .collect()
        } else {
            self.known.clone()
        };
        let new_defaults: Vec<Layer> = Layer::ALL
            .into_iter()
            .filter(|layer| !known.contains(layer) && layer.is_enabled_by_default())
            .collect();
        let enabled = self.enabled.iter().chain(&new_defaults).fold(
            Vec::<Layer>::new(),
            |mut unique, layer| {
                if !unique.contains(layer) {
                    unique.push(*layer);
                }

                unique
            },
        );

        self.enabled = enabled;
        self.known = Layer::ALL.to_vec();
    }

    pub fn toggle(&mut self, layer: Layer) {
        if self.is_enabled(layer) {
            self.enabled.retain(|enabled| *enabled != layer);
        } else {
            self.enabled.push(layer);
        }
    }
}

/// Animated opacities that follow a `LayerSelection`.
#[derive(Clone, Debug)]
pub struct LayerFades {
    opacities: [Smoothed; LAYER_COUNT],
}

impl LayerFades {
    pub fn new(selection: &LayerSelection) -> Self {
        Self {
            opacities: Layer::ALL.map(|layer| {
                Smoothed::new(
                    f64::from(u8::from(selection.is_enabled(layer))),
                    FADE_RATE_PER_SECOND,
                )
            }),
        }
    }

    pub fn follow(&mut self, selection: &LayerSelection) {
        for layer in Layer::ALL {
            self.opacities[layer.index()]
                .set_target(f64::from(u8::from(selection.is_enabled(layer))));
        }
    }

    /// Advances all fades; returns whether any is still moving.
    pub fn step(&mut self, seconds: f64) -> bool {
        self.opacities
            .iter_mut()
            .map(|opacity| opacity.step(seconds))
            .filter(|is_moving| *is_moving)
            .count()
            > 0
    }

    pub fn visibility(&self) -> LayerVisibility {
        LayerVisibility {
            opacities: self.opacities.map(|opacity| opacity.value()),
            targets: self.opacities.map(|opacity| opacity.target()),
        }
    }
}

/// A snapshot of layer opacities for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerVisibility {
    opacities: [f64; LAYER_COUNT],
    targets: [f64; LAYER_COUNT],
}

impl LayerVisibility {
    pub fn opacity(&self, layer: Layer) -> f64 {
        self.opacities[layer.index()]
    }

    /// Whether anything of the layer is on screen, including while fading out.
    pub fn is_visible(&self, layer: Layer) -> bool {
        self.opacity(layer) > VISIBLE_THRESHOLD
    }

    /// The switch state, for layers that cannot fade such as refraction.
    pub fn is_enabled(&self, layer: Layer) -> bool {
        self.targets[layer.index()] > 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_fades_instead_of_popping() {
        let mut selection = LayerSelection::default();
        let mut fades = LayerFades::new(&selection);

        selection.toggle(Layer::Stars);
        fades.follow(&selection);
        fades.step(0.02);

        let visibility = fades.visibility();

        assert!(visibility.is_visible(Layer::Stars));
        assert!(visibility.opacity(Layer::Stars) < 1.0);
        assert!(!visibility.is_enabled(Layer::Stars));
    }

    #[test]
    fn light_pollution_and_grid_start_disabled() {
        let selection = LayerSelection::default();

        assert!(!selection.is_enabled(Layer::LightPollution));
        assert!(!selection.is_enabled(Layer::Grid));
        assert!(selection.is_enabled(Layer::MilkyWay));
    }

    #[test]
    fn saved_selections_gain_new_layers_but_keep_choices() {
        let mut legacy: LayerSelection =
            serde_json::from_str(r#"{"enabled": ["stars", "ground"]}"#).expect("parsable");

        legacy.adopt_new_layers();

        assert!(legacy.is_enabled(Layer::Landscape));
        assert!(!legacy.is_enabled(Layer::Labels));
        assert_eq!(legacy.enabled.len(), 3);

        legacy.toggle(Layer::Landscape);
        legacy.adopt_new_layers();

        assert!(!legacy.is_enabled(Layer::Landscape));
    }
}
