//! Custom Bevy PBR material extension for `GarmentScrolling` character armor
//! and clothing with scrolling emissive `animatedTexture1` overlays.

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

/// A `StandardMaterial` extended with `GarmentScrolling` lighting and scrolling
/// `animatedTexture1` emissive modulation.
pub type GarmentScrollingMaterial =
    ExtendedMaterial<StandardMaterial, Bindless<GarmentScrollingMaterialExt>>;

pub const GS_FLAG_GLOSS_MAP: u32 = 1 << 0;
pub const GS_FLAG_ANIMATED_TEX: u32 = 1 << 1;
pub const GS_FLAG_USES_FUR: u32 = 1 << 2;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct GarmentScrollingUniform {
    pub flags: u32,
    pub dissolve_factor: f32,
    pub clock_offset: f32,
    /// Bit 0 = GPU `HuePixel` diffuse recolouring, bit 1 = GPU palette gloss
    /// tinting, bit 2 = GPU `garment_metallic` evaluation.
    pub palette_flags: u32,
    pub scroll_speed: Vec4,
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
pub struct GarmentScrollingMaterialKey {
    pub dissolve_active: bool,
    pub use_palette: bool,
    /// The reduced shader tier ([`crate::uber::is_minspec_shader_tier`]).
    pub minspec: bool,
}

impl From<&GarmentScrollingMaterialExt> for GarmentScrollingMaterialKey {
    fn from(ext: &GarmentScrollingMaterialExt) -> Self {
        Self {
            dissolve_active: ext.dissolve_factor > 0.001,
            use_palette: ext.palette_flags != 0,
            minspec: crate::uber::is_minspec_shader_tier(),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(GarmentScrollingMaterialKey)]
#[data(100, GarmentScrollingUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct GarmentScrollingMaterialExt {
    pub flags: u32,
    pub dissolve_factor: f32,
    pub clock_offset: f32,
    pub palette_flags: u32,
    pub scroll_speed: Vec4,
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
    pub animated_tex: Option<Handle<Image>>,
    #[texture(107)]
    #[sampler(108)]
    pub palette_map: Option<Handle<Image>>,
    #[texture(109)]
    #[sampler(110)]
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

impl From<&GarmentScrollingMaterialExt> for GarmentScrollingUniform {
    fn from(ext: &GarmentScrollingMaterialExt) -> Self {
        Self {
            flags: ext.flags,
            dissolve_factor: ext.dissolve_factor,
            clock_offset: ext.clock_offset,
            palette_flags: ext.palette_flags,
            scroll_speed: ext.scroll_speed,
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

impl MaterialExtension for GarmentScrollingMaterialExt {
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
                fragment
                    .shader_defs
                    .push("SWTOR_DISSOLVE_GARMENT_SCROLLING".into());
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
        "embedded://viewer/garment_scrolling.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/garment_scrolling.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

/// Marker attached to `GarmentScrolling` character meshes.
#[derive(Component, Clone, Default)]
pub struct GarmentScrollingMesh {
    pub gloss_map: Option<Handle<Image>>,
    pub animated_tex: Option<Handle<Image>>,
    pub scroll_speed: Vec2,
    pub uses_fur: bool,
    pub reflection_params: Vec4,
}

/// Optional GPU `HuePixel` palette parameters attached alongside [`GarmentScrollingMesh`].
#[derive(Component, Clone, Default)]
pub struct GarmentScrollingPalette {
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
struct UpgradedGarmentScrolling(
    HashMap<
        (
            AssetId<StandardMaterial>,
            u32,
            AssetId<Image>,
            AssetId<Image>,
        ),
        Handle<GarmentScrollingMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedGarmentScrolling {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded `GarmentScrolling` shader and material upgrade system.
pub struct GarmentScrollingPlugin;

impl Plugin for GarmentScrollingPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "garment_scrolling.wgsl");
        app.add_plugins(MaterialPlugin::<GarmentScrollingMaterial>::default())
            .init_resource::<UpgradedGarmentScrolling>()
            .add_systems(PostUpdate, upgrade_garment_scrolling_materials)
            .add_systems(
                PostUpdate,
                crate::upgrades::prune::<UpgradedGarmentScrolling>,
            );
    }
}

fn upgrade_garment_scrolling_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            &GarmentScrollingMesh,
            Option<&GarmentScrollingPalette>,
        ),
        crate::upgrades::Rebuild<GarmentScrollingMesh>,
    >,
    room_lights: Query<&RoomLighting>,
    disable_self: Query<&DisableSelfShadowing>,
    shadow_ids: Query<&ShadowId>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut mats: ResMut<Assets<GarmentScrollingMaterial>>,
    mut cache: ResMut<UpgradedGarmentScrolling>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat, gs, palette) in &query {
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
            if gs.gloss_map.is_some() {
                flags |= GS_FLAG_GLOSS_MAP;
            }
            if gs.animated_tex.is_some() {
                flags |= GS_FLAG_ANIMATED_TEX;
            }
            if gs.uses_fur {
                flags |= GS_FLAG_USES_FUR;
            }
            if no_self_shadow {
                flags |= 1 << 16;
            }
            flags |= (shadow_id & 0x7fff) << 17;
            let pal = palette.cloned().unwrap_or_default();
            let handle = mats.add(GarmentScrollingMaterial {
                base: base.clone(),
                extension: Bindless(GarmentScrollingMaterialExt {
                    flags,
                    dissolve_factor: 0.0,
                    clock_offset: 0.0,
                    palette_flags: pal.palette_flags,
                    scroll_speed: Vec4::new(gs.scroll_speed.x, gs.scroll_speed.y, 0.0, 0.0),
                    reflection_params: gs.reflection_params,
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
                    gloss_map: gs.gloss_map.clone(),
                    animated_tex: gs.animated_tex.clone(),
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
            .insert(MeshMaterial3d(handle));
    }
}
