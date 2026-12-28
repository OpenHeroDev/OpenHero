//! Fast BC1/BC3 block compression for CPU-decoded character textures.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc1_and_bc3_compress_character_mips() {
        let (side, mips) = (8u32, 2u32);
        let mut rgba = vec![0u8; (8 * 8 + 4 * 4) * 4];
        for px in rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[200, 120, 60, 180]);
        }
        let bc1 = encode_rgba_mips_to_bc1(side, side, mips, &rgba);
        // 8x8 = 4 blocks (32 B) + 4x4 = 1 block (8 B) = 40 B.
        assert_eq!(bc1.len(), 40);

        let bc3 = encode_rgba_mips_to_bc3(side, side, mips, &rgba);
        // 8x8 = 4 blocks (64 B) + 4x4 = 1 block (16 B) = 80 B.
        assert_eq!(bc3.len(), 80);
    }
}
