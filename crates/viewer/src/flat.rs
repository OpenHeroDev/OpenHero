//! SWTOR's small shaders without lamps: `NoShadeTexFogged` (stains and light
//! cards under the room's fog), `EmissiveOnly` (glowing signs), solid
//! `DiffuseFlat`, `SimpleParallax` (cards that look like deep rooms),
//! `SDFTransition` (one picture wipes over another) and `Cloud`.
//!
//! They share one material and one shader file, whose defines pick the
//! family. Areas place tens of thousands of the fogged stains, so that family
//! costs one texture sample and the fog. Meshes with the same material and
//! room share one material here, as they do under the `Uber` shader.

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::light::NotShadowCaster;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, RenderPipelineDescriptor,
    ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use swtor_world::materials::FlatKind;

use crate::bindless::Bindless;
use crate::skydome::SkydomeMesh;
use crate::uber::{PendingReveal, RoomLighting, SwtorRampTexture, find_room_lighting};
use crate::world_surface::WorldSurface;

pub type FlatMaterial = ExtendedMaterial<StandardMaterial, Bindless<FlatMaterialExt>>;

#[derive(ShaderType, Debug, Clone, Copy)]
pub struct FlatUniform {
    /// As `swtor_world::materials::WorldLayers::numbers` lists them.
    pub numbers: [Vec4; 6],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlatMaterialKey {
    pub kind: FlatKind,
}

impl From<&FlatMaterialExt> for FlatMaterialKey {
    fn from(ext: &FlatMaterialExt) -> Self {
        Self { kind: ext.kind }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
#[bind_group_data(FlatMaterialKey)]
#[data(100, FlatUniform, binding_array(108))]
#[bindless(index_table(range(100..107), binding(107)))]
pub struct FlatMaterialExt {
    pub kind: FlatKind,
    pub numbers: [Vec4; 6],
    /// The room's light ramp, which also holds its fog.
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    /// The picture an `SDFTransition` wipes in.
    #[texture(103)]
    #[sampler(104)]
    pub second_map: Handle<Image>,
    /// The family's map of numbers: the wipe's shape, the heights behind a
    /// `SimpleParallax` card, or where a `Cloud` covers.
    #[texture(105)]
    #[sampler(106)]
    pub mask_map: Handle<Image>,
}

impl FlatMaterialExt {
    fn new(kind: FlatKind, surface: &WorldSurface, ramp_texture: Handle<Image>) -> Self {
        let layers = surface.layers.clone().unwrap_or_default();
        Self {
            kind,
            numbers: layers.numbers,
            ramp_texture,
            second_map: layers.diffuse2.unwrap_or_default(),
            mask_map: layers.mask2.unwrap_or_default(),
        }
    }
}

impl From<&FlatMaterialExt> for FlatUniform {
    fn from(ext: &FlatMaterialExt) -> Self {
        Self {
            numbers: ext.numbers,
        }
    }
}

/// The shader define that picks a family.
fn kind_define(kind: FlatKind) -> &'static str {
    match kind {
        FlatKind::Fogged => "FLAT_FOGGED",
        FlatKind::Emissive => "FLAT_EMISSIVE",
        FlatKind::Plain => "FLAT_PLAIN",
        FlatKind::Unshaded => "FLAT_UNSHADED",
        FlatKind::Parallax => "FLAT_PARALLAX",
        FlatKind::Transition => "FLAT_TRANSITION",
        FlatKind::Cloud => "FLAT_CLOUD",
    }
}

/// Gives a see-through pass the game's own blend in place of Bevy's, and
/// returns the shader define for it. An additive surface adds its whole
/// colour, whatever its alpha is. Every see-through surface leaves the frame's
/// alpha alone, because it says how much the surface below blooms. See
/// `crate::upgrades::game_alpha_channel_blend`.
fn game_blend(blend: &mut BlendState) -> Option<&'static str> {
    let part = |src_factor, dst_factor| BlendComponent {
        src_factor,
        dst_factor,
        operation: BlendOperation::Add,
    };
    if *blend == BlendState::PREMULTIPLIED_ALPHA_BLENDING {
        blend.color = part(BlendFactor::One, BlendFactor::One);
        blend.alpha = part(BlendFactor::Zero, BlendFactor::One);
        Some("FLAT_ADDITIVE")
    } else if blend.color.src_factor == BlendFactor::Dst {
        blend.color = part(BlendFactor::Dst, BlendFactor::Zero);
        blend.alpha = part(BlendFactor::Zero, BlendFactor::One);
        None
    } else if *blend == BlendState::ALPHA_BLENDING {
        blend.alpha = part(BlendFactor::Zero, BlendFactor::One);
        Some("FLAT_SEE_THROUGH")
    } else {
        None
    }
}

impl MaterialExtension for FlatMaterialExt {
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            let blend = fragment
                .targets
                .iter_mut()
                .flatten()
                .find_map(|target| target.blend.as_mut())
                .and_then(game_blend);
            fragment
                .shader_defs
                .push(kind_define(key.bind_group_data.kind).into());
            fragment.shader_defs.extend(blend.map(Into::into));
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/flat.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/flat.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

#[derive(Resource, Default)]
struct UpgradedFlats(HashMap<(AssetId<StandardMaterial>, AssetId<Image>), Handle<FlatMaterial>>);

impl crate::upgrades::ForgetMaterials for UpgradedFlats {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _), _| !gone.contains(id));
    }
}

/// Registers the shader and the system that gives it to an area's meshes.
/// `UberPlugin` adds it, because that upgrade leaves these meshes alone.
pub struct FlatPlugin;

impl Plugin for FlatPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "flat.wgsl");
        app.add_plugins(MaterialPlugin::<FlatMaterial>::default())
            .init_resource::<UpgradedFlats>()
            .add_systems(PostUpdate, upgrade_flat_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedFlats>);
    }
}

/// Only an area's own pieces are upgraded: each has its room's light, or no
/// parent. The parts of a character hang under it, and the hologram, stealth
/// and room systems know them by their `StandardMaterial`. A sky's parts are
/// drawn by the sky's shader.
#[allow(clippy::type_complexity)]
fn upgrade_flat_materials(
    mut commands: Commands,
    query: Query<
        (Entity, &MeshMaterial3d<StandardMaterial>),
        (
            Changed<MeshMaterial3d<StandardMaterial>>,
            Without<PendingReveal>,
            Without<SkydomeMesh>,
            Or<(With<RoomLighting>, Without<ChildOf>)>,
        ),
    >,
    room_lights: Query<&RoomLighting>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut flats: ResMut<Assets<FlatMaterial>>,
    mut cache: ResMut<UpgradedFlats>,
    ramp: Res<SwtorRampTexture>,
) {
    for (entity, mat) in &query {
        let id = mat.0.id();
        let Some(kind) = crate::world_surface::flat_kind(id) else {
            continue;
        };
        let Some(base) = standard.get(id) else {
            continue;
        };
        let room = ramp.room(find_room_lighting(entity, &room_lights, &parents));
        let handle = match cache.0.get(&(id, room.ramp.id())) {
            Some(cached) => cached.clone(),
            None => {
                let Some(surface) = crate::world_surface::surface(id) else {
                    continue;
                };
                let key = (id, room.ramp.id());
                let made = flats.add(FlatMaterial {
                    base: base.clone(),
                    extension: Bindless(FlatMaterialExt::new(kind, &surface, room.ramp)),
                });
                cache.0.insert(key, made.clone());
                made
            }
        };
        let see_through = !matches!(base.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_));
        if let Ok(mut mesh) = commands.get_entity(entity) {
            mesh.try_remove::<MeshMaterial3d<StandardMaterial>>()
                .try_insert((
                    crate::upgrades::SourceMaterial(mat.0.clone()),
                    MeshMaterial3d(handle),
                ));
            if see_through {
                mesh.try_insert(NotShadowCaster);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_surface::{SurfaceKind, SurfaceLayers};

    #[test]
    fn a_blend_is_the_games() {
        let mut add = BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        assert_eq!(game_blend(&mut add), Some("FLAT_ADDITIVE"));
        assert_eq!(add.color.dst_factor, BlendFactor::One);
        assert_eq!(add.alpha.src_factor, BlendFactor::Zero);
        assert_eq!(add.alpha.dst_factor, BlendFactor::One);

        // Bevy's own blend for `AlphaMode::Multiply`.
        let mut multiply = BlendState {
            color: BlendComponent {
                src_factor: BlendFactor::Dst,
                dst_factor: BlendFactor::OneMinusSrcAlpha,
                operation: BlendOperation::Add,
            },
            alpha: BlendComponent::OVER,
        };
        assert_eq!(game_blend(&mut multiply), None);
        assert_eq!(multiply.color.dst_factor, BlendFactor::Zero);
        assert_eq!(multiply.alpha.src_factor, BlendFactor::Zero);
        assert_eq!(multiply.alpha.dst_factor, BlendFactor::One);

        let mut blend = BlendState::ALPHA_BLENDING;
        assert_eq!(game_blend(&mut blend), Some("FLAT_SEE_THROUGH"));
        assert_eq!(blend.color, BlendState::ALPHA_BLENDING.color);
        assert_eq!(blend.alpha.src_factor, BlendFactor::Zero);
        assert_eq!(blend.alpha.dst_factor, BlendFactor::One);
        let mut solid = BlendState::REPLACE;
        assert_eq!(game_blend(&mut solid), None);
        assert_eq!(solid, BlendState::REPLACE);
    }

    /// Two stains of one material in one room share one drawn material, which
    /// keeps the decal's depth bias. A character's part and a sky part stay as
    /// they are.
    #[test]
    fn stains_of_one_room_share_a_material() {
        let mut app = App::new();
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<FlatMaterial>>()
            .init_resource::<UpgradedFlats>()
            .insert_resource(SwtorRampTexture {
                handle: Handle::default(),
                lighting: Handle::default(),
                cloud_texture: Handle::default(),
                cloud_mask_texture: Handle::default(),
                local_lights: Handle::default(),
                gobo_atlas: Handle::default(),
                falloff_ramp_atlas: Handle::default(),
            })
            .add_systems(Update, upgrade_flat_materials);
        // The surface registry is shared by every test in the program, so
        // this material has an id that no other test uses.
        let stain: Handle<StandardMaterial> =
            bevy::asset::uuid_handle!("5f0c3f0e-6d0b-4c56-9d4b-0f6f1c1a7a11");
        app.world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .insert(
                stain.id(),
                StandardMaterial {
                    alpha_mode: AlphaMode::Multiply,
                    unlit: true,
                    depth_bias: crate::materials::DECAL_DEPTH_BIAS,
                    ..default()
                },
            )
            .expect("a fixed id can always be inserted");
        let mut numbers = [Vec4::ZERO; 6];
        numbers[1].w = 1.0;
        crate::world_surface::register(
            stain.id(),
            WorldSurface {
                kind: SurfaceKind::Flat(FlatKind::Fogged),
                layers: Some(SurfaceLayers {
                    numbers,
                    ..SurfaceLayers::default()
                }),
                ..WorldSurface::default()
            },
        );
        let room = || RoomLighting(crate::uber::SwtorRoomHandle::default());
        let world = app.world_mut();
        let first = world.spawn((MeshMaterial3d(stain.clone()), room())).id();
        let second = world.spawn((MeshMaterial3d(stain.clone()), room())).id();
        let body = world.spawn_empty().id();
        let part = world
            .spawn((MeshMaterial3d(stain.clone()), ChildOf(body)))
            .id();
        let sky = world
            .spawn((MeshMaterial3d(stain.clone()), room(), SkydomeMesh))
            .id();
        app.update();

        let world = app.world();
        let drawn = |entity| world.get::<MeshMaterial3d<FlatMaterial>>(entity);
        let made = drawn(first).expect("a stain has the fogged shader");
        assert_eq!(made.0, drawn(second).expect("so has the other").0);
        assert!(world.get::<NotShadowCaster>(first).is_some());
        assert!(drawn(part).is_none() && drawn(sky).is_none());
        let made = world.resource::<Assets<FlatMaterial>>().get(&made.0);
        let made = made.expect("the material");
        assert_eq!(made.extension.0.kind, FlatKind::Fogged);
        assert_eq!(made.extension.0.numbers[1].w, 1.0);
        assert_eq!(made.base.depth_bias, crate::materials::DECAL_DEPTH_BIAS);
        crate::world_surface::forget(&std::collections::HashSet::from([stain.id()]));
    }
}
