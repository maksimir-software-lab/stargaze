//! Artificial satellites propagated with SGP4 from `CelesTrak` general perturbation data.

use std::f64::consts::PI;

use glam::{DMat3, DVec3};
use thiserror::Error;

use crate::{
    frames::{SkyOrientation, rotation_z},
    time::{DAYS_PER_JULIAN_YEAR, Epoch, J2000_JULIAN_DATE},
};

const MINUTES_PER_DAY: f64 = 1_440.0;
pub const EARTH_RADIUS_KM: f64 = 6_378.137;
const STANDARD_MAGNITUDE_DISTANCE_KM: f64 = 1_000.0;
const DEFAULT_STANDARD_MAGNITUDE: f64 = 4.0;
const ECLIPSED_MAGNITUDE: f64 = 99.0;
const EARTH_ROTATION_RAD_PER_SECOND: f64 = 7.292_115e-5;
const STANDARD_MAGNITUDE_BY_NORAD_ID: [(u64, f64); 3] =
    [(25_544, -1.8), (48_274, -1.1), (20_580, 2.2)];

#[derive(Debug, Error)]
pub enum SatelliteError {
    #[error("invalid general perturbation data: {0}")]
    Json(#[from] serde_json::Error),
}

pub struct Satellite {
    pub name: String,
    pub norad_id: u64,
    pub standard_magnitude: f64,
    epoch: Epoch,
    constants: sgp4::Constants,
}

impl std::fmt::Debug for Satellite {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Satellite")
            .field("name", &self.name)
            .field("norad_id", &self.norad_id)
            .finish_non_exhaustive()
    }
}

/// Position and velocity in the TEME frame of SGP4.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SatelliteState {
    pub position_km: DVec3,
    pub velocity_km_per_second: DVec3,
}

impl SatelliteState {
    /// Straight-line extrapolation, accurate enough over a few seconds.
    #[must_use]
    pub fn advanced_by(&self, seconds: f64) -> Self {
        Self {
            position_km: self.position_km + self.velocity_km_per_second * seconds,
            ..*self
        }
    }
}

/// Cubic Hermite interpolation between two SGP4 states `span_seconds` apart. With
/// two-minute spans the error stays under 2″ for low Earth orbits, well below SGP4's own.
pub fn interpolate_state(
    start: &SatelliteState,
    end: &SatelliteState,
    span_seconds: f64,
    seconds_since_start: f64,
) -> SatelliteState {
    let fraction = seconds_since_start / span_seconds;
    let fraction_squared = fraction * fraction;
    let fraction_cubed = fraction_squared * fraction;
    let start_tangent_km = start.velocity_km_per_second * span_seconds;
    let end_tangent_km = end.velocity_km_per_second * span_seconds;
    let position_km = start.position_km * (2.0 * fraction_cubed - 3.0 * fraction_squared + 1.0)
        + start_tangent_km * (fraction_cubed - 2.0 * fraction_squared + fraction)
        + end.position_km * (3.0 * fraction_squared - 2.0 * fraction_cubed)
        + end_tangent_km * (fraction_cubed - fraction_squared);
    let velocity_km_per_second = (start.position_km * (6.0 * fraction_squared - 6.0 * fraction)
        + start_tangent_km * (3.0 * fraction_squared - 4.0 * fraction + 1.0)
        + end.position_km * (6.0 * fraction - 6.0 * fraction_squared)
        + end_tangent_km * (3.0 * fraction_squared - 2.0 * fraction))
        / span_seconds;

    SatelliteState {
        position_km,
        velocity_km_per_second,
    }
}

/// Precomputed per-frame transform from TEME to the observer's horizon, for culling
/// satellites before the full observation.
#[derive(Clone, Copy, Debug)]
pub struct HorizonFrame {
    horizontal_from_teme: DMat3,
    observer_teme_km: DVec3,
    earth_fixed_from_teme: DMat3,
}

/// Where a satellite is relative to the observer and how fast that is changing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Topocentric {
    /// Unit East-North-Up direction.
    pub horizontal: DVec3,
    pub range_km: f64,
    /// Positive while the satellite moves away.
    pub range_rate_km_per_second: f64,
}

impl HorizonFrame {
    pub fn new(orientation: &SkyOrientation) -> Self {
        let earth_fixed_from_teme = orientation.earth_fixed_from_teme();

        Self {
            horizontal_from_teme: orientation.observer.horizontal_from_earth_fixed()
                * earth_fixed_from_teme,
            observer_teme_km: earth_fixed_from_teme.transpose()
                * orientation.observer.earth_fixed_position_km(),
            earth_fixed_from_teme,
        }
    }

    pub fn topocentric(&self, state: &SatelliteState) -> Topocentric {
        let offset_km = state.position_km - self.observer_teme_km;
        let range_km = offset_km.length();
        let observer_velocity_km_per_second =
            DVec3::Z.cross(self.observer_teme_km) * EARTH_ROTATION_RAD_PER_SECOND;
        let line_of_sight = offset_km / range_km.max(f64::EPSILON);

        Topocentric {
            horizontal: self.horizontal_from_teme * line_of_sight,
            range_km,
            range_rate_km_per_second: (state.velocity_km_per_second
                - observer_velocity_km_per_second)
                .dot(line_of_sight),
        }
    }

    /// Geocentric latitude and longitude of the point beneath the satellite.
    pub fn ground_point_rad(&self, state: &SatelliteState) -> (f64, f64) {
        let earth_fixed = self.earth_fixed_from_teme * state.position_km;

        (
            (earth_fixed.z / earth_fixed.length().max(f64::EPSILON))
                .clamp(-1.0, 1.0)
                .asin(),
            earth_fixed.y.atan2(earth_fixed.x),
        )
    }

    /// Sine of the geometric altitude of a satellite.
    pub fn altitude_sine(&self, state: &SatelliteState) -> f64 {
        self.horizontal(state).z
    }

    /// Unit direction of a satellite in the observer's East-North-Up frame.
    pub fn horizontal(&self, state: &SatelliteState) -> DVec3 {
        (self.horizontal_from_teme * (state.position_km - self.observer_teme_km))
            .normalize_or_zero()
    }

    /// The same frame `seconds` later, after the Earth has turned; far cheaper than a new
    /// orientation when sampling a trail or an orbit.
    #[must_use]
    pub fn advanced_by(&self, seconds: f64) -> Self {
        let turn = rotation_z(EARTH_ROTATION_RAD_PER_SECOND * seconds);

        Self {
            horizontal_from_teme: self.horizontal_from_teme * turn,
            observer_teme_km: turn.transpose() * self.observer_teme_km,
            earth_fixed_from_teme: self.earth_fixed_from_teme * turn,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SatelliteObservation {
    /// Topocentric direction in the J2000 equatorial frame.
    pub direction_j2000: DVec3,
    pub distance_km: f64,
    pub altitude_above_earth_km: f64,
    pub is_sunlit: bool,
    pub visual_magnitude: f64,
    /// How fast the satellite crosses the observer's sky.
    pub angular_speed_rad_per_second: f64,
}

/// Parses `CelesTrak` OMM JSON, skipping element sets SGP4 rejects.
pub fn parse_general_perturbations(json: &str) -> Result<Vec<Satellite>, SatelliteError> {
    let elements: Vec<sgp4::Elements> = serde_json::from_str(json)?;

    Ok(elements
        .into_iter()
        .filter_map(|element_set| {
            let constants = sgp4::Constants::from_elements(&element_set).ok()?;
            let standard_magnitude = STANDARD_MAGNITUDE_BY_NORAD_ID
                .iter()
                .find(|(norad_id, _)| *norad_id == element_set.norad_id)
                .map_or(DEFAULT_STANDARD_MAGNITUDE, |(_, magnitude)| *magnitude);

            Some(Satellite {
                name: element_set
                    .object_name
                    .clone()
                    .unwrap_or_else(|| format!("NORAD {}", element_set.norad_id)),
                norad_id: element_set.norad_id,
                standard_magnitude,
                epoch: Epoch::from_julian_date_utc(
                    J2000_JULIAN_DATE + element_set.epoch() * DAYS_PER_JULIAN_YEAR,
                ),
                constants,
            })
        })
        .collect())
}

impl Satellite {
    pub fn element_epoch(&self) -> Epoch {
        self.epoch
    }

    /// SGP4 state at an epoch, or `None` when SGP4 cannot propagate that far.
    pub fn state_at(&self, epoch: Epoch) -> Option<SatelliteState> {
        let minutes_since_epoch =
            (epoch.julian_date_utc() - self.epoch.julian_date_utc()) * MINUTES_PER_DAY;
        let prediction = self
            .constants
            .propagate(sgp4::MinutesSinceEpoch(minutes_since_epoch))
            .ok()?;

        Some(SatelliteState {
            position_km: DVec3::from_array(prediction.position),
            velocity_km_per_second: DVec3::from_array(prediction.velocity),
        })
    }

    /// Topocentric observation, or `None` when SGP4 cannot propagate to the epoch.
    pub fn observe(
        &self,
        orientation: &SkyOrientation,
        sun_direction_j2000: DVec3,
    ) -> Option<SatelliteObservation> {
        self.state_at(orientation.epoch)
            .map(|state| self.observe_state(&state, orientation, sun_direction_j2000))
    }

    /// Topocentric observation of a known TEME state at the orientation's epoch.
    pub fn observe_state(
        &self,
        state: &SatelliteState,
        orientation: &SkyOrientation,
        sun_direction_j2000: DVec3,
    ) -> SatelliteObservation {
        let teme_position_km = state.position_km;
        let earth_fixed_from_teme = orientation.earth_fixed_from_teme();
        let observer_earth_fixed_km = orientation.observer.earth_fixed_position_km();
        let topocentric_earth_fixed_km =
            earth_fixed_from_teme * teme_position_km - observer_earth_fixed_km;
        let distance_km = topocentric_earth_fixed_km.length();
        let horizontal = orientation.observer.horizontal_from_earth_fixed()
            * (topocentric_earth_fixed_km / distance_km);
        let sun_direction_teme = orientation.precession_nutation * sun_direction_j2000;
        let is_sunlit = is_sunlit(teme_position_km, sun_direction_teme);
        let observer_teme_km = earth_fixed_from_teme.transpose() * observer_earth_fixed_km;
        let phase_angle_rad = sun_direction_teme.angle_between(observer_teme_km - teme_position_km);
        let observer_velocity_km_per_second =
            DVec3::Z.cross(observer_teme_km) * EARTH_ROTATION_RAD_PER_SECOND;
        let relative_velocity_km_per_second =
            state.velocity_km_per_second - observer_velocity_km_per_second;
        let line_of_sight = (teme_position_km - observer_teme_km) / distance_km;
        let crossing_velocity_km_per_second = relative_velocity_km_per_second
            - line_of_sight * relative_velocity_km_per_second.dot(line_of_sight);
        let visual_magnitude = if is_sunlit {
            self.standard_magnitude + 5.0 * (distance_km / STANDARD_MAGNITUDE_DISTANCE_KM).log10()
                - 2.5
                    * (diffuse_sphere_phase(phase_angle_rad) / diffuse_sphere_phase(PI / 2.0))
                        .max(1e-6)
                        .log10()
        } else {
            ECLIPSED_MAGNITUDE
        };

        SatelliteObservation {
            direction_j2000: orientation.j2000_from_horizontal_vector(horizontal),
            distance_km,
            altitude_above_earth_km: teme_position_km.length() - EARTH_RADIUS_KM,
            is_sunlit,
            visual_magnitude,
            angular_speed_rad_per_second: crossing_velocity_km_per_second.length() / distance_km,
        }
    }
}

/// Cylindrical Earth shadow test.
pub fn is_sunlit(position_km: DVec3, sun_direction: DVec3) -> bool {
    let along_sun_km = position_km.dot(sun_direction);

    along_sun_km > 0.0 || (position_km - sun_direction * along_sun_km).length() > EARTH_RADIUS_KM
}

fn diffuse_sphere_phase(phase_angle_rad: f64) -> f64 {
    (phase_angle_rad.sin() + (PI - phase_angle_rad) * phase_angle_rad.cos()) / PI
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::Observer;

    const ISS_GENERAL_PERTURBATIONS: &str = r#"[{"OBJECT_NAME":"ISS (ZARYA)","OBJECT_ID":"1998-067A","EPOCH":"2026-10-08T12:00:00.000000","MEAN_MOTION":15.5,"ECCENTRICITY":0.0005,"INCLINATION":51.64,"RA_OF_ASC_NODE":120.0,"ARG_OF_PERICENTER":80.0,"MEAN_ANOMALY":280.0,"EPHEMERIS_TYPE":0,"CLASSIFICATION_TYPE":"U","NORAD_CAT_ID":25544,"ELEMENT_SET_NO":999,"REV_AT_EPOCH":50000,"BSTAR":0.0003,"MEAN_MOTION_DOT":0.0002,"MEAN_MOTION_DDOT":0}]"#;

    #[test]
    fn propagates_iss_to_low_earth_orbit() {
        let [iss] = parse_general_perturbations(ISS_GENERAL_PERTURBATIONS)
            .expect("valid json")
            .try_into()
            .expect("one satellite");
        let orientation = SkyOrientation::new(
            iss.element_epoch().offset_by_seconds(600.0),
            Observer::from_degrees(45.8, 15.97, 120.0),
        );
        let observation = iss
            .observe(&orientation, DVec3::X)
            .expect("propagation succeeds");

        assert_eq!(iss.standard_magnitude, -1.8);
        assert!((350.0..450.0).contains(&observation.altitude_above_earth_km));
        assert!(observation.distance_km > 350.0);
        assert!((1e-4..0.02).contains(&observation.angular_speed_rad_per_second));
    }

    #[test]
    fn interpolated_states_match_sgp4() {
        let [iss] = parse_general_perturbations(ISS_GENERAL_PERTURBATIONS)
            .expect("valid json")
            .try_into()
            .expect("one satellite");
        let span_seconds = 120.0;
        let start_epoch = iss.element_epoch().offset_by_seconds(3_600.0);
        let start = iss.state_at(start_epoch).expect("start state");
        let end = iss
            .state_at(start_epoch.offset_by_seconds(span_seconds))
            .expect("end state");

        for seconds_since_start in [0.0, 17.0, 60.0, 101.0, 120.0] {
            let exact = iss
                .state_at(start_epoch.offset_by_seconds(seconds_since_start))
                .expect("exact state");
            let interpolated = interpolate_state(&start, &end, span_seconds, seconds_since_start);

            assert!(exact.position_km.distance(interpolated.position_km) < 0.01);
            assert!(
                exact
                    .velocity_km_per_second
                    .distance(interpolated.velocity_km_per_second)
                    < 1e-3
            );
        }
    }

    #[test]
    fn horizon_frame_matches_observation() {
        let [iss] = parse_general_perturbations(ISS_GENERAL_PERTURBATIONS)
            .expect("valid json")
            .try_into()
            .expect("one satellite");

        for offset_seconds in [0.0, 900.0, 2_400.0, 5_000.0] {
            let orientation = SkyOrientation::new(
                iss.element_epoch().offset_by_seconds(offset_seconds),
                Observer::from_degrees(45.8, 15.97, 120.0),
            );
            let state = iss.state_at(orientation.epoch).expect("state");
            let observation = iss.observe_state(&state, &orientation, DVec3::X);
            let expected_sine = (orientation.horizontal_from_j2000 * observation.direction_j2000).z;

            assert!(
                (HorizonFrame::new(&orientation).altitude_sine(&state) - expected_sine).abs()
                    < 1e-9
            );
        }
    }

    #[test]
    fn advancing_a_horizon_frame_follows_the_earth() {
        let [iss] = parse_general_perturbations(ISS_GENERAL_PERTURBATIONS)
            .expect("valid json")
            .try_into()
            .expect("one satellite");
        let observer = Observer::from_degrees(45.8, 15.97, 120.0);
        let epoch = iss.element_epoch().offset_by_seconds(2_400.0);
        let later = epoch.offset_by_seconds(90.0);
        let state = iss.state_at(later).expect("state");
        let exact = HorizonFrame::new(&SkyOrientation::new(later, observer)).horizontal(&state);
        let advanced = HorizonFrame::new(&SkyOrientation::new(epoch, observer))
            .advanced_by(90.0)
            .horizontal(&state);

        assert!(exact.angle_between(advanced) < 1e-5);
    }

    #[test]
    fn shadow_test_detects_night_side() {
        assert!(!is_sunlit(DVec3::new(-7_000.0, 0.0, 0.0), DVec3::X));
        assert!(is_sunlit(DVec3::new(-7_000.0, 7_000.0, 0.0), DVec3::X));
        assert!(is_sunlit(DVec3::new(7_000.0, 0.0, 0.0), DVec3::X));
    }
}
