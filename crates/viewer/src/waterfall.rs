//! SWTOR `Waterfall` material plugin (`Waterfall#firstPass`): see-through
//! sheets of water made of two copies of a diffuse map that move over each
//! other, with ripples from two moving normal maps and an environment
//! reflection toward the edges.

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::light::NotShadowCaster;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::bindless::Bindless;
use crate::uber::{PendingReveal, RoomLighting, SwtorRampTexture, find_room_lighting};
use crate::world_surface::WorldSurface;

pub type WaterfallMaterial = ExtendedMaterial<StandardMaterial, Bindless<WaterfallMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct WaterfallUniform {
    /// `waterfallParams1` to `5`, then `diffuseFlatColorProp` with 1 in its
    /// last place when the normal map's blue channel says where it glows.
    pub numbers: [Vec4; 6],
    /// `x` is the reflection's intensity, `y` the most the water covers.
    pub surface: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
#[data(100, WaterfallUniform, binding_array(108))]
#[bindless(index_table(range(100..107), binding(107)))]
pub struct WaterfallMaterialExt {
    pub numbers: [Vec4; 6],
    pub surface: Vec4,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    /// `AnimatedTexture2`: green is where there is water, and alpha mixes
    /// the two copies of the diffuse map.
    #[texture(103)]
    #[sampler(104)]
    pub mask_map: Handle<Image>,
    /// `RotationMap1` as the file has it.
    #[texture(105)]
    #[sampler(106)]
    pub ripple_map: Handle<Image>,
}

impl WaterfallMaterialExt {
    fn new(surface: &WorldSurface, ramp_texture: Handle<Image>) -> Self {
        let layers = surface.layers.clone().unwrap_or_default();
        Self {
            numbers: layers.numbers,
            surface: Vec4::new(surface.reflection.x, surface.alpha_max, 0.0, 0.0),
            ramp_texture,
            mask_map: layers.mask2.unwrap_or_default(),
            ripple_map: layers.normal2.unwrap_or_default(),
        }
    }
}

impl From<&WaterfallMaterialExt> for WaterfallUniform {
    fn from(ext: &WaterfallMaterialExt) -> Self {
        Self {
            numbers: ext.numbers,
            surface: ext.surface,
        }
    }
}

impl MaterialExtension for WaterfallMaterialExt {
    /// Blended passes write alpha the way the game does; see
    /// [`crate::upgrades::game_alpha_channel_blend`].
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        crate::upgrades::game_alpha_channel_blend(descriptor);
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/waterfall.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/waterfall.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

#[derive(Resource, Default)]
struct UpgradedWaterfalls(
    HashMap<(AssetId<StandardMaterial>, AssetId<Image>), Handle<WaterfallMaterial>>,
);

impl crate::upgrades::ForgetMaterials for UpgradedWaterfalls {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
    }
}

/// Registers the waterfall shader and the system that gives it to meshes.
/// `UberPlugin` adds it, because it takes these meshes out of that upgrade.
pub struct WaterfallPlugin;

impl Plugin for WaterfallPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "waterfall.wgsl");
        app.add_plugins(MaterialPlugin::<WaterfallMaterial>::default())
            .init_resource::<UpgradedWaterfalls>()
            .add_systems(PostUpdate, upgrade_waterfall_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedWaterfalls>);
    }
}

fn upgrade_waterfall_materials(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>),
        (
            Changed<MeshMaterial3d<StandardMaterial>>,
            Without<PendingReveal>,
        ),
    >,
    room_lights: Query<&RoomLighting>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut waterfalls: ResMut<Assets<WaterfallMaterial>>,
    mut cache: ResMut<UpgradedWaterfalls>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat) in &query {
        let id = mat.0.id();
        if !crate::world_surface::is_waterfall(id) {
            continue;
        }
        let (Some(base), Some(surface)) = (standard.get(id), crate::world_surface::surface(id))
        else {
            continue;
        };
        let room = ramp.room(find_room_lighting(entity, &room_lights, &parents));
        let handle = cache
            .0
            .entry((id, room.ramp.id()))
            .or_insert_with(|| {
                waterfalls.add(WaterfallMaterial {
                    base: StandardMaterial {
                        alpha_mode: AlphaMode::Blend,
                        ..base.clone()
                    },
                    extension: Bindless(WaterfallMaterialExt::new(&surface, room.ramp)),
                })
            })
            .clone();
        if let Ok(mut mesh) = commands.get_entity(entity) {
            mesh.try_remove::<MeshMaterial3d<StandardMaterial>>()
                .try_insert((
                    crate::upgrades::SourceMaterial(mat.0.clone()),
                    MeshMaterial3d(handle),
                    NotShadowCaster,
                ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_surface::{SurfaceKind, SurfaceLayers};

    #[test]
    fn a_waterfall_is_drawn_by_its_own_shader() {
        let mut app = App::new();
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<WaterfallMaterial>>()
            .init_resource::<UpgradedWaterfalls>()
            .insert_resource(SwtorRampTexture {
                handle: Handle::default(),
                lighting: Handle::default(),
                cloud_texture: Handle::default(),
                cloud_mask_texture: Handle::default(),
                local_lights: Handle::default(),
                gobo_atlas: Handle::default(),
                falloff_ramp_atlas: Handle::default(),
            })
            .add_systems(Update, upgrade_waterfall_materials);
        // The surface registry is shared by every test in the program, and
        // their other materials are numbered from 0. These two have ids that
        // no other test uses.
        let water: Handle<StandardMaterial> =
            bevy::asset::uuid_handle!("5f0c3f0e-6d0b-4c56-9d4b-0f6f1c1a7a01");
        let stone: Handle<StandardMaterial> =
            bevy::asset::uuid_handle!("5f0c3f0e-6d0b-4c56-9d4b-0f6f1c1a7a02");
        for handle in [&water, &stone] {
            app.world_mut()
                .resource_mut::<Assets<StandardMaterial>>()
                .insert(handle.id(), StandardMaterial::default())
                .expect("a fixed id can always be inserted");
        }
        let mut numbers = [Vec4::ZERO; 6];
        numbers[3].w = 1.2;
        crate::world_surface::register(
            water.id(),
            WorldSurface {
                kind: SurfaceKind::Waterfall,
                reflection: Vec4::new(1.5, 1.0, 0.0, 1.0),
                alpha_max: 0.8,
                layers: Some(SurfaceLayers {
                    numbers,
                    ..SurfaceLayers::default()
                }),
                ..WorldSurface::default()
            },
        );
        let falls = app.world_mut().spawn(MeshMaterial3d(water.clone())).id();
        let wall = app.world_mut().spawn(MeshMaterial3d(stone)).id();
        app.update();

        let world = app.world();
        assert!(
            world
                .get::<MeshMaterial3d<StandardMaterial>>(wall)
                .is_some()
        );
        assert!(
            world
                .get::<MeshMaterial3d<StandardMaterial>>(falls)
                .is_none()
        );
        let made = world
            .get::<MeshMaterial3d<WaterfallMaterial>>(falls)
            .expect("the waterfall has its own material");
        let made = world
            .resource::<Assets<WaterfallMaterial>>()
            .get(&made.0)
            .unwrap();
        assert_eq!(made.base.alpha_mode, AlphaMode::Blend);
        assert_eq!(made.extension.0.numbers[3].w, 1.2);
        assert_eq!(made.extension.0.surface, Vec4::new(1.5, 0.8, 0.0, 0.0));
        crate::world_surface::forget(&std::collections::HashSet::from([water.id()]));
    }
}
