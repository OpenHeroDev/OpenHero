//! Effects that a scene turns on and off in the area around it.
//!
//! Some placeables have pieces that are effects: the fire and steam in a
//! damaged hallway, or the noise of a battle outside the ship. A cutscene
//! shows and hides such a piece by the placeable's record and the piece's
//! number. The change lasts past the end of the scene, until another scene
//! changes it back or the player leaves the area. A scene the player leaves
//! part way is undone, as the rest of what it changed is.
//!
//! An effect only runs while the camera is near it. The engine runs a limited
//! number of effects at once, and a sound that starts out of earshot is never
//! heard, so one that starts far away would stay silent for good.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Weak};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future};
use swtor_combat_data::fx::ResolvedFx;
use swtor_world::areas::ParsedArea;
use swtor_world::catalog::{InstallSource, PrototypeCatalog};
use swtor_world::lighting::PlacedEffect;
use viewer::*;

/// How near the camera has to come to a drawn effect before it starts, in
/// metres. The effects of phase doors use the same distance.
const START_M: f32 = 50.0;
/// An effect that is only a sound starts at this share of the distance at
/// which it can be heard.
const EARSHOT_SHARE: f32 = 0.8;
/// An effect stops at this many times its starting distance, so it does not
/// flicker while the camera moves along the edge.
const STOP_FACTOR: f32 = 1.2;

/// A piece of a placeable: its `plc.` record and its number, from 1.
type Piece = (String, usize);

/// The pieces that scenes have shown.
#[derive(Default)]
struct Shown {
    on: BTreeSet<Piece>,
    /// The last scene that changed something, by its number, and what was
    /// shown before it.
    before: Option<(u64, BTreeSet<Piece>)>,
}

impl Shown {
    fn set(&mut self, scene: Option<u64>, piece: Piece, shown: bool) {
        if let Some(scene) = scene
            && self.before.as_ref().is_none_or(|(id, _)| *id != scene)
        {
            self.before = Some((scene, self.on.clone()));
        }
        if shown {
            self.on.insert(piece);
        } else {
            self.on.remove(&piece);
        }
    }

    /// Takes back what `scene` changed.
    fn undo(&mut self, scene: u64) {
        if let Some((_, before)) = self.before.take_if(|(id, _)| *id == scene) {
            self.on = before;
        }
    }
}

/// One place of the area where a piece's effect stands.
struct Place {
    at: PlacedEffect,
    spec: ResolvedFx,
    /// How near the camera has to be for the effect to start, in metres.
    start_m: f32,
}

impl Place {
    fn new(at: PlacedEffect, spec: ResolvedFx) -> Self {
        let start_m = start_distance(&spec);
        Self { at, spec, start_m }
    }

    fn distance(&self, camera: Vec3) -> f32 {
        camera.distance(Vec3::from(self.at.position))
    }
}

/// The places of one piece, which are read in the background.
enum Places {
    Reading(Task<Vec<Place>>),
    Read(Vec<Place>),
}

/// An effect that runs now.
struct Running {
    /// Stands where the effect is, with its turn and scale.
    marker: Entity,
    instance: Entity,
}

/// The effects that scenes have turned on in the current area.
#[derive(Resource, Default)]
pub struct PieceEffects {
    /// The area that all of this belongs to.
    area: Weak<ParsedArea>,
    shown: Shown,
    places: HashMap<Piece, Places>,
    /// By the piece and which of its places it is.
    running: HashMap<(Piece, usize), Running>,
    /// Effects that have played to their own end. They do not start again
    /// until a scene hides and shows their piece again.
    played: HashSet<(Piece, usize)>,
    /// Stopped effects that still fade. The marker holds their parts, so it
    /// stays until the effect is gone.
    fading: Vec<Running>,
}

impl PieceEffects {
    /// Notes that `scene` shows or hides a piece. Showing a piece that is
    /// already shown changes nothing.
    pub(crate) fn set(&mut self, scene: Option<u64>, record: String, piece: usize, shown: bool) {
        self.shown.set(scene, (record, piece), shown);
    }

    /// Stops and forgets everything.
    fn clear(&mut self, commands: &mut Commands) {
        for (_, running) in self.running.drain() {
            stop(commands, running.instance);
            self.fading.push(running);
        }
        for running in self.fading.drain(..) {
            despawn(commands, running.marker);
        }
        self.shown = Shown::default();
        self.places.clear();
        self.played.clear();
    }

    /// Stops the effects that are hidden or far away, and starts the shown
    /// ones near the camera whose places are read.
    fn step(&mut self, commands: &mut Commands, alive: impl Fn(Entity) -> bool, camera: Vec3) {
        self.fading.retain(|running| {
            let fades = alive(running.instance);
            if !fades {
                despawn(commands, running.marker);
            }
            fades
        });

        let Self {
            shown,
            places,
            running,
            played,
            fading,
            ..
        } = self;
        for ((piece, index), now) in std::mem::take(running) {
            let place = match places.get(&piece) {
                Some(Places::Read(all)) => all.get(index),
                _ => None,
            };
            let on = shown.on.contains(&piece);
            if !alive(now.instance) {
                despawn(commands, now.marker);
                played.insert((piece, index));
            } else if on && place.is_some_and(|p| p.distance(camera) <= p.start_m * STOP_FACTOR) {
                running.insert((piece, index), now);
            } else {
                stop(commands, now.instance);
                fading.push(now);
                // One that ends by itself plays once and not at every return.
                if place.is_some_and(|p| p.spec.master_timeout > 0.0) {
                    played.insert((piece, index));
                }
            }
        }
        played.retain(|(piece, _)| shown.on.contains(piece));

        let mut near: Vec<(f32, &Piece, usize, &Place)> = shown
            .on
            .iter()
            .filter_map(|piece| match places.get(piece) {
                Some(Places::Read(all)) => Some((piece, all)),
                _ => None,
            })
            .flat_map(|(piece, all)| {
                all.iter()
                    .enumerate()
                    .map(move |(index, place)| (place.distance(camera), piece, index, place))
            })
            .filter(|(distance, _, _, place)| *distance <= place.start_m)
            .collect();
        // The nearest come first, in case the engine has no room for all.
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, piece, index, place) in near {
            let key = (piece.clone(), index);
            if running.contains_key(&key) || played.contains(&key) {
                continue;
            }
            println!(
                "scene effect: {} at [{:.1}, {:.1}, {:.1}]",
                place.at.spec, place.at.position[0], place.at.position[1], place.at.position[2]
            );
            let marker = commands
                .spawn((
                    Transform::from_translation(Vec3::from(place.at.position))
                        .with_rotation(viewer::model::placement_rotation(place.at.rotation))
                        .with_scale(Vec3::from(place.at.scale)),
                    Visibility::default(),
                ))
                .id();
            let id = viewer_bodies::fx::actor_fx_id(commands, marker, None);
            let instance = viewer_bodies::fx::spawn_room_fx(commands, place.spec.clone(), id);
            running.insert(key, Running { marker, instance });
        }
    }
}

/// Stops an effect, which then fades by its own rules. Leaving the area may
/// have taken it already.
fn stop(commands: &mut Commands, instance: Entity) {
    if commands.get_entity(instance).is_ok() {
        viewer_bodies::fx::stop_world_fx(commands, instance);
    }
}

fn despawn(commands: &mut Commands, entity: Entity) {
    if let Ok(mut entity) = commands.get_entity(entity) {
        entity.try_despawn();
    }
}

/// How near the camera has to be for an effect to start, in metres.
fn start_distance(spec: &ResolvedFx) -> f32 {
    let drawn = !(spec.emitters.is_empty()
        && spec.models.is_empty()
        && spec.lights.is_empty()
        && spec.projectors.is_empty()
        && spec.lightning.is_empty());
    if drawn {
        return START_M;
    }
    spec.sounds
        .iter()
        .filter(|sound| sound.is_3d)
        .map(|sound| sound.cutoff_distance.max(0.0))
        .filter(|cutoff| *cutoff > 0.1)
        .map(|cutoff| cutoff * EARSHOT_SHARE)
        .fold(START_M, f32::min)
}

/// Reads where a piece's effect stands in the area, and the effect itself.
fn read_places(
    area: &ParsedArea,
    catalog: &PrototypeCatalog,
    install: &tor_vfs::Install,
    (record, piece): &Piece,
) -> Vec<Place> {
    let source = InstallSource { catalog, install };
    swtor_story::placeables::piece_effects_from(area, &source, record, *piece)
        .into_iter()
        .filter_map(|at| {
            let spec = swtor_combat_data::fx::resolve(install, &at.spec, false);
            if spec.is_none() {
                println!("scene effect: {} of {record} did not resolve", at.spec);
            }
            Some(Place::new(at, spec?))
        })
        .collect()
}

/// Forgets the effects of an area the player has left. This runs before the
/// scene, so what a scene shows always belongs to the area it plays in.
pub(crate) fn follow_area(
    mut commands: Commands,
    mut effects: ResMut<PieceEffects>,
    parsed: Option<Res<openhero_state::ParsedAreaCache>>,
) {
    let area = parsed.map_or_else(Weak::new, |parsed| Arc::downgrade(&parsed.0));
    if !Weak::ptr_eq(&area, &effects.area) {
        effects.clear(&mut commands);
        effects.area = area;
    }
}

/// Runs the effects that scenes have turned on.
pub(crate) fn run(
    mut commands: Commands,
    game: Res<Game>,
    mut effects: ResMut<PieceEffects>,
    materials: Option<Res<AreaMaterials>>,
    catalog: Option<Res<SharedCatalog>>,
    cameras: Query<&GlobalTransform, With<MainCamera>>,
    alive: Query<()>,
) {
    let effects = &mut *effects;
    if let Some(left) = game.scene.cancelled() {
        effects.shown.undo(left.from);
    }
    if let (Some(area), Some(materials), Some(catalog)) =
        (effects.area.upgrade(), materials, catalog)
    {
        for piece in &effects.shown.on {
            if effects.places.contains_key(piece) {
                continue;
            }
            let (area, piece_read) = (Arc::clone(&area), piece.clone());
            let install = Arc::clone(&materials.install);
            let catalog = Arc::clone(&catalog.0);
            let task = AsyncComputeTaskPool::get()
                .spawn(async move { read_places(&area, &catalog, &install, &piece_read) });
            effects.places.insert(piece.clone(), Places::Reading(task));
        }
    }
    for places in effects.places.values_mut() {
        if let Places::Reading(task) = places
            && let Some(read) = block_on(future::poll_once(task))
        {
            *places = Places::Read(read);
        }
    }
    if let Some(camera) = cameras.iter().next() {
        effects.step(&mut commands, |e| alive.contains(e), camera.translation());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::world::CommandQueue;
    use viewer_bodies::fx::FxStopNow;

    fn piece(number: usize) -> Piece {
        ("plc.hall".into(), number)
    }

    /// An effect at `x` that ends by itself after `timeout` seconds, unless
    /// that is 0.
    fn place(x: f32, timeout: f32) -> Place {
        let at = PlacedEffect {
            spec: "smoke.fxspec".into(),
            position: [x, 0.0, 0.0],
            rotation: [0.0; 3],
            scale: [2.0; 3],
        };
        let spec = ResolvedFx {
            master_name: "smoke".into(),
            master_timeout: timeout,
            ..Default::default()
        };
        Place::new(at, spec)
    }

    fn step(world: &mut World, effects: &mut PieceEffects, camera: f32) {
        let mut queue = CommandQueue::default();
        let there: &World = world;
        effects.step(
            &mut Commands::new(&mut queue, there),
            |e| there.get_entity(e).is_ok(),
            Vec3::new(camera, 0.0, 0.0),
        );
        queue.apply(world);
    }

    /// Piece 1 is shown and stands in two places, 100 m apart.
    fn two_places(timeout: f32) -> PieceEffects {
        let mut effects = PieceEffects::default();
        let all = vec![place(0.0, timeout), place(100.0, timeout)];
        effects.places.insert(piece(1), Places::Read(all));
        effects.set(None, "plc.hall".into(), 1, true);
        effects
    }

    #[test]
    fn an_effect_runs_once_while_the_camera_is_near_and_fades_when_it_leaves() {
        let mut world = World::new();
        let mut effects = two_places(0.0);
        step(&mut world, &mut effects, 0.0);
        assert_eq!(effects.running.len(), 1);
        let first = effects.running[&(piece(1), 0)].instance;
        let marker = effects.running[&(piece(1), 0)].marker;
        assert_eq!(
            world.get::<Transform>(marker).unwrap().scale,
            Vec3::splat(2.0)
        );

        // Showing it again, or moving a little too far, changes nothing.
        effects.set(None, "plc.hall".into(), 1, true);
        step(&mut world, &mut effects, -55.0);
        assert_eq!(effects.running[&(piece(1), 0)].instance, first);

        // Far away it stops. Its marker stays until the effect is gone.
        step(&mut world, &mut effects, -61.0);
        assert!(effects.running.is_empty());
        assert!(world.get::<FxStopNow>(first).is_some());
        assert!(world.get_entity(marker).is_ok());
        world.despawn(first);
        step(&mut world, &mut effects, -61.0);
        assert!(world.get_entity(marker).is_err());
        assert!(effects.fading.is_empty());

        // It starts again when the camera comes back.
        step(&mut world, &mut effects, 0.0);
        assert_eq!(effects.running.len(), 1);
    }

    #[test]
    fn an_effect_that_has_ended_stays_ended_until_it_is_shown_anew() {
        let mut world = World::new();
        let mut effects = two_places(4.0);
        step(&mut world, &mut effects, 0.0);
        let first = effects.running[&(piece(1), 0)].instance;
        world.despawn(first);
        step(&mut world, &mut effects, 0.0);
        step(&mut world, &mut effects, 0.0);
        assert!(effects.running.is_empty());

        effects.set(None, "plc.hall".into(), 1, false);
        step(&mut world, &mut effects, 0.0);
        effects.set(None, "plc.hall".into(), 1, true);
        step(&mut world, &mut effects, 0.0);
        assert_eq!(effects.running.len(), 1);
    }

    #[test]
    fn hiding_a_piece_and_leaving_the_area_stop_its_effects() {
        let mut world = World::new();
        let mut effects = two_places(0.0);
        step(&mut world, &mut effects, 50.0);
        assert_eq!(effects.running.len(), 2);
        let instances: Vec<Entity> = effects.running.values().map(|r| r.instance).collect();
        effects.set(None, "plc.hall".into(), 1, false);
        step(&mut world, &mut effects, 50.0);
        assert!(effects.running.is_empty());
        for instance in instances {
            assert!(world.get::<FxStopNow>(instance).is_some());
        }

        let mut effects = two_places(0.0);
        step(&mut world, &mut effects, 0.0);
        let mut queue = CommandQueue::default();
        effects.clear(&mut Commands::new(&mut queue, &world));
        queue.apply(&mut world);
        step(&mut world, &mut effects, 0.0);
        assert!(effects.running.is_empty() && effects.shown.on.is_empty());
    }

    #[test]
    fn a_scene_left_part_way_takes_back_only_its_own_changes() {
        let mut shown = Shown::default();
        shown.set(Some(1), piece(1), true);
        shown.set(Some(2), piece(1), false);
        shown.set(Some(2), piece(2), true);
        // The first scene is over, so nothing takes it back any more.
        shown.undo(1);
        assert_eq!(shown.on, BTreeSet::from([piece(2)]));
        shown.undo(2);
        assert_eq!(shown.on, BTreeSet::from([piece(1)]));
        shown.set(Some(3), piece(3), true);
        shown.undo(2);
        assert_eq!(shown.on, BTreeSet::from([piece(1), piece(3)]));
    }

    /// The effects of the first Esseles scene, as the game's own files give
    /// them. Every one has a sound that loops and that its stop ends.
    #[test]
    fn live_esseles_effects_resolve_with_sounds_that_stop() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            eprintln!("skipped: no game install");
            return;
        };
        let catalog = PrototypeCatalog::new(&install);
        let area = ParsedArea::read(&install, "4611686033507370314").expect("the Esseles");
        let hall = "plc.location.flashpoint.republic.act_one.capital.event.rep_lounge.\
                    vfx_damaged_hallway";
        let battle = "plc.location.flashpoint.generic.sfx.republic.ship_background_battle_off";
        for (record, number, emitters, timeout, start_m) in [
            (hall, 1, true, 4.0, START_M),
            (hall, 5, true, 0.0, START_M),
            (hall, 6, true, 0.0, START_M),
            // Heard from 60 m, and nothing to see.
            (battle, 1, false, 0.0, 48.0),
        ] {
            let places = read_places(&area, &catalog, &install, &(record.into(), number));
            assert_eq!(places.len(), 1, "{record} {number}");
            let place = &places[0];
            assert_eq!(!place.spec.emitters.is_empty(), emitters, "{record}");
            assert_eq!(place.spec.master_timeout, timeout, "{record} {number}");
            assert!((place.start_m - start_m).abs() < 1e-3, "{}", place.start_m);
            assert!(!place.spec.master_name.is_empty());
            let [sound] = &place.spec.sounds[..] else {
                panic!("{record} {number}: {:?}", place.spec.sounds);
            };
            assert!(sound.is_3d && sound.cutoff_distance > place.start_m);
            assert!(sound.audio_start_event.to_lowercase().starts_with("play_"));
            assert!(sound.audio_stop_event.to_lowercase().starts_with("stop_"));
        }
    }
}
