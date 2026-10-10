//! The location globe's street map: tiles for the visible area, built in the background
//! whenever the view settles somewhere new.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, div, prelude::*, px};
use stargaze_render::TextureSlot;

use super::SkyView;
use crate::{
    animation::Smoothed,
    globe::GlobeOverlays,
    map_tiles::{TileRange, build_image},
    ui::Theme,
};

const FADE_RATE_PER_SECOND: f64 = 5.0;
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(350);
const LIGHT_POLLUTION_OVERLAY_OPACITY: f32 = 1.0;
const ATTRIBUTION: &str = "© OpenStreetMap contributors · OpenMapTiles · OpenFreeMap";

pub struct StreetMap {
    maybe_shown: Option<TileRange>,
    maybe_pending: Option<TileRange>,
    opacity: Smoothed,
    last_request: Instant,
}

impl StreetMap {
    pub fn new() -> Self {
        Self {
            maybe_shown: None,
            maybe_pending: None,
            opacity: Smoothed::new(0.0, FADE_RATE_PER_SECOND),
            last_request: Instant::now(),
        }
    }

    pub fn step(&mut self, seconds: f64) -> bool {
        self.opacity.step(seconds)
    }
}

impl SkyView {
    /// Requests tiles for the globe's current view when it differs from what is shown.
    pub(super) fn update_street_map(&mut self, cx: &mut Context<Self>) {
        if !self.globe.is_open() || self.renderer.is_err() {
            return;
        }

        let layout = self
            .globe
            .layout(self.viewport.width_px, self.viewport.height_px);
        let center_latitude_rad = self.globe.center().latitude_rad;
        let desired = TileRange::for_view(
            layout.radius * self.viewport.pixel_scale,
            center_latitude_rad,
            self.visible_globe_bounds(layout),
        );
        let map = &self.street_map;
        let is_known = map.maybe_shown == Some(desired) || map.maybe_pending == Some(desired);

        if is_known
            || map.maybe_pending.is_some()
            || map.last_request.elapsed() < MIN_REQUEST_INTERVAL
        {
            return;
        }

        self.street_map.maybe_pending = Some(desired);
        self.street_map.last_request = Instant::now();

        let building = cx.background_spawn(async move { build_image(desired) });

        cx.spawn(async move |this, cx| {
            let result = building.await;

            this.update(cx, |view, cx| {
                view.street_map.maybe_pending = None;

                match result {
                    Ok(image) => {
                        if let Ok(renderer) = &view.renderer
                            && renderer
                                .borrow_mut()
                                .set_texture(TextureSlot::Map, &image.texture)
                                .is_ok()
                        {
                            view.street_map.maybe_shown = Some(image.range);
                            view.street_map.opacity.set_target(1.0);
                        }
                    }
                    Err(error) => log::warn!("street map unavailable: {error:#}"),
                }

                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn globe_overlays(&self) -> GlobeOverlays {
        GlobeOverlays {
            map_rect: self
                .street_map
                .maybe_shown
                .map_or([0.0; 4], |range| range.mercator_rect()),
            map_opacity: self.street_map.opacity.value() as f32,
            light_pollution_opacity: LIGHT_POLLUTION_OVERLAY_OPACITY,
        }
    }

    pub(super) fn map_attribution(&self, theme: Theme) -> Option<AnyElement> {
        (self.street_map.maybe_shown.is_some() && self.globe.is_visible()).then(|| {
            div()
                .absolute()
                .right(px(14.0))
                .bottom(px(10.0))
                .text_size(px(9.5))
                .text_color(theme.faint())
                .opacity(self.globe.openness() as f32)
                .child(ATTRIBUTION)
                .into_any_element()
        })
    }
}
