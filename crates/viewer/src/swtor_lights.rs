//! SWTOR-native GPU local-light buffer and atlas packing for OpenHero.
//!
//! Replaces Bevy's candela `* 0.000014` round-trip and 96-lamp cap with a
//! direct storage buffer (`@binding(125)`) carrying authored `.lit` color,
//! intensity, range, `Omni`/`Spot`/`Projected` geometry, `lightIlluminationMap`
//! gobo atlas rects, `lightFalloffMap` curves, per-light `rampLightMap` rows,
//! `ShadowAngle`, `ShadowDeadZone`, and `DoCharacters` / `DoSpecular` /
//! `DoBump` / `Reflect` flags.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, ShaderType, TextureDimension, TextureFormat};
use bevy::render::storage::ShaderBuffer;

/// Placed `.lit` light type constants matching `swtor_world::lighting::LightType`.
pub const SWTOR_LIGHT_TYPE_DIRECTIONAL: u32 = 1;
pub const SWTOR_LIGHT_TYPE_OMNI: u32 = 2;
pub const SWTOR_LIGHT_TYPE_SPOT: u32 = 3;
pub const SWTOR_LIGHT_TYPE_PROJECTED: u32 = 4;

/// Per-light bitmask flags packed into `GpuSwtorLocalLight::meta.y`.
pub const SWTOR_LIGHT_FLAG_DO_CHARACTERS: u32 = 1 << 0;
pub const SWTOR_LIGHT_FLAG_DO_SPECULAR: u32 = 1 << 1;
pub const SWTOR_LIGHT_FLAG_DO_BUMP: u32 = 1 << 2;
pub const SWTOR_LIGHT_FLAG_REFLECT: u32 = 1 << 3;
pub const SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS: u32 = 1 << 4;
pub const SWTOR_LIGHT_FLAG_DO_GRANNY: u32 = 1 << 5;
pub const SWTOR_LIGHT_FLAG_DO_SPEED_TREE: u32 = 1 << 6;
pub const SWTOR_LIGHT_FLAG_DO_WATER: u32 = 1 << 7;
pub const SWTOR_LIGHT_FLAG_CASTS_SHADOWS: u32 = 1 << 8;
pub const SWTOR_LIGHT_FLAG_HAS_GOBO: u32 = 1 << 9;
pub const SWTOR_LIGHT_FLAG_HAS_FALLOFF: u32 = 1 << 10;
pub const SWTOR_LIGHT_FLAG_HAS_RAMP: u32 = 1 << 11;

/// Width in texels of every 1D falloff curve and per-light ramp row in the
/// shared `falloff_ramp_atlas` texture.
pub const FALLOFF_RAMP_ATLAS_WIDTH: u32 = 64;

/// Tile edge size in texels for each packed `lightIlluminationMap` gobo inside
/// `gobo_atlas`.
pub const GOBO_TILE_SIZE: u32 = 64;

/// One active SWTOR local light uploaded to `@binding(125)`.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuSwtorLocalLight {
    /// `.xyz` = unshifted world position, `.w` = `range` (metres).
    pub pos_range: Vec4,
    /// `.rgb` = direct SWTOR sRGB colour * intensity * fade, `.w` = `intensity * fade`.
    pub color_intensity: Vec4,
    /// `.xyz` = unit direction the light shines along, `.w` = `cos(outer_angle)`.
    pub dir_cos_outer: Vec4,
    /// `.xyz` = projected right axis (local `+X`), `.w` = `cos(inner_angle)`.
    pub proj_right_cos_inner: Vec4,
    /// `.xyz` = projected up axis (local `-Y`, mapping `+Y` to top UV `v = 0`), `.w` = `tan(outer_angle)`.
    pub proj_up_tan_outer: Vec4,
    /// `.xy` = gobo atlas UV origin, `.zw` = gobo atlas UV size (`lightIlluminationMap`).
    pub gobo_uv_rect: Vec4,
    /// `.x` = falloff curve V (`< 0.0` if absent), `.y` = per-light ramp V0 (`< 0.0` if absent),
    /// `.z` = `ShadowAngle` (radians, `[0.7853982, 1.5707964]`), `.w` = `ShadowDeadZone` (`>= 0.01`).
    pub map_and_shadow: Vec4,
    /// `.xyz` = per-axis half-extents `(half_x, half_y, half_z)` in metres,
    /// `.w` = `inv_rear_falloff` (`1.0 / max(1.0 - source_offset, 0.01)` for `Omni`, `1.0` otherwise).
    pub extents_rear: Vec4,
    /// `.x` = `light_type` (`1`=Directional, `2`=Omni, `3`=Spot, `4`=Projected), `.y` = flags bitmask,
    /// `.z` = `falloff_ramp_height` (texels, for row step `1.0 / height`), `.w` = packed shadow depth bias bits.
    pub meta: UVec4,
}

/// Dynamic GPU storage buffer of all active SWTOR local lights (`@binding(125)`).
#[derive(ShaderType, Clone, Debug, Default)]
pub struct GpuSwtorLocalLights {
    pub count: u32,
    pub _pad0: u32,
    pub _pad1: u32,
    pub _pad2: u32,
    #[shader(size(runtime))]
    pub lights: Vec<GpuSwtorLocalLight>,
}

/// How many local lights the shared light list holds. The list always has
/// this many entries, and `count` says how many are in use.
///
/// The size must never change. Bevy writes a buffer of the same size in
/// place, but it makes a new GPU buffer when the size changes. Materials
/// keep the buffer they were first bound to, so a material built before a
/// size change would keep the lights of that moment for good.
pub const MAX_LOCAL_LIGHTS: usize = 1024;

/// Rows of the light texture: a light's nine fields and the count.
const LIGHT_TEXTURE_ROWS: usize = 10;

impl GpuSwtorLocalLights {
    /// Builds the full-size light list from the lights in use. The entries
    /// past the last light are zeroed placeholders. Callers keep `lights` at
    /// or below [`MAX_LOCAL_LIGHTS`]; any extra lights are dropped.
    pub fn padded(mut lights: Vec<GpuSwtorLocalLight>) -> Self {
        lights.truncate(MAX_LOCAL_LIGHTS);
        let count = lights.len() as u32;
        lights.resize(MAX_LOCAL_LIGHTS, GpuSwtorLocalLight::default());
        Self {
            count,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
            lights,
        }
    }

    /// The list as the pixels of [`Self::empty_texture`]: a light a column,
    /// its fields in rows 0 to 7, its type, flags and ramp height as numbers
    /// and its shadow bias in row 8, and the count in row 9.
    pub fn texture_pixels(&self) -> Vec<u8> {
        let mut texels = vec![Vec4::ZERO; MAX_LOCAL_LIGHTS * LIGHT_TEXTURE_ROWS];
        for (x, light) in self.lights.iter().take(MAX_LOCAL_LIGHTS).enumerate() {
            let rows = [
                light.pos_range,
                light.color_intensity,
                light.dir_cos_outer,
                light.proj_right_cos_inner,
                light.proj_up_tan_outer,
                light.gobo_uv_rect,
                light.map_and_shadow,
                light.extents_rear,
                Vec4::new(
                    light.meta.x as f32,
                    light.meta.y as f32,
                    light.meta.z as f32,
                    f32::from_bits(light.meta.w),
                ),
            ];
            for (y, row) in rows.into_iter().enumerate() {
                texels[y * MAX_LOCAL_LIGHTS + x] = row;
            }
        }
        texels[(LIGHT_TEXTURE_ROWS - 1) * MAX_LOCAL_LIGHTS].x = self.count as f32;
        texels
            .iter()
            .flat_map(|t| t.to_array())
            .flat_map(f32::to_le_bytes)
            .collect()
    }

    /// The light texture with no lights in use. Its size and format never
    /// change, so Bevy writes a new list into the same GPU texture and every
    /// material keeps seeing it.
    pub fn empty_texture() -> Image {
        Image::new(
            Extent3d {
                width: MAX_LOCAL_LIGHTS as u32,
                height: LIGHT_TEXTURE_ROWS as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            Self::padded(Vec::new()).texture_pixels(),
            TextureFormat::Rgba32Float,
            RenderAssetUsages::default(),
        )
    }

    /// Creates the full-size light list with no lights in use.
    pub fn empty_buffer() -> ShaderBuffer {
        ShaderBuffer::from(Self::padded(Vec::new()))
    }
}

/// Shared GPU handles and lookup tables for SWTOR-native local lights.
#[derive(Resource, Clone)]
pub struct SwtorLocalLightsResource {
    pub buffer: Handle<ShaderBuffer>,
    /// The same list as a texture, for the materials that share a bind group
    /// (a bind group of many materials has no room for a buffer of one).
    pub texture: Handle<Image>,
    pub gobo_atlas: Handle<Image>,
    pub falloff_ramp_atlas: Handle<Image>,
    pub gobo_rects: HashMap<String, [f32; 4]>,
    pub falloff_rows: HashMap<String, f32>,
    pub ramp_rows: HashMap<String, f32>,
    pub falloff_ramp_height: u32,
}

/// Component placed on every spawned `.lit` lamp and `_fxLightList` light so
/// `viewer_lighting` can pack all active lights directly into the GPU storage
/// buffer without Bevy candela conversion or a 96-lamp cap.
#[derive(Component, Clone, Debug)]
pub struct SwtorLocalLightSource {
    pub light_type: u32,
    pub color: [f32; 3],
    pub intensity: f32,
    pub range: f32,
    pub half_extents: Vec3,
    pub inv_rear_falloff: f32,
    pub dir: Vec3,
    pub proj_right: Vec3,
    pub proj_up: Vec3,
    pub inner_angle: f32,
    pub outer_angle: f32,
    pub shadow_angle: f32,
    pub shadow_dead_zone: f32,
    pub shadow_depth_bias: f32,
    pub flags: u32,
    pub gobo_uv_rect: [f32; 4],
    pub falloff_v: f32,
    pub ramp_v: f32,
    pub room: String,
    pub restrict_to_room: bool,
    pub fade: f32,
    pub target_fade: f32,
}

impl SwtorLocalLightSource {
    /// Builds the `flags` bitmask from parsed `.lit` booleans and optional
    /// atlas lookups.
    #[allow(clippy::too_many_arguments)]
    pub fn build_flags(
        do_characters: bool,
        do_specular: bool,
        do_bump: bool,
        reflect: bool,
        do_heightmaps: bool,
        do_granny: bool,
        do_speed_tree: bool,
        do_water: bool,
        casts_shadows: bool,
        has_gobo: bool,
        has_falloff: bool,
        has_ramp: bool,
    ) -> u32 {
        let mut flags = 0u32;
        if do_characters {
            flags |= SWTOR_LIGHT_FLAG_DO_CHARACTERS;
        }
        if do_specular {
            flags |= SWTOR_LIGHT_FLAG_DO_SPECULAR;
        }
        if do_bump {
            flags |= SWTOR_LIGHT_FLAG_DO_BUMP;
        }
        if reflect {
            flags |= SWTOR_LIGHT_FLAG_REFLECT;
        }
        if do_heightmaps {
            flags |= SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS;
        }
        if do_granny {
            flags |= SWTOR_LIGHT_FLAG_DO_GRANNY;
        }
        if do_speed_tree {
            flags |= SWTOR_LIGHT_FLAG_DO_SPEED_TREE;
        }
        if do_water {
            flags |= SWTOR_LIGHT_FLAG_DO_WATER;
        }
        if casts_shadows {
            flags |= SWTOR_LIGHT_FLAG_CASTS_SHADOWS;
        }
        if has_gobo {
            flags |= SWTOR_LIGHT_FLAG_HAS_GOBO;
        }
        if has_falloff {
            flags |= SWTOR_LIGHT_FLAG_HAS_FALLOFF;
        }
        if has_ramp {
            flags |= SWTOR_LIGHT_FLAG_HAS_RAMP;
        }
        flags
    }

    /// Computes an orthonormal projection basis `(dir, right, up)` from a
    /// fixture's world-space rotation quaternion.
    pub fn projection_basis(rotation: Quat) -> (Vec3, Vec3, Vec3) {
        let dir = (rotation * Vec3::Z).normalize_or(Vec3::NEG_Y);
        let raw_right = rotation * Vec3::X;
        let right = (raw_right - dir * raw_right.dot(dir))
            .try_normalize()
            .unwrap_or_else(|| {
                let fallback_up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
                dir.cross(fallback_up).normalize_or(Vec3::X)
            });
        let up = right.cross(dir).normalize_or(Vec3::Y);
        (dir, right, up)
    }

    /// Converts this source light into its GPU record at world position `pos`.
    pub fn to_gpu(
        &self,
        pos: Vec3,
        intensity_scale: f32,
        active_shadow: bool,
        falloff_ramp_height: u32,
    ) -> GpuSwtorLocalLight {
        let eff_intensity = (self.intensity * self.fade * intensity_scale).max(0.0);
        let col = Vec3::from(self.color).max(Vec3::ZERO) * eff_intensity;
        let outer = self.outer_angle.clamp(0.01, 1.50);
        let inner = self.inner_angle.clamp(0.0, outer);
        let mut flags = self.flags;
        if !active_shadow {
            flags &= !SWTOR_LIGHT_FLAG_CASTS_SHADOWS;
        }
        let half_extents = self.half_extents.max(Vec3::splat(0.1));
        let inv_rear = if self.light_type == SWTOR_LIGHT_TYPE_OMNI {
            self.inv_rear_falloff.max(0.01)
        } else {
            1.0
        };
        GpuSwtorLocalLight {
            pos_range: Vec4::new(pos.x, pos.y, pos.z, self.range.max(0.1)),
            color_intensity: Vec4::new(col.x, col.y, col.z, eff_intensity),
            dir_cos_outer: Vec4::new(self.dir.x, self.dir.y, self.dir.z, outer.cos()),
            proj_right_cos_inner: Vec4::new(
                self.proj_right.x,
                self.proj_right.y,
                self.proj_right.z,
                inner.cos(),
            ),
            proj_up_tan_outer: Vec4::new(
                self.proj_up.x,
                self.proj_up.y,
                self.proj_up.z,
                outer.tan().max(0.05),
            ),
            gobo_uv_rect: Vec4::from(self.gobo_uv_rect),
            map_and_shadow: Vec4::new(
                self.falloff_v,
                self.ramp_v,
                self.shadow_angle.clamp(0.785_398_2, 1.570_796_4),
                self.shadow_dead_zone.max(0.01),
            ),
            extents_rear: Vec4::new(half_extents.x, half_extents.y, half_extents.z, inv_rear),
            meta: UVec4::new(
                self.light_type,
                flags,
                falloff_ramp_height.max(1),
                self.shadow_depth_bias.to_bits(),
            ),
        }
    }
}

/// Builds a 1x1 white linear RGBA8 image used as the fallback gobo atlas.
pub fn make_default_gobo_atlas() -> Image {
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
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// Builds a 64x4 white linear RGBA8 image used as the fallback falloff and
/// per-light ramp atlas.
pub fn make_default_falloff_ramp_atlas() -> Image {
    let mut image = Image::new(
        Extent3d {
            width: FALLOFF_RAMP_ATLAS_WIDTH,
            height: 4,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![255u8; (FALLOFF_RAMP_ATLAS_WIDTH * 4 * 4) as usize],
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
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

/// Packs decoded `lightIlluminationMap` gobo textures into a single 2D atlas
/// of `GOBO_TILE_SIZE x GOBO_TILE_SIZE` tiles with half-texel UV insets so
/// bilinear sampling never bleeds across neighboring gobos.
pub fn pack_gobo_atlas(
    gobos: &[(String, u32, u32, Vec<u8>)],
) -> (Image, HashMap<String, [f32; 4]>) {
    if gobos.is_empty() {
        return (make_default_gobo_atlas(), HashMap::new());
    }
    let cols = (gobos.len() as f32).sqrt().ceil().max(1.0) as u32;
    let rows = (gobos.len() as u32).div_ceil(cols).max(1);
    let atlas_w = cols * GOBO_TILE_SIZE;
    let atlas_h = rows * GOBO_TILE_SIZE;
    let mut pixels = vec![255u8; (atlas_w * atlas_h * 4) as usize];
    let mut rects = HashMap::with_capacity(gobos.len());

    for (idx, (key, src_w, src_h, src_rgba)) in gobos.iter().enumerate() {
        if *src_w == 0 || *src_h == 0 || src_rgba.len() < (*src_w * *src_h * 4) as usize {
            continue;
        }
        let col = (idx as u32) % cols;
        let row = (idx as u32) / cols;
        let dst_x0 = col * GOBO_TILE_SIZE;
        let dst_y0 = row * GOBO_TILE_SIZE;

        for ty in 0..GOBO_TILE_SIZE {
            let sy = ((ty as f32 + 0.5) / GOBO_TILE_SIZE as f32 * *src_h as f32)
                .floor()
                .clamp(0.0, (*src_h - 1) as f32) as u32;
            for tx in 0..GOBO_TILE_SIZE {
                let sx = ((tx as f32 + 0.5) / GOBO_TILE_SIZE as f32 * *src_w as f32)
                    .floor()
                    .clamp(0.0, (*src_w - 1) as f32) as u32;
                let s = ((sy * *src_w + sx) * 4) as usize;
                let d = (((dst_y0 + ty) * atlas_w + (dst_x0 + tx)) * 4) as usize;
                pixels[d..d + 4].copy_from_slice(&src_rgba[s..s + 4]);
            }
        }

        let inset_u = 0.5 / atlas_w as f32;
        let inset_v = 0.5 / atlas_h as f32;
        let u0 = dst_x0 as f32 / atlas_w as f32 + inset_u;
        let v0 = dst_y0 as f32 / atlas_h as f32 + inset_v;
        let uw = (GOBO_TILE_SIZE as f32 / atlas_w as f32 - 2.0 * inset_u).max(0.0);
        let vh = (GOBO_TILE_SIZE as f32 / atlas_h as f32 - 2.0 * inset_v).max(0.0);
        rects.insert(key.to_ascii_lowercase(), [u0, v0, uw, vh]);
    }

    let mut image = Image::new(
        Extent3d {
            width: atlas_w,
            height: atlas_h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    (image, rects)
}

/// Packs 1D `lightFalloffMap` curves (1 row each) and 2D per-light
/// `rampLightMap` curves (2 rows each: shadowed row then lit row) into one
/// `64 x H` linear RGBA8 atlas.
pub fn pack_falloff_ramp_atlas(
    falloffs: &[(String, Vec<[f32; 3]>)],
    ramps: &[(String, Vec<[f32; 3]>, Vec<[f32; 3]>)],
) -> (Image, HashMap<String, f32>, HashMap<String, f32>, u32) {
    let total_rows = (falloffs.len() + ramps.len() * 2).max(4) as u32;
    let width = FALLOFF_RAMP_ATLAS_WIDTH;
    let mut pixels = vec![255u8; (width * total_rows * 4) as usize];
    let mut falloff_rows = HashMap::with_capacity(falloffs.len());
    let mut ramp_rows = HashMap::with_capacity(ramps.len());

    let write_row = |buf: &mut [u8], row: u32, samples: &[[f32; 3]]| {
        if samples.is_empty() {
            return;
        }
        let n = samples.len();
        for x in 0..width {
            let t = x as f32 / (width - 1) as f32;
            let f = t * (n - 1) as f32;
            let lo = (f.floor() as usize).min(n - 1);
            let hi = (lo + 1).min(n - 1);
            let frac = f - lo as f32;
            let c = [
                samples[lo][0] + (samples[hi][0] - samples[lo][0]) * frac,
                samples[lo][1] + (samples[hi][1] - samples[lo][1]) * frac,
                samples[lo][2] + (samples[hi][2] - samples[lo][2]) * frac,
            ];
            let i = ((row * width + x) * 4) as usize;
            buf[i] = (c[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[i + 1] = (c[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[i + 2] = (c[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[i + 3] = 255;
        }
    };

    let mut cur_row = 0u32;
    for (key, samples) in falloffs {
        write_row(&mut pixels, cur_row, samples);
        let v = (cur_row as f32 + 0.5) / total_rows as f32;
        falloff_rows.insert(key.to_ascii_lowercase(), v);
        cur_row += 1;
    }
    for (key, shadow_samples, lit_samples) in ramps {
        write_row(&mut pixels, cur_row, shadow_samples);
        write_row(&mut pixels, cur_row + 1, lit_samples);
        let v0 = (cur_row as f32 + 0.5) / total_rows as f32;
        ramp_rows.insert(key.to_ascii_lowercase(), v0);
        cur_row += 2;
    }

    let mut image = Image::new(
        Extent3d {
            width,
            height: total_rows,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    (image, falloff_rows, ramp_rows, total_rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_local_light_preserves_direct_color_flags_and_shadow_bounds() {
        let (dir, right, up) = SwtorLocalLightSource::projection_basis(Quat::IDENTITY);
        let flags = SwtorLocalLightSource::build_flags(
            false, // DoCharacters = false
            false, // DoSpecular = false
            true,  // DoBump = true
            false, // Reflect = false
            true, true, false, false, true, true, true, true,
        );
        let src = SwtorLocalLightSource {
            light_type: SWTOR_LIGHT_TYPE_PROJECTED,
            color: [0.9, 0.5, 0.2],
            intensity: 1.5,
            range: 18.0,
            half_extents: Vec3::new(9.0, 12.0, 18.0),
            inv_rear_falloff: 5.0,
            dir,
            proj_right: right,
            proj_up: up,
            inner_angle: 0.3,
            outer_angle: 0.7,
            shadow_angle: 1.2,
            shadow_dead_zone: 0.25,
            shadow_depth_bias: 0.02,
            flags,
            gobo_uv_rect: [0.01, 0.01, 0.48, 0.48],
            falloff_v: 0.125,
            ramp_v: 0.375,
            room: "room_a".into(),
            restrict_to_room: true,
            fade: 1.0,
            target_fade: 1.0,
        };
        let gpu = src.to_gpu(Vec3::new(1.0, 2.0, 3.0), 1.0, true, 8);
        assert_eq!(gpu.meta.x, SWTOR_LIGHT_TYPE_PROJECTED);
        assert_eq!(gpu.meta.y & SWTOR_LIGHT_FLAG_DO_CHARACTERS, 0);
        assert_eq!(gpu.meta.y & SWTOR_LIGHT_FLAG_DO_SPECULAR, 0);
        assert_ne!(gpu.meta.y & SWTOR_LIGHT_FLAG_DO_BUMP, 0);
        assert_eq!(gpu.meta.y & SWTOR_LIGHT_FLAG_REFLECT, 0);
        assert_ne!(gpu.meta.y & SWTOR_LIGHT_FLAG_CASTS_SHADOWS, 0);
        assert!((gpu.color_intensity.x - 1.35).abs() < 1e-4);
        assert!((gpu.color_intensity.y - 0.75).abs() < 1e-4);
        assert!((gpu.color_intensity.z - 0.30).abs() < 1e-4);
        assert!((gpu.map_and_shadow.z - 1.2).abs() < 1e-4);
        assert!((gpu.map_and_shadow.w - 0.25).abs() < 1e-4);
        assert!((gpu.extents_rear.x - 9.0).abs() < 1e-4);
        assert!((gpu.extents_rear.y - 12.0).abs() < 1e-4);
        assert!((gpu.extents_rear.z - 18.0).abs() < 1e-4);
        assert!((gpu.extents_rear.w - 1.0).abs() < 1e-4);

        let mut omni = src;
        omni.light_type = SWTOR_LIGHT_TYPE_OMNI;
        let omni_gpu = omni.to_gpu(Vec3::ZERO, 1.0, false, 8);
        assert!((omni_gpu.extents_rear.w - 5.0).abs() < 1e-4);
    }

    #[test]
    fn gobo_and_falloff_ramp_atlases_pack_distinct_entries() {
        let gobo_a = vec![200u8; 4 * 4 * 4];
        let gobo_b = vec![80u8; 4 * 4 * 4];
        let (img, rects) = pack_gobo_atlas(&[
            ("art/lights/gobo_a.dds".into(), 4, 4, gobo_a),
            ("art/lights/gobo_b.dds".into(), 4, 4, gobo_b),
        ]);
        assert_eq!(img.texture_descriptor.size.width, GOBO_TILE_SIZE * 2);
        assert_eq!(rects.len(), 2);
        let ra = rects["art/lights/gobo_a.dds"];
        let rb = rects["art/lights/gobo_b.dds"];
        assert!(rb[0] > ra[0]);

        let falloff = vec![[1.0, 1.0, 1.0], [0.5, 0.5, 0.5], [0.0, 0.0, 0.0]];
        let shadow = vec![[0.1, 0.1, 0.2], [0.4, 0.4, 0.5]];
        let lit = vec![[0.3, 0.3, 0.4], [1.0, 0.9, 0.8]];
        let (atlas, f_rows, r_rows, h) = pack_falloff_ramp_atlas(
            &[("art/lights/falloff_a.dds".into(), falloff)],
            &[("art/lights/ramp_a.dds".into(), shadow, lit)],
        );
        assert_eq!(h, 4);
        assert_eq!(atlas.texture_descriptor.size.height, 4);
        assert!(f_rows.contains_key("art/lights/falloff_a.dds"));
        assert!(r_rows.contains_key("art/lights/ramp_a.dds"));
        assert!(r_rows["art/lights/ramp_a.dds"] > f_rows["art/lights/falloff_a.dds"]);
    }
}
