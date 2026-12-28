//! SWTOR's own terrain painting for `.hms` tiles: each tile blends up to 12
//! of its area's terrain materials by the per-point weights stored in the
//! tile (`fmt_swtor::hms::Field`), each material tiled at its own
//! `UvScaling`.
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

#[path = "terrain_clipmap.rs"]
pub mod clipmap;

/// A `StandardMaterial` whose albedo comes from the tile's terrain layers.
pub type TerrainSplatMaterial = ExtendedMaterial<StandardMaterial, Bindless<TerrainSplatExt>>;

/// Up to 16 weight slots, in four groups of four (tiles carry 4, 8, 12 or
/// 16; Assault on Tython has three 16-slot tiles).
pub const MAX_SLOTS: usize = 16;

#[derive(ShaderType, Reflect, Debug, Clone, Copy, Default)]
pub struct TerrainSplatUniform {
    /// The array layer each slot draws, or -1 for an unused slot.
    pub layer: [IVec4; 4],
    /// Repeats per metre of ground, for each slot.
    pub scale: [Vec4; 4],
    /// Weight texture size in texels (x, y), then the slot count.
    pub weights_size: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, TerrainSplatUniform, binding_array(131))]
#[bindless(index_table(range(100..128), binding(130)))]
pub struct TerrainSplatExt {
    pub uniform: TerrainSplatUniform,
    /// The area's layer diffuse textures, one array layer each.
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
    /// Each layer's gloss map, in the same order as `layers`.
    #[texture(107, dimension = "2d_array")]
    #[sampler(108)]
    pub gloss_layers: Handle<Image>,
    /// Each layer's normal map (`RotationMap1`), in the same order as `layers`.
    #[texture(109, dimension = "2d_array")]
    #[sampler(110)]
    pub normal_layers: Handle<Image>,
    /// Toroidal GPU ClipMap diffuse rings (4 layers).
    #[texture(111, dimension = "2d_array")]
    #[sampler(112)]
    pub clip_diffuse: Handle<Image>,
    /// Toroidal GPU ClipMap normal rings (4 layers).
    #[texture(113, dimension = "2d_array")]
    #[sampler(114)]
    pub clip_normal: Handle<Image>,
    /// Toroidal GPU ClipMap gloss rings (4 layers).
    #[texture(115, dimension = "2d_array")]
    #[sampler(116)]
    pub clip_gloss: Handle<Image>,
    /// ClipMap camera center, enabled flag, and ring extents (`2 x 1` `Rgba32Float`).
    #[texture(117, filterable = false)]
    pub clip_params: Handle<Image>,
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
        app.add_plugins((
            MaterialPlugin::<TerrainSplatMaterial>::default(),
            clipmap::TerrainClipMapPlugin,
        ));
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
        let mut level = layer.clone();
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

/// A view that is always a 2D array, even with one layer (wgpu would
/// otherwise make a one-layer image a plain 2D view).
fn array_view() -> bevy::render::render_resource::TextureViewDescriptor<'static> {
    bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array),
        ..Default::default()
    }
}
