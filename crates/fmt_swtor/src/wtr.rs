//! Water bodies: instances of `\engine\basewater.wtr` in a room file
//! (`crate::area::read_room`). The asset file itself is not in the archives;
//! everything a water body is lives in its instance's properties, beside the
//! usual position, rotation and scale.
//!
//! Two string properties hold hex text of a gzip member (`1F8B08…`):
//!
//! * [`SURFACE`]: the water's flat surface as a triangulated polygon,
//!   `u8 version (1)`, `u16 n`, `n` points of three `f32` in game units
//!   relative to the instance (y always 0 so far), `u16 m`, `m` `u16`
//!   triangle indices (`m = 3 (n - 2)` in every body read).
//! * [`DEPTH_TEXTURE`]: `u8 version (1)`, `u32 width`, `u32 depth`, then
//!   `width * depth` bytes over the surface's bounds (0..254). The game
//!   names this property `DepthTexture`, and the bytes trace shorelines and
//!   where terrain rises through the water. The game can also build its
//!   water depth map at run time by casting rays down from the surface; this
//!   reader uses the stored map in its place, which is an inference.
//!
//! Every other property is named in [`NAMES`]. The names and their hashes
//! come from the game's own name-to-hash table for water bodies, and the way
//! the game packs them into its water shader is described in
//! `docs/WATER-SPEC.md`.
//!
//! Found by reading Tython's rooms (24 bodies); not described in the SWTOR
//! community tools checked (SWTOR IO Tools lists `.wtr` as out of scope).

/// `AngleOpacityScale`.
pub const ANGLE_OPACITY_SCALE: u32 = 0xe19c_6092;
/// `DeepColor`.
pub const DEEP_COLOUR: u32 = 0xa4de_e397;
/// `DepthFilterBlurriness`.
pub const DEPTH_FILTER_BLURRINESS: u32 = 0xc4f0_c470;
/// `DepthModulator`.
pub const DEPTH_MODULATOR: u32 = 0x9458_550c;
/// `DepthTexture`.
pub const DEPTH_TEXTURE: u32 = 0x06c6_71d8;
/// `DistanceOpacityScale`.
pub const DISTANCE_OPACITY_SCALE: u32 = 0xc7a1_e914;
/// `GlossColor`.
pub const GLOSS_COLOUR: u32 = 0xef24_1b39;
/// `KneePosition1`.
pub const KNEE_POSITION_1: u32 = 0x012a_9c45;
/// `KneePosition2`.
pub const KNEE_POSITION_2: u32 = 0x012a_9c46;
/// `KneePosition3`.
pub const KNEE_POSITION_3: u32 = 0x012a_9c47;
/// `KneeValue1`.
pub const KNEE_VALUE_1: u32 = 0x7925_2003;
/// `KneeValue2`.
pub const KNEE_VALUE_2: u32 = 0x7925_2004;
/// `KneeValue3`.
pub const KNEE_VALUE_3: u32 = 0x7925_2005;
/// `KneeValueAt1`.
pub const KNEE_VALUE_AT_1: u32 = 0x1226_5370;
/// `NormalMap1`.
pub const NORMAL_MAP_1: u32 = 0x97bd_57bc;
/// `NormalMap1CoordScale`.
pub const NORMAL_MAP_1_COORD_SCALE: u32 = 0xa0a2_e891;
/// `NormalMap1Dir`.
pub const NORMAL_MAP_1_DIR: u32 = 0xf39c_5df1;
/// `NormalMap1Rotation`.
pub const NORMAL_MAP_1_ROTATION: u32 = 0x309b_8eda;
/// `NormalMap1Speed`.
pub const NORMAL_MAP_1_SPEED: u32 = 0x6272_0b6b;
/// `NormalMap2`.
pub const NORMAL_MAP_2: u32 = 0x97bd_57bd;
/// `NormalMap2CoordScale`.
pub const NORMAL_MAP_2_COORD_SCALE: u32 = 0x073b_b612;
/// `NormalMap2Dir`.
pub const NORMAL_MAP_2_DIR: u32 = 0x2223_2eb0;
/// `NormalMap2Rotation`.
pub const NORMAL_MAP_2_ROTATION: u32 = 0x03b5_4cdb;
/// `NormalMap2Speed`.
pub const NORMAL_MAP_2_SPEED: u32 = 0x789e_6caa;
/// `NormalMapScale`.
pub const NORMAL_MAP_SCALE: u32 = 0xa1df_4eb5;
/// `ReflectionModulator`.
pub const REFLECTION_MODULATOR: u32 = 0x0599_03c4;
/// `ShallowColor`.
pub const SHALLOW_COLOUR: u32 = 0x6f62_abaf;
/// `SpecularPower`.
pub const SPECULAR_POWER: u32 = 0x172a_4ec2;
/// `SurfaceKneePosition1`.
pub const SURFACE_KNEE_POSITION_1: u32 = 0x34b3_3598;
/// `SurfaceKneePosition2`.
pub const SURFACE_KNEE_POSITION_2: u32 = 0x34b3_3599;
/// `SurfaceKneePosition3`.
pub const SURFACE_KNEE_POSITION_3: u32 = 0x34b3_359a;
/// `SurfaceKneeValue1`.
pub const SURFACE_KNEE_VALUE_1: u32 = 0x6eb9_6870;
/// `SurfaceKneeValue2`.
pub const SURFACE_KNEE_VALUE_2: u32 = 0x6eb9_6871;
/// `SurfaceKneeValue3`.
pub const SURFACE_KNEE_VALUE_3: u32 = 0x6eb9_6872;
/// `SurfaceKneeValueAt0`.
pub const SURFACE_KNEE_VALUE_AT_0: u32 = 0x27c3_355c;
/// `SurfaceKneeValueAt1`.
pub const SURFACE_KNEE_VALUE_AT_1: u32 = 0x27c3_355d;
/// `SurfaceMap`.
pub const SURFACE_MAP: u32 = 0x5430_eb0f;
/// `SurfaceMapCoordScale`.
pub const SURFACE_MAP_COORD_SCALE: u32 = 0xaf21_9c64;
/// `SurfaceMapShininess`.
pub const SURFACE_MAP_SHININESS: u32 = 0x9eb3_46d7;
/// `wtrTextureIndex`.
pub const TEXTURE_INDEX: u32 = 0x67d5_6c2c;
/// `wtrVertexData`.
pub const SURFACE: u32 = 0x577a_a423;

/// The surface's byte map is the stored [`DEPTH_TEXTURE`].
pub const MASK: u32 = DEPTH_TEXTURE;
/// Older names for [`SHALLOW_COLOUR`], [`DEEP_COLOUR`] and [`NORMAL_MAP_1`].
pub const COLOUR_SHALLOW: u32 = SHALLOW_COLOUR;
pub const COLOUR_DEEP: u32 = DEEP_COLOUR;
pub const NORMAL_MAP: u32 = NORMAL_MAP_1;

/// Every water property the game names, by hash.
pub const NAMES: &[(u32, &str)] = &[
    (ANGLE_OPACITY_SCALE, "AngleOpacityScale"),
    (DEEP_COLOUR, "DeepColor"),
    (DEPTH_FILTER_BLURRINESS, "DepthFilterBlurriness"),
    (DEPTH_MODULATOR, "DepthModulator"),
    (DEPTH_TEXTURE, "DepthTexture"),
    (DISTANCE_OPACITY_SCALE, "DistanceOpacityScale"),
    (GLOSS_COLOUR, "GlossColor"),
    (KNEE_POSITION_1, "KneePosition1"),
    (KNEE_POSITION_2, "KneePosition2"),
    (KNEE_POSITION_3, "KneePosition3"),
    (KNEE_VALUE_1, "KneeValue1"),
    (KNEE_VALUE_2, "KneeValue2"),
    (KNEE_VALUE_3, "KneeValue3"),
    (KNEE_VALUE_AT_1, "KneeValueAt1"),
    (NORMAL_MAP_1, "NormalMap1"),
    (NORMAL_MAP_1_COORD_SCALE, "NormalMap1CoordScale"),
    (NORMAL_MAP_1_DIR, "NormalMap1Dir"),
    (NORMAL_MAP_1_ROTATION, "NormalMap1Rotation"),
    (NORMAL_MAP_1_SPEED, "NormalMap1Speed"),
    (NORMAL_MAP_2, "NormalMap2"),
    (NORMAL_MAP_2_COORD_SCALE, "NormalMap2CoordScale"),
    (NORMAL_MAP_2_DIR, "NormalMap2Dir"),
    (NORMAL_MAP_2_ROTATION, "NormalMap2Rotation"),
    (NORMAL_MAP_2_SPEED, "NormalMap2Speed"),
    (NORMAL_MAP_SCALE, "NormalMapScale"),
    (REFLECTION_MODULATOR, "ReflectionModulator"),
    (SHALLOW_COLOUR, "ShallowColor"),
    (SPECULAR_POWER, "SpecularPower"),
    (SURFACE_KNEE_POSITION_1, "SurfaceKneePosition1"),
    (SURFACE_KNEE_POSITION_2, "SurfaceKneePosition2"),
    (SURFACE_KNEE_POSITION_3, "SurfaceKneePosition3"),
    (SURFACE_KNEE_VALUE_1, "SurfaceKneeValue1"),
    (SURFACE_KNEE_VALUE_2, "SurfaceKneeValue2"),
    (SURFACE_KNEE_VALUE_3, "SurfaceKneeValue3"),
    (SURFACE_KNEE_VALUE_AT_0, "SurfaceKneeValueAt0"),
    (SURFACE_KNEE_VALUE_AT_1, "SurfaceKneeValueAt1"),
    (SURFACE_MAP, "SurfaceMap"),
    (SURFACE_MAP_COORD_SCALE, "SurfaceMapCoordScale"),
    (SURFACE_MAP_SHININESS, "SurfaceMapShininess"),
    (TEXTURE_INDEX, "wtrTextureIndex"),
    (SURFACE, "wtrVertexData"),
];

/// The name of a water property hash, if the game names it.
pub fn name(id: u32) -> Option<&'static str> {
    NAMES.iter().find(|(h, _)| *h == id).map(|(_, n)| *n)
}

#[derive(Debug, PartialEq)]
pub enum Error {
    NotHex,
    NotGzip,
    Inflate,
    Version(u8),
    Short { at: usize },
    Index { index: u16, points: usize },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotHex => write!(f, "not hex text"),
            Error::NotGzip => write!(f, "not a gzip member"),
            Error::Inflate => write!(f, "gzip payload does not inflate"),
            Error::Version(v) => write!(f, "unknown version {v}"),
            Error::Short { at } => write!(f, "ends before offset {at}"),
            Error::Index { index, points } => {
                write!(f, "index {index} past the {points} points")
            }
        }
    }
}

impl std::error::Error for Error {}

/// The bytes inside hex text of a gzip member.
pub fn hex_gzip(text: &str) -> Result<Vec<u8>, Error> {
    let t = text.as_bytes();
    if !t.len().is_multiple_of(2) {
        return Err(Error::NotHex);
    }
    let nibble = |c: u8| {
        (c as char)
            .to_digit(16)
            .map(|d| d as u8)
            .ok_or(Error::NotHex)
    };
    let bytes = t
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| Ok(nibble(p[0])? << 4 | nibble(p[1])?))
        .collect::<Result<Vec<u8>, Error>>()?;
    gunzip(&bytes)
}

/// The payload of one gzip member (RFC 1952).
pub fn gunzip(b: &[u8]) -> Result<Vec<u8>, Error> {
    if b.len() < 18 || b[0] != 0x1f || b[1] != 0x8b || b[2] != 8 {
        return Err(Error::NotGzip);
    }
    let flags = b[3];
    let mut o = 10;
    if flags & 4 != 0 {
        let extra = b.get(o..o + 2).ok_or(Error::NotGzip)?;
        o += 2 + usize::from(u16::from_le_bytes([extra[0], extra[1]]));
    }
    for bit in [8u8, 16] {
        if flags & bit != 0 {
            while *b.get(o).ok_or(Error::NotGzip)? != 0 {
                o += 1;
            }
            o += 1;
        }
    }
    if flags & 2 != 0 {
        o += 2;
    }
    let body = b.get(o..b.len() - 8).ok_or(Error::NotGzip)?;
    miniz_oxide::inflate::decompress_to_vec(body).map_err(|_| Error::Inflate)
}

/// A water body's surface: points in game units relative to its instance,
/// and triangles over them.
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    pub points: Vec<[f32; 3]>,
    pub indices: Vec<u16>,
}

struct Reader<'a> {
    b: &'a [u8],
    o: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], Error> {
        let s = self
            .b
            .get(self.o..self.o + n)
            .ok_or(Error::Short { at: self.o + n })?;
        self.o += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, Error> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn f32(&mut self) -> Result<f32, Error> {
        Ok(f32::from_bits(self.u32()?))
    }
}

/// Reads an inflated [`SURFACE`].
pub fn read_surface(raw: &[u8]) -> Result<Surface, Error> {
    let mut r = Reader { b: raw, o: 0 };
    let version = r.u8()?;
    if version != 1 {
        return Err(Error::Version(version));
    }
    let n = usize::from(r.u16()?);
    let mut points = Vec::with_capacity(n);
    for _ in 0..n {
        points.push([r.f32()?, r.f32()?, r.f32()?]);
    }
    let m = usize::from(r.u16()?);
    let mut indices = Vec::with_capacity(m);
    for _ in 0..m {
        let i = r.u16()?;
        if usize::from(i) >= n {
            return Err(Error::Index {
                index: i,
                points: n,
            });
        }
        indices.push(i);
    }
    Ok(Surface { points, indices })
}

/// An inflated [`MASK`]: `values[row * width + column]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    pub width: usize,
    pub depth: usize,
    pub values: Vec<u8>,
}

/// Reads an inflated [`MASK`].
pub fn read_mask(raw: &[u8]) -> Result<Mask, Error> {
    let mut r = Reader { b: raw, o: 0 };
    let version = r.u8()?;
    if version != 1 {
        return Err(Error::Version(version));
    }
    let width = r.u32()? as usize;
    let depth = r.u32()? as usize;
    let values = r.take(width.saturating_mul(depth))?.to_vec();
    Ok(Mask {
        width,
        depth,
        values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_surface() {
        let mut raw = vec![1u8, 3, 0];
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 2.0]] {
            for v in p {
                raw.extend_from_slice(&v.to_le_bytes());
            }
        }
        raw.extend_from_slice(&3u16.to_le_bytes());
        for i in [0u16, 2, 1] {
            raw.extend_from_slice(&i.to_le_bytes());
        }
        let s = read_surface(&raw).unwrap();
        assert_eq!(s.points[2], [0.0, 0.0, 2.0]);
        assert_eq!(s.indices, vec![0, 2, 1]);
        let last = raw.len() - 2;
        raw[last] = 7;
        assert_eq!(
            read_surface(&raw),
            Err(Error::Index {
                index: 7,
                points: 3
            })
        );
    }

    #[test]
    fn reads_a_mask() {
        let mut raw = vec![1u8];
        raw.extend_from_slice(&2u32.to_le_bytes());
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&[9, 254]);
        let m = read_mask(&raw).unwrap();
        assert_eq!(
            (m.width, m.depth, m.values.as_slice()),
            (2, 1, &[9u8, 254][..])
        );
    }

    #[test]
    fn hex_gzip_round_trip() {
        // gzip of b"water", flags 0, written by hand: header, a stored
        // deflate block, CRC32 and length.
        let mut g = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        g.extend_from_slice(&[1, 5, 0, 0xfa, 0xff]);
        g.extend_from_slice(b"water");
        g.extend_from_slice(&[0; 8]);
        let text: String = g.iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(hex_gzip(&text).unwrap(), b"water");
        assert_eq!(hex_gzip("1F8"), Err(Error::NotHex));
    }
}
