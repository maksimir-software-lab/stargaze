//! The landscape layer: the skyline traced from terrain around the observer, and the
//! observer's height above the ground.

use std::sync::Arc;

use gpui::{AnyElement, Context, div, prelude::*, px};
use stargaze_render::TextureSlot;

use super::{SkyView, onboarding::quiet_button};
use crate::{
    layers::Layer,
    terrain::{HorizonProfile, horizon_profile},
    ui::Theme,
};

/// Heights a roof, tower or hill-top observer might stand at, in meters above the ground.
const HEIGHT_STEPS_M: [f64; 10] = [
    0.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1_000.0,
];
/// Locations closer than this share a skyline, about 60 m on the ground.
const LOCATION_RESOLUTION_RAD: f64 = 1e-5;
const HEIGHT_LABEL_WIDTH_PX: f32 = 96.0;

/// Where and how high a skyline was traced from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SkylineKey {
    latitude_step: i64,
    longitude_step: i64,
    height_above_ground_cm: i64,
}

impl SkylineKey {
    fn new(latitude_rad: f64, longitude_rad: f64, height_above_ground_m: f64) -> Self {
        Self {
            latitude_step: (latitude_rad / LOCATION_RESOLUTION_RAD).round() as i64,
            longitude_step: (longitude_rad.rem_euclid(std::f64::consts::TAU)
                / LOCATION_RESOLUTION_RAD)
                .round() as i64,
            height_above_ground_cm: (height_above_ground_m * 100.0).round() as i64,
        }
    }

    fn is_same_place(self, other: Self) -> bool {
        self.latitude_step == other.latitude_step && self.longitude_step == other.longitude_step
    }
}

#[derive(Default)]
pub struct Landscape {
    maybe_profile: Option<Arc<HorizonProfile>>,
    maybe_shown: Option<SkylineKey>,
    maybe_pending: Option<SkylineKey>,
}

impl Landscape {
    pub fn profile(&self) -> Option<&Arc<HorizonProfile>> {
        self.maybe_profile.as_ref()
    }

    pub fn ground_elevation_m(&self) -> Option<f64> {
        self.maybe_profile
            .as_ref()
            .map(|profile| profile.ground_elevation_m)
    }
}

fn height_label(height_m: f64) -> String {
    if height_m <= 0.0 {
        "On the ground".to_owned()
    } else {
        format!("{height_m:.0} m up")
    }
}

impl SkyView {
    fn is_landscape_wanted(&self) -> bool {
        self.layers.is_enabled(Layer::Ground) && self.layers.is_enabled(Layer::Landscape)
    }

    /// The skyline when the landscape is shown, for the scene and its horizon tests.
    pub(super) fn visible_skyline(&self) -> Option<&Arc<HorizonProfile>> {
        self.landscape
            .profile()
            .filter(|_| self.is_landscape_wanted())
    }

    /// Traces the skyline for the observer's place and height when it is not known yet.
    pub(super) fn update_landscape(&mut self, cx: &mut Context<Self>) {
        if !self.is_landscape_wanted() || self.renderer.is_err() {
            return;
        }

        let latitude_rad = self.observer_latitude.target();
        let longitude_rad = self.observer_longitude.target();
        let height_above_ground_m = self.settings.height_above_ground_m;
        let desired = SkylineKey::new(latitude_rad, longitude_rad, height_above_ground_m);
        let landscape = &self.landscape;

        if landscape.maybe_shown == Some(desired) || landscape.maybe_pending.is_some() {
            return;
        }

        if landscape
            .maybe_shown
            .is_some_and(|shown| !shown.is_same_place(desired))
        {
            self.landscape.maybe_profile = None;
        }

        self.landscape.maybe_pending = Some(desired);

        let tracing = cx.background_spawn(async move {
            horizon_profile(latitude_rad, longitude_rad, height_above_ground_m)
        });

        cx.spawn(async move |this, cx| {
            let result = tracing.await;

            this.update(cx, |view, cx| {
                view.landscape.maybe_pending = None;
                view.landscape.maybe_shown = Some(desired);

                match result {
                    Ok(profile) => {
                        let is_uploaded = view.renderer.as_ref().is_ok_and(|renderer| {
                            renderer
                                .borrow_mut()
                                .set_texture(TextureSlot::Horizon, &profile.texture())
                                .is_ok()
                        });

                        if is_uploaded {
                            view.set_ground_elevation(profile.ground_elevation_m);
                            view.landscape.maybe_profile = Some(Arc::new(profile));
                        }
                    }
                    Err(error) => log::warn!("landscape unavailable: {error:#}"),
                }

                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_ground_elevation(&mut self, ground_elevation_m: f64) {
        self.elevation_m = ground_elevation_m + self.settings.height_above_ground_m;

        if let Some(location) = &mut self.settings.location {
            location.elevation_m = self.elevation_m;
        }

        self.settings.save();
    }

    pub(super) fn step_height_above_ground(&mut self, direction: i32, cx: &mut Context<Self>) {
        let current_m = self.settings.height_above_ground_m;
        let maybe_next_m = if direction > 0 {
            HEIGHT_STEPS_M
                .iter()
                .copied()
                .find(|step_m| *step_m > current_m)
        } else {
            HEIGHT_STEPS_M
                .iter()
                .rev()
                .copied()
                .find(|step_m| *step_m < current_m)
        };

        let Some(next_m) = maybe_next_m else {
            return;
        };

        self.settings.height_above_ground_m = next_m;

        if let Some(ground_elevation_m) = self.landscape.ground_elevation_m() {
            self.set_ground_elevation(ground_elevation_m);
        } else {
            self.settings.save();
        }

        cx.notify();
    }

    /// A compact `− height +` control for how high above the ground the observer stands.
    pub(super) fn height_stepper(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .child(
                quiet_button(theme, "−")
                    .id("height-down")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.step_height_above_ground(-1, cx);
                    })),
            )
            .child(
                div()
                    .min_w(px(HEIGHT_LABEL_WIDTH_PX))
                    .text_center()
                    .text_size(px(13.0))
                    .text_color(theme.primary())
                    .child(height_label(self.settings.height_above_ground_m)),
            )
            .child(
                quiet_button(theme, "+")
                    .id("height-up")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.step_height_above_ground(1, cx);
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearby_points_share_a_skyline_but_heights_do_not() {
        let base = SkylineKey::new(0.766, 0.321, 0.0);

        assert_eq!(base, SkylineKey::new(0.766_000_1, 0.321, 0.0));
        assert_ne!(base, SkylineKey::new(0.766, 0.321, 10.0));
        assert!(base.is_same_place(SkylineKey::new(0.766, 0.321, 10.0)));
        assert!(!base.is_same_place(SkylineKey::new(0.767, 0.321, 0.0)));
    }
}
