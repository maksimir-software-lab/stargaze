//! Populated places from `GeoNames` (every place with at least 1,000 people), for naming
//! picked locations and labelling the location globe.

use std::{collections::HashMap, fs, path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use stargaze_assets::places::{PlaceSource, encode_places};

use crate::{download, workspace_root, write_compressed};

const CITIES_URL: &str = "https://download.geonames.org/export/dump/cities1000.zip";
const CITIES_ENTRY: &str = "cities1000.txt";
const COUNTRIES_URL: &str = "https://download.geonames.org/export/dump/countryInfo.txt";
const ADMIN_REGIONS_URL: &str = "https://download.geonames.org/export/dump/admin1CodesASCII.txt";
const NAME_COLUMN: usize = 1;
const LATITUDE_COLUMN: usize = 4;
const LONGITUDE_COLUMN: usize = 5;
const COUNTRY_COLUMN: usize = 8;
const ADMIN_REGION_COLUMN: usize = 10;
const POPULATION_COLUMN: usize = 14;
const COUNTRY_NAME_COLUMN: usize = 4;

fn unzip_entry(archive: &[u8], entry: &str) -> Result<Vec<u8>> {
    let archive_path = workspace_root().join("target/xtask-cache/places.zip");

    fs::write(&archive_path, archive)?;

    let output = Command::new("unzip")
        .arg("-p")
        .arg(&archive_path)
        .arg(entry)
        .output()
        .context("running unzip")?;

    ensure!(output.status.success(), "unzip failed for {entry}");

    Ok(output.stdout)
}

fn tab_columns(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| line.split('\t').collect())
}

pub fn build(output_directory: &Path) -> Result<()> {
    let country_text = String::from_utf8(download(COUNTRIES_URL)?)?;
    let admin_text = String::from_utf8(download(ADMIN_REGIONS_URL)?)?;
    let cities_text = String::from_utf8(unzip_entry(&download(CITIES_URL)?, CITIES_ENTRY)?)?;
    let country_by_code: HashMap<&str, &str> = tab_columns(&country_text)
        .filter_map(|columns| Some((*columns.first()?, *columns.get(COUNTRY_NAME_COLUMN)?)))
        .collect();
    let admin_by_code: HashMap<&str, &str> = tab_columns(&admin_text)
        .filter_map(|columns| Some((*columns.first()?, *columns.get(1)?)))
        .collect();
    let mut places: Vec<(f64, f64, u32, String, String)> = tab_columns(&cities_text)
        .filter_map(|columns| {
            let country_code = *columns.get(COUNTRY_COLUMN)?;
            let country = country_by_code
                .get(country_code)
                .copied()
                .unwrap_or(country_code);
            let admin_code = format!("{country_code}.{}", columns.get(ADMIN_REGION_COLUMN)?);
            let region = admin_by_code
                .get(admin_code.as_str())
                .filter(|admin| **admin != country)
                .map_or_else(|| country.to_owned(), |admin| format!("{admin}, {country}"));

            Some((
                columns.get(LATITUDE_COLUMN)?.parse().ok()?,
                columns.get(LONGITUDE_COLUMN)?.parse().ok()?,
                columns.get(POPULATION_COLUMN)?.parse().unwrap_or(0),
                (*columns.get(NAME_COLUMN)?).to_owned(),
                region,
            ))
        })
        .collect();

    places.sort_by(|left, right| right.2.cmp(&left.2).then_with(|| left.3.cmp(&right.3)));

    let regions: Vec<String> = {
        let mut unique: Vec<String> = places.iter().map(|place| place.4.clone()).collect();

        unique.sort_unstable();
        unique.dedup();
        unique
    };
    let region_index_by_name: HashMap<&str, u16> = regions
        .iter()
        .enumerate()
        .map(|(index, region)| (region.as_str(), index as u16))
        .collect();
    let encoded_places: Vec<PlaceSource> = places
        .into_iter()
        .map(
            |(latitude_deg, longitude_deg, population, name, region)| PlaceSource {
                latitude_deg,
                longitude_deg,
                population,
                name,
                region: region_index_by_name
                    .get(region.as_str())
                    .copied()
                    .unwrap_or_default(),
            },
        )
        .collect();

    ensure!(u16::try_from(regions.len()).is_ok(), "too many regions");
    eprintln!(
        "{} places in {} regions",
        encoded_places.len(),
        regions.len()
    );

    write_compressed(
        &output_directory.join("places.bin.zst"),
        &encode_places(&encoded_places, &regions),
    )
}
