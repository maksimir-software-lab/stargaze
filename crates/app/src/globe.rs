//! The location picker: a dark orthographic globe that turns under the pointer like a
//! trackball, so it rolls smoothly over the poles, and levels itself north-up elsewhere.

use glam::{DMat3, DQuat, DVec2, DVec3};
use stargaze_render::GlobeUniforms;

use crate::animation::Smoothed;

const RADIUS_FRACTION: f64 = 0.36;
const MIN_ZOOM: f64 = 1.0;
/// About 30 m per pixel on a typical window: enough to pick a field or a rooftop.
const MAX_ZOOM: f64 = 2_000.0;
const SCROLL_ZOOM_PER_PIXEL: f64 = 0.006;
const SPIN_IN_RAD: f64 = 0.6;
/// Away from the poles the view eases back to north-up at this rate.
const LEVELING_RATE_PER_SECOND: f64 = 5.0;
/// Within this many degrees of a pole the view keeps whatever roll the drag gave it.
const LEVELING_POLAR_CAP_DEG: f64 = 12.0;
const LEVELED_ROLL_RAD: f64 = 1e-4;
const INERTIA_DECAY_PER_SECOND: f64 = 4.0;
const INERTIA_STOP_RAD_PER_SECOND: f64 = 0.01;
const OPEN_RATE_PER_SECOND: f64 = 12.0;
const ROTATION_RATE_PER_SECOND: f64 = 8.0;
const SCRIM_OPACITY: f64 = 0.62;
const EARTH_RADIUS_KM: f64 = 6_371.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeoPoint {
    pub latitude_rad: f64,
    pub longitude_rad: f64,
}

impl GeoPoint {
    pub fn from_degrees(latitude_deg: f64, longitude_deg: f64) -> Self {
        Self {
            latitude_rad: latitude_deg.to_radians(),
            longitude_rad: longitude_deg.to_radians(),
        }
    }

    fn unit_vector(self) -> DVec3 {
        let (sin_latitude, cos_latitude) = self.latitude_rad.sin_cos();
        let (sin_longitude, cos_longitude) = self.longitude_rad.sin_cos();

        DVec3::new(
            cos_latitude * cos_longitude,
            cos_latitude * sin_longitude,
            sin_latitude,
        )
    }

    fn from_unit_vector(vector: DVec3) -> Self {
        Self {
            latitude_rad: vector.z.clamp(-1.0, 1.0).asin(),
            longitude_rad: vector.y.atan2(vector.x),
        }
    }

    pub fn distance_km(self, other: Self) -> f64 {
        self.unit_vector().angle_between(other.unit_vector()) * EARTH_RADIUS_KM
    }
}

/// Looks straight down at `center` with north up.
fn north_up(center: GeoPoint) -> DQuat {
    let toward_viewer = center.unit_vector();
    let (sin_longitude, cos_longitude) = center.longitude_rad.sin_cos();
    let east = DVec3::new(-sin_longitude, cos_longitude, 0.0);
    let north = toward_viewer.cross(east);

    DQuat::from_mat3(&DMat3::from_cols(east, north, toward_viewer).transpose())
}

pub struct Globe {
    openness: Smoothed,
    /// Rotation from Earth-fixed to view axes (x right, y up, z toward the viewer).
    orientation: DQuat,
    /// The spin-in when the globe opens: from, to, and progress from 0 to 1.
    maybe_spin: Option<(DQuat, DQuat)>,
    spin_progress: Smoothed,
    zoom: Smoothed,
    velocity_rad_per_second: DVec2,
    drag_anchor: Option<DVec2>,
    /// While a scroll zoom settles, this place stays under this pointer position.
    maybe_zoom_anchor: Option<(DVec2, GeoPoint)>,
    viewport_size: DVec2,
}

#[derive(Clone, Copy, Debug)]
pub struct GlobeLayout {
    pub center: DVec2,
    pub radius: f64,
}

impl Globe {
    pub fn new(center: GeoPoint) -> Self {
        Self {
            openness: Smoothed::new(0.0, OPEN_RATE_PER_SECOND),
            orientation: north_up(center),
            maybe_spin: None,
            spin_progress: Smoothed::new(1.0, ROTATION_RATE_PER_SECOND),
            zoom: Smoothed::new(MIN_ZOOM, ROTATION_RATE_PER_SECOND),
            velocity_rad_per_second: DVec2::ZERO,
            drag_anchor: None,
            maybe_zoom_anchor: None,
            viewport_size: DVec2::ONE,
        }
    }

    pub fn zoom(&self) -> f64 {
        self.zoom.value()
    }

    pub fn is_open(&self) -> bool {
        self.openness.target() > 0.5
    }

    /// Whether anything of the globe is on screen, including while fading out.
    pub fn is_visible(&self) -> bool {
        self.openness.value() > 1e-3
    }

    pub fn openness(&self) -> f64 {
        self.openness.value()
    }

    pub fn open(&mut self, center: GeoPoint) {
        let start = north_up(GeoPoint {
            longitude_rad: center.longitude_rad + SPIN_IN_RAD,
            ..center
        });

        self.openness.set_target(1.0);
        self.orientation = start;
        self.maybe_spin = Some((start, north_up(center)));
        self.spin_progress.snap(0.0);
        self.spin_progress.set_target(1.0);
        self.zoom.snap(MIN_ZOOM);
    }

    pub fn close(&mut self) {
        self.openness.set_target(0.0);
        self.drag_anchor = None;
    }

    /// Advances animations; returns whether anything is still moving.
    pub fn step(&mut self, seconds: f64) -> bool {
        let is_coasting = self.drag_anchor.is_none()
            && self.velocity_rad_per_second.length() > INERTIA_STOP_RAD_PER_SECOND;

        if is_coasting {
            self.rotate_on_screen(self.velocity_rad_per_second * seconds);
            self.velocity_rad_per_second *= (-seconds * INERTIA_DECAY_PER_SECOND).exp();
        }

        let is_spinning = self.spin_progress.step(seconds);

        if let Some((from, to)) = self.maybe_spin {
            self.orientation = from.slerp(to, self.spin_progress.value());

            if !is_spinning {
                self.maybe_spin = None;
            }
        }

        let is_leveling = self.drag_anchor.is_none() && self.level(seconds);
        let is_zooming = self.zoom.step(seconds);
        let is_animating = [
            self.openness.step(seconds),
            is_spinning,
            is_leveling,
            is_zooming,
        ]
        .contains(&true);

        if let Some((pointer, place)) = self.maybe_zoom_anchor {
            let layout = self.layout(self.viewport_size.x, self.viewport_size.y);

            if let Some(drifted) = self.screen_position(layout, place) {
                self.rotate_on_screen((pointer - drifted) / layout.radius);
            }

            if !is_zooming {
                self.maybe_zoom_anchor = None;
            }
        }

        is_coasting || is_animating
    }

    pub fn layout(&self, viewport_width: f64, viewport_height: f64) -> GlobeLayout {
        let entrance_scale = 0.92 + 0.08 * self.openness.value();

        GlobeLayout {
            center: DVec2::new(viewport_width / 2.0, viewport_height / 2.0 + 10.0),
            radius: viewport_width.min(viewport_height)
                * RADIUS_FRACTION
                * self.zoom.value()
                * entrance_scale,
        }
    }

    /// Rows are the view's right, up and toward-viewer axes in Earth-fixed coordinates.
    fn view_from_earth(&self) -> DMat3 {
        DMat3::from_quat(self.orientation)
    }

    /// The place at the middle of the view.
    pub fn center(&self) -> GeoPoint {
        GeoPoint::from_unit_vector(self.orientation.inverse() * DVec3::Z)
    }

    /// Rolls the view a little toward north-up; returns whether it is still rolling.
    fn level(&mut self, seconds: f64) -> bool {
        let center = self.orientation.inverse() * DVec3::Z;

        if center.z.abs() > (90.0 - LEVELING_POLAR_CAP_DEG).to_radians().sin() {
            return false;
        }

        let north = (DVec3::Z - center * center.z).normalize_or_zero();
        let north_on_screen = self.orientation * north;
        let roll_rad = north_on_screen.x.atan2(north_on_screen.y);

        if roll_rad.abs() < LEVELED_ROLL_RAD {
            return false;
        }

        let blend = 1.0 - (-seconds * LEVELING_RATE_PER_SECOND).exp();

        self.orientation =
            (DQuat::from_rotation_z(roll_rad * blend) * self.orientation).normalize();

        true
    }

    pub fn point_at(&self, layout: GlobeLayout, screen: DVec2) -> Option<GeoPoint> {
        let offset = (screen - layout.center) / layout.radius;
        let radius_squared = offset.length_squared();

        (radius_squared <= 1.0).then(|| {
            let view = DVec3::new(offset.x, -offset.y, (1.0 - radius_squared).sqrt());

            GeoPoint::from_unit_vector(self.view_from_earth().transpose() * view)
        })
    }

    pub fn screen_position(&self, layout: GlobeLayout, point: GeoPoint) -> Option<DVec2> {
        let view = self.view_from_earth() * point.unit_vector();

        (view.z > 0.0).then(|| layout.center + DVec2::new(view.x, -view.y) * layout.radius)
    }

    pub fn begin_drag(&mut self, screen: DVec2) {
        self.drag_anchor = Some(screen);
        self.maybe_zoom_anchor = None;
        self.maybe_spin = None;
        self.spin_progress.snap(1.0);
        self.velocity_rad_per_second = DVec2::ZERO;
    }

    pub fn drag_to(&mut self, screen: DVec2, layout: GlobeLayout, frame_seconds: f64) {
        let Some(anchor) = self.drag_anchor else {
            return;
        };
        let delta_rad = (screen - anchor) / layout.radius;

        self.rotate_on_screen(delta_rad);
        self.velocity_rad_per_second = delta_rad / frame_seconds.max(1.0 / 240.0);
        self.drag_anchor = Some(screen);
    }

    pub fn end_drag(&mut self) {
        self.drag_anchor = None;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag_anchor.is_some()
    }

    /// Zooms toward the place under the pointer, which stays put while the zoom settles.
    pub fn zoom_by_scroll(&mut self, scroll_px: f64, pointer: DVec2, viewport_size: DVec2) {
        self.zoom_by_factor(
            (scroll_px * SCROLL_ZOOM_PER_PIXEL).exp(),
            pointer,
            viewport_size,
        );
    }

    /// Turns the globe by a fraction of the visible span: east and north are positive.
    pub fn pan_by_fraction(
        &mut self,
        east_fraction: f64,
        north_fraction: f64,
        viewport_size: DVec2,
    ) {
        let layout = self.layout(viewport_size.x, viewport_size.y);
        let visible_span_rad = viewport_size.y / layout.radius.max(1.0);

        self.maybe_zoom_anchor = None;
        self.velocity_rad_per_second = DVec2::ZERO;
        self.rotate_on_screen(DVec2::new(-east_fraction, north_fraction) * visible_span_rad);
    }

    /// Zooms by `factor` toward the place under `pointer`.
    pub fn zoom_by_factor(&mut self, factor: f64, pointer: DVec2, viewport_size: DVec2) {
        let layout = self.layout(viewport_size.x, viewport_size.y);

        self.viewport_size = viewport_size;
        self.maybe_zoom_anchor = self
            .point_at(layout, pointer)
            .map(|place| (pointer, place))
            .or(self.maybe_zoom_anchor);
        self.zoom
            .set_target((self.zoom.target() * factor).clamp(MIN_ZOOM, MAX_ZOOM));
    }

    /// Turns the globe so its surface moves on screen by `delta_rad` radians of arc,
    /// x to the right and y downward, like a trackball.
    fn rotate_on_screen(&mut self, delta_rad: DVec2) {
        self.orientation = (DQuat::from_rotation_x(delta_rad.y)
            * DQuat::from_rotation_y(delta_rad.x)
            * self.orientation)
            .normalize();
    }

    pub fn uniforms(
        &self,
        layout: GlobeLayout,
        pixel_scale: f64,
        marker: GeoPoint,
        sun_direction_earth: DVec3,
        overlays: GlobeOverlays,
    ) -> GlobeUniforms {
        let openness = self.openness.value() as f32;

        GlobeUniforms {
            view_from_earth: self
                .view_from_earth()
                .to_cols_array_2d()
                .map(|[x, y, z]| [x as f32, y as f32, z as f32, 0.0]),
            sun_direction_earth: [
                sun_direction_earth.x as f32,
                sun_direction_earth.y as f32,
                sun_direction_earth.z as f32,
                0.0,
            ],
            center_px: [
                (layout.center.x * pixel_scale) as f32,
                (layout.center.y * pixel_scale) as f32,
            ],
            radius_px: (layout.radius * pixel_scale) as f32,
            opacity: openness,
            scrim_opacity: (SCRIM_OPACITY * self.openness.value()) as f32,
            marker_latitude_rad: marker.latitude_rad as f32,
            marker_longitude_rad: marker.longitude_rad as f32,
            marker_opacity: openness,
            map_rect: overlays.map_rect,
            map_opacity: overlays.map_opacity,
            light_pollution_opacity: overlays.light_pollution_opacity,
            padding: [0.0; 2],
        }
    }
}

/// What is drawn over the globe's base map.
#[derive(Clone, Copy, Debug, Default)]
pub struct GlobeOverlays {
    /// The street map's Web Mercator rectangle: left, top, width, height in `0..1`.
    pub map_rect: [f32; 4],
    pub map_opacity: f32,
    pub light_pollution_opacity: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_globe_center_is_under_the_view_center() {
        let zagreb = GeoPoint::from_degrees(45.81, 15.98);
        let mut globe = Globe::new(zagreb);

        globe.open(zagreb);

        for _ in 0..240 {
            globe.step(1.0 / 60.0);
        }

        let layout = globe.layout(1_000.0, 800.0);
        let picked = globe
            .point_at(layout, layout.center)
            .expect("center is on the globe");

        assert!(picked.distance_km(zagreb) < 1.0);

        let east_of_center = globe
            .screen_position(layout, GeoPoint::from_degrees(45.81, 25.0))
            .expect("visible");

        assert!(east_of_center.x > layout.center.x);
    }

    #[test]
    fn dragging_rolls_smoothly_over_the_pole() {
        let start = GeoPoint::from_degrees(70.0, 20.0);
        let mut globe = Globe::new(start);
        let layout = GlobeLayout {
            center: DVec2::new(500.0, 400.0),
            radius: 300.0,
        };
        let centers: Vec<GeoPoint> = (0..120)
            .map(|step| {
                let pointer = DVec2::new(500.0, 400.0 + f64::from(step) * 5.0);

                globe.begin_drag(pointer);
                globe.drag_to(pointer + DVec2::new(0.0, 5.0), layout, 1.0 / 60.0);
                globe.end_drag();
                globe.center()
            })
            .collect();
        let largest_jump_km = centers
            .windows(2)
            .filter_map(|pair| match pair {
                [before, after] => Some(before.distance_km(*after)),
                _ => None,
            })
            .fold(0.0, f64::max);
        let reached_pole = centers
            .iter()
            .any(|center| center.latitude_rad.to_degrees() > 89.0);
        let crossed = centers.last().is_some_and(|center| {
            ((center.longitude_rad.to_degrees() - 20.0).abs() - 180.0).abs() < 1.0
        });

        assert!(reached_pole && crossed, "should pass over the pole");
        assert!(largest_jump_km < 120.0, "jumped {largest_jump_km} km");
    }

    #[test]
    fn the_view_levels_to_north_up() {
        let place = GeoPoint::from_degrees(30.0, 10.0);
        let mut globe = Globe::new(place);

        globe.orientation = DQuat::from_rotation_z(0.6) * globe.orientation;

        for _ in 0..240 {
            globe.step(1.0 / 60.0);
        }

        let north_on_screen = globe.orientation
            * (DVec3::Z - globe.center().unit_vector() * globe.center().unit_vector().z)
                .normalize();

        assert!(north_on_screen.x.abs() < 1e-3);
        assert!(north_on_screen.y > 0.0);
    }
}
