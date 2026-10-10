// Finds the star and deep-sky object nearest to the pointer, favoring brighter ones.
// Results are packed as (score << 17 | index) and reduced with atomicMin.

struct PickParameters {
    star_count: u32,
    deep_sky_count: u32,
    galaxy_visible: u32,
    nebula_visible: u32,
};

struct PickResults {
    star: atomic<u32>,
    deep_sky: atomic<u32>,
};

@group(1) @binding(0) var<storage, read> stars: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> deep_sky: array<u32>;
@group(1) @binding(2) var<storage, read_write> results: PickResults;
@group(1) @binding(3) var<uniform> parameters: PickParameters;

const WORKGROUP_SIZE: u32 = 64u;
const DEEP_SKY_WORDS: u32 = 11u;
const MAX_BRIGHTNESS_BONUS_PX: f32 = 8.0;
const SCORE_STEPS_PER_PX: f32 = 16.0;
const STAR_INDEX_BITS: u32 = 22u;
const DEEP_SKY_INDEX_BITS: u32 = 17u;
const DEEP_SKY_ALLOWANCE: f32 = 3.0;
const KIND_GALAXY: u32 = 0u;

fn pick_key(screen: vec2<f32>, magnitude: f32, reach_px: f32, index: u32, index_bits: u32) -> u32 {
    let pointer = sky.pick.xy;
    let distance_px = distance(screen, pointer) / sky.pixel_scale;

    if distance_px > max(reach_px, sky.pick.z) {
        return 0xffffffffu;
    }

    let bonus_px = clamp((sky.limiting_magnitude - magnitude) * sky.pick.w, 0.0, MAX_BRIGHTNESS_BONUS_PX);
    let score = distance_px - bonus_px + MAX_BRIGHTNESS_BONUS_PX;

    return (u32(score * SCORE_STEPS_PER_PX) << index_bits) | index;
}

fn screen_position(camera: vec3<f32>) -> vec2<f32> {
    let centered = project(camera);

    return vec2<f32>(centered.x + sky.viewport_size_px.x * 0.5, sky.viewport_size_px.y * 0.5 - centered.y);
}

@compute @workgroup_size(WORKGROUP_SIZE)
fn pick_stars(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= parameters.star_count {
        return;
    }

    let packed = stars[id.x];
    let star = decode_star(packed.x, packed.y, packed.z, packed.w);
    let horizontal = apparent_horizontal(star.direction);
    let camera = camera_from_horizontal(horizontal);

    if is_below_horizon(horizontal) || camera.z < -0.9 {
        return;
    }

    atomicMin(&results.star, pick_key(screen_position(camera), star.magnitude, 0.0, id.x, STAR_INDEX_BITS));
}

@compute @workgroup_size(WORKGROUP_SIZE)
fn pick_deep_sky(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= parameters.deep_sky_count {
        return;
    }

    let base = id.x * DEEP_SKY_WORDS;
    let kind = deep_sky[base + 7u];
    let is_visible = select(parameters.nebula_visible, parameters.galaxy_visible, kind == KIND_GALAXY) != 0u;

    if !is_visible {
        return;
    }

    let direction = vec3<f32>(bitcast<f32>(deep_sky[base]), bitcast<f32>(deep_sky[base + 1u]), bitcast<f32>(deep_sky[base + 2u]));
    let magnitude = bitcast<f32>(deep_sky[base + 3u]);
    let major_axis = bitcast<f32>(deep_sky[base + 4u]);
    let horizontal = apparent_horizontal(direction);
    let camera = camera_from_horizontal(horizontal);

    if is_below_horizon(horizontal) || camera.z < -0.9 {
        return;
    }

    let reach_px = 0.5 * major_axis * pixels_per_radian(camera) / sky.pixel_scale;

    atomicMin(&results.deep_sky, pick_key(screen_position(camera), magnitude - DEEP_SKY_ALLOWANCE, reach_px, id.x, DEEP_SKY_INDEX_BITS));
}
