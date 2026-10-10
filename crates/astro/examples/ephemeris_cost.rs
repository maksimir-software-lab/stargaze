//! Times one evaluation of all Solar System positions: `cargo run --release -p stargaze-astro --example ephemeris_cost`.

use std::time::Instant;

use stargaze_astro::{
    Epoch, Observer, SkyOrientation, minor_bodies::SolarSystemData,
    solar_system::SolarSystemEphemeris,
};

const ITERATIONS: u32 = 200;

fn main() {
    let observer = Observer::from_degrees(45.8, 15.97, 120.0);
    let data: SolarSystemData = postcard::from_bytes(
        &stargaze_assets::compression::decompress(include_bytes!(
            "../../../assets/catalogs/solar_system.bin.zst"
        ))
        .expect("valid zstd stream"),
    )
    .expect("valid data");
    let mut ephemeris = SolarSystemEphemeris::new();
    let start = Instant::now();
    let total: usize = (0..ITERATIONS)
        .map(|iteration| {
            let orientation = SkyOrientation::new(
                Epoch::from_unix_seconds(1_790_000_000.0 + f64::from(iteration) * 60.0),
                observer,
            );

            ephemeris.states(&orientation, &data).len()
        })
        .sum();

    println!(
        "{total} states, {:?} per evaluation",
        start.elapsed() / ITERATIONS
    );
}
