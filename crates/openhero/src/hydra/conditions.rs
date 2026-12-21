//! Full Hydra condition evaluation (all 26+ named conditions, `Passes Conditional`,
//! counter/variable comparisons, three-valued logic, and weighted group selection).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use bevy::prelude::*;
use swtor_world::hydra::{self, Condition, Group, Script};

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
static WEIGHT_RNG: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);

pub(crate) fn script_vars() -> &'static Mutex<HashMap<String, i64>> {
    SCRIPT_VARS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn script_str_vars() -> &'static Mutex<HashMap<String, String>> {
    SCRIPT_STR_VARS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn counters() -> &'static Mutex<HashMap<String, i64>> {
    COUNTERS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn clear_condition_vars() {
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

pub(crate) fn set_counter(name: &str, value: i64) {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    if let Ok(mut c) = counters().lock() {
        c.insert(key, value);
    }
}

pub(crate) fn add_counter(name: &str, delta: i64) -> i64 {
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

pub(crate) fn get_counter(name: &str) -> i64 {
    let key = name.trim().to_ascii_lowercase();
    counters()
        .lock()
        .ok()
        .and_then(|c| c.get(&key).copied())
        .unwrap_or(0)
}

pub(crate) fn set_script_str_var(name: &str, value: &str) {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    if let Ok(mut s) = script_str_vars().lock() {
        s.insert(key, value.trim().to_string());
    }
}

pub(crate) fn get_script_str_var(name: &str) -> Option<String> {
    let key = name.trim().to_ascii_lowercase();
    script_str_vars()
        .lock()
        .ok()
        .and_then(|s| s.get(&key).cloned())
}

/// Generates a deterministic-quality pseudo-random float in `[0.0, 1.0)`.
pub(crate) fn next_weight_unit() -> f32 {
    let mut x = WEIGHT_RNG.load(Ordering::Relaxed);
    if x == 0 {
        x = 0x9e37_79b9_7f4a_7c15;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    WEIGHT_RNG.store(x, Ordering::Relaxed);
    ((x >> 40) as f32) / ((1u32 << 24) as f32)
}

#[cfg(test)]
pub(crate) fn seed_weight_rng(seed: u64) {
    WEIGHT_RNG.store(if seed == 0 { 1 } else { seed }, Ordering::Relaxed);
}

/// Snapshot of player, actor, and area state used to evaluate Hydra conditions.
#[derive(Clone, Default)]
pub(crate) struct EvalContext {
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
}

impl EvalContext {
    /// Builds a lightweight [`EvalContext`] when only the quest log and faction
    /// are available (used by legacy `select_group` / `test_for_player` callers).
    pub(crate) fn minimal(log: &sim::quests::Log, republic: Option<bool>) -> Self {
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

    /// Builds a full [`EvalContext`] from the live Bevy `World`.
    pub(crate) fn from_world(world: &World, actor_ctx: ActorContext) -> Self {
        let mut ctx = Self {
            republic: crate::elevators::player_is_republic(),
            class: viewer::run_env::var("OPENHERO_CLASS").ok(),
            gender: infer_player_gender(),
            actor_ctx,
            ..Default::default()
        };
        if let Some(area) = world.get_resource::<viewer::AreaPlay>() {
            ctx.area_id = area.id.clone();
            ctx.area_name = area.area.name.clone();
        }
        if let Some(install) = world.get_resource::<viewer::SharedInstall>() {
            ctx.install = Some(install.0.clone());
        }
        if let Some(catalog) = world.get_resource::<viewer::SharedCatalog>() {
            ctx.catalog = Some(catalog.0.clone());
        }
        if let Some(game) = world.get_resource::<Game>() {
            ctx.log = game.world.quests.clone();
            ctx.level = game.player_level.max(1);
            ctx.in_conversation = game.talk.is_some();
            if let Some(player) = game.world.unit(sim::demo::PLAYER) {
                ctx.in_combat = player.in_combat;
            }
            for aura in &game.world.auras {
                if aura.target == sim::demo::PLAYER {
                    ctx.active_effect_ids.push(u64::from(aura.def.id.0));
                    ctx.active_effect_ids.push(u64::from(aura.def.from.0));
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
                ctx.active_entities
                    .push((item.record.clone(), item.name.clone(), !item.restricted));
            }
            for (&id, (spawner, enc)) in &game.foe_spawners {
                let alive = game.world.unit(id).is_some_and(|u| u.alive());
                let rec = game
                    .foe_records
                    .get(&id)
                    .cloned()
                    .unwrap_or_default();
                ctx.active_entities.push((spawner.clone(), rec.clone(), alive));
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
        #[cfg(feature = "flash_hud")]
        if let Some(inv) = world.get_resource::<crate::flash::inventory_ui::PlayerInventory>() {
            for slot in inv.equipped.iter().flatten() {
                if let Some(rec) = inv.item_records.get(&slot.id) {
                    ctx.equipped_items.push(rec.clone());
                    ctx.inventory_items.push(rec.clone());
                }
                if !slot.name.is_empty() {
                    ctx.equipped_items.push(slot.name.clone());
                    ctx.inventory_items.push(slot.name.clone());
                }
            }
            for slot in inv.bag.iter().flatten() {
                if let Some(rec) = inv.item_records.get(&slot.id) {
                    ctx.inventory_items.push(rec.clone());
                }
                if !slot.name.is_empty() {
                    ctx.inventory_items.push(slot.name.clone());
                }
            }
        }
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

fn match_faction(expected: &str, republic: Option<bool>, override_faction: Option<&str>) -> Option<bool> {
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

fn evaluate_counter_condition(op: &str, subject: Option<&hydra::Term>, value: &str) -> Option<bool> {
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
    let mut pctx = swtor_world::conditions::PlayerContext {
        level: ctx.level,
        area_id: ctx.area_id.parse::<u64>().ok(),
        faction: ctx.republic.map(|r| if r { 1 } else { 2 }),
        ..Default::default()
    };
    if let Some(class_key) = ctx.class.as_deref() {
        let fqn = if class_key.starts_with("class.pc.") {
            class_key.to_string()
        } else {
            format!("class.pc.{class_key}")
        };
        pctx.class_id = catalog.id_by_name(install, &fqn);
    }
    for item in &ctx.equipped_items {
        if let Some(id) = catalog.id_by_name(install, item) {
            pctx.equipped_items.push(id);
        }
    }
    for item in &ctx.inventory_items {
        if let Some(id) = catalog.id_by_name(install, item) {
            pctx.inventory_items.push(id);
        }
    }
    for abl in &ctx.abilities {
        if let Some(id) = catalog.id_by_name(install, abl) {
            pctx.abilities.push(id);
        }
    }
    swtor_world::conditions::evaluate_by_id(install, catalog, cond_id, &pctx)
}

/// Evaluates a single Hydra [`Condition`] against `script` and `ctx`, returning
/// three-valued logic (`Some(true)`, `Some(false)`, or `None` for unknown).
pub(crate) fn test_condition_with_ctx(
    script: &Script,
    c: &Condition,
    ctx: &EvalContext,
) -> Option<bool> {
    if c.ignored {
        return Some(true);
    }
    let op_lower = c.op.trim().to_ascii_lowercase();
    let subject_name = c.subject.as_ref().map(|t| t.name.as_str());
    let resolved_actor = resolve_actor_with_key(subject_name, c.subject_key, &ctx.actor_ctx, None);
    let actor_key = resolved_actor
        .as_deref()
        .unwrap_or(actors::PLAYER_ACTOR);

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
            let has_comp = ctx.active_companion.is_some();
            Some(has_comp == want)
        }
        "has contact" => Some(actors::has_contact(&c.value)),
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
                    ctx.inventory_items.iter().any(|i| target_matches(i, needle))
                        || actors::has_quest_item(needle),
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
                let found = ctx
                    .active_entities
                    .iter()
                    .find(|(rec, name, _)| target_matches(rec, target) || target_matches(name, target));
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
                let hostile = ctx
                    .hostile_actors
                    .iter()
                    .any(|h| target_matches(h, target));
                Some(!hostile)
            }
        }
        "is enemy" => {
            let target = resolved_actor.as_deref().or(subject_name).unwrap_or("");
            if target.is_empty() || is_player_actor(Some(target)) {
                Some(false)
            } else {
                let hostile = ctx
                    .hostile_actors
                    .iter()
                    .any(|h| target_matches(h, target));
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
        "is alien" | "is achievement complete" | "is body type" | "is attack wave"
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
pub(crate) fn eval_group(
    group: &Group,
    mut test: impl FnMut(&Condition) -> Option<bool>,
) -> Option<bool> {
    group.eval_three_valued(&mut test)
}

/// Picks one candidate from `(group, weight)` pairs with probability proportional
/// to `weight / sum(weights)` using `unit` in `[0.0, 1.0)`.
pub(crate) fn pick_weighted<'a, T>(candidates: &[(&'a T, f32)], unit: f32) -> Option<&'a T> {
    let total: f32 = candidates
        .iter()
        .map(|(_, w)| w.max(0.0))
        .sum();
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
