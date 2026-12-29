//! SWTOR's sprite-sheet `AnimatedFlipbook`, `AnimatedFlipbookAlphaBlend`,
//! `AnimatedFlipbookHueable`, and `AnimatedFlipbookAlphaBlendHueable` shaders.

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

use crate::bindless::Bindless;

pub type AnimatedFlipbookMaterial =
    ExtendedMaterial<StandardMaterial, Bindless<AnimatedFlipbookExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default)]
pub struct AnimatedFlipbookUniform {
    /// `[columns, rows, variable_fps_mode, fps]`.
    pub params: Vec4,
    /// `[start_frame, filter_range_begin, filter_range_end, render_start_time]`.
    pub range: Vec4,
    /// `FlipbookTintColor`.
    pub tint_color: Vec4,
    /// Runtime `diffuseFlatColorProp` tint.
    pub flat_colour: Vec4,
    /// `[bloom.x, bloom.y, diffuse_alpha_max, alpha_ref]`.
    pub bloom: Vec4,
    /// `[cross_fade_blend, enable_looping, using_range_filter, is_alpha_blend]`.
    pub flags: Vec4,
    /// `[is_hueable, random_start_frame, instance_seed, 0.0]`.
    pub hue_flags: Vec4,
    pub hue0: Vec4,
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub hue3: Vec4,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnimatedFlipbookKey {
    pub is_alpha_blend: bool,
}

impl From<&AnimatedFlipbookExt> for AnimatedFlipbookKey {
    fn from(ext: &AnimatedFlipbookExt) -> Self {
        Self {
            is_alpha_blend: ext.uniform.flags.w > 0.5,
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(AnimatedFlipbookKey)]
#[data(100, AnimatedFlipbookUniform, binding_array(102))]
#[bindless(index_table(range(100..101), binding(101)))]
pub struct AnimatedFlipbookExt {
    pub uniform: AnimatedFlipbookUniform,
}

impl From<&AnimatedFlipbookExt> for AnimatedFlipbookUniform {
    fn from(ext: &AnimatedFlipbookExt) -> Self {
        ext.uniform
    }
}

impl AnimatedFlipbookUniform {
    pub fn from_anim_flipbook(
        fb: &fmt_swtor::mat::AnimFlipbook,
        flat_colour: [f32; 4],
        hue_stops: Option<[[f32; 4]; 4]>,
        instance_seed: f32,
    ) -> Self {
        let f = |b: bool| if b { 1.0 } else { 0.0 };
        let v4 = Vec4::from_array;
        let resolved_hues = hue_stops.or_else(|| {
            fb.particle_hues.map(|[h0, h1, h2]| {
                let mut h3 = h2;
                h3[3] = (f64::from(h2[3]) + 0.001) as f32;
                [h0, h1, h2, h3]
            })
        });
        let has_hues = fb.is_hueable && resolved_hues.is_some();
        let [h0, h1, h2, h3] = resolved_hues.unwrap_or([
            [0.0, 0.0, 0.0, 0.0],
            [0.33, 0.33, 0.33, 0.333],
            [0.67, 0.67, 0.67, 0.667],
            [1.0, 1.0, 1.0, 1.0],
        ]);
        Self {
            params: v4(fb.params),
            range: Vec4::new(
                fb.start_frame,
                fb.filter_range_begin,
                fb.filter_range_end,
                fb.render_start_time,
            ),
            tint_color: v4(fb.tint_color),
            flat_colour: v4(flat_colour),
            bloom: Vec4::new(fb.bloom[0], fb.bloom[1], fb.diffuse_alpha_max, fb.alpha_ref),
            flags: Vec4::new(
                f(fb.cross_fade_blend),
                f(fb.enable_looping),
                f(fb.using_range_filter),
                f(fb.is_alpha_blend),
            ),
            hue_flags: Vec4::new(f(has_hues), f(fb.random_start_frame), instance_seed, 0.0),
            hue0: v4(h0),
            hue1: v4(h1),
            hue2: v4(h2),
            hue3: v4(h3),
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

impl AnimatedFlipbookExt {
    /// Specializes the render pipeline for `AnimatedFlipbookExt`, leaving Bevy's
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
            (Mesh::ATTRIBUTE_NORMAL, 1, "AFB_NORMAL"),
            (Mesh::ATTRIBUTE_UV_0, 2, "AFB_UV0"),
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
            (Some(BlendState::ALPHA_BLENDING), false, "AFB_ALPHA_BLEND")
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
                "AFB_ADDITIVE",
            )
        } else {
            (None, true, "AFB_OPAQUE")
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
            defs.push("AFB_COVERAGE_ALPHA");
        }

        for def in defs {
            descriptor.vertex.shader_defs.push(def.into());
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push(def.into());
            }
        }
        Ok(())
    }
}

impl MaterialExtension for AnimatedFlipbookExt {
    fn vertex_shader() -> ShaderRef {
        "embedded://viewer/animated_flipbook.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/animated_flipbook.wgsl".into()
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
pub struct LayeredFlipbook {
    pub ext: AnimatedFlipbookExt,
}

static LAYERED_FLIPBOOK: LazyLock<Mutex<HashMap<AssetId<StandardMaterial>, LayeredFlipbook>>> =
    LazyLock::new(Default::default);

pub fn register(material: AssetId<StandardMaterial>, flipbook: LayeredFlipbook) {
    if let Ok(mut map) = LAYERED_FLIPBOOK.lock() {
        map.insert(material, flipbook);
    }
}

pub fn layered(material: AssetId<StandardMaterial>) -> Option<LayeredFlipbook> {
    LAYERED_FLIPBOOK.lock().ok()?.get(&material).cloned()
}

#[derive(Resource, Default)]
struct Upgraded(HashMap<AssetId<StandardMaterial>, Handle<AnimatedFlipbookMaterial>>);

impl crate::upgrades::ForgetMaterials for Upgraded {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|id, _| !gone.contains(id));
        if let Ok(mut map) = LAYERED_FLIPBOOK.lock() {
            map.retain(|id, _| !gone.contains(id));
        }
    }
}

pub struct AnimatedFlipbookPlugin;

impl Plugin for AnimatedFlipbookPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "animated_flipbook.wgsl");
        app.add_plugins(MaterialPlugin::<AnimatedFlipbookMaterial>::default())
            .init_resource::<Upgraded>()
            .add_systems(PostUpdate, upgrade_animated_flipbook)
            .add_systems(PostUpdate, crate::upgrades::prune::<Upgraded>);
    }
}

#[allow(clippy::type_complexity)]
fn upgrade_animated_flipbook(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>),
        Changed<MeshMaterial3d<StandardMaterial>>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut flipbook_materials: ResMut<Assets<AnimatedFlipbookMaterial>>,
    mut cache: ResMut<Upgraded>,
) {
    for (entity, mat) in &query {
        let id = mat.0.id();
        let handle = if let Some(cached) = cache.0.get(&id) {
            cached.clone()
        } else {
            let Some(fb) = layered(id) else {
                continue;
            };
            let Some(base) = standard.get(id) else {
                continue;
            };
            let handle = flipbook_materials.add(AnimatedFlipbookMaterial {
                base: base.clone(),
                extension: Bindless(fb.ext),
            });
            cache.0.insert(id, handle.clone());
            handle
        };
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert(MeshMaterial3d(handle));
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
            uuid: Uuid::from_u128(0x5076_0000_0000_4000_8000_0000_0000_0000 | n),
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
    fn anim_flipbook_uniform_maps_hues_and_keys() {
        let mat = fmt_swtor::mat::Material::read(
            r#"<Material>
                <Derived>AnimatedFlipbookAlphaBlendHueable</Derived>
                <AlphaMode>Blend</AlphaMode>
                <input><semantic>AnimatedFlipbookParams</semantic><type>vector4</type><value>4,4,0,24</value></input>
                <input><semantic>CrossFadeBlend</semantic><type>bool</type><value>true</value></input>
                <input><semantic>ParticleHue0</semantic><type>vector4</type><value>1,0,0,0</value></input>
                <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0,1,0,0.5</value></input>
                <input><semantic>ParticleHue2</semantic><type>vector4</type><value>0,0,1,1</value></input>
            </Material>"#,
        )
        .expect("parse AnimatedFlipbook material");
        let fb = mat.anim_flipbook().expect("anim_flipbook parsed");
        let u = AnimatedFlipbookUniform::from_anim_flipbook(&fb, [1.0, 0.8, 0.6, 0.9], None, 0.42);
        assert_eq!(u.params, Vec4::new(4.0, 4.0, 0.0, 24.0));
        assert_eq!(u.flags.x, 1.0);
        assert_eq!(u.flags.w, 1.0);
        assert_eq!(u.hue_flags.x, 1.0);
        assert_eq!(u.hue_flags.z, 0.42);
        assert_eq!(u.hue0, Vec4::new(1.0, 0.0, 0.0, 0.0));
        assert_eq!(u.hue1, Vec4::new(0.0, 1.0, 0.0, 0.5));
        assert_eq!(u.hue2, Vec4::new(0.0, 0.0, 1.0, 1.0));
        assert!(u.hue3.w > u.hue2.w);

        let ext = AnimatedFlipbookExt { uniform: u };
        assert!(AnimatedFlipbookKey::from(&ext).is_alpha_blend);
    }

    #[test]
    fn animated_flipbook_wgsl_compiles_and_validates() {
        let mut cache = ShaderCache::new(
            (),
            WgpuFeatures::TEXTURE_BINDING_ARRAY
                | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
            DownlevelFlags::empty(),
            load_stub,
        );
        let stubs: &[(&str, &str)] = &[
            (
                "bevy_pbr::mesh_view_types",
                "#define_import_path bevy_pbr::mesh_view_types\nstruct Globals { time: f32, }\n",
            ),
            (
                "bevy_pbr::mesh_view_bindings",
                "#define_import_path bevy_pbr::mesh_view_bindings\n#import bevy_pbr::mesh_view_types::Globals\n@group(0) @binding(3) var<uniform> globals: Globals;\n",
            ),
            (
                "bevy_pbr::mesh_functions",
                "#define_import_path bevy_pbr::mesh_functions\nfn get_world_from_local(instance_index: u32) -> mat4x4<f32> { return mat4x4<f32>(vec4<f32>(1.0,0.0,0.0,0.0), vec4<f32>(0.0,1.0,0.0,0.0), vec4<f32>(0.0,0.0,1.0,0.0), vec4<f32>(0.0,0.0,0.0,1.0)); }\nfn mesh_position_local_to_world(world_from_local: mat4x4<f32>, vertex_position: vec4<f32>) -> vec4<f32> { return world_from_local * vertex_position; }\nfn mesh_normal_local_to_world(vertex_normal: vec3<f32>, instance_index: u32) -> vec3<f32> { return vertex_normal; }\n",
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
                "#define_import_path bevy_pbr::pbr_types\nstruct StandardMaterial { base_color: vec4<f32>, emissive: vec4<f32>, uv_transform: mat3x3<f32>, perceptual_roughness: f32, metallic: f32, flags: u32, }\n",
            ),
            (
                "bevy_pbr::forward_io",
                "#define_import_path bevy_pbr::forward_io\nstruct FragmentOutput { @location(0) color: vec4<f32>, }\n",
            ),
            (
                "bevy_pbr::mesh_bindings",
                "#define_import_path bevy_pbr::mesh_bindings\nstruct Mesh { material_and_lightmap_bind_group_slot: u32, }\n@group(1) @binding(0) var<storage> mesh: array<Mesh>;\n",
            ),
            (
                "bevy_render::bindless",
                "#define_import_path bevy_render::bindless\n#ifdef BINDLESS\n@group(#{MATERIAL_BIND_GROUP}) @binding(51) var bindless_samplers_filtering: binding_array<sampler>;\n@group(#{MATERIAL_BIND_GROUP}) @binding(55) var bindless_textures_2d: binding_array<texture_2d<f32>>;\n#endif\n",
            ),
            (
                "bevy_pbr::pbr_bindings",
                "#define_import_path bevy_pbr::pbr_bindings\n#import bevy_pbr::pbr_types::StandardMaterial\n#ifdef BINDLESS\nstruct MaterialIndices { material: u32, base_color_texture: u32, base_color_sampler: u32, }\n@group(2) @binding(10) var<storage> material_indices: array<MaterialIndices>;\n@group(2) @binding(11) var<storage> material_array: array<StandardMaterial>;\n#else\n@group(2) @binding(0) var<uniform> material: StandardMaterial;\n@group(2) @binding(1) var base_color_texture: texture_2d<f32>;\n@group(2) @binding(2) var base_color_sampler: sampler;\n#endif\n",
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
            Shader::from_wgsl(
                include_str!("animated_flipbook.wgsl"),
                "viewer/animated_flipbook.wgsl",
            ),
        );
        for defs in [
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AFB_NORMAL".into(), true),
                ShaderDefVal::Bool("AFB_UV0".into(), true),
                ShaderDefVal::Bool("AFB_ALPHA_BLEND".into(), true),
            ][..],
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AFB_ADDITIVE".into(), true),
                ShaderDefVal::Bool("DEPTH_PREPASS".into(), true),
            ][..],
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AFB_OPAQUE".into(), true),
            ][..],
            &[
                ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2),
                ShaderDefVal::Bool("AFB_OPAQUE".into(), true),
                ShaderDefVal::Bool("AFB_COVERAGE_ALPHA".into(), true),
            ][..],
            &[ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2)][..],
        ] {
            for bindless in [false, true] {
                let mut vdefs = defs.to_vec();
                if bindless {
                    vdefs.push(ShaderDefVal::Bool("BINDLESS".into(), true));
                }
                if let Err(err) = cache.get(0, id, &vdefs) {
                    panic!(
                        "WGSL validation failed for animated_flipbook.wgsl (bindless {bindless}): {err:?}"
                    );
                }
            }
        }
    }
}
