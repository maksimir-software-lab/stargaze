//! Low-detail land outlines for small maps, loaded on first use.

use std::sync::OnceLock;

use stargaze_assets::compression::decompress;

const COASTLINE_DATA: &[u8] = include_bytes!("../../../assets/catalogs/coastlines.bin.zst");
const STEPS_PER_DEGREE: f64 = 100.0;

/// Rings of (longitude, latitude) in degrees.
pub fn land_rings() -> &'static [Vec<(f64, f64)>] {
    static RINGS: OnceLock<Vec<Vec<(f64, f64)>>> = OnceLock::new();

    RINGS.get_or_init(|| {
        decompress(COASTLINE_DATA)
            .map(|bytes| parse(&bytes))
            .unwrap_or_default()
    })
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn read_degrees(bytes: &[u8], offset: usize) -> Option<f64> {
    let value = i16::from_le_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?);

    Some(f64::from(value) / STEPS_PER_DEGREE)
}

fn parse(bytes: &[u8]) -> Vec<Vec<(f64, f64)>> {
    let ring_count = read_u32(bytes, 0).unwrap_or_default() as usize;

    (0..ring_count)
        .scan(4_usize, |offset, _| {
            let point_count = read_u32(bytes, *offset)? as usize;
            let points_start = *offset + 4;
            let ring: Vec<(f64, f64)> = (0..point_count)
                .filter_map(|point| {
                    let point_offset = points_start + point * 4;

                    Some((
                        read_degrees(bytes, point_offset)?,
                        read_degrees(bytes, point_offset + 2)?,
                    ))
                })
                .collect();

            *offset = points_start + point_count * 4;
            Some(ring)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_the_continents() {
        let rings = land_rings();
        let point_count: usize = rings.iter().map(Vec::len).sum();

        assert!(rings.len() > 50);
        assert!(point_count > 3_000);
        assert!(
            rings
                .iter()
                .flatten()
                .all(|(longitude, latitude)| longitude.abs() <= 180.0 && latitude.abs() <= 90.0)
        );
    }
}
