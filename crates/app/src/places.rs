//! Every place with at least 1,000 people (`GeoNames`), indexed on a one-degree grid for
//! naming picked locations and labelling the globe. Loaded on first use.

use std::sync::OnceLock;

use stargaze_assets::{
    compression::decompress,
    places::{PlaceRecord, Places},
};

use crate::globe::GeoPoint;

const PLACE_DATA: &[u8] = include_bytes!("../../../assets/catalogs/places.bin.zst");
const CELL_SIZE_DEG: f64 = 1.0;
const LATITUDE_CELLS: usize = 180;
const LONGITUDE_CELLS: usize = 360;
const KM_PER_DEGREE: f64 = 111.195;
const MAX_NAMING_DISTANCE_KM: f64 = 40.0;
/// Closer than this, a location simply takes the place's name.
const AT_PLACE_DISTANCE_KM: f64 = 1.5;
const MAX_CELLS_FOR_AREA_SEARCH: usize = 1_500;
const POPULATION_SCAN_LIMIT: usize = 6_000;
const COMPASS_POINTS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

static INDEX: OnceLock<Option<PlaceIndex>> = OnceLock::new();

pub struct PlaceIndex {
    places: Places,
    /// Record indices grouped by grid cell, ordered by population within each cell.
    cell_members: Vec<u32>,
    cell_starts: Vec<u32>,
}

/// A human name for a location, e.g. "6 km NW of Visoko" in "Zenica-Doboj, Bosnia and Herzegovina".
pub struct PlaceName {
    pub title: String,
}

fn cell_index(latitude_deg: f64, longitude_deg: f64) -> usize {
    let row = (((latitude_deg + 90.0) / CELL_SIZE_DEG) as usize).min(LATITUDE_CELLS - 1);
    let column = (((longitude_deg + 180.0).rem_euclid(360.0) / CELL_SIZE_DEG) as usize)
        .min(LONGITUDE_CELLS - 1);

    row * LONGITUDE_CELLS + column
}

fn geo_point(record: &PlaceRecord) -> GeoPoint {
    GeoPoint::from_degrees(record.latitude_deg, record.longitude_deg)
}

fn compass_point(from: GeoPoint, to: GeoPoint) -> &'static str {
    let longitude_difference_rad = to.longitude_rad - from.longitude_rad;
    let bearing_rad = (longitude_difference_rad.sin() * to.latitude_rad.cos()).atan2(
        from.latitude_rad.cos() * to.latitude_rad.sin()
            - from.latitude_rad.sin() * to.latitude_rad.cos() * longitude_difference_rad.cos(),
    );
    let sector = (bearing_rad.to_degrees().rem_euclid(360.0) / 45.0).round() as usize % 8;

    COMPASS_POINTS.get(sector).copied().unwrap_or("N")
}

impl PlaceIndex {
    fn build() -> Option<Self> {
        let places = Places::parse(&decompress(PLACE_DATA).ok()?).ok()?;
        let cells: Vec<usize> = places
            .records
            .iter()
            .map(|record| cell_index(record.latitude_deg, record.longitude_deg))
            .collect();
        let counts = cells.iter().fold(
            vec![0_u32; LATITUDE_CELLS * LONGITUDE_CELLS],
            |mut counts, cell| {
                if let Some(count) = counts.get_mut(*cell) {
                    *count += 1;
                }
                counts
            },
        );
        let cell_starts: Vec<u32> = std::iter::once(0)
            .chain(counts.iter().scan(0, |total, count| {
                *total += count;
                Some(*total)
            }))
            .collect();
        let mut ordered: Vec<(usize, u32)> = cells.into_iter().zip(0_u32..).collect();

        ordered.sort_by_key(|(cell, index)| (*cell, *index));

        Some(Self {
            places,
            cell_members: ordered.into_iter().map(|(_, index)| index).collect(),
            cell_starts,
        })
    }

    /// The shared index, built on first use; call [`warm_up`] early to build it off-thread.
    pub fn get() -> Option<&'static Self> {
        INDEX.get_or_init(Self::build).as_ref()
    }

    /// The shared index if it has finished loading, without waiting for it.
    pub fn loaded() -> Option<&'static Self> {
        INDEX.get().and_then(Option::as_ref)
    }

    fn cell_records(&self, cell: usize) -> impl Iterator<Item = &PlaceRecord> {
        let start = self.cell_starts.get(cell).copied().unwrap_or_default() as usize;
        let end = self.cell_starts.get(cell + 1).copied().unwrap_or_default() as usize;

        self.cell_members
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .filter_map(|index| self.places.records.get(*index as usize))
    }

    fn records_near(&self, point: GeoPoint, radius_km: f64) -> impl Iterator<Item = &PlaceRecord> {
        let latitude_deg = point.latitude_rad.to_degrees();
        let longitude_deg = point.longitude_rad.to_degrees();
        let latitude_reach = (radius_km / KM_PER_DEGREE / CELL_SIZE_DEG).ceil() as i64 + 1;
        let longitude_reach = (radius_km
            / (KM_PER_DEGREE * point.latitude_rad.cos().abs().max(0.05))
            / CELL_SIZE_DEG)
            .ceil()
            .min(LONGITUDE_CELLS as f64 / 2.0) as i64
            + 1;

        (-latitude_reach..=latitude_reach).flat_map(move |row_offset| {
            (-longitude_reach..=longitude_reach).flat_map(move |column_offset| {
                let neighbor_latitude = latitude_deg + row_offset as f64 * CELL_SIZE_DEG;
                let is_inside = (-90.0..90.0).contains(&neighbor_latitude);
                let cell = cell_index(
                    neighbor_latitude,
                    longitude_deg + column_offset as f64 * CELL_SIZE_DEG,
                );

                is_inside
                    .then(|| self.cell_records(cell))
                    .into_iter()
                    .flatten()
            })
        })
    }

    pub fn name(&self, point: GeoPoint) -> Option<PlaceName> {
        let (record, distance_km) = self
            .records_near(point, MAX_NAMING_DISTANCE_KM)
            .map(|record| (record, geo_point(record).distance_km(point)))
            .filter(|(_, distance_km)| *distance_km <= MAX_NAMING_DISTANCE_KM)
            .min_by(|(_, left), (_, right)| left.total_cmp(right))?;
        let place_name = self.places.name(record);
        let title = if distance_km < AT_PLACE_DISTANCE_KM {
            place_name.to_owned()
        } else {
            format!(
                "{distance_km:.0} km {} of {place_name}",
                compass_point(geo_point(record), point)
            )
        };

        Some(PlaceName { title })
    }

    /// Places to label, largest first: those inside the given bounds when the view is
    /// zoomed in, otherwise the most populous places anywhere.
    pub fn candidates(
        &self,
        maybe_bounds: Option<((f64, f64), (f64, f64))>,
    ) -> Box<dyn Iterator<Item = &PlaceRecord> + '_> {
        let cell_range = maybe_bounds.and_then(|((south_deg, west_deg), (north_deg, east_deg))| {
            let rows = cell_index(south_deg, 0.0) / LONGITUDE_CELLS
                ..=cell_index(north_deg, 0.0) / LONGITUDE_CELLS;
            let first_column = cell_index(0.0, west_deg) % LONGITUDE_CELLS;
            let last_column = cell_index(0.0, east_deg) % LONGITUDE_CELLS;
            let column_count = (last_column + LONGITUDE_CELLS - first_column) % LONGITUDE_CELLS + 1;

            (rows.clone().count() * column_count <= MAX_CELLS_FOR_AREA_SEARCH).then_some((
                rows,
                first_column,
                column_count,
            ))
        });

        match cell_range {
            Some((rows, first_column, column_count)) => {
                let mut records: Vec<&PlaceRecord> = rows
                    .flat_map(|row| {
                        (0..column_count).flat_map(move |column_offset| {
                            self.cell_records(
                                row * LONGITUDE_CELLS
                                    + (first_column + column_offset) % LONGITUDE_CELLS,
                            )
                        })
                    })
                    .collect();

                records.sort_by_key(|record| std::cmp::Reverse(record.population));
                Box::new(records.into_iter())
            }
            None => Box::new(self.places.records.iter().take(POPULATION_SCAN_LIMIT)),
        }
    }

    pub fn place_name(&self, record: &PlaceRecord) -> &str {
        self.places.name(record)
    }
}

/// Builds the index on a background thread so the first hover does not stall.
pub fn warm_up() {
    std::thread::spawn(|| {
        PlaceIndex::get();
    });
}

pub fn record_point(record: &PlaceRecord) -> GeoPoint {
    geo_point(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_places_and_their_surroundings() {
        let index = PlaceIndex::get().expect("place data");
        let at_sarajevo = index
            .name(GeoPoint::from_degrees(43.8486, 18.3564))
            .expect("named");
        let near_visoko = index
            .name(GeoPoint::from_degrees(44.03, 18.13))
            .expect("named");

        assert_eq!(at_sarajevo.title, "Sarajevo");
        assert!(near_visoko.title.contains(" of "), "{}", near_visoko.title);
        assert!(index.name(GeoPoint::from_degrees(-60.0, -140.0)).is_none());
    }

    #[test]
    fn labels_come_from_the_visible_area() {
        let index = PlaceIndex::get().expect("place data");
        let largest_nearby = index
            .candidates(Some(((43.5, 17.5), (44.5, 19.0))))
            .next()
            .expect("places");

        assert_eq!(index.place_name(largest_nearby), "Sarajevo");
        assert!(index.candidates(None).count() > 1_000);
    }
}
