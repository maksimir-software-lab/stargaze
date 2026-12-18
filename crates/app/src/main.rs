//! stargaze: a minimal, fast planetarium for macOS.

mod animation;
mod camera;
mod catalogs;
mod clock;
mod describe;
mod globe;
mod image_credits;
mod layers;
mod light_pollution;
mod location;
mod map_tiles;
mod native_view;
mod network;
mod places;
mod satellite_feed;
mod satellite_tracks;
mod scene;
mod search;
mod settings;
mod sky_view;
mod terrain;
mod texture_loader;
mod ui;

use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use gpui::{
    App, AppContext, Bounds, Menu, MenuItem, SharedString, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, point, px, size,
};
use stargaze_astro::Epoch;
use stargaze_render::{SkyRenderer, StaticAssets, TextureSlot};

use crate::{
    catalogs::Catalogs,
    native_view::NativeSkyView,
    settings::Settings,
    sky_view::{Quit, SkyView, SkyViewOptions},
    ui::IconAssets,
};

const DEFAULT_WINDOW_WIDTH_PX: f32 = 1_280.0;
const DEFAULT_WINDOW_HEIGHT_PX: f32 = 820.0;
/// Small enough for half a laptop screen, large enough for onboarding and the compass.
const MIN_WINDOW_WIDTH_PX: f32 = 720.0;
const MIN_WINDOW_HEIGHT_PX: f32 = 520.0;
const TRAFFIC_LIGHT_INSET_PX: f32 = 14.0;

#[derive(Parser)]
#[command(version, about)]
struct Arguments {
    /// Observer latitude in degrees, north positive. Defaults to the system time zone's location.
    #[arg(long, allow_hyphen_values = true, requires = "longitude")]
    latitude: Option<f64>,
    /// Observer longitude in degrees, east positive.
    #[arg(long, allow_hyphen_values = true, requires = "latitude")]
    longitude: Option<f64>,
    /// Observer elevation above sea level in meters.
    #[arg(long, default_value_t = 0.0)]
    elevation: f64,
    /// Vertical field of view at startup, in degrees.
    #[arg(long, default_value_t = 75.0)]
    field_of_view: f64,
    /// `CelesTrak` groups to show, for example `visual`, `stations`, `starlink`, `active`.
    /// `CelesTrak` groups to load; defaults to the groups chosen in settings.
    #[arg(long, value_delimiter = ',')]
    satellite_groups: Option<Vec<String>>,
    /// Start at this moment instead of now, e.g. `2026-12-24T22:00:00+01:00`.
    #[arg(long)]
    time: Option<jiff::Timestamp>,
    /// Select and follow an object at startup, e.g. `Saturn`, `M31`, `ISS`.
    #[arg(long)]
    target: Option<String>,
    /// Never touch the network; use cached satellite data only.
    #[arg(long)]
    offline: bool,
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let arguments = Arguments::parse();
    let settings = Settings::load();
    let location = location::resolve(
        arguments.latitude,
        arguments.longitude,
        arguments.elevation,
        settings.location.as_ref(),
    );
    let catalogs = Arc::new(Catalogs::load()?);

    gpui_platform::application()
        .with_assets(IconAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(sky_view::key_bindings());
            cx.on_action(sky_view::quit);
            cx.set_menus(vec![
                Menu::new("stargaze").items([MenuItem::action("Quit stargaze", Quit)]),
            ]);

            let bounds = Bounds::centered(
                None,
                size(px(DEFAULT_WINDOW_WIDTH_PX), px(DEFAULT_WINDOW_HEIGHT_PX)),
                cx,
            );
            let window_options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("stargaze".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(
                        px(TRAFFIC_LIGHT_INSET_PX),
                        px(TRAFFIC_LIGHT_INSET_PX),
                    )),
                }),
                window_background: WindowBackgroundAppearance::Transparent,
                window_min_size: Some(size(px(MIN_WINDOW_WIDTH_PX), px(MIN_WINDOW_HEIGHT_PX))),
                ..Default::default()
            };
            let satellite_groups = arguments
                .satellite_groups
                .clone()
                .unwrap_or_else(|| settings.preferences.satellite_groups.clone());
            let is_offline = arguments.offline;

            network::set_offline(is_offline);
            let options = SkyViewOptions {
                observer: location.observer,
                location_name: location.description.clone(),
                initial_field_of_view_rad: arguments.field_of_view.to_radians(),
                maybe_start_epoch: arguments.time.map(|timestamp| {
                    Epoch::from_unix_seconds(timestamp.as_microsecond() as f64 / 1e6)
                }),
                maybe_target: arguments.target.clone(),
                settings: settings.clone(),
            };
            let catalogs = catalogs.clone();
            let window_handle = cx.open_window(window_options, move |window, cx| {
                let renderer = create_renderer(window, &catalogs.renderer_assets());

                cx.new(|cx| SkyView::new(renderer, catalogs, options, window, cx))
            });

            let Ok(window_handle) = window_handle else {
                log::error!("could not open the main window");
                cx.quit();
                return;
            };

            cx.spawn(async move |cx| {
                let satellites = cx
                    .background_executor()
                    .spawn(async move { satellite_feed::load(&satellite_groups, is_offline) })
                    .await;

                window_handle
                    .update(cx, |view, _, cx| view.set_satellites(satellites, cx))
                    .ok();
            })
            .detach();

            cx.on_window_closed(|cx, _| cx.quit()).detach();
            cx.activate(true);
        });

    Ok(())
}

fn create_renderer(
    window: &gpui::Window,
    assets: &StaticAssets<'_>,
) -> Result<(NativeSkyView, SkyRenderer), SharedString> {
    let native_view = NativeSkyView::install_below(window)
        .map_err(|error| SharedString::from(format!("{error:#}")))?;
    let (display_handle, window_handle) = native_view.raw_handles();
    let viewport_size = window.viewport_size();
    let scale_factor = window.scale_factor();
    let size_px = [
        (f32::from(viewport_size.width) * scale_factor).round() as u32,
        (f32::from(viewport_size.height) * scale_factor).round() as u32,
    ];
    // SAFETY: the native view is stored next to the renderer and dropped after it.
    let mut renderer = unsafe { SkyRenderer::new(display_handle, window_handle, size_px, assets) }
        .map_err(|error| {
            SharedString::from(format!("Could not start the GPU renderer: {error}"))
        })?;

    let sprites = texture_loader::load_sprites()
        .map_err(|error| SharedString::from(format!("Could not load deep-sky images: {error}")))?;
    renderer
        .set_texture(TextureSlot::Sprites, &sprites)
        .map_err(|error| {
            SharedString::from(format!("Could not upload deep-sky images: {error}"))
        })?;

    Ok((native_view, renderer))
}
