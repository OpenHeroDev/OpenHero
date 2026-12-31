//! Terrain grass and scatter: the area's painted detail
//! (`swtor_world::detail`), built in chunks around the camera on worker
//! threads and dropped again behind it.
//!
//! Each blade is one card of two triangles cut from its kind's sprite sheet.
//! It is lit like the ground it stands on, and `grass.wgsl` turns it to face
//! the camera. A chunk's blades are dealt out to five batches that reach
//! different distances (`viewer::grass::batch_reaches`), so a field thins out
//! with distance. The batches of one kind share three meshes, and each mesh is
//! hidden once the camera is past the reach of its last batch.
//!
//! Pebbles, twigs and other painted models are entities that share their
//! model's meshes and materials, so the renderer draws all of one model
//! together. A model is read when the first chunk that uses it is built.
//!
//! Neither blades nor scattered models cast shadows, as in the game.
//! `OPENHERO_GRASS_SHADOWS=1` lets the scattered models cast them, to compare.
//!
//! With Bending Grass on, which the game does not have, [`bend`] tells the
//! shader which characters the blades lean away from. Scattered models stay as
//! they are.
//!
//! With Cuttable Grass on, which the game does not have either, lightsabers cut
//! the blades ([`cuts`]).
//!
//! The Graphics page sets the blade count (Ground Clutter and Grass Quality)
//! and the reach (Grass Render Distance), live. `OPENHERO_GRASS_DENSITY`
//! (1 is the game's own count, 0 turns grass off for the run) and
//! `OPENHERO_GRASS_DISTANCE` (metres) override them when set.

pub mod cuts;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};

use swtor_world::detail::{
    BillboardKind, Blade, ModelKind, ScatteredModel, scatter, scatter_models,
};
use swtor_world::terrain::PlacedTile;
use viewer::grass::{
    BATCHES, GrassBend, GrassMaterial, GrassMesh, MAX_BENDS, batch_reaches, bend_texels,
    sinks_between, write_bends,
};

/// Grid cells a chunk spans on a side (a tile has 63): 32 m.
const CHUNK_CELLS: usize = 16;
/// Chunks started a frame, and at most in flight at once.
const STARTS_PER_FRAME: usize = 3;
const IN_FLIGHT: usize = 6;
/// The last batch of each mesh that a kind's blades are split into. The first
/// mesh holds batches 0 and 1, the second 2 and 3, and the third 4.
const LAST_BATCHES: [usize; 3] = [1, 3, BATCHES - 1];
/// The most scattered models a chunk draws. At the game's own density 16 of
/// the 11,281 chunks of the four areas with the most of them hold more. Such
/// a chunk leaves some out evenly.
const MODELS_PER_CHUNK: usize = 1024;
/// Scattered models added in one frame before the next finished chunk waits.
const MODELS_PER_FRAME: usize = 1024;

/// How many characters bend the grass at once. The shader takes twice as many
/// bends, so there is room for the ones that are fading out.
const BENDERS: usize = MAX_BENDS / 2;
/// How far from the camera a character can be and still bend grass, in metres.
const BENDER_RANGE: f32 = 40.0;
/// How far a character bends the grass around it, as a factor on its body's
/// radius. Most bodies have a radius of 1 m.
const BENDER_REACH: f32 = 1.1;
/// The least and the greatest distance a character bends grass at, in metres.
const BENDER_REACHES: (f32, f32) = (0.6, 5.0);
/// How many seconds a bend takes to grow, and to go once its character is gone.
const BEND_GROWS_SECS: f32 = 0.2;
const BEND_GOES_SECS: f32 = 0.8;
/// How far the end of a character's path is behind it, in seconds.
const TRAIL_SECS: f32 = 0.5;
/// The longest path behind a character, in metres.
const TRAIL_MAX: f32 = 6.0;
/// A character that moves farther than this in one frame was put somewhere
/// else, in metres. Its old bend fades where it is and a new one grows.
const JUMP: f32 = 4.0;

/// `OPENHERO_GRASS_DENSITY`, when set.
fn density_override() -> Option<f32> {
    static VAL: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| {
        std::env::var("OPENHERO_GRASS_DENSITY")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 4.0))
    })
}

/// `OPENHERO_GRASS_DISTANCE`, when set.
fn reach_override() -> Option<f32> {
    static VAL: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| {
        std::env::var("OPENHERO_GRASS_DISTANCE")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(10.0, 300.0))
    })
}

/// Whether scattered models cast shadows. The game's do not, so only
/// `OPENHERO_GRASS_SHADOWS=1` turns them on.
fn models_cast_shadows() -> bool {
    static VAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| {
        models_cast_shadows_from(std::env::var("OPENHERO_GRASS_SHADOWS").ok().as_deref())
    })
}

fn models_cast_shadows_from(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// The share of painted blades drawn: the override, or the Graphics page's.
fn density(graphics: &input::options::Graphics) -> f32 {
    density_override().unwrap_or_else(|| graphics.grass_density())
}

/// How far grass reaches in metres: the override, or the Graphics page's.
fn reach(graphics: &input::options::Graphics) -> f32 {
    reach_override().unwrap_or_else(|| graphics.grass_distance() as f32)
}

/// One grass kind as the viewer draws it.
#[derive(Clone)]
struct Kind {
    detail: BillboardKind,
    /// Its sprite sheet.
    texture: Handle<Image>,
}

/// A chunk: tile index and chunk column and row.
type ChunkKey = (usize, usize, usize);

/// The built geometry of one chunk: its meshes of blades, and where each
/// scattered model stands, by its place in [`GrassField::models`].
struct ChunkMeshes {
    meshes: Vec<BladeMesh>,
    models: Vec<(usize, Vec<ScatteredModel>)>,
    stalks: Vec<cuts::Stalk>,
}

/// Some batches of one kind's blades in one chunk.
struct BladeMesh {
    /// Its kind, by its place in [`GrassField::kinds`].
    kind: usize,
    batches: GrassMesh,
    mesh: Mesh,
    aabb: bevy::camera::primitives::Aabb,
}

/// One kind of scattered model.
struct Model {
    detail: ModelKind,
    /// What a worker read of it, until the main thread takes it. Set once.
    read: std::sync::OnceLock<Mutex<Option<ReadModel>>>,
}

/// A scattered model's finest level, read by a worker: its parts with their
/// materials' names, and those materials' textures.
#[derive(Default)]
struct ReadModel {
    parts: Vec<(Mesh, String)>,
    materials: Vec<viewer::materials::DecodedPropMaterial>,
}

/// One part of a scattered model as it is drawn.
#[derive(Clone)]
struct DrawnPart {
    mesh: Handle<Mesh>,
    aabb: Option<bevy::camera::primitives::Aabb>,
    material: Handle<StandardMaterial>,
    look: Look,
}

/// Which marker a scattered part's material needs, as an area prop's does.
#[derive(Clone, Copy)]
enum Look {
    Plain,
    Vegetation,
    Glass,
    Ice,
    Fading([f32; 4]),
}

/// The parent of a chunk's scattered models.
#[derive(Component)]
pub struct ScatterChunk {
    /// The box around where its models stand, in metres.
    min: Vec3,
    max: Vec3,
}

impl ScatterChunk {
    fn distance(&self, from: Vec3) -> f32 {
        (self.min - from)
            .max(from - self.max)
            .max(Vec3::ZERO)
            .length()
    }
}

/// Reusable scratch buffers and camera-movement gate for [`stream`].
#[derive(Default)]
pub struct StreamScratch {
    last_eye: Option<Vec2>,
    last_reach: f32,
    done: Vec<(ChunkKey, ChunkMeshes)>,
    gone: Vec<ChunkKey>,
    wanted: Vec<(f32, ChunkKey)>,
}

/// The area's grass, and which chunks are drawn.
#[derive(Resource)]
pub struct GrassField {
    tiles: Arc<Vec<PlacedTile>>,
    kinds: Arc<Vec<Kind>>,
    /// The material of each of `kinds`, once [`stream`] has made them.
    materials: Vec<Handle<GrassMaterial>>,
    install: Option<Arc<tor_vfs::Install>>,
    models: Arc<Vec<Model>>,
    /// The parts of each of `models`, once the main thread has them.
    drawn: Vec<Option<Vec<DrawnPart>>>,
    /// Built chunks that wait for a model's parts.
    waiting: Vec<(ChunkKey, ChunkMeshes)>,
    /// Each chunk's centre on the ground plane (x, z), metres.
    centres: Vec<(ChunkKey, Vec2)>,
    /// Persistent lookup table for chunk centres (avoids per-frame rebuild).
    centres_map: HashMap<ChunkKey, Vec2>,
    /// Loaded chunks and their spawned entities.
    loaded: HashMap<ChunkKey, Vec<Entity>>,
    pending: HashMap<ChunkKey, Task<ChunkMeshes>>,
    /// Outdoor room lighting bound to every spawned grass chunk.
    ramp: viewer::uber::SwtorRoomHandle,
    /// Chunks that turned out to hold no grass at all.
    empty: HashSet<ChunkKey>,
    /// Some blades of each loaded chunk, which clippings are cut from.
    stalks: HashMap<ChunkKey, Vec<cuts::Stalk>>,
    /// The density the loaded and pending chunks were built with.
    built_density: f32,
}

/// Sets up an area's grass from its terrain tiles. `load_texture` reads one
/// texture as an sRGB image. Returns a log line, or `None` when the area
/// paints no detail (or grass is turned off).
#[allow(clippy::too_many_arguments)]
pub fn setup(
    commands: &mut Commands,
    install: &Arc<tor_vfs::Install>,
    area_bytes: &[u8],
    tiles: &[PlacedTile],
    outdoor_ramp: viewer::uber::SwtorRoomHandle,
    images: &mut Assets<Image>,
    mut load_texture: impl FnMut(&str, &mut Assets<Image>) -> Option<Handle<Image>>,
    graphics: &input::options::Graphics,
) -> Option<String> {
    // Only the run's override turns grass off for good. The Graphics
    // page's Ground Clutter switch is read by `stream`, so the field is
    // kept and grass can come back without reloading the area.
    if density_override().is_some_and(|d| d <= 0.0) || tiles.is_empty() {
        return None;
    }
    let mut kinds = Vec::new();
    for detail in swtor_world::detail::area_billboards(install, area_bytes) {
        let Some(path) = detail.diffuse.as_deref() else {
            continue;
        };
        let Some(texture) = load_texture(path, images) else {
            continue;
        };
        kinds.push(Kind { detail, texture });
    }
    let models: Vec<Model> = swtor_world::detail::area_models(area_bytes)
        .into_iter()
        .map(|detail| Model {
            detail,
            read: Default::default(),
        })
        .collect();
    if kinds.is_empty() && models.is_empty() {
        return None;
    }
    let mut centres = Vec::new();
    for (ti, tile) in tiles.iter().enumerate() {
        let Some(f) = &tile.tile.field else { continue };
        if !f.detail.iter().any(|(id, _)| {
            kinds.iter().any(|k| k.detail.id == *id) || models.iter().any(|m| m.detail.id == *id)
        }) {
            continue;
        }
        let cells = (f.width.saturating_sub(1), f.depth.saturating_sub(1));
        for cy in 0..cells.1.div_ceil(CHUNK_CELLS) {
            for cx in 0..cells.0.div_ceil(CHUNK_CELLS) {
                let mid = |c: usize, n: usize| {
                    (c * CHUNK_CELLS) as f32 + (CHUNK_CELLS.min(n - c * CHUNK_CELLS)) as f32 * 0.5
                };
                let p = tile.place_point(mid(cx, cells.0), 0.0, mid(cy, cells.1));
                centres.push(((ti, cx, cy), Vec2::new(p.x, p.z)));
            }
        }
    }
    let line = format!(
        "grass: {} kind(s) and {} scattered model(s) over {} chunk(s), density x{}, reach {} m",
        kinds.len(),
        models.len(),
        centres.len(),
        density(graphics),
        reach(graphics)
    );
    let centres_map: HashMap<ChunkKey, Vec2> = centres.iter().copied().collect();
    commands.insert_resource(GrassField {
        tiles: Arc::new(tiles.to_vec()),
        kinds: Arc::new(kinds),
        materials: Vec::new(),
        install: Some(install.clone()),
        drawn: vec![None; models.len()],
        models: Arc::new(models),
        waiting: Vec::new(),
        centres,
        centres_map,
        loaded: HashMap::new(),
        pending: HashMap::new(),
        ramp: outdoor_ramp,
        empty: HashSet::new(),
        stalks: HashMap::new(),
        built_density: density(graphics),
    });
    Some(line)
}

/// Starts building the chunks the camera has come near, adds the ones that
/// are built, and drops the ones it has left.
pub fn stream(
    mut commands: Commands,
    field: Option<ResMut<GrassField>>,
    camera: Query<&Transform, With<viewer::MainCamera>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GrassMaterial>>,
    game: Res<crate::Game>,
    mut scratch: Local<StreamScratch>,
) {
    let _slow = crate::SlowSystem::new("grass::stream");
    let Some(mut field) = field else { return };
    let field_added = field.is_added();
    let graphics = game.menu.gameplay.graphics;
    let wanted_density = density(&graphics);
    let mut density_changed = false;
    // A new density (or grass turned off) rebuilds every chunk: drop what
    // is drawn and what is being built.
    if (wanted_density - field.built_density).abs() > 0.001 {
        let field = &mut *field;
        for (_, entities) in field.loaded.drain() {
            for e in entities {
                commands.entity(e).despawn();
            }
        }
        field.pending.clear();
        field.waiting.clear();
        field.empty.clear();
        field.stalks.clear();
        field.built_density = wanted_density;
        scratch.last_eye = None;
        density_changed = true;
    }
    if wanted_density <= 0.0 {
        return;
    }
    let Ok(cam) = camera.single() else { return };
    let eye = Vec2::new(cam.translation.x, cam.translation.z);
    let reach = reach(&graphics);

    // Gate the chunk scan on area load, camera movement (>= 4 m / 16.0 sq dist),
    // reach change, density change, or in-flight builds waiting to complete.
    let moved = scratch
        .last_eye
        .is_none_or(|prev| prev.distance_squared(eye) >= 16.0);
    let reach_changed = (reach - scratch.last_reach).abs() > 0.001;
    let has_pending = !field.pending.is_empty() || !field.waiting.is_empty();
    if !field_added && !moved && !reach_changed && !density_changed && !has_pending {
        return;
    }

    if field.materials.len() != field.kinds.len() {
        let field = &mut *field;
        field.materials = field
            .kinds
            .iter()
            .map(|kind| {
                let (_, params2) = kind.detail.vegetation_params;
                materials.add(GrassMaterial::new(
                    kind.texture.clone(),
                    &field.ramp,
                    reach,
                    params2[2],
                ))
            })
            .collect();
    } else if reach_changed {
        for handle in &field.materials {
            if let Some(mut material) = materials.get_mut(handle) {
                material.set_reach(reach);
            }
        }
    }

    // A chunk is 32 m across: count its half-diagonal into the reach.
    let near = reach + 23.0;
    let far = near + 30.0;
    let near_sq = near * near;
    let far_sq = far * far;

    // Finished builds. One whose models are not on the main thread yet waits.
    scratch.done.clear();
    let mut models_added = 0;
    {
        let field = &mut *field;
        let ready = |built: &ChunkMeshes, drawn: &[Option<Vec<DrawnPart>>]| {
            built
                .models
                .iter()
                .all(|(model, _)| drawn[*model].is_some())
        };
        let mut at = 0;
        while at < field.waiting.len() && models_added < MODELS_PER_FRAME {
            if ready(&field.waiting[at].1, &field.drawn) {
                let (key, built) = field.waiting.swap_remove(at);
                models_added += built.model_count();
                scratch.done.push((key, built));
            } else {
                at += 1;
            }
        }
        for (key, task) in field.pending.iter_mut() {
            if models_added >= MODELS_PER_FRAME {
                break;
            }
            if let Some(built) = block_on(poll_once(task)) {
                if ready(&built, &field.drawn) {
                    models_added += built.model_count();
                    scratch.done.push((*key, built));
                } else {
                    field.waiting.push((*key, built));
                }
            }
        }
        for (key, _) in &field.waiting {
            field.pending.remove(key);
        }
        if !field.waiting.is_empty() {
            commands.run_system_cached(take_read_models);
        }
    }
    let mut finished_any = false;
    for (key, built) in scratch.done.drain(..) {
        finished_any = true;
        field.pending.remove(&key);
        let dist_sq = field
            .centres_map
            .get(&key)
            .map_or(f32::INFINITY, |c| c.distance_squared(eye));
        if dist_sq > far_sq {
            continue;
        }
        field.stalks.insert(key, built.stalks);
        let mut entities = Vec::new();
        for blades in built.meshes {
            let entity = commands.spawn((
                Mesh3d(meshes.add(blades.mesh)),
                MeshMaterial3d(field.materials[blades.kind].clone()),
                Transform::IDENTITY,
                Visibility::Inherited,
                blades.batches,
                blades.aabb,
                bevy::camera::visibility::NoAutoAabb,
                bevy::light::NotShadowCaster,
            ));
            entities.push(entity.id());
        }
        entities.extend(spawn_models(
            &mut commands,
            &field,
            &built.models,
            models_cast_shadows(),
        ));
        if entities.is_empty() {
            field.empty.insert(key);
            if let Some(old_entities) = field.loaded.remove(&key) {
                for e in old_entities {
                    commands.entity(e).despawn();
                }
            }
        } else if let Some(old_entities) = field.loaded.insert(key, entities) {
            for e in old_entities {
                commands.entity(e).despawn();
            }
        }
    }

    if !field_added && !moved && !reach_changed && !density_changed && !finished_any {
        return;
    }
    scratch.last_eye = Some(eye);
    scratch.last_reach = reach;

    // Chunks that have left the grass distance.
    scratch.gone.clear();
    for k in field.loaded.keys() {
        let dist_sq = field
            .centres_map
            .get(k)
            .map_or(f32::INFINITY, |c| c.distance_squared(eye));
        if dist_sq > far_sq {
            scratch.gone.push(*k);
        }
    }
    for key in scratch.gone.drain(..) {
        field.stalks.remove(&key);
        if let Some(entities) = field.loaded.remove(&key) {
            for e in entities {
                commands.entity(e).despawn();
            }
        }
    }

    // Chunks to start, nearest missing chunks first.
    if field.pending.len() >= IN_FLIGHT {
        return;
    }
    scratch.wanted.clear();
    for (k, c) in &field.centres {
        if field.pending.contains_key(k)
            || field.waiting.iter().any(|(waiting, _)| waiting == k)
            || field.empty.contains(k)
            || field.loaded.contains_key(k)
        {
            continue;
        }
        let d = c.distance_squared(eye);
        if d <= near_sq {
            scratch.wanted.push((d, *k));
        }
    }
    scratch.wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let room = (IN_FLIGHT - field.pending.len()).min(STARTS_PER_FRAME);
    let pool = AsyncComputeTaskPool::get();
    for (_, key) in scratch.wanted.drain(..).take(room) {
        let tiles = field.tiles.clone();
        let kinds = field.kinds.clone();
        let (models, install) = (field.models.clone(), field.install.clone());
        let task = pool.spawn(async move {
            let mut built = build_chunk(&tiles[key.0], &kinds, key.1, key.2, wanted_density);
            if let Some(install) = install {
                built.models = place_models(
                    &tiles[key.0],
                    &models,
                    key.1,
                    key.2,
                    wanted_density,
                    &install,
                );
            }
            built
        });
        field.pending.insert(key, task);
    }
}

/// Hides each mesh of blades once all its batches have sunk into the ground,
/// and each chunk's scattered models past the reach, because chunks stay loaded
/// a while behind the camera. Runs after the camera has moved and before Bevy
/// works out what is visible.
pub fn hide_faded(
    camera: Query<&Transform, With<viewer::MainCamera>>,
    game: Option<Res<crate::Game>>,
    pending: Option<Res<crate::area_stream::PendingPropMaterials>>,
    mut blades: Query<(&bevy::camera::primitives::Aabb, &GrassMesh, &mut Visibility)>,
    mut scattered: Query<(&ScatterChunk, &mut Visibility), Without<GrassMesh>>,
) {
    let (Ok(cam), Some(game)) = (camera.single(), game) else {
        return;
    };
    let hide_outdoor = pending.as_deref().is_some_and(|p| p.hide_outdoor);
    let shown = |near: bool| {
        if near && !hide_outdoor {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        }
    };
    let reach = reach(&game.menu.gameplay.graphics);
    for (chunk, mut visibility) in &mut scattered {
        visibility.set_if_neq(shown(chunk.distance(cam.translation) <= reach));
    }
    let gone = batch_reaches(reach).map(|batch| sinks_between(batch).1);
    for (aabb, mesh, mut visibility) in &mut blades {
        // The shader measures along the ground too.
        let gap = (Vec3::from(aabb.center) - cam.translation).abs() - Vec3::from(aabb.half_extents);
        let distance = Vec2::new(gap.x, gap.z).max(Vec2::ZERO).length();
        visibility.set_if_neq(shown(distance <= gone[mesh.last_batch]));
    }
}

/// A character that can bend the grass this frame.
#[derive(Clone, Copy, Debug)]
struct Walker {
    who: Entity,
    feet: Vec3,
    /// How far it bends the grass, in metres.
    radius: f32,
    /// How far it is from the camera, in metres.
    away: f32,
}

/// One bend in the grass, which grows and goes over time.
#[derive(Clone, Copy, Debug)]
struct Bender {
    /// Its character. `None` once that is gone, and the bend only fades.
    who: Option<Entity>,
    feet: Vec3,
    /// From the end of the path behind the character to its feet.
    path: Vec3,
    radius: f32,
    /// From 0 to 1, in even steps over time.
    grown: f32,
}

/// The bends in the grass, for [`bend`].
#[derive(Default)]
pub struct Benders {
    walkers: Vec<Walker>,
    list: Vec<Bender>,
    /// The texels the shader has. Empty while it has no bends.
    written: Vec<Vec4>,
}

/// The path behind a character that has moved by `step` in `dt` seconds. Its
/// end follows the feet and closes in on them once they stop. The length is
/// the same at any frame rate.
fn follow(path: Vec3, step: Vec3, dt: f32) -> Vec3 {
    if dt <= 0.0 {
        return (path + step).clamp_length_max(TRAIL_MAX);
    }
    let kept = (-dt / TRAIL_SECS).exp();
    let path = path * kept + step * (TRAIL_SECS / dt * (1.0 - kept));
    if path.length_squared() < 1e-6 {
        return Vec3::ZERO;
    }
    path.clamp_length_max(TRAIL_MAX)
}

impl Benders {
    /// Moves every bend `dt` seconds on. The nearest [`BENDERS`] walkers in
    /// range bend the grass. Another one is followed while its bend fades, so
    /// nothing jumps when the choice changes.
    fn update(&mut self, dt: f32) {
        self.walkers
            .sort_unstable_by(|a, b| a.away.total_cmp(&b.away).then(a.who.cmp(&b.who)));
        let chosen = self
            .walkers
            .iter()
            .take(BENDERS)
            .take_while(|w| w.away <= BENDER_RANGE)
            .count();
        for bender in &mut self.list {
            let found = bender
                .who
                .and_then(|who| self.walkers.iter().position(|w| w.who == who))
                .filter(|&at| self.walkers[at].feet.distance(bender.feet) <= JUMP);
            let mut step = Vec3::ZERO;
            if let Some(at) = found {
                let walker = &self.walkers[at];
                step = walker.feet - bender.feet;
                bender.feet = walker.feet;
                // The radius changes when an NPC becomes an enemy.
                bender.radius +=
                    (walker.radius - bender.radius) * (1.0 - (-dt / BEND_GROWS_SECS).exp());
            } else {
                bender.who = None;
            }
            bender.path = follow(bender.path, step, dt);
            bender.grown = if found.is_some_and(|at| at < chosen) {
                (bender.grown + dt / BEND_GROWS_SECS).min(1.0)
            } else {
                bender.grown - dt / BEND_GOES_SECS
            };
        }
        self.list.retain(|b| b.grown > 0.0);
        // A new bend waits for a free place, so no bend is ever cut off.
        for walker in &self.walkers[..chosen] {
            if self.list.len() >= MAX_BENDS {
                break;
            }
            if dt > 0.0 && !self.list.iter().any(|b| b.who == Some(walker.who)) {
                self.list.push(Bender {
                    who: Some(walker.who),
                    feet: walker.feet,
                    path: Vec3::ZERO,
                    radius: walker.radius,
                    grown: (dt / BEND_GROWS_SECS).min(1.0),
                });
            }
        }
    }

    /// The bends as the shader takes them.
    fn bends(&self) -> Vec<GrassBend> {
        self.list
            .iter()
            .map(|b| GrassBend {
                feet: b.feet,
                radius: b.radius,
                trail: b.feet - b.path,
                strength: b.grown * b.grown * (3.0 - 2.0 * b.grown),
            })
            .collect()
    }

    /// Forgets every bend. Returns whether the shader still has some.
    fn clear(&mut self) -> bool {
        self.list.clear();
        !std::mem::take(&mut self.written).is_empty()
    }
}

/// Tells the grass shader which characters the blades lean away from, while
/// Bending Grass is on. Runs after the bodies and the camera have moved and
/// after [`stream`].
///
/// The player, companions and enemies have a [`viewer_bodies::Body`]. The
/// other NPCs have only a [`viewer_bodies::AreaNpc`]. The character sheet's
/// copy of the player has neither.
pub fn bend(
    field: Option<Res<GrassField>>,
    camera: Query<&Transform, With<viewer::MainCamera>>,
    bodies: Query<
        (
            Entity,
            &Transform,
            &InheritedVisibility,
            Option<&viewer_bodies::Body>,
        ),
        Or<(With<viewer_bodies::Body>, With<viewer_bodies::AreaNpc>)>,
    >,
    game: Res<crate::Game>,
    time: Res<Time>,
    mut images: ResMut<Assets<Image>>,
    mut benders: Local<Benders>,
) {
    let benders = &mut *benders;
    let on = game.menu.gameplay.graphics.bending_grass;
    // A new area has a new field, and the old area's bends are not in it.
    let grows = field.is_some_and(|f| !f.is_added() && !f.loaded.is_empty());
    let (true, true, Ok(cam)) = (on, grows, camera.single()) else {
        if benders.clear() {
            write_bends(&mut images, &bend_texels(&[]));
        }
        return;
    };
    let _slow = crate::SlowSystem::new("grass::bend");
    benders.walkers.clear();
    for (who, at, shown, body) in &bodies {
        let away = at.translation.distance(cam.translation);
        // A character is followed a little past the range while its bend fades.
        if !shown.get() || away > BENDER_RANGE + 10.0 {
            continue;
        }
        let body_radius = body
            .and_then(|body| game.world.unit(body.0))
            .map_or(1.0, |unit| unit.body_radius as f32 * 0.01);
        benders.walkers.push(Walker {
            who,
            feet: at.translation,
            radius: (body_radius.max(at.scale.x) * BENDER_REACH)
                .clamp(BENDER_REACHES.0, BENDER_REACHES.1),
            away,
        });
    }
    benders.update(time.delta_secs());
    if benders.list.is_empty() {
        if benders.clear() {
            write_bends(&mut images, &bend_texels(&[]));
        }
        return;
    }
    let texels = bend_texels(&benders.bends());
    if texels != benders.written {
        write_bends(&mut images, &texels);
        benders.written = texels;
    }
}

/// Scatters and meshes every kind in one chunk of one tile.
fn build_chunk(
    tile: &PlacedTile,
    kinds: &[Kind],
    cx: usize,
    cy: usize,
    density: f32,
) -> ChunkMeshes {
    let xs = cx * CHUNK_CELLS..(cx + 1) * CHUNK_CELLS;
    let ys = cy * CHUNK_CELLS..(cy + 1) * CHUNK_CELLS;
    let mut out = Vec::new();
    let mut stalks = Vec::new();
    for (k, kind) in kinds.iter().enumerate() {
        let blades = scatter(tile, &kind.detail, xs.clone(), ys.clone(), density);
        if blades.is_empty() {
            continue;
        }
        stalks.extend(
            blades
                .iter()
                .step_by(cuts::STALK_OF)
                .map(|blade| cuts::Stalk {
                    kind: k,
                    blade: *blade,
                }),
        );
        let mut first = 0;
        for last_batch in LAST_BATCHES {
            let batches = first..=last_batch;
            first = last_batch + 1;
            let dealt = blades
                .iter()
                .enumerate()
                .map(|(n, blade)| (n % BATCHES, blade))
                .filter(|(batch, _)| batches.contains(batch));
            if let Some((mesh, aabb)) = blade_mesh(dealt, kind) {
                out.push(BladeMesh {
                    kind: k,
                    batches: GrassMesh { last_batch },
                    mesh,
                    aabb,
                });
            }
        }
    }
    ChunkMeshes {
        meshes: out,
        models: Vec::new(),
        stalks,
    }
}

impl ChunkMeshes {
    fn model_count(&self) -> usize {
        self.models.iter().map(|(_, at)| at.len()).sum()
    }
}

/// Where the scattered models of one chunk of one tile stand. Reads each
/// model it places that no chunk has placed before.
fn place_models(
    tile: &PlacedTile,
    models: &[Model],
    cx: usize,
    cy: usize,
    density: f32,
    install: &tor_vfs::Install,
) -> Vec<(usize, Vec<ScatteredModel>)> {
    let xs = cx * CHUNK_CELLS..(cx + 1) * CHUNK_CELLS;
    let ys = cy * CHUNK_CELLS..(cy + 1) * CHUNK_CELLS;
    let mut out = Vec::new();
    for (k, model) in models.iter().enumerate() {
        let placed = scatter_models(tile, &model.detail, xs.clone(), ys.clone(), density);
        if !placed.is_empty() {
            model
                .read
                .get_or_init(|| Mutex::new(Some(read_model(install, &model.detail.model))));
            out.push((k, placed));
        }
    }
    thin(&mut out, MODELS_PER_CHUNK);
    out
}

/// Leaves out models evenly until at most `most` are left.
fn thin(models: &mut Vec<(usize, Vec<ScatteredModel>)>, most: usize) {
    let total: usize = models.iter().map(|(_, at)| at.len()).sum();
    if total <= most {
        return;
    }
    let mut n = 0;
    for (_, placed) in models.iter_mut() {
        placed.retain(|_| {
            n += 1;
            n * most / total != (n - 1) * most / total
        });
    }
    models.retain(|(_, placed)| !placed.is_empty());
}

/// Reads a scattered model's finest level and its materials' textures. A
/// model that does not read has no parts, and nothing of it is drawn.
fn read_model(install: &tor_vfs::Install, path: &str) -> ReadModel {
    let file = format!(
        "/resources/{}",
        path.replace('\\', "/")
            .trim_start_matches('/')
            .to_ascii_lowercase()
    );
    let Some(bytes) = install.read(&file).and_then(Result::ok) else {
        warn!("scattered model {path} is not in the archives");
        return ReadModel::default();
    };
    let model = match fmt_swtor::gr2::read(&bytes) {
        Ok(model) => model,
        Err(e) => {
            warn!("scattered model {path}: {e:?}");
            return ReadModel::default();
        }
    };
    let levels = swtor_world::models::ModelLevels::new(
        &model,
        fmt_swtor::gr2::detail(&bytes).ok().as_ref(),
        &swtor_world::models::lod_schemas(install),
    );
    let mut read = ReadModel::default();
    let mut decoded = HashSet::new();
    for part in viewer::model::submeshes(&model) {
        let finest = levels
            .span(part.source)
            .is_some_and(|(_, (start, _))| start == 0.0);
        let Some(material) = part.material.filter(|_| finest) else {
            continue;
        };
        if decoded.insert(material.clone()) {
            read.materials
                .push(viewer::materials::decode_named_maps_with_images(
                    install, &material,
                ));
        }
        read.parts.push((part.mesh, material));
    }
    read
}

/// Gives the renderer the models the workers have read. Runs only in a frame
/// in which a built chunk waits for one.
fn take_read_models(
    field: Option<ResMut<GrassField>>,
    area: Option<ResMut<viewer::AreaMaterials>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    // The area's materials come a frame after its ground.
    let (Some(mut field), Some(mut area)) = (field, area) else {
        return;
    };
    let field = &mut *field;
    let viewer::AreaMaterials {
        install, library, ..
    } = &mut *area;
    for (model, drawn) in field.models.iter().zip(&mut field.drawn) {
        if drawn.is_some() {
            continue;
        }
        let Some(read) = model.read.get().and_then(|read| read.lock().ok()?.take()) else {
            continue;
        };
        for made in read.materials {
            library.absorb_gpu_images(made.gpu_images);
            library.absorb_with_images(vec![made.library], made.images);
        }
        let mut parts = Vec::with_capacity(read.parts.len());
        for (mut mesh, name) in read.parts {
            let Some(material) = library.named(install, &name, &mut materials, &mut images) else {
                continue;
            };
            let aabb = bevy::camera::primitives::MeshAabb::compute_aabb(&mesh);
            if aabb.is_some() {
                mesh.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
            }
            let look = if library.is_vegetation(&material) {
                Look::Vegetation
            } else if library.is_glass(&material) {
                Look::Glass
            } else if library.is_ice(&material) {
                Look::Ice
            } else if let Some(fade) = library.opacity_fade(&material) {
                Look::Fading(fade)
            } else {
                Look::Plain
            };
            parts.push(DrawnPart {
                mesh: meshes.add(mesh),
                aabb,
                material,
                look,
            });
        }
        *drawn = Some(parts);
    }
}

/// Spawns a chunk's scattered models under one parent. `None` when it has
/// none to draw.
fn spawn_models(
    commands: &mut Commands,
    field: &GrassField,
    models: &[(usize, Vec<ScatteredModel>)],
    casts_shadows: bool,
) -> Option<Entity> {
    let parts_of = |model: usize| field.drawn[model].as_deref().unwrap_or_default();
    let mut bounds: Option<(Vec3, Vec3)> = None;
    for (model, placed) in models {
        if parts_of(*model).is_empty() {
            continue;
        }
        for at in placed {
            let p = Vec3::from(at.position.to_array());
            let (min, max) = bounds.unwrap_or((p, p));
            bounds = Some((min.min(p), max.max(p)));
        }
    }
    let (min, max) = bounds?;
    let mut parent = commands.spawn((
        ScatterChunk { min, max },
        Transform::IDENTITY,
        Visibility::Inherited,
    ));
    parent.with_children(|chunk| {
        for (model, placed) in models {
            for part in parts_of(*model) {
                for at in placed {
                    let mut entity = chunk.spawn((
                        Mesh3d(part.mesh.clone()),
                        MeshMaterial3d(part.material.clone()),
                        Transform {
                            translation: Vec3::from(at.position.to_array()),
                            rotation: Quat::from_array(at.turn.to_xyzw()),
                            scale: Vec3::from(at.scale),
                        },
                        viewer::uber::RoomLighting(field.ramp.clone()),
                    ));
                    if !casts_shadows {
                        entity.insert(bevy::light::NotShadowCaster);
                    }
                    if let Some(aabb) = part.aabb {
                        entity.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                    }
                    match part.look {
                        Look::Plain => {}
                        Look::Vegetation => {
                            entity.insert(viewer::vegetation::VegetationMesh);
                        }
                        Look::Glass => {
                            entity.insert(viewer::glass::GlassMesh);
                        }
                        Look::Ice => {
                            entity.insert(viewer::ice::IceMesh);
                        }
                        Look::Fading(fade) => {
                            entity.insert(viewer::opacity_fade::OpacityFadeMesh(fade));
                        }
                    }
                }
            }
        }
    });
    Some(parent.id())
}

/// One mesh of blades, each with the number of its batch, laid out for
/// `grass.wgsl`. `None` when there are no blades.
fn blade_mesh<'a>(
    blades: impl Iterator<Item = (usize, &'a Blade)>,
    kind: &Kind,
) -> Option<(Mesh, bevy::camera::primitives::Aabb)> {
    let mut feet = Vec::new();
    let mut corners = Vec::new();
    let mut sheet = Vec::new();
    let mut ground = Vec::new();
    let mut tints = Vec::new();
    let mut indices = Vec::new();
    let mut min_pt = Vec3::splat(f32::INFINITY);
    let mut max_pt = Vec3::splat(f32::NEG_INFINITY);
    let (cols, rows) = (kind.detail.cells.0.max(1), kind.detail.cells.1.max(1));
    let share = |n: u32, of: u32| (n as f32 / of as f32 * 65535.0).round() as u16;
    for (batch, b) in blades {
        let half = b.width * 0.5;
        let (bottom, top) = (-b.sunk, b.height - b.sunk);
        let (col, row) = (b.cell % cols, (b.cell / cols) % rows);
        let (mut u0, mut u1) = (share(col, cols), share(col + 1, cols));
        if b.flip {
            std::mem::swap(&mut u0, &mut u1);
        }
        let (v_top, v_bottom) = (share(row, rows), share(row + 1, rows));
        let [x, y, z] = b.normal.to_array().map(|c| (c * 127.0).round() as i8);
        let [red, green, blue] = b.colour;
        let foot = Vec3::from(b.foot.to_array());
        let base = feet.len() as u32;
        feet.extend([foot.to_array(); 4]);
        corners.extend([[-half, bottom], [half, bottom], [half, top], [-half, top]]);
        sheet.extend([[u0, v_bottom], [u1, v_bottom], [u1, v_top], [u0, v_top]]);
        ground.extend([[x, y, z, 0]; 4]);
        tints.extend([[red, green, blue, batch as u8]; 4]);
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        // The card turns around its foot, so it needs its width every way.
        min_pt = min_pt.min(foot + Vec3::new(-half, bottom, -half));
        max_pt = max_pt.max(foot + Vec3::new(half, top, half));
    }
    if feet.is_empty() {
        return None;
    }
    let mesh = card_mesh(
        Cards {
            feet,
            corners,
            sheet,
            ground,
            tints,
            indices,
        },
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    let aabb = bevy::camera::primitives::Aabb::from_min_max(min_pt, max_pt);
    Some((mesh, aabb))
}

/// What the corners of some cards hold, as `grass.wgsl` reads it.
#[derive(Default)]
struct Cards {
    feet: Vec<[f32; 3]>,
    corners: Vec<[f32; 2]>,
    sheet: Vec<[u16; 2]>,
    ground: Vec<[i8; 4]>,
    tints: Vec<[u8; 4]>,
    indices: Vec<u32>,
}

/// The mesh of some cards.
fn card_mesh(cards: Cards, usages: bevy::asset::RenderAssetUsages) -> Mesh {
    let Cards {
        feet,
        corners,
        sheet,
        ground,
        tints,
        indices,
    } = cards;
    let indices = if feet.len() <= usize::from(u16::MAX) {
        bevy::mesh::Indices::U16(indices.into_iter().map(|i| i as u16).collect())
    } else {
        bevy::mesh::Indices::U32(indices)
    };
    let mut mesh = Mesh::new(
        bevy::render::render_resource::PrimitiveTopology::TriangleList,
        usages,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, feet);
    mesh.insert_attribute(viewer::grass::ATTRIBUTE_CORNER, corners);
    mesh.insert_attribute(
        viewer::grass::ATTRIBUTE_SHEET,
        VertexAttributeValues::Unorm16x2(sheet),
    );
    mesh.insert_attribute(
        viewer::grass::ATTRIBUTE_GROUND,
        VertexAttributeValues::Snorm8x4(ground),
    );
    mesh.insert_attribute(
        viewer::grass::ATTRIBUTE_TINT,
        VertexAttributeValues::Unorm8x4(tints),
    );
    mesh.insert_indices(indices);
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::hms::{Field, Tile};
    use swtor_world::detail::{ModelTurn, Placement, Tint};

    const PLACEMENT: Placement = Placement {
        density: 6.0,
        noise_frequency: 0.1,
        size: 100.0,
        thin_paint_loss: 0.0,
        size_variation: 0.0,
    };

    /// Level ground 32 m wide with grass everywhere.
    pub(super) fn flat_tile(height: f32) -> PlacedTile {
        let width = 17;
        let depth = 17;
        let tile = Tile {
            samples: Vec::new(),
            triangles: Vec::new(),
            lod_triangles: Vec::new(),
            layers: 0,
            lowest: 0.0,
            unknown: 0,
            field: Some(Field {
                flags: 0,
                width,
                depth,
                holes: None,
                heights: vec![height; width * depth],
                layers: Vec::new(),
                weights: Vec::new(),
                colours: None,
                detail: vec![(1, vec![255; width * depth])],
            }),
        };
        PlacedTile {
            room: String::new(),
            instance: 0,
            asset: String::new(),
            position: [0.0, 0.0, 0.0],
            turn: swtor_world::spawners::placement_turn([0.0, 0.0, 0.0]),
            scale: [1.0, 1.0, 1.0],
            tile,
        }
    }

    pub(super) fn test_kind() -> Kind {
        Kind {
            detail: BillboardKind {
                id: 1,
                name: "test".to_string(),
                diffuse: None,
                cells: (1, 1),
                narrow: false,
                placement: PLACEMENT,
                tint: Tint {
                    hue: [30.0, 0.0],
                    saturation: [40.0, 0.0],
                    lightness: [60.0, 0.0],
                },
                vegetation_params: ([0.5, 100.0, 1.0, 0.3], [1.0, 1.0, 1.0, 0.0]),
            },
            texture: Handle::default(),
        }
    }

    fn test_field() -> (GrassField, ChunkKey) {
        let (placed, kind) = (flat_tile(0.0), test_kind());
        let key: ChunkKey = (0, 0, 0);
        let centre = Vec2::new(8.0, 8.0);
        let mut centres_map = HashMap::new();
        centres_map.insert(key, centre);
        let field = GrassField {
            tiles: Arc::new(vec![placed]),
            kinds: Arc::new(vec![kind]),
            materials: Vec::new(),
            install: None,
            models: Arc::new(Vec::new()),
            drawn: Vec::new(),
            waiting: Vec::new(),
            centres: vec![(key, centre)],
            centres_map,
            loaded: HashMap::new(),
            pending: HashMap::new(),
            ramp: viewer::uber::SwtorRoomHandle::default(),
            empty: HashSet::new(),
            stalks: HashMap::new(),
            built_density: 1.0,
        };
        (field, key)
    }

    fn test_app(field: GrassField, cam_x: f32) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        app.init_asset::<Mesh>();
        app.init_asset::<GrassMaterial>();
        let mut game = crate::config::new_game(true);
        game.menu.gameplay.graphics.grass_quality = input::options::GRASS_QUALITY.len() - 1;
        game.menu.gameplay.graphics.grass_distance = 100;
        let built_density = density(&game.menu.gameplay.graphics);
        let mut field = field;
        field.built_density = built_density;
        app.insert_resource(game);
        app.insert_resource(field);
        app.world_mut()
            .spawn((viewer::MainCamera, Transform::from_xyz(cam_x, 0.0, 8.0)));
        app.add_systems(Update, stream);
        app
    }

    fn step_until_idle(app: &mut App) {
        for _ in 0..200 {
            app.update();
            if app.world().resource::<GrassField>().pending.is_empty() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("grass build task did not finish in time");
    }

    fn move_camera(app: &mut App, x: f32) {
        let mut q = app
            .world_mut()
            .query_filtered::<&mut Transform, With<viewer::MainCamera>>();
        q.single_mut(app.world_mut()).unwrap().translation.x = x;
        app.update();
    }

    /// What one blade's four corners hold: feet, corners, places in the
    /// sheet, ground normals and tints.
    type Card = (
        Vec<[f32; 3]>,
        Vec<[f32; 2]>,
        Vec<[u16; 2]>,
        Vec<[i8; 4]>,
        Vec<[u8; 4]>,
    );

    fn cards(mesh: &Mesh) -> Vec<Card> {
        let (
            Some(VertexAttributeValues::Float32x3(feet)),
            Some(VertexAttributeValues::Float32x2(corners)),
            Some(VertexAttributeValues::Unorm16x2(sheet)),
            Some(VertexAttributeValues::Snorm8x4(ground)),
            Some(VertexAttributeValues::Unorm8x4(tints)),
        ) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.attribute(viewer::grass::ATTRIBUTE_CORNER),
            mesh.attribute(viewer::grass::ATTRIBUTE_SHEET),
            mesh.attribute(viewer::grass::ATTRIBUTE_GROUND),
            mesh.attribute(viewer::grass::ATTRIBUTE_TINT),
        )
        else {
            panic!("grass attributes have other formats");
        };
        assert_eq!(feet.len() % 4, 0);
        assert_eq!(mesh.indices().unwrap().len(), feet.len() / 4 * 6);
        (0..feet.len())
            .step_by(4)
            .map(|i| {
                let of = i..i + 4;
                (
                    feet[of.clone()].to_vec(),
                    corners[of.clone()].to_vec(),
                    sheet[of.clone()].to_vec(),
                    ground[of.clone()].to_vec(),
                    tints[of].to_vec(),
                )
            })
            .collect()
    }

    #[test]
    fn each_mesh_hides_once_its_last_batch_is_gone() {
        let mut app = App::new();
        // The reach is 100 m, so the batches are gone at 29, 38, 54, 75 and 94 m.
        let mut game = crate::config::new_game(true);
        game.menu.gameplay.graphics.grass_distance = 100;
        app.insert_resource(game);
        app.add_systems(Update, hide_faded);
        app.world_mut()
            .spawn((viewer::MainCamera, Transform::default()));
        // The nearest blade stands 10 m along x.
        let meshes = LAST_BATCHES.map(|last_batch| {
            app.world_mut()
                .spawn((
                    bevy::camera::primitives::Aabb::from_min_max(
                        Vec3::new(10.0, 0.0, -16.0),
                        Vec3::new(42.0, 1.0, 16.0),
                    ),
                    GrassMesh { last_batch },
                    Visibility::default(),
                ))
                .id()
        });
        for (x, shown) in [
            (20.0, 3),
            (-27.0, 3),
            (-29.0, 2),
            (-64.0, 2),
            (-66.0, 1),
            (-83.0, 1),
            (-85.0, 0),
            (0.0, 3),
        ] {
            move_camera(&mut app, x);
            for (n, mesh) in meshes.iter().enumerate() {
                let hidden = *app.world().get::<Visibility>(*mesh).unwrap() == Visibility::Hidden;
                // The meshes are in order of their reach.
                assert_eq!(hidden, n < 3 - shown, "mesh {n}, camera at x = {x}");
            }
        }
    }

    #[test]
    fn the_meshes_of_a_chunk_hold_every_blade_once() {
        let (field, _) = test_field();
        let kind = &field.kinds[0].detail;
        let blades = scatter(&field.tiles[0], kind, 0..16, 0..16, 1.0);
        let built = build_chunk(&field.tiles[0], &field.kinds, 0, 0, 1.0);
        assert_eq!(built.meshes.len(), LAST_BATCHES.len());
        let mut feet = Vec::new();
        let mut counts = [0usize; BATCHES];
        for made in &built.meshes {
            let (min, max) = (made.aabb.min(), made.aabb.max());
            for (at, corners, _, _, tints) in cards(&made.mesh) {
                let batch = usize::from(tints[0][3]);
                assert!(batch <= made.batches.last_batch);
                assert!(batch + 2 > made.batches.last_batch);
                counts[batch] += 1;
                assert!(at.iter().all(|foot| *foot == at[0]));
                // The box holds the card whichever way it faces.
                for [side, up] in corners {
                    for turned in [Vec3::X * side, Vec3::Z * side] {
                        let p = Vec3A::from(Vec3::from(at[0]) + turned + Vec3::Y * up);
                        assert!(p.cmpge(min - 1e-3).all() && p.cmple(max + 1e-3).all());
                    }
                }
                feet.push(at[0]);
            }
        }
        let most = counts.iter().max().unwrap();
        assert!(most - counts.iter().min().unwrap() <= 1, "{counts:?}");
        let mut wanted: Vec<_> = blades.iter().map(|b| b.foot.to_array()).collect();
        wanted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        feet.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!(!wanted.is_empty());
        assert_eq!(feet, wanted);
    }

    #[test]
    fn a_card_has_its_kinds_colour_and_size_all_over() {
        let (field, _) = test_field();
        let kind = &field.kinds[0];
        let built = build_chunk(&field.tiles[0], &field.kinds, 0, 0, 1.0);
        let [r, g, b] = kind.detail.tint.colour(0.0);
        // Its size is (100 + 32) / 2400 game units. A card is two sizes tall
        // and wide, and a tenth of a size of it is under the ground.
        let size = 132.0 / 2400.0 * 10.0;
        for (_, corners, sheet, ground, tints) in cards(&built.meshes[0].mesh) {
            assert!(tints.iter().all(|t| t[..3] == [r, g, b]), "no darker roots");
            assert!(ground.iter().all(|n| *n == [0, 127, 0, 0]), "flat ground");
            let wanted = [[-1.0, -0.1], [1.0, -0.1], [1.0, 1.9], [-1.0, 1.9]];
            for (corner, wanted) in corners.iter().zip(wanted) {
                assert!((corner[0] - wanted[0] * size).abs() < 1e-4);
                assert!((corner[1] - wanted[1] * size).abs() < 1e-4);
            }
            // The one sprite covers the sheet, upright and maybe mirrored.
            assert_eq!([sheet[0][1], sheet[2][1]], [65535, 0]);
            assert_eq!(sheet[0][0], sheet[3][0]);
            assert_eq!(sheet[0][0].abs_diff(sheet[1][0]), 65535);
        }
    }

    #[test]
    fn a_new_reach_changes_the_materials_in_place() {
        let (field, _) = test_field();
        let mut app = test_app(field, 18.0);
        step_until_idle(&mut app);
        let look = |app: &App| {
            let handles = app.world().resource::<GrassField>().materials.clone();
            assert_eq!(handles.len(), 1);
            let materials = app.world().resource::<Assets<GrassMaterial>>();
            (
                handles[0].clone(),
                format!("{:?}", materials.get(&handles[0]).unwrap()),
            )
        };
        let before = look(&app);
        app.world_mut()
            .resource_mut::<crate::Game>()
            .menu
            .gameplay
            .graphics
            .grass_distance = 60;
        app.update();
        let after = look(&app);
        assert_eq!(before.0, after.0);
        assert_ne!(before.1, after.1);
    }

    fn walker(n: u32, x: f32) -> Walker {
        Walker {
            who: Entity::from_raw_u32(n).unwrap(),
            feet: Vec3::new(x, 0.0, 0.0),
            radius: 1.0,
            away: x.abs(),
        }
    }

    fn step(benders: &mut Benders, walkers: &[Walker], dt: f32) {
        benders.walkers = walkers.to_vec();
        benders.update(dt);
    }

    #[test]
    fn the_nearest_characters_bend_the_grass() {
        let mut benders = Benders::default();
        // The nearest come last, and a few are out of range.
        let mut walkers: Vec<_> = (1..=60).rev().map(|n| walker(n, n as f32)).collect();
        for _ in 0..60 {
            step(&mut benders, &walkers, 0.05);
        }
        let mut near: Vec<_> = benders.list.iter().map(|b| b.feet.x as usize).collect();
        near.sort_unstable();
        assert_eq!(near, (1..=BENDERS).collect::<Vec<_>>());
        assert!(benders.list.iter().all(|b| b.grown == 1.0));
        // The ones out of range bend nothing, even with places left.
        walkers.retain(|w| w.away > BENDER_RANGE);
        for _ in 0..60 {
            step(&mut benders, &walkers, 0.05);
        }
        assert!(benders.list.is_empty());
    }

    #[test]
    fn no_bend_appears_or_goes_at_once() {
        let mut benders = Benders::default();
        let dt = 1.0 / 60.0;
        let group = |from: u32, x: f32| -> Vec<Walker> {
            (0..BENDERS as u32).map(|n| walker(from + n, x)).collect()
        };
        let first = group(1, 5.0);
        let all = [first.clone(), group(100, 1.0)].concat();
        let moved = group(1, 30.0);
        // Others take the places, then everyone is gone, then the first ones
        // are back, and then they are put somewhere else.
        let phases: [&[Walker]; 6] = [&first, &all, &[], &first, &moved, &[]];
        let most = dt / BEND_GROWS_SECS + 1e-4;
        let grown_at = |list: &[Bender], feet: Vec3| {
            let there = list.iter().filter(|b| b.feet == feet);
            there.map(|b| b.grown).fold(0.0, f32::max)
        };
        let mut before: Vec<Bender> = Vec::new();
        for walkers in phases {
            for _ in 0..90 {
                step(&mut benders, walkers, dt);
                assert!(benders.list.len() <= MAX_BENDS);
                for x in [1.0, 5.0, 30.0] {
                    let feet = Vec3::X * x;
                    let change = grown_at(&benders.list, feet) - grown_at(&before, feet);
                    assert!(change.abs() <= most, "{change} at {x}");
                }
                before.clone_from(&benders.list);
            }
        }
        assert!(benders.list.is_empty());
    }

    #[test]
    fn a_path_is_as_long_at_every_frame_rate() {
        // Two seconds at 6 m/s, and then about a quarter of a second at rest.
        let run = |fps: usize| {
            let mut benders = Benders::default();
            let dt = 1.0 / fps as f32;
            let mut moving = 0.0;
            for n in 0..fps * 9 / 4 {
                let x = n.min(fps * 2) as f32 * dt * 6.0;
                step(&mut benders, &[walker(1, x)], dt);
                if n == fps * 2 {
                    moving = benders.list[0].path.x;
                }
            }
            (moving, benders.list[0].path.x)
        };
        let (moving, resting) = run(240);
        assert!((moving - 6.0 * TRAIL_SECS).abs() < 0.1, "{moving}");
        assert!(resting > 0.5 && resting < moving * 0.7, "{resting}");
        for fps in [20, 60, 144] {
            let (m, r) = run(fps);
            assert!((m - moving).abs() < 0.05, "{fps}: {m}");
            // The last frame ends up to 50 ms earlier.
            assert!((r - resting).abs() < 0.25, "{fps}: {r}");
        }
        // A pause keeps the path, and a character at rest loses it.
        let mut path = Vec3::X * moving;
        assert_eq!(follow(path, Vec3::ZERO, 0.0), path);
        for _ in 0..600 {
            path = follow(path, Vec3::ZERO, 1.0 / 60.0);
        }
        assert_eq!(path, Vec3::ZERO);
        let long = follow(Vec3::X * TRAIL_MAX, Vec3::X * JUMP, 0.01);
        assert!(long.length() <= TRAIL_MAX + 1e-3);
    }

    /// How often an image has been written.
    #[derive(Resource, Default)]
    struct Writes(usize);

    fn count_writes(mut events: MessageReader<AssetEvent<Image>>, mut writes: ResMut<Writes>) {
        let written = |e: &&AssetEvent<Image>| matches!(e, AssetEvent::Modified { .. });
        writes.0 += events.read().filter(written).count();
    }

    /// Lets `frames` frames of 50 ms pass. Returns how many bends the shader
    /// has then, and how often its image was written in that time.
    fn frames_pass(app: &mut App, frames: usize) -> (f32, usize) {
        app.world_mut().resource_mut::<Writes>().0 = 0;
        for _ in 0..frames {
            app.update();
        }
        let images = app.world().resource::<Assets<Image>>();
        let data = images.get(&viewer::grass::BENDS).unwrap().data.as_ref();
        let count = f32::from_le_bytes(data.unwrap()[..4].try_into().unwrap());
        (count, app.world().resource::<Writes>().0)
    }

    fn set_bending(app: &mut App, on: bool) {
        let mut game = app.world_mut().resource_mut::<crate::Game>();
        game.menu.gameplay.graphics.bending_grass = on;
    }

    #[test]
    fn only_shown_characters_bend_the_grass_and_only_while_it_is_on() {
        let (mut field, key) = test_field();
        field.loaded.insert(key, Vec::new());
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        app.init_asset::<Image>();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(50),
        ));
        app.insert_resource(crate::config::new_game(true));
        app.insert_resource(field);
        app.init_resource::<Writes>();
        app.add_systems(Update, bend);
        app.add_systems(Last, count_writes);
        app.world_mut()
            .resource_mut::<Assets<Image>>()
            .insert(&viewer::grass::BENDS, viewer::grass::bend_image())
            .unwrap();
        app.world_mut()
            .spawn((viewer::MainCamera, Transform::default()));
        let npc = app
            .world_mut()
            .spawn((
                viewer_bodies::AreaNpc,
                Transform::from_xyz(3.0, 0.0, 0.0),
                InheritedVisibility::VISIBLE,
            ))
            .id();
        // The setting is off to begin with, and nothing is uploaded.
        assert!(!input::options::Graphics::default().bending_grass);
        set_bending(&mut app, false);
        assert_eq!(frames_pass(&mut app, 5), (0.0, 0));
        set_bending(&mut app, true);
        assert_eq!(frames_pass(&mut app, 10).0, 1.0);
        // A character that stands still needs no more uploads.
        assert_eq!(frames_pass(&mut app, 5), (1.0, 0));
        // Hidden, it bends nothing once the grass has straightened.
        app.world_mut()
            .entity_mut(npc)
            .insert(InheritedVisibility::HIDDEN);
        assert_eq!(frames_pass(&mut app, 3).0, 1.0);
        assert_eq!(frames_pass(&mut app, 20).0, 0.0);
        assert_eq!(frames_pass(&mut app, 5), (0.0, 0));
        app.world_mut()
            .entity_mut(npc)
            .insert(InheritedVisibility::VISIBLE);
        assert_eq!(frames_pass(&mut app, 5).0, 1.0);
        // Turning it off straightens everything with one last upload.
        set_bending(&mut app, false);
        assert_eq!(frames_pass(&mut app, 5), (0.0, 1));
        set_bending(&mut app, true);
        assert_eq!(frames_pass(&mut app, 5).0, 1.0);
        // So does leaving the area.
        app.world_mut().remove_resource::<GrassField>();
        assert_eq!(frames_pass(&mut app, 5), (0.0, 1));
    }

    #[test]
    fn a_full_chunk_leaves_models_out_evenly() {
        let at = |n: usize| ScatteredModel {
            position: fmt_swtor::math::V3::new(n as f32, 0.0, 0.0),
            turn: fmt_swtor::math::Quat::IDENTITY,
            scale: [1.0; 3],
        };
        let mut models = vec![(0, (0..300).map(at).collect()), (2, vec![at(0); 100])];
        thin(&mut models, 400);
        assert_eq!((models[0].1.len(), models[1].1.len()), (300, 100));
        thin(&mut models, 100);
        assert_eq!((models[0].1.len(), models[1].1.len()), (75, 25));
        for pair in models[0].1.windows(2) {
            assert_eq!(pair[1].position.x - pair[0].position.x, 4.0);
        }
    }

    #[test]
    fn scattered_models_share_a_mesh_and_hide_past_the_reach() {
        let (mut field, key) = test_field();
        let tiles = Arc::get_mut(&mut field.tiles).unwrap();
        tiles[0].tile.field.as_mut().unwrap().detail = vec![(32, vec![255; 17 * 17])];
        let detail = ModelKind {
            id: 32,
            model: String::new(),
            placement: PLACEMENT,
            follows_ground: false,
            turn: ModelTurn::Upright,
        };
        let placed = scatter_models(&field.tiles[0], &detail, 0..16, 0..16, 1.0);
        let count = placed.len();
        assert!(count > 200 && count <= 256);
        field.models = Arc::new(vec![Model {
            detail,
            read: Default::default(),
        }]);
        field.waiting.push((
            key,
            ChunkMeshes {
                stalks: Vec::new(),
                meshes: Vec::new(),
                models: vec![(0, placed)],
            },
        ));
        let mesh = Handle::<Mesh>::default();
        field.drawn = vec![Some(vec![DrawnPart {
            mesh: mesh.clone(),
            aabb: None,
            material: Handle::default(),
            look: Look::Vegetation,
        }])];
        let mut app = test_app(field, 0.0);
        app.add_systems(Update, hide_faded.after(stream));
        app.update();

        let parent = app.world().resource::<GrassField>().loaded[&key][0];
        let children = app.world().get::<Children>(parent).unwrap().to_vec();
        assert_eq!(children.len(), count);
        for &child in &children {
            assert_eq!(app.world().get::<Mesh3d>(child).unwrap().0, mesh);
            assert!(
                app.world()
                    .get::<viewer::vegetation::VegetationMesh>(child)
                    .is_some()
            );
        }
        let casting = |app: &App| {
            let world = app.world();
            let casts = |&&c: &&Entity| world.get::<bevy::light::NotShadowCaster>(c).is_none();
            children.iter().filter(casts).count()
        };
        // The chunk reaches to x = 16 and the setting to 100 m past it.
        for (x, hidden) in [(60.0, false), (122.0, true), (30.0, false)] {
            move_camera(&mut app, x);
            let shown = app.world().get::<Visibility>(parent).unwrap();
            assert_eq!(*shown == Visibility::Hidden, hidden, "camera at x = {x}");
            assert_eq!(casting(&app), 0, "camera at x = {x}");
        }
        // Leaving takes every model away with the chunk.
        move_camera(&mut app, 400.0);
        assert!(children.iter().all(|c| app.world().get_entity(*c).is_err()));
    }

    /// The pebble the most tiles scatter reads with its material, and no
    /// chunk of its area goes over the limit once thinned.
    #[test]
    fn a_real_scattered_model_reads_and_stands_on_its_tiles() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let parsed = swtor_world::areas::ParsedArea::read(&install, "4611686358907337000").unwrap();
        let detail = swtor_world::detail::area_models(&parsed.area_bytes)
            .into_iter()
            .find(|k| k.id == 32)
            .unwrap();
        let models = vec![Model {
            detail,
            read: Default::default(),
        }];
        let (_, tiles, _) = swtor_world::terrain::area_tiles_from(&parsed).unwrap();
        let mut placed = 0;
        for tile in &tiles {
            for (cx, cy) in (0..4).flat_map(|x| (0..4).map(move |y| (x, y))) {
                let chunk = place_models(tile, &models, cx, cy, 1.0, &install);
                let count: usize = chunk.iter().map(|(_, at)| at.len()).sum();
                assert!(count <= MODELS_PER_CHUNK);
                placed += count;
            }
        }
        assert!(placed > 50_000, "{placed}");
        let read = models[0].read.get().unwrap().lock().unwrap().take();
        let read = read.unwrap();
        assert!(!read.parts.is_empty() && !read.materials.is_empty());
        let triangles: usize = read
            .parts
            .iter()
            .map(|(mesh, _)| mesh.indices().unwrap().len() / 3)
            .sum();
        assert!((1..500).contains(&triangles), "{triangles}");
    }

    #[test]
    fn moving_within_reach_keeps_chunk_loaded_without_rebuild() {
        let (field, key) = test_field();
        let mut app = test_app(field, 68.0);
        step_until_idle(&mut app);

        let old_ents = app
            .world()
            .resource::<GrassField>()
            .loaded
            .get(&key)
            .expect("chunk loaded at 60 m")
            .clone();
        assert!(!old_ents.is_empty());

        // Move closer without leaving the reach radius: entities stay intact.
        move_camera(&mut app, 38.0);
        let field = app.world().resource::<GrassField>();
        let cur_ents = field
            .loaded
            .get(&key)
            .expect("chunk must stay loaded while moving within reach");
        assert_eq!(cur_ents, &old_ents);
        assert!(field.pending.is_empty());
    }

    #[test]
    fn blades_never_cast_shadows() {
        let (field, key) = test_field();
        // High grass quality with shadows on, 10 m from the chunk's centre.
        let mut app = test_app(field, 18.0);
        app.add_systems(Update, hide_faded.after(stream));
        step_until_idle(&mut app);
        let entities = app.world().resource::<GrassField>().loaded[&key].clone();
        assert_eq!(entities.len(), LAST_BATCHES.len());
        for e in entities {
            assert!(app.world().get::<GrassMesh>(e).is_some());
            assert!(app.world().get::<bevy::light::NotShadowCaster>(e).is_some());
        }
    }

    #[test]
    fn scattered_models_cast_shadows_only_when_asked() {
        assert!(!models_cast_shadows_from(None));
        assert!(!models_cast_shadows_from(Some("0")));
        assert!(models_cast_shadows_from(Some("1")));
    }
}
