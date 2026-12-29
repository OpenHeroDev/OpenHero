//! Custom Bevy PBR material extension for character hair (`HairC`).
//!
//! Adds strand-aligned anisotropic sheen and Fresnel rim lighting driven by
//! the `.mat` `RimWidth` and `RimStrength` parameters.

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

/// A `StandardMaterial` extended with SWTOR's `HairC` shading.
pub type HairMaterial = ExtendedMaterial<StandardMaterial, Bindless<HairMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct HairMaterialUniform {
    pub rim_width: f32,
    pub rim_strength: f32,
    pub dissolve_factor: f32,
    pub has_direction_map: u32,
    /// Clamped `[0, 1]` `(intensity, blur, contrast, spec_influence)` for `#envmap`.
    pub reflection_params: Vec4,
    /// Bit 0 = GPU `HuePixel` diffuse recolouring, bit 1 = GPU palette gloss
    /// tinting.
    pub palette_flags: u32,
    pub _pad0: u32,
    pub _pad1: u32,
    pub _pad2: u32,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct HairMaterialKey {
    pub dissolve_active: bool,
    pub use_palette: bool,
    /// The reduced shader tier ([`crate::uber::is_minspec_shader_tier`]).
    pub minspec: bool,
}

impl From<&HairMaterialExt> for HairMaterialKey {
    fn from(ext: &HairMaterialExt) -> Self {
        Self {
            dissolve_active: ext.dissolve_factor > 0.001,
            use_palette: ext.palette_flags != 0,
            minspec: crate::uber::is_minspec_shader_tier(),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(HairMaterialKey)]
#[data(100, HairMaterialUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct HairMaterialExt {
    pub rim_width: f32,
    pub rim_strength: f32,
    pub dissolve_factor: f32,
    /// Bit 0 = has `direction_map`, bit 1 = has `gloss_map`, bit 2 = has `palette_mask`,
    /// bit 3 = `#usesFur`.
    pub has_direction_map: u32,
    pub reflection_params: Vec4,
    pub palette_flags: u32,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
    #[texture(101)]
    #[sampler(102)]
    pub direction_map: Option<Handle<Image>>,
    #[texture(103)]
    #[sampler(104)]
    pub ramp_texture: Handle<Image>,
    #[texture(105)]
    #[sampler(106)]
    pub gloss_map: Option<Handle<Image>>,
    #[texture(107)]
    #[sampler(108)]
    pub palette_mask: Option<Handle<Image>>,
    #[texture(109)]
    #[sampler(110)]
    pub palette_map: Option<Handle<Image>>,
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

impl From<&HairMaterialExt> for HairMaterialUniform {
    fn from(ext: &HairMaterialExt) -> Self {
        Self {
            rim_width: ext.rim_width,
            rim_strength: ext.rim_strength,
            dissolve_factor: ext.dissolve_factor,
            has_direction_map: ext.has_direction_map,
            reflection_params: ext.reflection_params,
            palette_flags: ext.palette_flags,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
            palette1_hsbc: ext.palette1_hsbc,
            palette2_hsbc: ext.palette2_hsbc,
            palette1_spec: ext.palette1_spec,
            palette2_spec: ext.palette2_spec,
            palette1_metal_spec: ext.palette1_metal_spec,
            palette2_metal_spec: ext.palette2_metal_spec,
        }
    }
}

impl MaterialExtension for HairMaterialExt {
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
                fragment.shader_defs.push("SWTOR_DISSOLVE_HAIR".into());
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
        "embedded://viewer/hair.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/hair.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

/// Marker attached to hair mesh entities so `HairPlugin` upgrades their
/// `StandardMaterial` into a `HairMaterial`.
#[derive(Component, Clone)]
pub struct HairMesh {
    pub rim_width: f32,
    pub rim_strength: f32,
    pub direction_map: Option<Handle<Image>>,
    pub gloss_map: Option<Handle<Image>>,
    pub palette_mask: Option<Handle<Image>>,
    pub uses_fur: bool,
    pub reflection_params: Vec4,
}

/// Optional GPU `HuePixel` palette parameters attached alongside [`HairMesh`].
#[derive(Component, Clone, Default)]
pub struct HairPalette {
    pub palette_map: Option<Handle<Image>>,
    pub palette_flags: u32,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
}

#[derive(Resource, Default)]
struct UpgradedHair(
    HashMap<
        (
            AssetId<StandardMaterial>,
            [u32; 2],
            AssetId<Image>,
            AssetId<Image>,
        ),
        Handle<HairMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedHair {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded hair fragment shader, `HairMaterial` plugin, and the
/// automatic upgrade system for tagged hair meshes.
pub struct HairPlugin;

impl Plugin for HairPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "hair.wgsl");
        app.add_plugins(MaterialPlugin::<HairMaterial>::default())
            .init_resource::<UpgradedHair>()
            .add_systems(PostUpdate, upgrade_hair_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedHair>);
    }
}

fn upgrade_hair_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            &HairMesh,
            Option<&HairPalette>,
        ),
        crate::upgrades::Rebuild<HairMesh>,
    >,
    room_lights: Query<&RoomLighting>,
    disable_self: Query<&DisableSelfShadowing>,
    shadow_ids: Query<&ShadowId>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut hairs: ResMut<Assets<HairMaterial>>,
    mut cache: ResMut<UpgradedHair>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat, hair, palette) in &query {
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
                hair.rim_width.to_bits(),
                hair.rim_strength.to_bits()
                    ^ ((u32::from(no_self_shadow) << 16) | (shadow_id & 0x7fff)),
            ],
            ramp_handle.id(),
            lighting_handle.id(),
        );
        let hair_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let mut flags = 0u32;
            if hair.direction_map.is_some() {
                flags |= 1;
            }
            if hair.gloss_map.is_some() {
                flags |= 2;
            }
            if hair.palette_mask.is_some() {
                flags |= 4;
            }
            if hair.uses_fur {
                flags |= 8;
            }
            if no_self_shadow {
                flags |= 1 << 16;
            }
            flags |= (shadow_id & 0x7fff) << 17;
            let pal = palette.cloned().unwrap_or_default();
            let handle = hairs.add(HairMaterial {
                base: base.clone(),
                extension: Bindless(HairMaterialExt {
                    rim_width: hair.rim_width,
                    rim_strength: hair.rim_strength,
                    dissolve_factor: 0.0,
                    has_direction_map: flags,
                    reflection_params: hair.reflection_params,
                    palette_flags: pal.palette_flags,
                    palette1_hsbc: pal.palette1_hsbc,
                    palette2_hsbc: pal.palette2_hsbc,
                    palette1_spec: pal.palette1_spec,
                    palette2_spec: pal.palette2_spec,
                    palette1_metal_spec: pal.palette1_metal_spec,
                    palette2_metal_spec: pal.palette2_metal_spec,
                    direction_map: hair.direction_map.clone(),
                    ramp_texture: ramp_handle,
                    gloss_map: hair.gloss_map.clone(),
                    palette_mask: hair.palette_mask.clone(),
                    palette_map: pal.palette_map,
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
            .insert(MeshMaterial3d(hair_handle));
    }
}
