//! Texture slots that start as tiny placeholders and are filled once their assets
//! have been transcoded, so startup never waits on image decoding.

use stargaze_assets::{TextureAsset, TextureEncoding, TextureError};
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureSlot {
    MilkyWay,
    Moon,
    Planets,
    SaturnRing,
    Sprites,
    Earth,
    /// Street map tiles stitched for the location globe's current view.
    Map,
    /// The local skyline: terrain altitude for every azimuth.
    Horizon,
}

impl TextureSlot {
    pub const ALL: [Self; 8] = [
        Self::MilkyWay,
        Self::Moon,
        Self::Planets,
        Self::SaturnRing,
        Self::Sprites,
        Self::Earth,
        Self::Map,
        Self::Horizon,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MilkyWay => "milky way",
            Self::Moon => "moon",
            Self::Planets => "planets",
            Self::SaturnRing => "saturn ring",
            Self::Sprites => "sprites",
            Self::Earth => "earth",
            Self::Map => "map",
            Self::Horizon => "horizon",
        }
    }

    pub fn dimension(self) -> wgpu::TextureViewDimension {
        match self {
            Self::Planets | Self::Sprites => wgpu::TextureViewDimension::D2Array,
            Self::MilkyWay
            | Self::Moon
            | Self::SaturnRing
            | Self::Earth
            | Self::Map
            | Self::Horizon => wgpu::TextureViewDimension::D2,
        }
    }

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|slot| *slot == self)
            .unwrap_or_default()
    }
}

pub fn placeholder(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slot: TextureSlot,
) -> wgpu::TextureView {
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some(slot.label()),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[0, 0, 0, 0],
        )
        .create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(slot.dimension()),
            ..Default::default()
        })
}

pub fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slot: TextureSlot,
    bytes: &[u8],
) -> Result<wgpu::TextureView, TextureError> {
    let asset = TextureAsset::parse(bytes)?;
    let format = match asset.encoding {
        TextureEncoding::Rgba8Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
        TextureEncoding::Bc7Srgb => wgpu::TextureFormat::Bc7RgbaUnormSrgb,
        TextureEncoding::Bc7Linear => wgpu::TextureFormat::Bc7RgbaUnorm,
        TextureEncoding::Rg8Linear => wgpu::TextureFormat::Rg8Unorm,
        TextureEncoding::R8Linear => wgpu::TextureFormat::R8Unorm,
    };
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(slot.label()),
            size: wgpu::Extent3d {
                width: asset.width,
                height: asset.height,
                depth_or_array_layers: asset.layer_count,
            },
            mip_level_count: asset.mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        asset.data,
    );

    Ok(texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(slot.dimension()),
        ..Default::default()
    }))
}
