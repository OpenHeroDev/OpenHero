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
use crate::uber::{RoomLighting, SwtorRampTexture, find_room_lighting};

pub type GlassMaterial = ExtendedMaterial<StandardMaterial, Bindless<GlassMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct GlassMaterialUniform {
    /// `GlassParams`: how much the rotation map's opacity covers, then the
    /// two ends of the reflection's edge ramp.
    pub glass_params: Vec4,
    /// The environment reflection's intensity, blur, contrast and gloss tint.
    pub reflection: Vec4,
    /// `x` is 1 when the raw gloss map is bound, `y` the most the glass
    /// covers.
    pub surface: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, GlassMaterialUniform, binding_array(113))]
#[bindless(index_table(range(100..112), binding(112)))]
pub struct GlassMaterialExt {
    pub glass_params: Vec4,
    pub reflection: Vec4,
    pub surface: Vec4,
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
    #[texture(110)]
    #[sampler(111)]
    pub gloss_map: Handle<Image>,
}

impl From<&GlassMaterialExt> for GlassMaterialUniform {
    fn from(ext: &GlassMaterialExt) -> Self {
        Self {
            glass_params: ext.glass_params,
            reflection: ext.reflection,
            surface: ext.surface,
        }
    }
}

impl MaterialExtension for GlassMaterialExt {
    /// Leaves the frame's alpha, which is the bloom amount of what lies behind;
    /// see [`crate::uber::keep_bloom_amount`].
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        crate::uber::keep_bloom_amount(descriptor);
        Ok(())
    }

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
    query: Query<(Entity, &MeshMaterial3d<StandardMaterial>), Added<GlassMesh>>,
    room_lights: Query<&RoomLighting>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut glasses: ResMut<Assets<GlassMaterial>>,
    mut cache: ResMut<UpgradedGlass>,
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
            let mut b = base.clone();
            if b.alpha_mode == AlphaMode::Opaque {
                b.alpha_mode = AlphaMode::Blend;
            }
            let surface = crate::world_surface::surface(id).unwrap_or_default();
            let h = glasses.add(GlassMaterial {
                base: b,
                extension: Bindless(GlassMaterialExt {
                    glass_params: surface.glass_params,
                    reflection: surface.reflection,
                    surface: Vec4::new(
                        f32::from(u8::from(surface.gloss.is_some())),
                        surface.alpha_max,
                        0.0,
                        0.0,
                    ),
                    ramp_texture: room.ramp,
                    local_lights: local_lights.lights.clone(),
                    gobo_atlas_texture: local_lights.gobo_atlas.clone(),
                    falloff_ramp_texture: local_lights.falloff_ramp_atlas.clone(),
                    lighting: room.lighting,
                    cloud_texture: room.cloud_texture,
                    cloud_mask_texture: room.cloud_mask_texture,
                    gloss_map: surface.gloss.unwrap_or_default(),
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
