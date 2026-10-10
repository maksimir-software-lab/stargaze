//! Lists satellites above the horizon for a cached `CelesTrak` file.
//!
//! `cargo run -p stargaze-astro --example visible_satellites -- <gp.json> <lat> <lon>`

use std::{env, fs};

use stargaze_astro::{
    Epoch, Observer, SkyOrientation,
    frames::azimuth_altitude_rad,
    satellites::parse_general_perturbations,
    solar_system::{Body, BodyId, SolarSystemEphemeris},
};

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [path, latitude, longitude] = arguments.as_slice() else {
        eprintln!("usage: visible_satellites <gp.json> <latitude> <longitude>");
        return;
    };
    let json = fs::read_to_string(path).expect("readable file");
    let satellites = parse_general_perturbations(&json).expect("valid json");
    let observer = Observer::from_degrees(
        latitude.parse().expect("latitude"),
        longitude.parse().expect("longitude"),
        0.0,
    );
    let orientation = SkyOrientation::new(Epoch::now(), observer);
    let sun_direction = SolarSystemEphemeris::new()
        .states(
            &orientation,
            &stargaze_astro::minor_bodies::SolarSystemData::default(),
        )
        .into_iter()
        .find(|state| state.id == BodyId::Major(Body::Sun))
        .map(|state| state.direction_j2000)
        .expect("sun state");

    for satellite in &satellites {
        let Some(observation) = satellite.observe(&orientation, sun_direction) else {
            continue;
        };
        let (azimuth_rad, altitude_rad) = azimuth_altitude_rad(
            orientation.horizontal_from_j2000_vector(observation.direction_j2000),
        );

        if altitude_rad > 0.0 {
            println!(
                "{:<28} az {:6.1}° alt {:5.1}° range {:7.0} km sunlit {}",
                satellite.name,
                azimuth_rad.to_degrees(),
                altitude_rad.to_degrees(),
                observation.distance_km,
                observation.is_sunlit
            );
        }
    }
}
