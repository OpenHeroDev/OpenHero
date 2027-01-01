//! A recolourable material's palette, applied to its diffuse: skin, hair,
//! eyes and cloth get the hues their `.mat` or their dye asks for instead of
//! the flat colours the texture was painted in.
//!
//! Which texels are recoloured, and by which palette, is read from the
//! game's own pixel shader. `shaders.bin` holds `SkinB` as Direct3D 9
//! bytecode, and its palette block does this for each texel:
//!
//! - it samples the mask map at the diffuse's own uv;
//! - the mask's red and green are added for how much of the texel the
//!   recolour covers, so a texel with a black mask keeps its colour;
//! - red against green picks which palette's numbers apply, red at or above
//!   green choosing the first;
//! - it samples the palette map at the same uv with a level of detail of one,
//!   which is the blur a mip below the walk gives.
//!
//! The colour a covered texel takes is built as the community's HeroEngine
//! shader graphs for Blender build it (`OpenHero_Reference/blender shaders`,
//! the `HuePixel` and `ManipulateHSL` groups). The palette map is not a
//! picture. Each of its channels holds one number:
//!
//! - red is ambient occlusion, the baked shading in creases;
//! - green is the hue, stored as `green × 0.392 − 0.098`;
//! - blue is the saturation, stored as `blue × 0.588`;
//! - alpha is the lightness, stored as `alpha × 0.706`.
//!
//! The palette then moves those numbers. The hue is turned by the palette's
//! hue and wrapped round. The saturation is raised to the power of the
//! palette's saturation and multiplied by one minus it. The lightness is
//! raised to the power of the contrast, multiplied by the contrast, and lifted
//! by the brightness. The occlusion, itself lifted by the brightness,
//! multiplies the lightness. The result is turned from hue, saturation and
//! lightness into a colour and blended over the diffuse by the mask's amount.
//!
//! The saturation formula was checked against the install: the
//! representative colour each garment dye file stores is matched far better
//! by this formula than by the other ways of applying a saturation tried
//! (`docs/REFERENCES.md`).
//!
//! Every material in the install carries the same numbers, hue 0,
//! saturation 0.5, brightness 0 and contrast 1, because a character's own
//! skin, hair and dye colours replace them at run time. A material with all
//! four numbers zero reads as that same set, because zeros would paint it
//! black.

use fmt_swtor::dds::{Decoded, nearest_byte};
use fmt_swtor::mat::SurfacePalette;

/// How the palette map's green channel stores the hue: the hue is
/// `green × HUE_SCALE + HUE_OFFSET`, before the palette turns it.
const HUE_SCALE: f32 = 0.3923;
const HUE_OFFSET: f32 = -0.09806;
/// The palette map's blue channel times this is the saturation.
const SATURATION_SCALE: f32 = 0.5882;
/// The palette map's alpha times this is the lightness.
const LIGHTNESS_SCALE: f32 = 0.70588;

/// The two palettes a material shifts its colours by, and the maps that say
/// where and from which hue.
pub struct Recolour<'a> {
    pub palettes: [SurfacePalette; 2],
    /// The map each recoloured texel takes its colour from, if the install
    /// has it. Without one there is no colour to move to, and the diffuse is
    /// left alone.
    pub palette_map: Option<&'a Decoded>,
    /// Where the recolour applies: red and green for the amount and the
    /// palette, blue for the metallic mask.
    pub mask: &'a Decoded,
}

/// Runs `paint` on every row of a picture (its number from the top, and its
/// texels), on several threads for a picture large enough to be worth it. A
/// row must not depend on another.
fn paint_rows(rgba: &mut [u8], width: u32, paint: impl Fn(u32, &mut [u8]) + Sync) {
    let row_bytes = width as usize * 4;
    let rows = rgba.len() / row_bytes;
    let workers = if rgba.len() < 256 * 256 * 4 {
        1
    } else {
        tor_vfs::priority::workers().clamp(1, 8)
    };
    let rows_each = rows.div_ceil(workers).max(1);
    let run = |first: usize, block: &mut [u8]| {
        for (r, row) in block.chunks_exact_mut(row_bytes).enumerate() {
            paint((first + r) as u32, row);
        }
    };
    if workers == 1 {
        return run(0, rgba);
    }
    let prio = tor_vfs::priority::Inherit::here();
    std::thread::scope(|scope| {
        for (part, block) in rgba.chunks_mut(rows_each * row_bytes).enumerate() {
            let run = &run;
            scope.spawn(move || {
                tor_vfs::priority::inherit(prio);
                run(part * rows_each, block);
            });
        }
    });
}

/// How many texels [`paint_blocks`] hands over at once. The processor then works
/// on several of them with each instruction.
pub(crate) const BLOCK: usize = 16;

/// A number for each texel of a block.
pub(crate) type Numbers = [f32; BLOCK];

/// What `number` gives for each texel of a block.
#[inline(always)]
pub(crate) fn each(number: impl Fn(usize) -> f32) -> Numbers {
    std::array::from_fn(number)
}

/// The four channels of a block of texels, with each byte divided by `most`.
#[inline(always)]
pub(crate) fn numbers_of(texels: &[[u8; 4]; BLOCK], most: f32) -> [Numbers; 4] {
    let words: [u32; BLOCK] = std::array::from_fn(|x| u32::from_le_bytes(texels[x]));
    std::array::from_fn(|channel| {
        std::array::from_fn(|x| ((words[x] >> (8 * channel)) & 255) as i32 as f32 / most)
    })
}

/// A block of texels from its four channels. Numbers below 0 become 0, numbers
/// above 1 become 255, and the ones between are rounded to the nearest byte.
#[inline(always)]
pub(crate) fn texels_of(numbers: &[Numbers; 4]) -> [[u8; 4]; BLOCK] {
    let byte = |channel: usize, x: usize| {
        let number = numbers[channel][x].clamp(0.0, 1.0) * 255.0;
        u32::from(nearest_byte(number)) << (8 * channel)
    };
    std::array::from_fn(|x| (byte(0, x) | byte(1, x) | byte(2, x) | byte(3, x)).to_le_bytes())
}

/// [`paint_rows`] in blocks of [`BLOCK`] texels. `start` makes what a row needs.
/// `paint` gets it, the block's first column and the block's texels. The last
/// block of a row is filled up with texels that are not kept.
pub(crate) fn paint_blocks<R>(
    rgba: &mut [u8],
    width: u32,
    start: impl Fn(u32) -> R + Sync,
    paint: impl Fn(&R, usize, &mut [[u8; 4]; BLOCK]) + Sync,
) {
    paint_rows(rgba, width, |y, row| {
        let made = start(y);
        for (at, texels) in row.as_chunks_mut::<4>().0.chunks_mut(BLOCK).enumerate() {
            if let Some(whole) = texels.as_mut_array::<BLOCK>() {
                paint(&made, at * BLOCK, whole);
            } else {
                let mut block = [[0; 4]; BLOCK];
                block[..texels.len()].copy_from_slice(texels);
                paint(&made, at * BLOCK, &mut block);
                texels.copy_from_slice(&block[..texels.len()]);
            }
        }
    });
}

/// `diffuse` with its paletted pixels recoloured. Pixels the mask leaves at
/// zero keep their colour, and so does everything when there is no palette
/// map to take a colour from.
pub fn recolour(diffuse: &Decoded, recolour: &Recolour) -> Decoded {
    let mut out = diffuse.clone();
    let (width, height) = (diffuse.width, diffuse.height);
    let texels = (width as usize) * (height as usize);
    if width == 0 || height == 0 || diffuse.rgba.len() < texels * 4 {
        return out;
    }
    // Recolouring rewrites mip 0 in place; discard the source DDS mip chain so
    // the uploader regenerates mips from the recoloured pixels rather than
    // sampling stale un-recoloured lower mips at distance.
    out.mips.clear();
    paint_rows(&mut out.rgba[..texels * 4], width, |y, row| {
        let across = (y as f32 + 0.5) / height as f32;
        for (x, texel) in row.chunks_exact_mut(4).enumerate() {
            let along = (x as f32 + 0.5) / width as f32;
            let mask = sample_bilinear(recolour.mask, along, across);
            let pixel = [texel[0], texel[1], texel[2]];
            texel[..3].copy_from_slice(&shifted(pixel, mask, along, across, recolour));
        }
    });
    out
}

/// `diffuse` with its paletted pixels recoloured using `SkinB`'s exact shader
/// formula (`H = frac(g + hue - 0.5)`, `S = saturate(b - sat + 0.5)`,
/// `L = lerp(bri, 1, con * a^con)`, `rgb * occlusion`).
pub fn recolour_skin(diffuse: &Decoded, recolour: &Recolour) -> Decoded {
    let mut out = diffuse.clone();
    let (width, height) = (diffuse.width, diffuse.height);
    let texels = (width as usize) * (height as usize);
    if width == 0 || height == 0 || diffuse.rgba.len() < texels * 4 {
        return out;
    }
    // Discard source DDS mip levels so lower mips reflect the painted skin.
    out.mips.clear();
    let Some(map) = recolour.palette_map else {
        return out;
    };
    let mask = Sampler::new(recolour.mask, width, height);
    let map = Sampler::new(map, width, height);
    // Where the map is read texel for texel its alpha is one of 256 values,
    // so the lightness, the only costly part, is worked out once for each.
    let lightness = map.direct.then(|| {
        recolour.palettes.each_ref().map(|palette| {
            std::array::from_fn::<f32, 256, _>(|alpha| {
                skin_lightness(alpha as f32 / 255.0, palette)
            })
        })
    });
    let numbers = recolour.palettes.each_ref().map(neutral);
    let hues_are_near = numbers.iter().all(|(hue, ..)| (-0.5..1.5).contains(hue));
    paint_blocks(
        &mut out.rgba[..texels * 4],
        width,
        |y| (mask.row(y), map.row(y)),
        |(mask, map), first, block| {
            let [red, green, ..] = mask.block(first);
            let amount = each(|x| (red[x] + green[x]).clamp(0.0, 1.0));
            if amount.iter().all(|amount| *amount <= 0.0) {
                return;
            }
            let second: [bool; BLOCK] = std::array::from_fn(|x| red[x] < green[x]);
            let pick = |of: [f32; 2]| each(|x| if second[x] { of[1] } else { of[0] });
            let [occlusion, green, blue, alpha] = map.block(first);
            let lightness = each(|x| {
                let palette = usize::from(second[x]);
                match &lightness {
                    Some(table) => {
                        let alpha = map.top.get((first + x) * 4 + 3);
                        table[palette][usize::from(alpha.copied().unwrap_or(0))]
                    }
                    None => skin_lightness(alpha[x], &recolour.palettes[palette]),
                }
            });
            let hue = pick(numbers.map(|(hue, ..)| hue));
            let turns = each(|x| green[x] + hue[x] - 0.5);
            let hue = if hues_are_near {
                each(|x| part_of_near_turn(turns[x]))
            } else {
                each(|x| turns[x].rem_euclid(1.0))
            };
            let saturation = pick(numbers.map(|(_, saturation, ..)| saturation));
            let saturation = each(|x| (blue[x] - saturation[x] + 0.5).clamp(0.0, 1.0));
            let mut target = [[0.0; BLOCK]; 3];
            for x in 0..BLOCK {
                let colour = hsl_to_rgb(hue[x], saturation[x], lightness[x]);
                target[0][x] = colour[0] * occlusion[x];
                target[1][x] = colour[1] * occlusion[x];
                target[2][x] = colour[2] * occlusion[x];
            }
            let mut colour = numbers_of(block, 255.0);
            for (colour, target) in colour.iter_mut().zip(&target) {
                for x in 0..BLOCK {
                    let moved = colour[x] + (target[x] - colour[x]) * amount[x];
                    colour[x] = if amount[x] > 0.0 { moved } else { colour[x] };
                }
            }
            *block = texels_of(&colour);
        },
    );
    out
}

/// Tints a `_s.dds` gloss map using the material's palette specular and
/// metallic-specular colours blended by `paletteMask.b`.
///
/// When `garment_bands` is true (`Garment` shader), also evaluates the 3-band
/// `paletteMetallicAdjust` and `paletteEnvMapAdjust` curves on both gloss RGB
/// and gloss alpha. When false (`SkinB`, `HairC`, `Eye`), leaves gloss alpha
/// untouched.
pub fn recolour_gloss(gloss: &Decoded, recolour: &Recolour, garment_bands: bool) -> Decoded {
    let mut out = gloss.clone();
    let (width, height) = (gloss.width, gloss.height);
    let texels = (width as usize) * (height as usize);
    if width == 0 || height == 0 || gloss.rgba.len() < texels * 4 {
        return out;
    }
    // Discard source DDS mip levels so lower mips match the tinted gloss map.
    out.mips.clear();
    let mask = Sampler::new(recolour.mask, width, height);
    let [p1, p2] = &recolour.palettes;
    paint_blocks(
        &mut out.rgba[..texels * 4],
        width,
        |y| mask.row(y),
        |mask, first, block| {
            let [red, green, metallic, _] = mask.block(first);
            let orig = numbers_of(block, 255.0);
            let amount = each(|x| (red[x] + green[x]).clamp(0.0, 1.0));
            let t = each(|x| green[x] / (red[x] + green[x] + 0.0001));
            // A garment's metallic mask has three bands. Anything else has the
            // first one only, which is the mask itself.
            let (b1, upper) = if garment_bands {
                let m_raw = each(|x| {
                    let env_z = lerp1(p1.env_map_adjust[2], p2.env_map_adjust[2], t[x]);
                    let env_w = lerp1(p1.env_map_adjust[3], p2.env_map_adjust[3], t[x]);
                    (env_w * metallic[x] + env_z).clamp(0.0, 1.0)
                });
                let b1 = each(|x| (m_raw[x] * 3.0).clamp(0.0, 1.0));
                let b2 = each(|x| ((m_raw[x] - 0.33333) * 3.0).clamp(0.0, 1.0));
                let b3 = each(|x| ((m_raw[x] - 0.66666) * 3.0).clamp(0.0, 1.0));
                (b1, Some((b2, b3)))
            } else {
                (metallic, None)
            };
            // `paletteMetallicAdjust` at a texel, from what it is without it.
            let adjust = |at: usize, without: f32, b2: &Numbers| {
                each(|x| {
                    let adjust = lerp1(p1.metallic_adjust[at], p2.metallic_adjust[at], t[x]);
                    lerp1(without, adjust, b2[x])
                })
            };
            let s1 = each(|x| (b1[x] * 2.0).clamp(0.0, 1.0));
            let s2 = each(|x| ((b1[x] - 0.5) * 2.0).max(0.0));
            let blend = |from: &Numbers, to: &Numbers| {
                each(|x| {
                    let blended = lerp1(from[x], to[x], amount[x]);
                    if amount[x] > 0.0 { blended } else { from[x] }
                })
            };
            let mut made = orig;
            for channel in 0..3 {
                let mut tinted = each(|x| {
                    let spec = lerp1(p1.specular[channel], p2.specular[channel], t[x]);
                    let metal_spec = lerp1(
                        p1.metallic_specular[channel],
                        p2.metallic_specular[channel],
                        t[x],
                    );
                    let base_tint = lerp1(1.0, spec, s1[x]);
                    lerp1(base_tint, metal_spec, s2[x]) * orig[0][x]
                });
                if let Some((b2, b3)) = &upper {
                    let (add, scale) = (adjust(0, 0.0, b2), adjust(1, 1.0, b2));
                    tinted = each(|x| {
                        let adjusted = (scale[x] * tinted[x] + add[x]).clamp(0.0, 2.0);
                        lerp1(lerp1(tinted[x], adjusted, b2[x]), 2.0, b3[x])
                    });
                }
                made[channel] = blend(&orig[channel], &tinted);
            }
            if let Some((b2, b3)) = &upper {
                let (add, scale) = (adjust(2, 0.0, b2), adjust(3, 1.0, b2));
                let alpha = each(|x| {
                    let adjusted = (scale[x] * orig[3][x] + add[x]).clamp(0.0, 1.0);
                    lerp1(adjusted, 2.0, b3[x])
                });
                made[3] = blend(&orig[3], &alpha);
            }
            *block = texels_of(&made);
        },
    );
    out
}

/// Computes a garment texel's metallic factor from its bilinearly sampled
/// palette mask and its two palettes' `EnvMapAdjust` (`z` = offset, `w` = scale):
/// `saturate(envAdj.w * mask.b + envAdj.z) * saturate(mask.r + mask.g)`.
pub fn garment_metallic(mask: [f32; 4], palettes: &[SurfacePalette; 2]) -> f32 {
    let sum = mask[0] + mask[1];
    let amount = sum.clamp(0.0, 1.0);
    if amount <= 0.0 {
        return 0.0;
    }
    let t = mask[1] / (sum + 0.0001);
    let env_z = lerp1(
        palettes[0].env_map_adjust[2],
        palettes[1].env_map_adjust[2],
        t,
    );
    let env_w = lerp1(
        palettes[0].env_map_adjust[3],
        palettes[1].env_map_adjust[3],
        t,
    );
    let m_raw = (env_w * mask[2] + env_z).clamp(0.0, 1.0);
    amount * m_raw
}

/// Builds a glTF/Bevy metallic-roughness texture for a `Garment` material
/// using the tinted gloss map's alpha for perceptual roughness (green) and
/// [`garment_metallic`] from `paletteMask.b` and `paletteEnvMapAdjust` for
/// metallic (blue).
pub fn garment_metallic_roughness(
    gloss: &Decoded,
    mask: &Decoded,
    palettes: &[SurfacePalette; 2],
) -> Decoded {
    let (width, height) = (gloss.width, gloss.height);
    let texels = (width as usize) * (height as usize);
    if width == 0 || height == 0 || gloss.rgba.len() < texels * 4 {
        return gloss.clone();
    }
    let pixels = gloss.rgba.as_chunks::<4>().0;
    let has_alpha_gloss = pixels.iter().any(|p| p[3] < 255);
    let mut rgba = vec![0; texels * 4];
    paint_rows(&mut rgba, width, |y, row| {
        let across = (y as f32 + 0.5) / height as f32;
        for (x, texel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let along = (x as f32 + 0.5) / width as f32;
            let p = pixels[y as usize * width as usize + x];
            let gloss_val = if has_alpha_gloss {
                f32::from(p[3]) / 255.0
            } else {
                (0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]))
                    / 255.0
            };
            let roughness = (1.0 - gloss_val * 0.85).clamp(0.15, 1.0);
            let m_tex = sample_bilinear(mask, along, across);
            let metallic = garment_metallic(m_tex, palettes).clamp(0.0, 1.0);
            *texel = [
                p[0],
                (roughness * 255.0).round() as u8,
                (metallic * 255.0).round() as u8,
                255,
            ];
        }
    });
    Decoded {
        width,
        height,
        rgba,
        mips: Vec::new(),
    }
}

/// Loads an authored per-species or per-dye HSbc `<Palette>` record from
/// `files` using the `<BaseFile>` path recorded in `table` for `id`, when the
/// install (or a mod) ships that XML file. Returns `None` when no authored
/// palette file exists so callers can fall back cleanly to representative
/// swatch inversion.
pub fn authored_palette(
    files: &dyn crate::materials::Files,
    table: &fmt_swtor::appearance::Colours,
    id: u32,
) -> Option<SurfacePalette> {
    let path = table.file(id)?;
    let bytes = files.read(path)?.ok()?;
    fmt_swtor::appearance::read_dye_palette(&String::from_utf8_lossy(&bytes))
}

#[inline]
fn lerp1(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp1(a[0], b[0], t),
        lerp1(a[1], b[1], t),
        lerp1(a[2], b[2], t),
    ]
}

#[inline]
fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        lerp1(a[0], b[0], t),
        lerp1(a[1], b[1], t),
        lerp1(a[2], b[2], t),
        lerp1(a[3], b[3], t),
    ]
}

/// One texel with the shader's palette block applied: the colour the palette
/// map's numbers give under the chosen palette (plus optional car-paint blend
/// when `car_paint[3] > 0.0`), blended into the diffuse by the amount the
/// mask's red and green add up to. A texel whose mask is black, and every
/// texel when no palette map is in hand, comes back as it went in.
fn shifted(
    pixel: [u8; 3],
    mask: [f32; 4],
    along: f32,
    across: f32,
    recolour: &Recolour,
) -> [u8; 3] {
    let Some((amount, palette)) = weights_f32(mask) else {
        return pixel;
    };
    let Some(map) = recolour.palette_map else {
        return pixel;
    };
    let mut target = hue_pixel(
        sample_bilinear(map, along, across),
        &recolour.palettes[palette],
    );
    let [p1, p2] = &recolour.palettes;
    if p1.car_paint[3] > 0.0 || p2.car_paint[3] > 0.0 {
        let sum = mask[0] + mask[1];
        let t = mask[1] / (sum + 0.0001);
        let env_z = lerp1(p1.env_map_adjust[2], p2.env_map_adjust[2], t);
        let env_w = lerp1(p1.env_map_adjust[3], p2.env_map_adjust[3], t);
        let m_raw = (env_w * mask[2] + env_z).clamp(0.0, 1.0);
        let cp = lerp4(p1.car_paint, p2.car_paint, t);
        let cp_w = ((m_raw - 0.833) * 24.0).clamp(0.0, 1.0) * cp[3];
        if cp_w > 0.0 {
            target = lerp3(target, [cp[0], cp[1], cp[2]], cp_w);
        }
    }
    [
        blended(pixel[0], target[0], amount),
        blended(pixel[1], target[1], amount),
        blended(pixel[2], target[2], amount),
    ]
}

/// How much of a texel the recolour covers, and which palette's numbers
/// apply: the mask's red and green added and clamped, with red at or above
/// green choosing the first palette. `None` for a black mask, which the
/// shader skips whole.
fn weights_f32(mask: [f32; 4]) -> Option<(f32, usize)> {
    let red = mask[0];
    let green = mask[1];
    let amount = (red + green).clamp(0.0, 1.0);
    if amount <= 0.0 {
        return None;
    }
    Some((amount, if red >= green { 0 } else { 1 }))
}

/// One channel moved `amount` of the way from `pixel` to `target`, both in
/// 0..1, as the rounded eight-bit result.
fn blended(pixel: u8, target: f32, amount: f32) -> u8 {
    let from = f32::from(pixel) / 255.0;
    let mixed = from + (target - from) * amount;
    nearest_byte(mixed.clamp(0.0, 1.0) * 255.0)
}

/// Bilinearly samples `image` at normalised UV `(along, across)`, returning
/// all four channels in `0.0..=1.0`.
pub fn sample_bilinear(image: &Decoded, along: f32, across: f32) -> [f32; 4] {
    let (w, h) = (image.width as usize, image.height as usize);
    if w == 0 || h == 0 || image.rgba.len() < w * h * 4 {
        return [0.0; 4];
    }
    let fx = (along * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (across * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let texel = |x: usize, y: usize, c: usize| f32::from(image.rgba[(y * w + x) * 4 + c]) / 255.0;
    let mut out = [0.0f32; 4];
    for (c, slot) in out.iter_mut().enumerate() {
        let top = texel(x0, y0, c) * (1.0 - tx) + texel(x1, y0, c) * tx;
        let bottom = texel(x0, y1, c) * (1.0 - tx) + texel(x1, y1, c) * tx;
        *slot = top * (1.0 - ty) + bottom * ty;
    }
    out
}

/// [`sample_bilinear`] at every texel centre of a `width` x `height` picture,
/// with what a column or a row shares worked out once. It gives the same
/// numbers to the last bit.
pub(crate) struct Sampler<'a> {
    image: &'a Decoded,
    height: u32,
    /// What each byte is divided by.
    most: f32,
    /// Each picture column's two image columns, as byte offsets into a row,
    /// and how far it lies between them. Empty for an image without texels.
    columns: Vec<(usize, usize, f32)>,
    /// The image is the picture's size, so each sample is one texel. Only
    /// for powers of two, where a texel centre comes out exact.
    direct: bool,
}

/// One row of a [`Sampler`].
pub(crate) struct SampledRow<'a> {
    top: &'a [u8],
    bottom: &'a [u8],
    most: f32,
    down: f32,
    columns: &'a [(usize, usize, f32)],
    direct: bool,
}

impl<'a> Sampler<'a> {
    pub(crate) fn new(image: &'a Decoded, width: u32, height: u32) -> Self {
        let (w, h) = (image.width as usize, image.height as usize);
        let empty = w == 0 || h == 0 || image.rgba.len() < w * h * 4;
        let direct = !empty
            && (image.width, image.height) == (width, height)
            && width.is_power_of_two()
            && height.is_power_of_two();
        let columns = if empty {
            Vec::new()
        } else {
            (0..width)
                .map(|x| {
                    let (x0, x1, t) = between(x, width, w);
                    (x0 * 4, x1 * 4, t)
                })
                .collect()
        };
        Self {
            image,
            height,
            most: 255.0,
            columns,
            direct,
        }
    }

    /// The same sampler, which gives the bytes themselves from 0 to 255.
    pub(crate) fn in_bytes(self) -> Self {
        Self { most: 1.0, ..self }
    }

    pub(crate) fn row(&self, y: u32) -> SampledRow<'_> {
        let (top, bottom, down) = if self.columns.is_empty() {
            (&[][..], &[][..], 0.0)
        } else {
            let (y0, y1, down) = between(y, self.height, self.image.height as usize);
            let bytes = self.image.width as usize * 4;
            let row = |y: usize| &self.image.rgba[y * bytes..][..bytes];
            (row(y0), row(y1), down)
        };
        SampledRow {
            top,
            bottom,
            most: self.most,
            down,
            columns: &self.columns,
            direct: self.direct,
        }
    }
}

impl SampledRow<'_> {
    /// [`at`](Self::at) for the texels of the block that begins at column
    /// `first`, as one row of numbers for each channel. It gives zeros past the
    /// end of the row.
    #[inline(always)]
    pub(crate) fn block(&self, first: usize) -> [Numbers; 4] {
        if self.direct
            && let Some(texels) = self.top[first * 4..].as_chunks::<4>().0.first_chunk()
        {
            return numbers_of(texels, self.most);
        }
        self.block_between(first)
    }

    /// [`block`](Self::block) for an image of another size. Each sample is mixed
    /// from the four texels around it.
    #[inline(never)]
    fn block_between(&self, first: usize) -> [Numbers; 4] {
        if self.top.is_empty() {
            return [[0.0; BLOCK]; 4];
        }
        let columns = self.columns.get(first..).unwrap_or_default();
        let columns: [_; BLOCK] =
            std::array::from_fn(|x| columns.get(x).copied().unwrap_or_default());
        let corner = |row: &[u8], at: fn(&(usize, usize, f32)) -> usize| {
            let texels = std::array::from_fn(|x| {
                let at = at(&columns[x]);
                [row[at], row[at + 1], row[at + 2], row[at + 3]]
            });
            numbers_of(&texels, self.most)
        };
        let corners = [
            corner(self.top, |column| column.0),
            corner(self.top, |column| column.1),
            corner(self.bottom, |column| column.0),
            corner(self.bottom, |column| column.1),
        ];
        std::array::from_fn(|channel| {
            let [a, b, c, d] = corners.each_ref().map(|corner| &corner[channel]);
            std::array::from_fn(|x| {
                let (_, _, tx) = columns[x];
                let top = a[x] * (1.0 - tx) + b[x] * tx;
                let bottom = c[x] * (1.0 - tx) + d[x] * tx;
                top * (1.0 - self.down) + bottom * self.down
            })
        })
    }

    #[inline]
    fn at(&self, x: usize) -> [f32; 4] {
        let texel = |row: &[u8], at: usize| {
            let t = &row[at..at + 4];
            [t[0], t[1], t[2], t[3]].map(|c| f32::from(c) / self.most)
        };
        if self.direct {
            return texel(self.top, x * 4);
        }
        let Some(&(x0, x1, tx)) = self.columns.get(x) else {
            return [0.0; 4];
        };
        let (a, b) = (texel(self.top, x0), texel(self.top, x1));
        let (c, d) = (texel(self.bottom, x0), texel(self.bottom, x1));
        std::array::from_fn(|i| {
            let top = a[i] * (1.0 - tx) + b[i] * tx;
            let bottom = c[i] * (1.0 - tx) + d[i] * tx;
            top * (1.0 - self.down) + bottom * self.down
        })
    }
}

/// The two of `size` texels that the centre of step `at` of `steps` lies
/// between, and how far it is from the first to the second.
fn between(at: u32, steps: u32, size: usize) -> (usize, usize, f32) {
    let along = (at as f32 + 0.5) / steps as f32;
    let f = (along * size as f32 - 0.5).clamp(0.0, (size - 1) as f32);
    let first = f.floor() as usize;
    (first, (first + 1).min(size - 1), f - first as f32)
}

/// The colour one palette map texel gives under `palette`, in the 0..1
/// space the diffuse's bytes are in. `texel` is the map's red, green, blue
/// and alpha in 0..1. This is the `HuePixel` group of the HeroEngine shader
/// graphs: the map's hue, saturation and lightness, moved by the palette,
/// with the lightness darkened by the map's occlusion. Lightness is passed
/// unclamped into `hsl_to_rgb` to match the character pixel shaders.
pub fn hue_pixel(texel: [f32; 4], palette: &SurfacePalette) -> [f32; 3] {
    let (hue, saturation, brightness, contrast) = neutral(palette);
    let [occlusion, green, blue, alpha] = texel;
    let h = (green * HUE_SCALE + HUE_OFFSET + hue).rem_euclid(1.0);
    let s = ((blue * SATURATION_SCALE).abs().powf(saturation) * (1.0 - saturation)).clamp(0.0, 1.0);
    let l =
        brightness + (1.0 - brightness) * contrast * (alpha * LIGHTNESS_SCALE).abs().powf(contrast);
    let occlusion = (occlusion * ((brightness + 1.0) - brightness * occlusion)).clamp(0.0, 1.0);
    hsl_to_rgb(h, s, l * occlusion)
}

/// The colour one `SkinB` palette map texel gives under `palette`, matching
/// `SkinB#firstPass`: full-range hue `frac(g + hue - 0.5)`, linear saturation
/// `saturate(b - sat + 0.5)`, full-range unclamped lightness
/// `lerp(bri, 1, con * a^con)`, and direct occlusion multiply `rgb * r`.
pub fn hue_pixel_skin(texel: [f32; 4], palette: &SurfacePalette) -> [f32; 3] {
    skin_colour_at(texel, palette, skin_lightness(texel[3], palette))
}

/// The lightness [`hue_pixel_skin`] gives a palette map's alpha.
fn skin_lightness(alpha: f32, palette: &SurfacePalette) -> f32 {
    let (_, _, brightness, contrast) = neutral(palette);
    let a_pow = contrast * alpha.abs().powf(contrast);
    brightness + (1.0 - brightness) * a_pow
}

/// [`hue_pixel_skin`] with the texel's lightness already worked out.
fn skin_colour_at(texel: [f32; 4], palette: &SurfacePalette, lightness: f32) -> [f32; 3] {
    let (hue, saturation, _, _) = neutral(palette);
    let [occlusion, green, blue, _] = texel;
    let h = (green + hue - 0.5).rem_euclid(1.0);
    let s = (blue - saturation + 0.5).clamp(0.0, 1.0);
    let rgb = hsl_to_rgb(h, s, lightness);
    [rgb[0] * occlusion, rgb[1] * occlusion, rgb[2] * occlusion]
}

/// A palette's four numbers with the ones a material without numbers reads
/// as: hue zero, saturation one half, brightness zero and contrast one, which
/// is the set every shipped material carries. A shader that recolours on the
/// GPU must be given these numbers rather than the palette's own fields.
pub fn neutral(palette: &SurfacePalette) -> (f32, f32, f32, f32) {
    let absent = palette.hue == 0.0
        && palette.saturation == 0.0
        && palette.brightness == 0.0
        && palette.contrast == 0.0;
    if absent {
        (0.0, 0.5, 0.0, 1.0)
    } else {
        (
            palette.hue,
            palette.saturation,
            palette.brightness,
            palette.contrast,
        )
    }
}

/// The mean palette map texel under each palette: the texels whose mask
/// picks the first palette, then those that pick the second, each channel in
/// 0..1. `None` for a palette no texel uses. The map and the mask are read at
/// the same normalised coordinates, so they need not be the same size.
pub fn mean_texels(map: &Decoded, mask: &Decoded) -> [Option<[f32; 4]>; 2] {
    let mut sums = [[0.0f64; 4]; 2];
    let mut counts = [0usize; 2];
    let (width, height) = (map.width, map.height);
    let texels = (width as usize) * (height as usize);
    if width == 0 || height == 0 || map.rgba.len() < texels * 4 {
        return [None, None];
    }
    let mask = Sampler::new(mask, width, height);
    for y in 0..height {
        let mask = mask.row(y);
        for x in 0..width {
            let Some((_, palette)) = weights_f32(mask.at(x as usize)) else {
                continue;
            };
            let at = ((y * width + x) * 4) as usize;
            for (channel, sum) in sums[palette].iter_mut().enumerate() {
                *sum += f64::from(map.rgba[at + channel]) / 255.0;
            }
            counts[palette] += 1;
        }
    }
    [0, 1].map(|palette| {
        (counts[palette] > 0)
            .then(|| sums[palette].map(|sum| (sum / counts[palette] as f64) as f32))
    })
}

/// The palette numbers that paint a palette map texel `base` (its four
/// channels in 0..1) in `target`: the hue, saturation, brightness and
/// contrast a palette holds. This is how a dye that names only a colour
/// becomes the numbers the shader reads. The garment dyes in the install
/// carry their own numbers, and those are used instead whenever they are
/// read. The contrast is kept at one, and the brightness lifts the map's
/// lightness to the target's.
pub fn numbers_for(base: [f32; 4], target: [u8; 3]) -> (f32, f32, f32, f32) {
    let (target_h, target_s, target_l) = rgb_to_hsl(target.map(|c| f32::from(c) / 255.0));
    let [occlusion, green, blue, alpha] = base;
    let base_h = green * HUE_SCALE + HUE_OFFSET;
    // The shorter way round, so a red taken to a magenta-red goes backwards
    // rather than three quarters of the way forwards.
    let mut hue = (target_h - base_h).rem_euclid(1.0);
    if hue > 0.5 {
        hue -= 1.0;
    }
    // `s^k × (1 − k)` falls from 1 at k = 0 to 0 at k = 1, so the k that
    // gives the target's saturation is found by halving the interval.
    let base_s = (blue * SATURATION_SCALE).clamp(1e-4, 1.0);
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..32 {
        let middle = (low + high) / 2.0;
        if base_s.powf(middle) * (1.0 - middle) > target_s {
            low = middle;
        } else {
            high = middle;
        }
    }
    let saturation = (low + high) / 2.0;
    let base_l = alpha * LIGHTNESS_SCALE;
    let lifted = (target_l / occlusion.max(0.05)).clamp(0.0, 1.0);
    let brightness = if base_l < 0.999 {
        ((lifted - base_l) / (1.0 - base_l)).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    (hue, saturation, brightness, 1.0)
}

/// The `SkinB` palette numbers `(hue, saturation, brightness, contrast)` that
/// paint a skin palette map texel `base` in `target` under [`hue_pixel_skin`].
///
/// When `lifted < alpha` (dark skin tones), solves `contrast * alpha^contrast = lifted`
/// with `brightness = 0.0` rather than applying negative `brightness`, matching
/// authored dark skin palettes so darker crease pixels remain smoothly shaded
/// instead of clamping to black.
pub fn numbers_for_skin(base: [f32; 4], target: [u8; 3]) -> (f32, f32, f32, f32) {
    let (target_h, target_s, target_l) = rgb_to_hsl(target.map(|c| f32::from(c) / 255.0));
    let [occlusion, green, blue, alpha] = base;
    let base_h = (green - 0.5).rem_euclid(1.0);
    let mut hue = (target_h - base_h).rem_euclid(1.0);
    if hue > 0.5 {
        hue -= 1.0;
    }
    let saturation = (blue + 0.5 - target_s).clamp(-1.0, 1.5);
    let lifted = (target_l / occlusion.max(0.05)).clamp(0.0, 1.0);
    let (brightness, contrast) = if lifted < alpha && alpha > 1e-4 && alpha < 0.999 {
        // `f(c) = c * alpha^c` increases strictly from 0 at `c = 0` to at least
        // `alpha` at `upper = min(1.0, -1.0 / ln(alpha))`.
        let upper = (-1.0 / alpha.ln()).min(1.0);
        let (mut low, mut high) = (0.0f32, upper);
        for _ in 0..32 {
            let mid = 0.5 * (low + high);
            if mid * alpha.powf(mid) < lifted {
                low = mid;
            } else {
                high = mid;
            }
        }
        (0.0, 0.5 * (low + high))
    } else if alpha < 0.999 {
        (((lifted - alpha) / (1.0 - alpha)).clamp(-1.0, 1.0), 1.0)
    } else {
        (0.0, 1.0)
    };
    (hue, saturation, brightness, contrast)
}

/// `turns.rem_euclid(1.0)` for a hue from -1 to 2. Adding or taking away one turn
/// gives the same number, and the processor can do it for several texels at once.
#[inline(always)]
fn part_of_near_turn(turns: f32) -> f32 {
    if turns < 0.0 {
        turns + 1.0
    } else if turns >= 1.0 {
        turns - 1.0
    } else {
        turns
    }
}

/// The colour of a hue from 0 to 1. Every part of the formula is worked out and
/// then one is picked, so that the processor can do several texels at once.
#[inline(always)]
fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let q = if lightness < 0.5 {
        lightness * (1.0 + saturation)
    } else {
        lightness + saturation - lightness * saturation
    };
    let p = 2.0 * lightness - q;
    let channel = |t: f32| {
        let t = part_of_near_turn(t);
        let rising = p + (q - p) * 6.0 * t;
        let falling = p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        let low = if t < 1.0 / 6.0 { rising } else { q };
        let high = if t < 2.0 / 3.0 { falling } else { p };
        let colour = if t < 0.5 { low } else { high };
        if saturation <= 0.0 { lightness } else { colour }
    };
    [
        channel(hue + 1.0 / 3.0),
        channel(hue),
        channel(hue - 1.0 / 3.0),
    ]
}

fn rgb_to_hsl(rgb: [f32; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let lightness = (max + min) / 2.0;
    let chroma = max - min;
    if chroma <= f32::EPSILON {
        return (0.0, 0.0, lightness);
    }
    let saturation = chroma / (1.0 - (2.0 * lightness - 1.0).abs()).max(f32::EPSILON);
    let hue = if max == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    } / 6.0;
    (hue, saturation.clamp(0.0, 1.0), lightness)
}

/// What a recolouring does to a diffuse, measured instead of drawn: how many
/// texels each palette covers, what its mask stores, and the hue it gives the
/// covered texels. This is what `tor palette` prints, so the model the shader
/// gives can be checked against real art before anything is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    /// How many texels were measured.
    pub texels: usize,
    /// Texels each palette recolours: those whose mask covers it and whose
    /// red against green picks that palette.
    pub covered: [usize; 2],
    /// Each mask channel over the whole mask: smallest, mean and largest.
    pub mask: [Channel; 4],
    /// The mean hue of the covered texels before and after, in degrees.
    pub before_degrees: f32,
    pub after_degrees: f32,
    /// A few covered texels spread over the image, with their mask and their
    /// colour before and after.
    pub examples: Vec<Example>,
}

/// A mask channel's range over an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    pub min: u8,
    pub mean: u8,
    pub max: u8,
}

/// One texel a palette covers: where it is, what the mask holds there, and
/// its colour before and after the shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Example {
    pub at: (u32, u32),
    pub mask: [u8; 4],
    pub before: [u8; 3],
    pub after: [u8; 3],
}

/// `diffuse` measured through `recolour`, sampling the mask exactly as
/// [`recolour`] does and shifting through the same [`shifted`] texel, so the
/// measurement is the shift that is drawn. Hue is circular, so it is averaged
/// on the circle: two texels either side of red average to red, not to cyan.
/// `examples` caps how many texels are reported, spread over the covered
/// ones.
pub fn measure(diffuse: &Decoded, recolour: &Recolour, examples: usize) -> Measured {
    let mut measured = Measured {
        texels: 0,
        covered: [0; 2],
        mask: mask_channels(recolour.mask),
        before_degrees: 0.0,
        after_degrees: 0.0,
        examples: Vec::new(),
    };
    let (width, height) = (diffuse.width, diffuse.height);
    let texels = (width as usize) * (height as usize);
    measured.texels = texels;
    if width == 0 || height == 0 || diffuse.rgba.len() < texels * 4 {
        return measured;
    }
    // Sums of sin and cos of the hue, before then after.
    let mut sums = [0.0f64; 4];
    let mut covered = 0usize;
    for y in 0..height {
        let across = (y as f32 + 0.5) / height as f32;
        for x in 0..width {
            let along = (x as f32 + 0.5) / width as f32;
            let at = ((y * width + x) * 4) as usize;
            let mask = sample_bilinear(recolour.mask, along, across);
            let Some((_, palette)) = weights_f32(mask) else {
                continue;
            };
            measured.covered[palette] += 1;
            covered += 1;
            let before = [diffuse.rgba[at], diffuse.rgba[at + 1], diffuse.rgba[at + 2]];
            let after = shifted(before, mask, along, across, recolour);
            let angles = [turn_of(before), turn_of(after)];
            for (pair, angle) in sums.chunks_mut(2).zip(angles) {
                let (sin, cos) = (angle * std::f32::consts::TAU).sin_cos();
                pair[0] += f64::from(sin);
                pair[1] += f64::from(cos);
            }
        }
    }
    if covered > 0 {
        measured.before_degrees = mean_degrees(sums[0], sums[1]);
        measured.after_degrees = mean_degrees(sums[2], sums[3]);
    }
    if examples == 0 || covered == 0 {
        return measured;
    }
    // Which covered texel each example is, evenly spaced through them.
    let mut wanted: Vec<usize> = (0..examples)
        .map(|k| ((k + 1) * covered) / (examples + 1))
        .collect();
    wanted.dedup();
    let mut seen = 0usize;
    'spread: for y in 0..height {
        let across = (y as f32 + 0.5) / height as f32;
        for x in 0..width {
            let along = (x as f32 + 0.5) / width as f32;
            let mask_f = sample_bilinear(recolour.mask, along, across);
            if weights_f32(mask_f).is_none() {
                continue;
            }
            let at = ((y * width + x) * 4) as usize;
            let before = [diffuse.rgba[at], diffuse.rgba[at + 1], diffuse.rgba[at + 2]];
            if wanted.get(measured.examples.len()) == Some(&seen) {
                let mask_u8 = mask_f.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
                measured.examples.push(Example {
                    at: (x, y),
                    mask: mask_u8,
                    before,
                    after: shifted(before, mask_f, along, across, recolour),
                });
                if measured.examples.len() == wanted.len() {
                    break 'spread;
                }
            }
            seen += 1;
        }
    }
    measured
}

/// One mask channel's range over an image.
fn mask_channels(mask: &Decoded) -> [Channel; 4] {
    let texels = (mask.width as usize) * (mask.height as usize);
    let mut channels = [Channel {
        min: 255,
        mean: 0,
        max: 0,
    }; 4];
    if texels == 0 || mask.rgba.len() < texels * 4 {
        return [Channel {
            min: 0,
            mean: 0,
            max: 0,
        }; 4];
    }
    let mut sums = [0u64; 4];
    for texel in mask.rgba.as_chunks::<4>().0.iter().take(texels) {
        for (channel, value) in texel.iter().enumerate() {
            channels[channel].min = channels[channel].min.min(*value);
            channels[channel].max = channels[channel].max.max(*value);
            sums[channel] += u64::from(*value);
        }
    }
    for (channel, sum) in channels.iter_mut().zip(sums) {
        channel.mean = (sum as f64 / texels as f64).round() as u8;
    }
    channels
}

/// The hue of an 8-bit colour, in turns.
fn turn_of(rgb: [u8; 3]) -> f32 {
    to_hsv([
        f32::from(rgb[0]) / 255.0,
        f32::from(rgb[1]) / 255.0,
        f32::from(rgb[2]) / 255.0,
    ])
    .0
}

/// The mean of hues summed as sin and cos, in degrees, 0 to 360.
fn mean_degrees(sin: f64, cos: f64) -> f32 {
    if sin == 0.0 && cos == 0.0 {
        return 0.0;
    }
    (sin.atan2(cos).to_degrees().rem_euclid(360.0)) as f32
}

/// The hue of an 8-bit colour, in degrees, 0 to 360.
pub fn hue_degrees(rgb: [u8; 3]) -> f32 {
    turn_of(rgb) * 360.0
}

/// The colour a palette map holds `along` its width (0 to 1), at its middle
/// row. `tor palette` prints these so the map's contents can be checked by
/// eye; the recolour itself samples the map at the diffuse's own uv, as the
/// shader does.
pub fn along_palette_map(map: &Decoded, along: f32) -> [u8; 4] {
    sample(map, along, 0.5)
}

/// A texel of `image` at normalised coordinates, nearest neighbour, so a
/// mask smaller than the diffuse still covers it evenly.
fn sample(image: &Decoded, along: f32, across: f32) -> [u8; 4] {
    let mut out = [0u8; 4];
    if image.width == 0 || image.height == 0 {
        return out;
    }
    let x = ((along * image.width as f32) as u32).min(image.width - 1);
    let y = ((across * image.height as f32) as u32).min(image.height - 1);
    let at = ((y * image.width + x) * 4) as usize;
    if at + 3 < image.rgba.len() {
        out.copy_from_slice(&image.rgba[at..at + 4]);
    }
    out
}

fn to_hsv(rgb: [f32; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let value = max;
    let chroma = max - min;
    if chroma <= f32::EPSILON {
        return (0.0, 0.0, value);
    }
    let saturation = chroma / max;
    let hue = if max == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    } / 6.0;
    (hue, saturation, value)
}

/// A reason to look at a recolouring by hand: one of the model's guesses
/// showing through the numbers, named rather than smoothed over. `tor
/// palette --area` lists the materials that have any, so a whole area can be
/// judged at once instead of a file at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doubt {
    /// The mask covers no texel, so no palette ever applies.
    NothingCovered,
    /// The mask covers every texel, so the palettes are never blended out:
    /// either the material really recolours everything, or the channels read
    /// are the wrong ones.
    EverythingCovered,
    /// The palettes shift nothing and there is no palette map, so a
    /// recolourable material changes none of its colours.
    NoShift,
}

impl Doubt {
    /// The doubt in a few words, for a report line.
    pub fn text(self) -> &'static str {
        match self {
            Doubt::NothingCovered => "mask covers nothing",
            Doubt::EverythingCovered => "mask covers every texel",
            Doubt::NoShift => "palettes shift nothing",
        }
    }
}

/// What looks wrong about a recolouring, if anything: a mask that applies
/// nowhere or everywhere, or palettes that change nothing. `palette_map` says
/// whether one is in hand, which is what makes zero numbers a shift rather
/// than a coincidence.
pub fn doubts(
    measured: &Measured,
    palettes: &[SurfacePalette; 2],
    palette_map: bool,
) -> Vec<Doubt> {
    let mut doubts = Vec::new();
    let covered = measured.covered[0] + measured.covered[1];
    if measured.texels > 0 && covered == 0 {
        doubts.push(Doubt::NothingCovered);
    }
    if measured.texels > 0 && covered >= measured.texels {
        doubts.push(Doubt::EverythingCovered);
    }
    let shifts_nothing = palettes.iter().all(|palette| {
        palette.hue == 0.0
            && palette.saturation == 0.0
            && palette.brightness == 0.0
            && palette.contrast == 0.0
    });
    if shifts_nothing && !palette_map {
        doubts.push(Doubt::NoShift);
    }
    doubts
}

/// A picture of random bytes for the tests. About a quarter of them are zero, so
/// a mask of it also has texels that it leaves black.
#[cfg(test)]
pub(crate) fn noise(width: u32, height: u32, mut seed: u32) -> Decoded {
    let rgba = (0..width * height * 4).map(|_| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        if seed & 0x300 == 0 { 0 } else { seed as u8 }
    });
    Decoded::new(width, height, rgba.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The palette every shipped material carries.
    fn neutral_numbers() -> SurfacePalette {
        SurfacePalette::default()
    }

    fn hue(hue: f32) -> SurfacePalette {
        SurfacePalette {
            hue,
            ..neutral_numbers()
        }
    }

    /// The all-zero palette a material with no numbers reads as.
    fn absent() -> SurfacePalette {
        SurfacePalette {
            hue: 0.0,
            saturation: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            ..SurfacePalette::default()
        }
    }

    fn blank(width: u32, height: u32) -> Decoded {
        Decoded {
            width,
            height,
            rgba: vec![0; (width as usize) * (height as usize) * 4],
            mips: Vec::new(),
        }
    }

    fn pixel(r: u8, g: u8, b: u8) -> Decoded {
        Decoded {
            width: 1,
            height: 1,
            rgba: vec![r, g, b, 255],
            mips: Vec::new(),
        }
    }

    fn mask(r: u8, g: u8) -> Decoded {
        Decoded {
            width: 1,
            height: 1,
            rgba: vec![r, g, 0, 255],
            mips: Vec::new(),
        }
    }

    /// `diffuse` recoloured with `map` as its palette map.
    fn recolour_one(
        diffuse: &Decoded,
        palettes: [SurfacePalette; 2],
        map: &Decoded,
        mask_map: &Decoded,
    ) -> [u8; 4] {
        let out = recolour(
            diffuse,
            &Recolour {
                palettes,
                palette_map: Some(map),
                mask: mask_map,
            },
        );
        out.rgba[..4].try_into().unwrap()
    }

    #[test]
    fn a_texel_the_mask_leaves_black_keeps_its_colour() {
        let red = pixel(200, 30, 40);
        let white = pixel(255, 255, 255);
        assert_eq!(
            recolour_one(&red, [hue(0.5), absent()], &white, &mask(0, 0)),
            [200, 30, 40, 255]
        );
    }

    #[test]
    fn a_material_with_no_palette_map_leaves_the_texture_alone() {
        let red = pixel(200, 30, 40);
        let out = recolour(
            &red,
            &Recolour {
                palettes: [hue(0.5), absent()],
                palette_map: None,
                mask: &mask(255, 0),
            },
        );
        assert_eq!(out.rgba[..4], [200, 30, 40, 255]);
    }

    /// A palette map texel: occlusion, stored hue, stored saturation and
    /// stored lightness.
    fn texel(occlusion: u8, hue: u8, saturation: u8, lightness: u8) -> Decoded {
        Decoded {
            width: 1,
            height: 1,
            rgba: vec![occlusion, hue, saturation, lightness],
            mips: Vec::new(),
        }
    }

    /// The green that stores a hue of zero: `0.098 / 0.392` of full.
    const RED_HUE: u8 = 64;

    #[test]
    fn the_palette_map_holds_numbers_not_a_colour() {
        // No stored saturation gives a grey. Full stored lightness is 0.706
        // of white, whatever the diffuse held.
        let out = recolour_one(
            &pixel(0, 200, 0),
            [neutral_numbers(), absent()],
            &texel(255, RED_HUE, 0, 255),
            &mask(255, 0),
        );
        assert_eq!(out[0], out[1], "{out:?}");
        assert_eq!(out[1], out[2], "{out:?}");
        assert!((176..=184).contains(&out[0]), "{out:?}");
    }

    #[test]
    fn the_occlusion_darkens_the_lightness() {
        let lit = recolour_one(
            &pixel(0, 0, 0),
            [neutral_numbers(), absent()],
            &texel(255, RED_HUE, 0, 255),
            &mask(255, 0),
        );
        let shaded = recolour_one(
            &pixel(0, 0, 0),
            [neutral_numbers(), absent()],
            &texel(128, RED_HUE, 0, 255),
            &mask(255, 0),
        );
        assert!(
            (i32::from(lit[0]) / 2 - i32::from(shaded[0])).abs() <= 2,
            "{lit:?} {shaded:?}"
        );
    }

    #[test]
    fn a_palette_hue_moves_the_maps_colour() {
        let map = texel(255, RED_HUE, 255, 180);
        let red = recolour_one(
            &pixel(0, 0, 0),
            [neutral_numbers(), absent()],
            &map,
            &mask(255, 0),
        );
        assert!(red[0] > red[1] && red[0] > red[2], "{red:?}");
        let cyan = recolour_one(&pixel(0, 0, 0), [hue(0.5), absent()], &map, &mask(255, 0));
        assert!(cyan[1] > cyan[0] && cyan[2] > cyan[0], "{cyan:?}");
    }

    #[test]
    fn a_dyes_colour_becomes_the_numbers_a_palette_holds() {
        // The numbers found for a colour paint the same texel back in that
        // colour.
        let base = [1.0, 0.5, 0.6, 0.7];
        for target in [[200, 40, 40], [40, 160, 60], [30, 30, 120], [128, 128, 128]] {
            let (hue, saturation, brightness, contrast) = numbers_for(base, target);
            let palette = SurfacePalette {
                hue,
                saturation,
                brightness,
                contrast,
                ..neutral_numbers()
            };
            let got = hue_pixel(base, &palette).map(|c| (c * 255.0).round() as i32);
            for (got, want) in got.iter().zip(target) {
                assert!((got - i32::from(want)).abs() <= 6, "{target:?} -> {got:?}");
            }
        }
    }

    #[test]
    fn mean_texels_are_taken_under_each_palette() {
        let mut map = blank(2, 1);
        map.rgba
            .copy_from_slice(&[255, 10, 20, 30, 0, 100, 110, 120]);
        let mut mask_map = blank(2, 1);
        mask_map
            .rgba
            .copy_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255]);
        let [first, second] = mean_texels(&map, &mask_map);
        assert_eq!(first.unwrap()[0], 1.0);
        assert!((second.unwrap()[1] - 100.0 / 255.0).abs() < 1e-6);
        let [none, _] = mean_texels(&map, &blank(2, 1));
        assert!(none.is_none());
    }

    #[test]
    fn the_mask_adds_its_red_and_green_for_how_much_is_recoloured() {
        let white = pixel(255, 255, 255);
        // A map texel with no lightness paints black.
        let black = texel(255, RED_HUE, 0, 0);
        // Half of the way from white to black.
        let half = recolour_one(&white, [neutral_numbers(), absent()], &black, &mask(128, 0));
        assert!((120..=136).contains(&half[1]), "{half:?}");
        // Red and green together are the same weight, and each is clamped
        // with the other before the sum is taken.
        let both = recolour_one(
            &white,
            [neutral_numbers(), neutral_numbers()],
            &black,
            &mask(64, 64),
        );
        assert!(both[1] > 60 && both[1] < 136, "{both:?}");
    }

    #[test]
    fn red_over_green_chooses_the_first_palette_and_green_over_red_the_second() {
        // A half turn on the first palette and none on the second: a red
        // map texel comes out cyan only where the first palette is chosen.
        let white = pixel(255, 255, 255);
        let red = texel(255, RED_HUE, 255, 180);
        let first = recolour_one(&white, [hue(0.5), absent()], &red, &mask(255, 0));
        assert!(
            first[1] > first[0],
            "the first palette turned it: {first:?}"
        );
        let second = recolour_one(&white, [hue(0.5), absent()], &red, &mask(0, 255));
        assert!(
            second[0] > second[1],
            "the second palette left it red: {second:?}"
        );
        // A tie goes to the first palette, as the shader's comparison does.
        let tie = recolour_one(&white, [hue(0.5), absent()], &red, &mask(128, 128));
        assert!(tie[1] > tie[0], "a tie picks the first palette: {tie:?}");
    }

    #[test]
    fn the_palette_map_is_sampled_at_the_texels_own_uv() {
        // A map whose left half is unshaded and right half fully occluded,
        // over a black texture of the same width: the first texel comes out
        // light and the last dark.
        let map = Decoded {
            width: 4,
            height: 1,
            rgba: vec![
                255, RED_HUE, 0, 255, 255, RED_HUE, 0, 255, 0, RED_HUE, 0, 255, 0, RED_HUE, 0, 255,
            ],
            mips: Vec::new(),
        };
        let black = Decoded {
            width: 4,
            height: 1,
            rgba: [0, 0, 0, 255].repeat(4),
            mips: Vec::new(),
        };
        let mask_map = Decoded {
            width: 4,
            height: 1,
            rgba: [255, 0, 0, 255].repeat(4),
            mips: Vec::new(),
        };
        let out = recolour(
            &black,
            &Recolour {
                palettes: [neutral_numbers(), absent()],
                palette_map: Some(&map),
                mask: &mask_map,
            },
        );
        // The map is averaged with its neighbours, so the ends lean to their
        // own half without quite reaching it.
        assert!(out.rgba[0] > out.rgba[12], "{:?}", &out.rgba[..16]);
        assert!(out.rgba[0] > 100, "{:?}", &out.rgba[..16]);
    }

    #[test]
    fn saturation_and_contrast_bend_the_colour() {
        // A saturation of one multiplies the saturation by zero, which
        // leaves a grey.
        let grey = SurfacePalette {
            saturation: 1.0,
            ..neutral_numbers()
        };
        let out = recolour_one(
            &pixel(200, 60, 60),
            [grey, absent()],
            &texel(255, RED_HUE, 255, 180),
            &mask(255, 0),
        );
        assert!(
            out[0] == out[1] && out[1] == out[2],
            "no saturation: {out:?}"
        );

        // A contrast of zero multiplies the lightness by zero, which leaves
        // black when there is no brightness to lift it.
        let flat = SurfacePalette {
            contrast: 0.0,
            ..neutral_numbers()
        };
        let out = recolour_one(
            &pixel(255, 200, 10),
            [flat, absent()],
            &texel(255, RED_HUE, 255, 180),
            &mask(255, 0),
        );
        assert_eq!(out, [0, 0, 0, 255]);
    }

    #[test]
    fn a_material_with_no_palette_numbers_still_takes_the_maps_colour() {
        // All four numbers zero read as the neutral set, so the map's own
        // colour comes through rather than black.
        let map = texel(255, RED_HUE, 200, 180);
        let absent_out = recolour_one(
            &pixel(255, 255, 255),
            [absent(), absent()],
            &map,
            &mask(255, 0),
        );
        let neutral_out = recolour_one(
            &pixel(255, 255, 255),
            [neutral_numbers(), absent()],
            &map,
            &mask(255, 0),
        );
        assert_eq!(absent_out, neutral_out);
        assert_ne!(absent_out, [0, 0, 0, 255]);
    }

    #[test]
    fn measuring_names_how_much_each_palette_covers_and_the_hue_it_gives() {
        // Four texels: the left two covered by the first palette, the right
        // two by the second, all of them a dull blue-grey.
        let mut diffuse = blank(2, 2);
        for texel in diffuse.rgba.as_chunks_mut::<4>().0.iter_mut() {
            texel[..3].copy_from_slice(&[120, 120, 200]);
            texel[3] = 255;
        }
        let mut mask_map = blank(2, 2);
        mask_map.rgba.copy_from_slice(&[
            255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255,
        ]);
        let map = pixel(255, 0, 0);
        let recolour = Recolour {
            palettes: [neutral_numbers(), neutral_numbers()],
            palette_map: Some(&map),
            mask: &mask_map,
        };
        let measured = measure(&diffuse, &recolour, 2);
        assert_eq!(measured.covered, [2, 2]);
        assert_eq!(measured.mask[0].max, 255);
        assert_eq!(measured.mask[1].max, 255);
        assert_eq!(measured.mask[0].mean, 128);
        assert!(
            (measured.before_degrees - measured.after_degrees).abs() > 20.0,
            "{} -> {}",
            measured.before_degrees,
            measured.after_degrees
        );
        assert_eq!(measured.examples.len(), 2);
        let one = measured.examples[0];
        assert_ne!(one.before, one.after);
        assert_eq!(one.mask[0], 255);
        // The examples are the shifted texels themselves, mask and all.
        for example in &measured.examples {
            let at = ((example.at.1 * 2 + example.at.0) * 4) as usize;
            assert_eq!(&diffuse.rgba[at..at + 3], &example.before);
        }
    }

    #[test]
    fn measuring_a_texel_no_palette_covers_finds_no_shift() {
        let mut diffuse = blank(1, 1);
        diffuse.rgba.copy_from_slice(&[200, 100, 50, 255]);
        let recolour = Recolour {
            palettes: [absent(), absent()],
            palette_map: None,
            mask: &mask(0, 0),
        };
        let measured = measure(&diffuse, &recolour, 0);
        assert_eq!(measured.covered, [0, 0]);
        assert_eq!(measured.before_degrees, measured.after_degrees);
        assert!(measured.examples.is_empty());
    }

    #[test]
    fn a_palette_map_is_read_across_its_width() {
        let mut map = blank(4, 1);
        map.rgba.copy_from_slice(&[
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ]);
        assert_eq!(along_palette_map(&map, 0.0)[..3], [255, 0, 0]);
        assert_eq!(along_palette_map(&map, 0.99)[..3], [255, 255, 255]);
    }

    #[test]
    fn doubts_name_a_mask_that_applies_nowhere_or_everywhere() {
        let mut diffuse = blank(2, 1);
        diffuse
            .rgba
            .copy_from_slice(&[200, 120, 90, 255, 200, 120, 90, 255]);
        let mut empty = blank(2, 1);
        empty.rgba.copy_from_slice(&[0, 0, 0, 255, 0, 0, 0, 255]);
        let mut full = blank(2, 1);
        full.rgba.copy_from_slice(&[255, 0, 0, 255, 255, 0, 0, 255]);
        let map = pixel(255, 0, 0);
        let palettes = [hue(0.5), absent()];
        let measured = measure(
            &diffuse,
            &Recolour {
                palettes,
                palette_map: Some(&map),
                mask: &empty,
            },
            0,
        );
        let found = doubts(&measured, &palettes, true);
        assert!(found.contains(&Doubt::NothingCovered), "{found:?}");

        let measured = measure(
            &diffuse,
            &Recolour {
                palettes,
                palette_map: Some(&map),
                mask: &full,
            },
            0,
        );
        assert_eq!(
            doubts(&measured, &palettes, true),
            vec![Doubt::EverythingCovered]
        );
    }

    #[test]
    fn doubts_name_palettes_that_change_nothing_without_a_map() {
        let mut diffuse = blank(1, 1);
        diffuse.rgba.copy_from_slice(&[200, 120, 90, 255]);
        let recolour = Recolour {
            palettes: [absent(), absent()],
            palette_map: None,
            mask: &mask(255, 0),
        };
        let measured = measure(&diffuse, &recolour, 0);
        let found = doubts(&measured, &recolour.palettes, false);
        assert!(found.contains(&Doubt::NoShift), "{found:?}");
        // With a palette map the same zeros still take the map's colour.
        assert!(!doubts(&measured, &recolour.palettes, true).contains(&Doubt::NoShift));
    }

    #[test]
    fn recolour_gloss_tints_specular_and_metallic_specular() {
        let gloss = Decoded {
            width: 1,
            height: 1,
            rgba: vec![200, 200, 200, 128],
            mips: Vec::new(),
        };
        let pal = SurfacePalette {
            specular: [1.0, 0.5, 0.25],
            metallic_specular: [0.2, 0.4, 1.0],
            ..SurfacePalette::default()
        };
        // mask.b = 0.5 selects palette1Specular (s1=1, s2=0).
        let mid_mask = Decoded {
            width: 1,
            height: 1,
            rgba: vec![255, 0, 128, 255],
            mips: Vec::new(),
        };
        let out_mid = recolour_gloss(
            &gloss,
            &Recolour {
                palettes: [pal, absent()],
                palette_map: None,
                mask: &mid_mask,
            },
            false,
        );
        assert!(out_mid.rgba[0] > out_mid.rgba[1] && out_mid.rgba[1] > out_mid.rgba[2]);
        assert_eq!(out_mid.rgba[3], 128, "non-garment preserves gloss alpha");

        // mask.b = 1.0 selects palette1MetallicSpecular (s1=1, s2=1).
        let metal_mask = Decoded {
            width: 1,
            height: 1,
            rgba: vec![255, 0, 255, 255],
            mips: Vec::new(),
        };
        let out_metal = recolour_gloss(
            &gloss,
            &Recolour {
                palettes: [pal, absent()],
                palette_map: None,
                mask: &metal_mask,
            },
            false,
        );
        assert!(
            out_metal.rgba[2] > out_metal.rgba[0],
            "{:?}",
            out_metal.rgba
        );
        assert_eq!(out_metal.rgba[3], 128);
    }

    #[test]
    fn garment_gloss_applies_metallic_adjust_and_env_map_adjust() {
        let gloss = Decoded {
            width: 1,
            height: 1,
            rgba: vec![100, 100, 100, 100],
            mips: Vec::new(),
        };
        let pal = SurfacePalette {
            specular: [1.0, 1.0, 1.0],
            metallic_specular: [1.0, 1.0, 1.0],
            metallic_adjust: [0.1, 2.0, 0.2, 1.5],
            env_map_adjust: [0.0, 1.0, 0.5, 0.2], // m_raw = 0.5 at mask.b = 0 (band 2)
            ..SurfacePalette::default()
        };
        let mask_map = mask(255, 0);
        let out = recolour_gloss(
            &gloss,
            &Recolour {
                palettes: [pal, absent()],
                palette_map: None,
                mask: &mask_map,
            },
            true,
        );
        assert!(
            out.rgba[0] > 100,
            "band 2 metallic_adjust lifts gloss RGB: {:?}",
            out.rgba
        );
        assert!(
            out.rgba[3] > 100,
            "band 2 metallic_adjust lifts gloss alpha: {:?}",
            out.rgba
        );
        let m = garment_metallic([1.0, 0.0, 0.0, 1.0], &[pal, absent()]);
        assert!((m - 0.5).abs() < 1e-4, "garment metallic={m}");
    }

    #[test]
    fn garment_car_paint_blends_above_metallic_threshold() {
        let map = texel(255, RED_HUE, 0, 128);
        let pal = SurfacePalette {
            car_paint: [0.0, 1.0, 0.0, 1.0],
            env_map_adjust: [0.0, 1.0, 0.0, 1.0],
            ..SurfacePalette::default()
        };
        // Below 0.833 metallic -> no car paint (remains grey).
        let low_metal = Decoded {
            width: 1,
            height: 1,
            rgba: vec![255, 0, 128, 255],
            mips: Vec::new(),
        };
        let out_low = recolour_one(&pixel(0, 0, 0), [pal, absent()], &map, &low_metal);
        assert_eq!(
            out_low[0], out_low[1],
            "no car paint below threshold: {out_low:?}"
        );

        // Above 0.875 metallic -> full green car paint.
        let high_metal = Decoded {
            width: 1,
            height: 1,
            rgba: vec![255, 0, 255, 255],
            mips: Vec::new(),
        };
        let out_high = recolour_one(&pixel(0, 0, 0), [pal, absent()], &map, &high_metal);
        assert_eq!(out_high[0], 0);
        assert_eq!(out_high[1], 255);
        assert_eq!(out_high[2], 0);
    }

    #[test]
    fn hue_pixel_does_not_clamp_lightness_before_hsl_to_rgb() {
        // High brightness + high contrast pushes L > 1.0 before hsl_to_rgb
        // (0.6 + 0.4 * 3.0 * 0.70588^3 = 1.022), and negative brightness at
        // alpha = 0 pushes L < 0.0.
        let bright = SurfacePalette {
            hue: 0.0,
            saturation: 0.5,
            brightness: 0.6,
            contrast: 3.0,
            ..SurfacePalette::default()
        };
        let rgb = hue_pixel([1.0, RED_HUE as f32 / 255.0, 0.0, 1.0], &bright);
        assert!(rgb[0] > 1.0, "expected unclamped L > 1.0: {rgb:?}");

        let dark = SurfacePalette {
            hue: 0.0,
            saturation: 0.5,
            brightness: -0.5,
            contrast: 1.0,
            ..SurfacePalette::default()
        };
        let rgb_dark = hue_pixel([1.0, RED_HUE as f32 / 255.0, 0.0, 0.0], &dark);
        assert!(
            rgb_dark[0] < 0.0,
            "expected unclamped L < 0.0: {rgb_dark:?}"
        );
    }

    #[test]
    fn rows_painted_on_several_threads_are_each_painted_once() {
        let (width, height) = (300u32, 301u32);
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        paint_rows(&mut rgba, width, |y, row| {
            assert_eq!(row.len(), width as usize * 4);
            for texel in row.chunks_exact_mut(4) {
                texel[0] += 1;
                texel[1] = y as u8;
                texel[2] = (y >> 8) as u8;
            }
        });
        for (i, texel) in rgba.chunks_exact(4).enumerate() {
            let y = i as u32 / width;
            assert_eq!(texel, [1, y as u8, (y >> 8) as u8, 0]);
        }
    }

    #[test]
    fn recolour_clears_stale_source_mips() {
        let mut src = Decoded {
            width: 2,
            height: 2,
            rgba: vec![128; 2 * 2 * 4],
            mips: vec![vec![10, 20, 30, 255]],
        };
        let pmap = Decoded {
            width: 2,
            height: 2,
            rgba: [255, 138, 105, 135].repeat(4),
            mips: Vec::new(),
        };
        let m = Decoded {
            width: 2,
            height: 2,
            rgba: [255, 0, 0, 255].repeat(4),
            mips: Vec::new(),
        };
        let rec = Recolour {
            palettes: [SurfacePalette::default(), absent()],
            palette_map: Some(&pmap),
            mask: &m,
        };
        let out_diff = recolour(&src, &rec);
        assert!(out_diff.mips.is_empty(), "recolour must clear stale mips");
        let out_skin = recolour_skin(&src, &rec);
        assert!(
            out_skin.mips.is_empty(),
            "recolour_skin must clear stale mips"
        );
        let out_gloss = recolour_gloss(&src, &rec, false);
        assert!(
            out_gloss.mips.is_empty(),
            "recolour_gloss must clear stale mips"
        );
        src.mips.clear();
        assert!(src.mips.is_empty());
    }

    #[test]
    fn skin_paints_as_sampling_each_texel_does() {
        let first = SurfacePalette {
            hue: 0.03,
            saturation: 0.45,
            brightness: 0.05,
            contrast: 1.2,
            specular: [0.9, 0.5, 0.4],
            ..SurfacePalette::default()
        };
        let second = SurfacePalette {
            hue: -0.2,
            contrast: 0.7,
            ..SurfacePalette::default()
        };
        // More turns than a hue has, which a mod's material can ask for.
        let far = [hue(1.7), hue(-3.2)];
        // Same size, a map a mip below, both smaller, larger, odd sizes, and
        // one large enough to be painted on several threads.
        for (size, map_size, mask_size) in [
            ((64, 64), (64, 64), (64, 64)),
            ((64, 32), (32, 16), (64, 32)),
            ((64, 64), (32, 32), (16, 16)),
            ((16, 16), (64, 64), (32, 32)),
            ((61, 47), (61, 47), (30, 23)),
            ((300, 300), (150, 150), (300, 300)),
            ((8, 8), (0, 0), (8, 8)),
            ((8, 8), (8, 8), (0, 0)),
        ] {
            let diffuse = noise(size.0, size.1, 1);
            let map = noise(map_size.0, map_size.1, 2);
            let mask = half_black(noise(mask_size.0, mask_size.1, 3));
            let sampler = Sampler::new(&mask, size.0, size.1);
            for palettes in [[first, second], far] {
                let recolour = Recolour {
                    palettes,
                    palette_map: Some(&map),
                    mask: &mask,
                };
                let mut expected = diffuse.rgba.clone();
                for (i, texel) in expected.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let (x, y) = (i as u32 % size.0, i as u32 / size.0);
                    let along = (x as f32 + 0.5) / size.0 as f32;
                    let across = (y as f32 + 0.5) / size.1 as f32;
                    let weights = sample_bilinear(&mask, along, across);
                    let sampled = sampler.row(y).at(x as usize);
                    assert_eq!(sampled, weights, "mask at {x}, {y} of {size:?}");
                    if let Some((amount, palette)) = weights_f32(weights) {
                        let target = hue_pixel_skin(
                            sample_bilinear(&map, along, across),
                            &recolour.palettes[palette],
                        );
                        for c in 0..3 {
                            texel[c] = blended(texel[c], target[c], amount);
                        }
                    }
                }
                let painted = recolour_skin(&diffuse, &recolour);
                assert!(
                    painted.rgba == expected,
                    "{size:?} {map_size:?} {mask_size:?} {:?}",
                    palettes.map(|palette| palette.hue)
                );
            }
        }
    }

    /// `mask` with its upper half black, so that whole blocks keep their colour.
    fn half_black(mut mask: Decoded) -> Decoded {
        let half = mask.rgba.len() / 2;
        mask.rgba[..half].fill(0);
        mask
    }

    /// The formula of [`recolour_gloss`] for one texel and its mask, as the
    /// game's shader has it.
    fn gloss_texel(
        texel: [u8; 4],
        mask: [f32; 4],
        [p1, p2]: &[SurfacePalette; 2],
        garment_bands: bool,
    ) -> [u8; 4] {
        let amount = (mask[0] + mask[1]).clamp(0.0, 1.0);
        if amount <= 0.0 {
            return texel;
        }
        let t = mask[1] / (mask[0] + mask[1] + 0.0001);
        let spec = lerp3(p1.specular, p2.specular, t);
        let metal_spec = lerp3(p1.metallic_specular, p2.metallic_specular, t);
        let orig = texel.map(|byte| f32::from(byte) / 255.0);
        let tinted = |metallic: f32| {
            let s1 = (metallic * 2.0).clamp(0.0, 1.0);
            let s2 = ((metallic - 0.5) * 2.0).max(0.0);
            lerp3(lerp3([1.0; 3], spec, s1), metal_spec, s2).map(|tint| tint * orig[0])
        };
        let (rgb, alpha) = if garment_bands {
            let env = lerp4(p1.env_map_adjust, p2.env_map_adjust, t);
            let band = (env[3] * mask[2] + env[2]).clamp(0.0, 1.0);
            let b1 = (band * 3.0).clamp(0.0, 1.0);
            let b2 = ((band - 0.33333) * 3.0).clamp(0.0, 1.0);
            let b3 = ((band - 0.66666) * 3.0).clamp(0.0, 1.0);
            let adjust = lerp4(p1.metallic_adjust, p2.metallic_adjust, t);
            let adjust = lerp4([0.0, 1.0, 0.0, 1.0], adjust, b2);
            let rgb = tinted(b1).map(|tint| {
                let adjusted = (adjust[1] * tint + adjust[0]).clamp(0.0, 2.0);
                lerp1(lerp1(tint, adjusted, b2), 2.0, b3)
            });
            let alpha = (adjust[3] * orig[3] + adjust[2]).clamp(0.0, 1.0);
            (rgb, lerp1(orig[3], lerp1(alpha, 2.0, b3), amount))
        } else {
            (tinted(mask[2]), orig[3])
        };
        let [red, green, blue] = lerp3([orig[0], orig[1], orig[2]], rgb, amount);
        [red, green, blue, alpha].map(|number| (number.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    #[test]
    fn gloss_paints_as_the_formula_for_each_texel_says() {
        let first = SurfacePalette {
            specular: [0.9, 0.5, 0.4],
            metallic_specular: [0.2, 0.7, 1.3],
            metallic_adjust: [0.1, 1.4, -0.2, 0.8],
            env_map_adjust: [0.0, 0.0, 0.1, 0.9],
            ..SurfacePalette::default()
        };
        let second = SurfacePalette {
            specular: [0.1, 0.6, 1.2],
            metallic_specular: [1.0, 0.3, 0.0],
            metallic_adjust: [-0.1, 2.5, 0.3, 1.1],
            env_map_adjust: [0.0, 0.0, -0.1, 1.3],
            ..SurfacePalette::default()
        };
        let palettes = [first, second];
        for (size, mask_size) in [
            ((64, 64), (64, 64)),
            ((64, 32), (32, 16)),
            ((16, 16), (32, 32)),
            ((61, 47), (30, 23)),
            ((3, 5), (3, 5)),
            ((300, 300), (300, 300)),
            ((8, 8), (0, 0)),
        ] {
            let gloss = noise(size.0, size.1, 4);
            let mask = half_black(noise(mask_size.0, mask_size.1, 5));
            let recolour = Recolour {
                palettes,
                palette_map: None,
                mask: &mask,
            };
            for garment_bands in [false, true] {
                let painted = recolour_gloss(&gloss, &recolour, garment_bands);
                let texels = gloss.rgba.as_chunks::<4>().0.iter().enumerate();
                for ((i, texel), painted) in texels.zip(painted.rgba.as_chunks::<4>().0) {
                    let (x, y) = (i as u32 % size.0, i as u32 / size.0);
                    let along = (x as f32 + 0.5) / size.0 as f32;
                    let across = (y as f32 + 0.5) / size.1 as f32;
                    let mask = sample_bilinear(&mask, along, across);
                    assert_eq!(
                        *painted,
                        gloss_texel(*texel, mask, &palettes, garment_bands),
                        "texel {x}, {y} of {size:?}, {mask_size:?}, bands {garment_bands}"
                    );
                }
            }
        }
    }

    /// The colour of a hue as the formula is usually written, with one branch for
    /// each part of the circle.
    fn colour_of_hue(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
        if saturation <= 0.0 {
            return [lightness; 3];
        }
        let q = if lightness < 0.5 {
            lightness * (1.0 + saturation)
        } else {
            lightness + saturation - lightness * saturation
        };
        let p = 2.0 * lightness - q;
        [hue + 1.0 / 3.0, hue, hue - 1.0 / 3.0].map(|t| {
            let t = t.rem_euclid(1.0);
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        })
    }

    #[test]
    fn a_hue_gives_the_same_colour_without_branches() {
        for step in 0..=6000 {
            let hue = step as f32 / 6000.0;
            for saturation in [-0.1, 0.0, 0.2, 0.7, 1.0] {
                for lightness in [-0.3, 0.0, 0.2, 0.5, 0.8, 1.2] {
                    assert_eq!(
                        hsl_to_rgb(hue, saturation, lightness),
                        colour_of_hue(hue, saturation, lightness),
                        "{hue}, {saturation}, {lightness}"
                    );
                }
            }
        }
    }

    #[test]
    fn numbers_for_skin_dark_tone_preserves_crease_detail() {
        // Typical 7.6 modernization skin palette map mean and dark skin swatch.
        let base = [0.98, 0.54, 0.41, 0.53];
        let target = [60u8, 38, 28];
        let (h, s, b, c) = numbers_for_skin(base, target);
        assert_eq!(
            b, 0.0,
            "dark skin fallback should use contrast instead of negative brightness"
        );
        assert!(c > 0.0 && c < 1.0, "expected contrast in (0, 1), got {c}");
        let pal = SurfacePalette {
            hue: h,
            saturation: s,
            brightness: b,
            contrast: c,
            ..SurfacePalette::default()
        };
        let mean_rgb = hue_pixel_skin(base, &pal);
        for ch in 0..3 {
            let got = (mean_rgb[ch].clamp(0.0, 1.0) * 255.0).round() as i32;
            assert!(
                (got - target[ch] as i32).abs() <= 2,
                "channel {ch}: got {got}, expected {}",
                target[ch]
            );
        }
        // Crease texel with lower alpha and occlusion must remain strictly positive,
        // never crushed to black as negative brightness did.
        let crease = [0.75, 0.54, 0.41, 0.25];
        let crease_rgb = hue_pixel_skin(crease, &pal);
        assert!(
            crease_rgb[0] > 0.08 && crease_rgb[1] > 0.04 && crease_rgb[2] > 0.03,
            "dark skin crease crushed: {crease_rgb:?}"
        );
    }
}
