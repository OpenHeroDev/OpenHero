//! SWTOR `Water` material plugin (`Water#firstPass`).
//!
//! Each water body draws with the game's water shader, fed with the numbers
//! the body stores: two scrolling, turned and domain-warped normal maps, the
//! depth map's two piecewise-linear curves (opacity and the specular mask),
//! opacity by viewing angle and distance, the Fresnel reflection of the
//! room's environment map, the sun glint, the shallow-to-deep colour, the
//! surface map laid over it and the room's scrolling clouds.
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
    /// The game's third number is always 0 and its shader does not read it.
    /// OpenHero puts 1 there for a body that draws [`ShorelineFoam`].
    pub params: Vec4,
    /// `waterParams2`: `(AngleOpacityScale, NormalMapScale, 1 with a surface
    /// map and 0 without, SurfaceMapShininess)`.
    pub params2: Vec4,
    /// `waterParams3`: `(NM1 coord scale, NM2 coord scale, surface map coord scale, ReflectionModulator)`.
    pub params3: Vec4,
    /// `waterAlphaParams1`: `(knee position 1, 2, 3, SpecularPower)`.
    pub alpha1: Vec4,
    /// `waterAlphaParams2`: `(knee value 1, 2, 3, value at full depth)`.
    pub alpha2: Vec4,
    /// `waterAlphaParams3`: `(surface knee position 1, 2, 3, value at no depth)`.
    pub alpha3: Vec4,
    /// `waterAlphaParams4`: `(surface knee value 1, 2, 3, value at full depth)`.
    pub alpha4: Vec4,
}

impl WaterMaterialUniform {
    pub fn from_shading(s: &WaterShading, has_surface_map: bool) -> Self {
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
                f32::from(u8::from(has_surface_map)),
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
            alpha3: Vec4::new(
                s.surface_knee_position[0],
                s.surface_knee_position[1],
                s.surface_knee_position[2],
                s.surface_knee_value_at_0,
            ),
            alpha4: Vec4::new(
                s.surface_knee_value[0],
                s.surface_knee_value[1],
                s.surface_knee_value[2],
                s.surface_knee_value_at_1,
            ),
        }
    }

    /// Whether foam suits this body. Lava does not foam, and neither does a
    /// surface that never moves. The game marks neither, so lava is told by a
    /// deep colour that glows red: at least 0.5 of red, 3 times the green and
    /// 4 times the blue. In the archives this finds every body with the first
    /// lava normal map except one orange one, and also four bodies of bright
    /// red liquid.
    fn takes_foam(&self) -> bool {
        let [r, g, b, _] = self.deep_color.to_array();
        let lava = r >= 0.5 && r >= 3.0 * g && r >= 4.0 * b;
        !lava && self.nm_velocity != Vec4::ZERO
    }

    /// What the shader reads as the foam switch while the option is `on`.
    fn foam_switch(&self, on: bool) -> f32 {
        f32::from(u8::from(on && self.takes_foam()))
    }
}

/// Whether a thin line of foam follows the edge of the water, where it meets
/// land, objects and characters. SWTOR has no such foam, so it is off by default. It
/// needs the camera's depth prepass and does not show without it.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShorelineFoam(pub bool);

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, WaterMaterialUniform, binding_array(116))]
#[bindless(index_table(range(100..115), binding(115)))]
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
    /// The surface map ([`surface_map_image`]), or `None` for the many bodies
    /// whose map is blank. The shader does not sample it then.
    #[texture(110, dimension = "3d")]
    #[sampler(111)]
    pub surface_map: Option<Handle<Image>>,
    /// The room's lighting numbers, for the scrolling clouds.
    #[texture(112, filterable = false)]
    pub lighting: Handle<Image>,
    #[texture(113)]
    pub cloud_texture: Handle<Image>,
    #[texture(114)]
    pub cloud_mask_texture: Handle<Image>,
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
}

/// Marker attached to area water body meshes so [`WaterPlugin`] upgrades
/// their `StandardMaterial` into a [`WaterMaterial`] with the body's own
/// numbers and maps. A map that is `None` takes the game's default: a flat
/// normal map, a depth map that reads as full depth everywhere, or no surface
/// map at all.
#[derive(Component, Clone)]
pub struct WaterMesh {
    pub shading: WaterShading,
    pub rotation_maps: [Option<Handle<Image>>; 2],
    pub depth_map: Option<Handle<Image>>,
    pub surface_map: Option<Handle<Image>>,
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
    surface: Option<AssetId<Image>>,
    uniform_bits: [u32; 48],
}

fn water_uniform_bits(u: &WaterMaterialUniform) -> [u32; 48] {
    let mut out = [0u32; 48];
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
        u.alpha3,
        u.alpha4,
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
            .init_resource::<ShorelineFoam>()
            .add_systems(Startup, make_water_defaults)
            .add_systems(
                PostUpdate,
                (
                    apply_shoreline_foam.run_if(resource_changed::<ShorelineFoam>),
                    upgrade_water_materials,
                )
                    .chain(),
            )
            .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedWater>);
        // The other material family of an area that needs a render setup of
        // its own beside the world shaders'.
        app.add_plugins(crate::materials::DecalPlugin);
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

/// The next smaller level of an RGBA8 volume. Each texel is the rounded mean
/// of the up to 2 x 2 x 2 texels it covers.
fn half_volume(level: &[u8], [w, h, d]: [usize; 3]) -> (Vec<u8>, [usize; 3]) {
    let size = [w, h, d].map(|n| (n / 2).max(1));
    let mut next = Vec::with_capacity(size.iter().product::<usize>() * 4);
    for z in 0..size[2] {
        for y in 0..size[1] {
            for x in 0..size[0] {
                let mut sum = [0u32; 4];
                for corner in 0..8usize {
                    let at_x = (2 * x + (corner & 1)).min(w - 1);
                    let at_y = (2 * y + ((corner >> 1) & 1)).min(h - 1);
                    let at_z = (2 * z + (corner >> 2)).min(d - 1);
                    let at = ((at_z * h + at_y) * w + at_x) * 4;
                    for (sum, value) in sum.iter_mut().zip(&level[at..at + 4]) {
                        *sum += u32::from(*value);
                    }
                }
                next.extend(sum.map(|s| ((s + 4) / 8) as u8));
            }
        }
    }
    (next, size)
}

/// A body's surface map as a volume image, from its `.dds` file. The game
/// reads every surface map as a volume, so a flat file becomes a volume one
/// texel deep. The numbers stay as the file has them, because the water
/// shader works in the same space, and the map repeats along all three axes,
/// as its texture settings say. `None` for a map whose alpha is zero
/// everywhere, which changes nothing.
pub fn surface_map_image(bytes: &[u8]) -> Result<Option<Image>, String> {
    let (width, height, depth, rgba) = match fmt_swtor::dds::read_volume(bytes) {
        Ok(v) => (v.width, v.height, v.depth, v.rgba),
        Err(_) => {
            let flat = fmt_swtor::dds::read(bytes).map_err(|e| e.to_string())?;
            (flat.width, flat.height, 1, flat.rgba)
        }
    };
    let mut size = [width, height, depth].map(|n| n as usize);
    if rgba.is_empty() || rgba.len() != size.iter().product::<usize>() * 4 {
        return Err("the surface map's size does not match its pixels".into());
    }
    if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        return Ok(None);
    }
    let mut data = rgba.clone();
    let mut level = rgba;
    let mut levels = 1;
    while size != [1, 1, 1] {
        (level, size) = half_volume(&level, size);
        data.extend_from_slice(&level);
        levels += 1;
    }
    let mut image = crate::mips::image(
        Extent3d {
            width,
            height,
            depth_or_array_layers: depth,
        },
        TextureDimension::D3,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
        levels,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    Ok(Some(image))
}

/// Turns the foam on or off on the water that is already there. It runs only
/// when the option changes, and it touches only the materials whose switch
/// changes, because each touched material is sent to the graphics card again.
fn apply_shoreline_foam(foam: Res<ShorelineFoam>, mut waters: ResMut<Assets<WaterMaterial>>) {
    let stale: Vec<_> = waters
        .iter()
        .filter(|(_, water)| {
            let uniform = &water.extension.uniform;
            uniform.params.z != uniform.foam_switch(foam.0)
        })
        .map(|(id, _)| id)
        .collect();
    for id in stale {
        if let Some(mut water) = waters.get_mut(id) {
            let uniform = &mut water.extension.uniform;
            uniform.params.z = uniform.foam_switch(foam.0);
        }
    }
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
    foam: Res<ShorelineFoam>,
) {
    let Some(defaults) = defaults else {
        return;
    };
    for (entity, mat, water, room_light) in &query {
        let id = mat.0.id();
        let room = ramp.room(room_light);
        let [map_1, map_2] = water.rotation_maps.clone();
        let rot1 = map_1.unwrap_or_else(|| defaults.flat_normal.clone());
        let rot2 = map_2.unwrap_or_else(|| defaults.flat_normal.clone());
        let depth = water
            .depth_map
            .clone()
            .unwrap_or_else(|| defaults.white_depth.clone());
        let mut uniform =
            WaterMaterialUniform::from_shading(&water.shading, water.surface_map.is_some());
        let key = WaterCacheKey {
            base: id,
            ramp: room.ramp.id(),
            rot1: rot1.id(),
            rot2: rot2.id(),
            depth: depth.id(),
            surface: water.surface_map.as_ref().map(Handle::id),
            uniform_bits: water_uniform_bits(&uniform),
        };
        // The key leaves the foam switch out. Every kept material follows the
        // option, so one made before a change still fits a body made after it.
        uniform.params.z = uniform.foam_switch(foam.0);
        let handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            let h = waters.add(WaterMaterial {
                base: base.clone(),
                extension: Bindless(WaterMaterialExt {
                    uniform,
                    ramp_texture: room.ramp,
                    rotation_map_1: rot1,
                    rotation_map_2: rot2,
                    depth_map: depth,
                    local_lights: local_lights.lights.clone(),
                    surface_map: water.surface_map.clone(),
                    lighting: room.lighting,
                    cloud_texture: room.cloud_texture,
                    cloud_mask_texture: room.cloud_mask_texture,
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

#[cfg(test)]
mod tests {
    use bevy::asset::uuid::Uuid;
    use bevy::render::render_resource::DownlevelFlags;
    use bevy::render::settings::WgpuFeatures;
    use bevy::shader::{
        Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal, ValidateShader,
    };

    use super::*;

    fn pixels(image: &Image) -> &[u8] {
        image.data.as_deref().expect("the image has its pixels")
    }

    #[test]
    fn a_volume_halves_along_every_axis() {
        // Two by two by two texels, black in the first layer and white in the
        // second.
        let level = [[0u8; 16], [255; 16]].concat();
        let (next, size) = half_volume(&level, [2, 2, 2]);
        assert_eq!(size, [1, 1, 1]);
        assert_eq!(next, [128; 4]);
        let (next, size) = half_volume(&level, [4, 1, 2]);
        assert_eq!(size, [2, 1, 1]);
        assert_eq!(next, [128; 8]);
    }

    #[test]
    fn the_uniform_carries_the_surface_curve() {
        let shading = WaterShading {
            surface_knee_position: [0.1, 0.25, 0.4],
            surface_knee_value: [0.25, 0.35, 0.5],
            surface_knee_value_at_0: 0.05,
            surface_knee_value_at_1: 0.6,
            ..WaterShading::default()
        };
        let with = WaterMaterialUniform::from_shading(&shading, true);
        assert_eq!(with.alpha3, Vec4::new(0.1, 0.25, 0.4, 0.05));
        assert_eq!(with.alpha4, Vec4::new(0.25, 0.35, 0.5, 0.6));
        assert_eq!(with.params2.z, 1.0);
        let without = WaterMaterialUniform::from_shading(&shading, false);
        assert_eq!(without.params2.z, 0.0);
        assert_ne!(water_uniform_bits(&with), water_uniform_bits(&without));
    }

    /// A body with ordinary moving water.
    fn moving_water() -> WaterShading {
        WaterShading {
            shallow: [0.356, 0.206, 0.084, 1.0],
            deep: [0.205, 0.432, 0.555, 1.0],
            normal_map_speed: [0.04; 2],
            normal_map_coord_scale: [2.0, 0.25],
            normal_map_rotation: [0.5, 0.25],
            distance_opacity_scale: 3.0,
            ..WaterShading::default()
        }
    }

    #[test]
    fn foam_is_off_by_default_and_leaves_the_game_numbers_alone() {
        assert_eq!(ShorelineFoam::default(), ShorelineFoam(false));
        let mut uniform = WaterMaterialUniform::from_shading(&moving_water(), false);
        assert_eq!(uniform.params, Vec4::new(0.5, 0.25, 0.0, 3.0));
        assert_eq!(uniform.foam_switch(false), 0.0);
        let before = water_uniform_bits(&uniform);
        uniform.params.z = uniform.foam_switch(true);
        assert_eq!(uniform.params, Vec4::new(0.5, 0.25, 1.0, 3.0));
        // The switch is the only number that differs.
        let after = water_uniform_bits(&uniform);
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 1);
    }

    /// The colours are those of real bodies: Belsavis's lava, Balmorra's acid
    /// and Tatooine's brown water.
    #[test]
    fn lava_and_still_water_take_no_foam() {
        let takes = |deep: [f32; 4], speed: f32| {
            let shading = WaterShading {
                deep,
                normal_map_speed: [speed; 2],
                ..moving_water()
            };
            WaterMaterialUniform::from_shading(&shading, false).foam_switch(true) == 1.0
        };
        assert!(!takes([1.0, 0.23, 0.0, 1.0], 0.02));
        assert!(!takes([0.75, 0.16, 0.01, 1.0], -0.05));
        assert!(takes([0.4, 0.56, 0.08, 1.0], 0.12));
        assert!(takes([0.47, 0.28, 0.07, 1.0], 0.04));
        assert!(!takes([0.205, 0.432, 0.555, 1.0], 0.0));
    }

    /// An app with the two systems and nothing of the renderer.
    fn foam_app() -> App {
        let image = Handle::<Image>::default;
        let mut app = App::new();
        app.init_resource::<Assets<WaterMaterial>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<UpgradedWater>()
            .init_resource::<ShorelineFoam>()
            .insert_resource(WaterDefaults {
                flat_normal: image(),
                white_depth: image(),
            })
            .insert_resource(SwtorRampTexture {
                handle: image(),
                lighting: image(),
                cloud_texture: image(),
                cloud_mask_texture: image(),
                local_lights: image(),
                gobo_atlas: image(),
                falloff_ramp_atlas: image(),
            })
            .insert_resource(SwtorLocalLightsResource {
                lights: image(),
                gobo_atlas: image(),
                falloff_ramp_atlas: image(),
                gobo_rects: default(),
                falloff_rows: default(),
                ramp_rows: default(),
                falloff_ramp_height: 1,
            })
            .add_systems(
                PostUpdate,
                (
                    apply_shoreline_foam.run_if(resource_changed::<ShorelineFoam>),
                    upgrade_water_materials,
                )
                    .chain(),
            );
        app
    }

    #[test]
    fn the_foam_option_reaches_old_and_new_water() {
        let mut app = foam_app();
        let base = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let place = |app: &mut App, shading: WaterShading| {
            app.world_mut()
                .spawn((
                    MeshMaterial3d(base.clone()),
                    WaterMesh {
                        shading,
                        rotation_maps: [None, None],
                        depth_map: None,
                        surface_map: None,
                    },
                ))
                .id()
        };
        let switch = |app: &App, body: Entity| {
            let material = app
                .world()
                .get::<MeshMaterial3d<WaterMaterial>>(body)
                .expect("the body has its water material");
            let waters = app.world().resource::<Assets<WaterMaterial>>();
            let water = waters.get(&material.0).expect("the material is kept");
            water.extension.uniform.params.z
        };
        let made = |app: &App| app.world().resource::<Assets<WaterMaterial>>().len();

        let lava = WaterShading {
            deep: [1.0, 0.23, 0.0, 1.0],
            ..moving_water()
        };
        let old = place(&mut app, moving_water());
        let old_lava = place(&mut app, lava);
        app.update();
        assert_eq!((switch(&app, old), switch(&app, old_lava)), (0.0, 0.0));

        // The option goes on in the same frame as another body appears. That
        // body shares the first one's material.
        app.insert_resource(ShorelineFoam(true));
        let new = place(&mut app, moving_water());
        app.update();
        assert_eq!((switch(&app, old), switch(&app, new)), (1.0, 1.0));
        assert_eq!(switch(&app, old_lava), 0.0);
        assert_eq!(made(&app), 2);

        // A body with numbers of its own takes the option as it is now.
        let other = WaterShading {
            normal_map_scale: 0.5,
            ..moving_water()
        };
        let later = place(&mut app, other);
        app.update();
        assert_eq!(switch(&app, later), 1.0);

        // Nothing touches the materials while the option stays the same.
        let touched = |app: &App| {
            let waters = app.world().get_resource_ref::<Assets<WaterMaterial>>();
            waters.expect("the water materials").last_changed()
        };
        let before = touched(&app);
        app.update();
        app.update();
        assert_eq!(touched(&app), before);

        app.insert_resource(ShorelineFoam(false));
        app.update();
        for body in [old, new, later, old_lava] {
            assert_eq!(switch(&app, body), 0.0);
        }
    }

    fn shader_id(n: u128) -> AssetId<Shader> {
        AssetId::Uuid {
            uuid: Uuid::from_u128(0x5077_0000_0000_4000_8000_0000_0000_0000 | n),
        }
    }

    fn load_stub(
        _: &(),
        _: ShaderCacheSource<'_>,
        _: &ValidateShader,
    ) -> Result<(), ShaderCacheError> {
        Ok(())
    }

    /// The water shader assembles with and without the depth prepass, with
    /// bind groups shared and not. The lighting modules are stubs here, because
    /// the real ones are checked with the character shaders.
    #[test]
    fn water_wgsl_compiles_with_and_without_the_depth_prepass() {
        let mut cache = ShaderCache::new(
            (),
            WgpuFeatures::TEXTURE_BINDING_ARRAY
                | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
            DownlevelFlags::empty(),
            load_stub,
        );
        let stubs = [
            (
                "bevy_pbr::mesh_view_bindings",
                r#"
struct View {
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    world_position: vec3<f32>,
    main_pass_viewport: vec4<f32>,
}
struct DirectionalLight { direction_to_light: vec3<f32>, color: vec4<f32> }
struct Lights { directional_lights: array<DirectionalLight, 4>, n_directional_lights: u32 }
struct Globals { time: f32 }
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> lights: Lights;
@group(0) @binding(3) var<uniform> globals: Globals;
"#,
            ),
            (
                "bevy_pbr::utils",
                "fn one_at_a_time(own: u32) -> u32 { return own; }",
            ),
            (
                "bevy_pbr::pbr_types",
                r#"
const STANDARD_MATERIAL_FLAGS_UNLIT_BIT: u32 = 1u;
struct StandardMaterial { base_color: vec4<f32>, flags: u32 }
struct PbrInput { material: StandardMaterial, world_position: vec4<f32> }
"#,
            ),
            (
                "bevy_pbr::forward_io",
                r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(5) @interpolate(flat) instance_index: u32,
}
struct FragmentOutput { @location(0) color: vec4<f32> }
"#,
            ),
            (
                "bevy_pbr::pbr_fragment",
                r#"
#import bevy_pbr::forward_io::VertexOutput
#import bevy_pbr::pbr_types::PbrInput
fn pbr_input_from_standard_material(in: VertexOutput, is_front: bool) -> PbrInput {
    return pbr_input_from_material_slot(in, is_front, 0u);
}
fn pbr_input_from_material_slot(in: VertexOutput, is_front: bool, slot: u32) -> PbrInput {
    var out: PbrInput;
    out.world_position = in.world_position;
    return out;
}
"#,
            ),
            (
                "bevy_pbr::pbr_functions",
                r#"
#import bevy_pbr::pbr_types::PbrInput
fn main_pass_post_lighting_processing(in: PbrInput, c: vec4<f32>) -> vec4<f32> { return c; }
"#,
            ),
            (
                "bevy_pbr::prepass_io",
                r#"
struct VertexOutput { @builtin(position) position: vec4<f32> }
struct FragmentOutput { @location(0) color: vec4<f32> }
"#,
            ),
            (
                "bevy_pbr::pbr_deferred_functions",
                r#"
#import bevy_pbr::prepass_io::{VertexOutput, FragmentOutput}
#import bevy_pbr::pbr_types::PbrInput
fn deferred_output(in: VertexOutput, pbr_input: PbrInput) -> FragmentOutput {
    var out: FragmentOutput;
    return out;
}
"#,
            ),
            (
                "bevy_pbr::prepass_utils",
                "fn prepass_depth(frag_coord: vec4<f32>, sample_index: u32) -> f32 { return 0.5; }",
            ),
            (
                "bevy_pbr::view_transformations",
                "fn depth_ndc_to_view_z(ndc_depth: f32) -> f32 { return -0.1 / ndc_depth; }",
            ),
            (
                "bevy_pbr::mesh_bindings",
                r#"
struct Mesh { material_and_lightmap_bind_group_slot: u32 }
@group(1) @binding(0) var<storage> mesh: array<Mesh>;
"#,
            ),
            (
                "bevy_render::bindless",
                r#"
#ifdef BINDLESS
@group(#{MATERIAL_BIND_GROUP}) @binding(51) var bindless_samplers_filtering: binding_array<sampler>;
@group(#{MATERIAL_BIND_GROUP}) @binding(55) var bindless_textures_2d: binding_array<texture_2d<f32>>;
@group(#{MATERIAL_BIND_GROUP}) @binding(56) var bindless_textures_2d_array: binding_array<texture_2d_array<f32>>;
@group(#{MATERIAL_BIND_GROUP}) @binding(57) var bindless_textures_3d: binding_array<texture_3d<f32>>;
#endif
"#,
            ),
            (
                "viewer::swtor_lighting",
                r#"
#ifdef BINDLESS
alias SwtorTexture = u32;
alias SwtorSampler = u32;
#else
alias SwtorTexture = texture_2d<f32>;
alias SwtorSampler = sampler;
#endif
const SWTOR_MIN_RETURN_COLOR: vec3<f32> = vec3<f32>(0.005882, 0.005882, 0.005882);
fn swtor_linear_to_srgb(c: vec3<f32>) -> vec3<f32> { return c; }
fn swtor_srgb_to_linear(c: vec3<f32>) -> vec3<f32> { return c; }
fn swtor_sample_ramp(ramp: SwtorTexture, samp: SwtorSampler, ndotl: f32, shadow: f32) -> vec3<f32> {
    return vec3<f32>(ndotl);
}
fn swtor_read_room_params(ramp: SwtorTexture) -> vec4<f32> { return vec4<f32>(1.0); }
fn swtor_read_diffuse_tint(ramp: SwtorTexture) -> vec3<f32> { return vec3<f32>(1.0); }
fn swtor_primary_dir_light_index(n_dir: u32) -> u32 { return 0u; }
fn swtor_apply_fog_no_sky(lit: vec3<f32>, p: vec3<f32>, ramp: SwtorTexture) -> vec4<f32> {
    return vec4<f32>(lit, 0.0);
}
fn swtor_specular_aa_max_power(N: vec3<f32>) -> f32 { return 64.0; }
fn swtor_world_sun_mask(
    lighting: SwtorTexture, p: vec3<f32>, cloud: SwtorTexture, samp: SwtorSampler,
    mask: SwtorTexture,
) -> f32 { return 1.0; }
"#,
            ),
            (
                "viewer::swtor_char_lighting",
                r#"
#ifdef BINDLESS
alias SwtorTexture = u32;
#else
alias SwtorTexture = texture_2d<f32>;
#endif
const SWTOR_LIGHT_FLAG_DO_SPECULAR: u32 = 2u;
const SWTOR_LIGHT_TYPE_DIRECTIONAL: u32 = 1u;
const SWTOR_LIGHT_TYPE_OMNI: u32 = 2u;
const SWTOR_SURFACE_WATER: u32 = 128u;
struct GpuSwtorLocalLight {
    pos_range: vec4<f32>,
    color_intensity: vec4<f32>,
    dir_cos_outer: vec4<f32>,
    proj_right_cos_inner: vec4<f32>,
    flags_meta: vec4<u32>,
}
fn swtor_set_surface_room(ramp: SwtorTexture) {}
fn swtor_light_cell(lights: SwtorTexture, p: vec3<f32>, frag_coord: vec2<f32>) -> u32 {
    return 0u;
}
fn swtor_cell_count(lights: SwtorTexture, cell: u32) -> u32 { return 0u; }
fn swtor_cell_light(lights: SwtorTexture, cell: u32, slot: u32) -> u32 { return slot; }
fn swtor_listed_light_reaches(
    lights: SwtorTexture, index: u32, p: vec3<f32>, surface: u32,
) -> bool { return false; }
fn swtor_listed_light(lights: SwtorTexture, index: u32) -> GpuSwtorLocalLight {
    var light: GpuSwtorLocalLight;
    return light;
}
"#,
            ),
        ];
        for (n, (path, body)) in stubs.into_iter().enumerate() {
            let source = format!("#define_import_path {path}\n{body}\n");
            cache.set_shader(shader_id(n as u128 + 1), Shader::from_wgsl(source, path));
        }
        cache.set_shader(
            shader_id(100),
            Shader::from_wgsl(include_str!("swtor_tex.wgsl"), "viewer/swtor_tex.wgsl"),
        );
        let water = shader_id(200);
        cache.set_shader(
            water,
            Shader::from_wgsl(include_str!("water.wgsl"), "viewer/water.wgsl"),
        );
        for names in [
            &[][..],
            &["DEPTH_PREPASS"],
            &["BINDLESS"],
            &["DEPTH_PREPASS", "BINDLESS"],
        ] {
            let mut defs = vec![ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2)];
            defs.extend(names.iter().map(|name| ShaderDefVal::from(*name)));
            if let Err(err) = cache.get(0, water, &defs) {
                panic!("water.wgsl with {names:?}: {err:?}");
            }
        }
    }

    /// Real maps: Hutta's is a volume of two layers, one on Corellia is flat,
    /// and Tython's blank ones load nothing.
    #[test]
    fn installed_surface_maps_become_volumes() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open the install");
        let bodies = |area: &str| {
            let parsed = swtor_world::areas::ParsedArea::read(&install, area).expect(area);
            swtor_world::water::area_water(&parsed).0
        };
        let load = |path: &str| {
            let bytes = install.read(path).expect(path).expect(path);
            surface_map_image(&bytes).expect(path).expect(path)
        };
        let check = |image: &Image, layers: u32| {
            let size = image.texture_descriptor.size;
            assert_eq!(size.depth_or_array_layers, layers);
            assert_eq!(image.texture_descriptor.dimension, TextureDimension::D3);
            assert!(image.texture_descriptor.mip_level_count > 1);
            assert!(pixels(image).len() > (size.width * size.height * layers * 4) as usize);
        };

        // The one Hutta body that names this map stores no surface, so it is
        // read by its path.
        check(&load("/resources/art/water/surface_map_hut_01.dds"), 2);

        let corellia = bodies("4611686033020472228");
        let flat = corellia
            .iter()
            .filter_map(|b| b.drawn_surface_map())
            .find(|path| path.contains("crl_01"))
            .expect("a flat map");
        check(&load(flat), 1);

        let tython = bodies("4611686019869492753");
        assert!(!tython.is_empty());
        for body in &tython {
            assert_eq!(body.drawn_surface_map(), None);
            let blank = body.surface_map.as_deref().expect("the blank map");
            let bytes = install.read(blank).expect(blank).expect(blank);
            assert!(surface_map_image(&bytes).expect(blank).is_none());
        }
    }
}
