struct PointInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) position: vec3<f32>,
    @location(1) size_px: f32,
    @location(2) color: vec3<f32>,
    @location(3) occluded_alpha: f32,
};

struct PointOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) offset: vec2<f32>,
    @location(1) @interpolate(flat) color: vec3<f32>,
};

@vertex
fn vertex_main(input: PointInput) -> PointOutput {
    var output: PointOutput;
    let clip = orbit.view_projection * vec4<f32>(input.position, 1.0);
    let alpha = select(1.0, input.occluded_alpha, is_behind_earth(input.position));

    if clip.w <= 1e-4 || alpha <= 0.0 {
        output.position = CULLED;
        return output;
    }

    let corner = QUAD_CORNERS[input.vertex_index];
    let half_size_px = 0.5 * input.size_px * sky.pixel_scale + sky.pixel_scale;

    output.position = clip_from_offset(clip, corner * half_size_px);
    output.offset = corner * half_size_px / max(0.5 * input.size_px * sky.pixel_scale, 1e-3);
    output.color = input.color * alpha;

    return output;
}

@fragment
fn fragment_main(input: PointOutput) -> @location(0) vec4<f32> {
    let radius_squared = dot(input.offset, input.offset);
    let core = exp(-radius_squared * 2.2);

    return vec4<f32>(input.color * core, 0.0);
}
