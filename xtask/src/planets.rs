//! Surface maps for the Moon and planets plus Saturn's ring profile, from
//! Solar System Scope (CC BY 4.0), which in turn derive from NASA mission data.

use anyhow::{Context, Result};
use image::{RgbaImage, imageops::FilterType};

use crate::{
    download,
    jxl::{Distance, encode_color},
};

const TEXTURE_BASE_URL: &str = "https://www.solarsystemscope.com/textures/download/";
const MOON_TEXTURE: &str = "2k_moon.jpg";
/// Layer order must match `PlanetTexture` in the renderer.
const PLANET_TEXTURES: [&str; 7] = [
    "2k_mercury.jpg",
    "2k_venus_atmosphere.jpg",
    "2k_mars.jpg",
    "2k_jupiter.jpg",
    "2k_saturn.jpg",
    "2k_uranus.jpg",
    "2k_neptune.jpg",
];
const SATURN_RING_TEXTURE: &str = "2k_saturn_ring_alpha.png";
const MOON_SIZE: (u32, u32) = (2_048, 1_024);
const PLANET_SIZE: (u32, u32) = (1_024, 512);
const RING_PROFILE_WIDTH: u32 = 1_024;
const RING_PROFILE_HEIGHT: u32 = 64;
const JXL_DISTANCE: Distance = Distance(0.8);

/// Returns archive entries for the Moon, the planets (in `PlanetTexture` order) and Saturn's ring.
pub fn build() -> Result<Vec<(String, Vec<u8>)>> {
    let (moon_width, moon_height) = MOON_SIZE;
    let (planet_width, planet_height) = PLANET_SIZE;
    let moon = (
        "moon".to_owned(),
        encode_color(
            &load_resized(MOON_TEXTURE, moon_width, moon_height)?,
            JXL_DISTANCE,
        )?,
    );
    let planets = PLANET_TEXTURES
        .iter()
        .enumerate()
        .map(|(layer, name)| {
            Ok((
                format!("planet/{layer}"),
                encode_color(
                    &load_resized(name, planet_width, planet_height)?,
                    JXL_DISTANCE,
                )?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let ring = (
        "saturn_ring".to_owned(),
        encode_color(&ring_profile()?, JXL_DISTANCE)?,
    );

    Ok(std::iter::once(moon)
        .chain(planets)
        .chain(std::iter::once(ring))
        .collect())
}

fn load_resized(name: &str, width: u32, height: u32) -> Result<RgbaImage> {
    let image = image::load_from_memory(&download(&format!("{TEXTURE_BASE_URL}{name}"))?)
        .with_context(|| format!("decoding {name}"))?
        .to_rgba8();

    Ok(image::imageops::resize(
        &image,
        width,
        height,
        FilterType::Lanczos3,
    ))
}

/// Averages the ring texture across its short axis into a radial profile, inner edge first.
fn ring_profile() -> Result<RgbaImage> {
    let ring = image::load_from_memory(&download(&format!(
        "{TEXTURE_BASE_URL}{SATURN_RING_TEXTURE}"
    ))?)
    .context("decoding the ring texture")?
    .to_rgba8();
    let radial = image::imageops::resize(&ring, RING_PROFILE_WIDTH, 1, FilterType::Triangle);

    Ok(RgbaImage::from_fn(
        RING_PROFILE_WIDTH,
        RING_PROFILE_HEIGHT,
        |x, _| *radial.get_pixel(x, 0),
    ))
}
