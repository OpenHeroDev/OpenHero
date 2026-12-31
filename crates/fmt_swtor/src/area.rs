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
//! | 9 | blob: u32 byte length, then a compressed stream (zlib or zstd); a terrain tile's heightmap is one ([`crate::hms`]) |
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
    /// A section number outside the nine `area.dat` holds.
    Section {
        index: usize,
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
/// The idle package a placed spawner gives its NPC.
pub const IDLE: u32 = 0x8ea2_a60b;
/// A cover point's kind: a group of 1 for automatic, 2 for
/// manual and 3 for an exclusion.
pub const COVER_TYPE: u32 = 0x9b6d_63d9;
/// A point on a cover point's edge, in the instance's own frame.
pub const COVER_EDGE_POINT: u32 = 0x5395_3cd4;
/// The full width of a cover point's edge.
pub const COVER_EDGE_LENGTH: u32 = 0xb3d0_64c2;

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

    /// Indexes all assets by id for constant-time lookup across large rooms.
    pub fn asset_map(&self) -> std::collections::HashMap<u64, &str> {
        let mut map = std::collections::HashMap::with_capacity(self.assets.len());
        for (id, path) in &self.assets {
            map.entry(*id).or_insert(path.as_str());
        }
        map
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

    /// The arrival path for a specific player class, such as
    /// `Arrival_Jedi_Knight` or `Arrival_Bounty_Hunter`, falling back to
    /// [`Area::arrival`] when the area has no class-specific arrival path.
    pub fn arrival_for_class(&self, class: &str) -> Option<&Path> {
        let aliases = class_arrival_aliases(class);
        if !aliases.is_empty() {
            let found = self.paths.iter().find(|p| {
                if p.points.is_empty() {
                    return false;
                }
                let lower = p.name.to_ascii_lowercase();
                let Some(suffix) = lower.strip_prefix("arrival_") else {
                    return false;
                };
                aliases
                    .iter()
                    .any(|alias| suffix == *alias || suffix.starts_with(&format!("{alias}_")))
            });
            if found.is_some() {
                return found;
            }
        }
        self.arrival()
    }
}

fn is_arrival_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "arrival" || name.starts_with("arrival_")
}

fn class_arrival_aliases(class: &str) -> Vec<String> {
    let normalized = class.trim().to_ascii_lowercase().replace(' ', "_");
    if normalized.is_empty() {
        return Vec::new();
    }
    let mut out = vec![normalized.clone()];
    match normalized.as_str() {
        "jedi_consular" => out.push("jedi_wizard".into()),
        "jedi_wizard" => out.push("jedi_consular".into()),
        "sith_inquisitor" => out.push("sith_sorcerer".into()),
        "sith_sorcerer" => out.push("sith_inquisitor".into()),
        "agent" => {
            out.push("imperial_agent".into());
            out.push("spy".into());
        }
        "spy" => {
            out.push("agent".into());
            out.push("imperial_agent".into());
        }
        _ => {}
    }
    out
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
    /// Key-value semicolon string (e.g. `WaypointTemplateId=1;holdtime=3;`).
    pub properties: String,
}

impl PathPoint {
    /// Looks up a `key=value;` entry from [`Self::properties`], matching `key` case-insensitively.
    pub fn property(&self, key: &str) -> Option<&str> {
        for part in self.properties.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.trim());
            }
        }
        None
    }

    /// Returns `WaypointTemplateId` when present, which indexes into `pthPathPointsList`.
    pub fn waypoint_template_id(&self) -> Option<i64> {
        self.property("WaypointTemplateId")?.parse().ok()
    }

    /// Returns `holdtime` in seconds when present.
    pub fn hold_time_secs(&self) -> Option<f32> {
        self.property("holdtime")?.parse().ok()
    }

    /// Returns `speed` when present.
    pub fn speed(&self) -> Option<f32> {
        self.property("speed")?.parse().ok()
    }
}

/// Section `index` of an `area.dat`, as stored: the nine offsets after the
/// signature, with each section running to the next one's offset (the last,
/// the area's id and name, to the end of the file). A section whose layout
/// is not worked out yet is still reachable this way, so it can be looked
/// at before its reader exists. Section 3, the per-room settings, reads as a
/// name and a blob per room; `swtor_world::lighting` reads the light rig out
/// of those blobs.
pub fn section(file: &[u8], index: usize) -> Result<&[u8], Error> {
    if index >= 9 {
        return Err(Error::Section { index });
    }
    let r = R { b: file };
    let (sig, at) = r.string(0)?;
    if sig != AREA_SIGNATURE {
        return Err(Error::Signature(sig));
    }
    let start = r.u32(at + index * 4)? as usize;
    let end = if index == 8 {
        file.len()
    } else {
        r.u32(at + (index + 1) * 4)? as usize
    };
    if start > end || end > file.len() {
        return Err(Error::Short { at: start });
    }
    Ok(&file[start..end])
}

/// An area's terrain material palette: `area.dat` section 4, which the Jedi
/// Knight's ship (no terrain) leaves empty. A terrain tile's layer table
/// ([`crate::hms::Field::layers`]) holds these ids; each name is a material
/// at `/resources/art/shaders/materials/<name>.mat`.
///
/// ```text
/// u32 count, then per entry: u32 id | u32 (0 in every entry seen) |
///                            u32 byte length | name, NUL-terminated
/// ```
///
/// Assault on Tython lists 29 (`ter_tyt_grass_01` is id 1,
/// `ter_tyt_rock_02` 6, `ter_tyt_rock_03` 7, ...), overworld Tython 31.
pub fn terrain_palette(file: &[u8]) -> Result<Vec<(u32, String)>, Error> {
    let s = section(file, 4)?;
    let r = R { b: s };
    if s.len() < 4 {
        return Ok(vec![]);
    }
    let count = r.u32(0)? as usize;
    let mut out = Vec::with_capacity(count.min(1024));
    let mut at = 4;
    for _ in 0..count {
        let id = r.u32(at)?;
        let len = r.u32(at + 8)? as usize;
        at += 12;
        let bytes = s.get(at..at + len).ok_or(Error::Short { at })?;
        let name = bytes.split(|b| *b == 0).next().unwrap_or(&[]);
        out.push((id, String::from_utf8_lossy(name).into_owned()));
        at += len;
    }
    Ok(out)
}

/// An area's environment blends (`area.dat` section 7): the second surface
/// layers an `UberEnvBlend` material lays over itself, by id. A room's
/// settings name one by its id (`envmaterial_index`), and a placed instance
/// can name another.
///
/// ```text
/// u32 count, then per entry: u32 id | u32 byte length | name, NUL-terminated
/// ```
///
/// More settings follow the list (the area's name, the sky's turn and the
/// skydome's id); they are not read here. Layout as Jedipedia's world viewer
/// reads it.
pub fn environment_blends(file: &[u8]) -> Result<Vec<(u32, String)>, Error> {
    let s = section(file, 7)?;
    let r = R { b: s };
    if s.len() < 4 {
        return Ok(vec![]);
    }
    let count = r.u32(0)? as usize;
    let mut out = Vec::with_capacity(count.min(1024));
    let mut at = 4;
    for _ in 0..count {
        let id = r.u32(at)?;
        let len = r.u32(at + 4)? as usize;
        at += 8;
        let bytes = s.get(at..at + len).ok_or(Error::Short { at })?;
        let name = bytes.split(|b| *b == 0).next().unwrap_or(&[]);
        let name = String::from_utf8_lossy(name).trim().to_string();
        if !name.is_empty() {
            out.push((id, name));
        }
        at += len;
    }
    Ok(out)
}

/// An area's own name (`tython_blockout`, `story_flashpoint_tython`), from
/// the section the header's last offset (0x3c) points at: the area's
/// object id, then a u32 length and the name.
pub fn internal_name(file: &[u8]) -> Option<String> {
    let at = u32::from_le_bytes(file.get(0x3c..0x40)?.try_into().ok()?) as usize;
    let len = u32::from_le_bytes(file.get(at + 8..at + 12)?.try_into().ok()?) as usize;
    let bytes = file.get(at + 12..at + 12 + len.min(256))?;
    let name = bytes.split(|b| *b == 0).next()?;
    (!name.is_empty()).then(|| String::from_utf8_lossy(name).into_owned())
}

/// An area's detail assets (`area.dat` section 5, `dydtex`): per id, a
/// billboard's material name (grass and flower sprites, low ids) or a
/// model path (scattered rocks and shrubs, ids 32 on). The ids are the
/// ones a terrain tile's detail paint names (`hms::Field::detail`).
///
/// ```text
/// u32 count, then per entry: u32 id | u32 byte length | name, NUL-terminated
/// ```
///
/// Layout as Jedipedia's `readAreaDat.mjs` gives it (via SWTOR IO Tools).
pub fn detail_assets(file: &[u8]) -> Result<Vec<(u32, String)>, Error> {
    let s = section(file, 5)?;
    let r = R { b: s };
    if s.len() < 4 {
        return Ok(vec![]);
    }
    let count = r.u32(0)? as usize;
    let mut out = Vec::with_capacity(count.min(1024));
    let mut at = 4;
    for _ in 0..count {
        let id = r.u32(at)?;
        let len = r.u32(at + 4)? as usize;
        at += 8;
        let bytes = s.get(at..at + len).ok_or(Error::Short { at })?;
        let name = bytes.split(|b| *b == 0).next().unwrap_or(&[]);
        out.push((id, String::from_utf8_lossy(name).into_owned()));
        at += len;
    }
    Ok(out)
}

/// One detail channel's placement settings (`area.dat` section 6,
/// `dydchannel`, a type-0 record): fifteen u32 values. Their meanings
/// (from Jedipedia's reference viewer, as SWTOR IO Tools decodes them):
/// 0 sprite-sheet layout (billboards: 0 whole, 1 two by two, 2 two
/// across), 1 density, 2 noise frequency (/25), 3-8 hue, saturation and
/// brightness with their variations (/100), 10 base scale, 11 how much thin
/// paint shrinks an instance (/100), 12 scale variation (/100), 13 wind,
/// 14 a mesh's rotation mode. The order of 11 and 12 is the game's own use
/// of them, which is the other way round in that viewer.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailChannel {
    pub id: u32,
    pub values: [u32; 15],
}

/// The type-0 records of an area's `dydchannel` section. Type 2 (one i32)
/// and type 3 (a mesh reference) records are stepped over.
///
/// ```text
/// u32 count, then per record: u32 type | u32 id | type 0: 15 x u32
///                                                | type 2: i32
///                                                | type 3: u32 len, name, 7 x f32,
///                                                    u32 n, n x (u32, f32, u32 len,
///                                                    name, 35 bytes)
/// ```
pub fn detail_channels(file: &[u8]) -> Result<Vec<DetailChannel>, Error> {
    let s = section(file, 6)?;
    let r = R { b: s };
    if s.len() < 4 {
        return Ok(vec![]);
    }
    let count = r.u32(0)? as usize;
    let mut out = Vec::new();
    let mut at = 4;
    for _ in 0..count {
        let kind = r.u32(at)?;
        let id = r.u32(at + 4)?;
        at += 8;
        match kind {
            0 => {
                let mut values = [0u32; 15];
                for (k, v) in values.iter_mut().enumerate() {
                    *v = r.u32(at + 4 * k)?;
                }
                at += 60;
                out.push(DetailChannel { id, values });
            }
            2 => at += 4,
            3 => {
                at += 4 + r.u32(at)? as usize;
                at += 28;
                let n = r.u32(at)? as usize;
                at += 4;
                for _ in 0..n {
                    at += 8;
                    at += 4 + r.u32(at)? as usize;
                    at += 0x23;
                }
            }
            // An unknown record's size is unknown: stop with what was read.
            _ => break,
        }
    }
    Ok(out)
}

/// The printable runs of `bytes`, each at least four characters long: how
/// a section whose layout is not worked out yet is read, one string at a
/// time; that is how a room's settings blob is found before its own reader
/// runs. Anything outside printable ASCII (a length prefix, a zero) ends a
/// run, so a section of text yields its strings and a binary section yields
/// whatever happens to look like text.
pub fn texts(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut run = String::new();
    let mut keep = |run: &mut String| {
        let trimmed = run.trim();
        if trimmed.len() >= 4 {
            out.push(trimmed.to_string());
        }
        run.clear();
    };
    for &byte in bytes {
        if byte == b'\t' || (0x20..0x7f).contains(&byte) {
            run.push(byte as char);
        } else {
            keep(&mut run);
        }
    }
    keep(&mut run);
    out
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
            let raw_props = r.get(i, len)?;
            i += len;
            if i > end {
                return Err(Error::Short { at: i });
            }
            let trimmed = raw_props.split(|b| *b == 0).next().unwrap_or(&[]);
            let properties = String::from_utf8_lossy(trimmed).into_owned();
            points.push(PathPoint {
                id: point_id,
                position,
                rotation,
                properties,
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
    /// A length-prefixed blob, kept as stored: its decompressed meaning is
    /// the reader's to decide (`crate::hms` for a terrain tile).
    Blob(Vec<u8>),
}

impl Prop {
    /// How the value is stored, named for a report.
    pub fn kind(&self) -> &'static str {
        match self {
            Prop::Bool(_) => "bool",
            Prop::Int(_) => "int",
            Prop::Group(_) => "group",
            Prop::Word(_) => "4 bytes",
            Prop::Long(_) => "long",
            Prop::Vec3(_) => "vec3",
            Prop::Vec4(_) => "vec4",
            Prop::Str(_) => "string",
            Prop::Blob(_) => "blob",
        }
    }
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
    /// The idle package name of a placed spawner, when it gives one.
    pub fn idle(&self) -> Option<&str> {
        self.props.iter().find_map(|(p, v)| match v {
            Prop::Str(name) if *p == IDLE && !name.trim().is_empty() => Some(name.trim()),
            _ => None,
        })
    }
    /// The bytes of blob property `id`, as stored (compressed).
    pub fn blob(&self, id: u32) -> Option<&[u8]> {
        self.props.iter().find_map(|(p, v)| match v {
            Prop::Blob(bytes) if *p == id => Some(bytes.as_slice()),
            _ => None,
        })
    }
}

/// Metadata stored in sections 1 and 2 of a `<room>.dat` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomMeta {
    /// Neighbour room names listed in section 1 (broad visibility list).
    pub visible_rooms: Vec<String>,
    /// Environment and lighting profile name from section 2, matching an entry
    /// in `area.dat` section 3 when non-empty.
    pub scheme: Option<String>,
}

fn read_utf16_string(r: &R, at: usize) -> Result<(String, usize), Error> {
    let len = r.u32(at)? as usize;
    let raw = r.get(at + 4, len)?;
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let text = String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_string();
    Ok((text, at + 4 + len))
}

/// Reads sections 1 (visible rooms) and 2 (environment / lighting scheme name)
/// from a `<room>.dat` file.
pub fn read_room_meta(file: &[u8]) -> Result<RoomMeta, Error> {
    let r = R { b: file };
    let (sig, at) = r.string(0)?;
    if sig != ROOM_SIGNATURE {
        return Err(Error::Signature(sig));
    }
    if at + 12 > file.len() {
        return Ok(RoomMeta::default());
    }
    let sec1 = r.u32(at + 4)? as usize;
    let sec2 = r.u32(at + 8)? as usize;
    let mut visible_rooms = Vec::new();
    if sec1 > 0 && sec1 + 4 <= file.len() {
        let end = if sec2 > sec1 && sec2 <= file.len() {
            sec2
        } else {
            file.len()
        };
        let count = r.u32(sec1)? as usize;
        let mut cur = sec1 + 4;
        if count <= (end.saturating_sub(cur)) / 4 {
            visible_rooms.reserve(count);
            for _ in 0..count {
                if cur + 4 > end {
                    break;
                }
                let Ok((name, next)) = read_utf16_string(&r, cur) else {
                    break;
                };
                if next > end {
                    break;
                }
                if !name.is_empty() {
                    visible_rooms.push(name);
                }
                cur = next;
            }
        }
    }
    let mut scheme = None;
    if sec2 > 0
        && sec2 + 4 <= file.len()
        && let Ok((text, _)) = read_utf16_string(&r, sec2)
    {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            scheme = Some(trimmed.to_string());
        }
    }
    Ok(RoomMeta {
        visible_rooms,
        scheme,
    })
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
                9 => {
                    let l = r.u32(p)? as usize;
                    (Prop::Blob(r.get(p + 4, l)?.to_vec()), 4 + l)
                }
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
        f.extend(b"ambient=0.5\0sun=up\0\x01\x02");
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
        let blob = b"tile bytes";
        put(
            9,
            0xa3ab26ae,
            &[(blob.len() as u32).to_le_bytes().to_vec(), blob.to_vec()].concat(),
        );
        f.extend(6i32.to_le_bytes());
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
                properties: String::new(),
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
    fn arrival_for_class_prefers_matching_class_path() {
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
                properties: String::new(),
            }],
        };
        let a = Area {
            rooms: vec![],
            assets: vec![],
            paths: vec![
                path("Arrival_Jedi_Knight"),
                path("Arrival_Bounty_Hunter"),
                path("Arrival_Jedi_Wizard"),
                path("arrival"),
            ],
            name: "test".into(),
            id: 1,
        };
        assert_eq!(
            a.arrival_for_class("bounty_hunter").unwrap().name,
            "Arrival_Bounty_Hunter"
        );
        assert_eq!(
            a.arrival_for_class("jedi_consular").unwrap().name,
            "Arrival_Jedi_Wizard"
        );
        assert_eq!(a.arrival_for_class("smuggler").unwrap().name, "arrival");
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
        assert_eq!(i.blob(0xa3ab26ae), Some(&b"tile bytes"[..]));
        assert_eq!(i.blob(0x1234), None);
    }

    #[test]
    fn a_section_is_reachable_before_its_reader_exists() {
        let f = area_file();
        // Section 3 is the per-room settings text; its layout is not worked
        // out, so only its strings are read.
        assert_eq!(texts(section(&f, 3).unwrap()), ["ambient=0.5", "sun=up"]);
        // Section 0 is the room list: a count, then the names.
        assert_eq!(section(&f, 0).unwrap()[..4], 2u32.to_le_bytes());
        assert!(matches!(section(&f, 9), Err(Error::Section { index: 9 })));
    }

    #[test]
    fn a_property_is_named_by_how_it_is_stored() {
        assert_eq!(Prop::Vec3([0.0; 3]).kind(), "vec3");
        assert_eq!(Prop::Str(String::new()).kind(), "string");
        assert_eq!(Prop::Word([1, 2, 3, 4]).kind(), "4 bytes");
    }

    #[test]
    fn rejects_damage() {
        let mut f = room_file();
        let n = f.len();
        f.truncate(n - 3);
        assert!(read_room(&f).is_err());
        assert!(matches!(read_area(&room_file()), Err(Error::Signature(_))));
    }

    #[test]
    fn reads_room_visible_neighbours_and_scheme() {
        fn utf16_field(out: &mut Vec<u8>, s: &str) {
            let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
            out.extend((units.len() as u32 * 2).to_le_bytes());
            for u in units {
                out.extend(u.to_le_bytes());
            }
        }
        let mut f = vec![];
        string(&mut f, ROOM_SIGNATURE);
        let offs_at = f.len();
        f.extend([0u8; 12]);
        let sec0 = f.len() as u32;
        f.extend(0u32.to_le_bytes()); // 0 instances
        let sec1 = f.len() as u32;
        f.extend(2u32.to_le_bytes());
        utf16_field(&mut f, "station_north_hall");
        utf16_field(&mut f, "station_south_hall");
        let sec2 = f.len() as u32;
        utf16_field(&mut f, "quarter_corp");
        f[offs_at..offs_at + 4].copy_from_slice(&sec0.to_le_bytes());
        f[offs_at + 4..offs_at + 8].copy_from_slice(&sec1.to_le_bytes());
        f[offs_at + 8..offs_at + 12].copy_from_slice(&sec2.to_le_bytes());

        let meta = read_room_meta(&f).unwrap();
        assert_eq!(
            meta.visible_rooms,
            vec!["station_north_hall", "station_south_hall"]
        );
        assert_eq!(meta.scheme.as_deref(), Some("quarter_corp"));
    }

    #[test]
    fn reads_path_point_properties() {
        let mut f = vec![];
        string(&mut f, AREA_SIGNATURE);
        let offs_at = f.len();
        f.extend([0u8; 36]);
        let mut offs = [0u32; 9];
        offs[0] = f.len() as u32;
        f.extend(0u32.to_le_bytes());
        offs[1] = f.len() as u32;
        f.extend(0u32.to_le_bytes());
        offs[2] = f.len() as u32;
        f.extend(1u32.to_le_bytes());
        f.extend(42u64.to_le_bytes());
        string(&mut f, "patrol_a");
        string(&mut f, "pth.test.patrol_a");
        for c in [1.0f32, 0.0, 0.0, 1.0] {
            f.extend(c.to_le_bytes());
        }
        f.extend([0, 0]);
        f.extend(1u32.to_le_bytes());
        f.extend(42u64.to_le_bytes());
        f.extend(101u64.to_le_bytes());
        for v in [1.0f32, 2.0, 3.0, 0.0, 0.5, 0.0] {
            f.extend(v.to_le_bytes());
        }
        string(&mut f, "WaypointTemplateId=1;holdtime=3;speed=0.1;");
        for o in offs.iter_mut().take(8).skip(3) {
            *o = f.len() as u32;
        }
        offs[8] = f.len() as u32;
        f.extend(9u64.to_le_bytes());
        string(&mut f, "test_area");
        for (k, o) in offs.iter().enumerate() {
            f[offs_at + k * 4..offs_at + k * 4 + 4].copy_from_slice(&o.to_le_bytes());
        }

        let area = read_area(&f).unwrap();
        let pt = &area.paths[0].points[0];
        assert_eq!(pt.properties, "WaypointTemplateId=1;holdtime=3;speed=0.1;");
        assert_eq!(pt.waypoint_template_id(), Some(1));
        assert_eq!(pt.hold_time_secs(), Some(3.0));
        assert_eq!(pt.speed(), Some(0.1));
        assert_eq!(pt.property("missing"), None);
    }
}
