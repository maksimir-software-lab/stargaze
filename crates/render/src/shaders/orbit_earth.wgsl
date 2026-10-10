@group(1) @binding(1) var earth: texture_2d<f32>;

const OCEAN_DAY: vec3<f32> = vec3<f32>(0.008, 0.016, 0.034);
const LAND_DAY: vec3<f32> = vec3<f32>(0.036, 0.038, 0.041);
const OCEAN_NIGHT: vec3<f32> = vec3<f32>(0.0012, 0.0016, 0.0028);
const LAND_NIGHT: vec3<f32> = vec3<f32>(0.0026, 0.0028, 0.0032);
const COASTLINE: vec3<f32> = vec3<f32>(0.04, 0.055, 0.08);
const CITY_LIGHTS: vec3<f32> = vec3<f32>(0.9, 0.62, 0.34);
const ATMOSPHERE: vec3<f32> = vec3<f32>(0.18, 0.38, 0.9);
const OBSERVER_MARKER: vec3<f32> = vec3<f32>(0.5, 0.82, 1.0);
const ATMOSPHERE_HEIGHT: f32 = 0.025;
const ATMOSPHERE_STRENGTH: f32 = 0.22;
const LIMB_EXPONENT: f32 = 4.0;
// A wide, soft glow around the planet, as a camera's bloom would show it against black
// space: strongest on the day side, faint around the night side.
const GLOW_HEIGHT: f32 = 0.11;
const GLOW_STRENGTH: f32 = 0.07;
const NIGHT_GLOW_FRACTION: f32 = 0.2;
const EARTH_TEXTURE_WIDTH: f32 = 4096.0;
const COAST_DISTANCE_RANGE_TEXELS: f32 = 4.0;

@vertex
fn vertex_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    return fullscreen_position(vertex_index);
}

fn view_ray(fragment_position: vec2<f32>) -> vec3<f32> {
    let ndc = vec2<f32>(
        fragment_position.x / sky.viewport_size_px.x * 2.0 - 1.0,
        1.0 - fragment_position.y / sky.viewport_size_px.y * 2.0,
    );
    let near = orbit.inverse_view_projection * vec4<f32>(ndc, 0.0, 1.0);

    return normalize(near.xyz / near.w - orbit.camera_position.xyz);
}

@fragment
fn fragment_main(@builtin(position) fragment_position: vec4<f32>) -> @location(0) vec4<f32> {
    let camera = orbit.camera_position.xyz;
    let direction = view_ray(fragment_position.xy);
    let along = -dot(camera, direction);
    let closest = camera + direction * max(along, 0.0);
    let closest_distance = length(closest);
    let radians_per_pixel = length(view_ray(fragment_position.xy + vec2<f32>(0.0, 1.0)) - direction);
    let pixel_world = radians_per_pixel * length(camera);
    let sun = orbit.sun_direction.xyz;
    let rim_lit = smoothstep(-0.25, 0.3, dot(normalize(closest), sun));
    let altitude = max(closest_distance - 1.0, 0.0);
    let glow = ATMOSPHERE * GLOW_STRENGTH * mix(NIGHT_GLOW_FRACTION, 1.0, rim_lit)
        * exp(-altitude / GLOW_HEIGHT);
    let rim = (ATMOSPHERE * ATMOSPHERE_STRENGTH * rim_lit * exp(-altitude / ATMOSPHERE_HEIGHT) + glow)
        * select(0.0, 1.0, along > 0.0);
    let discriminant = along * along - (dot(camera, camera) - 1.0);

    if discriminant < 0.0 || along <= 0.0 {
        return vec4<f32>(rim, 0.0);
    }

    let hit_distance = along - sqrt(discriminant);
    let normal = normalize(camera + direction * hit_distance);
    // A pixel's footprint where the ray meets the ground, which shrinks far below
    // `pixel_world` when the camera skims the surface.
    let surface_pixel_world = radians_per_pixel * hit_distance;
    let earth_fixed = orbit.earth_fixed_from_world * normal;
    let latitude = asin(clamp(earth_fixed.z, -1.0, 1.0));
    let longitude = atan2(earth_fixed.y, earth_fixed.x);
    let uv = vec2<f32>(fract(0.5 + longitude / TAU), 0.5 - latitude / PI);
    let texels_per_pixel = EARTH_TEXTURE_WIDTH / TAU * surface_pixel_world / max(-dot(normal, direction), 0.15);
    let sample = textureSampleLevel(earth, repeat_sampler, uv, max(log2(texels_per_pixel), 0.0)).rg;
    let land = smoothstep(0.47, 0.53, sample.r);
    let coast_distance_px = abs(sample.r - 0.5) * 2.0 * COAST_DISTANCE_RANGE_TEXELS / max(texels_per_pixel, 1e-3);
    let daylight = smoothstep(-0.08, 0.2, dot(normal, sun));
    let surface = mix(mix(OCEAN_NIGHT, LAND_NIGHT, land), mix(OCEAN_DAY, LAND_DAY, land), daylight);
    let coast = (1.0 - smoothstep(0.4, 1.4, coast_distance_px)) * mix(0.35, 1.0, daylight);
    let lights = CITY_LIGHTS * pow(sample.g, 1.6) * 0.9 * (1.0 - daylight);
    let observer_distance = length(normal - normalize(orbit.observer.xyz)) / surface_pixel_world;
    let marker = (1.0 - smoothstep(2.5, 4.0, observer_distance) + 0.6 * (1.0 - smoothstep(0.6, 1.6, abs(observer_distance - 7.0))))
        * orbit.observer.w;
    let edge = 1.0 - smoothstep(1.0 - EARTH_EDGE_SOFTNESS * pixel_world, 1.0, closest_distance);
    // Atmosphere over the surface: only towards the limb, and only where the sun shines.
    let limb = pow(1.0 - clamp(-dot(normal, direction), 0.0, 1.0), LIMB_EXPONENT);
    let surface_haze = ATMOSPHERE * ATMOSPHERE_STRENGTH * limb * smoothstep(-0.25, 0.3, dot(normal, sun));
    let color = mix(surface, COASTLINE * mix(0.4, 1.0, daylight), coast) + lights + surface_haze;
    let shaded = mix(color, OBSERVER_MARKER, clamp(marker, 0.0, 1.0));

    return vec4<f32>(shaded * edge + rim * (1.0 - edge), edge);
}
