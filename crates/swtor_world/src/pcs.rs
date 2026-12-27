//! SWTOR's own character creator sliders: the `pcs.<class>.<gender>.<species>`
//! records that `chrBackgroundTablePrototype` names for each origin and
//! species (`chrBgDataMalePCS`, `chrBgDataFemalePCS`).
//!
//! A record lists every option its sliders may take as an appearance slot
//! (`appPcsCustomizationSlots`), its four body types in the order the body
//! slider shows them (`appPcsSkeletonDisplayList`, each a hash of its code)
//! with the heads each may wear (`appPcsHeadSkeletonMap`), and for each head
//! the scars, complexions, eye colours, face paints and skin colours that go
//! with it (`appPcsSliderMap`). Hair, hair colour and facial hair do not
//! depend on the head: every option of that slot is offered. The sliders'
//! names are per species (`appPcsCustomizationSlotNameIds`, entries of
//! `str/pcs`: a Twi'lek's hair slider is "Lekku"), and each option carries
//! a weight for a random face (`appAppearanceSlotRandomWeight`).
//!
//! [`Draft`] holds the choices on such a record and writes the look.

use std::collections::{BTreeMap, HashMap};

use fmt_swtor::appearance::{Record, SLOT_TYPES, Slot};
use fmt_swtor::gom::fields::{Field, Fields, Value};

const OPTIONS: u64 = 0x4000_0003_a1e5_9ef0;
const PER_HEAD: u64 = 0x4000_0003_a372_5973;
const HEADS_BY_BODY: u64 = 0x4000_000f_c457_6e85;
const BODIES: u64 = 0x4000_0010_520a_477d;
const BODY_WEIGHTS: u64 = 0x4000_0012_56f7_a727;
const SLIDER_NAMES: u64 = 0x4000_0011_95b9_2207;
/// An option's slot type (`appAppearanceSlotType`); left out for the first
/// type, `age` (scars).
const SLOT_TYPE: u64 = 4_611_686_031_694_070_054;
const RANDOM_WEIGHT: u64 = 0x4000_0011_0e16_3b87;

/// The body types a record may name, slim to heavy.
const BODY_CODES: [&str; 8] = ["bms", "bmn", "bma", "bmf", "bfs", "bfn", "bfa", "bfb"];

/// The order SWTOR's Customize page lists its sliders in, after the body
/// type and the head: the slot types in the game's own order.
pub const SLIDER_ORDER: [&str; 9] = [
    "age",
    "complexion",
    "eyecolor",
    "facehair",
    "beard",
    "facepaint",
    "hair",
    "haircolor",
    "skincolor",
];

/// The slots that paint on, or set into, the head itself: an NPC's head
/// takes none of them ([`Sliders::offered`]).
const ON_THE_HEAD: [&str; 6] = [
    "age",
    "complexion",
    "eyecolor",
    "facehair",
    "beard",
    "facepaint",
];

/// A 64-bit FNV-1a hash: how a record names a body type (`BMN`).
fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn body_code(hash: i64) -> Option<&'static str> {
    BODY_CODES
        .iter()
        .find(|code| fnv1a(&code.to_ascii_uppercase()) == hash as u64)
        .copied()
}

/// Where the ids of heads added to a record ([`Sliders::add_head`]) start,
/// clear of the record's own.
pub const ADDED_HEADS: u32 = 0xF000_0000;

/// One option: the slot it fills and its weight for a random face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub slot: Slot,
    pub weight: u32,
}

/// One body type: its code and the heads it may wear, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Body {
    pub code: String,
    pub heads: Vec<u32>,
    pub weight: u32,
}

/// A `pcs.` record, read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sliders {
    pub options: BTreeMap<u32, Choice>,
    pub bodies: Vec<Body>,
    /// For each head, the options each head-bound slot offers with it.
    pub per_head: HashMap<u32, HashMap<String, Vec<u32>>>,
    /// Each slider's name, as an entry of `str/pcs`.
    pub names: HashMap<String, u64>,
}

fn slot_name(index: i64) -> Option<String> {
    let i = usize::try_from(index).ok()?.checked_sub(1)?;
    SLOT_TYPES.get(i).map(|s| s.to_string())
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Int(i) | Value::Enum(i) => Some(*i),
        _ => None,
    }
}

impl Sliders {
    /// Reads a `pcs.` record's fields.
    pub fn read(fields: &Fields) -> Self {
        let mut out = Self::default();
        let mut weights: Vec<u32> = vec![];
        let mut order: Vec<i64> = vec![];
        let mut heads: HashMap<i64, Vec<u32>> = HashMap::new();
        for f in &fields.fields {
            match (f.id, &f.value) {
                (OPTIONS, Value::Map(items)) => {
                    for (key, value) in items {
                        let (Some(id), Value::Object(slot)) = (int(key), value) else {
                            continue;
                        };
                        if let Some(choice) = read_choice(slot) {
                            out.options.insert(id as u32, choice);
                        }
                    }
                }
                (PER_HEAD, Value::Map(items)) => {
                    for (key, value) in items {
                        let (Some(head), Value::Map(slots)) = (int(key), value) else {
                            continue;
                        };
                        let mut by_slot = HashMap::new();
                        for (slot, list) in slots {
                            let (Some(name), Value::List(ids)) =
                                (int(slot).and_then(slot_name), list)
                            else {
                                continue;
                            };
                            by_slot.insert(
                                name,
                                ids.iter().filter_map(int).map(|i| i as u32).collect(),
                            );
                        }
                        out.per_head.insert(head as u32, by_slot);
                    }
                }
                (HEADS_BY_BODY, Value::Map(items)) => {
                    for (key, value) in items {
                        let (Some(body), Value::List(ids)) = (int(key), value) else {
                            continue;
                        };
                        heads.insert(body, ids.iter().filter_map(int).map(|i| i as u32).collect());
                    }
                }
                (BODIES, Value::List(items)) => order = items.iter().filter_map(int).collect(),
                (BODY_WEIGHTS, Value::List(items)) => {
                    weights = items
                        .iter()
                        .filter_map(int)
                        .map(|w| w.max(0) as u32)
                        .collect();
                }
                (SLIDER_NAMES, Value::Map(items)) => {
                    for (key, value) in items {
                        if let (Some(name), Some(id)) = (int(key).and_then(slot_name), int(value)) {
                            out.names.insert(name, id as u64);
                        }
                    }
                }
                _ => {}
            }
        }
        for (i, hash) in order.iter().enumerate() {
            let Some(code) = body_code(*hash) else {
                continue;
            };
            out.bodies.push(Body {
                code: code.to_string(),
                heads: heads.remove(hash).unwrap_or_default(),
                weight: weights.get(i).copied().unwrap_or(1),
            });
        }
        // The slider runs from slim to heavy, as the game shows it; the
        // record's own list is not in that order.
        out.bodies
            .sort_by_key(|b| BODY_CODES.iter().position(|c| *c == b.code));
        out
    }

    /// Offers one more head on body type `body`: a head SWTOR's creator does
    /// not list, such as one only NPCs wear. It gets an option id of its own
    /// past the record's, no random weight (Randomize keeps to the record's
    /// heads), and no head-bound lists: the sliders that are not drawn on
    /// the head (hair, its colour, skin colour) offer every option with it,
    /// and those that are, none. Answers its option id; `None` when the
    /// record has no such body.
    pub fn add_head(&mut self, body: &str, slot: Slot) -> Option<u32> {
        let at = self
            .bodies
            .iter()
            .position(|b| b.code.eq_ignore_ascii_case(body))?;
        let id = self
            .options
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .max(ADDED_HEADS - 1)
            + 1;
        self.options.insert(id, Choice { slot, weight: 0 });
        self.bodies[at].heads.push(id);
        Some(id)
    }

    /// The options a slot offers with `head`: the head's own list for a
    /// head-bound slot, else every option of that slot, in id order.
    pub fn offered(&self, slot: &str, head: Option<u32>) -> Vec<u32> {
        // An NPC's head ([`Sliders::add_head`]) is drawn as the game made
        // it: its own eyes, and no player head's scars, complexion, paint or
        // jewellery, which are cut for the player heads' layout and smear
        // across another.
        if head.is_some_and(|h| h >= ADDED_HEADS) && ON_THE_HEAD.contains(&slot) {
            return vec![];
        }
        if let Some(list) = head
            .and_then(|h| self.per_head.get(&h))
            .and_then(|m| m.get(slot))
        {
            return list
                .iter()
                .copied()
                .filter(|id| self.options.contains_key(id))
                .collect();
        }
        self.options
            .iter()
            .filter(|(_, c)| c.slot.slot == slot)
            .map(|(id, _)| *id)
            .collect()
    }
}

fn read_choice(slot: &[Field]) -> Option<Choice> {
    let mut fields = slot.to_vec();
    if !fields.iter().any(|f| f.id == SLOT_TYPE) {
        fields.push(Field {
            id: SLOT_TYPE,
            kind: 5,
            value: Value::Enum(1),
        });
    }
    let weight = fields
        .iter()
        .find(|f| f.id == RANDOM_WEIGHT)
        .and_then(|f| int(&f.value))
        .unwrap_or(1)
        .max(0) as u32;
    let slot = fmt_swtor::appearance::slot_record(&Fields {
        header_ids: vec![],
        class: 0,
        fields,
    })?;
    Some(Choice { slot, weight })
}

/// One slider as the Customize page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slider {
    /// `body`, `head`, or a slot name.
    pub slot: String,
    /// Its place among [`Slider::count`]'s, from 0.
    pub pick: usize,
    pub count: usize,
}

/// The choices made on a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub sliders: Sliders,
    pub body: usize,
    pub head: usize,
    /// Per slot, the place in what [`Sliders::offered`] gives it.
    pub picks: HashMap<String, usize>,
    seed: u64,
}

impl Draft {
    /// A draft on the second body type (the game's default build), its
    /// first head and every slot's first option.
    pub fn new(sliders: Sliders) -> Self {
        let body = 1.min(sliders.bodies.len().saturating_sub(1));
        Self {
            sliders,
            body,
            head: 0,
            picks: HashMap::new(),
            seed: 0x9e37_79b9_7f4a_7c15,
        }
    }

    pub fn body(&self) -> Option<&Body> {
        self.sliders.bodies.get(self.body)
    }

    /// The chosen head's option id.
    pub fn head_id(&self) -> Option<u32> {
        let heads = &self.body()?.heads;
        heads
            .get(self.head.min(heads.len().saturating_sub(1)))
            .copied()
    }

    /// The sliders in SWTOR's order, leaving out any with fewer than two
    /// choices.
    pub fn sliders(&self) -> Vec<Slider> {
        let mut out = vec![
            Slider {
                slot: "body".into(),
                pick: self.body,
                count: self.sliders.bodies.len(),
            },
            Slider {
                slot: "head".into(),
                pick: self.head,
                count: self.body().map_or(0, |b| b.heads.len()),
            },
        ];
        let head = self.head_id();
        for slot in SLIDER_ORDER {
            let count = self.sliders.offered(slot, head).len();
            let pick = self
                .picks
                .get(slot)
                .copied()
                .unwrap_or(0)
                .min(count.saturating_sub(1));
            out.push(Slider {
                slot: slot.into(),
                pick,
                count,
            });
        }
        out.retain(|s| s.count > 1);
        out
    }

    /// Moves a slider (`body`, `head` or a slot) to a place; a place past
    /// the end takes the last.
    pub fn set(&mut self, slot: &str, pick: usize) {
        match slot {
            "body" => self.body = pick.min(self.sliders.bodies.len().saturating_sub(1)),
            "head" => {
                self.head = pick.min(self.body().map_or(0, |b| b.heads.len()).saturating_sub(1))
            }
            _ => {
                self.picks.insert(slot.to_string(), pick);
            }
        }
    }

    fn next_random(&mut self) -> u64 {
        let mut x = self.seed;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.seed = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn reseed(&mut self, seed: u64) {
        self.seed = seed | 1;
    }

    /// A place among `weights`, as likely as its weight.
    fn weighted(&mut self, weights: &[u32]) -> usize {
        let total: u64 = weights.iter().map(|w| u64::from((*w).max(1))).sum();
        if total == 0 {
            return 0;
        }
        let mut roll = self.next_random() % total;
        for (i, w) in weights.iter().enumerate() {
            let w = u64::from((*w).max(1));
            if roll < w {
                return i;
            }
            roll -= w;
        }
        0
    }

    /// A random face on the body type chosen, each option as likely as its
    /// weight: the head first, then what goes with it.
    pub fn randomise(&mut self) {
        let heads: Vec<u32> = self.body().map(|b| b.heads.clone()).unwrap_or_default();
        let weights: Vec<u32> = heads
            .iter()
            .map(|h| self.sliders.options.get(h).map_or(1, |c| c.weight))
            .collect();
        self.head = self.weighted(&weights);
        let head = self.head_id();
        for slot in SLIDER_ORDER {
            let offered = self.sliders.offered(slot, head);
            let weights: Vec<u32> = offered
                .iter()
                .map(|id| self.sliders.options.get(id).map_or(1, |c| c.weight))
                .collect();
            let pick = self.weighted(&weights);
            self.picks.insert(slot.to_string(), pick);
        }
    }

    /// The look: the body type, the head and every slider's slot, then
    /// `gear` (the outfit worn while choosing).
    pub fn record(&self, gear: &[Slot]) -> Record {
        let mut slots = vec![];
        let head = self.head_id();
        if let Some(c) = head.and_then(|h| self.sliders.options.get(&h)) {
            slots.push(c.slot.clone());
        }
        for slot in SLIDER_ORDER {
            let offered = self.sliders.offered(slot, head);
            let Some(last) = offered.len().checked_sub(1) else {
                continue;
            };
            let pick = self.picks.get(slot).copied().unwrap_or(0).min(last);
            if let Some(c) = self.sliders.options.get(&offered[pick])
                && (c.slot.model != 0 || !c.slot.attachments.is_empty())
            {
                slots.push(c.slot.clone());
            }
        }
        slots.extend(gear.iter().cloned());
        Record {
            key: Some("player".into()),
            body: self.body().map(|b| b.code.clone()),
            slots,
            removals: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn option(slot_type: Option<i64>, model: i64, weight: i64) -> Value {
        let mut fields = vec![
            f(SLOT_TYPE + 1, Value::Int(model)),
            f(RANDOM_WEIGHT, Value::Int(weight)),
        ];
        if let Some(t) = slot_type {
            fields.push(f(SLOT_TYPE, Value::Enum(t)));
        }
        Value::Object(fields)
    }

    /// Two body types (BMA, BMN) with a head each; the second head offers
    /// one skin colour, the first two; one hair option for any head; a scar
    /// with no type field.
    fn record() -> Fields {
        let bma = fnv1a("BMA") as i64;
        let bmn = fnv1a("BMN") as i64;
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                f(
                    OPTIONS,
                    Value::Map(vec![
                        (Value::Int(1), option(Some(14), 100, 3)),
                        (Value::Int(2), option(Some(14), 101, 3)),
                        (Value::Int(3), option(Some(16), 200, 3)),
                        (Value::Int(4), option(Some(16), 201, 3)),
                        (Value::Int(5), option(Some(11), 300, 3)),
                        (Value::Int(6), option(Some(11), 301, 3)),
                        (Value::Int(7), option(None, 400, 100)),
                    ]),
                ),
                f(
                    PER_HEAD,
                    Value::Map(vec![
                        (
                            Value::Int(1),
                            Value::Map(vec![
                                (
                                    Value::Enum(16),
                                    Value::List(vec![Value::Int(3), Value::Int(4)]),
                                ),
                                (Value::Enum(1), Value::List(vec![Value::Int(7)])),
                            ]),
                        ),
                        (
                            Value::Int(2),
                            Value::Map(vec![(Value::Enum(16), Value::List(vec![Value::Int(4)]))]),
                        ),
                    ]),
                ),
                f(
                    HEADS_BY_BODY,
                    Value::Map(vec![
                        (Value::Int(bma), Value::List(vec![Value::Int(1)])),
                        (
                            Value::Int(bmn),
                            Value::List(vec![Value::Int(1), Value::Int(2)]),
                        ),
                    ]),
                ),
                f(BODIES, Value::List(vec![Value::Int(bma), Value::Int(bmn)])),
                f(
                    BODY_WEIGHTS,
                    Value::List(vec![Value::Int(3), Value::Int(3)]),
                ),
                f(
                    SLIDER_NAMES,
                    Value::Map(vec![(Value::Enum(11), Value::Int(77))]),
                ),
            ],
        }
    }

    #[test]
    fn a_body_type_is_named_by_the_hash_of_its_code() {
        assert_eq!(fnv1a("BMN"), 0x15e2_3819_b09f_db62);
        assert_eq!(body_code(0x15e2_3b19_b09f_e07b_u64 as i64), Some("bma"));
    }

    #[test]
    fn reads_options_bodies_heads_and_names() {
        let s = Sliders::read(&record());
        assert_eq!(s.options.len(), 7);
        assert_eq!(s.options[&7].slot.slot, "age");
        assert_eq!(s.options[&7].weight, 100);
        // Slim to heavy, whatever order the record lists them in.
        assert_eq!(
            s.bodies.iter().map(|b| b.code.as_str()).collect::<Vec<_>>(),
            ["bmn", "bma"]
        );
        assert_eq!(s.bodies[0].heads, [1, 2]);
        assert_eq!(s.names["hair"], 77);
        assert_eq!(s.offered("skincolor", Some(1)), [3, 4]);
        assert_eq!(s.offered("skincolor", Some(2)), [4]);
        // Hair is not bound to the head.
        assert_eq!(s.offered("hair", Some(2)), [5, 6]);
    }

    #[test]
    fn sliders_follow_the_head_and_skip_single_choices() {
        let mut d = Draft::new(Sliders::read(&record()));
        d.set("body", 0);
        let names: Vec<String> = d.sliders().into_iter().map(|s| s.slot).collect();
        assert_eq!(names, ["body", "head", "hair", "skincolor"]);
        d.set("head", 1);
        // The second head has one skin colour: no slider for it.
        let names: Vec<String> = d.sliders().into_iter().map(|s| s.slot).collect();
        assert_eq!(names, ["body", "head", "hair"]);
    }

    #[test]
    fn the_look_names_the_body_head_and_each_slot() {
        let mut d = Draft::new(Sliders::read(&record()));
        d.set("body", 0);
        d.set("skincolor", 1);
        d.set("hair", 9);
        let r = d.record(&[]);
        assert_eq!(r.body.as_deref(), Some("bmn"));
        let models: Vec<(String, u32)> =
            r.slots.iter().map(|s| (s.slot.clone(), s.model)).collect();
        assert!(models.contains(&("head".into(), 100)));
        assert!(models.contains(&("skincolor".into(), 201)));
        assert!(models.contains(&("hair".into(), 301)), "{models:?}");
        assert!(models.contains(&("age".into(), 400)));
    }

    #[test]
    fn a_random_face_stays_inside_the_offers() {
        let mut d = Draft::new(Sliders::read(&record()));
        d.set("body", 0);
        for seed in 1..30 {
            d.reseed(seed);
            d.randomise();
            assert!(d.head < 2);
            for s in d.sliders() {
                assert!(s.pick < s.count, "{s:?}");
            }
        }
    }

    #[test]
    fn an_added_head_joins_one_body_and_is_never_random() {
        let mut s = Sliders::read(&record());
        let heads = s.bodies[0].heads.len();
        let slot = Slot {
            slot: "head".into(),
            model: 1_000_622,
            material: Some(1_005_469),
            attachments: vec![],
            hues: vec![],
        };
        let code = s.bodies[0].code.clone();
        let id = s.add_head(&code, slot.clone()).unwrap();
        assert!(id >= ADDED_HEADS);
        assert_eq!(s.bodies[0].heads.len(), heads + 1);
        assert_eq!(s.bodies[0].heads.last(), Some(&id));
        assert_eq!(s.options[&id], Choice { slot, weight: 0 });
        assert_eq!(s.bodies[1].heads.len(), 1, "other bodies keep theirs");
        assert!(s.add_head("bxx", s.options[&id].slot.clone()).is_none());
        let second = s.add_head(&code, s.options[&id].slot.clone()).unwrap();
        assert_eq!(second, id + 1);
    }
}
