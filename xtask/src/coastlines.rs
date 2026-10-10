//! Low-detail land outlines (Natural Earth 1:110m) for small maps drawn by the UI:
//! ring count (u32), then per ring a point count (u32) and longitude and latitude
//! pairs in hundredths of a degree (i16).

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::{download, earth::polygon_rings, write_compressed};

const LAND_URL: &str = "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_110m_land.geojson";
const STEPS_PER_DEGREE: f64 = 100.0;

pub fn build(output_directory: &Path) -> Result<()> {
    let document: Value = serde_json::from_slice(&download(LAND_URL)?)?;
    let rings: Vec<Vec<(f64, f64)>> = document["features"]
        .as_array()
        .context("GeoJSON has no features")?
        .iter()
        .flat_map(|feature| polygon_rings(&feature["geometry"]))
        .collect();
    let encoded: Vec<u8> = (rings.len() as u32)
        .to_le_bytes()
        .into_iter()
        .chain(rings.iter().flat_map(|ring| {
            (ring.len() as u32)
                .to_le_bytes()
                .into_iter()
                .chain(ring.iter().flat_map(|(longitude_deg, latitude_deg)| {
                    [longitude_deg, latitude_deg]
                        .into_iter()
                        .flat_map(|degrees| {
                            ((degrees * STEPS_PER_DEGREE).round() as i16).to_le_bytes()
                        })
                }))
        }))
        .collect();

    write_compressed(&output_directory.join("coastlines.bin.zst"), &encoded)
}
