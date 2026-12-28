//! Terrain grass and scatter: the area's painted detail
//! (`swtor_world::detail`), built in chunks around the camera on worker
//! threads and dropped again behind it.
//!
//! Each blade is drawn as a single 2-triangle billboard quad cut from its
//! kind's sprite sheet, with an upward normal so it shades like the ground it
//! stands on, and oriented around its foot toward the camera in XZ by
//! `vegetation_vertex.wgsl`.
//!
//! Pebbles, twigs and other painted models are entities that share their
//! model's meshes and materials, so the renderer draws all of one model
//! together. A model is read when the first chunk that uses it is built.
//!
//! The Graphics page sets the blade count (Ground Clutter and Grass Quality)
//! and the reach (Grass Render Distance), live. `OPENHERO_GRASS_DENSITY`
//! (1 is the game's own count, 0 turns grass off for the run) and
//! `OPENHERO_GRASS_DISTANCE` (metres) override them when set.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};

use swtor_world::detail::{
    BillboardKind, Blade, ModelKind, ScatteredModel, scatter, scatter_models,
};
use swtor_world::terrain::PlacedTile;

/// Grid cells a chunk spans on a side (a tile has 63): 32 m.
const CHUNK_CELLS: usize = 16;
/// Chunks started a frame, and at most in flight at once.
const STARTS_PER_FRAME: usize = 3;
const IN_FLIGHT: usize = 6;
/// Maximum distance in metres at which near grass casts shadows when
/// `DYDShadowCastEnabled` is active.
const GRASS_SHADOW_DISTANCE: f32 = 30.0;
/// The most scattered models a chunk draws. At the game's own density 16 of
/// the 11,281 chunks of the four areas with the most of them hold more. Such
/// a chunk leaves some out evenly.
const MODELS_PER_CHUNK: usize = 1024;
/// Scattered models added in one frame before the next finished chunk waits.
const MODELS_PER_FRAME: usize = 1024;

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

/// `OPENHERO_GRASS_SHADOWS`, when set (`0`/`false` or `1`/`true`).
fn shadow_cast_override() -> Option<bool> {
    static VAL: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| {
        std::env::var("OPENHERO_GRASS_SHADOWS")
            .ok()
            .and_then(|v| match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => Some(true),
                "0" | "false" | "no" | "off" => Some(false),
                _ => None,
            })
    })
}

/// Whether near grass chunks cast shadows (`DYDShadowCastEnabled`): the
/// override, or enabled when shadows are on and grass quality is High.
fn grass_shadows_enabled(graphics: &input::options::Graphics) -> bool {
    shadow_cast_override().unwrap_or(graphics.shadows && graphics.grass_quality >= 2)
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
    material: Handle<StandardMaterial>,
}

/// A chunk: tile index and chunk column and row.
type ChunkKey = (usize, usize, usize);

/// The built geometry of one chunk: one mesh + precomputed AABB per kind,
/// and where each scattered model stands, by its place in
/// [`GrassField::models`].
struct ChunkMeshes {
    meshes: Vec<(usize, Mesh, Option<bevy::camera::primitives::Aabb>)>,
    models: Vec<(usize, Vec<ScatteredModel>)>,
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
    casts_shadows: bool,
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
    materials: &mut Assets<StandardMaterial>,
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
        let material = materials.add(StandardMaterial {
            base_color_texture: Some(texture),
            alpha_mode: AlphaMode::Mask(0.4),
            // Not double-sided: that would turn the back face's normal
            // down and darken half of every blade. Both faces are drawn.
            double_sided: false,
            cull_mode: None,
            perceptual_roughness: 0.95,
            reflectance: 0.05,
            ..default()
        });
        // Register gentle wind sway parameters so grass meshes carrying
        // `ATTRIBUTE_SWAY` animate in `vegetation_vertex.wgsl`.
        viewer::vegetation::register_wind(
            material.id(),
            [1.0, 1.0, 1.6, 4.0],
            [5.0, 1.0, 0.0, 0.0],
        );
        kinds.push(Kind { detail, material });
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
    game: Res<crate::Game>,
    mut fades: Query<
        &mut viewer::vegetation::VegetationDistanceFade,
        With<viewer::vegetation::VegetationMesh>,
    >,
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
    let fade_end = reach;
    let fade_start = (fade_end - 10.0).max(5.0);
    let grass_fade = viewer::vegetation::VegetationDistanceFade {
        start: fade_start,
        end: fade_end,
    };
    let mut finished_any = false;
    let shadow_dist_sq = (GRASS_SHADOW_DISTANCE + 23.0) * (GRASS_SHADOW_DISTANCE + 23.0);
    let cast_shadows = grass_shadows_enabled(&graphics);
    if reach_changed {
        for mut f in &mut fades {
            *f = grass_fade;
        }
    }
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
        let mut entities = Vec::new();
        for (kind, mesh, aabb) in built.meshes {
            let material = field.kinds[kind].material.clone();
            let mut ent = commands.spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(material),
                Transform::IDENTITY,
                Visibility::Inherited,
                viewer::vegetation::VegetationMesh,
                grass_fade,
                viewer::uber::RoomLighting(field.ramp.clone()),
            ));
            if !cast_shadows || dist_sq > shadow_dist_sq {
                ent.insert(bevy::light::NotShadowCaster);
            }
            if let Some(aabb) = aabb {
                ent.insert((aabb, bevy::camera::visibility::NoAutoAabb));
            }
            entities.push(ent.id());
        }
        let casts = cast_shadows && dist_sq <= shadow_dist_sq;
        entities.extend(spawn_models(&mut commands, &field, &built.models, casts));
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

/// Hides each grass chunk that is all past its fade distance: every blade of it
/// is invisible there, and chunks stay loaded a while behind the camera. Runs
/// after the camera has moved and before Bevy works out what is visible.
/// Also toggles `NotShadowCaster` on near grass chunks according to
/// `DYDShadowCastEnabled` (`grass_shadows_enabled`).
pub fn hide_faded(
    mut commands: Commands,
    camera: Query<&Transform, With<viewer::MainCamera>>,
    game: Option<Res<crate::Game>>,
    pending: Option<Res<crate::area_stream::PendingPropMaterials>>,
    dir_lights: Query<&DirectionalLight, Without<viewer::vegetation::VegetationMesh>>,
    mut chunks: Query<
        (
            Entity,
            &bevy::camera::primitives::Aabb,
            &viewer::vegetation::VegetationDistanceFade,
            &mut Visibility,
            Has<bevy::light::NotShadowCaster>,
        ),
        With<viewer::vegetation::VegetationMesh>,
    >,
    mut scattered: Query<
        (&mut ScatterChunk, &mut Visibility, &Children),
        Without<viewer::vegetation::VegetationMesh>,
    >,
    suppressed: Query<(), With<viewer::vegetation::FoliageShadowSuppressed>>,
) {
    let Ok(cam) = camera.single() else { return };
    let hide_outdoor = pending.as_deref().is_some_and(|p| p.hide_outdoor);
    let dir_shadows_active =
        dir_lights.is_empty() || dir_lights.iter().any(|l| l.shadow_maps_enabled);
    let cast_shadows = dir_shadows_active
        && game
            .as_ref()
            .is_some_and(|g| grass_shadows_enabled(&g.menu.gameplay.graphics));
    let model_reach = game
        .as_ref()
        .map_or(f32::INFINITY, |g| reach(&g.menu.gameplay.graphics));
    for (mut chunk, mut visibility, models) in &mut scattered {
        let dist = chunk.distance(cam.translation);
        visibility.set_if_neq(if hide_outdoor || dist > model_reach {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
        let slack = if chunk.casts_shadows { 2.0 } else { 0.0 };
        let casts = cast_shadows && dist <= GRASS_SHADOW_DISTANCE + slack;
        if casts == chunk.casts_shadows {
            continue;
        }
        chunk.casts_shadows = casts;
        for model in models.iter() {
            if !casts {
                commands.entity(model).insert(bevy::light::NotShadowCaster);
            } else if !suppressed.contains(model) {
                commands
                    .entity(model)
                    .remove::<bevy::light::NotShadowCaster>();
            }
        }
    }
    for (entity, aabb, fade, mut visibility, has_no_shadow) in &mut chunks {
        let gap = (Vec3::from(aabb.center) - cam.translation).abs() - Vec3::from(aabb.half_extents);
        let dist = gap.max(Vec3::ZERO).length();
        visibility.set_if_neq(if hide_outdoor || dist > fade.end + 1.0 {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
        if game.is_some() {
            let should_not_cast = if has_no_shadow {
                !cast_shadows || dist > GRASS_SHADOW_DISTANCE
            } else {
                !cast_shadows || dist > GRASS_SHADOW_DISTANCE + 2.0
            };
            if should_not_cast && !has_no_shadow {
                commands.entity(entity).insert(bevy::light::NotShadowCaster);
            } else if !should_not_cast && has_no_shadow {
                commands
                    .entity(entity)
                    .remove::<bevy::light::NotShadowCaster>();
            }
        }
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
    for (k, kind) in kinds.iter().enumerate() {
        let blades = scatter(tile, &kind.detail, xs.clone(), ys.clone(), density);
        if blades.is_empty() {
            continue;
        }
        let (mesh, aabb) = blade_mesh(&blades, kind);
        out.push((k, mesh, aabb));
    }
    ChunkMeshes {
        meshes: out,
        models: Vec::new(),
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
        ScatterChunk {
            min,
            max,
            casts_shadows,
        },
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

/// Converts a display-space (sRGB) colour channel to linear so Bevy's linear
/// `ATTRIBUTE_COLOR` multiply gives what the game's multiply in display space
/// gives.
fn srgb_to_linear(v: f32) -> f32 {
    let c = v.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Single 2-triangle billboard quad per blade, standing on its foot, with
/// `ATTRIBUTE_SWAY` (0.0 at roots, 1.0 at tips) for wind sway and
/// `ATTRIBUTE_FOOT` for camera-facing XZ rotation and distance culling in
/// `vegetation_vertex.wgsl`.
fn blade_mesh(blades: &[Blade], kind: &Kind) -> (Mesh, Option<bevy::camera::primitives::Aabb>) {
    let n = blades.len() * 4;
    let mut positions = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(n);
    let mut uvs = Vec::with_capacity(n);
    let mut colours = Vec::with_capacity(n);
    let mut sways = Vec::with_capacity(n);
    let mut feet = Vec::with_capacity(n);
    let mut indices = Vec::with_capacity(blades.len() * 6);
    let mut min_pt = Vec3::splat(f32::INFINITY);
    let mut max_pt = Vec3::splat(f32::NEG_INFINITY);
    let (cols, rows) = (kind.detail.cells.0.max(1), kind.detail.cells.1.max(1));
    for b in blades {
        let half = b.width * 0.5;
        let (col, row) = (b.cell % cols, (b.cell / cols) % rows);
        let (mut u0, mut u1) = (col as f32 / cols as f32, (col + 1) as f32 / cols as f32);
        if b.flip {
            std::mem::swap(&mut u0, &mut u1);
        }
        let (v_top, v_bottom) = (row as f32 / rows as f32, (row + 1) as f32 / rows as f32);
        let foot = Vec3::new(b.foot.x, b.foot.y - b.sunk, b.foot.z);
        let normal = b.normal.to_array();
        // The game's shader multiplies the texture by the colour alone.
        let [red, green, blue] = b.colour.map(|c| srgb_to_linear(f32::from(c) / 255.0));
        let side = Vec3::X * half;
        let up = Vec3::Y * b.height;
        let base = positions.len() as u32;
        let corners = [foot - side, foot + side, foot + side + up, foot - side + up];
        for p in corners {
            positions.push(p.to_array());
        }
        // Pad AABB in both X and Z so rotating the billboard around Y never
        // exceeds the chunk bounds.
        min_pt = min_pt.min(foot - Vec3::new(half, 0.0, half));
        max_pt = max_pt.max(foot + Vec3::new(half, b.height, half));
        normals.extend([normal, normal, normal, normal]);
        uvs.extend([[u0, v_bottom], [u1, v_bottom], [u1, v_top], [u0, v_top]]);
        colours.extend([[red, green, blue, 1.0]; 4]);
        sways.extend([0.0f32, 0.0, 1.0, 1.0]);
        feet.extend([[foot.x, foot.z]; 4]);
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let aabb = if positions.is_empty() {
        None
    } else {
        Some(bevy::camera::primitives::Aabb::from_min_max(min_pt, max_pt))
    };
    let mut mesh = Mesh::new(
        bevy::render::render_resource::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colours);
    mesh.insert_attribute(viewer::vegetation::ATTRIBUTE_SWAY, sways);
    mesh.insert_attribute(viewer::vegetation::ATTRIBUTE_FOOT, feet);
    if n <= u16::MAX as usize {
        let u16_indices: Vec<u16> = indices.into_iter().map(|i| i as u16).collect();
        mesh.insert_indices(bevy::mesh::Indices::U16(u16_indices));
    } else {
        mesh.insert_indices(bevy::mesh::Indices::U32(indices));
    }
    (mesh, aabb)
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

    fn test_field() -> (GrassField, ChunkKey) {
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
                heights: vec![0.0; width * depth],
                layers: Vec::new(),
                weights: Vec::new(),
                colours: None,
                detail: vec![(1, vec![255; width * depth])],
            }),
        };
        let placed = PlacedTile {
            room: String::new(),
            instance: 0,
            asset: String::new(),
            position: [0.0, 0.0, 0.0],
            turn: swtor_world::spawners::placement_turn([0.0, 0.0, 0.0]),
            scale: [1.0, 1.0, 1.0],
            tile,
        };
        let kind = Kind {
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
            },
            material: Handle::default(),
        };
        let key: ChunkKey = (0, 0, 0);
        let centre = Vec2::new(8.0, 8.0);
        let mut centres_map = HashMap::new();
        centres_map.insert(key, centre);
        let mut game_g = input::options::Graphics::default();
        let _ = &mut game_g;
        let field = GrassField {
            tiles: Arc::new(vec![placed]),
            kinds: Arc::new(vec![kind]),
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
            built_density: 1.0,
        };
        (field, key)
    }

    fn test_app(field: GrassField, cam_x: f32) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        app.init_asset::<Mesh>();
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

    #[test]
    fn a_chunk_hides_only_once_all_of_it_has_faded() {
        let mut app = App::new();
        app.add_systems(Update, hide_faded);
        let cam = app
            .world_mut()
            .spawn((viewer::MainCamera, Transform::default()))
            .id();
        // Its nearest blade stands 10 m along x.
        let chunk = app
            .world_mut()
            .spawn((
                bevy::camera::primitives::Aabb::from_min_max(
                    Vec3::new(10.0, 0.0, -16.0),
                    Vec3::new(42.0, 1.0, 16.0),
                ),
                viewer::vegetation::VegetationMesh,
                viewer::vegetation::VegetationDistanceFade {
                    start: 40.0,
                    end: 50.0,
                },
                Visibility::default(),
            ))
            .id();
        // Gaps of 0, 49.5, 50.5 (within the slack), 52 m, and back again.
        for (x, hidden) in [
            (20.0, false),
            (-39.5, false),
            (-40.5, false),
            (-42.0, true),
            (0.0, false),
        ] {
            app.world_mut()
                .get_mut::<Transform>(cam)
                .unwrap()
                .translation
                .x = x;
            app.update();
            let shown = app.world().get::<Visibility>(chunk).unwrap();
            assert_eq!(*shown == Visibility::Hidden, hidden, "camera at x = {x}");
        }
    }

    #[test]
    fn every_corner_of_a_card_is_as_far_from_its_foot() {
        let (field, _) = test_field();
        let built = build_chunk(&field.tiles[0], &field.kinds, 0, 0, 1.0);
        let (_, mesh, _) = &built.meshes[0];
        let floats = |a| mesh.attribute(a).unwrap();
        let (
            bevy::mesh::VertexAttributeValues::Float32x3(positions),
            bevy::mesh::VertexAttributeValues::Float32x2(feet),
        ) = (
            floats(Mesh::ATTRIBUTE_POSITION),
            floats(viewer::vegetation::ATTRIBUTE_FOOT),
        )
        else {
            panic!("grass attributes have other formats");
        };
        assert!(!feet.is_empty() && feet.len() == positions.len());
        assert_eq!(feet.len() % 4, 0);
        assert_eq!(mesh.indices().unwrap().len(), (feet.len() / 4) * 6);
        let reach =
            |i: usize| Vec2::new(positions[i][0], positions[i][2]).distance(Vec2::from(feet[i]));
        for i in (0..feet.len()).step_by(4) {
            assert!(reach(i) > 0.0);
            for k in 1..4 {
                assert_eq!(feet[i], feet[i + k]);
                // Well inside the vertex shader's 0.25 m slack.
                assert!((reach(i) - reach(i + k)).abs() < 0.001);
            }
        }
    }

    #[test]
    fn a_card_has_its_kinds_colour_and_size_all_over() {
        let (field, _) = test_field();
        let kind = &field.kinds[0];
        let built = build_chunk(&field.tiles[0], &field.kinds, 0, 0, 1.0);
        let (_, mesh, _) = &built.meshes[0];
        let (
            Some(bevy::mesh::VertexAttributeValues::Float32x4(colours)),
            Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)),
        ) = (
            mesh.attribute(Mesh::ATTRIBUTE_COLOR),
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
        )
        else {
            panic!("grass attributes have other formats");
        };
        let [r, g, b] = kind.detail.tint.colour(0.0);
        let linear = |c: u8| srgb_to_linear(f32::from(c) / 255.0);
        let wanted = [linear(r), linear(g), linear(b), 1.0];
        assert!(colours.iter().all(|c| *c == wanted), "no darker roots");
        // Its size is (100 + 32) / 2400 game units. A card is two sizes tall
        // and wide, and a tenth of a size of it is under the ground.
        let size = 132.0 / 2400.0 * 10.0;
        for card in positions.chunks_exact(4) {
            assert!((card[0][1] + 0.1 * size).abs() < 1e-4);
            assert!((card[2][1] - 1.9 * size).abs() < 1e-4);
            assert!((card[1][0] - card[0][0] - 2.0 * size).abs() < 1e-4);
        }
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
        assert_eq!(casting(&app), count, "near models cast shadows on High");
        // The chunk reaches to x = 16 and the setting to 100 m past it.
        for (x, hidden, shadows) in [(60.0, false, 0), (122.0, true, 0), (30.0, false, count)] {
            let mut q = app
                .world_mut()
                .query_filtered::<&mut Transform, With<viewer::MainCamera>>();
            q.single_mut(app.world_mut()).unwrap().translation.x = x;
            app.update();
            let shown = app.world().get::<Visibility>(parent).unwrap();
            assert_eq!(*shown == Visibility::Hidden, hidden, "camera at x = {x}");
            assert_eq!(casting(&app), shadows, "camera at x = {x}");
        }
        // Leaving takes every model away with the chunk.
        let mut q = app
            .world_mut()
            .query_filtered::<&mut Transform, With<viewer::MainCamera>>();
        q.single_mut(app.world_mut()).unwrap().translation.x = 400.0;
        app.update();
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
        {
            let mut q = app
                .world_mut()
                .query_filtered::<&mut Transform, With<viewer::MainCamera>>();
            let mut t = q.single_mut(app.world_mut()).unwrap();
            t.translation.x = 38.0;
        }
        app.update();
        let field = app.world().resource::<GrassField>();
        let cur_ents = field
            .loaded
            .get(&key)
            .expect("chunk must stay loaded while moving within reach");
        assert_eq!(cur_ents, &old_ents);
        assert!(field.pending.is_empty());
    }

    #[test]
    fn near_grass_casts_shadows_only_when_enabled_and_within_range() {
        let (field, key) = test_field();
        // Start close (10 m from chunk centre) with High grass quality + shadows on.
        let mut app = test_app(field, 18.0);
        app.add_systems(Update, hide_faded.after(stream));
        step_until_idle(&mut app);

        let ents = app
            .world()
            .resource::<GrassField>()
            .loaded
            .get(&key)
            .expect("chunk loaded at 10 m")
            .clone();
        for &e in &ents {
            assert!(
                app.world().get::<bevy::light::NotShadowCaster>(e).is_none(),
                "near grass should cast shadows on High when shadows are enabled"
            );
        }

        // Move beyond GRASS_SHADOW_DISTANCE (30 m from the chunk's nearest edge):
        // NotShadowCaster is added.
        {
            let mut q = app
                .world_mut()
                .query_filtered::<&mut Transform, With<viewer::MainCamera>>();
            let mut t = q.single_mut(app.world_mut()).unwrap();
            t.translation.x = 78.0;
        }
        app.update();
        for &e in &ents {
            assert!(
                app.world().get::<bevy::light::NotShadowCaster>(e).is_some(),
                "distant grass should not cast shadows"
            );
        }

        // Move back close, then disable shadows in graphics: NotShadowCaster is added.
        {
            let mut q = app
                .world_mut()
                .query_filtered::<&mut Transform, With<viewer::MainCamera>>();
            let mut t = q.single_mut(app.world_mut()).unwrap();
            t.translation.x = 18.0;
        }
        app.world_mut()
            .resource_mut::<crate::Game>()
            .menu
            .gameplay
            .graphics
            .shadows = false;
        app.update();
        for &e in &ents {
            assert!(
                app.world().get::<bevy::light::NotShadowCaster>(e).is_some(),
                "grass should not cast shadows when shadows are disabled"
            );
        }
    }

    #[test]
    fn grass_shadows_suppressed_when_dir_lights_disabled_indoors() {
        let (field, key) = test_field();
        let mut app = test_app(field, 18.0);
        app.add_systems(Update, hide_faded.after(stream));
        let sun = app
            .world_mut()
            .spawn(DirectionalLight {
                shadow_maps_enabled: true,
                ..default()
            })
            .id();
        step_until_idle(&mut app);

        let ents = app
            .world()
            .resource::<GrassField>()
            .loaded
            .get(&key)
            .expect("chunk loaded")
            .clone();
        for &e in &ents {
            assert!(app.world().get::<bevy::light::NotShadowCaster>(e).is_none());
        }

        // Entering a sealed interior disables directional sun shadows.
        app.world_mut()
            .get_mut::<DirectionalLight>(sun)
            .unwrap()
            .shadow_maps_enabled = false;
        app.update();
        for &e in &ents {
            assert!(
                app.world().get::<bevy::light::NotShadowCaster>(e).is_some(),
                "grass should not cast shadows when directional sun shadows are disabled indoors"
            );
        }
    }
}
