//! Compact binary catalog formats shared by the data pipeline (`xtask`) and the app.
//!
//! A catalog file is a 16 byte header (magic, format version, record count,
//! record size) followed by tightly packed little-endian records that can be
//! uploaded to the GPU as-is. Magnitude ordering applies within each sky zone for faint stars
//! and across the full buffer for the other magnitude-sorted catalogs.

use std::{collections::HashMap, fmt::Write};

use bytemuck::{Pod, Zeroable};
use thiserror::Error;

pub const FORMAT_VERSION: u32 = 1;
pub const HEADER_SIZE_IN_BYTES: usize = 16;

#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("catalog is truncated")]
    Truncated,
    #[error("unexpected catalog magic {found:?}, expected {expected:?}")]
    Magic { found: [u8; 4], expected: [u8; 4] },
    #[error("unsupported catalog version {0}")]
    Version(u32),
    #[error("catalog record size {found} does not match expected {expected}")]
    RecordSize { found: u32, expected: u32 },
}

pub trait CatalogRecord: Pod {
    const MAGIC: [u8; 4];

    fn magnitude(&self) -> f32;
}

const TURN_RAD: f64 = std::f64::consts::TAU;
const RIGHT_ASCENSION_SCALE: f64 = 4_294_967_296.0;
const DECLINATION_SCALE: f64 = 2_147_483_648.0;
const MILLIARCSECONDS_PER_RADIAN: f64 = 206_264_806.247;
const MILLIMAGNITUDES_PER_MAGNITUDE: f32 = 1_000.0;
const LOG_DISTANCE_SCALE: f64 = 10_000.0;

/// A star as uploaded to the GPU: 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct StarRecord {
    /// Right ascension at J2000.0 as a fraction of a turn, scaled to the full `u32` range.
    pub right_ascension: u32,
    /// Declination at J2000.0 as a fraction of a quarter turn, scaled to the full `i32` range.
    pub declination: i32,
    /// Proper motion in right ascension (times cos δ) and declination, mas per Julian year.
    pub proper_motion_mas_per_year: [i16; 2],
    pub magnitude_millimag: i16,
    /// Johnson B-V color index in millimagnitudes.
    pub color_index_millimag: i16,
}

impl StarRecord {
    pub fn encode(
        right_ascension_rad: f64,
        declination_rad: f64,
        proper_motion_mas_per_year: [f64; 2],
        magnitude: f32,
        color_index: f32,
    ) -> Self {
        let to_i16 = |value: f64| {
            value
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
        };

        Self {
            right_ascension: (right_ascension_rad.rem_euclid(TURN_RAD) / TURN_RAD
                * RIGHT_ASCENSION_SCALE)
                .round()
                .min(RIGHT_ASCENSION_SCALE - 1.0) as u32,
            declination: (declination_rad / std::f64::consts::FRAC_PI_2 * DECLINATION_SCALE)
                .round()
                .clamp(-DECLINATION_SCALE, DECLINATION_SCALE - 1.0) as i32,
            proper_motion_mas_per_year: proper_motion_mas_per_year.map(to_i16),
            magnitude_millimag: to_i16(f64::from(magnitude * MILLIMAGNITUDES_PER_MAGNITUDE)),
            color_index_millimag: to_i16(f64::from(color_index * MILLIMAGNITUDES_PER_MAGNITUDE)),
        }
    }

    pub fn right_ascension_rad(&self) -> f64 {
        f64::from(self.right_ascension) / RIGHT_ASCENSION_SCALE * TURN_RAD
    }

    pub fn declination_rad(&self) -> f64 {
        f64::from(self.declination) / DECLINATION_SCALE * std::f64::consts::FRAC_PI_2
    }

    pub fn magnitude(&self) -> f32 {
        f32::from(self.magnitude_millimag) / MILLIMAGNITUDES_PER_MAGNITUDE
    }

    pub fn color_index(&self) -> f32 {
        f32::from(self.color_index_millimag) / MILLIMAGNITUDES_PER_MAGNITUDE
    }

    /// Unit vector in the J2000 equatorial frame, moved by proper motion over `years`.
    pub fn direction_at(&self, years_since_j2000: f64) -> [f64; 3] {
        let (sin_right_ascension, cos_right_ascension) = self.right_ascension_rad().sin_cos();
        let (sin_declination, cos_declination) = self.declination_rad().sin_cos();
        let [proper_motion_ra, proper_motion_dec] = self
            .proper_motion_mas_per_year
            .map(|value| f64::from(value) / MILLIARCSECONDS_PER_RADIAN * years_since_j2000);
        let direction = [
            cos_declination * cos_right_ascension
                - sin_right_ascension * proper_motion_ra
                - sin_declination * cos_right_ascension * proper_motion_dec,
            cos_declination * sin_right_ascension + cos_right_ascension * proper_motion_ra
                - sin_declination * sin_right_ascension * proper_motion_dec,
            sin_declination + cos_declination * proper_motion_dec,
        ];
        let length = direction
            .iter()
            .map(|component| component * component)
            .sum::<f64>()
            .sqrt();

        direction.map(|component| component / length)
    }
}

impl CatalogRecord for StarRecord {
    const MAGIC: [u8; 4] = *b"SGZS";

    fn magnitude(&self) -> f32 {
        StarRecord::magnitude(self)
    }
}

/// Distance for each star. Sparse Hipparcos identifiers are stored separately.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct StarDetails {
    /// `log10(distance in pc) * 10000 + 1`, zero when unknown.
    pub log_distance: u16,
}

impl StarDetails {
    pub fn new(maybe_distance_pc: Option<f64>) -> Self {
        Self {
            log_distance: maybe_distance_pc.map_or(0, |distance_pc| {
                (distance_pc.max(1.0).log10() * LOG_DISTANCE_SCALE + 1.0)
                    .round()
                    .min(f64::from(u16::MAX)) as u16
            }),
        }
    }

    pub fn distance_pc(&self) -> Option<f64> {
        (self.log_distance > 0)
            .then(|| 10_f64.powf((f64::from(self.log_distance) - 1.0) / LOG_DISTANCE_SCALE))
    }
}

impl CatalogRecord for StarDetails {
    const MAGIC: [u8; 4] = *b"SGZT";

    fn magnitude(&self) -> f32 {
        0.0
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeepSkyKind {
    Galaxy = 0,
    EmissionNebula = 1,
    PlanetaryNebula = 2,
    ReflectionNebula = 3,
    SupernovaRemnant = 4,
    OpenCluster = 5,
    GlobularCluster = 6,
    StarAssociation = 7,
    DoubleStar = 8,
    Asterism = 9,
    DarkNebula = 10,
}

impl DeepSkyKind {
    pub const ALL: [Self; 11] = [
        Self::Galaxy,
        Self::EmissionNebula,
        Self::PlanetaryNebula,
        Self::ReflectionNebula,
        Self::SupernovaRemnant,
        Self::OpenCluster,
        Self::GlobularCluster,
        Self::StarAssociation,
        Self::DoubleStar,
        Self::Asterism,
        Self::DarkNebula,
    ];

    pub fn from_raw(raw: u32) -> Self {
        Self::ALL
            .into_iter()
            .find(|kind| *kind as u32 == raw)
            .unwrap_or(Self::Galaxy)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Galaxy => "Galaxy",
            Self::EmissionNebula => "Emission nebula",
            Self::PlanetaryNebula => "Planetary nebula",
            Self::ReflectionNebula => "Reflection nebula",
            Self::SupernovaRemnant => "Supernova remnant",
            Self::OpenCluster => "Open cluster",
            Self::GlobularCluster => "Globular cluster",
            Self::StarAssociation => "Stellar association",
            Self::DoubleStar => "Double star",
            Self::Asterism => "Asterism",
            Self::DarkNebula => "Dark nebula",
        }
    }

    pub fn has_diffuse_emission(self) -> bool {
        matches!(
            self,
            Self::EmissionNebula
                | Self::ReflectionNebula
                | Self::PlanetaryNebula
                | Self::SupernovaRemnant
        )
    }
}

pub const NO_SPRITE: u32 = u32::MAX;
pub const DEEP_SKY_FLAG_MAGNITUDE_KNOWN: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct DeepSkyRecord {
    /// Unit vector in the J2000 equatorial frame.
    pub direction_j2000: [f32; 3],
    /// Integrated visual magnitude; estimated from size when not measured.
    pub magnitude: f32,
    pub major_axis_rad: f32,
    pub minor_axis_rad: f32,
    /// Measured from north through east.
    pub position_angle_rad: f32,
    /// A `DeepSkyKind`.
    pub kind: u32,
    /// Index into the sprite texture array, or `NO_SPRITE`.
    pub sprite_layer: u32,
    pub flags: u32,
    /// Smaller half extent of the sprite showing this object, zero without one.
    pub sprite_half_size_rad: f32,
}

impl DeepSkyRecord {
    pub fn kind(&self) -> DeepSkyKind {
        DeepSkyKind::from_raw(self.kind)
    }

    pub fn is_magnitude_known(&self) -> bool {
        self.flags & DEEP_SKY_FLAG_MAGNITUDE_KNOWN != 0
    }
}

impl CatalogRecord for DeepSkyRecord {
    const MAGIC: [u8; 4] = *b"SGZD";

    fn magnitude(&self) -> f32 {
        self.magnitude
    }
}

/// A photograph of a deep-sky object, placed on the sky by its own astrometry.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SpriteRecord {
    /// Image center in the J2000 equatorial frame.
    pub direction_j2000: [f32; 3],
    pub magnitude: f32,
    pub half_width_rad: f32,
    pub half_height_rad: f32,
    /// Counter-clockwise angle from image up to celestial north.
    pub north_angle_rad: f32,
    /// Mean linear luminance of the image, used to conserve the object's flux.
    pub mean_luminance: f32,
    pub layer: u32,
    pub deep_sky_index: u32,
    /// The `DeepSkyKind` of the linked object.
    pub kind: u32,
}

impl CatalogRecord for SpriteRecord {
    const MAGIC: [u8; 4] = *b"SGZP";

    fn magnitude(&self) -> f32 {
        self.magnitude
    }
}

pub fn encode_records<T: CatalogRecord>(records: &[T]) -> Vec<u8> {
    let header = [
        u32::from_le_bytes(T::MAGIC),
        FORMAT_VERSION,
        u32::try_from(records.len()).expect("catalog fits in u32"),
        u32::try_from(size_of::<T>()).expect("record size fits in u32"),
    ];

    [bytemuck::cast_slice(&header), bytemuck::cast_slice(records)].concat()
}

/// Validates the header and returns the raw record bytes, ready for GPU upload.
pub fn record_bytes<T: CatalogRecord>(bytes: &[u8]) -> Result<&[u8], CatalogError> {
    let (header, records) = bytes
        .split_at_checked(HEADER_SIZE_IN_BYTES)
        .ok_or(CatalogError::Truncated)?;
    let count = record_count::<T>(header)?;
    records
        .get(..count * size_of::<T>())
        .ok_or(CatalogError::Truncated)
}

pub fn record_count<T: CatalogRecord>(header: &[u8]) -> Result<usize, CatalogError> {
    if header.len() < HEADER_SIZE_IN_BYTES {
        return Err(CatalogError::Truncated);
    }

    let [magic, version, count, record_size] = [0, 4, 8, 12].map(|offset| {
        u32::from_le_bytes(
            header[offset..offset + 4]
                .try_into()
                .expect("header fields are four bytes"),
        )
    });
    let expected_record_size = size_of::<T>() as u32;

    if magic.to_le_bytes() != T::MAGIC {
        return Err(CatalogError::Magic {
            found: magic.to_le_bytes(),
            expected: T::MAGIC,
        });
    }

    if version != FORMAT_VERSION {
        return Err(CatalogError::Version(version));
    }

    if record_size != expected_record_size {
        return Err(CatalogError::RecordSize {
            found: record_size,
            expected: expected_record_size,
        });
    }

    Ok(count as usize)
}

pub fn decode_records<T: CatalogRecord>(bytes: &[u8]) -> Result<Vec<T>, CatalogError> {
    Ok(bytemuck::pod_collect_to_vec(record_bytes::<T>(bytes)?))
}

/// Number of leading records at or brighter than `limiting_magnitude`.
pub fn count_brighter_than<T: CatalogRecord>(records: &[T], limiting_magnitude: f32) -> usize {
    records.partition_point(|record| record.magnitude() <= limiting_magnitude)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectNames {
    pub common_name: Option<String>,
    pub designations: Vec<String>,
}

/// Names keyed by record index, stored as `index<TAB>common name<TAB>designation[; designation...]` lines.
#[derive(Clone, Debug, Default)]
pub struct NameTable {
    names_by_index: HashMap<u32, ObjectNames>,
}

impl NameTable {
    pub fn parse(text: &str) -> Self {
        let names_by_index = text
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let index = fields.next()?.parse().ok()?;
                let common_name = fields
                    .next()
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned);
                let designations = fields
                    .next()
                    .map(|designations| {
                        designations
                            .split("; ")
                            .filter(|designation| !designation.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();

                Some((
                    index,
                    ObjectNames {
                        common_name,
                        designations,
                    },
                ))
            })
            .collect();

        Self { names_by_index }
    }

    pub fn encode(entries: &[(u32, ObjectNames)]) -> String {
        entries
            .iter()
            .fold(String::new(), |mut encoded, (index, names)| {
                let _ = writeln!(
                    encoded,
                    "{index}	{}	{}",
                    names.common_name.as_deref().unwrap_or_default(),
                    names.designations.join("; ")
                );

                encoded
            })
    }

    pub fn get(&self, index: u32) -> Option<&ObjectNames> {
        self.names_by_index.get(&index)
    }

    pub fn iter(&self) -> impl Iterator<Item = (u32, &ObjectNames)> {
        self.names_by_index
            .iter()
            .map(|(&index, names)| (index, names))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_star(magnitude: f32) -> StarRecord {
        StarRecord::encode(1.0, 0.5, [100.0, -50.0], magnitude, 0.65)
    }

    #[test]
    fn packed_stars_keep_sub_arcsecond_positions() {
        let star = StarRecord::encode(4.2, -0.7, [0.0, 0.0], 3.0, 0.5);
        let [x, y, z] = star.direction_at(0.0);
        let expected = [
            (-0.7_f64).cos() * 4.2_f64.cos(),
            (-0.7_f64).cos() * 4.2_f64.sin(),
            (-0.7_f64).sin(),
        ];
        let error_rad =
            ((x - expected[0]).powi(2) + (y - expected[1]).powi(2) + (z - expected[2]).powi(2))
                .sqrt();

        assert!(error_rad < 1e-8);
        assert!((StarDetails::new(Some(8.6)).distance_pc().expect("known") - 8.6).abs() < 0.01);
    }

    #[test]
    fn records_round_trip() {
        let stars = [sample_star(-1.0), sample_star(2.5)];
        let decoded = decode_records::<StarRecord>(&encode_records(&stars)).expect("valid catalog");

        assert_eq!(size_of::<StarRecord>(), 16);

        assert_eq!(decoded.len(), 2);
        assert_eq!(count_brighter_than(&decoded, 0.0), 1);
    }

    #[test]
    fn rejects_foreign_magic() {
        let stars = [sample_star(1.0)];

        assert!(matches!(
            decode_records::<DeepSkyRecord>(&encode_records(&stars)),
            Err(CatalogError::Magic { .. })
        ));
    }

    #[test]
    fn name_table_round_trips() {
        let entries = [(
            7,
            ObjectNames {
                common_name: Some("Sirius".to_owned()),
                designations: vec!["α CMa".to_owned(), "9 CMa".to_owned()],
            },
        )];
        let table = NameTable::parse(&NameTable::encode(&entries));
        let [(_, expected_names)] = &entries;

        assert_eq!(table.get(7), Some(expected_names));
    }
}
