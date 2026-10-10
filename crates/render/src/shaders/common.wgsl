struct Sky {
    horizontal_from_j2000: mat3x3<f32>,
    camera_from_horizontal: mat3x3<f32>,
    sun_direction_horizontal: vec4<f32>,
    light_domes: array<vec4<f32>, 4>,
    viewport_size_px: vec2<f32>,
    projection_scale_px: f32,
    pixel_scale: f32,
    years_since_j2000: f32,
    limiting_magnitude: f32,
    deep_sky_limiting_magnitude: f32,
    daylight: f32,
    twilight: f32,
    exposure: f32,
    flags: u32,
    point_energy: f32,
    star_opacity: f32,
    galaxy_opacity: f32,
    nebula_opacity: f32,
    milky_way_intensity: f32,
    grid_opacity: f32,
    night_vision: f32,
    light_pollution: f32,
    bloom_strength: f32,
    // Presentation surface size in physical pixels, render scale, diffraction spike strength.
    output: vec4<f32>,
    // Pick point in render pixels (x, y), pick radius in render pixels, brightness bonus per magnitude.
    pick: vec4<f32>,
};

@group(0) @binding(0) var<uniform> sky: Sky;
@group(0) @binding(1) var repeat_sampler: sampler;
@group(0) @binding(2) var clamp_sampler: sampler;
// Terrain altitude per azimuth (north at u = 0, clockwise), 16 bits in red and green.
@group(0) @binding(8) var horizon_profile: texture_2d<f32>;

const PI: f32 = 3.14159265;
const TAU: f32 = 6.28318531;
const FLAG_REFRACTION: u32 = 1u;
const FLAG_ATMOSPHERE: u32 = 2u;
const FLAG_GROUND: u32 = 4u;
const FLAG_TERRAIN: u32 = 8u;
const TERRAIN_MIN_ALTITUDE_DEG: f32 = -10.0;
const TERRAIN_ALTITUDE_RANGE_DEG: f32 = 60.0;
const EXTINCTION_MAGNITUDES_PER_AIRMASS: f32 = 0.22;
const REFRACTION_FLOOR_ALTITUDE_DEG: f32 = -1.5;
const MIN_SIGMA_PX: f32 = 0.65;
const MAX_PEAK_INTENSITY: f32 = 1.8;
const ENERGY_COMPRESSION: f32 = 0.62;
const HALO_ENERGY_THRESHOLD: f32 = 1.0;
const HALO_ENERGY_FRACTION: f32 = 0.045;
const HALO_SIGMA_FACTOR: f32 = 7.0;
const PSF_EXTENT_SIGMAS: f32 = 3.0;
const CULLED: vec4<f32> = vec4<f32>(4.0, 4.0, 4.0, 1.0);
// Linear radiance of a natural dark sky at the zenith (about 22 mag/arcsec²).
const NATURAL_ZENITH_LUMINANCE: f32 = 0.0008;
const NATURAL_SKY_MAGNITUDE: f32 = 22.0;
const ARCSECONDS_PER_RADIAN: f32 = 206264.8;

const QUAD_CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>(1.0, -1.0),
    vec2<f32>(-1.0, 1.0),
    vec2<f32>(-1.0, 1.0),
    vec2<f32>(1.0, -1.0),
    vec2<f32>(1.0, 1.0),
);

fn has_flag(flag: u32) -> bool {
    return (sky.flags & flag) != 0u;
}

fn refract(horizontal: vec3<f32>) -> vec3<f32> {
    let horizontal_length = length(horizontal.xy);

    if !has_flag(FLAG_REFRACTION) || horizontal_length < 1e-6 {
        return horizontal;
    }

    let altitude = asin(clamp(horizontal.z, -1.0, 1.0));
    let altitude_deg = max(degrees(altitude), REFRACTION_FLOOR_ALTITUDE_DEG);
    let refraction = radians(1.02 / tan(radians(altitude_deg + 10.3 / (altitude_deg + 5.11))) / 60.0);
    let apparent_altitude = min(altitude + refraction, PI * 0.5);
    let scale = cos(apparent_altitude) / horizontal_length;

    return vec3<f32>(horizontal.xy * scale, sin(apparent_altitude));
}

fn apparent_horizontal(j2000: vec3<f32>) -> vec3<f32> {
    return refract(sky.horizontal_from_j2000 * j2000);
}

fn camera_from_horizontal(horizontal: vec3<f32>) -> vec3<f32> {
    return sky.camera_from_horizontal * horizontal;
}

fn j2000_from_horizontal(horizontal: vec3<f32>) -> vec3<f32> {
    return transpose(sky.horizontal_from_j2000) * horizontal;
}

// Stereographic projection. Returns physical pixels from the viewport center, y up.
fn project(camera: vec3<f32>) -> vec2<f32> {
    return camera.xy / max(1.0 + camera.z, 1e-4) * sky.projection_scale_px;
}

fn pixels_per_radian(camera: vec3<f32>) -> f32 {
    return sky.projection_scale_px / max(1.0 + camera.z, 1e-4);
}

// Extra brightness for extended objects as the view narrows, like a longer look through a
// bigger telescope: 1 at about 55°, rising with the square root of magnification.
const DEEP_SKY_ZOOM_GAIN_EXPONENT: f32 = 0.5;
const MAX_DEEP_SKY_ZOOM_GAIN: f32 = 8.0;

fn deep_sky_zoom_gain() -> f32 {
    let magnification = sky.projection_scale_px / max(sky.viewport_size_px.y, 1.0);

    return clamp(pow(magnification, DEEP_SKY_ZOOM_GAIN_EXPONENT), 1.0, MAX_DEEP_SKY_ZOOM_GAIN);
}

// Mean radiance of an extended object of a given total magnitude spread over an area.
fn surface_radiance(magnitude: f32, area_arcsec2: f32) -> f32 {
    let surface_magnitude = magnitude + 2.5 * log(max(area_arcsec2, 1e-6)) / log(10.0);

    return NATURAL_ZENITH_LUMINANCE * pow(10.0, -0.4 * (surface_magnitude - NATURAL_SKY_MAGNITUDE));
}

fn clip_from_screen(screen: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(screen / (sky.viewport_size_px * 0.5), 0.0, 1.0);
}

fn camera_from_fragment(fragment_position: vec2<f32>) -> vec3<f32> {
    let screen = vec2<f32>(
        fragment_position.x - sky.viewport_size_px.x * 0.5,
        sky.viewport_size_px.y * 0.5 - fragment_position.y,
    );
    let stereographic = screen / sky.projection_scale_px;
    let radius_squared = dot(stereographic, stereographic);

    return vec3<f32>(2.0 * stereographic, 1.0 - radius_squared) / (1.0 + radius_squared);
}

// Apparent horizontal direction seen through a framebuffer pixel.
fn unproject(fragment_position: vec2<f32>) -> vec3<f32> {
    return transpose(sky.camera_from_horizontal) * camera_from_fragment(fragment_position);
}

fn extinction_magnitudes(horizontal: vec3<f32>) -> f32 {
    if !has_flag(FLAG_ATMOSPHERE) {
        return 0.0;
    }

    let sin_altitude = max(horizontal.z, 0.0);
    let airmass = 1.0 / (sin_altitude + 0.025 * exp(-11.0 * sin_altitude));

    return EXTINCTION_MAGNITUDES_PER_AIRMASS * (airmass - 1.0);
}

// Sine of the skyline's altitude in this direction: hills and mountains when the
// landscape is on, the flat horizon otherwise.
fn skyline_sine(horizontal: vec3<f32>) -> f32 {
    if !has_flag(FLAG_TERRAIN) {
        return 0.0;
    }

    let azimuth = atan2(horizontal.x, horizontal.y);
    let encoded = textureSampleLevel(horizon_profile, repeat_sampler, vec2<f32>(fract(azimuth / TAU), 0.5), 0.0).rg;
    let fraction = (encoded.r * 255.0 * 256.0 + encoded.g * 255.0) / 65535.0;

    return sin(radians(TERRAIN_MIN_ALTITUDE_DEG + fraction * TERRAIN_ALTITUDE_RANGE_DEG));
}

fn is_below_horizon(horizontal: vec3<f32>) -> bool {
    return has_flag(FLAG_GROUND) && horizontal.z < skyline_sine(horizontal);
}

// Energy (intensity times physical pixel area) of a point source.
fn point_energy(magnitude: f32, limiting_magnitude: f32) -> f32 {
    let relative_flux = pow(10.0, -0.4 * (magnitude - limiting_magnitude));
    let fade = 1.0 - smoothstep(limiting_magnitude - 0.5, limiting_magnitude + 1.0, magnitude);

    return sky.point_energy * pow(relative_flux, ENERGY_COMPRESSION) * fade * sky.pixel_scale * sky.pixel_scale;
}

struct PointSpread {
    energy: f32,
    sigma: f32,
    halo_energy: f32,
    halo_sigma: f32,
};

fn point_spread(energy: f32) -> PointSpread {
    let pixel_area = sky.pixel_scale * sky.pixel_scale;
    let sigma = max(MIN_SIGMA_PX * sky.pixel_scale, sqrt(energy / (2.0 * PI * MAX_PEAK_INTENSITY)));
    let halo_energy = select(
        0.0,
        HALO_ENERGY_FRACTION * (energy - HALO_ENERGY_THRESHOLD * pixel_area),
        energy > HALO_ENERGY_THRESHOLD * pixel_area,
    );

    return PointSpread(energy, sigma, halo_energy, sigma * HALO_SIGMA_FACTOR);
}

fn point_spread_radius(spread: PointSpread) -> f32 {
    return PSF_EXTENT_SIGMAS * select(spread.sigma, spread.halo_sigma, spread.halo_energy > 0.0);
}

fn gaussian(energy: f32, sigma: f32, distance_squared: f32) -> f32 {
    return energy / (2.0 * PI * sigma * sigma) * exp(-distance_squared / (2.0 * sigma * sigma));
}

fn point_spread_intensity(spread: PointSpread, distance_squared: f32) -> f32 {
    return gaussian(spread.energy - spread.halo_energy, spread.sigma, distance_squared)
        + select(0.0, gaussian(spread.halo_energy, spread.halo_sigma, distance_squared), spread.halo_energy > 0.0);
}

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

const MILLIARCSECONDS_PER_RADIAN: f32 = 206264806.0;
const RIGHT_ASCENSION_PER_UNIT: f32 = 1.4629180792671596e-9; // TAU / 2^32
const DECLINATION_PER_UNIT: f32 = 7.314590396335798e-10; // (PI / 2) / 2^31

struct Star {
    direction: vec3<f32>,
    magnitude: f32,
    color_index: f32,
};

fn low_i16(packed: u32) -> f32 {
    return f32(bitcast<i32>(packed << 16u) >> 16u);
}

fn high_i16(packed: u32) -> f32 {
    return f32(bitcast<i32>(packed) >> 16u);
}

// Decodes a packed 16-byte star record and applies proper motion.
fn decode_star(right_ascension: u32, declination: u32, proper_motion: u32, photometry: u32) -> Star {
    let alpha = f32(right_ascension) * RIGHT_ASCENSION_PER_UNIT;
    let delta = f32(bitcast<i32>(declination)) * DECLINATION_PER_UNIT;
    let east = vec3<f32>(-sin(alpha), cos(alpha), 0.0);
    let north = vec3<f32>(-sin(delta) * cos(alpha), -sin(delta) * sin(alpha), cos(delta));
    let position = vec3<f32>(cos(delta) * cos(alpha), cos(delta) * sin(alpha), sin(delta));
    let motion = (east * low_i16(proper_motion) + north * high_i16(proper_motion)) / MILLIARCSECONDS_PER_RADIAN * sky.years_since_j2000;

    return Star(normalize(position + motion), low_i16(photometry) * 0.001, high_i16(photometry) * 0.001);
}

// East and north unit vectors on the celestial sphere at a J2000 direction.
fn tangent_basis(direction: vec3<f32>) -> mat2x3<f32> {
    let reference = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(direction.z) > 0.999);
    let east = normalize(cross(reference, direction));
    let north = cross(direction, east);

    return mat2x3<f32>(east, north);
}

fn fullscreen_position(vertex_index: u32) -> vec4<f32> {
    let uv = vec2<f32>(f32((vertex_index << 1u) & 2u), f32(vertex_index & 2u));

    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Mip level for an equirectangular map whose full width spans one turn.
fn equirectangular_lod(texture_width: f32, pixels_per_radian: f32) -> f32 {
    return max(log2(texture_width / TAU / max(pixels_per_radian, 1e-4)), 0.0);
}
