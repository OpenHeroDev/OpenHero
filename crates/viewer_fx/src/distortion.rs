//! Screen-space shockwave and Force-push distortion material (`Distortion`).

use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use viewer::bindless::Bindless;

/// Material implementing the `Distortion` (`DistortionPan`, `DistortionRot`) shader.
pub type DistortionMaterial = ExtendedMaterial<StandardMaterial, Bindless<DistortionExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct DistortionUniform {
    pub pan_xy_rot_z_scale_w: Vec4,
    pub strength_alpha_max: Vec4,
    pub fresnel_hue0: Vec4,
    pub has_second_map: u32,
    pub _pad0: u32,
    pub _pad1: u32,
    pub _pad2: u32,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, DistortionUniform, binding_array(104))]
#[bindless(index_table(range(100..103), binding(103)))]
pub struct DistortionExt {
    pub pan: Vec2,
    pub rot_speed: f32,
    pub uv_scale: f32,
    pub strength: f32,
    pub alpha_max: f32,
    pub fresnel_hue0: Vec4,
    pub has_second_map: u32,
    #[texture(101)]
    #[sampler(102)]
    pub second_map: Option<Handle<Image>>,
}

impl From<&DistortionExt> for DistortionUniform {
    fn from(ext: &DistortionExt) -> Self {
        Self {
            pan_xy_rot_z_scale_w: Vec4::new(ext.pan.x, ext.pan.y, ext.rot_speed, ext.uv_scale),
            strength_alpha_max: Vec4::new(ext.strength, ext.alpha_max, 0.0, 0.0),
            fresnel_hue0: ext.fresnel_hue0,
            has_second_map: ext.has_second_map,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        }
    }
}

impl MaterialExtension for DistortionExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer_fx/distortion.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    /// The shader puts the bloom in the colour itself; see
    /// [`viewer::upgrades::effect_alpha_channel_blend`].
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        viewer::upgrades::effect_alpha_channel_blend(descriptor);
        Ok(())
    }
}
