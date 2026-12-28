//! SWTOR's lip sync and facial animation: FaceFX archives.
//!
//! SWTOR plays a line's face with FaceFX (OC3 Entertainment), as BioWare's
//! Dragon Age: Origins does. Two kinds of file matter:
//!
//! - An **anim set** (`.fxe`, one per line, under `en-us/fxe/cnv/` and
//!   `alien/fxe/cnv/alien_vo/`): curves over time, each named after a node
//!   of a face graph.
//! - An **actor** (`.fxa`, one per body type, 22 of them): the bones a face
//!   moves and the pose each node gives them, the face graph that turns the
//!   curves into node values, and the map from phonemes to nodes.
//!
//! The layout is FaceFX's archive as DAOLib (a GPL Dragon Age library) read
//! it from that game's files and executable, described here in our own
//! words. Dragon Age's files are archive version 1710; SWTOR's start
//! `FACE`, then 1720. Every archive lists the version of each class it
//! holds, so the reader checks those against the layouts it knows and
//! names any it does not ([`ReadError::Version`]), rather than misreading.
//! [verify] on SWTOR's own files.
//!
//! **The archive.** After the four-letter magic (`FACE`, or BioWare's
//! `BIOE`): the archive version; the licensee, the studio and the project
//! as strings (SWTOR writes three: an empty licensee, `Bioware Edmonton` and
//! `Bioware Edmonton Project`; version 1710 writes two, as Dragon Age's files
//! do); the licensee's version; a 16-bit word; the class versions (buckets,
//! each a hash and a list of name and 16-bit version);
//! and the name table (a list of strings). A string is a 32-bit length and
//! its bytes. A name is a 32-bit index into the name table. Then comes the
//! object itself, which must end where the file does.
//!
//! **Face graph evaluation.** At a time, each curve gives its node a value.
//! Then one pass, in the file's node order, works out each node: its links
//! from earlier nodes, each through its link function, summed (or
//! multiplied, by the node's operation), plus the curve's value, scaled
//! down by its corrective links, and held between the node's minimum and
//! maximum. A bone's place and scale are its reference plus each node's
//! value times that node's pose delta. Its turn is the product of the
//! reference turned toward each node's pose by that node's value, each
//! taken back off the reference, applied to the reference.

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    Short {
        at: usize,
        needed: usize,
    },
    Bad(String),
    /// The archive holds `class` at a version whose layout is not known.
    Version {
        class: String,
        found: u16,
        known: u16,
    },
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Short { at, needed } => {
                write!(f, "file ends {needed} bytes short at offset {at}")
            }
            ReadError::Bad(why) => write!(f, "{why}"),
            ReadError::Version {
                class,
                found,
                known,
            } => {
                write!(
                    f,
                    "{class} is version {found}; only version {known}'s layout is known"
                )
            }
        }
    }
}

impl std::error::Error for ReadError {}

struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ReadError> {
        match self.at.checked_add(n).filter(|end| *end <= self.data.len()) {
            Some(end) => {
                let slice = &self.data[self.at..end];
                self.at = end;
                Ok(slice)
            }
            None => Err(ReadError::Short {
                at: self.at,
                needed: n.saturating_sub(self.data.len() - self.at),
            }),
        }
    }

    fn u16(&mut self) -> Result<u16, ReadError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, ReadError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn f32(&mut self) -> Result<f32, ReadError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N], ReadError> {
        let mut out = [0.0; N];
        for f in &mut out {
            *f = self.f32()?;
        }
        Ok(out)
    }

    /// A count of things at least `each` bytes long, refused when the file
    /// cannot hold that many.
    fn count(&mut self, each: usize) -> Result<usize, ReadError> {
        let n = self.u32()? as usize;
        let left = self.data.len() - self.at;
        if n > left / each.max(1) {
            return Err(ReadError::Bad(format!(
                "{n} entries at offset {} cannot fit",
                self.at
            )));
        }
        Ok(n)
    }

    fn string(&mut self) -> Result<String, ReadError> {
        let n = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// The archive's header.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Header {
    pub magic: [u8; 4],
    /// 1710 in Dragon Age's files, 1720 in SWTOR's.
    pub archive_version: u32,
    pub licensee: String,
    /// The studio's name. SWTOR's archives (version 1720) write it as a
    /// string of its own before the project; Dragon Age's (1710) have none.
    pub studio: String,
    pub project: String,
    pub licensee_version: u32,
    pub word: u16,
    pub classes: Vec<(String, u16)>,
    pub names: Vec<String>,
}

impl Header {
    pub fn class_version(&self, class: &str) -> Option<u16> {
        self.classes
            .iter()
            .find(|(c, _)| c == class)
            .map(|(_, v)| *v)
    }
}

fn read_header(b: &mut Bytes) -> Result<Header, ReadError> {
    let magic: [u8; 4] = b.take(4)?.try_into().unwrap();
    if &magic != b"FACE" && &magic != b"BIOE" {
        return Err(ReadError::Bad("not a FaceFX archive".into()));
    }
    let mut h = Header {
        magic,
        ..Header::default()
    };
    h.archive_version = b.u32()?;
    h.licensee = text(b)?;
    if h.archive_version >= 1720 {
        h.studio = text(b)?;
    }
    h.project = text(b)?;
    h.licensee_version = b.u32()?;
    h.word = b.u16()?;
    for _ in 0..b.count(8)? {
        b.u32()?;
        for _ in 0..b.count(6)? {
            let class = b.string()?;
            let version = b.u16()?;
            h.classes.push((class, version));
        }
    }
    for _ in 0..b.count(4)? {
        h.names.push(b.string()?);
    }
    Ok(h)
}

/// Refuses an archive holding one of `classes` at a version other than the
/// one whose layout is known. A class the archive does not list passes.
fn check(h: &Header, classes: &[(&str, u16)]) -> Result<(), ReadError> {
    for &(class, known) in classes {
        if let Some(found) = h.class_version(class)
            && found != known
        {
            return Err(ReadError::Version {
                class: class.to_string(),
                found,
                known,
            });
        }
    }
    Ok(())
}

/// A header string, without the terminator SWTOR's writer counts in the
/// length (its project is 25 bytes for 24 letters and a null).
fn text(b: &mut Bytes) -> Result<String, ReadError> {
    let mut s = b.string()?;
    if s.ends_with('\0') {
        s.pop();
    }
    Ok(s)
}

fn name(b: &mut Bytes, h: &Header) -> Result<String, ReadError> {
    let i = b.u32()? as usize;
    h.names
        .get(i)
        .cloned()
        .ok_or_else(|| ReadError::Bad(format!("name {i} of {}", h.names.len())))
}

/// One key of a curve.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Key {
    pub time: f32,
    pub value: f32,
    /// Value per second, into and out of the key.
    pub slope_in: f32,
    pub slope_out: f32,
}

/// How a curve runs between keys.
pub const HERMITE: u32 = 0;
pub const LINEAR: u32 = 1;

/// A curve over one face graph node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curve {
    pub node: String,
    pub interpolation: u32,
    pub keys: Vec<Key>,
}

impl Curve {
    /// The curve's value at `time`: the first key's before it, the last's
    /// after it; between two keys a cubic through their slopes (Hermite) or
    /// a straight line. Any other interpolation gives 0 between keys, as
    /// DAOLib read the executable.
    pub fn at(&self, time: f32) -> f32 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return 0.0;
        };
        if time <= first.time || self.keys.len() == 1 {
            return first.value;
        }
        if time >= last.time {
            return last.value;
        }
        let next = self.keys.partition_point(|k| k.time <= time);
        let (a, b) = (self.keys[next - 1], self.keys[next]);
        let span = b.time - a.time;
        if span <= 0.0 {
            return a.value;
        }
        let s = (time - a.time) / span;
        let rise = b.value - a.value;
        match self.interpolation {
            LINEAR => a.value + s * rise,
            HERMITE => {
                // The slopes are per second; over the span they are tangents.
                let (out_tangent, in_tangent) = (a.slope_out * span, b.slope_in * span);
                let s2 = s * s;
                let s3 = s2 * s;
                let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
                let h10 = s3 - 2.0 * s2 + s;
                let h01 = -2.0 * s3 + 3.0 * s2;
                let h11 = s3 - s2;
                h00 * a.value + h10 * out_tangent + h01 * b.value + h11 * in_tangent
            }
            _ => 0.0,
        }
    }
}

/// One line's face: its curves, and what it carries besides.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Anim {
    pub name: String,
    pub curves: Vec<Curve>,
    /// Seconds.
    pub blend_in: f32,
    pub blend_out: f32,
    pub bone_weights: Vec<(String, f32)>,
    pub reserved: [String; 2],
    pub tail: u32,
}

impl Anim {
    /// The last key's time over every curve.
    pub fn end(&self) -> f32 {
        self.curves
            .iter()
            .filter_map(|c| c.keys.last())
            .map(|k| k.time)
            .fold(0.0, f32::max)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Group {
    pub name: String,
    pub anims: Vec<Anim>,
}

fn read_anim(b: &mut Bytes, h: &Header) -> Result<Anim, ReadError> {
    let mut a = Anim {
        name: name(b, h)?,
        ..Anim::default()
    };
    for _ in 0..b.count(8)? {
        let node = name(b, h)?;
        let interpolation = b.u32()?;
        a.curves.push(Curve {
            node,
            interpolation,
            keys: Vec::new(),
        });
    }
    // Every curve's keys in one run, then how many belong to each curve.
    let mut keys = Vec::new();
    for _ in 0..b.count(16)? {
        let [time, value, slope_in, slope_out] = b.floats::<4>()?;
        keys.push(Key {
            time,
            value,
            slope_in,
            slope_out,
        });
    }
    let counts = b.count(4)?;
    if counts != a.curves.len() {
        return Err(ReadError::Bad(format!(
            "{counts} key counts for {} curves",
            a.curves.len()
        )));
    }
    let mut from = 0usize;
    for curve in &mut a.curves {
        let n = b.u32()? as usize;
        let to = from.checked_add(n).filter(|to| *to <= keys.len());
        let to = to.ok_or_else(|| ReadError::Bad("key counts overrun the keys".into()))?;
        curve.keys = keys[from..to].to_vec();
        from = to;
    }
    if from != keys.len() {
        return Err(ReadError::Bad(format!(
            "{} keys belong to no curve",
            keys.len() - from
        )));
    }
    a.blend_in = b.f32()?;
    a.blend_out = b.f32()?;
    for _ in 0..b.count(8)? {
        let bone = name(b, h)?;
        a.bone_weights.push((bone, b.f32()?));
    }
    a.reserved = [b.string()?, b.string()?];
    a.tail = b.u32()?;
    Ok(a)
}

fn read_group(b: &mut Bytes, h: &Header) -> Result<Group, ReadError> {
    let mut g = Group {
        name: name(b, h)?,
        anims: Vec::new(),
    };
    for _ in 0..b.count(4)? {
        g.anims.push(read_anim(b, h)?);
    }
    Ok(g)
}

/// What an `.fxe` holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnimSet {
    pub header: Header,
    pub name: String,
    pub slot: u32,
    pub groups: Vec<Group>,
}

impl AnimSet {
    /// Every animation, in group order.
    pub fn anims(&self) -> impl Iterator<Item = &Anim> {
        self.groups.iter().flat_map(|g| g.anims.iter())
    }

    /// The animation a line uses, when the set can say which one it is. The
    /// sound comes first: the game names a line's animation for its sound
    /// (`cnv_a_b_7_m`), so a sound stem that names an animation wins over a
    /// number that merely appears in one. Failing that, the node must be a
    /// whole field of the name — its digits with a non-digit on either side,
    /// so node 3 never takes node 13's animation. A set holding a single
    /// animation is unambiguous and needs no name at all. When several still
    /// match, [`Line::anim`] is `None` and [`Line::matched`] names them, so
    /// the caller reports the ambiguity rather than picking one.
    /// [verify] on a real conversation's `.fxe`.
    pub fn line(&self, node: i64, sound: &str, wanted: &[String]) -> Line<'_> {
        let mut anims = self.anims();
        let Some(first) = anims.next() else {
            return Line::default();
        };
        if anims.next().is_none() {
            return Line {
                anim: Some(first),
                matched: vec![first.name.as_str()],
            };
        }
        let stems: Vec<&str> = std::iter::once(sound)
            .chain(wanted.iter().map(String::as_str))
            .map(stem)
            .filter(|s| !s.is_empty())
            .collect();
        let mut by_sound = Vec::new();
        for s in stems {
            let hits: Vec<&Anim> = self.anims().filter(|a| names(&a.name, s)).collect();
            if !hits.is_empty() {
                by_sound = hits;
                break;
            }
        }
        let matched = if by_sound.is_empty() {
            self.anims().filter(|a| field(&a.name, node)).collect()
        } else {
            by_sound
        };
        if let [one] = matched.as_slice() {
            return Line {
                anim: Some(*one),
                matched: vec![one.name.as_str()],
            };
        }
        Line {
            anim: None,
            matched: matched.iter().map(|a| a.name.as_str()).collect(),
        }
    }
}

/// What a line's face matched: the animation when exactly one matched, and
/// the names of every animation that did when the set cannot choose.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line<'a> {
    /// The animation, when one matched (or the set held only one).
    pub anim: Option<&'a Anim>,
    /// Every animation whose name matched, in set order.
    pub matched: Vec<&'a str>,
}

impl Line<'_> {
    /// Whether more than one animation matched: name them instead of picking
    /// one.
    pub fn ambiguous(&self) -> bool {
        self.matched.len() > 1
    }
}

/// A sound's own name: its last path element without the `.wem` extension.
fn stem(name: &str) -> &str {
    name.rsplit('/')
        .next()
        .unwrap_or(name)
        .trim_end_matches(".wem")
}

/// Whether `name` is the animation a sound stem names: equal to it, or the
/// stem and then a delimited suffix (`cnv_a_b_7_m_f`), never merely a longer
/// word (`cnv_a_b_7_mm`).
fn names(name: &str, stem: &str) -> bool {
    name == stem
        || name
            .strip_prefix(stem)
            .is_some_and(|rest| rest.starts_with('_'))
}

/// Whether `name` carries `node` as a whole field: its digits with a
/// non-digit on either side or at the name's ends, so 3 does not take 13's.
fn field(name: &str, node: i64) -> bool {
    let digits = node.to_string();
    let bytes = name.as_bytes();
    let mut from = 0;
    while let Some(at) = name[from..].find(&digits) {
        let start = from + at;
        let end = start + digits.len();
        let whole = (start == 0 || !bytes[start - 1].is_ascii_digit())
            && (end == bytes.len() || !bytes[end].is_ascii_digit());
        if whole {
            return true;
        }
        from = start + 1;
    }
    false
}

/// The class versions whose layout this reader knows (Dragon Age's).
pub const ANIM_SET_CLASSES: [(&str, u16); 5] = [
    ("FxAnimSet", 0),
    ("FxAnim", 6),
    ("FxAnimCurve", 1),
    ("FxAnimGroup", 0),
    ("FxName", 1),
];
pub const ACTOR_CLASSES: [(&str, u16); 7] = [
    ("FxActor", 3),
    ("FxMasterBoneList", 2),
    ("FxBone", 0),
    ("FxCompiledFaceGraph", 0),
    ("FxAnimGroup", 0),
    ("FxName", 1),
    ("FxLinkFnParameters", 1),
];

fn ended(b: &Bytes) -> Result<(), ReadError> {
    if b.at != b.data.len() {
        return Err(ReadError::Bad(format!(
            "{} bytes past the object's end",
            b.data.len() - b.at
        )));
    }
    Ok(())
}

/// Reads an `.fxe`.
pub fn read_anim_set(file: &[u8]) -> Result<AnimSet, ReadError> {
    let mut b = Bytes { data: file, at: 0 };
    let header = read_header(&mut b)?;
    check(&header, &ANIM_SET_CLASSES)?;
    let mut set = AnimSet {
        name: name(&mut b, &header)?,
        slot: b.u32()?,
        ..AnimSet::default()
    };
    for _ in 0..b.count(4)? {
        set.groups.push(read_group(&mut b, &header)?);
    }
    ended(&b)?;
    set.header = header;
    Ok(set)
}

/// A bone's transform: its place, its turn (w, x, y, z) and its scale. A
/// pose's are deltas from the reference.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bone {
    pub name: String,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

fn read_bone(b: &mut Bytes, h: &Header) -> Result<Bone, ReadError> {
    Ok(Bone {
        name: name(b, h)?,
        position: b.floats()?,
        rotation: b.floats()?,
        scale: b.floats()?,
    })
}

/// A bone the face moves, and the pose each node gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MasterBone {
    pub reference: Bone,
    /// The reference turn's conjugate (w, x, y, z).
    pub conjugate: [f32; 4],
    pub index: u32,
    pub weight: f32,
    /// (node index, pose).
    pub poses: Vec<(u32, Bone)>,
}

/// A link into a node from an earlier one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Link {
    pub input: u32,
    pub function: u32,
    pub parameters: Vec<f32>,
}

/// A node property (a material target's parameter index, for one).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Property {
    pub name: String,
    pub a: u32,
    pub b: u32,
    pub c: f32,
    pub strings: Vec<String>,
}

/// A face graph node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Node {
    /// 0 a combiner, 4 a bone target, 8 a material target (DAOLib's
    /// reading of the values).
    pub kind: u32,
    pub name: String,
    pub min: f32,
    pub one_over_min: f32,
    pub max: f32,
    pub one_over_max: f32,
    /// 0 sums its links, 1 multiplies them.
    pub operation: u32,
    pub links: Vec<Link>,
    pub properties: Vec<Property>,
}

/// What an `.fxa` holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Actor {
    pub header: Header,
    pub name: String,
    pub slot: u32,
    pub bones: Vec<MasterBone>,
    pub nodes: Vec<Node>,
    pub node_map: Vec<(String, u32)>,
    pub default_group: Group,
    pub groups: Vec<Group>,
    /// (phoneme, node, weight).
    pub phonemes: Vec<(u32, String, f32)>,
    pub phoneme_names: Vec<String>,
}

/// Reads an `.fxa`.
pub fn read_actor(file: &[u8]) -> Result<Actor, ReadError> {
    let mut b = Bytes { data: file, at: 0 };
    let h = read_header(&mut b)?;
    check(&h, &ACTOR_CLASSES)?;
    let mut a = Actor {
        name: name(&mut b, &h)?,
        slot: b.u32()?,
        ..Actor::default()
    };
    for _ in 0..b.count(4)? {
        let mut m = MasterBone {
            reference: read_bone(&mut b, &h)?,
            conjugate: b.floats()?,
            index: b.u32()?,
            weight: b.f32()?,
            poses: Vec::new(),
        };
        for _ in 0..b.count(48)? {
            let node = b.u32()?;
            m.poses.push((node, read_bone(&mut b, &h)?));
        }
        a.bones.push(m);
    }
    for _ in 0..b.count(4)? {
        let mut n = Node {
            kind: b.u32()?,
            name: name(&mut b, &h)?,
            min: b.f32()?,
            one_over_min: b.f32()?,
            max: b.f32()?,
            one_over_max: b.f32()?,
            operation: b.u32()?,
            ..Node::default()
        };
        for _ in 0..b.count(12)? {
            let mut link = Link {
                input: b.u32()?,
                function: b.u32()?,
                parameters: Vec::new(),
            };
            for _ in 0..b.count(4)? {
                link.parameters.push(b.f32()?);
            }
            n.links.push(link);
        }
        for _ in 0..b.count(20)? {
            let mut p = Property {
                name: name(&mut b, &h)?,
                a: b.u32()?,
                b: b.u32()?,
                c: b.f32()?,
                strings: Vec::new(),
            };
            for _ in 0..b.count(4)? {
                p.strings.push(b.string()?);
            }
            n.properties.push(p);
        }
        a.nodes.push(n);
    }
    for _ in 0..b.count(8)? {
        b.u32()?;
        for _ in 0..b.count(8)? {
            let node = b.string()?;
            let index = b.u32()?;
            if index as usize >= a.nodes.len() {
                return Err(ReadError::Bad(format!(
                    "node map names node {index} of {}",
                    a.nodes.len()
                )));
            }
            a.node_map.push((node, index));
        }
    }
    a.default_group = read_group(&mut b, &h)?;
    for _ in 0..b.count(4)? {
        a.groups.push(read_group(&mut b, &h)?);
    }
    for _ in 0..b.count(12)? {
        let phoneme = b.u32()?;
        let node = name(&mut b, &h)?;
        a.phonemes.push((phoneme, node, b.f32()?));
    }
    for _ in 0..b.count(4)? {
        a.phoneme_names.push(name(&mut b, &h)?);
    }
    ended(&b)?;
    a.header = h;
    Ok(a)
}

/// A body type's FaceFX actor: `/resources/server/facefx/<body>_base.fxa`,
/// one per body type (22 of them). Which body type a conversation's speaker
/// wears comes from its appearance record; the game's own mapping from an
/// actor name to a `.fxa` is by body type. [verify]: read from the install's
/// folder, not yet on a speaker's own head.
pub fn actor_path(body_type: &str) -> String {
    format!("/resources/server/facefx/{body_type}_base.fxa")
}

/// The smallest step FaceFX counts as a change.
const EPSILON: f32 = f32::EPSILON;
/// The corrective link's function number.
pub const CORRECTIVE: u32 = 9;

fn parameter(p: &[f32], i: usize, otherwise: f32) -> f32 {
    p.get(i).copied().unwrap_or(otherwise)
}

/// What a link gives for input `x`, by its function: 1 linear (m·x + b),
/// 2 quadratic (a·x·|x|), 3 cubic (a·x³), 4 square root (a·sign(x)·√|x|),
/// 5 negate, 6 inverse, 7 one-clamp, 8 constant, 10 clamped linear; 0,
/// the corrective (9, which the node applies) and unknown numbers give 0.
pub fn link(function: u32, p: &[f32], x: f32) -> f32 {
    match function {
        1 => match p {
            [m, b] => m * x + b,
            [m] => m * x,
            _ => x,
        },
        2 => parameter(p, 0, 1.0) * x * x.abs(),
        3 => parameter(p, 0, 1.0) * x * x * x,
        4 if x == 0.0 => 0.0,
        4 => parameter(p, 0, 1.0) * x.abs().sqrt().copysign(x),
        5 => -x,
        6 if x.abs() < EPSILON => 0.0,
        6 => 1.0 / x,
        7 => {
            if x <= 1.0 {
                1.0
            } else {
                1.0 / x
            }
        }
        8 => parameter(p, 0, 1.0),
        10 => match p {
            [m, from, floor, direction] => {
                let past = if *direction > 0.0 {
                    x > *from
                } else {
                    x < *from
                };
                if past { m * (x - from) + floor } else { *floor }
            }
            [m] if x > 0.0 => m * x,
            [_] => 0.0,
            _ => x,
        },
        _ => 0.0,
    }
}

/// Every node's value at `time` of `anim`, in node order.
pub fn node_values(actor: &Actor, anim: &Anim, time: f32) -> Vec<f32> {
    let mut driven = vec![0.0f32; actor.nodes.len()];
    for curve in &anim.curves {
        if let Some(i) = actor.nodes.iter().position(|n| n.name == curve.node) {
            driven[i] = curve.at(time);
        }
    }
    let mut values = Vec::with_capacity(actor.nodes.len());
    graph_values(actor, &driven, &mut values);
    values
}

/// Works out every node of the face graph from the values its curves give
/// (`driven`, in node order) into `values`.
fn graph_values(actor: &Actor, driven: &[f32], values: &mut Vec<f32>) {
    values.clear();
    values.resize(actor.nodes.len(), 0.0);
    for (i, node) in actor.nodes.iter().enumerate() {
        let multiply = node.operation == 1 && !node.links.is_empty();
        let mut total: f32 = if multiply { 1.0 } else { 0.0 };
        let mut correction: f32 = 0.0;
        for l in &node.links {
            let Some(input) = actor.nodes.get(l.input as usize) else {
                continue;
            };
            let x = values[l.input as usize];
            if l.function == CORRECTIVE {
                // The input's activity as a share of its range, times the
                // link's factor, adds to a correction of at most 1.
                let activity = (input.one_over_max * x).max(-input.one_over_min * x);
                correction = (correction + parameter(&l.parameters, 0, 1.0) * activity).min(1.0);
                continue;
            }
            let y = link(l.function, &l.parameters, x);
            total = if multiply { total * y } else { total + y };
        }
        values[i] = ((total + driven[i]) * (1.0 - correction))
            .clamp(node.min.min(node.max), node.max.max(node.min));
    }
}

type Wxyz = [f32; 4];

fn mul(a: Wxyz, b: Wxyz) -> Wxyz {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

fn dot(a: Wxyz, b: Wxyz) -> f32 {
    a.iter().zip(&b).map(|(x, y)| x * y).sum()
}

/// `from` turned toward `to` by `v`, the short way: a straight blend when
/// the two are close (a dot product over 0.55, as DAOLib read the
/// executable), else a spherical one.
fn toward(from: Wxyz, to: Wxyz, v: f32) -> Wxyz {
    let mut to = to;
    let mut cos = dot(from, to);
    if cos < 0.0 {
        to = to.map(|c| -c);
        cos = -cos;
    }
    let (mut a, mut b) = (1.0 - v, v);
    if cos <= 0.55 {
        let angle = cos.min(1.0).acos();
        let sin = angle.sin();
        if sin > EPSILON {
            a = ((1.0 - v) * angle).sin() / sin;
            b = (v * angle).sin() / sin;
        }
    }
    [0, 1, 2, 3].map(|i| a * from[i] + b * to[i])
}

/// A face bone's transform for some node values.
#[derive(Debug, Clone, PartialEq)]
pub struct BonePose {
    pub name: String,
    pub position: [f32; 3],
    /// w, x, y, z.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

/// Every face bone's transform for `values` (from [`node_values`]).
pub fn bone_poses(actor: &Actor, values: &[f32]) -> Vec<BonePose> {
    actor
        .bones
        .iter()
        .map(|m| {
            let (position, rotation, scale) = m.posed(values);
            BonePose {
                name: m.reference.name.clone(),
                position,
                rotation,
                scale,
            }
        })
        .collect()
}

impl MasterBone {
    /// The bone's place, turn (w, x, y, z) and scale for some node values.
    fn posed(&self, values: &[f32]) -> ([f32; 3], Wxyz, [f32; 3]) {
        let reference = &self.reference;
        let mut position = reference.position;
        let mut scale = reference.scale;
        let mut turn: Wxyz = [1.0, 0.0, 0.0, 0.0];
        for (node, pose) in &self.poses {
            let v = values.get(*node as usize).copied().unwrap_or(0.0);
            if v.abs() < EPSILON {
                continue;
            }
            for i in 0..3 {
                position[i] += v * pose.position[i];
                scale[i] += v * pose.scale[i];
            }
            turn = mul(
                turn,
                mul(toward(reference.rotation, pose.rotation, v), self.conjugate),
            );
        }
        let length = dot(turn, turn).sqrt();
        let turn = if length < EPSILON {
            [1.0, 0.0, 0.0, 0.0]
        } else {
            turn.map(|c| c / length)
        };
        (position, mul(turn, reference.rotation), scale)
    }
}

/// A face bone's keys for KJK, in the shape of `asset_odyssey::anim::NodeTrack`:
/// position keys as offsets from the reference place, turns as (x, y, z, w).
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub node: String,
    pub positions: Vec<(f32, [f32; 3])>,
    pub orientations: Vec<(f32, [f32; 4])>,
}

/// How a face's bone space relates to the head model's. [verify] both on a
/// SWTOR head: DAOLib found Dragon Age's engine swaps y and z and divides
/// places by 100 when it hands them to the head.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceSpace {
    pub swap_yz: bool,
    /// Metres per FaceFX unit.
    pub scale: f32,
}

/// `anim` played on `actor`, `fps` keys a second from 0 to the last key:
/// each face bone's track, its positions as offsets from its reference.
pub fn bake(actor: &Actor, anim: &Anim, fps: f32, space: FaceSpace) -> Vec<Track> {
    let end = anim.end();
    let steps = ((end * fps.max(1.0)).ceil() as usize).max(1);
    let mut tracks: Vec<Track> = actor
        .bones
        .iter()
        .map(|m| Track {
            node: m.reference.name.clone(),
            positions: Vec::new(),
            orientations: Vec::new(),
        })
        .collect();
    let swap = |v: [f32; 3]| if space.swap_yz { [v[0], v[2], v[1]] } else { v };
    for step in 0..=steps {
        let time = end * step as f32 / steps as f32;
        let values = node_values(actor, anim, time);
        for ((track, pose), m) in tracks
            .iter_mut()
            .zip(bone_poses(actor, &values))
            .zip(&actor.bones)
        {
            let delta =
                [0, 1, 2].map(|i| (pose.position[i] - m.reference.position[i]) * space.scale);
            track.positions.push((time, swap(delta)));
            let [w, x, y, z] = pose.rotation;
            let (y, z) = if space.swap_yz { (z, y) } else { (y, z) };
            // A swap of two axes mirrors the space, so the turn's sense flips.
            let w = if space.swap_yz { -w } else { w };
            track.orientations.push((time, [x, y, z, w]));
        }
    }
    tracks
}

/// A face bone's place and turn in the skeleton's own terms: relative to
/// its parent, in the `.gr2` skeleton's units (10 m) and frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletonKey {
    pub name: String,
    pub turn: crate::math::Quat,
    pub place: crate::math::V3,
    /// How much of the face the bone takes, 0 to 1. The actors give every
    /// bone 1 but their root, which has 0.
    pub weight: f32,
}

/// How many FaceFX units make one unit of a SWTOR skeleton. A FaceFX unit is
/// a centimetre, and a skeleton unit is ten metres. `fc_jaw` sits 5.156
/// FaceFX units from the head and 0.005156 skeleton units, which is 5.2 cm
/// either way.
pub const SKELETON_UNITS: f32 = 1000.0;

/// `values` (from [`node_values`]) as each face bone's place and turn in the
/// skeleton's own space, ready to stand in for the clip's keys.
///
/// FaceFX's bone space is the skeleton's bone-local space with z mirrored
/// and 1000 times larger. Checked on `bfn_base.fxa` against
/// `bfnnew_skeleton.gr2`: all 35 bones below the actor's root match the
/// skeleton's own local places and turns exactly, once z is flipped. A
/// mirror of z turns a quaternion (w, x, y, z) into (w, −x, −y, z).
///
/// The actor's root bone (`Chest2` on a humanoid) is written in body space,
/// not local, and the actors give it a weight of 0. It is left out: the
/// body's clip places it.
pub fn skeleton_keys(actor: &Actor, values: &[f32]) -> Vec<SkeletonKey> {
    moved_bones(actor)
        .map(|m| {
            let (turn, place) = skeleton_place(m, values);
            SkeletonKey {
                name: m.reference.name.clone(),
                turn,
                place,
                weight: m.weight,
            }
        })
        .collect()
}

/// Every bone of the actor below its root.
fn moved_bones(actor: &Actor) -> impl Iterator<Item = &MasterBone> {
    let root = actor.bones.first().map(|m| m.reference.name.as_str());
    actor
        .bones
        .iter()
        .filter(move |m| Some(m.reference.name.as_str()) != root)
}

/// A face bone's turn and place for `values`, in the skeleton's own space.
fn skeleton_place(m: &MasterBone, values: &[f32]) -> (crate::math::Quat, crate::math::V3) {
    let ([px, py, pz], [w, x, y, z], _) = m.posed(values);
    (
        crate::math::Quat { x: -x, y: -y, z, w }.normalized(),
        crate::math::V3::new(px, py, -pz) * (1.0 / SKELETON_UNITS),
    )
}

/// One line posed on one actor, frame after frame. The nodes its curves
/// drive are looked up once and its buffers are kept, so posing a frame
/// allocates nothing.
#[derive(Debug, Clone)]
pub struct LinePose {
    /// The node each of the line's curves drives, in the curves' order.
    nodes: Vec<Option<usize>>,
    driven: Vec<f32>,
    values: Vec<f32>,
    keys: Vec<SkeletonKey>,
}

impl LinePose {
    /// `anim` on `actor`, posed at its start.
    pub fn new(actor: &Actor, anim: &Anim) -> Self {
        let mut keys = skeleton_keys(actor, &[]);
        for key in &mut keys {
            // A line can give a bone a weight of its own.
            if let Some((_, weight)) = anim.bone_weights.iter().find(|(b, _)| *b == key.name) {
                key.weight = *weight;
            }
        }
        let mut pose = LinePose {
            nodes: anim
                .curves
                .iter()
                .map(|c| actor.nodes.iter().position(|n| n.name == c.node))
                .collect(),
            driven: vec![0.0; actor.nodes.len()],
            values: Vec::with_capacity(actor.nodes.len()),
            keys,
        };
        pose.pose(actor, anim, 0.0);
        pose
    }

    /// Poses the bones at `time`. `actor` and `anim` are the ones the pose
    /// was made for.
    pub fn pose(&mut self, actor: &Actor, anim: &Anim, time: f32) {
        for (node, curve) in self.nodes.iter().zip(&anim.curves) {
            if let Some(node) = *node {
                self.driven[node] = curve.at(time);
            }
        }
        graph_values(actor, &self.driven, &mut self.values);
        for (key, m) in self.keys.iter_mut().zip(moved_bones(actor)) {
            (key.turn, key.place) = skeleton_place(m, &self.values);
        }
    }

    /// Every bone below the actor's root, as last posed.
    pub fn keys(&self) -> &[SkeletonKey] {
        &self.keys
    }
}

/// The tracks whose bone the head model has, and the face bones it does not
/// have. A head drawn without FaceFX's own bones cannot be made to talk, so
/// the caller is handed the missing names and can say so, rather than posing
/// nothing in silence. [verify] on a real head: whether its skeleton carries
/// FaceFX's `fc_*` bones at all, and in which space.
pub fn into_bones(tracks: Vec<Track>, bones: &[String]) -> (Vec<Track>, Vec<String>) {
    let mut played = Vec::new();
    let mut missing = Vec::new();
    for track in tracks {
        if bones.contains(&track.node) {
            played.push(track);
        } else {
            missing.push(track.node.clone());
        }
    }
    (played, missing)
}

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_keys_mirror_z_and_scale_to_skeleton_units() {
        // A root and fc_jaw as bfn_base.fxa writes them: the jaw 1.6631 up
        // the head's axis and 5.156 along FaceFX's z, turned 7.8 degrees about
        // y. The skeleton has the same jaw at z +0.005156 and turned the
        // other way about y.
        let bone = |name: &str, position: [f32; 3], rotation: [f32; 4]| MasterBone {
            reference: Bone {
                name: name.into(),
                position,
                rotation,
                scale: [1.0; 3],
            },
            conjugate: [rotation[0], -rotation[1], -rotation[2], -rotation[3]],
            ..MasterBone::default()
        };
        let actor = Actor {
            bones: vec![
                bone("Chest2", [0.0, 157.68, 5.78], [0.5, -0.5, -0.5, 0.5]),
                bone(
                    "fc_jaw",
                    [1.6631, -0.0002, -5.156],
                    [0.998, 0.0, -0.068, 0.0],
                ),
            ],
            ..Actor::default()
        };
        let keys = skeleton_keys(&actor, &[]);
        assert_eq!(keys.len(), 1, "the root is left to the body's clip");
        let jaw = &keys[0];
        assert_eq!(jaw.name, "fc_jaw");
        assert!((jaw.place.x - 0.0016631).abs() < 1e-7);
        assert!((jaw.place.z - 0.005156).abs() < 1e-7);
        // The skeleton's jaw turns its x axis towards -z.
        let x = jaw.turn.rotate(crate::math::V3::X);
        assert!(x.z < -0.13 && x.z > -0.14, "{x:?}");
    }

    use super::*;
    use crate::math::close;

    /// Writes archives in the layout the reader expects.
    #[derive(Default)]
    struct Writer {
        out: Vec<u8>,
        names: Vec<String>,
    }

    impl Writer {
        fn u16(&mut self, v: u16) {
            self.out.extend(v.to_le_bytes());
        }
        fn u32(&mut self, v: u32) {
            self.out.extend(v.to_le_bytes());
        }
        fn f32(&mut self, v: f32) {
            self.out.extend(v.to_le_bytes());
        }
        fn string(&mut self, s: &str) {
            self.u32(s.len() as u32);
            self.out.extend(s.as_bytes());
        }
        fn name(&mut self, s: &str) {
            let i = match self.names.iter().position(|n| n == s) {
                Some(i) => i,
                None => {
                    self.names.push(s.to_string());
                    self.names.len() - 1
                }
            };
            self.u32(i as u32);
        }
        fn floats(&mut self, v: &[f32]) {
            for f in v {
                self.f32(*f);
            }
        }
        fn bone(&mut self, b: &Bone) {
            self.name(&b.name);
            self.floats(&b.position);
            self.floats(&b.rotation);
            self.floats(&b.scale);
        }
        fn anim(&mut self, a: &Anim) {
            self.name(&a.name);
            self.u32(a.curves.len() as u32);
            for c in &a.curves {
                self.name(&c.node);
                self.u32(c.interpolation);
            }
            let keys: Vec<_> = a.curves.iter().flat_map(|c| c.keys.iter()).collect();
            self.u32(keys.len() as u32);
            for k in keys {
                self.floats(&[k.time, k.value, k.slope_in, k.slope_out]);
            }
            self.u32(a.curves.len() as u32);
            for c in &a.curves {
                self.u32(c.keys.len() as u32);
            }
            self.f32(a.blend_in);
            self.f32(a.blend_out);
            self.u32(0);
            self.string("");
            self.string("");
            self.u32(u32::MAX);
        }
        fn group(&mut self, g: &Group) {
            self.name(&g.name);
            self.u32(g.anims.len() as u32);
            for a in &g.anims {
                self.anim(a);
            }
        }
        /// The header before the body, with the names the body used.
        fn finish(self, version: u32, classes: &[(&str, u16)]) -> Vec<u8> {
            let mut h = Writer::default();
            h.out.extend(b"FACE");
            h.u32(version);
            if version >= 1720 {
                h.string("");
            }
            h.string("Bioware Edmonton");
            h.string("swtor");
            h.u32(1);
            h.u16(1);
            h.u32(1);
            h.u32(0xabcd);
            h.u32(classes.len() as u32);
            for (c, v) in classes {
                h.string(c);
                h.u16(*v);
            }
            h.u32(self.names.len() as u32);
            for n in &self.names {
                h.string(n);
            }
            h.out.extend(self.out);
            h.out
        }
    }

    fn line() -> Anim {
        Anim {
            name: "100007_m".into(),
            curves: vec![
                Curve {
                    node: "open".into(),
                    interpolation: LINEAR,
                    keys: vec![
                        Key {
                            time: 0.0,
                            value: 0.0,
                            ..Key::default()
                        },
                        Key {
                            time: 1.0,
                            value: 1.0,
                            ..Key::default()
                        },
                    ],
                },
                Curve {
                    node: "smile".into(),
                    interpolation: HERMITE,
                    keys: vec![
                        Key {
                            time: 0.0,
                            value: 0.0,
                            ..Key::default()
                        },
                        Key {
                            time: 2.0,
                            value: 0.5,
                            ..Key::default()
                        },
                    ],
                },
            ],
            blend_in: 0.1,
            blend_out: 0.2,
            ..Anim::default()
        }
    }

    fn anim_set_file(version: u32, classes: &[(&str, u16)]) -> Vec<u8> {
        let mut w = Writer::default();
        w.name("100007_m");
        w.u32(0);
        w.u32(1);
        w.group(&Group {
            name: "Default".into(),
            anims: vec![line()],
        });
        w.finish(version, classes)
    }

    /// An actor: a jaw bone the `open` node turns 90° about X and drops
    /// 2 units, and nodes `open` (0), `smile` (1), `both` (2: open + smile
    /// through a linear link of 0.5), `limited` (3: a corrective from
    /// `open`), and a constant (4, a material target).
    fn actor() -> Actor {
        let identity = [1.0, 0.0, 0.0, 0.0];
        let quarter_x = [
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
            0.0,
            0.0,
        ];
        let jaw = Bone {
            name: "fc_jaw".into(),
            position: [0.0, 0.0, 10.0],
            rotation: identity,
            scale: [1.0; 3],
        };
        let open_pose = Bone {
            name: "fc_jaw".into(),
            position: [0.0, 0.0, -2.0],
            rotation: quarter_x,
            scale: [0.0; 3],
        };
        let node = |kind, name: &str, links: Vec<Link>| Node {
            kind,
            name: name.into(),
            min: 0.0,
            one_over_min: 0.0,
            max: 1.0,
            one_over_max: 1.0,
            operation: 0,
            links,
            properties: Vec::new(),
        };
        Actor {
            name: "humanmale".into(),
            bones: vec![MasterBone {
                reference: jaw,
                conjugate: identity,
                index: 0,
                weight: 1.0,
                poses: vec![(0, open_pose)],
            }],
            nodes: vec![
                node(4, "open", Vec::new()),
                node(0, "smile", Vec::new()),
                node(
                    0,
                    "both",
                    vec![
                        Link {
                            input: 0,
                            function: 1,
                            parameters: vec![0.5],
                        },
                        Link {
                            input: 1,
                            function: 1,
                            parameters: Vec::new(),
                        },
                    ],
                ),
                node(
                    0,
                    "limited",
                    vec![Link {
                        input: 0,
                        function: CORRECTIVE,
                        parameters: vec![0.5],
                    }],
                ),
                node(
                    8,
                    "constant",
                    vec![Link {
                        input: 0,
                        function: 8,
                        parameters: vec![0.25],
                    }],
                ),
            ],
            node_map: vec![("open".into(), 0)],
            ..Actor::default()
        }
    }

    fn actor_file(a: &Actor) -> Vec<u8> {
        let mut w = Writer::default();
        w.name(&a.name);
        w.u32(0);
        w.u32(a.bones.len() as u32);
        for m in &a.bones {
            w.bone(&m.reference);
            w.floats(&m.conjugate);
            w.u32(m.index);
            w.f32(m.weight);
            w.u32(m.poses.len() as u32);
            for (node, pose) in &m.poses {
                w.u32(*node);
                w.bone(pose);
            }
        }
        w.u32(a.nodes.len() as u32);
        for n in &a.nodes {
            w.u32(n.kind);
            w.name(&n.name);
            w.floats(&[n.min, n.one_over_min, n.max, n.one_over_max]);
            w.u32(n.operation);
            w.u32(n.links.len() as u32);
            for l in &n.links {
                w.u32(l.input);
                w.u32(l.function);
                w.u32(l.parameters.len() as u32);
                w.floats(&l.parameters);
            }
            w.u32(0);
        }
        w.u32(1);
        w.u32(7);
        w.u32(a.node_map.len() as u32);
        for (n, i) in &a.node_map {
            w.string(n);
            w.u32(*i);
        }
        w.group(&Group {
            name: "Default".into(),
            anims: Vec::new(),
        });
        w.u32(0);
        w.u32(1);
        w.u32(3);
        w.name("open");
        w.f32(1.0);
        w.u32(1);
        w.name("AA");
        w.finish(1720, &ACTOR_CLASSES)
    }

    #[test]
    fn reads_an_anim_set() {
        let set = read_anim_set(&anim_set_file(1720, &ANIM_SET_CLASSES)).unwrap();
        assert_eq!(set.header.archive_version, 1720);
        assert_eq!(set.header.licensee, "");
        assert_eq!(set.header.studio, "Bioware Edmonton");
        assert_eq!(set.header.project, "swtor");
        assert_eq!(set.name, "100007_m");
        let anim = set.anims().next().unwrap();
        assert_eq!(
            *anim,
            Anim {
                tail: u32::MAX,
                ..line()
            }
        );
        assert!(close(anim.end(), 2.0, 1e-6));
    }

    #[test]
    fn an_unknown_class_version_is_named() {
        let mut classes = ANIM_SET_CLASSES.to_vec();
        classes[1] = ("FxAnim", 7);
        let err = read_anim_set(&anim_set_file(1720, &classes)).unwrap_err();
        assert_eq!(
            err,
            ReadError::Version {
                class: "FxAnim".into(),
                found: 7,
                known: 6
            }
        );
    }

    #[test]
    fn trailing_bytes_and_short_files_are_refused() {
        let mut file = anim_set_file(1720, &ANIM_SET_CLASSES);
        let cut = file[..file.len() - 3].to_vec();
        assert!(matches!(read_anim_set(&cut), Err(ReadError::Short { .. })));
        file.push(0);
        assert!(matches!(read_anim_set(&file), Err(ReadError::Bad(_))));
        assert!(matches!(read_anim_set(b"NOPE"), Err(ReadError::Bad(_))));
    }

    #[test]
    fn reads_an_actor() {
        let a = actor();
        let read = read_actor(&actor_file(&a)).unwrap();
        assert_eq!(read.bones, a.bones);
        assert_eq!(read.nodes, a.nodes);
        assert_eq!(read.node_map, a.node_map);
        assert_eq!(read.phonemes, vec![(3, "open".to_string(), 1.0)]);
        assert_eq!(read.phoneme_names, vec!["AA".to_string()]);
    }

    #[test]
    fn curves_run_between_keys() {
        let anim = line();
        assert!(close(anim.curves[0].at(0.25), 0.25, 1e-6));
        assert!(close(anim.curves[0].at(-1.0), 0.0, 1e-6));
        assert!(close(anim.curves[0].at(5.0), 1.0, 1e-6));
        // Hermite with flat slopes: smoothstep, half way at the middle.
        assert!(close(anim.curves[1].at(1.0), 0.25, 1e-6));
        assert!(anim.curves[1].at(0.5) < 0.125, "eases in");
        // Hermite with slopes of 1 a second over a span of 1 is a line.
        let sloped = Curve {
            node: String::new(),
            interpolation: HERMITE,
            keys: vec![
                Key {
                    time: 0.0,
                    value: 0.0,
                    slope_in: 1.0,
                    slope_out: 1.0,
                },
                Key {
                    time: 1.0,
                    value: 1.0,
                    slope_in: 1.0,
                    slope_out: 1.0,
                },
            ],
        };
        assert!(close(sloped.at(0.3), 0.3, 1e-6));
        let other = Curve {
            interpolation: 5,
            ..sloped
        };
        assert_eq!(other.at(0.3), 0.0);
    }

    #[test]
    fn link_functions() {
        assert!(close(link(1, &[2.0, 1.0], 0.5), 2.0, 1e-6));
        assert!(close(link(2, &[], -0.5), -0.25, 1e-6));
        assert!(close(link(3, &[2.0], 0.5), 0.25, 1e-6));
        assert!(close(link(4, &[], -0.25), -0.5, 1e-6));
        assert_eq!(link(5, &[], 0.3), -0.3);
        assert!(close(link(6, &[], 4.0), 0.25, 1e-6));
        assert_eq!(link(7, &[], 0.5), 1.0);
        assert!(close(link(7, &[], 4.0), 0.25, 1e-6));
        assert_eq!(link(8, &[0.7], 123.0), 0.7);
        assert!(close(link(10, &[2.0, 0.5, 0.1, 1.0], 0.75), 0.6, 1e-6));
        assert_eq!(link(10, &[2.0, 0.5, 0.1, 1.0], 0.25), 0.1);
        assert_eq!(link(CORRECTIVE, &[], 1.0), 0.0);
        assert_eq!(link(42, &[], 1.0), 0.0);
    }

    #[test]
    fn the_face_graph_sums_corrects_and_clamps() {
        let a = actor();
        let anim = line();
        // At 1 s: open 1, smile 0.25 (Hermite half way to 0.5).
        let v = node_values(&a, &anim, 1.0);
        assert!(close(v[0], 1.0, 1e-6));
        assert!(close(v[1], 0.25, 1e-6));
        // both = 0.5 × open + smile = 0.75.
        assert!(close(v[2], 0.75, 1e-6));
        // limited has no curve, so 0 whatever its correction.
        assert_eq!(v[3], 0.0);
        // The last node's constant link gives 0.25.
        assert!(close(v[4], 0.25, 1e-6));
        // A curve past the node's maximum is held at it.
        let mut loud = line();
        loud.curves[0].keys[1].value = 3.0;
        assert_eq!(node_values(&a, &loud, 1.0)[0], 1.0);
    }

    #[test]
    fn a_line_posed_with_kept_buffers_matches_the_whole_evaluation() {
        let mut a = actor();
        let root = MasterBone {
            reference: Bone {
                name: "Chest2".into(),
                rotation: [1.0, 0.0, 0.0, 0.0],
                ..Bone::default()
            },
            ..MasterBone::default()
        };
        a.bones.insert(0, root);
        let mut anim = line();
        let bone = a.bones[1].reference.name.clone();
        anim.bone_weights = vec![(bone, 0.5)];
        let mut posed = LinePose::new(&a, &anim);
        for t in [1.0, 0.25, 0.7, 0.0] {
            posed.pose(&a, &anim, t);
            let whole = skeleton_keys(&a, &node_values(&a, &anim, t));
            assert_eq!(posed.keys().len(), whole.len());
            assert!(!whole.is_empty());
            for (kept, whole) in posed.keys().iter().zip(&whole) {
                assert_eq!(kept.name, whole.name);
                assert_eq!(kept.turn, whole.turn);
                assert_eq!(kept.place, whole.place);
            }
        }
        assert_eq!(posed.keys()[0].weight, 0.5, "the line's own weight");
    }

    #[test]
    fn a_correction_scales_a_node_down() {
        let mut a = actor();
        let mut anim = line();
        anim.curves.push(Curve {
            node: "limited".into(),
            interpolation: LINEAR,
            keys: vec![Key {
                time: 0.0,
                value: 0.8,
                ..Key::default()
            }],
        });
        a.nodes[3].links[0].parameters = vec![0.5];
        // open at 1 s is 1, a whole range: the correction is 0.5, so 0.8 → 0.4.
        let v = node_values(&a, &anim, 1.0);
        assert!(close(v[3], 0.4, 1e-6));
    }

    #[test]
    fn the_jaw_opens_with_its_node() {
        let a = actor();
        let shut = bone_poses(&a, &[0.0; 5]);
        assert_eq!(shut[0].position, [0.0, 0.0, 10.0]);
        assert!(close(shut[0].rotation[0], 1.0, 1e-6));
        let open = bone_poses(&a, &[1.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(close(open[0].position[2], 8.0, 1e-6));
        // The full pose: a quarter turn about X.
        assert!(close(
            open[0].rotation[0],
            std::f32::consts::FRAC_1_SQRT_2,
            1e-5
        ));
        assert!(close(
            open[0].rotation[1],
            std::f32::consts::FRAC_1_SQRT_2,
            1e-5
        ));
        let half = bone_poses(&a, &[0.5, 0.0, 0.0, 0.0, 0.0]);
        assert!(close(half[0].position[2], 9.0, 1e-6));
        let angle = 2.0 * half[0].rotation[0].clamp(-1.0, 1.0).acos().to_degrees();
        assert!(close(angle, 45.0, 1.0), "{angle}");
    }

    #[test]
    fn a_body_type_names_its_actor() {
        assert_eq!(actor_path("bmaf"), "/resources/server/facefx/bmaf_base.fxa");
    }

    /// A set of animations, by name only.
    fn named(names: &[&str]) -> AnimSet {
        AnimSet {
            groups: vec![Group {
                name: "Default".into(),
                anims: names
                    .iter()
                    .map(|n| Anim {
                        name: (*n).into(),
                        ..Anim::default()
                    })
                    .collect(),
            }],
            ..AnimSet::default()
        }
    }

    #[test]
    fn a_line_finds_its_animation() {
        let set = named(&["cnv_a_b_3_m", "cnv_a_b_4_m", "line_9"]);
        // By the sound's own name, and by a voice entry that was not the one
        // the bank resolved.
        assert_eq!(
            set.line(4, "cnv_a_b_4_m.wem", &[])
                .anim
                .map(|a| a.name.as_str()),
            Some("cnv_a_b_4_m")
        );
        assert_eq!(
            set.line(3, "", &["cnv_a_b_3_f.wem".to_string()])
                .anim
                .map(|a| a.name.as_str()),
            Some("cnv_a_b_3_m")
        );
        // By the node's number, when no sound names one.
        assert_eq!(
            set.line(9, "elsewhere_9_m.wem", &[])
                .anim
                .map(|a| a.name.as_str()),
            Some("line_9")
        );
        // Nothing matches: no face for this line, and it is not guessed at.
        let nothing = set.line(77, "nothing.wem", &[]);
        assert!(nothing.anim.is_none());
        assert!(!nothing.ambiguous());
        // One animation is unambiguous, whatever the sound says.
        let one = named(&["only"]);
        assert_eq!(
            one.line(5, "other.wem", &[]).anim.map(|a| a.name.as_str()),
            Some("only")
        );
        assert!(AnimSet::default().line(1, "", &[]).anim.is_none());
    }

    #[test]
    fn a_node_is_whole_field_of_a_name() {
        let set = named(&["cnv_a_b_13_m", "cnv_a_b_3_m"]);
        assert_eq!(
            set.line(3, "", &[]).anim.map(|a| a.name.as_str()),
            Some("cnv_a_b_3_m"),
            "node 3 must not take node 13's animation"
        );
        assert_eq!(
            set.line(13, "", &[]).anim.map(|a| a.name.as_str()),
            Some("cnv_a_b_13_m")
        );
        let set = named(&["line_1", "line_10", "line_21"]);
        for node in [1, 10, 21] {
            assert_eq!(
                set.line(node, "", &[]).anim.map(|a| a.name.as_str()),
                Some(format!("line_{node}").as_str()),
                "node {node}"
            );
        }
    }

    #[test]
    fn a_sound_names_its_animation_before_a_number_does() {
        // Node 3 alone matches both; the sound's own name settles it.
        let set = named(&["other_3_m", "cnv_a_b_3_m"]);
        let line = set.line(3, "cnv_a_b_3_m.wem", &[]);
        assert_eq!(line.anim.map(|a| a.name.as_str()), Some("cnv_a_b_3_m"));
        assert!(!line.ambiguous());
        // A longer word is not the same name: `_3_mm` is not `_3_m`.
        let set = named(&["cnv_a_b_3_mm", "cnv_a_b_3_m"]);
        assert_eq!(
            set.line(3, "cnv_a_b_3_m.wem", &[])
                .anim
                .map(|a| a.name.as_str()),
            Some("cnv_a_b_3_m")
        );
    }

    #[test]
    fn several_matches_are_named_not_chosen() {
        let set = named(&["cnv_a_b_3_m", "line_3"]);
        let line = set.line(3, "", &[]);
        assert!(line.anim.is_none());
        assert!(line.ambiguous());
        assert_eq!(line.matched, ["cnv_a_b_3_m", "line_3"]);
        // A sound that names one of them resolves the set.
        assert_eq!(
            set.line(3, "cnv_a_b_3_m.wem", &[])
                .anim
                .map(|a| a.name.as_str()),
            Some("cnv_a_b_3_m")
        );
    }

    #[test]
    fn only_the_bones_a_head_has_are_posed() {
        let track = |node: &str| Track {
            node: node.into(),
            positions: Vec::new(),
            orientations: Vec::new(),
        };
        let (played, missing) = into_bones(
            vec![track("fc_jaw"), track("fc_brow"), track("fc_eye")],
            &["fc_jaw".to_string(), "fc_eye".to_string()],
        );
        assert_eq!(
            played.iter().map(|t| t.node.as_str()).collect::<Vec<_>>(),
            ["fc_jaw", "fc_eye"]
        );
        assert_eq!(missing, ["fc_brow"]);
    }

    #[test]
    fn bake_keys_the_face_bones() {
        let a = actor();
        let anim = line();
        let tracks = bake(
            &a,
            &anim,
            30.0,
            FaceSpace {
                swap_yz: false,
                scale: 0.01,
            },
        );
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].node, "fc_jaw");
        assert_eq!(tracks[0].positions.len(), 61);
        // At 1 s the jaw is 2 units down: −0.02 m as an offset.
        let (time, offset) = tracks[0].positions[30];
        assert!(close(time, 1.0, 1e-5));
        assert!(close(offset[2], -0.02, 1e-6));
        let swapped = bake(
            &a,
            &anim,
            30.0,
            FaceSpace {
                swap_yz: true,
                scale: 0.01,
            },
        );
        assert!(close(swapped[0].positions[30].1[1], -0.02, 1e-6));
    }
}
