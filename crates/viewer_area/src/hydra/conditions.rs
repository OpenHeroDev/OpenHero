//! Full Hydra condition evaluation (all 26+ named conditions, `Passes Conditional`,
//! counter/variable comparisons, three-valued logic, and weighted group selection).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use bevy::prelude::*;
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
    pub active_effects: Vec<String>,
    pub active_effect_ids: Vec<u64>,
    pub inventory_items: Vec<String>,
    pub equipped_items: Vec<String>,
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
        if let Some(ps) = phase_state {
            ctx.active_world_events = ps.0.active_world_events.clone();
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
            for aura in &game.world.auras {
                if aura.target == sim::demo::PLAYER {
                    ctx.active_effect_ids.push(aura.def.id.0);
                    ctx.active_effect_ids.push(aura.def.from.0);
                }
            }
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
        let (area_id, area_name) = world
            .get_resource::<viewer::AreaPlay>()
            .map(|a| (a.id.as_str(), a.area.name.as_str()))
            .unwrap_or(("", ""));
        let install = world
            .get_resource::<viewer::SharedInstall>()
            .map(|i| i.0.clone());
        let catalog = world
            .get_resource::<viewer::SharedCatalog>()
            .map(|c| c.0.clone());
        let phase_state = world.get_resource::<openhero_state::phases::PhaseState>();
        let game = world.get_resource::<Game>();
        let mut ctx = Self::from_game(
            game,
            area_id,
            area_name,
            install,
            catalog,
            phase_state,
            actor_ctx,
        );
        let (equipped, inv_items) = (openhero_state::hooks().inventory_items)(world);
        ctx.equipped_items.extend(equipped);
        ctx.inventory_items.extend(inv_items);
        ctx.inventory_items
            .extend(super::script_items::held_mission_items(world));
        ctx
    }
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
        catalog.id_by_name(install, cnd_name)?
    };
    conditional_holds(cond_id, ctx)
}

/// Whether the `cnd.*` record `id` holds for the player. `None` when the
/// install does not hold the record.
pub fn conditional_holds(id: u64, ctx: &EvalContext) -> Option<bool> {
    let (install, catalog) = (ctx.install.as_ref()?, ctx.catalog.as_ref()?);
    let pctx = player_context(ctx, install, catalog);
    swtor_combat_data::conditions::evaluate_by_id(install, catalog, id, &pctx)
}

/// What a `cnd.*` record can test about the player: their class, faction,
/// missions and mission variables, companions, items and abilities.
pub fn player_context(
    ctx: &EvalContext,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> swtor_combat_data::conditions::PlayerContext {
    use sim::quests::Progress;
    let ids = |names: &[String]| {
        names
            .iter()
            .filter_map(|name| catalog.id_by_name(install, name))
            .collect::<Vec<u64>>()
    };
    let companions = ctx.log.companions();
    swtor_combat_data::conditions::PlayerContext {
        class_id: ctx.class.as_deref().and_then(|key| {
            let key = key.strip_prefix("class.pc.").unwrap_or(key);
            catalog.id_by_name(install, &format!("class.pc.{key}"))
        }),
        faction: ctx.republic.map(swtor_combat_data::conditions::faction_id),
        level: ctx.level,
        area_id: ctx.area_id.parse::<u64>().ok(),
        summoned_companion_id: companions.summoned_id().or_else(|| {
            ctx.active_companion
                .as_deref()
                .and_then(|s| parse_companion_id(s, ctx))
        }),
        equipped_items: ids(&ctx.equipped_items),
        inventory_items: ids(&ctx.inventory_items),
        abilities: ids(&ctx.abilities),
        completed_quests: ctx.log.finished().collect(),
        active_quests: ctx
            .log
            .iter()
            .filter_map(|(id, p)| match p {
                Progress::At(step) => Some((id, step)),
                Progress::Done => None,
            })
            .collect(),
        quest_variables: ctx.log.variables().collect(),
        unlocked_contacts: companions
            .iter()
            .map(|c| c.spec_id)
            .filter(|id| companions.is_unlocked(*id))
            .collect(),
        contact_influence: companions
            .iter()
            .map(|c| (c.spec_id, ctx.log.influence(c.spec_id)))
            .collect(),
        active_world_events: ctx.active_world_events.iter().cloned().collect(),
        ..Default::default()
    }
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
                Some(ctx.abilities.iter().any(|a| target_matches(a, needle)))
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
                .is_some_and(|id| ctx.log.companions().is_unlocked(id));
            Some(in_roster || actors::has_contact(&c.value))
        }
        "cndsummonedcompanionid" | "summoned companion" => {
            let id = parse_companion_id(&c.value, ctx)?;
            Some(ctx.log.companions().summoned_id() == Some(id))
        }
        "has effect" => {
            let needle = c.value.trim();
            if needle.is_empty() {
                None
            } else {
                let by_name = ctx.active_effects.iter().any(|e| target_matches(e, needle));
                let by_id = needle
                    .parse::<u64>()
                    .ok()
                    .or_else(|| {
                        ctx.install
                            .as_ref()
                            .zip(ctx.catalog.as_ref())
                            .and_then(|(inst, cat)| cat.id_by_name(inst, needle))
                    })
                    .is_some_and(|id| ctx.active_effect_ids.contains(&id));
                Some(by_name || by_id)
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
            Some(ctx.in_combat == want)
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
        | "is waiting for owner" => None,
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

    let value = |t: &hydra::Term| {
        hydra::quest_value(t, &ctx.log)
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
    hydra::test_condition(script, c, &value)
}

/// Evaluates `group`'s conditions into three-valued truth (respecting `hydIgnore`
/// and `and`/`or`/`not` via [`Group::eval_three_valued`]).
pub fn eval_group(group: &Group, mut test: impl FnMut(&Condition) -> Option<bool>) -> Option<bool> {
    group.eval_three_valued(&mut test)
}

/// Evaluates `group` against `script` and `ctx`. The compiled program
/// (`hydCompiledConditionList`) says how the group's tests join, so it is used
/// when there is one, and a malformed program is unknown.
pub fn eval_group_in_script(script: &Script, group: &Group, ctx: &EvalContext) -> Option<bool> {
    let test = |c: &Condition| test_condition_with_ctx(script, c, ctx);
    if group.compiled_condition.is_empty() {
        return group.eval_three_valued(&mut |c| test(c));
    }
    let written: Vec<&Condition> = group.conditions.iter().filter(|c| !c.ignored).collect();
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
}
