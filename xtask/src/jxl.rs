//! JPEG XL encoding through the reference encoder, `cjxl` (libjxl).

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    process::Command,
};

use anyhow::{Context, Result, ensure};
use image::{DynamicImage, GrayAlphaImage, RgbImage, RgbaImage};

use crate::workspace_root;

/// Butteraugli distance; 1.0 is visually lossless, 0 is mathematically lossless.
#[derive(Clone, Copy, Debug)]
pub struct Distance(pub f32);

pub const LOSSLESS: Distance = Distance(0.0);
const EFFORT: &str = "9";

fn scratch_path(contents: &[u8], extension: &str) -> Result<PathBuf> {
    let directory = workspace_root().join("target/xtask-cache/jxl");
    let mut hasher = DefaultHasher::new();

    contents.hash(&mut hasher);
    fs::create_dir_all(&directory)?;

    Ok(directory.join(format!("{:016x}.{extension}", hasher.finish())))
}

fn encode(image: &DynamicImage, distance: Distance) -> Result<Vec<u8>> {
    let png_path = scratch_path(image.as_bytes(), "png")?;
    let jxl_path = png_path.with_extension(format!("{}.jxl", distance.0));

    if let Ok(cached) = fs::read(&jxl_path) {
        return Ok(cached);
    }

    image.save(&png_path).context("writing the PNG for cjxl")?;

    let status = Command::new("cjxl")
        .arg(&png_path)
        .arg(&jxl_path)
        .args([
            "--distance",
            &distance.0.to_string(),
            "--effort",
            EFFORT,
            "--quiet",
        ])
        .status()
        .context("running cjxl; install libjxl (`brew install jpeg-xl`)")?;

    ensure!(status.success(), "cjxl failed for {}", png_path.display());

    Ok(fs::read(&jxl_path)?)
}

/// Encodes color, dropping the alpha channel when it is fully opaque.
pub fn encode_color(image: &RgbaImage, distance: Distance) -> Result<Vec<u8>> {
    let is_opaque = image.pixels().all(|pixel| pixel.0[3] == u8::MAX);

    if is_opaque {
        let rgb: RgbImage = DynamicImage::ImageRgba8(image.clone()).to_rgb8();

        encode(&DynamicImage::ImageRgb8(rgb), distance)
    } else {
        encode(&DynamicImage::ImageRgba8(image.clone()), distance)
    }
}

pub fn encode_gray_alpha(image: &GrayAlphaImage, distance: Distance) -> Result<Vec<u8>> {
    encode(&DynamicImage::ImageLumaA8(image.clone()), distance)
}
