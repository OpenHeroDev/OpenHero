//! Stages (`stg.` game objects): the camera and actor marks a conversation
//! scene is filmed from.
//!
//! A stage's camera marks give a shot's angle and placement (a position,
//! three rotation angles, a field of view, and the actors it frames); its
//! actor marks give where each speaker stands and which way it faces. Both
//! are relative to the stage's own origin and in SWTOR's own axes, and
//! `swtor_prep::camera` turns them into shots.
//!
//! A camera's *movement* is not in the stage: a line of the conversation
//! says which mark to cut to and which to pan to, over how many seconds.
//! `swtor_prep::camera::move_clip` builds the keys once that is read.
//!
//! No field id for a stage is known yet and the format is undocumented, so
//! this reader finds marks by their shape rather than by id:
//!
//! - A mark is an object (a map's value, or an item of a list) holding its
//!   place, in one of two shapes: the format's own three-float value
//!   (`Value::Vec3`, type 0x12), or three plain floats in a row. Which one
//!   matched is reported in [`Mark::place`].
//! - Its rotation is a second three-float value, unless that value is
//!   (1, 1, 1) or outside any angle's range, which reads as a scale instead.
//!   A mark whose place is three plain floats takes a rotation from the next
//!   three only when six or more floats run together, so a place, a field of
//!   view and a duration in a row are not read as a turn.
//! - A camera's field of view is a single float from [`FOV_MIN`] to
//!   [`FOV_MAX`] degrees; conversation shots use 12–25. Every other float is
//!   kept in [`Mark::numbers`], in field order and unread: a mark's extra
//!   floats are one of the stage's open questions, and a transition time is
//!   as likely as anything.
//! - A mark's name is the key it sits under, else a name-shaped string
//!   inside it (`CAM1`, `NPC1`, `PC1`, `AUTO3`). Its kind comes from that
//!   name, and for an unnamed mark from whether it has a field of view.
//! - The actor names a camera frames are the name-shaped strings inside it;
//!   references inside it are kept as well ([`Mark::frames_refs`]), as a
//!   framing list may hold those instead of names.
//!
//! [verify] each of those on a real stage. `cargo run -p swtor_prep
//! --example stage_check -- <name>` prints a stage's marks, and when none are
//! found, the stage's fields so the shapes can be corrected.

use crate::gom::fields::{Field, Fields, Value};

/// The narrowest float taken for a field of view, in degrees.
pub const FOV_MIN: f32 = 10.0;
/// The widest float taken for a field of view, in degrees.
pub const FOV_MAX: f32 = 120.0;

/// Verified GOM field ids on live `stg.` records (`pc_npccc_i_frame`,
/// `ship_droid_intro`, and sibling stages).
pub const CAMERAS_MAP: u64 = 0x4000_0005_ac0a_2391;
pub const ACTORS_MAP: u64 = 0x4000_0005_ac0a_2392;
pub const AUTOS_MAP: u64 = 0x4000_0005_ac0a_2393;
pub const MARK_POSITION: u64 = 0x4000_0001_6650_8c3a;
pub const MARK_ROTATION: u64 = 0x4000_0001_6650_8c3b;
pub const MARK_NAME: u64 = 0x4000_0001_6650_8c3d;
/// An actor mark's stand-in spec: body type, scale and default NPC record
/// (`bms,0.1,npp.npc.default.bms`).
pub const MARK_ACTOR: u64 = 0x4000_0001_a3c9_da77;
/// The animation an actor plays while it stands on a mark
/// (`holocall.talk_loop` for the player holding a holocom).
pub const MARK_ACTION: u64 = 0x4000_0001_a3c9_da33;
pub const CAM_PRIMARY: u64 = 0x4000_0001_be54_e5a1;
pub const CAM_SECONDARY: u64 = 0x4000_0001_be54_e5a2;
/// A camera's depth of field: how far in front of the focus and how far beyond
/// it the blur reaches its strongest, the distance in focus, the strongest
/// blur, and the seconds the change takes. The game's stage script reads these
/// fields under those names and hands them on in this order.
pub const CAM_FOCUS_NEAR: u64 = 0x4000_0001_be54_e5a3;
pub const CAM_FOCUS_FAR: u64 = 0x4000_0001_be54_e5a4;
pub const CAM_FOCUS_DEPTH: u64 = 0x4000_0001_be54_e5a5;
pub const CAM_FOCUS_BLUR: u64 = 0x4000_0005_1d46_49be;
pub const CAM_FOCUS_SECONDS: u64 = 0x4000_0005_1d46_49bf;
/// The five depth of field fields. The `cam.auto.` templates hold them too.
pub const CAM_FOCUS_FIELDS: [u64; 5] = [
    CAM_FOCUS_NEAR,
    CAM_FOCUS_FAR,
    CAM_FOCUS_DEPTH,
    CAM_FOCUS_BLUR,
    CAM_FOCUS_SECONDS,
];
pub const CAM_FOV: u64 = 0x4000_0001_be54_e5a6;
pub const CAM_SHOT_TYPE: u64 = 0x4000_0001_c44a_c696;
pub const AUTO_SUBJECT: u64 = 0x4000_0001_bc16_dc6e;
pub const AUTO_OTHER: u64 = 0x4000_0001_bc16_dc6f;
pub const AUTO_MIRRORED: u64 = 0x4000_0001_bc16_dc70;
pub const AUTO_TEMPLATE: u64 = 0x4000_0001_bc16_dc71;
pub const AUTO_NAME: u64 = 0x4000_0001_bc16_dc96;

/// An auto-camera entry on a stage (`AUTO1`, ...): links a pair of actor
/// marks to a `cam.auto.*` template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoCamera {
    pub name: String,
    pub subject: String,
    pub other: String,
    pub mirrored: bool,
    pub template: String,
}

/// A camera mark's depth of field as stored, in the stage's units of ten
/// metres. A record leaves out the values that are 0.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DepthOfField {
    /// How far in front of the focus the blur reaches its strongest.
    pub near: f32,
    /// How far beyond the focus the blur reaches its strongest.
    pub far: f32,
    /// The distance from the camera that is sharp.
    pub focus: f32,
    /// The strongest blur.
    pub blur: f32,
    /// How long the focus takes to get here from the last camera's.
    pub seconds: f32,
}

/// What a mark is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A camera mark (`CAM1`, ...): a shot's place, angle and field of view.
    Camera,
    /// An actor mark (`NPC1`, `PC1`, ...): where a speaker stands.
    Actor,
    /// An `AUTO` mark: a preset; which kind of mark it acts as is open
    /// (`cam.auto.*` is the lead in the plan).
    Auto,
    /// A mark-shaped object the name says nothing about and that has no
    /// field of view.
    Other,
}

/// How a mark's numbers are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// The format's own three-float value (type 0x12).
    Vector,
    /// Three plain floats in a row.
    Floats,
}

/// A mark as the stage record holds it: stage-relative, SWTOR space, with its
/// angles in the order they are stored. Which stored float is pitch, yaw and
/// roll is one of the conventions `swtor_prep::conventions` settles from a
/// stage's own data.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub name: String,
    pub kind: Kind,
    /// The shape its place is stored in.
    pub place: Shape,
    pub position: [f32; 3],
    /// The mark's rotation as stored, when the object holds one.
    pub angles: Option<[f32; 3]>,
    /// The shape its rotation is stored in, when it has one.
    pub angle_shape: Option<Shape>,
    /// A camera's field of view in degrees, when one is stored.
    pub field_of_view: Option<f32>,
    /// A camera's depth of field, when it holds any of its values.
    pub depth_of_field: Option<DepthOfField>,
    /// A camera's shot type (`CUSTOM`, `TWO_SHOT`, `OVER_THE_SHOULDER`, ...).
    pub shot_type: Option<String>,
    /// The marks this one frames, by name, as the record names them.
    pub frames: Vec<String>,
    /// References inside the mark, as stored: a framing list may hold these
    /// instead of names.
    pub frames_refs: Vec<u64>,
    /// Every other float, in field order.
    pub numbers: Vec<f32>,
    /// The scale an actor stands at on this mark, from its stand-in spec
    /// (`bms,0.1,npp.npc.default.bms`): 0.1 for the small hologram of a
    /// caller on a hand-held holocom.
    pub actor_scale: Option<f32>,
    /// The animation an actor plays on this mark (`holocall.talk_loop`).
    pub actor_action: Option<String>,
}

/// A stage's marks, and the floats that sit outside them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stage {
    pub marks: Vec<Mark>,
    /// The stage's auto-camera entries (`AUTO1`, ...), which name a speaker
    /// mark, a partner mark, and a `cam.auto.*` template.
    pub auto_cameras: Vec<AutoCamera>,
    /// The stage's own floats (outside any mark), in field order.
    pub numbers: Vec<f32>,
}

impl Stage {
    pub fn cameras(&self) -> impl Iterator<Item = &Mark> {
        self.marks.iter().filter(|m| m.kind == Kind::Camera)
    }

    pub fn actors(&self) -> impl Iterator<Item = &Mark> {
        self.marks.iter().filter(|m| m.kind == Kind::Actor)
    }

    pub fn autos(&self) -> impl Iterator<Item = &Mark> {
        self.marks.iter().filter(|m| m.kind == Kind::Auto)
    }

    /// A camera mark by name, ignoring ASCII case.
    pub fn camera(&self, name: &str) -> Option<&Mark> {
        self.cameras()
            .find(|m| m.name.eq_ignore_ascii_case(name.trim()))
    }

    /// An actor mark by name, ignoring ASCII case.
    pub fn actor(&self, name: &str) -> Option<&Mark> {
        self.actors()
            .find(|m| m.name.eq_ignore_ascii_case(name.trim()))
    }

    /// Whether the reader found no mark at all in the stage's fields.
    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }
}

/// A stage's marks from its decoded fields. An object the reader doesn't
/// recognise as a mark is walked into, so marks nested deeper are still
/// found; a stage it recognises nothing in comes back empty rather than
/// guessed at.
pub fn read(fields: &Fields) -> Stage {
    let mut stage = Stage::default();
    for field in &fields.fields {
        if field.id == AUTOS_MAP {
            collect_autos(&field.value, &mut stage.auto_cameras);
            continue;
        }
        collect(&field.value, None, &mut stage);
    }
    stage
}

fn collect_autos(value: &Value, out: &mut Vec<AutoCamera>) {
    let Value::Map(entries) = value else { return };
    for (key, val) in entries {
        let Value::Object(fields) = val else { continue };
        let str_of = |id: u64| {
            fields.iter().find_map(|f| {
                if f.id == id
                    && let Value::Str(s) = &f.value
                {
                    Some(s.trim().to_string())
                } else {
                    None
                }
            })
        };
        let key_name = match key {
            Value::Str(s) => s.trim().to_string(),
            _ => String::new(),
        };
        let name = str_of(AUTO_NAME).unwrap_or(key_name);
        let subject = str_of(AUTO_SUBJECT).unwrap_or_default();
        let other = str_of(AUTO_OTHER).unwrap_or_default();
        let template = str_of(AUTO_TEMPLATE).unwrap_or_default();
        let mirrored = fields
            .iter()
            .any(|f| f.id == AUTO_MIRRORED && matches!(f.value, Value::Bool(true)));
        if !template.is_empty() {
            out.push(AutoCamera {
                name,
                subject,
                other,
                mirrored,
                template,
            });
        }
    }
}

fn collect(value: &Value, hint: Option<String>, stage: &mut Stage) {
    match value {
        Value::Object(fields) => {
            if let Some(mark) = mark_from(fields, hint) {
                stage.marks.push(mark);
                return;
            }
            for field in fields {
                collect(&field.value, None, stage);
            }
        }
        Value::Map(entries) => {
            for (key, value) in entries {
                let hint = match key {
                    Value::Str(name) => Some(name.clone()),
                    _ => None,
                };
                collect(value, hint, stage);
            }
        }
        Value::List(items) => {
            for item in items {
                collect(item, None, stage);
            }
        }
        Value::Float(x) => stage.numbers.push(*x),
        _ => {}
    }
}

/// One of a mark's values, in field order.
#[derive(Clone, Copy)]
enum Slot {
    Vector([f32; 3]),
    Float(f32),
    Other,
}

fn mark_from(fields: &[Field], hint: Option<String>) -> Option<Mark> {
    let mut slots = Vec::with_capacity(fields.len());
    let mut names: Vec<&str> = vec![];
    let mut refs = vec![];
    for field in fields {
        match &field.value {
            Value::Vec3(v) => slots.push(Slot::Vector(*v)),
            Value::Float(x) => slots.push(Slot::Float(*x)),
            other => {
                slots.push(Slot::Other);
                note(other, &mut names, &mut refs);
            }
        }
    }
    let known_pos = fields.iter().enumerate().find_map(|(i, f)| {
        if f.id == MARK_POSITION
            && let Value::Vec3(v) = f.value
        {
            Some((i, v))
        } else {
            None
        }
    });
    let known_rot = fields.iter().enumerate().find_map(|(i, f)| {
        if f.id == MARK_ROTATION
            && let Value::Vec3(v) = f.value
        {
            Some((i, v))
        } else {
            None
        }
    });
    let has_known_mark =
        known_pos.is_some() || known_rot.is_some() || fields.iter().any(|f| f.id == MARK_NAME);

    // When a real SWTOR stage mark carries explicit position/rotation/name
    // field IDs, read them by ID so an actor standing at origin (omitted
    // `MARK_POSITION`) never misreads `MARK_ROTATION` (`[0, 180, 0]`) as a
    // 1800-metre elevation. Synthetic tests without SWTOR field IDs keep using
    // the shape heuristic below.
    let (position, place, angles, angle_shape, used) = if has_known_mark {
        let mut used = vec![false; slots.len()];
        let position = if let Some((i, v)) = known_pos {
            used[i] = true;
            v
        } else {
            [0.0; 3]
        };
        let (angles, angle_shape) = if let Some((i, v)) = known_rot {
            used[i] = true;
            (Some(v), Some(Shape::Vector))
        } else {
            (None, None)
        };
        (position, Shape::Vector, angles, angle_shape, used)
    } else {
        place_and_angles(&slots)?
    };
    // Prefer the verified `CAM_FOV` field ID over the range heuristic so depth-
    // of-field distance floats (such as `50.0`) never masquerade as FOV.
    let known_fov = fields.iter().enumerate().find_map(|(i, f)| {
        if f.id == CAM_FOV
            && let Value::Float(x) = f.value
        {
            Some((i, x))
        } else {
            None
        }
    });
    let (field_of_view, numbers) = if let Some((fov_idx, fov)) = known_fov {
        let numbers = slots
            .iter()
            .enumerate()
            .filter(|(i, _)| !used[*i] && *i != fov_idx)
            .filter_map(|(_, slot)| match slot {
                Slot::Float(x) => Some(*x),
                _ => None,
            })
            .collect();
        (Some(fov), numbers)
    } else {
        // Floats the place and the rotation didn't take are the mark's own.
        let floats: Vec<f32> = slots
            .iter()
            .enumerate()
            .filter(|(i, _)| !used[*i])
            .filter_map(|(_, slot)| match slot {
                Slot::Float(x) => Some(*x),
                _ => None,
            })
            .collect();
        let fov_at = floats.iter().position(|x| (FOV_MIN..=FOV_MAX).contains(x));
        let field_of_view = fov_at.map(|i| floats[i]);
        let numbers = floats
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != fov_at)
            .map(|(_, x)| *x)
            .collect();
        (field_of_view, numbers)
    };
    // The key the mark sits under names it; failing that, a name-shaped
    // string inside it.
    let name = match hint.filter(|h| mark_kind(h).is_some() || looks_like_mark_name(h)) {
        Some(hint) => hint,
        None => names
            .iter()
            .find(|s| mark_kind(s).is_some())
            .map(|s| (*s).to_string())
            .unwrap_or_default(),
    };
    let kind = mark_kind(&name)
        .or_else(|| field_of_view.map(|_| Kind::Camera))
        .unwrap_or(Kind::Actor);
    let frames = names
        .iter()
        .filter(|s| looks_like_mark_name(s) && **s != name)
        .map(|s| (*s).to_string())
        .collect();
    let shot_type = fields.iter().find_map(|f| {
        if f.id == CAM_SHOT_TYPE
            && let Value::Str(s) = &f.value
        {
            Some(s.trim().to_string())
        } else {
            None
        }
    });
    // An actor mark's stand-in (`bms,0.1,npp.npc.default.bms`): the body type,
    // the scale the actor stands at on this mark, and the default NPC record.
    let actor_scale = fields.iter().find_map(|f| {
        if f.id == MARK_ACTOR
            && let Value::Str(s) = &f.value
        {
            actor_spec_scale(s)
        } else {
            None
        }
    });
    let actor_action = fields.iter().find_map(|f| {
        if f.id == MARK_ACTION
            && let Value::Str(s) = &f.value
        {
            Some(s.trim().to_string()).filter(|s| !s.is_empty())
        } else {
            None
        }
    });
    Some(Mark {
        name,
        kind,
        place,
        position,
        angles,
        angle_shape,
        field_of_view,
        depth_of_field: depth_of_field(fields),
        shot_type,
        frames,
        frames_refs: refs,
        numbers,
        actor_scale,
        actor_action,
    })
}

/// A camera's depth of field, when one of its fields is stored. The fields are
/// a stage camera's or a `cam.auto.` template's.
pub fn depth_of_field(fields: &[Field]) -> Option<DepthOfField> {
    let mut out = DepthOfField::default();
    let mut found = false;
    for field in fields {
        let Value::Float(value) = field.value else {
            continue;
        };
        let slot = match field.id {
            CAM_FOCUS_NEAR => &mut out.near,
            CAM_FOCUS_FAR => &mut out.far,
            CAM_FOCUS_DEPTH => &mut out.focus,
            CAM_FOCUS_BLUR => &mut out.blur,
            CAM_FOCUS_SECONDS => &mut out.seconds,
            _ => continue,
        };
        *slot = value;
        found = true;
    }
    found.then_some(out)
}

/// The scale in an actor mark's stand-in spec (`"bfa,0.1,npp.npc.default.bfa"`
/// is 0.1), when it names one.
pub fn actor_spec_scale(spec: &str) -> Option<f32> {
    let mut parts = spec.split(',');
    let _body = parts.next()?;
    let scale: f32 = parts.next()?.trim().parse().ok()?;
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

/// Collects the names and references inside a value, without descending into
/// nested objects (which may be marks of their own).
fn note<'a>(value: &'a Value, names: &mut Vec<&'a str>, refs: &mut Vec<u64>) {
    match value {
        Value::Str(s) => names.push(s),
        Value::Ref(r) | Value::Ref2(r) => refs.push(*r),
        Value::List(items) => items.iter().for_each(|item| note(item, names, refs)),
        Value::Map(entries) => entries.iter().for_each(|(key, value)| {
            note(key, names, refs);
            note(value, names, refs);
        }),
        _ => {}
    }
}

/// A mark's place, and its rotation when one is stored, from the values in
/// field order. `used` marks the ones taken, so the rest stay the mark's own
/// floats.
type Placed = ([f32; 3], Shape, Option<[f32; 3]>, Option<Shape>, Vec<bool>);

fn place_and_angles(slots: &[Slot]) -> Option<Placed> {
    let mut used = vec![false; slots.len()];
    // A three-float value is the format's own place, wherever it sits.
    if let Some(i) = slots.iter().position(|s| matches!(s, Slot::Vector(_))) {
        let Slot::Vector(position) = slots[i] else {
            unreachable!()
        };
        used[i] = true;
        let next = slots
            .iter()
            .enumerate()
            .skip(i + 1)
            .find_map(|(k, s)| matches!(s, Slot::Vector(_)).then_some(k));
        let mut angles = None;
        let mut angle_shape = None;
        if let Some(k) = next {
            let Slot::Vector(v) = slots[k] else {
                unreachable!()
            };
            if is_angles(&v) {
                used[k] = true;
                angles = Some(v);
                angle_shape = Some(Shape::Vector);
            }
        }
        return Some((position, Shape::Vector, angles, angle_shape, used));
    }
    // No three-float value: three plain floats in a row are a place, and six
    // or more in the same run are a place and a rotation.
    let mut i = 0;
    while i < slots.len() {
        if !matches!(slots[i], Slot::Float(_)) {
            i += 1;
            continue;
        }
        let start = i;
        while i < slots.len() && matches!(slots[i], Slot::Float(_)) {
            i += 1;
        }
        let run = i - start;
        if run < 3 {
            continue;
        }
        let at = |k: usize| match slots[start + k] {
            Slot::Float(x) => x,
            _ => unreachable!(),
        };
        let position = [at(0), at(1), at(2)];
        for k in 0..3 {
            used[start + k] = true;
        }
        let mut angles = None;
        let mut angle_shape = None;
        if run >= 6 {
            let v = [at(3), at(4), at(5)];
            if is_angles(&v) {
                for k in 3..6 {
                    used[start + k] = true;
                }
                angles = Some(v);
                angle_shape = Some(Shape::Floats);
            }
        }
        return Some((position, Shape::Floats, angles, angle_shape, used));
    }
    None
}

/// Whether a second three-float value is a rotation: a scale of (1, 1, 1) is
/// not, and an angle is under a full turn twice over.
fn is_angles([x, y, z]: &[f32; 3]) -> bool {
    [*x, *y, *z] != [1.0, 1.0, 1.0] && [x, y, z].iter().all(|v| v.is_finite() && v.abs() <= 720.0)
}

/// A mark name as the game writes them: two or more letters, an optional
/// underscore, then a short number (`NPC1`, `CAM12`, `PC1`, `AUTO3`). The
/// conversation's camera instructions name their marks the same way
/// (`fmt_swtor::cnv`), so the rule lives here.
pub fn looks_like_mark_name(s: &str) -> bool {
    let s = s.trim();
    let letters = s
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '_')
        .count();
    let digits = s[letters..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .count();
    (2..=12).contains(&letters) && (1..=3).contains(&digits) && letters + digits == s.len()
}

/// What a mark's name says it is.
fn mark_kind(name: &str) -> Option<Kind> {
    let name = name.trim().to_ascii_uppercase();
    let starts = |prefix: &str| name.starts_with(prefix);
    if starts("CAM") {
        Some(Kind::Camera)
    } else if starts("AUTO") {
        Some(Kind::Auto)
    } else if starts("NPC") || starts("PC") || starts("ACT") || starts("PLR") || starts("CHAR") {
        Some(Kind::Actor)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_actor_marks_stand_in_spec_gives_its_scale() {
        assert_eq!(
            super::actor_spec_scale("bms,0.1,npp.npc.default.bms"),
            Some(0.1)
        );
        assert_eq!(
            super::actor_spec_scale("bfa,0.6,npp.npc.default.bfa"),
            Some(0.6)
        );
        assert_eq!(super::actor_spec_scale("bmn"), None);
        assert_eq!(super::actor_spec_scale("bmn,x,npp"), None);
    }

    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn mark_object(position: [f32; 3], angles: Option<[f32; 3]>, fov: Option<f32>) -> Value {
        let mut fields = vec![f(0x10, Value::Vec3(position))];
        if let Some(a) = angles {
            fields.push(f(0x11, Value::Vec3(a)));
        }
        if let Some(v) = fov {
            fields.push(f(0x12, Value::Float(v)));
        }
        Value::Object(fields)
    }

    #[test]
    fn reads_cameras_and_actors_by_shape() {
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![f(
                0x20,
                Value::Map(vec![
                    (
                        Value::Str("CAM1".into()),
                        Value::Object(vec![
                            f(0x10, Value::Vec3([0.0, -2.0, 1.7])),
                            f(0x11, Value::Vec3([-3.0, 12.0, 0.0])),
                            f(0x12, Value::Float(20.0)),
                            f(0x13, Value::List(vec![Value::Str("NPC1".into())])),
                        ]),
                    ),
                    (
                        Value::Str("NPC1".into()),
                        mark_object([0.0, 0.0, 0.0], Some([0.0, 0.0, 0.0]), None),
                    ),
                ]),
            )],
        };
        let stage = read(&fields);
        assert_eq!(stage.marks.len(), 2);
        let cam = stage.cameras().next().unwrap();
        assert_eq!(cam.name, "CAM1");
        assert_eq!(cam.place, Shape::Vector);
        assert_eq!(cam.position, [0.0, -2.0, 1.7]);
        assert_eq!(cam.angles, Some([-3.0, 12.0, 0.0]));
        assert_eq!(cam.angle_shape, Some(Shape::Vector));
        assert_eq!(cam.field_of_view, Some(20.0));
        assert_eq!(cam.frames, ["NPC1"]);
        assert!(cam.numbers.is_empty());
        let actor = stage.actors().next().unwrap();
        assert_eq!(actor.name, "NPC1");
        assert_eq!(actor.field_of_view, None);
        assert_eq!(stage.autos().count(), 0);
        assert!(!stage.is_empty());
    }

    #[test]
    fn a_scale_is_not_a_rotation_and_time_is_not_a_field_of_view() {
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![f(
                0x20,
                Value::Map(vec![(
                    Value::Str("CAM2".into()),
                    Value::Object(vec![
                        f(0x10, Value::Vec3([1.0, 2.0, 3.0])),
                        f(0x11, Value::Vec3([1.0, 1.0, 1.0])),
                        f(0x12, Value::Float(22.0)),
                        f(0x13, Value::Float(1.5)),
                        f(0x14, Value::Float(0.25)),
                    ]),
                )]),
            )],
        };
        let cam = read(&fields).cameras().next().unwrap().clone();
        assert_eq!(cam.angles, None);
        assert_eq!(cam.angle_shape, None);
        assert_eq!(cam.field_of_view, Some(22.0));
        // The move's seconds, if that is what they are, are still there.
        assert_eq!(cam.numbers, [1.5, 0.25]);
    }

    #[test]
    fn a_place_of_three_plain_floats_is_a_mark_too() {
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![f(
                0x20,
                Value::Map(vec![(
                    Value::Str("CAM4".into()),
                    Value::Object(vec![
                        f(0x10, Value::Float(1.0)),
                        f(0x11, Value::Float(2.0)),
                        f(0x12, Value::Float(3.0)),
                        f(0x13, Value::Float(10.0)),
                        f(0x14, Value::Float(-20.0)),
                        f(0x15, Value::Float(5.0)),
                        f(0x16, Value::Float(18.0)),
                    ]),
                )]),
            )],
        };
        let stage = read(&fields);
        let cam = stage.cameras().next().unwrap();
        assert_eq!(cam.place, Shape::Floats);
        assert_eq!(cam.position, [1.0, 2.0, 3.0]);
        assert_eq!(cam.angles, Some([10.0, -20.0, 5.0]));
        assert_eq!(cam.angle_shape, Some(Shape::Floats));
        // The field of view is what follows the six.
        assert_eq!(cam.field_of_view, Some(18.0));
        assert!(cam.numbers.is_empty());
    }

    #[test]
    fn a_place_and_a_field_of_view_do_not_make_a_rotation() {
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![f(
                0x20,
                Value::Map(vec![(
                    Value::Str("CAM5".into()),
                    Value::Object(vec![
                        f(0x10, Value::Float(1.0)),
                        f(0x11, Value::Float(2.0)),
                        f(0x12, Value::Float(3.0)),
                        f(0x13, Value::Float(18.0)),
                        f(0x14, Value::Float(2.5)),
                    ]),
                )]),
            )],
        };
        let stage = read(&fields);
        let cam = stage.cameras().next().unwrap();
        assert_eq!(cam.place, Shape::Floats);
        assert_eq!(cam.position, [1.0, 2.0, 3.0]);
        // Five floats in a row are a place, a field of view and a duration.
        assert_eq!(cam.angles, None);
        assert_eq!(cam.field_of_view, Some(18.0));
        assert_eq!(cam.numbers, [2.5]);
    }

    #[test]
    fn fewer_than_three_floats_are_no_place() {
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![f(
                0x20,
                Value::Object(vec![
                    f(0x10, Value::Float(1.0)),
                    f(0x11, Value::Float(2.0)),
                    f(0x12, Value::Str("CAM6".into())),
                ]),
            )],
        };
        assert!(read(&fields).is_empty());
    }

    #[test]
    fn an_unnamed_mark_takes_its_name_from_inside_and_its_kind_from_that() {
        let unnamed = Value::Object(vec![
            f(0x10, Value::Vec3([4.0, 0.0, 1.0])),
            f(0x11, Value::Float(18.0)),
            f(0x12, Value::Str("CAM9".into())),
            f(0x13, Value::Str("AUTO2".into())),
        ]);
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![f(0x20, Value::List(vec![unnamed]))],
        };
        let stage = read(&fields);
        assert_eq!(stage.marks[0].name, "CAM9");
        assert_eq!(stage.marks[0].kind, Kind::Camera);
        // Its own name is not one of the marks it frames; the other name
        // inside it might be (a preset it points at, perhaps).
        assert_eq!(stage.marks[0].frames, ["AUTO2"]);
    }

    #[test]
    fn an_object_without_a_place_is_looked_into_not_made_a_mark() {
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![f(
                0x20,
                Value::Object(vec![
                    f(0x30, Value::Str("a container".into())),
                    f(
                        0x31,
                        Value::Map(vec![(
                            Value::Int(1),
                            mark_object([2.0, 3.0, 4.0], None, None),
                        )]),
                    ),
                ]),
            )],
        };
        let stage = read(&fields);
        assert_eq!(stage.marks.len(), 1);
        // With no name and no field of view it is still a body's place.
        assert_eq!(stage.marks[0].kind, Kind::Actor);
        assert_eq!(stage.marks[0].position, [2.0, 3.0, 4.0]);
    }

    #[test]
    fn stage_level_floats_and_refs_are_kept() {
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![
                f(0x01, Value::Float(0.5)),
                f(0x02, Value::Float(3.0)),
                f(
                    0x03,
                    Value::Object(vec![
                        f(0x10, Value::Vec3([0.0; 3])),
                        f(0x11, Value::Ref(0xe000_0000_0000_00ff)),
                    ]),
                ),
            ],
        };
        let stage = read(&fields);
        assert_eq!(stage.numbers, [0.5, 3.0]);
        assert_eq!(stage.marks[0].frames_refs, [0xe000_0000_0000_00ff]);
    }

    #[test]
    fn mark_names_are_recognised() {
        assert!(looks_like_mark_name("NPC1"));
        assert!(looks_like_mark_name("CAM12"));
        assert!(looks_like_mark_name("PC_4"));
        assert!(!looks_like_mark_name("NPC"));
        assert!(!looks_like_mark_name("c2n2"));
        assert!(!looks_like_mark_name("CAM1 extra"));
        assert_eq!(mark_kind("CAM3"), Some(Kind::Camera));
        assert_eq!(mark_kind("npc2"), Some(Kind::Actor));
        assert_eq!(mark_kind("PC1"), Some(Kind::Actor));
        assert_eq!(mark_kind("AUTO5"), Some(Kind::Auto));
        assert_eq!(mark_kind("spn.x"), None);
    }

    #[test]
    fn reads_auto_cameras_and_shot_type() {
        let fields = Fields {
            header_ids: vec![],
            class: 12,
            fields: vec![
                f(
                    CAMERAS_MAP,
                    Value::Map(vec![(
                        Value::Str("CAM1".into()),
                        Value::Object(vec![
                            f(MARK_POSITION, Value::Vec3([-0.03, 0.18, 0.28])),
                            f(MARK_ROTATION, Value::Vec3([-7.1, 0.0, 0.0])),
                            f(CAM_FOV, Value::Float(40.0)),
                            f(CAM_SHOT_TYPE, Value::Str("TWO_SHOT".into())),
                        ]),
                    )]),
                ),
                f(
                    AUTOS_MAP,
                    Value::Map(vec![(
                        Value::Str("AUTO2".into()),
                        Value::Object(vec![
                            f(AUTO_SUBJECT, Value::Str("PC2".into())),
                            f(AUTO_OTHER, Value::Str("NPC1".into())),
                            f(AUTO_MIRRORED, Value::Bool(true)),
                            f(
                                AUTO_TEMPLATE,
                                Value::Str("cam.auto.2-0.over_the_shoulder".into()),
                            ),
                            f(AUTO_NAME, Value::Str("AUTO2".into())),
                        ]),
                    )]),
                ),
            ],
        };
        let stage = read(&fields);
        assert_eq!(
            stage.camera("cam1").and_then(|c| c.shot_type.as_deref()),
            Some("TWO_SHOT")
        );
        assert_eq!(stage.auto_cameras.len(), 1);
        assert_eq!(stage.auto_cameras[0].name, "AUTO2");
        assert_eq!(stage.auto_cameras[0].subject, "PC2");
        assert_eq!(stage.auto_cameras[0].other, "NPC1");
        assert!(stage.auto_cameras[0].mirrored);
        assert_eq!(
            stage.auto_cameras[0].template,
            "cam.auto.2-0.over_the_shoulder"
        );
    }

    #[test]
    fn origin_actor_mark_and_explicit_cam_fov_read_by_field_id() {
        let fields = Fields {
            header_ids: vec![],
            class: 12,
            fields: vec![
                f(
                    ACTORS_MAP,
                    Value::Map(vec![(
                        Value::Str("NPC1".into()),
                        Value::Object(vec![
                            // Position omitted because actor stands at stage origin.
                            f(MARK_ROTATION, Value::Vec3([0.0, 180.0, 0.0])),
                            f(MARK_NAME, Value::Str("NPC1".into())),
                        ]),
                    )]),
                ),
                f(
                    CAMERAS_MAP,
                    Value::Map(vec![(
                        Value::Str("CAM6".into()),
                        Value::Object(vec![
                            f(MARK_POSITION, Value::Vec3([-2.15, 0.26, 0.87])),
                            f(MARK_ROTATION, Value::Vec3([-3.0, 289.5, 0.0])),
                            f(MARK_NAME, Value::Str("CAM6".into())),
                            // Depth-of-field distance float appearing before CAM_FOV.
                            f(0x4000_0001_be54_e5a4, Value::Float(50.0)),
                            f(CAM_FOV, Value::Float(14.8)),
                        ]),
                    )]),
                ),
            ],
        };
        let stage = read(&fields);
        let npc = stage.actor("NPC1").expect("origin actor mark");
        assert_eq!(npc.position, [0.0, 0.0, 0.0]);
        assert_eq!(npc.angles, Some([0.0, 180.0, 0.0]));

        let cam = stage.camera("CAM6").expect("camera mark");
        assert_eq!(cam.field_of_view, Some(14.8));
        // The far range alone is stored, so the other values are 0.
        let dof = cam.depth_of_field.expect("depth of field");
        assert_eq!((dof.far, dof.focus, dof.seconds), (50.0, 0.0, 0.0));
        assert_eq!(npc.depth_of_field, None);
    }

    #[test]
    fn a_cameras_depth_of_field_is_read_by_field_id() {
        let camera = Value::Object(vec![
            f(MARK_POSITION, Value::Vec3([0.0, 0.2, 2.0])),
            f(MARK_NAME, Value::Str("CAM1".into())),
            f(CAM_FOCUS_NEAR, Value::Float(0.1)),
            f(CAM_FOCUS_FAR, Value::Float(0.9)),
            f(CAM_FOCUS_DEPTH, Value::Float(0.15)),
            f(CAM_FOV, Value::Float(25.0)),
            f(CAM_FOCUS_BLUR, Value::Float(0.5)),
            f(CAM_FOCUS_SECONDS, Value::Float(0.8)),
        ]);
        let stage = read(&Fields {
            header_ids: vec![],
            class: 12,
            fields: vec![f(
                CAMERAS_MAP,
                Value::Map(vec![(Value::Str("CAM1".into()), camera)]),
            )],
        });
        let mark = stage.camera("CAM1").expect("camera mark");
        assert_eq!(
            mark.depth_of_field,
            Some(DepthOfField {
                near: 0.1,
                far: 0.9,
                focus: 0.15,
                blur: 0.5,
                seconds: 0.8,
            })
        );
    }

    #[test]
    fn a_camera_without_depth_of_field_fields_reads_as_none() {
        let fields = vec![
            f(MARK_NAME, Value::Str("CAM1".into())),
            f(CAM_FOV, Value::Float(25.0)),
        ];
        assert_eq!(depth_of_field(&fields), None);
        // Each of the five fields is enough by itself.
        for id in CAM_FOCUS_FIELDS {
            assert!(depth_of_field(&[f(id, Value::Float(0.5))]).is_some());
        }
    }

    #[test]
    fn an_unrecognised_stage_is_empty_not_guessed() {
        let fields = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![f(0x01, Value::Int(7))],
        };
        assert!(read(&fields).is_empty());
        let empty = Fields {
            header_ids: vec![],
            class: 9,
            fields: vec![],
        };
        assert!(read(&empty).is_empty());
    }
}
