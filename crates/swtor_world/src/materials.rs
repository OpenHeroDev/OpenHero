//! What a `.mat` costs to draw, without a window: the maps the viewer
//! decodes, read from the install at a prop's or a head's cap, under one
//! run's texel budget, and once per file however many props share it.
//!
//! This is the half of the viewer's material library that needs no
//! renderer: a `.mat` becomes a [`Resolved`] material — its diffuse with
//! the opacity the game stores in the rotation map, a gloss as roughness,
//! the rotation map as a normal map, and how the surface is drawn. The
//! viewer turns each into Bevy handles; `tor materials` prices the same
//! maps from the same rules, so a report and a run agree.
//!
//! Nothing is stored, and nothing is guessed: a file the install lacks, or
//! one that cannot be read, is reported rather than stood in for.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use fmt_swtor::dds::{self, Decoded};
use fmt_swtor::mat::{self, Material, SurfacePalette, SurfaceRecolour};

use crate::palette::{self, BLOCK, Recolour, Sampler, numbers_of, texels_of};
use crate::sampler::{self, SamplerSpec};

/// One resolved second-layer environment blend (`.emt`) for an area. A
/// room's `envmaterial_index` and an instance's `envMaterialIndex` name it by
/// its `id`.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvironmentBlend {
    /// Its id in the area's blend list (`area.dat` section 7).
    pub id: u32,
    pub name: String,
    pub crevice_map: bool,
    pub diffuse_dds: Option<String>,
    pub normal_dds: Option<String>,
    pub params1: [f32; 4],
    pub params2: [f32; 4],
}

/// Loads an area's environment material blends (`.emt`): the list `area.dat`
/// keeps by id (section 7), each read from
/// `/resources/art/shaders/environmentmaterials/<name>.emt`, along with the
/// `envmaterial_index` values present in `area.dat`. A listed blend whose
/// file the install lacks is left out. An `area.dat` whose section 7 cannot
/// be read falls back to finding the names among its strings, numbered in
/// the order they appear.
pub fn area_environment_blends(
    install: &tor_vfs::Install,
    area_id: &str,
) -> (Vec<EnvironmentBlend>, Vec<usize>) {
    let path = format!("{}/area.dat", crate::areas::area_folder(area_id));
    let Some(Ok(dat)) = install.read(&path) else {
        return (Vec::new(), Vec::new());
    };
    let listed = fmt_swtor::area::environment_blends(&dat).unwrap_or_else(|_| {
        fmt_swtor::envmat::names(&dat, |n| {
            install.read(&fmt_swtor::envmat::path(n)).is_some()
        })
        .into_iter()
        .enumerate()
        .map(|(i, n)| (i as u32, n))
        .collect()
    });
    let indices = fmt_swtor::envmat::indices(&dat);
    let blends = listed
        .into_iter()
        .filter_map(|(id, name)| {
            let bytes = install
                .read(&fmt_swtor::envmat::path(&name.to_ascii_lowercase()))?
                .ok()?;
            let env = fmt_swtor::envmat::Environment::read(&bytes).ok()?;
            Some(EnvironmentBlend {
                id,
                name,
                crevice_map: env.crevice_map,
                diffuse_dds: env.blend_diffuse_dds(),
                normal_dds: env.blend_normal_dds(),
                params1: env.params1_f32().unwrap_or([0.0; 4]),
                params2: env.params2_f32().unwrap_or([0.0; 4]),
            })
        })
        .collect();
    (blends, indices)
}

/// A garment's dye: the primary and the secondary colour a record names with
/// its two hue ids, as the sRGB colours the game shows for them, and how each
/// half is painted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dye(pub [u8; 3], pub [u8; 3], pub [Paint; 2]);

/// Where the numbers that paint one half of a [`Dye`] come from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paint {
    /// They are worked out from the half's colour.
    Colour,
    /// They are the game's own, read from the dye's file.
    Authored(SurfacePalette),
    /// They are the material's own: this half is not dyed.
    Keep,
}

impl Paint {
    /// The game's own numbers when they were read, else the colour's.
    pub fn of(palette: Option<SurfacePalette>) -> Self {
        palette.map_or(Paint::Colour, Paint::Authored)
    }

    pub fn authored(self) -> Option<SurfacePalette> {
        match self {
            Paint::Authored(palette) => Some(palette),
            _ => None,
        }
    }
}

impl Dye {
    /// A dye known only by its two colours.
    pub fn colours(primary: [u8; 3], secondary: [u8; 3]) -> Self {
        Dye(primary, secondary, [Paint::Colour; 2])
    }

    /// A dye with the game's own numbers when it has them for both halves,
    /// else known by its two colours.
    pub fn with_palettes(
        primary: [u8; 3],
        secondary: [u8; 3],
        palettes: Option<[SurfacePalette; 2]>,
    ) -> Self {
        match palettes {
            Some(palettes) => Dye(primary, secondary, palettes.map(Paint::Authored)),
            None => Dye::colours(primary, secondary),
        }
    }

    /// The game's own numbers, when both halves have them.
    pub fn palettes(&self) -> Option<[SurfacePalette; 2]> {
        Some([self.2[0].authored()?, self.2[1].authored()?])
    }
}

/// One sRGB byte as linear light, 0 to 1. The game's shaders work in linear
/// light, and so must every blend that is meant to match them: a multiply
/// done on sRGB bytes leaves mid-tones far too light, which is what made a
/// face's eyebrows and eye shading nearly vanish.
fn to_linear(byte: u8) -> f32 {
    // A table: this runs for every texel of every painted skin, face and
    // hair map, and `powf` there cost hundreds of milliseconds a head.
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|b| to_linear_exact(b as u8)))[usize::from(byte)]
}

fn to_linear_exact(byte: u8) -> f32 {
    let v = byte as f32 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light, 0 to 1, back to an sRGB byte.
/// Steps in [`to_srgb`]'s table over linear 0..1: fine enough that the
/// darkest bytes, where the curve is steepest, are still exact.
const SRGB_STEPS: usize = 16384;

fn to_srgb(linear: f32) -> u8 {
    static TABLE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (0..=SRGB_STEPS)
            .map(|i| to_srgb_exact(i as f32 / SRGB_STEPS as f32))
            .collect()
    });
    let v = if linear.is_nan() {
        0.0
    } else {
        linear.clamp(0.0, 1.0)
    };
    table[(v * SRGB_STEPS as f32 + 0.5) as usize]
}

fn to_srgb_exact(linear: f32) -> u8 {
    let v = linear.clamp(0.0, 1.0);
    let srgb = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0).round() as u8
}

/// A skin material's palette map and mask, with the palettes its `.mat`
/// carries: what the game paints a character's skin colour through.
#[derive(Debug, Clone)]
pub struct SkinPalette {
    pub map: Arc<Decoded>,
    pub mask: Arc<Decoded>,
    pub palettes: [SurfacePalette; 2],
    /// The map's average under each palette ([`palette::mean_texels`]), kept
    /// so painting another colour does not go over the whole map again.
    means: [Option<[f32; 4]>; 2],
}

impl SkinPalette {
    /// `diffuse` with its skin painted `colour` the way the game paints a
    /// garment dye or skin: the palette map's own hue, saturation, lightness
    /// and occlusion, moved by palette numbers worked out so the map's
    /// average comes out `colour`, laid over the diffuse where the mask says.
    /// What the mask leaves out (teeth, gums, the inside of the mouth)
    /// keeps the colours it was painted in.
    pub fn painted(&self, diffuse: &Decoded, colour: [u8; 3]) -> Decoded {
        let means = self.means;
        let fallback = means[0].or(means[1]).unwrap_or([1.0, 0.55, 0.45, 0.6]);
        let mut palettes = self.palettes;
        for (palette, mean) in palettes.iter_mut().zip(means) {
            let (hue, saturation, brightness, contrast) =
                palette::numbers_for_skin(mean.unwrap_or(fallback), colour);
            palette.hue = hue;
            palette.saturation = saturation;
            palette.brightness = brightness;
            palette.contrast = contrast;
        }
        palette::recolour_skin(
            diffuse,
            &Recolour {
                palettes,
                palette_map: Some(&self.map),
                mask: &self.mask,
            },
        )
    }

    /// `diffuse` with its skin painted using an authored `SkinB` [`SurfacePalette`]
    /// loaded from the install's GOM prototype or palette XML override.
    pub fn painted_with_palette(&self, diffuse: &Decoded, palette: SurfacePalette) -> Decoded {
        palette::recolour_skin(
            diffuse,
            &Recolour {
                palettes: [palette, palette],
                palette_map: Some(&self.map),
                mask: &self.mask,
            },
        )
    }

    /// Tints the skin material's `_s.dds` gloss map with its palette specular
    /// and metallic-specular colours.
    pub fn recolour_gloss(&self, gloss: &Decoded) -> Decoded {
        palette::recolour_gloss(
            gloss,
            &Recolour {
                palettes: self.palettes,
                palette_map: None,
                mask: &self.mask,
            },
            false,
        )
    }

    /// Tints the skin material's raw `_s.dds` gloss map using an authored
    /// character skin palette's `specular` and `metallic_specular` colours.
    pub fn recolour_gloss_with_palette(&self, gloss: &Decoded, palette: SurfacePalette) -> Decoded {
        palette::recolour_gloss(
            gloss,
            &Recolour {
                palettes: [palette, palette],
                palette_map: None,
                mask: &self.mask,
            },
            false,
        )
    }
}

impl Resolved {
    /// Whether any of the maps a character's colours are painted into were
    /// left compressed for the GPU, so the CPU has no pixels to paint.
    pub fn has_gpu_maps(&self) -> bool {
        self.diffuse_gpu.is_some() || self.gloss_gpu.is_some() || self.gpu_palettes.is_some()
    }

    /// Every map left compressed for the GPU, each with whether it holds
    /// numbers rather than colour, as [`Library::maps`] says it for the
    /// decoded ones.
    pub fn gpu_maps(&self) -> impl Iterator<Item = (&Arc<dds::GpuTexture>, bool)> {
        let colour_linear = self.shader.is_character();
        [
            (&self.diffuse_gpu, colour_linear),
            (&self.emissive_gpu, colour_linear),
            (&self.gloss_gpu, true),
            (&self.normal_gpu, true),
            (&self.raw_rotation_gpu, true),
            (&self.palette_map_gpu, true),
            (&self.palette_mask_gpu, true),
        ]
        .into_iter()
        .filter_map(|(map, linear)| Some((map.as_ref()?, linear)))
        .chain(self.world.maps().filter_map(|(map, linear)| match map {
            WorldMap::Gpu(map) => Some((map, linear)),
            WorldMap::Cpu(_) => None,
        }))
    }

    /// Its colour map in a character's skin colour through its `SkinB`
    /// palette when it has one, or unchanged when the `.mat` carries no
    /// palette map and mask.
    pub fn skin_painted(&self, diffuse: &Decoded, colour: [u8; 3]) -> Decoded {
        match &self.skin_palette {
            Some(skin) => skin.painted(diffuse, colour),
            None => diffuse.clone(),
        }
    }

    /// Its colour map painted with an authored `skincolor` [`SurfacePalette`]
    /// through its `SkinB` palette map and mask, or unchanged when none exists.
    pub fn skin_painted_palette(&self, diffuse: &Decoded, palette: SurfacePalette) -> Decoded {
        match &self.skin_palette {
            Some(skin) => skin.painted_with_palette(diffuse, palette),
            None => diffuse.clone(),
        }
    }

    /// Its raw `_s.dds` gloss map tinted with an authored `skincolor`
    /// [`SurfacePalette`]'s `specular` and `metallic_specular` colours.
    pub fn skin_gloss_palette(&self, palette: SurfacePalette) -> Option<Decoded> {
        let skin = self.skin_palette.as_ref()?;
        let raw_gloss = self.skin_raw_gloss.as_deref()?;
        Some(skin.recolour_gloss_with_palette(raw_gloss, palette))
    }
}

/// Legacy Rec. 709 skin tinting fallback retained only for `looktool`.
/// `SkinB` character rendering uses [`SkinPalette::painted`] and never invokes
/// this heuristic.
#[deprecated(note = "legacy Rec. 709 fallback unused by SkinB")]
pub fn tinted_skin(map: &Decoded, colour: [u8; 3]) -> Decoded {
    // Rec. 709 luminance weights, for linear light.
    const WEIGHTS: [f32; 3] = [0.2126, 0.7152, 0.0722];
    let texels = (map.width as usize) * (map.height as usize);
    let mut rgba = map.rgba.clone();
    if texels > 0 && rgba.len() >= texels * 4 {
        let luminance = |c: [f32; 3]| c[0] * WEIGHTS[0] + c[1] * WEIGHTS[1] + c[2] * WEIGHTS[2];
        // The tone the file was painted in: its average colour, and that
        // colour with its lightness taken out.
        let mut sum = [0.0f64; 3];
        for pixel in rgba.as_chunks::<4>().0.iter().take(texels) {
            for axis in 0..3 {
                sum[axis] += f64::from(to_linear(pixel[axis]));
            }
        }
        let mean = sum.map(|s| (s / texels as f64) as f32);
        let mean_light = luminance(mean).max(0.0001);
        let mean_hue = mean.map(|c| c / mean_light);
        let target = colour.map(to_linear);
        let target_light = luminance(target).max(0.0001);
        let target_hue = target.map(|c| c / target_light);
        let lighten = target_light / mean_light;
        for pixel in rgba.as_chunks_mut::<4>().0.iter_mut().take(texels) {
            let here = [
                to_linear(pixel[0]),
                to_linear(pixel[1]),
                to_linear(pixel[2]),
            ];
            let light = luminance(here);
            let mut out = [0.0f32; 3];
            if light > 0.0 {
                for axis in 0..3 {
                    let step = here[axis] / light - mean_hue[axis];
                    out[axis] = ((target_hue[axis] + step) * light * lighten).max(0.0);
                }
            }
            // Past full on one channel, the whole colour is dimmed rather
            // than that channel cut, which would turn its hue.
            let top = out[0].max(out[1]).max(out[2]);
            if top > 1.0 {
                out = out.map(|c| c / top);
            }
            for axis in 0..3 {
                pixel[axis] = to_srgb(out[axis]);
            }
        }
    }
    Decoded {
        width: map.width,
        height: map.height,
        rgba,
        mips: Vec::new(),
    }
}

/// A skin map with a face's paint layers laid over it, matching `SkinB`'s
/// gamma-space compositing equations:
///
/// 1. Multiply by `complexion.rgb` in gamma space.
/// 2. Multiply by `flush_mod = lerp(flush_tone, 1.0, age_map.b)` in gamma space
///    before makeup and facepaint so scars shade the skin without darkening
///    paint on top.
/// 3. Alpha-blend `cosmetics` in gamma space (`lerp(colour, cosmetics.rgb, cosmetics.a)`).
/// 4. Alpha-blend `facepaint` in gamma space (`lerp(colour, facepaint.rgb, facepaint.a)`).
pub fn painted_face(
    skin: &Decoded,
    complexion: Option<&Decoded>,
    cosmetics: Option<&Decoded>,
    scar: Option<&Decoded>,
    facepaint: Option<&Decoded>,
    flush_tone: [f32; 3],
) -> Decoded {
    let (width, height) = (skin.width, skin.height);
    let texels = (width as usize) * (height as usize);
    if texels == 0 || skin.rgba.len() < texels * 4 {
        return skin.clone();
    }
    let mut rgba = skin.rgba.clone();
    let layers = [complexion, scar, cosmetics, facepaint].map(|layer| {
        let layer = layer.filter(|layer| has_texels(layer))?;
        Some(Sampler::new(layer, width, height))
    });
    palette::paint_blocks(
        &mut rgba[..texels * 4],
        width,
        |y| layers.each_ref().map(|layer| Some(layer.as_ref()?.row(y))),
        |[complexion, scar, cosmetics, facepaint], first, block| {
            let mut colour = numbers_of(block, 255.0);
            if let Some(layer) = complexion {
                let layer = layer.block(first);
                for (colour, layer) in colour.iter_mut().zip(&layer).take(3) {
                    for x in 0..BLOCK {
                        colour[x] *= layer[x];
                    }
                }
            }
            if let Some(layer) = scar {
                let [_, _, age, _] = layer.block(first);
                for (colour, tone) in colour.iter_mut().zip(flush_tone) {
                    for x in 0..BLOCK {
                        colour[x] *= tone + (1.0 - tone) * age[x];
                    }
                }
            }
            for layer in [cosmetics, facepaint].into_iter().flatten() {
                let layer = layer.block(first);
                for (colour, paint) in colour.iter_mut().zip(&layer).take(3) {
                    for x in 0..BLOCK {
                        colour[x] += (paint[x] - colour[x]) * layer[3][x];
                    }
                }
            }
            *block = texels_of(&colour);
        },
    );
    Decoded {
        width,
        height,
        rgba,
        mips: Vec::new(),
    }
}

/// Whether a map has all the texels that its size asks for, and at least one.
fn has_texels(map: &Decoded) -> bool {
    let texels = (map.width as usize) * (map.height as usize);
    texels > 0 && map.rgba.len() >= texels * 4
}

/// A head's normal map with a scar's bumps added in tangent space, matching
/// `SkinB`'s `normalize(vec3(base.xy + age.xy, base.z))` equation.
/// `normal` is an unpacked tangent-space map (Bevy green-up, as produced by
/// [`fmt_swtor::dds::unpacked_normal`]), and `scar` is the packed `age` map
/// (x in alpha, D3D9 green-down y in green). Flipping `age.y` to Bevy green-up
/// before adding to `base.xy` and preserving `base.z` is algebraically
/// identical to summing in D3D9 tangent space and flipping Y afterwards.
pub fn scarred_normal(normal: &Decoded, scar: &Decoded) -> Decoded {
    let (width, height) = (normal.width, normal.height);
    if !has_texels(normal) || !has_texels(scar) {
        return normal.clone();
    }
    let texels = (width as usize) * (height as usize);
    let mut rgba = normal.rgba.clone();
    let scar = Sampler::new(scar, width, height).in_bytes();
    palette::paint_blocks(
        &mut rgba[..texels * 4],
        width,
        |y| scar.row(y),
        |scar, first, block| {
            let unit = |byte: f32| byte / 127.5 - 1.0;
            let scar = scar.block(first);
            let bytes = numbers_of(block, 1.0);
            let mut made = numbers_of(block, 255.0);
            for x in 0..BLOCK {
                let nx = unit(bytes[0][x]) + unit(scar[3][x]);
                let ny = unit(bytes[1][x]) + -unit(scar[1][x]);
                let nz = unit(bytes[2][x]);
                let length = (nx * nx + ny * ny + nz * nz).sqrt();
                let scarred = [nx, ny, nz].map(|value| value / length * 0.5 + 0.5);
                for (made, scarred) in made.iter_mut().zip(scarred) {
                    made[x] = if length > f32::EPSILON {
                        scarred
                    } else {
                        made[x]
                    };
                }
            }
            *block = texels_of(&made);
        },
    );
    Decoded {
        width,
        height,
        rgba,
        mips: Vec::new(),
    }
}

fn maps_of<'a>(made: impl Iterator<Item = &'a Option<Arc<Resolved>>>) -> Vec<(Arc<Decoded>, bool)> {
    let mut out = vec![];
    for resolved in made.flatten() {
        let diffuse_linear = resolved.shader.is_character();
        for (map, linear) in [
            (&resolved.diffuse, diffuse_linear),
            (&resolved.roughness, true),
            (&resolved.gloss, true),
            (&resolved.normal, true),
            (&resolved.raw_rotation, true),
            (&resolved.palette_mask, true),
            (&resolved.emissive, diffuse_linear),
            (&resolved.direction, true),
            (&resolved.age_map, true),
            (&resolved.wrinkle_map, true),
            (&resolved.wrinkle_mask, true),
            (&resolved.animated_texture1, true),
        ] {
            if let Some(map) = map {
                out.push((map.clone(), linear));
            }
        }
        for (map, linear) in resolved.world.maps() {
            if let WorldMap::Cpu(map) = map {
                out.push((map.clone(), linear));
            }
        }
        if let Some(layers) = &resolved.layers {
            for map in [&layers.layer1, &layers.layer2, &layers.fresnel]
                .into_iter()
                .flatten()
            {
                out.push((map.clone(), true));
            }
        }
        if let Some(vfx) = &resolved.vfx_layers {
            for map in [&vfx.rotation_map1, &vfx.layer2, &vfx.layer3]
                .into_iter()
                .flatten()
            {
                out.push((map.clone(), true));
            }
        }
    }
    out
}

/// The decoded maps `made` is drawn with, as [`Library::maps`] lists them.
pub fn drawn_maps(made: &Arc<Resolved>) -> Vec<(Arc<Decoded>, bool)> {
    maps_of(std::iter::once(&Some(Arc::clone(made))))
}

/// Every map `resolved` holds, for drawing or for painting its skin from.
fn held_by(resolved: &Option<Arc<Resolved>>) -> impl Iterator<Item = Arc<Decoded>> {
    let paint = resolved.iter().flat_map(|made| {
        let palette = made.skin_palette.iter().flat_map(|p| [&p.map, &p.mask]);
        made.skin_raw_gloss.iter().chain(palette).cloned()
    });
    maps_of(std::iter::once(resolved))
        .into_iter()
        .map(|(map, _)| map)
        .chain(paint.collect::<Vec<_>>())
}

/// The largest side a prop's texture is decoded at. The game's art goes up
/// to 4096; 512 is still sharp on a plate a few metres across and is 64
/// times cheaper to decode, upload and keep.
pub const PROP_MAX_SIDE: u32 = dds::MAX_SIDE;

/// The largest side a head's texture is decoded at. A conversation camera
/// fills the screen with one head, so its map is worth eight times a
/// prop's. Shared with the `tor` command.
pub const HEAD_MAX_SIDE: u32 = crate::appearance::HEAD_MAX_SIDE;

/// The largest side of a `HighQualityCharacter` map that is asked for at
/// [`HEAD_MAX_SIDE`]. These characters (Valkorion, Arcann) keep the head, the
/// hands and all the clothes on one map, and the face covers about a fifth of
/// its width. At a head's cap the face would have some 200 texels across.
pub const WHOLE_BODY_MAX_SIDE: u32 = 2048;

/// The largest side a sky's texture is decoded at. One map is stretched over
/// a large part of the view, so a prop's 512 texels show as blotches.
pub const SKY_MAX_SIDE: u32 = 2048;

/// The cap of the normal map of a material whose maps have the cap
/// `max_side`. A sky is drawn unlit, so a normal map at its cap would cost
/// sixteen times a prop's and never show.
fn normal_side(max_side: u32) -> u32 {
    if max_side == SKY_MAX_SIDE {
        PROP_MAX_SIDE
    } else {
        max_side
    }
}

/// The most texels one run decodes: 256 Mtexels, 1 GB at four bytes each.
/// Large hubs like Carrick Station decode more than 64 Mtexels of prop maps;
/// past this cap the rest are decoded smaller rather than left out, so a
/// prop still shows its own colours, just coarser.
pub const TEXEL_BUDGET: usize = 256 * 1024 * 1024;

/// Where a material's files come from: the player's install in a run, or a
/// test's own map of paths to bytes.
pub trait Files {
    fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>>;

    /// Whether the file is there, without its contents: the library asks
    /// this of a recolouring's candidate paths before decoding any.
    fn exists(&self, path: &str) -> bool {
        self.read(path).is_some()
    }
}

impl Files for tor_vfs::Install {
    fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
        tor_vfs::Install::read(self, path)
            .map(|bytes| bytes.map(|b| b.to_vec()).map_err(|e| e.to_string()))
    }

    fn exists(&self, path: &str) -> bool {
        tor_vfs::Install::read_prefix(self, path, 4).is_some()
    }
}

/// Which of a material's maps to read: all of them, or only the diffuse and
/// its opacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Maps {
    All,
    /// The diffuse and, when the material cuts or blends, its opacity. The
    /// normal, gloss and palette maps are left unread, which is what a small
    /// picture wants.
    Diffuse,
}

/// How a material draws its surface's opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Alpha {
    Opaque,
    /// Cut out below this opacity (the game's default is 0.5).
    Mask(f32),
    Blend,
    /// Additive glow (cockpit glass, holograms, animated displays).
    Add,
    /// Multiplies into what is behind it: baked ambient-occlusion decals.
    Multiply,
}

/// How a material draws, read from its `.mat` without decoding a texture:
/// what the viewer needs before it decides whether a prop hides what stands
/// behind it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    pub alpha: Alpha,
    pub two_sided: bool,
    /// An `EmissiveOnly` material: holograms, signs, glass.
    pub glows: bool,
    /// `GeometryType` is `Decal`: it lies on another surface.
    pub decal: bool,
}

impl Surface {
    /// Whether a prop drawn this way hides what stands behind it. A
    /// hologram or a pane of glass does not, and a tested or blended
    /// material may have holes, so neither counts: occlusion only ever
    /// hides a prop behind something the frame cannot see through. A decal
    /// does not count either, because the surface under it already does.
    pub fn solid(&self) -> bool {
        self.alpha == Alpha::Opaque && !self.glows && !self.decal
    }
}

/// A material the library resolved: the pixels the viewer would upload, and
/// the look they are drawn with.
/// Which of the game's small shaders without lamps draws a material. One
/// shader file of the viewer draws them all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlatKind {
    /// `NoShadeTexFogged`: the picture alone under the room's fog.
    Fogged,
    /// `EmissiveOnly`: glowing signs, which the fog dims.
    Emissive,
    /// A solid `DiffuseFlat` or `DiffuseFlatHueable`: the picture times a
    /// colour. A see-through one needs no shader of its own.
    Plain,
    /// A solid `NoShadeTex`: the picture alone. It does not bloom.
    Unshaded,
    /// `SimpleParallax`: a flat card that looks like a deep room.
    Parallax,
    /// `SDFTransition`: one picture wipes over another.
    Transition,
    /// `Cloud`: two copies of a cloud picture that drift over each other.
    Cloud,
}

/// The [`FlatKind`] of a material, or `None` for one of another family.
fn flat_kind(material: &Material) -> Option<FlatKind> {
    let solid = matches!(
        material.alpha_mode,
        mat::AlphaMode::None | mat::AlphaMode::Test
    );
    if material.is(&["NoShadeTexFogged"]) {
        Some(FlatKind::Fogged)
    } else if material.is(&["EmissiveOnly"]) {
        Some(FlatKind::Emissive)
    } else if material.is(&["DiffuseFlat", "DiffuseFlatHueable"]) && solid {
        Some(FlatKind::Plain)
    } else if material.is(&["NoShadeTex"]) && solid {
        Some(FlatKind::Unshaded)
    } else if material.is(&["SimpleParallax"]) {
        Some(FlatKind::Parallax)
    } else if material.is(&["SDFTransition"]) {
        Some(FlatKind::Transition)
    } else if material.is(&["Cloud"]) {
        Some(FlatKind::Cloud)
    } else {
        None
    }
}

/// `vegetationParams1` of a plant or grass whose `.mat` does not set it: the
/// value the game's own shaders start with.
pub const VEGETATION_PARAMS1: [f32; 4] = [0.5, 100.0, 1.0, 0.3];
/// `vegetationParams2` of a plant or grass whose `.mat` does not set it.
pub const VEGETATION_PARAMS2: [f32; 4] = [1.0, 1.0, 1.0, 0.0];

/// The `vegetationParams1` and `vegetationParams2` of a `Vegetation`,
/// `VegetationHighQuality` or `Grass` material. A number the `.mat` leaves out
/// is the one the game's shaders start with.
pub fn vegetation_params(material: &mat::Material) -> ([f32; 4], [f32; 4]) {
    let read = |name: &str, mut params: [f32; 4]| {
        let set = material.input(name).and_then(|input| input.value.numbers());
        for (param, value) in params.iter_mut().zip(set.into_iter().flatten()) {
            *param = value;
        }
        params
    };
    (
        read("vegetationParams1", VEGETATION_PARAMS1),
        read("vegetationParams2", VEGETATION_PARAMS2),
    )
}

/// Character shader family read from a `.mat` file's `<Derived>` element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShaderKind {
    Hair,
    Skin,
    Eye,
    Garment,
    GarmentScrolling,
    Creature,
    UberHueable,
    AtlasBody,
    AtlasHead,
    HighQualityCharacter,
    Vegetation,
    Glass,
    Ice,
    Skydome,
    /// `OpacityFade`: a card whose opacity follows its distance from the
    /// camera (the dark cards over interior entrances).
    OpacityFade,
    /// `AnimatedFlipbook*`: sprite-sheet flipbook shader variants.
    AnimatedFlipbook,
    /// `Waterfall`: moving, see-through sheets of water.
    Waterfall,
    /// `UberScrolling`: two `Uber` surfaces that move over each other.
    UberScrolling,
    /// `Rock`: `Uber` with a detail normal map and a colour projected along
    /// the world's axes.
    Rock,
    /// One of the small shaders without lamps.
    Flat(FlatKind),
    #[default]
    Other,
}

/// A map of a world material, as the graphics card takes it where the file
/// allows that and as pixels otherwise.
#[derive(Debug, Clone)]
pub enum WorldMap {
    Gpu(Arc<dds::GpuTexture>),
    Cpu(Arc<Decoded>),
}

/// What [`WorldSurface::detail`] is read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DetailUse {
    #[default]
    None,
    /// The packed rotation map, whose red channel holds the crevices an
    /// environment blend gathers in.
    Crevice,
    /// The diffuse map as the file has it, whose alpha weighs the
    /// environment reflection. The drawn diffuse carries the opacity there.
    ReflectionMask,
}

/// The second set of maps and the numbers of a `Waterfall`, `UberScrolling`
/// or `Rock` material.
#[derive(Debug, Clone, Default)]
pub struct WorldLayers {
    /// `DiffuseMap2`, a colour.
    pub diffuse2: Option<WorldMap>,
    /// `RotationMap2`, or a waterfall's own `RotationMap1`, packed.
    pub normal2: Option<WorldMap>,
    /// `GlossMap2`.
    pub gloss2: Option<WorldMap>,
    /// `AnimatedTexture2`.
    pub mask2: Option<WorldMap>,
    /// `Waterfall`: `waterfallParams1` to `5`, then `diffuseFlatColorProp`
    /// with 1 in its last place when the blue channel of `RotationMap1` says
    /// where the water glows.
    ///
    /// `UberScrolling`: for each of the three coordinate sets its scroll
    /// speed and rotation pivot, then the three rotation speeds.
    ///
    /// `Rock`: `RockProjectionColor`, then `RockProjectionScale` and the
    /// detail normal's two scales.
    ///
    /// [`ShaderKind::Flat`]: `diffuseFlatColorProp`, then the alpha test's
    /// cut, the picture's and the bloom's share of the colour and the highest
    /// opacity, then what the kind has of its own. `Transition` has its
    /// parameters and its keys, `Parallax` its height, and `Cloud` its four
    /// parameter sets. `mask2` holds the kind's map of numbers: `Transition`'s
    /// `AnimatedTexture1`, `Parallax`'s heights in `DiffuseMap2`, or `Cloud`'s
    /// `AnimatedTexture2`.
    pub numbers: [[f32; 4]; 6],
}

/// What the world shaders read past the maps every material has.
#[derive(Debug, Clone)]
pub struct WorldSurface {
    /// Its shader samples the gloss map's own colour and exponent.
    pub reads_gloss: bool,
    /// The gloss map's file, where [`Resolved::gloss_gpu`] holds it.
    pub gloss_path: Option<String>,
    pub detail: Option<WorldMap>,
    pub detail_use: DetailUse,
    pub detail_path: Option<String>,
    /// `GlassParams`.
    pub glass_params: [f32; 4],
    /// `DiffuseTextureAlphaMax`, the most a blended surface covers.
    pub alpha_max: f32,
    pub layers: Option<WorldLayers>,
}

impl Default for WorldSurface {
    fn default() -> Self {
        Self {
            reads_gloss: false,
            gloss_path: None,
            detail: None,
            detail_use: DetailUse::None,
            detail_path: None,
            glass_params: [1.0, 1.0, 0.0, 0.0],
            alpha_max: 1.0,
            layers: None,
        }
    }
}

impl WorldSurface {
    /// Every map it holds, each with whether it holds numbers rather than
    /// colour.
    pub fn maps(&self) -> impl Iterator<Item = (&WorldMap, bool)> {
        let detail_linear = self.detail_use == DetailUse::Crevice;
        let layers = self.layers.iter().flat_map(|l| {
            [
                (&l.diffuse2, false),
                (&l.normal2, true),
                (&l.gloss2, true),
                (&l.mask2, true),
            ]
        });
        std::iter::once((&self.detail, detail_linear))
            .chain(layers)
            .filter_map(|(map, linear)| Some((map.as_ref()?, linear)))
    }
}

impl ShaderKind {
    /// Returns true for character-family shaders whose diffuse maps upload as
    /// linear `Rgba8Unorm` and retain raw `_s.dds` gloss maps.
    pub fn is_character(self) -> bool {
        matches!(
            self,
            ShaderKind::Skin
                | ShaderKind::Hair
                | ShaderKind::Eye
                | ShaderKind::Garment
                | ShaderKind::GarmentScrolling
                | ShaderKind::Creature
                | ShaderKind::UberHueable
                | ShaderKind::AtlasBody
                | ShaderKind::AtlasHead
                | ShaderKind::HighQualityCharacter
        )
    }

    /// Whether the shader cuts its holes out by the rotation map itself and
    /// keeps another number in the diffuse's alpha.
    pub fn tests_own_opacity(self) -> bool {
        matches!(
            self,
            ShaderKind::AtlasBody | ShaderKind::AtlasHead | ShaderKind::HighQualityCharacter
        )
    }
}

/// Shader parameters read from `SkinB` and `HairC` `.mat` files.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterParams {
    /// `SkinB` `FleshBrightness` scalar (defaults to 0.1).
    pub flesh_brightness: f32,
    /// `SkinB` `FlushTone` RGB tint (defaults to warm flesh `[0.85, 0.35, 0.25]`).
    pub flush_tone: [f32; 3],
    /// `HairC` `RimWidth` scalar (defaults to 1.5).
    pub rim_width: f32,
    /// `HairC` `RimStrength` scalar (defaults to 0.5).
    pub rim_strength: f32,
}

impl Default for CharacterParams {
    fn default() -> Self {
        Self {
            flesh_brightness: 0.1,
            flush_tone: [0.85, 0.35, 0.25],
            rim_width: 1.5,
            rim_strength: 0.5,
        }
    }
}

#[derive(Debug)]
pub struct Resolved {
    /// The `.mat`'s install path.
    pub path: String,
    /// The cap its maps were decoded at.
    pub cap: u32,
    /// Character shader family from `<Derived>` (`HairC`, `SkinB`, `Eye`, or other).
    pub shader: ShaderKind,
    /// Whether the character's skin colour paints it: a skin material does
    /// where its palette mask covers. An NPC's own head
    /// (`head_nautolan_[bt]_non_a01_v02`) has the blank default mask: the
    /// game draws its colour map as painted.
    pub takes_skin: bool,
    /// A `SkinB` material's palette map and mask, which the character's
    /// skin colour paints through ([`Resolved::skin_painted`]).
    pub skin_palette: Option<SkinPalette>,
    /// `SkinB` and `HairC` parameters from the `.mat` file.
    pub character: CharacterParams,
    /// Its colour map, with the game's opacity already taken from the
    /// rotation map when the material is tested or blended.
    pub diffuse: Option<Arc<Decoded>>,
    /// GPU-compressed (`BC1`/`BC3`) diffuse mip chain when no CPU compositing
    /// (palette dye, skin tint, hair tint, or rotation opacity merge) is needed.
    pub diffuse_gpu: Option<Arc<dds::GpuTexture>>,
    /// Its gloss, as the inverse a renderer reads as roughness (green) and
    /// reflection-driven metallic strength (blue).
    pub roughness: Option<Arc<Decoded>>,
    /// Raw RGBA `_s.dds` gloss map (`rgb` = specular colour, `a` = specular
    /// exponent) tinted by the material's palette specular and metallic
    /// specular colours, retained for character shaders (`SkinB`, `HairC`,
    /// `Eye`, `Garment`).
    pub gloss: Option<Arc<Decoded>>,
    /// GPU-compressed (`BC1`/`BC3`) raw `_s.dds` gloss map when `prefer_gpu_textures`
    /// is enabled and CPU gloss tinting is not required.
    pub gloss_gpu: Option<Arc<dds::GpuTexture>>,
    /// Un-tinted raw `_s.dds` gloss map retained for `SkinB` materials so a
    /// character's authored `skincolor` palette can tint specular without
    /// double-multiplying the `.mat`'s default palette specular.
    pub skin_raw_gloss: Option<Arc<Decoded>>,
    /// Its packed rotation map, unpacked to tangent-space RGB. `None` when
    /// `normal_gpu` has it.
    pub normal: Option<Arc<Decoded>>,
    /// The normal map of `normal`, as a compressed (`BC5`) map made from the
    /// blocks of its file when `prefer_gpu_textures` is enabled.
    /// [`Library::decoded_normal`] has its pixels.
    pub normal_gpu: Option<Arc<dds::GpuTexture>>,
    /// The install path of the packed rotation map that the normal map is
    /// made from.
    pub normal_path: Option<String>,
    /// Raw packed `_n.dds` rotation map retained for `Eye` dual-normal and
    /// iris-mask evaluation.
    pub raw_rotation: Option<Arc<Decoded>>,
    /// GPU-compressed (`BC1`/`BC3`) raw packed `_n.dds` rotation map for
    /// character shaders (`Eye`) when `prefer_gpu_textures` is enabled.
    pub raw_rotation_gpu: Option<Arc<dds::GpuTexture>>,
    /// Raw `_m.dds` palette mask map (`r` = palette 1, `g` = palette 2,
    /// `b` = metallic / anisotropic channel) retained for character shaders.
    pub palette_mask: Option<Arc<Decoded>>,
    /// GPU-compressed (`BC1`/`BC3`) `_h.dds` palette map for GPU `HuePixel`
    /// evaluation on `Garment`, `GarmentScrolling`, `HairC`, and `SkinB`.
    pub palette_map_gpu: Option<Arc<dds::GpuTexture>>,
    /// GPU-compressed (`BC1`/`BC3`) `_m.dds` palette mask map for GPU `HuePixel`
    /// evaluation on `Garment`, `GarmentScrolling`, `HairC`, and `SkinB`.
    pub palette_mask_gpu: Option<Arc<dds::GpuTexture>>,
    /// Effective `[palette1, palette2]` (with any dye applied) for GPU
    /// `HuePixel` evaluation in character shaders.
    pub gpu_palettes: Option<[mat::SurfacePalette; 2]>,
    /// Full install path of the diffuse map, retained so CPU face-layer
    /// compositing can decode on demand when `diffuse_gpu` bypassed CPU decode.
    pub diffuse_path: Option<String>,
    /// Self-illuminating colour map (from `EmissiveMap` or `DiffuseMap` masked
    /// by `RotationMap1.b` when `UsesEmissive` is set).
    pub emissive: Option<Arc<Decoded>>,
    /// GPU-compressed (`BC1`/`BC3`) standalone `EmissiveMap` mip chain.
    pub emissive_gpu: Option<Arc<dds::GpuTexture>>,
    /// Hair strand direction lookup map (`DirectionMap` on `HairC` materials).
    pub direction: Option<Arc<Decoded>>,
    /// `SkinB` age normal map (`AgeMap`, DXT5nm packed `AG -> xy`).
    pub age_map: Option<Arc<Decoded>>,
    /// `SkinB` animated expression wrinkle normal map (`AnimatedWrinkleMap`).
    pub wrinkle_map: Option<Arc<Decoded>>,
    /// `SkinB` 4-channel animated wrinkle mask (`AnimatedWrinkleMask`).
    pub wrinkle_mask: Option<Arc<Decoded>>,
    /// `SkinB` `animatedWrinkleIntensity` scalar.
    pub wrinkle_intensity: f32,
    /// `SkinB` `animatedWrinkleMult1` positive expression channel weights.
    pub wrinkle_mult1: [f32; 4],
    /// `SkinB` `animatedWrinkleMult2` negative expression channel weights.
    pub wrinkle_mult2: [f32; 4],
    /// Whether the `.mat` enables `#usesFur` (`UsesFur`).
    pub uses_fur: bool,
    /// `AtlasHead` `skinDetailSmoothing` normal smoothing scalar.
    pub skin_detail_smoothing: f32,
    /// `UberHueable` primary hue tint (`hue1`).
    pub hue1: [f32; 4],
    /// `UberHueable` secondary hue tint (`hue2`).
    pub hue2: [f32; 4],
    /// `GarmentScrolling` / `AtlasBody` scrolling overlay texture (`AnimatedTexture1`).
    pub animated_texture1: Option<Arc<Decoded>>,
    /// `GarmentScrolling` / `AtlasBody` UV scroll speed.
    pub scrolling_uv_speed: [f32; 2],
    /// What the world shaders read past the maps above.
    pub world: WorldSurface,
    /// Whether `roughness` carries metallic reflectivity in its blue channel.
    pub metallic: bool,
    /// Whether the `.mat` enables `#envmap` cubemap reflections (`UsesReflection`).
    pub uses_reflection: bool,
    /// `ReflectionIntensity` scalar from `.mat` (`0.0` when absent).
    pub reflection_intensity: f32,
    /// `ReflectionBlurIntensity` scalar from `.mat` (0 = sharp, higher = softer).
    pub reflection_blur: f32,
    /// `ReflectionContrast` scalar from `.mat` (`0.0` = neutral, `1.0` = suppressed).
    pub reflection_contrast: f32,
    /// `ReflectionSpecInfluence` scalar from `.mat` (1.0 default).
    pub reflection_spec: f32,
    /// An `AnimatedUV*` effect's other layers, when it has them.
    pub layers: Option<Layers>,
    /// An `AnimatedVFX*` effect's parameters and extra maps, when it has them.
    pub vfx_layers: Option<VfxLayers>,
    /// An `AnimatedFlipbook*` effect's parameters, when it uses one.
    pub anim_flipbook: Option<mat::AnimFlipbook>,
    /// Colour tint applied to `base_color` (from `animTexTint0` on `AnimatedUV`
    /// displays, white otherwise).
    pub tint: [f32; 4],
    /// UV scroll speed in cycles per second for `AnimatedUV` materials.
    pub uv_scroll: Option<[f32; 2]>,
    /// `vegetationParams1` from the `.mat`. `y` is how far the leaves sway
    /// in the wind, `z` how fast, and `w` how quickly the sway changes
    /// across the model. `x` is how much a dark red vertex colour shades a
    /// `Vegetation` leaf. A `.mat` without it gets [`VEGETATION_PARAMS1`].
    pub vegetation_params1: [f32; 4],
    /// `vegetationParams2` from the `.mat`: `x` scales the sideways sway,
    /// `y` the up-and-down sway, and `z` the backlight of leaves seen
    /// against the light. A `.mat` without it gets [`VEGETATION_PARAMS2`].
    pub vegetation_params2: [f32; 4],
    /// Whether a [`ShaderKind::Vegetation`] material's shader is
    /// `VegetationHighQuality`, which reads the normal and gloss maps.
    pub vegetation_high_quality: bool,
    /// UV rotation speed (radians/sec) and pivot for `AnimatedUV` materials.
    pub uv_rotation: Option<(f32, [f32; 2])>,
    /// Authored UV tiling scale (`UvScaling` / `UVScaling`), when non-unit.
    pub uv_scale: Option<[f32; 2]>,
    /// HDR brightness multiplier for unlit glowing displays and holograms.
    pub hdr_gain: f32,
    pub alpha: Alpha,
    pub two_sided: bool,
    /// `GeometryType` is `Decal`: a stain, a stripe or a sheet of paper that
    /// lies on another surface and is drawn a little toward the camera.
    pub decal: bool,
    /// An `EmissiveOnly`, `Skydome`, or `AnimatedUV` material: drawn unlit.
    pub unlit: bool,
    /// A `Skydome` material: exempt from room distance fog so space starfields
    /// and distant skies stay crisp.
    pub skydome: bool,
    /// Whether distance fog covers it. A `Skydome`, `DiffuseFlat` or
    /// `NoShadeTex` material draws without fog, because the game's shaders
    /// for them have no fog step.
    pub fogged: bool,
    /// An `UberEnvBlend` material's `envBlendMaterialTileMult`: how many
    /// times the area's blend layer repeats across it, times the layer's own
    /// tiling. `None` for every other shader.
    pub env_blend_tile: Option<f32>,
    /// An `OpacityFade` material's `(min distance, max distance, opacity at
    /// the min, opacity at the max)`: the card is `OpacityFadeMinOpacity` up
    /// close and `OpacityFadeMaxOpacity` from `OpacityFadeMaxDistance` on,
    /// linear between.
    pub opacity_fade: Option<[f32; 4]>,
    /// Its palette was applied to its diffuse (a head's skin, hair or eyes,
    /// a garment's dye). A recolourable material whose palette maps are not
    /// in the install keeps the diffuse's own colours and says so in the
    /// report.
    pub recolour: bool,
    /// How its colour map is sampled, from the `.tex` beside it. `None` when
    /// the install has no `.tex` there, and the map then repeats and filters
    /// linearly on both axes the way every texture did before.
    pub sampler: Option<SamplerSpec>,
}

/// An `AnimatedVFX*` effect's parameters and extra maps (`RotationMap1`,
/// `AnimatedTexture1`, `AnimatedTexture2`).
#[derive(Debug)]
pub struct VfxLayers {
    pub rotation_map1: Option<Arc<Decoded>>,
    pub layer2: Option<Arc<Decoded>>,
    pub layer3: Option<Arc<Decoded>>,
    pub params: mat::AnimVfx,
}

/// An `AnimatedUV` effect's layers beyond its diffuse, decoded
/// ([`mat::Material::anim_layers`]). A texture the install lacks is `None`.
#[derive(Debug)]
pub struct Layers {
    pub layer1: Option<Arc<Decoded>>,
    pub layer2: Option<Arc<Decoded>>,
    pub fresnel: Option<Arc<Decoded>>,
    pub params: mat::AnimLayers,
}

#[inline]
fn f32_bits(value: f32) -> u32 {
    if value == 0.0 { 0 } else { value.to_bits() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PaletteKey {
    hue: u32,
    saturation: u32,
    brightness: u32,
    contrast: u32,
    specular: [u32; 3],
    metallic_specular: [u32; 3],
    car_paint: [u32; 4],
    metallic_adjust: [u32; 4],
    env_map_adjust: [u32; 4],
}

impl From<SurfacePalette> for PaletteKey {
    fn from(p: SurfacePalette) -> Self {
        Self {
            hue: f32_bits(p.hue),
            saturation: f32_bits(p.saturation),
            brightness: f32_bits(p.brightness),
            contrast: f32_bits(p.contrast),
            specular: p.specular.map(f32_bits),
            metallic_specular: p.metallic_specular.map(f32_bits),
            car_paint: p.car_paint.map(f32_bits),
            metallic_adjust: p.metallic_adjust.map(f32_bits),
            env_map_adjust: p.env_map_adjust.map(f32_bits),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct DyeKey {
    primary: [u8; 3],
    secondary: [u8; 3],
    paints: [PaintKey; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PaintKey {
    Colour,
    Authored(PaletteKey),
    Keep,
}

impl From<Dye> for DyeKey {
    fn from(dye: Dye) -> Self {
        Self {
            primary: dye.0,
            secondary: dye.1,
            paints: dye.2.map(|paint| match paint {
                Paint::Colour => PaintKey::Colour,
                Paint::Authored(palette) => PaintKey::Authored(palette.into()),
                Paint::Keep => PaintKey::Keep,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MatKey {
    maps: Maps,
    max_side: u32,
    path: String,
    dye: Option<DyeKey>,
    hair_dye: Option<DyeKey>,
    /// Resolved for the CPU by [`Library::cpu_maps_dyed_hair`] while the
    /// library prefers GPU textures.
    cpu: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum TexKey {
    Raw {
        min_mip: u32,
        max_side: u32,
        path: String,
    },
    Diffuse {
        max_side: u32,
        path: String,
        opacity: String,
        garment: bool,
    },
    Gloss {
        max_side: u32,
        uses_reflection: bool,
        refl_key: u32,
        path: String,
    },
    Emissive {
        max_side: u32,
        diffuse_path: String,
        rotation_path: String,
    },
    Normal {
        max_side: u32,
        path: String,
    },
    Recolour {
        max_side: u32,
        dye: Option<DyeKey>,
        diffuse_path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct GpuTexKey {
    max_side: Option<u32>,
    path: String,
    /// The normal map made from a packed rotation map, not the file's own.
    normal: bool,
}

/// One run's resolved materials and decoded textures, by file and cap, so a
/// texture a hundred props share is decoded once.
#[derive(Debug)]
pub struct Library {
    materials: HashMap<MatKey, Option<Arc<Resolved>>>,
    textures: HashMap<TexKey, Option<Arc<Decoded>>>,
    gpu_textures: HashMap<GpuTexKey, Option<Arc<dds::GpuTexture>>>,
    /// When true, static world/prop diffuse and standalone emissive maps bypass
    /// CPU decoding and return raw BC1/BC3 mip chains in `diffuse_gpu` /
    /// `emissive_gpu`. Defaults to `false` so software tools (such as `looktool`)
    /// continue receiving CPU-decoded RGBA pixels.
    prefer_gpu_textures: bool,
    /// Whether normal maps stay compressed (`normal_gpu`). It is set with
    /// `prefer_gpu_textures`, and stays on while a character's maps are
    /// decoded to be painted, because nothing paints a normal map but a scar.
    normals_on_gpu: bool,
    /// The sampler state each texture's `.tex` names, by its `.dds` path. A
    /// texture with no `.tex` beside it, or one that cannot be read, is
    /// remembered as none, so a run looks for a missing file once.
    samplers: HashMap<String, Option<SamplerSpec>>,
    /// Materials read this run.
    pub materials_read: usize,
    /// Textures decoded this run.
    pub textures_read: usize,
    /// The texels they hold.
    pub texels: usize,
    /// Textures decoded smaller than their cap because the budget was
    /// running out.
    pub shrunk: usize,
    /// The texels one run may decode.
    pub budget: usize,
    /// The width and height of each texture that [`Library::release_except`]
    /// dropped. A texture read again gets the size it had, and its texels are
    /// not counted twice.
    released: HashMap<TexKey, (u32, u32)>,
    /// Diffuses recoloured from their material's palette.
    pub recoloured: usize,
    /// SkinB materials left with the skin their texture was painted with:
    /// the game fills a head's palette numbers from the character's own
    /// skin colour, which this reader does not have.
    pub skin_kept: usize,
    /// Recolourings that could not be applied because one of their maps is
    /// not in the install, by map path.
    pub palette_missing: BTreeSet<String>,
    /// Files the install does not have, by path.
    pub missing: BTreeSet<String>,
    /// Files it has that could not be read, with the reason.
    pub failed: BTreeSet<String>,
}

impl Default for Library {
    fn default() -> Self {
        Library {
            materials: HashMap::new(),
            textures: HashMap::new(),
            gpu_textures: HashMap::new(),
            prefer_gpu_textures: false,
            normals_on_gpu: false,
            samplers: HashMap::new(),
            materials_read: 0,
            textures_read: 0,
            texels: 0,
            shrunk: 0,
            budget: TEXEL_BUDGET,
            released: HashMap::new(),
            recoloured: 0,
            skin_kept: 0,
            palette_missing: BTreeSet::new(),
            missing: BTreeSet::new(),
            failed: BTreeSet::new(),
        }
    }
}

/// What [`Library::release_except`] took out of a library. The memory is freed
/// when this is dropped, which a caller can leave to another thread.
#[derive(Debug, Default)]
pub struct Released {
    /// How many bytes of pixels that frees, each texture counted once.
    pub bytes: usize,
    materials: Vec<Arc<Resolved>>,
    textures: Vec<Arc<Decoded>>,
    gpu_textures: Vec<Arc<dds::GpuTexture>>,
}

impl Released {
    /// How many materials were taken out.
    pub fn materials(&self) -> usize {
        self.materials.len()
    }
}

/// One recolour request: what to paint, the material's own palette settings,
/// its path, the size cap, and the dye.
struct RecolourRequest<'a> {
    diffuse: &'a Arc<Decoded>,
    settings: &'a SurfaceRecolour,
    diffuse_path: &'a str,
    max_side: u32,
    dye: Option<Dye>,
}

struct RecolourOutput {
    diffuse: Arc<Decoded>,
    palettes: [SurfacePalette; 2],
    mask: Arc<Decoded>,
}

impl Library {
    /// Enables or disables zero-decode GPU-compressed (`BC1`/`BC3`) texture
    /// loading for static world/prop diffuses and standalone emissive maps,
    /// and for the normal map (`BC5`) of every material.
    pub fn set_prefer_gpu_textures(&mut self, prefer: bool) {
        self.prefer_gpu_textures = prefer;
        self.normals_on_gpu = prefer;
    }

    /// A library that may decode `budget` texels: a run keeps the default,
    /// a report can project a smaller run.
    pub fn with_budget(budget: usize) -> Self {
        Library {
            budget,
            ..Library::default()
        }
    }

    /// The sampler state `dds_path`'s own `.tex` names. `None` when the
    /// install has no `.tex` beside the texture, or it cannot be read, and the
    /// texture then samples the way the viewer's default does.
    pub fn sampler(&mut self, files: &dyn Files, dds_path: &str) -> Option<SamplerSpec> {
        if let Some(cached) = self.samplers.get(dds_path) {
            return *cached;
        }
        let made = sampler::sampler_path(dds_path).and_then(|path| {
            let bytes = files.read(&path)?.ok()?;
            let texture = fmt_swtor::tex::read(&bytes).ok()?;
            Some(sampler::sampler_of(&texture))
        });
        self.samplers.insert(dds_path.to_string(), made);
        made
    }

    /// The material a model names, at a prop's cap. `None` when the name
    /// does not resolve, is not in the install, or cannot be read; the
    /// library keeps the reason for [`Library::report`].
    pub fn named(&mut self, files: &dyn Files, name: &str) -> Option<Arc<Resolved>> {
        let path = mat::install_path(name)?;
        self.capped(files, &path, PROP_MAX_SIDE)
    }

    /// The material at an install path, at a head's cap, which is how an
    /// appearance's `index.xml` names a head's material.
    pub fn at(&mut self, files: &dyn Files, path: &str) -> Option<Arc<Resolved>> {
        self.capped(files, path, HEAD_MAX_SIDE)
    }

    /// The material at `path`, with its maps capped at `max_side`.
    pub fn capped(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
    ) -> Option<Arc<Resolved>> {
        self.capped_maps(files, path, max_side, Maps::All)
    }

    /// The same, saying which of a material's maps the caller will use.
    /// A small picture needs only the diffuse: a head's 2048-texel palette
    /// map and its rotation map cost far more than 64 texels can show.
    pub fn capped_maps(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
        maps: Maps,
    ) -> Option<Arc<Resolved>> {
        self.capped_maps_dyed(files, path, max_side, maps, None)
    }

    /// The same, with the two colours of the dye a record wears (its primary
    /// and secondary hue). A recolourable material is then painted in the
    /// dye's colours rather than in the ones its art ships with, which is
    /// what the game does when a garment carries a colour scheme.
    pub fn capped_maps_dyed(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
        maps: Maps,
        dye: Option<Dye>,
    ) -> Option<Arc<Resolved>> {
        self.capped_maps_dyed_hair(files, path, max_side, maps, dye, None)
    }

    /// Like [`capped_maps_dyed`], with an optional `hair_dye` applied only
    /// when the `.mat` uses the `HairC` shader (preventing hair-slot skin
    /// attachments or garment headbands from inheriting hair dye).
    pub fn capped_maps_dyed_hair(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
        maps: Maps,
        dye: Option<Dye>,
        hair_dye: Option<Dye>,
    ) -> Option<Arc<Resolved>> {
        let key = MatKey {
            maps,
            max_side,
            path: path.to_ascii_lowercase(),
            dye: dye.map(DyeKey::from),
            hair_dye: hair_dye.map(DyeKey::from),
            cpu: false,
        };
        if let Some(cached) = self.materials.get(&key) {
            return cached.clone();
        }
        let made = self.read(files, path, max_side, maps, dye, hair_dye);
        self.materials.insert(key, made.clone());
        made
    }

    /// Like [`Library::capped_maps_dyed_hair`], with every character map but
    /// the normal map decoded on the CPU even when the library prefers GPU
    /// textures. A caller that paints a skin colour or face layers into the
    /// pixels needs the decoded diffuse and the [`SkinPalette`], which a
    /// material resolved for the GPU does not hold. Both forms of a material
    /// are kept apart.
    pub fn cpu_maps_dyed_hair(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
        maps: Maps,
        dye: Option<Dye>,
        hair_dye: Option<Dye>,
    ) -> Option<Arc<Resolved>> {
        let mut key = MatKey {
            maps,
            max_side,
            path: path.to_ascii_lowercase(),
            dye: dye.map(DyeKey::from),
            hair_dye: hair_dye.map(DyeKey::from),
            cpu: false,
        };
        match self.materials.get(&key) {
            Some(None) => return None,
            Some(Some(cached)) if !cached.has_gpu_maps() => return Some(Arc::clone(cached)),
            _ => {}
        }
        key.cpu = true;
        if let Some(cached) = self.materials.get(&key) {
            return cached.clone();
        }
        let prefer = std::mem::replace(&mut self.prefer_gpu_textures, false);
        let made = self.read(files, path, max_side, maps, dye, hair_dye);
        self.prefer_gpu_textures = prefer;
        self.materials.insert(key, made.clone());
        made
    }

    /// The material at an install path, at a head's cap, with a dye over it.
    pub fn at_dyed(
        &mut self,
        files: &dyn Files,
        path: &str,
        dye: Option<Dye>,
    ) -> Option<Arc<Resolved>> {
        self.capped_maps_dyed(files, path, HEAD_MAX_SIDE, Maps::All, dye)
    }

    fn read(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
        maps: Maps,
        dye: Option<Dye>,
        hair_dye: Option<Dye>,
    ) -> Option<Arc<Resolved>> {
        let bytes = match files.read(path) {
            None => {
                self.missing.insert(path.to_string());
                return None;
            }
            Some(Err(error)) => {
                self.failed.insert(format!("{path}: {error}"));
                return None;
            }
            Some(Ok(bytes)) => bytes,
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            self.failed.insert(format!("{path}: the file is not text"));
            return None;
        };
        let material = match Material::read(text) {
            Ok(material) => material,
            Err(error) => {
                self.failed.insert(format!("{path}: {error}"));
                return None;
            }
        };
        self.materials_read += 1;
        let look = material.look();
        // The rotation map is the opacity of a tested or blended material
        // and the normal map of every material that names one, so it is
        // decoded either way.
        let rotation = material
            .texture("RotationMap1")
            .or_else(|| material.texture("RotationMap"));
        let all = maps == Maps::All;
        // Determine shader and recolour needs up front so static world/prop
        // diffuses that do not need CPU pixel compositing can upload directly
        // as GPU-compressed BC1/BC3 mip chains with zero CPU decompression.
        let recolour = all.then(|| material.surface_maps().recolour).flatten();
        // A skin's palette is painted when the character's colour is known,
        // not here.
        let skin_recolour = recolour.clone().filter(|settings| settings.skin);
        let recolour = recolour.filter(|settings| !settings.skin);
        let shader = if material.is(&["HairC"]) {
            ShaderKind::Hair
        } else if material.is(&["SkinB"]) {
            ShaderKind::Skin
        } else if material.is(&["Eye"]) {
            ShaderKind::Eye
        } else if material.is(&["GarmentScrolling"]) {
            ShaderKind::GarmentScrolling
        } else if material.is(&["Garment"]) {
            ShaderKind::Garment
        } else if material.is(&["Creature"]) {
            ShaderKind::Creature
        } else if material.is(&["UberHueable"]) {
            ShaderKind::UberHueable
        } else if material.is(&["AtlasBody"]) {
            ShaderKind::AtlasBody
        } else if material.is(&["AtlasHead"]) {
            ShaderKind::AtlasHead
        } else if material.is(&["HighQualityCharacter"]) {
            ShaderKind::HighQualityCharacter
        } else if material.is(&["Vegetation", "VegetationHighQuality", "Grass"]) {
            ShaderKind::Vegetation
        } else if material.is(&["Glass"]) {
            ShaderKind::Glass
        } else if material.is(&["Ice"]) {
            ShaderKind::Ice
        } else if material.is(&["Skydome"]) {
            ShaderKind::Skydome
        } else if material.is(&["OpacityFade"]) {
            ShaderKind::OpacityFade
        } else if material.is(&[
            "AnimatedFlipbook",
            "AnimatedFlipbookAlphaBlend",
            "AnimatedFlipbookHueable",
            "AnimatedFlipbookAlphaBlendHueable",
        ]) {
            ShaderKind::AnimatedFlipbook
        } else if material.is(&["Waterfall"]) {
            ShaderKind::Waterfall
        } else if material.is(&["UberScrolling"]) {
            ShaderKind::UberScrolling
        } else if material.is(&["Rock"]) {
            ShaderKind::Rock
        } else if let Some(kind) = flat_kind(&material) {
            ShaderKind::Flat(kind)
        } else {
            ShaderKind::Other
        };
        // Everything from here on is decoded at the whole body's cap. The normal
        // map above, the roughness and the glow keep the cap that was asked for.
        let asked_side = max_side;
        let whole_body = shader == ShaderKind::HighQualityCharacter;
        let max_side = if whole_body && asked_side == HEAD_MAX_SIDE {
            WHOLE_BODY_MAX_SIDE
        } else {
            asked_side
        };
        // At that size the maps stay compressed for the GPU.
        let whole_body_gpu = self.prefer_gpu_textures && whole_body && recolour.is_none();
        // The world shaders that sample the raw gloss map themselves.
        let env_blend = material.is(&["UberEnvBlend"]);
        let world_gloss = env_blend
            || material.is(&["Uber"])
            || matches!(
                shader,
                ShaderKind::Glass | ShaderKind::Ice | ShaderKind::UberScrolling | ShaderKind::Rock
            );
        let vegetation_high_quality = material.is(&["VegetationHighQuality"]);
        // A waterfall reads its packed rotation map in the shader.
        let normal_path = rotation
            .filter(|_| all && shader != ShaderKind::Waterfall)
            .map(mat::full_path);
        let (normal, normal_gpu) = match normal_path.as_deref() {
            Some(path) => match self.normal_gpu(files, path, normal_side(asked_side)) {
                Some(map) => (None, Some(map)),
                None => (self.normal(files, path, normal_side(asked_side)), None),
            },
            None => (None, None),
        };
        let use_gpu_rotation =
            (self.prefer_gpu_textures && shader == ShaderKind::Eye) || whole_body_gpu;
        let raw_rotation_gpu = if all && use_gpu_rotation {
            rotation.and_then(|packed| self.raw_gpu(files, &mat::full_path(packed), Some(max_side)))
        } else {
            None
        };
        let raw_rotation = (all
            && raw_rotation_gpu.is_none()
            && matches!(
                shader,
                ShaderKind::Eye
                    | ShaderKind::AtlasBody
                    | ShaderKind::AtlasHead
                    | ShaderKind::HighQualityCharacter
            ))
        .then(|| rotation.and_then(|packed| self.raw(files, &mat::full_path(packed), max_side)))
        .flatten();
        // Glass always takes its opacity from the rotation map. A waterfall
        // and `UberScrolling` take theirs from their moving layers.
        // The whole-body shaders test the rotation map themselves. They keep
        // another number in the diffuse's alpha (the reflection's weight, or
        // the normal's Y), so the cut-out must not replace it.
        let own_opacity = matches!(shader, ShaderKind::Waterfall | ShaderKind::UberScrolling)
            || (shader.tests_own_opacity() && !look.blended);
        let opacity_path = ((look.cut.is_some() || look.blended || shader == ShaderKind::Glass)
            && !own_opacity)
            .then(|| rotation.map(mat::full_path))
            .flatten();
        let needs_emissive_mask = all
            && material.emissive_map().is_none()
            && material.uses_emissive()
            && shader != ShaderKind::Waterfall
            && rotation.is_some();
        let gpu_hue_shader = matches!(
            shader,
            ShaderKind::Garment
                | ShaderKind::GarmentScrolling
                | ShaderKind::Hair
                | ShaderKind::Skin
        );
        let gpu_char_passthrough = self.prefer_gpu_textures
            && opacity_path.is_none()
            && !needs_emissive_mask
            && (gpu_hue_shader || (shader == ShaderKind::Eye && recolour.is_none()));
        let needs_cpu_diffuse =
            if gpu_char_passthrough || (whole_body_gpu && opacity_path.is_none()) {
                false
            } else {
                // A head's cap is a character's: skin and face paint go into the
                // decoded pixels. The sky's larger cap has nothing to paint.
                max_side == HEAD_MAX_SIDE
                    || recolour.is_some()
                    || opacity_path.is_some()
                    || needs_emissive_mask
                    || shader.is_character()
            };
        let diffuse_path = material.diffuse().map(mat::full_path);
        let mut diffuse_gpu = if self.prefer_gpu_textures && !needs_cpu_diffuse {
            diffuse_path
                .as_deref()
                .and_then(|p| self.raw_gpu(files, p, Some(max_side)))
        } else {
            None
        };
        let mut diffuse = if shader == ShaderKind::Glass {
            diffuse_path
                .as_deref()
                .and_then(|d| self.glass_surface(files, d, opacity_path.as_deref(), max_side))
        } else if diffuse_gpu.is_none() {
            material.diffuse().and_then(|d| {
                let garment = matches!(shader, ShaderKind::Garment | ShaderKind::GarmentScrolling);
                self.diffuse(files, d, opacity_path.as_deref(), garment, max_side)
            })
        } else {
            None
        };
        // The sampler comes from the `.tex` beside the diffuse, and the maps
        // beside it share its sampler in the install.
        let sampler = diffuse_path.as_deref().and_then(|p| self.sampler(files, p));
        let uses_reflection = material.uses_reflection();
        let reflection_intensity = material.reflection_intensity();
        let reflection_blur = material.reflection_blur_intensity();
        let reflection_contrast = material.reflection_contrast();
        let reflection_spec = material.reflection_spec_influence();
        let (vegetation_params1, vegetation_params2) = vegetation_params(&material);
        let effective_reflection =
            reflection_intensity * (1.0 - reflection_contrast.clamp(0.0, 1.0) * 0.5);
        let world_gloss_gpu = self.prefer_gpu_textures
            && (world_gloss || vegetation_high_quality)
            && recolour.is_none();
        let mut gloss_gpu = if all && (gpu_char_passthrough || world_gloss_gpu || whole_body_gpu) {
            material
                .texture("GlossMap")
                .and_then(|g| self.raw_gpu(files, &mat::full_path(g), Some(max_side)))
        } else {
            None
        };
        // The whole-body shader reads its metallic strength from this map.
        let mut roughness = if gloss_gpu.is_none() || whole_body_gpu {
            all.then(|| {
                material.texture("GlossMap").and_then(|gloss| {
                    self.roughness(
                        files,
                        &mat::full_path(gloss),
                        asked_side,
                        uses_reflection,
                        effective_reflection,
                    )
                })
            })
            .flatten()
        } else {
            None
        };
        let mut gloss = if gloss_gpu.is_none() {
            all.then(|| {
                material
                    .texture("GlossMap")
                    .and_then(|g| self.raw(files, &mat::full_path(g), max_side))
            })
            .flatten()
        } else {
            None
        };
        let mut world = WorldSurface {
            reads_gloss: world_gloss,
            gloss_path: (world_gloss && gloss_gpu.is_some())
                .then(|| material.texture("GlossMap").map(mat::full_path))
                .flatten(),
            glass_params: material
                .vector::<4>("GlassParams", 0.0)
                .unwrap_or([1.0, 1.0, 0.0, 0.0]),
            alpha_max: material.float("DiffuseTextureAlphaMax").unwrap_or(1.0),
            ..WorldSurface::default()
        };
        if all && env_blend {
            world.detail_path = rotation.map(mat::full_path);
            world.detail_use = DetailUse::Crevice;
        } else if all
            && world_gloss
            && uses_reflection
            && shader != ShaderKind::Glass
            && opacity_path.is_some()
        {
            world.detail_path = diffuse_path.clone();
            world.detail_use = DetailUse::ReflectionMask;
        }
        if let Some(path) = world.detail_path.clone() {
            world.detail = self.world_map(files, &path, max_side);
        }
        if all {
            world.layers = self.world_layers(files, &material, shader, max_side);
        }
        let mut recoloured = false;
        let mut palette_mask: Option<Arc<Decoded>> = None;
        let mut palette_map_gpu: Option<Arc<dds::GpuTexture>> = None;
        let mut palette_mask_gpu: Option<Arc<dds::GpuTexture>> = None;
        let mut gpu_palettes: Option<[mat::SurfacePalette; 2]> = None;
        let effective_dye = if shader == ShaderKind::Hair {
            dye.or(hair_dye)
        } else {
            dye
        };
        if gpu_char_passthrough && gpu_hue_shader {
            if let (Some(settings), Some(diff_path)) = (recolour.as_ref(), diffuse_path.as_deref())
            {
                if let Some((palettes, map_gpu, mask_gpu)) =
                    self.recolour_gpu_inputs(files, settings, diff_path, max_side, effective_dye)
                {
                    gpu_palettes = Some(palettes);
                    palette_map_gpu = Some(map_gpu);
                    palette_mask_gpu = Some(mask_gpu);
                    recoloured = true;
                    // The shader works the metallic strength out from the
                    // mask. An uncompressed gloss map also made a roughness
                    // map, whose reflection strength would override it.
                    roughness = None;
                }
            }
        }
        // Fallback to CPU recolouring when GPU HuePixel inputs were not used
        // (e.g. non-BCn palette/mask maps or non-GPU-hueable shaders).
        let palette = if !recoloured {
            if recolour.is_some() {
                diffuse_gpu = None;
                gloss_gpu = None;
                if diffuse.is_none() {
                    diffuse = material.diffuse().and_then(|d| {
                        let garment =
                            matches!(shader, ShaderKind::Garment | ShaderKind::GarmentScrolling);
                        self.diffuse(files, d, opacity_path.as_deref(), garment, max_side)
                    });
                }
                if all && roughness.is_none() {
                    roughness = material.texture("GlossMap").and_then(|gloss| {
                        self.roughness(
                            files,
                            &mat::full_path(gloss),
                            max_side,
                            uses_reflection,
                            effective_reflection,
                        )
                    });
                }
                if all && gloss.is_none() {
                    gloss = material
                        .texture("GlossMap")
                        .and_then(|g| self.raw(files, &mat::full_path(g), max_side));
                }
            }
            match (&diffuse, recolour.as_ref(), diffuse_path.as_deref()) {
                (Some(diffuse), Some(settings), Some(diff_path)) => {
                    let diffuse = Arc::clone(diffuse);
                    self.recoloured(
                        files,
                        &RecolourRequest {
                            diffuse: &diffuse,
                            settings,
                            diffuse_path: diff_path,
                            max_side,
                            dye: effective_dye,
                        },
                    )
                }
                _ => None,
            }
        } else {
            None
        };
        let mut garment_metallic_active = false;
        if let Some(recoloured_out) = palette {
            diffuse = Some(recoloured_out.diffuse);
            recoloured = true;
            if let Some(raw_gloss) = gloss.as_ref() {
                let tinted_gloss = Arc::new(palette::recolour_gloss(
                    raw_gloss,
                    &Recolour {
                        palettes: recoloured_out.palettes,
                        palette_map: None,
                        mask: &recoloured_out.mask,
                    },
                    matches!(shader, ShaderKind::Garment | ShaderKind::GarmentScrolling),
                ));
                if matches!(shader, ShaderKind::Garment | ShaderKind::GarmentScrolling) {
                    roughness = Some(Arc::new(palette::garment_metallic_roughness(
                        &tinted_gloss,
                        &recoloured_out.mask,
                        &recoloured_out.palettes,
                    )));
                    garment_metallic_active = true;
                }
                gloss = Some(tinted_gloss);
            }
            palette_mask = Some(recoloured_out.mask);
        }
        let mut emissive_gpu = None;
        let emissive = if all {
            if let Some(map) = material.emissive_map() {
                let full = mat::full_path(map);
                if self.prefer_gpu_textures {
                    emissive_gpu = self.raw_gpu(files, &full, None);
                }
                if emissive_gpu.is_none() {
                    self.raw(files, &full, max_side)
                } else {
                    None
                }
            } else if material.uses_emissive() {
                // The glow is the diffuse's own colour, which glass drops
                // from the map it draws.
                // A diffuse left compressed is decoded for the glow alone.
                let compressed = diffuse.is_none() && diffuse_gpu.is_some();
                let glow_side = if compressed { asked_side } else { max_side };
                let glowing = if shader == ShaderKind::Glass || compressed {
                    diffuse_path
                        .as_deref()
                        .and_then(|path| self.raw(files, path, glow_side))
                } else {
                    diffuse.clone()
                };
                match (&glowing, rotation, material.diffuse()) {
                    (Some(diffuse), Some(packed), Some(diff_name)) => self.emissive_masked(
                        files,
                        diffuse,
                        &mat::full_path(diff_name),
                        &mat::full_path(packed),
                        glow_side,
                    ),
                    _ => None,
                }
            } else {
                None
            }
        } else {
            None
        };
        let anim = material.anim_uv();
        // `DiffuseFlat` multiplies its texture by `diffuseFlatColorProp` and
        // draws it unlit.
        let flat_unlit = material.is(&["DiffuseFlat", "DiffuseFlatHueable"]);
        // `NoShadeTex` and `NoShadeTexFogged` draw their texture unlit; only
        // the second puts the room's fog over it.
        let no_shade = material.is(&["NoShadeTex", "NoShadeTexFogged"]);
        let tint = if flat_unlit {
            material
                .vector::<4>("diffuseFlatColorProp", 1.0)
                .unwrap_or([1.0; 4])
        } else {
            anim.map_or([1.0; 4], |a| a.tint)
        };
        let uv_scroll = anim
            .map(|a| a.scroll)
            .filter(|s| s[0].abs() > 1e-5 || s[1].abs() > 1e-5);
        let uv_rotation = anim
            .filter(|a| a.rotation_speed.abs() > 1e-5)
            .map(|a| (a.rotation_speed, a.rotation_pivot));
        // `Rock` scales only its detail normal by the authored tiling.
        let uv_scale = material.uv_scale().filter(|_| shader != ShaderKind::Rock);
        let is_skydome = material.is(&["Skydome"]);
        let hdr_gain = if let Some(a) = anim {
            (a.bloom_gain * 1.6).clamp(1.0, 3.0)
        } else if look.glows && !is_skydome && shader != ShaderKind::Flat(FlatKind::Emissive) {
            1.4
        } else {
            1.0
        };
        let anim_flipbook = material.anim_flipbook();
        let is_fx_alpha_blend = material.is(&[
            "AnimatedVFXAlphaBlend",
            "AnimatedVFXAlphaBlendHueable",
            "AnimatedUVAlphaBlend",
            "AnimatedUVAlphaBlendHueable",
            "AnimatedFlipbookAlphaBlend",
            "AnimatedFlipbookAlphaBlendHueable",
        ]);
        let alpha_mode = if material.additive() {
            Alpha::Add
        } else if material.multiply() {
            Alpha::Multiply
        } else if is_fx_alpha_blend {
            Alpha::Blend
        } else if shader == ShaderKind::Waterfall {
            // Both alpha modes its materials name draw it see-through.
            Alpha::Blend
        } else if shader == ShaderKind::Skin {
            // SkinB uses diffuse alpha as the rim-light mask rather than
            // opacity; honouring AlphaMode=Test punches holes in faces such
            // as the Bith mouth/eye region.
            Alpha::Opaque
        } else {
            alpha(&look)
        };
        let flush = material
            .vector::<3>("FlushTone", 0.0)
            .unwrap_or([0.85, 0.35, 0.25]);
        let character = CharacterParams {
            flesh_brightness: material.float("FleshBrightness").unwrap_or(0.1),
            flush_tone: flush,
            rim_width: material.float("RimWidth").unwrap_or(1.5),
            rim_strength: material.float("RimStrength").unwrap_or(0.5),
        };
        let direction = if matches!(
            shader,
            ShaderKind::Hair
                | ShaderKind::Creature
                | ShaderKind::AtlasBody
                | ShaderKind::AtlasHead
                | ShaderKind::HighQualityCharacter
        ) {
            material
                .texture("DirectionMap")
                .and_then(|name| self.raw(files, &mat::full_path(name), max_side))
        } else {
            None
        };
        if palette_mask.is_none()
            && matches!(
                shader,
                ShaderKind::Creature | ShaderKind::UberHueable | ShaderKind::HighQualityCharacter
            )
        {
            palette_mask = material
                .texture("PaletteMaskMap")
                .and_then(|name| self.raw(files, &mat::full_path(name), max_side));
        }
        let animated_texture1 =
            if all && matches!(shader, ShaderKind::GarmentScrolling | ShaderKind::AtlasBody) {
                material
                    .animated_texture1()
                    .and_then(|name| self.raw(files, &mat::full_path(name), max_side))
            } else {
                None
            };
        let scrolling_uv_speed = material.scrolling_uv_speed();
        let uses_fur = material.uses_fur();
        let skin_detail_smoothing = material.skin_detail_smoothing();
        let hue1 = material.hue1().unwrap_or([0.0; 4]);
        let hue2 = material.hue2().unwrap_or([0.0; 4]);
        // An effect that draws more than its diffuse (a light's fog, a god
        // ray) blends its layers in its own shader, which scrolls each.
        let layers = material.anim_layers().map(|params| Layers {
            layer1: self.raw(files, &params.layer1, max_side),
            layer2: params
                .layer2
                .as_deref()
                .and_then(|p| self.raw(files, p, max_side)),
            fresnel: params
                .fresnel
                .as_deref()
                .and_then(|p| self.raw(files, p, max_side)),
            params,
        });
        let vfx_layers = material.anim_vfx().map(|params| VfxLayers {
            rotation_map1: params
                .rotation_map1
                .as_deref()
                .and_then(|p| self.raw(files, p, max_side)),
            layer2: params
                .animated_texture1
                .as_deref()
                .and_then(|p| self.raw(files, p, max_side)),
            layer3: params
                .animated_texture2
                .as_deref()
                .and_then(|p| self.raw(files, p, max_side)),
            params,
        });
        let (uv_scroll, uv_rotation) =
            if layers.is_some() || vfx_layers.is_some() || anim_flipbook.is_some() {
                (None, None)
            } else {
                (uv_scroll, uv_rotation)
            };
        let age_map = if shader == ShaderKind::Skin {
            material
                .texture("AgeMap")
                .and_then(|name| self.raw(files, &mat::full_path(name), max_side))
        } else {
            None
        };
        let wrinkles = if matches!(shader, ShaderKind::Skin | ShaderKind::HighQualityCharacter) {
            material.wrinkles()
        } else {
            None
        };
        let wrinkle_map = wrinkles
            .as_ref()
            .and_then(|w| self.raw(files, &mat::full_path(&w.map), max_side));
        let wrinkle_mask = wrinkles
            .as_ref()
            .and_then(|w| w.mask.as_deref())
            .and_then(|name| self.raw(files, &mat::full_path(name), max_side));
        let (wrinkle_intensity, wrinkle_mult1, wrinkle_mult2) =
            wrinkles.as_ref().map_or((0.0, [0.0; 4], [0.0; 4]), |w| {
                (w.intensity, w.mult1, w.mult2)
            });
        let takes_skin = material.texture("PaletteMaskMap").is_none_or(|mask| {
            let mask = mask.to_ascii_lowercase().replace('\\', "/");
            !(mask.contains("defaultassets/") && mask.contains("black"))
        });
        if gpu_char_passthrough && shader == ShaderKind::Skin {
            if let (Some(settings), Some(diff_path)) =
                (skin_recolour.as_ref(), diffuse_path.as_deref())
            {
                if let Some((palettes, map_gpu, mask_gpu)) =
                    self.recolour_gpu_inputs(files, settings, diff_path, max_side, None)
                {
                    gpu_palettes = Some(palettes);
                    palette_map_gpu = Some(map_gpu);
                    palette_mask_gpu = Some(mask_gpu);
                    roughness = None;
                }
            }
        }
        if gpu_palettes.is_none() && shader == ShaderKind::Skin && skin_recolour.is_some() {
            diffuse_gpu = None;
            gloss_gpu = None;
            if diffuse.is_none() {
                diffuse = material
                    .diffuse()
                    .and_then(|d| self.diffuse(files, d, opacity_path.as_deref(), false, max_side));
            }
            if all && roughness.is_none() {
                roughness = material.texture("GlossMap").and_then(|gloss| {
                    self.roughness(
                        files,
                        &mat::full_path(gloss),
                        max_side,
                        uses_reflection,
                        effective_reflection,
                    )
                });
            }
            if all && gloss.is_none() {
                gloss = material
                    .texture("GlossMap")
                    .and_then(|g| self.raw(files, &mat::full_path(g), max_side));
            }
        }
        let skin_palette = if gpu_palettes.is_none() {
            match (skin_recolour, diffuse_path.as_deref()) {
                (Some(settings), Some(diff_path)) => {
                    let skin = self.skin_palette(files, &settings, diff_path, max_side);
                    if skin.is_none() {
                        self.skin_kept += 1;
                    }
                    skin
                }
                _ => None,
            }
        } else {
            None
        };
        let mut skin_raw_gloss = None;
        if let Some(skin_pal) = skin_palette.as_ref() {
            if let Some(raw_gloss) = gloss.as_ref() {
                skin_raw_gloss = Some(Arc::clone(raw_gloss));
                gloss = Some(Arc::new(skin_pal.recolour_gloss(raw_gloss)));
            }
            palette_mask = Some(Arc::clone(&skin_pal.mask));
        }
        Some(Arc::new(Resolved {
            layers,
            takes_skin,
            skin_palette,
            path: path.to_string(),
            cap: asked_side,
            shader,
            character,
            diffuse,
            diffuse_gpu,
            roughness,
            gloss,
            gloss_gpu,
            skin_raw_gloss,
            normal,
            normal_gpu,
            normal_path,
            raw_rotation,
            raw_rotation_gpu,
            palette_mask,
            palette_map_gpu,
            palette_mask_gpu,
            gpu_palettes,
            diffuse_path,
            emissive,
            emissive_gpu,
            direction,
            age_map,
            wrinkle_map,
            wrinkle_mask,
            wrinkle_intensity,
            wrinkle_mult1,
            wrinkle_mult2,
            uses_fur,
            skin_detail_smoothing,
            hue1,
            hue2,
            animated_texture1,
            scrolling_uv_speed,
            world,
            metallic: uses_reflection || garment_metallic_active,
            uses_reflection,
            reflection_intensity,
            reflection_blur,
            reflection_contrast,
            reflection_spec,
            vfx_layers,
            anim_flipbook,
            tint,
            uv_scroll,
            vegetation_params1,
            vegetation_params2,
            vegetation_high_quality,
            uv_rotation,
            uv_scale,
            hdr_gain,
            alpha: alpha_mode,
            two_sided: look.two_sided,
            decal: material.decal,
            // A multiply decal's texture is the darkening itself: lighting
            // it would darken the floor twice.
            unlit: look.glows
                || alpha_mode == Alpha::Multiply
                || flat_unlit
                || no_shade
                || matches!(shader, ShaderKind::Flat(_)),
            skydome: is_skydome,
            fogged: !(is_skydome || flat_unlit || material.is(&["NoShadeTex"])),
            env_blend_tile: material
                .is(&["UberEnvBlend"])
                .then(|| material.float("envBlendMaterialTileMult").unwrap_or(1.0)),
            opacity_fade: material.is(&["OpacityFade"]).then(|| {
                [
                    material.float("OpacityFadeMinDistance").unwrap_or(0.0),
                    material.float("OpacityFadeMaxDistance").unwrap_or(25.0),
                    material.float("OpacityFadeMinOpacity").unwrap_or(0.0),
                    material.float("OpacityFadeMaxOpacity").unwrap_or(1.0),
                ]
            }),
            recolour: recoloured,
            sampler,
        }))
    }

    /// The diffuse's pixels, with the rotation map's red channel as its
    /// opacity when the material is tested or blended. A `garment` always
    /// takes it from there: a garment's diffuse alpha is its shine, not a
    /// cut-out, so a tested garment whose rotation map has no red is solid.
    fn diffuse(
        &mut self,
        files: &dyn Files,
        diffuse: &str,
        opacity: Option<&str>,
        garment: bool,
        max_side: u32,
    ) -> Option<Arc<Decoded>> {
        let path = mat::full_path(diffuse);
        let Some(opacity) = opacity else {
            return self.raw(files, &path, max_side);
        };
        let opacity_path = mat::full_path(opacity);
        let key = TexKey::Diffuse {
            max_side,
            path: path.clone(),
            opacity: opacity_path.clone(),
            garment,
        };
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        let made = self.raw(files, &path, max_side).and_then(|diffuse| {
            // A rotation map whose red channel is empty carries no
            // opacity (`tyt_speedtree_main_pine02_leaf_n` is all zero
            // there): its "255 - red" would make the whole card solid,
            // and the diffuse's own alpha holds the cut-out instead.
            let opacity = self.raw(files, &opacity_path, max_side)?;
            if garment || carries_opacity(&opacity) {
                dds::with_opacity(&diffuse, &opacity).map(Arc::new)
            } else {
                Some(Arc::clone(&diffuse))
            }
        });
        self.textures.insert(key, made.clone());
        made
    }

    /// A map a world shader samples as the file has it.
    fn world_map(&mut self, files: &dyn Files, path: &str, max_side: u32) -> Option<WorldMap> {
        if self.prefer_gpu_textures
            && let Some(map) = self.raw_gpu(files, path, Some(max_side))
        {
            return Some(WorldMap::Gpu(map));
        }
        self.raw(files, path, max_side).map(WorldMap::Cpu)
    }

    /// The second maps and the numbers of the world shaders that have them.
    fn world_layers(
        &mut self,
        files: &dyn Files,
        material: &Material,
        shader: ShaderKind,
        max_side: u32,
    ) -> Option<WorldLayers> {
        let mut map = |semantic: &str| {
            material
                .texture(semantic)
                .and_then(|name| self.world_map(files, &mat::full_path(name), max_side))
        };
        let numbers =
            |semantic: &str, or: [f32; 4]| material.vector::<4>(semantic, 0.0).unwrap_or(or);
        match shader {
            ShaderKind::Waterfall => Some(WorldLayers {
                normal2: map("RotationMap1"),
                mask2: map("AnimatedTexture2"),
                numbers: [
                    numbers("waterfallParams1", [0.0, 0.0, 1.0, 1.0]),
                    numbers("waterfallParams2", [0.0, 0.0, 1.0, 1.0]),
                    numbers("waterfallParams3", [0.0, 0.0, 1.0, 0.0]),
                    numbers("waterfallParams4", [0.0, 0.0, 1.0, 1.0]),
                    numbers("waterfallParams5", [0.0, 0.0, 1.0, 1.0]),
                    {
                        let [r, g, b, _] = numbers("diffuseFlatColorProp", [0.0; 4]);
                        [r, g, b, f32::from(u8::from(material.uses_emissive()))]
                    },
                ],
                ..WorldLayers::default()
            }),
            ShaderKind::UberScrolling => {
                let set = |i: usize| {
                    let scroll = material
                        .vector::<2>(&format!("animTexUVScrollSpeed{i}"), 0.0)
                        .unwrap_or([0.0; 2]);
                    let pivot = material
                        .vector::<2>(&format!("animTexRotationPivot{i}"), 0.0)
                        .unwrap_or([0.5; 2]);
                    [scroll[0], scroll[1], pivot[0], pivot[1]]
                };
                let turn = |i: usize| {
                    material
                        .float(&format!("animTexRotationSpeed{i}"))
                        .unwrap_or(0.0)
                };
                Some(WorldLayers {
                    diffuse2: map("DiffuseMap2"),
                    normal2: map("RotationMap2"),
                    gloss2: map("GlossMap2"),
                    mask2: map("AnimatedTexture2"),
                    numbers: [
                        set(0),
                        set(1),
                        set(2),
                        [turn(0), turn(1), turn(2), 0.0],
                        [0.0; 4],
                        [0.0; 4],
                    ],
                })
            }
            ShaderKind::Rock => {
                let [u, v] = material.uv_scale().unwrap_or([1.0; 2]);
                let scale = material.float("RockProjectionScale").unwrap_or(1.0);
                Some(WorldLayers {
                    diffuse2: map("DiffuseMap2"),
                    normal2: map("RotationMap2"),
                    numbers: [
                        numbers("RockProjectionColor", [0.0; 4]),
                        [scale, u, v, 0.0],
                        [0.0; 4],
                        [0.0; 4],
                        [0.0; 4],
                        [0.0; 4],
                    ],
                    ..WorldLayers::default()
                })
            }
            ShaderKind::Flat(kind) => {
                let [glow, bloom, ..] = numbers("BloomMaterialParams", [1.0, 0.0, 0.0, 0.0]);
                let cut = material.look().cut.unwrap_or(0.0);
                let most = material.float("DiffuseTextureAlphaMax").unwrap_or(1.0);
                let mut out = WorldLayers::default();
                out.numbers[0] = material
                    .vector::<4>("diffuseFlatColorProp", 1.0)
                    .unwrap_or([1.0; 4]);
                out.numbers[1] = [cut, glow, bloom, most];
                match kind {
                    FlatKind::Fogged
                    | FlatKind::Emissive
                    | FlatKind::Plain
                    | FlatKind::Unshaded => {}
                    FlatKind::Parallax => {
                        out.mask2 = map("DiffuseMap2");
                        out.numbers[2][0] = material
                            .float("ParallaxHeightMultiplier")
                            .filter(|_| out.mask2.is_some())
                            .unwrap_or(0.0);
                    }
                    FlatKind::Transition => {
                        out.diffuse2 = map("DiffuseMap2");
                        out.mask2 = map("AnimatedTexture1");
                        out.numbers[2] = numbers("SDFTransitionParams", [1.0, 0.0, 1.0, 0.0]);
                        out.numbers[3] = numbers("SDFTransitionKeys", [0.0, 0.0, 1.0, 1.0]);
                    }
                    FlatKind::Cloud => {
                        out.mask2 = map("AnimatedTexture2");
                        out.numbers[2] = numbers("cloudParams1", [0.0, 0.0, 1.0, 0.0]);
                        out.numbers[3] = numbers("cloudParams2", [0.0, 0.0, 1.0, 1.0]);
                        out.numbers[4] = numbers("cloudParams3", [0.0; 4]);
                        out.numbers[5] = numbers("cloudParams4", [1.0, 1.0, 1000.0, 0.0]);
                    }
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// What `Glass` reads of its diffuse and rotation maps: the diffuse's
    /// alpha, which weighs the reflection, as a grey colour, and the opacity
    /// from the rotation map's red channel in alpha. The game's shader never
    /// reads the diffuse's own colour.
    fn glass_surface(
        &mut self,
        files: &dyn Files,
        diffuse: &str,
        opacity: Option<&str>,
        max_side: u32,
    ) -> Option<Arc<Decoded>> {
        let raw = self.raw(files, diffuse, max_side)?;
        let covered = opacity
            .and_then(|path| self.raw(files, path, max_side))
            .and_then(|opacity| dds::with_opacity(&raw, &opacity));
        let grey = |raw: &[u8], covered: Option<&[u8]>| -> Vec<u8> {
            raw.chunks_exact(4)
                .enumerate()
                .flat_map(|(i, px)| {
                    let a = covered.map_or(255, |c| c[i * 4 + 3]);
                    [px[3], px[3], px[3], a]
                })
                .collect()
        };
        let mips = match &covered {
            Some(c) if c.mips.len() == raw.mips.len() => raw
                .mips
                .iter()
                .zip(&c.mips)
                .map(|(r, c)| grey(r, Some(c)))
                .collect(),
            Some(_) => Vec::new(),
            None => raw.mips.iter().map(|r| grey(r, None)).collect(),
        };
        Some(Arc::new(Decoded {
            width: raw.width,
            height: raw.height,
            rgba: grey(&raw.rgba, covered.as_ref().map(|c| c.rgba.as_slice())),
            mips,
        }))
    }

    /// A gloss map as the metallic-roughness texture a renderer reads.
    fn roughness(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
        uses_reflection: bool,
        reflection_intensity: f32,
    ) -> Option<Arc<Decoded>> {
        let refl_key = if uses_reflection {
            (reflection_intensity.clamp(0.0, 10.0) * 100.0).round() as u32
        } else {
            0
        };
        let key = TexKey::Gloss {
            max_side,
            uses_reflection,
            refl_key,
            path: path.to_string(),
        };
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        let made = self.raw(files, path, max_side).map(|gloss| {
            Arc::new(dds::metallic_roughness_from_gloss(
                &gloss,
                uses_reflection,
                reflection_intensity,
            ))
        });
        self.textures.insert(key, made.clone());
        made
    }

    /// Builds an emissive texture from `diffuse` masked by the blue channel of
    /// the packed rotation map at `rotation_path`.
    fn emissive_masked(
        &mut self,
        files: &dyn Files,
        diffuse: &Arc<Decoded>,
        diffuse_path: &str,
        rotation_path: &str,
        max_side: u32,
    ) -> Option<Arc<Decoded>> {
        let key = TexKey::Emissive {
            max_side,
            diffuse_path: diffuse_path.to_string(),
            rotation_path: rotation_path.to_string(),
        };
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        let made = self
            .raw(files, rotation_path, max_side)
            .and_then(|packed| dds::emissive_from_mask(diffuse, &packed))
            .map(Arc::new);
        self.textures.insert(key, made.clone());
        made
    }

    /// A packed rotation map as the tangent-space normal map a renderer
    /// samples.
    fn normal(&mut self, files: &dyn Files, path: &str, max_side: u32) -> Option<Arc<Decoded>> {
        let key = TexKey::Normal {
            max_side,
            path: path.to_string(),
        };
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        let made = self
            .raw(files, path, max_side)
            .map(|packed| Arc::new(dds::unpacked_normal(&packed)));
        self.textures.insert(key, made.clone());
        made
    }

    /// A packed rotation map as a compressed normal map, made from the blocks
    /// of its file ([`dds::normal_blocks`]). `None` when the library decodes
    /// its normal maps, or when the file has to be decoded.
    fn normal_gpu(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
    ) -> Option<Arc<dds::GpuTexture>> {
        if !self.normals_on_gpu {
            return None;
        }
        let key = GpuTexKey {
            max_side: Some(max_side),
            path: path.to_string(),
            normal: true,
        };
        if let Some(cached) = self.gpu_textures.get(&key) {
            return cached.clone();
        }
        let bytes = files.read(path)?.ok()?;
        let made = dds::read_gpu(&bytes, Some(max_side))
            .ok()
            .and_then(|packed| dds::normal_blocks(&packed))
            .map(|map| {
                self.textures_read += 1;
                Arc::new(map)
            });
        self.gpu_textures.insert(key, made.clone());
        made
    }

    /// The pixels of `made`'s normal map, which are decoded now when the map
    /// was left compressed. A scar is worked into them.
    pub fn decoded_normal(&mut self, files: &dyn Files, made: &Resolved) -> Option<Arc<Decoded>> {
        made.normal.clone().or_else(|| {
            let path = made.normal_path.as_deref()?;
            self.normal(files, path, normal_side(made.cap))
        })
    }

    /// The diffuse with its material's palette applied, or `None` when one
    /// of the palette's maps is not in the install: a recolouring that
    /// cannot be done is named, never approximated from a missing map.
    /// Resolves GPU-compressed `_h.dds` and `_m.dds` textures along with the
    /// effective `[palette1, palette2]` for GPU `HuePixel` evaluation without
    /// running CPU pixel recolouring.
    fn recolour_gpu_inputs(
        &mut self,
        files: &dyn Files,
        settings: &SurfaceRecolour,
        diffuse_path: &str,
        max_side: u32,
        dye: Option<Dye>,
    ) -> Option<(
        [mat::SurfacePalette; 2],
        Arc<dds::GpuTexture>,
        Arc<dds::GpuTexture>,
    )> {
        let mut found = [None, None];
        for (slot, name) in found
            .iter_mut()
            .zip([&settings.palette_map, &settings.mask_map])
        {
            let candidates = recolour_candidates(diffuse_path, name);
            match candidates.iter().find(|path| files.exists(path)) {
                Some(path) => *slot = Some(path.clone()),
                None => {
                    for path in candidates {
                        self.palette_missing.insert(path);
                    }
                }
            }
        }
        let [palette_map_path, mask_path] = found;
        let (Some(palette_map_path), Some(mask_path)) = (palette_map_path, mask_path) else {
            return None;
        };
        let palette_map_gpu = self.raw_gpu(files, &palette_map_path, Some(max_side))?;
        let mask_gpu = self.raw_gpu(files, &mask_path, Some(max_side))?;
        let palettes = if let Some(dye) = dye {
            let map = self.raw_mip(files, &palette_map_path, 1, max_side);
            let mask = self.raw(files, &mask_path, max_side);
            match (map.as_deref(), mask.as_deref()) {
                (Some(map), Some(mask)) => Self::dyed_palettes(&settings.palettes, map, mask, dye),
                _ => settings.palettes,
            }
        } else {
            settings.palettes
        };
        Some((palettes, palette_map_gpu, mask_gpu))
    }

    fn recoloured(
        &mut self,
        files: &dyn Files,
        request: &RecolourRequest,
    ) -> Option<RecolourOutput> {
        let RecolourRequest {
            diffuse,
            settings,
            diffuse_path,
            max_side,
            dye,
        } = *request;
        let key = TexKey::Recolour {
            max_side,
            dye: dye.map(DyeKey::from),
            diffuse_path: diffuse_path.to_string(),
        };
        let mut found = [None, None];
        for (slot, name) in found
            .iter_mut()
            .zip([&settings.palette_map, &settings.mask_map])
        {
            let candidates = recolour_candidates(diffuse_path, name);
            match candidates.iter().find(|path| files.exists(path)) {
                Some(path) => *slot = Some(path.clone()),
                None => {
                    for path in candidates {
                        self.palette_missing.insert(path);
                    }
                }
            }
        }
        let [palette_map, mask] = found;
        let (Some(palette_map), Some(mask)) = (palette_map, mask) else {
            self.textures.insert(key, None);
            return None;
        };
        let palette_map = self.raw_mip(files, &palette_map, 1, max_side);
        let mask = self.raw(files, &mask, max_side)?;
        let palettes = match (dye, palette_map.as_deref()) {
            (Some(dye), Some(map)) => Self::dyed_palettes(&settings.palettes, map, &mask, dye),
            _ => settings.palettes,
        };
        if let Some(Some(cached)) = self.textures.get(&key) {
            return Some(RecolourOutput {
                diffuse: Arc::clone(cached),
                palettes,
                mask,
            });
        }
        let recoloured = Arc::new(palette::recolour(
            diffuse,
            &Recolour {
                palettes,
                palette_map: palette_map.as_deref(),
                mask: &mask,
            },
        ));
        self.recoloured += 1;
        self.textures.insert(key, Some(Arc::clone(&recoloured)));
        Some(RecolourOutput {
            diffuse: recoloured,
            palettes,
            mask,
        })
    }

    /// A skin material's palette map (at mip 1) and mask, found beside its
    /// diffuse as a garment's are. `None` when the install lacks either.
    fn skin_palette(
        &mut self,
        files: &dyn Files,
        settings: &SurfaceRecolour,
        diffuse_path: &str,
        max_side: u32,
    ) -> Option<SkinPalette> {
        let palette_path = recolour_candidates(diffuse_path, &settings.palette_map)
            .into_iter()
            .find(|path| files.exists(path))?;
        let mask_path = recolour_candidates(diffuse_path, &settings.mask_map)
            .into_iter()
            .find(|path| files.exists(path))?;
        let map = self.raw_mip(files, &palette_path, 1, max_side)?;
        let mask = self.raw(files, &mask_path, max_side)?;
        // A mask that leaves everything out paints nothing.
        let means = palette::mean_texels(&map, &mask);
        means[0]?;
        Some(SkinPalette {
            map,
            mask,
            palettes: settings.palettes,
            means,
        })
    }

    /// A material's palettes with a dye's in place of the numbers its art
    /// holds, each half on its own. A garment dye from the install brings the game's own numbers,
    /// which are used as they are. A dye known only by its colours has its
    /// numbers worked out from the palette map: the mean map texel under each
    /// palette is the colour the art was painted in, and the numbers are the
    /// step from that texel to the dye's colour.
    fn dyed_palettes(
        settings: &[SurfacePalette; 2],
        map: &Decoded,
        mask: &Decoded,
        dye: Dye,
    ) -> [SurfacePalette; 2] {
        if let Some(palettes) = dye.palettes() {
            return palettes;
        }
        let means = palette::mean_texels(map, mask);
        let fallback = means[0].or(means[1]).unwrap_or([1.0, 0.5, 0.5, 0.7]);
        let mut out = *settings;
        for (((palette, target), mean), paint) in
            out.iter_mut().zip([dye.0, dye.1]).zip(means).zip(dye.2)
        {
            match paint {
                Paint::Colour => {}
                Paint::Authored(authored) => {
                    *palette = authored;
                    continue;
                }
                Paint::Keep => continue,
            }
            let (hue, saturation, brightness, contrast) =
                palette::numbers_for(mean.unwrap_or(fallback), target);
            palette.hue = hue;
            palette.saturation = saturation;
            palette.brightness = brightness;
            palette.contrast = contrast;
        }
        out
    }

    /// A `.dds` file's pixels, read from the install, capped, and shrunk if
    /// the run's budget cannot hold them. One file is decoded once: the
    /// opacity, the normal and the roughness are all made from these
    /// pixels, so a tested material does not pay for its rotation map
    /// twice.
    /// A texture's pixels by its install path, capped at `max_side`, decoded
    /// once per run. This is how a face's paint layers are read.
    pub fn texture(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: u32,
    ) -> Option<Arc<Decoded>> {
        self.raw(files, path, max_side)
    }

    fn raw_gpu(
        &mut self,
        files: &dyn Files,
        path: &str,
        max_side: Option<u32>,
    ) -> Option<Arc<dds::GpuTexture>> {
        let key = GpuTexKey {
            max_side,
            path: path.to_string(),
            normal: false,
        };
        if let Some(cached) = self.gpu_textures.get(&key) {
            return cached.clone();
        }
        let bytes = files.read(path)?.ok()?;
        let made = dds::read_gpu(&bytes, max_side).ok().map(|tex| {
            self.textures_read += 1;
            Arc::new(tex)
        });
        self.gpu_textures.insert(key, made.clone());
        made
    }

    fn raw(&mut self, files: &dyn Files, path: &str, max_side: u32) -> Option<Arc<Decoded>> {
        self.raw_mip(files, path, 0, max_side)
    }

    fn raw_mip(
        &mut self,
        files: &dyn Files,
        path: &str,
        min_mip: u32,
        max_side: u32,
    ) -> Option<Arc<Decoded>> {
        let key = TexKey::Raw {
            min_mip,
            max_side,
            path: path.to_string(),
        };
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        let released = self.released.get(&key).copied();
        let made = self
            .decode_mip(files, path, min_mip, max_side, released)
            .map(Arc::new);
        self.textures.insert(key, made.clone());
        made
    }

    fn decode_mip(
        &mut self,
        files: &dyn Files,
        path: &str,
        min_mip: u32,
        max_side: u32,
        released: Option<(u32, u32)>,
    ) -> Option<Decoded> {
        let bytes = match files.read(path) {
            None => {
                self.missing.insert(path.to_string());
                return None;
            }
            Some(Err(error)) => {
                self.failed.insert(format!("{path}: {error}"));
                return None;
            }
            Some(Ok(bytes)) => bytes,
        };
        match dds::read_mip_capped(&bytes, min_mip, max_side) {
            Ok(decoded) => {
                let decoded = match released {
                    Some((width, height)) => {
                        dds::shrink_to_fit(&decoded, 0, width as usize * height as usize)
                    }
                    None => self.fit(decoded),
                };
                self.textures_read += 1;
                Some(decoded)
            }
            Err(error) => {
                self.failed.insert(format!("{path}: {error}"));
                None
            }
        }
    }

    /// The texture, shrunk further while the run's budget cannot hold it: a
    /// coarser map beats a grey prop, so the floor is a single texel rather
    /// than a skip.
    fn fit(&mut self, decoded: Decoded) -> Decoded {
        let full = texels(&decoded);
        let decoded = dds::shrink_to_fit(&decoded, self.texels, self.budget);
        let fitted = texels(&decoded);
        if fitted < full {
            self.shrunk += 1;
        }
        self.texels += fitted;
        decoded
    }

    /// Whether the library still holds any resolved material or decoded
    /// texture.
    pub fn holds_decoded(&self) -> bool {
        !self.materials.is_empty() || !self.textures.is_empty() || !self.gpu_textures.is_empty()
    }

    /// How many bytes of pixels the library holds, the shared ones
    /// ([`Library::share_materials`]) too. Each texture is counted once,
    /// however many materials share it.
    pub fn held_bytes(&self) -> usize {
        let mut seen: HashSet<usize> = HashSet::new();
        let held = self
            .textures
            .values()
            .flatten()
            .cloned()
            .chain(self.materials.values().flat_map(held_by));
        let decoded: usize = held
            .filter(|map| seen.insert(Arc::as_ptr(map) as usize))
            .map(|map| map.rgba.len() + map.mips.iter().map(Vec::len).sum::<usize>())
            .sum();
        let gpu = self.gpu_textures.values().flatten();
        decoded + gpu.map(|tex| tex.data.len()).sum::<usize>()
    }

    /// Drops every resolved material and every decoded texture the library
    /// holds, and returns how many bytes of pixels they held. Each texture
    /// is counted once, however many materials share it. The texel count
    /// starts again from zero, so later textures get the whole budget. The
    /// sampler states are kept, because they are small. The run's counts and
    /// problems are kept for the report. A material asked for again is read
    /// and decoded again.
    pub fn release_decoded(&mut self) -> usize {
        let bytes = self.held_bytes();
        self.materials.clear();
        self.materials.shrink_to_fit();
        self.textures.clear();
        self.textures.shrink_to_fit();
        self.gpu_textures.clear();
        self.gpu_textures.shrink_to_fit();
        self.released.clear();
        self.texels = 0;
        bytes
    }

    /// Takes out every resolved material that `keep` does not name by its
    /// lower-case path and size cap, and every texture that no kept material
    /// uses. The files and materials that could not be read stay noted, so
    /// nothing looks for them again.
    ///
    /// Unlike [`Library::release_decoded`], this keeps the texel count, and a
    /// texture read again later gets the size it had. So the budget shrinks
    /// the same textures by the same amount as if nothing had been released.
    pub fn release_except(&mut self, keep: impl Fn(&str, u32) -> bool) -> Released {
        let address = |map: &Arc<Decoded>| Arc::as_ptr(map) as usize;
        let mut used: HashSet<usize> = HashSet::new();
        let mut used_gpu: HashSet<usize> = HashSet::new();
        let mut out = Released::default();
        self.materials.retain(|key, made| {
            let made: &Option<Arc<Resolved>> = made;
            let Some(resolved) = made else {
                return true;
            };
            if keep(&key.path, key.max_side) {
                used.extend(held_by(made).map(|map| address(&map)));
                used_gpu.extend(
                    resolved
                        .gpu_maps()
                        .map(|(map, _)| Arc::as_ptr(map) as usize),
                );
                return true;
            }
            out.textures.extend(held_by(made));
            out.gpu_textures
                .extend(resolved.gpu_maps().map(|(map, _)| Arc::clone(map)));
            out.materials.push(Arc::clone(resolved));
            false
        });
        let released = &mut self.released;
        self.textures.retain(|key, made| {
            let Some(map) = made else {
                return true;
            };
            if used.contains(&address(map)) {
                return true;
            }
            released.insert(key.clone(), (map.width, map.height));
            out.textures.push(Arc::clone(map));
            false
        });
        self.gpu_textures.retain(|_, made| {
            let Some(map) = made else {
                return true;
            };
            if used_gpu.contains(&(Arc::as_ptr(map) as usize)) {
                return true;
            }
            out.gpu_textures.push(Arc::clone(map));
            false
        });
        let mut seen = used;
        out.textures.retain(|map| seen.insert(address(map)));
        let mut seen = used_gpu;
        out.gpu_textures
            .retain(|map| seen.insert(Arc::as_ptr(map) as usize));
        out.bytes = out
            .textures
            .iter()
            .map(|map| map.rgba.len() + map.mips.iter().map(Vec::len).sum::<usize>())
            .sum::<usize>()
            + out
                .gpu_textures
                .iter()
                .map(|map| map.data.len())
                .sum::<usize>();
        out
    }

    /// Drops every cached material, decoded texture, GPU texture, sampler
    /// state, and problem set so subsequent reads resolve fresh bytes from
    /// the install after an addon hot-reload.
    pub fn clear_all(&mut self) {
        self.materials.clear();
        self.textures.clear();
        self.gpu_textures.clear();
        self.samplers.clear();
        self.released.clear();
        self.texels = 0;
        self.palette_missing.clear();
        self.missing.clear();
        self.failed.clear();
    }

    /// Evicts only the materials, decoded textures, GPU textures, and sampler
    /// entries whose source paths match a hash in `changed`, returning how
    /// many entries were removed.
    pub fn evict_hashes(&mut self, changed: &HashSet<u64>) -> usize {
        if changed.is_empty() {
            return 0;
        }
        let path_changed = |p: &str| changed.contains(&tor_vfs::hash::game_path_hash(p));
        let tex_key_changed = |k: &TexKey| match k {
            TexKey::Raw { path, .. } | TexKey::Gloss { path, .. } | TexKey::Normal { path, .. } => {
                path_changed(path)
            }
            TexKey::Diffuse { path, opacity, .. } => path_changed(path) || path_changed(opacity),
            TexKey::Emissive {
                diffuse_path,
                rotation_path,
                ..
            } => path_changed(diffuse_path) || path_changed(rotation_path),
            TexKey::Recolour { diffuse_path, .. } => path_changed(diffuse_path),
        };

        self.released.retain(|key, _| !tex_key_changed(key));
        let mut evicted_decoded: HashSet<usize> = HashSet::new();
        let mut evicted_gpu: HashSet<usize> = HashSet::new();
        let mut removed = 0usize;

        self.textures.retain(|k, v| {
            if tex_key_changed(k) {
                if let Some(arc) = v {
                    evicted_decoded.insert(Arc::as_ptr(arc) as usize);
                }
                removed += 1;
                false
            } else {
                true
            }
        });
        self.gpu_textures.retain(|k, v| {
            if path_changed(&k.path) {
                if let Some(arc) = v {
                    evicted_gpu.insert(Arc::as_ptr(arc) as usize);
                }
                removed += 1;
                false
            } else {
                true
            }
        });
        self.samplers.retain(|dds_path, _| {
            let tex_path = dds_path
                .strip_suffix(".dds")
                .or_else(|| dds_path.strip_suffix(".DDS"))
                .map(|stem| format!("{stem}.tex"));
            let hit = path_changed(dds_path) || tex_path.as_deref().is_some_and(path_changed);
            if hit {
                removed += 1;
                false
            } else {
                true
            }
        });
        self.materials.retain(|k, v| {
            let hit = path_changed(&k.path)
                || match v.as_ref() {
                    None => true,
                    Some(res) => {
                        res.gpu_maps()
                            .any(|(arc, _)| evicted_gpu.contains(&(Arc::as_ptr(arc) as usize)))
                            || held_by(v)
                                .any(|arc| evicted_decoded.contains(&(Arc::as_ptr(&arc) as usize)))
                    }
                };
            if hit {
                removed += 1;
                false
            } else {
                true
            }
        });
        self.palette_missing.retain(|p| !path_changed(p));
        self.missing.retain(|p| !path_changed(p));
        self.failed.retain(|p| !path_changed(p));
        removed
    }

    /// Iterates over every resolved material currently held in this library.
    pub fn resolved_materials(&self) -> impl Iterator<Item = &Arc<Resolved>> {
        self.materials.values().flatten()
    }

    /// Takes every material, texture and sampler `other` resolved, under the
    /// keys it used, so work a run did on worker threads is not read or
    /// decoded again on the main one. The counts and the problems come with
    /// it, so [`report`](Self::report) still says what the whole run did.
    /// Every map of every material this library resolved, each with whether
    /// it holds numbers rather than colour (normal, roughness and direction
    /// maps): what a worker can turn into images ahead of time.
    pub fn maps(&self) -> Vec<(Arc<Decoded>, bool)> {
        maps_of(self.materials.values())
    }

    /// The maps of the materials `other` resolved that this library does not
    /// hold yet: the ones [`Library::absorb`] keeps from `other`.
    pub fn new_maps(&self, other: &Library) -> Vec<(Arc<Decoded>, bool)> {
        maps_of(
            other
                .materials
                .iter()
                .filter(|(key, _)| !self.materials.contains_key(*key))
                .map(|(_, made)| made),
        )
    }

    pub fn absorb(&mut self, other: &mut Library) {
        for (key, made) in other.materials.drain() {
            self.materials.entry(key).or_insert(made);
        }
        for (key, made) in other.textures.drain() {
            // This library had the texture at another size, because its own
            // budget had shrunk it. It reads the file again at that size when
            // something asks for it.
            if let (Some(size), Some(map)) = (self.released.get(&key), &made)
                && *size != (map.width, map.height)
            {
                continue;
            }
            self.textures.entry(key).or_insert(made);
        }
        for (key, made) in other.gpu_textures.drain() {
            self.gpu_textures.entry(key).or_insert(made);
        }
        for (key, made) in other.samplers.drain() {
            self.samplers.entry(key).or_insert(made);
        }
        self.materials_read += other.materials_read;
        self.textures_read += other.textures_read;
        self.texels += other.texels;
        self.shrunk += other.shrunk;
        self.recoloured += other.recoloured;
        self.skin_kept += other.skin_kept;
        self.palette_missing.append(&mut other.palette_missing);
        self.missing.append(&mut other.missing);
        self.failed.append(&mut other.failed);
    }

    /// Has this library find what `other` resolved, without taking it: both
    /// hold the same pixels afterwards. None of it counts against this
    /// library's budget.
    ///
    /// A library that shrank textures to fit its own budget shares nothing,
    /// so the ones read here keep their full size.
    pub fn share(&mut self, other: &Library) {
        if other.shrunk > 0 {
            return;
        }
        for (key, made) in &other.materials {
            if !self.materials.contains_key(key) {
                self.materials.insert(key.clone(), made.clone());
            }
        }
        for (key, made) in &other.textures {
            if !self.textures.contains_key(key) {
                self.textures.insert(key.clone(), made.clone());
            }
        }
        for (key, made) in &other.gpu_textures {
            if !self.gpu_textures.contains_key(key) {
                self.gpu_textures.insert(key.clone(), made.clone());
            }
        }
        for (key, made) in &other.samplers {
            if !self.samplers.contains_key(key) {
                self.samplers.insert(key.clone(), *made);
            }
        }
    }

    /// [`Library::share`] for the materials at `paths` (lower-case) alone and
    /// the textures they are made of.
    pub fn share_materials(&mut self, other: &Library, paths: &HashSet<String>) {
        if other.shrunk > 0 {
            return;
        }
        let mut used: HashSet<usize> = HashSet::new();
        let mut used_gpu: HashSet<usize> = HashSet::new();
        for (key, made) in &other.materials {
            if paths.contains(&key.path) {
                used.extend(held_by(made).map(|map| Arc::as_ptr(&map) as usize));
                let gpu = made.iter().flat_map(|made| made.gpu_maps());
                used_gpu.extend(gpu.map(|(map, _)| Arc::as_ptr(map) as usize));
                self.materials
                    .entry(key.clone())
                    .or_insert_with(|| made.clone());
            }
        }
        for (key, made) in &other.textures {
            if made
                .as_ref()
                .is_some_and(|map| used.contains(&(Arc::as_ptr(map) as usize)))
            {
                self.textures
                    .entry(key.clone())
                    .or_insert_with(|| made.clone());
            }
        }
        for (key, made) in &other.gpu_textures {
            if made
                .as_ref()
                .is_some_and(|map| used_gpu.contains(&(Arc::as_ptr(map) as usize)))
            {
                self.gpu_textures
                    .entry(key.clone())
                    .or_insert_with(|| made.clone());
            }
        }
        for (key, made) in &other.samplers {
            self.samplers.entry(key.clone()).or_insert(*made);
        }
    }

    /// What the library did, for the run's log: how many materials and
    /// textures it read, what that cost, and what it could not read, so a
    /// wrong path or a changed format is named rather than silently missing.
    pub fn report(&self) -> String {
        let mut out = format!(
            "materials: {} read, {} textures decoded ({:.1} Mtexels; props at {PROP_MAX_SIDE} px, heads at {HEAD_MAX_SIDE} px)",
            self.materials_read,
            self.textures_read,
            self.texels as f64 / 1_000_000.0
        );
        if self.shrunk > 0 {
            out.push_str(&format!(
                "; {} shrunk further to fit the texel budget",
                self.shrunk
            ));
        }
        if self.recoloured > 0 {
            out.push_str(&format!(
                "; {} recoloured from their palette",
                self.recoloured
            ));
        }
        if self.skin_kept > 0 {
            let plural = if self.skin_kept == 1 { "" } else { "s" };
            out.push_str(&format!(
                "; {} skin material{plural} without a palette map and mask, tinted instead",
                self.skin_kept
            ));
        }
        if !self.palette_missing.is_empty() {
            out.push_str(&format!(
                "; {} palette maps not in the install, so those colours are the texture's own{}",
                self.palette_missing.len(),
                listed(&self.palette_missing)
            ));
        }
        if !self.missing.is_empty() {
            out.push_str(&format!(
                "; {} not in the install{}",
                self.missing.len(),
                listed(&self.missing)
            ));
        }
        if !self.failed.is_empty() {
            out.push_str(&format!(
                "; {} unreadable{}",
                self.failed.len(),
                listed(&self.failed)
            ));
        }
        out
    }
}

/// Whether a packed rotation map holds an opacity in its red channel: any
/// texel's red above the noise floor. An all-zero red is no opacity at all.
fn carries_opacity(rotation: &Decoded) -> bool {
    rotation.rgba.as_chunks::<4>().0.iter().any(|p| p[0] > 8)
}

/// The opacity a `look` draws with.
fn alpha(look: &mat::MaterialLook) -> Alpha {
    match (look.blended, look.cut) {
        (true, _) => Alpha::Blend,
        (false, Some(cut)) => Alpha::Mask(cut),
        (false, None) => Alpha::Opaque,
    }
}

/// `name`'s surface as its `.mat` says, without decoding a texture. `None`
/// when the name resolves to no install path, the file is not in the install
/// or it cannot be read; nothing is guessed.
pub fn surface(files: &dyn Files, name: &str) -> Option<Surface> {
    surface_at(files, &mat::install_path(name)?)
}

/// What a material says about drawing and walking, read from its `.mat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flags {
    /// `Visibility` is `Hidden`: never drawn.
    pub hidden: bool,
    /// `PolyType` is anything but `Ignore`: walking and the camera meet it.
    /// (`None` is left solid: speeder vans and crates carry it, and nothing
    /// shows the game walks through those.) A material the file does not
    /// name, or that cannot be read, collides.
    pub collides: bool,
    /// `GeometryType` is `Decal`: it lies on another surface.
    pub decal: bool,
    /// The game draws it into shadow maps: `AlphaMode` is `None` or `Test`,
    /// and `GeometryType` is not `Decal`. A material that names no
    /// `AlphaMode` counts as `None`. Every blending mode is left out. This
    /// goes by what the file says and not by the [`Alpha`] it is drawn with
    /// here, because a few shaders replace that one.
    pub casts_shadows: bool,
}

/// The material's [`Flags`], or `None` when its file cannot be read.
pub fn flags(files: &dyn Files, name: &str) -> Option<Flags> {
    let path = mat::install_path(name)?;
    let bytes = files.read(&path)?.ok()?;
    let material = Material::read(std::str::from_utf8(&bytes).ok()?).ok()?;
    Some(Flags {
        hidden: material.hidden,
        collides: !material.poly_type.eq_ignore_ascii_case("ignore"),
        decal: material.decal,
        casts_shadows: !material.decal
            && matches!(
                material.alpha_mode,
                mat::AlphaMode::None | mat::AlphaMode::Test
            ),
    })
}

/// The same, at an install path.
pub fn surface_at(files: &dyn Files, path: &str) -> Option<Surface> {
    let bytes = files.read(path)?.ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let material = Material::read(text).ok()?;
    let look = material.look();
    Some(Surface {
        alpha: if material.additive() {
            Alpha::Add
        } else if material.multiply() {
            Alpha::Multiply
        } else if material.is(&["OpacityFade"]) {
            // Drawn blended (clear up close, never fully opaque): a card
            // over a doorway hides nothing and stops no one.
            Alpha::Blend
        } else {
            alpha(&look)
        },
        two_sided: look.two_sided,
        glows: look.glows,
        decal: material.decal,
    })
}

/// A decoded texture's texel count.
fn texels(decoded: &Decoded) -> usize {
    decoded.width as usize * decoded.height as usize
}

/// The first few of `items`, after a colon, and how many more there are.
fn listed(items: &BTreeSet<String>) -> String {
    const SHOWN: usize = 5;
    let shown: Vec<&str> = items.iter().take(SHOWN).map(String::as_str).collect();
    let mut out = format!(": {}", shown.join(", "));
    if items.len() > SHOWN {
        out.push_str(&format!(" and {} more", items.len() - SHOWN));
    }
    out
}

/// Where a recolouring's map can be, nearest first. The `.mat` usually
/// names the whole path, and that path is where the file is: a head's
/// mask sits in `art\dynamic\player_character\head\texture\___psd` while
/// its diffuse sits in `…\___psd\modernization`, and every material that
/// shares a plain `art\defaultassets\black` names it that way. A map named
/// with only its file still falls back to the diffuse's folder and then to
/// `resources`.
///
/// Checked on a real install 11-30: the human head's mask and the
/// defaultassets black both exist, and only the folder was wrong before.
pub fn recolour_candidates(diffuse_path: &str, name: &str) -> Vec<String> {
    let path = name
        .to_ascii_lowercase()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string();
    let path = path.strip_prefix("resources/").unwrap_or(&path).to_string();
    let path = path.strip_suffix(".dds").unwrap_or(&path).to_string();
    let mut parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let Some(last) = parts.pop() else {
        return vec![];
    };
    let stem = last.to_string();
    let mut out = vec![];
    if !parts.is_empty() {
        out.push(format!("resources/{}/{stem}.dds", parts.join("/")));
    }
    let folder = diffuse_path
        .rsplit_once('/')
        .map(|(folder, _)| folder)
        .unwrap_or("resources");
    out.push(format!("{folder}/{stem}.dds"));
    out.push(format!("resources/{stem}.dds"));
    out.dedup();
    out
}

/// Maximum side length produced by [`upscale_2x_deposterize`], keeping 512 px
/// armor maps at 1024 px and 1024 px maps at 2048 px without blowing VRAM on
/// 4K mod textures.
pub const UPSCALE_MAX_SIDE: u32 = 2048;

/// Deposterizes and upscales an RGBA texture 2x on the CPU using an adaptive
/// hybrid 2x xBRZ + bilinear filter: strong diagonal and curved edges follow
/// xBRZ's 5x5 edge-directed interpolation to eliminate stair-stepping, while
/// subtle fabric and skin grain blends smoothly with bilinear filtering.
/// Textures already at or above [`UPSCALE_MAX_SIDE`] are returned unchanged.
#[inline]
fn upscale_texel(buf: &[u8], w: u32, h: u32, x: i32, y: i32) -> [u8; 4] {
    let cx = x.clamp(0, w as i32 - 1) as usize;
    let cy = y.clamp(0, h as i32 - 1) as usize;
    let idx = (cy * (w as usize) + cx) * 4;
    [buf[idx], buf[idx + 1], buf[idx + 2], buf[idx + 3]]
}

fn deposterize_row(src: &[u8], dst_row: &mut [u8], y: i32, w: u32, h: u32) {
    for x in 0..w as i32 {
        let c = upscale_texel(src, w, h, x, y);
        let l = upscale_texel(src, w, h, x - 1, y);
        let r = upscale_texel(src, w, h, x + 1, y);
        let u = upscale_texel(src, w, h, x, y - 1);
        let d = upscale_texel(src, w, h, x, y + 1);
        let mut out = c;
        for ch in 0..4 {
            let cv = c[ch] as i32;
            let h_same = (l[ch] as i32 - r[ch] as i32).abs() <= 2;
            let v_same = (u[ch] as i32 - d[ch] as i32).abs() <= 2;
            let mut acc = cv;
            let mut n = 1;
            if h_same && (cv - l[ch] as i32).abs() <= 24 {
                acc += (l[ch] as i32 + r[ch] as i32) / 2;
                n += 1;
            }
            if v_same && (cv - u[ch] as i32).abs() <= 24 {
                acc += (u[ch] as i32 + d[ch] as i32) / 2;
                n += 1;
            }
            out[ch] = (acc / n).clamp(0, 255) as u8;
        }
        let dst = (x as usize) * 4;
        dst_row[dst..dst + 4].copy_from_slice(&out);
    }
}

#[inline]
fn xbr_yuv_dist(a: [u8; 4], b: [u8; 4]) -> f32 {
    let dr = a[0] as f32 - b[0] as f32;
    let dg = a[1] as f32 - b[1] as f32;
    let db = a[2] as f32 - b[2] as f32;
    let da = (a[3] as f32 - b[3] as f32) * 0.5;
    let dy = 0.299 * dr + 0.587 * dg + 0.114 * db;
    let dcb = -0.168736 * dr - 0.331264 * dg + 0.5 * db;
    let dcr = 0.5 * dr - 0.418688 * dg - 0.081312 * db;
    (dy * dy + 0.5 * dcb * dcb + 0.5 * dcr * dcr + da * da).sqrt()
}

#[inline]
fn xbr_mix_px(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * inv + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * inv + b[2] as f32 * t).round() as u8,
        (a[3] as f32 * inv + b[3] as f32 * t).round() as u8,
    ]
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn xbr_corner(
    e: [u8; 4],
    b: [u8; 4],
    c: [u8; 4],
    d: [u8; 4],
    f: [u8; 4],
    g: [u8; 4],
    h: [u8; 4],
    i: [u8; 4],
    f4: [u8; 4],
    h5: [u8; 4],
    i4: [u8; 4],
    i5: [u8; 4],
) -> ([u8; 4], f32) {
    let e_grad = xbr_yuv_dist(e, c)
        + xbr_yuv_dist(e, g)
        + xbr_yuv_dist(i, h5)
        + xbr_yuv_dist(i, f4)
        + 4.0 * xbr_yuv_dist(h, f);
    let i_grad = xbr_yuv_dist(h, d)
        + xbr_yuv_dist(h, i5)
        + xbr_yuv_dist(f, i4)
        + xbr_yuv_dist(f, b)
        + 4.0 * xbr_yuv_dist(e, i);
    let diff = i_grad - e_grad;
    if diff <= 4.0 {
        return (e, 0.0);
    }
    // Pick the closer of the two orthogonal neighbors (`f` or `h`) to blend
    // into `e` along the detected diagonal edge.
    let px = if xbr_yuv_dist(e, f) <= xbr_yuv_dist(e, h) {
        f
    } else {
        h
    };
    let fg = xbr_yuv_dist(f, g);
    let hc = xbr_yuv_dist(h, c);
    let steep = if 2.0 * fg <= hc || 2.0 * hc <= fg {
        0.85
    } else {
        0.65
    };
    let conf = (diff / 22.0).clamp(0.0, 1.0);
    (xbr_mix_px(e, px, steep * conf), conf)
}

fn upscale_row_pair(depost: &[u8], out_pair: &mut [u8], y: i32, w: u32, h: u32) {
    let out_row_bytes = (w as usize) * 2 * 4;
    for x in 0..w as i32 {
        // 5x5 neighborhood around E = (x, y).
        let a1 = upscale_texel(depost, w, h, x - 1, y - 2);
        let b1 = upscale_texel(depost, w, h, x, y - 2);
        let c1 = upscale_texel(depost, w, h, x + 1, y - 2);
        let a0 = upscale_texel(depost, w, h, x - 2, y - 1);
        let a = upscale_texel(depost, w, h, x - 1, y - 1);
        let b = upscale_texel(depost, w, h, x, y - 1);
        let c = upscale_texel(depost, w, h, x + 1, y - 1);
        let c4 = upscale_texel(depost, w, h, x + 2, y - 1);
        let d0 = upscale_texel(depost, w, h, x - 2, y);
        let d = upscale_texel(depost, w, h, x - 1, y);
        let e = upscale_texel(depost, w, h, x, y);
        let f = upscale_texel(depost, w, h, x + 1, y);
        let f4 = upscale_texel(depost, w, h, x + 2, y);
        let g0 = upscale_texel(depost, w, h, x - 2, y + 1);
        let g = upscale_texel(depost, w, h, x - 1, y + 1);
        let h_px = upscale_texel(depost, w, h, x, y + 1);
        let i = upscale_texel(depost, w, h, x + 1, y + 1);
        let i4 = upscale_texel(depost, w, h, x + 2, y + 1);
        let g5 = upscale_texel(depost, w, h, x - 1, y + 2);
        let h5 = upscale_texel(depost, w, h, x, y + 2);
        let i5 = upscale_texel(depost, w, h, x + 1, y + 2);

        // Four corners of E: top-left, top-right, bottom-left, bottom-right.
        let (e0_xbr, c0) = xbr_corner(e, h_px, g, f, d, c, b, a, a0, b1, a1, d0);
        let (e1_xbr, c1_conf) = xbr_corner(e, d, a, h_px, b, i, f, c, c1, f4, b1, c4);
        let (e2_xbr, c2) = xbr_corner(e, f, i, b, h_px, a, d, g, g5, d0, g0, h5);
        let (e3_xbr, c3) = xbr_corner(e, b, c, d, f, g, h_px, i, f4, h5, i4, i5);

        // Crisp 2x bicubic-like fallback (tight 0.125 neighbor blend keeps detail
        // sharp without bilinear muddiness), blended with xBRZ on edges.
        let crisp = |p00: [u8; 4], p10: [u8; 4], p01: [u8; 4], p11: [u8; 4]| -> [u8; 4] {
            xbr_mix_px(xbr_mix_px(p00, p10, 0.14), xbr_mix_px(p01, p11, 0.14), 0.14)
        };
        let e0_bil = crisp(e, d, b, a);
        let e1_bil = crisp(e, f, b, c);
        let e2_bil = crisp(e, d, h_px, g);
        let e3_bil = crisp(e, f, h_px, i);

        let corners = [
            (0usize, 0usize, e0_xbr, e0_bil, c0),
            (1, 0, e1_xbr, e1_bil, c1_conf),
            (0, 1, e2_xbr, e2_bil, c2),
            (1, 1, e3_xbr, e3_bil, c3),
        ];
        for (sx, sy, xbr_px, crisp_px, conf) in corners {
            let hybrid = xbr_mix_px(crisp_px, xbr_px, 0.95 * conf);
            let ox = (x as usize) * 2 + sx;
            let dst = sy * out_row_bytes + ox * 4;
            out_pair[dst..dst + 4].copy_from_slice(&hybrid);
        }
    }
}

pub fn upscale_2x_deposterize(map: &Decoded) -> Decoded {
    let (w, h) = (map.width, map.height);
    if w == 0 || h == 0 || w >= UPSCALE_MAX_SIDE || h >= UPSCALE_MAX_SIDE {
        return map.clone();
    }
    let texels = (w as usize) * (h as usize);
    if map.rgba.len() < texels * 4 {
        return map.clone();
    }
    let src = &map.rgba;
    let in_row_bytes = (w as usize) * 4;
    let workers = if texels < 65_536 || h <= 1 {
        1
    } else {
        tor_vfs::priority::workers().clamp(1, 8).min(h as usize)
    };

    // Pass 1: deposterize 1-texel banding steps.
    let mut depost = vec![0u8; texels * 4];
    if workers <= 1 {
        for (y, dst_row) in depost.chunks_exact_mut(in_row_bytes).enumerate() {
            deposterize_row(src, dst_row, y as i32, w, h);
        }
    } else {
        let rows_each = (h as usize).div_ceil(workers).max(1);
        let prio = tor_vfs::priority::Inherit::here();
        std::thread::scope(|scope| {
            for (part, block) in depost.chunks_mut(rows_each * in_row_bytes).enumerate() {
                scope.spawn(move || {
                    tor_vfs::priority::inherit(prio);
                    let first = part * rows_each;
                    for (r, dst_row) in block.chunks_exact_mut(in_row_bytes).enumerate() {
                        deposterize_row(src, dst_row, (first + r) as i32, w, h);
                    }
                });
            }
        });
    }

    // Pass 2: Hybrid 2x xBRZ + bilinear upscale.
    let out_w = w * 2;
    let out_h = h * 2;
    let out_pair_bytes = (out_w as usize) * 2 * 4;
    let mut rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    if workers <= 1 {
        for (y, out_pair) in rgba.chunks_exact_mut(out_pair_bytes).enumerate() {
            upscale_row_pair(&depost, out_pair, y as i32, w, h);
        }
    } else {
        let depost_ref: &[u8] = &depost;
        let rows_each = (h as usize).div_ceil(workers).max(1);
        let prio = tor_vfs::priority::Inherit::here();
        std::thread::scope(|scope| {
            for (part, block) in rgba.chunks_mut(rows_each * out_pair_bytes).enumerate() {
                scope.spawn(move || {
                    tor_vfs::priority::inherit(prio);
                    let first = part * rows_each;
                    for (r, out_pair) in block.chunks_exact_mut(out_pair_bytes).enumerate() {
                        upscale_row_pair(depost_ref, out_pair, (first + r) as i32, w, h);
                    }
                });
            }
        });
    }

    Decoded {
        width: out_w,
        height: out_h,
        rgba,
        mips: Vec::new(),
    }
}

#[cfg(test)]
mod tests {

    /// The game's own stains and stripes say they are decals, a floor does
    /// not, and the flag reaches the resolved material. A decal hides nothing
    /// that stands behind it.
    #[test]
    fn real_decal_materials_are_decals() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open install");
        for (name, alpha) in [
            ("all_item_city_corner_stain", Alpha::Multiply),
            ("all_item_city_edge_dirt_16m", Alpha::Multiply),
            ("all_item_factory_decal_orange", Alpha::Mask(0.5)),
        ] {
            let surface = surface(&install, name).expect(name);
            assert!(surface.decal, "{name}");
            assert_eq!(surface.alpha, alpha, "{name}");
            assert!(!surface.solid(), "{name}");
            let flags = flags(&install, name).expect(name);
            assert!(flags.decal && !flags.casts_shadows, "{name}");
            let made = Library::default().named(&install, name).expect(name);
            assert!(made.decal, "{name}");
        }
        let plain = Surface {
            alpha: Alpha::Opaque,
            two_sided: false,
            glows: false,
            decal: false,
        };
        assert!(plain.solid());
        assert!(
            !Surface {
                decal: true,
                ..plain
            }
            .solid()
        );
    }

    #[test]
    fn an_empty_rotation_red_keeps_the_diffuse_alpha() {
        let map = |rgba: Vec<u8>| super::Decoded {
            width: 2,
            height: 1,
            rgba,
            mips: Vec::new(),
        };
        assert!(!super::carries_opacity(&map(vec![
            0, 120, 0, 110, 0, 90, 0, 100
        ])));
        assert!(super::carries_opacity(&map(vec![
            0, 120, 0, 110, 200, 90, 0, 100
        ])));
    }

    #[test]
    fn srgb_tables_match_the_curve() {
        use super::{to_linear, to_linear_exact, to_srgb, to_srgb_exact};
        for b in 0..=255u8 {
            assert_eq!(to_linear(b), to_linear_exact(b));
            assert_eq!(to_srgb(to_linear(b)), b, "byte {b} round trip");
        }
        for i in 0..2000 {
            let v = i as f32 / 1999.0;
            let (a, e) = (to_srgb(v), to_srgb_exact(v));
            assert!(a.abs_diff(e) <= 1, "{v}: {a} vs {e}");
        }
    }

    #[test]
    fn a_face_takes_its_complexion_and_then_its_makeup() {
        let one = |rgba: [u8; 4]| Decoded {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
            mips: Vec::new(),
        };
        let skin = one([200, 160, 140, 255]);
        let flush = [0.8, 0.4, 0.2];
        // Complexion multiplies in gamma space (128/255 ~= 0.502).
        let brow = one([128, 128, 128, 255]);
        let out = painted_face(&skin, Some(&brow), None, None, None, flush);
        assert_eq!(&out.rgba[..3], &[100, 80, 70]);
        // Cosmetics alpha-blends in gamma space.
        let lipstick = one([200, 40, 60, 128]);
        let out_cos = painted_face(&skin, None, Some(&lipstick), None, None, flush);
        assert_eq!(out_cos.rgba[0], 200);
        assert!(out_cos.rgba[1] < 110 && out_cos.rgba[1] > 90);
        // Facepaint at alpha 0 changes nothing, and at full alpha replaces skin.
        let none = one([10, 20, 30, 0]);
        assert_eq!(
            painted_face(&skin, None, None, None, Some(&none), flush).rgba,
            skin.rgba
        );
        let full = one([10, 20, 30, 255]);
        assert_eq!(
            &painted_face(&skin, None, None, None, Some(&full), flush).rgba[..3],
            &[10, 20, 30]
        );
        // Scar applies flush_mod = lerp(flush_tone, 1.0, age_b) before facepaint:
        // at age_b = 0, skin is multiplied by flush_tone; full-alpha facepaint on
        // top is not darkened by the scar.
        let groove = one([0, 128, 0, 128]);
        let scarred = painted_face(&skin, None, None, Some(&groove), None, flush);
        assert_eq!(&scarred.rgba[..3], &[160, 64, 28]);
        let scarred_with_paint = painted_face(&skin, None, None, Some(&groove), Some(&full), flush);
        assert_eq!(&scarred_with_paint.rgba[..3], &[10, 20, 30]);
        let clear = one([0, 128, 255, 128]);
        assert_eq!(
            painted_face(&skin, None, None, Some(&clear), None, flush).rgba,
            skin.rgba
        );
    }

    /// `map` at the centre of texel `x`, `y` of a picture of another size, mixed
    /// from the four texels around it, with each byte divided by `most`.
    fn mixed(map: &Decoded, size: [u32; 2], x: u32, y: u32, most: f32) -> [f32; 4] {
        let (w, h) = (map.width as usize, map.height as usize);
        let along = (x as f32 + 0.5) / size[0] as f32 * w as f32 - 0.5;
        let down = (y as f32 + 0.5) / size[1] as f32 * h as f32 - 0.5;
        let along = along.clamp(0.0, (w - 1) as f32);
        let down = down.clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (along.floor() as usize, down.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = (along - x0 as f32, down - y0 as f32);
        std::array::from_fn(|c| {
            let texel = |x: usize, y: usize| f32::from(map.rgba[(y * w + x) * 4 + c]) / most;
            let top = texel(x0, y0) * (1.0 - tx) + texel(x1, y0) * tx;
            let bottom = texel(x0, y1) * (1.0 - tx) + texel(x1, y1) * tx;
            top * (1.0 - ty) + bottom * ty
        })
    }

    /// The sizes of a face and of its layers that the two tests below go through.
    /// Two faces are large enough to be painted on several threads.
    const FACES: [([u32; 2], [u32; 2]); 7] = [
        ([64, 64], [64, 64]),
        ([64, 32], [32, 16]),
        ([16, 16], [64, 64]),
        ([61, 47], [30, 23]),
        ([3, 5], [1, 1]),
        ([300, 300], [300, 300]),
        ([300, 300], [128, 256]),
    ];

    #[test]
    fn a_face_is_painted_as_the_formula_for_each_texel_says() {
        let noise = |[width, height]: [u32; 2], seed| palette::noise(width, height, seed);
        let flush = [0.85, 0.35, 0.25];
        for (size, layer_size) in FACES {
            let skin = noise(size, 1);
            let layers: [Decoded; 4] = std::array::from_fn(|i| noise(layer_size, 2 + i as u32));
            // Each layer alone, and then all of them together.
            for which in [1, 2, 4, 8, 15] {
                let [complexion, cosmetics, scar, facepaint] =
                    std::array::from_fn(|i| (which & 1 << i != 0).then(|| &layers[i]));
                let painted = painted_face(&skin, complexion, cosmetics, scar, facepaint, flush);
                let texels = skin.rgba.as_chunks::<4>().0.iter().enumerate();
                for ((i, texel), painted) in texels.zip(painted.rgba.as_chunks::<4>().0) {
                    let (x, y) = (i as u32 % size[0], i as u32 / size[0]);
                    let at = |map: &Decoded| mixed(map, size, x, y, 255.0);
                    let mut colour = [0, 1, 2].map(|c| f32::from(texel[c]) / 255.0);
                    if let Some(layer) = complexion.map(at) {
                        for c in 0..3 {
                            colour[c] *= layer[c];
                        }
                    }
                    if let Some(layer) = scar.map(at) {
                        for c in 0..3 {
                            colour[c] *= flush[c] + (1.0 - flush[c]) * layer[2];
                        }
                    }
                    for layer in [cosmetics, facepaint].into_iter().flatten().map(at) {
                        for c in 0..3 {
                            colour[c] += (layer[c] - colour[c]) * layer[3];
                        }
                    }
                    let [r, g, b] = colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
                    assert_eq!(
                        *painted,
                        [r, g, b, texel[3]],
                        "texel {x}, {y} of {size:?}, layers {which} of {layer_size:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_scar_bends_each_normal_as_the_formula_says() {
        let noise = |[width, height]: [u32; 2], seed| palette::noise(width, height, seed);
        for (size, scar_size) in FACES {
            let (normal, scar) = (noise(size, 6), noise(scar_size, 7));
            let scarred = scarred_normal(&normal, &scar);
            let texels = normal.rgba.as_chunks::<4>().0.iter().enumerate();
            for ((i, texel), scarred) in texels.zip(scarred.rgba.as_chunks::<4>().0) {
                let (x, y) = (i as u32 % size[0], i as u32 / size[0]);
                let unit = |byte: f32| byte / 127.5 - 1.0;
                let scar = mixed(&scar, size, x, y, 1.0);
                let nx = unit(f32::from(texel[0])) + unit(scar[3]);
                let ny = unit(f32::from(texel[1])) - unit(scar[1]);
                let nz = unit(f32::from(texel[2]));
                let length = (nx * nx + ny * ny + nz * nz).sqrt();
                let byte = |value: f32| ((value / length * 0.5 + 0.5) * 255.0).round() as u8;
                let bent = [byte(nx), byte(ny), byte(nz), texel[3]];
                let expected = if length > f32::EPSILON { bent } else { *texel };
                assert_eq!(
                    *scarred, expected,
                    "texel {x}, {y} of {size:?}, {scar_size:?}"
                );
            }
        }
    }

    #[test]
    fn a_layer_without_texels_changes_nothing() {
        let skin = palette::noise(8, 8, 1);
        for empty in [
            Decoded::new(0, 0, Vec::new()),
            Decoded::new(8, 8, vec![9; 8]),
        ] {
            let layer = Some(&empty);
            let painted = painted_face(&skin, layer, layer, layer, layer, [0.5; 3]);
            assert_eq!(painted.rgba, skin.rgba);
            assert_eq!(scarred_normal(&skin, &empty).rgba, skin.rgba);
            assert_eq!(scarred_normal(&empty, &skin).rgba, empty.rgba);
        }
    }

    #[test]
    fn a_scar_bends_the_heads_normals_and_a_flat_scar_does_not() {
        let one = |rgba: [u8; 4]| Decoded {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
            mips: Vec::new(),
        };
        // An unpacked normal map that leans right, and a packed scar that is
        // flat (x and y at the middle, 128).
        let base = one([166, 128, 249, 255]);
        let flat = one([0, 128, 255, 128]);
        let same = scarred_normal(&base, &flat);
        for axis in 0..3 {
            assert!(
                (i32::from(same.rgba[axis]) - i32::from(base.rgba[axis])).abs() <= 1,
                "{:?} against {:?}",
                same.rgba,
                base.rgba
            );
        }
        // A scar that leans left (packed x in alpha) cancels the lean and
        // preserves base_z before normalization.
        let left = one([0, 128, 255, 89]);
        let out = scarred_normal(&base, &left);
        assert!((i32::from(out.rgba[0]) - 128).abs() <= 3, "{:?}", out.rgba);
        assert!(out.rgba[2] > 250, "{:?}", out.rgba);
    }

    use super::*;

    /// An install made of the files a test writes.
    struct Map(HashMap<String, Vec<u8>>);

    impl Map {
        fn new() -> Self {
            Map(HashMap::new())
        }

        fn file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
            self.0.insert(path.to_string(), bytes.into());
            self
        }
    }

    impl Files for Map {
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
            self.0.get(path).map(|bytes| Ok(bytes.clone()))
        }
    }

    /// An uncompressed 32-bit `.dds` of one colour.
    fn dds(width: u32, height: u32, colour: [u8; 4]) -> Vec<u8> {
        let mut out = vec![0u8; 128];
        out[0..4].copy_from_slice(b"DDS ");
        out[4..8].copy_from_slice(&124u32.to_le_bytes());
        out[12..16].copy_from_slice(&height.to_le_bytes());
        out[16..20].copy_from_slice(&width.to_le_bytes());
        out[76..80].copy_from_slice(&32u32.to_le_bytes());
        out[88..92].copy_from_slice(&32u32.to_le_bytes());
        for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
            .iter()
            .enumerate()
        {
            out[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
        }
        // Stored BGRA, its channels taken from the header's masks.
        let bgra = [colour[2], colour[1], colour[0], colour[3]];
        for _ in 0..width * height {
            out.extend_from_slice(&bgra);
        }
        out
    }

    /// A `.mat` naming the texture inputs it is given.
    fn mat(alpha: &str, textures: &[(&str, &str)]) -> String {
        let mut text = format!("<Material><Derived>Uber</Derived><AlphaMode>{alpha}</AlphaMode>");
        for (semantic, path) in textures {
            text.push_str(&format!(
                "<input><semantic>{semantic}</semantic><type>texture</type><value>{path}</value></input>"
            ));
        }
        text.push_str("</Material>");
        text
    }

    #[test]
    fn a_library_takes_what_another_resolved() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file("resources/art/x_d.dds", dds(4, 4, [10, 20, 30, 255]));
        // A worker thread reads the material, and the library that draws it
        // takes the work: the same material is neither read nor decoded
        // again when the look asks for it.
        let mut worker = Library::default();
        assert!(
            worker
                .capped_maps_dyed(
                    &files,
                    "resources/art/a.mat",
                    HEAD_MAX_SIDE,
                    Maps::All,
                    None,
                )
                .is_some()
        );
        let mut library = Library::default();
        library.absorb(&mut worker);
        assert!(
            library
                .capped_maps_dyed(
                    &files,
                    "resources/art/a.mat",
                    HEAD_MAX_SIDE,
                    Maps::All,
                    None,
                )
                .is_some()
        );
        assert_eq!(
            library.textures_read, 1,
            "the texture was not decoded again"
        );
        assert_eq!(library.materials_read, 1, "the material was not read again");
    }

    #[test]
    fn a_texture_two_materials_share_is_decoded_once() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file(
                "resources/art/b.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file("resources/art/x_d.dds", dds(4, 4, [10, 20, 30, 255]));
        let mut library = Library::default();
        assert!(library.named(&files, r"\art\a").is_some());
        assert!(library.named(&files, r"\art\b").is_some());
        assert_eq!(library.materials_read, 2);
        assert_eq!(library.textures_read, 1, "one file, decoded once");
        assert_eq!(library.texels, 4 * 4);
    }

    #[test]
    fn props_and_heads_are_priced_at_their_own_caps() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file(
                "resources/head.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file("resources/art/x_d.dds", dds(4, 4, [10, 20, 30, 255]));
        let mut library = Library::default();
        let prop = library.named(&files, r"\art\a").unwrap();
        let head = library.at(&files, "resources/head.mat").unwrap();
        assert_eq!((prop.cap, head.cap), (PROP_MAX_SIDE, HEAD_MAX_SIDE));
        // A 4×4 file is under both caps, so the sizes are the same; the
        // two caps still decode it separately, as the library documents.
        assert_eq!(library.textures_read, 2);
        assert_eq!(library.texels, 2 * 4 * 4);
    }

    /// A sky keeps the texels a prop's cap drops, still compressed, and the
    /// two forms of one material are kept apart.
    #[test]
    fn a_sky_is_larger_than_a_prop_and_stays_compressed() {
        let mut big = vec![0u8; 128];
        big[0..4].copy_from_slice(b"DDS ");
        big[4..8].copy_from_slice(&124u32.to_le_bytes());
        big[12..16].copy_from_slice(&1024u32.to_le_bytes());
        big[16..20].copy_from_slice(&1024u32.to_le_bytes());
        big[28..32].copy_from_slice(&9u32.to_le_bytes());
        big[76..80].copy_from_slice(&32u32.to_le_bytes());
        big[80..84].copy_from_slice(&4u32.to_le_bytes());
        big[84..88].copy_from_slice(b"DXT1");
        let mut side = 1024usize;
        while side >= 4 {
            big.extend(vec![0x55u8; (side / 4) * (side / 4) * 8]);
            side /= 2;
        }
        let input = |name: &str| {
            format!(
                "<input><semantic>{name}</semantic><type>texture</type><value>\\art\\big</value></input>"
            )
        };
        let sky = |alpha: &str, inputs: String| {
            format!(
                "<Material><Derived>Skydome</Derived><AlphaMode>{alpha}</AlphaMode>{inputs}</Material>"
            )
        };
        let files = Map::new()
            .file(
                "resources/art/dome.mat",
                sky("None", input("DiffuseMap") + &input("RotationMap1")),
            )
            .file(
                "resources/art/clouds.mat",
                sky("Blend", input("DiffuseMap")),
            )
            .file("resources/art/big.dds", big);
        let mut library = Library::default();
        library.set_prefer_gpu_textures(true);
        for path in ["resources/art/dome.mat", "resources/art/clouds.mat"] {
            for (cap, side) in [(PROP_MAX_SIDE, 512), (SKY_MAX_SIDE, 1024)] {
                let made = library.capped(&files, path, cap).expect(path);
                let gpu = made.diffuse_gpu.as_ref().expect("compressed");
                assert_eq!((gpu.width, gpu.height), (side, side), "{path} at {cap}");
                assert!(made.diffuse.is_none(), "{path} at {cap} was decoded");
            }
        }
        // Nothing lights a sky, so its normal map stays at a prop's cap.
        let dome = library
            .capped(&files, "resources/art/dome.mat", SKY_MAX_SIDE)
            .unwrap();
        assert_eq!(dome.normal.as_ref().unwrap().width, PROP_MAX_SIDE);
        // A head's cap still decodes the diffuse, for skin and face paint.
        let head = library.at(&files, "resources/art/dome.mat").unwrap();
        assert!(head.diffuse_gpu.is_none() && head.diffuse.is_some());
    }

    #[test]
    fn a_cap_shrinks_a_big_map_and_a_spent_budget_shrinks_it_further() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat("None", &[("DiffuseMap", r"\art\big_d")]),
            )
            .file("resources/art/big_d.dds", dds(8, 8, [10, 20, 30, 255]));
        let mut library = Library::with_budget(4);
        let material = library.named(&files, r"\art\a").unwrap();
        let diffuse = material.diffuse.as_ref().unwrap();
        assert_eq!((diffuse.width, diffuse.height), (2, 2));
        assert_eq!(library.shrunk, 1, "the budget cut it coarser");

        // A fresh run with room to spare leaves the 8×8 map as it is.
        let mut roomy = Library::default();
        let material = roomy.named(&files, r"\art\a").unwrap();
        assert_eq!(material.diffuse.as_ref().unwrap().width, 8);
        assert_eq!(roomy.shrunk, 0);
    }

    #[test]
    fn a_normal_map_is_the_rotation_map_unpacked() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat(
                    "None",
                    &[("DiffuseMap", r"\art\x_d"), ("RotationMap1", r"\art\x_n")],
                ),
            )
            .file("resources/art/x_d.dds", dds(4, 4, [200, 100, 50, 255]))
            .file("resources/art/x_n.dds", dds(4, 4, [0, 128, 90, 128]));
        let mut library = Library::default();
        let material = library.named(&files, r"\art\a").unwrap();
        let normal = material
            .normal
            .as_ref()
            .expect("the rotation map is the normal map");
        // The packed blue is the glow, so it does not come through.
        assert_eq!(normal.rgba[2], 255, "a flat normal points out");
        assert_eq!(normal.rgba[3], 255);
        assert_eq!(library.textures_read, 2);
        assert!(matches!(material.alpha, Alpha::Opaque));
        // Opaque: the rotation map is not used as opacity, so the diffuse
        // keeps its own alpha.
        assert_eq!(material.diffuse.as_ref().unwrap().rgba[3], 255);
    }

    #[test]
    fn a_tested_garment_with_no_red_in_its_rotation_map_is_solid() {
        // A tested garment (an Imperial guard's chest) whose rotation map
        // has no red: its diffuse alpha is shine, mostly near 0, and taken
        // as the cut-out it hid the whole chest.
        let garment = |derived: &str| {
            format!(
                "<Material><Derived>{derived}</Derived><AlphaMode>Test</AlphaMode>\
                 <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\x_d</value></input>\
                 <input><semantic>RotationMap1</semantic><type>texture</type><value>\\art\\x_n</value></input></Material>"
            )
        };
        let files = Map::new()
            .file("resources/art/g.mat", garment("Garment"))
            .file("resources/art/v.mat", garment("Uber"))
            .file("resources/art/x_d.dds", dds(2, 2, [200, 100, 50, 4]))
            .file("resources/art/x_n.dds", dds(2, 2, [0, 128, 0, 128]));
        let mut library = Library::default();
        let worn = library.named(&files, r"\art\g").unwrap();
        assert_eq!(worn.diffuse.as_ref().unwrap().rgba[3], 255);
        // Anything else (a tree's leaf card) keeps its diffuse's cut-out.
        let leaf = library.named(&files, r"\art\v").unwrap();
        assert_eq!(leaf.diffuse.as_ref().unwrap().rgba[3], 4);
    }

    #[test]
    fn a_tested_material_takes_its_opacity_from_the_rotation_map() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat(
                    "Test",
                    &[("DiffuseMap", r"\art\x_d"), ("RotationMap1", r"\art\x_n")],
                ),
            )
            .file("resources/art/x_d.dds", dds(2, 2, [200, 100, 50, 255]))
            .file("resources/art/x_n.dds", dds(2, 2, [255, 128, 0, 128]));
        let mut library = Library::default();
        let material = library.named(&files, r"\art\a").unwrap();
        assert_eq!(material.alpha, Alpha::Mask(0.5));
        assert_eq!(
            material.diffuse.as_ref().unwrap().rgba[3],
            0,
            "red 255 is fully see-through"
        );
        // Tested: the rotation map is decoded once for the normal map, and
        // the same pixels give the opacity.
        assert_eq!(library.textures_read, 2);
    }

    #[test]
    fn a_missing_texture_is_named_and_the_material_still_resolves() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat("None", &[("DiffuseMap", r"\art\gone_d")]),
            )
            .file(
                "resources/art/b.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file("resources/art/x_d.dds", dds(2, 2, [1, 2, 3, 255]));
        let mut library = Library::default();
        let material = library.named(&files, r"\art\a").unwrap();
        assert!(material.diffuse.is_none());
        assert_eq!(library.missing.len(), 1);
        assert!(library.report().contains("not in the install"));

        // A material file that is not there is reported too, and resolves
        // to nothing rather than to a guess.
        assert!(library.named(&files, r"\art\nothing").is_none());
        assert_eq!(library.missing.len(), 2);
    }

    #[test]
    fn unreadable_files_are_reported_with_the_reason() {
        let files = Map::new()
            .file("resources/art/a.mat", b"<Material>".to_vec())
            .file("resources/art/b.mat", b"\xff\xfe".to_vec())
            .file(
                "resources/art/c.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file("resources/art/x_d.dds", b"not a dds".to_vec());
        let mut library = Library::default();
        assert!(library.named(&files, r"\art\a").is_none());
        assert!(library.named(&files, r"\art\b").is_none());
        assert!(library.named(&files, r"\art\c").is_some());
        assert_eq!(library.failed.len(), 3, "{:?}", library.failed);
        let report = library.report();
        assert!(report.contains("3 unreadable"), "{report}");
    }

    #[test]
    fn a_palette_recolours_the_diffuse_where_its_mask_says() {
        let garment = mat(
            "None",
            &[
                ("DiffuseMap", r"\art\x_d"),
                ("PaletteMap", r"\art\x_pal"),
                ("PaletteMaskMap", r"\art\x_pm"),
            ],
        )
        .replace("Uber", "Garment")
        .replace("</Material>", "<input><semantic>palette1</semantic><type>vector4</type><value>0.5, 0.5, 0, 1</value></input></Material>");
        let files = Map::new()
            .file("resources/art/a.mat", garment)
            .file("resources/art/x_d.dds", dds(2, 2, [255, 0, 0, 255]))
            .file("resources/art/x_pal.dds", dds(1, 1, [255, 0, 0, 255]))
            .file("resources/art/x_pm.dds", dds(1, 1, [255, 0, 0, 255]));
        let mut library = Library::default();
        let material = library.named(&files, r"\art\a").unwrap();
        assert!(material.recolour, "the palette was applied");
        let diffuse = material.diffuse.as_ref().unwrap();
        // The map holds numbers, not a colour: a red texel is full occlusion,
        // no hue, no saturation and half lightness. A palette with no
        // saturation leaves no hue to turn, so the texel comes out neutral
        // grey, and the two palette maps are decoded too.
        assert_eq!(&diffuse.rgba[..4], &[180, 180, 180, 255]);
        assert_eq!(library.textures_read, 3);
        assert!(library.report().contains("1 recoloured from their palette"));
    }

    #[test]
    fn skin_keeps_the_colour_it_was_painted_with() {
        // A `SkinB` head's palette numbers come from the character's own
        // skin colour, so the file's neutral numbers are not painted when it
        // is read; the skin is painted once the colour is known.
        let head = mat(
            "None",
            &[
                ("DiffuseMap", r"\art\x_d"),
                ("PaletteMap", r"\art\x_pal"),
                ("PaletteMaskMap", r"\art\x_pm"),
            ],
        )
        .replace("Uber", "SkinB");
        let files = Map::new()
            .file("resources/art/a.mat", head)
            .file("resources/art/x_d.dds", dds(2, 2, [255, 0, 0, 255]))
            .file("resources/art/x_pal.dds", dds(1, 1, [255, 140, 120, 170]))
            .file("resources/art/x_pm.dds", dds(1, 1, [255, 0, 0, 255]));
        let mut library = Library::default();
        let material = library.named(&files, r"\art\a").unwrap();
        assert!(!material.recolour, "the palette was not applied");
        let diffuse = material.diffuse.as_ref().unwrap();
        assert_eq!(&diffuse.rgba[..4], &[255, 0, 0, 255]);
        // Its palette map and mask are kept for when the colour is known.
        assert!(material.skin_palette.is_some());
        assert_eq!(library.skin_kept, 0);
        let painted = material.skin_painted(diffuse, [63, 106, 109]);
        assert!(
            painted.rgba[0] < painted.rgba[1],
            "{:?}",
            &painted.rgba[..4]
        );
    }

    #[test]
    fn a_map_is_looked_for_in_the_folder_it_names() {
        // A `.mat` value that already is an install path is used as it
        // stands.
        assert_eq!(
            recolour_candidates(
                "resources/art/dynamic/player_character/head/texture/___psd/modernization/head_d.dds",
                "resources/art/defaultassets/black.dds"
            )[0],
            "resources/art/defaultassets/black.dds"
        );
        let head = recolour_candidates(
            "resources/art/dynamic/player_character/head/texture/___psd/modernization/head_d.dds",
            r"\art\dynamic\player_character\head\texture\___psd\head_human_non_a01c01_u_m",
        );
        assert_eq!(
            head[0],
            "resources/art/dynamic/player_character/head/texture/___psd/head_human_non_a01c01_u_m.dds"
        );
        assert_eq!(
            recolour_candidates("resources/art/x_d.dds", r"art\defaultassets\black")[0],
            "resources/art/defaultassets/black.dds"
        );
        // A name with no folder still tries beside the diffuse, then
        // `resources`.
        let bare = recolour_candidates("resources/art/x_d.dds", "black");
        assert_eq!(bare, ["resources/art/black.dds", "resources/black.dds"]);
    }

    #[test]
    fn a_palette_with_a_missing_map_is_named_and_left_alone() {
        let garment = mat(
            "None",
            &[
                ("DiffuseMap", r"\art\x_d"),
                ("PaletteMap", r"\art\x_pal"),
                ("PaletteMaskMap", r"\art\x_pm"),
            ],
        )
        .replace("Uber", "Garment")
        .replace("</Material>", "<input><semantic>palette1</semantic><type>vector4</type><value>0.5, 0.5, 0, 1</value></input></Material>");
        let files = Map::new()
            .file("resources/art/a.mat", garment)
            .file("resources/art/x_d.dds", dds(2, 2, [255, 0, 0, 255]))
            .file("resources/art/x_pal.dds", dds(1, 1, [255, 0, 0, 255]));
        let mut library = Library::default();
        let material = library.named(&files, r"\art\a").unwrap();
        assert!(!material.recolour);
        assert_eq!(
            material.diffuse.as_ref().unwrap().rgba[0],
            255,
            "the texture's own red"
        );
        assert!(
            library.report().contains("palette maps not in the install"),
            "{}",
            library.report()
        );
    }

    #[test]
    fn only_solid_and_cut_out_materials_cast_shadows() {
        let casts = |inside: &str| {
            let text = format!("<Material><Derived>Uber</Derived>{inside}</Material>");
            let files = Map::new().file("resources/art/a.mat", text);
            flags(&files, r"\art\a")
                .expect("a readable file")
                .casts_shadows
        };
        assert!(casts(""), "no mode at all is a solid material");
        for mode in ["None", "Test"] {
            let mode = format!("<AlphaMode>{mode}</AlphaMode>");
            assert!(casts(&mode), "{mode}");
            assert!(
                !casts(&format!("{mode}<GeometryType>Decal</GeometryType>")),
                "{mode}"
            );
        }
        for mode in ["Full", "MultipassFull", "Add", "Multiply"] {
            assert!(!casts(&format!("<AlphaMode>{mode}</AlphaMode>")), "{mode}");
        }
        // A skin is drawn solid whatever its file says, and an effect that
        // names no blending is drawn see-through. The file decides for both.
        let shader = |derived: &str, mode: &str| {
            let text = format!(
                "<Material><Derived>{derived}</Derived><AlphaMode>{mode}</AlphaMode></Material>"
            );
            let files = Map::new().file("resources/art/a.mat", text);
            flags(&files, r"\art\a")
                .expect("a readable file")
                .casts_shadows
        };
        assert!(!shader("SkinB", "Full"));
        assert!(shader("AnimatedUVAlphaBlend", "None"));
        assert!(flags(&Map::new(), r"\art\gone").is_none());
    }

    #[test]
    fn a_surface_says_whether_it_hides_what_is_behind_it() {
        let files = Map::new()
            .file(
                "resources/art/solid.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file("resources/art/glass.mat", mat("Blend", &[]))
            .file(
                "resources/art/hologram.mat",
                mat("None", &[]).replace("Uber", "EmissiveOnly"),
            )
            .file("resources/art/cut.mat", mat("Test", &[]));
        let solid = surface(&files, r"\art\solid").expect("opaque");
        assert_eq!(solid.alpha, Alpha::Opaque);
        assert!(solid.solid());
        assert!(!surface(&files, r"\art\glass").expect("blended").solid());
        assert!(
            !surface(&files, r"\art\hologram")
                .expect("a hologram")
                .solid()
        );
        assert!(!surface(&files, r"\art\cut").expect("tested").solid());
        assert!(surface(&files, r"\art\missing").is_none());
    }

    #[test]
    #[allow(deprecated)]
    fn a_skin_tint_paints_a_maps_average_the_chosen_colour() {
        // A head's map painted in one neutral tone with a dark detail on it:
        // the tint moves the tone and keeps the detail's contrast.
        let map = Decoded {
            width: 2,
            height: 1,
            rgba: vec![200, 160, 140, 255, 100, 80, 70, 255],
            mips: Vec::new(),
        };
        let tinted = tinted_skin(&map, [136, 115, 108]);
        let light = |at: usize| {
            let p = &tinted.rgba[at..at + 3];
            0.2126 * to_linear(p[0]) + 0.7152 * to_linear(p[1]) + 0.0722 * to_linear(p[2])
        };
        assert!(
            light(4) < light(0) * 0.3,
            "the dark texel stays well below the light one"
        );
        assert_eq!(tinted.rgba[3], 255);
        assert_eq!((tinted.width, tinted.height), (2, 1));
        // A map in one tone becomes the chosen colour itself.
        let flat = Decoded {
            width: 1,
            height: 1,
            rgba: vec![190, 160, 90, 255],
            mips: Vec::new(),
        };
        let painted = tinted_skin(&flat, [63, 106, 109]);
        for (got, want) in painted.rgba[..3].iter().zip([63u8, 106, 109]) {
            assert!(got.abs_diff(want) <= 1, "{:?}", &painted.rgba[..3]);
        }
    }

    #[test]
    #[allow(deprecated)]
    fn a_lighter_part_of_a_skin_map_keeps_the_skins_hue() {
        // A Twi'lek's map: the face in a warm tone, the lekku lighter and a
        // little paler. Painted teal, the lekku must come out a lighter teal,
        // not the blue-white that scaling each channel gave.
        let map = Decoded {
            width: 2,
            height: 1,
            rgba: vec![190, 150, 70, 255, 230, 215, 150, 255],
            mips: Vec::new(),
        };
        let tinted = tinted_skin(&map, [63, 106, 109]);
        let [r, g, b] = [tinted.rgba[4], tinted.rgba[5], tinted.rgba[6]];
        assert!(r < g && r < b, "lekku stay teal: {r} {g} {b}");
        assert!(b <= g + 25, "lekku do not swing blue: {r} {g} {b}");
        let face = &tinted.rgba[..3];
        assert!(face[0] < face[1], "the face is teal too: {face:?}");
    }

    #[test]
    fn a_gloss_map_becomes_roughness() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat(
                    "None",
                    &[("DiffuseMap", r"\art\x_d"), ("GlossMap", r"\art\x_s")],
                ),
            )
            .file("resources/art/x_d.dds", dds(2, 2, [1, 2, 3, 255]))
            .file("resources/art/x_s.dds", dds(2, 2, [0, 0, 0, 255]));
        let mut library = Library::default();
        let material = library.named(&files, r"\art\a").unwrap();
        let rough = material.roughness.as_ref().expect("gloss is roughness");
        assert_eq!(rough.rgba[1], 255, "no gloss is fully rough");
        assert_eq!(library.textures_read, 2);
    }

    #[test]
    fn character_shader_kind_and_params_are_read_from_mat() {
        let hair_mat = r#"<Material><Derived>HairC</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>RimWidth</semantic><type>float</type><value>2.0</value></input>
            <input><semantic>RimStrength</semantic><type>float</type><value>0.8</value></input>
        </Material>"#;
        let skin_mat = r#"<Material><Derived>SkinB</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>FleshBrightness</semantic><type>float</type><value>0.14</value></input>
            <input><semantic>FlushTone</semantic><type>vector3</type><value>0.9,0.3,0.2</value></input>
        </Material>"#;
        let eye_mat = r#"<Material><Derived>Eye</Derived><AlphaMode>None</AlphaMode></Material>"#;
        let files = Map::new()
            .file("resources/art/hair.mat", hair_mat)
            .file("resources/art/skin.mat", skin_mat)
            .file("resources/art/eye.mat", eye_mat);
        let mut library = Library::default();
        let hair = library.named(&files, r"\art\hair").unwrap();
        assert_eq!(hair.shader, ShaderKind::Hair);
        assert!((hair.character.rim_width - 2.0).abs() < 1e-4);
        assert!((hair.character.rim_strength - 0.8).abs() < 1e-4);

        let skin = library.named(&files, r"\art\skin").unwrap();
        assert_eq!(skin.shader, ShaderKind::Skin);
        assert!((skin.character.flesh_brightness - 0.14).abs() < 1e-4);
        assert!((skin.character.flush_tone[0] - 0.9).abs() < 1e-4);

        let eye = library.named(&files, r"\art\eye").unwrap();
        assert_eq!(eye.shader, ShaderKind::Eye);
    }

    #[test]
    fn opacity_fade_material_reads_its_distances_and_opacities() {
        let mat = r#"<Material><Derived>OpacityFade</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>OpacityFadeMinDistance</semantic><type>float</type><value>2</value></input>
            <input><semantic>OpacityFadeMaxDistance</semantic><type>float</type><value>25</value></input>
            <input><semantic>OpacityFadeMinOpacity</semantic><type>float</type><value>0</value></input>
            <input><semantic>OpacityFadeMaxOpacity</semantic><type>float</type><value>0.75</value>
            </input></Material>"#;
        let files = Map::new().file("resources/art/fade.mat", mat);
        let mut library = Library::default();
        let fade = library.named(&files, r"\art\fade").unwrap();
        assert_eq!(fade.shader, ShaderKind::OpacityFade);
        assert_eq!(fade.opacity_fade, Some([2.0, 25.0, 0.0, 0.75]));
        // It is blended, so it neither hides props nor blocks walking.
        let surface = surface(&files, r"\art\fade").unwrap();
        assert!(!surface.solid());
    }

    #[test]
    fn upscale_2x_doubles_dimensions_and_respects_cap() {
        let small = Decoded {
            width: 4,
            height: 4,
            rgba: vec![120; 4 * 4 * 4],
            mips: Vec::new(),
        };
        let up = upscale_2x_deposterize(&small);
        assert_eq!((up.width, up.height), (8, 8));
        assert!(up.rgba.iter().all(|&b| b == 120));

        let large = Decoded {
            width: UPSCALE_MAX_SIDE,
            height: 4,
            rgba: vec![90; (UPSCALE_MAX_SIDE as usize) * 4 * 4],
            mips: Vec::new(),
        };
        let same = upscale_2x_deposterize(&large);
        assert_eq!((same.width, same.height), (UPSCALE_MAX_SIDE, 4));
    }

    #[test]
    fn diffuse_deduplicates_unmasked_handles_and_uses_typed_tex_keys() {
        let files = Map::new()
            .file(
                "resources/art/a.mat",
                mat("None", &[("DiffuseMap", r"\art\x_d")]),
            )
            .file(
                "resources/art/b.mat",
                mat(
                    "Test",
                    &[("DiffuseMap", r"\art\x_d"), ("RotationMap1", r"\art\x_n")],
                ),
            )
            .file("resources/art/x_d.dds", dds(4, 4, [10, 20, 30, 255]))
            .file("resources/art/x_n.dds", dds(4, 4, [0, 128, 0, 128]));

        let mut library = Library::default();
        let mat_a = library.named(&files, r"\art\a").unwrap();
        // Opaque diffuse shares the exact Arc<Decoded> stored under TexKey::Raw without
        // inserting a duplicate "diffuse:..." entry in `library.textures`.
        let raw_arc = library
            .texture(&files, "resources/art/x_d.dds", PROP_MAX_SIDE)
            .unwrap();
        assert!(Arc::ptr_eq(mat_a.diffuse.as_ref().unwrap(), &raw_arc));
        assert_eq!(
            library.textures.len(),
            1,
            "unmasked diffuse must not insert a duplicate cache entry"
        );

        // Second lookup hits typed MatKey cache cleanly.
        let mat_a2 = library
            .capped_maps_dyed_hair(
                &files,
                "resources/ART/A.MAT",
                PROP_MAX_SIDE,
                Maps::All,
                None,
                None,
            )
            .unwrap();
        assert!(Arc::ptr_eq(&mat_a, &mat_a2));

        // Tested material whose rotation map carries no opacity also aliases the raw Arc.
        let mat_b = library.named(&files, r"\art\b").unwrap();
        assert!(Arc::ptr_eq(mat_b.diffuse.as_ref().unwrap(), &raw_arc));
    }

    fn scalar_upscale_2x_reference(map: &Decoded) -> Decoded {
        let (w, h) = (map.width, map.height);
        let texels = (w as usize) * (h as usize);
        let in_row_bytes = (w as usize) * 4;
        let mut depost = vec![0u8; texels * 4];
        for (y, dst_row) in depost.chunks_exact_mut(in_row_bytes).enumerate() {
            deposterize_row(&map.rgba, dst_row, y as i32, w, h);
        }
        let out_w = w * 2;
        let out_h = h * 2;
        let out_pair_bytes = (out_w as usize) * 2 * 4;
        let mut rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
        for (y, out_pair) in rgba.chunks_exact_mut(out_pair_bytes).enumerate() {
            upscale_row_pair(&depost, out_pair, y as i32, w, h);
        }
        Decoded {
            width: out_w,
            height: out_h,
            rgba,
            mips: Vec::new(),
        }
    }

    #[test]
    fn upscale_2x_deposterize_parallel_matches_serial_bit_for_bit() {
        for &(w, h) in &[(64u32, 64u32), (256, 256), (512, 512)] {
            let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
            for y in 0..h {
                for x in 0..w {
                    let idx = ((y * w + x) * 4) as usize;
                    // Combine diagonal edges, banding steps, and fine grain.
                    let edge = if x * 3 + y * 2 < (w * 2) { 240 } else { 20 };
                    rgba[idx] = ((edge + (x * 7 + y * 13) % 41) & 0xff) as u8;
                    rgba[idx + 1] = (((x * 5) ^ (y * 11)) & 0xff) as u8;
                    rgba[idx + 2] = ((255 - edge / 2 + (x + y) % 19) & 0xff) as u8;
                    rgba[idx + 3] = if (x + y) % 17 == 0 { 128 } else { 255 };
                }
            }
            let input = Decoded::new(w, h, rgba);
            let serial = scalar_upscale_2x_reference(&input);
            let parallel = upscale_2x_deposterize(&input);
            assert_eq!(parallel.width, serial.width);
            assert_eq!(parallel.height, serial.height);
            assert_eq!(
                parallel.rgba, serial.rgba,
                "parallel upscale diverged on {w}x{h}"
            );
        }
    }

    #[test]
    fn traces_real_character_materials_end_to_end() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        // An addon can bring maps of other sizes.
        install.set_override_dir(None);
        let catalog = crate::catalog::PrototypeCatalog::new(&install);
        let appearance = crate::appearance::appearance_for_record(
            &install,
            &catalog,
            "npp.companion.jedi_knight.kira_carsen",
        )
        .expect("resolve Kira Carsen appearance");
        let outfit = crate::appearance::outfit_for_appearance(&install, &appearance);
        let dyes = crate::appearance::look_dyes(&install, &appearance);
        let skin_rgb = crate::appearance::skin_colour(&install, &appearance).expect("skin colour");
        let face = crate::appearance::face_layers(&install, &appearance);

        let mut lib = Library::default();
        let mut saw_skin = false;
        let mut saw_eye = false;
        let mut saw_hair = false;
        let mut saw_garment = false;

        for part in &outfit.parts {
            let is_hair_slot =
                part.slot == "hair" || part.slot == "facehair" || part.slot == "beard";
            let hair_dye = is_hair_slot.then(|| dyes.get("hair").copied()).flatten();
            let part_dye = if is_hair_slot {
                None
            } else {
                dyes.get(&part.slot).copied()
            };
            if let Some(mat_path) = part.material.as_deref()
                && let Some(res) = lib.capped_maps_dyed_hair(
                    &install,
                    mat_path,
                    HEAD_MAX_SIDE,
                    Maps::All,
                    part_dye,
                    hair_dye,
                )
            {
                match res.shader {
                    ShaderKind::Skin => {
                        saw_skin = true;
                        let pal = res.skin_palette.as_ref().expect("SkinB has skin_palette");
                        let diff = res.diffuse.as_ref().expect("SkinB has diffuse");
                        assert!(
                            pal.map.width <= diff.width / 2 || pal.map.width == diff.width,
                            "SkinB paletteMap decoded at mip 1: pal={}x{} diff={}x{}",
                            pal.map.width,
                            pal.map.height,
                            diff.width,
                            diff.height
                        );
                        let painted = res.skin_painted(diff, skin_rgb);
                        assert_eq!((painted.width, painted.height), (diff.width, diff.height));
                        let complexion = face
                            .complexion
                            .as_deref()
                            .and_then(|p| lib.texture(&install, p, HEAD_MAX_SIDE));
                        let cosmetics = face
                            .cosmetics
                            .as_deref()
                            .and_then(|p| lib.texture(&install, p, HEAD_MAX_SIDE));
                        let scar = face
                            .scar
                            .as_deref()
                            .and_then(|p| lib.texture(&install, p, HEAD_MAX_SIDE));
                        let facepaint = face
                            .facepaint
                            .as_deref()
                            .and_then(|p| lib.texture(&install, p, HEAD_MAX_SIDE));
                        let composited = painted_face(
                            &painted,
                            complexion.as_deref(),
                            cosmetics.as_deref(),
                            scar.as_deref(),
                            facepaint.as_deref(),
                            res.character.flush_tone,
                        );
                        assert_eq!(composited.rgba.len(), diff.rgba.len());
                        assert!(res.gloss.is_some(), "SkinB has tinted gloss");
                        assert!(res.palette_mask.is_some(), "SkinB retains palette_mask");
                        eprintln!(
                            "TRACE SkinB ({}): diff={}x{} pal_mip1={}x{} flush={:?} gloss={}",
                            mat_path,
                            diff.width,
                            diff.height,
                            pal.map.width,
                            pal.map.height,
                            res.character.flush_tone,
                            res.gloss.is_some()
                        );
                    }
                    ShaderKind::Hair => {
                        saw_hair = true;
                        assert!(res.recolour, "HairC routed through palette::recolour");
                        assert!(res.gloss.is_some(), "HairC has tinted gloss");
                        assert!(res.palette_mask.is_some(), "HairC retains palette_mask");
                        let diff = res.diffuse.as_ref().expect("HairC has diffuse");
                        eprintln!(
                            "TRACE HairC ({}): diff={}x{} recolour={} gloss={} dir={} mask={}",
                            mat_path,
                            diff.width,
                            diff.height,
                            res.recolour,
                            res.gloss.is_some(),
                            res.direction.is_some(),
                            res.palette_mask.is_some()
                        );
                    }
                    ShaderKind::Garment => {
                        saw_garment = true;
                        assert!(res.gloss.is_some(), "Garment has tinted gloss");
                        let diff = res.diffuse.as_ref().expect("Garment has diffuse");
                        eprintln!(
                            "TRACE Garment ({}): diff={}x{} recolour={} gloss={} mask={} metallic={}",
                            mat_path,
                            diff.width,
                            diff.height,
                            res.recolour,
                            res.gloss.is_some(),
                            res.palette_mask.is_some(),
                            res.metallic
                        );
                    }
                    _ => {}
                }
            }
            for (_, ov_path) in &part.overrides {
                let eye_dye = dyes.get("eyes").copied();
                if let Some(res) =
                    lib.capped_maps_dyed(&install, ov_path, HEAD_MAX_SIDE, Maps::All, eye_dye)
                    && res.shader == ShaderKind::Eye
                {
                    saw_eye = true;
                    assert!(res.recolour, "Eye routed through palette::recolour");
                    assert!(res.gloss.is_some(), "Eye has tinted gloss");
                    assert!(res.raw_rotation.is_some(), "Eye retains raw_rotation");
                    assert!(res.palette_mask.is_some(), "Eye retains palette_mask");
                    let diff = res.diffuse.as_ref().expect("Eye has diffuse");
                    eprintln!(
                        "TRACE Eye ({}): diff={}x{} recolour={} gloss={} raw_rot={} mask={}",
                        ov_path,
                        diff.width,
                        diff.height,
                        res.recolour,
                        res.gloss.is_some(),
                        res.raw_rotation.is_some(),
                        res.palette_mask.is_some()
                    );
                }
            }
        }
        assert!(saw_skin, "expected SkinB material on Kira Carsen");
        assert!(saw_eye, "expected Eye material on Kira Carsen");
        assert!(saw_hair, "expected HairC material on Kira Carsen");
        assert!(saw_garment, "expected Garment material on Kira Carsen");
    }

    #[test]
    fn live_gom_palettes_match_xml_and_resolve_character_skin_hair_eyes() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let catalog = crate::catalog::PrototypeCatalog::new(&install);

        // 1. Verify GOM decoding matches loose garmenthue XML bit-for-bit.
        let xml_bytes = install
            .read("resources/art/dynamic/garmenthue/garmenthue_bh_h01_p.xml")
            .expect("garmenthue_bh_h01_p.xml exists")
            .expect("read xml");
        let xml_pal = fmt_swtor::appearance::read_dye_palette(&String::from_utf8_lossy(&xml_bytes))
            .expect("parse xml palette");
        let gom_fields = catalog
            .fields_by_name(&install, "dynamic.garmenthue.garmenthue_bh_h01_p")
            .expect("decode GOM prototype");
        let gom_pal = fmt_swtor::gom::known::surface_palette_from_fields(&gom_fields)
            .expect("decode GOM surface palette");
        assert!((gom_pal.hue - xml_pal.hue).abs() < 1e-4);
        assert!((gom_pal.saturation - xml_pal.saturation).abs() < 1e-4);
        assert!((gom_pal.brightness - xml_pal.brightness).abs() < 1e-4);
        assert!((gom_pal.contrast - xml_pal.contrast).abs() < 1e-4);
        for c in 0..3 {
            assert!((gom_pal.specular[c] - xml_pal.specular[c]).abs() < 1e-4);
            assert!((gom_pal.metallic_specular[c] - xml_pal.metallic_specular[c]).abs() < 1e-4);
        }

        // 2. Verify Kira Carsen resolves authored GOM palettes for skin, hair, and eyes,
        // and that recoloured hair diffuse has no stale DDS mipmaps.
        let appearance = crate::appearance::appearance_for_record(
            &install,
            &catalog,
            "npp.companion.jedi_knight.kira_carsen",
        )
        .expect("resolve Kira Carsen");
        let skin_pal =
            crate::appearance::skin_palette_with_catalog(&install, &catalog, &appearance)
                .expect("Kira Carsen authored GOM skincolor palette");
        assert!(
            skin_pal.contrast > 0.0,
            "authored skin palette has positive contrast"
        );
        let dyes = crate::appearance::look_dyes_with_catalog(&install, &catalog, &appearance);
        assert!(
            dyes.get("hair").and_then(|d| d.palettes()).is_some(),
            "Kira Carsen hair resolves authored GOM haircolor palette"
        );
        assert!(
            dyes.get("eyes").and_then(|d| d.palettes()).is_some(),
            "Kira Carsen eyes resolve authored GOM eyecolor palette"
        );

        let outfit = crate::appearance::outfit_for_appearance(&install, &appearance);
        let mut lib = Library::default();
        for part in &outfit.parts {
            if part.slot == "hair"
                && let Some(mat_path) = part.material.as_deref()
                && let Some(res) = lib.capped_maps_dyed_hair(
                    &install,
                    mat_path,
                    HEAD_MAX_SIDE,
                    Maps::All,
                    None,
                    dyes.get("hair").copied(),
                )
            {
                let diff = res.diffuse.as_ref().expect("hair diffuse");
                assert!(
                    diff.mips.is_empty(),
                    "recoloured hair diffuse must not retain stale DDS mipmaps"
                );
            }
        }
    }

    fn world_mat(derived: &str, alpha: &str, extra: &str) -> String {
        format!(
            r#"<Material><Name>m</Name><Derived>{derived}</Derived><AlphaMode>{alpha}</AlphaMode><AlphaTestValue>0.5</AlphaTestValue>
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\m_d</value></input>
                <input><semantic>RotationMap1</semantic><type>texture</type><value>\art\m_n</value></input>
                <input><semantic>GlossMap</semantic><type>texture</type><value>\art\m_s</value></input>
                {extra}
            </Material>"#
        )
    }

    const REFLECTS: &str =
        "<input><semantic>UsesReflection</semantic><type>bool</type><value>True</value></input>";

    fn world_files(material: String) -> Map {
        Map::new()
            .file("resources/art/m.mat", material)
            .file("resources/art/m_d.dds", red_bc3())
            .file("resources/art/m_n.dds", red_bc3())
            .file("resources/art/m_s.dds", red_bc3())
    }

    fn for_the_gpu(files: &Map) -> Arc<Resolved> {
        let mut library = Library::default();
        library.set_prefer_gpu_textures(true);
        library
            .capped_maps_dyed(files, "resources/art/m.mat", 512, Maps::All, None)
            .expect("the material resolves")
    }

    #[test]
    fn world_materials_keep_their_gloss_map_compressed() {
        for derived in ["Uber", "UberEnvBlend", "Ice", "Glass"] {
            let made = for_the_gpu(&world_files(world_mat(derived, "None", "")));
            assert!(made.gloss_gpu.is_some(), "{derived}");
            assert_eq!(
                made.world.gloss_path.as_deref(),
                Some("resources/art/m_s.dds"),
                "{derived}"
            );
            // The compressed map takes the place of the two uncompressed ones.
            assert!(
                made.roughness.is_none() && made.gloss.is_none(),
                "{derived}"
            );
            assert!(made.world.reads_gloss, "{derived}");
        }
        // Plain foliage has no gloss map in the game's shader. High quality
        // foliage has one, and hands it to the foliage shader by itself.
        let leaves = for_the_gpu(&world_files(world_mat("Vegetation", "None", "")));
        assert!(leaves.gloss_gpu.is_none() && !leaves.world.reads_gloss);
        assert!(!leaves.vegetation_high_quality);
        let leaves = for_the_gpu(&world_files(world_mat("VegetationHighQuality", "None", "")));
        assert!(leaves.gloss_gpu.is_some() && !leaves.world.reads_gloss);
        assert!(leaves.roughness.is_none() && leaves.gloss.is_none());
        assert!(leaves.vegetation_high_quality);
        assert_eq!(leaves.shader, ShaderKind::Vegetation);
    }

    #[test]
    fn a_plant_without_its_numbers_gets_the_shaders_own() {
        let params = |extra: &str| {
            let made = for_the_gpu(&world_files(world_mat("Vegetation", "None", extra)));
            (made.vegetation_params1, made.vegetation_params2)
        };
        assert_eq!(params(""), ([0.5, 100.0, 1.0, 0.3], [1.0, 1.0, 1.0, 0.0]));
        let set = "<input><semantic>vegetationParams1</semantic><type>vector4</type>\
                   <value>0,10,1,0.5</value></input>";
        assert_eq!(params(set), ([0.0, 10.0, 1.0, 0.5], [1.0, 1.0, 1.0, 0.0]));
    }

    #[test]
    fn a_detail_map_is_read_only_where_a_shader_needs_it() {
        let detail = |derived: &str, alpha: &str, extra: &str| {
            for_the_gpu(&world_files(world_mat(derived, alpha, extra)))
                .world
                .clone()
        };
        let plain = detail("Uber", "None", REFLECTS);
        assert!(plain.detail.is_none());
        assert_eq!(plain.maps().count(), 0);
        let blend = detail("UberEnvBlend", "None", "");
        assert_eq!(blend.detail_use, DetailUse::Crevice);
        assert_eq!(blend.detail_path.as_deref(), Some("resources/art/m_n.dds"));
        assert!(blend.maps().all(|(_, linear)| linear));
        // A cut-out's drawn diffuse carries the opacity where the reflection's
        // weight was.
        let cut = detail("Uber", "Test", REFLECTS);
        assert_eq!(cut.detail_use, DetailUse::ReflectionMask);
        assert_eq!(cut.detail_path.as_deref(), Some("resources/art/m_d.dds"));
        assert!(detail("Uber", "Test", "").detail.is_none());
    }

    #[test]
    fn glass_packs_its_reflection_weight_and_opacity() {
        let files = Map::new()
            .file(
                "resources/art/m.mat",
                world_mat(
                    "Glass",
                    "Full",
                    "<input><semantic>GlassParams</semantic><type>vector4</type><value>2,1,0.9,0</value></input>",
                ),
            )
            .file("resources/art/m_d.dds", dds(4, 4, [10, 20, 30, 200]))
            .file("resources/art/m_n.dds", dds(4, 4, [55, 128, 0, 128]))
            .file("resources/art/m_s.dds", dds(4, 4, [90, 80, 70, 60]));
        let made = for_the_gpu(&files);
        let diffuse = made.diffuse.as_ref().expect("glass is packed on the CPU");
        assert_eq!(diffuse.rgba[..4], [200, 200, 200, 200]);
        assert_eq!(made.world.glass_params, [2.0, 1.0, 0.9, 0.0]);
    }

    #[test]
    fn moving_and_stacked_surfaces_carry_their_second_maps() {
        let input = |name: &str, ty: &str, value: &str| {
            format!(
                "<input><semantic>{name}</semantic><type>{ty}</type><value>{value}</value></input>"
            )
        };
        let water = for_the_gpu(&world_files(world_mat(
            "Waterfall",
            "MultipassFull",
            &(input("AnimatedTexture2", "texture", r"\art\m_s")
                + &input("waterfallParams4", "vector4", "-0.3,0,2,1.2")
                + REFLECTS),
        )));
        assert_eq!(water.shader, ShaderKind::Waterfall);
        assert_eq!(water.alpha, Alpha::Blend);
        assert!(water.normal.is_none() && water.diffuse_gpu.is_some());
        let layers = water.world.layers.as_ref().expect("a waterfall's layers");
        assert!(layers.normal2.is_some() && layers.mask2.is_some());
        assert_eq!(layers.numbers[3], [-0.3, 0.0, 2.0, 1.2]);
        assert_eq!(water.gpu_maps().count(), 3);

        let goo = for_the_gpu(&world_files(world_mat(
            "UberScrolling",
            "Test",
            &(input("animTexUVScrollSpeed1", "uvscale", "-0.01,-0.03")
                + &input("animTexRotationSpeed2", "float", "0.2")
                + &input("DiffuseMap2", "texture", r"\art\m_d")),
        )));
        assert_eq!(goo.shader, ShaderKind::UberScrolling);
        let layers = goo
            .world
            .layers
            .as_ref()
            .expect("a scrolling surface's layers");
        assert_eq!(layers.numbers[1], [-0.01, -0.03, 0.5, 0.5]);
        assert_eq!(layers.numbers[3][2], 0.2);
        // Its cut comes from the moving layers, so the file is drawn as it is.
        assert!(goo.diffuse_gpu.is_some());

        let rock = for_the_gpu(&world_files(world_mat(
            "Rock",
            "None",
            &(input("RockProjectionColor", "vector4", "0.1,0.2,0.3,0.5")
                + &input("RockProjectionScale", "float", "10")
                + &input("UvScaling", "uvscale", "20,20")),
        )));
        assert_eq!(rock.shader, ShaderKind::Rock);
        assert!(rock.uv_scale.is_none(), "only the detail normal is scaled");
        let layers = rock.world.layers.as_ref().expect("a rock's layers");
        assert_eq!(layers.numbers[0], [0.1, 0.2, 0.3, 0.5]);
        assert_eq!(layers.numbers[1][..3], [10.0, 20.0, 20.0]);
    }

    /// One installed material of each small shader without lamps carries its
    /// own numbers and maps to the viewer.
    #[test]
    fn installed_flat_materials_carry_their_numbers() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let mut library = Library::default();
        library.set_prefer_gpu_textures(true);
        let mut read = |name: &str, kind: FlatKind, alpha: Alpha| {
            let made = library.named(&install, name).expect(name);
            assert_eq!(made.shader, ShaderKind::Flat(kind), "{name}");
            assert_eq!(made.alpha, alpha, "{name}");
            assert!(made.unlit, "{name}");
            assert_eq!(made.hdr_gain, 1.0, "{name}");
            made.world.layers.clone().expect(name)
        };
        read(
            "all_item_city_corner_stain",
            FlatKind::Fogged,
            Alpha::Multiply,
        );
        let sign = read("nar_item_signage_trims", FlatKind::Emissive, Alpha::Add);
        assert_eq!(sign.numbers[0], [1.0; 4]);
        assert_eq!(sign.numbers[1][1..3], [0.75, 0.75]);
        let ticker = read(
            "air_compressor_screen_ticker",
            FlatKind::Transition,
            Alpha::Opaque,
        );
        assert!(ticker.diffuse2.is_some() && ticker.mask2.is_some());
        assert_eq!(ticker.numbers[2], [2.333, 3.0, 0.06, 1.0]);
        assert_eq!(ticker.numbers[3], [0.0, 0.0, 1.0, 0.9]);
        let room = read(
            "ond_arch_fake_interior_01",
            FlatKind::Parallax,
            Alpha::Opaque,
        );
        assert!(room.mask2.is_some());
        assert_eq!(room.numbers[2][0], 230.0);
        let cloud = read("cloud_plane_01", FlatKind::Cloud, Alpha::Blend);
        assert!(cloud.mask2.is_some());
        assert_eq!(cloud.numbers[2], [-0.005, 0.001, 1.5, 12.0]);
        assert_eq!(cloud.numbers[5], [1.0, 1.0, 1000.0, 100.0]);
        read("design_state_blocks", FlatKind::Plain, Alpha::Opaque);
    }

    /// The throne room's window glass, read from the installed game.
    #[test]
    fn installed_glass_reads_its_own_numbers() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let mut library = Library::default();
        library.set_prefer_gpu_textures(true);
        let Some(glass) = library.capped_maps_dyed(
            &install,
            "resources/art/shaders/materials/ode_arch_throne_room_glass_light.mat",
            512,
            Maps::All,
            None,
        ) else {
            panic!("the installed game has this glass");
        };
        assert_eq!(glass.shader, ShaderKind::Glass);
        assert_eq!(glass.world.glass_params, [2.0, 1.0, 0.9, 0.0]);
        assert!(glass.uses_reflection);
        assert!(glass.gloss_gpu.is_some(), "the gloss map stays compressed");
        let diffuse = glass.diffuse.as_ref().expect("glass is packed on the CPU");
        assert!(
            diffuse
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2])
        );
    }

    #[test]
    fn sharing_some_materials_leaves_the_rest_and_counts_what_it_holds() {
        let files = Map::new()
            .file(
                "resources/head.mat",
                mat("None", &[("DiffuseMap", r"\art\head_d")]),
            )
            .file(
                "resources/robe.mat",
                mat("None", &[("DiffuseMap", r"\art\robe_d")]),
            )
            .file("resources/art/head_d.dds", dds(4, 4, [10, 20, 30, 255]))
            .file("resources/art/robe_d.dds", dds(8, 8, [10, 20, 30, 255]));
        let mut worker = Library::default();
        assert!(worker.at(&files, "resources/head.mat").is_some());
        assert!(worker.at(&files, "resources/robe.mat").is_some());
        let mut skins = Library::default();
        skins.share_materials(&worker, &HashSet::from(["resources/head.mat".to_string()]));
        assert_eq!(skins.held_bytes(), 4 * 4 * 4, "the head's and no more");
        assert!(worker.held_bytes() > skins.held_bytes());
        assert_eq!(skins.texels, 0, "none of it is on the budget");
        assert!(skins.at(&files, "resources/head.mat").is_some());
        assert_eq!(skins.textures_read, 0, "the head is not read again");
        assert!(skins.at(&files, "resources/robe.mat").is_some());
        assert_eq!(skins.textures_read, 1);
    }

    #[test]
    fn release_decoded_frees_each_texture_once_and_resets_the_budget() {
        let mut library = Library::with_budget(1_000);
        let shared = Arc::new(Decoded::new(2, 2, vec![7; 16]));
        let raw = |path: &str| TexKey::Raw {
            min_mip: 0,
            max_side: 512,
            path: path.to_string(),
        };
        library.textures.insert(raw("a.dds"), Some(shared.clone()));
        library.textures.insert(raw("b.dds"), Some(shared));
        library.textures.insert(raw("missing.dds"), None);
        library.texels = 900;
        assert!(library.holds_decoded());
        // Both keys hold the same texture, so its 16 bytes count once.
        assert_eq!(library.release_decoded(), 16);
        assert!(!library.holds_decoded());
        assert_eq!(library.texels, 0);
        assert_eq!(library.release_decoded(), 0);
    }

    /// Reads three materials and two more after a release, and answers the
    /// sizes and pixels of the last two with the texel count.
    #[allow(clippy::type_complexity)]
    fn props_read_late(release: bool, budget: usize) -> (Vec<(u32, u32, Vec<u8>)>, usize) {
        let mut files = Map::new();
        for (name, art) in [("a", "one"), ("b", "two"), ("c", "three"), ("d", "one")] {
            let texture = format!(r"\art\{art}");
            files = files.file(
                &format!("resources/{name}.mat"),
                mat("None", &[("DiffuseMap", texture.as_str())]),
            );
        }
        for (art, shade) in [("one", 10), ("two", 20), ("three", 30)] {
            files = files.file(
                &format!("resources/art/{art}.dds"),
                dds(8, 8, [shade, 20, 30, 255]),
            );
        }
        let mut library = Library::with_budget(budget);
        for path in ["resources/a.mat", "resources/b.mat"] {
            assert!(library.capped(&files, path, 512).is_some());
        }
        if release {
            assert!(library.release_except(|_, _| false).bytes > 0);
        }
        // `d` shares its texture with `a`. The texture of `c` is new.
        let late = ["resources/d.mat", "resources/c.mat"]
            .map(|path| {
                let made = library.capped(&files, path, 512).expect("resolved");
                let map = made.diffuse.as_ref().expect("a diffuse");
                (map.width, map.height, map.rgba.clone())
            })
            .to_vec();
        (late, library.texels)
    }

    #[test]
    fn textures_read_after_a_release_are_the_ones_read_without_it() {
        // The budgets hold all of the textures, two of them, one and a half
        // of them, and hardly any.
        for budget in [1_000, 128, 100, 20] {
            assert_eq!(
                props_read_late(true, budget),
                props_read_late(false, budget),
                "budget {budget}"
            );
        }
    }

    #[test]
    fn a_release_leaves_the_kept_materials_and_their_textures() {
        let files = Map::new()
            .file(
                "resources/head.mat",
                mat("None", &[("DiffuseMap", r"\art\head_d")]),
            )
            .file(
                "resources/robe.mat",
                mat("None", &[("DiffuseMap", r"\art\robe_d")]),
            )
            .file("resources/art/head_d.dds", dds(4, 4, [10, 20, 30, 255]))
            .file("resources/art/robe_d.dds", dds(8, 8, [10, 20, 30, 255]));
        let mut library = Library::default();
        for path in ["resources/head.mat", "resources/robe.mat"] {
            assert!(library.capped(&files, path, 512).is_some());
        }
        assert!(library.capped(&files, "resources/none.mat", 512).is_none());
        let (texels, read) = (library.texels, library.textures_read);
        let released = library.release_except(|path, _| path == "resources/head.mat");
        assert_eq!(released.materials(), 1);
        assert_eq!(released.bytes, 8 * 8 * 4, "the robe's texture alone");
        assert_eq!(library.held_bytes(), 4 * 4 * 4);
        assert_eq!(library.texels, texels);
        assert!(library.capped(&files, "resources/head.mat", 512).is_some());
        assert_eq!(library.textures_read, read, "the head is not read again");
        assert_eq!(library.release_except(|_, _| true).bytes, 0);
    }

    #[test]
    fn maps_of_emits_character_emissive_linear_and_extra_character_maps() {
        let one = |tag: u8| Arc::new(Decoded::new(1, 1, vec![tag, tag, tag, 255]));
        let base_resolved = |shader: ShaderKind| Resolved {
            path: "test.mat".to_string(),
            cap: 1024,
            shader,
            takes_skin: false,
            skin_palette: None,
            character: CharacterParams::default(),
            diffuse: None,
            diffuse_gpu: None,
            roughness: None,
            gloss: None,
            gloss_gpu: None,
            world: WorldSurface::default(),
            skin_raw_gloss: None,
            normal: None,
            normal_gpu: None,
            normal_path: None,
            raw_rotation: None,
            raw_rotation_gpu: None,
            palette_mask: None,
            palette_map_gpu: None,
            palette_mask_gpu: None,
            gpu_palettes: None,
            diffuse_path: None,
            emissive: Some(one(10)),
            emissive_gpu: None,
            direction: None,
            age_map: Some(one(20)),
            wrinkle_map: Some(one(30)),
            wrinkle_mask: Some(one(40)),
            wrinkle_intensity: 0.0,
            wrinkle_mult1: [0.0; 4],
            wrinkle_mult2: [0.0; 4],
            uses_fur: false,
            skin_detail_smoothing: 0.0,
            hue1: [1.0; 4],
            hue2: [1.0; 4],
            animated_texture1: None,
            scrolling_uv_speed: [0.0; 2],
            metallic: false,
            uses_reflection: false,
            reflection_intensity: 0.0,
            reflection_blur: 0.0,
            reflection_contrast: 0.0,
            reflection_spec: 1.0,
            layers: None,
            vfx_layers: Some(VfxLayers {
                rotation_map1: Some(one(50)),
                layer2: Some(one(60)),
                layer3: Some(one(70)),
                params: {
                    let layer = mat::AnimVfxLayer {
                        enable: false,
                        hsla: [0.0; 4],
                        pan: [0.0; 4],
                        rot: [0.0; 4],
                        tint_dist: [0.0; 4],
                        tint_only: false,
                        alpha_invert: false,
                        ignore_alpha: false,
                    };
                    mat::AnimVfx {
                        is_alpha_blend: false,
                        is_hueable: false,
                        diffuse_map: None,
                        rotation_map1: None,
                        animated_texture1: None,
                        animated_texture2: None,
                        layers: [layer.clone(), layer.clone(), layer],
                        layer1_tile: [1.0; 4],
                        layer3_tile: [1.0; 4],
                        distortion_enable: false,
                        distortion_pan: [0.0; 4],
                        distortion_rot: [0.0; 4],
                        projection_modes: [0.0; 4],
                        layer_blend_modes: [0.0; 4],
                        fresnel_enable: false,
                        fresnel_params: [0.0; 4],
                        fresnel_blend_modes: [0.0; 4],
                        fresnel_hue0: [0.0; 4],
                        fresnel_hue1: [0.0; 4],
                        diffuse_alpha_max: 1.0,
                        alpha_ref: 0.5,
                        fog_enable: false,
                        bloom: [0.0; 2],
                        clock_random_offset: [0.0; 4],
                    }
                },
            }),
            anim_flipbook: None,
            tint: [1.0; 4],
            uv_scroll: None,
            vegetation_params1: VEGETATION_PARAMS1,
            vegetation_params2: VEGETATION_PARAMS2,
            vegetation_high_quality: false,
            uv_rotation: None,
            uv_scale: None,
            hdr_gain: 1.0,
            alpha: Alpha::Opaque,
            two_sided: false,
            decal: false,
            unlit: false,
            skydome: false,
            fogged: true,
            env_blend_tile: None,
            opacity_fade: None,
            recolour: false,
            sampler: None,
        };

        let garment = Some(Arc::new(base_resolved(ShaderKind::Garment)));
        let garment_maps = maps_of(std::iter::once(&garment));
        assert_eq!(garment_maps.len(), 7);
        assert!(garment_maps.iter().all(|(_, linear)| *linear));

        let world = Some(Arc::new(base_resolved(ShaderKind::Other)));
        let world_maps = maps_of(std::iter::once(&world));
        assert_eq!(world_maps.len(), 7);
        assert!(!world_maps[0].1, "non-character emissive should stay sRGB");
        assert!(world_maps[1..].iter().all(|(_, linear)| *linear));

        let mut layered_res = base_resolved(ShaderKind::Other);
        layered_res.layers = Some(Layers {
            layer1: Some(one(80)),
            layer2: Some(one(90)),
            fresnel: Some(one(100)),
            params: mat::AnimLayers {
                is_alpha_blend: false,
                is_hueable: false,
                layer1: "l1.dds".to_string(),
                layer2: Some("l2.dds".to_string()),
                fresnel: Some("fr.dds".to_string()),
                tints: [[1.0; 4]; 3],
                hues: [[0.0; 4]; 2],
                scrolls: [[0.0; 2]; 3],
                rotation_speeds: [0.0; 3],
                rotation_pivots: [[0.5; 2]; 3],
                uses_uniform_clock: false,
                alpha_ref: 0.0,
                diffuse_alpha_max: 1.0,
                particle_hues: None,
                bloom: [0.0; 2],
            },
        });
        let layered = Some(Arc::new(layered_res));
        let layered_maps = maps_of(std::iter::once(&layered));
        assert_eq!(layered_maps.len(), 10);
        assert!(
            !layered_maps[0].1,
            "non-character emissive should stay sRGB"
        );
        assert!(
            layered_maps[1..].iter().all(|(_, linear)| *linear),
            "AnimatedUV layers and other non-diffuse maps must emit linear=true"
        );
    }

    #[test]
    fn resolves_animated_flipbook_and_expanded_anim_uv_vfx_fields() {
        let fb_add = r#"<Material><Name>fb_add</Name><Derived>AnimatedFlipbookHueable</Derived><AlphaMode>Add</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\fb_d</value></input>
            <input><semantic>AnimatedFlipbookParams</semantic><type>vector4</type><value>4,4,24,16</value></input>
            <input><semantic>ParticleHue0</semantic><type>vector4</type><value>1,0,0,0</value></input>
            <input><semantic>ParticleHue1</semantic><type>vector4</type><value>0,1,0,0.5</value></input>
            <input><semantic>ParticleHue2</semantic><type>vector4</type><value>0,0,1,1</value></input>
        </Material>"#;
        let fb_blend = r#"<Material><Name>fb_blend</Name><Derived>AnimatedFlipbookAlphaBlendHueable</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\fb_d</value></input>
        </Material>"#;
        let uv_blend = r#"<Material><Name>uv_blend</Name><Derived>AnimatedUVAlphaBlendHueable</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>AnimatedTexture1</semantic><type>texture</type><value>\art\uv_d</value></input>
            <input><semantic>ParticleHue0</semantic><type>vector4</type><value>0.2,0.3,0.4,0</value></input>
        </Material>"#;
        let vfx_clock = r#"<Material><Name>vfx_clock</Name><Derived>AnimatedVFXAlphaBlendHueable</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\fb_d</value></input>
            <input><semantic>ClockRandomOffset</semantic><type>vector4</type><value>0.42,0,0,0</value></input>
        </Material>"#;
        let files = Map::new()
            .file("resources/art/fb_add.mat", fb_add)
            .file("resources/art/fb_blend.mat", fb_blend)
            .file("resources/art/uv_blend.mat", uv_blend)
            .file("resources/art/vfx_clock.mat", vfx_clock)
            .file("resources/art/fb_d.dds", dds(2, 2, [255, 255, 255, 255]))
            .file("resources/art/uv_d.dds", dds(2, 2, [200, 200, 200, 255]));
        let mut library = Library::default();

        let r_add = library.named(&files, r"\art\fb_add").unwrap();
        assert_eq!(r_add.shader, ShaderKind::AnimatedFlipbook);
        assert_eq!(r_add.alpha, Alpha::Add);
        assert!(r_add.unlit);
        let fb = r_add.anim_flipbook.as_ref().expect("anim_flipbook");
        assert!(!fb.is_alpha_blend);
        assert!(fb.is_hueable);
        assert!(fb.particle_hues.is_some());

        let r_blend = library.named(&files, r"\art\fb_blend").unwrap();
        assert_eq!(r_blend.shader, ShaderKind::AnimatedFlipbook);
        assert_eq!(r_blend.alpha, Alpha::Blend);
        assert!(r_blend.anim_flipbook.as_ref().unwrap().is_alpha_blend);

        let r_uv = library.named(&files, r"\art\uv_blend").unwrap();
        assert_eq!(r_uv.alpha, Alpha::Blend);
        let layers = r_uv.layers.as_ref().expect("anim_layers");
        assert!(layers.params.is_alpha_blend);
        assert!(layers.params.is_hueable);
        assert!(layers.params.particle_hues.is_some());

        let r_vfx = library.named(&files, r"\art\vfx_clock").unwrap();
        assert_eq!(r_vfx.alpha, Alpha::Blend);
        let vfx = r_vfx.vfx_layers.as_ref().expect("vfx_layers");
        assert!(vfx.params.is_alpha_blend);
        assert!(vfx.params.is_hueable);
        assert!((vfx.params.clock_random_offset[0] - 0.42).abs() < 1e-4);
    }

    #[test]
    fn garment_and_eye_prefer_gpu_textures_skip_cpu_decode() {
        let bc3_dds = || -> Vec<u8> {
            let mut bytes = vec![0u8; 128 + 16];
            bytes[0..4].copy_from_slice(b"DDS ");
            bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
            bytes[8..12].copy_from_slice(&0x0002_1007u32.to_le_bytes());
            bytes[12..16].copy_from_slice(&4u32.to_le_bytes());
            bytes[16..20].copy_from_slice(&4u32.to_le_bytes());
            bytes[20..24].copy_from_slice(&16u32.to_le_bytes());
            bytes[28..32].copy_from_slice(&1u32.to_le_bytes());
            bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
            bytes[80..84].copy_from_slice(&4u32.to_le_bytes());
            bytes[84..88].copy_from_slice(b"DXT5");
            bytes[108..112].copy_from_slice(&0x1000u32.to_le_bytes());
            // DXT5 block: opaque alpha (255) and RGB565 pure red (0xF800) so mask.r == 255.
            bytes[128] = 255;
            bytes[129] = 255;
            bytes[136..138].copy_from_slice(&0xF800u16.to_le_bytes());
            bytes[138..140].copy_from_slice(&0xF800u16.to_le_bytes());
            bytes
        };
        let garment_mat = r#"<Material><Name>test_garment</Name><Derived>Garment</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\garment_d</value></input>
            <input><semantic>GlossMap</semantic><type>texture</type><value>\art\garment_s</value></input>
            <input><semantic>PaletteMap</semantic><type>texture</type><value>\art\garment_h</value></input>
            <input><semantic>PaletteMaskMap</semantic><type>texture</type><value>\art\garment_m</value></input>
            <input><semantic>palette1</semantic><type>vector4</type><value>0.2,0.5,0.1,1.0</value></input>
        </Material>"#;
        let eye_mat = r#"<Material><Name>test_eye</Name><Derived>Eye</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\eye_d</value></input>
            <input><semantic>GlossMap</semantic><type>texture</type><value>\art\eye_s</value></input>
            <input><semantic>RotationMap1</semantic><type>texture</type><value>\art\eye_n</value></input>
        </Material>"#;
        let files = Map::new()
            .file("resources/art/test_garment.mat", garment_mat)
            .file("resources/art/test_eye.mat", eye_mat)
            .file("resources/art/garment_d.dds", bc3_dds())
            .file("resources/art/garment_s.dds", bc3_dds())
            .file("resources/art/garment_h.dds", bc3_dds())
            .file("resources/art/garment_m.dds", bc3_dds())
            .file("resources/art/eye_d.dds", bc3_dds())
            .file("resources/art/eye_s.dds", bc3_dds())
            .file("resources/art/eye_n.dds", bc3_dds());
        let mut library = Library::default();
        library.set_prefer_gpu_textures(true);

        let g = library.named(&files, r"\art\test_garment").unwrap();
        assert_eq!(g.shader, ShaderKind::Garment);
        assert!(g.diffuse_gpu.is_some());
        assert!(g.diffuse.is_none());
        assert!(g.gloss_gpu.is_some());
        assert!(g.gloss.is_none());
        assert!(g.palette_map_gpu.is_some());
        assert!(g.palette_mask_gpu.is_some());
        assert!(g.gpu_palettes.is_some());
        assert!((g.gpu_palettes.unwrap()[0].hue - 0.2).abs() < 1e-4);

        let e = library.named(&files, r"\art\test_eye").unwrap();
        assert_eq!(e.shader, ShaderKind::Eye);
        assert!(e.diffuse_gpu.is_some());
        assert!(e.diffuse.is_none());
        assert!(e.gloss_gpu.is_some());
        assert!(e.gloss.is_none());
        assert!(e.raw_rotation_gpu.is_some());
        assert!(e.raw_rotation.is_none());
    }

    #[test]
    fn cpu_fallback_recolour_clears_gpu_maps_and_loads_cpu_gloss_and_roughness() {
        let bc3_dds = || -> Vec<u8> {
            let mut bytes = vec![0u8; 128 + 16];
            bytes[0..4].copy_from_slice(b"DDS ");
            bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
            bytes[8..12].copy_from_slice(&0x0002_1007u32.to_le_bytes());
            bytes[12..16].copy_from_slice(&4u32.to_le_bytes());
            bytes[16..20].copy_from_slice(&4u32.to_le_bytes());
            bytes[20..24].copy_from_slice(&16u32.to_le_bytes());
            bytes[28..32].copy_from_slice(&1u32.to_le_bytes());
            bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
            bytes[80..84].copy_from_slice(&4u32.to_le_bytes());
            bytes[84..88].copy_from_slice(b"DXT5");
            bytes[108..112].copy_from_slice(&0x1000u32.to_le_bytes());
            // DXT5 block: opaque alpha (255) and RGB565 pure red (0xF800) so mask.r == 255.
            bytes[128] = 255;
            bytes[129] = 255;
            bytes[136..138].copy_from_slice(&0xF800u16.to_le_bytes());
            bytes[138..140].copy_from_slice(&0xF800u16.to_le_bytes());
            bytes
        };

        for (derived, expected_kind) in [
            ("Garment", ShaderKind::Garment),
            ("HairC", ShaderKind::Hair),
            ("SkinB", ShaderKind::Skin),
        ] {
            for uncompressed_palette in [true, false] {
                let mat = format!(
                    r#"<Material><Name>test_{derived}</Name><Derived>{derived}</Derived><AlphaMode>None</AlphaMode>
                        <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\char_d</value></input>
                        <input><semantic>GlossMap</semantic><type>texture</type><value>\art\char_s</value></input>
                        <input><semantic>PaletteMap</semantic><type>texture</type><value>\art\char_h</value></input>
                        <input><semantic>PaletteMaskMap</semantic><type>texture</type><value>\art\char_m</value></input>
                        <input><semantic>palette1</semantic><type>vector4</type><value>0.35,0.6,0.2,1.0</value></input>
                    </Material>"#
                );
                let palette_bytes = if uncompressed_palette {
                    dds(4, 4, [200, 120, 60, 255])
                } else {
                    bc3_dds()
                };
                let mask_bytes = if uncompressed_palette {
                    bc3_dds()
                } else {
                    dds(4, 4, [255, 0, 0, 255])
                };
                let files = Map::new()
                    .file("resources/art/test_mat.mat", mat.as_bytes())
                    .file("resources/art/char_d.dds", bc3_dds())
                    .file("resources/art/char_s.dds", bc3_dds())
                    .file("resources/art/char_h.dds", palette_bytes)
                    .file("resources/art/char_m.dds", mask_bytes);

                let mut gpu_lib = Library::default();
                gpu_lib.set_prefer_gpu_textures(true);
                let got = gpu_lib.named(&files, r"\art\test_mat").unwrap();

                let mut cpu_lib = Library::default();
                cpu_lib.set_prefer_gpu_textures(false);
                let expected = cpu_lib.named(&files, r"\art\test_mat").unwrap();

                assert_eq!(got.shader, expected_kind);
                assert!(
                    got.diffuse_gpu.is_none(),
                    "{derived} (uncompressed_palette={uncompressed_palette}) must clear diffuse_gpu on CPU fallback"
                );
                assert!(
                    got.gloss_gpu.is_none(),
                    "{derived} (uncompressed_palette={uncompressed_palette}) must clear gloss_gpu on CPU fallback"
                );
                assert!(got.palette_map_gpu.is_none());
                assert!(got.palette_mask_gpu.is_none());
                assert!(got.gpu_palettes.is_none());
                if expected_kind == ShaderKind::Skin {
                    assert!(got.skin_palette.is_some());
                } else {
                    assert!(got.recolour);
                }
                assert!(got.gloss.is_some());
                assert!(got.roughness.is_some());
                assert_eq!(
                    got.diffuse.as_ref().map(|d| &d.rgba),
                    expected.diffuse.as_ref().map(|d| &d.rgba),
                    "{derived} (uncompressed_palette={uncompressed_palette}) fallback diffuse must match CPU reference"
                );
            }
        }
    }
    /// A 4 x 4 `DXT5` file of opaque pure red, which as a mask gives every
    /// texel to the first palette.
    fn red_bc3() -> Vec<u8> {
        let mut bytes = vec![0u8; 128 + 16];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&0x0002_1007u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&4u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&4u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&16u32.to_le_bytes());
        bytes[28..32].copy_from_slice(&1u32.to_le_bytes());
        bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
        bytes[80..84].copy_from_slice(&4u32.to_le_bytes());
        bytes[84..88].copy_from_slice(b"DXT5");
        bytes[108..112].copy_from_slice(&0x1000u32.to_le_bytes());
        bytes[128] = 255;
        bytes[129] = 255;
        bytes[136..138].copy_from_slice(&0xF800u16.to_le_bytes());
        bytes[138..140].copy_from_slice(&0xF800u16.to_le_bytes());
        bytes
    }

    fn palette_material(derived: &str) -> String {
        format!(
            r#"<Material><Name>test_{derived}</Name><Derived>{derived}</Derived><AlphaMode>None</AlphaMode>
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\char_d</value></input>
                <input><semantic>GlossMap</semantic><type>texture</type><value>\art\char_s</value></input>
                <input><semantic>PaletteMap</semantic><type>texture</type><value>\art\char_h</value></input>
                <input><semantic>PaletteMaskMap</semantic><type>texture</type><value>\art\char_m</value></input>
                <input><semantic>palette1</semantic><type>vector4</type><value>0.35,0.6,0.2,1.0</value></input>
            </Material>"#
        )
    }

    /// A rotation map goes to the GPU as it is compressed, for the painted
    /// form of a skin too. Its pixels are there for whoever asks for them.
    #[test]
    fn a_normal_map_stays_compressed_for_the_gpu() {
        let path = "resources/art/test_mat.mat";
        let material = |derived: &str| {
            palette_material(derived).replace(
                "</Material>",
                r"<input><semantic>RotationMap1</semantic><type>texture</type><value>\art\char_n</value></input></Material>",
            )
        };
        let files = |derived: &str, rotation: Vec<u8>| {
            Map::new()
                .file(path, material(derived).as_bytes())
                .file("resources/art/char_d.dds", red_bc3())
                .file("resources/art/char_s.dds", red_bc3())
                .file("resources/art/char_h.dds", red_bc3())
                .file("resources/art/char_m.dds", red_bc3())
                .file("resources/art/char_n.dds", rotation)
        };
        for derived in ["Uber", "Garment", "HairC", "SkinB", "Creature"] {
            let compressed = files(derived, red_bc3());
            let mut library = Library::default();
            library.set_prefer_gpu_textures(true);
            let made = library.at(&compressed, path).unwrap();
            let painted = library
                .cpu_maps_dyed_hair(&compressed, path, HEAD_MAX_SIDE, Maps::All, None, None)
                .unwrap();
            for made in [&made, &painted] {
                assert!(made.normal.is_none(), "{derived}");
                let map = made.normal_gpu.as_ref().expect(derived);
                assert_eq!(map.format, dds::GpuFormat::Bc5);
                assert!(
                    made.gpu_maps()
                        .any(|(m, linear)| linear && Arc::ptr_eq(m, map))
                );
            }

            let in_pixels = Library::default().at(&compressed, path).unwrap();
            assert!(in_pixels.normal_gpu.is_none());
            let pixels = library.decoded_normal(&compressed, &made).unwrap();
            assert_eq!(pixels.rgba, in_pixels.normal.as_ref().unwrap().rgba);

            // A file that is not compressed is unpacked pixel by pixel.
            let raw = files(derived, dds(4, 4, [0, 128, 0, 255]));
            let mut library = Library::default();
            library.set_prefer_gpu_textures(true);
            let made = library.at(&raw, path).unwrap();
            assert!(made.normal_gpu.is_none());
            let normal = made.normal.as_ref().expect(derived);
            assert_eq!(normal.rgba[..4], [255, 127, 128, 255]);
        }
        // A waterfall reads the packed map itself.
        let files = files("Waterfall", red_bc3());
        let mut library = Library::default();
        library.set_prefer_gpu_textures(true);
        let made = library.named(&files, r"\art\test_mat").unwrap();
        assert!(made.normal.is_none() && made.normal_gpu.is_none());
    }

    #[test]
    fn a_gpu_library_can_still_resolve_a_skin_for_cpu_painting() {
        let path = "resources/art/test_mat.mat";
        let files = Map::new()
            .file(path, palette_material("SkinB").as_bytes())
            .file("resources/art/char_d.dds", red_bc3())
            .file("resources/art/char_s.dds", red_bc3())
            .file("resources/art/char_h.dds", red_bc3())
            .file("resources/art/char_m.dds", red_bc3());
        let mut library = Library::default();
        library.set_prefer_gpu_textures(true);
        let all = Maps::All;
        let gpu = library
            .capped_maps_dyed_hair(&files, path, 512, all, None, None)
            .unwrap();
        assert!(gpu.has_gpu_maps() && gpu.skin_palette.is_none());

        let cpu = library
            .cpu_maps_dyed_hair(&files, path, 512, all, None, None)
            .unwrap();
        assert!(!cpu.has_gpu_maps());
        assert!(cpu.skin_palette.is_some() && cpu.skin_raw_gloss.is_some());
        let diffuse = cpu.diffuse.as_ref().unwrap();
        assert_ne!(cpu.skin_painted(diffuse, [63, 106, 109]).rgba, diffuse.rgba);

        // Neither form replaces the other, and the preference is kept.
        let again = library
            .capped_maps_dyed_hair(&files, path, 512, all, None, None)
            .unwrap();
        assert!(Arc::ptr_eq(&gpu, &again));
        assert!(library.prefer_gpu_textures);
    }

    #[test]
    fn shared_and_absorbed_gpu_maps_are_not_read_again() {
        let path = "resources/art/test_mat.mat";
        let files = Map::new()
            .file(path, palette_material("SkinB").as_bytes())
            .file("resources/art/char_d.dds", red_bc3())
            .file("resources/art/char_s.dds", red_bc3())
            .file("resources/art/char_h.dds", red_bc3())
            .file("resources/art/char_m.dds", red_bc3());
        let gone = Map::new();
        let gpu_library = || {
            let mut library = Library::default();
            library.set_prefer_gpu_textures(true);
            library
        };
        let mut worker = gpu_library();
        let made = worker
            .capped_maps_dyed_hair(&files, path, 512, Maps::All, None, None)
            .unwrap();
        assert_eq!(made.gpu_maps().count(), 4);

        let mut all = gpu_library();
        all.share(&worker);
        let mut some = gpu_library();
        some.share_materials(&worker, &HashSet::from([path.to_string()]));
        let mut none = gpu_library();
        none.share_materials(&worker, &HashSet::from(["resources/other.mat".to_string()]));
        assert!(none.gpu_textures.is_empty());
        let mut taken = gpu_library();
        taken.absorb(&mut worker);

        // Another material that names the same maps finds them too, so the
        // textures are looked up by themselves and not only through the one
        // that was shared.
        let paths: Vec<String> = ["d", "s", "h", "m"]
            .map(|map| format!("resources/art/char_{map}.dds"))
            .to_vec();
        for (name, library) in [
            ("share", &mut all),
            ("some", &mut some),
            ("absorb", &mut taken),
        ] {
            let read = library.textures_read;
            let again = library
                .capped_maps_dyed_hair(&gone, path, 512, Maps::All, None, None)
                .unwrap();
            assert!(Arc::ptr_eq(&made, &again), "{name}");
            for map in &paths {
                assert!(
                    library.raw_gpu(&gone, map, Some(512)).is_some(),
                    "{name}: {map}"
                );
            }
            assert_eq!(library.textures_read, read, "{name}");
        }
    }

    #[test]
    fn uncompressed_colour_and_gloss_maps_stay_raw_under_a_gpu_palette() {
        for derived in ["Garment", "GarmentScrolling", "HairC", "SkinB"] {
            let files = Map::new()
                .file(
                    "resources/art/test_mat.mat",
                    palette_material(derived).as_bytes(),
                )
                .file("resources/art/char_d.dds", dds(4, 4, [200, 120, 60, 255]))
                .file("resources/art/char_s.dds", dds(4, 4, [90, 80, 70, 60]))
                .file("resources/art/char_h.dds", red_bc3())
                .file("resources/art/char_m.dds", red_bc3());
            let mut library = Library::default();
            library.set_prefer_gpu_textures(true);
            let got = library.named(&files, r"\art\test_mat").unwrap();
            assert!(got.gpu_palettes.is_some(), "{derived}");
            assert!(
                got.diffuse_gpu.is_none() && got.gloss_gpu.is_none(),
                "{derived}"
            );
            assert_eq!(got.diffuse.as_ref().unwrap().rgba[..4], [200, 120, 60, 255]);
            assert_eq!(got.gloss.as_ref().unwrap().rgba[..4], [90, 80, 70, 60]);
            assert!(got.roughness.is_none(), "{derived}");
        }
    }
}
