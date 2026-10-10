use gpui::{App, Context, Div, KeyBinding, actions, prelude::*};

use super::{KEY_PAN_FRACTION, KEY_ZOOM_FACTOR, SkyView};
use crate::layers::Layer;

actions!(
    stargaze,
    [
        TogglePause,
        Faster,
        Slower,
        ResetTime,
        HourForward,
        HourBackward,
        DayForward,
        DayBackward,
        ZoomIn,
        ZoomOut,
        PanLeft,
        PanRight,
        PanUp,
        PanDown,
        FollowSelection,
        Dismiss,
        OpenSearch,
        ToggleHelp,
        ToggleTimePanel,
        ToggleLayersPanel,
        ToggleSettings,
        ToggleGroundStation,
        ToggleOrbitView,
        ToggleLocationPicker,
        ToggleNightVision,
        ToggleStars,
        ToggleGalaxies,
        ToggleNebulae,
        TogglePlanets,
        ToggleSatellites,
        ToggleMilkyWay,
        ToggleAtmosphere,
        ToggleLightPollution,
        ToggleGround,
        ToggleGrid,
        Quit,
    ]
);

const BROWSE_CONTEXT: &str = "SkyView && !search && !onboarding";
const SECONDS_PER_HOUR: f64 = 3_600.0;
const SECONDS_PER_DAY: f64 = 86_400.0;

pub fn key_bindings() -> Vec<KeyBinding> {
    let browse = Some(BROWSE_CONTEXT);

    vec![
        KeyBinding::new("space", TogglePause, browse),
        KeyBinding::new("]", Faster, browse),
        KeyBinding::new("[", Slower, browse),
        KeyBinding::new("n", ResetTime, browse),
        KeyBinding::new("alt-right", HourForward, browse),
        KeyBinding::new("alt-left", HourBackward, browse),
        KeyBinding::new("shift-right", DayForward, browse),
        KeyBinding::new("shift-left", DayBackward, browse),
        KeyBinding::new("=", ZoomIn, browse),
        KeyBinding::new("+", ZoomIn, browse),
        KeyBinding::new("-", ZoomOut, browse),
        KeyBinding::new("left", PanLeft, browse),
        KeyBinding::new("right", PanRight, browse),
        KeyBinding::new("up", PanUp, browse),
        KeyBinding::new("down", PanDown, browse),
        KeyBinding::new("f", FollowSelection, browse),
        KeyBinding::new("escape", Dismiss, browse),
        KeyBinding::new("/", OpenSearch, browse),
        KeyBinding::new("cmd-f", OpenSearch, Some("SkyView")),
        KeyBinding::new("shift-/", ToggleHelp, browse),
        KeyBinding::new("t", ToggleTimePanel, browse),
        KeyBinding::new("l", ToggleLayersPanel, browse),
        KeyBinding::new("cmd-,", ToggleSettings, Some("SkyView")),
        KeyBinding::new("w", ToggleLocationPicker, browse),
        KeyBinding::new("g", ToggleGroundStation, browse),
        KeyBinding::new("o", ToggleOrbitView, browse),
        KeyBinding::new("v", ToggleNightVision, browse),
        KeyBinding::new("1", ToggleStars, browse),
        KeyBinding::new("2", ToggleGalaxies, browse),
        KeyBinding::new("3", ToggleNebulae, browse),
        KeyBinding::new("4", TogglePlanets, browse),
        KeyBinding::new("5", ToggleSatellites, browse),
        KeyBinding::new("6", ToggleMilkyWay, browse),
        KeyBinding::new("7", ToggleAtmosphere, browse),
        KeyBinding::new("8", ToggleLightPollution, browse),
        KeyBinding::new("9", ToggleGround, browse),
        KeyBinding::new("0", ToggleGrid, browse),
        KeyBinding::new("cmd-q", Quit, None),
    ]
}

pub fn quit(_: &Quit, cx: &mut App) {
    cx.quit();
}

fn on_layer<A: gpui::Action>(element: Div, layer: Layer, cx: &mut Context<SkyView>) -> Div {
    element.on_action(cx.listener(move |view, _: &A, _, cx| view.toggle_layer(layer, cx)))
}

pub fn register_actions(element: Div, cx: &mut Context<SkyView>) -> Div {
    let element = element
        .on_action(cx.listener(|view, _: &TogglePause, _, cx| {
            view.clock.toggle_pause();
            cx.notify();
        }))
        .on_action(cx.listener(|view, _: &Faster, _, cx| {
            view.clock.faster();
            cx.notify();
        }))
        .on_action(cx.listener(|view, _: &Slower, _, cx| {
            view.clock.slower();
            cx.notify();
        }))
        .on_action(cx.listener(|view, _: &ResetTime, _, cx| view.reset_time(cx)))
        .on_action(
            cx.listener(|view, _: &HourForward, _, cx| view.jump_time_by(SECONDS_PER_HOUR, cx)),
        )
        .on_action(
            cx.listener(|view, _: &HourBackward, _, cx| view.jump_time_by(-SECONDS_PER_HOUR, cx)),
        )
        .on_action(
            cx.listener(|view, _: &DayForward, _, cx| view.jump_time_by(SECONDS_PER_DAY, cx)),
        )
        .on_action(
            cx.listener(|view, _: &DayBackward, _, cx| view.jump_time_by(-SECONDS_PER_DAY, cx)),
        )
        .on_action(cx.listener(|view, _: &ZoomIn, _, cx| {
            let center = view.center_point();

            view.zoom_toward(KEY_ZOOM_FACTOR, center, cx);
        }))
        .on_action(cx.listener(|view, _: &ZoomOut, _, cx| {
            let center = view.center_point();

            view.zoom_toward(1.0 / KEY_ZOOM_FACTOR, center, cx);
        }))
        .on_action(cx.listener(|view, _: &PanLeft, _, cx| {
            view.pan_by_fraction(-KEY_PAN_FRACTION, 0.0, cx);
        }))
        .on_action(cx.listener(|view, _: &PanRight, _, cx| {
            view.pan_by_fraction(KEY_PAN_FRACTION, 0.0, cx);
        }))
        .on_action(
            cx.listener(|view, _: &PanUp, _, cx| view.pan_by_fraction(0.0, KEY_PAN_FRACTION, cx)),
        )
        .on_action(cx.listener(|view, _: &PanDown, _, cx| {
            view.pan_by_fraction(0.0, -KEY_PAN_FRACTION, cx);
        }))
        .on_action(cx.listener(|view, _: &FollowSelection, _, cx| {
            let is_following = !view.is_following;

            view.select(view.selection, is_following, cx);
        }))
        .on_action(cx.listener(|view, _: &Dismiss, _, cx| view.dismiss_topmost(cx)))
        .on_action(cx.listener(|view, _: &OpenSearch, _, cx| {
            view.open_search();
            cx.notify();
        }))
        .on_action(cx.listener(|view, _: &ToggleHelp, _, cx| {
            let target = 1.0 - view.panels.help.target();

            view.panels.help.set_target(target);
            cx.notify();
        }))
        .on_action(cx.listener(|view, _: &ToggleTimePanel, _, cx| view.toggle_time_panel(cx)))
        .on_action(cx.listener(|view, _: &ToggleLayersPanel, _, cx| view.toggle_layers_panel(cx)))
        .on_action(cx.listener(|view, _: &ToggleSettings, _, cx| view.toggle_settings_panel(cx)))
        .on_action(
            cx.listener(|view, _: &ToggleGroundStation, _, cx| view.toggle_ground_station(cx)),
        )
        .on_action(cx.listener(|view, _: &ToggleOrbitView, _, cx| view.toggle_orbit_view(cx)))
        .on_action(
            cx.listener(|view, _: &ToggleLocationPicker, _, cx| view.toggle_location_picker(cx)),
        )
        .on_action(cx.listener(|view, _: &ToggleNightVision, _, cx| view.toggle_night_vision(cx)));
    let element = on_layer::<ToggleStars>(element, Layer::Stars, cx);
    let element = on_layer::<ToggleGalaxies>(element, Layer::Galaxies, cx);
    let element = on_layer::<ToggleNebulae>(element, Layer::Nebulae, cx);
    let element = on_layer::<TogglePlanets>(element, Layer::Planets, cx);
    let element = on_layer::<ToggleSatellites>(element, Layer::Satellites, cx);
    let element = on_layer::<ToggleMilkyWay>(element, Layer::MilkyWay, cx);
    let element = on_layer::<ToggleAtmosphere>(element, Layer::Atmosphere, cx);
    let element = on_layer::<ToggleLightPollution>(element, Layer::LightPollution, cx);
    let element = on_layer::<ToggleGround>(element, Layer::Ground, cx);

    on_layer::<ToggleGrid>(element, Layer::Grid, cx)
}

impl SkyView {
    fn dismiss_topmost(&mut self, cx: &mut Context<Self>) {
        if self.globe.is_open() {
            self.globe.close();
        } else if self.panels.help.target() > 0.5 {
            self.panels.help.set_target(0.0);
        } else if self.panels.settings.target() > 0.5 {
            self.panels.settings.set_target(0.0);
        } else if self.panels.time.target() > 0.5 || self.panels.layers.target() > 0.5 {
            self.panels.time.set_target(0.0);
            self.panels.layers.set_target(0.0);
        } else {
            self.select(None, false, cx);
        }

        cx.notify();
    }

    pub(super) fn toggle_time_panel(&mut self, cx: &mut Context<Self>) {
        let target = 1.0 - self.panels.time.target();

        self.panels.time.set_target(target);
        cx.notify();
    }

    pub(super) fn toggle_layers_panel(&mut self, cx: &mut Context<Self>) {
        let target = 1.0 - self.panels.layers.target();

        self.panels.layers.set_target(target);
        self.panels.settings.set_target(0.0);
        cx.notify();
    }

    pub(super) fn toggle_settings_panel(&mut self, cx: &mut Context<Self>) {
        let target = 1.0 - self.panels.settings.target();

        self.panels.settings.set_target(target);
        self.panels.layers.set_target(0.0);
        cx.notify();
    }

    pub(super) fn toggle_location_picker(&mut self, cx: &mut Context<Self>) {
        if self.globe.is_open() {
            self.globe.close();
        } else {
            self.globe.open(crate::globe::GeoPoint {
                latitude_rad: self.observer_latitude.target(),
                longitude_rad: self.observer_longitude.target(),
            });
            self.panels.time.set_target(0.0);
            self.panels.layers.set_target(0.0);
            self.pan_velocity_rad_per_second = glam::DVec2::ZERO;
            self.drag = None;
            self.ensure_earth_texture(cx);
        }

        cx.notify();
    }
}
