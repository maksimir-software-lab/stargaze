//! Date and time: scrubbable clock, playback, and an observing window with a twilight
//! timeline for planning a night.

use glam::DVec2;
use gpui::{
    AnyElement, Context, ElementId, FontWeight, Hsla, MouseButton, MouseDownEvent, ScrollDelta,
    ScrollWheelEvent, SharedString, div, prelude::*, px, svg,
};
use jiff::{Span, Timestamp, Zoned, tz::TimeZone};
use stargaze_astro::{
    Epoch, Observer,
    twilight::{night_around, sun_altitude_rad},
};

use super::SkyView;
use crate::{
    settings::TimeFormat,
    ui::{Icon, Theme, entrance_offset_px, mix, panel, section_title},
};

const PANEL_WIDTH_PX: f32 = 320.0;
const PANEL_PADDING_PX: f32 = 16.0;
const PANEL_BOTTOM_PX: f32 = 64.0;
const PANEL_INSET_PX: f32 = 16.0;
const TRACK_WIDTH_PX: f32 = PANEL_WIDTH_PX - 2.0 * PANEL_PADDING_PX;
const TRACK_LEFT_PX: f64 = (PANEL_INSET_PX + PANEL_PADDING_PX) as f64;
const TRACK_HEIGHT_PX: f32 = 26.0;
const PLAYHEAD_WIDTH_PX: f32 = 2.0;
const SHADING_SAMPLES: usize = 96;
const CONTROL_BUTTON_PX: f32 = 32.0;
const CONTROL_ICON_PX: f32 = 15.0;
const SEGMENT_DRAG_STEP_PX: f64 = 10.0;
const SEGMENT_SCROLL_STEP_PX: f64 = 22.0;
const MICROSECONDS_PER_SECOND: f64 = 1e6;
const SECONDS_PER_HOUR: f64 = 3_600.0;
const WINDOW_MINUTE_STEP: i64 = 5;
const MIN_WINDOW_SECONDS: f64 = 1_800.0;
const MAX_WINDOW_SECONDS: f64 = 86_400.0;
const FALLBACK_WINDOW_SECONDS: f64 = 8.0 * SECONDS_PER_HOUR;
/// The window opens at civil dusk, when the brightest stars and planets show.
const DUSK_SUN_ALTITUDE_DEG: f64 = -6.0;
const ASTRONOMICAL_NIGHT_SUN_ALTITUDE_DEG: f64 = -18.0;
const LIVE_TOLERANCE_SECONDS: f64 = 1.5;
const MAX_TICK_LABELS: usize = 5;
const TICK_LABEL_WIDTH_PX: f32 = 40.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeUnit {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Second,
}

impl TimeUnit {
    fn span(self, steps: i64) -> Span {
        match self {
            Self::Year => Span::new().years(steps),
            Self::Month => Span::new().months(steps),
            Self::Day => Span::new().days(steps),
            Self::Hour => Span::new().hours(steps),
            Self::Minute => Span::new().minutes(steps),
            Self::Second => Span::new().seconds(steps),
        }
    }
}

/// What a scrubbable number changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SegmentTarget {
    Clock(TimeUnit),
    WindowStart(TimeUnit),
    WindowEnd(TimeUnit),
}

impl SegmentTarget {
    fn id(self) -> SharedString {
        SharedString::from(format!("segment-{self:?}"))
    }

    /// Window edges move in coarser minute steps than the clock.
    fn steps(self, count: i64) -> (TimeUnit, i64) {
        match self {
            Self::WindowStart(TimeUnit::Minute) | Self::WindowEnd(TimeUnit::Minute) => {
                (TimeUnit::Minute, count * WINDOW_MINUTE_STEP)
            }
            Self::Clock(unit) | Self::WindowStart(unit) | Self::WindowEnd(unit) => (unit, count),
        }
    }
}

/// A stretch of time to plan in, with how dark the sky is across it.
#[derive(Clone, Debug)]
pub struct ObservingWindow {
    start: Epoch,
    end: Epoch,
    /// 0 in daylight to 1 in astronomical night, evenly sampled from start to end.
    darkness: Vec<f32>,
    /// Follows tonight's dusk and dawn until the user edits it.
    is_tonight: bool,
    observer_key: (i64, i64),
}

impl ObservingWindow {
    fn duration_seconds(&self) -> f64 {
        self.end.unix_seconds() - self.start.unix_seconds()
    }

    fn fraction_of(&self, epoch: Epoch) -> f64 {
        (epoch.unix_seconds() - self.start.unix_seconds()) / self.duration_seconds().max(1.0)
    }

    fn epoch_at(&self, fraction: f64) -> Epoch {
        self.start
            .offset_by_seconds(fraction.clamp(0.0, 1.0) * self.duration_seconds())
    }
}

fn observer_key(observer: Observer) -> (i64, i64) {
    const KEY_STEPS_PER_RADIAN: f64 = 1e4;

    (
        (observer.latitude_rad * KEY_STEPS_PER_RADIAN).round() as i64,
        (observer.longitude_rad * KEY_STEPS_PER_RADIAN).round() as i64,
    )
}

fn darkness_samples(start: Epoch, end: Epoch, observer: Observer) -> Vec<f32> {
    let duration_seconds = end.unix_seconds() - start.unix_seconds();

    (0..SHADING_SAMPLES)
        .map(|sample| {
            let fraction = (sample as f64 + 0.5) / SHADING_SAMPLES as f64;
            let altitude_deg = sun_altitude_rad(
                start.offset_by_seconds(fraction * duration_seconds),
                observer,
            )
            .to_degrees();

            (altitude_deg / ASTRONOMICAL_NIGHT_SUN_ALTITUDE_DEG).clamp(0.0, 1.0) as f32
        })
        .collect()
}

fn window(start: Epoch, end: Epoch, observer: Observer, is_tonight: bool) -> ObservingWindow {
    ObservingWindow {
        start,
        end,
        darkness: darkness_samples(start, end, observer),
        is_tonight,
        observer_key: observer_key(observer),
    }
}

fn tonight(epoch: Epoch, observer: Observer) -> ObservingWindow {
    let (start, end) = night_around(epoch, observer, DUSK_SUN_ALTITUDE_DEG.to_radians())
        .map_or_else(
            || (epoch, epoch.offset_by_seconds(FALLBACK_WINDOW_SECONDS)),
            |(dusk, dawn)| {
                let length_seconds =
                    (dawn.unix_seconds() - dusk.unix_seconds()).min(MAX_WINDOW_SECONDS);

                (dusk, dusk.offset_by_seconds(length_seconds))
            },
        );

    window(start, end, observer, true)
}

/// Pointer state for the time controls, including drags that leave the panel.
pub struct TimeControls {
    segment_drag: Option<(SegmentTarget, f64)>,
    scroll_remainder_px: f64,
    pending_steps: Vec<(SegmentTarget, i64)>,
    is_scrubbing: bool,
    maybe_pending_scrub_fraction: Option<f64>,
    maybe_window: Option<ObservingWindow>,
}

impl TimeControls {
    pub fn new() -> Self {
        Self {
            segment_drag: None,
            scroll_remainder_px: 0.0,
            pending_steps: Vec::new(),
            is_scrubbing: false,
            maybe_pending_scrub_fraction: None,
            maybe_window: None,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.segment_drag.is_some() || self.is_scrubbing
    }

    /// Returns whether the event belonged to the time controls.
    pub fn on_mouse_move(&mut self, point: DVec2, pressed_button: Option<MouseButton>) -> bool {
        if pressed_button != Some(MouseButton::Left) {
            return false;
        }

        if self.is_scrubbing {
            self.maybe_pending_scrub_fraction = Some(track_fraction(point.x));
            return true;
        }

        if let Some((target, last_y)) = self.segment_drag {
            let steps = ((last_y - point.y) / SEGMENT_DRAG_STEP_PX).trunc();

            if steps != 0.0 {
                self.pending_steps.push((target, steps as i64));
                self.segment_drag = Some((target, last_y - steps * SEGMENT_DRAG_STEP_PX));
            }

            return true;
        }

        false
    }

    /// Returns whether a drag ended.
    pub fn on_mouse_up(&mut self) -> bool {
        let was_dragging = self.is_dragging();

        self.segment_drag = None;
        self.is_scrubbing = false;

        was_dragging
    }
}

fn track_fraction(pointer_x: f64) -> f64 {
    ((pointer_x - TRACK_LEFT_PX) / f64::from(TRACK_WIDTH_PX)).clamp(0.0, 1.0)
}

pub fn format_rate(rate: f64) -> String {
    let magnitude = rate.abs();
    let sign = if rate < 0.0 { "−" } else { "" };
    let text = [
        (2_592_000.0, "30 d/s"),
        (604_800.0, "1 wk/s"),
        (86_400.0, "1 d/s"),
        (3_600.0, "1 h/s"),
        (600.0, "10 min/s"),
        (60.0, "1 min/s"),
        (10.0, "10×"),
        (1.0, "1×"),
    ]
    .iter()
    .find(|(step, _)| magnitude >= *step)
    .map_or("1×", |(_, text)| *text);

    format!("{sign}{text}")
}

fn zoned(epoch: Epoch) -> Option<Zoned> {
    Timestamp::from_microsecond((epoch.unix_seconds() * MICROSECONDS_PER_SECOND).round() as i64)
        .ok()
        .map(|timestamp| timestamp.to_zoned(TimeZone::system()))
}

/// Seconds between `epoch` and the same wall-clock moment moved by `steps` of `unit`.
fn calendar_offset_seconds(epoch: Epoch, unit: TimeUnit, steps: i64) -> Option<f64> {
    let current = zoned(epoch)?;
    let moved = current.checked_add(unit.span(steps)).ok()?;
    let difference_us = moved.timestamp().as_microsecond() - current.timestamp().as_microsecond();

    Some(difference_us as f64 / MICROSECONDS_PER_SECOND)
}

fn clock_text(epoch: Epoch, time_format: TimeFormat) -> Option<(String, String, String)> {
    let local = zoned(epoch)?;
    let hour = match time_format {
        TimeFormat::TwentyFourHour => local.strftime("%H").to_string(),
        TimeFormat::TwelveHour => local.strftime("%-I").to_string(),
    };

    Some((
        hour,
        local.strftime("%M").to_string(),
        local.strftime("%S").to_string(),
    ))
}

fn short_time(epoch: Epoch, time_format: TimeFormat) -> String {
    zoned(epoch).map_or_else(
        || "—".to_owned(),
        |local| {
            match time_format {
                TimeFormat::TwentyFourHour => local.strftime("%H:%M"),
                TimeFormat::TwelveHour => local.strftime("%-I:%M%P"),
            }
            .to_string()
        },
    )
}

/// Whole hours inside the window, thinned to a few evenly spread labels.
fn tick_hours(window: &ObservingWindow) -> Vec<(f64, Epoch)> {
    let first_hour = (window.start.unix_seconds() / SECONDS_PER_HOUR).ceil() * SECONDS_PER_HOUR;
    let hour_count =
        ((window.end.unix_seconds() - first_hour) / SECONDS_PER_HOUR).floor() as usize + 1;
    let stride = hour_count.div_ceil(MAX_TICK_LABELS).max(1);

    (0..hour_count)
        .step_by(stride)
        .map(|hour| Epoch::from_unix_seconds(first_hour + hour as f64 * SECONDS_PER_HOUR))
        .map(|epoch| (window.fraction_of(epoch), epoch))
        .filter(|(fraction, _)| (0.04..=0.96).contains(fraction))
        .collect()
}

impl SkyView {
    fn is_live(&self) -> bool {
        !self.clock.is_paused()
            && self.clock.rate_setting() == 1.0
            && (self.clock.now().unix_seconds() - Epoch::now().unix_seconds()).abs()
                < LIVE_TOLERANCE_SECONDS
    }

    fn set_clock_to(&mut self, epoch: Epoch) {
        self.time_offset = None;
        self.clock
            .offset_by_seconds(epoch.unix_seconds() - self.clock.now().unix_seconds());
    }

    fn move_window_edge(&mut self, target: SegmentTarget, count: i64) {
        let observer = self.observer();
        let Some(current) = self.time_controls.maybe_window.as_ref() else {
            return;
        };
        let (unit, steps) = target.steps(count);
        let (start, end) = match target {
            SegmentTarget::WindowStart(_) => (
                calendar_offset_seconds(current.start, unit, steps)
                    .map_or(current.start, |seconds| {
                        current.start.offset_by_seconds(seconds)
                    }),
                current.end,
            ),
            SegmentTarget::WindowEnd(_) => (
                current.start,
                calendar_offset_seconds(current.end, unit, steps).map_or(current.end, |seconds| {
                    current.end.offset_by_seconds(seconds)
                }),
            ),
            SegmentTarget::Clock(_) => return,
        };
        let duration_seconds = end.unix_seconds() - start.unix_seconds();

        if (MIN_WINDOW_SECONDS..=MAX_WINDOW_SECONDS).contains(&duration_seconds) {
            self.time_controls.maybe_window = Some(window(start, end, observer, false));
        }
    }

    /// Applies queued field changes and timeline scrubs, and keeps tonight's window current.
    pub(super) fn step_time_controls(&mut self, _frame_seconds: f64) -> bool {
        let steps = std::mem::take(&mut self.time_controls.pending_steps);

        for (target, count) in steps {
            match target {
                SegmentTarget::Clock(unit) => {
                    if let Some(seconds) = calendar_offset_seconds(self.clock.now(), unit, count) {
                        self.jump_clock(seconds);
                    }
                }
                SegmentTarget::WindowStart(_) | SegmentTarget::WindowEnd(_) => {
                    self.move_window_edge(target, count);
                }
            }
        }

        let observer = self.observer();
        let epoch = self.clock.now();
        let is_window_stale = self
            .time_controls
            .maybe_window
            .as_ref()
            .is_none_or(|current| {
                current.is_tonight
                    && (current.observer_key != observer_key(observer)
                        || epoch.unix_seconds() > current.end.unix_seconds())
            });

        if is_window_stale && self.panels.time.target() > 0.5 {
            self.time_controls.maybe_window = Some(tonight(epoch, observer));
        }

        if let Some(fraction) = self.time_controls.maybe_pending_scrub_fraction.take()
            && let Some(target) = self
                .time_controls
                .maybe_window
                .as_ref()
                .map(|current| current.epoch_at(fraction))
        {
            self.set_clock_to(target);
        }

        self.time_controls.is_scrubbing
    }

    fn reset_window(&mut self, cx: &mut Context<Self>) {
        self.time_controls.maybe_window = Some(tonight(self.clock.now(), self.observer()));
        cx.notify();
    }

    fn segment(
        &self,
        theme: Theme,
        target: SegmentTarget,
        text: String,
        color: Hsla,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let is_active = self
            .time_controls
            .segment_drag
            .is_some_and(|(dragged, _)| dragged == target);

        div()
            .id(target.id())
            .px(px(2.0))
            .rounded(px(5.0))
            .cursor_ns_resize()
            .text_color(if is_active { theme.accent() } else { color })
            .bg(if is_active {
                theme.accent_soft()
            } else {
                gpui::transparent_black()
            })
            .hover(|style| style.bg(theme.hover()))
            .child(text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    view.time_controls.segment_drag =
                        Some((target, f64::from(f32::from(event.position.y))));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(move |view, event: &ScrollWheelEvent, _, cx| {
                let delta_px = match event.delta {
                    ScrollDelta::Pixels(delta) => f64::from(f32::from(delta.y)),
                    ScrollDelta::Lines(delta) => f64::from(delta.y) * SEGMENT_SCROLL_STEP_PX,
                };
                let total_px = view.time_controls.scroll_remainder_px + delta_px;
                let steps = (total_px / SEGMENT_SCROLL_STEP_PX).trunc();

                view.time_controls.scroll_remainder_px = total_px - steps * SEGMENT_SCROLL_STEP_PX;

                if steps != 0.0 {
                    view.time_controls
                        .pending_steps
                        .push((target, steps as i64));
                }

                cx.stop_propagation();
                cx.notify();
            }))
    }

    fn control_button(
        theme: Theme,
        id: &'static str,
        icon: Icon,
        is_prominent: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .size(px(CONTROL_BUTTON_PX))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .bg(if is_prominent {
                theme.accent_soft()
            } else {
                gpui::transparent_black()
            })
            .hover(|style| style.bg(theme.hover()))
            .child(
                svg()
                    .path(icon.path())
                    .size(px(CONTROL_ICON_PX))
                    .text_color(if is_prominent {
                        theme.accent()
                    } else {
                        theme.secondary()
                    }),
            )
    }

    fn now_button(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.is_live() {
            return div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(4.0))
                .text_size(px(11.5))
                .text_color(theme.secondary())
                .child(div().size(px(6.0)).rounded_full().bg(theme.accent()))
                .child("Live")
                .into_any_element();
        }

        div()
            .id("time-now")
            .px(px(12.0))
            .py(px(4.0))
            .rounded_full()
            .cursor_pointer()
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.accent())
            .bg(theme.accent_soft())
            .hover(|style| style.bg(theme.hover()))
            .child("Now")
            .on_click(cx.listener(|view, _, _, cx| view.reset_time(cx)))
            .into_any_element()
    }

    fn clock_header(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let epoch = self.display_epoch();
        let time_format = self.settings.preferences.time_format;
        let (hour, minute, second) = clock_text(epoch, time_format)?;
        let local = zoned(epoch)?;
        let meridiem =
            (time_format == TimeFormat::TwelveHour).then(|| local.strftime("%p").to_string());

        Some(
            div()
                .flex()
                .items_start()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .font_weight(FontWeight::LIGHT)
                                .text_size(px(34.0))
                                .child(self.segment(
                                    theme,
                                    SegmentTarget::Clock(TimeUnit::Hour),
                                    hour,
                                    theme.primary(),
                                    cx,
                                ))
                                .child(div().text_color(theme.faint()).child(":"))
                                .child(self.segment(
                                    theme,
                                    SegmentTarget::Clock(TimeUnit::Minute),
                                    minute,
                                    theme.primary(),
                                    cx,
                                ))
                                .child(
                                    self.segment(
                                        theme,
                                        SegmentTarget::Clock(TimeUnit::Second),
                                        second,
                                        theme.faint(),
                                        cx,
                                    )
                                    .ml(px(2.0))
                                    .text_size(px(15.0)),
                                )
                                .children(meridiem.map(|text| {
                                    div()
                                        .ml(px(4.0))
                                        .text_size(px(13.0))
                                        .text_color(theme.secondary())
                                        .child(text)
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .text_size(px(12.5))
                                .text_color(theme.secondary())
                                .child(div().mr(px(3.0)).child(local.strftime("%a").to_string()))
                                .child(self.segment(
                                    theme,
                                    SegmentTarget::Clock(TimeUnit::Day),
                                    local.strftime("%-d").to_string(),
                                    theme.secondary(),
                                    cx,
                                ))
                                .child(self.segment(
                                    theme,
                                    SegmentTarget::Clock(TimeUnit::Month),
                                    local.strftime("%b").to_string(),
                                    theme.secondary(),
                                    cx,
                                ))
                                .child(self.segment(
                                    theme,
                                    SegmentTarget::Clock(TimeUnit::Year),
                                    local.strftime("%Y").to_string(),
                                    theme.secondary(),
                                    cx,
                                ))
                                .child(
                                    div()
                                        .ml(px(4.0))
                                        .text_color(theme.faint())
                                        .child(local.strftime("%Z").to_string()),
                                ),
                        ),
                )
                .child(div().pt(px(8.0)).child(self.now_button(theme, cx)))
                .into_any_element(),
        )
    }

    fn playback_row(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let is_paused = self.clock.is_paused();
        let rate_text = if is_paused {
            "Paused".to_owned()
        } else if self.clock.rate_setting() == 1.0 {
            "Real time".to_owned()
        } else {
            format_rate(self.clock.rate_setting())
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        Self::control_button(theme, "time-slower", Icon::Slower, false).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.clock.slower();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        Self::control_button(
                            theme,
                            "time-pause",
                            if is_paused { Icon::Play } else { Icon::Pause },
                            true,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.clock.toggle_pause();
                            cx.notify();
                        })),
                    )
                    .child(
                        Self::control_button(theme, "time-faster", Icon::Faster, false).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.clock.faster();
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.secondary())
                    .child(rate_text),
            )
            .into_any_element()
    }

    fn timeline(
        &self,
        theme: Theme,
        current: &ObservingWindow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let time_format = self.settings.preferences.time_format;
        let day_color = theme.track().opacity(0.6);
        let night_color = theme.accent().opacity(0.42);
        let playhead_fraction = current.fraction_of(self.display_epoch());
        let is_playhead_inside = (0.0..=1.0).contains(&playhead_fraction);
        let playhead_left_px =
            playhead_fraction.clamp(0.0, 1.0) as f32 * TRACK_WIDTH_PX - PLAYHEAD_WIDTH_PX / 2.0;
        let shading = current
            .darkness
            .iter()
            .enumerate()
            .map(|(index, darkness)| {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "shade-{index}"
                    ))))
                    .flex_1()
                    .h_full()
                    .bg(mix(day_color, night_color, *darkness))
            });
        let ticks = tick_hours(current).into_iter().map(|(fraction, epoch)| {
            div()
                .absolute()
                .left(px(
                    fraction as f32 * TRACK_WIDTH_PX - TICK_LABEL_WIDTH_PX / 2.0
                ))
                .w(px(TICK_LABEL_WIDTH_PX))
                .flex()
                .justify_center()
                .child(short_time(epoch, time_format))
        });

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .id("time-track")
                    .relative()
                    .w(px(TRACK_WIDTH_PX))
                    .h(px(TRACK_HEIGHT_PX))
                    .rounded(px(7.0))
                    .overflow_hidden()
                    .cursor_ew_resize()
                    .flex()
                    .children(shading)
                    .children(is_playhead_inside.then(|| {
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(playhead_left_px))
                            .w(px(PLAYHEAD_WIDTH_PX))
                            .bg(theme.knob())
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, event: &MouseDownEvent, _, cx| {
                            view.time_controls.is_scrubbing = true;
                            view.time_controls.maybe_pending_scrub_fraction =
                                Some(track_fraction(f64::from(f32::from(event.position.x))));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w(px(TRACK_WIDTH_PX))
                    .h(px(12.0))
                    .text_size(px(10.0))
                    .text_color(theme.faint())
                    .children(ticks),
            )
            .into_any_element()
    }

    fn window_section(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let current = self.time_controls.maybe_window.as_ref()?;
        let time_format = self.settings.preferences.time_format;
        let edge = |target_for: fn(TimeUnit) -> SegmentTarget,
                    epoch: Epoch,
                    cx: &mut Context<Self>| {
            let (hour, minute, _) = clock_text(epoch, time_format).unwrap_or_default();

            div()
                .flex()
                .items_baseline()
                .child(self.segment(theme, target_for(TimeUnit::Hour), hour, theme.primary(), cx))
                .child(div().text_color(theme.faint()).child(":"))
                .child(self.segment(
                    theme,
                    target_for(TimeUnit::Minute),
                    minute,
                    theme.primary(),
                    cx,
                ))
        };

        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(section_title(
                                    theme,
                                    if current.is_tonight {
                                        "Tonight"
                                    } else {
                                        "Observing window"
                                    },
                                ))
                                .children((!current.is_tonight).then(|| {
                                    div()
                                        .id("time-window-reset")
                                        .text_size(px(10.5))
                                        .text_color(theme.accent())
                                        .cursor_pointer()
                                        .hover(|style| style.text_color(theme.primary()))
                                        .child("Reset")
                                        .on_click(
                                            cx.listener(|view, _, _, cx| view.reset_window(cx)),
                                        )
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(4.0))
                                .text_size(px(12.5))
                                .child(edge(SegmentTarget::WindowStart, current.start, cx))
                                .child(div().text_color(theme.faint()).child("–"))
                                .child(edge(SegmentTarget::WindowEnd, current.end, cx)),
                        ),
                )
                .child(self.timeline(theme, current, cx))
                .into_any_element(),
        )
    }

    pub(super) fn time_panel(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let presence = self.panels.time.value();

        if presence <= 1e-3 {
            return None;
        }

        Some(
            panel(theme, presence)
                .id("time-panel")
                .occlude()
                .absolute()
                .left(px(PANEL_INSET_PX))
                .bottom(px(PANEL_BOTTOM_PX - entrance_offset_px(presence)))
                .w(px(PANEL_WIDTH_PX))
                .p(px(PANEL_PADDING_PX))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .children(self.clock_header(theme, cx))
                .child(self.playback_row(theme, cx))
                .child(div().h(px(1.0)).bg(theme.panel_border()))
                .children(self.window_section(theme, cx))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_time_rates() {
        assert_eq!(format_rate(3_600.0), "1 h/s");
        assert_eq!(format_rate(-86_400.0), "−1 d/s");
        assert_eq!(format_rate(10.0), "10×");
    }

    #[test]
    fn calendar_steps_follow_the_calendar() {
        let epoch = Epoch::from_unix_seconds(1_790_000_000.0);
        let one_day = calendar_offset_seconds(epoch, TimeUnit::Day, 1).expect("valid");
        let one_hour = calendar_offset_seconds(epoch, TimeUnit::Hour, -1).expect("valid");

        assert!((one_day - 86_400.0).abs() <= 3_600.0);
        assert_eq!(one_hour, -3_600.0);
    }

    #[test]
    fn tonight_spans_dusk_to_dawn_and_gets_dark() {
        let observer = Observer::from_degrees(43.86, 18.41, 500.0);
        let tonight = tonight(Epoch::from_unix_seconds(1_791_558_000.0), observer);
        let darkest = tonight.darkness.iter().copied().fold(0.0, f32::max);

        assert!(tonight.is_tonight);
        assert_eq!(tonight.darkness.len(), SHADING_SAMPLES);
        assert!(darkest > 0.99);
        assert!(tonight.darkness.first().copied().unwrap_or_default() < 0.5);
    }

    #[test]
    fn the_timeline_maps_pointer_to_time() {
        let observer = Observer::from_degrees(43.86, 18.41, 500.0);
        let start = Epoch::from_unix_seconds(1_791_558_000.0);
        let current = window(start, start.offset_by_seconds(36_000.0), observer, false);
        let middle = current.epoch_at(track_fraction(
            TRACK_LEFT_PX + f64::from(TRACK_WIDTH_PX) / 2.0,
        ));

        assert!((middle.unix_seconds() - start.unix_seconds() - 18_000.0).abs() < 1e-3);
        assert!(!tick_hours(&current).is_empty());
    }
}
