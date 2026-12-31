//! What scripts do during a conversation or cutscene, so that leaving it part
//! way undoes it.
//!
//! The quest log is brought back by [`Game::close_talk`]. The rest of what a
//! script changes is dealt with here, in two ways. What stays with the
//! character, such as items, unlocks and letters, is not carried out until the
//! scene is over ([`hold_back`]). What belongs to the area, such as who is
//! shown and which doors are open, is copied as the scene begins and put back
//! when the player leaves it.
//!
//! Scripts that ran before the scene keep running during it. What they do is
//! not the scene's, so it is done again after the area is put back
//! ([`note_outside`]).

use std::sync::Mutex;

use bevy::prelude::*;
use openhero_state::phases::{DoorLock, PhaseState, PhasedPlaceables};
use swtor_story::hydra::Action;

use super::actors::KeptActors;
use super::conditions::KeptVariables;
use super::queues::ActorContext;
use super::{Fade, HydraRun, RECOVER_FADE_S, commands};
use crate::Game;

/// The area as scripts had left it when the open scene began.
#[derive(Resource)]
struct BeforeScene {
    /// The scene's number.
    scene: u64,
    area: String,
    phases: Option<PhaseState>,
    /// The lock of each placeable, by its place in the list.
    locks: Vec<DoorLock>,
    variables: KeptVariables,
    actors: KeptActors,
    fade: Fade,
    hold_player: bool,
    /// Where the player stood, once a script of the scene has moved them.
    place: Option<Place>,
    /// What scripts from before the scene have done since it began.
    outside: Vec<Request>,
}

/// Where the player stands and looks.
struct Place {
    motion: viewer::collision::Motion,
    position: [i32; 3],
    facing: f32,
    body_yaw: f32,
    camera_yaw: f32,
}

/// The scene whose changes were undone last.
#[derive(Resource)]
struct UndoneScene(u64);

/// One command of a script, with all it needs to be carried out later.
#[derive(Debug, Clone)]
struct Request {
    /// The character it is for.
    toon: Option<u32>,
    /// What asked for it ([`viewer::cause`]).
    cause: u64,
    action: Action,
    name: String,
    ctx: ActorContext,
    target: Option<String>,
    script: Option<String>,
    area: String,
}

/// The commands that wait for the scene to end, oldest first.
static HELD_BACK: Mutex<Vec<Request>> = Mutex::new(Vec::new());

/// No fade.
const CLEAR: Fade = Fade {
    from: 0.0,
    to: 0.0,
    start: 0.0,
    seconds: 0.0,
    color: [0.0, 0.0, 0.0],
};

/// Whether a list of actions plays a conversation before anything that takes
/// time or moves the player.
pub fn opens_scene(actions: &[Action]) -> bool {
    for action in actions.iter().filter(|a| !a.ignored) {
        match action.name.trim().to_ascii_lowercase().as_str() {
            "wait" | "teleport to" | "travel to" | "travel to via path" => return false,
            "play conversation" | "play ambush conversation" | "play transmission" => {
                return action.arg.trim().starts_with("cnv.");
            }
            _ => {}
        }
    }
    false
}

/// Begins the scene that a script is about to play. Answers false when one is
/// open already, because the script's own does not open then.
pub fn begin(world: &mut World, run: Option<&HydraRun>) -> bool {
    let Some(mut game) = world.get_resource_mut::<Game>() else {
        return false;
    };
    if game.talk.is_some() || game.scene.open().is_some() {
        return false;
    }
    game.begin_scene();
    note_start(world, run);
    true
}

/// Copies the area as it is, when a scene has begun since the last look. `run`
/// is the running scripts, if they are not in the world.
pub fn note_start(world: &mut World, run: Option<&HydraRun>) {
    let open = world.get_resource::<Game>().and_then(|g| g.scene.open());
    let known = world.get_resource::<BeforeScene>().map(|b| b.scene);
    if open == known {
        return;
    }
    let Some(scene) = open else {
        // It was played to its end.
        world.remove_resource::<BeforeScene>();
        return;
    };
    let run = run.or_else(|| world.get_resource::<HydraRun>());
    let before = BeforeScene {
        scene,
        area: world
            .get_resource::<viewer::AreaPlay>()
            .map(|a| a.id.clone())
            .unwrap_or_default(),
        phases: world.get_resource::<PhaseState>().cloned(),
        locks: world
            .get_resource::<PhasedPlaceables>()
            .map(|p| p.entries.iter().map(|e| e.door_lock).collect())
            .unwrap_or_default(),
        variables: KeptVariables::now(),
        actors: KeptActors::now(),
        fade: run.map_or(CLEAR, |r| r.fade),
        hold_player: run.is_some_and(|r| r.hold_player),
        place: None,
        outside: Vec::new(),
    };
    world.insert_resource(before);
}

/// Notes where the player stands, before a script of the open scene moves them.
/// `cause` is the script's number.
pub fn note_place(world: &mut World, cause: u64) {
    let Some(place) = place_of_player(world) else {
        return;
    };
    if let Some(mut before) = world.get_resource_mut::<BeforeScene>()
        && cause >= before.scene
        && before.place.is_none()
    {
        before.place = Some(place);
    }
}

fn place_of_player(world: &World) -> Option<Place> {
    let motion = world.get_resource::<viewer::Walk>()?.motion;
    let game = world.get_resource::<Game>()?;
    Some(Place {
        motion,
        position: game.world.unit(viewer::PLAYER)?.position,
        facing: game.facing,
        body_yaw: game.body_yaw,
        camera_yaw: game.rig.yaw,
    })
}

/// Whether leaving a scene brings back what the command `name` changes.
fn is_put_back(name: &str) -> bool {
    matches!(
        name,
        "=" | "+="
            | "-="
            | "+"
            | "-"
            | "activate"
            | "add counter"
            | "contact grant reaction"
            | "contact transition"
            | "deactivate"
            | "deactivate dispensed encounter"
            | "despawn"
            | "fail absent owners"
            | "forbid quick travel"
            | "give quest item"
            | "prime quest state"
            | "reset encounter"
            | "reset placeable"
            | "set active"
            | "set active and owned"
            | "set all companions status to hidden"
            | "set counter"
            | "set dyn piece invisible"
            | "set dyn piece visible"
            | "set dynamic placeable state"
            | "set faction"
            | "set owner"
            | "set quest failed"
            | "set quest granted"
            | "set quest removed"
            | "set quest state"
            | "set state"
            | "set visible"
            | "spawn"
            | "start dynamic world event"
            | "stop dynamic world event"
            | "stop dynamic world events from group"
            | "take quest item"
            | "transition to state"
    ) || is_companion_command(name)
}

fn is_companion_command(name: &str) -> bool {
    matches!(
        name,
        "contact add"
            | "contact add at status"
            | "contact modify influence"
            | "contact revive"
            | "contact set influence level"
            | "contact set role"
            | "contact set status"
            | "contact summon"
            | "contact summon active"
            | "delete companion"
            | "dismiss companion"
            | "dismiss_companion"
            | "grant companion"
            | "summon companion"
    )
}

/// Whether what the command `name` does stays with the character, and could not
/// be taken back once it is done.
fn is_lasting(name: &str) -> bool {
    matches!(
        name,
        "bind to mapnote"
            | "boost to max level"
            | "discover bindpoint"
            | "force bind to mapnote"
            | "give items"
            | "grant codex"
            | "grant collection unlock"
            | "grant mount"
            | "grant player flair"
            | "grant title"
            | "lock taxi destination"
            | "mirror advanced class"
            | "queue taxi route"
            | "reload ability packages"
            | "roll loot package"
            | "send mail"
            | "set area explored"
            | "set area unexplored"
            | "set discipline"
            | "take items"
            | "take taxi route"
            | "unlock additional advanced class"
            | "unlock taxi destination"
    )
}

/// Remembers a command of a script from before the open scene, if leaving the
/// scene would undo it.
pub fn note_outside(
    world: &mut World,
    action: &Action,
    name: &str,
    cause: u64,
    ctx: &ActorContext,
    target: Option<&str>,
    script: Option<&str>,
) {
    if !is_put_back(name) {
        return;
    }
    if let Some(mut before) = world.get_resource_mut::<BeforeScene>()
        && cause < before.scene
    {
        let area = before.area.clone();
        before.outside.push(Request {
            toon: (openhero_state::hooks().current_toon)(),
            cause,
            action: action.clone(),
            name: name.to_string(),
            ctx: ctx.clone(),
            target: target.map(str::to_string),
            script: script.map(str::to_string),
            area,
        });
    }
}

/// Keeps a command for after the scene, if what it does stays with the
/// character. Answers whether it was kept.
pub fn hold_back(
    world: &World,
    action: &Action,
    name: &str,
    ctx: &ActorContext,
    target: Option<&str>,
    script: Option<&str>,
    area: &str,
) -> bool {
    if !is_lasting(name) || !world.get_resource::<Game>().is_some_and(Game::saves_held) {
        return false;
    }
    let Ok(mut held) = HELD_BACK.lock() else {
        return false;
    };
    info!(
        "hydra_runner: {} {} waits for the scene to end",
        action.name, action.arg
    );
    held.push(Request {
        toon: (openhero_state::hooks().current_toon)(),
        cause: viewer::cause(),
        action: action.clone(),
        name: name.to_string(),
        ctx: ctx.clone(),
        target: target.map(str::to_string),
        script: script.map(str::to_string),
        area: area.to_string(),
    });
    true
}

/// Carries out the commands that waited, once no scene is open. Those for a
/// character who is no longer played are dropped.
pub fn carry_out_held_back(world: &mut World) {
    if HELD_BACK.lock().map_or(true, |h| h.is_empty())
        || world.get_resource::<Game>().is_none_or(Game::saves_held)
    {
        return;
    }
    let held = HELD_BACK
        .lock()
        .map(|mut h| std::mem::take(&mut *h))
        .unwrap_or_default();
    let toon = (openhero_state::hooks().current_toon)();
    for request in held.into_iter().filter(|r| r.toon == toon) {
        let _cause = viewer::caused_by(request.cause);
        commands::dispatch_command(
            world,
            &request.action,
            &request.name,
            &request.ctx,
            request.target.as_deref(),
            request.script.as_deref(),
            &request.area,
        );
    }
}

/// Drops the waiting commands of a scene the player has left.
pub fn drop_held_back(scene: viewer::CancelledScene) {
    if let Ok(mut held) = HELD_BACK.lock() {
        held.retain(|r| !scene.asked_for(r.cause));
    }
}

/// Forgets the copy of an area that is being taken away.
pub fn forget_area(world: &mut World) {
    world.remove_resource::<BeforeScene>();
}

/// Puts the area back as it was before the scene the player has just left, and
/// stops the scene's scripts. `here` is the area.
pub fn undo_left_scene(world: &mut World, here: &str) {
    let Some(scene) = world
        .get_resource::<Game>()
        .and_then(|g| g.scene.cancelled())
    else {
        return;
    };
    if world
        .get_resource::<UndoneScene>()
        .is_some_and(|u| u.0 == scene.from)
    {
        return;
    }
    world.insert_resource(UndoneScene(scene.from));
    super::drop_scene_requests(scene);
    let before = world
        .remove_resource::<BeforeScene>()
        .filter(|b| b.scene == scene.from && b.area == here);
    if let Some(mut run) = world.get_resource_mut::<HydraRun>() {
        let run = &mut *run;
        run.threads.retain(|t| !scene.asked_for(t.cause));
        let (fade, hold_player) = before
            .as_ref()
            .map_or((CLEAR, false), |b| (b.fade, b.hold_player));
        run.hold_player &= hold_player;
        if run.fade != fade {
            run.fade = Fade {
                from: run.fade.alpha(run.clock),
                to: fade.to,
                start: run.clock,
                seconds: RECOVER_FADE_S,
                color: run.fade.color,
            };
        }
    }
    let Some(before) = before else {
        return;
    };
    info!("hydra_runner: the area is put back as it was before the scene");
    before.variables.put_back();
    before.actors.put_back();
    if let Some(mut now) = world.get_resource_mut::<PhaseState>() {
        let mut phases = before.phases.unwrap_or_default();
        // Objects the player has used up are not the scene's doing.
        phases.0.despawned_placeables = std::mem::take(&mut now.0.despawned_placeables);
        phases.0.area_id = std::mem::take(&mut now.0.area_id);
        // A higher number than any before tells everyone to look again.
        phases.0.dirty_epoch = now.0.dirty_epoch + 1;
        *now = phases;
    }
    if let Some(mut placed) = world.get_resource_mut::<PhasedPlaceables>()
        // The effects of the rooms can add entries at the end meanwhile.
        && placed.entries.len() >= before.locks.len()
    {
        for (entry, lock) in placed.entries.iter_mut().zip(before.locks) {
            entry.door_lock = lock;
        }
    }
    super::clear_placeable_state("");
    if let Some(place) = before.place {
        put_player_back(world, place);
    }
    for request in before.outside {
        let _cause = viewer::caused_by(request.cause);
        let mut ctx = request.ctx;
        ctx.current = request.target.or(ctx.current);
        super::enqueue_script_actions(
            request.script.as_deref().unwrap_or("before the scene"),
            request.script.as_deref(),
            vec![request.action],
            &request.area,
            false,
            None,
            ctx,
        );
    }
}

fn put_player_back(world: &mut World, place: Place) {
    if let Some(mut walk) = world.get_resource_mut::<viewer::Walk>() {
        walk.motion = place.motion;
    }
    if let Some(mut game) = world.get_resource_mut::<Game>() {
        game.facing = place.facing;
        game.body_yaw = place.body_yaw;
        game.rig.yaw = place.camera_yaw;
        if let Some(me) = game.world.units.iter_mut().find(|u| u.id == viewer::PLAYER) {
            me.position = place.position;
        }
    }
}
