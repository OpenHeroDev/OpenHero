// OpenHero change: this whole file is new. Upstream draws every spot light
// shadow map again in each frame. Here a map stays as it is while the
// application says that its casters stand still.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use bevy_camera::visibility::ViewVisibility;
use bevy_core_pipeline::schedule::RootNonCameraView;
use bevy_ecs::{entity::EntityHashSet, prelude::*, schedule::ScheduleLabel, system::SystemParam};
use bevy_light::SpotLight;
use bevy_material::descriptor::CachedRenderPipelineId;
use bevy_mesh::Mesh3d;
use bevy_platform::collections::HashMap;
use bevy_render::{
    Extract,
    batching::gpu_preprocessing::GpuPreprocessingSupport,
    camera::DirtySpecializations,
    erased_render_asset::ErasedRenderAssets,
    mesh::{RenderMesh, allocator::MeshAllocator},
    render_asset::RenderAssets,
    render_resource::{PipelineCache, TextureId},
    sync_world::{MainEntity, MainEntityHashMap},
    view::{ExtractedView, RenderShadowMapVisibleEntities, RetainedViewEntity},
};

use super::{
    LightEntity, SpecializedShadowMaterialPipelineCache, SpotShadowSlot,
    get_shadow_map_visible_entities,
};
use crate::{
    PreparedMaterial, PreprocessPipelines, RenderMaterialInstances, RenderMeshInstanceFlags,
    RenderMeshInstances, prepared_material_count,
};

/// The application's word on whether the casters of a
/// [`SpotLight`] stand still, as an optional component
/// beside it.
///
/// While the number stays the same, the application promises that the light's
/// [`VisibleMeshEntities`](bevy_camera::visibility::VisibleMeshEntities) are
/// the same, that none of them moved or changed its shape, and that no mesh
/// asset of theirs changed. The renderer may then keep the shadow map of an
/// earlier frame. A number must never be used again for other casters.
///
/// The renderer itself notices a new projection, a new place in the texture
/// and new materials. The map of a light without this component is drawn in
/// every frame.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpotLightShadowRevision(pub u64);

/// How many spot light shadow maps the last frame drew, and how many it kept.
/// The main world and the render world share it.
#[derive(Resource, Clone, Default)]
pub struct SpotShadowMapCounts(Arc<[AtomicUsize; 2]>);

impl SpotShadowMapCounts {
    pub fn drawn(&self) -> usize {
        self.0[0].load(Ordering::Relaxed)
    }

    pub fn kept(&self) -> usize {
        self.0[1].load(Ordering::Relaxed)
    }

    fn set(&self, drawn: usize, kept: usize) {
        self.0[0].store(drawn, Ordering::Relaxed);
        self.0[1].store(kept, Ordering::Relaxed);
    }
}

/// The [`SpotLightShadowRevision`] of each light in this frame.
#[derive(Resource, Default)]
pub struct RenderSpotShadowRevisions(MainEntityHashMap<u64>);

pub fn extract_spot_shadow_revisions(
    mut revisions: ResMut<RenderSpotShadowRevisions>,
    lights: Extract<Query<(Entity, &SpotLightShadowRevision, &ViewVisibility), With<SpotLight>>>,
) {
    revisions.0.clear();
    revisions.0.extend(
        lights
            .iter()
            .filter(|(_, _, seen)| seen.get())
            .map(|(light, revision, _)| (MainEntity::from(light), revision.0)),
    );
}

/// Everything that a finished shadow map was drawn from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MapContents {
    revision: u64,
    slot: SpotShadowSlot,
    /// The matrices of the view, as bits.
    view: u64,
    /// The materials, meshes and pipelines of the casters.
    casters: u64,
}

/// What one pass over a layer of the texture is about to leave in it.
struct Attempt<K> {
    maps: Vec<(K, Entity, Option<MapContents>)>,
}

/// What one layer of the texture holds.
struct Layer<K> {
    /// The maps in it that are finished. They stay listed while no light uses
    /// them, because nothing draws over them.
    finished: Vec<(K, MapContents)>,
    attempt: Option<Attempt<K>>,
}

/// Decides which layers are drawn. `K` names a light.
struct KeptMaps<K> {
    layers: HashMap<u32, Layer<K>>,
}

impl<K> Default for KeptMaps<K> {
    fn default() -> Self {
        Self {
            layers: HashMap::default(),
        }
    }
}

impl<K: Copy + PartialEq> KeptMaps<K> {
    /// Takes in which views the last frame has really drawn.
    fn finish_frame(&mut self, drawn: &EntityHashSet) {
        for layer in self.layers.values_mut() {
            let Some(attempt) = layer.attempt.take() else {
                continue;
            };
            // The first pass into a layer clears all of it.
            layer.finished.clear();
            layer
                .finished
                .extend(attempt.maps.iter().filter_map(|(light, view, contents)| {
                    contents
                        .filter(|_| drawn.contains(view))
                        .map(|contents| (*light, contents))
                }));
        }
    }

    /// Whether `layer` still holds all of `maps`. Contents of `None` stand for
    /// a map that must be drawn. If the answer is no, all of them are to be
    /// drawn, since a layer is cleared as a whole.
    fn keeps(&mut self, layer: u32, maps: Vec<(K, Entity, Option<MapContents>)>) -> bool {
        let layer = self.layers.entry(layer).or_insert_with(|| Layer {
            finished: Vec::new(),
            attempt: None,
        });
        let kept = maps.iter().all(|(light, _, contents)| {
            contents.is_some_and(|contents| layer.finished.contains(&(*light, contents)))
        });
        if !kept {
            layer.attempt = Some(Attempt { maps });
        }
        kept
    }
}

/// What the view of a lamp runs in a frame that keeps its shadow map. It has no systems.
/// `Core3d` would sort every mesh for the view and build its draw commands for nothing.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeptSpotShadow;

/// The casters of one light, as they were when they were last looked at.
struct KnownCasters {
    revision: u64,
    /// [`prepared_material_count`] at that time.
    materials: u64,
    hash: Option<u64>,
}

/// Which spot light shadow maps are still good from an earlier frame.
#[derive(Resource, Default)]
pub struct SpotShadowCache {
    texture: Option<TextureId>,
    maps: KeptMaps<RetainedViewEntity>,
    casters: HashMap<RetainedViewEntity, KnownCasters>,
    /// The views that are not drawn in this frame.
    keep: EntityHashSet,
    /// The views whose pass ran in this frame. A pass has only a shared
    /// reference to the world.
    drawn: Mutex<EntityHashSet>,
}

impl SpotShadowCache {
    /// Whether the map of `view` is still good, so its pass must not run.
    pub(crate) fn keeps(&self, view: Entity) -> bool {
        self.keep.contains(&view)
    }

    /// Notes that the pass of `view` ran.
    pub(crate) fn mark_drawn(&self, view: Entity) {
        self.drawn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(view);
    }
}

/// What the look of the casters depends on besides their place.
#[derive(SystemParam)]
pub struct CasterParams<'w, 's> {
    meshes: Res<'w, RenderAssets<RenderMesh>>,
    mesh_allocator: Res<'w, MeshAllocator>,
    mesh_instances: Res<'w, RenderMeshInstances>,
    materials: Res<'w, ErasedRenderAssets<PreparedMaterial>>,
    material_instances: Res<'w, RenderMaterialInstances>,
    pipelines: Res<'w, SpecializedShadowMaterialPipelineCache>,
    pipeline_cache: Res<'w, PipelineCache>,
    visible: Query<'w, 's, &'static RenderShadowMapVisibleEntities>,
}

impl CasterParams<'_, '_> {
    /// A number for the casters of a light, or `None` while one of them cannot
    /// be drawn yet.
    fn hash(&self, light: &LightEntity, view: &ExtractedView) -> Option<u64> {
        let mut hasher = DefaultHasher::new();
        let visible = get_shadow_map_visible_entities(&self.visible, light, view);
        let Some(visible) = visible.get::<Mesh3d>() else {
            return Some(hasher.finish());
        };
        // The application doesn't know of these.
        if !visible.entities_gpu_culling.is_empty() {
            return None;
        }
        let pipelines = self.pipelines.get(&view.retained_view_entity);
        for (_, caster) in &visible.entities_cpu_culling {
            let instance = self.mesh_instances.render_mesh_queue_data(*caster)?;
            let material_id = self.material_instances.instances.get(caster)?.asset_id;
            let material = self.materials.get(material_id)?;
            if !material.properties.shadows_enabled
                || material.properties.prepass_specialize.is_none()
                || !instance
                    .flags()
                    .contains(RenderMeshInstanceFlags::SHADOW_CASTER)
            {
                continue;
            }
            let mesh_id = instance.mesh_asset_id();
            self.meshes.get(mesh_id)?;
            self.mesh_allocator.mesh_slabs(&mesh_id)?;
            let pipeline: CachedRenderPipelineId = pipelines?.get(caster)?.0;
            self.pipeline_cache.get_render_pipeline(pipeline)?;
            (caster, material_id, material.revision, mesh_id, pipeline).hash(&mut hasher);
        }
        Some(hasher.finish())
    }
}

/// Decides which spot light shadow maps this frame draws. It runs once the
/// casters are queued, and before any pass.
pub fn choose_spot_shadow_maps_to_draw(
    mut cache: ResMut<SpotShadowCache>,
    revisions: Res<RenderSpotShadowRevisions>,
    views: Query<(Entity, &LightEntity, &ExtractedView, &SpotShadowSlot)>,
    mut roots: Query<&mut RootNonCameraView>,
    casters: CasterParams,
    dirty: Res<DirtySpecializations>,
    (preprocess_pipelines, preprocessing_support): (
        Option<Res<PreprocessPipelines>>,
        Res<GpuPreprocessingSupport>,
    ),
    counts: Option<Res<SpotShadowMapCounts>>,
) {
    let cache = &mut *cache;
    let drawn = std::mem::take(
        cache
            .drawn
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner),
    );
    cache.maps.finish_frame(&drawn);
    cache.keep.clear();

    // Without its compute shaders the renderer draws no mesh at all.
    let ready = preprocess_pipelines.is_none_or(|pipelines| {
        pipelines.pipelines_are_loaded(&casters.pipeline_cache, &preprocessing_support)
    });
    let materials = prepared_material_count();
    let unchanged = dirty.changed_renderables.is_empty() && dirty.removed_renderables.is_empty();

    let mut layers: HashMap<u32, Vec<_>> = HashMap::default();
    let mut texture = None;
    let mut seen = 0;
    for (entity, light, view, slot) in &views {
        seen += 1;
        texture = Some(slot.texture);
        let name = view.retained_view_entity;
        let mut contents = None;
        if let Some(&revision) = revisions.0.get(&name.main_entity) {
            let known = cache.casters.get(&name);
            let hash = match known {
                Some(known) if known.revision == revision => {
                    if known.hash.is_some() && known.materials == materials && unchanged {
                        known.hash
                    } else {
                        casters.hash(light, view)
                    }
                }
                // The casters just changed, and most likely go on doing so.
                // They are looked at once they have stood still for a frame.
                _ => None,
            };
            cache.casters.insert(
                name,
                KnownCasters {
                    revision,
                    materials,
                    hash,
                },
            );
            contents = hash.filter(|_| ready).map(|casters| MapContents {
                revision,
                slot: *slot,
                view: view_hash(view),
                casters,
            });
        }
        layers
            .entry(slot.tile.layer)
            .or_default()
            .push((name, entity, contents));
    }
    cache
        .casters
        .retain(|name, _| revisions.0.contains_key(&name.main_entity));

    if cache.texture != texture {
        cache.texture = texture;
        cache.maps = KeptMaps::default();
    }
    for (layer, maps) in layers {
        let entities: Vec<Entity> = maps.iter().map(|(_, entity, _)| *entity).collect();
        if cache.maps.keeps(layer, maps) {
            cache.keep.extend(entities);
        }
    }
    // `prepare_lights` gives every view its usual schedule again in the next frame.
    for view in &cache.keep {
        if let Ok(mut root) = roots.get_mut(*view) {
            root.0 = KeptSpotShadow.intern();
        }
    }
    if let Some(counts) = counts {
        counts.set(seen - cache.keep.len(), cache.keep.len());
    }
}

/// A number for the matrices with which `view` is drawn.
fn view_hash(view: &ExtractedView) -> u64 {
    let mut hasher = DefaultHasher::new();
    for matrix in [view.world_from_view.to_matrix(), view.clip_from_view] {
        matrix.to_cols_array().map(f32::to_bits).hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SpotShadowTile;

    fn contents(revision: u64, layer: u32, texture: TextureId) -> Option<MapContents> {
        Some(MapContents {
            revision,
            slot: SpotShadowSlot {
                texture,
                layer_size: 64,
                tile: SpotShadowTile {
                    layer,
                    quarter: None,
                },
                projection: None,
            },
            view: 0,
            casters: 0,
        })
    }

    /// The views with these numbers.
    fn views(numbers: &[u32]) -> EntityHashSet {
        numbers.iter().map(|&n| view(n)).collect()
    }

    fn view(number: u32) -> Entity {
        Entity::from_raw_u32(number).unwrap()
    }

    #[test]
    fn a_map_is_kept_once_it_was_drawn() {
        let texture = TextureId::new();
        let mut maps = KeptMaps::default();
        let still = || vec![('a', view(1), contents(7, 0, texture))];
        assert!(!maps.keeps(0, still()));
        // The pass did not run, so the layer holds nothing yet.
        maps.finish_frame(&views(&[]));
        assert!(!maps.keeps(0, still()));
        maps.finish_frame(&views(&[1]));
        assert!(maps.keeps(0, still()));
        // A frame that kept it has nothing to draw, and it is still good.
        maps.finish_frame(&views(&[]));
        assert!(maps.keeps(0, still()));
        // The casters moved.
        maps.finish_frame(&views(&[]));
        assert!(!maps.keeps(0, vec![('a', view(1), contents(8, 0, texture))]));
    }

    #[test]
    fn an_unfinished_map_is_drawn_again() {
        let texture = TextureId::new();
        let mut maps = KeptMaps::default();
        for _ in 0..3 {
            assert!(!maps.keeps(0, vec![('a', view(1), None)]));
            maps.finish_frame(&views(&[1]));
        }
        assert!(!maps.keeps(0, vec![('a', view(1), contents(7, 0, texture))]));
    }

    #[test]
    fn maps_that_share_a_layer_are_drawn_together() {
        let texture = TextureId::new();
        let mut maps = KeptMaps::default();
        let pair = |a, b| {
            vec![
                ('a', view(1), contents(a, 0, texture)),
                ('b', view(2), contents(b, 0, texture)),
            ]
        };
        assert!(!maps.keeps(0, pair(1, 2)));
        maps.finish_frame(&views(&[1, 2]));
        assert!(maps.keeps(0, pair(1, 2)));
        // One of the two is gone for a while. The other is still there.
        maps.finish_frame(&views(&[]));
        assert!(maps.keeps(0, vec![('b', view(2), contents(2, 0, texture))]));
        maps.finish_frame(&views(&[]));
        assert!(maps.keeps(0, pair(1, 2)));
        // One moved. Drawing it clears the other, so both are drawn.
        maps.finish_frame(&views(&[]));
        assert!(!maps.keeps(0, pair(3, 2)));
        // Only one pass ran: the other map is lost.
        maps.finish_frame(&views(&[1]));
        assert!(!maps.keeps(0, pair(3, 2)));
    }
}
