//! SWTOR `Ice` material plugin (`Ice#firstPass`).
//!
//! Evaluates SWTOR's tangent-space parallax-refracted mip-3 internal ice depth
//! sample combined with ramp lighting, Phong specular (`gloss.a * 63 + 1`),
//! stylized rim light, hemisphere sky reflection, and additive local lights.

use std::collections::HashMap;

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

use crate::bindless::Bindless;
use crate::swtor_lights::SwtorLocalLightsResource;
use crate::uber::{RoomLighting, SwtorRampTexture, find_room_lighting};

pub type IceMaterial = ExtendedMaterial<StandardMaterial, Bindless<IceMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct IceMaterialUniform {
    pub parallax_depth: f32,
    pub mip_lod: f32,
    /// 1 when the raw gloss map is bound.
    pub has_gloss: f32,
    /// 1 when the detail map's alpha weighs the reflection.
    pub has_mask: f32,
    /// The environment reflection's intensity, blur, contrast and gloss tint.
    pub reflection: Vec4,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct IceMaterialKey {
    pub reflects: bool,
}

impl From<&IceMaterialExt> for IceMaterialKey {
    fn from(ext: &IceMaterialExt) -> Self {
        Self {
            reflects: ext.reflection.x > 0.0,
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(IceMaterialKey)]
#[data(100, IceMaterialUniform, binding_array(113))]
#[bindless(index_table(range(100..112), binding(112)))]
pub struct IceMaterialExt {
    pub parallax_depth: f32,
    pub mip_lod: f32,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    #[texture(103, filterable = false)]
    pub local_lights: Handle<Image>,
    #[texture(104)]
    pub gobo_atlas_texture: Handle<Image>,
    #[texture(105)]
    pub falloff_ramp_texture: Handle<Image>,
    /// The room's lighting numbers, for the scrolling light mask.
    #[texture(106, filterable = false)]
    pub lighting: Handle<Image>,
    #[texture(107)]
    #[sampler(108)]
    pub cloud_texture: Handle<Image>,
    #[texture(109)]
    pub cloud_mask_texture: Handle<Image>,
    /// The raw gloss map, read with the diffuse map's coordinates.
    #[texture(110)]
    pub gloss_map: Handle<Image>,
    /// The diffuse map as the file has it, where the drawn one carries the
    /// opacity in its alpha.
    #[texture(111)]
    pub detail_map: Handle<Image>,
    pub has_gloss: bool,
    pub has_mask: bool,
    /// The environment reflection's intensity, blur, contrast and gloss
    /// tint. Zero draws none.
    pub reflection: Vec4,
}

impl From<&IceMaterialExt> for IceMaterialUniform {
    fn from(ext: &IceMaterialExt) -> Self {
        Self {
            parallax_depth: ext.parallax_depth,
            mip_lod: ext.mip_lod,
            has_gloss: f32::from(u8::from(ext.has_gloss)),
            has_mask: f32::from(u8::from(ext.has_mask)),
            reflection: ext.reflection,
        }
    }
}

impl MaterialExtension for IceMaterialExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/ice.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/ice.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if key.bind_group_data.reflects
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.shader_defs.push("SWTOR_WORLD_ENVMAP".into());
        }
        crate::upgrades::game_alpha_channel_blend(descriptor);
        Ok(())
    }
}

#[derive(Component, Clone, Copy, Default)]
pub struct IceMesh;

#[derive(Resource, Default)]
struct UpgradedIce(HashMap<(AssetId<StandardMaterial>, AssetId<Image>), Handle<IceMaterial>>);

impl crate::upgrades::ForgetMaterials for UpgradedIce {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
    }
}

pub struct IcePlugin;

impl Plugin for IcePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "ice.wgsl");
        app.add_plugins(MaterialPlugin::<IceMaterial>::default())
            .init_resource::<UpgradedIce>()
            .add_systems(PostUpdate, upgrade_ice_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedIce>);
    }
}

fn upgrade_ice_materials(
    mut commands: Commands,
    query: Query<(Entity, &MeshMaterial3d<StandardMaterial>), Added<IceMesh>>,
    room_lights: Query<&RoomLighting>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut ices: ResMut<Assets<IceMaterial>>,
    mut cache: ResMut<UpgradedIce>,
    ramp: Res<SwtorRampTexture>,
    local_lights: Res<SwtorLocalLightsResource>,
) {
    for (entity, mat) in &query {
        let id = mat.0.id();
        let room = ramp.room(find_room_lighting(entity, &room_lights, &parents));
        let key = (id, room.ramp.id());
        let handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let surface = crate::world_surface::surface(id).unwrap_or_default();
            let h = ices.add(IceMaterial {
                base: base.clone(),
                extension: Bindless(IceMaterialExt {
                    parallax_depth: 25.0 * 0.00195312,
                    mip_lod: 3.0,
                    ramp_texture: room.ramp,
                    local_lights: local_lights.lights.clone(),
                    gobo_atlas_texture: local_lights.gobo_atlas.clone(),
                    falloff_ramp_texture: local_lights.falloff_ramp_atlas.clone(),
                    lighting: room.lighting,
                    cloud_texture: room.cloud_texture,
                    cloud_mask_texture: room.cloud_mask_texture,
                    has_gloss: surface.gloss.is_some(),
                    has_mask: surface.detail.is_some(),
                    gloss_map: surface.gloss.unwrap_or_default(),
                    detail_map: surface.detail.unwrap_or_default(),
                    reflection: surface.reflection,
                }),
            });
            cache.0.insert(key, h.clone());
            h
        } else {
            continue;
        };
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert(MeshMaterial3d(handle));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::upgrades::ForgetMaterials;

    #[test]
    fn forget_materials_prunes_despawned_ice_entries() {
        let mut mats = Assets::<StandardMaterial>::default();
        let mut imgs = Assets::<Image>::default();
        let gone_mat = mats.add(StandardMaterial::default()).id();
        let live_mat = mats.add(StandardMaterial::default()).id();
        let ramp = imgs.add(Image::default()).id();

        let mut cache = UpgradedIce::default();
        cache.0.insert((gone_mat, ramp), Handle::default());
        cache.0.insert((live_mat, ramp), Handle::default());

        let mut gone = HashSet::new();
        gone.insert(gone_mat);
        cache.forget(&gone);

        assert!(!cache.0.contains_key(&(gone_mat, ramp)));
        assert!(cache.0.contains_key(&(live_mat, ramp)));
    }
}
