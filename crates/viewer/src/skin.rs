//! Custom Bevy PBR material extension for character skin (`SkinB`).
//!
//! Implements SWTOR's `SkinB#firstPass` shader: age normal map and 4-channel
//! masked animated wrinkle normal composition, 3-tap RGB-split subsurface ramp
//! lighting, `+0.1125` shadow lift, `0.625` specular scale, `FlushTone` and
//! `FleshBrightness` velvet sheen, stylized rim, hemisphere sky reflection,
//! and additive local lights.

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

/// A `StandardMaterial` extended with SWTOR's `SkinB` subsurface shading.
pub type SkinMaterial = ExtendedMaterial<StandardMaterial, Bindless<SkinMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct SkinMaterialUniform {
    pub flush_tone: Vec4,
    pub flesh_brightness: f32,
    pub dissolve_factor: f32,
    pub wrinkle_intensity: f32,
    pub flags: u32,
    pub wrinkle_mult1: Vec4,
    pub wrinkle_mult2: Vec4,
    pub normal_strength: f32,
    /// Bit 0 = GPU `HuePixel` skin diffuse recolouring, bit 1 = GPU palette
    /// gloss tinting.
    pub palette_flags: u32,
    pub _pad0: u32,
    pub _pad1: u32,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
}

/// Global multiplier for skin base normal map strength (`1.0`, `2.0`, or `4.0`).
#[derive(Resource, Debug, Clone, Copy)]
pub struct SkinNormalStrength(pub f32);

impl Default for SkinNormalStrength {
    fn default() -> Self {
        Self(1.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SkinMaterialKey {
    pub dissolve_active: bool,
    pub use_palette: bool,
    /// The reduced shader tier ([`crate::uber::is_minspec_shader_tier`]).
    pub minspec: bool,
}

impl From<&SkinMaterialExt> for SkinMaterialKey {
    fn from(ext: &SkinMaterialExt) -> Self {
        Self {
            dissolve_active: ext.dissolve_factor > 0.001,
            use_palette: ext.palette_flags != 0,
            minspec: crate::uber::is_minspec_shader_tier(),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(SkinMaterialKey)]
#[data(100, SkinMaterialUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct SkinMaterialExt {
    pub flush_tone: Vec4,
    pub flesh_brightness: f32,
    pub dissolve_factor: f32,
    pub wrinkle_intensity: f32,
    /// Bit 0 = has `age_map`, bit 1 = has `wrinkle_map` + `wrinkle_mask`,
    /// bit 2 = has raw `_s.dds` `gloss_map`, bit 3 = `#usesFur`.
    pub flags: u32,
    pub wrinkle_mult1: Vec4,
    pub wrinkle_mult2: Vec4,
    pub normal_strength: f32,
    pub palette_flags: u32,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    #[texture(103)]
    #[sampler(104)]
    pub age_map: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub wrinkle_map: Option<Handle<Image>>,
    #[texture(107)]
    #[sampler(108)]
    pub wrinkle_mask: Option<Handle<Image>>,
    #[texture(109)]
    #[sampler(110)]
    pub gloss_map: Option<Handle<Image>>,
    #[texture(111)]
    #[sampler(112)]
    pub palette_map: Option<Handle<Image>>,
    #[texture(113)]
    #[sampler(114)]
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

impl From<&SkinMaterialExt> for SkinMaterialUniform {
    fn from(ext: &SkinMaterialExt) -> Self {
        Self {
            flush_tone: ext.flush_tone,
            flesh_brightness: ext.flesh_brightness,
            dissolve_factor: ext.dissolve_factor,
            wrinkle_intensity: ext.wrinkle_intensity,
            flags: ext.flags,
            wrinkle_mult1: ext.wrinkle_mult1,
            wrinkle_mult2: ext.wrinkle_mult2,
            normal_strength: ext.normal_strength,
            palette_flags: ext.palette_flags,
            _pad0: 0,
            _pad1: 0,
            palette1_hsbc: ext.palette1_hsbc,
            palette2_hsbc: ext.palette2_hsbc,
            palette1_spec: ext.palette1_spec,
            palette2_spec: ext.palette2_spec,
            palette1_metal_spec: ext.palette1_metal_spec,
            palette2_metal_spec: ext.palette2_metal_spec,
        }
    }
}

impl MaterialExtension for SkinMaterialExt {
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
                fragment.shader_defs.push("SWTOR_DISSOLVE_SKIN".into());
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
        "embedded://viewer/skin.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/skin.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

/// Marker attached to skin mesh entities so `SkinPlugin` upgrades their
/// `StandardMaterial` into a `SkinMaterial`.
#[derive(Component, Clone)]
pub struct SkinMesh {
    pub flush_tone: Vec3,
    pub flesh_brightness: f32,
    pub age_map: Option<Handle<Image>>,
    pub wrinkle_map: Option<Handle<Image>>,
    pub wrinkle_mask: Option<Handle<Image>>,
    pub gloss_map: Option<Handle<Image>>,
    pub wrinkle_intensity: f32,
    pub wrinkle_mult1: [f32; 4],
    pub wrinkle_mult2: [f32; 4],
    pub uses_fur: bool,
}

/// Optional GPU `HuePixel` palette parameters attached alongside [`SkinMesh`].
#[derive(Component, Clone, Default)]
pub struct SkinPalette {
    pub palette_map: Option<Handle<Image>>,
    pub palette_mask: Option<Handle<Image>>,
    pub palette_flags: u32,
    pub palette1_hsbc: Vec4,
    pub palette2_hsbc: Vec4,
    pub palette1_spec: Vec4,
    pub palette2_spec: Vec4,
    pub palette1_metal_spec: Vec4,
    pub palette2_metal_spec: Vec4,
}

#[derive(Resource, Default)]
struct UpgradedSkins(
    HashMap<
        (
            AssetId<StandardMaterial>,
            [u32; 4],
            AssetId<Image>,
            AssetId<Image>,
        ),
        Handle<SkinMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedSkins {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, _, _, _), _| !gone.contains(id));
    }
}

/// Registers the embedded skin fragment shader, `SkinMaterial` plugin, and the
/// automatic upgrade system for tagged skin meshes.
pub struct SkinPlugin;

impl Plugin for SkinPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "skin.wgsl");
        app.add_plugins(MaterialPlugin::<SkinMaterial>::default())
            .init_resource::<UpgradedSkins>()
            .init_resource::<SkinNormalStrength>()
            .add_systems(
                PostUpdate,
                (upgrade_skin_materials, sync_skin_normal_strength),
            )
            .add_systems(
                PostUpdate,
                sync_animated_wrinkles::<SkinMaterial>
                    .after(upgrade_skin_materials)
                    .after(crate::atlas_char::sync_character_dissolve)
                    // A new material must reach the renderer the frame its
                    // mesh takes it, or the head is not drawn for a frame.
                    .before(bevy::asset::AssetEventSystems),
            )
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedSkins>);
    }
}

/// How far each part of a head's wrinkle maps shows, on every piece of a
/// body whose material has them: the two amounts of
/// [`crate::model::wrinkle_amounts`]. Bodies share their materials, so the
/// first time a piece's amounts are not the shared material's it gets a copy
/// of its own ([`sync_animated_wrinkles`]).
#[derive(Component, Debug, Clone, Default)]
pub struct AnimatedWrinkles {
    amounts: [Vec4; 2],
    /// The copy made for this piece. A piece that has since been given
    /// another material (another room's light, a new skin) no longer has it.
    own: Option<bevy::asset::UntypedAssetId>,
}

impl AnimatedWrinkles {
    pub fn amounts(&self) -> [Vec4; 2] {
        self.amounts
    }

    /// Asks for `amounts`; the material takes them after the update.
    pub fn set(&mut self, amounts: [Vec4; 2]) {
        self.amounts = amounts;
    }
}

/// A character material with wrinkle maps.
pub trait WrinkledMaterial: Material {
    fn wrinkle_amounts(&self) -> [Vec4; 2];
    fn set_wrinkle_amounts(&mut self, amounts: [Vec4; 2]);
}

impl WrinkledMaterial for SkinMaterial {
    fn wrinkle_amounts(&self) -> [Vec4; 2] {
        [self.extension.wrinkle_mult1, self.extension.wrinkle_mult2]
    }

    fn set_wrinkle_amounts(&mut self, [first, second]: [Vec4; 2]) {
        self.extension.wrinkle_mult1 = first;
        self.extension.wrinkle_mult2 = second;
    }
}

/// Brings each piece's own wrinkle amounts to its material. Only pieces whose
/// amounts or material changed are looked at. A material that other bodies
/// may share is never written: the piece gets a copy, writes that one from
/// then on, and the copy goes when the piece lets go of it.
pub fn sync_animated_wrinkles<M: WrinkledMaterial>(
    mut pieces: Query<
        (&mut AnimatedWrinkles, &mut MeshMaterial3d<M>),
        Or<(Changed<AnimatedWrinkles>, Changed<MeshMaterial3d<M>>)>,
    >,
    mut materials: ResMut<Assets<M>>,
) {
    for (mut wrinkles, mut handle) in &mut pieces {
        let wrinkles = wrinkles.bypass_change_detection();
        let id = handle.0.id();
        if wrinkles.own.is_some_and(|own| own != id.untyped()) {
            wrinkles.own = None;
        }
        let Some(material) = materials.get(id) else {
            continue;
        };
        if material.wrinkle_amounts() == wrinkles.amounts {
            continue;
        }
        if wrinkles.own.is_some() {
            if let Some(mut material) = materials.get_mut(id) {
                material.set_wrinkle_amounts(wrinkles.amounts);
            }
        } else {
            let mut copy = material.clone();
            copy.set_wrinkle_amounts(wrinkles.amounts);
            let copy = materials.add(copy);
            wrinkles.own = Some(copy.id().untyped());
            handle.0 = copy;
        }
    }
}

fn upgrade_skin_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            &SkinMesh,
            Option<&SkinPalette>,
        ),
        crate::upgrades::Rebuild<SkinMesh>,
    >,
    room_lights: Query<&RoomLighting>,
    disable_self: Query<&DisableSelfShadowing>,
    shadow_ids: Query<&ShadowId>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut skins: ResMut<Assets<SkinMaterial>>,
    mut cache: ResMut<UpgradedSkins>,
    ramp: Res<SwtorRampTexture>,
    normal_strength: Res<SkinNormalStrength>,
) {
    for (entity, mat, skin, palette) in &query {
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
                skin.flush_tone.x.to_bits(),
                skin.flush_tone.y.to_bits(),
                skin.flush_tone.z.to_bits(),
                skin.flesh_brightness.to_bits()
                    ^ ((u32::from(no_self_shadow) << 16) | (shadow_id & 0x7fff)),
            ],
            ramp_handle.id(),
            lighting_handle.id(),
        );
        let skin_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let mut flags = 0u32;
            if skin.age_map.is_some() {
                flags |= 1;
            }
            if skin.wrinkle_map.is_some() && skin.wrinkle_mask.is_some() {
                flags |= 2;
            }
            if skin.gloss_map.is_some() {
                flags |= 4;
            }
            if skin.uses_fur {
                flags |= 8;
            }
            if no_self_shadow {
                flags |= 1 << 16;
            }
            flags |= (shadow_id & 0x7fff) << 17;
            let pal = palette.cloned().unwrap_or_default();
            let handle = skins.add(SkinMaterial {
                base: base.clone(),
                extension: Bindless(SkinMaterialExt {
                    flush_tone: skin.flush_tone.extend(1.0),
                    flesh_brightness: skin.flesh_brightness,
                    dissolve_factor: 0.0,
                    wrinkle_intensity: skin.wrinkle_intensity,
                    flags,
                    wrinkle_mult1: Vec4::from_array(skin.wrinkle_mult1),
                    wrinkle_mult2: Vec4::from_array(skin.wrinkle_mult2),
                    normal_strength: normal_strength.0,
                    palette_flags: pal.palette_flags,
                    palette1_hsbc: pal.palette1_hsbc,
                    palette2_hsbc: pal.palette2_hsbc,
                    palette1_spec: pal.palette1_spec,
                    palette2_spec: pal.palette2_spec,
                    palette1_metal_spec: pal.palette1_metal_spec,
                    palette2_metal_spec: pal.palette2_metal_spec,
                    ramp_texture: ramp_handle,
                    age_map: skin.age_map.clone(),
                    wrinkle_map: skin.wrinkle_map.clone(),
                    wrinkle_mask: skin.wrinkle_mask.clone(),
                    gloss_map: skin.gloss_map.clone(),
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
            .insert(MeshMaterial3d(skin_handle));
    }
}

fn sync_skin_normal_strength(
    strength: Res<SkinNormalStrength>,
    mut skins: ResMut<Assets<SkinMaterial>>,
) {
    if !strength.is_changed() {
        return;
    }
    for (_, mat) in skins.iter_mut() {
        mat.extension.normal_strength = strength.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_skin_ext(palette_flags: u32) -> SkinMaterialExt {
        SkinMaterialExt {
            flush_tone: Vec4::ONE,
            flesh_brightness: 1.0,
            dissolve_factor: 0.0,
            wrinkle_intensity: 0.0,
            flags: 0,
            wrinkle_mult1: Vec4::ZERO,
            wrinkle_mult2: Vec4::ZERO,
            normal_strength: 1.0,
            palette_flags,
            palette1_hsbc: Vec4::ZERO,
            palette2_hsbc: Vec4::ZERO,
            palette1_spec: Vec4::ZERO,
            palette2_spec: Vec4::ZERO,
            palette1_metal_spec: Vec4::ZERO,
            palette2_metal_spec: Vec4::ZERO,
            ramp_texture: Handle::default(),
            age_map: None,
            wrinkle_map: None,
            wrinkle_mask: None,
            gloss_map: None,
            palette_map: None,
            palette_mask: None,
            lighting: Handle::default(),
            cloud_texture: Handle::default(),
            cloud_mask_texture: Handle::default(),
            local_lights: Handle::default(),
            gobo_atlas_texture: Handle::default(),
            falloff_ramp_texture: Handle::default(),
        }
    }

    #[test]
    fn a_wrinkled_head_gets_its_own_material_once() {
        use bevy::ecs::system::RunSystemOnce;

        let mut world = World::new();
        let mut materials = Assets::<SkinMaterial>::default();
        let material = || SkinMaterial {
            base: StandardMaterial::default(),
            extension: Bindless(test_skin_ext(0)),
        };
        let shared = materials.add(material());
        let other_room = materials.add(material());
        world.insert_resource(materials);
        let mut head = || {
            world
                .spawn((AnimatedWrinkles::default(), MeshMaterial3d(shared.clone())))
                .id()
        };
        let (one, two) = (head(), head());
        let sync = |world: &mut World| {
            world
                .run_system_once(sync_animated_wrinkles::<SkinMaterial>)
                .unwrap();
        };
        let shown = |world: &World, head: Entity| {
            let handle = world.get::<MeshMaterial3d<SkinMaterial>>(head).unwrap();
            let materials = world.resource::<Assets<SkinMaterial>>();
            let material = materials.get(&handle.0).unwrap();
            (handle.0.id(), material.wrinkle_amounts())
        };
        let ask = |world: &mut World, amounts: [Vec4; 2]| {
            world.get_mut::<AnimatedWrinkles>(one).unwrap().set(amounts);
        };

        // A face at rest keeps the shared material.
        sync(&mut world);
        assert_eq!(shown(&world, one).0, shared.id());

        // One head frowns: it gets a copy, and the other is not touched.
        let frown = [Vec4::new(1.0, 0.5, 0.0, 0.0), Vec4::ZERO];
        ask(&mut world, frown);
        sync(&mut world);
        let (own, amounts) = shown(&world, one);
        assert_ne!(own, shared.id());
        assert_eq!(amounts, frown);
        assert_eq!(shown(&world, two), (shared.id(), [Vec4::ZERO; 2]));

        // From then on the same copy is written, back to rest too.
        ask(&mut world, [Vec4::ZERO, Vec4::ONE]);
        sync(&mut world);
        assert_eq!(shown(&world, one), (own, [Vec4::ZERO, Vec4::ONE]));
        ask(&mut world, [Vec4::ZERO; 2]);
        sync(&mut world);
        assert_eq!(shown(&world, one), (own, [Vec4::ZERO; 2]));
        assert_eq!(world.resource::<Assets<SkinMaterial>>().len(), 3);

        // Another room's shared material is copied afresh, never written.
        ask(&mut world, frown);
        world
            .get_mut::<MeshMaterial3d<SkinMaterial>>(one)
            .unwrap()
            .0 = other_room.clone();
        sync(&mut world);
        let (copy, amounts) = shown(&world, one);
        assert!(copy != own && copy != other_room.id());
        assert_eq!(amounts, frown);
        let materials = world.resource::<Assets<SkinMaterial>>();
        assert_eq!(
            materials.get(&other_room).unwrap().wrinkle_amounts(),
            [Vec4::ZERO; 2]
        );
    }

    #[test]
    fn skin_material_key_sets_use_palette_from_palette_flags() {
        let off = SkinMaterialKey::from(&test_skin_ext(0));
        assert!(!off.use_palette);
        assert!(!off.dissolve_active);

        let on = SkinMaterialKey::from(&test_skin_ext(1));
        assert!(on.use_palette);
    }

    #[test]
    fn skin_material_key_follows_the_shader_tier() {
        let before = crate::uber::is_minspec_shader_tier();
        crate::uber::set_minspec_shader_tier(true);
        let reduced = SkinMaterialKey::from(&test_skin_ext(0));
        crate::uber::set_minspec_shader_tier(false);
        let full = SkinMaterialKey::from(&test_skin_ext(0));
        crate::uber::set_minspec_shader_tier(before);
        assert!(reduced.minspec);
        assert!(!full.minspec);
    }
}
