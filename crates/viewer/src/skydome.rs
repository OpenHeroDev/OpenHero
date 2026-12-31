//! SWTOR `Skydome` material plugin (`Skydome#firstPass`).
//!
//! Renders skydome meshes unlit, with the texture's own colours. How strongly
//! a bright pixel blooms (`saturate(average - threshold) * scale`) goes into
//! the alpha of the target, which the bloom pass reads as its mask.

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::light::NotShadowCaster;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;

use crate::bindless::Bindless;

pub type SkydomeMaterial = ExtendedMaterial<StandardMaterial, Bindless<SkydomeMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct SkydomeMaterialUniform {
    pub bloom_threshold: f32,
    pub bloom_scale: f32,
    pub _pad0: f32,
    pub _pad1: f32,
    pub fog_tint: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, SkydomeMaterialUniform, binding_array(102))]
#[bindless(index_table(range(100..101), binding(101)))]
pub struct SkydomeMaterialExt {
    pub bloom_threshold: f32,
    pub bloom_scale: f32,
    /// The fog colour laid over the sky and the share of the sky it covers.
    pub fog_tint: Vec4,
    /// Whether the material is a `Skydome` one, whose bright parts bloom.
    pub blooms: bool,
}

impl Default for SkydomeMaterialExt {
    fn default() -> Self {
        Self {
            bloom_threshold: 0.65,
            bloom_scale: 0.85,
            fog_tint: Vec4::ZERO,
            blooms: true,
        }
    }
}

impl From<&SkydomeMaterialExt> for SkydomeMaterialUniform {
    fn from(ext: &SkydomeMaterialExt) -> Self {
        Self {
            bloom_threshold: ext.bloom_threshold,
            bloom_scale: if ext.blooms { ext.bloom_scale } else { 0.0 },
            _pad0: 0.0,
            _pad1: 0.0,
            fog_tint: ext.fog_tint,
        }
    }
}

/// Takes the material's `depth_bias` out of the depth test. Bevy also uses it
/// there, where [`SKY_SORT_BIAS`] would push a see-through layer behind a dome
/// just outside it. The drawing order reads the bias from the material.
fn clear_depth_test_bias(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
        depth_stencil.bias.constant = 0;
    }
}

impl MaterialExtension for SkydomeMaterialExt {
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        clear_depth_test_bias(descriptor);
        crate::upgrades::game_alpha_channel_blend(descriptor);
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/skydome.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/skydome.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

#[derive(Component, Clone, Copy, Default)]
pub struct SkydomeMesh;

/// Marks a [`SkydomeMesh`] whose material is not a `Skydome` one. It is drawn
/// flat like the sky, but it does not bloom. Only the `Skydome` shader of the
/// game writes the sky's bloom mask.
#[derive(Component, Clone, Copy, Default)]
pub struct NoSkyBloom;

/// The sort bias, in metres, of a sky's see-through models. The renderer
/// orders see-through draws by the middle of their box, and a sky's middle is
/// the camera itself, so without a bias its mountains would be painted over
/// the smoke, glass and water in front of them. The bias reaches past the
/// camera's 10,000 m far plane. It only orders the draws: the skydome shader
/// keeps it out of the depth test.
pub const SKY_SORT_BIAS: f32 = -40_000.0;

/// The sort bias of a sky's effects, which the game draws over the sky's
/// models and behind the world.
pub const SKY_FX_SORT_BIAS: f32 = -20_000.0;

/// Marks a skyscene `.fxp` root entity whose spawned FX children should
/// inherit its visibility (controlled by `sync_skyscene`) and render unlit
/// without distance fog while keeping their live `StandardMaterial` intact
/// for `FxTimedMesh` animation.
///
/// `scale` is how many times larger than authored the whole sky is drawn. A
/// particle effect needs it, because its distance limits are written for the
/// sky's own size.
#[derive(Component, Clone, Copy, Debug)]
pub struct SkysceneFxRoot {
    pub scale: f32,
}

impl Default for SkysceneFxRoot {
    fn default() -> Self {
        Self { scale: 1.0 }
    }
}

/// Marker placed on [`SkysceneFxRoot`] mesh children once their live
/// `StandardMaterial` has been configured as unlit and fog-free.
#[derive(Component, Clone, Copy, Default)]
struct SkysceneFxPrepared;

#[derive(Resource, Default)]
struct UpgradedSkydomes(HashMap<AssetId<StandardMaterial>, Handle<SkydomeMaterial>>);

impl crate::upgrades::ForgetMaterials for UpgradedSkydomes {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|id, _| !gone.contains(id));
    }
}

/// Active room skybox bloom parameters synced from the room's parsed
/// `sky_bloom_cutoff` and `sky_bloom_intensity` by `viewer_lighting`.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SkydomeBloomParams {
    pub bloom_threshold: f32,
    pub bloom_scale: f32,
    /// The active environment region's sky fog colour, and the share of the
    /// sky it covers. The game lays it over the finished sky.
    pub fog_tint: [f32; 4],
}

impl Default for SkydomeBloomParams {
    fn default() -> Self {
        Self {
            bloom_threshold: 0.65,
            bloom_scale: 0.85,
            fog_tint: [0.0; 4],
        }
    }
}

pub struct SkydomePlugin;

impl Plugin for SkydomePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "skydome.wgsl");
        app.add_plugins(MaterialPlugin::<SkydomeMaterial>::default())
            .init_resource::<UpgradedSkydomes>()
            .init_resource::<SkydomeBloomParams>()
            .add_systems(
                PostUpdate,
                (
                    prepare_skyscene_fx_children
                        .before(upgrade_skydome_materials)
                        .before(crate::uber::upgrade_uber_materials)
                        .before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
                    upgrade_skydome_materials,
                    sync_skydome_bloom,
                ),
            )
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedSkydomes>);
    }
}

fn prepare_skyscene_fx_children(
    mut commands: Commands,
    roots_all: Query<(), With<SkysceneFxRoot>>,
    changed_roots: Query<
        &Children,
        (
            With<SkysceneFxRoot>,
            Or<(Changed<Children>, Added<SkysceneFxRoot>)>,
        ),
    >,
    mut skyscene_queries: ParamSet<(
        Query<
            Entity,
            (
                Without<SkysceneFxRoot>,
                Or<(
                    Changed<Children>,
                    Added<MeshMaterial3d<StandardMaterial>>,
                    Changed<Visibility>,
                )>,
            ),
        >,
        Query<&mut Visibility>,
    )>,
    parent_q: Query<&ChildOf>,
    children_q: Query<&Children>,
    mat_q: Query<
        &MeshMaterial3d<StandardMaterial>,
        (Without<SkysceneFxPrepared>, Without<SkydomeMesh>),
    >,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut stack: Local<Vec<Entity>>,
) {
    if roots_all.is_empty() {
        return;
    }
    stack.clear();
    for children in &changed_roots {
        stack.extend(children.iter());
    }
    for entity in skyscene_queries.p0().iter() {
        let mut cur = entity;
        while let Ok(child_of) = parent_q.get(cur) {
            let parent = child_of.parent();
            if roots_all.contains(parent) {
                stack.push(entity);
                break;
            }
            cur = parent;
        }
    }
    let mut vis_q = skyscene_queries.p1();
    while let Some(entity) = stack.pop() {
        if let Ok(mut vis) = vis_q.get_mut(entity)
            && *vis == Visibility::Visible
        {
            *vis = Visibility::Inherited;
        }
        if let Ok(mat_handle) = mat_q.get(entity) {
            if let Some(mut mat) = standard.get_mut(&mat_handle.0) {
                if mat.fog_enabled {
                    mat.fog_enabled = false;
                }
                if !mat.unlit {
                    mat.unlit = true;
                }
                mat.depth_bias = SKY_FX_SORT_BIAS;
            }
            commands.entity(entity).try_insert((
                SkysceneFxPrepared,
                NotShadowCaster,
                bevy::light::NotShadowReceiver,
            ));
        }
        if let Ok(children) = children_q.get(entity) {
            stack.extend(children.iter());
        }
    }
}

fn sync_skydome_bloom(
    params: Res<SkydomeBloomParams>,
    mut skydomes: ResMut<Assets<SkydomeMaterial>>,
) {
    if !params.is_changed() {
        return;
    }
    for (_, mat) in skydomes.iter_mut() {
        mat.extension.bloom_threshold = params.bloom_threshold;
        mat.extension.bloom_scale = params.bloom_scale;
        mat.extension.fog_tint = params.fog_tint.into();
    }
}

fn upgrade_skydome_materials(
    mut commands: Commands,
    query: Query<(Entity, &MeshMaterial3d<StandardMaterial>, Has<NoSkyBloom>), Added<SkydomeMesh>>,
    standard: Res<Assets<StandardMaterial>>,
    mut skydomes: ResMut<Assets<SkydomeMaterial>>,
    mut cache: ResMut<UpgradedSkydomes>,
    bloom_params: Res<SkydomeBloomParams>,
) {
    for (entity, mat, no_bloom) in &query {
        let id = mat.0.id();
        let handle = if let Some(cached) = cache.0.get(&id) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let mut b = base.clone();
            b.fog_enabled = false;
            let h = skydomes.add(SkydomeMaterial {
                base: b,
                extension: Bindless(SkydomeMaterialExt {
                    bloom_threshold: bloom_params.bloom_threshold,
                    bloom_scale: bloom_params.bloom_scale,
                    fog_tint: bloom_params.fog_tint.into(),
                    blooms: !no_bloom,
                }),
            });
            cache.0.insert(id, h.clone());
            h
        } else {
            continue;
        };
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((MeshMaterial3d(handle), NotShadowCaster));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::upgrades::ForgetMaterials;

    #[test]
    fn the_sort_bias_stays_out_of_the_depth_test() {
        use bevy::render::render_resource::{DepthBiasState, DepthStencilState, TextureFormat};

        let mut descriptor = RenderPipelineDescriptor {
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: None,
                stencil: default(),
                bias: DepthBiasState {
                    constant: SKY_SORT_BIAS as i32,
                    ..default()
                },
            }),
            ..default()
        };
        clear_depth_test_bias(&mut descriptor);
        assert_eq!(descriptor.depth_stencil.unwrap().bias.constant, 0);

        // The transparent pass sorts by the material's own bias.
        let sky = SkydomeMaterial {
            base: StandardMaterial {
                depth_bias: SKY_SORT_BIAS,
                ..default()
            },
            extension: Bindless(SkydomeMaterialExt::default()),
        };
        assert_eq!(Material::depth_bias(&sky), SKY_SORT_BIAS);
    }

    /// The glow is on for a painted sky and off for a mountain, also after the
    /// room's bloom numbers have changed.
    #[test]
    fn only_a_skydome_material_blooms() {
        let mut app = App::new();
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<SkydomeMaterial>>()
            .init_resource::<UpgradedSkydomes>()
            .init_resource::<SkydomeBloomParams>()
            .add_systems(
                Update,
                (upgrade_skydome_materials, sync_skydome_bloom).chain(),
            );
        let mut add = || {
            app.world_mut()
                .resource_mut::<Assets<StandardMaterial>>()
                .add(StandardMaterial::default())
        };
        let [dome, mountain] = [add(), add()];
        let dome = app
            .world_mut()
            .spawn((MeshMaterial3d(dome), SkydomeMesh))
            .id();
        let mountain = app
            .world_mut()
            .spawn((MeshMaterial3d(mountain), SkydomeMesh, NoSkyBloom))
            .id();
        app.update();
        app.world_mut()
            .resource_mut::<SkydomeBloomParams>()
            .bloom_scale = 2.0;
        app.update();
        let scale = |entity| {
            let world = app.world();
            let handle = world
                .get::<MeshMaterial3d<SkydomeMaterial>>(entity)
                .expect("the sky's shader");
            let made = world.resource::<Assets<SkydomeMaterial>>();
            let made = made.get(&handle.0).expect("a material");
            SkydomeMaterialUniform::from(&made.extension.0).bloom_scale
        };
        assert_eq!(scale(dome), 2.0);
        assert_eq!(scale(mountain), 0.0);
    }

    #[test]
    fn forget_materials_prunes_despawned_skydome_entries() {
        let mut mats = Assets::<StandardMaterial>::default();
        let gone_mat = mats.add(StandardMaterial::default()).id();
        let live_mat = mats.add(StandardMaterial::default()).id();

        let mut cache = UpgradedSkydomes::default();
        cache.0.insert(gone_mat, Handle::default());
        cache.0.insert(live_mat, Handle::default());

        let mut gone = HashSet::new();
        gone.insert(gone_mat);
        cache.forget(&gone);

        assert!(!cache.0.contains_key(&gone_mat));
        assert!(cache.0.contains_key(&live_mat));
    }

    #[test]
    fn skyscene_fx_root_propagates_inherited_visibility_and_keeps_live_standard_material() {
        let mut app = App::new();
        app.add_systems(Update, prepare_skyscene_fx_children);

        let mut mats = Assets::<StandardMaterial>::default();
        let mat = mats.add(StandardMaterial::default());
        app.insert_resource(mats);

        let child = app
            .world_mut()
            .spawn((Visibility::Visible, MeshMaterial3d(mat.clone())))
            .id();
        let root = app
            .world_mut()
            .spawn((SkysceneFxRoot::default(), Visibility::Hidden))
            .add_child(child)
            .id();

        app.update();

        assert_eq!(
            *app.world().entity(root).get::<Visibility>().unwrap(),
            Visibility::Hidden
        );
        assert_eq!(
            *app.world().entity(child).get::<Visibility>().unwrap(),
            Visibility::Inherited
        );
        assert!(
            !app.world().entity(child).contains::<SkydomeMesh>(),
            "skyscene FX children must stay on their live StandardMaterial for FxTimedMesh updates"
        );
        assert!(app.world().entity(child).contains::<SkysceneFxPrepared>());
        let live = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&mat)
            .unwrap();
        assert!(!live.fog_enabled);
        assert!(live.unlit);
        assert_eq!(live.depth_bias, SKY_FX_SORT_BIAS);
    }
}
