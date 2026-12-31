//! Finds pieces that Bevy leaves out of the picture, tries them again, and
//! says in the log what is wrong with them.
//!
//! Bevy leaves a piece out while its mesh, a texture of its material or its
//! shaders are not ready. It keeps a list of the pieces to try again, but a
//! piece can get lost from that list, and then it stays invisible until it
//! leaves the view and comes back. Once a second this module looks at every
//! piece the cameras see and puts the lost ones back.
//!
//! Each problem is logged once in a run, with the graphics card, its driver
//! and the graphics API:
//!
//! - a pipeline that could not be made,
//! - a pipeline that is still not ready after [`TELL_AFTER`],
//! - a piece that is left out for that long.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::time::{Duration, Instant};

use bevy::core_pipeline::core_3d::Opaque3d;
use bevy::pbr::{
    PendingMeshMaterialQueues, PreparedMaterial, RenderMaterialInstances, RenderMeshInstances,
    SpecializedMaterialPipelineCache, ViewKeyCache,
};
use bevy::prelude::*;
use bevy::render::camera::{DirtySpecializationSystems, DirtySpecializations, ExtractedCamera};
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::ViewBinnedRenderPhases;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor};
use bevy::render::renderer::RenderAdapterInfo;
use bevy::render::sync_world::MainEntity;
use bevy::render::view::{ExtractedView, RenderVisibleEntities};
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::shader::{ShaderCacheError, ShaderDefVal};

use crate::piece_ready::MaterialNames;

/// How often the pieces and pipelines are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// How long something may take before the log says so.
const TELL_AFTER: Duration = Duration::from_secs(5);
/// How many pieces are named in one run. One fault can leave out hundreds.
const PIECES_NAMED: usize = 40;
/// How many shader settings are named with a pipeline.
const DEFS_NAMED: usize = 40;

/// Adds the watch over pieces and pipelines. It needs
/// [`crate::piece_ready::PieceReadyPlugin`].
pub struct PieceWatchPlugin;

impl Plugin for PieceWatchPlugin {
    fn build(&self, app: &mut App) {
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(
                ExtractSchedule,
                watch.in_set(DirtySpecializationSystems::CheckForChanges),
            );
        }
    }
}

/// The graphics card, the graphics API and the driver, for the log.
pub fn graphics_card(info: &RenderAdapterInfo) -> String {
    let driver = [info.driver.trim(), info.driver_info.trim()]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let driver = if driver.is_empty() {
        "unknown"
    } else {
        driver.as_str()
    };
    format!("{} ({:?}, driver {driver})", info.name, info.backend)
}

/// The last part of a path or name. Shaders built into the program can carry
/// the folders of the machine that built it, and a look can be named after its
/// file, and neither belongs in the log.
fn plain(name: &str) -> &str {
    name.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or("unnamed")
}

/// Since when each thing has been in trouble, and what the log has said.
struct Troubles<K> {
    since: HashMap<K, Instant>,
    told: HashSet<K>,
}

impl<K> Default for Troubles<K> {
    fn default() -> Self {
        Self {
            since: HashMap::new(),
            told: HashSet::new(),
        }
    }
}

impl<K: Copy + Eq + Hash> Troubles<K> {
    /// Takes everything that is in trouble now, and gives how long each has
    /// been. What is not among it any more is forgotten.
    fn now(&mut self, things: impl IntoIterator<Item = K>, now: Instant) -> Vec<(K, Duration)> {
        let mut since = HashMap::new();
        let mut waited = vec![];
        for thing in things {
            if since.contains_key(&thing) {
                continue;
            }
            let first = self.since.get(&thing).copied().unwrap_or(now);
            since.insert(thing, first);
            waited.push((thing, now.saturating_duration_since(first)));
        }
        self.since = since;
        waited
    }

    /// Whether the log should name `thing` now. True once in a run.
    fn tell(&mut self, thing: K) -> bool {
        self.told.insert(thing)
    }
}

/// Why a piece is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftOut {
    NoMaterial,
    NoMesh,
    MaterialNotReady,
    NoPipeline,
}

impl LeftOut {
    fn reason(self) -> &'static str {
        match self {
            Self::NoMaterial => "it has no material the renderer knows",
            Self::NoMesh => "its mesh is not on the graphics card",
            Self::MaterialNotReady => {
                "its material is not ready, so a texture is missing or its bind group failed"
            }
            Self::NoPipeline => "no pipeline was made for its mesh and material",
        }
    }
}

/// Whether a piece that is left out is put back on Bevy's list. `pending` is
/// whether it is still on it. A piece that has everything it needs is only
/// tried once, because its material cannot draw its mesh and Bevy logs that
/// each time.
fn try_again(why: LeftOut, pending: bool, waited: Duration, tried: bool) -> bool {
    !pending && !waited.is_zero() && (why != LeftOut::NoPipeline || !tried)
}

#[derive(Default)]
struct Watch {
    looked: Option<Instant>,
    slow: Troubles<usize>,
    /// Pipelines seen waiting for a shader to load. Bevy tries them again
    /// every frame, so most of the time they look as if they were compiling.
    unloaded: HashMap<usize, Trouble>,
    failed: HashSet<usize>,
    pieces: Troubles<MainEntity>,
    tried: HashSet<MainEntity>,
}

/// Looks at last frame's pieces and pipelines, before this frame's are
/// collected.
fn watch(
    mut state: Local<Watch>,
    cache: Option<Res<PipelineCache>>,
    adapter: Option<Res<RenderAdapterInfo>>,
    shaders: Extract<Res<Assets<Shader>>>,
    views: Query<(&ExtractedView, &RenderVisibleEntities), With<ExtractedCamera>>,
    (keys, phases, made, pending): (
        Res<ViewKeyCache>,
        Res<ViewBinnedRenderPhases<Opaque3d>>,
        Res<SpecializedMaterialPipelineCache>,
        Res<PendingMeshMaterialQueues>,
    ),
    (instances, mesh_instances, meshes, materials): (
        Res<RenderMaterialInstances>,
        Res<RenderMeshInstances>,
        Res<RenderAssets<RenderMesh>>,
        Res<ErasedRenderAssets<PreparedMaterial>>,
    ),
    mut dirty: ResMut<DirtySpecializations>,
    names: Extract<Query<(Option<&Name>, Option<&ChildOf>)>>,
    material_names: Extract<Res<MaterialNames>>,
) {
    let now = Instant::now();
    if state
        .looked
        .is_some_and(|looked| now.saturating_duration_since(looked) < LOOK_EVERY)
    {
        return;
    }
    state.looked = Some(now);
    let state = &mut *state;
    let card = || {
        adapter
            .as_deref()
            .map_or_else(|| "unknown graphics card".into(), graphics_card)
    };
    let material_of = |entity: MainEntity| {
        instances
            .instances
            .get(&entity)
            .and_then(|instance| material_names.0.get(&instance.asset_id.type_id()))
            .copied()
            .unwrap_or("other")
    };

    // Pipelines that failed, and pipelines that take long.
    if let Some(cache) = &cache {
        let mut waiting = vec![];
        let mut failed = vec![];
        for (id, pipeline) in cache.pipelines().enumerate() {
            match trouble(&pipeline.state) {
                None => {}
                Some(Trouble::Failed) => failed.push(id),
                Some(Trouble::Compiling) => waiting.push(id),
                Some(unloaded) => {
                    state.unloaded.insert(id, unloaded);
                    waiting.push(id);
                }
            }
        }
        failed.retain(|id| state.failed.insert(*id));
        let slow: Vec<(usize, Duration)> = state
            .slow
            .now(waiting, now)
            .into_iter()
            .filter(|(id, waited)| *waited >= TELL_AFTER && state.slow.tell(*id))
            .collect();
        if !failed.is_empty() || !slow.is_empty() {
            // The first piece that needs each pipeline.
            let mut users: HashMap<usize, MainEntity> = HashMap::new();
            for (view, _) in &views {
                for (entity, pipeline) in made
                    .get(&view.retained_view_entity)
                    .into_iter()
                    .flat_map(|view| view.iter())
                {
                    users.entry(pipeline.id()).or_insert(*entity);
                }
            }
            let used_by = |id: usize| {
                users.get(&id).map_or_else(
                    || "no piece in view uses it directly".to_string(),
                    |entity| {
                        format!(
                            "used by {} with the {} material",
                            piece_name(*entity, &names),
                            material_of(*entity)
                        )
                    },
                )
            };
            for (id, pipeline) in cache.pipelines().enumerate() {
                if failed.contains(&id) {
                    error!(
                        "invisible pieces: pipeline {id} failed, {}: {}, {}, on {}",
                        Trouble::Failed.text(),
                        describe(&pipeline.descriptor, &shaders),
                        used_by(id),
                        card()
                    );
                } else if let Some((_, waited)) = slow.iter().find(|(slow, _)| *slow == id) {
                    warn!(
                        "invisible pieces: pipeline {id} not ready after {:.0} s, {}: {}, {}, on {}",
                        waited.as_secs_f32(),
                        state
                            .unloaded
                            .get(&id)
                            .copied()
                            .unwrap_or(Trouble::Compiling)
                            .text(),
                        describe(&pipeline.descriptor, &shaders),
                        used_by(id),
                        card()
                    );
                }
            }
        }
    }

    // Pieces a camera sees that have no pipeline, so Bevy does not draw them.
    let mut left_out: HashMap<MainEntity, (LeftOut, bool)> = HashMap::new();
    for (view, visible) in &views {
        let id = view.retained_view_entity;
        if !keys.contains_key(&id) || !phases.contains_key(&id) {
            continue;
        }
        let Some(seen) = visible.get::<Mesh3d>() else {
            continue;
        };
        let made = made.get(&id);
        let pending = pending.get(&id);
        for (render_entity, entity) in seen.iter_visible() {
            if made.is_some_and(|made| made.contains_key(entity)) {
                continue;
            }
            let why = match instances.instances.get(entity) {
                None => LeftOut::NoMaterial,
                Some(instance) => {
                    let mesh = mesh_instances
                        .mesh_asset_id(*entity)
                        .and_then(|mesh| meshes.get(mesh));
                    if mesh.is_none() {
                        LeftOut::NoMesh
                    } else if materials.get(instance.asset_id).is_none() {
                        LeftOut::MaterialNotReady
                    } else {
                        LeftOut::NoPipeline
                    }
                }
            };
            let on_the_list = pending
                .is_some_and(|pending| pending.current_frame.contains(&(*render_entity, *entity)));
            // In several views, the one that lost the piece counts.
            left_out
                .entry(*entity)
                .and_modify(|(_, listed)| *listed &= on_the_list)
                .or_insert((why, on_the_list));
        }
    }
    state.tried.retain(|entity| left_out.contains_key(entity));
    for (entity, waited) in state.pieces.now(left_out.keys().copied(), now) {
        let (why, pending) = left_out[&entity];
        if try_again(why, pending, waited, state.tried.contains(&entity)) {
            dirty.changed_renderables.insert(entity);
            state.tried.insert(entity);
        }
        if waited >= TELL_AFTER
            && state.pieces.told.len() < PIECES_NAMED
            && state.pieces.tell(entity)
        {
            warn!(
                "invisible pieces: {} with the {} material has been left out for {:.0} s, because {}{}, on {}",
                piece_name(entity, &names),
                material_of(entity),
                waited.as_secs_f32(),
                why.reason(),
                if state.tried.contains(&entity) {
                    " (Bevy had lost it, and it was tried again)"
                } else {
                    ""
                },
                card()
            );
        }
    }
}

/// What keeps a pipeline from being used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trouble {
    Compiling,
    ShaderNotLoaded,
    ImportNotLoaded,
    Failed,
}

impl Trouble {
    fn text(self) -> &'static str {
        match self {
            Self::Compiling => "still compiling",
            Self::ShaderNotLoaded => "its shader is not loaded",
            Self::ImportNotLoaded => "a shader it imports is not loaded",
            Self::Failed => "and Bevy's error above says why",
        }
    }
}

fn trouble(state: &CachedPipelineState) -> Option<Trouble> {
    match state {
        CachedPipelineState::Ok(_) => None,
        CachedPipelineState::Queued | CachedPipelineState::Creating(_) => Some(Trouble::Compiling),
        CachedPipelineState::Err(ShaderCacheError::ShaderNotLoaded(_)) => {
            Some(Trouble::ShaderNotLoaded)
        }
        CachedPipelineState::Err(ShaderCacheError::ShaderImportNotYetAvailable) => {
            Some(Trouble::ImportNotLoaded)
        }
        CachedPipelineState::Err(_) => Some(Trouble::Failed),
    }
}

/// A piece's name for the log: its own and its parents' names, and its entity.
fn piece_name(entity: MainEntity, names: &Query<(Option<&Name>, Option<&ChildOf>)>) -> String {
    let mut parts = vec![];
    let mut at = Some(entity.id());
    // A piece hangs a few entities below its body or its room.
    for _ in 0..16 {
        let Some((name, parent)) = at.and_then(|entity| names.get(entity).ok()) else {
            break;
        };
        if let Some(name) = name {
            parts.push(plain(name.as_str()).to_string());
        }
        at = parent.map(ChildOf::parent);
    }
    if parts.is_empty() {
        format!("piece {}", entity.id())
    } else {
        format!("piece {} ({})", entity.id(), parts.join(" of "))
    }
}

fn shader_name(shader: &Handle<Shader>, shaders: &Assets<Shader>) -> String {
    if let Some(path) = shader.path() {
        return plain(&path.to_string()).to_string();
    }
    shaders
        .get(shader)
        .map_or("a shader that is not loaded", |shader| plain(&shader.path))
        .to_string()
}

/// A pipeline's label, its shaders and the settings they were built with.
fn describe(descriptor: &PipelineDescriptor, shaders: &Assets<Shader>) -> String {
    let (label, stages) = match descriptor {
        PipelineDescriptor::RenderPipelineDescriptor(pipeline) => {
            let mut stages = vec![(&pipeline.vertex.shader, &pipeline.vertex.shader_defs)];
            if let Some(fragment) = &pipeline.fragment {
                stages.push((&fragment.shader, &fragment.shader_defs));
            }
            (pipeline.label.as_deref(), stages)
        }
        PipelineDescriptor::ComputePipelineDescriptor(pipeline) => (
            pipeline.label.as_deref(),
            vec![(&pipeline.shader, &pipeline.shader_defs)],
        ),
    };
    let names: Vec<String> = stages
        .iter()
        .map(|(shader, _)| shader_name(shader, shaders))
        .collect();
    let defs = stages.last().map_or(vec![], |(_, defs)| set_defs(defs));
    format!(
        "{}, shaders {}, settings [{}]",
        label.unwrap_or("no label"),
        names.join(" and "),
        defs.join(" ")
    )
}

fn set_defs(defs: &[ShaderDefVal]) -> Vec<String> {
    defs.iter()
        .filter_map(|def| match def {
            ShaderDefVal::Bool(name, true) => Some(name.clone()),
            ShaderDefVal::Bool(_, false) => None,
            ShaderDefVal::Int(name, value) => Some(format!("{name}={value}")),
            ShaderDefVal::UInt(name, value) => Some(format!("{name}={value}")),
        })
        .take(DEFS_NAMED)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_lost_piece_is_tried_again_until_it_is_ready() {
        // Its mesh was missing when Bevy looked, and Bevy forgot the piece.
        assert!(try_again(LeftOut::NoMesh, false, SECOND, false));
        assert!(try_again(LeftOut::NoMesh, false, 2 * SECOND, true));
        assert!(try_again(LeftOut::MaterialNotReady, false, SECOND, true));
        // Bevy still has it on its list.
        assert!(!try_again(LeftOut::NoMesh, true, SECOND, false));
        // It may be there next frame.
        assert!(!try_again(LeftOut::NoMesh, false, Duration::ZERO, false));
    }

    #[test]
    fn a_piece_its_material_cannot_draw_is_tried_again_once() {
        assert!(try_again(LeftOut::NoPipeline, false, SECOND, false));
        assert!(!try_again(LeftOut::NoPipeline, false, 2 * SECOND, true));
    }

    #[test]
    fn each_problem_is_told_once() {
        let mut troubles = Troubles::default();
        let start = Instant::now();
        let mut told = 0;
        for second in 0..30 {
            for (thing, waited) in troubles.now([7, 7], start + second * SECOND) {
                if waited >= TELL_AFTER && troubles.tell(thing) {
                    assert_eq!(second, 5);
                    told += 1;
                }
            }
        }
        assert_eq!(told, 1);
    }

    #[test]
    fn a_problem_that_goes_away_starts_over() {
        let mut troubles = Troubles::default();
        let start = Instant::now();
        troubles.now([1], start);
        troubles.now([], start + SECOND);
        assert_eq!(
            troubles.now([1], start + 9 * SECOND),
            vec![(1, Duration::ZERO)]
        );
    }

    #[test]
    fn a_pipeline_s_state_gives_its_trouble() {
        let err = |error| trouble(&CachedPipelineState::Err(error));
        assert_eq!(
            trouble(&CachedPipelineState::Queued),
            Some(Trouble::Compiling)
        );
        assert_eq!(
            err(ShaderCacheError::ShaderNotLoaded(
                AssetId::<Shader>::invalid()
            )),
            Some(Trouble::ShaderNotLoaded)
        );
        assert_eq!(
            err(ShaderCacheError::CreateShaderModule("refused".into())),
            Some(Trouble::Failed)
        );
    }

    #[test]
    fn names_keep_no_folders() {
        assert_eq!(
            plain("C:\\Users\\someone\\OpenHero\\skin.wgsl"),
            "skin.wgsl"
        );
        assert_eq!(plain("embedded://viewer/hair.wgsl"), "hair.wgsl");
        assert_eq!(plain("look:/home/someone/character.look"), "character.look");
        assert_eq!(plain("round lightsaber blade"), "round lightsaber blade");
        assert_eq!(plain(""), "unnamed");
    }
}
