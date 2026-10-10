//! Ground station mode: the natural sky recedes, every active satellite loads, and a
//! panel lists what is overhead. Selecting one shows its live geometry, upcoming passes
//! on a sky plot, its ground track, and its orbit.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use gpui::{
    AnyElement, App, Bounds, Context, ElementId, FontWeight, Hsla, PathBuilder, Pixels,
    SharedString, Window, canvas, div, point, prelude::*, px,
};
use jiff::{Timestamp, tz::TimeZone};
use stargaze_astro::{
    Epoch, SkyOrientation,
    frames::azimuth_altitude_rad,
    ground_station::{
        Pass, footprint_radius_rad, ground_track, orbital_elements, pass_track, predict_passes,
        telemetry,
    },
    satellites::{HorizonFrame, Satellite},
};

use super::SkyView;
use crate::{
    animation::Smoothed,
    coastlines::land_rings,
    satellite_categories::{Category, SatelliteHighlight},
    scene::{HIGHLIGHT_COLOR, Scene, SkyObject},
    settings::TimeFormat,
    ui::{Theme, chip, panel, section_title, switch},
};

const EMPHASIS_RATE_PER_SECOND: f64 = 6.0;
const PANEL_WIDTH_PX: f32 = 320.0;
const PANEL_PADDING_PX: f32 = 14.0;
const CONTENT_WIDTH_PX: f32 = PANEL_WIDTH_PX - 2.0 * PANEL_PADDING_PX;
const PANEL_TOP_PX: f32 = 56.0;
const PANEL_INSET_PX: f32 = 12.0;
const LIST_MAX_HEIGHT_PX: f32 = 420.0;
const MAX_LISTED_SATELLITES: usize = 80;
const SKY_PLOT_SIZE_PX: f32 = 196.0;
const SKY_PLOT_MARGIN_PX: f32 = 14.0;
const SKY_PLOT_RING_ELEVATIONS_DEG: [f64; 3] = [0.0, 30.0, 60.0];
const CIRCLE_SEGMENTS: usize = 72;
const PASS_TRACK_SAMPLES: usize = 64;
const MAP_HEIGHT_PX: f32 = CONTENT_WIDTH_PX / 2.0;
const GROUND_TRACK_SAMPLES: usize = 240;
const GROUND_TRACK_PAST_ORBITS: f64 = 0.5;
const GROUND_TRACK_FUTURE_ORBITS: f64 = 1.0;
const DEFAULT_PERIOD_SECONDS: f64 = 5_400.0;
const PASS_SEARCH_SECONDS: f64 = 2.0 * 86_400.0;
const MAX_LISTED_PASSES: usize = 5;
const MARKER_SIZE_PX: f32 = 7.0;
const KEY_STEPS_PER_RADIAN: f64 = 1e4;
const MICROSECONDS_PER_SECOND: f64 = 1e6;
const SECONDS_PER_HOUR: f64 = 3_600.0;
const PARTS_PER_MILLION: f64 = 1e6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailTab {
    Pass,
    Track,
    Data,
}

impl DetailTab {
    const ALL: [Self; 3] = [Self::Pass, Self::Track, Self::Data];

    fn label(self) -> &'static str {
        match self {
            Self::Pass => "Passes",
            Self::Track => "Ground track",
            Self::Data => "Orbit",
        }
    }
}

/// Whether the full satellite catalog has arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogStatus {
    Ready,
    Loading,
    /// The last download failed; the previous satellites stay in place.
    Unavailable,
}

struct CachedPasses {
    norad_id: u64,
    observer_key: (i64, i64),
    passes: Vec<Pass>,
}

pub struct GroundStation {
    pub is_enabled: bool,
    pub catalog_status: CatalogStatus,
    emphasis: Smoothed,
    maybe_filter: Option<Category>,
    /// Show only the filtered group, hiding every other satellite.
    is_filter_exclusive: bool,
    tab: DetailTab,
    maybe_passes: Option<CachedPasses>,
}

impl GroundStation {
    pub fn new() -> Self {
        Self {
            is_enabled: false,
            catalog_status: CatalogStatus::Ready,
            emphasis: Smoothed::new(0.0, EMPHASIS_RATE_PER_SECOND),
            maybe_filter: None,
            is_filter_exclusive: false,
            tab: DetailTab::Pass,
            maybe_passes: None,
        }
    }

    /// 0 in the normal sky view, 1 in ground station mode.
    pub fn emphasis(&self) -> f64 {
        self.emphasis.value()
    }

    pub fn step(&mut self, seconds: f64) -> bool {
        self.emphasis.step(seconds)
    }

    fn set_enabled(&mut self, is_enabled: bool) {
        self.is_enabled = is_enabled;
        self.emphasis.set_target(f64::from(u8::from(is_enabled)));
        self.maybe_passes = None;
    }
}

fn highlight_color() -> Hsla {
    let [red, green, blue] = HIGHLIGHT_COLOR;

    gpui::rgb(
        (u32::from((red * 255.0) as u8) << 16)
            | (u32::from((green * 255.0) as u8) << 8)
            | u32::from((blue * 255.0) as u8),
    )
    .into()
}

fn observer_key(orientation: &SkyOrientation) -> (i64, i64) {
    (
        (orientation.observer.latitude_rad * KEY_STEPS_PER_RADIAN).round() as i64,
        (orientation.observer.longitude_rad * KEY_STEPS_PER_RADIAN).round() as i64,
    )
}

fn local_time(epoch: Epoch, time_format: TimeFormat, pattern_24: &str, pattern_12: &str) -> String {
    Timestamp::from_microsecond((epoch.unix_seconds() * MICROSECONDS_PER_SECOND).round() as i64)
        .map_or_else(
            |_| "—".to_owned(),
            |timestamp| {
                let zoned = timestamp.to_zoned(TimeZone::system());

                match time_format {
                    TimeFormat::TwentyFourHour => zoned.strftime(pattern_24),
                    TimeFormat::TwelveHour => zoned.strftime(pattern_12),
                }
                .to_string()
            },
        )
}

fn format_duration(seconds: f64) -> String {
    let total_minutes = (seconds.abs() / 60.0).round() as u64;

    if total_minutes >= 60 {
        format!("{}h {:02}m", total_minutes / 60, total_minutes % 60)
    } else {
        format!("{total_minutes} min")
    }
}

fn stroke_polyline(window: &mut Window, points: &[(f32, f32)], width_px: f32, color: Hsla) {
    let Some(((first_x, first_y), rest)) = points.split_first() else {
        return;
    };

    if rest.is_empty() {
        return;
    }

    let mut builder = PathBuilder::stroke(px(width_px));

    builder.move_to(point(px(*first_x), px(*first_y)));

    for (x, y) in rest {
        builder.line_to(point(px(*x), px(*y)));
    }

    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn fill_polygon(window: &mut Window, points: &[(f32, f32)], color: Hsla) {
    let Some(((first_x, first_y), rest)) = points.split_first() else {
        return;
    };
    let mut builder = PathBuilder::fill();

    builder.move_to(point(px(*first_x), px(*first_y)));

    for (x, y) in rest {
        builder.line_to(point(px(*x), px(*y)));
    }

    builder.close();

    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_dot(window: &mut Window, center: (f32, f32), size_px: f32, color: Hsla) {
    let circle: Vec<(f32, f32)> = (0..CIRCLE_SEGMENTS)
        .map(|segment| {
            let angle = TAU * segment as f64 / CIRCLE_SEGMENTS as f64;

            (
                center.0 + size_px / 2.0 * angle.cos() as f32,
                center.1 + size_px / 2.0 * angle.sin() as f32,
            )
        })
        .collect();

    fill_polygon(window, &circle, color);
}

/// Splits a longitude/latitude path where it wraps around the map's edge.
fn unwrapped_runs(points: &[(f64, f64)]) -> Vec<Vec<(f64, f64)>> {
    points
        .iter()
        .fold(Vec::new(), |mut runs: Vec<Vec<(f64, f64)>>, point| {
            let is_wrap = runs
                .last()
                .and_then(|run| run.last())
                .is_some_and(|(last_longitude, _)| (point.0 - last_longitude).abs() > PI);

            match runs.last_mut() {
                Some(run) if !is_wrap => run.push(*point),
                _ => runs.push(vec![*point]),
            }

            runs
        })
}

/// Points at angular distance `radius_rad` around a ground point, as (longitude, latitude).
fn footprint(latitude_rad: f64, longitude_rad: f64, radius_rad: f64) -> Vec<(f64, f64)> {
    (0..=CIRCLE_SEGMENTS)
        .map(|segment| {
            let bearing_rad = TAU * segment as f64 / CIRCLE_SEGMENTS as f64;
            let edge_latitude_rad = (latitude_rad.sin() * radius_rad.cos()
                + latitude_rad.cos() * radius_rad.sin() * bearing_rad.cos())
            .clamp(-1.0, 1.0)
            .asin();
            let edge_longitude_rad = longitude_rad
                + (bearing_rad.sin() * radius_rad.sin() * latitude_rad.cos())
                    .atan2(radius_rad.cos() - latitude_rad.sin() * edge_latitude_rad.sin());

            (
                (edge_longitude_rad + PI).rem_euclid(TAU) - PI,
                edge_latitude_rad,
            )
        })
        .collect()
}

struct SkyPlot {
    track: Vec<(f64, f64)>,
    maybe_position: Option<(f64, f64)>,
    ring_color: Hsla,
    track_color: Hsla,
    marker_color: Hsla,
}

impl SkyPlot {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut App) {
        let center = (
            f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0,
            f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0,
        );
        let radius_px = f32::from(bounds.size.height) / 2.0 - SKY_PLOT_MARGIN_PX;
        let to_screen = |(azimuth_rad, elevation_rad): (f64, f64)| {
            let distance = radius_px * (1.0 - (elevation_rad / FRAC_PI_2) as f32).max(0.0);

            (
                center.0 + distance * azimuth_rad.sin() as f32,
                center.1 - distance * azimuth_rad.cos() as f32,
            )
        };

        for elevation_deg in SKY_PLOT_RING_ELEVATIONS_DEG {
            let ring: Vec<(f32, f32)> = (0..=CIRCLE_SEGMENTS)
                .map(|segment| {
                    to_screen((
                        TAU * segment as f64 / CIRCLE_SEGMENTS as f64,
                        elevation_deg.to_radians(),
                    ))
                })
                .collect();

            stroke_polyline(window, &ring, 1.0, self.ring_color);
        }

        stroke_polyline(
            window,
            &[to_screen((0.0, 0.0)), to_screen((PI, 0.0))],
            1.0,
            self.ring_color,
        );
        stroke_polyline(
            window,
            &[
                to_screen((FRAC_PI_2, 0.0)),
                to_screen((3.0 * FRAC_PI_2, 0.0)),
            ],
            1.0,
            self.ring_color,
        );

        let track: Vec<(f32, f32)> = self.track.iter().copied().map(to_screen).collect();

        stroke_polyline(window, &track, 1.5, self.track_color);

        if let Some(position) = self
            .maybe_position
            .filter(|(_, elevation_rad)| *elevation_rad > 0.0)
        {
            paint_dot(
                window,
                to_screen(position),
                MARKER_SIZE_PX,
                self.marker_color,
            );
        }
    }
}

struct GroundTrackMap {
    track: Vec<(f64, f64)>,
    current_index: usize,
    footprint: Vec<(f64, f64)>,
    observer: (f64, f64),
    maybe_satellite: Option<(f64, f64)>,
    land_color: Hsla,
    past_color: Hsla,
    future_color: Hsla,
    footprint_color: Hsla,
    marker_color: Hsla,
    observer_color: Hsla,
}

impl GroundTrackMap {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut App) {
        let origin = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let to_screen_deg = |(longitude_deg, latitude_deg): (f64, f64)| {
            (
                origin.0 + ((longitude_deg + 180.0) / 360.0) as f32 * size.0,
                origin.1 + ((90.0 - latitude_deg) / 180.0) as f32 * size.1,
            )
        };
        let to_screen_rad = |(longitude_rad, latitude_rad): (f64, f64)| {
            to_screen_deg((longitude_rad.to_degrees(), latitude_rad.to_degrees()))
        };

        for ring in land_rings() {
            let outline: Vec<(f32, f32)> = ring.iter().copied().map(to_screen_deg).collect();

            fill_polygon(window, &outline, self.land_color);
        }

        for run in unwrapped_runs(&self.footprint) {
            let outline: Vec<(f32, f32)> = run.into_iter().map(to_screen_rad).collect();

            stroke_polyline(window, &outline, 1.0, self.footprint_color);
        }

        let (past, future) = self
            .track
            .split_at(self.current_index.min(self.track.len()));

        for (part, color) in [(past, self.past_color), (future, self.future_color)] {
            for run in unwrapped_runs(part) {
                let line: Vec<(f32, f32)> = run.into_iter().map(to_screen_rad).collect();

                stroke_polyline(window, &line, 1.2, color);
            }
        }

        paint_dot(
            window,
            to_screen_rad(self.observer),
            5.0,
            self.observer_color,
        );

        if let Some(position) = self.maybe_satellite {
            paint_dot(
                window,
                to_screen_rad(position),
                MARKER_SIZE_PX,
                self.marker_color,
            );
        }
    }
}

impl SkyView {
    /// The selected group, highlighted in the sky and the orbit view.
    pub(super) fn satellite_highlight(&self) -> SatelliteHighlight<'_> {
        SatelliteHighlight {
            categories: &self.satellite_categories,
            maybe_category: self
                .ground_station
                .maybe_filter
                .filter(|_| self.ground_station.is_enabled),
            is_exclusive: self.ground_station.is_filter_exclusive,
        }
    }

    pub(super) fn toggle_ground_station(&mut self, cx: &mut Context<Self>) {
        let is_enabled = !self.ground_station.is_enabled;

        self.ground_station.set_enabled(is_enabled);
        self.orbit_view.is_active = false;

        if is_enabled {
            for layer in [
                crate::layers::Layer::Satellites,
                crate::layers::Layer::SatelliteTrails,
            ] {
                if !self.layers.is_enabled(layer) {
                    self.toggle_layer(layer, cx);
                }
            }

            self.panels.layers.set_target(0.0);
            self.ground_station.catalog_status = CatalogStatus::Loading;
            Self::reload_satellites(vec!["active".to_owned()], cx);
        } else {
            Self::reload_satellites(self.settings.preferences.satellite_groups.clone(), cx);
        }

        cx.notify();
    }

    /// Keeps the selected satellite's upcoming passes current.
    pub(super) fn update_ground_station(&mut self, scene: &Scene) {
        let Some(SkyObject::Satellite(norad_id)) =
            self.selection.filter(|_| self.ground_station.is_enabled)
        else {
            return;
        };
        let key = observer_key(&scene.orientation);
        let now_seconds = scene.orientation.epoch.unix_seconds();
        let is_current = self
            .ground_station
            .maybe_passes
            .as_ref()
            .is_some_and(|cached| {
                cached.norad_id == norad_id
                    && cached.observer_key == key
                    && cached
                        .passes
                        .first()
                        .is_none_or(|pass| pass.set.unix_seconds() > now_seconds)
            });

        if is_current {
            return;
        }

        let passes = self
            .satellites
            .iter()
            .find(|satellite| satellite.norad_id == norad_id)
            .map(|satellite| {
                predict_passes(
                    satellite,
                    &scene.orientation,
                    PASS_SEARCH_SECONDS,
                    MAX_LISTED_PASSES,
                )
            })
            .unwrap_or_default();

        self.ground_station.maybe_passes = Some(CachedPasses {
            norad_id,
            observer_key: key,
            passes,
        });
    }

    fn overhead_list(&self, scene: &Scene, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let maybe_filter = self.ground_station.maybe_filter;
        let mut overhead: Vec<(&Satellite, f64, f64, bool)> = scene
            .satellites
            .iter()
            .filter_map(|visible| {
                let satellite = self.satellites.get(visible.satellite_index)?;
                let category = self
                    .satellite_categories
                    .get(visible.satellite_index)
                    .copied()
                    .unwrap_or(Category::Other);
                let (azimuth_rad, altitude_rad) = azimuth_altitude_rad(
                    scene
                        .projection
                        .apparent_horizontal(visible.observation.direction_j2000),
                );

                maybe_filter
                    .is_none_or(|filter| category == filter)
                    .then_some((
                        satellite,
                        azimuth_rad,
                        altitude_rad,
                        visible.observation.is_sunlit,
                    ))
            })
            .collect();

        overhead.sort_by(|left, right| right.2.total_cmp(&left.2));

        let count = overhead.len();
        let filter_chips = std::iter::once((None, "All"))
            .chain(
                Category::FILTERS
                    .into_iter()
                    .map(|category| (Some(category), category.label())),
            )
            .map(|(filter, label)| {
                chip(theme, label, filter == maybe_filter)
                    .id(ElementId::Name(SharedString::from(format!(
                        "gs-filter-{label}"
                    ))))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.ground_station.maybe_filter = filter;
                        cx.notify();
                    }))
            });
        let rows = overhead.into_iter().take(MAX_LISTED_SATELLITES).map(
            |(satellite, azimuth_rad, altitude_rad, is_sunlit)| {
                let norad_id = satellite.norad_id;

                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "gs-row-{norad_id}"
                    ))))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover()))
                    .child(div().size(px(6.0)).rounded_full().bg(if is_sunlit {
                        theme.primary()
                    } else {
                        theme.track()
                    }))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_size(px(12.0))
                            .text_color(theme.primary())
                            .child(satellite.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.secondary())
                            .child(format!(
                                "{:>3.0}°  {:>3.0}°",
                                altitude_rad.to_degrees(),
                                azimuth_rad.to_degrees()
                            )),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.select(Some(SkyObject::Satellite(norad_id)), true, cx);
                    }))
            },
        );

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.primary())
                            .child("Overhead"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.secondary())
                            .child(
                                if self.ground_station.catalog_status == CatalogStatus::Loading {
                                    "Loading active satellites…".to_owned()
                                } else if self.ground_station.catalog_status
                                    == CatalogStatus::Unavailable
                                {
                                    format!("{count} above · catalog unavailable, try later")
                                } else {
                                    format!("{count} above the horizon")
                                },
                            ),
                    ),
            )
            .child(div().flex().flex_wrap().gap(px(2.0)).children(filter_chips))
            .children(maybe_filter.map(|filter| {
                div()
                    .id("gs-exclusive")
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().size(px(7.0)).rounded_full().bg(highlight_color()))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(theme.primary())
                                    .child(format!("Only {}", filter.label())),
                            ),
                    )
                    .child(switch(
                        theme,
                        f64::from(u8::from(self.ground_station.is_filter_exclusive)),
                    ))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.ground_station.is_filter_exclusive =
                            !view.ground_station.is_filter_exclusive;
                        cx.notify();
                    }))
            }))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px(px(8.0))
                    .text_size(px(10.0))
                    .text_color(theme.faint())
                    .child("NAME")
                    .child("ELEV   AZIM"),
            )
            .child(
                div()
                    .id("gs-list")
                    .max_h(px(LIST_MAX_HEIGHT_PX))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .into_any_element()
    }

    fn live_figures(theme: Theme, figures: [(&'static str, String); 3]) -> AnyElement {
        div()
            .flex()
            .justify_between()
            .children(figures.into_iter().map(|(label, value)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(section_title(theme, label))
                    .child(
                        div()
                            .text_size(px(17.0))
                            .font_weight(FontWeight::LIGHT)
                            .text_color(theme.primary())
                            .child(value),
                    )
            }))
            .into_any_element()
    }

    fn pass_tab(
        &self,
        satellite: &Satellite,
        scene: &Scene,
        theme: Theme,
        live: (f64, f64),
    ) -> AnyElement {
        let time_format = self.settings.preferences.time_format;
        let passes = self
            .ground_station
            .maybe_passes
            .as_ref()
            .filter(|cached| cached.norad_id == satellite.norad_id)
            .map_or(&[][..], |cached| cached.passes.as_slice());
        let plot = SkyPlot {
            track: passes
                .first()
                .map(|pass| pass_track(satellite, &scene.orientation, pass, PASS_TRACK_SAMPLES))
                .unwrap_or_default(),
            maybe_position: Some(live),
            ring_color: theme.panel_border(),
            track_color: theme.accent(),
            marker_color: theme.knob(),
        };
        let compass = [
            ("N", 0.5, 0.0),
            ("E", 1.0, 0.5),
            ("S", 0.5, 1.0),
            ("W", 0.0, 0.5),
        ]
        .map(|(label, x_fraction, y_fraction)| {
            let inset = SKY_PLOT_MARGIN_PX / 2.0;

            div()
                .absolute()
                .left(px(
                    inset + (SKY_PLOT_SIZE_PX - 2.0 * inset) * x_fraction - 4.0
                ))
                .top(px(
                    inset + (SKY_PLOT_SIZE_PX - 2.0 * inset) * y_fraction - 7.0
                ))
                .text_size(px(9.5))
                .text_color(theme.faint())
                .child(label)
        });
        let now_seconds = scene.orientation.epoch.unix_seconds();
        let pass_rows = passes.iter().map(|pass| {
            let is_under_way = pass.rise.unix_seconds() <= now_seconds;
            let when = if is_under_way {
                format!(
                    "Now, sets in {}",
                    format_duration(pass.set.unix_seconds() - now_seconds)
                )
            } else {
                format!(
                    "{}  {} – {}",
                    local_time(pass.rise, time_format, "%a", "%a"),
                    local_time(pass.rise, time_format, "%H:%M", "%-I:%M%P"),
                    local_time(pass.set, time_format, "%H:%M", "%-I:%M%P"),
                )
            };

            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .py(px(3.0))
                .child(div().size(px(6.0)).rounded_full().bg(if pass.is_visible {
                    theme.accent()
                } else {
                    theme.track()
                }))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(if is_under_way {
                            theme.accent()
                        } else {
                            theme.primary()
                        })
                        .child(when),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.secondary())
                        .child(format!("{:.0}° high", pass.max_elevation_rad.to_degrees())),
                )
        });
        let empty_note = passes.is_empty().then(|| {
            div()
                .text_size(px(11.5))
                .text_color(theme.secondary())
                .child(if live.1 > 0.0 {
                    "Always above your horizon"
                } else {
                    "No passes over you in the next two days"
                })
        });

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div().flex().justify_center().child(
                    div()
                        .relative()
                        .size(px(SKY_PLOT_SIZE_PX))
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, (), window, cx| plot.paint(bounds, window, cx),
                            )
                            .size_full(),
                        )
                        .children(compass),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(section_title(theme, "Next passes"))
                    .children(pass_rows)
                    .children(empty_note),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme.faint())
                    .child("● Visible by eye: sunlit while your sky is dark"),
            )
            .into_any_element()
    }

    fn track_tab(satellite: &Satellite, scene: &Scene, theme: Theme) -> AnyElement {
        let orientation = &scene.orientation;
        let maybe_state = satellite.state_at(orientation.epoch);
        let period_seconds = maybe_state
            .as_ref()
            .and_then(orbital_elements)
            .map_or(DEFAULT_PERIOD_SECONDS, |elements| elements.period_seconds);
        let past_seconds = period_seconds * GROUND_TRACK_PAST_ORBITS;
        let track = ground_track(
            satellite,
            orientation,
            -past_seconds,
            period_seconds * GROUND_TRACK_FUTURE_ORBITS,
            GROUND_TRACK_SAMPLES,
        );
        let current_index = (GROUND_TRACK_SAMPLES as f64 * GROUND_TRACK_PAST_ORBITS
            / (GROUND_TRACK_PAST_ORBITS + GROUND_TRACK_FUTURE_ORBITS))
            .round() as usize;
        let frame = HorizonFrame::new(orientation);
        let maybe_live = maybe_state.as_ref().map(|state| telemetry(state, &frame));
        let map = GroundTrackMap {
            track: track
                .iter()
                .map(|(latitude, longitude)| (*longitude, *latitude))
                .collect(),
            current_index,
            footprint: maybe_live
                .map(|live| {
                    footprint(
                        live.latitude_rad,
                        live.longitude_rad,
                        footprint_radius_rad(live.altitude_km),
                    )
                })
                .unwrap_or_default(),
            observer: (
                orientation.observer.longitude_rad,
                orientation.observer.latitude_rad,
            ),
            maybe_satellite: maybe_live.map(|live| (live.longitude_rad, live.latitude_rad)),
            land_color: theme.track().opacity(0.55),
            past_color: theme.secondary().opacity(0.5),
            future_color: theme.accent(),
            footprint_color: theme.accent().opacity(0.45),
            marker_color: theme.knob(),
            observer_color: theme.secondary(),
        };
        let sub_point = maybe_live.map_or_else(String::new, |live| {
            format!(
                "Over {:.2}°{} {:.2}°{}",
                live.latitude_rad.to_degrees().abs(),
                if live.latitude_rad >= 0.0 { 'N' } else { 'S' },
                live.longitude_rad.to_degrees().abs(),
                if live.longitude_rad >= 0.0 { 'E' } else { 'W' },
            )
        });

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(CONTENT_WIDTH_PX))
                    .h(px(MAP_HEIGHT_PX))
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .bg(theme.hover())
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, (), window, cx| map.paint(bounds, window, cx),
                        )
                        .size_full(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(11.0))
                    .text_color(theme.secondary())
                    .child(sub_point)
                    .child("Next orbit · footprint"),
            )
            .into_any_element()
    }

    fn data_tab(satellite: &Satellite, scene: &Scene, theme: Theme) -> AnyElement {
        let orientation = &scene.orientation;
        let maybe_state = satellite.state_at(orientation.epoch);
        let maybe_live = maybe_state
            .as_ref()
            .map(|state| telemetry(state, &HorizonFrame::new(orientation)));
        let maybe_elements = maybe_state.as_ref().and_then(orbital_elements);
        let element_age_hours = (orientation.epoch.unix_seconds()
            - satellite.element_epoch().unix_seconds())
            / SECONDS_PER_HOUR;
        let rows: Vec<(&'static str, String)> = [
            maybe_live.map(|live| ("Altitude", format!("{:.0} km", live.altitude_km))),
            maybe_live.map(|live| ("Speed", format!("{:.2} km/s", live.speed_km_per_second))),
            maybe_live.map(|live| {
                (
                    "Range rate",
                    format!("{:+.2} km/s", live.range_rate_km_per_second),
                )
            }),
            maybe_live.map(|live| {
                (
                    "Doppler",
                    format!("{:+.1} ppm", live.doppler_shift * PARTS_PER_MILLION),
                )
            }),
            maybe_elements.map(|elements| ("Period", format_duration(elements.period_seconds))),
            maybe_elements.map(|elements| {
                (
                    "Inclination",
                    format!("{:.2}°", elements.inclination_rad.to_degrees()),
                )
            }),
            maybe_elements.map(|elements| {
                (
                    "Apogee / perigee",
                    format!(
                        "{:.0} / {:.0} km",
                        elements.apogee_altitude_km, elements.perigee_altitude_km
                    ),
                )
            }),
            maybe_elements
                .map(|elements| ("Eccentricity", format!("{:.4}", elements.eccentricity))),
            Some(("Elements age", format!("{element_age_hours:.0} h"))),
        ]
        .into_iter()
        .flatten()
        .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .children(rows.into_iter().map(|(label, value)| {
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(12.0))
                    .child(div().text_color(theme.secondary()).child(label))
                    .child(div().text_color(theme.primary()).child(value))
            }))
            .into_any_element()
    }

    fn satellite_detail(
        &self,
        satellite: &Satellite,
        scene: &Scene,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let orientation = &scene.orientation;
        let maybe_live = satellite
            .state_at(orientation.epoch)
            .map(|state| telemetry(&state, &HorizonFrame::new(orientation)));
        let live_position = maybe_live.map_or((0.0, -FRAC_PI_2), |live| {
            (live.azimuth_rad, live.elevation_rad)
        });
        let figures = maybe_live.map_or_else(
            || {
                [
                    ("Azimuth", "—".to_owned()),
                    ("Elevation", "—".to_owned()),
                    ("Range", "—".to_owned()),
                ]
            },
            |live| {
                [
                    ("Azimuth", format!("{:.1}°", live.azimuth_rad.to_degrees())),
                    (
                        "Elevation",
                        format!("{:+.1}°", live.elevation_rad.to_degrees()),
                    ),
                    ("Range", format!("{:.0} km", live.range_km)),
                ]
            },
        );
        let tab = self.ground_station.tab;
        let tabs = DetailTab::ALL.map(|candidate| {
            chip(theme, candidate.label(), candidate == tab)
                .id(ElementId::Name(SharedString::from(format!(
                    "gs-tab-{candidate:?}"
                ))))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.ground_station.tab = candidate;
                    cx.notify();
                }))
        });
        let body = match tab {
            DetailTab::Pass => self.pass_tab(satellite, scene, theme, live_position),
            DetailTab::Track => Self::track_tab(satellite, scene, theme),
            DetailTab::Data => Self::data_tab(satellite, scene, theme),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .id("gs-back")
                    .text_size(px(11.0))
                    .text_color(theme.secondary())
                    .cursor_pointer()
                    .hover(|style| style.text_color(theme.primary()))
                    .child("‹ Overhead")
                    .on_click(cx.listener(|view, _, _, cx| view.select(None, false, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.primary())
                            .child(satellite.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.secondary())
                            .child(format!(
                                "{} · NORAD {}",
                                Category::of(&satellite.name).label(),
                                satellite.norad_id
                            )),
                    ),
            )
            .child(Self::live_figures(theme, figures))
            .child(div().flex().gap(px(2.0)).children(tabs))
            .child(body)
            .into_any_element()
    }

    pub(super) fn ground_station_panel(
        &self,
        scene: &Scene,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let presence = self.ground_station.emphasis();

        if presence <= 1e-3 || !self.ground_station.is_enabled && presence < 0.5 {
            return None;
        }

        let maybe_selected = match self.selection {
            Some(SkyObject::Satellite(norad_id)) => self
                .satellites
                .iter()
                .find(|satellite| satellite.norad_id == norad_id),
            _ => None,
        };
        let content = match maybe_selected {
            Some(satellite) => self.satellite_detail(satellite, scene, theme, cx),
            None => self.overhead_list(scene, theme, cx),
        };

        Some(
            panel(theme, presence)
                .id("ground-station-panel")
                .occlude()
                .absolute()
                .right(px(PANEL_INSET_PX))
                .top(px(PANEL_TOP_PX))
                .w(px(PANEL_WIDTH_PX))
                .p(px(PANEL_PADDING_PX))
                .child(content)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_paths_at_the_map_edge() {
        let runs = unwrapped_runs(&[(3.0, 0.0), (3.1, 0.1), (-3.1, 0.2), (-3.0, 0.3)]);

        assert_eq!(runs.len(), 2);
    }

    #[test]
    fn footprints_surround_their_center() {
        let circle = footprint(0.5, 0.2, 0.3);

        assert_eq!(circle.len(), CIRCLE_SEGMENTS + 1);
        assert!(circle.iter().all(|(longitude, latitude)| {
            let distance = (latitude.sin() * 0.5_f64.sin()
                + latitude.cos() * 0.5_f64.cos() * (longitude - 0.2).cos())
            .acos();

            (distance - 0.3).abs() < 1e-9
        }));
    }
}
