//! Turns time, place and view into everything a frame needs: GPU uniforms,
//! per-frame instances, and the CPU-side geometry for labels and picking.

use std::{f64::consts::TAU, sync::Arc};

use glam::{DMat3, DVec2, DVec3};
use stargaze_astro::{
    Epoch, Observer, SkyOrientation,
    catalog::{DeepSkyKind, count_brighter_than},
    minor_bodies::SolarSystemData,
    rotation::body_from_j2000,
    satellites::{HorizonFrame, Satellite, SatelliteObservation, SatelliteState},
    solar_system::{Body, BodyId, BodyState, SolarSystemEphemeris},
};
use stargaze_render::{
    BodyAppearance, BodyInstance, BodyKind, LineSegment, PickRequest, PickResult, SkyFlags,
    SkyUniforms, SurfaceTexture, scene_size,
};

use crate::{
    camera::{Camera, Projection, Viewport},
    catalogs::Catalogs,
    layers::{Layer, LayerVisibility},
    light_pollution::{DOME_SECTOR_COUNT, SkyQuality},
    satellite_categories::SatelliteHighlight,
    satellite_tracks::SatelliteTracks,
    settings::Preferences,
    terrain::HorizonProfile,
};

const POINT_ENERGY: f32 = 0.06;
const EXPOSURE: f32 = 1.0;
const BLOOM_STRENGTH: f32 = 0.045;
const REFERENCE_FIELD_OF_VIEW_DEG: f64 = 90.0;
const MAGNITUDES_PER_ZOOM_DECADE: f64 = 3.4;
const MIN_LIMITING_MAGNITUDE: f64 = 3.5;
const MAX_LIMITING_MAGNITUDE: f64 = 12.5;
const TWILIGHT_MAGNITUDE_PENALTY: f64 = 3.5;
const DAYLIGHT_MAGNITUDE_PENALTY: f64 = 5.0;
const DEEP_SKY_MAGNITUDE_ALLOWANCE: f64 = 3.0;
const CATALOG_DRAW_MARGIN_MAGNITUDES: f32 = 1.0;
const MILKY_WAY_INTENSITY: f64 = 0.022;
const MILKY_WAY_FADE_START_MAGNITUDE: f64 = 4.2;
const MILKY_WAY_FADE_END_MAGNITUDE: f64 = 6.2;
const SATELLITE_SUNLIT_COLOR: [f32; 3] = [0.84, 0.91, 1.0];
const SATELLITE_ECLIPSED_COLOR: [f32; 3] = [0.2, 0.26, 0.4];
/// Satellites of the selected ground station group.
pub const HIGHLIGHT_COLOR: [f32; 3] = [1.0, 0.76, 0.3];
const HIGHLIGHT_ECLIPSED_COLOR: [f32; 3] = [0.42, 0.3, 0.1];
const SATELLITE_MIN_VISIBILITY_MAGNITUDES: f64 = 0.6;
const SATELLITE_ECLIPSED_VISIBILITY_MAGNITUDES: f64 = 0.3;
const SATELLITE_HEADING_STEP_SECONDS: f64 = 1.0;
const TRAIL_SECONDS: f64 = 60.0;
const TRAIL_SEGMENTS: usize = 10;
const TRAIL_COLOR: [f32; 3] = [0.78, 0.86, 1.0];
const TRAIL_BRIGHTNESS: f32 = 0.045;
/// Beyond the fade, every trail continues as a barely visible path for a few minutes.
const FAINT_PATH_SECONDS: f64 = 360.0;
const FAINT_PATH_SEGMENTS: usize = 10;
const FAINT_PATH_INTENSITY: f32 = 0.003;
/// Trails are as bright as their satellite, relative to this magnitude, within limits.
const TRAIL_REFERENCE_MAGNITUDE: f64 = 2.5;
const MIN_TRAIL_BRIGHTNESS_FACTOR: f64 = 0.08;
const TRAIL_FADE_EXPONENT: f32 = 1.4;
const TRAIL_WIDTH_PX: f32 = 1.0;
const TRAIL_SCREEN_MARGIN_PX: f64 = 200.0;
const ECLIPSED_TRAIL_DIMMING: f32 = 0.35;
const GROUND_STATION_STAR_DIMMING: f64 = 0.55;
const GROUND_STATION_MILKY_WAY_DIMMING: f64 = 0.8;
const ORBIT_SEGMENTS: usize = 256;
const ORBIT_BRIGHTNESS: f32 = 0.05;
const ORBIT_WIDTH_PX: f32 = 1.0;
const EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2: f64 = 398_600.441_8;
/// Refraction lifts objects by at most about 0.6° at the horizon.
const MAX_REFRACTION_SINE: f64 = 0.011;
const PICK_RADIUS_PX: f64 = 12.0;
const PICK_BRIGHTNESS_BONUS_PX_PER_MAGNITUDE: f64 = 1.5;
const MAX_PICK_BRIGHTNESS_BONUS_PX: f64 = 8.0;
const SIDEREAL_RATE_RAD_PER_SECOND: f64 = 7.292_115e-5;
/// Satellites in Earth's shadow are faint hints; they may drift this many times further
/// between frames than sunlit ones.
const ECLIPSED_MOTION_TOLERANCE: f64 = 4.0;
const PICK_RADIUS_PX_F32: f32 = 12.0;
const TEXTURED_BODY_TINT: [f32; 3] = [1.0, 1.0, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SkyObject {
    Body(BodyId),
    Star(u32),
    DeepSky(u32),
    Satellite(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct VisibleSatellite {
    pub satellite_index: usize,
    pub observation: SatelliteObservation,
}

pub struct Scene {
    pub orientation: SkyOrientation,
    pub projection: Projection,
    pub uniforms: SkyUniforms,
    pub star_count: u32,
    /// Faint stars in view, as ranges into the catalog's zone-ordered stars.
    pub zoned_star_ranges: Vec<std::ops::Range<u32>>,
    pub deep_sky_count: u32,
    pub sprite_count: u32,
    pub bodies: Vec<BodyInstance>,
    pub lines: Vec<LineSegment>,
    pub body_states: Vec<BodyState>,
    pub satellites: Vec<VisibleSatellite>,
    pub limiting_magnitude: f64,
    pub visibility: LayerVisibility,
    pub maybe_skyline: Option<Arc<HorizonProfile>>,
}

pub struct SceneInput<'a> {
    pub camera: Camera,
    pub viewport: Viewport,
    pub visibility: LayerVisibility,
    pub sky_quality: &'a SkyQuality,
    pub night_vision: f64,
    /// 0 normally, 1 in ground station mode, where the natural sky recedes behind satellites.
    pub ground_station_emphasis: f64,
    pub catalogs: &'a Catalogs,
    pub satellites: &'a [Satellite],
    /// Satellite states for this frame; `None` while satellites are hidden.
    pub satellite_tracks: Option<&'a SatelliteTracks>,
    /// The selected satellite, whose whole orbit is drawn.
    pub maybe_selected_norad_id: Option<u64>,
    pub satellite_highlight: SatelliteHighlight<'a>,
    pub preferences: &'a Preferences,
    /// Pointer position in logical pixels, for GPU picking.
    pub pick_point: Option<DVec2>,
    /// The skyline of the surrounding terrain, when the landscape is shown.
    pub maybe_skyline: Option<&'a Arc<HorizonProfile>>,
}

/// Positions that do not depend on the camera, computed once per frame.
pub struct Ephemeris {
    pub orientation: SkyOrientation,
    pub body_states: Vec<BodyState>,
}

impl Ephemeris {
    pub fn new(
        epoch: Epoch,
        observer: Observer,
        solar_system: &mut SolarSystemEphemeris,
        data: &SolarSystemData,
    ) -> Self {
        let orientation = SkyOrientation::new(epoch, observer);

        Self {
            body_states: solar_system.states(&orientation, data),
            orientation,
        }
    }

    pub fn body_state(&self, id: BodyId) -> Option<&BodyState> {
        self.body_states.iter().find(|state| state.id == id)
    }

    pub fn sun_direction_j2000(&self) -> DVec3 {
        self.body_state(BodyId::Major(Body::Sun))
            .map_or(DVec3::X, |state| state.direction_j2000)
    }

    /// J2000 direction of any object at this moment.
    pub fn direction_j2000(
        &self,
        object: SkyObject,
        catalogs: &Catalogs,
        satellites: &[Satellite],
    ) -> Option<DVec3> {
        match object {
            SkyObject::Body(body) => self.body_state(body).map(|state| state.direction_j2000),
            SkyObject::Star(index) => catalogs
                .stars
                .get(index as usize)
                .map(|star| star_direction(star, self.orientation.epoch.years_since_j2000_tt())),
            SkyObject::DeepSky(index) => catalogs
                .deep_sky
                .get(index as usize)
                .map(|record| DVec3::from_array(record.direction_j2000.map(f64::from))),
            SkyObject::Satellite(norad_id) => satellites
                .iter()
                .find(|satellite| satellite.norad_id == norad_id)
                .and_then(|satellite| {
                    satellite.observe(&self.orientation, self.sun_direction_j2000())
                })
                .map(|observation| observation.direction_j2000),
        }
    }
}

/// The view's center in J2000 and the angle from it to the farthest screen corner.
fn view_cone(
    projection: &Projection,
    viewport: Viewport,
    orientation: &SkyOrientation,
) -> (DVec3, f64) {
    let center = projection.unproject(DVec2::new(viewport.width_px, viewport.height_px) / 2.0);
    let radius_rad = [
        DVec2::ZERO,
        DVec2::new(viewport.width_px, 0.0),
        DVec2::new(0.0, viewport.height_px),
        DVec2::new(viewport.width_px, viewport.height_px),
    ]
    .into_iter()
    .map(|corner| projection.unproject(corner).angle_between(center))
    .fold(0.0, f64::max);

    (orientation.j2000_from_horizontal_vector(center), radius_rad)
}

pub fn star_direction(star: &stargaze_astro::catalog::StarRecord, years_since_j2000: f64) -> DVec3 {
    DVec3::from_array(star.direction_at(years_since_j2000))
}

struct Illumination {
    daylight: f64,
    twilight: f64,
    sky_penalty_magnitudes: f64,
}

fn illumination(sun_altitude_deg: f64, atmosphere_opacity: f64) -> Illumination {
    Illumination {
        daylight: smoothstep(-6.0, 15.0, sun_altitude_deg) * atmosphere_opacity,
        twilight: smoothstep(-18.0, -4.0, sun_altitude_deg)
            * (1.0 - smoothstep(0.0, 10.0, sun_altitude_deg))
            * atmosphere_opacity,
        sky_penalty_magnitudes: (TWILIGHT_MAGNITUDE_PENALTY
            * smoothstep(-18.0, -4.0, sun_altitude_deg)
            + DAYLIGHT_MAGNITUDE_PENALTY * smoothstep(-6.0, 15.0, sun_altitude_deg))
            * atmosphere_opacity,
    }
}

impl Scene {
    pub fn build(ephemeris: Ephemeris, input: &SceneInput<'_>) -> Self {
        let Ephemeris {
            orientation,
            body_states,
        } = ephemeris;
        let visibility = input.visibility;
        let projection = Projection::new(
            input.camera,
            input.viewport,
            orientation.horizontal_from_j2000,
            visibility.is_enabled(Layer::Refraction),
        );
        let sun_direction_j2000 = body_states
            .iter()
            .find(|state| state.id == BodyId::Major(Body::Sun))
            .map_or(DVec3::X, |state| state.direction_j2000);
        let sun_horizontal = orientation.horizontal_from_j2000_vector(sun_direction_j2000);
        let sun_altitude_deg = sun_horizontal.z.clamp(-1.0, 1.0).asin().to_degrees();
        let atmosphere_opacity = visibility.opacity(Layer::Atmosphere);
        let light_pollution_opacity =
            visibility.opacity(Layer::LightPollution) * atmosphere_opacity;
        let Illumination {
            daylight,
            twilight,
            sky_penalty_magnitudes,
        } = illumination(sun_altitude_deg, atmosphere_opacity);
        let natural_limit = SkyQuality::pristine().naked_eye_limiting_magnitude();
        let polluted_limit = input.sky_quality.naked_eye_limiting_magnitude();
        let naked_eye_limit =
            natural_limit + (polluted_limit - natural_limit) * light_pollution_opacity;
        let zoom_gain_magnitudes = MAGNITUDES_PER_ZOOM_DECADE
            * (REFERENCE_FIELD_OF_VIEW_DEG / input.camera.field_of_view_rad.to_degrees()).log10();
        let limiting_magnitude = (naked_eye_limit + zoom_gain_magnitudes)
            .clamp(MIN_LIMITING_MAGNITUDE, MAX_LIMITING_MAGNITUDE)
            - sky_penalty_magnitudes;
        let deep_sky_limiting_magnitude = limiting_magnitude + DEEP_SKY_MAGNITUDE_ALLOWANCE;
        // Twilight and daylight fade the whole band; light pollution fades it per direction
        // in the sky shader, following the glow and its domes.
        let naked_eye_darkness = smoothstep(
            MILKY_WAY_FADE_START_MAGNITUDE,
            MILKY_WAY_FADE_END_MAGNITUDE,
            natural_limit - sky_penalty_magnitudes,
        );
        let star_magnitude_limit = limiting_magnitude as f32 + CATALOG_DRAW_MARGIN_MAGNITUDES;
        let star_zones = &input.catalogs.star_zones;
        let star_count = if visibility.is_visible(Layer::Stars) {
            count_brighter_than(&input.catalogs.stars, star_magnitude_limit)
                .min(star_zones.bright_count() as usize)
        } else {
            0
        };
        let zoned_star_ranges = if visibility.is_visible(Layer::Stars) {
            let (view_center_j2000, view_radius_rad) =
                view_cone(&projection, input.viewport, &orientation);

            star_zones.visible_ranges(
                &input.catalogs.stars,
                view_center_j2000,
                view_radius_rad,
                star_magnitude_limit,
            )
        } else {
            Vec::new()
        };
        let is_deep_sky_visible =
            visibility.is_visible(Layer::Galaxies) || visibility.is_visible(Layer::Nebulae);
        let deep_sky_count = if is_deep_sky_visible {
            count_brighter_than(
                &input.catalogs.deep_sky,
                deep_sky_limiting_magnitude as f32 + CATALOG_DRAW_MARGIN_MAGNITUDES,
            )
        } else {
            0
        };
        let horizon_frame = HorizonFrame::new(&orientation);
        let satellite_states = input
            .satellite_tracks
            .map_or(&[][..], SatelliteTracks::frame_states);
        let satellites: Vec<VisibleSatellite> = if visibility.is_visible(Layer::Satellites) {
            input
                .satellites
                .iter()
                .zip(satellite_states)
                .enumerate()
                .filter(|(satellite_index, _)| {
                    !input.satellite_highlight.is_hidden(*satellite_index)
                })
                .filter_map(|(satellite_index, (satellite, maybe_state))| {
                    let state = maybe_state.as_ref().filter(|state| {
                        horizon_frame.altitude_sine(state) > -MAX_REFRACTION_SINE
                    })?;
                    let observation =
                        satellite.observe_state(state, &orientation, sun_direction_j2000);
                    let is_above_horizon = projection
                        .apparent_horizontal(observation.direction_j2000)
                        .z
                        > 0.0;

                    is_above_horizon.then_some(VisibleSatellite {
                        satellite_index,
                        observation,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let planet_opacity = visibility.opacity(Layer::Planets) as f32;
        let planet_instances = body_states
            .iter()
            .filter(|state| visibility.is_visible(Layer::Planets) && !state.is_obscured)
            .map(|state| body_instance(state, orientation.epoch, planet_opacity));
        let satellite_opacity = visibility.opacity(Layer::Satellites) as f32;
        let later_orientation = SkyOrientation::new(
            orientation
                .epoch
                .offset_by_seconds(SATELLITE_HEADING_STEP_SECONDS),
            orientation.observer,
        );
        let satellite_instances = satellites.iter().map(|visible| {
            let heading_rad = input
                .satellites
                .get(visible.satellite_index)
                .zip(
                    satellite_states
                        .get(visible.satellite_index)
                        .copied()
                        .flatten(),
                )
                .map(|(satellite, state)| {
                    satellite.observe_state(
                        &state.advanced_by(SATELLITE_HEADING_STEP_SECONDS),
                        &later_orientation,
                        sun_direction_j2000,
                    )
                })
                .and_then(|later| {
                    screen_heading(
                        &projection,
                        visible.observation.direction_j2000,
                        later.direction_j2000,
                    )
                })
                .unwrap_or_default();

            satellite_instance(
                &visible.observation,
                limiting_magnitude,
                satellite_opacity,
                input
                    .satellite_highlight
                    .is_highlighted(visible.satellite_index),
            )
            .with_heading(heading_rad as f32)
        });
        let bodies = satellite_instances.chain(planet_instances).collect();
        let lines = input
            .satellite_tracks
            .map(|tracks| {
                let trail_opacity = (visibility.opacity(Layer::SatelliteTrails)
                    * visibility.opacity(Layer::Satellites))
                    as f32;
                let samples = if trail_opacity > 0.0 {
                    trail_samples(&horizon_frame, &orientation)
                } else {
                    Vec::new()
                };
                let trails = satellites
                    .iter()
                    .filter(|_| trail_opacity > 0.0)
                    .filter(|visible| {
                        projection
                            .project_horizontal(
                                projection.apparent_horizontal(visible.observation.direction_j2000),
                            )
                            .is_some_and(|point| {
                                projection.is_on_screen(point, TRAIL_SCREEN_MARGIN_PX)
                            })
                    })
                    .flat_map(|visible| {
                        let brightness_factor = if visible.observation.is_sunlit {
                            10_f64
                                .powf(
                                    -0.4 * (visible.observation.visual_magnitude
                                        - TRAIL_REFERENCE_MAGNITUDE),
                                )
                                .clamp(MIN_TRAIL_BRIGHTNESS_FACTOR, 1.0)
                                as f32
                        } else {
                            ECLIPSED_TRAIL_DIMMING * MIN_TRAIL_BRIGHTNESS_FACTOR as f32
                        };
                        let brightness = TRAIL_BRIGHTNESS * brightness_factor * trail_opacity;

                        satellite_trail(
                            tracks,
                            visible.satellite_index,
                            &samples,
                            &orientation,
                            (brightness, FAINT_PATH_INTENSITY * trail_opacity),
                            if input
                                .satellite_highlight
                                .is_highlighted(visible.satellite_index)
                            {
                                HIGHLIGHT_COLOR
                            } else {
                                TRAIL_COLOR
                            },
                        )
                    });
                let orbit = input
                    .maybe_selected_norad_id
                    .filter(|_| visibility.is_visible(Layer::Satellites))
                    .and_then(|norad_id| {
                        tracks
                            .satellites()
                            .iter()
                            .find(|satellite| satellite.norad_id == norad_id)
                    })
                    .map(|satellite| {
                        satellite_orbit(
                            satellite,
                            &horizon_frame,
                            &orientation,
                            ORBIT_BRIGHTNESS * visibility.opacity(Layer::Satellites) as f32,
                        )
                    })
                    .unwrap_or_default();

                trails.chain(orbit).collect()
            })
            .unwrap_or_default();
        let preferences = input.preferences;
        let output_size_px = [
            (input.viewport.width_px * input.viewport.pixel_scale).round() as u32,
            (input.viewport.height_px * input.viewport.pixel_scale).round() as u32,
        ];
        let [scene_width_px, scene_height_px] =
            scene_size(output_size_px, preferences.render_scale as f32);
        let scene_pixel_scale = f64::from(scene_height_px) / input.viewport.height_px.max(1.0);
        let dome_ratios = input
            .sky_quality
            .dome_ratios
            .map(|ratio| (ratio * light_pollution_opacity) as f32);
        let uniforms = SkyUniforms {
            horizontal_from_j2000: padded_columns(orientation.horizontal_from_j2000),
            camera_from_horizontal: padded_columns(projection.camera_from_horizontal()),
            sun_direction_horizontal: [
                sun_horizontal.x as f32,
                sun_horizontal.y as f32,
                sun_horizontal.z as f32,
                0.0,
            ],
            light_domes: dome_vectors(dome_ratios),
            viewport_size_px: [scene_width_px as f32, scene_height_px as f32],
            projection_scale_px: (projection.scale_px() * scene_pixel_scale) as f32,
            pixel_scale: scene_pixel_scale as f32,
            years_since_j2000: orientation.epoch.years_since_j2000_tt() as f32,
            limiting_magnitude: limiting_magnitude as f32,
            deep_sky_limiting_magnitude: deep_sky_limiting_magnitude as f32,
            daylight: daylight as f32,
            twilight: twilight as f32,
            exposure: EXPOSURE,
            flags: SkyFlags::empty()
                .with(
                    SkyFlags::REFRACTION,
                    visibility.is_enabled(Layer::Refraction),
                )
                .with(
                    SkyFlags::ATMOSPHERE,
                    visibility.is_visible(Layer::Atmosphere),
                )
                .with(SkyFlags::GROUND, visibility.is_enabled(Layer::Ground))
                .with(SkyFlags::TERRAIN, input.maybe_skyline.is_some())
                .bits(),
            point_energy: POINT_ENERGY * preferences.star_brightness as f32,
            star_opacity: (visibility.opacity(Layer::Stars)
                * (1.0 - GROUND_STATION_STAR_DIMMING * input.ground_station_emphasis))
                as f32,
            galaxy_opacity: (visibility.opacity(Layer::Galaxies)
                * (1.0 - input.ground_station_emphasis)) as f32,
            nebula_opacity: (visibility.opacity(Layer::Nebulae)
                * (1.0 - input.ground_station_emphasis)) as f32,
            milky_way_intensity: (MILKY_WAY_INTENSITY
                * preferences.milky_way_brightness
                * naked_eye_darkness
                * visibility.opacity(Layer::MilkyWay)
                * (1.0 - GROUND_STATION_MILKY_WAY_DIMMING * input.ground_station_emphasis))
                as f32,
            grid_opacity: visibility.opacity(Layer::Grid) as f32,
            night_vision: input.night_vision as f32,
            light_pollution: (input.sky_quality.artificial_ratio * light_pollution_opacity) as f32,
            bloom_strength: BLOOM_STRENGTH * preferences.bloom_strength as f32,
            output_size_px: output_size_px.map(|extent| extent as f32),
            render_scale: preferences.render_scale as f32,
            spike_strength: if preferences.are_diffraction_spikes_enabled {
                1.0
            } else {
                0.0
            },
            pick_point_px: input.pick_point.map_or([-1.0; 2], |point| {
                [
                    (point.x * scene_pixel_scale) as f32,
                    (point.y * scene_pixel_scale) as f32,
                ]
            }),
            pick_radius_px: PICK_RADIUS_PX_F32,
            pick_bonus_px_per_magnitude: PICK_BRIGHTNESS_BONUS_PX_PER_MAGNITUDE as f32,
        };

        Self {
            orientation,
            projection,
            uniforms,
            star_count: star_count as u32,
            zoned_star_ranges,
            deep_sky_count: deep_sky_count as u32,
            sprite_count: input.catalogs.sprites.len() as u32,
            bodies,
            lines,
            body_states,
            satellites,
            limiting_magnitude,
            visibility,
            maybe_skyline: input.maybe_skyline.cloned(),
        }
    }

    pub fn body_state(&self, id: BodyId) -> Option<&BodyState> {
        self.body_states.iter().find(|state| state.id == id)
    }

    pub fn is_ground_hiding(&self, horizontal: DVec3) -> bool {
        self.visibility.is_enabled(Layer::Ground)
            && self
                .maybe_skyline
                .as_ref()
                .map_or(horizontal.z < 0.0, |skyline| {
                    skyline.is_hiding(horizontal.x, horizontal.y, horizontal.z)
                })
    }

    /// Angular speed of the sky across the screen, in logical pixels per wall-clock second.
    pub fn sky_motion_px_per_second(&self, time_rate: f64) -> f64 {
        SIDEREAL_RATE_RAD_PER_SECOND * time_rate.abs() * self.projection.scale_px() / 2.0
    }

    /// How fast the fastest on-screen satellite crosses the screen, in logical pixels per
    /// simulated second.
    pub fn satellite_motion_px_per_second(&self) -> f64 {
        self.satellites
            .iter()
            .filter_map(|visible| {
                let horizontal = self
                    .projection
                    .apparent_horizontal(visible.observation.direction_j2000);
                let point = self.projection.project_horizontal(horizontal)?;

                let tolerance = if visible.observation.is_sunlit {
                    1.0
                } else {
                    ECLIPSED_MOTION_TOLERANCE
                };

                self.projection.is_on_screen(point, 0.0).then(|| {
                    visible.observation.angular_speed_rad_per_second
                        * self.projection.pixels_per_radian(horizontal)
                        / tolerance
                })
            })
            .fold(0.0, f64::max)
    }

    /// A GPU pick request for the stars and deep-sky objects drawn this frame.
    pub fn pick_request(&self, id: u64) -> PickRequest {
        PickRequest {
            id,
            star_count: if self.visibility.is_enabled(Layer::Stars) {
                self.star_count
            } else {
                0
            },
            deep_sky_count: self.deep_sky_count,
            is_galaxy_visible: self.visibility.is_enabled(Layer::Galaxies),
            is_nebula_visible: self.visibility.is_enabled(Layer::Nebulae),
        }
    }

    fn is_deep_sky_kind_visible(&self, kind: DeepSkyKind) -> bool {
        if kind == DeepSkyKind::Galaxy {
            self.visibility.is_enabled(Layer::Galaxies)
        } else {
            self.visibility.is_enabled(Layer::Nebulae)
        }
    }

    /// The object nearest to a pointer position, favoring brighter objects. Stars and
    /// deep-sky objects come from the GPU pick when one is available for this point.
    pub fn pick(
        &self,
        point: DVec2,
        catalogs: &Catalogs,
        satellites: &[Satellite],
        maybe_gpu_pick: Option<&PickResult>,
    ) -> Option<SkyObject> {
        let candidate = |object: SkyObject, j2000: DVec3, magnitude: f64, reach_px: f64| {
            let horizontal = self.projection.apparent_horizontal(j2000);

            if self.is_ground_hiding(horizontal) {
                return None;
            }

            let distance_px = self
                .projection
                .project_horizontal(horizontal)?
                .distance(point);
            let bonus_px = ((self.limiting_magnitude - magnitude)
                * PICK_BRIGHTNESS_BONUS_PX_PER_MAGNITUDE)
                .clamp(0.0, MAX_PICK_BRIGHTNESS_BONUS_PX);

            (distance_px <= reach_px.max(PICK_RADIUS_PX))
                .then_some((object, distance_px - bonus_px))
        };
        let body_candidates = self
            .body_states
            .iter()
            .filter(|state| self.visibility.is_enabled(Layer::Planets) && !state.is_obscured)
            .filter_map(|state| {
                let reach_px = state.angular_radius_rad
                    * self.projection.pixels_per_radian(
                        self.projection.apparent_horizontal(state.direction_j2000),
                    )
                    + PICK_RADIUS_PX / 2.0;

                candidate(
                    SkyObject::Body(state.id),
                    state.direction_j2000,
                    state.visual_magnitude.min(self.limiting_magnitude),
                    reach_px,
                )
            });
        let satellite_candidates = self
            .satellites
            .iter()
            .filter(|_| self.visibility.is_enabled(Layer::Satellites))
            .filter_map(|visible| {
                let satellite = satellites.get(visible.satellite_index)?;

                candidate(
                    SkyObject::Satellite(satellite.norad_id),
                    visible.observation.direction_j2000,
                    visible
                        .observation
                        .visual_magnitude
                        .min(self.limiting_magnitude),
                    PICK_RADIUS_PX,
                )
            });
        let years = self.orientation.epoch.years_since_j2000_tt();
        let zoned_star_candidates = self
            .zoned_star_ranges
            .iter()
            .cloned()
            .flatten()
            .filter_map(|zone_ordered_index| catalogs.star_zones.catalog_index(zone_ordered_index))
            .filter_map(|index| {
                let star = catalogs.stars.get(index as usize)?;

                candidate(
                    SkyObject::Star(index),
                    star_direction(star, years),
                    f64::from(star.magnitude()),
                    PICK_RADIUS_PX,
                )
            });

        if let Some(gpu_pick) = maybe_gpu_pick {
            let gpu_candidates = gpu_pick
                .star
                .map(|candidate| {
                    (
                        SkyObject::Star(candidate.index),
                        f64::from(candidate.score_px),
                    )
                })
                .into_iter()
                .chain(gpu_pick.deep_sky.map(|candidate| {
                    (
                        SkyObject::DeepSky(candidate.index),
                        f64::from(candidate.score_px),
                    )
                }));

            return body_candidates
                .chain(satellite_candidates)
                .chain(zoned_star_candidates)
                .chain(gpu_candidates)
                .min_by(|(_, left_score), (_, right_score)| left_score.total_cmp(right_score))
                .map(|(object, _)| object);
        }

        let star_candidates = catalogs
            .stars
            .iter()
            .take(self.star_count as usize)
            .zip(0_u32..)
            .filter(|_| self.visibility.is_enabled(Layer::Stars))
            .filter_map(|(star, index)| {
                candidate(
                    SkyObject::Star(index),
                    star_direction(star, years),
                    f64::from(star.magnitude()),
                    PICK_RADIUS_PX,
                )
            });
        let deep_sky_candidates = catalogs
            .deep_sky
            .iter()
            .take(self.deep_sky_count as usize)
            .zip(0_u32..)
            .filter(|(record, _)| self.is_deep_sky_kind_visible(record.kind()))
            .filter_map(|(record, index)| {
                let direction = DVec3::from_array(record.direction_j2000.map(f64::from));
                let reach_px = f64::from(record.major_axis_rad) / 2.0
                    * self
                        .projection
                        .pixels_per_radian(self.projection.apparent_horizontal(direction));

                candidate(
                    SkyObject::DeepSky(index),
                    direction,
                    f64::from(record.magnitude) - DEEP_SKY_MAGNITUDE_ALLOWANCE,
                    reach_px,
                )
            });

        body_candidates
            .chain(satellite_candidates)
            .chain(star_candidates)
            .chain(zoned_star_candidates)
            .chain(deep_sky_candidates)
            .min_by(|(_, left_score), (_, right_score)| left_score.total_cmp(right_score))
            .map(|(object, _)| object)
    }
}

fn polyline(
    points: &[(DVec3, f32)],
    color: [f32; 3],
    brightness: f32,
    width_px: f32,
) -> Vec<LineSegment> {
    points
        .windows(2)
        .filter_map(|pair| match pair {
            [(start, start_alpha), (end, end_alpha)] => Some(LineSegment {
                start: start.as_vec3().to_array(),
                start_alpha: *start_alpha,
                end: end.as_vec3().to_array(),
                end_alpha: *end_alpha,
                color: color.map(|channel| channel * brightness),
                width_px,
            }),
            _ => None,
        })
        .collect()
}

/// One sample along every satellite's trail: when it was, the observer's horizon at that
/// moment, and how much of the head and faint intensities it carries.
struct TrailSample {
    epoch: Epoch,
    horizon_frame: HorizonFrame,
    head_weight: f32,
    faint_weight: f32,
}

/// Samples shared by all trails this frame: a bright stretch fading from the satellite,
/// then a constant faint path so trails read as orbits rather than shooting stars. The
/// horizon frames are computed once here instead of once per satellite.
fn trail_samples(horizon_frame: &HorizonFrame, orientation: &SkyOrientation) -> Vec<TrailSample> {
    let fade = (0..=TRAIL_SEGMENTS).map(|segment| {
        let fraction = segment as f32 / TRAIL_SEGMENTS as f32;
        let head_weight = (1.0 - fraction).powf(TRAIL_FADE_EXPONENT);

        (
            TRAIL_SECONDS * f64::from(fraction),
            head_weight,
            1.0 - head_weight,
        )
    });
    let faint = (1..=FAINT_PATH_SEGMENTS).map(|segment| {
        let seconds_ago = TRAIL_SECONDS
            + (FAINT_PATH_SECONDS - TRAIL_SECONDS) * segment as f64 / FAINT_PATH_SEGMENTS as f64;
        let faint_weight = if segment == FAINT_PATH_SEGMENTS {
            0.0
        } else {
            1.0
        };

        (seconds_ago, 0.0, faint_weight)
    });

    fade.chain(faint)
        .map(|(seconds_ago, head_weight, faint_weight)| TrailSample {
            epoch: orientation.epoch.offset_by_seconds(-seconds_ago),
            horizon_frame: horizon_frame.advanced_by(-seconds_ago),
            head_weight,
            faint_weight,
        })
        .collect()
}

fn satellite_trail(
    tracks: &SatelliteTracks,
    satellite_index: usize,
    samples: &[TrailSample],
    orientation: &SkyOrientation,
    (head_intensity, faint_intensity): (f32, f32),
    color: [f32; 3],
) -> Vec<LineSegment> {
    let head_intensity = head_intensity.max(faint_intensity);
    let points: Vec<(DVec3, f32)> = samples
        .iter()
        .filter_map(|sample| {
            let state = tracks.state_at(satellite_index, sample.epoch)?;
            let horizontal = sample.horizon_frame.horizontal(&state);

            Some((
                orientation.j2000_from_horizontal_vector(horizontal),
                head_intensity * sample.head_weight + faint_intensity * sample.faint_weight,
            ))
        })
        .collect();

    polyline(&points, color, 1.0, TRAIL_WIDTH_PX)
}

/// One full revolution centered on now; only the part above the horizon shows.
fn satellite_orbit(
    satellite: &Satellite,
    horizon_frame: &HorizonFrame,
    orientation: &SkyOrientation,
    brightness: f32,
) -> Vec<LineSegment> {
    let Some(period_seconds) = satellite
        .state_at(orientation.epoch)
        .and_then(|state| orbital_period_seconds(&state))
    else {
        return Vec::new();
    };
    let points: Vec<(DVec3, f32)> = (0..=ORBIT_SEGMENTS)
        .filter_map(|segment| {
            let offset_seconds = period_seconds * (segment as f64 / ORBIT_SEGMENTS as f64 - 0.5);
            let state = satellite.state_at(orientation.epoch.offset_by_seconds(offset_seconds))?;
            let horizontal = horizon_frame.advanced_by(offset_seconds).horizontal(&state);

            Some((orientation.j2000_from_horizontal_vector(horizontal), 1.0))
        })
        .collect();

    polyline(&points, TRAIL_COLOR, brightness, ORBIT_WIDTH_PX)
}

/// Period of the osculating orbit, from the vis-viva equation.
fn orbital_period_seconds(state: &SatelliteState) -> Option<f64> {
    let radius_km = state.position_km.length();
    let speed_squared = state.velocity_km_per_second.length_squared();
    let inverse_semi_major_axis =
        2.0 / radius_km - speed_squared / EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2;

    (inverse_semi_major_axis > 0.0).then(|| {
        TAU * (inverse_semi_major_axis.powi(-3) / EARTH_GRAVITATIONAL_PARAMETER_KM3_PER_S2).sqrt()
    })
}

fn appearance(id: BodyId, opacity: f32) -> BodyAppearance {
    let (kind, surface) = match id {
        BodyId::Major(Body::Sun) => (BodyKind::Sun, SurfaceTexture::None),
        BodyId::Major(Body::Moon) => (BodyKind::Moon, SurfaceTexture::Moon),
        BodyId::Major(Body::Mercury) => (BodyKind::Planet, SurfaceTexture::Planet(0)),
        BodyId::Major(Body::Venus) => (BodyKind::Planet, SurfaceTexture::Planet(1)),
        BodyId::Major(Body::Mars) => (BodyKind::Planet, SurfaceTexture::Planet(2)),
        BodyId::Major(Body::Jupiter) => (BodyKind::Planet, SurfaceTexture::Planet(3)),
        BodyId::Major(Body::Saturn) => (BodyKind::Planet, SurfaceTexture::Planet(4)),
        BodyId::Major(Body::Uranus) => (BodyKind::Planet, SurfaceTexture::Planet(5)),
        BodyId::Major(Body::Neptune) => (BodyKind::Planet, SurfaceTexture::Planet(6)),
        BodyId::Moon(_) | BodyId::MinorPlanet(_) => (BodyKind::Planet, SurfaceTexture::None),
    };

    BodyAppearance {
        kind,
        color: if surface == SurfaceTexture::None {
            id.albedo_color()
        } else {
            TEXTURED_BODY_TINT
        },
        surface,
        has_rings: id == BodyId::Major(Body::Saturn),
        opacity,
    }
}

fn body_instance(state: &BodyState, epoch: Epoch, opacity: f32) -> BodyInstance {
    let rotation = match state.id {
        BodyId::Major(body) => body_from_j2000(body, epoch).transpose(),
        BodyId::Moon(_) | BodyId::MinorPlanet(_) => DMat3::IDENTITY,
    }
    .to_cols_array_2d()
    .map(|column| column.map(|value| value as f32));

    BodyInstance::new(
        &appearance(state.id, opacity),
        state.direction_j2000.as_vec3().to_array(),
        state.visual_magnitude as f32,
        state.angular_radius_rad as f32,
        state.sun_direction_j2000.as_vec3().to_array(),
        rotation,
    )
}

fn satellite_instance(
    observation: &SatelliteObservation,
    limiting_magnitude: f64,
    opacity: f32,
    is_highlighted: bool,
) -> BodyInstance {
    let (magnitude, color) = match (observation.is_sunlit, is_highlighted) {
        (true, false) => (
            observation
                .visual_magnitude
                .min(limiting_magnitude - SATELLITE_MIN_VISIBILITY_MAGNITUDES),
            SATELLITE_SUNLIT_COLOR,
        ),
        (true, true) => (
            observation
                .visual_magnitude
                .min(limiting_magnitude - SATELLITE_MIN_VISIBILITY_MAGNITUDES),
            HIGHLIGHT_COLOR,
        ),
        (false, false) => (
            limiting_magnitude - SATELLITE_ECLIPSED_VISIBILITY_MAGNITUDES,
            SATELLITE_ECLIPSED_COLOR,
        ),
        (false, true) => (
            limiting_magnitude - SATELLITE_ECLIPSED_VISIBILITY_MAGNITUDES,
            HIGHLIGHT_ECLIPSED_COLOR,
        ),
    };

    BodyInstance::new(
        &BodyAppearance {
            kind: BodyKind::Point,
            color,
            surface: SurfaceTexture::None,
            has_rings: false,
            opacity,
        },
        observation.direction_j2000.as_vec3().to_array(),
        magnitude as f32,
        0.0,
        [0.0; 3],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    )
}

/// Direction of motion on screen, counter-clockwise from screen right, y up.
fn screen_heading(projection: &Projection, from_j2000: DVec3, to_j2000: DVec3) -> Option<f64> {
    let from = projection.project_horizontal(projection.apparent_horizontal(from_j2000))?;
    let to = projection.project_horizontal(projection.apparent_horizontal(to_j2000))?;
    let delta = to - from;

    (delta.length_squared() > 0.0).then(|| (-delta.y).atan2(delta.x))
}

fn dome_vectors(ratios: [f32; DOME_SECTOR_COUNT]) -> [[f32; 4]; 4] {
    std::array::from_fn(|group| {
        std::array::from_fn(|lane| ratios.get(group * 4 + lane).copied().unwrap_or_default())
    })
}

fn padded_columns(matrix: DMat3) -> [[f32; 4]; 3] {
    matrix
        .to_cols_array_2d()
        .map(|[x, y, z]| [x as f32, y as f32, z as f32, 0.0])
}

pub fn smoothstep(edge_low: f64, edge_high: f64, value: f64) -> f64 {
    let normalized = ((value - edge_low) / (edge_high - edge_low)).clamp(0.0, 1.0);

    normalized * normalized * (3.0 - 2.0 * normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daylight_hides_faint_stars() {
        let night = illumination(-30.0, 1.0);
        let noon = illumination(40.0, 1.0);

        assert_eq!(night.sky_penalty_magnitudes, 0.0);
        assert!(noon.sky_penalty_magnitudes > 8.0);
        assert_eq!(illumination(40.0, 0.0).daylight, 0.0);
    }

    #[test]
    fn dome_sectors_pack_into_vectors() {
        let ratios: [f32; DOME_SECTOR_COUNT] = std::array::from_fn(|index| index as f32);
        let [_, second, _, last] = dome_vectors(ratios);

        assert_eq!(second, [4.0, 5.0, 6.0, 7.0]);
        assert_eq!(last, [12.0, 13.0, 14.0, 15.0]);
    }
}
