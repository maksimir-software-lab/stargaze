//! Binary asset formats shared by the stargaze data pipeline (`xtask`) and the app,
//! plus the texture transcoder that turns compact JPEG XL sources into GPU textures.

pub mod archive;
pub mod banded;
pub mod compression;
pub mod places;
pub mod texture;
#[cfg(feature = "transcode")]
pub mod transcode;

pub use texture::{
    TextureAsset, TextureEncoding, TextureError, encode_texture, mip_count, mip_extent,
};
