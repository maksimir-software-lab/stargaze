//! Moons, dwarf planets and bright asteroids from JPL: planetary satellite
//! mean elements and the Small-Body Database (public domain).

use std::{
    f64::consts::{PI, TAU},
    path::Path,
};

use anyhow::{Context, Result, bail};
use glam::DVec3;
use serde_json::Value;
use stargaze_astro::{
    minor_bodies::{
        CORRECTION_COMPONENTS, MinorPlanetElements, MoonElements, MoonFrame, OrbitCorrection,
        SolarSystemData, correction_between, orbit_normal,
    },
    solar_system::KM_PER_AU,
};

use crate::{download, write_compressed};

const MEAN_ELEMENTS_URL: &str = "https://ssd.jpl.nasa.gov/sats/elem/";
const SMALL_BODY_API_URL: &str = "https://ssd-api.jpl.nasa.gov/sbdb.api";
const HORIZONS_URL: &str = "https://ssd.jpl.nasa.gov/api/horizons.api";
const CORRECTION_START: &str = "2015-01-01";
const CORRECTION_STOP: &str = "2045-01-01";
const CORRECTION_START_JULIAN_DATE: f64 = 2_457_023.5;
const MOON_SEGMENT_DAYS: f64 = 730.5;
const MOON_POLYNOMIAL_TERMS: u8 = 12;
const MOON_HARMONIC_COUNT: u8 = 2;
const MOON_HARMONIC_TERMS: u8 = 5;
const PLUTO_POLYNOMIAL_TERMS: u8 = 10;
const MOON_SAMPLE_STEP: &str = "1 d";
const PLUTO_SEGMENT_DAYS: f64 = 1_826.25;
const PLUTO_SAMPLE_STEP: &str = "10 d";
const PLUTO_NUMBER: u32 = 134_340;
const PLUTO_SYSTEM_TARGET: &str = "999";
const SUN_CENTER: &str = "500@10";
const URANUS_POLE_DEG: (f64, f64) = (257.311, -15.175);
const PLUTO_POLE_DEG: (f64, f64) = (132.993, -6.163);

/// Moons with their mean radius (km, JPL) and geometric albedo (published averages).
const MOONS: [(&str, f64, f64); 22] = [
    ("Phobos", 11.08, 0.071),
    ("Deimos", 6.2, 0.068),
    ("Io", 1_821.49, 0.63),
    ("Europa", 1_560.8, 0.67),
    ("Ganymede", 2_631.2, 0.43),
    ("Callisto", 2_410.3, 0.22),
    ("Mimas", 198.2, 0.962),
    ("Enceladus", 252.1, 1.375),
    ("Tethys", 531.1, 1.229),
    ("Dione", 561.4, 0.998),
    ("Rhea", 763.5, 0.949),
    ("Titan", 2_574.76, 0.22),
    ("Hyperion", 135.0, 0.3),
    ("Iapetus", 734.3, 0.6),
    ("Miranda", 235.8, 0.32),
    ("Ariel", 578.9, 0.53),
    ("Umbriel", 584.7, 0.26),
    ("Titania", 788.9, 0.35),
    ("Oberon", 761.4, 0.31),
    ("Triton", 1_352.6, 0.72),
    ("Nereid", 170.0, 0.155),
    ("Charon", 606.0, 0.38),
];

/// Dwarf planets and the asteroids that get brightest, by number.
const MINOR_PLANETS: [(u32, bool); 29] = [
    (1, true),
    (134_340, true),
    (136_199, true),
    (136_108, true),
    (136_472, true),
    (2, false),
    (3, false),
    (4, false),
    (5, false),
    (6, false),
    (7, false),
    (8, false),
    (9, false),
    (10, false),
    (11, false),
    (12, false),
    (14, false),
    (15, false),
    (16, false),
    (18, false),
    (19, false),
    (20, false),
    (27, false),
    (29, false),
    (39, false),
    (44, false),
    (324, false),
    (433, false),
    (532, false),
];

pub fn build(output_directory: &Path) -> Result<()> {
    let moons = parse_moons(&String::from_utf8(download(MEAN_ELEMENTS_URL)?)?)?
        .into_iter()
        .map(|(moon, naif_id)| fit_moon(moon, naif_id))
        .collect::<Result<Vec<_>>>()?;
    let minor_planets = MINOR_PLANETS
        .iter()
        .map(|&(number, is_dwarf_planet)| {
            let minor_planet = fetch_minor_planet(number, is_dwarf_planet)?;

            if number == PLUTO_NUMBER {
                fit_pluto(minor_planet)
            } else {
                Ok(minor_planet)
            }
        })
        .collect::<Result<Vec<_>>>()?;
    let data = SolarSystemData {
        moons,
        minor_planets,
    };

    write_compressed(
        &output_directory.join("solar_system.bin.zst"),
        &postcard::to_allocvec(&data)?,
    )
}

fn table_rows(html: &str) -> Vec<Vec<String>> {
    html.split("<tr")
        .skip(1)
        .map(|row| {
            row.split("<td")
                .skip(1)
                .map(|cell| {
                    let content = cell.split_once('>').map_or("", |(_, rest)| rest);
                    let content = content.split("</td>").next().unwrap_or_default();
                    let mut text = String::new();
                    let mut is_inside_tag = false;

                    for character in content.chars() {
                        match character {
                            '<' => is_inside_tag = true,
                            '>' => is_inside_tag = false,
                            _ if !is_inside_tag => text.push(character),
                            _ => {}
                        }
                    }

                    text.trim().to_owned()
                })
                .collect()
        })
        .collect()
}

fn parse_moons(html: &str) -> Result<Vec<(MoonElements, u32)>> {
    let rows = table_rows(html);

    MOONS
        .iter()
        .map(|&(name, radius_km, albedo)| {
            let row = rows
                .iter()
                .find(|cells| cells.get(2).is_some_and(|cell| cell == name))
                .with_context(|| format!("{name} is missing from the JPL mean elements"))?;
            let number = |index: usize| -> Result<f64> {
                row.get(index)
                    .and_then(|cell| cell.trim_end_matches('.').parse().ok())
                    .with_context(|| format!("{name}: column {index} is not a number"))
            };
            let optional_number =
                |index: usize| row.get(index).and_then(|cell| cell.parse::<f64>().ok());
            let parent = row.get(1).context("parent column")?.clone();
            let frame = match row.get(5).map(String::as_str) {
                Some("Laplace") => MoonFrame::Laplace {
                    pole_right_ascension_deg: number(16)?,
                    pole_declination_deg: number(17)?,
                },
                Some("equatorial") => {
                    let (pole_right_ascension_deg, pole_declination_deg) = match parent.as_str() {
                        "Uranus" => URANUS_POLE_DEG,
                        "Pluto" => PLUTO_POLE_DEG,
                        other => bail!("no equatorial pole for {other}"),
                    };

                    MoonFrame::Laplace {
                        pole_right_ascension_deg,
                        pole_declination_deg,
                    }
                }
                Some("ecliptic") => MoonFrame::Ecliptic,
                other => bail!("{name}: unknown frame {other:?}"),
            };
            let epoch_text = row.get(6).context("epoch column")?;
            let naif_id: u32 = row
                .get(3)
                .and_then(|cell| cell.parse().ok())
                .with_context(|| format!("{name}: missing NAIF id"))?;

            Ok((
                MoonElements {
                    name: name.to_owned(),
                    parent,
                    frame,
                    epoch_julian_date_tdb: calendar_epoch_to_julian_date(epoch_text)
                        .with_context(|| format!("{name}: epoch {epoch_text}"))?,
                    semi_major_axis_km: number(7)?,
                    eccentricity: number(8)?,
                    periapsis_argument_deg: number(9)?,
                    mean_anomaly_deg: number(10)?,
                    inclination_deg: number(11)?,
                    ascending_node_deg: number(12)?,
                    period_days: number(13)?,
                    apsidal_period_years: optional_number(14).filter(|period| *period > 0.0),
                    nodal_period_years: optional_number(15).filter(|period| *period > 0.0),
                    radius_km,
                    geometric_albedo: albedo,
                    correction: None,
                },
                naif_id,
            ))
        })
        .collect()
}

/// Horizons state vectors (ICRF, km) of `target` relative to `center` at TDB Julian dates.
fn horizons_vectors(target: &str, center: &str, step: &str) -> Result<Vec<(f64, DVec3)>> {
    let url = format!(
        "{HORIZONS_URL}?format=text&COMMAND='{target}'&OBJ_DATA='NO'&MAKE_EPHEM='YES'&EPHEM_TYPE='VECTORS'&CENTER='{center}'&REF_PLANE='FRAME'&REF_SYSTEM='ICRF'&OUT_UNITS='KM-D'&VEC_TABLE='1'&CSV_FORMAT='YES'&START_TIME='{CORRECTION_START}'&STOP_TIME='{CORRECTION_STOP}'&STEP_SIZE='{}'",
        step.replace(' ', "%20")
    );
    let text = String::from_utf8(download(&url)?)?;
    let table = text
        .split("$$SOE")
        .nth(1)
        .and_then(|rest| rest.split("$$EOE").next())
        .with_context(|| format!("no vector table for {target}"))?;

    table
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split(',').map(str::trim).collect();
            let number = |index: usize| -> Result<f64> {
                fields
                    .get(index)
                    .and_then(|field| field.parse().ok())
                    .with_context(|| format!("bad vector line: {line}"))
            };

            Ok((number(0)?, DVec3::new(number(2)?, number(3)?, number(4)?)))
        })
        .collect()
}

/// Least-squares fits, segment by segment, of the corrections from `model` to `samples`.
fn fit_correction(
    samples: &[(f64, DVec3)],
    model: impl Fn(f64) -> DVec3,
    mean_longitude_rad: impl Fn(f64) -> f64,
    period_days: f64,
    template: &OrbitCorrection,
) -> OrbitCorrection {
    let segment_days = template.segment_days;
    let segment_count = samples.last().map_or(0, |(date, _)| {
        ((date - CORRECTION_START_JULIAN_DATE) / segment_days).ceil() as usize
    });
    let terms = template.terms_per_component();
    let segments = (0..segment_count)
        .map(|segment| {
            let start = CORRECTION_START_JULIAN_DATE + segment as f64 * segment_days;
            let mut previous_longitude: Option<f64> = None;
            let rows: Vec<(Vec<f64>, [f64; 3])> = samples
                .iter()
                .filter(|(date, _)| (start..=start + segment_days).contains(date))
                .map(|(date, actual)| {
                    let normal = orbit_normal(&model, *date, period_days);
                    let [longitude, latitude, radial] =
                        correction_between(model(*date), normal, *actual);
                    let unwrapped = previous_longitude.map_or(longitude, |previous| {
                        previous + (longitude - previous + PI).rem_euclid(TAU) - PI
                    });

                    previous_longitude = Some(unwrapped);

                    (
                        template.basis(
                            2.0 * (date - start) / segment_days - 1.0,
                            mean_longitude_rad(*date),
                        ),
                        [unwrapped, latitude, radial],
                    )
                })
                .collect();

            (0..CORRECTION_COMPONENTS)
                .flat_map(|component| {
                    let coefficients = least_squares(
                        rows.iter().map(|(basis, values)| {
                            (
                                basis.as_slice(),
                                values.get(component).copied().unwrap_or_default(),
                            )
                        }),
                        terms,
                    );

                    coefficients
                        .into_iter()
                        .map(|coefficient| coefficient as f32)
                })
                .collect()
        })
        .collect();

    OrbitCorrection {
        segments,
        ..template.clone()
    }
}

/// Solves the normal equations of a linear least-squares problem by Gaussian elimination.
fn least_squares<'a>(rows: impl Iterator<Item = (&'a [f64], f64)>, size: usize) -> Vec<f64> {
    let mut matrix = vec![vec![0.0; size + 1]; size];

    for (basis, value) in rows {
        for row in 0..size {
            for column in 0..size {
                matrix[row][column] += basis[row] * basis[column];
            }

            matrix[row][size] += basis[row] * value;
        }
    }

    for pivot in 0..size {
        let best = (pivot..size)
            .max_by(|left, right| {
                matrix[*left][pivot]
                    .abs()
                    .total_cmp(&matrix[*right][pivot].abs())
            })
            .unwrap_or(pivot);

        matrix.swap(pivot, best);

        let divisor = matrix[pivot][pivot];

        if divisor.abs() < 1e-300 {
            continue;
        }

        for value in &mut matrix[pivot][pivot..=size] {
            *value /= divisor;
        }

        let pivot_row = matrix[pivot].clone();

        for (row_index, row) in matrix.iter_mut().enumerate() {
            if row_index != pivot {
                let factor = row[pivot];

                for (value, pivot_value) in
                    row[pivot..=size].iter_mut().zip(&pivot_row[pivot..=size])
                {
                    *value -= factor * pivot_value;
                }
            }
        }
    }

    matrix.iter().map(|row| row[size]).collect()
}

fn report_fit(name: &str, samples: &[(f64, DVec3)], corrected: impl Fn(f64) -> DVec3) {
    let mut errors_km: Vec<f64> = samples
        .iter()
        .map(|(date, actual)| corrected(*date).distance(*actual))
        .collect();

    errors_km.sort_by(f64::total_cmp);

    let percentile = |fraction: f64| {
        errors_km
            .get(((errors_km.len() - 1) as f64 * fraction) as usize)
            .copied()
            .unwrap_or_default()
    };
    let median_radius_km = samples
        .get(samples.len() / 2)
        .map_or(1.0, |(_, actual)| actual.length());

    eprintln!(
        "{name}: fit error median {:.1}, 99% {:.1}, max {:.1} ({:.3}% of orbit)",
        percentile(0.5),
        percentile(0.99),
        percentile(1.0),
        percentile(0.99) / median_radius_km * 100.0
    );
}

fn fit_moon(mut moon: MoonElements, naif_id: u32) -> Result<MoonElements> {
    let center = format!("500@{}", naif_id / 100 * 100 + 99);
    let samples = horizons_vectors(&naif_id.to_string(), &center, MOON_SAMPLE_STEP)?;
    let model = |date: f64| moon.mean_planetocentric_km(date);
    let mean_longitude = |date: f64| moon.mean_longitude_rad(date);

    moon.correction = Some(fit_correction(
        &samples,
        model,
        mean_longitude,
        moon.period_days,
        &OrbitCorrection {
            start_julian_date_tdb: CORRECTION_START_JULIAN_DATE,
            segment_days: MOON_SEGMENT_DAYS,
            polynomial_terms: MOON_POLYNOMIAL_TERMS,
            harmonic_count: MOON_HARMONIC_COUNT,
            harmonic_terms: MOON_HARMONIC_TERMS,
            segments: Vec::new(),
        },
    ));
    report_fit(&moon.name, &samples, |date| moon.planetocentric_km(date));

    Ok(moon)
}

fn fit_pluto(mut pluto: MinorPlanetElements) -> Result<MinorPlanetElements> {
    let samples: Vec<(f64, DVec3)> =
        horizons_vectors(PLUTO_SYSTEM_TARGET, SUN_CENTER, PLUTO_SAMPLE_STEP)?
            .into_iter()
            .map(|(date, position_km)| (date, position_km / KM_PER_AU))
            .collect();
    let period_days = 360.0 / pluto.mean_motion_deg_per_day;
    let model = |date: f64| pluto.osculating_heliocentric_au(date);

    pluto.correction = Some(fit_correction(
        &samples,
        model,
        |_| 0.0,
        period_days,
        &OrbitCorrection {
            start_julian_date_tdb: CORRECTION_START_JULIAN_DATE,
            segment_days: PLUTO_SEGMENT_DAYS,
            polynomial_terms: PLUTO_POLYNOMIAL_TERMS,
            harmonic_count: 0,
            harmonic_terms: 0,
            segments: Vec::new(),
        },
    ));
    report_fit(&pluto.name, &samples, |date| {
        pluto.heliocentric_equatorial_au(date)
    });

    Ok(pluto)
}

/// Parses `2000-01-01.5` style epochs.
fn calendar_epoch_to_julian_date(text: &str) -> Option<f64> {
    let mut parts = text.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: f64 = parts.next()?.parse().ok()?;
    let (adjusted_year, adjusted_month) = if month <= 2 {
        (year - 1, month + 12)
    } else {
        (year, month)
    };
    let century = adjusted_year.div_euclid(100);
    let gregorian_correction = 2 - century + century.div_euclid(4);

    Some(
        (365.25 * (adjusted_year + 4_716) as f64).floor()
            + (30.6001 * (adjusted_month + 1) as f64).floor()
            + day
            + gregorian_correction as f64
            - 1_524.5,
    )
}

fn fetch_minor_planet(number: u32, is_dwarf_planet: bool) -> Result<MinorPlanetElements> {
    let url = format!("{SMALL_BODY_API_URL}?sstr={number}&phys-par=1&full-prec=1");
    let response: Value = serde_json::from_slice(&download(&url)?)?;
    let orbit = &response["orbit"];
    let element = |name: &str| -> Result<f64> {
        orbit["elements"]
            .as_array()
            .and_then(|elements| elements.iter().find(|element| element["name"] == name))
            .and_then(|element| element["value"].as_str())
            .and_then(|value| value.parse().ok())
            .with_context(|| format!("{number}: missing element {name}"))
    };
    let physical = |name: &str| -> Option<f64> {
        response["phys_par"]
            .as_array()?
            .iter()
            .find(|parameter| parameter["name"] == name)?["value"]
            .as_str()?
            .parse()
            .ok()
    };
    let full_name = response["object"]["fullname"]
        .as_str()
        .context("missing object name")?;
    let name = full_name
        .trim_start_matches(|character: char| character.is_ascii_digit() || character == ' ')
        .split(" (")
        .next()
        .unwrap_or(full_name)
        .to_owned();

    Ok(MinorPlanetElements {
        number,
        name,
        is_dwarf_planet,
        epoch_julian_date_tdb: orbit["epoch"]
            .as_str()
            .and_then(|epoch| epoch.parse().ok())
            .context("missing epoch")?,
        semi_major_axis_au: element("a")?,
        eccentricity: element("e")?,
        inclination_deg: element("i")?,
        ascending_node_deg: element("om")?,
        periapsis_argument_deg: element("w")?,
        mean_anomaly_deg: element("ma")?,
        mean_motion_deg_per_day: element("n")?,
        absolute_magnitude: physical("H").context("missing absolute magnitude")?,
        slope: physical("G").unwrap_or(0.15),
        radius_km: physical("diameter").map(|diameter| diameter / 2.0),
        correction: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_calendar_epochs() {
        assert_eq!(
            calendar_epoch_to_julian_date("2000-01-01.5"),
            Some(2_451_545.0)
        );
        assert_eq!(
            calendar_epoch_to_julian_date("2020-01-01.0"),
            Some(2_458_849.5)
        );
    }
}
