//! GPU picking: a compute pass scores every visible star and deep-sky object against
//! the pointer and reduces to the best candidate with atomics. Results are read back
//! asynchronously, so the CPU never waits on the GPU.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use bytemuck::{Pod, Zeroable};

const RESULT_SIZE_IN_BYTES: u64 = 8;
const NO_CANDIDATE: u32 = u32::MAX;
/// Low bits of a pick key holding the object's index; the rest hold its score. Stars need
/// room for millions of indices and score within a small radius; deep-sky objects are few
/// but large objects can score far from their center.
const STAR_INDEX_BITS: u32 = 22;
const DEEP_SKY_INDEX_BITS: u32 = 17;
const SCORE_STEPS_PER_PX: f32 = 16.0;
const SCORE_OFFSET_PX: f32 = 8.0;
pub const WORKGROUP_SIZE: u32 = 64;

/// A request to find the objects nearest to a point, in render pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickRequest {
    pub id: u64,
    pub star_count: u32,
    pub deep_sky_count: u32,
    pub is_galaxy_visible: bool,
    pub is_nebula_visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickCandidate {
    pub index: u32,
    /// Distance from the pointer minus a brightness bonus, in logical pixels.
    pub score_px: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickResult {
    pub request_id: u64,
    pub star: Option<PickCandidate>,
    pub deep_sky: Option<PickCandidate>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PickParameters {
    star_count: u32,
    deep_sky_count: u32,
    galaxy_visible: u32,
    nebula_visible: u32,
}

fn decode(key: u32, index_bits: u32) -> Option<PickCandidate> {
    (key != NO_CANDIDATE).then(|| PickCandidate {
        index: key & ((1 << index_bits) - 1),
        score_px: (key >> index_bits) as f32 / SCORE_STEPS_PER_PX - SCORE_OFFSET_PX,
    })
}

pub struct Picker {
    stars_pipeline: wgpu::ComputePipeline,
    deep_sky_pipeline: wgpu::ComputePipeline,
    bind_group: wgpu::BindGroup,
    parameters: wgpu::Buffer,
    results: wgpu::Buffer,
    readback: wgpu::Buffer,
    in_flight: Option<(PickRequest, Arc<AtomicBool>)>,
}

impl Picker {
    pub fn new(
        device: &wgpu::Device,
        scene_layout: &wgpu::BindGroupLayout,
        common_shader: &str,
        star_buffer: &wgpu::Buffer,
        deep_sky_buffer: &wgpu::Buffer,
    ) -> Self {
        let storage = |binding: u32, is_read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage {
                    read_only: is_read_only,
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pick"),
            entries: &[
                storage(0, true),
                storage(1, true),
                storage(2, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let parameters = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pick parameters"),
            size: size_of::<PickParameters>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let results = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pick results"),
            size: RESULT_SIZE_IN_BYTES,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pick readback"),
            size: RESULT_SIZE_IN_BYTES,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pick"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: star_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: deep_sky_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: results.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: parameters.as_entire_binding(),
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pick"),
            source: wgpu::ShaderSource::Wgsl(
                format!("{common_shader}\n{}", include_str!("shaders/pick.wgsl")).into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pick"),
            bind_group_layouts: &[Some(scene_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry_point: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };

        Self {
            stars_pipeline: pipeline("pick_stars"),
            deep_sky_pipeline: pipeline("pick_deep_sky"),
            bind_group,
            parameters,
            results,
            readback,
            in_flight: None,
        }
    }

    /// Whether a new request can be encoded this frame.
    pub fn is_idle(&self) -> bool {
        self.in_flight.is_none()
    }

    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_bind_group: &wgpu::BindGroup,
        request: &PickRequest,
    ) {
        queue.write_buffer(
            &self.parameters,
            0,
            bytemuck::bytes_of(&PickParameters {
                star_count: request.star_count,
                deep_sky_count: request.deep_sky_count,
                galaxy_visible: u32::from(request.is_galaxy_visible),
                nebula_visible: u32::from(request.is_nebula_visible),
            }),
        );
        queue.write_buffer(
            &self.results,
            0,
            bytemuck::cast_slice(&[NO_CANDIDATE, NO_CANDIDATE]),
        );

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("pick"),
                timestamp_writes: None,
            });

            pass.set_bind_group(0, scene_bind_group, &[]);
            pass.set_bind_group(1, &self.bind_group, &[]);

            for (pipeline, count) in [
                (&self.stars_pipeline, request.star_count),
                (&self.deep_sky_pipeline, request.deep_sky_count),
            ] {
                if count > 0 {
                    pass.set_pipeline(pipeline);
                    pass.dispatch_workgroups(count.div_ceil(WORKGROUP_SIZE), 1, 1);
                }
            }
        }

        encoder.copy_buffer_to_buffer(&self.results, 0, &self.readback, 0, RESULT_SIZE_IN_BYTES);
    }

    /// Starts reading back the request encoded this frame, after its submission.
    pub fn begin_readback(&mut self, request: PickRequest) {
        let is_ready = Arc::new(AtomicBool::new(false));
        let callback_flag = is_ready.clone();

        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                if result.is_ok() {
                    callback_flag.store(true, Ordering::Release);
                }
            });
        self.in_flight = Some((request, is_ready));
    }

    /// The result of the in-flight request, once the GPU has delivered it.
    pub fn poll(&mut self, device: &wgpu::Device) -> Option<PickResult> {
        let (request, is_ready) = self.in_flight.as_ref()?;

        if device.poll(wgpu::PollType::Poll).is_err() || !is_ready.load(Ordering::Acquire) {
            return None;
        }

        let keys: [u32; 2] = {
            let view = self.readback.slice(..).get_mapped_range().ok()?;

            bytemuck::pod_read_unaligned(&view)
        };
        let [star, deep_sky] = keys;
        let result = PickResult {
            request_id: request.id,
            star: decode(star, STAR_INDEX_BITS),
            deep_sky: decode(deep_sky, DEEP_SKY_INDEX_BITS),
        };

        self.readback.unmap();
        self.in_flight = None;

        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_packed_candidates() {
        let key = ((12.5 + SCORE_OFFSET_PX) * SCORE_STEPS_PER_PX) as u32;
        let candidate =
            decode((key << DEEP_SKY_INDEX_BITS) | 0x1092, DEEP_SKY_INDEX_BITS).expect("candidate");
        let star = decode((key << STAR_INDEX_BITS) | 0x002d_c6c0, STAR_INDEX_BITS).expect("star");

        assert_eq!(candidate.index, 0x1092);
        assert!((candidate.score_px - 12.5).abs() < 0.1);
        assert_eq!(star.index, 3_000_000);
        assert!((star.score_px - 12.5).abs() < 0.1);
        assert_eq!(decode(NO_CANDIDATE, STAR_INDEX_BITS), None);
    }
}
