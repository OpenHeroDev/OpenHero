//! SWTOR's layered `AnimatedUV` effects: a light's fog, a god ray, a starry
//! sky. Such a material names more than its diffuse: `AnimatedTexture1`
//! and `AnimatedTexture2`, each scrolling at its own speed with its own
//! tint, and a `FresnelGradient` that fades the effect between two hues as
//! the surface turns from the camera. A `StandardMaterial` draws one map,
//! so such a fog was a flat white slab; this extension blends them all.
//!
//! `animated_uv.wgsl` combines the layers from the material's own
//! parameters (its tints, hues and bloom weights), matched against how the
//! effects look in game. A placement's own colour (`0x1aa15a81`) is its
//! `diffuseFlatColorProp`: it is what makes the front end's fogs blue on one
//! side and red on the other.
//!
//! [`crate::materials::Library`] registers each such material's layers by
//! its `StandardMaterial`; [`upgrade_animated_uv`] swaps every mesh drawn
//! with one to its [`AnimatedUvMaterial`].

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use bevy::asset::embedded_asset;
use bevy::mesh::{MeshTag, MeshVertexAttribute, MeshVertexBufferLayoutRef, VertexFormat};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MeshPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, RenderPipelineDescriptor,
    ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::{ShaderDefVal, ShaderRef};

use crate::bindless::Bindless;
use crate::uber::{RoomLighting, SwtorRampTexture, find_room_lighting};

/// A model's third UV set, where it has its own: an effect's second layer
/// tiles on it (a fog box's runs upside down to its first).
pub const ATTRIBUTE_UV_2: MeshVertexAttribute =
    MeshVertexAttribute::new("Vertex_Uv_2", 0x5357_7202, VertexFormat::Float32x2);

/// A `StandardMaterial` (its diffuse, blend and sides) with the layers.
pub type AnimatedUvMaterial = ExtendedMaterial<StandardMaterial, Bindless<AnimatedUvExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default)]
pub struct AnimatedUvUniform {
    pub tint0: Vec4,
    /// `animTexTint1`, a strength, in `x`.
    pub tint1: Vec4,
    pub tint2: Vec4,
    pub hue0: Vec4,
    pub hue1: Vec4,
    /// The placement's colour (`diffuseFlatColorProp`), white for none.
    pub flat: Vec4,
    /// Scroll of the diffuse (`xy`) and of layer 1 (`zw`), repeats a second.
    pub scroll01: Vec4,
    /// Scroll of layer 2 (`xy`); 1 when there is a fresnel gradient (`z`).
    pub scroll2: Vec4,
    /// `BloomMaterialParams`: on screen (`x`), into the bloom (`y`).
    pub bloom: Vec4,
    /// `x = is_alpha_blend`, `y = is_hueable`, `z = has_layer2`,
    /// `w = has_room_ramp`, which the extension fills in.
    pub flags: Vec4,
    /// 3-stop hue ramp (`ParticleHue0..2`) for `*Hueable` variants.
    pub particle_hue0: Vec4,
    pub particle_hue1: Vec4,
    pub particle_hue2: Vec4,
    /// Turn of the diffuse, layer 1 and layer 2 (`xyz`), radians a second, and
    /// 1 when every copy uses the same clock (`w`).
    pub rotation: Vec4,
    /// Pivot of the diffuse (`xy`) and of layer 1 (`zw`).
    pub pivot01: Vec4,
    /// Pivot of layer 2 (`xy`), the alpha test's level (`z`) and the highest
    /// opacity (`w`).
    pub pivot2: Vec4,
}

impl AnimatedUvUniform {
    /// Adds the turns, the clock and the alpha limits of `layers`.
    pub fn with_motion(mut self, layers: &fmt_swtor::mat::AnimLayers) -> Self {
        let [s0, s1, s2] = layers.rotation_speeds;
        let [p0, p1, p2] = layers.rotation_pivots;
        let one_clock = if layers.uses_uniform_clock { 1.0 } else { 0.0 };
        self.rotation = Vec4::new(s0, s1, s2, one_clock);
        self.pivot01 = Vec4::new(p0[0], p0[1], p1[0], p1[1]);
        self.pivot2 = Vec4::new(p2[0], p2[1], layers.alpha_ref, layers.diffuse_alpha_max);
        self
    }
}

/// The clock offset of one drawn copy, from -5 to 5 seconds, so that copies of
/// one effect do not move in step. The game draws it at random when it makes
/// the copy. Here it comes from the entity, so it stays the same while the copy
/// lives and moves. The shaders read it from the mesh tag.
pub fn instance_clock_offset(entity: Entity) -> MeshTag {
    let bits = entity.to_bits();
    let mixed = ((bits >> 32) as u32 ^ bits as u32).wrapping_mul(0x9E37_79B9);
    let mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x85EB_CA6B);
    let unit = (mixed >> 9) as f32 / (1u32 << 23) as f32;
    MeshTag(((unit - 0.5) * 10.0).to_bits())
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnimatedUvKey {
    pub is_alpha_blend: bool,
}

impl From<&AnimatedUvExt> for AnimatedUvKey {
    fn from(ext: &AnimatedUvExt) -> Self {
        Self {
            is_alpha_blend: ext.uniform.flags.x > 0.5,
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(AnimatedUvKey)]
#[data(100, AnimatedUvUniform, binding_array(109))]
#[bindless(index_table(range(100..108), binding(108)))]
pub struct AnimatedUvExt {
    pub uniform: AnimatedUvUniform,
    #[texture(101)]
    #[sampler(102)]
    pub layer1: Option<Handle<Image>>,
    #[texture(103)]
    #[sampler(104)]
    pub layer2: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub fresnel: Option<Handle<Image>>,
    /// The room's ramp, whose last row holds the fog. No fog without one.
    #[texture(107)]
    pub room_ramp: Option<Handle<Image>>,
}

impl From<&AnimatedUvExt> for AnimatedUvUniform {
    fn from(ext: &AnimatedUvExt) -> Self {
        let mut uniform = ext.uniform;
        uniform.flags.w = if ext.room_ramp.is_some() { 1.0 } else { 0.0 };
        uniform
    }
}

fn is_premultiply_def(def: &ShaderDefVal) -> bool {
    matches!(
        def,
        ShaderDefVal::Bool(name, true)
            if name == "PREMULTIPLY_ALPHA" || name == "BLEND_PREMULTIPLIED_ALPHA"
    )
}

fn is_prepass_pipeline(descriptor: &RenderPipelineDescriptor) -> bool {
    descriptor
        .vertex
        .shader_defs
        .iter()
        .any(|def| matches!(def, ShaderDefVal::Bool(name, true) if name == "PREPASS_PIPELINE"))
}

impl AnimatedUvExt {
    /// Specializes the render pipeline for `AnimatedUvExt`, leaving Bevy's
    /// prepass pipeline layout intact when `PREPASS_PIPELINE` is active.
    pub fn specialize_pipeline(
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if is_prepass_pipeline(descriptor) {
            return Ok(());
        }
        let mut attributes = vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0)];
        let mut defs = Vec::new();
        for (attribute, location, def) in [
            (Mesh::ATTRIBUTE_NORMAL, 1, "AUV_NORMAL"),
            (Mesh::ATTRIBUTE_UV_0, 2, "AUV_UV0"),
            (Mesh::ATTRIBUTE_UV_1, 3, "AUV_UV1"),
            (ATTRIBUTE_UV_2, 4, "AUV_UV2"),
        ] {
            if layout.0.contains(attribute) {
                attributes.push(attribute.at_shader_location(location));
                defs.push(def);
            }
        }
        descriptor.vertex.buffers = vec![layout.0.get_layout(&attributes)?];

        let is_alpha_blend = key.bind_group_data.is_alpha_blend
            || key.mesh_key.contains(MeshPipelineKey::BLEND_ALPHA);
        let is_additive = !is_alpha_blend
            && key
                .mesh_key
                .contains(MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA);

        let (blend_state, depth_write, blend_def) = if is_alpha_blend {
            (Some(BlendState::ALPHA_BLENDING), false, "AUV_ALPHA_BLEND")
        } else if is_additive {
            descriptor
                .vertex
                .shader_defs
                .retain(|def| !is_premultiply_def(def));
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.retain(|def| !is_premultiply_def(def));
            }
            let add = BlendComponent {
                src_factor: BlendFactor::One,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            };
            (
                Some(BlendState {
                    color: add,
                    alpha: add,
                }),
                false,
                "AUV_ADDITIVE",
            )
        } else {
            (None, true, "AUV_OPAQUE")
        };

        defs.push(blend_def);
        if let Some(ds) = descriptor.depth_stencil.as_mut() {
            ds.depth_write_enabled = Some(depth_write);
        }
        if let Some(fragment) = descriptor.fragment.as_mut() {
            for target in fragment.targets.iter_mut().flatten() {
                target.blend = blend_state;
            }
        }
        // The shader puts the bloom in the colour itself.
        crate::upgrades::effect_alpha_channel_blend(descriptor);

        for def in defs {
            descriptor.vertex.shader_defs.push(def.into());
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push(def.into());
            }
        }
        Ok(())
    }
}

impl MaterialExtension for AnimatedUvExt {
    fn vertex_shader() -> ShaderRef {
        "embedded://viewer/animated_uv.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/animated_uv.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    /// Reads each UV set the mesh has, so each layer tiles on its own; one
    /// it lacks falls back to the first.
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        Self::specialize_pipeline(descriptor, layout, key)
    }
}

/// One layered material's extension, waiting for a mesh drawn with it.
#[derive(Debug, Clone)]
pub struct Layered {
    pub ext: AnimatedUvExt,
}

/// The layered materials made so far, by the `StandardMaterial` a mesh is
/// spawned with. Shared by every [`crate::materials::Library`] in a run.
static LAYERED: LazyLock<Mutex<HashMap<AssetId<StandardMaterial>, Layered>>> =
    LazyLock::new(Default::default);

/// Says that meshes drawn with `material` draw `layered` instead.
pub fn register(material: AssetId<StandardMaterial>, layered: Layered) {
    if let Ok(mut map) = LAYERED.lock() {
        map.insert(material, layered);
    }
}

/// The layers registered for `material`.
pub fn layered(material: AssetId<StandardMaterial>) -> Option<Layered> {
    LAYERED.lock().ok()?.get(&material).cloned()
}

#[derive(Resource, Default)]
struct Upgraded(
    HashMap<(AssetId<StandardMaterial>, Option<AssetId<Image>>), Handle<AnimatedUvMaterial>>,
);

impl crate::upgrades::ForgetMaterials for Upgraded {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
        if let Ok(mut layered) = LAYERED.lock() {
            layered.retain(|id, _| !gone.contains(id));
        }
    }
}

/// Registers the shader, the material and the swap.
pub struct AnimatedUvPlugin;

impl Plugin for AnimatedUvPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "animated_uv.wgsl");
        app.add_plugins(MaterialPlugin::<AnimatedUvMaterial>::default())
            .init_resource::<Upgraded>()
            .add_systems(PostUpdate, upgrade_animated_uv)
            .add_systems(PostUpdate, crate::upgrades::prune::<Upgraded>);
    }
}

/// Swaps a mesh given a layered material (spawned, or given it later as
/// its textures arrive) to its [`AnimatedUvMaterial`].
#[allow(clippy::type_complexity)]
fn upgrade_animated_uv(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>),
        Changed<MeshMaterial3d<StandardMaterial>>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut layered_materials: ResMut<Assets<AnimatedUvMaterial>>,
    mut cache: ResMut<Upgraded>,
    room_lights: Query<&RoomLighting>,
    parents: Query<&ChildOf>,
    ramp: Option<Res<SwtorRampTexture>>,
) {
    for (entity, mat) in &query {
        let id = mat.0.id();
        let room_ramp = find_room_lighting(entity, &room_lights, &parents)
            .map(|room| &room.0.ramp)
            .or(ramp.as_deref().map(|ramp| &ramp.handle));
        let key = (id, room_ramp.map(Handle::id));
        let handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else {
            let Some(mut layers) = layered(id) else {
                continue;
            };
            layers.ext.room_ramp = room_ramp.cloned();
            let Some(base) = standard.get(id) else {
                continue;
            };
            let handle = layered_materials.add(AnimatedUvMaterial {
                base: base.clone(),
                extension: Bindless(layers.ext),
            });
            cache.0.insert(key, handle.clone());
            handle
        };
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((MeshMaterial3d(handle), instance_clock_offset(entity)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::AssetId;
    use bevy::asset::uuid::Uuid;
    use bevy::render::render_resource::DownlevelFlags;
    use bevy::shader::{
        Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal, ValidateShader,
    };

    fn test_asset_id(n: u128) -> AssetId<Shader> {
        AssetId::Uuid {
            uuid: Uuid::from_u128(0x5075_0000_0000_4000_8000_0000_0000_0000 | n),
        }
    }

    fn load_stub(
        _: &(),
        source: ShaderCacheSource<'_>,
        _: &ValidateShader,
    ) -> Result<(), ShaderCacheError> {
        match source {
            ShaderCacheSource::Naga(_)
            | ShaderCacheSource::Wgsl(_)
            | ShaderCacheSource::SpirV(_) => Ok(()),
        }
    }

    #[test]
    fn animated_uv_key_tracks_alpha_blend_flag() {
        let mut ext = AnimatedUvExt {
            uniform: AnimatedUvUniform {
                flags: Vec4::new(1.0, 1.0, 0.0, 0.0),
                ..Default::default()
            },
            layer1: None,
            layer2: None,
            fresnel: None,
            room_ramp: None,
        };
        assert!(AnimatedUvKey::from(&ext).is_alpha_blend);
        ext.uniform.flags.x = 0.0;
        assert!(!AnimatedUvKey::from(&ext).is_alpha_blend);
    }

    #[test]
    fn a_materials_turns_reach_the_shader() {
        let layers = fmt_swtor::mat::Material::read(
            r#"<Material>
                <Derived>AnimatedUV</Derived>
                <input><semantic>AnimatedTexture1</semantic><type>texture</type><value>art\fx\a</value></input>
                <input><semantic>animTexRotationSpeed0</semantic><type>float</type><value>0.5</value></input>
                <input><semantic>animTexRotationSpeed1</semantic><type>float</type><value>-1</value></input>
                <input><semantic>animTexRotationSpeed2</semantic><type>float</type><value>2</value></input>
                <input><semantic>animTexRotationPivot1</semantic><type>uvscale</type><value>0.25,0.75</value></input>
                <input><semantic>UsesUniformClock</semantic><type>bool</type><value>true</value></input>
                <input><semantic>AlphaRef</semantic><type>float</type><value>0.25</value></input>
            </Material>"#,
        )
        .unwrap()
        .anim_layers()
        .unwrap();
        let uniform = AnimatedUvUniform::default().with_motion(&layers);
        assert_eq!(uniform.rotation, Vec4::new(0.5, -1.0, 2.0, 1.0));
        assert_eq!(uniform.pivot01, Vec4::new(0.5, 0.5, 0.25, 0.75));
        assert_eq!(uniform.pivot2, Vec4::new(0.5, 0.5, 0.25, 1.0));
    }

    #[test]
    fn copies_of_an_effect_have_their_own_steady_clock() {
        let mut world = World::new();
        let offsets: Vec<f32> = (0..64)
            .map(|_| {
                let entity = world.spawn_empty().id();
                let tag = instance_clock_offset(entity);
                assert_eq!(tag, instance_clock_offset(entity));
                f32::from_bits(tag.0)
            })
            .collect();
        assert!(offsets.iter().all(|o| (-5.0..=5.0).contains(o)));
        let mut spread = offsets.clone();
        spread.sort_by(f32::total_cmp);
        spread.dedup();
        assert_eq!(spread.len(), offsets.len(), "every copy differs");
        assert!(spread[0] < -2.0 && spread[63] > 2.0, "{spread:?}");
    }

    #[test]
    fn animated_uv_wgsl_compiles_and_validates() {
        let mut cache =
            ShaderCache::new((), Default::default(), DownlevelFlags::empty(), load_stub);
        let stubs: &[(&str, &str)] = &[
            (
                "bevy_pbr::mesh_view_types",
                "#define_import_path bevy_pbr::mesh_view_types\nstruct View { view_from_world: mat4x4<f32>, clip_from_view: mat4x4<f32>, world_position: vec3<f32>, }\nstruct Globals { time: f32, }\n",
            ),
            (
                "bevy_pbr::mesh_view_bindings",
                "#define_import_path bevy_pbr::mesh_view_bindings\n#import bevy_pbr::mesh_view_types::{View, Globals}\n@group(0) @binding(0) var<uniform> view: View;\n@group(0) @binding(3) var<uniform> globals: Globals;\n",
            ),
            (
                "bevy_pbr::mesh_functions",
                "#define_import_path bevy_pbr::mesh_functions\nfn get_world_from_local(instance_index: u32) -> mat4x4<f32> { return mat4x4<f32>(vec4<f32>(1.0,0.0,0.0,0.0), vec4<f32>(0.0,1.0,0.0,0.0), vec4<f32>(0.0,0.0,1.0,0.0), vec4<f32>(0.0,0.0,0.0,1.0)); }\nfn mesh_position_local_to_world(world_from_local: mat4x4<f32>, vertex_position: vec4<f32>) -> vec4<f32> { return world_from_local * vertex_position; }\nfn mesh_normal_local_to_world(vertex_normal: vec3<f32>, instance_index: u32) -> vec3<f32> { return vertex_normal; }\nfn get_tag(instance_index: u32) -> u32 { return 0u; }\n",
            ),
            (
                "bevy_pbr::view_transformations",
                "#define_import_path bevy_pbr::view_transformations\nfn position_world_to_clip(world_pos: vec3<f32>) -> vec4<f32> { return vec4<f32>(world_pos, 1.0); }\nfn depth_ndc_to_view_z(ndc_depth: f32) -> f32 { return -ndc_depth; }\n",
            ),
            (
                "bevy_pbr::prepass_utils",
                "#define_import_path bevy_pbr::prepass_utils\nfn prepass_depth(frag_coord: vec4<f32>, sample_index: u32) -> f32 { return 0.5; }\n",
            ),
            (
                "bevy_pbr::pbr_types",
                "#define_import_path bevy_pbr::pbr_types\nstruct StandardMaterial { base_color: vec4<f32>, emissive: vec4<f32>, perceptual_roughness: f32, metallic: f32, flags: u32, }\nstruct PbrInput { material: StandardMaterial, }\n",
            ),
            (
                "bevy_pbr::forward_io",
                "#define_import_path bevy_pbr::forward_io\nstruct FragmentOutput { @location(0) color: vec4<f32>, }\n",
            ),
            (
                "bevy_pbr::pbr_functions",
                "#define_import_path bevy_pbr::pbr_functions\nfn calculate_view(world_pos: vec4<f32>, is_ortho: bool) -> vec3<f32> { return vec3<f32>(0.0, 0.0, 1.0); }\n",
            ),
            (
                "bevy_pbr::pbr_bindings",
                "#define_import_path bevy_pbr::pbr_bindings\n#import bevy_pbr::pbr_types::StandardMaterial\n@group(2) @binding(0) var<uniform> material: StandardMaterial;\n@group(2) @binding(1) var base_color_texture: texture_2d<f32>;\n@group(2) @binding(2) var base_color_sampler: sampler;\n",
            ),
            (
                "bevy_pbr::mesh_bindings",
                "#define_import_path bevy_pbr::mesh_bindings\nstruct Mesh { material_and_lightmap_bind_group_slot: u32, }\n@group(1) @binding(0) var<storage> mesh: array<Mesh>;\n",
            ),
            (
                "viewer::swtor_tex",
                "#define_import_path viewer::swtor_tex\nfn tex_sample(tex: texture_2d<f32>, samp: sampler, uv: vec2<f32>) -> vec4<f32> { return textureSample(tex, samp, uv); }\n",
            ),
            (
                "viewer::swtor_lighting",
                "#define_import_path viewer::swtor_lighting\nfn swtor_apply_fog_no_sky(lit_srgb: vec3<f32>, world_pos: vec3<f32>, ramp_tex: texture_2d<f32>) -> vec4<f32> { return textureLoad(ramp_tex, vec2<i32>(0, 0), 0) + vec4<f32>(lit_srgb, 0.0); }\n",
            ),
        ];
        for (idx, (name, src)) in stubs.iter().enumerate() {
            cache.set_shader(
                test_asset_id((idx + 1) as u128),
                Shader::from_wgsl(*src, *name),
            );
        }

        let id = test_asset_id(200);
        cache.set_shader(
            id,
            Shader::from_wgsl(include_str!("animated_uv.wgsl"), "viewer/animated_uv.wgsl"),
        );
        for defs in [
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AUV_NORMAL".into(), true),
                ShaderDefVal::Bool("AUV_UV0".into(), true),
                ShaderDefVal::Bool("AUV_UV1".into(), true),
                ShaderDefVal::Bool("AUV_UV2".into(), true),
                ShaderDefVal::Bool("AUV_ALPHA_BLEND".into(), true),
            ][..],
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AUV_ADDITIVE".into(), true),
                ShaderDefVal::Bool("DEPTH_PREPASS".into(), true),
            ][..],
        ] {
            if let Err(err) = cache.get(0, id, defs) {
                panic!("WGSL validation failed for animated_uv.wgsl: {err:?}");
            }
        }
    }
}
