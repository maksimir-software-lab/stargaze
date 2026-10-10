//! A minimal Mapbox Vector Tile decoder: layers, feature types, the few properties the
//! map style reads, and geometry decoded into tile-space paths.

const WIRE_VARINT: u64 = 0;
const WIRE_FIXED64: u64 = 1;
const WIRE_LENGTH_DELIMITED: u64 = 2;
const WIRE_FIXED32: u64 = 5;
const TILE_LAYERS: u64 = 3;
const LAYER_NAME: u64 = 1;
const LAYER_FEATURES: u64 = 2;
const LAYER_KEYS: u64 = 3;
const LAYER_VALUES: u64 = 4;
const LAYER_EXTENT: u64 = 5;
const FEATURE_TAGS: u64 = 2;
const FEATURE_TYPE: u64 = 3;
const FEATURE_GEOMETRY: u64 = 4;
const VALUE_STRING: u64 = 1;
const VALUE_INT: u64 = 4;
const VALUE_UINT: u64 = 5;
const VALUE_SINT: u64 = 6;
const COMMAND_MOVE_TO: u32 = 1;
const COMMAND_LINE_TO: u32 = 2;
const COMMAND_CLOSE_PATH: u32 = 7;
const DEFAULT_EXTENT: u32 = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryKind {
    Point,
    Line,
    Polygon,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Text(String),
    Number(i64),
    Other,
}

#[derive(Clone, Debug)]
pub struct Feature {
    pub kind: GeometryKind,
    pub class: Option<String>,
    /// Rings or lines in tile units, `0..extent` across the tile.
    pub paths: Vec<Vec<(f32, f32)>>,
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub extent: u32,
    pub features: Vec<Feature>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn is_done(&self) -> bool {
        self.offset >= self.bytes.len()
    }

    fn varint(&mut self) -> Option<u64> {
        let (value, length) = self
            .bytes
            .get(self.offset..)?
            .iter()
            .take(10)
            .enumerate()
            .try_fold((0_u64, 0_usize), |(value, _), (index, byte)| {
                let next = value | (u64::from(byte & 0x7f) << (7 * index));

                if byte & 0x80 == 0 {
                    Err((next, index + 1))
                } else {
                    Ok((next, index + 1))
                }
            })
            .err()?;

        self.offset += length;

        Some(value)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let length = usize::try_from(self.varint()?).ok()?;
        let slice = self.bytes.get(self.offset..self.offset + length)?;

        self.offset += length;

        Some(slice)
    }

    /// The next field number and wire type.
    fn key(&mut self) -> Option<(u64, u64)> {
        let key = self.varint()?;

        Some((key >> 3, key & 0x7))
    }

    fn skip(&mut self, wire_type: u64) -> Option<()> {
        match wire_type {
            WIRE_VARINT => self.varint().map(|_| ()),
            WIRE_FIXED64 => {
                self.offset += 8;
                Some(())
            }
            WIRE_LENGTH_DELIMITED => self.bytes().map(|_| ()),
            WIRE_FIXED32 => {
                self.offset += 4;
                Some(())
            }
            _ => None,
        }
    }

    fn packed(&mut self) -> Option<Vec<u32>> {
        let mut packed = Reader::new(self.bytes()?);
        let mut values = Vec::new();

        while !packed.is_done() {
            values.push(u32::try_from(packed.varint()?).ok()?);
        }

        Some(values)
    }
}

fn zigzag(value: u32) -> i32 {
    (value >> 1) as i32 ^ -((value & 1) as i32)
}

fn decode_value(bytes: &[u8]) -> Value {
    let mut reader = Reader::new(bytes);

    while let Some((field, wire_type)) = reader.key() {
        let value = match (field, wire_type) {
            (VALUE_STRING, WIRE_LENGTH_DELIMITED) => reader
                .bytes()
                .map(|text| Value::Text(String::from_utf8_lossy(text).into_owned())),
            (VALUE_INT | VALUE_UINT, WIRE_VARINT) => {
                reader.varint().map(|number| Value::Number(number as i64))
            }
            (VALUE_SINT, WIRE_VARINT) => reader
                .varint()
                .map(|number| Value::Number(((number >> 1) as i64) ^ -((number & 1) as i64))),
            _ => reader.skip(wire_type).map(|()| Value::Other),
        };

        match value {
            Some(Value::Other) => {}
            Some(value) => return value,
            None => return Value::Other,
        }
    }

    Value::Other
}

/// Turns `MoveTo` / `LineTo` / `ClosePath` commands into paths in tile units.
fn decode_geometry(commands: &[u32]) -> Vec<Vec<(f32, f32)>> {
    let mut paths: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut cursor = (0_i32, 0_i32);
    let mut index = 0;

    while let Some(command) = commands.get(index) {
        let (id, count) = (command & 0x7, (command >> 3) as usize);

        index += 1;

        match id {
            COMMAND_MOVE_TO | COMMAND_LINE_TO => {
                for _ in 0..count {
                    let (Some(dx), Some(dy)) = (commands.get(index), commands.get(index + 1))
                    else {
                        return paths;
                    };

                    cursor = (cursor.0 + zigzag(*dx), cursor.1 + zigzag(*dy));
                    index += 2;

                    let point = (cursor.0 as f32, cursor.1 as f32);

                    match (id, paths.last_mut()) {
                        (COMMAND_LINE_TO, Some(path)) => path.push(point),
                        _ => paths.push(vec![point]),
                    }
                }
            }
            COMMAND_CLOSE_PATH => {
                if let Some(path) = paths.last_mut()
                    && let Some(first) = path.first().copied()
                {
                    path.push(first);
                }
            }
            _ => return paths,
        }
    }

    paths
}

fn decode_feature(bytes: &[u8], keys: &[String], values: &[Value]) -> Option<Feature> {
    let mut reader = Reader::new(bytes);
    let mut tags = Vec::new();
    let mut kind = None;
    let mut geometry = Vec::new();

    while let Some((field, wire_type)) = reader.key() {
        match (field, wire_type) {
            (FEATURE_TAGS, WIRE_LENGTH_DELIMITED) => tags = reader.packed()?,
            (FEATURE_TYPE, WIRE_VARINT) => {
                kind = match reader.varint()? {
                    1 => Some(GeometryKind::Point),
                    2 => Some(GeometryKind::Line),
                    3 => Some(GeometryKind::Polygon),
                    _ => None,
                };
            }
            (FEATURE_GEOMETRY, WIRE_LENGTH_DELIMITED) => geometry = reader.packed()?,
            _ => reader.skip(wire_type)?,
        }
    }

    let property = |name: &str| {
        tags.as_chunks::<2>().0.iter().find_map(|[key, value]| {
            keys.get(*key as usize)
                .is_some_and(|key| key == name)
                .then(|| values.get(*value as usize))
                .flatten()
        })
    };

    Some(Feature {
        kind: kind?,
        class: match property("class") {
            Some(Value::Text(class)) => Some(class.clone()),
            _ => None,
        },
        paths: decode_geometry(&geometry),
    })
}

fn decode_layer(bytes: &[u8]) -> Option<Layer> {
    let mut reader = Reader::new(bytes);
    let mut name = String::new();
    let mut extent = DEFAULT_EXTENT;
    let mut keys = Vec::new();
    let mut values = Vec::new();
    let mut feature_bytes = Vec::new();

    while let Some((field, wire_type)) = reader.key() {
        match (field, wire_type) {
            (LAYER_NAME, WIRE_LENGTH_DELIMITED) => {
                name = String::from_utf8_lossy(reader.bytes()?).into_owned();
            }
            (LAYER_FEATURES, WIRE_LENGTH_DELIMITED) => feature_bytes.push(reader.bytes()?),
            (LAYER_KEYS, WIRE_LENGTH_DELIMITED) => {
                keys.push(String::from_utf8_lossy(reader.bytes()?).into_owned());
            }
            (LAYER_VALUES, WIRE_LENGTH_DELIMITED) => values.push(decode_value(reader.bytes()?)),
            (LAYER_EXTENT, WIRE_VARINT) => extent = u32::try_from(reader.varint()?).ok()?,
            _ => reader.skip(wire_type)?,
        }
    }

    Some(Layer {
        name,
        extent,
        features: feature_bytes
            .into_iter()
            .filter_map(|feature| decode_feature(feature, &keys, &values))
            .collect(),
    })
}

/// Decodes the layers of a tile; malformed layers are skipped.
pub fn decode_tile(bytes: &[u8]) -> Vec<Layer> {
    let mut reader = Reader::new(bytes);
    let mut layers = Vec::new();

    while let Some((field, wire_type)) = reader.key() {
        match (field, wire_type) {
            (TILE_LAYERS, WIRE_LENGTH_DELIMITED) => {
                if let Some(layer) = reader.bytes().and_then(decode_layer) {
                    layers.push(layer);
                }
            }
            _ => {
                if reader.skip(wire_type).is_none() {
                    break;
                }
            }
        }
    }

    layers
}

#[cfg(test)]
mod tests {
    use super::*;

    const SARAJEVO_TILE: &[u8] = include_bytes!("__test__/z10_566_374.pbf");

    #[test]
    fn decodes_an_openmaptiles_tile() {
        let layers = decode_tile(SARAJEVO_TILE);
        let names: Vec<&str> = layers.iter().map(|layer| layer.name.as_str()).collect();

        assert!(names.contains(&"landcover"), "{names:?}");
        assert!(names.contains(&"waterway"), "{names:?}");
        assert!(names.contains(&"transportation"), "{names:?}");

        let roads = layers
            .iter()
            .find(|layer| layer.name == "transportation")
            .expect("roads");

        assert!(roads.features.iter().any(|feature| {
            feature.kind == GeometryKind::Line && feature.class.as_deref() == Some("primary")
        }));
        assert!(roads.features.iter().all(|feature| {
            feature
                .paths
                .iter()
                .flatten()
                .all(|(x, y)| (-1_000.0..5_200.0).contains(x) && (-1_000.0..5_200.0).contains(y))
        }));
    }

    #[test]
    fn closes_polygon_rings() {
        let square = [9, 0, 0, 26, 20, 0, 0, 20, 19, 0, 15];
        let [ring] = decode_geometry(&square).try_into().expect("one ring");

        assert_eq!(ring.first(), ring.last());
        assert_eq!(ring.len(), 5);
    }
}
