//! Full-screen motion trail accumulation shader material (`PostAccumBlend`)
//! and camera overlay quad synced with [`crate::fx_batches::FxAccumTrailState`].

use bevy::light::NotShadowCaster;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use viewer::bindless::Bindless;

use crate::fx_batches::FxAccumTrailState;

/// Material implementing the `PostAccumBlend` screen-space accumulation blend.
pub type PostAccumBlendMaterial = ExtendedMaterial<StandardMaterial, Bindless<PostAccumBlendExt>>;

/// Marker component for the camera-attached full-screen `PostAccumBlend` overlay quad.
#[derive(Component)]
pub struct PostAccumBlendOverlay;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct PostAccumBlendUniform {
    pub tint: Vec4,
    pub decay_rate: f32,
    pub blend_weight: f32,
    pub enabled: u32,
    pub _pad0: u32,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, PostAccumBlendUniform, binding_array(102))]
#[bindless(index_table(range(100..101), binding(101)))]
pub struct PostAccumBlendExt {
    pub tint: Vec4,
    pub decay_rate: f32,
    pub blend_weight: f32,
    pub enabled: u32,
}

impl From<&PostAccumBlendExt> for PostAccumBlendUniform {
    fn from(ext: &PostAccumBlendExt) -> Self {
        Self {
            tint: ext.tint,
            decay_rate: ext.decay_rate,
            blend_weight: ext.blend_weight,
            enabled: ext.enabled,
            _pad0: 0,
        }
    }
}

impl MaterialExtension for PostAccumBlendExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer_fx/post_accum_blend.wgsl".into()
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

/// Ensures a camera-attached [`PostAccumBlendOverlay`] quad exists and syncs
/// [`FxAccumTrailState`] into its visibility and [`PostAccumBlendMaterial`] uniforms.
pub fn sync_post_accum_blend(
    mut commands: Commands,
    time: Res<Time>,
    mut state: ResMut<FxAccumTrailState>,
    cameras: Query<(Entity, Has<viewer::MainCamera>), With<Camera3d>>,
    mut overlays: Query<&mut Visibility, With<PostAccumBlendOverlay>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<PostAccumBlendMaterial>>,
) {
    let dt = time.delta_secs().min(0.1);
    if state.enabled {
        state.active_blend = (state.active_blend + dt * 5.0).min(1.0);
    } else if state.active_blend > 0.001 {
        let decay_per_frame = state.decay_rate.clamp(0.0, 0.99);
        let factor = decay_per_frame.powf((dt * 60.0).max(0.01));
        state.active_blend *= factor;
        if state.active_blend < 0.005 {
            state.active_blend = 0.0;
        }
    }
    let live = state.enabled || state.active_blend > 0.005;
    if overlays.is_empty()
        && let Some(cam) = crate::fx::view_camera(cameras.iter())
    {
        let quad = meshes.add(Rectangle::new(4.0, 4.0));
        let mat = mats.add(PostAccumBlendMaterial {
            base: StandardMaterial {
                base_color: Color::WHITE,
                specular_transmission: 0.95,
                ior: 1.0,
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                depth_bias: -1.0,
                ..default()
            },
            extension: Bindless(PostAccumBlendExt {
                tint: Vec4::new(state.tint[0], state.tint[1], state.tint[2], 1.0),
                decay_rate: state.decay_rate,
                blend_weight: state.active_blend,
                enabled: u32::from(live),
            }),
        });
        let overlay = commands
            .spawn((
                Mesh3d(quad),
                MeshMaterial3d(mat),
                Transform::from_xyz(0.0, 0.0, -0.25),
                if live {
                    Visibility::Visible
                } else {
                    Visibility::Hidden
                },
                NotShadowCaster,
                PostAccumBlendOverlay,
            ))
            .id();
        commands.entity(cam).add_child(overlay);
        return;
    }
    for mut vis in &mut overlays {
        let wanted = if live {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != wanted {
            *vis = wanted;
        }
    }
    if live || state.is_changed() {
        for (_, mat) in mats.iter_mut() {
            mat.extension.tint = Vec4::new(state.tint[0], state.tint[1], state.tint[2], 1.0);
            mat.extension.enabled = u32::from(live);
            mat.extension.decay_rate = state.decay_rate;
            mat.extension.blend_weight = state.active_blend;
        }
    }
}
