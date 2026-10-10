//! Observer location: explicit coordinates, or an approximation from the
//! system time zone so no location permission or network lookup is needed.

use std::fs;

use stargaze_astro::Observer;

use crate::settings::SavedLocation;

const ZONE_TABLE_PATH: &str = "/usr/share/zoneinfo/zone.tab";
const GREENWICH: (f64, f64) = (51.4769, -0.0005);
const MINUTES_PER_DEGREE: f64 = 60.0;
const SECONDS_PER_DEGREE: f64 = 3_600.0;

#[derive(Clone, Debug)]
pub struct Location {
    pub observer: Observer,
    pub description: String,
}

/// Explicit coordinates win, then the saved location, then the system time zone.
pub fn resolve(
    maybe_latitude_deg: Option<f64>,
    maybe_longitude_deg: Option<f64>,
    elevation_m: f64,
    maybe_saved: Option<&SavedLocation>,
) -> Location {
    if let (Some(latitude_deg), Some(longitude_deg)) = (maybe_latitude_deg, maybe_longitude_deg) {
        return Location {
            observer: Observer::from_degrees(latitude_deg, longitude_deg, elevation_m),
            description: format_coordinates(latitude_deg, longitude_deg),
        };
    }

    if let Some(saved) = maybe_saved {
        return Location {
            observer: Observer::from_degrees(
                saved.latitude_deg,
                saved.longitude_deg,
                saved.elevation_m,
            ),
            description: saved.name.clone(),
        };
    }

    time_zone_location(elevation_m)
}

pub fn time_zone_location(elevation_m: f64) -> Location {
    let maybe_zone_name = jiff::tz::TimeZone::system().iana_name().map(str::to_owned);
    let maybe_zone_location = maybe_zone_name.as_deref().and_then(|zone_name| {
        let zone_table = fs::read_to_string(ZONE_TABLE_PATH).ok()?;

        coordinates_for_zone(&zone_table, zone_name).map(|coordinates| (zone_name, coordinates))
    });

    if let Some((zone_name, (latitude_deg, longitude_deg))) = maybe_zone_location {
        Location {
            observer: Observer::from_degrees(latitude_deg, longitude_deg, elevation_m),
            description: place_name(zone_name),
        }
    } else {
        let (latitude_deg, longitude_deg) = GREENWICH;

        Location {
            observer: Observer::from_degrees(latitude_deg, longitude_deg, elevation_m),
            description: "Greenwich".to_owned(),
        }
    }
}

pub fn format_coordinates(latitude_deg: f64, longitude_deg: f64) -> String {
    format!(
        "{:.4}°{} {:.4}°{}",
        latitude_deg.abs(),
        if latitude_deg >= 0.0 { 'N' } else { 'S' },
        longitude_deg.abs(),
        if longitude_deg >= 0.0 { 'E' } else { 'W' },
    )
}

fn place_name(zone_name: &str) -> String {
    zone_name
        .rsplit('/')
        .next()
        .unwrap_or(zone_name)
        .replace('_', " ")
}

fn coordinates_for_zone(zone_table: &str, zone_name: &str) -> Option<(f64, f64)> {
    zone_table
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| {
            let mut fields = line.split('\t').skip(1);
            let coordinates = fields.next()?;

            (fields.next()? == zone_name).then(|| parse_iso6709(coordinates))?
        })
}

/// Parses `±DDMM[SS]±DDDMM[SS]` as used by the tz database.
fn parse_iso6709(text: &str) -> Option<(f64, f64)> {
    let split_index = text[1..].find(['+', '-'])? + 1;
    let (latitude, longitude) = text.split_at(split_index);

    Some((
        parse_component(latitude, 2)?,
        parse_component(longitude, 3)?,
    ))
}

fn parse_component(text: &str, degree_digits: usize) -> Option<f64> {
    let (sign, digits) = text.split_at(1);
    let degrees: f64 = digits.get(..degree_digits)?.parse().ok()?;
    let minutes: f64 = digits.get(degree_digits..degree_digits + 2)?.parse().ok()?;
    let seconds: f64 = digits
        .get(degree_digits + 2..)
        .filter(|seconds| !seconds.is_empty())
        .map_or(Some(0.0), |seconds| seconds.parse().ok())?;
    let magnitude = degrees + minutes / MINUTES_PER_DEGREE + seconds / SECONDS_PER_DEGREE;

    Some(if sign == "-" { -magnitude } else { magnitude })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_zone_coordinates() {
        let zone_table = "# comment\nHR\t+4548+01558\tEurope/Zagreb\nUS\t+404251-0740023\tAmerica/New_York\tEastern\n";
        let (latitude_deg, longitude_deg) =
            coordinates_for_zone(zone_table, "America/New_York").expect("zone is listed");

        assert!((latitude_deg - 40.714_17).abs() < 1e-4);
        assert!((longitude_deg + 74.006_39).abs() < 1e-4);
        assert!(coordinates_for_zone(zone_table, "Europe/Zagreb").is_some());
    }
}
