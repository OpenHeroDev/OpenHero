//! The rules an NPC record (`npc.*`) sets beside its fight: whether it gives
//! experience, the codex entry it carries, what kind of creature it is and
//! how the world treats it. [`super::known::Npc`] holds the rest.

use super::fields::{Field, Value};
use super::known::{CHR_ABILITY_PACKAGE, NPC_ABILITY_PACKAGES};
use super::spawner::timer_hash;

pub const NPC_XP_DISABLED: u64 = 0x4000_0043_2b0d_61b0;
pub const NPC_CODEX_SPEC: u64 = 0x4000_000d_5df5_3478;
pub const NPC_IMMUNE_TO_KNOCKBACK: u64 = 0x4000_0042_878a_8e50;
pub const NPC_USE_ABILITY_ON_COMBAT_END: u64 = 0x4000_004e_3fde_b54a;
pub const NPC_IGNORES_GROUNDING: u64 = 0x4000_0045_8168_65d0;
pub const NPC_COMBAT_CREATURE_TYPE: u64 = 0x4000_000f_9c1e_b267;
pub const NPC_CREATURE_TYPES: u64 = 0x4000_0009_8a30_8cf7;

/// The fields [`NpcExtra`] reads, for a reader that decodes only those.
pub const FIELDS: [u64; 9] = [
    NPC_XP_DISABLED,
    NPC_CODEX_SPEC,
    NPC_IMMUNE_TO_KNOCKBACK,
    NPC_USE_ABILITY_ON_COMBAT_END,
    NPC_IGNORES_GROUNDING,
    NPC_COMBAT_CREATURE_TYPE,
    NPC_CREATURE_TYPES,
    NPC_ABILITY_PACKAGES,
    CHR_ABILITY_PACKAGE,
];

/// The names whose hashes the records keep in their creature type sets. They
/// cover every hash the install uses.
pub const CREATURE_TYPES: [&str; 32] = [
    "NONE",
    "NPCHUMANOID",
    "NPCSCAVENGER",
    "NPCTRIBAL",
    "NPCMILITARY",
    "NPCIMPERIAL",
    "NPCREPUBLIC",
    "NPCUNDERWORLD",
    "WEAPONBLASTER",
    "WEAPONHEAVY",
    "WEAPONMELEE",
    "WEAPONASSAULTDROID",
    "DROID",
    "DROIDASTROMECH",
    "DROIDPROTOCOL",
    "DROIDASSASSIN",
    "DROIDWALKER",
    "DROIDFLOATER",
    "BEAST",
    "BEASTFURLIGHT",
    "BEASTLEATHERY",
    "BEASTARMORED",
    "BEASTINSECTOID",
    "BEASTAMPHIBIAN",
    "BEASTHORNED",
    "BEASTCLAWS",
    "BEASTSPIKES",
    "BEASTTOXIC",
    "BEASTDISEASED",
    "ELITE",
    "BOSS",
    "RARE",
];

/// The rules one NPC record sets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NpcExtra {
    /// Defeating it gives no experience.
    pub xp_disabled: bool,
    /// The codex entry it carries (`cdx.*`).
    pub codex: Option<u64>,
    pub knockback_immune: bool,
    /// The ability it uses when its fight ends (`abl.*`).
    pub combat_end_ability: Option<u64>,
    /// It stays at the height it was placed at.
    pub ignores_grounding: bool,
    /// `cbtCreatureType`: 1 none, 2 creature, 3 droid, 4 humanoid.
    pub combat_creature_type: Option<i64>,
    /// The hashed names of its creature types (see [`CREATURE_TYPES`]).
    pub creature_types: Vec<i64>,
    /// Every ability package it names.
    pub ability_packages: Vec<u64>,
}

impl NpcExtra {
    pub fn from_fields(fields: &[Field]) -> Self {
        let mut out = Self::default();
        for f in fields {
            match (f.id, &f.value) {
                (NPC_XP_DISABLED, Value::Bool(b)) => out.xp_disabled = *b,
                (NPC_CODEX_SPEC, v) => out.codex = reference(v),
                (NPC_IMMUNE_TO_KNOCKBACK, Value::Bool(b)) => out.knockback_immune = *b,
                (NPC_USE_ABILITY_ON_COMBAT_END, v) => out.combat_end_ability = reference(v),
                (NPC_IGNORES_GROUNDING, Value::Bool(b)) => out.ignores_grounding = *b,
                (NPC_COMBAT_CREATURE_TYPE, Value::Enum(n) | Value::Int(n)) => {
                    out.combat_creature_type = Some(*n)
                }
                (NPC_CREATURE_TYPES, Value::Map(types)) => {
                    out.creature_types = types
                        .iter()
                        .filter_map(|(key, on)| match (key, on) {
                            (Value::Int(hash), Value::Bool(true)) => Some(*hash),
                            _ => None,
                        })
                        .collect();
                }
                (NPC_ABILITY_PACKAGES, Value::List(items)) => {
                    out.ability_packages
                        .extend(items.iter().filter_map(reference));
                }
                (CHR_ABILITY_PACKAGE, v) => out.ability_packages.extend(reference(v)),
                _ => {}
            }
        }
        out
    }

    /// Whether the record lists the creature type `name`, such as `DROID`.
    pub fn is_creature_type(&self, name: &str) -> bool {
        self.creature_types
            .contains(&timer_hash(&name.to_ascii_uppercase()))
    }

    /// The names of its creature types.
    pub fn creature_type_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        CREATURE_TYPES
            .into_iter()
            .filter(|name| self.creature_types.contains(&timer_hash(name)))
    }
}

/// The record a value names. The records write 0 for none.
fn reference(v: &Value) -> Option<u64> {
    match v {
        Value::Ref(id) | Value::Ref2(id) if *id != 0 => Some(*id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: Vec<(u64, Value)>) -> Vec<Field> {
        pairs
            .into_iter()
            .map(|(id, value)| Field { id, kind: 0, value })
            .collect()
    }

    #[test]
    fn a_record_that_sets_nothing_changes_nothing() {
        assert_eq!(NpcExtra::from_fields(&[]), NpcExtra::default());
        let zero = NpcExtra::from_fields(&fields(vec![
            (NPC_CODEX_SPEC, Value::Ref(0)),
            (NPC_XP_DISABLED, Value::Bool(false)),
        ]));
        assert_eq!(zero, NpcExtra::default());
    }

    #[test]
    fn every_rule_is_read() {
        let npc = NpcExtra::from_fields(&fields(vec![
            (NPC_XP_DISABLED, Value::Bool(true)),
            (NPC_CODEX_SPEC, Value::Ref(7)),
            (NPC_IMMUNE_TO_KNOCKBACK, Value::Bool(true)),
            (NPC_USE_ABILITY_ON_COMBAT_END, Value::Ref(8)),
            (NPC_IGNORES_GROUNDING, Value::Bool(true)),
            (NPC_COMBAT_CREATURE_TYPE, Value::Enum(3)),
            (NPC_ABILITY_PACKAGES, Value::List(vec![Value::Ref(9)])),
            (CHR_ABILITY_PACKAGE, Value::Ref(10)),
        ]));
        assert!(npc.xp_disabled && npc.knockback_immune && npc.ignores_grounding);
        assert_eq!((npc.codex, npc.combat_end_ability), (Some(7), Some(8)));
        assert_eq!(npc.combat_creature_type, Some(3));
        assert_eq!(npc.ability_packages, [9, 10]);
    }

    #[test]
    fn creature_types_are_hashed_names() {
        let npc = NpcExtra::from_fields(&fields(vec![(
            NPC_CREATURE_TYPES,
            Value::Map(vec![
                // DROID and NONE, as the records hold them.
                (Value::Int(1_781_833_515_521_565_689), Value::Bool(true)),
                (Value::Int(5_836_340_512_931_272_827), Value::Bool(false)),
            ]),
        )]));
        assert!(npc.is_creature_type("droid"));
        assert!(!npc.is_creature_type("NONE"));
        assert_eq!(npc.creature_type_names().collect::<Vec<_>>(), ["DROID"]);
    }
}
