//! SWTOR `Water` material plugin (`Water#firstPass`).
//!
//! Each water body draws with the game's water shader, fed with the numbers
//! the body stores: two scrolling, turned and domain-warped normal maps, the
//! depth map's two piecewise-linear curves (opacity and the specular mask),
//! opacity by viewing angle and distance, the Fresnel reflection of the
//! room's environment map, the sun glint and the shallow-to-deep colour.
//! `docs/WATER-SPEC.md` describes the math.

use std::collections::HashMap;

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;
use swtor_world::water::WaterShading;

use crate::bindless::Bindless;
use crate::swtor_lights::SwtorLocalLightsResource;
use crate::uber::{RoomLighting, SwtorRampTexture};

pub type WaterMaterial = ExtendedMaterial<StandardMaterial, Bindless<WaterMaterialExt>>;

/// The game's water parameters, packed the way the game packs them.
#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default)]
pub struct WaterMaterialUniform {
    /// `waterShallowColor`.
    pub shallow_color: Vec4,
    /// `waterDeepColor`.
    pub deep_color: Vec4,
    /// `waterGlossColor`.
    pub gloss_color: Vec4,
    /// `(cos, sin)` of each normal map's turn: `(map 1, map 2)`.
    pub nm_turn: Vec4,
    /// Scroll speed of each normal map in texture repeats per second; the
    /// shader multiplies it by the time to get the game's `waterNMOffsets`.
    pub nm_velocity: Vec4,
    /// `waterParams`: `(NM1 rotation, NM2 rotation, 0, DistanceOpacityScale)`.
    pub params: Vec4,
    /// `waterParams2`: `(AngleOpacityScale, NormalMapScale, 0, SurfaceMapShininess)`.
    pub params2: Vec4,
    /// `waterParams3`: `(NM1 coord scale, NM2 coord scale, surface map coord scale, ReflectionModulator)`.
    pub params3: Vec4,
    /// `waterAlphaParams1`: `(knee position 1, 2, 3, SpecularPower)`.
    pub alpha1: Vec4,
    /// `waterAlphaParams2`: `(knee value 1, 2, 3, value at full depth)`.
    pub alpha2: Vec4,
}

impl WaterMaterialUniform {
    pub fn from_shading(s: &WaterShading) -> Self {
        let [r1, r2] = s.normal_map_rotation;
        Self {
            shallow_color: Vec4::from_array(s.shallow),
            deep_color: Vec4::from_array(s.deep),
            gloss_color: Vec4::from_array(s.gloss),
            nm_turn: Vec4::new(r1.cos(), r1.sin(), r2.cos(), r2.sin()),
            nm_velocity: Vec4::from_array(s.scroll_velocity()),
            params: Vec4::new(r1, r2, 0.0, s.distance_opacity_scale),
            params2: Vec4::new(
                s.angle_opacity_scale,
                s.normal_map_scale,
                0.0,
                s.surface_map_shininess,
            ),
            params3: Vec4::new(
                s.normal_map_coord_scale[0],
                s.normal_map_coord_scale[1],
                s.surface_map_coord_scale,
                s.reflection_modulator,
            ),
            alpha1: Vec4::new(
                s.knee_position[0],
                s.knee_position[1],
                s.knee_position[2],
                s.specular_power,
            ),
            alpha2: Vec4::new(
                s.knee_value[0],
                s.knee_value[1],
                s.knee_value[2],
                s.knee_value_at_1,
            ),
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, WaterMaterialUniform, binding_array(111))]
#[bindless(index_table(range(100..110), binding(110)))]
pub struct WaterMaterialExt {
    pub uniform: WaterMaterialUniform,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    /// The first normal map, packed as the game packs it (`x` in alpha,
    /// `y` in green).
    #[texture(103)]
    #[sampler(104)]
    pub rotation_map_1: Handle<Image>,
    /// The second normal map, packed the same way.
    #[texture(105)]
    #[sampler(106)]
    pub rotation_map_2: Handle<Image>,
    /// The body's depth map, one byte per sample in red.
    #[texture(107)]
    #[sampler(108)]
    pub depth_map: Handle<Image>,
    /// Unified SWTOR local-light list for `SWTOR_LIGHT_FLAG_DO_WATER` specular.
    #[texture(109, filterable = false)]
    pub local_lights: Handle<Image>,
}

impl From<&WaterMaterialExt> for WaterMaterialUniform {
    fn from(ext: &WaterMaterialExt) -> Self {
        ext.uniform
    }
}

impl MaterialExtension for WaterMaterialExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/water.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/water.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// Marker attached to area water body meshes so [`WaterPlugin`] upgrades
/// their `StandardMaterial` into a [`WaterMaterial`] with the body's own
/// numbers and maps. A map that is `None` takes the game's default: a flat
/// normal map, or a depth map that reads as full depth everywhere.
#[derive(Component, Clone)]
pub struct WaterMesh {
    pub shading: WaterShading,
    pub rotation_maps: [Option<Handle<Image>>; 2],
    pub depth_map: Option<Handle<Image>>,
}

/// The game's default maps for a water body that names none: `#flat_n` for
/// the normal maps and `#white` for the depth map.
#[derive(Resource)]
struct WaterDefaults {
    flat_normal: Handle<Image>,
    white_depth: Handle<Image>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct WaterCacheKey {
    base: AssetId<StandardMaterial>,
    ramp: AssetId<Image>,
    rot1: AssetId<Image>,
    rot2: AssetId<Image>,
    depth: AssetId<Image>,
    uniform_bits: [u32; 40],
}

fn water_uniform_bits(u: &WaterMaterialUniform) -> [u32; 40] {
    let mut out = [0u32; 40];
    let vecs = [
        u.shallow_color,
        u.deep_color,
        u.gloss_color,
        u.nm_turn,
        u.nm_velocity,
        u.params,
        u.params2,
        u.params3,
        u.alpha1,
        u.alpha2,
    ];
    for (vi, v) in vecs.iter().enumerate() {
        let a = v.to_array();
        for ci in 0..4 {
            out[vi * 4 + ci] = a[ci].to_bits();
        }
    }
    out
}

#[derive(Resource, Default)]
struct UpgradedWater(HashMap<WaterCacheKey, Handle<WaterMaterial>>);

impl crate::upgrades::ForgetMaterials for UpgradedWater {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|k, _| !gone.contains(&k.base));
    }
}

pub struct WaterPlugin;

impl Plugin for WaterPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "water.wgsl");
        app.add_plugins(MaterialPlugin::<WaterMaterial>::default())
            .init_resource::<UpgradedWater>()
            .add_systems(Startup, make_water_defaults)
            .add_systems(PostUpdate, upgrade_water_materials)
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedWater>);
    }
}

fn one_pixel(rgba: [u8; 4]) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba.to_vec(),
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

fn make_water_defaults(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    commands.insert_resource(WaterDefaults {
        // A packed flat normal: x (alpha) and y (green) at the midpoint.
        flat_normal: images.add(one_pixel([128, 128, 128, 128])),
        white_depth: images.add(one_pixel([255, 255, 255, 255])),
    });
}

/// A body's stored depth map as an image: one byte per sample in red,
/// filtered linearly and clamped at the edges.
pub fn depth_map_image(width: u32, depth: u32, values: &[u8]) -> Option<Image> {
    let count = (width as usize).checked_mul(depth as usize)?;
    if count == 0 || values.len() < count {
        return None;
    }
    let mut image = Image::new(
        Extent3d {
            width,
            height: depth,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        values[..count].to_vec(),
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    Some(image)
}

fn upgrade_water_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            &WaterMesh,
            Option<&RoomLighting>,
        ),
        Added<WaterMesh>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut waters: ResMut<Assets<WaterMaterial>>,
    mut cache: ResMut<UpgradedWater>,
    ramp: Res<SwtorRampTexture>,
    local_lights: Res<SwtorLocalLightsResource>,
    defaults: Option<Res<WaterDefaults>>,
) {
    let Some(defaults) = defaults else {
        return;
    };
    for (entity, mat, water, room_light) in &query {
        let id = mat.0.id();
        let ramp_handle = room_light
            .map(|r| r.0.ramp.clone())
            .unwrap_or_else(|| ramp.handle.clone());
        let [map_1, map_2] = water.rotation_maps.clone();
        let rot1 = map_1.unwrap_or_else(|| defaults.flat_normal.clone());
        let rot2 = map_2.unwrap_or_else(|| defaults.flat_normal.clone());
        let depth = water
            .depth_map
            .clone()
            .unwrap_or_else(|| defaults.white_depth.clone());
        let uniform = WaterMaterialUniform::from_shading(&water.shading);
        let key = WaterCacheKey {
            base: id,
            ramp: ramp_handle.id(),
            rot1: rot1.id(),
            rot2: rot2.id(),
            depth: depth.id(),
            uniform_bits: water_uniform_bits(&uniform),
        };
        let handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let h = waters.add(WaterMaterial {
                base: base.clone(),
                extension: Bindless(WaterMaterialExt {
                    uniform,
                    ramp_texture: ramp_handle,
                    rotation_map_1: rot1,
                    rotation_map_2: rot2,
                    depth_map: depth,
                    local_lights: local_lights.lights.clone(),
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
            .insert(MeshMaterial3d(handle));
    }
}
