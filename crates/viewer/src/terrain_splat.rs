//! SWTOR's own terrain painting for `.hms` tiles: each tile blends up to 16
//! of its area's terrain materials by the per-point weights stored in the
//! tile (`fmt_swtor::hms::Field`), each material tiled at its own
//! `UvScaling`. The blend is multiplied by the tile's colour map.
//!
//! The area's layer textures share one `texture_2d_array` (built once, with
//! mipmaps); each tile has its own small weight texture array (one RGBA
//! layer per four weight slots) and a uniform naming which array layer each
//! slot draws and at what scale.

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::bindless::Bindless;

/// The slot's material derives from `TerrainAntiTile`, whose specular light
/// does not fade in shadow. `terrain_splat.wgsl` has the same number.
pub const SLOT_ANTI_TILE: i32 = 1 << 20;
/// The slot always draws its diffuse, gloss and normal map with the two
/// texture axes swapped and at 0.67 of the scale. `terrain_splat.wgsl` has
/// the same number.
pub const SLOT_SWAPPED: i32 = 1 << 21;
/// The most slices the texture arrays may have for a slot to name them all.
pub const MAX_SLICES: usize = 1023;

/// What one weight slot draws, as one number of [`TerrainSplatUniform::layer`].
/// Bits 0 to 9 hold the array layer. Bits 10 to 19 hold the diffuse array's
/// layer with the distant colour plus 1, or 0 for a material without one. The
/// flags [`SLOT_ANTI_TILE`] and [`SLOT_SWAPPED`] lie above them.
pub fn pack_slot(layer: usize, distant: Option<usize>, flags: i32) -> i32 {
    debug_assert!(layer < MAX_SLICES && distant.is_none_or(|d| d < MAX_SLICES));
    layer as i32 | (distant.map_or(0, |d| d as i32 + 1) << 10) | flags
}

/// A `StandardMaterial` whose albedo comes from the tile's terrain layers.
pub type TerrainSplatMaterial = ExtendedMaterial<StandardMaterial, Bindless<TerrainSplatExt>>;

/// Up to 16 weight slots, in four groups of four (tiles carry 4, 8, 12 or
/// 16; Assault on Tython has three 16-slot tiles).
pub const MAX_SLOTS: usize = 16;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default)]
pub struct TerrainSplatUniform {
    /// What each slot draws ([`pack_slot`]), or -1 for an unused slot.
    pub layer: [IVec4; 4],
    /// Repeats per metre of ground, for each slot.
    pub scale: [Vec4; 4],
    /// Weight texture size in texels (x, y), then the slot count, then the
    /// flags of the area's gloss and normal arrays.
    pub weights_size: Vec4,
    /// Colour map size in texels (x, y). The rest is unused.
    pub colour_size: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, TerrainSplatUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct TerrainSplatExt {
    pub uniform: TerrainSplatUniform,
    /// The area's layer diffuse textures in display space, one array layer
    /// each, then the distant colour textures of the anti-tiling materials.
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub layers: Handle<Image>,
    /// This tile's weights: array layer g holds slots 4g..4g+3 in RGBA.
    #[texture(103, dimension = "2d_array")]
    #[sampler(104)]
    pub weights: Handle<Image>,
    /// Shared SWTOR 2D lighting ramp texture.
    #[texture(105)]
    #[sampler(106)]
    pub ramp_texture: Handle<Image>,
    /// Each layer's gloss map, in the same order as `layers`: the specular
    /// colour in RGB and the exponent in alpha.
    #[texture(107, dimension = "2d_array")]
    #[sampler(108)]
    pub gloss_layers: Handle<Image>,
    /// Each layer's normal map (`RotationMap1`), in the same order as `layers`.
    #[texture(109, dimension = "2d_array")]
    #[sampler(110)]
    pub normal_layers: Handle<Image>,
    /// This tile's colour map, which multiplies the blended diffuse. It is
    /// read with the sampler of `weights`.
    #[texture(111)]
    pub colours: Handle<Image>,
    /// The room's lighting numbers, for the scrolling light mask.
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

impl From<&TerrainSplatExt> for TerrainSplatUniform {
    fn from(ext: &TerrainSplatExt) -> Self {
        ext.uniform
    }
}

impl MaterialExtension for TerrainSplatExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer/terrain_splat.wgsl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "embedded://viewer/terrain_splat.wgsl".into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://viewer/swtor_prepass.wgsl".into()
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// Registers the terrain splat shader and material.
pub struct TerrainSplatPlugin;

impl Plugin for TerrainSplatPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "terrain_splat.wgsl");
        app.add_plugins(MaterialPlugin::<TerrainSplatMaterial>::default());
    }
}

/// A minimal 1x1 zeroed 2D array image for tiles whose layers have no gloss map,
/// avoiding full-resolution 512x512 array allocations.
pub fn empty_layer_array(layer_count: u32, srgb: bool) -> Image {
    use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
    use bevy::render::render_resource::{
        Extent3d, TextureDataOrder, TextureDimension, TextureFormat,
    };
    let layers = layer_count.max(1);
    let mut image = Image::new(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: layers,
        },
        TextureDimension::D2,
        vec![0u8; layers as usize * 4],
        if srgb {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_view_descriptor = Some(array_view());
    image.data_order = TextureDataOrder::LayerMajor;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: crate::capped_anisotropy(16),
        ..default()
    });
    image
}

/// A GPU-compressed (`BC1`/`BC3`/`BC5`) 2D array image packed directly from
/// pre-sliced mip chains (`layers[i]` holds `mip_count` contiguous levels
/// starting at `side` x `side`).
pub fn compressed_layer_array(
    side: u32,
    mip_count: u32,
    format: bevy::render::render_resource::TextureFormat,
    layers: &[Vec<u8>],
) -> Image {
    use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
    use bevy::render::render_resource::{Extent3d, TextureDataOrder, TextureDimension};
    let total: usize = layers.iter().map(Vec::len).sum();
    let mut data = Vec::with_capacity(total);
    for layer in layers {
        data.extend_from_slice(layer);
    }
    let mut image = crate::mips::image(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: layers.len().max(1) as u32,
        },
        TextureDimension::D2,
        data,
        format,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
        mip_count.max(1),
    );
    image.texture_view_descriptor = Some(array_view());
    image.data_order = TextureDataOrder::LayerMajor;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: crate::capped_anisotropy(16),
        ..default()
    });
    image
}

/// A `Bc5RgUnorm` 2D array image built from unpacked tangent-space RGBA8 normal
/// maps (`side` x `side` each) using renormalized normal mipmaps
/// (`crate::mips::chain_normal`) and the O(1) LUT BC5 encoder.
pub fn bc5_normal_layer_array(side: u32, layers: &[Vec<u8>]) -> Image {
    use bevy::render::render_resource::TextureFormat;
    let mut levels = 1u32;
    let mut encoded = Vec::with_capacity(layers.len());
    for layer in layers {
        let (chain, lvls) = crate::mips::chain_normal(side, side, layer);
        levels = lvls;
        encoded.push(crate::materials::encode_rgba_mips_to_bc5(
            side, side, lvls, &chain,
        ));
    }
    compressed_layer_array(side, levels, TextureFormat::Bc5RgUnorm, &encoded)
}

#[inline]
fn pack_rgb565(r: u8, g: u8, b: u8) -> u16 {
    let r5 = (u16::from(r) >> 3) & 0x1F;
    let g6 = (u16::from(g) >> 2) & 0x3F;
    let b5 = (u16::from(b) >> 3) & 0x1F;
    (r5 << 11) | (g6 << 5) | b5
}

#[inline]
fn unpack_rgb565(c: u16) -> [i32; 3] {
    let r5 = ((c >> 11) & 0x1F) as i32;
    let g6 = ((c >> 5) & 0x3F) as i32;
    let b5 = (c & 0x1F) as i32;
    [
        (r5 << 3) | (r5 >> 2),
        (g6 << 2) | (g6 >> 4),
        (b5 << 3) | (b5 >> 2),
    ]
}

/// Encodes one 4x4 RGBA8 block into a 16-byte BC3 (DXT5) block.
fn encode_bc3_block(rgba: &[[u8; 4]; 16]) -> [u8; 16] {
    let mut alphas = [0u8; 16];
    let mut min_rgb = [255u8; 3];
    let mut max_rgb = [0u8; 3];
    for (i, px) in rgba.iter().enumerate() {
        alphas[i] = px[3];
        for c in 0..3 {
            min_rgb[c] = min_rgb[c].min(px[c]);
            max_rgb[c] = max_rgb[c].max(px[c]);
        }
    }

    let alpha_block = crate::materials::encode_bc4_block(&alphas);
    let mut c0 = pack_rgb565(max_rgb[0], max_rgb[1], max_rgb[2]);
    let mut c1 = pack_rgb565(min_rgb[0], min_rgb[1], min_rgb[2]);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }

    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&alpha_block);
    out[8..10].copy_from_slice(&c0.to_le_bytes());
    out[10..12].copy_from_slice(&c1.to_le_bytes());
    if c0 == c1 {
        return out;
    }

    let p0 = unpack_rgb565(c0);
    let p1 = unpack_rgb565(c1);
    let palette = [
        p0,
        p1,
        [
            (2 * p0[0] + p1[0]) / 3,
            (2 * p0[1] + p1[1]) / 3,
            (2 * p0[2] + p1[2]) / 3,
        ],
        [
            (p0[0] + 2 * p1[0]) / 3,
            (p0[1] + 2 * p1[1]) / 3,
            (p0[2] + 2 * p1[2]) / 3,
        ],
    ];

    let mut indices = 0u32;
    for (i, px) in rgba.iter().enumerate() {
        let mut best_idx = 0u32;
        let mut best_err = i32::MAX;
        for (idx, pal) in palette.iter().enumerate() {
            let dr = i32::from(px[0]) - pal[0];
            let dg = i32::from(px[1]) - pal[1];
            let db = i32::from(px[2]) - pal[2];
            let err = dr * dr + dg * dg + db * db;
            if err < best_err {
                best_err = err;
                best_idx = idx as u32;
            }
        }
        indices |= best_idx << (i * 2);
    }
    out[12..16].copy_from_slice(&indices.to_le_bytes());
    out
}

fn encode_rgba_mips_to_bc3(side: u32, levels: u32, rgba_mips: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    let mut w = side.max(1) as usize;
    let mut h = side.max(1) as usize;
    for _ in 0..levels.max(1) {
        let level_bytes = w * h * 4;
        let level = &rgba_mips[offset..offset + level_bytes];
        let bw = w.div_ceil(4);
        let bh = h.div_ceil(4);
        out.reserve(bw * bh * 16);
        for by in 0..bh {
            for bx in 0..bw {
                let mut block = [[0u8; 4]; 16];
                for py in 0..4 {
                    let sy = (by * 4 + py).min(h - 1);
                    for px in 0..4 {
                        let sx = (bx * 4 + px).min(w - 1);
                        let i = (sy * w + sx) * 4;
                        block[py * 4 + px].copy_from_slice(&level[i..i + 4]);
                    }
                }
                out.extend_from_slice(&encode_bc3_block(&block));
            }
        }
        offset += level_bytes;
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    out
}

fn build_rgba_mip_chain(side: u32, layer: &[u8]) -> (Vec<u8>, u32) {
    let levels = 32 - side.leading_zeros();
    let per_layer_bytes = (side as usize * side as usize * 4) * 4 / 3 + 64;
    let mut data = Vec::with_capacity(per_layer_bytes);
    let mut level = layer.to_vec();
    let mut s = side as usize;
    data.extend_from_slice(&level);
    for _ in 1..levels {
        let half = (s / 2).max(1);
        let mut next = vec![0u8; half * half * 4];
        for y in 0..half {
            for x in 0..half {
                for c in 0..4 {
                    let px = |xx: usize, yy: usize| {
                        u32::from(level[((yy.min(s - 1)) * s + xx.min(s - 1)) * 4 + c])
                    };
                    let sum = px(2 * x, 2 * y)
                        + px(2 * x + 1, 2 * y)
                        + px(2 * x, 2 * y + 1)
                        + px(2 * x + 1, 2 * y + 1);
                    next[(y * half + x) * 4 + c] = (sum / 4) as u8;
                }
            }
        }
        data.extend_from_slice(&next);
        level = next;
        s = half;
    }
    (data, levels)
}

/// A `Bc3RgbaUnormSrgb` (when `srgb` is true) or linear `Bc3RgbaUnorm` (when
/// `srgb` is false) 2D array image built from `side` x `side` RGBA8 layers
/// with a full box-filtered mip chain.
pub fn bc3_layer_array(side: u32, layers: &[Vec<u8>], srgb: bool) -> Image {
    use bevy::render::render_resource::TextureFormat;
    let mut levels = 1u32;
    let mut encoded = Vec::with_capacity(layers.len());
    for layer in layers {
        let (chain, lvls) = build_rgba_mip_chain(side, layer);
        levels = lvls;
        encoded.push(encode_rgba_mips_to_bc3(side, lvls, &chain));
    }
    let format = if srgb {
        TextureFormat::Bc3RgbaUnormSrgb
    } else {
        TextureFormat::Bc3RgbaUnorm
    };
    compressed_layer_array(side, levels, format, &encoded)
}

/// An RGBA8 2D array image with a full mip chain, built on the CPU (box
/// filter) so tiled ground does not shimmer at a distance. `layers` are
/// `side` x `side` RGBA8 each.
pub fn layer_array(side: u32, layers: &[Vec<u8>], srgb: bool) -> Image {
    use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
    use bevy::render::render_resource::{
        Extent3d, TextureDataOrder, TextureDimension, TextureFormat,
    };
    let levels = 32 - side.leading_zeros();
    let per_layer_bytes = (side as usize * side as usize * 4) * 4 / 3 + 64;
    let mut data = Vec::with_capacity(layers.len() * per_layer_bytes);
    for layer in layers {
        let (chain, _) = build_rgba_mip_chain(side, layer);
        data.extend_from_slice(&chain);
    }
    let mut image = crate::mips::image(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: layers.len().max(1) as u32,
        },
        TextureDimension::D2,
        data,
        if srgb {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
        levels,
    );
    image.texture_view_descriptor = Some(array_view());
    image.data_order = TextureDataOrder::LayerMajor;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: crate::capped_anisotropy(16),
        ..default()
    });
    image
}

/// A tile's weights as an RGBA8 array: `slots` weights per point
/// (`fmt_swtor::hms::Field::weights`), packed four to a layer, clamped and
/// linearly filtered between points.
pub fn weight_array(width: u32, height: u32, slots: usize, weights: &[u8]) -> Image {
    use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let groups = slots.div_ceil(4).max(1);
    let points = (width * height) as usize;
    let mut data = vec![0u8; groups * points * 4];
    for p in 0..points {
        for k in 0..slots {
            let w = weights.get(p * slots + k).copied().unwrap_or(0);
            data[((k / 4) * points + p) * 4 + k % 4] = w;
        }
    }
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: groups as u32,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_view_descriptor = Some(array_view());
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// A tile's colour map (`fmt_swtor::hms::Field::colours`, one RGB triple per
/// grid point) as an RGBA8 image. The game multiplies display colours by
/// these bytes as they are, so the format does not decode them.
pub fn colour_map(width: u32, height: u32, rgb: &[u8]) -> Image {
    use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let points = width as usize * height as usize;
    let mut data = vec![255u8; points * 4];
    for (texel, colour) in data.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
        texel[..3].copy_from_slice(colour);
    }
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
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

/// The colour map of a tile that has none: one white texel.
pub fn white_colour_map() -> Image {
    colour_map(1, 1, &[255; 3])
}

/// A view that is always a 2D array, even with one layer (wgpu would
/// otherwise make a one-layer image a plain 2D view).
fn array_view() -> bevy::render::render_resource::TextureViewDescriptor<'static> {
    bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::TextureFormat;

    #[test]
    fn bc3_layer_array_encodes_srgb_diffuse_and_linear_gloss() {
        let layer_a = [200u8, 120, 60, 255].repeat(8 * 8);
        let layer_b = [40u8, 80, 160, 128].repeat(8 * 8);
        let layers = vec![layer_a, layer_b];

        let diffuse = bc3_layer_array(8, &layers, true);
        assert_eq!(
            diffuse.texture_descriptor.format,
            TextureFormat::Bc3RgbaUnormSrgb
        );
        assert_eq!(diffuse.texture_descriptor.mip_level_count, 4);
        assert_eq!(diffuse.texture_descriptor.size.depth_or_array_layers, 2);
        assert_eq!(diffuse.asset_usage, RenderAssetUsages::RENDER_WORLD);
        // 8x8 (4 blocks) + 4x4 (1 block) + 2x2 (1 block) + 1x1 (1 block) = 7 blocks * 16 bytes * 2 layers.
        assert_eq!(diffuse.data.as_ref().unwrap().len(), 7 * 16 * 2);

        let gloss = bc3_layer_array(8, &layers, false);
        assert_eq!(gloss.texture_descriptor.format, TextureFormat::Bc3RgbaUnorm);
        assert_eq!(gloss.texture_descriptor.mip_level_count, 4);
        assert_eq!(gloss.asset_usage, RenderAssetUsages::RENDER_WORLD);
    }

    #[test]
    fn a_slot_packs_its_layer_distant_colour_and_flags() {
        assert_eq!(pack_slot(5, None, 0), 5);
        let packed = pack_slot(7, Some(0), SLOT_ANTI_TILE | SLOT_SWAPPED);
        assert_eq!(packed & 0x3ff, 7);
        assert_eq!(((packed >> 10) & 0x3ff) - 1, 0);
        assert_ne!(packed & SLOT_ANTI_TILE, 0);
        assert_ne!(packed & SLOT_SWAPPED, 0);
        // The largest slice reaches neither the flags nor the sign.
        let largest = pack_slot(MAX_SLICES - 1, Some(MAX_SLICES - 1), 0);
        assert!(largest >= 0);
        assert_eq!(largest & (SLOT_ANTI_TILE | SLOT_SWAPPED), 0);
        assert_eq!(((largest >> 10) & 0x3ff) as usize - 1, MAX_SLICES - 1);
    }

    #[test]
    fn the_shader_reads_the_slot_flags_the_uniform_writes() {
        let shader = include_str!("terrain_splat.wgsl");
        for (name, flag) in [
            ("TERRAIN_SLOT_ANTI_TILE", SLOT_ANTI_TILE),
            ("TERRAIN_SLOT_SWAPPED", SLOT_SWAPPED),
        ] {
            assert!(
                shader.contains(&format!("const {name}: i32 = {flag:#x};")),
                "{name}"
            );
        }
    }

    #[test]
    fn a_colour_map_keeps_its_bytes_and_is_not_srgb() {
        let map = colour_map(2, 1, &[10, 20, 30, 40, 50, 60]);
        assert_eq!(map.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(map.texture_descriptor.mip_level_count, 1);
        assert_eq!(
            map.data.as_deref(),
            Some(&[10u8, 20, 30, 255, 40, 50, 60, 255][..])
        );
        assert_eq!(white_colour_map().data.as_deref(), Some(&[255u8; 4][..]));
    }

    #[test]
    fn bc3_block_preserves_solid_color_and_alpha() {
        let block = [[200u8, 100, 50, 180]; 16];
        let encoded = encode_bc3_block(&block);
        let expected_rgb = pack_rgb565(200, 100, 50);
        let c0 = u16::from_le_bytes([encoded[8], encoded[9]]);
        let c1 = u16::from_le_bytes([encoded[10], encoded[11]]);
        assert_eq!(c0, expected_rgb);
        assert_eq!(c1, expected_rgb);
        assert_eq!(encoded[0], 180);
    }
}
