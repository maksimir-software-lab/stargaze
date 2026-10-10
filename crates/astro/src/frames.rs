//! Reference frames.
//!
//! Catalog data lives in the J2000 equatorial frame (ICRS to within the
//! accuracy needed here). The horizontal frame is East-North-Up with the
//! observer at its origin.

use std::f64::consts::TAU;

use glam::{DMat3, DVec3};

use crate::time::Epoch;

const ARCSECONDS_PER_DEGREE: f64 = 3_600.0;
const WGS84_EQUATORIAL_RADIUS_KM: f64 = 6_378.137;
const WGS84_FLATTENING: f64 = 1.0 / 298.257_223_563;
const METERS_PER_KILOMETER: f64 = 1_000.0;
const REFRACTION_FLOOR_ALTITUDE_DEG: f64 = -1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observer {
    pub latitude_rad: f64,
    /// East positive.
    pub longitude_rad: f64,
    pub elevation_m: f64,
}

impl Observer {
    pub fn from_degrees(latitude_deg: f64, longitude_deg: f64, elevation_m: f64) -> Self {
        Self {
            latitude_rad: latitude_deg.to_radians(),
            longitude_rad: longitude_deg.to_radians(),
            elevation_m,
        }
    }

    /// Geocentric position in the Earth-fixed frame (WGS84), in km.
    pub fn earth_fixed_position_km(&self) -> DVec3 {
        let eccentricity_squared = WGS84_FLATTENING * (2.0 - WGS84_FLATTENING);
        let (sin_latitude, cos_latitude) = self.latitude_rad.sin_cos();
        let (sin_longitude, cos_longitude) = self.longitude_rad.sin_cos();
        let prime_vertical_radius_km = WGS84_EQUATORIAL_RADIUS_KM
            / (1.0 - eccentricity_squared * sin_latitude * sin_latitude).sqrt();
        let elevation_km = self.elevation_m / METERS_PER_KILOMETER;

        DVec3::new(
            (prime_vertical_radius_km + elevation_km) * cos_latitude * cos_longitude,
            (prime_vertical_radius_km + elevation_km) * cos_latitude * sin_longitude,
            (prime_vertical_radius_km * (1.0 - eccentricity_squared) + elevation_km) * sin_latitude,
        )
    }

    /// Rotation from the Earth-fixed frame to the local East-North-Up frame.
    pub fn horizontal_from_earth_fixed(&self) -> DMat3 {
        let (sin_latitude, cos_latitude) = self.latitude_rad.sin_cos();
        let (sin_longitude, cos_longitude) = self.longitude_rad.sin_cos();

        from_rows(
            DVec3::new(-sin_longitude, cos_longitude, 0.0),
            DVec3::new(
                -sin_latitude * cos_longitude,
                -sin_latitude * sin_longitude,
                cos_latitude,
            ),
            DVec3::new(
                cos_latitude * cos_longitude,
                cos_latitude * sin_longitude,
                sin_latitude,
            ),
        )
    }
}

/// Everything needed to turn catalog positions into local sky positions at a
/// given moment and place.
#[derive(Clone, Copy, Debug)]
pub struct SkyOrientation {
    pub epoch: Epoch,
    pub observer: Observer,
    /// J2000 to mean equator and equinox of date.
    pub precession: DMat3,
    /// J2000 to true equator and equinox of date.
    pub precession_nutation: DMat3,
    pub apparent_sidereal_time_rad: f64,
    pub mean_sidereal_time_rad: f64,
    /// True equator of date to East-North-Up.
    pub horizontal_from_true_of_date: DMat3,
    /// J2000 to East-North-Up.
    pub horizontal_from_j2000: DMat3,
}

impl SkyOrientation {
    pub fn new(epoch: Epoch, observer: Observer) -> Self {
        let centuries = epoch.centuries_since_j2000_tt();
        let precession = precession_matrix(centuries);
        let nutation = Nutation::at(centuries);
        let precession_nutation = nutation.matrix() * precession;
        let mean_sidereal_time_rad = epoch.greenwich_mean_sidereal_time_rad();
        let apparent_sidereal_time_rad = (mean_sidereal_time_rad
            + nutation.longitude_rad * nutation.true_obliquity_rad().cos())
        .rem_euclid(TAU);
        let horizontal_from_true_of_date =
            observer.horizontal_from_earth_fixed() * rotation_z(apparent_sidereal_time_rad);

        Self {
            epoch,
            observer,
            precession,
            precession_nutation,
            apparent_sidereal_time_rad,
            mean_sidereal_time_rad,
            horizontal_from_true_of_date,
            horizontal_from_j2000: horizontal_from_true_of_date * precession_nutation,
        }
    }

    pub fn horizontal_from_j2000_vector(&self, j2000: DVec3) -> DVec3 {
        self.horizontal_from_j2000 * j2000
    }

    pub fn j2000_from_horizontal_vector(&self, horizontal: DVec3) -> DVec3 {
        self.horizontal_from_j2000.transpose() * horizontal
    }

    /// Converts a vector in the true equator of date frame to J2000.
    pub fn j2000_from_true_of_date_vector(&self, true_of_date: DVec3) -> DVec3 {
        self.precession_nutation.transpose() * true_of_date
    }

    /// Converts a vector in the mean equator of date frame to J2000.
    pub fn j2000_from_mean_of_date_vector(&self, mean_of_date: DVec3) -> DVec3 {
        self.precession.transpose() * mean_of_date
    }

    /// Observer position relative to the geocenter in the true equator of date frame, in km.
    pub fn observer_true_of_date_position_km(&self) -> DVec3 {
        rotation_z(self.apparent_sidereal_time_rad).transpose()
            * self.observer.earth_fixed_position_km()
    }

    /// Rotation from the TEME frame used by SGP4 to the Earth-fixed frame.
    pub fn earth_fixed_from_teme(&self) -> DMat3 {
        rotation_z(self.mean_sidereal_time_rad)
    }

    /// Converts a J2000 vector to the Earth-fixed frame (polar motion ignored).
    pub fn earth_fixed_from_j2000_vector(&self, j2000: DVec3) -> DVec3 {
        rotation_z(self.apparent_sidereal_time_rad) * (self.precession_nutation * j2000)
    }
}

#[derive(Clone, Copy, Debug)]
struct Nutation {
    longitude_rad: f64,
    obliquity_rad: f64,
    mean_obliquity_rad: f64,
}

impl Nutation {
    /// Low precision nutation (Meeus, ch. 22), good to about 0.5 arcseconds.
    fn at(centuries: f64) -> Self {
        let ascending_node_rad = (125.044_52 - 1_934.136_261 * centuries).to_radians();
        let sun_mean_longitude_rad = (280.466_5 + 36_000.769_8 * centuries).to_radians();
        let moon_mean_longitude_rad = (218.316_5 + 481_267.881_3 * centuries).to_radians();
        let longitude_arcsec = -17.20 * ascending_node_rad.sin()
            - 1.32 * (2.0 * sun_mean_longitude_rad).sin()
            - 0.23 * (2.0 * moon_mean_longitude_rad).sin()
            + 0.21 * (2.0 * ascending_node_rad).sin();
        let obliquity_arcsec = 9.20 * ascending_node_rad.cos()
            + 0.57 * (2.0 * sun_mean_longitude_rad).cos()
            + 0.10 * (2.0 * moon_mean_longitude_rad).cos()
            - 0.09 * (2.0 * ascending_node_rad).cos();

        Self {
            longitude_rad: arcseconds_to_radians(longitude_arcsec),
            obliquity_rad: arcseconds_to_radians(obliquity_arcsec),
            mean_obliquity_rad: mean_obliquity_rad(centuries),
        }
    }

    fn true_obliquity_rad(&self) -> f64 {
        self.mean_obliquity_rad + self.obliquity_rad
    }

    fn matrix(&self) -> DMat3 {
        rotation_x(-self.true_obliquity_rad())
            * rotation_z(-self.longitude_rad)
            * rotation_x(self.mean_obliquity_rad)
    }
}

/// Mean obliquity of the ecliptic (IAU 1980).
pub fn mean_obliquity_rad(centuries: f64) -> f64 {
    let obliquity_arcsec = 84_381.448 - 46.815_0 * centuries - 0.000_59 * centuries.powi(2)
        + 0.001_813 * centuries.powi(3);

    arcseconds_to_radians(obliquity_arcsec)
}

/// IAU 1976 precession from J2000 to the mean equator of date.
pub fn precession_matrix(centuries: f64) -> DMat3 {
    let zeta_rad = arcseconds_to_radians(
        2_306.218_1 * centuries + 0.301_88 * centuries.powi(2) + 0.017_998 * centuries.powi(3),
    );
    let z_rad = arcseconds_to_radians(
        2_306.218_1 * centuries + 1.094_68 * centuries.powi(2) + 0.018_203 * centuries.powi(3),
    );
    let theta_rad = arcseconds_to_radians(
        2_004.310_9 * centuries - 0.426_65 * centuries.powi(2) - 0.041_833 * centuries.powi(3),
    );

    rotation_z(-z_rad) * rotation_y(theta_rad) * rotation_z(-zeta_rad)
}

/// Converts J2000 ecliptic coordinates to J2000 equatorial coordinates.
pub fn equatorial_from_ecliptic_j2000(ecliptic: DVec3) -> DVec3 {
    rotation_x(-mean_obliquity_rad(0.0)) * ecliptic
}

/// Atmospheric refraction for a geometric altitude (Saemundsson), standard conditions.
pub fn refraction_rad(geometric_altitude_rad: f64) -> f64 {
    let altitude_deg = geometric_altitude_rad
        .to_degrees()
        .max(REFRACTION_FLOOR_ALTITUDE_DEG);
    let refraction_arcmin = 1.02
        / (altitude_deg + 10.3 / (altitude_deg + 5.11))
            .to_radians()
            .tan();

    (refraction_arcmin / 60.0).to_radians()
}

/// Lifts a horizontal direction by atmospheric refraction.
pub fn apply_refraction(horizontal: DVec3) -> DVec3 {
    let altitude_rad = horizontal.z.clamp(-1.0, 1.0).asin();
    let apparent_altitude_rad =
        (altitude_rad + refraction_rad(altitude_rad)).min(std::f64::consts::FRAC_PI_2);
    let horizontal_length = horizontal.x.hypot(horizontal.y);

    if horizontal_length < f64::EPSILON {
        return horizontal;
    }

    let scale = apparent_altitude_rad.cos() / horizontal_length;

    DVec3::new(
        horizontal.x * scale,
        horizontal.y * scale,
        apparent_altitude_rad.sin(),
    )
}

/// Azimuth (from north towards east) and altitude of a horizontal direction.
pub fn azimuth_altitude_rad(horizontal: DVec3) -> (f64, f64) {
    let direction = horizontal.normalize_or_zero();

    (
        direction.x.atan2(direction.y).rem_euclid(TAU),
        direction.z.clamp(-1.0, 1.0).asin(),
    )
}

pub fn horizontal_from_azimuth_altitude(azimuth_rad: f64, altitude_rad: f64) -> DVec3 {
    let (sin_azimuth, cos_azimuth) = azimuth_rad.sin_cos();
    let (sin_altitude, cos_altitude) = altitude_rad.sin_cos();

    DVec3::new(
        sin_azimuth * cos_altitude,
        cos_azimuth * cos_altitude,
        sin_altitude,
    )
}

/// Right ascension and declination of an equatorial direction.
pub fn right_ascension_declination_rad(equatorial: DVec3) -> (f64, f64) {
    let direction = equatorial.normalize_or_zero();

    (
        direction.y.atan2(direction.x).rem_euclid(TAU),
        direction.z.clamp(-1.0, 1.0).asin(),
    )
}

pub fn equatorial_from_right_ascension_declination(
    right_ascension_rad: f64,
    declination_rad: f64,
) -> DVec3 {
    let (sin_right_ascension, cos_right_ascension) = right_ascension_rad.sin_cos();
    let (sin_declination, cos_declination) = declination_rad.sin_cos();

    DVec3::new(
        cos_right_ascension * cos_declination,
        sin_right_ascension * cos_declination,
        sin_declination,
    )
}

fn arcseconds_to_radians(arcseconds: f64) -> f64 {
    (arcseconds / ARCSECONDS_PER_DEGREE).to_radians()
}

fn from_rows(first: DVec3, second: DVec3, third: DVec3) -> DMat3 {
    DMat3::from_cols(first, second, third).transpose()
}

/// Frame rotation about the x axis.
fn rotation_x(angle_rad: f64) -> DMat3 {
    let (sin_angle, cos_angle) = angle_rad.sin_cos();

    from_rows(
        DVec3::X,
        DVec3::new(0.0, cos_angle, sin_angle),
        DVec3::new(0.0, -sin_angle, cos_angle),
    )
}

/// Frame rotation about the y axis.
fn rotation_y(angle_rad: f64) -> DMat3 {
    let (sin_angle, cos_angle) = angle_rad.sin_cos();

    from_rows(
        DVec3::new(cos_angle, 0.0, -sin_angle),
        DVec3::Y,
        DVec3::new(sin_angle, 0.0, cos_angle),
    )
}

/// Frame rotation about the z axis.
pub(crate) fn rotation_z(angle_rad: f64) -> DMat3 {
    let (sin_angle, cos_angle) = angle_rad.sin_cos();

    from_rows(
        DVec3::new(cos_angle, sin_angle, 0.0),
        DVec3::new(-sin_angle, cos_angle, 0.0),
        DVec3::Z,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARCSECOND_IN_RAD: f64 = std::f64::consts::PI / 648_000.0;

    #[test]
    fn precession_matches_meeus_example_21b() {
        let theta_persei_j2000 = equatorial_from_right_ascension_declination(
            41.054_063_f64.to_radians(),
            49.227_750_f64.to_radians(),
        );
        let epoch = Epoch::from_julian_date_tt(2_462_088.69);
        let of_date = precession_matrix(epoch.centuries_since_j2000_tt()) * theta_persei_j2000;
        let (right_ascension_rad, declination_rad) = right_ascension_declination_rad(of_date);

        assert!((right_ascension_rad - 41.547_214_f64.to_radians()).abs() < 2.0 * ARCSECOND_IN_RAD);
        assert!((declination_rad - 49.348_483_f64.to_radians()).abs() < 2.0 * ARCSECOND_IN_RAD);
    }

    #[test]
    fn celestial_pole_sits_at_observer_latitude() {
        let observer = Observer::from_degrees(45.8, 15.97, 120.0);
        let orientation = SkyOrientation::new(Epoch::from_unix_seconds(1_790_000_000.0), observer);
        let pole_of_date = orientation.precession_nutation.transpose() * DVec3::Z;
        let (azimuth_rad, altitude_rad) =
            azimuth_altitude_rad(orientation.horizontal_from_j2000_vector(pole_of_date));

        assert!((altitude_rad - observer.latitude_rad).abs() < 1e-9);
        assert!(azimuth_rad.min(TAU - azimuth_rad) < 1e-9);
    }

    #[test]
    fn refraction_at_geometric_horizon_matches_saemundsson() {
        let refraction_arcmin = refraction_rad(0.0).to_degrees() * 60.0;

        assert!((refraction_arcmin - 29.0).abs() < 0.5);
    }
}
