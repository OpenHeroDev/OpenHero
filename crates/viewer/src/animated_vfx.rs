//! SWTOR's three-layer `AnimatedVFX`, `AnimatedVFXAlphaBlend`, `AnimatedVFXHueable`,
//! and `AnimatedVFXAlphaBlendHueable` shaders.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use bevy::asset::embedded_asset;
use bevy::mesh::MeshVertexBufferLayoutRef;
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

use crate::animated_uv::instance_clock_offset;
use crate::bindless::Bindless;
use crate::uber::{RoomLighting, SwtorRampTexture, find_room_lighting};

pub type AnimatedVfxMaterial = ExtendedMaterial<StandardMaterial, Bindless<AnimatedVfxExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default)]
pub struct AnimatedVfxUniform {
    pub layer1_hsla: Vec4,
    pub layer1_pan: Vec4,
    pub layer1_rot: Vec4,
    pub layer1_tint_dist: Vec4,
    pub layer2_hsla: Vec4,
    pub layer2_pan: Vec4,
    pub layer2_rot: Vec4,
    pub layer2_tint_dist: Vec4,
    pub layer3_hsla: Vec4,
    pub layer3_pan: Vec4,
    pub layer3_rot: Vec4,
    pub layer3_tint_dist: Vec4,
    pub layer1_tile: Vec4,
    pub layer3_tile: Vec4,
    pub dist_pan: Vec4,
    pub dist_rot: Vec4,
    pub projection_modes: Vec4,
    pub layer_blend_modes: Vec4,
    pub fresnel_params: Vec4,
    pub fresnel_blend_modes: Vec4,
    pub fresnel_hue0: Vec4,
    pub fresnel_hue1: Vec4,
    pub flat_colour: Vec4,
    pub bloom: Vec4,
    pub flags0: Vec4,
    pub flags1: Vec4,
    pub flags2: Vec4,
    pub flags3: Vec4,
    pub hue0: Vec4,
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub hue3: Vec4,
    pub clock_offset: f32,
    /// 1 when the effect fades into the fog even while it is opaque.
    pub fog_opaque: f32,
    /// 1 when there is a room ramp to read the fog from, which the extension
    /// fills in.
    pub has_room_ramp: f32,
    pub _pad_clock2: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnimatedVfxKey {
    pub is_alpha_blend: bool,
    pub has_layer2: bool,
    pub has_layer3: bool,
    pub has_distortion: bool,
    pub has_fresnel: bool,
    pub has_hue: bool,
}

impl From<&AnimatedVfxExt> for AnimatedVfxKey {
    fn from(ext: &AnimatedVfxExt) -> Self {
        Self {
            is_alpha_blend: ext.uniform.flags1.w > 0.5,
            has_layer2: ext.uniform.flags0.x > 0.5,
            has_layer3: ext.uniform.flags0.y > 0.5,
            has_distortion: ext.uniform.flags0.z > 0.5,
            has_fresnel: ext.uniform.flags0.w > 0.5,
            has_hue: ext.uniform.flags2.w > 0.5,
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(AnimatedVfxKey)]
#[data(100, AnimatedVfxUniform, binding_array(109))]
#[bindless(index_table(range(100..108), binding(108)))]
pub struct AnimatedVfxExt {
    pub uniform: AnimatedVfxUniform,
    #[texture(101)]
    #[sampler(102)]
    pub rotation_map1: Option<Handle<Image>>,
    #[texture(103)]
    #[sampler(104)]
    pub layer2: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub layer3: Option<Handle<Image>>,
    /// The room's ramp, whose last row holds the fog. No fog without one.
    #[texture(107)]
    pub room_ramp: Option<Handle<Image>>,
}

impl From<&AnimatedVfxExt> for AnimatedVfxUniform {
    fn from(ext: &AnimatedVfxExt) -> Self {
        let mut uniform = ext.uniform;
        uniform.has_room_ramp = if ext.room_ramp.is_some() { 1.0 } else { 0.0 };
        uniform
    }
}

impl AnimatedVfxUniform {
    pub fn from_anim_vfx(
        v: &fmt_swtor::mat::AnimVfx,
        flat_colour: [f32; 4],
        hue_stops: Option<[[f32; 4]; 4]>,
        has_rotation_map: bool,
    ) -> Self {
        let f = |b: bool| if b { 1.0 } else { 0.0 };
        let v4 = Vec4::from_array;
        let [h0, h1, h2, h3] = hue_stops.unwrap_or([
            [0.0, 0.0, 0.0, 0.0],
            [0.33, 0.33, 0.33, 0.333],
            [0.67, 0.67, 0.67, 0.667],
            [1.0, 1.0, 1.0, 1.0],
        ]);
        Self {
            layer1_hsla: v4(v.layers[0].hsla),
            layer1_pan: v4(v.layers[0].pan),
            layer1_rot: v4(v.layers[0].rot),
            layer1_tint_dist: v4(v.layers[0].tint_dist),
            layer2_hsla: v4(v.layers[1].hsla),
            layer2_pan: v4(v.layers[1].pan),
            layer2_rot: v4(v.layers[1].rot),
            layer2_tint_dist: v4(v.layers[1].tint_dist),
            layer3_hsla: v4(v.layers[2].hsla),
            layer3_pan: v4(v.layers[2].pan),
            layer3_rot: v4(v.layers[2].rot),
            layer3_tint_dist: v4(v.layers[2].tint_dist),
            layer1_tile: v4(v.layer1_tile),
            layer3_tile: v4(v.layer3_tile),
            dist_pan: v4(v.distortion_pan),
            dist_rot: v4(v.distortion_rot),
            projection_modes: v4(v.projection_modes),
            layer_blend_modes: v4(v.layer_blend_modes),
            fresnel_params: v4(v.fresnel_params),
            fresnel_blend_modes: v4(v.fresnel_blend_modes),
            fresnel_hue0: v4(v.fresnel_hue0),
            fresnel_hue1: v4(v.fresnel_hue1),
            flat_colour: v4(flat_colour),
            bloom: Vec4::new(v.bloom[0], v.bloom[1], v.diffuse_alpha_max, v.alpha_ref),
            flags0: Vec4::new(
                f(v.layers[1].enable),
                f(v.layers[2].enable),
                f(v.distortion_enable),
                f(v.fresnel_enable),
            ),
            flags1: Vec4::new(
                f(v.layers[0].tint_only),
                f(v.layers[0].alpha_invert),
                f(v.layers[0].ignore_alpha),
                f(v.is_alpha_blend),
            ),
            flags2: Vec4::new(
                f(v.layers[1].tint_only),
                f(v.layers[1].alpha_invert),
                f(v.layers[1].ignore_alpha),
                f(v.is_hueable && hue_stops.is_some()),
            ),
            flags3: Vec4::new(
                f(v.layers[2].tint_only),
                f(v.layers[2].alpha_invert),
                f(v.layers[2].ignore_alpha),
                f(has_rotation_map),
            ),
            hue0: v4(h0),
            hue1: v4(h1),
            hue2: v4(h2),
            hue3: v4(h3),
            clock_offset: v.clock_random_offset[0],
            fog_opaque: f(v.fog_enable),
            has_room_ramp: 0.0,
            _pad_clock2: 0.0,
        }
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

impl AnimatedVfxExt {
    /// Specializes the render pipeline for `AnimatedVfxExt`, leaving Bevy's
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
            (Mesh::ATTRIBUTE_NORMAL, 1, "AVFX_NORMAL"),
            (Mesh::ATTRIBUTE_UV_0, 2, "AVFX_UV0"),
            (Mesh::ATTRIBUTE_COLOR, 3, "VERTEX_COLORS"),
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
            (Some(BlendState::ALPHA_BLENDING), false, "AVFX_ALPHA_BLEND")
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
                "AVFX_ADDITIVE",
            )
        } else {
            (None, true, "AVFX_OPAQUE")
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
        // The colour of a see-through effect holds its bloom already. A solid
        // effect writes its bloom amount into the alpha.
        if blend_state.is_some() {
            crate::upgrades::effect_alpha_channel_blend(descriptor);
        }

        // A picture drawn with several samples to a pixel has no bloom pass, and
        // its alpha is its coverage. See `crate::upgrades`.
        if descriptor.multisample.count > 1 {
            defs.push("AVFX_COVERAGE_ALPHA");
        }

        for def in defs {
            descriptor.vertex.shader_defs.push(def.into());
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push(def.into());
            }
        }
        if let Some(fragment) = descriptor.fragment.as_mut() {
            let vfx_key = key.bind_group_data;
            if vfx_key.has_layer2 {
                fragment.shader_defs.push("AVFX_LAYER2".into());
            }
            if vfx_key.has_layer3 {
                fragment.shader_defs.push("AVFX_LAYER3".into());
            }
            if vfx_key.has_distortion {
                fragment.shader_defs.push("AVFX_DISTORTION".into());
            }
            if vfx_key.has_fresnel {
                fragment.shader_defs.push("AVFX_FRESNEL".into());
            }
            if vfx_key.has_hue {
                fragment.shader_defs.push("AVFX_HUE".into());
            }
        }
        Ok(())
    }
}

impl MaterialExtension for AnimatedVfxExt {
    fn vertex_shader() -> ShaderRef {
        "embedded://viewer/animated_vfx.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/animated_vfx.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        Self::specialize_pipeline(descriptor, layout, key)
    }
}

#[derive(Debug, Clone)]
pub struct LayeredVfx {
    pub ext: AnimatedVfxExt,
}

static LAYERED_VFX: LazyLock<Mutex<HashMap<AssetId<StandardMaterial>, LayeredVfx>>> =
    LazyLock::new(Default::default);

pub fn register(material: AssetId<StandardMaterial>, layered: LayeredVfx) {
    if let Ok(mut map) = LAYERED_VFX.lock() {
        map.insert(material, layered);
    }
}

pub fn layered(material: AssetId<StandardMaterial>) -> Option<LayeredVfx> {
    LAYERED_VFX.lock().ok()?.get(&material).cloned()
}

#[derive(Resource, Default)]
struct Upgraded(
    HashMap<(AssetId<StandardMaterial>, Option<AssetId<Image>>), Handle<AnimatedVfxMaterial>>,
);

impl crate::upgrades::ForgetMaterials for Upgraded {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
        if let Ok(mut layered) = LAYERED_VFX.lock() {
            layered.retain(|id, _| !gone.contains(id));
        }
    }
}

pub struct AnimatedVfxPlugin;

impl Plugin for AnimatedVfxPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "animated_vfx.wgsl");
        app.add_plugins(MaterialPlugin::<AnimatedVfxMaterial>::default())
            .init_resource::<Upgraded>()
            .add_systems(PostUpdate, upgrade_animated_vfx)
            .add_systems(PostUpdate, crate::upgrades::prune::<Upgraded>);
        if !app.is_plugin_added::<crate::animated_flipbook::AnimatedFlipbookPlugin>() {
            app.add_plugins(crate::animated_flipbook::AnimatedFlipbookPlugin);
        }
    }
}

#[allow(clippy::type_complexity)]
fn upgrade_animated_vfx(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>),
        Changed<MeshMaterial3d<StandardMaterial>>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut vfx_materials: ResMut<Assets<AnimatedVfxMaterial>>,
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
            let handle = vfx_materials.add(AnimatedVfxMaterial {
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
    use bevy::render::settings::WgpuFeatures;
    use bevy::shader::{
        Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal, ValidateShader,
    };

    fn test_asset_id(n: u128) -> AssetId<Shader> {
        AssetId::Uuid {
            uuid: Uuid::from_u128(0x5074_0000_0000_4000_8000_0000_0000_0000 | n),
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

    fn register_pbr_stubs(cache: &mut ShaderCache<(), ()>) {
        let stubs: &[(&str, &str)] = &[
            (
                "bevy_pbr::mesh_view_types",
                r#"
#define_import_path bevy_pbr::mesh_view_types
struct View {
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    world_position: vec3<f32>,
}
struct Globals {
    time: f32,
}
"#,
            ),
            (
                "bevy_pbr::mesh_view_bindings",
                r#"
#define_import_path bevy_pbr::mesh_view_bindings
#import bevy_pbr::mesh_view_types::{View, Globals}
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(3) var<uniform> globals: Globals;
"#,
            ),
            (
                "bevy_pbr::mesh_functions",
                r#"
#define_import_path bevy_pbr::mesh_functions
fn get_world_from_local(instance_index: u32) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(1.0, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, 1.0, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}
fn mesh_position_local_to_world(world_from_local: mat4x4<f32>, vertex_position: vec4<f32>) -> vec4<f32> {
    return world_from_local * vertex_position;
}
fn mesh_normal_local_to_world(vertex_normal: vec3<f32>, instance_index: u32) -> vec3<f32> {
    return vertex_normal;
}
fn get_tag(instance_index: u32) -> u32 {
    return 0u;
}
"#,
            ),
            (
                "bevy_pbr::view_transformations",
                r#"
#define_import_path bevy_pbr::view_transformations
fn position_world_to_clip(world_pos: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(world_pos, 1.0);
}
fn depth_ndc_to_view_z(ndc_depth: f32) -> f32 {
    return -ndc_depth;
}
"#,
            ),
            (
                "bevy_pbr::prepass_utils",
                r#"
#define_import_path bevy_pbr::prepass_utils
fn prepass_depth(frag_coord: vec4<f32>, sample_index: u32) -> f32 {
    return 0.5;
}
"#,
            ),
            (
                "bevy_pbr::pbr_types",
                r#"
#define_import_path bevy_pbr::pbr_types
const STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT: u32 = 2u;
struct StandardMaterial {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    perceptual_roughness: f32,
    metallic: f32,
    flags: u32,
}
struct PbrInput {
    material: StandardMaterial,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    N: vec3<f32>,
    V: vec3<f32>,
    frag_coord: vec4<f32>,
    is_orthographic: bool,
    flags: u32,
}
"#,
            ),
            (
                "bevy_pbr::forward_io",
                r#"
#define_import_path bevy_pbr::forward_io
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) world_tangent: vec4<f32>,
    @location(4) uv_b: vec2<f32>,
    @location(5) @interpolate(flat) instance_index: u32,
}
struct FragmentOutput {
    @location(0) color: vec4<f32>,
}
"#,
            ),
            (
                "bevy_pbr::pbr_functions",
                r#"
#define_import_path bevy_pbr::pbr_functions
#import bevy_pbr::pbr_types::{PbrInput, StandardMaterial}
fn calculate_view(world_pos: vec4<f32>, is_ortho: bool) -> vec3<f32> {
    return vec3<f32>(0.0, 0.0, 1.0);
}
fn alpha_discard(mat: StandardMaterial, col: vec4<f32>) -> vec4<f32> {
    return col;
}
fn main_pass_post_lighting_processing(input: PbrInput, col: vec4<f32>) -> vec4<f32> {
    return col;
}
"#,
            ),
            (
                "bevy_pbr::mesh_bindings",
                r#"
#define_import_path bevy_pbr::mesh_bindings
struct Mesh {
    material_and_lightmap_bind_group_slot: u32,
}
@group(1) @binding(0) var<storage> mesh: array<Mesh>;
"#,
            ),
            (
                "bevy_render::bindless",
                r#"
#define_import_path bevy_render::bindless
#ifdef BINDLESS
@group(#{MATERIAL_BIND_GROUP}) @binding(51) var bindless_samplers_filtering: binding_array<sampler>;
@group(#{MATERIAL_BIND_GROUP}) @binding(55) var bindless_textures_2d: binding_array<texture_2d<f32>>;
@group(#{MATERIAL_BIND_GROUP}) @binding(56) var bindless_textures_2d_array: binding_array<texture_2d_array<f32>>;
#endif
"#,
            ),
            (
                "bevy_pbr::pbr_bindings",
                r#"
#define_import_path bevy_pbr::pbr_bindings
#import bevy_pbr::pbr_types::StandardMaterial
#ifdef BINDLESS
struct MaterialIndices {
    material: u32,
    base_color_texture: u32,
    base_color_sampler: u32,
}
@group(2) @binding(10) var<storage> material_indices: array<MaterialIndices>;
@group(2) @binding(11) var<storage> material_array: array<StandardMaterial>;
#else
@group(2) @binding(0) var<uniform> material: StandardMaterial;
@group(2) @binding(1) var base_color_texture: texture_2d<f32>;
@group(2) @binding(2) var base_color_sampler: sampler;
#endif
"#,
            ),
            (
                "bevy_pbr::pbr_fragment",
                r#"
#define_import_path bevy_pbr::pbr_fragment
#import bevy_pbr::forward_io::VertexOutput
#import bevy_pbr::pbr_types::PbrInput
fn pbr_input_from_standard_material(in: VertexOutput, is_front: bool) -> PbrInput {
    var out: PbrInput;
    out.world_position = in.world_position;
    out.world_normal = in.world_normal;
    out.N = in.world_normal;
    out.V = vec3<f32>(0.0, 0.0, 1.0);
    out.frag_coord = in.position;
    out.is_orthographic = false;
    out.flags = 0u;
    out.material.base_color = vec4<f32>(1.0);
    out.material.emissive = vec4<f32>(0.0);
    out.material.perceptual_roughness = 0.5;
    out.material.metallic = 0.0;
    out.material.flags = 0u;
    return out;
}
"#,
            ),
        ];
        for (idx, (name, src)) in stubs.iter().enumerate() {
            cache.set_shader(
                test_asset_id((idx + 1) as u128),
                Shader::from_wgsl(*src, *name),
            );
        }
    }

    #[test]
    fn anim_vfx_uniform_maps_clock_offset_and_keys() {
        let mat = fmt_swtor::mat::Material::read(
            r#"<Material>
                <Derived>AnimatedVFXAlphaBlendHueable</Derived>
                <AlphaMode>Blend</AlphaMode>
                <input><semantic>ClockRandomOffset</semantic><type>vector4</type><value>1.75,0,0,0</value></input>
                <input><semantic>FresnelEnable</semantic><type>bool</type><value>true</value></input>
                <input><semantic>fresnelParams</semantic><type>vector4</type><value>0.2,1.5,0.8,0.3</value></input>
            </Material>"#,
        )
        .expect("parse AnimatedVFX material");
        let vfx = mat.anim_vfx().expect("anim_vfx parsed");
        let u = AnimatedVfxUniform::from_anim_vfx(
            &vfx,
            [1.0, 0.5, 0.25, 0.8],
            Some([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.5],
                [0.0, 0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
            ]),
            true,
        );
        assert_eq!(u.clock_offset, 1.75);
        assert_eq!(u.flags1.w, 1.0);
        assert_eq!(u.flags2.w, 1.0);
        assert_eq!(u.flags3.w, 1.0);

        let ext = AnimatedVfxExt {
            uniform: u,
            rotation_map1: None,
            layer2: None,
            layer3: None,
            room_ramp: None,
        };
        assert!(AnimatedVfxKey::from(&ext).is_alpha_blend);
    }

    #[test]
    fn combat_fx_wgsl_shaders_compile_and_validate() {
        let mut cache = ShaderCache::new(
            (),
            WgpuFeatures::TEXTURE_BINDING_ARRAY
                | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
            DownlevelFlags::empty(),
            load_stub,
        );
        register_pbr_stubs(&mut cache);
        cache.set_shader(
            test_asset_id(98),
            Shader::from_wgsl(include_str!("swtor_tex.wgsl"), "viewer/swtor_tex.wgsl"),
        );
        cache.set_shader(
            test_asset_id(99),
            Shader::from_wgsl(
                r#"
#define_import_path viewer::swtor_lighting
#ifdef BINDLESS
fn swtor_apply_fog_no_sky(lit_srgb: vec3<f32>, world_pos: vec3<f32>, ramp_tex: u32) -> vec4<f32> { return vec4<f32>(lit_srgb, 0.0); }
#else
fn swtor_apply_fog_no_sky(lit_srgb: vec3<f32>, world_pos: vec3<f32>, ramp_tex: texture_2d<f32>) -> vec4<f32> { return textureLoad(ramp_tex, vec2<i32>(0, 0), 0) + vec4<f32>(lit_srgb, 0.0); }
#endif
"#,
                "viewer/swtor_lighting.wgsl",
            ),
        );

        let vfx_id = test_asset_id(201);
        cache.set_shader(
            vfx_id,
            Shader::from_wgsl(
                include_str!("animated_vfx.wgsl"),
                "viewer/animated_vfx.wgsl",
            ),
        );
        for defs in [
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AVFX_NORMAL".into(), true),
                ShaderDefVal::Bool("AVFX_UV0".into(), true),
                ShaderDefVal::Bool("VERTEX_COLORS".into(), true),
                ShaderDefVal::Bool("AVFX_ALPHA_BLEND".into(), true),
            ][..],
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AVFX_ADDITIVE".into(), true),
                ShaderDefVal::Bool("DEPTH_PREPASS".into(), true),
            ][..],
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AVFX_OPAQUE".into(), true),
            ][..],
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AVFX_OPAQUE".into(), true),
                ShaderDefVal::Bool("AVFX_COVERAGE_ALPHA".into(), true),
            ][..],
            &[ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2)][..],
        ] {
            for bindless in [false, true] {
                let mut vdefs = defs.to_vec();
                if bindless {
                    vdefs.push(ShaderDefVal::Bool("BINDLESS".into(), true));
                }
                if let Err(err) = cache.get(0, vfx_id, &vdefs) {
                    panic!(
                        "WGSL validation failed for animated_vfx.wgsl (bindless {bindless}): {err:?}"
                    );
                }
            }
        }

        let holo_id = test_asset_id(202);
        cache.set_shader(
            holo_id,
            Shader::from_wgsl(include_str!("hologram.wgsl"), "viewer/hologram.wgsl"),
        );
        let ghost_id = test_asset_id(203);
        cache.set_shader(
            ghost_id,
            Shader::from_wgsl(include_str!("force_ghost.wgsl"), "viewer/force_ghost.wgsl"),
        );
        let char_defs = &[
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
            ShaderDefVal::Bool("VERTEX_UVS".into(), true),
        ];
        for bindless in [false, true] {
            let mut cdefs = char_defs.to_vec();
            if bindless {
                cdefs.push(ShaderDefVal::Bool("BINDLESS".into(), true));
            }
            if let Err(err) = cache.get(0, holo_id, &cdefs) {
                panic!("WGSL validation failed for hologram.wgsl (bindless {bindless}): {err:?}");
            }
            if let Err(err) = cache.get(0, ghost_id, &cdefs) {
                panic!(
                    "WGSL validation failed for force_ghost.wgsl (bindless {bindless}): {err:?}"
                );
            }
        }
    }
}
