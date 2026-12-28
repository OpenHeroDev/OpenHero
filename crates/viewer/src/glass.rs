//! SWTOR `Glass` material plugin (`Glass#firstPass`).
//!
//! Evaluates Fresnel-driven reflective transparency, ramp lighting, Phong
//! specular (`gloss.a * 63 + 1`), hemisphere sky reflection, and SWTOR's
//! dynamic glass alpha (`opacity * glassParams.x + spec + luma(refl)`).

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::light::NotShadowCaster;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::bindless::Bindless;
use crate::swtor_lights::SwtorLocalLightsResource;
use crate::uber::{RoomLighting, SwtorRampTexture};

pub type GlassMaterial = ExtendedMaterial<StandardMaterial, Bindless<GlassMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct GlassMaterialUniform {
    pub glass_opacity_scale: f32,
    pub reflection_intensity: f32,
    pub _pad0: f32,
    pub _pad1: f32,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, GlassMaterialUniform, binding_array(107))]
#[bindless(index_table(range(100..106), binding(106)))]
pub struct GlassMaterialExt {
    pub glass_opacity_scale: f32,
    pub reflection_intensity: f32,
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

impl From<&GlassMaterialExt> for GlassMaterialUniform {
    fn from(ext: &GlassMaterialExt) -> Self {
        Self {
            glass_opacity_scale: ext.glass_opacity_scale,
            reflection_intensity: ext.reflection_intensity,
            _pad0: 0.0,
            _pad1: 0.0,
        }
    }
}

impl MaterialExtension for GlassMaterialExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/glass.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/glass.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

#[derive(Component, Clone, Copy, Default)]
pub struct GlassMesh;

#[derive(Resource, Default)]
struct UpgradedGlass(HashMap<(AssetId<StandardMaterial>, AssetId<Image>), Handle<GlassMaterial>>);

impl crate::upgrades::ForgetMaterials for UpgradedGlass {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
    }
}

pub struct GlassPlugin;

impl Plugin for GlassPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "glass.wgsl");
        app.add_plugins(MaterialPlugin::<GlassMaterial>::default())
            .init_resource::<UpgradedGlass>()
            .add_systems(PostUpdate, upgrade_glass_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedGlass>);
    }
}

fn upgrade_glass_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            Option<&RoomLighting>,
        ),
        Added<GlassMesh>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut glasses: ResMut<Assets<GlassMaterial>>,
    mut cache: ResMut<UpgradedGlass>,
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
            let mut b = base.clone();
            if b.alpha_mode == AlphaMode::Opaque {
                b.alpha_mode = AlphaMode::Blend;
            }
            let h = glasses.add(GlassMaterial {
                base: b,
                extension: Bindless(GlassMaterialExt {
                    glass_opacity_scale: 0.45,
                    reflection_intensity: 1.0,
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
            .insert((MeshMaterial3d(handle), NotShadowCaster));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::upgrades::ForgetMaterials;

    #[test]
    fn forget_materials_prunes_despawned_glass_entries() {
        let mut mats = Assets::<StandardMaterial>::default();
        let mut imgs = Assets::<Image>::default();
        let gone_mat = mats.add(StandardMaterial::default()).id();
        let live_mat = mats.add(StandardMaterial::default()).id();
        let ramp = imgs.add(Image::default()).id();

        let mut cache = UpgradedGlass::default();
        cache.0.insert((gone_mat, ramp), Handle::default());
        cache.0.insert((live_mat, ramp), Handle::default());

        let mut gone = HashSet::new();
        gone.insert(gone_mat);
        cache.forget(&gone);

        assert!(!cache.0.contains_key(&(gone_mat, ramp)));
        assert!(cache.0.contains_key(&(live_mat, ramp)));
    }
}
