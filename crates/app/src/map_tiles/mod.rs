//! Map tiles for the location globe: OpenStreetMap vector tiles from `OpenFreeMap`,
//! cached on disk, rendered in a minimal style and stitched into one texture covering
//! the visible part of the globe.

pub mod mvt;
pub mod style;

use std::{
    f64::consts::{PI, TAU},
    fs,
    io::Read,
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
use rayon::prelude::*;
use stargaze_assets::{TextureEncoding, encode_texture};

use self::style::{TILE_SIZE_PX, render_tile};

const TILEJSON_URL: &str = "https://tiles.openfreemap.org/planet";
const TILEJSON_FRESHNESS: Duration = Duration::from_hours(7 * 24);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_TILE_BYTES: u64 = 8 * 1_024 * 1_024;
/// `OpenFreeMap` serves vector tiles up to this zoom; closer views scale them up.
const MAX_TILE_ZOOM: u8 = 14;
const MIN_TILE_ZOOM: u8 = 1;
/// The stitched texture is at most this many tiles across and down.
pub const MAX_TILES_ACROSS: u32 = 4;
const MAX_MERCATOR_LATITUDE_RAD: f64 = 1.484_422_229_745_332;

/// A rectangle of tiles at one zoom. `x_start` may run past the antimeridian.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRange {
    pub zoom: u8,
    pub x_start: i64,
    pub y_start: i64,
    pub columns: u32,
    pub rows: u32,
}

/// A rendered map covering a tile range, ready for upload.
pub struct MapImage {
    pub range: TileRange,
    /// A `stargaze_assets` texture asset in sRGB RGBA.
    pub texture: Vec<u8>,
}

fn mercator(latitude_rad: f64, longitude_rad: f64) -> (f64, f64) {
    let clamped = latitude_rad.clamp(-MAX_MERCATOR_LATITUDE_RAD, MAX_MERCATOR_LATITUDE_RAD);

    (
        0.5 + longitude_rad / TAU,
        0.5 - (PI / 4.0 + clamped / 2.0).tan().ln() / TAU,
    )
}

impl TileRange {
    /// Normalized Web Mercator rectangle: left, top, width and height in `0..1`.
    pub fn mercator_rect(&self) -> [f32; 4] {
        let tile_count = f64::from(1_u32 << self.zoom);

        [
            (self.x_start as f64 / tile_count).rem_euclid(1.0) as f32,
            (self.y_start as f64 / tile_count) as f32,
            (f64::from(self.columns) / tile_count) as f32,
            (f64::from(self.rows) / tile_count) as f32,
        ]
    }

    /// The tiles needed to show the globe at `radius_px` physical pixels, centered on
    /// `center_latitude_rad`, over `maybe_bounds` (south-west and north-east corners in
    /// degrees) or the whole world when the globe does not fill the view.
    pub fn for_view(
        radius_px: f64,
        center_latitude_rad: f64,
        maybe_bounds: Option<((f64, f64), (f64, f64))>,
    ) -> Self {
        let ideal_zoom = (TAU * radius_px * center_latitude_rad.cos().max(0.1)
            / f64::from(TILE_SIZE_PX))
        .log2()
        .floor()
        .clamp(f64::from(MIN_TILE_ZOOM), f64::from(MAX_TILE_ZOOM)) as u8;

        (MIN_TILE_ZOOM..=ideal_zoom)
            .rev()
            .map(|zoom| Self::covering(zoom, maybe_bounds))
            .find(|range| range.columns <= MAX_TILES_ACROSS && range.rows <= MAX_TILES_ACROSS)
            .unwrap_or_else(|| Self::covering(MIN_TILE_ZOOM, None))
    }

    fn covering(zoom: u8, maybe_bounds: Option<((f64, f64), (f64, f64))>) -> Self {
        let tile_count = 1_i64 << zoom;

        match maybe_bounds {
            Some(((south_deg, west_deg), (north_deg, east_deg))) => {
                let (west_x, north_y) = mercator(north_deg.to_radians(), west_deg.to_radians());
                let (east_x, south_y) = mercator(south_deg.to_radians(), east_deg.to_radians());
                let x_start = (west_x * tile_count as f64).floor() as i64;
                let x_end = (east_x * tile_count as f64).floor() as i64;
                let y_start = (north_y * tile_count as f64).floor().max(0.0) as i64;
                let y_end = ((south_y * tile_count as f64).floor() as i64).min(tile_count - 1);

                Self {
                    zoom,
                    x_start,
                    y_start,
                    columns: u32::try_from(x_end - x_start + 1)
                        .unwrap_or(u32::MAX)
                        .min(tile_count as u32),
                    rows: u32::try_from(y_end - y_start + 1).unwrap_or(u32::MAX),
                }
            }
            None => Self {
                zoom,
                x_start: 0,
                y_start: 0,
                columns: tile_count as u32,
                rows: tile_count as u32,
            },
        }
    }
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();

    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .user_agent(concat!("stargaze/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    })
}

fn cache_directory() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .context("no cache directory")?
        .join("stargaze")
        .join("map"))
}

fn download(url: &str) -> Result<Vec<u8>> {
    crate::network::ensure_online(url)?;

    let mut bytes = Vec::new();

    agent()
        .get(url)
        .call()
        .with_context(|| format!("requesting {url}"))?
        .into_body()
        .into_reader()
        .take(MAX_TILE_BYTES)
        .read_to_end(&mut bytes)?;

    Ok(bytes)
}

/// The current tile URL template, from `OpenFreeMap`'s `TileJSON`, refreshed weekly.
fn tile_template() -> Result<String> {
    let path = cache_directory()?.join("tilejson.json");
    let is_fresh = fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| {
            SystemTime::now()
                .duration_since(modified)
                .is_ok_and(|age| age < TILEJSON_FRESHNESS)
        });
    let is_usable = is_fresh || crate::network::is_offline();
    let text = if let Some(cached) = fs::read_to_string(&path).ok().filter(|_| is_usable) {
        cached
    } else {
        let downloaded = String::from_utf8(download(TILEJSON_URL)?)?;

        fs::create_dir_all(path.parent().context("cache directory")?)?;
        fs::write(&path, &downloaded)?;
        downloaded
    };
    let document: serde_json::Value = serde_json::from_str(&text)?;

    document["tiles"]
        .get(0)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .context("TileJSON has no tile URL")
}

/// A tile's bytes from the disk cache, or downloaded once and cached; tiles are
/// versioned by URL and never change.
fn tile_bytes(template: &str, zoom: u8, x: i64, y: i64) -> Result<Vec<u8>> {
    let url = template
        .replace("{z}", &zoom.to_string())
        .replace("{x}", &x.to_string())
        .replace("{y}", &y.to_string());
    let version: String = template
        .split('/')
        .rev()
        .nth(3)
        .unwrap_or("tiles")
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect();
    let path = cache_directory()?
        .join(version)
        .join(zoom.to_string())
        .join(x.to_string())
        .join(format!("{y}.pbf"));

    if let Ok(cached) = fs::read(&path) {
        return Ok(cached);
    }

    let downloaded = download(&url)?;

    fs::create_dir_all(path.parent().context("tile directory")?)?;
    fs::write(&path, &downloaded)?;

    Ok(downloaded)
}

/// Fetches, renders and stitches a tile range. Tiles that fail stay transparent.
pub fn build_image(range: TileRange) -> Result<MapImage> {
    let template = tile_template()?;
    let tile_count = 1_i64 << range.zoom;
    let width_px = range.columns * TILE_SIZE_PX;
    let height_px = range.rows * TILE_SIZE_PX;
    let tiles: Vec<(u32, u32, Option<Vec<u8>>)> = (0..range.rows)
        .flat_map(|row| (0..range.columns).map(move |column| (column, row)))
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|(column, row)| {
            let x = (range.x_start + i64::from(column)).rem_euclid(tile_count);
            let y = range.y_start + i64::from(row);
            let pixels = tile_bytes(&template, range.zoom, x, y)
                .map_err(|error| log::warn!("map tile {}/{x}/{y}: {error:#}", range.zoom))
                .ok()
                .and_then(|bytes| render_tile(&mvt::decode_tile(&bytes), range.zoom))
                .map(|pixmap| pixmap.data().to_vec());

            (column, row, pixels)
        })
        .collect();
    let tile_row_bytes = (TILE_SIZE_PX * 4) as usize;
    let mut rgba = vec![0_u8; (width_px * height_px * 4) as usize];

    for (column, row, maybe_pixels) in tiles {
        let Some(pixels) = maybe_pixels else {
            continue;
        };

        for (tile_row, source) in pixels.chunks_exact(tile_row_bytes).enumerate() {
            let target_row = (row * TILE_SIZE_PX) as usize + tile_row;
            let start = (target_row * width_px as usize + (column * TILE_SIZE_PX) as usize) * 4;

            if let Some(target) = rgba.get_mut(start..start + tile_row_bytes) {
                target.copy_from_slice(source);
            }
        }
    }

    Ok(MapImage {
        range,
        texture: encode_texture(TextureEncoding::Rgba8Srgb, width_px, height_px, 1, &[rgba]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_views_use_detailed_tiles_over_the_visible_area() {
        let radius_px = 400_000.0;
        let range = TileRange::for_view(radius_px, 0.76, Some(((43.7, 18.2), (43.95, 18.6))));
        let [_, _, width, height] = range.mercator_rect();

        assert!(range.zoom >= 10, "zoom {}", range.zoom);
        assert!(range.columns <= MAX_TILES_ACROSS && range.rows <= MAX_TILES_ACROSS);
        assert!(width > 0.0 && height > 0.0);
    }

    #[test]
    fn the_whole_world_fits_at_low_zoom() {
        let range = TileRange::for_view(300.0, 0.0, None);

        assert!(range.zoom <= 2);
        assert_eq!(range.columns, 1 << range.zoom);
        assert_eq!(range.mercator_rect(), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn ranges_may_cross_the_antimeridian() {
        let range = TileRange::covering(4, Some(((-20.0, 170.0), (-10.0, 185.0))));

        assert!(range.columns >= 2);
        assert!(range.x_start + i64::from(range.columns) > 16);
    }
}
