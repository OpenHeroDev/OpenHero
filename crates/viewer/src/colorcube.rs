//! Post-process 3D colour-grading LUT pass for SWTOR's per-room
//! `color_lookup_table` (`/art/colorcubes/...`) 32×32×32 volume textures.
//!
//! Runs right after Bevy's tonemapping pass on the linear HDR `ViewTarget`:
//! converts linear `[0..1]` into sRGB, samples the active room's LUT (and
//! optionally blends toward a target room's LUT during a transition), and
//! converts back to linear for swapchain output.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::extract_component::{
    ExtractComponent, ExtractComponentPlugin, UniformComponentPlugin,
};
use bevy::render::render_resource::{
    Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages,
};

/// Active 3D LUT handles attached to a `Camera3d`.
#[derive(Component, Clone, Debug, ExtractComponent)]
pub struct ColorCube {
    pub lut_a: Handle<Image>,
    pub lut_b: Handle<Image>,
}

/// Post-process colorblind compensation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum ColorblindMode {
    #[default]
    Off = 0,
    Protanopia = 1,
    Deuteranopia = 2,
    Tritanopia = 3,
}

/// Global colorblind post-process settings synced into [`ColorCubeParams`].
#[derive(Resource, Debug, Clone, Copy)]
pub struct ColorblindSettings {
    pub mode: ColorblindMode,
    pub strength: f32,
}

impl Default for ColorblindSettings {
    fn default() -> Self {
        Self {
            mode: ColorblindMode::Off,
            strength: 1.0,
        }
    }
}

/// Uniform parameters for blending, strength, and colorblind post-processing,
/// attached beside [`ColorCube`].
#[derive(Component, Clone, Copy, Debug, Default, ShaderType, ExtractComponent)]
pub struct ColorCubeParams {
    pub blend: f32,
    pub strength: f32,
    pub colorblind_mode: u32,
    pub colorblind_strength: f32,
}

impl ColorCubeParams {
    pub fn new(blend: f32, strength: f32) -> Self {
        Self {
            blend,
            strength,
            colorblind_mode: 0,
            colorblind_strength: 0.0,
        }
    }
}

/// Builds a Bevy 3D texture image from a cubic `size × size × size` RGBA8 LUT.
pub fn cube_image(size: u32, rgba: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: size,
        },
        TextureDimension::D3,
        rgba,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// A 2×2×2 identity 3D LUT used as a no-op fallback when a room names no
/// `color_lookup_table`.
pub fn identity_cube() -> Image {
    let mut rgba = Vec::with_capacity(2 * 2 * 2 * 4);
    for z in 0..2u8 {
        for y in 0..2u8 {
            for x in 0..2u8 {
                rgba.extend_from_slice(&[x * 255, y * 255, z * 255, 255]);
            }
        }
    }
    cube_image(2, rgba)
}

/// Render-schedule set containing the 3D colour-grading LUT pass so other
/// post-process passes (such as SWTOR bloom) can order cleanly before it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ColorCubePass;

/// Registers the post-tonemapping 3D LUT pass on the Bevy render app.
pub struct ColorCubePlugin;

impl Plugin for ColorCubePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ColorblindSettings>()
            .add_plugins((
                ExtractComponentPlugin::<ColorCube>::default(),
                ExtractComponentPlugin::<ColorCubeParams>::default(),
                UniformComponentPlugin::<ColorCubeParams>::default(),
            ))
            .add_systems(PostUpdate, sync_colorblind_params);
    }
}

pub(crate) fn no_grade() -> bool {
    static NO_GRADE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NO_GRADE.get_or_init(|| std::env::var_os("OPENHERO_NO_GRADE").is_some())
}

pub(crate) fn lut_trace() -> bool {
    static LUT_TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LUT_TRACE.get_or_init(|| std::env::var_os("OPENHERO_LUT_TRACE").is_some())
}

fn sync_colorblind_params(
    settings: Res<ColorblindSettings>,
    mut params: Query<&mut ColorCubeParams>,
) {
    // Checked every frame: a room change inserts fresh `ColorCubeParams`
    // (`ColorCubeParams::new`), which would otherwise drop the filter.
    let mode = settings.mode as u32;
    let strength = settings.strength.clamp(0.0, 1.0);
    for mut p in &mut params {
        if p.colorblind_mode != mode || p.colorblind_strength != strength {
            p.colorblind_mode = mode;
            p.colorblind_strength = strength;
        }
    }
}

