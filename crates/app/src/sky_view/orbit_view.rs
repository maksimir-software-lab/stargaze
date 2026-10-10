//! The orbit view in ground station mode: Earth from space with every tracked satellite,
//! the selected one's orbit, and the line of sight from the observer when it is up.

use std::f64::consts::FRAC_PI_2;

use glam::{DMat3, DMat4, DQuat, DVec2, DVec3, DVec4};
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use stargaze_astro::{
    satellites::{EARTH_RADIUS_KM, HorizonFrame, Satellite, is_sunlit},
    twilight::sun_direction_j2000,
};
use stargaze_render::{LineSegment, OrbitPoint, OrbitUniforms, SkyFlags, SkyUniforms};

use super::SkyView;
use crate::{
    animation::Smoothed,
    camera::projection_scale,
    scene::{HIGHLIGHT_COLOR, Scene, SkyObject},
    ui::{Theme, chip},
};

const FIELD_OF_VIEW_DEG: f64 = 40.0;
const MAX_NEAR_PLANE_EARTH_RADII: f64 = 0.01;
const NEAR_PLANE_RANGE_FRACTION: f64 = 0.05;
const FAR_PLANE_EARTH_RADII: f64 = 500.0;
const MIN_DISTANCE_EARTH_RADII: f64 = 1.012;
/// Below this distance the camera starts turning into a chase view of the anchor, like a
/// launch broadcast; it is complete at `CHASE_FULL_DISTANCE_EARTH_RADII`.
const CHASE_START_DISTANCE_EARTH_RADII: f64 = 1.9;
const CHASE_FULL_DISTANCE_EARTH_RADII: f64 = 1.2;
const DEFAULT_CHASE_TILT_RAD: f64 = 1.1;
const MAX_CHASE_TILT_RAD: f64 = 1.45;
const MAX_DISTANCE_EARTH_RADII: f64 = 90.0;
const DEFAULT_DISTANCE_EARTH_RADII: f64 = 4.5;
const ZOOM_RATE_PER_SECOND: f64 = 12.0;
const SCROLL_ZOOM_PER_PIXEL: f64 = 0.004;
const ROTATION_RAD_PER_PIXEL: f64 = 0.006;
const MAX_PITCH_RAD: f64 = FRAC_PI_2 - 0.01;
const DRAG_THRESHOLD_PX: f64 = 3.0;
const PICK_RADIUS_PX: f64 = 12.0;
const ORBIT_SAMPLES: usize = 360;
const EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2: f64 = 398_600.441_8;
const SUNLIT_COLOR: [f32; 3] = [0.42, 0.46, 0.55];
const ECLIPSED_COLOR: [f32; 3] = [0.07, 0.09, 0.15];
const SELECTED_COLOR: [f32; 3] = [0.55, 0.85, 1.0];
const POINT_SIZE_PX: f32 = 2.2;
const SELECTED_POINT_SIZE_PX: f32 = 9.0;
const ECLIPSED_HIGHLIGHT_DIMMING: f32 = 0.35;
/// Far away, thousands of points crowd into a small disc; they shrink and dim so the
/// cloud keeps its structure instead of turning into a glow.
const FAR_POINT_SIZE_PX: f32 = 1.2;
const POINT_FADE_START_EARTH_RADII: f64 = 5.0;
const MIN_POINT_DIMMING: f64 = 0.12;
const OCCLUDED_POINT_ALPHA: f32 = 0.0;
const ORBIT_LINE_BRIGHTNESS: f32 = 0.55;
const LINK_LINE_BRIGHTNESS: f32 = 0.35;
const ORBIT_LINE_WIDTH_PX: f32 = 1.2;
const LABEL_OFFSET_PX: f32 = 9.0;
/// Clear of the window's traffic lights.
const VIEW_SWITCH_LEFT_PX: f32 = 84.0;

pub struct OrbitView {
    pub is_active: bool,
    yaw_rad: f64,
    pitch_rad: f64,
    /// Chase view: compass heading the camera looks along, and tilt from straight down.
    chase_heading_rad: f64,
    chase_tilt_rad: f64,
    log_distance: Smoothed,
    maybe_press: Option<(DVec2, DVec2, bool)>,
}

/// Everything the renderer and overlays need for one orbit view frame.
pub struct OrbitContent {
    pub uniforms: OrbitUniforms,
    pub sky_uniforms: SkyUniforms,
    pub points: Vec<OrbitPoint>,
    pub lines: Vec<LineSegment>,
    pub maybe_label: Option<(DVec2, String)>,
}

struct OrbitCamera {
    view_projection: DMat4,
    position: DVec3,
    /// Rows are the camera's right, up and forward axes in world space.
    camera_from_world: DMat3,
    viewport_px: DVec2,
}

impl OrbitCamera {
    /// Logical pixel position of a world point, origin at the top left.
    fn project(&self, world: DVec3) -> Option<DVec2> {
        let clip = self.view_projection * world.extend(1.0);

        (clip.w > 1e-6).then(|| {
            let ndc = DVec2::new(clip.x, clip.y) / clip.w;

            DVec2::new(
                f64::midpoint(ndc.x, 1.0) * self.viewport_px.x,
                f64::midpoint(1.0, -ndc.y) * self.viewport_px.y,
            )
        })
    }

    fn is_behind_earth(&self, world: DVec3) -> bool {
        let to_point = world - self.position;
        let distance = to_point.length();
        let direction = to_point / distance.max(1e-9);
        let along = -self.position.dot(direction);
        let closest = self.position + direction * along;

        along > 0.0 && along < distance && closest.length_squared() < 1.0
    }
}

/// Right-handed view matrix looking from `eye` at `target`, with the camera along -z.
fn look_at(eye: DVec3, target: DVec3, up: DVec3) -> DMat4 {
    let forward = (target - eye).normalize();
    let side = forward.cross(up).normalize_or(DVec3::X);
    let camera_up = side.cross(forward);

    DMat4::from_cols(
        DVec4::new(side.x, camera_up.x, -forward.x, 0.0),
        DVec4::new(side.y, camera_up.y, -forward.y, 0.0),
        DVec4::new(side.z, camera_up.z, -forward.z, 0.0),
        DVec4::new(-side.dot(eye), -camera_up.dot(eye), forward.dot(eye), 1.0),
    )
}

/// Right-handed perspective projection with depth from 0 at `near` to 1 at `far`.
fn perspective(vertical_field_of_view_rad: f64, aspect_ratio: f64, near: f64, far: f64) -> DMat4 {
    let vertical_scale = 1.0 / (vertical_field_of_view_rad / 2.0).tan();
    let depth_scale = far / (near - far);

    DMat4::from_cols(
        DVec4::new(vertical_scale / aspect_ratio, 0.0, 0.0, 0.0),
        DVec4::new(0.0, vertical_scale, 0.0, 0.0),
        DVec4::new(0.0, 0.0, depth_scale, -1.0),
        DVec4::new(0.0, 0.0, depth_scale * near, 0.0),
    )
}

fn point_dimming(camera_distance_earth_radii: f64) -> f32 {
    (POINT_FADE_START_EARTH_RADII / camera_distance_earth_radii)
        .powf(1.5)
        .clamp(MIN_POINT_DIMMING, 1.0) as f32
}

fn point_size_px(camera_distance_earth_radii: f64) -> f32 {
    let closeness =
        (POINT_FADE_START_EARTH_RADII / camera_distance_earth_radii).clamp(0.0, 1.0) as f32;

    FAR_POINT_SIZE_PX + (POINT_SIZE_PX - FAR_POINT_SIZE_PX) * closeness
}

fn to_f32(vector: DVec3) -> [f32; 3] {
    vector.as_vec3().to_array()
}

fn padded_columns(matrix: DMat3) -> [[f32; 4]; 3] {
    matrix
        .to_cols_array_2d()
        .map(|[x, y, z]| [x as f32, y as f32, z as f32, 0.0])
}

fn orbit_period_seconds(position_km: DVec3, velocity_km_per_second: DVec3) -> Option<f64> {
    let inverse_semi_major_axis = 2.0 / position_km.length()
        - velocity_km_per_second.length_squared() / EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2;

    (inverse_semi_major_axis > 0.0).then(|| {
        std::f64::consts::TAU
            * (inverse_semi_major_axis.powi(-3) / EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2).sqrt()
    })
}

impl OrbitView {
    pub fn new() -> Self {
        Self {
            is_active: false,
            yaw_rad: 0.0,
            pitch_rad: 0.35,
            chase_heading_rad: 0.0,
            chase_tilt_rad: DEFAULT_CHASE_TILT_RAD,
            log_distance: Smoothed::new(DEFAULT_DISTANCE_EARTH_RADII.ln(), ZOOM_RATE_PER_SECOND),
            maybe_press: None,
        }
    }

    pub fn step(&mut self, seconds: f64) -> bool {
        self.log_distance.step(seconds)
    }

    pub fn is_dragging(&self) -> bool {
        self.maybe_press.is_some_and(|(_, _, has_moved)| has_moved)
    }

    /// Looks at the Earth from above a place on it.
    pub fn face(&mut self, world_direction: DVec3) {
        self.yaw_rad = world_direction.y.atan2(world_direction.x);
        self.pitch_rad = world_direction
            .z
            .clamp(-1.0, 1.0)
            .asin()
            .clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD);
    }

    /// How far the camera has turned into the chase view: 0 far out, 1 close in.
    fn chase_blend(&self) -> f64 {
        let distance = self.log_distance.value().exp();
        let fraction = ((CHASE_START_DISTANCE_EARTH_RADII - distance)
            / (CHASE_START_DISTANCE_EARTH_RADII - CHASE_FULL_DISTANCE_EARTH_RADII))
            .clamp(0.0, 1.0);

        fraction * fraction * (3.0 - 2.0 * fraction)
    }

    /// A camera looking at the Earth's center from afar that, when zoomed close, becomes a
    /// chase view above and behind `anchor` (a satellite or the observer), looking past it
    /// toward the horizon.
    fn camera(&self, viewport_px: DVec2, anchor: DVec3) -> OrbitCamera {
        let distance = self.log_distance.value().exp();
        let chase = self.chase_blend();
        let orbit_direction = DVec3::new(
            self.pitch_rad.cos() * self.yaw_rad.cos(),
            self.pitch_rad.cos() * self.yaw_rad.sin(),
            self.pitch_rad.sin(),
        );
        let anchor_up = anchor.normalize_or(DVec3::Z);
        let north = (DVec3::Z - anchor_up * anchor_up.z).normalize_or(DVec3::X);
        let east = north.cross(anchor_up);
        let heading = north * self.chase_heading_rad.cos() + east * self.chase_heading_rad.sin();
        let range = (distance - 1.0).max(1e-4);
        let chase_eye = anchor
            + (anchor_up * self.chase_tilt_rad.cos() - heading * self.chase_tilt_rad.sin()) * range;
        let orbit_eye = DQuat::IDENTITY
            .slerp(DQuat::from_rotation_arc(orbit_direction, anchor_up), chase)
            .mul_vec3(orbit_direction)
            * distance;
        let position = orbit_eye.lerp(chase_eye, chase);
        let target = anchor * chase;
        let up = DVec3::Z.lerp(anchor_up, chase).normalize_or(DVec3::Z);
        let view = look_at(position, target, up);
        let near = (range * NEAR_PLANE_RANGE_FRACTION).min(MAX_NEAR_PLANE_EARTH_RADII);
        let projection = perspective(
            FIELD_OF_VIEW_DEG.to_radians(),
            viewport_px.x / viewport_px.y.max(1.0),
            near,
            FAR_PLANE_EARTH_RADII,
        );
        let forward = (target - position).normalize_or(-DVec3::Z);
        let right = forward.cross(up).normalize_or(DVec3::X);
        let up = right.cross(forward);

        OrbitCamera {
            view_projection: projection * view,
            position,
            camera_from_world: DMat3::from_cols(right, up, forward).transpose(),
            viewport_px,
        }
    }
}

impl SkyView {
    pub(super) fn toggle_orbit_view(&mut self, cx: &mut Context<Self>) {
        let is_active = !self.orbit_view.is_active;

        if is_active && !self.ground_station.is_enabled {
            self.toggle_ground_station(cx);
        }

        if is_active {
            let observer_world = self.last_scene.as_ref().map(|scene| {
                scene.orientation.earth_fixed_from_teme().transpose()
                    * scene.orientation.observer.earth_fixed_position_km()
            });

            if let Some(direction) = observer_world {
                self.orbit_view.face(direction.normalize());
            }
        }

        if is_active {
            self.ensure_earth_texture(cx);
        }

        self.orbit_view.is_active = is_active;
        self.maybe_hover_point = None;
        cx.notify();
    }

    /// What the close-up camera follows: the selected satellite, or the observer.
    fn orbit_anchor(&self, scene: &Scene) -> DVec3 {
        let orientation = &scene.orientation;
        let maybe_satellite = match self.selection {
            Some(SkyObject::Satellite(norad_id)) => self
                .satellites
                .iter()
                .find(|satellite| satellite.norad_id == norad_id)
                .and_then(|satellite| satellite.state_at(orientation.epoch)),
            _ => None,
        };

        maybe_satellite.map_or_else(
            || {
                orientation.earth_fixed_from_teme().transpose()
                    * orientation.observer.earth_fixed_position_km()
                    / EARTH_RADIUS_KM
            },
            |state| state.position_km / EARTH_RADIUS_KM,
        )
    }

    fn orbit_camera(&self, scene: &Scene) -> OrbitCamera {
        self.orbit_view.camera(
            DVec2::new(self.viewport.width_px, self.viewport.height_px),
            self.orbit_anchor(scene),
        )
    }

    /// The orbit view's content for this frame, built on the sky scene for time and place.
    pub(super) fn orbit_content(&self, scene: &Scene) -> OrbitContent {
        let camera = self.orbit_camera(scene);
        let orientation = &scene.orientation;
        let earth_fixed_from_world = orientation.earth_fixed_from_teme();
        let sun_world =
            (orientation.precession_nutation * sun_direction_j2000(orientation.epoch)).normalize();
        let observer_world = earth_fixed_from_world.transpose()
            * orientation.observer.earth_fixed_position_km()
            / EARTH_RADIUS_KM;
        let maybe_selected_norad_id = match self.selection {
            Some(SkyObject::Satellite(norad_id)) => Some(norad_id),
            _ => None,
        };
        let highlight = self.satellite_highlight();
        let states = self.satellite_tracks.frame_states();
        let camera_distance = camera.position.length();
        let distance_dimming = point_dimming(camera_distance);
        let ordinary_size_px = point_size_px(camera_distance);
        let points: Vec<OrbitPoint> = self
            .satellites
            .iter()
            .zip(states)
            .enumerate()
            .filter(|(satellite_index, _)| !highlight.is_hidden(*satellite_index))
            .filter_map(|(satellite_index, (satellite, maybe_state))| {
                let state = maybe_state.as_ref()?;
                let is_selected = Some(satellite.norad_id) == maybe_selected_norad_id;
                let is_lit = is_sunlit(state.position_km, sun_world);
                let base_color = match (
                    is_selected,
                    highlight.is_highlighted(satellite_index),
                    is_lit,
                ) {
                    (true, _, _) => SELECTED_COLOR,
                    (false, true, true) => HIGHLIGHT_COLOR,
                    (false, true, false) => {
                        HIGHLIGHT_COLOR.map(|channel| channel * ECLIPSED_HIGHLIGHT_DIMMING)
                    }
                    (false, false, true) => SUNLIT_COLOR,
                    (false, false, false) => ECLIPSED_COLOR,
                };
                let dimming = if is_selected { 1.0 } else { distance_dimming };

                Some(OrbitPoint {
                    position: to_f32(state.position_km / EARTH_RADIUS_KM),
                    size_px: if is_selected {
                        SELECTED_POINT_SIZE_PX
                    } else {
                        ordinary_size_px
                    },
                    color: base_color.map(|channel| channel * dimming),
                    occluded_alpha: OCCLUDED_POINT_ALPHA,
                })
            })
            .collect();
        let maybe_selected: Option<&Satellite> = maybe_selected_norad_id.and_then(|norad_id| {
            self.satellites
                .iter()
                .find(|satellite| satellite.norad_id == norad_id)
        });
        let selected_orbit = maybe_selected
            .and_then(|satellite| {
                let state = satellite.state_at(orientation.epoch)?;
                let period_seconds =
                    orbit_period_seconds(state.position_km, state.velocity_km_per_second)?;
                let positions: Vec<DVec3> = (0..=ORBIT_SAMPLES)
                    .filter_map(|sample| {
                        let offset_seconds = period_seconds * sample as f64 / ORBIT_SAMPLES as f64;

                        satellite
                            .state_at(orientation.epoch.offset_by_seconds(offset_seconds))
                            .map(|later| later.position_km / EARTH_RADIUS_KM)
                    })
                    .collect();

                Some(
                    positions
                        .windows(2)
                        .filter_map(|pair| match pair {
                            [start, end] => Some(LineSegment {
                                start: to_f32(*start),
                                start_alpha: 1.0,
                                end: to_f32(*end),
                                end_alpha: 1.0,
                                color: SELECTED_COLOR
                                    .map(|channel| channel * ORBIT_LINE_BRIGHTNESS),
                                width_px: ORBIT_LINE_WIDTH_PX,
                            }),
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();
        let maybe_selected_world = maybe_selected
            .and_then(|satellite| satellite.state_at(orientation.epoch))
            .map(|state| (state, state.position_km / EARTH_RADIUS_KM));
        let link = maybe_selected_world
            .filter(|(state, _)| HorizonFrame::new(orientation).altitude_sine(state) > 0.0)
            .map(|(_, world)| LineSegment {
                start: to_f32(observer_world),
                start_alpha: 1.0,
                end: to_f32(world),
                end_alpha: 1.0,
                color: SELECTED_COLOR.map(|channel| channel * LINK_LINE_BRIGHTNESS),
                width_px: 1.0,
            });
        let maybe_label = maybe_selected
            .zip(maybe_selected_world)
            .filter(|(_, (_, world))| !camera.is_behind_earth(*world))
            .and_then(|(satellite, (_, world))| {
                camera
                    .project(world)
                    .map(|point| (point, satellite.name.clone()))
            });
        let inverse_view_projection = camera.view_projection.inverse();
        let uniforms = OrbitUniforms {
            view_projection: camera.view_projection.as_mat4().to_cols_array_2d(),
            inverse_view_projection: inverse_view_projection.as_mat4().to_cols_array_2d(),
            camera_position: camera.position.as_vec3().extend(1.0).to_array(),
            sun_direction: sun_world.as_vec3().extend(0.0).to_array(),
            earth_fixed_from_world: padded_columns(earth_fixed_from_world),
            observer: observer_world.as_vec3().extend(1.0).to_array(),
        };
        let scene_scale =
            f64::from(scene.uniforms.viewport_size_px[1]) / self.viewport.height_px.max(1.0);
        let sky_uniforms = SkyUniforms {
            horizontal_from_j2000: padded_columns(
                camera.camera_from_world * orientation.precession_nutation,
            ),
            camera_from_horizontal: padded_columns(DMat3::IDENTITY),
            projection_scale_px: (projection_scale(
                FIELD_OF_VIEW_DEG.to_radians(),
                self.viewport.height_px,
            ) * scene_scale) as f32,
            flags: SkyFlags::empty().bits(),
            star_opacity: 0.0,
            galaxy_opacity: 0.0,
            nebula_opacity: 0.0,
            milky_way_intensity: 0.0,
            grid_opacity: 0.0,
            light_pollution: 0.0,
            daylight: 0.0,
            twilight: 0.0,
            light_domes: [[0.0; 4]; 4],
            pick_point_px: [-1.0; 2],
            ..scene.uniforms
        };

        OrbitContent {
            uniforms,
            sky_uniforms,
            points,
            lines: selected_orbit.into_iter().chain(link).collect(),
            maybe_label,
        }
    }

    pub(super) fn orbit_overlay(content: &OrbitContent, theme: Theme) -> Option<AnyElement> {
        let (point, name) = content.maybe_label.clone()?;

        Some(
            div()
                .absolute()
                .left(px(point.x as f32 + LABEL_OFFSET_PX))
                .top(px(point.y as f32 - LABEL_OFFSET_PX))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.primary())
                .child(SharedString::from(name))
                .into_any_element(),
        )
    }

    /// The Sky / Orbit switch shown in the header while ground station mode is on.
    pub(super) fn view_switch(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ground_station.is_enabled {
            return None;
        }

        let is_orbit = self.orbit_view.is_active;

        Some(
            div()
                .absolute()
                .top(px(9.0))
                .left(px(VIEW_SWITCH_LEFT_PX))
                .child(
                    div()
                        .id("view-switch")
                        .occlude()
                        .flex()
                        .gap(px(2.0))
                        .p(px(2.0))
                        .rounded(px(9.0))
                        .bg(theme.panel())
                        .child(
                            chip(theme, "Sky", !is_orbit)
                                .id("view-sky")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    if view.orbit_view.is_active {
                                        view.toggle_orbit_view(cx);
                                    }
                                })),
                        )
                        .child(chip(theme, "Orbit", is_orbit).id("view-orbit").on_click(
                            cx.listener(move |view, _, _, cx| {
                                if !view.orbit_view.is_active {
                                    view.toggle_orbit_view(cx);
                                }
                            }),
                        )),
                )
                .into_any_element(),
        )
    }

    pub(super) fn orbit_mouse_down(&mut self, point: DVec2) {
        self.orbit_view.maybe_press = Some((point, point, false));
    }

    /// Returns whether the orbit view used the event.
    pub(super) fn orbit_mouse_move(&mut self, point: DVec2, is_pressed: bool) -> bool {
        let Some((start, last, has_moved)) = self.orbit_view.maybe_press.filter(|_| is_pressed)
        else {
            return false;
        };
        let is_moving = has_moved || start.distance(point) > DRAG_THRESHOLD_PX;

        if is_moving {
            let delta = point - last;
            let view = &mut self.orbit_view;

            if view.chase_blend() > 0.5 {
                view.chase_heading_rad -= delta.x * ROTATION_RAD_PER_PIXEL;
                view.chase_tilt_rad = (view.chase_tilt_rad - delta.y * ROTATION_RAD_PER_PIXEL)
                    .clamp(0.0, MAX_CHASE_TILT_RAD);
            } else {
                view.yaw_rad -= delta.x * ROTATION_RAD_PER_PIXEL;
                view.pitch_rad = (view.pitch_rad + delta.y * ROTATION_RAD_PER_PIXEL)
                    .clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD);
            }
        }

        self.orbit_view.maybe_press = Some((start, point, is_moving));

        true
    }

    pub(super) fn orbit_mouse_up(&mut self, point: DVec2, cx: &mut Context<Self>) {
        let Some((_, _, has_moved)) = self.orbit_view.maybe_press.take() else {
            return;
        };

        if has_moved {
            return;
        }

        let Some(scene) = self.last_scene.as_ref() else {
            return;
        };
        let camera = self.orbit_camera(scene);
        let maybe_picked = self
            .satellites
            .iter()
            .zip(self.satellite_tracks.frame_states())
            .filter_map(|(satellite, maybe_state)| {
                let world = maybe_state.as_ref()?.position_km / EARTH_RADIUS_KM;
                let projected = camera
                    .project(world)
                    .filter(|_| !camera.is_behind_earth(world))?;

                Some((satellite.norad_id, projected.distance(point)))
            })
            .filter(|(_, distance_px)| *distance_px < PICK_RADIUS_PX)
            .min_by(|(_, left), (_, right)| left.total_cmp(right))
            .map(|(norad_id, _)| SkyObject::Satellite(norad_id));

        self.select(maybe_picked, false, cx);
    }

    pub(super) fn orbit_scroll(&mut self, scroll_px: f64) {
        let target = (self.orbit_view.log_distance.target() - scroll_px * SCROLL_ZOOM_PER_PIXEL)
            .clamp(MIN_DISTANCE_EARTH_RADII.ln(), MAX_DISTANCE_EARTH_RADII.ln());

        self.orbit_view.log_distance.set_target(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_looks_at_the_earth() {
        let view = OrbitView::new();
        let camera = view.camera(DVec2::new(1_000.0, 800.0), DVec3::X);
        let center = camera.project(DVec3::ZERO).expect("visible");

        assert!(center.distance(DVec2::new(500.0, 400.0)) < 1e-6);
        assert!(camera.is_behind_earth(-camera.position.normalize() * 1.5));
        assert!(!camera.is_behind_earth(camera.position.normalize() * 1.5));
    }

    #[test]
    fn the_observer_is_lit_at_noon_and_dark_at_midnight() {
        use stargaze_astro::{Epoch, Observer, SkyOrientation};

        let observer = Observer::from_degrees(43.86, 18.41, 500.0);
        let sunlight_at = |unix_seconds: f64| {
            let orientation = SkyOrientation::new(Epoch::from_unix_seconds(unix_seconds), observer);
            let sun_world = (orientation.precession_nutation
                * sun_direction_j2000(orientation.epoch))
            .normalize();
            let observer_world = (orientation.earth_fixed_from_teme().transpose()
                * observer.earth_fixed_position_km())
            .normalize();

            observer_world.dot(sun_world)
        };
        let local_noon = 1_791_544_200.0;

        assert!(sunlight_at(local_noon) > 0.5);
        assert!(sunlight_at(local_noon + 43_200.0) < -0.5);
    }

    #[test]
    fn zooming_close_turns_into_a_chase_view_of_the_anchor() {
        let mut view = OrbitView::new();
        let anchor = DVec3::new(0.3, 0.8, 0.5).normalize() * 1.06;

        view.log_distance.snap(1.05_f64.ln());

        let camera = view.camera(DVec2::new(1_280.0, 800.0), anchor);
        let anchor_on_screen = camera.project(anchor).expect("anchor visible");
        let camera_altitude = camera.position.length() - 1.0;

        assert!(anchor_on_screen.distance(DVec2::new(640.0, 400.0)) < 1.0);
        assert!(
            camera_altitude > 0.0 && camera_altitude < 0.2,
            "altitude {camera_altitude}"
        );
        assert!(camera.position.distance(anchor) < 0.1);
    }

    #[test]
    fn low_orbits_last_about_ninety_minutes() {
        let radius_km = EARTH_RADIUS_KM + 420.0;
        let speed = (EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2 / radius_km).sqrt();
        let period_seconds =
            orbit_period_seconds(DVec3::X * radius_km, DVec3::Y * speed).expect("bound");

        assert!((5_500.0..5_700.0).contains(&period_seconds));
    }
}
