//! SWTOR `Uber` world material plugin and shared 2D lighting ramp resource.
//!
//! Upgrades standard world meshes (`StandardMaterial` without a specialized
//! character or vegetation marker) to [`UberMaterial`], which evaluates SWTOR's
//! decompiled `Uber` Shader Model 3.0 lighting math via `swtor_lighting.wgsl`.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use bevy::asset::{RenderAssetUsages, embedded_asset, load_internal_asset, uuid_handle};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;

use crate::atlas_char::AtlasCharMesh;
use crate::bindless::{Bindless, BindlessPlugin};
use crate::creature::CreatureMesh;
use crate::eye::EyeMesh;
use crate::garment::GarmentMesh;
use crate::garment_scrolling::GarmentScrollingMesh;
use crate::glass::GlassMesh;
use crate::hair::HairMesh;
use crate::ice::IceMesh;
use crate::opacity_fade::OpacityFadeMesh;
use crate::skin::SkinMesh;
use crate::skydome::SkydomeMesh;
use crate::terrain_hms::HmsTerrainMesh;
use crate::uber_hueable::UberHueableMesh;
use crate::vegetation::VegetationMesh;
use crate::water::WaterMesh;
use crate::world_surface::{SurfaceKind, WorldSurface};
use swtor_world::materials::DetailUse;

pub const RAMP_WIDTH: usize = 64;
pub const RAMP_HEIGHT: usize = 4;
/// Marker placed on props that are still showing a temporary grey placeholder
/// material waiting for `reveal_materials` to decode their real `.mat`.
/// `UberPlugin` skips entities carrying this marker so they are never stuck
/// with a stale opaque grey `UberMaterial`.
#[derive(Component, Clone, Copy, Default)]
pub struct PendingReveal;

/// Paired per-room 2D lighting ramp image, scrolling cloud/mask textures, and
/// floating-point lighting parameter buffer (`SwtorLightingUniform`).
#[derive(Clone, Default)]
pub struct SwtorRoomHandle {
    pub ramp: Handle<Image>,
    pub lighting: Handle<Image>,
    pub cloud_texture: Handle<Image>,
    pub cloud_mask_texture: Handle<Image>,
}

/// Marks an entity (character or prop) to suppress self-shadowing against its
/// own `ShadowId` band while still receiving shadows from surrounding geometry.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisableSelfShadowing(pub bool);

/// Per-object shadow identifier (`shadowMapID`) used with
/// [`DisableSelfShadowing`] to mask self-shadowing.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShadowId(pub u32);

/// Walks `entity` and its `ChildOf` ancestors to resolve `(disable_self_shadowing, shadow_id)`.
pub fn find_shadow_mask(
    mut entity: Entity,
    disable_self: &Query<&DisableSelfShadowing>,
    shadow_ids: &Query<&ShadowId>,
    parents: &Query<&ChildOf>,
) -> (bool, u32) {
    let mut disabled = false;
    let mut id = 0u32;
    loop {
        if !disabled && let Ok(d) = disable_self.get(entity) {
            disabled = d.0;
        }
        if id == 0
            && let Ok(s) = shadow_ids.get(entity)
        {
            id = s.0;
        }
        if disabled && id != 0 {
            return (disabled, id);
        }
        let Ok(parent) = parents.get(entity) else {
            return (disabled, id);
        };
        entity = parent.parent();
    }
}

/// Per-entity lighting ramp + floating-point lighting parameter handle assigned
/// from the entity's owning room (`SwtorRoomRamps`). Mirrors SWTOR's per-room
/// `EnviroScheme` binding (`RenderingByRoomPhase`) so indoor rooms and outdoor
/// areas visible through doorways each keep their own lighting and fog.
#[derive(Component, Clone)]
pub struct RoomLighting(pub SwtorRoomHandle);

/// Walks `entity` and its `ChildOf` ancestors to find the nearest
/// [`RoomLighting`] component, allowing an NPC root's room lighting to apply
/// to all of its skinned character submeshes and attachments.
pub fn find_room_lighting<'a>(
    mut entity: Entity,
    room_lights: &'a Query<&RoomLighting>,
    parents: &Query<&ChildOf>,
) -> Option<&'a RoomLighting> {
    loop {
        if let Ok(rl) = room_lights.get(entity) {
            return Some(rl);
        }
        let Ok(parent) = parents.get(entity) else {
            return None;
        };
        entity = parent.parent();
    }
}

/// Per-room 64x4 RGBA8 lighting ramp textures and floating-point lighting
/// parameter buffers for the loaded area.
#[derive(Resource, Default, Clone)]
pub struct SwtorRoomRamps {
    /// Outdoor / area-wide fallback ramp + lighting buffer (used by terrain,
    /// billboard grass, water, and outdoor props).
    pub outdoor: SwtorRoomHandle,
    /// Per-room ramp + lighting buffers, keyed by lowercase room name.
    pub by_room: HashMap<String, SwtorRoomHandle>,
    /// Base floating-point lighting parameters for the outdoor fallback.
    pub outdoor_uniform: SwtorLightingUniform,
    /// Base floating-point lighting parameters per room, keyed by lowercase room name.
    pub by_room_uniform: HashMap<String, SwtorLightingUniform>,
}

impl SwtorRoomRamps {
    /// Returns the ramp + lighting handle for `room` (case-insensitive), falling
    /// back to `self.outdoor`.
    pub fn for_room(&self, room: &str) -> SwtorRoomHandle {
        if !room.is_empty()
            && let Some(h) = self.by_room.get(&room.to_ascii_lowercase())
        {
            return h.clone();
        }
        self.outdoor.clone()
    }
}

/// Shared 64x4 RGBA8 lighting ramp image and floating-point lighting buffer
/// referenced by every SWTOR shader material (`Uber`, `SkinB`, `HairC`, `Eye`,
/// `Garment`, `Atlas*`, and terrain).
///
/// - Row 0 (`y = 0`): shadowed ramp (`v = 0.25` in SWTOR's ramp lookup).
/// - Row 1 (`y = 1`): mid-shadow ramp (`v = 0.50`).
/// - Row 2 (`y = 2`): fully lit ramp (`v = 0.75`).
/// - `lighting`: floating-point [`SwtorLightingUniform`], an image of numbers carrying
///   room parameters, directional light direction, shadow flags, fog, and
///   CSS/cinematic lighting at full `f32` precision.
#[derive(Resource, Clone)]
pub struct SwtorRampTexture {
    pub handle: Handle<Image>,
    pub lighting: Handle<Image>,
    pub cloud_texture: Handle<Image>,
    pub cloud_mask_texture: Handle<Image>,
    pub local_lights: Handle<Image>,
    pub gobo_atlas: Handle<Image>,
    pub falloff_ramp_atlas: Handle<Image>,
}

impl SwtorRampTexture {
    /// The lighting of the room a mesh stands in, or the shared one of the
    /// room the player is in when the mesh carries none.
    pub fn room(&self, room: Option<&RoomLighting>) -> SwtorRoomHandle {
        room.map_or_else(
            || SwtorRoomHandle {
                ramp: self.handle.clone(),
                lighting: self.lighting.clone(),
                cloud_texture: self.cloud_texture.clone(),
                cloud_mask_texture: self.cloud_mask_texture.clone(),
            },
            |room| room.0.clone(),
        )
    }
}

/// Cinematic shadow override mode for character directional shadow sampling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwtorShadowOverride {
    /// Respect the room's own `sample_shadows` flag so outdoor daytime cutscenes keep shadows.
    #[default]
    RoomDefault,
    /// Force directional shadows off (`CinematicShadowForceOff`).
    ForceOff,
    /// Force directional shadows on.
    ForceOn,
}

impl SwtorShadowOverride {
    pub fn to_shader_f32(self) -> f32 {
        match self {
            Self::RoomDefault => 0.0,
            Self::ForceOff => -1.0,
            Self::ForceOn => 1.0,
        }
    }
}

/// Floating-point room, fog, and CSS/cinematic lighting parameters uploaded to
/// shaders as an image of numbers (`@binding(120)`).
///
/// Replaces 8-bit row-3 ramp texel packing so `key_color`, `ambient_color`,
/// `base_weight` (including values `> 1.0`), light directions, and fog distances
/// retain full `f32` precision.
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct SwtorLightingUniform {
    /// `(rim_strength, sky_refl_strength, diffuse_mult, is_custom)`
    pub room_params: Vec4,
    /// `(diffuse_tint.r, diffuse_tint.g, diffuse_tint.b, 1.0)`
    pub diffuse_tint: Vec4,
    /// `(room_light_dir.xyz, sample_shadows)`
    pub room_light: Vec4,
    /// `(use_room_dir, fog_enabled, is_two_color_fog, fog_sky_factor)`. The
    /// last is what the fog is multiplied by towards the sky, so 1 changes
    /// nothing.
    pub flags_and_sky_boost: Vec4,
    /// `(fog_near.rgb, fog_min)`
    pub fog_near_min: Vec4,
    /// `(fog_far.rgb, fog_max)`
    pub fog_far_max: Vec4,
    /// `(fog_sky.rgb, 0.0)`
    pub fog_sky: Vec4,
    /// `(fog_start_m, fog_ramp_m, fog_colors_start_m, fog_colors_end_m)`
    pub fog_distances: Vec4,
    /// `(css_key_dir.xyz, css_enabled)`
    pub css_key_dir: Vec4,
    /// `(css_key_color.rgb, 0.0)`
    pub css_key_color: Vec4,
    /// `(css_ambient_dir.xyz, 0.0)`
    pub css_ambient_dir: Vec4,
    /// `(css_ambient_color.rgb, base_weight)`
    pub css_ambient_color: Vec4,
    /// `(char_light_dir.xyz, use_char_light_dir)`
    pub char_light_dir: Vec4,
    /// `(shadow_override_mode, force_ambient_off, force_use_directional_off, force_in_game_lighting)`
    pub shadow_override: Vec4,
    /// `(cloud_offset_u, cloud_offset_v, mask_offset_u, mask_offset_v)`, each
    /// already divided by its tile rate. These are the offsets at the time 0
    /// of the shaders' clock, see [`Self::start_clouds_at`].
    pub cloud_offset: Vec4,
    /// `(0.1 / tile_rate, 0.1 / mask_tile_rate, contrast, brightness)`
    pub cloud_params: Vec4,
    /// `(cloud_enabled, shadow_dither_mult, shadow_dither_offset_x, shadow_dither_offset_y)`
    pub cloud_flags: Vec4,
    /// `(emissive_bloom, 1.0, specular_bloom_cutoff, specular_bloom_intensity)`
    pub bloom_params: Vec4,
    /// How far each number of `cloud_offset` moves in one second. The shaders
    /// add this themselves, so the clouds move without new contents for the
    /// image in every frame.
    pub cloud_speed: Vec4,
}

impl Default for SwtorLightingUniform {
    fn default() -> Self {
        Self::from_room(
            [1.0, 1.0, 1.0],
            1.0,
            0.55,
            0.30,
            SwtorFogParams::default(),
            SwtorRoomLightParams::default(),
            false,
        )
    }
}

impl SwtorLightingUniform {
    /// Builds a floating-point lighting uniform from room parameters, fog, and
    /// room directional light settings.
    #[allow(clippy::too_many_arguments)]
    pub fn from_room(
        diffuse_tint: [f32; 3],
        diffuse_mult: f32,
        rim_strength: f32,
        sky_refl_strength: f32,
        fog: SwtorFogParams,
        room_light: SwtorRoomLightParams,
        is_custom: bool,
    ) -> Self {
        let light_dir = Vec3::from(room_light.light_dir).normalize_or(Vec3::Y);
        Self {
            room_params: Vec4::new(
                rim_strength.max(0.0),
                sky_refl_strength.max(0.0),
                diffuse_mult.max(0.0),
                if is_custom { 1.0 } else { 0.0 },
            ),
            diffuse_tint: Vec4::new(diffuse_tint[0], diffuse_tint[1], diffuse_tint[2], 1.0),
            room_light: Vec4::new(
                light_dir.x,
                light_dir.y,
                light_dir.z,
                if room_light.sample_shadows { 1.0 } else { 0.0 },
            ),
            flags_and_sky_boost: Vec4::new(
                if room_light.use_room_dir { 1.0 } else { 0.0 },
                if fog.enabled { 1.0 } else { 0.0 },
                if fog.is_two_color { 1.0 } else { 0.0 },
                fog.sky_boost.max(0.0),
            ),
            fog_near_min: Vec4::new(fog.near[0], fog.near[1], fog.near[2], fog.min),
            fog_far_max: Vec4::new(fog.far[0], fog.far[1], fog.far[2], fog.max),
            fog_sky: Vec4::new(fog.sky[0], fog.sky[1], fog.sky[2], 1.0),
            fog_distances: Vec4::new(
                fog.start_m,
                fog.ramp_m,
                fog.colors_start_m,
                fog.colors_end_m,
            ),
            css_key_dir: Vec4::new(0.0, 1.0, 0.0, 0.0),
            css_key_color: Vec4::ZERO,
            css_ambient_dir: Vec4::new(0.0, 1.0, 0.0, 0.0),
            css_ambient_color: Vec4::new(0.0, 0.0, 0.0, 1.0),
            char_light_dir: Vec4::new(0.0, 1.0, 0.0, 0.0),
            shadow_override: Vec4::ZERO,
            cloud_offset: Vec4::ZERO,
            cloud_params: Vec4::new(0.1 / 7.0, 0.1 / 5.0, 1.0, 0.0),
            cloud_flags: Vec4::new(0.0, 1.0, 0.0, 0.0),
            bloom_params: Vec4::new(1.0, 1.0, 0.75, 1.0),
            cloud_speed: Vec4::ZERO,
        }
    }

    /// Writes per-room bloom extraction parameters (`bloomParams.x` emissive
    /// scale and `bloomParams1.zw` specular cutoff/intensity) into this uniform.
    pub fn apply_bloom(&mut self, emissive_bloom: f32, spec_cutoff: f32, spec_intensity: f32) {
        self.bloom_params = Vec4::new(
            emissive_bloom.max(0.0),
            1.0,
            spec_cutoff.clamp(0.0, 2.0),
            spec_intensity.max(0.0),
        );
    }
}

/// Computes SWTOR's clip-space fog distance `length(clip_pos.xyz)` from Bevy's
/// reverse-Z `clip_from_world` matrix by converting reverse-Z `clip.z` to
/// forward-Z `clip.w - clip.z`.
pub fn swtor_clip_fog_distance(clip_from_world: Mat4, world_pos: Vec3) -> f32 {
    let clip_pos = clip_from_world * world_pos.extend(1.0);
    let forward_clip_z = clip_pos.w - clip_pos.z;
    Vec3::new(clip_pos.x, clip_pos.y, forward_clip_z).length()
}

impl SwtorLightingUniform {
    /// Writes scrolling cloud-shadow parameters (`scrollingOffsetParams`,
    /// `scrollingVisualParams`, and tile rates) into this uniform. The offsets
    /// are those of this moment until [`Self::start_clouds_at`] is called.
    pub fn apply_cloud(&mut self, cloud: SwtorCloudParams) {
        // The game samples the cloud at `(world + offset) / tile`, with the
        // world position and the offset in game units (10 metres). The shader
        // works in metres, so the uniform carries `0.1 / tile` for the
        // position and the offset already divided by the tile rate.
        let tile = guard_tile(cloud.tile_rate);
        let mask_tile = guard_tile(cloud.mask_tile_rate);
        self.cloud_offset = Vec4::new(
            cloud.offset_u / tile,
            cloud.offset_v / tile,
            cloud.mask_offset_u / mask_tile,
            cloud.mask_offset_v / mask_tile,
        );
        self.cloud_speed = Vec4::new(
            cloud.speed[0] / tile,
            cloud.speed[1] / tile,
            cloud.speed[2] / mask_tile,
            cloud.speed[3] / mask_tile,
        );
        // The game's cloud value is `saturate(contrast * blend + brightness)`.
        self.cloud_params = Vec4::new(
            0.1 / tile,
            0.1 / mask_tile,
            cloud.contrast,
            cloud.brightness,
        );
        self.cloud_flags.x = if cloud.enabled { 1.0 } else { 0.0 };
    }

    /// Turns the cloud offsets of this moment into those of the time 0 of the
    /// shaders' clock. `clock` is what the shaders have as `globals.time` in
    /// this frame ([`Time::elapsed_secs_wrapped`]).
    ///
    /// [`Time::elapsed_secs_wrapped`]: bevy::time::Time::elapsed_secs_wrapped
    pub fn start_clouds_at(&mut self, clock: f32) {
        let start = self.cloud_offset.as_dvec4() - self.cloud_speed.as_dvec4() * f64::from(clock);
        // The shaders repeat the clouds every 16 tiles.
        self.cloud_offset = (start % CLOUD_REPEAT).as_vec4();
    }

    /// Whether the shaders draw the same with `other` at this time of their
    /// clock. The clouds may be up to [`CLOUD_STEP`] tiles apart.
    pub fn looks_like(&self, other: &Self, clock: f32) -> bool {
        let place = |lighting: &Self| {
            lighting.cloud_offset.as_dvec4() + lighting.cloud_speed.as_dvec4() * f64::from(clock)
        };
        let apart = (place(self) - place(other)) / CLOUD_REPEAT;
        let apart = (apart - apart.round()) * CLOUD_REPEAT;
        let clouds_of_other = Self {
            cloud_offset: other.cloud_offset,
            cloud_speed: other.cloud_speed,
            ..*self
        };
        apart.abs().max_element() <= CLOUD_STEP && clouds_of_other == *other
    }

    /// Writes CSS/cinematic lighting parameters and shadow override flags into
    /// this uniform at full `f32` precision (including `base_weight > 1.0`).
    pub fn apply_cinematic(&mut self, cine: SwtorCinematicLightParams) {
        let kd = Vec3::from(cine.key_dir).normalize_or(Vec3::Y);
        let ad = Vec3::from(cine.ambient_dir).normalize_or(Vec3::Y);
        let cd = Vec3::from(cine.char_light_dir).normalize_or(Vec3::Y);
        let effective_enabled = cine.enabled && !cine.force_in_game_lighting;
        self.css_key_dir = Vec4::new(kd.x, kd.y, kd.z, if effective_enabled { 1.0 } else { 0.0 });
        self.css_key_color = Vec4::new(
            cine.key_color[0].max(0.0),
            cine.key_color[1].max(0.0),
            cine.key_color[2].max(0.0),
            0.0,
        );
        self.css_ambient_dir = Vec4::new(ad.x, ad.y, ad.z, 0.0);
        self.css_ambient_color = Vec4::new(
            cine.ambient_color[0].max(0.0),
            cine.ambient_color[1].max(0.0),
            cine.ambient_color[2].max(0.0),
            if effective_enabled {
                cine.base_weight.max(0.0)
            } else {
                1.0
            },
        );
        self.char_light_dir = Vec4::new(
            cd.x,
            cd.y,
            cd.z,
            if cine.use_char_light_dir && !cine.force_use_directional_off {
                1.0
            } else {
                0.0
            },
        );
        self.shadow_override = Vec4::new(
            cine.shadow_override.to_shader_f32(),
            if cine.force_ambient_off { 1.0 } else { 0.0 },
            if cine.force_use_directional_off {
                1.0
            } else {
                0.0
            },
            if cine.force_in_game_lighting {
                1.0
            } else {
                0.0
            },
        );
        self.cloud_flags.y = cine.shadow_dither_mult.clamp(0.05, 4.0);
        self.cloud_flags.z = cine.shadow_dither_offset_x as f32;
        self.cloud_flags.w = cine.shadow_dither_offset_y as f32;
    }

    /// Encodes the shadow quality tier (`0` = Low, `1` = Medium, `2` = High)
    /// into `fog_sky.w` for character shaders. Tiers `3` to `5` are the same
    /// three with smooth shadow edges.
    pub fn set_shadow_quality_tier(&mut self, tier: u32) {
        self.fog_sky.w = tier.min(5) as f32;
    }

    /// The fields in order, a texel each. `swtor_room_field` reads one of them
    /// in `swtor_char_lighting.wgsl`, where constants name their places.
    pub fn texels(&self) -> [Vec4; 19] {
        [
            self.room_params,
            self.diffuse_tint,
            self.room_light,
            self.flags_and_sky_boost,
            self.fog_near_min,
            self.fog_far_max,
            self.fog_sky,
            self.fog_distances,
            self.css_key_dir,
            self.css_key_color,
            self.css_ambient_dir,
            self.css_ambient_color,
            self.char_light_dir,
            self.shadow_override,
            self.cloud_offset,
            self.cloud_params,
            self.cloud_flags,
            self.bloom_params,
            self.cloud_speed,
        ]
    }

    /// This lighting as an image of numbers for the shaders.
    pub fn to_image(&self) -> Image {
        let texels = self.texels();
        crate::bindless::number_image(texels.len(), &texels)
    }

    /// New contents for the image [`Self::to_image`] makes.
    pub fn image_bytes(&self) -> Vec<u8> {
        crate::bindless::number_bytes(&self.texels())
    }
}

/// Packed two-color sky-elevation distance fog parameters stored in row 3 of
/// [`SwtorRampTexture`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SwtorFogParams {
    pub enabled: bool,
    pub is_two_color: bool,
    pub near: [f32; 3],
    pub far: [f32; 3],
    pub sky: [f32; 3],
    /// What the fog amount is multiplied by towards the sky, which is the
    /// alpha of the sky's fog colour. 1 changes nothing.
    pub sky_boost: f32,
    pub start_m: f32,
    pub ramp_m: f32,
    pub min: f32,
    pub max: f32,
    pub colors_start_m: f32,
    pub colors_end_m: f32,
}

/// Packed per-room directional light direction and shadow flag stored in row 3
/// of [`SwtorRampTexture`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwtorRoomLightParams {
    /// Unit direction pointing toward the room's primary light, in Bevy space.
    pub light_dir: [f32; 3],
    /// When true, shaders use `light_dir` instead of Bevy's global directional
    /// light when `sample_shadows` is false.
    pub use_room_dir: bool,
    /// Mirrors SWTOR's per-room `cast_directional_shadows` (`SampleShadows`).
    pub sample_shadows: bool,
}

impl Default for SwtorRoomLightParams {
    fn default() -> Self {
        Self {
            light_dir: [0.0, 1.0, 0.0],
            use_room_dir: false,
            sample_shadows: true,
        }
    }
}

/// The number of tiles after which the shaders repeat the clouds.
const CLOUD_REPEAT: f64 = 16.0;

/// How far the clouds that the shaders move may be from their real place, in
/// tiles. This is a quarter of a pixel of a cloud texture with 1024 pixels.
pub const CLOUD_STEP: f64 = 1.0 / 4096.0;

/// Scrolling cloud-shadow parameters uploaded inside [`SwtorLightingUniform`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwtorCloudParams {
    pub enabled: bool,
    pub offset_u: f32,
    pub offset_v: f32,
    pub mask_offset_u: f32,
    pub mask_offset_v: f32,
    /// The speeds of the four offsets, in game units a second.
    pub speed: [f32; 4],
    pub tile_rate: f32,
    pub mask_tile_rate: f32,
    pub contrast: f32,
    pub brightness: f32,
}

impl Default for SwtorCloudParams {
    fn default() -> Self {
        Self {
            enabled: false,
            offset_u: 0.0,
            offset_v: 0.0,
            mask_offset_u: 0.0,
            mask_offset_v: 0.0,
            speed: [0.0; 4],
            tile_rate: 7.0,
            mask_tile_rate: 5.0,
            contrast: 1.0,
            brightness: 0.0,
        }
    }
}

/// Keeps a tile rate away from zero, keeping its sign, so dividing by it
/// stays finite. The game divides by the authored value as it is.
fn guard_tile(tile: f32) -> f32 {
    if tile.abs() < 1e-3 {
        1e-3_f32.copysign(if tile == 0.0 { 1.0 } else { tile })
    } else {
        tile
    }
}

/// Builds a 1x1 white linear RGBA8 repeat-sampled image used as the default
/// cloud / cloud-mask texture when scrolling cloud shadows are inactive.
pub fn default_cloud_image() -> Image {
    let mut image = Image::new(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![255, 255, 255, 255],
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

/// Camera-relative cinematic and CSS lighting parameters (`cssKeyLight*`,
/// `cssAmbient*`, and character `lightDirModifier`) stored at full `f32`
/// precision inside [`SwtorLightingUniform`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwtorCinematicLightParams {
    pub enabled: bool,
    /// Unit vector pointing toward the cinematic key light in Bevy world space.
    pub key_dir: [f32; 3],
    /// Display RGB color of the cinematic key light (defaults to `[0, 0, 0]`
    /// in conversations; non-zero on Character Select or when overridden).
    pub key_color: [f32; 3],
    /// Unit vector pointing toward the cinematic ambient fill in Bevy world space.
    pub ambient_dir: [f32; 3],
    /// Display RGB color of the cinematic ambient fill (`[0.19, 0.19, 0.22]`).
    pub ambient_color: [f32; 3],
    /// Scale applied to the room's base ramp light (`cssAmbientColor.w`).
    /// Full `f32` precision, supporting values greater than `1.0`.
    pub base_weight: f32,
    /// Character primary light direction override (`lightDirModifier`):
    /// clamped to 40 degrees elevation out of cutscenes, or camera-relative
    /// `(-30, 40)` degrees during cutscenes.
    pub char_light_dir: [f32; 3],
    pub use_char_light_dir: bool,
    /// Shadow override mode for characters during cutscenes.
    pub shadow_override: SwtorShadowOverride,
    /// Suppresses cinematic ambient fill (`CinematicShadowForceAmbientOff`).
    pub force_ambient_off: bool,
    /// Disables character directional light override (`CinematicShadowForceUseDirectionalOff`).
    pub force_use_directional_off: bool,
    /// Bypasses cinematic CSS lighting to keep in-game room lighting (`CinematicShadowForceInGameLighting`).
    pub force_in_game_lighting: bool,
    /// Screen-space PCF dither radius multiplier (`shadowDitherCinematicMutiplier`).
    pub shadow_dither_mult: f32,
    /// Integer screen-space dither phase offsets (`shadowDitherOffsetX`, `shadowDitherOffsetY`).
    pub shadow_dither_offset_x: i32,
    pub shadow_dither_offset_y: i32,
}

impl Default for SwtorCinematicLightParams {
    fn default() -> Self {
        Self {
            enabled: false,
            key_dir: [0.0, 1.0, 0.0],
            key_color: [0.0, 0.0, 0.0],
            ambient_dir: [0.0, 1.0, 0.0],
            ambient_color: [0.0, 0.0, 0.0],
            base_weight: 1.0,
            char_light_dir: [0.0, 1.0, 0.0],
            use_char_light_dir: false,
            shadow_override: SwtorShadowOverride::RoomDefault,
            force_ambient_off: false,
            force_use_directional_off: false,
            force_in_game_lighting: false,
            shadow_dither_mult: 1.0,
            shadow_dither_offset_x: 0,
            shadow_dither_offset_y: 0,
        }
    }
}

/// Packs the world shaders' room parameters into row 3 of a 64x4 ramp image.
///
/// The git world shaders read their room parameters, diffuse tint and two-color
/// fog from texels 0 through 6 of row 3. Character shaders take the same values
/// from [`SwtorLightingUniform`] at full `f32` precision instead, so this row is
/// written only to keep the world's look unchanged.
#[allow(clippy::too_many_arguments)]
pub fn pack_world_row3(
    pixels: &mut [u8],
    diffuse_tint: [f32; 3],
    diffuse_mult: f32,
    rim_strength: f32,
    sky_refl_strength: f32,
    fog: SwtorFogParams,
    room_light: SwtorRoomLightParams,
    is_custom: bool,
) {
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;

    // Room lighting parameters, scaled by 1/4 so values up to 4.0 fit.
    let p0 = 3 * RAMP_WIDTH * 4;
    pixels[p0] = to_u8(rim_strength * 0.25);
    pixels[p0 + 1] = to_u8(sky_refl_strength * 0.25);
    pixels[p0 + 2] = to_u8(diffuse_mult * 0.25);
    pixels[p0 + 3] = if is_custom { 255 } else { 0 };

    // The room's primary diffuse light tint.
    let p1 = (3 * RAMP_WIDTH + 1) * 4;
    pixels[p1] = to_u8(diffuse_tint[0]);
    pixels[p1 + 1] = to_u8(diffuse_tint[1]);
    pixels[p1 + 2] = to_u8(diffuse_tint[2]);
    pixels[p1 + 3] = 255;

    // Texels 2 through 6: two-color sky-elevation fog parameters.
    let p2 = (3 * RAMP_WIDTH + 2) * 4;
    pixels[p2] = to_u8(fog.near[0]);
    pixels[p2 + 1] = to_u8(fog.near[1]);
    pixels[p2 + 2] = to_u8(fog.near[2]);
    pixels[p2 + 3] = if fog.is_two_color { 255 } else { 0 };

    let p3 = (3 * RAMP_WIDTH + 3) * 4;
    pixels[p3] = to_u8(fog.far[0]);
    pixels[p3 + 1] = to_u8(fog.far[1]);
    pixels[p3 + 2] = to_u8(fog.far[2]);
    pixels[p3 + 3] = to_u8(fog.min);

    let p4 = (3 * RAMP_WIDTH + 4) * 4;
    pixels[p4] = to_u8(fog.sky[0]);
    pixels[p4 + 1] = to_u8(fog.sky[1]);
    pixels[p4 + 2] = to_u8(fog.sky[2]);
    pixels[p4 + 3] = to_u8(fog.max);

    let p5 = (3 * RAMP_WIDTH + 5) * 4;
    pixels[p5] = to_u8(fog.start_m / 512.0);
    pixels[p5 + 1] = to_u8(fog.ramp_m / 1024.0);
    pixels[p5 + 2] = to_u8(fog.colors_start_m / 512.0);
    pixels[p5 + 3] = to_u8(fog.colors_end_m / 1024.0);

    let p6 = (3 * RAMP_WIDTH + 6) * 4;
    pixels[p6] = to_u8(fog.sky_boost * 0.5);
    pixels[p6 + 1] = if fog.enabled { 255 } else { 0 };
    pixels[p6 + 2] = 0;
    pixels[p6 + 3] = if room_light.use_room_dir { 255 } else { 0 };

    // Texel 7: per-room primary light direction (`dir * 0.5 + 0.5`) and
    // `sample_shadows` flag so indoor `Uber`/vegetation surfaces keep their
    // own room directional light and disable sun shadow sampling when the room
    // has `shadows == false`.
    let light_dir = Vec3::from(room_light.light_dir).normalize_or(Vec3::Y);
    let p7 = (3 * RAMP_WIDTH + 7) * 4;
    pixels[p7] = to_u8(light_dir.x * 0.5 + 0.5);
    pixels[p7 + 1] = to_u8(light_dir.y * 0.5 + 0.5);
    pixels[p7 + 2] = to_u8(light_dir.z * 0.5 + 0.5);
    pixels[p7 + 3] = if room_light.sample_shadows { 255 } else { 0 };
}

/// Builds the 64x4 RGBA8 2D lighting ramp curve buffer for [`SwtorRampTexture`].
///
/// Rows 0..=2 encode the shadowed, mid-shadow, and lit ramp curves. Room, fog,
/// and CSS/cinematic parameters are uploaded separately at full `f32` precision
/// in [`SwtorLightingUniform`].
pub fn build_ramp_curve_pixels(
    shadow_samples: Option<&[[f32; 3]]>,
    lit_samples: Option<&[[f32; 3]]>,
    front: [f32; 3],
    side: [f32; 3],
    back: [f32; 3],
) -> Vec<u8> {
    let mut pixels = vec![0u8; RAMP_WIDTH * RAMP_HEIGHT * 4];
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    // Samples a ramp row the way a GPU's linear filter with clamp-to-edge
    // does: texel `i` has its centre at `u = (i + 0.5) / len`.
    let sample_row = |samples: &[[f32; 3]], u: f32| -> [f32; 3] {
        let last = (samples.len() - 1) as f32;
        let pos = (u.clamp(0.0, 1.0) * samples.len() as f32 - 0.5).clamp(0.0, last);
        let lo = (pos.floor() as usize).min(samples.len() - 1);
        let hi = (lo + 1).min(samples.len() - 1);
        lerp3(samples[lo], samples[hi], pos - lo as f32)
    };
    // Prevent pure-black back light in three_point profiles from crushing shadows.
    let eff_back = [
        back[0].max(side[0] * 0.45),
        back[1].max(side[1] * 0.45),
        back[2].max(side[2] * 0.45),
    ];

    for x in 0..RAMP_WIDTH {
        // Map texel center to NdotL in [-1.0, +1.0].
        let u = (x as f32 + 0.5) / RAMP_WIDTH as f32;
        let ndotl = (u - 0.5) * 2.0;

        let lit_col = if let Some(samples) = lit_samples
            && !samples.is_empty()
        {
            sample_row(samples, u)
        } else if ndotl >= 0.0 {
            lerp3(side, front, ndotl)
        } else {
            lerp3(side, eff_back, -ndotl)
        };

        // Shadowed row (`v = 0.25`): use the real shadowed row from SWTOR's 2D
        // ramp DDS when available.
        let shadow_col = if let Some(samples) = shadow_samples
            && !samples.is_empty()
        {
            sample_row(samples, u)
        } else if let Some(samples) = lit_samples
            && !samples.is_empty()
        {
            sample_row(samples, u * 0.65)
        } else {
            lerp3(eff_back, side, u * 0.75)
        };

        let mid_col = lerp3(shadow_col, lit_col, 0.5);

        for (row, col) in [(0usize, shadow_col), (1usize, mid_col), (2usize, lit_col)] {
            let idx = (row * RAMP_WIDTH + x) * 4;
            pixels[idx] = to_u8(col[0]);
            pixels[idx + 1] = to_u8(col[1]);
            pixels[idx + 2] = to_u8(col[2]);
            pixels[idx + 3] = 255;
        }
    }

    pixels
}

/// The ramp of a room that is lit by three colours and not by a baked ramp,
/// in the layout of [`build_ramp_curve_pixels`].
///
/// The game makes a small picture from the colours and samples it as it does
/// a baked ramp. Across the picture runs the angle between the surface and
/// the light, in equal steps, from the back colour over the side colour in
/// the middle to the front colour. Down the picture runs the shadow, and no
/// texel is brighter than its row allows. A fully lit surface therefore gets
/// at most the middle between the side and the front colour.
pub fn build_three_colour_ramp_pixels(front: [f32; 3], side: [f32; 3], back: [f32; 3]) -> Vec<u8> {
    const COLUMNS: usize = 32;
    const ROWS: usize = 8;
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    };
    let texel = |column: usize, row: usize| {
        let across = (column as f32 + 0.5) / COLUMNS as f32;
        let turned = 1.0 - (across * 2.0 - 1.0).acos() / std::f32::consts::PI;
        let at = turned.min((row as f32 + 0.5) / ROWS as f32);
        if at >= 0.5 {
            mix(side, front, at * 2.0 - 1.0)
        } else {
            mix(back, side, at * 2.0)
        }
    };
    // The two texels a linear filter mixes at `at`, and how much of the
    // second it takes.
    let between = |at: f32, count: usize| {
        let place = (at * count as f32 - 0.5).clamp(0.0, (count - 1) as f32);
        let low = place.floor() as usize;
        (low, (low + 1).min(count - 1), place - low as f32)
    };
    let mut pixels = vec![0u8; RAMP_WIDTH * RAMP_HEIGHT * 4];
    for (row, shadow) in [0.25f32, 0.5, 0.75].into_iter().enumerate() {
        let (top, bottom, down) = between(shadow, ROWS);
        for x in 0..RAMP_WIDTH {
            let (left, right, along) = between((x as f32 + 0.5) / RAMP_WIDTH as f32, COLUMNS);
            let colour = mix(
                mix(texel(left, top), texel(right, top), along),
                mix(texel(left, bottom), texel(right, bottom), along),
                down,
            );
            let at = (row * RAMP_WIDTH + x) * 4;
            for (channel, value) in colour.into_iter().enumerate() {
                pixels[at + channel] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            pixels[at + 3] = 255;
        }
    }
    pixels
}

/// Builds a 64x4 RGBA8 [`Image`] with linear clamp-to-edge sampling from packed
/// ramp + fog pixels produced by [`build_ramp_pixels`].
///
/// Retains `MAIN_WORLD` so `update_swtor_ramp_image` can mutate `SwtorRampTexture`
/// pixels in place without re-creating the asset.
pub fn make_ramp_image(pixels: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: RAMP_WIDTH as u32,
            height: RAMP_HEIGHT as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// Creates the default 64x4 [`Image`] for [`SwtorRampTexture`].
pub fn default_ramp_image() -> Image {
    let mut pixels = build_ramp_curve_pixels(
        None,
        None,
        [1.0, 0.98, 0.95],
        [0.42, 0.44, 0.48],
        [0.22, 0.24, 0.28],
    );
    pack_world_row3(
        &mut pixels,
        [1.0, 1.0, 1.0],
        1.0,
        0.55,
        0.30,
        SwtorFogParams::default(),
        SwtorRoomLightParams::default(),
        false,
    );
    make_ramp_image(pixels)
}

/// Updates the shared [`SwtorRampTexture`] image and floating-point
/// [`SwtorLightingUniform`] buffer in place so every material in the scene
/// immediately adopts the new room's lighting ramp and parameters.
#[allow(clippy::too_many_arguments)]
pub fn update_swtor_ramp(
    images: &mut Assets<Image>,
    ramp: &SwtorRampTexture,
    shadow_samples: Option<&[[f32; 3]]>,
    lit_samples: Option<&[[f32; 3]]>,
    front: [f32; 3],
    side: [f32; 3],
    back: [f32; 3],
    diffuse_tint: [f32; 3],
    diffuse_mult: f32,
    rim_strength: f32,
    sky_refl_strength: f32,
    fog: SwtorFogParams,
) {
    if let Some(mut image) = images.get_mut(&ramp.handle) {
        image.data = Some(build_ramp_curve_pixels(
            shadow_samples,
            lit_samples,
            front,
            side,
            back,
        ));
    }
    if let Some(mut image) = images.get_mut(&ramp.lighting) {
        let uniform = SwtorLightingUniform::from_room(
            diffuse_tint,
            diffuse_mult,
            rim_strength,
            sky_refl_strength,
            fog,
            SwtorRoomLightParams::default(),
            true,
        );
        image.data = Some(uniform.image_bytes());
    }
}

/// A `StandardMaterial` extended with SWTOR's `Uber` lighting shader.
pub type UberMaterial = ExtendedMaterial<StandardMaterial, Bindless<UberMaterialExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default)]
pub struct UberMaterialUniform {
    pub spec_power_scale: f32,
    pub apply_contrast_gamma: u32,
    pub _pad0: u32,
    pub _pad1: u32,
    /// The environment blend's `EnvBlendParams1`.
    pub env_params1: Vec4,
    /// The environment blend's `EnvBlendParams2`.
    pub env_params2: Vec4,
    /// `x` is 1 when the blend layer is drawn, `y` the blend's crevice-map
    /// switch, `z` the material's `envBlendMaterialTileMult`.
    pub env_extra: Vec4,
    pub reflection: Vec4,
    pub surface: Vec4,
    pub layers: [Vec4; 4],
}

/// The environment blend layer a placed model's `UberEnvBlend` materials
/// draw: an id in the area's blend list ([`AreaEnvBlends`]).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvBlendLayer(pub u32);

/// One environment blend, ready to draw: its colour and normal maps and its
/// numbers, as the area's `.emt` file gives them.
#[derive(Clone, Debug)]
pub struct EnvBlendAssets {
    pub diffuse: Handle<Image>,
    /// Packed the way the game packs normal maps (x in alpha, y in green).
    pub normal: Handle<Image>,
    pub params1: Vec4,
    pub params2: Vec4,
    pub crevice_map: bool,
}

/// The current area's environment blends, by id.
#[derive(Resource, Default, Clone, Debug)]
pub struct AreaEnvBlends(pub HashMap<u32, EnvBlendAssets>);

/// The `UberEnvBlend` materials the library has built, with each one's
/// `envBlendMaterialTileMult`.
static ENV_BLEND_MATERIALS: LazyLock<Mutex<HashMap<AssetId<StandardMaterial>, f32>>> =
    LazyLock::new(Default::default);

/// Records that `material` was built from an `UberEnvBlend` `.mat`, so a
/// placed model that names a blend layer draws the layer over it.
pub fn register_env_blend(material: AssetId<StandardMaterial>, tile: f32) {
    if let Ok(mut map) = ENV_BLEND_MATERIALS.lock() {
        map.insert(material, tile);
    }
}

fn env_blend_tile(material: AssetId<StandardMaterial>) -> Option<f32> {
    ENV_BLEND_MATERIALS.lock().ok()?.get(&material).copied()
}

/// A world material's raw `_s` gloss map: the decoded pixels until something
/// asks for it, then the GPU image made from them.
enum WorldGloss {
    Source(std::sync::Arc<fmt_swtor::dds::Decoded>),
    Built(Handle<Image>),
}

/// Raw `_s` gloss maps of held weapons and equippable items, by the
/// `StandardMaterial` they belong to. Static world props are not registered
/// here so their uncompressed RGBA8 gloss buffers are not retained in RAM.
/// Force Ghost and Stealth call [`world_gloss`] for held props and weapons.
/// The world shaders take theirs from [`crate::world_surface`].
static WORLD_GLOSS: LazyLock<Mutex<HashMap<AssetId<StandardMaterial>, WorldGloss>>> =
    LazyLock::new(Default::default);

/// Records the decoded raw gloss map (`rgb` specular colour, `a` specular
/// exponent) of a world material. The pixels are shared with the material
/// cache, so this keeps no extra copy.
pub fn register_gloss_source(
    material: AssetId<StandardMaterial>,
    gloss: std::sync::Arc<fmt_swtor::dds::Decoded>,
) {
    if let Ok(mut map) = WORLD_GLOSS.lock() {
        map.insert(material, WorldGloss::Source(gloss));
    }
}

/// [`register_gloss_source`] for a gloss map that is an image already.
pub fn register_gloss_image(material: AssetId<StandardMaterial>, gloss: Handle<Image>) {
    if let Ok(mut map) = WORLD_GLOSS.lock() {
        map.insert(material, WorldGloss::Built(gloss));
    }
}

/// The raw gloss map recorded for `material`, if it has one. The first call
/// for a material makes its GPU image, and later calls reuse it.
pub fn world_gloss(
    material: AssetId<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<Handle<Image>> {
    let mut map = WORLD_GLOSS.lock().ok()?;
    let entry = map.get_mut(&material)?;
    let handle = match entry {
        WorldGloss::Built(handle) => return Some(handle.clone()),
        WorldGloss::Source(decoded) => crate::materials::gloss_image(decoded, images),
    };
    *entry = WorldGloss::Built(handle.clone());
    Some(handle)
}

static MINSPEC_SHADER_TIER: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Enables or disables the reduced-cost `MINSPEC` shader tier permutation.
pub fn set_minspec_shader_tier(enabled: bool) {
    MINSPEC_SHADER_TIER.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

/// Returns whether the reduced-cost `MINSPEC` shader tier is active.
pub fn is_minspec_shader_tier() -> bool {
    MINSPEC_SHADER_TIER.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct UberMaterialKey {
    pub env_blend: bool,
    pub minspec: bool,
    /// The material asks for environment reflections. The others are drawn
    /// with a shader that has no code for them.
    pub reflects: bool,
    pub kind: SurfaceKind,
}

impl From<&UberMaterialExt> for UberMaterialKey {
    fn from(ext: &UberMaterialExt) -> Self {
        Self {
            env_blend: ext.env_extra.x > 0.5,
            minspec: is_minspec_shader_tier(),
            reflects: ext.reflection.x > 0.0,
            kind: ext.kind,
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[bind_group_data(UberMaterialKey)]
#[data(100, UberMaterialUniform, binding_array(122))]
#[bindless(index_table(range(100..121), binding(121)))]
pub struct UberMaterialExt {
    pub spec_power_scale: f32,
    pub apply_contrast_gamma: u32,
    #[texture(101)]
    #[sampler(102)]
    pub ramp_texture: Handle<Image>,
    /// The environment blend's colour map, for an `UberEnvBlend` material
    /// whose model names a blend; the default image otherwise.
    #[texture(103)]
    #[sampler(104)]
    pub env_diffuse: Handle<Image>,
    /// The environment blend's packed normal map.
    #[texture(105)]
    #[sampler(106)]
    pub env_normal: Handle<Image>,
    /// The area's placed lamps, their projected maps and their ramps.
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
    /// The raw gloss map. The detail map and the second set of maps are read
    /// with its sampler.
    #[texture(114)]
    #[sampler(115)]
    pub gloss_map: Handle<Image>,
    #[texture(116)]
    pub detail_map: Handle<Image>,
    /// The second set of maps of `UberScrolling` and `Rock`.
    #[texture(117)]
    pub layer_diffuse: Handle<Image>,
    #[texture(118)]
    pub layer_normal: Handle<Image>,
    #[texture(119)]
    pub layer_gloss: Handle<Image>,
    #[texture(120)]
    pub layer_mask: Handle<Image>,
    pub env_params1: Vec4,
    pub env_params2: Vec4,
    pub env_extra: Vec4,
    /// The environment reflection's intensity, blur, contrast and gloss
    /// tint. Zero draws none.
    pub reflection: Vec4,
    /// Whether there is a gloss map, what the detail map is for and the
    /// cut-off of an `UberScrolling` surface, as the shader lists them.
    pub surface: Vec4,
    pub layers: [Vec4; 4],
    #[reflect(ignore)]
    pub kind: SurfaceKind,
}

impl Default for UberMaterialExt {
    fn default() -> Self {
        Self {
            spec_power_scale: 63.0,
            apply_contrast_gamma: 1,
            ramp_texture: Handle::default(),
            env_diffuse: Handle::default(),
            env_normal: Handle::default(),
            local_lights: Handle::default(),
            gobo_atlas_texture: Handle::default(),
            falloff_ramp_texture: Handle::default(),
            lighting: Handle::default(),
            cloud_texture: Handle::default(),
            cloud_mask_texture: Handle::default(),
            gloss_map: Handle::default(),
            detail_map: Handle::default(),
            layer_diffuse: Handle::default(),
            layer_normal: Handle::default(),
            layer_gloss: Handle::default(),
            layer_mask: Handle::default(),
            env_params1: Vec4::ZERO,
            env_params2: Vec4::ZERO,
            env_extra: Vec4::ZERO,
            reflection: Vec4::ZERO,
            surface: Vec4::ZERO,
            layers: [Vec4::ZERO; 4],
            kind: SurfaceKind::Plain,
        }
    }
}

impl UberMaterialExt {
    /// Takes what the library recorded for the material this is made from.
    fn take_surface(&mut self, surface: &WorldSurface, base: &mut StandardMaterial) {
        let detail = match surface.detail_use {
            _ if surface.detail.is_none() => 0.0,
            DetailUse::None => 0.0,
            DetailUse::Crevice => 1.0,
            DetailUse::ReflectionMask => 2.0,
        };
        let cut = match base.alpha_mode {
            AlphaMode::Mask(cut) if surface.kind == SurfaceKind::Scrolling => {
                // The holes move, and the depth prepass would cut them where
                // they started. The blended pass has no prepass, and the
                // shader gives every pixel it keeps full cover there.
                base.alpha_mode = AlphaMode::Blend;
                cut
            }
            _ => 0.0,
        };
        self.surface = Vec4::new(
            f32::from(u8::from(surface.gloss.is_some())),
            detail,
            cut,
            0.0,
        );
        self.reflection = surface.reflection;
        self.gloss_map = surface.gloss.clone().unwrap_or_default();
        self.detail_map = surface.detail.clone().unwrap_or_default();
        if let Some(layers) = &surface.layers {
            self.kind = surface.kind;
            self.layer_diffuse = layers.diffuse2.clone().unwrap_or_default();
            self.layer_normal = layers.normal2.clone().unwrap_or_default();
            self.layer_gloss = layers.gloss2.clone().unwrap_or_default();
            self.layer_mask = layers.mask2.clone().unwrap_or_default();
            self.layers.copy_from_slice(&layers.numbers[..4]);
        }
    }

    /// The maps that come with the material and not with its room, past
    /// those of the `StandardMaterial`.
    pub fn surface_maps(&self) -> [&Handle<Image>; 6] {
        [
            &self.gloss_map,
            &self.detail_map,
            &self.layer_diffuse,
            &self.layer_normal,
            &self.layer_gloss,
            &self.layer_mask,
        ]
    }
}

impl From<&UberMaterialExt> for UberMaterialUniform {
    fn from(ext: &UberMaterialExt) -> Self {
        Self {
            spec_power_scale: ext.spec_power_scale,
            apply_contrast_gamma: ext.apply_contrast_gamma,
            _pad0: 0,
            _pad1: 0,
            env_params1: ext.env_params1,
            env_params2: ext.env_params2,
            env_extra: ext.env_extra,
            reflection: ext.reflection,
            surface: ext.surface,
            layers: ext.layers,
        }
    }
}

impl MaterialExtension for UberMaterialExt {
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
            if key.bind_group_data.env_blend {
                fragment.shader_defs.push("UBER_ENV_BLEND".into());
            }
            if key.bind_group_data.minspec {
                fragment.shader_defs.push("MINSPEC".into());
            }
            if key.bind_group_data.reflects {
                fragment.shader_defs.push("SWTOR_WORLD_ENVMAP".into());
            }
            match key.bind_group_data.kind {
                SurfaceKind::Scrolling => fragment.shader_defs.push("UBER_SCROLLING".into()),
                SurfaceKind::Rock => fragment.shader_defs.push("UBER_ROCK".into()),
                SurfaceKind::Plain | SurfaceKind::Waterfall | SurfaceKind::Flat(_) => {}
            }
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/uber.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/uber.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }
}

#[derive(Resource, Default)]
#[allow(clippy::type_complexity)]
pub(crate) struct UpgradedUbers(
    HashMap<
        (
            AssetId<StandardMaterial>,
            AssetId<Image>,
            Option<AssetId<Image>>,
        ),
        Handle<UberMaterial>,
    >,
);

impl crate::upgrades::ForgetMaterials for UpgradedUbers {
    fn forget(&mut self, gone: &std::collections::HashSet<AssetId<StandardMaterial>>) {
        self.0.retain(|(id, ..), _| !gone.contains(id));
        if let Ok(mut map) = WORLD_GLOSS.lock() {
            map.retain(|id, _| !gone.contains(id));
        }
        if let Ok(mut map) = ENV_BLEND_MATERIALS.lock() {
            map.retain(|id, _| !gone.contains(id));
        }
        crate::world_surface::forget(gone);
    }
}

/// Registers the shared `swtor_lighting.wgsl` library, the `Uber` world shader,
/// the shared [`SwtorRampTexture`], and automatic upgrading of standard world
/// meshes to [`UberMaterial`].
pub struct UberPlugin;

const SWTOR_LIGHTING_SHADER_HANDLE: Handle<Shader> =
    uuid_handle!("8c3f7f82-4e4e-4b3a-9c52-2d8a0f9d1e01");

/// The character lighting module (`swtor_char_lighting.wgsl`). It is a separate
/// module from `swtor_lighting.wgsl` so the world shaders keep the lighting math
/// they had before the character work.
const SWTOR_CHAR_LIGHTING_SHADER_HANDLE: Handle<Shader> =
    uuid_handle!("3f9c1b77-52a4-4a86-b5d9-6e0c7a1f2d84");

/// The lighting of trees, bushes and terrain grass (`swtor_foliage_lighting.wgsl`).
const SWTOR_FOLIAGE_LIGHTING_SHADER_HANDLE: Handle<Shader> =
    uuid_handle!("a4d27c19-0e5b-4b7d-93f6-58c1e2b0d7a5");

/// The lighting of painted terrain (`swtor_terrain_lighting.wgsl`).
const SWTOR_TERRAIN_LIGHTING_SHADER_HANDLE: Handle<Shader> =
    uuid_handle!("d1f85e36-7a2c-4c90-b04e-9e63f7a8c2b1");

/// Texture access for both ways of binding a material (`swtor_tex.wgsl`).
const SWTOR_TEX_SHADER_HANDLE: Handle<Shader> =
    uuid_handle!("6b0d3a5e-91c7-4f0e-8a4d-c25e7f61b3a8");

impl Plugin for UberPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            SWTOR_LIGHTING_SHADER_HANDLE,
            "swtor_lighting.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            SWTOR_CHAR_LIGHTING_SHADER_HANDLE,
            "swtor_char_lighting.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            SWTOR_FOLIAGE_LIGHTING_SHADER_HANDLE,
            "swtor_foliage_lighting.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            SWTOR_TERRAIN_LIGHTING_SHADER_HANDLE,
            "swtor_terrain_lighting.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            SWTOR_TEX_SHADER_HANDLE,
            "swtor_tex.wgsl",
            Shader::from_wgsl
        );
        embedded_asset!(app, "uber.wgsl");
        embedded_asset!(app, "swtor_prepass.wgsl");

        let (ramp_handle, cloud_texture, cloud_mask_texture, gobo_atlas, falloff_ramp_atlas) = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            (
                images.add(default_ramp_image()),
                images.add(default_cloud_image()),
                images.add(default_cloud_image()),
                images.add(crate::swtor_lights::make_default_gobo_atlas()),
                images.add(crate::swtor_lights::make_default_falloff_ramp_atlas()),
            )
        };
        let default_uniform = SwtorLightingUniform::default();
        let (lighting_handle, local_lights_handle) = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            (
                images.add(default_uniform.to_image()),
                images.add(crate::swtor_lights::GpuSwtorLocalLights::empty_image()),
            )
        };
        let default_room = SwtorRoomHandle {
            ramp: ramp_handle.clone(),
            lighting: lighting_handle.clone(),
            cloud_texture: cloud_texture.clone(),
            cloud_mask_texture: cloud_mask_texture.clone(),
        };

        app.insert_resource(crate::swtor_lights::SwtorLocalLightsResource {
            lights: local_lights_handle.clone(),
            gobo_atlas: gobo_atlas.clone(),
            falloff_ramp_atlas: falloff_ramp_atlas.clone(),
            gobo_rects: HashMap::new(),
            falloff_rows: HashMap::new(),
            ramp_rows: HashMap::new(),
            falloff_ramp_height: 4,
        })
        .insert_resource(SwtorRampTexture {
            handle: ramp_handle,
            lighting: lighting_handle,
            cloud_texture,
            cloud_mask_texture,
            local_lights: local_lights_handle,
            gobo_atlas,
            falloff_ramp_atlas,
        })
        .insert_resource(SwtorRoomRamps {
            outdoor: default_room,
            by_room: HashMap::new(),
            outdoor_uniform: default_uniform,
            by_room_uniform: HashMap::new(),
        })
        .add_plugins((
            BindlessPlugin,
            crate::lamp_buffer::LampBufferPlugin,
            MaterialPlugin::<UberMaterial>::default(),
            crate::waterfall::WaterfallPlugin,
            crate::flat::FlatPlugin,
        ))
        .init_resource::<UpgradedUbers>()
        .add_systems(PostUpdate, upgrade_uber_materials)
        .add_systems(PostUpdate, crate::upgrades::prune::<UpgradedUbers>);
    }
}

#[allow(clippy::type_complexity)]
pub(crate) fn upgrade_uber_materials(
    mut commands: Commands,
    query: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            Option<&EnvBlendLayer>,
        ),
        (
            Changed<MeshMaterial3d<StandardMaterial>>,
            Without<PendingReveal>,
            Without<SkinMesh>,
            Without<HairMesh>,
            Without<EyeMesh>,
            Without<GarmentMesh>,
            Without<GlassMesh>,
            Without<IceMesh>,
            Without<SkydomeMesh>,
            Without<OpacityFadeMesh>,
            Without<WaterMesh>,
            Without<HmsTerrainMesh>,
            Without<VegetationMesh>,
            (
                Without<AtlasCharMesh>,
                Without<GarmentScrollingMesh>,
                Without<CreatureMesh>,
                Without<UberHueableMesh>,
            ),
        ),
    >,
    room_lights: Query<&RoomLighting>,
    parents: Query<&ChildOf>,
    standard: Res<Assets<StandardMaterial>>,
    mut ubers: ResMut<Assets<UberMaterial>>,
    mut cache: ResMut<UpgradedUbers>,
    ramp: Res<SwtorRampTexture>,
    env_blends: Option<Res<AreaEnvBlends>>,
) {
    for (entity, mat, layer) in &query {
        let id = mat.0.id();
        if crate::world_surface::is_waterfall(id) {
            continue;
        }
        let room = ramp.room(find_room_lighting(entity, &room_lights, &parents));
        // An `UberEnvBlend` material draws the blend its model names, when
        // the area has that blend.
        let blend = env_blend_tile(id).and_then(|tile| {
            let assets = env_blends.as_deref()?.0.get(&layer?.0)?;
            Some((tile, assets.clone()))
        });
        // Keyed by the blend's own map, so the next area's blend with the
        // same id is not mistaken for this one.
        let key = (
            id,
            room.ramp.id(),
            blend.as_ref().map(|(_, a)| a.diffuse.id()),
        );
        let uber_handle = if let Some(cached) = cache.0.get(&key) {
            cached.clone()
        } else if let Some(base) = standard.get(id) {
            if base.unlit {
                continue;
            }
            let (env_diffuse, env_normal, env_params1, env_params2, env_extra) = match &blend {
                Some((tile, assets)) => (
                    assets.diffuse.clone(),
                    assets.normal.clone(),
                    assets.params1,
                    assets.params2,
                    Vec4::new(1.0, f32::from(u8::from(assets.crevice_map)), *tile, 0.0),
                ),
                None => (
                    Handle::default(),
                    Handle::default(),
                    Vec4::ZERO,
                    Vec4::ZERO,
                    Vec4::ZERO,
                ),
            };
            let mut extension = UberMaterialExt {
                ramp_texture: room.ramp,
                env_diffuse,
                env_normal,
                local_lights: ramp.local_lights.clone(),
                gobo_atlas_texture: ramp.gobo_atlas.clone(),
                falloff_ramp_texture: ramp.falloff_ramp_atlas.clone(),
                lighting: room.lighting,
                cloud_texture: room.cloud_texture,
                cloud_mask_texture: room.cloud_mask_texture,
                env_params1,
                env_params2,
                env_extra,
                ..UberMaterialExt::default()
            };
            let mut base = base.clone();
            if let Some(surface) = crate::world_surface::surface(id) {
                extension.take_surface(&surface, &mut base);
            }
            let handle = ubers.add(UberMaterial {
                base,
                extension: Bindless(extension),
            });
            cache.0.insert(key, handle.clone());
            handle
        } else {
            continue;
        };
        if let Ok(mut ec) = commands.get_entity(entity) {
            ec.try_remove::<MeshMaterial3d<StandardMaterial>>()
                .try_insert(crate::upgrades::SourceMaterial(mat.0.clone()))
                .try_insert(MeshMaterial3d(uber_handle));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_pays_only_for_what_its_material_asks() {
        let made = |surface: &WorldSurface, alpha_mode: AlphaMode| {
            let mut base = StandardMaterial {
                alpha_mode,
                ..StandardMaterial::default()
            };
            let mut ext = UberMaterialExt::default();
            ext.take_surface(surface, &mut base);
            (UberMaterialKey::from(&ext), ext, base)
        };
        let mut images = Assets::<Image>::default();
        let mut surface = WorldSurface {
            gloss: Some(images.add(Image::default())),
            ..WorldSurface::default()
        };
        let (key, ext, _) = made(&surface, AlphaMode::Opaque);
        assert!(!key.reflects, "no reflection code without `UsesReflection`");
        assert_eq!(key.kind, SurfaceKind::Plain);
        assert_eq!(ext.surface.x, 1.0);
        assert_eq!(Some(&ext.gloss_map), surface.gloss.as_ref());

        surface.reflection = Vec4::new(1.5, 1.0, 0.0, 1.0);
        surface.detail = Some(images.add(Image::default()));
        surface.detail_use = DetailUse::ReflectionMask;
        let (key, ext, _) = made(&surface, AlphaMode::Opaque);
        assert!(key.reflects);
        assert_eq!((ext.reflection.x, ext.surface.y), (1.5, 2.0));

        // Holes that move are cut by the shader, not by the prepass.
        surface.kind = SurfaceKind::Scrolling;
        surface.layers = Some(crate::world_surface::SurfaceLayers::default());
        let (key, ext, base) = made(&surface, AlphaMode::Mask(0.5));
        assert_eq!(key.kind, SurfaceKind::Scrolling);
        assert_eq!(ext.surface.z, 0.5);
        assert_eq!(base.alpha_mode, AlphaMode::Blend);
    }

    #[test]
    fn a_three_colour_ramp_runs_from_back_to_front_and_stops_at_its_shadow() {
        let pixels = build_three_colour_ramp_pixels([1.0; 3], [0.5; 3], [0.0; 3]);
        assert_eq!(pixels.len(), RAMP_WIDTH * RAMP_HEIGHT * 4);
        let at = |row: usize, x: usize| pixels[(row * RAMP_WIDTH + x) * 4];
        let near = |value: u8, wanted: f32| (f32::from(value) - wanted * 255.0).abs() < 2.0;
        // The colours of a grey ramp are the angle itself, so a lit surface
        // stops at three quarters and a shadowed one at one quarter.
        assert!(near(at(2, RAMP_WIDTH - 1), 0.75));
        assert!(near(at(1, RAMP_WIDTH - 1), 0.5));
        assert!(near(at(0, RAMP_WIDTH - 1), 0.25));
        // A surface that faces away is dark in all of them.
        for row in 0..3 {
            assert!(at(row, 0) < 24, "{}", at(row, 0));
        }
        // Side on, the light is the side colour.
        assert!((i32::from(at(2, RAMP_WIDTH / 2)) - 128).abs() < 4);
        for x in 1..RAMP_WIDTH {
            assert!(at(2, x) >= at(2, x - 1));
        }
    }

    #[test]
    fn ramp_pixels_encode_rows_and_uniform_preserves_f32_precision() {
        let pixels = build_ramp_curve_pixels(
            None,
            None,
            [1.0, 0.5, 0.0],
            [0.4, 0.4, 0.4],
            [0.1, 0.2, 0.3],
        );
        assert_eq!(pixels.len(), RAMP_WIDTH * RAMP_HEIGHT * 4);
        // Row 2 right-most texel approaches front color (1.0, 0.5, 0.0).
        let lit_end = (2 * RAMP_WIDTH + (RAMP_WIDTH - 1)) * 4;
        assert!(pixels[lit_end] > 240);
        assert!(pixels[lit_end + 1] > 115 && pixels[lit_end + 1] < 140);
        assert!(pixels[lit_end + 2] < 15);

        let mut uniform = SwtorLightingUniform::from_room(
            [0.9, 0.8, 0.7],
            1.2,
            1.0,
            0.5,
            SwtorFogParams {
                enabled: true,
                is_two_color: true,
                near: [0.12345, 0.23456, 0.34567],
                far: [0.45678, 0.56789, 0.67891],
                sky: [0.78912, 0.89123, 0.91234],
                sky_boost: 1.375,
                start_m: 12.5,
                ramp_m: 1450.25,
                min: 0.05,
                max: 0.85,
                colors_start_m: 40.75,
                colors_end_m: 1800.5,
            },
            SwtorRoomLightParams {
                light_dir: [0.0, 1.0, 0.0],
                use_room_dir: true,
                sample_shadows: true,
            },
            true,
        );
        uniform.apply_cinematic(SwtorCinematicLightParams {
            enabled: true,
            key_dir: [0.3, 0.7, 0.6],
            key_color: [1.35, 1.12, 0.88],
            ambient_dir: [-0.4, 0.2, 0.9],
            ambient_color: [0.193, 0.217, 0.285],
            base_weight: 1.65,
            char_light_dir: [0.2, 0.6, 0.75],
            use_char_light_dir: true,
            shadow_override: SwtorShadowOverride::RoomDefault,
            ..Default::default()
        });
        assert_eq!(uniform.room_params.w, 1.0);
        assert!((uniform.css_ambient_color.w - 1.65).abs() < 1e-6);
        assert!((uniform.css_key_color.x - 1.35).abs() < 1e-6);
        assert!((uniform.css_ambient_color.x - 0.193).abs() < 1e-6);
        assert!((uniform.fog_distances.y - 1450.25).abs() < 1e-6);
        assert_eq!(uniform.shadow_override.x, 0.0);
    }

    /// Fog is measured the same way in the world and character shaders, and a
    /// sky factor of 1 leaves it as it is.
    #[test]
    fn the_sky_factor_is_neutral_at_one() {
        let world = include_str!("swtor_lighting.wgsl");
        let characters = include_str!("swtor_char_lighting.wgsl");
        for source in [world, characters] {
            assert!(source.contains("1.0 + sky_t * (sky_factor - 1.0)"));
            assert!(source.contains("let dist = swtor_clip_fog_distance(world_pos);"));
        }
    }

    #[test]
    fn pack_world_row3_encodes_room_light_direction_and_shadow_flag() {
        let mut pixels = vec![0u8; RAMP_WIDTH * RAMP_HEIGHT * 4];
        pack_world_row3(
            &mut pixels,
            [1.0, 1.0, 1.0],
            1.0,
            0.55,
            0.30,
            SwtorFogParams::default(),
            SwtorRoomLightParams {
                light_dir: [0.0, 1.0, 0.0],
                use_room_dir: true,
                sample_shadows: false,
            },
            true,
        );
        let p6 = (3 * RAMP_WIDTH + 6) * 4;
        let p7 = (3 * RAMP_WIDTH + 7) * 4;
        assert_eq!(pixels[p6 + 3], 255, "use_room_dir flag must be set");
        assert!((pixels[p7] as i32 - 128).abs() <= 1);
        assert_eq!(pixels[p7 + 1], 255);
        assert!((pixels[p7 + 2] as i32 - 128).abs() <= 1);
        assert_eq!(
            pixels[p7 + 3],
            0,
            "sample_shadows must be 0 for indoor room"
        );
    }
}
