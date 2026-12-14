@group(0) @binding(7) var sprites: texture_2d_array<f32>;

struct SpriteInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) direction_j2000: vec3<f32>,
    @location(1) magnitude: f32,
    @location(2) half_width: f32,
    @location(3) half_height: f32,
    @location(4) north_angle: f32,
    @location(5) mean_luminance: f32,
    @location(6) layer: u32,
    @location(7) deep_sky_kind: u32,
};

struct SpriteOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) intensity: f32,
    @location(2) @interpolate(flat) layer: u32,
    @location(3) @interpolate(flat) lod: f32,
};

const SPRITE_GAIN: f32 = 6.0;
const SPRITE_TEXTURE_SIZE: f32 = 512.0;
const SPRITE_FADE_START_PX: f32 = 10.0;
const SPRITE_FADE_END_PX: f32 = 36.0;
const MIN_RESOLVED_EXPOSURE: f32 = 0.16;
const MAX_RESOLVED_EXPOSURE: f32 = 1.0;

@vertex
fn vertex_main(input: SpriteInput) -> SpriteOutput {
    var output: SpriteOutput;
    let center = input.direction_j2000;
    let center_horizontal = apparent_horizontal(center);
    let center_camera = camera_from_horizontal(center_horizontal);
    let scale = pixels_per_radian(center_camera);
    let half_width_px = input.half_width * scale;
    let half_height_px = input.half_height * scale;
    let fade_in = smoothstep(SPRITE_FADE_START_PX * sky.pixel_scale, SPRITE_FADE_END_PX * sky.pixel_scale, min(half_width_px, half_height_px));
    let opacity = select(sky.nebula_opacity, sky.galaxy_opacity, input.deep_sky_kind == 0u);
    let area_arcsec2 = 4.0 * input.half_width * input.half_height * ARCSECONDS_PER_RADIAN * ARCSECONDS_PER_RADIAN;
    let mean_radiance = surface_radiance(input.magnitude + extinction_magnitudes(center_horizontal), area_arcsec2);
    let visibility = opacity * fade_in * (1.0 - sky.daylight);

    if (is_below_horizon(center_horizontal) && center_horizontal.z < -0.1) || center_camera.z < -0.9 || visibility < 1e-4 {
        output.position = CULLED;
        return output;
    }

    let basis = tangent_basis(center);
    let east = basis[0];
    let north = basis[1];
    let image_right = -sin(input.north_angle) * north - cos(input.north_angle) * east;
    let image_up = cos(input.north_angle) * north - sin(input.north_angle) * east;
    let corner = QUAD_CORNERS[input.vertex_index];
    let offset = image_right * corner.x * input.half_width + image_up * corner.y * input.half_height;
    let corner_camera = camera_from_horizontal(apparent_horizontal(normalize(center + offset)));

    output.position = clip_from_screen(project(corner_camera));
    output.uv = vec2<f32>(corner.x * 0.5 + 0.5, 0.5 - corner.y * 0.5);
    // Bound the exposure of resolved photographs before applying layer and daylight fades.
    let zoom = deep_sky_zoom_gain();
    let exposure = mean_radiance * SPRITE_GAIN * zoom / max(input.mean_luminance, 1e-4);
    let resolved = smoothstep(1.0, MAX_DEEP_SKY_ZOOM_GAIN, zoom);
    output.intensity = clamp(exposure, MIN_RESOLVED_EXPOSURE * resolved, MAX_RESOLVED_EXPOSURE) * visibility;
    output.layer = input.layer;
    output.lod = max(log2(SPRITE_TEXTURE_SIZE / max(2.0 * half_height_px, 1.0)), 0.0);

    return output;
}

@fragment
fn fragment_main(input: SpriteOutput) -> @location(0) vec4<f32> {
    if is_below_horizon(unproject(input.position.xy)) {
        discard;
    }

    let color = textureSampleLevel(sprites, clamp_sampler, input.uv, input.layer, input.lod).rgb;

    return vec4<f32>(color * input.intensity, 0.0);
}
