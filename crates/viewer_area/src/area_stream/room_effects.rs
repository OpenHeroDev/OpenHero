//! The effects that stand in an area: small fires, steam, sparks, dust,
//! holograms and waterfalls that its rooms place, and the pieces of its
//! placeables that are effects, such as the light of a door, a force field or
//! the music of a speaker.
//!
//! An effect runs only while the camera is within the distance the effect
//! itself gives. It also needs a room that can be seen from the camera's room,
//! because particles are drawn even behind a wall. Effects of short life start
//! again after the time their settings give. The nearest effects win when too
//! many are in reach.
//!
//! The effects of a sky, of character select and of phase doors are started
//! elsewhere and are left out here. `docs/VFX-AND-PARTICLES-RUNTIME-SPEC.md`
//! describes the settings.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Weak};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future};
use openhero_state::phases::{DoorLock, PhaseState, PhasedPlaceableEntry, PhasedPlaceables};
use play::AbilityId;
use play::interact::{Interactable, InteractableKind};
use swtor_combat_data::fx::{FxTrigger, NodeRef, ResolvedFx};
use swtor_story::placeables::rules::object_state;
use swtor_story::placeables::{PieceEffect, PlaceableMeta};
use swtor_world::areas::ParsedArea;
use swtor_world::catalog::{InstallSource, PrototypeCatalog};
use swtor_world::lighting::{EFFECT_REACH_M, EffectRules, PlacedEffect, RoomPortal};
use viewer_talk::piece_effects::PieceEffects;

use super::open_rooms::{OpenRooms, RoomLook};
use super::{RoomPvs, placeable_spot};

/// Seconds between two looks at which effects are in reach, as in the game.
const LOOK_S: f64 = 0.25;
/// How near the camera has to be for a placeable's effect that states no
/// distance, in metres. The game uses [`EFFECT_REACH_M`]. OpenHero draws less
/// far to save time, because most of these are small lights and sparks.
const PIECE_REACH_M: f32 = 100.0;
/// A running effect stops this much past the distance where it starts, so it
/// does not flicker while the camera moves along the edge.
const STOP_FACTOR: f32 = 1.1;
/// A sound starts at this share of the distance where it falls silent. One
/// that starts out of earshot is never heard, also when the camera comes near.
const EARSHOT_SHARE: f32 = 0.8;
/// The most places whose effect is drawn at once.
const MOST_DRAWN: usize = 64;
/// The most places that sound at once. All sounds of the game share 48 voices.
const MOST_HEARD: usize = 10;
/// The most starts of one place that play at the same time.
const MOST_AT_ONCE: usize = 4;
/// The most effects that start in one frame.
const STARTS_PER_FRAME: usize = 2;
/// How long an effect keeps running after its room went out of sight, in
/// seconds. Stepping through a doorway and back does not restart it.
const SIGHT_GRACE_S: f64 = 3.0;
/// How many doorways away a room can still be seen.
const DOORWAYS_IN_SIGHT: usize = 2;
/// A running effect counts as this much nearer than it is when the nearest
/// are chosen, so two effects at about the same distance do not take turns.
const RUNNING_SHARE: f32 = 0.8;
/// An effect of short life does not start behind the camera, unless it is
/// nearer than this, in metres.
const BEHIND_M: f32 = 10.0;
/// The effects of phase doors, which `area_triggers::phase_walls` starts.
const PHASE_DOOR: &str = "env_all_phasing_door_";

/// The effect of one file, ready to start.
#[derive(Clone)]
struct Loaded {
    /// What is drawn, without the sounds.
    drawn: Option<Arc<ResolvedFx>>,
    /// The whole effect. Only set for one of short life that also has sounds,
    /// which then starts with its sounds when it is within earshot.
    whole: Option<Arc<ResolvedFx>>,
    /// The sounds alone, for an effect that runs on. They start when the
    /// camera is within earshot, which can be long after the rest started.
    heard: Option<Arc<ResolvedFx>>,
    /// How far the sounds carry, in metres.
    earshot_m: f32,
    /// Whether the effect ends by itself.
    ends: bool,
}

/// Splits an effect into what is drawn and what is heard. The lights of an
/// effect that a room places are left out, because the area's lamps already
/// include them.
fn prepare(mut spec: ResolvedFx, own_lights: bool, mute: bool) -> Loaded {
    if !own_lights {
        spec.lights.clear();
    }
    if mute {
        spec.sounds.clear();
    }
    let draws = !(spec.emitters.is_empty()
        && spec.models.is_empty()
        && spec.lights.is_empty()
        && spec.projectors.is_empty()
        && spec.lightning.is_empty());
    let ends = spec.master_timeout > 0.0;
    let earshot_m = spec
        .sounds
        .iter()
        .map(|sound| {
            [sound.cutoff_distance, sound.max_distance]
                .into_iter()
                .find(|m| *m > 0.1)
                .filter(|_| sound.is_3d)
                .unwrap_or(60.0)
        })
        .fold(0.0, f32::max);
    let mut out = Loaded {
        drawn: None,
        whole: None,
        heard: None,
        earshot_m,
        ends,
    };
    if spec.sounds.is_empty() {
        out.drawn = draws.then(|| Arc::new(spec));
        return out;
    }
    if !draws {
        out.heard = Some(Arc::new(spec));
        return out;
    }
    if ends || !sounds_stand_alone(&spec) {
        out.whole = Some(Arc::new(spec.clone()));
    } else {
        let mut heard = spec.clone();
        heard.emitters.clear();
        heard.models.clear();
        heard.projectors.clear();
        heard.lights.clear();
        heard.lightning.clear();
        heard.transformers.clear();
        heard.arcs.clear();
        heard.attachers.clear();
        heard.model_faders.clear();
        out.heard = Some(Arc::new(heard));
    }
    spec.sounds.clear();
    out.drawn = Some(Arc::new(spec));
    out
}

/// Whether the sounds start with the effect and wait on nothing that is drawn.
fn sounds_stand_alone(spec: &ResolvedFx) -> bool {
    let kept = |name: &str| {
        let name = name.trim();
        name.is_empty()
            || name.eq_ignore_ascii_case(&spec.master_name)
            || spec
                .groups
                .iter()
                .map(|group| &group.name)
                .chain(spec.dummies.iter().map(|dummy| &dummy.name))
                .any(|known| known.eq_ignore_ascii_case(name))
    };
    spec.sounds.iter().all(|sound| {
        sound.when_to_start == FxTrigger::OnFxStart
            && kept(&sound.start_fx_name)
            && kept(&sound.stop_fx_name)
            && [&sound.place.attach, &sound.place.start]
                .into_iter()
                .all(|at| match at {
                    NodeRef::Node(name) => kept(name),
                    _ => true,
                })
    })
}

/// An effect file, with whether its own lights and its sounds are used.
type FileKey = (String, bool, bool);

enum File {
    Unread,
    Reading(Task<Option<Loaded>>),
    /// `None` when the file could not be read.
    Read(Option<Loaded>),
}

/// The part of a place that belongs to a placeable.
struct Piece {
    record: String,
    /// The record in lower case, as scenes' changes are kept.
    key: String,
    number: usize,
    name: String,
    spawner_position: [f32; 3],
    spawned_by: Vec<String>,
    /// Whether the piece shows in the state the placeable starts in.
    shows_at_first: bool,
    /// An entity without a look, listed among the placeable's pieces. Phasing
    /// shows and hides it as it does the placeable's models.
    marker: Option<(Entity, usize)>,
}

/// One running effect.
struct Running {
    /// Stands where the effect is, with its turn and scale. It holds the
    /// effect's parts, so it stays until the effect is gone.
    marker: Entity,
    instance: Entity,
}

/// What one place has running, for its looks or for its sounds.
#[derive(Default)]
struct Runs {
    live: Vec<Running>,
    /// Whether it started since the camera came near.
    started: bool,
    /// When it may start again.
    next_s: f64,
}

impl Runs {
    fn is_on(&self) -> bool {
        self.started
    }

    /// Whether a start is due at `now`. An effect that runs on starts once.
    fn due(&self, rules: &EffectRules, ends: bool, now: f64) -> bool {
        if !self.started {
            return true;
        }
        rules.again_s > 0.0
            && now >= self.next_s
            && self.live.len() < MOST_AT_ONCE
            && (ends || self.live.is_empty())
    }

    /// Stops everything. Each effect then fades by its own rules.
    fn stop(&mut self, commands: &mut Commands, fading: &mut Vec<Running>) {
        for run in self.live.drain(..) {
            stop(commands, run.instance);
            fading.push(run);
        }
        self.started = false;
        self.next_s = 0.0;
    }

    /// Forgets the effects that are over.
    fn tidy(&mut self, commands: &mut Commands, alive: &impl Fn(Entity) -> bool) {
        tidy(&mut self.live, commands, alive);
    }
}

fn tidy(runs: &mut Vec<Running>, commands: &mut Commands, alive: &impl Fn(Entity) -> bool) {
    runs.retain(|run| {
        let plays = alive(run.instance);
        if !plays {
            despawn(commands, run.marker);
        }
        plays
    });
}

/// One place of the area where an effect stands.
struct Place {
    /// The room in lower case.
    room: String,
    at: PlacedEffect,
    rules: EffectRules,
    reach_m: f32,
    file: usize,
    /// `None` for an effect that the room itself places.
    piece: Option<Piece>,
    drawn: Runs,
    heard: Runs,
    /// When its room was last in sight.
    seen_s: f64,
}

/// What the background read of an area gives.
struct Found {
    places: Vec<Place>,
    files: Vec<(FileKey, File)>,
    metas: HashMap<String, PlaceableMeta>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Drawn,
    Heard,
}

/// The effects of the current area.
#[derive(Resource, Default)]
pub struct RoomEffects {
    /// The area that all of this belongs to.
    area: Weak<ParsedArea>,
    reading: Option<Task<Found>>,
    /// Whether the area's effects are read.
    read: bool,
    places: Vec<Place>,
    files: Vec<(FileKey, File)>,
    metas: HashMap<String, PlaceableMeta>,
    /// Stopped effects that still fade.
    fading: Vec<Running>,
    /// What starts next, the nearest first.
    queue: VecDeque<(usize, Part)>,
    /// The rooms that count as open ground, and every room a room can be
    /// matched with.
    rooms: Option<(OpenRooms, HashSet<String>)>,
    next_look_s: f64,
    chance: u32,
}

/// Where the camera is at one look.
struct Look<'a> {
    at: Vec3,
    forward: Vec3,
    now: f64,
    /// Whether a room can be seen from here.
    sees: &'a dyn Fn(&str) -> bool,
}

impl RoomEffects {
    /// Stops everything that runs.
    fn stop_all(&mut self, commands: &mut Commands) {
        for place in &mut self.places {
            place.drawn.stop(commands, &mut self.fading);
            place.heard.stop(commands, &mut self.fading);
        }
        self.queue.clear();
    }

    /// Stops and forgets everything, for an area that is gone.
    fn clear(&mut self, commands: &mut Commands) {
        self.stop_all(commands);
        for run in self.fading.drain(..) {
            despawn(commands, run.marker);
        }
        for (marker, _) in self
            .places
            .drain(..)
            .filter_map(|place| place.piece?.marker)
        {
            despawn(commands, marker);
        }
        *self = Self {
            chance: self.chance,
            ..default()
        };
    }

    /// A number from -1 to 1 by chance.
    fn roll(&mut self) -> f32 {
        // A xorshift generator, which must not hold 0.
        let mut x = self.chance.max(1);
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.chance = x;
        (f64::from(x) / f64::from(u32::MAX) * 2.0 - 1.0) as f32
    }

    /// Decides what runs: stops what is out of reach, reads the files of what
    /// is in reach, and queues what is due. `on` tells whether the state of a
    /// place has its effect on.
    fn look(
        &mut self,
        commands: &mut Commands,
        alive: impl Fn(Entity) -> bool,
        on: impl Fn(&Place) -> bool,
        look: &Look,
    ) -> Vec<usize> {
        tidy(&mut self.fading, commands, &alive);
        self.queue.clear();
        let mut unread = vec![];
        // The places in reach, by the share of their own reach.
        let mut drawn: Vec<(f32, usize)> = vec![];
        let mut heard: Vec<(f32, usize)> = vec![];
        for (index, place) in self.places.iter_mut().enumerate() {
            place.drawn.tidy(commands, &alive);
            place.heard.tidy(commands, &alive);
            let distance = look.at.distance(Vec3::from(place.at.position));
            let near = |running: bool| {
                let (least, most) = if running {
                    (place.rules.min_m / STOP_FACTOR, place.reach_m * STOP_FACTOR)
                } else {
                    (place.rules.min_m, place.reach_m)
                };
                distance >= least && distance < most
            };
            let (near_drawn, near_heard) = (near(place.drawn.is_on()), near(place.heard.is_on()));
            if !(near_drawn || near_heard) || !on(place) {
                continue;
            }
            let seen = (look.sees)(&place.room);
            if seen {
                place.seen_s = look.now;
            }
            let loaded = match &self.files[place.file].1 {
                File::Read(loaded) => loaded.as_ref(),
                File::Unread => {
                    if seen {
                        unread.push(place.file);
                    }
                    continue;
                }
                File::Reading(_) => continue,
            };
            let Some(loaded) = loaded else {
                continue;
            };
            let score = |running: bool, reach: f32| {
                distance / reach.max(0.1) * if running { RUNNING_SHARE } else { 1.0 }
            };
            let lingers = place.drawn.is_on() && look.now - place.seen_s <= SIGHT_GRACE_S;
            if loaded.drawn.is_some() && near_drawn && (seen || lingers) {
                drawn.push((score(place.drawn.is_on(), place.reach_m), index));
            }
            // A sound that plays is also heard from a room out of sight.
            let sounds = place.heard.is_on();
            let earshot = loaded.earshot_m * if sounds { 1.0 } else { EARSHOT_SHARE };
            if loaded.heard.is_some() && near_heard && (seen || sounds) && distance < earshot {
                heard.push((score(sounds, loaded.earshot_m), index));
            }
        }
        unread.sort_unstable();
        unread.dedup();
        let drawn = nearest(drawn, MOST_DRAWN);
        let heard = nearest(heard, MOST_HEARD);
        for (part, chosen) in [(Part::Drawn, &drawn), (Part::Heard, &heard)] {
            let set: HashSet<usize> = chosen.iter().copied().collect();
            for (index, place) in self.places.iter_mut().enumerate() {
                let runs = place.runs(part);
                if runs.is_on() && !set.contains(&index) {
                    runs.stop(commands, &mut self.fading);
                }
            }
        }
        for (part, chosen) in [(Part::Heard, heard), (Part::Drawn, drawn)] {
            for index in chosen {
                let ends = self
                    .loaded(self.places[index].file)
                    .is_some_and(|loaded| loaded.ends);
                let place = &mut self.places[index];
                let rules = place.rules;
                let off = Vec3::from(place.at.position) - look.at;
                // A short effect would be over before the camera turns.
                let missed = ends
                    && part == Part::Drawn
                    && !rules.offscreen
                    && off.length() > BEHIND_M
                    && off.dot(look.forward) < 0.0;
                if !missed && place.runs(part).due(&rules, ends, look.now) {
                    self.queue.push_back((index, part));
                }
            }
        }
        unread
    }

    fn loaded(&self, file: usize) -> Option<&Loaded> {
        match &self.files[file].1 {
            File::Read(loaded) => loaded.as_ref(),
            _ => None,
        }
    }

    /// Starts the next effects of the queue.
    fn start_some(&mut self, commands: &mut Commands, camera: Vec3, now: f64) {
        for _ in 0..STARTS_PER_FRAME {
            let Some((index, part)) = self.queue.pop_front() else {
                return;
            };
            let Some(loaded) = self.loaded(self.places[index].file).cloned() else {
                continue;
            };
            let sounding = self
                .places
                .iter()
                .filter(|place| !place.heard.live.is_empty())
                .count();
            let rolls = [(); 4].map(|()| self.roll());
            let place = &mut self.places[index];
            let within = camera.distance(Vec3::from(place.at.position)) < loaded.earshot_m;
            let spec = match part {
                Part::Heard => loaded.heard,
                Part::Drawn if within && sounding < MOST_HEARD => loaded.whole.or(loaded.drawn),
                Part::Drawn => loaded.drawn,
            };
            let Some(spec) = spec else {
                continue;
            };
            let run = start(commands, spec, transform(&place.at, &place.rules, rolls));
            let rules = place.rules;
            let runs = place.runs(part);
            runs.live.push(run);
            runs.started = true;
            let wait = rules.again_s + rules.again_random_s * (rolls[3] * 0.5 + 0.5);
            runs.next_s = now + f64::from(wait);
        }
    }

    /// Lists each placeable's effects among its pieces, so that phasing keeps
    /// their state. A placeable that nothing else follows gets an entry of its
    /// own. Says whether it added any.
    fn attach(
        &mut self,
        commands: &mut Commands,
        placeables: &mut PhasedPlaceables,
        objects: &[Interactable],
    ) -> bool {
        let listed = |placeables: &PhasedPlaceables, piece: &Piece| {
            piece.marker.is_some_and(|(marker, entry)| {
                placeables.entries.get(entry).is_some_and(|entry| {
                    entry
                        .child_pieces
                        .get(&piece.name)
                        .is_some_and(|all| all.contains(&marker))
                })
            })
        };
        let mut pieces = self
            .places
            .iter_mut()
            .filter_map(|place| place.piece.as_mut())
            .filter(|piece| !listed(placeables, piece))
            .peekable();
        if pieces.peek().is_none() {
            return false;
        }
        let ids: HashMap<_, u64> = objects
            .iter()
            .map(|item| (placeable_spot(&item.record, item.position), item.id))
            .collect();
        let mut own: HashMap<(String, [i32; 3]), usize> = HashMap::new();
        let mut any = false;
        // Collected first, because the filter above looks at the entries.
        let pieces: Vec<&mut Piece> = pieces.collect();
        for piece in pieces {
            let spot = placeable_spot(&piece.record, piece.spawner_position);
            let entry = match ids.get(&spot) {
                Some(id) => match placeables.by_interactable_id.get(id) {
                    Some(&entry) => entry,
                    // The area is still being set up.
                    None => continue,
                },
                None => *own.entry(spot).or_insert_with(|| {
                    let entry = placeables.push(PhasedPlaceableEntry {
                        record: piece.record.clone(),
                        interactable_id: None,
                        root_entity: Entity::PLACEHOLDER,
                        child_pieces: Default::default(),
                        marker_entity: None,
                        meta: self.metas.get(&piece.record).cloned().unwrap_or_default(),
                        collision_instances: Vec::new(),
                        blocks_walking: false,
                        door_lock: DoorLock::Unlocked,
                    });
                    placeables.note_spawner(entry, &piece.spawned_by);
                    entry
                }),
            };
            if let Some((old, _)) = piece.marker.take() {
                despawn(commands, old);
            }
            let marker = commands
                .spawn((
                    Transform::default(),
                    if piece.shows_at_first {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    },
                ))
                .id();
            piece.marker = Some((marker, entry));
            if let Some(entry) = placeables.entries.get_mut(entry) {
                entry
                    .child_pieces
                    .entry(piece.name.clone())
                    .or_default()
                    .push(marker);
            }
            any = true;
        }
        any
    }
}

impl Place {
    fn new(room: String, at: PlacedEffect, rules: EffectRules, piece: Option<Piece>) -> Self {
        let default_m = if piece.is_some() {
            PIECE_REACH_M
        } else {
            EFFECT_REACH_M
        };
        Self {
            room,
            at,
            rules,
            reach_m: rules.max_m.unwrap_or(default_m),
            file: 0,
            piece,
            drawn: Runs::default(),
            heard: Runs::default(),
            seen_s: f64::NEG_INFINITY,
        }
    }

    fn runs(&mut self, part: Part) -> &mut Runs {
        match part {
            Part::Drawn => &mut self.drawn,
            Part::Heard => &mut self.heard,
        }
    }
}

/// How near to the middle of a doorway's force field another one has to pass to
/// count as stray, in metres.
const STRAY_PASS_M: f32 = 1.5;
/// How far the stray one is from the doorway at most, in metres.
const STRAY_REACH_M: f32 = 10.0;

/// Whether `field` is a force field that sticks out of the middle of `doorway`,
/// another one of the same kind. Both stand upright and face along their own z.
/// A field that closes a side of the same room does not pass through the middle
/// of the other one.
fn sticks_out_of(field: &PlacedEffect, doorway: &PlacedEffect) -> bool {
    let kind = |at: &PlacedEffect| {
        let spec = at.spec.to_ascii_lowercase();
        spec.trim_end_matches(".fxspec").to_string()
    };
    if !kind(field).contains("forcefield") || kind(field) != kind(doorway) {
        return false;
    }
    let faces = |at: &PlacedEffect| viewer::model::placement_rotation(at.rotation) * Vec3::Z;
    let between = Vec3::from(doorway.position) - Vec3::from(field.position);
    faces(field).dot(faces(doorway)).abs() < 0.3
        && between.length() < STRAY_REACH_M
        && between.dot(faces(field)).abs() < STRAY_PASS_M
        && between.dot(faces(doorway)).abs() > STRAY_PASS_M
}

/// Takes away the force fields that stick out of the middle of another one. The
/// first rooms of the Sith Inquisitor and the Sith Warrior on Korriban have one
/// each. It stands 3.5 m and 5.6 m outside the large doorway and is turned by a
/// quarter, so the two looked like a cross. Why SWTOR's files have it is not
/// known. The log names it, with what places it.
fn leave_out_stray_fields(places: &mut Vec<Place>) {
    let stray: Vec<bool> = places
        .iter()
        .map(|field| places.iter().any(|door| sticks_out_of(&field.at, &door.at)))
        .collect();
    let mut stray = stray.into_iter();
    places.retain(|place| {
        let keep = stray.next() != Some(true);
        if !keep {
            let piece = place.piece.as_ref();
            info!(
                "room effects: left out {:?} of {}, piece {} {}, placed at {:?} by {:?}",
                place.at,
                piece.map_or("the room", |p| p.record.as_str()),
                piece.map_or(0, |p| p.number),
                piece.map_or("", |p| p.name.as_str()),
                piece.map(|p| p.spawner_position),
                piece.map(|p| &p.spawned_by),
            );
        }
        keep
    });
}

/// The first `most` of the places, the nearest first.
fn nearest(mut places: Vec<(f32, usize)>, most: usize) -> Vec<usize> {
    places.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    places.truncate(most);
    places.into_iter().map(|(_, index)| index).collect()
}

/// Where an effect starts. `rolls` are from -1 to 1 and move it within the
/// spread its settings give.
fn transform(at: &PlacedEffect, rules: &EffectRules, rolls: [f32; 4]) -> Transform {
    let turn = viewer::model::placement_rotation(at.rotation);
    let scale = Vec3::from(at.scale);
    let moved = Vec3::from(rules.spread) * scale * Vec3::new(rolls[0], rolls[1], rolls[2]);
    Transform::from_translation(Vec3::from(at.position) + turn * moved)
        .with_rotation(turn)
        .with_scale(scale)
}

fn start(commands: &mut Commands, spec: Arc<ResolvedFx>, at: Transform) -> Running {
    let marker = commands.spawn((at, Visibility::default())).id();
    let caster = viewer_bodies::fx::actor_fx_id(commands, marker, None);
    let instance = commands
        .spawn(viewer_bodies::fx::PendingFxSpawn {
            spec,
            caster,
            target: None,
            ability: AbilityId(0),
            ground_pos: None,
            anchor_override: None,
            target_entity: None,
            takes_caster_scale: true,
            is_weapon: false,
        })
        .id();
    Running { marker, instance }
}

/// Stops an effect. Leaving the area may have taken it already.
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

/// Reads every effect of the area's rooms and placeables.
fn read_area(
    area: &ParsedArea,
    catalog: &PrototypeCatalog,
    install: &Arc<tor_vfs::Install>,
) -> Found {
    let mut places: Vec<Place> = swtor_world::lighting::room_effects_from(area)
        .into_iter()
        .map(|found| Place::new(found.room, found.effect, found.rules, None))
        .collect();
    let source = InstallSource { catalog, install };
    let (pieces, mut metas) = swtor_story::placeables::piece_effects_from(area, &source);
    for meta in metas.values_mut() {
        meta.name_records(&mut |id| catalog.name_by_id(install, id));
    }
    places.extend(pieces.into_iter().map(|found| {
        let PieceEffect {
            room,
            record,
            spawner_position,
            spawned_by,
            number,
            piece: name,
            effect,
            rules,
        } = found;
        let shows_at_first = metas
            .get(&record)
            .is_none_or(|meta| meta.shows_piece(&name, meta.start_state.as_deref()));
        let piece = Piece {
            key: record.to_ascii_lowercase(),
            record,
            number,
            name,
            spawner_position,
            spawned_by,
            shows_at_first,
            marker: None,
        };
        Place::new(room, effect, rules, Some(piece))
    }));
    places.retain(|place| !place.at.spec.to_ascii_lowercase().contains(PHASE_DOOR));
    leave_out_stray_fields(&mut places);
    let mut files: Vec<(FileKey, File)> = vec![];
    let mut known: HashMap<FileKey, usize> = HashMap::new();
    for place in &mut places {
        let key = (
            place.at.spec.to_ascii_lowercase(),
            place.piece.is_some(),
            place.rules.mute,
        );
        place.file = *known.entry(key.clone()).or_insert_with(|| {
            files.push((key, File::Unread));
            files.len() - 1
        });
    }
    Found {
        places,
        files,
        metas,
    }
}

fn read_file(install: &tor_vfs::Install, (spec, own_lights, mute): &FileKey) -> Option<Loaded> {
    let resolved = swtor_combat_data::fx::resolve(install, spec, false);
    if resolved.is_none() {
        println!("room effects: {spec} did not resolve");
    }
    Some(prepare(resolved?, *own_lights, *mute))
}

/// The rooms that can be seen from `room`, whichever way the camera looks:
/// those the room lists, and those up to [`DOORWAYS_IN_SIGHT`] doorways away.
/// `None` when every room can be, as from open ground.
fn rooms_in_sight(
    room: &str,
    open: &OpenRooms,
    portals: &[RoomPortal],
    lists: &HashMap<String, Vec<String>>,
) -> Option<HashSet<String>> {
    let room = room.to_ascii_lowercase();
    if open.outdoor.contains(&room) {
        return None;
    }
    let list = lists.get(&room);
    let mut out = HashSet::from([room.clone()]);
    let mut edge = vec![room.clone()];
    for _ in 0..DOORWAYS_IN_SIGHT {
        let mut next = vec![];
        for from in &edge {
            for other in portals.iter().filter_map(|p| p.other_room(from)) {
                let other = other.to_ascii_lowercase();
                if out.insert(other.clone()) {
                    next.push(other);
                }
            }
        }
        edge = next;
    }
    if out.len() == 1 && list.is_none() {
        return None;
    }
    out.extend(list.into_iter().flatten().map(|r| r.to_ascii_lowercase()));
    let none = HashSet::new();
    let outdoors = open.seen_from(&room, &none);
    if out.iter().any(|room| outdoors.contains(room)) {
        out.extend(outdoors.iter().cloned());
    }
    Some(out)
}

/// The state a door stands in, when the player opened or closed it and its
/// record's state still says otherwise.
fn door_side(item: &Interactable, meta: &PlaceableMeta, state: Option<&str>) -> Option<String> {
    let differs = |state: &str| meta.closed_in(&item.record, state) == Some(!item.closed);
    if item.kind != InteractableKind::Door || !state.is_some_and(differs) {
        return None;
    }
    let mut named: Vec<&String> = meta
        .piece_states
        .iter()
        .flat_map(|piece| piece.states.keys())
        .collect();
    named.sort_unstable();
    [&meta.end_state, &meta.start_state]
        .into_iter()
        .flatten()
        .chain(named)
        .find(|state| meta.closed_in(&item.record, state) == Some(item.closed))
        .cloned()
}

/// What the state of a place is read from.
struct States<'a> {
    scenes: &'a PieceEffects,
    placeables: Option<&'a PhasedPlaceables>,
    phases: Option<&'a PhaseState>,
    objects: HashMap<u64, &'a Interactable>,
}

impl States<'_> {
    /// Whether a place's effect is on. `marker_shows` tells what phasing says
    /// of the marker that stands for a piece.
    fn on(&self, place: &Place, marker_shows: impl Fn(Entity) -> Option<bool>) -> bool {
        let Some(piece) = &place.piece else {
            return true;
        };
        // What a scene changed holds until the area is left.
        if let Some(shown) = self.scenes.shown(&piece.key, piece.number) {
            return shown;
        }
        let Some((marker, entry)) = piece.marker else {
            return piece.shows_at_first;
        };
        let entry = self.placeables.and_then(|all| all.entries.get(entry));
        if let Some(entry) = entry
            && let Some(id) = entry.interactable_id
            && let Some(item) = self.objects.get(&id)
        {
            let state = self
                .phases
                .and_then(|p| object_state(&p.0.placeable_states, &entry.record, Some(id)))
                .or(entry.meta.start_state.as_ref());
            if let Some(side) = door_side(item, &entry.meta, state.map(String::as_str)) {
                return !item.phased_out && entry.meta.shows_piece(&piece.name, Some(&side));
            }
        }
        marker_shows(marker).unwrap_or(piece.shows_at_first)
    }
}

/// Runs the effects that stand in the area. `front_end` is true while
/// character select or character creation is open, which start the effects of
/// their own room.
#[allow(clippy::too_many_arguments)]
pub fn run_room_effects(
    In(front_end): In<bool>,
    mut commands: Commands,
    time: Res<Time>,
    game: Res<crate::Game>,
    mut effects: ResMut<RoomEffects>,
    scenes: Res<PieceEffects>,
    (parsed, install, catalog): (
        Option<Res<openhero_state::ParsedAreaCache>>,
        Option<Res<viewer::SharedInstall>>,
        Option<Res<viewer::SharedCatalog>>,
    ),
    (mut placeables, mut phases): (Option<ResMut<PhasedPlaceables>>, Option<ResMut<PhaseState>>),
    (lighting, transition, pvs, walk, floor_rooms): (
        Option<Res<viewer_lighting::AreaLighting>>,
        Option<Res<viewer_lighting::RoomTransition>>,
        Option<Res<RoomPvs>>,
        Option<Res<viewer::Walk>>,
        Option<Res<viewer_lighting::FloorRooms>>,
    ),
    cameras: Query<&GlobalTransform, With<viewer::MainCamera>>,
    markers: Query<&Visibility>,
    alive: Query<()>,
) {
    let effects = &mut *effects;
    let area = parsed
        .as_ref()
        .map_or_else(Weak::new, |parsed| Arc::downgrade(&parsed.0));
    if !Weak::ptr_eq(&area, &effects.area) {
        effects.clear(&mut commands);
        effects.area = area;
        effects.chance = 0x9e37_79b9;
    }
    if front_end {
        if !effects.places.is_empty() {
            effects.stop_all(&mut commands);
            tidy(&mut effects.fading, &mut commands, &|e| alive.contains(e));
        }
        return;
    }
    let (Some(parsed), Some(install), Some(catalog), Some(lighting)) =
        (parsed, install, catalog, lighting)
    else {
        return;
    };
    if !effects.read {
        let (area, install) = (Arc::clone(&parsed.0), Arc::clone(&install.0));
        let catalog = Arc::clone(&catalog.0);
        let task = effects.reading.get_or_insert_with(|| {
            AsyncComputeTaskPool::get().spawn(async move { read_area(&area, &catalog, &install) })
        });
        let Some(found) = block_on(future::poll_once(task)) else {
            return;
        };
        println!(
            "room effects: {} places in rooms and {} on placeables, from {} files",
            found.places.iter().filter(|p| p.piece.is_none()).count(),
            found.places.iter().filter(|p| p.piece.is_some()).count(),
            found.files.len()
        );
        effects.reading = None;
        effects.read = true;
        effects.places = found.places;
        effects.files = found.files;
        effects.metas = found.metas;
    }
    if effects.places.is_empty() {
        return;
    }
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    let (at, now) = (camera.translation(), time.elapsed_secs_f64());
    if now < effects.next_look_s {
        effects.start_some(&mut commands, at, now);
        return;
    }
    effects.next_look_s = now + LOOK_S;

    for (_, file) in &mut effects.files {
        if let File::Reading(task) = file
            && let Some(read) = block_on(future::poll_once(task))
        {
            *file = File::Read(read);
        }
    }
    if let Some(placeables) = placeables.as_deref_mut()
        && effects.attach(&mut commands, placeables, &game.interactables)
        && let Some(phases) = phases.as_deref_mut()
    {
        // Phasing then looks at the new pieces.
        phases.0.dirty_epoch = phases.0.dirty_epoch.saturating_add(1);
    }

    let no_lists = HashMap::new();
    let lists = pvs.as_deref().map_or(&no_lists, |pvs| &pvs.visible_rooms);
    if effects.rooms.is_none()
        || lighting.is_changed()
        || pvs.as_ref().is_some_and(|p| p.is_changed())
    {
        let open = OpenRooms::new(
            lighting.zones.iter().map(|z| RoomLook::of(&z.zone)),
            &lighting.portal_quads,
            lists,
        );
        let zones = lighting.zones.iter().map(|z| z.zone.room.as_str());
        let doorways = lighting
            .portal_quads
            .iter()
            .flat_map(|p| [p.from.as_str(), p.to.as_str()]);
        let known = zones.chain(doorways).map(str::to_ascii_lowercase).collect();
        effects.rooms = Some((open, known));
    }
    let rooms = effects.rooms.take();
    let in_sight = rooms.as_ref().and_then(|(open, _)| {
        // The camera's room is found as `occlude` finds it.
        let (walk, floors) = (walk.as_deref(), floor_rooms.as_deref());
        if viewer_lighting::open_ground_at(walk, floors, &open.outdoor, at) {
            return None;
        }
        let zones = &lighting.zones;
        let here = viewer_lighting::floor_room_at(walk, floors, at)
            .filter(|room| !open.outdoor.contains(*room))
            .and_then(|room| {
                zones
                    .iter()
                    .position(|z| z.zone.room.eq_ignore_ascii_case(room))
            })
            .or_else(|| {
                swtor_world::lighting::zone_at_iter(zones.iter().map(|z| &z.zone), at.to_array())
            });
        let player = transition.as_deref().and_then(|t| t.active_zone);
        let mut out: Option<HashSet<String>> = None;
        for zone in [here, player].into_iter().flatten() {
            let room = &zones.get(zone)?.zone.room;
            let seen = rooms_in_sight(room, open, &lighting.portal_quads, lists)?;
            out.get_or_insert_default().extend(seen);
        }
        out
    });
    let sees = |room: &str| {
        // A sky's effects run on their own, and a room that has neither a
        // light profile nor a doorway cannot be placed among the others.
        !lighting.sky_anchors.contains_key(room)
            && in_sight.as_ref().is_none_or(|set| {
                set.contains(room)
                    || swtor_world::lighting::is_global_room(room)
                    || rooms
                        .as_ref()
                        .is_some_and(|(_, known)| !known.contains(room))
            })
    };
    let states = States {
        scenes: &scenes,
        placeables: placeables.as_deref(),
        phases: phases.as_deref(),
        objects: game.interactables.iter().map(|i| (i.id, i)).collect(),
    };
    let unread = effects.look(
        &mut commands,
        |e| alive.contains(e),
        |place| {
            states.on(place, |marker| {
                markers.get(marker).ok().map(|v| *v != Visibility::Hidden)
            })
        },
        &Look {
            at,
            forward: *camera.forward(),
            now,
            sees: &sees,
        },
    );
    effects.rooms = rooms;
    for file in unread {
        let (key, install) = (effects.files[file].0.clone(), Arc::clone(&install.0));
        effects.files[file].1 = File::Reading(
            AsyncComputeTaskPool::get().spawn(async move { read_file(&install, &key) }),
        );
    }
    effects.start_some(&mut commands, at, now);
}

#[cfg(test)]
mod tests;
