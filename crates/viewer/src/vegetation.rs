//! Custom Bevy PBR material extension for outdoor foliage and grass
//! (`Vegetation` and `Grass` `.mat` shaders).

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::light::NotShadowCaster;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::uber::{RoomLighting, SwtorRampTexture};

/// A `StandardMaterial` extended with SWTOR ramp lighting and backlit foliage translucency.
pub type VegetationMaterial = ExtendedMaterial<StandardMaterial, VegetationMaterialExt>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct VegetationMaterialUniform {
    pub translucency: f32,
    pub wrap_strength: f32,
    pub fade_start: f32,
    pub fade_end: f32,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[uniform(100, VegetationMaterialUniform)]
pub struct VegetationMaterialExt {
    pub translucency: f32,
    pub wrap_strength: f32,
    pub fade_start: f32,
    pub fade_end: f32,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
}

impl Default for VegetationMaterialExt {
    fn default() -> Self {
        Self {
            translucency: 0.28,
            wrap_strength: 0.08,
            fade_start: 0.0,
            fade_end: 0.0,
            ramp_texture: Handle::default(),
        }
    }
}

impl From<&VegetationMaterialExt> for VegetationMaterialUniform {
    fn from(ext: &VegetationMaterialExt) -> Self {
        Self {
            translucency: ext.translucency,
            wrap_strength: ext.wrap_strength,
            fade_start: ext.fade_start,
            fade_end: ext.fade_end,
        }
    }
}

impl MaterialExtension for VegetationMaterialExt {
    fn enable_prepass() -> bool {
        false
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/vegetation.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/vegetation.wgsl".into()
    }
}

/// Marker attached to foliage and grass mesh entities so `VegetationPlugin`
/// upgrades their `StandardMaterial` into a `VegetationMaterial`.
#[derive(Component, Clone, Copy, Default)]
pub struct VegetationMesh;

/// Optional smooth distance fade range (in meters) for grass chunks so
/// SpeedTrees using `VegetationMaterial` are unaffected.
#[derive(Component, Clone, Copy)]
pub struct VegetationDistanceFade {
    pub start: f32,
    pub end: f32,
}

/// Marks foliage entities whose `NotShadowCaster` was added by distance culling
/// so grass chunks (which permanently carry `NotShadowCaster`) are never
/// re-enabled as shadow casters.
#[derive(Component)]
struct FoliageShadowCulled;

#[derive(Resource, Default)]
struct UpgradedVegetation(
    HashMap<(AssetId<StandardMaterial>, AssetId<Image>, u32, u32), Handle<VegetationMaterial>>,
);

impl crate::upgrades::ForgetMaterials for UpgradedVegetation {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded vegetation fragment shader, `VegetationMaterial`
/// plugin, and the automatic upgrade system for tagged foliage meshes.
pub struct VegetationPlugin;

impl Plugin for VegetationPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "vegetation.wgsl");
        app.add_plugins(MaterialPlugin::<VegetationMaterial>::default())
            .init_resource::<UpgradedVegetation>()
            .add_systems(PostUpdate, (upgrade_vegetation_materials, cull_distant_vegetation_shadows))
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedVegetation>);
    }
}

fn upgrade_vegetation_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            Option<&RoomLighting>,
            Option<&VegetationDistanceFade>,
        ),
        Added<VegetationMesh>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut vegs: ResMut<Assets<VegetationMaterial>>,
    mut cache: ResMut<UpgradedVegetation>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat, room_light, fade) in &query {
        let id = mat.0.id();
        let ramp_handle = room_light
            .map(|r| r.0.ramp.clone())
            .unwrap_or_else(|| ramp.handle.clone());
        let (fade_start, fade_end) = fade.map(|f| (f.start, f.end)).unwrap_or((0.0, 0.0));
        let key = (id, ramp_handle.id(), fade_start.to_bits(), fade_end.to_bits());
        let veg_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let handle = vegs.add(VegetationMaterial {
                base: base.clone(),
                extension: VegetationMaterialExt {
                    fade_start,
                    fade_end,
                    ramp_texture: ramp_handle,
                    ..default()
                },
            });
            cache.0.insert(key, handle.clone());
            handle
        } else {
            continue;
        };
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .remove::<MeshMaterial3d<crate::uber::UberMaterial>>()
            .insert(MeshMaterial3d(veg_handle));
    }
}

fn cull_distant_vegetation_shadows(
    mut commands: Commands,
    mut last_eye: Local<Option<Vec3>>,
    camera: Query<&GlobalTransform, With<crate::MainCamera>>,
    active: Query<(Entity, &GlobalTransform), (With<VegetationMesh>, Without<NotShadowCaster>)>,
    culled: Query<(Entity, &GlobalTransform), (With<VegetationMesh>, With<FoliageShadowCulled>)>,
) {
    let Ok(cam) = camera.single() else { return };
    let eye = cam.translation();
    if last_eye.is_some_and(|prev| prev.distance_squared(eye) < 16.0) {
        return;
    }
    *last_eye = Some(eye);

    const CUTOFF_OFF_SQ: f32 = 150.0 * 150.0;
    const CUTOFF_ON_SQ: f32 = 140.0 * 140.0;

    for (entity, gt) in &active {
        if gt.translation().distance_squared(eye) > CUTOFF_OFF_SQ {
            commands
                .entity(entity)
                .insert((NotShadowCaster, FoliageShadowCulled));
        }
    }
    for (entity, gt) in &culled {
        if gt.translation().distance_squared(eye) < CUTOFF_ON_SQ {
            commands
                .entity(entity)
                .remove::<(NotShadowCaster, FoliageShadowCulled)>();
        }
    }
}
