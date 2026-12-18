//! Deep-sky objects from `OpenNGC` (CC BY-SA 4.0), linked to curated sprites.

use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;
use stargaze_astro::{
    catalog::{
        DEEP_SKY_FLAG_MAGNITUDE_KNOWN, DeepSkyKind, DeepSkyRecord, NO_SPRITE, NameTable,
        ObjectNames, encode_records,
    },
    frames::equatorial_from_right_ascension_declination,
};

use crate::{download, sprites, write_compressed};

const OPEN_NGC_URLS: [&str; 2] = [
    "https://raw.githubusercontent.com/mattiaverga/OpenNGC/master/database_files/NGC.csv",
    "https://raw.githubusercontent.com/mattiaverga/OpenNGC/master/database_files/addendum.csv",
];
const TYPICAL_GALAXY_COLOR_INDEX: f32 = 0.8;
const DEFAULT_AXIS_ARCMIN: f32 = 0.2;
const ARCMIN_PER_DEGREE: f32 = 60.0;
const ARCSEC_PER_ARCMIN: f32 = 60.0;
const DEGREES_PER_HOUR: f64 = 15.0;
/// Typical surface brightness used to estimate the magnitude of nebulae without photometry.
const ASSUMED_NEBULA_SURFACE_BRIGHTNESS: f32 = 23.5;
const MIN_UNMEASURED_NEBULA_AXIS_ARCMIN: f32 = 2.0;

#[derive(Deserialize)]
struct OpenNgcRow {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Type")]
    object_type: String,
    #[serde(rename = "RA")]
    right_ascension: String,
    #[serde(rename = "Dec")]
    declination: String,
    #[serde(rename = "MajAx")]
    major_axis_arcmin: Option<f32>,
    #[serde(rename = "MinAx")]
    minor_axis_arcmin: Option<f32>,
    #[serde(rename = "PosAng")]
    position_angle_deg: Option<f32>,
    #[serde(rename = "B-Mag")]
    blue_magnitude: Option<f32>,
    #[serde(rename = "V-Mag")]
    visual_magnitude: Option<f32>,
    #[serde(rename = "M")]
    messier: Option<u32>,
    #[serde(rename = "Common names")]
    common_names: String,
    #[serde(rename = "Identifiers")]
    identifiers: String,
}

pub struct DeepSkyObject {
    pub record: DeepSkyRecord,
    pub names: ObjectNames,
}

pub fn build(output_directory: &Path) -> Result<()> {
    let mut objects = OPEN_NGC_URLS
        .iter()
        .map(|url| parse_objects(&download(url)?).with_context(|| format!("parsing {url}")))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();

    objects.sort_by(|left, right| left.record.magnitude.total_cmp(&right.record.magnitude));
    sprites::build(output_directory, &mut objects)?;

    let records: Vec<DeepSkyRecord> = objects.iter().map(|object| object.record).collect();
    let names: Vec<(u32, ObjectNames)> = objects
        .into_iter()
        .zip(0_u32..)
        .map(|(object, index)| (index, object.names))
        .collect();

    write_compressed(
        &output_directory.join("deep_sky.bin.zst"),
        &encode_records(&records),
    )?;
    write_compressed(
        &output_directory.join("deep_sky_names.tsv.zst"),
        NameTable::encode(&names).as_bytes(),
    )
}

fn parse_objects(csv_bytes: &[u8]) -> Result<Vec<DeepSkyObject>> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b';')
        .from_reader(csv_bytes);

    Ok(reader
        .deserialize::<OpenNgcRow>()
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .filter_map(object_from_row)
        .collect())
}

fn kind_from_type(object_type: &str) -> Option<DeepSkyKind> {
    match object_type {
        "G" => Some(DeepSkyKind::Galaxy),
        "OCl" => Some(DeepSkyKind::OpenCluster),
        "GCl" => Some(DeepSkyKind::GlobularCluster),
        "*Ass" => Some(DeepSkyKind::StarAssociation),
        "HII" | "EmN" | "Neb" | "Cl+N" => Some(DeepSkyKind::EmissionNebula),
        "PN" => Some(DeepSkyKind::PlanetaryNebula),
        "RfN" => Some(DeepSkyKind::ReflectionNebula),
        "SNR" => Some(DeepSkyKind::SupernovaRemnant),
        _ => None,
    }
}

fn object_from_row(row: &OpenNgcRow) -> Option<DeepSkyObject> {
    let kind = match row.name.as_str() {
        "M040" => DeepSkyKind::DoubleStar,
        "NGC6994" | "Cl399" => DeepSkyKind::Asterism,
        "C099" => DeepSkyKind::DarkNebula,
        _ => kind_from_type(&row.object_type)?,
    };
    let (major_axis_arcmin, minor_axis_arcmin) = match row.name.as_str() {
        "C099" => (420.0, 300.0),
        "M040" => (0.88, 0.88),
        "NGC6994" => (2.8, 2.8),
        _ => {
            let default_axis = if kind.has_diffuse_emission() || kind == DeepSkyKind::Galaxy {
                DEFAULT_AXIS_ARCMIN
            } else {
                0.0
            };
            let major = row.major_axis_arcmin.unwrap_or(default_axis);
            (major, row.minor_axis_arcmin.unwrap_or(major))
        }
    };
    let measured_magnitude = row.visual_magnitude.or_else(|| {
        row.blue_magnitude
            .map(|blue_magnitude| blue_magnitude - TYPICAL_GALAXY_COLOR_INDEX)
    });
    let magnitude = match measured_magnitude {
        Some(magnitude) => magnitude,
        None if kind.has_diffuse_emission()
            && major_axis_arcmin >= MIN_UNMEASURED_NEBULA_AXIS_ARCMIN =>
        {
            estimated_magnitude(major_axis_arcmin, minor_axis_arcmin)
        }
        // Unmeasured fields remain searchable without contributing invented light.
        None if matches!(
            kind,
            DeepSkyKind::OpenCluster
                | DeepSkyKind::StarAssociation
                | DeepSkyKind::DarkNebula
                | DeepSkyKind::GlobularCluster
        ) =>
        {
            f32::MAX
        }
        None => return None,
    };
    let right_ascension_rad = (sexagesimal(&row.right_ascension)? * DEGREES_PER_HOUR).to_radians();
    let declination_rad = sexagesimal(&row.declination)?.to_radians();
    let direction =
        equatorial_from_right_ascension_declination(right_ascension_rad, declination_rad);
    let mut designations = vec![catalog_designation(&row.name)];
    // OpenNGC notes NGC 5866 as the proposed identification of M102.
    let messier = row
        .messier
        .or_else(|| (row.name == "NGC5866").then_some(102));
    if let Some(number) = messier {
        let designation = format!("M{number}");
        if !designations.contains(&designation) {
            designations.push(designation);
        }
    }
    for identifier in row.identifiers.split(',') {
        if let Some(number) = identifier
            .trim()
            .strip_prefix("C ")
            .and_then(|id| id.parse::<u32>().ok())
        {
            designations.push(format!("C{number}"));
        }
    }
    let common_names = match row.name.as_str() {
        "IC0434" => "Horsehead Nebula region,Horsehead Nebula,Barnard 33,B33,Orion B",
        "NGC2024" => "Flame Nebula",
        "NGC5457" => "Pinwheel Galaxy",
        "NGC0253" => "Sculptor Galaxy,Silver Coin,Silver Dollar Galaxy",
        _ => &row.common_names,
    };
    let mut names = common_names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let common_name = names.next().map(str::to_owned);
    designations.extend(names.map(str::to_owned));
    if row.name == "NGC6205" {
        designations.push("Hercules Cluster".to_owned());
    }

    Some(DeepSkyObject {
        record: DeepSkyRecord {
            direction_j2000: direction.as_vec3().to_array(),
            magnitude,
            major_axis_rad: (major_axis_arcmin / ARCMIN_PER_DEGREE).to_radians(),
            minor_axis_rad: (minor_axis_arcmin / ARCMIN_PER_DEGREE).to_radians(),
            position_angle_rad: row.position_angle_deg.unwrap_or(0.0).to_radians(),
            kind: kind as u32,
            sprite_layer: NO_SPRITE,
            sprite_half_size_rad: 0.0,
            flags: if measured_magnitude.is_some() {
                DEEP_SKY_FLAG_MAGNITUDE_KNOWN
            } else {
                0
            },
        },
        names: ObjectNames {
            common_name,
            designations,
        },
    })
}

/// Integrated magnitude of an ellipse with a typical nebular surface brightness.
fn estimated_magnitude(major_axis_arcmin: f32, minor_axis_arcmin: f32) -> f32 {
    let area_arcsec2 = std::f32::consts::FRAC_PI_4
        * major_axis_arcmin
        * minor_axis_arcmin
        * ARCSEC_PER_ARCMIN
        * ARCSEC_PER_ARCMIN;

    ASSUMED_NEBULA_SURFACE_BRIGHTNESS - 2.5 * area_arcsec2.log10()
}

/// Parses `HH:MM:SS.s` or `+DD:MM:SS.s` into hours or degrees.
fn sexagesimal(text: &str) -> Option<f64> {
    let is_negative = text.starts_with('-');
    let magnitude = text
        .trim_start_matches(['+', '-'])
        .split(':')
        .map(str::parse::<f64>)
        .zip([1.0, 60.0, 3_600.0])
        .try_fold(0.0, |acc, (component, divisor)| {
            Some(acc + component.ok()? / divisor)
        })?;

    Some(if is_negative { -magnitude } else { magnitude })
}

/// Normalize zero-padded `OpenNGC` designations for display and lookup.
pub fn catalog_designation(name: &str) -> String {
    if let Some((prefix, number)) = name.split_at_checked(1)
        && matches!(prefix, "M" | "C")
        && let Ok(number) = number.parse::<u32>()
    {
        return format!("{prefix}{number}");
    }

    ["NGC", "IC", "Mel"]
        .iter()
        .find_map(|prefix| {
            let number = name.strip_prefix(prefix)?;
            let trimmed = number.trim_start_matches('0');

            trimmed
                .chars()
                .next()
                .filter(char::is_ascii_digit)
                .map(|_| format!("{prefix} {trimmed}"))
        })
        .unwrap_or_else(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sexagesimal_angles() {
        let declination_deg = sexagesimal("-12:30:00").expect("valid angle");

        assert!((declination_deg + 12.5).abs() < 1e-9);
    }

    #[test]
    fn normalizes_catalog_designations() {
        assert_eq!(catalog_designation("NGC0224"), "NGC 224");
        assert_eq!(catalog_designation("Mel022"), "Mel 22");
        assert_eq!(catalog_designation("IC1613"), "IC 1613");
        assert_eq!(catalog_designation("NGC5194A"), "NGC 5194A");
        assert_eq!(catalog_designation("ESO056-115"), "ESO056-115");
    }

    #[test]
    fn estimates_large_nebula_magnitudes() {
        let magnitude = estimated_magnitude(30.0, 30.0);

        assert!((6.0..8.0).contains(&magnitude));
    }
}
