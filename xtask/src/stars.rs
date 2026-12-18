use std::{collections::HashMap, path::Path};

use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use serde::Deserialize;
use stargaze_astro::catalog::{NameTable, ObjectNames, StarDetails, StarRecord, encode_records};
use stargaze_astro::star_zones::StarZones;

use crate::{
    download,
    gaia::{self, GaiaStar},
    write_compressed,
};

pub const DEFAULT_LIMITING_MAGNITUDE: f32 = 13.25;
const HYG_URL: &str =
    "https://codeberg.org/astronexus/hyg/media/branch/main/data/hyg/CURRENT/hyg_v44.csv.gz";
const UNKNOWN_DISTANCE_PC: f64 = 100_000.0;
const DEFAULT_COLOR_INDEX: f32 = 0.6;
const SUN_CATALOG_ID: u32 = 0;
/// Gaia saturates on bright stars, where Hipparcos (through HYG) is complete and better.
const GAIA_MIN_VISUAL_MAGNITUDE: f32 = 7.0;
/// A Gaia star this close to an HYG star of similar brightness is the same star.
const DUPLICATE_RADIUS_ARCSEC: f64 = 6.0;
const DUPLICATE_MAX_MAGNITUDE_DIFFERENCE: f32 = 1.0;
const ARCSEC_PER_RADIAN: f64 = 206_264.806;
/// Cells of the lookup grid used to find nearby HYG stars, in radians.
const DUPLICATE_CELL_RAD: f64 = 1e-3;
const GREEK_LETTER_BY_BAYER_ABBREVIATION: [(&str, &str); 24] = [
    ("Alp", "α"),
    ("Bet", "β"),
    ("Gam", "γ"),
    ("Del", "δ"),
    ("Eps", "ε"),
    ("Zet", "ζ"),
    ("Eta", "η"),
    ("The", "θ"),
    ("Iot", "ι"),
    ("Kap", "κ"),
    ("Lam", "λ"),
    ("Mu", "μ"),
    ("Nu", "ν"),
    ("Xi", "ξ"),
    ("Omi", "ο"),
    ("Pi", "π"),
    ("Rho", "ρ"),
    ("Sig", "σ"),
    ("Tau", "τ"),
    ("Ups", "υ"),
    ("Phi", "φ"),
    ("Chi", "χ"),
    ("Psi", "ψ"),
    ("Ome", "ω"),
];
const SUPERSCRIPT_BY_DIGIT: [(char, char); 10] = [
    ('0', '⁰'),
    ('1', '¹'),
    ('2', '²'),
    ('3', '³'),
    ('4', '⁴'),
    ('5', '⁵'),
    ('6', '⁶'),
    ('7', '⁷'),
    ('8', '⁸'),
    ('9', '⁹'),
];

#[derive(Deserialize)]
struct HygRow {
    id: u32,
    hip: Option<u32>,
    proper: String,
    rarad: f64,
    decrad: f64,
    dist: f64,
    pmra: f64,
    pmdec: f64,
    mag: f32,
    ci: Option<f32>,
    bayer: String,
    flam: Option<u32>,
    con: String,
}

struct Star {
    record: StarRecord,
    details: StarDetails,
    hipparcos_id: Option<u32>,
    names: Option<Box<ObjectNames>>,
}

pub fn build(output_directory: &Path, limiting_magnitude: f32) -> Result<()> {
    ensure!(
        limiting_magnitude.is_finite() && limiting_magnitude <= DEFAULT_LIMITING_MAGNITUDE,
        "star limit exceeds Gaia coverage"
    );
    let compressed = download(HYG_URL)?;
    let mut reader = csv::Reader::from_reader(GzDecoder::new(compressed.as_slice()));
    let mut stars = reader
        .deserialize::<HygRow>()
        .filter_map(|row| match row {
            Ok(row) if row.id != SUN_CATALOG_ID && row.mag <= limiting_magnitude => {
                Some(Ok(star_from_row(row)))
            }
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        })
        .collect::<Result<Vec<_>, _>>()
        .context("parsing HYG catalog")?;
    let hyg_positions: Vec<(f64, f64, f32)> = stars
        .iter()
        .map(|star| {
            (
                star.record.right_ascension_rad(),
                star.record.declination_rad(),
                star.record.magnitude(),
            )
        })
        .collect();
    let duplicates = DuplicateIndex::new(&hyg_positions);
    let hyg_count = stars.len();
    gaia::visit_stars(limiting_magnitude, |star| {
        if star.visual_magnitude >= GAIA_MIN_VISUAL_MAGNITUDE
            && star.visual_magnitude <= limiting_magnitude
            && !duplicates.contains(&star)
        {
            stars.push(star_from_gaia(star));
        }
    })?;
    eprintln!(
        "{hyg_count} HYG stars and {} Gaia DR3 stars",
        stars.len() - hyg_count
    );
    let zones = StarZones::pack(&mut stars, |star| &star.record);
    write_compressed(
        &output_directory.join("star_zones.bin.zst"),
        &postcard::to_stdvec(&zones)?,
    )?;

    let records: Vec<StarRecord> = stars.iter().map(|star| star.record).collect();
    let details: Vec<StarDetails> = stars.iter().map(|star| star.details).collect();
    let hipparcos: Vec<_> = stars
        .iter()
        .zip(0_u32..)
        .filter_map(|(star, index)| star.hipparcos_id.map(|id| (index, id)))
        .collect();
    write_compressed(
        &output_directory.join("hipparcos.bin.zst"),
        &postcard::to_stdvec(&hipparcos)?,
    )?;
    let names: Vec<(u32, ObjectNames)> = stars
        .into_iter()
        .zip(0_u32..)
        .filter_map(|(star, index)| star.names.map(|names| (index, *names)))
        .collect();

    write_compressed(
        &output_directory.join("stars.bin.zst"),
        &encode_records(&records),
    )?;
    write_compressed(
        &output_directory.join("star_details.bin.zst"),
        &encode_records(&details),
    )?;
    write_compressed(
        &output_directory.join("star_names.tsv.zst"),
        NameTable::encode(&names).as_bytes(),
    )?;

    Ok(())
}

/// HYG stars bucketed by position, to recognize Gaia stars HYG already has.
struct DuplicateIndex<'a> {
    positions: &'a [(f64, f64, f32)],
    indices_by_cell: HashMap<(i64, i64), Vec<usize>>,
}

fn cell_of(right_ascension_rad: f64, declination_rad: f64) -> (i64, i64) {
    (
        (right_ascension_rad * declination_rad.cos() / DUPLICATE_CELL_RAD).floor() as i64,
        (declination_rad / DUPLICATE_CELL_RAD).floor() as i64,
    )
}

impl<'a> DuplicateIndex<'a> {
    fn new(positions: &'a [(f64, f64, f32)]) -> Self {
        let indices_by_cell = positions.iter().enumerate().fold(
            HashMap::<(i64, i64), Vec<usize>>::new(),
            |mut cells, (index, (right_ascension_rad, declination_rad, _))| {
                cells
                    .entry(cell_of(*right_ascension_rad, *declination_rad))
                    .or_default()
                    .push(index);
                cells
            },
        );

        Self {
            positions,
            indices_by_cell,
        }
    }

    fn contains(&self, star: &GaiaStar) -> bool {
        let (cell_x, cell_y) = cell_of(star.right_ascension_rad, star.declination_rad);

        (cell_x - 1..=cell_x + 1)
            .flat_map(|x| (cell_y - 1..=cell_y + 1).map(move |y| (x, y)))
            .filter_map(|cell| self.indices_by_cell.get(&cell))
            .flatten()
            .filter_map(|index| self.positions.get(*index))
            .any(|(right_ascension_rad, declination_rad, magnitude)| {
                let right_ascension_difference = (star.right_ascension_rad - right_ascension_rad
                    + std::f64::consts::PI)
                    .rem_euclid(std::f64::consts::TAU)
                    - std::f64::consts::PI;
                let separation_arcsec = (right_ascension_difference * declination_rad.cos())
                    .hypot(star.declination_rad - declination_rad)
                    * ARCSEC_PER_RADIAN;

                separation_arcsec < DUPLICATE_RADIUS_ARCSEC
                    && (magnitude - star.visual_magnitude).abs()
                        < DUPLICATE_MAX_MAGNITUDE_DIFFERENCE
            })
    }
}

fn star_from_gaia(star: GaiaStar) -> Star {
    Star {
        record: StarRecord::encode(
            star.right_ascension_rad,
            star.declination_rad,
            star.proper_motion_mas_per_year,
            star.visual_magnitude,
            star.color_index,
        ),
        details: StarDetails::new(star.maybe_distance_pc),
        hipparcos_id: None,
        names: None,
    }
}

fn star_from_row(row: HygRow) -> Star {
    let maybe_distance_pc = (row.dist > 0.0 && row.dist < UNKNOWN_DISTANCE_PC).then_some(row.dist);
    let designations: Vec<_> = [
        bayer_designation(&row.bayer, &row.con),
        row.flam.map(|number| format!("{number} {}", row.con)),
    ]
    .into_iter()
    .flatten()
    .collect();

    Star {
        record: StarRecord::encode(
            row.rarad,
            row.decrad,
            [row.pmra, row.pmdec],
            row.mag,
            row.ci.unwrap_or(DEFAULT_COLOR_INDEX),
        ),
        details: StarDetails::new(maybe_distance_pc),
        hipparcos_id: row.hip,
        names: (!row.proper.is_empty() || !designations.is_empty()).then(|| {
            Box::new(ObjectNames {
                common_name: Some(row.proper).filter(|name| !name.is_empty()),
                designations,
            })
        }),
    }
}

fn bayer_designation(bayer: &str, constellation: &str) -> Option<String> {
    let (letter, maybe_index) = bayer
        .split_once('-')
        .map_or((bayer, None), |(letter, index)| (letter, Some(index)));
    let (_, greek_letter) = GREEK_LETTER_BY_BAYER_ABBREVIATION
        .iter()
        .find(|(abbreviation, _)| *abbreviation == letter)?;
    let superscript: String = maybe_index
        .unwrap_or_default()
        .chars()
        .filter_map(|digit| {
            SUPERSCRIPT_BY_DIGIT
                .iter()
                .find(|(candidate, _)| *candidate == digit)
                .map(|(_, superscript)| *superscript)
        })
        .collect();

    Some(format!("{greek_letter}{superscript} {constellation}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bayer_designations() {
        assert_eq!(bayer_designation("Alp", "CMa").as_deref(), Some("α CMa"));
        assert_eq!(bayer_designation("Alp-2", "Cen").as_deref(), Some("α² Cen"));
        assert_eq!(bayer_designation("", "Cen"), None);
    }
}
