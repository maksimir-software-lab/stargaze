use std::{borrow::Cow, mem::size_of};

use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use stargaze_assets::{TextureError, mip_extent};
use thiserror::Error;
use wgpu::util::DeviceExt;

use crate::{
    picking::{PickRequest, PickResult, Picker},
    textures::{TextureSlot, placeholder, upload},
    uniforms::{BodyInstance, GlobeUniforms, LineSegment, OrbitPoint, OrbitUniforms, SkyUniforms},
};

/// Half the memory of `Rgba16Float`, with ample range and precision for additive light.
const COMPACT_HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg11b10Ufloat;
const FALLBACK_HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const MIN_RENDER_SCALE: f32 = 0.25;
const QUAD_VERTEX_COUNT: u32 = 6;
const FULLSCREEN_VERTEX_COUNT: u32 = 3;
const INITIAL_BODY_CAPACITY: usize = 256;
const INITIAL_LINE_CAPACITY: usize = 1_024;
const INITIAL_ORBIT_POINT_CAPACITY: usize = 16_384;
const BLOOM_LEVEL_COUNT: usize = 5;
const STAR_RECORD_STRIDE: u64 = 16;
const DEEP_SKY_RECORD_STRIDE: u64 = 44;
const SPRITE_RECORD_STRIDE: u64 = 44;
const COMMON_SHADER: &str = include_str!("shaders/common.wgsl");
const ORBIT_EARTH_SHADER: &str = concat!(
    include_str!("shaders/orbit_common.wgsl"),
    "\n",
    include_str!("shaders/orbit_earth.wgsl")
);
const ORBIT_POINTS_SHADER: &str = concat!(
    include_str!("shaders/orbit_common.wgsl"),
    "\n",
    include_str!("shaders/orbit_points.wgsl")
);
const ORBIT_LINES_SHADER: &str = concat!(
    include_str!("shaders/orbit_common.wgsl"),
    "\n",
    include_str!("shaders/orbit_lines.wgsl")
);
const STAR_ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
    0 => Uint32x2,
    1 => Uint32x2,
];
const DEEP_SKY_ATTRIBUTES: [wgpu::VertexAttribute; 8] = [
    vertex_attribute(0, wgpu::VertexFormat::Float32x3, 0),
    vertex_attribute(1, wgpu::VertexFormat::Float32, 12),
    vertex_attribute(2, wgpu::VertexFormat::Float32, 16),
    vertex_attribute(3, wgpu::VertexFormat::Float32, 20),
    vertex_attribute(4, wgpu::VertexFormat::Float32, 24),
    vertex_attribute(5, wgpu::VertexFormat::Uint32, 28),
    vertex_attribute(6, wgpu::VertexFormat::Uint32, 32),
    vertex_attribute(7, wgpu::VertexFormat::Float32, 40),
];
const SPRITE_ATTRIBUTES: [wgpu::VertexAttribute; 8] = [
    vertex_attribute(0, wgpu::VertexFormat::Float32x3, 0),
    vertex_attribute(1, wgpu::VertexFormat::Float32, 12),
    vertex_attribute(2, wgpu::VertexFormat::Float32, 16),
    vertex_attribute(3, wgpu::VertexFormat::Float32, 20),
    vertex_attribute(4, wgpu::VertexFormat::Float32, 24),
    vertex_attribute(5, wgpu::VertexFormat::Float32, 28),
    vertex_attribute(6, wgpu::VertexFormat::Uint32, 32),
    vertex_attribute(7, wgpu::VertexFormat::Uint32, 40),
];
const BODY_ATTRIBUTES: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32,
    2 => Float32x3,
    3 => Float32,
    4 => Float32x3,
    5 => Uint32,
    6 => Float32x4,
    7 => Float32x4,
    8 => Float32x4,
    9 => Float32x4,
];

const LINE_ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32,
    2 => Float32x3,
    3 => Float32,
    4 => Float32x3,
    5 => Float32,
];
const ORBIT_POINT_ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32,
    2 => Float32x3,
    3 => Float32,
];
const ORBIT_POINT_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [Some(instanced(
    size_of::<OrbitPoint>() as u64,
    &ORBIT_POINT_ATTRIBUTES,
))];
const LINE_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [Some(instanced(
    size_of::<LineSegment>() as u64,
    &LINE_ATTRIBUTES,
))];
const STAR_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(instanced(STAR_RECORD_STRIDE, &STAR_ATTRIBUTES))];
const DEEP_SKY_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [Some(instanced(
    DEEP_SKY_RECORD_STRIDE,
    &DEEP_SKY_ATTRIBUTES,
))];
const SPRITE_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
    [Some(instanced(SPRITE_RECORD_STRIDE, &SPRITE_ATTRIBUTES))];
const BODY_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [Some(instanced(
    size_of::<BodyInstance>() as u64,
    &BODY_ATTRIBUTES,
))];

const fn instanced(
    array_stride: u64,
    attributes: &'static [wgpu::VertexAttribute],
) -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes,
    }
}

const fn vertex_attribute(
    shader_location: u32,
    format: wgpu::VertexFormat,
    offset: u64,
) -> wgpu::VertexAttribute {
    wgpu::VertexAttribute {
        format,
        offset,
        shader_location,
    }
}

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("failed to create the presentation surface: {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    #[error("no compatible GPU adapter: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("failed to open the GPU device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("the presentation surface supports no usable format")]
    UnsupportedSurface,
    #[error("this GPU does not support BC texture compression")]
    MissingTextureCompression,
    #[error("invalid texture asset: {0}")]
    Texture(#[from] TextureError),
}

/// Catalog records uploaded once, ready for the GPU. Textures arrive later through
/// `SkyRenderer::set_texture`.
pub struct StaticAssets<'a> {
    /// Stars brighter than the zoning threshold, sorted by magnitude.
    pub star_bytes: &'a [u8],
    /// Fainter stars in sky-zone order, drawn by the ranges each frame names.
    pub zoned_star_bytes: &'a [u8],
    pub deep_sky_bytes: &'a [u8],
    pub sprite_bytes: &'a [u8],
}

pub struct Frame<'a> {
    /// Presentation surface size in physical pixels.
    pub size_px: [u32; 2],
    /// Fraction of the surface resolution the scene renders at.
    pub render_scale: f32,
    pub uniforms: SkyUniforms,
    pub star_count: u32,
    /// Ranges of zoned faint stars in view.
    pub zoned_star_ranges: &'a [std::ops::Range<u32>],
    pub deep_sky_count: u32,
    pub sprite_count: u32,
    pub bodies: &'a [BodyInstance],
    pub lines: &'a [LineSegment],
    pub globe: Option<GlobeUniforms>,
    pub pick: Option<PickRequest>,
    /// When present, the orbit view replaces the sky's foreground.
    pub orbit: Option<OrbitScene<'a>>,
}

/// The Earth-centered orbit view: camera, satellites and orbit lines in Earth radii.
pub struct OrbitScene<'a> {
    pub uniforms: OrbitUniforms,
    pub points: &'a [OrbitPoint],
    pub lines: &'a [LineSegment],
}

/// What happened when a frame was rendered.
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderOutcome {
    /// `false` when the surface was not ready and the frame should be retried.
    pub is_presented: bool,
    /// A pick result from an earlier frame, if one just arrived.
    pub pick: Option<PickResult>,
}

/// The render resolution for a surface size and render scale.
pub fn scene_size(size_px: [u32; 2], render_scale: f32) -> [u32; 2] {
    let scale = render_scale.clamp(MIN_RENDER_SCALE, 1.0);

    size_px.map(|extent| ((extent as f32 * scale).round() as u32).max(1))
}

struct Pipelines {
    sky: wgpu::RenderPipeline,
    deep_sky: wgpu::RenderPipeline,
    sprites: wgpu::RenderPipeline,
    stars: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    bodies: wgpu::RenderPipeline,
    bloom_downsample: wgpu::RenderPipeline,
    bloom_upsample: wgpu::RenderPipeline,
    tonemap: wgpu::RenderPipeline,
    globe: wgpu::RenderPipeline,
    orbit_earth: wgpu::RenderPipeline,
    orbit_points: wgpu::RenderPipeline,
    orbit_lines: wgpu::RenderPipeline,
}

struct BloomLevel {
    view: wgpu::TextureView,
    /// Samples this level, for the next downsample or the upsample into the larger level.
    source_bind_group: wgpu::BindGroup,
}

struct RenderTargets {
    hdr_view: wgpu::TextureView,
    hdr_source_bind_group: wgpu::BindGroup,
    bloom_levels: Vec<BloomLevel>,
    tonemap_bind_group: wgpu::BindGroup,
}

struct Layouts {
    scene: wgpu::BindGroupLayout,
    single_texture: wgpu::BindGroupLayout,
    tonemap: wgpu::BindGroupLayout,
    globe: wgpu::BindGroupLayout,
}

pub struct SkyRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    hdr_format: wgpu::TextureFormat,
    pipelines: Pipelines,
    layouts: Layouts,
    uniform_buffer: wgpu::Buffer,
    repeat_sampler: wgpu::Sampler,
    clamp_sampler: wgpu::Sampler,
    texture_views: Vec<wgpu::TextureView>,
    scene_bind_group: wgpu::BindGroup,
    globe_buffer: wgpu::Buffer,
    globe_bind_group: wgpu::BindGroup,
    targets: RenderTargets,
    scene_size_px: [u32; 2],
    picker: Picker,
    star_buffer: wgpu::Buffer,
    zoned_star_buffer: wgpu::Buffer,
    deep_sky_buffer: wgpu::Buffer,
    sprite_buffer: wgpu::Buffer,
    body_buffer: wgpu::Buffer,
    body_capacity: usize,
    line_buffer: wgpu::Buffer,
    line_capacity: usize,
    orbit_buffer: wgpu::Buffer,
    orbit_bind_group: wgpu::BindGroup,
    orbit_point_buffer: wgpu::Buffer,
    orbit_point_capacity: usize,
    orbit_line_buffer: wgpu::Buffer,
    orbit_line_capacity: usize,
}

impl SkyRenderer {
    /// # Safety
    ///
    /// The handles must describe a live native view that outlives the renderer.
    pub unsafe fn new(
        display_handle: RawDisplayHandle,
        window_handle: RawWindowHandle,
        size_px: [u32; 2],
        assets: &StaticAssets<'_>,
    ) -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        // SAFETY: the caller guarantees the handles stay valid for the renderer's lifetime.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(display_handle),
                raw_window_handle: window_handle,
            })
        }?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;

        if !adapter
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        {
            return Err(RenderError::MissingTextureCompression);
        }

        let is_compact_hdr_supported = adapter
            .features()
            .contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE);
        let hdr_format = if is_compact_hdr_supported {
            COMPACT_HDR_FORMAT
        } else {
            FALLBACK_HDR_FORMAT
        };
        let required_features = if is_compact_hdr_supported {
            wgpu::Features::TEXTURE_COMPRESSION_BC | wgpu::Features::RG11B10UFLOAT_RENDERABLE
        } else {
            wgpu::Features::TEXTURE_COMPRESSION_BC
        };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("stargaze"),
                required_features,
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                ..Default::default()
            }))?;

        log::info!("rendering with {:?}", adapter.get_info());

        let capabilities = surface.get_capabilities(&adapter);
        let surface_format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|format| capabilities.formats.contains(format))
        .or_else(|| capabilities.formats.first().copied())
        .ok_or(RenderError::UnsupportedSurface)?;
        let [width, height] = size_px.map(|extent| extent.max(1));
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width,
            height,
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: Vec::new(),
            ..surface
                .get_default_config(&adapter, width, height)
                .ok_or(RenderError::UnsupportedSurface)?
        };

        surface.configure(&device, &surface_config);

        let layouts = Layouts::new(&device);
        let uniform_buffer =
            create_uniform_buffer(&device, "sky uniforms", size_of::<SkyUniforms>());
        let globe_buffer =
            create_uniform_buffer(&device, "globe uniforms", size_of::<GlobeUniforms>());
        let repeat_sampler = sampler(&device, wgpu::AddressMode::Repeat);
        let clamp_sampler = sampler(&device, wgpu::AddressMode::ClampToEdge);
        let texture_views: Vec<wgpu::TextureView> = TextureSlot::ALL
            .iter()
            .map(|slot| placeholder(&device, &queue, *slot))
            .collect();
        let scene_bind_group = scene_bind_group(
            &device,
            &layouts.scene,
            &uniform_buffer,
            &repeat_sampler,
            &clamp_sampler,
            &texture_views,
        );
        let globe_bind_group =
            earth_bind_group(&device, &layouts.globe, &globe_buffer, &texture_views);
        let orbit_buffer =
            create_uniform_buffer(&device, "orbit uniforms", size_of::<OrbitUniforms>());
        let orbit_bind_group =
            earth_bind_group(&device, &layouts.globe, &orbit_buffer, &texture_views);
        let star_buffer = static_buffer(&device, "stars", assets.star_bytes);
        let deep_sky_buffer = static_buffer(&device, "deep sky", assets.deep_sky_bytes);
        let picker = Picker::new(
            &device,
            &layouts.scene,
            COMMON_SHADER,
            &star_buffer,
            &deep_sky_buffer,
        );
        let pipelines = Pipelines::new(&device, &layouts, surface_format, hdr_format);
        let targets = RenderTargets::new(&device, &layouts, hdr_format, [width, height]);

        Ok(Self {
            star_buffer,
            zoned_star_buffer: static_buffer(&device, "zoned stars", assets.zoned_star_bytes),
            deep_sky_buffer,
            sprite_buffer: static_buffer(&device, "sprites", assets.sprite_bytes),
            hdr_format,
            repeat_sampler,
            clamp_sampler,
            texture_views,
            scene_size_px: [width, height],
            picker,
            body_buffer: body_buffer(&device, INITIAL_BODY_CAPACITY),
            body_capacity: INITIAL_BODY_CAPACITY,
            line_buffer: line_buffer(&device, INITIAL_LINE_CAPACITY),
            line_capacity: INITIAL_LINE_CAPACITY,
            orbit_buffer,
            orbit_bind_group,
            orbit_point_buffer: instance_buffer(
                &device,
                "orbit points",
                INITIAL_ORBIT_POINT_CAPACITY * size_of::<OrbitPoint>(),
            ),
            orbit_point_capacity: INITIAL_ORBIT_POINT_CAPACITY,
            orbit_line_buffer: line_buffer(&device, INITIAL_LINE_CAPACITY),
            orbit_line_capacity: INITIAL_LINE_CAPACITY,
            device,
            queue,
            surface,
            surface_config,
            pipelines,
            layouts,
            uniform_buffer,
            scene_bind_group,
            globe_buffer,
            globe_bind_group,
            targets,
        })
    }

    /// Replaces a placeholder or earlier texture with a transcoded texture asset.
    pub fn set_texture(&mut self, slot: TextureSlot, bytes: &[u8]) -> Result<(), RenderError> {
        let view = upload(&self.device, &self.queue, slot, bytes)?;

        if let Some(existing) = self.texture_views.get_mut(slot.index()) {
            *existing = view;
        }

        self.scene_bind_group = scene_bind_group(
            &self.device,
            &self.layouts.scene,
            &self.uniform_buffer,
            &self.repeat_sampler,
            &self.clamp_sampler,
            &self.texture_views,
        );
        self.globe_bind_group = earth_bind_group(
            &self.device,
            &self.layouts.globe,
            &self.globe_buffer,
            &self.texture_views,
        );
        self.orbit_bind_group = earth_bind_group(
            &self.device,
            &self.layouts.globe,
            &self.orbit_buffer,
            &self.texture_views,
        );

        Ok(())
    }

    /// Draws and presents a frame.
    pub fn render(&mut self, frame: &Frame<'_>) -> RenderOutcome {
        let pick = self.picker.poll(&self.device);

        self.resize(frame.size_px, frame.render_scale);

        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.surface_config);
                return RenderOutcome {
                    is_presented: false,
                    pick,
                };
            }
            status => {
                log::debug!("skipping frame: {status:?}");
                return RenderOutcome {
                    is_presented: false,
                    pick,
                };
            }
        };
        let surface_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        self.queue
            .write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&frame.uniforms));
        self.upload_bodies(frame.bodies);
        self.upload_lines(frame.lines);

        if let Some(orbit) = &frame.orbit {
            self.queue
                .write_buffer(&self.orbit_buffer, 0, bytemuck::bytes_of(&orbit.uniforms));
            self.upload_orbit(orbit);
        }

        if let Some(globe) = &frame.globe {
            self.queue
                .write_buffer(&self.globe_buffer, 0, bytemuck::bytes_of(globe));
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("sky frame"),
            });

        let maybe_pick_request = frame.pick.filter(|_| self.picker.is_idle());

        if let Some(request) = &maybe_pick_request {
            self.picker
                .encode(&self.queue, &mut encoder, &self.scene_bind_group, request);
        }

        self.encode_scene(&mut encoder, frame);
        self.encode_bloom(&mut encoder);

        {
            let mut pass = begin_pass(&mut encoder, "tonemap", &surface_view, true);

            pass.set_bind_group(0, &self.scene_bind_group, &[]);
            pass.set_bind_group(1, &self.targets.tonemap_bind_group, &[]);
            pass.set_pipeline(&self.pipelines.tonemap);
            pass.draw(0..FULLSCREEN_VERTEX_COUNT, 0..1);

            if frame.globe.is_some() {
                pass.set_bind_group(1, &self.globe_bind_group, &[]);
                pass.set_pipeline(&self.pipelines.globe);
                pass.draw(0..FULLSCREEN_VERTEX_COUNT, 0..1);
            }
        }

        self.queue.submit([encoder.finish()]);
        self.queue.present(surface_texture);

        if let Some(request) = maybe_pick_request {
            self.picker.begin_readback(request);
        }

        RenderOutcome {
            is_presented: true,
            pick,
        }
    }

    /// The scene's render resolution in physical pixels.
    pub fn scene_size_px(&self) -> [u32; 2] {
        self.scene_size_px
    }

    fn encode_scene(&self, encoder: &mut wgpu::CommandEncoder, frame: &Frame<'_>) {
        let mut pass = begin_pass(encoder, "scene", &self.targets.hdr_view, true);

        pass.set_bind_group(0, &self.scene_bind_group, &[]);
        pass.set_pipeline(&self.pipelines.sky);
        pass.draw(0..FULLSCREEN_VERTEX_COUNT, 0..1);

        if let Some(orbit) = &frame.orbit {
            if frame.star_count > 0 {
                pass.set_pipeline(&self.pipelines.stars);
                pass.set_vertex_buffer(0, self.star_buffer.slice(..));
                pass.draw(0..QUAD_VERTEX_COUNT, 0..frame.star_count);
            }

            pass.set_bind_group(1, &self.orbit_bind_group, &[]);
            pass.set_pipeline(&self.pipelines.orbit_earth);
            pass.draw(0..FULLSCREEN_VERTEX_COUNT, 0..1);

            for (pipeline, buffer, instance_count) in [
                (
                    &self.pipelines.orbit_lines,
                    &self.orbit_line_buffer,
                    orbit.lines.len(),
                ),
                (
                    &self.pipelines.orbit_points,
                    &self.orbit_point_buffer,
                    orbit.points.len(),
                ),
            ] {
                if instance_count > 0 {
                    pass.set_pipeline(pipeline);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..QUAD_VERTEX_COUNT, 0..instance_count as u32);
                }
            }

            return;
        }

        let instanced_draws = [
            (
                &self.pipelines.deep_sky,
                &self.deep_sky_buffer,
                frame.deep_sky_count,
            ),
            (
                &self.pipelines.sprites,
                &self.sprite_buffer,
                frame.sprite_count,
            ),
            (&self.pipelines.stars, &self.star_buffer, frame.star_count),
            (
                &self.pipelines.lines,
                &self.line_buffer,
                frame.lines.len() as u32,
            ),
            (
                &self.pipelines.bodies,
                &self.body_buffer,
                frame.bodies.len() as u32,
            ),
        ];

        for (pipeline, buffer, instance_count) in instanced_draws {
            if instance_count == 0 {
                continue;
            }

            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..QUAD_VERTEX_COUNT, 0..instance_count);
        }

        if !frame.zoned_star_ranges.is_empty() {
            pass.set_pipeline(&self.pipelines.stars);
            pass.set_vertex_buffer(0, self.zoned_star_buffer.slice(..));

            for range in frame.zoned_star_ranges {
                pass.draw(0..QUAD_VERTEX_COUNT, range.clone());
            }
        }
    }

    fn encode_bloom(&self, encoder: &mut wgpu::CommandEncoder) {
        let levels = &self.targets.bloom_levels;
        let sources = std::iter::once(&self.targets.hdr_source_bind_group)
            .chain(levels.iter().map(|level| &level.source_bind_group));

        for (level, source) in levels.iter().zip(sources) {
            let mut pass = begin_pass(encoder, "bloom downsample", &level.view, true);

            pass.set_bind_group(0, &self.scene_bind_group, &[]);
            pass.set_bind_group(1, source, &[]);
            pass.set_pipeline(&self.pipelines.bloom_downsample);
            pass.draw(0..FULLSCREEN_VERTEX_COUNT, 0..1);
        }

        for (larger, smaller) in levels.iter().zip(levels.iter().skip(1)).rev() {
            let mut pass = begin_pass(encoder, "bloom upsample", &larger.view, false);

            pass.set_bind_group(0, &self.scene_bind_group, &[]);
            pass.set_bind_group(1, &smaller.source_bind_group, &[]);
            pass.set_pipeline(&self.pipelines.bloom_upsample);
            pass.draw(0..FULLSCREEN_VERTEX_COUNT, 0..1);
        }
    }

    fn resize(&mut self, size_px: [u32; 2], render_scale: f32) {
        let [width, height] = size_px.map(|extent| extent.max(1));
        let scene_size_px = scene_size(size_px, render_scale);

        if self.surface_config.width != width || self.surface_config.height != height {
            self.surface_config.width = width;
            self.surface_config.height = height;
            self.surface.configure(&self.device, &self.surface_config);
        }

        if self.scene_size_px != scene_size_px {
            self.scene_size_px = scene_size_px;
            self.targets =
                RenderTargets::new(&self.device, &self.layouts, self.hdr_format, scene_size_px);
        }
    }

    fn upload_orbit(&mut self, orbit: &OrbitScene<'_>) {
        if orbit.points.len() > self.orbit_point_capacity {
            self.orbit_point_capacity = orbit.points.len().next_power_of_two();
            self.orbit_point_buffer = instance_buffer(
                &self.device,
                "orbit points",
                self.orbit_point_capacity * size_of::<OrbitPoint>(),
            );
        }

        if orbit.lines.len() > self.orbit_line_capacity {
            self.orbit_line_capacity = orbit.lines.len().next_power_of_two();
            self.orbit_line_buffer = line_buffer(&self.device, self.orbit_line_capacity);
        }

        if !orbit.points.is_empty() {
            self.queue.write_buffer(
                &self.orbit_point_buffer,
                0,
                bytemuck::cast_slice(orbit.points),
            );
        }

        if !orbit.lines.is_empty() {
            self.queue.write_buffer(
                &self.orbit_line_buffer,
                0,
                bytemuck::cast_slice(orbit.lines),
            );
        }
    }

    fn upload_lines(&mut self, lines: &[LineSegment]) {
        if lines.len() > self.line_capacity {
            self.line_capacity = lines.len().next_power_of_two();
            self.line_buffer = line_buffer(&self.device, self.line_capacity);
        }

        if !lines.is_empty() {
            self.queue
                .write_buffer(&self.line_buffer, 0, bytemuck::cast_slice(lines));
        }
    }

    fn upload_bodies(&mut self, bodies: &[BodyInstance]) {
        if bodies.len() > self.body_capacity {
            self.body_capacity = bodies.len().next_power_of_two();
            self.body_buffer = body_buffer(&self.device, self.body_capacity);
        }

        if !bodies.is_empty() {
            self.queue
                .write_buffer(&self.body_buffer, 0, bytemuck::cast_slice(bodies));
        }
    }
}

impl Layouts {
    fn new(device: &wgpu::Device) -> Self {
        let texture_binding =
            |binding: u32, view_dimension: wgpu::TextureViewDimension| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension,
                    multisampled: false,
                },
                count: None,
            };
        let sampler_binding = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let scene = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene"),
            entries: &[
                uniform_binding(0),
                sampler_binding(1),
                sampler_binding(2),
                texture_binding(3, wgpu::TextureViewDimension::D2),
                texture_binding(4, wgpu::TextureViewDimension::D2),
                texture_binding(5, wgpu::TextureViewDimension::D2Array),
                texture_binding(6, wgpu::TextureViewDimension::D2),
                texture_binding(7, wgpu::TextureViewDimension::D2Array),
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE,
                    ..texture_binding(8, wgpu::TextureViewDimension::D2)
                },
            ],
        });
        let single_texture = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("single texture"),
            entries: &[texture_binding(0, wgpu::TextureViewDimension::D2)],
        });
        let tonemap = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tonemap"),
            entries: &[
                texture_binding(0, wgpu::TextureViewDimension::D2),
                texture_binding(1, wgpu::TextureViewDimension::D2),
            ],
        });

        let globe = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globe"),
            entries: &[
                uniform_binding(0),
                texture_binding(1, wgpu::TextureViewDimension::D2),
                texture_binding(2, wgpu::TextureViewDimension::D2),
            ],
        });

        Self {
            scene,
            single_texture,
            tonemap,
            globe,
        }
    }
}

fn uniform_binding(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

impl RenderTargets {
    fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        format: wgpu::TextureFormat,
        [width, height]: [u32; 2],
    ) -> Self {
        let hdr_view = render_target(device, "hdr", format, width, height);
        let source_bind_group = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bloom source"),
                layout: &layouts.single_texture,
                entries: &[texture_entry(0, view)],
            })
        };
        let bloom_levels: Vec<BloomLevel> = (1..=BLOOM_LEVEL_COUNT as u32)
            .map(|level| {
                let view = render_target(
                    device,
                    "bloom",
                    format,
                    mip_extent(width, level),
                    mip_extent(height, level),
                );

                BloomLevel {
                    source_bind_group: source_bind_group(&view),
                    view,
                }
            })
            .collect();
        let bloom_view = &bloom_levels
            .first()
            .expect("bloom has at least one level")
            .view;
        let tonemap_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tonemap"),
            layout: &layouts.tonemap,
            entries: &[texture_entry(0, &hdr_view), texture_entry(1, bloom_view)],
        });

        Self {
            hdr_source_bind_group: source_bind_group(&hdr_view),
            hdr_view,
            bloom_levels,
            tonemap_bind_group,
        }
    }
}

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        surface_format: wgpu::TextureFormat,
        hdr_format: wgpu::TextureFormat,
    ) -> Self {
        let layout = |label: &str, groups: &[&wgpu::BindGroupLayout]| {
            let groups: Vec<Option<&wgpu::BindGroupLayout>> =
                groups.iter().copied().map(Some).collect();

            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &groups,
                immediate_size: 0,
            })
        };
        let scene_layout = layout("scene", &[&layouts.scene]);
        let bloom_layout = layout("bloom", &[&layouts.scene, &layouts.single_texture]);
        let tonemap_layout = layout("tonemap", &[&layouts.scene, &layouts.tonemap]);
        let globe_layout = layout("globe", &[&layouts.scene, &layouts.globe]);
        let orbit_layout = layout("orbit", &[&layouts.scene, &layouts.globe]);
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        let premultiplied = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let encode_srgb = if surface_format.is_srgb() { 0.0 } else { 1.0 };
        let build = |description: PipelineDescription<'_>| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(description.label),
                source: wgpu::ShaderSource::Wgsl(Cow::Owned(format!(
                    "{COMMON_SHADER}\n{}",
                    description.source
                ))),
            });

            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(description.label),
                layout: Some(description.layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: description.buffers,
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(description.fragment_entry),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: description.constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: description.format,
                        blend: description.blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let scene_pass = |label: &'static str,
                          source: &'static str,
                          buffers: &'static [Option<wgpu::VertexBufferLayout<'static>>],
                          blend: Option<wgpu::BlendState>| {
            build(PipelineDescription {
                label,
                source,
                fragment_entry: "fragment_main",
                layout: &scene_layout,
                buffers,
                format: hdr_format,
                blend,
                constants: &[],
            })
        };

        Self {
            sky: scene_pass("sky", include_str!("shaders/sky.wgsl"), &[], None),
            deep_sky: scene_pass(
                "deep sky",
                include_str!("shaders/deep_sky.wgsl"),
                &DEEP_SKY_BUFFERS,
                Some(additive),
            ),
            sprites: scene_pass(
                "sprites",
                include_str!("shaders/sprites.wgsl"),
                &SPRITE_BUFFERS,
                Some(additive),
            ),
            stars: scene_pass(
                "stars",
                include_str!("shaders/stars.wgsl"),
                &STAR_BUFFERS,
                Some(additive),
            ),
            lines: scene_pass(
                "lines",
                include_str!("shaders/lines.wgsl"),
                &LINE_BUFFERS,
                Some(additive),
            ),
            bodies: scene_pass(
                "bodies",
                include_str!("shaders/bodies.wgsl"),
                &BODY_BUFFERS,
                Some(premultiplied),
            ),
            bloom_downsample: build(PipelineDescription {
                label: "bloom downsample",
                source: include_str!("shaders/bloom.wgsl"),
                fragment_entry: "downsample_main",
                layout: &bloom_layout,
                buffers: &[],
                format: hdr_format,
                blend: None,
                constants: &[],
            }),
            bloom_upsample: build(PipelineDescription {
                label: "bloom upsample",
                source: include_str!("shaders/bloom.wgsl"),
                fragment_entry: "upsample_main",
                layout: &bloom_layout,
                buffers: &[],
                format: hdr_format,
                blend: Some(additive),
                constants: &[],
            }),
            tonemap: build(PipelineDescription {
                label: "tonemap",
                source: include_str!("shaders/tonemap.wgsl"),
                fragment_entry: "fragment_main",
                layout: &tonemap_layout,
                buffers: &[],
                format: surface_format,
                blend: None,
                constants: &[("ENCODE_SRGB", encode_srgb)],
            }),
            orbit_earth: build(PipelineDescription {
                label: "orbit earth",
                source: ORBIT_EARTH_SHADER,
                fragment_entry: "fragment_main",
                layout: &orbit_layout,
                buffers: &[],
                format: hdr_format,
                blend: Some(premultiplied),
                constants: &[],
            }),
            orbit_points: build(PipelineDescription {
                label: "orbit points",
                source: ORBIT_POINTS_SHADER,
                fragment_entry: "fragment_main",
                layout: &orbit_layout,
                buffers: &ORBIT_POINT_BUFFERS,
                format: hdr_format,
                blend: Some(additive),
                constants: &[],
            }),
            orbit_lines: build(PipelineDescription {
                label: "orbit lines",
                source: ORBIT_LINES_SHADER,
                fragment_entry: "fragment_main",
                layout: &orbit_layout,
                buffers: &LINE_BUFFERS,
                format: hdr_format,
                blend: Some(additive),
                constants: &[],
            }),
            globe: build(PipelineDescription {
                label: "globe",
                source: include_str!("shaders/globe.wgsl"),
                fragment_entry: "fragment_main",
                layout: &globe_layout,
                buffers: &[],
                format: surface_format,
                blend: Some(premultiplied),
                constants: &[("ENCODE_SRGB", encode_srgb)],
            }),
        }
    }
}

struct PipelineDescription<'a> {
    label: &'a str,
    source: &'a str,
    fragment_entry: &'a str,
    layout: &'a wgpu::PipelineLayout,
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    constants: &'a [(&'a str, f64)],
}

fn begin_pass<'encoder>(
    encoder: &'encoder mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    is_cleared: bool,
) -> wgpu::RenderPass<'encoder> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: if is_cleared {
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                } else {
                    wgpu::LoadOp::Load
                },
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

fn render_target(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn scene_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buffer: &wgpu::Buffer,
    repeat_sampler: &wgpu::Sampler,
    clamp_sampler: &wgpu::Sampler,
    texture_views: &[wgpu::TextureView],
) -> wgpu::BindGroup {
    let view = |slot: TextureSlot| {
        texture_views
            .get(slot.index())
            .expect("every slot has a view")
    };

    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(repeat_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(clamp_sampler),
            },
            texture_entry(3, view(TextureSlot::MilkyWay)),
            texture_entry(4, view(TextureSlot::Moon)),
            texture_entry(5, view(TextureSlot::Planets)),
            texture_entry(6, view(TextureSlot::SaturnRing)),
            texture_entry(7, view(TextureSlot::Sprites)),
            texture_entry(8, view(TextureSlot::Horizon)),
        ],
    })
}

fn earth_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globe_buffer: &wgpu::Buffer,
    texture_views: &[wgpu::TextureView],
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("globe"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globe_buffer.as_entire_binding(),
            },
            texture_entry(
                1,
                texture_views
                    .get(TextureSlot::Earth.index())
                    .expect("earth slot"),
            ),
            texture_entry(
                2,
                texture_views
                    .get(TextureSlot::Map.index())
                    .expect("map slot"),
            ),
        ],
    })
}

fn texture_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

fn sampler(device: &wgpu::Device, address_mode: wgpu::AddressMode) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("linear"),
        address_mode_u: address_mode,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: 4,
        ..Default::default()
    })
}

fn create_uniform_buffer(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn static_buffer(device: &wgpu::Device, label: &str, contents: &[u8]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: if contents.is_empty() {
            &[0; 64]
        } else {
            contents
        },
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
    })
}

fn instance_buffer(device: &wgpu::Device, label: &str, size_in_bytes: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size_in_bytes as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn line_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("lines"),
        size: (capacity * size_of::<LineSegment>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn body_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("bodies"),
        size: (capacity * size_of::<BodyInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_validate() {
        let shaders = [
            include_str!("shaders/sky.wgsl"),
            include_str!("shaders/deep_sky.wgsl"),
            include_str!("shaders/sprites.wgsl"),
            include_str!("shaders/stars.wgsl"),
            include_str!("shaders/bodies.wgsl"),
            include_str!("shaders/lines.wgsl"),
            include_str!("shaders/bloom.wgsl"),
            include_str!("shaders/tonemap.wgsl"),
            include_str!("shaders/globe.wgsl"),
            include_str!("shaders/pick.wgsl"),
            ORBIT_EARTH_SHADER,
            ORBIT_POINTS_SHADER,
            ORBIT_LINES_SHADER,
        ];

        for shader in shaders {
            let source = format!("{COMMON_SHADER}\n{shader}");
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));

            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        }
    }

    #[test]
    fn uniform_layouts_match_shaders() {
        assert_eq!(size_of::<SkyUniforms>(), 288);
        assert_eq!(size_of::<BodyInstance>(), 112);
        assert_eq!(size_of::<GlobeUniforms>(), 128);
        assert_eq!(size_of::<LineSegment>(), 48);
        assert_eq!(size_of::<OrbitPoint>(), 32);
        assert_eq!(size_of::<OrbitUniforms>(), 224);
    }
}
