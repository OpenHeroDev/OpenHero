//! SWTOR-native GPU local-light buffer and atlas packing for OpenHero.
//!
//! Replaces Bevy's candela `* 0.000014` round-trip and 96-lamp cap with a
//! direct list, an image of numbers (`@binding(125)`), carrying authored `.lit` color,
//! intensity, range, `Omni`/`Spot`/`Projected` geometry, `lightIlluminationMap`
//! gobo atlas rects, `lightFalloffMap` curves, per-light `rampLightMap` rows,
//! `ShadowAngle`, `ShadowDeadZone`, and `DoCharacters` / `DoSpecular` /
//! `DoBump` / `Reflect` flags.
//!
//! Both `@binding(125)` (`swtor_local_lights`) and `@binding(120)`
//! (`swtor_lighting_texels`) stay `Rgba32Float` `number_image` textures rather
//! than `ShaderStorageBuffer`s because Bevy's `AsBindGroup` bindless slab layout
//! forbids arbitrary per-material storage buffers inside `Bindless<E>`. The
//! graphics card copies the light list into a buffer that each view binds
//! (`lamp_buffer.rs`), and the shaders read that one where there is one.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::SpotLightShadowProjection;
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages,
};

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
    /// `.xyz` = projected up axis (local `+Y`), along which the gobo's `v` grows, `.w` = `tan(outer_angle)`.
    pub proj_up_tan_outer: Vec4,
    /// `.xy` = gobo atlas UV origin, `.zw` = gobo atlas UV size (`lightIlluminationMap`).
    pub gobo_uv_rect: Vec4,
    /// `.x` = falloff curve V (`< 0.0` if absent), `.y` = per-light ramp V0 (`< 0.0` if absent),
    /// `.z` = how wide the shadow edge is blurred ([`lamp_shadow_kernel`]), `.w` = unused.
    pub map_and_shadow: Vec4,
    /// `.xyz` = per-axis half-extents `(half_x, half_y, half_z)` in metres,
    /// `.w` = `inv_rear_falloff` (`1.0 / max(1.0 - source_offset, 0.01)` for `Omni`, `1.0` otherwise).
    pub extents_rear: Vec4,
    /// `.x` = `light_type` (`1`=Directional, `2`=Omni, `3`=Spot, `4`=Projected) plus eight times the
    /// number of the room the light is restricted to (`0` = no restriction), `.y` = flags bitmask,
    /// `.z` = `falloff_ramp_height` (texels, for row step `1.0 / height`), `.w` = packed shadow depth bias bits.
    pub meta: UVec4,
}

/// The largest number a lighting zone can have. It fits the two ramp bytes
/// that carry it to world surfaces.
pub const MAX_ROOM_NUMBER: u32 = 65_534;

/// The room of a restricted lamp whose room has no lighting zone. No surface
/// carries this number, so the lamp lights only surfaces without a room. The
/// surfaces of its own room are among them.
pub const ROOM_WITHOUT_ZONE: u32 = MAX_ROOM_NUMBER + 1;

impl GpuSwtorLocalLight {
    /// Limits the light to the surfaces of one room and the surfaces that
    /// belong to no room. The number stays exact as the `f32` it is sent as.
    pub fn restrict_to_room(&mut self, room: u32) {
        self.meta.x = (self.meta.x & 7) | (room.min(ROOM_WITHOUT_ZONE) << 3);
    }
}

/// The list of all active SWTOR local lights (`@binding(125)`).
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
/// The size must never change. Bevy writes an image of the same size in
/// place, but it makes a new GPU texture when the size changes. Materials
/// keep the texture they were first bound to, so a material built before a
/// size change would keep the lights of that moment for good.
pub const MAX_LOCAL_LIGHTS: usize = 1024;

/// Rows of the light list's image:
/// - rows `0..9`: 9 `Vec4` fields per light (`x = 0..1023`)
/// - row `9`:
///   - `(0, 9) = (count, grid_origin_x, grid_origin_z, inv_xz_cell_size)`
///   - `(1, 9) = (grid_origin_y, inv_y_cell_size, 0.0, 0.0)`
/// - rows `10..18`: `16x16x4` 3D spatial light grid (`x = (cy * 16 + cz) * 16 + cx`),
///   up to 62 light indices per cell packed two 11-bit indices per `f32` (`a | (b << 11)`).
/// - rows `18..20`: the box that holds every point a light can reach. Its lowest and its
///   highest corner stand side by side, so the two rows are one run of 2048 texels.
pub const LIGHT_GRID_XZ_DIM: usize = 16;
pub const LIGHT_GRID_Y_DIM: usize = 4;
pub const LIGHT_GRID_CELLS: usize = LIGHT_GRID_XZ_DIM * LIGHT_GRID_XZ_DIM * LIGHT_GRID_Y_DIM;
pub const LIGHT_GRID_FIRST_ROW: usize = 10;
pub const LIGHT_GRID_ROWS: usize = 8;
pub const LIGHT_GRID_MAX_PER_CELL: usize = 62;
pub const LIGHT_BOX_FIRST_ROW: usize = LIGHT_GRID_FIRST_ROW + LIGHT_GRID_ROWS;
pub const LIGHT_BOX_ROWS: usize = 2;
const LIGHT_TEXEL_ROWS: usize = LIGHT_BOX_FIRST_ROW + LIGHT_BOX_ROWS;

/// Where the lowest corner of a light's box is in the list. The highest corner
/// is the next texel.
const fn light_box_texel(light: usize) -> usize {
    LIGHT_BOX_FIRST_ROW * MAX_LOCAL_LIGHTS + 2 * light
}

#[inline]
fn write_vec4_bytes(bytes: &mut [u8], texel_idx: usize, v: Vec4) {
    let off = texel_idx * 16;
    let a = v.to_array();
    bytes[off..off + 4].copy_from_slice(&a[0].to_le_bytes());
    bytes[off + 4..off + 8].copy_from_slice(&a[1].to_le_bytes());
    bytes[off + 8..off + 12].copy_from_slice(&a[2].to_le_bytes());
    bytes[off + 12..off + 16].copy_from_slice(&a[3].to_le_bytes());
}

/// Encodes one row-8 `(meta.x, meta.y, meta.z, shadow_hint)` texel into
/// 16 little-endian `Rgba32Float` bytes for render-world shadow hint patching.
#[inline]
pub fn shadow_hint_texel_bytes(meta_xyz: [f32; 3], shadow_index: Option<u32>) -> [u8; 16] {
    let hint = shadow_index.map_or(-1.0f32, |idx| idx as f32);
    let mut bytes = [0u8; 16];
    bytes[0..4].copy_from_slice(&meta_xyz[0].to_le_bytes());
    bytes[4..8].copy_from_slice(&meta_xyz[1].to_le_bytes());
    bytes[8..12].copy_from_slice(&meta_xyz[2].to_le_bytes());
    bytes[12..16].copy_from_slice(&hint.to_le_bytes());
    bytes
}

#[inline]
fn light_rows(light: &GpuSwtorLocalLight) -> [Vec4; 9] {
    let shadow_hint = if light.meta.w == u32::MAX {
        -1.0
    } else {
        light.meta.w as f32
    };
    [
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
            shadow_hint,
        ),
    ]
}

/// Reusable scratch buffer for [`GpuSwtorLocalLights::write_into_bytes_with_scratch`],
/// avoiding a 124 KiB heap allocation on every dirty local-light upload.
#[derive(Default)]
pub struct SpatialGridScratch {
    cell_lists: Vec<u16>,
}

#[inline]
fn cell_light_priority(light: &GpuSwtorLocalLight, reach: f32, cell_center: Vec3) -> f32 {
    let d = light.pos_range.truncate() - cell_center;
    let dist_sq = d.length_squared();
    let r_sq = (reach * reach).max(0.01);
    let att = 1.0 / (1.0 + dist_sq / r_sq);
    let brightness = light
        .color_intensity
        .x
        .max(light.color_intensity.y)
        .max(light.color_intensity.z)
        .max(light.color_intensity.w)
        .max(0.001);
    let shadow_boost = if (light.meta.y & SWTOR_LIGHT_FLAG_CASTS_SHADOWS) != 0 {
        4.0
    } else {
        1.0
    };
    brightness * att * shadow_boost
}

/// The box in the world that holds every point `light` can reach.
///
/// It follows the volumes `swtor_sample_local_light` tests, so a point outside
/// the box gets nothing from the light. An omni or directional light fills a
/// turned box, which its rear falloff shortens or lengthens behind it. A spot
/// or projected light fills a pyramid that starts at the light.
fn light_box(light: &GpuSwtorLocalLight) -> (Vec3, Vec3) {
    /// Covers rounding, and the shader's smallest pyramid width.
    const PAD_M: f32 = 0.05;
    let at = light.pos_range.truncate();
    let reach = (light.extents_rear.truncate().length() * 2.0).max(light.pos_range.w);
    let ball = (at - reach, at + reach);
    let right = light.proj_right_cos_inner.truncate();
    let up = light.proj_up_tan_outer.truncate();
    let ahead = light.dir_cos_outer.truncate();
    let square = [right, up, ahead]
        .iter()
        .all(|axis| (axis.length_squared() - 1.0).abs() < 1e-2)
        && right.dot(up).abs() < 1e-2
        && right.dot(ahead).abs() < 1e-2
        && up.dot(ahead).abs() < 1e-2;
    if !square {
        return ball;
    }
    let half = light.extents_rear.truncate().max(Vec3::splat(0.1));
    let kind = light.meta.x & 7;
    let (lo, hi) = if kind == SWTOR_LIGHT_TYPE_OMNI || kind == SWTOR_LIGHT_TYPE_DIRECTIONAL {
        let rear = half.z / light.extents_rear.w.max(0.01);
        let centre = at + ahead * ((half.z - rear) * 0.5);
        let size = right.abs() * half.x + up.abs() * half.y + ahead.abs() * ((half.z + rear) * 0.5);
        (centre - size, centre + size)
    } else {
        // The wider of the cone and the pyramid, since the picture a light
        // throws decides which of them the shader uses.
        let cos_outer = light.dir_cos_outer.w;
        if cos_outer < 0.05 {
            return ball;
        }
        let cone = (1.0 - cos_outer * cos_outer).max(0.0).sqrt() / cos_outer;
        let widest = cone.max(light.proj_up_tan_outer.w);
        let side =
            right.abs() * half.x.max(half.z * widest) + up.abs() * half.y.max(half.z * widest);
        let far = at + ahead * half.z;
        (at.min(far - side), at.max(far + side))
    };
    ((lo - PAD_M).max(ball.0), (hi + PAD_M).min(ball.1))
}

fn write_spatial_grid(
    lights: &[GpuSwtorLocalLight],
    bytes: &mut [u8],
    scratch: &mut SpatialGridScratch,
) {
    let count = lights.len().min(MAX_LOCAL_LIGHTS);
    let cell_total = LIGHT_GRID_CELLS;
    if count == 0 {
        write_vec4_bytes(bytes, 9 * MAX_LOCAL_LIGHTS, Vec4::ZERO);
        write_vec4_bytes(bytes, 9 * MAX_LOCAL_LIGHTS + 1, Vec4::ZERO);
        let grid_start = LIGHT_GRID_FIRST_ROW * MAX_LOCAL_LIGHTS * 16;
        let grid_end = LIGHT_TEXEL_ROWS * MAX_LOCAL_LIGHTS * 16;
        bytes[grid_start..grid_end].fill(0);
        return;
    }

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    let mut reaches = [0.0f32; MAX_LOCAL_LIGHTS];
    let mut boxes = [(Vec3::ZERO, Vec3::ZERO); MAX_LOCAL_LIGHTS];
    for (i, l) in lights.iter().take(count).enumerate() {
        reaches[i] = (l.extents_rear.truncate().length() * 2.0).max(l.pos_range.w);
        let (lo, hi) = light_box(l);
        boxes[i] = (lo, hi);
        min_x = min_x.min(lo.x);
        max_x = max_x.max(hi.x);
        min_y = min_y.min(lo.y);
        max_y = max_y.max(hi.y);
        min_z = min_z.min(lo.z);
        max_z = max_z.max(hi.z);
    }
    min_x -= 0.5;
    min_y -= 0.5;
    min_z -= 0.5;
    max_x += 0.5;
    max_y += 0.5;
    max_z += 0.5;

    let span_xz = (max_x - min_x).max(max_z - min_z).max(1.0);
    let xz_cell_size = (span_xz / LIGHT_GRID_XZ_DIM as f32).max(2.0);
    let inv_xz_cell_size = 1.0 / xz_cell_size;

    let span_y = (max_y - min_y).max(1.0);
    let y_cell_size = (span_y / LIGHT_GRID_Y_DIM as f32).max(2.0);
    let inv_y_cell_size = 1.0 / y_cell_size;

    write_vec4_bytes(
        bytes,
        9 * MAX_LOCAL_LIGHTS,
        Vec4::new(count as f32, min_x, min_z, inv_xz_cell_size),
    );
    write_vec4_bytes(
        bytes,
        9 * MAX_LOCAL_LIGHTS + 1,
        Vec4::new(min_y, inv_y_cell_size, 0.0, 0.0),
    );

    for (li, (lo, hi)) in boxes.iter().take(count).enumerate() {
        let at = light_box_texel(li);
        write_vec4_bytes(bytes, at, lo.extend(0.0));
        write_vec4_bytes(bytes, at + 1, hi.extend(0.0));
    }

    let mut cell_counts = [0u16; LIGHT_GRID_CELLS];
    let needed = cell_total * LIGHT_GRID_MAX_PER_CELL;
    if scratch.cell_lists.len() < needed {
        scratch.cell_lists.resize(needed, 0);
    }
    let cell_lists = &mut scratch.cell_lists[..needed];

    for (li, l) in lights.iter().take(count).enumerate() {
        let r = reaches[li];
        let (lo, hi) = boxes[li];
        let x0 = (((lo.x - min_x) * inv_xz_cell_size).floor() as i32)
            .clamp(0, LIGHT_GRID_XZ_DIM as i32 - 1) as usize;
        let x1 = (((hi.x - min_x) * inv_xz_cell_size).floor() as i32)
            .clamp(0, LIGHT_GRID_XZ_DIM as i32 - 1) as usize;
        let y0 = (((lo.y - min_y) * inv_y_cell_size).floor() as i32)
            .clamp(0, LIGHT_GRID_Y_DIM as i32 - 1) as usize;
        let y1 = (((hi.y - min_y) * inv_y_cell_size).floor() as i32)
            .clamp(0, LIGHT_GRID_Y_DIM as i32 - 1) as usize;
        let z0 = (((lo.z - min_z) * inv_xz_cell_size).floor() as i32)
            .clamp(0, LIGHT_GRID_XZ_DIM as i32 - 1) as usize;
        let z1 = (((hi.z - min_z) * inv_xz_cell_size).floor() as i32)
            .clamp(0, LIGHT_GRID_XZ_DIM as i32 - 1) as usize;
        let li_u16 = li as u16;
        for cy in y0..=y1 {
            let y_base = cy * LIGHT_GRID_XZ_DIM * LIGHT_GRID_XZ_DIM;
            let ccy = min_y + (cy as f32 + 0.5) * y_cell_size;
            for cz in z0..=z1 {
                let row_base = y_base + cz * LIGHT_GRID_XZ_DIM;
                let ccz = min_z + (cz as f32 + 0.5) * xz_cell_size;
                for cx in x0..=x1 {
                    let cell = row_base + cx;
                    let c = cell_counts[cell] as usize;
                    let list_base = cell * LIGHT_GRID_MAX_PER_CELL;
                    if c < LIGHT_GRID_MAX_PER_CELL {
                        cell_lists[list_base + c] = li_u16;
                        cell_counts[cell] = (c + 1) as u16;
                    } else {
                        let ccx = min_x + (cx as f32 + 0.5) * xz_cell_size;
                        let center = Vec3::new(ccx, ccy, ccz);
                        let new_score = cell_light_priority(l, r, center);
                        let mut worst_idx = 0usize;
                        let mut worst_score = f32::INFINITY;
                        for k in 0..LIGHT_GRID_MAX_PER_CELL {
                            let existing_li = cell_lists[list_base + k] as usize;
                            let s = cell_light_priority(
                                &lights[existing_li],
                                reaches[existing_li],
                                center,
                            );
                            if s < worst_score {
                                worst_score = s;
                                worst_idx = k;
                            }
                        }
                        if new_score > worst_score {
                            cell_lists[list_base + worst_idx] = li_u16;
                        }
                    }
                }
            }
        }
    }

    #[inline]
    fn pack_pair(list: &[u16], len: usize, idx: usize) -> f32 {
        let a = if idx < len { list[idx] as u32 } else { 0 };
        let b = if idx + 1 < len {
            list[idx + 1] as u32
        } else {
            0
        };
        (a | (b << 11)) as f32
    }

    for cell in 0..cell_total {
        let len = cell_counts[cell] as usize;
        let list = &cell_lists[cell * LIGHT_GRID_MAX_PER_CELL..][..LIGHT_GRID_MAX_PER_CELL];
        write_vec4_bytes(
            bytes,
            LIGHT_GRID_FIRST_ROW * MAX_LOCAL_LIGHTS + cell,
            Vec4::new(
                len as f32,
                pack_pair(list, len, 0),
                pack_pair(list, len, 2),
                pack_pair(list, len, 4),
            ),
        );
        let extra_rows = if len > 6 {
            (len - 6).div_ceil(8).min(LIGHT_GRID_ROWS - 1)
        } else {
            0
        };
        for r in 0..extra_rows {
            let base = 6 + r * 8;
            write_vec4_bytes(
                bytes,
                (LIGHT_GRID_FIRST_ROW + 1 + r) * MAX_LOCAL_LIGHTS + cell,
                Vec4::new(
                    pack_pair(list, len, base),
                    pack_pair(list, len, base + 2),
                    pack_pair(list, len, base + 4),
                    pack_pair(list, len, base + 6),
                ),
            );
        }
        for r in extra_rows..(LIGHT_GRID_ROWS - 1) {
            write_vec4_bytes(
                bytes,
                (LIGHT_GRID_FIRST_ROW + 1 + r) * MAX_LOCAL_LIGHTS + cell,
                Vec4::ZERO,
            );
        }
    }
}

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

    /// Writes active light columns `0..lights.len()` (zeroing `lights.len()..prev_count`),
    /// row 9 metadata, and the 32x32 XZ spatial light grid directly into `bytes`
    /// in-place, reusing `scratch` to avoid per-upload 124 KiB heap allocations.
    pub fn write_into_bytes_with_scratch(
        lights: &[GpuSwtorLocalLight],
        prev_count: usize,
        bytes: &mut Vec<u8>,
        scratch: &mut SpatialGridScratch,
    ) {
        let total_bytes = MAX_LOCAL_LIGHTS * LIGHT_TEXEL_ROWS * 16;
        if bytes.len() != total_bytes {
            bytes.resize(total_bytes, 0);
        }
        let count = lights.len().min(MAX_LOCAL_LIGHTS);
        for (x, light) in lights.iter().take(count).enumerate() {
            let rows = light_rows(light);
            for (y, row) in rows.into_iter().enumerate() {
                write_vec4_bytes(bytes, y * MAX_LOCAL_LIGHTS + x, row);
            }
        }
        let clear_end = prev_count.min(MAX_LOCAL_LIGHTS);
        for x in count..clear_end {
            for y in 0..9 {
                write_vec4_bytes(bytes, y * MAX_LOCAL_LIGHTS + x, Vec4::ZERO);
            }
            write_vec4_bytes(bytes, light_box_texel(x), Vec4::ZERO);
            write_vec4_bytes(bytes, light_box_texel(x) + 1, Vec4::ZERO);
        }
        write_spatial_grid(&lights[..count], bytes, scratch);
    }

    /// Writes active light columns `0..lights.len()` (zeroing `lights.len()..prev_count`),
    /// row 9 metadata, and the 32x32 XZ spatial light grid directly into `bytes`
    /// in-place, avoiding per-frame 160+ KB temporary allocations.
    pub fn write_into_bytes(lights: &[GpuSwtorLocalLight], prev_count: usize, bytes: &mut Vec<u8>) {
        let mut scratch = SpatialGridScratch::default();
        Self::write_into_bytes_with_scratch(lights, prev_count, bytes, &mut scratch);
    }

    /// New contents for the image [`Self::empty_image`] makes.
    pub fn image_bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0u8; MAX_LOCAL_LIGHTS * LIGHT_TEXEL_ROWS * 16];
        let count = (self.count as usize)
            .min(self.lights.len())
            .min(MAX_LOCAL_LIGHTS);
        Self::write_into_bytes(&self.lights[..count], 0, &mut bytes);
        bytes
    }

    /// The full-size light list with no lights in use.
    pub fn empty_image() -> Image {
        let bytes = vec![0u8; MAX_LOCAL_LIGHTS * LIGHT_TEXEL_ROWS * 16];
        let mut image = Image::new(
            Extent3d {
                width: MAX_LOCAL_LIGHTS as u32,
                height: LIGHT_TEXEL_ROWS as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            bytes,
            TextureFormat::Rgba32Float,
            RenderAssetUsages::default(),
        );
        // `lamp_buffer.rs` copies it into a buffer.
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        image
    }
}

/// Shared GPU handles and lookup tables for SWTOR-native local lights.
#[derive(Resource, Clone)]
pub struct SwtorLocalLightsResource {
    /// The lights in use ([`GpuSwtorLocalLights::image_bytes`]).
    pub lights: Handle<Image>,
    pub gobo_atlas: Handle<Image>,
    pub falloff_ramp_atlas: Handle<Image>,
    pub gobo_rects: HashMap<String, [f32; 4]>,
    pub falloff_rows: HashMap<String, f32>,
    pub ramp_rows: HashMap<String, f32>,
    pub falloff_ramp_height: u32,
}

/// A lamp whose shadow map would have a half angle with this tangent or more
/// gets no map. Such a map is almost 180 degrees wide, so everything in it
/// shrinks to nothing and it shows no shadow. The game's default angle is one
/// of these.
pub const LAMP_SHADOW_TAN_MAX: f32 = 100.0;

/// The nearest distance in metres at which a lamp's shadow map can start.
pub const LAMP_SHADOW_NEAR_MIN_M: f32 = 0.1;

/// One unit of the game in metres.
const GAME_UNIT_M: f32 = 10.0;

/// How wide the shader blurs the edge of a lamp's shadow, as a factor on its
/// sample offsets in pixels of the lamp's map.
///
/// `resolution` is the shadow resolution setting. The factor is 1 at 2048 and
/// 0.75 at 1024. A lamp with a quarter of a layer (`large` is false) has pixels
/// twice as wide in the world. Its factor is the one that belongs to half the
/// resolution, so its shadow edge is 1.5 times as wide as that of a large map
/// at 2048 and not twice as wide.
pub fn lamp_shadow_kernel(resolution: usize, large: bool) -> f32 {
    let resolution = resolution.min(2048) as f32;
    let own = if large { resolution } else { resolution * 0.5 };
    0.5 + own / 4096.0
}

/// The base 2 logarithm of a number above 0, with a straight line between the
/// powers of two. The game uses this rough form for its shadow bias.
fn rough_log2(x: f32) -> f32 {
    let bits = x.to_bits();
    let exponent = (bits >> 23) as i32 - 127;
    let mantissa = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000);
    exponent as f32 + (mantissa - 1.0)
}

/// How far the game moves a surface toward the lamp before it compares the
/// surface with the lamp's shadow map, in the 0 to 1 depth of the map.
///
/// `scale` is the size the room gives the lamp and `position` is the lamp's
/// place, both in game units. `near` is the start of the map in game units. A
/// `modifier` of 0 or less counts as 1.
pub fn lamp_shadow_constant_bias(scale: Vec3, position: Vec3, near: f32, modifier: f32) -> f32 {
    let size = ((scale.x * scale.y + scale.z) * 0.5).max(1e-4);
    let part = if size > 1.0 { 0.25 } else { 1.0 };
    let mut factor = part / size + (1.0 - part);
    if near > 0.01 {
        factor *= near / 0.01;
    }
    let modifier = if modifier > 0.0 { modifier } else { 1.0 };
    let far_out = position.abs().max_element().max(2.0);
    rough_log2(far_out) * factor.min(16.0) * 1.666_666_7e-6 * modifier * 2.0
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
    /// The half angle in radians of the lamp's shadow map along an axis on
    /// which its box is as wide as it is deep, with the lamp's range worked in.
    pub shadow_angle: f32,
    /// How far in metres from the lamp its shadow map starts.
    pub shadow_dead_zone: f32,
    /// The lamp's own factor on the constant shadow bias, as the room stores
    /// it. A value of 0 or less counts as 1 ([`lamp_shadow_constant_bias`]).
    pub shadow_depth_bias: f32,
    /// The lamp's own `Range`, which [`Self::half_extents`] already holds. The
    /// size the room gives the lamp is the half extents over this factor.
    pub range_factor: f32,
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
    /// fixture's world-space rotation quaternion. They are the fixture's local
    /// `+Z`, `+X` and `+Y`. The gobo's `u` grows along `right` and its `v`
    /// grows along `up`.
    pub fn projection_basis(rotation: Quat) -> (Vec3, Vec3, Vec3) {
        let dir = (rotation * Vec3::Z).normalize_or(Vec3::NEG_Y);
        let raw_right = rotation * Vec3::X;
        let right = (raw_right - dir * raw_right.dot(dir))
            .try_normalize()
            .unwrap_or_else(|| {
                let fallback_up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
                dir.cross(fallback_up).normalize_or(Vec3::X)
            });
        let up = dir.cross(right).normalize_or(Vec3::Y);
        (dir, right, up)
    }

    /// The tangent of [`Self::shadow_angle`], from 0 to
    /// [`LAMP_SHADOW_TAN_MAX`].
    fn shadow_tan(&self) -> f32 {
        // The tangent of the nearest `f32` to a right angle is negative.
        if self.shadow_angle >= std::f32::consts::FRAC_PI_2 - 1e-3 {
            return LAMP_SHADOW_TAN_MAX;
        }
        self.shadow_angle.max(0.0).tan().min(LAMP_SHADOW_TAN_MAX)
    }

    /// Whether the lamp can have a shadow map at all.
    pub fn can_have_shadow_map(&self) -> bool {
        self.light_type == SWTOR_LIGHT_TYPE_DIRECTIONAL || self.shadow_tan() < LAMP_SHADOW_TAN_MAX
    }

    /// The tangents of the half angles of the lamp's shadow map along
    /// `proj_right` and `proj_up`. The map looks along `dir`. A directional
    /// lamp has no such angles.
    pub fn shadow_half_tangents(&self) -> Option<Vec2> {
        if self.light_type == SWTOR_LIGHT_TYPE_DIRECTIONAL {
            return None;
        }
        let half = self.half_extents.max(Vec3::splat(0.1));
        Some(Vec2::new(half.x, half.y) * (self.shadow_tan() / half.z))
    }

    /// Where the lamp's shadow map starts, in metres from the lamp.
    pub fn shadow_near(&self) -> f32 {
        self.shadow_dead_zone.max(LAMP_SHADOW_NEAR_MIN_M)
    }

    /// The matrices, the bias and the size of the shadow map of this lamp at
    /// the world position `pos`.
    ///
    /// The map looks along `dir` with `proj_up` at its top. It is a rectangle
    /// of the [`Self::shadow_half_tangents`] and ends at the lamp's longest
    /// half extent. The map of a directional lamp is a box as wide as the
    /// lamp's own box. As in the game, the lamp's range does not change its
    /// height. It starts one longest half extent behind the lamp
    /// and ends one in front of it.
    pub fn shadow_projection(&self, pos: Vec3, large: bool) -> SpotLightShadowProjection {
        let half = self.half_extents.max(Vec3::splat(0.1));
        let size = half / self.range_factor.max(0.01);
        let near = self.shadow_near();
        let far = half.max_element().max(near + 0.1);
        let back = -self.dir.normalize_or(Vec3::NEG_Y);
        let right = self
            .proj_up
            .cross(back)
            .try_normalize()
            .unwrap_or_else(|| back.any_orthonormal_vector());
        let up = back.cross(right);
        let tangents = self.shadow_half_tangents();
        let eye = if tangents.is_some() {
            pos
        } else {
            pos + back * far
        };
        let world_from_view = Mat4::from_cols(
            right.extend(0.0),
            up.extend(0.0),
            back.extend(0.0),
            eye.extend(1.0),
        );
        let clip_from_view = match tangents {
            Some(tan) => {
                let tan = tan.max(Vec2::splat(1e-3));
                let depth = near / (far - near);
                Mat4::from_cols(
                    Vec4::new(1.0 / tan.x, 0.0, 0.0, 0.0),
                    Vec4::new(0.0, 1.0 / tan.y, 0.0, 0.0),
                    Vec4::new(0.0, 0.0, depth, -1.0),
                    Vec4::new(0.0, 0.0, depth * far, 0.0),
                )
            }
            None => {
                let end = 2.0 * far;
                let depth = 1.0 / (end - near);
                Mat4::from_cols(
                    Vec4::new(1.0 / half.x, 0.0, 0.0, 0.0),
                    Vec4::new(0.0, 1.0 / size.y, 0.0, 0.0),
                    Vec4::new(0.0, 0.0, depth, 0.0),
                    Vec4::new(0.0, 0.0, depth * end, 1.0),
                )
            }
        };
        SpotLightShadowProjection {
            world_from_view,
            clip_from_view,
            orthographic: tangents.is_none(),
            constant_bias: lamp_shadow_constant_bias(
                size / GAME_UNIT_M,
                pos / GAME_UNIT_M,
                near / GAME_UNIT_M,
                self.shadow_depth_bias,
            ),
            large,
        }
    }

    /// The outer angle of the Bevy spot light that stands for the lamp, at most
    /// `max` radians.
    ///
    /// Bevy only uses it to find the screen tiles that the light reaches. The
    /// cone holds the corners of the rectangle of
    /// [`Self::shadow_half_tangents`]. A directional lamp has no cone and takes
    /// `max`.
    pub fn shadow_cone_angle(&self, max: f32) -> f32 {
        self.shadow_half_tangents()
            .map_or(max, |tan| tan.length().atan().clamp(0.01, max))
    }

    /// How far in metres the lamp lights anything. An omni or a directional
    /// lamp lights its whole box, out to the corners.
    pub fn lit_reach(&self) -> f32 {
        match self.light_type {
            SWTOR_LIGHT_TYPE_OMNI | SWTOR_LIGHT_TYPE_DIRECTIONAL => {
                self.half_extents.length().max(self.range)
            }
            _ => self.range,
        }
    }

    /// Converts this source light into its GPU record at world position `pos`,
    /// optionally packing the matched Bevy shadow-light index hint into `meta.w`.
    pub fn to_gpu_with_shadow_index(
        &self,
        pos: Vec3,
        intensity_scale: f32,
        active_shadow: bool,
        falloff_ramp_height: u32,
        shadow_index: Option<u32>,
    ) -> GpuSwtorLocalLight {
        let mut gpu = self.to_gpu(pos, intensity_scale, active_shadow, falloff_ramp_height);
        gpu.meta.w = if active_shadow {
            shadow_index.unwrap_or(u32::MAX)
        } else {
            u32::MAX
        };
        gpu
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
            map_and_shadow: Vec4::new(self.falloff_v, self.ramp_v, 1.0, 0.0),
            extents_rear: Vec4::new(half_extents.x, half_extents.y, half_extents.z, inv_rear),
            meta: UVec4::new(self.light_type, flags, falloff_ramp_height.max(1), u32::MAX),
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
            shadow_depth_bias: 0.0,
            range_factor: 1.0,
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
        assert_eq!(gpu.map_and_shadow, Vec4::new(0.125, 0.375, 1.0, 0.0));
        assert!((gpu.extents_rear.x - 9.0).abs() < 1e-4);
        assert!((gpu.extents_rear.y - 12.0).abs() < 1e-4);
        assert!((gpu.extents_rear.z - 18.0).abs() < 1e-4);
        assert!((gpu.extents_rear.w - 1.0).abs() < 1e-4);

        let mut omni = src;
        omni.light_type = SWTOR_LIGHT_TYPE_OMNI;
        let omni_gpu = omni.to_gpu(Vec3::ZERO, 1.0, false, 8);
        assert!((omni_gpu.extents_rear.w - 5.0).abs() < 1e-4);
    }

    /// A casting omni lamp of the Jedi Temple on Tython. The scale and the
    /// turn in degrees are as the room stores them.
    fn temple_lamp(
        scale: [f32; 3],
        turn: [f32; 3],
        range: f32,
        angle: f32,
    ) -> SwtorLocalLightSource {
        let rotation = crate::model::placement_rotation(turn);
        let (dir, proj_right, proj_up) = SwtorLocalLightSource::projection_basis(rotation);
        let half_extents = Vec3::from(scale) * range * 10.0;
        SwtorLocalLightSource {
            light_type: SWTOR_LIGHT_TYPE_OMNI,
            color: [1.0; 3],
            intensity: 0.75,
            range: half_extents.max_element(),
            half_extents,
            inv_rear_falloff: 1.0,
            dir,
            proj_right,
            proj_up,
            inner_angle: 0.5,
            outer_angle: 1.4,
            shadow_angle: swtor_world::lighting::lamp_shadow_angle(angle, Some(range)),
            shadow_dead_zone: 0.1,
            shadow_depth_bias: 0.0,
            range_factor: range,
            flags: SWTOR_LIGHT_FLAG_CASTS_SHADOWS | SWTOR_LIGHT_FLAG_DO_GRANNY,
            gobo_uv_rect: [0.0; 4],
            falloff_v: -1.0,
            ramp_v: -1.0,
            room: "academy_interior".into(),
            restrict_to_room: false,
            fade: 1.0,
            target_fade: 1.0,
        }
    }

    fn temple_lamps() -> [SwtorLocalLightSource; 4] {
        [
            temple_lamp([3.25, 3.76, 1.64], [90.0, -90.0, -90.0], 0.6, 1.0),
            temple_lamp([2.63, 5.8, 1.83], [90.0, -99.06, 0.0], 0.6, 1.0),
            temple_lamp([1.69, 5.38, 1.7], [90.0, 0.0, 0.0], 0.6, 0.82),
            temple_lamp([1.2, 1.3, 1.15], [90.0, -55.23, 0.0], 1.0, 1.0),
        ]
    }

    /// Where a lamp's shadow map shows `p`: the place in the map from 0 to 1
    /// with v down, and the depth from 1 at the near plane to 0 at the far one.
    fn on_map(map: &SpotLightShadowProjection, p: Vec3) -> Vec3 {
        let clip = map.clip_from_view * map.world_from_view.inverse() * p.extend(1.0);
        assert!(clip.w > 0.0, "the map must look at {p}");
        Vec3::new(
            clip.x / clip.w * 0.5 + 0.5,
            clip.y / clip.w * -0.5 + 0.5,
            clip.z / clip.w,
        )
    }

    #[test]
    fn the_temple_lamps_aim_their_shadow_maps_at_the_floor() {
        let lamps = temple_lamps();
        for lamp in &lamps {
            assert!(
                lamp.dir.distance(Vec3::NEG_Y) < 1e-5,
                "a pitch of 90 degrees aims a lamp down, not {}",
                lamp.dir
            );
        }
        // A turn of -90 aims it up.
        let up = temple_lamp([1.0; 3], [-90.0, 0.0, 0.0], 1.0, 1.0);
        assert!(up.dir.distance(Vec3::Y) < 1e-5);
        // The half angles of the game's map, across and along.
        let degrees = |lamp: &SwtorLocalLightSource| {
            let tan = lamp.shadow_half_tangents().unwrap();
            [tan.x.atan().to_degrees(), tan.y.atan().to_degrees()]
        };
        for (lamp, wanted) in
            lamps
                .iter()
                .zip([[61.6, 65.0], [53.3, 71.3], [32.6, 63.8], [58.4, 60.4]])
        {
            let got = degrees(lamp);
            assert!(
                (got[0] - wanted[0]).abs() < 0.1 && (got[1] - wanted[1]).abs() < 0.1,
                "{got:?} is not {wanted:?}"
            );
        }
    }

    #[test]
    fn the_projection_basis_is_the_lamps_own_axes() {
        for turn in [
            Quat::IDENTITY,
            Quat::from_euler(EulerRot::YXZ, 0.7, -0.4, 1.9),
            crate::model::placement_rotation([90.0, -99.06, 0.0]),
        ] {
            let (dir, right, up) = SwtorLocalLightSource::projection_basis(turn);
            assert!(dir.distance(turn * Vec3::Z) < 1e-5);
            assert!(right.distance(turn * Vec3::X) < 1e-5);
            assert!(up.distance(turn * Vec3::Y) < 1e-5);
        }
    }

    #[test]
    fn a_lamps_map_edge_is_the_edge_of_its_rectangle() {
        let mut lamps = temple_lamps().to_vec();
        lamps.push(temple_lamp([3.0, 1.0, 2.0], [35.0, 70.0, 20.0], 1.0, 1.0));
        lamps.push(temple_lamp([1.0, 2.0, 2.0], [-90.0, 15.0, 40.0], 1.0, 0.71));
        let at = Vec3::new(-350.6, -58.6, -443.3);
        for lamp in &lamps {
            let map = lamp.shadow_projection(at, true);
            assert!(!map.orthographic && map.large);
            // The view only turns and moves. A mirrored one would draw the
            // wrong sides of the walls.
            assert!((map.world_from_view.determinant() - 1.0).abs() < 1e-4);
            let near = |p: Vec3, wanted: Vec2| {
                let got = on_map(&map, p);
                assert!(
                    got.truncate().distance(wanted) < 1e-3,
                    "{p} is at {got} and not at {wanted}"
                );
                got.z
            };
            near(at + lamp.dir, Vec2::splat(0.5));
            let tan = lamp.shadow_half_tangents().unwrap();
            // Seen along the lamp's direction with its up axis at the top, its
            // right axis points to the left.
            for (x, y) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                let corner =
                    at + (lamp.dir + lamp.proj_right * tan.x * x + lamp.proj_up * tan.y * y) * 4.0;
                near(corner, Vec2::new(0.5 - 0.5 * x, 0.5 - 0.5 * y));
            }
            let far = lamp.half_extents.max_element();
            let first = on_map(&map, at + lamp.dir * 0.1).z;
            let last = near(at + lamp.dir * far, Vec2::splat(0.5));
            assert!((first - 1.0).abs() < 1e-2, "the near plane is at {first}");
            assert!(last.abs() < 1e-3, "the far plane is at {last}");
        }
    }

    #[test]
    fn a_directional_lamps_map_is_its_box() {
        let mut lamp = temple_lamp([1.0, 2.0, 0.5], [90.0, 30.0, 0.0], 1.0, 1.0);
        lamp.light_type = SWTOR_LIGHT_TYPE_DIRECTIONAL;
        let at = Vec3::new(12.0, 5.0, -8.0);
        let map = lamp.shadow_projection(at, false);
        assert!(map.orthographic && !map.large);
        assert!((map.world_from_view.determinant() - 1.0).abs() < 1e-4);
        let (dir, right, up) = (lamp.dir, lamp.proj_right, lamp.proj_up);
        // The longest half extent is 20 m, so the map runs from 0.1 m to 40 m
        // from a point 20 m behind the lamp.
        for (along, depth) in [(-19.9, 1.0), (0.0, 20.0 / 39.9), (20.0, 0.0)] {
            let centre = on_map(&map, at + dir * along);
            assert!(centre.truncate().distance(Vec2::splat(0.5)) < 1e-4);
            assert!((centre.z - depth).abs() < 1e-4, "{} at {along}", centre.z);
            let corner = on_map(&map, at + dir * along + right * 10.0 + up * 20.0);
            assert!(corner.truncate().distance(Vec2::ZERO) < 1e-4, "{corner}");
        }
    }

    #[test]
    fn a_lamps_range_does_not_change_its_shadow_bias() {
        let at = Vec3::new(-350.6, -58.6, -443.3);
        let bias = |range: f32| {
            temple_lamp([1.69, 5.38, 1.7], [90.0, 0.0, 0.0], range, 0.82)
                .shadow_projection(at, true)
                .constant_bias
        };
        assert!((bias(0.6) / bias(1.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn the_constant_bias_matches_figures_worked_out_by_hand() {
        // How far in metres the bias moves a surface `d` metres from the lamp.
        let shift = |scale: [f32; 3], position: Vec3, d: f32| {
            let bias = lamp_shadow_constant_bias(Vec3::from(scale), position, 0.01, 0.0);
            bias * d * d / 0.1
        };
        let hall = Vec3::new(-38.3, -5.5, -44.0);
        let far = shift([3.25, 3.76, 1.64], hall, 26.0);
        assert!((far - 0.095).abs() < 0.002, "{far} is not 9.5 cm");
        let near = shift([1.69, 5.38, 1.7], hall, 8.5);
        assert!((near - 0.0103).abs() < 0.0003, "{near} is not 1 cm");

        let bias = |near: f32, modifier: f32| {
            lamp_shadow_constant_bias(Vec3::ONE, Vec3::ZERO, near, modifier)
        };
        // A lamp of size 1 at the origin has the plain figure.
        assert!((bias(0.01, 1.0) - 2.0 * 1.666_666_7e-6).abs() < 1e-10);
        assert_eq!(bias(0.01, 0.0), bias(0.01, 1.0));
        assert_eq!(bias(0.01, -2.0), bias(0.01, 1.0));
        assert!((bias(0.01, 3.0) / bias(0.01, 1.0) - 3.0).abs() < 1e-4);
        assert!((bias(0.05, 1.0) / bias(0.01, 1.0) - 5.0).abs() < 1e-3);
        assert!((bias(9.0, 1.0) / bias(0.01, 1.0) - 16.0).abs() < 1e-3);
        for (x, wanted) in [(2.0, 1.0), (3.0, 1.5), (4.0, 2.0), (44.0, 5.375)] {
            assert_eq!(rough_log2(x), wanted);
        }
    }

    #[test]
    fn the_shadow_blur_follows_the_resolution() {
        assert_eq!(lamp_shadow_kernel(2048, true), 1.0);
        assert_eq!(lamp_shadow_kernel(4096, true), 1.0);
        assert_eq!(lamp_shadow_kernel(1024, true), 0.75);
        assert_eq!(lamp_shadow_kernel(2048, false), 0.75);
    }

    #[test]
    fn a_lamp_with_a_flat_shadow_angle_has_no_map() {
        let mut lamp = temple_lamp([1.0; 3], [90.0, 0.0, 0.0], 0.6, 2.094);
        assert_eq!(lamp.shadow_angle, std::f32::consts::FRAC_PI_2);
        assert!(!lamp.can_have_shadow_map());
        // A directional lamp does not use the angle.
        lamp.light_type = SWTOR_LIGHT_TYPE_DIRECTIONAL;
        assert!(lamp.can_have_shadow_map());
        assert_eq!(lamp.shadow_cone_angle(1.2), 1.2);
        assert_eq!(lamp.shadow_half_tangents(), None);
        assert!(temple_lamps().iter().all(|l| l.can_have_shadow_map()));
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

    #[test]
    fn shadow_hint_texel_bytes_encodes_meta_and_hint() {
        let some_bytes = shadow_hint_texel_bytes([3.0, 257.0, 8.0], Some(5));
        let some_vals = [
            f32::from_le_bytes(some_bytes[0..4].try_into().unwrap()),
            f32::from_le_bytes(some_bytes[4..8].try_into().unwrap()),
            f32::from_le_bytes(some_bytes[8..12].try_into().unwrap()),
            f32::from_le_bytes(some_bytes[12..16].try_into().unwrap()),
        ];
        assert_eq!(some_vals, [3.0, 257.0, 8.0, 5.0]);

        let none_bytes = shadow_hint_texel_bytes([3.0, 257.0, 8.0], None);
        let none_hint = f32::from_le_bytes(none_bytes[12..16].try_into().unwrap());
        assert_eq!(none_hint, -1.0);
    }

    /// Whether the shader's volume test in `swtor_sample_local_light` lets
    /// `light` reach `p`.
    fn shader_lets_in(light: &GpuSwtorLocalLight, p: Vec3) -> bool {
        let from = p - light.pos_range.truncate();
        let half = light.extents_rear.truncate().max(Vec3::splat(0.1));
        let x = from.dot(light.proj_right_cos_inner.truncate());
        let y = from.dot(light.proj_up_tan_outer.truncate());
        let z = from.dot(light.dir_cos_outer.truncate());
        let reach = (light.extents_rear.truncate().length() * 2.0).max(light.pos_range.w);
        if from.length() > reach {
            return false;
        }
        let kind = light.meta.x & 7;
        if kind == SWTOR_LIGHT_TYPE_OMNI || kind == SWTOR_LIGHT_TYPE_DIRECTIONAL {
            let rear = half.z / light.extents_rear.w.max(0.01);
            return x.abs() <= half.x && y.abs() <= half.y && z <= half.z && z >= -rear;
        }
        if from.length() > light.pos_range.w || z <= 0.01 || z >= half.z {
            return false;
        }
        let uneven = (half.x - half.y).abs() > 0.01 || (half.x - half.z).abs() > 0.01;
        let tan = light.proj_up_tan_outer.w;
        let tan_x = if uneven { half.x / half.z } else { tan };
        let tan_y = if uneven { half.y / half.z } else { tan };
        let in_picture = x.abs() <= (z * tan_x).max(0.01) && y.abs() <= (z * tan_y).max(0.01);
        in_picture || (kind == SWTOR_LIGHT_TYPE_SPOT && z / from.length() > light.dir_cos_outer.w)
    }

    #[test]
    fn every_light_that_reaches_a_point_is_listed_in_its_cell() {
        // A fixed sequence, so a failure repeats.
        let mut seed = 7u32;
        let mut roll = |lo: f32, hi: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lo + (hi - lo) * ((seed >> 8) as f32 / (1u32 << 24) as f32)
        };
        let lights: Vec<GpuSwtorLocalLight> = (0..60)
            .map(|i| {
                let turn = Quat::from_euler(
                    EulerRot::YXZ,
                    roll(-3.1, 3.1),
                    roll(-1.5, 1.5),
                    roll(-3.1, 3.1),
                );
                let outer = roll(0.2, 1.5);
                let half = Vec3::new(roll(0.5, 14.0), roll(0.5, 14.0), roll(0.5, 14.0));
                GpuSwtorLocalLight {
                    pos_range: Vec3::new(roll(-60.0, 60.0), roll(-10.0, 25.0), roll(-60.0, 60.0))
                        .extend(roll(1.0, 20.0)),
                    color_intensity: Vec4::ONE,
                    dir_cos_outer: (turn * Vec3::NEG_Z).extend(outer.cos()),
                    proj_right_cos_inner: (turn * Vec3::X).extend(1.0),
                    proj_up_tan_outer: (turn * Vec3::NEG_Y).extend(outer.tan()),
                    extents_rear: half.extend(roll(0.5, 4.0)),
                    meta: UVec4::new(1 + i % 4, SWTOR_LIGHT_FLAG_DO_GRANNY, 4, u32::MAX),
                    ..default()
                }
            })
            .collect();
        let mut bytes = Vec::new();
        GpuSwtorLocalLights::write_into_bytes(&lights, 0, &mut bytes);
        let texel = |x: usize, y: usize| -> [f32; 4] {
            let at = (y * MAX_LOCAL_LIGHTS + x) * 16;
            std::array::from_fn(|k| {
                f32::from_le_bytes(bytes[at + k * 4..at + k * 4 + 4].try_into().unwrap())
            })
        };
        let (head, tall) = (texel(0, 9), texel(1, 9));
        let in_box = |i: usize, p: Vec3| {
            let [lo, hi] = [0, 1].map(|k| Vec4::from_array(texel(light_box_texel(i) + k, 0)));
            p.cmpge(lo.truncate()).all() && p.cmple(hi.truncate()).all()
        };
        let (mut reached, mut walked, mut points) = (0usize, 0usize, 0usize);
        for _ in 0..40_000 {
            let p = Vec3::new(roll(-70.0, 70.0), roll(-20.0, 35.0), roll(-70.0, 70.0));
            let cell = |v: f32, from: f32, inv: f32, n: usize| {
                let c = ((v - from) * inv).floor();
                (c >= 0.0 && c < n as f32).then_some(c as usize)
            };
            let listed: Vec<usize> = match (
                cell(p.x, head[1], head[3], LIGHT_GRID_XZ_DIM),
                cell(p.y, tall[0], tall[1], LIGHT_GRID_Y_DIM),
                cell(p.z, head[2], head[3], LIGHT_GRID_XZ_DIM),
            ) {
                (Some(cx), Some(cy), Some(cz)) => {
                    let id = (cy * LIGHT_GRID_XZ_DIM + cz) * LIGHT_GRID_XZ_DIM + cx;
                    let numbers: Vec<f32> = (0..LIGHT_GRID_ROWS)
                        .flat_map(|row| texel(id, LIGHT_GRID_FIRST_ROW + row))
                        .collect();
                    (0..numbers[0] as usize)
                        .map(|slot| (numbers[1 + slot / 2] as usize >> (11 * (slot % 2))) & 2047)
                        .collect()
                }
                _ => Vec::new(),
            };
            points += 1;
            walked += listed.len();
            for (i, light) in lights.iter().enumerate() {
                if shader_lets_in(light, p) {
                    reached += 1;
                    assert!(listed.contains(&i), "light {i} is missing at {p}");
                    assert!(in_box(i, p), "the box of light {i} leaves out {p}");
                }
            }
        }
        assert!(reached > 2_000, "the points must meet lights: {reached}");
        println!("{walked} listed, {reached} reaching, {points} points");
    }

    #[test]
    fn the_shader_finds_the_numbers_where_they_are_written() {
        let shader = include_str!("swtor_char_lighting.wgsl");
        for line in [
            format!("const LIGHT_COLUMNS: u32 = {MAX_LOCAL_LIGHTS}u;"),
            format!("const LIGHT_GRID: u32 = {LIGHT_GRID_FIRST_ROW}u * LIGHT_COLUMNS;"),
            format!("const LIGHT_BOXES: u32 = {LIGHT_BOX_FIRST_ROW}u * LIGHT_COLUMNS;"),
            format!("const LIGHTS_PER_CELL: u32 = {LIGHT_GRID_MAX_PER_CELL}u;"),
            format!("vec3<i32>({LIGHT_GRID_XZ_DIM}, {LIGHT_GRID_Y_DIM}, {LIGHT_GRID_XZ_DIM})"),
        ] {
            assert!(shader.contains(&line), "the shader needs `{line}`");
        }
    }

    #[test]
    fn spatial_grid_scratch_produces_identical_bytes_across_reuses() {
        let make_lights = |n: usize| -> Vec<GpuSwtorLocalLight> {
            (0..n)
                .map(|i| {
                    let f = i as f32;
                    GpuSwtorLocalLight {
                        pos_range: Vec4::new(f * 3.0 - 10.0, 1.0, (f * 5.0) % 20.0 - 10.0, 8.0),
                        color_intensity: Vec4::new(1.0, 0.8, 0.6, 1.0),
                        extents_rear: Vec4::new(4.0, 4.0, 4.0, 1.0),
                        meta: UVec4::new(
                            SWTOR_LIGHT_TYPE_OMNI,
                            SWTOR_LIGHT_FLAG_DO_CHARACTERS,
                            4,
                            u32::MAX,
                        ),
                        ..default()
                    }
                })
                .collect()
        };

        let mut scratch = SpatialGridScratch::default();
        let mut reuse_buf = Vec::new();
        let mut prev_count = 0usize;

        for count in [12usize, 0, 4, 12] {
            let lights = make_lights(count);
            GpuSwtorLocalLights::write_into_bytes_with_scratch(
                &lights,
                prev_count,
                &mut reuse_buf,
                &mut scratch,
            );
            let mut fresh_buf = vec![0u8; reuse_buf.len()];
            GpuSwtorLocalLights::write_into_bytes(&lights, 0, &mut fresh_buf);
            assert_eq!(reuse_buf, fresh_buf, "mismatch for light count {count}");
            prev_count = count;
        }
        assert!(scratch.cell_lists.capacity() >= LIGHT_GRID_CELLS * LIGHT_GRID_MAX_PER_CELL);
    }

    #[test]
    fn spatial_grid_caps_dense_cells_by_priority_without_overflow() {
        let mut lights = Vec::new();
        for i in 0..80 {
            let brightness = if i < 18 { 0.1 } else { 2.0 + (i as f32) * 0.05 };
            lights.push(GpuSwtorLocalLight {
                pos_range: Vec4::new(0.0, 0.0, 0.0, 6.0),
                color_intensity: Vec4::splat(brightness),
                extents_rear: Vec4::new(3.0, 3.0, 3.0, 1.0),
                meta: UVec4::new(
                    SWTOR_LIGHT_TYPE_OMNI,
                    SWTOR_LIGHT_FLAG_DO_CHARACTERS,
                    4,
                    u32::MAX,
                ),
                ..default()
            });
        }

        let mut bytes = Vec::new();
        GpuSwtorLocalLights::write_into_bytes(&lights, 0, &mut bytes);

        let read_vec4 = |x: usize, y: usize| -> Vec4 {
            let off = (y * MAX_LOCAL_LIGHTS + x) * 16;
            Vec4::new(
                f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()),
                f32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap()),
                f32::from_le_bytes(bytes[off + 8..off + 12].try_into().unwrap()),
                f32::from_le_bytes(bytes[off + 12..off + 16].try_into().unwrap()),
            )
        };

        for cell in 0..LIGHT_GRID_CELLS {
            let count_f = read_vec4(cell, LIGHT_GRID_FIRST_ROW).x;
            assert!(
                count_f <= LIGHT_GRID_MAX_PER_CELL as f32,
                "cell {cell} overflowed with {count_f}"
            );
        }

        let header = read_vec4(0, 9);
        let y_header = read_vec4(1, 9);
        let cx = ((0.0 - header.y) * header.w).floor() as usize;
        let cz = ((0.0 - header.z) * header.w).floor() as usize;
        let cy = ((0.0 - y_header.x) * y_header.y).floor() as usize;
        let center_cell = (cy * LIGHT_GRID_XZ_DIM + cz) * LIGHT_GRID_XZ_DIM + cx;
        let row0 = read_vec4(center_cell, LIGHT_GRID_FIRST_ROW);
        assert_eq!(row0.x as usize, LIGHT_GRID_MAX_PER_CELL);

        let mut kept = Vec::with_capacity(LIGHT_GRID_MAX_PER_CELL);
        for slot in 0..LIGHT_GRID_MAX_PER_CELL {
            let pair_f = if slot < 6 {
                [row0.y, row0.z, row0.w][slot >> 1]
            } else {
                let rem = slot - 6;
                let r = read_vec4(center_cell, LIGHT_GRID_FIRST_ROW + 1 + (rem >> 3));
                [r.x, r.y, r.z, r.w][(rem >> 1) & 3]
            };
            let packed = pair_f as u32;
            let idx = if (slot & 1) == 0 {
                packed & 2047
            } else {
                (packed >> 11) & 2047
            };
            kept.push(idx);
        }
        assert!(
            kept.iter().all(|&idx| idx >= 18),
            "dimmest lights should have been evicted: {kept:?}"
        );
    }

    #[test]
    fn spatial_grid_separates_vertical_floors_in_3d_cells_and_boxes() {
        let lights = vec![
            GpuSwtorLocalLight {
                pos_range: Vec4::new(0.0, 0.0, 0.0, 4.0),
                color_intensity: Vec4::ONE,
                extents_rear: Vec4::new(2.0, 2.0, 2.0, 1.0),
                meta: UVec4::new(
                    SWTOR_LIGHT_TYPE_OMNI,
                    SWTOR_LIGHT_FLAG_DO_CHARACTERS,
                    4,
                    u32::MAX,
                ),
                ..default()
            },
            GpuSwtorLocalLight {
                pos_range: Vec4::new(0.0, 40.0, 0.0, 4.0),
                color_intensity: Vec4::ONE,
                extents_rear: Vec4::new(2.0, 2.0, 2.0, 1.0),
                meta: UVec4::new(
                    SWTOR_LIGHT_TYPE_OMNI,
                    SWTOR_LIGHT_FLAG_DO_CHARACTERS,
                    4,
                    u32::MAX,
                ),
                ..default()
            },
        ];

        let mut bytes = Vec::new();
        GpuSwtorLocalLights::write_into_bytes(&lights, 0, &mut bytes);

        let read_vec4 = |x: usize, y: usize| -> Vec4 {
            let off = (y * MAX_LOCAL_LIGHTS + x) * 16;
            Vec4::new(
                f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()),
                f32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap()),
                f32::from_le_bytes(bytes[off + 8..off + 12].try_into().unwrap()),
                f32::from_le_bytes(bytes[off + 12..off + 16].try_into().unwrap()),
            )
        };

        let header = read_vec4(0, 9);
        let y_header = read_vec4(1, 9);
        let cx = ((0.0 - header.y) * header.w).floor() as usize;
        let cz = ((0.0 - header.z) * header.w).floor() as usize;
        let cy_low = ((0.0 - y_header.x) * y_header.y).floor() as usize;
        let cy_high = ((40.0 - y_header.x) * y_header.y).floor() as usize;
        assert_ne!(cy_low, cy_high);

        let cell_low = (cy_low * LIGHT_GRID_XZ_DIM + cz) * LIGHT_GRID_XZ_DIM + cx;
        let cell_high = (cy_high * LIGHT_GRID_XZ_DIM + cz) * LIGHT_GRID_XZ_DIM + cx;
        let row_low = read_vec4(cell_low, LIGHT_GRID_FIRST_ROW);
        let row_high = read_vec4(cell_high, LIGHT_GRID_FIRST_ROW);
        assert_eq!(row_low.x as usize, 1);
        assert_eq!(row_high.x as usize, 1);
        assert_eq!(row_low.y as u32 & 2047, 0);
        assert_eq!(row_high.y as u32 & 2047, 1);

        let top_of_low = read_vec4(light_box_texel(0) + 1, 0).y;
        let foot_of_high = read_vec4(light_box_texel(1), 0).y;
        assert!(
            0.0 < top_of_low && top_of_low < foot_of_high && foot_of_high < 40.0,
            "the boxes must not share a height: {top_of_low} and {foot_of_high}"
        );
    }
}
