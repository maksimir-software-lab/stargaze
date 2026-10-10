//! Faint stars bucketed by sky zone, so a narrow view draws and picks only the few thousand
//! stars in and around it instead of millions. Bright stars stay in the magnitude-sorted
//! catalog prefix, which wide views draw whole.

use std::{
    f64::consts::{FRAC_PI_2, PI, TAU},
    ops::Range,
};

use glam::DVec3;
use stargaze_astro::catalog::{StarRecord, count_brighter_than};

/// Stars at least this faint go into zones; brighter ones are drawn as a catalog prefix.
pub const ZONED_MAGNITUDE: f32 = 8.0;
const ZONE_SIZE_RAD: f64 = 2.0 * PI / 180.0;
/// Covers proper motion over centuries and refraction near the horizon.
const ZONE_MARGIN_RAD: f64 = 0.3 * PI / 180.0;

struct Zone {
    /// Range into `StarZones::catalog_indices` and the zone-ordered GPU records.
    start: u32,
    end: u32,
    center: DVec3,
    radius_rad: f64,
}

pub struct StarZones {
    /// Catalog index of the first zoned star; every star before it is brighter.
    bright_count: u32,
    /// Catalog index of each zoned star, zone by zone, brightest first within a zone.
    catalog_indices: Vec<u32>,
    zones: Vec<Zone>,
}

fn unit_vector(right_ascension_rad: f64, declination_rad: f64) -> DVec3 {
    let (sin_declination, cos_declination) = declination_rad.sin_cos();
    let (sin_right_ascension, cos_right_ascension) = right_ascension_rad.sin_cos();

    DVec3::new(
        cos_declination * cos_right_ascension,
        cos_declination * sin_right_ascension,
        sin_declination,
    )
}

/// Declination bands of equal height, each split into cells of roughly equal width.
struct ZoneGrid {
    cells_by_band: Vec<usize>,
    first_zone_by_band: Vec<usize>,
}

impl ZoneGrid {
    fn new() -> Self {
        let band_count = (PI / ZONE_SIZE_RAD).ceil() as usize;
        let cells_by_band: Vec<usize> = (0..band_count)
            .map(|band| {
                let center_declination_rad = -FRAC_PI_2 + (band as f64 + 0.5) * ZONE_SIZE_RAD;

                ((TAU * center_declination_rad.cos() / ZONE_SIZE_RAD).round() as usize).max(1)
            })
            .collect();
        let first_zone_by_band = cells_by_band
            .iter()
            .scan(0, |next, cells| {
                let first = *next;

                *next += cells;
                Some(first)
            })
            .collect();

        Self {
            cells_by_band,
            first_zone_by_band,
        }
    }

    fn zone_count(&self) -> usize {
        self.cells_by_band.iter().sum()
    }

    fn zone_of(&self, right_ascension_rad: f64, declination_rad: f64) -> usize {
        let last_band = self.cells_by_band.len() - 1;
        let band = (((declination_rad + FRAC_PI_2) / ZONE_SIZE_RAD) as usize).min(last_band);
        let cells = self.cells_by_band.get(band).copied().unwrap_or(1);
        let cell =
            ((right_ascension_rad.rem_euclid(TAU) / TAU * cells as f64) as usize).min(cells - 1);

        self.first_zone_by_band.get(band).copied().unwrap_or(0) + cell
    }
}

impl StarZones {
    /// Buckets the catalog's faint stars. `stars` must be sorted brightest first.
    pub fn new(stars: &[StarRecord]) -> Self {
        let bright_count = count_brighter_than(stars, ZONED_MAGNITUDE) as u32;
        let grid = ZoneGrid::new();
        let zone_by_star: Vec<usize> = stars
            .iter()
            .skip(bright_count as usize)
            .map(|star| grid.zone_of(star.right_ascension_rad(), star.declination_rad()))
            .collect();
        let counts =
            zone_by_star
                .iter()
                .fold(vec![0_u32; grid.zone_count()], |mut counts, zone| {
                    if let Some(count) = counts.get_mut(*zone) {
                        *count += 1;
                    }

                    counts
                });
        let starts: Vec<u32> = counts
            .iter()
            .scan(0_u32, |next, count| {
                let start = *next;

                *next += count;
                Some(start)
            })
            .collect();
        let mut cursors = starts.clone();
        let mut catalog_indices = vec![0_u32; zone_by_star.len()];

        // Stars arrive brightest first, so each zone stays sorted by magnitude.
        for (offset, zone) in zone_by_star.iter().enumerate() {
            if let Some(cursor) = cursors.get_mut(*zone) {
                if let Some(slot) = catalog_indices.get_mut(*cursor as usize) {
                    *slot = bright_count + offset as u32;
                }

                *cursor += 1;
            }
        }

        let zones = starts
            .iter()
            .zip(&counts)
            .map(|(start, count)| {
                let members = catalog_indices
                    .get(*start as usize..(start + count) as usize)
                    .unwrap_or_default();
                let directions: Vec<DVec3> = members
                    .iter()
                    .filter_map(|index| stars.get(*index as usize))
                    .map(|star| unit_vector(star.right_ascension_rad(), star.declination_rad()))
                    .collect();
                let center = directions
                    .iter()
                    .copied()
                    .sum::<DVec3>()
                    .try_normalize()
                    .unwrap_or(DVec3::Z);
                let radius_rad = directions
                    .iter()
                    .map(|direction| direction.angle_between(center))
                    .fold(0.0, f64::max);

                Zone {
                    start: *start,
                    end: start + count,
                    center,
                    radius_rad: radius_rad + ZONE_MARGIN_RAD,
                }
            })
            .collect();

        Self {
            bright_count,
            catalog_indices,
            zones,
        }
    }

    pub fn bright_count(&self) -> u32 {
        self.bright_count
    }

    /// The zoned stars' records in zone order, for the GPU.
    pub fn zone_ordered_records(&self, stars: &[StarRecord]) -> Vec<StarRecord> {
        self.catalog_indices
            .iter()
            .filter_map(|index| stars.get(*index as usize).copied())
            .collect()
    }

    pub fn catalog_index(&self, zone_ordered_index: u32) -> Option<u32> {
        self.catalog_indices
            .get(zone_ordered_index as usize)
            .copied()
    }

    /// Ranges of zone-ordered stars brighter than `magnitude_limit` within `radius_rad` of
    /// `view_center_j2000`, adjacent ranges merged so they draw in few calls.
    pub fn visible_ranges(
        &self,
        stars: &[StarRecord],
        view_center_j2000: DVec3,
        radius_rad: f64,
        magnitude_limit: f32,
    ) -> Vec<Range<u32>> {
        if magnitude_limit < ZONED_MAGNITUDE {
            return Vec::new();
        }

        self.zones
            .iter()
            .filter(|zone| zone.end > zone.start)
            .filter(|zone| {
                zone.center.angle_between(view_center_j2000) <= radius_rad + zone.radius_rad
            })
            .filter_map(|zone| {
                let members = self
                    .catalog_indices
                    .get(zone.start as usize..zone.end as usize)?;
                let bright_members = members.partition_point(|index| {
                    stars
                        .get(*index as usize)
                        .is_some_and(|star| star.magnitude() <= magnitude_limit)
                });

                (bright_members > 0).then(|| zone.start..zone.start + bright_members as u32)
            })
            .fold(Vec::<Range<u32>>::new(), |mut ranges, range| {
                match ranges.last_mut() {
                    Some(last) if last.end == range.start => last.end = range.end,
                    _ => ranges.push(range),
                }

                ranges
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn star(right_ascension_deg: f64, declination_deg: f64, magnitude: f32) -> StarRecord {
        StarRecord::encode(
            right_ascension_deg.to_radians(),
            declination_deg.to_radians(),
            [0.0, 0.0],
            magnitude,
            0.6,
        )
    }

    #[test]
    fn narrow_views_select_only_nearby_faint_stars() {
        let stars = vec![
            star(10.0, 10.0, 2.0),
            star(10.0, 10.0, 9.0),
            star(10.5, 10.2, 11.0),
            star(200.0, -40.0, 9.5),
        ];
        let zones = StarZones::new(&stars);
        let center = unit_vector(10.0_f64.to_radians(), 10.0_f64.to_radians());
        let ranges = zones.visible_ranges(&stars, center, 1.0_f64.to_radians(), 12.0);
        let selected: Vec<u32> = ranges
            .into_iter()
            .flatten()
            .filter_map(|index| zones.catalog_index(index))
            .collect();

        assert_eq!(zones.bright_count(), 1);
        assert_eq!(selected, vec![1, 2]);
        assert!(
            zones
                .visible_ranges(&stars, center, 1.0_f64.to_radians(), 7.5)
                .is_empty()
        );
    }

    #[test]
    fn faint_limits_trim_each_zone_by_magnitude() {
        let stars = vec![star(10.0, 10.0, 9.0), star(10.1, 10.1, 11.0)];
        let zones = StarZones::new(&stars);
        let center = unit_vector(10.0_f64.to_radians(), 10.0_f64.to_radians());
        let count: u32 = zones
            .visible_ranges(&stars, center, 1.0_f64.to_radians(), 10.0)
            .into_iter()
            .map(|range| range.end - range.start)
            .sum();

        assert_eq!(count, 1);
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    use crate::catalogs::Catalogs;

    #[test]
    fn narrow_views_of_the_real_catalog_draw_few_stars() {
        let catalogs = Catalogs::load().expect("embedded catalogs");
        let altair = unit_vector(297.7_f64.to_radians(), 8.87_f64.to_radians());
        let count = |radius_deg: f64, limit: f32| -> u32 {
            catalogs
                .star_zones
                .visible_ranges(&catalogs.stars, altair, radius_deg.to_radians(), limit)
                .into_iter()
                .map(|range| range.end - range.start)
                .sum()
        };
        let one_degree = count(1.2, 13.5);
        let ten_degrees = count(9.0, 11.4);

        println!("1 degree view: {one_degree} stars, 10 degree view: {ten_degrees} stars");
        assert!(one_degree < 10_000);
        assert!(ten_degrees < 100_000);
        assert!(catalogs.star_zones.bright_count() < 100_000);
    }
}
