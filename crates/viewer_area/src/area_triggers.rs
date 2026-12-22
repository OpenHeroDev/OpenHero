//! "Go to a place" tasks: the area's trigger volumes and the scripts they
//! run (`swtor_story::hydra`). Walking into a volume whose script's "On
//! Enter" sets the quest variable a held mission's current task waits on
//! does that task, and plays the conversation the script plays with it
//! (Vemrin stopping the Sith Warrior in the hallway).
//!
//! Some volumes the scripts were written for are not in the area's rooms
//! (Arm Yourself's `trig_vemrin_forceconvo`); the server places those. For
//! a waiting task none of the area's volumes can do, the mission's own
//! scripts that would do it are read, and the place is taken from them:
//! where the one their conversation is with stands, else the spawner the
//! task marks on the map.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use fmt_swtor::gom::fields::Value;
use swtor_story::hydra::{self, Script, Trigger};
use swtor_story::quests::MapTarget;

use crate::{Game, QuestIndex};

/// How near the player must come to the place of a volume the area lacks
/// (an estimate: a hallway volume's reach).
const STAND_IN_REACH_M: f32 = 10.0;
/// `phsConditionalHydraScript` on `phs.*` GOM records.
const PHS_CONDITIONAL_HYDRA_SCRIPT: u64 = 0x4000_000a_4e63_e81d;
/// Height of spawned glowing phase-door curtains in metres.
const PHASE_DOOR_HEIGHT_M: f32 = 4.0;

#[derive(Debug, Clone, PartialEq)]
struct PhaseGateway {
    name: String,
    dest_area: String,
    centre: [f32; 3],
    half: [f32; 3],
    yaw_rad: f32,
    door_y: f32,
}

impl PhaseGateway {
    fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| (p[i] - self.centre[i]).abs() <= self.half[i])
    }
}

#[derive(Default)]
pub struct Triggers {
    area: String,
    volumes: Vec<(Trigger, Script)>,
    /// The volumes the player stands in.
    inside: HashSet<usize>,
    /// Previous player position (metres, Bevy space) for segment-sweep tests.
    prev_player_pos: Option<[f32; 3]>,
    /// Volumes each NPC currently stands in (keyed by NPC record/name).
    npc_inside: HashMap<String, HashSet<usize>>,
    /// Previous NPC positions for segment-sweep tests.
    prev_npc_pos: HashMap<String, [f32; 3]>,
    /// Cooldown deadlines (elapsed area seconds) keyed by `(volume_idx, event_name, scope_key)`.
    cooldowns: HashMap<(usize, String, String), f32>,
    /// Elapsed seconds in the current area for trigger cooldowns and heartbeats.
    area_clock: f32,
    /// Accumulated seconds toward the next 1.0 s heartbeat tick (cadence explicitly inferred per HYDRA-PARITY-SPEC §8).
    heartbeat_accum: f32,
    /// Whether `On Phase Needs Continue` has fired for the current area.
    phase_continue_fired: bool,
    /// Cross-area phase gateway volumes and their destinations.
    gateways: Vec<PhaseGateway>,
    /// The gateway volumes the player stands in.
    inside_gateways: HashSet<usize>,
    /// Seeded on the first tick after area load so spawning inside a gateway does not loop.
    gateways_seeded: bool,
    /// Area id for which `grant_entered_area_quests` has already run.
    area_quests_checked: String,
    /// The scripts of a mission's folder that set each of its variables,
    /// read once per (quest, variable).
    scripts_for: HashMap<(String, String), Vec<Script>>,
    /// The (quest, variable) pairs done by a stand-in place at this log.
    fired: HashSet<(String, String)>,
    /// Each held mission's phase scripts that run as the phase spins up,
    /// read once per mission.
    spinups: HashMap<String, Vec<Script>>,
    /// Area-level phase scripts (`phsConditionalHydraScript` and
    /// `hyd.<area_or_phase_prefix>.*` phase controllers), discovered once per area.
    area_spinups: Option<Vec<Script>>,
    /// Those that played or fired, while their conditions still hold.
    spun: HashSet<String>,
}

/// Bounded heartbeat cadence in seconds for `On Heartbeat` and
/// `On GlobalHeartbeat` (explicitly inferred per `docs/HYDRA-PARITY-SPEC.md` §8).
const HEARTBEAT_INTERVAL_S: f32 = 1.0;

fn script_has_trigger_actions(script: &Script) -> bool {
    [
        "On Enter",
        "On Exit",
        "On Spinup",
        "On Heartbeat",
        "On GlobalHeartbeat",
        "On Phase Needs Continue",
    ]
    .iter()
    .any(|ev| script.event_named(ev).is_some_and(|e| !e.actions.is_empty()))
}

/// Checks and records `hydTriggerBlock` cooldown for `(volume_idx, event_name, actor)`.
/// Returns `true` when the trigger is ready to fire.
fn trigger_ready_and_arm(
    cooldowns: &mut HashMap<(usize, String, String), f32>,
    volume_idx: usize,
    event: &hydra::Event,
    actor: &str,
    now: f32,
) -> bool {
    let Some(tb) = event.trigger.as_ref() else {
        return true;
    };
    if !tb.reactivate_after_timer || tb.reactivate_time <= 0.0 {
        return true;
    }
    let scope_key = match tb.deactivate_for {
        hydra::DeactivateFor::Instigator => actor.to_ascii_lowercase(),
        hydra::DeactivateFor::Group => "group".to_string(),
        hydra::DeactivateFor::Everyone | hydra::DeactivateFor::Uninitialized | hydra::DeactivateFor::Other(_) => {
            if tb.deactivate_for_instigator_only {
                actor.to_ascii_lowercase()
            } else {
                "everyone".to_string()
            }
        }
    };
    let key = (volume_idx, event.name.to_ascii_lowercase(), scope_key);
    if cooldowns.get(&key).is_some_and(|&deadline| now < deadline) {
        return false;
    }
    cooldowns.insert(key, now + tb.reactivate_time);
    true
}

fn is_conversation_action(a: &hydra::Action) -> bool {
    (a.name.contains("Conversation") || a.name.eq_ignore_ascii_case("Play Transmission"))
        && a.arg.starts_with("cnv.")
}

#[derive(Default)]
struct VolumeOutcome {
    waited_hooks: Vec<(String, String)>,
    conversations: Vec<String>,
    enqueue_actions: Vec<hydra::Action>,
}

fn evaluate_volume_event(
    script: &Script,
    event_name: &str,
    log: &sim::quests::Log,
    missions: &swtor_story::quests::Missions,
    republic: Option<bool>,
    talk_open: bool,
) -> VolumeOutcome {
    let Some(event) = script.event_named(event_name) else {
        return VolumeOutcome::default();
    };
    let Some(group) = crate::hydra_runner::select_group(script, event, log, republic) else {
        return VolumeOutcome::default();
    };
    let waited_hooks: Vec<(String, String)> = group
        .sets()
        .into_iter()
        .filter(|(quest, variable)| missions.waits_on_hook(log, quest, variable))
        .collect();
    let explicit_true = crate::hydra_runner::eval_group(group, |c| {
        crate::hydra_runner::test_for_player(script, c, log, republic)
    }) == Some(true);
    let all_quests_held = !group.conditions.is_empty()
        && group.conditions.iter().all(|c| {
            c.subject
                .as_ref()
                .and_then(|t| hydra::split_variable(&t.name))
                .and_then(|(quest, _)| missions.find(&quest))
                .is_some_and(|m| matches!(log.progress(m.id), Some(sim::quests::Progress::At(_))))
        });
    let allow_conversations =
        !talk_open && (!waited_hooks.is_empty() || (explicit_true && all_quests_held));
    let conversations = if allow_conversations {
        group
            .actions
            .iter()
            .filter(|a| is_conversation_action(a))
            .map(|a| a.arg.clone())
            .collect()
    } else {
        Vec::new()
    };
    let enqueue_actions = group
        .actions
        .iter()
        .filter(|a| {
            !a.name.trim().eq_ignore_ascii_case("Set Quest State") && !is_conversation_action(a)
        })
        .cloned()
        .collect();
    VolumeOutcome {
        waited_hooks,
        conversations,
        enqueue_actions,
    }
}

fn build_phase_gateways(
    area_id: &str,
    notes: &[swtor_world::map_notes::AreaNote],
    triggers: &[hydra::PhaseTrigger],
    area_exists: &dyn Fn(&str) -> bool,
) -> Vec<PhaseGateway> {
    let mut out = Vec::new();
    for note in notes {
        let Some(dest) = note.link_area else {
            continue;
        };
        let dest_area = dest.to_string();
        if dest_area == area_id || !area_exists(&dest_area) {
            continue;
        }
        let nearest = triggers
            .iter()
            .filter_map(|t| {
                let d = Vec3::from(t.centre).distance(Vec3::from(note.at));
                (d <= 15.0).then_some((d, t))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, t)| t);
        let (name, centre, half, yaw_rad) = match nearest {
            Some(t) => (
                format!("{} ({})", t.name, note.record),
                [t.centre[0], note.at[1] + 1.5, t.centre[2]],
                [t.half[0].max(1.5), 2.5, t.half[2].max(1.5)],
                t.yaw_rad,
            ),
            None => (
                note.record.clone(),
                [note.at[0], note.at[1] + 1.5, note.at[2]],
                [2.5, 2.5, 2.5],
                0.0,
            ),
        };
        out.push(PhaseGateway {
            name,
            dest_area,
            centre,
            half,
            yaw_rad,
            door_y: note.at[1],
        });
    }
    out
}

fn step_phase_gateways(
    gateways: &[PhaseGateway],
    inside: &mut HashSet<usize>,
    seeded: &mut bool,
    me: [f32; 3],
) -> Option<(String, String)> {
    let now_inside: HashSet<usize> = gateways
        .iter()
        .enumerate()
        .filter_map(|(i, g)| g.contains(me).then_some(i))
        .collect();
    if !*seeded {
        *inside = now_inside;
        *seeded = true;
        return None;
    }
    let entered = now_inside.difference(inside).copied().min();
    *inside = now_inside;
    entered.map(|i| (gateways[i].name.clone(), gateways[i].dest_area.clone()))
}

#[allow(clippy::too_many_arguments)]
pub fn walk_into_triggers(
    mut commands: Commands,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    parsed: Option<Res<openhero_state::ParsedAreaCache>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut state: Local<Triggers>,
    mut frame: Local<u32>,
) {
    state.area_clock += time.delta_secs().clamp(0.0, 0.25);
    *frame = frame.wrapping_add(1);
    if *frame % 6 != 0 || game.talk.is_some() || game.menu.open {
        return;
    }
    let (Some(parsed), Some(install), Some(catalog)) = (parsed, install, catalog) else {
        return;
    };
    if state.area != parsed.0.area_id {
        let mut volumes = vec![];
        for t in hydra::area_triggers(&parsed.0) {
            let Ok(fields) = catalog.0.fields_by_name(&install.0, &t.script) else {
                continue;
            };
            let script = hydra::read(&t.script, &fields.fields);
            if script_has_trigger_actions(&script) {
                volumes.push((t, script));
            }
        }
        let notes = swtor_world::map_notes::load(&install.0, &catalog.0, &parsed.0.area_id);
        let p_triggers = hydra::phase_triggers(&parsed.0);
        let gateways = build_phase_gateways(&parsed.0.area_id, &notes, &p_triggers, &|id| {
            crate::area_exits::area_exists(&install.0, id)
        });
        if !gateways.is_empty() {
            let mat = materials.add(StandardMaterial {
                base_color: Color::srgba(0.12, 0.90, 0.38, 0.38),
                emissive: LinearRgba::rgb(0.18, 1.8, 0.55),
                alpha_mode: AlphaMode::Blend,
                unlit: true,
                cull_mode: None,
                double_sided: true,
                ..default()
            });
            for g in &gateways {
                let width = (g.half[0].max(g.half[2]) * 2.0).clamp(3.0, 5.5);
                commands.spawn((
                    Mesh3d(meshes.add(Cuboid::new(width, PHASE_DOOR_HEIGHT_M, 0.08))),
                    MeshMaterial3d(mat.clone()),
                    Transform::from_xyz(
                        g.centre[0],
                        g.door_y + PHASE_DOOR_HEIGHT_M * 0.5 - 0.2,
                        g.centre[2],
                    )
                    .with_rotation(Quat::from_rotation_y(g.yaw_rad)),
                ));
            }
        }
        info!(
            "area triggers: {} active volumes and {} phase gateways in {}",
            volumes.len(),
            gateways.len(),
            parsed.0.area_id
        );
        *state = Triggers {
            area: parsed.0.area_id.clone(),
            volumes,
            gateways,
            ..Default::default()
        };
    }
    let Some(me) = game
        .world
        .unit(viewer::PLAYER)
        .map(|u| crate::to_bevy(u.position).to_array())
    else {
        return;
    };
    let triggers = &mut *state;
    if let Some((name, dest_area)) = step_phase_gateways(
        &triggers.gateways,
        &mut triggers.inside_gateways,
        &mut triggers.gateways_seeded,
        me,
    ) {
        info!("area triggers: phase gateway {name} -> {dest_area}");
        crate::area_exits::ask_trip(crate::area_exits::Trip {
            area: dest_area,
            path: None,
        });
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    if state.area_quests_checked != state.area {
        state.area_quests_checked = state.area.clone();
        if let Ok(area_u64) = state.area.parse::<u64>() {
            let granted = missions.grant_entered_area_quests(&mut game.world.quests, area_u64);
            if !granted.is_empty() {
                for (quest_id, step) in granted {
                    let title = missions
                        .get(quest_id)
                        .map_or_else(|| format!("{quest_id:016x}"), |m| m.label().to_string());
                    let task = (openhero_state::hooks().task_line)(missions, quest_id, step);
                    info!("area triggers: granted flashpoint mission {title} at step {step}: {task}");
                    game.log.push(format!("New mission: {title}: {task}"));
                }
                (openhero_state::hooks().save_quests)(&mut game);
            }
        }
    }
    // What a volume or a stand-in place did: the variable it set and the
    // conversations it plays. Uses oriented-box `contains` plus segment-sweep
    // `intersects_segment` so fast movement cannot skip thin volumes.
    let republic = crate::elevators::player_is_republic();
    let prev_me = state.prev_player_pos.unwrap_or(me);
    state.prev_player_pos = Some(me);
    let now = state.area_clock;
    let mut fire: Vec<(String, String, Vec<String>)> = vec![];
    let mut scenes: Vec<String> = vec![];
    let mut now_inside = HashSet::new();
    let mut pass_through: Vec<usize> = Vec::new();
    {
        let Triggers {
            area,
            volumes,
            inside,
            npc_inside,
            prev_npc_pos,
            cooldowns,
            heartbeat_accum,
            phase_continue_fired,
            area_spinups,
            ..
        } = &mut *state;

        for (i, (volume, script)) in volumes.iter().enumerate() {
            let is_in = volume.contains(me);
            let swept = !is_in && !inside.contains(&i) && volume.intersects_segment(prev_me, me);
            if is_in {
                now_inside.insert(i);
            }
            crate::hydra_runner::register_trigger_membership(&script.name, "player", is_in);
            if (!is_in && !swept) || inside.contains(&i) {
                continue;
            }
            let allows_player = script
                .event_named("On Enter")
                .and_then(|e| e.trigger.as_ref())
                .is_none_or(hydra::TriggerBlock::allows_player);
            if !allows_player {
                continue;
            }
            if let Some(ev) = script.event_named("On Enter")
                && !trigger_ready_and_arm(cooldowns, i, ev, "player", now)
            {
                continue;
            }
            let outcome = evaluate_volume_event(
                script,
                "On Enter",
                &game.world.quests,
                missions,
                republic,
                game.talk.is_some() || !scenes.is_empty(),
            );
            if !outcome.enqueue_actions.is_empty() {
                let ctx = crate::hydra_runner::ActorContext {
                    self_actor: Some(script.name.clone()),
                    object_self: Some(script.name.clone()),
                    instigator: Some("player".to_string()),
                    phase_owner: Some("player".to_string()),
                    self_pos: Some(volume.centre),
                    ..Default::default()
                };
                crate::hydra_runner::enqueue_actions_with_ctx(
                    &script.name,
                    outcome.enqueue_actions,
                    area,
                    false,
                    None,
                    ctx,
                );
            }
            if !outcome.waited_hooks.is_empty() {
                for (quest, variable) in outcome.waited_hooks {
                    info!(
                        "area triggers: entered {} ({quest} {variable})",
                        script.name
                    );
                    fire.push((quest, variable, outcome.conversations.clone()));
                }
            } else if let Some(c) = outcome.conversations.into_iter().next() {
                info!("area triggers: entered {}: its scene {c}", script.name);
                scenes.push(c);
            }
            if swept {
                pass_through.push(i);
            }
        }
        // Leaving a volume (or passing straight through in a single step) runs its "On Exit".
        let exited: Vec<usize> = inside
            .difference(&now_inside)
            .copied()
            .chain(pass_through)
            .collect();
        for i in exited {
            let (volume, script) = &volumes[i];
            let allows_player = script
                .event_named("On Exit")
                .and_then(|e| e.trigger.as_ref())
                .is_none_or(hydra::TriggerBlock::allows_player);
            if !allows_player {
                continue;
            }
            if let Some(ev) = script.event_named("On Exit")
                && !trigger_ready_and_arm(cooldowns, i, ev, "player", now)
            {
                continue;
            }
            let outcome = evaluate_volume_event(
                script,
                "On Exit",
                &game.world.quests,
                missions,
                republic,
                game.talk.is_some() || !scenes.is_empty(),
            );
            if !outcome.enqueue_actions.is_empty() {
                let ctx = crate::hydra_runner::ActorContext {
                    self_actor: Some(script.name.clone()),
                    object_self: Some(script.name.clone()),
                    instigator: Some("player".to_string()),
                    phase_owner: Some("player".to_string()),
                    self_pos: Some(volume.centre),
                    ..Default::default()
                };
                crate::hydra_runner::enqueue_actions_with_ctx(
                    &script.name,
                    outcome.enqueue_actions,
                    area,
                    false,
                    None,
                    ctx,
                );
            }
            if let Some(c) = outcome.conversations.into_iter().next() {
                info!("area triggers: left {}: its scene {c}", script.name);
                scenes.push(c);
            }
        }
        *inside = now_inside;

        // Companion / NPC volume crossings for volumes with `hydTriggerInstigatedByNpc`
        // or `hydTriggerInstigatedByCompanion` enabled.
        let npc_volumes: Vec<usize> = volumes
            .iter()
            .enumerate()
            .filter_map(|(i, (_, s))| {
                let wants_npc = ["On Enter", "On Exit"].iter().any(|ev| {
                    s.event_named(ev)
                        .and_then(|e| e.trigger.as_ref())
                        .is_some_and(|tb| tb.instigated_by_npc || tb.instigated_by_companion)
                });
                wants_npc.then_some(i)
            })
            .collect();
        if !npc_volumes.is_empty() {
            let mut active_npcs: Vec<(String, [f32; 3], bool)> = Vec::new();
            for u in &game.world.units {
                if u.id == viewer::PLAYER || !u.alive() {
                    continue;
                }
                if let Some((spn, _)) = game.foe_spawners.get(&u.id) {
                    active_npcs.push((spn.clone(), crate::to_bevy(u.position).to_array(), false));
                }
            }
            for n in &game.npcs {
                if !n.phased_out {
                    let is_comp = n.record.to_ascii_lowercase().contains(".companion.");
                    active_npcs.push((
                        n.record.clone(),
                        crate::to_bevy(n.position).to_array(),
                        is_comp,
                    ));
                }
            }
            for (actor, pos, is_companion) in active_npcs {
                let prev = prev_npc_pos.insert(actor.clone(), pos).unwrap_or(pos);
                let prev_in = npc_inside.entry(actor.clone()).or_default();
                let mut cur_in = HashSet::new();
                for &i in &npc_volumes {
                    let (volume, script) = &volumes[i];
                    let is_in = volume.contains(pos);
                    let swept =
                        !is_in && !prev_in.contains(&i) && volume.intersects_segment(prev, pos);
                    if is_in {
                        cur_in.insert(i);
                    }
                    crate::hydra_runner::register_trigger_membership(&script.name, &actor, is_in);
                    if (is_in || swept)
                        && !prev_in.contains(&i)
                        && let Some(ev) = script.event_named("On Enter")
                        && ev.trigger.as_ref().is_some_and(|tb| {
                            if is_companion {
                                tb.allows_companion(Some(&actor))
                            } else {
                                tb.allows_npc(Some(&actor))
                            }
                        })
                        && trigger_ready_and_arm(cooldowns, i, ev, &actor, now)
                    {
                        let ctx = crate::hydra_runner::ActorContext {
                            self_actor: Some(script.name.clone()),
                            object_self: Some(script.name.clone()),
                            instigator: Some(actor.clone()),
                            phase_owner: Some("player".to_string()),
                            self_pos: Some(volume.centre),
                            ..Default::default()
                        };
                        crate::hydra_runner::enqueue_event(
                            &script.name,
                            "On Enter",
                            area,
                            false,
                            ctx,
                        );
                    }
                    if ((prev_in.contains(&i) && !is_in) || swept)
                        && let Some(ev) = script.event_named("On Exit")
                        && ev.trigger.as_ref().is_some_and(|tb| {
                            if is_companion {
                                tb.allows_companion(Some(&actor))
                            } else {
                                tb.allows_npc(Some(&actor))
                            }
                        })
                        && trigger_ready_and_arm(cooldowns, i, ev, &actor, now)
                    {
                        let ctx = crate::hydra_runner::ActorContext {
                            self_actor: Some(script.name.clone()),
                            object_self: Some(script.name.clone()),
                            instigator: Some(actor.clone()),
                            phase_owner: Some("player".to_string()),
                            self_pos: Some(volume.centre),
                            ..Default::default()
                        };
                        crate::hydra_runner::enqueue_event(
                            &script.name,
                            "On Exit",
                            area,
                            false,
                            ctx,
                        );
                    }
                }
                *prev_in = cur_in;
            }
        }

        // Fire `On Phase Needs Continue` once after area load/fade-in completes.
        if !*phase_continue_fired {
            *phase_continue_fired = true;
            for (volume, script) in volumes.iter() {
                if script.event_named("On Phase Needs Continue").is_some() {
                    let ctx = crate::hydra_runner::ActorContext {
                        self_actor: Some(script.name.clone()),
                        object_self: Some(script.name.clone()),
                        instigator: Some("player".to_string()),
                        phase_owner: Some("player".to_string()),
                        self_pos: Some(volume.centre),
                        ..Default::default()
                    };
                    crate::hydra_runner::enqueue_event(
                        &script.name,
                        "On Phase Needs Continue",
                        area,
                        false,
                        ctx,
                    );
                }
            }
            if let Some(area_scripts) = area_spinups.as_ref() {
                for script in area_scripts {
                    if script.event_named("On Phase Needs Continue").is_some() {
                        let ctx = crate::hydra_runner::ActorContext {
                            self_actor: Some(script.name.clone()),
                            object_self: Some(script.name.clone()),
                            instigator: Some("player".to_string()),
                            phase_owner: Some("player".to_string()),
                            ..Default::default()
                        };
                        crate::hydra_runner::enqueue_event(
                            &script.name,
                            "On Phase Needs Continue",
                            area,
                            false,
                            ctx,
                        );
                    }
                }
            }
        }

        // Periodic `On Heartbeat` and `On GlobalHeartbeat` ticks at bounded 1.0 s cadence
        // (explicitly inferred per `docs/HYDRA-PARITY-SPEC.md` §8), gated by `hydTriggerBlock`.
        *heartbeat_accum += time.delta_secs().clamp(0.0, 0.25) * 6.0;
        if *heartbeat_accum >= HEARTBEAT_INTERVAL_S {
            *heartbeat_accum = 0.0;
            for (i, (volume, script)) in volumes.iter().enumerate() {
                for ev_name in ["On Heartbeat", "On GlobalHeartbeat"] {
                    if let Some(ev) = script.event_named(ev_name)
                        && trigger_ready_and_arm(cooldowns, i, ev, "player", now)
                    {
                        let ctx = crate::hydra_runner::ActorContext {
                            self_actor: Some(script.name.clone()),
                            object_self: Some(script.name.clone()),
                            instigator: Some("player".to_string()),
                            phase_owner: Some("player".to_string()),
                            self_pos: Some(volume.centre),
                            ..Default::default()
                        };
                        crate::hydra_runner::enqueue_event(
                            &script.name,
                            ev_name,
                            area,
                            false,
                            ctx,
                        );
                    }
                }
            }
        }
    }
    // A volume whose own conditions call for its conversation, with no
    // task waiting on it.
    if let Some(c) = scenes.into_iter().next()
        && game.talk.is_none()
    {
        play_scene(&mut game, &c, &install.0, &catalog.0);
    }

    // Waiting tasks no volume of the area does: the place their scripts
    // name instead.
    let placed: HashSet<(String, String)> = state
        .volumes
        .iter()
        .flat_map(|(_, s)| s.sets("On Enter"))
        .collect();
    let waiting: Vec<(String, String, Vec<MapTarget>)> = missions
        .hooked_tasks(&game.world.quests)
        .into_iter()
        .filter_map(|(m, _, t)| {
            let quest = missions.by_index(m)?.name.clone();
            Some((quest, t.hook.clone()?, t.map_targets.clone()))
        })
        .filter(|(q, v, _)| !placed.contains(&(q.clone(), v.clone())))
        .collect();
    for (quest, variable, targets) in waiting {
        let key = (quest.clone(), variable.clone());
        if state.fired.contains(&key) {
            continue;
        }
        let scripts = state
            .scripts_for
            .entry(key.clone())
            .or_insert_with(|| scripts_setting(&catalog.0, &install.0, &quest, &variable));
        if scripts.is_empty() {
            continue;
        }
        let conversations: Vec<String> = scripts
            .iter()
            .flat_map(|s| s.conversations("On Enter"))
            .collect();
        // Where: the one the conversation is with, else the task's spawner.
        let speaker = conversations.iter().find_map(|c| speaker_of(&game, c));
        let spot = speaker.map(|n| crate::to_bevy(n.position)).or_else(|| {
            targets.iter().find_map(|t| match t {
                MapTarget::Spawner { spawner, .. } => game
                    .npcs
                    .iter()
                    .find(|n| !n.phased_out && n.record.eq_ignore_ascii_case(spawner))
                    .map(|n| crate::to_bevy(n.position)),
                _ => None,
            })
        });
        let Some(spot) = spot else {
            continue;
        };
        if Vec3::from(me).distance(spot) <= STAND_IN_REACH_M {
            info!("area triggers: reached the place of {quest} {variable} (no volume in the area)");
            state.fired.insert(key);
            fire.push((quest, variable, conversations));
        }
    }

    for (quest, variable, conversations) in fire {
        let g = &mut *game;
        let changes = missions.record_hook(&mut g.world.quests, &quest, &variable);
        if changes.is_empty() {
            continue;
        }
        (openhero_state::hooks().report_mission_changes)(g, missions, changes);
        (openhero_state::hooks().save_quests)(g);
        if g.talk.is_some() {
            continue;
        }
        for c in conversations {
            play_scene(g, &c, &install.0, &catalog.0);
            if g.talk.is_some() {
                break;
            }
        }
    }
    spin_up_phases(&mut game, missions, &install.0, &catalog.0, &mut state, me);
    // A new step can wait on a variable a stand-in place did before.
    let open: HashSet<(String, String)> = missions
        .hooked_tasks(&game.world.quests)
        .into_iter()
        .filter_map(|(m, _, t)| Some((missions.by_index(m)?.name.clone(), t.hook.clone()?)))
        .collect();
    state.fired.retain(|k| open.contains(k));
}

/// Plays a script's conversation with the one it is with, when shown.
fn play_scene(
    g: &mut Game,
    c: &str,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) {
    let npc = speaker_of(g, c).map(|n| n.name.clone());
    info!("area triggers: plays {c} with {npc:?}");
    match npc {
        Some(npc) => {
            viewer_talk::open_npc_conversation_with(g, &npc, Some(c), Some(install), Some(catalog))
        }
        None => viewer_talk::open_conversation_with(g, c, Some(install), Some(catalog)),
    }
}

/// Discovers area phase scripts (`phsConditionalHydraScript` on matching `phs.*`
/// records and `hyd.<area_or_phase_prefix>.*` phase controllers / `On Spinup`
/// scripts) once per loaded area.
fn discover_area_phase_scripts(
    game: &Game,
    missions: &swtor_story::quests::Missions,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    area_id: &str,
) -> Vec<Script> {
    let area_u64 = area_id.parse::<u64>().ok();
    let mut prefixes: Vec<String> = Vec::new();
    let mut add_prefix_from = |record: &str| {
        let rest = record
            .split_once('.')
            .map(|(_, r)| r)
            .unwrap_or(record);
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() >= 4 {
            let folder = parts[..parts.len() - 1].join(".");
            if !folder.contains("generic")
                && !folder.contains("global")
                && !prefixes.contains(&folder)
            {
                prefixes.push(folder);
            }
            if parts.len() >= 5 {
                let parent = parts[..5].join(".");
                if !parent.contains("generic")
                    && !parent.contains("global")
                    && !prefixes.contains(&parent)
                {
                    prefixes.push(parent);
                }
            }
        }
    };

    if let Some(area_u64) = area_u64 {
        for (_, name, fields) in catalog.records_starting_with(install, "world.") {
            if fmt_swtor::gom::known::area_id_from_world_fields(&fields) == Some(area_u64) {
                add_prefix_from(&name);
            }
        }
    }
    for (q, p) in game.world.quests.iter() {
        if matches!(p, sim::quests::Progress::At(_))
            && let Some(m) = missions.get(q)
        {
            add_prefix_from(&m.name);
        }
    }
    let mut prefix_counts: HashMap<String, usize> = HashMap::new();
    for rec in game
        .npcs
        .iter()
        .map(|n| n.record.as_str())
        .chain(game.interactables.iter().map(|i| i.record.as_str()))
        .chain(game.foe_spawners.values().map(|(s, _)| s.as_str()))
    {
        let rest = rec.split_once('.').map(|(_, r)| r).unwrap_or(rec);
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() >= 5 && parts[0].eq_ignore_ascii_case("location") {
            let candidate = parts[..5].join(".");
            *prefix_counts.entry(candidate).or_default() += 1;
        }
    }
    let mut ranked: Vec<(String, usize)> = prefix_counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1));
    for (p, _) in ranked.into_iter().take(2) {
        if !prefixes.contains(&p) {
            prefixes.push(p);
        }
    }

    let mut scripts: Vec<Script> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for (_, phs_name, fields) in catalog.records_starting_with(install, "phs.") {
        let exit_match = area_u64.is_some_and(|id| {
            matches!(
                swtor_world::catalog::field(&fields, fmt_swtor::gom::known::PHS_EXIT_AREA_ID),
                Some(Value::Ref(r)) if *r == id
            ) || matches!(
                swtor_world::catalog::field(
                    &fields,
                    fmt_swtor::gom::known::PHS_IMPLICITLY_PHASED_AREA_ID
                ),
                Some(Value::Ref(r)) if *r == id
            )
        });
        let prefix_match = phs_name.strip_prefix("phs.").is_some_and(|rest| {
            prefixes
                .iter()
                .any(|p| rest.starts_with(p) && rest.as_bytes().get(p.len()) == Some(&b'.'))
        });
        if !(exit_match || prefix_match) {
            continue;
        }
        if let Some(Value::Ref(script_id)) =
            swtor_world::catalog::field(&fields, PHS_CONDITIONAL_HYDRA_SCRIPT)
            && *script_id != 0
            && let Ok((name, sf)) = catalog.fields_and_name_by_id(install, *script_id)
        {
            let script = hydra::read(&name, &sf.fields);
            if seen.insert(script.name.clone()) {
                scripts.push(script);
            }
        }
    }

    for prefix in &prefixes {
        for (name, fields) in catalog.fields_starting_with(install, &format!("hyd.{prefix}.")) {
            if seen.contains(&name) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let script = hydra::read(&name, &fields.fields);
            let is_phase_ctrl =
                lower.contains(".phase.") || lower.ends_with("phase_controller");
            if (is_phase_ctrl || script.event_named("On Spinup").is_some())
                && seen.insert(script.name.clone())
            {
                scripts.push(script);
            }
        }
    }
    scripts
}

/// Evaluates `script`'s phase/spinup event (`"On Spinup"`, or `"On Enter"` on
/// `phase_controller` / `phsConditionalHydraScript` scripts) and returns the
/// non-ambush Hydra actions to enqueue when its conditions hold.
fn collect_phase_actions(
    script: &Script,
    event_name: &str,
    log: &sim::quests::Log,
    republic: Option<bool>,
) -> Option<(Vec<(String, String)>, Vec<hydra::Action>)> {
    let event = script.event_named(event_name)?;
    let group = crate::hydra_runner::select_group(script, event, log, republic)?;
    let sets = group.sets();
    let actions: Vec<hydra::Action> = group
        .actions
        .iter()
        .filter(|a| {
            !a.name.trim().eq_ignore_ascii_case("Set Quest State")
                && !a.name.eq_ignore_ascii_case("Play Ambush Conversation")
                && !is_conversation_action(a)
        })
        .cloned()
        .collect();
    Some((sets, actions))
}

/// Phases a held mission's step or the loaded area's phase controller runs
/// when spinning up: plays `Play Ambush Conversation` when near its NPC, and
/// fires `Set Active`, `Execute Hydra Script`, `Transition to State`,
/// `Broadcast String`, `Area Cast`, etc. once per condition transition.
fn spin_up_phases(
    game: &mut Game,
    missions: &swtor_story::quests::Missions,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    state: &mut Triggers,
    me: [f32; 3],
) {
    if game.talk.is_some() {
        return;
    }
    let republic = crate::elevators::player_is_republic();
    let held: Vec<String> = game
        .world
        .quests
        .iter()
        .filter(|(_, p)| matches!(p, sim::quests::Progress::At(_)))
        .filter_map(|(q, _)| Some(missions.get(q)?.name.clone()))
        .collect();
    if state.area_spinups.is_none() {
        let area_id = state.area.clone();
        let discovered = discover_area_phase_scripts(game, missions, install, catalog, &area_id);
        info!(
            "area triggers: {} area phase scripts in {area_id}",
            discovered.len()
        );
        state.area_spinups = Some(discovered);
    }

    let volume_names: HashSet<String> =
        state.volumes.iter().map(|(_, s)| s.name.clone()).collect();
    let mut play: Option<(String, String, String)> = None;
    let mut queued_phase: Vec<(String, Vec<(String, String)>, Vec<hydra::Action>)> = Vec::new();
    let mut holding = HashSet::new();

    for quest in &held {
        if !state.spinups.contains_key(quest) {
            let scripts = spinup_scripts(catalog, install, quest);
            state.spinups.insert(quest.clone(), scripts);
        }
    }
    let mut candidate_scripts: Vec<(&Script, bool)> = Vec::new();
    for quest in &held {
        if let Some(scripts) = state.spinups.get(quest) {
            for s in scripts {
                candidate_scripts.push((s, false));
            }
        }
    }
    if let Some(area_scripts) = &state.area_spinups {
        for s in area_scripts {
            if !volume_names.contains(&s.name) {
                candidate_scripts.push((s, true));
            }
        }
    }

    let mut seen_scripts: HashSet<String> = HashSet::new();
    for (script, is_area_phase) in candidate_scripts {
        if !seen_scripts.insert(script.name.clone()) {
            continue;
        }
        let log = &game.world.quests;
        let event_name = if script.event_named("On Spinup").is_some() {
            "On Spinup"
        } else if is_area_phase && script.event_named("On Enter").is_some() {
            "On Enter"
        } else {
            continue;
        };
        let Some(event) = script.event_named(event_name) else {
            continue;
        };
        let Some(group) = crate::hydra_runner::select_group(script, event, log, republic) else {
            continue;
        };
        if let Some(action) = group
            .actions
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("Play Ambush Conversation"))
            && let Some(spawner) = action.subject.as_ref().map(|t| t.name.clone())
        {
            holding.insert(script.name.clone());
            if !state.spun.contains(&script.name) && play.is_none() {
                let near = game.npcs.iter().find(|n| {
                    !n.phased_out
                        && n.record.eq_ignore_ascii_case(&spawner)
                        && Vec3::from(me).distance(crate::to_bevy(n.position)) <= STAND_IN_REACH_M
                });
                if let Some(n) = near {
                    play = Some((script.name.clone(), action.arg.clone(), n.name.clone()));
                }
            }
            continue;
        }
        if let Some((sets, actions)) = collect_phase_actions(script, event_name, log, republic)
            && (!sets.is_empty() || !actions.is_empty())
        {
            holding.insert(script.name.clone());
            if !state.spun.contains(&script.name) {
                queued_phase.push((script.name.clone(), sets, actions));
            }
        }
    }
    state.spun.retain(|s| holding.contains(s));

    for (script_name, sets, actions) in queued_phase {
        state.spun.insert(script_name.clone());
        for (quest, variable) in sets {
            let changes = missions.record_hook(&mut game.world.quests, &quest, &variable);
            if !changes.is_empty() {
                (openhero_state::hooks().report_mission_changes)(game, missions, changes);
                (openhero_state::hooks().save_quests)(game);
            }
        }
        if !actions.is_empty() {
            info!(
                "area triggers: {script_name} spins up {} phase action(s)",
                actions.len()
            );
            crate::hydra_runner::enqueue(&script_name, actions, &state.area, false);
        }
    }

    let Some((script, conversation, npc)) = play else {
        return;
    };
    state.spun.insert(script.clone());
    let record = game
        .npcs
        .iter()
        .find(|n| n.name == npc)
        .map(|n| n.record.clone())
        .unwrap_or_default();
    let changes = missions.record_greeting(&mut game.world.quests, &record);
    if !changes.is_empty() {
        (openhero_state::hooks().report_mission_changes)(game, missions, changes);
        (openhero_state::hooks().save_quests)(game);
    }
    info!("area triggers: {script} spins up: plays {conversation} with {npc}");
    viewer_talk::open_npc_conversation_with(
        game,
        &npc,
        Some(&conversation),
        Some(install),
        Some(catalog),
    );
}

/// A mission folder's scripts that run when their phase spins up (`On Spinup`).
fn spinup_scripts(
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    quest: &str,
) -> Vec<Script> {
    let Some(path) = quest.strip_prefix("qst.") else {
        return vec![];
    };
    catalog
        .names_starting_with(&format!("hyd.{path}."))
        .into_iter()
        .filter_map(|name| {
            let fields = catalog.fields_by_name(install, &name).ok()?;
            let script = hydra::read(&name, &fields.fields);
            script
                .event_named("On Spinup")
                .is_some_and(|e| !e.actions.is_empty())
                .then_some(script)
        })
        .collect()
}

/// The scripts in a mission's own folder (`hyd.<its path>.…`) whose "On
/// Enter" sets `variable` of it.
fn scripts_setting(
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    quest: &str,
    variable: &str,
) -> Vec<Script> {
    let Some(path) = quest.strip_prefix("qst.") else {
        return vec![];
    };
    let prefix = format!("hyd.{path}.");
    catalog
        .names_starting_with(&prefix)
        .into_iter()
        .filter_map(|name| {
            let fields = catalog.fields_by_name(install, &name).ok()?;
            let script = hydra::read(&name, &fields.fields);
            script
                .sets("On Enter")
                .iter()
                .any(|(q, v)| q == quest && v.eq_ignore_ascii_case(variable))
                .then_some(script)
        })
        .collect()
}

/// The shown NPC a conversation is with: one whose own conversation it is,
/// else one whose name is the conversation's (`vemrin2` is Vemrin's).
pub fn speaker_of<'a>(game: &'a Game, conversation: &str) -> Option<&'a viewer::Npc> {
    let shown = || game.npcs.iter().filter(|n| !n.phased_out);
    if let Some(n) = shown().find(|n| n.conversation.as_deref() == Some(conversation)) {
        return Some(n);
    }
    let leaf = conversation.rsplit('.').next()?;
    let stem = leaf.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
    if stem.is_empty() {
        return None;
    }
    shown().find(|n| {
        n.name == stem
            || n.name
                .strip_prefix(stem)
                .is_some_and(|rest| rest.starts_with('_'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_story::hydra::{Action, Condition, Event, Group};

    fn act(name: &str, arg: &str) -> Action {
        Action {
            name: name.into(),
            arg: arg.into(),
            subject: None,
            ..Default::default()
        }
    }

    #[test]
    fn volumes_with_non_quest_actions_are_retained() {
        let broadcast_only = Script {
            name: "hyd.esseles.trig_airlock".into(),
            events: vec![Event {
                name: "On Enter".into(),
                actions: vec![act("Broadcast String", "Airlock compromised")],
                groups: vec![Group {
                    actions: vec![act("Broadcast String", "Airlock compromised")],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            toolbox: vec![],
            ..Default::default()
        };
        let spinup_only = Script {
            name: "hyd.esseles.phase_spinup".into(),
            events: vec![Event {
                name: "On Spinup".into(),
                actions: vec![act("Set Active", "true")],
                groups: vec![Group {
                    actions: vec![act("Set Active", "true")],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            toolbox: vec![],
            ..Default::default()
        };
        let empty = Script {
            name: "hyd.esseles.empty".into(),
            events: vec![],
            toolbox: vec![],
            ..Default::default()
        };
        assert!(script_has_trigger_actions(&broadcast_only));
        assert!(script_has_trigger_actions(&spinup_only));
        assert!(!script_has_trigger_actions(&empty));
    }

    #[test]
    fn evaluate_volume_event_filters_quest_state_and_protects_open_talk() {
        let script = Script {
            name: "hyd.esseles.trig_bridge".into(),
            events: vec![Event {
                name: "On Enter".into(),
                actions: vec![],
                groups: vec![Group {
                    actions: vec![
                        act("Set Quest State", "qst.x.hook_bridge"),
                        act("Play Conversation", "cnv.x.haken"),
                        act("Broadcast String", "Bridge reached"),
                        act("Execute Hydra Script", "hyd.x.qst_events:go_bridge"),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            toolbox: vec![],
            ..Default::default()
        };
        let log = sim::quests::Log::default();
        let missions = swtor_story::quests::Missions::default();

        // With no held quest waiting on the hook and unconditioned group:
        // Set Quest State and conversation are filtered out of enqueue_actions,
        // while Broadcast String and Execute Hydra Script remain.
        let outcome = evaluate_volume_event(&script, "On Enter", &log, &missions, Some(true), false);
        assert!(outcome.conversations.is_empty());
        assert_eq!(outcome.enqueue_actions.len(), 2);
        assert_eq!(outcome.enqueue_actions[0].name, "Broadcast String");
        assert_eq!(outcome.enqueue_actions[1].name, "Execute Hydra Script");

        // When a conversation is already open, no conversation is returned.
        let busy = evaluate_volume_event(&script, "On Enter", &log, &missions, Some(true), true);
        assert!(busy.conversations.is_empty());
        assert_eq!(busy.enqueue_actions.len(), 2);
    }

    #[test]
    fn phase_controller_prefers_explicit_some_true_over_unknown_none_eq_3() {
        let cond_eq = |val: &str| Condition {
            subject: None,
            op: "==".into(),
            value: val.into(),
            negated: false,
            ..Default::default()
        };
        let script = Script {
            name: "hyd.location.flashpoint.republic.act_one.capital.phase.phase_controller".into(),
            events: vec![Event {
                name: "On Enter".into(),
                actions: vec![],
                groups: vec![
                    Group {
                        conditions: vec![cond_eq("3")],
                        actions: vec![act("Area Cast", "abl.flashpoint.bolster.buff_for_support_droid")],
                        any: false,
                        ..Default::default()
                    },
                    Group {
                        conditions: vec![cond_eq("2"), cond_eq("1")],
                        actions: vec![act(
                            "Execute Hydra Script",
                            "hyd.location.flashpoint.general.bolster_script:Black Talon / Esseles",
                        )],
                        any: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            toolbox: vec![],
            ..Default::default()
        };
        let log = sim::quests::Log::default();
        let (sets, actions) =
            collect_phase_actions(&script, "On Enter", &log, Some(true)).unwrap();
        assert!(sets.is_empty());
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].arg,
            "hyd.location.flashpoint.general.bolster_script:Black Talon / Esseles"
        );
    }

    #[test]
    fn phase_gateways_pair_with_nearest_trigger_and_fire_only_on_entry() {
        let note = swtor_world::map_notes::AreaNote {
            id: 1,
            at: [-4815.5, 5.4, -2646.8],
            pages: vec![],
            record: "mpn.location.flashpoint.republic.act_one.capital.flashpoint_gateway".into(),
            icon: "DefaultMapLink".into(),
            hidden: false,
            hidden_on_minimap: false,
            offmap_arrow: false,
            breadcrumb_only: false,
            do_not_breadcrumb: false,
            show_ghosted: false,
            rotation_y: 0.0,
            text: None,
            taxi: None,
            link_area: Some(4611686033507370314),
            link_map: None,
            metadata_int: None,
            metadata_id: None,
        };
        let trigger = hydra::PhaseTrigger {
            name: "flashpoint_transition_rep_act1".into(),
            centre: [-4815.5, 8.19, -2646.0],
            half: [2.2, 2.0, 2.2],
            yaw_rad: std::f32::consts::PI,
        };
        let gateways = build_phase_gateways(
            "4611686198204660000",
            &[note],
            &[trigger],
            &|id| id == "4611686033507370314",
        );
        assert_eq!(gateways.len(), 1);
        assert_eq!(gateways[0].dest_area, "4611686033507370314");

        // Starting inside the gateway seeds without firing.
        let mut inside = HashSet::new();
        let mut seeded = false;
        assert_eq!(
            step_phase_gateways(&gateways, &mut inside, &mut seeded, [-4815.5, 5.4, -2646.0]),
            None
        );
        assert!(seeded);
        assert!(inside.contains(&0));

        // Walking out and back in triggers once.
        assert_eq!(
            step_phase_gateways(&gateways, &mut inside, &mut seeded, [-4815.5, 5.4, -2660.0]),
            None
        );
        let fired = step_phase_gateways(&gateways, &mut inside, &mut seeded, [-4815.5, 5.4, -2646.0]);
        assert_eq!(
            fired.as_ref().map(|(_, d)| d.as_str()),
            Some("4611686033507370314")
        );
        // Staying inside does not re-trigger.
        assert_eq!(
            step_phase_gateways(&gateways, &mut inside, &mut seeded, [-4815.5, 5.4, -2646.0]),
            None
        );
    }

    #[test]
    fn trigger_cooldown_respects_instigator_and_everyone_scopes() {
        let mut cooldowns = HashMap::new();
        let ev_inst = Event {
            name: "On Enter".into(),
            trigger: Some(hydra::TriggerBlock {
                reactivate_after_timer: true,
                reactivate_time: 10.0,
                deactivate_for: hydra::DeactivateFor::Instigator,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(trigger_ready_and_arm(&mut cooldowns, 0, &ev_inst, "player", 1.0));
        assert!(!trigger_ready_and_arm(&mut cooldowns, 0, &ev_inst, "player", 5.0));
        // A different instigator is not blocked under Instigator scope.
        assert!(trigger_ready_and_arm(&mut cooldowns, 0, &ev_inst, "spn.npc_a", 5.0));
        // After cooldown expires, player can trigger again.
        assert!(trigger_ready_and_arm(&mut cooldowns, 0, &ev_inst, "player", 11.5));

        let ev_all = Event {
            name: "On Enter".into(),
            trigger: Some(hydra::TriggerBlock {
                reactivate_after_timer: true,
                reactivate_time: 5.0,
                deactivate_for: hydra::DeactivateFor::Everyone,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(trigger_ready_and_arm(&mut cooldowns, 1, &ev_all, "player", 1.0));
        assert!(!trigger_ready_and_arm(&mut cooldowns, 1, &ev_all, "spn.npc_a", 3.0));
        assert!(trigger_ready_and_arm(&mut cooldowns, 1, &ev_all, "spn.npc_a", 6.5));
    }
}
