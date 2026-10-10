//! Visual language: a theme that blends into deep red for night vision, and
//! the handful of reusable controls the interface is built from.

pub mod icons;

use gpui::{
    Div, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div, hsla, prelude::*,
    px,
};

pub use icons::{Icon, IconAssets};

pub const FONT_FAMILY: &str = ".SystemUIFont";
const SWITCH_WIDTH_PX: f32 = 28.0;
const SWITCH_HEIGHT_PX: f32 = 16.0;
const SWITCH_KNOB_PX: f32 = 12.0;
const SWITCH_INSET_PX: f32 = 2.0;

/// Colors for the current night vision blend, 0 = normal, 1 = deep red.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    night_vision: f32,
}

impl Theme {
    pub fn new(night_vision: f64) -> Self {
        Self {
            night_vision: night_vision.clamp(0.0, 1.0) as f32,
        }
    }

    fn blend(self, normal: Hsla, red: Hsla) -> Hsla {
        mix(normal, red, self.night_vision)
    }

    pub fn primary(self) -> Hsla {
        self.blend(hsla(0.0, 0.0, 1.0, 0.9), hsla(0.0, 0.85, 0.42, 0.9))
    }

    pub fn secondary(self) -> Hsla {
        self.blend(hsla(0.0, 0.0, 1.0, 0.52), hsla(0.0, 0.8, 0.36, 0.7))
    }

    pub fn faint(self) -> Hsla {
        self.blend(hsla(0.0, 0.0, 1.0, 0.3), hsla(0.0, 0.8, 0.3, 0.5))
    }

    pub fn label(self) -> Hsla {
        self.blend(hsla(0.0, 0.0, 1.0, 0.56), hsla(0.0, 0.8, 0.36, 0.7))
    }

    pub fn accent(self) -> Hsla {
        self.blend(hsla(0.56, 0.75, 0.72, 0.95), hsla(0.0, 0.9, 0.45, 0.95))
    }

    pub fn accent_soft(self) -> Hsla {
        self.blend(hsla(0.56, 0.75, 0.72, 0.18), hsla(0.0, 0.9, 0.45, 0.2))
    }

    pub fn panel(self) -> Hsla {
        self.blend(hsla(0.63, 0.22, 0.06, 0.84), hsla(0.0, 0.3, 0.03, 0.9))
    }

    pub fn panel_border(self) -> Hsla {
        self.blend(hsla(0.0, 0.0, 1.0, 0.08), hsla(0.0, 0.8, 0.3, 0.18))
    }

    pub fn hover(self) -> Hsla {
        self.blend(hsla(0.0, 0.0, 1.0, 0.07), hsla(0.0, 0.8, 0.35, 0.12))
    }

    pub fn track(self) -> Hsla {
        self.blend(hsla(0.0, 0.0, 1.0, 0.14), hsla(0.0, 0.8, 0.3, 0.25))
    }

    pub fn knob(self) -> Hsla {
        self.blend(hsla(0.0, 0.0, 1.0, 0.95), hsla(0.0, 0.9, 0.5, 0.95))
    }
}

pub fn mix(from: Hsla, to: Hsla, amount: f32) -> Hsla {
    hsla(
        if amount < 0.5 { from.h } else { to.h },
        from.s + (to.s - from.s) * amount,
        from.l + (to.l - from.l) * amount,
        from.a + (to.a - from.a) * amount,
    )
}

/// A floating surface. `presence` (0..1) drives a fade and a short slide for enter and exit.
pub fn panel(theme: Theme, presence: f64) -> Div {
    div()
        .bg(theme.panel())
        .border_1()
        .border_color(theme.panel_border())
        .rounded(px(12.0))
        .shadow_lg()
        .opacity(presence as f32)
}

/// Vertical slide offset for a panel entering from below.
pub fn entrance_offset_px(presence: f64) -> f32 {
    ((1.0 - presence) * 10.0) as f32
}

/// A switch whose knob position follows an animated value, so it glides with the layer fade.
pub fn switch(theme: Theme, position: f64) -> impl IntoElement {
    let position = position.clamp(0.0, 1.0) as f32;
    let travel_px = SWITCH_WIDTH_PX - SWITCH_KNOB_PX - 2.0 * SWITCH_INSET_PX;
    let track = theme.track();
    let accent = theme.accent();
    let track_color = mix(track, accent.opacity(0.85), position);

    div()
        .flex_none()
        .relative()
        .w(px(SWITCH_WIDTH_PX))
        .h(px(SWITCH_HEIGHT_PX))
        .rounded_full()
        .bg(track_color)
        .child(
            div()
                .absolute()
                .top(px(SWITCH_INSET_PX))
                .left(px(SWITCH_INSET_PX + travel_px * position))
                .size(px(SWITCH_KNOB_PX))
                .rounded_full()
                .bg(mix(theme.secondary(), theme.knob(), position))
                .shadow_sm(),
        )
}

/// A compact pill button.
pub fn chip(theme: Theme, label: impl Into<SharedString>, is_active: bool) -> Div {
    div()
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(7.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .text_color(if is_active {
            theme.accent()
        } else {
            theme.secondary()
        })
        .bg(if is_active {
            theme.accent_soft()
        } else {
            gpui::transparent_black()
        })
        .hover(|style| style.bg(theme.hover()).text_color(theme.primary()))
        .child(label.into())
}

pub fn section_title(theme: Theme, title: &'static str) -> Div {
    div()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.faint())
        .child(title.to_uppercase())
}

pub fn keycap(theme: Theme, key: impl Into<SharedString>) -> Div {
    div()
        .px(px(5.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(theme.panel_border())
        .text_size(px(10.0))
        .text_color(theme.faint())
        .child(key.into())
}
