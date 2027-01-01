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
use swtor_story::hydra::{self, Script, Trigger};
use swtor_story::phase_access::{Entrant, PhaseAccess};
use swtor_story::quests::MapTarget;

use crate::{Game, QuestIndex};

mod phase_walls;

use phase_walls::{PhaseRecords, PhaseSpace, PhaseWall, WallEffects};

/// How near the player must come to the place of a volume the area lacks
/// (an estimate: a hallway volume's reach).
const STAND_IN_REACH_M: f32 = 10.0;
/// One NPC: its record, which several NPCs can share, and a number that tells
/// those apart.
type NpcKey = (String, u64);

/// Set in an [`NpcKey`]'s number for the area's placed NPCs, which are counted
/// by record. The others carry their unit's id.
const PLACED_NPC: u64 = 1 << 63;

/// The mission steps that let the player into each phase, once read.
static PHASE_ACCESS: std::sync::OnceLock<PhaseAccess> = std::sync::OnceLock::new();

#[derive(Default)]
pub struct Triggers {
    area: String,
    /// Which loading of an area these were read for: a flashpoint started
    /// over loads the same area again.
    generation: u32,
    volumes: Vec<(Trigger, Script)>,
    /// The volumes the player stands in.
    inside: HashSet<usize>,
    /// Previous player position (metres, Bevy space) for segment-sweep tests.
    prev_player_pos: Option<[f32; 3]>,
    /// The volumes each NPC stands in.
    npc_inside: HashMap<NpcKey, HashSet<usize>>,
    /// Previous NPC positions for segment-sweep tests.
    prev_npc_pos: HashMap<NpcKey, [f32; 3]>,
    /// The NPC names and volumes the script registry was last told of.
    npc_members: HashSet<(String, usize)>,
    /// Cooldown deadlines (elapsed area seconds) keyed by `(volume_idx, event_name, scope_key)`.
    cooldowns: HashMap<(usize, String, String), f32>,
    /// The groups of actions the volumes have run for the player, each by its
    /// volume, its event and [`VolumeOutcome::group`]. None of them runs again
    /// until [`forget_stay`] takes it out.
    ran: HashSet<(usize, &'static str, usize)>,
    /// Elapsed seconds in the current area for trigger cooldowns and heartbeats.
    area_clock: f32,
    /// Accumulated seconds toward the next 1.0 s heartbeat tick (cadence explicitly inferred per HYDRA-PARITY-SPEC §8).
    heartbeat_accum: f32,
    /// Whether `On Phase Needs Continue` has fired for the current area.
    phase_continue_fired: bool,
    /// The walls at the entrances of phases, and the ways into areas that
    /// are phases.
    walls: Vec<PhaseWall>,
    /// The walls the player is in or touches.
    at_walls: HashSet<usize>,
    /// Set on the first tick after area load, so arriving in an entrance does
    /// not send the player back.
    walls_seeded: bool,
    /// The walls' open and closed effects.
    wall_effects: WallEffects,
    /// The phases of the area that have a script, and whether the player is in
    /// them.
    spaces: Vec<PhaseSpace>,
    /// The (quest, variable) pairs the phases' scripts were just asked to set,
    /// and the `area_clock` until which the stand-in places leave them alone. A
    /// script can wait before it sets one.
    phase_sets: HashMap<(String, String), f32>,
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
    /// Area-level phase scripts (`hyd.<area_or_phase_prefix>.*` phase
    /// controllers), discovered once per area. The scripts that phase records
    /// name are in `spaces`.
    area_spinups: Option<Vec<Script>>,
    /// Those that played or fired, while their conditions still hold.
    spun: HashSet<String>,
    /// Those whose mission variables were set, while their conditions still
    /// hold. That can be later than the rest ([`spinup_sets`]).
    hooked: HashSet<String>,
    /// The scene opened here last, by its number, and what opened it.
    opened: Option<(u64, Opener)>,
    /// What opened scenes the player left. Each opens its scene again only
    /// once the player has gone away and come back.
    left: Vec<Opener>,
    /// The last scene the player left that was looked at here.
    left_scene: Option<u64>,
    /// The quest log, player level, `PhaseState::dirty_epoch` and class the
    /// volumes and phase walls were last worked out for.
    last_log_fingerprint: u64,
    /// The mission variables the phases were last judged by. The volumes do
    /// not follow these, so they have a fingerprint of their own.
    last_variables: u64,
    last_player_level: u8,
    last_phase_epoch: u64,
    last_class: Option<String>,
    /// Whether [`PHASE_ACCESS`] was read by then.
    knew_access: bool,
    /// Whether the missions were read by then, and how many people and objects
    /// the area had.
    last_places: (bool, usize, usize),
}

/// Where the player's missions have something for them to do in this area: the
/// places of the people to talk to, of the objects to use and of the foes to
/// defeat. A task that is done already has none.
fn task_places(game: &Game, missions: &swtor_story::quests::Missions) -> Vec<[f32; 3]> {
    let log = &game.world.quests;
    let waits = |record: &str| {
        let tasks = missions.talks(record).iter().chain(missions.kills(record));
        tasks.into_iter().any(|task| {
            missions.by_index(task.mission).is_some_and(|m| {
                !m.hidden
                    && log.step(m.id) == Some(task.step)
                    && (task.count <= 0 || log.task_count(m.id, task.key) < task.count)
            })
        })
    };
    let people = game
        .npcs
        .iter()
        .filter(|npc| waits(&npc.record))
        .map(|npc| crate::to_bevy(npc.position).to_array());
    let objects = game
        .interactables
        .iter()
        .filter(|object| waits(&object.record))
        .map(|object| object.position);
    people.chain(objects).collect()
}

/// What opened a scene.
#[derive(Debug, Clone, PartialEq)]
enum Opener {
    /// A volume, by its place in the list.
    Volume(usize),
    /// A stand-in place, by its mission and variable, and where it is.
    Place((String, String), Vec3),
    /// A phase script's ambush, by the script, and where its NPC stood.
    Ambush(String, Vec3),
}

impl Triggers {
    /// Notes what opened the conversation that has just begun.
    fn note_opened(&mut self, game: &Game, opener: Opener) {
        if game.talk.is_some()
            && let Some(scene) = game.scene.open()
        {
            self.opened = Some((scene, opener));
        }
    }

    /// Keeps a scene the player has just left from opening again under their
    /// feet. `scene` is the last one they left.
    fn note_left(&mut self, scene: Option<u64>) {
        let opened = self.opened.take();
        if scene == self.left_scene {
            return;
        }
        self.left_scene = scene;
        // A phase's script runs again when the player goes in again. Until they
        // leave the phase, no stand-in place does its tasks.
        for space in self.spaces.iter().filter(|s| s.is_entered()) {
            if let Some(script) = &space.script {
                let sets = script.sets("On Enter");
                self.phase_sets
                    .extend(sets.into_iter().map(|set| (set, f32::INFINITY)));
            }
        }
        let Some((_, opener)) = opened.filter(|(of, _)| Some(*of) == scene) else {
            return;
        };
        match &opener {
            Opener::Volume(volume) => {
                self.cooldowns.retain(|(of, ..), _| of != volume);
                self.ran.retain(|(of, ..)| of != volume);
            }
            Opener::Place(key, _) => {
                self.fired.insert(key.clone());
            }
            Opener::Ambush(script, _) => {
                self.spun.insert(script.clone());
            }
        }
        self.left.push(opener);
    }

    /// Lets the scenes the player left open again, once they have gone away
    /// from what opened them. `me` is where they stand.
    fn forget_left(&mut self, me: [f32; 3]) {
        let away = |at: &Vec3| Vec3::from(me).distance(*at) > STAND_IN_REACH_M;
        for opener in std::mem::take(&mut self.left) {
            match &opener {
                Opener::Volume(i) if self.volumes.get(*i).is_none_or(|v| !v.0.contains(me)) => {}
                Opener::Place(key, at) if away(at) => {
                    self.fired.remove(key);
                }
                Opener::Ambush(script, at) if away(at) => {
                    self.spun.remove(script);
                }
                _ => self.left.push(opener),
            }
        }
    }
}

/// Bounded heartbeat cadence in seconds for `On Heartbeat` and
/// `On GlobalHeartbeat` (explicitly inferred per `docs/HYDRA-PARITY-SPEC.md` §8).
const HEARTBEAT_INTERVAL_S: f32 = 1.0;

/// How long, in seconds, a stand-in place leaves a task to the script of a
/// phase the player has just entered or left. OpenHero's own number.
const PHASE_SCRIPT_S: f32 = 10.0;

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
    .any(|ev| {
        script
            .event_named(ev)
            .is_some_and(|e| !e.actions.is_empty())
    })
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
        hydra::DeactivateFor::Everyone
        | hydra::DeactivateFor::Uninitialized
        | hydra::DeactivateFor::Other(_) => {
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

/// Whether an event is over for good once it has run. Its record switches the
/// trigger off for somebody and names no timer that switches it on again.
fn runs_once(event: &hydra::Event) -> bool {
    event.trigger.as_ref().is_some_and(|trigger| {
        !trigger.reactivate_after_timer
            && matches!(
                trigger.deactivate_for,
                hydra::DeactivateFor::Instigator
                    | hydra::DeactivateFor::Group
                    | hydra::DeactivateFor::Everyone
            )
    })
}

/// The player has left a volume, so its groups of actions can run again the
/// next time. Those of an event that [`runs_once`] stay done.
///
/// While the player is inside, a change of the missions or of an object's state
/// tests "On Enter" again. The actions often make such a change themselves, so
/// without this memory a volume would run again and again.
fn forget_stay(ran: &mut HashSet<(usize, &'static str, usize)>, volume: usize, script: &Script) {
    ran.retain(|(of, event, _)| *of != volume || script.event_named(event).is_some_and(runs_once));
}

/// Whether an action plays a conversation, in person or as an ambush. A
/// transmission is a single line that the player only hears.
pub fn is_conversation_action(a: &hydra::Action) -> bool {
    a.name.contains("Conversation") && a.arg.starts_with("cnv.")
}

/// Actions in blocks that each start at their own time, in seconds.
type Blocks = Vec<(f32, Vec<hydra::Action>)>;

#[derive(Default)]
struct VolumeOutcome {
    waited_hooks: Vec<(String, String)>,
    conversations: Vec<String>,
    /// The other actions.
    blocks: Blocks,
    /// Which group of the event the actions are from, by its place. Groups
    /// that are drawn by chance count as one.
    group: usize,
}

/// The blocks of a group with only the actions that `keep` lets through.
fn kept_blocks(group: &hydra::Group, keep: impl Fn(&hydra::Action) -> bool) -> Blocks {
    let mut blocks = crate::hydra_runner::group_action_slices(group);
    for (_, actions) in &mut blocks {
        actions.retain(|action| keep(action));
    }
    blocks.retain(|(_, actions)| !actions.is_empty());
    blocks
}

fn evaluate_volume_event(
    script: &Script,
    event_name: &str,
    eval_ctx: &crate::hydra_runner::conditions::EvalContext,
    missions: &swtor_story::quests::Missions,
    talk_open: bool,
) -> VolumeOutcome {
    let Some(event) = script.event_named(event_name) else {
        return VolumeOutcome::default();
    };
    let Some(group) = crate::hydra_runner::select_group_with_ctx(script, event, eval_ctx) else {
        return VolumeOutcome::default();
    };
    let waited_hooks: Vec<(String, String)> = group
        .sets()
        .into_iter()
        .filter(|(quest, variable)| missions.waits_on_hook(&eval_ctx.log, quest, variable))
        .collect();
    let explicit_true =
        crate::hydra_runner::conditions::eval_group_in_script(script, group, eval_ctx)
            == Some(true);
    let all_quests_held = !group.conditions.is_empty()
        && group.conditions.iter().all(|c| {
            c.subject
                .as_ref()
                .and_then(|t| hydra::split_variable(&t.name))
                .and_then(|(quest, _)| missions.find(&quest))
                .is_some_and(|m| {
                    matches!(
                        eval_ctx.log.progress(m.id),
                        Some(sim::quests::Progress::At(_))
                    )
                })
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
    let blocks = kept_blocks(group, |a| {
        !a.name.trim().eq_ignore_ascii_case("Set Quest State") && !is_conversation_action(a)
    });
    let by_chance = |g: &hydra::Group| g.weight.is_some_and(|weight| weight > 0);
    let place = event
        .groups
        .iter()
        .position(|g| std::ptr::eq(g, group) || (by_chance(group) && by_chance(g)))
        .unwrap_or_default();
    VolumeOutcome {
        waited_hooks,
        conversations,
        blocks,
        group: place,
    }
}

/// Mixes numbers into one, which changes when any of them does.
fn fingerprint(numbers: impl Iterator<Item = u64>) -> u64 {
    numbers.fold(0xcbf2_9ce4_8422_2325, |h: u64, n| {
        (h ^ n).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn quest_log_fingerprint(log: &sim::quests::Log) -> u64 {
    fingerprint(log.iter().flat_map(|(quest, progress)| {
        let step = match progress {
            sim::quests::Progress::At(s) => s as u64,
            sim::quests::Progress::Done => u64::MAX,
        };
        [quest, step]
    }))
}

/// What the entry rules of a phase read besides the missions' steps: the
/// mission variables, and the missions finished an earlier time.
fn variables_fingerprint(log: &sim::quests::Log) -> u64 {
    fingerprint(
        log.variables()
            .flat_map(|(id, value)| [id, value as u64])
            .chain(log.finished_before()),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn walk_into_triggers(
    mut commands: Commands,
    time: Res<Time>,
    mut game: ResMut<Game>,
    mut walk: ResMut<viewer::Walk>,
    mut index: ResMut<QuestIndex>,
    parsed: Option<Res<openhero_state::ParsedAreaCache>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    phase_state: Option<Res<openhero_state::phases::PhaseState>>,
    phased_placeables: Option<Res<openhero_state::phases::PhasedPlaceables>>,
    generation: Option<Res<openhero_state::AreaGeneration>>,
    loading: (
        Option<Res<crate::area_stream::PendingAreaBuild>>,
        Option<Res<crate::area_stream::RevealArea>>,
    ),
    mut state: Local<Triggers>,
    mut frame: Local<u32>,
) {
    state.area_clock += time.delta_secs().clamp(0.0, 0.25);
    *frame = frame.wrapping_add(1);
    if !(*frame).is_multiple_of(6) {
        return;
    }
    let (Some(parsed), Some(install), Some(catalog)) = (parsed, install, catalog) else {
        return;
    };
    let generation = generation.map_or(0, |g| g.0);
    let entered_area = state.area != parsed.0.area_id || state.generation != generation;
    // The option that hides open walls is switched in the menu, so the
    // effects follow it while the menu is open.
    if !entered_area && let Some(player) = game.world.unit(viewer::PLAYER) {
        let triggers = &mut *state;
        phase_walls::update_effects(
            &mut commands,
            &install.0,
            &mut triggers.wall_effects,
            &mut triggers.walls,
            crate::to_bevy(player.position),
            game.menu.gameplay.graphics.hide_open_phase_walls,
        );
    }
    if game.talk.is_some() || game.menu.open {
        return;
    }
    if entered_area {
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
        static PHASE_RECORDS: std::sync::OnceLock<PhaseRecords> = std::sync::OnceLock::new();
        let none = PhaseRecords::new();
        let phase_records = if p_triggers.is_empty() && notes.iter().all(|n| n.link_area.is_none())
        {
            &none
        } else {
            PHASE_RECORDS.get_or_init(|| read_phase_records(&install.0, &catalog.0))
        };
        let mut walls = phase_walls::build(
            &parsed.0.area_id,
            &notes,
            &p_triggers,
            phase_records,
            &|id| crate::area_exits::area_exists(&install.0, id),
        );
        let area_phase = read_area_phase(&install.0, &catalog.0, &parsed.0.area_id);
        let mut spaces = phase_walls::spaces(
            &parsed.0.area_id,
            &p_triggers,
            phase_records,
            area_phase.as_ref(),
        );
        if let Some(pp) = phased_placeables.as_deref() {
            // A door inside this area opens and closes by its own rules.
            for wall in walls.iter_mut().filter(|w| w.dest_area.is_some()) {
                let at = wall.centre();
                for entry in &pp.entries {
                    if entry.collision_instances.is_empty() {
                        continue;
                    }
                    if let Some(id) = entry.interactable_id
                        && let Some(item) = game.interactables.iter().find(|i| i.id == id)
                        && Vec3::from(item.position).distance_squared(at) <= 3.5 * 3.5
                    {
                        wall.placed_colliders.extend(&entry.collision_instances);
                    }
                }
            }
        }
        info!(
            "area triggers: {} active volumes, {} phase walls and {} phases with a script in {}",
            volumes.len(),
            walls.len(),
            spaces.len(),
            parsed.0.area_id
        );
        for wall in &mut state.walls {
            phase_walls::stop_effect(&mut commands, wall);
        }
        let wall_effects = std::mem::take(&mut state.wall_effects);
        // Phases share scripts, such as the one of a class's hangars.
        let mut scripts: HashMap<u64, Option<Script>> = HashMap::new();
        let mut read_script = |id: u64| {
            scripts
                .entry(id)
                .or_insert_with(|| {
                    let (name, f) = catalog.0.fields_and_name_by_id(&install.0, id).ok()?;
                    Some(hydra::read(&name, &f.fields))
                })
                .clone()
        };
        for wall in &mut walls {
            wall.script = wall.script_id().and_then(&mut read_script);
        }
        for space in &mut spaces {
            space.script = read_script(space.script_id);
            if space.fills_area()
                && let Some(script) = &space.script
            {
                let mut moves = |event| {
                    moves_player(script, event, &mut |name| {
                        crate::hydra_runner::script_named(&install.0, &catalog.0, name)
                    })
                };
                space.moves_player = moves(phase_walls::ENTER);
                space.continue_moves_player = moves(phase_walls::CONTINUE);
            }
        }
        // Reading every mission takes seconds, so a thread does it, once.
        static READING: std::sync::Once = std::sync::Once::new();
        if !walls.is_empty() || !spaces.is_empty() {
            READING.call_once(|| {
                let (install, catalog) = (install.0.clone(), catalog.0.clone());
                std::thread::spawn(move || {
                    let _ = PHASE_ACCESS.set(PhaseAccess::load(&install, &catalog));
                });
            });
        }
        *state = Triggers {
            area: parsed.0.area_id.clone(),
            generation,
            volumes,
            walls,
            wall_effects,
            spaces,
            left_scene: game.scene.cancelled().map(|left| left.from),
            last_phase_epoch: u64::MAX,
            ..Default::default()
        };
    }

    state.note_left(game.scene.cancelled().map(|left| left.from));

    let log_fp = quest_log_fingerprint(&game.world.quests);
    let variables = variables_fingerprint(&game.world.quests);
    let phase_epoch = phase_state.as_ref().map_or(0, |ps| ps.0.dirty_epoch);
    let class = viewer::run_env::var("OPENHERO_CLASS").ok();
    let access = PHASE_ACCESS.get();
    let missions = index.loaded();
    let places = (
        missions.is_some(),
        game.npcs.len(),
        game.interactables.len(),
    );
    let state_changed = log_fp != state.last_log_fingerprint
        || variables != state.last_variables
        || game.player_level != state.last_player_level
        || phase_epoch != state.last_phase_epoch
        || class != state.last_class
        || access.is_some() != state.knew_access
        || places != state.last_places;
    let quest_or_phase_changed =
        log_fp != state.last_log_fingerprint || phase_epoch != state.last_phase_epoch;

    if state_changed {
        state.last_log_fingerprint = log_fp;
        state.last_variables = variables;
        state.last_player_level = game.player_level;
        state.last_phase_epoch = phase_epoch;

        let class_id = class.as_deref().and_then(|c| {
            catalog
                .0
                .id_by_name(&install.0, &swtor_combat_data::conditions::class_record(c))
        });
        state.knew_access = access.is_some();
        state.last_places = places;
        let tasks = missions.map_or_else(Vec::new, |missions| task_places(&game, missions));
        let entrant = Entrant {
            level: game.player_level.max(1),
            class: class_id,
            log: &game.world.quests,
            access,
        };
        for wall in &mut state.walls {
            wall.judge(&entrant, class.as_deref(), &tasks);
        }
        phase_walls::share_doorways(&mut state.walls);
        for wall in &state.walls {
            if !wall.placed_colliders.is_empty() {
                let collision = std::sync::Arc::make_mut(&mut walk.collision);
                for &idx in &wall.placed_colliders {
                    collision.set_instance_active(idx, wall.stops());
                }
            }
        }
        for space in &mut state.spaces {
            let refusal = space.rules.refusal(space.script.as_ref(), &entrant);
            space.open = refusal.is_none() || space.has_task(&tasks);
        }
        state.last_class = class;
    }

    let Some(me) = game
        .world
        .unit(viewer::PLAYER)
        .map(|u| crate::to_bevy(u.position).to_array())
    else {
        return;
    };
    state.forget_left(me);
    let triggers = &mut *state;
    let companion = game
        .world
        .unit(viewer::PLAYER)
        .and_then(|u| u.companion)
        .and_then(|id| game.world.unit(id))
        .map(|u| crate::to_bevy(u.position).to_array());
    phase_walls::update_solid(
        &mut triggers.walls,
        &mut walk.collision,
        me,
        companion,
        // This system runs on every sixth frame.
        time.delta_secs().clamp(0.0, 0.25) * 6.0,
    );
    if let Some(idx) = phase_walls::step(
        &triggers.walls,
        &mut triggers.at_walls,
        &mut triggers.walls_seeded,
        me,
    ) {
        let wall = &triggers.walls[idx];
        if let Some(reason) = wall.message() {
            info!("area triggers: closed phase wall {} ({reason})", wall.name);
            // The HUD puts a system message in the game's log as well.
            crate::hydra_runner::push_system_message(reason);
        } else if let Some(area) = wall.dest_area.clone() {
            info!("area triggers: phase entrance {} -> {area}", wall.name);
            crate::area_exits::ask_trip(crate::area_exits::Trip { area, path: None });
            return;
        }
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
                    info!(
                        "area triggers: granted flashpoint mission {title} at step {step}: {task}"
                    );
                    game.log.push(format!("New mission: {title}: {task}"));
                }
                (openhero_state::hooks().save_quests)(&mut game);
            }
        }
    }
    // The scripts of the phases the player goes into and out of. The area has
    // to be on the screen, because a script can start a scene, and the missions
    // have to be read, because they say which phases are open. A taxi flies
    // over phases without entering them.
    let clock = state.area_clock;
    state.phase_sets.retain(|_, until| *until > clock);
    if loading.0.is_none() && loading.1.is_none() && state.knew_access {
        let riding = crate::hydra_runner::travel_requests::on_taxi();
        let triggers = &mut *state;
        for (i, event) in phase_walls::crossings(&mut triggers.spaces, me, riding) {
            let space = &triggers.spaces[i];
            if event == "On Exit"
                && let Some(script) = &space.script
            {
                for set in script.sets("On Enter") {
                    triggers.phase_sets.remove(&set);
                }
            }
            let Some(script) = &space.script else {
                continue;
            };
            for event in phase_walls::events_of(event) {
                if !space.answers(event) {
                    continue;
                }
                info!(
                    "area triggers: phase {}: {} {event}",
                    space.name, script.name
                );
                let ctx = crate::hydra_runner::ActorContext {
                    self_actor: Some(script.name.clone()),
                    object_self: Some(script.name.clone()),
                    instigator: Some("player".to_string()),
                    phase_owner: Some("player".to_string()),
                    ..Default::default()
                };
                crate::hydra_runner::enqueue_event(&script.name, event, &triggers.area, false, ctx);
                let until = clock + PHASE_SCRIPT_S;
                let sets = script.sets(event).into_iter().map(|set| (set, until));
                triggers.phase_sets.extend(sets);
            }
        }
    }
    // What a volume or a stand-in place did: the variable it set and the
    // conversations it plays. Uses oriented-box `contains` plus segment-sweep
    // `intersects_segment` so fast movement cannot skip thin volumes.
    let prev_me = state.prev_player_pos.unwrap_or(me);
    state.prev_player_pos = Some(me);
    let now = state.area_clock;
    let mut eval_ctx: Option<crate::hydra_runner::conditions::EvalContext> = None;
    let mut fire: Vec<(String, String, Vec<String>, Opener)> = vec![];
    let mut scenes: Vec<(String, Opener)> = vec![];
    let mut now_inside = HashSet::new();
    let mut pass_through: Vec<usize> = Vec::new();
    {
        let Triggers {
            area,
            volumes,
            inside,
            npc_inside,
            prev_npc_pos,
            npc_members,
            cooldowns,
            ran,
            heartbeat_accum,
            phase_continue_fired,
            area_spinups,
            spaces,
            left,
            ..
        } = &mut *state;

        now_inside.extend(
            volumes
                .iter()
                .enumerate()
                .filter_map(|(i, (volume, _))| volume.contains(me).then_some(i)),
        );
        // Two volumes can share a script, so the ones left come first.
        for &i in inside.difference(&now_inside) {
            crate::hydra_runner::register_trigger_membership(&volumes[i].1.name, "player", false);
        }
        for &i in &now_inside {
            crate::hydra_runner::register_trigger_membership(&volumes[i].1.name, "player", true);
        }
        for (i, (volume, script)) in volumes.iter().enumerate() {
            let is_in = now_inside.contains(&i);
            let swept = !is_in && !inside.contains(&i) && volume.intersects_segment(prev_me, me);
            let reevaluate_inside = quest_or_phase_changed
                && is_in
                && inside.contains(&i)
                && !left.contains(&Opener::Volume(i));
            if (!is_in && !swept) || (inside.contains(&i) && !reevaluate_inside) {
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
            let ctx_ref = eval_ctx.get_or_insert_with(|| {
                crate::hydra_runner::conditions::EvalContext::in_play(
                    &game,
                    &parsed.0.area_id,
                    Default::default(),
                )
            });
            let outcome = evaluate_volume_event(
                script,
                "On Enter",
                ctx_ref,
                missions,
                game.talk.is_some() || !scenes.is_empty(),
            );
            if !outcome.blocks.is_empty() && ran.insert((i, "On Enter", outcome.group)) {
                let ctx = crate::hydra_runner::ActorContext {
                    self_actor: Some(script.name.clone()),
                    object_self: Some(script.name.clone()),
                    instigator: Some("player".to_string()),
                    phase_owner: Some("player".to_string()),
                    self_pos: Some(volume.centre),
                    ..Default::default()
                };
                crate::hydra_runner::enqueue_blocks(
                    &script.name,
                    Some(&script.name),
                    outcome.blocks,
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
                    fire.push((
                        quest,
                        variable,
                        outcome.conversations.clone(),
                        Opener::Volume(i),
                    ));
                }
            } else if let Some(c) = outcome.conversations.into_iter().next() {
                info!("area triggers: entered {}: its scene {c}", script.name);
                scenes.push((c, Opener::Volume(i)));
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
            forget_stay(ran, i, script);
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
            let ctx_ref = eval_ctx.get_or_insert_with(|| {
                crate::hydra_runner::conditions::EvalContext::in_play(
                    &game,
                    &parsed.0.area_id,
                    Default::default(),
                )
            });
            let outcome = evaluate_volume_event(
                script,
                "On Exit",
                ctx_ref,
                missions,
                game.talk.is_some() || !scenes.is_empty(),
            );
            if !outcome.blocks.is_empty() && ran.insert((i, "On Exit", outcome.group)) {
                let ctx = crate::hydra_runner::ActorContext {
                    self_actor: Some(script.name.clone()),
                    object_self: Some(script.name.clone()),
                    instigator: Some("player".to_string()),
                    phase_owner: Some("player".to_string()),
                    self_pos: Some(volume.centre),
                    ..Default::default()
                };
                crate::hydra_runner::enqueue_blocks(
                    &script.name,
                    Some(&script.name),
                    outcome.blocks,
                    area,
                    false,
                    None,
                    ctx,
                );
            }
            if let Some(c) = outcome.conversations.into_iter().next() {
                info!("area triggers: left {}: its scene {c}", script.name);
                scenes.push((c, Opener::Volume(i)));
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
            let mut active_npcs: Vec<(NpcKey, [f32; 3], bool)> = Vec::new();
            for u in &game.world.units {
                if u.id == viewer::PLAYER || !u.alive() {
                    continue;
                }
                if let Some((spn, _)) = game.foe_spawners.get(&u.id) {
                    active_npcs.push((
                        (spn.clone(), u64::from(u.id.0)),
                        crate::to_bevy(u.position).to_array(),
                        false,
                    ));
                }
            }
            let mut of_record: HashMap<&str, u64> = HashMap::new();
            for n in &game.npcs {
                let nth = of_record.entry(n.record.as_str()).or_default();
                *nth += 1;
                if !n.phased_out {
                    let is_comp = n.record.to_ascii_lowercase().contains(".companion.");
                    active_npcs.push((
                        (n.record.clone(), PLACED_NPC | *nth),
                        crate::to_bevy(n.stands_at()).to_array(),
                        is_comp,
                    ));
                }
            }
            for (key, pos, is_companion) in active_npcs {
                let before = prev_npc_pos.insert(key.clone(), pos);
                // An NPC that has not moved has entered and left nothing.
                if before == Some(pos) {
                    continue;
                }
                let prev = before.unwrap_or(pos);
                let actor = key.0.clone();
                let prev_in = npc_inside.entry(key).or_default();
                let mut cur_in = HashSet::new();
                for &i in &npc_volumes {
                    let (volume, script) = &volumes[i];
                    let is_in = volume.contains(pos);
                    let swept =
                        !is_in && !prev_in.contains(&i) && volume.intersects_segment(prev, pos);
                    if is_in {
                        cur_in.insert(i);
                    }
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
            // The scripts know NPCs by name. A name is in a volume while any
            // NPC of that name is.
            let members: HashSet<(String, usize)> = npc_inside
                .iter()
                .flat_map(|((name, _), volumes)| volumes.iter().map(|&i| (name.clone(), i)))
                .collect();
            for (name, i) in npc_members.difference(&members) {
                crate::hydra_runner::register_trigger_membership(&volumes[*i].1.name, name, false);
            }
            for (name, i) in &members {
                crate::hydra_runner::register_trigger_membership(&volumes[*i].1.name, name, true);
            }
            *npc_members = members;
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
                // A phase's own script gets it as the player goes in.
                let of_phase = |script: &Script| {
                    let mut own = spaces.iter().filter_map(|s| s.script.as_ref());
                    own.any(|s| s.name.eq_ignore_ascii_case(&script.name))
                };
                for script in area_scripts.iter().filter(|s| !of_phase(s)) {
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
                        crate::hydra_runner::enqueue_event(&script.name, ev_name, area, false, ctx);
                    }
                }
            }
        }
    }
    // A volume whose own conditions call for its conversation, with no
    // task waiting on it.
    if let Some((c, opener)) = scenes.into_iter().next()
        && game.talk.is_none()
    {
        play_scene(&mut game, &c, &install.0, &catalog.0);
        state.note_opened(&game, opener);
    }

    // Waiting tasks no volume of the area does: the place their scripts
    // name instead. A task the script of a phase was just asked to do is left
    // to that script, so that its scene plays once.
    let placed: HashSet<(String, String)> = state
        .volumes
        .iter()
        .flat_map(|(_, s)| s.sets("On Enter"))
        .chain(state.phase_sets.keys().cloned())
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
        let spot = speaker.map(|n| crate::to_bevy(n.stands_at())).or_else(|| {
            targets.iter().find_map(|t| match t {
                MapTarget::Spawner { spawner, .. } => game
                    .npcs
                    .iter()
                    .find(|n| !n.phased_out && n.record.eq_ignore_ascii_case(spawner))
                    .map(|n| crate::to_bevy(n.stands_at())),
                _ => None,
            })
        });
        let Some(spot) = spot else {
            continue;
        };
        if Vec3::from(me).distance(spot) <= STAND_IN_REACH_M {
            info!("area triggers: reached the place of {quest} {variable} (no volume in the area)");
            state.fired.insert(key.clone());
            fire.push((quest, variable, conversations, Opener::Place(key, spot)));
        }
    }

    for (quest, variable, conversations, opener) in fire {
        let g = &mut *game;
        // Leaving the scene takes the variable back too, so it can open again.
        if g.talk.is_none()
            && !conversations.is_empty()
            && missions.waits_on_hook(&g.world.quests, &quest, &variable)
        {
            g.begin_scene();
        }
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
                state.note_opened(g, opener);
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

/// Every phase of the install by its name without `phs.`.
fn read_phase_records(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> PhaseRecords {
    catalog
        .fields_starting_with(install, "phs.")
        .into_iter()
        .filter_map(|(name, f)| {
            let name = name.to_ascii_lowercase().strip_prefix("phs.")?.to_string();
            Some((name, fmt_swtor::gom::known::PhaseRecord::from_fields(&f)))
        })
        .collect()
}

/// The phase that fills a whole area, by its name without `phs.`, when there is
/// one: a flashpoint, a stronghold or a class's ship.
fn read_area_phase(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    area_id: &str,
) -> Option<(String, fmt_swtor::gom::known::PhaseRecord)> {
    use fmt_swtor::gom::phase_modes;
    let instances = catalog
        .fields_by_name(install, phase_modes::PHASE_INSTANCES)
        .ok()?;
    let phase = phase_modes::phase_of_area(&instances, area_id.parse().ok()?)?;
    let (name, fields) = catalog.fields_and_name_by_id(install, phase).ok()?;
    let name = name.to_ascii_lowercase().strip_prefix("phs.")?.to_string();
    let record = fmt_swtor::gom::known::PhaseRecord::from_fields(&fields);
    Some((name, record))
}

/// Whether an event of a script moves the player, itself or through a script it
/// runs. `read` finds a script by its name. Conditions are not looked at.
fn moves_player(
    script: &Script,
    event: &str,
    read: &mut dyn FnMut(&str) -> Option<std::sync::Arc<Script>>,
) -> bool {
    fn search(
        script: &Script,
        event: &str,
        read: &mut dyn FnMut(&str) -> Option<std::sync::Arc<Script>>,
        seen: &mut HashSet<(String, String)>,
    ) -> bool {
        let place = (script.name.to_ascii_lowercase(), event.to_ascii_lowercase());
        if !seen.insert(place) {
            return false;
        }
        let Some(event) = script.event_named(event) else {
            return false;
        };
        event.actions.iter().filter(|a| !a.ignored).any(|action| {
            match action.name.to_ascii_lowercase().as_str() {
                "teleport to" | "move to checkpoint" | "travel to" | "travel to via path" => true,
                "execute hydra script" => {
                    let arg = action.arg.trim();
                    if !arg.starts_with("hyd.") {
                        // An event of the same script.
                        return search(script, &format!("On Custom:{arg}"), read, seen);
                    }
                    swtor_world::elevators::script_call(arg).is_some_and(|(name, event)| {
                        read(&name).is_some_and(|called| search(&called, &event, read, seen))
                    })
                }
                _ => false,
            }
        })
    }
    search(script, event, read, &mut HashSet::new())
}

/// Finds the scripts that run while the area is loaded, once for each area:
/// phase controllers and scripts with an `On Spinup` event. `phase_scripts` are
/// the scripts, in lower case, that the area's phases name as their own. Their
/// "On Enter" and "On Exit" run as the player goes into the phase and out of it
/// ([`phase_walls::crossings`]), so only their "On Spinup" is wanted here.
fn discover_area_phase_scripts(
    game: &Game,
    missions: &swtor_story::quests::Missions,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    area_id: &str,
    phase_scripts: &HashSet<String>,
) -> Vec<Script> {
    let area_u64 = area_id.parse::<u64>().ok();
    let mut prefixes: Vec<String> = Vec::new();
    let mut add_prefix_from = |record: &str| {
        let rest = record.split_once('.').map(|(_, r)| r).unwrap_or(record);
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
    ranked.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (p, _) in ranked.into_iter().take(2) {
        if !prefixes.contains(&p) {
            prefixes.push(p);
        }
    }

    let mut scripts: Vec<Script> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for prefix in &prefixes {
        for (name, fields) in catalog.fields_starting_with(install, &format!("hyd.{prefix}.")) {
            if seen.contains(&name) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let script = hydra::read(&name, &fields.fields);
            let is_phase_ctrl = (lower.contains(".phase.") || lower.ends_with("phase_controller"))
                && !phase_scripts.contains(&lower);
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
/// phase controllers that no phase record names) and returns the non-ambush
/// Hydra actions to enqueue when its conditions hold.
fn collect_phase_actions(
    script: &Script,
    event_name: &str,
    log: &sim::quests::Log,
    republic: Option<bool>,
) -> Option<(Vec<(String, String)>, Blocks)> {
    let event = script.event_named(event_name)?;
    let group = crate::hydra_runner::select_group(script, event, log, republic)?;
    let sets = group.sets();
    let actions = kept_blocks(group, |a| {
        !a.name.trim().eq_ignore_ascii_case("Set Quest State")
            && !a.name.eq_ignore_ascii_case("Play Ambush Conversation")
            && !is_conversation_action(a)
    });
    Some((sets, actions))
}

/// The mission variables a phase's "On Spinup" script sets now, out of `sets`.
/// SWTOR makes a phase when somebody goes into it, so a script that belongs to
/// a phase of this area sets them once the player is in there. Going to the
/// phase is often the very task that waits for the variable.
///
/// The area may have no such phase, because it is in another area or its inside
/// is not marked. A task that is done by arriving on its map page is left to
/// that then ([`Missions::record_arrival`](swtor_story::quests::Missions::record_arrival)).
/// Every other variable is set at once, because nothing else would do it.
fn spinup_sets(
    script: &str,
    sets: Vec<(String, String)>,
    spaces: &[PhaseSpace],
    missions: &swtor_story::quests::Missions,
    log: &sim::quests::Log,
) -> Vec<(String, String)> {
    let mut own = spaces
        .iter()
        .filter(|s| s.script.as_ref().is_some_and(|of| of.name == script))
        .peekable();
    if own.peek().is_some() {
        return if own.any(PhaseSpace::is_entered) {
            sets
        } else {
            Vec::new()
        };
    }
    let arrivals: Vec<(String, String)> = missions
        .hooked_tasks(log)
        .into_iter()
        .filter(|(_, _, t)| {
            t.map_page.is_some()
                && t.text.is_some()
                && t.kills.is_empty()
                && t.talks.is_empty()
                && !t.wants_a_talk()
        })
        .filter_map(|(m, _, t)| Some((missions.by_index(m)?.name.clone(), t.hook.clone()?)))
        .collect();
    sets.into_iter()
        .filter(|(quest, variable)| {
            !arrivals
                .iter()
                .any(|(q, v)| q == quest && v.eq_ignore_ascii_case(variable))
        })
        .collect()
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
        let phase_scripts: HashSet<String> = state
            .walls
            .iter()
            .filter_map(|w| w.script.as_ref())
            // An "On Enter" that `spaces` does not run is left to this search.
            .chain(
                state
                    .spaces
                    .iter()
                    .filter(|s| !s.moves_player)
                    .filter_map(|s| s.script.as_ref()),
            )
            .map(|script| script.name.to_ascii_lowercase())
            .collect();
        let discovered =
            discover_area_phase_scripts(game, missions, install, catalog, &area_id, &phase_scripts);
        info!(
            "area triggers: {} area phase scripts in {area_id}",
            discovered.len()
        );
        state.area_spinups = Some(discovered);
    }

    let volume_names: HashSet<String> = state.volumes.iter().map(|(_, s)| s.name.clone()).collect();
    let mut play: Option<(String, String, String, Vec3)> = None;
    // Of each script: its name, its variables, and its blocks with their delays.
    type Queued = (String, Vec<(String, String)>, Vec<(f32, Vec<hydra::Action>)>);
    let mut queued_phase: Vec<Queued> = Vec::new();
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
                        && Vec3::from(me).distance(crate::to_bevy(n.stands_at()))
                            <= STAND_IN_REACH_M
                });
                if let Some(n) = near {
                    play = Some((
                        script.name.clone(),
                        action.arg.clone(),
                        n.name.clone(),
                        crate::to_bevy(n.stands_at()),
                    ));
                }
            }
            continue;
        }
        if let Some((sets, actions)) = collect_phase_actions(script, event_name, log, republic)
            && (!sets.is_empty() || !actions.is_empty())
        {
            holding.insert(script.name.clone());
            let sets = if state.hooked.contains(&script.name) {
                Vec::new()
            } else if event_name == "On Spinup" {
                spinup_sets(&script.name, sets, &state.spaces, missions, log)
            } else {
                sets
            };
            let actions = if state.spun.contains(&script.name) {
                Vec::new()
            } else {
                actions
            };
            if !sets.is_empty() || !actions.is_empty() {
                queued_phase.push((script.name.clone(), sets, actions));
            }
        }
    }
    state.spun.retain(|s| holding.contains(s));
    state.hooked.retain(|s| holding.contains(s));

    for (script_name, sets, actions) in queued_phase {
        if !sets.is_empty() {
            state.hooked.insert(script_name.clone());
        }
        for (quest, variable) in sets {
            let changes = missions.record_hook(&mut game.world.quests, &quest, &variable);
            if !changes.is_empty() {
                (openhero_state::hooks().report_mission_changes)(game, missions, changes);
                (openhero_state::hooks().save_quests)(game);
            }
        }
        if !actions.is_empty() {
            state.spun.insert(script_name.clone());
            info!(
                "area triggers: {script_name} spins up {} phase action(s)",
                actions.iter().map(|(_, block)| block.len()).sum::<usize>()
            );
            crate::hydra_runner::enqueue_blocks(
                &script_name,
                Some(&script_name),
                actions,
                &state.area,
                false,
                None,
                Default::default(),
            );
        }
    }

    let Some((script, conversation, npc, at)) = play else {
        return;
    };
    state.spun.insert(script.clone());
    game.begin_scene();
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
    state.note_opened(game, Opener::Ambush(script, at));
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

    /// Builds the phase walls of three starting planets from the installed
    /// game, and asks Tremel's chamber who may enter.
    #[test]
    fn the_installed_story_entrances_have_walls() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let records = read_phase_records(&install, &catalog);
        assert!(records.len() > 1_000, "{} phases", records.len());
        let mut tremel = None;
        for (area_id, phase) in [
            ("4611686022825732973", "kor_academy_tremel_chamber"),
            ("4611686019802841877", "hut_bounty_hunter_vexx_safehouse"),
            ("4611686019869492753", "tyt_knight_the_forge"),
        ] {
            let area = swtor_world::areas::ParsedArea::read(&install, area_id).unwrap();
            let notes = swtor_world::map_notes::load(&install, &catalog, area_id);
            let walls = phase_walls::build(
                area_id,
                &notes,
                &hydra::phase_triggers(&area),
                &records,
                &|id| crate::area_exits::area_exists(&install, id),
            );
            let names: Vec<&str> = walls.iter().map(|w| w.name.as_str()).collect();
            println!("{area_id}: {} walls: {names:?}", walls.len());
            assert!(
                names.iter().any(|n| n.to_ascii_lowercase().contains(phase)),
                "{phase} in {names:?}"
            );
            if tremel.is_none() {
                tremel = walls
                    .into_iter()
                    .find(|w| w.name.to_ascii_lowercase().contains(phase));
            }
        }

        let mut wall = tremel.unwrap();
        let access = PhaseAccess::load(&install, &catalog);
        let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
        let quest = missions
            .find("qst.location.korriban.class.sith_warrior.arm_yourself")
            .unwrap()
            .id;
        for (class, step, enters) in [
            ("sith_warrior", 5, false),
            ("sith_warrior", 6, true),
            ("jedi_knight", 6, false),
        ] {
            let mut log = sim::quests::Log::default();
            log.take(quest);
            log.set_step(quest, step);
            let entrant = Entrant {
                level: 5,
                class: catalog.id_by_name(
                    &install,
                    &swtor_combat_data::conditions::class_record(class),
                ),
                log: &log,
                access: Some(&access),
            };
            wall.judge(&entrant, None, &[]);
            assert_eq!(wall.open(), enters, "{class} on step {step}");
        }
    }

    /// A character of the highest level may enter the Eternity Vault, whose
    /// record asks for level 85.
    #[test]
    fn a_level_80_character_enters_the_eternity_vault() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let fields = catalog
            .fields_by_name(&install, "phs.location.flashpoint.raid.eternity_vault")
            .unwrap();
        let record = fmt_swtor::gom::known::PhaseRecord::from_fields(&fields);
        assert_eq!(record.required_level, Some(85));
        let rules = swtor_story::phase_access::EntryRules::of(&record);
        let log = sim::quests::Log::default();
        let entrant = |level: u8| Entrant {
            level,
            class: None,
            log: &log,
            access: None,
        };
        assert_eq!(rules.refusal(None, &entrant(80)), None);
        assert!(rules.refusal(None, &entrant(79)).is_some());
    }

    #[test]
    fn a_move_in_a_script_that_is_run_moves_the_player() {
        let script = |name: &str, event: &str, action: &str, arg: &str| Script {
            name: name.into(),
            events: vec![hydra::Event {
                name: event.into(),
                actions: vec![hydra::Action {
                    name: action.into(),
                    arg: arg.into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let run = "Execute Hydra Script";
        let bind = script(
            "hyd.bind",
            "On Custom:Move To Bind",
            "Teleport To",
            "mpn.bed",
        );
        let looped = script("hyd.loop", "On Custom:again", run, "hyd.loop:again");
        let mut read = |name: &str| {
            [&bind, &looped]
                .into_iter()
                .find(|s| s.name == name)
                .map(|s| std::sync::Arc::new(s.clone()))
        };
        for (action, arg, moves) in [
            ("Teleport To", "mpn.start", true),
            (run, "hyd.bind:Move To Bind", true),
            (run, "hyd.bind:Other", false),
            (run, "hyd.loop:again", false),
            (run, "hyd.gone:again", false),
            ("Play Music", "event.music", false),
        ] {
            let phase = script("hyd.phase", "On Enter", action, arg);
            let found = moves_player(&phase, "On Enter", &mut read);
            assert_eq!(found, moves, "{action} {arg}");
        }
    }

    /// Corellia's flashpoint moves the player to its start, and the Alderaan
    /// stronghold to its bind point through another script. The Imperial
    /// flagship moves nobody.
    #[test]
    fn the_installed_area_phases_that_move_the_player_are_known() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        for (area, moves) in [
            ("4611686309928804006", true),
            ("4611686359654927000", true),
            ("4611686351279967010", false),
        ] {
            let whole = read_area_phase(&install, &catalog, area).expect(area);
            let spaces = phase_walls::spaces(area, &[], &PhaseRecords::new(), Some(&whole));
            let (name, fields) = catalog
                .fields_and_name_by_id(&install, spaces[0].script_id)
                .unwrap();
            let script = hydra::read(&name, &fields.fields);
            let found = moves_player(&script, "On Enter", &mut |name| {
                crate::hydra_runner::script_named(&install, &catalog, name)
            });
            assert_eq!(found, moves, "{name}");
        }
    }

    /// The first chapter of Knights of the Fallen Empire. Its phase fills the
    /// area, and the phase's script launches the chapter and plays the first
    /// conversation once the player has arrived.
    #[test]
    fn the_installed_fallen_empire_launches_as_the_player_arrives() {
        const AREA: &str = "4611686303496684000";
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
        let whole = read_area_phase(&install, &catalog, AREA).expect("the area's phase");
        let mut spaces = phase_walls::spaces(AREA, &[], &PhaseRecords::new(), Some(&whole));
        assert_eq!(spaces.len(), 1, "{whole:?}");
        let (name, fields) = catalog
            .fields_and_name_by_id(&install, spaces[0].script_id)
            .unwrap();
        let script = hydra::read(&name, &fields.fields);
        for event in [phase_walls::ENTER, phase_walls::CONTINUE] {
            let moves = moves_player(&script, event, &mut |name| {
                crate::hydra_runner::script_named(&install, &catalog, name)
            });
            assert!(!moves, "{name} {event}");
        }
        spaces[0].script = Some(script.clone());

        let mission = missions.find("qst.exp.seasons.01.ep_01_the_hunt").unwrap();
        let mut log = sim::quests::Log::default();
        let step = missions.grant(&mut log, mission.id).unwrap();
        let access = PhaseAccess::load(&install, &catalog);
        let class = swtor_combat_data::conditions::class_record("jedi_knight");
        let entrant = Entrant {
            level: 60,
            class: catalog.id_by_name(&install, &class),
            log: &log,
            access: Some(&access),
        };
        assert_eq!(spaces[0].rules.refusal(Some(&script), &entrant), None);
        spaces[0].open = true;
        let crossed = phase_walls::crossings(&mut spaces, [0.0; 3], false);
        assert_eq!(crossed, [(0, phase_walls::ENTER)]);
        assert!(phase_walls::events_of(crossed[0].1).contains(&phase_walls::CONTINUE));
        assert!(spaces[0].answers(phase_walls::CONTINUE));

        let event = script.event_named(phase_walls::CONTINUE).unwrap();
        let ctx = crate::hydra_runner::conditions::EvalContext::minimal(&log, None);
        let group = crate::hydra_runner::select_group_with_ctx(&script, event, &ctx).unwrap();
        assert_eq!(
            group.conversations(),
            ["cnv.exp.seasons.01.ep_01.scene_01_arcann_fora"]
        );
        for (quest, variable) in group.sets() {
            missions.record_hook(&mut log, &quest, &variable);
        }
        println!(
            "the mission went from step {step} to {:?}",
            log.step(mission.id)
        );
        assert!(log.step(mission.id).unwrap() > step);
    }

    /// The Warrior meets Vemrin in the hallway, the Smuggler finds Reki and the
    /// Consular comes back to Yuon Par. Each scene is in the script of a phase,
    /// and plays on the way in, once.
    #[test]
    fn the_installed_phase_scripts_play_their_scene_once() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let records = read_phase_records(&install, &catalog);
        let access = PhaseAccess::load(&install, &catalog);
        let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
        // The area, the phase, the class, the mission, its step, what an
        // earlier step has set, and the scene.
        for (area_id, phase, class, quest, step, done, scene) in [
            (
                "4611686022825732973",
                "kor_academy_tremel_chamber",
                "sith_warrior",
                "qst.location.korriban.class.sith_warrior.arm_yourself",
                6,
                "qm_got_warblade",
                "cnv.location.korriban.class.sith_warrior.vemrin2",
            ),
            (
                "4611686019802843831",
                "ord_smuggler_rekis_house",
                "smuggler",
                "qst.location.ord_mantell.class.smuggler.desperate_times",
                3,
                "qm_killed_separatists",
                "cnv.location.ord_mantell.class.smuggler.reki",
            ),
            (
                "4611686019869492753",
                "tyt_consular_yuon_quarters",
                "jedi_wizard",
                "qst.location.tython.class.jedi_wizard.pilgrims",
                7,
                "qm_escaped_cave",
                "cnv.location.tython.class.jedi_consular_new.master_yuon_par",
            ),
        ] {
            let area = swtor_world::areas::ParsedArea::read(&install, area_id).unwrap();
            let volumes = hydra::phase_triggers(&area);
            let mut spaces = phase_walls::spaces(area_id, &volumes, &records, None);
            spaces.retain(|s| s.name == phase);
            assert_eq!(spaces.len(), 1, "{phase}");
            let (name, fields) = catalog
                .fields_and_name_by_id(&install, spaces[0].script_id)
                .unwrap();
            let script = hydra::read(&name, &fields.fields);
            spaces[0].script = Some(script.clone());

            let mission = missions.find(quest).unwrap();
            let mut log = sim::quests::Log::default();
            log.take(mission.id);
            log.set_step(mission.id, step);
            let (variable, _) = mission.variables.iter().find(|(_, n)| n == done).unwrap();
            let owner = swtor_story::talk::quest_of_variable(*variable);
            log.set_variable(owner, *variable, 1);

            let entrant = Entrant {
                level: 80,
                class: catalog.id_by_name(
                    &install,
                    &swtor_combat_data::conditions::class_record(class),
                ),
                log: &log,
                access: Some(&access),
            };
            assert_eq!(spaces[0].rules.refusal(Some(&script), &entrant), None);
            spaces[0].open = true;
            let room = volumes
                .iter()
                .find(|v| {
                    v.kind == hydra::TRIGGER_PHASE_INSIDE && v.name.eq_ignore_ascii_case(phase)
                })
                .unwrap();
            assert_eq!(
                phase_walls::crossings(&mut spaces, room.centre, false),
                [(0, "On Enter")]
            );
            assert!(spaces[0].answers("On Enter"));

            let event = script.event_named("On Enter").unwrap();
            let run = |log: &sim::quests::Log| {
                let ctx = crate::hydra_runner::conditions::EvalContext::minimal(log, None);
                let group = crate::hydra_runner::select_group_with_ctx(&script, event, &ctx);
                group.map_or_else(Default::default, |g| (g.conversations(), g.sets()))
            };
            let (scenes, sets) = run(&log);
            assert_eq!(scenes, [scene], "{phase}");
            for (quest, variable) in sets {
                missions.record_hook(&mut log, &quest, &variable);
            }
            assert_eq!(log.step(mission.id), Some(step + 1), "{phase}");
            let (again, _): (Vec<String>, Vec<(String, String)>) = run(&log);
            assert!(again.is_empty(), "{phase} plays {again:?} again");
        }
    }

    /// The Inquisitor's walk into Harkun's chamber, from Of Mind and
    /// Matter's last fight to The Plight Of The Acolyte, with the game's own
    /// conversations, script and volume.
    #[test]
    #[ignore = "reads the installed game"]
    fn harkuns_chamber_finishes_the_report() {
        const QUEST: &str = "qst.location.korriban.class.sith_sorcerer.of_mind_and_matter";
        const NEXT: &str = "qst.location.korriban.class.sith_sorcerer.plight_of_the_acolyte";
        const SCRIPT: &str =
            "hyd.location.korriban.class.sith_sorcerer.multi.trig_enter_harkuns_chambers";
        const HARKUN: &str = "cnv.location.korriban.class.sith_sorcerer.overseer_harkun";
        const KORRIBAN: &str = "4611686022825732973";
        let install = tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
        let id = |name: &str| {
            let at = missions.find(name).unwrap().id;
            missions.get(at).unwrap().id
        };
        let (quest, next) = (id(QUEST), id(NEXT));
        let open = |name: &str, log: &sim::quests::Log| {
            let talk = fmt_swtor::cnv::read(&catalog.fields_by_name(&install, name).unwrap())
                .expect("a conversation");
            let quests: HashMap<u64, fmt_swtor::qst::Quest> =
                swtor_story::talk::quests_checked(&talk)
                    .into_iter()
                    .filter_map(|id| {
                        let (_, fields) = catalog.fields_and_name_by_id(&install, id).ok()?;
                        Some((id, fmt_swtor::qst::read(&fields)?))
                    })
                    .collect();
            let start = swtor_story::talk::start(&talk, &quests, log, "sith_sorcerer", false);
            (talk, start)
        };
        let play = |name: &str, log: &mut sim::quests::Log| {
            let (talk, start) = open(name, log);
            let node = talk.node(start.expect("an opening")).unwrap();
            swtor_story::story::apply_node_in(&missions, log, node, Some(&talk));
            node.id
        };

        let mut log = sim::quests::Log::default();
        log.take(quest);
        log.set_step(quest, 5);
        for wave in 1..=3 {
            missions.record_kill(
                &mut log,
                &format!(
                    "enc.location.korriban.class.sith_sorcerer.of_mind_and_matter.end_spindralls_acolytes_wave{wave}"
                ),
            );
        }
        assert_eq!(log.step(quest), Some(8));
        play(
            "cnv.location.korriban.class.sith_sorcerer.spindrall",
            &mut log,
        );
        assert_eq!(log.step(quest), Some(9));
        assert_eq!(open(HARKUN, &log).1, None, "Harkun waits for the walk in");

        let area = swtor_world::areas::ParsedArea::read(&install, KORRIBAN).unwrap();
        assert!(
            hydra::area_triggers(&area)
                .iter()
                .any(|t| t.script == SCRIPT)
        );
        let script = hydra::read(
            SCRIPT,
            &catalog.fields_by_name(&install, SCRIPT).unwrap().fields,
        );
        let ctx = crate::hydra_runner::conditions::EvalContext::minimal(&log, Some(false));
        let entered = evaluate_volume_event(&script, "On Enter", &ctx, &missions, false);
        assert_eq!(entered.conversations, [HARKUN]);
        for (q, hook) in &entered.waited_hooks {
            missions.record_hook(&mut log, q, hook);
        }
        assert_eq!(log.step(quest), Some(10));

        assert_eq!(play(HARKUN, &mut log), 477);
        assert_eq!(log.progress(quest), Some(sim::quests::Progress::Done));
        assert!(
            log.step(next).is_some(),
            "The Plight Of The Acolyte is given"
        );
        // Walking in again does nothing.
        let ctx = crate::hydra_runner::conditions::EvalContext::minimal(&log, Some(false));
        let again = evaluate_volume_event(&script, "On Enter", &ctx, &missions, false);
        assert!(again.conversations.is_empty() && again.waited_hooks.is_empty());
    }

    #[test]
    fn a_changed_mission_variable_is_noticed_apart_from_the_steps() {
        let mut log = sim::quests::Log::default();
        log.take(1);
        let (steps, variables) = (quest_log_fingerprint(&log), variables_fingerprint(&log));
        log.set_variable(1, 2, 1);
        assert_eq!(quest_log_fingerprint(&log), steps);
        assert_ne!(variables_fingerprint(&log), variables);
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
        let eval_ctx = crate::hydra_runner::conditions::EvalContext::minimal(&log, Some(true));

        // With no held quest waiting on the hook and unconditioned group:
        // Set Quest State and conversation are filtered out of the blocks,
        // while Broadcast String and Execute Hydra Script remain.
        let outcome = evaluate_volume_event(&script, "On Enter", &eval_ctx, &missions, false);
        assert!(outcome.conversations.is_empty());
        assert_eq!(outcome.blocks.len(), 1);
        let (delay_s, actions) = &outcome.blocks[0];
        assert_eq!(*delay_s, 0.0);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].name, "Broadcast String");
        assert_eq!(actions[1].name, "Execute Hydra Script");

        // When a conversation is already open, no conversation is returned.
        let busy = evaluate_volume_event(&script, "On Enter", &eval_ctx, &missions, true);
        assert!(busy.conversations.is_empty());
        assert_eq!(busy.blocks[0].1.len(), 2);
    }

    #[test]
    fn a_volume_runs_again_only_when_its_record_allows_it() {
        let script = |reactivate_after_timer| Script {
            name: "hyd.test.trig".into(),
            events: vec![Event {
                name: "On Enter".into(),
                trigger: Some(hydra::TriggerBlock {
                    reactivate_after_timer,
                    reactivate_time: 1.0,
                    deactivate_for: hydra::DeactivateFor::Everyone,
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut ran = HashSet::new();
        assert!(ran.insert((3, "On Enter", 0)));
        assert!(!ran.insert((3, "On Enter", 0)), "still inside");
        assert!(ran.insert((3, "On Enter", 1)), "another group has its turn");
        // Somebody else's volume changes nothing.
        forget_stay(&mut ran, 4, &script(true));
        assert_eq!(ran.len(), 2);
        // A boarding pod crashes once.
        forget_stay(&mut ran, 3, &script(false));
        assert_eq!(ran.len(), 2);
        // A door opens every time.
        forget_stay(&mut ran, 3, &script(true));
        assert!(ran.is_empty());
    }

    /// The first boarding pod of the Esseles: it crashes, it opens, and then
    /// its droids come out.
    #[test]
    fn a_boarding_pods_actions_keep_their_times() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            eprintln!("skipped: no game install");
            return;
        };
        const POD: &str =
            "hyd.location.flashpoint.republic.act_one.capital.event.rep_airlock.trig_pod_1";
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let record = catalog.fields_by_name(&install, POD).unwrap();
        let script = hydra::read(POD, &record.fields);
        let event = script.event_named("On Enter").unwrap();
        assert!(runs_once(event));
        let blocks = kept_blocks(&event.groups[0], |a| !a.name.starts_with("Play"));
        let steps: Vec<(f32, &str)> = blocks
            .iter()
            .map(|(at, actions)| (*at, actions[0].arg.as_str()))
            .collect();
        assert_eq!(
            steps,
            [
                (0.75, "Crash"),
                (1.0, "Destroyed"),
                (2.0, "Open"),
                (2.5, "true")
            ]
        );
        // The script names one placed pod, by its id in the room file.
        let pod = blocks[0].1[0].subject.as_ref().and_then(|t| t.id);
        assert_eq!(pod, Some(4611686047086170496));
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
                        actions: vec![act(
                            "Area Cast",
                            "abl.flashpoint.bolster.buff_for_support_droid",
                        )],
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
        let (sets, actions) = collect_phase_actions(&script, "On Enter", &log, Some(true)).unwrap();
        assert!(sets.is_empty());
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].1[0].arg,
            "hyd.location.flashpoint.general.bolster_script:Black Talon / Esseles"
        );
    }

    /// A mission whose first step waits for a phase's script, and ends in the
    /// phase. `page` is the map page the task points to.
    fn phase_mission(page: Option<u64>) -> swtor_story::quests::Missions {
        use swtor_story::quests::{Mission, MissionStep, MissionTask, Missions};
        let step = |number, tasks| MissionStep {
            number,
            tasks,
            ..Default::default()
        };
        Missions::from_list(vec![Mission {
            id: 7,
            name: "qst.test.chamber".into(),
            steps: vec![
                step(
                    1,
                    vec![MissionTask {
                        number: 1,
                        key: 1,
                        count: 1,
                        text: Some("Enter the Chamber".into()),
                        hook: Some("hook_entered".into()),
                        map_page: page,
                        ..Default::default()
                    }],
                ),
                step(
                    2,
                    vec![MissionTask {
                        number: 1,
                        key: 2,
                        count: 1,
                        text: Some("Speak to the Hermit".into()),
                        ..Default::default()
                    }],
                ),
            ],
            ..Default::default()
        }])
    }

    #[test]
    fn a_phase_script_sets_its_variables_once_the_player_is_in_the_phase() {
        const SCRIPT: &str = "hyd.test.phase_chamber";
        let sets = || vec![("qst.test.chamber".to_string(), "hook_entered".to_string())];
        let missions = phase_mission(Some(0x55));
        let mut log = sim::quests::Log::default();
        log.take(7);
        log.set_step(7, 1);

        let records: PhaseRecords = [(
            "chamber".to_string(),
            fmt_swtor::gom::known::PhaseRecord {
                conditional_hydra_script: Some(9),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect();
        let room = hydra::PhaseTrigger {
            name: "chamber".into(),
            centre: [0.0; 3],
            half: [5.0; 3],
            yaw_rad: 0.0,
            kind: hydra::TRIGGER_PHASE_INSIDE,
        };
        let mut spaces = phase_walls::spaces("1", &[room], &records, None);
        assert_eq!(spaces.len(), 1);
        spaces[0].script = Some(Script {
            name: SCRIPT.into(),
            ..Default::default()
        });
        spaces[0].open = true;

        // Loaded outside, as after a restart of the game.
        phase_walls::crossings(&mut spaces, [100.0, 0.0, 0.0], false);
        assert!(spinup_sets(SCRIPT, sets(), &spaces, &missions, &log).is_empty());
        // Walked in.
        phase_walls::crossings(&mut spaces, [0.0; 3], false);
        assert_eq!(
            spinup_sets(SCRIPT, sets(), &spaces, &missions, &log),
            sets()
        );

        // Without the phase in the area, arriving on the map page does the
        // task. A task without a page has nothing else to do it.
        assert!(spinup_sets(SCRIPT, sets(), &[], &missions, &log).is_empty());
        let without_page = phase_mission(None);
        assert_eq!(
            spinup_sets(SCRIPT, sets(), &[], &without_page, &log),
            sets()
        );
    }

    #[test]
    fn a_scene_the_player_left_opens_again_after_they_have_gone_away() {
        let mut state = Triggers::default();
        let key = ("qst.a".to_string(), "hook_b".to_string());
        state.opened = Some((3, Opener::Place(key.clone(), Vec3::ZERO)));
        state.note_left(Some(3));
        assert!(state.fired.contains(&key), "not under their feet");
        state.forget_left([STAND_IN_REACH_M - 1.0, 0.0, 0.0]);
        assert!(state.fired.contains(&key));
        state.forget_left([STAND_IN_REACH_M + 1.0, 0.0, 0.0]);
        assert!(!state.fired.contains(&key));

        // One that was played to its end is not opened again.
        state.fired.insert(key.clone());
        state.opened = Some((5, Opener::Place(key.clone(), Vec3::ZERO)));
        state.note_left(Some(3));
        state.forget_left([STAND_IN_REACH_M + 1.0, 0.0, 0.0]);
        assert!(state.fired.contains(&key));
    }

    /// Of Mind and Matter at "Enter the Sacrificial Chamber": the character
    /// loads in outside the chamber, and then walks in.
    #[test]
    #[ignore = "reads the installed game"]
    fn the_sacrificial_chamber_waits_for_the_player() {
        const QUEST: &str = "qst.location.korriban.class.sith_sorcerer.of_mind_and_matter";
        const SCRIPT: &str = "hyd.location.korriban.class.sith_sorcerer.of_mind_and_matter.phase_the_sacrificial_chamber";
        const KORRIBAN: &str = "4611686022825732973";
        let install = tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
        let records = read_phase_records(&install, &catalog);
        let area = swtor_world::areas::ParsedArea::read(&install, KORRIBAN).unwrap();
        let volumes = hydra::phase_triggers(&area);
        let mut spaces = phase_walls::spaces(KORRIBAN, &volumes, &records, None);
        spaces.retain(|s| s.name == "kor_spindral");
        assert_eq!(spaces.len(), 1, "the chamber's inside is marked");
        let script = hydra::read(
            SCRIPT,
            &catalog.fields_by_name(&install, SCRIPT).unwrap().fields,
        );
        spaces[0].script = Some(script.clone());
        spaces[0].open = true;

        let quest = missions.find(QUEST).unwrap().id;
        let mut log = sim::quests::Log::default();
        log.take(quest);
        log.set_step(quest, 3);
        let run = |spaces: &[PhaseSpace], log: &mut sim::quests::Log| {
            let (sets, _) = collect_phase_actions(&script, "On Spinup", log, Some(false)).unwrap();
            for (q, variable) in spinup_sets(SCRIPT, sets, spaces, &missions, log) {
                missions.record_hook(log, &q, &variable);
            }
        };
        let room = volumes
            .iter()
            .find(|v| {
                v.kind == hydra::TRIGGER_PHASE_INSIDE && v.name.eq_ignore_ascii_case("kor_spindral")
            })
            .unwrap();
        let away = [room.centre[0] + 1000.0, room.centre[1], room.centre[2]];
        phase_walls::crossings(&mut spaces, away, false);
        run(&spaces, &mut log);
        assert_eq!(log.step(quest), Some(3), "nobody has walked in yet");
        phase_walls::crossings(&mut spaces, room.centre, false);
        run(&spaces, &mut log);
        assert_eq!(log.step(quest), Some(4));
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
        assert!(trigger_ready_and_arm(
            &mut cooldowns,
            0,
            &ev_inst,
            "player",
            1.0
        ));
        assert!(!trigger_ready_and_arm(
            &mut cooldowns,
            0,
            &ev_inst,
            "player",
            5.0
        ));
        // A different instigator is not blocked under Instigator scope.
        assert!(trigger_ready_and_arm(
            &mut cooldowns,
            0,
            &ev_inst,
            "spn.npc_a",
            5.0
        ));
        // After cooldown expires, player can trigger again.
        assert!(trigger_ready_and_arm(
            &mut cooldowns,
            0,
            &ev_inst,
            "player",
            11.5
        ));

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
        assert!(trigger_ready_and_arm(
            &mut cooldowns,
            1,
            &ev_all,
            "player",
            1.0
        ));
        assert!(!trigger_ready_and_arm(
            &mut cooldowns,
            1,
            &ev_all,
            "spn.npc_a",
            3.0
        ));
        assert!(trigger_ready_and_arm(
            &mut cooldowns,
            1,
            &ev_all,
            "spn.npc_a",
            6.5
        ));
    }
}
