//! Terrain detail: the grass, flowers, pebbles and shrubs an area paints onto
//! its terrain tiles, scattered into the cards and models the viewer draws.
//!
//! An area lists its detail kinds in `area.dat` (`fmt_swtor::area::
//! detail_assets` for each id's billboard material or model, and
//! `fmt_swtor::area::detail_channels` for its placement numbers). Ids below
//! 32 are billboard cards and the others are models. Each terrain tile paints
//! a density per grid point per kind (`fmt_swtor::hms::Field::detail`).
//!
//! The spots are the game's own. Each 0.2-unit grid cell starts the C
//! runtime's generator ([`Rand`]) from a number made of the cell and the kind,
//! and draws a fixed count of candidate spots from it. A candidate stays when
//! a random byte is below the cell's mean paint. Size and colour then vary
//! with a smooth noise over the tile ([`noise`]).
//!
//! Which sprite of a sheet a card shows, and whether it is mirrored, is not
//! the game's own choice: the game draws those from one sequence that runs on
//! over a whole block of cells.

use std::sync::LazyLock;

use fmt_swtor::area;
use fmt_swtor::hms::{Field, SAMPLE_SPACING};
use fmt_swtor::math::{Quat, V3};

use crate::materials::{VEGETATION_PARAMS1, VEGETATION_PARAMS2, vegetation_params};
use crate::spawners::GR2_TO_METRES;
use crate::terrain::PlacedTile;

/// The first detail id that names a model and not a billboard.
const FIRST_MODEL_ID: u32 = 32;

/// The numbers of a detail kind that place and size it, as the area's file
/// gives them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// How many candidate spots a cell has, before the division that turns
    /// it into a count.
    pub density: f32,
    /// Noise frequency over the tile, per game unit.
    pub noise_frequency: f32,
    /// The size number.
    pub size: f32,
    /// How much of its size an instance loses where the paint is thinnest.
    pub thin_paint_loss: f32,
    /// How much the noise changes the size.
    pub size_variation: f32,
}

impl Placement {
    fn new(v: &[u32; 15]) -> Placement {
        Placement {
            density: v[1] as f32,
            noise_frequency: v[2] as f32 / 25.0,
            size: v[10] as i32 as f32,
            thin_paint_loss: v[11] as i32 as f32 / 100.0,
            size_variation: v[12] as i32 as f32 / 100.0,
        }
    }

    /// Candidate spots per cell at a plant density of `share` (1 is the
    /// game's own). A cell always has one.
    fn candidates(&self, share: f32, divisor: f32) -> u32 {
        1 + (self.density * share.max(0.0) * 100.0 / divisor) as u32
    }

    /// A size `base` made smaller by thin paint and changed by the noise.
    fn sized(&self, base: f32, paint: u8, noise: f32) -> f32 {
        let mut size = base;
        if self.thin_paint_loss > 0.0 {
            size -= (1.0 - f32::from(paint) / 255.0) * self.thin_paint_loss * base;
        }
        if self.size_variation > 0.0 {
            size += self.size_variation * noise;
        }
        size
    }
}

/// A billboard kind's colour, which multiplies its texture. Each part is a
/// percentage and how much the noise adds to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tint {
    pub hue: [f32; 2],
    pub saturation: [f32; 2],
    pub lightness: [f32; 2],
}

impl Tint {
    /// Whether the noise changes the colour at all.
    fn varies(&self) -> bool {
        self.hue[1] > 0.0 || self.saturation[1] != 0.0 || self.lightness[1] != 0.0
    }

    /// The colour at a noise value, in display space (sRGB) bytes.
    pub fn colour(&self, noise: f32) -> [u8; 3] {
        let at = |[base, variation]: [f32; 2]| base + variation * noise;
        let mut hue = at(self.hue) * 3.6;
        if hue < 0.0 {
            hue += 360.0;
        } else if hue > 360.0 {
            hue -= 360.0;
        }
        hsl_bytes(hue, at(self.saturation) / 100.0, at(self.lightness) / 100.0)
    }
}

/// Hue (degrees), saturation and lightness as red, green and blue bytes.
fn hsl_bytes(hue: f32, saturation: f32, lightness: f32) -> [u8; 3] {
    let high = if lightness <= 0.5 {
        lightness * (1.0 + saturation)
    } else {
        lightness + saturation - lightness * saturation
    };
    let low = 2.0 * lightness - high;
    let channel = |hue: f32| {
        let hue = if hue < 0.0 {
            hue + 360.0
        } else if hue > 360.0 {
            hue - 360.0
        } else {
            hue
        };
        let value = if saturation == 0.0 {
            lightness
        } else if hue < 60.0 {
            low + (high - low) * hue / 60.0
        } else if hue < 180.0 {
            high
        } else if hue < 240.0 {
            low + (high - low) * (240.0 - hue) / 60.0
        } else {
            low
        };
        (value.clamp(0.0, 1.0) * 255.0) as u8
    };
    [channel(hue + 120.0), channel(hue), channel(hue - 120.0)]
}

/// One billboard detail kind of an area.
#[derive(Debug, Clone)]
pub struct BillboardKind {
    pub id: u8,
    pub name: String,
    /// Its material's `DiffuseMap`, as a path in the archives.
    pub diffuse: Option<String>,
    /// Sprite-sheet cells across and down (layout value 0, 1, 2:
    /// whole sheet, two by two, two across).
    pub cells: (u32, u32),
    /// Whether its cards are half as wide as they are tall (layout value 2).
    /// The others are square, whatever the texture's shape is.
    pub narrow: bool,
    pub placement: Placement,
    pub tint: Tint,
    /// Its material's `vegetationParams1` and `vegetationParams2`. Of these
    /// the game's grass reads only the third number of the second, which is
    /// how much light shines through a blade.
    pub vegetation_params: ([f32; 4], [f32; 4]),
}

/// One detail kind of an area that scatters a model.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelKind {
    pub id: u8,
    /// The model, as a path in the archives.
    pub model: String,
    pub placement: Placement,
    /// Whether it leans with the ground.
    pub follows_ground: bool,
    pub turn: ModelTurn,
}

/// How a scattered model is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelTurn {
    /// Not at all.
    None,
    /// By a random angle about each axis.
    AnyWay,
    /// By a random angle about the vertical.
    Upright,
}

/// The kinds an area's tiles may paint with their numbers, from its
/// `area.dat`.
fn kinds(area_bytes: &[u8]) -> Vec<(u32, String, [u32; 15])> {
    let Ok(assets) = area::detail_assets(area_bytes) else {
        return vec![];
    };
    let channels = area::detail_channels(area_bytes).unwrap_or_default();
    assets
        .into_iter()
        .filter(|(_, name)| !name.is_empty())
        .filter_map(|(id, name)| {
            let values = channels.iter().find(|c| c.id == id)?.values;
            Some((id, name, values))
        })
        .collect()
}

/// The billboard kinds an area's tiles may paint, from its `area.dat`.
pub fn area_billboards(install: &tor_vfs::Install, area_bytes: &[u8]) -> Vec<BillboardKind> {
    kinds(area_bytes)
        .into_iter()
        .filter(|(id, ..)| *id < FIRST_MODEL_ID)
        .filter_map(|(id, name, v)| {
            let material = install
                .read(&format!("/resources/art/shaders/materials/{name}.mat"))
                .and_then(Result::ok)
                .and_then(|bytes| fmt_swtor::mat::decode_text(&bytes).ok())
                .and_then(|text| fmt_swtor::mat::Material::read(&text).ok());
            let diffuse = material
                .as_ref()
                .and_then(|m| m.texture("DiffuseMap").map(crate::terrain::texture_path));
            let pair = |at: usize| [v[at] as i32 as f32, v[at + 1] as i32 as f32];
            Some(BillboardKind {
                id: u8::try_from(id).ok()?,
                name,
                diffuse,
                cells: match v[0] {
                    1 => (2, 2),
                    2 => (2, 1),
                    _ => (1, 1),
                },
                narrow: v[0] == 2,
                placement: Placement::new(&v),
                tint: Tint {
                    hue: pair(3),
                    saturation: pair(5),
                    lightness: pair(7),
                },
                vegetation_params: material
                    .as_ref()
                    .map_or((VEGETATION_PARAMS1, VEGETATION_PARAMS2), vegetation_params),
            })
        })
        .collect()
}

/// The kinds that scatter models, from an area's `area.dat`.
pub fn area_models(area_bytes: &[u8]) -> Vec<ModelKind> {
    kinds(area_bytes)
        .into_iter()
        .filter(|(id, name, _)| {
            *id >= FIRST_MODEL_ID && name.to_ascii_lowercase().ends_with(".gr2")
        })
        .filter_map(|(id, name, v)| {
            Some(ModelKind {
                id: u8::try_from(id).ok()?,
                model: name,
                placement: Placement::new(&v),
                follows_ground: v[0] == 1,
                turn: match v[14] {
                    1 => ModelTurn::AnyWay,
                    3 => ModelTurn::Upright,
                    _ => ModelTurn::None,
                },
            })
        })
        .collect()
}

/// One blade card: where its foot stands (metres), the terrain surface normal
/// there, its size (metres), its sprite cell, whether it is mirrored, and the
/// colour that multiplies its texture (sRGB bytes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blade {
    pub foot: V3,
    pub normal: V3,
    pub height: f32,
    pub width: f32,
    /// How far the card's lower edge is below the foot.
    pub sunk: f32,
    pub cell: u32,
    pub flip: bool,
    pub colour: [u8; 3],
}

/// One scattered model, in the area's metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScatteredModel {
    pub position: V3,
    pub turn: Quat,
    pub scale: [f32; 3],
}

/// The C runtime's generator, which the game draws its spots from.
struct Rand(u32);

impl Rand {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        (self.0 >> 16) & 0x7fff
    }

    /// Uniform in [0, 1).
    fn unit(&mut self) -> f32 {
        self.next() as f32 / 32_768.0
    }
}

/// The hash order and the slopes of the noise at each lattice point. The
/// game's gradients have three parts, but it weighs the whole offset from a
/// lattice point by the first one alone, so only that one is kept.
struct NoiseTables {
    order: [u8; 256],
    slopes: [f32; 256],
}

static NOISE: LazyLock<NoiseTables> = LazyLock::new(|| {
    let mut rand = Rand(0x8452_5396);
    let slopes = std::array::from_fn(|_| {
        loop {
            let mut part = || {
                let share = rand.next() as f32 / 32_767.0;
                (share + share) - 1.0
            };
            let (x, y, z) = (part(), part(), part());
            let length = (x * x + y * y + z * z).sqrt();
            if length > 0.0 && length <= 1.0 {
                break x / length;
            }
        }
    });
    let mut order: [u8; 256] = std::array::from_fn(|k| k as u8);
    for k in 0..2560 {
        let other = (rand.next() as f32 / 32_767.0 * 255.49) as usize;
        order.swap(k & 255, other.min(255));
    }
    NoiseTables { order, slopes }
});

/// One octave of the game's noise on the ground plane: zero at every lattice
/// point and smooth between them.
fn octave(x: f32, z: f32) -> f32 {
    let tables = &*NOISE;
    let (cell_x, cell_z) = (x.floor(), z.floor());
    let (dx, dz) = (x - cell_x, z - cell_z);
    let (i, k) = (cell_x as i32, cell_z as i32);
    let order = |at: i32| i32::from(tables.order[(at & 255) as usize]);
    // The middle look-up is the vertical axis, which is always zero here.
    let corner = |di: i32, dk: i32| {
        let slope = tables.slopes[order(order(order(i + di)) + k + dk) as usize];
        slope * (dx - di as f32 + dz - dk as f32)
    };
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let (sx, sz) = (fade(dx), fade(dz));
    mix(
        mix(corner(0, 0), corner(1, 0), sx),
        mix(corner(0, 1), corner(1, 1), sx),
        sz,
    )
}

/// The noise that varies detail over a tile, at a place in the tile's own
/// space (game units) times the kind's frequency. Three octaves, each half as
/// strong as the one before.
fn noise(x: f32, z: f32) -> f32 {
    octave(x, z) + octave(x * 2.0, z * 2.0) * 0.5 + octave(x * 4.0, z * 4.0) * 0.25
}

/// A spot the paint kept.
struct Spot {
    /// Its cell.
    x: usize,
    y: usize,
    /// Where in the cell, 0 to 1.
    fx: f32,
    fy: f32,
    /// The cell's mean paint.
    paint: u8,
    /// Whether it is the first the paint kept in its cell.
    first: bool,
    /// Whether there is ground under it, and not a hole.
    solid: bool,
}

/// Goes through the spots kind `id` has on a tile, in the cells `cells_x` by
/// `cells_y` (grid cell ranges), `candidates` tries to a cell. The same tile,
/// kind and cells always give the same spots.
fn each_spot(
    f: &Field,
    id: u8,
    candidates: u32,
    cells_x: std::ops::Range<usize>,
    cells_y: std::ops::Range<usize>,
    mut each: impl FnMut(&Spot),
) {
    let Some((_, paint)) = f.detail.iter().find(|(k, _)| *k == id) else {
        return;
    };
    if f.width < 2 || f.depth < 2 || paint.len() < f.width * f.depth {
        return;
    }
    for y in cells_y.start..cells_y.end.min(f.depth - 1) {
        for x in cells_x.start..cells_x.end.min(f.width - 1) {
            let corner = |x: usize, y: usize| f32::from(paint[y * f.width + x]);
            let near = corner(x, y) + (corner(x + 1, y) - corner(x, y)) * 0.5;
            let far = corner(x, y + 1) + (corner(x + 1, y + 1) - corner(x, y + 1)) * 0.5;
            let mean = ((far - near) * 0.5 + near) as u8;
            if mean == 0 || !(f.is_solid(x + 1, y) && f.is_solid(x, y + 1)) {
                continue;
            }
            let seed = (x as u32)
                .wrapping_mul(12_263)
                .wrapping_add((y as u32).wrapping_mul(22_487))
                .wrapping_sub(u32::from(id));
            let mut rand = Rand(seed);
            // Two random bytes come from each draw that decides.
            let mut bank = 0;
            let mut first = true;
            for _ in 0..candidates {
                let (fx, fy) = (rand.unit(), rand.unit());
                if bank == 0 {
                    bank = rand.next();
                }
                let chance = bank & 0xff;
                bank >>= 8;
                if chance >= u32::from(mean) {
                    continue;
                }
                each(&Spot {
                    x,
                    y,
                    fx,
                    fy,
                    paint: mean,
                    first: std::mem::take(&mut first),
                    solid: if fx + fy <= 1.0 {
                        f.is_solid(x, y)
                    } else {
                        f.is_solid(x + 1, y + 1)
                    },
                });
            }
        }
    }
}

impl Spot {
    /// Its place on the tile's own ground plane, in game units from the grid
    /// point the tile is centred on.
    fn on_tile(&self, f: &Field) -> (f32, f32) {
        let along = |cell: usize, points: usize, share: f32| {
            (cell as f32 - (points >> 1) as f32) * SAMPLE_SPACING + share * SAMPLE_SPACING
        };
        (
            along(self.x, f.width, self.fx),
            along(self.y, f.depth, self.fy),
        )
    }

    /// Its place on the drawn ground, in the area's metres.
    fn on_ground(&self, tile: &PlacedTile, f: &Field) -> V3 {
        tile.place_point(
            self.x as f32 + self.fx,
            cell_height(f, self.x, self.y, self.fx, self.fy),
            self.y as f32 + self.fy,
        )
    }
}

/// The drawn terrain's local height (game units) inside cell `(x, y)` at
/// `(fx, fy)`, split along the same diagonal as `terrain::PlacedTile`'s mesh
/// and the collision tiles.
fn cell_height(f: &Field, x: usize, y: usize, fx: f32, fy: f32) -> f32 {
    let (h00, h10, h01, h11) = (
        f.height(x, y),
        f.height(x + 1, y),
        f.height(x, y + 1),
        f.height(x + 1, y + 1),
    );
    if fx + fy <= 1.0 {
        h00 + fx * (h10 - h00) + fy * (h01 - h00)
    } else {
        h11 + (1.0 - fx) * (h01 - h11) + (1.0 - fy) * (h10 - h11)
    }
}

/// Interpolated world-space terrain normal inside cell `(x, y)` at `(fx, fy)`.
fn cell_normal(tile: &PlacedTile, f: &Field, x: usize, y: usize, fx: f32, fy: f32) -> V3 {
    let n00 = tile.field_normal(f, x, y);
    let n10 = tile.field_normal(f, x + 1, y);
    let n01 = tile.field_normal(f, x, y + 1);
    let n11 = tile.field_normal(f, x + 1, y + 1);
    let a = n00 + (n10 - n00) * fx;
    let b = n01 + (n11 - n01) * fx;
    (a + (b - a) * fy)
        .normalized()
        .unwrap_or(V3::new(0.0, 1.0, 0.0))
}

/// The sprite cell and the mirroring of a blade, from a number of its own.
fn sprite(tile: u64, id: u8, spot: &Spot, nth: u32, frames: u32) -> (u32, bool) {
    let mut z = tile
        ^ (u64::from(id) << 56)
        ^ (u64::from(nth) << 32)
        ^ ((spot.y as u64) << 16)
        ^ spot.x as u64;
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    ((z >> 1) as u32 % frames.max(1), z & 1 == 1)
}

/// The blades kind `kind` puts on one placed tile, in the cells
/// `cells_x` by `cells_y` (grid cell ranges), with `density` scaling the
/// candidates (1 is the game's own count).
///
/// The blades of one cell share the size, colour and normal of the first.
pub fn scatter(
    tile: &PlacedTile,
    kind: &BillboardKind,
    cells_x: std::ops::Range<usize>,
    cells_y: std::ops::Range<usize>,
    density: f32,
) -> Vec<Blade> {
    let Some(f) = &tile.tile.field else {
        return vec![];
    };
    let numbers = &kind.placement;
    let varies = numbers.size_variation > 0.0 || kind.tint.varies();
    let frames = kind.cells.0 * kind.cells.1;
    let mut out: Vec<Blade> = Vec::new();
    let (mut size, mut colour, mut normal) = (0.0, [255; 3], V3::Y);
    let mut nth = 0;
    let candidates = numbers.candidates(density, 150.0);
    each_spot(f, kind.id, candidates, cells_x, cells_y, |spot| {
        if spot.first {
            nth = 0;
            let n = if varies {
                let (x, z) = spot.on_tile(f);
                noise(x * numbers.noise_frequency, z * numbers.noise_frequency)
            } else {
                0.0
            };
            let base = (numbers.size + 32.0) / 2400.0;
            size = numbers.sized(base, spot.paint, n / 15.0).max(0.0001);
            colour = kind.tint.colour(n);
            normal = cell_normal(tile, f, spot.x, spot.y, spot.fx, spot.fy);
        }
        nth += 1;
        if !spot.solid {
            return;
        }
        let (cell, flip) = sprite(tile.instance, kind.id, spot, nth, frames);
        // The card is two sizes tall and its middle is 0.9 sizes up.
        let up = size * GR2_TO_METRES * tile.scale[1];
        let across = size * GR2_TO_METRES * tile.scale[0];
        out.push(Blade {
            foot: spot.on_ground(tile, f),
            normal,
            height: 2.0 * up,
            width: if kind.narrow { across } else { 2.0 * across },
            sunk: 0.1 * up,
            cell,
            flip,
            colour,
        });
    });
    out
}

/// The models kind `kind` puts on one placed tile, in the cells `cells_x` by
/// `cells_y` (grid cell ranges), with `density` scaling the candidates (1 is
/// the game's own count).
pub fn scatter_models(
    tile: &PlacedTile,
    kind: &ModelKind,
    cells_x: std::ops::Range<usize>,
    cells_y: std::ops::Range<usize>,
    density: f32,
) -> Vec<ScatteredModel> {
    let Some(f) = &tile.tile.field else {
        return vec![];
    };
    let numbers = &kind.placement;
    let mut out = Vec::new();
    let candidates = numbers.candidates(density, 1200.0);
    each_spot(f, kind.id, candidates, cells_x, cells_y, |spot| {
        if !spot.solid {
            return;
        }
        let (x, z) = spot.on_tile(f);
        let seed = f64::from(x) * 12_263.0 + f64::from(z) * 22_487.0 - f64::from(kind.id);
        let mut rand = Rand(seed as i64 as u32);
        let n = if numbers.size_variation > 0.0 {
            noise(x * numbers.noise_frequency, z * numbers.noise_frequency)
        } else {
            0.0
        };
        let base = numbers.size / 25.64 + 0.1;
        let scale = numbers.sized(base, spot.paint, n * 1.5).max(0.01);
        let (pitch, yaw, roll) = (rand.unit(), rand.unit(), rand.unit());
        let about = |axis: V3, share: f32| Quat::from_axis_degrees(axis, share * 360.0);
        let lean = || {
            // The normal at the cell's own grid point, in the tile's space.
            let normal = tile
                .turn
                .inverse()
                .rotate(tile.field_normal(f, spot.x, spot.y));
            Quat::from_axis_degrees(V3::X, normal.z.to_degrees())
                * Quat::from_axis_degrees(V3::Z, -normal.x.to_degrees())
        };
        let turn = match kind.turn {
            ModelTurn::AnyWay => about(V3::Y, yaw) * about(V3::X, pitch) * about(V3::Z, roll),
            ModelTurn::Upright if kind.follows_ground => lean() * about(V3::Y, yaw),
            ModelTurn::Upright => about(V3::Y, yaw),
            ModelTurn::None if kind.follows_ground => lean(),
            ModelTurn::None => Quat::IDENTITY,
        };
        out.push(ScatteredModel {
            position: spot.on_ground(tile, f),
            turn: tile.turn * turn,
            scale: tile.scale.map(|s| s * scale),
        });
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::hms::Tile;

    /// The area with the most scattered models.
    const PEBBLE_AREA: &str = "4611686358907337000";

    fn placed(side: usize, id: u8, paint: u8, holes: Option<Vec<u8>>) -> PlacedTile {
        PlacedTile {
            room: "room".into(),
            instance: 9,
            asset: String::new(),
            position: [100.0, 5.0, -40.0],
            turn: Quat::IDENTITY,
            scale: [1.0; 3],
            tile: Tile {
                samples: vec![],
                triangles: vec![],
                lod_triangles: vec![],
                layers: 1,
                lowest: 0.0,
                unknown: 0,
                field: Some(Field {
                    flags: 0,
                    width: side,
                    depth: side,
                    holes,
                    heights: vec![0.0; side * side],
                    layers: vec![],
                    weights: vec![],
                    colours: None,
                    detail: vec![(id, vec![paint; side * side])],
                }),
            },
        }
    }

    fn placement(density: f32) -> Placement {
        Placement {
            density,
            noise_frequency: 1.2,
            size: 54.0,
            thin_paint_loss: 0.38,
            size_variation: 0.81,
        }
    }

    fn model(follows_ground: bool, turn: ModelTurn) -> ModelKind {
        ModelKind {
            id: 32,
            model: String::new(),
            placement: placement(93.0),
            follows_ground,
            turn,
        }
    }

    #[test]
    fn the_generator_is_the_c_runtimes() {
        let mut rand = Rand(1);
        let drawn: Vec<u32> = (0..5).map(|_| rand.next()).collect();
        assert_eq!(drawn, [41, 18467, 6334, 26500, 19169]);
    }

    #[test]
    fn noise_has_the_games_values_and_no_steps() {
        for (x, z, value) in [
            (0.375, 1.25, -0.273_545),
            (-3.3, 7.9, -0.221_923),
            (100.5, -20.25, -0.017_144),
        ] {
            assert!((octave(x, z) - value).abs() < 1e-4, "{}", octave(x, z));
        }
        assert_eq!(octave(5.0, -3.0), 0.0);
        for k in 0..2000 {
            let (x, z) = (k as f32 * 0.037 - 30.0, k as f32 * 0.011);
            assert!(noise(x, z).abs() < 1.5);
            assert!((noise(x + 0.001, z) - noise(x, z)).abs() < 0.05);
        }
    }

    #[test]
    fn a_tint_is_hue_saturation_and_lightness() {
        assert_eq!(hsl_bytes(0.0, 1.0, 0.5), [255, 0, 0]);
        assert_eq!(hsl_bytes(120.0, 1.0, 0.5), [0, 255, 0]);
        assert_eq!(hsl_bytes(240.0, 1.0, 0.5), [0, 0, 255]);
        assert_eq!(hsl_bytes(77.0, 0.0, 0.5), [127, 127, 127]);
        // A real grass: pale green, lighter or darker with the noise.
        let tint = Tint {
            hue: [30.0, 7.0],
            saturation: [19.0, 12.0],
            lightness: [66.0, 10.0],
        };
        let [r, g, b] = tint.colour(0.0);
        assert!(g > r && g > b && r > 120, "{:?}", (r, g, b));
        assert!(tint.colour(0.5)[1] > g && tint.colour(-0.5)[1] < g);
        // The hue goes round once at either end.
        let round = |hue: f32| {
            let hue = [hue, 0.0];
            Tint { hue, ..tint }.colour(0.0).map(i32::from)
        };
        for (out, within) in [(-10.0, 90.0), (110.0, 10.0)] {
            for (a, b) in round(out).into_iter().zip(round(within)) {
                assert!((a - b).abs() <= 1, "{out}: {a} and {b}");
            }
        }
    }

    #[test]
    fn blades_share_their_cells_first_and_thin_paint_shrinks_them() {
        let kind = BillboardKind {
            id: 1,
            name: String::new(),
            diffuse: None,
            cells: (2, 1),
            narrow: true,
            placement: placement(26.0),
            tint: Tint {
                hue: [30.0, 7.0],
                saturation: [19.0, 12.0],
                lightness: [66.0, 10.0],
            },
            vegetation_params: (VEGETATION_PARAMS1, VEGETATION_PARAMS2),
        };
        let full = placed(17, 1, 255, None);
        let blades = scatter(&full, &kind, 0..16, 0..16, 1.0);
        // 1 + 26 / 1.5 candidates a cell, nearly all kept by full paint.
        assert!((16 * 16 * 17..=16 * 16 * 18).contains(&blades.len()));
        assert_eq!(blades, scatter(&full, &kind, 0..16, 0..16, 1.0));
        let cell = |b: &Blade| {
            let at = |v: f32| (v / 2.0).floor() as i32;
            (at(b.foot.x - 100.0), at(b.foot.z + 40.0))
        };
        let first = blades[0];
        let mut colours = std::collections::HashSet::new();
        for b in &blades {
            assert_eq!(b.width * 2.0, b.height);
            assert!((b.sunk * 20.0 - b.height).abs() < 1e-5);
            if cell(b) == cell(&first) {
                assert_eq!((b.height, b.colour), (first.height, first.colour));
            }
            colours.insert(b.colour);
        }
        assert!(colours.len() > 10, "the noise changes the colour");
        let mean = |tile: &PlacedTile| {
            let blades = scatter(tile, &kind, 0..16, 0..16, 1.0);
            blades.iter().map(|b| b.height).sum::<f32>() / blades.len() as f32
        };
        assert!(mean(&placed(17, 1, 60, None)) < mean(&full) * 0.85);
        // A part of the tile has the same blades as the whole of it.
        let part = scatter(&full, &kind, 4..8, 4..8, 1.0);
        assert!(!part.is_empty() && part.iter().all(|b| blades.contains(b)));
    }

    #[test]
    fn models_stand_on_the_ground_and_not_in_holes() {
        let kind = model(true, ModelTurn::Upright);
        let tile = placed(17, 32, 255, None);
        let models = scatter_models(&tile, &kind, 0..16, 0..16, 1.0);
        // 1 + 93 / 12 candidates a cell.
        assert!((16 * 16 * 7..=16 * 16 * 8).contains(&models.len()));
        for m in &models {
            assert!((m.position.y - 5.0).abs() < 1e-4);
            assert!((m.position.x - 100.0).abs() <= 16.0);
            // Level ground does not lean it.
            assert!((m.turn.rotate(V3::Y) - V3::Y).length() < 1e-3);
            assert!(m.scale[0] >= 0.01 && m.scale[0] == m.scale[1]);
        }
        let holed = placed(17, 32, 255, Some(vec![0; 17 * 17 / 8 + 1]));
        assert!(scatter_models(&holed, &kind, 0..16, 0..16, 1.0).is_empty());
        // Fewer at a lower density, and never under one try a cell.
        let few = scatter_models(&tile, &kind, 0..16, 0..16, 0.01);
        assert!((1..=16 * 16).contains(&few.len()));
    }

    #[test]
    fn models_lean_with_a_slope_only_when_told_to() {
        let mut tile = placed(17, 32, 255, None);
        let f = tile.tile.field.as_mut().unwrap();
        for y in 0..17 {
            for x in 0..17 {
                f.heights[y * 17 + x] = x as f32 * 0.04 - y as f32 * 0.02;
            }
        }
        let ground = tile.field_normal(tile.tile.field.as_ref().unwrap(), 5, 5);
        let up = |kind: ModelKind| {
            scatter_models(&tile, &kind, 5..6, 5..6, 1.0)[0]
                .turn
                .rotate(V3::Y)
        };
        for turn in [ModelTurn::Upright, ModelTurn::None] {
            assert!((up(model(true, turn)) - ground).length() < 0.02);
            assert!((up(model(false, turn)) - V3::Y).length() < 1e-3);
        }
        assert!((up(model(false, ModelTurn::AnyWay)) - V3::Y).length() > 0.01);
    }

    /// The area with the most scattered models has about as many as a count
    /// of its paint gives, and its grass has sizes and colours in reason.
    #[test]
    fn a_real_area_scatters_its_models_and_grass() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let parsed = crate::areas::ParsedArea::read(&install, PEBBLE_AREA).unwrap();
        let (_, tiles, _) = crate::terrain::area_tiles_from(&parsed).unwrap();
        let models = area_models(&parsed.area_bytes);
        assert!(!models.is_empty());
        for kind in &models {
            let path = format!("/resources{}", kind.model.replace('\\', "/"));
            assert!(install.read(&path).is_some(), "{path}");
        }
        let mut count = 0;
        for tile in &tiles {
            for kind in &models {
                count += scatter_models(tile, kind, 0..64, 0..64, 1.0).len();
            }
        }
        assert!((170_000..230_000).contains(&count), "{count} models");

        let mut blades = 0;
        for tile in tiles.iter().take(40) {
            for kind in area_billboards(&install, &parsed.area_bytes) {
                for b in scatter(tile, &kind, 0..64, 0..64, 1.0) {
                    assert!(b.height > 0.0 && b.height < 6.0, "{}", b.height);
                    blades += 1;
                }
            }
        }
        assert!(blades > 0);
    }
}
