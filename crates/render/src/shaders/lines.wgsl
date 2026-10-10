struct LineInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) start: vec3<f32>,
    @location(1) start_alpha: f32,
    @location(2) end: vec3<f32>,
    @location(3) end_alpha: f32,
    @location(4) color: vec3<f32>,
    @location(5) width_px: f32,
};

struct LineOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) across_px: f32,
    @location(1) alpha: f32,
    @location(2) @interpolate(flat) color: vec3<f32>,
    @location(3) @interpolate(flat) half_width_px: f32,
};

const BEHIND_CAMERA_LIMIT: f32 = -0.5;
const EDGE_SOFTNESS_PX: f32 = 1.0;

@vertex
fn vertex_main(input: LineInput) -> LineOutput {
    var output: LineOutput;
    let start_camera = camera_from_horizontal(apparent_horizontal(input.start));
    let end_camera = camera_from_horizontal(apparent_horizontal(input.end));

    if min(start_camera.z, end_camera.z) < BEHIND_CAMERA_LIMIT {
        output.position = CULLED;
        return output;
    }

    let start_px = project(start_camera);
    let end_px = project(end_camera);
    let along = end_px - start_px;
    let length_px = length(along);

    if length_px < 1e-3 {
        output.position = CULLED;
        return output;
    }

    let direction = along / length_px;
    let normal = vec2<f32>(-direction.y, direction.x);
    let half_width_px = 0.5 * input.width_px * sky.pixel_scale;
    let corner = QUAD_CORNERS[input.vertex_index];
    let is_end = corner.x > 0.0;
    let across_px = corner.y * (half_width_px + EDGE_SOFTNESS_PX * sky.pixel_scale);

    output.position = clip_from_screen(select(start_px, end_px, is_end) + normal * across_px);
    output.across_px = across_px;
    output.alpha = select(input.start_alpha, input.end_alpha, is_end);
    output.color = input.color;
    output.half_width_px = half_width_px;

    return output;
}

@fragment
fn fragment_main(input: LineOutput) -> @location(0) vec4<f32> {
    if is_below_horizon(unproject(input.position.xy)) {
        discard;
    }

    let softness_px = EDGE_SOFTNESS_PX * sky.pixel_scale;
    let coverage = 1.0 - smoothstep(input.half_width_px, input.half_width_px + softness_px, abs(input.across_px));

    return vec4<f32>(input.color * input.alpha * coverage, 0.0);
}
