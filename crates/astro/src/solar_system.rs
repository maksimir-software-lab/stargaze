//! Sun, Moon and planets.
//!
//! Planet positions use the VSOP87A theory (heliocentric, J2000 ecliptic)
//! with light-time correction. Magnitudes follow Mallama & Hilton (2018).
//! Moons and minor planets come from `minor_bodies`.

use glam::DVec3;

use crate::{
    frames::{SkyOrientation, equatorial_from_ecliptic_j2000},
    minor_bodies::{
        MinorPlanetElements, MoonElements, SolarSystemData, au_from_km, is_behind_parent,
        is_in_parent_shadow,
    },
    moon::lunar_position,
    time::J2000_JULIAN_DATE,
};

pub const KM_PER_AU: f64 = 149_597_870.7;
const LIGHT_TIME_DAYS_PER_AU: f64 = 0.005_775_518_3;
const SUN_ABSOLUTE_MAGNITUDE: f64 = -26.74;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Body {
    Sun,
    Moon,
    Mercury,
    Venus,
    Mars,
    Jupiter,
    Saturn,
    Uranus,
    Neptune,
}

impl Body {
    pub const ALL: [Self; 9] = [
        Self::Sun,
        Self::Moon,
        Self::Mercury,
        Self::Venus,
        Self::Mars,
        Self::Jupiter,
        Self::Saturn,
        Self::Uranus,
        Self::Neptune,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sun => "Sun",
            Self::Moon => "Moon",
            Self::Mercury => "Mercury",
            Self::Venus => "Venus",
            Self::Mars => "Mars",
            Self::Jupiter => "Jupiter",
            Self::Saturn => "Saturn",
            Self::Uranus => "Uranus",
            Self::Neptune => "Neptune",
        }
    }

    pub fn equatorial_radius_km(self) -> f64 {
        match self {
            Self::Sun => 696_000.0,
            Self::Moon => 1_737.4,
            Self::Mercury => 2_439.7,
            Self::Venus => 6_051.8,
            Self::Mars => 3_396.2,
            Self::Jupiter => 71_492.0,
            Self::Saturn => 60_268.0,
            Self::Uranus => 25_559.0,
            Self::Neptune => 24_764.0,
        }
    }

    /// Approximate linear sRGB albedo color of the disc.
    pub fn albedo_color(self) -> [f32; 3] {
        match self {
            Self::Sun => [1.0, 0.96, 0.9],
            Self::Moon => [0.62, 0.6, 0.57],
            Self::Mercury => [0.55, 0.52, 0.5],
            Self::Venus => [0.95, 0.9, 0.78],
            Self::Mars => [0.85, 0.42, 0.22],
            Self::Jupiter => [0.86, 0.78, 0.66],
            Self::Saturn => [0.88, 0.8, 0.6],
            Self::Uranus => [0.62, 0.84, 0.9],
            Self::Neptune => [0.42, 0.56, 0.95],
        }
    }

    fn heliocentric_ecliptic_au(self, julian_date_tt: f64) -> Option<DVec3> {
        let coordinates = match self {
            Self::Sun | Self::Moon => return None,
            Self::Mercury => vsop87::vsop87a::mercury(julian_date_tt),
            Self::Venus => vsop87::vsop87a::venus(julian_date_tt),
            Self::Mars => vsop87::vsop87a::mars(julian_date_tt),
            Self::Jupiter => vsop87::vsop87a::jupiter(julian_date_tt),
            Self::Saturn => vsop87::vsop87a::saturn(julian_date_tt),
            Self::Uranus => vsop87::vsop87a::uranus(julian_date_tt),
            Self::Neptune => vsop87::vsop87a::neptune(julian_date_tt),
        };

        Some(DVec3::new(coordinates.x, coordinates.y, coordinates.z))
    }

    fn visual_magnitude(self, phase_angle_deg: f64, sun_distance_au: f64, distance_au: f64) -> f64 {
        let distance_term = 5.0 * (sun_distance_au * distance_au).log10();
        let phase = phase_angle_deg;

        match self {
            Self::Sun => SUN_ABSOLUTE_MAGNITUDE + 5.0 * distance_au.log10(),
            Self::Moon => {
                let moon_distance_term =
                    5.0 * (sun_distance_au * distance_au * KM_PER_AU / 384_400.0).log10();

                -12.73 + 0.026 * phase + 4e-9 * phase.powi(4) + moon_distance_term
            }
            Self::Mercury => {
                -0.613 + 6.328e-2 * phase - 1.6336e-3 * phase.powi(2) + 3.3644e-5 * phase.powi(3)
                    - 3.4265e-7 * phase.powi(4)
                    + 1.6893e-9 * phase.powi(5)
                    - 3.0334e-12 * phase.powi(6)
                    + distance_term
            }
            Self::Venus => {
                -4.384 - 1.044e-3 * phase + 3.687e-4 * phase.powi(2) - 2.814e-6 * phase.powi(3)
                    + 8.938e-9 * phase.powi(4)
                    + distance_term
            }
            Self::Mars => -1.601 + 2.267e-2 * phase - 1.302e-4 * phase.powi(2) + distance_term,
            Self::Jupiter => -9.395 - 3.7e-4 * phase + 6.16e-4 * phase.powi(2) + distance_term,
            Self::Saturn => -8.88 + 0.044 * phase + distance_term,
            Self::Uranus => -7.110 + 6.587e-3 * phase + 1.045e-4 * phase.powi(2) + distance_term,
            Self::Neptune => -7.00 + distance_term,
        }
    }
}

const HELIOCENTRIC_PLANETS: [Body; 7] = [
    Body::Mercury,
    Body::Venus,
    Body::Mars,
    Body::Jupiter,
    Body::Saturn,
    Body::Uranus,
    Body::Neptune,
];
/// Spacing of cached VSOP87 evaluations; cubic interpolation between them is accurate to
/// well below an arcsecond even for Mercury.
const NODE_SPACING_DAYS: f64 = 1.0;
const MAX_CACHED_NODES: usize = 12;
const MOON_COLOR: [f32; 3] = [0.72, 0.7, 0.68];
const MINOR_PLANET_COLOR: [f32; 3] = [0.7, 0.68, 0.64];

fn evaluate_earth_ecliptic_au(julian_date_tt: f64) -> DVec3 {
    let coordinates = vsop87::vsop87a::earth(julian_date_tt);

    DVec3::new(coordinates.x, coordinates.y, coordinates.z)
}

/// Identifies any Solar System body shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyId {
    Major(Body),
    /// Index into `SolarSystemData::moons`.
    Moon(u16),
    /// Index into `SolarSystemData::minor_planets`.
    MinorPlanet(u16),
}

impl BodyId {
    pub fn name(self, data: &SolarSystemData) -> &str {
        match self {
            Self::Major(body) => body.name(),
            Self::Moon(index) => data
                .moons
                .get(usize::from(index))
                .map_or("Moon", |moon| moon.name.as_str()),
            Self::MinorPlanet(index) => data
                .minor_planets
                .get(usize::from(index))
                .map_or("Minor planet", |minor_planet| minor_planet.name.as_str()),
        }
    }

    pub fn albedo_color(self) -> [f32; 3] {
        match self {
            Self::Major(body) => body.albedo_color(),
            Self::Moon(_) => MOON_COLOR,
            Self::MinorPlanet(_) => MINOR_PLANET_COLOR,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BodyState {
    pub id: BodyId,
    /// Topocentric astrometric direction in the J2000 equatorial frame.
    pub direction_j2000: DVec3,
    /// Direction from the body towards the Sun in the J2000 equatorial frame.
    pub sun_direction_j2000: DVec3,
    pub distance_km: f64,
    pub visual_magnitude: f64,
    pub angular_radius_rad: f64,
    pub phase_angle_rad: f64,
    /// Hidden behind its planet or eclipsed by its shadow.
    pub is_obscured: bool,
}

impl BodyState {
    pub fn illuminated_fraction(&self) -> f64 {
        f64::midpoint(1.0, self.phase_angle_rad.cos())
    }
}

/// Heliocentric J2000 ecliptic positions of the Earth and planets at one node.
type NodePositions = [DVec3; 8];

/// Sun, Moon, planets, their moons and minor planets, with VSOP87 evaluations cached
/// at daily nodes and interpolated in between.
#[derive(Default)]
pub struct SolarSystemEphemeris {
    nodes: Vec<(i64, NodePositions)>,
}

impl SolarSystemEphemeris {
    pub fn new() -> Self {
        Self::default()
    }

    fn node(&mut self, index: i64) -> NodePositions {
        if let Some((_, positions)) = self.nodes.iter().find(|(cached, _)| *cached == index) {
            return *positions;
        }

        let julian_date_tt = J2000_JULIAN_DATE + index as f64 * NODE_SPACING_DAYS;
        let positions: NodePositions = std::array::from_fn(|slot| match slot.checked_sub(1) {
            None => evaluate_earth_ecliptic_au(julian_date_tt),
            Some(planet_slot) => HELIOCENTRIC_PLANETS
                .get(planet_slot)
                .and_then(|planet| planet.heliocentric_ecliptic_au(julian_date_tt))
                .unwrap_or_default(),
        });

        if self.nodes.len() >= MAX_CACHED_NODES {
            self.nodes.remove(0);
        }

        self.nodes.push((index, positions));

        positions
    }

    /// Cubic Lagrange interpolation through the four nodes around `julian_date_tt`.
    fn heliocentric_ecliptic_au(&mut self, julian_date_tt: f64) -> NodePositions {
        let position = (julian_date_tt - J2000_JULIAN_DATE) / NODE_SPACING_DAYS;
        let base = position.floor() as i64;
        let fraction = position - position.floor();
        let offsets = [-1.0, 0.0, 1.0, 2.0];
        let weights = offsets.map(|node_offset| {
            offsets
                .iter()
                .filter(|other| **other != node_offset)
                .map(|other| (fraction - other) / (node_offset - other))
                .product::<f64>()
        });
        let nodes = [base - 1, base, base + 1, base + 2].map(|index| self.node(index));

        std::array::from_fn(|slot| {
            nodes
                .iter()
                .zip(weights)
                .map(|(node, weight)| node.get(slot).copied().unwrap_or_default() * weight)
                .sum()
        })
    }

    fn earth_equatorial_au(&mut self, julian_date_tt: f64) -> DVec3 {
        let [earth, ..] = self.heliocentric_ecliptic_au(julian_date_tt);

        equatorial_from_ecliptic_j2000(earth)
    }

    fn planet_equatorial_au(&mut self, body: Body, julian_date_tt: f64) -> DVec3 {
        let positions = self.heliocentric_ecliptic_au(julian_date_tt);
        let slot = HELIOCENTRIC_PLANETS
            .iter()
            .position(|planet| *planet == body)
            .map_or(0, |index| index + 1);

        equatorial_from_ecliptic_j2000(positions.get(slot).copied().unwrap_or_default())
    }

    /// Positions of every body as seen by the observer.
    pub fn states(
        &mut self,
        orientation: &SkyOrientation,
        data: &SolarSystemData,
    ) -> Vec<BodyState> {
        let julian_date_tt = orientation.epoch.julian_date_tt();
        let earth_au = self.earth_equatorial_au(julian_date_tt);
        let major_states: Vec<BodyState> = Body::ALL
            .iter()
            .map(|&body| match body {
                Body::Sun => sun_state(earth_au),
                Body::Moon => moon_state(orientation, earth_au),
                planet => {
                    let light_time_corrected_au =
                        light_time_corrected(julian_date_tt, earth_au, |date| {
                            self.planet_equatorial_au(planet, date)
                        });

                    heliocentric_body_state(
                        BodyId::Major(planet),
                        light_time_corrected_au,
                        earth_au,
                        planet.equatorial_radius_km(),
                        |phase_angle_rad, sun_distance_au, distance_au| {
                            planet.visual_magnitude(
                                phase_angle_rad.to_degrees(),
                                sun_distance_au,
                                distance_au,
                            )
                        },
                    )
                }
            })
            .collect();
        let minor_planet_states: Vec<BodyState> = data
            .minor_planets
            .iter()
            .zip(0_u16..)
            .map(|(minor_planet, index)| {
                let light_time_corrected_au =
                    light_time_corrected(julian_date_tt, earth_au, |date| {
                        minor_planet.heliocentric_equatorial_au(date)
                    });

                heliocentric_body_state(
                    BodyId::MinorPlanet(index),
                    light_time_corrected_au,
                    earth_au,
                    minor_planet.radius_km(),
                    |phase_angle_rad, sun_distance_au, distance_au| {
                        minor_planet.visual_magnitude(sun_distance_au, distance_au, phase_angle_rad)
                    },
                )
            })
            .collect();
        let moon_states: Vec<BodyState> = data
            .moons
            .iter()
            .zip(0_u16..)
            .filter_map(|(moon, index)| {
                let parent = major_states
                    .iter()
                    .chain(&minor_planet_states)
                    .find(|state| state.id.name(data) == moon.parent)?;
                let parent_radius_km = parent_radius_km(parent.id, data);

                Some(natural_satellite_state(
                    moon,
                    index,
                    parent,
                    parent_radius_km,
                    julian_date_tt,
                    earth_au,
                ))
            })
            .collect();

        major_states
            .into_iter()
            .chain(minor_planet_states)
            .chain(moon_states)
            .collect()
    }
}

fn parent_radius_km(id: BodyId, data: &SolarSystemData) -> f64 {
    match id {
        BodyId::Major(body) => body.equatorial_radius_km(),
        BodyId::MinorPlanet(index) => data
            .minor_planets
            .get(usize::from(index))
            .map_or(0.0, MinorPlanetElements::radius_km),
        BodyId::Moon(_) => 0.0,
    }
}

/// Heliocentric position at the time light left the body.
fn light_time_corrected(
    julian_date_tt: f64,
    earth_au: DVec3,
    mut position_at: impl FnMut(f64) -> DVec3,
) -> DVec3 {
    let geometric_au = position_at(julian_date_tt);
    let light_time_days = (geometric_au - earth_au).length() * LIGHT_TIME_DAYS_PER_AU;

    position_at(julian_date_tt - light_time_days)
}

fn heliocentric_body_state(
    id: BodyId,
    heliocentric_au: DVec3,
    earth_au: DVec3,
    radius_km: f64,
    magnitude: impl Fn(f64, f64, f64) -> f64,
) -> BodyState {
    let geocentric_au = heliocentric_au - earth_au;
    let distance_au = geocentric_au.length();
    let sun_distance_au = heliocentric_au.length();
    let phase_angle_rad = (-heliocentric_au).angle_between(-geocentric_au);

    BodyState {
        id,
        direction_j2000: geocentric_au / distance_au,
        sun_direction_j2000: -heliocentric_au / sun_distance_au,
        distance_km: distance_au * KM_PER_AU,
        visual_magnitude: magnitude(phase_angle_rad, sun_distance_au, distance_au),
        angular_radius_rad: (radius_km / (distance_au * KM_PER_AU)).asin(),
        phase_angle_rad,
        is_obscured: false,
    }
}

fn natural_satellite_state(
    moon: &MoonElements,
    index: u16,
    parent: &BodyState,
    parent_radius_km: f64,
    julian_date_tt: f64,
    earth_au: DVec3,
) -> BodyState {
    let parent_geocentric_km = parent.direction_j2000 * parent.distance_km;
    let light_time_days = au_from_km(parent.distance_km) * LIGHT_TIME_DAYS_PER_AU;
    let offset_km = moon.planetocentric_km(julian_date_tt - light_time_days);
    let geocentric_km = parent_geocentric_km + offset_km;
    let heliocentric_au = earth_au + geocentric_km / KM_PER_AU;
    let distance_km = geocentric_km.length();
    let sun_distance_au = heliocentric_au.length();
    let phase_angle_rad = (-heliocentric_au).angle_between(-geocentric_km);
    let is_obscured = is_behind_parent(parent_geocentric_km, geocentric_km, parent_radius_km)
        || is_in_parent_shadow(offset_km, parent.sun_direction_j2000, parent_radius_km);

    BodyState {
        id: BodyId::Moon(index),
        direction_j2000: geocentric_km / distance_km,
        sun_direction_j2000: -heliocentric_au / sun_distance_au,
        distance_km,
        visual_magnitude: moon.visual_magnitude(
            sun_distance_au,
            au_from_km(distance_km),
            phase_angle_rad,
        ),
        angular_radius_rad: (moon.radius_km / distance_km).asin(),
        phase_angle_rad,
        is_obscured,
    }
}

fn sun_state(earth_au: DVec3) -> BodyState {
    let geocentric_au = -earth_au;
    let distance_au = geocentric_au.length();

    BodyState {
        id: BodyId::Major(Body::Sun),
        direction_j2000: geocentric_au / distance_au,
        sun_direction_j2000: -geocentric_au / distance_au,
        distance_km: distance_au * KM_PER_AU,
        visual_magnitude: Body::Sun.visual_magnitude(0.0, 0.0, distance_au),
        angular_radius_rad: (Body::Sun.equatorial_radius_km() / (distance_au * KM_PER_AU)).asin(),
        phase_angle_rad: 0.0,
        is_obscured: false,
    }
}

fn moon_state(orientation: &SkyOrientation, earth_au: DVec3) -> BodyState {
    let centuries = orientation.epoch.centuries_since_j2000_tt();
    let geocentric_mean_of_date_km =
        lunar_position(centuries).mean_of_date_equatorial_km(centuries);
    let topocentric_mean_of_date_km =
        geocentric_mean_of_date_km - orientation.observer_true_of_date_position_km();
    let topocentric_j2000_km =
        orientation.j2000_from_mean_of_date_vector(topocentric_mean_of_date_km);
    let geocentric_j2000_km =
        orientation.j2000_from_mean_of_date_vector(geocentric_mean_of_date_km);
    let sun_from_moon_au = -earth_au - geocentric_j2000_km / KM_PER_AU;
    let distance_km = topocentric_j2000_km.length();
    let phase_angle_rad = sun_from_moon_au.angle_between(-topocentric_j2000_km);

    BodyState {
        id: BodyId::Major(Body::Moon),
        direction_j2000: topocentric_j2000_km / distance_km,
        sun_direction_j2000: sun_from_moon_au.normalize(),
        distance_km,
        visual_magnitude: Body::Moon.visual_magnitude(
            phase_angle_rad.to_degrees(),
            sun_from_moon_au.length(),
            distance_km / KM_PER_AU,
        ),
        angular_radius_rad: (Body::Moon.equatorial_radius_km() / distance_km).asin(),
        phase_angle_rad,
        is_obscured: false,
    }
}

/// Solves Kepler's equation for the eccentric anomaly.
pub fn solve_kepler(mean_anomaly_rad: f64, eccentricity: f64) -> f64 {
    const TOLERANCE_RAD: f64 = 1e-12;
    const MAX_ITERATIONS: usize = 30;

    let initial = if eccentricity > 0.8 {
        std::f64::consts::PI
    } else {
        mean_anomaly_rad
    };

    (0..MAX_ITERATIONS)
        .try_fold(initial, |eccentric_anomaly_rad, _| {
            let correction = (eccentric_anomaly_rad
                - eccentricity * eccentric_anomaly_rad.sin()
                - mean_anomaly_rad)
                / (1.0 - eccentricity * eccentric_anomaly_rad.cos());
            let next_rad = eccentric_anomaly_rad - correction;

            if correction.abs() < TOLERANCE_RAD {
                Err(next_rad)
            } else {
                Ok(next_rad)
            }
        })
        .unwrap_or_else(|converged_rad| converged_rad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frames::{Observer, right_ascension_declination_rad},
        time::Epoch,
    };

    const ARCMINUTE_IN_RAD: f64 = std::f64::consts::PI / 10_800.0;

    fn states_at(julian_date_utc: f64) -> Vec<BodyState> {
        let orientation = SkyOrientation::new(
            Epoch::from_julian_date_utc(julian_date_utc),
            Observer::from_degrees(0.0, 0.0, 0.0),
        );

        SolarSystemEphemeris::new().states(&orientation, &test_data())
    }

    fn test_data() -> SolarSystemData {
        let bytes = stargaze_assets::compression::decompress(include_bytes!(
            "../../../assets/catalogs/solar_system.bin.zst"
        ))
        .expect("valid zstd stream");

        postcard::from_bytes(&bytes).expect("valid solar system data")
    }

    fn state_at(body: Body, julian_date_utc: f64) -> BodyState {
        find_state(&states_at(julian_date_utc), |id| id == BodyId::Major(body))
    }

    fn find_state(states: &[BodyState], predicate: impl Fn(BodyId) -> bool) -> BodyState {
        *states
            .iter()
            .find(|state| predicate(state.id))
            .expect("every body has a state")
    }

    fn assert_close_to(
        state: &BodyState,
        right_ascension_deg: f64,
        declination_deg: f64,
        tolerance_arcmin: f64,
    ) {
        let (right_ascension_rad, declination_rad) =
            right_ascension_declination_rad(state.direction_j2000);
        let expected = crate::frames::equatorial_from_right_ascension_declination(
            right_ascension_deg.to_radians(),
            declination_deg.to_radians(),
        );
        let separation_rad = state.direction_j2000.angle_between(expected);

        assert!(
            separation_rad < tolerance_arcmin * ARCMINUTE_IN_RAD,
            "{:?}: got ra {:.4} dec {:.4}, separation {:.2}'",
            state.id,
            right_ascension_rad.to_degrees(),
            declination_rad.to_degrees(),
            separation_rad / ARCMINUTE_IN_RAD
        );
    }

    const OCTOBER_9_2026_JULIAN_DATE_UTC: f64 = 2_461_322.5;

    #[test]
    fn positions_match_jpl_horizons() {
        let expected_positions_deg = [
            (Body::Sun, 194.136_65, -6.043_18),
            (Body::Moon, 174.947_05, -0.142_70),
            (Body::Mercury, 216.866_14, -17.334_07),
            (Body::Venus, 212.503_49, -21.123_36),
            (Body::Mars, 128.585_75, 19.911_78),
            (Body::Jupiter, 143.204_00, 15.208_00),
            (Body::Saturn, 10.777_87, 1.685_52),
            (Body::Uranus, 63.075_68, 20.975_49),
            (Body::Neptune, 2.639_93, -0.403_87),
        ];

        for (body, right_ascension_deg, declination_deg) in expected_positions_deg {
            assert_close_to(
                &state_at(body, OCTOBER_9_2026_JULIAN_DATE_UTC),
                right_ascension_deg,
                declination_deg,
                if body == Body::Moon { 0.5 } else { 0.25 },
            );
        }
    }

    /// Name, JPL Horizons astrometric RA/Dec (deg), Horizons visual magnitude, tolerance (arcsec).
    /// Iapetus' magnitude swings by over a magnitude between its dark and bright hemispheres.
    const MINOR_BODY_REFERENCES: [(&str, f64, f64, f64, f64); 14] = [
        ("Io", 143.226_394_925, 15.199_818_128, 5.518, 3.0),
        ("Europa", 143.203_365_019, 15.208_575_950, 5.295, 5.0),
        ("Ganymede", 143.144_098_967, 15.230_025_757, 5.806, 5.0),
        ("Callisto", 143.092_193_625, 15.248_259_688, 6.894, 8.0),
        ("Titan", 10.767_332_676, 1.693_201_066, 8.220, 5.0),
        ("Rhea", 10.756_669_803, 1.685_427_588, 9.605, 5.0),
        ("Iapetus", 10.638_156_805, 1.642_504_166, 11.009, 3.0),
        ("Triton", 2.637_172_965, -0.406_936_199, 13.441, 3.0),
        ("Titania", 63.082_151_588, 20.969_320_562, 13.832, 3.0),
        ("Phobos", 128.586_489_702, 19.911_243_667, 13.810, 2.0),
        ("Charon", 306.051_219_888, -23.724_994_951, 16.397, 2.0),
        ("Ceres", 109.376_909_226, 23.344_547_514, 8.576, 10.0),
        ("Vesta", 23.540_595_751, -2.974_465_073, 6.404, 10.0),
        ("Eris", 27.098_084_471, -0.076_668_666, 18.562, 10.0),
    ];

    #[test]
    fn moons_and_minor_planets_match_jpl_horizons() {
        let data = test_data();
        let states = states_at(OCTOBER_9_2026_JULIAN_DATE_UTC);
        let mut report = Vec::new();

        for (name, right_ascension_deg, declination_deg, magnitude, tolerance_arcsec) in
            MINOR_BODY_REFERENCES
        {
            let state = find_state(&states, |id| id.name(&data) == name);
            let expected = crate::frames::equatorial_from_right_ascension_declination(
                right_ascension_deg.to_radians(),
                declination_deg.to_radians(),
            );
            let error_arcsec = state.direction_j2000.angle_between(expected).to_degrees() * 3_600.0;

            report.push(format!(
                "{name}: {error_arcsec:.2}\" (limit {tolerance_arcsec}), magnitude {:.2} vs {magnitude}",
                state.visual_magnitude
            ));
            assert!(error_arcsec < tolerance_arcsec, "{}", report.join("\n"));
            let magnitude_tolerance = match name {
                "Iapetus" => 1.5,
                _ if matches!(state.id, BodyId::Moon(_)) => 1.0,
                _ => 0.3,
            };

            assert!(
                (state.visual_magnitude - magnitude).abs() < magnitude_tolerance,
                "{}",
                report.join("\n")
            );
        }

        println!("{}", report.join("\n"));
    }

    #[test]
    fn interpolation_matches_direct_evaluation() {
        let julian_date_tt = 2_461_322.73;
        let direct = Body::Mercury
            .heliocentric_ecliptic_au(julian_date_tt)
            .expect("planet");
        let [_, interpolated, ..] =
            SolarSystemEphemeris::new().heliocentric_ecliptic_au(julian_date_tt);

        assert!((direct - interpolated).length() * KM_PER_AU < 100.0);
    }

    #[test]
    fn magnitudes_match_jpl_horizons() {
        let expected_magnitudes = [
            (Body::Venus, -4.584),
            (Body::Mars, 1.061),
            (Body::Jupiter, -1.899),
            (Body::Uranus, 5.639),
        ];

        for (body, magnitude) in expected_magnitudes {
            let state = state_at(body, OCTOBER_9_2026_JULIAN_DATE_UTC);

            assert!(
                (state.visual_magnitude - magnitude).abs() < 0.1,
                "{body:?}: {}",
                state.visual_magnitude
            );
        }
    }
}
