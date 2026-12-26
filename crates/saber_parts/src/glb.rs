//! Reads the one-mesh binary glTF files `scripts/convert-saber-part.py`
//! writes: Y up, in metres, the lower joint at the origin. This is not a
//! general glTF reader. Parts come from addons, so every offset is checked.

use serde_json::Value;

use crate::Kind;

/// The largest file read. A converted part is about 1 MB.
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
/// The largest texture side read.
const MAX_SIDE: u32 = 4096;

/// An uncompressed RGBA picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Picture {
    /// A small picture of one colour.
    pub fn plain(rgba: [u8; 4]) -> Picture {
        Picture {
            width: 4,
            height: 4,
            rgba: rgba.repeat(16),
        }
    }

    pub fn from_png(bytes: &[u8]) -> Result<Picture, String> {
        let mut reader =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        reader.limits(limits);
        let decoded = reader.decode().map_err(|e| format!("texture: {e}"))?;
        let rgba = decoded.to_rgba8();
        Ok(Picture {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        })
    }
}

/// What a part's file says about it, without its mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Header {
    pub kind: Kind,
    /// The height at which the next part goes, in metres.
    pub length: f32,
}

/// A part's mesh and textures.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub header: Header,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// Colour, in display (sRGB) values.
    pub base: Picture,
    /// Roughness in green and metalness in blue.
    pub rough_metal: Picture,
    pub normal: Option<Picture>,
}

struct Chunks<'a> {
    json: Value,
    bin: &'a [u8],
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

fn chunks(bytes: &[u8]) -> Result<Chunks<'_>, String> {
    if bytes.get(..4) != Some(b"glTF") || u32_at(bytes, 4) != Some(2) {
        return Err("not a binary glTF 2 file".into());
    }
    let mut json = None;
    let mut bin: &[u8] = &[];
    let mut at = 12;
    while let (Some(len), Some(tag)) = (u32_at(bytes, at), bytes.get(at + 4..at + 8)) {
        let start = at + 8;
        let body = start
            .checked_add(len as usize)
            .and_then(|end| bytes.get(start..end))
            .ok_or("the file is cut short")?;
        match tag {
            b"JSON" => json = Some(body),
            b"BIN\0" => bin = body,
            _ => {}
        }
        at = start + body.len();
    }
    let json = serde_json::from_slice(json.ok_or("no JSON chunk")?).map_err(|e| e.to_string())?;
    Ok(Chunks { json, bin })
}

fn header_of(json: &Value) -> Result<Header, String> {
    let extras = &json["nodes"][0]["extras"];
    let kind = extras["saber_kind"].as_str().unwrap_or_default();
    let kind = Kind::from_name(kind).ok_or_else(|| format!("unknown saber_kind {kind:?}"))?;
    let length = extras["saber_length"].as_f64().unwrap_or(0.0) as f32;
    if !(0.001..=1.0).contains(&length) {
        return Err(format!("saber_length {length} is not between 0.001 and 1"));
    }
    Ok(Header { kind, length })
}

impl Chunks<'_> {
    fn view(&self, view: &Value) -> Result<&[u8], String> {
        let view = &self.json["bufferViews"][index(view)?];
        if !view["byteStride"].is_null() {
            return Err("interleaved vertices are not supported".into());
        }
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = view["byteLength"].as_u64().ok_or("a view has no length")? as usize;
        start
            .checked_add(len)
            .and_then(|end| self.bin.get(start..end))
            .ok_or_else(|| "a view is outside the file".into())
    }

    /// An accessor's component type and its bytes, `width` numbers an entry.
    fn accessor(
        &self,
        accessor: &Value,
        shape: &str,
        width: usize,
    ) -> Result<(u64, &[u8]), String> {
        let accessor = &self.json["accessors"][index(accessor)?];
        if accessor["type"].as_str() != Some(shape) {
            return Err(format!("expected {shape} data"));
        }
        let kind = accessor["componentType"].as_u64().unwrap_or(0);
        let size = match kind {
            5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(format!("component type {kind} is not supported")),
        };
        let count = accessor["count"].as_u64().unwrap_or(0) as usize;
        let start = accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
        let bytes = count
            .checked_mul(width * size)
            .and_then(|len| start.checked_add(len))
            .and_then(|end| self.view(&accessor["bufferView"]).ok()?.get(start..end))
            .ok_or("an accessor is outside its view")?;
        Ok((kind, bytes))
    }

    fn floats<const N: usize>(&self, at: &Value, shape: &str) -> Result<Vec<[f32; N]>, String> {
        let (kind, bytes) = self.accessor(at, shape, N)?;
        if kind != 5126 {
            return Err("vertices must be floats".into());
        }
        let out: Vec<[f32; N]> = bytes
            .chunks_exact(4 * N)
            .map(|v| {
                std::array::from_fn(|i| f32::from_le_bytes(std::array::from_fn(|b| v[4 * i + b])))
            })
            .collect();
        if out.iter().flatten().any(|v| !v.is_finite()) {
            return Err("a vertex is not a number".into());
        }
        Ok(out)
    }

    fn texture(&self, texture: &Value) -> Result<Option<Picture>, String> {
        if texture.is_null() {
            return Ok(None);
        }
        let image = &self.json["textures"][index(&texture["index"])?]["source"];
        let image = &self.json["images"][index(image)?];
        Picture::from_png(self.view(&image["bufferView"])?).map(Some)
    }
}

fn index(value: &Value) -> Result<usize, String> {
    value
        .as_u64()
        .map(|v| v as usize)
        .ok_or_else(|| "a reference is missing".into())
}

/// Reads only what a part is and how long it is.
pub fn header(bytes: &[u8]) -> Result<Header, String> {
    header_of(&chunks(bytes)?.json)
}

pub fn read(bytes: &[u8]) -> Result<Model, String> {
    let file = chunks(bytes)?;
    let header = header_of(&file.json)?;
    let mesh = &file.json["meshes"][0]["primitives"][0];
    let positions = file.floats::<3>(&mesh["attributes"]["POSITION"], "VEC3")?;
    let normals = file.floats::<3>(&mesh["attributes"]["NORMAL"], "VEC3")?;
    let uvs = file.floats::<2>(&mesh["attributes"]["TEXCOORD_0"], "VEC2")?;
    if normals.len() != positions.len() || uvs.len() != positions.len() {
        return Err("the vertex lists differ in length".into());
    }
    let (kind, bytes) = file.accessor(&mesh["indices"], "SCALAR", 1)?;
    let indices: Vec<u32> = match kind {
        5123 => bytes
            .chunks_exact(2)
            .map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])))
            .collect(),
        5125 => bytes
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect(),
        _ => return Err("the triangle list must be whole numbers".into()),
    };
    if indices.is_empty() || !indices.len().is_multiple_of(3) {
        return Err("the triangle list is not made of triangles".into());
    }
    if indices.iter().any(|&i| i as usize >= positions.len()) {
        return Err("a triangle uses a vertex that is not there".into());
    }
    let material = &file.json["materials"][0];
    let surface = &material["pbrMetallicRoughness"];
    Ok(Model {
        header,
        positions,
        normals,
        uvs,
        indices,
        base: file
            .texture(&surface["baseColorTexture"])?
            .unwrap_or_else(|| Picture::plain([150, 150, 150, 255])),
        rough_metal: file
            .texture(&surface["metallicRoughnessTexture"])?
            .unwrap_or_else(|| Picture::plain([0, 107, 255, 255])),
        normal: file.texture(&material["normalTexture"])?,
    })
}

/// A one-triangle part, in the layout the converter writes: for tests, as
/// OpenHero ships no parts.
#[doc(hidden)]
pub fn sample(kind: &str, length: f32) -> Vec<u8> {
    let mut bin = Vec::new();
    for v in [[0.0f32, 0.0, 0.02], [0.02, 0.0, 0.0], [0.0, length, 0.02]] {
        v.iter().for_each(|f| bin.extend(f.to_le_bytes()));
    }
    for _ in 0..3 {
        [0.0f32, 0.0, 1.0]
            .iter()
            .for_each(|f| bin.extend(f.to_le_bytes()));
    }
    for v in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
        v.iter().for_each(|f| bin.extend(f.to_le_bytes()));
    }
    [0u16, 1, 2, 0]
        .iter()
        .for_each(|i| bin.extend(i.to_le_bytes()));
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},
        "nodes":[{{"extras":{{"saber_kind":"{kind}","saber_length":{length}}},"mesh":0}}],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2}},"indices":3}}]}}],
        "accessors":[
          {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
          {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}},
          {{"bufferView":2,"componentType":5126,"count":3,"type":"VEC2"}},
          {{"bufferView":3,"componentType":5123,"count":3,"type":"SCALAR"}}],
        "bufferViews":[
          {{"buffer":0,"byteLength":36,"byteOffset":0}},
          {{"buffer":0,"byteLength":36,"byteOffset":36}},
          {{"buffer":0,"byteLength":24,"byteOffset":72}},
          {{"buffer":0,"byteLength":6,"byteOffset":96}}]}}"#
    );
    let mut json = json.into_bytes();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    for (tag, body) in [(b"JSON", &json), (b"BIN\0", &bin)] {
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(tag);
        out.extend(body);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_converted_part_is_read() {
        let model = read(&sample("shroud", 0.127)).unwrap();
        assert_eq!(model.header.kind, Kind::Shroud);
        assert_eq!(model.header.length, 0.127);
        assert_eq!(model.positions[2], [0.0, 0.127, 0.02]);
        assert_eq!(model.indices, [0, 1, 2]);
        assert!(model.normal.is_none());
    }

    #[test]
    fn a_broken_file_is_refused_and_never_panics() {
        let whole = sample("emitter", 0.1);
        for cut in 0..whole.len() {
            assert!(read(&whole[..cut]).is_err(), "cut at {cut}");
        }
        // Every byte of the JSON changed in turn: an answer, not a panic.
        for at in 0..whole.len() {
            for to in [b'9', b'-', 0xff] {
                let mut bad = whole.clone();
                bad[at] = to;
                let _ = read(&bad);
            }
        }
        assert!(read(&sample("blade", 0.1)).is_err());
        assert!(read(&sample("shroud", 40.0)).is_err());
    }
}
