override ENCODE_SRGB: bool = true;

@group(1) @binding(0) var hdr: texture_2d<f32>;
@group(1) @binding(1) var bloom: texture_2d<f32>;

const DITHER_AMPLITUDE: f32 = 1.0 / 255.0;
const VIGNETTE_STRENGTH: f32 = 0.16;
const NIGHT_VISION_TINT: vec3<f32> = vec3<f32>(1.0, 0.035, 0.0);
const NIGHT_VISION_GAIN: f32 = 0.8;

@vertex
fn vertex_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    return fullscreen_position(vertex_index);
}

fn encode_srgb(linear: vec3<f32>) -> vec3<f32> {
    let low = linear * 12.92;
    let high = 1.055 * pow(linear, vec3<f32>(1.0 / 2.4)) - 0.055;

    return select(high, low, linear <= vec3<f32>(0.0031308));
}

fn interleaved_gradient_noise(position: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(position, vec2<f32>(0.06711056, 0.00583715))));
}

fn night_vision(color: vec3<f32>) -> vec3<f32> {
    return NIGHT_VISION_TINT * pow(luminance(color), 0.85) * NIGHT_VISION_GAIN;
}

@fragment
fn fragment_main(@builtin(position) fragment_position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = fragment_position.xy / sky.output.xy;
    let radiance = textureSampleLevel(hdr, clamp_sampler, uv, 0.0).rgb
        + textureSampleLevel(bloom, clamp_sampler, uv, 0.0).rgb * sky.bloom_strength;
    let centered = (uv - 0.5) * vec2<f32>(sky.output.x / sky.output.y, 1.0);
    let vignette = 1.0 - VIGNETTE_STRENGTH * smoothstep(0.35, 1.1, length(centered));
    let mapped = (1.0 - exp(-max(radiance, vec3<f32>(0.0)) * sky.exposure)) * vignette;
    let tinted = mix(mapped, night_vision(mapped), sky.night_vision);

    if !ENCODE_SRGB {
        return vec4<f32>(tinted, 1.0);
    }

    let dither = (interleaved_gradient_noise(fragment_position.xy) - 0.5) * DITHER_AMPLITUDE;

    return vec4<f32>(encode_srgb(tinted) + dither, 1.0);
}
