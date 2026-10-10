//! Zstandard-compressed blobs, decoded with a pure Rust decoder.

use std::io::Read;

use ruzstd::decoding::StreamingDecoder;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CompressionError {
    #[error("corrupt zstd stream: {0}")]
    Corrupt(String),
}

pub fn decompress(bytes: &[u8]) -> Result<Vec<u8>, CompressionError> {
    let mut decoder = StreamingDecoder::new(bytes)
        .map_err(|error| CompressionError::Corrupt(error.to_string()))?;
    let mut output = Vec::new();

    decoder
        .read_to_end(&mut output)
        .map_err(|error| CompressionError::Corrupt(error.to_string()))?;

    Ok(output)
}
