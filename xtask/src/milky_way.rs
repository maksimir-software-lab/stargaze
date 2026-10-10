//! The Milky Way background from ESA's Gaia EDR3 all-sky flux map, which is an
//! equirectangular projection in galactic coordinates with longitude increasing
//! to the left and the galactic center in the middle.

use anyhow::{Context, Result};
use image::{RgbaImage, imageops::FilterType};

use stargaze_assets::transcode::{linear_to_srgb, quantize, srgb_to_linear};

use crate::{
    download,
    jxl::{Distance, encode_color},
};

const GAIA_URL: &str = "https://sci.esa.int/documents/33580/35361/Gaia_EDR3_flux_cartesian_4k.png/4648ec09-6c63-47a5-d0da-3ab3e0b42afe?version=1.0&t=1606986362680&download=true";
const OUTPUT_WIDTH: u32 = 4_096;
const OUTPUT_HEIGHT: u32 = 2_048;
const BLACK_LEVEL_PERCENTILE: f64 = 0.02;
const WHITE_LEVEL_PERCENTILE: f64 = 0.9995;
const MEDIAN_RADIUS_PX: u32 = 1;
const JXL_DISTANCE: Distance = Distance(0.7);

/// Returns the archive entry for the Milky Way texture.
pub fn build() -> Result<Vec<(String, Vec<u8>)>> {
    let source = image::load_from_memory(&download(GAIA_URL)?)
        .context("decoding the Gaia sky map")?
        .to_rgba8();
    let despeckled = median_filter(&source, MEDIAN_RADIUS_PX);
    let resized = image::imageops::resize(
        &despeckled,
        OUTPUT_WIDTH,
        OUTPUT_HEIGHT,
        FilterType::Lanczos3,
    );
    let normalized = normalize_levels(&resized);

    Ok(vec![(
        "milky_way".to_owned(),
        encode_color(&normalized, JXL_DISTANCE)?,
    )])
}

/// Removes the faint sky floor and stretches the brightest band to full range, in linear light.
fn normalize_levels(image: &RgbaImage) -> RgbaImage {
    let channel_levels: Vec<(f32, f32)> = (0..3)
        .map(|channel| {
            let mut values: Vec<f32> = image
                .pixels()
                .map(|pixel| srgb_to_linear(f32::from(pixel.0[channel]) / 255.0))
                .collect();

            values.sort_by(f32::total_cmp);

            let percentile = |fraction: f64| {
                values
                    .get(((values.len() - 1) as f64 * fraction) as usize)
                    .copied()
                    .unwrap_or_default()
            };

            (
                percentile(BLACK_LEVEL_PERCENTILE),
                percentile(WHITE_LEVEL_PERCENTILE),
            )
        })
        .collect();

    RgbaImage::from_fn(image.width(), image.height(), |x, y| {
        let pixel = image.get_pixel(x, y).0;
        let channel = |index: usize| {
            let (black, white) = channel_levels.get(index).copied().unwrap_or((0.0, 1.0));
            let linear = srgb_to_linear(f32::from(pixel[index]) / 255.0);

            quantize(linear_to_srgb(
                ((linear - black) / (white - black)).clamp(0.0, 1.0),
            ))
        };

        image::Rgba([channel(0), channel(1), channel(2), 255])
    })
}

/// Per-channel median, which suppresses isolated bright stars and sensor grain
/// while keeping dust lanes sharp.
fn median_filter(image: &RgbaImage, radius: u32) -> RgbaImage {
    let (width, height) = image.dimensions();

    RgbaImage::from_fn(width, height, |x, y| {
        let channel = |index: usize| {
            let mut window: Vec<u8> = (y.saturating_sub(radius)..=(y + radius).min(height - 1))
                .flat_map(|sample_y| {
                    (x.saturating_sub(radius)..=(x + radius).min(width - 1))
                        .map(move |sample_x| image.get_pixel(sample_x, sample_y).0[index])
                })
                .collect();
            let middle = window.len() / 2;

            *window.select_nth_unstable(middle).1
        };

        image::Rgba([channel(0), channel(1), channel(2), 255])
    })
}
