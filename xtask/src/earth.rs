//! Earth data for the location picker and the light pollution model:
//! a coastline distance field from Natural Earth (public domain) and night
//! lights from NASA's Black Marble 2016 (public domain).

use std::path::Path;

use anyhow::{Context, Result};
use image::{GrayAlphaImage, GrayImage, Luma, LumaA, imageops::FilterType};
use rayon::prelude::*;
use serde_json::Value;

use stargaze_assets::banded::encode_banded;

use crate::{
    download,
    jxl::{LOSSLESS, encode_gray_alpha},
    write_output,
};

const LAND_URL: &str = "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_10m_land.geojson";
const NIGHT_LIGHTS_URL: &str = "https://assets.science.nasa.gov/content/dam/science/esd/eo/images/imagerecords/144000/144897/BlackMarble_2016_3km_gray.jpg";
const MASK_WIDTH: u32 = 8_192;
const MASK_HEIGHT: u32 = 4_096;
const GLOBE_WIDTH: u32 = 4_096;
const GLOBE_HEIGHT: u32 = 2_048;
/// 0.05° cells, matching `LIGHT_GRID_*` in the app's light pollution model.
const LIGHT_GRID_WIDTH: u32 = 7_200;
const LIGHT_GRID_HEIGHT: u32 = 3_600;
const DISTANCE_FIELD_RANGE_PX: f32 = 8.0;
/// Bands of 10° of latitude; a 300 km radius never needs more than three.
const LIGHT_GRID_ROWS_PER_BAND: u32 = 200;
const LIGHT_GRID_ZSTD_LEVEL: i32 = 19;

/// Writes the banded light pollution grid and returns the globe's archive entry.
pub fn build(output_directory: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let land = rasterize_land(&download(LAND_URL)?)?;
    let distance_field = signed_distance_field(&land, MASK_WIDTH, MASK_HEIGHT);
    let coastline = image::imageops::resize(
        &distance_field,
        GLOBE_WIDTH,
        GLOBE_HEIGHT,
        FilterType::Triangle,
    );
    let night_lights = image::load_from_memory(&download(NIGHT_LIGHTS_URL)?)
        .context("decoding Black Marble")?
        .to_luma8();
    let globe_lights = image::imageops::resize(
        &night_lights,
        GLOBE_WIDTH,
        GLOBE_HEIGHT,
        FilterType::Triangle,
    );
    let light_grid = image::imageops::resize(
        &night_lights,
        LIGHT_GRID_WIDTH,
        LIGHT_GRID_HEIGHT,
        FilterType::Triangle,
    );
    let globe = GrayAlphaImage::from_fn(GLOBE_WIDTH, GLOBE_HEIGHT, |x, y| {
        LumaA([
            coastline.get_pixel(x, y).0[0],
            globe_lights.get_pixel(x, y).0[0],
        ])
    });
    let compressed_bands = light_grid
        .as_raw()
        .chunks((LIGHT_GRID_WIDTH * LIGHT_GRID_ROWS_PER_BAND) as usize)
        .map(|band| Ok(zstd::bulk::compress(band, LIGHT_GRID_ZSTD_LEVEL)?))
        .collect::<Result<Vec<_>>>()?;

    write_output(
        &output_directory.join("night_lights.sgzb"),
        &encode_banded(
            LIGHT_GRID_WIDTH,
            LIGHT_GRID_HEIGHT,
            LIGHT_GRID_ROWS_PER_BAND,
            &compressed_bands,
        ),
    )?;

    Ok(vec![(
        "earth".to_owned(),
        encode_gray_alpha(&globe, LOSSLESS)?,
    )])
}

/// Equirectangular land mask (255 = land) from `GeoJSON` polygons, filled with the even-odd rule.
fn rasterize_land(geojson: &[u8]) -> Result<Vec<bool>> {
    let document: Value = serde_json::from_slice(geojson)?;
    let rings: Vec<Vec<(f64, f64)>> = document["features"]
        .as_array()
        .context("GeoJSON has no features")?
        .iter()
        .flat_map(|feature| polygon_rings(&feature["geometry"]))
        .collect();
    let edges: Vec<((f64, f64), (f64, f64))> = rings
        .iter()
        .flat_map(|ring| {
            ring.iter()
                .zip(ring.iter().cycle().skip(1))
                .map(|(&start, &end)| (to_pixel(start), to_pixel(end)))
        })
        .collect();
    let rows: Vec<Vec<bool>> = (0..MASK_HEIGHT)
        .into_par_iter()
        .map(|row| {
            let center_y = f64::from(row) + 0.5;
            let mut crossings: Vec<f64> = edges
                .iter()
                .filter(|((_, start_y), (_, end_y))| (*start_y <= center_y) != (*end_y <= center_y))
                .map(|((start_x, start_y), (end_x, end_y))| {
                    start_x + (center_y - start_y) / (end_y - start_y) * (end_x - start_x)
                })
                .collect();

            crossings.sort_by(f64::total_cmp);

            (0..MASK_WIDTH)
                .map(|column| {
                    let center_x = f64::from(column) + 0.5;

                    crossings
                        .iter()
                        .filter(|crossing| **crossing < center_x)
                        .count()
                        % 2
                        == 1
                })
                .collect()
        })
        .collect();

    Ok(rows.into_iter().flatten().collect())
}

pub fn polygon_rings(geometry: &Value) -> Vec<Vec<(f64, f64)>> {
    let parse_ring = |ring: &Value| -> Vec<(f64, f64)> {
        ring.as_array()
            .into_iter()
            .flatten()
            .filter_map(|point| Some((point[0].as_f64()?, point[1].as_f64()?)))
            .collect()
    };
    let polygons: Vec<&Value> = match geometry["type"].as_str() {
        Some("Polygon") => vec![&geometry["coordinates"]],
        Some("MultiPolygon") => geometry["coordinates"]
            .as_array()
            .into_iter()
            .flatten()
            .collect(),
        _ => Vec::new(),
    };

    polygons
        .into_iter()
        .flat_map(|polygon| polygon.as_array().into_iter().flatten().map(parse_ring))
        .collect()
}

fn to_pixel((longitude_deg, latitude_deg): (f64, f64)) -> (f64, f64) {
    (
        (longitude_deg + 180.0) / 360.0 * f64::from(MASK_WIDTH),
        (90.0 - latitude_deg) / 180.0 * f64::from(MASK_HEIGHT),
    )
}

/// Signed distance to the coastline, 128 at the coast, larger on land.
fn signed_distance_field(mask: &[bool], width: u32, height: u32) -> GrayImage {
    let outside = squared_distance_transform(mask, width, height);
    let inverted: Vec<bool> = mask.iter().map(|is_land| !is_land).collect();
    let inside = squared_distance_transform(&inverted, width, height);

    GrayImage::from_fn(width, height, |x, y| {
        let index = (y * width + x) as usize;
        let signed_px = (inside[index].sqrt() - outside[index].sqrt()) as f32;
        let normalized = 0.5 + 0.5 * (signed_px / DISTANCE_FIELD_RANGE_PX).clamp(-1.0, 1.0);

        Luma([(normalized * 255.0).round() as u8])
    })
}

/// Squared Euclidean distance from each pixel to the nearest `true` pixel (Felzenszwalb & Huttenlocher).
fn squared_distance_transform(mask: &[bool], width: u32, height: u32) -> Vec<f64> {
    let (width, height) = (width as usize, height as usize);
    let infinity = 1e12_f64;
    let initial: Vec<f64> = mask
        .iter()
        .map(|&is_set| if is_set { 0.0 } else { infinity })
        .collect();
    let by_columns: Vec<Vec<f64>> = (0..width)
        .into_par_iter()
        .map(|column| {
            let values: Vec<f64> = (0..height)
                .map(|row| initial[row * width + column])
                .collect();

            distance_transform_1d(&values)
        })
        .collect();

    (0..height)
        .into_par_iter()
        .flat_map_iter(|row| {
            let values: Vec<f64> = by_columns.iter().map(|column| column[row]).collect();

            distance_transform_1d(&values)
        })
        .collect()
}

fn distance_transform_1d(values: &[f64]) -> Vec<f64> {
    let count = values.len();
    let mut parabola_vertices = vec![0_usize; count];
    let mut boundaries = vec![0.0_f64; count + 1];
    let mut rightmost = 0_usize;

    boundaries[0] = f64::NEG_INFINITY;
    boundaries[1] = f64::INFINITY;

    for position in 1..count {
        let intersection = |vertex: usize| {
            ((values[position] + (position * position) as f64)
                - (values[vertex] + (vertex * vertex) as f64))
                / (2.0 * (position as f64 - vertex as f64))
        };
        let mut boundary = intersection(parabola_vertices[rightmost]);

        while boundary <= boundaries[rightmost] {
            rightmost -= 1;
            boundary = intersection(parabola_vertices[rightmost]);
        }

        rightmost += 1;
        parabola_vertices[rightmost] = position;
        boundaries[rightmost] = boundary;
        boundaries[rightmost + 1] = f64::INFINITY;
    }

    let mut current = 0_usize;

    (0..count)
        .map(|position| {
            while boundaries[current + 1] < position as f64 {
                current += 1;
            }

            let vertex = parabola_vertices[current];
            let offset = position as f64 - vertex as f64;

            offset * offset + values[vertex]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_transform_measures_squared_distance() {
        let infinity = 1e12_f64;
        let distances =
            distance_transform_1d(&[infinity, infinity, 0.0, infinity, infinity, infinity]);

        assert_eq!(distances, vec![4.0, 1.0, 0.0, 1.0, 4.0, 9.0]);
    }
}
