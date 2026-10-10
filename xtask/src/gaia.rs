//! Gaia DR3 stars to the catalog's limiting magnitude, from the CDS `VizieR` mirror of the
//! Gaia archive (I/355/gaiadr3, indexed by magnitude, so bands download in seconds), converted to the Johnson V magnitudes and B-V colors the renderer uses and moved
//! from Gaia's J2016.0 epoch to J2000.0.

use std::{fs, io::Read, thread, time::Duration};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::workspace_root;

const TAP_SYNC_URL: &str = "https://tapvizier.cds.unistra.fr/TAPVizieR/tap/sync";
const MAX_ROWS_PER_QUERY: &str = "2000000";
/// Magnitude bands queried one at a time, each well below the service's row limit.
const G_MAGNITUDE_BANDS: [(f32, f32); 6] = [
    (-5.0, 9.5),
    (9.5, 10.3),
    (10.3, 10.9),
    (10.9, 11.35),
    (11.35, 11.7),
    (11.7, 12.0),
];
const MAX_ATTEMPTS: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_secs(20);
const GAIA_EPOCH_YEARS_AFTER_J2000: f64 = 16.0;
const MAS_PER_RADIAN: f64 = 206_264_806.247;
/// Color assumed for stars without BP-RP photometry, close to the Sun's.
const DEFAULT_BP_RP: f64 = 0.82;
/// Parallaxes measured to better than this fraction give a distance.
const MAX_PARALLAX_RELATIVE_ERROR: f64 = 0.2;
const MAS_PER_ARCSECOND: f64 = 1_000.0;
/// Riello et al. (2021), Gaia DR3 documentation table 5.9: G - V in powers of BP-RP.
const G_MINUS_V_BY_BP_RP: [f64; 4] = [-0.027_04, 0.014_24, -0.215_6, 0.014_26];
/// Same table: BP-RP in powers of Johnson B-V, valid for -0.5 < B-V < 3.5.
const BP_RP_BY_B_V: [f64; 6] = [0.064_83, 1.575, -0.781_5, 0.570_7, -0.176, 0.019_16];
const MIN_B_V: f64 = -0.5;
const MAX_B_V: f64 = 3.5;
const BISECTION_STEPS: u32 = 40;

#[derive(Deserialize)]
struct GaiaRow {
    #[serde(rename = "RA_ICRS")]
    ra: f64,
    #[serde(rename = "DE_ICRS")]
    dec: f64,
    #[serde(rename = "pmRA")]
    pmra: Option<f64>,
    #[serde(rename = "pmDE")]
    pmdec: Option<f64>,
    #[serde(rename = "Plx")]
    parallax: Option<f64>,
    #[serde(rename = "e_Plx")]
    parallax_error: Option<f64>,
    #[serde(rename = "Gmag")]
    phot_g_mean_mag: f64,
    #[serde(rename = "BP-RP")]
    bp_rp: Option<f64>,
}

/// A Gaia star converted to the catalog's conventions.
#[derive(Clone, Copy)]
pub struct GaiaStar {
    pub right_ascension_rad: f64,
    pub declination_rad: f64,
    pub proper_motion_mas_per_year: [f64; 2],
    pub visual_magnitude: f32,
    pub color_index: f32,
    pub maybe_distance_pc: Option<f64>,
}

fn polynomial(coefficients: &[f64], x: f64) -> f64 {
    coefficients
        .iter()
        .rev()
        .fold(0.0, |sum, coefficient| sum * x + coefficient)
}

/// Johnson B-V for a Gaia BP-RP color, inverting the monotonic DR3 relation by bisection.
fn b_minus_v(bp_rp: f64) -> f64 {
    let (low, high) = (0..BISECTION_STEPS).fold((MIN_B_V, MAX_B_V), |(low, high), _| {
        let middle = f64::midpoint(low, high);

        if polynomial(&BP_RP_BY_B_V, middle) < bp_rp {
            (middle, high)
        } else {
            (low, middle)
        }
    });

    f64::midpoint(low, high)
}

fn convert(row: &GaiaRow) -> GaiaStar {
    let bp_rp = row.bp_rp.unwrap_or(DEFAULT_BP_RP);
    let [pm_ra_mas, pm_dec_mas] = [row.pmra.unwrap_or(0.0), row.pmdec.unwrap_or(0.0)];
    let declination_2016_rad = row.dec.to_radians();
    let years = GAIA_EPOCH_YEARS_AFTER_J2000;
    let declination_rad = declination_2016_rad - pm_dec_mas * years / MAS_PER_RADIAN;
    let right_ascension_rad = row.ra.to_radians()
        - pm_ra_mas * years / MAS_PER_RADIAN / declination_2016_rad.cos().max(1e-6);
    let maybe_distance_pc = row
        .parallax
        .zip(row.parallax_error)
        .filter(|(parallax, error)| {
            *parallax > 0.0 && error / parallax < MAX_PARALLAX_RELATIVE_ERROR
        })
        .map(|(parallax, _)| MAS_PER_ARCSECOND / parallax);

    GaiaStar {
        right_ascension_rad: right_ascension_rad.rem_euclid(std::f64::consts::TAU),
        declination_rad,
        proper_motion_mas_per_year: [pm_ra_mas, pm_dec_mas],
        visual_magnitude: (row.phot_g_mean_mag - polynomial(&G_MINUS_V_BY_BP_RP, bp_rp)) as f32,
        color_index: b_minus_v(bp_rp) as f32,
        maybe_distance_pc,
    }
}

/// Runs one synchronous ADQL query and returns its CSV result.
fn run_query(query: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();

    ureq::Agent::config_builder()
        .user_agent("stargaze-xtask")
        .timeout_global(Some(Duration::from_mins(15)))
        .build()
        .new_agent()
        .post(TAP_SYNC_URL)
        .send_form([
            ("REQUEST", "doQuery"),
            ("LANG", "ADQL"),
            ("FORMAT", "csv"),
            ("MAXREC", MAX_ROWS_PER_QUERY),
            ("QUERY", query),
        ])
        .context("querying VizieR")?
        .into_body()
        .into_reader()
        .read_to_end(&mut bytes)?;

    Ok(bytes)
}

fn band_csv(minimum: f32, maximum: f32) -> Result<Vec<u8>> {
    let cache_path = workspace_root()
        .join("target/xtask-cache")
        .join(format!("gaia-dr3-g{minimum}-{maximum}.csv"));

    if let Ok(cached) = fs::read(&cache_path) {
        return Ok(cached);
    }

    let query = format!(
        "SELECT RA_ICRS, DE_ICRS, pmRA, pmDE, Plx, e_Plx, Gmag, \"BP-RP\" \
         FROM \"I/355/gaiadr3\" WHERE Gmag >= {minimum} AND Gmag < {maximum}"
    );
    let result = (1..=MAX_ATTEMPTS)
        .find_map(|attempt| {
            eprintln!("downloading Gaia DR3 stars with G {minimum}..{maximum} (attempt {attempt})");

            run_query(&query)
                .map_err(|error| {
                    eprintln!("VizieR query failed: {error:#}");
                    thread::sleep(RETRY_DELAY);
                })
                .ok()
        })
        .context("VizieR kept failing")?;

    fs::create_dir_all(cache_path.parent().context("cache directory")?)?;
    fs::write(&cache_path, &result)?;

    Ok(result)
}

/// All Gaia DR3 stars brighter than G magnitude 12, converted.
pub fn stars() -> Result<Vec<GaiaStar>> {
    let stars: Vec<GaiaStar> = G_MAGNITUDE_BANDS
        .iter()
        .map(|(minimum, maximum)| {
            let csv = band_csv(*minimum, *maximum)?;
            let rows = csv::Reader::from_reader(csv.as_slice())
                .deserialize::<GaiaRow>()
                .collect::<Result<Vec<_>, _>>()
                .with_context(|| format!("parsing Gaia band {minimum}..{maximum}"))?;

            Ok(rows.iter().map(convert).collect::<Vec<_>>())
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();

    ensure!(!stars.is_empty(), "no Gaia stars downloaded");

    Ok(stars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solar_colors_convert_to_solar_b_minus_v() {
        assert!((b_minus_v(0.82) - 0.65).abs() < 0.07, "{}", b_minus_v(0.82));
        assert!((polynomial(&BP_RP_BY_B_V, b_minus_v(1.5)) - 1.5).abs() < 1e-6);
    }

    #[test]
    fn g_is_close_to_v_for_white_stars() {
        assert!(polynomial(&G_MINUS_V_BY_BP_RP, 0.0).abs() < 0.03);
        assert!(polynomial(&G_MINUS_V_BY_BP_RP, 1.5) < -0.3);
    }
}
