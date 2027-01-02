//! Materials from the player's install, ready to draw: the maps
//! `swtor_world::materials` resolves become Bevy handles. Nothing from the
//! game is stored or written.
//!
//! The resolution — which maps a `.mat` names, what they are decoded at, the
//! opacity in the rotation map, the gloss as roughness, the packed normal
//! unpacked, the run's texel budget — is the shared crate's, so `tor
//! materials` prices exactly what this loads. This module only turns the
//! pixels into images and the look into a [`StandardMaterial`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::material::AlphaMode;
use bevy::pbr::StandardMaterial;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use fmt_swtor::dds::Decoded;
use tor_vfs::Install;

/// The caps and the budget are the shared crate's, so the report and the
/// run cannot drift apart.
pub use swtor_world::appearance::FaceLayers;
pub use swtor_world::materials::{
    Dye, HEAD_MAX_SIDE, PROP_MAX_SIDE, SKY_MAX_SIDE, TEXEL_BUDGET, surface,
};
use swtor_world::sampler::{Address, Filter, Mip, SamplerSpec};

/// How far a decal's depth is moved toward the eye, in steps of the depth
/// buffer, so that it wins against the surface it lies on.
///
/// The buffer holds 32-bit floats and is larger near the eye, so one step is
/// between 2^-24 and 2^-23 of the distance. These 6,000 steps are 3.6 to 7 mm
/// at 10 metres and 3.6 to 7 cm at 100 metres. The game adds a constant 5e-6
/// of its own depth range and a tenth of the slope. Its constant grows with
/// the square of the distance, and with a near plane of 0.1 metres it is 5 mm
/// at 10 metres. That near plane is an assumption. A `StandardMaterial` has
/// no slope term, so the constant alone has to do here.
///
/// No other material uses this number, because [`DecalPlugin`] knows decals
/// by it.
pub const DECAL_DEPTH_BIAS: f32 = 6000.0;

/// Keeps the depth bias of decals out of the draw order.
///
/// Bevy adds a material's depth bias to the distance it sorts see-through
/// surfaces by. A decal would then be drawn as if it stood 6 kilometres
/// nearer, over every other see-through surface.
pub struct DecalPlugin;

impl Plugin for DecalPlugin {
    fn build(&self, app: &mut App) {
        use bevy::core_pipeline::core_3d::Transparent3d;
        use bevy::render::{Render, RenderApp, RenderSystems, render_phase::sort_phase_system};
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app.add_systems(
            Render,
            sort_decals_by_distance
                .in_set(RenderSystems::PhaseSort)
                .before(sort_phase_system::<Transparent3d>),
        );
    }
}

fn sort_decals_by_distance(
    phases: Option<
        ResMut<
            bevy::render::render_phase::ViewSortedRenderPhases<
                bevy::core_pipeline::core_3d::Transparent3d,
            >,
        >,
    >,
) {
    let Some(mut phases) = phases else {
        return;
    };
    for phase in phases.values_mut() {
        for item in phase.items.values_mut() {
            drop_decal_bias(&mut item.sorting_info);
        }
    }
}

fn drop_decal_bias(info: &mut bevy::core_pipeline::core_3d::TransparentSortingInfo3d) {
    if let bevy::core_pipeline::core_3d::TransparentSortingInfo3d::Sorted { depth_bias, .. } = info
        && *depth_bias == DECAL_DEPTH_BIAS
    {
        *depth_bias = 0.0;
    }
}

/// Character shader parameters recorded per `StandardMaterial` so the
/// viewer's material plugins can upgrade `SkinB`, `HairC`, `Eye`, and
/// `Garment` meshes.
#[derive(Debug, Clone)]
pub enum CharacterShader {
    Skin {
        flush_tone: Vec3,
        flesh_brightness: f32,
        age_map: Option<Handle<Image>>,
        wrinkle_map: Option<Handle<Image>>,
        wrinkle_mask: Option<Handle<Image>>,
        gloss_map: Option<Handle<Image>>,
        palette_mask: Option<Handle<Image>>,
        wrinkle_intensity: f32,
        wrinkle_mult1: [f32; 4],
        wrinkle_mult2: [f32; 4],
        uses_fur: bool,
    },
    Hair {
        rim_width: f32,
        rim_strength: f32,
        direction_map: Option<Handle<Image>>,
        gloss_map: Option<Handle<Image>>,
        palette_mask: Option<Handle<Image>>,
        uses_fur: bool,
        reflection_params: Vec4,
    },
    Eye {
        gloss_map: Option<Handle<Image>>,
        rotation_map: Option<Handle<Image>>,
        palette_mask: Option<Handle<Image>>,
        reflection_params: Vec4,
    },
    Garment {
        gloss_map: Option<Handle<Image>>,
        palette_mask: Option<Handle<Image>>,
        uses_fur: bool,
        reflection_params: Vec4,
    },
    GarmentScrolling {
        gloss_map: Option<Handle<Image>>,
        animated_tex: Option<Handle<Image>>,
        scroll_speed: Vec2,
        uses_fur: bool,
        reflection_params: Vec4,
    },
    Creature {
        flush_tone: Vec3,
        flesh_brightness: f32,
        gloss_map: Option<Handle<Image>>,
        palette_mask: Option<Handle<Image>>,
        direction_map: Option<Handle<Image>>,
        uses_fur: bool,
    },
    UberHueable {
        hue1: Vec4,
        hue2: Vec4,
        gloss_map: Option<Handle<Image>>,
        palette_mask: Option<Handle<Image>>,
        uses_fur: bool,
    },
    AtlasChar {
        mode: crate::atlas_char::AtlasCharMode,
        flush_tone: Vec3,
        flesh_brightness: f32,
        skin_detail_smoothing: f32,
        alpha_ref: f32,
        uses_fur: bool,
        rotation_map: Option<Handle<Image>>,
        gloss_map: Option<Handle<Image>>,
        direction_map: Option<Handle<Image>>,
        palette_mask: Option<Handle<Image>>,
        wrinkle_map: Option<Handle<Image>>,
        wrinkle_mask: Option<Handle<Image>>,
        wrinkle_intensity: f32,
        wrinkle_mult1: [f32; 4],
        wrinkle_mult2: [f32; 4],
        animated_tex: Option<Handle<Image>>,
        scroll_speed: Vec2,
        reflection_params: Vec4,
    },
}

/// Optional GPU `HuePixel` palette parameters produced alongside a [`CharacterShader`].
#[derive(Clone)]
pub enum CharacterPalette {
    Garment(crate::garment::GarmentPalette),
    GarmentScrolling(crate::garment_scrolling::GarmentScrollingPalette),
    Hair(crate::hair::HairPalette),
    Skin(crate::skin::SkinPalette),
}

fn surface_palette_hsbc(p: &fmt_swtor::mat::SurfacePalette) -> Vec4 {
    // A palette with no numbers reads as the neutral set, as it does in
    // `swtor_world::palette`.
    let (hue, saturation, brightness, contrast) = swtor_world::palette::neutral(p);
    Vec4::new(hue, saturation, brightness, contrast)
}

/// The `palette_flags` a character shader is given: bit 0 recolours the
/// diffuse and `gloss_bits` recolour the gloss. With GPU palettes the library
/// leaves both maps raw, whether they are compressed or decoded, so each one
/// is recoloured unless the CPU has already painted it.
fn gpu_palette_flags(
    resolved: &swtor_world::materials::Resolved,
    diffuse_painted: bool,
    gloss_painted: bool,
    gloss_bits: u32,
) -> u32 {
    if resolved.gpu_palettes.is_none() {
        return 0;
    }
    let mut flags = 0;
    if !diffuse_painted && (resolved.diffuse_gpu.is_some() || resolved.diffuse.is_some()) {
        flags |= 1;
    }
    if !gloss_painted && (resolved.gloss_gpu.is_some() || resolved.gloss.is_some()) {
        flags |= gloss_bits;
    }
    flags
}

/// Whether a material resolved for the GPU must be resolved again for the CPU
/// before it is worn in `dress`. Three cases need decoded pixels: face layers
/// that no worker has painted (`has_painted_base` is false), a skin colour
/// that comes without palette numbers, and a material of another shader worn
/// as skin, which keeps its own palette rather than the skin's.
fn needs_cpu_skin(
    resolved: &swtor_world::materials::Resolved,
    dress: &Dress<'_>,
    has_painted_base: bool,
) -> bool {
    use swtor_world::materials::ShaderKind;
    if !resolved.has_gpu_maps()
        || !resolved.takes_skin
        || (dress.skin.is_none() && dress.skin_palette.is_none())
    {
        return false;
    }
    let has_palette = resolved.gpu_palettes.is_some();
    let paints_face = !has_painted_base && dress.face.is_some_and(|face| !face.is_empty());
    match resolved.shader {
        ShaderKind::Skin => {
            paints_face || (!has_painted_base && has_palette && dress.skin_palette.is_none())
        }
        ShaderKind::Hair | ShaderKind::Eye => false,
        _ => !dress.skin_by_shader && (paints_face || has_palette),
    }
}

fn surface_palette_spec(p: &fmt_swtor::mat::SurfacePalette) -> Vec4 {
    Vec4::new(p.specular[0], p.specular[1], p.specular[2], 0.0)
}

fn surface_palette_metal_spec(p: &fmt_swtor::mat::SurfacePalette) -> Vec4 {
    Vec4::new(
        p.metallic_specular[0],
        p.metallic_specular[1],
        p.metallic_specular[2],
        0.0,
    )
}

/// Packs the four `#envmap` material scalars into a clamped `[0, 1]` `Vec4`,
/// or `Vec4::ZERO` when `UsesReflection` is false.
fn reflection_params(resolved: &swtor_world::materials::Resolved) -> Vec4 {
    if resolved.uses_reflection {
        Vec4::new(
            resolved.reflection_intensity.clamp(0.0, 1.0),
            resolved.reflection_blur.clamp(0.0, 1.0),
            resolved.reflection_contrast.clamp(0.0, 1.0),
            resolved.reflection_spec.clamp(0.0, 1.0),
        )
    } else {
        Vec4::ZERO
    }
}

/// The reflection numbers of a world material: intensity, blur, contrast and
/// how much the gloss colour tints it, or `Vec4::ZERO` when the `.mat` turns
/// reflections off. The game does not cap a world material's intensity at 1.
fn world_reflection(resolved: &swtor_world::materials::Resolved) -> Vec4 {
    if !resolved.uses_reflection {
        return Vec4::ZERO;
    }
    Vec4::new(
        resolved.reflection_intensity.max(0.0),
        resolved.reflection_blur.clamp(0.0, 1.0),
        resolved.reflection_contrast.clamp(0.0, 1.0),
        resolved.reflection_spec.clamp(0.0, 1.0),
    )
}

/// Disables backface culling whenever a material is double-sided or uses
/// alpha/additive transparency (`Blend` or `Add`) so hair, cloth, and FX
/// planes are not culled by Bevy's default `Some(Face::Back)`.
pub fn sync_double_sided_cull_mode(mat: &mut StandardMaterial) {
    if mat.double_sided || matches!(mat.alpha_mode, AlphaMode::Blend | AlphaMode::Add) {
        mat.cull_mode = None;
    }
}

/// A copy of a layered effect's material, drawn in the colour its placement
/// gives it. `None` when `base` is not an `AnimatedUV`, `AnimatedVFX` or
/// `AnimatedFlipbook` effect, which are the effects that take such a colour.
fn tinted_effect(
    base: &Handle<StandardMaterial>,
    tint: [f32; 4],
    materials: &mut Assets<StandardMaterial>,
) -> Option<Handle<StandardMaterial>> {
    let tint = Vec4::from_array(tint);
    let own = materials.get(base.id())?.clone();
    if let Some(mut layered) = crate::animated_uv::layered(base.id()) {
        let handle = materials.add(own);
        layered.ext.uniform.flat = tint;
        crate::animated_uv::register(handle.id(), layered);
        return Some(handle);
    }
    if let Some(mut layered) = crate::animated_vfx::layered(base.id()) {
        let handle = materials.add(own);
        layered.ext.uniform.flat_colour = tint;
        crate::animated_vfx::register(handle.id(), layered);
        return Some(handle);
    }
    let mut layered = crate::animated_flipbook::layered(base.id())?;
    let handle = materials.add(own);
    layered.ext.uniform.flat_colour = tint;
    crate::animated_flipbook::register(handle.id(), layered);
    Some(handle)
}

/// The numbers `flat.wgsl` draws an unlit picture with, for a material that
/// has no moving parts and no shader of its own: a see-through `NoShadeTex`,
/// `DiffuseFlat` or `DiffuseFlatHueable`.
///
/// Bevy's own shader would write an alpha of 1 for a solid one, and the
/// frame's alpha is each pixel's bloom amount. The game writes 0 there, so the
/// picture does not bloom. Additive and multiplying pictures stay with Bevy's
/// shader, because this one would add or multiply another colour.
fn plain_picture_numbers(resolved: &swtor_world::materials::Resolved) -> Option<[Vec4; 6]> {
    use swtor_world::materials::{Alpha, ShaderKind};
    let cut = match resolved.alpha {
        Alpha::Opaque | Alpha::Blend => 0.0,
        Alpha::Mask(cut) => cut,
        Alpha::Add | Alpha::Multiply => return None,
    };
    let plain = resolved.unlit
        && resolved.shader == ShaderKind::Other
        && !resolved.skydome
        && !resolved.fogged
        && resolved.hdr_gain <= 1.01
        && resolved.layers.is_none()
        && resolved.vfx_layers.is_none()
        && resolved.anim_flipbook.is_none()
        && resolved.uv_scroll.is_none()
        && resolved.uv_rotation.is_none();
    plain.then(|| {
        let mut numbers = [Vec4::ZERO; 6];
        numbers[0] = Vec4::from_array(resolved.tint);
        numbers[1] = Vec4::new(cut, 1.0, 0.0, resolved.world.alpha_max);
        numbers
    })
}

/// Returns the `StandardMaterial::emissive` multiplier for a material.
/// The game adds the glow at its authored strength, so world and character
/// shaders both add it in gamma space at a scale of 1. A world glow reaches the
/// bloom pass through the bloom mask in the frame's alpha.
pub fn material_emissive_color() -> LinearRgba {
    LinearRgba::WHITE
}

/// Returns the `.mat` `FlushTone` directly in gamma space, matching `SkinB`.
fn skin_flush_tint(params: &swtor_world::materials::CharacterParams) -> Vec3 {
    Vec3::from_array(params.flush_tone)
}

/// 1x and 2x diffuse image handles for a character material so conversations
/// can swap to 2x upscaled diffuse textures and restore 1x when the
/// conversation ends. Normal maps are never xBRZ-upscaled.
#[derive(Clone)]
pub struct UpscalePair {
    pub base_1x: Option<Handle<Image>>,
    pub base_2x: Option<Handle<Image>>,
}

/// Animation parameters for an `AnimatedUV` material ticked each frame.
#[derive(Debug, Clone)]
pub struct AnimatedMaterial {
    pub handle: Handle<StandardMaterial>,
    pub scroll: Vec2,
    pub rotation_speed: f32,
    pub pivot: Vec2,
    pub scale: Vec2,
}

/// A prop material's maps decoded into a library of their own, for a
/// [`Library`] to absorb: the slow half of [`Library::named`], with no Bevy
/// assets, so it runs on a worker and the frame only makes the handles.
pub fn decode_named_maps(install: &Install, name: &str) -> swtor_world::materials::Library {
    let mut library = swtor_world::materials::Library::with_budget(TEXEL_BUDGET);
    library.set_prefer_gpu_textures(true);
    let (name, _) = swtor_world::areas::split_tint(name);
    if let Some(path) = fmt_swtor::mat::install_path(name) {
        library.capped_maps_dyed(
            install,
            &path,
            PROP_MAX_SIDE,
            swtor_world::materials::Maps::All,
            None,
        );
    }
    library
}

/// Returns the stable content key used to deduplicate CPU-decoded maps in
/// [`Library`] and [`DecodedPropMaterial`].
pub fn decoded_map_key(map: &Arc<Decoded>) -> usize {
    decoded_key(map)
}

/// Returns the stable content key used to deduplicate GPU-compressed maps in
/// [`Library`] and [`DecodedPropMaterial`].
pub fn gpu_tex_key(tex: &Arc<fmt_swtor::dds::GpuTexture>) -> usize {
    gpu_texture_key(tex)
}

/// A prop material's decoded maps paired with worker-prebuilt Bevy [`Image`]
/// mip chains, ready for [`Library::absorb_with_images`] on the main thread.
pub struct DecodedPropMaterial {
    pub library: swtor_world::materials::Library,
    pub images: Vec<((usize, bool), Image)>,
    pub gpu_images: Vec<((usize, bool), Image)>,
}

/// Prebuilds Bevy [`Image`] mip chains for every GPU-compressed map in `library`.
pub fn prebuild_prop_gpu_images(
    library: &swtor_world::materials::Library,
) -> Vec<((usize, bool), Image)> {
    prebuild_gpu_images([library])
}

/// [`prebuild_prop_gpu_images`] for several workers' libraries, with a map
/// that more than one of them holds built once. A character's gloss, packed
/// rotation, palette map and palette mask are built too. The result goes to
/// [`Library::absorb_gpu_images`].
pub fn prebuild_gpu_images<'l>(
    libraries: impl IntoIterator<Item = &'l swtor_world::materials::Library>,
) -> Vec<((usize, bool), Image)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for library in libraries {
        for (map, linear) in library
            .resolved_materials()
            .flat_map(|made| made.gpu_maps())
        {
            let key = (gpu_texture_key(map), linear);
            if seen.insert(key) {
                out.push((key, crate::dds::compressed_image(map, linear)));
            }
        }
    }
    out
}

/// Prebuilds Bevy [`Image`] mip chains for every CPU-decoded map in `library`
/// using the exact [`MipPolicy`] and color-space linearity that [`Library::named`]
/// applies on the main thread, deduplicating `(decoded_key(map), linear)` and
/// warming `decoded_key` / `gpu_texture_key` on the calling thread.
pub fn prebuild_prop_images(
    library: &swtor_world::materials::Library,
) -> Vec<((usize, bool), Image)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut push = |map: &Arc<Decoded>, linear: bool, policy: MipPolicy| {
        let key = (decoded_key(map), linear);
        if seen.insert(key) {
            out.push((
                key,
                build_image_with_usages(map, linear, policy, RenderAssetUsages::RENDER_WORLD),
            ));
        }
    };
    for resolved in library.resolved_materials() {
        let diffuse_linear = resolved.shader.is_character();
        if let Some(normal) = &resolved.normal {
            push(normal, true, MipPolicy::Normal);
        }
        if let Some(gpu) = &resolved.diffuse_gpu {
            let _ = gpu_texture_key(gpu);
        } else if let Some(diffuse) = &resolved.diffuse {
            let diffuse_policy = if diffuse_linear {
                MipPolicy::CharacterColor
            } else {
                MipPolicy::WorldColor
            };
            push(diffuse, diffuse_linear, diffuse_policy);
        }
        if let Some(emissive_gpu) = &resolved.emissive_gpu {
            let _ = gpu_texture_key(emissive_gpu);
        } else if let Some(emissive) = &resolved.emissive {
            let emissive_policy = if diffuse_linear {
                MipPolicy::LinearData
            } else {
                MipPolicy::WorldColor
            };
            push(emissive, diffuse_linear, emissive_policy);
        }
        for map in [
            &resolved.roughness,
            &resolved.gloss,
            &resolved.raw_rotation,
            &resolved.palette_mask,
            &resolved.direction,
            &resolved.age_map,
            &resolved.wrinkle_map,
            &resolved.wrinkle_mask,
            &resolved.animated_texture1,
        ]
        .into_iter()
        .flatten()
        {
            push(map, true, MipPolicy::LinearData);
        }
        if let Some(layers) = &resolved.layers {
            for map in [&layers.layer1, &layers.layer2, &layers.fresnel]
                .into_iter()
                .flatten()
            {
                push(map, true, MipPolicy::LinearData);
            }
        }
        if let Some(vfx) = &resolved.vfx_layers {
            for map in [&vfx.rotation_map1, &vfx.layer2, &vfx.layer3]
                .into_iter()
                .flatten()
            {
                push(map, true, MipPolicy::LinearData);
            }
        }
    }
    out
}

/// Decodes a prop material's maps and prebuilds its Bevy [`Image`] mip chains
/// off the main thread so `occlude` only absorbs and registers handles.
pub fn decode_named_maps_with_images(install: &Install, name: &str) -> DecodedPropMaterial {
    let library = decode_named_maps(install, name);
    let images = prebuild_prop_images(&library);
    let gpu_images = prebuild_prop_gpu_images(&library);
    DecodedPropMaterial {
        library,
        images,
        gpu_images,
    }
}

/// [`decode_named_maps_with_images`] for many materials, on as many threads as
/// the calling thread may use. Every thread has one library for all of its
/// materials, so it reads a texture that they share only once.
pub fn decode_named_materials(install: &Install, names: &[&str]) -> Vec<DecodedPropMaterial> {
    /// A thread takes this many neighbours from the sorted list at a time. The
    /// materials of one object have similar names and often share textures.
    const TOGETHER: usize = 4;
    let mut paths: Vec<String> = names
        .iter()
        .filter_map(|name| fmt_swtor::mat::install_path(swtor_world::areas::split_tint(name).0))
        .collect();
    paths.sort_unstable();
    paths.dedup();
    let groups: Vec<&[String]> = paths.chunks(TOGETHER).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let priority = tor_vfs::priority::Inherit::here();
    let decode = || {
        tor_vfs::priority::inherit(priority);
        let mut library = swtor_world::materials::Library::with_budget(TEXEL_BUDGET);
        library.set_prefer_gpu_textures(true);
        while let Some(group) = groups.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        {
            for path in *group {
                library.capped_maps_dyed(
                    install,
                    path,
                    PROP_MAX_SIDE,
                    swtor_world::materials::Maps::All,
                    None,
                );
            }
        }
        DecodedPropMaterial {
            images: prebuild_prop_images(&library),
            gpu_images: prebuild_prop_gpu_images(&library),
            library,
        }
    };
    std::thread::scope(|scope| {
        let workers = tor_vfs::priority::workers().min(groups.len());
        let threads: Vec<_> = (0..workers).map(|_| scope.spawn(decode)).collect();
        threads
            .into_iter()
            .filter_map(|thread| thread.join().ok())
            .collect()
    })
}

/// The handles one run has made: each material and each image once, by the
/// file and cap it came from.
pub struct Library {
    inner: swtor_world::materials::Library,
    materials: HashMap<String, Option<Handle<StandardMaterial>>>,
    character_shaders: HashMap<AssetId<StandardMaterial>, CharacterShader>,
    character_palettes: HashMap<AssetId<StandardMaterial>, CharacterPalette>,
    vegetation_materials: std::collections::HashSet<AssetId<StandardMaterial>>,
    glass_materials: std::collections::HashSet<AssetId<StandardMaterial>>,
    ice_materials: std::collections::HashSet<AssetId<StandardMaterial>>,
    skydome_materials: std::collections::HashSet<AssetId<StandardMaterial>>,
    opacity_fades: HashMap<AssetId<StandardMaterial>, [f32; 4]>,
    images: HashMap<(usize, bool), Handle<Image>>,
    gpu_images: HashMap<(usize, bool), Handle<Image>>,
    /// A head's normal map with a face's scar worked in, by the normal map
    /// and the scar's path: many NPCs share a head and a scar and differ
    /// only in skin colour, and the blend cost ~80 ms a head.
    scarred: HashMap<(usize, String), Handle<Image>>,
    /// Skins painted on a worker ([`prepare_skin`]), by material key, used
    /// once when the material is built.
    prepared: HashMap<String, PreparedSkin>,
    /// The skins worn by materials already built.
    built_skins: BuiltSkins,
    /// Images a worker built for maps this library absorbed
    /// ([`prebuild_images`]), by the same key as `images`, added when a
    /// material first asks for them.
    prebuilt: HashMap<(usize, bool), Image>,
    /// GPU-compressed images a worker prebuilt (or sliced to a low-mip tail)
    /// for absorbed materials.
    prebuilt_gpu: HashMap<(usize, bool), Image>,
    /// Materials with `AnimatedUV` scroll or rotation speeds, updated each frame.
    pub animated: Vec<AnimatedMaterial>,
    /// Pairs of 1x and (lazily populated) 2x image handles for character materials.
    pub upscale_pairs: Vec<UpscalePair>,
    /// How many times [`Library::release_decoded`] has dropped the decoded
    /// textures. A caller that skips decoding because this library already
    /// holds a look's materials checks it, and decodes again after a release.
    releases: u64,
    /// How many bytes of images this library has given to the renderer.
    sent_bytes: usize,
}

impl Default for Library {
    fn default() -> Self {
        let mut inner = swtor_world::materials::Library::default();
        inner.set_prefer_gpu_textures(true);
        Library {
            inner,
            materials: HashMap::new(),
            character_shaders: HashMap::new(),
            character_palettes: HashMap::new(),
            vegetation_materials: std::collections::HashSet::new(),
            glass_materials: std::collections::HashSet::new(),
            ice_materials: std::collections::HashSet::new(),
            skydome_materials: std::collections::HashSet::new(),
            opacity_fades: HashMap::new(),
            images: HashMap::new(),
            gpu_images: HashMap::new(),
            scarred: HashMap::new(),
            prepared: HashMap::new(),
            built_skins: BuiltSkins::default(),
            prebuilt: HashMap::new(),
            prebuilt_gpu: HashMap::new(),
            animated: Vec::new(),
            upscale_pairs: Vec::new(),
            releases: 0,
            sent_bytes: 0,
        }
    }
}

/// What a record paints on a material beyond its own maps: the garment's
/// dye, the skin colour on a part the game paints with it, and the face
/// layers over a head.
#[derive(Debug, Clone, Copy)]
pub struct Dress<'a> {
    pub dye: Option<Dye>,
    pub skin: Option<[u8; 3]>,
    /// Authored `skincolor` HSbc + specular palette from the install's GOM
    /// prototype or XML override. When present, paints `SkinB` directly instead
    /// of inverting `RepresentativeColor`.
    pub skin_palette: Option<fmt_swtor::mat::SurfacePalette>,
    /// Hair colour dye (including any authored `haircolor` palette from GOM),
    /// applied only to `HairC` materials so headbands or horns in the hair
    /// slot keep their own colour.
    pub hair: Option<Dye>,
    pub face: Option<&'a FaceLayers>,
    /// When true (for the `hair` slot, which holds both hair/horns and
    /// headbands/masks), skin tinting and shading only apply if the material
    /// itself uses the `SkinB` shader.
    pub skin_by_shader: bool,
}

/// The dress of a material that a record paints nothing on, as every prop's.
const PLAIN_DRESS: Dress<'static> = Dress {
    dye: None,
    skin: None,
    skin_palette: None,
    hair: None,
    face: None,
    skin_by_shader: false,
};

/// What [`Library::release_built`] took out of a library. The memory is freed
/// when this is dropped, which a caller can leave to another thread.
pub struct ReleasedBuilt {
    /// How many bytes of pixels that frees.
    pub bytes: usize,
    _textures: swtor_world::materials::Released,
    _images: Vec<Image>,
}

impl Library {
    /// A library that may decode `budget` texels, apart from any other
    /// library's. The area's NPCs get one of their own, so that the props,
    /// which are decoded first, cannot use up the textures their faces need.
    pub fn with_budget(budget: usize) -> Self {
        let mut inner = swtor_world::materials::Library::with_budget(budget);
        inner.set_prefer_gpu_textures(true);
        Library {
            inner,
            ..Library::default()
        }
    }

    /// The material a model names, at a prop's cap. A name carrying its
    /// placement's colour ([`swtor_world::areas::tinted_material`]) is a
    /// layered effect drawn in that colour: a material of its own.
    pub fn named(
        &mut self,
        install: &Install,
        name: &str,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<StandardMaterial>> {
        self.named_capped(install, name, PROP_MAX_SIDE, materials, images)
    }

    /// [`Library::named`] at a sky's cap, for the parts of a skybox.
    pub fn named_sky(
        &mut self,
        install: &Install,
        name: &str,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<StandardMaterial>> {
        self.named_capped(install, name, SKY_MAX_SIDE, materials, images)
    }

    fn named_capped(
        &mut self,
        install: &Install,
        name: &str,
        max_side: u32,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<StandardMaterial>> {
        let (base_name, tint) = swtor_world::areas::split_tint(name);
        let path = fmt_swtor::mat::install_path(base_name)?;
        let base = self.capped(install, &path, max_side, materials, images)?;
        let Some(tint) = tint else {
            return Some(base);
        };
        let key = format!("{max_side}:tinted:{name}");
        if let Some(Some(made)) = self.materials.get(&key) {
            return Some(made.clone());
        }
        let Some(handle) = tinted_effect(&base, tint, materials) else {
            return Some(base);
        };
        self.materials.insert(key, Some(handle.clone()));
        Some(handle)
    }

    /// The extension that draws a layered `AnimatedUV*` effect. Its layers
    /// are read as stored, not decoded from sRGB, because the layered blend
    /// works on the raw values (layer 1 is centred on a mid grey).
    fn layered_ext(
        &mut self,
        layers: &swtor_world::materials::Layers,
        images: &mut Assets<Image>,
    ) -> crate::animated_uv::AnimatedUvExt {
        let p = &layers.params;
        let v = |a: [f32; 4]| Vec4::from_array(a);
        let f = |b: bool| if b { 1.0 } else { 0.0 };
        let [ph0, ph1, ph2] = p.particle_hues.unwrap_or([
            [0.0, 0.0, 0.0, 0.0],
            [0.3, 0.3, 0.3, 0.3],
            [0.6, 0.6, 0.6, 0.6],
        ]);
        crate::animated_uv::AnimatedUvExt {
            uniform: crate::animated_uv::AnimatedUvUniform {
                tint0: v(p.tints[0]),
                tint1: v(p.tints[1]),
                tint2: v(p.tints[2]),
                hue0: v(p.hues[0]),
                hue1: v(p.hues[1]),
                flat: Vec4::ONE,
                scroll01: Vec4::new(
                    p.scrolls[0][0],
                    p.scrolls[0][1],
                    p.scrolls[1][0],
                    p.scrolls[1][1],
                ),
                scroll2: Vec4::new(
                    p.scrolls[2][0],
                    p.scrolls[2][1],
                    if layers.fresnel.is_some() { 1.0 } else { 0.0 },
                    0.0,
                ),
                bloom: Vec4::new(p.bloom[0], p.bloom[1], 0.0, 0.0),
                flags: Vec4::new(
                    f(p.is_alpha_blend),
                    f(p.is_hueable && p.particle_hues.is_some()),
                    f(layers.layer2.is_some()),
                    0.0,
                ),
                particle_hue0: v(ph0),
                particle_hue1: v(ph1),
                particle_hue2: v(ph2),
                ..Default::default()
            }
            .with_motion(p),
            room_ramp: None,
            layer1: layers
                .layer1
                .as_ref()
                .map(|d| self.image(d, images, true, None)),
            layer2: layers
                .layer2
                .as_ref()
                .map(|d| self.image(d, images, true, None)),
            fresnel: layers
                .fresnel
                .as_ref()
                .map(|d| self.image(d, images, true, None)),
        }
    }

    /// The material at an install path, at a head's cap, which is how an
    /// appearance's `index.xml` names a head's material.
    pub fn at(
        &mut self,
        install: &Install,
        path: &str,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<StandardMaterial>> {
        self.capped(install, path, HEAD_MAX_SIDE, materials, images)
    }

    /// The material at an install path with a garment's dye and, on a part
    /// the game paints with it, a character's skin colour: how an NPC's slot
    /// is drawn. Both are read from the record by `swtor_world::appearance`,
    /// the same way the look tool reads them.
    pub fn at_dressed(
        &mut self,
        install: &Install,
        path: &str,
        dress: Dress<'_>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<StandardMaterial>> {
        self.capped_dressed(install, path, HEAD_MAX_SIDE, dress, materials, images)
    }

    /// Keeps skins a worker painted ([`prepare_skin`]) for the materials
    /// that will ask for them.
    /// A skin whose material this library has already built is dropped,
    /// because nothing would ever take it.
    pub fn add_prepared(&mut self, skins: Vec<PreparedSkin>) {
        for mut skin in skins {
            if self.materials.contains_key(&skin.key) {
                continue;
            }
            for (key, image) in skin.images.drain(..) {
                if !self.images.contains_key(&key) {
                    self.prebuilt.entry(key).or_insert(image);
                }
            }
            self.prepared.insert(skin.key.clone(), skin);
        }
    }

    /// The skins this library needs no painting for any more, kept up to date
    /// as it builds materials, for a worker to look in.
    pub fn built_skins(&self) -> BuiltSkins {
        self.built_skins.clone()
    }

    /// Whether the library holds decoded textures or images that have not
    /// been sent to the GPU yet.
    pub fn holds_decoded(&self) -> bool {
        self.inner.holds_decoded()
            || !self.prebuilt.is_empty()
            || !self.prebuilt_gpu.is_empty()
            || !self.prepared.is_empty()
    }

    /// Drops the decoded textures, the worker-built images and the painted
    /// skins this library holds in system memory, and returns how many bytes
    /// of pixels they held. The materials and images already built stay, so
    /// a look dressed again reuses them. The GPU keeps its copy of every
    /// image a material uses.
    ///
    /// Call it only when no look waits to be dressed from what the library
    /// absorbed. A material asked for afterwards is read and decoded again.
    /// Its images are keyed by their content, so a texture decoded again
    /// finds the image it made the first time instead of making a second.
    pub fn release_decoded(&mut self) -> usize {
        let image_bytes = |image: &Image| image.data.as_ref().map_or(0, Vec::len);
        let mut bytes = self.inner.release_decoded();
        bytes += self.prebuilt.values().map(image_bytes).sum::<usize>();
        bytes += self.prebuilt_gpu.values().map(image_bytes).sum::<usize>();
        bytes += self
            .prepared
            .values()
            .flat_map(|skin| [&skin.base, &skin.scarred, &skin.gloss])
            .flatten()
            .map(image_bytes)
            .sum::<usize>();
        self.prebuilt.clear();
        self.prebuilt.shrink_to_fit();
        self.prebuilt_gpu.clear();
        self.prebuilt_gpu.shrink_to_fit();
        self.prepared.clear();
        self.prepared.shrink_to_fit();
        self.releases += 1;
        bytes
    }

    /// Takes out the decoded textures and the worker-built images of the
    /// materials this library has already built, for a library of props. A
    /// material that was decoded ahead and that nothing has asked for yet
    /// keeps its own, so it is still built without reading a file.
    ///
    /// The texel count stays, and a texture read again gets the size it had.
    /// Its image is then the one already made, because images are keyed by
    /// their content.
    pub fn release_built(&mut self) -> ReleasedBuilt {
        let built = &self.materials;
        let textures = self.inner.release_except(|path, max_side| {
            !built.contains_key(&material_key(path, max_side, &PLAIN_DRESS))
        });
        let kept: std::collections::HashSet<(usize, bool)> = self
            .inner
            .maps()
            .iter()
            .map(|(map, linear)| (decoded_key(map), *linear))
            .collect();
        let kept_gpu: std::collections::HashSet<(usize, bool)> = self
            .inner
            .resolved_materials()
            .flat_map(|made| made.gpu_maps())
            .map(|(map, linear)| (gpu_texture_key(map), linear))
            .collect();
        let mut images = Vec::new();
        for (held, kept) in [
            (&mut self.prebuilt, kept),
            (&mut self.prebuilt_gpu, kept_gpu),
        ] {
            for (key, image) in std::mem::take(held) {
                if kept.contains(&key) {
                    held.insert(key, image);
                } else {
                    images.push(image);
                }
            }
        }
        self.releases += 1;
        ReleasedBuilt {
            bytes: textures.bytes + images.iter().map(image_bytes).sum::<usize>(),
            _textures: textures,
            _images: images,
        }
    }

    /// How many times [`Library::release_decoded`] or
    /// [`Library::release_built`] has run.
    pub fn releases(&self) -> u64 {
        self.releases
    }

    /// Drops every cached material, image, painted skin, and shader entry so
    /// subsequent lookups resolve fresh assets from the install after an addon
    /// hot-reload.
    pub fn clear_all(&mut self) {
        self.inner.clear_all();
        self.materials.clear();
        self.character_shaders.clear();
        self.character_palettes.clear();
        self.vegetation_materials.clear();
        self.glass_materials.clear();
        self.ice_materials.clear();
        self.skydome_materials.clear();
        self.opacity_fades.clear();
        self.images.clear();
        self.gpu_images.clear();
        self.prebuilt_gpu.clear();
        self.scarred.clear();
        self.prepared.clear();
        self.built_skins = BuiltSkins::default();
        self.prebuilt.clear();
        self.animated.clear();
        self.upscale_pairs.clear();
        self.releases += 1;
    }

    fn capped(
        &mut self,
        install: &Install,
        path: &str,
        max_side: u32,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<StandardMaterial>> {
        self.capped_dressed(install, path, max_side, PLAIN_DRESS, materials, images)
    }

    fn capped_dressed(
        &mut self,
        install: &Install,
        path: &str,
        max_side: u32,
        dress: Dress<'_>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<StandardMaterial>> {
        let Dress {
            dye,
            skin,
            skin_palette,
            hair,
            face,
            skin_by_shader,
        } = dress;
        let face = face.filter(|face| !face.is_empty());
        let key = material_key(path, max_side, &dress);
        if let Some(cached) = self.materials.get(&key) {
            return cached.clone();
        }
        let mut prepared = self.prepared.remove(&key);
        // `OPENHERO_LOOK_TIMING=1` says how much of a material's cost is the
        // shared crate's decode and recolour, and how much is the images and
        // handles made here.
        let shared_at = std::time::Instant::now();
        let resolved = self.inner.capped_maps_dyed_hair(
            install,
            path,
            max_side,
            swtor_world::materials::Maps::All,
            dye,
            hair,
        );
        let has_painted_base = prepared.as_ref().is_some_and(|p| p.base.is_some());
        let resolved = match resolved {
            Some(made) if needs_cpu_skin(&made, &dress, has_painted_base) => {
                // The worker that painted the skin hands over what it decoded.
                prepared
                    .as_mut()
                    .and_then(|p| p.resolved.take())
                    .or_else(|| {
                        self.inner.cpu_maps_dyed_hair(
                            install,
                            path,
                            max_side,
                            swtor_world::materials::Maps::All,
                            dye,
                            hair,
                        )
                    })
            }
            resolved => resolved,
        };
        let shared_ms = shared_at.elapsed().as_secs_f64() * 1000.0;
        let viewer_at = std::time::Instant::now();
        let made = resolved.map(|resolved| {
            let has_custom_fx_shader = resolved.vfx_layers.is_some()
                || resolved.layers.is_some()
                || resolved.anim_flipbook.is_some();
            let [tr, tg, tb, ta] = if has_custom_fx_shader {
                [1.0; 4]
            } else {
                resolved.tint
            };
            let gain = if resolved.unlit && !has_custom_fx_shader {
                resolved.hdr_gain
            } else {
                1.0
            };
            let base_color = if gain > 1.01 {
                Color::LinearRgba(LinearRgba::new(tr * gain, tg * gain, tb * gain, ta))
            } else {
                Color::srgba(tr, tg, tb, ta)
            };
            let mut out = StandardMaterial {
                // A base colour multiplies the diffuse texture, so it stays
                // white where there is one; tinted/HDR on `AnimatedUV`
                // displays and grey only where a material names no diffuse.
                base_color,
                perceptual_roughness: if resolved.roughness.is_some() {
                    1.0
                } else {
                    0.8
                },
                metallic: if resolved.metallic && resolved.roughness.is_some() {
                    1.0
                } else {
                    0.0
                },
                alpha_mode: match resolved.alpha {
                    swtor_world::materials::Alpha::Opaque => AlphaMode::Opaque,
                    // Such a shader tests the rotation map, and its diffuse's
                    // alpha is no opacity. No alpha fails this test.
                    swtor_world::materials::Alpha::Mask(_)
                        if resolved.shader.tests_own_opacity() =>
                    {
                        AlphaMode::Mask(-1.0)
                    }
                    swtor_world::materials::Alpha::Mask(cut) => AlphaMode::Mask(cut),
                    swtor_world::materials::Alpha::Blend => AlphaMode::Blend,
                    swtor_world::materials::Alpha::Add => AlphaMode::Add,
                    swtor_world::materials::Alpha::Multiply => AlphaMode::Multiply,
                },
                double_sided: resolved.two_sided,
                unlit: resolved.unlit,
                fog_enabled: resolved.fogged,
                depth_bias: if resolved.decal {
                    DECAL_DEPTH_BIAS
                } else {
                    0.0
                },
                ..default()
            };
            let is_hair = resolved.shader == swtor_world::materials::ShaderKind::Hair;
            let is_skin = resolved.shader == swtor_world::materials::ShaderKind::Skin;
            let is_eye = resolved.shader == swtor_world::materials::ShaderKind::Eye;
            let has_skin_choice = skin_palette.is_some() || skin.is_some();
            let use_skin = resolved.takes_skin
                && (is_skin || (!skin_by_shader && has_skin_choice && !is_hair && !is_eye));
            let is_character = use_skin || resolved.shader.is_character();
            let diffuse_linear = is_character;
            let diffuse_policy = if is_character {
                MipPolicy::CharacterColor
            } else {
                MipPolicy::WorldColor
            };
            let mut scar_baked = false;
            let mut cpu_diffuse_painted = false;
            let painted_base = prepared
                .as_mut()
                .filter(|_| use_skin && has_skin_choice)
                .and_then(|p| p.base.take());
            if let Some(base) = painted_base {
                // A worker has already painted the skin and the face layers.
                cpu_diffuse_painted = true;
                scar_baked = face.is_some_and(|f| f.scar.is_some());
                out.base_color_texture = Some(add_image(base, images, resolved.sampler));
            } else if let Some(gpu) = resolved.diffuse_gpu.as_ref() {
                let handle = self.gpu_image(gpu, images, diffuse_linear, resolved.sampler);
                out.base_color_texture = Some(handle);
            } else if let Some(diffuse) = resolved.diffuse.as_ref() {
                // A colour map left raw for a GPU palette is recoloured by
                // the shader, so it is uploaded as it is.
                let handle = if use_skin && has_skin_choice && resolved.gpu_palettes.is_none() {
                    cpu_diffuse_painted = true;
                    // A head's colour map is painted in one neutral tone and
                    // the game paints the character's skin over it.
                    let timing = std::env::var_os("OPENHERO_LOOK_TIMING").is_some();
                    let t0 = std::time::Instant::now();
                    let mut tinted = if let Some(pal) = skin_palette {
                        resolved.skin_painted_palette(diffuse, pal)
                    } else if let Some(colour) = skin {
                        resolved.skin_painted(diffuse, colour)
                    } else {
                        (**diffuse).clone()
                    };
                    let t_tint = t0.elapsed();
                    // A face's complexion, cosmetics, scar and facepaint
                    // are composited in gamma space before upload.
                    if let Some(face) = face {
                        let mut layer = |path: &Option<String>| {
                            path.as_deref()
                                .and_then(|path| self.inner.texture(install, path, max_side))
                        };
                        let t1 = std::time::Instant::now();
                        let complexion = layer(&face.complexion);
                        let cosmetics = layer(&face.cosmetics);
                        let scar = layer(&face.scar);
                        let facepaint = layer(&face.facepaint);
                        let t_layers = t1.elapsed();
                        let t2 = std::time::Instant::now();
                        scar_baked = scar.is_some();
                        tinted = swtor_world::materials::painted_face(
                            &tinted,
                            complexion.as_deref(),
                            cosmetics.as_deref(),
                            scar.as_deref(),
                            facepaint.as_deref(),
                            resolved.character.flush_tone,
                        );
                        if timing {
                            eprintln!(
                                "head timing: {}x{} tint {:.0} ms, layers {:.0} ms, paint {:.0} ms",
                                tinted.width, tinted.height,
                                t_tint.as_secs_f64() * 1000.0,
                                t_layers.as_secs_f64() * 1000.0,
                                t2.elapsed().as_secs_f64() * 1000.0
                            );
                        }
                    }
                    let t3 = std::time::Instant::now();
                    let handle = into_image_with_usages(
                        tinted,
                        images,
                        diffuse_linear,
                        diffuse_policy,
                        resolved.sampler,
                        RenderAssetUsages::RENDER_WORLD,
                    );
                    if timing {
                        eprintln!("head timing: image {:.0} ms", t3.elapsed().as_secs_f64() * 1000.0);
                    }
                    handle
                } else {
                    self.image_with_policy_usages(
                        diffuse,
                        images,
                        diffuse_linear,
                        diffuse_policy,
                        resolved.sampler,
                        RenderAssetUsages::RENDER_WORLD,
                    )
                };
                out.base_color_texture = Some(handle);
            }
            if out.base_color_texture.is_none() && !has_custom_fx_shader {
                out.base_color = Color::srgb(0.7, 0.7, 0.72);
            }
            if is_hair {
                // `HairC` carries `RimWidth` and `RimStrength` for its strand
                // sheen. Clearcoat brightens the grazing edges of a lock
                // without needing vertex tangents. Respect `<IsTwoSided>` from
                // the `.mat` so closed thin hair shells do not Z-fight with
                // unculled backfaces.
                let rim = resolved.character.rim_strength.clamp(0.25, 1.5);
                out.clearcoat = (0.35 * rim).clamp(0.2, 0.55);
                out.clearcoat_perceptual_roughness = 0.5;
                out.reflectance = 0.35;
            } else if use_skin {
                // Real skin has a lower dielectric F0 than plastic (~0.028)
                // and a soft oil sheen that catches highlights on the nose
                // bridge, cheekbones, brow ridges and lips.
                out.reflectance = 0.42;
                out.clearcoat = 0.22;
                out.clearcoat_perceptual_roughness = 0.34;
            } else if is_eye {
                // Eyeballs are dielectric, never metallic; `UsesReflection` on
                // an `Eye` `.mat` is for corneal reflection, not metal.
                out.alpha_mode = AlphaMode::Opaque;
                out.metallic = 0.0;
                out.perceptual_roughness = 0.08;
                out.reflectance = 0.75;
                out.clearcoat = 0.85;
                out.clearcoat_perceptual_roughness = 0.04;
            }
            sync_double_sided_cull_mode(&mut out);
            if !is_eye && let Some(roughness) = &resolved.roughness {
                out.metallic_roughness_texture = Some(self.image(roughness, images, true, None));
            }
            if !is_eye && !is_hair && !use_skin && resolved.metallic {
                if resolved.reflection_blur > 0.01 {
                    let floor = (resolved.reflection_blur * 0.25).clamp(0.0, 0.85);
                    out.perceptual_roughness = out.perceptual_roughness.max(floor);
                }
                if (resolved.reflection_spec - 1.0).abs() > 0.01 {
                    out.reflectance = (out.reflectance * resolved.reflection_spec).clamp(0.1, 1.0);
                }
            }
            let normal_key = (resolved.normal.as_ref().map(decoded_key))
                .or_else(|| resolved.normal_gpu.as_ref().map(gpu_texture_key));
            if let Some(normal_key) = normal_key {
                // A scar's bumps are added to a face's own normal map.
                let scar_path = face
                    .filter(|_| has_skin_choice && !is_hair && !is_eye)
                    .and_then(|face| face.scar.as_deref());
                out.normal_map_texture = match scar_path {
                    Some(path) => {
                        let key = (normal_key, path.to_ascii_lowercase());
                        match self.scarred.get(&key) {
                            Some(cached) => Some(cached.clone()),
                            None if prepared.as_ref().is_some_and(|p| p.scarred.is_some()) => {
                                let scarred = prepared.as_mut().and_then(|p| p.scarred.take()).unwrap();
                                let handle = add_image(scarred, images, None);
                                self.scarred.insert(key, handle.clone());
                                Some(handle)
                            }
                            None => {
                                let n_at = std::time::Instant::now();
                                let scar = self.inner.texture(install, path, max_side);
                                let normal = scar
                                    .is_some()
                                    .then(|| self.inner.decoded_normal(install, &resolved))
                                    .flatten();
                                let handle = match scar.zip(normal) {
                                    Some((scar, normal)) => Some(into_image_with_usages(
                                        swtor_world::materials::scarred_normal(&normal, &scar),
                                        images,
                                        true,
                                        MipPolicy::Normal,
                                        None,
                                        RenderAssetUsages::RENDER_WORLD,
                                    )),
                                    None => self.normal_image(&resolved, images),
                                };
                                if std::env::var_os("OPENHERO_LOOK_TIMING").is_some() {
                                    eprintln!(
                                        "head timing: scar {:.0} ms",
                                        n_at.elapsed().as_secs_f64() * 1000.0
                                    );
                                }
                                if let Some(handle) = &handle {
                                    self.scarred.insert(key, handle.clone());
                                }
                                handle
                            }
                        }
                    }
                    None => self.normal_image(&resolved, images),
                };
            }
            let emissive_color = material_emissive_color();
            if let Some(emissive_gpu) = &resolved.emissive_gpu {
                out.emissive = emissive_color;
                out.emissive_exposure_weight = 0.0;
                out.emissive_texture = Some(self.gpu_image(emissive_gpu, images, diffuse_linear, None));
            } else if let Some(emissive) = &resolved.emissive {
                // Emissive strips, ceiling light panels and consoles glow at
                // their authored strength, whatever the camera's exposure is.
                out.emissive = emissive_color;
                out.emissive_exposure_weight = 0.0;
                out.emissive_texture = Some(self.image(emissive, images, diffuse_linear, None));
            }
            if let Some(scale) = resolved.uv_scale {
                out.uv_transform = bevy::math::Affine2::from_scale(Vec2::new(scale[0], scale[1]));
            }
            // `OPENHERO_MAT_DEBUG=<part of a path>`: what a material became.
            if let Ok(want) = std::env::var("OPENHERO_MAT_DEBUG")
                && path.to_ascii_lowercase().contains(&want.to_ascii_lowercase())
            {
                eprintln!(
                    "material {path}: shader {:?}, alpha {:?} (resolved {:?}), double-sided {}, cull {:?}, base texture {}, base colour {:?}, uv {:?}, unlit {}",
                    resolved.shader,
                    out.alpha_mode,
                    resolved.alpha,
                    out.double_sided,
                    out.cull_mode,
                    out.base_color_texture.is_some(),
                    out.base_color,
                    resolved.uv_scale,
                    out.unlit
                );
                if let Some(d) = &resolved.diffuse {
                    let n = (d.rgba.len() / 4).max(1);
                    let solid = d.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128).count();
                    eprintln!("  diffuse {}x{}, {:.0}% of texels at or above alpha 0.5", d.width, d.height, 100.0 * solid as f64 / n as f64);
                }
            }
            let handle = materials.add(out);
            if let Some(layers) = &resolved.layers {
                let ext = self.layered_ext(layers, images);
                crate::animated_uv::register(handle.id(), crate::animated_uv::Layered { ext });
            }
            if let Some(vfx) = &resolved.vfx_layers {
                let rotation_map1 = vfx
                    .rotation_map1
                    .as_ref()
                    .map(|d| self.image(d, images, true, None));
                let layer2 = vfx
                    .layer2
                    .as_ref()
                    .map(|d| self.image(d, images, true, None));
                let layer3 = vfx
                    .layer3
                    .as_ref()
                    .map(|d| self.image(d, images, true, None));
                let ext = crate::animated_vfx::AnimatedVfxExt {
                    uniform: crate::animated_vfx::AnimatedVfxUniform::from_anim_vfx(
                        &vfx.params,
                        [1.0; 4],
                        None,
                        rotation_map1.is_some(),
                    ),
                    rotation_map1,
                    layer2,
                    layer3,
                    room_ramp: None,
                };
                crate::animated_vfx::register(
                    handle.id(),
                    crate::animated_vfx::LayeredVfx { ext },
                );
            }
            if let Some(fb) = &resolved.anim_flipbook {
                let ext = crate::animated_flipbook::AnimatedFlipbookExt {
                    uniform: crate::animated_flipbook::AnimatedFlipbookUniform::from_anim_flipbook(
                        fb,
                        fb.flat_color,
                        None,
                        0.0,
                    ),
                };
                crate::animated_flipbook::register(
                    handle.id(),
                    crate::animated_flipbook::LayeredFlipbook { ext },
                );
            }
            let refl_params = reflection_params(&resolved);
            if is_eye {
                let gloss_map = resolved
                    .gloss_gpu
                    .as_ref()
                    .map(|g| self.gpu_image(g, images, true, None))
                    .or_else(|| {
                        resolved
                            .gloss
                            .as_ref()
                            .map(|g| self.image(g, images, true, None))
                    });
                let rotation_map = resolved
                    .raw_rotation_gpu
                    .as_ref()
                    .map(|r| self.gpu_image(r, images, true, None))
                    .or_else(|| {
                        resolved
                            .raw_rotation
                            .as_ref()
                            .map(|r| self.image(r, images, true, None))
                    });
                let palette_mask = resolved
                    .palette_mask_gpu
                    .as_ref()
                    .map(|m| self.gpu_image(m, images, true, None))
                    .or_else(|| {
                        resolved
                            .palette_mask
                            .as_ref()
                            .map(|m| self.image(m, images, true, None))
                    });
                self.character_shaders.insert(
                    handle.id(),
                    CharacterShader::Eye {
                        gloss_map,
                        rotation_map,
                        palette_mask,
                        reflection_params: refl_params,
                    },
                );
            } else if is_hair {
                let direction_map = resolved
                    .direction
                    .as_ref()
                    .map(|dir| self.image(dir, images, true, None));
                let gloss_map = resolved
                    .gloss_gpu
                    .as_ref()
                    .map(|g| self.gpu_image(g, images, true, None))
                    .or_else(|| {
                        resolved
                            .gloss
                            .as_ref()
                            .map(|g| self.image(g, images, true, None))
                    });
                let palette_mask = resolved
                    .palette_mask_gpu
                    .as_ref()
                    .map(|m| self.gpu_image(m, images, true, None))
                    .or_else(|| {
                        resolved
                            .palette_mask
                            .as_ref()
                            .map(|m| self.image(m, images, true, None))
                    });
                if let (Some(palettes), Some(map_gpu), Some(mask_handle)) = (
                    resolved.gpu_palettes.as_ref(),
                    resolved.palette_map_gpu.as_ref(),
                    palette_mask.as_ref(),
                ) {
                    let palette_map = Some(self.gpu_image(map_gpu, images, true, None));
                    let palette_flags = gpu_palette_flags(&resolved, false, false, 2);
                    if palette_flags != 0 {
                        self.character_palettes.insert(
                            handle.id(),
                            CharacterPalette::Hair(crate::hair::HairPalette {
                                palette_map,
                                palette_flags,
                                palette1_hsbc: surface_palette_hsbc(&palettes[0]),
                                palette2_hsbc: surface_palette_hsbc(&palettes[1]),
                                palette1_spec: surface_palette_spec(&palettes[0]),
                                palette2_spec: surface_palette_spec(&palettes[1]),
                                palette1_metal_spec: surface_palette_metal_spec(&palettes[0]),
                                palette2_metal_spec: surface_palette_metal_spec(&palettes[1]),
                            }),
                        );
                    }
                    let _ = mask_handle;
                }
                self.character_shaders.insert(
                    handle.id(),
                    CharacterShader::Hair {
                        rim_width: resolved.character.rim_width,
                        rim_strength: resolved.character.rim_strength,
                        direction_map,
                        gloss_map,
                        palette_mask,
                        uses_fur: resolved.uses_fur,
                        reflection_params: refl_params,
                    },
                );
            } else if use_skin {
                // Avoid double scar darkening and double scar normal application
                // when `face.scar` was already composited on the CPU.
                let age_map = if scar_baked {
                    None
                } else {
                    resolved
                        .age_map
                        .as_ref()
                        .map(|m| self.image(m, images, true, None))
                };
                let wrinkle_map = resolved
                    .wrinkle_map
                    .as_ref()
                    .map(|m| self.image(m, images, true, None));
                let wrinkle_mask = resolved
                    .wrinkle_mask
                    .as_ref()
                    .map(|m| self.image(m, images, true, None));
                let mut gloss_painted = false;
                let gloss_map = if let Some(gloss) = prepared.as_mut().and_then(|p| p.gloss.take()) {
                    // Recoloured on the worker that painted the skin.
                    gloss_painted = true;
                    Some(add_image(gloss, images, None))
                } else if let Some(gpu) = resolved.gloss_gpu.as_ref() {
                    Some(self.gpu_image(gpu, images, true, None))
                } else if let Some(pal) = skin_palette
                    && let Some(tinted_gloss) = resolved.skin_gloss_palette(pal)
                {
                    Some(into_image_with_usages(
                        tinted_gloss,
                        images,
                        true,
                        MipPolicy::LinearData,
                        None,
                        RenderAssetUsages::RENDER_WORLD,
                    ))
                } else {
                    resolved
                        .gloss
                        .as_ref()
                        .map(|g| self.image(g, images, true, None))
                };
                let palette_mask = resolved
                    .palette_mask_gpu
                    .as_ref()
                    .map(|m| self.gpu_image(m, images, true, None))
                    .or_else(|| {
                        resolved
                            .palette_mask
                            .as_ref()
                            .map(|m| self.image(m, images, true, None))
                    });
                let effective_skin_palettes = skin_palette
                    .map(|p| [p, p])
                    .or(resolved.gpu_palettes);
                if let (Some(palettes), Some(map_gpu), Some(mask_handle)) = (
                    effective_skin_palettes.as_ref(),
                    resolved.palette_map_gpu.as_ref(),
                    palette_mask.as_ref(),
                ) {
                    let palette_flags =
                        gpu_palette_flags(&resolved, cpu_diffuse_painted, gloss_painted, 2);
                    if palette_flags != 0 {
                        let palette_map = Some(self.gpu_image(map_gpu, images, true, None));
                        self.character_palettes.insert(
                            handle.id(),
                            CharacterPalette::Skin(crate::skin::SkinPalette {
                                palette_map,
                                palette_mask: Some(mask_handle.clone()),
                                palette_flags,
                                palette1_hsbc: surface_palette_hsbc(&palettes[0]),
                                palette2_hsbc: surface_palette_hsbc(&palettes[1]),
                                palette1_spec: surface_palette_spec(&palettes[0]),
                                palette2_spec: surface_palette_spec(&palettes[1]),
                                palette1_metal_spec: surface_palette_metal_spec(&palettes[0]),
                                palette2_metal_spec: surface_palette_metal_spec(&palettes[1]),
                            }),
                        );
                    }
                }
                self.character_shaders.insert(
                    handle.id(),
                    CharacterShader::Skin {
                        flush_tone: skin_flush_tint(&resolved.character),
                        flesh_brightness: resolved.character.flesh_brightness,
                        age_map,
                        wrinkle_map,
                        wrinkle_mask,
                        gloss_map,
                        palette_mask,
                        wrinkle_intensity: resolved.wrinkle_intensity,
                        wrinkle_mult1: resolved.wrinkle_mult1,
                        wrinkle_mult2: resolved.wrinkle_mult2,
                        uses_fur: resolved.uses_fur,
                    },
                );
            } else if resolved.shader == swtor_world::materials::ShaderKind::Garment {
                let gloss_map = resolved
                    .gloss_gpu
                    .as_ref()
                    .map(|g| self.gpu_image(g, images, true, None))
                    .or_else(|| {
                        resolved
                            .gloss
                            .as_ref()
                            .map(|g| self.image(g, images, true, None))
                    });
                let palette_mask = resolved
                    .palette_mask_gpu
                    .as_ref()
                    .map(|m| self.gpu_image(m, images, true, None))
                    .or_else(|| {
                        resolved
                            .palette_mask
                            .as_ref()
                            .map(|m| self.image(m, images, true, None))
                    });
                if let (Some(palettes), Some(map_gpu), Some(mask_handle)) = (
                    resolved.gpu_palettes.as_ref(),
                    resolved.palette_map_gpu.as_ref(),
                    palette_mask.as_ref(),
                ) {
                    let palette_flags = gpu_palette_flags(&resolved, false, false, 6);
                    if palette_flags != 0 {
                        let palette_map = Some(self.gpu_image(map_gpu, images, true, None));
                        self.character_palettes.insert(
                            handle.id(),
                            CharacterPalette::Garment(crate::garment::GarmentPalette {
                                palette_map,
                                palette_mask: Some(mask_handle.clone()),
                                palette_flags,
                                palette1_hsbc: surface_palette_hsbc(&palettes[0]),
                                palette2_hsbc: surface_palette_hsbc(&palettes[1]),
                                palette1_spec: surface_palette_spec(&palettes[0]),
                                palette2_spec: surface_palette_spec(&palettes[1]),
                                palette1_metal_spec: surface_palette_metal_spec(&palettes[0]),
                                palette2_metal_spec: surface_palette_metal_spec(&palettes[1]),
                                palette1_metal_adj: Vec4::from_array(palettes[0].metallic_adjust),
                                palette2_metal_adj: Vec4::from_array(palettes[1].metallic_adjust),
                                palette_env_adjust: Vec4::new(
                                    palettes[0].env_map_adjust[2],
                                    palettes[0].env_map_adjust[3],
                                    palettes[1].env_map_adjust[2],
                                    palettes[1].env_map_adjust[3],
                                ),
                                palette1_car_paint: Vec4::from_array(palettes[0].car_paint),
                                palette2_car_paint: Vec4::from_array(palettes[1].car_paint),
                            }),
                        );
                    }
                }
                self.character_shaders.insert(
                    handle.id(),
                    CharacterShader::Garment {
                        gloss_map,
                        palette_mask,
                        uses_fur: resolved.uses_fur,
                        reflection_params: refl_params,
                    },
                );
            } else if resolved.shader == swtor_world::materials::ShaderKind::GarmentScrolling {
                let gloss_map = resolved
                    .gloss_gpu
                    .as_ref()
                    .map(|g| self.gpu_image(g, images, true, None))
                    .or_else(|| {
                        resolved
                            .gloss
                            .as_ref()
                            .map(|g| self.image(g, images, true, None))
                    });
                let animated_tex = resolved
                    .animated_texture1
                    .as_ref()
                    .map(|a| self.image(a, images, true, None));
                let palette_mask = resolved
                    .palette_mask_gpu
                    .as_ref()
                    .map(|m| self.gpu_image(m, images, true, None))
                    .or_else(|| {
                        resolved
                            .palette_mask
                            .as_ref()
                            .map(|m| self.image(m, images, true, None))
                    });
                if let (Some(palettes), Some(map_gpu), Some(mask_handle)) = (
                    resolved.gpu_palettes.as_ref(),
                    resolved.palette_map_gpu.as_ref(),
                    palette_mask.as_ref(),
                ) {
                    let palette_flags = gpu_palette_flags(&resolved, false, false, 6);
                    if palette_flags != 0 {
                        let palette_map = Some(self.gpu_image(map_gpu, images, true, None));
                        self.character_palettes.insert(
                            handle.id(),
                            CharacterPalette::GarmentScrolling(
                                crate::garment_scrolling::GarmentScrollingPalette {
                                    palette_map,
                                    palette_mask: Some(mask_handle.clone()),
                                    palette_flags,
                                    palette1_hsbc: surface_palette_hsbc(&palettes[0]),
                                    palette2_hsbc: surface_palette_hsbc(&palettes[1]),
                                    palette1_spec: surface_palette_spec(&palettes[0]),
                                    palette2_spec: surface_palette_spec(&palettes[1]),
                                    palette1_metal_spec: surface_palette_metal_spec(&palettes[0]),
                                    palette2_metal_spec: surface_palette_metal_spec(&palettes[1]),
                                    palette1_metal_adj: Vec4::from_array(
                                        palettes[0].metallic_adjust,
                                    ),
                                    palette2_metal_adj: Vec4::from_array(
                                        palettes[1].metallic_adjust,
                                    ),
                                    palette_env_adjust: Vec4::new(
                                        palettes[0].env_map_adjust[2],
                                        palettes[0].env_map_adjust[3],
                                        palettes[1].env_map_adjust[2],
                                        palettes[1].env_map_adjust[3],
                                    ),
                                    palette1_car_paint: Vec4::from_array(palettes[0].car_paint),
                                    palette2_car_paint: Vec4::from_array(palettes[1].car_paint),
                                },
                            ),
                        );
                    }
                }
                self.character_shaders.insert(
                    handle.id(),
                    CharacterShader::GarmentScrolling {
                        gloss_map,
                        animated_tex,
                        scroll_speed: Vec2::from_array(resolved.scrolling_uv_speed),
                        uses_fur: resolved.uses_fur,
                        reflection_params: refl_params,
                    },
                );
            } else if resolved.shader == swtor_world::materials::ShaderKind::Creature {
                let gloss_map = resolved
                    .gloss
                    .as_ref()
                    .map(|g| self.image(g, images, true, None));
                let palette_mask = resolved
                    .palette_mask
                    .as_ref()
                    .map(|m| self.image(m, images, true, None));
                let direction_map = resolved
                    .direction
                    .as_ref()
                    .map(|d| self.image(d, images, true, None));
                self.character_shaders.insert(
                    handle.id(),
                    CharacterShader::Creature {
                        flush_tone: skin_flush_tint(&resolved.character),
                        flesh_brightness: resolved.character.flesh_brightness,
                        gloss_map,
                        palette_mask,
                        direction_map,
                        uses_fur: resolved.uses_fur,
                    },
                );
            } else if resolved.shader == swtor_world::materials::ShaderKind::UberHueable {
                let gloss_map = resolved
                    .gloss
                    .as_ref()
                    .map(|g| self.image(g, images, true, None));
                let palette_mask = resolved
                    .palette_mask
                    .as_ref()
                    .map(|m| self.image(m, images, true, None));
                self.character_shaders.insert(
                    handle.id(),
                    CharacterShader::UberHueable {
                        hue1: Vec4::from_array(resolved.hue1),
                        hue2: Vec4::from_array(resolved.hue2),
                        gloss_map,
                        palette_mask,
                        uses_fur: resolved.uses_fur,
                    },
                );
            } else if matches!(
                resolved.shader,
                swtor_world::materials::ShaderKind::AtlasBody
                    | swtor_world::materials::ShaderKind::AtlasHead
                    | swtor_world::materials::ShaderKind::HighQualityCharacter
            ) {
                let mode = match resolved.shader {
                    swtor_world::materials::ShaderKind::AtlasBody => {
                        crate::atlas_char::AtlasCharMode::AtlasBody
                    }
                    swtor_world::materials::ShaderKind::AtlasHead => {
                        crate::atlas_char::AtlasCharMode::AtlasHead
                    }
                    _ => crate::atlas_char::AtlasCharMode::HighQualityCharacter,
                };
                let rotation_map = match resolved.raw_rotation_gpu.as_ref() {
                    Some(r) => Some(self.gpu_image(r, images, true, None)),
                    None => resolved
                        .raw_rotation
                        .as_ref()
                        .map(|r| self.image(r, images, true, None)),
                };
                let gloss_map = match resolved.gloss_gpu.as_ref() {
                    Some(g) => Some(self.gpu_image(g, images, true, None)),
                    None => resolved
                        .gloss
                        .as_ref()
                        .map(|g| self.image(g, images, true, None)),
                };
                let direction_map = resolved
                    .direction
                    .as_ref()
                    .map(|d| self.image(d, images, true, None));
                let palette_mask = resolved
                    .palette_mask
                    .as_ref()
                    .map(|m| self.image(m, images, true, None));
                let wrinkle_map = resolved
                    .wrinkle_map
                    .as_ref()
                    .map(|m| self.image(m, images, true, None));
                let wrinkle_mask = resolved
                    .wrinkle_mask
                    .as_ref()
                    .map(|m| self.image(m, images, true, None));
                let animated_tex = resolved
                    .animated_texture1
                    .as_ref()
                    .map(|a| self.image(a, images, true, None));
                let alpha_ref = match resolved.alpha {
                    swtor_world::materials::Alpha::Mask(cut) => cut,
                    _ => 0.5,
                };
                self.character_shaders.insert(
                    handle.id(),
                    CharacterShader::AtlasChar {
                        mode,
                        flush_tone: skin_flush_tint(&resolved.character),
                        flesh_brightness: resolved.character.flesh_brightness,
                        skin_detail_smoothing: resolved.skin_detail_smoothing,
                        alpha_ref,
                        uses_fur: resolved.uses_fur,
                        rotation_map,
                        gloss_map,
                        direction_map,
                        palette_mask,
                        wrinkle_map,
                        wrinkle_mask,
                        wrinkle_intensity: resolved.wrinkle_intensity,
                        wrinkle_mult1: resolved.wrinkle_mult1,
                        wrinkle_mult2: resolved.wrinkle_mult2,
                        animated_tex,
                        scroll_speed: Vec2::from_array(resolved.scrolling_uv_speed),
                        reflection_params: refl_params,
                    },
                );
            } else if resolved.shader == swtor_world::materials::ShaderKind::Vegetation {
                self.vegetation_materials.insert(handle.id());
                let high_quality = resolved.vegetation_high_quality;
                // Only the high quality shader has a highlight.
                let gloss = if !high_quality {
                    None
                } else if let Some(map) = resolved.gloss_gpu.as_ref() {
                    Some(self.gpu_image(map, images, true, resolved.sampler))
                } else {
                    resolved
                        .gloss
                        .as_ref()
                        .map(|map| self.image(map, images, true, resolved.sampler))
                };
                crate::vegetation::register_wind(
                    handle.id(),
                    crate::vegetation::PlantLook {
                        high_quality,
                        params1: resolved.vegetation_params1,
                        params2: resolved.vegetation_params2,
                        gloss,
                    },
                );
            } else if resolved.shader == swtor_world::materials::ShaderKind::Glass {
                self.glass_materials.insert(handle.id());
            } else if resolved.shader == swtor_world::materials::ShaderKind::Ice {
                self.ice_materials.insert(handle.id());
            } else if resolved.shader == swtor_world::materials::ShaderKind::Skydome
                || resolved.skydome
            {
                self.skydome_materials.insert(handle.id());
            } else if let Some(fade) = resolved.opacity_fade {
                self.opacity_fades.insert(handle.id(), fade);
            }
            // The world shaders sample the raw `_s` gloss map as the file
            // stores it. Force Ghost and Stealth mask held weapons and
            // equippable items by its alpha, so those paths are registered
            // for them as well.
            let surface = self.world_surface(&resolved, images);
            if !resolved.shader.is_character() && is_equippable_gloss_path(path) {
                if let Some(g) = resolved.gloss.as_ref() {
                    crate::uber::register_gloss_source(handle.id(), g.clone());
                } else if let Some(g) = surface.as_ref().and_then(|s| s.gloss.clone()) {
                    crate::uber::register_gloss_image(handle.id(), g);
                }
            }
            if let Some(surface) = surface {
                crate::world_surface::register(handle.id(), surface);
            }
            if let Some(tile) = resolved.env_blend_tile {
                crate::uber::register_env_blend(handle.id(), tile);
            }
            if resolved.uv_scroll.is_some() || resolved.uv_rotation.is_some() {
                let scroll = resolved
                    .uv_scroll
                    .map(|s| Vec2::new(s[0], s[1]))
                    .unwrap_or(Vec2::ZERO);
                let (rotation_speed, pivot) = resolved
                    .uv_rotation
                    .map(|(r, p)| (r, Vec2::new(p[0], p[1])))
                    .unwrap_or((0.0, Vec2::splat(0.5)));
                let scale = resolved
                    .uv_scale
                    .map(|s| Vec2::new(s[0], s[1]))
                    .unwrap_or(Vec2::ONE);
                self.animated.push(AnimatedMaterial {
                    handle: handle.clone(),
                    scroll,
                    rotation_speed,
                    pivot,
                    scale,
                });
            }
            handle
        });
        if std::env::var("OPENHERO_LOOK_TIMING").is_ok() {
            eprintln!(
                "material timing {}: shared {shared_ms:.0} ms, viewer {:.0} ms",
                path.rsplit('/').next().unwrap_or(path),
                viewer_at.elapsed().as_secs_f64() * 1000.0
            );
        }
        if skin.is_some() || skin_palette.is_some() {
            self.built_skins.add(key.clone());
        }
        self.materials.insert(key, made.clone());
        made
    }

    /// A map a world shader samples as the file has it.
    fn world_map(
        &mut self,
        map: &swtor_world::materials::WorldMap,
        images: &mut Assets<Image>,
        linear: bool,
        sampler: Option<SamplerSpec>,
    ) -> Handle<Image> {
        match map {
            swtor_world::materials::WorldMap::Gpu(map) => {
                self.gpu_image(map, images, linear, sampler)
            }
            swtor_world::materials::WorldMap::Cpu(map) => self.image(map, images, linear, sampler),
        }
    }

    /// What the world shaders read of `resolved` past its `StandardMaterial`,
    /// or `None` for a material no world shader with such inputs draws.
    fn world_surface(
        &mut self,
        resolved: &swtor_world::materials::Resolved,
        images: &mut Assets<Image>,
    ) -> Option<crate::world_surface::WorldSurface> {
        use crate::world_surface::{SurfaceKind, SurfaceLayers, WorldSurface};
        use swtor_world::materials::{DetailUse, FlatKind, ShaderKind};
        if let Some(numbers) = plain_picture_numbers(resolved) {
            return Some(WorldSurface {
                kind: SurfaceKind::Flat(FlatKind::Plain),
                layers: Some(SurfaceLayers {
                    numbers,
                    ..default()
                }),
                ..default()
            });
        }
        let world = &resolved.world;
        let kind = match resolved.shader {
            ShaderKind::Waterfall => SurfaceKind::Waterfall,
            ShaderKind::UberScrolling => SurfaceKind::Scrolling,
            ShaderKind::Rock => SurfaceKind::Rock,
            ShaderKind::Flat(kind) => SurfaceKind::Flat(kind),
            _ if world.reads_gloss => SurfaceKind::Plain,
            // These have their gloss map already, and take only the
            // reflection from here.
            ShaderKind::UberHueable | ShaderKind::Creature if resolved.uses_reflection => {
                SurfaceKind::Plain
            }
            _ => return None,
        };
        let sampler = resolved.sampler;
        let gloss = if !world.reads_gloss {
            None
        } else if let Some(map) = resolved.gloss_gpu.as_ref() {
            Some(self.gpu_image(map, images, true, sampler))
        } else {
            resolved
                .gloss
                .as_ref()
                .map(|map| self.image(map, images, true, sampler))
        };
        let detail = world.detail.as_ref().map(|map| {
            let linear = world.detail_use == DetailUse::Crevice;
            self.world_map(map, images, linear, sampler)
        });
        let layers = world.layers.as_ref().map(|layers| SurfaceLayers {
            diffuse2: layers
                .diffuse2
                .as_ref()
                .map(|map| self.world_map(map, images, false, sampler)),
            normal2: layers
                .normal2
                .as_ref()
                .map(|map| self.world_map(map, images, true, sampler)),
            gloss2: layers
                .gloss2
                .as_ref()
                .map(|map| self.world_map(map, images, true, sampler)),
            mask2: layers
                .mask2
                .as_ref()
                .map(|map| self.world_map(map, images, true, sampler)),
            numbers: layers.numbers.map(Vec4::from_array),
        });
        Some(WorldSurface {
            kind,
            gloss,
            detail,
            detail_use: world.detail_use,
            reflection: world_reflection(resolved),
            glass_params: Vec4::from_array(world.glass_params),
            alpha_max: world.alpha_max,
            layers,
        })
    }

    /// Uploads a GPU-compressed (`BC1`/`BC3`/`BC5`) mip chain once per texture,
    /// bypassing CPU decompression and releasing CPU bytes after upload.
    fn gpu_image(
        &mut self,
        tex: &Arc<fmt_swtor::dds::GpuTexture>,
        images: &mut Assets<Image>,
        linear: bool,
        sampler: Option<SamplerSpec>,
    ) -> Handle<Image> {
        self.gpu_image_aniso(tex, images, linear, sampler, 16)
    }

    /// The image of `made`'s own normal map, in the form `made` has it.
    fn normal_image(
        &mut self,
        made: &swtor_world::materials::Resolved,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let policy = MipPolicy::Normal;
        if let Some(map) = &made.normal_gpu {
            let aniso = policy.max_anisotropy();
            return Some(self.gpu_image_aniso(map, images, true, None, aniso));
        }
        let map = made.normal.as_ref()?;
        Some(self.image_with_policy(map, images, true, policy, None))
    }

    fn gpu_image_aniso(
        &mut self,
        tex: &Arc<fmt_swtor::dds::GpuTexture>,
        images: &mut Assets<Image>,
        linear: bool,
        sampler: Option<SamplerSpec>,
        max_aniso: u16,
    ) -> Handle<Image> {
        let key = (gpu_texture_key(tex), linear);
        if let Some(cached) = self.gpu_images.get(&key) {
            return cached.clone();
        }
        let built = self
            .prebuilt_gpu
            .remove(&key)
            .unwrap_or_else(|| crate::dds::compressed_image(tex, linear));
        let max_aniso = crate::capped_anisotropy(max_aniso);
        self.sent_bytes += image_bytes(&built);
        let made = add_image_aniso(built, images, sampler, max_aniso);
        self.gpu_images.insert(key, made.clone());
        made
    }

    /// How many bytes of images this library has given to the renderer so far.
    pub fn sent_bytes(&self) -> usize {
        self.sent_bytes
    }

    /// Iterates all cached GPU-compressed image handles in this library.
    pub fn iter_gpu_images(&self) -> impl Iterator<Item = &Handle<Image>> {
        self.gpu_images.values()
    }

    /// Sums resident CPU/GPU image byte sizes currently tracked in `images` for
    /// this library's uploaded handles.
    pub fn resident_image_bytes(&self, images: &Assets<Image>) -> usize {
        self.images
            .values()
            .chain(self.gpu_images.values())
            .filter_map(|h| {
                images
                    .get(h)
                    .and_then(|img| img.data.as_ref().map(Vec::len))
            })
            .sum()
    }

    /// The image for `decoded`, made once: the library's maps are shared by
    /// every material that names the same file, and so is the upload.
    fn image(
        &mut self,
        decoded: &Arc<Decoded>,
        images: &mut Assets<Image>,
        linear: bool,
        sampler: Option<SamplerSpec>,
    ) -> Handle<Image> {
        let policy = if linear {
            MipPolicy::LinearData
        } else {
            MipPolicy::WorldColor
        };
        self.image_with_policy(decoded, images, linear, policy, sampler)
    }

    fn image_with_policy(
        &mut self,
        decoded: &Arc<Decoded>,
        images: &mut Assets<Image>,
        linear: bool,
        policy: MipPolicy,
        sampler: Option<SamplerSpec>,
    ) -> Handle<Image> {
        self.image_with_policy_usages(
            decoded,
            images,
            linear,
            policy,
            sampler,
            RenderAssetUsages::RENDER_WORLD,
        )
    }

    fn image_with_policy_usages(
        &mut self,
        decoded: &Arc<Decoded>,
        images: &mut Assets<Image>,
        linear: bool,
        policy: MipPolicy,
        sampler: Option<SamplerSpec>,
        usages: RenderAssetUsages,
    ) -> Handle<Image> {
        let key = (decoded_key(decoded), linear);
        let need_cpu = usages.contains(RenderAssetUsages::MAIN_WORLD);
        if let Some(cached) = self.images.get(&key)
            && (!need_cpu
                || images
                    .get(cached)
                    .is_some_and(|img| img.asset_usage.contains(RenderAssetUsages::MAIN_WORLD)))
        {
            return cached.clone();
        }
        let max_aniso = crate::capped_anisotropy(policy.max_anisotropy());
        if let Some(mut built) = self.prebuilt.remove(&key) {
            built.asset_usage = usages;
            self.sent_bytes += image_bytes(&built);
            let made = add_image_aniso(built, images, sampler, max_aniso);
            self.images.insert(key, made.clone());
            return made;
        }
        let at = std::time::Instant::now();
        let built = build_image_with_usages(decoded, linear, policy, usages);
        self.sent_bytes += image_bytes(&built);
        let made = add_image_aniso(built, images, sampler, max_aniso);
        if std::env::var_os("OPENHERO_LOOK_TIMING").is_some() {
            eprintln!(
                "image built here: {}x{} linear {linear}, {:.0} ms",
                decoded.width,
                decoded.height,
                at.elapsed().as_secs_f64() * 1000.0
            );
        }
        self.images.insert(key, made.clone());
        made
    }

    /// What character shader, if any, was built for `material`.
    pub fn character_shader(&self, material: &Handle<StandardMaterial>) -> Option<CharacterShader> {
        self.character_shaders.get(&material.id()).cloned()
    }

    /// Optional GPU `HuePixel` palette parameters built for `material`.
    pub fn character_palette(
        &self,
        material: &Handle<StandardMaterial>,
    ) -> Option<CharacterPalette> {
        self.character_palettes.get(&material.id()).cloned()
    }

    /// Whether `material` was built from a `Vegetation` or `Grass` `.mat`.
    pub fn is_vegetation(&self, material: &Handle<StandardMaterial>) -> bool {
        self.vegetation_materials.contains(&material.id())
    }

    /// Whether `material` was built from a `Glass` `.mat`.
    pub fn is_glass(&self, material: &Handle<StandardMaterial>) -> bool {
        self.glass_materials.contains(&material.id())
    }

    /// Whether `material` was built from an `Ice` `.mat`.
    pub fn is_ice(&self, material: &Handle<StandardMaterial>) -> bool {
        self.ice_materials.contains(&material.id())
    }

    /// The distance fade of a material built from an `OpacityFade` `.mat`:
    /// (min distance, max distance, opacity at the min, opacity at the max).
    pub fn opacity_fade(&self, material: &Handle<StandardMaterial>) -> Option<[f32; 4]> {
        self.opacity_fades.get(&material.id()).copied()
    }

    /// Whether `material` was built from a `Skydome` `.mat`.
    pub fn is_skydome(&self, material: &Handle<StandardMaterial>) -> bool {
        self.skydome_materials.contains(&material.id())
    }

    /// Takes every material and texture a library on another thread resolved,
    /// so a look's maps that were decoded in the background are not decoded
    /// again here.
    pub fn absorb(&mut self, other: &mut swtor_world::materials::Library) {
        self.inner.absorb(other);
    }

    /// [`Library::absorb`] for each of a worker's libraries, keeping the
    /// images it built ([`prebuild_images`]) for the maps this library takes
    /// from them; images for maps it already had are dropped.
    pub fn absorb_with_images(
        &mut self,
        others: Vec<swtor_world::materials::Library>,
        built: Vec<((usize, bool), Image)>,
    ) {
        let mut built: HashMap<(usize, bool), Image> = built.into_iter().collect();
        for mut other in others {
            let kept: Vec<(usize, bool)> = self
                .inner
                .new_maps(&other)
                .iter()
                .map(|(map, linear)| (decoded_key(map), *linear))
                .collect();
            self.inner.absorb(&mut other);
            for key in kept {
                if let Some(image) = built.remove(&key)
                    && !self.images.contains_key(&key)
                {
                    self.prebuilt.insert(key, image);
                }
            }
        }
    }

    /// Takes the materials of one thread of [`decode_named_materials`], with
    /// the images of their maps.
    pub fn absorb_decoded(&mut self, made: DecodedPropMaterial) {
        self.absorb_gpu_images(made.gpu_images);
        self.absorb_with_images(vec![made.library], made.images);
    }

    /// Registers worker-prebuilt (or tail-sliced) GPU-compressed images so
    /// [`Library::gpu_image`] uploads them instead of the full mip chain.
    pub fn absorb_gpu_images(&mut self, built_gpu: Vec<((usize, bool), Image)>) {
        for (key, image) in built_gpu {
            if !self.gpu_images.contains_key(&key) {
                self.prebuilt_gpu.entry(key).or_insert(image);
            }
        }
    }

    /// What the library did, for the run's log.
    pub fn report(&self) -> String {
        self.inner.report()
    }

    /// The textures the run has decoded so far: an area decodes its props'
    /// maps as they come into view, so this grows as the player looks
    /// around.
    pub fn textures_read(&self) -> usize {
        self.inner.textures_read
    }

    /// Number of material handles currently held in this library cache.
    pub fn cached_materials(&self) -> usize {
        self.materials.len()
    }

    /// Number of image handles currently held in this library cache.
    pub fn cached_images(&self) -> usize {
        self.images.len() + self.gpu_images.len() + self.scarred.len()
    }

    /// Total texels decoded into this library's underlying texture cache.
    pub fn texels(&self) -> usize {
        self.inner.texels
    }
}

/// Identifies a material asset across [`StandardMaterial`] and all custom
/// `ExtendedMaterial<StandardMaterial, Bindless<...>>` pipelines so mip
/// streaming can mark materials modified after an image resize.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MaterialAssetRef {
    Standard(AssetId<StandardMaterial>),
    Uber(AssetId<crate::uber::UberMaterial>),
    UberHueable(AssetId<crate::uber_hueable::UberHueableMaterial>),
    Vegetation(AssetId<crate::vegetation::VegetationMaterial>),
    Glass(AssetId<crate::glass::GlassMaterial>),
    Ice(AssetId<crate::ice::IceMaterial>),
    Waterfall(AssetId<crate::waterfall::WaterfallMaterial>),
    Flat(AssetId<crate::flat::FlatMaterial>),
    Skydome(AssetId<crate::skydome::SkydomeMaterial>),
    OpacityFade(AssetId<crate::opacity_fade::OpacityFadeMaterial>),
    Water(AssetId<crate::water::WaterMaterial>),
    TerrainSplat(AssetId<crate::terrain_splat::TerrainSplatMaterial>),
    HmsTerrain(AssetId<crate::terrain_hms::HmsTerrainMaterial>),
    AnimatedUv(AssetId<crate::animated_uv::AnimatedUvMaterial>),
    AnimatedFlipbook(AssetId<crate::animated_flipbook::AnimatedFlipbookMaterial>),
    AnimatedVfx(AssetId<crate::animated_vfx::AnimatedVfxMaterial>),
    Skin(AssetId<crate::skin::SkinMaterial>),
    Hair(AssetId<crate::hair::HairMaterial>),
    Eye(AssetId<crate::eye::EyeMaterial>),
    Garment(AssetId<crate::garment::GarmentMaterial>),
    GarmentScrolling(AssetId<crate::garment_scrolling::GarmentScrollingMaterial>),
    Creature(AssetId<crate::creature::CreatureMaterial>),
    AtlasChar(AssetId<crate::atlas_char::AtlasCharMaterial>),
    ForceGhost(AssetId<crate::force_ghost::ForceGhostMaterial>),
}

fn push_standard_image_refs(
    std_mat: &StandardMaterial,
    mat_ref: MaterialAssetRef,
    out: &mut HashMap<AssetId<Image>, Vec<MaterialAssetRef>>,
) {
    for tex in [
        std_mat.base_color_texture.as_ref(),
        std_mat.normal_map_texture.as_ref(),
        std_mat.metallic_roughness_texture.as_ref(),
        std_mat.emissive_texture.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        out.entry(tex.id()).or_default().push(mat_ref);
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct RebindWorldMaterials<'w> {
    pub standard: Option<ResMut<'w, Assets<StandardMaterial>>>,
    pub uber: Option<ResMut<'w, Assets<crate::uber::UberMaterial>>>,
    pub uber_hueable: Option<ResMut<'w, Assets<crate::uber_hueable::UberHueableMaterial>>>,
    pub vegetation: Option<ResMut<'w, Assets<crate::vegetation::VegetationMaterial>>>,
    pub glass: Option<ResMut<'w, Assets<crate::glass::GlassMaterial>>>,
    pub ice: Option<ResMut<'w, Assets<crate::ice::IceMaterial>>>,
    pub waterfall: Option<ResMut<'w, Assets<crate::waterfall::WaterfallMaterial>>>,
    pub flat: Option<ResMut<'w, Assets<crate::flat::FlatMaterial>>>,
    pub skydome: Option<ResMut<'w, Assets<crate::skydome::SkydomeMaterial>>>,
    pub opacity_fade: Option<ResMut<'w, Assets<crate::opacity_fade::OpacityFadeMaterial>>>,
    pub water: Option<ResMut<'w, Assets<crate::water::WaterMaterial>>>,
    pub terrain_splat: Option<ResMut<'w, Assets<crate::terrain_splat::TerrainSplatMaterial>>>,
    pub hms_terrain: Option<ResMut<'w, Assets<crate::terrain_hms::HmsTerrainMaterial>>>,
    pub animated_uv: Option<ResMut<'w, Assets<crate::animated_uv::AnimatedUvMaterial>>>,
    pub animated_flipbook:
        Option<ResMut<'w, Assets<crate::animated_flipbook::AnimatedFlipbookMaterial>>>,
    pub animated_vfx: Option<ResMut<'w, Assets<crate::animated_vfx::AnimatedVfxMaterial>>>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct RebindCharMaterials<'w> {
    pub skin: Option<ResMut<'w, Assets<crate::skin::SkinMaterial>>>,
    pub hair: Option<ResMut<'w, Assets<crate::hair::HairMaterial>>>,
    pub eye: Option<ResMut<'w, Assets<crate::eye::EyeMaterial>>>,
    pub garment: Option<ResMut<'w, Assets<crate::garment::GarmentMaterial>>>,
    pub garment_scrolling:
        Option<ResMut<'w, Assets<crate::garment_scrolling::GarmentScrollingMaterial>>>,
    pub creature: Option<ResMut<'w, Assets<crate::creature::CreatureMaterial>>>,
    pub atlas_char: Option<ResMut<'w, Assets<crate::atlas_char::AtlasCharMaterial>>>,
    pub force_ghost: Option<ResMut<'w, Assets<crate::force_ghost::ForceGhostMaterial>>>,
}

/// System parameter giving mip streaming access to every 3D material asset
/// store (both [`StandardMaterial`] and all `Bindless` extended materials)
/// so materials referencing resized images can be marked changed.
#[derive(bevy::ecs::system::SystemParam)]
pub struct RebindMaterials<'w> {
    pub world: RebindWorldMaterials<'w>,
    pub chars: RebindCharMaterials<'w>,
}

impl<'w> RebindMaterials<'w> {
    /// Populates `out` with a map from each referenced [`AssetId<Image>`] to
    /// all materials currently binding it.
    pub fn collect_image_materials(
        &self,
        out: &mut HashMap<AssetId<Image>, Vec<MaterialAssetRef>>,
    ) {
        out.clear();
        if let Some(assets) = self.world.standard.as_deref() {
            for (id, mat) in assets.iter() {
                push_standard_image_refs(mat, MaterialAssetRef::Standard(id), out);
            }
        }
        if let Some(assets) = self.world.uber.as_deref() {
            for (id, mat) in assets.iter() {
                let r = MaterialAssetRef::Uber(id);
                push_standard_image_refs(&mat.base, r, out);
                out.entry(mat.extension.0.env_diffuse.id())
                    .or_default()
                    .push(r);
                out.entry(mat.extension.0.env_normal.id())
                    .or_default()
                    .push(r);
                for tex in mat.extension.0.surface_maps() {
                    out.entry(tex.id()).or_default().push(r);
                }
            }
        }
        if let Some(assets) = self.world.glass.as_deref() {
            for (id, mat) in assets.iter() {
                out.entry(mat.extension.0.gloss_map.id())
                    .or_default()
                    .push(MaterialAssetRef::Glass(id));
            }
        }
        if let Some(assets) = self.world.vegetation.as_deref() {
            for (id, mat) in assets.iter() {
                out.entry(mat.extension.0.gloss_map.id())
                    .or_default()
                    .push(MaterialAssetRef::Vegetation(id));
            }
        }
        if let Some(assets) = self.world.ice.as_deref() {
            for (id, mat) in assets.iter() {
                for tex in [&mat.extension.0.gloss_map, &mat.extension.0.detail_map] {
                    out.entry(tex.id())
                        .or_default()
                        .push(MaterialAssetRef::Ice(id));
                }
            }
        }
        if let Some(assets) = self.world.waterfall.as_deref() {
            for (id, mat) in assets.iter() {
                for tex in [&mat.extension.0.mask_map, &mat.extension.0.ripple_map] {
                    out.entry(tex.id())
                        .or_default()
                        .push(MaterialAssetRef::Waterfall(id));
                }
            }
        }
        macro_rules! scan_ext {
            ($field:expr, $variant:ident) => {
                if let Some(assets) = $field.as_deref() {
                    for (id, mat) in assets.iter() {
                        push_standard_image_refs(&mat.base, MaterialAssetRef::$variant(id), out);
                    }
                }
            };
        }
        scan_ext!(self.world.uber_hueable, UberHueable);
        scan_ext!(self.world.vegetation, Vegetation);
        scan_ext!(self.world.glass, Glass);
        scan_ext!(self.world.ice, Ice);
        scan_ext!(self.world.waterfall, Waterfall);
        scan_ext!(self.world.flat, Flat);
        scan_ext!(self.world.skydome, Skydome);
        scan_ext!(self.world.opacity_fade, OpacityFade);
        scan_ext!(self.world.water, Water);
        scan_ext!(self.world.terrain_splat, TerrainSplat);
        scan_ext!(self.world.hms_terrain, HmsTerrain);
        scan_ext!(self.world.animated_uv, AnimatedUv);
        scan_ext!(self.world.animated_flipbook, AnimatedFlipbook);
        scan_ext!(self.world.animated_vfx, AnimatedVfx);
        scan_ext!(self.chars.skin, Skin);
        scan_ext!(self.chars.hair, Hair);
        scan_ext!(self.chars.eye, Eye);
        scan_ext!(self.chars.garment, Garment);
        scan_ext!(self.chars.garment_scrolling, GarmentScrolling);
        scan_ext!(self.chars.creature, Creature);
        scan_ext!(self.chars.atlas_char, AtlasChar);
        scan_ext!(self.chars.force_ghost, ForceGhost);
    }

    /// Marks `mat_ref` changed in its [`Assets<M>`] store so Bevy re-extracts
    /// it and rebinds any resized [`GpuImage`] handles.
    pub fn mark_changed(&mut self, mat_ref: MaterialAssetRef) -> bool {
        fn touch<A: Asset>(assets: Option<&mut Assets<A>>, id: AssetId<A>) -> bool {
            let Some(assets) = assets else {
                return false;
            };
            if let Some(mut mat) = assets.get_mut(id) {
                let _ = &mut *mat;
                true
            } else {
                false
            }
        }
        match mat_ref {
            MaterialAssetRef::Standard(id) => touch(self.world.standard.as_deref_mut(), id),
            MaterialAssetRef::Uber(id) => touch(self.world.uber.as_deref_mut(), id),
            MaterialAssetRef::UberHueable(id) => touch(self.world.uber_hueable.as_deref_mut(), id),
            MaterialAssetRef::Vegetation(id) => touch(self.world.vegetation.as_deref_mut(), id),
            MaterialAssetRef::Glass(id) => touch(self.world.glass.as_deref_mut(), id),
            MaterialAssetRef::Ice(id) => touch(self.world.ice.as_deref_mut(), id),
            MaterialAssetRef::Waterfall(id) => touch(self.world.waterfall.as_deref_mut(), id),
            MaterialAssetRef::Flat(id) => touch(self.world.flat.as_deref_mut(), id),
            MaterialAssetRef::Skydome(id) => touch(self.world.skydome.as_deref_mut(), id),
            MaterialAssetRef::OpacityFade(id) => touch(self.world.opacity_fade.as_deref_mut(), id),
            MaterialAssetRef::Water(id) => touch(self.world.water.as_deref_mut(), id),
            MaterialAssetRef::TerrainSplat(id) => {
                touch(self.world.terrain_splat.as_deref_mut(), id)
            }
            MaterialAssetRef::HmsTerrain(id) => touch(self.world.hms_terrain.as_deref_mut(), id),
            MaterialAssetRef::AnimatedUv(id) => touch(self.world.animated_uv.as_deref_mut(), id),
            MaterialAssetRef::AnimatedFlipbook(id) => {
                touch(self.world.animated_flipbook.as_deref_mut(), id)
            }
            MaterialAssetRef::AnimatedVfx(id) => touch(self.world.animated_vfx.as_deref_mut(), id),
            MaterialAssetRef::Skin(id) => touch(self.chars.skin.as_deref_mut(), id),
            MaterialAssetRef::Hair(id) => touch(self.chars.hair.as_deref_mut(), id),
            MaterialAssetRef::Eye(id) => touch(self.chars.eye.as_deref_mut(), id),
            MaterialAssetRef::Garment(id) => touch(self.chars.garment.as_deref_mut(), id),
            MaterialAssetRef::GarmentScrolling(id) => {
                touch(self.chars.garment_scrolling.as_deref_mut(), id)
            }
            MaterialAssetRef::Creature(id) => touch(self.chars.creature.as_deref_mut(), id),
            MaterialAssetRef::AtlasChar(id) => touch(self.chars.atlas_char.as_deref_mut(), id),
            MaterialAssetRef::ForceGhost(id) => touch(self.chars.force_ghost.as_deref_mut(), id),
        }
    }
}

/// Decoded pixels as an image. A diffuse is sRGB; the maps a shader reads
/// as numbers (roughness, a normal) are linear. Textures repeat, because a
/// prop's coordinates tile across its surface.
/// The key a dressed material is kept under.
fn material_key(path: &str, max_side: u32, dress: &Dress<'_>) -> String {
    let Dress {
        dye,
        skin,
        skin_palette,
        hair,
        face,
        skin_by_shader,
    } = *dress;
    let face = face.filter(|face| !face.is_empty());
    format!(
        "{max_side}:{}:{dye:?}:{skin:?}:{skin_palette:?}:{hair:?}:{face:?}:{skin_by_shader}",
        path.to_ascii_lowercase()
    )
}

/// A head's skin painted, and its normal map scarred, ahead of the material
/// that wears them: the per-NPC texture work [`Library::at_dressed`] would
/// otherwise do on the main thread (~35 ms a 1024 x 1024 head).
pub struct PreparedSkin {
    key: String,
    base: Option<Image>,
    scarred: Option<Image>,
    /// A `SkinB` head's gloss map recoloured with its skin palette (about
    /// 100 ms a head on the main thread otherwise).
    gloss: Option<Image>,
    /// The material decoded for the CPU, when the one resolved for the GPU
    /// cannot be drawn even with `base` painted ([`needs_cpu_skin`]).
    resolved: Option<Arc<swtor_world::materials::Resolved>>,
    /// The images for the maps that `resolved` alone holds, by the key a
    /// [`Library`] keeps them under.
    images: Vec<((usize, bool), Image)>,
}

/// The [`dressed_key`] of every skin a [`Library`] has built a material for.
/// It keeps those materials, so painting one of these again is wasted.
/// Clones share one list.
#[derive(Clone, Default)]
pub struct BuiltSkins(Arc<Mutex<std::collections::HashSet<String>>>);

impl BuiltSkins {
    pub fn contains(&self, key: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(key)
    }

    fn add(&self, key: String) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(key);
    }
}

/// What a [`Library`] keeps the material `path` under when it is worn in
/// `dress` ([`Library::at_dressed`]).
pub fn dressed_key(path: &str, dress: &Dress<'_>) -> String {
    material_key(path, HEAD_MAX_SIDE, dress)
}

/// A skin's decoded material for a worker to paint, and the form the main
/// thread will find when that is another one, resolved for the GPU. Both are
/// kept in `inner`, so a skin asked for again is not decoded again. `None`
/// when `path` wears no skin in `dress`, or when the shader paints it from
/// the GPU palette and no worker has to.
fn skin_to_paint(
    inner: &mut swtor_world::materials::Library,
    install: &dyn swtor_world::materials::Files,
    path: &str,
    dress: &Dress<'_>,
) -> Option<(
    Arc<swtor_world::materials::Resolved>,
    Option<Arc<swtor_world::materials::Resolved>>,
)> {
    use swtor_world::materials::{Maps, ShaderKind};
    if dress.skin_palette.is_none() && dress.skin.is_none() {
        return None;
    }
    let (dye, hair) = (dress.dye, dress.hair);
    let made = inner.capped_maps_dyed_hair(install, path, HEAD_MAX_SIDE, Maps::All, dye, hair)?;
    let use_skin = made.takes_skin
        && (made.shader == ShaderKind::Skin
            || (!dress.skin_by_shader
                && !matches!(made.shader, ShaderKind::Hair | ShaderKind::Eye)));
    if !use_skin {
        return None;
    }
    if !made.has_gpu_maps() {
        return Some((made, None));
    }
    if !needs_cpu_skin(&made, dress, false) {
        return None;
    }
    let decoded = inner.cpu_maps_dyed_hair(install, path, HEAD_MAX_SIDE, Maps::All, dye, hair)?;
    Some((decoded, Some(made)))
}

/// Has `inner` hold the pixels [`prepare_skin`] will paint for `path` in
/// `dress`, and answers whether there are any to paint.
pub fn decode_skin(
    inner: &mut swtor_world::materials::Library,
    install: &dyn swtor_world::materials::Files,
    path: &str,
    dress: &Dress<'_>,
) -> bool {
    skin_to_paint(inner, install, path, dress).is_some()
}

/// What [`Library::at_dressed`] paints for `path` in `dress`, done with a
/// worker's own library: `None` when the material wears no skin, or wears one
/// that the shader paints.
pub fn prepare_skin(
    inner: &mut swtor_world::materials::Library,
    install: &dyn swtor_world::materials::Files,
    path: &str,
    dress: Dress<'_>,
) -> Option<PreparedSkin> {
    let max_side = HEAD_MAX_SIDE;
    let face = dress.face.filter(|face| !face.is_empty());
    let (resolved, for_gpu) = skin_to_paint(inner, install, path, &dress)?;
    let is_hair = resolved.shader == swtor_world::materials::ShaderKind::Hair;
    let is_skin = resolved.shader == swtor_world::materials::ShaderKind::Skin;
    let is_eye = resolved.shader == swtor_world::materials::ShaderKind::Eye;
    let base = resolved.diffuse.as_ref().map(|diffuse| {
        let tinted = if let Some(pal) = dress.skin_palette {
            resolved.skin_painted_palette(diffuse, pal)
        } else if let Some(colour) = dress.skin {
            resolved.skin_painted(diffuse, colour)
        } else {
            (**diffuse).clone()
        };
        match face {
            Some(face) => {
                let mut layer = |p: &Option<String>| {
                    p.as_deref()
                        .and_then(|p| inner.texture(install, p, max_side))
                };
                let complexion = layer(&face.complexion);
                let cosmetics = layer(&face.cosmetics);
                let scar = layer(&face.scar);
                let facepaint = layer(&face.facepaint);
                swtor_world::materials::painted_face(
                    &tinted,
                    complexion.as_deref(),
                    cosmetics.as_deref(),
                    scar.as_deref(),
                    facepaint.as_deref(),
                    resolved.character.flush_tone,
                )
            }
            None => tinted,
        }
    });
    let scarred = face
        .and_then(|f| f.scar.as_deref())
        .filter(|_| !is_hair && !is_eye)
        .and_then(|scar| {
            let normal = inner.decoded_normal(install, &resolved)?;
            let scar = inner.texture(install, scar, max_side)?;
            Some(swtor_world::materials::scarred_normal(&normal, &scar))
        });
    let gloss = dress
        .skin_palette
        .filter(|_| is_skin)
        .and_then(|pal| resolved.skin_gloss_palette(pal))
        .map(|d| {
            build_image_with_usages(
                &d,
                true,
                MipPolicy::CharacterGloss,
                RenderAssetUsages::RENDER_WORLD,
            )
        });
    // The look's own library already brings the maps both forms share, and
    // `base` replaces the colour map.
    let handed_over = for_gpu.filter(|made| needs_cpu_skin(made, &dress, base.is_some()));
    let images = handed_over.as_ref().map_or_else(Vec::new, |made| {
        let brought = swtor_world::materials::drawn_maps(made);
        let mut maps = maps_to_build(&resolved);
        maps.retain(|(map, ..)| {
            !brought.iter().any(|(other, _)| Arc::ptr_eq(map, other))
                && !resolved
                    .diffuse
                    .as_ref()
                    .is_some_and(|d| Arc::ptr_eq(map, d))
        });
        prebuild_images_on(&maps, tor_vfs::priority::workers())
    });
    Some(PreparedSkin {
        resolved: handed_over.map(|_| Arc::clone(&resolved)),
        images,
        key: material_key(path, max_side, &dress),
        base: base.map(|d| {
            build_image_with_usages(
                &d,
                true,
                MipPolicy::CharacterColor,
                RenderAssetUsages::RENDER_WORLD,
            )
        }),
        scarred: scarred.map(|d| {
            build_image_with_usages(&d, true, MipPolicy::Normal, RenderAssetUsages::RENDER_WORLD)
        }),
        gloss,
    })
}

/// The sampler a texture's `.tex` names, in Bevy's terms. A texture with no
/// `.tex` beside it repeats and filters linearly on both axes, which is what
/// every texture did before.
fn sampler_descriptor(spec: Option<SamplerSpec>, max_aniso: u16) -> ImageSamplerDescriptor {
    let spec = spec.unwrap_or_default();
    let address = |address: Address| match address {
        Address::Repeat => ImageAddressMode::Repeat,
        Address::Clamp => ImageAddressMode::ClampToEdge,
        Address::Mirror => ImageAddressMode::MirrorRepeat,
    };
    let filter = |filter: Filter| match filter {
        Filter::Nearest => ImageFilterMode::Nearest,
        Filter::Linear => ImageFilterMode::Linear,
    };
    let mipmap_filter = match spec.mip {
        Mip::None | Mip::Nearest => ImageFilterMode::Nearest,
        Mip::Linear => ImageFilterMode::Linear,
    };
    let all_linear =
        spec.mag == Filter::Linear && spec.min == Filter::Linear && spec.mip == Mip::Linear;
    ImageSamplerDescriptor {
        address_mode_u: address(spec.u),
        address_mode_v: address(spec.v),
        address_mode_w: address(spec.w),
        mag_filter: filter(spec.mag),
        min_filter: filter(spec.min),
        mipmap_filter,
        // A file that names no mips samples the top level alone.
        lod_max_clamp: if spec.mip == Mip::None { 0.0 } else { 32.0 },
        // Surfaces seen at a slant (leaf cards, floors, walls) keep their
        // detail instead of taking a blurred level. Only allowed when every
        // filter is linear.
        anisotropy_clamp: if all_linear { max_aniso } else { 1 },
        ..default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MipPolicy {
    /// World or prop diffuse texture: allows cutout alpha coverage boosting.
    WorldColor,
    /// Character diffuse texture: no cutout alpha coverage boost.
    CharacterColor,
    /// Character gloss map (`_s.dds`): BC3-compressed linear data.
    CharacterGloss,
    /// Non-color packed linear data (rotation maps, roughness/metallic, masks):
    /// plain box mips kept uncompressed `Rgba8Unorm` to avoid RGB565 bleed.
    LinearData,
    /// Tangent-space RGB normal map: renormalizes each CPU mip level.
    Normal,
}

impl MipPolicy {
    fn max_anisotropy(self) -> u16 {
        match self {
            Self::WorldColor | Self::CharacterColor => 16,
            Self::CharacterGloss | Self::LinearData | Self::Normal => 8,
        }
    }
}

#[inline]
fn mix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[inline]
fn hash_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    h = mix64(h ^ (bytes.len() as u64));
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        h = (h ^ word)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29);
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut tail = 0u64;
        for (i, &b) in rem.iter().enumerate() {
            tail |= u64::from(b) << (i * 8);
        }
        h = (h ^ tail)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29);
    }
    mix64(h)
}

#[inline]
fn fold_usize(h: u64) -> usize {
    #[cfg(target_pointer_width = "64")]
    {
        h as usize
    }
    #[cfg(not(target_pointer_width = "64"))]
    {
        (h ^ (h >> 32)) as usize
    }
}

fn memoized_arc_key<T>(
    cache: &OnceLock<Mutex<HashMap<usize, (Weak<T>, usize)>>>,
    arc: &Arc<T>,
    compute: impl FnOnce(&T) -> usize,
) -> usize {
    let ptr = Arc::as_ptr(arc) as usize;
    let map = cache.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map.lock()
        && let Some((weak, key)) = guard.get(&ptr)
        && weak.strong_count() > 0
        && weak.as_ptr() as usize == ptr
    {
        return *key;
    }
    let key = compute(arc.as_ref());
    if let Ok(mut guard) = map.lock() {
        if guard.len() > 8192 {
            guard.retain(|_, (weak, _)| weak.strong_count() > 0);
        }
        guard.insert(ptr, (Arc::downgrade(arc), key));
    }
    key
}

fn hash_decoded(decoded: &Decoded) -> usize {
    let mut h = mix64((u64::from(decoded.width) << 32) | u64::from(decoded.height));
    h = mix64(h ^ (decoded.mips.len() as u64));
    h = hash_bytes(h, &decoded.rgba);
    for mip in &decoded.mips {
        h = hash_bytes(h, mip);
    }
    fold_usize(h)
}

/// Deterministic content identity key for a [`Decoded`] texture, memoized per
/// live `Arc` allocation so freed and reused allocations never alias.
fn decoded_key(decoded: &Arc<Decoded>) -> usize {
    static CACHE: OnceLock<Mutex<HashMap<usize, (Weak<Decoded>, usize)>>> = OnceLock::new();
    memoized_arc_key(&CACHE, decoded, hash_decoded)
}

fn hash_gpu_texture(tex: &fmt_swtor::dds::GpuTexture) -> usize {
    let fmt_tag = match tex.format {
        fmt_swtor::dds::GpuFormat::Bc1 => 1u64,
        fmt_swtor::dds::GpuFormat::Bc2 => 2u64,
        fmt_swtor::dds::GpuFormat::Bc3 => 3u64,
        fmt_swtor::dds::GpuFormat::Bc4 => 4u64,
        fmt_swtor::dds::GpuFormat::Bc5 => 5u64,
        fmt_swtor::dds::GpuFormat::Bc7 => 7u64,
    };
    let mut h = mix64((u64::from(tex.width) << 32) | u64::from(tex.height));
    h = mix64(h ^ (u64::from(tex.mip_count) << 8) ^ fmt_tag);
    h = hash_bytes(h, &tex.data);
    fold_usize(h)
}

/// Deterministic content identity key for a [`fmt_swtor::dds::GpuTexture`],
/// memoized per live `Arc` allocation so freed and reused allocations never
/// alias.
fn gpu_texture_key(tex: &Arc<fmt_swtor::dds::GpuTexture>) -> usize {
    static CACHE: OnceLock<Mutex<HashMap<usize, (Weak<fmt_swtor::dds::GpuTexture>, usize)>>> =
        OnceLock::new();
    memoized_arc_key(&CACHE, tex, hash_gpu_texture)
}

fn into_image_with_usages(
    decoded: Decoded,
    images: &mut Assets<Image>,
    linear: bool,
    policy: MipPolicy,
    sampler: Option<SamplerSpec>,
    usages: RenderAssetUsages,
) -> Handle<Image> {
    add_image(
        build_image_with_usages(&decoded, linear, policy, usages),
        images,
        sampler,
    )
}

/// The images for every decoded map `libraries` hold, by the key [`Library`]
/// keeps images under. This is a worker's share of an NPC's texture work, so
/// the main thread only adds them. The images are shared between as many
/// threads as a loading job may use ([`tor_vfs::priority::workers`]). Maps of
/// the same content get one image.
pub fn prebuild_images<'l>(
    libraries: impl IntoIterator<Item = &'l swtor_world::materials::Library>,
) -> Vec<((usize, bool), Image)> {
    let maps: Vec<_> = libraries
        .into_iter()
        .flat_map(|library| library.resolved_materials())
        .flat_map(maps_to_build)
        .collect();
    prebuild_images_on(&maps, tor_vfs::priority::workers())
}

/// A decoded map, whether it holds numbers and not colour, and how its image
/// is built.
type MapToBuild = (Arc<Decoded>, bool, MipPolicy);

/// Every decoded map `made` is drawn with, to be built ahead of time.
///
/// A normal map is compressed here, as it is when the main thread builds it.
/// It then takes a quarter of the memory, and a quarter of the time on its way
/// to the GPU. Every part of a person has a normal map. Most of the other maps
/// of a part stay as compressed as they are in the game's files.
///
/// The other decoded maps are not compressed. A colour map that had to be
/// decoded, such as one of hair with cut-out strands, would lose some of its
/// colour if it were compressed again.
fn maps_to_build(made: &Arc<swtor_world::materials::Resolved>) -> Vec<MapToBuild> {
    let is_normal = |map: &Arc<Decoded>| {
        made.normal
            .as_ref()
            .is_some_and(|normal| Arc::ptr_eq(normal, map))
    };
    swtor_world::materials::drawn_maps(made)
        .into_iter()
        .map(|(map, linear)| {
            let policy = if is_normal(&map) {
                MipPolicy::Normal
            } else if linear {
                MipPolicy::LinearData
            } else {
                MipPolicy::WorldColor
            };
            (map, linear, policy)
        })
        .collect()
}

/// [`prebuild_images`] for `maps` on `workers` threads. The images keep the
/// order of the maps.
fn prebuild_images_on(maps: &[MapToBuild], workers: usize) -> Vec<((usize, bool), Image)> {
    let mut seen = std::collections::HashSet::new();
    let wanted: Vec<((usize, bool), &Arc<Decoded>, MipPolicy)> = maps
        .iter()
        .map(|(map, linear, policy)| ((decoded_key(map), *linear), map, *policy))
        .filter(|(key, ..)| seen.insert(*key))
        .collect();
    let build = |&(key, map, policy): &((usize, bool), &Arc<Decoded>, MipPolicy)| {
        let image = build_image_with_usages(map, key.1, policy, RenderAssetUsages::RENDER_WORLD);
        (key, image)
    };
    let workers = workers.min(wanted.len());
    if workers <= 1 {
        return wanted.iter().map(build).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let prio = tor_vfs::priority::Inherit::here();
    let mut made: Vec<(usize, ((usize, bool), Image))> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    tor_vfs::priority::inherit(prio);
                    let mut mine = Vec::new();
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(map) = wanted.get(at) else {
                            break mine;
                        };
                        mine.push((at, build(map)));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    made.sort_unstable_by_key(|(at, _)| *at);
    made.into_iter().map(|(_, image)| image).collect()
}

/// True when `path` belongs to a weapon, character prop, or equippable item
/// that Force Ghost or Stealth may need a raw `_s` gloss mask for. Static world
/// architecture and environment props return false so their uncompressed RGBA8
/// gloss buffers are not retained in RAM.
fn is_equippable_gloss_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("/dynamic/")
        || lower.contains("wpn_")
        || lower.contains("weapon")
        || lower.contains("saber")
        || lower.contains("blaster")
        || lower.contains("rifle")
        || lower.contains("cannon")
        || lower.contains("vibro")
        || lower.contains("staff")
        || lower.contains("shield")
}

/// `image` with its sampler, added to the image assets.
fn add_image(
    image: Image,
    images: &mut Assets<Image>,
    sampler: Option<SamplerSpec>,
) -> Handle<Image> {
    add_image_aniso(image, images, sampler, crate::capped_anisotropy(16))
}

/// A world material's raw `_s` gloss map as a GPU image: linear data with its
/// full mip chain and the default repeating sampler, the same image the
/// material builder used to make for it.
pub(crate) fn gloss_image(decoded: &Decoded, images: &mut Assets<Image>) -> Handle<Image> {
    let policy = MipPolicy::LinearData;
    add_image_aniso(
        build_image_with_usages(decoded, true, policy, RenderAssetUsages::RENDER_WORLD),
        images,
        None,
        crate::capped_anisotropy(policy.max_anisotropy()),
    )
}

fn image_bytes(image: &Image) -> usize {
    image.data.as_ref().map_or(0, Vec::len)
}

fn add_image_aniso(
    mut image: Image,
    images: &mut Assets<Image>,
    sampler: Option<SamplerSpec>,
    max_aniso: u16,
) -> Handle<Image> {
    image.sampler = ImageSampler::Descriptor(sampler_descriptor(sampler, max_aniso));
    images.add(image)
}

/// A texture's image with its full mip chain, without a sampler.
#[cfg(test)]
fn build_image_with_policy(decoded: &Decoded, linear: bool, policy: MipPolicy) -> Image {
    build_image_with_usages(decoded, linear, policy, RenderAssetUsages::default())
}

/// Encodes a 4x4 block of single-channel `u8` values into an 8-byte BC4 block
/// using O(1) integer quantization and the BC4 index lookup table.
pub fn encode_bc4_block(values: &[u8; 16]) -> [u8; 8] {
    let mut min_v = 255u8;
    let mut max_v = 0u8;
    for &v in values {
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let mut out = [0u8; 8];
    out[0] = max_v;
    out[1] = min_v;
    if max_v == min_v {
        return out;
    }
    // Ascending quantization bucket (0 = min_v .. 7 = max_v) to BC4 index.
    const LUT: [u64; 8] = [1, 7, 6, 5, 4, 3, 2, 0];
    let a1 = u32::from(min_v);
    let range = u32::from(max_v - min_v);
    let half = range >> 1;
    let mut bits = 0u64;
    for (i, &v) in values.iter().enumerate() {
        let q = ((u32::from(v) - a1) * 7 + half) / range;
        bits |= LUT[q as usize] << (3 * i);
    }
    out[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

/// Encodes an RGBA8 mip chain into a `Bc5RgUnorm` mip chain (R -> BC4 block 0,
/// G -> BC4 block 1) so normal maps use 4x less VRAM.
pub fn encode_rgba_mips_to_bc5(width: u32, height: u32, levels: u32, rgba_mips: &[u8]) -> Vec<u8> {
    let mut total_bytes = 0usize;
    let (mut tw, mut th) = (width.max(1), height.max(1));
    for _ in 0..levels {
        total_bytes += tw.div_ceil(4) as usize * th.div_ceil(4) as usize * 16;
        tw = (tw / 2).max(1);
        th = (th / 2).max(1);
    }
    let mut out = Vec::with_capacity(total_bytes);
    let mut offset = 0usize;
    let mut mw = width.max(1);
    let mut mh = height.max(1);
    for _ in 0..levels {
        let level_bytes = (mw as usize) * (mh as usize) * 4;
        let level = &rgba_mips[offset..offset + level_bytes];
        let bx_count = mw.div_ceil(4) as usize;
        let by_count = mh.div_ceil(4) as usize;
        for by in 0..by_count {
            for bx in 0..bx_count {
                let mut rx = [0u8; 16];
                let mut gy = [0u8; 16];
                for py in 0..4usize {
                    let y = (by * 4 + py).min(mh as usize - 1);
                    for px in 0..4usize {
                        let x = (bx * 4 + px).min(mw as usize - 1);
                        let p = (y * mw as usize + x) * 4;
                        let idx = py * 4 + px;
                        rx[idx] = level[p];
                        gy[idx] = level[p + 1];
                    }
                }
                out.extend_from_slice(&encode_bc4_block(&rx));
                out.extend_from_slice(&encode_bc4_block(&gy));
            }
        }
        offset += level_bytes;
        mw = (mw / 2).max(1);
        mh = (mh / 2).max(1);
    }
    out
}

pub fn build_image_with_usages(
    decoded: &Decoded,
    linear: bool,
    policy: MipPolicy,
    usages: RenderAssetUsages,
) -> Image {
    let (rgba_data, levels) = if !decoded.mips.is_empty() {
        decoded.mip_chain_bytes()
    } else {
        match policy {
            MipPolicy::Normal => {
                crate::mips::chain_normal(decoded.width, decoded.height, &decoded.rgba)
            }
            MipPolicy::WorldColor => {
                let keep = crate::mips::is_cutout(&decoded.rgba);
                crate::mips::chain(decoded.width, decoded.height, &decoded.rgba, keep)
            }
            MipPolicy::CharacterColor | MipPolicy::CharacterGloss | MipPolicy::LinearData => {
                crate::mips::chain(decoded.width, decoded.height, &decoded.rgba, false)
            }
        }
    };
    let (data, format) = if policy == MipPolicy::Normal
        && decoded.width >= 4
        && decoded.height >= 4
        && decoded.width.is_multiple_of(4)
        && decoded.height.is_multiple_of(4)
    {
        (
            encode_rgba_mips_to_bc5(decoded.width, decoded.height, levels, &rgba_data),
            TextureFormat::Bc5RgUnorm,
        )
    } else if matches!(
        policy,
        MipPolicy::CharacterColor | MipPolicy::CharacterGloss
    ) && decoded.width >= 4
        && decoded.height >= 4
        && decoded.width.is_multiple_of(4)
        && decoded.height.is_multiple_of(4)
    {
        let has_alpha =
            policy == MipPolicy::CharacterGloss || rgba_data.chunks_exact(4).any(|px| px[3] < 255);
        if has_alpha {
            (
                crate::atlas_char::baker::encode_rgba_mips_to_bc3(
                    decoded.width,
                    decoded.height,
                    levels,
                    &rgba_data,
                ),
                if linear {
                    TextureFormat::Bc3RgbaUnorm
                } else {
                    TextureFormat::Bc3RgbaUnormSrgb
                },
            )
        } else {
            (
                crate::atlas_char::baker::encode_rgba_mips_to_bc1(
                    decoded.width,
                    decoded.height,
                    levels,
                    &rgba_data,
                ),
                if linear {
                    TextureFormat::Bc1RgbaUnorm
                } else {
                    TextureFormat::Bc1RgbaUnormSrgb
                },
            )
        }
    } else if linear {
        (rgba_data, TextureFormat::Rgba8Unorm)
    } else {
        (rgba_data, TextureFormat::Rgba8UnormSrgb)
    };

    crate::mips::image(
        Extent3d {
            width: decoded.width,
            height: decoded.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        format,
        usages,
        levels,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::materials::CharacterParams;

    /// A material and its maps held in memory.
    struct MemoryFiles(HashMap<String, Vec<u8>>);

    impl swtor_world::materials::Files for MemoryFiles {
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
            self.0.get(path).map(|bytes| Ok(bytes.clone()))
        }
    }

    /// A 4 x 4 pure red texture: `DXT5` when `compressed`, 32-bit otherwise.
    fn red_dds(compressed: bool) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4] = 124;
        bytes[12] = 4;
        bytes[16] = 4;
        bytes[76] = 32;
        if compressed {
            bytes[80] = 4;
            bytes[84..88].copy_from_slice(b"DXT5");
            bytes.extend([255, 255, 0, 0, 0, 0, 0, 0, 0, 0xF8, 0, 0xF8, 0, 0, 0, 0]);
        } else {
            bytes[88] = 32;
            for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
                .iter()
                .enumerate()
            {
                bytes[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
            }
            bytes.extend([0, 0, 255, 255].repeat(16));
        }
        bytes
    }

    /// A character material and its maps, with the colour and gloss maps
    /// compressed or not.
    fn character_files(derived: &str, compressed: bool) -> MemoryFiles {
        let input = |name: &str, kind: &str, value: &str| {
            format!(
                "<input><semantic>{name}</semantic><type>{kind}</type><value>{value}</value></input>"
            )
        };
        let mat = [
            format!(
                "<Material><Name>t</Name><Derived>{derived}</Derived><AlphaMode>None</AlphaMode>"
            ),
            input("DiffuseMap", "texture", r"\art\c_d"),
            input("GlossMap", "texture", r"\art\c_s"),
            input("PaletteMap", "texture", r"\art\c_h"),
            input("PaletteMaskMap", "texture", r"\art\c_m"),
            input("palette1", "vector4", "0.35,0.6,0.2,1.0"),
            "</Material>".to_string(),
        ]
        .concat();
        MemoryFiles(HashMap::from([
            ("resources/art/t.mat".to_string(), mat.into_bytes()),
            ("resources/art/c_d.dds".to_string(), red_dds(compressed)),
            ("resources/art/c_s.dds".to_string(), red_dds(compressed)),
            ("resources/art/c_h.dds".to_string(), red_dds(true)),
            ("resources/art/c_m.dds".to_string(), red_dds(true)),
        ]))
    }

    /// That material resolved for the GPU.
    fn resolved_for_gpu(
        derived: &str,
        compressed: bool,
    ) -> std::sync::Arc<swtor_world::materials::Resolved> {
        let files = character_files(derived, compressed);
        let mut library = swtor_world::materials::Library::default();
        library.set_prefer_gpu_textures(true);
        let made = library.named(&files, r"\art\t").expect("the material");
        assert!(made.gpu_palettes.is_some());
        made
    }

    /// An unlit picture is drawn by the shader that keeps it out of the bloom,
    /// and a lit surface is not.
    #[test]
    fn a_plain_picture_does_not_go_to_bevys_shader() {
        let numbers = |derived: &str, mode: &str| {
            let mut files = character_files(derived, true);
            let mat = files.0.get_mut("resources/art/t.mat").unwrap();
            *mat = String::from_utf8(mat.clone())
                .unwrap()
                .replace("<AlphaMode>None<", &format!("<AlphaMode>{mode}<"))
                .into_bytes();
            let mut library = swtor_world::materials::Library::default();
            let made = library.named(&files, r"\art\t").expect("the material");
            plain_picture_numbers(&made)
        };
        for derived in ["NoShadeTex", "DiffuseFlat", "DiffuseFlatHueable"] {
            let made = numbers(derived, "Full").expect(derived);
            assert_eq!(made[0], Vec4::ONE, "{derived}: its colour is unchanged");
            // No cut, the whole picture, no bloom and no limit on its cover.
            assert_eq!(made[1], Vec4::new(0.0, 1.0, 0.0, 1.0), "{derived}");
            // A solid one has the shader already.
            assert_eq!(numbers(derived, "None"), None, "{derived}");
        }
        assert_eq!(numbers("Uber", "None"), None);
    }

    #[test]
    fn a_decal_is_sorted_by_its_distance_alone() {
        use bevy::core_pipeline::core_3d::TransparentSortingInfo3d;
        let after = |bias| {
            let mut info = TransparentSortingInfo3d::Sorted {
                mesh_center: Vec3::ZERO,
                depth_bias: bias,
            };
            drop_decal_bias(&mut info);
            match info {
                TransparentSortingInfo3d::Sorted { depth_bias, .. } => depth_bias,
                TransparentSortingInfo3d::AlwaysOnTop => f32::NAN,
            }
        };
        assert_eq!(after(DECAL_DEPTH_BIAS), 0.0);
        // Target rings and particles keep the order they ask for.
        assert_eq!(after(40.0), 40.0);
        assert_eq!(after(-1.0), -1.0);
    }

    /// Installed materials reach the renderer with the decal's bias and the
    /// small shader that draws them.
    #[test]
    fn installed_decals_and_flat_materials_reach_the_renderer() {
        use crate::world_surface::flat_kind;
        use swtor_world::materials::FlatKind;
        let Some(root) = Install::find() else {
            return;
        };
        let install = Install::open(&root).expect("open the install");
        let mut library = Library::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        for (name, bias, kind) in [
            (
                "all_item_city_corner_stain",
                DECAL_DEPTH_BIAS,
                Some(FlatKind::Fogged),
            ),
            ("all_item_factory_decal_orange", DECAL_DEPTH_BIAS, None),
            ("nar_item_signage_trims", 0.0, Some(FlatKind::Emissive)),
            ("ond_arch_fake_interior_01", 0.0, Some(FlatKind::Parallax)),
            (
                "air_compressor_screen_ticker",
                0.0,
                Some(FlatKind::Transition),
            ),
            ("cloud_plane_01", 0.0, Some(FlatKind::Cloud)),
        ] {
            let made = library
                .named(&install, name, &mut materials, &mut images)
                .expect(name);
            assert_eq!(flat_kind(made.id()), kind, "{name}");
            let made = materials.get(&made).expect(name);
            assert_eq!(made.depth_bias, bias, "{name}");
        }
    }

    #[test]
    fn a_raw_map_is_recoloured_on_the_gpu_whether_compressed_or_not() {
        for compressed in [true, false] {
            let made = resolved_for_gpu("Garment", compressed);
            assert_eq!(made.diffuse_gpu.is_some(), compressed);
            assert_eq!(gpu_palette_flags(&made, false, false, 6), 7);
            assert_eq!(gpu_palette_flags(&made, true, false, 6), 6);
            assert_eq!(gpu_palette_flags(&made, false, true, 6), 1);
        }
    }

    #[test]
    fn skins_the_gpu_palette_cannot_paint_are_resolved_for_the_cpu() {
        let bare = Dress {
            dye: None,
            skin: None,
            skin_palette: None,
            hair: None,
            face: None,
            skin_by_shader: false,
        };
        let palette = Dress {
            skin_palette: Some(fmt_swtor::mat::SurfacePalette::default()),
            ..bare
        };
        let colour = Dress {
            skin: Some([63, 106, 109]),
            ..bare
        };
        let layers = FaceLayers {
            complexion: Some("resources/art/face.dds".to_string()),
            ..FaceLayers::default()
        };
        let face = Dress {
            face: Some(&layers),
            ..palette
        };
        let skin = resolved_for_gpu("SkinB", true);
        assert!(!needs_cpu_skin(&skin, &bare, false));
        assert!(!needs_cpu_skin(&skin, &palette, false));
        assert!(needs_cpu_skin(&skin, &colour, false));
        assert!(needs_cpu_skin(&skin, &face, false));
        assert!(!needs_cpu_skin(&skin, &face, true));

        // A garment worn as skin keeps its own palette.
        let garment = resolved_for_gpu("Garment", true);
        assert!(needs_cpu_skin(&garment, &palette, false));
        assert!(!needs_cpu_skin(&garment, &bare, false));
    }

    #[test]
    fn every_gpu_map_of_a_character_is_built_ahead_under_the_key_it_is_asked_by() {
        for derived in ["Garment", "GarmentScrolling", "HairC", "SkinB"] {
            let mut files = character_files(derived, true);
            // The unused colour indices of the one block tell the maps apart.
            for (at, map) in ["c_d", "c_s", "c_h", "c_m"].iter().enumerate() {
                let bytes = files.0.get_mut(&format!("resources/art/{map}.dds"));
                *bytes.unwrap().last_mut().unwrap() = at as u8;
            }
            let resolve = || {
                let mut library = swtor_world::materials::Library::default();
                library.set_prefer_gpu_textures(true);
                library.named(&files, r"\art\t").expect("the material");
                library
            };
            // Two workers read the same material, and it is built once.
            let workers = [resolve(), resolve()];
            let built = prebuild_gpu_images(&workers);
            let made = workers[0].resolved_materials().next().unwrap();
            let maps = [
                &made.diffuse_gpu,
                &made.gloss_gpu,
                &made.palette_map_gpu,
                &made.palette_mask_gpu,
            ];
            let mut wanted = std::collections::HashSet::new();
            for map in maps {
                let key = (gpu_texture_key(map.as_ref().expect(derived)), true);
                wanted.insert(key);
                assert!(built.iter().any(|(had, _)| *had == key), "{derived}");
            }
            assert_eq!(wanted.len(), 4, "{derived}");
            assert_eq!(built.len(), wanted.len(), "{derived}");
            assert_eq!(prebuild_prop_gpu_images(&workers[0]).len(), built.len());

            // The main thread takes the built image instead of making one.
            let mut library = Library::default();
            library.absorb_gpu_images(built);
            assert!(library.holds_decoded());
            let mut images = Assets::<Image>::default();
            for map in maps.into_iter().flatten() {
                library.gpu_image(map, &mut images, true, None);
            }
            assert!(library.prebuilt_gpu.is_empty(), "{derived}");
        }

        let mut files = character_files("Eye", true);
        files.0.insert(
            "resources/art/t.mat".to_string(),
            b"<Material><Name>t</Name><Derived>Eye</Derived><AlphaMode>None</AlphaMode>\
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\c_d</value></input>\
                <input><semantic>RotationMap1</semantic><type>texture</type><value>\\art\\c_m</value></input>\
                </Material>"
                .to_vec(),
        );
        let mut library = swtor_world::materials::Library::default();
        library.set_prefer_gpu_textures(true);
        let eye = library.named(&files, r"\art\t").expect("the eye");
        let key = (
            gpu_texture_key(eye.raw_rotation_gpu.as_ref().unwrap()),
            true,
        );
        let built = prebuild_gpu_images([&library]);
        assert!(built.iter().any(|(had, _)| *had == key));
    }

    #[test]
    fn a_worker_paints_only_the_skins_the_gpu_palette_cannot() {
        let layers = FaceLayers {
            complexion: Some("resources/art/c_s.dds".to_string()),
            ..FaceLayers::default()
        };
        let hand = Dress {
            dye: None,
            skin: None,
            skin_palette: Some(fmt_swtor::mat::SurfacePalette::default()),
            hair: None,
            face: None,
            skin_by_shader: false,
        };
        let head = Dress {
            face: Some(&layers),
            ..hand
        };
        let path = "resources/art/t.mat";
        let gone = MemoryFiles(HashMap::new());

        let files = character_files("SkinB", true);
        let mut worker = swtor_world::materials::Library::default();
        worker.set_prefer_gpu_textures(true);
        assert!(prepare_skin(&mut worker, &files, path, hand).is_none());
        let painted = prepare_skin(&mut worker, &files, path, head).expect("the head");
        assert!(painted.base.is_some() && painted.gloss.is_some());
        assert!(painted.resolved.is_none() && painted.images.is_empty());
        // The same head in another colour comes from the pixels already held.
        let read = worker.textures_read;
        let mut other = head;
        other.skin_palette.as_mut().unwrap().hue = 0.5;
        assert!(prepare_skin(&mut worker, &gone, path, other).is_some());
        assert_eq!(worker.textures_read, read);

        // A garment worn as skin is drawn from its decoded form, so the
        // worker hands that over with its images.
        let files = character_files("Garment", true);
        let mut worker = swtor_world::materials::Library::default();
        worker.set_prefer_gpu_textures(true);
        let painted = prepare_skin(&mut worker, &files, path, hand).expect("the garment");
        assert!(painted.base.is_some());
        let made = painted.resolved.as_ref().expect("its decoded form");
        assert!(!made.has_gpu_maps());
        let gloss = (decoded_key(made.gloss.as_ref().unwrap()), true);
        assert!(painted.images.iter().any(|(key, _)| *key == gloss));
    }

    #[test]
    fn a_palette_without_numbers_is_sent_as_the_neutral_one() {
        let absent = fmt_swtor::mat::SurfacePalette {
            hue: 0.0,
            saturation: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            ..Default::default()
        };
        assert_eq!(surface_palette_hsbc(&absent), Vec4::new(0.0, 0.5, 0.0, 1.0));
    }

    #[test]
    fn skin_flush_tint_passes_gamma_flush_tone_directly() {
        let params = CharacterParams {
            flesh_brightness: 0.12,
            flush_tone: [0.85, 0.35, 0.25],
            ..CharacterParams::default()
        };
        assert_eq!(skin_flush_tint(&params), Vec3::new(0.85, 0.35, 0.25));
    }

    #[test]
    fn character_color_and_linear_data_upload_as_bc1_bc3() {
        let opaque = Decoded {
            width: 8,
            height: 8,
            rgba: vec![255u8; 8 * 8 * 4],
            mips: Vec::new(),
        };
        let img_bc1 = build_image_with_usages(
            &opaque,
            false,
            MipPolicy::CharacterColor,
            RenderAssetUsages::RENDER_WORLD,
        );
        assert_eq!(
            img_bc1.texture_descriptor.format,
            TextureFormat::Bc1RgbaUnormSrgb
        );

        let img_bc3 = build_image_with_usages(
            &opaque,
            true,
            MipPolicy::CharacterGloss,
            RenderAssetUsages::RENDER_WORLD,
        );
        assert_eq!(
            img_bc3.texture_descriptor.format,
            TextureFormat::Bc3RgbaUnorm
        );

        let img_linear = build_image_with_usages(
            &opaque,
            true,
            MipPolicy::LinearData,
            RenderAssetUsages::RENDER_WORLD,
        );
        assert_eq!(
            img_linear.texture_descriptor.format,
            TextureFormat::Rgba8Unorm
        );
    }

    #[test]
    fn authored_dds_mips_are_uploaded_directly() {
        let decoded = Decoded {
            width: 4,
            height: 4,
            rgba: [10u8, 20, 30, 255].repeat(16),
            mips: vec![[99u8, 88, 77, 255].repeat(4), vec![42, 43, 44, 255]],
        };
        let img = build_image_with_policy(&decoded, true, MipPolicy::CharacterColor);
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc1RgbaUnorm);
        assert_eq!(img.texture_descriptor.mip_level_count, 3);
        let bytes = img.data.as_ref().unwrap();
        assert_eq!(bytes.len(), 3 * 8);

        let raw_img = build_image_with_policy(&decoded, true, MipPolicy::LinearData);
        assert_eq!(raw_img.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(raw_img.texture_descriptor.mip_level_count, 3);
        let raw_bytes = raw_img.data.as_ref().unwrap();
        assert_eq!(&raw_bytes[64..68], &[99, 88, 77, 255]);
        assert_eq!(&raw_bytes[80..84], &[42, 43, 44, 255]);
    }

    #[test]
    fn character_diffuse_disables_cutout_alpha_boost_and_uses_unorm() {
        // 16x16 texture with 1-texel opaque stripes every 8 texels.
        let (w, h) = (16u32, 16u32);
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                rgba[((y * w + x) * 4 + 3) as usize] = if x % 8 == 0 { 255 } else { 0 };
            }
        }
        let decoded = Decoded::new(w, h, rgba);
        let char_img = build_image_with_policy(&decoded, true, MipPolicy::CharacterColor);
        assert_eq!(
            char_img.texture_descriptor.format,
            TextureFormat::Bc3RgbaUnorm
        );
        let world_img = build_image_with_policy(&decoded, false, MipPolicy::WorldColor);
        assert_eq!(
            world_img.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );

        // At mip 2 (4x4), character map uses the unboosted mip chain (~64) whereas world cutout boosts it.
        let mip2_at = ((16 * 16 + 8 * 8) * 4) as usize;
        let (char_mips, _) = crate::mips::chain(w, h, &decoded.rgba, false);
        let char_a = char_mips[mip2_at + 3];
        let world_a = world_img.data.as_ref().unwrap()[mip2_at + 3];
        assert!(
            char_a < 128,
            "character mip alpha should not be boosted: {char_a}"
        );
        assert!(
            world_a > char_a,
            "world cutout mip alpha should be boosted: {world_a} vs {char_a}"
        );
    }

    #[test]
    fn double_sided_hair_and_cloth_disable_backface_culling() {
        let mut cloth = StandardMaterial {
            double_sided: true,
            ..default()
        };
        assert!(cloth.cull_mode.is_some());
        sync_double_sided_cull_mode(&mut cloth);
        assert_eq!(cloth.cull_mode, None);

        let mut hair = StandardMaterial::default();
        hair.double_sided = true;
        sync_double_sided_cull_mode(&mut hair);
        assert_eq!(hair.cull_mode, None);

        let mut single_sided = StandardMaterial::default();
        sync_double_sided_cull_mode(&mut single_sided);
        assert!(single_sided.cull_mode.is_some());

        let mut alpha_blend = StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            ..default()
        };
        sync_double_sided_cull_mode(&mut alpha_blend);
        assert_eq!(alpha_blend.cull_mode, None);

        let mut additive = StandardMaterial {
            alpha_mode: AlphaMode::Add,
            ..default()
        };
        sync_double_sided_cull_mode(&mut additive);
        assert_eq!(additive.cull_mode, None);
    }

    #[test]
    fn a_placed_colour_tints_layered_effects_and_leaves_their_base_white() {
        let mut materials = Assets::<StandardMaterial>::default();
        let tint = [0.5, 0.41, 0.2, 6.0];

        let mat = fmt_swtor::mat::Material::read(
            "<Material><Derived>AnimatedVFX</Derived><AlphaMode>Add</AlphaMode></Material>",
        )
        .expect("parse AnimatedVFX material");
        let vfx = mat.anim_vfx().expect("anim_vfx parsed");
        let base = materials.add(StandardMaterial::default());
        let ext = crate::animated_vfx::AnimatedVfxExt {
            uniform: crate::animated_vfx::AnimatedVfxUniform::from_anim_vfx(
                &vfx, [1.0; 4], None, false,
            ),
            rotation_map1: None,
            layer2: None,
            layer3: None,
            room_ramp: None,
        };
        crate::animated_vfx::register(base.id(), crate::animated_vfx::LayeredVfx { ext });
        let tinted = tinted_effect(&base, tint, &mut materials).expect("a tinted copy");
        let other = tinted_effect(&base, [0.12, 0.47, 0.6, 1.0], &mut materials)
            .expect("a second tinted copy");
        assert_ne!(tinted.id(), base.id());
        assert_ne!(tinted.id(), other.id());
        let flat = |h: &Handle<StandardMaterial>| {
            crate::animated_vfx::layered(h.id())
                .expect("registered")
                .ext
                .uniform
                .flat_colour
        };
        assert_eq!(flat(&tinted), Vec4::from_array(tint));
        assert_eq!(flat(&other), Vec4::new(0.12, 0.47, 0.6, 1.0));
        assert_eq!(flat(&base), Vec4::ONE);

        let mat = fmt_swtor::mat::Material::read(
            "<Material><Derived>AnimatedFlipbook</Derived><AlphaMode>Add</AlphaMode></Material>",
        )
        .expect("parse AnimatedFlipbook material");
        let fb = mat.anim_flipbook().expect("anim_flipbook parsed");
        let base = materials.add(StandardMaterial::default());
        let ext = crate::animated_flipbook::AnimatedFlipbookExt {
            uniform: crate::animated_flipbook::AnimatedFlipbookUniform::from_anim_flipbook(
                &fb, [1.0; 4], None, 0.0,
            ),
        };
        crate::animated_flipbook::register(
            base.id(),
            crate::animated_flipbook::LayeredFlipbook { ext },
        );
        let tinted = tinted_effect(&base, tint, &mut materials).expect("a tinted copy");
        let made = crate::animated_flipbook::layered(tinted.id()).expect("registered");
        assert_eq!(made.ext.uniform.flat_colour, Vec4::from_array(tint));

        let plain = materials.add(StandardMaterial::default());
        assert!(tinted_effect(&plain, tint, &mut materials).is_none());
    }

    #[test]
    fn emissive_uses_unit_scale_not_hdr_boost() {
        assert_eq!(material_emissive_color(), LinearRgba::WHITE);
    }

    #[test]
    fn images_built_on_several_threads_are_the_ones_built_on_one() {
        let map = |side: u32, shade: u8| {
            let pixels = (0..side * side)
                .flat_map(|i| [shade, i as u8, (i / side) as u8, 255])
                .collect();
            Arc::new(Decoded::new(side, side, pixels))
        };
        let policies = [
            (true, MipPolicy::Normal),
            (false, MipPolicy::WorldColor),
            (true, MipPolicy::LinearData),
        ];
        let mut maps: Vec<MapToBuild> = (0..24u8)
            .map(|i| {
                let (linear, policy) = policies[usize::from(i) % 3];
                (map(8 << (i % 4), i), linear, policy)
            })
            .collect();
        // The first map again, once under its own use and once under another,
        // and its content in an allocation of its own.
        let first = maps[0].clone();
        maps.push(first.clone());
        maps.push((first.0, !first.1, MipPolicy::WorldColor));
        maps.push((map(8, 0), maps[0].1, maps[0].2));
        // What a single loop over the maps builds.
        let mut old: Vec<((usize, bool), Image)> = Vec::new();
        for (map, linear, policy) in &maps {
            let key = (decoded_key(map), *linear);
            if old.iter().all(|(known, _)| *known != key) {
                old.push((
                    key,
                    build_image_with_usages(map, *linear, *policy, RenderAssetUsages::RENDER_WORLD),
                ));
            }
        }
        assert_eq!(old.len(), 25);
        for workers in [1, 2, 7, 64] {
            let new = prebuild_images_on(&maps, workers);
            assert_eq!(new.len(), old.len());
            for ((key, image), (old_key, old_image)) in new.iter().zip(&old) {
                assert_eq!(key, old_key);
                assert_eq!(image.data, old_image.data);
                assert_eq!(image.texture_descriptor, old_image.texture_descriptor);
                assert_eq!(image.asset_usage, old_image.asset_usage);
            }
        }
        assert!(prebuild_images_on(&[], 4).is_empty());
    }

    /// A head's normal map goes to the GPU as its file has it. Only a scar
    /// needs its pixels, and the worker that paints the scar decodes them.
    #[test]
    fn a_compressed_normal_map_is_only_decoded_for_a_scar() {
        let mut files = character_files("SkinB", true);
        let mat = files.0.get_mut("resources/art/t.mat").unwrap();
        let text = String::from_utf8(mat.clone()).unwrap();
        *mat = text
            .replace(
                "</Material>",
                "<input><semantic>RotationMap1</semantic><type>texture</type>\
                 <value>\\art\\c_n</value></input></Material>",
            )
            .into_bytes();
        for name in ["c_n", "scar"] {
            files
                .0
                .insert(format!("resources/art/{name}.dds"), red_dds(true));
        }
        let path = "resources/art/t.mat";
        let mut worker = swtor_world::materials::Library::default();
        worker.set_prefer_gpu_textures(true);
        let made = worker.at(&files, path).expect("the material");
        let map = made.normal_gpu.as_ref().expect("its normal map");
        assert!(made.normal.is_none());
        let built = prebuild_gpu_images([&worker]);
        let key = (gpu_texture_key(map), true);
        let (_, ahead) = built.iter().find(|(had, _)| *had == key).unwrap();
        assert_eq!(ahead.texture_descriptor.format, TextureFormat::Bc5RgUnorm);

        let mut images = Assets::<Image>::default();
        let mut library = Library::default();
        let drawn = library.normal_image(&made, &mut images).unwrap();
        let drawn = images.get(&drawn).unwrap();
        assert_eq!(drawn.data, ahead.data);
        let ImageSampler::Descriptor(sampler) = &drawn.sampler else {
            panic!("the map has a sampler of its own");
        };
        let most = crate::capped_anisotropy(MipPolicy::Normal.max_anisotropy());
        assert_eq!(sampler.anisotropy_clamp, most);

        let paint = |worker: &mut _, scar: Option<&str>| {
            let face = FaceLayers {
                complexion: Some("resources/art/c_d.dds".into()),
                scar: scar.map(str::to_string),
                ..Default::default()
            };
            let dress = Dress {
                skin: Some([63, 106, 109]),
                face: Some(&face),
                ..PLAIN_DRESS
            };
            prepare_skin(worker, &files, path, dress).expect("a painted skin")
        };
        assert!(paint(&mut worker, None).scarred.is_none());
        let scarred = paint(&mut worker, Some("resources/art/scar.dds")).scarred;
        let plain = worker.decoded_normal(&files, &made).unwrap();
        let scar = worker.texture(&files, "resources/art/scar.dds", HEAD_MAX_SIDE);
        let expected = build_image_with_policy(
            &swtor_world::materials::scarred_normal(&plain, &scar.unwrap()),
            true,
            MipPolicy::Normal,
        );
        assert_eq!(scarred.expect("its scarred normal map").data, expected.data);
    }

    #[test]
    fn a_normal_map_built_ahead_is_the_one_the_main_thread_builds() {
        for derived in ["Garment", "HairC", "SkinB", "Eye", "Creature"] {
            let mut files = character_files(derived, true);
            let mat = files.0.get_mut("resources/art/t.mat").unwrap();
            let text = String::from_utf8(mat.clone()).unwrap();
            *mat = text
                .replace(
                    "</Material>",
                    "<input><semantic>RotationMap1</semantic><type>texture</type>\
                     <value>\\art\\c_n</value></input></Material>",
                )
                .into_bytes();
            // A compressed map would stay as it is, so this one is not.
            files
                .0
                .insert("resources/art/c_n.dds".to_string(), red_dds(false));
            let mut worker = swtor_world::materials::Library::default();
            worker.set_prefer_gpu_textures(true);
            let made = worker.named(&files, r"\art\t").expect("the material");
            let normal = made.normal.as_ref().expect(derived);
            let built = prebuild_images([&worker]);
            // Every map that the material is drawn with is built ahead.
            for (map, linear) in swtor_world::materials::drawn_maps(&made) {
                let key = (decoded_key(&map), linear);
                assert!(built.iter().any(|(had, _)| *had == key), "{derived}");
            }

            let mut images = Assets::<Image>::default();
            let mut picture = |library: &mut Library| {
                let image =
                    library.image_with_policy(normal, &mut images, true, MipPolicy::Normal, None);
                images.get(&image).unwrap().clone()
            };
            let on_main = picture(&mut Library::default());
            let mut library = Library::default();
            library.absorb_with_images(vec![worker], built);
            let ahead = picture(&mut library);
            assert_eq!(library.sent_bytes(), image_bytes(&ahead));
            picture(&mut library);
            assert_eq!(library.sent_bytes(), image_bytes(&ahead), "it is sent once");
            assert_eq!(
                ahead.texture_descriptor.format,
                TextureFormat::Bc5RgUnorm,
                "{derived}"
            );
            assert_eq!(ahead.texture_descriptor, on_main.texture_descriptor);
            assert_eq!(ahead.data, on_main.data, "{derived}");
        }
    }

    /// An install with `count` prop materials that share two normal maps.
    fn install_with_props(count: usize) -> (std::path::PathBuf, Install) {
        let mut files = Vec::new();
        for n in 0..count {
            let input = |name: &str, value: &str| {
                format!(
                    "<input><semantic>{name}</semantic><type>texture</type>\
                     <value>\\art\\{value}</value></input>"
                )
            };
            let mat = [
                format!("<Material><Name>m{n}</Name><Derived>Uber</Derived>"),
                format!("<AlphaMode>{}</AlphaMode>", ["None", "Test"][n % 2]),
                input("DiffuseMap", &format!("m{n}_d")),
                input("RotationMap1", ["shared_n", "other_n"][n % 2]),
                "</Material>".to_string(),
            ];
            files.push((format!("m{n}.mat"), mat.concat().into_bytes()));
            // A part of them is not compressed. Each has a colour of its own.
            let compressed = n % 3 != 0;
            let mut picture = red_dds(compressed);
            let colour = 128 + if compressed { 8 } else { 0 };
            picture[colour..colour + 2].copy_from_slice(&(n as u16).to_le_bytes());
            files.push((format!("m{n}_d.dds"), picture));
        }
        files.push(("shared_n.dds".to_string(), red_dds(true)));
        files.push(("other_n.dds".to_string(), red_dds(false)));
        let root = std::env::temp_dir().join(format!("openhero-props-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Assets")).unwrap();
        let hash = |name: &str| tor_vfs::hash::file_hash(&format!("/resources/art/{name}"));
        let entries: Vec<(u64, &[u8], bool)> = files
            .iter()
            .map(|(name, bytes)| (hash(name), bytes.as_slice(), false))
            .collect();
        let archive = root.join("Assets/swtor_main_art_1.tor");
        std::fs::write(archive, tor_vfs::myp::build(&entries)).unwrap();
        let install = Install::open(&root).unwrap();
        install.set_override_dir(None);
        (root, install)
    }

    /// The materials of a loading screen's objects are the same, whether many
    /// threads read them or the main thread does.
    #[test]
    fn materials_read_on_several_threads_are_the_ones_read_in_a_row() {
        // More than all threads take in one go.
        const PROPS: usize = 300;
        let (root, install) = install_with_props(PROPS);
        let mut names: Vec<String> = (1..PROPS).map(|n| format!(r"\art\m{n}")).collect();
        let tint = Some([1.0, 0.5, 0.25, 1.0]);
        names.push(swtor_world::areas::tinted_material(r"\art\m0", tint));
        names.push(r"\art\m4".to_string());
        names.push(r"\art\missing".to_string());
        let names: Vec<&str> = names.iter().map(String::as_str).collect();

        let build = |library: &mut Library| {
            let mut materials = Assets::<StandardMaterial>::default();
            let mut images = Assets::<Image>::default();
            let mut looks = Vec::new();
            for name in &names {
                let made = library.named(&install, name, &mut materials, &mut images);
                let made = made.and_then(|made| materials.get(&made));
                looks.push(made.map(|made| {
                    let textures = [&made.base_color_texture, &made.normal_map_texture];
                    let pictures = textures.map(|texture| {
                        let image = images.get(texture.as_ref().expect("a texture")).unwrap();
                        (image.data.clone(), image.texture_descriptor.format)
                    });
                    (pictures, made.base_color, made.alpha_mode)
                }));
            }
            (looks, materials.len(), images.len())
        };
        let in_a_row = build(&mut Library::default());
        let found = in_a_row.0.iter().flatten().count();
        assert_eq!(found, PROPS + 1, "one is there twice and one is missing");
        assert_ne!(in_a_row.0[0], in_a_row.0[2]);
        assert_eq!(in_a_row.2, PROPS + 2, "two maps are shared");

        let mut library = Library::default();
        for made in decode_named_materials(&install, &names) {
            library.absorb_decoded(made);
        }
        let ahead = |library: &Library| library.prebuilt.len() + library.prebuilt_gpu.len();
        assert_eq!(ahead(&library), PROPS + 2, "every image is made");
        let read = library.textures_read();
        assert_eq!(build(&mut library), in_a_row);
        assert_eq!(library.textures_read(), read, "nothing is read again");
        assert_eq!(ahead(&library), 0, "every image is used");
        assert!(decode_named_materials(&install, &[]).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dropped_and_reallocated_arc_decoded_does_not_alias_cache_key() {
        let mut lib = Library::default();
        let mut images = Assets::<Image>::default();

        let first = Arc::new(Decoded::new(4, 4, [10u8, 20, 30, 255].repeat(16)));
        let h1 = lib.image_with_policy(&first, &mut images, false, MipPolicy::WorldColor, None);
        let k1 = decoded_key(&first);
        drop(first);

        let second = Arc::new(Decoded::new(4, 4, [200u8, 150, 100, 255].repeat(16)));
        let k2 = decoded_key(&second);
        assert_ne!(
            k1, k2,
            "distinct Decoded contents must produce distinct keys"
        );
        let h2 = lib.image_with_policy(&second, &mut images, false, MipPolicy::WorldColor, None);
        assert_ne!(
            h1.id(),
            h2.id(),
            "distinct Decoded contents must not share cache handle"
        );
        assert_eq!(
            images.get(&h2).unwrap().data.as_ref().unwrap()[..4],
            [200, 150, 100, 255]
        );
    }

    #[test]
    fn memoized_decoded_key_hits_live_arc_and_separates_dropped_arc() {
        let live = Arc::new(Decoded::new(4, 4, [11u8, 22, 33, 255].repeat(16)));
        let k1 = decoded_key(&live);
        let k1_again = decoded_key(&live);
        assert_eq!(k1, k1_again);
        drop(live);

        let replacement = Arc::new(Decoded::new(4, 4, [99u8, 88, 77, 255].repeat(16)));
        let k2 = decoded_key(&replacement);
        assert_ne!(k1, k2);
        assert_eq!(k2, decoded_key(&replacement));
    }

    #[test]
    fn bc4_and_bc5_o1_lut_encoder_matches_reference() {
        fn ref_bc4_block(values: &[u8; 16]) -> [u8; 8] {
            let mut min_v = 255u8;
            let mut max_v = 0u8;
            for &v in values {
                min_v = min_v.min(v);
                max_v = max_v.max(v);
            }
            let mut out = [0u8; 8];
            out[0] = max_v;
            out[1] = min_v;
            if max_v == min_v {
                return out;
            }
            let a0 = i32::from(max_v);
            let a1 = i32::from(min_v);
            let palette = [
                a0,
                a1,
                (6 * a0 + a1 + 3) / 7,
                (5 * a0 + 2 * a1 + 3) / 7,
                (4 * a0 + 3 * a1 + 3) / 7,
                (3 * a0 + 4 * a1 + 3) / 7,
                (2 * a0 + 5 * a1 + 3) / 7,
                (a0 + 6 * a1 + 3) / 7,
            ];
            let mut bits = 0u64;
            for (i, &v) in values.iter().enumerate() {
                let vi = i32::from(v);
                let mut best_idx = 0u64;
                let mut best_err = i32::MAX;
                for (idx, &p) in palette.iter().enumerate() {
                    let err = (vi - p).abs();
                    if err < best_err {
                        best_err = err;
                        best_idx = idx as u64;
                    }
                }
                bits |= best_idx << (3 * i);
            }
            out[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
            out
        }

        // Exact bit-identity on uniform blocks and non-tie gradients (e.g. range 255, 70, 140).
        let exact_blocks: [[u8; 16]; 4] = [
            [128; 16],
            [
                0, 17, 34, 51, 68, 85, 102, 119, 136, 153, 170, 187, 204, 221, 238, 255,
            ],
            [
                10, 20, 30, 40, 50, 60, 70, 80, 10, 20, 30, 40, 50, 60, 70, 80,
            ],
            [
                255, 220, 180, 140, 100, 60, 20, 0, 15, 55, 95, 135, 175, 215, 250, 5,
            ],
        ];
        for block in &exact_blocks {
            assert_eq!(encode_bc4_block(block), ref_bc4_block(block));
        }

        // Verify BC5 mip-chain byte length and bit-identity against reference on an 8x8 + 4x4 chain.
        let mut rgba = Vec::with_capacity(8 * 8 * 4 + 4 * 4 * 4);
        for y in 0..8u8 {
            for x in 0..8u8 {
                rgba.extend_from_slice(&[x * 36, y * 36, 255, 255]);
            }
        }
        for y in 0..4u8 {
            for x in 0..4u8 {
                rgba.extend_from_slice(&[x * 85, y * 85, 255, 255]);
            }
        }
        let encoded = encode_rgba_mips_to_bc5(8, 8, 2, &rgba);
        assert_eq!(encoded.len(), (4 + 1) * 16);
        // Check mip 1 (4x4) exact bit-identity.
        let mut rx = [0u8; 16];
        let mut gy = [0u8; 16];
        for i in 0..16 {
            rx[i] = rgba[8 * 8 * 4 + i * 4];
            gy[i] = rgba[8 * 8 * 4 + i * 4 + 1];
        }
        assert_eq!(&encoded[64..72], &ref_bc4_block(&rx));
        assert_eq!(&encoded[72..80], &ref_bc4_block(&gy));
    }
}
