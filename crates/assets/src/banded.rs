//! A byte grid split into horizontal bands that are compressed independently, so a
//! reader can decompress only the rows it needs.
//!
//! Layout: `SGZB`, width, height, rows per band, band count (all u32), then a u64
//! offset and length per band, then the zstd-compressed bands.

use thiserror::Error;

use crate::compression::{CompressionError, decompress};

const MAGIC: [u8; 4] = *b"SGZB";
const HEADER_WORDS: usize = 5;

#[derive(Debug, Error)]
pub enum BandedError {
    #[error("banded grid is truncated")]
    Truncated,
    #[error("not a banded grid")]
    Magic,
    #[error(transparent)]
    Compression(#[from] CompressionError),
}

pub struct BandedGrid<'a> {
    pub width: usize,
    pub height: usize,
    pub rows_per_band: usize,
    bands: Vec<&'a [u8]>,
}

impl<'a> BandedGrid<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, BandedError> {
        let word = |index: usize| -> Result<u32, BandedError> {
            bytes
                .get(index * 4..index * 4 + 4)
                .and_then(|slice| slice.try_into().ok())
                .map(u32::from_le_bytes)
                .ok_or(BandedError::Truncated)
        };

        if bytes.get(..4) != Some(MAGIC.as_slice()) {
            return Err(BandedError::Magic);
        }

        let [width, height, rows_per_band, band_count] =
            [1, 2, 3, 4].map(|index| word(index).unwrap_or(0) as usize);
        let table_start = HEADER_WORDS * 4;
        let bands = (0..band_count)
            .map(|band| {
                let entry = table_start + band * 16;
                let read_u64 = |offset: usize| {
                    bytes
                        .get(offset..offset + 8)
                        .and_then(|slice| slice.try_into().ok())
                        .map(u64::from_le_bytes)
                        .ok_or(BandedError::Truncated)
                };
                let start = read_u64(entry)? as usize;
                let length = read_u64(entry + 8)? as usize;

                bytes
                    .get(start..start + length)
                    .ok_or(BandedError::Truncated)
            })
            .collect::<Result<_, _>>()?;

        Ok(Self {
            width,
            height,
            rows_per_band,
            bands,
        })
    }

    pub fn band_count(&self) -> usize {
        self.bands.len()
    }

    /// Decompresses one band: `rows_per_band` rows of `width` bytes (fewer for the last band).
    pub fn band(&self, index: usize) -> Result<Vec<u8>, BandedError> {
        Ok(decompress(
            self.bands.get(index).ok_or(BandedError::Truncated)?,
        )?)
    }
}

pub fn encode_banded(
    width: u32,
    height: u32,
    rows_per_band: u32,
    compressed_bands: &[Vec<u8>],
) -> Vec<u8> {
    let table_length = compressed_bands.len() * 16;
    let mut offset = (HEADER_WORDS * 4 + table_length) as u64;
    let header = [width, height, rows_per_band, compressed_bands.len() as u32];
    let table: Vec<u8> = compressed_bands
        .iter()
        .flat_map(|band| {
            let entry = [offset.to_le_bytes(), (band.len() as u64).to_le_bytes()].concat();

            offset += band.len() as u64;
            entry
        })
        .collect();

    MAGIC
        .iter()
        .copied()
        .chain(header.iter().flat_map(|word| word.to_le_bytes()))
        .chain(table)
        .chain(compressed_bands.iter().flatten().copied())
        .collect()
}
