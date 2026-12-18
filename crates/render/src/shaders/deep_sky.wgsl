struct DeepSkyInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) direction_j2000: vec3<f32>,
    @location(1) magnitude: f32,
    @location(2) major_axis: f32,
    @location(3) minor_axis: f32,
    @location(4) position_angle: f32,
    @location(5) kind: u32,
    @location(6) sprite_layer: u32,
    @location(7) sprite_half_size: f32,
};

struct DeepSkyOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) color: vec3<f32>,
    @location(2) @interpolate(flat) peak_intensity: f32,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) @interpolate(flat) bulge_scale: f32,
};

const KIND_GALAXY: u32 = 0u;
const KIND_EMISSION: u32 = 1u;
const KIND_PLANETARY: u32 = 2u;
const KIND_REFLECTION: u32 = 3u;
const KIND_OPEN_CLUSTER: u32 = 5u;
const KIND_GLOBULAR: u32 = 6u;
const KIND_ASSOCIATION: u32 = 7u;
const GLOBULAR_CORE_RADIUS: f32 = 0.13;
const DIFFUSE_ROLLOFF_START_PX: f32 = 3.0;
const DIFFUSE_ROLLOFF_END_PX: f32 = 12.0;
const DIFFUSE_PEAK_LIMIT: f32 = 0.012;
const NO_SPRITE: u32 = 0xffffffffu;
const GALAXY_GAIN: f32 = 3.0;
const NEBULA_GAIN: f32 = 1.4;
// Brightness of resolved objects relative to their true surface brightness, matching
// the photographs' gain.
const SURFACE_GAIN: f32 = 6.0;
const GALAXY_CORE_COLOR: vec3<f32> = vec3<f32>(1.0, 0.86, 0.68);
const GALAXY_DISC_COLOR: vec3<f32> = vec3<f32>(0.78, 0.86, 1.0);
const GALAXY_BULGE_SCALE: f32 = 0.14;
const GALAXY_DISC_SCALE: f32 = 0.3;
const GALAXY_DISC_WEIGHT: f32 = 0.32;
const QUAD_EXTENT: f32 = 1.6;
const MIN_HALF_AXIS_PX: f32 = 1.2;
const SPRITE_FADE_START_PX: f32 = 10.0;
const SPRITE_FADE_END_PX: f32 = 36.0;
// Integral of each profile over the unit-axis ellipse plane, in units of a * b.
// The disc part of the galaxy profile; the bulge adds pi * scale^2.
const GALAXY_DISC_INTEGRAL: f32 = 0.17;
// The bulge never shrinks below this many pixels, so distant galaxies do not shimmer.
const MIN_BULGE_PX: f32 = 0.9;
const NEBULA_PROFILE_INTEGRAL: f32 = 1.85;
const PLANETARY_PROFILE_INTEGRAL: f32 = 1.42;
const NEBULA_MIN_AXIS_RATIO: f32 = 0.4;
const NEBULA_MAGNITUDE_HANDICAP: f32 = 1.5;

fn kind_color(kind: u32) -> vec3<f32> {
    switch kind {
        case 0u: { return vec3<f32>(1.0, 0.92, 0.82); }
        case 1u: { return vec3<f32>(1.0, 0.62, 0.68); }
        case 2u: { return vec3<f32>(0.6, 0.92, 0.88); }
        case 3u: { return vec3<f32>(0.66, 0.76, 1.0); }
        case KIND_GLOBULAR: { return vec3<f32>(1.0, 0.93, 0.80); }
        default: { return vec3<f32>(0.95, 0.72, 0.78); }
    }
}

// Galaxies are a compact bulge in an exponential disc, so distant ones read as fuzzy
// points with a faint halo rather than flat smudges.
fn galaxy_bulge(radius: f32, bulge_scale: f32) -> f32 {
    let scaled = radius / bulge_scale;

    return exp(-scaled * scaled);
}

fn galaxy_disc(radius: f32) -> f32 {
    return GALAXY_DISC_WEIGHT * exp(-radius / GALAXY_DISC_SCALE) * (1.0 - smoothstep(1.15, 1.6, radius));
}

fn profile_integral(kind: u32, bulge_scale: f32) -> f32 {
    switch kind {
        case 0u: { return PI * bulge_scale * bulge_scale + GALAXY_DISC_INTEGRAL; }
        case 2u: { return PLANETARY_PROFILE_INTEGRAL; }
        case KIND_GLOBULAR: { return 2.0 * PI * GLOBULAR_CORE_RADIUS * GLOBULAR_CORE_RADIUS; }
        default: { return NEBULA_PROFILE_INTEGRAL; }
    }
}

fn nebula_profile(radius: f32, kind: u32) -> f32 {
    if kind == KIND_PLANETARY {
        let shell = (radius - 0.55) / 0.25;

        return 0.75 * exp(-shell * shell) + 0.35 * exp(-4.0 * radius * radius);
    }

    return exp(-1.6 * radius * radius) * (1.0 - smoothstep(1.1, 1.6, radius));
}

// Shared with the sprite pass so the photograph and the procedural shape cross-fade.
fn sprite_weight(half_size_px: f32) -> f32 {
    return smoothstep(SPRITE_FADE_START_PX * sky.pixel_scale, SPRITE_FADE_END_PX * sky.pixel_scale, half_size_px);
}

@vertex
fn vertex_main(input: DeepSkyInput) -> DeepSkyOutput {
    var output: DeepSkyOutput;
    if input.kind == KIND_OPEN_CLUSTER || input.kind >= KIND_ASSOCIATION {
        output.position = CULLED;
        return output;
    }

    let center = input.direction_j2000;
    let center_horizontal = apparent_horizontal(center);
    let center_camera = camera_from_horizontal(center_horizontal);
    let is_galaxy = input.kind == KIND_GALAXY;
    let opacity = select(sky.nebula_opacity, sky.galaxy_opacity, is_galaxy);
    let scale = pixels_per_radian(center_camera);
    let minor_axis = select(max(input.minor_axis, input.major_axis * NEBULA_MIN_AXIS_RATIO), input.minor_axis, is_galaxy);
    let half_major_px = 0.5 * input.major_axis * scale;
    let half_minor_px = 0.5 * minor_axis * scale;
    let limiting_magnitude = sky.deep_sky_limiting_magnitude - select(NEBULA_MAGNITUDE_HANDICAP, 0.0, is_galaxy);
    let photograph_weight = select(0.0, sprite_weight(input.sprite_half_size * scale), input.sprite_layer != NO_SPRITE);
    let magnitude = input.magnitude + extinction_magnitudes(center_horizontal);
    let visibility = opacity * (1.0 - photograph_weight);
    let energy = point_energy(magnitude, limiting_magnitude) * select(NEBULA_GAIN, GALAXY_GAIN, is_galaxy) * visibility;
    let limit_fade = 1.0 - smoothstep(limiting_magnitude - 0.5, limiting_magnitude + 1.0, magnitude);
    let area_arcsec2 = PI * 0.25 * input.major_axis * minor_axis * ARCSECONDS_PER_RADIAN * ARCSECONDS_PER_RADIAN;
    let minimum_scale = max(1.0, MIN_HALF_AXIS_PX * sky.pixel_scale / max(half_minor_px, 1e-6));
    let bulge_scale = clamp(MIN_BULGE_PX * sky.pixel_scale / max(half_minor_px * minimum_scale, 1e-6), GALAXY_BULGE_SCALE, 0.5);
    let integral = profile_integral(input.kind, bulge_scale);
    let surface_peak = surface_radiance(magnitude, area_arcsec2) * PI / integral
        * SURFACE_GAIN * deep_sky_zoom_gain() * limit_fade * visibility * (1.0 - sky.daylight);

    if (is_below_horizon(center_horizontal) && center_horizontal.z < -0.05) || center_camera.z < -0.9 || max(energy, surface_peak) < 1e-4 {
        output.position = CULLED;
        return output;
    }

    let basis = tangent_basis(center);
    let east = basis[0];
    let north = basis[1];
    let major_direction = north * cos(input.position_angle) + east * sin(input.position_angle);
    let minor_direction = -north * sin(input.position_angle) + east * cos(input.position_angle);
    let corner = QUAD_CORNERS[input.vertex_index] * QUAD_EXTENT;
    let offset = (major_direction * corner.x * 0.5 * input.major_axis + minor_direction * corner.y * 0.5 * minor_axis) * minimum_scale;
    let corner_camera = camera_from_horizontal(apparent_horizontal(normalize(center + offset)));
    let area_px = max(half_major_px * half_minor_px * minimum_scale * minimum_scale, 1e-3);

    output.position = clip_from_screen(project(corner_camera));
    output.local = corner;
    output.color = kind_color(input.kind);
    // Small objects keep their point-like energy; resolved ones hold their surface brightness.
    let peak = max(energy / (integral * area_px), surface_peak);
    // Integrated magnitudes can include bright cluster stars already drawn in the star pass.
    let resolved = smoothstep(DIFFUSE_ROLLOFF_START_PX, DIFFUSE_ROLLOFF_END_PX, half_minor_px / sky.pixel_scale);
    let diffuse = input.kind == KIND_EMISSION || input.kind == KIND_REFLECTION;
    let rolloff = select(0.0, resolved, diffuse);
    output.peak_intensity = peak / (1.0 + rolloff * peak / DIFFUSE_PEAK_LIMIT);
    output.bulge_scale = bulge_scale;
    output.kind = input.kind;

    return output;
}

@fragment
fn fragment_main(input: DeepSkyOutput) -> @location(0) vec4<f32> {
    if is_below_horizon(unproject(input.position.xy)) {
        discard;
    }

    let radius = length(input.local);

    if input.kind == KIND_GALAXY {
        let bulge = galaxy_bulge(radius, input.bulge_scale) * (1.0 - smoothstep(1.15, 1.6, radius));
        let disc = galaxy_disc(radius);

        return vec4<f32>((GALAXY_CORE_COLOR * bulge + GALAXY_DISC_COLOR * disc) * input.peak_intensity, 0.0);
    }

    if input.kind == KIND_GLOBULAR {
        let scaled = radius / GLOBULAR_CORE_RADIUS;
        let profile = pow(1.0 + scaled * scaled, -1.5) * (1.0 - smoothstep(0.7, 1.2, radius));
        return vec4<f32>(input.color * input.peak_intensity * profile, 0.0);
    }

    return vec4<f32>(input.color * input.peak_intensity * nebula_profile(radius, input.kind), 0.0);
}
