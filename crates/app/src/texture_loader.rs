//! Turns the embedded JPEG XL archives into GPU textures off the main thread. The
//! transcoded results are cached on disk, so only the first launch pays for them.

use std::{ffi::c_void, fs, path::PathBuf};

use anyhow::{Context, Result};
use rayon::prelude::*;
use stargaze_assets::{
    archive::Archive,
    transcode::{transcode_color_layers, transcode_two_channel_map},
};
use stargaze_render::TextureSlot;

const TEXTURE_ARCHIVE: &[u8] = include_bytes!("../../../assets/textures/textures.sgza");
const SPRITE_ARCHIVE: &[u8] = include_bytes!("../../../assets/textures/sprites.sgza");
const CACHE_FORMAT_VERSION: u64 = 1;
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Textures needed for the first frames; the Earth map waits for the globe.
pub const SKY_SLOTS: [TextureSlot; 5] = [
    TextureSlot::MilkyWay,
    TextureSlot::Moon,
    TextureSlot::Planets,
    TextureSlot::SaturnRing,
    TextureSlot::Sprites,
];

fn fnv1a(sources: &[&[u8]]) -> u64 {
    sources
        .iter()
        .flat_map(|source| source.iter())
        .fold(FNV_OFFSET_BASIS ^ CACHE_FORMAT_VERSION, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME)
        })
}

fn sources(slot: TextureSlot) -> Result<Vec<&'static [u8]>> {
    let (archive_bytes, prefix) = match slot {
        TextureSlot::MilkyWay => (TEXTURE_ARCHIVE, "milky_way"),
        TextureSlot::Moon => (TEXTURE_ARCHIVE, "moon"),
        TextureSlot::Planets => (TEXTURE_ARCHIVE, "planet/"),
        TextureSlot::SaturnRing => (TEXTURE_ARCHIVE, "saturn_ring"),
        TextureSlot::Earth => (TEXTURE_ARCHIVE, "earth"),
        TextureSlot::Sprites => (SPRITE_ARCHIVE, "sprite/"),
        TextureSlot::Map => anyhow::bail!("the street map is built from downloaded tiles"),
        TextureSlot::Horizon => anyhow::bail!("the skyline is traced from downloaded terrain"),
    };
    let archive = Archive::parse(archive_bytes).context("reading a texture archive")?;
    let mut entries: Vec<(&str, &[u8])> = archive.with_prefix(prefix).collect();

    entries.sort_unstable_by_key(|(name, _)| *name);

    anyhow::ensure!(!entries.is_empty(), "no {prefix} textures in the archive");

    Ok(entries.into_iter().map(|(_, bytes)| bytes).collect())
}

fn cache_path(slot: TextureSlot, hash: u64) -> Option<PathBuf> {
    dirs::cache_dir().map(|directory| {
        directory.join("stargaze").join("textures").join(format!(
            "{}-{hash:016x}.sgzt",
            slot.label().replace(' ', "_")
        ))
    })
}

fn transcode(slot: TextureSlot, sources: &[&[u8]]) -> Result<Vec<u8>> {
    let texture = match (slot, sources) {
        (TextureSlot::Earth, [map]) => transcode_two_channel_map(map)?,
        _ => transcode_color_layers(sources)?,
    };

    Ok(texture)
}

/// A GPU-ready texture for a slot, from the disk cache or freshly transcoded.
pub fn load(slot: TextureSlot) -> Result<Vec<u8>> {
    let slot_sources = sources(slot)?;
    let maybe_cache_path = cache_path(slot, fnv1a(&slot_sources));

    if let Some(cached) = maybe_cache_path
        .as_ref()
        .and_then(|path| fs::read(path).ok())
    {
        return Ok(cached);
    }

    let texture = transcode(slot, &slot_sources)?;

    if let Some(path) = maybe_cache_path {
        let is_written = path
            .parent()
            .is_some_and(|directory| fs::create_dir_all(directory).is_ok())
            && fs::write(&path, &texture).is_ok();

        if !is_written {
            log::warn!("could not cache the {} texture", slot.label());
        }
    }

    Ok(texture)
}

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

/// Returns the transcoder's freed scratch memory to the system; the allocator
/// otherwise keeps those pages dirty for the life of the process.
pub fn release_scratch_memory() {
    // SAFETY: a null zone asks every malloc zone to release free pages; goal 0 means all.
    unsafe {
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

/// Loads several slots in parallel, keeping those that succeed.
pub fn load_all(slots: &[TextureSlot]) -> Vec<(TextureSlot, Vec<u8>)> {
    slots
        .par_iter()
        .filter_map(|&slot| match load(slot) {
            Ok(texture) => Some((slot, texture)),
            Err(error) => {
                log::error!("could not load the {} texture: {error:#}", slot.label());
                None
            }
        })
        .collect()
}
