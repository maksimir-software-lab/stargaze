//! A minimal GPU texture container: a fixed header followed by every mip level
//! of every array layer, layer-major, ready for direct upload.

use bytemuck::{Pod, Zeroable};
use thiserror::Error;

const MAGIC: [u8; 4] = *b"SGZT";
const VERSION: u32 = 1;

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureEncoding {
    Rgba8Srgb = 0,
    Bc7Srgb = 1,
    Bc7Linear = 2,
    Rg8Linear = 3,
    R8Linear = 4,
}

impl TextureEncoding {
    fn from_raw(raw: u32) -> Option<Self> {
        [
            Self::Rgba8Srgb,
            Self::Bc7Srgb,
            Self::Bc7Linear,
            Self::Rg8Linear,
            Self::R8Linear,
        ]
        .into_iter()
        .find(|encoding| *encoding as u32 == raw)
    }

    pub fn is_block_compressed(self) -> bool {
        matches!(self, Self::Bc7Srgb | Self::Bc7Linear)
    }

    /// Bytes for one mip level of one layer.
    pub fn level_size_in_bytes(self, width: u32, height: u32) -> usize {
        let (width, height) = (width as usize, height as usize);

        match self {
            Self::Bc7Srgb | Self::Bc7Linear => width.div_ceil(4) * height.div_ceil(4) * 16,
            Self::Rgba8Srgb => width * height * 4,
            Self::Rg8Linear => width * height * 2,
            Self::R8Linear => width * height,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Header {
    magic: [u8; 4],
    version: u32,
    encoding: u32,
    width: u32,
    height: u32,
    layer_count: u32,
    mip_count: u32,
    reserved: u32,
}

#[derive(Debug, Error)]
pub enum TextureError {
    #[error("texture asset is truncated")]
    Truncated,
    #[error("not a stargaze texture asset")]
    Magic,
    #[error("unsupported texture asset version {0}")]
    Version(u32),
    #[error("unknown texture encoding {0}")]
    Encoding(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct TextureAsset<'a> {
    pub encoding: TextureEncoding,
    pub width: u32,
    pub height: u32,
    pub layer_count: u32,
    pub mip_count: u32,
    /// All levels, layer-major: layer 0 mip 0..n, layer 1 mip 0..n, ...
    pub data: &'a [u8],
}

pub fn mip_extent(extent: u32, level: u32) -> u32 {
    (extent >> level).max(1)
}

pub fn mip_count(width: u32, height: u32, minimum_extent: u32) -> u32 {
    (0..u32::BITS)
        .take_while(|&level| mip_extent(width.min(height), level) >= minimum_extent)
        .count() as u32
}

impl<'a> TextureAsset<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, TextureError> {
        let (header_bytes, data) = bytes
            .split_at_checked(size_of::<Header>())
            .ok_or(TextureError::Truncated)?;
        let header: Header = bytemuck::pod_read_unaligned(header_bytes);

        if header.magic != MAGIC {
            return Err(TextureError::Magic);
        }

        if header.version != VERSION {
            return Err(TextureError::Version(header.version));
        }

        let encoding = TextureEncoding::from_raw(header.encoding)
            .ok_or(TextureError::Encoding(header.encoding))?;
        let asset = Self {
            encoding,
            width: header.width,
            height: header.height,
            layer_count: header.layer_count,
            mip_count: header.mip_count,
            data,
        };

        if data.len() < asset.expected_size_in_bytes() {
            return Err(TextureError::Truncated);
        }

        Ok(asset)
    }

    fn layer_size_in_bytes(&self) -> usize {
        (0..self.mip_count)
            .map(|level| {
                self.encoding.level_size_in_bytes(
                    mip_extent(self.width, level),
                    mip_extent(self.height, level),
                )
            })
            .sum()
    }

    fn expected_size_in_bytes(&self) -> usize {
        self.layer_size_in_bytes() * self.layer_count as usize
    }
}

/// Serializes layers whose mip chains are already encoded, layer-major.
pub fn encode_texture(
    encoding: TextureEncoding,
    width: u32,
    height: u32,
    mip_count: u32,
    layers: &[Vec<u8>],
) -> Vec<u8> {
    let header = Header {
        magic: MAGIC,
        version: VERSION,
        encoding: encoding as u32,
        width,
        height,
        layer_count: layers.len() as u32,
        mip_count,
        reserved: 0,
    };

    std::iter::once(bytemuck::bytes_of(&header))
        .chain(layers.iter().map(Vec::as_slice))
        .flatten()
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_layered_texture() {
        let level_sizes = [32_usize, 16];
        let layer: Vec<u8> = vec![7; level_sizes.iter().sum()];
        let bytes = encode_texture(TextureEncoding::Bc7Srgb, 8, 4, 2, &[layer.clone(), layer]);
        let asset = TextureAsset::parse(&bytes).expect("valid texture");

        assert_eq!(asset.layer_count, 2);
        assert_eq!(asset.encoding.level_size_in_bytes(8, 4), 32);
        assert_eq!(mip_count(2_048, 1_024, 4), 9);
    }
}
