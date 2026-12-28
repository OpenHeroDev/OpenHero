//! SWTOR `Ice` material plugin (`Ice#firstPass`).
//!
//! Evaluates SWTOR's tangent-space parallax-refracted mip-3 internal ice depth
//! sample combined with ramp lighting, Phong specular (`gloss.a * 63 + 1`),
//! stylized rim light, hemisphere sky reflection, and additive local lights.

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::bindless::Bindless;
use crate::swtor_lights::SwtorLocalLightsResource;
use crate::uber::{RoomLighting, SwtorRampTexture};

pub type IceMaterial = ExtendedMaterial<StandardMaterial, Bindless<IceMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct IceMaterialUniform {
    pub parallax_depth: f32,
    pub mip_lod: f32,
    pub _pad0: f32,
    pub _pad1: f32,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, IceMaterialUniform, binding_array(107))]
#[bindless(index_table(range(100..106), binding(106)))]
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
}

impl From<&IceMaterialExt> for IceMaterialUniform {
    fn from(ext: &IceMaterialExt) -> Self {
        Self {
            parallax_depth: ext.parallax_depth,
            mip_lod: ext.mip_lod,
            _pad0: 0.0,
            _pad1: 0.0,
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
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            Option<&RoomLighting>,
        ),
        Added<IceMesh>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut ices: ResMut<Assets<IceMaterial>>,
    mut cache: ResMut<UpgradedIce>,
    ramp: Res<SwtorRampTexture>,
    local_lights: Res<SwtorLocalLightsResource>,
) {
    for (entity, mat, room_light) in &query {
        let id = mat.0.id();
        let ramp_handle = room_light
            .map(|r| r.0.ramp.clone())
            .unwrap_or_else(|| ramp.handle.clone());
        let key = (id, ramp_handle.id());
        let handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let h = ices.add(IceMaterial {
                base: base.clone(),
                extension: Bindless(IceMaterialExt {
                    parallax_depth: 25.0 * 0.00195312,
                    mip_lod: 3.0,
                    ramp_texture: ramp_handle,
                    local_lights: local_lights.lights.clone(),
                    gobo_atlas_texture: local_lights.gobo_atlas.clone(),
                    falloff_ramp_texture: local_lights.falloff_ramp_atlas.clone(),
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
