//! Moons of the planets from JPL mean orbital elements, and dwarf planets and
//! asteroids from osculating heliocentric elements.

use std::f64::consts::TAU;

use glam::DVec3;
use serde::{Deserialize, Serialize};

use crate::{
    frames::{equatorial_from_ecliptic_j2000, equatorial_from_right_ascension_declination},
    solar_system::{KM_PER_AU, solve_kepler},
    time::DAYS_PER_JULIAN_YEAR,
};

const SUN_GAUSSIAN_CONSTANT_DEG_PER_DAY: f64 = 0.985_607_668_6;
const DIAMETER_FROM_ABSOLUTE_MAGNITUDE_KM: f64 = 1_329.0;
const MOON_PHASE_COEFFICIENT_MAG_PER_DEG: f64 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum MoonFrame {
    /// Elements referred to a plane with this pole; the node is measured from the plane's
    /// ascending node on the ICRF equator.
    Laplace {
        pole_right_ascension_deg: f64,
        pole_declination_deg: f64,
    },
    /// Elements referred to the J2000 ecliptic and equinox.
    Ecliptic,
}

/// Series fitted to JPL ephemerides that correct a mean-element orbit: along-track
/// longitude (rad), latitude above the orbit plane (rad) and radial ratio.
///
/// Each correction is a Chebyshev polynomial in time plus harmonics of the orbit's mean
/// longitude whose amplitudes are themselves low-order Chebyshev polynomials, which
/// captures both slow drifts and errors in eccentricity and periapsis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrbitCorrection {
    pub start_julian_date_tdb: f64,
    pub segment_days: f64,
    pub polynomial_terms: u8,
    pub harmonic_count: u8,
    pub harmonic_terms: u8,
    /// For each segment, the coefficients of the three corrections, concatenated.
    pub segments: Vec<Vec<f32>>,
}

pub const CORRECTION_COMPONENTS: usize = 3;
const NORMAL_SAMPLE_FRACTION: f64 = 1e-3;

impl OrbitCorrection {
    pub fn terms_per_component(&self) -> usize {
        usize::from(self.polynomial_terms)
            + 2 * usize::from(self.harmonic_count) * usize::from(self.harmonic_terms)
    }

    /// Basis functions at a normalized segment time (-1..1) and mean longitude.
    pub fn basis(&self, local: f64, mean_longitude_rad: f64) -> Vec<f64> {
        let polynomial = chebyshev_terms(local, usize::from(self.polynomial_terms));
        let harmonic_polynomial = chebyshev_terms(local, usize::from(self.harmonic_terms));
        let harmonics = (1..=self.harmonic_count).flat_map(|harmonic| {
            let (sin_angle, cos_angle) = (f64::from(harmonic) * mean_longitude_rad).sin_cos();

            harmonic_polynomial
                .iter()
                .map(move |term| term * cos_angle)
                .chain(harmonic_polynomial.iter().map(move |term| term * sin_angle))
                .collect::<Vec<_>>()
        });

        polynomial.into_iter().chain(harmonics).collect()
    }

    /// Normalized time within its segment, and the segment index, if covered.
    pub fn locate(&self, julian_date_tdb: f64) -> Option<(usize, f64)> {
        let position = (julian_date_tdb - self.start_julian_date_tdb) / self.segment_days;

        (position >= 0.0 && (position as usize) < self.segments.len())
            .then(|| (position.floor() as usize, 2.0 * position.fract() - 1.0))
    }

    /// Longitude, latitude and radial corrections at a time, if covered.
    pub fn evaluate(
        &self,
        julian_date_tdb: f64,
        mean_longitude_rad: f64,
    ) -> Option<[f64; CORRECTION_COMPONENTS]> {
        let (segment, local) = self.locate(julian_date_tdb)?;
        let coefficients = self.segments.get(segment)?;
        let basis = self.basis(local, mean_longitude_rad);
        let terms = self.terms_per_component();

        Some(std::array::from_fn(|component| {
            coefficients
                .get(component * terms..(component + 1) * terms)
                .unwrap_or_default()
                .iter()
                .zip(&basis)
                .map(|(coefficient, value)| f64::from(*coefficient) * value)
                .sum()
        }))
    }
}

/// The first `count` Chebyshev polynomials at `local`.
pub fn chebyshev_terms(local: f64, count: usize) -> Vec<f64> {
    let mut terms = Vec::with_capacity(count);

    for order in 0..count {
        let value = match order {
            0 => 1.0,
            1 => local,
            _ => 2.0 * local * terms[order - 1] - terms[order - 2],
        };

        terms.push(value);
    }

    terms
}

pub fn chebyshev(coefficients: &[f32], local: f64) -> f64 {
    let (sum, _, _) = coefficients.iter().fold(
        (0.0, 1.0, local),
        |(sum, previous, current), coefficient| {
            (
                sum + f64::from(*coefficient) * previous,
                current,
                2.0 * local * current - previous,
            )
        },
    );

    sum
}

/// Unit normal of the orbit traced by `model` around `julian_date_tdb`.
pub fn orbit_normal(model: impl Fn(f64) -> DVec3, julian_date_tdb: f64, period_days: f64) -> DVec3 {
    let step_days = period_days * NORMAL_SAMPLE_FRACTION;

    model(julian_date_tdb)
        .cross(model(julian_date_tdb + step_days))
        .normalize_or_zero()
}

/// Rotates and scales a model position by longitude, latitude and radial corrections.
pub fn apply_correction(
    model: DVec3,
    normal: DVec3,
    [longitude_rad, latitude_rad, radial_ratio]: [f64; 3],
) -> DVec3 {
    let radius = model.length();
    let along = model / radius;
    let in_plane = along * longitude_rad.cos() + normal.cross(along) * longitude_rad.sin();
    let direction = in_plane * latitude_rad.cos() + normal * latitude_rad.sin();

    direction * radius * (1.0 + radial_ratio)
}

/// The corrections that turn `model` into `actual`, the inverse of `apply_correction`.
pub fn correction_between(model: DVec3, normal: DVec3, actual: DVec3) -> [f64; 3] {
    let along = model.normalize();
    let actual_direction = actual.normalize();
    let latitude_rad = actual_direction.dot(normal).clamp(-1.0, 1.0).asin();
    let in_plane = actual_direction - normal * actual_direction.dot(normal);
    let longitude_rad = in_plane.dot(normal.cross(along)).atan2(in_plane.dot(along));

    [
        longitude_rad,
        latitude_rad,
        actual.length() / model.length() - 1.0,
    ]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoonElements {
    pub name: String,
    /// Name of the planet or dwarf planet the moon orbits.
    pub parent: String,
    pub frame: MoonFrame,
    pub epoch_julian_date_tdb: f64,
    pub semi_major_axis_km: f64,
    pub eccentricity: f64,
    pub periapsis_argument_deg: f64,
    pub mean_anomaly_deg: f64,
    pub inclination_deg: f64,
    pub ascending_node_deg: f64,
    pub period_days: f64,
    /// Period over which the line of apsides advances a full turn.
    pub apsidal_period_years: Option<f64>,
    /// Period over which the node regresses a full turn.
    pub nodal_period_years: Option<f64>,
    pub radius_km: f64,
    pub geometric_albedo: f64,
    #[serde(default)]
    pub correction: Option<OrbitCorrection>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MinorPlanetElements {
    pub number: u32,
    pub name: String,
    pub is_dwarf_planet: bool,
    pub epoch_julian_date_tdb: f64,
    pub semi_major_axis_au: f64,
    pub eccentricity: f64,
    pub inclination_deg: f64,
    pub ascending_node_deg: f64,
    pub periapsis_argument_deg: f64,
    pub mean_anomaly_deg: f64,
    pub mean_motion_deg_per_day: f64,
    pub absolute_magnitude: f64,
    pub slope: f64,
    pub radius_km: Option<f64>,
    #[serde(default)]
    pub correction: Option<OrbitCorrection>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SolarSystemData {
    pub moons: Vec<MoonElements>,
    pub minor_planets: Vec<MinorPlanetElements>,
}

/// Position in an orbit plane rotated into a reference frame given by its x, y and pole axes.
fn orbit_position(
    distance: f64,
    true_anomaly_rad: f64,
    periapsis_argument_rad: f64,
    inclination_rad: f64,
    ascending_node_rad: f64,
) -> DVec3 {
    let latitude_argument_rad = periapsis_argument_rad + true_anomaly_rad;
    let (sin_argument, cos_argument) = latitude_argument_rad.sin_cos();
    let (sin_node, cos_node) = ascending_node_rad.sin_cos();
    let (sin_inclination, cos_inclination) = inclination_rad.sin_cos();

    DVec3::new(
        cos_node * cos_argument - sin_node * sin_argument * cos_inclination,
        sin_node * cos_argument + cos_node * sin_argument * cos_inclination,
        sin_argument * sin_inclination,
    ) * distance
}

fn true_anomaly_and_distance(
    mean_anomaly_rad: f64,
    eccentricity: f64,
    semi_major_axis: f64,
) -> (f64, f64) {
    let eccentric_anomaly_rad = solve_kepler(mean_anomaly_rad.rem_euclid(TAU), eccentricity);
    let true_anomaly_rad = 2.0
        * ((1.0 + eccentricity).sqrt() * (eccentric_anomaly_rad / 2.0).sin())
            .atan2((1.0 - eccentricity).sqrt() * (eccentric_anomaly_rad / 2.0).cos());

    (
        true_anomaly_rad,
        semi_major_axis * (1.0 - eccentricity * eccentric_anomaly_rad.cos()),
    )
}

impl MoonElements {
    /// Position relative to the parent body in the J2000 equatorial frame, in km, refined by
    /// the fitted correction where available.
    pub fn planetocentric_km(&self, julian_date_tdb: f64) -> DVec3 {
        let model = self.mean_planetocentric_km(julian_date_tdb);

        let mean_longitude_rad = self.mean_longitude_rad(julian_date_tdb);

        match self
            .correction
            .as_ref()
            .and_then(|correction| correction.evaluate(julian_date_tdb, mean_longitude_rad))
        {
            Some(corrections) => {
                let normal = orbit_normal(
                    |date| self.mean_planetocentric_km(date),
                    julian_date_tdb,
                    self.period_days,
                );

                apply_correction(model, normal, corrections)
            }
            None => model,
        }
    }

    /// Mean longitude in the orbit's reference plane.
    pub fn mean_longitude_rad(&self, julian_date_tdb: f64) -> f64 {
        let days = julian_date_tdb - self.epoch_julian_date_tdb;

        (self.ascending_node_deg
            + self.periapsis_argument_deg
            + self.mean_anomaly_deg
            + 360.0 / self.period_days * days)
            .rem_euclid(360.0)
            .to_radians()
    }

    /// Position from the mean elements alone.
    pub fn mean_planetocentric_km(&self, julian_date_tdb: f64) -> DVec3 {
        let days = julian_date_tdb - self.epoch_julian_date_tdb;
        let years = days / DAYS_PER_JULIAN_YEAR;
        let nodal_rate_deg_per_year = self.nodal_period_years.map_or(0.0, |period| 360.0 / period);
        let apsidal_rate_deg_per_year = self
            .apsidal_period_years
            .map_or(0.0, |period| 360.0 / period);
        let ascending_node_deg = self.ascending_node_deg - nodal_rate_deg_per_year * years;
        let periapsis_longitude_deg = self.ascending_node_deg
            + self.periapsis_argument_deg
            + apsidal_rate_deg_per_year * years;
        let mean_longitude_deg = self.ascending_node_deg
            + self.periapsis_argument_deg
            + self.mean_anomaly_deg
            + 360.0 / self.period_days * days;
        let mean_anomaly_rad = (mean_longitude_deg - periapsis_longitude_deg).to_radians();
        let (true_anomaly_rad, distance_km) =
            true_anomaly_and_distance(mean_anomaly_rad, self.eccentricity, self.semi_major_axis_km);
        let in_frame = orbit_position(
            distance_km,
            true_anomaly_rad,
            (periapsis_longitude_deg - ascending_node_deg).to_radians(),
            self.inclination_deg.to_radians(),
            ascending_node_deg.to_radians(),
        );

        match self.frame {
            MoonFrame::Ecliptic => equatorial_from_ecliptic_j2000(in_frame),
            MoonFrame::Laplace {
                pole_right_ascension_deg,
                pole_declination_deg,
            } => {
                let pole = equatorial_from_right_ascension_declination(
                    pole_right_ascension_deg.to_radians(),
                    pole_declination_deg.to_radians(),
                );
                let node_axis = DVec3::Z.cross(pole).normalize();
                let quadrature_axis = pole.cross(node_axis);

                node_axis * in_frame.x + quadrature_axis * in_frame.y + pole * in_frame.z
            }
        }
    }

    pub fn absolute_magnitude(&self) -> f64 {
        5.0 * (DIAMETER_FROM_ABSOLUTE_MAGNITUDE_KM
            / (2.0 * self.radius_km * self.geometric_albedo.sqrt()))
        .log10()
    }

    pub fn visual_magnitude(
        &self,
        sun_distance_au: f64,
        distance_au: f64,
        phase_angle_rad: f64,
    ) -> f64 {
        self.absolute_magnitude()
            + 5.0 * (sun_distance_au * distance_au).log10()
            + MOON_PHASE_COEFFICIENT_MAG_PER_DEG * phase_angle_rad.to_degrees()
    }
}

impl MinorPlanetElements {
    /// Heliocentric position in the J2000 equatorial frame, in au, refined by the fitted
    /// correction where available.
    pub fn heliocentric_equatorial_au(&self, julian_date_tdb: f64) -> DVec3 {
        let model = self.osculating_heliocentric_au(julian_date_tdb);

        match self
            .correction
            .as_ref()
            .and_then(|correction| correction.evaluate(julian_date_tdb, 0.0))
        {
            Some(corrections) => {
                let period_days = 360.0 / self.mean_motion_deg_per_day.max(1e-6);
                let normal = orbit_normal(
                    |date| self.osculating_heliocentric_au(date),
                    julian_date_tdb,
                    period_days,
                );

                apply_correction(model, normal, corrections)
            }
            None => model,
        }
    }

    /// Heliocentric position from two-body motion with the osculating elements.
    pub fn osculating_heliocentric_au(&self, julian_date_tdb: f64) -> DVec3 {
        let days = julian_date_tdb - self.epoch_julian_date_tdb;
        let mean_motion_deg_per_day = if self.mean_motion_deg_per_day > 0.0 {
            self.mean_motion_deg_per_day
        } else {
            SUN_GAUSSIAN_CONSTANT_DEG_PER_DAY / self.semi_major_axis_au.powf(1.5)
        };
        let mean_anomaly_rad =
            (self.mean_anomaly_deg + mean_motion_deg_per_day * days).to_radians();
        let (true_anomaly_rad, distance_au) =
            true_anomaly_and_distance(mean_anomaly_rad, self.eccentricity, self.semi_major_axis_au);

        equatorial_from_ecliptic_j2000(orbit_position(
            distance_au,
            true_anomaly_rad,
            self.periapsis_argument_deg.to_radians(),
            self.inclination_deg.to_radians(),
            self.ascending_node_deg.to_radians(),
        ))
    }

    /// The IAU H,G magnitude system.
    pub fn visual_magnitude(
        &self,
        sun_distance_au: f64,
        distance_au: f64,
        phase_angle_rad: f64,
    ) -> f64 {
        let half_angle_tangent = (phase_angle_rad / 2.0).tan();
        let first_phase = (-3.33 * half_angle_tangent.powf(0.63)).exp();
        let second_phase = (-1.87 * half_angle_tangent.powf(1.22)).exp();
        let phase_function = (1.0 - self.slope) * first_phase + self.slope * second_phase;

        self.absolute_magnitude + 5.0 * (sun_distance_au * distance_au).log10()
            - 2.5 * phase_function.max(1e-9).log10()
    }

    pub fn radius_km(&self) -> f64 {
        self.radius_km.unwrap_or_else(|| {
            DIAMETER_FROM_ABSOLUTE_MAGNITUDE_KM / 2.0 * 10_f64.powf(-self.absolute_magnitude / 5.0)
                / 0.15_f64.sqrt()
        })
    }
}

/// Whether a moon sits inside its parent's cylindrical shadow.
pub fn is_in_parent_shadow(
    moon_from_parent_km: DVec3,
    sun_from_parent_direction: DVec3,
    parent_radius_km: f64,
) -> bool {
    let along_sun_km = moon_from_parent_km.dot(sun_from_parent_direction);

    along_sun_km < 0.0
        && (moon_from_parent_km - sun_from_parent_direction * along_sun_km).length()
            < parent_radius_km
}

/// Whether the parent's disc hides a moon from the observer.
pub fn is_behind_parent(
    parent_geocentric_km: DVec3,
    moon_geocentric_km: DVec3,
    parent_radius_km: f64,
) -> bool {
    let parent_distance_km = parent_geocentric_km.length();

    moon_geocentric_km.length() > parent_distance_km
        && parent_geocentric_km.angle_between(moon_geocentric_km)
            < (parent_radius_km / parent_distance_km).asin()
}

pub fn au_from_km(distance_km: f64) -> f64 {
    distance_km / KM_PER_AU
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrections_round_trip() {
        let model = DVec3::new(1.0, 2.0, 0.5);
        let normal = model.cross(DVec3::Z).normalize();
        let actual = DVec3::new(1.1, 1.9, 0.6);
        let corrected = apply_correction(model, normal, correction_between(model, normal, actual));

        assert!(corrected.distance(actual) < 1e-12);
    }

    #[test]
    fn chebyshev_series_evaluate() {
        assert!((chebyshev(&[1.0, 2.0, 3.0], 0.5) - (1.0 + 1.0 + 3.0 * -0.5)).abs() < 1e-12);
    }

    #[test]
    fn shadow_and_occultation_geometry() {
        let sun = DVec3::X;

        assert!(is_in_parent_shadow(DVec3::new(-10.0, 0.5, 0.0), sun, 1.0));
        assert!(!is_in_parent_shadow(DVec3::new(10.0, 0.5, 0.0), sun, 1.0));
        assert!(is_behind_parent(
            DVec3::new(1_000.0, 0.0, 0.0),
            DVec3::new(1_002.0, 0.1, 0.0),
            1.0
        ));
        assert!(!is_behind_parent(
            DVec3::new(1_000.0, 0.0, 0.0),
            DVec3::new(998.0, 0.1, 0.0),
            1.0
        ));
    }
}
