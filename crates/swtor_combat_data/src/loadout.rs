//! The abilities a character fights with, read from the install's ability
//! packages.
//!
//! A player class's abilities are in its base package, `apc.<class>.base`
//! (`apc.jedi_knight.base`, `apc.trooper.base`). An NPC's are in the `apn.…`
//! package its class package names: the `npc.…` record names a
//! `class.npc.…` package (`npcClassPackage`), and that names the `apn.…`
//! package (`chrAbilityPackage`). Some NPC records name an `apn.…` package
//! themselves, and that one is used first.
//!
//! Every package keeps its abilities in one map (`ablPackageAbilitiesList`).
//! Each key is an ability record's id, and each value holds the numbers this
//! module reads. Their names come from swtor-dx12-emu's generated field
//! table (`GomFields.kt`) and its NPC rotation (`CachedPopulation.kt`):
//! - `ablAbilityDataRequiredLevel` (`0x4000_0002_eeb6_a65c`): the level the
//!   ability is learned at;
//! - `ablAbilityDataPriority` (`0x4000_000a_71b3_36b1`): an NPC tries its
//!   abilities highest priority first;
//! - `ablAbilityDataAIChanceToUse` (`0x4000_0002_eeb6_a65f`): the percentage
//!   chance an NPC uses the ability when it could. A missing chance is 100;
//! - `ablAbilityDataAIHealthThreshold` (`0x4000_0002_eeb6_a660`): the health
//!   percentage at which an NPC starts using it, absent on most entries;
//! - `ablAbilityDataRanks` (`0x4000_0003_8b8e_a0df`): the levels the ability's
//!   rank table covers;
//! - `ablAbilityDataAutoAcquire` (`0x4000_0003_c502_92db`) and
//!   `ablAbilityDataAutoAcquireLearnPath` (`0x4000_004e_142d_b5e8`): which
//!   entry of a duplicated ability is the live one. Both are written true or
//!   not written at all, never false.
//!
//! A package can list an ability again at the level the old levelling curve
//! gave it, with neither acquirement flag. [`merged`] keeps one entry per
//! ability and prefers the marked entry, and [`read_packages`] reads a whole
//! class that way.

use crate::abilities::{Ability, AppearanceOrigin, appearance_sources};
use fmt_swtor::gom::effect::{self, Call, EffectRecord};
use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known;
use swtor_world::catalog::PrototypeSource;

/// `ablAbilityDataRequiredLevel`: the level an ability is learned at.
pub const ENTRY_LEVEL: u64 = 0x4000_0002_eeb6_a65c;
/// `ablAbilityDataPriority`: an NPC's order of preference, highest first.
pub const ENTRY_PRIORITY: u64 = 0x4000_000a_71b3_36b1;
/// `ablAbilityDataAIChanceToUse`: an NPC's chance to use it, in percent.
pub const ENTRY_CHANCE: u64 = 0x4000_0002_eeb6_a65f;
/// `ablAbilityDataAIHealthThreshold`: the health percentage an NPC uses it
/// at. The comparison (at or below) is not observed, so the field is handed
/// on as the package writes it.
pub const ENTRY_HEALTH_THRESHOLD: u64 = 0x4000_0002_eeb6_a660;
/// `ablAbilityDataRanks`: the levels the ability's rank table covers.
pub const ENTRY_RANKS: u64 = 0x4000_0003_8b8e_a0df;
/// `ablAbilityDataAutoAcquire`: the package hands the ability over whole.
pub const ENTRY_AUTO_ACQUIRE: u64 = 0x4000_0003_c502_92db;
/// `ablAbilityDataAutoAcquireLearnPath`: the player learns it by levelling.
pub const ENTRY_LEARN_PATH: u64 = 0x4000_004e_142d_b5e8;
/// `ablAbilityDataPackage`: owning package reference.
pub const ENTRY_PACKAGE: u64 = 0x4000_0009_f478_7f5e;
/// `ablAbilityDataSpec`: owning spec reference.
pub const ENTRY_SPEC: u64 = 0x4000_0009_f478_7f5f;
/// `ablAbilityDataActiveDuringAttackWaves`: wave indices during which the ability is active (server-only).
pub const ENTRY_ACTIVE_ATTACK_WAVES: u64 = 0x4000_000d_5c7a_4baf;
/// `ablAbilityDataTemporaryQuickbarPosition`: temporary quickbar slot positions (server-only).
pub const ENTRY_TEMP_QUICKBAR_POS: u64 = 0x4000_004e_55d7_6728;
/// `ablAbilityDataRequiredToughness`: required toughness rating.
pub const ENTRY_REQUIRED_TOUGHNESS: u64 = 0x4000_0002_eeb6_a65e;

/// One ability a package lists.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// The ability record's object id.
    pub id: u64,
    /// The level it is learned at, when the package says.
    pub level: Option<i64>,
    /// An NPC's priority for it, highest first (missing is 0).
    pub priority: Option<i64>,
    /// An NPC's selection weight (`1..=250`, missing is `-1` / default `100`).
    pub chance: Option<i64>,
    /// The health percentage an NPC uses it at (`1..=100`, missing is `-1`).
    pub health_threshold: Option<i64>,
    /// The levels the ability's rank table covers, when the package says.
    pub ranks: Vec<i64>,
    /// Owning ability package object id (`ablAbilityDataPackage`).
    pub package_ref: Option<u64>,
    /// Owning spec object id (`ablAbilityDataSpec`).
    pub spec_ref: Option<u64>,
    /// The package hands the ability over whole.
    pub auto_acquire: bool,
    /// The player learns the ability by levelling.
    pub learn_path: bool,
    /// Attack waves during which this entry is active (`ablAbilityDataActiveDuringAttackWaves`).
    pub active_during_attack_waves: Vec<i64>,
    /// Temporary quickbar slot positions (`ablAbilityDataTemporaryQuickbarPosition`).
    pub temporary_quickbar_positions: Vec<i64>,
    /// Required toughness rating (`ablAbilityDataRequiredToughness`).
    pub required_toughness: Option<i64>,
}

impl Entry {
    /// The chance an NPC uses it, in percent: 100 when the package leaves it
    /// out or gives a number outside 1 to 100.
    pub fn chance_percent(&self) -> u32 {
        match self.chance {
            Some(c) if (1..100).contains(&c) => c as u32,
            _ => 100,
        }
    }

    /// Raw NPC selection weight (`1..=250`), defaulting to `100` when unset.
    pub fn chance_weight(&self) -> u32 {
        match self.chance {
            Some(c) if (1..=250).contains(&c) => c as u32,
            _ => 100,
        }
    }

    /// Whether an NPC at `health_pct` (`0..=100`) satisfies `AIHealthThreshold`.
    ///
    /// Note: `ablAbilityDataAIHealthThreshold` is server-only; this defaults to
    /// allowing execution when `health_pct <= threshold` (standard execute/heal threshold).
    pub fn ai_health_allows(&self, health_pct: u32) -> bool {
        match self.health_threshold {
            Some(t) if (1..=100).contains(&t) => health_pct <= t as u32,
            _ => true,
        }
    }

    /// Whether this is the live entry when packages list the ability twice.
    /// An entry with neither acquirement flag is history from an older
    /// levelling curve.
    pub fn marked(&self) -> bool {
        self.auto_acquire || self.learn_path
    }
}

/// The entries of one package's ability map, in the order the map holds them.
pub fn entries(package: &Fields) -> Vec<Entry> {
    let Some(Value::Map(map)) = package
        .fields
        .iter()
        .find(|f| f.id == known::ABL_PACKAGE_ABILITIES_LIST)
        .map(|f| &f.value)
    else {
        return vec![];
    };
    map.iter()
        .filter_map(|(key, value)| {
            let id = match key {
                Value::Ref(id) | Value::Ref2(id) => *id,
                _ => return None,
            };
            let number = |wanted: u64| match value {
                Value::Object(fields) => {
                    fields
                        .iter()
                        .find(|f| f.id == wanted)
                        .and_then(|f| match f.value {
                            Value::Int(v) | Value::Enum(v) => Some(v),
                            _ => None,
                        })
                }
                _ => None,
            };
            let flag = |wanted: u64| match value {
                Value::Object(fields) => fields
                    .iter()
                    .any(|f| f.id == wanted && matches!(f.value, Value::Bool(true))),
                _ => false,
            };
            let ref_id = |wanted: u64| match value {
                Value::Object(fields) => {
                    fields
                        .iter()
                        .find(|f| f.id == wanted)
                        .and_then(|f| match f.value {
                            Value::Ref(r) | Value::Ref2(r) => Some(r),
                            _ => None,
                        })
                }
                _ => None,
            };
            let int_list = |wanted: u64| match value {
                Value::Object(fields) => fields
                    .iter()
                    .find(|f| f.id == wanted)
                    .and_then(|f| match &f.value {
                        Value::List(items) => Some(
                            items
                                .iter()
                                .filter_map(|v| match v {
                                    Value::Int(i) | Value::Enum(i) => Some(*i),
                                    _ => None,
                                })
                                .collect(),
                        ),
                        _ => None,
                    })
                    .unwrap_or_default(),
                _ => vec![],
            };
            Some(Entry {
                id,
                level: number(ENTRY_LEVEL),
                priority: number(ENTRY_PRIORITY),
                chance: number(ENTRY_CHANCE),
                health_threshold: number(ENTRY_HEALTH_THRESHOLD),
                ranks: int_list(ENTRY_RANKS),
                package_ref: ref_id(ENTRY_PACKAGE),
                spec_ref: ref_id(ENTRY_SPEC),
                auto_acquire: flag(ENTRY_AUTO_ACQUIRE),
                learn_path: flag(ENTRY_LEARN_PATH),
                active_during_attack_waves: int_list(ENTRY_ACTIVE_ATTACK_WAVES),
                temporary_quickbar_positions: int_list(ENTRY_TEMP_QUICKBAR_POS),
                required_toughness: number(ENTRY_REQUIRED_TOUGHNESS),
            })
        })
        .collect()
}

/// One entry per ability across several packages, in the order the first
/// package holds them.
///
/// A class lists its shared abilities in `apc.<class>.base` and again in an
/// advanced class package, sometimes at an older level. The marked entry
/// (`AutoAcquire` or `AutoAcquireLearnPath`) is the live one, so it replaces
/// an unmarked duplicate; the first marked entry wins over a later one. An
/// ability no package marks keeps the first entry that lists it.
pub fn merged(packages: &[Fields]) -> Vec<Entry> {
    let mut out: Vec<Entry> = vec![];
    for package in packages {
        for entry in entries(package) {
            match out.iter().position(|e| e.id == entry.id) {
                None => out.push(entry),
                Some(at) if entry.marked() && !out[at].marked() => out[at] = entry,
                Some(_) => {}
            }
        }
    }
    out
}

/// The abilities a package holds, each with the entry it came from.
pub type PackageAbilities = Vec<(Ability, Entry)>;
/// The package entries that could not be read, each with the reason.
pub type UnreadEntries = Vec<(u64, String)>;

/// A package's abilities, read with their effects, and the level and
/// priority the package gives each. An entry whose record cannot be read is
/// returned in the second list with the reason.
pub fn read_package(
    source: &dyn PrototypeSource,
    package: &Fields,
) -> (PackageAbilities, UnreadEntries) {
    read_packages(source, std::slice::from_ref(package))
}

/// Several packages' abilities, read the way [`merged`] joins their entries:
/// one entry per ability, with the marked duplicate kept.
pub fn read_packages(
    source: &dyn PrototypeSource,
    packages: &[Fields],
) -> (PackageAbilities, UnreadEntries) {
    let mut read = vec![];
    let mut unread = vec![];
    for entry in merged(packages) {
        match source.fields_and_name_by_id(entry.id) {
            Ok((name, fields)) if name.starts_with("abl.") => {
                let ability = Ability::from_record(&name, &fields).with_effects(source);
                read.push((ability, entry));
            }
            Ok((name, _)) => unread.push((entry.id, format!("{name} is not an ability"))),
            Err(error) => unread.push((entry.id, error)),
        }
    }
    // The effect records' `HasAbility` conditions: everything the
    // packages hand over (a player's kit narrows this to its level).
    let known: std::sync::Arc<std::collections::BTreeSet<u64>> =
        std::sync::Arc::new(read.iter().map(|(_, e): &(Ability, Entry)| e.id).collect());
    let ids: std::sync::Arc<std::collections::BTreeMap<u64, play::AbilityId>> =
        std::sync::Arc::new(read.iter().map(|(a, e)| (e.id, a.id)).collect());
    for (a, _) in &mut read {
        a.known_abilities = known.clone();
        a.ability_ids = ids.clone();
    }
    (read, unread)
}

/// A package's talents (`tal.…`): the passives and skill-tree picks it
/// hands over, each at a level. A map from the talent's id to its entry,
/// which holds the level (`0x4000_0040_d96e_c499`).
pub const PACKAGE_TALENTS: u64 = 0x4000_0040_d96e_c49c;
const TALENT_LEVEL: u64 = 0x4000_0040_d96e_c499;
/// A talent record's changes to abilities' numbers: a list of groups, each
/// with a list (`0x4000_0040_d954_fb06`) of modifiers: a stat
/// (`STAT_*`, `0x4000_0040_d954_fb02`), an amount (`…fb03`) and the ability
/// it changes (`0x4000_004c_780e_5e70`).
pub const TALENT_MODIFIERS: u64 = 0x4000_0040_d954_fb09;
const TALENT_MODIFIER_LIST: u64 = 0x4000_0040_d954_fb06;
const MODIFIER_STAT: u64 = 0x4000_0040_d954_fb02;
const MODIFIER_AMOUNT: u64 = 0x4000_0040_d954_fb03;
const MODIFIER_ABILITY: u64 = 0x4000_004c_780e_5e70;

/// One talent a package hands over.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Talent {
    pub id: u64,
    pub name: String,
    /// The level it comes at.
    pub level: i64,
    /// What it changes: (stat, amount, ability record id).
    pub modifiers: Vec<(i64, f32, u64)>,
}

/// The talents `packages` hand over, read from their records.
pub fn talents(source: &dyn PrototypeSource, packages: &[Fields]) -> Vec<Talent> {
    let mut out: Vec<Talent> = vec![];
    for package in packages {
        let Some(Value::Map(map)) = package
            .fields
            .iter()
            .find(|f| f.id == PACKAGE_TALENTS)
            .map(|f| &f.value)
        else {
            continue;
        };
        for (key, value) in map {
            let (Value::Ref(id) | Value::Ref2(id)) = key else {
                continue;
            };
            if out.iter().any(|t| t.id == *id) {
                continue;
            }
            let level = match value {
                Value::Object(f) => {
                    f.iter()
                        .find(|x| x.id == TALENT_LEVEL)
                        .and_then(|x| match x.value {
                            Value::Int(v) => Some(v),
                            _ => None,
                        })
                }
                _ => None,
            }
            .unwrap_or(1);
            let Ok((name, fields)) = source.fields_and_name_by_id(*id) else {
                continue;
            };
            let mut modifiers = vec![];
            collect_modifiers(&fields.fields, &mut modifiers);
            out.push(Talent {
                id: *id,
                name,
                level,
                modifiers,
            });
        }
    }
    out
}

fn collect_modifiers(fields: &[fmt_swtor::gom::fields::Field], out: &mut Vec<(i64, f32, u64)>) {
    for f in fields {
        match &f.value {
            Value::List(items) if f.id == TALENT_MODIFIER_LIST => {
                for item in items {
                    if let Value::Object(m) = item {
                        let stat = m.iter().find_map(|x| match x.value {
                            Value::Enum(v) | Value::Int(v) if x.id == MODIFIER_STAT => Some(v),
                            _ => None,
                        });
                        let amount = m.iter().find_map(|x| match x.value {
                            Value::Float(v) if x.id == MODIFIER_AMOUNT => Some(v),
                            _ => None,
                        });
                        let ability = m.iter().find_map(|x| match x.value {
                            Value::Ref(v) | Value::Ref2(v) if x.id == MODIFIER_ABILITY => Some(v),
                            _ => None,
                        });
                        if let (Some(stat), Some(amount)) = (stat, amount) {
                            out.push((stat, amount, ability.unwrap_or(0)));
                        }
                    }
                }
            }
            Value::List(items) if f.id == TALENT_MODIFIERS => {
                for item in items {
                    if let Value::Object(inner) = item {
                        collect_modifiers(inner, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The base package of a player class, such as `apc.jedi_knight.base`.
pub fn class_package_name(class: &str) -> String {
    format!("apc.{class}.base")
}

/// The ability packages an NPC record fights with, by name: the one its
/// class package names first, then the ones the record names for itself
/// (`npcAbilityPackages`, on 12,574 of the install's NPC records). An error
/// says why there are none; `problems` gets each one that cannot be read.
pub fn npc_packages(
    source: &dyn PrototypeSource,
    npc: &Fields,
    problems: &mut Vec<String>,
) -> Result<Vec<(String, Fields)>, String> {
    let record = known::Npc::from_fields(npc);
    let mut ids: Vec<u64> = vec![];
    if let Some(class) = record.class_package {
        match source.fields_and_name_by_id(class) {
            Ok((name, fields)) => match known::Npc::from_fields(&fields).ability_package {
                Some(id) => ids.push(id),
                None => problems.push(format!("{name} names no ability package")),
            },
            Err(error) => problems.push(error),
        }
    }
    for id in record
        .ability_package
        .iter()
        .chain(&record.ability_packages)
    {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    let mut out = vec![];
    for id in ids {
        match source.fields_and_name_by_id(id) {
            Ok(package) => out.push(package),
            Err(error) => problems.push(error),
        }
    }
    if out.is_empty() {
        return Err("the record has no ability package that can be read".into());
    }
    Ok(out)
}

/// The appearance scripts (`epp.…`) of the looks an NPC record always wears,
/// such as the projector light of a hologram, a Force ghost's glow or a shock
/// collar. Each one belongs to a passive ability in one of the NPC's ability
/// packages.
pub fn standing_looks(source: &dyn PrototypeSource, npc: &Fields) -> Vec<String> {
    let toughness = known::Npc::from_fields(npc).toughness.unwrap_or(3);
    let mut out: Vec<String> = vec![];
    for (_, package) in npc_packages(source, npc, &mut vec![]).unwrap_or_default() {
        for entry in entries(&package) {
            if entry.required_toughness.is_some_and(|req| toughness < req) {
                continue;
            }
            let Ok((name, fields)) = source.fields_and_name_by_id(entry.id) else {
                continue;
            };
            let ability = Ability::from_record(&name, &fields);
            if !ability.numbers.passive {
                continue;
            }
            for look in held_looks(source, &ability.numbers.effect_ids) {
                if !out.contains(&look) {
                    out.push(look);
                }
            }
        }
    }
    out
}

/// The appearance scripts of the looks an ability keeps on its user for good,
/// by the ability's name. A script that makes an NPC a hologram when it appears
/// uses such an ability.
pub fn lasting_looks(source: &dyn PrototypeSource, ability: &str) -> Vec<String> {
    let Ok(fields) = source.fields_by_name(ability) else {
        return vec![];
    };
    let ability = Ability::from_record(ability, &fields);
    held_looks(source, &ability.numbers.effect_ids)
}

/// The appearance scripts an ability's effects hold from the start and
/// for good. An effect that another one calls, that has a duration or that
/// asks for a condition belongs to a moment of the fight, and is left out.
fn held_looks(source: &dyn PrototypeSource, effects: &[u64]) -> Vec<String> {
    let records: Vec<(i64, Fields, EffectRecord)> = effects
        .iter()
        .filter_map(|id| source.fields_and_name_by_id(*id).ok())
        .filter_map(|(name, fields)| {
            let record = effect::record(&fields.fields);
            Some((effect::number_of(&name)?, fields, record))
        })
        .collect();
    let called: Vec<i64> = records
        .iter()
        .flat_map(|(_, _, record)| record.actions())
        .filter_map(|(sub, action)| Call::of(sub, action))
        .map(|call| call.effect)
        .collect();
    records
        .iter()
        .filter(|(number, _, record)| {
            *number >= 1
                && !called.contains(number)
                && !record.lasts()
                && !record
                    .subs
                    .iter()
                    .any(|s| s.actions.is_empty() && !s.conditions.is_empty())
        })
        .flat_map(|(_, fields, _)| appearance_sources(&fields.fields, AppearanceOrigin::Effect))
        .filter(|look| {
            matches!(
                look.origin,
                AppearanceOrigin::AppearanceList { on_apply: true, .. }
            )
        })
        .map(|look| look.script)
        .collect()
}

/// Whether an ability belongs on a fighting bar: it strikes an enemy (target
/// rule 2) or an area, and it has a damage action. Passives, weapon
/// proficiencies, buffs and heals are left out, because the sim does not
/// play them yet.
pub fn strikes(ability: &Ability) -> bool {
    let at_enemy = matches!(ability.numbers.target_rule, Some(2) | Some(9) | Some(21))
        || !ability.meta.areas.is_empty();
    at_enemy && !ability.damage.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::Field;

    fn entry(level: i64, chance: i64) -> Value {
        Value::Object(vec![
            Field {
                id: ENTRY_LEVEL,
                kind: 0,
                value: Value::Int(level),
            },
            Field {
                id: ENTRY_CHANCE,
                kind: 0,
                value: Value::Int(chance),
            },
            Field {
                id: ENTRY_PRIORITY,
                kind: 0,
                value: Value::Int(7),
            },
        ])
    }

    #[test]
    fn a_package_lists_each_ability_with_its_level_priority_and_chance() {
        let package = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::ABL_PACKAGE_ABILITIES_LIST,
                kind: 8,
                value: Value::Map(vec![
                    (Value::Ref(0xe000_0001), entry(8, -1)),
                    (Value::Ref(0xe000_0002), entry(1, 150)),
                    (Value::Int(7), entry(1, 1)),
                ]),
            }],
        };
        assert_eq!(
            entries(&package),
            vec![
                Entry {
                    id: 0xe000_0001,
                    level: Some(8),
                    priority: Some(7),
                    chance: Some(-1),
                    ..Entry::default()
                },
                Entry {
                    id: 0xe000_0002,
                    level: Some(1),
                    priority: Some(7),
                    chance: Some(150),
                    ..Entry::default()
                },
            ]
        );
    }

    #[test]
    fn the_class_package_is_named_after_the_class() {
        assert_eq!(class_package_name("trooper"), "apc.trooper.base");
    }

    fn package(entries: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: known::ABL_PACKAGE_ABILITIES_LIST,
                kind: 8,
                value: Value::Map(
                    entries
                        .into_iter()
                        .map(|(id, value)| (Value::Ref(id), value))
                        .collect(),
                ),
            }],
        }
    }

    fn marked(level: i64) -> Value {
        Value::Object(vec![
            Field {
                id: ENTRY_LEVEL,
                kind: 0,
                value: Value::Int(level),
            },
            Field {
                id: ENTRY_LEARN_PATH,
                kind: 0,
                value: Value::Bool(true),
            },
        ])
    }

    #[test]
    fn a_marked_duplicate_gives_the_live_level() {
        let class = package(vec![(0xe000_0001, entry(7, -1))]);
        let advanced = package(vec![(0xe000_0001, marked(15))]);
        let live = merged(&[class, advanced]);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].level, Some(15));
        assert!(live[0].learn_path);
    }

    #[test]
    fn the_first_marked_entry_wins_over_a_later_one() {
        let class = package(vec![(0xe000_0001, marked(6))]);
        let advanced = package(vec![(0xe000_0001, marked(7))]);
        assert_eq!(merged(&[class, advanced])[0].level, Some(6));
    }

    #[test]
    fn the_ranks_and_health_threshold_are_read() {
        let value = Value::Object(vec![
            Field {
                id: ENTRY_LEVEL,
                kind: 0,
                value: Value::Int(15),
            },
            Field {
                id: ENTRY_HEALTH_THRESHOLD,
                kind: 0,
                value: Value::Int(50),
            },
            Field {
                id: ENTRY_RANKS,
                kind: 0,
                value: Value::List(vec![Value::Int(15), Value::Int(80)]),
            },
        ]);
        let read = entries(&package(vec![(0xe000_0001, value)]));
        assert_eq!(read[0].health_threshold, Some(50));
        assert_eq!(read[0].ranks, vec![15, 80]);
        assert!(!read[0].marked());
    }
}
