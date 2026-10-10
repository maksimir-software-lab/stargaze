@group(0) @binding(3) var milky_way: texture_2d<f32>;

const NIGHT_ZENITH: vec3<f32> = vec3<f32>(0.0006, 0.0008, 0.0016);
const NIGHT_HORIZON: vec3<f32> = vec3<f32>(0.0016, 0.0019, 0.0027);
const DAY_ZENITH: vec3<f32> = vec3<f32>(0.11, 0.26, 0.68);
const DAY_HORIZON: vec3<f32> = vec3<f32>(0.5, 0.64, 0.86);
const TWILIGHT_GLOW: vec3<f32> = vec3<f32>(1.0, 0.42, 0.14);
const TWILIGHT_ZENITH: vec3<f32> = vec3<f32>(0.022, 0.038, 0.1);
const LIGHT_POLLUTION_COLOR: vec3<f32> = vec3<f32>(0.95, 0.84, 0.72);
const DOME_HEIGHT: f32 = 0.14;
// The dark-adapted eye compresses bright skyglow; this keeps Bortle 7 to 9 skies legible.
const LIGHT_POLLUTION_COMPRESSION: f32 = 0.65;
// The Milky Way's share of its pristine contrast, against sky glow relative to the natural
// sky, over which it fades out: about half at Bortle 4, faint overhead at Bortle 5, gone by 7.
const MILKY_WAY_CONTRAST_LOST: f32 = 0.04;
const MILKY_WAY_CONTRAST_FULL: f32 = 0.5;
const NIGHT_GROUND: vec3<f32> = vec3<f32>(0.0007, 0.0007, 0.0008);
const DAY_GROUND: vec3<f32> = vec3<f32>(0.009, 0.0095, 0.011);
const TERRAIN_SHADE: f32 = 0.85;
const TERRAIN_HAZE_STRENGTH: f32 = 0.55;
// Sine of altitude below the crest over which a ridge fades out of the haze.
const TERRAIN_HAZE_DEPTH: f32 = 0.02;
const HORIZON_LINE: vec3<f32> = vec3<f32>(0.016, 0.018, 0.022);
const HORIZON_LINE_WIDTH_PX: f32 = 1.25;
const GRID_COLOR: vec3<f32> = vec3<f32>(0.0065, 0.0075, 0.0095);
const GRID_EYE_HEIGHT: f32 = 1.7;
const GRID_CELL_SIZE: f32 = 2.0;
const GRID_LINE_WIDTH_PX: f32 = 0.8;
const MILKY_WAY_TEXTURE_WIDTH: f32 = 4096.0;
const MILKY_WAY_CONTRAST: f32 = 0.8;

// Rows of the IAU rotation from J2000 equatorial to galactic coordinates.
const GALACTIC_FROM_EQUATORIAL: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(-0.0548755604, 0.4941094279, -0.8676661490),
    vec3<f32>(-0.8734370902, -0.4448296300, -0.1980763734),
    vec3<f32>(-0.4838350155, 0.7469822445, 0.4559837762),
);

@vertex
fn vertex_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    return fullscreen_position(vertex_index);
}

fn atmosphere(direction: vec3<f32>) -> vec3<f32> {
    let sun = sky.sun_direction_horizontal.xyz;
    let elevation = max(direction.z, 0.0);
    let horizon_weight = pow(1.0 - elevation, 3.0);
    let sun_angle = acos(clamp(dot(direction, sun), -1.0, 1.0));
    let aureole = 1.0 + 2.5 * exp(-sun_angle * 4.0) + 12.0 * exp(-sun_angle * 40.0);
    let day = mix(DAY_ZENITH, DAY_HORIZON, horizon_weight) * aureole;
    let night = mix(NIGHT_ZENITH, NIGHT_HORIZON, horizon_weight);
    let toward_sun = max(dot(normalize(direction.xy + vec2<f32>(1e-5, 0.0)), normalize(sun.xy + vec2<f32>(1e-5, 0.0))), 0.0);
    let twilight_glow = TWILIGHT_GLOW * pow(1.0 - elevation, 8.0) * (0.15 + 0.85 * toward_sun * toward_sun);
    let twilight = (twilight_glow * 0.35 + TWILIGHT_ZENITH * (1.0 - horizon_weight)) * sky.twilight;

    return night + day * sky.daylight + twilight + light_pollution(direction);
}

fn dome_ratio(direction: vec3<f32>) -> f32 {
    let azimuth = atan2(direction.x, direction.y);
    let sector_position = fract(azimuth / TAU + 1.0) * 16.0 - 0.5;
    let lower = u32(floor(sector_position + 16.0)) % 16u;
    let upper = (lower + 1u) % 16u;
    let blend = fract(sector_position);
    let lower_value = sky.light_domes[lower / 4u][lower % 4u];
    let upper_value = sky.light_domes[upper / 4u][upper % 4u];

    return mix(lower_value, upper_value, blend);
}

// Artificial sky glow toward `direction` relative to the natural night sky at the zenith:
// the uniform glow brightening toward the horizon plus light domes over nearby towns.
fn light_pollution_ratio(direction: vec3<f32>) -> f32 {
    let elevation = max(direction.z, 0.0);

    return sky.light_pollution * (1.0 + 1.2 * pow(1.0 - elevation, 3.0))
        + dome_ratio(direction) * exp(-elevation / DOME_HEIGHT) * 1.4;
}

fn light_pollution(direction: vec3<f32>) -> vec3<f32> {
    if sky.light_pollution <= 0.0 {
        return vec3<f32>(0.0);
    }

    let elevation = max(direction.z, 0.0);
    let zenith_glow = pow(sky.light_pollution, LIGHT_POLLUTION_COMPRESSION) * (1.0 + 1.2 * pow(1.0 - elevation, 3.0));
    let dome_glow = pow(dome_ratio(direction), LIGHT_POLLUTION_COMPRESSION) * exp(-elevation / DOME_HEIGHT) * 1.4;

    return LIGHT_POLLUTION_COLOR * NATURAL_ZENITH_LUMINANCE * (zenith_glow + dome_glow) * (1.0 - sky.daylight);
}

fn milky_way_radiance(direction: vec3<f32>, pixels_per_radian: f32) -> vec3<f32> {
    if sky.milky_way_intensity <= 0.0 || direction.z < -0.02 {
        return vec3<f32>(0.0);
    }

    let galactic = GALACTIC_FROM_EQUATORIAL * j2000_from_horizontal(direction);
    let longitude = atan2(galactic.y, galactic.x);
    let latitude = asin(clamp(galactic.z, -1.0, 1.0));
    let uv = vec2<f32>(fract(0.5 - longitude / TAU), 0.5 - latitude / PI);
    let lod = equirectangular_lod(MILKY_WAY_TEXTURE_WIDTH, pixels_per_radian);
    let color = textureSampleLevel(milky_way, repeat_sampler, uv, lod).rgb;
    let extinction = pow(10.0, -0.4 * extinction_magnitudes(direction));
    // A gentle lift so the faint outer disc reads, without flattening the dust lanes.
    let lifted = pow(color, vec3<f32>(MILKY_WAY_CONTRAST));

    // Faint diffuse light is lost against a brighter sky: what remains is the contrast left
    // over the glow, so domes wash out the band near the horizon before the zenith.
    let contrast = 1.0 / (1.0 + light_pollution_ratio(direction));
    let visibility = smoothstep(MILKY_WAY_CONTRAST_LOST, MILKY_WAY_CONTRAST_FULL, contrast);

    return lifted * sky.milky_way_intensity * extinction * visibility;
}

// A square grid on flat ground, as seen from eye height: lines converge toward the horizon
// like floor tiles. Lines fade out where they would alias.
fn ground_grid(direction: vec3<f32>) -> f32 {
    let depression = max(-direction.z, 1e-4);
    let ground = direction.xy * (GRID_EYE_HEIGHT / depression);
    let cell = ground / GRID_CELL_SIZE;
    let cell_change = max(fwidth(cell), vec2<f32>(1e-6));
    let distance_to_line = abs(fract(cell + 0.5) - 0.5) / cell_change;
    let lines = 1.0 - smoothstep(vec2<f32>(GRID_LINE_WIDTH_PX * 0.5 * sky.pixel_scale), vec2<f32>((GRID_LINE_WIDTH_PX * 0.5 + 1.0) * sky.pixel_scale), distance_to_line);
    let density_fade = 1.0 - smoothstep(0.08, 0.35, max(cell_change.x, cell_change.y));
    let is_axis = abs(ground) < cell_change * GRID_CELL_SIZE * 1.5;
    let axis_boost = select(vec2<f32>(1.0), vec2<f32>(1.8), is_axis);

    return max(lines.x * axis_boost.y, lines.y * axis_boost.x) * density_fade;
}

@fragment
fn fragment_main(@builtin(position) fragment_position: vec4<f32>) -> @location(0) vec4<f32> {
    let camera = camera_from_fragment(fragment_position.xy);
    let direction = normalize(transpose(sky.camera_from_horizontal) * camera);
    let pixels_per_radian = pixels_per_radian(camera);
    let sky_color = select(NIGHT_ZENITH * 0.6, atmosphere(direction), has_flag(FLAG_ATMOSPHERE))
        + milky_way_radiance(direction, pixels_per_radian);

    if !has_flag(FLAG_GROUND) {
        return vec4<f32>(sky_color, 1.0);
    }

    let altitude_change_per_pixel = max(fwidth(direction.z), 1e-6);
    let skyline = skyline_sine(direction);
    let altitude_in_pixels = (direction.z - skyline) / altitude_change_per_pixel;
    // Between the flat horizon and the skyline lies terrain: darker ridges that fade into
    // the sky's haze toward their crest, so distant mountains read as layered and far away.
    let terrain_depth = max(skyline - max(direction.z, 0.0), 0.0);
    let is_terrain = direction.z >= 0.0 && skyline > 0.0;
    let ground_daylight = select(0.0, sky.daylight + sky.twilight * 0.15, has_flag(FLAG_ATMOSPHERE));
    let ground_light = mix(NIGHT_GROUND, DAY_GROUND, ground_daylight) + LIGHT_POLLUTION_COLOR * NATURAL_ZENITH_LUMINANCE * sky.light_pollution * 0.3;
    let flat_ground = ground_light * (0.6 + 0.4 * exp(direction.z * 6.0))
        + GRID_COLOR * (1.0 + 4.0 * ground_daylight) * sky.grid_opacity * ground_grid(direction)
            * select(1.0, 0.0, direction.z >= 0.0);
    let ridge_haze = exp(-terrain_depth / TERRAIN_HAZE_DEPTH);
    let terrain = mix(ground_light * TERRAIN_SHADE, sky_color * TERRAIN_HAZE_STRENGTH, ridge_haze);
    let ground = select(flat_ground, terrain, is_terrain);
    let horizon_line = HORIZON_LINE * (1.0 + 2.0 * ground_daylight)
        * exp(-altitude_in_pixels * altitude_in_pixels / (HORIZON_LINE_WIDTH_PX * HORIZON_LINE_WIDTH_PX * sky.pixel_scale * sky.pixel_scale));
    let coverage = 1.0 - smoothstep(-0.5, 0.5, altitude_in_pixels);

    return vec4<f32>(mix(sky_color, ground, coverage) + horizon_line, 1.0);
}
