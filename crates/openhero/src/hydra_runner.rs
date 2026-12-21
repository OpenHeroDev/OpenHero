//! Shared timed Hydra script runner (`swtor_world::hydra`).
//!
//! Elevators, scripted placeables, trigger volumes, combat hooks, and
//! conversation endings all enqueue Hydra action groups here. Each group runs
//! as one or more concurrent [`Thread`]s with `Wait` delays, screen fades,
//! `Teleport To`, `Travel To`, `Execute Hydra Script`, quest state updates,
//! dynamic placeable state transitions, encounter/NPC activation, and
//! center-screen `Broadcast String` messages.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use bevy::prelude::*;
use swtor_world::elevators::{self, Marker};
use swtor_world::hydra::{self, Action, Condition, Script};

use crate::Game;

/// Longest time a blocking sequence may run before it is stopped, in seconds.
const LONGEST_RUN_S: f32 = 30.0;
/// How long the screen takes to come back when a fade ends while still black.
const RECOVER_FADE_S: f32 = 0.25;

/// One line of actions running: a group of a script's event, and when it
/// may advance next after a "Wait".
#[derive(Debug, Clone)]
pub(crate) struct Thread {
    pub actions: Vec<Action>,
    pub next: usize,
    pub wait_until: f32,
    pub script_name: Option<String>,
    pub target: Option<String>,
    pub talk_object: Option<String>,
}

/// A fade under way: from one black to another over a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fade {
    pub from: f32,
    pub to: f32,
    pub start: f32,
    pub seconds: f32,
}

impl Fade {
    pub(crate) fn alpha(&self, now: f32) -> f32 {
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
    payload: QueuedPayload,
    area: String,
    hold_player: bool,
    talk_object: Option<String>,
}

/// Active Hydra runner state.
#[derive(Resource)]
pub(crate) struct HydraRun {
    pub title: String,
    pub threads: Vec<Thread>,
    pub clock: f32,
    pub fade: Fade,
    pub area: String,
    pub skipped: HashSet<String>,
    pub left: bool,
    pub hold_player: bool,
}

static PENDING: OnceLock<Mutex<Vec<QueuedRun>>> = OnceLock::new();
static MARKERS: OnceLock<Mutex<HashMap<String, Marker>>> = OnceLock::new();
static FADE_ALPHA: AtomicU32 = AtomicU32::new(0);
static SCRIPT_VARS: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
static PLACEABLE_STATES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
static PLACEABLE_STATE_EPOCH: AtomicU64 = AtomicU64::new(0);
static SYSTEM_MESSAGES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static ABILITY_QUEUE: OnceLock<Mutex<Vec<(String, Option<String>)>>> = OnceLock::new();

fn pending() -> &'static Mutex<Vec<QueuedRun>> {
    PENDING.get_or_init(|| Mutex::new(Vec::new()))
}

pub(crate) fn markers() -> &'static Mutex<HashMap<String, Marker>> {
    MARKERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn script_vars() -> &'static Mutex<HashMap<String, i64>> {
    SCRIPT_VARS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn placeable_states() -> &'static Mutex<HashMap<String, String>> {
    PLACEABLE_STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn system_messages() -> &'static Mutex<Vec<String>> {
    SYSTEM_MESSAGES.get_or_init(|| Mutex::new(Vec::new()))
}

fn ability_queue() -> &'static Mutex<Vec<(String, Option<String>)>> {
    ABILITY_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

/// How black the screen is for an active Hydra fade, from 0 to 1.
pub(crate) fn fade_alpha() -> f32 {
    f32::from_bits(FADE_ALPHA.load(Ordering::Relaxed))
}

pub(crate) fn set_fade_alpha(a: f32) {
    FADE_ALPHA.store(a.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

/// Clears per-area script state when switching areas.
pub(crate) fn clear_area_state() {
    if let Ok(mut vars) = script_vars().lock() {
        vars.clear();
    }
    if let Ok(mut states) = placeable_states().lock() {
        states.clear();
    }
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
pub(crate) fn placeable_state_epoch() -> u64 {
    PLACEABLE_STATE_EPOCH.load(Ordering::Relaxed)
}

/// Current dynamic state of `record` if a Hydra script transitioned it.
pub(crate) fn placeable_state(record: &str) -> Option<String> {
    placeable_states()
        .lock()
        .ok()?
        .get(&record.to_ascii_lowercase())
        .cloned()
}

/// Drains queued center-screen system messages (e.g. from `Broadcast String`).
pub(crate) fn take_system_messages() -> Vec<String> {
    system_messages()
        .lock()
        .map(|mut m| std::mem::take(&mut *m))
        .unwrap_or_default()
}

/// Drains queued `Use Ability` / `Execute Ability` requests `(ability_fqn, target_or_subject)`.
pub(crate) fn take_ability_requests() -> Vec<(String, Option<String>)> {
    ability_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// Enqueues a Hydra action list to run in `area`.
pub(crate) fn enqueue(title: &str, actions: Vec<Action>, area: &str, hold_player: bool) {
    enqueue_for_object(title, actions, area, hold_player, None);
}

/// Enqueues a Hydra action list to run in `area`, associating `talk_object`
/// (`plc.` record) with any delayed conversation opened by the sequence.
pub(crate) fn enqueue_for_object(
    title: &str,
    actions: Vec<Action>,
    area: &str,
    hold_player: bool,
    talk_object: Option<String>,
) {
    if actions.is_empty() {
        return;
    }
    if let Ok(mut q) = pending().lock() {
        q.push(QueuedRun {
            title: title.to_string(),
            payload: QueuedPayload::Actions(actions),
            area: area.to_string(),
            hold_player,
            talk_object,
        });
    }
}

/// Enqueues running `script_fqn`'s `event` in `area` (resolving the script and
/// selecting the matching group inside [`run`]). Supports both `"On Custom:<event>"`
/// suffixes and direct event names such as `"On Death"` or `"On Enter Combat"`.
pub(crate) fn enqueue_custom(
    script_fqn: &str,
    event: &str,
    area: &str,
    hold_player: bool,
) {
    let script = script_fqn.trim();
    let event = event.trim();
    if script.is_empty() || event.is_empty() {
        return;
    }
    if let Ok(mut q) = pending().lock() {
        q.push(QueuedRun {
            title: format!("{script}:{event}"),
            payload: QueuedPayload::ScriptEvent {
                script: script.to_string(),
                event: event.to_string(),
            },
            area: area.to_string(),
            hold_player,
            talk_object: None,
        });
    }
}

/// Normalizes an event name so bare hook suffixes resolve as `"On Custom:<event>"`
/// while `"On ..."` names pass through directly.
pub(crate) fn resolve_event_name(event: &str) -> String {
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
        return Some((arg.to_string(), "On Use".to_string()));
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

/// Evaluates `group`'s conditions into an explicit three-valued truth:
/// `Some(true)` only when the group holds with zero dependence on unknown
/// (`None`) conditions, `Some(false)` when it is known not to hold, and
/// `None` when unknown conditions are required to decide.
pub(crate) fn eval_group(
    group: &hydra::Group,
    mut test: impl FnMut(&Condition) -> Option<bool>,
) -> Option<bool> {
    if group.conditions.is_empty() {
        return Some(true);
    }
    if group.any {
        let mut any_unknown = false;
        for c in &group.conditions {
            match test(c) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => any_unknown = true,
            }
        }
        if any_unknown { None } else { Some(false) }
    } else {
        let mut any_unknown = false;
        for c in &group.conditions {
            match test(c) {
                Some(false) => return Some(false),
                Some(true) => {}
                None => any_unknown = true,
            }
        }
        if any_unknown { None } else { Some(true) }
    }
}

/// Selects the first group of `event` that explicitly evaluates to
/// `Some(true)` (zero unknown conditions), falling back to the first group
/// relying on unknown (`None`) conditions if no explicit group matched.
pub(crate) fn select_group<'a>(
    script: &Script,
    event: &'a hydra::Event,
    log: &sim::quests::Log,
    republic: Option<bool>,
) -> Option<&'a hydra::Group> {
    let mut fallback: Option<&hydra::Group> = None;
    for group in &event.groups {
        match eval_group(group, |c| test_for_player(script, c, log, republic)) {
            Some(true) => return Some(group),
            None if fallback.is_none() => fallback = Some(group),
            Some(false) | None => {}
        }
    }
    fallback
}

fn normalize_target(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("<none>") {
        None
    } else {
        Some(s.to_string())
    }
}

fn queue_ability_request(ability: &str, target: Option<String>) {
    let abl = ability.trim();
    if abl.is_empty() || abl.eq_ignore_ascii_case("<none>") {
        return;
    }
    if let Ok(mut q) = ability_queue().lock() {
        q.push((abl.to_string(), target));
    }
}

/// Reads a Hydra script from the install, cached by FQN.
pub(crate) fn script_named(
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
/// variables, faction, and basic player tags.
pub(crate) fn test_for_player(
    script: &Script,
    c: &Condition,
    log: &sim::quests::Log,
    republic: Option<bool>,
) -> Option<bool> {
    let named = match c.op.trim().to_ascii_lowercase().as_str() {
        "has tag" => Some(false),
        "is faction" => {
            let wants_republic = c.value.trim().eq_ignore_ascii_case("republic");
            let wants_empire = c.value.trim().eq_ignore_ascii_case("empire")
                || c.value.trim().eq_ignore_ascii_case("imperial");
            match republic {
                Some(r) if wants_republic => Some(r),
                Some(r) if wants_empire => Some(!r),
                _ => None,
            }
        }
        _ => None,
    };
    if let Some(holds) = named {
        return Some(holds != c.negated);
    }
    if c.subject.is_none()
        && let Ok(mode) = c.value.trim().parse::<i64>()
        && matches!(mode, 1..=3)
    {
        let holds = match c.op.trim() {
            "==" => Some(mode == 1),
            "!=" => Some(mode != 1),
            "<" => Some(1 < mode),
            ">" => Some(1 > mode),
            "<=" => Some(1 <= mode),
            ">=" => Some(1 >= mode),
            _ => None,
        };
        if let Some(holds) = holds {
            return Some(holds != c.negated);
        }
    }
    let value = |t: &hydra::Term| {
        hydra::quest_value(t, log).or_else(|| {
            script_vars()
                .lock()
                .ok()
                .and_then(|v| v.get(&t.name.to_ascii_lowercase()).copied())
        })
    };
    hydra::test_condition(script, c, &value)
}

/// Moves the player to `marker`, standing on the floor nearest it and facing
/// its way, with the camera behind them.
pub(crate) fn teleport(world: &mut World, marker: &Marker) {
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
pub(crate) fn set_quest_state(world: &mut World, arg: &str) {
    let Some((quest, variable)) = hydra::split_variable(arg) else {
        return;
    };
    world.resource_scope(|world, mut index: Mut<crate::QuestIndex>| {
        let Some(missions) = index.loaded() else {
            return;
        };
        let Some(mut game) = world.get_resource_mut::<Game>() else {
            return;
        };
        let g = &mut *game;
        let changes = missions.record_hook(&mut g.world.quests, &quest, &variable);
        if !changes.is_empty() {
            crate::combat_input::report_mission_changes(g, missions, changes);
            crate::story::save_quests(g);
        }
    });
}

fn parse_assign_value(raw: &str) -> Option<i64> {
    let v = raw.trim();
    if v.eq_ignore_ascii_case("true") {
        Some(1)
    } else if v.eq_ignore_ascii_case("false") {
        Some(0)
    } else {
        v.parse::<i64>().ok()
    }
}

fn apply_assignment(world: &mut World, action: &Action) {
    let Some(subject) = action.subject.as_ref() else {
        return;
    };
    let Some(n) = parse_assign_value(&action.arg) else {
        return;
    };
    let op = action.name.trim();
    if let Some(id) = subject.id
        && subject.name.starts_with("qst.")
        && let Some(mut game) = world.get_resource_mut::<Game>()
    {
        let quest = swtor_world::talk::quest_of_variable(id);
        let cur = game.world.quests.variable(quest, id).unwrap_or(0);
        let next = match op {
            "=" => n,
            "+=" => cur + n,
            "-=" => cur - n,
            _ => return,
        };
        game.world.quests.set_variable(quest, id, next);
        return;
    }
    if let Ok(mut vars) = script_vars().lock() {
        let key = subject.name.to_ascii_lowercase();
        let cur = vars.get(&key).copied().unwrap_or(0);
        let next = match op {
            "=" => n,
            "+=" => cur + n,
            "-=" => cur - n,
            _ => return,
        };
        vars.insert(key, next);
    }
}

fn target_matches(candidate: &str, needle: &str) -> bool {
    if candidate.is_empty() || needle.is_empty() {
        return false;
    }
    candidate.eq_ignore_ascii_case(needle)
        || candidate
            .rsplit('.')
            .next()
            .is_some_and(|tail| tail.eq_ignore_ascii_case(needle))
        || needle
            .rsplit('.')
            .next()
            .is_some_and(|tail| candidate.eq_ignore_ascii_case(tail))
}

fn apply_active_state(world: &mut World, target: &str, active: bool) {
    let Some(mut game) = world.get_resource_mut::<Game>() else {
        return;
    };
    let mut changed = 0usize;
    for npc in &mut game.npcs {
        if target_matches(&npc.record, target) || target_matches(&npc.name, target) {
            npc.phased_out = !active;
            changed += 1;
        }
    }
    let mut matched_units = Vec::new();
    for (&id, (spawner, enc)) in &game.foe_spawners {
        let rec = game.foe_records.get(&id).map(String::as_str).unwrap_or("");
        if target_matches(spawner, target)
            || enc.as_deref().is_some_and(|e| target_matches(e, target))
            || target_matches(rec, target)
        {
            matched_units.push(id);
        }
    }
    for id in matched_units {
        if active {
            if let Some(pos) = game.phased_units.iter().position(|u| u.id == id) {
                let unit = game.phased_units.swap_remove(pos);
                game.world.units.push(unit);
            }
        } else if let Some(pos) = game.world.units.iter().position(|u| u.id == id) {
            let unit = game.world.units.swap_remove(pos);
            game.phased_units.push(unit);
        }
        changed += 1;
    }
    for item in &mut game.interactables {
        if target_matches(&item.record, target) || target_matches(&item.name, target) {
            item.restricted = !active;
            changed += 1;
        }
    }
    if changed > 0 {
        info!("hydra_runner: set active={active} on {target} ({changed} entities)");
    }
}

fn apply_placeable_state(world: &mut World, target: &str, state: &str) {
    let state_trimmed = state.trim();
    if target.is_empty() || state_trimmed.is_empty() {
        return;
    }
    if let Ok(mut states) = placeable_states().lock() {
        states.insert(target.to_ascii_lowercase(), state_trimmed.to_string());
    }
    PLACEABLE_STATE_EPOCH.fetch_add(1, Ordering::Relaxed);
    let Some(mut game) = world.get_resource_mut::<Game>() else {
        return;
    };
    let lower = state_trimmed.to_ascii_lowercase();
    let open = matches!(
        lower.as_str(),
        "open" | "on" | "usable" | "active" | "disturbed" | "destroyed" | "fusioncut"
    );
    let locked_or_off = matches!(
        lower.as_str(),
        "closed" | "locked" | "off" | "non usable" | "non_usable"
    );
    for item in &mut game.interactables {
        if target_matches(&item.record, target) || target_matches(&item.name, target) {
            if open {
                item.closed = false;
                item.restricted = false;
            } else if locked_or_off {
                item.closed = true;
                if lower == "locked" || lower == "non usable" || lower == "non_usable" {
                    item.restricted = true;
                }
            }
        }
    }
    info!("hydra_runner: placeable {target} -> state {state_trimmed}");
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
                .find(|n| !n.phased_out && target_matches(&n.record, spawner))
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
        None => viewer_talk::open_conversation_with(
            &mut game,
            cnv,
            Some(&install),
            Some(&catalog),
        ),
    }
    if game.talk.is_some()
        && let Some(record) = talk_object
    {
        game.talk_object = Some(record.to_string());
    }
}

/// Runs queued and active Hydra sequences.
pub(crate) fn run(world: &mut World) {
    let here = world
        .get_resource::<viewer::AreaPlay>()
        .map(|a| a.id.clone())
        .unwrap_or_default();
    let install_catalog = match (
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) {
        (Some(i), Some(c)) => Some((i.0.clone(), c.0.clone())),
        _ => None,
    };
    let republic = crate::elevators::player_is_republic();

    let queued: Vec<QueuedRun> = pending()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();

    let mut state = world.remove_resource::<HydraRun>();
    let mut deferred = Vec::new();
    for q in queued {
        if !q.area.is_empty() && q.area != here {
            continue;
        }
        let title = q.title.clone();
        let hold_player = q.hold_player;
        let talk_object = q.talk_object.clone();
        let (actions, script_name) = match q.payload {
            QueuedPayload::Actions(actions) => (actions, None),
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
                let log = world
                    .get_resource::<Game>()
                    .map(|g| g.world.quests.clone())
                    .unwrap_or_default();
                let Some(group) = select_group(&loaded, ev, &log, republic) else {
                    continue;
                };
                if group.actions.is_empty() {
                    continue;
                }
                (group.actions.clone(), Some(loaded.name.clone()))
            }
        };
        match &mut state {
            Some(active) if active.area == here && !active.left => {
                active.hold_player |= hold_player;
                active.threads.push(Thread {
                    actions,
                    next: 0,
                    wait_until: active.clock,
                    script_name,
                    target: None,
                    talk_object,
                });
            }
            _ => {
                state = Some(HydraRun {
                    title,
                    threads: vec![Thread {
                        actions,
                        next: 0,
                        wait_until: 0.0,
                        script_name,
                        target: None,
                        talk_object,
                    }],
                    clock: 0.0,
                    fade: Fade {
                        from: 0.0,
                        to: 0.0,
                        start: 0.0,
                        seconds: 0.0,
                    },
                    area: here.clone(),
                    skipped: HashSet::new(),
                    left: false,
                    hold_player,
                });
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

    let dt = world
        .get_resource::<Time>()
        .map_or(0.0, |t| t.delta_secs());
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
    let mut threads = std::mem::take(&mut state.threads);
    for thread in &mut threads {
        while thread.next < thread.actions.len() && now >= thread.wait_until {
            let action = thread.actions[thread.next].clone();
            thread.next += 1;
            let name = action.name.trim().to_ascii_lowercase();
            let seconds = || action.arg.trim().parse::<f32>().unwrap_or(0.0).max(0.0);
            match name.as_str() {
                "wait" => thread.wait_until = now + seconds(),
                "fade to black" | "fade from black" => {
                    state.fade = Fade {
                        from: state.fade.alpha(now),
                        to: if name == "fade to black" { 1.0 } else { 0.0 },
                        start: now,
                        seconds: seconds(),
                    };
                }
                "teleport to" => {
                    let marker = markers()
                        .lock()
                        .ok()
                        .and_then(|m| m.get(&action.arg.trim().to_ascii_lowercase()).cloned());
                    match marker {
                        Some(marker) => teleport(world, &marker),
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
                            is_3d: false,
                            world_pos: None,
                            source_entity: None,
                            min_distance: 8.0,
                            max_distance: 45.0,
                            cutoff_distance: 55.0,
                            volume_outside_cones: 1.0,
                            delay: 0.0,
                            always_play: true,
                        });
                    }
                }
                "set quest state" => set_quest_state(world, &action.arg),
                "=" | "+=" | "-=" => apply_assignment(world, &action),
                "execute hydra script" => {
                    let Some((script, event)) =
                        resolve_script_call(&action, thread.script_name.as_deref())
                    else {
                        continue;
                    };
                    let Some(script) = script_named(&install, &catalog, &script) else {
                        info!("hydra_runner: no script {script}");
                        continue;
                    };
                    let log = world
                        .get_resource::<Game>()
                        .map(|g| g.world.quests.clone())
                        .unwrap_or_default();
                    let group = find_script_event(&script, &event)
                        .and_then(|e| select_group(&script, e, &log, republic))
                        .cloned();
                    if let Some(group) = group {
                        started.push(Thread {
                            actions: group.actions,
                            next: 0,
                            wait_until: now,
                            script_name: Some(script.name.clone()),
                            target: thread.target.clone(),
                            talk_object: thread.talk_object.clone(),
                        });
                    }
                }
                "play conversation" | "play ambush conversation" | "play transmission" => {
                    let subj = action.subject.as_ref().map(|t| t.name.as_str());
                    play_conversation_action(
                        world,
                        action.arg.trim(),
                        subj,
                        thread.talk_object.as_deref(),
                    );
                }
                "set active" | "activate" | "spawn" => {
                    let target = action
                        .subject
                        .as_ref()
                        .map(|t| t.name.as_str())
                        .unwrap_or(action.arg.trim());
                    let active = if name == "set active" {
                        !action.arg.trim().eq_ignore_ascii_case("false")
                    } else {
                        true
                    };
                    apply_active_state(world, target, active);
                }
                "deactivate" | "despawn" => {
                    let target = action
                        .subject
                        .as_ref()
                        .map(|t| t.name.as_str())
                        .unwrap_or(action.arg.trim());
                    apply_active_state(world, target, false);
                }
                "set dynamic placeable state" | "transition to state" => {
                    let target = action
                        .subject
                        .as_ref()
                        .map(|t| t.name.as_str())
                        .unwrap_or("");
                    apply_placeable_state(world, target, &action.arg);
                }
                "set target" => {
                    thread.target =
                        normalize_target(action.subject.as_ref().map(|t| t.name.as_str()));
                }
                "use ability" | "execute ability" | "area cast" => {
                    let target =
                        normalize_target(action.subject.as_ref().map(|t| t.name.as_str()))
                            .or_else(|| thread.target.clone());
                    queue_ability_request(&action.arg, target);
                }
                "set attack wave" => {
                    if let Ok(wave) = action.arg.trim().parse::<i64>()
                        && let Some(mut game) = world.get_resource_mut::<Game>()
                    {
                        for u in &mut game.world.units {
                            if let Some(b) = &mut u.brain {
                                b.active_wave = Some(wave);
                            }
                        }
                    }
                }
                "reset encounter" => {
                    let enc_name = action.arg.trim();
                    let mut reset_ids = Vec::new();
                    if let Some(mut game) = world.get_resource_mut::<Game>() {
                        for (id, (_, enc)) in &game.foe_spawners {
                            if enc_name.is_empty()
                                || enc.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(enc_name))
                            {
                                reset_ids.push(*id);
                            }
                        }
                        for id in reset_ids {
                            game.world.reset_unit_for_respawn(id);
                            game.respawn.retain(|(w, _)| *w != id);
                            game.foe_died_at.remove(&id);
                        }
                    }
                    if !enc_name.is_empty() {
                        enqueue_custom(enc_name, "On Encounter Reset", &state.area, false);
                    }
                }
                "broadcast string" => {
                    let msg = action.arg.trim().to_string();
                    if !msg.is_empty() {
                        info!("hydra_runner: broadcast: {msg}");
                        if let Ok(mut msgs) = system_messages().lock() {
                            msgs.push(msg.clone());
                        }
                        if let Some(mut game) = world.get_resource_mut::<Game>() {
                            game.log.push(msg);
                        }
                    }
                }
                _ => {
                    if state.skipped.insert(action.name.clone()) {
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
    threads.extend(started);
    threads.retain(|t| t.next < t.actions.len() || now < t.wait_until);
    set_fade_alpha(state.fade.alpha(now));
    if state.left {
        set_fade_alpha(0.0);
        return;
    }
    let done = threads.is_empty() || (state.hold_player && now > LONGEST_RUN_S);
    if done {
        if state.fade.alpha(now) > 0.0 && state.fade.to > 0.0 {
            state.fade = Fade {
                from: state.fade.alpha(now),
                to: 0.0,
                start: now,
                seconds: RECOVER_FADE_S,
            };
            state.threads = vec![Thread {
                actions: vec![Action {
                    name: "Wait".into(),
                    arg: RECOVER_FADE_S.to_string(),
                    subject: None,
                }],
                next: 0,
                wait_until: 0.0,
                script_name: None,
                target: None,
                talk_object: None,
            }];
            if now <= LONGEST_RUN_S + 1.0 {
                world.insert_resource(state);
            } else {
                set_fade_alpha(0.0);
            }
            return;
        }
        if state.fade.alpha(now) <= 0.0 || now > LONGEST_RUN_S + 1.0 {
            set_fade_alpha(0.0);
            info!("hydra_runner: {} done after {now:.1} s", state.title);
            return;
        }
    }
    state.threads = threads;
    world.insert_resource(state);
}

/// Keeps the player still while a blocking sequence (e.g. an elevator fade) runs.
pub(crate) fn hold_still(run: Option<Res<HydraRun>>, mut game: ResMut<Game>) {
    if run.is_some_and(|r| r.hold_player) {
        game.movement = (0.0, 0.0);
    }
}

#[cfg(test)]
pub(crate) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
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
        };
        assert_eq!(f.alpha(0.5), 0.0);
        assert!((f.alpha(1.25) - 0.5).abs() < 1e-6);
        assert_eq!(f.alpha(2.0), 1.0);
    }

    #[test]
    fn has_tag_is_false_for_the_player_and_not_turns_it() {
        let script = Script {
            name: "hyd.x".into(),
            events: vec![],
            toolbox: vec![],
        };
        let tag = |negated| Condition {
            subject: None,
            op: "Has Tag".into(),
            value: "tag.x.is_polymorphed".into(),
            negated,
        };
        let log = sim::quests::Log::default();
        assert_eq!(test_for_player(&script, &tag(false), &log, None), Some(false));
        assert_eq!(test_for_player(&script, &tag(true), &log, None), Some(true));
        let faction = Condition {
            subject: None,
            op: "Is Faction".into(),
            value: "republic".into(),
            negated: false,
        };
        assert_eq!(
            test_for_player(&script, &faction, &log, Some(true)),
            Some(true)
        );
        assert_eq!(
            test_for_player(&script, &faction, &log, Some(false)),
            Some(false)
        );
        assert_eq!(test_for_player(&script, &faction, &log, None), None);
    }

    #[test]
    fn parse_assign_values_handles_bools_and_ints() {
        assert_eq!(parse_assign_value("true"), Some(1));
        assert_eq!(parse_assign_value("False"), Some(0));
        assert_eq!(parse_assign_value(" 42 "), Some(42));
        assert_eq!(parse_assign_value("abc"), None);
    }

    #[test]
    fn target_matches_full_or_tail_fqn() {
        assert!(target_matches(
            "plc.generic.door.impship_largedoor_basic",
            "impship_largedoor_basic"
        ));
        assert!(target_matches(
            "enc.location.flashpoint.republic.act_one.capital.event.rep_airlock.enc_lieutenant_isric",
            "enc_lieutenant_isric"
        ));
        assert!(!target_matches("plc.a.door_1", "door_2"));
    }

    #[test]
    fn enqueue_custom_and_event_names_resolve_cleanly() {
        let _guard = test_guard();
        clear_area_state();
        assert_eq!(resolve_event_name("chose_dest_Cor"), "On Custom:chose_dest_Cor");
        assert_eq!(resolve_event_name("On Death"), "On Death");
        assert_eq!(
            resolve_event_name("On Custom:go_defeat_vokk"),
            "On Custom:go_defeat_vokk"
        );
        enqueue_custom("hyd.test.qst_events", "go_defeat_vokk", "4611686033507370314", false);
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
                id: None,
            }),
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
            Some(("hyd.a.b".into(), "On Use".into()))
        );
        assert_eq!(
            resolve_script_call(&act("go_help_asara", None), Some("hyd.a.b")),
            Some(("hyd.a.b".into(), "On Custom:go_help_asara".into()))
        );
    }

    #[test]
    fn ability_requests_queue_with_empty_or_none_subject() {
        let _guard = test_guard();
        clear_area_state();
        queue_ability_request(
            "abl.flashpoint.bolster.buff_for_support_droid",
            normalize_target(Some("<none>")),
        );
        queue_ability_request(
            "abl.world_design.utility.ballistic.explode_ground_target",
            normalize_target(Some("a:enc.test.isric")),
        );
        queue_ability_request("abl.test.empty", normalize_target(Some("  ")));
        let drained = take_ability_requests();
        assert_eq!(
            drained,
            vec![
                (
                    "abl.flashpoint.bolster.buff_for_support_droid".to_string(),
                    None
                ),
                (
                    "abl.world_design.utility.ballistic.explode_ground_target".to_string(),
                    Some("a:enc.test.isric".to_string())
                ),
                ("abl.test.empty".to_string(), None),
            ]
        );
        assert!(take_ability_requests().is_empty());
    }

    #[test]
    fn placeable_state_epoch_increments_monotonically_and_take_system_messages_drains() {
        let _guard = test_guard();
        clear_area_state();
        let e0 = placeable_state_epoch();
        let mut world = World::new();
        apply_placeable_state(&mut world, "plc.generic.door.impship_largedoor_basic", "Open");
        let e1 = placeable_state_epoch();
        assert!(e1 > e0);
        assert_eq!(
            placeable_state("plc.generic.door.impship_largedoor_basic").as_deref(),
            Some("Open")
        );
        apply_placeable_state(&mut world, "plc.generic.door.repship_airlock", "FusionCut");
        let e2 = placeable_state_epoch();
        assert!(e2 > e1);
        clear_area_state();
        let e3 = placeable_state_epoch();
        assert!(e3 > e2);
        assert_eq!(
            placeable_state("plc.generic.door.impship_largedoor_basic"),
            None
        );

        if let Ok(mut msgs) = system_messages().lock() {
            msgs.push("Airlock breached!".into());
        }
        assert_eq!(take_system_messages(), vec!["Airlock breached!".to_string()]);
        assert!(take_system_messages().is_empty());
    }

    #[test]
    fn select_group_prefers_explicit_some_true_over_unknown_conditions() {
        let log = sim::quests::Log::default();
        let script = Script {
            name: "hyd.test.unknown_vs_known".into(),
            events: vec![hydra::Event {
                name: "On Enter".into(),
                actions: vec![],
                groups: vec![
                    hydra::Group {
                        conditions: vec![Condition {
                            subject: None,
                            op: "Is Phase Owner".into(),
                            value: "true".into(),
                            negated: false,
                        }],
                        actions: vec![Action {
                            name: "Area Cast".into(),
                            arg: "abl.unknown".into(),
                            subject: None,
                        }],
                        any: false,
                    },
                    hydra::Group {
                        conditions: vec![Condition {
                            subject: None,
                            op: "Is Faction".into(),
                            value: "republic".into(),
                            negated: false,
                        }],
                        actions: vec![Action {
                            name: "Execute Hydra Script".into(),
                            arg: "hyd.bolster:Esseles".into(),
                            subject: None,
                        }],
                        any: false,
                    },
                ],
            }],
            toolbox: vec![],
        };
        let picked = select_group(&script, &script.events[0], &log, Some(true)).unwrap();
        assert_eq!(picked.actions[0].arg, "hyd.bolster:Esseles");
    }

    #[test]
    fn phase_controller_and_inst_vokk_select_story_mode_group() {
        let log = sim::quests::Log::default();
        let cond_eq = |val: &str| Condition {
            subject: None,
            op: "==".into(),
            value: val.into(),
            negated: false,
        };
        let phase_controller = Script {
            name: "hyd.location.flashpoint.republic.act_one.capital.phase.phase_controller".into(),
            events: vec![hydra::Event {
                name: "On Enter".into(),
                actions: vec![],
                groups: vec![
                    hydra::Group {
                        conditions: vec![cond_eq("3")],
                        actions: vec![Action {
                            name: "Area Cast".into(),
                            arg: "abl.flashpoint.bolster.buff_for_support_droid".into(),
                            subject: None,
                        }],
                        any: false,
                    },
                    hydra::Group {
                        conditions: vec![cond_eq("2"), cond_eq("1")],
                        actions: vec![Action {
                            name: "Execute Hydra Script".into(),
                            arg: "hyd.location.flashpoint.general.bolster_script:Black Talon / Esseles"
                                .into(),
                            subject: None,
                        }],
                        any: true,
                    },
                ],
            }],
            toolbox: vec![],
        };
        let picked = select_group(&phase_controller, &phase_controller.events[0], &log, None)
            .unwrap();
        assert_eq!(
            picked.actions[0].arg,
            "hyd.location.flashpoint.general.bolster_script:Black Talon / Esseles"
        );

        let inst_vokk = Script {
            name: "hyd.location.flashpoint.republic.act_one.capital.enemy.inst_vokk".into(),
            events: vec![hydra::Event {
                name: "On Custom:lightning_storm".into(),
                actions: vec![],
                groups: vec![
                    hydra::Group {
                        conditions: vec![cond_eq("1"), cond_eq("3")],
                        actions: vec![Action {
                            name: "Use Ability".into(),
                            arg: "abl.npc.ability.custom.boss.vokk.lightning_storm".into(),
                            subject: None,
                        }],
                        any: true,
                    },
                    hydra::Group {
                        conditions: vec![cond_eq("2")],
                        actions: vec![Action {
                            name: "Use Ability".into(),
                            arg: "abl.npc.ability.custom.boss.vokk.hard.lightning_storm".into(),
                            subject: None,
                        }],
                        any: false,
                    },
                ],
            }],
            toolbox: vec![],
        };
        let vokk_picked = select_group(&inst_vokk, &inst_vokk.events[0], &log, None).unwrap();
        assert_eq!(
            vokk_picked.actions[0].arg,
            "abl.npc.ability.custom.boss.vokk.lightning_storm"
        );
    }

    #[test]
    fn enqueue_for_object_preserves_talk_object_record() {
        let _guard = test_guard();
        clear_area_state();
        enqueue_for_object(
            "hyd.test.obj",
            vec![Action {
                name: "Play Conversation".into(),
                arg: "cnv.test.delayed".into(),
                subject: None,
            }],
            "4611686033507370314",
            true,
            Some("plc.test.console".into()),
        );
        let q = pending().lock().unwrap().drain(..).collect::<Vec<_>>();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].talk_object.as_deref(), Some("plc.test.console"));
        clear_area_state();
    }
}
