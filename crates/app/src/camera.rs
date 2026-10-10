//! View direction and the CPU mirror of the GPU stereographic projection,
//! used for labels, picking and pointer interaction.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use glam::{DMat2, DMat3, DQuat, DVec2, DVec3};
use stargaze_astro::frames::{
    apply_refraction, azimuth_altitude_rad, horizontal_from_azimuth_altitude,
};

const MIN_FIELD_OF_VIEW_RAD: f64 = 0.000_5;
const MAX_FIELD_OF_VIEW_RAD: f64 = 3.6;
const MAX_ALTITUDE_RAD: f64 = FRAC_PI_2;
const BEHIND_VIEWER_LIMIT: f64 = -0.9;
const ANCHOR_ITERATIONS: usize = 8;
const ANCHOR_TOLERANCE_PX: f64 = 0.01;
const ANCHOR_DERIVATIVE_STEP_RAD: f64 = 1e-6;
const ANCHOR_DAMPING: f64 = 1e-9;
/// Largest change in azimuth or altitude per solver step.
const MAX_ANCHOR_STEP_RAD: f64 = 0.35;
/// Largest turn one drag event may make with the exact solver; dragging straight through the
/// zenith would need an instant half turn, so such events turn like a trackball instead.
const MAX_DRAG_AZIMUTH_TURN_RAD: f64 = 0.3;
const MAX_DRAG_ALTITUDE_TURN_RAD: f64 = 0.1;
const MAX_DRAG_MISS_PX: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// From north towards east.
    pub azimuth_rad: f64,
    pub altitude_rad: f64,
    /// Vertical field of view.
    pub field_of_view_rad: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width_px: f64,
    pub height_px: f64,
    /// Physical pixels per logical pixel.
    pub pixel_scale: f64,
}

impl Camera {
    pub fn new(azimuth_rad: f64, altitude_rad: f64, field_of_view_rad: f64) -> Self {
        Self {
            azimuth_rad: azimuth_rad.rem_euclid(TAU),
            altitude_rad: altitude_rad.clamp(-MAX_ALTITUDE_RAD, MAX_ALTITUDE_RAD),
            field_of_view_rad: field_of_view_rad
                .clamp(MIN_FIELD_OF_VIEW_RAD, MAX_FIELD_OF_VIEW_RAD),
        }
    }

    /// Rows are the camera's right, up and forward axes in East-North-Up coordinates.
    pub fn camera_from_horizontal(&self) -> DMat3 {
        let forward = horizontal_from_azimuth_altitude(self.azimuth_rad, self.altitude_rad);
        let right = DVec3::new(self.azimuth_rad.cos(), -self.azimuth_rad.sin(), 0.0);
        let up = right.cross(forward);

        DMat3::from_cols(right, up, forward).transpose()
    }

    pub fn look_at(&mut self, horizontal: DVec3) {
        let (azimuth_rad, altitude_rad) = azimuth_altitude_rad(horizontal);

        *self = Self::new(azimuth_rad, altitude_rad, self.field_of_view_rad);
    }

    /// Moves smoothly towards a direction; returns whether it is within
    /// `arrival_threshold_rad` and has snapped onto it.
    pub fn approach(&mut self, horizontal: DVec3, blend: f64, arrival_threshold_rad: f64) -> bool {
        let (target_azimuth_rad, target_altitude_rad) = azimuth_altitude_rad(horizontal);
        let azimuth_difference_rad =
            (target_azimuth_rad - self.azimuth_rad + PI).rem_euclid(TAU) - PI;
        let altitude_difference_rad = target_altitude_rad - self.altitude_rad;
        let is_arrived = azimuth_difference_rad
            .abs()
            .max(altitude_difference_rad.abs())
            < arrival_threshold_rad;

        if is_arrived {
            self.look_at(horizontal);
        } else {
            *self = Self::new(
                self.azimuth_rad + azimuth_difference_rad * blend,
                self.altitude_rad + altitude_difference_rad * blend,
                self.field_of_view_rad,
            );
        }

        is_arrived
    }

    /// Rotates the view so that `horizontal` appears under `point`, or as close to it as the
    /// zenith and nadir allow.
    ///
    /// Solved in screen space with damped Gauss-Newton steps on azimuth and altitude. Azimuth
    /// is undefined at the zenith, so matching angles directly makes the view spin there;
    /// matching pixels turns it smoothly around the zenith instead.
    pub fn anchor(&mut self, horizontal: DVec3, point: DVec2, viewport: Viewport) {
        for _ in 0..ANCHOR_ITERATIONS {
            let Some(error) = self.screen_error(horizontal, point, viewport) else {
                return;
            };

            if error.length() < ANCHOR_TOLERANCE_PX {
                return;
            }

            let altitude_step_rad =
                if self.altitude_rad + ANCHOR_DERIVATIVE_STEP_RAD > MAX_ALTITUDE_RAD {
                    -ANCHOR_DERIVATIVE_STEP_RAD
                } else {
                    ANCHOR_DERIVATIVE_STEP_RAD
                };
            let (Some(azimuth_moved), Some(altitude_moved)) = (
                Self::new(
                    self.azimuth_rad + ANCHOR_DERIVATIVE_STEP_RAD,
                    self.altitude_rad,
                    self.field_of_view_rad,
                )
                .screen_error(horizontal, point, viewport),
                Self::new(
                    self.azimuth_rad,
                    self.altitude_rad + altitude_step_rad,
                    self.field_of_view_rad,
                )
                .screen_error(horizontal, point, viewport),
            ) else {
                return;
            };
            let azimuth_column = (azimuth_moved - error) / ANCHOR_DERIVATIVE_STEP_RAD;
            let altitude_column = (altitude_moved - error) / altitude_step_rad;
            let normal = DMat2::from_cols(
                DVec2::new(
                    azimuth_column.dot(azimuth_column),
                    azimuth_column.dot(altitude_column),
                ),
                DVec2::new(
                    azimuth_column.dot(altitude_column),
                    altitude_column.dot(altitude_column),
                ),
            );
            let damping = ANCHOR_DAMPING * (normal.x_axis.x + normal.y_axis.y).max(1.0);
            let damped = normal + DMat2::from_diagonal(DVec2::splat(damping));
            let gradient = DVec2::new(azimuth_column.dot(error), altitude_column.dot(error));
            let step = -(damped.inverse() * gradient);
            let limited_step = step * (MAX_ANCHOR_STEP_RAD / step.abs().max_element()).min(1.0);

            *self = Self::new(
                self.azimuth_rad + limited_step.x,
                self.altitude_rad + limited_step.y,
                self.field_of_view_rad,
            );
        }
    }

    /// Turns the view so the sky under `previous_point` moves to `point`. Exact where possible;
    /// near the zenith, where an exact match can need a sudden half turn, it turns like a
    /// trackball instead.
    pub fn drag(&mut self, previous_point: DVec2, point: DVec2, viewport: Viewport) {
        let grabbed =
            Projection::new(*self, viewport, DMat3::IDENTITY, false).unproject(previous_point);
        let solved = {
            let mut candidate = *self;

            candidate.anchor(grabbed, point, viewport);
            candidate
        };
        let azimuth_turn_rad =
            ((solved.azimuth_rad - self.azimuth_rad + PI).rem_euclid(TAU) - PI).abs();
        let altitude_turn_rad = (solved.altitude_rad - self.altitude_rad).abs();
        let is_exact = solved
            .screen_error(grabbed, point, viewport)
            .is_some_and(|error| error.length() < MAX_DRAG_MISS_PX)
            && azimuth_turn_rad < MAX_DRAG_AZIMUTH_TURN_RAD
            && altitude_turn_rad < MAX_DRAG_ALTITUDE_TURN_RAD;

        if is_exact {
            *self = solved;
        } else {
            self.turn_like_trackball(previous_point, point, viewport);
        }
    }

    /// Azimuth comes from the camera's right axis, which stays well defined at the zenith, so
    /// the view turns smoothly around it; the view stops at the zenith rather than tipping over.
    fn turn_like_trackball(&mut self, previous_point: DVec2, point: DVec2, viewport: Viewport) {
        let projection = Projection::new(*self, viewport, DMat3::IDENTITY, false);
        let rotation = DQuat::from_rotation_arc(
            projection.unproject(point),
            projection.unproject(previous_point),
        );
        let horizontal_from_camera = self.camera_from_horizontal().transpose();
        let right = rotation * horizontal_from_camera.x_axis;
        let forward = rotation * horizontal_from_camera.z_axis;
        let right_horizontal = DVec2::new(right.x, right.y);

        if right_horizontal.length_squared() < f64::EPSILON {
            return;
        }

        let azimuth_rad = (-right_horizontal.y).atan2(right_horizontal.x);
        let facing = DVec2::new(azimuth_rad.sin(), azimuth_rad.cos());
        let is_tipping_over = DVec2::new(forward.x, forward.y).dot(facing) < 0.0;
        let altitude_rad = if is_tipping_over {
            forward.z.signum() * MAX_ALTITUDE_RAD
        } else {
            forward.z.clamp(-1.0, 1.0).asin()
        };

        *self = Self::new(azimuth_rad, altitude_rad, self.field_of_view_rad);
    }

    fn screen_error(&self, horizontal: DVec3, point: DVec2, viewport: Viewport) -> Option<DVec2> {
        Projection::new(*self, viewport, DMat3::IDENTITY, false)
            .project_horizontal(horizontal)
            .map(|projected| projected - point)
    }

    #[cfg(test)]
    pub fn zoom_around(&mut self, factor: f64, point: DVec2, viewport: Viewport) {
        let anchored = Projection::new(*self, viewport, DMat3::IDENTITY, false).unproject(point);

        self.set_field_of_view_around(self.field_of_view_rad / factor, anchored, point, viewport);
    }

    /// Changes the field of view while keeping `horizontal` under `point`.
    pub fn set_field_of_view_around(
        &mut self,
        field_of_view_rad: f64,
        horizontal: DVec3,
        point: DVec2,
        viewport: Viewport,
    ) {
        self.field_of_view_rad = clamp_field_of_view(field_of_view_rad);
        self.anchor(horizontal, point, viewport);
    }

    pub fn pan(&mut self, azimuth_delta_rad: f64, altitude_delta_rad: f64) {
        *self = Self::new(
            self.azimuth_rad + azimuth_delta_rad,
            self.altitude_rad + altitude_delta_rad,
            self.field_of_view_rad,
        );
    }
}

/// Stereographic projection centered on the camera, in logical pixels with the origin at the top left.
#[derive(Clone, Copy, Debug)]
pub struct Projection {
    camera_from_horizontal: DMat3,
    horizontal_from_j2000: DMat3,
    scale_px: f64,
    viewport: Viewport,
    is_refraction_enabled: bool,
}

impl Projection {
    pub fn new(
        camera: Camera,
        viewport: Viewport,
        horizontal_from_j2000: DMat3,
        is_refraction_enabled: bool,
    ) -> Self {
        Self {
            camera_from_horizontal: camera.camera_from_horizontal(),
            horizontal_from_j2000,
            scale_px: projection_scale(camera.field_of_view_rad, viewport.height_px),
            viewport,
            is_refraction_enabled,
        }
    }

    pub fn camera_from_horizontal(&self) -> DMat3 {
        self.camera_from_horizontal
    }

    pub fn scale_px(&self) -> f64 {
        self.scale_px
    }

    /// Apparent (refracted) horizontal direction of a J2000 direction.
    pub fn apparent_horizontal(&self, j2000: DVec3) -> DVec3 {
        let horizontal = self.horizontal_from_j2000 * j2000;

        if self.is_refraction_enabled {
            apply_refraction(horizontal)
        } else {
            horizontal
        }
    }

    pub fn project_horizontal(&self, horizontal: DVec3) -> Option<DVec2> {
        let camera = self.camera_from_horizontal * horizontal;

        (camera.z > BEHIND_VIEWER_LIMIT).then(|| {
            let screen = DVec2::new(camera.x, camera.y) / (1.0 + camera.z) * self.scale_px;

            DVec2::new(
                self.viewport.width_px / 2.0 + screen.x,
                self.viewport.height_px / 2.0 - screen.y,
            )
        })
    }

    pub fn unproject(&self, point: DVec2) -> DVec3 {
        let stereographic = DVec2::new(
            point.x - self.viewport.width_px / 2.0,
            self.viewport.height_px / 2.0 - point.y,
        ) / self.scale_px;
        let radius_squared = stereographic.length_squared();
        let camera = DVec3::new(
            2.0 * stereographic.x,
            2.0 * stereographic.y,
            1.0 - radius_squared,
        ) / (1.0 + radius_squared);

        self.camera_from_horizontal.transpose() * camera
    }

    pub fn pixels_per_radian(&self, horizontal: DVec3) -> f64 {
        let camera = self.camera_from_horizontal * horizontal;

        self.scale_px / (1.0 + camera.z).max(1e-4)
    }

    pub fn is_on_screen(&self, point: DVec2, margin_px: f64) -> bool {
        (-margin_px..=self.viewport.width_px + margin_px).contains(&point.x)
            && (-margin_px..=self.viewport.height_px + margin_px).contains(&point.y)
    }
}

pub fn clamp_field_of_view(field_of_view_rad: f64) -> f64 {
    field_of_view_rad.clamp(MIN_FIELD_OF_VIEW_RAD, MAX_FIELD_OF_VIEW_RAD)
}

/// Pixels per unit of `tan(angle / 2)`, so that the field of view spans the viewport height.
pub fn projection_scale(field_of_view_rad: f64, height_px: f64) -> f64 {
    height_px / (2.0 * (field_of_view_rad / 4.0).tan())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: Viewport = Viewport {
        width_px: 1_200.0,
        height_px: 800.0,
        pixel_scale: 2.0,
    };

    #[test]
    fn view_center_projects_to_screen_center() {
        let camera = Camera::new(1.0, 0.4, 1.2);
        let projection = Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false);
        let center = projection
            .project_horizontal(horizontal_from_azimuth_altitude(1.0, 0.4))
            .expect("center is visible");

        assert!(center.distance(DVec2::new(600.0, 400.0)) < 1e-9);
    }

    #[test]
    fn field_of_view_spans_viewport_height() {
        let camera = Camera::new(0.0, 0.0, 1.0);
        let projection = Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false);
        let top = projection
            .project_horizontal(horizontal_from_azimuth_altitude(0.0, 0.5))
            .expect("top edge is visible");

        assert!(top.y.abs() < 1e-9);
    }

    #[test]
    fn unproject_inverts_project() {
        let camera = Camera::new(2.0, 0.7, 1.4);
        let projection = Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false);
        let direction = horizontal_from_azimuth_altitude(2.3, 0.5);
        let point = projection.project_horizontal(direction).expect("visible");

        assert!(projection.unproject(point).distance(direction) < 1e-9);
    }

    #[test]
    fn east_is_to_the_right_when_facing_north() {
        let camera = Camera::new(0.0, 0.0, 1.0);
        let projection = Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false);
        let east_of_north = projection
            .project_horizontal(horizontal_from_azimuth_altitude(0.2, 0.0))
            .expect("visible");

        assert!(east_of_north.x > 600.0);
    }

    #[test]
    fn dragging_keeps_the_sky_under_the_pointer() {
        let mut camera = Camera::new(0.4, 0.3, 1.2);
        let start_point = DVec2::new(500.0, 300.0);
        let grabbed =
            Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false).unproject(start_point);

        for step in 1..=10 {
            let previous_point =
                start_point + DVec2::new(f64::from(step - 1) * 8.0, f64::from(step - 1) * 3.0);
            let point = start_point + DVec2::new(f64::from(step) * 8.0, f64::from(step) * 3.0);

            camera.drag(previous_point, point, VIEWPORT);

            let projected = Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false)
                .project_horizontal(grabbed)
                .expect("visible");

            assert!(
                projected.distance(point) < 2.0,
                "step {step} misses by {}",
                projected.distance(point)
            );
        }
    }

    #[test]
    fn dragging_across_the_zenith_turns_smoothly() {
        let mut camera = Camera::new(0.4, 80_f64.to_radians(), 1.2);
        let start_point = DVec2::new(600.0, 200.0);

        for step in 1..=60 {
            let previous_point =
                start_point + DVec2::new(f64::from(step - 1) * 10.0, f64::from(step - 1) * 6.0);
            let point = start_point + DVec2::new(f64::from(step) * 10.0, f64::from(step) * 6.0);
            let before = camera;

            camera.drag(previous_point, point, VIEWPORT);

            let azimuth_change_rad =
                ((camera.azimuth_rad - before.azimuth_rad + PI).rem_euclid(TAU) - PI).abs();
            let altitude_change_rad = (camera.altitude_rad - before.altitude_rad).abs();

            assert!(
                azimuth_change_rad < MAX_DRAG_AZIMUTH_TURN_RAD,
                "step {step} spins by {azimuth_change_rad}"
            );
            assert!(
                altitude_change_rad < MAX_DRAG_ALTITUDE_TURN_RAD,
                "step {step} tilts by {altitude_change_rad}"
            );
            assert!(camera.altitude_rad <= FRAC_PI_2);
        }
    }

    #[test]
    fn the_view_can_look_straight_up() {
        let mut camera = Camera::new(1.0, 1.0, 1.2);

        camera.look_at(DVec3::Z);

        let center = Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false)
            .project_horizontal(DVec3::Z)
            .expect("zenith is visible");

        assert!(center.distance(DVec2::new(600.0, 400.0)) < 1e-6);
    }

    #[test]
    fn anchoring_keeps_direction_under_pointer() {
        let mut camera = Camera::new(0.5, 0.3, 1.2);
        let point = DVec2::new(900.0, 250.0);
        let anchored = Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false).unproject(point);

        camera.zoom_around(1.5, point, VIEWPORT);

        let projected = Projection::new(camera, VIEWPORT, DMat3::IDENTITY, false)
            .project_horizontal(anchored)
            .expect("visible");

        assert!(projected.distance(point) < 0.5);
    }
}
