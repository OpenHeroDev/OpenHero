//! Binary-faithful Character Sheet and Inventory state and synchronization.
//!
//! All invoke names, argument lists, and container constants in this module
//! match SWTOR's `ui_hud.swf` bytecode:
//! - `as.HSLEnums.Enums` (sprite 21319): `CON_DRAGGER_*` constants.
//! - `as.UI.Window.CharacterSheet.SlotPanel` (sprite 20518): `setupSlotValues`
//!   (`getsPlayerEquipmentSlots` 10-tuples), `onChangedEquipmentSlot`,
//!   `setHideHelmet(canUseHideHelmet, hideHelmet)`, `onPlayerSlotPress`
//!   (drags by `slot.getId()` = `item.id`), and `dropDragger` (drops by
//!   `slot.slotIndex` = 1-based equipment slot `1..=15`).
//! - `as.UI.Window.CharacterSheet.GearPanel` (sprite 20607): `setName`,
//!   `setInfo`, `setPlayerDamageStat`, `setPlayerSurvivabilityStat`,
//!   `setPlayerSupportStat`, and `setPlayerItemRankStat`.
//! - `as.InvokeFunctions` (sprite 21619): `setPlayerName`, `setPlayerLevel`,
//!   and `setPlayerClass` update `as.VariablesPlayer` before dispatching.

use bevy::prelude::*;
use flash_hud::panels::{CharacterSheetInfo, ItemEntry, item_slot_tuple};
use flash_hud::{HudThread, Value};
use swtor_world::gear_rules::{GearNeeds, Unmet, Wearer};

use super::PLAYER_ID;

/// Number of player equipment slots in `GearPanel` (`1..=15`, `nSlotOffset = 1`).
pub(crate) const EQUIP_SLOT_COUNT: usize = 15;
/// Number of player inventory bag slots (`1..=50`): SWTOR's starting bag.
pub(crate) const BAG_SLOT_COUNT: usize = 50;
/// Room kept behind the bag for a character who already holds more (a save
/// from when the bag had 80 slots, a whole set claimed into a near-full
/// bag): their capacity stays above 50 until they hold few enough again.
pub(crate) const BAG_STORAGE: usize = 200;

pub(crate) use flash_hud::hsl_enums::{
    CON_DRAGGER_ABILITY_PANEL, CON_DRAGGER_DESTROY, CON_DRAGGER_INVENTORY,
    CON_DRAGGER_PLAYER_EQUIPMENT, CON_DRAGGER_QUICKBAR, EQUIP_SLOT_CHEST as SLOT_CHEST,
    EQUIP_SLOT_FEET as SLOT_FEET, EQUIP_SLOT_HANDS as SLOT_HANDS, EQUIP_SLOT_HEAD as SLOT_HEAD,
    EQUIP_SLOT_LEGS as SLOT_LEGS, EQUIP_SLOT_MAIN_HAND as SLOT_MAIN_HAND,
    EQUIP_SLOT_OFFHAND as SLOT_OFFHAND, EQUIP_SLOT_WAIST as SLOT_WAIST,
};

use sim::consumables::ConsumableKind;

/// Outcome of right-clicking an item via `cmdUseItem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UseItemOutcome {
    None,
    Equipped {
        item_name: String,
        slot: u8,
    },
    Unequipped {
        item_name: String,
        bag_slot: u8,
    },
    /// It stays in the bag.
    CannotEquip {
        item_name: String,
        why: Unmet,
    },
    ConsumedMedpac {
        item_name: String,
        ability_id: play::AbilityId,
        spec: sim::consumables::MedpacSpec,
    },
    ConsumedStim {
        item_name: String,
        ability_id: play::AbilityId,
        kind: sim::consumables::StimKind,
        level: u8,
    },
    ConsumedAdrenal {
        item_name: String,
        ability_id: play::AbilityId,
        kind: sim::consumables::AdrenalKind,
        level: u8,
    },
    /// Worn gear right-clicked with no free bag slot: it stays on.
    BagFull,
    /// An item with no use the game has yet (a mount, a pet, an emote
    /// unlock): nothing happens.
    NoUse {
        item_name: String,
    },
}

pub(super) fn slot_matches(item_slot: u8, target_slot: u8) -> bool {
    use flash_hud::hsl_enums as e;
    if item_slot == target_slot {
        return true;
    }
    matches!(
        (item_slot, target_slot),
        (
            e::EQUIP_SLOT_IMPLANT_1 | e::EQUIP_SLOT_IMPLANT_2,
            e::EQUIP_SLOT_IMPLANT_1 | e::EQUIP_SLOT_IMPLANT_2
        ) | (
            e::EQUIP_SLOT_RELIC_1 | e::EQUIP_SLOT_RELIC_2,
            e::EQUIP_SLOT_RELIC_1 | e::EQUIP_SLOT_RELIC_2
        )
    )
}

/// What using a consumable does; `None` for an item that is not one. Under
/// level sync `cap` is the area's level, and the item works as one of that
/// level.
fn classify_consumable(
    item: &ItemEntry,
    record: Option<&str>,
    player_level: u8,
    cap: Option<u8>,
) -> Option<UseItemOutcome> {
    let consumable = ConsumableKind::of(record, &item.name)?;
    let lower = item.name.to_ascii_lowercase();
    let rec_lower = record.map(str::to_ascii_lowercase).unwrap_or_default();
    let ability_key = record.unwrap_or(item.name.as_str());
    let ability_id = play::rotation::ability(ability_key);
    let level = ((item.item_rating / 4).clamp(1, 80) as u8).max(player_level.max(1));
    let level = cap.map_or(level, |cap| level.min(cap.max(1)));

    if consumable == ConsumableKind::Stim {
        let kind = if lower.contains("proficient") || lower.contains("accuracy") {
            sim::consumables::StimKind::Proficient
        } else if lower.contains("fortitude") || lower.contains("endurance") {
            sim::consumables::StimKind::Fortitude
        } else {
            sim::consumables::StimKind::Versatile
        };
        return Some(UseItemOutcome::ConsumedStim {
            item_name: item.name.clone(),
            ability_id,
            kind,
            level,
        });
    }

    if consumable == ConsumableKind::Adrenal {
        let kind = if lower.contains("critical") || lower.contains("crit") {
            sim::consumables::AdrenalKind::Critical
        } else if lower.contains("triage") || lower.contains("healing") {
            sim::consumables::AdrenalKind::Triage
        } else if lower.contains("absorb") || lower.contains("shield") {
            sim::consumables::AdrenalKind::Absorb
        } else {
            sim::consumables::AdrenalKind::Attack
        };
        return Some(UseItemOutcome::ConsumedAdrenal {
            item_name: item.name.clone(),
            ability_id,
            kind,
            level,
        });
    }

    let reusable = lower.contains("reusable") || rec_lower.contains("reusable");
    let spec = sim::consumables::MedpacSpec::for_level(level, item.quality, reusable);
    Some(UseItemOutcome::ConsumedMedpac {
        item_name: item.name.clone(),
        ability_id,
        spec,
    })
}

/// Live player inventory, equipped gear, and Character Sheet vanity state.
#[derive(Resource, Debug, Clone)]
pub(crate) struct PlayerInventory {
    pub equipped: [Option<ItemEntry>; EQUIP_SLOT_COUNT],
    pub bag: [Option<ItemEntry>; BAG_STORAGE],
    /// Slots the bag offers (`BAG_SLOT_COUNT`, or more while the character
    /// holds more than that).
    pub bag_capacity: usize,
    /// Tracks which 0-based bag slots were previously populated on the HUD so
    /// we only invoke `onChangedInventorySlot` for occupied or newly-cleared slots.
    last_occupied_bag: [bool; BAG_STORAGE],
    pub hide_helmet: bool,
    pub unify_colors: bool,
    pub dark_side_corruption: bool,
    seeded_class: Option<String>,
    seeded_with_catalog: bool,
    /// Starter gear icons resolved from the install, kept so a later re-seed
    /// does not read and parse the catalog again.
    pub(crate) gear_icons: Option<GearIcons>,
    /// The `itm.*` record each real item was read from, by item id: what its
    /// look and its saved state are found by.
    pub(crate) item_records: std::collections::HashMap<u32, String>,
    /// Cached sell value in credits for each item id (`getsItemCost` and vendor sell).
    pub(crate) item_sell_values: std::collections::HashMap<u32, u32>,
    /// Cached armor weight label (`"Light Armor"`, `"Medium Armor"`, `"Heavy Armor"`,
    /// `"Adaptive Armor"`, `""`) for each item id (`getsItemArmorType`).
    pub(crate) item_armor_types: std::collections::HashMap<u32, String>,
    /// Equipment durability `(current, max)` keyed by item id.
    pub(crate) item_durability: std::collections::HashMap<u32, (u32, u32)>,
    /// Whether equipment loses durability on player defeat (opt-out via
    /// `OPENHERO_DISABLE_DURABILITY=1`).
    pub(crate) durability_enabled: bool,
    /// Tracks whether the player was alive on the last sync so defeat triggers
    /// durability loss once per death.
    pub(crate) last_player_alive: bool,
    /// Who the gear is tried on; `None`, which allows everything, until the
    /// played character is known.
    wearer: Option<Wearer>,
    /// The worn gear has yet to be checked against the wearer's style.
    check_worn: bool,
    /// The gear of the loadout just changed to, until the wearer is known to
    /// have its combat style ([`PlayerInventory::set_wearer`]).
    gear_to_wear: Option<Vec<String>>,
    /// How much of it could not be put on, until the player is told.
    missing_gear: usize,
    /// The next number [`PlayerInventory::put_in_bag`] gives an item.
    next_item_id: u32,
    /// Set whenever any slot or vanity flag changes so the HUD refreshes.
    pub dirty: bool,
}

/// Default maximum durability for equippable gear.
pub(crate) const DEFAULT_MAX_DURABILITY: u32 = 100;
/// Durability lost by each equipped item when the player is defeated.
pub(crate) const DEFEAT_DURABILITY_LOSS: u32 = 10;

/// First number handed to items added at run time (looted, claimed, read
/// from records); the made-up test gear uses 9001-9106.
pub(crate) const FIRST_RUNTIME_ITEM_ID: u32 = 20_000;

/// The chat line for an item the character cannot equip.
pub(crate) fn refusal_line(item: &str, why: Unmet) -> Vec<Value> {
    vec![
        Value::Number(0.0),
        Value::Number(f64::from(0xFF6666u32)),
        Value::String(format!("{item}: {}.", why.text())),
    ]
}

/// SWTOR's line for a full bag (`str.gui.container` 46, "Your inventory is
/// full!"), read once from the install (the first call that has one).
pub(crate) fn inventory_full_text(install: Option<&tor_vfs::Install>) -> String {
    static TEXT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let read = match install {
        Some(install) => TEXT.get_or_init(|| {
            let bytes = install
                .read("/resources/en-us/str/gui/container.stb")
                .and_then(Result::ok)?;
            fmt_swtor::stb::read(&bytes)
                .ok()?
                .iter()
                .find(|e| e.id as u32 == 46)
                .map(|e| e.text.to_string())
        }),
        None => TEXT.get().unwrap_or(&None),
    };
    read.clone()
        .unwrap_or_else(|| "Your inventory is full!".into())
}

/// The equipment slot (`1..=15`, `hsl_enums::EQUIP_SLOT_*`) an item's
/// `itmSlotTypes` entry names: a value of the install's `conSlot` enum,
/// counted from 1 (`conSlotEquipHumanChest` is 7). Inventory, bank, loot
/// and the like name no equipment slot.
pub(crate) fn equip_slot_for_con_slot(con_slot: i64) -> Option<u8> {
    use flash_hud::hsl_enums as e;
    Some(match con_slot {
        3 | 29 | 34 | 38 | 39 => e::EQUIP_SLOT_MAIN_HAND, // main hand, ranged, custom
        4 | 35 | 40 | 50 => e::EQUIP_SLOT_OFFHAND,        // off hand, shield, focus
        5 => e::EQUIP_SLOT_WRISTS,
        6 => e::EQUIP_SLOT_WAIST,
        7 => e::EQUIP_SLOT_CHEST,
        8 => e::EQUIP_SLOT_EAR,
        9 => e::EQUIP_SLOT_HEAD,
        10 => e::EQUIP_SLOT_FEET,
        11 => e::EQUIP_SLOT_HANDS,
        12 => e::EQUIP_SLOT_IMPLANT_1,
        13 => e::EQUIP_SLOT_LEGS,
        49 => e::EQUIP_SLOT_RELIC_1,
        _ => return None,
    })
}

/// An item as the bag holds it, read from its `itm.*` record: its English
/// name, icon, quality, rating and the equipment slot it goes in. `id` is
/// left 0 for [`PlayerInventory::put_in_bag`] to number.
pub(crate) fn item_from_record(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    fqn: &str,
) -> Option<ItemEntry> {
    items_from_records(install, catalog, &[fqn.to_string()])
        .pop()
        .flatten()
}

/// Item record ids by name, learnt from records read by id: the catalog
/// does not index most item names.
static ITEM_IDS: std::sync::Mutex<Option<std::collections::HashMap<String, u64>>> =
    std::sync::Mutex::new(None);

/// Remembers that item record `name` has id `id`.
pub(crate) fn remember_item_id(name: &str, id: u64) {
    if let Ok(mut ids) = ITEM_IDS.lock() {
        ids.get_or_insert_with(Default::default)
            .insert(name.to_string(), id);
    }
}

/// Every item record id learnt, for the gear file.
pub(crate) fn known_item_ids() -> Vec<(String, u64)> {
    let mut out: Vec<_> = ITEM_IDS
        .lock()
        .ok()
        .and_then(|ids| {
            ids.as_ref()
                .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// An item record's id: learnt, or from the catalog's names.
pub(crate) fn item_id(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    name: &str,
) -> Option<u64> {
    let learnt = ITEM_IDS
        .lock()
        .ok()
        .and_then(|ids| ids.as_ref()?.get(name).copied());
    learnt.or_else(|| {
        let id = catalog.id_by_name(install, name)?;
        remember_item_id(name, id);
        Some(id)
    })
}

/// An item record's fields, by name or by its learnt id.
pub(crate) fn item_fields(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    name: &str,
) -> Option<fmt_swtor::gom::fields::Fields> {
    if let Ok(fields) = catalog.fields_by_name(install, name) {
        return Some(fields);
    }
    let id = item_id(install, catalog, name)?;
    catalog
        .fields_and_name_by_id(install, id)
        .ok()
        .map(|(_, f)| f)
}

/// Cached `(sell_value, armor_type)` per item FQN so `apply_seed` and
/// `put_in_bag` always retain tooltip metadata without re-reading `.tor`.
static RECORD_META: std::sync::Mutex<Option<std::collections::HashMap<String, (u32, String)>>> =
    std::sync::Mutex::new(None);

fn remember_record_meta(fqn: &str, sell_value: u32, armor_type: &str) {
    if let Ok(mut map) = RECORD_META.lock() {
        map.get_or_insert_with(Default::default)
            .insert(fqn.to_string(), (sell_value, armor_type.to_string()));
    }
}

pub(crate) fn record_meta(fqn: &str) -> Option<(u32, String)> {
    RECORD_META
        .lock()
        .ok()
        .and_then(|map| map.as_ref()?.get(fqn).cloned())
}

type NeedsByRecord = std::collections::HashMap<String, GearNeeds>;

/// What each item record read so far asks of its wearer.
static RECORD_NEEDS: std::sync::Mutex<Option<NeedsByRecord>> = std::sync::Mutex::new(None);

fn remember_record_needs(fqn: &str, needs: GearNeeds) {
    if let Ok(mut map) = RECORD_NEEDS.lock() {
        map.get_or_insert_with(Default::default)
            .insert(fqn.to_string(), needs);
    }
}

fn record_needs(fqn: &str) -> Option<GearNeeds> {
    RECORD_NEEDS
        .lock()
        .ok()
        .and_then(|map| map.as_ref()?.get(fqn).cloned())
}

static RECORD_SHIELD_META: std::sync::Mutex<Option<std::collections::HashMap<String, (f64, f64)>>> =
    std::sync::Mutex::new(None);

fn remember_record_shield(fqn: &str, chance_percent: f64, absorb_percent: f64) {
    if let Ok(mut map) = RECORD_SHIELD_META.lock() {
        map.get_or_insert_with(Default::default)
            .insert(fqn.to_string(), (chance_percent, absorb_percent));
    }
}

pub(crate) fn record_shield_stats(fqn: &str) -> Option<(f64, f64)> {
    RECORD_SHIELD_META
        .lock()
        .ok()
        .and_then(|map| map.as_ref()?.get(fqn).copied())
}

fn shield_table(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> &'static fmt_swtor::gom::known::ShieldTable {
    static TABLE: std::sync::OnceLock<fmt_swtor::gom::known::ShieldTable> =
        std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        catalog
            .fields_by_name(install, fmt_swtor::gom::known::SHIELD_TABLE)
            .map(|f| fmt_swtor::gom::known::ShieldTable::from_fields(&f))
            .unwrap_or_default()
    })
}

static PLAYER_ARMOR_WEIGHT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Sets the player's current armor proficiency weight for adaptive armor rating lookup.
pub(crate) fn set_player_armor_weight(weight: i64) {
    PLAYER_ARMOR_WEIGHT.store(weight, std::sync::atomic::Ordering::Release);
}

/// Returns the player's active armor proficiency weight for adaptive armor.
pub(crate) fn player_armor_weight() -> i64 {
    let stored = PLAYER_ARMOR_WEIGHT.load(std::sync::atomic::Ordering::Acquire);
    if stored != 0 {
        stored
    } else {
        let class_idx = input::options::LOADOUTS
            .iter()
            .position(|(k, _)| *k == origin())
            .unwrap_or(0);
        crate::armory::player_armor_weight(class_idx, "")
    }
}

/// Cached `cbtArmorPerLevel` table read once from the install.
pub(crate) fn armor_table(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> &'static fmt_swtor::gom::known::ArmorTable {
    use fmt_swtor::gom::known::{ARMOR_TABLE, ArmorTable};
    static TABLE: std::sync::OnceLock<ArmorTable> = std::sync::OnceLock::new();
    static NONE: ArmorTable = ArmorTable { by_weight: vec![] };
    if let Some(table) = TABLE.get() {
        return table;
    }
    // A failed read is not kept, so the next one tries again.
    match catalog.fields_by_name(install, ARMOR_TABLE) {
        Ok(fields) => TABLE.get_or_init(|| ArmorTable::from_fields(&fields)),
        Err(_) => &NONE,
    }
}

/// A weapon's damage by its kind, quality and item level, as its tooltip shows
/// it; `None` for anything else.
fn weapon_stats(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    record: &fmt_swtor::gom::known::ItemRecord,
) -> Option<flash_hud::panels::WeaponStats> {
    use fmt_swtor::gom::known;
    static TABLES: std::sync::OnceLock<(known::WeaponTable, Vec<u64>)> = std::sync::OnceLock::new();
    let spec = record.weapon_spec?;
    let (damage, energy) = TABLES.get_or_init(|| {
        let read = |name: &str| catalog.fields_by_name(install, name).ok();
        (
            read(known::WEAPON_TABLE)
                .map(|f| known::WeaponTable::from_fields(&f))
                .unwrap_or_default(),
            read(known::WEAPON_KINDS)
                .map(|f| known::energy_weapons(&f))
                .unwrap_or_default(),
        )
    });
    let level = record.base_level.unwrap_or(1);
    let d = damage.damage(spec, record.base_quality.unwrap_or(1), level)?;
    Some(flash_hud::panels::WeaponStats {
        min: d.min.round() as u32,
        max: d.max.round() as u32,
        damage_type: if energy.contains(&spec) {
            "Energy"
        } else {
            "Kinetic"
        }
        .into(),
    })
}

/// Decoded item entry plus economy/tooltip metadata from an `itm.*` record.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedItem {
    pub entry: ItemEntry,
    pub raw_value: u32,
    pub sell_value: u32,
    pub armor_type: String,
    pub base_level: u32,
    #[allow(dead_code)]
    pub stack_size: u32,
}

/// [`items_from_records`] with `sell_value`, `armor_type`, `base_level`, and `stack_size`.
pub(crate) fn items_with_meta_from_records(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    fqns: &[String],
) -> Vec<Option<ResolvedItem>> {
    use fmt_swtor::gom::known;
    let table = armor_table(install, catalog);
    let shields = shield_table(install, catalog);
    let adaptive_weight = player_armor_weight();
    let read: Vec<_> = fqns
        .iter()
        .map(|fqn| {
            let fields = item_fields(install, catalog, fqn)?;
            Some((
                known::ItemRecord::from_fields(&fields),
                fmt_swtor::cnv::string_ref(&fields.fields),
            ))
        })
        .collect();
    let refs: Vec<_> = read
        .iter()
        .enumerate()
        .filter_map(|(i, r)| Some((play::AbilityId(i as u64), r.as_ref()?.1.clone()?)))
        .collect();
    let names = if refs.is_empty() {
        Default::default()
    } else {
        swtor_world::abilities::english_names(install, &refs)
    };
    read.into_iter()
        .zip(fqns)
        .enumerate()
        .map(|(i, (r, fqn))| {
            let (record, _) = r?;
            let name = names
                .get(&play::AbilityId(i as u64))
                .filter(|n| !n.is_empty())
                .cloned()
                .unwrap_or_else(|| fqn.rsplit('.').next().unwrap_or(fqn).to_string());
            let equip_slot = record
                .slot_types
                .iter()
                .find_map(|s| equip_slot_for_con_slot(*s));
            let stack = record.stack_size.unwrap_or(1).max(1) as u32;
            let quality = record.base_quality.unwrap_or(1).max(0) as u32;
            let item_rating = record
                .effective_rating
                .or(record.base_level)
                .unwrap_or(1)
                .max(0) as u32;
            let armor_slot = record
                .slot_types
                .iter()
                .copied()
                .find(|s| known::ARMOR_SLOTS.contains(s));
            let weight = match record.armor_spec {
                Some(spec) if spec == known::ARMOR_ADAPTIVE => Some(adaptive_weight),
                Some(spec) => Some(spec),
                None => None,
            };
            let armor_rating = match (weight, armor_slot) {
                (Some(w), Some(slot)) => table
                    .piece_rating(
                        w,
                        record.base_quality.unwrap_or(2),
                        // The table goes by item level, not item rating.
                        record.base_level.unwrap_or(1).max(1),
                        slot,
                    )
                    .unwrap_or(0)
                    .max(0) as u32,
                _ => 0,
            };
            let raw_value = record.value.unwrap_or(0).max(0) as u32;
            let sell_value = if raw_value > 0 {
                raw_value
            } else {
                (item_rating * quality * 5).max(1)
            };
            let armor_type =
                flash_hud::ext::gets_item::armor_type_from_spec(record.armor_spec, equip_slot)
                    .to_string();
            remember_record_meta(fqn, sell_value, &armor_type);
            if let Some(slot) = equip_slot {
                remember_record_needs(fqn, GearNeeds::of(&record, slot == SLOT_OFFHAND));
            }
            if let Some(spec) = record.shield_spec
                && let Some(tier) = shields.for_off_hand(spec, record.base_quality.unwrap_or(1))
            {
                remember_record_shield(
                    fqn,
                    f64::from(tier.melee_chance) * 100.0,
                    f64::from(tier.melee_absorb) * 100.0,
                );
            }
            let entry = ItemEntry {
                id: 0,
                icon: record.icon.clone().unwrap_or_default(),
                quality,
                item_rating,
                armor_rating,
                owner_id: PLAYER_ID as u32,
                equip_slot,
                stack_count: 1,
                is_consumable: equip_slot.is_none()
                    && (record.gift_type.is_some()
                        || ConsumableKind::of(Some(fqn), &name).is_some()),
                name,
                weapon: weapon_stats(install, catalog, &record),
            };
            Some(ResolvedItem {
                entry,
                raw_value,
                sell_value,
                armor_type,
                base_level: record.base_level.unwrap_or(1).max(1) as u32,
                stack_size: stack,
            })
        })
        .collect()
}

/// [`item_from_record`] for many records, their names read from the string
/// tables in one pass.
pub(crate) fn items_from_records(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    fqns: &[String],
) -> Vec<Option<ItemEntry>> {
    items_with_meta_from_records(install, catalog, fqns)
        .into_iter()
        .map(|item| item.map(|resolved| resolved.entry))
        .collect()
}

/// The played character's origin as a data class (`jedi_knight`): the
/// character's, else the run's story or class, else the Jedi Knight.
pub(crate) fn origin() -> &'static str {
    crate::charselect::origin_key().unwrap_or("jedi_knight")
}

/// Whose gear the bag holds: the origin and the saved character.
pub(crate) fn seed_key() -> String {
    format!("{}#{:?}", origin(), crate::story::current_toon())
}

/// The planet and the outfit name a class's origin story starts on, as the
/// install names its `itm.custom.vanity.origin_story.<planet>.<class>` sets.
fn origin_outfit(origin: &str) -> Option<(&'static str, &'static str)> {
    Some(match origin {
        "jedi_knight" => ("tython", "knight"),
        "jedi_wizard" | "jedi_consular" => ("tython", "consular"),
        "trooper" => ("ord_mantell", "trooper"),
        "smuggler" => ("ord_mantell", "smuggler"),
        "sith_warrior" => ("korriban", "warrior"),
        "sith_sorcerer" | "sith_inquisitor" => ("korriban", "inquisitor"),
        "bounty_hunter" => ("hutta", "bounty_hunter"),
        "spy" | "agent" => ("hutta", "agent"),
        _ => return None,
    })
}

/// The gear a new character of `origin` and the combat style `style` wears:
/// the style's starting weapon and off-hand item
/// (`itm.gen.quest.starting_items.*`) and the origin planet's outfit
/// (`itm.custom.vanity.origin_story.<planet>.<class>.armor_*`), by
/// equipment slot.
pub(crate) fn starter_records(origin: &str, style: &str) -> Vec<(u8, String)> {
    use flash_hud::hsl_enums::EQUIP_SLOT_WRISTS;
    let (main, off) = swtor_world::arsenal::starter_weapons(style);
    let mut out = vec![
        (SLOT_MAIN_HAND, main.to_string()),
        (SLOT_OFFHAND, off.to_string()),
    ];
    if let Some((planet, outfit)) = origin_outfit(origin) {
        for (slot, part) in [
            (SLOT_HEAD, "head"),
            (SLOT_CHEST, "chest"),
            (EQUIP_SLOT_WRISTS, "wrists"),
            (SLOT_HANDS, "hands"),
            (SLOT_WAIST, "waist"),
            (SLOT_LEGS, "legs"),
            (SLOT_FEET, "feet"),
        ] {
            out.push((
                slot,
                format!("itm.custom.vanity.origin_story.{planet}.{outfit}.armor_{part}"),
            ));
        }
    }
    out
}

/// Gives a character who still holds a starting weapon the one of their own
/// combat style, and its off-hand item when they have none. Saves from before
/// each style had its own hold one weapon for every Force user and nothing in
/// the off hand. Other gear is left alone.
pub(crate) fn fit_starters(equipped: &mut Vec<(u8, String)>, bag: &[(u8, String)], style: &str) {
    let starter = |r: &str| r.starts_with(swtor_world::arsenal::STARTING_ITEMS);
    let (main, off) = swtor_world::arsenal::starter_weapons(style);
    let Some(held) = equipped
        .iter_mut()
        .find(|(slot, r)| *slot == SLOT_MAIN_HAND && starter(r))
    else {
        return;
    };
    held.1 = main.to_string();
    match equipped.iter_mut().find(|(slot, _)| *slot == SLOT_OFFHAND) {
        Some((_, r)) if starter(r) => *r = off.to_string(),
        Some(_) => {}
        // One they took off themselves is in the bag.
        None if bag.iter().any(|(_, r)| r == off) => {}
        None => equipped.push((SLOT_OFFHAND, off.to_string())),
    }
}

/// A character's gear read from the install: what they saved, else what a
/// new character of their origin starts with. Items named by
/// `OPENHERO_GIVE_ITEMS` (record names, comma separated; for tests) go in
/// the bag of a character with nothing saved.
#[derive(Debug, Clone, Default)]
pub(crate) struct Seed {
    pub key: String,
    /// (equipment slot, item, record).
    pub equipped: Vec<(u8, ItemEntry, String)>,
    /// (bag slot, item, record).
    pub bag: Vec<(u8, ItemEntry, String)>,
    pub hide_helmet: bool,
}

/// Gives saved bag items their stack counts, by bag slot. An item without a
/// saved count is a single one.
fn restore_counts(bag: &mut [(u8, ItemEntry, String)], counts: &[(u8, u32)]) {
    for (slot, item, _) in bag {
        if let Some((_, count)) = counts.iter().find(|(at, _)| at == slot) {
            item.stack_count = (*count).max(1);
        }
    }
}

/// What the played character saved, with the starting weapon of their own
/// style. `None` for a new character, who has saved nothing.
fn saved_gear(style: &str) -> Option<super::outfitter::SavedGear> {
    let mut saved = super::outfitter::SavedGear::load()?;
    fit_starters(&mut saved.equipped, &saved.bag, style);
    Some(saved)
}

/// The record of the weapon that the played character will hold in the main
/// hand once their gear has been read ([`resolve_seed`]).
pub(crate) fn main_hand_to_be() -> Option<String> {
    let style = crate::charselect::style();
    let worn = match saved_gear(style) {
        Some(saved) => saved.equipped,
        None => starter_records(origin(), style),
    };
    worn.into_iter()
        .rfind(|(slot, _)| *slot == SLOT_MAIN_HAND)
        .map(|(_, record)| record)
}

pub(crate) fn resolve_seed(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> Seed {
    let key = seed_key();
    let style = crate::charselect::style();
    let (equipped, bag, counts, hide_helmet) = match saved_gear(style) {
        Some(saved) => (saved.equipped, saved.bag, saved.counts, saved.hide_helmet),
        None => {
            let given: Vec<(u8, String)> = std::env::var("OPENHERO_GIVE_ITEMS")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                // A record may be given by its id (`0xe000…`).
                .filter_map(|r| match r.strip_prefix("0x") {
                    Some(hex) => {
                        let id = u64::from_str_radix(hex, 16).ok()?;
                        let (name, _) = catalog.fields_and_name_by_id(install, id).ok()?;
                        remember_item_id(&name, id);
                        Some(name)
                    }
                    None => Some(r.to_string()),
                })
                .enumerate()
                .map(|(i, r)| ((i + 1) as u8, r))
                .collect();
            (starter_records(origin(), style), given, Vec::new(), false)
        }
    };
    let records: Vec<String> = equipped
        .iter()
        .chain(&bag)
        .map(|(_, r)| r.clone())
        .collect();
    let mut items = items_from_records(install, catalog, &records).into_iter();
    let mut take = |list: Vec<(u8, String)>| -> Vec<(u8, ItemEntry, String)> {
        list.into_iter()
            .filter_map(|(slot, record)| {
                let item = items.next().flatten();
                if item.is_none() {
                    warn!("inventory: no item record {record}");
                }
                Some((slot, item?, record))
            })
            .collect()
    };
    let equipped = take(equipped);
    let mut bag = take(bag);
    restore_counts(&mut bag, &counts);
    Seed {
        key,
        equipped,
        bag,
        hide_helmet,
    }
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self {
            equipped: std::array::from_fn(|_| None),
            bag: std::array::from_fn(|_| None),
            bag_capacity: BAG_SLOT_COUNT,
            last_occupied_bag: [false; BAG_STORAGE],
            hide_helmet: false,
            unify_colors: false,
            dark_side_corruption: false,
            seeded_class: None,
            seeded_with_catalog: false,
            gear_icons: None,
            item_records: Default::default(),
            item_sell_values: Default::default(),
            item_armor_types: Default::default(),
            item_durability: Default::default(),
            durability_enabled: viewer::run_env::var("OPENHERO_DISABLE_DURABILITY").as_deref()
                != Ok("1"),
            last_player_alive: true,
            wearer: None,
            check_worn: true,
            gear_to_wear: None,
            missing_gear: 0,
            next_item_id: FIRST_RUNTIME_ITEM_ID,
            dirty: true,
        }
    }
}

impl PlayerInventory {
    /// Returns `(current, max)` durability for `item_id`, defaulting to `(100, 100)`.
    pub(crate) fn durability_of(&self, item_id: u32) -> (u32, u32) {
        self.item_durability
            .get(&item_id)
            .copied()
            .unwrap_or((DEFAULT_MAX_DURABILITY, DEFAULT_MAX_DURABILITY))
    }

    /// Deducts `loss` durability from every equipped item when durability is enabled.
    pub(crate) fn damage_equipped_on_defeat(&mut self, loss: u32) {
        if !self.durability_enabled || loss == 0 {
            return;
        }
        let ids: Vec<u32> = self
            .equipped
            .iter()
            .flatten()
            .map(|it| it.id)
            .filter(|&id| id != 0)
            .collect();
        for id in ids {
            let (curr, max) = self.durability_of(id);
            self.item_durability
                .insert(id, (curr.saturating_sub(loss), max));
        }
    }

    /// Computes the credit repair cost for `item` (`0` when undamaged or disabled).
    pub(crate) fn repair_cost_for(&self, item: &ItemEntry) -> u32 {
        if !self.durability_enabled || item.id == 0 {
            return 0;
        }
        let (curr, max) = self.durability_of(item.id);
        let missing = max.saturating_sub(curr);
        if missing == 0 {
            return 0;
        }
        let unit = (item.item_rating.max(1) * item.quality.max(1) / 10).max(1);
        missing.saturating_mul(unit).max(1)
    }

    /// Returns all damaged equipped items as `(item, repair_cost, curr, max)`.
    pub(crate) fn damaged_equipped_items(&self) -> Vec<(ItemEntry, u32, u32, u32)> {
        if !self.durability_enabled {
            return Vec::new();
        }
        let mut out = Vec::new();
        for item in self.equipped.iter().flatten() {
            let (curr, max) = self.durability_of(item.id);
            if curr < max {
                let cost = self.repair_cost_for(item);
                out.push((item.clone(), cost, curr, max));
            }
        }
        out
    }

    /// Total credit cost to repair all damaged equipped items.
    pub(crate) fn total_repair_cost(&self) -> u32 {
        self.damaged_equipped_items()
            .iter()
            .map(|(_, cost, _, _)| *cost)
            .fold(0u32, u32::saturating_add)
    }

    /// Restores one item's durability to its maximum.
    pub(crate) fn restore_durability(&mut self, item_id: u32) {
        let (_, max) = self.durability_of(item_id);
        self.item_durability.insert(item_id, (max, max));
    }

    /// Restores durability on all damaged equipped items.
    pub(crate) fn restore_all_durability(&mut self) {
        let ids: Vec<u32> = self
            .equipped
            .iter()
            .flatten()
            .map(|it| it.id)
            .filter(|&id| id != 0)
            .collect();
        for id in ids {
            self.restore_durability(id);
        }
    }
}

/// Icon names the starter gear uses, resolved from the install's `itm.*`
/// records.
#[derive(Debug, Clone, Default)]
pub(crate) struct GearIcons {
    saber: String,
    offhand: String,
    chest: String,
    legs: String,
    hands: String,
    feet: String,
    waist: String,
    head: String,
    /// The character's real gear, read on the same worker.
    pub(crate) seed: Option<Seed>,
}

/// Read the starter gear icons out of the install. Each lookup parses an item
/// record, and the lightsaber fallback walks the weapon names until one has an
/// icon, so the result is kept in `PlayerInventory::gear_icons` and resolved
/// once per run.
pub(crate) fn resolve_gear_icons(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> GearIcons {
    let resolve = |fqn: &str| -> Option<String> {
        let fields = catalog.fields_by_name(install, fqn).ok()?;
        fmt_swtor::gom::known::ItemRecord::from_fields(&fields)
            .icon
            .filter(|s| !s.is_empty())
    };
    let find_matching = |prefix: &str, contains: &str| -> Option<String> {
        for fqn in catalog.names_starting_with(prefix) {
            if !contains.is_empty() && !fqn.contains(contains) {
                continue;
            }
            if let Ok(fields) = catalog.fields_by_name(install, &fqn)
                && let Some(icon) = fmt_swtor::gom::known::ItemRecord::from_fields(&fields).icon
                && !icon.is_empty()
            {
                return Some(icon);
            }
        }
        None
    };
    GearIcons {
        saber: resolve(
            "itm.gen.lots.weapon.inq_jco_dps.operation.ilvl_0160.artifact.mainhand_polesaber",
        )
        .or_else(|| find_matching("itm.gen.lots.weapon.", "lightsaber"))
        .unwrap_or_default(),
        offhand: resolve("itm.gen.lots.offhand.inq_jco_dps.operation.ilvl_0160.artifact.focus")
            .or_else(|| find_matching("itm.gen.lots.offhand.", "focus"))
            .or_else(|| find_matching("itm.gen.lots.offhand.", "shield"))
            .or_else(|| find_matching("itm.gen.lots.offhand.", "generator"))
            .or_else(|| find_matching("itm.gen.", "offhand_focus"))
            .unwrap_or_default(),
        chest: resolve("itm.gen.lots.armor.inq_jco_dps.operation.ilvl_0160.artifact.armor_chest")
            .unwrap_or_default(),
        legs: resolve("itm.gen.lots.armor.war_kni_dps.operation.ilvl_0160.artifact.armor_legs")
            .unwrap_or_default(),
        hands: resolve("itm.gen.lots.armor.war_kni_dps.operation.ilvl_0160.artifact.armor_hands")
            .unwrap_or_default(),
        feet: resolve("itm.gen.lots.armor.agnt_smu_dps.operation.ilvl_0160.artifact.armor_feet")
            .unwrap_or_default(),
        waist: resolve("itm.gen.lots.armor.war_kni_dps.operation.ilvl_0160.artifact.armor_waist")
            .unwrap_or_default(),
        head: resolve("itm.gen.lots.armor.bh_tro_dps.operation.ilvl_0160.artifact.armor_head")
            .unwrap_or_default(),
        seed: Some(resolve_seed(install, catalog)),
    }
}

impl PlayerInventory {
    /// Whose gear the bag holds ([`seed_key`]), once it holds real items.
    pub fn seeded_key(&self) -> Option<&str> {
        self.seeded_with_catalog
            .then_some(self.seeded_class.as_deref())
            .flatten()
    }

    /// The record of the weapon in the main hand.
    pub(crate) fn main_hand_record(&self) -> Option<String> {
        let weapon = self.equipped[SLOT_MAIN_HAND as usize - 1].as_ref()?;
        self.item_records.get(&weapon.id).cloned()
    }

    /// Whether the slots hold the gear of the character that `key` names
    /// ([`seed_key`]), read from the install.
    pub(crate) fn holds_gear_of(&self, key: &str) -> bool {
        self.seeded_with_catalog && self.seeded_class.as_deref() == Some(key)
    }

    /// Clears the seeded marker so the next sync re-reads `gear.txt` from disk.
    pub(crate) fn clear_seed(&mut self) {
        self.seeded_class = None;
        self.seeded_with_catalog = false;
        self.dirty = true;
    }

    /// Fills the gear slots and the bag once per character: with the
    /// install, the character's saved gear or a new character's real
    /// starter items ([`resolve_seed`]); without one (tests), made-up gear
    /// and six test items in bag slots `1..=6` (lightsaber, chestpiece,
    /// pants, gloves, boots, and helmet), re-made when the loadout changes.
    pub fn ensure_seeded(
        &mut self,
        loadout: &str,
        level: u32,
        install: Option<&tor_vfs::Install>,
        catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    ) {
        if let (Some(inst), Some(cat)) = (install, catalog) {
            let key = seed_key();
            if self.holds_gear_of(&key) {
                return;
            }
            let seed = match self.gear_icons.as_mut().and_then(|g| g.seed.take()) {
                Some(seed) if seed.key == key => seed,
                _ => resolve_seed(inst, cat),
            };
            self.apply_seed(seed);
            return;
        }
        if self.seeded_class.as_deref() == Some(loadout) {
            return;
        }
        self.seeded_class = Some(loadout.to_string());
        self.seeded_with_catalog = false;
        self.equipped = std::array::from_fn(|_| None);
        self.bag = std::array::from_fn(|_| None);
        self.item_records.clear();
        self.item_sell_values.clear();
        self.item_armor_types.clear();

        let icons = self.gear_icons.clone().unwrap_or_default();

        let base_rating = 8 + level * 4;
        let base_armor = 40 + level * 5;
        let make = |id: u32,
                    name: &str,
                    icon: &str,
                    quality: u32,
                    slot: u8,
                    rating_bonus: u32,
                    armor: u32| ItemEntry {
            id,
            name: name.to_string(),
            icon: icon.to_string(),
            quality,
            item_rating: base_rating + rating_bonus,
            armor_rating: armor,
            owner_id: PLAYER_ID as u32,
            equip_slot: Some(slot),
            stack_count: 1,
            is_consumable: false,
            weapon: None,
        };

        // Starter equipped gear so the Character Sheet starts populated.
        self.equipped[(SLOT_MAIN_HAND - 1) as usize] = Some(make(
            9001,
            "Training Lightsaber",
            &icons.saber,
            2,
            SLOT_MAIN_HAND,
            0,
            0,
        ));
        self.equipped[(SLOT_OFFHAND - 1) as usize] = Some(make(
            9002,
            "Force Focus",
            &icons.offhand,
            2,
            SLOT_OFFHAND,
            0,
            0,
        ));
        self.equipped[(SLOT_CHEST - 1) as usize] = Some(make(
            9003,
            "Initiate's Tunic",
            &icons.chest,
            1,
            SLOT_CHEST,
            0,
            base_armor,
        ));
        self.equipped[(SLOT_LEGS - 1) as usize] = Some(make(
            9004,
            "Initiate's Greaves",
            &icons.legs,
            1,
            SLOT_LEGS,
            0,
            base_armor,
        ));
        self.equipped[(SLOT_FEET - 1) as usize] = Some(make(
            9005,
            "Initiate's Boots",
            &icons.feet,
            1,
            SLOT_FEET,
            0,
            base_armor,
        ));
        self.equipped[(SLOT_HANDS - 1) as usize] = Some(make(
            9006,
            "Initiate's Gloves",
            &icons.hands,
            1,
            SLOT_HANDS,
            0,
            base_armor,
        ));
        self.equipped[(SLOT_WAIST - 1) as usize] = Some(make(
            9007,
            "Initiate's Belt",
            &icons.waist,
            1,
            SLOT_WAIST,
            0,
            base_armor,
        ));

        // Six test items placed directly into backpack slots 1..=6:
        // lightsaber, chestpiece, pants, gloves, boots, and helmet.
        self.bag[0] = Some(make(
            9101,
            "Guardian's Lightsaber",
            &icons.saber,
            3,
            SLOT_MAIN_HAND,
            12,
            0,
        ));
        self.bag[1] = Some(make(
            9102,
            "Battlelord's Chestpiece",
            &icons.chest,
            3,
            SLOT_CHEST,
            10,
            base_armor + 30,
        ));
        self.bag[2] = Some(make(
            9103,
            "Battlelord's Pants",
            &icons.legs,
            3,
            SLOT_LEGS,
            8,
            base_armor + 24,
        ));
        self.bag[3] = Some(make(
            9104,
            "Battlelord's Gloves",
            &icons.hands,
            3,
            SLOT_HANDS,
            8,
            base_armor + 18,
        ));
        self.bag[4] = Some(make(
            9105,
            "Battlelord's Boots",
            &icons.feet,
            3,
            SLOT_FEET,
            8,
            base_armor + 18,
        ));
        self.bag[5] = Some(make(
            9106,
            "Battlelord's Helmet",
            &icons.head,
            3,
            SLOT_HEAD,
            10,
            base_armor + 26,
        ));
        self.dirty = true;
    }

    /// Puts a character's real gear in the slots and the bag.
    fn apply_seed(&mut self, seed: Seed) {
        self.seeded_class = Some(seed.key.clone());
        self.seeded_with_catalog = true;
        self.equipped = std::array::from_fn(|_| None);
        self.bag = std::array::from_fn(|_| None);
        self.item_records.clear();
        self.item_sell_values.clear();
        self.item_armor_types.clear();
        self.next_item_id = FIRST_RUNTIME_ITEM_ID;
        self.hide_helmet = seed.hide_helmet;
        self.check_worn = true;
        self.gear_to_wear = None;
        for (slot, mut item, record) in seed.equipped {
            let Some(at) = (slot as usize)
                .checked_sub(1)
                .filter(|i| *i < EQUIP_SLOT_COUNT)
            else {
                continue;
            };
            item.id = self.next_item_id;
            self.next_item_id += 1;
            if let Some((sell, armor_type)) = record_meta(&record) {
                self.item_sell_values.insert(item.id, sell);
                self.item_armor_types.insert(item.id, armor_type);
            }
            self.item_records.insert(item.id, record);
            self.equipped[at] = Some(item);
        }
        self.bag_capacity = BAG_SLOT_COUNT;
        let mut late = Vec::new();
        for (slot, mut item, record) in seed.bag {
            let Some(at) = (slot as usize).checked_sub(1).filter(|i| *i < BAG_STORAGE) else {
                continue;
            };
            item.id = self.next_item_id;
            self.next_item_id += 1;
            if let Some((sell, armor_type)) = record_meta(&record) {
                self.item_sell_values.insert(item.id, sell);
                self.item_armor_types.insert(item.id, armor_type);
            }
            self.item_records.insert(item.id, record);
            if at < BAG_SLOT_COUNT && self.bag[at].is_none() {
                self.bag[at] = Some(item);
            } else {
                late.push(item);
            }
        }
        // Items saved above the bag's end (or on a taken slot) move into a
        // free slot; with none free the bag grows for this character, so no
        // item is ever lost.
        for item in late {
            let free = match self.first_free() {
                Some(f) => f,
                None => {
                    let Some(f) = self.bag.iter().position(Option::is_none) else {
                        continue;
                    };
                    self.bag_capacity = f + 1;
                    warn!(
                        "inventory: {} items need a bag of {} slots, kept for now",
                        self.bag_used() + 1,
                        self.bag_capacity
                    );
                    f
                }
            };
            self.bag[free] = Some(item);
        }
        info!(
            "inventory: {} worn and {} carried items for {}",
            self.equipped.iter().flatten().count(),
            self.bag.iter().flatten().count(),
            seed.key
        );
        self.dirty = true;
    }

    /// [`add_item_to_bag`](Self::add_item_to_bag) for an item record known
    /// by its id (most item names are not in the catalog's index).
    #[allow(dead_code)] // Called by the collections and loot systems.
    pub fn add_item_id_to_bag(
        &mut self,
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
        id: u64,
    ) -> Option<u32> {
        self.add_item_id_to_bag_qty(install, catalog, id, 1)
    }

    /// Materializes an item record by its 64-bit GOM `id` with `stack_count`
    /// into a free bag slot.
    pub fn add_item_id_to_bag_qty(
        &mut self,
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
        id: u64,
        stack_count: u32,
    ) -> Option<u32> {
        let (name, _) = catalog.fields_and_name_by_id(install, id).ok()?;
        remember_item_id(&name, id);
        let mut item = item_from_record(install, catalog, &name)?;
        item.stack_count = stack_count.max(1);
        self.put_in_bag(item, Some(&name))
    }

    /// Adds one item, read from its `itm.*` record (`fqn`), to the first free
    /// bag slot, as SWTOR does when a collection item is claimed or an item
    /// is looted. Returns the 1-based bag slot it went to; `None` when the
    /// record cannot be read or the bag is full. Stable entry point for other
    /// systems (collections, loot).
    #[allow(dead_code)] // Called by the collections and loot systems.
    pub fn add_item_to_bag(
        &mut self,
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
        fqn: &str,
    ) -> Option<u32> {
        let item = item_from_record(install, catalog, fqn)?;
        self.put_in_bag(item, Some(fqn))
    }

    /// Adds `count` of `item`, whose record is `record`: first onto stacks of
    /// the record that hold fewer than `most`, then in free slots. Returns how
    /// many found room.
    pub fn add_count(&mut self, item: &ItemEntry, record: &str, most: u32, count: u32) -> u32 {
        let most = most.max(1);
        let mut left = count;
        if most > 1 {
            let records = &self.item_records;
            for held in self.bag.iter_mut().flatten() {
                let has = held.stack_count.max(1);
                if left == 0 {
                    break;
                }
                if has < most && records.get(&held.id).is_some_and(|r| r == record) {
                    let more = left.min(most - has);
                    held.stack_count = has + more;
                    left -= more;
                    self.dirty = true;
                }
            }
        }
        while left > 0 {
            let more = left.min(most);
            let stack = ItemEntry {
                id: 0,
                stack_count: more,
                ..item.clone()
            };
            if self.put_in_bag(stack, Some(record)).is_none() {
                break;
            }
            left -= more;
        }
        count - left
    }

    /// Takes up to `count` items of `record` out of the bag, across every
    /// stack of it. Returns how many were taken, which is fewer when the bag
    /// holds fewer. Worn items stay on.
    pub fn remove_count(&mut self, record: &str, count: u32) -> u32 {
        let mut left = count;
        for slot in &mut self.bag {
            if left == 0 {
                break;
            }
            let Some(held) = slot.as_mut() else {
                continue;
            };
            let id = held.id;
            if !self
                .item_records
                .get(&id)
                .is_some_and(|r| r.eq_ignore_ascii_case(record))
            {
                continue;
            }
            let has = held.stack_count.max(1);
            if has > left {
                held.stack_count = has - left;
                left = 0;
            } else {
                left -= has;
                *slot = None;
                self.item_records.remove(&id);
            }
            self.dirty = true;
        }
        count - left
    }

    /// Stores explicit sell value and armor type metadata for `id`.
    pub fn set_item_meta(&mut self, id: u32, sell_value: u32, armor_type: String) {
        self.item_sell_values.insert(id, sell_value);
        self.item_armor_types.insert(id, armor_type);
    }

    /// Returns the sell value in credits for `item`.
    pub fn sell_value_of(&self, item: &ItemEntry) -> u32 {
        self.item_sell_values
            .get(&item.id)
            .copied()
            .unwrap_or_else(|| (item.item_rating * item.quality * 5).max(1))
    }

    /// Puts an already-built item in the first free bag slot, numbering it
    /// with a fresh unique id without merging onto existing stacks; `record`
    /// is the `itm.*` record it came from, when there is one. Returns the
    /// 1-based bag slot.
    pub fn put_in_bag(&mut self, item: ItemEntry, record: Option<&str>) -> Option<u32> {
        let free = self.first_free()?;
        self.put_in_bag_index(free, item, record)
    }

    /// Puts an already-built item into a specific empty 1-based bag slot (or
    /// the first free slot when `slot_num` is `<= 0` or out of range).
    pub fn put_in_bag_at(
        &mut self,
        slot_num: i32,
        item: ItemEntry,
        record: Option<&str>,
    ) -> Option<u32> {
        let idx = if slot_num >= 1 {
            let i = (slot_num as usize) - 1;
            if i < self.bag_capacity.min(BAG_STORAGE) && self.bag[i].is_none() {
                i
            } else {
                return None;
            }
        } else {
            self.first_free()?
        };
        self.put_in_bag_index(idx, item, record)
    }

    fn put_in_bag_index(
        &mut self,
        idx: usize,
        mut item: ItemEntry,
        record: Option<&str>,
    ) -> Option<u32> {
        let taken = |id: u32, inv: &Self| {
            inv.bag
                .iter()
                .chain(inv.equipped.iter())
                .flatten()
                .any(|it| it.id == id)
        };
        if item.id == 0 || taken(item.id, self) {
            while taken(self.next_item_id, self) {
                self.next_item_id += 1;
            }
            item.id = self.next_item_id;
            self.next_item_id += 1;
        }
        if let Some(fqn) = record {
            self.item_records.insert(item.id, fqn.to_string());
            if let Some((sell, armor_type)) = record_meta(fqn) {
                self.item_sell_values.entry(item.id).or_insert(sell);
                self.item_armor_types.entry(item.id).or_insert(armor_type);
            }
        }
        self.bag[idx] = Some(item);
        self.dirty = true;
        Some(idx as u32 + 1)
    }

    /// The 1-based bag slot of an item: the bag's drags start with the
    /// item's id (`cmdDragIconBegin(item id, CON_DRAGGER_INVENTORY)`) and
    /// drop on a slot number, so `id_or_slot` is matched as an id first.
    pub fn bag_slot_of(&self, id_or_slot: u32) -> Option<u32> {
        self.bag
            .iter()
            .position(|s| s.as_ref().is_some_and(|it| it.id == id_or_slot))
            .map(|i| i as u32 + 1)
            .or_else(|| {
                (1..=self.bag_capacity as u32)
                    .contains(&id_or_slot)
                    .then_some(id_or_slot)
            })
    }

    /// Move or swap two 1-based inventory bag slots (`1..=50`).
    pub fn move_bag_to_bag(&mut self, src_slot: u32, dst_slot: u32) -> bool {
        let Some(src) = src_slot.checked_sub(1).map(|i| i as usize) else {
            return false;
        };
        let Some(dst) = dst_slot.checked_sub(1).map(|i| i as usize) else {
            return false;
        };
        if src >= self.bag_capacity || dst >= self.bag_capacity || src == dst {
            return false;
        }
        if self.bag[src].is_none() && self.bag[dst].is_none() {
            return false;
        }
        self.bag.swap(src, dst);
        self.dirty = true;
        true
    }

    /// Sorts the bag as the Sort By menu asks (`cmdRequestInventorySort`):
    /// 0 closes the gaps, 1 and 2 go by quality, 3 and 4 by value, and 5 and
    /// 6 by quantity. The first of each pair puts the highest first. False
    /// for any other number.
    pub fn sort_bag(&mut self, order: u32) -> bool {
        if order > 6 {
            return false;
        }
        let mut items: Vec<ItemEntry> = self.bag.iter_mut().filter_map(Option::take).collect();
        let key = |item: &ItemEntry| -> u64 {
            let count = u64::from(item.stack_count.max(1));
            match order {
                1 | 2 => u64::from(item.quality),
                3 | 4 => u64::from(self.sell_value_of(item)) * count,
                _ => count,
            }
        };
        match order {
            0 => {}
            // Equal items keep the order they had.
            1 | 3 | 5 => items.sort_by_key(|item| std::cmp::Reverse(key(item))),
            _ => items.sort_by_key(key),
        }
        for (slot, item) in self.bag.iter_mut().zip(items) {
            *slot = Some(item);
        }
        self.dirty = true;
        true
    }

    /// Why the played character cannot equip `item`; empty when they can.
    pub fn unmet(&self, item: &ItemEntry) -> Vec<Unmet> {
        let Some(wearer) = &self.wearer else {
            return vec![];
        };
        let needs = self
            .item_records
            .get(&item.id)
            .and_then(|r| record_needs(r));
        needs.map_or(vec![], |needs| wearer.unmet(&needs))
    }

    /// [`Self::unmet`] for an item not held yet, by its record.
    pub fn unmet_record(&self, record: &str) -> Vec<Unmet> {
        match (&self.wearer, record_needs(record)) {
            (Some(wearer), Some(needs)) => wearer.unmet(&needs),
            _ => vec![],
        }
    }

    /// The first thing in the way of equipping what a 1-based bag slot holds,
    /// with the item's name.
    pub fn refusal(&self, bag_slot: u32) -> Option<(String, Unmet)> {
        let at = bag_slot.checked_sub(1)? as usize;
        let item = self.bag.get(at)?.as_ref()?;
        item.equip_slot?;
        let why = self.unmet(item).first().copied()?;
        Some((item.name.clone(), why))
    }

    /// Sets who the gear is on. Worn gear their combat style cannot use, from
    /// an older save or from before a change of style, moves to the bag; its
    /// names and reasons are returned. Gear that only asks for a higher level
    /// or another alignment stays on.
    pub fn set_wearer(&mut self, wearer: Option<Wearer>) -> Vec<(String, Unmet)> {
        if self.wearer != wearer {
            let style = |w: &Option<Wearer>| w.as_ref().map(|w| w.style.clone());
            self.check_worn |= style(&self.wearer) != style(&wearer);
            self.wearer = wearer;
            self.dirty = true;
        }
        self.change_gear();
        if !self.check_worn || self.wearer.is_none() || !self.seeded_with_catalog {
            return vec![];
        }
        self.check_worn = false;
        let mut moved = vec![];
        for slot in 0..EQUIP_SLOT_COUNT {
            let Some(item) = &self.equipped[slot] else {
                continue;
            };
            let Some(why) = self.unmet(item).into_iter().find(|why| why.is_style()) else {
                continue;
            };
            // With no free slot the bag grows; past its limit the item
            // stays on rather than being lost.
            let Some(free) = self
                .first_free()
                .or_else(|| self.bag.iter().position(Option::is_none))
            else {
                break;
            };
            self.bag_capacity = self.bag_capacity.max(free + 1);
            moved.push((item.name.clone(), why));
            self.bag[free] = self.equipped[slot].take();
            self.dirty = true;
        }
        moved
    }

    /// Changes into the gear a loadout was saved with, as soon as the wearer
    /// has the loadout's combat style.
    pub fn wear(&mut self, gear: Vec<String>) {
        self.gear_to_wear = Some(gear);
    }

    fn change_gear(&mut self) {
        let Some(gear) = self.gear_to_wear.take() else {
            return;
        };
        let mut worn = std::mem::replace(&mut self.equipped, std::array::from_fn(|_| None));
        let mut bag = std::mem::replace(&mut self.bag, std::array::from_fn(|_| None));
        let room = self.bag_capacity.min(BAG_STORAGE);
        let missing = swtor_world::loadout_slots::change_gear(
            &gear,
            &mut worn,
            &mut bag[..room],
            |item| self.item_records.get(&item.id).cloned(),
            |item| self.unmet(item).is_empty(),
            |item, slot| item.equip_slot.is_some_and(|s| slot_matches(s, slot as u8)),
        );
        self.equipped = worn;
        self.bag = bag;
        self.missing_gear += missing;
        self.dirty = true;
    }

    /// How much of a loadout's gear could not be put on, once.
    pub fn take_missing_gear(&mut self) -> usize {
        std::mem::take(&mut self.missing_gear)
    }

    /// The worn gear as a loadout keeps it: each slot and its record.
    pub fn worn_gear(&self) -> Vec<String> {
        if let Some(gear) = self.gear_to_wear.as_ref().filter(|g| !g.is_empty()) {
            return gear.clone();
        }
        let record = |item: &ItemEntry| self.item_records.get(&item.id);
        let entry = |(at, item): (usize, &Option<ItemEntry>)| {
            let record = record(item.as_ref()?)?;
            Some(swtor_world::loadout_slots::gear_entry(at + 1, record))
        };
        self.equipped.iter().enumerate().filter_map(entry).collect()
    }

    /// Equip an item from a 1-based bag slot into a 1-based equipment slot (`1..=15`).
    pub fn equip_from_bag(&mut self, bag_slot: u32, equip_slot: u32) -> bool {
        let Some(bag_idx) = bag_slot.checked_sub(1).map(|i| i as usize) else {
            return false;
        };
        let Some(eq_idx) = equip_slot.checked_sub(1).map(|i| i as usize) else {
            return false;
        };
        if bag_idx >= self.bag_capacity || eq_idx >= EQUIP_SLOT_COUNT {
            return false;
        }
        let Some(item) = &self.bag[bag_idx] else {
            return false;
        };
        if item
            .equip_slot
            .is_none_or(|s| !slot_matches(s, equip_slot as u8))
            || !self.unmet(item).is_empty()
        {
            return false;
        }
        std::mem::swap(&mut self.bag[bag_idx], &mut self.equipped[eq_idx]);
        self.dirty = true;
        true
    }

    /// Unequip an item from Character Sheet to a 1-based bag slot.
    ///
    /// `SlotPanel.onPlayerSlotPress` and `onPlayerSlotDragOut` start drags
    /// with `slot.getId()` (the equipped item's `id`), so this matches by
    /// `item.id` first and falls back to 1-based equipment slot index `1..=15`.
    /// An empty bag slot takes it; one holding gear for the same slot swaps
    /// it in; any other drop puts it in the first free slot. `false` when
    /// nothing is worn there or the bag is full (it stays on).
    pub fn unequip_to_bag(&mut self, src_item_or_slot: u32, bag_slot: u32) -> bool {
        let eq_idx = self
            .equipped
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|it| it.id == src_item_or_slot))
            .or_else(|| {
                let idx = src_item_or_slot.checked_sub(1)? as usize;
                (idx < EQUIP_SLOT_COUNT && self.equipped[idx].is_some()).then_some(idx)
            });
        let Some(eq_idx) = eq_idx else {
            return false;
        };
        let equip_slot_num = (eq_idx + 1) as u8;
        let wanted = bag_slot
            .checked_sub(1)
            .map(|i| i as usize)
            .filter(|i| *i < self.bag_capacity)
            .filter(|i| {
                self.bag[*i].as_ref().is_none_or(|it| {
                    it.equip_slot == Some(equip_slot_num) && self.unmet(it).is_empty()
                })
            });
        let Some(bag_idx) = wanted.or_else(|| self.first_free()) else {
            return false;
        };
        std::mem::swap(&mut self.equipped[eq_idx], &mut self.bag[bag_idx]);
        self.dirty = true;
        true
    }

    /// Delete the item in a 1-based bag slot.
    pub fn destroy_bag_slot(&mut self, bag_slot: u32) -> bool {
        let Some(bag_idx) = bag_slot.checked_sub(1).map(|i| i as usize) else {
            return false;
        };
        if bag_idx >= self.bag_capacity || self.bag[bag_idx].is_none() {
            return false;
        }
        self.bag[bag_idx] = None;
        self.dirty = true;
        true
    }

    /// Classifies a bag consumable without removing it from the bag yet, so
    /// combat lockouts and cooldowns can be checked before spending a charge.
    pub fn peek_consumable(
        &self,
        item_id: u32,
        player_level: u8,
        cap: Option<u8>,
    ) -> Option<UseItemOutcome> {
        let item = self
            .bag
            .iter()
            .flatten()
            .find(|it| it.id == item_id && it.is_consumable)?;
        let record = self.item_records.get(&item_id).map(String::as_str);
        classify_consumable(item, record, player_level, cap)
    }

    /// The bag stack with this id or, once that one is used up, another stack
    /// of the same item.
    pub fn stack_like(&self, item_id: u32) -> Option<u32> {
        let record = self.item_records.get(&item_id);
        let mut ids = self.bag.iter().flatten().map(|it| it.id);
        ids.clone().find(|id| *id == item_id).or_else(|| {
            record?;
            ids.find(|id| self.item_records.get(id) == record)
        })
    }

    /// Consumes one unit of a stackable bag item after its effect succeeds.
    pub fn consume_bag_item(&mut self, item_id: u32) -> bool {
        let Some(bag_idx) = self
            .bag
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|it| it.id == item_id))
        else {
            return false;
        };
        let slot_mut = self.bag[bag_idx].as_mut().unwrap();
        if slot_mut.stack_count > 1 {
            slot_mut.stack_count -= 1;
        } else {
            self.bag[bag_idx] = None;
        }
        self.dirty = true;
        true
    }

    /// Right-click / use an item by its `ItemEntry::id`.
    pub fn use_item_by_id(&mut self, item_id: u32) -> UseItemOutcome {
        if let Some(bag_idx) = self
            .bag
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|it| it.id == item_id))
        {
            let item = self.bag[bag_idx].as_ref().unwrap();
            if item.is_consumable {
                let record = self.item_records.get(&item_id).map(String::as_str);
                let Some(outcome) = classify_consumable(item, record, 1, None) else {
                    return UseItemOutcome::NoUse {
                        item_name: item.name.clone(),
                    };
                };
                let reusable = matches!(
                    &outcome,
                    UseItemOutcome::ConsumedMedpac { spec, .. } if spec.reusable
                );
                if !reusable {
                    self.consume_bag_item(item_id);
                }
                return outcome;
            }
            if let Some((item_name, why)) = self.refusal(bag_idx as u32 + 1) {
                return UseItemOutcome::CannotEquip { item_name, why };
            }
            if let Some(eq_slot) = item.equip_slot {
                use flash_hud::hsl_enums as e;
                let target_slot = match eq_slot {
                    e::EQUIP_SLOT_IMPLANT_1
                        if self.equipped[(e::EQUIP_SLOT_IMPLANT_1 - 1) as usize].is_some()
                            && self.equipped[(e::EQUIP_SLOT_IMPLANT_2 - 1) as usize].is_none() =>
                    {
                        e::EQUIP_SLOT_IMPLANT_2
                    }
                    e::EQUIP_SLOT_RELIC_1
                        if self.equipped[(e::EQUIP_SLOT_RELIC_1 - 1) as usize].is_some()
                            && self.equipped[(e::EQUIP_SLOT_RELIC_2 - 1) as usize].is_none() =>
                    {
                        e::EQUIP_SLOT_RELIC_2
                    }
                    other => other,
                };
                let eq_idx = (target_slot as usize).saturating_sub(1);
                if eq_idx < EQUIP_SLOT_COUNT {
                    let name = item.name.clone();
                    std::mem::swap(&mut self.bag[bag_idx], &mut self.equipped[eq_idx]);
                    self.dirty = true;
                    return UseItemOutcome::Equipped {
                        item_name: name,
                        slot: target_slot,
                    };
                }
            }
            return UseItemOutcome::NoUse {
                item_name: item.name.clone(),
            };
        }

        // Worn gear right-clicked: off into the first free bag slot.
        if let Some(eq_idx) = self
            .equipped
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|it| it.id == item_id))
        {
            let Some(free_bag) = self.first_free() else {
                return UseItemOutcome::BagFull;
            };
            let name = self.equipped[eq_idx].as_ref().unwrap().name.clone();
            self.bag[free_bag] = self.equipped[eq_idx].take();
            self.dirty = true;
            return UseItemOutcome::Unequipped {
                item_name: name,
                bag_slot: (free_bag + 1) as u8,
            };
        }

        UseItemOutcome::None
    }

    /// Average item rating across currently equipped slots.
    pub fn average_item_rating(&self) -> u32 {
        let mut sum = 0u32;
        let mut count = 0u32;
        for item in self.equipped.iter().flatten() {
            sum += item.item_rating;
            count += 1;
        }
        sum.checked_div(count).unwrap_or(0)
    }

    /// Sum of armor rating across all currently equipped items.
    pub fn total_armor_rating(&self) -> u32 {
        self.equipped
            .iter()
            .flatten()
            .map(|it| it.armor_rating)
            .sum()
    }

    /// The game record name of each worn item that has one, in slot order.
    pub fn equipped_records(&self) -> Vec<String> {
        self.equipped
            .iter()
            .flatten()
            .filter_map(|it| self.item_records.get(&it.id).cloned())
            .collect()
    }

    /// The game record name of each carried item that has one, in bag order.
    pub fn inventory_records(&self) -> Vec<String> {
        self.bag
            .iter()
            .flatten()
            .filter_map(|it| self.item_records.get(&it.id).cloned())
            .collect()
    }

    /// Snapshot of currently equipped `(1-based slot_num, ItemEntry)` pairs for
    /// `getsPlayerEquipmentSlots`.
    pub fn equipped_snapshot(&self) -> Vec<(u8, ItemEntry)> {
        self.equipped
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| slot.as_ref().map(|it| ((idx + 1) as u8, it.clone())))
            .collect()
    }

    /// Look up an equipped item by its `ItemEntry::id` (what `SlotPanel.onPlayerSlotPress`
    /// passes to `cmdDragIconBegin`) or by 1-based equipment slot index `1..=15`.
    pub fn find_equipped(&self, item_id_or_slot: u32) -> Option<&ItemEntry> {
        self.equipped
            .iter()
            .flatten()
            .find(|it| it.id == item_id_or_slot)
            .or_else(|| {
                let idx = item_id_or_slot.checked_sub(1)? as usize;
                self.equipped.get(idx)?.as_ref()
            })
    }

    /// Look up a backpack item by 1-based bag slot index `1..=80` (or by `ItemEntry::id`).
    pub fn find_bag(&self, slot_or_item_id: u32) -> Option<&ItemEntry> {
        if let Some(idx) = slot_or_item_id.checked_sub(1).map(|i| i as usize)
            && let Some(Some(it)) = self.bag.get(idx)
        {
            return Some(it);
        }
        self.bag
            .iter()
            .flatten()
            .find(|it| it.id == slot_or_item_id)
    }

    /// Build the 9-element argument list for `Dragger.setDragger` (sprite 20646):
    /// `[ICON_TYPE_ITEM, itemID, name, icon, qty, quality, 0, 0, 0]`.
    pub fn dragger_args_for_item(item: &ItemEntry) -> Vec<Value> {
        let mut tuple = item_slot_tuple(0, item).to_vec();
        tuple.remove(0); // `setDragger` takes `[iconType, ...updateArgs]` with no leading slotNum.
        tuple
    }

    /// Sync Character Sheet header (`as.VariablesPlayer`), stat blocks,
    /// `getsPlayerEquipmentSlots` backing store, live equipment/inventory
    /// slots, and vanity flags to `HudThread`.
    pub fn sync_character_sheet(
        &mut self,
        thread: &HudThread,
        player_name: &str,
        combat_style: &str,
        (level, fights_at): (u32, u32),
        char_sheet: &CharacterSheetInfo,
    ) {
        // 1. Update `as.VariablesPlayer` via `as.InvokeFunctions` (sprite 21619)
        //    so `GearPanel.setName`, `GearPanel.setInfo`, and `CharacterSheetHeader`
        //    read live player name, level, and class.
        thread.invoke_function(
            "setPlayerName",
            vec![Value::String(player_name.to_string())],
        );
        thread.invoke_function(
            "setPlayerLevel",
            super::sync::player_level_args(level, fights_at),
        );
        thread.invoke_function(
            "setPlayerClass",
            vec![
                Value::String(combat_style.to_string()),
                Value::Number(1.0),
                Value::Number(0.0),
            ],
        );

        // 2. Push the 4 GearPanel summary stat blocks (sprite 20607).
        thread.invoke(
            "onChangedPlayerDamageStat",
            vec![
                Value::String("DAMAGE".into()),
                Value::String(char_sheet.damage_stat.clone()),
            ],
        );
        thread.invoke(
            "onChangedPlayerSurvivabilityStat",
            vec![
                Value::String("SURVIVABILITY".into()),
                Value::String(char_sheet.survivability_stat.clone()),
            ],
        );
        thread.invoke(
            "onChangedPlayerSupportStat",
            vec![
                Value::String("SUPPORT".into()),
                Value::String(char_sheet.support_stat.clone()),
            ],
        );
        thread.invoke(
            "onChangedPlayerItemRankStat",
            vec![
                Value::String("ITEM RATING".into()),
                Value::String(char_sheet.item_rating_stat.clone()),
            ],
        );

        // 3. Push live equipped gear snapshot for `getsPlayerEquipmentSlots`
        //    plus per-slot change events for open `GearPanel` and `Inventory`.
        self.push_slots_and_vanity(thread);
    }

    /// The first free slot within the bag's capacity.
    pub fn first_free(&self) -> Option<usize> {
        self.bag[..self.bag_capacity.min(BAG_STORAGE)]
            .iter()
            .position(Option::is_none)
    }

    /// Free slots within the bag's capacity.
    pub fn bag_free(&self) -> usize {
        self.bag[..self.bag_capacity.min(BAG_STORAGE)]
            .iter()
            .filter(|s| s.is_none())
            .count()
    }

    /// A bag grown for a character who held more than 50 shrinks back once
    /// they hold few enough: what sits above the 50th slot moves down.
    pub fn trim_capacity(&mut self) {
        if self.bag_capacity <= BAG_SLOT_COUNT || self.bag_used() > BAG_SLOT_COUNT {
            return;
        }
        for at in BAG_SLOT_COUNT..BAG_STORAGE {
            if self.bag[at].is_some() {
                let Some(free) = self.bag[..BAG_SLOT_COUNT].iter().position(Option::is_none) else {
                    return;
                };
                self.bag[free] = self.bag[at].take();
            }
        }
        self.bag_capacity = BAG_SLOT_COUNT;
        info!("inventory: the bag is back to {BAG_SLOT_COUNT} slots");
    }

    /// How many bag slots hold an item.
    pub fn bag_used(&self) -> usize {
        self.bag.iter().filter(|s| s.is_some()).count()
    }

    /// Push equipped gear, occupied/changed inventory slots, and vanity flags to `HudThread`.
    pub fn push_slots_and_vanity(&mut self, thread: &HudThread) {
        self.trim_capacity();
        thread.set_equipped_slots(self.equipped_snapshot());

        for (idx, maybe_item) in self.equipped.iter().enumerate() {
            let slot_num = (idx + 1) as u8;
            if let Some(item) = maybe_item {
                thread.set_item(item.clone());
                if let Some(&sell) = self.item_sell_values.get(&item.id) {
                    thread.set_item_sell_value(item.id, sell);
                }
                if let Some(armor_type) = self.item_armor_types.get(&item.id) {
                    thread.set_item_armor_type(item.id, armor_type.clone());
                }
                if let Some((chance, absorb)) = self
                    .item_records
                    .get(&item.id)
                    .and_then(|fqn| record_shield_stats(fqn))
                {
                    thread.set_item_shield_stats(item.id, chance, absorb);
                }
                thread.invoke(
                    "onChangedPlayerEquipmentSlot",
                    item_slot_tuple(slot_num, item).to_vec(),
                );
            } else {
                thread.invoke(
                    "onChangedPlayerEquipmentSlot",
                    vec![Value::Number(f64::from(slot_num)), Value::Null],
                );
            }
        }
        for (idx, maybe_item) in self
            .bag
            .iter()
            .enumerate()
            .take(self.bag_capacity.max(BAG_SLOT_COUNT))
        {
            let slot_num = (idx + 1) as u8;
            if let Some(item) = maybe_item {
                thread.set_item(item.clone());
                if let Some(&sell) = self.item_sell_values.get(&item.id) {
                    thread.set_item_sell_value(item.id, sell);
                }
                if let Some(armor_type) = self.item_armor_types.get(&item.id) {
                    thread.set_item_armor_type(item.id, armor_type.clone());
                }
                if let Some((chance, absorb)) = self
                    .item_records
                    .get(&item.id)
                    .and_then(|fqn| record_shield_stats(fqn))
                {
                    thread.set_item_shield_stats(item.id, chance, absorb);
                }
                thread.invoke(
                    "onChangedInventorySlot",
                    item_slot_tuple(slot_num, item).to_vec(),
                );
                self.last_occupied_bag[idx] = true;
            } else if self.last_occupied_bag[idx] {
                thread.invoke(
                    "onChangedInventorySlot",
                    vec![Value::Number(f64::from(slot_num)), Value::Null],
                );
                self.last_occupied_bag[idx] = false;
            }
        }

        // The bag's counter reads used/total, as in SWTOR (`4/50`).
        thread.invoke(
            "setInventoryCapacity",
            vec![Value::Number(self.bag_used() as f64)],
        );
        thread.invoke(
            "setInventoryMaxCapacity",
            vec![Value::Number(self.bag_capacity as f64)],
        );

        // `SlotPanel.setHideHelmet(canUseHideHelmet, hideHelmet)` takes 2 booleans.
        thread.invoke("setVanityHideHelmetPaidPermission", vec![Value::Bool(true)]);
        thread.invoke(
            "setPlayerHideHelmet",
            vec![Value::Bool(true), Value::Bool(self.hide_helmet)],
        );
        thread.invoke(
            "setPlayerDarkSideCorruptionVisibility",
            vec![Value::Bool(self.dark_side_corruption)],
        );
        let mut color_flags = Vec::with_capacity(EQUIP_SLOT_COUNT);
        for _ in 0..EQUIP_SLOT_COUNT {
            color_flags.push(Value::Bool(self.unify_colors));
        }
        thread.invoke("setPlayerColorMatchFlags", color_flags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_in_bag_fills_the_first_free_slot_and_numbers_items() {
        let mut inv = PlayerInventory::default();
        inv.ensure_seeded("Jedi Knight", 1, None, None);
        let item = ItemEntry {
            name: "Flesh Raider Key".into(),
            ..Default::default()
        };
        assert_eq!(inv.put_in_bag(item.clone(), Some("itm.test.key")), Some(7));
        let first = inv.bag[6].as_ref().unwrap().id;
        assert!(first >= FIRST_RUNTIME_ITEM_ID);
        assert_eq!(inv.item_records[&first], "itm.test.key");
        // A second copy gets its own number; a taken number is replaced.
        let taken = ItemEntry { id: 9101, ..item };
        assert_eq!(inv.put_in_bag(taken, None), Some(8));
        assert_ne!(inv.bag[7].as_ref().unwrap().id, 9101);
        assert_ne!(inv.bag[7].as_ref().unwrap().id, first);
        // A full bag takes nothing.
        for slot in inv.bag.iter_mut() {
            slot.get_or_insert_with(ItemEntry::default);
        }
        assert_eq!(inv.put_in_bag(ItemEntry::default(), None), None);
    }

    fn token() -> ItemEntry {
        ItemEntry {
            name: "Token".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_grant_fills_stacks_then_slots_and_a_full_bag_keeps_the_rest_out() {
        const TOKEN: &str = "itm.test.token";
        let mut inv = PlayerInventory::default();
        assert_eq!(inv.add_count(&token(), TOKEN, 10, 25), 25);
        let counts = |inv: &PlayerInventory| -> Vec<u32> {
            inv.bag.iter().flatten().map(|it| it.stack_count).collect()
        };
        assert_eq!(counts(&inv), [10, 10, 5]);
        // Another record does not join the stack.
        assert_eq!(inv.add_count(&token(), "itm.test.other", 10, 1), 1);
        // Everything else is taken: only the open stack has room.
        for slot in inv.bag.iter_mut() {
            slot.get_or_insert_with(ItemEntry::default);
        }
        assert_eq!(inv.add_count(&token(), TOKEN, 10, 8), 5);
        assert_eq!(inv.add_count(&token(), TOKEN, 10, 8), 0);
        // Gear does not stack.
        let mut inv = PlayerInventory::default();
        assert_eq!(inv.add_count(&token(), TOKEN, 1, 3), 3);
        assert_eq!(counts(&inv), [1, 1, 1]);
    }

    #[test]
    fn a_removal_spans_stacks_and_stops_at_none() {
        const TOKEN: &str = "itm.test.token";
        let mut inv = PlayerInventory::default();
        inv.add_count(&token(), TOKEN, 10, 25);
        inv.add_count(&token(), "itm.test.other", 10, 4);
        assert_eq!(inv.remove_count(TOKEN, 12), 12);
        let left = |inv: &PlayerInventory, record: &str| -> u32 {
            inv.bag
                .iter()
                .flatten()
                .filter(|it| inv.item_records.get(&it.id).is_some_and(|r| r == record))
                .map(|it| it.stack_count)
                .sum()
        };
        assert_eq!(left(&inv, TOKEN), 13);
        assert_eq!(inv.remove_count(TOKEN, 4000), 13);
        assert_eq!(left(&inv, TOKEN), 0);
        assert_eq!(inv.remove_count(TOKEN, 1), 0);
        assert_eq!(inv.remove_count("itm.unknown", 1), 0);
        assert_eq!(left(&inv, "itm.test.other"), 4);
    }

    #[test]
    fn stack_counts_come_back_after_a_reload() {
        const TOKEN: &str = "itm.test.token";
        let mut inv = PlayerInventory::default();
        inv.add_count(&token(), TOKEN, 10, 25);
        let outfits = super::super::outfitter::Outfits::new(vec![0], vec![0]);
        let text = super::super::outfitter::SavedGear::of(&inv, &outfits).write();
        let saved = super::super::outfitter::SavedGear::parse(&text).unwrap();
        let mut bag: Vec<_> = saved
            .bag
            .iter()
            .map(|(slot, record)| (*slot, token(), record.clone()))
            .collect();
        restore_counts(&mut bag, &saved.counts);
        let mut back = PlayerInventory::default();
        back.apply_seed(Seed {
            key: "test".into(),
            equipped: Vec::new(),
            bag,
            hide_helmet: false,
        });
        assert_eq!(back.remove_count(TOKEN, 100), 25);
    }

    #[test]
    fn the_sort_menu_orders_the_bag_and_loses_nothing() {
        let mut inventory = PlayerInventory::default();
        inventory.bag = std::array::from_fn(|_| None);
        let item = |id, quality, stack_count, item_rating| ItemEntry {
            id,
            quality,
            stack_count,
            item_rating,
            ..Default::default()
        };
        inventory.bag[2] = Some(item(1, 2, 5, 1));
        inventory.bag[5] = Some(item(2, 4, 1, 100));
        inventory.bag[9] = Some(item(3, 2, 9, 1));
        let ids = |inv: &PlayerInventory| -> Vec<u32> {
            inv.bag.iter().flatten().map(|i| i.id).collect()
        };
        for (order, want) in [
            (0, [1, 2, 3]),
            (1, [2, 1, 3]),
            (2, [1, 3, 2]),
            (3, [2, 3, 1]),
            (4, [1, 3, 2]),
            (5, [3, 1, 2]),
            (6, [2, 1, 3]),
        ] {
            assert!(inventory.sort_bag(order));
            assert_eq!(ids(&inventory), want, "order {order}");
            assert!(inventory.bag[..3].iter().all(Option::is_some), "no gaps");
        }
        assert!(!inventory.sort_bag(7));
        assert_eq!(ids(&inventory).len(), 3);
    }

    #[test]
    fn a_save_from_the_eighty_slot_bag_loses_nothing() {
        let item = |n: u32| ItemEntry {
            id: n,
            name: format!("Item {n}"),
            ..Default::default()
        };
        // Slots 1-3 and 70-72 held items; 50 slots hold the six easily.
        let mut inv = PlayerInventory::default();
        let seed = Seed {
            key: "t".into(),
            equipped: Vec::new(),
            bag: [1u8, 2, 3, 70, 71, 72]
                .iter()
                .map(|&s| (s, item(u32::from(s)), format!("itm.t.{s}")))
                .collect(),
            hide_helmet: false,
        };
        inv.apply_seed(seed);
        assert_eq!(inv.bag_used(), 6);
        assert_eq!(inv.bag_capacity, BAG_SLOT_COUNT);
        assert!(inv.bag[BAG_SLOT_COUNT..].iter().all(Option::is_none));
        // Sixty items: the bag grows for them, then shrinks once they fit.
        let mut inv = PlayerInventory::default();
        let seed = Seed {
            key: "t".into(),
            equipped: Vec::new(),
            bag: (1u8..=60)
                .map(|s| (s, item(u32::from(s)), format!("itm.t.{s}")))
                .collect(),
            hide_helmet: false,
        };
        inv.apply_seed(seed);
        assert_eq!(inv.bag_used(), 60);
        assert!(inv.bag_capacity >= 60);
        inv.destroy_bag_slot(1);
        for slot in 2..=11 {
            inv.destroy_bag_slot(slot);
        }
        assert_eq!(inv.bag_used(), 49);
        inv.trim_capacity();
        assert_eq!(inv.bag_capacity, BAG_SLOT_COUNT);
        assert_eq!(inv.bag_used(), 49);
        assert!(inv.bag[BAG_SLOT_COUNT..].iter().all(Option::is_none));
    }

    #[test]
    fn the_bag_counts_used_slots_out_of_swtors_fifty() {
        assert_eq!(BAG_SLOT_COUNT, 50);
        let mut inv = PlayerInventory::default();
        assert_eq!(inv.bag_used(), 0);
        inv.put_in_bag(ItemEntry::default(), None);
        inv.put_in_bag(ItemEntry::default(), None);
        assert_eq!(inv.bag_used(), 2);
    }

    #[test]
    fn unequip_takes_gear_off_into_the_bag_and_a_full_bag_keeps_it_on() {
        let mut inv = PlayerInventory::default();
        inv.ensure_seeded("Jedi Knight", 1, None, None);
        // Dragged onto an empty bag slot: it lands there.
        assert!(inv.unequip_to_bag(9003, 20));
        assert!(inv.equipped[(SLOT_CHEST - 1) as usize].is_none());
        assert_eq!(inv.bag[19].as_ref().unwrap().id, 9003);
        // Dragged onto another kind of item: the first free slot instead.
        assert!(inv.unequip_to_bag(9004, 1));
        assert_eq!(inv.bag[0].as_ref().unwrap().id, 9101);
        assert_eq!(inv.bag[6].as_ref().unwrap().id, 9004);
        // Dragged onto gear for the same slot: they swap.
        assert!(inv.unequip_to_bag(9005, 5));
        assert_eq!(
            inv.equipped[(SLOT_FEET - 1) as usize].as_ref().unwrap().id,
            9105
        );
        assert_eq!(inv.bag[4].as_ref().unwrap().id, 9005);
        // Right-click: off into the first free slot.
        assert_eq!(
            inv.use_item_by_id(9006),
            UseItemOutcome::Unequipped {
                item_name: "Initiate's Gloves".into(),
                bag_slot: 8,
            }
        );
        // A full bag: SWTOR keeps the gear on.
        for slot in inv.bag.iter_mut() {
            slot.get_or_insert_with(ItemEntry::default);
        }
        assert_eq!(inv.use_item_by_id(9007), UseItemOutcome::BagFull);
        assert!(!inv.unequip_to_bag(9007, 30));
        assert_eq!(
            inv.equipped[(SLOT_WAIST - 1) as usize].as_ref().unwrap().id,
            9007
        );
    }

    #[test]
    fn bag_drags_start_with_the_item_id() {
        let mut inv = PlayerInventory::default();
        inv.ensure_seeded("Jedi Knight", 1, None, None);
        // Helmet 9106 sits in slot 6; a drag names it by id.
        assert_eq!(inv.bag_slot_of(9106), Some(6));
        assert_eq!(inv.bag_slot_of(12), Some(12));
        assert_eq!(inv.bag_slot_of(81), None);
        assert!(inv.move_bag_to_bag(inv.bag_slot_of(9106).unwrap(), 30));
        assert_eq!(inv.bag[29].as_ref().unwrap().id, 9106);
        // Bag to gear slot by id, swapping the worn chest into the bag.
        assert!(inv.equip_from_bag(inv.bag_slot_of(9102).unwrap(), u32::from(SLOT_CHEST)));
        assert_eq!(inv.bag[1].as_ref().unwrap().id, 9003);
    }

    #[test]
    fn right_click_equips_and_swaps_the_worn_piece_into_the_bag() {
        let mut inv = PlayerInventory::default();
        inv.ensure_seeded("Jedi Knight", 1, None, None);
        // Chestpiece 9102 in bag slot 2 replaces the worn tunic 9003,
        // which takes its bag slot.
        assert_eq!(
            inv.use_item_by_id(9102),
            UseItemOutcome::Equipped {
                item_name: "Battlelord's Chestpiece".into(),
                slot: SLOT_CHEST,
            }
        );
        assert_eq!(
            inv.equipped[(SLOT_CHEST - 1) as usize].as_ref().unwrap().id,
            9102
        );
        assert_eq!(inv.bag[1].as_ref().unwrap().id, 9003);
        // Into an empty slot: the bag slot empties.
        assert_eq!(
            inv.use_item_by_id(9106),
            UseItemOutcome::Equipped {
                item_name: "Battlelord's Helmet".into(),
                slot: SLOT_HEAD,
            }
        );
        assert!(inv.bag[5].is_none());
        // An item with no use (a mount, a pet) does nothing.
        inv.bag[10] = Some(ItemEntry {
            id: 777,
            name: "Speeder".into(),
            ..Default::default()
        });
        assert_eq!(
            inv.use_item_by_id(777),
            UseItemOutcome::NoUse {
                item_name: "Speeder".into()
            }
        );
        assert!(inv.bag[10].is_some());
    }

    #[test]
    fn a_used_up_stack_gives_way_to_another_of_the_same_item() {
        let mut inv = PlayerInventory::default();
        for (n, id) in [5001, 5002, 5003].into_iter().enumerate() {
            inv.bag[n] = Some(ItemEntry {
                id,
                stack_count: 1,
                ..Default::default()
            });
        }
        for id in [5001, 5003] {
            inv.item_records.insert(id, "itm.stim".into());
        }
        assert_eq!(inv.stack_like(5001), Some(5001));
        assert!(inv.consume_bag_item(5001));
        assert_eq!(inv.stack_like(5001), Some(5003));
        assert!(inv.consume_bag_item(5003));
        assert_eq!(inv.stack_like(5001), None);
        assert_eq!(inv.stack_like(9), None, "nothing known of it");
    }

    #[test]
    fn con_slots_map_to_sheet_slots() {
        assert_eq!(equip_slot_for_con_slot(7), Some(SLOT_CHEST));
        assert_eq!(equip_slot_for_con_slot(3), Some(SLOT_MAIN_HAND));
        assert_eq!(equip_slot_for_con_slot(9), Some(SLOT_HEAD));
        assert_eq!(equip_slot_for_con_slot(1), None); // inventory
        assert_eq!(equip_slot_for_con_slot(67), None); // any
    }

    /// A Guardian, whose rules come from the tables alone, holding a cannon in
    /// the bag's first slot and a pistol in hand.
    fn guardian_with_guns() -> (PlayerInventory, Wearer) {
        use swtor_world::arsenal::{Weapon, advanced_kit};
        struct Nothing;
        impl swtor_world::catalog::PrototypeSource for Nothing {
            fn fields_by_name(&self, _: &str) -> Result<fmt_swtor::gom::fields::Fields, String> {
                Err("nothing".into())
            }
            fn fields_and_name_by_id(
                &self,
                _: u64,
            ) -> Result<(String, fmt_swtor::gom::fields::Fields), String> {
                Err("nothing".into())
            }
        }
        let gun = |id, name: &str, kind: Weapon| {
            remember_record_needs(
                name,
                GearNeeds {
                    weapon: Some(kind.spec()),
                    ..Default::default()
                },
            );
            let item = ItemEntry {
                id,
                name: name.into(),
                equip_slot: Some(SLOT_MAIN_HAND),
                ..Default::default()
            };
            (id, item, name.to_string())
        };
        let mut inv = PlayerInventory::default();
        let (id, item, record) = gun(1, "test.cannon", Weapon::AssaultCannon);
        inv.item_records.insert(id, record);
        inv.bag[0] = Some(item);
        let (id, item, record) = gun(2, "test.pistol", Weapon::BlasterPistol);
        inv.item_records.insert(id, record);
        inv.equipped[SLOT_MAIN_HAND as usize - 1] = Some(item);
        inv.seeded_with_catalog = true;
        let kit = advanced_kit("jedi_knight", "guardian");
        let wearer = Wearer {
            style: std::sync::Arc::new(swtor_world::gear_rules::StyleGear::read(
                &Nothing,
                kit,
                "jedi_knight",
            )),
            level: 80,
            alignment: 0,
        };
        (inv, wearer)
    }

    #[test]
    fn a_refused_item_stays_in_the_bag() {
        let (mut inv, wearer) = guardian_with_guns();
        inv.set_wearer(Some(wearer));
        assert!(!inv.equip_from_bag(1, u32::from(SLOT_MAIN_HAND)));
        assert_eq!(
            inv.use_item_by_id(1),
            UseItemOutcome::CannotEquip {
                item_name: "test.cannon".into(),
                why: Unmet::Weapon,
            }
        );
        assert_eq!(inv.bag[0].as_ref().map(|i| i.id), Some(1));
    }

    #[test]
    fn worn_gear_the_style_cannot_use_moves_to_the_bag() {
        let (mut inv, wearer) = guardian_with_guns();
        // Nothing moves before the character is known.
        assert_eq!(inv.set_wearer(None), []);
        let main = SLOT_MAIN_HAND as usize - 1;
        assert!(inv.equipped[main].is_some());
        let moved = inv.set_wearer(Some(wearer.clone()));
        assert_eq!(moved, [("test.pistol".to_string(), Unmet::Weapon)]);
        assert!(inv.equipped[main].is_none());
        assert_eq!(inv.bag[1].as_ref().map(|i| i.id), Some(2));
        assert_eq!(inv.set_wearer(Some(wearer)), [], "once");
    }

    #[test]
    fn a_loadout_puts_its_own_gear_back_on() {
        let (mut inv, _) = guardian_with_guns();
        let main = SLOT_MAIN_HAND as usize - 1;
        let pistol = inv.worn_gear();
        assert_eq!(pistol, [format!("{SLOT_MAIN_HAND}=test.pistol")]);
        inv.wear(vec![format!("{SLOT_MAIN_HAND}=test.cannon")]);
        inv.set_wearer(None);
        assert_eq!(inv.equipped[main].as_ref().map(|i| i.id), Some(1));
        assert_eq!(inv.bag[0].as_ref().map(|i| i.id), Some(2));
        inv.wear(pistol);
        inv.set_wearer(None);
        assert_eq!(inv.equipped[main].as_ref().map(|i| i.id), Some(2));
        assert_eq!(inv.take_missing_gear(), 0);
        inv.wear(vec![format!("{SLOT_MAIN_HAND}=test.sold")]);
        inv.set_wearer(None);
        assert_eq!(inv.equipped[main].as_ref().map(|i| i.id), Some(2));
        assert_eq!(inv.take_missing_gear(), 1);
    }

    #[test]
    fn seeds_six_requested_test_items_and_supports_binary_drag_flows() {
        let mut inv = PlayerInventory::default();
        inv.ensure_seeded("Jedi Consular", 5, None, None);

        // Verify the 6 requested test items are in bag slots 1..=6.
        let bag_names: Vec<&str> = (0..6)
            .map(|i| inv.bag[i].as_ref().unwrap().name.as_str())
            .collect();
        assert_eq!(
            bag_names,
            vec![
                "Guardian's Lightsaber",
                "Battlelord's Chestpiece",
                "Battlelord's Pants",
                "Battlelord's Gloves",
                "Battlelord's Boots",
                "Battlelord's Helmet",
            ]
        );

        // Equip Helmet from bag slot 6 into Head slot 14.
        assert!(!inv.equip_from_bag(6, 13)); // wrong slot rejected
        assert!(inv.equip_from_bag(6, 14));
        assert_eq!(inv.equipped[13].as_ref().unwrap().id, 9106);
        assert!(inv.bag[5].is_none());

        // `SlotPanel.onPlayerSlotDragOut` sends `item.id` (9106), NOT slot 14.
        assert!(inv.unequip_to_bag(9106, 10));
        assert!(inv.equipped[13].is_none());
        assert_eq!(inv.bag[9].as_ref().unwrap().id, 9106);

        // Right-click lightsaber (9101) swaps with equipped Training Lightsaber (9001).
        let before = inv.average_item_rating();
        assert_eq!(
            inv.use_item_by_id(9101),
            UseItemOutcome::Equipped {
                item_name: "Guardian's Lightsaber".to_string(),
                slot: SLOT_MAIN_HAND,
            }
        );
        assert_eq!(inv.equipped[6].as_ref().unwrap().id, 9101);
        assert_eq!(inv.bag[0].as_ref().unwrap().id, 9001);
        assert!(inv.average_item_rating() >= before);

        // `equipped_snapshot` returns all occupied 1-based slots for `getsPlayerEquipmentSlots`.
        let snap = inv.equipped_snapshot();
        assert_eq!(snap.len(), 7);
        assert!(snap.iter().any(|(s, it)| *s == 7 && it.id == 9101));
    }

    #[test]
    fn consumable_classification_and_paired_slot_equip() {
        use flash_hud::hsl_enums as e;
        let mut inv = PlayerInventory::default();
        inv.bag[0] = Some(ItemEntry {
            id: 5001,
            name: "Advanced Versatile Stim".into(),
            item_rating: 300,
            stack_count: 2,
            is_consumable: true,
            ..Default::default()
        });
        inv.bag[1] = Some(ItemEntry {
            id: 5002,
            name: "Advanced Attack Adrenal".into(),
            item_rating: 300,
            stack_count: 1,
            is_consumable: true,
            ..Default::default()
        });
        inv.bag[2] = Some(ItemEntry {
            id: 5003,
            name: "Reusable Advanced Medpac".into(),
            quality: 4,
            item_rating: 300,
            stack_count: 1,
            is_consumable: true,
            ..Default::default()
        });

        assert!(matches!(
            inv.use_item_by_id(5001),
            UseItemOutcome::ConsumedStim {
                kind: sim::consumables::StimKind::Versatile,
                ..
            }
        ));
        assert_eq!(inv.bag[0].as_ref().unwrap().stack_count, 1);

        assert!(matches!(
            inv.use_item_by_id(5002),
            UseItemOutcome::ConsumedAdrenal {
                kind: sim::consumables::AdrenalKind::Attack,
                ..
            }
        ));
        assert!(inv.bag[1].is_none());

        // Reusable medpac is NOT removed from the bag on use.
        assert!(matches!(
            inv.use_item_by_id(5003),
            UseItemOutcome::ConsumedMedpac { spec, .. } if spec.reusable
        ));
        assert!(inv.bag[2].is_some());

        // Anything else marked as used up does nothing and is kept.
        inv.bag[0] = Some(ItemEntry {
            id: 5007,
            name: "Mass Manipulation Generator".into(),
            stack_count: 5,
            is_consumable: true,
            ..Default::default()
        });
        assert_eq!(inv.peek_consumable(5007, 80, None), None);
        assert!(matches!(
            inv.use_item_by_id(5007),
            UseItemOutcome::NoUse { .. }
        ));
        assert_eq!(inv.bag[0].as_ref().unwrap().stack_count, 5);

        // Paired Relic slots (5 & 6) and Tactical slot (15) equip cleanly.
        inv.bag[3] = Some(ItemEntry {
            id: 5004,
            name: "Relic of Serendipitous Assault".into(),
            equip_slot: Some(e::EQUIP_SLOT_RELIC_1),
            ..Default::default()
        });
        inv.bag[4] = Some(ItemEntry {
            id: 5005,
            name: "Relic of Focused Retribution".into(),
            equip_slot: Some(e::EQUIP_SLOT_RELIC_1),
            ..Default::default()
        });
        inv.bag[5] = Some(ItemEntry {
            id: 5006,
            name: "Spitfire".into(),
            equip_slot: Some(e::EQUIP_SLOT_TACTICAL),
            ..Default::default()
        });
        assert_eq!(
            inv.use_item_by_id(5004),
            UseItemOutcome::Equipped {
                item_name: "Relic of Serendipitous Assault".into(),
                slot: e::EQUIP_SLOT_RELIC_1,
            }
        );
        assert_eq!(
            inv.use_item_by_id(5005),
            UseItemOutcome::Equipped {
                item_name: "Relic of Focused Retribution".into(),
                slot: e::EQUIP_SLOT_RELIC_2,
            }
        );
        assert_eq!(
            inv.use_item_by_id(5006),
            UseItemOutcome::Equipped {
                item_name: "Spitfire".into(),
                slot: e::EQUIP_SLOT_TACTICAL,
            }
        );
    }
}
