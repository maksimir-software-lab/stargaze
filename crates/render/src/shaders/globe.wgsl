override ENCODE_SRGB: bool = true;

struct Globe {
    view_from_earth: mat3x3<f32>,
    sun_direction_earth: vec4<f32>,
    center_px: vec2<f32>,
    radius_px: f32,
    opacity: f32,
    scrim_opacity: f32,
    marker_latitude: f32,
    marker_longitude: f32,
    marker_opacity: f32,
    map_rect: vec4<f32>,
    map_opacity: f32,
    light_pollution_opacity: f32,
};

@group(1) @binding(0) var<uniform> globe: Globe;
@group(1) @binding(1) var earth: texture_2d<f32>;
@group(1) @binding(2) var map_tiles: texture_2d<f32>;

const MAX_MERCATOR_LATITUDE: f32 = 1.4844222;
const NIGHT_LIGHTING: f32 = 0.34;
const DAY_LIGHTING: f32 = 3.0;
// Skyglow spreads far beyond the lights themselves; sampling a coarser mip blurs them
// into a light pollution field.
const LIGHT_POLLUTION_BLUR_LEVELS: f32 = 3.5;
const LIGHT_POLLUTION_ALPHA: f32 = 0.42;

// Dark sky to bright city: navy, teal, green, yellow, orange, red, near white.
fn light_pollution_color(level: f32) -> vec3<f32> {
    let stops = array<vec3<f32>, 7>(
        vec3<f32>(0.02, 0.03, 0.12),
        vec3<f32>(0.0, 0.18, 0.3),
        vec3<f32>(0.05, 0.4, 0.1),
        vec3<f32>(0.6, 0.55, 0.02),
        vec3<f32>(0.75, 0.25, 0.02),
        vec3<f32>(0.7, 0.03, 0.03),
        vec3<f32>(0.9, 0.85, 0.9),
    );
    let position = clamp(level, 0.0, 1.0) * 6.0;
    let index = u32(min(floor(position), 5.0));

    return mix(stops[index], stops[index + 1u], position - f32(index));
}

const OCEAN: vec3<f32> = vec3<f32>(0.0042, 0.0042, 0.0045);
const LAND: vec3<f32> = vec3<f32>(0.013, 0.013, 0.014);
const COASTLINE: vec3<f32> = vec3<f32>(0.13, 0.13, 0.14);
const CITY_LIGHTS: vec3<f32> = vec3<f32>(0.85, 0.85, 0.82);
const GRATICULE: vec3<f32> = vec3<f32>(0.026, 0.026, 0.028);
const RIM: vec3<f32> = vec3<f32>(0.42, 0.42, 0.45);
const MARKER: vec3<f32> = vec3<f32>(0.95, 0.95, 0.95);
const EARTH_TEXTURE_WIDTH: f32 = 4096.0;
const GRATICULE_STEP: f32 = 0.261799;
const NIGHT_VISION_TINT: vec3<f32> = vec3<f32>(1.0, 0.035, 0.0);

@vertex
fn vertex_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    return fullscreen_position(vertex_index);
}

fn earth_direction(latitude: f32, longitude: f32) -> vec3<f32> {
    return vec3<f32>(cos(latitude) * cos(longitude), cos(latitude) * sin(longitude), sin(latitude));
}

fn encode(linear: vec3<f32>) -> vec3<f32> {
    if !ENCODE_SRGB {
        return linear;
    }

    let clamped = clamp(linear, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - 0.055;

    return select(high, low, clamped <= vec3<f32>(0.0031308));
}

fn line(distance: f32, width: f32) -> f32 {
    return 1.0 - smoothstep(width * 0.5, width * 0.5 + 1.0, distance);
}

@fragment
fn fragment_main(@builtin(position) fragment_position: vec4<f32>) -> @location(0) vec4<f32> {
    let offset = (fragment_position.xy - globe.center_px) / globe.radius_px;
    let radius = length(offset);
    let pixel = 1.0 / globe.radius_px;
    let scrim = vec4<f32>(0.0, 0.0, 0.0, globe.scrim_opacity);
    let rim_glow = RIM * exp(-max(radius - 1.0, 0.0) * 22.0) * 0.12 * step(1.0, radius);

    if radius > 1.0 + pixel {
        let color = mix(rim_glow, NIGHT_VISION_TINT * luminance(rim_glow), sky.night_vision);

        let alpha = max(scrim.a, luminance(rim_glow) * globe.opacity);

        return vec4<f32>(encode(color) * globe.opacity, alpha);
    }

    let view_normal = vec3<f32>(offset.x, -offset.y, sqrt(max(1.0 - radius * radius, 0.0)));
    let normal = transpose(globe.view_from_earth) * view_normal;
    let latitude = asin(clamp(normal.z, -1.0, 1.0));
    let longitude = atan2(normal.y, normal.x);
    let uv = vec2<f32>(fract(0.5 + longitude / TAU), 0.5 - latitude / PI);
    let texels_per_pixel = EARTH_TEXTURE_WIDTH / TAU * pixel / max(view_normal.z, 0.15);
    let earth_sample = textureSampleLevel(earth, repeat_sampler, uv, max(log2(texels_per_pixel), 0.0)).rg;
    let coast_distance_px = abs(earth_sample.r - 0.5) * 2.0 * 8.0 / (texels_per_pixel * 2.0);
    let land = smoothstep(0.47, 0.53, earth_sample.r);
    let sun_height = dot(normal, globe.sun_direction_earth.xyz);
    let daylight = smoothstep(-0.06, 0.12, sun_height);
    let graticule_latitude = abs(latitude - round(latitude / GRATICULE_STEP) * GRATICULE_STEP) * globe.radius_px;
    let graticule_longitude = abs(longitude - round(longitude / GRATICULE_STEP) * GRATICULE_STEP) * cos(latitude) * globe.radius_px;
    let graticule = max(line(graticule_latitude, 0.6), line(graticule_longitude, 0.6)) * view_normal.z;
    let lights = pow(earth_sample.g, 1.6) * (1.0 - daylight * 0.85);
    let marker_direction = earth_direction(globe.marker_latitude, globe.marker_longitude);
    // Chord length, not acos: acos loses all precision for nearby points at deep zoom.
    let marker_distance = length(normal - marker_direction) * globe.radius_px;
    let marker = (line(marker_distance, 7.0) + 0.35 * line(abs(marker_distance - 11.0), 1.2)) * globe.marker_opacity;
    let shading = 0.55 + 0.45 * view_normal.z;
    // Night is clearly darker than day.
    let lighting = shading * mix(NIGHT_LIGHTING, DAY_LIGHTING, daylight);
    let mercator_latitude = clamp(latitude, -MAX_MERCATOR_LATITUDE, MAX_MERCATOR_LATITUDE);
    let mercator = vec2<f32>(
        fract(0.5 + longitude / TAU - globe.map_rect.x),
        0.5 - log(tan(PI / 4.0 + mercator_latitude / 2.0)) / TAU - globe.map_rect.y,
    );
    let map_uv = mercator / max(globe.map_rect.zw, vec2<f32>(1e-9));
    let is_on_map = all(map_uv >= vec2<f32>(0.0)) && all(map_uv <= vec2<f32>(1.0))
        && abs(latitude) < MAX_MERCATOR_LATITUDE;
    let map_sample = textureSampleLevel(map_tiles, clamp_sampler, map_uv, 0.0);
    let map_weight = select(0.0, globe.map_opacity * map_sample.a, is_on_map);
    let light_pollution_sample = textureSampleLevel(
        earth,
        repeat_sampler,
        uv,
        max(log2(texels_per_pixel), 0.0) + LIGHT_POLLUTION_BLUR_LEVELS,
    ).g;
    let light_pollution_alpha = LIGHT_POLLUTION_ALPHA * globe.light_pollution_opacity
        * smoothstep(0.01, 0.1, light_pollution_sample);
    var color = mix(mix(OCEAN, LAND, land), map_sample.rgb, map_weight) * lighting;

    color = color + GRATICULE * graticule * (1.0 - 0.6 * map_weight);
    color = mix(color, COASTLINE * shading, line(coast_distance_px, 0.9) * 0.6 * (1.0 - map_weight));
    color = mix(color, light_pollution_color(sqrt(light_pollution_sample)) * lighting, light_pollution_alpha);
    color = color + CITY_LIGHTS * lights * mix(0.9, 0.5, map_weight);
    color = color + RIM * pow(1.0 - view_normal.z, 3.0) * 0.12;
    color = mix(color, MARKER, clamp(marker, 0.0, 1.0));

    let tinted = mix(color, NIGHT_VISION_TINT * luminance(color) * 1.4, sky.night_vision);
    let edge = 1.0 - smoothstep(1.0 - pixel, 1.0 + pixel, radius);

    let alpha = mix(scrim.a, 1.0, edge * globe.opacity);

    return vec4<f32>(encode(tinted) * globe.opacity * edge, alpha);
}
