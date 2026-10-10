//! Chrome around the globe drawn by the renderer: title, readout and actions.

use glam::DVec2;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::{SkyView, onboarding::quiet_button};
use crate::{
    globe::{GeoPoint, GlobeLayout},
    places::{PlaceIndex, record_point},
    scene::Scene,
    ui::Theme,
};

const MARKER_LABEL_WIDTH_PX: f32 = 320.0;
/// How far above the marker's center the label's top sits.
const MARKER_LABEL_OFFSET_PX: f32 = 40.0;
const MIN_PLACE_LABELS: f64 = 10.0;
const MAX_PLACE_LABELS: usize = 45;
const PLACE_LABELS_PER_ZOOM: f64 = 6.0;
const MAX_LABEL_CANDIDATES: usize = 8_000;
const LABEL_CLEARANCE_X_PX: f64 = 84.0;
const LABEL_CLEARANCE_Y_PX: f64 = 20.0;
const LABEL_EDGE_MARGIN_PX: f64 = 24.0;
/// Labels stay clear of the title above the globe and the readout below it.
const LABEL_TOP_CLEARANCE_PX: f64 = 112.0;
const LABEL_BOTTOM_CLEARANCE_PX: f64 = 80.0;
const LABEL_DOT_PX: f32 = 4.0;
const MAJOR_CITY_POPULATION: u32 = 1_000_000;
const TOWN_POPULATION: u32 = 50_000;
const BOUNDS_SAMPLES_PER_EDGE: usize = 4;
/// Place names appear only once the view is this close to the ground.
const MAX_LABELLED_SPAN_KM: f64 = 1_500.0;
const EARTH_RADIUS_KM: f64 = 6_371.0;

impl SkyView {
    /// Latitude and longitude bounds of the visible part of the globe, when it fills the view.
    pub(super) fn visible_globe_bounds(
        &self,
        layout: GlobeLayout,
    ) -> Option<((f64, f64), (f64, f64))> {
        let width_px = self.viewport.width_px;
        let height_px = self.viewport.height_px;
        let samples: Option<Vec<GeoPoint>> = (0..=BOUNDS_SAMPLES_PER_EDGE)
            .flat_map(|step| {
                let fraction = step as f64 / BOUNDS_SAMPLES_PER_EDGE as f64;

                [
                    DVec2::new(fraction * width_px, 0.0),
                    DVec2::new(fraction * width_px, height_px),
                    DVec2::new(0.0, fraction * height_px),
                    DVec2::new(width_px, fraction * height_px),
                ]
            })
            .map(|point| self.globe.point_at(layout, point))
            .collect();
        let degrees: Vec<(f64, f64)> = samples?
            .into_iter()
            .map(|point| {
                (
                    point.latitude_rad.to_degrees(),
                    point.longitude_rad.to_degrees(),
                )
            })
            .collect();
        let (south_deg, north_deg) = degrees
            .iter()
            .fold((f64::MAX, f64::MIN), |(low, high), (latitude_deg, _)| {
                (low.min(*latitude_deg), high.max(*latitude_deg))
            });
        let (west_deg, east_deg) = degrees
            .iter()
            .fold((f64::MAX, f64::MIN), |(low, high), (_, longitude_deg)| {
                (low.min(*longitude_deg), high.max(*longitude_deg))
            });

        (east_deg - west_deg < 180.0).then_some(((south_deg, west_deg), (north_deg, east_deg)))
    }

    /// Town and city names on the globe, largest first, spaced so they never overlap.
    fn place_labels(&self, theme: Theme, layout: GlobeLayout) -> Vec<AnyElement> {
        let visible_span_km = self.viewport.height_px / layout.radius.max(1.0) * EARTH_RADIUS_KM;
        let Some(index) = PlaceIndex::loaded().filter(|_| visible_span_km < MAX_LABELLED_SPAN_KM)
        else {
            return Vec::new();
        };
        let label_limit = (self.globe.zoom() * PLACE_LABELS_PER_ZOOM)
            .clamp(MIN_PLACE_LABELS, MAX_PLACE_LABELS as f64) as usize;
        let is_on_screen = |point: DVec2| {
            (LABEL_EDGE_MARGIN_PX..self.viewport.width_px - LABEL_EDGE_MARGIN_PX).contains(&point.x)
                && (LABEL_TOP_CLEARANCE_PX..self.viewport.height_px - LABEL_BOTTOM_CLEARANCE_PX)
                    .contains(&point.y)
        };
        let accepted = index
            .candidates(self.visible_globe_bounds(layout))
            .take(MAX_LABEL_CANDIDATES)
            .filter_map(|record| {
                self.globe
                    .screen_position(layout, record_point(record))
                    .filter(|point| is_on_screen(*point))
                    .map(|point| (point, record))
            })
            .fold(
                Vec::new(),
                |mut accepted: Vec<(DVec2, _)>, (point, record)| {
                    let is_clear = accepted.iter().all(|(other, _)| {
                        (other.x - point.x).abs() > LABEL_CLEARANCE_X_PX
                            || (other.y - point.y).abs() > LABEL_CLEARANCE_Y_PX
                    });

                    if is_clear && accepted.len() < label_limit {
                        accepted.push((point, record));
                    }

                    accepted
                },
            );

        accepted
            .into_iter()
            .map(|(point, record)| {
                let (text_size_px, color) = if record.population >= MAJOR_CITY_POPULATION {
                    (12.0, theme.primary())
                } else if record.population >= TOWN_POPULATION {
                    (11.0, theme.secondary())
                } else {
                    (10.5, theme.faint())
                };

                div()
                    .absolute()
                    .left(px(point.x as f32 - LABEL_DOT_PX / 2.0))
                    .top(px(point.y as f32 - LABEL_DOT_PX / 2.0))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(div().size(px(LABEL_DOT_PX)).rounded_full().bg(color))
                    .child(
                        div()
                            .text_size(px(text_size_px))
                            .text_color(color)
                            .child(index.place_name(record).to_owned()),
                    )
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn location_overlay(
        &self,
        _scene: &Scene,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let presence = self.globe.openness();

        if presence <= 1e-3 {
            return None;
        }

        let layout = self
            .globe
            .layout(self.viewport.width_px, self.viewport.height_px);
        let current = GeoPoint {
            latitude_rad: self.observer_latitude.target(),
            longitude_rad: self.observer_longitude.target(),
        };
        let top_px = (layout.center.y - layout.radius - 48.0).max(44.0) as f32;
        let marker_label = self.globe.screen_position(layout, current).map(|point| {
            div()
                .absolute()
                .left(px(point.x as f32 - MARKER_LABEL_WIDTH_PX / 2.0))
                .top(px(point.y as f32 - MARKER_LABEL_OFFSET_PX))
                .w(px(MARKER_LABEL_WIDTH_PX))
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(999.0))
                        .bg(theme.panel())
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.primary())
                        .child(self.location_name.clone()),
                )
        });

        Some(
            div()
                .absolute()
                .size_full()
                .opacity(presence as f32)
                .children(self.place_labels(theme, layout))
                .children(marker_label)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(top_px))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .text_size(px(17.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.primary())
                                .child("Where are you observing from?"),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(28.0))
                        .flex()
                        .justify_center()
                        .child(
                            quiet_button(theme, "Done")
                                .id("location-done")
                                .occlude()
                                .bg(theme.panel())
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.toggle_location_picker(cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}
