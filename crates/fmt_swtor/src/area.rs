//! Areas and rooms: `/resources/world/areas/<area id>/area.dat` and one
//! `<room>.dat` beside it per room. Worked out from the Jedi Knight ship's
//! files in the 32-bit client (with STE2's reading of room files as a
//! guide, described in our own words): every room's instance list parses
//! to exactly where its next section starts, every instance's properties
//! to exactly its stated length (529 of 529), and every interior instance
//! places an asset the area lists (481 of 481).
//!
//! Both files start with a signature, as strings are stored here: a u32
//! byte length (counting a trailing zero), then the bytes.
//!
//! **area.dat**: `AREA_DAT_BINARY_FORMAT_`, then nine u32 section offsets:
//! 0, the rooms (a count, then names); 1, the assets (a count, then per
//! asset a u64 id and a path such as `\art\static\area\...\x.gr2`); 2,
//! named paths, including the arrival points (a count, then per path a u64
//! id, name and FQN strings, a colour, two flags and its points); 3,
//! per-room settings as text; 4 to 7, empty in this area; 8, the area's id
//! and name.
//!
//! A path point is 16 bytes (a u64 id at +8 and eight unused bytes), then
//! position and rotation as six f32s, then a length-prefixed data string.
//! Rotations are radians; an arrival path's first point is where the game
//! puts a player entering the area.
//!
//! **room .dat**: `ROOM_DAT_BINARY_FORMAT_`, then u32 offsets (the
//! instance list first, then the next section). The instance list is a
//! count, then per instance:
//!
//! ```text
//! u32 0xABCD1234 | u8 | u64 instance id | u64 asset id | u8 | i32 property count
//! u32 length of what follows (one byte, then the properties)
//! ```
//!
//! A property is a type byte, a u32 property id and a value:
//!
//! | type | value |
//! |---|---|
//! | 0 | boolean, 1 byte |
//! | 1 | integer, 4 bytes |
//! | 3 | a group: u32 count of the properties that follow belonging to it (they are also counted in the instance's own count) |
//! | 4 | 4 bytes |
//! | 5 | 8 bytes |
//! | 6 | three floats |
//! | 7 | four floats |
//! | 8 | string: u32 byte length, UTF-16 |
//!
//! Positions are in the same units as models (`.gr2`), 10 m each: in the
//! ship, each room's shell model is placed at the origin, and nearly all of
//! the room's other placements fall inside the shell's bounds at that scale
//! (cargo 54 of 55, cockpit 49 of 53, commons 88 of 92, lounge 88 of 89,
//! medbay 16 of 17) and none at ten times it.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Short {
        at: usize,
    },
    Signature(String),
    Marker {
        at: usize,
    },
    PropertyType {
        kind: u8,
        at: usize,
    },
    Length {
        instance: u64,
        expected: usize,
        used: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

struct R<'a> {
    b: &'a [u8],
}

impl R<'_> {
    fn get(&self, at: usize, n: usize) -> Result<&[u8], Error> {
        self.b.get(at..at + n).ok_or(Error::Short { at })
    }
    fn u32(&self, at: usize) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.get(at, 4)?.try_into().unwrap()))
    }
    fn u64(&self, at: usize) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.get(at, 8)?.try_into().unwrap()))
    }
    fn f32(&self, at: usize) -> Result<f32, Error> {
        Ok(f32::from_le_bytes(self.get(at, 4)?.try_into().unwrap()))
    }
    /// A length-prefixed string; returns it and the offset after it.
    fn string(&self, at: usize) -> Result<(String, usize), Error> {
        let n = self.u32(at)? as usize;
        let bytes = self.get(at + 4, n)?;
        let s = String::from_utf8_lossy(bytes)
            .trim_end_matches('\0')
            .to_string();
        Ok((s, at + 4 + n))
    }
}

pub const AREA_SIGNATURE: &str = "AREA_DAT_BINARY_FORMAT_";
pub const ROOM_SIGNATURE: &str = "ROOM_DAT_BINARY_FORMAT_";
pub const INSTANCE_MARKER: u32 = 0xABCD_1234;

/// Property ids with known meanings.
pub const POSITION: u32 = 0x4f77_e269;
pub const SCALE: u32 = 0xb181_622a;
pub const ROTATION: u32 = 0x8c64_af1e;
pub const PARENT: u32 = 0x4086_5e7f;

#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub rooms: Vec<String>,
    /// (asset id, path)
    pub assets: Vec<(u64, String)>,
    pub paths: Vec<Path>,
    pub name: String,
    pub id: u64,
}

impl Area {
    pub fn asset(&self, id: u64) -> Option<&str> {
        self.assets
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, p)| p.as_str())
    }

    /// The path the game uses to put a player into the area. An exact
    /// `arrival` wins; otherwise the first named arrival path (the class
    /// ships name one per class, for example `Arrival_Jedi_Knight`).
    pub fn arrival(&self) -> Option<&Path> {
        let arrivals = self
            .paths
            .iter()
            .filter(|p| !p.points.is_empty() && is_arrival_name(&p.name));
        arrivals
            .clone()
            .find(|p| p.name.eq_ignore_ascii_case("arrival"))
            .or_else(|| arrivals.into_iter().next())
    }
}

fn is_arrival_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "arrival" || name.starts_with("arrival_")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub id: u64,
    pub name: String,
    pub fqn: String,
    pub color: [f32; 4],
    pub circular: bool,
    pub smooth: bool,
    pub points: Vec<PathPoint>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PathPoint {
    pub id: u64,
    pub position: [f32; 3],
    /// (pitch, yaw, roll) in radians.
    pub rotation: [f32; 3],
}

pub fn read_area(file: &[u8]) -> Result<Area, Error> {
    let r = R { b: file };
    let (sig, at) = r.string(0)?;
    if sig != AREA_SIGNATURE {
        return Err(Error::Signature(sig));
    }
    let offs: Vec<usize> = (0..9)
        .map(|k| r.u32(at + k * 4).map(|v| v as usize))
        .collect::<Result<_, _>>()?;
    let mut i = offs[0];
    let n = r.u32(i)? as usize;
    i += 4;
    let mut rooms = Vec::with_capacity(n);
    for _ in 0..n {
        let (s, next) = r.string(i)?;
        rooms.push(s);
        i = next;
    }
    let mut i = offs[1];
    let n = r.u32(i)? as usize;
    i += 4;
    let mut assets = Vec::with_capacity(n);
    for _ in 0..n {
        let id = r.u64(i)?;
        let (path, next) = r.string(i + 8)?;
        assets.push((id, path));
        i = next;
    }
    let paths = read_paths(&r, offs[2], offs[3])?;
    let id = r.u64(offs[8])?;
    let (name, _) = r.string(offs[8] + 8)?;
    Ok(Area {
        rooms,
        assets,
        paths,
        name,
        id,
    })
}

/// Section 2: a count, then paths. The next section's offset ends the table.
fn read_paths(r: &R, start: usize, end: usize) -> Result<Vec<Path>, Error> {
    if start >= end {
        return Ok(vec![]);
    }
    let n = r.u32(start)? as usize;
    let mut i = start + 4;
    let mut paths = Vec::with_capacity(n.min(r.b.len() / 40));
    for _ in 0..n {
        if i + 8 > end {
            return Err(Error::Short { at: i });
        }
        let id = r.u64(i)?;
        i += 8;
        let (name, next) = r.string(i)?;
        i = next;
        let (fqn, next) = r.string(i)?;
        i = next;
        let color = [r.f32(i)?, r.f32(i + 4)?, r.f32(i + 8)?, r.f32(i + 12)?];
        i += 16;
        let circular = r.get(i, 1)?[0] != 0;
        let smooth = r.get(i + 1, 1)?[0] != 0;
        i += 2;
        let count = r.u32(i)? as usize;
        i += 4;
        let mut points = Vec::with_capacity(count.min((end.saturating_sub(i)) / 44));
        for _ in 0..count {
            let point_id = r.u64(i + 8)?;
            i += 16;
            let position = [r.f32(i)?, r.f32(i + 4)?, r.f32(i + 8)?];
            let rotation = [r.f32(i + 12)?, r.f32(i + 16)?, r.f32(i + 20)?];
            i += 24;
            let len = r.u32(i)? as usize;
            i += 4;
            r.get(i, len)?;
            i += len;
            if i > end {
                return Err(Error::Short { at: i });
            }
            points.push(PathPoint {
                id: point_id,
                position,
                rotation,
            });
        }
        paths.push(Path {
            id,
            name,
            fqn,
            color,
            circular,
            smooth,
            points,
        });
    }
    Ok(paths)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Prop {
    Bool(bool),
    Int(i32),
    Group(u32),
    Word([u8; 4]),
    Long(u64),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Str(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    pub id: u64,
    /// One of the area's assets (`Area::asset`).
    pub asset: u64,
    /// In file order: (property id, value).
    pub props: Vec<(u32, Prop)>,
}

impl Instance {
    fn vec3(&self, id: u32) -> Option<[f32; 3]> {
        self.props.iter().find_map(|(p, v)| match v {
            Prop::Vec3(x) if *p == id => Some(*x),
            _ => None,
        })
    }
    pub fn position(&self) -> Option<[f32; 3]> {
        self.vec3(POSITION)
    }
    pub fn scale(&self) -> Option<[f32; 3]> {
        self.vec3(SCALE)
    }
    /// Three angles [verify: units and order].
    pub fn rotation(&self) -> Option<[f32; 3]> {
        self.vec3(ROTATION)
    }
    /// The instance this one is placed relative to, if any.
    pub fn parent(&self) -> Option<u64> {
        self.props.iter().find_map(|(p, v)| match v {
            Prop::Long(id) if *p == PARENT => Some(*id),
            _ => None,
        })
    }
}

pub fn read_room(file: &[u8]) -> Result<Vec<Instance>, Error> {
    let r = R { b: file };
    let (sig, at) = r.string(0)?;
    if sig != ROOM_SIGNATURE {
        return Err(Error::Signature(sig));
    }
    let mut i = r.u32(at)? as usize;
    let count = r.u32(i)? as usize;
    i += 4;
    let mut out = Vec::with_capacity(count.min(file.len() / 30));
    for _ in 0..count {
        if r.u32(i)? != INSTANCE_MARKER {
            return Err(Error::Marker { at: i });
        }
        let id = r.u64(i + 5)?;
        let asset = r.u64(i + 13)?;
        let n = r.u32(i + 22)? as usize;
        let len = r.u32(i + 26)? as usize;
        let start = i + 30;
        r.get(start, len)?;
        let mut p = start + 1;
        let mut props = Vec::with_capacity(n);
        for _ in 0..n {
            let kind = *r.get(p, 1)?.first().unwrap();
            let pid = r.u32(p + 1)?;
            p += 5;
            let (value, size) = match kind {
                0 => (Prop::Bool(r.get(p, 1)?[0] != 0), 1),
                1 => (Prop::Int(r.u32(p)? as i32), 4),
                3 => (Prop::Group(r.u32(p)?), 4),
                4 => (Prop::Word(r.get(p, 4)?.try_into().unwrap()), 4),
                5 => (Prop::Long(r.u64(p)?), 8),
                6 => (Prop::Vec3([r.f32(p)?, r.f32(p + 4)?, r.f32(p + 8)?]), 12),
                7 => (
                    Prop::Vec4([r.f32(p)?, r.f32(p + 4)?, r.f32(p + 8)?, r.f32(p + 12)?]),
                    16,
                ),
                8 => {
                    let l = r.u32(p)? as usize;
                    let raw = r.get(p + 4, l)?;
                    let units: Vec<u16> = raw
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    let s = String::from_utf16_lossy(&units)
                        .trim_end_matches('\0')
                        .to_string();
                    (Prop::Str(s), 4 + l)
                }
                other => {
                    return Err(Error::PropertyType {
                        kind: other,
                        at: p - 5,
                    });
                }
            };
            props.push((pid, value));
            p += size;
        }
        if p != start + len {
            return Err(Error::Length {
                instance: id,
                expected: len,
                used: p - start,
            });
        }
        out.push(Instance { id, asset, props });
        i = start + len;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn string(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u32 + 1).to_le_bytes());
        out.extend(s.as_bytes());
        out.push(0);
    }

    fn path(out: &mut Vec<u8>, id: u64, name: &str, position: [f32; 3]) {
        out.extend(id.to_le_bytes());
        string(out, name);
        string(out, "pth.test");
        for c in [1.0f32, 0.5, 0.25, 1.0] {
            out.extend(c.to_le_bytes());
        }
        out.extend([1, 0]);
        out.extend(1u32.to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend(99u64.to_le_bytes());
        for v in position.into_iter().chain([0.0, 0.75, 0.0]) {
            out.extend(v.to_le_bytes());
        }
        string(out, "");
    }

    fn area_file() -> Vec<u8> {
        let mut f = vec![];
        string(&mut f, AREA_SIGNATURE);
        let offs_at = f.len();
        f.extend([0u8; 36]);
        let mut offs = [0u32; 9];
        offs[0] = f.len() as u32;
        f.extend(2u32.to_le_bytes());
        string(&mut f, "room_a");
        string(&mut f, "room_b");
        offs[1] = f.len() as u32;
        f.extend(1u32.to_le_bytes());
        f.extend(77u64.to_le_bytes());
        string(&mut f, "\\art\\static\\area\\test\\crate.gr2");
        offs[2] = f.len() as u32;
        f.extend(2u32.to_le_bytes());
        path(&mut f, 1, "Arrival_Test", [12.0, 1.5, -3.0]);
        path(&mut f, 2, "patrol", [0.0, 0.0, 0.0]);
        offs[3] = f.len() as u32;
        f.extend(0u32.to_le_bytes());
        for o in offs.iter_mut().take(8).skip(4) {
            *o = f.len() as u32;
        }
        offs[8] = f.len() as u32;
        f.extend(5u64.to_le_bytes());
        string(&mut f, "test_area");
        for (k, o) in offs.iter().enumerate() {
            f[offs_at + k * 4..offs_at + k * 4 + 4].copy_from_slice(&o.to_le_bytes());
        }
        f
    }

    fn room_file() -> Vec<u8> {
        let mut f = vec![];
        string(&mut f, ROOM_SIGNATURE);
        let at = f.len();
        f.extend([0u8; 8]);
        let list = f.len() as u32;
        f.extend(1u32.to_le_bytes());
        f.extend(INSTANCE_MARKER.to_le_bytes());
        f.push(0);
        f.extend(9u64.to_le_bytes());
        f.extend(77u64.to_le_bytes());
        f.push(0);
        let mut props = vec![0u8];
        let mut put = |kind: u8, id: u32, value: &[u8]| {
            props.push(kind);
            props.extend(id.to_le_bytes());
            props.extend(value);
        };
        let v3 =
            |a: f32, b: f32, c: f32| [a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes()].concat();
        put(6, POSITION, &v3(1.0, 2.0, 3.0));
        put(6, SCALE, &v3(1.0, 1.0, 1.0));
        put(3, 0x1234, &1u32.to_le_bytes());
        put(0, 0x5678, &[1]);
        let text: Vec<u8> = "hi\0"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        put(
            8,
            0x9abc,
            &[(text.len() as u32).to_le_bytes().to_vec(), text].concat(),
        );
        f.extend(5i32.to_le_bytes());
        f.extend((props.len() as u32).to_le_bytes());
        f.extend(&props);
        let next = f.len() as u32;
        f[at..at + 4].copy_from_slice(&list.to_le_bytes());
        f[at + 4..at + 8].copy_from_slice(&next.to_le_bytes());
        f
    }

    #[test]
    fn reads_an_area() {
        let a = read_area(&area_file()).unwrap();
        assert_eq!(a.rooms, ["room_a", "room_b"]);
        assert_eq!(a.asset(77), Some("\\art\\static\\area\\test\\crate.gr2"));
        assert_eq!((a.id, a.name.as_str()), (5, "test_area"));
        assert_eq!(a.paths.len(), 2);
        let arrival = a.arrival().expect("arrival path");
        assert_eq!(arrival.name, "Arrival_Test");
        assert_eq!(arrival.points[0].position, [12.0, 1.5, -3.0]);
        assert_eq!(arrival.points[0].rotation, [0.0, 0.75, 0.0]);
    }

    #[test]
    fn exact_arrival_wins_over_a_class_arrival() {
        let path = |name: &str| Path {
            id: 1,
            name: name.into(),
            fqn: String::new(),
            color: [1.0; 4],
            circular: false,
            smooth: false,
            points: vec![PathPoint {
                id: 1,
                position: [0.0; 3],
                rotation: [0.0; 3],
            }],
        };
        let a = Area {
            rooms: vec![],
            assets: vec![],
            paths: vec![path("Arrival_Jedi_Knight"), path("arrival")],
            name: "test".into(),
            id: 1,
        };
        assert_eq!(a.arrival().unwrap().name, "arrival");
    }

    #[test]
    fn reads_a_room() {
        let inst = read_room(&room_file()).unwrap();
        assert_eq!(inst.len(), 1);
        let i = &inst[0];
        assert_eq!((i.id, i.asset), (9, 77));
        assert_eq!(i.position(), Some([1.0, 2.0, 3.0]));
        assert_eq!(i.scale(), Some([1.0, 1.0, 1.0]));
        assert!(i.props.contains(&(0x9abc, Prop::Str("hi".into()))));
        assert!(i.props.contains(&(0x1234, Prop::Group(1))));
    }

    #[test]
    fn rejects_damage() {
        let mut f = room_file();
        let n = f.len();
        f.truncate(n - 3);
        assert!(read_room(&f).is_err());
        assert!(matches!(read_area(&room_file()), Err(Error::Signature(_))));
    }
}
