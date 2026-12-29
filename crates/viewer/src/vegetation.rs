//! Custom Bevy PBR material extension for trees, bushes and other plants
//! (`Vegetation` and `VegetationHighQuality` `.mat` shaders).
//!
//! Leaves overlap each other many times over. The depth prepass draws them
//! first with the alpha test alone, and the main pass then lights only the
//! nearest leaf of each pixel.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};

use bevy::asset::embedded_asset;
use bevy::mesh::{MeshVertexAttribute, MeshVertexBufferLayoutRef, VertexFormat};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MeshPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, CompareFunction, RenderPipelineDescriptor, ShaderType,
    SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;

/// Two numbers of each vertex of a tree or bush, from 0 to 1, out of the
/// model's vertex colour. The first is the green byte: how far the vertex
/// sways in the wind. The second is the red byte: how much light shines
/// through the leaf. A mesh without the attribute has 0 for both.
pub const ATTRIBUTE_SWAY: MeshVertexAttribute =
    MeshVertexAttribute::new("Vertex_Sway_Light", 0x5357_7204, VertexFormat::Float32x2);

/// The [`ATTRIBUTE_SWAY`] numbers of a vertex from its colour as the file has
/// it. The file stores blue, green, red and alpha in that order.
pub fn sway_of(colour: [u8; 4]) -> [f32; 2] {
    [f32::from(colour[1]) / 255.0, f32::from(colour[2]) / 255.0]
}

/// The [`ATTRIBUTE_SWAY`] numbers of a mesh's vertices, or `None` where both
/// are 0 for every vertex.
pub fn sway_attribute(colours: impl Iterator<Item = [u8; 4]> + Clone) -> Option<Vec<[f32; 2]>> {
    colours
        .clone()
        .any(|colour| colour[1] != 0 || colour[2] != 0)
        .then(|| colours.map(sway_of).collect())
}

/// What a plant's `.mat` says past its `StandardMaterial`.
#[derive(Debug, Clone, Default)]
pub struct PlantLook {
    /// Whether the shader is `VegetationHighQuality`, which has a normal map
    /// and a highlight and reads shadows in another way.
    pub high_quality: bool,
    /// `vegetationParams1`.
    pub params1: [f32; 4],
    /// `vegetationParams2`.
    pub params2: [f32; 4],
    /// The raw gloss map. Only `VegetationHighQuality` reads one.
    pub gloss: Option<Handle<Image>>,
}

/// Each vegetation material's [`PlantLook`].
static WIND: LazyLock<Mutex<HashMap<AssetId<StandardMaterial>, PlantLook>>> =
    LazyLock::new(Default::default);

/// Records what a vegetation material's `.mat` says, so its trees sway and are
/// lit as in the game.
pub fn register_wind(material: AssetId<StandardMaterial>, look: PlantLook) {
    if let Ok(mut map) = WIND.lock() {
        map.insert(material, look);
    }
}

use crate::bindless::Bindless;
use crate::swtor_lights::SwtorLocalLightsResource;
use crate::uber::{RoomLighting, SwtorRampTexture};

/// A `StandardMaterial` extended with SWTOR ramp lighting and backlit foliage translucency.
pub type VegetationMaterial = ExtendedMaterial<StandardMaterial, Bindless<VegetationMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct VegetationMaterialUniform {
    /// 1 for a `VegetationHighQuality` material, and 0 for `Vegetation`.
    pub high_quality: u32,
    /// 1 where the gloss map is bound.
    pub has_gloss: u32,
    /// `vegetationParams1`; zero for no sway.
    pub wind1: Vec4,
    /// `vegetationParams2`.
    pub wind2: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, VegetationMaterialUniform, binding_array(131))]
#[bindless(index_table(range(100..112), binding(130)))]
pub struct VegetationMaterialExt {
    pub high_quality: bool,
    pub has_gloss: bool,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    #[texture(103, filterable = false)]
    pub local_lights: Handle<Image>,
    #[texture(104)]
    pub gobo_atlas_texture: Handle<Image>,
    #[texture(105)]
    pub falloff_ramp_texture: Handle<Image>,
    /// The room's lighting numbers, for the scrolling light mask.
    #[texture(106, filterable = false)]
    pub lighting: Handle<Image>,
    #[texture(107)]
    #[sampler(108)]
    pub cloud_texture: Handle<Image>,
    #[texture(109)]
    pub cloud_mask_texture: Handle<Image>,
    /// The raw gloss map of a `VegetationHighQuality` material, and the
    /// default image otherwise.
    #[texture(110)]
    #[sampler(111)]
    pub gloss_map: Handle<Image>,
    pub wind1: Vec4,
    pub wind2: Vec4,
}

impl Default for VegetationMaterialExt {
    fn default() -> Self {
        Self {
            high_quality: false,
            has_gloss: false,
            ramp_texture: Handle::default(),
            local_lights: Handle::default(),
            gobo_atlas_texture: Handle::default(),
            falloff_ramp_texture: Handle::default(),
            lighting: Handle::default(),
            cloud_texture: Handle::default(),
            cloud_mask_texture: Handle::default(),
            gloss_map: Handle::default(),
            wind1: Vec4::ZERO,
            wind2: Vec4::ZERO,
        }
    }
}

impl From<&VegetationMaterialExt> for VegetationMaterialUniform {
    fn from(ext: &VegetationMaterialExt) -> Self {
        Self {
            high_quality: u32::from(ext.high_quality),
            has_gloss: u32::from(ext.has_gloss),
            wind1: ext.wind1,
            wind2: ext.wind2,
        }
    }
}

/// Whether trees and bushes are drawn in the depth prepass.
/// `OPENHERO_FOLIAGE_PREPASS=0` turns it off, to compare the two ways.
fn foliage_prepass() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        foliage_prepass_from(std::env::var("OPENHERO_FOLIAGE_PREPASS").ok().as_deref())
    })
}

fn foliage_prepass_from(value: Option<&str>) -> bool {
    value != Some("0")
}

/// Whether the camera's depth prepass has drawn a mesh before the main pass
/// draws it. The prepass leaves out see-through materials. Its alpha test does
/// not know vertex colours, so a mesh that has them keeps its own test.
fn depth_already_drawn(mesh_key: MeshPipelineKey, vertex_colours: bool) -> bool {
    mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS)
        && !mesh_key.intersects(
            MeshPipelineKey::BLEND_RESERVED_BITS | MeshPipelineKey::READS_VIEW_TRANSMISSION_TEXTURE,
        )
        && !vertex_colours
}

impl MaterialExtension for VegetationMaterialExt {
    fn enable_prepass() -> bool {
        foliage_prepass()
    }

    fn vertex_shader() -> ShaderRef {
        "embedded://viewer/vegetation_vertex.wgsl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://viewer/vegetation_vertex.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/vegetation.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/vegetation.wgsl".into()
    }

    /// Lays out the sway weights and sets the depth test of the main pass.
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        Self::specialize_pipeline(descriptor, layout, key.mesh_key, foliage_prepass())
    }
}

impl VegetationMaterialExt {
    /// Takes what the material library recorded for the material.
    fn take_look(&mut self, look: PlantLook) {
        self.high_quality = look.high_quality;
        self.has_gloss = look.gloss.is_some();
        self.gloss_map = look.gloss.unwrap_or_default();
        self.wind1 = Vec4::from_array(look.params1);
        self.wind2 = Vec4::from_array(look.params2);
    }

    /// Feeds the sway weights to the vertex shader of the main pass, the
    /// prepass and the shadow maps, and lays out the attributes at the
    /// locations `vegetation_vertex.wgsl` expects. Where `in_prepass` is set and
    /// the prepass has drawn the mesh, the main pass lights only the pixels
    /// whose depth equals the depth the prepass wrote.
    fn specialize_pipeline(
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        mesh_key: MeshPipelineKey,
        in_prepass: bool,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let prepass = descriptor
            .vertex
            .shader_defs
            .iter()
            .any(|d| matches!(d, bevy::shader::ShaderDefVal::Bool(name, true) if name == "PREPASS_PIPELINE"));
        if !prepass {
            crate::uber::keep_bloom_amount(descriptor);
        }
        if !prepass
            && in_prepass
            && depth_already_drawn(mesh_key, layout.0.contains(Mesh::ATTRIBUTE_COLOR))
            && let Some(depth) = descriptor.depth_stencil.as_mut()
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            depth.depth_compare = Some(CompareFunction::Equal);
            depth.depth_write_enabled = Some(false);
            fragment.shader_defs.push("VEGETATION_DEPTH_DRAWN".into());
        }
        let has_sway = layout.0.contains(ATTRIBUTE_SWAY);
        if !prepass && !has_sway {
            return Ok(());
        }
        // The attributes Bevy's mesh pipeline asks for, at the locations
        // `vegetation_vertex.wgsl` declares, followed by sway.
        let mut attributes = Vec::new();
        for (attribute, location) in [
            (Mesh::ATTRIBUTE_POSITION, 0),
            (Mesh::ATTRIBUTE_NORMAL, 1),
            (Mesh::ATTRIBUTE_UV_0, 2),
            (Mesh::ATTRIBUTE_UV_1, 3),
            (Mesh::ATTRIBUTE_TANGENT, 4),
            (Mesh::ATTRIBUTE_COLOR, 5),
            (Mesh::ATTRIBUTE_JOINT_INDEX, 6),
            (Mesh::ATTRIBUTE_JOINT_WEIGHT, 7),
        ] {
            if layout.0.contains(attribute) {
                attributes.push(attribute.at_shader_location(location));
            }
        }
        if has_sway {
            attributes.push(ATTRIBUTE_SWAY.at_shader_location(8));
            descriptor.vertex.shader_defs.push("VEGETATION_SWAY".into());
            // The main pass hands the red byte on to the fragment shader.
            if !prepass && let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("VEGETATION_SWAY".into());
            }
        }
        descriptor.vertex.buffers = vec![layout.0.get_layout(&attributes)?];
        Ok(())
    }
}

/// Marker attached to foliage mesh entities so `VegetationPlugin`
/// upgrades their `StandardMaterial` into a `VegetationMaterial`.
#[derive(Component, Clone, Copy, Default)]
pub struct VegetationMesh;

#[derive(Resource, Default)]
struct UpgradedVegetation(
    HashMap<(AssetId<StandardMaterial>, AssetId<Image>), Handle<VegetationMaterial>>,
);

impl crate::upgrades::ForgetMaterials for UpgradedVegetation {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
        if let Ok(mut map) = WIND.lock() {
            map.retain(|id, _| !gone.contains(id));
        }
    }
}

/// Whether SpeedTree / `VegetationMesh` foliage casts directional shadows.
/// Disabled on Low shadow quality (`tier == 0`) by `sync_shadow_settings`.
#[derive(Resource, Clone, Copy, Debug)]
pub struct FoliageShadowsEnabled(pub bool);

impl Default for FoliageShadowsEnabled {
    fn default() -> Self {
        Self(true)
    }
}

/// Marker on `VegetationMesh` entities whose `NotShadowCaster` was added by
/// [`sync_foliage_shadows`] so re-enabling foliage shadows does not strip
/// `NotShadowCaster` from grass or tiny clutter.
#[derive(Component, Clone, Copy, Default)]
pub struct FoliageShadowSuppressed;

/// Marker on static area props whose `NotShadowCaster` was added because they
/// lie beyond the shadow distance. A tree can carry this and
/// [`FoliageShadowSuppressed`] at once, and it casts shadows again only when
/// both are gone.
#[derive(Component, Clone, Copy, Default)]
pub struct ShadowDistanceSuppressed;

/// Registers the embedded vegetation fragment shader, `VegetationMaterial`
/// plugin, and the automatic upgrade system for tagged foliage meshes.
pub struct VegetationPlugin;

impl Plugin for VegetationPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "vegetation.wgsl");
        embedded_asset!(app, "vegetation_vertex.wgsl");
        app.add_plugins(MaterialPlugin::<VegetationMaterial>::default())
            .init_resource::<UpgradedVegetation>()
            .init_resource::<FoliageShadowsEnabled>()
            .add_systems(PostUpdate, upgrade_vegetation_materials)
            .add_systems(PostUpdate, sync_foliage_shadows)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedVegetation>);
    }
}

/// Gates `NotShadowCaster` on `VegetationMesh` entities according to
/// [`FoliageShadowsEnabled`], avoiding archetype churn when unchanged.
pub fn sync_foliage_shadows(
    mut commands: Commands,
    enabled: Res<FoliageShadowsEnabled>,
    added: Query<(), Added<VegetationMesh>>,
    to_suppress: Query<
        Entity,
        (
            With<VegetationMesh>,
            Without<FoliageShadowSuppressed>,
            Or<(
                Without<bevy::light::NotShadowCaster>,
                With<ShadowDistanceSuppressed>,
            )>,
        ),
    >,
    to_restore: Query<
        (Entity, Has<ShadowDistanceSuppressed>),
        (With<VegetationMesh>, With<FoliageShadowSuppressed>),
    >,
) {
    if !enabled.is_changed() && added.is_empty() {
        return;
    }
    if !enabled.0 {
        for entity in &to_suppress {
            commands
                .entity(entity)
                .insert((bevy::light::NotShadowCaster, FoliageShadowSuppressed));
        }
    } else if enabled.is_changed() {
        for (entity, too_far) in &to_restore {
            let mut tree = commands.entity(entity);
            tree.remove::<FoliageShadowSuppressed>();
            if !too_far {
                tree.remove::<bevy::light::NotShadowCaster>();
            }
        }
    }
}

fn upgrade_vegetation_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            Option<&RoomLighting>,
        ),
        Added<VegetationMesh>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut vegs: ResMut<Assets<VegetationMaterial>>,
    mut cache: ResMut<UpgradedVegetation>,
    ramp: Res<SwtorRampTexture>,
    local_lights: Res<SwtorLocalLightsResource>,
) {
    for (entity, mat, room_light) in &query {
        let id = mat.0.id();
        let room = ramp.room(room_light);
        let key = (id, room.ramp.id());
        let veg_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let look = WIND
                .lock()
                .ok()
                .and_then(|map| map.get(&id).cloned())
                .unwrap_or_default();
            let mut extension = VegetationMaterialExt {
                ramp_texture: room.ramp,
                local_lights: local_lights.lights.clone(),
                gobo_atlas_texture: local_lights.gobo_atlas.clone(),
                falloff_ramp_texture: local_lights.falloff_ramp_atlas.clone(),
                lighting: room.lighting,
                cloud_texture: room.cloud_texture,
                cloud_mask_texture: room.cloud_mask_texture,
                ..default()
            };
            extension.take_look(look);
            let handle = vegs.add(VegetationMaterial {
                base: base.clone(),
                extension: Bindless(extension),
            });
            cache.0.insert(key, handle.clone());
            handle
        } else {
            continue;
        };
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .remove::<MeshMaterial3d<crate::uber::UberMaterial>>()
            .insert(MeshMaterial3d(veg_handle));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_foliage_shadows_gates_vegetation_without_touching_grass() {
        let mut app = App::new();
        app.init_resource::<FoliageShadowsEnabled>()
            .add_systems(Update, sync_foliage_shadows);

        let tree = app.world_mut().spawn(VegetationMesh).id();
        let grass = app
            .world_mut()
            .spawn((VegetationMesh, bevy::light::NotShadowCaster))
            .id();

        app.update();
        assert!(
            app.world()
                .get::<bevy::light::NotShadowCaster>(tree)
                .is_none(),
            "tree casts shadows when FoliageShadowsEnabled(true)"
        );

        app.world_mut().resource_mut::<FoliageShadowsEnabled>().0 = false;
        app.update();
        assert!(
            app.world()
                .get::<bevy::light::NotShadowCaster>(tree)
                .is_some(),
            "tree gets NotShadowCaster when FoliageShadowsEnabled(false)"
        );
        assert!(app.world().get::<FoliageShadowSuppressed>(tree).is_some());
        assert!(
            app.world().get::<FoliageShadowSuppressed>(grass).is_none(),
            "grass with pre-existing NotShadowCaster is not tagged as suppressed"
        );

        app.world_mut().resource_mut::<FoliageShadowsEnabled>().0 = true;
        app.update();
        assert!(
            app.world()
                .get::<bevy::light::NotShadowCaster>(tree)
                .is_none(),
            "tree restores shadow casting when re-enabled"
        );
        assert!(
            app.world()
                .get::<bevy::light::NotShadowCaster>(grass)
                .is_some(),
            "grass keeps its pre-existing NotShadowCaster"
        );
    }

    /// The shadow maps are drawn with the shader that sways the tree, so its
    /// shadow moves with it.
    #[test]
    fn shadows_are_drawn_with_the_swaying_vertex_shader() {
        let path = |shader: ShaderRef| match shader {
            ShaderRef::Path(path) => path.to_string(),
            _ => panic!("not a shader of our own"),
        };
        let shadow = path(VegetationMaterialExt::prepass_vertex_shader());
        assert_eq!(shadow, path(VegetationMaterialExt::vertex_shader()));
        assert!(shadow.ends_with("vegetation_vertex.wgsl"));
        assert!(VegetationMaterialExt::enable_shadows());
    }

    #[test]
    fn a_distant_tree_keeps_both_reasons_not_to_cast() {
        let mut app = App::new();
        app.insert_resource(FoliageShadowsEnabled(false))
            .add_systems(Update, sync_foliage_shadows);
        let tree = app
            .world_mut()
            .spawn((
                VegetationMesh,
                bevy::light::NotShadowCaster,
                ShadowDistanceSuppressed,
            ))
            .id();
        app.update();
        assert!(app.world().get::<FoliageShadowSuppressed>(tree).is_some());

        // Foliage shadows come back on, but the tree is still too far away.
        app.world_mut().resource_mut::<FoliageShadowsEnabled>().0 = true;
        app.update();
        assert!(app.world().get::<FoliageShadowSuppressed>(tree).is_none());
        assert!(
            app.world()
                .get::<bevy::light::NotShadowCaster>(tree)
                .is_some()
        );
    }

    fn plant(colours: bool, sway: bool) -> MeshVertexBufferLayoutRef {
        let mut mesh = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0]; 3]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; 3]);
        if colours {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0, 1.0, 1.0, 1.0]; 3]);
        }
        if sway {
            mesh.insert_attribute(ATTRIBUTE_SWAY, vec![[1.0f32, 1.0]; 3]);
        }
        mesh.get_mesh_vertex_buffer_layout(&mut bevy::mesh::MeshVertexBufferLayouts::default())
    }

    /// The pipeline of a plant drawn with `key`. The result says whether the
    /// main pass leans on the depth the prepass wrote.
    fn leans_on_prepass(
        layout: &MeshVertexBufferLayoutRef,
        key: MeshPipelineKey,
        prepass: bool,
        on: bool,
    ) -> bool {
        use bevy::render::render_resource::{
            DepthStencilState, FragmentState, TextureFormat, VertexState,
        };
        let mut descriptor = RenderPipelineDescriptor {
            vertex: VertexState::default(),
            fragment: Some(FragmentState::default()),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: default(),
                bias: default(),
            }),
            ..default()
        };
        if prepass {
            descriptor
                .vertex
                .shader_defs
                .push("PREPASS_PIPELINE".into());
        }
        VegetationMaterialExt::specialize_pipeline(&mut descriptor, layout, key, on)
            .expect("plant pipeline");
        let depth = descriptor.depth_stencil.expect("depth state");
        let told = |defs: &[bevy::shader::ShaderDefVal], name: &str| defs.contains(&name.into());
        let fragment = descriptor.fragment.expect("fragment state").shader_defs;
        // Both stages of the main pass agree on the red byte between them.
        // In the other passes the fragment shader does not know of it.
        assert_eq!(
            told(&fragment, "VEGETATION_SWAY"),
            !prepass && told(&descriptor.vertex.shader_defs, "VEGETATION_SWAY")
        );
        let told = told(&fragment, "VEGETATION_DEPTH_DRAWN");
        // The shader may skip its alpha test only together with both changes.
        assert_eq!(told, depth.depth_compare == Some(CompareFunction::Equal));
        assert_eq!(told, depth.depth_write_enabled == Some(false));
        told
    }

    #[test]
    fn the_main_pass_leans_on_the_prepass_only_where_it_drew_the_plant() {
        let drawn = MeshPipelineKey::DEPTH_PREPASS;
        let leaf = drawn | MeshPipelineKey::MAY_DISCARD;
        for sway in [false, true] {
            let tree = plant(false, sway);
            assert!(leans_on_prepass(&tree, leaf, false, true), "leaves");
            assert!(leans_on_prepass(&tree, drawn, false, true), "a trunk");
            assert!(
                !leans_on_prepass(&tree, MeshPipelineKey::MAY_DISCARD, false, true),
                "a camera without a prepass"
            );
            assert!(
                !leans_on_prepass(&tree, drawn | MeshPipelineKey::BLEND_ALPHA, false, true),
                "a see-through plant"
            );
            assert!(
                !leans_on_prepass(&tree, leaf, true, true),
                "the prepass and the shadow maps write depth"
            );
            assert!(!leans_on_prepass(&tree, leaf, false, false), "turned off");
        }
        assert!(
            !leans_on_prepass(&plant(true, true), leaf, false, true),
            "a plant with vertex colours"
        );
    }

    #[test]
    fn the_sway_attribute_is_the_green_byte_and_then_the_red_one() {
        // Blue, green, red and alpha, as the file stores them.
        assert_eq!(sway_of([10, 51, 255, 20]), [0.2, 1.0]);
        let mesh = |colours: &[[u8; 4]]| sway_attribute(colours.iter().copied());
        // Either byte alone is enough, and blue and alpha do not count.
        assert_eq!(
            mesh(&[[0; 4], [0, 255, 0, 0]]),
            Some(vec![[0.0, 0.0], [1.0, 0.0]])
        );
        assert_eq!(
            mesh(&[[0; 4], [0, 0, 255, 0]]),
            Some(vec![[0.0, 0.0], [0.0, 1.0]])
        );
        assert_eq!(mesh(&[[255, 0, 0, 255]; 2]), None);
    }

    #[test]
    fn the_shader_learns_the_quality_and_the_gloss_map() {
        let mut ext = VegetationMaterialExt::default();
        let plain = VegetationMaterialUniform::from(&ext);
        assert_eq!((plain.high_quality, plain.has_gloss), (0, 0));

        let gloss = Assets::<Image>::default().add(Image::default());
        ext.take_look(PlantLook {
            high_quality: true,
            params1: [0.0, 10.0, 1.0, 1.0],
            params2: [0.5, 0.7, 1.0, 0.0],
            gloss: Some(gloss.clone()),
        });
        let high = VegetationMaterialUniform::from(&ext);
        assert_eq!((high.high_quality, high.has_gloss), (1, 1));
        assert_eq!(high.wind1, Vec4::new(0.0, 10.0, 1.0, 1.0));
        assert_eq!(high.wind2, Vec4::new(0.5, 0.7, 1.0, 0.0));
        assert_eq!(ext.gloss_map, gloss);
    }

    /// The two shader files each declare the material's numbers and texture
    /// indices, and they must stay the same.
    #[test]
    fn both_shader_files_declare_the_same_material() {
        let fragment = include_str!("vegetation.wgsl");
        let vertex = include_str!("vegetation_vertex.wgsl");
        for name in [
            "struct VegetationMaterialUniform {",
            "struct MaterialIndices {",
        ] {
            let body = |source: &'static str| {
                source
                    .split(name)
                    .nth(1)
                    .and_then(|rest| rest.split("\n}").next())
                    .expect(name)
            };
            assert_eq!(body(fragment), body(vertex), "{name}");
        }
    }

    #[test]
    fn foliage_prepass_is_on_unless_turned_off() {
        assert!(foliage_prepass_from(None));
        assert!(foliage_prepass_from(Some("1")));
        assert!(!foliage_prepass_from(Some("0")));
    }
}
