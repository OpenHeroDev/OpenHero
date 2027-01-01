//! SWTOR's appearance records: one record for an NPC's look (an `npp.`
//! spec) and the `art/dynamic` indexes that turn its model ids into meshes
//! and materials.
//!
//! The record is shared on purpose: an NPC's `npp.` spec, the player
//! character's own choices and a restyle override all describe the same
//! thing — a body type and a list of slots, each with a model id, a
//! material index and attachment indices — so they use this one type. Only
//! the source differs, and the player's and an override's come from our
//! own data rather than the install.
//!
//! **An `npp.` record's fields** (ids from the GOM's field list):
//!
//! | field | id | holds |
//! |---|---|---|
//! | `nppBodyType` | …5952330048 | the body type, `bfn`, `bmaf`, … |
//! | `nppAppearanceSlotList` | …1694070062 | one entry per slot |
//! | `appAppearanceSlotType` | …1694070054 | the slot, as a reference to an `appSlot…` |
//! | `appAppearanceSlotModelID` | …1694070055 | model id |
//! | `appAppearanceSlotMaterialIndex` | …1694070056 | material index, -1 for none |
//! | `appAppearanceSlotAttachments` | …1694070057 | attachment indices |
//! | `appAppearanceSlotHuePrimary` | …1694070058 | the first garment hue |
//! | `appAppearanceSlotHueSecondary` | …1694070059 | the second garment hue |
//!
//! Slot entries may be embedded, or references to `appAppearanceSlot`
//! objects, so reading takes a [`Names`] lookup: it names a slot type (a
//! reference to `appSlotHead` and its like) and, for references, supplies
//! the slot's fields.
//!
//! **An index (`resources/art/dynamic/<slot>/index.xml`)** maps model ids
//! to a base mesh and material files. Its element names are the game's own
//! (`appModelIndexTemplate`, `appModelData`), so reading does not depend on
//! them: a model record is the element that holds a `.gr2` and whose
//! children do not, its model id is the number before the mesh name, and
//! each material is a `.mat` under it with the index beside it. Paths in an
//! index are relative to that index's folder.

use crate::gom::fields::{Field, Fields, Value};
use crate::mat::{MatError, read_xml};

/// `nppBodyType`: the body type an appearance is built for.
pub const BODY_TYPE: u64 = 4611686025952330048;
/// `nppAppearanceSlotList`: one entry per appearance slot.
pub const SLOT_LIST: u64 = 4611686031694070062;
/// The slot map the live game's `npp.` records use instead of the list
/// (field `0x4000000598bede70`). Each key is a slot type, as a number in
/// [`SLOT_TYPES`], and each value is a list of slot entries. An entry may
/// leave its own slot type out, because the key already gives it.
pub const SLOT_MAP: u64 = 0x4000_0005_98be_de70;
/// Reads the `appSlot` enum values from `client.gom` (`DBLB`) in 1-based order,
/// normalised through [`slot_name`]. Returns `None` if the schema cannot be
/// parsed or does not define the `appSlot` enum, in which case callers may fall
/// back to [`SLOT_TYPES`].
pub fn slot_types_from_schema(schema_bytes: &[u8]) -> Option<Vec<String>> {
    let records = crate::gom::schema::read(schema_bytes).ok()?;
    for record in &records {
        if crate::gom::schema::kind(record) != crate::gom::schema::Kind::Enum {
            continue;
        }
        let Ok(values) = crate::gom::schema::enum_values(record) else {
            continue;
        };
        if values
            .iter()
            .any(|v| v.eq_ignore_ascii_case("appSlotChest"))
            && values.iter().any(|v| v.eq_ignore_ascii_case("appSlotBoot"))
        {
            return Some(values.into_iter().map(slot_name).collect());
        }
    }
    None
}

/// The game's slot types in the order of its `appSlot` enum in
/// `client.gom`, by our names for them (see [`slot_name`]). A slot type
/// stored as a number is a position in this list, counted from 1. That was
/// checked on all 14 slots of Kira Carsen's appearance: every model id is
/// found in the `art/dynamic` index of the slot this list names.
pub const SLOT_TYPES: [&str; 22] = [
    "age",
    "boot",
    "bracer",
    "chest",
    "complexion",
    "creature",
    "eyecolor",
    "face",
    "facehair",
    "facepaint",
    "hair",
    "haircolor",
    "hand",
    "head",
    "leg",
    "skincolor",
    "waist",
    "unknown",
    "garmenthue",
    "colorscheme",
    "mainhand",
    "offhand",
];
/// `appAppearanceSlotType`: the slot a slot entry describes.
const SLOT_TYPE: u64 = 4611686031694070054;
/// `appAppearanceSlotModelID`: the model id in a slot.
pub const SLOT_MODEL: u64 = 4611686031694070055;
/// `appAppearanceSlotMaterialIndex`: the material index in a slot.
const SLOT_MATERIAL: u64 = 4611686031694070056;
/// `appAppearanceSlotAttachments`: the attachment indices in a slot.
const SLOT_ATTACHMENTS: u64 = 4611686031694070057;
/// `appAppearanceSlotHuePrimary`: the first garment hue in a slot. A hue is
/// an id in `resources/art/dynamic/garmenthue/index.xml`, not a model.
const SLOT_HUE_PRIMARY: u64 = 4611686031694070058;
/// `appAppearanceSlotHueSecondary`: the second garment hue in a slot.
const SLOT_HUE_SECONDARY: u64 = 4611686031694070059;

/// What reading an appearance needs from the object database: the name of
/// a referenced object (a slot type, a body type), and for slot entries
/// held as references, their fields.
pub trait Names {
    /// The FQN a reference names, if it is in the database.
    fn name(&self, _id: u64) -> Option<String> {
        None
    }

    /// A referenced object's fields, if the caller can supply them.
    fn fields(&self, _id: u64) -> Option<Vec<Field>> {
        None
    }
}

/// One appearance slot: what goes in it, and which variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// Ours, stable: the game's slot type without its prefix, lower case
    /// (`head`, `hair`, `skincolor`, `haircolor`, `eyecolor`,
    /// `complexion`, `facepaint`, and the gear slots).
    pub slot: String,
    /// The model id the slot's index knows.
    pub model: u32,
    /// The material index in that model's entry, when it names one.
    pub material: Option<u32>,
    /// Attachment indices, resolved through the same index.
    pub attachments: Vec<u32>,
    /// Garment hue ids, the primary then the secondary. Each is a colour in
    /// the install's `garmenthue` table, which is what dyes a garment; a
    /// slot that names one wears that colour twice.
    pub hues: Vec<u32>,
}

/// One character's or NPC's look: a body type and its slots. Shared by
/// NPCs (read from `npp.` records), the player character and restyle
/// overrides, which supply the same fields from our own data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appearance {
    /// The body type the slots were built for (`bfn`, `bmaf`, …).
    pub body_type: String,
    pub slots: Vec<Slot>,
}

impl Appearance {
    /// Reads an `npp.` record's fields. Slot entries may be embedded
    /// objects or references `lookup` can resolve. A slot that lists several
    /// entries to choose from gives the first one that is not empty.
    pub fn read(fields: &Fields, lookup: &dyn Names) -> Result<Self, String> {
        Self::read_seeded(fields, lookup, None)
    }

    /// As [`Appearance::read`], for one character among many that share the
    /// record. A slot that lists several entries gives one of them, and `seed`
    /// says which. Every slot chooses on its own, and every entry is as likely
    /// as the others. An empty entry leaves the slot empty. The same seed
    /// always gives the same look.
    pub fn read_seeded(
        fields: &Fields,
        lookup: &dyn Names,
        seed: Option<u64>,
    ) -> Result<Self, String> {
        let value = field(&fields.fields, BODY_TYPE)
            .ok_or_else(|| "appearance has no body type".to_string())?;
        let body_type = body_type(value, lookup)
            .ok_or_else(|| format!("appearance body type {value:?} is not a name"))?;
        let read_entry = |key: Option<&Value>, entry: &Value| match entry {
            Value::Object(fields) => read_slot(fields, key, lookup),
            Value::Ref(id) | Value::Ref2(id) => read_slot(&referenced(lookup, *id)?, key, lookup),
            Value::Int(id) | Value::Enum(id) => {
                let id = u64::try_from(*id).map_err(|_| "negative slot reference")?;
                read_slot(&referenced(lookup, id)?, key, lookup)
            }
            other => Err(format!("appearance slot is {other:?}")),
        };
        let mut slots = vec![];
        // A record holds either the slot list or the slot map. The list's
        // entries name their own slot type; the map's keys do.
        if let Some(value) = field(&fields.fields, SLOT_LIST) {
            let items =
                list(value).ok_or_else(|| "appearance slot list is not a list".to_string())?;
            for entry in items {
                slots.extend(read_entry(None, entry)?);
            }
        } else if let Some(Value::Map(map)) = field(&fields.fields, SLOT_MAP) {
            for (at, (key, value)) in map.iter().enumerate() {
                // The map also holds a few entries keyed by large numbers
                // with empty text; they are not slots.
                let Some(items) = list(value).filter(|items| !items.is_empty()) else {
                    continue;
                };
                if let Some(seed) = seed {
                    let slot = number(key).map_or(at as u64, |n| n as u64);
                    let entry = &items[pick(seed, slot, items.len())];
                    slots.extend(read_entry(Some(key), entry)?);
                    continue;
                }
                for entry in items {
                    if let Some(slot) = read_entry(Some(key), entry)? {
                        slots.push(slot);
                        break;
                    }
                }
            }
        } else {
            return Err("appearance has no slot list".to_string());
        }
        Ok(Self { body_type, slots })
    }

    /// The slot with our name for it (`head`, `hair`, …).
    pub fn slot(&self, name: &str) -> Option<&Slot> {
        self.slots.iter().find(|slot| slot.slot == name)
    }

    /// The head slot: the model a face is built from.
    pub fn head(&self) -> Option<&Slot> {
        self.slot("head")
    }
}

/// Which of `count` choices the character with the number `seed` gets for its
/// choice number `choice`. Every choice of a character is independent of its
/// others. `count` must not be 0.
pub fn pick(seed: u64, choice: u64, count: usize) -> usize {
    let mut z = seed ^ choice.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) % count as u64) as usize
}

fn referenced(lookup: &dyn Names, id: u64) -> Result<Vec<Field>, String> {
    lookup
        .fields(id)
        .ok_or_else(|| format!("slot {id:#018x} is not readable"))
}

/// A slot type stored as an enum number, by our name for it.
fn slot_type_number(value: &Value) -> Option<String> {
    let Value::Enum(n) = value else {
        return None;
    };
    let index = usize::try_from(*n).ok()?.checked_sub(1)?;
    SLOT_TYPES.get(index).map(|name| name.to_string())
}

/// One slot entry. `key` is the slot map's key for it, used when the entry
/// does not name its own slot type.
///
/// A slot with no model id is not a mesh slot: the game stores a colour
/// slot (`age`, `skincolor`, `eyecolor`, `complexion`, `haircolor`) with a
/// hue and nothing to draw, and a body type leaves some slots empty on
/// purpose. Such an entry answers `None` rather than failing the record,
/// because one empty slot must not cost the look every other slot it has.
/// One slot from a record that is a slot on its own, such as an `ipp.`
/// item appearance (the creator's preview gear names these): `None` when it
/// has no model, or its type is not one of [`SLOT_TYPES`].
pub fn slot_record(fields: &Fields) -> Option<Slot> {
    struct NoNames;
    impl Names for NoNames {}
    read_slot(&fields.fields, None, &NoNames).ok().flatten()
}

/// Writes `slot` into a record's fields: what [`slot_record`] reads back. The
/// record's other fields stay. A slot with no hues keeps the record's own.
pub fn write_slot(fields: &mut Vec<Field>, slot: &Slot) {
    let mut set = |id: u64, kind: u8, value: Option<Value>| {
        fields.retain(|field| field.id != id);
        if let Some(value) = value {
            fields.push(Field { id, kind, value });
        }
    };
    let int = |n: &u32| Value::Int(i64::from(*n));
    let number = SLOT_TYPES.iter().position(|name| *name == slot.slot);
    set(SLOT_TYPE, 5, number.map(|at| Value::Enum(at as i64 + 1)));
    set(SLOT_MODEL, 2, Some(int(&slot.model)));
    set(SLOT_MATERIAL, 2, slot.material.as_ref().map(int));
    let attachments = slot.attachments.iter().map(int).collect();
    set(SLOT_ATTACHMENTS, 7, Some(Value::List(attachments)));
    for (id, hue) in [SLOT_HUE_PRIMARY, SLOT_HUE_SECONDARY]
        .into_iter()
        .zip(&slot.hues)
    {
        set(id, 2, Some(int(hue)));
    }
}

fn read_slot(
    fields: &[Field],
    key: Option<&Value>,
    lookup: &dyn Names,
) -> Result<Option<Slot>, String> {
    let stored = field(fields, SLOT_TYPE).or(key);
    let slot = match stored {
        Some(value) if slot_type_number(value).is_some() => slot_type_number(value).unwrap(),
        Some(value) => {
            let type_id = id_of(value).ok_or_else(|| "slot has no type".to_string())?;
            lookup
                .name(type_id)
                .map(|name| slot_name(&name))
                .unwrap_or_else(|| format!("slot{type_id}"))
        }
        None => return Err("slot has no type".to_string()),
    };
    let Some(model) = field(fields, SLOT_MODEL).and_then(number).and_then(u32_of) else {
        return Ok(None);
    };
    // Model 0 is the game's "nothing here", the same as no model at all.
    if model == 0 {
        return Ok(None);
    }
    let material = field(fields, SLOT_MATERIAL)
        .and_then(number)
        .and_then(u32_of);
    let attachments = field(fields, SLOT_ATTACHMENTS)
        .and_then(list)
        .map(|items| items.iter().filter_map(number).filter_map(u32_of).collect())
        .unwrap_or_default();
    // A garment keeps its two dye colours beside its attachments. They are
    // plain numbers naming entries in the `garmenthue` table.
    let hues = [SLOT_HUE_PRIMARY, SLOT_HUE_SECONDARY]
        .iter()
        .filter_map(|id| field(fields, *id).and_then(number).and_then(u32_of))
        .collect();
    Ok(Some(Slot {
        slot,
        model,
        material,
        attachments,
        hues,
    }))
}

/// A slot type's name without its `appSlot` prefix and separators, lower
/// case: `appSlotHairColor`, `app.slot.hair_color` and `haircolor` all
/// become `haircolor`.
pub fn slot_name(raw: &str) -> String {
    let leaf = raw.rsplit(['.', '/', '\\']).next().unwrap_or(raw);
    let lower = leaf.to_ascii_lowercase().replace('_', "");
    lower
        .strip_prefix("appslot")
        .filter(|name| !name.is_empty())
        .unwrap_or(&lower)
        .to_string()
}

/// A body type's name as the install writes it: the leaf of a reference,
/// lower case.
pub fn body_type_name(raw: &str) -> String {
    let leaf = raw.rsplit(['.', '/', '\\']).next().unwrap_or(raw);
    leaf.to_ascii_lowercase()
}

fn body_type(value: &Value, lookup: &dyn Names) -> Option<String> {
    match value {
        Value::Str(name) => Some(body_type_name(name)),
        Value::Ref(id) | Value::Ref2(id) => lookup.name(*id).map(|name| body_type_name(&name)),
        Value::Int(id) | Value::Enum(id) => {
            let id = u64::try_from(*id).ok()?;
            lookup.name(id).map(|name| body_type_name(&name))
        }
        _ => None,
    }
}

fn field(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn list(value: &Value) -> Option<&Vec<Value>> {
    match value {
        Value::List(items) => Some(items),
        _ => None,
    }
}

fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Int(n) | Value::Enum(n) => Some(*n),
        Value::Ref(id) | Value::Ref2(id) => i64::try_from(*id).ok(),
        _ => None,
    }
}

fn id_of(value: &Value) -> Option<u64> {
    match value {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        Value::Int(n) | Value::Enum(n) => u64::try_from(*n).ok(),
        _ => None,
    }
}

fn u32_of(value: i64) -> Option<u32> {
    u32::try_from(value).ok()
}

/// Why a [`Record`] could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for RecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for RecordError {}

/// A saved look: a player's own face, or a restyle for an NPC. It is the
/// shared [`Appearance`] in our own text, holding only what it changes, so
/// a restyle written over an NPC's `npp.` appearance leaves everything it
/// does not name alone. A player's record needs no base: it names its
/// `body` and every slot.
///
/// ```text
/// # What a saved face looks like. `#` starts a comment.
/// key npc.companion.sith_warrior.jaesadark   # optional: what it belongs to
/// body bfn                                   # the body type
/// slot head 1000970 1583915                  # name, model id, material index
/// slot hair 3053962 - 12,13                  # `-` for no material
/// slot chest 2041 1                          # a garment
/// hue chest 37 52                            # its dye: primary, secondary
/// remove facepaint                           # a slot this look drops
/// ```
///
/// A `hue` line dyes a slot named on an earlier `slot` line. A slot with no
/// `hue` line keeps the colours its base gives it, so a restyle that only
/// swaps a mesh does not change the NPC's own dye.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
    /// What the record belongs to, when it says (an NPC's name, a
    /// character's), for a mod's filename or a save.
    pub key: Option<String>,
    /// The body type, when the record chooses one.
    pub body: Option<String>,
    pub slots: Vec<Slot>,
    /// Slot names this look drops from its base.
    pub removals: Vec<String>,
}

impl Record {
    /// Applies the record over a base appearance: a named body type
    /// replaces the base's, a slot replaces the base's slot of the same
    /// name (or is added), and a removal always drops a slot.
    pub fn apply(&self, base: &Appearance) -> Appearance {
        let body_type = self.body.clone().unwrap_or_else(|| base.body_type.clone());
        let mut slots: Vec<Slot> = base
            .slots
            .iter()
            .filter(|slot| !self.removed(&slot.slot))
            .cloned()
            .collect();
        for slot in &self.slots {
            if self.removed(&slot.slot) {
                continue;
            }
            match slots.iter_mut().find(|s| s.slot == slot.slot) {
                Some(existing) => *existing = slot.clone(),
                None => slots.push(slot.clone()),
            }
        }
        Appearance { body_type, slots }
    }

    /// The appearance a record describes on its own: a player's face.
    pub fn appearance(&self) -> Result<Appearance, String> {
        let body_type = self
            .body
            .clone()
            .ok_or("record has no `body` line and no base to take one from")?;
        let slots = self
            .slots
            .iter()
            .filter(|slot| !self.removed(&slot.slot))
            .cloned()
            .collect();
        Ok(Appearance { body_type, slots })
    }

    /// The record as canonical text: the lines [`parse`] reads, in one
    /// order, so a saved face reads the same every time.
    pub fn write(&self) -> String {
        let mut out = String::new();
        if let Some(key) = &self.key {
            out.push_str(&format!("key {key}\n"));
        }
        if let Some(body) = &self.body {
            out.push_str(&format!("body {body}\n"));
        }
        for slot in &self.slots {
            out.push_str(&format!("slot {} {}", slot.slot, slot.model));
            if let Some(material) = slot.material {
                out.push_str(&format!(" {material}"));
            } else if !slot.attachments.is_empty() {
                out.push_str(" -");
            }
            if !slot.attachments.is_empty() {
                let list: Vec<String> = slot.attachments.iter().map(u32::to_string).collect();
                out.push_str(&format!(" {}", list.join(",")));
            }
            out.push('\n');
            if !slot.hues.is_empty() {
                let list: Vec<String> = slot.hues.iter().map(u32::to_string).collect();
                out.push_str(&format!("hue {} {}\n", slot.slot, list.join(" ")));
            }
        }
        for name in &self.removals {
            out.push_str(&format!("remove {name}\n"));
        }
        out
    }

    fn removed(&self, name: &str) -> bool {
        self.removals.iter().any(|removal| removal == name)
    }
}

/// Reads a [`Record`]: `key`, `body`, `slot` and `remove` lines, `#` to a
/// comment, blank lines ignored. Slot names lose their `appSlot` prefix as
/// an `npp.` record's do, so `appSlotHairColor` and `haircolor` are the
/// same slot.
pub fn parse(text: &str) -> Result<Record, RecordError> {
    let mut record = Record::default();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let err = |message: &str| RecordError {
            line: n + 1,
            message: message.to_string(),
        };
        let (verb, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let word =
            |what: &str| one_word(rest).ok_or_else(|| err(&format!("`{verb}` needs {what}")));
        match verb {
            "key" => record.key = Some(word("one name")?),
            "body" => record.body = Some(body_type_name(&word("one body type")?)),
            "slot" => {
                let slot = slot_line(rest).map_err(|e| err(&e))?;
                record.slots.push(slot);
            }
            "remove" => record.removals.push(slot_name(&word("a slot name")?)),
            "hue" => {
                let (name, hues) = hue_line(rest).map_err(|e| err(&e))?;
                let slot = record
                    .slots
                    .iter_mut()
                    .rev()
                    .find(|slot| slot.slot == name)
                    .ok_or_else(|| err(&format!("`hue {name}` comes before any `slot {name}`")))?;
                slot.hues = hues;
            }
            other => {
                return Err(err(&format!(
                    "unknown `{other}`; use key, body, slot, hue or remove"
                )));
            }
        }
    }
    Ok(record)
}

fn one_word(rest: &str) -> Option<String> {
    let mut parts = rest.split_whitespace();
    let only = parts.next()?;
    parts.next().is_none().then(|| only.to_string())
}

/// A `hue` line's slot name and its one or two garment hue ids.
fn hue_line(rest: &str) -> Result<(String, Vec<u32>), String> {
    let mut parts = rest.split_whitespace();
    let name = parts.next().ok_or("`hue` needs a slot name and a hue id")?;
    let hues = parts
        .map(|text| {
            text.parse::<u32>()
                .map_err(|_| format!("hue `{text}` is not a number"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if hues.is_empty() || hues.len() > 2 {
        return Err("`hue` takes a slot name and one or two hue ids".into());
    }
    Ok((slot_name(name), hues))
}

fn slot_line(rest: &str) -> Result<Slot, String> {
    let mut parts = rest.split_whitespace();
    let name = parts
        .next()
        .ok_or("`slot` needs a name, a model id and maybe a material")?;
    let text = parts.next().ok_or("`slot` needs a model id")?;
    let model = text
        .parse::<u32>()
        .map_err(|_| format!("model id `{text}` is not a number"))?;
    if model == 0 {
        return Err("model id 0 names nothing".into());
    }
    let material = match parts.next() {
        None => None,
        Some("-") => None,
        Some(text) => Some(
            text.parse::<u32>()
                .map_err(|_| format!("material `{text}` is not a number"))?,
        ),
    };
    let attachments = match parts.next() {
        None => vec![],
        Some(text) => text
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| {
                part.parse::<u32>()
                    .map_err(|_| format!("attachment `{part}` is not a number"))
            })
            .collect::<Result<Vec<_>, _>>()?,
    };
    if parts.next().is_some() {
        return Err("`slot` takes a name, a model id, a material and attachments".into());
    }
    Ok(Slot {
        slot: slot_name(name),
        model,
        material,
        attachments,
        // A later `hue` line dyes the slot. Without one the slot wears the
        // colours the NPC's own record gives it.
        hues: vec![],
    })
}

/// A resolved head: everything needed to put the game's own face on an
/// NPC (or, later, the player). Shared like [`Appearance`] itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// The body type the appearance is built for (`bfn`, `bmaf`, …).
    pub body_type: String,
    /// The head's mesh, an install path.
    pub mesh: String,
    /// The head's material, an install path, when the index names one.
    pub material: Option<String>,
    /// Attachment meshes, install paths.
    pub attachments: Vec<String>,
}

/// The head an appearance's head slot names, through an index already
/// read. An appearance with no head slot (a creature's whole model is its
/// face) says which slots it does have.
pub fn head_from(appearance: &Appearance, index: &Index) -> Result<Head, String> {
    let slot = appearance.head().ok_or_else(|| {
        format!(
            "appearance {} has no head slot (slots: {})",
            appearance.body_type,
            appearance
                .slots
                .iter()
                .map(|s| s.slot.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let slot = slot.clone();
    let mesh = index
        .mesh(slot.model)
        .ok_or_else(|| format!("head model {} is not in the head index", slot.model))?;
    let material = index.material(slot.model, slot.material);
    let attachments = slot
        .attachments
        .iter()
        .filter_map(|id| index.extra(*id))
        .collect();
    Ok(Head {
        body_type: appearance.body_type.clone(),
        mesh,
        material,
        attachments,
    })
}

/// One resolved appearance slot: the mesh its model id names in its own
/// index, with the material and attachment meshes that index gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Our name for the slot (`head`, `chest`, …).
    pub slot: String,
    /// The model id the slot names, which `mesh` was resolved from.
    pub model: u32,
    /// The slot's mesh, an install path.
    pub mesh: String,
    /// The slot's material, an install path, when its index names one.
    pub material: Option<String>,
    /// Materials the model swaps in for its own, by the model's material
    /// index, as install paths. A head keeps its eyes this way: the eyes
    /// are a group of the head's own faces, and the head's material does
    /// not draw them.
    pub overrides: Vec<(i32, String)>,
    /// Attachment meshes, install paths.
    pub attachments: Vec<String>,
    /// The model's groups that show the wearer's own skin: a revealing top's
    /// bare arms and belly, a bare foot. The material group is set when the
    /// wearer's head names a skin material for the slot, which `overrides`
    /// then holds for that group.
    pub skin_group: Option<SkinGroup>,
}

/// Which of a model's groups are bare skin, by the model's own material index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SkinGroup {
    /// The group that wears the head's skin material (`SkinMaterialIndex`).
    pub material: Option<u32>,
    /// The group that takes the wearer's skin colour (`SkinHueIndex`). It is
    /// the same group on all but five of the game's body models. That this
    /// index names the group to colour is inferred from its name and from
    /// those five models. An index without the field uses the material group.
    pub hue: Option<u32>,
}

impl SkinGroup {
    /// The same group for the material and the colour.
    pub fn both(group: u32) -> Self {
        SkinGroup {
            material: Some(group),
            hue: Some(group),
        }
    }
}

/// A whole look assembled from its slots' indexes: what to draw for each
/// slot that has a mesh, and what stopped the rest.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outfit {
    /// The body type the slots were built for (`bfn`, `bmaf`, …).
    pub body_type: String,
    /// One part per slot whose index names its model, in the record's own
    /// slot order.
    pub parts: Vec<Part>,
    /// Slots the install has no index for: colours carry no mesh, and a
    /// missing index for a gear slot is named here rather than drawn over.
    pub no_index: Vec<String>,
    /// Slots whose index exists but cannot name their model, and why.
    pub unresolved: Vec<String>,
    /// Whether the player wears it: a look made in the character creator,
    /// which can be an NPC's head on another body. Set by whoever dresses
    /// the player.
    pub player: bool,
}

/// The folder under `art/dynamic` that holds a slot's index. It is the
/// slot's own name, except for `cybernetics`. That is our slot for a
/// character's implants, which the game keeps in the facial hair index, so
/// a character can wear implants and facial hair at once.
pub fn index_folder(slot: &str) -> &str {
    match slot {
        "cybernetics" | "beard" => "facehair",
        other => other,
    }
}

/// Where an install keeps a slot's index. [verify] the folder is the slot's
/// own name for every slot an appearance names; only `head` is checked
/// against a real install so far.
pub fn index_path(slot: &str) -> String {
    format!("resources/art/dynamic/{}/index.xml", index_folder(slot))
}

/// A look assembled from the indexes the install has: each slot resolved
/// through the index whose folder is its own name. A slot with no index is
/// kept in `no_index` (a colour slot has no mesh), and one whose model its
/// index cannot name is kept in `unresolved` with the reason.
pub fn outfit_from(appearance: &Appearance, indexes: &[Index]) -> Outfit {
    let mut outfit = Outfit {
        body_type: appearance.body_type.clone(),
        ..Default::default()
    };
    for slot in &appearance.slots {
        let folder = index_folder(&slot.slot);
        let Some(index) = indexes.iter().find(|index| index.slot() == folder) else {
            outfit.no_index.push(slot.slot.clone());
            continue;
        };
        let resolved = part_from(slot, index, &appearance.body_type).or_else(|why| {
            if folder == "head"
                && let Some(face_index) = indexes.iter().find(|index| index.slot() == "face")
                && face_index.entry(slot.model).is_some()
            {
                return part_from(slot, face_index, &appearance.body_type);
            }
            Err(why)
        });
        match resolved {
            Ok(part) => outfit.parts.push(part),
            Err(why) => outfit.unresolved.push(format!("{}: {why}", slot.slot)),
        }
    }
    wear_skin(&mut outfit, appearance, indexes);
    outfit
}

/// Gives each part's bare-skin group the wearer's own skin: the skin
/// material the head names for that slot. A revealing chest or shorts are
/// one model whose second group is the arms, belly or legs; without this
/// the garment's material covers them. A slot the head names no skin for
/// keeps the model's own materials.
fn wear_skin(outfit: &mut Outfit, appearance: &Appearance, indexes: &[Index]) {
    let skins = appearance
        .slot("head")
        .and_then(|head| {
            let index = indexes.iter().find(|index| index.slot() == "head")?;
            Some(index.entry(head.model)?.skin_materials.clone())
        })
        .unwrap_or_default();
    for part in &mut outfit.parts {
        let folder = index_folder(&part.slot);
        // A head and its hair take the skin colour by their own rules.
        if matches!(folder, "head" | "face" | "hair" | "facehair") {
            continue;
        }
        let Some(groups) = indexes
            .iter()
            .find(|index| index.slot() == folder)
            .and_then(|index| index.entry(part.model))
            .and_then(|entry| entry.skin_material)
        else {
            continue;
        };
        let skin = groups.material.and_then(|group| {
            let (_, file) = skins
                .iter()
                .find(|(slot, _)| slot.eq_ignore_ascii_case(folder))?;
            Some((group, for_body_type(&path("", file), &appearance.body_type)))
        });
        // The garment's own material covers a group the head has no skin for,
        // and that material keeps its colours.
        let hue = groups
            .hue
            .filter(|hue| skin.is_some() || groups.material != Some(*hue));
        let material = skin.map(|(group, skin)| {
            part.overrides.retain(|(at, _)| *at != group as i32);
            part.overrides.push((group as i32, skin));
            group
        });
        if material.is_some() || hue.is_some() {
            part.skin_group = Some(SkinGroup { material, hue });
        }
    }
}

/// One slot through one index: its mesh, material and attachments. Some
/// models are only their attachments, such as an implant or a beard built
/// from chops, a goatee and a moustache. Their part's mesh is empty, and a
/// slot that names none of their attachments cannot be drawn.
fn part_from(slot: &Slot, index: &Index, body_type: &str) -> Result<Part, String> {
    let entry = index
        .entry(slot.model)
        .ok_or_else(|| format!("model {} is not in its index", slot.model))?;
    let fill = |path: String| for_body_type(&path, body_type);
    let mesh = if entry.mesh.is_empty() {
        if slot.attachments.is_empty() {
            return Err(format!(
                "model {} is made of attachments, and the slot names none",
                slot.model
            ));
        }
        String::new()
    } else {
        fill(path(&index.folder, &entry.mesh))
    };
    Ok(Part {
        slot: slot.slot.clone(),
        model: slot.model,
        mesh,
        material: index.material(slot.model, slot.material).map(fill),
        overrides: index
            .overrides(slot.model)
            .into_iter()
            .map(|(at, path)| (at, fill(path)))
            .collect(),
        attachments: slot
            .attachments
            .iter()
            .filter_map(|id| index.extra(*id))
            .map(fill)
            .collect(),
        skin_group: None,
    })
}

/// One model in an `art/dynamic` index: its mesh and the materials that
/// variant can take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub model: u32,
    /// The mesh file, relative to the index's folder.
    pub mesh: String,
    /// Material index and file, relative to the index's folder. The file
    /// is empty when the entry names a material index but no `.mat`.
    pub materials: Vec<(u32, String)>,
    /// Materials the model swaps in for one of its own, by the model's own
    /// material index, as files relative to the index's folder.
    pub overrides: Vec<(i32, String)>,
    /// The material indexes of the model's groups that are bare skin
    /// (`SkinMaterialIndex` and `SkinHueIndex`; -1 is none).
    pub skin_material: Option<SkinGroup>,
    /// A head's skin for each body slot (`CustomData/SkinMaterials`): what
    /// a garment's skin group wears on this head's body, as files.
    pub skin_materials: Vec<(String, String)>,
}

/// An `art/dynamic/<slot>/index.xml`: model ids to meshes and materials.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    /// The folder the index sits in, as an install path
    /// (`resources/art/dynamic/head`).
    pub folder: String,
    pub entries: Vec<IndexEntry>,
    /// The extra pieces an asset can wear, by the id an appearance's slot
    /// names them with: a chest's hood, backpack and shoulder plates. They
    /// are written as `<Attachment id="…" filename="…">` under the asset
    /// they belong to, not as models of their own, which is why an index's
    /// entries never answer for them.
    pub attachments: Vec<(u32, String)>,
}

impl Index {
    /// Reads an index's XML. `folder` is where it sits, which is what its
    /// relative paths are relative to.
    pub fn read(folder: &str, xml: &str) -> Result<Self, MatError> {
        let root = read_xml(xml)?;
        Ok(Self::read_element(folder, &root))
    }

    /// Reads an `index.xml` from an already-parsed XML tree.
    pub fn read_element(folder: &str, root: &crate::mat::Element) -> Self {
        let folder = folder.trim_end_matches('/').to_ascii_lowercase();
        let mut found: Vec<IndexEntry> = vec![];
        collect(root, &mut vec![], &mut found);
        attachment_only(root, &mut found);
        let mut entries: Vec<IndexEntry> = Vec::with_capacity(found.len());
        let mut seen_models = std::collections::HashSet::with_capacity(found.len());
        for entry in found {
            if seen_models.insert(entry.model) {
                entries.push(entry);
            }
        }
        let mut attachments = vec![];
        attachment_attributes(root, &mut attachments);
        // An asset's attachment list is written under every asset that can
        // take it, so the same id arrives more than once.
        let mut seen = std::collections::HashSet::new();
        attachments.retain(|(id, _)| seen.insert(*id));
        Self {
            folder,
            entries,
            attachments,
        }
    }

    /// The install path of an attachment piece: what a slot's attachment id
    /// names. `None` when the index has no such id.
    pub fn attachment(&self, id: u32) -> Option<String> {
        let file = self
            .attachments
            .iter()
            .find(|(at, _)| *at == id)
            .map(|(_, file)| file)?;
        Some(path(&self.folder, file))
    }

    /// An attachment's install path, or a model's: older indexes keep their
    /// extra pieces among the models, and an appearance does not say which.
    pub fn extra(&self, id: u32) -> Option<String> {
        self.attachment(id).or_else(|| self.mesh(id))
    }

    pub fn entry(&self, model: u32) -> Option<&IndexEntry> {
        self.entries.iter().find(|entry| entry.model == model)
    }

    /// The slot this index is for: its folder's last part (`head`).
    pub fn slot(&self) -> &str {
        self.folder.rsplit('/').next().unwrap_or(&self.folder)
    }

    /// The install path of a model's mesh. A model made only of its
    /// attachments has none.
    pub fn mesh(&self, model: u32) -> Option<String> {
        let entry = self.entry(model).filter(|entry| !entry.mesh.is_empty())?;
        Some(path(&self.folder, &entry.mesh))
    }

    /// The materials a model swaps in for its own, by the model's material
    /// index, as install paths.
    pub fn overrides(&self, model: u32) -> Vec<(i32, String)> {
        let Some(entry) = self.entry(model) else {
            return vec![];
        };
        entry
            .overrides
            .iter()
            .map(|(at, file)| (*at, path(&self.folder, file)))
            .collect()
    }

    /// The install path of a model's material: the one with `index`, or the
    /// entry's only material when it names none or the index is unknown.
    pub fn material(&self, model: u32, index: Option<u32>) -> Option<String> {
        let entry = self.entry(model)?;
        let file = match index {
            Some(wanted) => entry
                .materials
                .iter()
                .find(|(i, file)| *i == wanted && !file.is_empty())
                .map(|(_, file)| file)
                // A model with one material has no other variant to take,
                // whatever index the slot names.
                .or_else(|| {
                    (entry.materials.len() == 1).then(|| &entry.materials[0].1)
                }),
            None => entry.materials.first().map(|(_, file)| file),
        }?;
        (!file.is_empty()).then(|| path(&self.folder, file))
    }
}

/// A colour slot's table, such as `resources/art/dynamic/skincolor/index.xml`:
/// every colour the game offers for that slot, with the colour it paints on
/// the character that wears it. A colour slot carries no mesh, which is why
/// the model indexes never mention it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Colours {
    /// The folder the table sits in, as an install path
    /// (`resources/art/dynamic/skincolor`).
    pub folder: String,
    /// Each colour's id and the colour it paints, as gamma-space sRGB bytes.
    pub by_id: Vec<(u32, [u8; 3])>,
    /// Each colour's id and the file its numbers are in, as an install path
    /// (`resources/art/dynamic/garmenthue/garmenthue_bh_h01_p.xml`).
    pub files: Vec<(u32, String)>,
    /// Each colour's id and its `<ArtName>` stem, used to resolve prototype
    /// records when the install omits loose palette XML files.
    pub names: Vec<(u32, String)>,
}

impl Colours {
    /// Reads a colour table's XML. `folder` is where it sits.
    pub fn read(folder: &str, xml: &str) -> Result<Self, MatError> {
        let root = read_xml(xml)?;
        let folder = folder.trim_end_matches('/').to_ascii_lowercase();
        let mut by_id = vec![];
        colour_entries(&root, &mut by_id);
        let mut files = vec![];
        colour_files(&root, &mut files);
        let mut names = vec![];
        colour_names(&root, &mut names);
        Ok(Self {
            folder,
            by_id,
            files,
            names,
        })
    }

    /// The install path of the file that holds the numbers of the colour a
    /// slot's id names.
    pub fn file(&self, id: u32) -> Option<&str> {
        self.files
            .iter()
            .find(|(at, _)| *at == id)
            .map(|(_, path)| path.as_str())
    }

    /// The `<ArtName>` stem of the colour a slot's id names.
    pub fn art_name(&self, id: u32) -> Option<&str> {
        self.names
            .iter()
            .find(|(at, _)| *at == id)
            .map(|(_, name)| name.as_str())
    }

    /// The colour a slot's id names, as sRGB bytes.
    pub fn get(&self, id: u32) -> Option<[u8; 3]> {
        self.by_id
            .iter()
            .find(|(at, _)| *at == id)
            .map(|(_, rgb)| *rgb)
    }
}

/// Every asset in a colour table that has both an id and a colour.
fn colour_entries(element: &crate::mat::Element, out: &mut Vec<(u32, [u8; 3])>) {
    if element.name.eq_ignore_ascii_case("Asset") {
        let id = element
            .child_text("ID")
            .and_then(|text| text.trim().parse::<u32>().ok());
        let colour = below(element, "RepresentativeColor").and_then(gamma_colour);
        if let (Some(id), Some(rgb)) = (id, colour) {
            out.push((id, rgb));
        }
        return;
    }
    for child in &element.children {
        colour_entries(child, out);
    }
}

/// Every asset in a colour table that has both an id and an `<ArtName>`.
fn colour_names(element: &crate::mat::Element, out: &mut Vec<(u32, String)>) {
    if element.name.eq_ignore_ascii_case("Asset") {
        let id = element
            .child_text("ID")
            .and_then(|text| text.trim().parse::<u32>().ok());
        let name = element
            .child_text("ArtName")
            .map(str::trim)
            .filter(|name| !name.is_empty());
        if let (Some(id), Some(name)) = (id, name) {
            out.push((id, name.to_ascii_lowercase()));
        }
        return;
    }
    for child in &element.children {
        colour_names(child, out);
    }
}

/// Every asset in a colour table that has both an id and a base file, with
/// the base file as an install path.
fn colour_files(element: &crate::mat::Element, out: &mut Vec<(u32, String)>) {
    if element.name.eq_ignore_ascii_case("Asset") {
        let id = element
            .child_text("ID")
            .and_then(|text| text.trim().parse::<u32>().ok());
        let file = element
            .child_text("BaseFile")
            .filter(|file| !file.is_empty());
        if let (Some(id), Some(file)) = (id, file) {
            let file = file.replace('\\', "/");
            out.push((id, format!("resources/{}", file.trim_start_matches('/'))));
        }
        return;
    }
    for child in &element.children {
        colour_files(child, out);
    }
}

/// A dye's numbers, read from the file a colour table names for it
/// (`<Palette>` with `Hue`, `Saturation`, `Brightness`, `Contrast`,
/// `Specular` and `Metallicspecular`). These are the numbers the shader
/// moves a garment's palette map by. `None` when the file is not a palette
/// or lacks one of the four numbers.
pub fn read_dye_palette(xml: &str) -> Option<crate::mat::SurfacePalette> {
    let root = read_xml(xml).ok()?;
    if !root.name.eq_ignore_ascii_case("Palette") {
        return None;
    }
    let number = |name: &str| -> Option<f32> { root.child_text(name)?.parse().ok() };
    let colour = |name: &str| -> [f32; 3] {
        let mut out = [1.0; 3];
        if let Some(text) = root.child_text(name) {
            for (slot, part) in out.iter_mut().zip(text.split(',')) {
                if let Ok(value) = part.trim().parse() {
                    *slot = value;
                }
            }
        }
        out
    };
    let vec4 = |name: &str, default: [f32; 4]| -> [f32; 4] {
        let mut out = default;
        if let Some(text) = root.child_text(name) {
            for (slot, part) in out.iter_mut().zip(text.split(',')) {
                if let Ok(value) = part.trim().parse() {
                    *slot = value;
                }
            }
        }
        out
    };
    Some(crate::mat::SurfacePalette {
        hue: number("Hue")?,
        saturation: number("Saturation")?,
        brightness: number("Brightness")?,
        contrast: number("Contrast")?,
        specular: colour("Specular"),
        metallic_specular: colour("Metallicspecular"),
        car_paint: vec4("CarPaintColor", [0.0; 4]),
        metallic_adjust: vec4("MetallicAdjust", [0.0, 1.0, 0.0, 1.0]),
        env_map_adjust: vec4("EnvMapAdjust", [0.0, 1.0, 0.0, 1.0]),
    })
}

/// An attribute anywhere below an element: a colour sits inside
/// `<CustomData><Data RepresentativeColor="…" Precedence="…" />` under its
/// own asset, and one asset's `Data` is not another's.
fn below<'a>(element: &'a crate::mat::Element, name: &str) -> Option<&'a str> {
    if let Some(value) = element.attribute(name) {
        return Some(value);
    }
    element.children.iter().find_map(|child| below(child, name))
}

/// Three floats in gamma-space `[0, 1]`, as 8-bit sRGB bytes.
///
/// The `RepresentativeColor` entries in colour-slot indexes are generated
/// directly from the gamma-space palette shader output, so they map linearly
/// to 8-bit bytes without a second sRGB transfer function.
fn gamma_colour(value: &str) -> Option<[u8; 3]> {
    let mut out = [0u8; 3];
    let mut parts = value.split(',');
    for slot in out.iter_mut() {
        let channel: f32 = parts.next()?.trim().parse().ok()?;
        *slot = (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Some(out)
}

/// Every model record in the document: for each `.gr2` text, the nearest
/// ancestor that has a model id before it.
fn collect<'a>(
    element: &'a crate::mat::Element,
    ancestors: &mut Vec<&'a crate::mat::Element>,
    out: &mut Vec<IndexEntry>,
) {
    let own = element.text.trim();
    if own.to_ascii_lowercase().ends_with(".gr2") {
        for ancestor in ancestors.iter().rev() {
            let mut texts = vec![];
            leaves(ancestor, &mut texts);
            let Some(mesh_at) = texts.iter().position(|text| text.trim() == own) else {
                continue;
            };
            let Some(model) = texts[..mesh_at]
                .iter()
                .rev()
                .find_map(|text| text.parse::<u32>().ok())
            else {
                continue;
            };
            // The live game's indexes keep each material as attributes,
            // `<Material id="…" filename="…">`, and the slot names the id.
            // Older layouts keep the number and file as element text.
            let mut materials = vec![];
            material_attributes(ancestor, &mut materials);
            if materials.is_empty() {
                materials_below(ancestor, &mut materials);
            }
            let mut overrides = vec![];
            material_overrides(ancestor, &mut overrides);
            let (skin_material, skin_materials) = skin_fields(ancestor);
            out.push(IndexEntry {
                model,
                mesh: own.to_string(),
                materials,
                overrides,
                skin_material,
                skin_materials,
            });
            return;
        }
        return;
    }
    ancestors.push(element);
    for child in &element.children {
        collect(child, ancestors, out);
    }
    ancestors.pop();
}

/// Every `<Asset>` with an `<ID>`, no base model and at least one
/// attachment, as an entry with an empty mesh. The game builds an implant,
/// and some beards, only from attachments, so [`collect`] finds no `.gr2`
/// for them.
fn attachment_only(element: &crate::mat::Element, out: &mut Vec<IndexEntry>) {
    if element.name.eq_ignore_ascii_case("Asset") {
        let child = |name: &str| {
            element
                .children
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))
        };
        let has_attachments = child("Attachments").is_some_and(|a| {
            a.children
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case("Attachment"))
        });
        if let Some(model) = child("ID").and_then(|id| id.text.trim().parse::<u32>().ok())
            && has_attachments
            && !out.iter().any(|entry| entry.model == model)
        {
            let mut materials = vec![];
            material_attributes(element, &mut materials);
            if materials.is_empty() {
                materials_below(element, &mut materials);
            }
            let mut overrides = vec![];
            material_overrides(element, &mut overrides);
            let (skin_material, skin_materials) = skin_fields(element);
            out.push(IndexEntry {
                model,
                mesh: String::new(),
                materials,
                overrides,
                skin_material,
                skin_materials,
            });
        }
        return;
    }
    for child in &element.children {
        attachment_only(child, out);
    }
}

/// An asset's bare-skin groups (`<SkinMaterialIndex>` and `<SkinHueIndex>`, -1
/// for none) and, for a head, the skin each body slot wears
/// (`<CustomData><SkinMaterials><SkinMaterial slot="…" filename="…">`).
fn skin_fields(asset: &crate::mat::Element) -> (Option<SkinGroup>, Vec<(String, String)>) {
    let index = |name: &str| asset.child_text(name)?.trim().parse::<i32>().ok();
    let material_index = index("SkinMaterialIndex");
    let group_of = |at: Option<i32>| at.and_then(|at| u32::try_from(at).ok());
    let groups = SkinGroup {
        material: group_of(material_index),
        hue: group_of(index("SkinHueIndex").or(material_index)),
    };
    let group = (groups != SkinGroup::default()).then_some(groups);
    let skins = asset
        .child("CustomData")
        .and_then(|data| data.child("SkinMaterials"))
        .map(|list| {
            list.children
                .iter()
                .filter(|c| c.name.eq_ignore_ascii_case("SkinMaterial"))
                .filter_map(|c| {
                    Some((
                        c.attribute("slot")?.trim().to_ascii_lowercase(),
                        c.attribute("filename")?.trim().to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    (group, skins)
}

/// Every `<Attachment id="…" filename="…">` below an element: a piece an
/// asset can add, such as a chest's hood or its backpack. The id is what an
/// appearance's slot names in its attachment list.
fn attachment_attributes(element: &crate::mat::Element, out: &mut Vec<(u32, String)>) {
    for child in &element.children {
        if child.name.eq_ignore_ascii_case("Attachment")
            && let (Some(id), Some(file)) = (child.attribute("id"), child.attribute("filename"))
            && let Ok(id) = id.trim().parse::<u32>()
        {
            out.push((id, file.trim().to_string()));
        }
        attachment_attributes(child, out);
    }
}

/// Every `<MaterialOverride index="…" filename="…">` below an element:
/// a material the model swaps in for one of its own. A head keeps its eyes
/// this way, so without these the eye group is drawn with the skin. The
/// index is a material index of the model, or -1 for the group the model
/// calls `defaultMirror`: a head keeps its eyeballs there, and a creature a
/// second skin. 2,481 of the head index's overrides use -1 and 1,464 name
/// index 1, and the creature index uses -1 125 times.
fn material_overrides(element: &crate::mat::Element, out: &mut Vec<(i32, String)>) {
    for child in &element.children {
        if child.name.eq_ignore_ascii_case("MaterialOverride")
            && let (Some(index), Some(file)) =
                (child.attribute("index"), child.attribute("filename"))
            && let Ok(index) = index.trim().parse::<i32>()
        {
            out.push((index, file.trim().to_string()));
        }
        material_overrides(child, out);
    }
}

/// Every `<Material id="…" filename="…">` below an element, in order. A
/// material's `MaterialOverrides` are not materials of the model and are
/// left out.
fn material_attributes(element: &crate::mat::Element, out: &mut Vec<(u32, String)>) {
    for child in &element.children {
        if child.name.eq_ignore_ascii_case("MaterialOverrides") {
            continue;
        }
        if child.name.eq_ignore_ascii_case("Material")
            && let (Some(id), Some(file)) = (child.attribute("id"), child.attribute("filename"))
            && let Ok(id) = id.trim().parse::<u32>()
        {
            out.push((id, file.trim().to_string()));
        }
        material_attributes(child, out);
    }
}

fn leaves<'a>(element: &'a crate::mat::Element, out: &mut Vec<&'a str>) {
    let text = element.text.trim();
    if !text.is_empty() {
        out.push(text);
    }
    for child in &element.children {
        leaves(child, out);
    }
}

/// The materials of a model record: each element that holds a `.mat` and
/// the number beside it, not descending into a file element that holds the
/// `.mat` alone.
fn materials_below(element: &crate::mat::Element, out: &mut Vec<(u32, String)>) {
    let mut texts = vec![];
    leaves(element, &mut texts);
    if !texts
        .iter()
        .any(|text| text.to_ascii_lowercase().ends_with(".mat"))
    {
        return;
    }
    let mut deeper = false;
    for child in &element.children {
        let mut child_texts = vec![];
        leaves(child, &mut child_texts);
        let holds_mat = child_texts
            .iter()
            .any(|text| text.to_ascii_lowercase().ends_with(".mat"));
        if holds_mat && child_texts.len() > 1 {
            deeper = true;
            materials_below(child, out);
        }
    }
    if deeper {
        return;
    }
    let Some(at) = texts
        .iter()
        .position(|text| text.to_ascii_lowercase().ends_with(".mat"))
    else {
        return;
    };
    let index = texts
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != at)
        .find_map(|(_, text)| text.parse::<u32>().ok())
        .unwrap_or(0);
    out.push((index, texts[at].trim().to_string()));
}

/// A file an index names, as an install path. The live game's indexes
/// write paths from the resources root (`/art/dynamic/head/model/x.gr2`);
/// a path that starts with a slash, `art/` or `resources/` is read that
/// way. Any other path is relative to `folder`.
pub fn path(folder: &str, file: &str) -> String {
    let file = file.replace('\\', "/");
    let rooted = file.starts_with('/');
    let file = file.trim_start_matches('/').to_ascii_lowercase();
    if file.starts_with("resources/") {
        file
    } else if rooted || file.starts_with("art/") {
        format!("resources/{file}")
    } else {
        format!("{}/{}", folder.trim_end_matches('/'), file)
    }
}

/// A dynamic-art path with its `[bt]` and `[gen]` placeholders filled in using
/// an explicit gender flag (for example from a body's `.charspec`), falling
/// back to body-type prefix inference (`bf` / `bm`) only when `is_female` is
/// `None`.
pub fn for_body_type_with_gender(path: &str, body_type: &str, is_female: Option<bool>) -> String {
    let body_type = body_type.to_ascii_lowercase();
    let path = path.replace("[bt]", &body_type);
    let gender = match is_female {
        Some(true) => Some("f"),
        Some(false) => Some("m"),
        None if body_type.starts_with("bf") => Some("f"),
        None if body_type.starts_with("bm") => Some("m"),
        None => None,
    };
    match gender {
        Some(letter) => path.replace("[gen]", letter),
        None => path,
    }
}

/// A dynamic-art path with its placeholders filled in. The game writes one
/// file name for many characters. `[bt]` stands for the body type (`bfn`,
/// `bmn`, …), as in `boot_naked_[bt]_archetype`. `[gen]` stands for the
/// gender letter, `f` for the female body types (`bf…`) and `m` for the
/// male ones (`bm…`), as in `hair_human_non_a07_v01_[gen]`. Both were
/// checked on Kira Carsen's appearance: every filled path is in the
/// install. A body type that is neither leaves `[gen]` as written.
pub fn for_body_type(path: &str, body_type: &str) -> String {
    for_body_type_with_gender(path, body_type, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dye_file_gives_its_numbers() {
        let xml = "<Palette>
  <Brightness>-0.082199155623811748</Brightness>
  <Contrast>0.4494</Contrast>
  <Hue>0.28020000000000012</Hue>
  <Metallicspecular>0.611765, 0.921569, 1, 1</Metallicspecular>
  <Name>garmenthue_bh_h01_p</Name>
  <Saturation>0.58428276321310246</Saturation>
  <Specular>1, 0.909804, 0.666667, 1</Specular>
</Palette>";
        let palette = read_dye_palette(xml).unwrap();
        assert!((palette.hue - 0.2802).abs() < 1e-6);
        assert!((palette.saturation - 0.584_282_8).abs() < 1e-6);
        assert!((palette.brightness + 0.082_199_16).abs() < 1e-6);
        assert!((palette.contrast - 0.4494).abs() < 1e-6);
        assert_eq!(palette.specular, [1.0, 0.909804, 0.666667]);
        assert_eq!(palette.metallic_specular, [0.611765, 0.921569, 1.0]);
        assert_eq!(read_dye_palette("<Palette><Hue>1</Hue></Palette>"), None);
        assert_eq!(read_dye_palette("<Material />"), None);
    }

    #[test]
    fn a_colour_table_names_each_colours_file() {
        let xml = r#"<Assets><Asset><ID>7</ID>
<BaseFile>/art/dynamic/garmenthue/garmenthue_x.xml</BaseFile>
<CustomData><Data RepresentativeColor="0.5,0.5,0.5" /></CustomData></Asset></Assets>"#;
        let table = Colours::read("resources/art/dynamic/garmenthue", xml).unwrap();
        assert_eq!(
            table.file(7),
            Some("resources/art/dynamic/garmenthue/garmenthue_x.xml")
        );
        assert_eq!(table.file(8), None);
    }

    fn field(id: u64, value: Value) -> Field {
        Field { id, kind: 2, value }
    }

    struct Named;

    impl Names for Named {
        fn name(&self, id: u64) -> Option<String> {
            (id == 7).then(|| "appSlotHead".to_string())
        }
    }

    fn slot_entry() -> Value {
        Value::Object(vec![
            field(SLOT_TYPE, Value::Ref(7)),
            field(SLOT_MODEL, Value::Int(1_000_970)),
            field(SLOT_MATERIAL, Value::Int(1_583_915)),
            field(SLOT_ATTACHMENTS, Value::List(vec![Value::Int(12)])),
            field(SLOT_HUE_PRIMARY, Value::Int(1_000_696)),
            field(SLOT_HUE_SECONDARY, Value::Int(1_000_701)),
        ])
    }

    #[test]
    fn an_item_appearance_is_one_slot_of_its_own() {
        // `ipp.ccs.smu.feet`: a numbered slot type (2, boots), a model, a
        // material, an attachment and two dyes.
        let ipp = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                field(SLOT_TYPE, Value::Enum(2)),
                field(SLOT_MODEL, Value::Int(1_005_291)),
                field(SLOT_MATERIAL, Value::Int(1_105_588)),
                field(SLOT_ATTACHMENTS, Value::List(vec![Value::Int(1_005_292)])),
                field(SLOT_HUE_PRIMARY, Value::Int(1_000_787)),
            ],
        };
        let slot = slot_record(&ipp).unwrap();
        assert_eq!(slot.slot, "boot");
        assert_eq!(slot.model, 1_005_291);
        assert_eq!(slot.material, Some(1_105_588));
        assert_eq!(slot.attachments, vec![1_005_292]);
        let empty = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![field(SLOT_TYPE, Value::Enum(2))],
        };
        assert!(slot_record(&empty).is_none());
    }

    #[test]
    fn reads_a_body_type_and_its_slots() {
        let npp = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                field(BODY_TYPE, Value::Str("bfn".into())),
                field(SLOT_LIST, Value::List(vec![slot_entry()])),
            ],
        };
        let a = Appearance::read(&npp, &Named).unwrap();
        assert_eq!(a.body_type, "bfn");
        let head = a.head().unwrap();
        assert_eq!(head.slot, "head");
        assert_eq!(head.model, 1_000_970);
        assert_eq!(head.material, Some(1_583_915));
        assert_eq!(head.attachments, [12]);
        assert_eq!(head.hues, [1_000_696, 1_000_701]);
    }

    #[test]
    fn a_slot_with_no_model_id_is_left_out_rather_than_failing_the_look() {
        // The game stores skin colour as a slot with a hue and no mesh.
        let colour = Value::Object(vec![
            field(SLOT_TYPE, Value::Ref(7)),
            field(0x4000_0009_0000_0001, Value::Int(3)),
        ]);
        let npp = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                field(BODY_TYPE, Value::Str("bfn".into())),
                field(SLOT_LIST, Value::List(vec![colour, slot_entry()])),
            ],
        };
        let a = Appearance::read(&npp, &Named).unwrap();
        assert_eq!(a.slots.len(), 1, "{:?}", a.slots);
        assert_eq!(a.head().unwrap().model, 1_000_970);
    }

    #[test]
    fn a_missing_material_index_is_no_material() {
        let entry = Value::Object(vec![
            field(SLOT_TYPE, Value::Ref(7)),
            field(SLOT_MODEL, Value::Int(5)),
            field(SLOT_MATERIAL, Value::Int(-1)),
        ]);
        let npp = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                field(BODY_TYPE, Value::Str("bmaf".into())),
                field(SLOT_LIST, Value::List(vec![entry])),
            ],
        };
        let a = Appearance::read(&npp, &Named).unwrap();
        assert_eq!(a.head().unwrap().material, None);
        assert!(a.head().unwrap().attachments.is_empty());
    }

    #[test]
    fn an_appearance_without_a_body_type_says_so() {
        let npp = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![field(SLOT_LIST, Value::List(vec![slot_entry()]))],
        };
        assert!(
            Appearance::read(&npp, &Named)
                .unwrap_err()
                .contains("body type")
        );
    }

    #[test]
    fn slot_names_lose_their_prefix() {
        assert_eq!(slot_name("appSlotHead"), "head");
        assert_eq!(slot_name("appSlotHairColor"), "haircolor");
        assert_eq!(slot_name("app.slot.eye_color"), "eyecolor");
        assert_eq!(slot_name("head"), "head");
        assert_eq!(body_type_name("npp.body_type.bfn"), "bfn");
    }

    const INDEX: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<appModelIndexTemplate>
  <appModelData>
    <appModelSlotType>head</appModelSlotType>
    <ModelID>1000970</ModelID>
    <BaseFile>head_human_bfn_asian_a02.gr2</BaseFile>
    <Materials>
      <Material>
        <MaterialIndex>1583915</MaterialIndex>
        <File>head_human_asian_a02c01_f.mat</File>
      </Material>
      <Material>
        <MaterialIndex>1583916</MaterialIndex>
        <File>head_human_asian_a02c02_f.mat</File>
      </Material>
    </Materials>
  </appModelData>
  <appModelData>
    <ModelID>1000971</ModelID>
    <BaseFile>head_human_bfn_bald_a01.gr2</BaseFile>
    <Materials>
      <Material>
        <MaterialIndex>42</MaterialIndex>
        <File>head_human_bald_a01.mat</File>
      </Material>
    </Materials>
  </appModelData>
</appModelIndexTemplate>
"#;

    #[test]
    fn an_index_maps_model_ids_to_meshes_and_materials() {
        let index = Index::read("resources/art/dynamic/head", INDEX).unwrap();
        assert_eq!(index.entries.len(), 2);
        assert_eq!(
            index.mesh(1_000_970).unwrap(),
            "resources/art/dynamic/head/head_human_bfn_asian_a02.gr2"
        );
        assert_eq!(
            index.material(1_000_970, Some(1_583_916)).unwrap(),
            "resources/art/dynamic/head/head_human_asian_a02c02_f.mat"
        );
        // An index the entry does not carry falls back to its only material.
        assert_eq!(
            index.material(1_000_971, Some(9)).unwrap(),
            "resources/art/dynamic/head/head_human_bald_a01.mat"
        );
        // No material named: the entry's first.
        assert_eq!(
            index.material(1_000_970, None).unwrap(),
            "resources/art/dynamic/head/head_human_asian_a02c01_f.mat"
        );
        assert!(index.mesh(3).is_none());
    }

    const HEAD_INDEX: &str = r#"<appModelIndexTemplate>
  <appModelData>
    <ModelID>1000970</ModelID>
    <BaseFile>head_human_bfn_asian_a02.gr2</BaseFile>
    <Materials>
      <Material>
        <MaterialIndex>1583915</MaterialIndex>
        <File>head_human_asian_a02c01_f.mat</File>
      </Material>
    </Materials>
  </appModelData>
  <appModelData>
    <ModelID>3053962</ModelID>
    <BaseFile>hair_human_bfn_a01.gr2</BaseFile>
  </appModelData>
</appModelIndexTemplate>
"#;

    fn head_appearance() -> Appearance {
        Appearance {
            body_type: "bfn".into(),
            slots: vec![Slot {
                slot: "head".into(),
                model: 1_000_970,
                material: Some(1_583_915),
                attachments: vec![3_053_962],
                hues: vec![],
            }],
        }
    }

    #[test]
    fn a_head_slot_resolves_to_its_mesh_and_material() {
        let index = Index::read("resources/art/dynamic/head", HEAD_INDEX).unwrap();
        let head = head_from(&head_appearance(), &index).unwrap();
        assert_eq!(head.body_type, "bfn");
        assert_eq!(
            head.mesh,
            "resources/art/dynamic/head/head_human_bfn_asian_a02.gr2"
        );
        assert_eq!(
            head.material.unwrap(),
            "resources/art/dynamic/head/head_human_asian_a02c01_f.mat"
        );
        assert_eq!(
            head.attachments,
            ["resources/art/dynamic/head/hair_human_bfn_a01.gr2"]
        );
    }

    #[test]
    fn a_colour_table_gives_the_colour_each_id_paints() {
        // A colour slot has no mesh: its table writes `RepresentativeColor`
        // directly in gamma space `[0, 1]`, and the record names the colour by id.
        let table = Colours::read(
            "resources/art/dynamic/skincolor",
            r#"<Assets><Asset>
                 <ID>7</ID>
                 <ArtName>skincolor_sith_non_h06_p</ArtName>
                 <CustomData>
                   <Data RepresentativeColor="0.24751955486251478,0.17063224412236433,0.14901691862696684" Precedence="006" ColorSortOrder="000" />
                 </CustomData>
               </Asset><Asset>
                 <ID>8</ID>
                 <ArtName>skincolor_nautolan_pc_h01_p</ArtName>
               </Asset></Assets>"#,
        )
        .unwrap();
        assert_eq!(table.get(7), Some([63, 44, 38]));
        assert_eq!(table.art_name(7), Some("skincolor_sith_non_h06_p"));
        assert_eq!(table.art_name(8), Some("skincolor_nautolan_pc_h01_p"));
        // An asset with no colour, and an id the table does not have.
        assert_eq!(table.get(8), None);
        assert_eq!(table.get(9), None);
    }

    #[test]
    fn an_index_keeps_the_attachment_pieces_a_slot_can_wear() {
        // A chest index writes its hood as an attachment, not as a model of
        // its own, and an appearance's slot names it by that id.
        let index = Index::read(
            "resources/art/dynamic/chest",
            r#"<Assets><Asset>
                 <ID>1</ID>
                 <BaseFile>/art/dynamic/chest/model/chest_a_[bt].gr2</BaseFile>
                 <Attachments>
                   <Attachment id="7" filename="/art/dynamic/chest/model/chest_a_[bt]_hood.gr2" />
                 </Attachments>
               </Asset></Assets>"#,
        )
        .unwrap();
        assert_eq!(
            index.attachment(7).as_deref(),
            Some("resources/art/dynamic/chest/model/chest_a_[bt]_hood.gr2")
        );
        // The id is not a model, so the model lookup still knows nothing.
        assert_eq!(index.mesh(7), None);
        // But the one lookup an appearance makes finds it either way.
        assert_eq!(index.extra(7), index.attachment(7));
        assert_eq!(index.attachment(8), None);
    }

    #[test]
    fn a_slot_draws_the_attachment_its_index_names() {
        let index = Index::read(
            "resources/art/dynamic/chest",
            r#"<Assets><Asset>
                 <ID>1</ID>
                 <BaseFile>/art/dynamic/chest/model/chest_a_[bt].gr2</BaseFile>
                 <Attachments>
                   <Attachment id="7" filename="/art/dynamic/chest/model/chest_a_[bt]_hood.gr2" />
                 </Attachments>
               </Asset></Assets>"#,
        )
        .unwrap();
        let a = Appearance {
            body_type: "bmn".into(),
            slots: vec![Slot {
                slot: "chest".into(),
                model: 1,
                material: None,
                attachments: vec![7],
                hues: vec![],
            }],
        };
        let outfit = outfit_from(&a, &[index]);
        assert_eq!(outfit.unresolved, Vec::<String>::new());
        assert_eq!(
            outfit.parts[0].attachments,
            ["resources/art/dynamic/chest/model/chest_a_bmn_hood.gr2"]
        );
    }

    #[test]
    fn an_appearance_without_a_head_slot_names_the_slots_it_has() {
        let a = Appearance {
            body_type: "wampa".into(),
            slots: vec![Slot {
                slot: "creature".into(),
                model: 1,
                material: None,
                attachments: vec![],
                hues: vec![],
            }],
        };
        let index = Index::read("resources/art/dynamic/head", HEAD_INDEX).unwrap();
        let error = head_from(&a, &index).unwrap_err();
        assert!(error.contains("no head slot"), "{error}");
        assert!(error.contains("creature"), "{error}");
    }

    #[test]
    fn a_head_the_index_does_not_know_is_an_error() {
        let mut a = head_appearance();
        a.slots[0].model = 42;
        let index = Index::read("resources/art/dynamic/head", HEAD_INDEX).unwrap();
        let error = head_from(&a, &index).unwrap_err();
        assert!(error.contains("42"), "{error}");
    }

    const PLAYER: &str = "# my face\nbody bfn\nslot head 1000970 1583915\nslot hair 3053962 3053940\nslot skincolor 1001053\n";

    const RESTYLE: &str = "key npc.companion.sith_warrior.jaesadark\nslot head 1000971 -\nslot hair 42 7 12,13\nremove facepaint\n";

    #[test]
    fn a_player_record_is_an_appearance_on_its_own() {
        let record = parse(PLAYER).unwrap();
        assert_eq!(record.key, None);
        let a = record.appearance().unwrap();
        assert_eq!(a.body_type, "bfn");
        assert_eq!(a.slots.len(), 3);
        assert_eq!(a.head().unwrap().model, 1_000_970);
    }

    #[test]
    fn a_restyle_changes_only_what_it_names() {
        let base = Appearance {
            body_type: "bfn".into(),
            slots: vec![
                Slot {
                    slot: "head".into(),
                    model: 5,
                    material: Some(6),
                    attachments: vec![],
                    hues: vec![],
                },
                Slot {
                    slot: "hair".into(),
                    model: 7,
                    material: None,
                    attachments: vec![],
                    hues: vec![],
                },
                Slot {
                    slot: "facepaint".into(),
                    model: 8,
                    material: None,
                    attachments: vec![],
                    hues: vec![],
                },
            ],
        };
        let record = parse(RESTYLE).unwrap();
        assert_eq!(
            record.key.as_deref(),
            Some("npc.companion.sith_warrior.jaesadark")
        );
        let a = record.apply(&base);
        assert_eq!(a.body_type, "bfn", "no body line keeps the base's");
        assert_eq!(a.slots.len(), 2, "facepaint is removed");
        let head = a.slot("head").unwrap();
        assert_eq!((head.model, head.material), (1_000_971, None));
        assert_eq!(a.slot("hair").unwrap().attachments, [12, 13]);
        assert!(a.slot("facepaint").is_none());
    }

    #[test]
    fn a_record_can_change_the_body_type() {
        let base = Appearance {
            body_type: "bfn".into(),
            slots: vec![],
        };
        let a = parse("body bmn\n").unwrap().apply(&base);
        assert_eq!(a.body_type, "bmn");
    }

    #[test]
    fn a_record_takes_a_slot_name_with_or_without_its_prefix() {
        let record = parse("slot appSlotHairColor 5\nremove appSlotFacePaint\n").unwrap();
        assert_eq!(record.slots[0].slot, "haircolor");
        assert_eq!(record.removals, ["facepaint"]);
    }

    #[test]
    fn a_written_record_reads_back_the_same() {
        for text in [PLAYER, RESTYLE, "slot head 5 - 1,2\n"] {
            let record = parse(text).unwrap();
            assert_eq!(parse(&record.write()).unwrap(), record, "{text}");
        }
    }

    #[test]
    fn a_bad_line_names_its_number() {
        let error = parse("body bfn\nslot head\n").unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.to_string().contains("model id"), "{error}");
        assert!(
            parse("slot head x\n")
                .unwrap_err()
                .to_string()
                .contains("not a number")
        );
        assert!(
            parse("paint red\n")
                .unwrap_err()
                .to_string()
                .contains("unknown `paint`")
        );
        assert!(
            parse("slot head 5 6 7,eight\n")
                .unwrap_err()
                .to_string()
                .contains("attachment")
        );
    }

    #[test]
    fn a_hue_line_dyes_its_slot_and_survives_a_write() {
        let record =
            parse("body bfn\nslot chest 2041 1\nhue chest 37 52\nslot leg 9\nhue leg 4\n").unwrap();
        assert_eq!(record.slots[0].hues, [37, 52]);
        assert_eq!(record.slots[1].hues, [4]);
        assert_eq!(parse(&record.write()).unwrap(), record);
        let early = parse("hue chest 37\nslot chest 2041\n").unwrap_err();
        assert!(early.to_string().contains("before any"), "{early}");
        assert!(parse("slot chest 1\nhue chest 1 2 3\n").is_err());
    }

    #[test]
    fn a_player_record_without_a_body_says_so() {
        let error = parse("slot head 5\n").unwrap().appearance().unwrap_err();
        assert!(error.contains("body"), "{error}");
    }

    #[test]
    fn an_outfit_resolves_every_slot_through_its_own_index() {
        let head = Index::read("resources/art/dynamic/head", HEAD_INDEX).unwrap();
        let chest = Index::read(
            "resources/art/dynamic/chest",
            r#"<appModelIndexTemplate>
  <appModelData>
    <ModelID>4001</ModelID>
    <BaseFile>chest_human_bfn_a01.gr2</BaseFile>
    <Materials>
      <Material>
        <MaterialIndex>77</MaterialIndex>
        <File>chest_human_bfn_a01.mat</File>
      </Material>
    </Materials>
  </appModelData>
</appModelIndexTemplate>"#,
        )
        .unwrap();
        let appearance = Appearance {
            body_type: "bfn".into(),
            slots: vec![
                Slot {
                    slot: "head".into(),
                    model: 1_000_970,
                    material: Some(1_583_915),
                    attachments: vec![3_053_962],
                    hues: vec![],
                },
                Slot {
                    slot: "skincolor".into(),
                    model: 7,
                    material: None,
                    attachments: vec![],
                    hues: vec![],
                },
                Slot {
                    slot: "chest".into(),
                    model: 4_001,
                    material: Some(77),
                    attachments: vec![],
                    hues: vec![],
                },
                Slot {
                    slot: "legs".into(),
                    model: 9,
                    material: None,
                    attachments: vec![],
                    hues: vec![],
                },
            ],
        };
        let legs = Index::read(
            "resources/art/dynamic/legs",
            r#"<appModelIndexTemplate>
  <appModelData>
    <ModelID>10</ModelID>
    <BaseFile>legs_human_bfn_a01.gr2</BaseFile>
  </appModelData>
</appModelIndexTemplate>"#,
        )
        .unwrap();
        assert_eq!(head.slot(), "head");
        let outfit = outfit_from(&appearance, &[head, chest, legs]);
        assert_eq!(outfit.body_type, "bfn");
        // Parts keep the record's slot order; a colour slot has no index.
        assert_eq!(
            outfit
                .parts
                .iter()
                .map(|p| p.slot.as_str())
                .collect::<Vec<_>>(),
            ["head", "chest"]
        );
        assert_eq!(
            outfit.parts[0].mesh,
            "resources/art/dynamic/head/head_human_bfn_asian_a02.gr2"
        );
        assert_eq!(
            outfit.parts[1].material.as_deref(),
            Some("resources/art/dynamic/chest/chest_human_bfn_a01.mat")
        );
        assert_eq!(outfit.no_index, ["skincolor"]);
        // A slot with an index but no such model is named, not dropped.
        assert_eq!(outfit.unresolved, ["legs: model 9 is not in its index"]);
        assert_eq!(index_path("chest"), "resources/art/dynamic/chest/index.xml");
    }

    #[test]
    fn index_paths_are_install_paths() {
        assert_eq!(
            path("resources/art/dynamic/head", "sub\\x.gr2"),
            "resources/art/dynamic/head/sub/x.gr2"
        );
        assert_eq!(
            path("resources/art/dynamic/head", "/resources/art/x.mat"),
            "resources/art/x.mat"
        );
    }

    #[test]
    fn an_implant_is_drawn_from_its_attachments_in_the_facial_hair_index() {
        // The live index's shape for an implant: no base model, two
        // attachments and a material.
        let xml = r#"<Assets>
  <Asset><ID>1156343</ID><ArtName>facehair_human_african_sm_cyber01</ArtName><BaseFile />
    <Attachments>
      <Attachment id="1159110" name="top" filename="/art/dynamic/facehair/model/facehair_human_[bt]_african_sm_cyber01_top.gr2" />
      <Attachment id="1159113" name="side" filename="/art/dynamic/facehair/model/facehair_human_[bt]_african_sm_cyber01_side.gr2" />
    </Attachments>
    <Materials><Material id="1006900" name="sm cyber01 u" filename="/art/shaders/materials/facehair_human_non_sm_cyber01_u.mat" /></Materials>
  </Asset>
  <Asset><ID>1000001</ID><ArtName>facehair_human_non_a01</ArtName><BaseFile>/art/dynamic/facehair/model/facehair_human_[bt]_non_a01.gr2</BaseFile><Attachments /></Asset>
</Assets>"#;
        let index = Index::read("resources/art/dynamic/facehair", xml).unwrap();
        assert_eq!(index.mesh(1156343), None, "an implant has no base model");
        assert!(index.mesh(1000001).is_some());
        assert_eq!(index_folder("cybernetics"), "facehair");
        assert_eq!(
            index_path("cybernetics"),
            "resources/art/dynamic/facehair/index.xml"
        );
        let slot = |name: &str, model: u32, attachments: Vec<u32>| Slot {
            slot: name.into(),
            model,
            material: None,
            attachments,
            hues: vec![],
        };
        let appearance = Appearance {
            body_type: "bmn".into(),
            slots: vec![
                slot("cybernetics", 1156343, vec![1159110, 1159113]),
                slot("facehair", 1000001, vec![]),
            ],
        };
        let outfit = outfit_from(&appearance, std::slice::from_ref(&index));
        assert!(outfit.unresolved.is_empty(), "{:?}", outfit.unresolved);
        assert_eq!(outfit.parts.len(), 2, "an implant and a beard together");
        let implant = &outfit.parts[0];
        assert_eq!(implant.slot, "cybernetics");
        assert!(implant.mesh.is_empty());
        assert_eq!(
            implant.attachments,
            [
                "resources/art/dynamic/facehair/model/facehair_human_bmn_african_sm_cyber01_top.gr2",
                "resources/art/dynamic/facehair/model/facehair_human_bmn_african_sm_cyber01_side.gr2",
            ]
        );
        assert_eq!(
            implant.material.as_deref(),
            Some("resources/art/shaders/materials/facehair_human_non_sm_cyber01_u.mat")
        );
        // Without its attachments, an implant cannot be drawn, and says so.
        let bare = Appearance {
            body_type: "bmn".into(),
            slots: vec![slot("cybernetics", 1156343, vec![])],
        };
        let outfit = outfit_from(&bare, std::slice::from_ref(&index));
        assert_eq!(outfit.unresolved.len(), 1);
    }

    #[test]
    fn placeholders_take_the_body_type_and_its_gender() {
        assert_eq!(
            for_body_type(
                "resources/art/dynamic/boot/model/boot_naked_[bt]_archetype.gr2",
                "bfn"
            ),
            "resources/art/dynamic/boot/model/boot_naked_bfn_archetype.gr2"
        );
        assert_eq!(
            for_body_type("hair_human_non_a07_v01_[gen].mat", "bmn"),
            "hair_human_non_a07_v01_m.mat"
        );
        assert_eq!(for_body_type("x_[gen].mat", "creature"), "x_[gen].mat");
    }

    #[test]
    fn index_paths_from_the_resources_root_stay_there() {
        assert_eq!(
            path(
                "resources/art/dynamic/head",
                "/art/dynamic/head/model/x.gr2"
            ),
            "resources/art/dynamic/head/model/x.gr2"
        );
    }

    /// The live game's index layout: the material's id and file are
    /// attributes, and a head's eye override is not one of its materials.
    #[test]
    fn index_reads_material_attributes_and_skips_overrides() {
        let xml = r#"<Assets><Asset><ID>1024446</ID>
            <BaseFile>/art/dynamic/head/model/head_human_bfn_caucasian_a04.gr2</BaseFile>
            <Materials>
              <Material id="1143211" name="DO NOT USE" filename="/art/shaders/materials/a.mat">
                <MaterialOverrides>
                  <MaterialOverride index="1" filename="/art/shaders/materials/eye.mat" />
                </MaterialOverrides>
              </Material>
              <Material id="1583115" name="c" filename="/art/shaders/materials/head_human_caucasian_a04c01_f.mat" />
            </Materials></Asset></Assets>"#;
        let index = Index::read("resources/art/dynamic/head", xml).unwrap();
        assert_eq!(
            index.mesh(1024446).as_deref(),
            Some("resources/art/dynamic/head/model/head_human_bfn_caucasian_a04.gr2")
        );
        assert_eq!(
            index.material(1024446, Some(1583115)).as_deref(),
            Some("resources/art/shaders/materials/head_human_caucasian_a04c01_f.mat")
        );
        assert_eq!(index.entry(1024446).unwrap().materials.len(), 2);
    }

    #[test]
    fn an_override_with_index_minus_one_is_kept() {
        // The short form a head uses for its eyeballs: -1, not a material
        // index. Nearly half the head index's overrides are written so.
        let xml = r#"<Assets><Asset><ID>2661577</ID>
            <BaseFile>/art/dynamic/head/model/head_bothan_bmn_a01.gr2</BaseFile>
            <Materials>
              <Material id="2661564" name="head bothan" filename="/art/shaders/materials/head_bothan_bmn_a01_v01.mat">
                <MaterialOverrides>
                  <MaterialOverride index="-1" filename="/art/shaders/materials/eye_chagrian_non_a01_c01.mat" />
                </MaterialOverrides>
              </Material>
            </Materials></Asset></Assets>"#;
        let index = Index::read("resources/art/dynamic/head", xml).unwrap();
        assert_eq!(
            index.overrides(2661577),
            vec![(
                -1,
                "resources/art/shaders/materials/eye_chagrian_non_a01_c01.mat".to_string()
            )]
        );
    }

    /// The live game's `npp.` layout: a map from slot type numbers to lists
    /// of slot entries, where an entry may leave its own type out.
    #[test]
    fn reads_the_slot_map_with_numbered_slot_types() {
        let entry = |model: i64, material: Option<i64>| {
            let mut fields = vec![field(SLOT_MODEL, Value::Int(model))];
            if let Some(m) = material {
                fields.push(field(SLOT_MATERIAL, Value::Int(m)));
            }
            Value::List(vec![Value::Object(fields)])
        };
        let record = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                field(BODY_TYPE, Value::Str("bfn".into())),
                field(
                    SLOT_MAP,
                    Value::Map(vec![
                        (Value::Enum(2), entry(1000372, Some(1145605))),
                        (Value::Enum(14), entry(1024446, Some(1583115))),
                        (Value::Int(7006995385239018265), Value::Str(String::new())),
                    ]),
                ),
            ],
        };
        struct NoNames;
        impl Names for NoNames {}
        let appearance = Appearance::read(&record, &NoNames).unwrap();
        assert_eq!(appearance.body_type, "bfn");
        let names: Vec<&str> = appearance.slots.iter().map(|s| s.slot.as_str()).collect();
        assert_eq!(names, ["boot", "head"]);
        assert_eq!(appearance.head().unwrap().model, 1024446);
        assert_eq!(appearance.head().unwrap().material, Some(1583115));
    }

    /// A record with `heads` to choose from in its head slot, and `hairs` in
    /// its hair slot. A model of 0 is an empty entry.
    fn pooled(heads: &[i64], hairs: &[i64]) -> Fields {
        let entries = |models: &[i64]| {
            let entry = |m: &i64| Value::Object(vec![field(SLOT_MODEL, Value::Int(*m))]);
            Value::List(models.iter().map(entry).collect())
        };
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                field(BODY_TYPE, Value::Str("bmn".into())),
                field(
                    SLOT_MAP,
                    Value::Map(vec![
                        (Value::Enum(11), entries(hairs)),
                        (Value::Enum(14), entries(heads)),
                    ]),
                ),
            ],
        }
    }

    #[test]
    fn a_slot_with_a_pool_gives_one_entry() {
        struct NoNames;
        impl Names for NoNames {}
        let record = pooled(&[1, 2, 3], &[0, 7, 8]);
        // Without a seed it is the first entry that is not empty.
        let plain = Appearance::read(&record, &NoNames).unwrap();
        let models: Vec<u32> = plain.slots.iter().map(|s| s.model).collect();
        assert_eq!(models, [7, 1]);
        let (mut heads, mut hairs, mut looks) = (
            std::collections::BTreeSet::new(),
            std::collections::BTreeSet::new(),
            std::collections::BTreeSet::new(),
        );
        for seed in 0..200 {
            let read = || Appearance::read_seeded(&record, &NoNames, Some(seed)).unwrap();
            let look = read();
            assert_eq!(look, read());
            assert_eq!(look.slots.iter().filter(|s| s.slot == "head").count(), 1);
            assert!(look.slots.iter().filter(|s| s.slot == "hair").count() <= 1);
            let model = |slot| look.slot(slot).map(|s| s.model);
            heads.insert(model("head"));
            hairs.insert(model("hair"));
            looks.insert((model("head"), model("hair")));
        }
        assert_eq!(heads, [Some(1), Some(2), Some(3)].into());
        // The empty entry is a choice too.
        assert_eq!(hairs, [None, Some(7), Some(8)].into());
        // The slots choose on their own, so every pair comes up.
        assert_eq!(looks.len(), 9);
    }

    #[test]
    fn a_garments_skin_group_wears_the_heads_skin() {
        let head = Index::read(
            "resources/art/dynamic/head",
            r#"<Assets><Asset><ID>1028508</ID>
            <BaseFile>/art/dynamic/head/model/head_human_bfa_caucasian_a07.gr2</BaseFile>
            <Materials><Material id="1583118" name="f" filename="/art/shaders/materials/head_f.mat" /></Materials>
            <SkinMaterialIndex>-1</SkinMaterialIndex>
            <CustomData><SkinMaterials>
              <SkinMaterial slot="chest" filename="/art/shaders/materials/chest_naked_caucasian_young_a01c01_[bt].mat" />
              <SkinMaterial slot="boot" filename="/art/shaders/materials/boot_naked_caucasian_young_a01c01_[bt].mat" />
            </SkinMaterials></CustomData></Asset></Assets>"#,
        )
        .unwrap();
        let chest = Index::read(
            "resources/art/dynamic/chest",
            r#"<Assets><Asset><ID>2777027</ID>
            <BaseFile>/art/dynamic/chest/model/chest_tightskin13_[bt]_archetype.gr2</BaseFile>
            <Materials><Material id="2769975" name="c" filename="/art/shaders/materials/catsuit_[gen].mat" /></Materials>
            <SkinMaterialIndex>1</SkinMaterialIndex></Asset></Assets>"#,
        )
        .unwrap();
        let boot = Index::read(
            "resources/art/dynamic/boot",
            r#"<Assets><Asset><ID>5</ID>
            <BaseFile>/art/dynamic/boot/model/boot_leather_[bt].gr2</BaseFile>
            <Materials><Material id="6" name="b" filename="/art/shaders/materials/boot.mat" /></Materials>
            <SkinMaterialIndex>-1</SkinMaterialIndex></Asset></Assets>"#,
        )
        .unwrap();
        assert_eq!(head.entry(1028508).unwrap().skin_materials.len(), 2);
        assert_eq!(head.entry(1028508).unwrap().skin_material, None);
        assert_eq!(
            chest.entry(2777027).unwrap().skin_material,
            Some(SkinGroup::both(1))
        );
        let slot = |name: &str, model: u32, material: u32| Slot {
            slot: name.into(),
            model,
            material: Some(material),
            attachments: vec![],
            hues: vec![],
        };
        let appearance = Appearance {
            body_type: "bfa".into(),
            slots: vec![
                slot("head", 1028508, 1583118),
                slot("chest", 2777027, 2769975),
                slot("boot", 5, 6),
            ],
        };
        let outfit = outfit_from(&appearance, &[head, chest, boot]);
        let part = |name: &str| outfit.parts.iter().find(|p| p.slot == name).unwrap();
        // The revealing top's second group is the wearer's skin.
        assert_eq!(part("chest").skin_group, Some(SkinGroup::both(1)));
        assert_eq!(
            part("chest").overrides,
            vec![(
                1,
                "resources/art/shaders/materials/chest_naked_caucasian_young_a01c01_bfa.mat".into()
            )]
        );
        // A boot with no bare skin keeps its own material.
        assert_eq!(part("boot").skin_group, None);
        assert!(part("boot").overrides.is_empty());
        assert_eq!(part("head").skin_group, None);
    }

    #[test]
    fn the_skin_colour_can_name_another_group_than_the_skin_material() {
        let index = |slot: &str, model: u32, fields: &str| {
            Index::read(
                &format!("resources/art/dynamic/{slot}"),
                &format!(
                    r#"<Assets><Asset><ID>{model}</ID>
                    <BaseFile>/art/dynamic/{slot}/model/{slot}_a_[bt].gr2</BaseFile>
                    <Materials><Material id="6" name="m" filename="/art/shaders/materials/{slot}.mat" /></Materials>
                    {fields}</Asset></Assets>"#
                ),
            )
            .unwrap()
        };
        let skins = r#"<SkinHueIndex>0</SkinHueIndex><SkinMaterialIndex>-1</SkinMaterialIndex>
            <CustomData><SkinMaterials>
              <SkinMaterial slot="hand" filename="/art/shaders/materials/hand_skin.mat" />
            </SkinMaterials></CustomData>"#;
        let indexes = [
            index("head", 1, skins),
            index(
                "chest",
                2,
                "<SkinHueIndex>0</SkinHueIndex><SkinMaterialIndex>-1</SkinMaterialIndex>",
            ),
            index(
                "hand",
                3,
                "<SkinHueIndex>-1</SkinHueIndex><SkinMaterialIndex>1</SkinMaterialIndex>",
            ),
            // The head names no skin for legs, so the garment covers them.
            index(
                "leg",
                4,
                "<SkinHueIndex>1</SkinHueIndex><SkinMaterialIndex>1</SkinMaterialIndex>",
            ),
        ];
        let slot = |name: &str, model: u32| Slot {
            slot: name.into(),
            model,
            material: Some(6),
            attachments: vec![],
            hues: vec![],
        };
        let appearance = Appearance {
            body_type: "bma".into(),
            slots: vec![
                slot("head", 1),
                slot("chest", 2),
                slot("hand", 3),
                slot("leg", 4),
            ],
        };
        let outfit = outfit_from(&appearance, &indexes);
        let part = |name: &str| outfit.parts.iter().find(|p| p.slot == name).unwrap();
        assert_eq!(part("head").skin_group, None);
        assert_eq!(
            part("chest").skin_group,
            Some(SkinGroup {
                material: None,
                hue: Some(0)
            })
        );
        assert!(part("chest").overrides.is_empty());
        assert_eq!(
            part("hand").skin_group,
            Some(SkinGroup {
                material: Some(1),
                hue: None
            })
        );
        assert_eq!(part("hand").overrides.len(), 1);
        assert_eq!(part("leg").skin_group, None);
    }
}
