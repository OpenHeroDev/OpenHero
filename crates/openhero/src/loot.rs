//! Loot on defeated foes, as SWTOR hands out mission items.
//!
//! A mission task that tracks an item (`swtor_world::quests::MissionTask::item`)
//! is done by holding it, and the records its kill or use names hold the
//! item on their bodies: High-Tech Savages' "Recover a Key from a Flesh
//! Raider Warmaster" leaves the key on the warmaster's corpse. When a foe
//! dies, the player's held missions decide once what its body holds
//! ([`swtor_world::quests::Missions::loot_for`]): only a task the player is
//! on drops its item, as in SWTOR. A body holding loot:
//!
//! - wears the game's loot effect (`fxUsedInScriptProto`'s `items/loot_*`;
//!   a mission item's is `items/loot_quest_new`) and answers the pointer
//!   with the loot cursor and the hover rim;
//! - stays while it holds anything (`Game::corpse_loot`);
//! - opens SWTOR's loot window on a right-click in reach (`flash::loot_ui`);
//!   without the Flash HUD the click takes everything.
//!
//! Taken, a mission item counts towards its mission's item variable and
//! ticks the task ([`swtor_world::quests::Missions::record_loot`]). An
//! emptied body loses its effect and dissolves away over
//! [`crate::CORPSE_LOOTED_FADE_MS`] with the characters' own dissolve
//! (`CharacterDissolve`), on copies of its materials so bodies that share
//! them stay whole.
//!
//! Credits, grey junk and gear are an estimate ([`crate::loot_tables`]):
//! the npc records name loot packages (`0x4000_0042_956d_8c70`, shared ids
//! such as `0x4954_f10c_7137_33c2` on hundreds of mobs) whose tables the
//! install does not hold, so each body is rolled once, at death, from the
//! install's random gear and junk items by the foe's level, rank and kind
//! (its record's blueprint). Its credits are received when its loot window
//! opens (SWTOR's window says "Received:" with the amount); its items go to
//! the bag when taken, and stay on the body when the bag is full.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use play::EntityId;
use swtor_world::quests::{Drop, Missions};
use viewer_bodies::{Body, SkinnedBody};

use crate::loot_tables::{
    BossLootTable, Foe, FoeKind, LootConfig, LootTables, PlayerGear, Rarity, Rng,
};
use crate::{Game, PLAYER, QuestIndex};

/// The effect on a body holding a mission item (`fxUsedInScriptProto`).
pub(crate) const MISSION_LOOT_FX: &str = "items/loot_quest_new";
/// The effects on a body by the best it holds otherwise: blue gear, green
/// gear, anything else (`items/loot_rare`, `loot_premium`, `loot_common`).
pub(crate) const RARE_LOOT_FX: &str = "items/loot_rare";
pub(crate) const PREMIUM_LOOT_FX: &str = "items/loot_premium";
pub(crate) const COMMON_LOOT_FX: &str = "items/loot_common";

/// The blueprint field of an npc record (`npc.blueprints.<kind>.…`).
const NPC_BLUEPRINT: u64 = 0x4000_000f_3bba_9abc;

/// `OPENHERO_LOOT_TEST=1`: every kill drops credits, a piece of gear and
/// junk (for tests).
fn loot_test() -> bool {
    viewer::run_env::var("OPENHERO_LOOT_TEST").is_ok_and(|v| v != "0")
}

/// Grey junk's records (`itm.loot.global.junk.<category>.level_NNN`).
pub(crate) const JUNK_PREFIX: &str = "itm.loot.global.junk.";

/// Puts a looted item in the bag: onto a stack of the same record when one
/// has room (junk stacks, `itmStackSize`), else in the first free slot.
/// False when the bag is full or the record can't be read.
#[cfg(feature = "flash_hud")]
pub(crate) fn put_in_bag(
    inventory: &mut crate::flash::inventory_ui::PlayerInventory,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    record: &str,
) -> bool {
    let most = crate::flash::inventory_ui::item_fields(install, catalog, record)
        .and_then(|f| fmt_swtor::gom::known::ItemRecord::from_fields(&f).stack_size)
        .unwrap_or(1)
        .max(1) as u32;
    if stack_onto(inventory, record, most) {
        return true;
    }
    inventory
        .add_item_to_bag(install, catalog, record)
        .is_some()
}

/// Adds one to a bag stack of `record` holding fewer than `most`.
#[cfg(feature = "flash_hud")]
pub(crate) fn stack_onto(
    inventory: &mut crate::flash::inventory_ui::PlayerInventory,
    record: &str,
    most: u32,
) -> bool {
    if most <= 1 {
        return false;
    }
    let records = &inventory.item_records;
    let Some(item) = inventory
        .bag
        .iter_mut()
        .flatten()
        .find(|it| it.stack_count < most && records.get(&it.id).is_some_and(|r| r == record))
    else {
        return false;
    };
    item.stack_count += 1;
    inventory.dirty = true;
    true
}

/// One thing a body holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Held {
    /// A mission item, counted towards its mission when taken.
    Mission(Drop),
    /// Gear or junk from the estimated tables, by its `itm.*` record.
    Item(String),
}

/// `conSlotQuest` (51) in the game's container slot enum: an item whose
/// slot list (`itmSlotTypes`) names it goes to the inventory's MISSION ITEMS
/// tab. The Tython mission items list `[31, 51]` (loot, quest); an adrenal
/// `[1, 2, 31, 37, 67]` (inventory, bank, loot, buyback, any).
pub(crate) const CON_SLOT_QUEST: i64 = 51;

/// Bit-prefix distinguishing placeable loot chest synthetic `EntityId`s from sim unit ids.
pub(crate) const CHEST_ENTITY_BASE: u32 = 0x1000_0000;

/// Maps a `LootChest` interactable's `id: u64` into a synthetic `EntityId`.
pub(crate) fn chest_entity_id(interactable_id: u64) -> EntityId {
    EntityId(CHEST_ENTITY_BASE | (interactable_id as u32 & 0x0fff_ffff))
}

/// Radius in metres for Area Loot aggregation across nearby corpses (estimate).
pub(crate) const AREA_LOOT_RADIUS_M: f32 = 20.0;

/// Timeout in milliseconds before an active group loot roll auto-passes (estimate).
pub(crate) const LOOT_ROLL_TIMEOUT_MS: u64 = 60_000;

/// Group loot distribution rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LootMode {
    #[default]
    FreeForAll,
    RoundRobin,
    MasterLooter,
}

/// Player/member choice on a group loot roll (`Need` > `Greed` > `Pass`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RollChoice {
    Pass = 0,
    Greed = 1,
    Need = 2,
}

/// Minimum item quality that triggers Need/Greed/Pass group rolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum RollThreshold {
    #[default]
    Premium,
    Prototype,
    Artifact,
}

impl RollThreshold {
    pub(crate) fn threshold_met(self, rarity: Rarity) -> bool {
        match self {
            Self::Premium => matches!(rarity, Rarity::Premium | Rarity::Prototype),
            Self::Prototype => matches!(rarity, Rarity::Prototype),
            Self::Artifact => false,
        }
    }
}

/// One group member's state in an active Need/Greed/Pass roll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RollParticipant {
    pub(crate) id: EntityId,
    pub(crate) name: String,
    pub(crate) choice: Option<RollChoice>,
    pub(crate) roll: u8,
}

/// Active group loot roll for an item on a corpse.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ActiveLootRoll {
    pub(crate) roll_id: u32,
    pub(crate) corpse: EntityId,
    pub(crate) held: Held,
    pub(crate) item_name: String,
    pub(crate) started_at: u64,
    pub(crate) expires_at: u64,
    pub(crate) participants: Vec<RollParticipant>,
}

/// Completed group loot roll outcome.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LootRollOutcome {
    pub(crate) roll_id: u32,
    pub(crate) corpse: EntityId,
    pub(crate) held: Held,
    pub(crate) winner: Option<(EntityId, String, RollChoice, u8)>,
}

/// What a corpse or loot chest holds.
#[derive(Resource, Default)]
pub(crate) struct CorpseLoot {
    /// Each corpse or chest holding items, with what it still holds.
    pub(crate) corpses: HashMap<EntityId, Vec<Held>>,
    /// Each corpse's or chest's credits, until its loot window opens.
    pub(crate) credits: HashMap<EntityId, u32>,
    /// Synthetic `EntityId -> interactable.id` mapping for placeable loot chests.
    pub(crate) chests: HashMap<EntityId, u64>,
    /// World-space (Bevy metres) positions for chest sparkle FX placement.
    pub(crate) chest_positions: HashMap<EntityId, Vec3>,
    /// Chest interactable IDs that have already been emptied so they stay consumed.
    pub(crate) consumed_chests: HashSet<u64>,
    /// Disables multi-corpse Area Loot aggregation when set.
    pub(crate) area_loot_disabled: bool,
    /// Active group loot distribution mode (`FreeForAll`, `RoundRobin`, `MasterLooter`).
    pub(crate) loot_mode: LootMode,
    /// Minimum item quality for Need/Greed/Pass group rolls.
    pub(crate) roll_threshold: RollThreshold,
    /// Designated Master Looter unit when `loot_mode == LootMode::MasterLooter`.
    pub(crate) master_looter: Option<EntityId>,
    /// Active Need/Greed/Pass group loot rolls.
    pub(crate) active_rolls: Vec<ActiveLootRoll>,
    /// Monotonic ID generator for group loot rolls.
    pub(crate) next_roll_id: u32,
    /// Completed roll outcomes ready for delivery/logging.
    pub(crate) pending_roll_outcomes: Vec<LootRollOutcome>,
    /// Last seen area switch generation so switching areas resets chest loot state.
    area_gen: u32,
    /// The estimated tables, read once.
    tables: Option<LootTables>,
    /// Each foe record's kind and junk category, read once.
    kinds: HashMap<String, (FoeKind, &'static str)>,
    /// Varies the rolls between runs.
    seed: u64,
    /// The dead and chests whose drops were worked out (once).
    seen: HashSet<EntityId>,
    /// Each corpse's or chest's loot effect, and which.
    sparkles: HashMap<EntityId, (Entity, &'static str)>,
    /// Bodies whose materials were copied for their dissolve.
    fading: HashSet<Entity>,
}

/// An item's name, picture and quality, and whether it is a mission item.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ItemInfo {
    pub(crate) name: String,
    pub(crate) icon: String,
    pub(crate) quality: u32,
    pub(crate) mission: bool,
}

/// Reads an item record's look (its name from `str.itm`).
pub(crate) fn item_info(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    item: u64,
) -> ItemInfo {
    let look = swtor_world::quest_rewards::item_looks(install, catalog, &[item], "en-us")
        .remove(&item)
        .unwrap_or_default();
    let mission = catalog
        .fields_and_name_by_id(install, item)
        .ok()
        .is_some_and(|(_, f)| {
            fmt_swtor::gom::known::ItemRecord::from_fields(&f)
                .slot_types
                .contains(&CON_SLOT_QUEST)
        });
    ItemInfo {
        name: look.name,
        icon: look.icon,
        quality: look.quality,
        mission,
    }
}

/// Interface strings the loot and destroy prompts use: entry ids of
/// `str/gui/<table>.stb` (the low half of each id).
pub(crate) mod strings {
    pub(crate) const CONTAINER: &str = "container";
    /// "Do you want to destroy <<1>>?"
    pub(crate) const DESTROY_PROMPT: u32 = 38;
    pub(crate) const YES: u32 = 40;
    pub(crate) const NO: u32 = 41;
    /// "Your inventory is full!"
    pub(crate) const INVENTORY_FULL: u32 = 46;
    pub(crate) const LOOT: &str = "loot";
    /// "Received: [<<1>>] <<2[//x%d]>>"
    pub(crate) const RECEIVED_ITEM: u32 = 100;
}

/// An interface string from the install (`str/gui/<table>.stb`, English),
/// each table read once.
pub(crate) fn gui_string(install: &tor_vfs::Install, table: &str, id: u32) -> Option<String> {
    static TABLES: std::sync::Mutex<Option<HashMap<String, HashMap<u32, String>>>> =
        std::sync::Mutex::new(None);
    let mut tables = TABLES.lock().ok()?;
    let tables = tables.get_or_insert_with(HashMap::new);
    let strings = tables.entry(table.to_string()).or_insert_with(|| {
        let path = format!("/resources/en-us/str/gui/{table}.stb");
        install
            .read(&path)
            .and_then(Result::ok)
            .and_then(|bytes| {
                Some(
                    fmt_swtor::stb::read(&bytes)
                        .ok()?
                        .iter()
                        .map(|e| (e.id as u32, e.text.to_string()))
                        .collect(),
                )
            })
            .unwrap_or_default()
    });
    strings.get(&id).map(|s| s.trim_end().to_string())
}

/// Fills a string's `<<1>>` with `first` and drops its other tokens
/// (`<<2[//x%d]>>` is a count shown only above 1).
pub(crate) fn fill_tokens(template: &str, first: &str) -> String {
    let mut out = template.replace("<<1>>", first);
    while let Some(start) = out.find("<<") {
        let Some(len) = out[start..].find(">>") else {
            break;
        };
        out.replace_range(start..start + len + 2, "");
    }
    out.trim().to_string()
}

pub(crate) struct LootPlugin;

impl Plugin for LootPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CorpseLoot>().add_systems(
            Update,
            (find_drops, take_without_hud, sparkle, fade).chain(),
        );
    }
}

/// The record a mission names a foe by: its own, or its encounter's when
/// only that is named (as a kill is credited).
fn foe_record(g: &Game, missions: &Missions, id: EntityId) -> Option<String> {
    let record = g.foe_records.get(&id)?.clone();
    let encounter = g.foe_spawners.get(&id).and_then(|(_, e)| e.clone());
    Some(match encounter {
        Some(e) if missions.drops(&record).is_empty() && !missions.drops(&e).is_empty() => e,
        _ => record,
    })
}

/// Rolls drops once for any unrolled `LootChest` interactables in `g.interactables`.
pub(crate) fn roll_chest_drops(
    g: &Game,
    missions: &Missions,
    loot: &mut CorpseLoot,
    tables: &LootTables,
    player: &PlayerGear,
) {
    if loot.seed == 0 {
        loot.seed = 1;
    }
    let level = u32::from(g.player_level.max(1));
    let typical = missions.rewards.typical_credits(i64::from(level));
    for item in &g.interactables {
        if item.kind != play::interact::InteractableKind::LootChest
            || item.restricted
            || loot.consumed_chests.contains(&item.id)
        {
            continue;
        }
        let id = chest_entity_id(item.id);
        if !loot.seen.insert(id) {
            continue;
        }
        loot.chests.insert(id, item.id);
        loot.chest_positions.insert(id, Vec3::from(item.position));
        let mut held: Vec<Held> = missions
            .loot_for(&g.world.quests, &item.record)
            .into_iter()
            .map(Held::Mission)
            .collect();
        let lower = item.record.to_ascii_lowercase();
        let toughness = if lower.contains("champion")
            || lower.contains("boss")
            || lower.contains("treasure")
            || lower.contains("security")
        {
            6
        } else {
            5
        };
        let foe = Foe {
            level,
            toughness,
            kind: FoeKind::Humanoid,
            junk: "npchumanoid",
        };
        let mut rng = Rng::new(loot.seed ^ item.id.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let rolled = tables.roll(&foe, player, typical, true, &mut rng);
        held.extend(rolled.items.iter().cloned().map(Held::Item));
        if held.is_empty() && rolled.credits == 0 {
            continue;
        }
        info!(
            "loot chest: {} ({}) holds {} credits, {}",
            item.name,
            item.record,
            rolled.credits,
            held.iter()
                .map(|h| match h {
                    Held::Mission(d) => format!("{:016x}", d.item),
                    Held::Item(r) => r.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        );
        if rolled.credits > 0 {
            loot.credits.insert(id, rolled.credits);
        }
        if !held.is_empty() {
            loot.corpses.insert(id, held);
        }
    }
}

/// Works out what each newly dead foe's body and loot chest holds, and forgets
/// the loot of a foe that came back or chests from a previous area.
fn find_drops(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    mut loot: ResMut<CorpseLoot>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    area_gen: Option<Res<crate::area_switch::AreaGeneration>>,
) {
    let gen_now = area_gen.as_deref().map_or(0, |a| a.0);
    if gen_now != loot.area_gen {
        loot.area_gen = gen_now;
        let old_chests: Vec<EntityId> = loot.chests.keys().copied().collect();
        for id in old_chests {
            loot.seen.remove(&id);
            loot.corpses.remove(&id);
            loot.credits.remove(&id);
        }
        loot.chests.clear();
        loot.chest_positions.clear();
        loot.consumed_chests.clear();
    }
    let g = &mut *game;
    expire_abandoned_corpses(g, &mut loot);
    let _expired_rolls = expire_loot_rolls(&mut loot, g.world.now);
    let outcomes: Vec<LootRollOutcome> = loot.pending_roll_outcomes.drain(..).collect();
    if let Some(missions) = index.loaded() {
        for outcome in outcomes {
            if let Some((winner_id, winner_name, choice, roll_val)) = outcome.winner {
                if take(g, missions, &mut loot, outcome.corpse, &outcome.held, &format!("{:?}", outcome.held)) {
                    let line = format!(
                        "group loot: {winner_name} (#{}) won {:?} ({choice:?} {roll_val})",
                        winner_id.0, outcome.held
                    );
                    info!("{line}");
                    g.log.push(line);
                }
            }
        }
    }
    let revived: Vec<EntityId> = loot
        .seen
        .iter()
        .copied()
        .filter(|id| !loot.chests.contains_key(id) && g.world.unit(*id).is_none_or(|u| u.alive()))
        .collect();
    for id in revived {
        loot.seen.remove(&id);
        loot.corpses.remove(&id);
        loot.credits.remove(&id);
        g.corpse_loot.remove(&id);
    }
    let dead: Vec<EntityId> = g
        .world
        .units
        .iter()
        .filter(|u| u.id != PLAYER && !u.alive() && !loot.seen.contains(&u.id))
        .map(|u| u.id)
        .collect();
    let has_new_chests = g.interactables.iter().any(|item| {
        item.kind == play::interact::InteractableKind::LootChest
            && !item.restricted
            && !loot.consumed_chests.contains(&item.id)
            && !loot.seen.contains(&chest_entity_id(item.id))
    });
    if dead.is_empty() && !has_new_chests {
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return;
    };
    let loot = &mut *loot;
    let tables = loot
        .tables
        .get_or_insert_with(|| {
            let config = LootConfig::load();
            let boss_loot = BossLootTable::load();
            let t = match swtor_world::item_catalog::ItemCatalog::load_or_build_default(
                &install.0,
                "default",
            ) {
                Ok(item_cat) => LootTables::from_item_catalog(&item_cat, config, boss_loot),
                Err(_) => {
                    let names: Vec<String> = ["itm.eq.random.", "itm.loot.global.junk."]
                        .iter()
                        .flat_map(|p| catalog.0.names_starting_with(p))
                        .collect();
                    let mut t = LootTables::from_names(names.iter().map(String::as_str));
                    t.config = config;
                    t.boss_loot = boss_loot;
                    t
                }
            };
            info!(
                "loot: estimated tables: {} gear, {} junk items, {} zone pools",
                t.gear.len(),
                t.junk.len(),
                t.zone_pools.len(),
            );
            t
        })
        .clone();
    if loot.seed == 0 {
        loot.seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64 | 1);
    }
    let class = viewer::run_env::var("OPENHERO_CLASS").unwrap_or_else(|_| "jedi_knight".into());
    let discipline = viewer::run_env::var("OPENHERO_DISCIPLINE").ok();
    let smart_loot = viewer::run_env::var("OPENHERO_SMART_LOOT").as_deref() != Ok("0");
    let player = PlayerGear::of_class_and_discipline(&class, discipline.as_deref(), smart_loot);
    if has_new_chests {
        roll_chest_drops(g, missions, loot, &tables, &player);
    }
    for id in dead {
        loot.seen.insert(id);
        let Some(own) = g.foe_records.get(&id).cloned() else {
            continue;
        };
        let mut held: Vec<Held> = foe_record(g, missions, id)
            .map(|record| missions.loot_for(&g.world.quests, &record))
            .unwrap_or_default()
            .into_iter()
            .map(Held::Mission)
            .collect();
        let (kind, junk) = *loot
            .kinds
            .entry(own.clone())
            .or_insert_with(|| foe_kind(&install.0, &catalog.0, &own));
        let foe = Foe {
            level: u32::from(g.foe_levels.get(&id).copied().unwrap_or(1).max(1)),
            toughness: g.foe_toughness.get(&id).copied().unwrap_or(3),
            kind,
            junk,
        };
        let mut rng = Rng::new(loot.seed ^ u64::from(id.0).wrapping_mul(0x9e37_79b9) ^ g.world.now);
        let rolled = tables.roll_for_npc(
            Some(&own),
            &foe,
            &player,
            missions.rewards.typical_credits(i64::from(foe.level)),
            loot_test(),
            &mut rng,
        );
        held.extend(rolled.items.iter().cloned().map(Held::Item));
        if held.is_empty() && rolled.credits == 0 {
            continue;
        }
        info!(
            "loot: {own} ({kind:?}, level {}, toughness {}) holds {} credits, {}",
            foe.level,
            foe.toughness,
            rolled.credits,
            held.iter()
                .map(|h| match h {
                    Held::Mission(d) => format!("{:016x}", d.item),
                    Held::Item(r) => r.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        );
        if rolled.credits > 0 {
            loot.credits.insert(id, rolled.credits);
        }
        if !held.is_empty() {
            loot.corpses.insert(id, held);
        }
        g.corpse_loot.insert(id, None);
    }
}

/// A foe record's kind and junk category, from its blueprint (or its class
/// package without one).
fn foe_kind(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    record: &str,
) -> (FoeKind, &'static str) {
    let Ok(fields) = catalog.fields_by_name(install, record) else {
        return (FoeKind::Humanoid, "npchumanoid");
    };
    let name_of = |id: Option<u64>| {
        id.and_then(|id| catalog.name_by_id(install, id))
            .unwrap_or_default()
    };
    let blueprint = name_of(
        fields
            .fields
            .iter()
            .find(|f| f.id == NPC_BLUEPRINT)
            .and_then(|f| match f.value {
                fmt_swtor::gom::fields::Value::Ref(id)
                | fmt_swtor::gom::fields::Value::Ref2(id) => Some(id),
                _ => None,
            }),
    );
    let package = name_of(fmt_swtor::gom::known::Npc::from_fields(&fields).class_package);
    let kind = FoeKind::of(&blueprint, &package);
    let junk = crate::loot_tables::junk_category(kind, &blueprint);
    info!("loot: {record} is {kind:?} ({blueprint}, {package}), junk {junk}");
    (kind, junk)
}

/// Whether a corpse still holds anything (items, or credits not yet
/// received).
pub(crate) fn holds_anything(loot: &CorpseLoot, corpse: EntityId) -> bool {
    loot.corpses.get(&corpse).is_some_and(|h| !h.is_empty()) || loot.credits.contains_key(&corpse)
}

/// Marks a corpse or chest emptied once it holds nothing: corpses start to
/// fade, and chests are marked consumed/restricted so they cannot be re-looted.
pub(crate) fn settle(g: &mut Game, loot: &mut CorpseLoot, corpse: EntityId) {
    if !holds_anything(loot, corpse) {
        if g.corpse_loot.get(&corpse) == Some(&None) {
            loot.corpses.remove(&corpse);
            g.corpse_loot.insert(corpse, Some(g.world.now));
        }
        if let Some(&interactable_id) = loot.chests.get(&corpse) {
            loot.corpses.remove(&corpse);
            loot.consumed_chests.insert(interactable_id);
            if let Some(item) = g.interactables.iter_mut().find(|i| i.id == interactable_id) {
                item.restricted = true;
            }
        }
    }
}

/// Takes one thing off a corpse: a mission item counts towards its mission
/// and may tick its task (an estimated item is put in the bag by the
/// caller first). An emptied corpse starts to fade. False when the corpse
/// doesn't hold it.
pub(crate) fn take(
    g: &mut Game,
    missions: &Missions,
    loot: &mut CorpseLoot,
    corpse: EntityId,
    held: &Held,
    name: &str,
) -> bool {
    let Some(holds) = loot.corpses.get_mut(&corpse) else {
        return false;
    };
    let Some(at) = holds.iter().position(|h| h == held) else {
        return false;
    };
    holds.remove(at);
    let line = format!("looted {name}");
    info!("{line}");
    g.log.push(line);
    if let Held::Mission(drop) = held {
        let changes = missions.record_loot(&mut g.world.quests, drop.mission, drop.item);
        crate::report_mission_changes(g, missions, changes);
        crate::story::save_quests(g);
    }
    settle(g, loot, corpse);
    true
}

/// Takes a corpse's credits (once): the amount, 0 when it has none left.
pub(crate) fn take_credits(g: &mut Game, loot: &mut CorpseLoot, corpse: EntityId) -> u32 {
    let credits = loot.credits.remove(&corpse).unwrap_or(0);
    if credits > 0 {
        let line = format!("looted {credits} credits");
        info!("{line}");
        g.log.push(line);
    }
    credits
}

/// Expires abandoned unlooted corpses once `corpse_gone` becomes true,
/// clearing their remaining items, credits, and loot markers.
pub(crate) fn expire_abandoned_corpses(g: &mut Game, loot: &mut CorpseLoot) {
    let expired: Vec<EntityId> = g
        .corpse_loot
        .iter()
        .filter_map(|(&id, &state)| {
            (state.is_none()
                && !loot.chests.contains_key(&id)
                && crate::corpse_gone(g.foe_died_at.get(&id).copied(), Some(state), g.world.now))
            .then_some(id)
        })
        .collect();
    for id in expired {
        loot.corpses.remove(&id);
        loot.credits.remove(&id);
        g.corpse_loot.remove(&id);
    }
}

/// Returns `primary` plus any other unlooted corpses within `radius_m`
/// (in Bevy metres) when Area Loot is enabled.
pub(crate) fn area_loot_targets(
    g: &Game,
    loot: &CorpseLoot,
    primary: EntityId,
    radius_m: f32,
) -> Vec<EntityId> {
    let mut targets = Vec::new();
    if holds_anything(loot, primary) {
        targets.push(primary);
    }
    if loot.area_loot_disabled || loot.chests.contains_key(&primary) {
        return targets;
    }
    let Some(primary_pos) = g.world.unit(primary).map(|u| crate::to_bevy(u.position)) else {
        return targets;
    };
    let radius_sq = radius_m * radius_m;
    let mut nearby: Vec<EntityId> = loot
        .corpses
        .keys()
        .chain(loot.credits.keys())
        .copied()
        .filter(|&id| id != primary && !loot.chests.contains_key(&id) && holds_anything(loot, id))
        .filter(|&id| {
            g.world
                .unit(id)
                .is_some_and(|u| crate::to_bevy(u.position).distance_squared(primary_pos) <= radius_sq)
        })
        .collect();
    nearby.sort_by_key(|id| id.0);
    nearby.dedup();
    targets.extend(nearby);
    targets
}

/// Returns `true` when `held` should trigger a Need/Greed/Pass group roll.
pub(crate) fn requires_group_roll(loot: &CorpseLoot, group_size: usize, held: &Held) -> bool {
    if group_size <= 1 || loot.loot_mode == LootMode::MasterLooter {
        return false;
    }
    let Held::Item(record) = held else {
        return false;
    };
    loot.tables
        .as_ref()
        .and_then(|t| t.rarity_of(record))
        .is_some_and(|r| loot.roll_threshold.threshold_met(r))
}

/// Starts a Need/Greed/Pass group roll for `held` on `corpse`, returning its `roll_id`.
pub(crate) fn start_loot_roll(
    loot: &mut CorpseLoot,
    corpse: EntityId,
    held: Held,
    item_name: String,
    participants: Vec<(EntityId, String)>,
    now: u64,
) -> u32 {
    loot.next_roll_id = loot.next_roll_id.saturating_add(1).max(1);
    let roll_id = loot.next_roll_id;
    let participants = participants
        .into_iter()
        .map(|(id, name)| RollParticipant {
            id,
            name,
            choice: None,
            roll: 0,
        })
        .collect();
    loot.active_rolls.push(ActiveLootRoll {
        roll_id,
        corpse,
        held,
        item_name,
        started_at: now,
        expires_at: now.saturating_add(LOOT_ROLL_TIMEOUT_MS),
        participants,
    });
    roll_id
}

/// Resolves a completed or timed-out `ActiveLootRoll`: `Need` beats `Greed`,
/// `Greed` beats `Pass`, and the highest `1..=100` roll wins within a tier.
pub(crate) fn resolve_loot_roll(roll: &ActiveLootRoll) -> LootRollOutcome {
    let best = roll
        .participants
        .iter()
        .filter_map(|p| {
            let choice = p.choice.unwrap_or(RollChoice::Pass);
            (choice != RollChoice::Pass).then_some((choice, p.roll, p))
        })
        .max_by(|(c1, r1, p1), (c2, r2, p2)| {
            c1.cmp(c2)
                .then_with(|| r1.cmp(r2))
                .then_with(|| p2.id.0.cmp(&p1.id.0))
        })
        .map(|(choice, r, p)| (p.id, p.name.clone(), choice, r));
    LootRollOutcome {
        roll_id: roll.roll_id,
        corpse: roll.corpse,
        held: roll.held.clone(),
        winner: best,
    }
}

/// Records `choice` for `participant` on `roll_id`. When all participants
/// have responded, resolves the roll and returns `Some(outcome)`.
pub(crate) fn submit_loot_roll(
    loot: &mut CorpseLoot,
    roll_id: u32,
    participant: EntityId,
    choice: RollChoice,
) -> Option<LootRollOutcome> {
    let idx = loot.active_rolls.iter().position(|r| r.roll_id == roll_id)?;
    let seed = if loot.seed == 0 { 1 } else { loot.seed };
    let mut rng = Rng::new(seed ^ u64::from(roll_id).wrapping_mul(0x9e37_79b9) ^ u64::from(participant.0));
    let rolled = if choice == RollChoice::Pass {
        0
    } else {
        ((rng.unit() * 100.0) as u8).min(99) + 1
    };
    loot.seed = seed.wrapping_add(u64::from(roll_id) ^ u64::from(participant.0)) | 1;
    let roll = &mut loot.active_rolls[idx];
    if let Some(p) = roll.participants.iter_mut().find(|p| p.id == participant) {
        p.choice = Some(choice);
        p.roll = rolled;
    }
    if roll.participants.iter().all(|p| p.choice.is_some()) {
        let finished = loot.active_rolls.remove(idx);
        let outcome = resolve_loot_roll(&finished);
        loot.pending_roll_outcomes.push(outcome.clone());
        return Some(outcome);
    }
    None
}

/// Auto-passes any timed-out group loot rolls and returns their outcomes.
pub(crate) fn expire_loot_rolls(loot: &mut CorpseLoot, now: u64) -> Vec<LootRollOutcome> {
    let mut outcomes = Vec::new();
    let mut i = 0;
    while i < loot.active_rolls.len() {
        if now >= loot.active_rolls[i].expires_at {
            let finished = loot.active_rolls.remove(i);
            let outcome = resolve_loot_roll(&finished);
            loot.pending_roll_outcomes.push(outcome.clone());
            outcomes.push(outcome);
        } else {
            i += 1;
        }
    }
    outcomes
}

/// Assigns an item directly to `recipient` in Master Looter mode, removing it
/// from `corpse` and settling the corpse when emptied.
#[allow(clippy::too_many_arguments)]
pub(crate) fn award_master_loot(
    g: &mut Game,
    missions: &Missions,
    loot: &mut CorpseLoot,
    corpse: EntityId,
    held: &Held,
    item_name: &str,
    recipient: EntityId,
    recipient_name: &str,
) -> bool {
    if loot.loot_mode != LootMode::MasterLooter {
        return false;
    }
    if !take(g, missions, loot, corpse, held, item_name) {
        return false;
    }
    let line = format!("master loot: {recipient_name} (#{}) receives {item_name}", recipient.0);
    info!("{line}");
    g.log.push(line);
    true
}

/// Aggregates all held items (tagged with their source corpse) and total
/// credits across `area_loot_targets`.
pub(crate) fn collect_area_loot(
    g: &Game,
    loot: &CorpseLoot,
    primary: EntityId,
    radius_m: f32,
) -> (Vec<EntityId>, Vec<(EntityId, Held)>, u32) {
    let targets = area_loot_targets(g, loot, primary, radius_m);
    let mut items = Vec::new();
    let mut total_credits = 0u32;
    for &id in &targets {
        total_credits = total_credits.saturating_add(loot.credits.get(&id).copied().unwrap_or(0));
        if let Some(held) = loot.corpses.get(&id) {
            items.extend(held.iter().cloned().map(|h| (id, h)));
        }
    }
    (targets, items, total_credits)
}

/// Without SWTOR's HUD there is no loot window: a right-click on a corpse
/// takes everything it holds (including nearby corpses via Area Loot).
fn take_without_hud(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    mut loot: ResMut<CorpseLoot>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    #[cfg(feature = "flash_hud")]
    mut inventory: Option<ResMut<crate::flash::inventory_ui::PlayerInventory>>,
    #[cfg(feature = "flash_hud")]
    mut taxis: Option<ResMut<crate::taxi::Taxis>>,
) {
    if game.flash_hud {
        return;
    }
    let Some(corpse) = game.loot_request.take() else {
        return;
    };
    let Some(missions) = index.loaded() else {
        return;
    };
    let targets = area_loot_targets(&game, &loot, corpse, AREA_LOOT_RADIUS_M);
    let mut credits = 0u32;
    for &target in &targets {
        credits = credits.saturating_add(take_credits(&mut game, &mut loot, target));
    }
    #[cfg(feature = "flash_hud")]
    if let Some(t) = taxis.as_deref_mut() {
        t.set_credits(t.credits() + i64::from(credits));
    }
    #[cfg(not(feature = "flash_hud"))]
    let _ = credits;
    for target in targets {
        let held = loot.corpses.get(&target).cloned().unwrap_or_default();
        for h in held {
            let name = match (&h, install.as_deref(), catalog.as_deref()) {
                (Held::Mission(d), Some(i), Some(c)) => item_info(&i.0, &c.0, d.item).name,
                #[cfg(feature = "flash_hud")]
                (Held::Item(r), Some(i), Some(c)) => {
                    let Some(bag) = inventory.as_deref_mut() else {
                        continue;
                    };
                    if !put_in_bag(bag, &i.0, &c.0, r) {
                        continue;
                    }
                    r.clone()
                }
                #[cfg(not(feature = "flash_hud"))]
                (Held::Item(r), _, _) => r.clone(),
                (h, _, _) => format!("{h:?}"),
            };
            take(&mut game, missions, &mut loot, target, &h, &name);
        }
        settle(&mut game, &mut loot, target);
    }
}

/// Puts the loot effect on each body holding loot, and takes it off once
/// the body is emptied (or comes back).
fn sparkle(
    mut commands: Commands,
    mut loot: ResMut<CorpseLoot>,
    install: Option<Res<viewer::SharedInstall>>,
    mut specs: Local<HashMap<&'static str, Option<swtor_world::fx::ResolvedFx>>>,
) {
    let loot = &mut *loot;
    let mut want: Vec<(EntityId, &'static str)> = Vec::new();
    let held: HashSet<EntityId> = loot
        .corpses
        .keys()
        .chain(loot.credits.keys())
        .copied()
        .collect();
    for id in held {
        let fx = effect_for(
            loot.tables.as_ref(),
            loot.corpses.get(&id).map_or(&[][..], Vec::as_slice),
        );
        if loot.sparkles.get(&id).is_none_or(|(_, worn)| *worn != fx) {
            want.push((id, fx));
        }
    }
    let gone: Vec<EntityId> = loot
        .sparkles
        .keys()
        .copied()
        .filter(|id| !holds_anything(loot, *id) || want.iter().any(|(w, _)| w == id))
        .collect();
    for id in gone {
        if let Some((effect, _)) = loot.sparkles.remove(&id) {
            viewer_bodies::fx::stop_world_fx(&mut commands, effect);
        }
    }
    if want.is_empty() {
        return;
    }
    let Some(install) = install else {
        return;
    };
    for (id, fx) in want {
        let resolved = specs.entry(fx).or_insert_with(|| {
            let spec = swtor_world::fx::resolve(&install.0, fx, false);
            if spec.is_none() {
                warn!("loot: effect {fx} not found");
            }
            spec
        });
        let Some(resolved) = resolved.as_ref() else {
            continue;
        };
        // Corpse effects attach to the unit's `bip01`; chest effects spawn at
        // the chest's world position.
        let effect = if let Some(pos) = loot.chest_positions.get(&id).copied() {
            viewer_bodies::fx::spawn_world_fx(&mut commands, resolved.clone(), pos)
        } else {
            viewer_bodies::fx::spawn_actor_fx_at(&mut commands, resolved.clone(), id, id)
        };
        loot.sparkles.insert(id, (effect, fx));
    }
}

/// The loot effect a body wears for what it holds: a mission item's beam
/// over the rest, then by the best gear's quality.
pub(crate) fn effect_for(tables: Option<&LootTables>, held: &[Held]) -> &'static str {
    if held.iter().any(|h| matches!(h, Held::Mission(_))) {
        return MISSION_LOOT_FX;
    }
    let best = held
        .iter()
        .filter_map(|h| match h {
            Held::Item(r) => tables?.rarity_of(r),
            Held::Mission(_) => None,
        })
        .max();
    match best {
        Some(Rarity::Prototype) => RARE_LOOT_FX,
        Some(Rarity::Premium) => PREMIUM_LOOT_FX,
        _ => COMMON_LOOT_FX,
    }
}

type CharMaterials<'a> = (
    Option<&'a MeshMaterial3d<viewer::skin::SkinMaterial>>,
    Option<&'a MeshMaterial3d<viewer::hair::HairMaterial>>,
    Option<&'a MeshMaterial3d<viewer::eye::EyeMaterial>>,
    Option<&'a MeshMaterial3d<viewer::garment::GarmentMaterial>>,
    Option<&'a MeshMaterial3d<viewer::garment_scrolling::GarmentScrollingMaterial>>,
    Option<&'a MeshMaterial3d<viewer::creature::CreatureMaterial>>,
    Option<&'a MeshMaterial3d<viewer::uber_hueable::UberHueableMaterial>>,
    Option<&'a MeshMaterial3d<viewer::atlas_char::AtlasCharMaterial>>,
);

/// Gives `entity` its own copy of the material it wears.
fn own_copy<M: Material + Clone>(
    commands: &mut Commands,
    entity: Entity,
    worn: Option<&MeshMaterial3d<M>>,
    assets: &mut Assets<M>,
) {
    if let Some(worn) = worn
        && let Some(copy) = assets.get(&worn.0).cloned()
    {
        commands
            .entity(entity)
            .insert(MeshMaterial3d(assets.add(copy)));
    }
}

/// How far an emptied corpse has dissolved (0 whole, 1 gone).
pub(crate) fn fade_at(emptied: u64, now: u64) -> f32 {
    (now.saturating_sub(emptied) as f32 / crate::CORPSE_LOOTED_FADE_MS as f32).clamp(0.0, 1.0)
}

/// Dissolves each emptied corpse over [`crate::CORPSE_LOOTED_FADE_MS`]. The
/// first frame copies its materials (bodies of one kind share them), the
/// next starts the dissolve; a body that comes back is whole again.
#[allow(clippy::type_complexity)]
fn fade(
    mut commands: Commands,
    game: Res<Game>,
    mut loot: ResMut<CorpseLoot>,
    bodies: Query<
        (
            Entity,
            &Body,
            Option<&viewer::atlas_char::CharacterDissolve>,
        ),
        With<SkinnedBody>,
    >,
    children: Query<&Children>,
    worn: Query<CharMaterials>,
    mut assets: (
        ResMut<Assets<viewer::skin::SkinMaterial>>,
        ResMut<Assets<viewer::hair::HairMaterial>>,
        ResMut<Assets<viewer::eye::EyeMaterial>>,
        ResMut<Assets<viewer::garment::GarmentMaterial>>,
        ResMut<Assets<viewer::garment_scrolling::GarmentScrollingMaterial>>,
        ResMut<Assets<viewer::creature::CreatureMaterial>>,
        ResMut<Assets<viewer::uber_hueable::UberHueableMaterial>>,
        ResMut<Assets<viewer::atlas_char::AtlasCharMaterial>>,
    ),
) {
    for (root, body, dissolve) in &bodies {
        let emptied = game.corpse_loot.get(&body.0).copied().flatten();
        let Some(emptied) = emptied.filter(|_| game.world.unit(body.0).is_some_and(|u| !u.alive()))
        else {
            // Whole again (revived), if it was dissolving.
            if dissolve.is_some_and(|d| d.fade > 0.0) {
                commands
                    .entity(root)
                    .insert(viewer::atlas_char::CharacterDissolve { fade: 0.0 });
            }
            continue;
        };
        if loot.fading.insert(root) {
            for e in std::iter::once(root).chain(children.iter_descendants(root)) {
                let Ok((skin, hair, eye, gar, gs, creature, uh, atlas)) = worn.get(e) else {
                    continue;
                };
                own_copy(&mut commands, e, skin, &mut assets.0);
                own_copy(&mut commands, e, hair, &mut assets.1);
                own_copy(&mut commands, e, eye, &mut assets.2);
                own_copy(&mut commands, e, gar, &mut assets.3);
                own_copy(&mut commands, e, gs, &mut assets.4);
                own_copy(&mut commands, e, creature, &mut assets.5);
                own_copy(&mut commands, e, uh, &mut assets.6);
                own_copy(&mut commands, e, atlas, &mut assets.7);
            }
            continue;
        }
        let fade = fade_at(emptied, game.world.now);
        if dissolve.is_none_or(|d| (d.fade - fade).abs() > 0.001) {
            commands
                .entity(root)
                .insert(viewer::atlas_char::CharacterDissolve { fade });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_emptied_corpse_dissolves_over_the_looted_fade() {
        assert_eq!(fade_at(10_000, 10_000), 0.0);
        assert!((fade_at(10_000, 11_000) - 0.5).abs() < 1e-6);
        assert_eq!(fade_at(10_000, 10_000 + crate::CORPSE_LOOTED_FADE_MS), 1.0);
        assert_eq!(fade_at(10_000, 5_000), 0.0, "a clock behind the emptying");
    }

    #[test]
    fn junk_stacks_onto_its_own_record_up_to_its_most() {
        let pelt = "itm.loot.global.junk.beast.level_002";
        let mut inv = crate::flash::inventory_ui::PlayerInventory::default();
        let item = flash_hud::panels::ItemEntry {
            name: "Pelt".into(),
            stack_count: 1,
            ..Default::default()
        };
        let slot = inv.put_in_bag(item, Some(pelt)).unwrap();
        assert!(stack_onto(&mut inv, pelt, 2));
        assert_eq!(inv.find_bag(slot).unwrap().stack_count, 2);
        assert!(!stack_onto(&mut inv, pelt, 2), "a full stack");
        assert!(!stack_onto(&mut inv, "itm.other", 40), "another record");
        assert!(!stack_onto(&mut inv, pelt, 1), "gear does not stack");
    }

    #[test]
    fn strings_fill_their_first_token_and_drop_the_count() {
        assert_eq!(
            fill_tokens("Received: [<<1>>] <<2[//x%d]>>", "Tattered Pelt"),
            "Received: [Tattered Pelt]"
        );
        assert_eq!(
            fill_tokens("Do you want to destroy <<1>>?", "Bone Key"),
            "Do you want to destroy Bone Key?"
        );
    }

    #[test]
    fn a_body_wears_the_effect_of_the_best_it_holds() {
        let tables = LootTables::from_names([
            "itm.eq.random.chest.light.premium.level_004",
            "itm.eq.random.chest.light.prototype.level_004",
        ]);
        let item = |r: &str| Held::Item(r.to_string());
        let junk = item("itm.loot.global.junk.beast.level_004");
        assert_eq!(effect_for(Some(&tables), &[]), COMMON_LOOT_FX);
        assert_eq!(effect_for(Some(&tables), &[junk.clone()]), COMMON_LOOT_FX);
        let green = item("itm.eq.random.chest.light.premium.level_004");
        assert_eq!(
            effect_for(Some(&tables), &[junk.clone(), green.clone()]),
            PREMIUM_LOOT_FX
        );
        let blue = item("itm.eq.random.chest.light.prototype.level_004");
        assert_eq!(
            effect_for(Some(&tables), &[green, blue.clone()]),
            RARE_LOOT_FX
        );
        let key = Held::Mission(Drop {
            mission: 0,
            item: 1,
        });
        assert_eq!(effect_for(Some(&tables), &[blue, key]), MISSION_LOOT_FX);
    }

    #[test]
    fn the_quest_slot_is_the_game_s_container_slot_number() {
        // conSlotInventory is 1, conSlotLoot 31, conSlotQuest 51.
        assert_eq!(CON_SLOT_QUEST, 51);
    }

    #[test]
    fn loot_chest_rolls_once_marks_consumed_and_prevents_duplicate_looting() {
        let tables = LootTables::from_names([
            "itm.eq.random.chest.light.premium.level_004",
            "itm.eq.random.chest.light.prototype.level_004",
            "itm.loot.global.junk.npchumanoid.level_004",
        ]);
        let mut g = crate::new_game(false);
        g.player_level = 4;
        g.interactables.push(play::interact::Interactable {
            id: 1_000_005,
            name: "Security Chest".into(),
            record: "plc.esseles.security_chest".into(),
            kind: play::interact::InteractableKind::LootChest,
            position: [4.0, 0.0, -2.0],
            reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
            channel_ms: 0,
            restricted: false,
            closed: false,
            collider_index: None,
            destroys: false,
            use_ability: None,
        });

        let missions = Missions::from_list(vec![]);
        let player = PlayerGear::of_class("jedi_knight");
        let mut loot = CorpseLoot::default();
        roll_chest_drops(&g, &missions, &mut loot, &tables, &player);

        let cid = chest_entity_id(1_000_005);
        assert!(holds_anything(&loot, cid));
        assert_eq!(loot.chests.get(&cid), Some(&1_000_005));
        assert_eq!(loot.chest_positions.get(&cid), Some(&Vec3::new(4.0, 0.0, -2.0)));

        let initial_credits = *loot.credits.get(&cid).unwrap_or(&0);
        let initial_items = loot.corpses.get(&cid).cloned().unwrap_or_default();
        assert!(initial_credits > 0);
        assert!(!initial_items.is_empty());

        // Rolling again does not duplicate or re-roll chest contents.
        roll_chest_drops(&g, &missions, &mut loot, &tables, &player);
        assert_eq!(loot.credits.get(&cid).copied().unwrap_or(0), initial_credits);
        assert_eq!(loot.corpses.get(&cid).cloned().unwrap_or_default(), initial_items);

        // Taking credits and all items consumes and restricts the chest.
        assert_eq!(take_credits(&mut g, &mut loot, cid), initial_credits);
        assert_eq!(take_credits(&mut g, &mut loot, cid), 0);
        for held in &initial_items {
            assert!(take(&mut g, &missions, &mut loot, cid, held, "Item"));
        }
        assert!(!holds_anything(&loot, cid));
        assert!(loot.consumed_chests.contains(&1_000_005));
        assert!(g.interactables[0].restricted);

        // Even if restricted is cleared manually, consumed_chests blocks re-rolling.
        g.interactables[0].restricted = false;
        roll_chest_drops(&g, &missions, &mut loot, &tables, &player);
        assert!(!holds_anything(&loot, cid));
    }

    #[test]
    fn abandoned_corpse_despawns_on_timer() {
        let mut g = crate::new_game(false);
        let corpse = EntityId(42);
        g.foe_died_at.insert(corpse, 10_000);
        g.corpse_loot.insert(corpse, None);
        g.world.now = 10_000 + crate::CORPSE_ABANDONED_MS - 1;

        let mut loot = CorpseLoot::default();
        loot.credits.insert(corpse, 25);
        loot.corpses.insert(
            corpse,
            vec![Held::Item("itm.loot.global.junk.beast.level_002".into())],
        );

        expire_abandoned_corpses(&mut g, &mut loot);
        assert!(holds_anything(&loot, corpse));
        assert_eq!(g.corpse_loot.get(&corpse), Some(&None));

        g.world.now = 10_000 + crate::CORPSE_ABANDONED_MS;
        expire_abandoned_corpses(&mut g, &mut loot);
        assert!(!holds_anything(&loot, corpse));
        assert!(!g.corpse_loot.contains_key(&corpse));
    }

    #[test]
    fn area_loot_aggregates_nearby_corpses_and_skips_distant_or_chests() {
        let mut g = crate::new_game(false);
        let mk_unit = |id: u32, x_cm: i32| {
            let mut u = sim::Unit::new(EntityId(id), 100, [x_cm, 0, 0], true);
            u.hp = 0;
            u
        };
        let primary = EntityId(1_010);
        let near = EntityId(1_011);
        let far = EntityId(1_012);
        g.world.units.push(mk_unit(1_010, 0));
        g.world.units.push(mk_unit(1_011, 1_000)); // 10 m away
        g.world.units.push(mk_unit(1_012, 3_500)); // 35 m away > 20 m

        let mut loot = CorpseLoot::default();
        loot.credits.insert(primary, 10);
        loot.credits.insert(near, 15);
        loot.credits.insert(far, 99);
        loot.corpses.insert(primary, vec![Held::Item("itm.a".into())]);
        loot.corpses.insert(near, vec![Held::Item("itm.b".into())]);
        loot.corpses.insert(far, vec![Held::Item("itm.c".into())]);

        let (targets, items, total_credits) =
            collect_area_loot(&g, &loot, primary, AREA_LOOT_RADIUS_M);
        assert_eq!(targets, vec![primary, near]);
        assert_eq!(total_credits, 25);
        assert_eq!(
            items,
            vec![
                (primary, Held::Item("itm.a".into())),
                (near, Held::Item("itm.b".into())),
            ]
        );
    }

    #[test]
    fn group_loot_roll_need_beats_greed_and_pass_and_master_looter_awards() {
        let tables = LootTables::from_names([
            "itm.eq.random.chest.light.prototype.level_004",
            "itm.loot.global.junk.npchumanoid.level_004",
        ]);
        let mut loot = CorpseLoot {
            tables: Some(tables),
            loot_mode: LootMode::FreeForAll,
            roll_threshold: RollThreshold::Premium,
            seed: 42,
            ..Default::default()
        };
        let blue = Held::Item("itm.eq.random.chest.light.prototype.level_004".into());
        let junk = Held::Item("itm.loot.global.junk.npchumanoid.level_004".into());
        assert!(requires_group_roll(&loot, 2, &blue));
        assert!(!requires_group_roll(&loot, 1, &blue));
        assert!(!requires_group_roll(&loot, 2, &junk));

        let roll_id = start_loot_roll(
            &mut loot,
            EntityId(50),
            blue.clone(),
            "Prototype Chest".into(),
            vec![
                (EntityId(1), "Player".into()),
                (EntityId(2), "Ally".into()),
                (EntityId(3), "Companion".into()),
            ],
            1_000,
        );
        assert!(submit_loot_roll(&mut loot, roll_id, EntityId(1), RollChoice::Greed).is_none());
        assert!(submit_loot_roll(&mut loot, roll_id, EntityId(2), RollChoice::Pass).is_none());
        let outcome = submit_loot_roll(&mut loot, roll_id, EntityId(3), RollChoice::Need)
            .expect("final participant resolves roll");
        let winner = outcome.winner.expect("Need wins over Greed and Pass");
        assert_eq!(winner.0, EntityId(3));
        assert_eq!(winner.2, RollChoice::Need);

        // Timeout auto-passes remaining participants.
        let timed_id = start_loot_roll(
            &mut loot,
            EntityId(51),
            blue.clone(),
            "Prototype Chest".into(),
            vec![(EntityId(1), "Player".into()), (EntityId(2), "Ally".into())],
            2_000,
        );
        assert!(expire_loot_rolls(&mut loot, 2_000 + LOOT_ROLL_TIMEOUT_MS - 1).is_empty());
        let expired = expire_loot_rolls(&mut loot, 2_000 + LOOT_ROLL_TIMEOUT_MS);
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].roll_id, timed_id);
        assert!(expired[0].winner.is_none());

        // Master Looter mode suppresses group roll and assigns directly.
        loot.loot_mode = LootMode::MasterLooter;
        assert!(!requires_group_roll(&loot, 4, &blue));
        let mut g = crate::new_game(false);
        let missions = Missions::from_list(vec![]);
        let corpse = EntityId(60);
        g.corpse_loot.insert(corpse, None);
        loot.corpses.insert(corpse, vec![blue.clone()]);
        assert!(award_master_loot(
            &mut g,
            &missions,
            &mut loot,
            corpse,
            &blue,
            "Prototype Chest",
            EntityId(2),
            "Ally"
        ));
        assert!(!holds_anything(&loot, corpse));
    }
}
