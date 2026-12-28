//! Terrain grass: the area's painted billboard detail
//! (`swtor_world::detail`), built in chunks around the camera on worker
//! threads and dropped again behind it.
//!
//! Each blade is drawn as a single 2-triangle billboard quad cut from its
//! kind's sprite sheet, with an upward normal so it shades like the ground it
//! stands on, and oriented around its foot toward the camera in XZ by
//! `vegetation_vertex.wgsl`.
//!
//! The Graphics page sets the blade count (Ground Clutter and Grass Quality)
//! and the reach (Grass Render Distance), live. `OPENHERO_GRASS_DENSITY`
//! (1 is the game's own count, 0 turns grass off for the run) and
//! `OPENHERO_GRASS_DISTANCE` (metres) override them when set.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};

use swtor_world::detail::{BillboardKind, Blade, scatter};
use swtor_world::terrain::PlacedTile;

/// Grid cells a chunk spans on a side (a tile has 63): 32 m.
const CHUNK_CELLS: usize = 16;
/// Chunks started a frame, and at most in flight at once.
const STARTS_PER_FRAME: usize = 3;
const IN_FLIGHT: usize = 6;
/// Maximum distance in metres at which near grass casts shadows when
/// `DYDShadowCastEnabled` is active.
const GRASS_SHADOW_DISTANCE: f32 = 30.0;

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
    /// A sprite cell's width over its height.
    aspect: f32,
}

/// A chunk: tile index and chunk column and row.
type ChunkKey = (usize, usize, usize);

/// The built geometry of one chunk: one mesh + precomputed AABB per kind.
struct ChunkMeshes {
    meshes: Vec<(usize, Mesh, Option<bevy::camera::primitives::Aabb>)>,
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
/// paints no billboard grass (or grass is turned off).
#[allow(clippy::too_many_arguments)]
pub fn setup(
    commands: &mut Commands,
    install: &tor_vfs::Install,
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
        let size = images
            .get(&texture)
            .map(|i| i.size())
            .unwrap_or(UVec2::new(256, 256));
        let aspect = (size.x as f32 / detail.cells.0 as f32)
            / (size.y as f32 / detail.cells.1 as f32).max(1.0);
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
        kinds.push(Kind {
            detail,
            material,
            aspect,
        });
    }
    if kinds.is_empty() {
        return None;
    }
    let mut centres = Vec::new();
    for (ti, tile) in tiles.iter().enumerate() {
        let Some(f) = &tile.tile.field else { continue };
        if !f
            .detail
            .iter()
            .any(|(id, _)| kinds.iter().any(|k| k.detail.id == *id))
        {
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
        "grass: {} kind(s) over {} chunk(s), density x{}, reach {} m",
        kinds.len(),
        centres.len(),
        density(graphics),
        reach(graphics)
    );
    let centres_map: HashMap<ChunkKey, Vec2> = centres.iter().copied().collect();
    commands.insert_resource(GrassField {
        tiles: Arc::new(tiles.to_vec()),
        kinds: Arc::new(kinds),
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
    let has_pending = !field.pending.is_empty();
    if !field_added && !moved && !reach_changed && !density_changed && !has_pending {
        return;
    }

    // A chunk is 32 m across: count its half-diagonal into the reach.
    let near = reach + 23.0;
    let far = near + 30.0;
    let near_sq = near * near;
    let far_sq = far * far;

    // Finished builds.
    scratch.done.clear();
    for (key, task) in field.pending.iter_mut() {
        if let Some(built) = block_on(poll_once(task)) {
            scratch.done.push((*key, built));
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
        let task =
            pool.spawn(async move { build_chunk(&tiles[key.0], &kinds, key.1, key.2, wanted_density) });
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
) {
    let Ok(cam) = camera.single() else { return };
    let hide_outdoor = pending.as_deref().is_some_and(|p| p.hide_outdoor);
    let dir_shadows_active =
        dir_lights.is_empty() || dir_lights.iter().any(|l| l.shadow_maps_enabled);
    let cast_shadows = dir_shadows_active
        && game
            .as_ref()
            .is_some_and(|g| grass_shadows_enabled(&g.menu.gameplay.graphics));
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
    ChunkMeshes { meshes: out }
}

/// Converts a display-space (sRGB) shade scalar to linear so Bevy's linear
/// `ATTRIBUTE_COLOR` multiply reproduces gamma-space vertex darkening after
/// `swtor_linear_to_srgb`.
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
        let half = b.height * kind.aspect * 0.5;
        let (col, row) = (b.cell % cols, (b.cell / cols) % rows);
        let (mut u0, mut u1) = (col as f32 / cols as f32, (col + 1) as f32 / cols as f32);
        if b.flip {
            std::mem::swap(&mut u0, &mut u1);
        }
        let (v_top, v_bottom) = (row as f32 / rows as f32, (row + 1) as f32 / rows as f32);
        let foot = Vec3::new(b.foot.x, b.foot.y, b.foot.z);
        let normal = b.normal.to_array();
        // The kind's brightness varies blades around white rather than
        // darkening them all: its meaning in the game's shader is not
        // known [verify].
        let shade_srgb = 0.55 + 0.45 * b.shade;
        // Darker at the root, as grass is; converted to linear so gamma-space
        // lighting sees the exact 0.75 root darkening factor.
        let shade = srgb_to_linear(shade_srgb);
        let root = srgb_to_linear(shade_srgb * 0.75);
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
        colours.extend([
            [root, root, root, 1.0],
            [root, root, root, 1.0],
            [shade, shade, shade, 1.0],
            [shade, shade, shade, 1.0],
        ]);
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
                candidates: 4,
                base_scale: 1.0,
                scale_variation: 0.0,
                scale_strength: 0.0,
                noise_frequency: 0.1,
                brightness: 1.0,
                brightness_variation: 0.0,
            },
            material: Handle::default(),
            aspect: 1.0,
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
