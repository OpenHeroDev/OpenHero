//! Custom Bevy PBR material extension for `Creature` characters and companions.
//!
//! Blends skin, hair/fur, and back-lit flush translucency per pixel via
//! `paletteMaskMap` (`r` = back-lit flush, `g` = skin, `b` = hair/fur) with
//! `directionMap` anisotropic fur/hair highlights, `#usesFur`, and `*_fade`.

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

/// A `StandardMaterial` extended with `Creature` skin/fur/flush shading.
pub type CreatureMaterial = ExtendedMaterial<StandardMaterial, Bindless<CreatureMaterialExt>>;

pub const CREATURE_FLAG_GLOSS_MAP: u32 = 1 << 0;
pub const CREATURE_FLAG_PALETTE_MASK: u32 = 1 << 1;
pub const CREATURE_FLAG_DIRECTION_MAP: u32 = 1 << 2;
pub const CREATURE_FLAG_USES_FUR: u32 = 1 << 3;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct CreatureMaterialUniform {
    /// `.rgb` = `FlushTone` in gamma space, `.w` = `FleshBrightness`.
    pub flush_tone: Vec4,
    pub flags: u32,
    pub dissolve_factor: f32,
    pub _pad0: f32,
    pub _pad1: f32,
    /// The environment reflection's intensity, blur, contrast and gloss tint.
    pub reflection: Vec4,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CreatureMaterialKey {
    pub dissolve_active: bool,
    /// The material asks for environment reflections.
    pub reflects: bool,
    /// The reduced shader tier ([`crate::uber::is_minspec_shader_tier`]).
    pub minspec: bool,
}

impl From<&CreatureMaterialExt> for CreatureMaterialKey {
    fn from(ext: &CreatureMaterialExt) -> Self {
        Self {
            dissolve_active: ext.dissolve_factor > 0.001,
            reflects: ext.reflection.x > 0.0,
            minspec: crate::uber::is_minspec_shader_tier(),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(CreatureMaterialKey)]
#[data(100, CreatureMaterialUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct CreatureMaterialExt {
    pub flush_tone: Vec4,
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
    #[texture(107)]
    #[sampler(108)]
    pub direction_map: Option<Handle<Image>>,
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

impl From<&CreatureMaterialExt> for CreatureMaterialUniform {
    fn from(ext: &CreatureMaterialExt) -> Self {
        Self {
            flush_tone: ext.flush_tone,
            flags: ext.flags,
            dissolve_factor: ext.dissolve_factor,
            _pad0: 0.0,
            _pad1: 0.0,
            reflection: ext.reflection,
        }
    }
}

impl MaterialExtension for CreatureMaterialExt {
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
                fragment.shader_defs.push("SWTOR_DISSOLVE_CREATURE".into());
            }
            if key.bind_group_data.reflects {
                fragment.shader_defs.push("SWTOR_WORLD_ENVMAP".into());
            }
            if key.bind_group_data.minspec {
                fragment.shader_defs.push("MINSPEC".into());
            }
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/creature.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/creature.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

/// Marker attached to `Creature` mesh entities.
#[derive(Component, Clone)]
pub struct CreatureMesh {
    pub flush_tone: Vec3,
    pub flesh_brightness: f32,
    pub gloss_map: Option<Handle<Image>>,
    pub palette_mask: Option<Handle<Image>>,
    pub direction_map: Option<Handle<Image>>,
    pub uses_fur: bool,
}

impl Default for CreatureMesh {
    fn default() -> Self {
        Self {
            flush_tone: Vec3::new(0.85, 0.35, 0.25),
            flesh_brightness: 0.1,
            gloss_map: None,
            palette_mask: None,
            direction_map: None,
            uses_fur: false,
        }
    }
}

#[derive(Resource, Default)]
struct UpgradedCreatures(
    HashMap<
        (
            AssetId<StandardMaterial>,
            u32,
            AssetId<Image>,
            AssetId<Image>,
        ),
        Handle<CreatureMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedCreatures {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded `Creature` shader and material upgrade system.
pub struct CreaturePlugin;

impl Plugin for CreaturePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "creature.wgsl");
        app.add_plugins(MaterialPlugin::<CreatureMaterial>::default())
            .init_resource::<UpgradedCreatures>()
            .add_systems(PostUpdate, upgrade_creature_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedCreatures>);
    }
}

fn upgrade_creature_materials(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>, &CreatureMesh),
        crate::upgrades::Rebuild<CreatureMesh>,
    >,
    room_lights: Query<&RoomLighting>,
    disable_self: Query<&DisableSelfShadowing>,
    shadow_ids: Query<&ShadowId>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut mats: ResMut<Assets<CreatureMaterial>>,
    mut cache: ResMut<UpgradedCreatures>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat, creature) in &query {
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
            if creature.gloss_map.is_some() {
                flags |= CREATURE_FLAG_GLOSS_MAP;
            }
            if creature.palette_mask.is_some() {
                flags |= CREATURE_FLAG_PALETTE_MASK;
            }
            if creature.direction_map.is_some() {
                flags |= CREATURE_FLAG_DIRECTION_MAP;
            }
            if creature.uses_fur {
                flags |= CREATURE_FLAG_USES_FUR;
            }
            if no_self_shadow {
                flags |= 1 << 16;
            }
            flags |= (shadow_id & 0x7fff) << 17;
            let handle = mats.add(CreatureMaterial {
                base: base.clone(),
                extension: Bindless(CreatureMaterialExt {
                    flush_tone: creature.flush_tone.extend(creature.flesh_brightness),
                    flags,
                    dissolve_factor: 0.0,
                    reflection: crate::world_surface::surface(id)
                        .map_or(Vec4::ZERO, |surface| surface.reflection),
                    ramp_texture: ramp_handle,
                    gloss_map: creature.gloss_map.clone(),
                    palette_mask: creature.palette_mask.clone(),
                    direction_map: creature.direction_map.clone(),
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
