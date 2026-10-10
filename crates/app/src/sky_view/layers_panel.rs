//! Layer switches. Each knob glides with the fade of the layer it controls.

use gpui::{AnyElement, Context, ElementId, SharedString, div, prelude::*, px};

use super::SkyView;
use crate::{
    layers::{Layer, LayerSection},
    ui::{Theme, entrance_offset_px, keycap, panel, section_title, switch},
};

const PANEL_WIDTH_PX: f32 = 284.0;
const PANEL_TOP_PX: f32 = 48.0;
const PANEL_INSET_PX: f32 = 12.0;
const SECTIONS: [(LayerSection, &str); 3] = [
    (LayerSection::Sky, "Sky"),
    (LayerSection::Environment, "Environment"),
    (LayerSection::Display, "Display"),
];

impl SkyView {
    fn layer_row(
        &self,
        theme: Theme,
        layer: Layer,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let visibility = self.layer_fades.visibility();

        toggle_row(
            theme,
            ElementId::Name(SharedString::from(format!("layer-{layer:?}"))),
            layer.label(),
            layer.shortcut(),
            visibility.opacity(layer),
        )
        .on_click(cx.listener(move |view, _, _, cx| view.toggle_layer(layer, cx)))
    }

    pub(super) fn layers_panel(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let presence = self.panels.layers.value();

        if presence <= 1e-3 {
            return None;
        }

        let sections = SECTIONS.map(|(section, title)| {
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .px(px(8.0))
                        .pb(px(4.0))
                        .child(section_title(theme, title)),
                )
                .children(
                    Layer::ALL
                        .into_iter()
                        .filter(|layer| layer.section() == section && !layer.is_in_toolbar())
                        .map(|layer| self.layer_row(theme, layer, cx)),
                )
        });

        Some(
            panel(theme, presence)
                .id("layers-panel")
                .occlude()
                .absolute()
                .right(px(PANEL_INSET_PX))
                .top(px(PANEL_TOP_PX + entrance_offset_px(presence)))
                .w(px(PANEL_WIDTH_PX))
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .children(sections)
                .into_any_element(),
        )
    }
}

fn toggle_row(
    theme: Theme,
    id: ElementId,
    label: &'static str,
    shortcut: Option<&'static str>,
    position: f64,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(7.0))
        .cursor_pointer()
        .hover(|style| style.bg(theme.hover()))
        .child(
            div()
                .text_size(px(12.5))
                .text_color(theme.primary())
                .child(label),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .children(shortcut.map(|key| keycap(theme, key)))
                .child(switch(theme, position)),
        )
}
