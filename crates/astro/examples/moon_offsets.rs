//! Prints moon offsets from their planet: `cargo run -p stargaze-astro --example moon_offsets`.

use stargaze_astro::{
    Epoch, Observer, SkyOrientation, frames::right_ascension_declination_rad,
    minor_bodies::SolarSystemData, solar_system::SolarSystemEphemeris,
};

fn main() {
    let data: SolarSystemData = postcard::from_bytes(
        &stargaze_assets::compression::decompress(include_bytes!(
            "../../../assets/catalogs/solar_system.bin.zst"
        ))
        .expect("valid zstd stream"),
    )
    .expect("valid data");
    let orientation = SkyOrientation::new(
        Epoch::from_julian_date_utc(2_461_322.5),
        Observer::from_degrees(0.0, 0.0, 0.0),
    );
    let states = SolarSystemEphemeris::new().states(&orientation, &data);

    for state in &states {
        let (right_ascension_rad, declination_rad) =
            right_ascension_declination_rad(state.direction_j2000);

        println!(
            "{:10} {:.6} {:.6} mag {:.2}",
            state.id.name(&data),
            right_ascension_rad.to_degrees(),
            declination_rad.to_degrees(),
            state.visual_magnitude
        );
    }
}
