//! Body orientation from the IAU WGCCRE 2015 rotational elements: the pole
//! direction (α₀, δ₀) and the prime meridian angle W, for texturing discs.

use glam::{DMat3, DVec3};

use crate::{
    solar_system::Body,
    time::{DAYS_PER_JULIAN_CENTURY, Epoch, J2000_JULIAN_DATE},
};

struct RotationalElements {
    pole_right_ascension_deg: f64,
    pole_declination_deg: f64,
    prime_meridian_deg: f64,
}

/// Rotation whose rows are the body-fixed x (prime meridian on the equator), y and z (north pole) axes in J2000.
pub fn body_from_j2000(body: Body, epoch: Epoch) -> DMat3 {
    let days = epoch.julian_date_tt() - J2000_JULIAN_DATE;
    let centuries = days / DAYS_PER_JULIAN_CENTURY;
    let elements = rotational_elements(body, days, centuries);
    let (sin_right_ascension, cos_right_ascension) =
        elements.pole_right_ascension_deg.to_radians().sin_cos();
    let (sin_declination, cos_declination) = elements.pole_declination_deg.to_radians().sin_cos();
    let pole = DVec3::new(
        cos_declination * cos_right_ascension,
        cos_declination * sin_right_ascension,
        sin_declination,
    );
    let ascending_node = DVec3::new(-sin_right_ascension, cos_right_ascension, 0.0);
    let node_quadrature = pole.cross(ascending_node);
    let (sin_meridian, cos_meridian) = elements.prime_meridian_deg.to_radians().sin_cos();
    let prime_meridian = ascending_node * cos_meridian + node_quadrature * sin_meridian;

    DMat3::from_cols(prime_meridian, pole.cross(prime_meridian), pole).transpose()
}

fn sin_deg(angle_deg: f64) -> f64 {
    angle_deg.to_radians().sin()
}

fn cos_deg(angle_deg: f64) -> f64 {
    angle_deg.to_radians().cos()
}

fn rotational_elements(body: Body, days: f64, centuries: f64) -> RotationalElements {
    let elements =
        |pole_right_ascension_deg, pole_declination_deg, prime_meridian_deg| RotationalElements {
            pole_right_ascension_deg,
            pole_declination_deg,
            prime_meridian_deg,
        };

    match body {
        Body::Sun => elements(286.13, 63.87, 84.176 + 14.184_400_0 * days),
        Body::Moon => moon_elements(days, centuries),
        Body::Mercury => elements(
            281.010_3 - 0.032_8 * centuries,
            61.415_5 - 0.004_9 * centuries,
            329.598_8 + 6.138_510_8 * days,
        ),
        Body::Venus => elements(272.76, 67.16, 160.20 - 1.481_368_8 * days),
        Body::Mars => elements(
            317.269_202 - 0.109_275_47 * centuries,
            54.432_516 - 0.058_271_05 * centuries,
            176.049_863 + 350.891_982_443_297 * days,
        ),
        Body::Jupiter => elements(
            268.056_595 - 0.006_499 * centuries,
            64.495_303 + 0.002_413 * centuries,
            284.95 + 870.536_000_0 * days,
        ),
        Body::Saturn => elements(
            40.589 - 0.036 * centuries,
            83.537 - 0.004 * centuries,
            38.90 + 810.793_902_4 * days,
        ),
        Body::Uranus => elements(257.311, -15.175, 203.81 - 501.160_092_8 * days),
        Body::Neptune => {
            let node_deg = 357.85 + 52.316 * centuries;

            elements(
                299.36 + 0.70 * sin_deg(node_deg),
                43.46 - 0.51 * cos_deg(node_deg),
                249.978 + 541.139_775_7 * days - 0.48 * sin_deg(node_deg),
            )
        }
    }
}

/// The Moon's orientation including the main physical libration terms.
fn moon_elements(days: f64, centuries: f64) -> RotationalElements {
    let lunar_arguments_deg = [
        125.045 - 0.052_992_1 * days,
        250.089 - 0.105_984_2 * days,
        260.008 + 13.012_000_9 * days,
        176.625 + 13.340_715_4 * days,
        357.529 + 0.985_600_3 * days,
        311.589 + 26.405_708_4 * days,
        134.963 + 13.064_993_0 * days,
        276.617 + 0.328_714_6 * days,
        34.226 + 1.748_487_7 * days,
        15.134 - 0.158_976_3 * days,
        119.743 + 0.003_609_6 * days,
        239.961 + 0.164_357_3 * days,
        25.053 + 12.959_008_8 * days,
    ];
    let weighted = |coefficients: [f64; 13], term: fn(f64) -> f64| -> f64 {
        coefficients
            .iter()
            .zip(lunar_arguments_deg)
            .map(|(coefficient, argument_deg)| coefficient * term(argument_deg))
            .sum()
    };

    RotationalElements {
        pole_right_ascension_deg: 269.994_9
            + 0.003_1 * centuries
            + weighted(
                [
                    -3.878_7, -0.120_4, 0.070_0, -0.017_2, 0.0, 0.007_2, 0.0, 0.0, 0.0, -0.005_2,
                    0.0, 0.0, 0.004_3,
                ],
                sin_deg,
            ),
        pole_declination_deg: 66.539_2
            + 0.013_0 * centuries
            + weighted(
                [
                    1.541_9, 0.023_9, -0.027_8, 0.006_8, 0.0, -0.002_9, 0.000_9, 0.0, 0.0, 0.000_8,
                    0.0, 0.0, -0.000_9,
                ],
                cos_deg,
            ),
        prime_meridian_deg: 38.321_3 + 13.176_358_15 * days - 1.4e-12 * days * days
            + weighted(
                [
                    3.561_0, 0.120_8, -0.064_2, 0.015_8, 0.025_2, -0.006_6, -0.004_7, -0.004_6,
                    0.002_8, 0.005_2, 0.004_0, 0.001_9, -0.004_4,
                ],
                sin_deg,
            ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SkyOrientation,
        frames::Observer,
        minor_bodies::SolarSystemData,
        solar_system::{BodyId, SolarSystemEphemeris},
    };

    #[test]
    fn the_moon_keeps_its_near_side_toward_earth() {
        for days in [0.0, 7.3, 13.9, 21.0, 400.0, 9_500.0] {
            let epoch = Epoch::from_julian_date_utc(2_461_322.5 + days);
            let orientation = SkyOrientation::new(epoch, Observer::from_degrees(0.0, 0.0, 0.0));
            let moon = SolarSystemEphemeris::new()
                .states(&orientation, &SolarSystemData::default())
                .into_iter()
                .find(|state| state.id == BodyId::Major(Body::Moon))
                .expect("moon state");
            let toward_earth = body_from_j2000(Body::Moon, epoch) * -moon.direction_j2000;
            let sub_earth_longitude_deg = toward_earth.y.atan2(toward_earth.x).to_degrees();
            let sub_earth_latitude_deg = toward_earth.z.asin().to_degrees();

            assert!(
                sub_earth_longitude_deg.abs() < 9.0,
                "longitude {sub_earth_longitude_deg}"
            );
            assert!(
                sub_earth_latitude_deg.abs() < 8.0,
                "latitude {sub_earth_latitude_deg}"
            );
        }
    }

    #[test]
    fn rotation_is_orthonormal() {
        let rotation = body_from_j2000(Body::Saturn, Epoch::J2000);

        assert!((rotation * rotation.transpose()).abs_diff_eq(DMat3::IDENTITY, 1e-12));
    }
}
