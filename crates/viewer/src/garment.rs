//! Custom Bevy PBR material extension for character clothing and armor (`Garment`).
//!
//! Implements SWTOR's `Garment` shader: forward and backward `pow(7)` metallic
//! sheen across `0.333`/`0.666` metallic bands, grazing metallic diffuse
//! darkening, Phong specular, character rim lighting, and hemisphere sky
//! reflection.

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

/// A `StandardMaterial` extended with SWTOR's `Garment` shader and opt-in CAS.
pub type GarmentMaterial = ExtendedMaterial<StandardMaterial, Bindless<GarmentMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct GarmentMaterialUniform {
    pub dissolve_factor: f32,
    /// Bit 0 = has `gloss_map`, bit 1 = `#usesFur`.
    pub has_gloss_map: u32,
    /// Bit 0 = GPU `HuePixel` diffuse recolouring, bit 1 = GPU palette gloss
    /// tinting, bit 2 = GPU `garment_metallic` evaluation.
    pub palette_flags: u32,
    pub _pad1: f32,
    /// Clamped `[0, 1]` `(intensity, blur, contrast, spec_influence)` for `#envmap`.
    pub reflection_params: Vec4,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
    pub palette1_metal_adj: Vec4,
    pub palette2_metal_adj: Vec4,
    pub palette_env_adjust: Vec4,
    pub palette1_car_paint: Vec4,
    pub palette2_car_paint: Vec4,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct GarmentMaterialKey {
    pub dissolve_active: bool,
    pub use_palette: bool,
    /// The reduced shader tier ([`crate::uber::is_minspec_shader_tier`]).
    pub minspec: bool,
}

impl From<&GarmentMaterialExt> for GarmentMaterialKey {
    fn from(ext: &GarmentMaterialExt) -> Self {
        Self {
            dissolve_active: ext.dissolve_factor > 0.001,
            use_palette: ext.palette_flags != 0,
            minspec: crate::uber::is_minspec_shader_tier(),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(GarmentMaterialKey)]
#[data(100, GarmentMaterialUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct GarmentMaterialExt {
    pub dissolve_factor: f32,
    pub has_gloss_map: u32,
    pub palette_flags: u32,
    pub reflection_params: Vec4,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
    pub palette1_metal_adj: Vec4,
    pub palette2_metal_adj: Vec4,
    pub palette_env_adjust: Vec4,
    pub palette1_car_paint: Vec4,
    pub palette2_car_paint: Vec4,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    #[texture(103)]
    #[sampler(104)]
    pub gloss_map: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub palette_map: Option<Handle<Image>>,
    #[texture(107)]
    #[sampler(108)]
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

impl From<&GarmentMaterialExt> for GarmentMaterialUniform {
    fn from(ext: &GarmentMaterialExt) -> Self {
        Self {
            dissolve_factor: ext.dissolve_factor,
            has_gloss_map: ext.has_gloss_map,
            palette_flags: ext.palette_flags,
            _pad1: 0.0,
            reflection_params: ext.reflection_params,
            palette1_hsbc: ext.palette1_hsbc,
            palette2_hsbc: ext.palette2_hsbc,
            palette1_spec: ext.palette1_spec,
            palette2_spec: ext.palette2_spec,
            palette1_metal_spec: ext.palette1_metal_spec,
            palette2_metal_spec: ext.palette2_metal_spec,
            palette1_metal_adj: ext.palette1_metal_adj,
            palette2_metal_adj: ext.palette2_metal_adj,
            palette_env_adjust: ext.palette_env_adjust,
            palette1_car_paint: ext.palette1_car_paint,
            palette2_car_paint: ext.palette2_car_paint,
        }
    }
}

impl MaterialExtension for GarmentMaterialExt {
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
                fragment.shader_defs.push("SWTOR_DISSOLVE_GARMENT".into());
            }
            if key.bind_group_data.use_palette {
                fragment.shader_defs.push("USE_PALETTE".into());
            }
            if key.bind_group_data.minspec {
                fragment.shader_defs.push("MINSPEC".into());
            }
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/garment.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/garment.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

/// Marker attached to character garment/armor mesh entities so `GarmentPlugin`
/// upgrades their `StandardMaterial` into a `GarmentMaterial`.
#[derive(Component, Clone, Default)]
pub struct GarmentMesh {
    pub gloss_map: Option<Handle<Image>>,
    pub uses_fur: bool,
    pub reflection_params: Vec4,
}

/// Optional GPU `HuePixel` palette parameters attached alongside [`GarmentMesh`].
#[derive(Component, Clone, Default)]
pub struct GarmentPalette {
    pub palette_map: Option<Handle<Image>>,
    pub palette_mask: Option<Handle<Image>>,
    pub palette_flags: u32,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
    pub palette1_metal_adj: Vec4,
    pub palette2_metal_adj: Vec4,
    pub palette_env_adjust: Vec4,
    pub palette1_car_paint: Vec4,
    pub palette2_car_paint: Vec4,
}

#[derive(Resource, Default)]
struct UpgradedGarments(
    HashMap<
        (
            AssetId<StandardMaterial>,
            u32,
            AssetId<Image>,
            AssetId<Image>,
        ),
        Handle<GarmentMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedGarments {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded garment fragment shader, `GarmentMaterial` plugin,
/// and the automatic upgrade system for tagged character armor/clothing meshes.
pub struct GarmentPlugin;

impl Plugin for GarmentPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "garment.wgsl");
        app.add_plugins(MaterialPlugin::<GarmentMaterial>::default())
            .init_resource::<UpgradedGarments>()
            .add_systems(PostUpdate, upgrade_garment_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedGarments>);
    }
}

fn upgrade_garment_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            &GarmentMesh,
            Option<&GarmentPalette>,
        ),
        crate::upgrades::Rebuild<GarmentMesh>,
    >,
    room_lights: Query<&RoomLighting>,
    disable_self: Query<&DisableSelfShadowing>,
    shadow_ids: Query<&ShadowId>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut garments: ResMut<Assets<GarmentMaterial>>,
    mut cache: ResMut<UpgradedGarments>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat, garment, palette) in &query {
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
        let garment_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let mut flags = u32::from(garment.gloss_map.is_some());
            if garment.uses_fur {
                flags |= 2;
            }
            if no_self_shadow {
                flags |= 1 << 16;
            }
            flags |= (shadow_id & 0x7fff) << 17;
            let pal = palette.cloned().unwrap_or_default();
            let handle = garments.add(GarmentMaterial {
                base: base.clone(),
                extension: Bindless(GarmentMaterialExt {
                    dissolve_factor: 0.0,
                    has_gloss_map: flags,
                    palette_flags: pal.palette_flags,
                    reflection_params: garment.reflection_params,
                    palette1_hsbc: pal.palette1_hsbc,
                    palette2_hsbc: pal.palette2_hsbc,
                    palette1_spec: pal.palette1_spec,
                    palette2_spec: pal.palette2_spec,
                    palette1_metal_spec: pal.palette1_metal_spec,
                    palette2_metal_spec: pal.palette2_metal_spec,
                    palette1_metal_adj: pal.palette1_metal_adj,
                    palette2_metal_adj: pal.palette2_metal_adj,
                    palette_env_adjust: pal.palette_env_adjust,
                    palette1_car_paint: pal.palette1_car_paint,
                    palette2_car_paint: pal.palette2_car_paint,
                    ramp_texture: ramp_handle,
                    gloss_map: garment.gloss_map.clone(),
                    palette_map: pal.palette_map,
                    palette_mask: pal.palette_mask,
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
            .insert(MeshMaterial3d(garment_handle));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::ShaderType;

    /// The bloom pass multiplies the mask by the lit colour, so a character
    /// shader that weighs the mask by the light too would count it twice.
    #[test]
    fn character_highlights_bloom_by_their_gloss_alone() {
        for (name, shader) in [
            ("atlas_char", include_str!("atlas_char.wgsl")),
            ("creature", include_str!("creature.wgsl")),
            ("eye", include_str!("eye.wgsl")),
            ("garment", include_str!("garment.wgsl")),
            ("garment_scrolling", include_str!("garment_scrolling.wgsl")),
            ("hair", include_str!("hair.wgsl")),
            ("skin", include_str!("skin.wgsl")),
        ] {
            let calls: Vec<&str> = shader.split("swtor_spec_bloom(").skip(1).collect();
            assert!(!calls.is_empty(), "{name} has no bloom mask");
            for call in calls {
                assert!(
                    call.trim_start().starts_with("vec3<f32>(1.0),"),
                    "{name} weighs its bloom mask by the light"
                );
            }
        }
    }

    #[test]
    fn prepass_dissolve_uniform_sizes_match_rust_structs() {
        assert_eq!(GarmentMaterialUniform::min_size().get(), 208);
        assert_eq!(
            crate::garment_scrolling::GarmentScrollingUniform::min_size().get(),
            224
        );
        assert_eq!(crate::hair::HairMaterialUniform::min_size().get(), 144);
        assert_eq!(crate::skin::SkinMaterialUniform::min_size().get(), 176);
    }
}
