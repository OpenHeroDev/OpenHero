//! Changing areas while the game runs, instead of starting the program
//! again: character select moving to another character's ship, and the
//! testing menu's area list.
//!
//! An area's start-up and build spawn and insert a great deal from many
//! places (props, terrain, NPCs, lamps, sky, water, effects, music, their
//! caches). Rather than mark each, the world is remembered just before the
//! first area loads ([`remember_baseline`]): its entities, its resources
//! and the main camera's components. Everything the world gained since is
//! the area's, and [`unload_area`] takes it away; the next area then loads
//! through the same start-up and build as the first, behind the loading
//! screen ([`switch_area`]).

use std::collections::HashSet;

use bevy::ecs::component::ComponentId;
use bevy::prelude::*;

use crate::MainCamera;

/// What the world held before any area loaded.
#[derive(Resource)]
pub struct AreaBaseline {
    entities: HashSet<Entity>,
    resources: HashSet<ComponentId>,
    camera: HashSet<ComponentId>,
}

/// Remembers the world as it is before the first area's start-up work.
/// Called once; later loads keep the first baseline.
pub fn remember_baseline(world: &mut World) {
    if world.contains_resource::<AreaBaseline>() {
        return;
    }
    let entities: HashSet<Entity> = world.query::<Entity>().iter(world).collect();
    let resources: HashSet<ComponentId> =
        world.iter_resources().map(|(info, _)| info.id()).collect();
    let camera = main_camera(world)
        .and_then(|c| {
            world
                .inspect_entity(c)
                .ok()
                .map(|i| i.map(|c| c.id()).collect())
        })
        .unwrap_or_default();
    world.insert_resource(AreaBaseline {
        entities,
        resources,
        camera,
    });
}

fn main_camera(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, With<MainCamera>>()
        .iter(world)
        .next()
}

/// `OPENHERO_AREA_SWITCH_DEBUG=1`: what an area added to the world, by kind.
pub fn debug() -> bool {
    std::env::var("OPENHERO_AREA_SWITCH_DEBUG").is_ok_and(|v| v == "1")
}

/// Lists what the world holds beyond the baseline: resources by type, and
/// entities by the set of components they have (a few named for each).
pub fn report(world: &mut World, when: &str) {
    let Some(base) = world.remove_resource::<AreaBaseline>() else {
        return;
    };
    let mut resources: Vec<String> = world
        .iter_resources()
        .filter(|(info, _)| !base.resources.contains(&info.id()))
        .map(|(info, _)| short(&info.name().to_string()))
        .collect();
    resources.sort();
    let all: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    let mut added = 0;
    for e in all {
        if base.entities.contains(&e) {
            continue;
        }
        added += 1;
        let Ok(components) = world.inspect_entity(e) else {
            continue;
        };
        let mut names: Vec<String> = components
            .map(|c| short(&c.name().to_string()))
            .filter(|n| SIGNATURE.contains(&n.as_str()))
            .collect();
        names.sort();
        *kinds.entry(names.join("+")).or_default() += 1;
    }
    eprintln!(
        "area switch ({when}): {} entities in all, {added} past the baseline, {} new resource(s)",
        world.entities().len(),
        resources.len()
    );
    eprintln!("  resources: {}", resources.join(", "));
    for (kind, n) in kinds.iter().rev().take(40) {
        eprintln!("  {n:>6} {kind}");
    }
    world.insert_resource(base);
}

/// The components that say what an entity is, for [`report`].
const SIGNATURE: &[&str] = &[
    "Mesh3d",
    "PointLight",
    "SpotLight",
    "DirectionalLight",
    "AudioPlayer",
    "Node",
    "ChildOf",
    "Camera",
    "Observer",
    "Window",
    "GlobalTransform",
    "SkinnedMesh",
];

/// A type's name without its module path (`Mesh3d` for
/// `bevy_mesh::components::Mesh3d`), generics kept short too.
fn short(name: &str) -> String {
    let head = name.split('<').next().unwrap_or(name);
    head.rsplit("::").next().unwrap_or(head).to_string()
}

pub use openhero_state::AreaGeneration;

/// Takes away everything the current area made, leaving the world as it
/// was before the first area loaded (the camera, the HUD, the read game
/// data and the armory stay). Answers how many entities went.
pub fn unload_area(world: &mut World) -> usize {
    let Some(base) = world.remove_resource::<AreaBaseline>() else {
        return 0;
    };
    // The area's things in the scene: every entity with a place in it that
    // was not there before, at the top of its family (its children go with
    // it), and the sounds it started, which all have `PlaybackSettings`.
    // Interface nodes and windows stay.
    let roots: Vec<Entity> = world
        .query_filtered::<(Entity, Option<&ChildOf>), (
            Or<(With<GlobalTransform>, With<PlaybackSettings>)>,
            Without<Node>,
            Without<Window>,
            Without<MainCamera>,
        )>()
        .iter(world)
        .filter(|(e, parent)| {
            !base.entities.contains(e) && parent.is_none_or(|p| base.entities.contains(&p.parent()))
        })
        .map(|(e, _)| e)
        .collect();
    let gone = roots.len();
    for e in roots {
        if let Ok(entity) = world.get_entity_mut(e) {
            entity.despawn();
        }
    }
    // `FxInstance` controller entities have no `GlobalTransform`, so despawn
    // them and their owned children explicitly.
    let fx_entities: Vec<Entity> = world
        .query::<(Entity, &viewer_fx::fx::FxInstance)>()
        .iter(world)
        .filter(|(e, _)| !base.entities.contains(e))
        .flat_map(|(e, inst)| {
            std::iter::once(e).chain(
                inst.owned_entities()
                    .iter()
                    .copied()
                    .filter(|owned| !base.entities.contains(owned)),
            )
        })
        .collect();
    for e in fx_entities {
        if let Ok(entity) = world.get_entity_mut(e) {
            entity.despawn();
        }
    }
    // An effect that still waits for its pictures has neither. It must not start
    // in the next area.
    let waiting: Vec<Entity> = world
        .query_filtered::<Entity, With<viewer_bodies::fx::PendingFxSpawn>>()
        .iter(world)
        .filter(|e| !base.entities.contains(e))
        .collect();
    for e in waiting {
        if let Ok(entity) = world.get_entity_mut(e) {
            entity.despawn();
        }
    }
    // What the area's start-up and build kept as resources.
    macro_rules! drop_all {
        ($($t:ty),* $(,)?) => { $( world.remove_resource::<$t>(); )* };
    }
    drop_all!(
        viewer::AreaPlay,
        viewer::AreaMaterials,
        viewer::AreaPropSpawners,
        viewer_lighting::AreaLighting,
        viewer_lighting::RoomTransition,
        viewer_bodies::AnimationSet,
        viewer_bodies::SpeakerAliases,
        viewer_bodies::TestBodyBuilder,
        viewer_bodies::TestPlayers,
        openhero_state::ParsedAreaCache,
        crate::area_prefetch::SpawnerWalk,
        crate::area_prefetch::SpawnerWalkBuild,
        crate::area_prefetch::LookPrefetch,
        crate::area_prefetch::LookPrefetchBuild,
        crate::area_prefetch::AreaGeometryBuild,
        crate::area_prefetch::WorkersAhead,
        openhero_state::CharacterUpscalePairs,
        crate::area_stream::PropChunks,
        crate::occluder_walls::OccluderWalls,
        crate::area_stream::RoomPvs,
        crate::area_stream::AreaNpcPatrols,
        crate::area_stream::move_points::AreaMovePoints,
        crate::area_stream::sky_light::SkyRamps,
        crate::area_stream::PendingAreaNpcs,
        crate::pop::SimPopArea,
        openhero_state::PendingAreaEnemies,
        crate::area_stream::PendingAreaBuild,
        crate::area_stream::RevealArea,
        crate::area_stream::AreaPeople,
        crate::area_stream::AreaGround,
        crate::area_stream::AreaChoice,
        crate::grass::GrassField,
    );
    world.insert_resource(viewer::Walk::default());
    world.insert_resource(viewer_lighting::FloorRooms::default());
    world.insert_resource(crate::uploads::StagedUploads::default());
    if let Some(mut ms) = world.remove_resource::<crate::uploads::MipStreamState>() {
        if let Some(mut tracker) = world.get_resource_mut::<crate::uploads::TextureVramTracker>() {
            ms.clear(&mut tracker);
        }
        world.insert_resource(ms);
    }
    world.insert_resource(crate::pop::SimPopArea::default());
    world.insert_resource(crate::area_stream::PendingPropMaterials::default());
    world.insert_resource(crate::area_stream::view_ahead::ViewsAhead::default());
    world.insert_resource(viewer_fx::fx::FxBillboardBatchPool::default());
    // Resources every run keeps that the area filled: emptied, not taken.
    world.insert_resource(viewer::AreaStages(Vec::new()));
    // What the area added to the main camera (its fog, sky, depth of
    // field) goes too; the camera itself stays. The components the Graphics
    // settings put on the camera stay as well, because they belong to the
    // settings, not to the area. Taking DLSS's motion vector prepass away
    // here crashed the renderer on the next frame.
    let settings_owned = (openhero_state::hooks().settings_camera_components)(world);
    if let Some(camera) = main_camera(world) {
        let added: Vec<ComponentId> = world
            .inspect_entity(camera)
            .map(|i| {
                i.map(|c| c.id())
                    .filter(|id| !base.camera.contains(id) && !settings_owned.contains(id))
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(mut entity) = world.get_entity_mut(camera) {
            for id in added {
                entity.remove_by_id(id);
            }
        }
    }
    // The music the area chose.
    if let Some(mut music) = world.get_resource_mut::<viewer_music::MusicPlayer>() {
        music.active = None;
        music.zone_tracks.clear();
        music.zone_label = None;
        music.resume_zone = false;
        music.pending_cue = None;
        // A cue still being read belongs to the area too.
        music.drop_waiting_cue();
        music.in_cutscene_cue = false;
        music.encounter.forget();
    }
    // The game's own record of the area: everyone in it but the player,
    // its conversation and its foes.
    if let Some(mut game) = world.get_resource_mut::<viewer::Game>() {
        let player = sim::demo::PLAYER;
        game.world.units.retain(|u| u.id == player);
        game.world.set_cover_points(Vec::new());
        game.queued.clear();
        game.tactical.reset();
        // A conversation that is still open has moved the player on, so it is
        // over and what it did stays. One the player leaves is closed before
        // the area goes.
        if game.talk.is_some() {
            game.close_talk(false);
        }
        game.respawn.clear();
        game.defeat = None;
        game.npcs.clear();
        game.foe_names.clear();
        game.companion_records.clear();
        game.foe_records.clear();
        game.foe_respawns.clear();
        game.foe_spawners.clear();
        game.npc_attitudes.clear();
        game.phased_units.clear();
        game.destroyed_objects.clear();
        game.destroyed_spots.clear();
        game.foe_died_at.clear();
        game.foe_levels.clear();
        game.foe_toughness.clear();
        game.picked_npc = None;
    }
    if let Some(mut phase_state) = world.get_resource_mut::<openhero_state::phases::PhaseState>() {
        phase_state.clear_area("");
    }
    if let Some(mut phased_placeables) =
        world.get_resource_mut::<openhero_state::phases::PhasedPlaceables>()
    {
        phased_placeables.clear();
    }
    crate::hydra_runner::clear_area_state();
    crate::hydra_runner::scenes::forget_area(world);
    world.insert_resource(base);
    gone
}

/// Takes the current area away before another loads, and says so.
fn leave_area(world: &mut World, next: &str) {
    let before = world.entities().len();
    let gone = unload_area(world);
    world.get_resource_or_insert_with(AreaGeneration::default).0 += 1;
    eprintln!(
        "area switch: {gone} of the old area's entities taken away ({before} -> {} in all), loading {next}",
        world.entities().len(),
    );
    if debug() {
        report(world, "after unload");
    }
}

/// Leaves the current area for the start of `class`'s story, which is read
/// behind the loading screen and then loaded, as a run started with
/// `OPENHERO_STORY` does.
pub fn switch_to_story(world: &mut World, class: String) {
    leave_area(world, &format!("the {class} story"));
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let mut commands = Commands::new(&mut queue, world);
    (openhero_state::hooks().begin_story)(&mut commands, class);
    queue.apply(world);
}

/// The run setting that keeps the player's own class while they are in the test
/// scene on the bounty hunter's ship.
const OWN_CLASS: &str = "OPENHERO_OWN_CLASS";

/// Makes the player a bounty hunter for the test scene on the bounty hunter's
/// ship. They have their own class again in the next area.
pub fn lend_bounty_hunter() {
    const LENT: &str = "bounty_hunter";
    if let Ok(own) = viewer::run_env::var("OPENHERO_CLASS")
        && own != LENT
    {
        viewer::run_env::set(OWN_CLASS, own);
    }
    viewer::run_env::set("OPENHERO_CLASS", LENT);
}

/// Sets the class of a character who is chosen or made now. It also forgets the
/// class that [`lend_bounty_hunter`] kept, because that one belongs to the
/// character who was played before.
pub fn choose_class(class: impl AsRef<str>) {
    viewer::run_env::remove(OWN_CLASS);
    viewer::run_env::set("OPENHERO_CLASS", class.as_ref());
}

/// Gives the player their own class back when they leave the test scene. The
/// story rooms, the people with missions and the loot all go by the class.
fn give_back_class(next_area: &str) {
    if next_area == crate::area_stream::BOUNTY_HUNTER_SHIP {
        return;
    }
    if let Ok(own) = viewer::run_env::var(OWN_CLASS) {
        viewer::run_env::remove(OWN_CLASS);
        info!("the player is a {own} again after the test scene");
        viewer::run_env::set("OPENHERO_CLASS", own);
    }
}

/// Leaves the current area for `choice`: takes the old one away, then loads
/// the new one through the loading screen, as the first area loaded.
pub fn switch_area(
    world: &mut World,
    choice: crate::area_stream::AreaChoice,
    name: Option<String>,
) {
    give_back_class(&choice.id);
    leave_area(world, &choice.id);
    let drawn = world.resource::<viewer::drawn::DrawnFrames>().count();
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let mut commands = Commands::new(&mut queue, world);
    crate::area_stream::begin_load_at(&mut commands, drawn, choice, name.as_deref());
    queue.apply(world);
}

/// `OPENHERO_AREA_CYCLE=<area>,<area>,...;<seconds>`: a test that changes
/// area that often, round the list, once each has finished loading, and
/// logs the world's size after each, to see that changing areas leaves
/// nothing behind. `OPENHERO_AREA_CYCLE_TIMES=<n>` stops after n changes
/// and quits.
pub fn cycle_for_testing(
    mut commands: Commands,
    time: Res<Time>,
    loading: (
        Option<Res<crate::area_stream::AreaLoad>>,
        Option<Res<crate::area_stream::PendingAreaBuild>>,
        Option<Res<crate::area_stream::RevealArea>>,
    ),
    area: Option<Res<viewer::AreaPlay>>,
    mut exit: MessageWriter<AppExit>,
    mut state: Local<(f32, usize)>,
) {
    static SPEC: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(spec) = SPEC
        .get_or_init(|| std::env::var("OPENHERO_AREA_CYCLE").ok())
        .as_deref()
    else {
        return;
    };
    if loading.0.is_some() || loading.1.is_some() || loading.2.is_some() || area.is_none() {
        state.0 = time.elapsed_secs();
        return;
    }
    let (list, every) = spec.split_once(';').unwrap_or((spec, "8"));
    let areas: Vec<String> = list
        .split(',')
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .collect();
    let every: f32 = every.trim().parse().unwrap_or(8.0);
    if areas.is_empty() || time.elapsed_secs() - state.0 < every {
        return;
    }
    static TIMES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let times = *TIMES.get_or_init(|| {
        std::env::var("OPENHERO_AREA_CYCLE_TIMES")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(usize::MAX)
    });
    if state.1 >= times {
        eprintln!("area cycle: {} changes done", state.1);
        exit.write(AppExit::Success);
        return;
    }
    let next = areas[state.1 % areas.len()].clone();
    state.1 += 1;
    state.0 = time.elapsed_secs();
    let n = state.1;
    eprintln!("area cycle: change {n} to {next}");
    commands.queue(move |world: &mut World| {
        switch_area(
            world,
            crate::area_stream::AreaChoice {
                id: next,
                spawn: None,
            },
            None,
        );
    });
}
