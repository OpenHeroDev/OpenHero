//! Terrain tiles (`.hms` instances): a height grid and its triangles.
//!
//! A room places a terrain tile as an instance whose asset is
//! `\engine\heightmap.hms`. The tile itself is the instance's blob property
//! [`HEIGHT_BLOB`]: a u32 length and a compressed stream, either zlib or
//! zstd. In Tython 278 of 310 tiles are zlib and 32 are zstd, so the codec
//! is told by the stream's own magic, not by the asset.
//!
//! The front of the stream is the heightfield ([`Field`]). The level of
//! detail meshes sit at its end, with this layout:
//!
//! ```text
//! u32 start marker | i32 x origin | i32 y origin | u32 width | u32 depth
//! which border points each of the three reduced levels keeps, one bit each
//! u32 layers
//! (u32 start, u32 end)[4 * layers]   index ranges, level by level
//! u32 bytes from here to the end marker, less these four
//! u32 samples | u32 indices | u32 bytes of the two tables below
//! sample, 16 bytes: f32 height, u16 i, u16 j, tangent[4], normal[4]
//! u16 indices[indices]
//! u32 end marker
//! ```
//!
//! The ranges follow each other without a gap, from zero to the index count.
//! Range `level * layers + layer` holds the triangles one texture layer
//! draws at one level, and it may be empty. The byte counts, the end marker
//! and the ranges all have to agree before the mesh is read. They do in every
//! tile of the 214 checked. A tile that is one whole hole has no such mesh.
//!
//! The meshes carry the game's own reduced levels, each with a wall that
//! hangs down from the tile's border to hide the gap beside a tile at another
//! level. A wall's lower samples repeat a border point at a lower height, so
//! a grid point can have two samples. All others lie on the heightfield.
//!
//! Samples lie on a 64 by 64 grid with 0.2 units between neighbours. Tython
//! places its tile origins 12.6 units apart, which is 63 steps of 0.2, so
//! the grid and the placement agree. Heights use the 10 m unit models use.
//!
//! The last eight bytes of a sample are the vertex's frame: a tangent and a normal. Each is three signed bytes with
//! 127.5 as zero and scaled to unit length, and the fourth byte is always
//! 127, which is zero. Level ground gives a tangent of `(1, 0, 0)` and a
//! normal of `(0, 0, 1)`. The two are perpendicular to within rounding, and
//! every normal points up. The normal is smoother than the heights: where a
//! flat plateau's stored heights wobble by a few centimetres per step, the
//! frame still reads level. The frame is shading data, so the triangles
//! decide where the surface is and the frame cannot check a height.
//!
//! Heights are stored directly and need no repair.

use std::collections::HashSet;

/// The instance property a terrain tile's compressed blob is stored in.
pub const HEIGHT_BLOB: u32 = 0xa3ab26ae;

/// Units between neighbouring samples on a tile's grid.
pub const SAMPLE_SPACING: f32 = 0.2;

/// A tile's grid is 64 by 64 samples, with some absent where the terrain
/// does not cover them.
pub const GRID_SIDE: u16 = 64;

/// The most a tile may decompress to, so a damaged length cannot exhaust
/// memory. Real tiles are about 0.5 MB.
pub const MAX_DECOMPRESSED: usize = 64 * 1024 * 1024;

/// The zstd frame magic, which tells the two codecs apart.
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The stream is neither zlib nor zstd, or is damaged.
    Inflate(String),
    /// No offset in the stream has a header and tables that fit the end.
    NoHeader,
    /// A table runs past the stream.
    Short { at: usize },
    /// The header's counts cannot describe the stream.
    Counts { samples: u32, indices: u32 },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Inflate(e) => write!(f, "compressed stream: {e}"),
            Error::NoHeader => write!(f, "no tile header fits the end of the stream"),
            Error::Short { at } => write!(f, "stream ends before offset {at}"),
            Error::Counts { samples, indices } => {
                write!(
                    f,
                    "impossible tile counts: {samples} samples, {indices} indices"
                )
            }
        }
    }
}

impl std::error::Error for Error {}

/// One grid point: where it sits, how high it is, and how its surface is
/// turned, in the game's units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub i: u16,
    pub j: u16,
    /// In the same 10 m units as a model's positions.
    pub height: f32,
    /// The surface's tangent, in the tile's own space. Level ground gives
    /// `[1, 0, 0]`, along the grid's `i` axis.
    pub tangent: [f32; 3],
    /// The surface's normal, in the tile's own space. Level ground gives
    /// `[0, 0, 1]`, straight up.
    pub normal: [f32; 3],
}

/// A vertex frame from its eight packed bytes: three signed bytes per vector
/// with 127.5 as zero, scaled to unit length. A zero vector stays zero.
fn frame(bytes: &[u8; 8]) -> ([f32; 3], [f32; 3]) {
    let vector = |b: &[u8]| {
        let mut v = [0.0f32; 3];
        for (k, out) in v.iter_mut().enumerate() {
            *out = (f32::from(b[k]) - 127.5) / 127.5;
        }
        let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if length > 0.0 {
            for x in &mut v {
                *x /= length;
            }
        }
        v
    };
    (vector(&bytes[..3]), vector(&bytes[4..7]))
}

impl Sample {
    /// The sample in the tile's own space: its grid position at
    /// [`SAMPLE_SPACING`] and its height, in the game's units.
    pub fn local(self) -> [f32; 3] {
        [
            f32::from(self.i) * SAMPLE_SPACING,
            self.height,
            f32::from(self.j) * SAMPLE_SPACING,
        ]
    }
}

/// A decoded tile: its height samples, the closest level of detail's
/// triangles, optional coarser LOD triangles (levels 1..3), and what the
/// header said.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub samples: Vec<Sample>,
    /// Triangles into `samples` for the closest level of detail (LOD 0).
    pub triangles: Vec<[u16; 3]>,
    /// Triangles for coarser levels of detail (LOD 1, 2, 3) when present in
    /// the tile's strip boundaries.
    pub lod_triangles: Vec<Vec<[u16; 3]>>,
    /// Texture layers the closest level of detail draws.
    pub layers: usize,
    /// The lowest sample, which is the foot of a border wall.
    pub lowest: f32,
    /// The bytes the sample and index tables take together, as the header
    /// gives them.
    pub unknown: u32,
    /// The heightfield and texture layers at the front of the stream, when
    /// they read ([`read_field`]).
    pub field: Option<Field>,
}

/// The front of a tile's stream: its heightfield, holes, texture layers and
/// their blend weights. Laid out as:
///
/// ```text
/// u8 flags | u32 width | u32 depth | (12 bytes when flags & 8)
/// u8 has holes | (hole bits, (width * depth + 7) / 8 bytes, when set)
/// border heights, f32 pairs: for x in 0..width (row 0, row depth-1),
///                            then for y in 1..depth-1 (column 0, column width-1)
/// inner heights, u16 x 0.0019531548, x outer then y: for x in 1..width-1,
///                                                     for y in 1..depth-1
/// u8 layer slots n (4, 8 or 12) | n layer ids (255 = unused)
/// weights: (2 width - 1) x (2 depth - 1) records of n bytes, each summing
///          to 255, row by row
/// ```
///
/// The height layout and the 0.0019531548 scale are as STE2 (UltimaKaosXIII's
/// terrain extractor) reads them; its notes credit the scale to the game
/// client. The layer table and the weights after the heights are ours: in the
/// Assault on Tython flashpoint every one of 95 tiles in `gnarls_new` has
/// them, the ids are the area's terrain material palette (`area.dat` section
/// 4, [`crate::area`]), and the number of used ids equals the texture layers
/// the trailing mesh draws.
///
/// Heights are in the 10 m units models use, from the tile's own origin.
/// Grid points are [`SAMPLE_SPACING`] apart.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub flags: u8,
    pub width: usize,
    pub depth: usize,
    /// One bit per grid point, `y * width + x`... read as STE2 does (see
    /// [`Field::is_solid`]); `None` when the tile has no holes.
    pub holes: Option<Vec<u8>>,
    /// `heights[y * width + x]`, game units.
    pub heights: Vec<f32>,
    /// The texture layer slots: palette ids, 255 for an unused slot.
    pub layers: Vec<u8>,
    /// `weights[(y * weight_width() + x) * layers.len() + k]`: layer `k`'s
    /// share at weight point `(x, y)`, out of 255.
    pub weights: Vec<u8>,
    /// The tile's colour map, RGB at `(y * width + x) * 3`, when it has one.
    pub colours: Option<Vec<u8>>,
    /// Detail paint (grass, small scatter): per channel, its id (the
    /// area's `dydtex`/`dydchannel` id; 1-31 billboards, 32-63 meshes) and
    /// its density at each grid point, `y * width + x`, out of 255.
    pub detail: Vec<(u8, Vec<u8>)>,
}

/// The scale of an inner height: a u16 times this is game units.
pub const INNER_HEIGHT_SCALE: f32 = 0.001_953_154_8;

impl Field {
    /// Weight points across: twice the grid's resolution.
    pub fn weight_width(&self) -> usize {
        2 * self.width - 1
    }

    pub fn weight_depth(&self) -> usize {
        2 * self.depth - 1
    }

    /// The layers in use, with their slot index.
    pub fn used_layers(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
        self.layers
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, id)| *id != 255)
    }

    /// Whether the cell whose corner is grid point (`x`, `y`) is drawn, as
    /// STE2's check reads the bits: index `x * depth + y`, high bit first.
    pub fn is_solid(&self, x: usize, y: usize) -> bool {
        let Some(map) = &self.holes else {
            return true;
        };
        let index = x * self.depth + y;
        map.get(index >> 3)
            .is_some_and(|b| b & (1 << (7 - (index & 7))) != 0)
    }

    /// Whether any triangle is left between the holes.
    fn draws_anything(&self) -> bool {
        self.holes.is_none()
            || (0..self.depth - 1).any(|y| {
                (0..self.width - 1).any(|x| {
                    self.is_solid(x + 1, y)
                        && self.is_solid(x, y + 1)
                        && (self.is_solid(x, y) || self.is_solid(x + 1, y + 1))
                })
            })
    }

    /// The height at grid point (`x`, `y`), in game units.
    pub fn height(&self, x: usize, y: usize) -> f32 {
        self.heights[y * self.width + x]
    }
}

/// Reads the heightfield, holes, layers and weights at the front of a
/// decompressed tile stream (see [`Field`]).
pub fn read_field_from_stream(stream: &[u8]) -> Result<Field, Error> {
    let byte = |o: usize| stream.get(o).copied().ok_or(Error::Short { at: o });
    let u32_at = |o: usize| -> Result<usize, Error> {
        let b = stream.get(o..o + 4).ok_or(Error::Short { at: o })?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let f32_at = |o: usize| -> Result<f32, Error> {
        let b = stream.get(o..o + 4).ok_or(Error::Short { at: o })?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let flags = byte(0)?;
    let (width, depth) = (u32_at(1)?, u32_at(5)?);
    if !(2..=1024).contains(&width) || !(2..=1024).contains(&depth) {
        return Err(Error::Counts {
            samples: width as u32,
            indices: depth as u32,
        });
    }
    let mut at = 9;
    if flags & 8 != 0 {
        at += 12;
    }
    let has_holes = byte(at)? != 0;
    at += 1;
    let holes = if has_holes {
        let n = (width * depth).div_ceil(8);
        let map = stream.get(at..at + n).ok_or(Error::Short { at })?.to_vec();
        at += n;
        Some(map)
    } else {
        None
    };
    let mut heights = vec![f32::NAN; width * depth];
    for x in 0..width {
        heights[x] = f32_at(at)?;
        heights[(depth - 1) * width + x] = f32_at(at + 4)?;
        at += 8;
    }
    for y in 1..depth - 1 {
        heights[y * width] = f32_at(at)?;
        heights[y * width + width - 1] = f32_at(at + 4)?;
        at += 8;
    }
    let inner = (width - 2) * (depth - 2) * 2;
    let block = stream.get(at..at + inner).ok_or(Error::Short { at })?;
    let mut k = 0;
    for x in 1..width - 1 {
        for y in 1..depth - 1 {
            let v = u16::from_le_bytes([block[k], block[k + 1]]);
            heights[y * width + x] = f32::from(v) * INNER_HEIGHT_SCALE;
            k += 2;
        }
    }
    at += inner;
    let slots = usize::from(byte(at)?);
    at += 1;
    if slots == 0 || slots > 32 {
        return Err(Error::Short { at });
    }
    let layers = stream
        .get(at..at + slots)
        .ok_or(Error::Short { at })?
        .to_vec();
    at += slots;
    let count = (2 * width - 1) * (2 * depth - 1) * slots;
    let weights = stream
        .get(at..at + count)
        .ok_or(Error::Short { at })?
        .to_vec();
    at += count;
    // A colour map (flag, then an RGB triple per grid point, x-major), and
    // only after one, the detail (grass and scatter) paint: a count, then
    // per channel its id and a byte per grid point, x-major. Layout as
    // Jedipedia's heightmap spec gives it (via SWTOR IO Tools). Both are
    // optional: a stream that ends early keeps what was read.
    let mut colours = None;
    let mut detail = Vec::new();
    let points = width * depth;
    let reorder = |src: &[u8], stride: usize| -> Vec<u8> {
        // File order is x * depth + y; keep y * width + x like the heights.
        let mut out = vec![0u8; points * stride];
        for x in 0..width {
            for y in 0..depth {
                let from = (x * depth + y) * stride;
                let to = (y * width + x) * stride;
                out[to..to + stride].copy_from_slice(&src[from..from + stride]);
            }
        }
        out
    };
    if stream.get(at).is_some_and(|&f| f != 0) {
        at += 1;
        if let Some(rgb) = stream.get(at..at + points * 3) {
            colours = Some(reorder(rgb, 3));
            at += points * 3;
            if let Some(&n) = stream.get(at) {
                at += 1;
                for _ in 0..n {
                    let Some(&id) = stream.get(at) else { break };
                    let Some(paint) = stream.get(at + 1..at + 1 + points) else {
                        break;
                    };
                    detail.push((id, reorder(paint, 1)));
                    at += 1 + points;
                }
            }
        }
    }
    Ok(Field {
        flags,
        width,
        depth,
        holes,
        heights,
        layers,
        weights,
        colours,
        detail,
    })
}

impl Tile {
    /// The height range over the samples, in game units.
    pub fn height_range(&self) -> Option<(f32, f32)> {
        let mut heights = self
            .samples
            .iter()
            .map(|s| s.height)
            .filter(|h| h.is_finite());
        let first = heights.next()?;
        Some(heights.fold((first, first), |(low, high), h| (low.min(h), high.max(h))))
    }
}

/// Decodes one tile from the bytes of its blob property.
///
/// A tile whose heightfield reads and draws something is kept without its
/// trailing mesh when that mesh does not read, because the heightfield is
/// what is drawn and walked on.
pub fn read(blob: &[u8]) -> Result<Tile, Error> {
    let stream = inflate(blob)?;
    let field = read_field_from_stream(&stream).ok();
    let (header, field) = match (header(&stream), field) {
        (Err(_), Some(field)) if field.draws_anything() => {
            return Ok(Tile {
                samples: Vec::new(),
                triangles: Vec::new(),
                lod_triangles: Vec::new(),
                layers: field.used_layers().count().max(1),
                lowest: field.heights.iter().copied().fold(f32::INFINITY, f32::min),
                unknown: 0,
                field: Some(field),
            });
        }
        (header, field) => (header?, field),
    };
    let sample_count = header.samples as usize;
    let index_count = header.indices as usize;

    let samples_at = header.at + 12;
    let mut samples = Vec::with_capacity(sample_count);
    for k in 0..sample_count {
        let at = samples_at + k * 16;
        let sample = stream.get(at..at + 16).ok_or(Error::Short { at })?;
        let packed: [u8; 8] = sample[8..16].try_into().expect("eight bytes");
        let (tangent, normal) = frame(&packed);
        samples.push(Sample {
            i: u16::from_le_bytes([sample[4], sample[5]]),
            j: u16::from_le_bytes([sample[6], sample[7]]),
            height: f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]),
            tangent,
            normal,
        });
    }

    let indices_at = samples_at + sample_count * 16;
    let table = stream
        .get(indices_at..indices_at + index_count * 2)
        .ok_or(Error::Short { at: indices_at })?;
    let indices: Vec<u16> = table
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();

    let ranges = header.ranges;
    let layers = ranges.len() / LEVELS;
    let extract_lod = |lod: usize| -> Vec<[u16; 3]> {
        let ranges = &ranges[lod * layers..(lod + 1) * layers];
        let cap: usize = ranges.iter().map(|r| r.len() / 3).sum();
        let mut seen = HashSet::with_capacity(cap);
        let mut tris = Vec::with_capacity(cap);
        for range in ranges {
            let (mut k, end) = (range.start, range.end);
            while k + 2 < end {
                let triangle = [indices[k], indices[k + 1], indices[k + 2]];
                if triangle.iter().all(|&v| usize::from(v) < samples.len()) {
                    let mut key = triangle;
                    key.sort_unstable();
                    if seen.insert(key) {
                        tris.push(triangle);
                    }
                }
                k += 3;
            }
        }
        tris
    };
    let triangles = extract_lod(0);
    let lod_triangles = (1..LEVELS).map(extract_lod).collect();
    let lowest = samples
        .iter()
        .map(|s| s.height)
        .fold(f32::INFINITY, f32::min);

    Ok(Tile {
        samples,
        triangles,
        lod_triangles,
        layers,
        lowest,
        unknown: header.table_bytes,
        field,
    })
}

/// Levels of detail the trailing meshes hold.
const LEVELS: usize = 4;

/// The marker after the index table, the last four bytes of a stream.
const END_MARKER: u32 = 0xABCD_EFAB;

/// A header, the counts it declares and the index ranges before it.
struct Header {
    /// Where the sample count is.
    at: usize,
    samples: u32,
    indices: u32,
    table_bytes: u32,
    /// The index range of each layer of each level, level by level.
    ranges: Vec<std::ops::Range<usize>>,
}

/// The offset in `stream` whose counts, byte sizes, end marker and index
/// ranges all agree. Scanning backwards keeps the heightfield out of the way.
fn header(stream: &[u8]) -> Result<Header, Error> {
    let u32_at =
        |o: usize| u32::from_le_bytes([stream[o], stream[o + 1], stream[o + 2], stream[o + 3]]);
    // A size word, three counts, one sample, one triangle and the marker.
    const SMALLEST: usize = 4 + 12 + 16 + 6 + 4;
    if stream.len() < SMALLEST || u32_at(stream.len() - 4) != END_MARKER {
        return Err(Error::NoHeader);
    }
    for at in (4..=stream.len() - (SMALLEST - 4)).rev() {
        let table_bytes = u32_at(at + 8);
        if at + 12 + table_bytes as usize + 4 != stream.len()
            || u32_at(at - 4).checked_sub(12) != Some(table_bytes)
        {
            continue;
        }
        let (samples, indices) = (u32_at(at), u32_at(at + 4));
        if samples == 0
            || samples > 65_536
            || indices == 0
            || u64::from(samples) * 16 + u64::from(indices) * 2 != u64::from(table_bytes)
        {
            continue;
        }
        if let Some(ranges) = index_ranges(&stream[..at - 4], indices as usize) {
            return Ok(Header {
                at,
                samples,
                indices,
                table_bytes,
                ranges,
            });
        }
    }
    Err(Error::NoHeader)
}

/// The index ranges at the end of `front`: a layer count, then a start and
/// an end for every layer of every level. They run from zero to `indices`
/// without a gap.
fn index_ranges(front: &[u8], indices: usize) -> Option<Vec<std::ops::Range<usize>>> {
    (1..=256usize).find_map(|layers| {
        let table = front.len().checked_sub(layers * LEVELS * 8)?;
        let count = front.get(table.checked_sub(4)?..table)?;
        if u32::from_le_bytes(count.try_into().ok()?) as usize != layers {
            return None;
        }
        let mut next = 0;
        let ranges = front[table..]
            .chunks_exact(8)
            .map(|b| {
                let start = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
                let end = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
                let follows = start == next && end >= start;
                next = end;
                follows.then_some(start..end)
            })
            .collect::<Option<Vec<_>>>()?;
        (next == indices).then_some(ranges)
    })
}

/// The blob's compressed stream, zlib or zstd, as its own magic says.
fn inflate(raw: &[u8]) -> Result<Vec<u8>, Error> {
    if raw.starts_with(&ZSTD_MAGIC) {
        return crate::unzstd(raw, MAX_DECOMPRESSED)
            .map_err(|e| Error::Inflate(format!("zstd: {e}")));
    }
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(raw, MAX_DECOMPRESSED)
        .map_err(|e| Error::Inflate(format!("{e:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 by 3 grid with two layers and four levels. The first level's
    /// second layer is empty, as some real tiles have it.
    fn tile_stream(heights: [f32; 9]) -> Vec<u8> {
        let mut out = Vec::new();
        // The front of the stream: not read here.
        out.extend(7u32.to_le_bytes());
        out.extend(9u32.to_le_bytes());
        out.extend(2u32.to_le_bytes()); // layers
        for bounds in [0u32, 6, 6, 9, 9, 9, 12, 15, 15].windows(2) {
            out.extend(bounds[0].to_le_bytes());
            out.extend(bounds[1].to_le_bytes());
        }
        let table_bytes = 9u32 * 16 + 15 * 2;
        out.extend((table_bytes + 12).to_le_bytes());
        out.extend(9u32.to_le_bytes()); // samples
        out.extend(15u32.to_le_bytes()); // indices
        out.extend(table_bytes.to_le_bytes());
        for (k, height) in heights.into_iter().enumerate() {
            out.extend(height.to_le_bytes());
            out.extend((k as u16 % 3).to_le_bytes());
            out.extend((k as u16 / 3).to_le_bytes());
            // Level ground: the tangent points along i, the normal is up.
            out.extend([0xFF, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0xFE, 0x7F]);
        }
        // Five triangles; only the first two are in the first level.
        for index in [0u16, 1, 4, 1, 2, 5, 3, 4, 7, 4, 5, 8, 6, 7, 8] {
            out.extend(index.to_le_bytes());
        }
        out.extend(END_MARKER.to_le_bytes());
        out
    }

    #[test]
    fn reads_a_tile() {
        let z = miniz_oxide::deflate::compress_to_vec_zlib(
            &tile_stream([-2.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]),
            6,
        );
        let tile = read(&z).unwrap();
        assert_eq!(tile.samples.len(), 9);
        let sample = tile.samples[4];
        assert_eq!((sample.i, sample.j, sample.height), (1, 1, 4.0));
        assert!(sample.tangent[0] > 0.99, "{:?}", sample.tangent);
        assert!(sample.normal[2] > 0.99, "{:?}", sample.normal);
        assert_eq!(tile.layers, 2);
        assert_eq!(tile.lowest, -2.0);
        assert_eq!(tile.unknown, 9 * 16 + 15 * 2);
        assert_eq!(tile.triangles, [[0, 1, 4], [1, 2, 5]]);
        // An empty range does not move the levels after it.
        assert_eq!(
            tile.lod_triangles,
            [vec![[3, 4, 7]], vec![[4, 5, 8]], vec![[6, 7, 8]]]
        );
        assert_eq!(tile.height_range(), Some((-2.0, 8.0)));
    }

    #[test]
    fn reads_a_zstd_tile() {
        let stream = tile_stream([0.0; 9]);
        let z = zstd::bulk::compress(&stream, 1).unwrap();
        let tile = read(&z).unwrap();
        assert_eq!(tile.samples.len(), 9);
        assert_eq!(tile.triangles.len(), 2);
    }

    #[test]
    fn a_sample_is_placed_on_its_grid() {
        assert_eq!(
            Sample {
                i: 3,
                j: 5,
                height: 2.5,
                tangent: [1.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
            }
            .local(),
            [0.6, 2.5, 1.0]
        );
    }

    #[test]
    fn a_frame_decodes_to_two_unit_vectors() {
        // Level ground: tangent along +i, normal up, and the two square.
        let (tangent, normal) = frame(&[0xFF, 0x7F, 0x7F, 0x00, 0x7F, 0x7F, 0xFE, 0x00]);
        assert!((tangent[0] - 1.0).abs() < 0.01, "{tangent:?}");
        assert!((normal[2] - 1.0).abs() < 0.01, "{normal:?}");
        let dot = tangent.iter().zip(normal).map(|(a, b)| a * b).sum::<f32>();
        assert!(dot.abs() < 0.01, "{dot}");
        let length = normal.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((length - 1.0).abs() < 1e-6, "{length}");
        // All-zero bytes decode to a unit diagonal rather than dividing by
        // zero.
        let (low, _) = frame(&[0; 8]);
        let length = low.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((length - 1.0).abs() < 1e-6, "{length}");
    }

    #[test]
    fn rejects_damage() {
        assert!(matches!(read(b"not compressed"), Err(Error::Inflate(_))));
        // A zlib stream with no header that fits is not a tile.
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&[0u8; 40], 6);
        assert_eq!(read(&z), Err(Error::NoHeader));
        // Neither is one whose sizes disagree with its end.
        let mut long = tile_stream([0.0; 9]);
        let end = long.len() - 4;
        long.splice(end..end, [0, 0]);
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&long, 6);
        assert_eq!(read(&z), Err(Error::NoHeader));
    }
}
