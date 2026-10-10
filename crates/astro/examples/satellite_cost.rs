//! Compares direct SGP4 with interpolated states on a cached `CelesTrak` file.
//!
//! `cargo run --release -p stargaze-astro --example satellite_cost -- <gp.json>`

use std::{env, fs, hint::black_box, time::Instant};

use glam::DVec3;
use stargaze_astro::{
    Epoch, Observer, SkyOrientation,
    satellites::{SatelliteState, interpolate_state, parse_general_perturbations},
};

const REPETITIONS: u32 = 20;
const GRID_SPACINGS_SECONDS: [f64; 4] = [30.0, 60.0, 120.0, 300.0];
const ARCSECONDS_PER_RADIAN: f64 = 206_264.806;
const INTERPOLATION_FRACTION: f64 = 0.37;

fn milliseconds_per_repetition(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1e3 / f64::from(REPETITIONS)
}

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [path] = arguments.as_slice() else {
        eprintln!("usage: satellite_cost <gp.json>");
        return;
    };
    let satellites = parse_general_perturbations(&fs::read_to_string(path).expect("readable file"))
        .expect("valid json");
    let observer = Observer::from_degrees(43.85, 18.41, 500.0);
    let epoch = Epoch::now();
    let orientation = SkyOrientation::new(epoch, observer);
    let observer_teme_km =
        orientation.earth_fixed_from_teme().transpose() * observer.earth_fixed_position_km();

    println!("{} satellites", satellites.len());

    let started = Instant::now();

    for _ in 0..REPETITIONS {
        for satellite in &satellites {
            black_box(satellite.observe(&orientation, DVec3::X));
        }
    }

    println!(
        "SGP4 observe per frame:     {:7.3} ms",
        milliseconds_per_repetition(started)
    );

    for spacing_seconds in GRID_SPACINGS_SECONDS {
        let end_epoch = epoch.offset_by_seconds(spacing_seconds);
        let grid: Vec<(SatelliteState, SatelliteState)> = satellites
            .iter()
            .filter_map(|satellite| {
                Some((satellite.state_at(epoch)?, satellite.state_at(end_epoch)?))
            })
            .collect();
        let started = Instant::now();

        for _ in 0..REPETITIONS {
            for (start, end) in &grid {
                black_box(interpolate_state(
                    start,
                    end,
                    spacing_seconds,
                    spacing_seconds * INTERPOLATION_FRACTION,
                ));
            }
        }

        let interpolation_ms = milliseconds_per_repetition(started);
        let middle_epoch = epoch.offset_by_seconds(spacing_seconds / 2.0);
        let sorted_errors_arcsec = {
            let mut errors_arcsec: Vec<f64> = satellites
                .iter()
                .zip(&grid)
                .filter_map(|(satellite, (start, end))| {
                    let exact = satellite.state_at(middle_epoch)?.position_km;
                    let interpolated =
                        interpolate_state(start, end, spacing_seconds, spacing_seconds / 2.0)
                            .position_km;

                    Some(
                        (exact - observer_teme_km).angle_between(interpolated - observer_teme_km)
                            * ARCSECONDS_PER_RADIAN,
                    )
                })
                .collect();

            errors_arcsec.sort_by(f64::total_cmp);
            errors_arcsec
        };
        let median_arcsec = sorted_errors_arcsec
            .get(sorted_errors_arcsec.len() / 2)
            .copied()
            .unwrap_or_default();
        let maximum_arcsec = sorted_errors_arcsec.last().copied().unwrap_or_default();

        println!(
            "{spacing_seconds:3.0} s grid, interpolate: {interpolation_ms:7.3} ms, error median {median_arcsec:6.3}\" max {maximum_arcsec:6.2}\""
        );
    }
}
