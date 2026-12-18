//! Faint stars bucketed by sky zone, so a narrow view draws and picks only the few thousand
//! stars in and around it instead of millions. Bright stars stay in the magnitude-sorted
//! catalog prefix, which wide views draw whole.

use std::{
    f64::consts::{FRAC_PI_2, PI, TAU},
    ops::Range,
};

use crate::catalog::{StarRecord, count_brighter_than};
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Stars at least this faint go into zones; brighter ones are drawn as a catalog prefix.
pub const ZONED_MAGNITUDE: f32 = 8.0;
const ZONE_SIZE_RAD: f64 = 1.5 * PI / 180.0;
/// Covers proper motion over centuries and refraction near the horizon.
const ZONE_MARGIN_RAD: f64 = 0.3 * PI / 180.0;

#[derive(Serialize, Deserialize)]
struct Zone {
    /// Range relative to the faint-star GPU buffer, after the bright prefix.
    start: u32,
    end: u32,
    center: [f64; 3],
    radius_rad: f64,
}

#[derive(Serialize, Deserialize)]
pub struct StarZones {
    /// Catalog index of the first zoned star; every star before it is brighter.
    bright_count: u32,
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
    /// Reorder whole entries together so names, distances, picking and GPU indices agree.
    pub fn pack<T>(entries: &mut [T], record: impl Fn(&T) -> &StarRecord) -> Self {
        let grid = ZoneGrid::new();
        let zone_of = |entry: &T| {
            let star = record(entry);
            grid.zone_of(star.right_ascension_rad(), star.declination_rad())
        };
        entries.sort_by_cached_key(|entry| {
            let star = record(entry);
            let zone = if star.magnitude() <= ZONED_MAGNITUDE {
                0
            } else {
                zone_of(entry) + 1
            };

            (zone, star.magnitude_millimag)
        });
        let bright_count =
            entries.partition_point(|entry| record(entry).magnitude() <= ZONED_MAGNITUDE);
        let zones = entries[bright_count..]
            .chunk_by(|left, right| zone_of(left) == zone_of(right))
            .scan(0_u32, |offset, members| {
                let start = *offset;
                *offset += members.len() as u32;
                let directions: Vec<_> = members
                    .iter()
                    .map(|entry| {
                        let star = record(entry);
                        unit_vector(star.right_ascension_rad(), star.declination_rad())
                    })
                    .collect();
                let center = directions.iter().copied().sum::<DVec3>().normalize();
                let radius_rad = directions
                    .iter()
                    .map(|direction| direction.angle_between(center))
                    .fold(0.0, f64::max);

                Some(Zone {
                    start,
                    end: *offset,
                    center: center.to_array(),
                    radius_rad: radius_rad + ZONE_MARGIN_RAD,
                })
            })
            .collect();

        Self {
            bright_count: bright_count as u32,
            zones,
        }
    }

    pub fn matches_catalog(&self, count: usize) -> bool {
        let mut offset = 0;
        for zone in &self.zones {
            if zone.start != offset || zone.start >= zone.end {
                return false;
            }
            offset = zone.end;
        }

        self.bright_count as usize + offset as usize == count
    }

    pub fn magnitude_groups<'a>(
        &'a self,
        stars: &'a [StarRecord],
    ) -> impl Iterator<Item = &'a [StarRecord]> {
        let (bright, faint) = stars.split_at(self.bright_count as usize);
        std::iter::once(bright).chain(
            self.zones
                .iter()
                .map(|zone| &faint[zone.start as usize..zone.end as usize]),
        )
    }

    pub fn bright_count(&self) -> u32 {
        self.bright_count
    }

    pub fn catalog_index(&self, zone_ordered_index: u32) -> Option<u32> {
        (zone_ordered_index < self.zones.last()?.end)
            .then(|| self.bright_count + zone_ordered_index)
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
                DVec3::from_array(zone.center).dot(view_center_j2000)
                    >= (radius_rad + zone.radius_rad).min(PI).cos()
            })
            .filter_map(|zone| {
                let faint = stars.get(self.bright_count as usize..)?;
                let members = faint.get(zone.start as usize..zone.end as usize)?;
                let bright_members = count_brighter_than(members, magnitude_limit);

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
        let mut stars = vec![
            star(10.0, 10.0, 2.0),
            star(10.0, 10.0, 9.0),
            star(10.5, 10.2, 11.0),
            star(200.0, -40.0, 9.5),
        ];
        let zones = StarZones::pack(&mut stars, |star| star);
        let center = unit_vector(10.0_f64.to_radians(), 10.0_f64.to_radians());
        let ranges = zones.visible_ranges(&stars, center, 1.0_f64.to_radians(), 12.0);
        let selected: Vec<u32> = ranges
            .into_iter()
            .flatten()
            .filter_map(|index| zones.catalog_index(index))
            .collect();

        assert_eq!(zones.bright_count(), 1);
        assert_eq!(selected, vec![2, 3]);
        assert!(
            zones
                .visible_ranges(&stars, center, 1.0_f64.to_radians(), 7.5)
                .is_empty()
        );
    }

    #[test]
    fn faint_limits_trim_each_zone_by_magnitude() {
        let mut stars = vec![star(10.0, 10.0, 9.0), star(10.1, 10.1, 11.0)];
        let zones = StarZones::pack(&mut stars, |star| star);
        let center = unit_vector(10.0_f64.to_radians(), 10.0_f64.to_radians());
        let count: u32 = zones
            .visible_ranges(&stars, center, 1.0_f64.to_radians(), 10.0)
            .into_iter()
            .map(|range| range.end - range.start)
            .sum();

        assert_eq!(count, 1);
    }
}
