//! What a spawner record (`spn.*`) says about when, how many and which of its
//! entities stand in the world, and the refill values of an encounter record
//! (`enc.*`).
//!
//! Every timer in these records is the 64-bit FNV-1a hash of a short name.
//! The name is either a number of seconds, such as `5`, or the name of a
//! timer, such as `SPN_DEFAULT`. The install does not hold the lengths of the
//! named timers, so [`NAMED_TIMERS`] lists them with the lengths found so far.

use super::fields::{Field, Fields, Value};

pub const SPN_SPAWNER_TYPE: u64 = 0x4000_0000_31d3_7823;
pub const SPN_MAX_LIVE_PER_GROUP_SIZE: u64 = 0x4000_0002_996e_d537;
pub const SPN_COUNT_PER_GROUP_SIZE: u64 = 0x4000_0002_996e_d567;
pub const SPN_LIMIT_PER_GROUP_SIZE: u64 = 0x4000_0002_996e_d56b;
pub const SPN_VARY_BY_GROUP_SIZE: u64 = 0x4000_0002_996e_d706;
pub const SPN_DISPENSE_TIMER_PER_GROUP_SIZE: u64 = 0x4000_000b_15aa_9dbb;
pub const SPN_SPAWN_DELAY: u64 = 0x4000_000b_15aa_9dbc;
pub const SPN_RESET_DELAY: u64 = 0x4000_000b_15ac_2497;
pub const SPN_AGGRO_RESPAWN_DELAY: u64 = 0x4000_000b_15ac_2498;
pub const SPN_SECONDARY_DISPENSE_TIMER_PER_GROUP_SIZE: u64 = 0x4000_000b_15ac_2499;
pub const SPN_AGGRO_PACKAGE: u64 = 0x4000_0009_b2f1_07c1;
pub const SPN_CHANCE_TOTAL: u64 = 0x4000_000e_5c3d_b5f0;
pub const SPN_CHANCE_WEIGHTS: u64 = 0x4000_000e_5c3d_b5f1;
pub const SPN_DEFAULT_CHANCE_INDEX: u64 = 0x4000_0040_5327_0141;
pub const SPN_CHANCE_ENTITY_INDEXES: u64 = 0x4000_0040_5327_0142;
pub const SPN_CHANCE_MIN_GROUP: u64 = 0x4000_004b_f242_d0a4;
pub const SPN_CHANCE_MAX_GROUP: u64 = 0x4000_004b_f242_d0a5;
pub const SPN_CHANCE_QUEST_VARIABLE: u64 = 0x4000_004b_f242_d0a6;
pub const SPN_SPAWN_CHANCES: u64 = 0x4000_004b_f242_d0a7;
pub const SPN_CHANCE_FACTION: u64 = 0x4000_004d_7d04_f6cb;

pub const ENC_REFILL_TIMER: u64 = 0x4000_000b_15ac_249a;
pub const ENC_SURVIVE_TIMER: u64 = 0x4000_000b_15ac_249b;
pub const ENC_FAMILY_NAME: u64 = 0x4000_0005_1d46_4995;
pub const ENC_SPAWNER_IDS: u64 = 0x4000_0042_d537_8130;

/// The fields [`SpawnChances::from_fields`] reads, for a caller that decodes
/// only part of a record.
pub const CHANCE_FIELDS: [u64; 3] = [
    SPN_CHANCE_WEIGHTS,
    SPN_DEFAULT_CHANCE_INDEX,
    SPN_SPAWN_CHANCES,
];

/// The number of seconds the game gives a timer that should not run out
/// (inferred from its use on mission spawners).
pub const NEVER_SECS: u32 = 999;

/// The named timers and their lengths in milliseconds. `None` marks a timer
/// whose length is not known. Fill a length in here and every spawner and
/// encounter that names the timer uses it.
pub const NAMED_TIMERS: &[(&str, Option<u64>)] = &[
    ("INSTANT", Some(0)),
    ("SPN_DEFAULT", None),
    ("SPN_1", None),
    ("SPN_2", None),
    ("SPN_3", None),
    ("SPN_4", None),
    ("SPN_5", None),
    ("SPN_6", None),
    ("SPN_7", None),
    ("SPN_8", None),
    ("SPN_9", None),
    ("SPN_10", None),
    ("SPN_11", None),
    ("SPN_12", None),
    ("SPN_13", None),
    ("SPN_14", None),
    ("SPN_15", None),
    ("SPN_16", None),
    ("SPN_17", None),
    ("SPN_18", None),
    ("SPN_19", None),
    ("SPN_20", None),
    ("SPN_21", None),
    ("SPN_22", None),
    ("SPN_23", None),
    ("SPN_24", None),
    ("SPN_25", None),
    ("SPN_26", None),
    ("SPN_27", None),
    ("SPN_28", None),
    ("ENC_DEFAULT", None),
    ("ENC_1", None),
    ("ENC_2", None),
    ("ENC_3", None),
    ("ENC_4", None),
    ("ENC_5", None),
    ("ENC_6", None),
    ("CRF_DEFAULT", None),
    ("CRF_1", None),
    ("CRF_2", None),
    ("CRF_3", None),
    ("CRF_4", None),
    ("CRF_5", None),
    ("CRF_6", None),
    ("CRF_7", None),
    ("CRF_8", None),
    ("CRE_DEFAULT", None),
    ("PLC_DEFAULT", None),
    ("RST_DEFAULT", None),
    ("RST_1", None),
    ("RST_2", None),
    ("RST_3", None),
    ("SEC_DEFAULT", None),
    ("SEC_2", None),
];

/// The hash the records keep in place of a timer's name.
pub const fn timer_hash(name: &str) -> i64 {
    let bytes = name.as_bytes();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    hash as i64
}

/// A timer as a record names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnTimer {
    /// The name is a number of seconds.
    Seconds(u32),
    /// The name is one of [`NAMED_TIMERS`].
    Named(&'static str),
    /// The name behind this hash is not known.
    Unknown(i64),
}

impl SpawnTimer {
    pub fn from_hash(hash: i64) -> Self {
        // The literal numbers the records use.
        for secs in [0, 1, 2, 4, 5, NEVER_SECS] {
            if timer_hash(&secs.to_string()) == hash {
                return Self::Seconds(secs);
            }
        }
        NAMED_TIMERS
            .iter()
            .find(|(name, _)| timer_hash(name) == hash)
            .map_or(Self::Unknown(hash), |(name, _)| Self::Named(*name))
    }

    /// The timer's length in milliseconds, when it is known.
    pub fn millis(self) -> Option<u64> {
        self.millis_in(NAMED_TIMERS)
    }

    /// [`Self::millis`] with the lengths from `table`.
    pub fn millis_in(self, table: &[(&str, Option<u64>)]) -> Option<u64> {
        match self {
            Self::Seconds(secs) => Some(u64::from(secs) * 1000),
            Self::Named(name) => table.iter().find(|(n, _)| *n == name)?.1,
            Self::Unknown(_) => None,
        }
    }

    pub fn is_never(self) -> bool {
        self == Self::Seconds(NEVER_SECS)
    }
}

/// One set of chances. The weight at a place belongs to the entity whose
/// number, from 1, stands at the same place in `entities`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChanceSet {
    pub total: Option<i64>,
    pub weights: Vec<i64>,
    pub entities: Vec<i64>,
    pub min_group: Option<i64>,
    pub max_group: Option<i64>,
    pub quest_variable: Option<u64>,
    pub faction: Option<i64>,
}

impl ChanceSet {
    /// Whether this set asks for a group of `size` and for nothing that only
    /// a player's missions or faction could answer.
    fn is_for_group(&self, size: i64) -> bool {
        (self.min_group.is_some() || self.max_group.is_some())
            && self.quest_variable.is_none()
            && self.faction.is_none()
            && self.min_group.is_none_or(|min| min <= size)
            && self.max_group.is_none_or(|max| size <= max)
    }

    fn pick(&self, roll: u64, entities: usize) -> Option<usize> {
        let sum: u64 = self.weights.iter().map(|w| (*w).max(0) as u64).sum();
        let mut left = roll.checked_rem(sum)?;
        for (at, weight) in self.weights.iter().enumerate() {
            let weight = (*weight).max(0) as u64;
            if left < weight {
                let entity = match self.entities.get(at) {
                    Some(number) => usize::try_from(*number).ok()?.checked_sub(1)?,
                    None => at,
                };
                return (entity < entities).then_some(entity);
            }
            left -= weight;
        }
        None
    }
}

/// How a spawner chooses between the entities it lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpawnChances {
    /// The weights a record without `sets` keeps for its entities in order.
    pub weights: Vec<i64>,
    pub sets: Vec<ChanceSet>,
    /// The number, from 1, of the set used when no other one applies.
    pub default_set: Option<i64>,
}

impl SpawnChances {
    pub fn from_fields(fields: &[Field]) -> Self {
        let mut out = Self::default();
        for f in fields {
            match (f.id, &f.value) {
                (SPN_CHANCE_WEIGHTS, v) => out.weights = ints(v),
                (SPN_DEFAULT_CHANCE_INDEX, v) => out.default_set = int(v),
                (SPN_SPAWN_CHANCES, Value::List(sets)) => {
                    out.sets = sets
                        .iter()
                        .filter_map(|set| match set {
                            Value::Object(fields) => Some(chance_set(fields)),
                            _ => None,
                        })
                        .collect();
                }
                _ => {}
            }
        }
        out
    }

    /// Which of `entities` entities the roll chooses for a group of
    /// `group_size` players, counted from 0. A record without usable weights
    /// gives its first entity.
    pub fn choose(&self, roll: u64, entities: usize, group_size: i64) -> usize {
        let default = self
            .default_set
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| n.checked_sub(1))
            .unwrap_or(0);
        self.sets
            .iter()
            .enumerate()
            .find(|(at, set)| *at != default && set.is_for_group(group_size))
            .map(|(_, set)| set)
            .or_else(|| self.sets.get(default))
            .and_then(|set| set.pick(roll, entities))
            .or_else(|| {
                let plain = ChanceSet {
                    weights: self.weights.clone(),
                    ..Default::default()
                };
                plain.pick(roll, entities)
            })
            .unwrap_or(0)
    }
}

/// What a spawner uses for one size of group. `None` stands for a 0 in the
/// record, which sets nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupValues {
    /// How many come at a time.
    pub count: Option<u32>,
    /// How many may be alive at once.
    pub max_live: Option<u32>,
    /// How many come in all.
    pub limit: Option<u32>,
    pub dispense: Option<SpawnTimer>,
}

impl GroupValues {
    /// How many stand there at first. A record that sets nothing has one.
    pub fn first_wave(&self) -> u32 {
        let mut n = self.count.or(self.max_live).unwrap_or(1);
        for cap in [self.max_live, self.limit].into_iter().flatten() {
            n = n.min(cap);
        }
        n.max(1)
    }
}

/// The counts and timers of a spawner record. A list has one value for each
/// size of group, starting with one player.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpawnerRecord {
    pub spawner_type: Option<String>,
    pub vary_by_group_size: bool,
    pub max_live: Vec<i64>,
    pub count: Vec<i64>,
    pub limit: Vec<i64>,
    pub dispense: Vec<SpawnTimer>,
    pub secondary_dispense: Vec<SpawnTimer>,
    pub spawn_delay: Option<SpawnTimer>,
    pub reset_delay: Option<SpawnTimer>,
    pub aggro_respawn_delay: Option<SpawnTimer>,
    pub aggro_package: Option<String>,
    pub chances: SpawnChances,
}

impl SpawnerRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self {
            chances: SpawnChances::from_fields(&f.fields),
            ..Default::default()
        };
        for field in &f.fields {
            match (field.id, &field.value) {
                (SPN_SPAWNER_TYPE, Value::Str(s)) => out.spawner_type = Some(s.clone()),
                (SPN_VARY_BY_GROUP_SIZE, Value::Bool(b)) => out.vary_by_group_size = *b,
                (SPN_MAX_LIVE_PER_GROUP_SIZE, v) => out.max_live = ints(v),
                (SPN_COUNT_PER_GROUP_SIZE, v) => out.count = ints(v),
                (SPN_LIMIT_PER_GROUP_SIZE, v) => out.limit = ints(v),
                (SPN_DISPENSE_TIMER_PER_GROUP_SIZE, v) => out.dispense = timers(v),
                (SPN_SECONDARY_DISPENSE_TIMER_PER_GROUP_SIZE, v) => {
                    out.secondary_dispense = timers(v)
                }
                (SPN_SPAWN_DELAY, v) => out.spawn_delay = timer(v),
                (SPN_RESET_DELAY, v) => out.reset_delay = timer(v),
                (SPN_AGGRO_RESPAWN_DELAY, v) => out.aggro_respawn_delay = timer(v),
                (SPN_AGGRO_PACKAGE, Value::Str(s)) => out.aggro_package = Some(s.clone()),
                _ => {}
            }
        }
        out
    }

    /// The values for a group of `size` players. A record that does not vary
    /// by group size uses its first values for every group.
    pub fn for_group(&self, size: usize) -> GroupValues {
        let at = if self.vary_by_group_size {
            size.saturating_sub(1)
        } else {
            0
        };
        let amount = |list: &[i64]| {
            list.get(at.min(list.len().saturating_sub(1)))
                .and_then(|n| u32::try_from(*n).ok())
                .filter(|n| *n > 0)
        };
        GroupValues {
            count: amount(&self.count),
            max_live: amount(&self.max_live),
            limit: amount(&self.limit),
            dispense: self
                .dispense
                .get(at.min(self.dispense.len().saturating_sub(1)))
                .copied(),
        }
    }
}

/// The refill values of an encounter record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncounterRefill {
    pub refill: Option<SpawnTimer>,
    pub survive: Option<SpawnTimer>,
    pub family: Option<String>,
    /// The spawner record in each slot.
    pub spawners: Vec<(String, u64)>,
}

impl EncounterRefill {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (ENC_REFILL_TIMER, v) => out.refill = timer(v),
                (ENC_SURVIVE_TIMER, v) => out.survive = timer(v),
                (ENC_FAMILY_NAME, Value::Str(s)) => out.family = Some(s.clone()),
                (ENC_SPAWNER_IDS, Value::Map(slots)) => {
                    out.spawners = slots
                        .iter()
                        .filter_map(|(slot, id)| match (slot, id) {
                            (Value::Str(slot), Value::Ref(id) | Value::Ref2(id)) => {
                                Some((slot.clone(), *id))
                            }
                            _ => None,
                        })
                        .collect();
                }
                _ => {}
            }
        }
        out
    }

    /// How long until the next member may take a free place, when the record
    /// gives a known time and does not rule it out.
    pub fn refill_ms(&self) -> Option<u64> {
        self.refill
            .filter(|t| !t.is_never())
            .and_then(SpawnTimer::millis)
    }
}

fn chance_set(fields: &[Field]) -> ChanceSet {
    let mut set = ChanceSet::default();
    for f in fields {
        match (f.id, &f.value) {
            (SPN_CHANCE_TOTAL, v) => set.total = int(v),
            (SPN_CHANCE_WEIGHTS, v) => set.weights = ints(v),
            (SPN_CHANCE_ENTITY_INDEXES, v) => set.entities = ints(v),
            (SPN_CHANCE_MIN_GROUP, v) => set.min_group = int(v),
            (SPN_CHANCE_MAX_GROUP, v) => set.max_group = int(v),
            (SPN_CHANCE_QUEST_VARIABLE, Value::Ref(id) | Value::Ref2(id)) => {
                set.quest_variable = Some(*id)
            }
            (SPN_CHANCE_FACTION, v) => set.faction = int(v),
            _ => {}
        }
    }
    set
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Int(x) | Value::Enum(x) => Some(*x),
        _ => None,
    }
}

/// The numbers of a list. A value of another kind counts as 0, so the rest
/// keep their places.
fn ints(v: &Value) -> Vec<i64> {
    match v {
        Value::List(items) => items.iter().map(|i| int(i).unwrap_or(0)).collect(),
        _ => vec![],
    }
}

fn timer(v: &Value) -> Option<SpawnTimer> {
    int(v).map(SpawnTimer::from_hash)
}

fn timers(v: &Value) -> Vec<SpawnTimer> {
    ints(v).into_iter().map(SpawnTimer::from_hash).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: pairs
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        }
    }

    fn list(values: &[i64]) -> Value {
        Value::List(values.iter().map(|v| Value::Int(*v)).collect())
    }

    #[test]
    fn timers_are_hashed_names() {
        // As the records hold them.
        assert_eq!(
            SpawnTimer::from_hash(-5_808_608_550_200_435_537),
            SpawnTimer::Seconds(0)
        );
        assert_eq!(
            SpawnTimer::from_hash(-8_382_170_770_659_400_438),
            SpawnTimer::Seconds(NEVER_SECS)
        );
        let named = SpawnTimer::from_hash(6_429_759_812_948_499_246);
        assert_eq!(named, SpawnTimer::Named("SPN_DEFAULT"));
        assert_eq!(SpawnTimer::from_hash(7).millis(), None);
        assert_eq!(SpawnTimer::Seconds(5).millis(), Some(5_000));
        // A length that is found later reaches every record with the name.
        assert_eq!(named.millis_in(&[("SPN_DEFAULT", None)]), None);
        assert_eq!(
            named.millis_in(&[("SPN_DEFAULT", Some(90_000))]),
            Some(90_000)
        );
    }

    #[test]
    fn weights_decide_the_entity() {
        let two = SpawnChances {
            weights: vec![1, 3],
            ..Default::default()
        };
        let picks: Vec<usize> = (0..8).map(|roll| two.choose(roll, 2, 1)).collect();
        assert_eq!(picks, [0, 1, 1, 1, 0, 1, 1, 1]);
        // No weights, and a weight for an entity that is not there.
        assert_eq!(SpawnChances::default().choose(5, 3, 1), 0);
        assert_eq!(two.choose(1, 1, 1), 0);
    }

    #[test]
    fn a_chance_set_maps_its_weights_and_asks_for_a_group() {
        let set = |weights: &[i64], entities: &[i64], group: Option<(i64, i64)>| {
            let mut own = vec![
                (SPN_CHANCE_WEIGHTS, list(weights)),
                (SPN_CHANCE_ENTITY_INDEXES, list(entities)),
            ];
            if let Some((min, max)) = group {
                own.push((SPN_CHANCE_MIN_GROUP, Value::Int(min)));
                own.push((SPN_CHANCE_MAX_GROUP, Value::Int(max)));
            }
            Value::Object(fields(own).fields)
        };
        let chances = SpawnChances::from_fields(
            &fields(vec![
                (SPN_DEFAULT_CHANCE_INDEX, Value::Int(1)),
                (
                    SPN_SPAWN_CHANCES,
                    Value::List(vec![
                        set(&[50, 50], &[3, 1], None),
                        set(&[100], &[2], Some((2, 4))),
                    ]),
                ),
            ])
            .fields,
        );
        assert_eq!(chances.choose(0, 3, 1), 2);
        assert_eq!(chances.choose(50, 3, 1), 0);
        assert_eq!(chances.choose(0, 3, 3), 1);
    }

    #[test]
    fn a_group_of_one_uses_the_first_values_and_the_rest_are_kept() {
        let mut record = SpawnerRecord::from_fields(&fields(vec![
            (SPN_MAX_LIVE_PER_GROUP_SIZE, list(&[4, 4, 5, 6])),
            (SPN_COUNT_PER_GROUP_SIZE, list(&[4, 4, 5, 6])),
            (SPN_LIMIT_PER_GROUP_SIZE, list(&[12, 12, 14, 16])),
            (SPN_VARY_BY_GROUP_SIZE, Value::Bool(true)),
            (
                SPN_DISPENSE_TIMER_PER_GROUP_SIZE,
                list(&[timer_hash("5"), timer_hash("0"), 0, 0]),
            ),
        ]));
        let solo = record.for_group(1);
        assert_eq!((solo.first_wave(), solo.limit), (4, Some(12)));
        assert_eq!(solo.dispense, Some(SpawnTimer::Seconds(5)));
        assert_eq!(record.for_group(4).limit, Some(16));
        assert_eq!(record.limit, [12, 12, 14, 16]);
        record.vary_by_group_size = false;
        assert_eq!(record.for_group(4).limit, Some(12));
    }

    #[test]
    fn a_record_that_sets_nothing_has_one_entity() {
        let record = SpawnerRecord::from_fields(&fields(vec![
            (SPN_MAX_LIVE_PER_GROUP_SIZE, list(&[0, 0, 0, 0])),
            (SPN_COUNT_PER_GROUP_SIZE, list(&[0, 0, 0, 0])),
            (SPN_LIMIT_PER_GROUP_SIZE, list(&[0, 0, 0, 0])),
        ]));
        assert_eq!(record.for_group(1), GroupValues::default());
        assert_eq!(record.for_group(1).first_wave(), 1);
        assert_eq!(SpawnerRecord::default().for_group(1).first_wave(), 1);
    }

    #[test]
    fn an_encounter_refills_only_after_a_known_time() {
        let enc = |timer: &str| {
            EncounterRefill::from_fields(&fields(vec![
                (ENC_REFILL_TIMER, Value::Int(timer_hash(timer))),
                (
                    ENC_SPAWNER_IDS,
                    Value::Map(vec![(Value::Str("A".into()), Value::Ref(9))]),
                ),
            ]))
        };
        assert_eq!(enc("5").refill_ms(), Some(5_000));
        assert_eq!(enc("999").refill_ms(), None);
        assert_eq!(enc("5").spawners, [("A".to_string(), 9)]);
    }
}
