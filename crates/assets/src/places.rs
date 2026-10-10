//! Populated places for naming and labelling locations: `SGZP`, version, then place
//! count, region text length and name text length (u32 each), then columns ordered by
//! region and along a Z-order curve so neighbors sit together: latitude and longitude
//! deltas (zigzag i32 in 1e-3° steps, split into byte planes), log-scaled population (u8),
//! region index (u16), the `\n`-separated regions and the `\0`-separated names.

use thiserror::Error;

const MAGIC: [u8; 4] = *b"SGZP";
const VERSION: u32 = 3;
const HEADER_SIZE_IN_BYTES: usize = 20;
const COORDINATE_STEPS_PER_DEGREE: f64 = 1e3;
const BYTES_PER_COORDINATE: usize = 4;
const MORTON_BITS: u32 = 20;
const POPULATION_CODES_PER_DECADE: f64 = 32.0;

#[derive(Debug, Error)]
pub enum PlacesError {
    #[error("place data is truncated")]
    Truncated,
    #[error("not stargaze place data")]
    Magic,
    #[error("unsupported place data version {0}")]
    Version(u32),
    #[error("place names are not UTF-8")]
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceRecord {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    /// Rounded to about 7%, enough to rank places.
    pub population: u32,
    pub region: u16,
    name_offset: u32,
}

pub struct Places {
    /// Largest population first.
    pub records: Vec<PlaceRecord>,
    pub regions: Vec<String>,
    names: String,
}

/// A place as written by the data pipeline.
pub struct PlaceSource {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub population: u32,
    pub name: String,
    pub region: u16,
}

fn population_code(population: u32) -> u8 {
    if population == 0 {
        return 0;
    }

    (f64::from(population).log10() * POPULATION_CODES_PER_DECADE)
        .round()
        .clamp(1.0, f64::from(u8::MAX)) as u8
}

fn population_from_code(code: u8) -> u32 {
    if code == 0 {
        return 0;
    }

    10_f64
        .powf(f64::from(code) / POPULATION_CODES_PER_DECADE)
        .round() as u32
}

fn quantize(degrees: f64) -> i32 {
    (degrees * COORDINATE_STEPS_PER_DEGREE).round() as i32
}

struct Columns<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Columns<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], PlacesError> {
        let slice = self
            .bytes
            .get(self.offset..self.offset + length)
            .ok_or(PlacesError::Truncated)?;

        self.offset += length;

        Ok(slice)
    }

    fn deltas(&mut self, count: usize) -> Result<Vec<f64>, PlacesError> {
        let planes = self.take(count * BYTES_PER_COORDINATE)?;
        let accumulated = (0..count)
            .map(|index| {
                let zigzag = (0..BYTES_PER_COORDINATE).fold(0_u32, |value, plane| {
                    let byte = planes
                        .get(plane * count + index)
                        .copied()
                        .unwrap_or_default();

                    value | (u32::from(byte) << (8 * plane))
                });

                (zigzag >> 1) as i32 ^ -((zigzag & 1) as i32)
            })
            .scan(0_i32, |total, delta| {
                *total = total.wrapping_add(delta);
                Some(f64::from(*total) / COORDINATE_STEPS_PER_DEGREE)
            })
            .collect();

        Ok(accumulated)
    }
}

impl Places {
    pub fn parse(bytes: &[u8]) -> Result<Self, PlacesError> {
        let mut columns = Columns { bytes, offset: 0 };
        let header = columns.take(HEADER_SIZE_IN_BYTES)?;
        let word = |index: usize| {
            header
                .get(index * 4..index * 4 + 4)
                .and_then(|slice| slice.try_into().ok())
                .map_or(0, u32::from_le_bytes)
        };

        if header.get(..4) != Some(MAGIC.as_slice()) {
            return Err(PlacesError::Magic);
        }

        if word(1) != VERSION {
            return Err(PlacesError::Version(word(1)));
        }

        let count = word(2) as usize;
        let latitudes = columns.deltas(count)?;
        let longitudes = columns.deltas(count)?;
        let population_codes = columns.take(count)?;
        let region_indices: Vec<u16> = columns
            .take(count * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let regions = std::str::from_utf8(columns.take(word(3) as usize)?)
            .map_err(|_| PlacesError::Text)?
            .split('\n')
            .map(str::to_owned)
            .collect();
        let names = String::from_utf8(columns.take(word(4) as usize)?.to_vec())
            .map_err(|_| PlacesError::Text)?;
        let name_offsets =
            std::iter::once(0).chain(names.match_indices('\0').map(|(index, _)| index as u32 + 1));
        let mut records: Vec<PlaceRecord> = latitudes
            .into_iter()
            .zip(longitudes)
            .zip(population_codes)
            .zip(region_indices)
            .zip(name_offsets)
            .map(
                |((((latitude_deg, longitude_deg), code), region), name_offset)| PlaceRecord {
                    latitude_deg,
                    longitude_deg,
                    population: population_from_code(*code),
                    region,
                    name_offset,
                },
            )
            .collect();

        records.sort_by_key(|record| std::cmp::Reverse(record.population));

        Ok(Self {
            records,
            regions,
            names,
        })
    }

    pub fn name(&self, record: &PlaceRecord) -> &str {
        self.names
            .get(record.name_offset as usize..)
            .and_then(|rest| rest.split('\0').next())
            .unwrap_or_default()
    }

    pub fn region(&self, record: &PlaceRecord) -> &str {
        self.regions
            .get(usize::from(record.region))
            .map_or("", String::as_str)
    }
}

/// Zigzag deltas split into byte planes, which compress far better than whole integers.
fn delta_column(values: &[i32]) -> Vec<u8> {
    let zigzags: Vec<u32> = values
        .iter()
        .scan(0_i32, |previous, value| {
            let delta = value.wrapping_sub(*previous);

            *previous = *value;
            Some(((delta << 1) ^ (delta >> 31)) as u32)
        })
        .collect();

    (0..BYTES_PER_COORDINATE)
        .flat_map(|plane| {
            zigzags
                .iter()
                .map(move |zigzag| (zigzag >> (8 * plane)) as u8)
        })
        .collect()
}

fn morton_key(latitude_deg: f64, longitude_deg: f64) -> u64 {
    let scale = f64::from(1_u32 << MORTON_BITS);
    let latitude_cell = (((latitude_deg + 90.0) / 180.0) * scale) as u64;
    let longitude_cell = (((longitude_deg + 180.0) / 360.0) * scale) as u64;

    (0..MORTON_BITS).fold(0, |key, bit| {
        key | (((latitude_cell >> bit) & 1) << (2 * bit + 1))
            | (((longitude_cell >> bit) & 1) << (2 * bit))
    })
}

/// Encodes places grouped by region and ordered along a Z-order curve, so neighbors compress well.
pub fn encode_places(places: &[PlaceSource], regions: &[String]) -> Vec<u8> {
    let mut ordered: Vec<&PlaceSource> = places.iter().collect();

    ordered.sort_by_key(|place| {
        (
            place.region,
            morton_key(place.latitude_deg, place.longitude_deg),
        )
    });

    let latitudes: Vec<i32> = ordered
        .iter()
        .map(|place| quantize(place.latitude_deg))
        .collect();
    let longitudes: Vec<i32> = ordered
        .iter()
        .map(|place| quantize(place.longitude_deg))
        .collect();

    let names: String = ordered
        .iter()
        .map(|place| place.name.as_str())
        .collect::<Vec<_>>()
        .join("\0");
    let region_text = regions.join("\n");

    [
        MAGIC.as_slice(),
        &VERSION.to_le_bytes(),
        &(ordered.len() as u32).to_le_bytes(),
        &(region_text.len() as u32).to_le_bytes(),
        &(names.len() as u32).to_le_bytes(),
        &delta_column(&latitudes),
        &delta_column(&longitudes),
        &ordered
            .iter()
            .map(|place| population_code(place.population))
            .collect::<Vec<_>>(),
        &ordered
            .iter()
            .flat_map(|place| place.region.to_le_bytes())
            .collect::<Vec<_>>(),
        region_text.as_bytes(),
        names.as_bytes(),
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_places() {
        let regions = vec![
            "Sarajevo Canton, Bosnia and Herzegovina".to_owned(),
            "Zeničko-dobojski".to_owned(),
        ];
        let source = |latitude_deg, longitude_deg, population, name: &str, region| PlaceSource {
            latitude_deg,
            longitude_deg,
            population,
            name: name.to_owned(),
            region,
        };
        let encoded = encode_places(
            &[
                source(43.988_89, 18.178_06, 11_205, "Visoko", 1),
                source(43.848_64, 18.356_44, 275_524, "Sarajevo", 0),
                source(-33.868_82, 151.209_29, 4_627_345, "Sydney", 1),
            ],
            &regions,
        );
        let places = Places::parse(&encoded).expect("valid");
        let [sydney, sarajevo, visoko] = places.records.as_slice() else {
            panic!("three places");
        };

        assert_eq!(places.name(sydney), "Sydney");
        assert_eq!(places.name(sarajevo), "Sarajevo");
        assert_eq!(places.name(visoko), "Visoko");
        assert_eq!(places.region(visoko), "Zeničko-dobojski");
        assert!((visoko.latitude_deg - 43.988_89).abs() < 1e-3);
        assert!((sydney.longitude_deg - 151.209_29).abs() < 1e-3);
        assert!((f64::from(sarajevo.population) / 275_524.0 - 1.0).abs() < 0.08);
    }
}
