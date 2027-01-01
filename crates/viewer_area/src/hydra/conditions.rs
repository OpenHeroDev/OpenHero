//! Full Hydra condition evaluation (all 26+ named conditions, `Passes Conditional`,
//! counter/variable comparisons, three-valued logic, and weighted group selection).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use bevy::prelude::*;
use swtor_combat_data::conditions::{self as records, Fact, Place, PlayerContext, Role};
use swtor_story::hydra::{self, Condition, Group, Script};

use super::actors::{
    self, PhaseDifficulty, is_player_actor, resolve_actor_with_key, target_matches,
};
use super::queues::ActorContext;
use crate::Game;

/// Per-area local integer script variables (`=`, `+=`, `-=`, `+`, `-`).
static SCRIPT_VARS: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
/// Per-area local string script variables (type-21 `VARIABLE_STRING`).
static SCRIPT_STR_VARS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
/// Per-session Hydra counters (`Set Counter`, `Add Counter`, `Is Counter ==`).
static COUNTERS: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
/// Fast xorshift64 RNG state for `hydConditionWeight` draws.
/// Zero until the first draw, which seeds it from the clock.
static WEIGHT_RNG: AtomicU64 = AtomicU64::new(0);

pub fn script_vars() -> &'static Mutex<HashMap<String, i64>> {
    SCRIPT_VARS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn script_str_vars() -> &'static Mutex<HashMap<String, String>> {
    SCRIPT_STR_VARS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn counters() -> &'static Mutex<HashMap<String, i64>> {
    COUNTERS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn clear_condition_vars() {
    if let Ok(mut v) = script_vars().lock() {
        v.clear();
    }
    if let Ok(mut s) = script_str_vars().lock() {
        s.clear();
    }
    if let Ok(mut c) = counters().lock() {
        c.clear();
    }
}

/// What scripts have written down in their variables and counters, and the
/// statuses they gave contacts.
#[derive(Debug, Clone, Default)]
pub struct KeptVariables {
    numbers: HashMap<String, i64>,
    texts: HashMap<String, String>,
    counters: HashMap<String, i64>,
    contacts: Option<(String, HashMap<u64, i64>)>,
}

impl KeptVariables {
    /// Copies them as they are now.
    pub fn now() -> Self {
        Self {
            numbers: script_vars().lock().map(|v| v.clone()).unwrap_or_default(),
            texts: script_str_vars()
                .lock()
                .map(|v| v.clone())
                .unwrap_or_default(),
            counters: counters().lock().map(|v| v.clone()).unwrap_or_default(),
            contacts: CONTACT_STATUSES
                .lock()
                .map(|v| v.clone())
                .unwrap_or_default(),
        }
    }

    /// Puts them back as they were.
    pub fn put_back(self) {
        if let Ok(mut v) = script_vars().lock() {
            *v = self.numbers;
        }
        if let Ok(mut v) = script_str_vars().lock() {
            *v = self.texts;
        }
        if let Ok(mut v) = counters().lock() {
            *v = self.counters;
        }
        if let Ok(mut v) = CONTACT_STATUSES.lock() {
            *v = self.contacts;
        }
    }
}

pub fn set_counter(name: &str, value: i64) {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    if let Ok(mut c) = counters().lock() {
        c.insert(key, value);
    }
}

pub fn add_counter(name: &str, delta: i64) -> i64 {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty() {
        return 0;
    }
    if let Ok(mut c) = counters().lock() {
        let entry = c.entry(key).or_insert(0);
        *entry += delta;
        return *entry;
    }
    0
}

pub fn get_counter(name: &str) -> i64 {
    let key = name.trim().to_ascii_lowercase();
    counters()
        .lock()
        .ok()
        .and_then(|c| c.get(&key).copied())
        .unwrap_or(0)
}

pub fn set_script_str_var(name: &str, value: &str) {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    if let Ok(mut s) = script_str_vars().lock() {
        s.insert(key, value.trim().to_string());
    }
}

pub fn get_script_str_var(name: &str) -> Option<String> {
    let key = name.trim().to_ascii_lowercase();
    script_str_vars()
        .lock()
        .ok()
        .and_then(|s| s.get(&key).cloned())
}

/// A start for the weighted draws that differs from one launch to the next.
/// From a fixed one the first three draws were always 0.86, 0.39 and 0.48,
/// so the first ambient talks of every session stayed silent.
fn clock_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    // Spreads the few bits that differ over the whole number (splitmix64).
    let mut z = nanos.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)).max(1)
}

/// A pseudo-random number in `[0.0, 1.0)` for a weighted draw. For tests of
/// one outcome, `OPENHERO_SCRIPT_ROLL=<number>` makes every draw that number.
pub fn next_weight_unit() -> f32 {
    static FIXED: OnceLock<Option<f32>> = OnceLock::new();
    if let Some(roll) = *FIXED.get_or_init(|| {
        std::env::var("OPENHERO_SCRIPT_ROLL")
            .ok()
            .and_then(|roll| roll.parse().ok())
    }) {
        return roll;
    }
    let mut x = WEIGHT_RNG.load(Ordering::Relaxed);
    if x == 0 {
        x = clock_seed();
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    WEIGHT_RNG.store(x, Ordering::Relaxed);
    ((x >> 40) as f32) / ((1u32 << 24) as f32)
}

#[cfg(test)]
pub fn seed_weight_rng(seed: u64) {
    WEIGHT_RNG.store(if seed == 0 { 1 } else { seed }, Ordering::Relaxed);
}

/// Snapshot of player, actor, and area state used to evaluate Hydra conditions.
#[derive(Clone, Default)]
pub struct EvalContext {
    pub log: sim::quests::Log,
    pub republic: Option<bool>,
    pub class: Option<String>,
    pub gender: Option<String>,
    pub level: u8,
    pub area_id: String,
    pub area_name: String,
    pub in_combat: bool,
    pub in_conversation: bool,
    pub grouped: bool,
    pub active_companion: Option<String>,
    pub abilities: Vec<String>,
    /// The abilities of the player's kit, as the simulation names them: the
    /// name of each one's record, hashed by [`play::rotation::ability`]. The
    /// kit's list leaves out talents, mounts and what a script lent the player.
    pub ability_ids: Vec<u64>,
    pub active_effects: Vec<String>,
    /// The effects on the player, as the simulation names them: the name of
    /// each one's record and of its ability, hashed by
    /// [`play::rotation::ability`].
    pub active_effect_ids: Vec<u64>,
    /// The tags those effects carry.
    pub active_effect_tags: Vec<i64>,
    /// The combat style and the discipline, by their install names.
    pub advanced: Option<String>,
    pub discipline: Option<String>,
    /// Whether the area holds the player under their own level.
    pub level_lowered: Option<bool>,
    pub walking: Option<bool>,
    pub resting: Option<bool>,
    pub inventory_items: Vec<String>,
    pub equipped_items: Vec<String>,
    /// How many the player has of an item, by its record name, where OpenHero
    /// knows it. Those are mission items and currencies.
    pub item_counts: HashMap<String, i64>,
    pub actor_ctx: ActorContext,
    /// `(record, name, is_active)` for area NPCs and interactables.
    pub active_entities: Vec<(String, String, bool)>,
    /// Encounter/spawner FQN (lowercase) -> count of currently living members.
    pub encounter_alive: HashMap<String, usize>,
    /// Encounter/spawner FQN (lowercase) -> total spawned members (used as max-alive proxy).
    pub encounter_total: HashMap<String, usize>,
    /// Hostile actor records/names (lowercase) for `Is Not Enemy`.
    pub hostile_actors: HashSet<String>,
    /// Optional install and catalog for `Passes Conditional` (`cnd.*` lookup).
    pub install: Option<Arc<tor_vfs::Install>>,
    pub catalog: Option<Arc<swtor_world::catalog::PrototypeCatalog>>,
    /// Active dynamic world-event tags from `PhaseState::active_world_events`.
    pub active_world_events: HashSet<String>,
    /// How much the player has of each currency, by its number. `None` while
    /// the amounts are not read.
    pub currencies: Option<HashMap<i64, i64>>,
    /// Which of the effects, items and events above were looked up. A `cnd.*`
    /// record that asks about one that was not is unknown.
    pub looked_up: Vec<Fact>,
}

/// What scripts ask about that [`Game`] does not hold: the area, the game's
/// records, the world events that run and the items the player has.
#[derive(Clone, Default)]
struct Surroundings {
    area_id: String,
    area_name: String,
    install: Option<Arc<tor_vfs::Install>>,
    catalog: Option<Arc<swtor_world::catalog::PrototypeCatalog>>,
    /// `None` when the phases are not set up.
    world_events: Option<HashSet<String>>,
    equipped: Vec<String>,
    carried: Vec<String>,
    /// The mission items the player holds, and how many of each.
    mission_items: Vec<(String, i64)>,
}

/// The surroundings [`remember_surroundings`] read last.
static SURROUNDINGS: Mutex<Option<Surroundings>> = Mutex::new(None);

impl Surroundings {
    fn read(world: &World) -> Self {
        let (area_id, area_name) = world
            .get_resource::<viewer::AreaPlay>()
            .map(|a| (a.id.clone(), a.area.name.to_string()))
            .unwrap_or_default();
        let (equipped, carried) = (openhero_state::hooks().inventory_items)(world);
        Self {
            area_id,
            area_name,
            install: world
                .get_resource::<viewer::SharedInstall>()
                .map(|i| i.0.clone()),
            catalog: world
                .get_resource::<viewer::SharedCatalog>()
                .map(|c| c.0.clone()),
            world_events: world
                .get_resource::<openhero_state::phases::PhaseState>()
                .map(|ps| ps.0.active_world_events.clone()),
            equipped,
            carried,
            mission_items: super::script_items::held_mission_items(world),
        }
    }
}

/// Keeps what [`EvalContext::in_play`] needs from the `World`.
/// [`crate::hydra_runner::run`] calls it every frame.
pub fn remember_surroundings(world: &World) {
    let read = Surroundings::read(world);
    if let Ok(mut kept) = SURROUNDINGS.lock() {
        *kept = Some(read);
    }
}

impl EvalContext {
    /// Builds a lightweight [`EvalContext`] when only the quest log and faction
    /// are available (used by legacy `select_group` / `test_for_player` callers).
    pub fn minimal(log: &sim::quests::Log, republic: Option<bool>) -> Self {
        let class = viewer::run_env::var("OPENHERO_CLASS").ok();
        let gender = infer_player_gender();
        Self {
            log: log.clone(),
            republic,
            class,
            gender,
            level: 1,
            ..Default::default()
        }
    }

    /// Builds a full [`EvalContext`] from borrowed game, area, archive, and
    /// [`openhero_state::phases::PhaseState`] handles (usable from systems and
    /// object scripts that do not hold `&World`).
    pub fn from_game(
        game: Option<&Game>,
        area_id: &str,
        area_name: &str,
        install: Option<Arc<tor_vfs::Install>>,
        catalog: Option<Arc<swtor_world::catalog::PrototypeCatalog>>,
        phase_state: Option<&openhero_state::phases::PhaseState>,
        actor_ctx: ActorContext,
    ) -> Self {
        let mut ctx = Self {
            republic: crate::elevators::player_is_republic(),
            class: viewer::run_env::var("OPENHERO_CLASS").ok(),
            gender: infer_player_gender(),
            area_id: area_id.to_string(),
            area_name: area_name.to_string(),
            install,
            catalog,
            actor_ctx,
            ..Default::default()
        };
        // A currency is not kept in the bag, but scripts ask for it as an item.
        if let Some(held) = swtor_story::currencies::spendable() {
            ctx.inventory_items.extend(
                held.iter()
                    .filter(|c| c.amount > 0)
                    .map(|c| c.record.clone()),
            );
            ctx.item_counts
                .extend(held.iter().map(|c| (c.record.clone(), c.amount)));
            ctx.currencies = Some(
                held.into_iter()
                    .map(|c| (i64::from(c.id), c.amount))
                    .collect(),
            );
        }
        if let Some(ps) = phase_state {
            ctx.active_world_events = ps.0.active_world_events.clone();
            ctx.looked_up.push(Fact::Events);
        }
        if let Some(game) = game {
            ctx.log = game.world.quests.clone();
            ctx.active_companion = game
                .world
                .companions()
                .summoned_id()
                .map(|id| format!("{id:016x}"));
            ctx.level = game.player_level.max(1);
            ctx.in_conversation = game.talk.is_some();
            if let Some(player) = game.world.unit(sim::demo::PLAYER) {
                ctx.in_combat = player.in_combat;
            }
            (ctx.active_effect_ids, ctx.active_effect_tags) = player_effects(game);
            ctx.looked_up.push(Fact::Effects);
            ctx.ability_ids = game.known.iter().map(|id| id.0).collect();
            ctx.advanced = Some(game.menu.gameplay.advanced_key().to_string());
            ctx.discipline = Some(game.menu.gameplay.discipline_key().to_string());
            // The combat level is 0 until the kit is first set.
            ctx.level_lowered =
                (game.stats_level > 0).then_some(game.stats_level < game.player_level);
            ctx.walking = Some(game.walking);
            ctx.resting = Some(game.player_is_resting);
            for npc in &game.npcs {
                ctx.active_entities
                    .push((npc.record.clone(), npc.name.clone(), !npc.phased_out));
                if let Some(&(hostile, _)) = game.npc_attitudes.get(&npc.record)
                    && hostile
                {
                    ctx.hostile_actors.insert(npc.record.to_ascii_lowercase());
                    ctx.hostile_actors.insert(npc.name.to_ascii_lowercase());
                }
            }
            for item in &game.interactables {
                ctx.active_entities.push((
                    item.record.clone(),
                    item.name.clone(),
                    !item.restricted,
                ));
            }
            for (&id, (spawner, enc)) in &game.foe_spawners {
                let alive = game.world.unit(id).is_some_and(|u| u.alive());
                let rec = game.foe_records.get(&id).cloned().unwrap_or_default();
                ctx.active_entities
                    .push((spawner.clone(), rec.clone(), alive));
                if alive {
                    *ctx.encounter_alive
                        .entry(spawner.to_ascii_lowercase())
                        .or_insert(0) += 1;
                }
                *ctx.encounter_total
                    .entry(spawner.to_ascii_lowercase())
                    .or_insert(0) += 1;
                if let Some(enc_fqn) = enc {
                    if alive {
                        *ctx.encounter_alive
                            .entry(enc_fqn.to_ascii_lowercase())
                            .or_insert(0) += 1;
                    }
                    *ctx.encounter_total
                        .entry(enc_fqn.to_ascii_lowercase())
                        .or_insert(0) += 1;
                }
                if game.world.unit(id).is_some_and(|u| u.hostile) {
                    ctx.hostile_actors.insert(spawner.to_ascii_lowercase());
                    if !rec.is_empty() {
                        ctx.hostile_actors.insert(rec.to_ascii_lowercase());
                    }
                }
            }
        }
        ctx
    }

    /// Builds a full [`EvalContext`] from the live Bevy `World`.
    pub fn from_world(world: &World, actor_ctx: ActorContext) -> Self {
        let around = Surroundings::read(world);
        let (area_id, area_name) = (around.area_id.clone(), around.area_name.clone());
        Self::with_surroundings(
            world.get_resource::<Game>(),
            &area_id,
            &area_name,
            around,
            actor_ctx,
        )
    }

    /// Builds a full [`EvalContext`] for a caller that has the [`Game`] and no
    /// `World`, such as a system or an object's script. The items, the world
    /// events and the game's records are the ones the script runner last saw,
    /// which is at most one frame ago.
    pub fn in_play(game: &Game, area_id: &str, actor_ctx: ActorContext) -> Self {
        let around = SURROUNDINGS
            .lock()
            .ok()
            .and_then(|kept| kept.clone())
            .unwrap_or_default();
        // Just after a trip the area seen last can be the one before.
        let area_name = if around.area_id == area_id {
            around.area_name.clone()
        } else {
            area_id.to_string()
        };
        Self::with_surroundings(Some(game), area_id, &area_name, around, actor_ctx)
    }

    /// The value a quest variable has before anything sets it, where its
    /// quest's record gives one.
    pub fn starting_value(&self, variable: u64) -> Option<i64> {
        let (install, catalog) = (self.install.as_ref()?, self.catalog.as_ref()?);
        records::starting_value(install, catalog, variable)
    }

    fn with_surroundings(
        game: Option<&Game>,
        area_id: &str,
        area_name: &str,
        around: Surroundings,
        actor_ctx: ActorContext,
    ) -> Self {
        let mut ctx = Self::from_game(
            game,
            area_id,
            area_name,
            around.install,
            around.catalog,
            None,
            actor_ctx,
        );
        if let Some(events) = around.world_events {
            ctx.active_world_events = events;
            ctx.looked_up.push(Fact::Events);
        }
        ctx.equipped_items.extend(around.equipped);
        ctx.inventory_items.extend(around.carried);
        for (item, count) in around.mission_items {
            // The bag does not say how many it holds of an item.
            if !ctx.inventory_items.contains(&item) {
                ctx.item_counts.insert(item.clone(), count);
            }
            ctx.inventory_items.push(item);
        }
        ctx.looked_up.push(Fact::Items);
        ctx
    }
}

/// The statuses scripts gave contacts, by the companion each contact stands
/// for, and the character they were given for. They last until the game is
/// closed, because the character's save only holds whether a companion can be
/// called.
static CONTACT_STATUSES: Mutex<Option<(String, HashMap<u64, i64>)>> = Mutex::new(None);

fn current_toon() -> String {
    (openhero_state::hooks().current_toon)()
        .map(|toon| toon.to_string())
        .unwrap_or_default()
}

/// Remembers the status a script gave the contact of `companion`, or forgets it
/// when `status` is not one whose number is known.
pub fn set_contact_status(companion: u64, status: &str) {
    let toon = current_toon();
    let Ok(mut kept) = CONTACT_STATUSES.lock() else {
        return;
    };
    let (of, statuses) = kept.get_or_insert_default();
    if *of != toon {
        statuses.clear();
        *of = toon;
    }
    match records::contact_status_number(status) {
        Some(number) => statuses.insert(companion, number),
        None => statuses.remove(&companion),
    };
}

fn contact_statuses() -> HashMap<u64, i64> {
    let toon = current_toon();
    CONTACT_STATUSES
        .lock()
        .ok()
        .and_then(|kept| {
            let (of, statuses) = kept.as_ref()?;
            (*of == toon).then(|| statuses.clone())
        })
        .unwrap_or_default()
}

/// The effects on the player, by the names of their records and of their
/// abilities as [`play::rotation::ability`] hashes them, and the tags those
/// effects carry.
pub fn player_effects(game: &Game) -> (Vec<u64>, Vec<i64>) {
    let (mut ids, mut tags) = (Vec::new(), Vec::new());
    for aura in &game.world.auras {
        if aura.target == sim::demo::PLAYER {
            ids.push(aura.def.id.0);
            ids.push(aura.def.from.0);
            tags.extend(&aura.def.tags);
        }
    }
    (ids, tags)
}

fn infer_player_gender() -> Option<String> {
    if let Ok(player) = viewer::run_env::var("OPENHERO_PLAYER") {
        let lower = player.to_ascii_lowercase();
        if lower.contains("female") || lower.contains("_f_") || lower.ends_with("_f") {
            return Some("female".to_string());
        }
        if lower.contains("male") || lower.contains("_m_") || lower.ends_with("_m") {
            return Some("male".to_string());
        }
    }
    Some("male".to_string())
}

fn parse_bool_arg(raw: &str) -> Option<bool> {
    let v = raw.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("true") || v == "1" {
        Some(true)
    } else if v.eq_ignore_ascii_case("false") || v == "0" {
        Some(false)
    } else {
        None
    }
}

fn match_faction(
    expected: &str,
    republic: Option<bool>,
    override_faction: Option<&str>,
) -> Option<bool> {
    let val = expected.trim();
    if val.is_empty() {
        return None;
    }
    if let Some(ov) = override_faction {
        if target_matches(ov, val) {
            return Some(true);
        }
        let ov_rep = ov.to_ascii_lowercase().contains("republic");
        let ov_imp = ov.to_ascii_lowercase().contains("empire")
            || ov.to_ascii_lowercase().contains("imperial");
        let wants_rep = val.to_ascii_lowercase().contains("republic");
        let wants_imp = val.to_ascii_lowercase().contains("empire")
            || val.to_ascii_lowercase().contains("imperial");
        if (ov_rep || ov_imp) && (wants_rep || wants_imp) {
            return Some((ov_rep && wants_rep) || (ov_imp && wants_imp));
        }
    }
    let lower = val.to_ascii_lowercase();
    let wants_republic = lower == "republic" || lower.ends_with(".republic");
    let wants_empire = lower == "empire"
        || lower == "imperial"
        || lower.ends_with(".empire")
        || lower.ends_with(".imperial");
    match republic {
        Some(r) if wants_republic => Some(r),
        Some(r) if wants_empire => Some(!r),
        _ => None,
    }
}

fn evaluate_counter_condition(
    op: &str,
    subject: Option<&hydra::Term>,
    value: &str,
) -> Option<bool> {
    let name = subject?.name.as_str();
    let lhs = get_counter(name);
    let rhs = value.trim().parse::<i64>().ok()?;
    let cmp = op.trim().to_ascii_lowercase();
    match cmp.as_str() {
        "is counter ==" | "is counter =" => Some(lhs == rhs),
        "is counter !=" => Some(lhs != rhs),
        "is counter <" => Some(lhs < rhs),
        "is counter <=" => Some(lhs <= rhs),
        "is counter >" => Some(lhs > rhs),
        "is counter >=" => Some(lhs >= rhs),
        _ => None,
    }
}

fn parse_companion_id(raw: &str, ctx: &EvalContext) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        && let Ok(id) = u64::from_str_radix(hex, 16)
    {
        return Some(id);
    }
    if trimmed.len() == 16
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        && let Ok(id) = u64::from_str_radix(trimmed, 16)
    {
        return Some(id);
    }
    if let Ok(id) = trimmed.parse::<u64>() {
        return Some(id);
    }
    ctx.install
        .as_ref()
        .zip(ctx.catalog.as_ref())
        .and_then(|(inst, cat)| cat.id_by_name(inst, trimmed))
}

fn evaluate_passes_conditional(c: &Condition, ctx: &EvalContext) -> Option<bool> {
    let install = ctx.install.as_ref()?;
    let catalog = ctx.catalog.as_ref()?;
    let cnd_name = c.value.trim();
    if cnd_name.is_empty() {
        return None;
    }
    let cond_id = if let Ok(id) = cnd_name.parse::<u64>() {
        id
    } else if let Some(id) = c
        .subject
        .as_ref()
        .and_then(|s| s.id)
        .filter(|_| cnd_name.eq_ignore_ascii_case("true"))
    {
        id
    } else {
        let Some(id) = catalog.id_by_name(install, cnd_name) else {
            note(
                &format!("condition {cnd_name}"),
                "the catalog does not list it, so a script that asks about it gets no answer",
            );
            return None;
        };
        id
    };
    conditional_holds(cond_id, ctx)
}

/// Whether the `cnd.*` record `id` holds for the player. `None` when the
/// install does not hold the record.
///
/// A test inside the record that cannot be worked out is logged once with its
/// record's name, and a guess takes its place. A script or a door must not stop
/// a story because of it.
pub fn conditional_holds(id: u64, ctx: &EvalContext) -> Option<bool> {
    let (install, catalog) = (ctx.install.as_ref()?, ctx.catalog.as_ref()?);
    let pctx = player_context(ctx, install, catalog);
    records::evaluate_by_id(install, catalog, id, &pctx)
}

/// The combat styles in the character's save, and whether the character may
/// add another.
type SavedStyles = (Vec<String>, bool);

/// Reads the character's combat styles. The save is read again after two
/// seconds at the earliest, because an area asks about hundreds of conditions
/// at once.
fn saved_styles() -> Option<SavedStyles> {
    static LAST: Mutex<Option<(String, std::time::Instant, Option<SavedStyles>)>> =
        Mutex::new(None);
    let id = (openhero_state::hooks().current_toon)()?.to_string();
    let mut last = LAST.lock().ok()?;
    if let Some((of, at, styles)) = last.as_ref()
        && *of == id
        && at.elapsed().as_secs() < 2
    {
        return styles.clone();
    }
    let styles: Option<SavedStyles> = input::settings_dir()
        .and_then(|dir| swtor_story::save::SaveProfile::load(&dir, &id))
        .map(|save| {
            let may_add = save.second_style_unlocked && save.second_style.is_none();
            let styles = save.first_style.into_iter().chain(save.second_style);
            (styles.collect(), may_add)
        });
    *last = Some((id, std::time::Instant::now(), styles.clone()));
    styles
}

/// What a `cnd.*` record can test about the player's missions, companions and
/// alignment.
pub fn log_context(log: &sim::quests::Log) -> PlayerContext {
    use sim::companions::CompanionRole;
    use sim::quests::Progress;
    let companions = log.companions();
    let summoned = companions.summoned();
    let (light, dark) = log.alignment();
    PlayerContext {
        filled: vec![Fact::Missions, Fact::Companions],
        summoned_companion_id: companions.summoned_id(),
        companion_role: summoned.map(|c| match c.role {
            CompanionRole::Tank => Role::Tank,
            CompanionRole::Damage => Role::Damage,
            CompanionRole::Heal => Role::Heal,
        }),
        companion_items: summoned.map(|c| c.gear.clone()).unwrap_or_default(),
        completed_quests: log.finished().collect(),
        active_quests: log
            .iter()
            .filter_map(|(id, p)| match p {
                Progress::At(step) => Some((id, step)),
                Progress::Done => None,
            })
            .collect(),
        quest_variables: log
            .variables()
            .chain(hydra::companion_variables(log))
            .collect(),
        unlocked_contacts: companions
            .iter()
            .map(|c| c.spec_id)
            .filter(|id| companions.is_unlocked(*id))
            .collect(),
        contact_influence: companions
            .iter()
            .map(|c| (c.spec_id, log.influence(c.spec_id)))
            .collect(),
        contact_statuses: contact_statuses(),
        alignment: Some(light - dark),
        ..Default::default()
    }
}

/// What a `cnd.*` record can test about the player: their class, side, level,
/// missions, companions, items, effects and place.
pub fn player_context(
    ctx: &EvalContext,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> PlayerContext {
    let record = |name: String| catalog.id_by_name(install, &name);
    let style = |key: &str| record(records::style_record(key));
    let advanced_class_id = ctx.advanced.as_deref().and_then(style);
    let saved = saved_styles();
    let mut player = log_context(&ctx.log);
    player.filled.extend(&ctx.looked_up);
    let summoned_companion_id = player.summoned_companion_id.or_else(|| {
        ctx.active_companion
            .as_deref()
            .and_then(|s| parse_companion_id(s, ctx))
    });
    PlayerContext {
        class_id: ctx
            .class
            .as_deref()
            .and_then(|key| record(records::class_record(key))),
        advanced_class_id,
        discipline_id: ctx
            .advanced
            .as_deref()
            .zip(ctx.discipline.as_deref())
            .and_then(|(advanced, key)| record(records::discipline_record(advanced, key))),
        faction: ctx.republic.map(records::faction_id),
        current_faction: actors::actor_faction(actors::PLAYER_ACTOR).and_then(|side| {
            let republic = match_faction("republic", None, Some(&side))?;
            Some(records::faction_id(republic))
        }),
        level: ctx.level,
        level_lowered: ctx.level_lowered,
        area_id: ctx.area_id.parse::<u64>().ok(),
        summoned_companion_id,
        // The catalog does not list most items by name, so the names go in as
        // they are.
        equipped_item_names: ctx.equipped_items.clone(),
        inventory_item_names: ctx.inventory_items.clone(),
        item_counts: ctx.item_counts.clone(),
        abilities: ctx.ability_ids.clone(),
        effects: ctx.active_effect_ids.clone(),
        effect_tags: ctx.active_effect_tags.clone(),
        can_add_style: saved.as_ref().map(|(_, may_add)| *may_add),
        combat_styles: saved.map(|(styles, _)| {
            styles
                .iter()
                .filter_map(|key| style(key))
                .chain(advanced_class_id)
                .collect()
        }),
        walking: ctx.walking,
        resting: ctx.resting,
        active_world_events: ctx.active_world_events.iter().cloned().collect(),
        currencies: ctx.currencies.clone(),
        ..player
    }
}

/// Whether the player is under the effect a script names, by its record's name
/// or by its id.
fn has_effect(needle: &str, ctx: &EvalContext) -> bool {
    ctx.active_effects.iter().any(|e| target_matches(e, needle))
        || names_one_of(needle, &ctx.active_effect_ids, ctx)
}

/// Whether the player's kit holds the ability a script names, by its record's
/// name or by its id.
fn has_ability(needle: &str, ctx: &EvalContext) -> bool {
    ctx.abilities.iter().any(|a| target_matches(a, needle))
        || names_one_of(needle, &ctx.ability_ids, ctx)
}

/// Whether the record `needle` names, or gives the id of, is among `hashed`.
/// Those are record names hashed by [`play::rotation::ability`].
fn names_one_of(needle: &str, hashed: &[u64], ctx: &EvalContext) -> bool {
    if hashed.is_empty() {
        return false;
    }
    let id = needle
        .parse::<u64>()
        .or_else(|_| needle.parse::<i64>().map(|id| id as u64));
    let name = match id {
        Ok(id) => ctx
            .install
            .as_ref()
            .zip(ctx.catalog.as_ref())
            .and_then(|(install, catalog)| catalog.name_by_id(install, id)),
        Err(_) => Some(needle.to_string()),
    };
    name.is_some_and(|name| hashed.contains(&play::rotation::ability(&name).0))
}

/// Notes a script test that OpenHero has no state for, once per test and value.
fn note_no_state(script: &Script, test: &str, value: &str, taken: &str) {
    note(
        &format!("test \"{test}\" ({value})"),
        &format!(
            "OpenHero keeps nothing for it, so {taken}. Script {} asks first",
            script.name
        ),
    );
}

/// Logs `what` and why it is not known, the first time `what` comes up.
fn note(what: &str, why: &str) {
    static TOLD: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    if TOLD
        .get_or_init(Default::default)
        .lock()
        .is_ok_and(|mut told| told.insert(what.to_ascii_lowercase()))
    {
        warn!("scripts: {what}: {why}");
    }
}

/// Whether the player holds the key a script asks for to the stronghold they
/// are in. OpenHero is played alone, so the player owns every stronghold they
/// are in and holds the owner's gold key.
fn has_stronghold_key(key: &str, area_id: &str) -> Option<bool> {
    let area = area_id.trim().parse::<u64>().ok()?;
    Some(Place::of(area) == Some(Place::Stronghold) && key.eq_ignore_ascii_case("aptAccessGold"))
}

/// Evaluates a single Hydra [`Condition`] against `script` and `ctx`, returning
/// three-valued logic (`Some(true)`, `Some(false)`, or `None` for unknown).
pub fn test_condition_with_ctx(script: &Script, c: &Condition, ctx: &EvalContext) -> Option<bool> {
    if c.ignored {
        return Some(true);
    }
    let op_lower = c.op.trim().to_ascii_lowercase();
    let subject_name = c.subject.as_ref().map(|t| t.name.as_str());
    let resolved_actor = resolve_actor_with_key(subject_name, c.subject_key, &ctx.actor_ctx, None);
    let actor_key = resolved_actor.as_deref().unwrap_or(actors::PLAYER_ACTOR);

    if op_lower.starts_with("is counter") {
        return evaluate_counter_condition(&op_lower, c.subject.as_ref(), &c.value)
            .map(|h| h != c.negated);
    }

    let named: Option<bool> = match op_lower.as_str() {
        "has tag" => Some(actors::has_actor_tag(actor_key, &c.value)),
        "is faction" => match_faction(&c.value, ctx.republic, None),
        "is current faction" => {
            let ov = actors::actor_faction(actor_key);
            match_faction(&c.value, ctx.republic, ov.as_deref())
        }
        "has ability" => {
            let needle = c.value.trim();
            if needle.is_empty() {
                None
            } else {
                Some(has_ability(needle, ctx))
            }
        }
        "has active companion character" => {
            let want = parse_bool_arg(&c.value)?;
            let has_comp =
                ctx.log.companions().summoned_id().is_some() || ctx.active_companion.is_some();
            Some(has_comp == want)
        }
        "has contact" | "cndhascontactid" => {
            let in_roster = parse_companion_id(&c.value, ctx)
                .is_some_and(|id| ctx.log.companions().get(id).is_some());
            Some(in_roster || actors::has_contact(&c.value))
        }
        "cndsummonedcompanionid" | "summoned companion" => {
            let id = parse_companion_id(&c.value, ctx)?;
            Some(ctx.log.companions().summoned_id() == Some(id))
        }
        "has effect" => {
            let needle = c.value.trim();
            if !is_player_actor(Some(actor_key)) {
                // Only the player's effects are read here.
                note_no_state(script, c.op.trim(), needle, "the script gets no answer");
                return None;
            }
            if needle.is_empty() {
                None
            } else {
                Some(has_effect(needle, ctx))
            }
        }
        "has item" => {
            let needle = c.value.trim();
            if needle.is_empty() {
                None
            } else {
                Some(
                    ctx.inventory_items
                        .iter()
                        .any(|i| target_matches(i, needle)),
                )
            }
        }
        "has item equipped" => {
            let needle = c.value.trim();
            if needle.is_empty() {
                None
            } else {
                Some(ctx.equipped_items.iter().any(|i| target_matches(i, needle)))
            }
        }
        "has max alive" => {
            let want = parse_bool_arg(&c.value)?;
            let target = resolved_actor
                .as_deref()
                .or(subject_name)
                .unwrap_or("")
                .to_ascii_lowercase();
            if target.is_empty() {
                None
            } else {
                let alive = ctx
                    .encounter_alive
                    .iter()
                    .find(|(k, _)| *k == &target || target_matches(k, &target))
                    .map(|(_, &v)| v)
                    .unwrap_or(0);
                let total = ctx
                    .encounter_total
                    .iter()
                    .find(|(k, _)| *k == &target || target_matches(k, &target))
                    .map(|(_, &v)| v)
                    .unwrap_or(0);
                Some((total > 0 && alive >= total) == want)
            }
        }
        "is active" => {
            let want = parse_bool_arg(&c.value)?;
            let target = resolved_actor.as_deref().or(subject_name).unwrap_or("");
            if target.is_empty() {
                None
            } else {
                let found = ctx.active_entities.iter().find(|(rec, name, _)| {
                    target_matches(rec, target) || target_matches(name, target)
                });
                found.map(|(_, _, active)| *active == want)
            }
        }
        "is class" => {
            let actual = ctx.class.as_deref()?;
            let want = c.value.trim();
            if want.is_empty() {
                None
            } else {
                Some(
                    target_matches(actual, want)
                        || target_matches(&format!("class.pc.{actual}"), want),
                )
            }
        }
        "is event active" => {
            let needle = c.value.trim();
            if needle.is_empty() {
                None
            } else {
                Some(
                    ctx.active_world_events
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case("all") || t.eq_ignore_ascii_case(needle)),
                )
            }
        }
        "is encounter cleared" => {
            let want = parse_bool_arg(&c.value)?;
            let target = resolved_actor.as_deref().or(subject_name).unwrap_or("");
            if target.is_empty() {
                None
            } else {
                let cleared = actors::is_encounter_cleared(target)
                    || (ctx
                        .encounter_total
                        .iter()
                        .any(|(k, &t)| t > 0 && target_matches(k, target))
                        && ctx
                            .encounter_alive
                            .iter()
                            .find(|(k, _)| target_matches(k, target))
                            .map(|(_, &a)| a == 0)
                            .unwrap_or(true));
                Some(cleared == want)
            }
        }
        "is gender" => {
            let actual = ctx.gender.as_deref()?;
            let want = c.value.trim();
            if want.is_empty() {
                None
            } else {
                Some(actual.eq_ignore_ascii_case(want))
            }
        }
        "is grouped" => {
            let want = parse_bool_arg(&c.value)?;
            Some(ctx.grouped == want)
        }
        "is in combat" => {
            let want = parse_bool_arg(&c.value)?;
            // An object and a volume never fight, so their scripts mean the
            // player.
            let own = ctx.actor_ctx.self_actor.as_deref().filter(|me| {
                let kind = me.split('.').next().unwrap_or_default();
                ["npc", "spn", "enc"]
                    .iter()
                    .any(|k| kind.eq_ignore_ascii_case(k))
            });
            let who = resolved_actor.as_deref().or(own);
            let fights = match who {
                Some(who) if !is_player_actor(Some(who)) => actors::is_fighting(who),
                _ => ctx.in_combat,
            };
            Some(fights == want)
        }
        "is in conversation" => {
            let want = parse_bool_arg(&c.value)?;
            Some(ctx.in_conversation == want)
        }
        "is in state" => {
            let target = resolved_actor.as_deref().or(subject_name).unwrap_or("");
            let want = c.value.trim();
            if target.is_empty() || want.is_empty() {
                None
            } else {
                let cur = crate::hydra_runner::placeable_state(target)
                    .or_else(|| actors::actor_state(target));
                Some(cur.is_some_and(|s| s.eq_ignore_ascii_case(want)))
            }
        }
        "is in trigger" => {
            let trigger = c.value.trim();
            if trigger.is_empty() {
                None
            } else {
                Some(actors::is_in_trigger(trigger, actor_key))
            }
        }
        "is level" => {
            let req = c.value.trim().parse::<u8>().ok()?;
            Some(ctx.level >= req)
        }
        "is morphed" => {
            let expected = if c.value.trim().is_empty() {
                None
            } else {
                Some(c.value.as_str())
            };
            Some(actors::is_actor_morphed(actor_key, expected))
        }
        "is nightmare mode" => {
            let want = parse_bool_arg(&c.value)?;
            let is_nm = actors::phase_difficulty() == PhaseDifficulty::Nightmare;
            Some(is_nm == want)
        }
        "is not enemy" => {
            let target = resolved_actor.as_deref().or(subject_name).unwrap_or("");
            if target.is_empty() || is_player_actor(Some(target)) {
                Some(true)
            } else {
                let hostile = ctx.hostile_actors.iter().any(|h| target_matches(h, target));
                Some(!hostile)
            }
        }
        "is enemy" => {
            let target = resolved_actor.as_deref().or(subject_name).unwrap_or("");
            if target.is_empty() || is_player_actor(Some(target)) {
                Some(false)
            } else {
                let hostile = ctx.hostile_actors.iter().any(|h| target_matches(h, target));
                Some(hostile)
            }
        }
        "is dark" => {
            let want = parse_bool_arg(&c.value)?;
            let (light, dark) = ctx.log.alignment();
            Some((dark > light && sim::quests::alignment_tier(dark - light) >= 1) == want)
        }
        "is light" => {
            let want = parse_bool_arg(&c.value)?;
            let (light, dark) = ctx.log.alignment();
            Some((light > dark && sim::quests::alignment_tier(light - dark) >= 1) == want)
        }
        "is alien"
        | "is achievement complete"
        | "is body type"
        | "is attack wave"
        | "is waiting for owner" => {
            note_no_state(script, c.op.trim(), &c.value, "the script gets no answer");
            return None;
        }
        "is object" => {
            let want = c.value.trim();
            if want.is_empty() {
                None
            } else {
                let actual = resolved_actor
                    .as_deref()
                    .or(ctx.actor_ctx.object_self.as_deref())
                    .or(ctx.actor_ctx.self_actor.as_deref())?;
                Some(target_matches(actual, want))
            }
        }
        "is on planet" => {
            let want = c.value.trim().to_ascii_lowercase();
            if want.is_empty() || (ctx.area_id.is_empty() && ctx.area_name.is_empty()) {
                None
            } else {
                let id_match = ctx.area_id.eq_ignore_ascii_case(&want);
                let name_match = ctx.area_name.to_ascii_lowercase().contains(&want)
                    || target_matches(&ctx.area_name, &want);
                Some(id_match || name_match)
            }
        }
        "is phase owner" => {
            let want = parse_bool_arg(&c.value)?;
            let is_owner = match (
                ctx.actor_ctx.instigator.as_deref(),
                ctx.actor_ctx.phase_owner.as_deref(),
            ) {
                (Some(inst), Some(owner)) => inst.eq_ignore_ascii_case(owner),
                _ => is_player_actor(resolved_actor.as_deref()),
            };
            Some(is_owner == want)
        }
        "passes conditional" => evaluate_passes_conditional(c, ctx),
        // Operations put states on the raid and start timed raid events.
        // OpenHero runs neither, so no state is on and no event is running.
        "is raid state applied" => {
            note_no_state(script, c.op.trim(), &c.value, "no raid state is on");
            Some(false)
        }
        "is raid event active" => {
            note_no_state(script, c.op.trim(), &c.value, "no raid event is running");
            Some(false)
        }
        "has stronghold key" => has_stronghold_key(c.value.trim(), &ctx.area_id),
        _ => None,
    };

    if let Some(holds) = named {
        return Some(holds != c.negated);
    }

    // Difficulty mode comparison when subject is omitted and value is 1..=3.
    if c.subject.is_none()
        && let Ok(mode) = c.value.trim().parse::<i64>()
        && matches!(mode, 1..=3)
    {
        let current_mode = actors::phase_difficulty() as i64;
        let holds = match c.op.trim() {
            "==" => Some(current_mode == mode),
            "!=" => Some(current_mode != mode),
            "<" => Some(current_mode < mode),
            ">" => Some(current_mode > mode),
            "<=" => Some(current_mode <= mode),
            ">=" => Some(current_mode >= mode),
            _ => None,
        };
        if let Some(holds) = holds {
            return Some(holds != c.negated);
        }
    }

    // Type-21 string variable equality comparison.
    if let Some(subj) = c.subject.as_ref()
        && matches!(c.op.trim(), "==" | "!=")
        && let Some(actual) = get_script_str_var(&subj.name)
    {
        let eq = actual.eq_ignore_ascii_case(c.value.trim());
        let holds = if c.op.trim() == "==" { eq } else { !eq };
        return Some(holds != c.negated);
    }

    let start = |variable: u64| ctx.starting_value(variable);
    let value = |t: &hydra::Term| {
        hydra::quest_value_from(t, &ctx.log, &start)
            .or_else(|| {
                script_vars()
                    .lock()
                    .ok()
                    .and_then(|v| v.get(&t.name.to_ascii_lowercase()).copied())
            })
            .or_else(|| {
                let key = t.name.to_ascii_lowercase();
                counters().lock().ok().and_then(|m| m.get(&key).copied())
            })
    };
    let holds = hydra::test_condition(script, c, &value);
    if holds.is_none() {
        note(
            &format!(
                "test \"{}\" of {}",
                c.op.trim(),
                subject_name.unwrap_or("nothing")
            ),
            &format!("it has no answer in script {}", script.name),
        );
    }
    holds
}

/// Evaluates `group`'s conditions into three-valued truth (respecting `hydIgnore`
/// and `and`/`or`/`not` via [`Group::eval_three_valued`]).
pub fn eval_group(group: &Group, mut test: impl FnMut(&Condition) -> Option<bool>) -> Option<bool> {
    group.eval_three_valued(&mut test)
}

/// Evaluates `group` against `script` and `ctx`. The compiled program
/// (`hydCompiledConditionList`) says how the group's tests join, so it is used
/// when there is one, and a malformed program is unknown. A group without a
/// test of its own always holds, whatever its program says. The program of such
/// a group is a lone "not", which has nothing to turn round.
pub fn eval_group_in_script(script: &Script, group: &Group, ctx: &EvalContext) -> Option<bool> {
    let test = |c: &Condition| test_condition_with_ctx(script, c, ctx);
    if group.compiled_condition.is_empty() {
        return group.eval_three_valued(&mut |c| test(c));
    }
    let written: Vec<&Condition> = group.conditions.iter().filter(|c| !c.ignored).collect();
    if written.is_empty() {
        return Some(true);
    }
    match eval_program(&group.compiled_condition, &written, &test) {
        Program::Value(v) => v,
        Program::Mismatch => group.eval_three_valued(&mut |c| test(c)),
    }
}

/// What a compiled program came to.
#[derive(Debug, PartialEq)]
enum Program {
    Value(Option<bool>),
    /// Its comparisons don't pair with the written conditions.
    Mismatch,
}

/// Runs a compiled condition program, which is postfix. Its tokens are the
/// literals 0 to 2, 16 (the next token is a literal number), the comparisons
/// 3 to 7, 11 and 12 (`!=`, `>`, `>=`, `<`, `<=`, and two kinds of `==`),
/// 8 ("and"), 9 ("or"), 10 ("not") and references.
///
/// A reference to one of the game's own tests ("Is Phase Owner", "Has
/// Effect") leaves out what it asks about, which only the written condition
/// gives. The comparisons are in the order of the written conditions, so
/// each one is answered by its written condition. A written "not" is its own
/// token in the program, so it is left out of that answer.
fn eval_program(
    tokens: &[u64],
    written: &[&Condition],
    test: &dyn Fn(&Condition) -> Option<bool>,
) -> Program {
    const UNKNOWN: Program = Program::Value(None);
    let mut stack: Vec<Option<bool>> = Vec::new();
    let mut compared = 0;
    let mut tokens = tokens.iter();
    while let Some(&t) = tokens.next() {
        match t {
            0..=2 => stack.push(Some(t != 0)),
            16 => {
                let Some(&n) = tokens.next() else {
                    return UNKNOWN;
                };
                stack.push(Some(n != 0));
            }
            3..=7 | 11 | 12 => {
                if stack.pop().is_none() || stack.pop().is_none() {
                    return UNKNOWN;
                }
                let Some(c) = written.get(compared) else {
                    return Program::Mismatch;
                };
                compared += 1;
                stack.push(test(c).map(|holds| holds != c.negated));
            }
            8 | 9 => {
                let (Some(b), Some(a)) = (stack.pop(), stack.pop()) else {
                    return UNKNOWN;
                };
                // The answer that settles the join whatever the other is.
                let settles = Some(t == 9);
                stack.push(if a == settles || b == settles {
                    settles
                } else {
                    a.and(b)
                });
            }
            10 => {
                let Some(a) = stack.pop() else {
                    return UNKNOWN;
                };
                stack.push(a.map(|a| !a));
            }
            13..=0xfff => return UNKNOWN,
            // Only a comparison gives a reference a meaning here.
            _ => stack.push(None),
        }
    }
    if compared != 0 && compared != written.len() {
        return Program::Mismatch;
    }
    match stack.as_slice() {
        [v] => Program::Value(*v),
        _ => UNKNOWN,
    }
}

/// Picks one candidate from `(group, weight)` pairs with probability proportional
/// to `weight / sum(weights)` using `unit` in `[0.0, 1.0)`.
pub fn pick_weighted<'a, T>(candidates: &[(&'a T, f32)], unit: f32) -> Option<&'a T> {
    let total: f32 = candidates.iter().map(|(_, w)| w.max(0.0)).sum();
    if total <= 0.0 || candidates.is_empty() {
        return candidates.first().map(|(g, _)| *g);
    }
    let mut target = unit.clamp(0.0, 0.999_999) * total;
    for &(item, w) in candidates {
        let w = w.max(0.0);
        if target < w {
            return Some(item);
        }
        target -= w;
    }
    candidates.last().map(|(g, _)| *g)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIRA: u64 = 0xe000_1111_2222_3333;

    fn make_ctx() -> EvalContext {
        let mut ctx = EvalContext::default();
        ctx.log.companions_mut().grant(KIRA);
        ctx.log.companions_mut().summon(KIRA);
        ctx.log.companions_mut().set_influence(KIRA, 500);
        ctx
    }

    #[test]
    fn evaluates_is_event_active_and_compiled_postfix_conditions() {
        let mut ctx = make_ctx();
        ctx.active_world_events.insert("Rakghoul_Alderaan".into());

        let script = Script::default();
        let ev_yes = Condition {
            op: "Is Event Active".into(),
            value: "Rakghoul_Alderaan".into(),
            ..Default::default()
        };
        let ev_no = Condition {
            op: "Is Event Active".into(),
            value: "Gree_Ilum".into(),
            ..Default::default()
        };
        assert_eq!(test_condition_with_ctx(&script, &ev_yes, &ctx), Some(true));
        assert_eq!(test_condition_with_ctx(&script, &ev_no, &ctx), Some(false));

        // Compiled postfix condition takes precedence over flat `conditions`
        // (1 0 9 -> 1 OR 0 = true, even though flat `conditions` would fail).
        let group_or = Group {
            conditions: vec![ev_no.clone()],
            compiled_condition: vec![1, 0, 9],
            ..Default::default()
        };
        assert_eq!(eval_group_in_script(&script, &group_or, &ctx), Some(true));

        // Malformed postfix program evaluates to None (unknown) without falling back.
        let group_bad = Group {
            conditions: vec![ev_yes],
            compiled_condition: vec![8],
            ..Default::default()
        };
        assert_eq!(eval_group_in_script(&script, &group_bad, &ctx), None);
    }

    #[test]
    fn compiled_programs_are_answered_by_their_written_conditions() {
        const VAR: u64 = 0xb378_bd42_7ff4_00c8;
        const BUILT_IN: u64 = 0x0f74_c2d6_8f49_008b;
        let yes = Condition {
            op: "yes".into(),
            ..Default::default()
        };
        let no = Condition {
            op: "no".into(),
            ..Default::default()
        };
        let unknown = Condition {
            op: "?".into(),
            ..Default::default()
        };
        // As the reader gives it: the answer already has the "not" applied.
        let not_no = Condition {
            negated: true,
            ..no.clone()
        };
        let test = |c: &Condition| match c.op.as_str() {
            "yes" => Some(!c.negated),
            "no" => Some(c.negated),
            _ => None,
        };
        let run = |tokens: &[u64], written: &[&Condition]| eval_program(tokens, written, &test);
        let is = |v| Program::Value(v);
        // `a == true and b == false and Is Phase Owner true`, all holding.
        let harkun = [VAR, 1, 12, VAR + 30, 0, 12, 8, BUILT_IN, 1, 11, 8];
        assert_eq!(run(&harkun, &[&yes, &yes, &yes]), is(Some(true)));
        assert_eq!(run(&harkun, &[&yes, &no, &yes]), is(Some(false)));
        assert_eq!(run(&harkun, &[&yes, &unknown, &yes]), is(None));
        assert_eq!(run(&harkun, &[&yes, &unknown, &no]), is(Some(false)));
        // A written "not" is the program's 10, and isn't applied twice.
        assert_eq!(run(&[BUILT_IN, 1, 11, 10], &[&not_no]), is(Some(true)));
        // "Not" over a group: none of them may hold.
        let none_of = [BUILT_IN, 1, 11, BUILT_IN, 1, 11, 9, 10];
        assert_eq!(run(&none_of, &[&no, &no]), is(Some(true)));
        assert_eq!(run(&none_of, &[&yes, &no]), is(Some(false)));
        // 16 marks a number, which may look like an operator.
        assert_eq!(run(&[VAR, 16, 8, 12], &[&yes]), is(Some(true)));
        assert_eq!(run(&[VAR, 1, 12], &[&yes, &yes]), Program::Mismatch);
        assert_eq!(run(&[8], &[&yes]), is(None));
    }

    fn asks(op: &str, value: &str) -> Condition {
        Condition {
            op: op.into(),
            value: value.into(),
            ..Default::default()
        }
    }

    #[test]
    fn no_raid_state_is_on_and_no_raid_event_runs() {
        let (script, ctx) = (Script::default(), EvalContext::default());
        for op in ["Is Raid State Applied", "Is Raid Event Active"] {
            let mut c = asks(op, "4076181661942038");
            assert_eq!(test_condition_with_ctx(&script, &c, &ctx), Some(false));
            c.negated = true;
            assert_eq!(test_condition_with_ctx(&script, &c, &ctx), Some(true));
        }
    }

    #[test]
    fn the_player_holds_the_gold_key_in_a_stronghold() {
        let script = Script::default();
        let at = |area: &str, key: &str| {
            let ctx = EvalContext {
                area_id: area.into(),
                ..Default::default()
            };
            test_condition_with_ctx(&script, &asks("Has Stronghold Key", key), &ctx)
        };
        // The Nar Shaddaa stronghold, then Nar Shaddaa itself.
        assert_eq!(at("4611686301174784000", "aptAccessGold"), Some(true));
        assert_eq!(at("4611686301174784000", "aptAccessBronze"), Some(false));
        assert_eq!(at("4611686027681070173", "aptAccessGold"), Some(false));
        assert_eq!(at("", "aptAccessGold"), None);
    }

    /// The Whispering Dust: the first group's only test is switched off, and
    /// what is left of its program is a lone "not".
    #[test]
    fn a_group_without_a_test_holds_whatever_its_program_says() {
        let group = |arg: &str, compiled: &[u64], conditions: Vec<Condition>| Group {
            conditions,
            compiled_condition: compiled.to_vec(),
            actions: vec![hydra::Action {
                name: "Set Quest State".into(),
                arg: arg.into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let switched_off = Condition {
            ignored: true,
            ..asks("Has Item", "itm.test")
        };
        let ctx = EvalContext::default();
        for conditions in [vec![], vec![switched_off]] {
            let event = hydra::Event {
                name: "On Use".into(),
                groups: vec![
                    group("qst.a.first", &[10], conditions),
                    group("qst.a.second", &[], vec![]),
                ],
                ..Default::default()
            };
            let script = Script::default();
            assert_eq!(
                eval_group_in_script(&script, &event.groups[0], &ctx),
                Some(true)
            );
            let picked = crate::hydra_runner::select_group_with_ctx(&script, &event, &ctx);
            assert_eq!(picked.unwrap().actions[0].arg, "qst.a.first");
        }
    }

    #[test]
    fn finds_an_ability_of_the_kit_by_its_records_name() {
        let ctx = EvalContext {
            ability_ids: vec![play::rotation::ability("abl.test.leap").0],
            ..Default::default()
        };
        let ask = |ability: &str| {
            test_condition_with_ctx(&Script::default(), &asks("Has Ability", ability), &ctx)
        };
        assert_eq!(ask("abl.test.leap"), Some(true));
        assert_eq!(ask("abl.test.other"), Some(false));
    }

    #[test]
    fn a_caller_without_a_world_sees_the_area_and_the_events() {
        let _guard = crate::hydra_runner::test_guard();
        let mut world = World::new();
        let mut phases = openhero_state::phases::PhaseState::default();
        phases.0.active_world_events.insert("Gree_Ilum".into());
        world.insert_resource(phases);
        remember_surroundings(&world);
        let game = crate::config::new_game(false);
        let ctx = EvalContext::in_play(&game, "4611686027681070173", Default::default());
        assert_eq!(ctx.area_id, "4611686027681070173");
        assert!(ctx.active_world_events.contains("Gree_Ilum"));
        for fact in [Fact::Effects, Fact::Events, Fact::Items] {
            assert!(ctx.looked_up.contains(&fact), "{fact:?}");
        }
        *SURROUNDINGS.lock().unwrap() = None;
    }

    #[test]
    fn the_records_see_the_summoned_companion_as_a_variable() {
        let mut ctx = make_ctx();
        let of = |ctx: &EvalContext| {
            log_context(&ctx.log)
                .quest_variables
                .get(&hydra::COMPANION_SUMMONED)
                .copied()
        };
        assert_eq!(of(&ctx), Some(KIRA as i64));
        ctx.log.companions_mut().dismiss();
        assert_eq!(of(&ctx), Some(0));
    }

    #[test]
    fn finds_an_effect_by_its_records_name() {
        let ctx = EvalContext {
            active_effect_ids: vec![play::rotation::ability("abl.test.carrying").0],
            ..Default::default()
        };
        assert!(has_effect("abl.test.carrying", &ctx));
        assert!(!has_effect("abl.test.other", &ctx));
        assert!(!has_effect("12345", &ctx));
    }
}
