//! Execution helpers for Hydra state and presentation commands.

use bevy::prelude::*;
use swtor_story::hydra::Action;

use super::actors::{self, resolve_actor, resolve_actor_with_key, target_matches};
use super::conditions;
use super::queues::{
    self, ActorContext, AnimCommand, AudioCommand, CameraShakeCommand, GuiCommand, MovementCommand,
    SpaceCommand, VfxCommand, WorldCommand,
};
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

/// Parses an item count from an argument or option string (default 1).
pub fn parse_item_count(raw_opt: Option<&str>) -> i32 {
    raw_opt
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(1)
}

/// Applies `Set Quest Granted`, `Set Quest Failed`, or `Set Quest Removed`.
pub fn apply_quest_lifecycle(world: &mut World, op: &str, arg: &str) {
    let quest_fqn = arg.trim();
    if quest_fqn.is_empty() || !world.contains_resource::<crate::QuestIndex>() {
        return;
    }
    world.resource_scope(|world, mut index: Mut<crate::QuestIndex>| {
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
            "set quest failed" | "set quest removed" => {
                game.world.quests.abandon(mission.id);
                let verb = if op == "set quest failed" {
                    "failed"
                } else {
                    "removed"
                };
                game.log
                    .push(format!("mission {}: {verb}", mission.label()));
                (openhero_state::hooks().save_quests)(&mut game);
            }
            _ => {}
        }
    });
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
        if let Some(id) = subject.id
            && subject.name.starts_with("qst.")
            && let Some(mut game) = world.get_resource_mut::<Game>()
        {
            let quest = swtor_story::talk::quest_of_variable(id);
            let cur = game.world.quests.variable(quest, id).unwrap_or(0);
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
    info!("hydra_runner: set active={active} on {target} ({count} records in PhaseState)");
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
    _script_name: Option<&str>,
    area: &str,
) -> bool {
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
        "give items" => {
            let item = if arg.is_empty() {
                resolved_subj.clone().unwrap_or_default()
            } else {
                arg.to_string()
            };
            let count = action
                .options
                .first_int()
                .map(|n| n as i32)
                .filter(|&n| n > 0)
                .unwrap_or_else(|| parse_item_count(opt_str));
            if !item.is_empty() {
                queues::push_world(WorldCommand::GiveItems {
                    item,
                    count,
                    is_quest_item: false,
                    target: resolved_subj,
                });
            }
            true
        }
        "take items" => {
            let item = if arg.is_empty() {
                resolved_subj.clone().unwrap_or_default()
            } else {
                arg.to_string()
            };
            let count = action
                .options
                .first_int()
                .map(|n| n as i32)
                .filter(|&n| n > 0)
                .unwrap_or_else(|| parse_item_count(opt_str));
            if !item.is_empty() {
                queues::push_world(WorldCommand::TakeItems {
                    item,
                    count,
                    is_quest_item: false,
                    target: resolved_subj,
                });
            }
            true
        }
        "give quest item" => {
            let item = if arg.is_empty() {
                resolved_subj.clone().unwrap_or_default()
            } else {
                arg.to_string()
            };
            if !item.is_empty() {
                actors::add_quest_item(&item, 1);
                queues::push_world(WorldCommand::GiveItems {
                    item,
                    count: 1,
                    is_quest_item: true,
                    target: resolved_subj,
                });
            }
            true
        }
        "take quest item" => {
            let item = if arg.is_empty() {
                resolved_subj.clone().unwrap_or_default()
            } else {
                arg.to_string()
            };
            if !item.is_empty() {
                actors::remove_quest_item(&item, 1);
                queues::push_world(WorldCommand::TakeItems {
                    item,
                    count: 1,
                    is_quest_item: true,
                    target: resolved_subj,
                });
            }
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
                apply_active_state_owned(world, target, true, owner_id);
                queues::push_world(WorldCommand::SetActiveAndOwned {
                    target: target.to_string(),
                    owner,
                });
            }
            true
        }

        // --- Travel, map, codex, titles ---
        "forbid quick travel" => {
            let forbid = !arg.eq_ignore_ascii_case("false") && arg != "0";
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
            if !bp.is_empty() {
                actors::record_bindpoint(&bp);
                queues::push_gui(GuiCommand::DiscoverBindpoint { bindpoint: bp });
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
                actors::record_unlocked_taxi(&term);
                queues::push_gui(GuiCommand::UnlockTaxiDestination { terminal: term });
            }
            true
        }
        "set area explored" => {
            let region = if arg.is_empty() {
                area.to_string()
            } else {
                arg.to_string()
            };
            actors::record_area_explored(&region, true);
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
            actors::record_area_explored(&region, false);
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
                actors::record_title(arg);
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
                apply_active_state(world, &target, visible);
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
        | "contact set role" => {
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
        "disable wnkavator"
        | "achievement event"
        | "send mail"
        | "take taxi route"
        | "queue taxi route"
        | "unlock additional advanced class"
        | "space combat encounter"
        | "force leash"
        | "set medcenter enable"
        | "toggle exhaustion volume"
        | "wait for owner"
        | "roll loot package"
        | "set owner" => {
            info!("hydra_runner: auxiliary command {} ({arg})", action.name);
            true
        }

        _ => false,
    }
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

fn apply_companion_command(
    world: &mut World,
    op_lower: &str,
    action: &Action,
    contact: &str,
    arg: &str,
) {
    let spec_id = resolve_companion_spec_id(world, action, contact, arg);
    info!("hydra_runner: {op_lower} {contact} {arg}: companion {spec_id:x?}");
    let Some(mut game) = world.get_resource_mut::<Game>() else {
        return;
    };
    let mut changed = false;
    match op_lower {
        "grant companion" | "contact add" | "contact add at status" => {
            if let Some(id) = spec_id {
                game.world.companions_mut().grant(id);
                changed = true;
            }
        }
        "summon companion" | "contact summon" | "contact summon active" => {
            if let Some(id) = spec_id {
                changed = game.world.companions_mut().summon(id);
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
        "contact set status" => {
            if let Some(id) = spec_id {
                let unlocked = !arg.eq_ignore_ascii_case("locked") && arg != "0";
                game.world.companions_mut().set_unlocked(id, unlocked);
                changed = true;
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
}
