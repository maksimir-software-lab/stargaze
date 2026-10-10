//! Turns JPEG XL sources into GPU-ready textures: full mip chains built in linear
//! light, BC7 compressed for color, raw two-channel for data maps.

use image::{Rgba32FImage, RgbaImage, imageops::FilterType};
use jxl_oxide::JxlImage;
use rayon::prelude::*;
use thiserror::Error;

use crate::texture::{TextureEncoding, encode_texture, mip_count, mip_extent};

const MINIMUM_MIP_EXTENT: u32 = 4;
const BLOCK_EXTENT: u32 = 4;
const GRAY_CHANNELS: usize = 1;
const GRAY_ALPHA_CHANNELS: usize = 2;
const RGB_CHANNELS: usize = 3;
const RGBA_CHANNELS: usize = 4;

#[derive(Debug, Error)]
pub enum TranscodeError {
    #[error("could not decode JPEG XL: {0}")]
    Decode(String),
    #[error("texture layers differ in size")]
    MismatchedLayers,
}

/// Decodes a JPEG XL image to 8-bit RGBA; gray maps to all color channels.
pub fn decode_jxl(bytes: &[u8]) -> Result<RgbaImage, TranscodeError> {
    let image = JxlImage::builder()
        .read(bytes)
        .map_err(|error| TranscodeError::Decode(error.to_string()))?;
    let render = image
        .render_frame(0)
        .map_err(|error| TranscodeError::Decode(error.to_string()))?;
    let mut stream = render.stream();
    let (width, height, channels) = (stream.width(), stream.height(), stream.channels() as usize);
    let mut samples = vec![0_u8; width as usize * height as usize * channels];

    stream.write_to_buffer(&mut samples);

    let pixels: Vec<u8> = samples
        .chunks_exact(channels)
        .flat_map(|pixel| match (channels, pixel) {
            (GRAY_CHANNELS, [gray]) => [*gray, *gray, *gray, u8::MAX],
            (GRAY_ALPHA_CHANNELS, [gray, alpha]) => [*gray, *gray, *gray, *alpha],
            (RGB_CHANNELS, [red, green, blue]) => [*red, *green, *blue, u8::MAX],
            (RGBA_CHANNELS, [red, green, blue, alpha]) => [*red, *green, *blue, *alpha],
            _ => [0, 0, 0, u8::MAX],
        })
        .collect();

    RgbaImage::from_raw(width, height, pixels)
        .ok_or_else(|| TranscodeError::Decode("unexpected sample count".to_owned()))
}

/// Builds a BC7 texture array with full mip chains from equally sized sRGB JPEG XL layers.
pub fn transcode_color_layers(sources: &[&[u8]]) -> Result<Vec<u8>, TranscodeError> {
    let layers = sources
        .par_iter()
        .map(|source| decode_jxl(source))
        .collect::<Result<Vec<_>, _>>()?;

    encode_bc7_srgb_layers(&layers)
}

/// Builds a two channel linear texture with mips from a gray+alpha JPEG XL data map.
pub fn transcode_two_channel_map(source: &[u8]) -> Result<Vec<u8>, TranscodeError> {
    let image = decode_jxl(source)?;
    let (width, height) = image.dimensions();
    let first: Vec<u8> = image.pixels().map(|pixel| pixel.0[0]).collect();
    let second: Vec<u8> = image.pixels().map(|pixel| pixel.0[3]).collect();

    Ok(encode_rg8_linear(&first, &second, width, height))
}

pub fn encode_bc7_srgb_layers(layers: &[RgbaImage]) -> Result<Vec<u8>, TranscodeError> {
    let (width, height) = layers
        .first()
        .map_or((BLOCK_EXTENT, BLOCK_EXTENT), RgbaImage::dimensions);

    if layers
        .iter()
        .any(|layer| layer.dimensions() != (width, height))
    {
        return Err(TranscodeError::MismatchedLayers);
    }

    let mip_count = mip_count(width, height, MINIMUM_MIP_EXTENT);
    let encoded_layers: Vec<Vec<u8>> = layers
        .par_iter()
        .map(|layer| {
            let linear = to_linear(layer);

            (0..mip_count)
                .into_par_iter()
                .map(|level| {
                    let resized = if level == 0 {
                        linear.clone()
                    } else {
                        image::imageops::resize(
                            &linear,
                            mip_extent(width, level),
                            mip_extent(height, level),
                            FilterType::Triangle,
                        )
                    };

                    compress_bc7(&to_srgb(&resized))
                })
                .collect::<Vec<_>>()
                .concat()
        })
        .collect();

    Ok(encode_texture(
        TextureEncoding::Bc7Srgb,
        width,
        height,
        mip_count,
        &encoded_layers,
    ))
}

fn encode_rg8_linear(first: &[u8], second: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mip_count = mip_count(width, height, MINIMUM_MIP_EXTENT);
    let base = Rgba32FImage::from_fn(width, height, |x, y| {
        let index = (y * width + x) as usize;

        image::Rgba([
            f32::from(first.get(index).copied().unwrap_or_default()) / 255.0,
            f32::from(second.get(index).copied().unwrap_or_default()) / 255.0,
            0.0,
            1.0,
        ])
    });
    let layer: Vec<u8> = (0..mip_count)
        .flat_map(|level| {
            let resized = if level == 0 {
                base.clone()
            } else {
                image::imageops::resize(
                    &base,
                    mip_extent(width, level),
                    mip_extent(height, level),
                    FilterType::Triangle,
                )
            };

            resized
                .pixels()
                .flat_map(|pixel| {
                    let [red, green, _, _] = pixel.0;

                    [quantize(red), quantize(green)]
                })
                .collect::<Vec<_>>()
        })
        .collect();

    encode_texture(
        TextureEncoding::Rg8Linear,
        width,
        height,
        mip_count,
        &[layer],
    )
}

fn compress_bc7(image: &RgbaImage) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let padded_width = width.div_ceil(BLOCK_EXTENT) * BLOCK_EXTENT;
    let padded_height = height.div_ceil(BLOCK_EXTENT) * BLOCK_EXTENT;
    let padded = if (padded_width, padded_height) == (width, height) {
        image.clone()
    } else {
        RgbaImage::from_fn(padded_width, padded_height, |x, y| {
            *image.get_pixel(x.min(width - 1), y.min(height - 1))
        })
    };
    let surface = intel_tex_2::RgbaSurface {
        data: padded.as_raw(),
        width: padded_width,
        height: padded_height,
        stride: padded_width * 4,
    };

    intel_tex_2::bc7::compress_blocks(&intel_tex_2::bc7::alpha_basic_settings(), &surface)
}

pub fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

pub fn quantize(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub fn to_linear(image: &RgbaImage) -> Rgba32FImage {
    Rgba32FImage::from_fn(image.width(), image.height(), |x, y| {
        let [red, green, blue, alpha] = image.get_pixel(x, y).0;

        image::Rgba([
            srgb_to_linear(f32::from(red) / 255.0),
            srgb_to_linear(f32::from(green) / 255.0),
            srgb_to_linear(f32::from(blue) / 255.0),
            f32::from(alpha) / 255.0,
        ])
    })
}

pub fn to_srgb(image: &Rgba32FImage) -> RgbaImage {
    RgbaImage::from_fn(image.width(), image.height(), |x, y| {
        let [red, green, blue, alpha] = image.get_pixel(x, y).0;

        image::Rgba([
            quantize(linear_to_srgb(red)),
            quantize(linear_to_srgb(green)),
            quantize(linear_to_srgb(blue)),
            quantize(alpha),
        ])
    })
}
