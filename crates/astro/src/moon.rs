//! Geocentric lunar position from the truncated ELP-2000/82 series given by
//! Meeus, "Astronomical Algorithms", chapter 47. Accurate to roughly 10
//! arcseconds in longitude and 4 arcseconds in latitude.

use glam::DVec3;

use crate::frames::mean_obliquity_rad;

const MEAN_DISTANCE_KM: f64 = 385_000.56;
const SERIES_UNITS_PER_DEGREE: f64 = 1_000_000.0;
const SERIES_UNITS_PER_KM: f64 = 1_000.0;

/// Multipliers of D, M, M', F followed by the longitude (sine) and distance (cosine) coefficients.
const LONGITUDE_DISTANCE_TERMS: [(i8, i8, i8, i8, f64, f64); 60] = [
    (0, 0, 1, 0, 6_288_774.0, -20_905_355.0),
    (2, 0, -1, 0, 1_274_027.0, -3_699_111.0),
    (2, 0, 0, 0, 658_314.0, -2_955_968.0),
    (0, 0, 2, 0, 213_618.0, -569_925.0),
    (0, 1, 0, 0, -185_116.0, 48_888.0),
    (0, 0, 0, 2, -114_332.0, -3_149.0),
    (2, 0, -2, 0, 58_793.0, 246_158.0),
    (2, -1, -1, 0, 57_066.0, -152_138.0),
    (2, 0, 1, 0, 53_322.0, -170_733.0),
    (2, -1, 0, 0, 45_758.0, -204_586.0),
    (0, 1, -1, 0, -40_923.0, -129_620.0),
    (1, 0, 0, 0, -34_720.0, 108_743.0),
    (0, 1, 1, 0, -30_383.0, 104_755.0),
    (2, 0, 0, -2, 15_327.0, 10_321.0),
    (0, 0, 1, 2, -12_528.0, 0.0),
    (0, 0, 1, -2, 10_980.0, 79_661.0),
    (4, 0, -1, 0, 10_675.0, -34_782.0),
    (0, 0, 3, 0, 10_034.0, -23_210.0),
    (4, 0, -2, 0, 8_548.0, -21_636.0),
    (2, 1, -1, 0, -7_888.0, 24_208.0),
    (2, 1, 0, 0, -6_766.0, 30_824.0),
    (1, 0, -1, 0, -5_163.0, -8_379.0),
    (1, 1, 0, 0, 4_987.0, -16_675.0),
    (2, -1, 1, 0, 4_036.0, -12_831.0),
    (2, 0, 2, 0, 3_994.0, -10_445.0),
    (4, 0, 0, 0, 3_861.0, -11_650.0),
    (2, 0, -3, 0, 3_665.0, 14_403.0),
    (0, 1, -2, 0, -2_689.0, -7_003.0),
    (2, 0, -1, 2, -2_602.0, 0.0),
    (2, -1, -2, 0, 2_390.0, 10_056.0),
    (1, 0, 1, 0, -2_348.0, 6_322.0),
    (2, -2, 0, 0, 2_236.0, -9_884.0),
    (0, 1, 2, 0, -2_120.0, 5_751.0),
    (0, 2, 0, 0, -2_069.0, 0.0),
    (2, -2, -1, 0, 2_048.0, -4_950.0),
    (2, 0, 1, -2, -1_773.0, 4_130.0),
    (2, 0, 0, 2, -1_595.0, 0.0),
    (4, -1, -1, 0, 1_215.0, -3_958.0),
    (0, 0, 2, 2, -1_110.0, 0.0),
    (3, 0, -1, 0, -892.0, 3_258.0),
    (2, 1, 1, 0, -810.0, 2_616.0),
    (4, -1, -2, 0, 759.0, -1_897.0),
    (0, 2, -1, 0, -713.0, -2_117.0),
    (2, 2, -1, 0, -700.0, 2_354.0),
    (2, 1, -2, 0, 691.0, 0.0),
    (2, -1, 0, -2, 596.0, 0.0),
    (4, 0, 1, 0, 549.0, -1_423.0),
    (0, 0, 4, 0, 537.0, -1_117.0),
    (4, -1, 0, 0, 520.0, -1_571.0),
    (1, 0, -2, 0, -487.0, -1_739.0),
    (2, 1, 0, -2, -399.0, 0.0),
    (0, 0, 2, -2, -381.0, -4_421.0),
    (1, 1, 1, 0, 351.0, 0.0),
    (3, 0, -2, 0, -340.0, 0.0),
    (4, 0, -3, 0, 330.0, 0.0),
    (2, -1, 2, 0, 327.0, 0.0),
    (0, 2, 1, 0, -323.0, 1_165.0),
    (1, 1, -1, 0, 299.0, 0.0),
    (2, 0, 3, 0, 294.0, 0.0),
    (2, 0, -1, -2, 0.0, 8_752.0),
];

/// Multipliers of D, M, M', F followed by the latitude (sine) coefficient.
const LATITUDE_TERMS: [(i8, i8, i8, i8, f64); 30] = [
    (0, 0, 0, 1, 5_128_122.0),
    (0, 0, 1, 1, 280_602.0),
    (0, 0, 1, -1, 277_693.0),
    (2, 0, 0, -1, 173_237.0),
    (2, 0, -1, 1, 55_413.0),
    (2, 0, -1, -1, 46_271.0),
    (2, 0, 0, 1, 32_573.0),
    (0, 0, 2, 1, 17_198.0),
    (2, 0, 1, -1, 9_266.0),
    (0, 0, 2, -1, 8_822.0),
    (2, -1, 0, -1, 8_216.0),
    (2, 0, -2, -1, 4_324.0),
    (2, 0, 1, 1, 4_200.0),
    (2, 1, 0, -1, -3_359.0),
    (2, -1, -1, 1, 2_463.0),
    (2, -1, 0, 1, 2_211.0),
    (2, -1, -1, -1, 2_065.0),
    (0, 1, -1, -1, -1_870.0),
    (4, 0, -1, -1, 1_828.0),
    (0, 1, 0, 1, -1_794.0),
    (0, 0, 0, 3, -1_749.0),
    (0, 1, -1, 1, -1_565.0),
    (1, 0, 0, 1, -1_491.0),
    (0, 1, 1, 1, -1_475.0),
    (0, 1, 1, -1, -1_410.0),
    (0, 1, 0, -1, -1_344.0),
    (1, 0, 0, -1, -1_335.0),
    (0, 0, 3, 1, 1_107.0),
    (4, 0, 0, -1, 1_021.0),
    (4, 0, -1, 1, 833.0),
];

#[derive(Clone, Copy, Debug)]
pub struct LunarPosition {
    /// Geocentric ecliptic longitude, mean equinox of date.
    pub longitude_rad: f64,
    pub latitude_rad: f64,
    pub distance_km: f64,
}

impl LunarPosition {
    /// Geocentric position in the mean equator and equinox of date, in km.
    pub fn mean_of_date_equatorial_km(&self, centuries: f64) -> DVec3 {
        let (sin_longitude, cos_longitude) = self.longitude_rad.sin_cos();
        let (sin_latitude, cos_latitude) = self.latitude_rad.sin_cos();
        let (sin_obliquity, cos_obliquity) = mean_obliquity_rad(centuries).sin_cos();
        let ecliptic = DVec3::new(
            cos_latitude * cos_longitude,
            cos_latitude * sin_longitude,
            sin_latitude,
        );

        DVec3::new(
            ecliptic.x,
            ecliptic.y * cos_obliquity - ecliptic.z * sin_obliquity,
            ecliptic.y * sin_obliquity + ecliptic.z * cos_obliquity,
        ) * self.distance_km
    }
}

pub fn lunar_position(centuries: f64) -> LunarPosition {
    let mean_longitude_deg = 218.316_447_7 + 481_267.881_234_21 * centuries
        - 0.001_578_6 * centuries.powi(2)
        + centuries.powi(3) / 538_841.0
        - centuries.powi(4) / 65_194_000.0;
    let elongation_deg = 297.850_192_1 + 445_267.111_403_4 * centuries
        - 0.001_881_9 * centuries.powi(2)
        + centuries.powi(3) / 545_868.0
        - centuries.powi(4) / 113_065_000.0;
    let sun_anomaly_deg = 357.529_109_2 + 35_999.050_290_9 * centuries
        - 0.000_153_6 * centuries.powi(2)
        + centuries.powi(3) / 24_490_000.0;
    let moon_anomaly_deg = 134.963_396_4
        + 477_198.867_505_5 * centuries
        + 0.008_741_4 * centuries.powi(2)
        + centuries.powi(3) / 69_699.0
        - centuries.powi(4) / 14_712_000.0;
    let latitude_argument_deg = 93.272_095_0 + 483_202.017_523_3 * centuries
        - 0.003_653_9 * centuries.powi(2)
        - centuries.powi(3) / 3_526_000.0
        + centuries.powi(4) / 863_310_000.0;
    let venus_argument_deg = 119.75 + 131.849 * centuries;
    let jupiter_argument_deg = 53.09 + 479_264.290 * centuries;
    let flattening_argument_deg = 313.45 + 481_266.484 * centuries;
    let eccentricity_factor = 1.0 - 0.002_516 * centuries - 0.000_007_4 * centuries.powi(2);

    let arguments_rad = [
        elongation_deg,
        sun_anomaly_deg,
        moon_anomaly_deg,
        latitude_argument_deg,
    ]
    .map(f64::to_radians);
    let argument_rad = |multipliers: [i8; 4]| -> f64 {
        multipliers
            .iter()
            .zip(arguments_rad)
            .map(|(&multiplier, angle_rad)| f64::from(multiplier) * angle_rad)
            .sum()
    };
    let eccentricity_correction = |sun_anomaly_multiplier: i8| {
        eccentricity_factor.powi(i32::from(sun_anomaly_multiplier.abs()))
    };

    let (longitude_sum, distance_sum) = LONGITUDE_DISTANCE_TERMS.iter().fold(
        (0.0, 0.0),
        |(longitude_acc, distance_acc), &(elongation, sun, moon, latitude, sine, cosine)| {
            let angle_rad = argument_rad([elongation, sun, moon, latitude]);
            let correction = eccentricity_correction(sun);

            (
                longitude_acc + sine * correction * angle_rad.sin(),
                distance_acc + cosine * correction * angle_rad.cos(),
            )
        },
    );
    let latitude_sum: f64 = LATITUDE_TERMS
        .iter()
        .map(|&(elongation, sun, moon, latitude, sine)| {
            sine * eccentricity_correction(sun)
                * argument_rad([elongation, sun, moon, latitude]).sin()
        })
        .sum();

    let mean_longitude_rad = mean_longitude_deg.to_radians();
    let [_, _, moon_anomaly_rad, latitude_argument_rad] = arguments_rad;
    let longitude_sum = longitude_sum
        + 3_958.0 * venus_argument_deg.to_radians().sin()
        + 1_962.0 * (mean_longitude_rad - latitude_argument_rad).sin()
        + 318.0 * jupiter_argument_deg.to_radians().sin();
    let latitude_sum = latitude_sum - 2_235.0 * mean_longitude_rad.sin()
        + 382.0 * flattening_argument_deg.to_radians().sin()
        + 175.0 * (venus_argument_deg.to_radians() - latitude_argument_rad).sin()
        + 175.0 * (venus_argument_deg.to_radians() + latitude_argument_rad).sin()
        + 127.0 * (mean_longitude_rad - moon_anomaly_rad).sin()
        - 115.0 * (mean_longitude_rad + moon_anomaly_rad).sin();

    LunarPosition {
        longitude_rad: (mean_longitude_deg + longitude_sum / SERIES_UNITS_PER_DEGREE)
            .rem_euclid(360.0)
            .to_radians(),
        latitude_rad: (latitude_sum / SERIES_UNITS_PER_DEGREE).to_radians(),
        distance_km: MEAN_DISTANCE_KM + distance_sum / SERIES_UNITS_PER_KM,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Epoch;

    #[test]
    fn matches_meeus_example_47a() {
        let centuries = Epoch::from_julian_date_tt(2_448_724.5).centuries_since_j2000_tt();
        let position = lunar_position(centuries);

        assert!((position.longitude_rad.to_degrees() - 133.162_655).abs() < 1e-3);
        assert!((position.latitude_rad.to_degrees() + 3.229_126).abs() < 1e-3);
        assert!((position.distance_km - 368_409.7).abs() < 1.0);
    }
}
