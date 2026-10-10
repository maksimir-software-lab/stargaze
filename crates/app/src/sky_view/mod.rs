//! The single GPUI view: hosts the wgpu sky beneath a transparent interface layer.

mod actions;
mod compass;
mod ground_station;
mod landscape;
mod layers_panel;
mod location_panel;
mod onboarding;
mod orbit_view;
mod overlays;
mod settings_panel;
mod street_map;
mod time_panel;

use std::{
    cell::RefCell,
    f64::consts::{PI, TAU},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use glam::{DVec2, DVec3};
use gpui::{
    AnyElement, Context, FocusHandle, KeyContext, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PinchEvent, ScrollDelta, ScrollWheelEvent, SharedString, Task,
    Window, canvas, div, prelude::*,
};
use stargaze_astro::{
    Epoch, Observer,
    frames::horizontal_from_azimuth_altitude,
    satellites::Satellite,
    solar_system::{Body, BodyId, SolarSystemEphemeris},
};
use stargaze_render::{
    BodyInstance, Frame, GlobeUniforms, LineSegment, OrbitScene, PickRequest, PickResult,
    SkyRenderer, SkyUniforms, TextureSlot,
};

pub use self::actions::{Quit, key_bindings, quit};
use crate::{
    animation::{DecayingOffset, Smoothed},
    camera::{Camera, Projection, Viewport, clamp_field_of_view},
    catalogs::Catalogs,
    clock::SimulationClock,
    globe::{GeoPoint, Globe},
    layers::{Layer, LayerFades, LayerSelection},
    light_pollution::{SkyQuality, sky_quality},
    location::format_coordinates,
    native_view::NativeSkyView,
    places::PlaceIndex,
    satellite_categories::Category,
    satellite_tracks::SatelliteTracks,
    scene::{Ephemeris, Scene, SceneInput, SkyObject},
    search::SearchIndex,
    settings::{SavedLocation, Settings},
    texture_loader,
    ui::{FONT_FAMILY, Theme},
};

const KEY_CONTEXT: &str = "SkyView";
const SEARCH_CONTEXT_FLAG: &str = "search";
const ONBOARDING_CONTEXT_FLAG: &str = "onboarding";
const TICK_INTERVAL: Duration = Duration::from_millis(16);
const MAX_IDLE_REDRAW_INTERVAL: Duration = Duration::from_secs(1);
const CONTINUOUS_REDRAW_THRESHOLD: Duration = Duration::from_millis(20);
const MAX_SUBPIXEL_DRIFT_PX: f64 = 0.35;
const DRAG_THRESHOLD_PX: f64 = 3.0;
const SCROLL_ZOOM_PER_PIXEL: f64 = 0.003;
const SCROLL_ZOOM_PER_LINE: f64 = 0.12;
const KEY_ZOOM_FACTOR: f64 = 1.4;
const KEY_PAN_FRACTION: f64 = 0.08;
const FOLLOW_RATE_PER_SECOND: f64 = 9.0;
const ZOOM_RATE_PER_SECOND: f64 = 16.0;
const PANEL_RATE_PER_SECOND: f64 = 16.0;
const NIGHT_VISION_RATE_PER_SECOND: f64 = 6.0;
const LOCATION_RATE_PER_SECOND: f64 = 5.0;
const PAN_INERTIA_DECAY_PER_SECOND: f64 = 5.0;
const PAN_INERTIA_STOP_RAD_PER_SECOND: f64 = 0.002;
const PAN_VELOCITY_SMOOTHING: f64 = 0.35;
/// Coasting near the zenith turns the view quickly; this keeps a flick from spinning it.
const MAX_AZIMUTH_INERTIA_RAD_PER_SECOND: f64 = 3.0;
const MAX_FRAME_SECONDS: f64 = 0.1;
const TIME_JUMP_DURATION: Duration = Duration::from_millis(550);
const LOCATION_SETTLE_DEGREES: f64 = 1e-4;
const INITIAL_ALTITUDE_DEG: f64 = 25.0;
const FOLLOW_ARRIVAL_PX: f64 = 0.5;
/// Satellites alone redraw at up to 20 frames per second; they glide slowly enough.
const MIN_SATELLITE_FRAME_INTERVAL: Duration = Duration::from_millis(50);
/// A locked follow eases again when the target jumps further than this share of the view.
const FOLLOW_UNLOCK_VIEW_FRACTION: f64 = 0.05;
const SIDEREAL_RATE_RAD_PER_SECOND: f64 = 7.292_115e-5;
const MAX_FIELD_ROTATION_ALTITUDE_RAD: f64 = 1.55;

/// How long the view can wait before something drifts by a noticeable fraction of a pixel.
fn drift_interval(drift_px_per_second: f64) -> Duration {
    if drift_px_per_second > 0.0 {
        Duration::from_secs_f64(
            (MAX_SUBPIXEL_DRIFT_PX / drift_px_per_second)
                .min(MAX_IDLE_REDRAW_INTERVAL.as_secs_f64()),
        )
    } else {
        MAX_IDLE_REDRAW_INTERVAL
    }
}

/// What the last full interface frame showed: whether anything was animating, and the
/// clock second in the status bar.
#[derive(Clone, Copy)]
struct UiFrame {
    is_animating: bool,
    clock_second: i64,
}

struct DragState {
    last_point: DVec2,
    start: DVec2,
    has_moved: bool,
    last_sample: (Instant, f64, f64),
}

struct ZoomAnchor {
    horizontal: DVec3,
    point: DVec2,
}

pub struct SkyViewOptions {
    pub observer: Observer,
    pub location_name: String,
    pub initial_field_of_view_rad: f64,
    pub maybe_start_epoch: Option<Epoch>,
    pub maybe_target: Option<String>,
    pub settings: Settings,
}

/// Panels that slide and fade; each holds its presence from 0 (hidden) to 1.
struct Panels {
    time: Smoothed,
    layers: Smoothed,
    help: Smoothed,
    search: Smoothed,
    settings: Smoothed,
}

impl Panels {
    fn new() -> Self {
        let hidden = || Smoothed::new(0.0, PANEL_RATE_PER_SECOND);

        Self {
            time: hidden(),
            layers: hidden(),
            help: hidden(),
            search: hidden(),
            settings: hidden(),
        }
    }

    fn step(&mut self, seconds: f64) -> bool {
        [
            self.time.step(seconds),
            self.layers.step(seconds),
            self.help.step(seconds),
            self.search.step(seconds),
            self.settings.step(seconds),
        ]
        .contains(&true)
    }
}

pub struct SkyView {
    renderer: Result<Rc<RefCell<SkyRenderer>>, SharedString>,
    native_view: Option<NativeSkyView>,
    focus_handle: FocusHandle,
    catalogs: Arc<Catalogs>,
    search_index: SearchIndex,
    satellites: Arc<Vec<Satellite>>,
    satellite_tracks: SatelliteTracks,
    /// Category of every satellite, in catalog order.
    satellite_categories: Vec<Category>,
    ground_station: ground_station::GroundStation,
    orbit_view: orbit_view::OrbitView,
    street_map: street_map::StreetMap,
    landscape: landscape::Landscape,
    onboarding: onboarding::Onboarding,
    settings: Settings,
    location_name: String,
    observer_latitude: Smoothed,
    observer_longitude: Smoothed,
    elevation_m: f64,
    sky_quality: SkyQuality,
    clock: SimulationClock,
    time_offset: Option<DecayingOffset>,
    camera: Camera,
    log_field_of_view: Smoothed,
    zoom_anchor: Option<ZoomAnchor>,
    pan_velocity_rad_per_second: DVec2,
    viewport: Viewport,
    layers: LayerSelection,
    layer_fades: LayerFades,
    night_vision: Smoothed,
    selection: Option<SkyObject>,
    is_following: bool,
    /// The followed object once the camera has caught up with it; the view then
    /// tracks it exactly and stops animating.
    maybe_locked_follow: Option<SkyObject>,
    is_camera_settling: bool,
    drag: Option<DragState>,
    maybe_hover_point: Option<DVec2>,
    hovered: Option<SkyObject>,
    hover_picked_at: Option<DVec2>,
    panels: Panels,
    maybe_search_query: Option<String>,
    globe: Globe,
    globe_press: Option<DVec2>,
    time_controls: time_panel::TimeControls,
    maybe_pending_target: Option<String>,
    last_scene: Option<Scene>,
    solar_system: SolarSystemEphemeris,
    /// The id of the GPU pick in flight and the point it was issued for.
    maybe_pending_pick: Option<(u64, DVec2)>,
    next_pick_id: u64,
    /// GPU pick results handed back from paint.
    delivered_picks: Rc<RefCell<Option<PickResult>>>,
    is_earth_texture_requested: bool,
    last_frame_instant: Instant,
    last_ui_frame: UiFrame,
    redraw_interval: Duration,
    _ticker: Task<()>,
}

impl SkyView {
    pub fn new(
        renderer: Result<(NativeSkyView, SkyRenderer), SharedString>,
        catalogs: Arc<Catalogs>,
        options: SkyViewOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |view, cx| {
                    let remaining = view
                        .redraw_interval
                        .saturating_sub(view.last_frame_instant.elapsed());

                    if remaining.is_zero() {
                        if view.can_draw_sky_only() {
                            view.draw_sky_only(cx);
                        } else {
                            cx.notify();
                        }
                    }

                    remaining.max(TICK_INTERVAL)
                }) else {
                    break;
                };

                cx.background_executor().timer(wait).await;
            }
        });
        let initial_azimuth_rad = if options.observer.latitude_rad >= 0.0 {
            PI
        } else {
            0.0
        };
        let (renderer, maybenative_view) = match renderer {
            Ok((native_view, renderer)) => (Ok(Rc::new(RefCell::new(renderer))), Some(native_view)),
            Err(message) => (Err(message), None),
        };
        let layers = options.settings.layers.clone();
        let observer_point = GeoPoint {
            latitude_rad: options.observer.latitude_rad,
            longitude_rad: options.observer.longitude_rad,
        };

        window.focus(&focus_handle, cx);

        let mut view = Self {
            renderer,
            native_view: maybenative_view,
            focus_handle,
            search_index: SearchIndex::new(&catalogs),
            catalogs,
            satellites: Arc::default(),
            satellite_tracks: SatelliteTracks::new(Arc::default()),
            satellite_categories: Vec::new(),
            ground_station: ground_station::GroundStation::new(),
            orbit_view: orbit_view::OrbitView::new(),
            street_map: street_map::StreetMap::new(),
            landscape: landscape::Landscape::default(),
            onboarding: onboarding::Onboarding::new(options.settings.has_completed_onboarding),
            location_name: options.location_name,
            observer_latitude: Smoothed::new(
                options.observer.latitude_rad,
                LOCATION_RATE_PER_SECOND,
            ),
            observer_longitude: Smoothed::new(
                options.observer.longitude_rad,
                LOCATION_RATE_PER_SECOND,
            ),
            elevation_m: options.observer.elevation_m,
            sky_quality: sky_quality(&options.observer),
            clock: options
                .maybe_start_epoch
                .map_or_else(SimulationClock::real_time, SimulationClock::starting_at),
            time_offset: None,
            camera: Camera::new(
                initial_azimuth_rad,
                INITIAL_ALTITUDE_DEG.to_radians(),
                options.initial_field_of_view_rad,
            ),
            log_field_of_view: Smoothed::new(
                clamp_field_of_view(options.initial_field_of_view_rad).ln(),
                ZOOM_RATE_PER_SECOND,
            ),
            zoom_anchor: None,
            pan_velocity_rad_per_second: DVec2::ZERO,
            viewport: Viewport {
                width_px: 1.0,
                height_px: 1.0,
                pixel_scale: 1.0,
            },
            layer_fades: LayerFades::new(&layers),
            layers,
            night_vision: Smoothed::new(
                f64::from(u8::from(options.settings.is_night_vision_enabled)),
                NIGHT_VISION_RATE_PER_SECOND,
            ),
            settings: options.settings,
            selection: None,
            is_following: false,
            maybe_locked_follow: None,
            is_camera_settling: false,
            drag: None,
            maybe_hover_point: None,
            hovered: None,
            hover_picked_at: None,
            panels: Panels::new(),
            maybe_search_query: None,
            globe: Globe::new(observer_point),
            globe_press: None,
            time_controls: time_panel::TimeControls::new(),
            maybe_pending_target: options.maybe_target,
            last_scene: None,
            solar_system: SolarSystemEphemeris::new(),
            maybe_pending_pick: None,
            next_pick_id: 0,
            delivered_picks: Rc::new(RefCell::new(None)),
            is_earth_texture_requested: false,
            last_frame_instant: Instant::now(),
            last_ui_frame: UiFrame {
                is_animating: true,
                clock_second: 0,
            },
            redraw_interval: Duration::ZERO,
            _ticker: ticker,
        };

        view.resolve_pending_target(cx);
        view.load_textures(&texture_loader::SKY_SLOTS, cx);

        view
    }

    fn load_textures(&self, slots: &'static [TextureSlot], cx: &mut Context<Self>) {
        if self.renderer.is_err() {
            return;
        }

        let loading = cx.background_spawn(async move { texture_loader::load_all(slots) });

        cx.spawn(async move |this, cx| {
            let textures = loading.await;

            this.update(cx, |view, cx| {
                if let Ok(renderer) = &view.renderer {
                    for (slot, texture) in &textures {
                        if let Err(error) = renderer.borrow_mut().set_texture(*slot, texture) {
                            log::error!("could not upload the {} texture: {error}", slot.label());
                        }
                    }
                }

                drop(textures);
                texture_loader::release_scratch_memory();

                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn ensure_earth_texture(&mut self, cx: &mut Context<Self>) {
        if !self.is_earth_texture_requested {
            self.is_earth_texture_requested = true;
            crate::places::warm_up();
            self.load_textures(&[TextureSlot::Earth], cx);
        }
    }

    pub(super) fn reload_satellites(groups: Vec<String>, cx: &mut Context<Self>) {
        let loading =
            cx.background_spawn(async move { crate::satellite_feed::load(&groups, false) });

        cx.spawn(async move |this, cx| {
            let satellites = loading.await;

            this.update(cx, |view, cx| {
                if satellites.is_empty() && !view.satellites.is_empty() {
                    view.ground_station.catalog_status = ground_station::CatalogStatus::Unavailable;
                    cx.notify();
                } else {
                    view.set_satellites(satellites, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn set_satellites(&mut self, satellites: Vec<Satellite>, cx: &mut Context<Self>) {
        log::info!("loaded {} satellites", satellites.len());
        self.satellites = Arc::new(satellites);
        self.satellite_tracks = SatelliteTracks::new(self.satellites.clone());
        self.satellite_categories = self
            .satellites
            .iter()
            .map(|satellite| Category::of(&satellite.name))
            .collect();
        self.ground_station.catalog_status = ground_station::CatalogStatus::Ready;
        self.resolve_pending_target(cx);
        cx.notify();
    }

    fn theme(&self) -> Theme {
        Theme::new(self.night_vision.value())
    }

    fn observer(&self) -> Observer {
        Observer {
            latitude_rad: self.observer_latitude.value(),
            longitude_rad: self.observer_longitude.value(),
            elevation_m: self.elevation_m,
        }
    }

    fn target_observer(&self) -> Observer {
        Observer {
            latitude_rad: self.observer_latitude.target(),
            longitude_rad: self.observer_longitude.target(),
            elevation_m: self.elevation_m,
        }
    }

    /// The moment being shown, including any time jump still animating.
    fn display_epoch(&self) -> Epoch {
        let animated_offset_seconds = self.time_offset.map_or(0.0, |offset| offset.value());

        self.clock.now().offset_by_seconds(animated_offset_seconds)
    }

    /// Jumps the clock and lets the sky sweep to the new moment.
    fn jump_time_by(&mut self, seconds: f64, cx: &mut Context<Self>) {
        self.jump_clock(seconds);
        cx.notify();
    }

    fn jump_clock(&mut self, seconds: f64) {
        let remaining_seconds = self.time_offset.map_or(0.0, |offset| offset.value());

        self.clock.offset_by_seconds(seconds);
        self.time_offset = Some(DecayingOffset::new(
            remaining_seconds - seconds,
            TIME_JUMP_DURATION,
        ));
    }

    fn reset_time(&mut self, cx: &mut Context<Self>) {
        let before = self.display_epoch();

        self.clock.reset();
        self.time_offset = Some(DecayingOffset::new(
            before.unix_seconds() - self.clock.now().unix_seconds(),
            TIME_JUMP_DURATION,
        ));
        cx.notify();
    }

    fn resolve_pending_target(&mut self, cx: &mut Context<Self>) {
        let Some(query) = &self.maybe_pending_target else {
            return;
        };

        if let Some(object) = self
            .search_index
            .find(query, &self.catalogs, &self.satellites)
        {
            self.maybe_pending_target = None;
            self.select(Some(object), true, cx);
        }
    }

    fn select(&mut self, object: Option<SkyObject>, is_following: bool, cx: &mut Context<Self>) {
        self.selection = object;
        self.is_following = is_following && object.is_some();
        self.pan_velocity_rad_per_second = DVec2::ZERO;
        cx.notify();
    }

    pub(super) fn toggle_layer(&mut self, layer: Layer, cx: &mut Context<Self>) {
        self.layers.toggle(layer);
        self.layer_fades.follow(&self.layers);
        self.settings.layers = self.layers.clone();
        self.settings.save();
        cx.notify();
    }

    fn toggle_night_vision(&mut self, cx: &mut Context<Self>) {
        let is_enabled = self.night_vision.target() < 0.5;

        self.night_vision
            .set_target(f64::from(u8::from(is_enabled)));
        self.settings.is_night_vision_enabled = is_enabled;
        self.settings.save();
        cx.notify();
    }

    /// Moves the observer, animating the sky to the new place.
    fn set_location(&mut self, point: GeoPoint, name: String, cx: &mut Context<Self>) {
        let current_longitude = self.observer_longitude.value();
        let nearest_longitude =
            current_longitude + (point.longitude_rad - current_longitude + PI).rem_euclid(TAU) - PI;

        self.observer_latitude.set_target(point.latitude_rad);
        self.observer_longitude.set_target(nearest_longitude);
        self.location_name.clone_from(&name);
        self.sky_quality = sky_quality(&self.target_observer());
        self.settings.location = Some(SavedLocation {
            latitude_deg: point.latitude_rad.to_degrees(),
            longitude_deg: point.longitude_rad.to_degrees(),
            elevation_m: self.elevation_m,
            name,
        });
        self.settings.save();
        cx.notify();
    }

    fn center_point(&self) -> DVec2 {
        DVec2::new(self.viewport.width_px / 2.0, self.viewport.height_px / 2.0)
    }

    fn zoom_toward(&mut self, factor: f64, point: DVec2, cx: &mut Context<Self>) {
        if self.globe.is_open() {
            self.globe
                .zoom_by_factor(factor, point, self.viewport_size());
            cx.notify();
            return;
        }

        let anchor_point = if self.is_following {
            self.center_point()
        } else {
            point
        };
        let horizontal = Projection::new(self.camera, self.viewport, glam::DMat3::IDENTITY, false)
            .unproject(anchor_point);
        let target = clamp_field_of_view(self.log_field_of_view.target().exp() / factor);

        self.log_field_of_view.set_target(target.ln());
        self.zoom_anchor = Some(ZoomAnchor {
            horizontal,
            point: anchor_point,
        });
        cx.notify();
    }

    fn pan_by_fraction(
        &mut self,
        horizontal_fraction: f64,
        vertical_fraction: f64,
        cx: &mut Context<Self>,
    ) {
        if self.globe.is_open() {
            self.globe.pan_by_fraction(
                horizontal_fraction,
                vertical_fraction,
                self.viewport_size(),
            );
            cx.notify();
            return;
        }

        let field_of_view_rad = self.camera.field_of_view_rad;
        let azimuth_scale = self.camera.altitude_rad.cos().max(0.1);

        self.is_following = false;
        self.camera.pan(
            horizontal_fraction * field_of_view_rad / azimuth_scale,
            vertical_fraction * field_of_view_rad,
        );
        cx.notify();
    }

    /// Advances every animation by one frame; returns whether any is still running.
    fn step_animations(&mut self, ephemeris: &Ephemeris, frame_seconds: f64) -> bool {
        let is_layers_moving = self.layer_fades.step(frame_seconds);
        let is_night_vision_moving = self.night_vision.step(frame_seconds);
        let is_panels_moving = self.panels.step(frame_seconds);
        let is_onboarding_moving = self.onboarding.step(frame_seconds);
        let is_sky_drifting = self.is_onboarding_capturing_keys();

        if is_sky_drifting {
            self.camera.azimuth_rad = (self.camera.azimuth_rad
                + onboarding::SKY_DRIFT_RAD_PER_SECOND * frame_seconds)
                .rem_euclid(TAU);
        }
        let is_globe_moving = self.globe.step(frame_seconds);
        let is_location_moving = self.observer_latitude.step(frame_seconds)
            | self.observer_longitude.step(frame_seconds);
        let is_time_moving = self.time_offset.is_some_and(|offset| !offset.is_done());
        let is_shuttle_moving = self.step_time_controls(frame_seconds);
        let is_ground_station_moving = self.ground_station.step(frame_seconds)
            | self.orbit_view.step(frame_seconds)
            | self.street_map.step(frame_seconds);

        if !is_time_moving {
            self.time_offset = None;
        }

        if !is_location_moving {
            self.observer_longitude
                .snap(self.observer_longitude.value().rem_euclid(TAU));
        }

        let is_zooming = self.step_zoom(frame_seconds);
        let is_coasting = self.step_pan_inertia(frame_seconds);

        self.is_camera_settling = self.update_camera_for_following(ephemeris, frame_seconds);

        is_layers_moving
            || is_night_vision_moving
            || is_panels_moving
            || is_onboarding_moving
            || is_sky_drifting
            || is_globe_moving
            || (is_location_moving
                && (self.observer_latitude.value() - self.observer_latitude.target()).abs()
                    > LOCATION_SETTLE_DEGREES.to_radians())
            || is_time_moving
            || is_shuttle_moving
            || is_ground_station_moving
            || is_zooming
            || is_coasting
            || self.is_camera_settling
    }

    fn step_zoom(&mut self, frame_seconds: f64) -> bool {
        if !self.log_field_of_view.step(frame_seconds) {
            self.zoom_anchor = None;
            return false;
        }

        let field_of_view_rad = self.log_field_of_view.value().exp();

        match &self.zoom_anchor {
            Some(anchor) => self.camera.set_field_of_view_around(
                field_of_view_rad,
                anchor.horizontal,
                anchor.point,
                self.viewport,
            ),
            None => self.camera.field_of_view_rad = field_of_view_rad,
        }

        true
    }

    fn step_pan_inertia(&mut self, frame_seconds: f64) -> bool {
        if self.drag.is_some()
            || self.pan_velocity_rad_per_second.length() < PAN_INERTIA_STOP_RAD_PER_SECOND
        {
            return false;
        }

        let delta = self.pan_velocity_rad_per_second * frame_seconds;

        self.camera.pan(delta.x, delta.y);
        self.pan_velocity_rad_per_second *= (-frame_seconds * PAN_INERTIA_DECAY_PER_SECOND).exp();

        true
    }

    /// Moves the camera towards the followed object; returns whether it is still moving.
    fn update_camera_for_following(&mut self, ephemeris: &Ephemeris, frame_seconds: f64) -> bool {
        let Some(selection) = self.selection.filter(|_| self.is_following) else {
            self.maybe_locked_follow = None;
            return false;
        };
        let Some(direction) =
            ephemeris.direction_j2000(selection, &self.catalogs, &self.satellites)
        else {
            self.maybe_locked_follow = None;
            return false;
        };
        let projection = Projection::new(
            self.camera,
            self.viewport,
            ephemeris.orientation.horizontal_from_j2000,
            self.layer_fades.visibility().is_enabled(Layer::Refraction),
        );
        let target = projection.apparent_horizontal(direction);
        let pixels_per_radian = projection.pixels_per_radian(target);
        let offset_rad = target.angle_between(horizontal_from_azimuth_altitude(
            self.camera.azimuth_rad,
            self.camera.altitude_rad,
        ));
        let is_locked = self.maybe_locked_follow == Some(selection)
            && offset_rad * pixels_per_radian
                < FOLLOW_UNLOCK_VIEW_FRACTION * self.viewport.height_px;

        if is_locked {
            self.camera.look_at(target);
            return false;
        }

        let blend = 1.0 - (-frame_seconds * FOLLOW_RATE_PER_SECOND).exp();
        let is_arrived = self
            .camera
            .approach(target, blend, FOLLOW_ARRIVAL_PX / pixels_per_radian);

        self.maybe_locked_follow = is_arrived.then_some(selection);

        !is_arrived
    }

    /// How fast the view changes while it is locked onto a followed object: the sky
    /// only turns about the target (field rotation), in logical pixels per simulated second.
    fn locked_follow_motion_px_per_second(&self) -> Option<f64> {
        self.maybe_locked_follow?;

        let altitude_rad = self
            .camera
            .altitude_rad
            .abs()
            .min(MAX_FIELD_ROTATION_ALTITUDE_RAD);
        let field_rotation_rad_per_second = SIDEREAL_RATE_RAD_PER_SECOND
            * self.observer().latitude_rad.cos()
            * self.camera.azimuth_rad.cos().abs()
            / altitude_rad.cos();
        let half_diagonal_px = self.viewport.width_px.hypot(self.viewport.height_px) / 2.0;

        Some(field_rotation_rad_per_second * half_diagonal_px)
    }

    /// Picks the next redraw time; returns whether the next frame is needed right away.
    fn schedule_redraw(&mut self, scene: &Scene, is_animating: bool) -> bool {
        let time_rate = self.clock.rate().abs();
        let sky_motion_px_per_second = self.locked_follow_motion_px_per_second().map_or_else(
            || scene.sky_motion_px_per_second(time_rate),
            |motion_px_per_second| motion_px_per_second * time_rate,
        );
        let sky_interval = drift_interval(sky_motion_px_per_second);
        let satellite_interval = drift_interval(scene.satellite_motion_px_per_second() * time_rate)
            .max(MIN_SATELLITE_FRAME_INTERVAL);
        let motion_interval = sky_interval.min(satellite_interval);

        let minimum_frame = Duration::from_secs_f64(
            self.settings
                .preferences
                .frame_rate_limit
                .minimum_frame_seconds(),
        );
        let is_continuous = is_animating || sky_interval < CONTINUOUS_REDRAW_THRESHOLD;

        self.redraw_interval = if is_continuous {
            minimum_frame
        } else {
            motion_interval.max(minimum_frame)
        };

        is_continuous && minimum_frame.is_zero()
    }

    /// Advances animations by `frame_seconds` and builds the scene for this moment.
    fn build_frame_scene(&mut self, frame_seconds: f64) -> (Scene, bool) {
        let ephemeris = Ephemeris::new(
            self.display_epoch(),
            self.observer(),
            &mut self.solar_system,
            &self.catalogs.solar_system,
        );
        let is_animating = self.step_animations(&ephemeris, frame_seconds);
        let visibility = self.layer_fades.visibility();
        let is_satellite_layer_visible = visibility.is_visible(Layer::Satellites);

        if is_satellite_layer_visible {
            self.satellite_tracks.update(ephemeris.orientation.epoch);
        }

        let scene = Scene::build(
            ephemeris,
            &SceneInput {
                camera: self.camera,
                viewport: self.viewport,
                visibility,
                sky_quality: &self.sky_quality,
                night_vision: self.night_vision.value(),
                ground_station_emphasis: self.ground_station.emphasis(),
                catalogs: &self.catalogs,
                satellites: &self.satellites,
                satellite_tracks: is_satellite_layer_visible.then_some(&self.satellite_tracks),
                satellite_highlight: self.satellite_highlight(),
                maybe_selected_norad_id: match self.selection {
                    Some(SkyObject::Satellite(norad_id)) => Some(norad_id),
                    _ => None,
                },
                preferences: &self.settings.preferences,
                pick_point: self.maybe_pending_pick.map(|(_, point)| point),
                maybe_skyline: self.visible_skyline(),
            },
        );

        (scene, is_animating)
    }

    /// Whether the next redraw can skip the interface: only the sky moved since the last
    /// full frame (satellites drifting), so labels, panels and the clock are unchanged.
    fn can_draw_sky_only(&self) -> bool {
        self.native_view.is_some()
            && !self.last_ui_frame.is_animating
            && self.last_ui_frame.clock_second == self.display_epoch().unix_seconds().floor() as i64
            && self.drag.is_none()
            && self.hovered.is_none()
            && self.maybe_pending_pick.is_none()
            && self.maybe_search_query.is_none()
            && !self.is_following
            && !self.globe.is_visible()
            && !self.orbit_view.is_active
            && !self.ground_station.is_enabled
            && !self.onboarding.is_active()
            && !matches!(self.selection, Some(SkyObject::Satellite(_)))
    }

    /// Redraws only the sky layer, leaving the interface as painted. Falls back to a full
    /// frame whenever something starts animating.
    fn draw_sky_only(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let frame_seconds = now
            .duration_since(self.last_frame_instant)
            .as_secs_f64()
            .min(MAX_FRAME_SECONDS);

        self.last_frame_instant = now;

        let (scene, is_animating) = self.build_frame_scene(frame_seconds);
        let needs_next_frame = self.schedule_redraw(&scene, is_animating);
        let needs_presenting_again = self
            .sky_frame(&scene, None)
            .is_some_and(|frame| frame.present());

        self.last_scene = Some(scene);

        if is_animating || needs_next_frame || needs_presenting_again {
            cx.notify();
        }
    }

    fn update_hover(&mut self, scene: &Scene) {
        if self.drag.is_some() || self.globe.is_open() {
            self.hovered = None;
            return;
        }

        let Some(point) = self.maybe_hover_point else {
            self.hovered = None;
            return;
        };

        let maybe_delivered = self.delivered_picks.borrow_mut().take();

        if let (Some(result), Some((pending_id, pending_point))) =
            (maybe_delivered, self.maybe_pending_pick)
            && result.request_id == pending_id
        {
            self.maybe_pending_pick = None;
            self.hover_picked_at = Some(pending_point);
            self.hovered = scene.pick(
                pending_point,
                &self.catalogs,
                &self.satellites,
                Some(&result),
            );
        }

        let is_pick_current = self.hover_picked_at == Some(point)
            || self
                .maybe_pending_pick
                .is_some_and(|(_, pending_point)| pending_point == point);

        if !is_pick_current {
            self.maybe_pending_pick = Some((self.next_pick_id, point));
            self.next_pick_id += 1;
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let point = to_point(event.position);

        if self.orbit_view.is_active && !self.globe.is_open() {
            self.orbit_mouse_down(point);
            cx.notify();
            return;
        }

        if self.globe.is_open() {
            let layout = self
                .globe
                .layout(self.viewport.width_px, self.viewport.height_px);

            if self.globe.point_at(layout, point).is_some() {
                self.globe.begin_drag(point);
                self.globe_press = Some(point);
            } else {
                self.globe.close();
            }

            cx.notify();
            return;
        }

        self.pan_velocity_rad_per_second = DVec2::ZERO;
        self.log_field_of_view
            .snap(self.camera.field_of_view_rad.ln());
        self.drag = Some(DragState {
            last_point: point,
            start: point,
            has_moved: false,
            last_sample: (
                Instant::now(),
                self.camera.azimuth_rad,
                self.camera.altitude_rad,
            ),
        });
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let point = to_point(event.position);

        if self
            .time_controls
            .on_mouse_move(point, event.pressed_button)
        {
            cx.notify();
            return;
        }

        if self.orbit_view.is_active && !self.globe.is_open() {
            if self.orbit_mouse_move(point, event.pressed_button == Some(MouseButton::Left)) {
                cx.notify();
            }

            return;
        }

        if self.globe.is_open() {
            let layout = self
                .globe
                .layout(self.viewport.width_px, self.viewport.height_px);

            if event.pressed_button == Some(MouseButton::Left) && self.globe.is_dragging() {
                self.globe.drag_to(
                    point,
                    layout,
                    self.last_frame_instant.elapsed().as_secs_f64(),
                );
            }

            cx.notify();
            return;
        }

        if event.pressed_button != Some(MouseButton::Left) {
            if self.maybe_hover_point != Some(point) {
                self.maybe_hover_point = Some(point);
                cx.notify();
            }

            return;
        }

        let viewport = self.viewport;
        let Some(drag) = &mut self.drag else {
            return;
        };

        if !drag.has_moved && drag.start.distance(point) < DRAG_THRESHOLD_PX {
            return;
        }

        drag.has_moved = true;
        self.is_following = false;
        self.camera.drag(drag.last_point, point, viewport);
        drag.last_point = point;

        let (last_instant, last_azimuth_rad, last_altitude_rad) = drag.last_sample;
        let elapsed_seconds = last_instant.elapsed().as_secs_f64().max(1e-3);
        let azimuth_delta_rad =
            (self.camera.azimuth_rad - last_azimuth_rad + PI).rem_euclid(TAU) - PI;
        let sample_velocity = DVec2::new(
            (azimuth_delta_rad / elapsed_seconds).clamp(
                -MAX_AZIMUTH_INERTIA_RAD_PER_SECOND,
                MAX_AZIMUTH_INERTIA_RAD_PER_SECOND,
            ),
            (self.camera.altitude_rad - last_altitude_rad) / elapsed_seconds,
        );

        self.pan_velocity_rad_per_second = self
            .pan_velocity_rad_per_second
            .lerp(sample_velocity, PAN_VELOCITY_SMOOTHING);
        drag.last_sample = (
            Instant::now(),
            self.camera.azimuth_rad,
            self.camera.altitude_rad,
        );
        self.maybe_hover_point = None;
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let point = to_point(event.position);

        if self.time_controls.on_mouse_up() {
            cx.notify();
        }

        if self.orbit_view.is_active && !self.globe.is_open() {
            self.orbit_mouse_up(point, cx);
            cx.notify();
            return;
        }

        if self.globe.is_open() {
            self.globe.end_drag();

            let is_click = self
                .globe_press
                .take()
                .is_some_and(|press| press.distance(point) < DRAG_THRESHOLD_PX);
            let layout = self
                .globe
                .layout(self.viewport.width_px, self.viewport.height_px);

            if let Some(geo_point) = self.globe.point_at(layout, point).filter(|_| is_click) {
                let name = PlaceIndex::get()
                    .and_then(|index| index.name(geo_point))
                    .map_or_else(
                        || {
                            format_coordinates(
                                geo_point.latitude_rad.to_degrees(),
                                geo_point.longitude_rad.to_degrees(),
                            )
                        },
                        |place| place.title,
                    );

                self.set_location(geo_point, name, cx);
            }

            cx.notify();
            return;
        }

        let Some(drag) = self.drag.take() else {
            return;
        };

        if drag.has_moved {
            let (last_instant, _, _) = drag.last_sample;

            if last_instant.elapsed() > Duration::from_millis(80) {
                self.pan_velocity_rad_per_second = DVec2::ZERO;
            }

            cx.notify();
            return;
        }

        let maybe_picked = if self.hover_picked_at == Some(point) {
            self.hovered
        } else {
            self.last_scene
                .as_ref()
                .and_then(|scene| scene.pick(point, &self.catalogs, &self.satellites, None))
        };

        self.select(maybe_picked, event.click_count >= 2, cx);
    }

    fn on_scroll(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scroll_px = match event.delta {
            ScrollDelta::Pixels(delta) => f64::from(f32::from(delta.y)),
            ScrollDelta::Lines(delta) => {
                f64::from(delta.y) * SCROLL_ZOOM_PER_LINE / SCROLL_ZOOM_PER_PIXEL
            }
        };

        if self.orbit_view.is_active && !self.globe.is_open() {
            self.orbit_scroll(scroll_px);
            cx.notify();
            return;
        }

        if self.globe.is_open() {
            self.globe.zoom_by_scroll(
                scroll_px,
                to_point(event.position),
                DVec2::new(self.viewport.width_px, self.viewport.height_px),
            );
            cx.notify();
            return;
        }

        self.zoom_toward(
            (scroll_px * SCROLL_ZOOM_PER_PIXEL).exp(),
            to_point(event.position),
            cx,
        );
    }

    fn on_pinch(&mut self, event: &PinchEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let factor = 1.0 + f64::from(event.delta);
        let point = to_point(event.position);

        if self.globe.is_open() {
            self.globe
                .zoom_by_factor(factor, point, self.viewport_size());
            cx.notify();
            return;
        }

        if self.orbit_view.is_active {
            self.orbit_scroll(f64::from(event.delta) / SCROLL_ZOOM_PER_PIXEL);
            cx.notify();
            return;
        }

        self.zoom_toward(factor, point, cx);
    }

    fn viewport_size(&self) -> DVec2 {
        DVec2::new(self.viewport.width_px, self.viewport.height_px)
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.is_onboarding_capturing_keys() {
            self.onboarding_key_down(event, cx);

            return;
        }

        let Some(query) = &mut self.maybe_search_query else {
            return;
        };
        let keystroke = &event.keystroke;

        match keystroke.key.as_str() {
            "escape" => self.close_search(),
            "enter" => {
                let maybe_found = self
                    .search_index
                    .find(query, &self.catalogs, &self.satellites);

                self.close_search();

                if maybe_found.is_some() {
                    self.select(maybe_found, true, cx);
                }
            }
            "backspace" => {
                query.pop();
            }
            _ => {
                let maybe_text = keystroke
                    .key_char
                    .as_ref()
                    .filter(|_| !keystroke.modifiers.platform && !keystroke.modifiers.control);

                if let Some(text) = maybe_text {
                    query.push_str(text);
                }
            }
        }

        cx.stop_propagation();
        cx.notify();
    }

    fn open_search(&mut self) {
        self.maybe_search_query = Some(String::new());
        self.panels.search.set_target(1.0);
        self.panels.help.set_target(0.0);
    }

    fn close_search(&mut self) {
        self.maybe_search_query = None;
        self.panels.search.set_target(0.0);
    }

    fn key_context(&self) -> KeyContext {
        let mut context = KeyContext::new_with_defaults();

        context.add(KEY_CONTEXT);

        if self.maybe_search_query.is_some() {
            context.add(SEARCH_CONTEXT_FLAG);
        }

        if self.is_onboarding_capturing_keys() {
            context.add(ONBOARDING_CONTEXT_FLAG);
        }

        context
    }

    /// Everything the renderer needs to draw the sky for one frame.
    fn sky_frame(
        &self,
        scene: &Scene,
        maybe_orbit: Option<orbit_view::OrbitContent>,
    ) -> Option<SkyFrame> {
        let renderer = self.renderer.as_ref().ok()?.clone();
        let is_orbit = maybe_orbit.is_some();
        let globe = (self.globe.is_visible() && !is_orbit).then(|| {
            let layout = self
                .globe
                .layout(self.viewport.width_px, self.viewport.height_px);
            let marker = GeoPoint {
                latitude_rad: self.observer_latitude.target(),
                longitude_rad: self.observer_longitude.target(),
            };
            let sun_direction_earth = scene
                .orientation
                .earth_fixed_from_j2000_vector(
                    scene
                        .body_state(BodyId::Major(Body::Sun))
                        .map_or(DVec3::X, |state| state.direction_j2000),
                )
                .normalize();

            self.globe.uniforms(
                layout,
                self.viewport.pixel_scale,
                marker,
                sun_direction_earth,
                self.globe_overlays(),
            )
        });

        Some(SkyFrame {
            renderer,
            delivered_picks: self.delivered_picks.clone(),
            size_px: [
                (self.viewport.width_px * self.viewport.pixel_scale).round() as u32,
                (self.viewport.height_px * self.viewport.pixel_scale).round() as u32,
            ],
            render_scale: self.settings.preferences.render_scale as f32,
            uniforms: maybe_orbit
                .as_ref()
                .map_or(scene.uniforms, |orbit| orbit.sky_uniforms),
            star_count: if is_orbit { 0 } else { scene.star_count },
            zoned_star_ranges: if is_orbit {
                Vec::new()
            } else {
                scene.zoned_star_ranges.clone()
            },
            deep_sky_count: if is_orbit { 0 } else { scene.deep_sky_count },
            sprite_count: if is_orbit { 0 } else { scene.sprite_count },
            bodies: if is_orbit {
                Vec::new()
            } else {
                scene.bodies.clone()
            },
            lines: if is_orbit {
                Vec::new()
            } else {
                scene.lines.clone()
            },
            globe,
            pick: self
                .maybe_pending_pick
                .filter(|_| !is_orbit)
                .map(|(id, _)| scene.pick_request(id)),
            maybe_orbit,
        })
    }

    fn sky_canvas(
        &self,
        scene: &Scene,
        maybe_orbit: Option<orbit_view::OrbitContent>,
    ) -> AnyElement {
        let Some(frame) = self.sky_frame(scene, maybe_orbit) else {
            return div().into_any_element();
        };

        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                if frame.present() {
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}

/// A sky frame ready to hand to the renderer, detached from the view so it can be drawn
/// during paint or on its own between interface frames.
struct SkyFrame {
    renderer: Rc<RefCell<SkyRenderer>>,
    delivered_picks: Rc<RefCell<Option<PickResult>>>,
    size_px: [u32; 2],
    render_scale: f32,
    uniforms: SkyUniforms,
    star_count: u32,
    zoned_star_ranges: Vec<std::ops::Range<u32>>,
    deep_sky_count: u32,
    sprite_count: u32,
    bodies: Vec<BodyInstance>,
    lines: Vec<LineSegment>,
    globe: Option<GlobeUniforms>,
    pick: Option<PickRequest>,
    maybe_orbit: Option<orbit_view::OrbitContent>,
}

impl SkyFrame {
    /// Draws and presents the frame; returns whether another frame is needed soon, for an
    /// unpresented drawable or a pick still in flight.
    fn present(&self) -> bool {
        let outcome = self.renderer.borrow_mut().render(&Frame {
            size_px: self.size_px,
            render_scale: self.render_scale,
            uniforms: self.uniforms,
            star_count: self.star_count,
            zoned_star_ranges: &self.zoned_star_ranges,
            deep_sky_count: self.deep_sky_count,
            sprite_count: self.sprite_count,
            bodies: &self.bodies,
            lines: &self.lines,
            globe: self.globe,
            pick: self.pick,
            orbit: self.maybe_orbit.as_ref().map(|orbit| OrbitScene {
                uniforms: orbit.uniforms,
                points: &orbit.points,
                lines: &orbit.lines,
            }),
        });

        if let Some(result) = outcome.pick {
            self.delivered_picks.borrow_mut().replace(result);
        }

        !outcome.is_presented || outcome.pick.is_some() || self.pick.is_some()
    }
}

impl Render for SkyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_size = window.viewport_size();
        let now = Instant::now();
        let frame_seconds = now
            .duration_since(self.last_frame_instant)
            .as_secs_f64()
            .min(MAX_FRAME_SECONDS);

        self.last_frame_instant = now;

        if let Some(native_view) = &self.native_view {
            native_view.sync_scale(f64::from(window.scale_factor()));
        }

        self.viewport = Viewport {
            width_px: f64::from(f32::from(viewport_size.width)),
            height_px: f64::from(f32::from(viewport_size.height)),
            pixel_scale: f64::from(window.scale_factor()),
        };

        let (scene, is_animating) = self.build_frame_scene(frame_seconds);

        self.update_hover(&scene);
        self.update_ground_station(&scene);
        self.update_street_map(cx);
        self.update_landscape(cx);
        self.last_ui_frame = UiFrame {
            is_animating,
            clock_second: self.display_epoch().unix_seconds().floor() as i64,
        };

        if self.schedule_redraw(&scene, is_animating) {
            window.request_animation_frame();
        }

        let theme = self.theme();
        let root = div()
            .id("sky")
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(FONT_FAMILY)
            .track_focus(&self.focus_handle)
            .key_context(self.key_context())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_hover(cx.listener(|view, is_hovered: &bool, _, cx| {
                if !*is_hovered && view.maybe_hover_point.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .on_pinch(cx.listener(Self::on_pinch))
            .on_key_down(cx.listener(Self::on_key_down));
        let globe_overlay = self.location_overlay(&scene, theme, cx);
        let is_dragging = self.time_controls.is_dragging()
            || self.orbit_view.is_dragging()
            || self.globe.is_dragging()
            || self.drag.as_ref().is_some_and(|drag| drag.has_moved);
        let drag_capture = is_dragging.then(|| {
            div()
                .id("drag-capture")
                .absolute()
                .size_full()
                .occlude()
                .on_mouse_move(cx.listener(Self::on_mouse_move))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
        });
        let maybe_orbit = self
            .orbit_view
            .is_active
            .then(|| self.orbit_content(&scene));
        let orbit_label = maybe_orbit
            .as_ref()
            .and_then(|orbit| Self::orbit_overlay(orbit, theme));
        let is_sky_view = maybe_orbit.is_none();
        let is_chrome_visible = !self.is_onboarding_capturing_keys();
        let sky_overlays = (is_sky_view && is_chrome_visible).then(|| {
            div()
                .absolute()
                .size_full()
                .opacity((1.0 - self.globe.openness()) as f32)
                .children(self.labels(&scene, theme))
                .children(self.selection_reticle(&scene, theme))
                .children(self.hover_tooltip(&scene, theme))
                .children(self.info_panel(&scene, theme).filter(|_| {
                    !(self.ground_station.is_enabled
                        && matches!(self.selection, Some(SkyObject::Satellite(_))))
                }))
        });
        let element = actions::register_actions(div(), cx).size_full().child(
            root.child(self.sky_canvas(&scene, maybe_orbit))
                .children(sky_overlays)
                .children(orbit_label)
                .children(is_chrome_visible.then(|| self.status_bar(&scene, theme, cx)))
                .child(Self::header(theme, cx))
                .children(self.compass(theme).filter(|_| is_chrome_visible))
                .children(is_chrome_visible.then(|| self.toolbar(theme, cx)))
                .children(self.view_switch(theme, cx))
                .children(self.time_panel(theme, cx))
                .children(self.layers_panel(theme, cx))
                .children(self.settings_panel(theme, cx))
                .children(self.ground_station_panel(&scene, theme, cx).filter(|_| {
                    self.panels.layers.target() < 0.5 && self.panels.settings.target() < 0.5
                }))
                .children(globe_overlay)
                .children(self.map_attribution(theme))
                .children(self.search_panel(theme))
                .children(self.help_panel(theme))
                .children(self.onboarding_overlay(theme, cx))
                .children(self.error_panel(theme))
                .children(drag_capture),
        );

        self.last_scene = Some(scene);

        element
    }
}

fn to_point(position: gpui::Point<gpui::Pixels>) -> DVec2 {
    DVec2::new(
        f64::from(f32::from(position.x)),
        f64::from(f32::from(position.y)),
    )
}
