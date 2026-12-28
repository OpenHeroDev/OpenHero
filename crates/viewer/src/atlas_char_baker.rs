//! Asynchronous `AtlasBody` / `AtlasHead` texture atlas baking and fast
//! BC1/BC3 block compression for CPU-baked character textures.

use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task};

/// Pixel rectangle inside a baked character atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtlasRegionRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Normalized UV transform (`uv * scale + offset`) for one packed atlas slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtlasUvRect {
    pub offset: [f32; 2],
    pub scale: [f32; 2],
}

impl AtlasUvRect {
    /// Computes normalized UV offset and scale for `rect` inside an atlas of
    /// size `atlas_w x atlas_h`.
    pub fn from_pixels(rect: AtlasRegionRect, atlas_w: u32, atlas_h: u32) -> Self {
        let w = atlas_w.max(1) as f32;
        let h = atlas_h.max(1) as f32;
        Self {
            offset: [rect.x as f32 / w, rect.y as f32 / h],
            scale: [rect.width as f32 / w, rect.height as f32 / h],
        }
    }

    /// Maps a `[0, 1]` slot UV into the packed atlas UV space.
    #[inline]
    pub fn remap_uv(self, uv: [f32; 2]) -> [f32; 2] {
        [
            uv[0] * self.scale[0] + self.offset[0],
            uv[1] * self.scale[1] + self.offset[1],
        ]
    }
}

/// Source RGBA8 buffers for one modular character slot to pack into an atlas.
#[derive(Debug, Clone)]
pub struct AtlasSlotInput {
    pub width: u32,
    pub height: u32,
    pub diffuse_rgba: Vec<u8>,
    pub rotation_rgba: Option<Vec<u8>>,
    pub gloss_rgba: Option<Vec<u8>>,
    pub rect: AtlasRegionRect,
}

/// Completed character atlas textures ready for GPU upload (`RENDER_WORLD`).
pub struct BakedCharacterAtlas {
    pub width: u32,
    pub height: u32,
    pub diffuse: Image,
    pub rotation: Image,
    pub gloss: Image,
    pub uv_rects: Vec<AtlasUvRect>,
}

/// Spawns an asynchronous `AtlasBody` / `AtlasHead` texture bake job on
/// `AsyncComputeTaskPool`, compositing all modular slots, generating mipmaps,
/// and compressing to BC1/BC3.
pub fn spawn_atlas_bake_job(
    atlas_side: u32,
    slots: Vec<AtlasSlotInput>,
    srgb_diffuse: bool,
) -> Task<BakedCharacterAtlas> {
    AsyncComputeTaskPool::get().spawn(async move {
        bake_character_atlas_sync(atlas_side, &slots, srgb_diffuse)
    })
}

/// Synchronously composites and BC1/BC3-compresses a character atlas.
pub fn bake_character_atlas_sync(
    atlas_side: u32,
    slots: &[AtlasSlotInput],
    srgb_diffuse: bool,
) -> BakedCharacterAtlas {
    let side = atlas_side.max(4).div_ceil(4) * 4;
    let px_count = (side * side) as usize;
    let mut diff_buf = vec![0u8; px_count * 4];
    let mut rot_buf = vec![128u8; px_count * 4];
    let mut gloss_buf = vec![0u8; px_count * 4];
    let mut uv_rects = Vec::with_capacity(slots.len());

    // Default rotation alpha=128, green=128 (flat tangent normal), red=0 (opaque), blue=128.
    for px in rot_buf.chunks_exact_mut(4) {
        px[0] = 0;
        px[1] = 128;
        px[2] = 128;
        px[3] = 128;
    }

    for slot in slots {
        uv_rects.push(AtlasUvRect::from_pixels(slot.rect, side, side));
        blit_rgba_nearest(
            &slot.diffuse_rgba,
            slot.width,
            slot.height,
            &mut diff_buf,
            side,
            side,
            slot.rect,
        );
        if let Some(rot) = &slot.rotation_rgba {
            blit_rgba_nearest(
                rot,
                slot.width,
                slot.height,
                &mut rot_buf,
                side,
                side,
                slot.rect,
            );
        }
        if let Some(gloss) = &slot.gloss_rgba {
            blit_rgba_nearest(
                gloss,
                slot.width,
                slot.height,
                &mut gloss_buf,
                side,
                side,
                slot.rect,
            );
        }
    }

    let (diff_chain, diff_mips) = crate::mips::chain(side, side, &diff_buf, false);
    let (rot_chain, rot_mips) = crate::mips::chain(side, side, &rot_buf, false);
    let (gloss_chain, gloss_mips) = crate::mips::chain(side, side, &gloss_buf, false);

    let diffuse = compressed_char_image(side, side, diff_mips, &diff_chain, false, srgb_diffuse);
    // Keep packed rotation atlas (`1 - opacity`, `ny`, `region_tag`, `nx`)
    // uncompressed `Rgba8Unorm` so unrelated channels do not bleed in RGB565.
    let rotation = crate::mips::image(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rot_chain,
        TextureFormat::Rgba8Unorm,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
        rot_mips.max(1),
    );
    let gloss = compressed_char_image(side, side, gloss_mips, &gloss_chain, true, false);

    BakedCharacterAtlas {
        width: side,
        height: side,
        diffuse,
        rotation,
        gloss,
        uv_rects,
    }
}

fn blit_rgba_nearest(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    rect: AtlasRegionRect,
) {
    if src_w == 0 || src_h == 0 || rect.width == 0 || rect.height == 0 {
        return;
    }
    let max_x = rect.x.saturating_add(rect.width).min(dst_w);
    let max_y = rect.y.saturating_add(rect.height).min(dst_h);
    for dy in rect.y..max_y {
        let sy = ((dy - rect.y) * src_h / rect.height).min(src_h - 1);
        for dx in rect.x..max_x {
            let sx = ((dx - rect.x) * src_w / rect.width).min(src_w - 1);
            let si = ((sy * src_w + sx) * 4) as usize;
            let di = ((dy * dst_w + dx) * 4) as usize;
            if si + 4 <= src.len() && di + 4 <= dst.len() {
                dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
    }
}

/// Builds a GPU-compressed `BC1` or `BC3` character `Image` with
/// `RenderAssetUsages::RENDER_WORLD` from an RGBA8 mip chain.
pub fn compressed_char_image(
    width: u32,
    height: u32,
    mip_count: u32,
    rgba_mips: &[u8],
    has_alpha: bool,
    srgb: bool,
) -> Image {
    let (data, format) = if has_alpha {
        (
            encode_rgba_mips_to_bc3(width, height, mip_count, rgba_mips),
            if srgb {
                TextureFormat::Bc3RgbaUnormSrgb
            } else {
                TextureFormat::Bc3RgbaUnorm
            },
        )
    } else {
        (
            encode_rgba_mips_to_bc1(width, height, mip_count, rgba_mips),
            if srgb {
                TextureFormat::Bc1RgbaUnormSrgb
            } else {
                TextureFormat::Bc1RgbaUnorm
            },
        )
    };
    crate::mips::image(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        format,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
        mip_count.max(1),
    )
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

fn encode_rgb565_4color_block(rgba: &[[u8; 4]; 16]) -> ([u8; 4], u32) {
    let mut min_rgb = [255u8; 3];
    let mut max_rgb = [0u8; 3];
    for px in rgba {
        for c in 0..3 {
            min_rgb[c] = min_rgb[c].min(px[c]);
            max_rgb[c] = max_rgb[c].max(px[c]);
        }
    }
    let mut c0 = pack_rgb565(max_rgb[0], max_rgb[1], max_rgb[2]);
    let mut c1 = pack_rgb565(min_rgb[0], min_rgb[1], min_rgb[2]);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let p0 = unpack_rgb565(c0);
    let p1 = unpack_rgb565(c1);
    let palette = if c0 == c1 {
        [p0, p0, p0, p0]
    } else {
        [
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
        ]
    };

    let mut color_bits = 0u32;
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
        color_bits |= best_idx << (i * 2);
    }
    let c0_bytes = c0.to_le_bytes();
    let c1_bytes = c1.to_le_bytes();
    ([c0_bytes[0], c0_bytes[1], c1_bytes[0], c1_bytes[1]], color_bits)
}

/// Encodes one 4x4 RGBA8 block into an 8-byte opaque BC1 (DXT1) block.
pub fn encode_bc1_block(rgba: &[[u8; 4]; 16]) -> [u8; 8] {
    let (ep, bits) = encode_rgb565_4color_block(rgba);
    let b = bits.to_le_bytes();
    [ep[0], ep[1], ep[2], ep[3], b[0], b[1], b[2], b[3]]
}

/// Encodes one 4x4 RGBA8 block into a 16-byte BC3 (DXT5) block.
pub fn encode_bc3_block(rgba: &[[u8; 4]; 16]) -> [u8; 16] {
    let mut alphas = [0u8; 16];
    for (i, px) in rgba.iter().enumerate() {
        alphas[i] = px[3];
    }
    let alpha_block = crate::materials::encode_bc4_block(&alphas);
    let (ep, bits) = encode_rgb565_4color_block(rgba);
    let b = bits.to_le_bytes();
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&alpha_block);
    out[8..12].copy_from_slice(&ep);
    out[12..16].copy_from_slice(&b);
    out
}

/// Compresses an RGBA8 mip chain into contiguous BC1 blocks.
pub fn encode_rgba_mips_to_bc1(
    width: u32,
    height: u32,
    mip_count: u32,
    rgba_mips: &[u8],
) -> Vec<u8> {
    encode_rgba_mips_with(width, height, mip_count, rgba_mips, 8, |block, out| {
        out.extend_from_slice(&encode_bc1_block(block));
    })
}

/// Compresses an RGBA8 mip chain into contiguous BC3 blocks.
pub fn encode_rgba_mips_to_bc3(
    width: u32,
    height: u32,
    mip_count: u32,
    rgba_mips: &[u8],
) -> Vec<u8> {
    encode_rgba_mips_with(width, height, mip_count, rgba_mips, 16, |block, out| {
        out.extend_from_slice(&encode_bc3_block(block));
    })
}

fn encode_rgba_mips_with(
    width: u32,
    height: u32,
    mip_count: u32,
    rgba_mips: &[u8],
    block_bytes: usize,
    mut emit_block: impl FnMut(&[[u8; 4]; 16], &mut Vec<u8>),
) -> Vec<u8> {
    let mut total_blocks = 0usize;
    let mut mw = width.max(1);
    let mut mh = height.max(1);
    for _ in 0..mip_count.max(1) {
        total_blocks += (mw.div_ceil(4) * mh.div_ceil(4)) as usize;
        mw = (mw / 2).max(1);
        mh = (mh / 2).max(1);
    }
    let mut out = Vec::with_capacity(total_blocks * block_bytes);
    let mut src_offset = 0usize;
    mw = width.max(1);
    mh = height.max(1);
    for _ in 0..mip_count.max(1) {
        let level_bytes = (mw * mh * 4) as usize;
        let level = &rgba_mips[src_offset..src_offset + level_bytes];
        let bx_count = mw.div_ceil(4);
        let by_count = mh.div_ceil(4);
        for by in 0..by_count {
            for bx in 0..bx_count {
                let mut block = [[0u8; 4]; 16];
                for py in 0..4 {
                    let sy = (by * 4 + py).min(mh - 1);
                    for px in 0..4 {
                        let sx = (bx * 4 + px).min(mw - 1);
                        let i = ((sy * mw + sx) * 4) as usize;
                        block[(py * 4 + px) as usize] =
                            [level[i], level[i + 1], level[i + 2], level[i + 3]];
                    }
                }
                emit_block(&block, &mut out);
            }
        }
        src_offset += level_bytes;
        mw = (mw / 2).max(1);
        mh = (mh / 2).max(1);
    }
    out
}

/// Extracts mip 0 of a CPU-accessible Bevy [`Image`] as tightly packed RGBA8
/// pixels (`width * height * 4` bytes). Supports uncompressed RGBA8 as well as
/// BC1 and BC3 compressed textures.
pub fn image_mip0_to_rgba8(image: &Image) -> Option<(u32, u32, Vec<u8>)> {
    let data = image.data.as_deref()?;
    let w = image.texture_descriptor.size.width;
    let h = image.texture_descriptor.size.height;
    if w == 0 || h == 0 {
        return None;
    }
    match image.texture_descriptor.format {
        TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm => {
            let need = (w * h * 4) as usize;
            (data.len() >= need).then(|| (w, h, data[..need].to_vec()))
        }
        TextureFormat::Bc1RgbaUnormSrgb | TextureFormat::Bc1RgbaUnorm => {
            decode_bc1_mip0(data, w, h).map(|px| (w, h, px))
        }
        TextureFormat::Bc3RgbaUnormSrgb | TextureFormat::Bc3RgbaUnorm => {
            decode_bc3_mip0(data, w, h).map(|px| (w, h, px))
        }
        _ => None,
    }
}

fn rgb565_to_rgb8(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 0x1f) as u8;
    let g = ((c >> 5) & 0x3f) as u8;
    let b = (c & 0x1f) as u8;
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

fn decode_bc1_color_block(block: &[u8], has_alpha_mode: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let rgb0 = rgb565_to_rgb8(c0);
    let rgb1 = rgb565_to_rgb8(c1);
    let mut palette = [[0u8; 4]; 4];
    palette[0] = [rgb0[0], rgb0[1], rgb0[2], 255];
    palette[1] = [rgb1[0], rgb1[1], rgb1[2], 255];
    if c0 > c1 || !has_alpha_mode {
        for ch in 0..3 {
            palette[2][ch] = ((2 * rgb0[ch] as u16 + rgb1[ch] as u16 + 1) / 3) as u8;
            palette[3][ch] = ((rgb0[ch] as u16 + 2 * rgb1[ch] as u16 + 1) / 3) as u8;
        }
        palette[2][3] = 255;
        palette[3][3] = 255;
    } else {
        for ch in 0..3 {
            palette[2][ch] = ((rgb0[ch] as u16 + rgb1[ch] as u16) / 2) as u8;
        }
        palette[2][3] = 255;
        palette[3] = [0, 0, 0, 0];
    }
    let indices = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    let mut out = [[0u8; 4]; 16];
    for (i, px) in out.iter_mut().enumerate() {
        *px = palette[((indices >> (i * 2)) & 0x3) as usize];
    }
    out
}

fn decode_bc1_mip0(data: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let bx_count = w.div_ceil(4) as usize;
    let by_count = h.div_ceil(4) as usize;
    if data.len() < bx_count * by_count * 8 {
        return None;
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    for by in 0..by_count {
        for bx in 0..bx_count {
            let off = (by * bx_count + bx) * 8;
            let pixels = decode_bc1_color_block(&data[off..off + 8], true);
            for py in 0..4usize {
                let y = by * 4 + py;
                if y >= h as usize {
                    continue;
                }
                for px in 0..4usize {
                    let x = bx * 4 + px;
                    if x >= w as usize {
                        continue;
                    }
                    let dst = (y * w as usize + x) * 4;
                    out[dst..dst + 4].copy_from_slice(&pixels[py * 4 + px]);
                }
            }
        }
    }
    Some(out)
}

fn decode_bc3_mip0(data: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let bx_count = w.div_ceil(4) as usize;
    let by_count = h.div_ceil(4) as usize;
    if data.len() < bx_count * by_count * 16 {
        return None;
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    for by in 0..by_count {
        for bx in 0..bx_count {
            let off = (by * bx_count + bx) * 16;
            let block = &data[off..off + 16];
            let a0 = block[0] as u16;
            let a1 = block[1] as u16;
            let mut alphas = [0u8; 8];
            alphas[0] = a0 as u8;
            alphas[1] = a1 as u8;
            if a0 > a1 {
                for i in 1..7u16 {
                    alphas[(i + 1) as usize] = (((7 - i) * a0 + i * a1 + 3) / 7) as u8;
                }
            } else {
                for i in 1..5u16 {
                    alphas[(i + 1) as usize] = (((5 - i) * a0 + i * a1 + 2) / 5) as u8;
                }
                alphas[6] = 0;
                alphas[7] = 255;
            }
            let a_bits = u64::from_le_bytes([
                block[2], block[3], block[4], block[5], block[6], block[7], 0, 0,
            ]);
            let mut pixels = decode_bc1_color_block(&block[8..16], false);
            for (i, px) in pixels.iter_mut().enumerate() {
                px[3] = alphas[((a_bits >> (i * 3)) & 0x7) as usize];
            }
            for py in 0..4usize {
                let y = by * 4 + py;
                if y >= h as usize {
                    continue;
                }
                for px in 0..4usize {
                    let x = bx * 4 + px;
                    if x >= w as usize {
                        continue;
                    }
                    let dst = (y * w as usize + x) * 4;
                    out[dst..dst + 4].copy_from_slice(&pixels[py * 4 + px]);
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;

    #[test]
    fn bc1_and_bc3_compress_character_mips_to_render_world() {
        let (side, mips) = (8u32, 2u32);
        let mut rgba = vec![0u8; (8 * 8 + 4 * 4) * 4];
        for px in rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[200, 120, 60, 180]);
        }
        let bc1 = compressed_char_image(side, side, mips, &rgba, false, true);
        assert_eq!(bc1.texture_descriptor.format, TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(bc1.asset_usage, RenderAssetUsages::RENDER_WORLD);
        // 8x8 = 4 blocks (32 B) + 4x4 = 1 block (8 B) = 40 B.
        assert_eq!(bc1.data.as_ref().unwrap().len(), 40);

        let bc3 = compressed_char_image(side, side, mips, &rgba, true, false);
        assert_eq!(bc3.texture_descriptor.format, TextureFormat::Bc3RgbaUnorm);
        assert_eq!(bc3.asset_usage, RenderAssetUsages::RENDER_WORLD);
        // 8x8 = 4 blocks (64 B) + 4x4 = 1 block (16 B) = 80 B.
        assert_eq!(bc3.data.as_ref().unwrap().len(), 80);
    }

    #[test]
    fn async_atlas_bake_packs_slots_and_produces_compressed_images() {
        let _pool = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let slots = vec![
            AtlasSlotInput {
                width: 4,
                height: 4,
                diffuse_rgba: vec![220u8; 4 * 4 * 4],
                rotation_rgba: None,
                gloss_rgba: None,
                rect: AtlasRegionRect {
                    x: 0,
                    y: 0,
                    width: 4,
                    height: 4,
                },
            },
            AtlasSlotInput {
                width: 4,
                height: 4,
                diffuse_rgba: vec![80u8; 4 * 4 * 4],
                rotation_rgba: Some(vec![128u8; 4 * 4 * 4]),
                gloss_rgba: Some(vec![64u8; 4 * 4 * 4]),
                rect: AtlasRegionRect {
                    x: 4,
                    y: 0,
                    width: 4,
                    height: 4,
                },
            },
        ];
        let task = spawn_atlas_bake_job(8, slots, true);
        let baked = bevy::tasks::block_on(task);
        assert_eq!(baked.width, 8);
        assert_eq!(baked.uv_rects.len(), 2);
        assert_eq!(
            baked.uv_rects[1].remap_uv([0.5, 0.5]),
            [0.75, 0.25]
        );
        assert_eq!(
            baked.diffuse.texture_descriptor.format,
            TextureFormat::Bc1RgbaUnormSrgb
        );
        assert_eq!(
            baked.rotation.texture_descriptor.format,
            TextureFormat::Rgba8Unorm
        );
        assert_eq!(
            baked.gloss.texture_descriptor.format,
            TextureFormat::Bc3RgbaUnorm
        );

        let (dw, dh, drgba) = image_mip0_to_rgba8(&baked.diffuse).expect("bc1 decode");
        assert_eq!((dw, dh), (8, 8));
        assert_eq!(drgba.len(), 8 * 8 * 4);
        assert!(drgba[0] > 200);

        let (gw, gh, grgba) = image_mip0_to_rgba8(&baked.gloss).expect("bc3 decode");
        assert_eq!((gw, gh), (8, 8));
        assert_eq!(grgba.len(), 8 * 8 * 4);
    }
}
