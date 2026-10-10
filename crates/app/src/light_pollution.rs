//! Artificial sky brightness from NASA Black Marble night lights.
//!
//! Upward radiance of every 0.05° cell within `MAX_DISTANCE_KM` is propagated
//! to the observer with Walker's law (brightness ∝ d^-2.5) and an extinction
//! term, calibrated so that typical city centers and dark sites land on the
//! Bortle classes measured with sky quality meters.

use std::{
    f64::consts::TAU,
    sync::{Arc, Mutex, PoisonError},
};

use stargaze_assets::banded::BandedGrid;
use stargaze_astro::Observer;

const NIGHT_LIGHTS: &[u8] = include_bytes!("../../../assets/catalogs/night_lights.sgzb");
/// Decoded bands kept around; three cover any observer, one more absorbs globe hovering.
const MAX_CACHED_BANDS: usize = 4;
const GRID_WIDTH: usize = 7_200;
const GRID_HEIGHT: usize = 3_600;
const CELL_SIZE_DEG: f64 = 0.05;
const KM_PER_DEGREE: f64 = 111.195;
const MAX_DISTANCE_KM: f64 = 300.0;
const NEAR_FIELD_KM: f64 = 1.5;
const WALKER_EXPONENT: f64 = 2.5;
const EXTINCTION_LENGTH_KM: f64 = 120.0;
const DISPLAY_GAMMA: f64 = 2.2;
const CALIBRATION_CONSTANT: f64 = 300.0;
const NATURAL_SKY_MAGNITUDE: f64 = 22.0;
const DOME_MIN_DISTANCE_KM: f64 = 8.0;
pub const DOME_SECTOR_COUNT: usize = 16;
const BORTLE_THRESHOLDS: [(f64, u8); 8] = [
    (21.99, 1),
    (21.89, 2),
    (21.69, 3),
    (20.49, 4),
    (19.50, 5),
    (18.94, 6),
    (18.38, 7),
    (17.80, 8),
];

#[derive(Clone, Debug, PartialEq)]
pub struct SkyQuality {
    /// Zenith sky brightness in mag/arcsec², natural plus artificial.
    pub sky_magnitude: f64,
    /// Artificial zenith brightness relative to the natural night sky.
    pub artificial_ratio: f64,
    /// Relative brightness of light domes toward each azimuth sector, starting north, clockwise.
    pub dome_ratios: [f64; DOME_SECTOR_COUNT],
    pub bortle_class: u8,
}

impl SkyQuality {
    pub fn pristine() -> Self {
        Self {
            sky_magnitude: NATURAL_SKY_MAGNITUDE,
            artificial_ratio: 0.0,
            dome_ratios: [0.0; DOME_SECTOR_COUNT],
            bortle_class: 1,
        }
    }

    /// Naked-eye limiting magnitude at the zenith for this sky brightness.
    pub fn naked_eye_limiting_magnitude(&self) -> f64 {
        7.93 - 5.0 * (10_f64.powf(4.316 - self.sky_magnitude / 5.0) + 1.0).log10()
    }
}

type DecodedBand = (usize, Arc<Vec<u8>>);

static BAND_CACHE: Mutex<Vec<DecodedBand>> = Mutex::new(Vec::new());

/// Rows of the night light grid, decompressing only the bands that are touched.
struct RowSource<'a> {
    grid: BandedGrid<'a>,
    bands: Vec<DecodedBand>,
}

impl RowSource<'_> {
    fn row(&mut self, row: usize) -> Option<&[u8]> {
        let band = row / self.grid.rows_per_band.max(1);

        if !self.bands.iter().any(|(index, _)| *index == band) {
            let mut cache = BAND_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            let decoded = if let Some((_, cached)) = cache.iter().find(|(index, _)| *index == band)
            {
                cached.clone()
            } else {
                let decoded_band = Arc::new(self.grid.band(band).ok()?);

                if cache.len() >= MAX_CACHED_BANDS {
                    cache.remove(0);
                }

                cache.push((band, decoded_band.clone()));
                decoded_band
            };

            self.bands.push((band, decoded));
        }

        let (_, data) = self.bands.iter().find(|(index, _)| *index == band)?;
        let start = (row % self.grid.rows_per_band) * self.grid.width;

        data.get(start..start + self.grid.width)
    }
}

pub fn sky_quality(observer: &Observer) -> SkyQuality {
    let Ok(grid) = BandedGrid::parse(NIGHT_LIGHTS) else {
        return SkyQuality::pristine();
    };

    if grid.width != GRID_WIDTH || grid.height != GRID_HEIGHT {
        return SkyQuality::pristine();
    }

    let mut rows = RowSource {
        grid,
        bands: Vec::new(),
    };

    let latitude_deg = observer.latitude_rad.to_degrees();
    let longitude_deg = observer.longitude_rad.to_degrees();
    let cos_latitude = observer.latitude_rad.cos().max(0.05);
    let row_radius = (MAX_DISTANCE_KM / KM_PER_DEGREE / CELL_SIZE_DEG).ceil() as isize;
    let column_radius = (row_radius as f64 / cos_latitude).ceil() as isize;
    let center_row = ((90.0 - latitude_deg) / CELL_SIZE_DEG) as isize;
    let center_column = ((longitude_deg + 180.0) / CELL_SIZE_DEG) as isize;
    let mut zenith_sum = 0.0;
    let mut dome_sums = [0.0; DOME_SECTOR_COUNT];

    for row in
        (center_row - row_radius).max(0)..=(center_row + row_radius).min(GRID_HEIGHT as isize - 1)
    {
        let cell_latitude_deg = 90.0 - (row as f64 + 0.5) * CELL_SIZE_DEG;
        let cell_area = cell_latitude_deg.to_radians().cos();
        let north_km = (cell_latitude_deg - latitude_deg) * KM_PER_DEGREE;
        let Some(row_values) = rows.row(row as usize) else {
            continue;
        };

        for column_offset in -column_radius..=column_radius {
            let column = (center_column + column_offset).rem_euclid(GRID_WIDTH as isize) as usize;
            let value = row_values.get(column).copied().unwrap_or_default();

            if value == 0 {
                continue;
            }

            let cell_longitude_deg = -180.0 + (column as f64 + 0.5) * CELL_SIZE_DEG;
            let longitude_difference_deg =
                (cell_longitude_deg - longitude_deg + 540.0).rem_euclid(360.0) - 180.0;
            let east_km = longitude_difference_deg * KM_PER_DEGREE * cos_latitude;
            let distance_km = east_km.hypot(north_km);

            if distance_km > MAX_DISTANCE_KM {
                continue;
            }

            let radiance = (f64::from(value) / 255.0).powf(DISPLAY_GAMMA) * cell_area;
            let contribution = radiance
                * (distance_km + NEAR_FIELD_KM).powf(-WALKER_EXPONENT)
                * (-distance_km / EXTINCTION_LENGTH_KM).exp();

            zenith_sum += contribution;

            if distance_km > DOME_MIN_DISTANCE_KM {
                let azimuth = east_km.atan2(north_km).rem_euclid(TAU);
                let sector = ((azimuth / TAU * DOME_SECTOR_COUNT as f64) as usize)
                    .min(DOME_SECTOR_COUNT - 1);

                dome_sums[sector] += contribution * distance_km / DOME_MIN_DISTANCE_KM;
            }
        }
    }

    let artificial_ratio = CALIBRATION_CONSTANT * zenith_sum;
    let sky_magnitude = NATURAL_SKY_MAGNITUDE - 2.5 * (1.0 + artificial_ratio).log10();

    SkyQuality {
        sky_magnitude,
        artificial_ratio,
        dome_ratios: dome_sums.map(|sum| CALIBRATION_CONSTANT * sum),
        bortle_class: bortle_class(sky_magnitude),
    }
}

pub fn bortle_class(sky_magnitude: f64) -> u8 {
    BORTLE_THRESHOLDS
        .iter()
        .find(|(threshold, _)| sky_magnitude >= *threshold)
        .map_or(9, |(_, class)| *class)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quality_at(latitude_deg: f64, longitude_deg: f64) -> SkyQuality {
        sky_quality(&Observer::from_degrees(latitude_deg, longitude_deg, 0.0))
    }

    #[test]
    fn calibration_report() {
        let sites = [
            ("Zagreb center", 45.813, 15.977),
            ("London center", 51.507, -0.128),
            ("Los Angeles downtown", 34.05, -118.25),
            ("Berlin center", 52.52, 13.405),
            ("Velebit, Croatia", 44.75, 15.05),
            ("Lika rural", 44.55, 15.35),
            ("Cherry Springs PA", 41.66, -77.82),
            ("Death Valley", 36.46, -116.87),
            ("Namibia NamibRand", -25.0, 16.0),
            ("Mid Atlantic", 30.0, -40.0),
        ];

        for (name, latitude_deg, longitude_deg) in sites {
            let quality = quality_at(latitude_deg, longitude_deg);

            println!(
                "{name:24} sqm {:.2} bortle {} nelm {:.1}",
                quality.sky_magnitude,
                quality.bortle_class,
                quality.naked_eye_limiting_magnitude()
            );
        }
    }

    #[test]
    fn city_centers_are_bright_and_remote_sites_are_dark() {
        assert!(quality_at(51.507, -0.128).bortle_class >= 8);
        assert!(quality_at(-25.0, 16.0).bortle_class <= 2);
        assert_eq!(quality_at(30.0, -40.0).bortle_class, 1);
    }

    #[test]
    fn bortle_classes_follow_sky_quality_meter_thresholds() {
        assert_eq!(bortle_class(22.0), 1);
        assert_eq!(bortle_class(20.0), 5);
        assert_eq!(bortle_class(17.0), 9);
    }
}
