//! Tells the main world whether pieces that are not shown yet could be drawn.
//!
//! Bevy only asks for a piece's shaders once a camera sees the piece, and it
//! leaves the piece out of the picture until they are compiled. This module
//! asks for them ahead of time, with the same key Bevy would use, so that the
//! pipeline Bevy looks for later is already there. It is used in three places:
//!
//! - A body's new look stays hidden until it can be drawn ([`crate::look_swap`]).
//! - The props at a place that the camera is going to jump to are ready before
//!   it does ([`PiecesAhead`]).
//! - The pieces of an area that the camera does not see yet have their shaders
//!   prepared behind the loading screen ([`WarmUp`]).

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bevy::asset::UntypedAssetId;
use bevy::camera::visibility::VisibilityRange;
use bevy::material::MaterialProperties;
use bevy::material::key::{ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{
    Material, MeshPipelineKey, PreparedMaterial, ViewKeyCache, alpha_mode_pipeline_key,
};
use bevy::prelude::*;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{CachedPipelineState, CachedRenderPipelineId, PipelineCache};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::RetainedViewEntity;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::shader::ShaderCacheError;

/// A mesh and the material it is drawn with.
pub type Piece = (AssetId<Mesh>, UntypedAssetId);

/// How long shaders of unseen pieces are asked for behind one loading screen,
/// counted from the first one.
const WARM_LIMIT: Duration = Duration::from_millis(1500);
/// How many pipelines may be compiling at once while unseen pieces are being
/// prepared. What the camera already sees comes first, and this many are the
/// most that can be left over when [`WARM_LIMIT`] is reached.
const WARM_IN_FLIGHT: usize = 16;
/// How many unseen pieces are looked at in one frame, at most.
const WARM_PIECES_PER_FRAME: usize = 512;

/// Whether the loading screen is up and waits only for the renderer. While
/// this is on, the shaders of unseen pieces are prepared.
#[derive(Resource, Default, PartialEq, Eq)]
pub struct WarmUp {
    pub on: bool,
}

/// The pieces of one body, and the camera that is going to see it.
#[derive(Clone)]
struct Ask {
    body: Entity,
    camera: Option<Entity>,
    pieces: Vec<Piece>,
    signature: u64,
}

#[derive(Default)]
struct Warm {
    pieces: Vec<Piece>,
    /// What has been asked for in this run, so that each is asked for once.
    seen: HashSet<(ErasedMaterialPipelineKey, MeshVertexBufferLayoutRef)>,
    began: Option<Instant>,
    asked: usize,
}

#[derive(Default)]
struct Shared {
    asks: Vec<Ask>,
    /// The signature of the pieces that were found ready, by body.
    ready: HashMap<Entity, u64>,
    /// Whether to prepare shaders of unseen pieces, and for which camera.
    warm_on: bool,
    warm_camera: Option<Entity>,
    warm: Warm,
}

/// Carries the questions to the render world and its answers back.
#[derive(Resource, Clone, Default)]
pub struct PieceProbe(Arc<Mutex<Shared>>);

impl PieceProbe {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether every piece `body` has now can be drawn. A body whose pieces
    /// or materials changed since the last answer is not ready.
    pub fn ready(&self, body: Entity) -> bool {
        let shared = self.lock();
        shared
            .asks
            .iter()
            .find(|ask| ask.body == body)
            .is_some_and(|ask| shared.ready.get(&body) == Some(&ask.signature))
    }

    pub(crate) fn forget_bodies(&self) {
        let mut shared = self.lock();
        shared.asks.clear();
        shared.ready.clear();
    }

    #[cfg(test)]
    pub(crate) fn answer_ready(&self, body: Entity) {
        let mut shared = self.lock();
        shared.asks.push(Ask {
            body,
            camera: None,
            pieces: vec![],
            signature: 1,
        });
        shared.ready.insert(body, 1);
    }
}

/// A number that changes when the set of pieces does, whatever their order.
fn signature(pieces: &[Piece]) -> u64 {
    let hasher = BuildHasherDefault::<DefaultHasher>::default();
    pieces.iter().fold(pieces.len() as u64, |sum, piece| {
        sum.wrapping_add(hasher.hash_one(piece))
    })
}

/// The bodies asked about this frame: which entities belong to them, and the
/// pieces found among those.
#[derive(Resource, Default)]
pub(crate) struct HeldPieces {
    /// Each body and the camera that is going to see it. Without a camera
    /// the main one counts.
    pub bodies: Vec<(Entity, Option<Entity>)>,
    /// A body, and an entity below it that has a mesh.
    pub wanted: Vec<(Entity, Entity)>,
    found: Mutex<Vec<(Entity, Piece)>>,
}

/// Pieces that come into view soon, under the name of an entity that is no
/// body, such as the camera. They are asked about like those of a body, and
/// [`PieceProbe::ready`] answers for that entity.
#[derive(Resource, Default)]
pub struct PiecesAhead(pub Option<(Entity, Vec<Entity>)>);

/// The steps that collect the pieces of the bodies asked about.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum PieceSet {
    Gather,
    Fill,
    Send,
}

/// The short name of each watched material type, for the log.
#[derive(Resource, Default)]
pub struct MaterialNames(pub HashMap<std::any::TypeId, &'static str>);

/// Adds [`PieceProbe`], and the systems on both sides of it.
pub struct PieceReadyPlugin;

impl Plugin for PieceReadyPlugin {
    fn build(&self, app: &mut App) {
        let probe = PieceProbe::default();
        app.insert_resource(probe.clone())
            .init_resource::<HeldPieces>()
            .init_resource::<PiecesAhead>()
            .init_resource::<WarmUp>()
            .init_resource::<MaterialNames>()
            .configure_sets(
                PostUpdate,
                (PieceSet::Gather, PieceSet::Fill, PieceSet::Send).chain(),
            )
            .add_systems(
                PostUpdate,
                (
                    send.run_if(asked_about_bodies),
                    send_warm_up.run_if(warming.or_else(resource_changed::<WarmUp>)),
                )
                    .in_set(PieceSet::Send),
            );
        watch_material::<StandardMaterial>(app, "standard");
        watch_material::<crate::atlas_char::AtlasCharMaterial>(app, "character atlas");
        watch_material::<crate::skin::SkinMaterial>(app, "skin");
        watch_material::<crate::eye::EyeMaterial>(app, "eye");
        watch_material::<crate::hair::HairMaterial>(app, "hair");
        watch_material::<crate::garment::GarmentMaterial>(app, "garment");
        watch_material::<crate::garment_scrolling::GarmentScrollingMaterial>(
            app,
            "scrolling garment",
        );
        watch_material::<crate::creature::CreatureMaterial>(app, "creature");
        watch_material::<crate::uber::UberMaterial>(app, "uber");
        watch_material::<crate::uber_hueable::UberHueableMaterial>(app, "hueable uber");
        watch_material::<crate::glass::GlassMaterial>(app, "glass");
        watch_material::<crate::ice::IceMaterial>(app, "ice");
        watch_material::<crate::opacity_fade::OpacityFadeMaterial>(app, "opacity fade");
        watch_material::<crate::animated_uv::AnimatedUvMaterial>(app, "animated UV");
        watch_material::<crate::animated_vfx::AnimatedVfxMaterial>(app, "animated effect");
        watch_material::<crate::hologram::HologramMaterial>(app, "hologram");
        watch_material::<crate::force_ghost::ForceGhostMaterial>(app, "Force ghost");
        watch_material::<crate::skydome::SkydomeMaterial>(app, "sky");
        watch_material::<crate::water::WaterMaterial>(app, "water");
        watch_material::<crate::vegetation::VegetationMaterial>(app, "vegetation");
        watch_material::<crate::terrain_hms::HmsTerrainMaterial>(app, "terrain");
        watch_material::<crate::terrain_splat::TerrainSplatMaterial>(app, "splat terrain");
        watch_material::<crate::grass::GrassMaterial>(app, "grass");
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .insert_resource(probe)
                .add_systems(Render, answer.run_if(asked).in_set(RenderSystems::Queue));
        }
    }
}

/// Counts pieces with the material `M` when a body is asked about, and when
/// shaders are prepared behind the loading screen.
pub fn watch_material<M: Material>(app: &mut App, name: &'static str) {
    app.world_mut()
        .get_resource_or_init::<MaterialNames>()
        .0
        .insert(std::any::TypeId::of::<M>(), name);
    app.add_systems(
        PostUpdate,
        (
            fill::<M>.run_if(asked_about_bodies),
            note_new::<M>.run_if(warming),
        )
            .in_set(PieceSet::Fill),
    );
}

fn asked_about_bodies(held: Res<HeldPieces>) -> bool {
    !held.bodies.is_empty()
}

fn warming(warm: Res<WarmUp>) -> bool {
    warm.on
}

fn fill<M: Material>(held: Res<HeldPieces>, drawn: Query<(&Mesh3d, &MeshMaterial3d<M>)>) {
    let mut found = held.found.lock().unwrap_or_else(PoisonError::into_inner);
    for (body, piece) in &held.wanted {
        if let Ok((mesh, material)) = drawn.get(*piece) {
            found.push((*body, (mesh.id(), material.id().untyped())));
        }
    }
}

fn main_camera(cameras: &Query<(Entity, &Camera), With<crate::MainCamera>>) -> Option<Entity> {
    cameras
        .iter()
        .find(|(_, camera)| camera.is_active)
        .map(|(entity, _)| entity)
}

fn send(
    mut held: ResMut<HeldPieces>,
    probe: Res<PieceProbe>,
    cameras: Query<(Entity, &Camera), With<crate::MainCamera>>,
) {
    let held = &mut *held;
    let found = std::mem::take(held.found.get_mut().unwrap_or_else(PoisonError::into_inner));
    let main = main_camera(&cameras);
    let mut shared = probe.lock();
    shared.asks = held
        .bodies
        .iter()
        .map(|(body, camera)| {
            let pieces: Vec<Piece> = found
                .iter()
                .filter(|(owner, _)| owner == body)
                .map(|(_, piece)| *piece)
                .collect();
            Ask {
                body: *body,
                camera: camera.or(main),
                signature: signature(&pieces),
                pieces,
            }
        })
        .collect();
}

/// Lists the pieces that appeared since shaders were last prepared. A piece
/// that fades with distance is left out, because its shader depends on it.
fn note_new<M: Material>(
    probe: Res<PieceProbe>,
    new: Query<(&Mesh3d, &MeshMaterial3d<M>), (Added<MeshMaterial3d<M>>, Without<VisibilityRange>)>,
) {
    if new.is_empty() {
        return;
    }
    let pieces: HashSet<Piece> = new
        .iter()
        .map(|(mesh, material)| (mesh.id(), material.id().untyped()))
        .collect();
    probe.lock().warm.pieces.extend(pieces);
}

fn send_warm_up(
    warm: Res<WarmUp>,
    probe: Res<PieceProbe>,
    cameras: Query<(Entity, &Camera), With<crate::MainCamera>>,
) {
    let mut shared = probe.lock();
    shared.warm_on = warm.on;
    shared.warm_camera = main_camera(&cameras);
}

fn asked(probe: Res<PieceProbe>) -> bool {
    let shared = probe.lock();
    !shared.asks.is_empty() || shared.warm_on || shared.warm.began.is_some()
}

/// Answers the main world's questions, and prepares shaders while the loading
/// screen is up. Meshes and materials are ready by now, and the pipelines
/// asked for here start compiling later in this frame.
fn answer(world: &mut World) {
    let Some(probe) = world.get_resource::<PieceProbe>().cloned() else {
        return;
    };
    let asks = probe.lock().asks.clone();
    if !asks.is_empty() {
        let mut ready = HashMap::new();
        for ask in asks {
            let view_key = ask.camera.and_then(|camera| view_key(world, camera));
            let mut all = !ask.pieces.is_empty();
            // Every piece is asked about, so that all the shaders compile at
            // the same time.
            for piece in &ask.pieces {
                all &= piece_ready(world, view_key, *piece);
            }
            if all {
                ready.insert(ask.body, ask.signature);
            }
        }
        probe.lock().ready = ready;
    }
    warm_up(world, &probe);
}

/// What Bevy's pipelines depend on in this camera's view. There is none while
/// the camera draws nothing.
fn view_key(world: &World, camera: Entity) -> Option<MeshPipelineKey> {
    world
        .get_resource::<ViewKeyCache>()?
        .get(&RetainedViewEntity::new(MainEntity::from(camera), None, 0))
        .copied()
}

struct PipelineAsk {
    key: MeshPipelineKey,
    layout: MeshVertexBufferLayoutRef,
    properties: Arc<MaterialProperties>,
    material: UntypedAssetId,
}

impl PipelineAsk {
    /// The same key as `specialize_material_meshes` makes in `bevy_pbr`.
    /// `None` while the mesh or a texture of the material is not on the
    /// graphics card yet.
    fn new(world: &World, view_key: MeshPipelineKey, (mesh, material): Piece) -> Option<Self> {
        let mesh = world
            .get_resource::<RenderAssets<RenderMesh>>()?
            .get(mesh)?;
        let prepared = world
            .get_resource::<ErasedRenderAssets<PreparedMaterial>>()?
            .get(material)?;
        let properties = prepared.properties.clone();
        let mut key = view_key
            | MeshPipelineKey::from_bits_retain(mesh.key_bits.bits())
            | properties
                .mesh_pipeline_key_bits
                .downcast::<MeshPipelineKey>();
        key.insert(alpha_mode_pipeline_key(
            properties.alpha_mode,
            &Msaa::from_samples(view_key.msaa_samples()),
        ));
        Some(Self {
            key,
            layout: mesh.layout.clone(),
            properties,
            material,
        })
    }

    fn erased_key(&self, key: MeshPipelineKey) -> ErasedMaterialPipelineKey {
        ErasedMaterialPipelineKey {
            type_id: self.material.type_id(),
            mesh_key: ErasedMeshPipelineKey::new(key),
            material_key: self.properties.material_key.clone(),
        }
    }

    /// Asks for the pipeline. `None` when the material has none for this mesh.
    fn pipeline(&self, world: &mut World, key: MeshPipelineKey) -> Option<CachedRenderPipelineId> {
        let specialize = self.properties.base_specialize?;
        specialize(world, self.erased_key(key), &self.layout, &self.properties).ok()
    }
}

/// Whether nothing is left to wait for: the pipeline is compiled, or it never
/// will be.
fn settled(state: &CachedPipelineState) -> bool {
    match state {
        CachedPipelineState::Ok(_) => true,
        CachedPipelineState::Err(error) => !matches!(
            error,
            ShaderCacheError::ShaderNotLoaded(_) | ShaderCacheError::ShaderImportNotYetAvailable
        ),
        CachedPipelineState::Queued | CachedPipelineState::Creating(_) => false,
    }
}

fn pipeline_settled(world: &World, id: CachedRenderPipelineId) -> bool {
    world
        .get_resource::<PipelineCache>()
        .is_none_or(|cache| settled(cache.get_render_pipeline_state(id)))
}

fn piece_ready(world: &mut World, view_key: Option<MeshPipelineKey>, piece: Piece) -> bool {
    // Without a view only the mesh and the textures can be waited for.
    let Some(ask) = PipelineAsk::new(world, view_key.unwrap_or(MeshPipelineKey::empty()), piece)
    else {
        return false;
    };
    if view_key.is_none() {
        return true;
    }
    let mut keys = vec![ask.key];
    // With motion vectors a skinned piece changes its shader on its second
    // frame, once it has an earlier pose.
    if ask.key.contains(MeshPipelineKey::MOTION_VECTOR_PREPASS)
        && ask.layout.0.contains(Mesh::ATTRIBUTE_JOINT_INDEX)
    {
        keys.push(ask.key | MeshPipelineKey::HAS_PREVIOUS_SKIN);
    }
    let mut ready = true;
    for key in keys {
        if let Some(id) = ask.pipeline(world, key) {
            ready &= pipeline_settled(world, id);
        }
    }
    ready
}

/// Asks for the shaders of unseen pieces, a few at a time.
fn warm_up(world: &mut World, probe: &PieceProbe) {
    let (on, camera, mut warm) = {
        let mut shared = probe.lock();
        (
            shared.warm_on,
            shared.warm_camera,
            std::mem::take(&mut shared.warm),
        )
    };
    if on {
        warm_step(world, camera, &mut warm);
    } else if warm.began.take().is_some() {
        info!(
            "loading screen: {} pipelines prepared for pieces out of sight, {} pieces not looked at",
            warm.asked,
            warm.pieces.len()
        );
        warm.asked = 0;
        warm.pieces.clear();
    }
    // The main world may have listed more pieces in the meantime.
    let mut shared = probe.lock();
    warm.pieces.append(&mut shared.warm.pieces);
    shared.warm = warm;
}

fn warm_step(world: &mut World, camera: Option<Entity>, warm: &mut Warm) {
    let Some(view_key) = camera.and_then(|camera| view_key(world, camera)) else {
        return;
    };
    let mut in_flight = world
        .get_resource::<PipelineCache>()
        .map_or(0, |cache| cache.waiting_pipelines().count());
    if warm.pieces.is_empty() || in_flight >= WARM_IN_FLIGHT {
        return;
    }
    if warm.began.get_or_insert_with(Instant::now).elapsed() >= WARM_LIMIT {
        return;
    }
    let mut later = vec![];
    for _ in 0..WARM_PIECES_PER_FRAME {
        if in_flight >= WARM_IN_FLIGHT {
            break;
        }
        let Some(piece) = warm.pieces.pop() else {
            break;
        };
        let Some(ask) = PipelineAsk::new(world, view_key, piece) else {
            later.push(piece);
            continue;
        };
        if !warm
            .seen
            .insert((ask.erased_key(ask.key), ask.layout.clone()))
        {
            continue;
        }
        if let Some(id) = ask.pipeline(world, ask.key)
            && !pipeline_settled(world, id)
        {
            in_flight += 1;
            warm.asked += 1;
        }
    }
    // What is not on the graphics card yet goes to the far end of the list.
    later.append(&mut warm.pieces);
    warm.pieces = later;
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::AssetIndex;

    fn piece(n: u32) -> Piece {
        (
            AssetId::from(AssetIndex::from_bits(u64::from(n))),
            AssetId::<StandardMaterial>::from(AssetIndex::from_bits(u64::from(n))).untyped(),
        )
    }

    #[test]
    fn a_signature_follows_the_pieces_and_not_their_order() {
        assert_eq!(
            signature(&[piece(1), piece(2)]),
            signature(&[piece(2), piece(1)])
        );
        assert_ne!(signature(&[piece(1), piece(2)]), signature(&[piece(1)]));
        assert_ne!(signature(&[piece(1)]), signature(&[piece(2)]));
    }

    #[test]
    fn an_answer_for_other_pieces_does_not_count() {
        let probe = PieceProbe::default();
        let body = Entity::from_bits(7);
        assert!(!probe.ready(body));
        probe.answer_ready(body);
        assert!(probe.ready(body));
        // The body got another material since the answer.
        probe.lock().asks[0].signature = 2;
        assert!(!probe.ready(body));
    }

    #[test]
    fn a_pipeline_that_cannot_compile_is_not_waited_for() {
        assert!(!settled(&CachedPipelineState::Queued));
        assert!(!settled(&CachedPipelineState::Err(
            ShaderCacheError::ShaderImportNotYetAvailable
        )));
        assert!(settled(&CachedPipelineState::Err(
            ShaderCacheError::CreateShaderModule("refused".into())
        )));
    }
}
