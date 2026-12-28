//! Custom Bevy PBR material extension for character skin (`SkinB`).
//!
//! Implements SWTOR's `SkinB#firstPass` shader: age normal map and 4-channel
//! masked animated wrinkle normal composition, 3-tap RGB-split subsurface ramp
//! lighting, `+0.1125` shadow lift, `0.625` specular scale, `FlushTone` and
//! `FleshBrightness` velvet sheen, stylized rim, hemisphere sky reflection,
//! and additive local lights.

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

/// A `StandardMaterial` extended with SWTOR's `SkinB` subsurface shading.
pub type SkinMaterial = ExtendedMaterial<StandardMaterial, Bindless<SkinMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct SkinMaterialUniform {
    pub flush_tone: Vec4,
    pub flesh_brightness: f32,
    pub dissolve_factor: f32,
    pub wrinkle_intensity: f32,
    pub flags: u32,
    pub wrinkle_mult1: Vec4,
    pub wrinkle_mult2: Vec4,
    pub normal_strength: f32,
}

/// Global multiplier for skin base normal map strength (`1.0`, `2.0`, or `4.0`).
#[derive(Resource, Debug, Clone, Copy)]
pub struct SkinNormalStrength(pub f32);

impl Default for SkinNormalStrength {
    fn default() -> Self {
        Self(1.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SkinMaterialKey {
    pub dissolve_active: bool,
}

impl From<&SkinMaterialExt> for SkinMaterialKey {
    fn from(ext: &SkinMaterialExt) -> Self {
        Self {
            dissolve_active: ext.dissolve_factor > 0.001,
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(SkinMaterialKey)]
#[data(100, SkinMaterialUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct SkinMaterialExt {
    pub flush_tone: Vec4,
    pub flesh_brightness: f32,
    pub dissolve_factor: f32,
    pub wrinkle_intensity: f32,
    /// Bit 0 = has `age_map`, bit 1 = has `wrinkle_map` + `wrinkle_mask`,
    /// bit 2 = has raw `_s.dds` `gloss_map`, bit 3 = `#usesFur`.
    pub flags: u32,
    pub wrinkle_mult1: Vec4,
    pub wrinkle_mult2: Vec4,
    pub normal_strength: f32,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    #[texture(103)]
    #[sampler(104)]
    pub age_map: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub wrinkle_map: Option<Handle<Image>>,
    #[texture(107)]
    #[sampler(108)]
    pub wrinkle_mask: Option<Handle<Image>>,
    #[texture(109)]
    #[sampler(110)]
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

impl From<&SkinMaterialExt> for SkinMaterialUniform {
    fn from(ext: &SkinMaterialExt) -> Self {
        Self {
            flush_tone: ext.flush_tone,
            flesh_brightness: ext.flesh_brightness,
            dissolve_factor: ext.dissolve_factor,
            wrinkle_intensity: ext.wrinkle_intensity,
            flags: ext.flags,
            wrinkle_mult1: ext.wrinkle_mult1,
            wrinkle_mult2: ext.wrinkle_mult2,
            normal_strength: ext.normal_strength,
        }
    }
}

impl MaterialExtension for SkinMaterialExt {
    /// Blended passes write alpha the way the game does; see
    /// [`crate::upgrades::game_alpha_channel_blend`].
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        crate::upgrades::game_alpha_channel_blend(descriptor);
        if key.bind_group_data.dissolve_active
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.shader_defs.push("PLAYER_DISSOLVE".into());
            fragment.shader_defs.push("SWTOR_DISSOLVE_SKIN".into());
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/skin.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/skin.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

/// Marker attached to skin mesh entities so `SkinPlugin` upgrades their
/// `StandardMaterial` into a `SkinMaterial`.
#[derive(Component, Clone)]
pub struct SkinMesh {
    pub flush_tone: Vec3,
    pub flesh_brightness: f32,
    pub age_map: Option<Handle<Image>>,
    pub wrinkle_map: Option<Handle<Image>>,
    pub wrinkle_mask: Option<Handle<Image>>,
    pub gloss_map: Option<Handle<Image>>,
    pub wrinkle_intensity: f32,
    pub wrinkle_mult1: [f32; 4],
    pub wrinkle_mult2: [f32; 4],
    pub uses_fur: bool,
}

#[derive(Resource, Default)]
struct UpgradedSkins(
    HashMap<
        (
            AssetId<StandardMaterial>,
            [u32; 4],
            AssetId<Image>,
            AssetId<Image>,
        ),
        Handle<SkinMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedSkins {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded skin fragment shader, `SkinMaterial` plugin, and the
/// automatic upgrade system for tagged skin meshes.
pub struct SkinPlugin;

impl Plugin for SkinPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "skin.wgsl");
        app.add_plugins(MaterialPlugin::<SkinMaterial>::default())
            .init_resource::<UpgradedSkins>()
            .init_resource::<SkinNormalStrength>()
            .add_systems(
                PostUpdate,
                (upgrade_skin_materials, sync_skin_normal_strength),
            )
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedSkins>);
    }
}

fn upgrade_skin_materials(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>, &SkinMesh),
        crate::upgrades::Rebuild<SkinMesh>,
    >,
    room_lights: Query<&RoomLighting>,
    disable_self: Query<&DisableSelfShadowing>,
    shadow_ids: Query<&ShadowId>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut skins: ResMut<Assets<SkinMaterial>>,
    mut cache: ResMut<UpgradedSkins>,
    ramp: Res<SwtorRampTexture>,
    normal_strength: Res<SkinNormalStrength>,
) {
    for (entity, mat, skin) in &query {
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
        let key = (
            id,
            [
                skin.flush_tone.x.to_bits(),
                skin.flush_tone.y.to_bits(),
                skin.flush_tone.z.to_bits(),
                skin.flesh_brightness.to_bits()
                    ^ ((u32::from(no_self_shadow) << 16) | (shadow_id & 0x7fff)),
            ],
            ramp_handle.id(),
            lighting_handle.id(),
        );
        let skin_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let mut flags = 0u32;
            if skin.age_map.is_some() {
                flags |= 1;
            }
            if skin.wrinkle_map.is_some() && skin.wrinkle_mask.is_some() {
                flags |= 2;
            }
            if skin.gloss_map.is_some() {
                flags |= 4;
            }
            if skin.uses_fur {
                flags |= 8;
            }
            if no_self_shadow {
                flags |= 1 << 16;
            }
            flags |= (shadow_id & 0x7fff) << 17;
            let handle = skins.add(SkinMaterial {
                base: base.clone(),
                extension: Bindless(SkinMaterialExt {
                    flush_tone: skin.flush_tone.extend(1.0),
                    flesh_brightness: skin.flesh_brightness,
                    dissolve_factor: 0.0,
                    wrinkle_intensity: skin.wrinkle_intensity,
                    flags,
                    wrinkle_mult1: Vec4::from_array(skin.wrinkle_mult1),
                    wrinkle_mult2: Vec4::from_array(skin.wrinkle_mult2),
                    normal_strength: normal_strength.0,
                    ramp_texture: ramp_handle,
                    age_map: skin.age_map.clone(),
                    wrinkle_map: skin.wrinkle_map.clone(),
                    wrinkle_mask: skin.wrinkle_mask.clone(),
                    gloss_map: skin.gloss_map.clone(),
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
            .insert(MeshMaterial3d(skin_handle));
    }
}

fn sync_skin_normal_strength(
    strength: Res<SkinNormalStrength>,
    mut skins: ResMut<Assets<SkinMaterial>>,
) {
    if !strength.is_changed() {
        return;
    }
    for (_, mat) in skins.iter_mut() {
        mat.extension.normal_strength = strength.0;
    }
}
