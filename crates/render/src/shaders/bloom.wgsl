@group(1) @binding(0) var source: texture_2d<f32>;

@vertex
fn vertex_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    return fullscreen_position(vertex_index);
}

fn sample_source(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(source, clamp_sampler, uv, 0.0).rgb;
}

// 13-tap downsample (Jimenez 2014), weighted to suppress fireflies.
@fragment
fn downsample_main(@builtin(position) fragment_position: vec4<f32>) -> @location(0) vec4<f32> {
    let source_texel = 1.0 / vec2<f32>(textureDimensions(source));
    let target_size = vec2<f32>(textureDimensions(source)) * 0.5;
    let uv = fragment_position.xy / target_size;
    let a = sample_source(uv + source_texel * vec2<f32>(-2.0, -2.0));
    let b = sample_source(uv + source_texel * vec2<f32>(0.0, -2.0));
    let c = sample_source(uv + source_texel * vec2<f32>(2.0, -2.0));
    let d = sample_source(uv + source_texel * vec2<f32>(-2.0, 0.0));
    let e = sample_source(uv);
    let f = sample_source(uv + source_texel * vec2<f32>(2.0, 0.0));
    let g = sample_source(uv + source_texel * vec2<f32>(-2.0, 2.0));
    let h = sample_source(uv + source_texel * vec2<f32>(0.0, 2.0));
    let i = sample_source(uv + source_texel * vec2<f32>(2.0, 2.0));
    let j = sample_source(uv + source_texel * vec2<f32>(-1.0, -1.0));
    let k = sample_source(uv + source_texel * vec2<f32>(1.0, -1.0));
    let l = sample_source(uv + source_texel * vec2<f32>(-1.0, 1.0));
    let m = sample_source(uv + source_texel * vec2<f32>(1.0, 1.0));
    let color = e * 0.125 + (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (j + k + l + m) * 0.125;

    return vec4<f32>(color / (1.0 + luminance(color) * 0.25), 1.0);
}

// 3x3 tent upsample, blended additively onto the next larger level.
@fragment
fn upsample_main(@builtin(position) fragment_position: vec4<f32>) -> @location(0) vec4<f32> {
    let source_texel = 1.0 / vec2<f32>(textureDimensions(source));
    let uv = fragment_position.xy / (vec2<f32>(textureDimensions(source)) * 2.0);
    let color = sample_source(uv) * 4.0
        + (sample_source(uv + vec2<f32>(source_texel.x, 0.0)) + sample_source(uv - vec2<f32>(source_texel.x, 0.0))
            + sample_source(uv + vec2<f32>(0.0, source_texel.y)) + sample_source(uv - vec2<f32>(0.0, source_texel.y))) * 2.0
        + sample_source(uv + source_texel) + sample_source(uv - source_texel)
        + sample_source(uv + vec2<f32>(source_texel.x, -source_texel.y)) + sample_source(uv + vec2<f32>(-source_texel.x, source_texel.y));

    return vec4<f32>(color / 16.0, 1.0);
}
