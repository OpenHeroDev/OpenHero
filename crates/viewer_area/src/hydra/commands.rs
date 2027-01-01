//! Execution helpers for Hydra state and presentation commands.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use swtor_story::hydra::{Action, Script, SearchScope};
use swtor_story::script_unlocks::UnlockKind;

use swtor_story::phases::copy_key;
use swtor_story::placeables::rules::object_key;

use super::actors::{self, resolve_actor, resolve_actor_with_key, target_matches};
use super::character_requests::{self, CharacterRequest};
use super::conditions;
use super::queues::{
    self, ActorContext, AnimCommand, AudioCommand, CameraShakeCommand, GuiCommand, MovementCommand,
    SpaceCommand, VfxCommand, WorldCommand,
};
use super::scenes;
use super::script_items;
use super::travel_requests::{self, BindRequest, TaxiRequest};
use super::{owner_wait, script_records};
use crate::Game;

/// Parses a `Fade to Color` / `Fade from Color` argument string for RGB and duration.
/// Supports formats like `"Red=1,Green=0,Blue=0,duration=1.5"`, `"255 0 0 1.0"`,
/// `"Instant"`, or a plain float duration.
pub fn parse_color_fade_arg(raw: &str) -> ([f32; 3], f32) {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("instant") {
        return ([0.0, 0.0, 0.0], 0.0);
    }
    if let Ok(sec) = trimmed.parse::<f32>() {
        return ([0.0, 0.0, 0.0], sec.max(0.0));
    }
    let mut r: Option<f32> = None;
    let mut g: Option<f32> = None;
    let mut b: Option<f32> = None;
    let mut dur: Option<f32> = None;
    let mut instant = false;
    let mut positional: Vec<f32> = Vec::new();

    for token in trimmed.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let tok = token.trim();
        if tok.is_empty() {
            continue;
        }
        if tok.eq_ignore_ascii_case("instant") {
            instant = true;
            continue;
        }
        if let Some((k, v)) = tok.split_once('=').or_else(|| tok.split_once(':')) {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if val.eq_ignore_ascii_case("instant") {
                instant = true;
                continue;
            }
            if let Ok(num) = val.parse::<f32>() {
                match key.as_str() {
                    "r" | "red" => r = Some(num),
                    "g" | "green" => g = Some(num),
                    "b" | "blue" => b = Some(num),
                    "d" | "dur" | "duration" | "time" | "seconds" => dur = Some(num),
                    _ => {}
                }
            }
        } else if let Ok(num) = tok.parse::<f32>() {
            positional.push(num);
        }
    }

    if r.is_none() && positional.len() >= 3 {
        r = Some(positional[0]);
        g = Some(positional[1]);
        b = Some(positional[2]);
        if dur.is_none() && positional.len() >= 4 {
            dur = Some(positional[3]);
        }
    } else if dur.is_none() && positional.len() == 1 {
        dur = Some(positional[0]);
    }

    let norm_chan = |v: f32| {
        if v > 1.0 {
            (v / 255.0).clamp(0.0, 1.0)
        } else {
            v.clamp(0.0, 1.0)
        }
    };
    let color = [
        norm_chan(r.unwrap_or(0.0)),
        norm_chan(g.unwrap_or(0.0)),
        norm_chan(b.unwrap_or(0.0)),
    ];
    let seconds = if instant {
        0.0
    } else {
        dur.unwrap_or(0.5).max(0.0)
    };
    (color, seconds)
}

/// Parses a `Play Camera Shake` argument string into `(magnitude, duration_s)`.
pub fn parse_camera_shake_arg(raw: &str) -> (f32, f32) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (0.4, 0.5);
    }
    let nums: Vec<f32> = trimmed
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter_map(|t| {
            let v = t.split_once('=').map_or(t, |(_, rhs)| rhs);
            v.trim().parse::<f32>().ok()
        })
        .collect();
    match nums.as_slice() {
        [mag, dur, ..] => (mag.max(0.0), dur.max(0.0)),
        [mag] => (mag.max(0.0), 0.5),
        [] => {
            let lower = trimmed.to_ascii_lowercase();
            if lower.contains("heavy") || lower.contains("large") || lower.contains("big") {
                (1.0, 1.0)
            } else if lower.contains("light") || lower.contains("small") || lower.contains("subtle")
            {
                (0.25, 0.4)
            } else {
                (0.5, 0.6)
            }
        }
    }
}

/// Parses an overlay fade argument (`"<overlay_name>[, <seconds>]"` or `"<overlay_name>"`).
pub fn parse_overlay_arg(raw: &str) -> (String, f32) {
    let trimmed = raw.trim();
    if let Some((name, dur)) = trimmed
        .rsplit_once(',')
        .or_else(|| trimmed.rsplit_once(';'))
        && let Ok(sec) = dur.trim().parse::<f32>()
    {
        return (name.trim().to_string(), sec.max(0.0));
    }
    (trimmed.to_string(), 0.5)
}

/// The script an action came from, whose toolbox names its items.
fn running_script(world: &World, name: Option<&str>) -> Option<Arc<Script>> {
    let install = world.get_resource::<viewer::SharedInstall>()?;
    let catalog = world.get_resource::<viewer::SharedCatalog>()?;
    super::script_named(&install.0, &catalog.0, name?)
}

/// A script command that needs the game's list of missions.
#[derive(Debug, Clone)]
pub enum MissionCommand {
    /// `Set Quest Granted`, `Set Quest Failed` or `Set Quest Removed`.
    Lifecycle { op: String, quest: String },
    /// `Set Quest State`.
    State(String),
    /// `Give Quest Item` or `Take Quest Item`.
    Item {
        script: Option<Script>,
        action: Action,
        give: bool,
    },
    /// `Send Mail`, which needs the letter's mission.
    Mail {
        script: Option<Script>,
        letter: String,
    },
}

/// A change that waits for the list of missions.
struct WaitingCommand {
    /// The character it is for.
    toon: Option<u32>,
    /// What asked for it ([`viewer::cause`]).
    cause: u64,
    command: MissionCommand,
}

/// The changes that came while the list was still being read, oldest first.
static WAITING_FOR_MISSIONS: Mutex<Vec<WaitingCommand>> = Mutex::new(Vec::new());

/// Drops the changes asked for by a scene the player has left.
pub fn drop_scene_commands(scene: viewer::CancelledScene) {
    if let Ok(mut waiting) = WAITING_FOR_MISSIONS.lock() {
        waiting.retain(|w| !scene.asked_for(w.cause));
    }
}

/// Keeps `command` until the list of missions is read. Without a read under way
/// the list never comes, so nothing is kept and this answers false.
pub fn wait_for_missions(index: &crate::QuestIndex, command: MissionCommand) -> bool {
    if index.pending.is_none() {
        return false;
    }
    info!("hydra_runner: a mission command waits for the list of missions");
    if let Ok(mut waiting) = WAITING_FOR_MISSIONS.lock() {
        waiting.push(WaitingCommand {
            toon: (openhero_state::hooks().current_toon)(),
            cause: viewer::cause(),
            command,
        });
    }
    true
}

/// Carries out the changes that waited for the list of missions, once it is
/// read. A change for a character who is no longer played is dropped.
pub fn run_waiting_mission_commands(world: &mut World) {
    if WAITING_FOR_MISSIONS.lock().map_or(true, |w| w.is_empty()) {
        return;
    }
    let read = world
        .get_resource_mut::<crate::QuestIndex>()
        .is_some_and(|mut index| index.loaded().is_some());
    if !read || !world.contains_resource::<Game>() {
        return;
    }
    let waiting = WAITING_FOR_MISSIONS
        .lock()
        .map(|mut w| std::mem::take(&mut *w))
        .unwrap_or_default();
    let toon = (openhero_state::hooks().current_toon)();
    for waited in waiting {
        if waited.toon != toon {
            continue;
        }
        let _cause = viewer::caused_by(waited.cause);
        match waited.command {
            MissionCommand::Lifecycle { op, quest } => apply_quest_lifecycle(world, &op, &quest),
            MissionCommand::State(variable) => {
                crate::hydra_runner::set_quest_state(world, &variable);
            }
            MissionCommand::Item {
                script,
                action,
                give,
            } => script_items::change_quest_item(world, script.as_ref(), &action, give),
            MissionCommand::Mail { script, letter } => {
                script_items::send_mail(world, script.as_ref(), &letter);
            }
        }
    }
}

/// Applies `Set Quest Granted`, `Set Quest Failed`, or `Set Quest Removed`.
pub fn apply_quest_lifecycle(world: &mut World, op: &str, arg: &str) {
    let quest_fqn = arg.trim();
    if quest_fqn.is_empty() || !world.contains_resource::<crate::QuestIndex>() {
        return;
    }
    world.resource_scope(|world, mut index: Mut<crate::QuestIndex>| {
        if index.loaded().is_none() {
            let command = MissionCommand::Lifecycle {
                op: op.to_string(),
                quest: quest_fqn.to_string(),
            };
            wait_for_missions(&index, command);
            return;
        }
        let Some(missions) = index.loaded() else {
            return;
        };
        let Some(mission) = missions.find(quest_fqn) else {
            info!("hydra_runner: {op}: unknown quest {quest_fqn}");
            return;
        };
        let Some(mut game) = world.get_resource_mut::<Game>() else {
            return;
        };
        match op {
            "set quest granted" => {
                if missions.grant(&mut game.world.quests, mission.id).is_some() {
                    game.log
                        .push(format!("mission {}: granted", mission.label()));
                    (openhero_state::hooks().save_quests)(&mut game);
                }
            }
            "set quest failed" => {
                missions.fail(&mut game.world.quests, mission.id);
                (openhero_state::hooks().save_quests)(&mut game);
            }
            "set quest removed" => {
                game.world.quests.remove(mission.id);
                game.log
                    .push(format!("mission {}: removed", mission.label()));
                (openhero_state::hooks().save_quests)(&mut game);
            }
            _ => {}
        }
    });
}

fn starting_value(world: &World, variable: u64) -> Option<i64> {
    let install = &world.get_resource::<viewer::SharedInstall>()?.0;
    let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
    swtor_combat_data::conditions::starting_value(install, catalog, variable)
}

/// Applies `=`, `+=`, `-=`, `+`, `-` on quest variables, local integer vars, or
/// local string variables.
pub fn apply_assignment(world: &mut World, action: &Action) {
    let Some(subject) = action.subject.as_ref() else {
        return;
    };
    let op = action.name.trim();
    let raw = action.arg.trim();
    let parsed_int = if raw.eq_ignore_ascii_case("true") {
        Some(1)
    } else if raw.eq_ignore_ascii_case("false") {
        Some(0)
    } else {
        raw.parse::<i64>().ok()
    };

    if let Some(n) = parsed_int {
        // A variable nothing has set counts from its starting value.
        let start = subject
            .id
            .filter(|_| op != "=" && subject.name.starts_with("qst."))
            .and_then(|id| starting_value(world, id))
            .unwrap_or(0);
        if let Some(id) = subject.id
            && subject.name.starts_with("qst.")
            && let Some(mut game) = world.get_resource_mut::<Game>()
        {
            let quest = swtor_story::talk::quest_of_variable(id);
            let cur = game.world.quests.variable(quest, id).unwrap_or(start);
            let next = match op {
                "=" => n,
                "+=" | "+" => cur + n,
                "-=" | "-" => cur - n,
                _ => return,
            };
            game.world.quests.set_variable(quest, id, next);
            return;
        }
        if let Ok(mut vars) = conditions::script_vars().lock() {
            let key = subject.name.to_ascii_lowercase();
            let cur = vars.get(&key).copied().unwrap_or(0);
            let next = match op {
                "=" => n,
                "+=" | "+" => cur + n,
                "-=" | "-" => cur - n,
                _ => return,
            };
            vars.insert(key, next);
        }
    } else if op == "=" && !raw.is_empty() {
        conditions::set_script_str_var(&subject.name, raw);
    }
}

/// Resolves `target` against placed NPCs, foes, and interactables in `Game`
/// and records a Hydra visibility override in [`openhero_state::phases::PhaseState`].
pub fn apply_active_state(world: &mut World, target: &str, active: bool) {
    apply_active_state_owned(world, target, active, None);
}

/// Like [`apply_active_state`], also storing an optional owner `EntityId` on
/// the resulting [`swtor_story::phases::HydraOverride`].
pub fn apply_active_state_owned(world: &mut World, target: &str, active: bool, owner: Option<u64>) {
    switch_active(world, target, active, owner, None);
}

/// The place an action's search starts from, when it means only the nearest of
/// several placed copies. The script's toolbox gives the subject the search
/// scope "nearest" (`hydObjectSearchScope` 2), and the script belongs to an
/// object or a character of the area. A volume's script, an encounter's and a
/// mission's reach every copy. A character that is its own subject is found by
/// its name alone.
pub fn nearest_to(action: &Action, ctx: &ActorContext) -> Option<[f32; 3]> {
    if action.subject.as_ref()?.search_scope != Some(SearchScope::TagNearest) {
        return None;
    }
    let host = ctx.object_self.as_deref()?.to_ascii_lowercase();
    let of_one = ["plc.", "dyn.", "npc.", "spn."]
        .iter()
        .any(|kind| host.starts_with(kind))
        || actors::is_one_character(&host);
    of_one.then_some(ctx.self_pos)?
}

/// The keys of the placed copy of `target` nearest to `host`, when the area
/// places `target` more than once. A copy of an encounter is its whole group,
/// so it has one key for each member. The distance is measured to where the
/// area data puts each copy, so one that has walked away or is already hidden
/// still belongs to its own object. Fighting characters are kept by their
/// record alone, so they give no keys.
fn nearest_copy(game: &Game, target: &str, host: [f32; 3]) -> Vec<String> {
    let host = Vec3::from(host);
    let fights = game.foe_spawners.iter().any(|(id, (spawner, enc))| {
        target_matches(spawner, target)
            || enc.as_deref().is_some_and(|e| target_matches(e, target))
            || game
                .foe_records
                .get(id)
                .is_some_and(|record| target_matches(record, target))
    });
    if fights {
        return Vec::new();
    }
    let npcs = game
        .npcs
        .iter()
        .filter(|npc| target_matches(&npc.record, target) || target_matches(&npc.name, target))
        .map(|npc| {
            let away = crate::to_bevy(npc.position).distance_squared(host);
            (
                &npc.record,
                npc.encounter,
                away,
                copy_key(&npc.record, npc.position),
            )
        });
    let objects = game
        .interactables
        .iter()
        .filter(|item| target_matches(&item.record, target) || target_matches(&item.name, target))
        .map(|item| {
            let away = Vec3::from(item.position).distance_squared(host);
            (&item.record, None, away, object_key(&item.record, item.id))
        });
    let mut copies: Vec<(&String, Option<u64>, f32, String)> = npcs.chain(objects).collect();
    // A short name can belong to another record too.
    if copies
        .iter()
        .any(|(record, ..)| record.eq_ignore_ascii_case(target))
    {
        copies.retain(|(record, ..)| record.eq_ignore_ascii_case(target));
    }
    let Some((_, group, _, key)) = copies.iter().min_by(|a, b| a.2.total_cmp(&b.2)) else {
        return Vec::new();
    };
    let (group, key) = (*group, key.clone());
    let (nearest, others): (Vec<_>, Vec<_>) = copies
        .into_iter()
        .partition(|(_, own, _, known)| *known == key || (group.is_some() && *own == group));
    if others.is_empty() {
        return Vec::new();
    }
    nearest.into_iter().map(|(.., key)| key).collect()
}

/// Like [`apply_active_state_owned`]. With `near`, only the copy of `target`
/// nearest to that place is switched ([`nearest_to`]).
pub fn switch_active(
    world: &mut World,
    target: &str,
    active: bool,
    owner: Option<u64>,
    near: Option<[f32; 3]>,
) {
    // The script of one placed character means that character alone.
    if actors::is_one_character(target) {
        debug!("hydra_runner: set active={active} on {target}");
        world
            .get_resource_or_insert_with(openhero_state::phases::PhaseState::default)
            .set_hydra_copy_active(target.to_string(), active, owner, None);
        return;
    }
    if let Some(host) = near
        && let Some((keys, object)) = world.get_resource::<Game>().and_then(|game| {
            let object = game
                .interactables
                .iter()
                .find(|item| Vec3::from(item.position).distance_squared(Vec3::from(host)) < 1e-4)
                .map(|item| item.id);
            let keys = nearest_copy(game, target, host);
            (!keys.is_empty()).then_some((keys, object))
        })
    {
        let mut phases =
            world.get_resource_or_insert_with(openhero_state::phases::PhaseState::default);
        for key in keys {
            debug!("hydra_runner: set active={active} on {key}, the copy nearest to {host:.1?}");
            phases.set_hydra_copy_active(key, active, owner, object);
        }
        return;
    }
    let mut records: Vec<String> = Vec::new();
    if let Some(game) = world.get_resource::<Game>() {
        for npc in &game.npcs {
            if target_matches(&npc.record, target) || target_matches(&npc.name, target) {
                records.push(npc.record.clone());
            }
        }
        for (&id, (spawner, enc)) in &game.foe_spawners {
            let rec = game.foe_records.get(&id).map(String::as_str).unwrap_or("");
            if target_matches(spawner, target)
                || enc.as_deref().is_some_and(|e| target_matches(e, target))
                || target_matches(rec, target)
            {
                records.push(spawner.clone());
            }
        }
        for item in &game.interactables {
            if target_matches(&item.record, target) || target_matches(&item.name, target) {
                records.push(item.record.clone());
            }
        }
    }
    if records.is_empty() {
        records.push(target.to_string());
    }
    let count = records.len();
    let mut phase_state =
        world.get_resource_or_insert_with(openhero_state::phases::PhaseState::default);
    for rec in records {
        phase_state.set_hydra_active(rec, active, owner);
    }
    debug!("hydra_runner: set active={active} on {target} ({count} records in PhaseState)");
}

fn resolve_matching_placeable_keys(world: &World, target: &str) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(game) = world.get_resource::<Game>() {
        for item in &game.interactables {
            if target_matches(&item.record, target) || target_matches(&item.name, target) {
                keys.push(item.record.clone());
            }
        }
    }
    if keys.is_empty() {
        keys.push(target.to_string());
    }
    keys
}

/// Dispatches non-control-flow Hydra presentation and state commands.
/// Returns `true` if `action` was handled here, `false` if the caller should
/// handle it (control-flow commands like `Wait`, `Execute Hydra Script`,
/// `Fade to/from Black/Color`, `Set Callback Timer`, `Clear Actions`, etc.)
/// or log it as unsupported.
pub fn dispatch_command(
    world: &mut World,
    action: &Action,
    name_lower: &str,
    ctx: &ActorContext,
    thread_target: Option<&str>,
    script_name: Option<&str>,
    area: &str,
) -> bool {
    if scenes::hold_back(
        world,
        action,
        name_lower,
        ctx,
        thread_target,
        script_name,
        area,
    ) {
        return true;
    }
    let raw_subj = action.subject.as_ref().map(|t| t.name.as_str());
    let resolved_subj = resolve_actor_with_key(raw_subj, action.subject_key, ctx, thread_target);
    let arg = action.arg.trim();
    let opt_str = action
        .options_str
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match name_lower {
        // --- Counters ---
        "set counter" => {
            if let Some(subj) = raw_subj
                && let Ok(val) = arg.parse::<i64>()
            {
                conditions::set_counter(subj, val);
            }
            true
        }
        "add counter" => {
            if let Some(subj) = raw_subj
                && let Ok(delta) = arg.parse::<i64>()
            {
                conditions::add_counter(subj, delta);
            }
            true
        }

        // --- Quest lifecycle ---
        "set quest granted" | "set quest failed" | "set quest removed" => {
            apply_quest_lifecycle(world, name_lower, arg);
            true
        }

        // --- Items & quest items ---
        "give items" | "take items" => {
            let script = running_script(world, script_name);
            script_items::change_bag(script.as_deref(), action, name_lower == "give items");
            true
        }
        "give quest item" | "take quest item" => {
            let script = running_script(world, script_name);
            let give = name_lower == "give quest item";
            script_items::change_quest_item(world, script.as_deref(), action, give);
            true
        }
        "send mail" => {
            let script = running_script(world, script_name);
            script_items::send_mail(world, script.as_deref(), arg);
            true
        }

        // --- Walk paths, move points, movement, facing ---
        "use walk path" => {
            if !arg.is_empty() {
                queues::push_movement(MovementCommand::UseWalkPath {
                    target: resolved_subj,
                    path: arg.to_string(),
                });
            }
            true
        }
        "pause walk path" => {
            queues::push_movement(MovementCommand::PauseWalkPath {
                target: resolved_subj,
            });
            true
        }
        "resume walk path" => {
            queues::push_movement(MovementCommand::ResumeWalkPath {
                target: resolved_subj,
            });
            true
        }
        "clear walk path" => {
            queues::push_movement(MovementCommand::ClearWalkPath {
                target: resolved_subj,
            });
            true
        }
        "use move point" => {
            queues::push_movement(MovementCommand::UseMovePoint {
                target: resolved_subj,
                near: nearest_to(action, ctx),
                point: if arg.is_empty() {
                    "1".to_string()
                } else {
                    arg.to_string()
                },
            });
            true
        }
        "walk to" => {
            if !arg.is_empty() {
                queues::push_movement(MovementCommand::WalkTo {
                    target: resolved_subj,
                    dest: arg.to_string(),
                });
            }
            true
        }
        "run to" => {
            if !arg.is_empty() {
                queues::push_movement(MovementCommand::RunTo {
                    target: resolved_subj,
                    dest: arg.to_string(),
                });
            }
            true
        }
        "set facing" => {
            // Per spec: `CURRENT` preserves heading without turning.
            if !arg.eq_ignore_ascii_case("current") && !arg.is_empty() {
                let resolved_facing =
                    resolve_actor(Some(arg), ctx, thread_target).unwrap_or_else(|| arg.to_string());
                queues::push_movement(MovementCommand::SetFacing {
                    target: resolved_subj,
                    facing: resolved_facing,
                });
            }
            true
        }

        // --- Faction, encounter/placeable resets, ownership ---
        "set faction" => {
            if !arg.is_empty() {
                if let Some(ref actor) = resolved_subj {
                    actors::set_actor_faction(actor, arg);
                }
                queues::push_world(WorldCommand::SetFaction {
                    target: resolved_subj,
                    faction: arg.to_string(),
                });
            }
            true
        }
        "reset encounter" => {
            let enc = resolved_subj
                .as_deref()
                .or(if arg.is_empty() { None } else { Some(arg) })
                .unwrap_or("");
            if !enc.is_empty() {
                actors::set_encounter_cleared(enc, false);
                let mut to_clear: Vec<String> = Vec::new();
                if let Some(ps) = world.get_resource::<openhero_state::phases::PhaseState>() {
                    for key in ps.0.hydra_active.keys() {
                        if target_matches(key, enc) {
                            to_clear.push(key.clone());
                        }
                    }
                }
                if !to_clear.is_empty() {
                    let mut ps = world
                        .get_resource_or_insert_with(openhero_state::phases::PhaseState::default);
                    let refs: Vec<&str> = to_clear.iter().map(String::as_str).collect();
                    ps.clear_hydra_for_records(refs);
                }
                queues::push_world(WorldCommand::ResetEncounter {
                    encounter: enc.to_string(),
                });
            }
            true
        }
        "reset placeable" => {
            let plc = resolved_subj
                .as_deref()
                .or(if arg.is_empty() { None } else { Some(arg) })
                .unwrap_or("");
            if !plc.is_empty() {
                let keys = resolve_matching_placeable_keys(world, plc);
                {
                    let mut ps = world
                        .get_resource_or_insert_with(openhero_state::phases::PhaseState::default);
                    for key in &keys {
                        ps.reset_placeable(key);
                    }
                    ps.reset_placeable(plc);
                }
                if let Some(mut pp) =
                    world.get_resource_mut::<openhero_state::phases::PhasedPlaceables>()
                {
                    for entry in &mut pp.entries {
                        if keys.iter().any(|k| k == &entry.record)
                            || target_matches(&entry.record, plc)
                        {
                            entry.door_lock = openhero_state::phases::DoorLock::Unlocked;
                        }
                    }
                }
                crate::hydra_runner::clear_placeable_state(plc);
                queues::push_world(WorldCommand::ResetPlaceable {
                    placeable: plc.to_string(),
                });
            }
            true
        }
        "deactivate dispensed encounter" => {
            let enc = resolved_subj
                .as_deref()
                .or(if arg.is_empty() { None } else { Some(arg) })
                .unwrap_or("");
            if !enc.is_empty() {
                apply_active_state(world, enc, false);
                queues::push_world(WorldCommand::DeactivateDispensedEncounter {
                    encounter: enc.to_string(),
                });
            }
            true
        }
        "set attack wave" => {
            let enc = resolved_subj.unwrap_or_default();
            queues::push_world(WorldCommand::SetAttackWave {
                encounter: enc,
                wave: arg.to_string(),
            });
            true
        }
        "set active and owned" => {
            let target = resolved_subj.as_deref().or(raw_subj).unwrap_or("");
            if !target.is_empty() {
                let owner = resolve_actor(Some(arg), ctx, thread_target);
                let owner_id = match owner.as_deref() {
                    Some(o) if o.eq_ignore_ascii_case("player") => {
                        Some(u64::from(sim::demo::PLAYER.0))
                    }
                    Some(o) => o.parse::<u64>().ok(),
                    None => None,
                };
                if let Some(owner) = owner.as_deref() {
                    actors::set_actor_owner(target, owner);
                }
                switch_active(world, target, true, owner_id, nearest_to(action, ctx));
                queues::push_world(WorldCommand::SetActiveAndOwned {
                    target: target.to_string(),
                    owner,
                });
            }
            true
        }

        // The owner is who `INSTIGATOR OWNER` means in the actor's scripts.
        "set owner" => {
            let owner = resolve_actor(Some(arg), ctx, thread_target);
            if let (Some(target), Some(owner)) = (resolved_subj.as_deref().or(raw_subj), owner) {
                actors::set_actor_owner(target, &owner);
            }
            true
        }
        "wait for owner" => {
            if !owner_wait::start(world, ctx, script_name, area, arg) {
                info!("hydra_runner: Wait For Owner: no walking character runs {script_name:?}");
            }
            true
        }
        // The player owns every escort, so only their absence can fail it.
        "fail absent owners" => {
            if owner_wait::owner_missed(world, ctx) {
                apply_quest_lifecycle(world, "set quest failed", arg);
            }
            true
        }

        // --- Travel, map, codex, titles ---
        "forbid quick travel" => {
            let forbid = means_on(arg);
            actors::set_quick_travel_forbidden(forbid);
            queues::push_gui(GuiCommand::ForbidQuickTravel { forbid });
            true
        }
        "discover bindpoint" => {
            let bp = if arg.is_empty() {
                resolved_subj.unwrap_or_default()
            } else {
                arg.to_string()
            };
            if bp.is_empty() {
                return true;
            }
            match bind_point_record(world, &bp) {
                Some(record) => {
                    let bindpoint = bind_point_name(world, area, &record);
                    travel_requests::push_bind(BindRequest::Discover(record));
                    queues::push_gui(GuiCommand::DiscoverBindpoint { bindpoint });
                }
                None => info!("hydra_runner: no quick travel point has the number {bp}"),
            }
            true
        }
        "unlock taxi destination" => {
            let term = if arg.is_empty() {
                resolved_subj.unwrap_or_default()
            } else {
                arg.to_string()
            };
            if !term.is_empty() {
                travel_requests::push_taxi(TaxiRequest::Unlock(term.clone()));
                queues::push_gui(GuiCommand::UnlockTaxiDestination { terminal: term });
            }
            true
        }
        "lock taxi destination" => {
            if !arg.is_empty() {
                travel_requests::push_taxi(TaxiRequest::Lock(arg.to_string()));
            }
            true
        }
        "take taxi route" | "queue taxi route" => {
            match travel_requests::route_of(arg) {
                Some((from, to)) if name_lower == "take taxi route" => {
                    travel_requests::push_taxi(TaxiRequest::Take { from, to });
                }
                Some((from, to)) => {
                    travel_requests::push_taxi(TaxiRequest::Queue { from, to });
                }
                None => info!("hydra_runner: {} names no route: {arg}", action.name),
            }
            true
        }
        // The game's data does not say how a forced bind differs. A bind here
        // needs no consent, so both do the same.
        "bind to mapnote" | "force bind to mapnote" => {
            if !arg.is_empty() {
                travel_requests::push_bind(BindRequest::Bind(arg.to_string()));
            }
            true
        }
        "jump to medcenter" => {
            queues::push_world(WorldCommand::JumpToMedcenter);
            true
        }
        "set medcenter enable" => {
            if let Some(spawner) = resolved_subj {
                queues::push_world(WorldCommand::SetMedCenterEnable {
                    spawner,
                    enabled: means_on(arg),
                });
            }
            true
        }
        "toggle exhaustion volume" => {
            let volumes = action.subject.as_ref().map(volume_ids).unwrap_or_default();
            queues::push_world(WorldCommand::ToggleExhaustionVolume {
                volumes,
                on: means_on(arg),
            });
            true
        }
        "force leash" => {
            if let Some(target) = resolved_subj {
                queues::push_world(WorldCommand::ForceLeash { target });
            }
            true
        }
        "disable wnkavator" => {
            if let Ok(floor) = arg.parse::<usize>() {
                for owner in [script_name, ctx.object_self.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    crate::elevators::turn_off_floor(owner, floor);
                }
            }
            true
        }
        "set area explored" => {
            let region = if arg.is_empty() {
                area.to_string()
            } else {
                arg.to_string()
            };
            character_requests::save_unlock(UnlockKind::Explored, &region, true);
            queues::push_gui(GuiCommand::SetAreaExplored {
                area: region,
                explored: true,
            });
            true
        }
        "set area unexplored" => {
            let region = if arg.is_empty() {
                area.to_string()
            } else {
                arg.to_string()
            };
            character_requests::save_unlock(UnlockKind::Explored, &region, false);
            queues::push_gui(GuiCommand::SetAreaExplored {
                area: region,
                explored: false,
            });
            true
        }
        "grant codex" => {
            if !arg.is_empty() {
                queues::push_gui(GuiCommand::GrantCodex {
                    codex: arg.to_string(),
                });
            }
            true
        }
        "grant title" => {
            if !arg.is_empty() {
                character_requests::save_unlock(UnlockKind::Title, arg, true);
                queues::push_gui(GuiCommand::GrantTitle {
                    title: arg.to_string(),
                });
            }
            true
        }

        // --- Audio presentation & server ambient/bark ---
        "start looping sound" => {
            if !arg.is_empty() {
                queues::push_audio(AudioCommand::StartLoopingSound {
                    event: arg.to_string(),
                    target: resolved_subj,
                    pos: ctx.self_pos,
                });
            }
            true
        }
        "stop looping sound" => {
            queues::push_audio(AudioCommand::StopLoopingSound {
                event: arg.to_string(),
                target: resolved_subj,
            });
            true
        }
        "play music" => {
            if !arg.is_empty() {
                queues::push_audio(AudioCommand::PlayMusic {
                    track: arg.to_string(),
                });
            }
            true
        }
        "play bark" => {
            if !arg.is_empty() {
                queues::push_audio(AudioCommand::PlayBark {
                    bark: arg.to_string(),
                    speaker: resolved_subj,
                });
            }
            true
        }
        "play ambient" => {
            if !arg.is_empty() {
                queues::push_audio(AudioCommand::PlayAmbient {
                    ambient: arg.to_string(),
                    target: resolved_subj,
                    is_cc: false,
                });
            }
            true
        }
        "play ambient cc" => {
            if !arg.is_empty() {
                queues::push_audio(AudioCommand::PlayAmbient {
                    ambient: arg.to_string(),
                    target: resolved_subj,
                    is_cc: true,
                });
            }
            true
        }

        // --- VFX presentation ---
        "play vfx" => {
            if !arg.is_empty() {
                queues::push_vfx(VfxCommand::PlayVfx {
                    vfx: arg.to_string(),
                    target: resolved_subj,
                    pos: ctx.self_pos,
                });
            }
            true
        }
        "play targeted vfx" => {
            if !arg.is_empty() {
                let target = thread_target
                    .map(str::to_string)
                    .or_else(|| ctx.effect_target.clone())
                    .or_else(|| ctx.instigator.clone());
                queues::push_vfx(VfxCommand::PlayTargetedVfx {
                    vfx: arg.to_string(),
                    source: resolved_subj,
                    target,
                });
            }
            true
        }
        "stop character vfx" => {
            queues::push_vfx(VfxCommand::StopCharacterVfx {
                vfx: arg.to_string(),
                target: resolved_subj,
            });
            true
        }

        // --- Animation, weapon draw, morphs ---
        "play animation" => {
            if !arg.is_empty() {
                queues::push_anim(AnimCommand::PlayAnimation {
                    anim: arg.to_string(),
                    target: resolved_subj,
                });
            }
            true
        }
        "play class animation" => {
            if !arg.is_empty() {
                queues::push_anim(AnimCommand::PlayClassAnimation {
                    anim: arg.to_string(),
                    target: resolved_subj,
                });
            }
            true
        }
        "play weapontype animation" => {
            if !arg.is_empty() {
                queues::push_anim(AnimCommand::PlayWeaponTypeAnimation {
                    anim: arg.to_string(),
                    target: resolved_subj,
                });
            }
            true
        }
        "queue animation" => {
            if !arg.is_empty() {
                queues::push_anim(AnimCommand::QueueAnimation {
                    anim: arg.to_string(),
                    target: resolved_subj,
                });
            }
            true
        }
        "play appearance" => {
            if !arg.is_empty() {
                queues::push_anim(AnimCommand::PlayAppearance {
                    appearance: arg.to_string(),
                    target: resolved_subj,
                });
            }
            true
        }
        "pop weapon out" => {
            queues::push_anim(AnimCommand::PopWeaponOut {
                target: resolved_subj,
            });
            true
        }
        "pop weapon in" => {
            queues::push_anim(AnimCommand::PopWeaponIn {
                target: resolved_subj,
            });
            true
        }
        "morph apply" => {
            let actor = resolved_subj.as_deref().unwrap_or(actors::PLAYER_ACTOR);
            if !arg.is_empty() {
                actors::set_actor_morph(actor, Some(arg));
                queues::push_anim(AnimCommand::MorphApply {
                    morph: arg.to_string(),
                    target: resolved_subj,
                });
            }
            true
        }
        "morph remove" | "remove active morph" => {
            let actor = resolved_subj.as_deref().unwrap_or(actors::PLAYER_ACTOR);
            actors::set_actor_morph(actor, None);
            queues::push_anim(AnimCommand::MorphRemove {
                morph: arg.to_string(),
                target: resolved_subj,
            });
            true
        }

        // --- Camera shake & overlays ---
        "play camera shake" => {
            let (magnitude, duration) = parse_camera_shake_arg(arg);
            queues::push_camera_shake(CameraShakeCommand {
                magnitude,
                duration,
                target: resolved_subj,
            });
            if let Some(mut cs) = world.get_resource_mut::<viewer::CutsceneState>() {
                cs.shakes.push((magnitude, duration));
            }
            true
        }
        "fade to overlay" => {
            let overlay = opt_str
                .map(str::to_string)
                .unwrap_or_else(|| parse_overlay_arg(arg).0);
            if !overlay.is_empty() {
                queues::update_fade_state(|fs| fs.overlay = Some(overlay));
            }
            true
        }
        "fade from overlay" => {
            queues::update_fade_state(|fs| fs.overlay = None);
            true
        }

        // --- Visibility & World Events ---
        "set visible" => {
            let target = resolved_subj.or_else(|| raw_subj.map(str::to_string));
            if let Some(target) = target {
                let visible = !arg.eq_ignore_ascii_case("false")
                    && !arg.eq_ignore_ascii_case("off")
                    && arg != "0";
                switch_active(world, &target, visible, None, nearest_to(action, ctx));
            }
            true
        }
        "set dyn piece visible" => {
            let target = resolved_subj
                .or_else(|| raw_subj.map(str::to_string))
                .unwrap_or_default();
            if !arg.is_empty() {
                let keys = resolve_matching_placeable_keys(world, &target);
                let mut ps =
                    world.get_resource_or_insert_with(openhero_state::phases::PhaseState::default);
                for key in keys {
                    ps.set_hydra_dyn_piece(key, arg, true);
                }
            }
            true
        }
        "set dyn piece invisible" => {
            let target = resolved_subj
                .or_else(|| raw_subj.map(str::to_string))
                .unwrap_or_default();
            if !arg.is_empty() {
                let keys = resolve_matching_placeable_keys(world, &target);
                let mut ps =
                    world.get_resource_or_insert_with(openhero_state::phases::PhaseState::default);
                for key in keys {
                    ps.set_hydra_dyn_piece(key, arg, false);
                }
            }
            true
        }
        "start dynamic world event" => {
            let tag = if arg.is_empty() {
                resolved_subj.unwrap_or_default()
            } else {
                arg.to_string()
            };
            if !tag.is_empty() {
                world
                    .get_resource_or_insert_with(openhero_state::phases::PhaseState::default)
                    .start_world_event(tag);
            }
            true
        }
        "stop dynamic world event" => {
            let tag = if arg.is_empty() {
                resolved_subj.unwrap_or_default()
            } else {
                arg.to_string()
            };
            if !tag.is_empty() {
                world
                    .get_resource_or_insert_with(openhero_state::phases::PhaseState::default)
                    .stop_world_event(&tag);
            }
            true
        }
        "stop dynamic world events from group" => {
            stop_event_group(world, arg);
            true
        }
        "set all companions status to hidden" => {
            let hidden = !arg.eq_ignore_ascii_case("false")
                && !arg.eq_ignore_ascii_case("off")
                && arg != "0";
            world
                .get_resource_or_insert_with(openhero_state::phases::PhaseState::default)
                .set_companions_hidden(hidden);
            true
        }
        "contact transition" => {
            let target = resolved_subj.as_deref().or(raw_subj).unwrap_or("");
            let status = if arg.is_empty() {
                opt_str.unwrap_or("")
            } else {
                arg
            };
            if !target.is_empty() && !status.is_empty() {
                let show = !status.eq_ignore_ascii_case("hidden")
                    && !status.eq_ignore_ascii_case("locked");
                apply_active_state(world, target, show);
            }
            true
        }

        // --- GUI / HUD / Debug / Broadcast ---
        "show taxi ui" => {
            queues::push_gui(GuiCommand::ShowTaxiUi {
                target: resolved_subj,
                arg: arg.to_string(),
            });
            true
        }
        "show gui dialog" => {
            let dialog = if !arg.is_empty() {
                arg.to_string()
            } else if let Some(s) = opt_str {
                s.to_string()
            } else {
                action
                    .options
                    .string_values
                    .first()
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            };
            queues::push_gui(GuiCommand::ShowGuiDialog {
                dialog,
                target: resolved_subj,
            });
            true
        }
        "open gui" => {
            if !arg.is_empty() {
                queues::push_gui(GuiCommand::OpenGui {
                    gui: arg.to_string(),
                });
            }
            true
        }
        "show tutorial" => {
            if !arg.is_empty() {
                queues::push_gui(GuiCommand::ShowTutorial {
                    tutorial: arg.to_string(),
                });
            }
            true
        }
        "show ability tutorial notification" => {
            if !arg.is_empty() {
                queues::push_gui(GuiCommand::ShowAbilityTutorialNotification {
                    ability: arg.to_string(),
                });
            }
            true
        }
        "show credits" => {
            queues::push_gui(GuiCommand::ShowCredits);
            true
        }
        "show gui info popup" => {
            queues::push_gui(GuiCommand::ShowGuiInfoPopup {
                popup: arg.to_string(),
            });
            true
        }
        "set game option" => {
            let option = match (arg.is_empty(), opt_str) {
                (false, Some(v)) => format!("{arg}={v}"),
                (false, None) => arg.to_string(),
                (true, Some(v)) => v.to_string(),
                (true, None) => String::new(),
            };
            if !option.is_empty() {
                queues::push_gui(GuiCommand::SetGameOption { option });
            }
            true
        }
        "debug broadcast string" => {
            let msg = format!("[Hydra Debug]: {arg}");
            info!("hydra_runner: {msg}");
            queues::push_gui(GuiCommand::DebugBroadcastString {
                message: msg.clone(),
            });
            if let Some(mut game) = world.get_resource_mut::<Game>() {
                game.log.push(msg);
            }
            true
        }
        "broadcast string from player" => {
            let msg = match (arg.is_empty(), opt_str) {
                (false, Some(table)) if arg.chars().all(|c| c.is_ascii_digit()) => {
                    format!("{table}:{arg}")
                }
                (false, _) => arg.to_string(),
                (true, Some(s)) => s.to_string(),
                (true, None) => String::new(),
            };
            if !msg.is_empty() {
                info!("hydra_runner: player broadcast: {msg}");
                crate::hydra_runner::push_system_message(msg.clone());
                queues::push_gui(GuiCommand::BroadcastStringFromPlayer {
                    message: msg.clone(),
                });
                if let Some(mut game) = world.get_resource_mut::<Game>() {
                    game.log.push(msg);
                }
            }
            true
        }

        // --- Companion contacts ---
        "grant companion"
        | "summon companion"
        | "dismiss_companion"
        | "contact add"
        | "contact add at status"
        | "contact set status"
        | "contact summon"
        | "contact summon active"
        | "dismiss companion"
        | "delete companion"
        | "contact modify influence"
        | "contact set influence level"
        | "contact set role"
        | "contact revive" => {
            let contact = opt_str
                .map(str::to_string)
                .or_else(|| resolved_subj.clone())
                .unwrap_or_else(|| arg.to_string());
            actors::update_contact(name_lower, &contact, arg);
            apply_companion_command(world, name_lower, action, &contact, arg);
            queues::push_world(WorldCommand::ContactUpdate {
                op: action.name.clone(),
                contact,
                arg: arg.to_string(),
            });
            true
        }

        "contact grant reaction" => {
            grant_reaction(world, action, opt_str, arg);
            true
        }

        // --- The character's styles, level, rewards and unlocks ---
        "roll loot package" => {
            queues::push_world(WorldCommand::RollLootPackage {
                package: arg.to_string(),
            });
            true
        }
        "unlock additional advanced class" => {
            character_requests::push(CharacterRequest::AddStyle(record_name(world, arg)));
            true
        }
        "mirror advanced class" => {
            character_requests::push(CharacterRequest::MirrorStyle(record_name(world, arg)));
            true
        }
        "set discipline" => {
            character_requests::push(CharacterRequest::SetDiscipline(record_name(world, arg)));
            true
        }
        "reload ability packages" => {
            character_requests::push(CharacterRequest::ReloadAbilities);
            true
        }
        "boost to max level" => {
            match character_requests::boost_level(arg) {
                Some(level) => character_requests::push(CharacterRequest::RaiseLevel(level)),
                None => warn!("hydra_runner: {}: no level is known for {arg}", action.name),
            }
            true
        }
        "prime quest state" => {
            prime_missions(world, arg);
            true
        }
        "grant collection unlock" => {
            character_requests::save_unlock(UnlockKind::Collection, arg, true);
            true
        }
        "grant mount" => {
            character_requests::save_unlock(UnlockKind::Mount, arg, true);
            true
        }
        "grant player flair" => {
            character_requests::save_unlock(UnlockKind::Flair, arg, true);
            true
        }

        // --- Space combat presentation (explicitly typed for future space mode) ---
        "space combat vo line" => {
            queues::push_space(SpaceCommand::VoLine {
                line: arg.to_string(),
            });
            true
        }
        "space combat change spacedust" => {
            queues::push_space(SpaceCommand::ChangeSpacedust {
                arg: arg.to_string(),
            });
            true
        }

        // --- Auxiliary commands ---
        "achievement event" | "space combat encounter" => {
            info!("hydra_runner: auxiliary command {} ({arg})", action.name);
            true
        }

        _ => false,
    }
}

/// The record a command names by its id, which scripts write with or without a
/// sign. A name stands for itself.
fn record_name(world: &World, arg: &str) -> String {
    let id = arg
        .parse::<u64>()
        .ok()
        .or_else(|| arg.parse::<i64>().ok().map(|id| id as u64));
    id.and_then(|id| {
        let install = &world.get_resource::<viewer::SharedInstall>()?.0;
        let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
        catalog.name_by_id(install, id)
    })
    .unwrap_or_else(|| arg.to_string())
}

/// The record that gives each quick travel point's map note by its number, and
/// the map in it that does.
const BIND_POINTS_RECORD: &str = "mpnBindpointsPrototype";
const BIND_POINT_NOTES: u64 = 0x4000_0035_1618_5cf0;

/// The map note record of the quick travel point `number`.
fn note_of_bind_point(record: &fmt_swtor::gom::fields::Fields, number: u64) -> Option<u64> {
    use fmt_swtor::gom::fields::Value;
    let id = |value: &Value| match value {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        Value::Int(id) => Some(*id as u64),
        _ => None,
    };
    let field = record.fields.iter().find(|f| f.id == BIND_POINT_NOTES)?;
    let Value::Map(points) = &field.value else {
        return None;
    };
    let (_, note) = points.iter().find(|(key, _)| id(key) == Some(number))?;
    id(note)
}

/// The `mpn.*` record of the quick travel point a script names. Scripts give its
/// number, and a record's name stands for itself.
fn bind_point_record(world: &World, point: &str) -> Option<String> {
    let point = point.trim();
    if point.starts_with("mpn.") {
        return Some(point.to_string());
    }
    let number = point
        .parse::<u64>()
        .or_else(|_| point.parse::<i64>().map(|n| n as u64))
        .ok()?;
    let note = note_of_bind_point(&read_record(world, BIND_POINTS_RECORD)?, number)?;
    let install = &world.get_resource::<viewer::SharedInstall>()?.0;
    let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
    catalog.name_by_id(install, note)
}

/// The name the map shows for the quick travel point `record`: its note's own
/// text in `area`, else its record's last word. The notes of an area are many,
/// so an answer is remembered.
fn bind_point_name(world: &World, area: &str, record: &str) -> String {
    static KNOWN: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    if let Ok(known) = KNOWN.lock()
        && let Some(name) = known.as_ref().and_then(|k| k.get(record))
    {
        return name.clone();
    }
    let text = || {
        let install = &world.get_resource::<viewer::SharedInstall>()?.0;
        let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
        swtor_world::map_notes::load(install, catalog, area)
            .into_iter()
            .find(|note| note.record.eq_ignore_ascii_case(record))?
            .text
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let name = text().unwrap_or_else(|| swtor_story::travel::format_bind_name(record));
    if let Ok(mut known) = KNOWN.lock() {
        known
            .get_or_insert_default()
            .insert(record.to_string(), name.clone());
    }
    name
}

fn read_record(world: &World, name: &str) -> Option<fmt_swtor::gom::fields::Fields> {
    let install = &world.get_resource::<viewer::SharedInstall>()?.0;
    let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
    catalog.fields_by_name(install, name).ok()
}

/// Carries out `Stop Dynamic World Events From Group`.
fn stop_event_group(world: &mut World, group: &str) {
    let events = group
        .parse::<i64>()
        .ok()
        .zip(read_record(world, script_records::EVENT_GROUPS_RECORD))
        .map(|(id, record)| script_records::events_in_group(&record, id))
        .unwrap_or_default();
    if events.is_empty() {
        warn!("hydra_runner: the game files name no world event in the group {group}");
        return;
    }
    let mut phases = world.get_resource_or_insert_with(openhero_state::phases::PhaseState::default);
    for event in events {
        phases.stop_world_event(&event.to_string());
    }
}

/// Carries out `Contact Grant Reaction`. The reaction pays the contact the
/// command names, or else the companion who is out.
fn grant_reaction(world: &mut World, action: &Action, contact: Option<&str>, reaction: &str) {
    let points = read_record(world, script_records::REACTIONS_RECORD)
        .and_then(|record| script_records::reaction_influence(&record, reaction));
    let who = match contact {
        Some(contact) => resolve_companion_spec_id(world, action, contact, ""),
        None => world
            .get_resource::<Game>()
            .and_then(|g| g.world.companions().summoned_id()),
    };
    let (Some(points), Some(who)) = (points, who) else {
        info!("hydra_runner: the reaction {reaction} pays nobody ({contact:?}, {points:?})");
        return;
    };
    if let Some(mut game) = world.get_resource_mut::<Game>() {
        game.world.quests.add_influence(who, points);
        (openhero_state::hooks().save_quests)(&mut game);
    }
}

/// Carries out `Prime Quest State`. The mission that marks the story before a
/// season as done counts as finished.
fn prime_missions(world: &mut World, season: &str) {
    let marker = season
        .parse::<i64>()
        .ok()
        .zip(read_record(world, script_records::SEASONS_RECORD))
        .and_then(|(season, record)| script_records::season_marker(&record, season));
    let Some(marker) = marker else {
        warn!("hydra_runner: Prime Quest State: the game files name no mission for {season}");
        return;
    };
    if let Some(mut game) = world.get_resource_mut::<Game>()
        && game.world.quests.progress(marker).is_none()
    {
        game.world.quests.finish(marker);
        (openhero_state::hooks().save_quests)(&mut game);
    }
}

/// A command's on or off argument. Anything but `false` and `0` is on.
fn means_on(arg: &str) -> bool {
    !arg.eq_ignore_ascii_case("false") && arg != "0"
}

/// Every id a script gives for a placed volume. A volume's name is its id
/// after a prefix (`wb.4611686018427650020`).
fn volume_ids(term: &swtor_story::hydra::Term) -> Vec<u64> {
    let named = term.name.rsplit('.').next().and_then(parse_gom_id);
    let mut ids: Vec<u64> = term
        .id
        .into_iter()
        .chain(term.compiled_ids.iter().copied())
        .chain(named)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// A string table record's list entry: its number as text, and its string's
/// id in the `.stb` file.
const TABLE_ENTRY_NUMBER: u64 = 0x4000_0000_2d87_e84c;
const TABLE_ENTRY_STRING: u64 = 0x4000_0000_2c1f_e390;

fn table_string_id(value: &fmt_swtor::gom::fields::Value, number: &str) -> Option<u64> {
    use fmt_swtor::gom::fields::Value;
    match value {
        Value::Object(fields) => {
            let at = |id: u64| fields.iter().find(|f| f.id == id).map(|f| &f.value);
            if let (Some(Value::Str(n)), Some(Value::Int(id))) =
                (at(TABLE_ENTRY_NUMBER), at(TABLE_ENTRY_STRING))
                && n.trim() == number
            {
                return Some(*id as u64);
            }
            fields
                .iter()
                .find_map(|f| table_string_id(&f.value, number))
        }
        Value::List(items) => items.iter().find_map(|v| table_string_id(v, number)),
        _ => None,
    }
}

/// The text of a numbered broadcast. `table` is the id of the record that
/// lists the strings (`qst.utility.strings`), and the text is in the file
/// named by the first word of the record's name.
pub fn broadcast_text(world: &World, table: &str, number: &str) -> Option<String> {
    type Known = std::collections::HashMap<(String, String), Option<String>>;
    static KNOWN: std::sync::Mutex<Option<Known>> = std::sync::Mutex::new(None);
    let install = &world.get_resource::<viewer::SharedInstall>()?.0;
    let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
    let key = (table.trim().to_string(), number.trim().to_string());
    if let Ok(known) = KNOWN.lock()
        && let Some(text) = known.as_ref().and_then(|k| k.get(&key))
    {
        return text.clone();
    }
    let read = || {
        let record = key.0.parse::<u64>().ok()?;
        let (name, fields) = catalog.fields_and_name_by_id(install, record).ok()?;
        let id = fields
            .fields
            .iter()
            .find_map(|f| table_string_id(&f.value, &key.1))?;
        let path = fmt_swtor::stb::path("en-us", name.split('.').next()?);
        let bytes = install.read(&path)?.ok()?;
        let entries = fmt_swtor::stb::read_where(&bytes, |e| e >> 32 == id >> 32).ok()?;
        fmt_swtor::stb::exact(&entries, id)
            .first()
            .map(|e| e.text.trim().to_string())
            .filter(|t| !t.is_empty())
    };
    let text = read();
    if let Ok(mut known) = KNOWN.lock() {
        known.get_or_insert_default().insert(key, text.clone());
    }
    text
}

fn parse_gom_id(raw: &str) -> Option<u64> {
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
    trimmed.parse::<u64>().ok()
}

fn resolve_companion_spec_id(
    world: &World,
    action: &Action,
    contact: &str,
    arg: &str,
) -> Option<u64> {
    if let (Some(install), Some(catalog)) = (
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) {
        // A script names the contact (`nco.…`), on the player or on nobody;
        // the roster wants the companion it stands for.
        let subject = action.subject.as_ref().map(|s| s.name.as_str());
        let found = [subject, Some(contact), Some(arg)]
            .into_iter()
            .flatten()
            .filter(|name| name.trim().starts_with("nco."))
            .find_map(|name| {
                swtor_story::companions::companion_of_contact(&install.0, &catalog.0, name)
            });
        if found.is_some() {
            return found;
        }
    }
    if let Some(id) = action.subject.as_ref().and_then(|s| s.id) {
        return Some(id);
    }
    if let Some(id) = parse_gom_id(contact).or_else(|| parse_gom_id(arg)) {
        return Some(id);
    }
    let install = world.get_resource::<viewer::SharedInstall>()?;
    let catalog = world.get_resource::<viewer::SharedCatalog>()?;
    [contact, arg]
        .into_iter()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .find_map(|name| catalog.0.id_by_name(&install.0, name))
}

/// Whether the player can call a contact that has `status`, which is a
/// `cntAllianceStatus` name or its last word. No script uses the other names
/// (such as Alert), and they leave the contact callable.
fn status_can_be_called(status: &str) -> bool {
    let status = status.trim().to_ascii_lowercase();
    let word = status.strip_prefix("cntalliancestatus_").unwrap_or(&status);
    !matches!(
        word,
        "hidden" | "unavailable" | "known" | "dead" | "joined" | "locked" | "0"
    )
}

fn apply_companion_command(
    world: &mut World,
    op_lower: &str,
    action: &Action,
    contact: &str,
    arg: &str,
) {
    let spec_id = resolve_companion_spec_id(world, action, contact, arg);
    if let Some(id) = spec_id {
        match op_lower {
            "contact add at status" | "contact set status" => {
                conditions::set_contact_status(id, arg);
            }
            // These make a status that was set before untrue.
            "grant companion" | "contact add" | "contact revive" | "delete companion" => {
                conditions::set_contact_status(id, "");
            }
            _ => {}
        }
    }
    info!("hydra_runner: {op_lower} {contact} {arg}: companion {spec_id:x?}");
    let Some(mut game) = world.get_resource_mut::<Game>() else {
        return;
    };
    let mut changed = false;
    match op_lower {
        "grant companion" | "contact add" => {
            if let Some(id) = spec_id {
                game.world.companions_mut().grant(id);
                changed = true;
            }
        }
        "summon companion" | "contact summon" | "contact summon active" => {
            if let Some(id) = spec_id {
                changed = game.world.companions_mut().summon_by_script(id);
            }
        }
        "dismiss_companion" | "dismiss companion" => {
            changed = match spec_id {
                Some(id) => game.world.companions_mut().dismiss_id(id),
                None => game.world.companions_mut().dismiss().is_some(),
            };
        }
        "delete companion" => {
            if let Some(id) = spec_id {
                changed = game.world.companions_mut().remove(id).is_some();
            }
        }
        // The influence is kept whatever the status is. A locked entry counts
        // as a lost companion, so only the command that adds a contact makes one
        // for a companion the player never had.
        "contact add at status" | "contact set status" | "contact revive" => {
            if let Some(id) = spec_id {
                let roster = game.world.companions_mut();
                let callable = status_can_be_called(arg);
                if callable || op_lower == "contact add at status" || roster.get(id).is_some() {
                    roster.set_unlocked(id, callable);
                    changed = true;
                }
            }
        }
        "contact modify influence" => {
            if let (Some(id), Ok(delta)) = (spec_id, arg.parse::<i64>()) {
                game.world.companions_mut().add_influence(id, delta);
                changed = true;
            }
        }
        "contact set influence level" => {
            if let (Some(id), Ok(val)) = (spec_id, arg.parse::<i64>()) {
                changed = game.world.companions_mut().set_influence(id, val);
            }
        }
        "contact set role" => {
            if let (Some(id), Some(role)) = (spec_id, sim::companions::CompanionRole::parse(arg)) {
                changed = game.world.companions_mut().set_role(id, role);
            }
        }
        _ => {}
    }
    if changed {
        (openhero_state::hooks().save_quests)(&mut game);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_story::hydra::Term;

    const KIRA: u64 = 0xe000_1111_2222_3333;
    const T7: u64 = 0xe000_4444_5555_6666;

    fn make_action(name: &str, id: Option<u64>, arg: &str) -> Action {
        Action {
            name: name.to_string(),
            subject: id.map(|id| Term {
                name: format!("{id:016x}"),
                id: Some(id),
                ..Default::default()
            }),
            arg: arg.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn grant_summon_and_dismiss_companion_commands() {
        let mut world = World::new();
        world.insert_resource(crate::config::new_game(false));
        let ctx = ActorContext::default();

        // Grant Kira.
        let grant_kira = make_action("Grant Companion", Some(KIRA), "");
        assert!(dispatch_command(
            &mut world,
            &grant_kira,
            "grant companion",
            &ctx,
            None,
            None,
            ""
        ));
        assert!(
            world
                .resource::<Game>()
                .world
                .companions()
                .is_unlocked(KIRA)
        );

        // Summon Kira.
        let summon_kira = make_action("Summon Companion", Some(KIRA), "");
        assert!(dispatch_command(
            &mut world,
            &summon_kira,
            "summon companion",
            &ctx,
            None,
            None,
            ""
        ));
        assert_eq!(
            world.resource::<Game>().world.companions().summoned_id(),
            Some(KIRA)
        );

        // Grant and summon T7 -> Kira is dismissed.
        let grant_t7 = make_action("Grant Companion", Some(T7), "");
        dispatch_command(
            &mut world,
            &grant_t7,
            "grant companion",
            &ctx,
            None,
            None,
            "",
        );
        let summon_t7 = make_action("Summon Companion", Some(T7), "");
        dispatch_command(
            &mut world,
            &summon_t7,
            "summon companion",
            &ctx,
            None,
            None,
            "",
        );
        assert_eq!(
            world.resource::<Game>().world.companions().summoned_id(),
            Some(T7)
        );

        // dismiss_companion clears the active companion.
        let dismiss = make_action("dismiss_companion", None, "");
        assert!(dispatch_command(
            &mut world,
            &dismiss,
            "dismiss_companion",
            &ctx,
            None,
            None,
            ""
        ));
        assert_eq!(
            world.resource::<Game>().world.companions().summoned_id(),
            None
        );
    }

    /// Runs one command whose subject is the placed or named actor `subject`.
    fn run_on(world: &mut World, name: &str, subject: Option<&str>, arg: &str) {
        let action = Action {
            name: name.into(),
            subject: subject.map(|s| Term {
                name: s.into(),
                ..Default::default()
            }),
            arg: arg.into(),
            ..Default::default()
        };
        assert!(
            dispatch_command(
                world,
                &action,
                &name.to_ascii_lowercase(),
                &ActorContext::default(),
                None,
                Some("hyd.test.travel"),
                ""
            ),
            "{name} has no handler"
        );
    }

    /// A world with three captives of one record, each in a cage of its own.
    fn captives(world: &mut World) -> [[f32; 3]; 3] {
        let cages = [[10.0, 0.0, 0.0], [50.0, 0.0, 0.0], [90.0, 0.0, 0.0]];
        let mut game = crate::config::new_game(false);
        game.npcs = cages
            .iter()
            .map(|at| viewer::Npc {
                name: "captive".into(),
                record: "spn.test.captive".into(),
                position: viewer::from_bevy(Vec3::from(*at) + Vec3::X * 0.3)
                    .map(|x| x.round() as i32),
                conversation: None,
                screen_name: None,
                phased_out: false,
                vendor_packages: vec![],
                vendor_repair: false,
                encounter: None,
                stands: None,
            })
            .collect();
        world.insert_resource(game);
        cages
    }

    /// The action a script takes on every captive the scope lets it reach.
    fn free(scope: SearchScope) -> Action {
        Action {
            name: "Set Active".into(),
            arg: "false".into(),
            subject: Some(Term {
                name: "spn.test.captive".into(),
                search_scope: Some(scope),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn cage_at(at: [f32; 3]) -> ActorContext {
        ActorContext {
            object_self: Some("plc.test.cage".into()),
            self_pos: Some(at),
            ..Default::default()
        }
    }

    fn freed(world: &World) -> Vec<bool> {
        let overlay = &world.resource::<openhero_state::phases::PhaseState>().0;
        world
            .resource::<Game>()
            .npcs
            .iter()
            .map(|npc| {
                let input = swtor_story::phases::VisibilityInput {
                    record: &npc.record,
                    place: Some(npc.position),
                    default_visible: true,
                    ..Default::default()
                };
                let rules = swtor_story::phases::PhaseRuleTable::default();
                !swtor_story::phases::resolve_visibility(&input, overlay, &rules).visible
            })
            .collect()
    }

    #[test]
    fn each_cage_frees_the_captive_that_stands_in_it() {
        let mut world = World::new();
        let cages = captives(&mut world);
        let action = free(SearchScope::TagNearest);
        let open = |world: &mut World, at| {
            let near = nearest_to(&action, &cage_at(at));
            assert_eq!(near, Some(at));
            switch_active(world, "spn.test.captive", false, None, near);
        };
        open(&mut world, cages[1]);
        assert_eq!(freed(&world), [false, true, false]);
        // The next one frees its own, and using a cage twice changes nothing.
        open(&mut world, cages[0]);
        open(&mut world, cages[1]);
        assert_eq!(freed(&world), [true, true, false]);
    }

    /// The members of one placed group are not copies of each other.
    #[test]
    fn the_nearest_group_comes_with_all_its_members() {
        let mut world = World::new();
        let cages = captives(&mut world);
        let group = |world: &mut World, encounters: [u64; 3]| {
            let mut game = world.resource_mut::<Game>();
            for (npc, encounter) in game.npcs.iter_mut().zip(encounters) {
                npc.encounter = Some(encounter);
            }
        };
        group(&mut world, [1, 1, 2]);
        switch_active(&mut world, "spn.test.captive", false, None, Some(cages[0]));
        assert_eq!(freed(&world), [true, true, false]);

        // A group that is placed once comes as a whole.
        let mut world = World::new();
        captives(&mut world);
        group(&mut world, [7, 7, 7]);
        switch_active(&mut world, "spn.test.captive", false, None, Some(cages[0]));
        assert_eq!(freed(&world), [true, true, true]);
    }

    #[test]
    fn a_script_for_the_whole_group_reaches_every_copy() {
        let mut world = World::new();
        let cages = captives(&mut world);
        // The toolbox asks for all of them.
        let all = nearest_to(&free(SearchScope::TagAll), &cage_at(cages[0]));
        assert_eq!(all, None);
        // A volume's script has a place too, but it is no object's own script.
        let volume = ActorContext {
            object_self: Some("hyd.test.trigger".into()),
            self_pos: Some(cages[0]),
            ..Default::default()
        };
        assert_eq!(nearest_to(&free(SearchScope::TagNearest), &volume), None);
        switch_active(&mut world, "spn.test.captive", false, None, all);
        assert_eq!(freed(&world), [true, true, true]);
    }

    #[test]
    fn a_mission_command_waits_until_the_missions_are_read() {
        const QUEST: u64 = 0xe000_0000_0000_00a1;
        let _guard = crate::hydra_runner::test_guard();
        let (send, waiting) = std::sync::mpsc::channel();
        let mut world = World::new();
        world.insert_resource(crate::config::new_game(false));
        world.insert_resource(crate::QuestIndex {
            pending: Some(Mutex::new(waiting)),
            ..Default::default()
        });
        world.resource_mut::<Game>().world.quests.take(QUEST);
        let held = |world: &World| {
            let log = &world.resource::<Game>().world.quests;
            log.progress(QUEST).is_some()
        };
        apply_quest_lifecycle(&mut world, "set quest removed", "qst.a");
        run_waiting_mission_commands(&mut world);
        assert!(held(&world), "the list is not read yet");
        let mission = swtor_story::quests::Mission {
            id: QUEST,
            name: "qst.a".into(),
            ..Default::default()
        };
        assert!(
            send.send(swtor_story::quests::Missions::from_list(vec![mission]))
                .is_ok()
        );
        run_waiting_mission_commands(&mut world);
        assert!(!held(&world));
        assert!(WAITING_FOR_MISSIONS.lock().unwrap().is_empty());
    }

    #[test]
    fn a_quick_travel_point_is_found_by_its_number() {
        use fmt_swtor::gom::fields::{Field, Fields, Value};
        const POINT: u64 = 12_653_505_796_708_696_167;
        let record = Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: vec![Field {
                id: BIND_POINT_NOTES,
                kind: 0,
                value: Value::Map(vec![(Value::Ref(POINT), Value::Ref(0xe000_0000_0000_00b2))]),
            }],
        };
        assert_eq!(
            note_of_bind_point(&record, POINT),
            Some(0xe000_0000_0000_00b2)
        );
        assert_eq!(note_of_bind_point(&record, 7), None);

        // A number nothing resolves is left out.
        let _guard = crate::hydra_runner::test_guard();
        let _ = travel_requests::take_binds();
        run_on(&mut World::new(), "Discover Bindpoint", None, "7");
        assert!(travel_requests::take_binds().is_empty());
    }

    #[test]
    fn the_install_names_the_quick_travel_points() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let _guard = crate::hydra_runner::test_guard();
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let mut world = World::new();
        world.insert_resource(viewer::SharedInstall(Arc::new(install)));
        world.insert_resource(viewer::SharedCatalog(Arc::new(catalog)));
        let _ = travel_requests::take_binds();
        run_on(
            &mut world,
            "Discover Bindpoint",
            None,
            "12653505796708696167",
        );
        assert_eq!(
            travel_requests::take_binds(),
            [BindRequest::Discover(
                "mpn.location.alderaan.hearth_stone.hearth_stone_emp_hub1_poi02".into()
            )]
        );
        let _ = queues::take_gui_commands();
    }

    #[test]
    fn taxi_and_bind_commands_reach_their_queues() {
        let _guard = crate::hydra_runner::test_guard();
        let mut world = World::new();
        let _ = travel_requests::take_rides();
        let _ = travel_requests::take_terminal_changes();
        let _ = travel_requests::take_binds();
        run_on(&mut world, "Take Taxi Route", None, "tax.a;tax.b");
        run_on(&mut world, "Queue Taxi Route", None, "tax.b;tax.c");
        run_on(&mut world, "Lock Taxi Destination", None, "tax.d");
        run_on(&mut world, "Unlock Taxi Destination", None, "tax.d");
        run_on(&mut world, "Discover Bindpoint", None, "mpn.a");
        run_on(&mut world, "Bind to Mapnote", None, "mpn.b");
        run_on(&mut world, "Force Bind to Mapnote", None, "mpn.c");
        assert_eq!(
            travel_requests::take_rides(),
            [
                TaxiRequest::Take {
                    from: "tax.a".into(),
                    to: "tax.b".into()
                },
                TaxiRequest::Queue {
                    from: "tax.b".into(),
                    to: "tax.c".into()
                },
            ]
        );
        assert_eq!(
            travel_requests::take_terminal_changes(),
            [
                TaxiRequest::Lock("tax.d".into()),
                TaxiRequest::Unlock("tax.d".into())
            ]
        );
        assert_eq!(
            travel_requests::take_binds(),
            [
                BindRequest::Discover("mpn.a".into()),
                BindRequest::Bind("mpn.b".into()),
                BindRequest::Bind("mpn.c".into())
            ]
        );
        let _ = queues::take_gui_commands();
    }

    #[test]
    fn leash_medical_center_and_volume_commands_reach_the_world_queue() {
        let _guard = crate::hydra_runner::test_guard();
        let mut world = World::new();
        let _ = queues::take_world_commands();
        run_on(&mut world, "Force Leash", Some("npc.a.leader"), "");
        run_on(
            &mut world,
            "Set MedCenter Enable",
            Some("spn.a.med"),
            "false",
        );
        run_on(&mut world, "Jump to Medcenter", None, "");
        run_on(
            &mut world,
            "Toggle Exhaustion Volume",
            Some("wb.4611686018427650020"),
            "true",
        );
        assert_eq!(
            queues::take_world_commands(),
            [
                WorldCommand::ForceLeash {
                    target: "npc.a.leader".into()
                },
                WorldCommand::SetMedCenterEnable {
                    spawner: "spn.a.med".into(),
                    enabled: false
                },
                WorldCommand::JumpToMedcenter,
                WorldCommand::ToggleExhaustionVolume {
                    volumes: vec![4611686018427650020],
                    on: true
                },
            ]
        );
    }

    #[test]
    fn a_contact_status_decides_whether_the_player_can_call_the_companion() {
        let _guard = crate::hydra_runner::test_guard();
        let mut world = World::new();
        world.insert_resource(crate::config::new_game(false));
        let mut run = |name: &str, had: bool, status: &str| {
            let mut roster = sim::companions::CompanionRoster::default();
            if had {
                roster.grant(KIRA);
                roster.set_influence(KIRA, 700);
            }
            *world.resource_mut::<Game>().world.companions_mut() = roster;
            let action = make_action(name, Some(KIRA), status);
            assert!(dispatch_command(
                &mut world,
                &action,
                &name.to_ascii_lowercase(),
                &ActorContext::default(),
                None,
                None,
                ""
            ));
            let roster = world.resource::<Game>().world.companions();
            roster.get(KIRA).map(|c| (c.unlocked, c.influence))
        };
        let callable = [
            "cntAllianceStatus_Summonable",
            "cntAllianceStatus_Guest",
            "Summonable",
        ];
        let not_callable = [
            "cntAllianceStatus_Hidden",
            "cntAllianceStatus_Unavailable",
            "cntAllianceStatus_Known",
            "cntAllianceStatus_Dead",
            "cntAllianceStatus_Joined",
            "hidden",
            "locked",
            "0",
        ];
        for name in [
            "Contact Set Status",
            "Contact Add At Status",
            "Contact Revive",
        ] {
            for status in callable {
                assert_eq!(run(name, true, status), Some((true, 700)), "{name}");
                assert_eq!(run(name, false, status), Some((true, 0)), "{name}");
            }
            for status in not_callable {
                assert_eq!(
                    run(name, true, status),
                    Some((false, 700)),
                    "{name} {status}"
                );
                // Only the command that adds a contact may bring a new one.
                let added = (name == "Contact Add At Status").then_some((false, 0));
                assert_eq!(run(name, false, status), added, "{name} {status}");
            }
        }
        let _ = queues::take_world_commands();
    }

    /// Several missions add a contact as Known, set its influence and summon it.
    #[test]
    fn a_script_summons_a_contact_that_the_player_cannot_call() {
        let _guard = crate::hydra_runner::test_guard();
        let mut world = World::new();
        world.insert_resource(crate::config::new_game(false));
        for (name, arg) in [
            ("Contact Add At Status", "cntAllianceStatus_Known"),
            ("Contact Set Influence Level", "25"),
            ("Contact Summon", ""),
        ] {
            assert!(dispatch_command(
                &mut world,
                &make_action(name, Some(KIRA), arg),
                &name.to_ascii_lowercase(),
                &ActorContext::default(),
                None,
                None,
                ""
            ));
        }
        let roster = world.resource::<Game>().world.companions();
        assert_eq!(roster.summoned_id(), Some(KIRA));
        let kira = roster.get(KIRA).unwrap();
        assert_eq!((kira.unlocked, kira.influence), (false, 25));
        let _ = queues::take_world_commands();
    }

    #[test]
    fn character_commands_reach_their_queue() {
        let _guard = crate::hydra_runner::test_guard();
        let mut world = World::new();
        let me = (openhero_state::hooks().current_toon)();
        let _ = character_requests::take(me);
        let _ = queues::take_world_commands();
        for (name, arg) in [
            (
                "Unlock Additional Advanced Class",
                "class.pc.advanced.sorcerer",
            ),
            ("Mirror Advanced Class", "class.pc.advanced.guardian"),
            ("Set Discipline", "dis.guardian.vigilance"),
            ("Reload Ability Packages", ""),
            ("Boost To Max Level", "chrInGameBoost_Six"),
            ("Boost To Max Level", "chrInGameBoost_One"),
            ("Roll Loot Package", "5279214163414692802"),
        ] {
            run_on(&mut world, name, Some("INSTIGATOR"), arg);
        }
        assert_eq!(
            character_requests::take(me),
            [
                CharacterRequest::AddStyle("class.pc.advanced.sorcerer".into()),
                CharacterRequest::MirrorStyle("class.pc.advanced.guardian".into()),
                CharacterRequest::SetDiscipline("dis.guardian.vigilance".into()),
                CharacterRequest::ReloadAbilities,
                CharacterRequest::RaiseLevel(80),
            ]
        );
        assert_eq!(
            queues::take_world_commands(),
            [WorldCommand::RollLootPackage {
                package: "5279214163414692802".into()
            }]
        );
    }

    #[test]
    fn an_owner_set_by_a_script_is_who_its_actor_belongs_to() {
        let _guard = crate::hydra_runner::test_guard();
        actors::clear_all_registries();
        let mut world = World::new();
        let ctx = ActorContext {
            instigator: Some("npc.a.scout".into()),
            ..Default::default()
        };
        let owner = || resolve_actor(Some("INSTIGATOR OWNER"), &ctx, None);
        assert_eq!(owner().as_deref(), Some(actors::PLAYER_ACTOR));
        run_on(&mut world, "Set Owner", Some("npc.a.scout"), "npc.a.leader");
        assert_eq!(owner().as_deref(), Some("npc.a.leader"));
        actors::clear_all_registries();
    }

    /// Without the game files, or without anyone to pay, these commands change
    /// nothing and do not fail.
    #[test]
    fn commands_that_read_records_do_nothing_without_them() {
        let _guard = crate::hydra_runner::test_guard();
        let mut world = World::new();
        world.insert_resource(crate::config::new_game(false));
        let before = world.resource::<Game>().world.quests.to_text();
        run_on(
            &mut world,
            "Stop Dynamic World Events From Group",
            None,
            "7",
        );
        run_on(&mut world, "Contact Grant Reaction", None, "a_reaction");
        run_on(&mut world, "Prime Quest State", None, "3");
        run_on(&mut world, "Fail Absent Owners", None, "qst.a");
        run_on(&mut world, "Wait For Owner", None, "30");
        assert_eq!(world.resource::<Game>().world.quests.to_text(), before);
    }

    #[test]
    fn a_numbered_string_is_found_in_its_table() {
        use fmt_swtor::gom::fields::{Field, Value};
        let field = |id: u64, value: Value| Field { id, kind: 0, value };
        let entry = |number: &str, id: i64| {
            Value::Object(vec![
                field(TABLE_ENTRY_STRING, Value::Int(id)),
                field(TABLE_ENTRY_NUMBER, Value::Str(number.into())),
            ])
        };
        let list = Value::List(vec![entry("217", 70), entry("218", 71)]);
        assert_eq!(table_string_id(&list, "218"), Some(71));
        assert_eq!(table_string_id(&list, "1"), None);
    }
}
