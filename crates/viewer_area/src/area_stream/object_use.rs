//! Using an object of the area: who may, what it gives, which state it goes
//! to and when it goes away.
//!
//! An object's own state is kept in [`PhaseState`] under a key of its own
//! ([`object_key`]), so opening one chest leaves the others of its record
//! closed. A change its record lists is played by the event the record names,
//! and that event then sets the state.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::Game;
use crate::hydra_runner::queues::push_gui;
use crate::hydra_runner::{
    ActorContext, GuiCommand, actors, enqueue_actions_with_ctx, enqueue_event,
};
use bevy::prelude::*;
use openhero_state::phases::{PhaseState, PhasedPlaceableEntry, PhasedPlaceables};
use play::EntityId;
use play::interact::{Interactable, InteractableKind};
use swtor_story::hydra::{ACTOR_OBJECT_SELF, Action, Term};
use swtor_story::phases::PlaceableTimer;
use swtor_story::placeables::PlaceableMeta;
use swtor_story::placeables::rules::{Hook, UsedAs, User, object_key, object_state};

/// Stands for one solid model that can appear or go away, by its collider's
/// index. The collider is on while this entity is not hidden.
#[derive(Component, Debug, Clone, Copy)]
pub struct SolidPiece(pub usize);

/// Words in the name of a record or model that can close off a way (inferred
/// from the names the game uses).
const WAY_WORDS: [&str; 20] = [
    "door",
    "gate",
    "airlock",
    "hatch",
    "portal",
    "elev",
    "lift",
    "field",
    "barrier",
    "barricade",
    "blockade",
    "shield",
    "wall",
    "fence",
    "rubble",
    "debris",
    "boulder",
    "bridge",
    "ramp",
    "cage",
];

/// Whether an object that is no door can stay solid without ever closing off a
/// way the player has to take. A container always can. An area exit cannot,
/// nor can an object that using takes away or one named after something that
/// blocks a way.
pub fn never_a_way(item: &Interactable, meta: &PlaceableMeta, model: &str) -> bool {
    let names_a_way = |name: &str| {
        let name = name.to_ascii_lowercase();
        WAY_WORDS.iter().any(|word| name.contains(word))
    };
    let record = item.record.rsplit('.').next().unwrap_or_default();
    let model = model.rsplit(['/', '\\']).next().unwrap_or_default();
    match item.kind {
        InteractableKind::LootChest => true,
        InteractableKind::AreaExit | InteractableKind::Door => false,
        _ => !item.destroys && !meta.despawn_on_use && !names_a_way(record) && !names_a_way(model),
    }
}

/// How long an object a mission still needs stays used when no other object of
/// its record can be used, in milliseconds (estimate).
const NEEDED_BACK_MS: u64 = 5_000;

/// A container the player opened.
struct Opened {
    id: u64,
    /// What its loot is kept under.
    corpse: EntityId,
    emptied: bool,
}

static OPENED: Mutex<Vec<Opened>> = Mutex::new(Vec::new());

/// Tells that nothing is left under `corpse`. A container opened there goes to
/// its end state.
pub fn container_emptied(corpse: EntityId) {
    if let Ok(mut opened) = OPENED.lock() {
        for container in opened.iter_mut().filter(|c| c.corpse == corpse) {
            container.emptied = true;
        }
    }
}

/// Why the player may not use the object, in a sentence for them. `None` when
/// they may.
pub fn refusal(g: &Game, placeables: Option<&PhasedPlaceables>, id: u64) -> Option<String> {
    let entry = placeables?.get_by_interactable(id)?;
    let user = User {
        level: i64::from(g.player_level),
        republic: crate::elevators::player_is_republic(),
        // The game is played alone, so the player started everything.
        instigator: true,
    };
    entry
        .meta
        .rules
        .may_use(user)
        .err()
        .map(|refusal| refusal.to_string())
}

/// One use of an object.
#[derive(Debug, Clone, Copy)]
pub struct Use<'a> {
    pub id: u64,
    pub area: &'a str,
    /// The state the player's missions give the object
    /// (`Missions::phase_state_object`).
    pub mission_state: Option<&'a str>,
}

/// The player finished using an object. `corpse` is what a container's loot is
/// kept under.
pub fn finish_use(
    g: &Game,
    states: &mut PhaseState,
    placeables: &PhasedPlaceables,
    using: Use,
    corpse: Option<EntityId>,
) {
    let id = using.id;
    let (Some(entry), Some(item)) = (
        placeables.get_by_interactable(id),
        g.interactables.iter().find(|item| item.id == id),
    ) else {
        return;
    };
    let meta = &entry.meta;
    if let Some(codex) = meta.rules.codex.clone() {
        push_gui(GuiCommand::GrantCodex { codex });
    }
    let used_as = match item.kind {
        InteractableKind::Door => UsedAs::Door,
        InteractableKind::LootChest => UsedAs::Container,
        _ => UsedAs::Object,
    };
    let current = current_state(states, entry, using.mission_state);
    let to = meta.state_after_use(&entry.record, used_as, current.as_deref());
    if let Some(to) = &to {
        change_state(
            g,
            states,
            placeables,
            entry,
            current.as_deref(),
            to,
            using.area,
        );
    }
    let container = corpse.filter(|_| used_as == UsedAs::Container);
    if let Some(corpse) = container
        && let Ok(mut opened) = OPENED.lock()
        && !opened.iter().any(|known| known.id == id)
    {
        opened.push(Opened {
            id,
            corpse,
            emptied: false,
        });
    }
    if states.0.despawned_placeables.contains_key(&id) {
        return;
    }
    let now = g.world.now;
    let after = |ms: Option<u64>| ms.filter(|&ms| ms > 0).map(|ms| now.saturating_add(ms));
    let timer = if meta.despawn_on_use {
        let hide_at_ms = if container.is_some() {
            // It stays for as long as something is left in it, or for the
            // time its record gives.
            after(meta.rules.partial_loot_ms).unwrap_or(u64::MAX)
        } else if to.is_some() {
            after(meta.despawn_time_ms).unwrap_or(now)
        } else {
            // Nothing about it would show that it was used.
            now
        };
        PlaceableTimer::Despawn {
            hide_at_ms,
            // No record says when an object comes back.
            respawn_at_ms: None,
        }
    } else if meta.disable_on_use || meta.disable_for_time {
        PlaceableTimer::Disable {
            reenable_at_ms: after(meta.disable_time_ms),
        }
    } else {
        return;
    };
    states.0.despawned_placeables.insert(id, timer);
    states.0.dirty_epoch = states.0.dirty_epoch.saturating_add(1);
}

/// The state an object is in: its own, its record's, its missions' or the one
/// it starts in.
fn current_state(
    states: &PhaseState,
    entry: &PhasedPlaceableEntry,
    mission_state: Option<&str>,
) -> Option<String> {
    object_state(
        &states.0.placeable_states,
        &entry.record,
        entry.interactable_id,
    )
    .map(String::as_str)
    .or(mission_state)
    .or(entry.meta.start_state.as_deref())
    .map(str::to_string)
}

/// A change an event is playing. The event is to set the state itself.
struct Playing {
    id: u64,
    from: Option<String>,
    to: String,
    /// How long the event still has for it, in seconds.
    left_s: f32,
}

static PLAYING: Mutex<Vec<Playing>> = Mutex::new(Vec::new());

/// How long after its last state action an event is given up on, in seconds
/// (estimate). It covers the few frames until a queued event runs.
const PLAY_MARGIN_S: f32 = 0.25;

/// Notes that `hook` now plays the change of object `id`. It replaces a change
/// that was still playing.
fn note_playing(id: u64, from: Option<&str>, to: &str, hook: Hook) {
    if let Ok(mut playing) = PLAYING.lock() {
        playing.retain(|known| known.id != id);
        playing.push(Playing {
            id,
            from: from.map(str::to_string),
            to: to.to_string(),
            left_s: hook.does.last_ms as f32 / 1000.0 + PLAY_MARGIN_S,
        });
    }
}

fn forget_playing(id: u64) {
    if let Ok(mut playing) = PLAYING.lock() {
        playing.retain(|known| known.id != id);
    }
}

/// Whether an event is already bringing object `id` to the state `to`.
fn is_playing(id: u64, to: &str) -> bool {
    PLAYING.lock().is_ok_and(|playing| {
        playing
            .iter()
            .any(|known| known.id == id && known.to.eq_ignore_ascii_case(to.trim()))
    })
}

/// Sets one object's state through the script queue, after the events that are
/// already in it. `script` is the object's own transition script.
fn enqueue_state(script: &str, to: &str, area: &str, ctx: ActorContext) {
    let action = Action {
        name: "Set Dynamic Placeable State".into(),
        arg: to.trim().to_string(),
        subject_key: Some(ACTOR_OBJECT_SELF),
        ..Default::default()
    };
    enqueue_actions_with_ctx(script, vec![action], area, false, None, ctx);
}

/// Brings one object to the state `to`. The event its record names for this
/// change plays it. An event that does not set the state, or no event at all,
/// leaves that to this function.
fn change_state(
    g: &Game,
    states: &mut PhaseState,
    placeables: &PhasedPlaceables,
    entry: &PhasedPlaceableEntry,
    from: Option<&str>,
    to: &str,
    area: &str,
) {
    let Some(id) = entry.interactable_id else {
        return;
    };
    if let Some(hook) = entry.meta.transitions.hook(from, to) {
        let item = g.interactables.iter().find(|item| item.id == id);
        let at = item.map(|item| item.position);
        enqueue_event(
            hook.script,
            hook.event,
            area,
            false,
            own_context(&entry.record, at),
        );
        if hook.does.sets_state {
            note_playing(id, from, to, hook);
            return;
        }
    }
    forget_playing(id);
    states.set_placeable_state(object_key(&entry.record, id), to);
    tell_record_state(g, states, placeables, &entry.record);
}

/// Tells the scripts' "Is In State" test, which knows only records, the state
/// of `record`. It is the state all placed objects of the record share. While
/// they differ, the last state they shared stays.
fn tell_record_state(g: &Game, states: &PhaseState, placeables: &PhasedPlaceables, record: &str) {
    let mut each = g
        .interactables
        .iter()
        .filter(|item| item.record == record)
        .filter_map(|item| placeables.get_by_interactable(item.id))
        .map(|entry| current_state(states, entry, None));
    if let Some(Some(first)) = each.next()
        && each.all(|state| state.is_some_and(|state| state.eq_ignore_ascii_case(&first)))
    {
        actors::set_actor_state(record, &first);
    }
}

/// [`tell_record_state`] for a script that changed one object of `record`.
pub fn tell_state_after_script(world: &World, record: &str) {
    if let (Some(g), Some(states), Some(placeables)) = (
        world.get_resource::<Game>(),
        world.get_resource::<PhaseState>(),
        world.get_resource::<PhasedPlaceables>(),
    ) {
        tell_record_state(g, states, placeables, record);
    }
}

/// Makes "Is In State" answer for the one object an event runs on. Returns
/// what the record's state has to be put back to after the event's conditions
/// were tested, when other objects share the record.
pub fn tell_own_state(world: &World, ctx: &ActorContext) -> Option<(String, String)> {
    let g = world.get_resource::<Game>()?;
    let placeables = world.get_resource::<PhasedPlaceables>()?;
    let record = ctx.object_self.as_deref()?;
    let of_record = || {
        g.interactables
            .iter()
            .filter(|item| item.record.eq_ignore_ascii_case(record))
    };
    let alone = of_record().count() == 1;
    let item = of_record().find(|item| match ctx.self_pos {
        Some(at) => Vec3::from(item.position).distance_squared(Vec3::from(at)) < 1e-4,
        None => alone,
    })?;
    let entry = placeables.get_by_interactable(item.id)?;
    let mission_state = world
        .get_resource::<openhero_state::QuestIndex>()
        .and_then(|index| index.missions.as_ref())
        .and_then(|m| m.phase_state_object(&item.record, &g.world.quests));
    let now = current_state(world.get_resource::<PhaseState>()?, entry, mission_state)?;
    let before = actors::actor_state(&item.record).or_else(|| entry.meta.start_state.clone());
    actors::set_actor_state(&item.record, &now);
    before
        .filter(|_| !alone)
        .map(|before| (item.record.clone(), before))
}

/// What an object's own script runs as.
fn own_context(record: &str, at: Option<[f32; 3]>) -> ActorContext {
    ActorContext {
        self_actor: Some(record.to_string()),
        object_self: Some(record.to_string()),
        instigator: Some(actors::PLAYER_ACTOR.to_string()),
        phase_owner: Some(actors::PLAYER_ACTOR.to_string()),
        self_pos: at,
        ..Default::default()
    }
}

/// The state key of the one object whose own transition script is running, or
/// `None` when `script` is not `target`'s transition script. The script knows
/// its object's record and place, and several objects can share the record.
pub fn own_object_key(
    world: &World,
    target: &str,
    script: Option<&str>,
    ctx: &ActorContext,
) -> Option<String> {
    let (script, at) = (script?, Vec3::from(ctx.self_pos?));
    if !ctx.object_self.as_deref()?.eq_ignore_ascii_case(target) {
        return None;
    }
    let placeables = world.get_resource::<PhasedPlaceables>()?;
    world
        .get_resource::<Game>()?
        .interactables
        .iter()
        .filter(|item| Vec3::from(item.position).distance_squared(at) < 1e-4)
        .find_map(|item| {
            let entry = placeables.get_by_interactable(item.id)?;
            let own = entry.meta.transitions.script.as_deref()?;
            (entry.record.eq_ignore_ascii_case(target) && own.eq_ignore_ascii_case(script))
                .then(|| object_key(&entry.record, item.id))
        })
}

/// The one placed object a script means by `term`, by its interactable id.
///
/// Several placed objects can share a record. The script's toolbox then gives
/// the id the room file has for the one that is meant. `None` when the record
/// is placed only once, or when the area has nothing with that id. The caller
/// then goes by the record alone.
pub fn named_copy(world: &World, term: Option<&Term>) -> Option<u64> {
    let term = term?;
    let instance = term.id?;
    let g = world.get_resource::<Game>()?;
    let copies: Vec<&Interactable> = g
        .interactables
        .iter()
        .filter(|item| item.record.eq_ignore_ascii_case(term.name.trim()))
        .collect();
    if copies.len() < 2 {
        return None;
    }
    let area = world.get_resource::<openhero_state::ParsedAreaCache>()?;
    let at = area
        .0
        .rooms
        .iter()
        .filter_map(|(_, placed)| placed.as_ref()?.as_ref().ok())
        .flatten()
        .find(|placed| placed.id == instance)?
        .position()?;
    let at = Vec3::from(at) * swtor_world::spawners::GR2_TO_METRES;
    copies
        .into_iter()
        .find(|item| Vec3::from(item.position).distance_squared(at) < 1e-4)
        .map(|item| item.id)
}

/// Plays a script's "Transition to State" on every object `target` names, or
/// only on the one with the id `copy` ([`named_copy`]).
/// `running` is the event the request comes from. Returns `false`, having done
/// nothing, when one of the objects has no event for the change, or when the
/// request comes from the event that plays this very change. The caller then
/// sets the state itself.
pub fn request_transition(
    world: &World,
    target: &str,
    copy: Option<u64>,
    to: &str,
    (script, running): (Option<&str>, Option<&str>),
    area: &str,
    ctx: &ActorContext,
) -> bool {
    let (Some(g), Some(states), Some(placeables)) = (
        world.get_resource::<Game>(),
        world.get_resource::<PhaseState>(),
        world.get_resource::<PhasedPlaceables>(),
    ) else {
        return false;
    };
    let own = own_object_key(world, target, script, ctx);
    let missions = world
        .get_resource::<openhero_state::QuestIndex>()
        .and_then(|index| index.missions.as_ref());
    let mut runs: Vec<(u64, Option<String>, Hook, ActorContext)> = Vec::new();
    let mut found = false;
    for item in &g.interactables {
        let Some(entry) = placeables.get_by_interactable(item.id) else {
            continue;
        };
        let meant = match (&own, copy) {
            (Some(key), _) => *key == object_key(&entry.record, item.id),
            (None, Some(copy)) => item.id == copy,
            (None, None) => {
                actors::target_matches(&item.record, target)
                    || actors::target_matches(&item.name, target)
            }
        };
        if !meant {
            continue;
        }
        found = true;
        let mission_state =
            missions.and_then(|m| m.phase_state_object(&item.record, &g.world.quests));
        let from = current_state(states, entry, mission_state);
        if from
            .as_deref()
            .is_some_and(|from| from.eq_ignore_ascii_case(to.trim()))
        {
            continue;
        }
        let Some(hook) = entry.meta.transitions.hook(from.as_deref(), to) else {
            return false;
        };
        let playing = is_playing(item.id, to);
        if own.is_some()
            && (playing || running.is_some_and(|event| event.eq_ignore_ascii_case(hook.event)))
        {
            return false;
        }
        if !playing {
            let ctx = own_context(&entry.record, Some(item.position));
            runs.push((item.id, from, hook, ctx));
        }
    }
    for (id, from, hook, ctx) in runs {
        enqueue_event(hook.script, hook.event, area, false, ctx.clone());
        if hook.does.sets_state {
            note_playing(id, from.as_deref(), to, hook);
        } else {
            forget_playing(id);
            enqueue_state(hook.script, to, area, ctx);
        }
    }
    found
}

/// What [`tick_used_objects`] saw the last time.
#[derive(Default)]
pub struct Seen {
    area: String,
    /// The objects with a timer, and whether each one's hiding time had come.
    timed: HashMap<u64, bool>,
    /// For each object in a state of its own or with a timer: the state its
    /// missions gave it, and whether one of them wanted it used.
    missions: HashMap<u64, (Option<String>, bool)>,
    /// The records a mission needs and that have no usable object left, and
    /// since when.
    needed: HashMap<String, u64>,
}

/// Follows the objects the player used: closes emptied containers for good,
/// takes objects away when their time has come, and puts an object back to its
/// first state when it can be used again. An object a mission still needs comes
/// back too, so that no step is left without its object.
/// Runs before the phasing sync, which shows what changed here.
pub fn tick_used_objects(
    mut game: ResMut<Game>,
    states: Option<ResMut<PhaseState>>,
    placeables: Option<Res<PhasedPlaceables>>,
    mut index: Option<ResMut<openhero_state::QuestIndex>>,
    time: Option<Res<Time>>,
    mut seen: Local<Seen>,
) {
    let (Some(mut states), Some(placeables)) = (states, placeables) else {
        return;
    };
    if seen.area != states.0.area_id {
        *seen = Seen {
            area: states.0.area_id.clone(),
            ..Default::default()
        };
        if let Ok(mut opened) = OPENED.lock() {
            opened.clear();
        }
        if let Ok(mut playing) = PLAYING.lock() {
            playing.clear();
        }
    }
    let area = states.0.area_id.clone();
    let dt = time.map_or(0.0, |time| time.delta_secs());
    for (id, to) in take_unfinished(&states, dt) {
        let (Some(entry), Some(item)) = (
            placeables.get_by_interactable(id),
            game.interactables.iter().find(|item| item.id == id),
        ) else {
            continue;
        };
        if let Some(script) = entry.meta.transitions.script.as_deref() {
            let ctx = own_context(&entry.record, Some(item.position));
            enqueue_state(script, &to, &area, ctx);
        }
    }
    let now = game.world.now;
    for id in take_emptied() {
        let Some(entry) = placeables.get_by_interactable(id) else {
            continue;
        };
        if let Some(to) = entry.meta.end_state.as_deref() {
            let from = current_state(&states, entry, None);
            if !from
                .as_deref()
                .is_some_and(|from| from.eq_ignore_ascii_case(to))
            {
                change_state(
                    &game,
                    &mut states,
                    &placeables,
                    entry,
                    from.as_deref(),
                    to,
                    &area,
                );
            }
        }
        if let Some(PlaceableTimer::Despawn { hide_at_ms, .. }) =
            states.0.despawned_placeables.get_mut(&id)
        {
            *hide_at_ms = now.saturating_add(entry.meta.despawn_time_ms.unwrap_or(0));
        }
    }

    // `sync_phase_visibility` looks again only when the epoch moves.
    let timed: HashMap<u64, bool> = states
        .0
        .despawned_placeables
        .iter()
        .map(|(&id, timer)| {
            let gone =
                matches!(timer, PlaceableTimer::Despawn { hide_at_ms, .. } if now >= *hide_at_ms);
            (id, gone)
        })
        .collect();
    if timed
        .iter()
        .any(|(id, gone)| *gone && seen.timed.get(id) != Some(&true))
    {
        states.0.dirty_epoch = states.0.dirty_epoch.saturating_add(1);
    }
    let mut back: HashSet<u64> = seen
        .timed
        .keys()
        .filter(|id| !timed.contains_key(id))
        .copied()
        .collect();
    seen.timed = timed;

    // A mission that gives the object another state, or that wants it used
    // again after a restart, finds it as its record has it.
    let own: Vec<u64> = states
        .0
        .placeable_states
        .keys()
        .filter_map(|key| key.rsplit_once('#')?.1.parse().ok())
        .chain(seen.timed.keys().copied())
        .chain(game.interactables.iter().filter_map(|item| {
            // A gathering node grows back by itself.
            (item.destroys
                && game.destroyed_objects.contains(&item.id)
                && swtor_story::placeables::gathering_skill_of(&item.record, None).is_none())
            .then_some(item.id)
        }))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    seen.missions.retain(|id, _| own.contains(id));
    if !own.is_empty()
        && let Some(missions) = index.as_deref_mut().and_then(|index| index.loaded())
    {
        let log = &game.world.quests;
        let mut needed: HashSet<&str> = HashSet::new();
        for &id in &own {
            let Some(entry) = placeables.get_by_interactable(id) else {
                continue;
            };
            let is = (
                missions
                    .phase_state_object(&entry.record, log)
                    .map(str::to_string),
                missions.current_use_target(log, &entry.record),
            );
            let was = seen.missions.insert(id, is.clone());
            if was.is_some_and(|was| (is.0.is_some() && is.0 != was.0) || (is.1 && !was.1)) {
                back.insert(id);
            }
            let record = entry.record.as_str();
            let wanted = missions.current_use_target(log, record)
                || missions.current_kill_target(log, record)
                || missions.talk_undecided(log, record);
            // An object with a time of its own comes back by itself, and a
            // conversation counts the use when it ends.
            let waits = game.talk.is_some()
                || matches!(
                    states.0.despawned_placeables.get(&id),
                    Some(PlaceableTimer::Disable {
                        reenable_at_ms: Some(_)
                    })
                );
            if wanted
                && !waits
                && !game
                    .interactables
                    .iter()
                    .any(|item| item.record == record && !item.restricted && !item.phased_out)
            {
                needed.insert(record);
            }
        }
        seen.needed
            .retain(|record, _| needed.contains(record.as_str()));
        for record in needed {
            let since = *seen.needed.entry(record.to_string()).or_insert(now);
            if now.saturating_sub(since) >= NEEDED_BACK_MS {
                back.extend(own.iter().copied().filter(|&id| {
                    placeables
                        .get_by_interactable(id)
                        .is_some_and(|entry| entry.record == record)
                }));
            }
        }
    }
    for id in back {
        let Some(entry) = placeables.get_by_interactable(id) else {
            continue;
        };
        if game.destroyed_objects.contains(&id) {
            let spot = game
                .interactables
                .iter()
                .find(|item| item.id == id && item.destroys)
                .map(|item| item.position);
            if let Some(spot) = spot {
                game.destroyed_objects.remove(&id);
                game.destroyed_spots.retain(|gone| *gone != spot);
                states.0.dirty_epoch = states.0.dirty_epoch.saturating_add(1);
            }
        }
        // Whoever its script sent away is back with it.
        states.0.clear_copies_switched_by(id);
        let key = object_key(&entry.record, id);
        if states.0.despawned_placeables.contains_key(&id)
            || states.0.placeable_states.contains_key(&key)
        {
            states.0.despawned_placeables.remove(&id);
            states.reset_placeable(&key);
            forget_playing(id);
            tell_record_state(&game, &states, &placeables, &entry.record);
        }
    }
}

/// The changes whose event is over and that left their object as it was, each
/// given once. An event can test a condition that does not hold, and a script
/// can stop it. `dt` is the time since the last call, in seconds.
fn take_unfinished(states: &PhaseState, dt: f32) -> Vec<(u64, String)> {
    let Ok(mut playing) = PLAYING.lock() else {
        return Vec::new();
    };
    let mut unfinished = Vec::new();
    playing.retain_mut(|change| {
        let suffix = format!("#{}", change.id);
        let state = states
            .0
            .placeable_states
            .iter()
            .find(|(key, _)| key.ends_with(&suffix))
            .map(|(_, state)| state.as_str());
        // The event moved the object, to this state or one of its own choice.
        if state.is_some_and(|state| {
            !change
                .from
                .as_deref()
                .is_some_and(|from| from.eq_ignore_ascii_case(state))
        }) {
            return false;
        }
        change.left_s -= dt;
        if change.left_s > 0.0 {
            return true;
        }
        unfinished.push((change.id, change.to.clone()));
        false
    });
    unfinished
}

/// The opened containers with nothing left in them, each given once.
fn take_emptied() -> Vec<u64> {
    let Ok(mut opened) = OPENED.lock() else {
        return Vec::new();
    };
    let emptied = opened.iter().filter(|c| c.emptied).map(|c| c.id).collect();
    opened.retain(|c| !c.emptied);
    emptied
}

/// Lets the player walk through a solid model that is not there.
pub fn sync_solid_pieces(
    walk: Option<ResMut<viewer::Walk>>,
    pieces: Query<(&SolidPiece, &Visibility), Changed<Visibility>>,
) {
    let Some(mut walk) = walk else {
        return;
    };
    if pieces.is_empty() {
        return;
    }
    let collision = std::sync::Arc::make_mut(&mut walk.collision);
    for (piece, visibility) in &pieces {
        collision.set_instance_active(piece.0, *visibility != Visibility::Hidden);
    }
}

#[cfg(test)]
mod tests;
