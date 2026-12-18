//! Deep-sky photographs and Gaia cluster renderings (see `SPRITE_CREDITS`),
//! cleaned onto transparent backgrounds and packed into one texture array.

mod clusters;

use std::{fmt::Write, fs, path::Path};

use anyhow::{Context, Result};
use glam::DVec3;
use image::{Rgba32FImage, RgbaImage, imageops::FilterType};
use rayon::prelude::*;
use serde::Deserialize;
use stargaze_astro::{
    catalog::{DeepSkyKind, DeepSkyRecord, SpriteRecord, encode_records},
    frames::equatorial_from_right_ascension_declination,
};

use stargaze_assets::transcode::{encode_bc7_srgb_layers, to_linear, to_srgb};

use crate::{deep_sky::DeepSkyObject, download, workspace_root, write_compressed, write_output};

const SPRITE_SIZE_PX: u32 = 512;
/// Images are cleaned at this size before the final resize.
const WORK_SIZE_PX: u32 = 1_024;
/// Linear luminance below which a pixel is survey padding rather than photographed sky.
const PADDING_LUMINANCE: f32 = 2e-4;
const BACKGROUND_PERCENTILE: f64 = 0.1;
const BACKGROUND_GRID_CELLS: usize = 8;
/// A grid cell needs at least one in this many of its pixels inside the footprint.
const MIN_SAMPLED_CELL_FRACTION_INVERSE: usize = 5;
const STAR_RADIUS_PX: usize = 4;
/// A pixel this many times brighter than its neighbourhood's median is a star.
const STAR_CONTRAST: f32 = 2.5;
const STAR_FLOOR: f32 = 0.004;
const BLUR_PASSES: usize = 3;
/// The object's glow is traced at this fraction of the image size.
const GLOW_BLUR_DIVISOR: usize = 48;
/// Glow relative to the object's bright parts, on a square-root scale closer to how faint
/// light reads, over which the background fades to transparent. The reference is a high
/// percentile rather than the peak, so a bright nucleus does not swallow a faint disc.
const OBJECT_MASK_LOW: f32 = 0.05;
const OBJECT_MASK_HIGH: f32 = 0.3;
const GLOW_REFERENCE_PERCENTILE: f64 = 0.98;
const FOOTPRINT_FEATHER_PX: usize = 24;
/// The catalog outline is grown by this factor, then faded out by `SHAPE_FADE_OUTER_RADIUS`
/// of its size, so faint outer light survives.
const SHAPE_MARGIN: f64 = 1.15;
const SHAPE_FADE_OUTER_RADIUS: f32 = 1.6;
/// Catalogs list some objects as lines; give every outline at least this much width.
const MIN_AXIS_RATIO: f64 = 0.25;
/// A rounded-rectangle frame fade: where it starts, as a fraction of the half frame, and
/// how square its corners stay.
const FRAME_FADE_START: f32 = 0.72;
const FRAME_FADE_EXPONENT: i32 = 4;
const FOOTPRINT_INSIDE_LOW: f32 = 0.6;
const WHITE_PERCENTILE: f64 = 0.997;
const MAX_MATCH_DISTANCE_DEG: f64 = 0.5;
const ARCMIN_PER_DEGREE: f64 = 60.0;
const COVER_FRACTION: f64 = 0.85;

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    sprite: Vec<SpriteEntry>,
}

#[derive(Deserialize)]
struct SpriteEntry {
    object: String,
    catalog_designation: String,
    diffuse_magnitude: Option<f32>,
    download_url: String,
    #[serde(default)]
    mirror_horizontal: bool,
    center_ra_deg: Option<f64>,
    center_dec_deg: Option<f64>,
    ra_deg: f64,
    dec_deg: f64,
    fov_width_arcmin: f64,
    fov_height_arcmin: f64,
    north_angle_deg: f64,
    credit: String,
    license: String,
    page_url: String,
}

impl SpriteEntry {
    fn center(&self) -> DVec3 {
        equatorial_from_right_ascension_declination(
            self.center_ra_deg.unwrap_or(self.ra_deg).to_radians(),
            self.center_dec_deg.unwrap_or(self.dec_deg).to_radians(),
        )
    }
}

/// Builds the sprite atlas and links sprites to their deep-sky objects.
pub fn build(output_directory: &Path, objects: &mut [DeepSkyObject]) -> Result<()> {
    let manifest_path = workspace_root().join("xtask/sprites.toml");
    let mut manifest: Manifest = toml::from_str(&fs::read_to_string(&manifest_path)?)
        .context("parsing xtask/sprites.toml")?;
    manifest.sprite.extend(clusters::entries(objects)?);
    let linked: Vec<(&SpriteEntry, usize)> = manifest
        .sprite
        .iter()
        .map(|entry| {
            let index = find_object(entry, objects)
                .with_context(|| format!("no catalog object for sprite {}", entry.object))?;
            Ok((entry, index))
        })
        .collect::<Result<_>>()?;
    let mut images = Vec::with_capacity(linked.len());
    for chunk in linked.chunks(4) {
        images.extend(
            chunk
                .par_iter()
                .map(|(entry, object_index)| {
                    let record = objects
                        .get(*object_index)
                        .map(|object| object.record)
                        .context("linked object")?;

                    let image = prepare_image(entry, &record)?;
                    anyhow::ensure!(
                        image.1.is_finite() && image.1 > 0.0,
                        "empty image for {}",
                        entry.object
                    );
                    Ok(image)
                })
                .collect::<Result<Vec<_>>>()?,
        );
    }
    let preview_directory = workspace_root().join("target/sprite-previews");

    fs::create_dir_all(&preview_directory)?;

    for ((entry, _), (image, _)) in linked.iter().zip(&images) {
        image.save(preview_directory.join(format!("{}.png", entry.object.replace(' ', "_"))))?;
    }

    let records: Vec<SpriteRecord> = linked
        .iter()
        .zip(&images)
        .zip(0_u32..)
        .map(|(((entry, object_index), (_, mean_luminance)), layer)| {
            link_covered_objects(entry, layer, objects);

            let object = &mut objects[*object_index];

            object.record.sprite_layer = layer;
            object.record.sprite_half_size_rad = half_size_rad(entry);

            SpriteRecord {
                direction_j2000: entry.center().as_vec3().to_array(),
                magnitude: entry.diffuse_magnitude.unwrap_or(object.record.magnitude),
                half_width_rad: (entry.fov_width_arcmin / ARCMIN_PER_DEGREE / 2.0).to_radians()
                    as f32,
                half_height_rad: (entry.fov_height_arcmin / ARCMIN_PER_DEGREE / 2.0).to_radians()
                    as f32,
                north_angle_rad: entry.north_angle_deg.to_radians() as f32,
                mean_luminance: *mean_luminance,
                layer,
                deep_sky_index: *object_index as u32,
                kind: object.record.kind,
            }
        })
        .collect();
    let layers: Vec<RgbaImage> = if images.is_empty() {
        vec![RgbaImage::new(SPRITE_SIZE_PX, SPRITE_SIZE_PX)]
    } else {
        images.into_iter().map(|(image, _)| image).collect()
    };
    let texture = encode_bc7_srgb_layers(&layers)?;

    eprintln!("packed {} sprites", records.len());
    write_output(
        &workspace_root().join("assets/textures/SPRITE_CREDITS"),
        sprite_credits(&linked).as_bytes(),
    )?;
    write_compressed(
        &output_directory.join("sprites.bin.zst"),
        &encode_records(&records),
    )?;
    write_compressed(
        &workspace_root().join("assets/textures/sprites.sgzt.zst"),
        &texture,
    )
}

fn half_size_rad(entry: &SpriteEntry) -> f32 {
    (entry.fov_width_arcmin.min(entry.fov_height_arcmin) / ARCMIN_PER_DEGREE / 2.0).to_radians()
        as f32
}

/// Lets objects inside a photograph fade out with it instead of drawing on top of it.
fn link_covered_objects(entry: &SpriteEntry, layer: u32, objects: &mut [DeepSkyObject]) {
    let center = entry.center();
    let cover_radius_rad =
        (entry.fov_width_arcmin.min(entry.fov_height_arcmin) / ARCMIN_PER_DEGREE / 2.0
            * COVER_FRACTION)
            .to_radians();

    for object in objects.iter_mut() {
        let direction = DVec3::from_array(object.record.direction_j2000.map(f64::from));
        let is_covered = direction.angle_between(center) < cover_radius_rad
            && f64::from(object.record.major_axis_rad) < cover_radius_rad * 2.0;

        if is_covered && object.record.sprite_layer == stargaze_astro::catalog::NO_SPRITE {
            object.record.sprite_layer = layer;
            object.record.sprite_half_size_rad = half_size_rad(entry);
        }
    }
}

fn sprite_credits(linked: &[(&SpriteEntry, usize)]) -> String {
    linked
        .iter()
        .fold(String::new(), |mut credits, (entry, _)| {
            let _ = writeln!(
                credits,
                "{}: {} ({}), {}",
                entry.object, entry.credit, entry.license, entry.page_url
            );

            credits
        })
}

fn find_object(entry: &SpriteEntry, objects: &[DeepSkyObject]) -> Option<usize> {
    let center = entry.center();
    let wanted = [entry.catalog_designation.as_str(), entry.object.as_str()];
    let by_name = objects.iter().position(|object| {
        object
            .names
            .designations
            .iter()
            .chain(&object.names.common_name)
            .any(|name| {
                wanted
                    .iter()
                    .any(|wanted_name| name.eq_ignore_ascii_case(wanted_name))
            })
    });

    by_name.or_else(|| {
        objects
            .iter()
            .enumerate()
            .map(|(index, object)| {
                let direction = DVec3::from_array(object.record.direction_j2000.map(f64::from));

                (index, direction.angle_between(center).to_degrees())
            })
            .filter(|(_, distance_deg)| *distance_deg < MAX_MATCH_DISTANCE_DEG)
            .min_by(|(_, left), (_, right)| left.total_cmp(right))
            .map(|(index, _)| index)
    })
}

/// Returns the sRGB sprite and its mean linear luminance.
/// One channel of an image, row by row.
struct Plane {
    width: usize,
    height: usize,
    values: Vec<f32>,
}

impl Plane {
    fn at(&self, x: usize, y: usize) -> f32 {
        self.values
            .get(y * self.width + x)
            .copied()
            .unwrap_or_default()
    }

    /// A box blur run three times, close to a Gaussian of the same reach.
    fn blurred(&self, radius: usize) -> Self {
        (0..BLUR_PASSES).fold(
            Self {
                width: self.width,
                height: self.height,
                values: self.values.clone(),
            },
            |plane, _| {
                plane
                    .box_blur_rows(radius)
                    .transposed()
                    .box_blur_rows(radius)
                    .transposed()
            },
        )
    }

    fn box_blur_rows(&self, radius: usize) -> Self {
        let values = self
            .values
            .par_chunks(self.width)
            .flat_map_iter(|row| {
                let prefix: Vec<f32> = std::iter::once(0.0)
                    .chain(row.iter().scan(0.0, |sum, value| {
                        *sum += value;
                        Some(*sum)
                    }))
                    .collect();

                (0..row.len()).map(move |x| {
                    let start = x.saturating_sub(radius);
                    let end = (x + radius + 1).min(row.len());

                    (prefix.get(end).copied().unwrap_or_default()
                        - prefix.get(start).copied().unwrap_or_default())
                        / (end - start) as f32
                })
            })
            .collect();

        Self {
            width: self.width,
            height: self.height,
            values,
        }
    }

    fn transposed(&self) -> Self {
        Self {
            width: self.height,
            height: self.width,
            values: (0..self.width)
                .flat_map(|x| (0..self.height).map(move |y| (x, y)))
                .map(|(x, y)| self.at(x, y))
                .collect(),
        }
    }
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let ramp = ((value - low) / (high - low)).clamp(0.0, 1.0);

    ramp * ramp * (3.0 - 2.0 * ramp)
}

fn channel_planes(image: &Rgba32FImage) -> [Plane; 3] {
    let (width, height) = image.dimensions();

    [0, 1, 2].map(|channel| Plane {
        width: width as usize,
        height: height as usize,
        values: image.pixels().map(|pixel| pixel.0[channel]).collect(),
    })
}

/// The sky level under the object, per channel: a low percentile of the photographed sky in
/// each cell of a coarse grid, interpolated across the frame. Padding outside the survey
/// footprint is left out, so it cannot drag the estimate down.
fn sky_background(channel: &Plane, footprint: &Plane) -> Plane {
    let cell_width = channel.width.div_ceil(BACKGROUND_GRID_CELLS);
    let cell_height = channel.height.div_ceil(BACKGROUND_GRID_CELLS);
    let cell_values: Vec<Option<f32>> = (0..BACKGROUND_GRID_CELLS)
        .flat_map(|cell_y| (0..BACKGROUND_GRID_CELLS).map(move |cell_x| (cell_x, cell_y)))
        .map(|(cell_x, cell_y)| {
            let samples: Vec<f32> = (cell_y * cell_height
                ..((cell_y + 1) * cell_height).min(channel.height))
                .flat_map(|y| {
                    (cell_x * cell_width..((cell_x + 1) * cell_width).min(channel.width))
                        .map(move |x| (x, y))
                })
                .filter(|(x, y)| footprint.at(*x, *y) > 0.5)
                .map(|(x, y)| channel.at(x, y))
                .collect();
            let is_sampled =
                samples.len() * MIN_SAMPLED_CELL_FRACTION_INVERSE >= cell_width * cell_height;

            is_sampled.then(|| percentile(samples.into_iter(), BACKGROUND_PERCENTILE))
        })
        .collect();
    let fallback = percentile(cell_values.iter().flatten().copied(), BACKGROUND_PERCENTILE);
    let filled: Vec<f32> = cell_values
        .iter()
        .map(|maybe_value| maybe_value.unwrap_or(fallback))
        .collect();
    // Cells covered by the object itself read too bright; the darkest neighbour is closer
    // to the true sky there.
    let grid: Vec<f32> = (0..BACKGROUND_GRID_CELLS * BACKGROUND_GRID_CELLS)
        .map(|index| {
            let (cell_x, cell_y) = (index % BACKGROUND_GRID_CELLS, index / BACKGROUND_GRID_CELLS);

            (cell_y.saturating_sub(1)..(cell_y + 2).min(BACKGROUND_GRID_CELLS))
                .flat_map(|neighbour_y| {
                    (cell_x.saturating_sub(1)..(cell_x + 2).min(BACKGROUND_GRID_CELLS))
                        .map(move |neighbour_x| neighbour_y * BACKGROUND_GRID_CELLS + neighbour_x)
                })
                .filter_map(|neighbour| filled.get(neighbour).copied())
                .fold(f32::MAX, f32::min)
        })
        .collect();
    let grid_at = |cell_x: usize, cell_y: usize| {
        grid.get(
            cell_y.min(BACKGROUND_GRID_CELLS - 1) * BACKGROUND_GRID_CELLS
                + cell_x.min(BACKGROUND_GRID_CELLS - 1),
        )
        .copied()
        .unwrap_or(fallback)
    };

    Plane {
        width: channel.width,
        height: channel.height,
        values: (0..channel.height)
            .flat_map(|y| (0..channel.width).map(move |x| (x, y)))
            .map(|(x, y)| {
                let grid_x = ((x as f32 + 0.5) / cell_width as f32 - 0.5).max(0.0);
                let grid_y = ((y as f32 + 0.5) / cell_height as f32 - 0.5).max(0.0);
                let (left, top) = (grid_x.floor() as usize, grid_y.floor() as usize);
                let (fraction_x, fraction_y) = (grid_x.fract(), grid_y.fract());
                let upper =
                    grid_at(left, top) * (1.0 - fraction_x) + grid_at(left + 1, top) * fraction_x;
                let lower = grid_at(left, top + 1) * (1.0 - fraction_x)
                    + grid_at(left + 1, top + 1) * fraction_x;

                upper * (1.0 - fraction_y) + lower * fraction_y
            })
            .collect(),
    }
}

/// Removes point-like stars: wherever a pixel is much brighter than the median of its
/// neighbourhood, it takes the median instead. Extended light, like spiral arms and
/// nebulosity, varies slowly and is kept.
fn without_stars(planes: &[Plane; 3]) -> [Plane; 3] {
    let [red, ..] = planes;
    let (width, height) = (red.width, red.height);
    let brightness = |x: usize, y: usize| {
        let [red, green, blue] = planes;

        luminance([red.at(x, y), green.at(x, y), blue.at(x, y), 1.0])
    };
    let medians: Vec<(bool, [f32; 3])> = (0..height)
        .into_par_iter()
        .flat_map_iter(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let neighbours: Vec<(usize, usize)> = (y.saturating_sub(STAR_RADIUS_PX)
                ..(y + STAR_RADIUS_PX + 1).min(height))
                .flat_map(|neighbour_y| {
                    (x.saturating_sub(STAR_RADIUS_PX)..(x + STAR_RADIUS_PX + 1).min(width))
                        .map(move |neighbour_x| (neighbour_x, neighbour_y))
                })
                .collect();
            let median_of = |plane: &Plane| {
                let mut values: Vec<f32> = neighbours
                    .iter()
                    .map(|(neighbour_x, neighbour_y)| plane.at(*neighbour_x, *neighbour_y))
                    .collect();
                let middle = values.len() / 2;

                values.select_nth_unstable_by(middle, f32::total_cmp);
                values.get(middle).copied().unwrap_or_default()
            };
            let local = planes.each_ref().map(median_of);
            let [local_red, local_green, local_blue] = local;
            let local_brightness = luminance([local_red, local_green, local_blue, 1.0]);
            let is_star = brightness(x, y) > local_brightness * STAR_CONTRAST + STAR_FLOOR;

            (is_star, local)
        })
        .collect();

    [0, 1, 2].map(|channel| Plane {
        width,
        height,
        values: medians
            .iter()
            .zip(
                planes
                    .get(channel)
                    .map(|plane| &plane.values)
                    .into_iter()
                    .flatten(),
            )
            .map(|((is_star, local), value)| {
                if *is_star {
                    local.get(channel).copied().unwrap_or_default()
                } else {
                    *value
                }
            })
            .collect(),
    })
}

/// Prepares a photograph as a sprite on a transparent (black, additively blended)
/// background: survey padding and its stepped edges fade out, the sky glow is subtracted
/// locally, foreground stars are removed, and only the object's own light remains.
fn prepare_image(entry: &SpriteEntry, record: &DeepSkyRecord) -> Result<(RgbaImage, f32)> {
    if record.kind() == DeepSkyKind::GlobularCluster {
        return clusters::render(entry);
    }

    let mut source = image::load_from_memory(&download(&entry.download_url)?)
        .with_context(|| format!("decoding the image for {}", entry.object))?
        .to_rgba8();
    if entry.mirror_horizontal {
        image::imageops::flip_horizontal_in_place(&mut source);
    }
    let linear = image::imageops::resize(
        &to_linear(&source),
        WORK_SIZE_PX,
        WORK_SIZE_PX,
        FilterType::Triangle,
    );
    let planes = channel_planes(&linear);
    let [red, green, blue] = &planes;
    let size = WORK_SIZE_PX as usize;
    let footprint = Plane {
        width: size,
        height: size,
        values: (0..red.values.len())
            .map(|index| {
                let value = luminance([
                    red.values.get(index).copied().unwrap_or_default(),
                    green.values.get(index).copied().unwrap_or_default(),
                    blue.values.get(index).copied().unwrap_or_default(),
                    1.0,
                ]);

                f32::from(u8::from(value > PADDING_LUMINANCE))
            })
            .collect(),
    };
    let subtracted = planes.each_ref().map(|channel| {
        let background = sky_background(channel, &footprint);

        Plane {
            width: size,
            height: size,
            values: channel
                .values
                .iter()
                .zip(&background.values)
                .zip(&footprint.values)
                .map(|((value, sky), inside)| (value - sky).max(0.0) * inside)
                .collect(),
        }
    });
    let destarred = without_stars(&subtracted);
    let [destarred_red, destarred_green, destarred_blue] = &destarred;
    let glow = Plane {
        width: size,
        height: size,
        values: (0..destarred_red.values.len())
            .map(|index| {
                luminance([
                    destarred_red.values.get(index).copied().unwrap_or_default(),
                    destarred_green
                        .values
                        .get(index)
                        .copied()
                        .unwrap_or_default(),
                    destarred_blue
                        .values
                        .get(index)
                        .copied()
                        .unwrap_or_default(),
                    1.0,
                ])
            })
            .collect(),
    }
    .blurred(size / GLOW_BLUR_DIVISOR);
    let reference_glow =
        percentile(glow.values.iter().copied(), GLOW_REFERENCE_PERCENTILE).max(1e-6);
    let feathered_footprint = footprint.blurred(FOOTPRINT_FEATHER_PX);
    let shape = ObjectShape::new(entry, record);
    let alpha: Vec<f32> = (0..size * size)
        .map(|index| {
            let (x, y) = ((index % size) as u32, (index / size) as u32);
            let object = smoothstep(
                OBJECT_MASK_LOW,
                OBJECT_MASK_HIGH,
                (glow.values.get(index).copied().unwrap_or_default() / reference_glow).sqrt(),
            );
            let inside = smoothstep(
                FOOTPRINT_INSIDE_LOW,
                1.0,
                feathered_footprint
                    .values
                    .get(index)
                    .copied()
                    .unwrap_or_default(),
            );

            object * inside * shape.weight(x, y) * frame_fade(x, y)
        })
        .collect();
    let masked = Rgba32FImage::from_fn(WORK_SIZE_PX, WORK_SIZE_PX, |x, y| {
        let index = y as usize * size + x as usize;
        let weight = alpha.get(index).copied().unwrap_or_default();
        let channel = |plane: &Plane| plane.values.get(index).copied().unwrap_or_default() * weight;

        image::Rgba([
            channel(destarred_red),
            channel(destarred_green),
            channel(destarred_blue),
            1.0,
        ])
    });
    let white = percentile(
        masked
            .pixels()
            .map(|pixel| luminance(pixel.0))
            .filter(|value| *value > 0.0),
        WHITE_PERCENTILE,
    )
    .max(1e-6);
    let normalized = Rgba32FImage::from_fn(WORK_SIZE_PX, WORK_SIZE_PX, |x, y| {
        let [red, green, blue, _] = masked.get_pixel(x, y).0;

        image::Rgba([
            (red / white).min(1.0),
            (green / white).min(1.0),
            (blue / white).min(1.0),
            1.0,
        ])
    });
    let resized = image::imageops::resize(
        &normalized,
        SPRITE_SIZE_PX,
        SPRITE_SIZE_PX,
        FilterType::Lanczos3,
    );
    let mean_luminance = resized
        .pixels()
        .map(|pixel| luminance(pixel.0))
        .sum::<f32>()
        / (SPRITE_SIZE_PX * SPRITE_SIZE_PX) as f32;

    Ok((to_srgb(&resized), mean_luminance))
}

/// The object's outline from its catalog size and orientation, placed in the photograph
/// through the image's field of view and north angle. Light outside it is field, not object.
/// Only galaxies use it: catalog extents of nebulae often miss their visible wings.
struct ObjectShape {
    maybe_axes_arcmin: Option<(f64, f64)>,
    /// Direction of the major axis in the image, counter-clockwise from up.
    major_axis_angle_rad: f64,
    center_right_arcmin: f64,
    center_up_arcmin: f64,
    fov_width_arcmin: f64,
    fov_height_arcmin: f64,
}

impl ObjectShape {
    fn new(entry: &SpriteEntry, record: &DeepSkyRecord) -> Self {
        let major_arcmin = f64::from(record.major_axis_rad).to_degrees() * ARCMIN_PER_DEGREE;
        let minor_arcmin = f64::from(record.minor_axis_rad).to_degrees() * ARCMIN_PER_DEGREE;

        let center = entry.center();
        let direction = DVec3::from_array(record.direction_j2000.map(f64::from));
        let east = DVec3::Z.cross(center).normalize();
        let north = center.cross(east);
        let (sine, cosine) = entry.north_angle_deg.to_radians().sin_cos();
        let tangent = direction / direction.dot(center);
        let right = -sine * north - cosine * east;
        let up = cosine * north - sine * east;

        Self {
            center_right_arcmin: tangent.dot(right).to_degrees() * ARCMIN_PER_DEGREE,
            center_up_arcmin: tangent.dot(up).to_degrees() * ARCMIN_PER_DEGREE,
            maybe_axes_arcmin: (major_arcmin > 0.0 && record.kind() == DeepSkyKind::Galaxy).then(
                || {
                    (
                        major_arcmin / 2.0 * SHAPE_MARGIN,
                        minor_arcmin.max(major_arcmin * MIN_AXIS_RATIO) / 2.0 * SHAPE_MARGIN,
                    )
                },
            ),
            major_axis_angle_rad: (entry.north_angle_deg).to_radians()
                + f64::from(record.position_angle_rad),
            fov_width_arcmin: entry.fov_width_arcmin,
            fov_height_arcmin: entry.fov_height_arcmin,
        }
    }

    /// 1 inside the outline, fading to 0 beyond it.
    fn weight(&self, x: u32, y: u32) -> f32 {
        let Some((semi_major_arcmin, semi_minor_arcmin)) = self.maybe_axes_arcmin else {
            return 1.0;
        };
        let right_arcmin = ((f64::from(x) + 0.5) / f64::from(WORK_SIZE_PX) - 0.5)
            * self.fov_width_arcmin
            - self.center_right_arcmin;
        let up_arcmin = (0.5 - (f64::from(y) + 0.5) / f64::from(WORK_SIZE_PX))
            * self.fov_height_arcmin
            - self.center_up_arcmin;
        let (sine, cosine) = self.major_axis_angle_rad.sin_cos();
        let along_major = up_arcmin * cosine - right_arcmin * sine;
        let along_minor = up_arcmin * sine + right_arcmin * cosine;
        let radius = (along_major / semi_major_arcmin).hypot(along_minor / semi_minor_arcmin);

        1.0 - smoothstep(1.0, SHAPE_FADE_OUTER_RADIUS, radius as f32)
    }
}

/// A soft rounded-rectangle falloff toward the frame, so no photograph ends in a hard edge.
fn frame_fade(x: u32, y: u32) -> f32 {
    let offset = |position: u32| ((position as f32 + 0.5) / WORK_SIZE_PX as f32 - 0.5).abs() * 2.0;
    let radius = (offset(x).powi(FRAME_FADE_EXPONENT) + offset(y).powi(FRAME_FADE_EXPONENT))
        .powf(1.0 / FRAME_FADE_EXPONENT as f32);

    1.0 - smoothstep(FRAME_FADE_START, 1.0, radius)
}

fn luminance([red, green, blue, _]: [f32; 4]) -> f32 {
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

fn percentile(values: impl Iterator<Item = f32>, fraction: f64) -> f32 {
    let mut sorted: Vec<f32> = values.collect();

    sorted.sort_by(f32::total_cmp);
    sorted
        .get(((sorted.len().saturating_sub(1)) as f64 * fraction) as usize)
        .copied()
        .unwrap_or_default()
}
