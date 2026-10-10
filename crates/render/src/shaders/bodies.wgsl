@group(0) @binding(4) var moon_surface: texture_2d<f32>;
@group(0) @binding(5) var planet_surfaces: texture_2d_array<f32>;
@group(0) @binding(6) var saturn_ring: texture_2d<f32>;

struct BodyInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) direction_j2000: vec3<f32>,
    @location(1) magnitude: f32,
    @location(2) color: vec3<f32>,
    @location(3) angular_radius: f32,
    @location(4) sun_direction_j2000: vec3<f32>,
    @location(5) kind: u32,
    @location(6) body_axis_x: vec4<f32>,
    @location(7) body_axis_y: vec4<f32>,
    @location(8) body_axis_z: vec4<f32>,
    @location(9) extra: vec4<f32>,
};

struct BodyOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) offset_px: vec2<f32>,
    @location(1) @interpolate(flat) color: vec3<f32>,
    @location(2) @interpolate(flat) spread: vec4<f32>,
    @location(3) @interpolate(flat) sun_direction: vec3<f32>,
    @location(4) @interpolate(flat) disc: vec4<f32>,
    @location(5) @interpolate(flat) kind: u32,
    @location(6) @interpolate(flat) body_axis_x: vec3<f32>,
    @location(7) @interpolate(flat) body_axis_y: vec3<f32>,
    @location(8) @interpolate(flat) body_axis_z: vec3<f32>,
    @location(9) @interpolate(flat) extra: vec4<f32>,
    @location(10) @interpolate(flat) center_camera: vec3<f32>,
};

const KIND_POINT: u32 = 0u;
const KIND_PLANET: u32 = 1u;
const KIND_SUN: u32 = 2u;
const KIND_MOON: u32 = 3u;
const NO_TEXTURE: f32 = -1.0;
const MOON_TEXTURE: f32 = 100.0;
const SUN_GLARE_ENERGY: f32 = 2500.0;
const MAX_BODY_ENERGY: f32 = 400.0;
const SUN_DISC_INTENSITY: f32 = 60.0;
const MOON_DISC_INTENSITY: f32 = 2.2;
const PLANET_DISC_INTENSITY: f32 = 1.6;
const EARTHSHINE: f32 = 0.006;
const DISC_VISIBLE_RADIUS_PX: f32 = 1.0;
const DISC_FULL_RADIUS_PX: f32 = 3.0;
const RING_INNER_RADIUS: f32 = 1.239;
const RING_OUTER_RADIUS: f32 = 2.27;
const RING_QUAD_SCALE: f32 = 2.35;
const RING_TEXTURE_WIDTH: f32 = 1024.0;
const RING_SHADOW_EXTRA_LOD: f32 = 4.0;
const MOON_TEXTURE_WIDTH: f32 = 2048.0;
const PLANET_TEXTURE_WIDTH: f32 = 1024.0;
const GLYPH_SIZE_PX: f32 = 9.0;
const GLYPH_OPACITY: f32 = 0.35;
// Satellites are glowing dots; the satellite glyph fades in only when zoomed in this far,
// in logical pixels per degree (about 4° and 1.5° fields of view).
const GLYPH_FADE_START_PX_PER_DEGREE: f32 = 200.0;
const GLYPH_FADE_END_PX_PER_DEGREE: f32 = 550.0;
// A tight, star-like point with a whisper of halo, like a satellite seen by eye.
const SATELLITE_DOT_SIGMA_PX: f32 = 0.6;
const SATELLITE_HALO_SIGMA_PX: f32 = 1.8;
const SATELLITE_DOT_INTENSITY: f32 = 1.6;
const SATELLITE_HALO_INTENSITY: f32 = 0.025;
const DEGREES_PER_RADIAN: f32 = 57.29578;

@vertex
fn vertex_main(input: BodyInput) -> BodyOutput {
    var output: BodyOutput;
    let horizontal = apparent_horizontal(input.direction_j2000);
    let camera = camera_from_horizontal(horizontal);
    let scale = pixels_per_radian(camera);
    let disc_radius_px = input.angular_radius * scale;
    let opacity = input.extra.z;
    let has_rings = input.extra.y > 0.5;

    if (is_below_horizon(horizontal) && horizontal.z < -input.angular_radius * 3.0) || camera.z < -0.9 || opacity <= 0.0 {
        output.position = CULLED;
        return output;
    }

    let disc_weight = select(smoothstep(DISC_VISIBLE_RADIUS_PX, DISC_FULL_RADIUS_PX, disc_radius_px / sky.pixel_scale), 0.0, input.kind == KIND_POINT);
    let magnitude = input.magnitude + extinction_magnitudes(horizontal);
    let pixel_area = sky.pixel_scale * sky.pixel_scale;
    let raw_energy = select(
        min(point_energy(magnitude, sky.limiting_magnitude), MAX_BODY_ENERGY * pixel_area),
        SUN_GLARE_ENERGY * pixel_area * select(0.15, 1.0, has_flag(FLAG_ATMOSPHERE)),
        input.kind == KIND_SUN,
    );
    let energy = raw_energy * opacity * select(1.0 - disc_weight * 0.85, 1.0, input.kind == KIND_SUN);
    let spread = point_spread(energy);
    let disc_extent_px = disc_radius_px * select(1.0, RING_QUAD_SCALE, has_rings);
    let glyph_extent_px = select(0.0, max(GLYPH_SIZE_PX, 3.0 * SATELLITE_HALO_SIGMA_PX) * sky.pixel_scale, input.kind == KIND_POINT);
    let radius_px = max(max(point_spread_radius(spread), disc_extent_px + 1.5 * sky.pixel_scale), glyph_extent_px);
    let center_px = project(camera);

    if any(abs(center_px) - radius_px > sky.viewport_size_px * 0.5) {
        output.position = CULLED;
        return output;
    }

    let offset_px = QUAD_CORNERS[input.vertex_index] * radius_px;

    output.position = clip_from_screen(center_px + offset_px);
    output.offset_px = offset_px;
    output.color = input.color;
    output.spread = vec4<f32>(spread.energy, spread.sigma, spread.halo_energy, spread.halo_sigma);
    output.sun_direction = input.sun_direction_j2000;
    output.disc = vec4<f32>(disc_radius_px, disc_weight * opacity, input.angular_radius, 0.0);
    output.kind = input.kind;
    output.body_axis_x = input.body_axis_x.xyz;
    output.body_axis_y = input.body_axis_y.xyz;
    output.body_axis_z = input.body_axis_z.xyz;
    output.extra = input.extra;
    output.center_camera = camera;

    return output;
}

fn j2000_from_camera(camera: vec3<f32>) -> vec3<f32> {
    return j2000_from_horizontal(transpose(sky.camera_from_horizontal) * camera);
}

fn surface_uv(normal_j2000: vec3<f32>, input: BodyOutput) -> vec2<f32> {
    let body_fixed = vec3<f32>(
        dot(input.body_axis_x, normal_j2000),
        dot(input.body_axis_y, normal_j2000),
        dot(input.body_axis_z, normal_j2000),
    );
    let longitude = atan2(body_fixed.y, body_fixed.x);
    let latitude = asin(clamp(body_fixed.z, -1.0, 1.0));

    return vec2<f32>(fract(0.5 + longitude / TAU), 0.5 - latitude / PI);
}

fn surface_albedo(normal_j2000: vec3<f32>, input: BodyOutput, disc_radius_px: f32) -> vec3<f32> {
    let texture_index = input.extra.x;

    if texture_index == NO_TEXTURE {
        return input.color;
    }

    let uv = surface_uv(normal_j2000, input);

    if texture_index == MOON_TEXTURE {
        return textureSampleLevel(moon_surface, repeat_sampler, uv, equirectangular_lod(MOON_TEXTURE_WIDTH, disc_radius_px)).rgb;
    }

    return textureSampleLevel(planet_surfaces, repeat_sampler, uv, i32(texture_index), equirectangular_lod(PLANET_TEXTURE_WIDTH, disc_radius_px)).rgb;
}

fn ring_sample(radius: f32, lod: f32) -> vec4<f32> {
    let u = (radius - RING_INNER_RADIUS) / (RING_OUTER_RADIUS - RING_INNER_RADIUS);

    if u < 0.0 || u > 1.0 {
        return vec4<f32>(0.0);
    }

    return textureSampleLevel(saturn_ring, clamp_sampler, vec2<f32>(u, 0.5), lod);
}

struct DiscFrame {
    // Camera-space unit vectors: screen right and up at the disc, and toward the viewer.
    right: vec3<f32>,
    up: vec3<f32>,
    toward_viewer: vec3<f32>,
    // Offset of this pixel from the disc center, in planet radii.
    planar: vec2<f32>,
};

fn disc_frame(input: BodyOutput) -> DiscFrame {
    let center = normalize(input.center_camera);
    let toward_viewer = -center;
    let right = normalize(vec3<f32>(1.0, 0.0, 0.0) - center.x * center);

    return DiscFrame(right, cross(center, right), toward_viewer, input.offset_px / max(input.disc.x, 1e-3));
}

fn camera_from_j2000(j2000: vec3<f32>) -> vec3<f32> {
    return sky.camera_from_horizontal * (sky.horizontal_from_j2000 * j2000);
}

struct RingGeometry {
    // Point in the plane through the planet center facing the viewer, in planet radii.
    origin: vec3<f32>,
    pole: vec3<f32>,
    // Distance along the line of sight (away from the viewer) to the ring plane.
    depth: f32,
    radius: f32,
};

// Intersection of the line of sight with the ring plane. Working in planet radii around the
// planet center avoids the cancellation of intersecting rays from the observer.
fn ring_geometry(input: BodyOutput, frame: DiscFrame) -> RingGeometry {
    let pole = normalize(camera_from_j2000(input.body_axis_z));
    let origin = frame.right * frame.planar.x + frame.up * frame.planar.y;
    let away = -frame.toward_viewer;
    let pole_dot_away = dot(pole, away);
    let depth = -dot(pole, origin) / select(pole_dot_away, 1e-6, abs(pole_dot_away) < 1e-6);

    return RingGeometry(origin, pole, depth, length(origin + away * depth));
}

fn satellite_glyph(offset_px: vec2<f32>, heading: f32) -> f32 {
    let size = GLYPH_SIZE_PX * sky.pixel_scale;
    let rotated = vec2<f32>(
        offset_px.x * cos(heading) + offset_px.y * sin(heading),
        -offset_px.x * sin(heading) + offset_px.y * cos(heading),
    ) / size;
    let body = max(abs(rotated.x) - 0.12, abs(rotated.y) - 0.12);
    let panels = max(abs(abs(rotated.y) - 0.62) - 0.3, abs(rotated.x) - 0.1);
    let mast = max(abs(rotated.y) - 0.34, abs(rotated.x) - 0.025);
    let shape = min(min(body, panels), mast);
    let edge = 1.0 / size;

    return 1.0 - smoothstep(-edge, edge, shape);
}

@fragment
fn fragment_main(input: BodyOutput) -> @location(0) vec4<f32> {
    let frame = disc_frame(input);
    let ring = ring_geometry(input, frame);
    let ring_lod = max(log2(fwidth(ring.radius) / (RING_OUTER_RADIUS - RING_INNER_RADIUS) * RING_TEXTURE_WIDTH), 0.0);
    let fragment_direction = unproject(input.position.xy);

    if is_below_horizon(fragment_direction) {
        discard;
    }

    let spread = PointSpread(input.spread.x, input.spread.y, input.spread.z, input.spread.w);
    let distance_squared = dot(input.offset_px, input.offset_px);
    let glow = input.color * point_spread_intensity(spread, distance_squared);

    if input.kind == KIND_POINT {
        let pixels_per_degree = pixels_per_radian(input.center_camera) / (sky.pixel_scale * DEGREES_PER_RADIAN);
        let glyph_weight = smoothstep(GLYPH_FADE_START_PX_PER_DEGREE, GLYPH_FADE_END_PX_PER_DEGREE, pixels_per_degree);
        let dot_sigma_px = SATELLITE_DOT_SIGMA_PX * sky.pixel_scale;
        let halo_sigma_px = SATELLITE_HALO_SIGMA_PX * sky.pixel_scale;
        let marker = SATELLITE_DOT_INTENSITY * exp(-distance_squared / (2.0 * dot_sigma_px * dot_sigma_px))
            + SATELLITE_HALO_INTENSITY * exp(-distance_squared / (2.0 * halo_sigma_px * halo_sigma_px));
        let glyph = satellite_glyph(input.offset_px, input.extra.w) * GLYPH_OPACITY;
        let shape = mix(marker, glyph + 0.3 * marker, glyph_weight) * input.extra.z * sky.point_energy;

        return vec4<f32>(glow + input.color * shape, 0.0);
    }

    let disc_radius_px = input.disc.x;
    let disc_weight = input.disc.y;

    if disc_weight <= 0.0 {
        return vec4<f32>(glow, 0.0);
    }

    let planar = frame.planar;
    let planar_squared = dot(planar, planar);
    let normal_local = vec3<f32>(planar, sqrt(max(1.0 - planar_squared, 0.0)));
    let normal_camera = frame.right * normal_local.x + frame.up * normal_local.y + frame.toward_viewer * normal_local.z;
    let normal_j2000 = normalize(j2000_from_camera(normal_camera));
    let sun = normalize(input.sun_direction);
    let cos_incidence = dot(normal_j2000, sun);
    let cos_emission = max(normal_local.z, 1e-3);
    let distance_px = sqrt(distance_squared);
    let disc_coverage = clamp(disc_radius_px - distance_px + 0.5, 0.0, 1.0);
    var surface = vec3<f32>(0.0);

    if input.kind == KIND_SUN {
        surface = input.color * SUN_DISC_INTENSITY * (0.4 + 0.6 * normal_local.z);
    } else if input.kind == KIND_MOON {
        let lommel_seeliger = max(cos_incidence, 0.0) / (max(cos_incidence, 0.0) + cos_emission) * 2.0;

        surface = surface_albedo(normal_j2000, input, disc_radius_px) * (MOON_DISC_INTENSITY * lommel_seeliger + EARTHSHINE);
    } else {
        surface = surface_albedo(normal_j2000, input, disc_radius_px) * PLANET_DISC_INTENSITY * max(cos_incidence, 0.0) * (0.8 + 0.2 * normal_local.z);
    }

    var color = surface * disc_coverage;
    var coverage = disc_coverage;

    if input.extra.y > 0.5 {
        let away = -frame.toward_viewer;
        let sun_camera = normalize(camera_from_j2000(sun));
        let ring_point = ring.origin + away * ring.depth;
        let ring_texel = ring_sample(ring.radius, ring_lod);
        let front_depth = -sqrt(max(1.0 - planar_squared, 0.0));
        let is_ring_in_front = disc_coverage <= 0.0 || ring.depth < front_depth;
        let along_sun = dot(ring_point, sun_camera);
        let is_shadowed = along_sun < 0.0 && length(ring_point - along_sun * sun_camera) < 1.0;
        let is_lit_side = sign(dot(ring.pole, sun_camera)) == sign(dot(ring.pole, frame.toward_viewer));
        let ring_light = select(0.0, select(0.25, 1.0, is_lit_side), !is_shadowed);
        let ring_color = ring_texel.rgb * ring_light * PLANET_DISC_INTENSITY * 0.9;
        let ring_alpha = ring_texel.a * disc_weight;

        if disc_coverage > 0.0 {
            let surface_point = ring.origin + away * front_depth;
            let pole_dot_sun = dot(ring.pole, sun_camera);
            let to_ring = -dot(ring.pole, surface_point) / select(pole_dot_sun, 1e-6, abs(pole_dot_sun) < 1e-6);
            let shadow_radius = length(surface_point + sun_camera * to_ring);
            let shade = select(1.0, 1.0 - 0.8 * ring_sample(shadow_radius, ring_lod + RING_SHADOW_EXTRA_LOD).a, to_ring > 0.0);

            color = color * shade;
        }

        if is_ring_in_front {
            color = ring_color * ring_alpha + color * (1.0 - ring_alpha);
            coverage = ring_alpha + coverage * (1.0 - ring_alpha);
        }
    }

    let weighted_coverage = coverage * disc_weight;

    return vec4<f32>(color * disc_weight + glow * (1.0 - weighted_coverage), weighted_coverage);
}
