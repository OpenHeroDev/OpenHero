//! The two shape blobs of a placed environment region.
//!
//! A room places an environment region as an instance of one engine asset.
//! The region's shape is a volume and a list of edges, and each is stored as
//! a text property. The text is the hexadecimal form of a gzip stream.
//!
//! ```text
//! volume: u8 1 | u16 vertices | vertex: f32 x, y, z, height | u16 indices | u16 index
//! edges:  u32 1 | u32 edges   | edge: f32 origin[3], direction[3], inward normal[3], length
//! ```
//!
//! The indices are a triangle list. Every triangle is the floor of a prism
//! that rises by the height its vertices carry. A region whose text is empty
//! or whose volume has no vertices holds no point.

/// The most one blob may inflate to, in bytes. The biggest one on the
/// install is under 8 KB.
const MAX_BYTES: usize = 1 << 20;

/// The floor of a region and how far it rises.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Volume {
    /// `x, y, z` of a floor point and the height of the region above it.
    pub vertices: Vec<[f32; 4]>,
    /// Three indices into `vertices` for each triangle.
    pub indices: Vec<u16>,
}

/// One side of a region's outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    pub origin: [f32; 3],
    /// The unit direction the side runs in.
    pub direction: [f32; 3],
    /// The unit direction that points into the region.
    pub normal: [f32; 3],
    pub length: f32,
}

/// Reads the volume text. An empty text gives an empty volume.
pub fn read_volume(text: &str) -> Result<Volume, String> {
    let bytes = unpack(text)?;
    if bytes.is_empty() {
        return Ok(Volume::default());
    }
    let mut at = Cursor(&bytes);
    let version = at.take::<1>()?[0];
    if version != 1 {
        return Err(format!("the region volume has version {version}, not 1"));
    }
    let count = at.u16()?;
    let mut vertices = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        vertices.push([at.f32()?, at.f32()?, at.f32()?, at.f32()?]);
    }
    let count = at.u16()?;
    let mut indices = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let index = at.u16()?;
        if usize::from(index) >= vertices.len() {
            return Err(format!("the region volume names vertex {index}"));
        }
        indices.push(index);
    }
    Ok(Volume { vertices, indices })
}

/// Reads the edge text. An empty text gives no edges.
pub fn read_edges(text: &str) -> Result<Vec<Edge>, String> {
    let bytes = unpack(text)?;
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut at = Cursor(&bytes);
    let version = at.u32()?;
    if version != 1 {
        return Err(format!("the region edges have version {version}, not 1"));
    }
    let count = at.u32()?;
    let mut edges = Vec::new();
    for _ in 0..count {
        edges.push(Edge {
            origin: at.vec3()?,
            direction: at.vec3()?,
            normal: at.vec3()?,
            length: at.f32()?,
        });
    }
    Ok(edges)
}

struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or("the region blob ends early")?;
        self.0 = rest;
        Ok(*head)
    }
    fn u16(&mut self) -> Result<u16, String> {
        self.take().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Result<u32, String> {
        self.take().map(u32::from_le_bytes)
    }
    fn f32(&mut self) -> Result<f32, String> {
        self.take().map(f32::from_le_bytes)
    }
    fn vec3(&mut self) -> Result<[f32; 3], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
}

/// The bytes behind a property's hexadecimal gzip text.
fn unpack(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return Err("the region text has an odd number of digits".into());
    }
    let digit = |byte: u8| {
        (byte as char)
            .to_digit(16)
            .map(|value| value as u8)
            .ok_or("the region text is not hexadecimal")
    };
    let mut packed = Vec::with_capacity(digits.len() / 2);
    for pair in digits.chunks_exact(2) {
        packed.push(digit(pair[0])? << 4 | digit(pair[1])?);
    }
    gunzip(&packed)
}

/// Inflates one gzip member. The checksum at its end is not checked.
fn gunzip(packed: &[u8]) -> Result<Vec<u8>, String> {
    const EXTRA: u8 = 4;
    const NAME: u8 = 8;
    const COMMENT: u8 = 16;
    const HEADER_SUM: u8 = 2;
    let short = "the region gzip stream ends early";
    if packed.get(..3) != Some(&[0x1f, 0x8b, 8]) {
        return Err("the region blob is not a gzip stream".into());
    }
    let flags = *packed.get(3).ok_or(short)?;
    let mut rest = packed.get(10..).ok_or(short)?;
    if flags & EXTRA != 0 {
        let (size, after) = rest.split_first_chunk::<2>().ok_or(short)?;
        rest = after
            .get(usize::from(u16::from_le_bytes(*size))..)
            .ok_or(short)?;
    }
    for text in [NAME, COMMENT] {
        if flags & text != 0 {
            let end = rest.iter().position(|b| *b == 0).ok_or(short)?;
            rest = &rest[end + 1..];
        }
    }
    if flags & HEADER_SUM != 0 {
        rest = rest.get(2..).ok_or(short)?;
    }
    miniz_oxide::inflate::decompress_to_vec_with_limit(rest, MAX_BYTES)
        .map_err(|error| format!("the region blob did not inflate: {error:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The property text of `bytes`: a gzip stream as hexadecimal digits.
    fn text(bytes: &[u8]) -> String {
        let mut packed = vec![0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 0];
        packed.extend(b"name\0");
        packed.extend(miniz_oxide::deflate::compress_to_vec(bytes, 6));
        packed.extend([0; 8]);
        let mut out: String = packed.iter().map(|b| format!("{b:02X}")).collect();
        out.push('\0');
        out
    }

    #[test]
    fn a_volume_and_its_edges_are_read_from_their_text() {
        let mut volume = vec![1, 3, 0];
        for value in [
            0.0f32, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 2.0, 1.0, 0.0, 0.0, 2.0,
        ] {
            volume.extend(value.to_le_bytes());
        }
        volume.extend([3, 0, 0, 0, 1, 0, 2, 0]);
        let read = read_volume(&text(&volume)).expect("a volume");
        assert_eq!(read.vertices[1], [0.0, 0.0, 1.0, 2.0]);
        assert_eq!(read.indices, [0, 1, 2]);

        let mut edges = vec![1, 0, 0, 0, 1, 0, 0, 0];
        for value in 0..10 {
            edges.extend((value as f32).to_le_bytes());
        }
        let read = read_edges(&text(&edges)).expect("edges");
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].normal, [6.0, 7.0, 8.0]);
        assert_eq!(read[0].length, 9.0);
    }

    #[test]
    fn empty_and_broken_texts_are_told_apart() {
        assert_eq!(read_volume("\0"), Ok(Volume::default()));
        assert_eq!(read_edges(""), Ok(Vec::new()));
        assert!(read_volume("zz").is_err());
        assert!(read_volume("1f8b").is_err());
        // A triangle that names a vertex the volume does not have.
        assert!(read_volume(&text(&[1, 0, 0, 1, 0, 5, 0])).is_err());
        assert!(read_edges(&text(&[1, 0, 0, 0, 9, 0, 0, 0])).is_err());
    }
}
