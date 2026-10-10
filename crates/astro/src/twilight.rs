//! A fast, low-precision Sun for planning: when it sets, rises and how dark the sky gets.

use glam::DVec3;

use crate::{
    frames::{Observer, SkyOrientation, precession_matrix},
    time::{Epoch, J2000_JULIAN_DATE},
};

const DAYS_PER_JULIAN_CENTURY: f64 = 36_525.0;
const NIGHT_SEARCH_STEP_SECONDS: f64 = 300.0;
const NIGHT_SEARCH_BEFORE_SECONDS: f64 = 18.0 * 3_600.0;
const NIGHT_SEARCH_AFTER_SECONDS: f64 = 36.0 * 3_600.0;
const EDGE_REFINEMENT_STEPS: u32 = 12;

/// Direction of the Sun in the J2000 equatorial frame, good to about 0.01° (Astronomical
/// Almanac low-precision formulae).
pub fn sun_direction_j2000(epoch: Epoch) -> DVec3 {
    let days = epoch.julian_date_tt() - J2000_JULIAN_DATE;
    let mean_longitude_deg = 280.460 + 0.985_647_4 * days;
    let mean_anomaly_rad = (357.528 + 0.985_600_3 * days).to_radians();
    let ecliptic_longitude_rad = (mean_longitude_deg
        + 1.915 * mean_anomaly_rad.sin()
        + 0.020 * (2.0 * mean_anomaly_rad).sin())
    .to_radians();
    let obliquity_rad = (23.439 - 0.000_000_4 * days).to_radians();
    let mean_of_date = DVec3::new(
        ecliptic_longitude_rad.cos(),
        obliquity_rad.cos() * ecliptic_longitude_rad.sin(),
        obliquity_rad.sin() * ecliptic_longitude_rad.sin(),
    );

    precession_matrix(days / DAYS_PER_JULIAN_CENTURY).transpose() * mean_of_date
}

/// Geometric altitude of the Sun's center.
pub fn sun_altitude_rad(epoch: Epoch, observer: Observer) -> f64 {
    SkyOrientation::new(epoch, observer)
        .horizontal_from_j2000_vector(sun_direction_j2000(epoch))
        .z
        .clamp(-1.0, 1.0)
        .asin()
}

fn refine_crossing(observer: Observer, darkness_rad: f64, before: Epoch, after: Epoch) -> Epoch {
    let is_dark_before = sun_altitude_rad(before, observer) < darkness_rad;

    (0..EDGE_REFINEMENT_STEPS)
        .fold((before, after), |(low, high), _| {
            let middle = low.offset_by_seconds((high.unix_seconds() - low.unix_seconds()) / 2.0);
            let is_dark_middle = sun_altitude_rad(middle, observer) < darkness_rad;

            if is_dark_middle == is_dark_before {
                (middle, high)
            } else {
                (low, middle)
            }
        })
        .1
}

/// The stretch of night, with the Sun below `darkness_rad`, that contains `epoch` or comes
/// next; `None` when the Sun stays up or down for the whole search span.
pub fn night_around(epoch: Epoch, observer: Observer, darkness_rad: f64) -> Option<(Epoch, Epoch)> {
    let step_count = ((NIGHT_SEARCH_BEFORE_SECONDS + NIGHT_SEARCH_AFTER_SECONDS)
        / NIGHT_SEARCH_STEP_SECONDS) as u32;
    let samples: Vec<(Epoch, bool)> = (0..=step_count)
        .map(|step| {
            let sample = epoch.offset_by_seconds(
                f64::from(step) * NIGHT_SEARCH_STEP_SECONDS - NIGHT_SEARCH_BEFORE_SECONDS,
            );

            (sample, sun_altitude_rad(sample, observer) < darkness_rad)
        })
        .collect();
    let crossings: Vec<(Epoch, bool)> = samples
        .windows(2)
        .filter_map(|pair| match pair {
            [(before, was_dark), (after, is_dark)] if was_dark != is_dark => Some((
                refine_crossing(observer, darkness_rad, *before, *after),
                *is_dark,
            )),
            _ => None,
        })
        .collect();

    crossings
        .windows(2)
        .filter_map(|pair| match pair {
            [(dusk, true), (dawn, false)] => Some((*dusk, *dawn)),
            _ => None,
        })
        .find(|(_, dawn)| dawn.unix_seconds() > epoch.unix_seconds())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solar_system::{Body, BodyId, SolarSystemEphemeris};

    #[test]
    fn low_precision_sun_matches_the_ephemeris() {
        for julian_date_utc in [2_451_545.0, 2_460_000.25, 2_461_322.5, 2_470_000.75] {
            let epoch = Epoch::from_julian_date_utc(julian_date_utc);
            let orientation = SkyOrientation::new(epoch, Observer::from_degrees(0.0, 0.0, 0.0));
            let exact = SolarSystemEphemeris::new()
                .states(
                    &orientation,
                    &crate::minor_bodies::SolarSystemData::default(),
                )
                .into_iter()
                .find(|state| state.id == BodyId::Major(Body::Sun))
                .expect("sun")
                .direction_j2000;

            assert!(exact.angle_between(sun_direction_j2000(epoch)).to_degrees() < 0.02);
        }
    }

    #[test]
    fn finds_tonight_in_sarajevo() {
        let observer = Observer::from_degrees(43.86, 18.41, 500.0);
        let afternoon = Epoch::from_unix_seconds(1_791_558_000.0);
        let (dusk, dawn) =
            night_around(afternoon, observer, (-6_f64).to_radians()).expect("a night");
        let night_hours = (dawn.unix_seconds() - dusk.unix_seconds()) / 3_600.0;

        assert!(dusk.unix_seconds() > afternoon.unix_seconds());
        assert!(
            (11.0..13.5).contains(&night_hours),
            "night lasts {night_hours} h"
        );
        assert!(sun_altitude_rad(dusk, observer).to_degrees().abs() - 6.0 < 0.05);
    }

    #[test]
    fn there_is_no_night_at_the_pole_in_june() {
        let observer = Observer::from_degrees(89.0, 0.0, 0.0);
        let midsummer = Epoch::from_julian_date_utc(2_461_212.5);

        assert_eq!(
            night_around(midsummer, observer, (-6_f64).to_radians()),
            None
        );
    }
}
