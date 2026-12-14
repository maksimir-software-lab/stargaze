//! Preferences: how the sky looks, how fast it draws, and how values read.

use gpui::{AnyElement, Context, ElementId, SharedString, div, prelude::*, px};

use super::SkyView;
use crate::{
    settings::{CoordinateFormat, FrameRateLimit, Preferences, TimeFormat},
    ui::{Theme, chip, entrance_offset_px, panel, section_title, switch},
};

const PANEL_WIDTH_PX: f32 = 304.0;
const PANEL_TOP_PX: f32 = 48.0;
const PANEL_INSET_PX: f32 = 12.0;
const BRIGHTNESS_STEPS: [(f64, &str); 5] = [
    (0.5, "0.5×"),
    (0.75, "0.75×"),
    (1.0, "1×"),
    (1.5, "1.5×"),
    (2.0, "2×"),
];
const BLOOM_STEPS: [(f64, &str); 4] = [(0.0, "Off"), (0.5, "Low"), (1.0, "Normal"), (1.6, "High")];
const RENDER_SCALE_STEPS: [(f64, &str); 3] = [(0.5, "50%"), (0.75, "75%"), (1.0, "100%")];
const FRAME_RATE_STEPS: [(FrameRateLimit, &str); 3] = [
    (FrameRateLimit::Display, "Display"),
    (FrameRateLimit::Sixty, "60 fps"),
    (FrameRateLimit::Thirty, "30 fps"),
];
const TIME_FORMAT_STEPS: [(TimeFormat, &str); 2] = [
    (TimeFormat::TwentyFourHour, "24-hour"),
    (TimeFormat::TwelveHour, "12-hour"),
];
const COORDINATE_FORMAT_STEPS: [(CoordinateFormat, &str); 2] = [
    (CoordinateFormat::Sexagesimal, "h m s · ° ′ ″"),
    (CoordinateFormat::Decimal, "Decimal °"),
];
const SATELLITE_GROUPS: [(&str, &str); 5] = [
    ("visual", "Bright"),
    ("stations", "Stations"),
    ("science", "Science"),
    ("weather", "Weather"),
    ("starlink", "Starlink"),
];
const VALUE_TOLERANCE: f64 = 1e-6;
/// Written into the bundle's resources by `cargo xtask bundle`.
const ACKNOWLEDGEMENTS_FILE: &str = "Acknowledgements.txt";
const ATTRIBUTION: &str = "Stars: HYG (Hipparcos, Yale, Gliese), ESA Gaia DR3 · Deep sky: OpenNGC · \
    Planets: JPL Horizons, Solar System Scope · Milky Way: ESA/Gaia/DPAC · Night lights: NASA \
    Black Marble · Satellites: CelesTrak · Places: GeoNames · Maps: OpenStreetMap \
    contributors, OpenMapTiles, OpenFreeMap, Natural Earth · Terrain: AWS Terrain Tiles";

/// The licenses and credits bundled next to the executable, when running from the app.
fn acknowledgements_path() -> Option<std::path::PathBuf> {
    let path = std::env::current_exe()
        .ok()?
        .parent()?
        .parent()?
        .join("Resources")
        .join(ACKNOWLEDGEMENTS_FILE);

    path.is_file().then_some(path)
}

fn row(theme: Theme, label: &'static str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(4.0))
        .child(
            div()
                .text_size(px(12.5))
                .text_color(theme.primary())
                .child(label),
        )
        .child(control)
}

fn chips(children: impl IntoIterator<Item = AnyElement>) -> gpui::Div {
    div().flex().flex_wrap().gap(px(2.0)).children(children)
}

fn section(
    theme: Theme,
    title: &'static str,
    rows: impl IntoIterator<Item = AnyElement>,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .px(px(8.0))
                .pb(px(2.0))
                .child(section_title(theme, title)),
        )
        .children(rows)
}

impl SkyView {
    fn update_preferences(
        &mut self,
        change: impl FnOnce(&mut Preferences),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.settings.preferences);
        self.settings.save();
        cx.notify();
    }

    fn choice_chips<T: Copy + 'static>(
        theme: Theme,
        id: &'static str,
        steps: &[(T, &'static str)],
        is_selected: impl Fn(T) -> bool,
        apply: fn(&mut Preferences, T),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        chips(steps.iter().map(|&(value, label)| {
            chip(theme, label, is_selected(value))
                .id(ElementId::Name(SharedString::from(format!("{id}-{label}"))))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.update_preferences(|preferences| apply(preferences, value), cx);
                }))
                .into_any_element()
        }))
    }

    fn appearance_section(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let preferences = &self.settings.preferences;
        let star_brightness = preferences.star_brightness;
        let milky_way_brightness = preferences.milky_way_brightness;
        let bloom_strength = preferences.bloom_strength;
        let spikes = div()
            .id("settings-spikes")
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover()))
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(theme.primary())
                    .child("Diffraction spikes"),
            )
            .child(switch(
                theme,
                f64::from(u8::from(preferences.are_diffraction_spikes_enabled)),
            ))
            .on_click(cx.listener(|view, _, _, cx| {
                view.update_preferences(
                    |preferences| {
                        preferences.are_diffraction_spikes_enabled =
                            !preferences.are_diffraction_spikes_enabled;
                    },
                    cx,
                );
            }));

        section(
            theme,
            "Appearance",
            [
                row(
                    theme,
                    "Star brightness",
                    Self::choice_chips(
                        theme,
                        "stars",
                        &BRIGHTNESS_STEPS,
                        |value| (value - star_brightness).abs() < VALUE_TOLERANCE,
                        |preferences, value| preferences.star_brightness = value,
                        cx,
                    ),
                )
                .into_any_element(),
                row(
                    theme,
                    "Milky Way",
                    Self::choice_chips(
                        theme,
                        "milky-way",
                        &BRIGHTNESS_STEPS,
                        |value| (value - milky_way_brightness).abs() < VALUE_TOLERANCE,
                        |preferences, value| preferences.milky_way_brightness = value,
                        cx,
                    ),
                )
                .into_any_element(),
                row(
                    theme,
                    "Glow",
                    Self::choice_chips(
                        theme,
                        "bloom",
                        &BLOOM_STEPS,
                        |value| (value - bloom_strength).abs() < VALUE_TOLERANCE,
                        |preferences, value| preferences.bloom_strength = value,
                        cx,
                    ),
                )
                .into_any_element(),
                spikes.into_any_element(),
            ],
        )
    }

    fn performance_section(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let preferences = &self.settings.preferences;
        let render_scale = preferences.render_scale;
        let frame_rate_limit = preferences.frame_rate_limit;

        section(
            theme,
            "Performance",
            [
                row(
                    theme,
                    "Render resolution",
                    Self::choice_chips(
                        theme,
                        "render-scale",
                        &RENDER_SCALE_STEPS,
                        |value| (value - render_scale).abs() < VALUE_TOLERANCE,
                        |preferences, value| preferences.render_scale = value,
                        cx,
                    ),
                )
                .into_any_element(),
                row(
                    theme,
                    "Frame rate",
                    Self::choice_chips(
                        theme,
                        "frame-rate",
                        &FRAME_RATE_STEPS,
                        |value| value == frame_rate_limit,
                        |preferences, value| preferences.frame_rate_limit = value,
                        cx,
                    ),
                )
                .into_any_element(),
            ],
        )
    }

    fn format_section(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let preferences = &self.settings.preferences;
        let time_format = preferences.time_format;
        let coordinate_format = preferences.coordinate_format;

        section(
            theme,
            "Units",
            [
                row(
                    theme,
                    "Clock",
                    Self::choice_chips(
                        theme,
                        "time-format",
                        &TIME_FORMAT_STEPS,
                        |value| value == time_format,
                        |preferences, value| preferences.time_format = value,
                        cx,
                    ),
                )
                .into_any_element(),
                row(
                    theme,
                    "Coordinates",
                    Self::choice_chips(
                        theme,
                        "coordinate-format",
                        &COORDINATE_FORMAT_STEPS,
                        |value| value == coordinate_format,
                        |preferences, value| preferences.coordinate_format = value,
                        cx,
                    ),
                )
                .into_any_element(),
            ],
        )
    }

    fn satellite_section(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let groups = &self.settings.preferences.satellite_groups;
        let group_chips = chips(SATELLITE_GROUPS.map(|(group, label)| {
            chip(
                theme,
                label,
                groups.iter().any(|selected| selected == group),
            )
            .id(ElementId::Name(SharedString::from(format!(
                "satellites-{group}"
            ))))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.update_preferences(
                    |preferences| {
                        let is_selected = preferences
                            .satellite_groups
                            .iter()
                            .any(|selected| selected == group);

                        if is_selected {
                            preferences
                                .satellite_groups
                                .retain(|selected| selected != group);
                        } else {
                            preferences.satellite_groups.push(group.to_owned());
                        }
                    },
                    cx,
                );
                Self::reload_satellites(view.settings.preferences.satellite_groups.clone(), cx);
            }))
            .into_any_element()
        }));

        section(
            theme,
            "Satellites",
            [row(theme, "Groups from CelesTrak", group_chips).into_any_element()],
        )
    }

    fn about_section(theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        section(
            theme,
            "About",
            [div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(4.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(theme.primary())
                        .child(concat!("Stargaze ", env!("CARGO_PKG_VERSION"))),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(2.0))
                        .ml(px(-9.0))
                        .children(acknowledgements_path().map(|path| {
                            chip(theme, "Acknowledgements", false)
                                .id("acknowledgements")
                                .on_click(move |_, _, cx| {
                                    cx.open_url(&format!(
                                        "file://{}",
                                        path.display().to_string().replace(' ', "%20")
                                    ));
                                })
                        }))
                        .child(
                            chip(theme, "Show welcome", false)
                                .id("show-welcome")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.panels.settings.set_target(0.0);
                                    view.restart_onboarding(cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .line_height(px(14.0))
                        .text_color(theme.faint())
                        .child(ATTRIBUTION),
                )
                .into_any_element()],
        )
    }

    pub(super) fn settings_panel(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let presence = self.panels.settings.value();

        if presence <= 1e-3 {
            return None;
        }

        let divider = || div().h(px(1.0)).mx(px(8.0)).bg(theme.panel_border());

        Some(
            panel(theme, presence)
                .id("settings-panel")
                .occlude()
                .absolute()
                .right(px(PANEL_INSET_PX))
                .top(px(PANEL_TOP_PX + entrance_offset_px(presence)))
                .w(px(PANEL_WIDTH_PX))
                .max_h(px((self.viewport.height_px
                    - f64::from(PANEL_TOP_PX)
                    - f64::from(PANEL_INSET_PX)) as f32))
                .overflow_y_scroll()
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(self.appearance_section(theme, cx))
                .child(divider())
                .child(self.performance_section(theme, cx))
                .child(divider())
                .child(self.format_section(theme, cx))
                .child(divider())
                .child(self.satellite_section(theme, cx))
                .child(divider())
                .child(section(
                    theme,
                    "Observer",
                    [
                        row(theme, "Height above ground", self.height_stepper(theme, cx))
                            .into_any_element(),
                    ],
                ))
                .child(divider())
                .child(section(
                    theme,
                    "Privacy",
                    [self.usage_control(theme, cx).into_any_element()],
                ))
                .child(divider())
                .child(Self::about_section(theme, cx))
                .into_any_element(),
        )
    }
}
