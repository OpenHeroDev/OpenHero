//! CPU decoder for BC7 (BPTC) 4x4 compressed texture blocks.
//!
//! Implements all 8 BC7 modes (modes 0 through 7) per the DirectX / Khronos
//! BC7 block compression specification.

struct BitReader<'a> {
    data: &'a [u8; 16],
    bit: usize,
}

impl<'a> BitReader<'a> {
    #[inline]
    fn new(data: &'a [u8; 16]) -> Self {
        Self { data, bit: 0 }
    }

    #[inline]
    fn read(&mut self, count: usize) -> u32 {
        let mut val = 0u32;
        for i in 0..count {
            let byte = self.data[self.bit >> 3];
            let bit = (byte >> (self.bit & 7)) & 1;
            val |= u32::from(bit) << i;
            self.bit += 1;
        }
        val
    }
}

struct ModeInfo {
    subsets: usize,
    partition_bits: usize,
    rotation_bits: usize,
    index_sel_bits: usize,
    color_bits: usize,
    alpha_bits: usize,
    endpoint_pbits: bool,
    shared_pbits: bool,
    index_bits: usize,
    alpha_index_bits: usize,
}

const MODES: [ModeInfo; 8] = [
    // Mode 0: 3 subsets, 4-bit partition, 4-bit RGB, endpoint P-bits, 3-bit indices
    ModeInfo {
        subsets: 3,
        partition_bits: 4,
        rotation_bits: 0,
        index_sel_bits: 0,
        color_bits: 4,
        alpha_bits: 0,
        endpoint_pbits: true,
        shared_pbits: false,
        index_bits: 3,
        alpha_index_bits: 0,
    },
    // Mode 1: 2 subsets, 6-bit partition, 6-bit RGB, shared P-bits, 3-bit indices
    ModeInfo {
        subsets: 2,
        partition_bits: 6,
        rotation_bits: 0,
        index_sel_bits: 0,
        color_bits: 6,
        alpha_bits: 0,
        endpoint_pbits: false,
        shared_pbits: true,
        index_bits: 3,
        alpha_index_bits: 0,
    },
    // Mode 2: 3 subsets, 6-bit partition, 5-bit RGB, no P-bits, 2-bit indices
    ModeInfo {
        subsets: 3,
        partition_bits: 6,
        rotation_bits: 0,
        index_sel_bits: 0,
        color_bits: 5,
        alpha_bits: 0,
        endpoint_pbits: false,
        shared_pbits: false,
        index_bits: 2,
        alpha_index_bits: 0,
    },
    // Mode 3: 2 subsets, 6-bit partition, 7-bit RGB, endpoint P-bits, 2-bit indices
    ModeInfo {
        subsets: 2,
        partition_bits: 6,
        rotation_bits: 0,
        index_sel_bits: 0,
        color_bits: 7,
        alpha_bits: 0,
        endpoint_pbits: true,
        shared_pbits: false,
        index_bits: 2,
        alpha_index_bits: 0,
    },
    // Mode 4: 1 subset, 2-bit rot, 1-bit isb, 5-bit RGB, 6-bit A, 2-bit & 3-bit indices
    ModeInfo {
        subsets: 1,
        partition_bits: 0,
        rotation_bits: 2,
        index_sel_bits: 1,
        color_bits: 5,
        alpha_bits: 6,
        endpoint_pbits: false,
        shared_pbits: false,
        index_bits: 2,
        alpha_index_bits: 3,
    },
    // Mode 5: 1 subset, 2-bit rot, 7-bit RGB, 8-bit A, 2-bit & 2-bit indices
    ModeInfo {
        subsets: 1,
        partition_bits: 0,
        rotation_bits: 2,
        index_sel_bits: 0,
        color_bits: 7,
        alpha_bits: 8,
        endpoint_pbits: false,
        shared_pbits: false,
        index_bits: 2,
        alpha_index_bits: 2,
    },
    // Mode 6: 1 subset, 7-bit RGBA, endpoint P-bits, 4-bit indices
    ModeInfo {
        subsets: 1,
        partition_bits: 0,
        rotation_bits: 0,
        index_sel_bits: 0,
        color_bits: 7,
        alpha_bits: 7,
        endpoint_pbits: true,
        shared_pbits: false,
        index_bits: 4,
        alpha_index_bits: 0,
    },
    // Mode 7: 2 subsets, 6-bit partition, 5-bit RGBA, endpoint P-bits, 2-bit indices
    ModeInfo {
        subsets: 2,
        partition_bits: 6,
        rotation_bits: 0,
        index_sel_bits: 0,
        color_bits: 5,
        alpha_bits: 5,
        endpoint_pbits: true,
        shared_pbits: false,
        index_bits: 2,
        alpha_index_bits: 0,
    },
];

const WEIGHTS_2: [u32; 4] = [0, 21, 43, 64];
const WEIGHTS_3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const WEIGHTS_4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// Anchor index for subset 1 in 2-subset partitions (partitions 0..63).
const ANCHOR_2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
    2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// Anchor index for subset 1 in 3-subset partitions (partitions 0..63).
const ANCHOR_3_A: [u8; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5,
    15, 15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5,
    10, 8, 13, 15, 12, 3, 3,
];

/// Anchor index for subset 2 in 3-subset partitions (partitions 0..63).
const ANCHOR_3_B: [u8; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6,
    10, 15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];

/// 2-subset partition table (64 partitions x 16 texels, each 0 or 1).
#[rustfmt::skip]
const PARTITIONS_2: [[u8; 16]; 64] = [
    [0,0,1,1,0,0,1,1,0,0,1,1,0,0,1,1], [0,0,0,1,0,0,0,1,0,0,0,1,0,0,0,1],
    [0,1,1,1,0,1,1,1,0,1,1,1,0,1,1,1], [0,0,0,1,0,0,1,1,0,0,1,1,0,1,1,1],
    [0,0,0,0,0,0,0,1,0,0,0,1,0,0,1,1], [0,0,1,1,0,1,1,1,0,1,1,1,1,1,1,1],
    [0,0,0,1,0,0,1,1,0,1,1,1,1,1,1,1], [0,0,0,0,0,0,0,1,0,0,1,1,0,1,1,1],
    [0,0,0,0,0,0,0,0,0,0,0,1,0,0,1,1], [0,0,1,1,0,1,1,1,1,1,1,1,1,1,1,1],
    [0,0,0,0,0,0,0,1,0,1,1,1,1,1,1,1], [0,0,0,0,0,0,0,0,0,0,0,1,0,1,1,1],
    [0,0,0,1,0,1,1,1,1,1,1,1,1,1,1,1], [0,0,0,0,0,0,0,0,1,1,1,1,1,1,1,1],
    [0,0,0,0,1,1,1,1,1,1,1,1,1,1,1,1], [0,0,0,0,0,0,0,0,0,0,0,0,1,1,1,1],
    [0,0,0,0,1,0,0,0,1,1,1,0,1,1,1,1], [0,1,1,1,0,0,0,1,0,0,0,0,0,0,0,0],
    [0,0,0,0,0,0,0,0,1,0,0,0,1,1,1,0], [0,1,1,1,0,0,1,1,0,0,0,1,0,0,0,0],
    [0,0,1,1,0,0,0,1,0,0,0,0,0,0,0,0], [0,0,0,0,1,0,0,0,1,1,0,0,1,1,1,0],
    [0,0,0,0,0,0,0,0,1,0,0,0,1,1,0,0], [0,1,1,1,0,0,1,1,0,0,1,1,0,0,0,1],
    [0,0,1,1,0,0,0,1,0,0,0,1,0,0,0,0], [0,0,0,0,1,0,0,0,1,0,0,0,1,1,0,0],
    [0,1,1,0,0,1,1,0,0,1,1,0,0,1,1,0], [0,0,1,1,0,1,1,0,0,1,1,0,1,1,0,0],
    [0,0,0,1,0,1,1,1,1,1,1,0,1,0,0,0], [0,0,0,0,1,1,1,1,1,1,1,1,0,0,0,0],
    [0,1,1,1,0,0,0,1,1,0,0,0,1,1,1,0], [0,0,1,1,1,0,0,1,1,0,0,1,1,1,0,0],
    [0,1,0,1,0,1,0,1,0,1,0,1,0,1,0,1], [0,0,0,0,1,1,1,1,0,0,0,0,1,1,1,1],
    [0,1,0,1,1,0,1,0,0,1,0,1,1,0,1,0], [0,0,1,1,0,0,1,1,1,1,0,0,1,1,0,0],
    [0,0,1,1,1,1,0,0,0,0,1,1,1,1,0,0], [0,1,0,1,0,1,0,1,1,0,1,0,1,0,1,0],
    [0,1,1,0,1,0,0,1,0,1,1,0,1,0,0,1], [0,1,0,1,1,0,1,0,1,0,1,0,0,1,0,1],
    [0,1,1,1,0,0,1,1,1,1,0,0,1,1,1,0], [0,0,0,1,0,0,1,1,1,1,0,0,1,0,0,0],
    [0,0,1,1,0,0,1,0,0,1,0,0,1,1,0,0], [0,0,1,1,1,0,1,1,1,1,0,1,1,1,0,0],
    [0,1,1,0,1,0,0,1,1,0,0,1,0,1,1,0], [0,0,1,1,1,1,0,0,1,1,0,0,0,0,1,1],
    [0,1,1,0,0,1,1,0,1,0,0,1,1,0,0,1], [0,0,0,0,0,1,1,0,0,1,1,0,0,0,0,0],
    [0,1,0,0,1,1,1,0,0,1,0,0,0,0,0,0], [0,0,1,0,0,1,1,1,0,0,1,0,0,0,0,0],
    [0,0,0,0,0,0,1,0,0,1,1,1,0,0,1,0], [0,0,0,0,0,1,0,0,1,1,1,0,0,1,0,0],
    [0,1,1,0,1,1,0,0,1,0,0,1,0,0,1,1], [0,0,1,1,0,1,1,0,1,1,0,0,1,0,0,1],
    [0,1,1,0,0,0,1,1,1,0,0,1,1,1,0,0], [0,0,1,1,1,0,0,1,1,1,0,0,0,1,1,0],
    [0,1,1,0,1,1,0,0,1,1,0,0,1,0,0,1], [0,1,1,0,0,0,1,1,0,0,1,1,1,0,0,1],
    [0,1,1,1,1,1,1,0,1,0,0,0,0,0,0,1], [0,0,0,1,1,0,0,0,1,1,1,0,0,1,1,1],
    [0,0,0,0,1,1,1,1,0,0,1,1,0,0,1,1], [0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,0],
    [0,0,1,0,0,0,1,0,1,1,1,0,1,1,1,0], [0,1,0,0,0,1,0,0,0,1,1,1,0,1,1,1],
];

/// 3-subset partition table (64 partitions x 16 texels, each 0, 1, or 2).
#[rustfmt::skip]
const PARTITIONS_3: [[u8; 16]; 64] = [
    [0,0,1,1,0,0,1,1,0,2,2,1,2,2,2,2], [0,0,0,1,0,0,1,1,2,2,1,1,2,2,2,1],
    [0,0,0,0,2,0,0,1,2,2,1,1,2,2,1,1], [0,2,2,2,0,0,2,2,0,0,1,1,0,1,1,1],
    [0,0,0,0,0,0,0,0,1,1,2,2,1,1,2,2], [0,0,1,1,0,0,1,1,0,0,2,2,0,0,2,2],
    [0,0,2,2,0,0,2,2,1,1,1,1,1,1,1,1], [0,0,1,1,0,0,1,1,2,2,1,1,2,2,1,1],
    [0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2], [0,0,0,0,1,1,1,1,1,1,1,1,2,2,2,2],
    [0,0,0,0,1,1,1,1,2,2,2,2,2,2,2,2], [0,0,1,2,0,0,1,2,0,0,1,2,0,0,1,2],
    [0,1,1,2,0,1,1,2,0,1,1,2,0,1,1,2], [0,1,2,2,0,1,2,2,0,1,2,2,0,1,2,2],
    [0,0,1,1,0,1,1,2,1,1,2,2,1,2,2,2], [0,0,1,1,2,0,0,1,2,2,0,0,2,2,2,0],
    [0,0,0,1,0,0,1,1,0,1,1,2,1,1,2,2], [0,1,1,1,0,0,1,1,2,0,0,1,2,2,0,0],
    [0,0,0,0,1,1,2,2,1,1,2,2,1,1,2,2], [0,0,2,2,0,0,2,2,0,0,2,2,1,1,1,1],
    [0,1,1,1,0,1,1,1,0,2,2,2,0,2,2,2], [0,0,0,1,0,0,0,1,2,2,2,1,2,2,2,1],
    [0,0,0,0,0,0,1,1,0,1,2,2,0,1,2,2], [0,0,0,0,1,1,0,0,2,2,1,0,2,2,1,0],
    [0,1,2,2,0,1,2,2,0,0,1,1,0,0,0,0], [0,0,1,2,0,0,1,2,1,1,2,2,2,2,2,2],
    [0,1,1,0,1,2,2,1,1,2,2,1,0,1,1,0], [0,0,0,0,0,1,1,0,1,2,2,1,1,2,2,1],
    [0,0,2,2,1,1,0,2,1,1,0,2,0,0,2,2], [0,1,1,0,0,1,1,0,2,0,0,2,2,2,2,2],
    [0,0,1,1,0,1,2,2,0,1,2,2,0,0,1,1], [0,0,0,0,2,0,0,0,2,2,1,1,2,2,2,1],
    [0,0,0,0,0,0,0,2,1,1,2,2,1,2,2,2], [0,2,2,2,0,0,2,2,0,0,1,2,0,0,1,1],
    [0,0,1,1,0,0,1,2,0,0,2,2,0,2,2,2], [0,1,2,0,0,1,2,0,0,1,2,0,0,1,2,0],
    [0,0,0,0,1,1,1,1,2,2,2,2,0,0,0,0], [0,1,2,0,1,2,0,1,2,0,1,2,0,1,2,0],
    [0,1,2,0,2,0,1,2,1,2,0,1,0,1,2,0], [0,0,1,1,2,2,0,0,1,1,2,2,0,0,1,1],
    [0,0,1,1,1,1,2,2,2,2,0,0,0,0,1,1], [0,1,0,1,0,1,0,1,2,2,2,2,2,2,2,2],
    [0,0,0,0,0,0,0,0,2,1,2,1,2,1,2,1], [0,0,2,2,1,1,2,2,0,0,2,2,1,1,2,2],
    [0,0,2,2,0,0,1,1,0,0,2,2,0,0,1,1], [0,2,2,0,1,2,2,1,0,2,2,0,1,2,2,1],
    [0,1,0,1,2,2,2,2,2,2,2,2,0,1,0,1], [0,0,0,0,2,1,2,1,2,1,2,1,2,1,2,1],
    [0,1,0,1,0,1,0,1,0,1,0,1,2,2,2,2], [0,2,2,2,0,1,1,1,0,2,2,2,0,1,1,1],
    [0,0,0,2,1,1,1,2,0,0,0,2,1,1,1,2], [0,0,0,0,2,1,1,2,2,1,1,2,2,1,1,2],
    [0,2,2,2,0,1,1,1,0,1,1,1,0,2,2,2], [0,0,0,2,1,1,1,2,1,1,1,2,0,0,0,2],
    [0,1,1,0,0,1,1,0,0,1,1,0,2,2,2,2], [0,0,0,0,0,0,0,0,2,1,1,2,2,1,1,2],
    [0,1,1,0,0,1,1,0,2,2,2,2,2,2,2,2], [0,0,2,2,0,0,1,1,0,0,1,1,0,0,2,2],
    [0,0,2,2,1,1,2,2,1,1,2,2,0,0,2,2], [0,0,0,0,0,0,0,0,0,0,0,0,2,1,1,2],
    [0,0,0,2,0,0,0,1,0,0,0,2,0,0,0,1], [0,2,2,2,1,2,2,2,0,2,2,2,1,2,2,2],
    [0,1,0,1,2,2,2,2,2,2,2,2,2,2,2,2], [0,1,1,1,2,0,1,1,2,2,0,1,2,2,2,0],
];

#[inline]
fn unquantize(val: u32, bits: usize) -> u8 {
    let shifted = val << (8 - bits);
    (shifted | (shifted >> bits)) as u8
}

#[inline]
fn interpolate(e0: u8, e1: u8, weight: u32) -> u8 {
    (((64 - weight) * u32::from(e0) + weight * u32::from(e1) + 32) >> 6) as u8
}

#[inline]
fn weight_for(bits: usize, index: usize) -> u32 {
    match bits {
        2 => WEIGHTS_2[index & 3],
        3 => WEIGHTS_3[index & 7],
        4 => WEIGHTS_4[index & 15],
        _ => 0,
    }
}

/// Decodes one 16-byte BC7 block into 16 RGBA8 pixels (64 bytes).
pub(crate) fn decode_block(block: &[u8; 16], out: &mut [u8; 64]) {
    if block[0] == 0 {
        out.fill(0);
        return;
    }
    let mode_idx = block[0].trailing_zeros() as usize;
    let info = &MODES[mode_idx];
    let mut reader = BitReader::new(block);
    reader.read(mode_idx + 1);

    let partition = if info.partition_bits > 0 {
        reader.read(info.partition_bits) as usize
    } else {
        0
    };
    let rotation = if info.rotation_bits > 0 {
        reader.read(info.rotation_bits) as usize
    } else {
        0
    };
    let index_sel = if info.index_sel_bits > 0 {
        reader.read(info.index_sel_bits) != 0
    } else {
        false
    };

    let ep_count = info.subsets * 2;
    let mut r = [0u32; 6];
    let mut g = [0u32; 6];
    let mut b = [0u32; 6];
    let mut a = [255u32; 6];

    for item in r.iter_mut().take(ep_count) {
        *item = reader.read(info.color_bits);
    }
    for item in g.iter_mut().take(ep_count) {
        *item = reader.read(info.color_bits);
    }
    for item in b.iter_mut().take(ep_count) {
        *item = reader.read(info.color_bits);
    }
    if info.alpha_bits > 0 {
        for item in a.iter_mut().take(ep_count) {
            *item = reader.read(info.alpha_bits);
        }
    }

    let color_prec = info.color_bits + usize::from(info.endpoint_pbits || info.shared_pbits);
    let alpha_prec = if info.alpha_bits > 0 {
        info.alpha_bits + usize::from(info.endpoint_pbits || info.shared_pbits)
    } else {
        8
    };

    if info.endpoint_pbits {
        for i in 0..ep_count {
            let p = reader.read(1);
            r[i] = (r[i] << 1) | p;
            g[i] = (g[i] << 1) | p;
            b[i] = (b[i] << 1) | p;
            if info.alpha_bits > 0 {
                a[i] = (a[i] << 1) | p;
            }
        }
    } else if info.shared_pbits {
        for s in 0..info.subsets {
            let p = reader.read(1);
            for k in 0..2 {
                let i = s * 2 + k;
                r[i] = (r[i] << 1) | p;
                g[i] = (g[i] << 1) | p;
                b[i] = (b[i] << 1) | p;
            }
        }
    }

    let mut ep = [[255u8; 4]; 6];
    for i in 0..ep_count {
        ep[i][0] = unquantize(r[i], color_prec);
        ep[i][1] = unquantize(g[i], color_prec);
        ep[i][2] = unquantize(b[i], color_prec);
        ep[i][3] = if info.alpha_bits > 0 {
            unquantize(a[i], alpha_prec)
        } else {
            255
        };
    }

    let anchor1 = match info.subsets {
        2 => usize::from(ANCHOR_2[partition]),
        3 => usize::from(ANCHOR_3_A[partition]),
        _ => usize::MAX,
    };
    let anchor2 = match info.subsets {
        3 => usize::from(ANCHOR_3_B[partition]),
        _ => usize::MAX,
    };

    let mut primary = [0usize; 16];
    for (i, slot) in primary.iter_mut().enumerate() {
        let is_anchor = i == 0 || i == anchor1 || i == anchor2;
        let bits = info.index_bits - usize::from(is_anchor);
        *slot = reader.read(bits) as usize;
    }

    let mut secondary = [0usize; 16];
    if info.alpha_index_bits > 0 {
        for (i, slot) in secondary.iter_mut().enumerate() {
            let bits = info.alpha_index_bits - usize::from(i == 0);
            *slot = reader.read(bits) as usize;
        }
    }

    for i in 0..16 {
        let subset = match info.subsets {
            1 => 0,
            2 => usize::from(PARTITIONS_2[partition][i]),
            3 => usize::from(PARTITIONS_3[partition][i]),
            _ => 0,
        };
        let e0 = ep[subset * 2];
        let e1 = ep[subset * 2 + 1];

        let (cw, aw) = if info.alpha_index_bits == 0 {
            let w = weight_for(info.index_bits, primary[i]);
            (w, w)
        } else if index_sel {
            (
                weight_for(info.alpha_index_bits, secondary[i]),
                weight_for(info.index_bits, primary[i]),
            )
        } else {
            (
                weight_for(info.index_bits, primary[i]),
                weight_for(info.alpha_index_bits, secondary[i]),
            )
        };

        let mut px = [
            interpolate(e0[0], e1[0], cw),
            interpolate(e0[1], e1[1], cw),
            interpolate(e0[2], e1[2], cw),
            interpolate(e0[3], e1[3], aw),
        ];

        match rotation {
            1 => px.swap(0, 3),
            2 => px.swap(1, 3),
            3 => px.swap(2, 3),
            _ => {}
        }

        out[i * 4..i * 4 + 4].copy_from_slice(&px);
    }
}
