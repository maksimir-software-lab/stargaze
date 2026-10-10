//! The local landscape: elevation tiles from AWS Terrain Tiles (Terrarium encoding),
//! cached on disk, ray-marched into the skyline seen from the observer.

use std::{
    collections::HashMap,
    f64::consts::{PI, TAU},
    fs,
    io::Read,
    path::PathBuf,
    sync::OnceLock,
    time::Duration,
};

use anyhow::{Context, Result};
use rayon::prelude::*;
use stargaze_assets::{TextureEncoding, encode_texture};

const TILE_URL: &str = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_TILE_BYTES: u64 = 4 * 1_024 * 1_024;
const TILE_SIZE_PX: usize = 256;
const TERRARIUM_OFFSET_M: f64 = 32_768.0;
/// Detailed tiles (about 25 m per pixel at mid latitudes) cover the near field.
const NEAR_ZOOM: u8 = 12;
const NEAR_RADIUS_M: f64 = 15_000.0;
/// Coarse tiles (about 200 m per pixel) reach distant ranges.
const FAR_ZOOM: u8 = 9;
const FAR_RADIUS_M: f64 = 150_000.0;
/// Nearer samples mostly measure the slope underfoot, which a DEM resolves poorly.
const MIN_RAY_DISTANCE_M: f64 = 60.0;
const RAY_STEP_FACTOR: f64 = 1.012;
pub const AZIMUTH_COUNT: usize = 720;
const EARTH_RADIUS_M: f64 = 6_371_000.0;
/// Standard terrestrial refraction coefficient: light bends over the curve of the Earth.
const REFRACTION_COEFFICIENT: f64 = 0.13;
const EYE_HEIGHT_M: f64 = 1.7;
/// The skyline texture stores altitudes in this range, matching the scene shaders.
const MIN_ALTITUDE_DEG: f64 = -10.0;
const ALTITUDE_RANGE_DEG: f64 = 60.0;
const MAX_MERCATOR_LATITUDE_RAD: f64 = 1.484_422_229_745_332;

/// Terrain altitude around the horizon and the ground elevation under the observer.
#[derive(Clone, Debug, PartialEq)]
pub struct HorizonProfile {
    /// Altitude of the skyline every `TAU / AZIMUTH_COUNT`, from north through east.
    altitudes_rad: Vec<f64>,
    pub ground_elevation_m: f64,
}

impl HorizonProfile {
    /// The skyline's altitude toward `azimuth_rad` (north through east), interpolated.
    pub fn altitude_rad(&self, azimuth_rad: f64) -> f64 {
        let position = azimuth_rad.rem_euclid(TAU) / TAU * AZIMUTH_COUNT as f64;
        let lower_index = position.floor() as usize % AZIMUTH_COUNT;
        let upper_index = (lower_index + 1) % AZIMUTH_COUNT;
        let fraction = position.fract();
        let lower = self.altitudes_rad.get(lower_index).copied().unwrap_or(0.0);
        let upper = self.altitudes_rad.get(upper_index).copied().unwrap_or(0.0);

        lower + (upper - lower) * fraction
    }

    /// Whether a horizontal direction (x east, y north, z up) points below the skyline.
    pub fn is_hiding(&self, x: f64, y: f64, z: f64) -> bool {
        let altitude_rad = self.altitude_rad(x.atan2(y));

        z < altitude_rad.sin() * (x * x + y * y + z * z).sqrt()
    }

    /// A one-row texture asset with each altitude in 16 bits across red and green.
    pub fn texture(&self) -> Vec<u8> {
        let texels: Vec<u8> = self
            .altitudes_rad
            .iter()
            .flat_map(|altitude_rad| {
                let fraction = ((altitude_rad.to_degrees() - MIN_ALTITUDE_DEG)
                    / ALTITUDE_RANGE_DEG)
                    .clamp(0.0, 1.0);

                ((fraction * f64::from(u16::MAX)).round() as u16).to_be_bytes()
            })
            .collect();

        encode_texture(
            TextureEncoding::Rg8Linear,
            AZIMUTH_COUNT as u32,
            1,
            1,
            &[texels],
        )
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
        .join("terrain"))
}

fn tile_png(zoom: u8, x: i64, y: i64) -> Result<Vec<u8>> {
    let path = cache_directory()?
        .join(zoom.to_string())
        .join(x.to_string())
        .join(format!("{y}.png"));

    if let Ok(cached) = fs::read(&path) {
        return Ok(cached);
    }

    let url = format!("{TILE_URL}/{zoom}/{x}/{y}.png");

    crate::network::ensure_online(&url)?;

    let mut bytes = Vec::new();

    agent()
        .get(&url)
        .call()
        .with_context(|| format!("requesting {url}"))?
        .into_body()
        .into_reader()
        .take(MAX_TILE_BYTES)
        .read_to_end(&mut bytes)?;
    fs::create_dir_all(path.parent().context("tile directory")?)?;
    fs::write(&path, &bytes)?;

    Ok(bytes)
}

/// Heights in meters from a Terrarium PNG, row by row.
fn decode_heights(png: &[u8]) -> Result<Vec<f32>> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)?.into_rgb8();

    anyhow::ensure!(
        image.width() as usize == TILE_SIZE_PX && image.height() as usize == TILE_SIZE_PX,
        "unexpected terrain tile size {}x{}",
        image.width(),
        image.height()
    );

    Ok(image
        .pixels()
        .map(|pixel| {
            let [red, green, blue] = pixel.0;

            (f64::from(red) * 256.0 + f64::from(green) + f64::from(blue) / 256.0
                - TERRARIUM_OFFSET_M) as f32
        })
        .collect())
}

/// Tile-space position of a point at `zoom`: whole tiles plus fraction.
fn tile_position(zoom: u8, latitude_rad: f64, longitude_rad: f64) -> (f64, f64) {
    let tile_count = f64::from(1_u32 << zoom);
    let clamped = latitude_rad.clamp(-MAX_MERCATOR_LATITUDE_RAD, MAX_MERCATOR_LATITUDE_RAD);

    (
        (0.5 + longitude_rad / TAU) * tile_count,
        (0.5 - (PI / 4.0 + clamped / 2.0).tan().ln() / TAU) * tile_count,
    )
}

/// Elevation tiles at one zoom around the observer.
struct HeightField {
    zoom: u8,
    tiles: HashMap<(i64, i64), Vec<f32>>,
}

impl HeightField {
    fn load(zoom: u8, latitude_rad: f64, longitude_rad: f64, radius_m: f64) -> Self {
        let tile_count = 1_i64 << zoom;
        let latitude_span_rad = radius_m / EARTH_RADIUS_M;
        let longitude_span_rad = latitude_span_rad / latitude_rad.cos().max(0.05);
        let (west_x, north_y) = tile_position(
            zoom,
            latitude_rad + latitude_span_rad,
            longitude_rad - longitude_span_rad,
        );
        let (east_x, south_y) = tile_position(
            zoom,
            latitude_rad - latitude_span_rad,
            longitude_rad + longitude_span_rad,
        );
        let coordinates: Vec<(i64, i64)> = (north_y.floor() as i64..=south_y.floor() as i64)
            .filter(|y| (0..tile_count).contains(y))
            .flat_map(|y| (west_x.floor() as i64..=east_x.floor() as i64).map(move |x| (x, y)))
            .collect();
        let tiles = coordinates
            .into_par_iter()
            .filter_map(|(x, y)| {
                tile_png(zoom, x.rem_euclid(tile_count), y)
                    .and_then(|png| decode_heights(&png))
                    .map_err(|error| log::warn!("terrain tile {zoom}/{x}/{y}: {error:#}"))
                    .ok()
                    .map(|heights| ((x, y), heights))
            })
            .collect();

        Self { zoom, tiles }
    }

    fn height_at_pixel(&self, pixel_x: i64, pixel_y: i64) -> Option<f32> {
        let size = TILE_SIZE_PX as i64;
        let heights = self
            .tiles
            .get(&(pixel_x.div_euclid(size), pixel_y.div_euclid(size)))?;
        let index = pixel_y.rem_euclid(size) * size + pixel_x.rem_euclid(size);

        heights.get(index as usize).copied()
    }

    /// Bilinearly interpolated height, or `None` outside the loaded tiles.
    fn height_m(&self, latitude_rad: f64, longitude_rad: f64) -> Option<f64> {
        let (tile_x, tile_y) = tile_position(self.zoom, latitude_rad, longitude_rad);
        let pixel_x = tile_x * TILE_SIZE_PX as f64 - 0.5;
        let pixel_y = tile_y * TILE_SIZE_PX as f64 - 0.5;
        let (left, top) = (pixel_x.floor() as i64, pixel_y.floor() as i64);
        let (fraction_x, fraction_y) = (pixel_x - pixel_x.floor(), pixel_y - pixel_y.floor());
        let top_left = f64::from(self.height_at_pixel(left, top)?);
        let top_right = f64::from(self.height_at_pixel(left + 1, top)?);
        let bottom_left = f64::from(self.height_at_pixel(left, top + 1)?);
        let bottom_right = f64::from(self.height_at_pixel(left + 1, top + 1)?);
        let upper = top_left + (top_right - top_left) * fraction_x;
        let lower = bottom_left + (bottom_right - bottom_left) * fraction_x;

        Some(upper + (lower - upper) * fraction_y)
    }
}

/// The skyline from an eye at `eye_elevation_m`, given terrain heights by ground
/// distance along each azimuth.
fn trace_skyline(
    eye_elevation_m: f64,
    height_along: impl Fn(f64, f64) -> Option<f64> + Sync,
) -> Vec<f64> {
    let effective_radius_m = EARTH_RADIUS_M / (1.0 - REFRACTION_COEFFICIENT);
    let step_count =
        ((FAR_RADIUS_M / MIN_RAY_DISTANCE_M).ln() / RAY_STEP_FACTOR.ln()).ceil() as i32;

    (0..AZIMUTH_COUNT)
        .into_par_iter()
        .map(|index| {
            let azimuth_rad = index as f64 / AZIMUTH_COUNT as f64 * TAU;

            (0..=step_count)
                .map(|step| MIN_RAY_DISTANCE_M * RAY_STEP_FACTOR.powi(step))
                .filter_map(|distance_m| {
                    let height_m = height_along(azimuth_rad, distance_m)?;
                    let drop_m = distance_m * distance_m / (2.0 * effective_radius_m);

                    Some((height_m - drop_m - eye_elevation_m).atan2(distance_m))
                })
                .fold(-FAR_RADIUS_M / (2.0 * effective_radius_m), f64::max)
        })
        .collect()
}

/// Loads terrain around a place and traces its skyline for an eye `height_above_ground_m`
/// above the ground there.
pub fn horizon_profile(
    latitude_rad: f64,
    longitude_rad: f64,
    height_above_ground_m: f64,
) -> Result<HorizonProfile> {
    let (near, far) = rayon::join(
        || HeightField::load(NEAR_ZOOM, latitude_rad, longitude_rad, NEAR_RADIUS_M),
        || HeightField::load(FAR_ZOOM, latitude_rad, longitude_rad, FAR_RADIUS_M),
    );

    anyhow::ensure!(
        !near.tiles.is_empty() || !far.tiles.is_empty(),
        "no terrain tiles available"
    );

    let height_at = |point_latitude_rad: f64, point_longitude_rad: f64, distance_m: f64| {
        let maybe_near = (distance_m <= NEAR_RADIUS_M)
            .then(|| near.height_m(point_latitude_rad, point_longitude_rad))
            .flatten();

        maybe_near.or_else(|| far.height_m(point_latitude_rad, point_longitude_rad))
    };
    let ground_elevation_m = height_at(latitude_rad, longitude_rad, 0.0)
        .context("no terrain under the observer")?
        .max(0.0);
    let cos_latitude = latitude_rad.cos().max(0.05);
    let altitudes_rad = trace_skyline(
        ground_elevation_m + height_above_ground_m.max(0.0) + EYE_HEIGHT_M,
        |azimuth_rad, distance_m| {
            let angle_rad = distance_m / EARTH_RADIUS_M;

            height_at(
                latitude_rad + angle_rad * azimuth_rad.cos(),
                longitude_rad + angle_rad * azimuth_rad.sin() / cos_latitude,
                distance_m,
            )
            .map(|height_m| height_m.max(0.0))
        },
    );

    Ok(HorizonProfile {
        altitudes_rad,
        ground_elevation_m,
    })
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use super::*;

    #[test]
    fn decodes_terrarium_heights() {
        let mut image = image::RgbImage::new(TILE_SIZE_PX as u32, TILE_SIZE_PX as u32);

        image.put_pixel(0, 0, image::Rgb([128, 100, 128]));

        let mut png = std::io::Cursor::new(Vec::new());

        image
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encodable");

        let heights = decode_heights(png.get_ref()).expect("decodable");

        assert_eq!(heights.first().copied(), Some(100.5));
    }

    #[test]
    fn a_distant_ridge_rises_above_the_horizon() {
        let ridge_height_m = 1_000.0;
        let ridge_distance_m = 10_000.0;
        let altitudes_rad = trace_skyline(EYE_HEIGHT_M, |azimuth_rad, distance_m| {
            let is_ridge = azimuth_rad < PI && distance_m > ridge_distance_m;

            Some(if is_ridge { ridge_height_m } else { 0.0 })
        });
        let east = altitudes_rad.get(AZIMUTH_COUNT / 4).copied().expect("east");
        let west = altitudes_rad
            .get(AZIMUTH_COUNT * 3 / 4)
            .copied()
            .expect("west");

        assert!(
            (east.to_degrees() - 5.6).abs() < 0.3,
            "{}",
            east.to_degrees()
        );
        assert!(
            (-0.5..0.0).contains(&west.to_degrees()),
            "{}",
            west.to_degrees()
        );
    }

    #[test]
    fn profile_interpolates_and_hides_terrain() {
        let profile = HorizonProfile {
            altitudes_rad: (0..AZIMUTH_COUNT)
                .map(|index| if index < AZIMUTH_COUNT / 2 { 0.1 } else { 0.0 })
                .collect(),
            ground_elevation_m: 500.0,
        };

        assert!((profile.altitude_rad(FRAC_PI_2) - 0.1).abs() < 1e-9);
        assert!(profile.is_hiding(1.0, 0.0, 0.05));
        assert!(!profile.is_hiding(-1.0, 0.0, 0.05));
        assert!(profile.texture().len() > AZIMUTH_COUNT * 2);
    }
}

#[cfg(test)]
mod network_tests {
    use super::*;

    #[test]
    #[ignore = "downloads terrain tiles"]
    fn sarajevo_is_surrounded_by_mountains() {
        let profile = horizon_profile(43.856_f64.to_radians(), 18.413_f64.to_radians(), 0.0)
            .expect("terrain");
        let highest_deg = profile
            .altitudes_rad
            .iter()
            .copied()
            .fold(f64::MIN, f64::max)
            .to_degrees();

        println!(
            "ground {:.0} m, highest {highest_deg:.1}°",
            profile.ground_elevation_m
        );
        for index in (0..AZIMUTH_COUNT).step_by(AZIMUTH_COUNT / 16) {
            println!(
                "{:>5.1}° {:>5.2}°",
                index as f64 / 2.0,
                profile
                    .altitudes_rad
                    .get(index)
                    .copied()
                    .unwrap_or_default()
                    .to_degrees()
            );
        }

        assert!((400.0..700.0).contains(&profile.ground_elevation_m));
        assert!(highest_deg > 3.0);
    }
}
