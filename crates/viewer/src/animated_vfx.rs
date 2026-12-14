//! SWTOR's three-layer `AnimatedVFX`, `AnimatedVFXAlphaBlend`, `AnimatedVFXHueable`,
//! and `AnimatedVFXAlphaBlendHueable` shaders.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use bevy::asset::embedded_asset;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;

pub type AnimatedVfxMaterial = ExtendedMaterial<StandardMaterial, AnimatedVfxExt>;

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
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[uniform(100, AnimatedVfxUniform)]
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
}

impl From<&AnimatedVfxExt> for AnimatedVfxUniform {
    fn from(ext: &AnimatedVfxExt) -> Self {
        ext.uniform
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
        }
    }
}

impl MaterialExtension for AnimatedVfxExt {
    fn vertex_shader() -> ShaderRef {
        "embedded://viewer/animated_vfx.wgsl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/animated_vfx.wgsl".into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let mut attributes = vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0)];
        let mut defs = Vec::new();
        for (attribute, location, def) in [
            (Mesh::ATTRIBUTE_NORMAL, 1, "AVFX_NORMAL"),
            (Mesh::ATTRIBUTE_UV_0, 2, "AVFX_UV0"),
        ] {
            if layout.0.contains(attribute) {
                attributes.push(attribute.at_shader_location(location));
                defs.push(def);
            }
        }
        descriptor.vertex.buffers = vec![layout.0.get_layout(&attributes)?];
        for def in defs {
            descriptor.vertex.shader_defs.push(def.into());
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push(def.into());
            }
        }
        Ok(())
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
struct Upgraded(HashMap<AssetId<StandardMaterial>, Handle<AnimatedVfxMaterial>>);

impl crate::upgrades::ForgetMaterials for Upgraded {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|id, _| !gone.contains(id));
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
) {
    for (entity, mat) in &query {
        let id = mat.0.id();
        let handle = if let Some(cached) = cache.0.get(&id) {
            cached.clone()
        } else {
            let Some(layers) = layered(id) else {
                continue;
            };
            let Some(base) = standard.get(id) else {
                continue;
            };
            let handle = vfx_materials.add(AnimatedVfxMaterial {
                base: base.clone(),
                extension: layers.ext,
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
