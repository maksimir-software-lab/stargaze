use std::time::Duration;

use glam::{DVec2, DVec3};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, ElementId, FontWeight, Hsla, SharedString, div,
    ease_out_quint, linear_color_stop, linear_gradient, prelude::*, px, svg,
};
use stargaze_astro::{
    frames::horizontal_from_azimuth_altitude,
    solar_system::{BodyId, BodyState},
};

use super::SkyView;
use crate::{
    describe::{Description, describe, format_angle, format_time},
    layers::Layer,
    scene::{Scene, SkyObject, star_direction},
    ui::{Icon, Theme, entrance_offset_px, keycap, panel},
};

const LABEL_OFFSET_PX: f64 = 7.0;
const RETICLE_MIN_RADIUS_PX: f64 = 10.0;
const RETICLE_PADDING_PX: f64 = 6.0;
const RETICLE_INTRO: Duration = Duration::from_millis(320);
const TOOLTIP_INTRO: Duration = Duration::from_millis(180);
const MAX_STAR_LABELS: usize = 40;
const STAR_LABEL_MAGNITUDE_MARGIN: f64 = 4.5;
const STAR_LABEL_MAX_FIELD_OF_VIEW_DEG: f64 = 40.0;
const DEEP_SKY_LABEL_MIN_RADIUS_PX: f64 = 18.0;
const MOON_LABEL_MIN_SEPARATION_PX: f64 = 28.0;
const PANEL_INSET_PX: f32 = 16.0;
const TITLEBAR_HEIGHT_PX: f32 = 36.0;
const INFO_PANEL_WIDTH_PX: f32 = 280.0;
const SEARCH_PANEL_WIDTH_PX: f32 = 380.0;
const TOOLBAR_BUTTON_PX: f32 = 30.0;
const HEADER_HEIGHT_PX: f32 = 52.0;
const HEADER_OPACITY: f32 = 0.55;
const TOOLBAR_ICON_PX: f32 = 16.0;
const CARDINAL_POINTS: [(&str, f64); 4] = [("N", 0.0), ("E", 90.0), ("S", 180.0), ("W", 270.0)];
const HELP_ROWS: [(&str, &str); 16] = [
    ("Drag · Scroll · Pinch", "Look around · Zoom"),
    ("Click · Double-click", "Select · Follow"),
    ("/  or  ⌘F", "Search"),
    ("T", "Time & date"),
    ("L", "Layers"),
    ("⌘,", "Settings"),
    ("W", "Location"),
    ("V", "Night vision"),
    ("F", "Follow selection"),
    ("Esc", "Close · Clear selection"),
    ("Space", "Pause time"),
    ("[  ]", "Slower · Faster"),
    ("⌥←  ⌥→  ⇧←  ⇧→", "Hour · Day back and forward"),
    ("N", "Return to now"),
    ("1 – 0", "Toggle layers"),
    ("?", "This help"),
];

impl SkyView {
    pub(super) fn object_direction(&self, scene: &Scene, object: SkyObject) -> Option<DVec3> {
        match object {
            SkyObject::Satellite(norad_id) => scene
                .satellites
                .iter()
                .find(|visible| {
                    self.satellites
                        .get(visible.satellite_index)
                        .is_some_and(|satellite| satellite.norad_id == norad_id)
                })
                .map(|visible| visible.observation.direction_j2000),
            SkyObject::Body(body) => scene.body_state(body).map(|state| state.direction_j2000),
            SkyObject::Star(index) => {
                self.catalogs.stars.get(index as usize).map(|star| {
                    star_direction(star, scene.orientation.epoch.years_since_j2000_tt())
                })
            }
            SkyObject::DeepSky(index) => self
                .catalogs
                .deep_sky
                .get(index as usize)
                .map(|record| DVec3::from_array(record.direction_j2000.map(f64::from))),
        }
    }

    fn object_angular_radius(&self, scene: &Scene, object: SkyObject) -> f64 {
        match object {
            SkyObject::Body(body) => scene
                .body_state(body)
                .map_or(0.0, |state| state.angular_radius_rad),
            SkyObject::DeepSky(index) => self
                .catalogs
                .deep_sky
                .get(index as usize)
                .map_or(0.0, |record| f64::from(record.major_axis_rad) / 2.0),
            SkyObject::Star(_) | SkyObject::Satellite(_) => 0.0,
        }
    }

    pub(super) fn object_title(&self, object: SkyObject) -> String {
        match object {
            SkyObject::Body(id) => id.name(&self.catalogs.solar_system).to_owned(),
            SkyObject::Star(index) => self.catalogs.star_title(index),
            SkyObject::DeepSky(index) => self.catalogs.deep_sky_title(index),
            SkyObject::Satellite(norad_id) => self
                .satellites
                .iter()
                .find(|satellite| satellite.norad_id == norad_id)
                .map_or_else(
                    || format!("NORAD {norad_id}"),
                    |satellite| satellite.name.clone(),
                ),
        }
    }

    /// Moons are labelled only once they stand clear of their planet's label.
    fn is_separated_from_parent(
        &self,
        scene: &Scene,
        state: &BodyState,
        pixels_per_radian: f64,
    ) -> bool {
        let BodyId::Moon(index) = state.id else {
            return true;
        };
        let solar_system = &self.catalogs.solar_system;
        let maybe_parent = solar_system.moons.get(usize::from(index)).and_then(|moon| {
            scene
                .body_states
                .iter()
                .find(|candidate| candidate.id.name(solar_system) == moon.parent)
        });

        maybe_parent.is_none_or(|parent| {
            parent.direction_j2000.angle_between(state.direction_j2000) * pixels_per_radian
                >= MOON_LABEL_MIN_SEPARATION_PX
        })
    }

    pub(super) fn labels(&self, scene: &Scene, theme: Theme) -> Vec<AnyElement> {
        let visibility = scene.visibility;
        let label_opacity = visibility.opacity(Layer::Labels) as f32;

        if label_opacity <= 0.0 {
            return Vec::new();
        }

        let projection = &scene.projection;
        let label_at = |j2000: DVec3, radius_px: f64, text: String, color: Hsla| {
            let horizontal = projection.apparent_horizontal(j2000);

            if scene.is_ground_hiding(horizontal) {
                return None;
            }

            projection
                .project_horizontal(horizontal)
                .filter(|point| {
                    projection.is_on_screen(*point, 0.0) && point.y > f64::from(HEADER_HEIGHT_PX)
                })
                .map(|point| {
                    floating_label(
                        point
                            + DVec2::new(
                                radius_px + LABEL_OFFSET_PX,
                                -(radius_px * 0.5 + LABEL_OFFSET_PX),
                            ),
                        text,
                        color.opacity(label_opacity),
                    )
                })
        };
        let planet_opacity = visibility.opacity(Layer::Planets) as f32;
        let body_labels = scene
            .body_states
            .iter()
            .filter(|_| planet_opacity > 0.0)
            .filter(|state| {
                !state.is_obscured && state.visual_magnitude <= scene.limiting_magnitude
            })
            .filter_map(|state| {
                let pixels_per_radian = projection
                    .pixels_per_radian(projection.apparent_horizontal(state.direction_j2000));

                if !self.is_separated_from_parent(scene, state, pixels_per_radian) {
                    return None;
                }

                label_at(
                    state.direction_j2000,
                    state.angular_radius_rad * pixels_per_radian,
                    state.id.name(&self.catalogs.solar_system).to_owned(),
                    theme.label().opacity(planet_opacity),
                )
            });
        let star_opacity = visibility.opacity(Layer::Stars) as f32;
        let is_star_labels_visible = star_opacity > 0.0
            && self.camera.field_of_view_rad.to_degrees() < STAR_LABEL_MAX_FIELD_OF_VIEW_DEG;
        let star_label_limit = scene.limiting_magnitude - STAR_LABEL_MAGNITUDE_MARGIN;
        let years = scene.orientation.epoch.years_since_j2000_tt();
        let star_labels = self
            .catalogs
            .stars
            .iter()
            .zip(0_u32..)
            .take_while(|(star, _)| {
                is_star_labels_visible && f64::from(star.magnitude()) <= star_label_limit
            })
            .filter_map(|(star, index)| {
                let name = self.catalogs.star_names.get(index)?.common_name.clone()?;

                label_at(
                    star_direction(star, years),
                    2.0,
                    name,
                    theme.faint().opacity(star_opacity),
                )
            })
            .take(MAX_STAR_LABELS);
        let deep_sky_labels = self.catalogs.sprites.iter().filter_map(|sprite| {
            let index = sprite.deep_sky_index;
            let record = self.catalogs.deep_sky.get(index as usize)?;
            let layer = if record.kind().is_nebula() {
                Layer::Nebulae
            } else {
                Layer::Galaxies
            };
            let opacity = visibility.opacity(layer) as f32;
            let direction = DVec3::from_array(record.direction_j2000.map(f64::from));
            let radius_px = f64::from(record.major_axis_rad) / 2.0
                * projection.pixels_per_radian(projection.apparent_horizontal(direction));

            (opacity > 0.0 && radius_px > DEEP_SKY_LABEL_MIN_RADIUS_PX).then_some(())?;

            label_at(
                direction,
                radius_px * 0.7,
                self.catalogs.deep_sky_title(index),
                theme.faint().opacity(opacity),
            )
        });
        let selected_satellite_label = self.selection.and_then(|selection| match selection {
            SkyObject::Satellite(_) => label_at(
                self.object_direction(scene, selection)?,
                4.0,
                self.object_title(selection),
                theme.accent(),
            ),
            _ => None,
        });
        let ground_opacity = visibility.opacity(Layer::Ground) as f32;
        let cardinal_labels = CARDINAL_POINTS
            .iter()
            .filter(|_| ground_opacity > 0.0)
            .filter_map(|(name, azimuth_deg)| {
                let point = projection
                    .project_horizontal(horizontal_from_azimuth_altitude(
                        azimuth_deg.to_radians(),
                        scene.maybe_skyline.as_ref().map_or(0.0, |skyline| {
                            skyline.altitude_rad(azimuth_deg.to_radians()).max(0.0)
                        }),
                    ))
                    .filter(|point| projection.is_on_screen(*point, 0.0))?;

                Some(
                    div()
                        .absolute()
                        .left(px((point.x - 4.0) as f32))
                        .top(px((point.y + 6.0) as f32))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.secondary().opacity(ground_opacity * label_opacity))
                        .child(*name)
                        .into_any_element(),
                )
            });

        body_labels
            .chain(star_labels)
            .chain(deep_sky_labels)
            .chain(selected_satellite_label)
            .chain(cardinal_labels)
            .collect()
    }

    pub(super) fn selection_reticle(&self, scene: &Scene, theme: Theme) -> Option<AnyElement> {
        let selection = self.selection?;
        let horizontal = scene
            .projection
            .apparent_horizontal(self.object_direction(scene, selection)?);
        let point = scene.projection.project_horizontal(horizontal)?;
        let radius_px = (self.object_angular_radius(scene, selection)
            * scene.projection.pixels_per_radian(horizontal)
            + RETICLE_PADDING_PX)
            .max(RETICLE_MIN_RADIUS_PX);
        let color = theme.accent();

        Some(
            div()
                .absolute()
                .left(px(point.x as f32))
                .top(px(point.y as f32))
                .child(
                    div()
                        .absolute()
                        .rounded_full()
                        .border_1()
                        .border_color(color)
                        .with_animation(
                            ElementId::Name(SharedString::from(format!("reticle-{selection:?}"))),
                            Animation::new(RETICLE_INTRO).with_easing(ease_out_quint()),
                            move |element, progress| {
                                let scale = 1.0 + (1.0 - f64::from(progress)) * 0.8;
                                let size = (radius_px * 2.0 * scale) as f32;

                                element
                                    .left(px(-size / 2.0))
                                    .top(px(-size / 2.0))
                                    .w(px(size))
                                    .h(px(size))
                                    .border_color(color.opacity(progress))
                            },
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn hover_tooltip(&self, scene: &Scene, theme: Theme) -> Option<AnyElement> {
        let hovered = self
            .hovered
            .filter(|hovered| Some(*hovered) != self.selection)?;
        let horizontal = scene
            .projection
            .apparent_horizontal(self.object_direction(scene, hovered)?);
        let point = scene.projection.project_horizontal(horizontal)?;
        let radius_px = self.object_angular_radius(scene, hovered)
            * scene.projection.pixels_per_radian(horizontal);
        let title = self.object_title(hovered);

        Some(
            div()
                .absolute()
                .left(px((point.x + radius_px + 10.0) as f32))
                .top(px((point.y - 10.0) as f32))
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(theme.panel())
                .border_1()
                .border_color(theme.panel_border())
                .text_size(px(11.0))
                .text_color(theme.primary())
                .whitespace_nowrap()
                .child(title)
                .with_animation(
                    ElementId::Name(SharedString::from(format!("hover-{hovered:?}"))),
                    Animation::new(TOOLTIP_INTRO).with_easing(ease_out_quint()),
                    |element, progress| element.opacity(progress).ml(px((1.0 - progress) * -4.0)),
                )
                .into_any_element(),
        )
    }

    pub(super) fn info_panel(&self, scene: &Scene, theme: Theme) -> Option<AnyElement> {
        let selection = self.selection?;
        let Description {
            title,
            subtitle,
            rows,
            maybe_image_credit,
        } = describe(
            selection,
            scene,
            &self.catalogs,
            &self.satellites,
            self.settings.preferences.coordinate_format,
        )?;
        let footer = if self.is_following {
            "Following  ·  F to stop"
        } else {
            "F to follow  ·  Esc to clear"
        };

        Some(
            panel(theme, 1.0)
                .id(ElementId::Name(SharedString::from(format!(
                    "info-{selection:?}"
                ))))
                .occlude()
                .absolute()
                .left(px(PANEL_INSET_PX))
                .top(px(TITLEBAR_HEIGHT_PX + PANEL_INSET_PX))
                .w(px(INFO_PANEL_WIDTH_PX))
                .p(px(14.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.primary())
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.secondary())
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(rows.into_iter().map(|(label, value)| {
                            div()
                                .flex()
                                .justify_between()
                                .gap(px(12.0))
                                .text_size(px(11.5))
                                .child(div().text_color(theme.secondary()).child(label))
                                .child(div().text_color(theme.primary()).child(value))
                        })),
                )
                .children(maybe_image_credit.map(|credit| {
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.faint())
                        .child(format!("Image: {credit}"))
                }))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.faint())
                        .child(footer),
                )
                .with_animation(
                    ElementId::Name(SharedString::from(format!("info-intro-{selection:?}"))),
                    Animation::new(RETICLE_INTRO).with_easing(ease_out_quint()),
                    |element, progress| element.opacity(progress).mt(px((1.0 - progress) * 8.0)),
                )
                .into_any_element(),
        )
    }

    pub(super) fn status_bar(
        &self,
        scene: &Scene,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rate = self.clock.rate();
        let rate_text = if self.clock.is_paused() {
            Some("Paused".to_owned())
        } else if rate == 1.0 {
            None
        } else {
            Some(super::time_panel::format_rate(rate))
        };
        let bortle_text = scene
            .visibility
            .is_enabled(Layer::LightPollution)
            .then(|| format!("Bortle {}", self.sky_quality.bortle_class));
        let details = [
            Some(format!(
                "FOV {}",
                format_angle(self.camera.field_of_view_rad)
            )),
            Some(format!("Limit {:.1}", scene.limiting_magnitude).replace('-', "−")),
            bortle_text,
            rate_text,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("   ·   ");

        div()
            .absolute()
            .left(px(PANEL_INSET_PX))
            .bottom(px(PANEL_INSET_PX))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .id("status-time")
                    .occlude()
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.primary())
                    .hover(|style| style.text_color(theme.accent()))
                    .child(format_time(
                        scene.orientation.epoch,
                        self.settings.preferences.time_format,
                    ))
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_time_panel(cx))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.0))
                    .text_size(px(11.0))
                    .text_color(theme.secondary())
                    .child(
                        div()
                            .id("status-location")
                            .occlude()
                            .cursor_pointer()
                            .hover(|style| style.text_color(theme.accent()))
                            .child(self.location_name.clone())
                            .on_click(
                                cx.listener(|view, _, _, cx| view.toggle_location_picker(cx)),
                            ),
                    )
                    .child(format!("   ·   {details}")),
            )
            .into_any_element()
    }

    fn toolbar_button(
        theme: Theme,
        icon: Icon,
        tooltip: &'static str,
        is_active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let color = if is_active {
            theme.accent()
        } else {
            theme.secondary()
        };

        div()
            .id(SharedString::from(icon.path()))
            .occlude()
            .size(px(TOOLBAR_BUTTON_PX))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.0))
            .cursor_pointer()
            .bg(if is_active {
                theme.accent_soft()
            } else {
                gpui::transparent_black()
            })
            .hover(|style| style.bg(theme.hover()))
            .child(
                svg()
                    .path(icon.path())
                    .size(px(TOOLBAR_ICON_PX))
                    .text_color(color),
            )
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tooltip, theme)).into())
            .on_click(cx.listener(move |view, _, _, cx| match icon {
                Icon::Search => {
                    view.open_search();
                    cx.notify();
                }
                Icon::Clock => view.toggle_time_panel(cx),
                Icon::Earth => view.toggle_location_picker(cx),
                Icon::Satellite => view.toggle_ground_station(cx),
                Icon::Layers => view.toggle_layers_panel(cx),
                Icon::Atmosphere => view.toggle_layer(Layer::Atmosphere, cx),
                Icon::LightPollution => view.toggle_layer(Layer::LightPollution, cx),
                Icon::Night => view.toggle_night_vision(cx),
                Icon::Help => {
                    let target = 1.0 - view.panels.help.target();

                    view.panels.help.set_target(target);
                    cx.notify();
                }
                Icon::Settings => view.toggle_settings_panel(cx),
                Icon::Play | Icon::Pause | Icon::Slower | Icon::Faster => {}
            }))
            .into_any_element()
    }

    /// A faint band behind the toolbar that keeps clicks there from reaching the sky.
    pub(super) fn header(theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("header")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEADER_HEIGHT_PX))
            .occlude()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(theme.panel().opacity(HEADER_OPACITY), 0.0),
                linear_color_stop(theme.panel().opacity(0.0), 1.0),
            ))
            .on_mouse_move(cx.listener(|view, _, _, cx| {
                if view.maybe_hover_point.take().is_some() {
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    pub(super) fn toolbar(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let groups = [
            vec![
                (Icon::Search, "Search  /", self.panels.search.target() > 0.5),
                (Icon::Clock, "Time  T", self.panels.time.target() > 0.5),
                (Icon::Earth, "Location  W", self.globe.is_open()),
                (
                    Icon::Satellite,
                    "Ground station  G",
                    self.ground_station.is_enabled,
                ),
            ],
            vec![
                (Icon::Layers, "Layers  L", self.panels.layers.target() > 0.5),
                (
                    Icon::Atmosphere,
                    "Atmosphere  7",
                    self.layers.is_enabled(Layer::Atmosphere),
                ),
                (
                    Icon::LightPollution,
                    "Light pollution  8",
                    self.layers.is_enabled(Layer::LightPollution),
                ),
                (
                    Icon::Night,
                    "Night vision  V",
                    self.night_vision.target() > 0.5,
                ),
            ],
            vec![
                (Icon::Help, "Shortcuts  ?", self.panels.help.target() > 0.5),
                (
                    Icon::Settings,
                    "Settings  ⌘,",
                    self.panels.settings.target() > 0.5,
                ),
            ],
        ];
        let group_count = groups.len();
        let children: Vec<AnyElement> = groups
            .into_iter()
            .enumerate()
            .flat_map(|(group_index, buttons)| {
                let divider = (group_index + 1 < group_count).then(|| {
                    div()
                        .w(px(1.0))
                        .h(px(TOOLBAR_ICON_PX))
                        .mx(px(5.0))
                        .bg(theme.panel_border())
                        .into_any_element()
                });

                buttons
                    .into_iter()
                    .map(|(icon, tooltip, is_active)| {
                        Self::toolbar_button(theme, icon, tooltip, is_active, cx)
                    })
                    .chain(divider)
                    .collect::<Vec<_>>()
            })
            .collect();

        div()
            .absolute()
            .top(px(10.0))
            .right(px(12.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .children(children)
            .into_any_element()
    }

    pub(super) fn search_panel(&self, theme: Theme) -> Option<AnyElement> {
        let presence = self.panels.search.value();

        if presence <= 1e-3 {
            return None;
        }

        let query = self.maybe_search_query.clone().unwrap_or_default();
        let maybe_match = self
            .search_index
            .find(&query, &self.catalogs, &self.satellites)
            .map(|object| self.object_title(object));
        let hint = match (&maybe_match, query.is_empty()) {
            (_, true) => {
                "Planets, stars, galaxies, nebulae, satellites, M31, HIP 32349 …".to_owned()
            }
            (Some(title), false) => format!("↵  {title}"),
            (None, false) => "No match".to_owned(),
        };

        Some(
            div()
                .absolute()
                .top(px(TITLEBAR_HEIGHT_PX
                    + PANEL_INSET_PX
                    + entrance_offset_px(presence)))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    panel(theme, presence)
                        .w(px(SEARCH_PANEL_WIDTH_PX))
                        .p(px(14.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    svg()
                                        .path(Icon::Search.path())
                                        .size(px(15.0))
                                        .text_color(theme.secondary()),
                                )
                                .child(
                                    div()
                                        .text_size(px(15.0))
                                        .text_color(theme.primary())
                                        .child(format!("{query}▏")),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.secondary())
                                .child(hint),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn help_panel(&self, theme: Theme) -> Option<AnyElement> {
        let presence = self.panels.help.value();

        (presence > 1e-3).then(|| {
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    panel(theme, presence)
                        .id("help")
                        .occlude()
                        .mt(px(entrance_offset_px(presence)))
                        .p(px(20.0))
                        .flex()
                        .flex_col()
                        .gap(px(7.0))
                        .children(HELP_ROWS.iter().map(|(keys, meaning)| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(24.0))
                                .text_size(px(12.0))
                                .child(
                                    div().w(px(160.0)).child(
                                        keycap(theme, *keys)
                                            .text_size(px(11.0))
                                            .text_color(theme.primary()),
                                    ),
                                )
                                .child(div().text_color(theme.secondary()).child(*meaning))
                        })),
                )
                .into_any_element()
        })
    }

    pub(super) fn error_panel(&self, theme: Theme) -> Option<AnyElement> {
        let Err(message) = &self.renderer else {
            return None;
        };

        Some(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.primary())
                .child(message.clone())
                .into_any_element(),
        )
    }
}

struct Tooltip(&'static str, Theme);

impl Render for Tooltip {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let Self(text, theme) = *self;

        div()
            .font_family(crate::ui::FONT_FAMILY)
            .px(px(7.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .bg(theme.panel())
            .border_1()
            .border_color(theme.panel_border())
            .text_size(px(11.0))
            .text_color(theme.primary())
            .child(text)
    }
}

fn floating_label(point: DVec2, text: String, color: Hsla) -> AnyElement {
    div()
        .absolute()
        .left(px(point.x as f32))
        .top(px(point.y as f32))
        .text_size(px(11.0))
        .text_color(color)
        .whitespace_nowrap()
        .child(text)
        .into_any_element()
}
