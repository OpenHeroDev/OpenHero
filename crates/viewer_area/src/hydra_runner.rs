//! Shared timed Hydra script runner (`swtor_story::hydra`).
//!
//! Elevators, scripted placeables, trigger volumes, combat hooks, and
//! conversation endings all enqueue Hydra action groups here. Each group runs
//! as one or more concurrent [`Thread`]s with `Wait` delays, per-block
//! `hydActionTime` offsets, callback timers, screen/color/overlay fades,
//! `Teleport To`, `Travel To`, `Execute Hydra Script` (with recursion and
//! cascade limits), quest state updates, dynamic placeable state transitions,
//! encounter/NPC activation, and typed presentation/world command queues.

#[path = "hydra/actors.rs"]
pub mod actors;
#[path = "hydra/character_requests.rs"]
pub mod character_requests;
#[path = "hydra/commands.rs"]
pub mod commands;
#[path = "hydra/conditions.rs"]
pub mod conditions;
#[path = "hydra/owner_wait.rs"]
pub mod owner_wait;
#[path = "hydra/owners.rs"]
pub mod owners;
#[path = "hydra/queues.rs"]
pub mod queues;
#[path = "hydra/scenes.rs"]
pub mod scenes;
#[path = "hydra/script_items.rs"]
pub mod script_items;
#[path = "hydra/script_records.rs"]
pub mod script_records;
#[path = "hydra/timers.rs"]
pub mod timers;
#[path = "hydra/travel_requests.rs"]
pub mod travel_requests;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use bevy::prelude::*;
use swtor_story::hydra::{self, Action, Condition, Script};
use swtor_story::placeables::rules::object_key;
use swtor_world::elevators::{self, Marker};

use crate::Game;
use crate::area_stream::object_use;

#[allow(unused_imports)]
pub use actors::{
    PhaseDifficulty, actor_state, has_actor_tag, is_encounter_cleared, is_in_trigger,
    is_quick_travel_forbidden, phase_difficulty, register_trigger_membership, set_actor_state,
    set_actor_tag, set_encounter_cleared, set_phase_difficulty,
};
#[allow(unused_imports)]
pub use conditions::{EvalContext, eval_group, test_condition_with_ctx};
#[allow(unused_imports)]
pub use queues::{
    ActorContext, AnimCommand, AudioCommand, CameraShakeCommand, FadeState, GuiCommand,
    MovementCommand, SpaceCommand, VfxCommand, VisibilityCommand, WorldCommand, fade_state,
    take_anim_commands, take_audio_commands, take_camera_shakes, take_gui_commands,
    take_movement_commands, take_space_commands, take_vfx_commands, take_visibility_commands,
    take_world_commands,
};
#[allow(unused_imports)]
pub use timers::{
    clear_actor_callback_timers as cancel_actor_timers, schedule_callback_timer,
    start_phase_timed_run, stop_phase_timed_run,
};

/// Default longest time a blocking sequence may run before it is stopped, in seconds.
const LONGEST_RUN_S: f32 = 30.0;
/// How long the screen takes to come back when a fade ends while still black.
const RECOVER_FADE_S: f32 = 0.25;
/// Maximum `Execute Hydra Script` recursion depth per cascade.
pub const MAX_SCRIPT_DEPTH: u32 = 64;
/// Maximum total linked Hydra events fired in a single cascade.
pub const MAX_CASCADE_EVENTS: u32 = 1024;

/// One line of actions running: a group or action block of a script's event,
/// and when it may advance next after a `Wait` or `hydActionTime` offset.
#[derive(Debug, Clone)]
pub struct Thread {
    pub actions: Vec<Action>,
    pub next: usize,
    pub wait_until: f32,
    pub script_name: Option<String>,
    /// The script's event these actions come from.
    pub event: Option<String>,
    pub target: Option<String>,
    pub talk_object: Option<String>,
    pub ctx: ActorContext,
    pub depth: u32,
    /// What asked for it ([`viewer::cause`]). It tells whether it belongs to
    /// the scene that is open.
    pub cause: u64,
    /// Whether a condition before these actions could not be worked out. They
    /// run all the same.
    pub doubt: bool,
}

impl Thread {
    /// Whether these actions belong to a character's own script, which goes on
    /// beside everything else. One that fades the screen does not.
    fn in_background(&self) -> bool {
        self.ctx
            .self_actor
            .as_deref()
            .is_some_and(actors::is_one_character)
            && !self
                .actions
                .iter()
                .any(|a| a.name.trim().to_ascii_lowercase().starts_with("fade "))
    }
}

/// A fade under way: from one alpha/color to another over a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    pub from: f32,
    pub to: f32,
    pub start: f32,
    pub seconds: f32,
    pub color: [f32; 3],
}

impl Fade {
    pub fn alpha(&self, now: f32) -> f32 {
        if self.seconds <= 0.0 {
            return self.to;
        }
        let k = ((now - self.start) / self.seconds).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * k
    }
}

/// Payload for a queued Hydra script run.
#[derive(Debug, Clone)]
enum QueuedPayload {
    Actions(Vec<Action>),
    ScriptEvent { script: String, event: String },
}

/// A queued script group waiting to be picked up by [`run`].
#[derive(Debug, Clone)]
struct QueuedRun {
    title: String,
    /// The script a list of actions comes from. Its toolbox names the items,
    /// and its events are the ones a callback timer calls.
    script: Option<String>,
    payload: QueuedPayload,
    /// How long a list of actions waits before it starts, in seconds.
    delay_s: f32,
    area: String,
    hold_player: bool,
    talk_object: Option<String>,
    ctx: ActorContext,
    depth: u32,
    /// What asked for it ([`viewer::cause`]).
    cause: u64,
}

/// Active Hydra runner state.
#[derive(Resource)]
pub struct HydraRun {
    pub title: String,
    pub threads: Vec<Thread>,
    pub clock: f32,
    pub fade: Fade,
    pub area: String,
    pub skipped: HashSet<String>,
    pub left: bool,
    pub hold_player: bool,
    pub timeout_override: Option<f32>,
    /// The clock when the sequence under way began. The characters' own
    /// scripts can keep the clock running for a long time before that.
    pub began: f32,
}

impl HydraRun {
    /// Whether a sequence of the player's is under way, such as an elevator
    /// ride. The characters' own scripts run beside it and do not count.
    pub fn busy(&self) -> bool {
        self.threads.iter().any(|thread| !thread.in_background())
    }
}

static PENDING: OnceLock<Mutex<Vec<QueuedRun>>> = OnceLock::new();
static MARKERS: OnceLock<Mutex<HashMap<String, Marker>>> = OnceLock::new();
static FADE_ALPHA: AtomicU32 = AtomicU32::new(0);
static PLACEABLE_STATE_EPOCH: AtomicU64 = AtomicU64::new(0);
static SYSTEM_MESSAGES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static ABILITY_QUEUE: OnceLock<Mutex<Vec<AbilityRequest>>> = OnceLock::new();

/// An ability that a script has somebody use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbilityRequest {
    /// The ability's record.
    pub ability: String,
    /// The placed character who uses it ([`owners`]). `None` when the script
    /// belongs to nobody who could.
    pub caster: Option<String>,
    /// Whom it is used on.
    pub target: Option<String>,
}

fn pending() -> &'static Mutex<Vec<QueuedRun>> {
    PENDING.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn markers() -> &'static Mutex<HashMap<String, Marker>> {
    MARKERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn system_messages() -> &'static Mutex<Vec<String>> {
    SYSTEM_MESSAGES.get_or_init(|| Mutex::new(Vec::new()))
}

fn ability_queue() -> &'static Mutex<Vec<AbilityRequest>> {
    ABILITY_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

/// How opaque the screen is for an active Hydra fade, from 0 to 1.
pub fn fade_alpha() -> f32 {
    f32::from_bits(FADE_ALPHA.load(Ordering::Relaxed))
}

pub fn set_fade_alpha(a: f32) {
    let clamped = a.clamp(0.0, 1.0);
    FADE_ALPHA.store(clamped.to_bits(), Ordering::Relaxed);
    queues::update_fade_state(|fs| fs.alpha = clamped);
}

/// Pushes a center-screen system message (used by `Broadcast String` and
/// `Broadcast String From Player`).
pub fn push_system_message(msg: String) {
    if msg.is_empty() {
        return;
    }
    if let Ok(mut msgs) = system_messages().lock() {
        msgs.push(msg);
    }
}

/// Clears per-area script state when switching areas.
pub fn clear_area_state() {
    conditions::clear_condition_vars();
    actors::clear_area_registries();
    owners::clear();
    timers::clear_all_timers();
    queues::clear_all_queues();
    if let Ok(mut msgs) = system_messages().lock() {
        msgs.clear();
    }
    if let Ok(mut abls) = ability_queue().lock() {
        abls.clear();
    }
    if let Ok(mut q) = pending().lock() {
        q.clear();
    }
    PLACEABLE_STATE_EPOCH.fetch_add(1, Ordering::Relaxed);
    set_fade_alpha(0.0);
}

/// Monotonic counter incremented whenever [`apply_placeable_state`] updates
/// a record's dynamic state or area state clears.
pub fn placeable_state_epoch() -> u64 {
    PLACEABLE_STATE_EPOCH.load(Ordering::Relaxed)
}

/// Legacy helper retained for callers that do not yet hold [`PhaseState`];
/// placeable states now live in `openhero_state::phases::PhaseState`.
pub fn placeable_state(_record: &str) -> Option<String> {
    None
}

/// Bumps [`placeable_state_epoch`] when a placeable state resets.
pub fn clear_placeable_state(_record: &str) {
    PLACEABLE_STATE_EPOCH.fetch_add(1, Ordering::Relaxed);
}

/// The highest number among the running scripts that have a conversation yet to
/// play, and 0 without any. Only scripts that hold the player still count,
/// because those are stopped after [`LONGEST_RUN_S`].
static COMING_SCENE: AtomicU64 = AtomicU64::new(0);

fn plays_conversation(actions: &[Action]) -> bool {
    actions
        .iter()
        .any(|a| !a.ignored && crate::area_triggers::is_conversation_action(a))
}

/// Whether a script asked for since the scene with this number began has yet to
/// open its conversation.
pub fn scene_is_coming(scene: u64) -> bool {
    COMING_SCENE.load(Ordering::Relaxed) >= scene
        || pending().lock().is_ok_and(|q| {
            q.iter().any(|run| {
                run.hold_player
                    && run.cause >= scene
                    && matches!(&run.payload, QueuedPayload::Actions(a) if plays_conversation(a))
            })
        })
}

/// Drops what a scene asked for that the player has left, wherever it waits.
/// Calling it again does nothing.
pub fn drop_scene_requests(scene: viewer::CancelledScene) {
    if let Ok(mut q) = pending().lock() {
        q.retain(|run| !scene.asked_for(run.cause));
    }
    timers::drop_scene_timers(scene);
    commands::drop_scene_commands(scene);
    scenes::drop_held_back(scene);
}

/// Drains queued center-screen system messages (e.g. from `Broadcast String`).
pub fn take_system_messages() -> Vec<String> {
    system_messages()
        .lock()
        .map(|mut m| std::mem::take(&mut *m))
        .unwrap_or_default()
}

/// Drains the queued `Use Ability`, `Execute Ability` and `Area Cast` requests.
pub fn take_ability_requests() -> Vec<AbilityRequest> {
    ability_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// Enqueues a Hydra action list to run in `area`.
pub fn enqueue(title: &str, actions: Vec<Action>, area: &str, hold_player: bool) {
    enqueue_for_object(title, actions, area, hold_player, None);
}

/// Enqueues a Hydra action list to run in `area`, associating `talk_object`
/// (`plc.` record) with any delayed conversation opened by the sequence.
pub fn enqueue_for_object(
    title: &str,
    actions: Vec<Action>,
    area: &str,
    hold_player: bool,
    talk_object: Option<String>,
) {
    let ctx = ActorContext {
        object_self: talk_object.clone(),
        self_actor: talk_object.clone(),
        ..Default::default()
    };
    enqueue_actions_with_ctx(title, actions, area, hold_player, talk_object, ctx);
}

/// Enqueues a Hydra action list to run in `area` with explicit [`ActorContext`].
pub fn enqueue_actions_with_ctx(
    title: &str,
    actions: Vec<Action>,
    area: &str,
    hold_player: bool,
    talk_object: Option<String>,
    ctx: ActorContext,
) {
    let script = title.starts_with("hyd.").then_some(title);
    enqueue_script_actions(title, script, actions, area, hold_player, talk_object, ctx);
}

/// [`enqueue_actions_with_ctx`] for actions whose `script` is not their title.
/// An elevator's floor shows the panel's name as its title.
pub fn enqueue_script_actions(
    title: &str,
    script: Option<&str>,
    actions: Vec<Action>,
    area: &str,
    hold_player: bool,
    talk_object: Option<String>,
    ctx: ActorContext,
) {
    let blocks = vec![(0.0, actions)];
    enqueue_blocks(title, script, blocks, area, hold_player, talk_object, ctx);
}

/// Enqueues the action blocks of a script's group ([`group_action_slices`]).
/// Each block starts at its own time, in seconds from now.
pub fn enqueue_blocks(
    title: &str,
    script: Option<&str>,
    blocks: Vec<(f32, Vec<Action>)>,
    area: &str,
    hold_player: bool,
    talk_object: Option<String>,
    ctx: ActorContext,
) {
    let Ok(mut q) = pending().lock() else {
        return;
    };
    for (delay_s, actions) in blocks {
        if actions.is_empty() {
            continue;
        }
        q.push(QueuedRun {
            title: title.to_string(),
            script: script.map(str::to_string),
            payload: QueuedPayload::Actions(actions),
            delay_s,
            area: area.to_string(),
            hold_player,
            talk_object: talk_object.clone(),
            ctx: ctx.clone(),
            depth: 0,
            cause: viewer::cause(),
        });
    }
}

/// Enqueues running `script_fqn`'s `event` in `area` (resolving the script and
/// selecting the matching group inside [`run`]). Supports both `"On Custom:<event>"`
/// suffixes and direct event names such as `"On Death"` or `"On Enter Combat"`.
pub fn enqueue_custom(script_fqn: &str, event: &str, area: &str, hold_player: bool) {
    enqueue_event(
        script_fqn,
        event,
        area,
        hold_player,
        ActorContext::default(),
    );
}

/// Enqueues running `script_fqn`'s `event` in `area` with full [`ActorContext`].
pub fn enqueue_event(
    script_fqn: &str,
    event: &str,
    area: &str,
    hold_player: bool,
    ctx: ActorContext,
) {
    let script = script_fqn.trim();
    let event = event.trim();
    if script.is_empty() || event.is_empty() {
        return;
    }
    if let Ok(mut q) = pending().lock() {
        q.push(QueuedRun {
            title: format!("{script}:{event}"),
            script: None,
            payload: QueuedPayload::ScriptEvent {
                script: script.to_string(),
                event: event.to_string(),
            },
            delay_s: 0.0,
            area: area.to_string(),
            hold_player,
            talk_object: ctx.object_self.clone(),
            ctx,
            depth: 0,
            cause: viewer::cause(),
        });
    }
}

/// Normalizes an event name so bare hook suffixes resolve as `"On Custom:<event>"`
/// while `"On ..."` names pass through directly.
pub fn resolve_event_name(event: &str) -> String {
    let trimmed = event.trim();
    if trimmed.to_ascii_lowercase().starts_with("on ") {
        trimmed.to_string()
    } else {
        format!("On Custom:{trimmed}")
    }
}

fn find_script_event<'a>(script: &'a Script, raw_event: &str) -> Option<&'a hydra::Event> {
    let trimmed = raw_event.trim();
    if trimmed.is_empty() {
        return script
            .event_named("On Use")
            .or_else(|| script.event_named("On Trigger"));
    }
    let resolved = resolve_event_name(trimmed);
    script
        .event_named(&resolved)
        .or_else(|| script.event_named(trimmed))
        .or_else(|| {
            if resolved.eq_ignore_ascii_case("On Use") {
                script.event_named("On Trigger")
            } else {
                None
            }
        })
}

fn resolve_script_call(action: &Action, current_script: Option<&str>) -> Option<(String, String)> {
    let arg = action.arg.trim();
    if arg.contains(':') {
        return elevators::script_call(arg);
    }
    if let Some((script, event)) = arg.split_once(';') {
        let script = script.trim();
        if script.is_empty() {
            return None;
        }
        let event = event.trim();
        let ev = if event.is_empty() {
            "On Use".to_string()
        } else {
            resolve_event_name(event)
        };
        return Some((script.to_string(), ev));
    }
    if arg.starts_with("hyd.") {
        return Some((arg.to_string(), "On Custom".to_string()));
    }
    if !arg.is_empty() {
        if let Some(subj) = action
            .subject
            .as_ref()
            .map(|t| t.name.trim())
            .filter(|s| s.starts_with("hyd."))
        {
            return Some((subj.to_string(), resolve_event_name(arg)));
        }
        if let Some(cur) = current_script.filter(|s| !s.is_empty()) {
            return Some((cur.to_string(), resolve_event_name(arg)));
        }
    }
    None
}

/// Selects the matching group(s) of `event` using [`EvalContext`].
pub fn select_group_with_ctx<'a>(
    script: &Script,
    event: &'a hydra::Event,
    ctx: &EvalContext,
) -> Option<&'a hydra::Group> {
    select_groups_with_ctx(script, event, ctx)
        .into_iter()
        .next()
}

/// Selects one or more groups of `event` according to three-valued condition
/// logic, `hydFireAllPassingBlocks`, and `hydConditionWeight` weighted random draw.
/// A condition that cannot be worked out does not keep a script from running.
pub fn select_groups_with_ctx<'a>(
    script: &Script,
    event: &'a hydra::Event,
    ctx: &EvalContext,
) -> Vec<&'a hydra::Group> {
    if event.fire_all_passing_blocks {
        return event
            .groups
            .iter()
            .filter(|g| conditions::eval_group_in_script(script, g, ctx) != Some(false))
            .collect();
    }

    let mut fallback: Option<&hydra::Group> = None;
    let mut weighted_pool: Vec<(&hydra::Group, f32)> = Vec::new();
    let mut in_weighted_mode = false;

    for group in &event.groups {
        match conditions::eval_group_in_script(script, group, ctx) {
            Some(true) => {
                let w = group.weight.unwrap_or(0) as f32;
                if in_weighted_mode {
                    if w > 0.0 {
                        weighted_pool.push((group, w));
                    }
                } else if w > 0.0 {
                    in_weighted_mode = true;
                    weighted_pool.push((group, w));
                } else {
                    return vec![group];
                }
            }
            None if fallback.is_none() && !in_weighted_mode => fallback = Some(group),
            Some(false) | None => {}
        }
    }

    if !weighted_pool.is_empty() {
        let unit = conditions::next_weight_unit();
        return conditions::pick_weighted(&weighted_pool, unit)
            .into_iter()
            .collect();
    }
    fallback.into_iter().collect()
}

/// Whether one of the `groups` runs although a condition of it could not be
/// worked out.
fn in_doubt(script: &Script, groups: &[&hydra::Group], ctx: &EvalContext) -> bool {
    groups
        .iter()
        .any(|g| conditions::eval_group_in_script(script, g, ctx).is_none())
}

/// How long the log keeps quiet about a change that a script makes again.
const TOLD_AGAIN_AFTER: std::time::Duration = std::time::Duration::from_secs(60);
/// The most changes the log remembers, after which it forgets them all.
const MOST_TOLD: usize = 4096;

/// Writes a line for an action that shows, hides or moves somebody, puts them
/// on another side, or changes a mission. A script that does the same thing
/// again and again, such as one with a timer, gets one line a minute.
fn tell_change(thread: &Thread, action: &Action, name: &str, subject: Option<&str>) {
    const CHANGES: [&str; 20] = [
        "set active",
        "activate",
        "spawn",
        "deactivate",
        "despawn",
        "set active and owned",
        "deactivate dispensed encounter",
        "set faction",
        "force leash",
        "reset encounter",
        "teleport to",
        "use move point",
        "use walk path",
        "walk to",
        "run to",
        "set quest state",
        "set quest granted",
        "set quest failed",
        "set quest removed",
        "set attack wave",
    ];
    if !CHANGES.contains(&name) {
        return;
    }
    static TOLD: Mutex<Option<HashMap<String, std::time::Instant>>> = Mutex::new(None);
    let line = format!(
        "scripts: {} ({}) on {}: {} {} {}{}",
        thread.script_name.as_deref().unwrap_or("no script"),
        thread.event.as_deref().unwrap_or("no event"),
        thread.ctx.self_actor.as_deref().unwrap_or("nobody"),
        action.name.trim(),
        action.arg.trim(),
        subject.unwrap_or(""),
        if thread.doubt {
            ", although a condition before it could not be worked out"
        } else {
            ""
        },
    );
    let Ok(mut told) = TOLD.lock() else {
        return;
    };
    let told = told.get_or_insert_default();
    if told
        .get(&line)
        .is_some_and(|at| at.elapsed() < TOLD_AGAIN_AFTER)
    {
        return;
    }
    if told.len() >= MOST_TOLD {
        told.clear();
    }
    info!("{line}");
    told.insert(line, std::time::Instant::now());
}

/// Expands a selected [`hydra::Group`] into `(delay_offset_s, actions)` slices,
/// preserving per-`ActionBlock` `hydActionTime` offsets and filtering `hydIgnore`.
pub fn group_action_slices(group: &hydra::Group) -> Vec<(f32, Vec<Action>)> {
    if !group.action_blocks.is_empty() {
        return group
            .action_blocks
            .iter()
            .filter_map(|block| {
                let acts: Vec<Action> = block
                    .actions
                    .iter()
                    .filter(|a| !a.ignored)
                    .cloned()
                    .collect();
                (!acts.is_empty()).then_some((block.action_time.max(0.0), acts))
            })
            .collect();
    }
    let acts: Vec<Action> = group
        .actions
        .iter()
        .filter(|a| !a.ignored)
        .cloned()
        .collect();
    if acts.is_empty() {
        Vec::new()
    } else {
        vec![(0.0, acts)]
    }
}

/// Checks `hydTriggerBlock` reactivation cooldown for `(script, event)` and
/// records the new cooldown deadline when firing is allowed.
fn check_and_arm_trigger_cooldown(
    script_name: &str,
    event: &hydra::Event,
    ctx: &ActorContext,
) -> bool {
    let Some(tb) = event.trigger.as_ref() else {
        return true;
    };
    if !tb.reactivate_after_timer || tb.reactivate_time <= 0.0 {
        return true;
    }
    let scope_key = match tb.deactivate_for {
        hydra::DeactivateFor::Instigator => ctx
            .instigator
            .as_deref()
            .unwrap_or(actors::PLAYER_ACTOR)
            .to_string(),
        hydra::DeactivateFor::Group => format!(
            "group:{}",
            ctx.instigator.as_deref().unwrap_or(actors::PLAYER_ACTOR)
        ),
        _ => "*".to_string(),
    };
    let key = format!("{script_name}:{}", event.name);
    if timers::is_trigger_on_cooldown(&key, &scope_key) {
        return false;
    }
    timers::set_trigger_cooldown(&key, &scope_key, tb.reactivate_time);
    true
}

/// Selects the first group of `event` that explicitly evaluates to
/// `Some(true)` (zero unknown conditions), falling back to the first group
/// relying on unknown (`None`) conditions if no explicit group matched.
pub fn select_group<'a>(
    script: &Script,
    event: &'a hydra::Event,
    log: &sim::quests::Log,
    republic: Option<bool>,
) -> Option<&'a hydra::Group> {
    let ctx = EvalContext::minimal(log, republic);
    select_group_with_ctx(script, event, &ctx)
}

fn normalize_target(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("<none>") {
        None
    } else {
        Some(s.to_string())
    }
}

fn queue_ability_request(ability: &str, caster: Option<String>, target: Option<String>) {
    let abl = ability.trim();
    if abl.is_empty() || abl.eq_ignore_ascii_case("<none>") {
        return;
    }
    if let Ok(mut q) = ability_queue().lock() {
        q.push(AbilityRequest {
            ability: abl.to_string(),
            caster,
            target,
        });
    }
}

/// Reads a Hydra script from the install, cached by FQN.
pub fn script_named(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    name: &str,
) -> Option<Arc<Script>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Script>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache.lock().ok()?.get(name) {
        return found.clone();
    }
    let read = catalog
        .fields_by_name(install, name)
        .ok()
        .map(|f| Arc::new(hydra::read(name, &f.fields)));
    cache.lock().ok()?.insert(name.to_string(), read.clone());
    read
}

/// Evaluates a condition against the player's quest log, local script
/// variables, faction, and actor/player registries.
pub fn test_for_player(
    script: &Script,
    c: &Condition,
    log: &sim::quests::Log,
    republic: Option<bool>,
) -> Option<bool> {
    let ctx = EvalContext::minimal(log, republic);
    test_condition_with_ctx(script, c, &ctx)
}

/// Moves the player to `marker`, standing on the floor nearest it and facing
/// its way, with the camera behind them.
pub fn teleport(world: &mut World, marker: &Marker) {
    let placed = Vec3::from(marker.at);
    let Some(mut walk) = world.get_resource_mut::<viewer::Walk>() else {
        return;
    };
    let at = viewer::area_to_bevy(
        walk.collision
            .spawn_feet(&walk.body, viewer::bevy_to_area(placed)),
    );
    walk.motion = viewer::collision::Motion {
        feet: viewer::bevy_to_area(at),
        ..Default::default()
    };
    let Some(mut game) = world.get_resource_mut::<Game>() else {
        return;
    };
    let nose = Vec3::from(marker.facing);
    if nose.x.abs() + nose.z.abs() > 1e-3 {
        let facing = nose.x.atan2(-nose.z).rem_euclid(std::f32::consts::TAU);
        game.facing = facing;
        game.body_yaw = facing;
        game.loco_bearing = 0.0;
        game.rig.yaw = facing;
    }
    let sim_at = viewer::from_bevy(at).map(|x| x.round() as i32);
    if let Some(me) = game
        .world
        .units
        .iter_mut()
        .find(|u| u.id == sim::demo::PLAYER)
    {
        me.position = sim_at;
    }
    info!("hydra_runner: teleported to {} at {at:?}", marker.name);
}

/// Sets a quest variable as a mission's own script would.
pub fn set_quest_state(world: &mut World, arg: &str) {
    let Some((quest, variable)) = hydra::split_variable(arg) else {
        return;
    };
    if !world.contains_resource::<crate::QuestIndex>() {
        return;
    }
    world.resource_scope(|world, mut index: Mut<crate::QuestIndex>| {
        if index.loaded().is_none() {
            let command = commands::MissionCommand::State(arg.to_string());
            commands::wait_for_missions(&index, command);
            return;
        }
        let Some(missions) = index.loaded() else {
            return;
        };
        let Some(mut game) = world.get_resource_mut::<Game>() else {
            return;
        };
        let g = &mut *game;
        let changes = missions.record_hook(&mut g.world.quests, &quest, &variable);
        if !changes.is_empty() {
            (openhero_state::hooks().report_mission_changes)(g, missions, changes);
            (openhero_state::hooks().save_quests)(g);
        }
    });
}

/// `copy` is the one placed object of `target` that is meant, by its
/// interactable id ([`object_use::named_copy`]). `None` means all of them.
fn apply_placeable_state(
    world: &mut World,
    target: &str,
    copy: Option<u64>,
    state: &str,
    script_name: Option<&str>,
    area: &str,
    ctx: &ActorContext,
) {
    let state_trimmed = state.trim();
    if target.is_empty() || state_trimmed.is_empty() {
        return;
    }
    // An object's own transition script changes that one object only.
    let own = object_use::own_object_key(world, target, script_name, ctx);
    let one = own.clone().or_else(|| {
        let item = world
            .get_resource::<Game>()?
            .interactables
            .iter()
            .find(|item| Some(item.id) == copy)?;
        Some(object_key(&item.record, item.id))
    });
    let mut keys: Vec<String> = one.iter().cloned().collect();
    if one.is_none()
        && let Some(game) = world.get_resource::<Game>()
    {
        for item in &game.interactables {
            if actors::target_matches(&item.record, target)
                || actors::target_matches(&item.name, target)
            {
                keys.push(item.record.clone());
            }
        }
    }
    if keys.is_empty() {
        keys.push(target.to_string());
    }
    let prev = world
        .get_resource::<openhero_state::phases::PhaseState>()
        .and_then(|ps| {
            keys.iter()
                .find_map(|k| ps.0.placeable_states.get(k).cloned())
                .or_else(|| ps.0.placeable_states.get(target).cloned())
        });
    {
        let mut ps = world.get_resource_or_insert_with(openhero_state::phases::PhaseState::default);
        for key in &keys {
            ps.set_placeable_state(key.clone(), state_trimmed);
        }
    }
    if let Some(mut pp) = world.get_resource_mut::<openhero_state::phases::PhasedPlaceables>() {
        let lower = state_trimmed.to_ascii_lowercase();
        for entry in &mut pp.entries {
            let meant = match &one {
                Some(key) => entry
                    .interactable_id
                    .is_some_and(|id| *key == object_key(&entry.record, id)),
                None => {
                    keys.iter().any(|k| k == &entry.record)
                        || actors::target_matches(&entry.record, target)
                }
            };
            if !meant {
                continue;
            }
            let new_lock = if entry.meta.closed_in(&entry.record, &lower) == Some(false) {
                Some(openhero_state::phases::DoorLock::Unlocked)
            } else {
                match lower.as_str() {
                    "open" | "on" | "unlocked" | "usable" | "active" | "disturbed" => {
                        Some(openhero_state::phases::DoorLock::Unlocked)
                    }
                    "locked" | "non usable" | "non_usable" => {
                        Some(openhero_state::phases::DoorLock::LockedHydra)
                    }
                    _ => None,
                }
            };
            if let Some(lock) = new_lock {
                entry.door_lock = lock;
            }
        }
    }
    if one.is_some() {
        // Other objects of the record may be in another state.
        object_use::tell_state_after_script(world, target);
    } else {
        actors::set_actor_state(target, state_trimmed);
        for key in &keys {
            actors::set_actor_state(key, state_trimmed);
        }
    }
    PLACEABLE_STATE_EPOCH.fetch_add(1, Ordering::Relaxed);
    info!("hydra_runner: placeable {target} -> state {state_trimmed}");

    // Per spec: state transitions fire `On Custom:<prev>-><state>` and `On Custom:<state>`.
    // An object's own transition script is already running that event.
    if let Some(script) = script_name
        && own.is_none()
    {
        if let Some(prev_state) = prev
            && !prev_state.eq_ignore_ascii_case(state_trimmed)
        {
            enqueue_event(
                script,
                &format!("On Custom:{prev_state}->{state_trimmed}"),
                area,
                false,
                ctx.clone(),
            );
        }
        enqueue_event(
            script,
            &format!("On Custom:{state_trimmed}"),
            area,
            false,
            ctx.clone(),
        );
    }
}

fn play_conversation_action(
    world: &mut World,
    cnv: &str,
    subject: Option<&str>,
    talk_object: Option<&str>,
) {
    if !cnv.starts_with("cnv.") {
        return;
    }
    let (install, catalog) = match (
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) {
        (Some(i), Some(c)) => (i.0.clone(), c.0.clone()),
        _ => return,
    };
    let Some(mut game) = world.get_resource_mut::<Game>() else {
        return;
    };
    if game.talk.is_some() {
        return;
    }
    let npc = subject
        .and_then(|spawner| {
            game.npcs
                .iter()
                .find(|n| !n.phased_out && actors::target_matches(&n.record, spawner))
                .map(|n| n.name.clone())
        })
        .or_else(|| crate::area_triggers::speaker_of(&game, cnv).map(|n| n.name.clone()));
    match npc {
        Some(npc) => viewer_talk::open_npc_conversation_with(
            &mut game,
            &npc,
            Some(cnv),
            Some(&install),
            Some(&catalog),
        ),
        None => viewer_talk::open_conversation_with(&mut game, cnv, Some(&install), Some(&catalog)),
    }
    if game.talk.is_some()
        && let Some(record) = talk_object
    {
        game.talk_object = Some(record.to_string());
    }
}

/// Runs queued and active Hydra sequences, plus callback timers and phase timed runs.
pub fn run(world: &mut World) {
    let here = world
        .get_resource::<viewer::AreaPlay>()
        .map(|a| a.id.clone())
        .unwrap_or_default();
    let dt = world.get_resource::<Time>().map_or(0.0, |t| t.delta_secs());

    COMING_SCENE.store(0, Ordering::Relaxed);
    scenes::undo_left_scene(world, &here);
    conditions::remember_surroundings(world);
    scenes::note_start(world, None);
    scenes::carry_out_held_back(world);
    // A change from before the scene must not be undone with it.
    if world
        .get_resource::<Game>()
        .is_none_or(|g| g.scene.open().is_none())
    {
        commands::run_waiting_mission_commands(world);
    }

    // Always tick callback timers and phase timed runs, even if no HydraRun is active.
    for fire in timers::advance_timers(dt, &here) {
        let _cause = viewer::caused_by(fire.cause);
        enqueue_event(&fire.script, &fire.event, &fire.area, false, fire.ctx);
    }
    owner_wait::step(world, dt);

    let install_catalog = match (
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) {
        (Some(i), Some(c)) => Some((i.0.clone(), c.0.clone())),
        _ => None,
    };

    let queued: Vec<QueuedRun> = pending()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();

    let mut state = world.remove_resource::<HydraRun>();
    let mut deferred = Vec::new();
    // No action runs between the events below, so they share one look at the
    // area.
    let mut around: Option<EvalContext> = None;
    for q in queued {
        if !q.area.is_empty() && q.area != here {
            continue;
        }
        let title = q.title.clone();
        let hold_player = q.hold_player;
        let talk_object = q.talk_object.clone();
        let ctx = q.ctx.clone();
        let depth = q.depth;
        let cause = q.cause;
        let mut event_name: Option<String> = None;
        let mut doubt = false;
        let resolved_threads: Vec<(f32, Vec<Action>, Option<String>)> = match q.payload {
            QueuedPayload::Actions(actions) => {
                let kept: Vec<Action> = actions.into_iter().filter(|a| !a.ignored).collect();
                if kept.is_empty() {
                    Vec::new()
                } else {
                    vec![(q.delay_s, kept, q.script.clone())]
                }
            }
            QueuedPayload::ScriptEvent {
                ref script,
                ref event,
            } => {
                let Some((ref install, ref catalog)) = install_catalog else {
                    deferred.push(q);
                    continue;
                };
                let Some(loaded) = script_named(install, catalog, script) else {
                    info!("hydra_runner: no script {script}");
                    continue;
                };
                let Some(ev) = find_script_event(&loaded, event) else {
                    continue;
                };
                if !check_and_arm_trigger_cooldown(&loaded.name, ev, &ctx) {
                    continue;
                }
                event_name = Some(ev.name.clone());
                // Most events of characters ask at most who fights. Reading
                // the whole area for each of them would cost too much.
                let asks = ev.groups.iter().any(|g| {
                    g.conditions
                        .iter()
                        .any(|c| !c.ignored && !c.op.trim().eq_ignore_ascii_case("Is In Combat"))
                });
                let mut nothing = EvalContext {
                    in_combat: world
                        .get_resource::<Game>()
                        .and_then(|g| g.world.unit(sim::demo::PLAYER))
                        .is_some_and(|player| player.in_combat),
                    ..Default::default()
                };
                let eval_ctx = if asks {
                    around.get_or_insert_with(|| {
                        EvalContext::from_world(world, ActorContext::default())
                    })
                } else {
                    &mut nothing
                };
                eval_ctx.actor_ctx = ctx.clone();
                let shared = object_use::tell_own_state(world, &ctx);
                let groups = select_groups_with_ctx(&loaded, ev, eval_ctx);
                doubt = in_doubt(&loaded, &groups, eval_ctx);
                let groups = owners::without_scenes(ctx.self_actor.as_deref(), &ev.name, groups);
                if let Some((record, state)) = shared {
                    actors::set_actor_state(&record, &state);
                }
                let mut out = Vec::new();
                for g in groups {
                    for (delay_s, acts) in group_action_slices(g) {
                        out.push((delay_s, acts, Some(loaded.name.clone())));
                    }
                }
                out
            }
        };
        for (delay_s, actions, script_name) in resolved_threads {
            let initial_target = ctx.current.clone();
            match &mut state {
                Some(active) if active.area == here && !active.left => {
                    let thread = Thread {
                        actions,
                        next: 0,
                        wait_until: active.clock + delay_s,
                        script_name,
                        event: event_name.clone(),
                        target: initial_target,
                        talk_object: talk_object.clone(),
                        ctx: ctx.clone(),
                        depth,
                        cause,
                        doubt,
                    };
                    if !thread.in_background() && !active.busy() {
                        active.began = active.clock;
                        active.title = title.clone();
                    }
                    active.hold_player |= hold_player;
                    active.threads.push(thread);
                }
                _ => {
                    state = Some(HydraRun {
                        title: title.clone(),
                        threads: vec![Thread {
                            actions,
                            next: 0,
                            wait_until: delay_s,
                            script_name,
                            event: event_name.clone(),
                            target: initial_target,
                            talk_object: talk_object.clone(),
                            ctx: ctx.clone(),
                            depth,
                            cause,
                            doubt,
                        }],
                        clock: 0.0,
                        fade: Fade {
                            from: 0.0,
                            to: 0.0,
                            start: 0.0,
                            seconds: 0.0,
                            color: [0.0, 0.0, 0.0],
                        },
                        area: here.clone(),
                        skipped: HashSet::new(),
                        left: false,
                        hold_player,
                        timeout_override: None,
                        began: 0.0,
                    });
                }
            }
        }
    }
    if !deferred.is_empty()
        && let Ok(mut q) = pending().lock()
    {
        q.splice(0..0, deferred);
    }

    let Some(mut state) = state else {
        if fade_alpha() > 0.0 {
            set_fade_alpha(0.0);
        }
        return;
    };

    state.clock += dt;
    let now = state.clock;
    if here != state.area || state.left {
        set_fade_alpha(0.0);
        return;
    }
    let Some((install, catalog)) = install_catalog else {
        set_fade_alpha(0.0);
        return;
    };

    let mut started: Vec<Thread> = Vec::new();
    let mut cleared_actors: HashSet<String> = HashSet::new();
    let mut cascade_events: u32 = 0;
    let mut threads = std::mem::take(&mut state.threads);
    // Scripts that opened a scene: the number they had, and the one that makes
    // them the scene's.
    let mut opened: Vec<(u64, u64)> = Vec::new();

    for thread in &mut threads {
        while thread.next < thread.actions.len() && now >= thread.wait_until {
            if let Some(&(_, own)) = opened.iter().find(|(before, _)| *before == thread.cause) {
                thread.cause = own;
            }
            if scenes::opens_scene(&thread.actions[thread.next..])
                && scenes::begin(world, Some(&state))
            {
                let own = viewer::next_cause();
                opened.push((thread.cause, own));
                thread.cause = own;
            }
            let _cause = viewer::caused_by(thread.cause);
            let owner_actor = thread
                .ctx
                .self_actor
                .as_deref()
                .unwrap_or(actors::PLAYER_ACTOR)
                .to_ascii_lowercase();
            if cleared_actors.contains(&owner_actor) {
                thread.next = thread.actions.len();
                break;
            }

            let action = thread.actions[thread.next].clone();
            thread.next += 1;
            if action.ignored {
                continue;
            }
            let name = action.name.trim().to_ascii_lowercase();
            let seconds = || {
                let raw = action.arg.trim();
                if raw.eq_ignore_ascii_case("instant") {
                    0.0
                } else {
                    raw.parse::<f32>().unwrap_or(0.0).max(0.0)
                }
            };
            let raw_subj = action.subject.as_ref().map(|t| t.name.as_str());
            let resolved_subj = actors::resolve_actor_with_key(
                raw_subj,
                action.subject_key,
                &thread.ctx,
                thread.target.as_deref(),
            );

            scenes::note_outside(
                world,
                &action,
                &name,
                thread.cause,
                &thread.ctx,
                thread.target.as_deref(),
                thread.script_name.as_deref(),
            );

            tell_change(
                thread,
                &action,
                &name,
                resolved_subj.as_deref().or(raw_subj),
            );
            match name.as_str() {
                "wait" => thread.wait_until = now + seconds(),
                "fade to black" | "fade from black" => {
                    state.fade = Fade {
                        from: state.fade.alpha(now),
                        to: if name == "fade to black" { 1.0 } else { 0.0 },
                        start: now,
                        seconds: seconds(),
                        color: [0.0, 0.0, 0.0],
                    };
                    queues::update_fade_state(|fs| fs.color = [0.0, 0.0, 0.0]);
                }
                "fade to color" | "fade from color" => {
                    let combined = match action.options_str.as_deref().map(str::trim) {
                        Some(opt) if !opt.is_empty() => format!("{opt},{}", action.arg.trim()),
                        _ => action.arg.clone(),
                    };
                    let (color, dur) = commands::parse_color_fade_arg(&combined);
                    let target_color = if name == "fade to color" {
                        color
                    } else {
                        state.fade.color
                    };
                    state.fade = Fade {
                        from: state.fade.alpha(now),
                        to: if name == "fade to color" { 1.0 } else { 0.0 },
                        start: now,
                        seconds: dur,
                        color: target_color,
                    };
                    queues::update_fade_state(|fs| fs.color = target_color);
                }
                "override fade timeout" => {
                    let t = seconds();
                    state.timeout_override = Some(t);
                    queues::update_fade_state(|fs| fs.timeout_override = Some(t));
                }
                "set callback timer" => {
                    let actor = resolved_subj
                        .as_deref()
                        .or(thread.ctx.self_actor.as_deref())
                        .unwrap_or(actors::PLAYER_ACTOR);
                    if let Some(script) = thread.script_name.as_deref() {
                        timers::schedule_callback_timer(
                            actor,
                            script,
                            &here,
                            seconds(),
                            thread.ctx.clone(),
                        );
                    }
                }
                "clear all callback timers" => {
                    let actor = resolved_subj
                        .as_deref()
                        .or(thread.ctx.self_actor.as_deref())
                        .unwrap_or(actors::PLAYER_ACTOR);
                    timers::clear_actor_callback_timers(actor);
                }
                "clear actions" => {
                    let actor = resolved_subj
                        .as_deref()
                        .or(thread.ctx.self_actor.as_deref())
                        .unwrap_or(actors::PLAYER_ACTOR);
                    timers::clear_actor_callback_timers(actor);
                    cleared_actors.insert(actor.to_ascii_lowercase());
                    if actor.eq_ignore_ascii_case(&owner_actor) {
                        thread.target = None;
                        thread.ctx.current = None;
                    }
                }
                "start phase timed run" => {
                    let dur = action.arg.trim().parse::<f32>().unwrap_or(60.0).max(1.0);
                    if let Some(script) = thread.script_name.as_deref() {
                        timers::start_phase_timed_run(script, &here, dur, 1.0, thread.ctx.clone());
                    }
                    queues::push_world(WorldCommand::StartPhaseTimedRun {
                        arg: action.arg.trim().to_string(),
                    });
                }
                "teleport to" | "move to checkpoint" => {
                    let marker = markers()
                        .lock()
                        .ok()
                        .and_then(|m| m.get(&action.arg.trim().to_ascii_lowercase()).cloned());
                    match marker {
                        Some(marker) => {
                            scenes::note_place(world, thread.cause);
                            teleport(world, &marker);
                        }
                        None => info!(
                            "hydra_runner: no marker named {} in {here}",
                            action.arg.trim()
                        ),
                    }
                }
                "travel to" | "travel to via path" => {
                    if let Some(trip) =
                        crate::area_exits::resolve_trip(&install, &catalog, &action.arg)
                        && trip.area != here
                        && crate::area_exits::area_exists(&install, &trip.area)
                    {
                        info!("hydra_runner: {} travels to {}", state.title, trip.area);
                        crate::area_exits::ask_trip(trip);
                        state.left = true;
                    }
                }
                "play sfx" | "play sfx from camera" => {
                    let event = action.arg.trim().to_string();
                    let is_3d = name == "play sfx" && thread.ctx.self_pos.is_some();
                    if !event.is_empty()
                        && let Some(mut sounds) =
                            world.get_resource_mut::<viewer_bodies::fx::FxSoundQueue>()
                    {
                        sounds.0.push(viewer_bodies::fx::AttenuatedSoundEvent {
                            start_event: event,
                            stop_event: String::new(),
                            gain: 1.0,
                            fade_in: 0.0,
                            fade_out: 0.0,
                            is_3d,
                            world_pos: if is_3d {
                                thread.ctx.self_pos.map(Vec3::from)
                            } else {
                                None
                            },
                            source_entity: None,
                            min_distance: 8.0,
                            max_distance: 45.0,
                            cutoff_distance: 55.0,
                            volume_outside_cones: 1.0,
                            delay: 0.0,
                            always_play: true,
                            owner: None,
                        });
                    }
                }
                "set quest state" => set_quest_state(world, &action.arg),
                "=" | "+=" | "-=" | "+" | "-" => commands::apply_assignment(world, &action),
                "execute hydra script" => {
                    if thread.depth >= MAX_SCRIPT_DEPTH || cascade_events >= MAX_CASCADE_EVENTS {
                        let key = format!(
                            "limit:{}:{}",
                            thread.script_name.as_deref().unwrap_or(""),
                            action.arg.trim()
                        );
                        if state.skipped.insert(key) {
                            warn!(
                                "hydra_runner: Execute Hydra Script limit reached (depth={}, cascade={}) for {}",
                                thread.depth,
                                cascade_events,
                                action.arg.trim()
                            );
                        }
                        continue;
                    }
                    let Some((script, event)) =
                        resolve_script_call(&action, thread.script_name.as_deref())
                    else {
                        continue;
                    };
                    let Some(script) = script_named(&install, &catalog, &script) else {
                        info!("hydra_runner: no script {script}");
                        continue;
                    };
                    // Propagate instigator, phase_owner, effect_target, current; target becomes new self.
                    let mut child_ctx = thread.ctx.clone();
                    if let Some(new_self) = resolved_subj.clone() {
                        let one = owners::only_one(&new_self, &script.name);
                        child_ctx.self_actor = Some(one.unwrap_or(new_self));
                    }
                    child_ctx.current = thread.target.clone().or(child_ctx.current);
                    let eval_ctx = EvalContext::from_world(world, child_ctx.clone());
                    if let Some(ev) = find_script_event(&script, &event) {
                        let shared = object_use::tell_own_state(world, &child_ctx);
                        let groups = select_groups_with_ctx(&script, ev, &eval_ctx);
                        let doubt = thread.doubt || in_doubt(&script, &groups, &eval_ctx);
                        if let Some((record, state)) = shared {
                            actors::set_actor_state(&record, &state);
                        }
                        for group in groups {
                            for (delay_s, acts) in group_action_slices(group) {
                                if cascade_events >= MAX_CASCADE_EVENTS {
                                    break;
                                }
                                cascade_events += 1;
                                started.push(Thread {
                                    actions: acts,
                                    next: 0,
                                    wait_until: now + delay_s,
                                    script_name: Some(script.name.clone()),
                                    event: Some(ev.name.clone()),
                                    target: thread.target.clone(),
                                    talk_object: thread.talk_object.clone(),
                                    ctx: child_ctx.clone(),
                                    depth: thread.depth + 1,
                                    cause: thread.cause,
                                    doubt,
                                });
                            }
                        }
                    }
                }
                "play conversation" | "play ambush conversation" => {
                    let subj = resolved_subj.as_deref().or(raw_subj);
                    play_conversation_action(
                        world,
                        action.arg.trim(),
                        subj,
                        thread.talk_object.as_deref(),
                    );
                }
                // A transmission names one line of a conversation. It is heard
                // over the comlink, and the player goes on playing.
                "play transmission" => queues::push_audio(queues::AudioCommand::PlayTransmission {
                    line: action.arg.trim().to_string(),
                    speaker: resolved_subj,
                }),
                "set active" | "activate" | "spawn" => {
                    let target = resolved_subj
                        .as_deref()
                        .or(raw_subj)
                        .unwrap_or(action.arg.trim());
                    let active = if name == "set active" {
                        !action.arg.trim().eq_ignore_ascii_case("false")
                    } else {
                        true
                    };
                    let near = commands::nearest_to(&action, &thread.ctx);
                    commands::switch_active(world, target, active, None, near);
                }
                "deactivate" | "despawn" => {
                    let target = resolved_subj
                        .as_deref()
                        .or(raw_subj)
                        .unwrap_or(action.arg.trim());
                    let near = commands::nearest_to(&action, &thread.ctx);
                    commands::switch_active(world, target, false, None, near);
                }
                "transition to state"
                    if object_use::request_transition(
                        world,
                        resolved_subj.as_deref().or(raw_subj).unwrap_or(""),
                        object_use::named_copy(world, action.subject.as_ref()),
                        &action.arg,
                        (thread.script_name.as_deref(), thread.event.as_deref()),
                        &here,
                        &thread.ctx,
                    ) => {}
                "set state" | "set dynamic placeable state" | "transition to state" => {
                    let target = resolved_subj.as_deref().or(raw_subj).unwrap_or("");
                    let copy = object_use::named_copy(world, action.subject.as_ref());
                    apply_placeable_state(
                        world,
                        target,
                        copy,
                        &action.arg,
                        thread.script_name.as_deref(),
                        &here,
                        &thread.ctx,
                    );
                }
                "set target" => {
                    let resolved = actors::resolve_actor(
                        normalize_target(Some(action.arg.as_str()))
                            .as_deref()
                            .or(raw_subj),
                        &thread.ctx,
                        thread.target.as_deref(),
                    );
                    thread.target = resolved.clone();
                    thread.ctx.current = resolved;
                }
                "use ability" | "execute ability" | "area cast" => {
                    // A placed character uses its ability itself, on its target.
                    let (caster, subject): (Option<String>, Option<String>) = match resolved_subj {
                        Some(who) if actors::is_one_character(&who) => (Some(who), None),
                        other => (None, other),
                    };
                    let target = subject.or_else(|| thread.target.clone());
                    queue_ability_request(&action.arg, caster, target);
                }
                "broadcast string" => {
                    let raw = action.arg.trim();
                    let msg = match (raw.is_empty(), action.options_str.as_deref().map(str::trim)) {
                        (false, Some(table))
                            if !table.is_empty() && raw.chars().all(|c| c.is_ascii_digit()) =>
                        {
                            commands::broadcast_text(world, table, raw)
                                .unwrap_or_else(|| format!("{table}:{raw}"))
                        }
                        (false, _) => raw.to_string(),
                        (true, Some(s)) if !s.is_empty() => s.to_string(),
                        _ => String::new(),
                    };
                    if !msg.is_empty() {
                        info!("hydra_runner: broadcast: {msg}");
                        push_system_message(msg.clone());
                        if let Some(mut game) = world.get_resource_mut::<Game>() {
                            game.log.push(msg);
                        }
                    }
                }
                _ => {
                    let handled = commands::dispatch_command(
                        world,
                        &action,
                        &name,
                        &thread.ctx,
                        thread.target.as_deref(),
                        thread.script_name.as_deref(),
                        &here,
                    );
                    if !handled && state.skipped.insert(action.name.clone()) {
                        info!(
                            "hydra_runner: {} does not run {} {}",
                            state.title, action.name, action.arg
                        );
                    }
                }
            }
            if state.left {
                break;
            }
        }
    }

    // Drop any threads cancelled by `Clear Actions` for their owning actor.
    if !cleared_actors.is_empty() {
        threads.retain(|t| {
            let owner = t
                .ctx
                .self_actor
                .as_deref()
                .unwrap_or(actors::PLAYER_ACTOR)
                .to_ascii_lowercase();
            !cleared_actors.contains(&owner)
        });
    }

    threads.extend(started);
    // The other actions of a script that opened a scene are the scene's too,
    // such as those that wait for it to end.
    for thread in &mut threads {
        if let Some(&(_, own)) = opened.iter().find(|(before, _)| *before == thread.cause) {
            thread.cause = own;
        }
    }
    threads.retain(|t| t.next < t.actions.len() || now < t.wait_until);
    set_fade_alpha(state.fade.alpha(now));
    if state.left {
        set_fade_alpha(0.0);
        return;
    }
    let max_run = state.timeout_override.unwrap_or(LONGEST_RUN_S);
    let ran = now - state.began;
    let (background, sequence): (Vec<Thread>, Vec<Thread>) =
        threads.into_iter().partition(Thread::in_background);
    let done = sequence.is_empty() || (state.hold_player && ran > max_run);
    let mut threads = background;
    if done {
        if state.fade.alpha(now) > 0.0 && state.fade.to > 0.0 && ran <= max_run + 1.0 {
            state.fade = Fade {
                from: state.fade.alpha(now),
                to: 0.0,
                start: now,
                seconds: RECOVER_FADE_S,
                color: state.fade.color,
            };
            threads.push(Thread {
                actions: vec![Action {
                    name: "Wait".into(),
                    arg: RECOVER_FADE_S.to_string(),
                    ..Default::default()
                }],
                next: 0,
                wait_until: 0.0,
                script_name: None,
                event: None,
                target: None,
                talk_object: None,
                ctx: ActorContext::default(),
                depth: 0,
                cause: viewer::next_cause(),
                doubt: false,
            });
            state.threads = threads;
            world.insert_resource(state);
            return;
        }
        if state.fade.alpha(now) <= 0.0 || ran > max_run + 1.0 {
            set_fade_alpha(0.0);
            if state.hold_player {
                info!("hydra_runner: {} done after {ran:.1} s", state.title);
            }
            if !threads.is_empty() {
                // The characters' scripts go on without the sequence.
                state.hold_player = false;
                state.timeout_override = None;
                state.fade = Fade {
                    from: 0.0,
                    to: 0.0,
                    start: now,
                    seconds: 0.0,
                    color: state.fade.color,
                };
                state.threads = threads;
                world.insert_resource(state);
            }
            return;
        }
    }
    threads.extend(sequence);
    if state.hold_player {
        let coming = threads
            .iter()
            .filter(|t| plays_conversation(&t.actions[t.next.min(t.actions.len())..]))
            .map(|t| t.cause)
            .max();
        COMING_SCENE.store(coming.unwrap_or(0), Ordering::Relaxed);
    }
    state.threads = threads;
    world.insert_resource(state);
}

/// Keeps the player still while a blocking sequence (e.g. an elevator fade) runs.
pub fn hold_still(run: Option<Res<HydraRun>>, mut game: ResMut<Game>) {
    if run.is_some_and(|r| r.hold_player) {
        game.movement = (0.0, 0.0);
    }
}

/// Empties the queue. Gives each run's script, or its title when it has none,
/// and what it runs: its event, or its first action's argument.
#[cfg(test)]
pub fn take_queued() -> Vec<(String, String)> {
    let queued = std::mem::take(&mut *pending().lock().unwrap());
    queued
        .into_iter()
        .map(|run| match run.payload {
            QueuedPayload::ScriptEvent { script, event } => (script, event),
            QueuedPayload::Actions(actions) => {
                (run.script.unwrap_or(run.title), actions[0].arg.clone())
            }
        })
        .collect()
}

pub fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_ease_between_their_ends() {
        let f = Fade {
            from: 0.0,
            to: 1.0,
            start: 1.0,
            seconds: 0.5,
            color: [0.0, 0.0, 0.0],
        };
        assert_eq!(f.alpha(0.5), 0.0);
        assert!((f.alpha(1.25) - 0.5).abs() < 1e-6);
        assert_eq!(f.alpha(2.0), 1.0);
    }

    #[test]
    fn has_tag_tracks_real_player_and_actor_tags() {
        let _guard = test_guard();
        actors::clear_all_registries();
        let script = Script {
            name: "hyd.x".into(),
            ..Default::default()
        };
        let tag = |negated| Condition {
            op: "Has Tag".into(),
            value: "tag.x.is_polymorphed".into(),
            negated,
            ..Default::default()
        };
        let log = sim::quests::Log::default();
        assert_eq!(
            test_for_player(&script, &tag(false), &log, None),
            Some(false)
        );
        assert_eq!(test_for_player(&script, &tag(true), &log, None), Some(true));

        set_actor_tag("player", "tag.x.is_polymorphed", true);
        assert_eq!(
            test_for_player(&script, &tag(false), &log, None),
            Some(true)
        );
        assert_eq!(
            test_for_player(&script, &tag(true), &log, None),
            Some(false)
        );
        set_actor_tag("player", "tag.x.is_polymorphed", false);
        assert_eq!(
            test_for_player(&script, &tag(false), &log, None),
            Some(false)
        );
    }

    #[test]
    fn all_named_conditions_evaluate_accurately() {
        let _guard = test_guard();
        actors::clear_all_registries();
        conditions::clear_condition_vars();
        clear_area_state();

        let script = Script {
            name: "hyd.test.conds".into(),
            ..Default::default()
        };
        let mut ctx = EvalContext {
            republic: Some(true),
            class: Some("jedi_knight".into()),
            gender: Some("female".into()),
            level: 25,
            area_id: "4611686033507370314".into(),
            area_name: "Tython".into(),
            in_combat: true,
            in_conversation: false,
            grouped: false,
            active_companion: Some("nco.t7_01".into()),
            abilities: vec!["abl.jedi_knight.strike".into()],
            active_effects: vec!["eff.buff.force_might".into()],
            inventory_items: vec!["itm.medpac.basic".into(), "itm.saber.training".into()],
            equipped_items: vec!["itm.saber.training".into()],
            actor_ctx: ActorContext {
                self_actor: Some("plc.door.council".into()),
                object_self: Some("plc.door.council".into()),
                instigator: Some("player".into()),
                phase_owner: Some("player".into()),
                ..Default::default()
            },
            active_entities: vec![("spn.guard.01".into(), "Guard".into(), true)],
            encounter_alive: HashMap::from([("enc.bridge".into(), 2)]),
            encounter_total: HashMap::from([("enc.bridge".into(), 2)]),
            hostile_actors: HashSet::from(["npc.sith.acolyte".into()]),
            ..Default::default()
        };

        let cond = |subj: Option<&str>, op: &str, val: &str| Condition {
            subject: subj.map(|s| hydra::Term {
                name: s.into(),
                ..Default::default()
            }),
            op: op.into(),
            value: val.into(),
            ..Default::default()
        };

        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(None, "Has Ability", "abl.jedi_knight.strike"),
                &ctx
            ),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(None, "Has Active Companion Character", "true"),
                &ctx
            ),
            Some(true)
        );
        actors::update_contact("contact add at status", "nco.kira_carsen", "unlocked");
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Has Contact", "nco.kira_carsen"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(None, "Has Effect", "eff.buff.force_might"),
                &ctx
            ),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Has Item", "itm.medpac.basic"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(None, "Has Item Equipped", "itm.saber.training"),
                &ctx
            ),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(None, "Has Item Equipped", "itm.medpac.basic"),
                &ctx
            ),
            Some(false)
        );
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(Some("enc.bridge"), "Has Max Alive", "true"),
                &ctx
            ),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(Some("spn.guard.01"), "Is Active", "true"),
                &ctx
            ),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Class", "jedi_knight"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Current Faction", "Republic"), &ctx),
            Some(true)
        );
        set_encounter_cleared("enc.bridge", true);
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(Some("enc.bridge"), "Is Encounter Cleared", "true"),
                &ctx
            ),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Gender", "Female"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Grouped", "false"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is In Combat", "true"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is In Conversation", "false"), &ctx),
            Some(true)
        );
        set_actor_state("plc.door.council", "Open");
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(Some("OBJECT SELF"), "Is In State", "open"),
                &ctx
            ),
            Some(true)
        );
        register_trigger_membership("hyd.trig.hall", "player", true);
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is In Trigger", "hyd.trig.hall"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Level", "20"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Level", "30"), &ctx),
            Some(false)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Morphed", "false"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Morphed", "true"), &ctx),
            Some(false)
        );
        actors::set_actor_morph("player", Some("mph.rakghoul"));
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Morphed", "true"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Morphed", "false"), &ctx),
            Some(false)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Nightmare Mode", "false"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(Some("npc.sith.acolyte"), "Is Not Enemy", "INSTIGATOR"),
                &ctx
            ),
            Some(false)
        );
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(Some("OBJECT SELF"), "Is Object", "council"),
                &ctx
            ),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is On Planet", "tython"), &ctx),
            Some(true)
        );
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is Phase Owner", "true"), &ctx),
            Some(true)
        );

        // Counter comparison test.
        conditions::set_counter("cnt.waves", 3);
        conditions::add_counter("cnt.waves", 2);
        assert_eq!(
            test_condition_with_ctx(
                &script,
                &cond(Some("cnt.waves"), "Is Counter >=", "5"),
                &ctx
            ),
            Some(true)
        );
        ctx.in_combat = false;
        assert_eq!(
            test_condition_with_ctx(&script, &cond(None, "Is In Combat", "true"), &ctx),
            Some(false)
        );
    }

    #[test]
    fn callback_timers_and_timed_runs_fire_in_deadline_order() {
        let _guard = test_guard();
        timers::clear_all_timers();
        let ctx = ActorContext {
            self_actor: Some("npc.boss".into()),
            ..Default::default()
        };
        schedule_callback_timer("npc.boss", "hyd.boss", "area1", 3.0, ctx.clone());
        schedule_callback_timer("npc.boss", "hyd.boss_early", "area1", 1.0, ctx.clone());
        assert_eq!(timers::pending_callback_count(), 2);

        let f1 = timers::advance_timers(1.5, "area1");
        assert_eq!(f1.len(), 1);
        assert_eq!(f1[0].script, "hyd.boss_early");
        assert_eq!(f1[0].event, "On Timer Callback");

        cancel_actor_timers("npc.boss");
        assert_eq!(timers::pending_callback_count(), 0);

        start_phase_timed_run("hyd.phase", "area1", 2.5, 1.0, ctx);
        let t1 = timers::advance_timers(1.1, "area1");
        assert_eq!(t1.len(), 1);
        assert_eq!(t1[0].event, "On Timed Run Timer Tick");
        let t2 = timers::advance_timers(1.5, "area1");
        assert!(t2.iter().any(|e| e.event == "On Timed Run Timer Tick"));
        assert!(t2.iter().any(|e| e.event == "On Failure"));
    }

    #[test]
    fn actor_selectors_resolve_all_builtin_variants() {
        let ctx = ActorContext {
            self_actor: Some("npc.self".into()),
            object_self: Some("plc.obj".into()),
            instigator: Some("player.hero".into()),
            effect_target: Some("npc.victim".into()),
            current: Some("npc.cur".into()),
            phase_owner: Some("player.leader".into()),
            ..Default::default()
        };
        assert_eq!(
            actors::resolve_actor(Some("SELF"), &ctx, None).as_deref(),
            Some("npc.self")
        );
        assert_eq!(
            actors::resolve_actor(Some("OBJECT SELF"), &ctx, None).as_deref(),
            Some("plc.obj")
        );
        assert_eq!(
            actors::resolve_actor(Some("INSTIGATOR"), &ctx, None).as_deref(),
            Some("player.hero")
        );
        assert_eq!(
            actors::resolve_actor(Some("INSTIGATOR GROUP"), &ctx, None).as_deref(),
            Some("player.hero")
        );
        assert_eq!(
            actors::resolve_actor(Some("PHASE OWNER"), &ctx, None).as_deref(),
            Some("player.leader")
        );
        assert_eq!(
            actors::resolve_actor(Some("PHASE OWNER GROUP"), &ctx, None).as_deref(),
            Some("player.leader")
        );
        assert_eq!(
            actors::resolve_actor(Some("EFFECT TARGET"), &ctx, None).as_deref(),
            Some("npc.victim")
        );
        assert_eq!(
            actors::resolve_actor(Some("CURRENT"), &ctx, Some("npc.target")).as_deref(),
            Some("npc.target")
        );
    }

    #[test]
    fn weighted_selection_respects_weights() {
        let items = vec![(&"a", 1.0f32), (&"b", 3.0f32)];
        assert_eq!(conditions::pick_weighted(&items, 0.1), Some(&"a"));
        assert_eq!(conditions::pick_weighted(&items, 0.5), Some(&"b"));
    }

    #[test]
    fn presentation_and_state_commands_populate_typed_queues() {
        let _guard = test_guard();
        clear_area_state();
        let mut world = World::new();
        let ctx = ActorContext {
            self_actor: Some("npc.darth".into()),
            instigator: Some("player".into()),
            ..Default::default()
        };
        let act = |name: &str, arg: &str, subj: Option<&str>| Action {
            name: name.into(),
            arg: arg.into(),
            subject: subj.map(|s| hydra::Term {
                name: s.into(),
                ..Default::default()
            }),
            ..Default::default()
        };

        assert!(commands::dispatch_command(
            &mut world,
            &act("Play VFX", "vfx.lightning", Some("SELF")),
            "play vfx",
            &ctx,
            None,
            Some("hyd.test"),
            "area1"
        ));
        assert!(commands::dispatch_command(
            &mut world,
            &act("Start Looping Sound", "sfx_hum_loop", Some("SELF")),
            "start looping sound",
            &ctx,
            None,
            Some("hyd.test"),
            "area1"
        ));
        assert!(commands::dispatch_command(
            &mut world,
            &act("Play Animation", "kneel", Some("SELF")),
            "play animation",
            &ctx,
            None,
            Some("hyd.test"),
            "area1"
        ));
        assert!(commands::dispatch_command(
            &mut world,
            &act("Debug Broadcast String", "test msg", None),
            "debug broadcast string",
            &ctx,
            None,
            Some("hyd.test"),
            "area1"
        ));
        assert!(commands::dispatch_command(
            &mut world,
            &act("Set Dyn Piece Invisible", "shield_wall", Some("plc.gate")),
            "set dyn piece invisible",
            &ctx,
            None,
            Some("hyd.test"),
            "area1"
        ));

        assert_eq!(take_vfx_commands().len(), 1);
        assert_eq!(take_audio_commands().len(), 1);
        assert_eq!(take_anim_commands().len(), 1);
        let guis = take_gui_commands();
        assert_eq!(
            guis,
            vec![GuiCommand::DebugBroadcastString {
                message: "[Hydra Debug]: test msg".into()
            }]
        );
        assert_eq!(
            world
                .resource::<openhero_state::phases::PhaseState>()
                .0
                .hydra_dyn_piece
                .get(&("plc.gate".into(), "shield_wall".into())),
            Some(&false)
        );
    }

    #[test]
    fn target_matches_full_or_tail_fqn() {
        assert!(actors::target_matches(
            "plc.generic.door.impship_largedoor_basic",
            "impship_largedoor_basic"
        ));
        assert!(actors::target_matches(
            "enc.location.flashpoint.republic.act_one.capital.event.rep_airlock.enc_lieutenant_isric",
            "enc_lieutenant_isric"
        ));
        assert!(!actors::target_matches("plc.a.door_1", "door_2"));
    }

    #[test]
    fn enqueue_custom_and_event_names_resolve_cleanly() {
        let _guard = test_guard();
        clear_area_state();
        assert_eq!(
            resolve_event_name("chose_dest_Cor"),
            "On Custom:chose_dest_Cor"
        );
        assert_eq!(resolve_event_name("On Death"), "On Death");
        assert_eq!(
            resolve_event_name("On Custom:go_defeat_vokk"),
            "On Custom:go_defeat_vokk"
        );
        enqueue_custom(
            "hyd.test.qst_events",
            "go_defeat_vokk",
            "4611686033507370314",
            false,
        );
        let q = pending().lock().unwrap().drain(..).collect::<Vec<_>>();
        assert_eq!(q.len(), 1);
        match &q[0].payload {
            QueuedPayload::ScriptEvent { script, event } => {
                assert_eq!(script, "hyd.test.qst_events");
                assert_eq!(event, "go_defeat_vokk");
            }
            _ => panic!("expected ScriptEvent payload"),
        }
        clear_area_state();
    }

    #[test]
    fn resolve_script_call_handles_colon_semicolon_and_bare_event() {
        let act = |arg: &str, subj: Option<&str>| Action {
            name: "Execute Hydra Script".into(),
            arg: arg.into(),
            subject: subj.map(|s| hydra::Term {
                name: s.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            resolve_script_call(&act("hyd.a.b:completed_esseles", None), None),
            Some(("hyd.a.b".into(), "On Custom:completed_esseles".into()))
        );
        assert_eq!(
            resolve_script_call(&act("hyd.a.b;On Trigger", None), None),
            Some(("hyd.a.b".into(), "On Trigger".into()))
        );
        assert_eq!(
            resolve_script_call(&act("hyd.a.b", None), None),
            Some(("hyd.a.b".into(), "On Custom".into()))
        );
        assert_eq!(
            resolve_script_call(&act("go_help_asara", None), Some("hyd.a.b")),
            Some(("hyd.a.b".into(), "On Custom:go_help_asara".into()))
        );
    }

    #[test]
    fn placeable_state_epoch_increments_monotonically_and_take_system_messages_drains() {
        let _guard = test_guard();
        clear_area_state();
        let e0 = placeable_state_epoch();
        let mut world = World::new();
        let ctx = ActorContext::default();
        apply_placeable_state(
            &mut world,
            "plc.generic.door.impship_largedoor_basic",
            None,
            "Open",
            None,
            "area1",
            &ctx,
        );
        let e1 = placeable_state_epoch();
        assert!(e1 > e0);
        assert_eq!(
            world
                .resource::<openhero_state::phases::PhaseState>()
                .0
                .placeable_states
                .get("plc.generic.door.impship_largedoor_basic")
                .map(String::as_str),
            Some("Open")
        );
        world
            .resource_mut::<openhero_state::phases::PhaseState>()
            .clear_area("area1");
        clear_area_state();
        let e2 = placeable_state_epoch();
        assert!(e2 > e1);
        assert!(
            world
                .resource::<openhero_state::phases::PhaseState>()
                .0
                .placeable_states
                .is_empty()
        );

        push_system_message("Airlock breached!".into());
        assert_eq!(
            take_system_messages(),
            vec!["Airlock breached!".to_string()]
        );
        assert!(take_system_messages().is_empty());
    }

    #[test]
    fn apply_placeable_state_off_unlocks_esseles_lounge_door() {
        let _guard = test_guard();
        clear_area_state();
        let record =
            "plc.location.flashpoint.republic.act_one.capital.object.repship_smalldoor_lounge";
        let mut world = World::new();
        let mut pp = openhero_state::phases::PhasedPlaceables::default();
        pp.push(openhero_state::phases::PhasedPlaceableEntry {
            record: record.into(),
            interactable_id: Some(7),
            root_entity: Entity::PLACEHOLDER,
            child_pieces: Default::default(),
            marker_entity: None,
            meta: Default::default(),
            collision_instances: Vec::new(),
            blocks_walking: true,
            door_lock: openhero_state::phases::DoorLock::LockedHydra,
        });
        world.insert_resource(pp);

        let e0 = placeable_state_epoch();
        let ctx = ActorContext::default();
        apply_placeable_state(
            &mut world,
            record,
            None,
            "Off",
            None,
            "4611686033507370314",
            &ctx,
        );
        assert!(placeable_state_epoch() > e0);
        assert_eq!(
            world
                .resource::<openhero_state::phases::PhaseState>()
                .0
                .placeable_states
                .get(record)
                .map(String::as_str),
            Some("Off")
        );
        assert_eq!(
            world
                .resource::<openhero_state::phases::PhasedPlaceables>()
                .entries[0]
                .door_lock,
            openhero_state::phases::DoorLock::Unlocked
        );
    }

    #[test]
    fn phase_controller_and_inst_vokk_select_story_mode_group() {
        let _guard = test_guard();
        actors::clear_all_registries();
        let log = sim::quests::Log::default();
        let cond_eq = |val: &str| Condition {
            op: "==".into(),
            value: val.into(),
            ..Default::default()
        };
        let phase_controller = Script {
            name: "hyd.location.flashpoint.republic.act_one.capital.phase.phase_controller".into(),
            events: vec![hydra::Event {
                name: "On Enter".into(),
                groups: vec![
                    hydra::Group {
                        conditions: vec![cond_eq("3")],
                        actions: vec![Action {
                            name: "Area Cast".into(),
                            arg: "abl.flashpoint.bolster.buff_for_support_droid".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    hydra::Group {
                        conditions: vec![cond_eq("2"), cond_eq("1")],
                        actions: vec![Action {
                            name: "Execute Hydra Script".into(),
                            arg: "hyd.location.flashpoint.general.bolster_script:Black Talon / Esseles"
                                .into(),
                            ..Default::default()
                        }],
                        any: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let picked =
            select_group(&phase_controller, &phase_controller.events[0], &log, None).unwrap();
        assert_eq!(
            picked.actions[0].arg,
            "hyd.location.flashpoint.general.bolster_script:Black Talon / Esseles"
        );
    }

    #[test]
    fn group_selection_handles_weights_fire_all_ignore_and_action_blocks() {
        let _guard = test_guard();
        conditions::seed_weight_rng(42);
        let script = Script {
            name: "hyd.test.weighted".into(),
            ..Default::default()
        };
        let ctx = EvalContext::default();

        // Weighted draw among positive-weight true groups.
        let weighted_ev = hydra::Event {
            name: "On Enter".into(),
            groups: vec![
                hydra::Group {
                    weight: Some(10),
                    actions: vec![Action {
                        name: "Broadcast String".into(),
                        arg: "group_a".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                hydra::Group {
                    weight: Some(90),
                    actions: vec![Action {
                        name: "Broadcast String".into(),
                        arg: "group_b".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut saw_a = 0;
        let mut saw_b = 0;
        for _ in 0..100 {
            let picked = select_groups_with_ctx(&script, &weighted_ev, &ctx);
            assert_eq!(picked.len(), 1);
            if picked[0].actions[0].arg == "group_a" {
                saw_a += 1;
            } else {
                saw_b += 1;
            }
        }
        assert!(
            saw_a > 0 && saw_b > saw_a,
            "expected weighted draw: a={saw_a}, b={saw_b}"
        );

        // fire_all_passing_blocks returns every passing group.
        let all_ev = hydra::Event {
            name: "On Enter".into(),
            fire_all_passing_blocks: true,
            groups: weighted_ev.groups.clone(),
            ..Default::default()
        };
        assert_eq!(select_groups_with_ctx(&script, &all_ev, &ctx).len(), 2);

        // group_action_slices preserves ActionBlock hydActionTime and drops ignored actions.
        let group = hydra::Group {
            action_blocks: vec![
                hydra::ActionBlock {
                    action_time: 0.0,
                    actions: vec![
                        Action {
                            name: "Play VFX".into(),
                            arg: "vfx.skip".into(),
                            ignored: true,
                            ..Default::default()
                        },
                        Action {
                            name: "Play VFX".into(),
                            arg: "vfx.keep".into(),
                            ..Default::default()
                        },
                    ],
                },
                hydra::ActionBlock {
                    action_time: 2.5,
                    actions: vec![Action {
                        name: "Broadcast String".into(),
                        arg: "delayed".into(),
                        ..Default::default()
                    }],
                },
            ],
            ..Default::default()
        };
        let slices = group_action_slices(&group);
        assert_eq!(slices.len(), 2);
        assert_eq!(slices[0].0, 0.0);
        assert_eq!(slices[0].1.len(), 1);
        assert_eq!(slices[0].1[0].arg, "vfx.keep");
        assert_eq!(slices[1].0, 2.5);
        assert_eq!(slices[1].1[0].arg, "delayed");
    }

    #[test]
    fn trigger_cooldown_blocks_refire_until_reactivate_time_passes() {
        let _guard = test_guard();
        timers::clear_all_timers();
        let ev = hydra::Event {
            name: "On Enter".into(),
            trigger: Some(hydra::TriggerBlock {
                reactivate_after_timer: true,
                reactivate_time: 5.0,
                deactivate_for: hydra::DeactivateFor::Instigator,
                ..Default::default()
            }),
            ..Default::default()
        };
        let ctx = ActorContext {
            instigator: Some("player".into()),
            ..Default::default()
        };
        assert!(check_and_arm_trigger_cooldown("hyd.trig.cd", &ev, &ctx));
        assert!(!check_and_arm_trigger_cooldown("hyd.trig.cd", &ev, &ctx));
        let _ = timers::advance_timers(5.5, "area1");
        assert!(check_and_arm_trigger_cooldown("hyd.trig.cd", &ev, &ctx));
    }

    #[test]
    fn live_five_hydra_scripts_end_to_end() {
        let _guard = test_guard();
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = Arc::new(tor_vfs::Install::open(&root).expect("open live SWTOR install"));
        let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));

        let mut world = World::new();
        world.insert_resource(viewer::SharedInstall(install.clone()));
        world.insert_resource(viewer::SharedCatalog(catalog.clone()));
        world.insert_resource(viewer_bodies::fx::FxSoundQueue::default());
        world.insert_resource(viewer::CutsceneState::default());
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_millis(16));
        world.insert_resource(time);

        let all_hyd = catalog.names_starting_with("hyd.");
        assert!(
            all_hyd.len() > 1000,
            "expected live hyd.* scripts in catalog, got {}",
            all_hyd.len()
        );

        let mut found_trigger: Option<(String, String)> = None;
        let mut found_placeable: Option<(String, String)> = None;
        let mut found_combat: Option<(String, String)> = None;
        let mut found_timed: Option<(String, String, f32)> = None;
        let mut found_pres: Option<(String, String)> = None;

        for name in &all_hyd {
            if found_trigger.is_some()
                && found_placeable.is_some()
                && found_combat.is_some()
                && found_timed.is_some()
                && found_pres.is_some()
            {
                break;
            }
            let Some(script) = script_named(&install, &catalog, name) else {
                continue;
            };
            for ev in &script.events {
                let Some(group) = ev.groups.iter().find(|g| g.conditions.is_empty()) else {
                    continue;
                };
                if group.actions.is_empty() {
                    continue;
                }
                let ev_lower = ev.name.to_ascii_lowercase();

                // (a) Quest trigger volume (On Enter) with observable action.
                if found_trigger.is_none()
                    && ev_lower == "on enter"
                    && group.actions.iter().any(|a| {
                        !a.ignored
                            && matches!(
                                a.name.trim().to_ascii_lowercase().as_str(),
                                "broadcast string"
                                    | "play vfx"
                                    | "play sfx"
                                    | "play sfx from camera"
                                    | "play animation"
                                    | "use ability"
                                    | "area cast"
                                    | "set dynamic placeable state"
                                    | "set state"
                            )
                    })
                {
                    found_trigger = Some((script.name.clone(), ev.name.clone()));
                }

                // (b) Scripted placeable/door (On Use) with dynamic state transition.
                if found_placeable.is_none()
                    && ev_lower == "on use"
                    && group.actions.iter().any(|a| {
                        !a.ignored
                            && matches!(
                                a.name.trim().to_ascii_lowercase().as_str(),
                                "set dynamic placeable state" | "set state" | "transition to state"
                            )
                            && a.subject.is_some()
                            && !a.arg.trim().is_empty()
                    })
                {
                    found_placeable = Some((script.name.clone(), ev.name.clone()));
                }

                // (c) Combat/encounter script (On Enter Combat / On Death / On Encounter Cleared).
                if found_combat.is_none()
                    && matches!(
                        ev_lower.as_str(),
                        "on enter combat" | "on death" | "on encounter cleared"
                    )
                    && group.actions.iter().any(|a| {
                        !a.ignored
                            && matches!(
                                a.name.trim().to_ascii_lowercase().as_str(),
                                "use ability"
                                    | "execute ability"
                                    | "area cast"
                                    | "broadcast string"
                                    | "play vfx"
                                    | "play animation"
                                    | "play bark"
                                    | "set dynamic placeable state"
                                    | "set state"
                            )
                    })
                {
                    found_combat = Some((script.name.clone(), ev.name.clone()));
                }

                // (d) Script with hydActionTime > 0 or Set Callback Timer (or hydConditionWeight).
                if found_timed.is_none() {
                    if let Some(delay) = group
                        .action_blocks
                        .iter()
                        .find(|b| {
                            b.action_time > 0.0
                                && b.action_time <= 10.0
                                && b.actions.iter().any(|a| !a.ignored)
                        })
                        .map(|b| b.action_time)
                    {
                        found_timed = Some((script.name.clone(), ev.name.clone(), delay));
                    } else if let Some(sec) = group.actions.iter().find_map(|a| {
                        (!a.ignored && a.name.trim().eq_ignore_ascii_case("set callback timer"))
                            .then(|| a.arg.trim().parse::<f32>().ok())
                            .flatten()
                            .filter(|&s| s > 0.0 && s <= 10.0)
                    }) {
                        found_timed = Some((script.name.clone(), ev.name.clone(), sec));
                    }
                }

                // (e) Script firing presentation commands (VFX / SFX / Fade / Animation / Appearance).
                if found_pres.is_none()
                    && group.actions.iter().any(|a| {
                        !a.ignored
                            && !a.arg.trim().is_empty()
                            && matches!(
                                a.name.trim().to_ascii_lowercase().as_str(),
                                "play vfx"
                                    | "play targeted vfx"
                                    | "play animation"
                                    | "play appearance"
                                    | "start looping sound"
                                    | "play sfx"
                                    | "play sfx from camera"
                            )
                    })
                {
                    found_pres = Some((script.name.clone(), ev.name.clone()));
                }
            }
        }

        let (trig_s, trig_e) = found_trigger.expect("found live On Enter trigger script");
        let (plc_s, plc_e) = found_placeable.expect("found live On Use placeable state script");
        let (cbt_s, cbt_e) = found_combat.expect("found live combat/encounter script");
        let (tim_s, tim_e, tim_delay) = found_timed.expect("found live timed/callback script");
        let (prs_s, prs_e) = found_pres.expect("found live presentation command script");

        let step_world = |w: &mut World, dt_secs: f32| {
            w.resource_mut::<Time<()>>()
                .advance_by(std::time::Duration::from_secs_f32(dt_secs));
            run(w);
        };

        // Trace (a): quest trigger volume On Enter.
        clear_area_state();
        world.remove_resource::<HydraRun>();
        world
            .resource_mut::<viewer_bodies::fx::FxSoundQueue>()
            .0
            .clear();
        enqueue_event(&trig_s, &trig_e, "", false, ActorContext::default());
        step_world(&mut world, 0.05);
        let trig_outputs = take_system_messages().len()
            + take_vfx_commands().len()
            + take_anim_commands().len()
            + take_ability_requests().len()
            + world.resource::<viewer_bodies::fx::FxSoundQueue>().0.len();
        eprintln!("[live trace a] trigger {trig_s} ({trig_e}) -> {trig_outputs} outputs");
        assert!(trig_outputs > 0 || placeable_state_epoch() > 0);

        // Trace (b): scripted placeable On Use -> dynamic state transition.
        clear_area_state();
        world.remove_resource::<HydraRun>();
        let epoch_before = placeable_state_epoch();
        enqueue_event(&plc_s, &plc_e, "", false, ActorContext::default());
        step_world(&mut world, 0.05);
        let epoch_after = placeable_state_epoch();
        eprintln!(
            "[live trace b] placeable {plc_s} ({plc_e}) -> epoch {epoch_before} -> {epoch_after}"
        );
        assert!(
            epoch_after > epoch_before,
            "expected placeable state transition"
        );

        // Trace (c): combat/encounter script.
        clear_area_state();
        world.remove_resource::<HydraRun>();
        let cbt_epoch_before = placeable_state_epoch();
        enqueue_event(&cbt_s, &cbt_e, "", false, ActorContext::default());
        step_world(&mut world, 0.05);
        let cbt_outputs = take_ability_requests().len()
            + take_system_messages().len()
            + take_vfx_commands().len()
            + take_anim_commands().len()
            + take_audio_commands().len()
            + usize::from(placeable_state_epoch() > cbt_epoch_before);
        eprintln!("[live trace c] combat {cbt_s} ({cbt_e}) -> {cbt_outputs} outputs");
        assert!(cbt_outputs > 0, "expected combat script runtime output");

        // Trace (d): timed ActionBlock (hydActionTime) or Set Callback Timer.
        clear_area_state();
        world.remove_resource::<HydraRun>();
        enqueue_event(&tim_s, &tim_e, "", false, ActorContext::default());
        step_world(&mut world, 0.01);
        let had_active_or_timer =
            world.get_resource::<HydraRun>().is_some() || timers::pending_callback_count() > 0;
        step_world(&mut world, tim_delay + 0.5);
        step_world(&mut world, 0.05);
        eprintln!(
            "[live trace d] timed {tim_s} ({tim_e}, delay={tim_delay:.2}s) -> active_or_timer={had_active_or_timer}"
        );
        assert!(
            had_active_or_timer,
            "expected delayed ActionBlock or callback timer"
        );

        // Trace (e): presentation commands.
        clear_area_state();
        world.remove_resource::<HydraRun>();
        world
            .resource_mut::<viewer_bodies::fx::FxSoundQueue>()
            .0
            .clear();
        enqueue_event(&prs_s, &prs_e, "", false, ActorContext::default());
        step_world(&mut world, 0.05);
        let pres_outputs = take_vfx_commands().len()
            + take_anim_commands().len()
            + take_audio_commands().len()
            + world.resource::<viewer_bodies::fx::FxSoundQueue>().0.len();
        eprintln!("[live trace e] presentation {prs_s} ({prs_e}) -> {pres_outputs} outputs");
        assert!(pres_outputs > 0, "expected presentation queue output");

        clear_area_state();
    }
}
