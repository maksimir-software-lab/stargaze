struct Orbit {
    view_projection: mat4x4<f32>,
    inverse_view_projection: mat4x4<f32>,
    camera_position: vec4<f32>,
    sun_direction: vec4<f32>,
    earth_fixed_from_world: mat3x3<f32>,
    observer: vec4<f32>,
};

@group(1) @binding(0) var<uniform> orbit: Orbit;

const EARTH_EDGE_SOFTNESS: f32 = 1.5;

// Whether the straight path from the camera to a world point passes through the Earth.
fn is_behind_earth(position: vec3<f32>) -> bool {
    let camera = orbit.camera_position.xyz;
    let to_point = position - camera;
    let distance = length(to_point);
    let direction = to_point / max(distance, 1e-6);
    let along = -dot(camera, direction);
    let closest = camera + direction * along;

    return along > 0.0 && along < distance && dot(closest, closest) < 0.999;
}

fn screen_from_clip(clip: vec4<f32>) -> vec2<f32> {
    return clip.xy / clip.w * sky.viewport_size_px * 0.5;
}

fn clip_from_offset(clip: vec4<f32>, offset_px: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(clip.xy + offset_px / (sky.viewport_size_px * 0.5) * clip.w, 0.0, clip.w);
}
