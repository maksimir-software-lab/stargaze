//! A linear compass along the top of the sky view: the heading under the view's center,
//! with ticks and cardinal points sliding past as the view turns.

use gpui::{AnyElement, FontWeight, div, prelude::*, px};

use super::SkyView;
use crate::ui::Theme;

const COMPASS_WIDTH_PX: f32 = 440.0;
const COMPASS_HEIGHT_PX: f32 = 30.0;
const COMPASS_TOP_PX: f32 = 8.0;
/// Degrees shown either side of the current heading.
const HALF_SPAN_DEG: f64 = 60.0;
const MINOR_TICK_DEG: i64 = 5;
const LABEL_STEP_DEG: i64 = 15;
/// Ticks fade out over the outer part of the span.
const EDGE_FADE_START_FRACTION: f64 = 0.55;
const DIRECTION_NAMES: [(i64, &str); 8] = [
    (0, "N"),
    (45, "NE"),
    (90, "E"),
    (135, "SE"),
    (180, "S"),
    (225, "SW"),
    (270, "W"),
    (315, "NW"),
];

fn label_for(degrees: i64) -> Option<(String, bool)> {
    let wrapped = degrees.rem_euclid(360);

    DIRECTION_NAMES
        .iter()
        .find(|(direction_deg, _)| *direction_deg == wrapped)
        .map(|(_, name)| ((*name).to_owned(), true))
        .or_else(|| (wrapped % LABEL_STEP_DEG == 0).then(|| (wrapped.to_string(), false)))
}

impl SkyView {
    pub(super) fn compass(&self, theme: Theme) -> Option<AnyElement> {
        if self.orbit_view.is_active || self.globe.is_open() {
            return None;
        }

        let heading_deg = self.camera.azimuth_rad.to_degrees().rem_euclid(360.0);
        let pixels_per_degree = f64::from(COMPASS_WIDTH_PX) / (2.0 * HALF_SPAN_DEG);
        let first_tick =
            ((heading_deg - HALF_SPAN_DEG) / MINOR_TICK_DEG as f64).ceil() as i64 * MINOR_TICK_DEG;
        let last_tick =
            ((heading_deg + HALF_SPAN_DEG) / MINOR_TICK_DEG as f64).floor() as i64 * MINOR_TICK_DEG;
        let ticks = (first_tick..=last_tick)
            .step_by(MINOR_TICK_DEG as usize)
            .map(|tick_deg| {
                let x_px = (f64::from(COMPASS_WIDTH_PX) / 2.0
                    + (tick_deg as f64 - heading_deg) * pixels_per_degree)
                    as f32;
                let maybe_label = label_for(tick_deg);
                let edge_fraction =
                    ((tick_deg as f64 - heading_deg).abs() / HALF_SPAN_DEG).min(1.0);
                let opacity = 1.0
                    - ((edge_fraction - EDGE_FADE_START_FRACTION)
                        / (1.0 - EDGE_FADE_START_FRACTION))
                        .clamp(0.0, 1.0);
                let is_labelled = maybe_label.is_some();

                div()
                    .absolute()
                    .left(px(x_px - 20.0))
                    .top_0()
                    .w(px(40.0))
                    .h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_end()
                    .gap(px(2.0))
                    .opacity(opacity as f32)
                    .children(maybe_label.map(|(text, is_direction)| {
                        div()
                            .text_size(px(if is_direction { 11.0 } else { 9.5 }))
                            .font_weight(if is_direction {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_direction {
                                theme.primary()
                            } else {
                                theme.faint()
                            })
                            .child(text)
                    }))
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(if is_labelled { 6.0 } else { 3.5 }))
                            .bg(if is_labelled {
                                theme.secondary()
                            } else {
                                theme.faint()
                            }),
                    )
            });

        Some(
            div()
                .absolute()
                .top(px(COMPASS_TOP_PX))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .w(px(COMPASS_WIDTH_PX))
                        .h(px(COMPASS_HEIGHT_PX + 14.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(COMPASS_HEIGHT_PX))
                                .overflow_hidden()
                                .children(ticks),
                        )
                        .child(div().w(px(1.5)).h(px(5.0)).bg(theme.accent()))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.accent())
                                .child(format!("{heading_deg:.0}°")),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_cardinal_points_and_round_degrees() {
        assert_eq!(label_for(0), Some(("N".to_owned(), true)));
        assert_eq!(label_for(-45), Some(("NW".to_owned(), true)));
        assert_eq!(label_for(30), Some(("30".to_owned(), false)));
        assert_eq!(label_for(10), None);
    }
}
