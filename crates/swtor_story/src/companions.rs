//! The companions the install itself holds, read from the tables the game
//! uses rather than from a name convention.
//!
//! `chrCompanionInfo_Prototype` holds one row per companion, keyed by that
//! companion's NPC record id. `chrCompanionTable_Prototype` holds one row per
//! origin class, and each row lists the companions that class owns. The
//! contact records in `contactsPrototype` say which `nco.*` record a companion
//! appears under.
//!
//! The roster is not written here. Which companions a character has unlocked,
//! and what a companion can do, are the game's own data and a character's own
//! progress; neither is in this crate.
//!
//! `tor companions` prints what one install holds, and `tor companions --check`
//! reports every row that did not resolve.

use fmt_swtor::cnv;
use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::stb;
use std::collections::HashMap;
use std::path::Path;
use swtor_combat_data::combat::{Attacker, Caster, Keys, Tables, definition_from_record};
use swtor_combat_data::loadout;
use swtor_world::catalog::{InstallSource, PrototypeCatalog, PrototypeSource};
use tor_vfs::Install;

/// `chrCompanionInfo_Prototype`: one row per companion.
pub const INFO_TABLE: &str = "chrCompanionInfo_Prototype";
/// `chrCompanionTable_Prototype`: one row per origin class.
pub const CLASS_TABLE: &str = "chrCompanionTable_Prototype";
/// `contactsPrototype`: the contact list.
pub const CONTACTS_TABLE: &str = "contactsPrototype";
/// `chrCompanionAffectionRankMap_Prototype`: affection value to influence rank map.
pub const AFFECTION_RANK_MAP_TABLE: &str = "chrCompanionAffectionRankMap_Prototype";

/// The info table's map of companion spec id to its row.
const INFO_ROWS: u64 = 0x4000_000a_4e63_e822;
/// Companion row tank kit package reference (`_TankSpec`).
const INFO_TANK_SPEC: u64 = 0x4000_004e_074b_fb28;
/// Companion row DPS kit package reference (`_DpsSpec`).
const INFO_DPS_SPEC: u64 = 0x4000_004e_074b_fb29;
/// Companion row heal kit package reference (`_HealSpec`).
const INFO_HEAL_SPEC: u64 = 0x4000_004e_074b_fb2a;
/// Companion row tank stat package reference (`TankStatPkg`).
const INFO_TANK_STAT_PKG: u64 = 0x4000_0042_7333_5770;
/// Companion row DPS stat package reference (`DpsStatPkg`).
const INFO_DPS_STAT_PKG: u64 = 0x4000_0042_7333_5771;
/// Companion row heal stat package reference (`HealStatPkg`).
const INFO_HEAL_STAT_PKG: u64 = 0x4000_0042_7333_5772;
/// Companion row portrait (`_Portrait`).
const INFO_PORTRAIT: u64 = 0x4000_000c_5b20_6ddf;
/// Companion row male gender flag (`_Gender_Male`).
const INFO_GENDER_MALE: u64 = 0x4000_0010_dae9_0947;
/// Companion row can sell junk flag (`CanSellJunk`).
const INFO_CAN_SELL_JUNK: u64 = 0x4000_0042_a56b_f082;
/// Companion row affection multiplier (`_AffectionMultiplier`).
const INFO_AFFECTION_MULTIPLIER: u64 = 0x4000_000d_dd1e_5927;
/// Companion row unromanced gift interest map (`_Gift_Interest_Unromanced_Map`).
const INFO_GIFT_UNROMANCED: u64 = 0x4000_0008_4901_0a7f;
/// Companion row romanced gift interest map (`_Gift_Interest_Romanced_Map`).
const INFO_GIFT_ROMANCED: u64 = 0x4000_0008_4901_0a80;
/// Spec id to a short name id.
const SPEC_SHORT_NAME: u64 = 0x4000_000b_6e5b_b1b8;
/// Short name id to its text.
const SHORT_NAME_TEXT: u64 = 0x4000_000b_72f7_32d7;
/// The class table's map of origin class id to its row.
const CLASS_ROWS: u64 = 0x4000_0010_520a_476a;
/// A class row's list of companion spec ids.
const CLASS_SPECS: u64 = 0x4000_0007_8f6e_ef53;
/// The contact list's map of NPC record id to contact record id.
const NPCS_TO_CONTACTS: u64 = 0x4000_004e_0309_bd99;
/// The contact list's map of contact id to contact record.
const CONTACTS_BY_ID: u64 = 0x4000_004e_18da_26f8;
/// Contact field: `cntNpcSpec`.
const CNT_NPC_SPEC: u64 = 0x4000_004e_0305_9eef;
/// Contact field: `cntImage`.
const CNT_IMAGE: u64 = 0x4000_004e_0305_9ee9;
/// Contact field: `cntContactCategory`.
const CNT_CONTACT_CATEGORY: u64 = 0x4000_004e_1a61_6338;
/// Contact field: `cntFollowerCategory`.
const CNT_FOLLOWER_CATEGORY: u64 = 0x4000_004e_1a61_6339;
/// Contact field: `cntMaximumInfluence`.
const CNT_MAX_INFLUENCE: u64 = 0x4000_004e_0306_fe78;
/// Contact field: `cntMaximumInfluenceLevel`.
const CNT_MAX_INFLUENCE_LEVEL: u64 = 0x4000_004e_287b_01b8;
/// Contact field: `cntReactivationConditionalId`.
const CNT_REACTIVATION_COND_ID: u64 = 0x4000_03d3_c0c1_6330;
/// Contact field: `cntConditionId`.
const CNT_CONDITION_ID: u64 = 0x4000_0042_94dc_e533;
/// Contact field: `cntAreaId`.
const CNT_AREA_ID: u64 = 0x4000_0042_94dc_e532;
/// Contact field: `cntMapNoteId`.
const CNT_MAP_NOTE_ID: u64 = 0x4000_0042_94dc_e531;
/// Contact field: `cntAlerts`.
const CNT_ALERTS: u64 = 0x4000_0042_a063_cae3;
/// Alert field: `cntAlertOwnerId`.
const CNT_ALERT_OWNER_ID: u64 = 0x4000_0042_a8f0_aa70;
/// Alert field: `cntQuestId`.
const CNT_QUEST_ID: u64 = 0x4000_0042_a063_cae4;
/// `chrCompanionAffectionValueToRankMap` (`map of 9`: rank -> min affection).
const AFFECTION_VALUE_TO_RANK_MAP: u64 = 0x4000_0008_623c_15ef;

/// Shared tank stat package reference ID in `chrCompanionInfo_Prototype`.
pub const SHARED_TANK_STAT_PKG: u64 = 0x7574_066a_18e8_8a66;
/// Shared DPS/Heal stat package reference ID in `chrCompanionInfo_Prototype`.
pub const SHARED_DPS_HEAL_STAT_PKG: u64 = 0x0c11_0bf7_d750_0853;

/// Where a companion's class came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassSource {
    /// `chrCompanionTable_Prototype` lists the companion under that class.
    Table,
    /// Only the record's own name says which class it belongs to.
    FromName,
    /// Nothing says.
    None,
}

/// One companion row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Companion {
    /// The companion's spec id, which is its NPC record's id.
    pub spec: u64,
    /// The install's name for the NPC record.
    pub record: String,
    /// The origin classes that list it, sorted. A ship droid is listed by
    /// four classes, an ordinary companion by one, and a later-expansion
    /// companion by none.
    pub classes: Vec<String>,
    /// Where `class` came from.
    pub class_source: ClassSource,
    /// The on-screen name, from the record's own string reference.
    pub display: Option<String>,
    /// The short key the name tables give it, such as `ashara`.
    pub short: Option<String>,
    /// The `nco.*` contact record it appears under.
    pub contact: Option<String>,
    /// Tank ability package ref (`_TankSpec`).
    pub tank_spec: Option<u64>,
    /// Damage ability package ref (`_DpsSpec`).
    pub dps_spec: Option<u64>,
    /// Heal ability package ref (`_HealSpec`).
    pub heal_spec: Option<u64>,
    /// Tank stat package ref (`TankStatPkg`).
    pub tank_stat_pkg: Option<u64>,
    /// Damage stat package ref (`DpsStatPkg`).
    pub dps_stat_pkg: Option<u64>,
    /// Heal stat package ref (`HealStatPkg`).
    pub heal_stat_pkg: Option<u64>,
    /// Interface portrait path (`_Portrait`, e.g. `img://gfx/portraits/...`).
    pub portrait: Option<String>,
    /// True when `_Gender_Male` is set.
    pub gender_male: bool,
    /// True when `CanSellJunk` is set.
    pub can_sell_junk: bool,
    /// Affection multiplier in per-mille (`1000` = 1.0x).
    pub affection_multiplier_per_mille: i64,
    /// Unromanced gift interest map (`gift_type -> interest`).
    pub gift_interest_unromanced: Vec<(u64, i64)>,
    /// Romanced gift interest map (`gift_type -> interest`).
    pub gift_interest_romanced: Vec<(u64, i64)>,
}

impl Companion {
    /// True when an origin class lists this companion.
    pub fn listed(&self) -> bool {
        self.class_source == ClassSource::Table
    }

    /// Kit package ref id for `role`.
    pub fn kit_spec_for(&self, role: KitRole) -> Option<u64> {
        match role {
            KitRole::Tank => self.tank_spec,
            KitRole::Damage => self.dps_spec,
            KitRole::Heal => self.heal_spec,
        }
    }

    /// Stat package ref id for `role`.
    pub fn stat_pkg_for(&self, role: KitRole) -> Option<u64> {
        match role {
            KitRole::Tank => self.tank_stat_pkg,
            KitRole::Damage => self.dps_stat_pkg,
            KitRole::Heal => self.heal_stat_pkg,
        }
    }

    /// Gift interest level for `gift_type` from the romanced or unromanced map.
    pub fn gift_interest(&self, gift_type: u64, romanced: bool) -> i64 {
        if romanced
            && let Some((_, v)) = self
                .gift_interest_romanced
                .iter()
                .find(|(k, _)| *k == gift_type)
        {
            return *v;
        }
        self.gift_interest_unromanced
            .iter()
            .find(|(k, _)| *k == gift_type)
            .map_or(0, |(_, v)| *v)
    }

    /// Influence gain from giving a gift of `gift_type` with `base_gain`.
    pub fn gift_influence_gain(&self, gift_type: u64, romanced: bool, base_gain: i64) -> i64 {
        let interest = self.gift_interest(gift_type, romanced);
        if interest <= 0 || base_gain <= 0 {
            return 0;
        }
        let mult = if self.affection_multiplier_per_mille > 0 {
            self.affection_multiplier_per_mille
        } else {
            1_000
        };
        (base_gain * interest * mult + 500) / 1_000
    }
}

/// Applies a companion gift using the row's gift interest maps and affection
/// multiplier, clamping to `max_influence`, and returns `(delta, new_influence, new_rank)`.
pub fn apply_gift(
    companion: &Companion,
    roster: &mut sim::companions::CompanionRoster,
    gift_type: u64,
    romanced: bool,
    base_gain: i64,
    max_influence: i64,
    rank_map: &[AffectionRankThreshold],
) -> (i64, i64, u32) {
    let raw_delta = companion.gift_influence_gain(gift_type, romanced, base_gain);
    let current = roster.get(companion.spec).map_or(0, |c| c.influence);
    let clamped = (current + raw_delta).min(max_influence);
    let actual_delta = clamped - current;
    if actual_delta != 0 {
        roster.add_influence(companion.spec, actual_delta);
    }
    let final_influence = roster.get(companion.spec).map_or(clamped, |c| c.influence);
    let rank = rank_for_affection(rank_map, final_influence);
    (actual_delta, final_influence, rank)
}

/// One alert entry on a contact (`cntAlerts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactAlertEntry {
    pub id: u64,
    pub owner_id: Option<u64>,
    pub quest_id: Option<u64>,
    pub name: String,
    pub description: String,
}

/// One contact record (`nco.*`) read from `contactsPrototype`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactEntry {
    pub id: u64,
    pub record: String,
    pub npc_spec: Option<u64>,
    pub name: String,
    pub image: String,
    pub contact_category: i64,
    pub follower_category: i64,
    pub max_influence: i64,
    pub max_influence_level: u32,
    pub reactivation_conditional_id: Option<u64>,
    pub map_note_condition_id: Option<u64>,
    pub area_id: Option<u64>,
    pub map_note_id: Option<u64>,
    pub alerts: Vec<ContactAlertEntry>,
}

/// Clean fallback label for `cntContactCategory` (the 16 numeric category IDs
/// are not yet named in retail string tables).
pub fn contact_category_label(category_id: i64) -> String {
    if category_id == 0 {
        "Companions".to_string()
    } else {
        format!("Category {category_id}")
    }
}

/// Clean fallback label for `cntFollowerCategory` (the 18 numeric category IDs
/// are not yet named in retail string tables).
pub fn follower_category_label(category_id: i64) -> String {
    if category_id == 0 {
        "Followers".to_string()
    } else {
        format!("Follower Group {category_id}")
    }
}

/// Regains a lost companion in `roster` when `cntReactivationConditionalId` is
/// present and `eval_condition` returns `true`.
pub fn check_reactivation(
    contact: &ContactEntry,
    roster: &mut sim::companions::CompanionRoster,
    eval_condition: impl FnOnce(u64) -> bool,
) -> bool {
    let Some(spec) = contact.npc_spec else {
        return false;
    };
    let Some(cond_id) = contact.reactivation_conditional_id else {
        return false;
    };
    if !roster.can_reactivate(spec) {
        return false;
    }
    if eval_condition(cond_id) {
        roster.reactivate(spec)
    } else {
        false
    }
}

/// Reads all contact entries from `contactsPrototype` (`cntContactsById`).
pub fn read_contacts(
    install: &Install,
    catalog: &PrototypeCatalog,
    companions: &[Companion],
) -> Vec<ContactEntry> {
    let Ok(proto) = catalog.fields_by_name(install, CONTACTS_TABLE) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, value) in entries(&proto, CONTACTS_BY_ID) {
        let (Value::Ref(id) | Value::Ref2(id), Value::Ref(nco_id) | Value::Ref2(nco_id)) =
            (key, value)
        else {
            continue;
        };
        let record = catalog
            .name_by_id(install, *nco_id)
            .unwrap_or_else(|| format!("{nco_id:#018x}"));
        let Ok(fields) = catalog.fields_by_name(install, &record) else {
            continue;
        };
        let ref_of = |wanted: u64| {
            fields
                .fields
                .iter()
                .find(|f| f.id == wanted)
                .and_then(|f| match f.value {
                    Value::Ref(r) | Value::Ref2(r) => Some(r),
                    _ => None,
                })
        };
        let int_of = |wanted: u64| {
            fields
                .fields
                .iter()
                .find(|f| f.id == wanted)
                .and_then(|f| match f.value {
                    Value::Int(i) => Some(i),
                    Value::Enum(e) => Some(e),
                    _ => None,
                })
        };
        let str_of = |wanted: u64| {
            fields
                .fields
                .iter()
                .find(|f| f.id == wanted)
                .and_then(|f| match &f.value {
                    Value::Str(s) => Some(s.clone()),
                    _ => None,
                })
        };

        let npc_spec = ref_of(CNT_NPC_SPEC);
        let name = npc_spec
            .and_then(|s| companions.iter().find(|c| c.spec == s))
            .and_then(|c| c.display.clone())
            .unwrap_or_else(|| {
                record
                    .rsplit('.')
                    .next()
                    .unwrap_or(&record)
                    .replace('_', " ")
            });
        let image = str_of(CNT_IMAGE).unwrap_or_default();
        let contact_category = int_of(CNT_CONTACT_CATEGORY).unwrap_or(0);
        let follower_category = int_of(CNT_FOLLOWER_CATEGORY).unwrap_or(0);
        let max_influence = int_of(CNT_MAX_INFLUENCE).unwrap_or(250_000);
        let max_influence_level = int_of(CNT_MAX_INFLUENCE_LEVEL).unwrap_or(50) as u32;
        let reactivation_conditional_id = ref_of(CNT_REACTIVATION_COND_ID);
        let map_note_condition_id = ref_of(CNT_CONDITION_ID);
        let area_id = ref_of(CNT_AREA_ID);
        let map_note_id = ref_of(CNT_MAP_NOTE_ID);

        let mut alerts = Vec::new();
        if let Some(alert_list) = fields
            .fields
            .iter()
            .find(|f| f.id == CNT_ALERTS)
            .and_then(|f| match &f.value {
                Value::List(l) => Some(l),
                _ => None,
            })
        {
            for (idx, item) in alert_list.iter().enumerate() {
                let Value::Object(obj) = item else { continue };
                let owner_id =
                    obj.iter()
                        .find(|f| f.id == CNT_ALERT_OWNER_ID)
                        .and_then(|f| match f.value {
                            Value::Ref(r) | Value::Ref2(r) => Some(r),
                            _ => None,
                        });
                let quest_id =
                    obj.iter()
                        .find(|f| f.id == CNT_QUEST_ID)
                        .and_then(|f| match f.value {
                            Value::Ref(r) | Value::Ref2(r) => Some(r),
                            _ => None,
                        });
                let alert_name = quest_id
                    .and_then(|q| catalog.name_by_id(install, q))
                    .unwrap_or_else(|| format!("Alert: {name}"));
                alerts.push(ContactAlertEntry {
                    id: (*id).wrapping_mul(100).wrapping_add(idx as u64 + 1),
                    owner_id,
                    quest_id,
                    name: alert_name,
                    description: format!("Alliance alert for {name}."),
                });
            }
        }

        out.push(ContactEntry {
            id: *id,
            record,
            npc_spec,
            name,
            image,
            contact_category,
            follower_category,
            max_influence,
            max_influence_level,
            reactivation_conditional_id,
            map_note_condition_id,
            area_id,
            map_note_id,
            alerts,
        });
    }
    out.sort_by_key(|c| (c.contact_category, c.name.clone(), c.id));
    out
}

/// Combat role used to select a companion's kit and stat scaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KitRole {
    Tank,
    Damage,
    Heal,
}

impl From<sim::companions::CompanionRole> for KitRole {
    fn from(r: sim::companions::CompanionRole) -> Self {
        match r {
            sim::companions::CompanionRole::Tank => Self::Tank,
            sim::companions::CompanionRole::Damage => Self::Damage,
            sim::companions::CompanionRole::Heal => Self::Heal,
        }
    }
}

/// Resolved companion ability kit from the install's ability packages.
#[derive(Debug, Clone, PartialEq)]
pub struct CompanionKit {
    pub package_id: u64,
    pub package_name: String,
    pub abilities: loadout::PackageAbilities,
    pub unread: loadout::UnreadEntries,
}

/// One threshold entry from `chrCompanionAffectionValueToRankMap`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AffectionRankThreshold {
    pub rank: u32,
    pub min_affection: f64,
}

/// Tunable companion base stats, level scaling, and influence rank scaling.
#[derive(Debug, Clone, PartialEq)]
pub struct CompanionScaling {
    pub tank_base_health: i64,
    pub tank_health_per_level: i64,
    pub tank_damage_pct: i64,
    pub tank_healing_pct: i64,
    pub tank_defense_per_mille: i32,
    pub tank_armor_per_mille: i32,

    pub dps_base_health: i64,
    pub dps_health_per_level: i64,
    pub dps_damage_pct: i64,
    pub dps_healing_pct: i64,
    pub dps_defense_per_mille: i32,
    pub dps_armor_per_mille: i32,

    pub heal_base_health: i64,
    pub heal_health_per_level: i64,
    pub heal_damage_pct: i64,
    pub heal_healing_pct: i64,
    pub heal_defense_per_mille: i32,
    pub heal_armor_per_mille: i32,

    pub influence_health_per_rank_per_mille: i64,
    pub influence_damage_per_rank_per_mille: i64,
    pub influence_healing_per_rank_per_mille: i64,
    pub influence_presence_per_rank: i64,
}

impl Default for CompanionScaling {
    fn default() -> Self {
        Self {
            tank_base_health: 300,
            tank_health_per_level: 650,
            tank_damage_pct: 85,
            tank_healing_pct: 50,
            tank_defense_per_mille: 150,
            tank_armor_per_mille: 300,
            dps_base_health: 220,
            dps_health_per_level: 480,
            dps_damage_pct: 115,
            dps_healing_pct: 50,
            dps_defense_per_mille: 50,
            dps_armor_per_mille: 150,
            heal_base_health: 220,
            heal_health_per_level: 480,
            heal_damage_pct: 75,
            heal_healing_pct: 120,
            heal_defense_per_mille: 50,
            heal_armor_per_mille: 150,
            influence_health_per_rank_per_mille: 15,
            influence_damage_per_rank_per_mille: 15,
            influence_healing_per_rank_per_mille: 15,
            influence_presence_per_rank: 10,
        }
    }
}

/// Computed stats for a companion at a specific role, level, and influence rank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScaledCompanionStats {
    pub max_hp: i64,
    pub damage_pct: i64,
    pub healing_pct: i64,
    pub defense_per_mille: i32,
    pub armor_per_mille: i32,
    pub presence: i64,
}

impl CompanionScaling {
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::load_from_str(&text),
            Err(_) => Self::default(),
        }
    }

    pub fn load_from_str(text: &str) -> Self {
        let mut s = Self::default();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(k), Some(v)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Ok(val) = v.parse::<i64>() else {
                continue;
            };
            match k {
                "tank_base_health" => s.tank_base_health = val,
                "tank_health_per_level" => s.tank_health_per_level = val,
                "tank_damage_pct" => s.tank_damage_pct = val,
                "tank_healing_pct" => s.tank_healing_pct = val,
                "tank_defense_per_mille" => s.tank_defense_per_mille = val as i32,
                "tank_armor_per_mille" => s.tank_armor_per_mille = val as i32,
                "dps_base_health" => s.dps_base_health = val,
                "dps_health_per_level" => s.dps_health_per_level = val,
                "dps_damage_pct" => s.dps_damage_pct = val,
                "dps_healing_pct" => s.dps_healing_pct = val,
                "dps_defense_per_mille" => s.dps_defense_per_mille = val as i32,
                "dps_armor_per_mille" => s.dps_armor_per_mille = val as i32,
                "heal_base_health" => s.heal_base_health = val,
                "heal_health_per_level" => s.heal_health_per_level = val,
                "heal_damage_pct" => s.heal_damage_pct = val,
                "heal_healing_pct" => s.heal_healing_pct = val,
                "heal_defense_per_mille" => s.heal_defense_per_mille = val as i32,
                "heal_armor_per_mille" => s.heal_armor_per_mille = val as i32,
                "influence_health_per_rank_per_mille" => {
                    s.influence_health_per_rank_per_mille = val
                }
                "influence_damage_per_rank_per_mille" => {
                    s.influence_damage_per_rank_per_mille = val
                }
                "influence_healing_per_rank_per_mille" => {
                    s.influence_healing_per_rank_per_mille = val
                }
                "influence_presence_per_rank" => s.influence_presence_per_rank = val,
                _ => {}
            }
        }
        s
    }

    /// Computes scaled companion stats for `role` (and optional `stat_pkg_id`),
    /// `level` (`1..=80`), and `influence_rank` (`1..=50`).
    pub fn stats_for(
        &self,
        role: KitRole,
        stat_pkg_id: Option<u64>,
        level: u8,
        influence_rank: u32,
    ) -> ScaledCompanionStats {
        let is_tank_pkg = stat_pkg_id == Some(SHARED_TANK_STAT_PKG) || role == KitRole::Tank;
        let (base_hp, hp_per_lvl, dmg_pct, heal_pct, def, armor) = match role {
            KitRole::Tank => (
                self.tank_base_health,
                self.tank_health_per_level,
                self.tank_damage_pct,
                self.tank_healing_pct,
                self.tank_defense_per_mille,
                self.tank_armor_per_mille,
            ),
            KitRole::Damage => (
                self.dps_base_health,
                self.dps_health_per_level,
                self.dps_damage_pct,
                self.dps_healing_pct,
                if is_tank_pkg {
                    self.tank_defense_per_mille
                } else {
                    self.dps_defense_per_mille
                },
                if is_tank_pkg {
                    self.tank_armor_per_mille
                } else {
                    self.dps_armor_per_mille
                },
            ),
            KitRole::Heal => (
                self.heal_base_health,
                self.heal_health_per_level,
                self.heal_damage_pct,
                self.heal_healing_pct,
                if is_tank_pkg {
                    self.tank_defense_per_mille
                } else {
                    self.heal_defense_per_mille
                },
                if is_tank_pkg {
                    self.tank_armor_per_mille
                } else {
                    self.heal_armor_per_mille
                },
            ),
        };
        let lvl = i64::from(level.max(1) - 1);
        let rank_steps = i64::from(influence_rank.saturating_sub(1));
        let raw_hp = (base_hp + lvl * hp_per_lvl) * 100; // in centi-HP
        let hp_mult = 1_000 + rank_steps * self.influence_health_per_rank_per_mille;
        let max_hp = (raw_hp * hp_mult / 1_000).max(100);
        let damage_pct =
            dmg_pct * (1_000 + rank_steps * self.influence_damage_per_rank_per_mille) / 1_000;
        let healing_pct =
            heal_pct * (1_000 + rank_steps * self.influence_healing_per_rank_per_mille) / 1_000;
        let presence = rank_steps * self.influence_presence_per_rank;
        ScaledCompanionStats {
            max_hp,
            damage_pct,
            healing_pct,
            defense_per_mille: def,
            armor_per_mille: armor,
            presence,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roster {
    pub companions: Vec<Companion>,
    /// How many rows the class table holds, zero when it will not read.
    pub class_rows: usize,
    /// Tables that would not read. An empty list means every table was read.
    pub warnings: Vec<String>,
}

impl Roster {
    /// The companions one origin class owns, in the roster's order.
    pub fn of_class<'a>(&'a self, class: &'a str) -> impl Iterator<Item = &'a Companion> {
        self.companions
            .iter()
            .filter(move |c| c.listed() && c.classes.iter().any(|x| x == class))
    }

    /// The companions no origin class lists.
    pub fn unlisted(&self) -> impl Iterator<Item = &Companion> {
        self.companions.iter().filter(|c| !c.listed())
    }

    pub fn by_name(&self, display: &str) -> Option<&Companion> {
        self.companions.iter().find(|c| {
            c.display
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(display))
        })
    }
}

/// The class a record's name gives it, if any. This is a fallback: the class
/// table is the authored answer.
pub fn class_of(record: &str) -> String {
    let mut parts = record.split('.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("npc"), Some("companion"), Some(class)) => class.to_string(),
        _ => String::new(),
    }
}

/// The class an origin class record names, from its own name
/// (`class.pc.sith_warrior` gives `sith_warrior`).
fn class_of_class_record(record: &str) -> String {
    record.rsplit('.').next().unwrap_or(record).to_string()
}

/// Every companion the install holds. A table that will not read is named in
/// the roster's warnings rather than guessed at.
pub fn read(install: &Install, catalog: &PrototypeCatalog, language: &str) -> Roster {
    let mut warnings = Vec::new();

    let info = match catalog.fields_by_name(install, INFO_TABLE) {
        Ok(fields) => fields,
        Err(e) => {
            warnings.push(format!("{INFO_TABLE}: {e}"));
            return Roster {
                companions: Vec::new(),
                class_rows: 0,
                warnings,
            };
        }
    };
    let row_refs = info_row_refs(&info);
    let specs: Vec<u64> = object_keys(&info, INFO_ROWS);
    let short_names = short_names(&info);

    let (classes, class_rows) = match catalog.fields_by_name(install, CLASS_TABLE) {
        Ok(fields) => class_rows(install, catalog, &fields),
        Err(e) => {
            warnings.push(format!("{CLASS_TABLE}: {e}"));
            (HashMap::new(), 0)
        }
    };

    let contacts = match contact_names(install, catalog) {
        Ok(map) => map,
        Err(e) => {
            warnings.push(format!("{CONTACTS_TABLE}: {e}"));
            HashMap::new()
        }
    };

    let mut name_cache: HashMap<String, Option<HashMap<u64, String>>> = HashMap::new();
    let mut companions: Vec<Companion> = specs
        .into_iter()
        .map(|spec| {
            let record = match catalog.name_by_id(install, spec) {
                Some(name) => name,
                None => format!("{spec:#018x}"),
            };
            let (classes, class_source) = class_for(spec, &classes, &record);
            let display = catalog
                .fields_by_name(install, &record)
                .ok()
                .and_then(|fields| display_name(install, language, &fields, &mut name_cache));
            let refs = row_refs.get(&spec);
            Companion {
                spec,
                display,
                short: short_names.get(&spec).cloned(),
                contact: contacts.get(&spec).cloned(),
                record,
                classes,
                class_source,
                tank_spec: refs.and_then(|r| r.tank_spec),
                dps_spec: refs.and_then(|r| r.dps_spec),
                heal_spec: refs.and_then(|r| r.heal_spec),
                tank_stat_pkg: refs.and_then(|r| r.tank_stat_pkg),
                dps_stat_pkg: refs.and_then(|r| r.dps_stat_pkg),
                heal_stat_pkg: refs.and_then(|r| r.heal_stat_pkg),
                portrait: refs.and_then(|r| r.portrait.clone()),
                gender_male: refs.is_some_and(|r| r.gender_male),
                can_sell_junk: refs.is_some_and(|r| r.can_sell_junk),
                affection_multiplier_per_mille: refs
                    .map_or(1_000, |r| r.affection_multiplier_per_mille),
                gift_interest_unromanced: refs
                    .map_or_else(Vec::new, |r| r.gift_interest_unromanced.clone()),
                gift_interest_romanced: refs
                    .map_or_else(Vec::new, |r| r.gift_interest_romanced.clone()),
            }
        })
        .collect();
    let first = |c: &Companion| {
        c.classes
            .first()
            .map(String::as_str)
            .unwrap_or("")
            .to_string()
    };
    companions.sort_by(|a, b| {
        (first(a), a.record.clone(), a.spec).cmp(&(first(b), b.record.clone(), b.spec))
    });

    Roster {
        companions,
        class_rows,
        warnings,
    }
}

/// The class table's answer, else the record name's.
fn class_for(
    spec: u64,
    from_table: &HashMap<u64, Vec<String>>,
    record: &str,
) -> (Vec<String>, ClassSource) {
    if let Some(classes) = from_table.get(&spec) {
        return (classes.clone(), ClassSource::Table);
    }
    let class = class_of(record);
    if class.is_empty() {
        (Vec::new(), ClassSource::None)
    } else {
        (vec![class], ClassSource::FromName)
    }
}

/// A map field's entries, or nothing when the field is absent or not a map.
fn entries<'a>(fields: &'a Fields, id: u64) -> &'a [(Value, Value)] {
    match fields.fields.iter().find(|f| f.id == id).map(|f| &f.value) {
        Some(Value::Map(map)) => map.as_slice(),
        _ => &[],
    }
}

#[derive(Debug, Clone)]
struct InfoRowRefs {
    tank_spec: Option<u64>,
    dps_spec: Option<u64>,
    heal_spec: Option<u64>,
    tank_stat_pkg: Option<u64>,
    dps_stat_pkg: Option<u64>,
    heal_stat_pkg: Option<u64>,
    portrait: Option<String>,
    gender_male: bool,
    can_sell_junk: bool,
    affection_multiplier_per_mille: i64,
    gift_interest_unromanced: Vec<(u64, i64)>,
    gift_interest_romanced: Vec<(u64, i64)>,
}

fn info_row_refs(fields: &Fields) -> HashMap<u64, InfoRowRefs> {
    let mut out = HashMap::new();
    for (key, value) in entries(fields, INFO_ROWS) {
        let (Value::Ref(spec), Value::Object(row)) = (key, value) else {
            continue;
        };
        let ref_of = |wanted: u64| {
            row.iter()
                .find(|f| f.id == wanted)
                .and_then(|f| match f.value {
                    Value::Ref(id) | Value::Ref2(id) => Some(id),
                    _ => None,
                })
        };
        let str_of = |wanted: u64| {
            row.iter()
                .find(|f| f.id == wanted)
                .and_then(|f| match &f.value {
                    Value::Str(s) if !s.is_empty() => Some(s.clone()),
                    _ => None,
                })
        };
        let bool_of = |wanted: u64| {
            row.iter()
                .find(|f| f.id == wanted)
                .is_some_and(|f| matches!(f.value, Value::Bool(true)))
        };
        let mult = row
            .iter()
            .find(|f| f.id == INFO_AFFECTION_MULTIPLIER)
            .and_then(|f| match f.value {
                Value::Float(v) if v.is_finite() => Some((v * 1_000.0).round() as i64),
                Value::Int(v) => Some(v * 1_000),
                _ => None,
            })
            .unwrap_or(1_000);
        let map_of = |wanted: u64| -> Vec<(u64, i64)> {
            let Some(f) = row.iter().find(|f| f.id == wanted) else {
                return Vec::new();
            };
            let Value::Map(entries) = &f.value else {
                return Vec::new();
            };
            entries
                .iter()
                .filter_map(|(k, v)| {
                    let key_id = match k {
                        Value::Enum(e) => *e as u64,
                        Value::Int(i) => *i as u64,
                        Value::Ref(r) | Value::Ref2(r) => *r,
                        _ => return None,
                    };
                    let val = match v {
                        Value::Int(i) => *i,
                        Value::Enum(e) => *e,
                        Value::Float(x) => x.round() as i64,
                        _ => return None,
                    };
                    Some((key_id, val))
                })
                .collect()
        };
        out.insert(
            *spec,
            InfoRowRefs {
                tank_spec: ref_of(INFO_TANK_SPEC),
                dps_spec: ref_of(INFO_DPS_SPEC),
                heal_spec: ref_of(INFO_HEAL_SPEC),
                tank_stat_pkg: ref_of(INFO_TANK_STAT_PKG),
                dps_stat_pkg: ref_of(INFO_DPS_STAT_PKG),
                heal_stat_pkg: ref_of(INFO_HEAL_STAT_PKG),
                portrait: str_of(INFO_PORTRAIT),
                gender_male: bool_of(INFO_GENDER_MALE),
                can_sell_junk: bool_of(INFO_CAN_SELL_JUNK),
                affection_multiplier_per_mille: mult,
                gift_interest_unromanced: map_of(INFO_GIFT_UNROMANCED),
                gift_interest_romanced: map_of(INFO_GIFT_ROMANCED),
            },
        );
    }
    out
}

/// Formats the `apc.companion.weapon_set.<weapon>.<role>` package name for a
/// weapon family and role.
pub fn weapon_set_package_name(weapon_family: &str, role: KitRole) -> String {
    let suffix = match (weapon_family, role) {
        ("atst", KitRole::Tank) => "basilisk_tank",
        ("atst", KitRole::Damage) => "basilisk_dps",
        ("atst", KitRole::Heal) => "basilisk_healer",
        ("techblade_dark", KitRole::Heal) => "heal",
        (_, KitRole::Tank) => "tank",
        (_, KitRole::Damage) => "dps",
        (_, KitRole::Heal) => "healer",
    };
    format!("apc.companion.weapon_set.{weapon_family}.{suffix}")
}

/// Resolves a companion's kit from `weapon_family_override` (if provided and
/// present in `source`), falling back to `_TankSpec` / `_DpsSpec` / `_HealSpec`
/// on `companion`. Abilities are kept in package order.
pub fn resolve_kit_package(
    source: &dyn PrototypeSource,
    companion: &Companion,
    role: KitRole,
    weapon_family_override: Option<&str>,
) -> Option<CompanionKit> {
    if let Some(family) = weapon_family_override {
        let pkg_name = weapon_set_package_name(family, role);
        if let Ok(fields) = source.fields_by_name(&pkg_name) {
            let pkg_id = source.id_by_name(&pkg_name).unwrap_or(0);
            let (abilities, unread) = loadout::read_package(source, &fields);
            return Some(CompanionKit {
                package_id: pkg_id,
                package_name: pkg_name,
                abilities,
                unread,
            });
        }
    }

    let pkg_id = companion.kit_spec_for(role)?;
    let (pkg_name, fields) = source.fields_and_name_by_id(pkg_id).ok()?;
    let (abilities, unread) = loadout::read_package(source, &fields);
    Some(CompanionKit {
        package_id: pkg_id,
        package_name: pkg_name,
        abilities,
        unread,
    })
}

/// Convenience wrapper for [`resolve_kit_package`] against a live install and catalog.
pub fn resolve_kit_for_install(
    install: &Install,
    catalog: &PrototypeCatalog,
    companion: &Companion,
    role: KitRole,
    weapon_family_override: Option<&str>,
) -> Option<CompanionKit> {
    let source = InstallSource { catalog, install };
    resolve_kit_package(&source, companion, role, weapon_family_override)
}

/// Converts a resolved [`CompanionKit`] into `sim::AbilityDef` entries in
/// package order, scaling damage and healing by `stats`.
pub fn build_kit_abilities(
    kit: &CompanionKit,
    tables: &Tables,
    keys: &Keys,
    level: u8,
    stats: &ScaledCompanionStats,
) -> Vec<(sim::AbilityDef, loadout::Entry)> {
    let caster = Caster {
        off_hand: None,
        attacker: Attacker::Toughness(8),
        level: level.max(1),
        bonus_damage: 0.0,
        weapon: None,
    };
    let mut out = Vec::new();
    for (ability, entry) in &kit.abilities {
        if ability.numbers.passive {
            continue;
        }
        if let Ok(mut def) = definition_from_record(ability, tables, keys, caster) {
            if def.range == 0 && (!ability.meta.areas.is_empty() || !ability.damage.is_empty()) {
                def.range = sim::MELEE_REACH;
            }
            if def.damage > 0 {
                def.damage = (def.damage * stats.damage_pct / 100).max(1);
            }
            if let Some(ref mut h) = def.heal {
                h.standard_health *= stats.healing_pct as f32 / 100.0;
            }
            out.push((def, entry.clone()));
        }
    }
    out
}

/// Reads the 9-entry `chrCompanionAffectionValueToRankMap` from
/// `chrCompanionAffectionRankMap_Prototype`.
pub fn read_affection_rank_map(
    source: &dyn PrototypeSource,
) -> Result<Vec<AffectionRankThreshold>, String> {
    let fields = source.fields_by_name(AFFECTION_RANK_MAP_TABLE)?;
    let mut out = Vec::new();
    for (k, v) in entries(&fields, AFFECTION_VALUE_TO_RANK_MAP) {
        let rank = match k {
            Value::Enum(r) | Value::Int(r) if *r >= 0 => *r as u32,
            _ => continue,
        };
        let min_affection = match v {
            Value::Float(f) => *f as f64,
            Value::Int(i) => *i as f64,
            _ => continue,
        };
        out.push(AffectionRankThreshold {
            rank,
            min_affection,
        });
    }
    out.sort_by(|a, b| a.rank.cmp(&b.rank));
    Ok(out)
}

/// Maps an affection/influence value to its rank using `map`, defaulting to `1`.
pub fn rank_for_affection(map: &[AffectionRankThreshold], affection: i64) -> u32 {
    let val = affection as f64;
    let mut rank = 1;
    for entry in map {
        if val >= entry.min_affection {
            rank = entry.rank.max(rank);
        }
    }
    rank
}

/// The object ids a map uses as keys.
fn object_keys(fields: &Fields, id: u64) -> Vec<u64> {
    entries(fields, id)
        .iter()
        .filter_map(|(key, _)| match key {
            Value::Ref(spec) => Some(*spec),
            _ => None,
        })
        .collect()
}

/// The short name each companion spec carries, from the two name maps.
fn short_names(fields: &Fields) -> HashMap<u64, String> {
    let mut text: HashMap<i64, String> = HashMap::new();
    for (key, value) in entries(fields, SHORT_NAME_TEXT) {
        if let (Value::Int(id), Value::Str(s)) = (key, value) {
            text.insert(*id, s.clone());
        }
    }
    let mut out = HashMap::new();
    for (key, value) in entries(fields, SPEC_SHORT_NAME) {
        if let (Value::Ref(spec), Value::Int(id)) = (key, value)
            && let Some(s) = text.get(id)
        {
            out.insert(*spec, s.clone());
        }
    }
    out
}

/// Every origin class row's companion list, as spec id to the classes that
/// list it.
fn class_rows(
    install: &Install,
    catalog: &PrototypeCatalog,
    fields: &Fields,
) -> (HashMap<u64, Vec<String>>, usize) {
    let mut out: HashMap<u64, Vec<String>> = HashMap::new();
    let rows = entries(fields, CLASS_ROWS).len();
    for (key, value) in entries(fields, CLASS_ROWS) {
        let (Value::Ref(class_id), Value::Object(row)) = (key, value) else {
            continue;
        };
        let Some(name) = catalog.name_by_id(install, *class_id) else {
            continue;
        };
        let class = class_of_class_record(&name);
        if let Some(Value::List(specs)) = row.iter().find(|f| f.id == CLASS_SPECS).map(|f| &f.value)
        {
            for spec in specs {
                if let Value::Ref(spec) = spec {
                    let classes = out.entry(*spec).or_default();
                    if !classes.contains(&class) {
                        classes.push(class.clone());
                    }
                }
            }
        }
    }
    for classes in out.values_mut() {
        classes.sort();
    }
    (out, rows)
}

/// The `nco.*` record each NPC appears under.
fn contact_names(
    install: &Install,
    catalog: &PrototypeCatalog,
) -> Result<HashMap<u64, String>, String> {
    let fields = catalog.fields_by_name(install, CONTACTS_TABLE)?;
    let mut out = HashMap::new();
    for (key, value) in entries(&fields, NPCS_TO_CONTACTS) {
        if let (Value::Ref(npc), Value::Ref(contact)) = (key, value)
            && let Some(name) = catalog.name_by_id(install, *contact)
        {
            out.insert(*npc, name);
        }
    }
    Ok(out)
}

/// The on-screen name a record points at, from its own string table (cached
/// per table).
///
/// A string reference names its table with the `str.` prefix (`str.npc`), and
/// [`stb::path`] wants the bare name, so the prefix comes off here.
fn display_name(
    install: &Install,
    language: &str,
    fields: &Fields,
    cache: &mut HashMap<String, Option<HashMap<u64, String>>>,
) -> Option<String> {
    let (table, id) = cnv::string_ref(&fields.fields)?;
    let table = table.strip_prefix("str.").unwrap_or(&table).to_string();
    let parsed = cache.entry(table.clone()).or_insert_with_key(|table| {
        let bytes = install.read(&stb::path(language, table))?.ok()?;
        let entries = stb::read(&bytes).ok()?;
        let mut map: HashMap<u64, String> = HashMap::with_capacity(entries.len());
        for e in entries {
            if e.text.is_empty() {
                continue;
            }
            let base = e.id & !0xffff_ffff;
            if e.id & 0xffff_ffff == 0 {
                map.insert(base, e.text.to_string());
            } else {
                map.entry(base).or_insert_with(|| e.text.to_string());
            }
            map.entry(e.id).or_insert_with(|| e.text.to_string());
        }
        Some(map)
    });
    let map = parsed.as_ref()?;
    map.get(&(id & !0xffff_ffff))
        .or_else(|| map.get(&id))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_records_own_name_says_the_class() {
        assert_eq!(class_of("npc.companion.jedi_knight.t7"), "jedi_knight");
        assert_eq!(
            class_of("npc.companion.imperial_agent.kaliyo"),
            "imperial_agent"
        );
        assert_eq!(class_of("npc.location.ship.generic.c2n2"), "");
        assert_eq!(class_of("npc.companion"), "");
        assert_eq!(class_of("abl.knight.slash"), "");
    }

    #[test]
    fn an_origin_class_record_names_its_class() {
        assert_eq!(
            class_of_class_record("class.pc.sith_warrior"),
            "sith_warrior"
        );
        assert_eq!(class_of_class_record("class.pc.trooper"), "trooper");
    }

    #[test]
    fn the_class_table_wins_over_the_record_name() {
        let mut table = HashMap::new();
        table.insert(1u64, vec!["smuggler".to_string()]);
        let (classes, source) = class_for(1, &table, "npc.companion.jedi_knight.t7");
        assert_eq!(classes, ["smuggler"]);
        assert_eq!(source, ClassSource::Table);
    }

    #[test]
    fn a_companion_listed_by_four_classes_keeps_all_four() {
        let mut table = HashMap::new();
        table.insert(
            1u64,
            vec![
                "bounty_hunter".to_string(),
                "imperial_agent".to_string(),
                "sith_sorcerer".to_string(),
                "sith_warrior".to_string(),
            ],
        );
        let (classes, source) = class_for(1, &table, "npc.companion.generic.2vr8");
        assert_eq!(classes.len(), 4);
        assert_eq!(source, ClassSource::Table);
    }

    #[test]
    fn a_companion_no_class_lists_is_marked_unlisted() {
        let table = HashMap::new();
        let (classes, source) = class_for(2, &table, "npc.companion.alliance.zenith");
        assert_eq!(classes, ["alliance"]);
        assert_eq!(source, ClassSource::FromName);

        let (classes, source) = class_for(3, &table, "npc.companion");
        assert!(classes.is_empty());
        assert_eq!(source, ClassSource::None);
    }

    #[test]
    fn the_roster_filters_by_class() {
        let roster = Roster {
            companions: vec![
                Companion {
                    spec: 1,
                    record: "npc.companion.jedi_knight.t7".into(),
                    classes: vec!["jedi_knight".into()],
                    class_source: ClassSource::Table,
                    display: Some("T7-O1".into()),
                    short: Some("t7".into()),
                    contact: Some("nco.companions_original.jedi_knight.t7".into()),
                    tank_spec: None,
                    dps_spec: None,
                    heal_spec: None,
                    tank_stat_pkg: None,
                    dps_stat_pkg: None,
                    heal_stat_pkg: None,
                    portrait: None,
                    gender_male: true,
                    can_sell_junk: true,
                    affection_multiplier_per_mille: 1_000,
                    gift_interest_unromanced: Vec::new(),
                    gift_interest_romanced: Vec::new(),
                },
                Companion {
                    spec: 2,
                    record: "npc.companion.jedi_knight.doc".into(),
                    classes: vec!["jedi_knight".into()],
                    class_source: ClassSource::Table,
                    display: Some("Doc".into()),
                    short: Some("doc".into()),
                    contact: None,
                    tank_spec: None,
                    dps_spec: None,
                    heal_spec: None,
                    tank_stat_pkg: None,
                    dps_stat_pkg: None,
                    heal_stat_pkg: None,
                    portrait: None,
                    gender_male: true,
                    can_sell_junk: true,
                    affection_multiplier_per_mille: 1_000,
                    gift_interest_unromanced: Vec::new(),
                    gift_interest_romanced: Vec::new(),
                },
                Companion {
                    spec: 3,
                    record: "npc.companion.alliance.zenith".into(),
                    classes: vec!["alliance".into()],
                    class_source: ClassSource::FromName,
                    display: None,
                    short: None,
                    contact: None,
                    tank_spec: None,
                    dps_spec: None,
                    heal_spec: None,
                    tank_stat_pkg: None,
                    dps_stat_pkg: None,
                    heal_stat_pkg: None,
                    portrait: None,
                    gender_male: true,
                    can_sell_junk: true,
                    affection_multiplier_per_mille: 1_000,
                    gift_interest_unromanced: Vec::new(),
                    gift_interest_romanced: Vec::new(),
                },
            ],
            class_rows: 1,
            warnings: Vec::new(),
        };
        assert_eq!(roster.of_class("jedi_knight").count(), 2);
        assert_eq!(roster.of_class("trooper").count(), 0);
        assert_eq!(roster.unlisted().count(), 1);
        assert_eq!(roster.of_class("alliance").count(), 0);
        assert_eq!(
            roster.by_name("doc").unwrap().record,
            "npc.companion.jedi_knight.doc"
        );
        assert!(roster.by_name("nobody").is_none());
    }

    struct FakeKitSource {
        by_name: HashMap<String, (u64, Fields)>,
        by_id: HashMap<u64, (String, Fields)>,
    }

    impl FakeKitSource {
        fn new() -> Self {
            Self {
                by_name: HashMap::new(),
                by_id: HashMap::new(),
            }
        }
        fn insert(&mut self, id: u64, name: &str, fields: Vec<fmt_swtor::gom::fields::Field>) {
            let f = Fields {
                header_ids: Vec::new(),
                class: 0,
                fields,
            };
            self.by_name.insert(name.to_string(), (id, f.clone()));
            self.by_id.insert(id, (name.to_string(), f));
        }
    }

    impl PrototypeSource for FakeKitSource {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.by_name
                .get(name)
                .map(|(_, f)| f.clone())
                .ok_or_else(|| format!("missing {name}"))
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            self.by_id
                .get(&id)
                .cloned()
                .ok_or_else(|| format!("missing {id:#x}"))
        }
        fn id_by_name(&self, name: &str) -> Option<u64> {
            self.by_name.get(name).map(|(id, _)| *id)
        }
    }

    fn field(id: u64, value: Value) -> fmt_swtor::gom::fields::Field {
        fmt_swtor::gom::fields::Field { id, kind: 0, value }
    }

    #[test]
    fn info_row_refs_and_kit_resolution_with_weapon_override() {
        let row = Value::Object(vec![
            field(INFO_TANK_SPEC, Value::Ref(0x101)),
            field(INFO_DPS_SPEC, Value::Ref(0x102)),
            field(INFO_HEAL_SPEC, Value::Ref(0x103)),
            field(INFO_TANK_STAT_PKG, Value::Ref(SHARED_TANK_STAT_PKG)),
            field(INFO_DPS_STAT_PKG, Value::Ref(SHARED_DPS_HEAL_STAT_PKG)),
            field(INFO_HEAL_STAT_PKG, Value::Ref(SHARED_DPS_HEAL_STAT_PKG)),
        ]);
        let info = Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: vec![field(INFO_ROWS, Value::Map(vec![(Value::Ref(0x999), row)]))],
        };
        let refs = info_row_refs(&info);
        let r = refs.get(&0x999).unwrap();
        assert_eq!(r.tank_spec, Some(0x101));
        assert_eq!(r.dps_spec, Some(0x102));
        assert_eq!(r.heal_spec, Some(0x103));
        assert_eq!(r.tank_stat_pkg, Some(SHARED_TANK_STAT_PKG));
        assert_eq!(r.dps_stat_pkg, Some(SHARED_DPS_HEAL_STAT_PKG));

        let mut src = FakeKitSource::new();
        src.insert(0x201, "abl.companion.shot", vec![]);
        src.insert(0x202, "abl.companion.snipe", vec![]);
        src.insert(
            0x102,
            "apc.companion.weapon_set.blaster.dps",
            vec![field(
                fmt_swtor::gom::known::ABL_PACKAGE_ABILITIES_LIST,
                Value::Map(vec![(Value::Ref(0x201), Value::Object(vec![]))]),
            )],
        );
        src.insert(
            0x104,
            "apc.companion.weapon_set.sniper_rifle.dps",
            vec![field(
                fmt_swtor::gom::known::ABL_PACKAGE_ABILITIES_LIST,
                Value::Map(vec![(Value::Ref(0x202), Value::Object(vec![]))]),
            )],
        );
        let comp = Companion {
            spec: 0x999,
            record: "npc.companion.test".into(),
            classes: vec![],
            class_source: ClassSource::None,
            display: None,
            short: None,
            contact: None,
            tank_spec: r.tank_spec,
            dps_spec: r.dps_spec,
            heal_spec: r.heal_spec,
            tank_stat_pkg: r.tank_stat_pkg,
            dps_stat_pkg: r.dps_stat_pkg,
            heal_stat_pkg: r.heal_stat_pkg,
            portrait: None,
            gender_male: false,
            can_sell_junk: true,
            affection_multiplier_per_mille: 1_000,
            gift_interest_unromanced: Vec::new(),
            gift_interest_romanced: Vec::new(),
        };

        // Direct resolution from _DpsSpec.
        let kit = resolve_kit_package(&src, &comp, KitRole::Damage, None).unwrap();
        assert_eq!(kit.package_name, "apc.companion.weapon_set.blaster.dps");
        assert_eq!(kit.abilities[0].0.name, "abl.companion.shot");

        // Weapon family override resolves sniper_rifle.dps.
        let override_kit =
            resolve_kit_package(&src, &comp, KitRole::Damage, Some("sniper_rifle")).unwrap();
        assert_eq!(
            override_kit.package_name,
            "apc.companion.weapon_set.sniper_rifle.dps"
        );
        assert_eq!(override_kit.abilities[0].0.name, "abl.companion.snipe");

        // Unknown weapon family falls back to _DpsSpec.
        let fallback_kit =
            resolve_kit_package(&src, &comp, KitRole::Damage, Some("nonexistent")).unwrap();
        assert_eq!(
            fallback_kit.package_name,
            "apc.companion.weapon_set.blaster.dps"
        );
    }

    #[test]
    fn affection_rank_map_and_influence_scaling() {
        let mut src = FakeKitSource::new();
        src.insert(
            0xe000_c7c8_a834_fe5d,
            AFFECTION_RANK_MAP_TABLE,
            vec![field(
                AFFECTION_VALUE_TO_RANK_MAP,
                Value::Map(vec![
                    (Value::Enum(1), Value::Float(-1000.0)),
                    (Value::Enum(2), Value::Float(3600.0)),
                    (Value::Enum(3), Value::Float(10000.0)),
                    (Value::Enum(4), Value::Float(22500.0)),
                    (Value::Enum(5), Value::Float(40000.0)),
                    (Value::Enum(6), Value::Float(90000.0)),
                    (Value::Enum(7), Value::Float(160000.0)),
                    (Value::Enum(8), Value::Float(250000.0)),
                    (Value::Enum(9), Value::Float(360000.0)),
                ]),
            )],
        );
        let map = read_affection_rank_map(&src).unwrap();
        assert_eq!(map.len(), 9);
        assert_eq!(rank_for_affection(&map, 0), 1);
        assert_eq!(rank_for_affection(&map, 3600), 2);
        assert_eq!(rank_for_affection(&map, 40000), 5);
        assert_eq!(rank_for_affection(&map, 250000), 8);

        let scaling = CompanionScaling::default();
        let r1 = scaling.stats_for(KitRole::Damage, Some(SHARED_DPS_HEAL_STAT_PKG), 50, 1);
        let r10 = scaling.stats_for(KitRole::Damage, Some(SHARED_DPS_HEAL_STAT_PKG), 50, 10);
        let tank = scaling.stats_for(KitRole::Tank, Some(SHARED_TANK_STAT_PKG), 50, 1);
        assert!(r10.max_hp > r1.max_hp, "higher influence rank increases HP");
        assert!(
            r10.damage_pct > r1.damage_pct,
            "higher influence rank increases damage"
        );
        assert!(
            tank.max_hp > r1.max_hp,
            "tank stat package yields higher HP"
        );
    }

    #[test]
    fn gift_interest_maps_and_apply_gift_with_rank_thresholds() {
        let comp = Companion {
            spec: 0xe000_1111_2222_3333,
            record: "npc.companion.jedi_knight.kira_carsen".into(),
            classes: vec!["jedi_knight".into()],
            class_source: ClassSource::Table,
            display: Some("Kira Carsen".into()),
            short: Some("kira".into()),
            contact: None,
            tank_spec: None,
            dps_spec: None,
            heal_spec: None,
            tank_stat_pkg: None,
            dps_stat_pkg: None,
            heal_stat_pkg: None,
            portrait: Some("img://gfx/portraits/companions/kira_carsen.dds".into()),
            gender_male: false,
            can_sell_junk: true,
            affection_multiplier_per_mille: 1_000,
            gift_interest_unromanced: vec![(1, 3), (2, 1), (3, 0)],
            gift_interest_romanced: vec![(2, 4)],
        };
        let rank_map = vec![
            AffectionRankThreshold {
                rank: 1,
                min_affection: -1000.0,
            },
            AffectionRankThreshold {
                rank: 2,
                min_affection: 3600.0,
            },
            AffectionRankThreshold {
                rank: 3,
                min_affection: 10000.0,
            },
        ];
        let mut roster = sim::companions::CompanionRoster::default();
        roster.grant(comp.spec);

        // Disliked/zero-interest gift gives 0.
        let (d0, inf0, r0) = apply_gift(&comp, &mut roster, 3, false, 1500, 250_000, &rank_map);
        assert_eq!((d0, inf0, r0), (0, 0, 1));

        // Liked unromanced gift (interest=3 * 1500 = 4500 -> rank 2).
        let (d1, inf1, r1) = apply_gift(&comp, &mut roster, 1, false, 1500, 250_000, &rank_map);
        assert_eq!((d1, inf1, r1), (4500, 4500, 2));

        // Romanced override (interest=4 * 1500 = 6000 -> total 10500 -> rank 3).
        let (d2, inf2, r2) = apply_gift(&comp, &mut roster, 2, true, 1500, 250_000, &rank_map);
        assert_eq!((d2, inf2, r2), (6000, 10500, 3));
    }

    #[test]
    fn contact_reactivation_restores_lost_companion_when_condition_holds() {
        let contact = ContactEntry {
            id: 4001,
            record: "nco.companions_kotfe.jedi_knight.kira_carsen".into(),
            npc_spec: Some(0xe000_1111_2222_3333),
            name: "Kira Carsen".into(),
            image: "companions/kira_carsen".into(),
            contact_category: 3599878378750234,
            follower_category: 3599878378750249,
            max_influence: 250_000,
            max_influence_level: 50,
            reactivation_conditional_id: Some(0xe000_9999),
            map_note_condition_id: None,
            area_id: Some(0x1111),
            map_note_id: Some(0x2222),
            alerts: Vec::new(),
        };
        let mut roster = sim::companions::CompanionRoster::default();
        roster.grant(0xe000_1111_2222_3333);
        roster.set_influence(0xe000_1111_2222_3333, 55_000);
        roster.set_unlocked(0xe000_1111_2222_3333, false);

        assert!(!check_reactivation(&contact, &mut roster, |_| false));
        assert!(!roster.is_unlocked(0xe000_1111_2222_3333));

        assert!(check_reactivation(&contact, &mut roster, |id| id == 0xe000_9999));
        assert!(roster.is_unlocked(0xe000_1111_2222_3333));
        assert_eq!(roster.get(0xe000_1111_2222_3333).unwrap().influence, 55_000);
        assert_eq!(contact_category_label(0), "Companions");
        assert_eq!(
            contact_category_label(3599878378750234),
            "Category 3599878378750234"
        );
        assert_eq!(
            follower_category_label(3599878378750249),
            "Follower Group 3599878378750249"
        );
    }
}
