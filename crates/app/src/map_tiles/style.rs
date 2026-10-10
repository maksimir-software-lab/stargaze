//! A minimal monochrome map style: land, water, green areas, a few road classes and buildings
//! when close. Rendered on the CPU into 512 px tiles.

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use super::mvt::{Feature, GeometryKind, Layer};

pub const TILE_SIZE_PX: u32 = 512;

const LAND: [u8; 3] = [30, 30, 31];
const WATER: [u8; 3] = [14, 14, 16];
const WOOD: [u8; 3] = [34, 34, 35];
const GRASS: [u8; 3] = [32, 32, 33];
const PARK: [u8; 3] = [35, 35, 36];
const URBAN: [u8; 3] = [36, 36, 38];
const BUILDING: [u8; 3] = [48, 48, 50];
const MAJOR_ROAD: [u8; 3] = [118, 118, 122];
const ROAD: [u8; 3] = [88, 88, 92];
const MINOR_ROAD: [u8; 3] = [58, 58, 61];
const RAIL: [u8; 3] = [52, 52, 55];
const WATERWAY: [u8; 3] = [18, 18, 21];
const BUILDINGS_MIN_ZOOM: u8 = 14;
const MINOR_ROADS_MIN_ZOOM: u8 = 12;
/// Road widths are given at this zoom and halve for every zoom level out.
const REFERENCE_ZOOM: f32 = 14.0;
const MIN_LINE_WIDTH_PX: f32 = 0.6;
const MAJOR_ROAD_MIN_WIDTH_PX: f32 = 1.4;
const ROAD_MIN_WIDTH_PX: f32 = 1.0;
const SECONDARY_ROAD_MIN_WIDTH_PX: f32 = 0.8;

fn paint(rgb: [u8; 3]) -> Paint<'static> {
    let [red, green, blue] = rgb;
    let mut paint = Paint::default();

    paint.set_color_rgba8(red, green, blue, u8::MAX);
    paint.anti_alias = true;
    paint
}

fn features<'a>(layers: &'a [Layer], name: &'a str) -> impl Iterator<Item = &'a Feature> {
    layers
        .iter()
        .filter(move |layer| layer.name == name)
        .flat_map(|layer| &layer.features)
}

fn path_of(paths: &[Vec<(f32, f32)>]) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();

    for path in paths {
        let Some(((first_x, first_y), rest)) = path.split_first() else {
            continue;
        };

        builder.move_to(*first_x, *first_y);

        for (x, y) in rest {
            builder.line_to(*x, *y);
        }
    }

    builder.finish()
}

struct Painter {
    pixmap: Pixmap,
    transform: Transform,
    zoom: u8,
}

impl Painter {
    fn fill(&mut self, feature: &Feature, rgb: [u8; 3]) {
        if feature.kind != GeometryKind::Polygon {
            return;
        }

        if let Some(path) = path_of(&feature.paths) {
            self.pixmap
                .fill_path(&path, &paint(rgb), FillRule::EvenOdd, self.transform, None);
        }
    }

    fn stroke(
        &mut self,
        feature: &Feature,
        rgb: [u8; 3],
        width_at_reference_px: f32,
        min_width_px: f32,
    ) {
        if feature.kind == GeometryKind::Point {
            return;
        }

        let width_px = (width_at_reference_px * 2_f32.powf(f32::from(self.zoom) - REFERENCE_ZOOM))
            .max(min_width_px);
        let stroke = Stroke {
            width: width_px / self.transform.sx,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };

        if let Some(path) = path_of(&feature.paths) {
            self.pixmap
                .stroke_path(&path, &paint(rgb), &stroke, self.transform, None);
        }
    }
}

fn road_style(class: &str, zoom: u8) -> Option<([u8; 3], f32, f32)> {
    match class {
        "motorway" | "trunk" => Some((MAJOR_ROAD, 9.0, MAJOR_ROAD_MIN_WIDTH_PX)),
        "primary" => Some((ROAD, 7.0, ROAD_MIN_WIDTH_PX)),
        "secondary" | "tertiary" => Some((ROAD, 5.5, SECONDARY_ROAD_MIN_WIDTH_PX)),
        "minor" | "service" if zoom >= MINOR_ROADS_MIN_ZOOM => {
            Some((MINOR_ROAD, 3.5, MIN_LINE_WIDTH_PX))
        }
        "rail" | "transit" => Some((RAIL, 2.0, MIN_LINE_WIDTH_PX)),
        _ => None,
    }
}

fn fill_color(layer: &str, class: Option<&str>) -> Option<[u8; 3]> {
    match (layer, class) {
        ("water", _) => Some(WATER),
        ("landcover", Some("wood" | "forest")) => Some(WOOD),
        ("landcover", Some("grass" | "farmland" | "wetland")) => Some(GRASS),
        ("park", _) => Some(PARK),
        ("landuse", Some("residential" | "commercial" | "industrial" | "retail")) => Some(URBAN),
        _ => None,
    }
}

/// Renders a tile's layers at map zoom `zoom` into a square RGBA pixmap.
pub fn render_tile(layers: &[Layer], zoom: u8) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(TILE_SIZE_PX, TILE_SIZE_PX)?;
    let [red, green, blue] = LAND;

    pixmap.fill(Color::from_rgba8(red, green, blue, u8::MAX));

    let extent = layers.first().map_or(4_096, |layer| layer.extent);
    let scale = TILE_SIZE_PX as f32 / extent as f32;
    let mut painter = Painter {
        pixmap,
        transform: Transform::from_scale(scale, scale),
        zoom,
    };

    for name in ["landcover", "landuse", "park", "water"] {
        for feature in features(layers, name) {
            if let Some(rgb) = fill_color(name, feature.class.as_deref()) {
                painter.fill(feature, rgb);
            }
        }
    }

    for feature in features(layers, "waterway") {
        painter.stroke(feature, WATERWAY, 6.0, MIN_LINE_WIDTH_PX);
    }

    if zoom >= BUILDINGS_MIN_ZOOM {
        for feature in features(layers, "building") {
            painter.fill(feature, BUILDING);
        }
    }

    for feature in features(layers, "transportation") {
        if let Some((rgb, width, min_width)) = feature
            .class
            .as_deref()
            .and_then(|class| road_style(class, zoom))
        {
            painter.stroke(feature, rgb, width, min_width);
        }
    }

    Some(painter.pixmap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map_tiles::mvt::decode_tile;

    #[test]
    fn renders_a_tile_with_roads_over_land() {
        let layers = decode_tile(include_bytes!("__test__/z10_566_374.pbf"));
        let pixmap = render_tile(&layers, 10).expect("pixmap");
        let pixels = pixmap.data();
        let land_like = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|[red, green, _, _]| *red == LAND[0] && *green == LAND[1])
            .count();
        let brighter = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|[red, _, _, _]| *red > LAND[0] + 8)
            .count();

        assert_eq!(pixmap.width(), TILE_SIZE_PX);
        assert!(land_like > 1_000);
        assert!(brighter > 500, "roads should show: {brighter}");
    }
}
