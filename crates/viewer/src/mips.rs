//! Mip chains built on the CPU for decoded textures. The decoder keeps a
//! file's top level only, and a texture drawn smaller than itself without
//! mips samples a scatter of texels: distant ground crawls, and cut-out
//! leaves and grass sparkle.
//!
//! A cut-out texture (leaves, grass, fences) loses coverage as it is
//! averaged down: thin blades blend toward clear and fall under the alpha
//! cut, so trees thin out with distance. Such a texture's lower levels have
//! their alpha scaled so the share of texels at or above the cut stays the
//! top level's (the usual coverage-preserving mip fix).

use fmt_swtor::dds::nearest_byte;

/// The alpha cut a cut-out's coverage is kept at, out of 1.
const CUT: f32 = 0.5;

/// The most a lower level's alpha is scaled up to keep coverage.
const MAX_BOOST: f32 = 2.0;

/// Levels for a `width` x `height` image, down to 1 x 1.
pub fn level_count(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

/// Whether an RGBA8 image looks like a cut-out: at least 5% of its texels
/// below the cut and 5% at or above it.
pub fn is_cutout(rgba: &[u8]) -> bool {
    let n = rgba.len() / 4;
    if n == 0 {
        return false;
    }
    let solid = rgba
        .iter()
        .skip(3)
        .step_by(4)
        .filter(|&&a| f32::from(a) >= CUT * 255.0)
        .count();
    let share = solid as f32 / n as f32;
    (0.05..=0.95).contains(&share)
}

/// The share of texels whose alpha, scaled, reaches the cut.
fn coverage(rgba: &[u8], scale: f32) -> f32 {
    coverage_of(&histogram(rgba), scale)
}

/// How many texels hold each alpha value.
fn histogram(rgba: &[u8]) -> [u32; 256] {
    let mut h = [0u32; 256];
    for px in rgba.as_chunks::<4>().0 {
        h[usize::from(px[3])] += 1;
    }
    h
}

/// [`coverage`] from a level's alpha histogram: 256 steps, not a pass
/// over the level, so the search below costs nothing next to the filter.
fn coverage_of(h: &[u32; 256], scale: f32) -> f32 {
    let total: u32 = h.iter().sum();
    if total == 0 {
        return 0.0;
    }
    let hits: u32 = h
        .iter()
        .enumerate()
        .filter(|&(a, _)| (a as f32 * scale).min(255.0) >= CUT * 255.0)
        .map(|(_, n)| *n)
        .sum();
    hits as f32 / total as f32
}

/// One level down: each texel the rounded mean of the 2 x 2 above it (an
/// odd last row or column is reused). A tight loop over row pairs: the
/// chain is built for every texture an area loads.
fn half(level: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut next = vec![0u8; nw * nh * 4];
    let row = w * 4;
    for y in 0..nh {
        let r0 = &level[(2 * y).min(h - 1) * row..][..row];
        let r1 = &level[(2 * y + 1).min(h - 1) * row..][..row];
        let out = &mut next[y * nw * 4..][..nw * 4];
        if w >= 2 && w.is_multiple_of(2) {
            // Zipped fixed-size chunks: no index checks, so it vectorises.
            for ((o, a), b) in out
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(r0.as_chunks::<8>().0.iter())
                .zip(r1.as_chunks::<8>().0.iter())
            {
                for c in 0..4 {
                    let sum = u16::from(a[c])
                        + u16::from(a[c + 4])
                        + u16::from(b[c])
                        + u16::from(b[c + 4]);
                    o[c] = ((sum + 2) / 4) as u8;
                }
            }
        } else {
            for (x, o) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x0, x1) = ((2 * x).min(w - 1) * 4, (2 * x + 1).min(w - 1) * 4);
                for c in 0..4 {
                    let sum = u16::from(r0[x0 + c])
                        + u16::from(r0[x1 + c])
                        + u16::from(r1[x0 + c])
                        + u16::from(r1[x1 + c]);
                    o[c] = ((sum + 2) / 4) as u8;
                }
            }
        }
    }
    next
}

/// One normal-map level down: unpacks each 2 x 2 block from `[0, 255]` to
/// tangent-space `[-1, 1]` vectors, averages the four vectors, renormalizes
/// to unit length, and repacks to `[0, 255]` with alpha 255.
fn half_normal(level: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut next = vec![0u8; nw * nh * 4];
    let row = w * 4;
    for y in 0..nh {
        let r0 = &level[(2 * y).min(h - 1) * row..][..row];
        let r1 = &level[(2 * y + 1).min(h - 1) * row..][..row];
        let out = &mut next[y * nw * 4..][..nw * 4];
        // The mean of four texels, in the order left to right and top to bottom.
        let mean = |four: [[u8; 4]; 4]| {
            let sum = |channel: u32| {
                four.iter().fold(0.0f32, |sum, texel| {
                    let byte = (u32::from_le_bytes(*texel) >> (8 * channel)) & 255;
                    sum + (byte as i32 as f32 / 127.5 - 1.0)
                })
            };
            let (sx, sy, sz) = (sum(0), sum(1), sum(2));
            let len = (sx * sx + sy * sy + sz * sz).sqrt();
            let byte = |sum: f32, flat: f32| {
                let unit = if len > 1e-6 { sum / len } else { flat };
                u32::from(nearest_byte((unit * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0))
            };
            (byte(sx, 0.0) | byte(sy, 0.0) << 8 | byte(sz, 1.0) << 16 | 255 << 24).to_le_bytes()
        };
        let (r0, r1) = (r0.as_chunks::<4>().0, r1.as_chunks::<4>().0);
        let out = out.as_chunks_mut::<4>().0;
        if w >= 2 && w.is_multiple_of(2) {
            let pairs = r0.as_chunks::<2>().0.iter().zip(r1.as_chunks::<2>().0);
            for (o, (a, b)) in out.iter_mut().zip(pairs) {
                *o = mean([a[0], a[1], b[0], b[1]]);
            }
        } else {
            for (x, o) in out.iter_mut().enumerate() {
                let (x0, x1) = ((2 * x).min(w - 1), (2 * x + 1).min(w - 1));
                *o = mean([r0[x0], r0[x1], r1[x0], r1[x1]]);
            }
        }
    }
    next
}

/// The full mip chain of a tangent-space RGB normal map, renormalizing each
/// averaged 2 x 2 normal vector back to unit length at every mip level.
pub fn chain_normal(width: u32, height: u32, rgba: &[u8]) -> (Vec<u8>, u32) {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *OFF.get_or_init(|| std::env::var("OPENHERO_NO_MIPS").is_ok_and(|v| v == "1")) {
        return (rgba.to_vec(), 1);
    }
    let levels = level_count(width, height);
    let (mut w, mut h) = (width.max(1) as usize, height.max(1) as usize);
    let mut out = Vec::with_capacity(rgba.len() * 4 / 3 + 64);
    out.extend_from_slice(rgba);
    let mut level = rgba.to_vec();
    for _ in 1..levels {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let next = half_normal(&level, w, h, nw, nh);
        out.extend_from_slice(&next);
        level = next;
        w = nw;
        h = nh;
    }
    (out, levels)
}

/// The full mip chain of an RGBA8 image (box filter), every level one
/// after another from the top, and the level count. `keep_coverage` scales
/// each lower level's alpha so its coverage at the cut matches the top's.
pub fn chain(width: u32, height: u32, rgba: &[u8], keep_coverage: bool) -> (Vec<u8>, u32) {
    // `OPENHERO_NO_MIPS=1`: the top level only, as before mips were built,
    // to measure what building them costs a load.
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *OFF.get_or_init(|| std::env::var("OPENHERO_NO_MIPS").is_ok_and(|v| v == "1")) {
        return (rgba.to_vec(), 1);
    }
    let levels = level_count(width, height);
    let (mut w, mut h) = (width.max(1) as usize, height.max(1) as usize);
    let target = if keep_coverage {
        coverage(rgba, 1.0)
    } else {
        0.0
    };
    let mut out = Vec::with_capacity(rgba.len() * 4 / 3 + 64);
    out.extend_from_slice(rgba);
    let mut level = rgba.to_vec();
    for _ in 1..levels {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let next = half(&level, w, h, nw, nh);
        let mut next = next;
        if keep_coverage && target > 0.0 {
            // Find the alpha scale that gives the top level's coverage.
            let hist = histogram(&next);
            // At most double a level's alpha: blurred far levels of thin
            // needles and blades need far more to reach the top's coverage,
            // and scaling that far filled the gaps between them, so a pine's
            // fronds drew as solid dark blobs on grazing cards.
            let (mut lo, mut hi) = (0.5f32, MAX_BOOST);
            for _ in 0..10 {
                let mid = (lo + hi) * 0.5;
                if coverage_of(&hist, mid) < target {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let scale = hi;
            let lut: [u8; 256] =
                std::array::from_fn(|a| (a as f32 * scale).round().min(255.0) as u8);
            for px in next.as_chunks_mut::<4>().0 {
                px[3] = lut[usize::from(px[3])];
            }
        }
        out.extend_from_slice(&next);
        level = next;
        w = nw;
        h = nh;
    }
    (out, levels)
}

/// An image whose `data` holds every mip level, largest first. `Image::new`
/// refuses that in debug builds: it checks the length against one level.
pub fn image(
    size: bevy::render::render_resource::Extent3d,
    dimension: bevy::render::render_resource::TextureDimension,
    data: Vec<u8>,
    format: bevy::render::render_resource::TextureFormat,
    usages: bevy::asset::RenderAssetUsages,
    levels: u32,
) -> bevy::prelude::Image {
    let mut image = bevy::prelude::Image::new_uninit(size, dimension, format, usages);
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = levels;
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_ends_at_one_texel() {
        let rgba = vec![200u8; 8 * 4 * 4];
        let (data, levels) = chain(8, 4, &rgba, false);
        assert_eq!(levels, 4);
        // 8x4 + 4x2 + 2x1 + 1x1 texels.
        assert_eq!(data.len(), (32 + 8 + 2 + 1) * 4);
        assert!(data.iter().all(|&v| v == 200));
    }

    #[test]
    fn a_cutout_keeps_its_coverage() {
        // One-texel opaque stripes every eight texels. Averaged plainly, two
        // levels down they are a quarter opaque and fall wholly under the
        // cut: the blades vanish. Kept, they still cover some of the level.
        let (w, h) = (16u32, 16u32);
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                rgba[((y * w + x) * 4 + 3) as usize] = if x % 8 == 0 { 255 } else { 0 };
            }
        }
        assert!(is_cutout(&rgba));
        let level2 = |data: &[u8]| {
            let at = ((16 * 16 + 8 * 8) * 4) as usize;
            data[at..at + 4 * 4 * 4].to_vec()
        };
        let (plain, _) = chain(w, h, &rgba, false);
        assert_eq!(coverage(&level2(&plain), 1.0), 0.0);
        let (kept, _) = chain(w, h, &rgba, true);
        assert!(coverage(&level2(&kept), 1.0) > 0.0);
    }

    /// Random normal maps, and maps of bytes around the middle, where four
    /// texels often cancel each other out.
    #[test]
    fn a_smaller_normal_is_the_mean_of_four_at_unit_length() {
        let mut seed = 9u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for (w, h) in [
            (64, 64),
            (16, 2),
            (2, 16),
            (7, 5),
            (5, 8),
            (1, 6),
            (6, 1),
            (1, 1),
        ] {
            for middle in [false, true] {
                let level: Vec<u8> = (0..w * h * 4)
                    .map(|_| {
                        if middle {
                            127 + (random() >> 9 & 1) as u8
                        } else {
                            random() as u8
                        }
                    })
                    .collect();
                let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
                let made = half_normal(&level, w, h, nw, nh);
                assert_eq!(made.len(), nw * nh * 4);
                for (i, texel) in made.as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = (i % nw, i / nw);
                    let mut sum = [0.0f32; 3];
                    for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .map(|(dx, dy)| ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1)))
                    {
                        for (sum, byte) in sum.iter_mut().zip(&level[(y * w + x) * 4..]) {
                            *sum += f32::from(*byte) / 127.5 - 1.0;
                        }
                    }
                    let [sx, sy, sz] = sum;
                    let length = (sx * sx + sy * sy + sz * sz).sqrt();
                    let unit = if length > 1e-6 {
                        sum.map(|sum| sum / length)
                    } else {
                        [0.0, 0.0, 1.0]
                    };
                    let [r, g, b] =
                        unit.map(|unit| ((unit * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
                    assert_eq!(*texel, [r, g, b, 255], "texel {x}, {y} under {w} x {h}");
                }
            }
        }
    }

    #[test]
    fn normal_chain_renormalizes_opposing_tangents_to_unit_length() {
        // Two opposing +X normals and two opposing -X normals with slight +Z.
        // Plain box averaging yields (0, 0, +0.2) -> z ~ 153 (unnormalized);
        // renormalized mip generation yields (0, 0, +1.0) -> (128, 128, 255).
        let pos_x = [252u8, 128, 153, 255];
        let neg_x = [3u8, 128, 153, 255];
        let rgba = [pos_x, neg_x, pos_x, neg_x].concat();
        let (data, levels) = chain_normal(2, 2, &rgba);
        assert_eq!(levels, 2);
        let mip1 = &data[16..20];
        let nx = f32::from(mip1[0]) / 127.5 - 1.0;
        let ny = f32::from(mip1[1]) / 127.5 - 1.0;
        let nz = f32::from(mip1[2]) / 127.5 - 1.0;
        let len = (nx * nx + ny * ny + nz * nz).sqrt();
        assert!(
            (len - 1.0).abs() < 0.02,
            "mip1 normal not unit length: {mip1:?} len={len}"
        );
        assert_eq!(
            mip1[2], 255,
            "averaged opposing X normals should point along +Z: {mip1:?}"
        );
        assert_eq!(mip1[3], 255);
    }
}
