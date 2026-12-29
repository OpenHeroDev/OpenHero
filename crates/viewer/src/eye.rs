//! Custom Bevy PBR material extension for character eyes (`Eye`).
//!
//! Implements SWTOR's `Eye` dual-normal method from raw `rotationMap1` and
//! tinted `glossMap`: forward convex normal `N_fwd`, inverted-XY concave iris
//! normal `N_inv`, 35% half-Lambert wrap, `pow(9.0)` iris specular via
//! `reflect(-N_fwd, N_inv)`, and `pow(25.0)` corneal wet glint.

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::bindless::Bindless;
use crate::uber::{
    DisableSelfShadowing, RoomLighting, ShadowId, SwtorRampTexture, find_room_lighting,
    find_shadow_mask,
};

/// A `StandardMaterial` extended with SWTOR's `Eye` dual-normal shading.
pub type EyeMaterial = ExtendedMaterial<StandardMaterial, Bindless<EyeMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default)]
pub struct EyeMaterialUniform {
    /// Bit 0 = has raw `rotation_map`, bit 1 = has `gloss_map`.
    pub flags: u32,
    pub dissolve_factor: f32,
    pub _pad0: u32,
    pub _pad1: u32,
    /// Clamped `[0, 1]` `(intensity, blur, contrast, spec_influence)` for `#envmap`.
    pub reflection_params: Vec4,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct EyeMaterialKey {
    pub dissolve_active: bool,
    /// The reduced shader tier ([`crate::uber::is_minspec_shader_tier`]).
    pub minspec: bool,
}

impl From<&EyeMaterialExt> for EyeMaterialKey {
    fn from(ext: &EyeMaterialExt) -> Self {
        Self {
            dissolve_active: ext.dissolve_factor > 0.001,
            minspec: crate::uber::is_minspec_shader_tier(),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(EyeMaterialKey)]
#[data(100, EyeMaterialUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct EyeMaterialExt {
    pub flags: u32,
    pub dissolve_factor: f32,
    pub reflection_params: Vec4,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    #[texture(103)]
    #[sampler(104)]
    pub rotation_map: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub gloss_map: Option<Handle<Image>>,
    #[texture(120, filterable = false)]
    pub lighting: Handle<Image>,
    #[texture(121)]
    #[sampler(122)]
    pub cloud_texture: Handle<Image>,
    #[texture(123)]
    pub cloud_mask_texture: Handle<Image>,
    #[texture(125, filterable = false)]
    pub local_lights: Handle<Image>,
    #[texture(126)]
    pub gobo_atlas_texture: Handle<Image>,
    #[texture(127)]
    pub falloff_ramp_texture: Handle<Image>,
}

impl From<&EyeMaterialExt> for EyeMaterialUniform {
    fn from(ext: &EyeMaterialExt) -> Self {
        Self {
            flags: ext.flags,
            dissolve_factor: ext.dissolve_factor,
            _pad0: 0,
            _pad1: 0,
            reflection_params: ext.reflection_params,
        }
    }
}

impl MaterialExtension for EyeMaterialExt {
    /// Blended passes write alpha the way the game does; see
    /// [`crate::upgrades::game_alpha_channel_blend`].
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        crate::upgrades::game_alpha_channel_blend(descriptor);
        if let Some(fragment) = descriptor.fragment.as_mut() {
            if key.bind_group_data.dissolve_active {
                fragment.shader_defs.push("PLAYER_DISSOLVE".into());
                fragment.shader_defs.push("SWTOR_DISSOLVE_EYE".into());
            }
            if key.bind_group_data.minspec {
                fragment.shader_defs.push("MINSPEC".into());
            }
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/eye.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/eye.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

/// Marker attached to eyeball mesh entities so `EyePlugin` upgrades their
/// `StandardMaterial` into an `EyeMaterial`.
#[derive(Component, Clone, Default)]
pub struct EyeMesh {
    pub rotation_map: Option<Handle<Image>>,
    pub gloss_map: Option<Handle<Image>>,
    pub reflection_params: Vec4,
}

#[derive(Resource, Default)]
struct UpgradedEyes(
    HashMap<
        (
            AssetId<StandardMaterial>,
            u32,
            AssetId<Image>,
            AssetId<Image>,
        ),
        Handle<EyeMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedEyes {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded eye fragment shader, `EyeMaterial` plugin, and the
/// automatic upgrade system for tagged eyeball meshes.
pub struct EyePlugin;

impl Plugin for EyePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "eye.wgsl");
        app.add_plugins(MaterialPlugin::<EyeMaterial>::default())
            .init_resource::<UpgradedEyes>()
            .add_systems(PostUpdate, upgrade_eye_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedEyes>);
    }
}

fn upgrade_eye_materials(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>, &EyeMesh),
        crate::upgrades::Rebuild<EyeMesh>,
    >,
    room_lights: Query<&RoomLighting>,
    disable_self: Query<&DisableSelfShadowing>,
    shadow_ids: Query<&ShadowId>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut eyes: ResMut<Assets<EyeMaterial>>,
    mut cache: ResMut<UpgradedEyes>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat, eye) in &query {
        let id = mat.0.id();
        let (ramp_handle, lighting_handle, cloud_texture, cloud_mask_texture) =
            find_room_lighting(entity, &room_lights, &parents)
                .map(|r| {
                    (
                        r.0.ramp.clone(),
                        r.0.lighting.clone(),
                        r.0.cloud_texture.clone(),
                        r.0.cloud_mask_texture.clone(),
                    )
                })
                .unwrap_or_else(|| {
                    (
                        ramp.handle.clone(),
                        ramp.lighting.clone(),
                        ramp.cloud_texture.clone(),
                        ramp.cloud_mask_texture.clone(),
                    )
                });
        let (no_self_shadow, shadow_id) =
            find_shadow_mask(entity, &disable_self, &shadow_ids, &parents);
        let shadow_key = (u32::from(no_self_shadow) << 16) | (shadow_id & 0x7fff);
        let key = (id, shadow_key, ramp_handle.id(), lighting_handle.id());
        let eye_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let mut flags = 0u32;
            if eye.rotation_map.is_some() {
                flags |= 1;
            }
            if eye.gloss_map.is_some() {
                flags |= 2;
            }
            if no_self_shadow {
                flags |= 1 << 16;
            }
            flags |= (shadow_id & 0x7fff) << 17;
            let handle = eyes.add(EyeMaterial {
                base: base.clone(),
                extension: Bindless(EyeMaterialExt {
                    flags,
                    dissolve_factor: 0.0,
                    reflection_params: eye.reflection_params,
                    ramp_texture: ramp_handle,
                    rotation_map: eye.rotation_map.clone(),
                    gloss_map: eye.gloss_map.clone(),
                    lighting: lighting_handle,
                    cloud_texture,
                    cloud_mask_texture,
                    local_lights: ramp.local_lights.clone(),
                    gobo_atlas_texture: ramp.gobo_atlas.clone(),
                    falloff_ramp_texture: ramp.falloff_ramp_atlas.clone(),
                }),
            });
            cache.0.insert(key, handle.clone());
            handle
        } else {
            continue;
        };
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert(crate::upgrades::SourceMaterial(mat.0.clone()))
            .insert(MeshMaterial3d(eye_handle));
    }
}
