use bytemuck::{Pod, Zeroable};

/// Per-frame parameters, laid out to match `Sky` in `common.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct SkyUniforms {
    /// Column-major 3x3 matrix with each column padded to 16 bytes.
    pub horizontal_from_j2000: [[f32; 4]; 3],
    pub camera_from_horizontal: [[f32; 4]; 3],
    pub sun_direction_horizontal: [f32; 4],
    /// Light dome brightness for 16 azimuth sectors (north first, clockwise), relative to the natural sky.
    pub light_domes: [[f32; 4]; 4],
    pub viewport_size_px: [f32; 2],
    /// Physical pixels per unit of `tan(angle / 2)` from the view center.
    pub projection_scale_px: f32,
    /// Physical pixels per logical pixel.
    pub pixel_scale: f32,
    pub years_since_j2000: f32,
    pub limiting_magnitude: f32,
    pub deep_sky_limiting_magnitude: f32,
    pub daylight: f32,
    pub twilight: f32,
    pub exposure: f32,
    pub flags: u32,
    /// Energy of a point source at the limiting magnitude, per logical pixel area.
    pub point_energy: f32,
    pub star_opacity: f32,
    pub galaxy_opacity: f32,
    pub nebula_opacity: f32,
    pub milky_way_intensity: f32,
    pub grid_opacity: f32,
    pub night_vision: f32,
    /// Artificial zenith brightness relative to the natural night sky.
    pub light_pollution: f32,
    pub bloom_strength: f32,
    /// Presentation surface size in physical pixels.
    pub output_size_px: [f32; 2],
    pub render_scale: f32,
    pub spike_strength: f32,
    /// Pick point in render pixels.
    pub pick_point_px: [f32; 2],
    /// Pick radius in logical pixels.
    pub pick_radius_px: f32,
    pub pick_bonus_px_per_magnitude: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkyFlags(u32);

impl SkyFlags {
    pub const REFRACTION: Self = Self(1);
    pub const ATMOSPHERE: Self = Self(2);
    pub const GROUND: Self = Self(4);
    /// The ground follows the local skyline of hills and mountains.
    pub const TERRAIN: Self = Self(8);

    pub const fn empty() -> Self {
        Self(0)
    }

    #[must_use]
    pub const fn with(self, flag: Self, is_enabled: bool) -> Self {
        if is_enabled {
            Self(self.0 | flag.0)
        } else {
            self
        }
    }

    pub const fn bits(self) -> u32 {
        self.0
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    Point = 0,
    Planet = 1,
    Sun = 2,
    Moon = 3,
}

/// Which surface map a body samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceTexture {
    None,
    Moon,
    /// Layer in the planet texture array: Mercury, Venus, Mars, Jupiter, Saturn, Uranus, Neptune.
    Planet(u32),
}

impl SurfaceTexture {
    const NONE_CODE: f32 = -1.0;
    const MOON_CODE: f32 = 100.0;

    fn code(self) -> f32 {
        match self {
            Self::None => Self::NONE_CODE,
            Self::Moon => Self::MOON_CODE,
            Self::Planet(layer) => layer as f32,
        }
    }
}

/// Instance data for Solar System bodies and satellites, matching `BodyInput` in `bodies.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct BodyInstance {
    pub direction_j2000: [f32; 3],
    pub magnitude: f32,
    pub color: [f32; 3],
    pub angular_radius_rad: f32,
    pub sun_direction_j2000: [f32; 3],
    pub kind: u32,
    /// Rows of the rotation from J2000 to the body-fixed frame, each padded to 16 bytes.
    pub body_from_j2000: [[f32; 4]; 3],
    /// Surface texture code, ring flag, opacity, on-screen heading (satellites).
    pub extra: [f32; 4],
}

pub struct BodyAppearance {
    pub kind: BodyKind,
    pub color: [f32; 3],
    pub surface: SurfaceTexture,
    pub has_rings: bool,
    pub opacity: f32,
}

impl BodyInstance {
    pub fn new(
        appearance: &BodyAppearance,
        direction_j2000: [f32; 3],
        magnitude: f32,
        angular_radius_rad: f32,
        sun_direction_j2000: [f32; 3],
        body_from_j2000: [[f32; 3]; 3],
    ) -> Self {
        Self {
            direction_j2000,
            magnitude,
            color: appearance.color,
            angular_radius_rad,
            sun_direction_j2000,
            kind: appearance.kind as u32,
            body_from_j2000: body_from_j2000.map(|[x, y, z]| [x, y, z, 0.0]),
            extra: [
                appearance.surface.code(),
                if appearance.has_rings { 1.0 } else { 0.0 },
                appearance.opacity,
                0.0,
            ],
        }
    }

    #[must_use]
    pub fn with_heading(mut self, heading_rad: f32) -> Self {
        let [surface, rings, opacity, _] = self.extra;

        self.extra = [surface, rings, opacity, heading_rad];
        self
    }
}

/// A thin line fading from one end's alpha to the other's: between two J2000 sky
/// directions in the sky view (`lines.wgsl`), between two world positions in Earth radii
/// in the orbit view (`orbit_lines.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct LineSegment {
    pub start: [f32; 3],
    pub start_alpha: f32,
    pub end: [f32; 3],
    pub end_alpha: f32,
    /// Linear HDR color at full alpha.
    pub color: [f32; 3],
    /// Logical pixels.
    pub width_px: f32,
}

/// A satellite or marker in the orbit view, matching `PointInput` in `orbit_points.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct OrbitPoint {
    /// World position in Earth radii.
    pub position: [f32; 3],
    /// Logical pixels across.
    pub size_px: f32,
    /// Linear HDR color.
    pub color: [f32; 3],
    /// How much of the point still shows while behind the Earth.
    pub occluded_alpha: f32,
}

/// The orbit view camera and Earth, matching `Orbit` in `orbit_common.wgsl`. World space
/// is Earth-centered and inertial (TEME), in Earth radii.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct OrbitUniforms {
    pub view_projection: [[f32; 4]; 4],
    pub inverse_view_projection: [[f32; 4]; 4],
    pub camera_position: [f32; 4],
    pub sun_direction: [f32; 4],
    /// Columns of the rotation from world to Earth-fixed axes, each padded to 16 bytes.
    pub earth_fixed_from_world: [[f32; 4]; 3],
    /// Observer position on the surface (xyz) and marker opacity (w).
    pub observer: [f32; 4],
}

/// Location picker globe, matching `Globe` in `globe.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct GlobeUniforms {
    /// Column-major rotation from Earth-fixed to view coordinates (x right, y up, z toward the viewer).
    pub view_from_earth: [[f32; 4]; 3],
    pub sun_direction_earth: [f32; 4],
    pub center_px: [f32; 2],
    pub radius_px: f32,
    pub opacity: f32,
    pub scrim_opacity: f32,
    pub marker_latitude_rad: f32,
    pub marker_longitude_rad: f32,
    pub marker_opacity: f32,
    /// The street map's Web Mercator rectangle: left, top, width, height in `0..1`.
    pub map_rect: [f32; 4],
    pub map_opacity: f32,
    pub light_pollution_opacity: f32,
    pub padding: [f32; 2],
}
