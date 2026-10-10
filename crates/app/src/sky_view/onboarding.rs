//! The first-launch welcome: four calm, full-screen moments over the live sky, with one
//! big line each that rises in word by word while the sky slowly turns behind it.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, ElementId, FontWeight, Hsla, KeyDownEvent,
    SharedString, div, linear_color_stop, linear_gradient, prelude::*, px,
};

use super::SkyView;
use crate::{animation::Smoothed, ui::Theme};

const FADE_RATE_PER_SECOND: f64 = 4.0;
const CONTENT_WIDTH_PX: f32 = 760.0;
const HEADLINE_SIZE_PX: f32 = 68.0;
const HEADLINE_LINE_HEIGHT_PX: f32 = 74.0;
const WORD_GAP_FRACTION: f32 = 0.26;
const SUBTITLE_SIZE_PX: f32 = 19.0;
const BACKDROP_TOP_OPACITY: f32 = 0.0;
const BACKDROP_BOTTOM_OPACITY: f32 = 0.85;
/// Where the backdrop reaches full darkness, as a fraction of the window height.
const BACKDROP_DARK_STOP: f32 = 0.85;
/// Each piece of text rises this far while fading in.
const RISE_PX: f32 = 28.0;
const RISE_SECONDS: f32 = 0.9;
/// Delay between consecutive words entering.
const STAGGER_SECONDS: f32 = 0.09;
const PROGRESS_SEGMENT_WIDTH_PX: f32 = 36.0;
const PROGRESS_SEGMENT_HEIGHT_PX: f32 = 3.0;
const KEYCAP_PX: f32 = 64.0;
const PILL_RADIUS_PX: f32 = 999.0;
/// How fast the sky turns behind the welcome, in radians of azimuth per second.
pub const SKY_DRIFT_RAD_PER_SECOND: f64 = 0.012;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Welcome,
    Location,
    Controls,
    GroundStation,
}

impl Step {
    const ALL: [Self; 4] = [
        Self::Welcome,
        Self::Location,
        Self::Controls,
        Self::GroundStation,
    ];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|step| *step == self)
            .unwrap_or_default()
    }

    fn offset(self, delta: isize) -> Option<Self> {
        Self::ALL
            .get(self.index().checked_add_signed(delta)?)
            .copied()
    }
}

pub struct Onboarding {
    maybe_step: Option<Step>,
    presence: Smoothed,
    /// Counts step entrances so animations replay when a step is shown again.
    entrance_count: u32,
}

impl Onboarding {
    pub fn new(is_completed: bool) -> Self {
        Self {
            maybe_step: (!is_completed).then_some(Step::Welcome),
            presence: Smoothed::new(f64::from(u8::from(!is_completed)), FADE_RATE_PER_SECOND),
            entrance_count: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.maybe_step.is_some()
    }

    pub fn step(&mut self, seconds: f64) -> bool {
        self.presence.step(seconds)
    }

    fn go(&mut self, delta: isize) -> bool {
        let Some(next) = self.maybe_step.and_then(|step| step.offset(delta)) else {
            return false;
        };

        self.maybe_step = Some(next);
        self.entrance_count += 1;

        true
    }
}

fn ease_out_cubic(progress: f32) -> f32 {
    1.0 - (1.0 - progress).powi(3)
}

/// Fades `element` in while it rises into place, starting `delay_seconds` after the step
/// appears.
fn rise(element: Div, id: String, delay_seconds: f32) -> AnyElement {
    let total_seconds = delay_seconds + RISE_SECONDS;

    element
        .relative()
        .with_animation(
            ElementId::Name(SharedString::from(id)),
            Animation::new(Duration::from_secs_f32(total_seconds)),
            move |element, progress| {
                let eased = ease_out_cubic(
                    ((progress * total_seconds - delay_seconds) / RISE_SECONDS).clamp(0.0, 1.0),
                );

                element.opacity(eased).top(px((1.0 - eased) * RISE_PX))
            },
        )
        .into_any_element()
}

/// A headline whose words rise in one after another; later lines are quieter.
fn headline(
    theme: Theme,
    key: &str,
    lines: &[&'static str],
    first_delay_seconds: f32,
) -> AnyElement {
    let words: Vec<(usize, usize, &'static str)> = lines
        .iter()
        .enumerate()
        .flat_map(|(line_index, line)| line.split(' ').map(move |word| (line_index, word)))
        .enumerate()
        .map(|(word_index, (line_index, word))| (line_index, word_index, word))
        .collect();

    div()
        .flex()
        .flex_col()
        .children((0..lines.len()).map(|line_index| {
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(HEADLINE_SIZE_PX * WORD_GAP_FRACTION))
                .children(
                    words
                        .iter()
                        .filter(|(word_line, _, _)| *word_line == line_index)
                        .map(|(_, word_index, word)| {
                            rise(
                                div()
                                    .text_size(px(HEADLINE_SIZE_PX))
                                    .line_height(px(HEADLINE_LINE_HEIGHT_PX))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if line_index == 0 {
                                        theme.primary()
                                    } else {
                                        theme.secondary()
                                    })
                                    .child(*word),
                                format!("{key}-word-{word_index}"),
                                first_delay_seconds + *word_index as f32 * STAGGER_SECONDS,
                            )
                        }),
                )
        }))
        .into_any_element()
}

fn subtitle(theme: Theme, key: &str, text: &'static str, delay_seconds: f32) -> AnyElement {
    rise(
        div()
            .text_size(px(SUBTITLE_SIZE_PX))
            .line_height(px(SUBTITLE_SIZE_PX * 1.45))
            .text_color(theme.secondary())
            .child(text),
        format!("{key}-subtitle"),
        delay_seconds,
    )
}

fn primary_button(theme: Theme, label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(20.0))
        .py(px(10.0))
        .rounded(px(PILL_RADIUS_PX))
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .text_color(theme.panel().opacity(1.0))
        .bg(theme.primary())
        .hover(|style| style.opacity(0.85))
        .child(label)
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.panel().opacity(0.55))
                .child("↵"),
        )
}

pub(super) fn quiet_button(theme: Theme, label: &'static str) -> Div {
    div()
        .px(px(14.0))
        .py(px(8.0))
        .rounded(px(PILL_RADIUS_PX))
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .text_color(theme.secondary())
        .hover(|style| style.text_color(theme.primary()).bg(theme.hover()))
        .child(label)
}

fn progress(theme: Theme, active: Step) -> AnyElement {
    div()
        .flex()
        .gap(px(6.0))
        .children(Step::ALL.iter().map(|step| {
            let color: Hsla = if step.index() <= active.index() {
                theme.primary()
            } else {
                theme.track()
            };

            div()
                .w(px(PROGRESS_SEGMENT_WIDTH_PX))
                .h(px(PROGRESS_SEGMENT_HEIGHT_PX))
                .rounded(px(PROGRESS_SEGMENT_HEIGHT_PX))
                .bg(color)
        }))
        .into_any_element()
}

/// A large word with a quiet caption under it, for the gesture step.
fn gesture(
    theme: Theme,
    key: &str,
    word: &'static str,
    caption: &'static str,
    delay_seconds: f32,
) -> AnyElement {
    rise(
        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(HEADLINE_SIZE_PX))
                    .line_height(px(HEADLINE_LINE_HEIGHT_PX))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.primary())
                    .child(word),
            )
            .child(
                div()
                    .text_size(px(SUBTITLE_SIZE_PX))
                    .text_color(theme.secondary())
                    .child(caption),
            ),
        format!("{key}-{word}"),
        delay_seconds,
    )
}

/// A big key with what it opens, for the ground station step.
fn shortcut(
    theme: Theme,
    key: &str,
    letter: &'static str,
    meaning: &'static str,
    delay_seconds: f32,
) -> AnyElement {
    rise(
        div()
            .flex()
            .items_center()
            .gap(px(18.0))
            .child(
                div()
                    .size(px(KEYCAP_PX))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(16.0))
                    .bg(theme.hover())
                    .text_size(px(28.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.primary())
                    .child(letter),
            )
            .child(
                div()
                    .text_size(px(22.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.primary())
                    .child(meaning),
            ),
        format!("{key}-{letter}"),
        delay_seconds,
    )
}

impl SkyView {
    pub(super) fn is_onboarding_capturing_keys(&self) -> bool {
        self.onboarding.is_active() && !self.globe.is_open()
    }

    pub(super) fn restart_onboarding(&mut self, cx: &mut Context<Self>) {
        self.onboarding = Onboarding::new(false);
        self.onboarding.presence.snap(0.0);
        self.onboarding.presence.set_target(1.0);
        cx.notify();
    }

    fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        self.onboarding.maybe_step = None;
        self.onboarding.presence.set_target(0.0);
        self.settings.has_completed_onboarding = true;
        self.settings.save();
        cx.notify();
    }

    fn advance_onboarding(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.onboarding.go(delta) && delta > 0 {
            self.finish_onboarding(cx);
        }

        cx.notify();
    }

    /// Keys while the welcome is up: arrows and Return move between steps, Escape skips.
    pub(super) fn onboarding_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.finish_onboarding(cx),
            "enter" | "right" | "space" => self.advance_onboarding(1, cx),
            "left" => self.advance_onboarding(-1, cx),
            _ => {}
        }
    }

    fn onboarding_content(&self, step: Step, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("onboarding-{}", self.onboarding.entrance_count);
        let column = || div().flex().flex_col().gap(px(28.0));

        match step {
            Step::Welcome => column()
                .child(headline(theme, &key, &["The night sky,", "live."], 0.15))
                .child(subtitle(
                    theme,
                    &key,
                    "Every star, planet and satellite above you, right now.",
                    0.75,
                ))
                .into_any_element(),
            Step::Location => column()
                .child(headline(theme, &key, &["Where are you?"], 0.1))
                .child(rise(
                    div()
                        .text_size(px(30.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.primary())
                        .child(self.location_name.clone()),
                    format!("{key}-place"),
                    0.4,
                ))
                .child(rise(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .ml(px(-14.0))
                        .child(
                            quiet_button(theme, "Choose on the globe")
                                .id("onboarding-globe")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.toggle_location_picker(cx);
                                })),
                        )
                        .child(self.height_stepper(theme, cx)),
                    format!("{key}-actions"),
                    0.55,
                ))
                .into_any_element(),
            Step::Controls => column()
                .gap(px(40.0))
                .child(headline(theme, &key, &["Three gestures."], 0.1))
                .child(
                    div()
                        .flex()
                        .gap(px(32.0))
                        .child(gesture(theme, &key, "Drag", "to look around", 0.35))
                        .child(gesture(theme, &key, "Scroll", "to zoom in", 0.5))
                        .child(gesture(theme, &key, "Click", "to identify", 0.65)),
                )
                .into_any_element(),
            Step::GroundStation => column()
                .gap(px(40.0))
                .child(headline(
                    theme,
                    &key,
                    &["Everything in orbit,", "one key away."],
                    0.1,
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(48.0))
                        .child(shortcut(theme, &key, "G", "Ground station", 0.6))
                        .child(shortcut(theme, &key, "O", "Orbit view", 0.72)),
                )
                .into_any_element(),
        }
    }

    pub(super) fn onboarding_overlay(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let presence = self.onboarding.presence.value() as f32;
        let step = self.onboarding.maybe_step?;

        if presence <= 1e-3 || self.globe.is_open() {
            return None;
        }

        let is_last = step.offset(1).is_none();
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .child(progress(theme, step))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(step.offset(-1).map(|_| {
                        quiet_button(theme, "Back")
                            .id("onboarding-back")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.advance_onboarding(-1, cx);
                            }))
                    }))
                    .child(
                        primary_button(
                            theme,
                            match step {
                                Step::Welcome => "Begin",
                                Step::GroundStation => "Start stargazing",
                                Step::Location | Step::Controls => "Continue",
                            },
                        )
                        .id("onboarding-next")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.advance_onboarding(1, cx);
                        })),
                    ),
            );

        Some(
            div()
                .id("onboarding")
                .absolute()
                .size_full()
                .occlude()
                .opacity(presence)
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(theme.panel().opacity(BACKDROP_TOP_OPACITY), 0.0),
                    linear_color_stop(
                        theme.panel().opacity(BACKDROP_BOTTOM_OPACITY),
                        BACKDROP_DARK_STOP,
                    ),
                ))
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .pb(px(64.0))
                .children((!is_last).then(|| {
                    div().absolute().top(px(14.0)).right(px(18.0)).child(
                        quiet_button(theme, "Skip")
                            .id("onboarding-skip")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.finish_onboarding(cx);
                            })),
                    )
                }))
                .child(
                    div()
                        .w(px(CONTENT_WIDTH_PX))
                        .max_w_full()
                        .px(px(24.0))
                        .flex()
                        .flex_col()
                        .gap(px(56.0))
                        .child(self.onboarding_content(step, theme, cx))
                        .child(footer),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_walk_forward_and_back_within_bounds() {
        let mut onboarding = Onboarding::new(false);

        assert!(!onboarding.go(-1));
        assert!(onboarding.go(1));
        assert_eq!(onboarding.maybe_step, Some(Step::Location));
        assert!(onboarding.go(1) && onboarding.go(1));
        assert!(!onboarding.go(1));
        assert_eq!(onboarding.maybe_step, Some(Step::GroundStation));
        assert_eq!(onboarding.entrance_count, 3);
        assert!(!Onboarding::new(true).is_active());
    }

    #[test]
    fn eased_rise_starts_still_and_settles() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);
    }
}
