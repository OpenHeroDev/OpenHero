//! Custom Bevy PBR material extension for `UberHueable` materials.
//!
//! Blends `hue1` and `hue2` into diffuse via `paletteMaskMap.rg` and applies
//! `paletteMaskMap.b` attenuation on top of `Uber` lighting, with `#usesFur`
//! and `*_fade` player dissolve support.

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

/// A `StandardMaterial` extended with `UberHueable` two-channel hue tinting.
pub type UberHueableMaterial = ExtendedMaterial<StandardMaterial, Bindless<UberHueableMaterialExt>>;

pub const UH_FLAG_GLOSS_MAP: u32 = 1 << 0;
pub const UH_FLAG_PALETTE_MASK: u32 = 1 << 1;
pub const UH_FLAG_USES_FUR: u32 = 1 << 2;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct UberHueableUniform {
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub flags: u32,
    pub dissolve_factor: f32,
    pub _pad0: f32,
    pub _pad1: f32,
    /// The environment reflection's intensity, blur, contrast and gloss tint.
    pub reflection: Vec4,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct UberHueableMaterialKey {
    pub dissolve_active: bool,
    /// The material asks for environment reflections.
    pub reflects: bool,
}

impl From<&UberHueableMaterialExt> for UberHueableMaterialKey {
    fn from(ext: &UberHueableMaterialExt) -> Self {
        Self {
            dissolve_active: ext.dissolve_factor > 0.001,
            reflects: ext.reflection.x > 0.0,
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(UberHueableMaterialKey)]
#[data(100, UberHueableUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct UberHueableMaterialExt {
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub flags: u32,
    pub dissolve_factor: f32,
    /// The environment reflection's intensity, blur, contrast and gloss
    /// tint. Zero draws none.
    pub reflection: Vec4,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    #[texture(103)]
    #[sampler(104)]
    pub gloss_map: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub palette_mask: Option<Handle<Image>>,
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

impl From<&UberHueableMaterialExt> for UberHueableUniform {
    fn from(ext: &UberHueableMaterialExt) -> Self {
        Self {
            hue1: ext.hue1,
            hue2: ext.hue2,
            flags: ext.flags,
            dissolve_factor: ext.dissolve_factor,
            _pad0: 0.0,
            _pad1: 0.0,
            reflection: ext.reflection,
        }
    }
}

impl MaterialExtension for UberHueableMaterialExt {
    /// Blended passes write alpha the way the game does; see
    /// [`crate::upgrades::game_alpha_channel_blend`].
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        crate::upgrades::game_alpha_channel_blend(descriptor);
        if key.bind_group_data.reflects
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.shader_defs.push("SWTOR_WORLD_ENVMAP".into());
        }
        if key.bind_group_data.dissolve_active
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.shader_defs.push("PLAYER_DISSOLVE".into());
            fragment
                .shader_defs
                .push("SWTOR_DISSOLVE_UBER_HUEABLE".into());
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/uber_hueable.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/uber_hueable.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

/// Marker attached to `UberHueable` mesh entities.
#[derive(Component, Clone, Default)]
pub struct UberHueableMesh {
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub gloss_map: Option<Handle<Image>>,
    pub palette_mask: Option<Handle<Image>>,
    pub uses_fur: bool,
}

#[derive(Resource, Default)]
struct UpgradedUberHueables(
    HashMap<
        (
            AssetId<StandardMaterial>,
            u32,
            AssetId<Image>,
            AssetId<Image>,
        ),
        Handle<UberHueableMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedUberHueables {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded `UberHueable` shader and material upgrade system.
pub struct UberHueablePlugin;

impl Plugin for UberHueablePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "uber_hueable.wgsl");
        app.add_plugins(MaterialPlugin::<UberHueableMaterial>::default())
            .init_resource::<UpgradedUberHueables>()
            .add_systems(PostUpdate, upgrade_uber_hueable_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedUberHueables>);
    }
}

fn upgrade_uber_hueable_materials(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>, &UberHueableMesh),
        crate::upgrades::Rebuild<UberHueableMesh>,
    >,
    room_lights: Query<&RoomLighting>,
    disable_self: Query<&DisableSelfShadowing>,
    shadow_ids: Query<&ShadowId>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut mats: ResMut<Assets<UberHueableMaterial>>,
    mut cache: ResMut<UpgradedUberHueables>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat, uh) in &query {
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
        let handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let mut flags = 0u32;
            if uh.gloss_map.is_some() {
                flags |= UH_FLAG_GLOSS_MAP;
            }
            if uh.palette_mask.is_some() {
                flags |= UH_FLAG_PALETTE_MASK;
            }
            if uh.uses_fur {
                flags |= UH_FLAG_USES_FUR;
            }
            if no_self_shadow {
                flags |= 1 << 16;
            }
            flags |= (shadow_id & 0x7fff) << 17;
            let handle = mats.add(UberHueableMaterial {
                base: base.clone(),
                extension: Bindless(UberHueableMaterialExt {
                    hue1: uh.hue1,
                    hue2: uh.hue2,
                    flags,
                    dissolve_factor: 0.0,
                    reflection: crate::world_surface::surface(id)
                        .map_or(Vec4::ZERO, |surface| surface.reflection),
                    ramp_texture: ramp_handle,
                    gloss_map: uh.gloss_map.clone(),
                    palette_mask: uh.palette_mask.clone(),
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
            .insert(MeshMaterial3d(handle));
    }
}
