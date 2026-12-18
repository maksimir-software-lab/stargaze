//! Render individual Gaia detections around Messier and Caldwell globular clusters.
//! Gaia misses stars in crowded cores, so keep a soft unresolved component underneath.

use super::{
    DeepSkyKind, DeepSkyObject, Result, Rgba32FImage, RgbaImage, SPRITE_SIZE_PX, SpriteEntry, fs,
    luminance, smoothstep, to_srgb, workspace_root,
};
use crate::gaia;
use serde::Deserialize;

const FIELD_TO_DIAMETER: f64 = 1.4;
const MIN_FIELD_ARCMIN: f64 = 6.0;
const GAIA_ARCHIVE: &str = "https://gea.esac.esa.int/archive/";

fn cache_path(name: &str, ra: f64, dec: f64, field: f64) -> std::path::PathBuf {
    workspace_root().join(format!(
        "target/xtask-cache/cluster-{name}-{ra:.6}-{dec:.6}-{field:.3}.csv"
    ))
}

pub(super) fn entries(objects: &[DeepSkyObject]) -> Result<Vec<SpriteEntry>> {
    let mut entries = Vec::new();
    for object in objects {
        if object.record.kind() != DeepSkyKind::GlobularCluster {
            continue;
        }
        let Some(name) = object.names.designations.iter().find(|name| {
            name.strip_prefix(['M', 'C'])
                .is_some_and(|number| number.parse::<u8>().is_ok())
        }) else {
            continue;
        };
        let [x, y, z] = object.record.direction_j2000.map(f64::from);
        let ra = y.atan2(x).to_degrees().rem_euclid(360.0);
        let dec = z.asin().to_degrees();
        let field =
            (f64::from(object.record.major_axis_rad).to_degrees() * 60.0 * FIELD_TO_DIAMETER)
                .max(MIN_FIELD_ARCMIN);
        let path = cache_path(name, ra, dec, field);
        if !path.exists() {
            let radius = field / 120.0;
            let query = format!(
                "SELECT ra,dec,phot_g_mean_mag,bp_rp FROM gaiadr3.gaia_source WHERE 1=CONTAINS(POINT('ICRS',ra,dec),CIRCLE('ICRS',{ra:.6},{dec:.6},{radius:.7})) AND phot_g_mean_mag IS NOT NULL"
            );
            let csv = gaia::run_query(&query)?;
            anyhow::ensure!(
                csv.starts_with(b"ra,dec,phot_g_mean_mag,bp_rp"),
                "invalid Gaia response for {name}"
            );
            fs::write(path, csv)?;
        }
        entries.push(SpriteEntry {
            object: name.clone(),
            catalog_designation: name.clone(),
            diffuse_magnitude: None,
            download_url: GAIA_ARCHIVE.into(),
            mirror_horizontal: false,
            center_ra_deg: None,
            center_dec_deg: None,
            ra_deg: ra,
            dec_deg: dec,
            fov_width_arcmin: field,
            fov_height_arcmin: field,
            north_angle_deg: 0.0,
            credit: "Stargaze rendering from ESA/Gaia/DPAC DR3".into(),
            license: "CC BY-SA 4.0".into(),
            page_url: GAIA_ARCHIVE.into(),
        });
    }
    Ok(entries)
}

#[derive(Deserialize)]
struct Detection {
    ra: f64,
    dec: f64,
    phot_g_mean_mag: f32,
    bp_rp: Option<f32>,
}

pub(super) fn render(entry: &SpriteEntry) -> Result<(RgbaImage, f32)> {
    let path = cache_path(
        &entry.object,
        entry.ra_deg,
        entry.dec_deg,
        entry.fov_width_arcmin,
    );
    let mut reader = csv::Reader::from_path(path)?;
    let center = SPRITE_SIZE_PX as f32 * 0.5;
    let scale = f64::from(SPRITE_SIZE_PX) * 60.0 / entry.fov_width_arcmin;
    let mut image = Rgba32FImage::new(SPRITE_SIZE_PX, SPRITE_SIZE_PX);
    let mut count = 0;
    for row in reader.deserialize::<Detection>() {
        let star = row?;
        count += 1;
        let x =
            center - ((star.ra - entry.ra_deg) * scale * entry.dec_deg.to_radians().cos()) as f32;
        let y = center - ((star.dec - entry.dec_deg) * scale) as f32;
        let radius = (x - center).hypot(y - center) / center;
        let weight = 1.0 - smoothstep(0.42, 0.98, radius);
        let flux = 10_f32.powf(0.29 * (16.0 - star.phot_g_mean_mag)).min(3.0) * weight;
        let warmth = (star.bp_rp.unwrap_or(1.0) - 0.8).clamp(-1.0, 1.0);
        let color = [1.0 + 0.2 * warmth, 0.93, 0.94 - 0.42 * warmth];
        for py in y as i32 - 2..=y as i32 + 2 {
            for px in x as i32 - 2..=x as i32 + 2 {
                let Some(pixel) = image.get_pixel_mut_checked(px as u32, py as u32) else {
                    continue;
                };
                let distance_sq = (px as f32 - x).powi(2) + (py as f32 - y).powi(2);
                let value = flux * (-distance_sq * 1.25).exp();
                for (channel, tint) in pixel.0.iter_mut().zip(color) {
                    *channel += value * tint;
                }
            }
        }
    }
    anyhow::ensure!(
        (1..2_000_000).contains(&count),
        "empty or truncated Gaia cluster"
    );
    let mut total = 0.0;
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let radius = (x as f32 - center).hypot(y as f32 - center) / center;
        let core = 0.75 / (1.0 + (radius / 0.115).powi(2)).powf(1.5)
            * (1.0 - smoothstep(0.5, 1.0, radius));
        for (channel, tint) in pixel.0.iter_mut().zip([1.0, 0.9, 0.72]) {
            *channel = 1.0 - (-*channel - core * tint).exp();
        }
        pixel.0[3] = 1.0;
        total += luminance(pixel.0);
    }
    Ok((
        to_srgb(&image),
        total / (SPRITE_SIZE_PX * SPRITE_SIZE_PX) as f32,
    ))
}
