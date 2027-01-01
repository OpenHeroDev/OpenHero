//! What a mission gives: its experience, its credits and the items it hands
//! out, from the install's reward tables.
//!
//! - Experience is `qstExperiencePrototype`'s amount for the mission's level,
//!   times `qstExperienceMultiplierPrototype`'s factor for its difficulty.
//! - Credits are a row of `qstrewardscreditsData` (the row the mission's
//!   `qstRewardsCredits` names) at its level, times the difficulty's factor
//!   in `qstrewardscreditsdifficultyscale`.
//! - Items are the mission's lists in `qstRewardsInfoPrototype`, which many
//!   missions share: each item for some classes (or all), maybe behind
//!   conditions such as the player's discipline, and for a range of levels.
//!
//! The live game can add its own boosts on top (experience events and the
//! like); none of those are in these tables.

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::ItemRecord;
use std::collections::HashMap;

use swtor_world::catalog::PrototypeCatalog;

const EXPERIENCE: &str = "qstExperiencePrototype";
/// A normal mission's difficulty (`qstDifficulty` 4, factor 1).
const NORMAL: i64 = 4;
/// A standard foe's share of a normal mission of its level (estimate).
pub const KILL_SHARE: f64 = 0.05;
/// Level to experience.
const EXPERIENCE_BY_LEVEL: u64 = 0x4000_0041_436f_3641;
const EXPERIENCE_MULTIPLIER: &str = "qstExperienceMultiplierPrototype";
/// Difficulty to the experience's factor.
const EXPERIENCE_BY_DIFFICULTY: u64 = 0x4000_000e_68c4_3612;
const CREDITS: &str = "qstrewardscreditsData";
/// Row to (level to credits).
const CREDITS_ROWS: u64 = 0x4000_000b_8c27_9054;
const CREDITS_SCALE: &str = "qstrewardscreditsdifficultyscale";
/// Rows of (difficulty's name, credits' factor, a second factor).
const CREDITS_SCALE_ROWS: u64 = 0x4000_0000_0069_c692;
/// Difficulty's name to its number.
const CREDITS_SCALE_NAMES: u64 = 0x4000_0000_0069_c693;
const ITEMS: &str = "qstRewardsInfoPrototype";
/// Mission to (branch to the ids of its lists); branch 0 is a mission that
/// ends one way.
const LISTS_BY_MISSION: u64 = 0x4000_03d4_43ff_41e0;
/// A list's id to its items.
const ITEMS_BY_LIST: u64 = 0x4000_0046_4990_53b2;
/// Mission to its own list of items, as the table was before December 2026.
const ITEMS_BY_MISSION: u64 = 0x4000_0042_e146_d0c0;
const ITEM: u64 = 0x4000_0010_d9f3_5ee6;
const ITEM_CLASSES: u64 = 0x4000_0010_d9f3_5ee9;
const ITEM_COUNT: u64 = 0x4000_0011_0795_8075;
/// The conditions on an item, a list.
const ITEM_CONDITIONS: u64 = 0x4000_03d4_1a7c_1f02;
/// The one condition on an item before December 2026.
const ITEM_CONDITION: u64 = 0x4000_0043_3a9c_8933;
const ITEM_MIN_LEVEL: u64 = 0x4000_0049_b300_6cb8;
const ITEM_MAX_LEVEL: u64 = 0x4000_0049_b300_6cb9;
/// `qstRewardsInfoRewardTypeAll`: `Bool(true)` for a Provided ("All") reward;
/// absent for a Selectable ("Choose One") reward.
pub const ITEM_IS_PROVIDED: u64 = 0x4000_0010_d9f3_5ee5;

/// How many credits a letter carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditTier {
    Low,
    Medium,
    High,
}

impl CreditTier {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }

    /// The tier's row of the credits table, whose keys are hashed names.
    fn row(self) -> i64 {
        crate::hydra::fnv1a_64_upper(match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }) as i64
    }

    /// The share of its row that a letter carries. The low and medium shares
    /// fit amounts seen in SWTOR. The high share is an estimate that
    /// continues their step.
    fn share(self) -> f64 {
        match self {
            Self::Low => 0.327,
            Self::Medium => 0.339,
            Self::High => 0.351,
        }
    }
}

/// One item a mission can give.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RewardItem {
    /// The `itm.` record.
    pub item: u64,
    /// The classes (`class.pc.`) it is for; empty for every class.
    pub classes: Vec<u64>,
    /// The `cnd.` records the player must meet, such as a discipline.
    pub conditions: Vec<u64>,
    pub count: i64,
    pub min_level: i64,
    pub max_level: i64,
    /// `true` when `ITEM_IS_PROVIDED` (`qstRewardsInfoRewardTypeAll`) is
    /// `Bool(true)` (granted automatically); `false` when the player chooses
    /// one reward from the selectable list.
    pub is_provided: bool,
}

impl RewardItem {
    /// Whether a player of `class` at `level` gets it, `met` telling
    /// whether a condition holds.
    pub fn is_for(&self, class: Option<u64>, level: i64, mut met: impl FnMut(u64) -> bool) -> bool {
        (self.classes.is_empty() || class.is_some_and(|c| self.classes.contains(&c)))
            && (self.min_level <= 0 || level >= self.min_level)
            && (self.max_level <= 0 || level <= self.max_level)
            && self.conditions.iter().all(|c| met(*c))
    }
}

/// The install's reward tables, read once.
#[derive(Debug, Clone, Default)]
pub struct RewardTables {
    experience: HashMap<i64, i64>,
    experience_factor: HashMap<i64, f64>,
    credits: HashMap<i64, HashMap<i64, f64>>,
    credits_factor: HashMap<i64, f64>,
    items: HashMap<u64, Vec<RewardItem>>,
}

impl RewardTables {
    pub fn load(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> Self {
        let read = |name: &str| catalog.fields_by_name(install, name).ok();
        let mut out = RewardTables::default();
        if let Some(f) = read(EXPERIENCE) {
            out.experience = int_map(field(&f, EXPERIENCE_BY_LEVEL), int);
        }
        if let Some(f) = read(EXPERIENCE_MULTIPLIER) {
            out.experience_factor = int_map(field(&f, EXPERIENCE_BY_DIFFICULTY), float);
        }
        if let Some(f) = read(CREDITS) {
            out.credits = int_map(field(&f, CREDITS_ROWS), |v| Some(int_map(Some(v), float)));
        }
        if let Some(f) = read(CREDITS_SCALE) {
            out.credits_factor = credits_factors(&f);
        }
        if let Some(f) = read(ITEMS) {
            out.items = match field(&f, LISTS_BY_MISSION) {
                Some(missions) => shared_items(missions, field(&f, ITEMS_BY_LIST)),
                None => items(field(&f, ITEMS_BY_MISSION)),
            };
        }
        out
    }

    /// Adds a synthetic credit row and difficulty scale for unit tests in
    /// downstream crates.
    pub fn insert_test_credit_row(
        &mut self,
        row: i64,
        level: i64,
        amount: f64,
        difficulty: i64,
        factor: f64,
    ) {
        self.credits.entry(row).or_default().insert(level, amount);
        self.credits_factor.insert(difficulty, factor);
    }

    /// The highest level the experience table reaches: the level cap.
    pub fn max_level(&self) -> i64 {
        self.experience.keys().copied().max().unwrap_or(1)
    }

    /// The experience defeating an NPC of `npc_level` and `toughness`
    /// (`cbtToughness`: 2 weak, 3 standard, 4 strong, 5 elite, higher for
    /// champions and bosses) gives a character of `player_level`. Server
    /// side in SWTOR; estimated as [`KILL_SHARE`] of a normal mission at
    /// the NPC's level for a standard foe, doubled per rank above, halved
    /// for weak, 10% less per level the foe is below the player and
    /// nothing at 5 or more below ("grey" foes give none in SWTOR).
    pub fn kill_experience(&self, npc_level: i64, toughness: i64, player_level: i64) -> u32 {
        let below = player_level - npc_level;
        if below >= 5 {
            return 0;
        }
        let rank = match toughness {
            i64::MIN..=2 => 0.5,
            3 => 1.0,
            4 => 2.0,
            5 => 4.0,
            6..=10 => 8.0,
            _ => 16.0,
        };
        let level_factor = 1.0 - 0.1 * below.max(0) as f64;
        let base = f64::from(self.experience(npc_level.clamp(1, self.max_level()), Some(NORMAL)));
        (base * KILL_SHARE * rank * level_factor).round().max(1.0) as u32
    }

    /// The experience a mission at `level` and `difficulty` gives.
    pub fn experience(&self, level: i64, difficulty: Option<i64>) -> u32 {
        let base = self.experience.get(&level).copied().unwrap_or(0) as f64;
        let factor = difficulty
            .and_then(|d| self.experience_factor.get(&d).copied())
            .unwrap_or(1.0);
        (base * factor).round().max(0.0) as u32
    }

    /// A normal mission's credits at `level`: the middle of the credit
    /// table's rows that give any there, times the normal difficulty's
    /// factor; 0 without the table. A scale for estimated drops.
    pub fn typical_credits(&self, level: i64) -> f64 {
        let mut at: Vec<f64> = self
            .credits
            .values()
            .filter_map(|levels| levels.get(&level).copied())
            .filter(|c| *c > 0.0)
            .collect();
        if at.is_empty() {
            return 0.0;
        }
        at.sort_by(f64::total_cmp);
        let factor = self.credits_factor.get(&NORMAL).copied().unwrap_or(1.0);
        at[at.len() / 2] * factor
    }

    /// The credits a mission gives: `row` is its `qstRewardsCredits`.
    pub fn credits(&self, row: Option<i64>, level: i64, difficulty: Option<i64>) -> u32 {
        let Some(base) = row
            .and_then(|r| self.credits.get(&r))
            .and_then(|levels| levels.get(&level))
        else {
            return 0;
        };
        let factor = difficulty
            .and_then(|d| self.credits_factor.get(&d).copied())
            .unwrap_or(1.0);
        (base * factor).round().max(0.0) as u32
    }

    /// The credits in a letter of `tier` to a character of `level`; 0 without
    /// the table.
    pub fn letter_credits(&self, tier: CreditTier, level: i64) -> i64 {
        let level = level.clamp(1, self.max_level().max(1));
        self.credits
            .get(&tier.row())
            .and_then(|levels| levels.get(&level))
            .map_or(0, |base| (base * tier.share()).round().max(0.0) as i64)
    }

    /// Every item a mission's list holds, for any class.
    pub fn items(&self, mission: u64) -> &[RewardItem] {
        self.items.get(&mission).map_or(&[], Vec::as_slice)
    }
}

/// How an item shows in a window: its name, icon and quality.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemLook {
    pub name: String,
    pub icon: String,
    pub quality: u32,
    /// Whether it stacks (a medpac does, a weapon does not).
    pub stacks: bool,
}

/// Each item's look, its name from the `str.itm` table in `lang`; an item the
/// install does not hold is left out.
pub fn item_looks(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    items: &[u64],
    lang: &str,
) -> HashMap<u64, ItemLook> {
    let mut fqns = Vec::new();
    let records = items
        .iter()
        .filter_map(|&id| {
            let (fqn, fields) = catalog.fields_and_name_by_id(install, id).ok()?;
            fqns.push((id, fqn));
            Some((id, ItemRecord::from_fields(&fields)))
        })
        .collect();
    let names = install.read_kept(&fmt_swtor::stb::path(lang, "itm"));
    let mut looks = looks_of(records, names.as_deref());
    // An item of an addon brings its own name.
    for (id, fqn) in fqns {
        if let Some(look) = looks.get_mut(&id).filter(|look| look.name.is_empty())
            && let Some(name) = swtor_world::new_items::display_name(install, &fqn)
        {
            look.name = name;
        }
    }
    looks
}

/// The looks of `records`, with their names from `names`, the `str.itm` table.
/// Without the table, or for a name it does not hold, the name stays empty.
fn looks_of(records: Vec<(u64, ItemRecord)>, names: Option<&[u8]>) -> HashMap<u64, ItemLook> {
    use fmt_swtor::stb;
    let string = |record: &ItemRecord| {
        let (_, sid) = stb::parse_ref(record.name_encoded.as_deref()?)?;
        Some(sid)
    };
    let mut wanted: Vec<u64> = records
        .iter()
        .filter_map(|(_, record)| Some(string(record)? >> 32))
        .collect();
    wanted.sort_unstable();
    let entries = names
        .and_then(|b| stb::read_where(b, |id| wanted.binary_search(&(id >> 32)).is_ok()).ok())
        .unwrap_or_default();
    records
        .into_iter()
        .map(|(id, record)| {
            let name = string(&record)
                .and_then(|sid| {
                    stb::lookup(&entries, sid)
                        .first()
                        .map(|e| e.text.to_string())
                })
                .unwrap_or_default();
            let look = ItemLook {
                name,
                icon: record.icon.unwrap_or_default(),
                quality: record.base_quality.unwrap_or(0).max(0) as u32,
                stacks: record.stack_size.is_some_and(|n| n > 1),
            };
            (id, look)
        })
        .collect()
}

fn field(fields: &Fields, id: u64) -> Option<&Value> {
    swtor_world::catalog::field(fields, id)
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) | Value::Enum(n) => Some(*n),
        _ => None,
    }
}

fn float(v: &Value) -> Option<f64> {
    match v {
        Value::Float(f) => Some(f64::from(*f)),
        Value::Int(n) => Some(*n as f64),
        Value::Str(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn int_map<T>(value: Option<&Value>, read: impl Fn(&Value) -> Option<T>) -> HashMap<i64, T> {
    let Some(Value::Map(entries)) = value else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(k, v)| Some((int(k)?, read(v)?)))
        .collect()
}

/// Difficulty number to the credits' factor: the scale's rows are named
/// by difficulty, and its map gives each name's number.
fn credits_factors(f: &Fields) -> HashMap<i64, f64> {
    let numbers: HashMap<&str, i64> = match field(f, CREDITS_SCALE_NAMES) {
        Some(Value::Map(entries)) => entries
            .iter()
            .filter_map(|(k, v)| match k {
                Value::Str(name) => Some((name.as_str(), int(v)?)),
                _ => None,
            })
            .collect(),
        _ => HashMap::new(),
    };
    let Some(Value::List(rows)) = field(f, CREDITS_SCALE_ROWS) else {
        return HashMap::new();
    };
    rows.iter()
        .filter_map(|row| {
            let Value::List(cells) = row else {
                return None;
            };
            let Some(Value::Str(name)) = cells.first() else {
                return None;
            };
            Some((*numbers.get(name.as_str())?, float(cells.get(1)?)?))
        })
        .collect()
}

/// Each mission's items from the lists it names. A mission that ends in
/// more than one way names lists for each branch; the first branch's are
/// its items (7 of 2,718 missions, as the branch taken is not known here).
fn shared_items(missions: &Value, lists: Option<&Value>) -> HashMap<u64, Vec<RewardItem>> {
    let (Value::Map(missions), Some(Value::Map(lists))) = (missions, lists) else {
        return HashMap::new();
    };
    let lists: HashMap<i64, Vec<RewardItem>> = lists
        .iter()
        .filter_map(|(id, list)| {
            let Value::List(list) = list else {
                return None;
            };
            Some((int(id)?, list.iter().filter_map(item).collect()))
        })
        .collect();
    missions
        .iter()
        .filter_map(|(mission, branches)| {
            let mission = swtor_world::catalog::as_id(mission)?;
            let Value::Map(branches) = branches else {
                return None;
            };
            let (_, named) = branches.iter().min_by_key(|(b, _)| int(b))?;
            let Value::List(named) = named else {
                return None;
            };
            let items = named
                .iter()
                .filter_map(|id| lists.get(&int(id)?))
                .flatten()
                .cloned()
                .collect();
            Some((mission, items))
        })
        .collect()
}

fn items(value: Option<&Value>) -> HashMap<u64, Vec<RewardItem>> {
    let Some(Value::Map(entries)) = value else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(mission, list)| {
            let mission = swtor_world::catalog::as_id(mission)?;
            let Value::List(list) = list else {
                return None;
            };
            let items = list.iter().filter_map(item).collect();
            Some((mission, items))
        })
        .collect()
}

fn item(value: &Value) -> Option<RewardItem> {
    let Value::Object(fields) = value else {
        return None;
    };
    let get = |id: u64| fields.iter().find(|f| f.id == id).map(|f| &f.value);
    let id_of = |v: Option<&Value>| match v {
        Some(Value::Ref(id) | Value::Ref2(id)) => Some(*id),
        _ => None,
    };
    Some(RewardItem {
        item: id_of(get(ITEM))?,
        classes: match get(ITEM_CLASSES) {
            Some(Value::Map(entries)) => entries
                .iter()
                .filter(|(_, on)| !matches!(on, Value::Bool(false)))
                .filter_map(|(k, _)| id_of(Some(k)))
                .collect(),
            _ => Vec::new(),
        },
        conditions: match get(ITEM_CONDITIONS) {
            Some(Value::List(list)) => list.iter().filter_map(|c| id_of(Some(c))).collect(),
            _ => id_of(get(ITEM_CONDITION)).into_iter().collect(),
        },
        count: get(ITEM_COUNT).and_then(int).unwrap_or(1),
        min_level: get(ITEM_MIN_LEVEL).and_then(int).unwrap_or(0),
        max_level: get(ITEM_MAX_LEVEL).and_then(int).unwrap_or(0),
        is_provided: matches!(get(ITEM_IS_PROVIDED), Some(Value::Bool(true))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::Field;

    fn obj(fields: &[(u64, Value)]) -> Value {
        Value::Object(
            fields
                .iter()
                .map(|(id, value)| Field {
                    id: *id,
                    kind: 0,
                    value: value.clone(),
                })
                .collect(),
        )
    }

    /// A string table with one line for each of `texts`.
    fn names(texts: &[(u64, &str)]) -> Vec<u8> {
        let mut table = vec![1, 0, 0];
        table.extend((texts.len() as u32).to_le_bytes());
        let mut offset = table.len() + texts.len() * 26;
        for (id, text) in texts {
            let len = (text.len() as u32).to_le_bytes();
            table.extend(id.to_le_bytes());
            table.extend([65, 1]);
            table.extend(1.0f32.to_le_bytes());
            table.extend(len);
            table.extend((offset as u32).to_le_bytes());
            table.extend(len);
            offset += text.len();
        }
        table.extend(texts.iter().flat_map(|(_, text)| text.bytes()));
        table
    }

    #[test]
    fn items_get_their_names_from_the_table() {
        let item = |string: Option<u64>| ItemRecord {
            name_encoded: string.map(|s| format!("str.itm#{}", s << 32)),
            icon: Some("icon".to_string()),
            base_quality: Some(3),
            stack_size: Some(99),
            ..Default::default()
        };
        let items = || {
            vec![
                (1, item(Some(7))),
                (2, item(Some(9))),
                (3, item(Some(8))),
                (4, item(None)),
            ]
        };
        let table = names(&[
            (5 << 32, "somebody else's"),
            (7 << 32, "Medpac"),
            (7 << 32 | 1, "Heals you."),
            // Only the description has a line.
            (9 << 32 | 1, "Glows."),
        ]);
        let looks = looks_of(items(), Some(&table));
        let name = |id: u64| looks[&id].name.as_str();
        assert_eq!([name(1), name(2)], ["Medpac", "Glows."]);
        assert_eq!(
            [name(3), name(4)],
            ["", ""],
            "no line, and no string at all"
        );
        let look = ItemLook {
            name: "Medpac".to_string(),
            icon: "icon".to_string(),
            quality: 3,
            stacks: true,
        };
        assert_eq!(looks[&1], look);

        // Without the table, or with one that cannot be read, the rest of an
        // item's look is still there.
        let nameless = ItemLook {
            name: String::new(),
            ..look
        };
        assert_eq!(looks_of(items(), None)[&1], nameless);
        assert_eq!(looks_of(items(), Some(b"broken"))[&1], nameless);
    }

    #[test]
    fn experience_and_credits_follow_level_and_difficulty() {
        let tables = RewardTables {
            experience: HashMap::from([(1, 448)]),
            experience_factor: HashMap::from([(4, 1.0), (2, 0.15)]),
            credits: HashMap::from([(77, HashMap::from([(1, 15.0)]))]),
            credits_factor: HashMap::from([(4, 1.0), (3, 0.75)]),
            ..Default::default()
        };
        assert_eq!(tables.experience(1, Some(4)), 448);
        assert_eq!(tables.experience(1, Some(2)), 67);
        assert_eq!(tables.credits(Some(77), 1, Some(4)), 15);
        assert_eq!(tables.credits(Some(77), 1, Some(3)), 11);
        assert_eq!(tables.credits(None, 1, Some(4)), 0);
    }

    #[test]
    fn a_letter_carries_a_share_of_its_tiers_row() {
        let tables = RewardTables {
            experience: HashMap::from([(1, 448), (2, 920)]),
            credits: HashMap::from([(
                CreditTier::Medium.row(),
                HashMap::from([(1, 100.0), (2, 1000.0)]),
            )]),
            ..Default::default()
        };
        assert_eq!(tables.letter_credits(CreditTier::Medium, 1), 34);
        assert_eq!(tables.letter_credits(CreditTier::Medium, 2), 339);
        // A character above the table's last level gets the last amount.
        assert_eq!(tables.letter_credits(CreditTier::Medium, 9), 339);
        assert_eq!(tables.letter_credits(CreditTier::Low, 1), 0);
        assert_eq!(
            RewardTables::default().letter_credits(CreditTier::Low, 1),
            0
        );
    }

    #[test]
    fn typical_credits_are_the_middle_row_at_a_level() {
        let tables = RewardTables {
            credits: HashMap::from([
                (1, HashMap::from([(5, 100.0)])),
                (2, HashMap::from([(5, 300.0)])),
                (3, HashMap::from([(5, 200.0), (6, 0.0)])),
            ]),
            credits_factor: HashMap::from([(4, 1.0)]),
            ..Default::default()
        };
        assert_eq!(tables.typical_credits(5), 200.0);
        assert_eq!(tables.typical_credits(6), 0.0);
        assert_eq!(RewardTables::default().typical_credits(5), 0.0);
    }

    #[test]
    fn the_cap_and_kills_follow_the_mission_table() {
        let tables = RewardTables {
            experience: HashMap::from([(1, 448), (2, 920), (3, 1416)]),
            experience_factor: HashMap::from([(4, 1.0)]),
            ..Default::default()
        };
        assert_eq!(tables.max_level(), 3);
        assert_eq!(tables.kill_experience(1, 3, 1), 22);
        assert_eq!(tables.kill_experience(1, 2, 1), 11);
        assert_eq!(tables.kill_experience(2, 4, 1), 92);
        assert_eq!(tables.kill_experience(1, 3, 2), 20);
        assert_eq!(tables.kill_experience(1, 3, 7), 0);
    }

    #[test]
    fn an_item_is_for_its_classes_levels_and_condition() {
        const KNIGHT: u64 = 10;
        const TANK: u64 = 20;
        let list = items(Some(&Value::Map(vec![(
            Value::Ref(1),
            Value::List(vec![
                obj(&[
                    (ITEM, Value::Ref(100)),
                    (
                        ITEM_CLASSES,
                        Value::Map(vec![(Value::Ref(KNIGHT), Value::Bool(true))]),
                    ),
                    (ITEM_CONDITION, Value::Ref(TANK)),
                    (ITEM_MIN_LEVEL, Value::Int(1)),
                    (ITEM_MAX_LEVEL, Value::Int(80)),
                ]),
                obj(&[(ITEM, Value::Ref(200)), (ITEM_COUNT, Value::Int(3))]),
            ]),
        )])));
        let tables = RewardTables {
            items: list,
            ..Default::default()
        };
        let given: Vec<u64> = tables
            .items(1)
            .iter()
            .filter(|i| i.is_for(Some(KNIGHT), 1, |c| c != TANK))
            .map(|i| i.item)
            .collect();
        assert_eq!(given, vec![200]);
        assert!(tables.items(1)[0].is_for(Some(KNIGHT), 1, |_| true));
        assert!(!tables.items(1)[0].is_for(Some(99), 1, |_| true));
        assert!(!tables.items(1)[0].is_for(Some(KNIGHT), 81, |_| true));
        assert_eq!(tables.items(1)[1].count, 3);
    }

    #[test]
    fn a_mission_gets_the_items_of_every_list_it_names() {
        const HEALER: u64 = 30;
        let lists = Value::Map(vec![
            (
                Value::Int(-5),
                Value::List(vec![obj(&[
                    (ITEM, Value::Ref(100)),
                    (ITEM_CONDITIONS, Value::List(vec![Value::Ref(HEALER)])),
                ])]),
            ),
            (
                Value::Int(6),
                Value::List(vec![obj(&[
                    (ITEM, Value::Ref(200)),
                    (ITEM_CONDITIONS, Value::List(vec![])),
                ])]),
            ),
            (
                Value::Int(7),
                Value::List(vec![obj(&[(ITEM, Value::Ref(300))])]),
            ),
        ]);
        let ids = |ids: &[i64]| Value::List(ids.iter().map(|i| Value::Int(*i)).collect());
        let missions = Value::Map(vec![
            (
                Value::Ref(1),
                Value::Map(vec![(Value::Int(0), ids(&[-5, 6]))]),
            ),
            (
                Value::Ref(2),
                Value::Map(vec![(Value::Int(3), ids(&[7])), (Value::Int(2), ids(&[6]))]),
            ),
        ]);
        let tables = RewardTables {
            items: shared_items(&missions, Some(&lists)),
            ..Default::default()
        };
        let given = |mission: u64, healer: bool| -> Vec<u64> {
            tables
                .items(mission)
                .iter()
                .filter(|i| i.is_for(None, 1, |c| healer && c == HEALER))
                .map(|i| i.item)
                .collect()
        };
        assert_eq!(given(1, true), vec![100, 200]);
        assert_eq!(given(1, false), vec![200]);
        assert_eq!(given(2, false), vec![200], "the first branch's lists only");
    }

    #[test]
    fn reward_items_distinguish_provided_from_selectable() {
        let list = items(Some(&Value::Map(vec![(
            Value::Ref(9),
            Value::List(vec![
                obj(&[
                    (ITEM, Value::Ref(101)),
                    (ITEM_IS_PROVIDED, Value::Bool(true)),
                ]),
                obj(&[(ITEM, Value::Ref(102))]),
                obj(&[
                    (ITEM, Value::Ref(103)),
                    (ITEM_IS_PROVIDED, Value::Bool(false)),
                ]),
            ]),
        )])));
        let tables = RewardTables {
            items: list,
            ..Default::default()
        };
        let reward_items = tables.items(9);
        assert_eq!(reward_items.len(), 3);
        assert!(reward_items[0].is_provided);
        assert!(!reward_items[1].is_provided);
        assert!(!reward_items[2].is_provided);
    }
}
