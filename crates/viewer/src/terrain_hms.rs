//! Custom Bevy PBR material extension for outdoor SWTOR `.hms` terrain tiles.
//!
//! Blends up to three `.emt` environment layers (flat ground, macro variation,
//! and steep-slope cliff rock) over the terrain's heightfield meshes.

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::bindless::Bindless;
use crate::swtor_lights::SwtorLocalLightsResource;
use crate::uber::{RoomLighting, SwtorRampTexture};

/// A `StandardMaterial` extended with multi-layer `.hms` terrain blending.
pub type HmsTerrainMaterial = ExtendedMaterial<StandardMaterial, Bindless<HmsTerrainExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct HmsTerrainUniform {
    pub slope_min: f32,
    pub slope_max: f32,
    pub macro_scale: f32,
    pub detail_scale: f32,
    pub has_cliff: u32,
    pub has_accent: u32,
    pub _pad0: u32,
    pub _pad1: u32,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, HmsTerrainUniform, binding_array(115))]
#[bindless(index_table(range(100..114), binding(114)))]
pub struct HmsTerrainExt {
    pub slope_min: f32,
    pub slope_max: f32,
    pub macro_scale: f32,
    pub detail_scale: f32,
    pub has_cliff: u32,
    pub has_accent: u32,
    #[texture(101)]
    #[sampler(102)]
    pub cliff_texture: Option<Handle<Image>>,
    #[texture(103)]
    #[sampler(104)]
    pub accent_texture: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub ramp_texture: Handle<Image>,
    #[texture(107, filterable = false)]
    pub local_lights: Handle<Image>,
    #[texture(108)]
    pub gobo_atlas_texture: Handle<Image>,
    #[texture(109)]
    pub falloff_ramp_texture: Handle<Image>,
    /// The room's lighting numbers, for the scrolling light mask.
    #[texture(110, filterable = false)]
    pub lighting: Handle<Image>,
    #[texture(111)]
    #[sampler(112)]
    pub cloud_texture: Handle<Image>,
    #[texture(113)]
    pub cloud_mask_texture: Handle<Image>,
}

impl Default for HmsTerrainExt {
    fn default() -> Self {
        Self {
            slope_min: 0.65,
            slope_max: 0.88,
            macro_scale: 0.035,
            detail_scale: 0.125,
            has_cliff: 0,
            has_accent: 0,
            cliff_texture: None,
            accent_texture: None,
            ramp_texture: Handle::default(),
            local_lights: Handle::default(),
            gobo_atlas_texture: Handle::default(),
            falloff_ramp_texture: Handle::default(),
            lighting: Handle::default(),
            cloud_texture: Handle::default(),
            cloud_mask_texture: Handle::default(),
        }
    }
}

impl From<&HmsTerrainExt> for HmsTerrainUniform {
    fn from(ext: &HmsTerrainExt) -> Self {
        Self {
            slope_min: ext.slope_min,
            slope_max: ext.slope_max,
            macro_scale: ext.macro_scale,
            detail_scale: ext.detail_scale,
            has_cliff: ext.has_cliff,
            has_accent: ext.has_accent,
            _pad0: 0,
            _pad1: 0,
        }
    }
}

impl MaterialExtension for HmsTerrainExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/terrain_hms.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/terrain_hms.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// Marker attached to `.hms` terrain tile entities so `HmsTerrainPlugin`
/// upgrades their `StandardMaterial` into an `HmsTerrainMaterial`.
#[derive(Component, Clone)]
pub struct HmsTerrainMesh {
    pub cliff_texture: Option<Handle<Image>>,
    pub accent_texture: Option<Handle<Image>>,
}

#[derive(Resource, Default)]
struct UpgradedTerrain(
    std::collections::HashMap<
        (AssetId<StandardMaterial>, AssetId<Image>),
        Handle<HmsTerrainMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedTerrain {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
    }
}

/// Registers the embedded terrain splat shader, `HmsTerrainMaterial` plugin,
/// and the automatic upgrade system for tagged terrain tiles.
pub struct HmsTerrainPlugin;

impl Plugin for HmsTerrainPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "terrain_hms.wgsl");
        app.add_plugins(MaterialPlugin::<HmsTerrainMaterial>::default())
            .init_resource::<UpgradedTerrain>()
            .add_systems(PostUpdate, upgrade_hms_terrain_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedTerrain>);
    }
}

fn upgrade_hms_terrain_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            &HmsTerrainMesh,
            Option<&RoomLighting>,
        ),
        Added<HmsTerrainMesh>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut terrains: ResMut<Assets<HmsTerrainMaterial>>,
    mut cache: ResMut<UpgradedTerrain>,
    ramp: Res<SwtorRampTexture>,
    local_lights: Res<SwtorLocalLightsResource>,
) {
    for (entity, mat, hms, room_light) in &query {
        let id = mat.0.id();
        let room = ramp.room(room_light);
        let key = (id, room.ramp.id());
        let terrain_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let ext = HmsTerrainExt {
                has_cliff: u32::from(hms.cliff_texture.is_some()),
                has_accent: u32::from(hms.accent_texture.is_some()),
                cliff_texture: hms.cliff_texture.clone(),
                accent_texture: hms.accent_texture.clone(),
                ramp_texture: room.ramp,
                local_lights: local_lights.lights.clone(),
                gobo_atlas_texture: local_lights.gobo_atlas.clone(),
                falloff_ramp_texture: local_lights.falloff_ramp_atlas.clone(),
                lighting: room.lighting,
                cloud_texture: room.cloud_texture,
                cloud_mask_texture: room.cloud_mask_texture,
                ..default()
            };
            let handle = terrains.add(HmsTerrainMaterial {
                base: base.clone(),
                extension: Bindless(ext),
            });
            cache.0.insert(key, handle.clone());
            handle
        } else {
            continue;
        };
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert(MeshMaterial3d(terrain_handle));
    }
}
