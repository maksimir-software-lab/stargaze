//! Human readable details for the selected object.

use std::f64::consts::TAU;

use stargaze_astro::{
    Epoch,
    frames::{azimuth_altitude_rad, right_ascension_declination_rad},
    satellites::Satellite,
    solar_system::{Body, BodyId, KM_PER_AU},
};

use crate::{
    catalogs::Catalogs,
    scene::{Scene, SkyObject},
    settings::{CoordinateFormat, TimeFormat},
};

const LIGHT_YEARS_PER_PARSEC: f64 = 3.261_564;
const ARCSECONDS_PER_DEGREE: f64 = 3_600.0;
const ARCMINUTES_PER_DEGREE: f64 = 60.0;
const HOURS_PER_TURN: f64 = 24.0;
const KM_DISPLAY_LIMIT: f64 = 10_000_000.0;
const SECONDS_PER_HOUR: f64 = 3_600.0;

pub struct Description {
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<(&'static str, String)>,
    /// Credit for the image drawn for this object, when there is one.
    pub maybe_image_credit: Option<&'static str>,
}

pub fn describe(
    object: SkyObject,
    scene: &Scene,
    catalogs: &Catalogs,
    satellites: &[Satellite],
    coordinate_format: CoordinateFormat,
) -> Option<Description> {
    let description = match object {
        SkyObject::Body(id) => describe_body(id, scene, catalogs),
        SkyObject::Star(index) => describe_star(index, catalogs),
        SkyObject::DeepSky(index) => describe_deep_sky(index, catalogs),
        SkyObject::Satellite(norad_id) => describe_satellite(norad_id, scene, satellites),
    }?;
    let direction_j2000 = object_direction(object, scene, catalogs, satellites)?;

    Some(Description {
        rows: description
            .rows
            .into_iter()
            .chain(position_rows(scene, direction_j2000, coordinate_format))
            .collect(),
        ..description
    })
}

fn object_direction(
    object: SkyObject,
    scene: &Scene,
    catalogs: &Catalogs,
    satellites: &[Satellite],
) -> Option<glam::DVec3> {
    match object {
        SkyObject::Body(id) => scene.body_state(id).map(|state| state.direction_j2000),
        SkyObject::Star(index) => catalogs.stars.get(index as usize).map(|star| {
            crate::scene::star_direction(star, scene.orientation.epoch.years_since_j2000_tt())
        }),
        SkyObject::DeepSky(index) => catalogs
            .deep_sky
            .get(index as usize)
            .map(|record| glam::DVec3::from_array(record.direction_j2000.map(f64::from))),
        SkyObject::Satellite(norad_id) => scene
            .satellites
            .iter()
            .find(|visible| {
                satellites
                    .get(visible.satellite_index)
                    .is_some_and(|satellite| satellite.norad_id == norad_id)
            })
            .map(|visible| visible.observation.direction_j2000),
    }
}

fn body_subtitle(id: BodyId, catalogs: &Catalogs) -> String {
    match id {
        BodyId::Major(Body::Sun) => "Star".to_owned(),
        BodyId::Major(Body::Moon) => "Moon of Earth".to_owned(),
        BodyId::Major(_) => "Planet".to_owned(),
        BodyId::Moon(index) => catalogs
            .solar_system
            .moons
            .get(usize::from(index))
            .map_or_else(
                || "Moon".to_owned(),
                |moon| format!("Moon of {}", moon.parent),
            ),
        BodyId::MinorPlanet(index) => catalogs
            .solar_system
            .minor_planets
            .get(usize::from(index))
            .map_or_else(
                || "Minor planet".to_owned(),
                |minor_planet| {
                    let kind = if minor_planet.is_dwarf_planet {
                        "Dwarf planet"
                    } else {
                        "Asteroid"
                    };

                    format!("{kind} · ({})", minor_planet.number)
                },
            ),
    }
}

fn describe_body(id: BodyId, scene: &Scene, catalogs: &Catalogs) -> Option<Description> {
    let state = scene.body_state(id)?;
    let is_near = matches!(id, BodyId::Major(Body::Moon));
    let distance = if is_near {
        format_kilometers(state.distance_km)
    } else {
        format!("{:.3} au", state.distance_km / KM_PER_AU)
    };
    let illumination_row = (id != BodyId::Major(Body::Sun)).then(|| {
        (
            "Illuminated",
            format!("{:.0}%", state.illuminated_fraction() * 100.0),
        )
    });

    Some(Description {
        title: id.name(&catalogs.solar_system).to_owned(),
        subtitle: body_subtitle(id, catalogs),
        rows: [
            Some(("Magnitude", format_magnitude(state.visual_magnitude))),
            Some(("Distance", distance)),
            Some(("Diameter", format_angle(2.0 * state.angular_radius_rad))),
            illumination_row,
        ]
        .into_iter()
        .flatten()
        .collect(),
        maybe_image_credit: None,
    })
}

fn describe_star(index: u32, catalogs: &Catalogs) -> Option<Description> {
    let star = catalogs.stars.get(index as usize)?;
    let maybe_names = catalogs.star_names.get(index);
    let title = catalogs.star_title(index);
    let catalog_numbers = catalogs.hipparcos_id(index).map(|id| format!("HIP {id}"));
    let subtitle = std::iter::once("Star".to_owned())
        .chain(
            maybe_names
                .into_iter()
                .flat_map(|names| names.designations.iter().cloned()),
        )
        .chain(catalog_numbers)
        .filter(|part| *part != title)
        .collect::<Vec<_>>()
        .join(" · ");
    let distance_row = catalogs
        .star_details
        .get(index as usize)
        .and_then(stargaze_astro::catalog::StarDetails::distance_pc)
        .map(|distance_pc| {
            (
                "Distance",
                format!("{:.1} ly", distance_pc * LIGHT_YEARS_PER_PARSEC),
            )
        });

    Some(Description {
        title,
        subtitle,
        rows: [
            Some(("Magnitude", format_magnitude(f64::from(star.magnitude())))),
            Some(("Color (B−V)", format!("{:.2}", star.color_index()))),
            distance_row,
        ]
        .into_iter()
        .flatten()
        .collect(),
        maybe_image_credit: None,
    })
}

fn describe_deep_sky(index: u32, catalogs: &Catalogs) -> Option<Description> {
    let object = catalogs.deep_sky.get(index as usize)?;
    let magnitude_text = if object.is_magnitude_known() {
        format_magnitude(f64::from(object.magnitude))
    } else {
        "—".to_owned()
    };
    let title = catalogs.deep_sky_title(index);
    let subtitle = std::iter::once(object.kind().label().to_owned())
        .chain(
            catalogs
                .deep_sky_names
                .get(index)
                .into_iter()
                .flat_map(|names| names.designations.iter().cloned()),
        )
        .filter(|part| *part != title)
        .collect::<Vec<_>>()
        .join(" · ");

    Some(Description {
        title,
        subtitle,
        rows: [
            ("Magnitude", magnitude_text),
            (
                "Size",
                if object.major_axis_rad > 0.0 {
                    format!(
                        "{} × {}",
                        format_angle(f64::from(object.major_axis_rad)),
                        format_angle(f64::from(object.minor_axis_rad))
                    )
                } else {
                    "—".to_owned()
                },
            ),
        ]
        .into_iter()
        .collect(),
        maybe_image_credit: crate::image_credits::sprite_credit(object.sprite_layer),
    })
}

fn describe_satellite(
    norad_id: u64,
    scene: &Scene,
    satellites: &[Satellite],
) -> Option<Description> {
    let visible = scene.satellites.iter().find(|visible| {
        satellites
            .get(visible.satellite_index)
            .is_some_and(|satellite| satellite.norad_id == norad_id)
    })?;
    let satellite = satellites.get(visible.satellite_index)?;
    let observation = visible.observation;
    let brightness = if observation.is_sunlit {
        format_magnitude(observation.visual_magnitude)
    } else {
        "In Earth's shadow".to_owned()
    };
    let element_age_hours = (scene.orientation.epoch.unix_seconds()
        - satellite.element_epoch().unix_seconds())
        / SECONDS_PER_HOUR;

    Some(Description {
        title: satellite.name.clone(),
        subtitle: format!("Satellite · NORAD {norad_id}"),
        rows: [
            ("Magnitude", brightness),
            ("Range", format_kilometers(observation.distance_km)),
            (
                "Altitude",
                format_kilometers(observation.altitude_above_earth_km),
            ),
            ("Elements age", format!("{element_age_hours:.0} h")),
        ]
        .into_iter()
        .collect(),
        maybe_image_credit: None,
    })
}

fn position_rows(
    scene: &Scene,
    direction_j2000: glam::DVec3,
    coordinate_format: CoordinateFormat,
) -> Vec<(&'static str, String)> {
    let (azimuth_rad, altitude_rad) =
        azimuth_altitude_rad(scene.projection.apparent_horizontal(direction_j2000));
    let (right_ascension_rad, declination_rad) = right_ascension_declination_rad(direction_j2000);

    vec![
        (
            "Azimuth / Altitude",
            format!(
                "{:.1}° / {:+.1}°",
                azimuth_rad.to_degrees(),
                altitude_rad.to_degrees()
            ),
        ),
        (
            "RA / Dec (J2000)",
            match coordinate_format {
                CoordinateFormat::Sexagesimal => format!(
                    "{} / {}",
                    format_hours(right_ascension_rad),
                    format_signed_degrees(declination_rad)
                ),
                CoordinateFormat::Decimal => format!(
                    "{:.3}° / {:+.3}°",
                    right_ascension_rad.rem_euclid(TAU).to_degrees(),
                    declination_rad.to_degrees()
                ),
            },
        ),
    ]
}

pub fn format_magnitude(magnitude: f64) -> String {
    format!("{magnitude:+.2}").replace('-', "−")
}

pub fn format_angle(angle_rad: f64) -> String {
    let degrees = angle_rad.to_degrees();

    if degrees >= 1.0 {
        format!("{degrees:.2}°")
    } else if degrees * ARCMINUTES_PER_DEGREE >= 1.0 {
        format!("{:.1}′", degrees * ARCMINUTES_PER_DEGREE)
    } else {
        format!("{:.1}″", degrees * ARCSECONDS_PER_DEGREE)
    }
}

fn format_kilometers(distance_km: f64) -> String {
    if distance_km < KM_DISPLAY_LIMIT {
        format!("{} km", group_thousands(distance_km.round() as u64))
    } else {
        format!("{:.3} au", distance_km / KM_PER_AU)
    }
}

fn group_thousands(value: u64) -> String {
    let digits = value.to_string();
    let length = digits.len();

    digits
        .chars()
        .enumerate()
        .flat_map(|(index, digit)| {
            let is_group_start = index > 0 && (length - index).is_multiple_of(3);

            is_group_start
                .then_some('\u{202f}')
                .into_iter()
                .chain([digit])
        })
        .collect()
}

fn format_hours(angle_rad: f64) -> String {
    let total_seconds =
        (angle_rad.rem_euclid(TAU) / TAU * HOURS_PER_TURN * SECONDS_PER_HOUR).round() as u64;

    format!(
        "{:02}h {:02}m {:02}s",
        total_seconds / 3_600 % 24,
        total_seconds / 60 % 60,
        total_seconds % 60
    )
}

fn format_signed_degrees(angle_rad: f64) -> String {
    let total_arcseconds = (angle_rad.to_degrees().abs() * ARCSECONDS_PER_DEGREE).round() as u64;
    let sign = if angle_rad < 0.0 { '−' } else { '+' };

    format!(
        "{sign}{:02}° {:02}′ {:02}″",
        total_arcseconds / 3_600,
        total_arcseconds / 60 % 60,
        total_arcseconds % 60
    )
}

pub fn format_time(epoch: Epoch, time_format: TimeFormat) -> String {
    jiff::Timestamp::from_microsecond((epoch.unix_seconds() * 1e6).round() as i64).map_or_else(
        |_| "—".to_owned(),
        |timestamp| {
            timestamp
                .to_zoned(jiff::tz::TimeZone::system())
                .strftime(match time_format {
                    TimeFormat::TwentyFourHour => "%a %-d %b %Y  %H:%M:%S %Z",
                    TimeFormat::TwelveHour => "%a %-d %b %Y  %-I:%M:%S %p %Z",
                })
                .to_string()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sexagesimal_coordinates() {
        assert_eq!(format_hours(TAU / 4.0), "06h 00m 00s");
        assert_eq!(format_signed_degrees(-0.5_f64.to_radians()), "−00° 30′ 00″");
    }

    #[test]
    fn groups_thousands_with_narrow_spaces() {
        assert_eq!(group_thousands(384_400), "384\u{202f}400");
        assert_eq!(group_thousands(42), "42");
    }
}
