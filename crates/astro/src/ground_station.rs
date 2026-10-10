//! Tools for tracking a satellite from the ground: passes over the observer, the track
//! across the sky and over the Earth, live telemetry and osculating orbital elements.

use std::f64::consts::TAU;

use glam::DVec3;

use crate::{
    Epoch, SkyOrientation,
    satellites::{EARTH_RADIUS_KM, HorizonFrame, Satellite, SatelliteState, is_sunlit},
    twilight::{sun_altitude_rad, sun_direction_j2000},
};

const EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2: f64 = 398_600.441_8;
const SPEED_OF_LIGHT_KM_PER_SECOND: f64 = 299_792.458;
const PASS_SEARCH_STEP_SECONDS: f64 = 20.0;
/// A pass already under way is traced back to its rise, at most this far; high orbits
/// such as GPS stay up for hours.
const MAX_PASS_LOOKBACK_SECONDS: f64 = 86_400.0;
const LOOKBACK_STEP_SECONDS: f64 = 60.0;
const EDGE_REFINEMENT_STEPS: u32 = 12;
const CULMINATION_REFINEMENT_STEPS: u32 = 30;
/// Dark enough to see a sunlit satellite: civil twilight's end.
const VISIBLE_SKY_SUN_ALTITUDE_DEG: f64 = -6.0;

/// One pass of a satellite above the observer's horizon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    pub rise: Epoch,
    pub culmination: Epoch,
    pub set: Epoch,
    pub max_elevation_rad: f64,
    pub rise_azimuth_rad: f64,
    pub set_azimuth_rad: f64,
    /// Sunlit at culmination while the observer's sky is dark: visible by eye.
    pub is_visible: bool,
}

/// Live geometry of a satellite as seen by the observer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Telemetry {
    pub azimuth_rad: f64,
    pub elevation_rad: f64,
    pub range_km: f64,
    pub range_rate_km_per_second: f64,
    /// Received over transmitted frequency, minus one.
    pub doppler_shift: f64,
    pub altitude_km: f64,
    pub speed_km_per_second: f64,
    pub latitude_rad: f64,
    pub longitude_rad: f64,
}

/// Osculating elements of the current orbit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitalElements {
    pub semi_major_axis_km: f64,
    pub eccentricity: f64,
    pub inclination_rad: f64,
    pub period_seconds: f64,
    pub apogee_altitude_km: f64,
    pub perigee_altitude_km: f64,
}

pub fn orbital_elements(state: &SatelliteState) -> Option<OrbitalElements> {
    let position = state.position_km;
    let velocity = state.velocity_km_per_second;
    let radius_km = position.length();
    let inverse_semi_major_axis =
        2.0 / radius_km - velocity.length_squared() / EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2;

    if inverse_semi_major_axis <= 0.0 {
        return None;
    }

    let semi_major_axis_km = 1.0 / inverse_semi_major_axis;
    let angular_momentum = position.cross(velocity);
    let eccentricity_vector = velocity.cross(angular_momentum)
        / EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2
        - position / radius_km;
    let eccentricity = eccentricity_vector.length();

    Some(OrbitalElements {
        semi_major_axis_km,
        eccentricity,
        inclination_rad: (angular_momentum.z / angular_momentum.length())
            .clamp(-1.0, 1.0)
            .acos(),
        period_seconds: TAU
            * (semi_major_axis_km.powi(3) / EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2).sqrt(),
        apogee_altitude_km: semi_major_axis_km * (1.0 + eccentricity) - EARTH_RADIUS_KM,
        perigee_altitude_km: semi_major_axis_km * (1.0 - eccentricity) - EARTH_RADIUS_KM,
    })
}

pub fn telemetry(state: &SatelliteState, frame: &HorizonFrame) -> Telemetry {
    let topocentric = frame.topocentric(state);
    let (latitude_rad, longitude_rad) = frame.ground_point_rad(state);

    Telemetry {
        azimuth_rad: topocentric
            .horizontal
            .x
            .atan2(topocentric.horizontal.y)
            .rem_euclid(TAU),
        elevation_rad: topocentric.horizontal.z.clamp(-1.0, 1.0).asin(),
        range_km: topocentric.range_km,
        range_rate_km_per_second: topocentric.range_rate_km_per_second,
        doppler_shift: -topocentric.range_rate_km_per_second / SPEED_OF_LIGHT_KM_PER_SECOND,
        altitude_km: state.position_km.length() - EARTH_RADIUS_KM,
        speed_km_per_second: state.velocity_km_per_second.length(),
        latitude_rad,
        longitude_rad,
    }
}

/// Footprint half-angle: how far from the sub-satellite point it is above the horizon.
pub fn footprint_radius_rad(altitude_km: f64) -> f64 {
    (EARTH_RADIUS_KM / (EARTH_RADIUS_KM + altitude_km.max(0.0)))
        .clamp(-1.0, 1.0)
        .acos()
}

/// Sampled the satellite's motion relative to one orientation, advancing Earth's rotation.
struct Sampler<'a> {
    satellite: &'a Satellite,
    orientation: &'a SkyOrientation,
    frame: HorizonFrame,
}

impl Sampler<'_> {
    fn state(&self, offset_seconds: f64) -> Option<SatelliteState> {
        self.satellite
            .state_at(self.orientation.epoch.offset_by_seconds(offset_seconds))
    }

    fn horizontal(&self, offset_seconds: f64) -> Option<DVec3> {
        self.state(offset_seconds)
            .map(|state| self.frame.advanced_by(offset_seconds).horizontal(&state))
    }

    fn elevation_sine(&self, offset_seconds: f64) -> f64 {
        self.horizontal(offset_seconds)
            .map_or(-1.0, |horizontal| horizontal.z)
    }

    fn crossing(&self, before: f64, after: f64) -> f64 {
        let is_up_before = self.elevation_sine(before) >= 0.0;

        (0..EDGE_REFINEMENT_STEPS)
            .fold((before, after), |(low, high), _| {
                let middle = f64::midpoint(low, high);

                if (self.elevation_sine(middle) >= 0.0) == is_up_before {
                    (middle, high)
                } else {
                    (low, middle)
                }
            })
            .1
    }

    fn culmination(&self, rise: f64, set: f64) -> f64 {
        let (low, high) = (0..CULMINATION_REFINEMENT_STEPS).fold((rise, set), |(low, high), _| {
            let first = low + (high - low) / 3.0;
            let second = high - (high - low) / 3.0;

            if self.elevation_sine(first) < self.elevation_sine(second) {
                (first, high)
            } else {
                (low, second)
            }
        });

        f64::midpoint(low, high)
    }

    fn azimuth(&self, offset_seconds: f64) -> f64 {
        self.horizontal(offset_seconds).map_or(0.0, |horizontal| {
            horizontal.x.atan2(horizontal.y).rem_euclid(TAU)
        })
    }

    fn pass(&self, rise: f64, set: f64) -> Pass {
        let culmination = self.culmination(rise, set);
        let epoch_at = |offset: f64| self.orientation.epoch.offset_by_seconds(offset);
        let is_sunlit_at_culmination = self.state(culmination).is_some_and(|state| {
            is_sunlit(
                state.position_km,
                self.orientation.precession_nutation * sun_direction_j2000(epoch_at(culmination)),
            )
        });
        let is_sky_dark = sun_altitude_rad(epoch_at(culmination), self.orientation.observer)
            < VISIBLE_SKY_SUN_ALTITUDE_DEG.to_radians();

        Pass {
            rise: epoch_at(rise),
            culmination: epoch_at(culmination),
            set: epoch_at(set),
            max_elevation_rad: self.elevation_sine(culmination).clamp(-1.0, 1.0).asin(),
            rise_azimuth_rad: self.azimuth(rise),
            set_azimuth_rad: self.azimuth(set),
            is_visible: is_sunlit_at_culmination && is_sky_dark,
        }
    }
}

/// Passes that have not yet set, from the one under way (if any) onward, within
/// `span_seconds`. Empty for satellites that never rise or never set.
pub fn predict_passes(
    satellite: &Satellite,
    orientation: &SkyOrientation,
    span_seconds: f64,
    max_count: usize,
) -> Vec<Pass> {
    let sampler = Sampler {
        satellite,
        orientation,
        frame: HorizonFrame::new(orientation),
    };
    let lookback_seconds = if sampler.elevation_sine(0.0) >= 0.0 {
        let lookback_steps = (MAX_PASS_LOOKBACK_SECONDS / LOOKBACK_STEP_SECONDS) as u32;

        (1..=lookback_steps)
            .map(|step| f64::from(step) * LOOKBACK_STEP_SECONDS)
            .find(|seconds_ago| sampler.elevation_sine(-seconds_ago) < 0.0)
            .map_or(0.0, |seconds_ago| seconds_ago + PASS_SEARCH_STEP_SECONDS)
    } else {
        0.0
    };
    let step_count = ((span_seconds + lookback_seconds) / PASS_SEARCH_STEP_SECONDS).ceil() as u32;
    let samples: Vec<(f64, bool)> = (0..=step_count)
        .map(|step| {
            let offset = f64::from(step) * PASS_SEARCH_STEP_SECONDS - lookback_seconds;

            (offset, sampler.elevation_sine(offset) >= 0.0)
        })
        .collect();
    let crossings: Vec<(f64, bool)> = samples
        .windows(2)
        .filter_map(|pair| match pair {
            [(before, was_up), (after, is_up)] if was_up != is_up => {
                Some((sampler.crossing(*before, *after), *is_up))
            }
            _ => None,
        })
        .collect();

    crossings
        .windows(2)
        .filter_map(|pair| match pair {
            [(rise, true), (set, false)] if *set > 0.0 => Some(sampler.pass(*rise, *set)),
            _ => None,
        })
        .take(max_count)
        .collect()
}

/// Azimuth and elevation along a pass, for drawing it on a sky plot.
pub fn pass_track(
    satellite: &Satellite,
    orientation: &SkyOrientation,
    pass: &Pass,
    samples: usize,
) -> Vec<(f64, f64)> {
    let frame = HorizonFrame::new(orientation);
    let start = pass.rise.unix_seconds() - orientation.epoch.unix_seconds();
    let duration = pass.set.unix_seconds() - pass.rise.unix_seconds();

    (0..=samples)
        .filter_map(|sample| {
            let offset = start + duration * sample as f64 / samples.max(1) as f64;
            let state = satellite.state_at(orientation.epoch.offset_by_seconds(offset))?;
            let horizontal = frame.advanced_by(offset).horizontal(&state);

            Some((
                horizontal.x.atan2(horizontal.y).rem_euclid(TAU),
                horizontal.z.clamp(-1.0, 1.0).asin(),
            ))
        })
        .collect()
}

/// Sub-satellite points from `from_seconds` to `to_seconds` around the orientation's epoch.
pub fn ground_track(
    satellite: &Satellite,
    orientation: &SkyOrientation,
    from_seconds: f64,
    to_seconds: f64,
    samples: usize,
) -> Vec<(f64, f64)> {
    let frame = HorizonFrame::new(orientation);

    (0..=samples)
        .filter_map(|sample| {
            let offset =
                from_seconds + (to_seconds - from_seconds) * sample as f64 / samples.max(1) as f64;
            let state = satellite.state_at(orientation.epoch.offset_by_seconds(offset))?;

            Some(frame.advanced_by(offset).ground_point_rad(&state))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Observer, satellites::parse_general_perturbations};

    const ISS_GENERAL_PERTURBATIONS: &str = r#"[{"OBJECT_NAME":"ISS (ZARYA)","OBJECT_ID":"1998-067A","EPOCH":"2026-10-08T12:00:00.000000","MEAN_MOTION":15.5,"ECCENTRICITY":0.0005,"INCLINATION":51.64,"RA_OF_ASC_NODE":120.0,"ARG_OF_PERICENTER":80.0,"MEAN_ANOMALY":280.0,"EPHEMERIS_TYPE":0,"CLASSIFICATION_TYPE":"U","NORAD_CAT_ID":25544,"ELEMENT_SET_NO":999,"REV_AT_EPOCH":50000,"BSTAR":0.0003,"MEAN_MOTION_DDOT":0,"MEAN_MOTION_DOT":0.0002}]"#;

    fn iss() -> Satellite {
        let [iss] = parse_general_perturbations(ISS_GENERAL_PERTURBATIONS)
            .expect("valid json")
            .try_into()
            .expect("one satellite");

        iss
    }

    #[test]
    fn elements_describe_a_low_earth_orbit() {
        let satellite = iss();
        let state = satellite
            .state_at(satellite.element_epoch().offset_by_seconds(600.0))
            .expect("state");
        let elements = orbital_elements(&state).expect("bound orbit");

        assert!((elements.inclination_rad.to_degrees() - 51.64).abs() < 0.2);
        assert!((5_400.0..5_700.0).contains(&elements.period_seconds));
        assert!(elements.eccentricity < 0.01);
        assert!((300.0..500.0).contains(&elements.perigee_altitude_km));
    }

    #[test]
    fn passes_rise_peak_and_set_in_order() {
        let satellite = iss();
        let orientation = SkyOrientation::new(
            satellite.element_epoch().offset_by_seconds(3_600.0),
            Observer::from_degrees(45.8, 15.97, 120.0),
        );
        let passes = predict_passes(&satellite, &orientation, 86_400.0, 10);

        assert!(passes.len() >= 3, "{} passes", passes.len());

        for pass in &passes {
            let duration_minutes = (pass.set.unix_seconds() - pass.rise.unix_seconds()) / 60.0;

            assert!(pass.rise.unix_seconds() < pass.culmination.unix_seconds());
            assert!(pass.culmination.unix_seconds() < pass.set.unix_seconds());
            assert!(
                (0.5..15.0).contains(&duration_minutes),
                "lasts {duration_minutes} min"
            );
            assert!(pass.max_elevation_rad > 0.0);
        }

        let [first_pass, ..] = passes.as_slice() else {
            panic!("passes");
        };
        let track = pass_track(&satellite, &orientation, first_pass, 32);
        let (_, first_elevation_rad) = track.first().copied().expect("track");

        assert!(first_elevation_rad.abs() < 0.01);
    }

    #[test]
    fn a_pass_under_way_is_listed_first() {
        let satellite = iss();
        let observer = Observer::from_degrees(45.8, 15.97, 120.0);
        let search_from = SkyOrientation::new(
            satellite.element_epoch().offset_by_seconds(3_600.0),
            observer,
        );
        let passes = predict_passes(&satellite, &search_from, 86_400.0, 1);
        let [pass] = passes.as_slice() else {
            panic!("one pass");
        };
        let during = SkyOrientation::new(pass.culmination, observer);
        let [current, ..] = predict_passes(&satellite, &during, 86_400.0, 3)
            .as_slice()
            .to_owned()[..]
        else {
            panic!("passes");
        };

        assert!((current.rise.unix_seconds() - pass.rise.unix_seconds()).abs() < 1.0);
    }

    #[test]
    fn telemetry_and_ground_track_are_consistent() {
        let satellite = iss();
        let orientation = SkyOrientation::new(
            satellite.element_epoch().offset_by_seconds(1_200.0),
            Observer::from_degrees(45.8, 15.97, 120.0),
        );
        let state = satellite.state_at(orientation.epoch).expect("state");
        let live = telemetry(&state, &HorizonFrame::new(&orientation));
        let track = ground_track(&satellite, &orientation, 0.0, 0.0, 1);
        let (latitude_rad, longitude_rad) = track.first().copied().expect("point");

        assert!((7.0..8.0).contains(&live.speed_km_per_second));
        assert!(live.range_rate_km_per_second.abs() < 8.0);
        assert!((latitude_rad - live.latitude_rad).abs() < 1e-9);
        assert!((longitude_rad - live.longitude_rad).abs() < 1e-9);
        assert!(live.latitude_rad.to_degrees().abs() <= 52.0);
        assert!((footprint_radius_rad(400.0).to_degrees() - 20.0).abs() < 1.0);
    }
}
