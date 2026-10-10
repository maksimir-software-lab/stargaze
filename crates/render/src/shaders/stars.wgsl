struct StarInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) position: vec2<u32>,
    @location(1) motion_and_photometry: vec2<u32>,
};

struct PointOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) offset_px: vec2<f32>,
    @location(1) @interpolate(flat) color: vec3<f32>,
    @location(2) @interpolate(flat) spread: vec4<f32>,
    @location(3) @interpolate(flat) spikes: vec2<f32>,
};

const COLOR_SATURATION: f32 = 1.0;
const SPIKE_ENERGY_THRESHOLD: f32 = 4.0;
const SPIKE_ENERGY_FRACTION: f32 = 0.018;
const SPIKE_LENGTH_PER_SQRT_ENERGY_PX: f32 = 9.0;
const SPIKE_WIDTH_PX: f32 = 0.55;
const SPIKE_ANGLE: f32 = 0.785398;
// Longest spike as a share of the viewport height, so zooming in never grows spikes past the view.
const MAX_SPIKE_VIEW_FRACTION: f32 = 0.2;

fn temperature_from_color_index(color_index: f32) -> f32 {
    let clamped = clamp(color_index, -0.4, 2.0);

    return 4600.0 * (1.0 / (0.92 * clamped + 1.7) + 1.0 / (0.92 * clamped + 0.62));
}

// Linear RGB of a black body, normalized to unit luminance.
fn black_body_color(temperature_kelvin: f32) -> vec3<f32> {
    let hecto_kelvin = temperature_kelvin / 100.0;
    let red = select(329.698727446 * pow(max(hecto_kelvin - 60.0, 1e-3), -0.1332047592), 255.0, hecto_kelvin <= 66.0);
    let green = select(
        288.1221695283 * pow(max(hecto_kelvin - 60.0, 1e-3), -0.0755148492),
        99.4708025861 * log(hecto_kelvin) - 161.1195681661,
        hecto_kelvin <= 66.0,
    );
    let blue = select(
        select(138.5177312231 * log(max(hecto_kelvin - 10.0, 1e-3)) - 305.0447927307, 0.0, hecto_kelvin <= 19.0),
        255.0,
        hecto_kelvin >= 66.0,
    );
    let display = clamp(vec3<f32>(red, green, blue) / 255.0, vec3<f32>(0.0), vec3<f32>(1.0));
    let linear = pow(display, vec3<f32>(2.2));
    let saturated = mix(vec3<f32>(luminance(linear)), linear, COLOR_SATURATION);

    return saturated / max(luminance(saturated), 1e-3);
}

@vertex
fn vertex_main(input: StarInput) -> PointOutput {
    var output: PointOutput;
    let star = decode_star(input.position.x, input.position.y, input.motion_and_photometry.x, input.motion_and_photometry.y);
    let horizontal = apparent_horizontal(star.direction);
    let camera = camera_from_horizontal(horizontal);
    let magnitude = star.magnitude + extinction_magnitudes(horizontal);
    let energy = point_energy(magnitude, sky.limiting_magnitude) * sky.star_opacity;

    if is_below_horizon(horizontal) || camera.z < -0.9 || energy < 1e-4 {
        output.position = CULLED;
        return output;
    }

    let spread = point_spread(energy);
    let pixel_area = sky.pixel_scale * sky.pixel_scale;
    let spike_energy = select(0.0, SPIKE_ENERGY_FRACTION * (energy - SPIKE_ENERGY_THRESHOLD * pixel_area), energy > SPIKE_ENERGY_THRESHOLD * pixel_area)
        * (1.0 - sky.daylight) * sky.output.w;
    let spike_length = min(
        SPIKE_LENGTH_PER_SQRT_ENERGY_PX * sqrt(energy / pixel_area) * sky.pixel_scale,
        MAX_SPIKE_VIEW_FRACTION * sky.viewport_size_px.y,
    );
    let radius = max(point_spread_radius(spread), select(0.0, spike_length, spike_energy > 0.0));
    let center_px = project(camera);

    if any(abs(center_px) - radius > sky.viewport_size_px * 0.5) {
        output.position = CULLED;
        return output;
    }

    let offset_px = QUAD_CORNERS[input.vertex_index] * radius;

    output.position = clip_from_screen(center_px + offset_px);
    output.offset_px = offset_px;
    output.color = black_body_color(temperature_from_color_index(star.color_index));
    output.spread = vec4<f32>(spread.energy, spread.sigma, spread.halo_energy, spread.halo_sigma);
    output.spikes = vec2<f32>(spike_energy, spike_length);

    return output;
}

fn spike(along: f32, across: f32, energy: f32, length: f32) -> f32 {
    let width = SPIKE_WIDTH_PX * sky.pixel_scale;
    let falloff = exp(-3.0 * abs(along) / length) * (1.0 - smoothstep(0.7 * length, length, abs(along)));

    return energy / (length * width * 2.5) * exp(-across * across / (2.0 * width * width)) * falloff;
}

@fragment
fn fragment_main(input: PointOutput) -> @location(0) vec4<f32> {
    let spread = PointSpread(input.spread.x, input.spread.y, input.spread.z, input.spread.w);
    let core = point_spread_intensity(spread, dot(input.offset_px, input.offset_px));
    let rotated = vec2<f32>(
        input.offset_px.x * cos(SPIKE_ANGLE) - input.offset_px.y * sin(SPIKE_ANGLE),
        input.offset_px.x * sin(SPIKE_ANGLE) + input.offset_px.y * cos(SPIKE_ANGLE),
    );
    let spikes = select(
        0.0,
        spike(rotated.x, rotated.y, input.spikes.x, input.spikes.y) + spike(rotated.y, rotated.x, input.spikes.x, input.spikes.y),
        input.spikes.x > 0.0,
    );

    return vec4<f32>(input.color * (core + spikes), 0.0);
}
