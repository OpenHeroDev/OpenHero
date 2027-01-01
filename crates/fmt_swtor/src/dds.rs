//! DDS textures: the formats SWTOR's character and world art use, decoded to
//! RGBA pixels with authored mip chains preserved. The viewer turns these into
//! images; nothing from the game is stored.

#[path = "dds_bc7.rs"]
mod dds_bc7;

/// A decoded texture: its size, top-level pixels (row by row from the top,
/// four bytes each: red, green, blue, alpha), and any authored lower mip
/// levels decoded from the `.dds` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Authored lower mip levels (mip 1, mip 2, ...) decoded directly from the
    /// `.dds` file. Empty when the texture has only one mip or was synthesized
    /// on the CPU.
    pub mips: Vec<Vec<u8>>,
}

impl Decoded {
    /// Creates a single-mip decoded image with no authored lower mips.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba,
            mips: Vec::new(),
        }
    }

    /// Total number of mip levels held by this decoded image (at least 1).
    pub fn mip_count(&self) -> u32 {
        1 + self.mips.len() as u32
    }

    /// Returns a contiguous RGBA8 buffer containing mip 0 followed by all
    /// authored lower mip levels, along with the total mip count.
    pub fn mip_chain_bytes(&self) -> (Vec<u8>, u32) {
        let total: usize = self.rgba.len() + self.mips.iter().map(Vec::len).sum::<usize>();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&self.rgba);
        for level in &self.mips {
            out.extend_from_slice(level);
        }
        (out, self.mip_count())
    }
}

/// GPU-native block-compressed texture format read directly from a `.dds` file
/// without CPU decompression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuFormat {
    /// DXT1 / BC1 (8 bytes per 4x4 block).
    Bc1,
    /// DXT3 / BC2 (16 bytes per 4x4 block).
    Bc2,
    /// DXT5 / BC3 (16 bytes per 4x4 block).
    Bc3,
    /// ATI1 / BC4 (8 bytes per 4x4 block).
    Bc4,
    /// ATI2 / BC5 (16 bytes per 4x4 block).
    Bc5,
    /// BC7 (16 bytes per 4x4 block).
    Bc7,
}

impl GpuFormat {
    #[inline]
    pub fn block_bytes(self) -> usize {
        match self {
            GpuFormat::Bc1 | GpuFormat::Bc4 => 8,
            GpuFormat::Bc2 | GpuFormat::Bc3 | GpuFormat::Bc5 | GpuFormat::Bc7 => 16,
        }
    }

    #[inline]
    pub fn level_bytes(self, width: u32, height: u32) -> usize {
        width.div_ceil(4).max(1) as usize * height.div_ceil(4).max(1) as usize * self.block_bytes()
    }
}

/// A GPU-compressed `.dds` mip chain ready for direct upload to `wgpu` with
/// zero CPU decompression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuTexture {
    pub width: u32,
    pub height: u32,
    pub mip_count: u32,
    pub format: GpuFormat,
    /// Contiguous raw compressed mip bytes from mip 0 through `mip_count - 1`.
    pub data: Vec<u8>,
}

/// Reads a block-compressed `.dds` file (`BC1`/`DXT1`, `BC2`/`DXT3`,
/// `BC3`/`DXT5`, `BC4`/`ATI1`, `BC5`/`ATI2`, or `BC7`) as a raw GPU mip chain
/// without CPU decompression.
///
/// When `max_side` is `Some(cap)`, leading mip levels larger than `cap` are
/// skipped in O(1) as long as the resulting base level remains a valid 4x4
/// block multiple. Returns `Err` for uncompressed or unsupported formats so
/// callers can fall back to [`read_capped`].
pub fn read_gpu(bytes: &[u8], max_side: Option<u32>) -> Result<GpuTexture, String> {
    let (mut width, mut height) = size(bytes)?;
    let layout = Layout::read(bytes)?;
    let format = match layout.format {
        Format::FourCC(f) if f == *b"DXT1" => GpuFormat::Bc1,
        Format::FourCC(f) if f == *b"DXT3" => GpuFormat::Bc2,
        Format::FourCC(f) if f == *b"DXT5" => GpuFormat::Bc3,
        Format::FourCC(f) if f == *b"ATI1" || f == *b"BC4U" => GpuFormat::Bc4,
        Format::FourCC(f) if f == *b"ATI2" || f == *b"BC5U" => GpuFormat::Bc5,
        Format::Dxgi(71 | 72) => GpuFormat::Bc1,
        Format::Dxgi(74 | 75) => GpuFormat::Bc2,
        Format::Dxgi(77 | 78) => GpuFormat::Bc3,
        Format::Dxgi(80) => GpuFormat::Bc4,
        Format::Dxgi(83 | 84) => GpuFormat::Bc5,
        Format::Dxgi(98 | 99) => GpuFormat::Bc7,
        _ => return Err("DDS is not BC1/BC2/BC3/BC4/BC5/BC7".into()),
    };
    if width < 4 || height < 4 || !width.is_multiple_of(4) || !height.is_multiple_of(4) {
        return Err(format!(
            "compressed DDS {width}x{height} is not a 4x4 block multiple"
        ));
    }
    let declared_mips = u32_at(bytes, 28).unwrap_or(1).max(1);
    let mut at = layout.data_at;
    let mut skip = 0u32;
    if let Some(cap) = max_side {
        while skip + 1 < declared_mips && (width > cap || height > cap) {
            let next_w = (width / 2).max(1);
            let next_h = (height / 2).max(1);
            if next_w < 4 || next_h < 4 || !next_w.is_multiple_of(4) || !next_h.is_multiple_of(4) {
                break;
            }
            let lvl = format.level_bytes(width, height);
            if at.saturating_add(lvl) > bytes.len() {
                break;
            }
            at += lvl;
            width = next_w;
            height = next_h;
            skip += 1;
        }
    }
    let remaining_mips = declared_mips - skip;
    let mut total = 0usize;
    let mut actual_mips = 0u32;
    let (mut mw, mut mh) = (width, height);
    for _ in 0..remaining_mips {
        let lvl = format.level_bytes(mw, mh);
        if at.saturating_add(total).saturating_add(lvl) > bytes.len() {
            break;
        }
        total += lvl;
        actual_mips += 1;
        if mw == 1 && mh == 1 {
            break;
        }
        mw = (mw / 2).max(1);
        mh = (mh / 2).max(1);
    }
    if actual_mips == 0 {
        return Err("DDS pixel data is truncated".into());
    }
    Ok(GpuTexture {
        width,
        height,
        mip_count: actual_mips,
        format,
        data: bytes[at..at + total].to_vec(),
    })
}

/// The largest side a texture is decoded at, in texels. The game's art goes
/// up to 4096; a 512 texel map is still sharp on a prop a few metres across
/// and is 64 times cheaper to decode, upload and keep.
pub const MAX_SIDE: u32 = 512;

/// Maximum side (texels) for low-mip base tails uploaded on first sight before
/// higher mips promote asynchronously.
pub const BASE_MIP_MAX_SIDE: u32 = 128;

/// Reads a low-resolution BCn mip tail (capped at `tail_max_side` texels)
/// in O(1) without decoding or copying leading high-resolution mips.
pub fn mip_tail(bytes: &[u8], tail_max_side: u32) -> Result<GpuTexture, String> {
    read_gpu(bytes, Some(tail_max_side))
}

/// Returns `true` when `bytes` is a compressed DDS whose authored dimensions
/// exceed `tail_max_side` (up to `full_max_side`) and has multiple mip levels
/// so staged mip promotion can upgrade it later.
pub fn has_higher_mips(bytes: &[u8], tail_max_side: u32, full_max_side: Option<u32>) -> bool {
    let Ok((w, h)) = size(bytes) else {
        return false;
    };
    let declared_mips = u32_at(bytes, 28).unwrap_or(1);
    if declared_mips <= 1 {
        return false;
    }
    let effective_max = full_max_side.map_or(w.max(h), |cap| w.max(h).min(cap));
    effective_max > tail_max_side && (w / 2) >= 4 && (h / 2) >= 4
}

/// A `.dds` file's size in texels, from its header: no pixels are decoded,
/// so a coverage report can look at a whole area's textures without paying
/// for them.
pub fn size(bytes: &[u8]) -> Result<(u32, u32), String> {
    if bytes.get(..4) != Some(b"DDS ") {
        return Err("not a DDS file".into());
    }
    if bytes.len() < 128 {
        return Err("DDS header is short".into());
    }
    let u32_at = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let height = u32_at(12).ok_or("DDS has no height")?;
    let width = u32_at(16).ok_or("DDS has no width")?;
    if width == 0 || height == 0 {
        return Err("DDS is empty".into());
    }
    Ok((width, height))
}

/// A `.dds` file's format in words, from its header's FourCC or DXGI
/// number, for a report that names a texture the reader cannot decode
/// instead of leaving a grey prop unexplained.
pub fn format(bytes: &[u8]) -> Result<String, String> {
    if bytes.get(..4) != Some(b"DDS ") {
        return Err("not a DDS file".into());
    }
    if bytes.len() < 128 {
        return Err("DDS header is short".into());
    }
    let u32_at = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let fourcc: [u8; 4] = bytes[84..88].try_into().unwrap();
    let bits = u32_at(88).unwrap_or(0);
    if fourcc == *b"DX10" {
        let dxgi = u32_at(128).ok_or("DX10 header is short")?;
        let kind = match dxgi {
            28 | 29 | 87 | 88 | 91 | 93 => "uncompressed 32-bit",
            49 | 85 | 86 | 115 => "uncompressed 16-bit",
            61 | 65 => "uncompressed 8-bit",
            71 | 72 => "BC1/DXT1",
            74 | 75 => "BC2/DXT3",
            77 | 78 => "BC3/DXT5",
            80 | 81 => "BC4/ATI1",
            83 | 84 => "BC5/ATI2",
            98 | 99 => "BC7",
            _ => "not read",
        };
        return Ok(format!("DXGI {dxgi} ({kind})"));
    }
    if fourcc == [0, 0, 0, 0] {
        return Ok(format!("uncompressed {bits}-bit"));
    }
    Ok(String::from_utf8_lossy(&fourcc).to_string())
}

/// The size [`capped`] would give a `width` by `height` texture.
pub fn capped_size(width: u32, height: u32, max: u32) -> (u32, u32) {
    let (mut width, mut height) = (width.max(1), height.max(1));
    let max = max.max(1);
    while width > max || height > max {
        width = (width / 2).max(1);
        height = (height / 2).max(1);
    }
    (width, height)
}

/// `decoded` halved until neither side is over `max`. When authored lower mip
/// levels are already present, those levels are stepped through directly
/// instead of averaging on the CPU; otherwise each pixel is the mean of the
/// 2×2 block it covers. A texture already within `max` comes back unchanged.
pub fn capped(decoded: &Decoded, max: u32) -> Decoded {
    let (width, height) = capped_size(decoded.width, decoded.height, max);
    if (decoded.width, decoded.height) == (width, height) {
        return decoded.clone();
    }
    let mut cur_w = decoded.width;
    let mut cur_h = decoded.height;
    let mut mip_idx = 0usize;
    while (cur_w, cur_h) != (width, height) && mip_idx < decoded.mips.len() {
        let next_w = (cur_w / 2).max(1);
        let next_h = (cur_h / 2).max(1);
        let expected = next_w as usize * next_h as usize * 4;
        if decoded.mips[mip_idx].len() != expected {
            break;
        }
        cur_w = next_w;
        cur_h = next_h;
        mip_idx += 1;
    }
    if mip_idx > 0 {
        let mut out = Decoded {
            width: cur_w,
            height: cur_h,
            rgba: decoded.mips[mip_idx - 1].clone(),
            mips: decoded.mips[mip_idx..].to_vec(),
        };
        while (out.width, out.height) != (width, height) {
            out = halve(&out);
        }
        return out;
    }
    let mut out = decoded.clone();
    while (out.width, out.height) != (width, height) {
        out = halve(&out);
    }
    out
}

/// `decoded` shrunk until it fits in `budget` texels alongside `used`:
/// halved as often as it takes, and never below one texel, so a run whose
/// budget is spent shows a coarser texture rather than no texture. A
/// texture that already fits, or a lone texel, comes back unchanged.
pub fn shrink_to_fit(decoded: &Decoded, used: usize, budget: usize) -> Decoded {
    let (width, height) = fit_size(decoded.width, decoded.height, used, budget);
    capped(decoded, width.max(height))
}

/// The size [`shrink_to_fit`] would give a `width` by `height` texture in
/// `budget` texels alongside `used`: the same halving rule, on sizes alone,
/// so a report can project a run's budget from header sizes without
/// decoding anything.
pub fn fit_size(width: u32, height: u32, used: usize, budget: usize) -> (u32, u32) {
    let (mut width, mut height) = (width.max(1), height.max(1));
    while used.saturating_add(width as usize * height as usize) > budget
        && (width > 1 || height > 1)
    {
        let side = (width.max(height) / 2).max(1);
        (width, height) = capped_size(width, height, side);
    }
    (width, height)
}

/// Half the size, each pixel the mean of its 2×2 block; a lone edge row or
/// column is averaged from the pixels that exist.
fn halve(src: &Decoded) -> Decoded {
    let width = (src.width / 2).max(1);
    let height = (src.height / 2).max(1);
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u32; 4];
            let mut count = 0u32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = (x * 2 + dx).min(src.width - 1);
                    let sy = (y * 2 + dy).min(src.height - 1);
                    let at = ((sy * src.width + sx) * 4) as usize;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += u32::from(src.rgba[at + channel]);
                    }
                    count += 1;
                }
            }
            rgba.extend(sum.map(|total| (total / count) as u8));
        }
    }
    Decoded {
        width,
        height,
        rgba,
        mips: Vec::new(),
    }
}

/// The pixels of a `.dds` file, its first face and full authored mip chain.
pub fn read(bytes: &[u8]) -> Result<Decoded, String> {
    read_face(bytes, 0)
}

/// Reads the first face of a `.dds` file starting at a mip level whose width
/// and height fit within `max_side`, preserving all remaining authored lower
/// mip levels.
pub fn read_capped(bytes: &[u8], max_side: u32) -> Result<Decoded, String> {
    read_mip_capped(bytes, 0, max_side)
}

/// Reads a specific mip level of the first face of a `.dds` file along with
/// any remaining authored lower mip levels. When the file carries fewer mip
/// levels than `mip + 1`, the highest available mip is halved until the
/// requested level's resolution is reached.
pub fn read_mip(bytes: &[u8], mip: u32) -> Result<Decoded, String> {
    read_mip_capped(bytes, mip, u32::MAX)
}

/// Reads the first face of a `.dds` file starting at the first mip level
/// `>= min_mip` whose width and height fit within `max_side`, preserving all
/// remaining authored lower mip levels. When the file has fewer mips than
/// `min_mip + 1`, mip 0 is halved down to match `min_mip` and then capped at
/// `max_side`.
pub fn read_mip_capped(bytes: &[u8], min_mip: u32, max_side: u32) -> Result<Decoded, String> {
    let (width, height) = size(bytes)?;
    let max_side = max_side.max(1);
    if min_mip == 0 && width <= max_side && height <= max_side {
        return read_face(bytes, 0);
    }
    let layout = Layout::read(bytes)?;
    let total_mips = u32_at(bytes, 28).unwrap_or(1).max(1);
    let mut offset = layout.data_at;
    for level in 0..total_mips {
        let mw = (width >> level).max(1);
        let mh = (height >> level).max(1);
        let lbytes = layout.level_bytes(mw, mh);
        let Some(slice) = bytes.get(offset..offset + lbytes) else {
            break;
        };
        if level >= min_mip && mw <= max_side && mh <= max_side {
            let rgba = layout.decode(slice, mw, mh)?;
            let mips = decode_tail_mips(
                &layout,
                bytes,
                offset + lbytes,
                mw,
                mh,
                total_mips.saturating_sub(level + 1),
            );
            return Ok(Decoded {
                width: mw,
                height: mh,
                rgba,
                mips,
            });
        }
        offset += lbytes;
    }
    let mut decoded = read_face(bytes, 0)?;
    for _ in 0..min_mip {
        if decoded.width == 1 && decoded.height == 1 {
            break;
        }
        let target_side = (decoded.width.max(decoded.height) / 2).max(1);
        decoded = capped(&decoded, target_side);
    }
    Ok(capped(&decoded, max_side))
}

fn decode_tail_mips(
    layout: &Layout,
    bytes: &[u8],
    mut offset: usize,
    mut mw: u32,
    mut mh: u32,
    remaining: u32,
) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for _ in 0..remaining {
        if mw == 1 && mh == 1 {
            break;
        }
        mw = (mw / 2).max(1);
        mh = (mh / 2).max(1);
        let lbytes = layout.level_bytes(mw, mh);
        let Some(slice) = bytes.get(offset..offset + lbytes) else {
            break;
        };
        let Ok(level_rgba) = layout.decode(slice, mw, mh) else {
            break;
        };
        out.push(level_rgba);
        offset += lbytes;
    }
    out
}

/// The cubemap flag in a header's `caps2` word.
const CUBEMAP: u32 = 0x200;

/// How many faces a `.dds` file holds: six for a cubemap, one otherwise.
pub fn faces(bytes: &[u8]) -> Result<u32, String> {
    Ok(
        if u32_at(bytes, 112).ok_or("DDS header is short")? & CUBEMAP != 0 {
            6
        } else {
            1
        },
    )
}

/// A decoded 3D volume texture (such as SWTOR's 32×32×32 colour grading cubes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedVolume {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// `width * height * depth * 4` bytes of RGBA8 voxels, laid out with X
    /// fastest, then Y, then Z (`((z * height + y) * width + x) * 4`).
    pub rgba: Vec<u8>,
}

/// Reads the first mip of a 3D volume `.dds` file (`DDSCAPS2_VOLUME`).
///
/// Checked against real SWTOR `/art/colorcubes/` files (`spc_ps_jedi_int_blue`
/// and `spc_ps_jedi_int_cockpit`): uncompressed 32×32×32 32-bit BGRA volumes
/// (131,200 bytes) with X = Red, Y = Green, Z = Blue.
pub fn read_volume(bytes: &[u8]) -> Result<DecodedVolume, String> {
    let (width, height) = size(bytes)?;
    let depth = u32_at(bytes, 24).unwrap_or(0);
    let caps2 = u32_at(bytes, 112).unwrap_or(0);
    // DDSCAPS2_VOLUME = 0x200000.
    if depth == 0 || (caps2 & 0x20_0000) == 0 {
        return Err("DDS is not a 3D volume texture".into());
    }
    let layout = Layout::read(bytes)?;
    let slice_bytes = layout.level_bytes(width, height);
    let total_bytes = slice_bytes
        .checked_mul(depth as usize)
        .ok_or("DDS volume size overflow")?;
    let data = bytes
        .get(layout.data_at..layout.data_at + total_bytes)
        .ok_or("DDS volume pixel data is truncated")?;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * depth as usize * 4);
    for z in 0..depth as usize {
        let slice = &data[z * slice_bytes..(z + 1) * slice_bytes];
        rgba.extend_from_slice(&layout.decode(slice, width, height)?);
    }
    Ok(DecodedVolume {
        width,
        height,
        depth,
        rgba,
    })
}

/// The pixels of one face of a `.dds` file, its first mip.
///
/// A cubemap stores its six faces one after another, and each face keeps its
/// whole mip chain before the next begins, so a later face is only where the
/// header says it is. An environment map in the game's art is 256 texels a
/// side with nine mips and six faces.
pub fn read_face(bytes: &[u8], face: u32) -> Result<Decoded, String> {
    let (width, height) = size(bytes)?;
    let layout = Layout::read(bytes)?;
    let faces = faces(bytes)?;
    if face >= faces {
        return Err(format!("a DDS of {faces} face(s) has no face {face}"));
    }
    let mips = u32_at(bytes, 28).unwrap_or(1).max(1);
    let stride: usize = (0..mips)
        .map(|level| layout.level_bytes((width >> level).max(1), (height >> level).max(1)))
        .sum();
    let at = layout.data_at + face as usize * stride;
    let level0_bytes = layout.level_bytes(width, height);
    let data = bytes.get(at..).ok_or("DDS has no pixel data")?;
    let rgba = layout.decode(data, width, height)?;
    let tail = decode_tail_mips(
        &layout,
        bytes,
        at + level0_bytes,
        width,
        height,
        mips.saturating_sub(1),
    );
    Ok(Decoded {
        width,
        height,
        rgba,
        mips: tail,
    })
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}

/// Where a `.dds` file's pixels are and how they are stored, from its
/// header.
struct Layout {
    format: Format,
    pf_flags: u32,
    bits: u32,
    masks: [u32; 4],
    data_at: usize,
}

impl Layout {
    fn read(bytes: &[u8]) -> Result<Layout, String> {
        let fourcc: [u8; 4] = bytes
            .get(84..88)
            .and_then(|b| b.try_into().ok())
            .unwrap_or(*b"    ");
        let (format, data_at) = if fourcc == *b"DX10" {
            let format = u32_at(bytes, 128).ok_or("DX10 header is short")?;
            (Format::Dxgi(format), 148)
        } else {
            (Format::FourCC(fourcc), 128)
        };
        Ok(Layout {
            format,
            pf_flags: u32_at(bytes, 80).unwrap_or(0),
            bits: u32_at(bytes, 88).unwrap_or(0),
            masks: [
                u32_at(bytes, 92).unwrap_or(0),
                u32_at(bytes, 96).unwrap_or(0),
                u32_at(bytes, 100).unwrap_or(0),
                u32_at(bytes, 104).unwrap_or(0),
            ],
            data_at,
        })
    }

    /// How many bytes one mip level of this size takes. A compressed level
    /// is a whole block across, so a level under four texels still takes one.
    fn level_bytes(&self, width: u32, height: u32) -> usize {
        let block = match self.format {
            Format::FourCC(f)
                if f == *b"DXT1" || f == *b"ATI1" || f == *b"BC4U" || f == *b"BC4S" =>
            {
                Some(8)
            }
            Format::FourCC(f)
                if f == *b"DXT3"
                    || f == *b"DXT5"
                    || f == *b"ATI2"
                    || f == *b"BC5U"
                    || f == *b"BC5S" =>
            {
                Some(16)
            }
            Format::Dxgi(71 | 72 | 80 | 81) => Some(8),
            Format::Dxgi(74 | 75 | 77 | 78 | 83 | 84 | 98 | 99) => Some(16),
            _ => None,
        };
        match block {
            Some(bytes) => {
                width.div_ceil(4).max(1) as usize * height.div_ceil(4).max(1) as usize * bytes
            }
            None => {
                let bpp = match self.format {
                    Format::Dxgi(61 | 65) => 1,
                    Format::Dxgi(49 | 85 | 86 | 115) => 2,
                    Format::Dxgi(28 | 29 | 87 | 88 | 91 | 93) => 4,
                    _ => (self.bits as usize / 8).max(1),
                };
                width as usize * height as usize * bpp
            }
        }
    }

    fn decode(&self, data: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
        match self.format {
            Format::FourCC(f) if f == *b"DXT1" => compressed(Kind::Dxt1, data, width, height),
            Format::FourCC(f) if f == *b"DXT3" => compressed(Kind::Dxt3, data, width, height),
            Format::FourCC(f) if f == *b"DXT5" => compressed(Kind::Dxt5, data, width, height),
            Format::FourCC(f) if f == *b"ATI1" || f == *b"BC4U" => {
                compressed(Kind::Bc4Unorm, data, width, height)
            }
            Format::FourCC(f) if f == *b"BC4S" => compressed(Kind::Bc4Snorm, data, width, height),
            Format::FourCC(f) if f == *b"ATI2" || f == *b"BC5U" => {
                compressed(Kind::Bc5Unorm, data, width, height)
            }
            Format::FourCC(f) if f == *b"BC5S" => compressed(Kind::Bc5Snorm, data, width, height),
            Format::FourCC([0, 0, 0, 0]) => match self.bits {
                8 => uncompressed_8(data, width, height, self.pf_flags, self.masks),
                16 => uncompressed_16(data, width, height, self.pf_flags, self.masks),
                24 => uncompressed_24(data, width, height, self.masks),
                32 => uncompressed(data, width, height, self.masks),
                other => Err(format!("DDS uncompressed {other}-bit is not read")),
            },
            Format::Dxgi(71 | 72) => compressed(Kind::Dxt1, data, width, height),
            Format::Dxgi(74 | 75) => compressed(Kind::Dxt3, data, width, height),
            Format::Dxgi(77 | 78) => compressed(Kind::Dxt5, data, width, height),
            Format::Dxgi(80) => compressed(Kind::Bc4Unorm, data, width, height),
            Format::Dxgi(81) => compressed(Kind::Bc4Snorm, data, width, height),
            Format::Dxgi(83) => compressed(Kind::Bc5Unorm, data, width, height),
            Format::Dxgi(84) => compressed(Kind::Bc5Snorm, data, width, height),
            Format::Dxgi(98 | 99) => compressed(Kind::Bc7, data, width, height),
            Format::Dxgi(28 | 29) => uncompressed(
                data,
                width,
                height,
                [0x0000_00ff, 0x0000_ff00, 0x00ff_0000, 0xff00_0000],
            ),
            Format::Dxgi(87 | 91) => uncompressed(
                data,
                width,
                height,
                [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000],
            ),
            Format::Dxgi(88 | 93) => uncompressed(
                data,
                width,
                height,
                [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0],
            ),
            Format::Dxgi(49) => uncompressed_16(data, width, height, 0, [0x00ff, 0xff00, 0, 0]),
            Format::Dxgi(85) => {
                uncompressed_16(data, width, height, 0, [0xf800, 0x07e0, 0x001f, 0])
            }
            Format::Dxgi(86) => {
                uncompressed_16(data, width, height, 0, [0x7c00, 0x03e0, 0x001f, 0x8000])
            }
            Format::Dxgi(115) => {
                uncompressed_16(data, width, height, 0, [0x0f00, 0x00f0, 0x000f, 0xf000])
            }
            Format::Dxgi(61) => uncompressed_8(data, width, height, 0, [0xff, 0, 0, 0]),
            Format::Dxgi(65) => uncompressed_8(data, width, height, 0x2, [0, 0, 0, 0xff]),
            Format::Dxgi(other) => Err(format!("DDS format DXGI {other} is not read")),
            Format::FourCC(f) => Err(format!(
                "DDS format {} is not read",
                String::from_utf8_lossy(&f)
            )),
        }
    }
}

/// A gloss map as the metallic-roughness texture a renderer samples:
/// roughness is the green channel and metallic the blue, so a SWTOR gloss
/// (`GlossMap`, where white is polished) becomes `255 - gloss` in green
/// with no metal in blue. The red channel keeps the gloss.
pub fn roughness_from_gloss(gloss: &Decoded) -> Decoded {
    let convert = |src: &[u8]| {
        let mut rgba = Vec::with_capacity(src.len());
        for pixel in src.as_chunks::<4>().0 {
            let shine = pixel[0];
            rgba.extend_from_slice(&[shine, 255 - shine, 0, 255]);
        }
        rgba
    };
    Decoded {
        width: gloss.width,
        height: gloss.height,
        rgba: convert(&gloss.rgba),
        mips: gloss.mips.iter().map(|m| convert(m)).collect(),
    }
}

/// Converts a SWTOR `GlossMap` (`_s.dds`) into a glTF/Bevy metallic-roughness
/// texture using the channel layout read from the game's `Uber` pixel shader:
/// RGB holds specular reflectivity and alpha holds glossiness (`specPower =
/// a * 64 + 1`). When the map carries a constant alpha of 255 (such as an
/// opaque DXT1 gloss map), red is used as the glossiness fallback.
///
/// Green stores perceptual roughness and blue stores metallic reflectivity
/// when `uses_reflection` is true.
pub fn metallic_roughness_from_gloss(
    gloss: &Decoded,
    uses_reflection: bool,
    reflection_intensity: f32,
) -> Decoded {
    let pixels = gloss.rgba.as_chunks::<4>().0;
    let has_alpha_gloss = pixels.iter().any(|p| p[3] < 255);
    let refl_scale = reflection_intensity.clamp(0.25, 1.5);
    let convert = |src: &[u8]| {
        let mut rgba = Vec::with_capacity(src.len());
        for pixel in src.as_chunks::<4>().0 {
            let spec_luma = (0.299 * f32::from(pixel[0])
                + 0.587 * f32::from(pixel[1])
                + 0.114 * f32::from(pixel[2]))
                / 255.0;
            let gloss_val = if has_alpha_gloss {
                f32::from(pixel[3]) / 255.0
            } else {
                spec_luma
            };
            // Map SWTOR gloss (0..1) into Bevy's perceptual roughness range so
            // zero gloss is fully rough (1.0) and polished metal catches crisp
            // highlights without turning matte trims into wet mirrors.
            let roughness = (1.0 - gloss_val * 0.85).clamp(0.15, 1.0);
            let metallic = if uses_reflection {
                // Only the shinier specular regions of reflective materials act as
                // brushed/polished metal; dark seams stay dielectric.
                ((spec_luma - 0.08).max(0.0) * 1.45 * refl_scale).clamp(0.0, 0.88)
            } else {
                0.0
            };
            rgba.extend_from_slice(&[
                pixel[0],
                (roughness * 255.0).round() as u8,
                (metallic * 255.0).round() as u8,
                255,
            ]);
        }
        rgba
    };
    Decoded {
        width: gloss.width,
        height: gloss.height,
        rgba: convert(&gloss.rgba),
        mips: gloss.mips.iter().map(|m| convert(m)).collect(),
    }
}

/// Builds an sRGB emissive colour map by masking `diffuse` with the blue
/// channel of `rotation` (`RotationMap1.b`), which SWTOR's `Uber` shader uses
/// as the self-illumination mask when `UsesEmissive` is true. Returns `None`
/// when no texel in `rotation` has a non-zero blue mask.
pub fn emissive_from_mask(diffuse: &Decoded, rotation: &Decoded) -> Option<Decoded> {
    if diffuse.width == 0 || diffuse.height == 0 || rotation.width == 0 || rotation.height == 0 {
        return None;
    }
    let rot_pixels = rotation.rgba.as_chunks::<4>().0;
    if !rot_pixels.iter().any(|p| p[2] > 0) {
        return None;
    }
    let diff_pixels = diffuse.rgba.as_chunks::<4>().0;
    let mut rgba = Vec::with_capacity(diffuse.rgba.len());
    let mut any_lit = false;
    let same_size = diffuse.width == rotation.width && diffuse.height == rotation.height;
    for y in 0..diffuse.height {
        let ry = if same_size {
            y
        } else {
            (u64::from(y) * u64::from(rotation.height) / u64::from(diffuse.height)) as u32
        };
        for x in 0..diffuse.width {
            let rx = if same_size {
                x
            } else {
                (u64::from(x) * u64::from(rotation.width) / u64::from(diffuse.width)) as u32
            };
            let dp = diff_pixels[(y * diffuse.width + x) as usize];
            let mask = rot_pixels[(ry * rotation.width + rx) as usize][2];
            if mask == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 255]);
            } else {
                let m = f32::from(mask) / 255.0;
                let r = (f32::from(dp[0]) * m).round() as u8;
                let g = (f32::from(dp[1]) * m).round() as u8;
                let b = (f32::from(dp[2]) * m).round() as u8;
                if r > 0 || g > 0 || b > 0 {
                    any_lit = true;
                }
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
    }
    any_lit.then_some(Decoded {
        width: diffuse.width,
        height: diffuse.height,
        rgba,
        mips: Vec::new(),
    })
}

/// The byte nearest to `value`, which must be from 0 to 255. A half is rounded
/// up. This gives the same byte as `value.round() as u8`, but it only adds and
/// compares, so the processor can round several numbers with one instruction.
#[inline(always)]
pub fn nearest_byte(value: f32) -> u8 {
    // From this number on an `f32` has no fraction, so the sum is rounded. A half
    // goes to the even number there, which is one too low every other time.
    const NO_FRACTION: f32 = 8_388_608.0;
    let even = value + NO_FRACTION - NO_FRACTION;
    let nearest = if value - even >= 0.5 {
        even + 1.0
    } else {
        even
    };
    (nearest + NO_FRACTION).to_bits() as u8
}

/// A packed SWTOR normal map (the `RotationMap`) as the tangent-space RGB
/// normal map a renderer samples. The game packs x in alpha and y in green,
/// with blue for the glow and red for opacity, so x and y are unpacked,
/// y is flipped from the game's green-down convention, and z is rebuilt
/// from `x² + y² + z² = 1`. The result is linear data, not colour.
/// [verify] the channel assignment, which comes from the `.mat` reader's
/// notes on KJK's packed layout.
pub fn unpacked_normal(packed: &Decoded) -> Decoded {
    let unpack = |src: &[u8]| {
        let texels = src.as_chunks::<4>().0;
        let mut rgba = vec![0; texels.len() * 4];
        for (made, texel) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(texels) {
            let channel = |at: u32| (u32::from_le_bytes(*texel) >> (8 * at) & 255) as i32 as f32;
            let x = channel(3) / 127.5 - 1.0;
            let y = -(channel(1) / 127.5 - 1.0);
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            let byte = |value: f32| u32::from(nearest_byte((value * 0.5 + 0.5) * 255.0));
            *made = (byte(x) | byte(y) << 8 | byte(z) << 16 | 255 << 24).to_le_bytes();
        }
        rgba
    };
    Decoded {
        width: packed.width,
        height: packed.height,
        rgba: unpack(&packed.rgba),
        mips: packed.mips.iter().map(|m| unpack(m)).collect(),
    }
}

/// A packed SWTOR normal map as the normal map a graphics chip samples, made
/// from the compressed blocks of its file. The BC5 result has the x and y of
/// [`unpacked_normal`], and the shader works z out from them.
///
/// The game's x is the alpha of a BC3 block. It is stored the way BC5 stores
/// each of its channels, so its bytes are copied. The game's y is the green of
/// the block's four colours, and [`flipped_green`] writes those four values
/// into the other channel. No pixel is decoded, so this takes about a
/// twentieth of the time of decoding the map and compressing it again.
///
/// `None` for a map that is not BC3, and for a file without smaller mip
/// levels, which have to be made from the pixels.
pub fn normal_blocks(packed: &GpuTexture) -> Option<GpuTexture> {
    let has_mips = packed.mip_count > 1 || (packed.width <= 4 && packed.height <= 4);
    if packed.format != GpuFormat::Bc3 || !has_mips {
        return None;
    }
    let mut data = Vec::with_capacity(packed.data.len());
    for block in packed.data.as_chunks::<16>().0 {
        let (alpha, colours) = block.split_at(8);
        data.extend_from_slice(alpha);
        data.extend_from_slice(&flipped_green(colours));
    }
    Some(GpuTexture {
        format: GpuFormat::Bc5,
        data,
        ..*packed
    })
}

/// 255 minus the green of a BC3 block's colours, as a BC4 block.
///
/// The colours have four values of green at equal distances. BC4 has seven
/// steps between its two ends. When the ends are seven sixths as far apart as
/// the outer two values, every second step is one of the four.
fn flipped_green(colours: &[u8]) -> [u8; 8] {
    let green = |at: usize| expand565(u16::from_le_bytes([colours[at], colours[at + 1]]))[1];
    let (first, second) = (255 - green(0), 255 - green(2));
    if first == second {
        return [first, first, 0, 0, 0, 0, 0, 0];
    }
    let (high, low) = (first.max(second), first.min(second));
    let apart = (u16::from(high - low) * 7 + 3) / 6;
    // The codes of the four values, from the highest to the lowest.
    let (ends, codes) = if let Some(end) = u16::from(high).checked_sub(apart) {
        ([high, end as u8], [0, 3, 5, 7])
    } else if u16::from(low) + apart <= 255 {
        ([low + apart as u8, low], [2, 4, 6, 1])
    } else {
        // The values take nearly the whole range. Each of the middle two is a
        // twentieth of their distance from the nearest step.
        ([high, low], [0, 3, 6, 1])
    };
    // A colour block lists its two ends first, then the value a third of the
    // way from the first end, then the one a third of the way from the second.
    let [a, b, c, d]: [u64; 4] = codes;
    let listed = if first > second {
        [a, d, b, c]
    } else {
        [d, a, c, b]
    };
    let from = u32::from_le_bytes([colours[4], colours[5], colours[6], colours[7]]);
    let to = (0..16).fold(0u64, |to, i| {
        to | listed[(from >> (i * 2)) as usize & 3] << (i * 3)
    });
    let mut out = [0u8; 8];
    out[..2].copy_from_slice(&ends);
    out[2..].copy_from_slice(&to.to_le_bytes()[..6]);
    out
}

/// `diffuse` with its alpha taken from `opacity`'s red channel, which is how
/// a tested or blended SWTOR material reads it: red 0 is opaque and red 255
/// fully see-through. The other channels are the diffuse's own.
///
/// The direction was checked against four real materials on 11-30, and the
/// inverted reading is the one that fits them. A helmet's rotation map has a
/// red maximum of 0.43, and its colour map's own alpha peaks at 0.90; read
/// the red as opacity and the helmet is cut away whole, which a worn helmet
/// is not. A cape's rotation red is zero everywhere for the same reason. A
/// bracer's and a hair's red do vary across the cut, so they keep a masked
/// edge either way. What the game's shader compares with `AlphaRef` is
/// therefore not this channel.
///
/// The community HeroEngine Blender shader graphs (`HeroEngine_Shaders.blend`,
/// `NormalAndAlphaFromSwizzledTexture` + `SetAlphaMode`) agree with this
/// direction: they pass the red channel into a `MixShader` factor where `0`
/// selects the opaque surface and `1` selects `BsdfTransparent`, so opacity is
/// `1 - red` (`255 - alpha[0]`).
///
/// Returns `None` only when either texture is empty or truncated. When the two
/// textures differ in resolution, `opacity` is bilinearly resampled at each
/// diffuse texel's normalised UV coordinate so mismatched diffuse and rotation
/// maps still keep their cut-out opacity.
pub fn with_opacity(diffuse: &Decoded, opacity: &Decoded) -> Option<Decoded> {
    if diffuse.width == 0 || diffuse.height == 0 || opacity.width == 0 || opacity.height == 0 {
        return None;
    }
    let diff_bytes = (diffuse.width as usize) * (diffuse.height as usize) * 4;
    let op_bytes = (opacity.width as usize) * (opacity.height as usize) * 4;
    if diffuse.rgba.len() < diff_bytes || opacity.rgba.len() < op_bytes {
        return None;
    }
    let mut rgba = diffuse.rgba.clone();
    if (diffuse.width, diffuse.height) == (opacity.width, opacity.height) {
        for (pixel, alpha) in rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(opacity.rgba.as_chunks::<4>().0)
        {
            pixel[3] = 255 - alpha[0];
        }
    } else {
        let (ow, oh) = (opacity.width as usize, opacity.height as usize);
        let red_at = |x: usize, y: usize| f32::from(opacity.rgba[(y * ow + x) * 4]);
        for y in 0..diffuse.height {
            let v = (y as f32 + 0.5) / diffuse.height as f32;
            let fy = (v * oh as f32 - 0.5).clamp(0.0, (oh - 1) as f32);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(oh - 1);
            let ty = fy - y0 as f32;
            for x in 0..diffuse.width {
                let u = (x as f32 + 0.5) / diffuse.width as f32;
                let fx = (u * ow as f32 - 0.5).clamp(0.0, (ow - 1) as f32);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(ow - 1);
                let tx = fx - x0 as f32;
                let top = red_at(x0, y0) * (1.0 - tx) + red_at(x1, y0) * tx;
                let bottom = red_at(x0, y1) * (1.0 - tx) + red_at(x1, y1) * tx;
                let red = (top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8;
                let at = ((y * diffuse.width + x) * 4) as usize;
                rgba[at + 3] = 255 - red;
            }
        }
    }
    let mut mips = Vec::new();
    if (diffuse.width, diffuse.height) == (opacity.width, opacity.height)
        && !diffuse.mips.is_empty()
        && diffuse.mips.len() == opacity.mips.len()
        && diffuse
            .mips
            .iter()
            .zip(opacity.mips.iter())
            .all(|(dm, om)| dm.len() == om.len())
    {
        for (dm, om) in diffuse.mips.iter().zip(opacity.mips.iter()) {
            let mut m = dm.clone();
            for (pixel, alpha) in m
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(om.as_chunks::<4>().0)
            {
                pixel[3] = 255 - alpha[0];
            }
            mips.push(m);
        }
    }
    Some(Decoded {
        width: diffuse.width,
        height: diffuse.height,
        rgba,
        mips,
    })
}

#[derive(Clone, Copy)]
enum Format {
    FourCC([u8; 4]),
    Dxgi(u32),
}

#[derive(Clone, Copy)]
enum Kind {
    Dxt1,
    Dxt3,
    Dxt5,
    Bc4Unorm,
    Bc4Snorm,
    Bc5Unorm,
    Bc5Snorm,
    Bc7,
}

/// Blocks are four by four; a texture's last blocks are padded out.
fn compressed(kind: Kind, data: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h * 4];
    let block = match kind {
        Kind::Dxt1 | Kind::Bc4Unorm | Kind::Bc4Snorm => 8,
        Kind::Dxt3 | Kind::Dxt5 | Kind::Bc5Unorm | Kind::Bc5Snorm | Kind::Bc7 => 16,
    };
    let blocks = w.div_ceil(4) * h.div_ceil(4);
    if data.len() < blocks * block {
        return Err(format!(
            "DDS holds {} bytes of blocks, needs {}",
            data.len(),
            blocks * block
        ));
    }
    let mut at = 0;
    for by in 0..h.div_ceil(4) {
        for bx in 0..w.div_ceil(4) {
            let mut pixels = [0u8; 64];
            match kind {
                Kind::Dxt1 => {
                    colour_block(&data[at..at + 8], true, &mut pixels);
                }
                Kind::Dxt3 => {
                    let alphas = dxt3_alpha_block(&data[at..at + 8]);
                    colour_block(&data[at + 8..at + 16], false, &mut pixels);
                    for i in 0..16 {
                        pixels[i * 4 + 3] = alphas[i];
                    }
                }
                Kind::Dxt5 => {
                    let alphas = alpha_block(&data[at..at + 8]);
                    colour_block(&data[at + 8..at + 16], false, &mut pixels);
                    for (texel, alpha) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(alphas) {
                        texel[3] = alpha;
                    }
                }
                Kind::Bc4Unorm => {
                    let reds = alpha_block(&data[at..at + 8]);
                    for i in 0..16 {
                        let r = reds[i];
                        pixels[i * 4..i * 4 + 4].copy_from_slice(&[r, r, r, 255]);
                    }
                }
                Kind::Bc4Snorm => {
                    let reds = signed_alpha_block(&data[at..at + 8]);
                    for i in 0..16 {
                        let r = reds[i];
                        pixels[i * 4..i * 4 + 4].copy_from_slice(&[r, r, r, 255]);
                    }
                }
                Kind::Bc5Unorm => {
                    let reds = alpha_block(&data[at..at + 8]);
                    let greens = alpha_block(&data[at + 8..at + 16]);
                    for i in 0..16 {
                        pixels[i * 4..i * 4 + 4].copy_from_slice(&[reds[i], greens[i], 0, 255]);
                    }
                }
                Kind::Bc5Snorm => {
                    let reds = signed_alpha_block(&data[at..at + 8]);
                    let greens = signed_alpha_block(&data[at + 8..at + 16]);
                    for i in 0..16 {
                        pixels[i * 4..i * 4 + 4].copy_from_slice(&[reds[i], greens[i], 0, 255]);
                    }
                }
                Kind::Bc7 => {
                    let blk: &[u8; 16] = data[at..at + 16].try_into().unwrap();
                    dds_bc7::decode_block(blk, &mut pixels);
                }
            }
            // A block at the right or the lower edge can reach past the texture.
            let across = (w - bx * 4).min(4) * 4;
            for (y, row) in pixels.as_chunks::<16>().0.iter().enumerate() {
                let o = ((by * 4 + y) * w + bx * 4) * 4;
                if across == row.len() && by * 4 + y < h {
                    out[o..o + 16].copy_from_slice(row);
                } else if by * 4 + y < h {
                    out[o..o + across].copy_from_slice(&row[..across]);
                }
            }
            at += block;
        }
    }
    Ok(out)
}

fn colour_block(block: &[u8], punchthrough: bool, out: &mut [u8; 64]) {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let mut table = [[0u8; 4]; 4];
    table[0] = expand565(c0);
    table[1] = expand565(c1);
    let [a, b] = [table[0], table[1]];
    let third = |x: u8, y: u8| ((2 * x as u16 + y as u16) / 3) as u8;
    let half = |x: u8, y: u8| ((x as u16 + y as u16) / 2) as u8;
    if !punchthrough || c0 > c1 {
        table[2] = [third(a[0], b[0]), third(a[1], b[1]), third(a[2], b[2]), 255];
        table[3] = [third(b[0], a[0]), third(b[1], a[1]), third(b[2], a[2]), 255];
    } else {
        table[2] = [half(a[0], b[0]), half(a[1], b[1]), half(a[2], b[2]), 255];
        table[3] = [0, 0, 0, 0];
    }
    let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    for (i, texel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *texel = table[((bits >> (i * 2)) & 3) as usize];
    }
}

fn dxt3_alpha_block(block: &[u8]) -> [u8; 16] {
    let bits = u64::from_le_bytes(block[..8].try_into().unwrap());
    let mut out = [0u8; 16];
    for (i, alpha) in out.iter_mut().enumerate() {
        let a4 = ((bits >> (i * 4)) & 0x0f) as u8;
        *alpha = (a4 << 4) | a4;
    }
    out
}

fn signed_alpha_block(block: &[u8]) -> [u8; 16] {
    let a0 = (block[0] as i8).max(-127) as i16;
    let a1 = (block[1] as i8).max(-127) as i16;
    let mut table = [0i16; 8];
    table[0] = a0;
    table[1] = a1;
    if a0 > a1 {
        for i in 0..6 {
            table[2 + i] = ((6 - i as i16) * a0 + (1 + i as i16) * a1) / 7;
        }
    } else {
        for i in 0..4 {
            table[2 + i] = ((4 - i as i16) * a0 + (1 + i as i16) * a1) / 5;
        }
        table[6] = -127;
        table[7] = 127;
    }
    let mut bits = 0u64;
    for (i, byte) in block[2..8].iter().enumerate() {
        bits |= (*byte as u64) << (i * 8);
    }
    let mut out = [0u8; 16];
    for (i, val) in out.iter_mut().enumerate() {
        let s = table[((bits >> (i * 3)) & 7) as usize];
        *val = (((s as f32 / 127.0) * 127.5 + 127.5)
            .round()
            .clamp(0.0, 255.0)) as u8;
    }
    out
}

fn alpha_block(block: &[u8]) -> [u8; 16] {
    let a0 = block[0];
    let a1 = block[1];
    let mut table = [0u8; 8];
    table[0] = a0;
    table[1] = a1;
    if a0 > a1 {
        for i in 0..6 {
            table[2 + i] = (((6 - i) as u16 * a0 as u16 + (1 + i) as u16 * a1 as u16) / 7) as u8;
        }
    } else {
        for i in 0..4 {
            table[2 + i] = (((4 - i) as u16 * a0 as u16 + (1 + i) as u16 * a1 as u16) / 5) as u8;
        }
        table[6] = 0;
        table[7] = 255;
    }
    let mut bits = 0u64;
    for (i, byte) in block[2..8].iter().enumerate() {
        bits |= (*byte as u64) << (i * 8);
    }
    let mut out = [0u8; 16];
    for (i, alpha) in out.iter_mut().enumerate() {
        *alpha = table[((bits >> (i * 3)) & 7) as usize];
    }
    out
}

fn expand565(c: u16) -> [u8; 4] {
    let r = ((c >> 11) & 0x1f) as u32;
    let g = ((c >> 5) & 0x3f) as u32;
    let b = (c & 0x1f) as u32;
    [
        ((r * 255 + 15) / 31) as u8,
        ((g * 255 + 31) / 63) as u8,
        ((b * 255 + 15) / 31) as u8,
        255,
    ]
}

#[inline]
fn unpack_masked(value: u32, masks: [u32; 4], luminance: bool) -> [u8; 4] {
    let mut rgba = [0u8, 0, 0, 255];
    for (c, mask) in masks.iter().enumerate() {
        if *mask == 0 {
            continue;
        }
        let shift = mask.trailing_zeros();
        let max = mask >> shift;
        let channel = (value & mask) >> shift;
        rgba[c] = ((channel * 255 + max / 2) / max) as u8;
    }
    if luminance && masks[1] == 0 && masks[2] == 0 {
        rgba[1] = rgba[0];
        rgba[2] = rgba[0];
    }
    rgba
}

/// Uncompressed 8-bit colour (L8, A8, or R8).
fn uncompressed_8(
    data: &[u8],
    width: u32,
    height: u32,
    pf_flags: u32,
    masks: [u32; 4],
) -> Result<Vec<u8>, String> {
    let count = width as usize * height as usize;
    if data.len() < count {
        return Err("DDS holds less colour than its size says".into());
    }
    let is_luminance = (pf_flags & 0x20000) != 0;
    let is_alpha_only = (pf_flags & 0x2) != 0 && masks[0] == 0 && masks[1] == 0 && masks[2] == 0;
    let mut out = Vec::with_capacity(count * 4);
    for &byte in data.iter().take(count) {
        let rgba = if is_alpha_only {
            [255, 255, 255, byte]
        } else if masks == [0; 4] {
            [byte, byte, byte, 255]
        } else {
            unpack_masked(u32::from(byte), masks, is_luminance)
        };
        out.extend_from_slice(&rgba);
    }
    Ok(out)
}

/// Uncompressed 16-bit colour (R5G6B5, A1R5G5B5, A4R4G4B4, A8L8, R8G8, etc.).
fn uncompressed_16(
    data: &[u8],
    width: u32,
    height: u32,
    pf_flags: u32,
    masks: [u32; 4],
) -> Result<Vec<u8>, String> {
    let count = width as usize * height as usize;
    if data.len() < count * 2 {
        return Err("DDS holds less colour than its size says".into());
    }
    let is_luminance = (pf_flags & 0x20000) != 0;
    let mut out = Vec::with_capacity(count * 4);
    let (pixels, _) = data.as_chunks::<2>();
    for pixel in pixels.iter().take(count) {
        let value = u32::from(u16::from_le_bytes(*pixel));
        out.extend_from_slice(&unpack_masked(value, masks, is_luminance));
    }
    Ok(out)
}

/// Uncompressed 24-bit colour (RGB888 / BGR888).
fn uncompressed_24(
    data: &[u8],
    width: u32,
    height: u32,
    masks: [u32; 4],
) -> Result<Vec<u8>, String> {
    let count = width as usize * height as usize;
    if data.len() < count * 3 {
        return Err("DDS holds less colour than its size says".into());
    }
    let masks = if masks == [0; 4] {
        [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0]
    } else {
        masks
    };
    let mut out = Vec::with_capacity(count * 4);
    let (pixels, _) = data.as_chunks::<3>();
    for pixel in pixels.iter().take(count) {
        let value = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], 0]);
        out.extend_from_slice(&unpack_masked(value, masks, false));
    }
    Ok(out)
}

/// Uncompressed 32-bit colour, its channels taken from the header's masks.
fn uncompressed(data: &[u8], width: u32, height: u32, masks: [u32; 4]) -> Result<Vec<u8>, String> {
    let count = width as usize * height as usize;
    if data.len() < count * 4 {
        return Err("DDS holds less colour than its size says".into());
    }
    let mut out = Vec::with_capacity(count * 4);
    let (pixels, _) = data.as_chunks::<4>();
    for pixel in pixels.iter().take(count) {
        let value = u32::from_le_bytes(*pixel);
        out.extend_from_slice(&unpack_masked(value, masks, false));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(width: u32, height: u32, fourcc: &[u8; 4], bits: u32, masks: [u32; 4]) -> Vec<u8> {
        let mut h = vec![0u8; 128];
        h[0..4].copy_from_slice(b"DDS ");
        h[4..8].copy_from_slice(&124u32.to_le_bytes());
        h[12..16].copy_from_slice(&height.to_le_bytes());
        h[16..20].copy_from_slice(&width.to_le_bytes());
        h[76..80].copy_from_slice(&32u32.to_le_bytes());
        h[84..88].copy_from_slice(fourcc);
        h[88..92].copy_from_slice(&bits.to_le_bytes());
        for (i, mask) in masks.iter().enumerate() {
            h[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
        }
        h
    }

    #[test]
    fn dxt1_blocks_become_colour() {
        let mut file = header(4, 4, b"DXT1", 0, [0; 4]);
        // Red and blue ends; every pixel index 0 (red).
        file.extend_from_slice(&0xf800u16.to_le_bytes());
        file.extend_from_slice(&0x001fu16.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        let out = read(&file).unwrap();
        assert_eq!((out.width, out.height), (4, 4));
        assert_eq!(&out.rgba[0..4], &[255, 0, 0, 255]);
    }

    /// Random blocks in textures of every size up to 9 x 9. Where a size is no
    /// multiple of 4, the last blocks reach past the right or the lower edge.
    #[test]
    fn every_texel_has_the_colour_its_own_block_gives_it() {
        let mut seed = 5u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        };
        // The first texel of a texture that has only this block.
        let first = |format: &[u8; 4], block: &[u8]| {
            let mut file = header(4, 4, format, 0, [0; 4]);
            file.extend_from_slice(block);
            read(&file).unwrap().rgba[..4].to_vec()
        };
        let sizes = (1..=9usize).flat_map(|width| (1..=9usize).map(move |height| (width, height)));
        for (width, height) in sizes {
            for (format, bytes) in [(b"DXT1", 8), (b"DXT5", 16)] {
                let (across, down) = (width.div_ceil(4), height.div_ceil(4));
                let blocks: Vec<u8> = (0..across * down * bytes).map(|_| random()).collect();
                let mut file = header(width as u32, height as u32, format, 0, [0; 4]);
                file.extend_from_slice(&blocks);
                let texture = read(&file).unwrap();
                for (i, texel) in texture.rgba.as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = (i % width, i / width);
                    let block = &blocks[(y / 4 * across + x / 4) * bytes..][..bytes];
                    let at = y % 4 * 4 + x % 4;
                    // The same block, but every texel in it picks what this one picks.
                    let mut same = block.to_vec();
                    let (rest, colours) = same.split_at_mut(bytes - 4);
                    colours.fill((colours[at / 4] >> (at % 4 * 2) & 3) * 0b0101_0101);
                    if let Some(alphas) = rest.first_chunk_mut::<8>() {
                        let bits = u64::from_le_bytes(*alphas) >> 16;
                        let pick = bits >> (3 * at) & 7;
                        let all = (0..16).fold(0, |all, at| all | pick << (3 * at));
                        alphas[2..].copy_from_slice(&all.to_le_bytes()[..6]);
                    }
                    assert_eq!(
                        *texel,
                        *first(format, &same),
                        "texel {x}, {y} of {width} x {height}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_nearest_byte_is_the_rounded_number() {
        let same = |value: f32| assert_eq!(nearest_byte(value), value.round() as u8, "{value}");
        // Every whole number and every half, and the numbers right beside them.
        for step in 0..=510 {
            let value = step as f32 / 2.0;
            same(value);
            same(value.next_down().max(0.0));
            same(value.next_up().min(255.0));
        }
        for step in 0..=100_000 {
            same(step as f32 / 100_000.0 * 255.0);
        }
    }

    #[test]
    fn dxt5_carries_alpha() {
        let mut file = header(4, 4, b"DXT5", 0, [0; 4]);
        file.extend_from_slice(&[255, 0]); // alpha ends: white, black
        file.extend_from_slice(&[0u8; 6]); // every index 0: white
        file.extend_from_slice(&0xf800u16.to_le_bytes());
        file.extend_from_slice(&0xf800u16.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        let out = read(&file).unwrap();
        assert_eq!(&out.rgba[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn dxt5_alpha_reads_its_index_bits() {
        // a0 = 255, a1 = 0: with a0 > a1, index 2 is (6*255 + 1*0)/7 = 218.
        let mut file = header(4, 4, b"DXT5", 0, [0; 4]);
        file.extend_from_slice(&[255, 0]);
        let mut bits = 0u64;
        for i in 0..16 {
            bits |= 2u64 << (i * 3);
        }
        file.extend_from_slice(&bits.to_le_bytes()[..6]);
        file.extend_from_slice(&0xf800u16.to_le_bytes());
        file.extend_from_slice(&0xf800u16.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        let out = read(&file).unwrap();
        assert_eq!(out.rgba[3], 218);
    }

    /// A cubemap stores one face's whole mip chain before the next face
    /// begins, so the second face only lands right when that chain is
    /// skipped.
    #[test]
    fn a_cubemaps_faces_are_read_one_after_another() {
        let mut file = header(4, 4, b"DXT1", 0, [0; 4]);
        file[28..32].copy_from_slice(&2u32.to_le_bytes()); // two mips
        file[112..116].copy_from_slice(&0xfe00u32.to_le_bytes()); // six faces
        let store = |file: &mut Vec<u8>, colour: u16| {
            for _ in 0..2 {
                file.extend_from_slice(&colour.to_le_bytes());
                file.extend_from_slice(&colour.to_le_bytes());
                file.extend_from_slice(&0u32.to_le_bytes());
            }
        };
        store(&mut file, 0xf800); // face 0: red
        store(&mut file, 0x001f); // face 1: blue
        assert_eq!(faces(&file).unwrap(), 6);
        assert_eq!(&read_face(&file, 0).unwrap().rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&read_face(&file, 1).unwrap().rgba[0..4], &[0, 0, 255, 255]);
        assert_eq!(read(&file).unwrap().rgba, read_face(&file, 0).unwrap().rgba);
        assert!(read_face(&file, 6).is_err(), "there is no seventh face");
    }

    #[test]
    fn a_plain_dds_has_one_face() {
        let file = header(
            1,
            1,
            &[0; 4],
            32,
            [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000],
        );
        assert_eq!(faces(&file).unwrap(), 1);
        assert!(read_face(&file, 1).is_err());
    }

    #[test]
    fn an_uncompressed_bgra_pixel_maps_through_its_masks() {
        let masks = [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000];
        let mut file = header(1, 1, &[0; 4], 32, masks);
        file.extend_from_slice(&[10, 20, 30, 255]); // B, G, R, A
        assert_eq!(read(&file).unwrap().rgba, vec![30, 20, 10, 255]);
    }

    #[test]
    fn a_format_it_cannot_read_says_so() {
        let file = header(4, 4, b"XYZW", 0, [0; 4]);
        let error = read(&file).unwrap_err();
        assert!(error.contains("XYZW"), "{error}");
    }

    #[test]
    fn short_data_is_an_error_not_a_panic() {
        let mut file = header(64, 64, b"DXT1", 0, [0; 4]);
        file.extend_from_slice(&[0; 8]);
        assert!(read(&file).is_err());
        assert!(read(b"nope").is_err());
    }

    #[test]
    fn a_size_is_read_without_decoding() {
        let mut file = header(64, 32, b"DXT1", 0, [0; 4]);
        file.extend_from_slice(&[0; 8]);
        assert_eq!(size(&file).unwrap(), (64, 32));
        assert!(size(b"nope").is_err());
        assert!(size(&header(0, 32, b"DXT1", 0, [0; 4])).is_err());
    }

    #[test]
    fn a_cap_halves_until_each_side_fits() {
        assert_eq!(capped_size(4096, 2048, 512), (512, 256));
        assert_eq!(capped_size(300, 200, 512), (300, 200));
        assert_eq!(capped_size(1024, 1, 512), (512, 1));
        assert_eq!(capped_size(0, 0, 512), (1, 1));

        // 4×4 of one value halves to 2×2 of the same value.
        let flat = Decoded::new(4, 4, [40, 80, 120, 255].repeat(16));
        let out = capped(&flat, 2);
        assert_eq!((out.width, out.height), (2, 2));
        assert_eq!(out.rgba, [40, 80, 120, 255].repeat(4));

        // A mean: two dark and two bright pixels become their average.
        let mixed = Decoded::new(
            2,
            2,
            vec![0, 0, 0, 255, 100, 0, 0, 255, 0, 0, 0, 255, 200, 0, 0, 255],
        );
        let out = capped(&mixed, 1);
        assert_eq!((out.width, out.height), (1, 1));
        assert_eq!(out.rgba[0], 75);

        // Within the cap is untouched.
        assert_eq!(capped(&mixed, 2), mixed);
        // A head keeps more detail than a prop.
        assert_eq!(capped_size(4096, 4096, 1024), (1024, 1024));
        assert_eq!(capped_size(4096, 4096, MAX_SIDE), (512, 512));
    }

    #[test]
    fn a_spent_budget_shrinks_a_texture_rather_than_dropping_it() {
        let texture = Decoded::new(4, 4, [10, 20, 30, 255].repeat(16));
        // Room for four texels: one halving is enough.
        let fitted = shrink_to_fit(&texture, 0, 4);
        assert_eq!((fitted.width, fitted.height), (2, 2));
        assert_eq!(fitted.rgba.len(), 16);

        // Room for two: halve again.
        let fitted = shrink_to_fit(&texture, 0, 2);
        assert_eq!((fitted.width, fitted.height), (1, 1));

        // No room at all leaves one texel, never nothing.
        let fitted = shrink_to_fit(&texture, 64, 64);
        assert_eq!((fitted.width, fitted.height), (1, 1));
        assert_eq!(fitted.rgba.len(), 4);

        // A budget with room for it changes nothing.
        assert_eq!(shrink_to_fit(&texture, 0, 64), texture);
    }

    fn pixel(rgba: [u8; 4]) -> Decoded {
        Decoded::new(1, 1, rgba.to_vec())
    }

    #[test]
    fn a_gloss_map_becomes_roughness() {
        let matte = roughness_from_gloss(&pixel([0, 0, 0, 255]));
        assert_eq!(matte.rgba, vec![0, 255, 0, 255], "no gloss is rough");
        let polished = roughness_from_gloss(&pixel([255, 0, 0, 255]));
        assert_eq!(polished.rgba, vec![255, 0, 0, 255], "full gloss is smooth");
    }

    #[test]
    fn opacity_comes_from_the_rotation_maps_red() {
        let diffuse = Decoded::new(2, 1, vec![10, 20, 30, 255, 40, 50, 60, 255]);
        let opacity = Decoded::new(2, 1, vec![0, 9, 9, 255, 255, 9, 9, 255]);
        let out = with_opacity(&diffuse, &opacity).unwrap();
        assert_eq!(&out.rgba[..4], &[10, 20, 30, 255], "red 0 stays opaque");
        assert_eq!(&out.rgba[4..], &[40, 50, 60, 0], "red 255 sees through");

        let half = pixel([0, 0, 0, 255]);
        let resampled = with_opacity(&diffuse, &half).unwrap();
        assert_eq!((resampled.width, resampled.height), (2, 1));
        assert_eq!(&resampled.rgba[..4], &[10, 20, 30, 255]);
        assert_eq!(&resampled.rgba[4..], &[40, 50, 60, 255]);

        let half_transparent = pixel([255, 0, 0, 255]);
        let resampled_clear = with_opacity(&diffuse, &half_transparent).unwrap();
        assert_eq!(resampled_clear.rgba[3], 0);
        assert_eq!(resampled_clear.rgba[7], 0);

        // Upsampling a 2x1 opacity mask onto a 4x1 diffuse interpolates across UV.
        let wide = Decoded::new(4, 1, [10, 20, 30, 255].repeat(4));
        let wide_out = with_opacity(&wide, &opacity).unwrap();
        assert_eq!(wide_out.rgba[3], 255, "left edge stays opaque");
        assert!(wide_out.rgba[7] < 255 && wide_out.rgba[7] > 128);
        assert!(wide_out.rgba[11] > 0 && wide_out.rgba[11] < 128);
        assert_eq!(wide_out.rgba[15], 0, "right edge sees through");
    }

    /// Every block of a made-up rotation map, whose ends and codes take every
    /// kind of value, against the same map decoded and unpacked.
    #[test]
    fn a_normal_map_made_from_blocks_has_the_pixels_of_the_decoded_one() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u32
        };
        // 64, 32, 16, 8, 4, 2 and 1 texels a side.
        let blocks = 256 + 64 + 16 + 4 + 1 + 1 + 1;
        let mut file = header(64, 64, b"DXT5", 0, [0; 4]);
        file[28..32].copy_from_slice(&7u32.to_le_bytes());
        for i in 0..blocks {
            // Gentle slopes, flat blocks, and ends anywhere in the range.
            let (near, far) = match i % 4 {
                0 => (32, 32),
                1 => (28 + random() % 8, 28 + random() % 8),
                2 => (random() % 64, random() % 64),
                _ => (
                    [0, 63][random() as usize % 2],
                    [0, 63][random() as usize % 2],
                ),
            };
            file.extend_from_slice(&random().to_le_bytes());
            file.extend_from_slice(&random().to_le_bytes());
            for green in [near, far] {
                let colour = (random() & 0xf81f) as u16 | (green as u16) << 5;
                file.extend_from_slice(&colour.to_le_bytes());
            }
            file.extend_from_slice(&random().to_le_bytes());
        }

        let packed = read_gpu(&file, None).unwrap();
        let made = normal_blocks(&packed).unwrap();
        assert_eq!(made.format, GpuFormat::Bc5);
        assert_eq!((made.width, made.height, made.mip_count), (64, 64, 7));
        let mut bc5 = header(64, 64, b"ATI2", 0, [0; 4]);
        bc5[28..32].copy_from_slice(&7u32.to_le_bytes());
        bc5.extend_from_slice(&made.data);

        let pixels = |map: &Decoded| map.mip_chain_bytes().0;
        let was = pixels(&unpacked_normal(&read(&file).unwrap()));
        let now = pixels(&read(&bc5).unwrap());
        assert_eq!(was.len(), now.len());
        for (was, now) in was.chunks_exact(4).zip(now.chunks_exact(4)) {
            assert_eq!(was[0], now[0], "x is copied");
        }
        // The pixels are in rows, so the blocks of the top level are put
        // together again to know how far apart the ends of each one are.
        for block in 0..256 {
            let (left, top) = (block % 16 * 4, block / 16 * 4);
            let y = |map: &[u8]| -> Vec<i32> {
                (0..16)
                    .map(|i| ((top + i / 4) * 64 + left + i % 4) * 4 + 1)
                    .map(|at| i32::from(map[at]))
                    .collect()
            };
            let colours = &packed.data[block * 16 + 8..];
            let green = |at: usize| {
                i32::from(expand565(u16::from_le_bytes([colours[at], colours[at + 1]]))[1])
            };
            let (near, far) = (green(0), green(2));
            let apart = (near - far).abs();
            // Only ends that are nearly the whole range apart lose accuracy.
            let (high, low) = (near.max(far), near.min(far));
            let room = 255 - low > apart * 7 / 6 || high > apart * 7 / 6;
            let most = if room { 1 } else { 1 + apart / 20 };
            for (was, now) in y(&was).into_iter().zip(y(&now)) {
                assert!(
                    (was - now).abs() <= most,
                    "{was} became {now}, {near} to {far}"
                );
            }
        }
    }

    #[test]
    fn a_normal_map_that_needs_its_pixels_is_not_made_from_blocks() {
        let map = |format: GpuFormat, side: u32, mip_count: u32| GpuTexture {
            width: side,
            height: side,
            mip_count,
            format,
            data: vec![0; 64],
        };
        assert!(normal_blocks(&map(GpuFormat::Bc3, 8, 4)).is_some());
        assert!(normal_blocks(&map(GpuFormat::Bc3, 4, 1)).is_some());
        // Its smaller levels have to be made.
        assert!(normal_blocks(&map(GpuFormat::Bc3, 8, 1)).is_none());
        // It has no x where the game keeps it.
        assert!(normal_blocks(&map(GpuFormat::Bc1, 8, 4)).is_none());
    }

    #[test]
    fn read_mip_decodes_authored_mip_1_directly() {
        let mut file = header(8, 8, b"DXT1", 0, [0; 4]);
        file[28..32].copy_from_slice(&2u32.to_le_bytes()); // 2 mips: 8x8, 4x4
        // Mip 0 (8x8 = 4 blocks): solid red (0xf800)
        for _ in 0..4 {
            file.extend_from_slice(&0xf800u16.to_le_bytes());
            file.extend_from_slice(&0xf800u16.to_le_bytes());
            file.extend_from_slice(&0u32.to_le_bytes());
        }
        // Mip 1 (4x4 = 1 block): solid blue (0x001f)
        file.extend_from_slice(&0x001fu16.to_le_bytes());
        file.extend_from_slice(&0x001fu16.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());

        let mip0 = read(&file).unwrap();
        assert_eq!((mip0.width, mip0.height), (8, 8));
        assert_eq!(&mip0.rgba[0..4], &[255, 0, 0, 255]);

        let mip1 = read_mip(&file, 1).unwrap();
        assert_eq!((mip1.width, mip1.height), (4, 4));
        assert_eq!(&mip1.rgba[0..4], &[0, 0, 255, 255]);

        let mip1_capped = read_mip_capped(&file, 1, 1024).unwrap();
        assert_eq!((mip1_capped.width, mip1_capped.height), (4, 4));
        assert_eq!(&mip1_capped.rgba[0..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn a_format_is_named_without_decoding() {
        let dxt1 = header(4, 4, b"DXT1", 0, [0; 4]);
        assert_eq!(format(&dxt1).unwrap(), "DXT1");
        let ati2 = header(4, 4, b"ATI2", 0, [0; 4]);
        assert_eq!(format(&ati2).unwrap(), "ATI2");
        let plain = header(1, 1, &[0; 4], 32, [0; 4]);
        assert_eq!(format(&plain).unwrap(), "uncompressed 32-bit");
        assert!(format(b"nope").is_err());

        let mut dx10 = header(4, 4, b"DX10", 0, [0; 4]);
        dx10.extend_from_slice(&71u32.to_le_bytes());
        dx10.extend_from_slice(&[0; 20]);
        assert_eq!(format(&dx10).unwrap(), "DXGI 71 (BC1/DXT1)");
    }

    #[test]
    fn a_budget_on_sizes_matches_the_real_shrink() {
        let texture = Decoded::new(8, 4, [10, 20, 30, 255].repeat(32));
        for budget in [0usize, 1, 2, 4, 8, 16, 31, 32, 64] {
            let fitted = shrink_to_fit(&texture, 0, budget);
            assert_eq!(
                fit_size(texture.width, texture.height, 0, budget),
                (fitted.width, fitted.height),
                "budget {budget}"
            );
        }
        // A texture already inside the budget keeps its size, and no room
        // at all still leaves one texel.
        assert_eq!(fit_size(8, 4, 0, 32), (8, 4));
        assert_eq!(fit_size(8, 4, 32, 32), (1, 1));
    }

    #[test]
    fn a_packed_normal_map_becomes_tangent_space_rgb() {
        // x in alpha, y in green (down), blue the glow, red the opacity.
        let flat = unpacked_normal(&pixel([0, 128, 200, 128]));
        assert!(
            (i32::from(flat.rgba[0]) - 128).abs() <= 1
                && (i32::from(flat.rgba[1]) - 128).abs() <= 1,
            "no turn: {flat:?}"
        );
        assert_eq!(flat.rgba[2], 255, "a flat normal points straight out");

        // Alpha full is x = 1, so z falls to zero and green stays flat.
        let sideways = unpacked_normal(&pixel([0, 128, 0, 255]));
        assert_eq!(sideways.rgba[0], 255);
        assert_eq!(sideways.rgba[2], 128);

        // Green 0 is the game's down, flipped to up for the renderer.
        let up = unpacked_normal(&pixel([0, 0, 0, 128]));
        assert_eq!(up.rgba[1], 255);
    }

    #[test]
    fn every_packed_normal_unpacks_as_the_formula_says() {
        let pairs = (0..=255).flat_map(|y| (0..=255).map(move |x| [7, y, 9, x]));
        let packed = Decoded::new(256, 256, pairs.flatten().collect());
        let made = unpacked_normal(&packed);
        let texels = made.rgba.as_chunks::<4>().0.iter();
        for (texel, [_, green, _, alpha]) in texels.zip(packed.rgba.as_chunks::<4>().0) {
            let x = f32::from(*alpha) / 127.5 - 1.0;
            let y = -(f32::from(*green) / 127.5 - 1.0);
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            let byte = |value: f32| ((value * 0.5 + 0.5) * 255.0).round() as u8;
            assert_eq!(*texel, [byte(x), byte(y), byte(z), 255], "{alpha}, {green}");
        }
    }

    #[test]
    fn metallic_roughness_uses_alpha_gloss_and_reflection_metal() {
        let map = Decoded::new(
            2,
            1,
            // Pixel 0: bright specular + high alpha gloss; pixel 1: dark matte.
            vec![200, 200, 200, 240, 10, 10, 10, 10],
        );
        let reflective = metallic_roughness_from_gloss(&map, true, 1.0);
        // Glossy pixel has lower roughness (G) and higher metallic (B) than matte pixel.
        assert!(reflective.rgba[1] < reflective.rgba[5], "{reflective:?}");
        assert!(reflective.rgba[2] > 150, "{reflective:?}");
        assert_eq!(reflective.rgba[6], 0);

        let dielectric = metallic_roughness_from_gloss(&map, false, 1.0);
        assert_eq!(dielectric.rgba[2], 0);
        assert_eq!(dielectric.rgba[6], 0);
    }

    #[test]
    fn emissive_mask_reads_rotation_blue_channel() {
        let diffuse = Decoded::new(2, 1, vec![100, 200, 255, 255, 100, 200, 255, 255]);
        let dark = Decoded::new(2, 1, vec![0, 128, 0, 128, 0, 128, 0, 128]);
        assert!(emissive_from_mask(&diffuse, &dark).is_none());

        let masked = Decoded::new(2, 1, vec![0, 128, 255, 128, 0, 128, 0, 128]);
        let out = emissive_from_mask(&diffuse, &masked).unwrap();
        assert_eq!(&out.rgba[0..4], &[100, 200, 255, 255]);
        assert_eq!(&out.rgba[4..8], &[0, 0, 0, 255]);
    }

    #[test]
    fn volume_dds_reads_cubic_3d_lut_voxels() {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&2u32.to_le_bytes()); // height
        bytes[16..20].copy_from_slice(&2u32.to_le_bytes()); // width
        bytes[24..28].copy_from_slice(&2u32.to_le_bytes()); // depth
        bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
        bytes[88..92].copy_from_slice(&32u32.to_le_bytes());
        for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
            .iter()
            .enumerate()
        {
            bytes[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
        }
        bytes[112..116].copy_from_slice(&0x20_0000u32.to_le_bytes()); // DDSCAPS2_VOLUME
        // 8 voxels stored BGRA: (x, y, z) -> R=x*255, G=y*255, B=z*255.
        for z in 0..2u8 {
            for y in 0..2u8 {
                for x in 0..2u8 {
                    bytes.extend_from_slice(&[z * 255, y * 255, x * 255, 255]);
                }
            }
        }
        let vol = read_volume(&bytes).unwrap();
        assert_eq!((vol.width, vol.height, vol.depth), (2, 2, 2));
        assert_eq!(&vol.rgba[0..4], &[0, 0, 0, 255]);
        assert_eq!(&vol.rgba[4..8], &[255, 0, 0, 255]); // (1,0,0) -> Red
        assert_eq!(&vol.rgba[16..20], &[0, 0, 255, 255]); // (0,0,1) -> Blue
        assert_eq!(&vol.rgba[28..32], &[255, 255, 255, 255]); // (1,1,1) -> White
    }

    #[test]
    fn read_gpu_slices_bc1_mip_chain_without_decoding() {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&16u32.to_le_bytes()); // height
        bytes[16..20].copy_from_slice(&16u32.to_le_bytes()); // width
        bytes[28..32].copy_from_slice(&3u32.to_le_bytes()); // 3 mips: 16x16, 8x8, 4x4
        bytes[84..88].copy_from_slice(b"DXT1");
        // Mip 0: 4x4 blocks = 16 * 8 = 128 bytes
        bytes.extend(vec![0x11u8; 128]);
        // Mip 1: 2x2 blocks = 4 * 8 = 32 bytes
        bytes.extend(vec![0x22u8; 32]);
        // Mip 2: 1x1 block = 8 bytes
        bytes.extend(vec![0x33u8; 8]);

        let full = read_gpu(&bytes, None).unwrap();
        assert_eq!((full.width, full.height, full.mip_count), (16, 16, 3));
        assert_eq!(full.format, GpuFormat::Bc1);
        assert_eq!(full.data.len(), 128 + 32 + 8);
        assert_eq!(full.data[0], 0x11);

        let capped = read_gpu(&bytes, Some(8)).unwrap();
        assert_eq!((capped.width, capped.height, capped.mip_count), (8, 8, 2));
        assert_eq!(capped.data.len(), 32 + 8);
        assert_eq!(capped.data[0], 0x22);
    }

    #[test]
    fn read_gpu_supports_bc2_bc4_and_bc7_headers() {
        // BC2 (DXT3 FourCC): 16 bytes per 4x4 block, 2 mips (8x8 = 64B, 4x4 = 16B).
        let mut bc2 = header(8, 8, b"DXT3", 0, [0; 4]);
        bc2[28..32].copy_from_slice(&2u32.to_le_bytes());
        bc2.extend(vec![0xA1u8; 64]);
        bc2.extend(vec![0xA2u8; 16]);
        let g2 = read_gpu(&bc2, None).expect("BC2 DXT3");
        assert_eq!(g2.format, GpuFormat::Bc2);
        assert_eq!((g2.width, g2.height, g2.mip_count), (8, 8, 2));
        assert_eq!(g2.data.len(), 80);
        let g2_cap = read_gpu(&bc2, Some(4)).expect("BC2 capped");
        assert_eq!((g2_cap.width, g2_cap.height, g2_cap.mip_count), (4, 4, 1));
        assert_eq!(g2_cap.data[0], 0xA2);

        // BC2 via DXGI 74 (BC2_UNORM) and 75 (BC2_UNORM_SRGB).
        for dxgi in [74u32, 75u32] {
            let mut f = dx10_header(4, 4, dxgi);
            f.extend(vec![0x22u8; 16]);
            let g = read_gpu(&f, None).expect("BC2 DXGI");
            assert_eq!(g.format, GpuFormat::Bc2);
            assert_eq!(g.data.len(), 16);
        }

        // BC4 via ATI1, BC4U FourCC and DXGI 80 (BC4_UNORM): 8 bytes per 4x4 block.
        for fourcc in [b"ATI1", b"BC4U"] {
            let mut f = header(8, 8, fourcc, 0, [0; 4]);
            f[28..32].copy_from_slice(&2u32.to_le_bytes());
            f.extend(vec![0xB1u8; 32]);
            f.extend(vec![0xB2u8; 8]);
            let g = read_gpu(&f, None).expect("BC4 FourCC");
            assert_eq!(g.format, GpuFormat::Bc4);
            assert_eq!((g.width, g.height, g.mip_count), (8, 8, 2));
            assert_eq!(g.data.len(), 40);
            let gc = read_gpu(&f, Some(4)).expect("BC4 capped");
            assert_eq!(gc.data[0], 0xB2);
        }
        let mut bc4_dxgi = dx10_header(4, 4, 80);
        bc4_dxgi.extend(vec![0x44u8; 8]);
        assert_eq!(read_gpu(&bc4_dxgi, None).unwrap().format, GpuFormat::Bc4);

        // BC7 via DXGI 98 (BC7_UNORM) and 99 (BC7_UNORM_SRGB): 16 bytes per 4x4 block.
        for dxgi in [98u32, 99u32] {
            let mut f = dx10_header(8, 8, dxgi);
            f[28..32].copy_from_slice(&2u32.to_le_bytes());
            f.extend(vec![0x71u8; 64]);
            f.extend(vec![0x72u8; 16]);
            let g = read_gpu(&f, None).expect("BC7 DXGI");
            assert_eq!(g.format, GpuFormat::Bc7);
            assert_eq!((g.width, g.height, g.mip_count), (8, 8, 2));
            assert_eq!(g.data.len(), 80);
            let gc = read_gpu(&f, Some(4)).expect("BC7 capped");
            assert_eq!((gc.width, gc.height, gc.mip_count), (4, 4, 1));
            assert_eq!(gc.data[0], 0x72);
        }
    }

    fn dx10_header(width: u32, height: u32, dxgi_format: u32) -> Vec<u8> {
        let mut h = header(width, height, b"DX10", 0, [0; 4]);
        h.extend_from_slice(&dxgi_format.to_le_bytes());
        h.extend_from_slice(&3u32.to_le_bytes()); // D3D10_RESOURCE_DIMENSION_TEXTURE2D
        h.extend_from_slice(&0u32.to_le_bytes()); // miscFlag
        h.extend_from_slice(&1u32.to_le_bytes()); // arraySize
        h.extend_from_slice(&0u32.to_le_bytes()); // miscFlags2
        h
    }

    fn pack_bc7_bits(bits: &[(u32, usize)]) -> [u8; 16] {
        let mut out = [0u8; 16];
        let mut pos = 0usize;
        for &(val, count) in bits {
            for i in 0..count {
                if ((val >> i) & 1) != 0 {
                    out[pos >> 3] |= 1 << (pos & 7);
                }
                pos += 1;
            }
        }
        assert_eq!(pos, 128, "BC7 block must be exactly 128 bits");
        out
    }

    #[test]
    fn bc2_dxt3_decodes_explicit_4bit_alpha_and_color() {
        let mut file = header(4, 4, b"DXT3", 0, [0; 4]);
        // Pixel 0 alpha = 0x0 (0), pixel 1 alpha = 0x8 (136), pixel 2 alpha = 0xf (255).
        let alpha_bits: u64 = (0x8 << 4) | (0xf << 8);
        file.extend_from_slice(&alpha_bits.to_le_bytes());
        // c0 = green (0x07e0), c1 = blue (0x001f); pixel 0 = c0, pixel 1 = c1, pixel 2 = 2/3 c0 + 1/3 c1
        file.extend_from_slice(&0x07e0u16.to_le_bytes());
        file.extend_from_slice(&0x001fu16.to_le_bytes());
        let color_bits: u32 = (1 << 2) | (2 << 4);
        file.extend_from_slice(&color_bits.to_le_bytes());

        let out = read(&file).unwrap();
        assert_eq!(&out.rgba[0..4], &[0, 255, 0, 0]);
        assert_eq!(&out.rgba[4..8], &[0, 0, 255, 136]);
        assert_eq!(&out.rgba[8..12], &[0, 170, 85, 255]);
    }

    #[test]
    fn bc4_ati1_decodes_unsigned_and_signed_single_channel() {
        let mut file = header(4, 4, b"ATI1", 0, [0; 4]);
        // a0 = 200, a1 = 60 -> index 0 = 200, index 1 = 60, index 2 = (6*200 + 60)/7 = 180
        file.extend_from_slice(&[200, 60]);
        let bits: u64 = (1 << 3) | (2 << 6);
        file.extend_from_slice(&bits.to_le_bytes()[..6]);
        let out = read(&file).unwrap();
        assert_eq!(&out.rgba[0..4], &[200, 200, 200, 255]);
        assert_eq!(&out.rgba[4..8], &[60, 60, 60, 255]);
        assert_eq!(&out.rgba[8..12], &[180, 180, 180, 255]);

        // Signed BC4S: s0 = 127 (+1.0 -> 255), s1 = -127 (-1.0 -> 0)
        let mut signed = header(4, 4, b"BC4S", 0, [0; 4]);
        signed.extend_from_slice(&[127u8, (-127i8) as u8]);
        let sbits: u64 = 1 << 3;
        signed.extend_from_slice(&sbits.to_le_bytes()[..6]);
        let sout = read(&signed).unwrap();
        assert_eq!(&sout.rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(&sout.rgba[4..8], &[0, 0, 0, 255]);
    }

    #[test]
    fn bc5_ati2_decodes_two_independent_channels() {
        let mut file = header(4, 4, b"ATI2", 0, [0; 4]);
        // Red channel: 240 for pixel 0, 30 for pixel 1
        file.extend_from_slice(&[240, 30]);
        let rbits: u64 = 1 << 3;
        file.extend_from_slice(&rbits.to_le_bytes()[..6]);
        // Green channel: 128 for pixel 0, 255 for pixel 1
        file.extend_from_slice(&[128, 255]);
        let gbits: u64 = 1 << 3;
        file.extend_from_slice(&gbits.to_le_bytes()[..6]);

        let out = read(&file).unwrap();
        assert_eq!(&out.rgba[0..4], &[240, 128, 0, 255]);
        assert_eq!(&out.rgba[4..8], &[30, 255, 0, 255]);
    }

    #[test]
    #[allow(clippy::vec_init_then_push)]
    fn bc7_decodes_mode6_and_mode4_blocks() {
        // Mode 6: 7-bit mode prefix (0b1000000), 1 subset, 7-bit RGBA, 2 endpoint P-bits, 4-bit indices.
        // Endpoints: e0 = (200, 100, 50, 255) -> (100, 50, 25, 127) with p0=0/1;
        // use e0 = (254, 0, 128, 254) (p0=0 -> 127, 0, 64, 127) and e1 = (1, 255, 129, 1) (p1=1 -> 0, 127, 64, 0)
        let mut bits = Vec::new();
        bits.push((1 << 6, 7)); // mode 6
        bits.push((127, 7)); // R0 -> (127<<1)|0 = 254
        bits.push((0, 7)); // R1 -> (0<<1)|1 = 1
        bits.push((0, 7)); // G0 -> 0
        bits.push((127, 7)); // G1 -> 255
        bits.push((64, 7)); // B0 -> 128
        bits.push((64, 7)); // B1 -> 129
        bits.push((127, 7)); // A0 -> 254
        bits.push((0, 7)); // A1 -> 1
        bits.push((0, 1)); // P0
        bits.push((1, 1)); // P1
        // Texel 0 (anchor): 3-bit index 0 (e0)
        bits.push((0, 3));
        // Texel 1: 4-bit index 15 (e1)
        bits.push((15, 4));
        // Texels 2..16: index 0
        for _ in 2..16 {
            bits.push((0, 4));
        }
        let mut file = dx10_header(4, 4, 98);
        file.extend_from_slice(&pack_bc7_bits(&bits));
        let out = read(&file).unwrap();
        assert_eq!(&out.rgba[0..4], &[254, 0, 128, 254]);
        assert_eq!(&out.rgba[4..8], &[1, 255, 129, 1]);

        // Mode 4 with rotation = 1 (swap R and A) and isb = 0.
        let mut m4 = Vec::new();
        m4.push((1 << 4, 5)); // mode 4
        m4.push((1, 2)); // rotation = 1 (swap R <-> A)
        m4.push((0, 1)); // index_sel = 0
        // 5-bit R0=0, R1=31; G0=16, G1=16; B0=0, B1=0; 6-bit A0=63, A1=0
        m4.push((0, 5));
        m4.push((31, 5));
        m4.push((16, 5));
        m4.push((16, 5));
        m4.push((0, 5));
        m4.push((0, 5));
        m4.push((63, 6));
        m4.push((0, 6));
        // Primary 2-bit indices (anchor texel 0 has 1 bit): all 0 (e0)
        m4.push((0, 1));
        for _ in 1..16 {
            m4.push((0, 2));
        }
        // Secondary 3-bit indices (anchor texel 0 has 2 bits): all 0 (e0)
        m4.push((0, 2));
        for _ in 1..16 {
            m4.push((0, 3));
        }
        let mut file4 = dx10_header(4, 4, 98);
        file4.extend_from_slice(&pack_bc7_bits(&m4));
        let out4 = read(&file4).unwrap();
        // Before swap: R=0, G=132, B=0, A=255. After rot=1 swap R<->A: R=255, G=132, B=0, A=0.
        assert_eq!(&out4.rgba[0..4], &[255, 132, 0, 0]);
    }

    #[test]
    fn uncompressed_8_16_and_24_bit_formats_decode_accurately() {
        // 8-bit luminance (L8)
        let mut l8 = header(2, 1, &[0; 4], 8, [0xff, 0, 0, 0]);
        l8[80..84].copy_from_slice(&0x20000u32.to_le_bytes()); // DDPF_LUMINANCE
        l8.extend_from_slice(&[64, 200]);
        let l8_out = read(&l8).unwrap();
        assert_eq!(l8_out.rgba, vec![64, 64, 64, 255, 200, 200, 200, 255]);

        // 8-bit alpha-only (A8)
        let mut a8 = header(1, 1, &[0; 4], 8, [0, 0, 0, 0xff]);
        a8[80..84].copy_from_slice(&0x2u32.to_le_bytes()); // DDPF_ALPHA
        a8.push(128);
        assert_eq!(read(&a8).unwrap().rgba, vec![255, 255, 255, 128]);

        // 16-bit R5G6B5: pure red (0xf800), pure green (0x07e0), pure blue (0x001f)
        let mut rgb565 = header(3, 1, &[0; 4], 16, [0xf800, 0x07e0, 0x001f, 0]);
        rgb565.extend_from_slice(&0xf800u16.to_le_bytes());
        rgb565.extend_from_slice(&0x07e0u16.to_le_bytes());
        rgb565.extend_from_slice(&0x001fu16.to_le_bytes());
        assert_eq!(
            read(&rgb565).unwrap().rgba,
            vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]
        );

        // 16-bit A4R4G4B4
        let mut argb4444 = header(1, 1, &[0; 4], 16, [0x0f00, 0x00f0, 0x000f, 0xf000]);
        argb4444.extend_from_slice(&0x8f04u16.to_le_bytes());
        assert_eq!(read(&argb4444).unwrap().rgba, vec![255, 0, 68, 136]);

        // 24-bit BGR888
        let mut bgr24 = header(
            1,
            1,
            &[0; 4],
            24,
            [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0],
        );
        bgr24.extend_from_slice(&[10, 20, 30]); // B, G, R
        assert_eq!(read(&bgr24).unwrap().rgba, vec![30, 20, 10, 255]);
    }

    #[test]
    fn authored_mip_chains_are_preserved_on_decode_and_unpack() {
        let mut file = header(8, 8, b"DXT5", 0, [0; 4]);
        file[28..32].copy_from_slice(&3u32.to_le_bytes()); // 3 mips: 8x8, 4x4, 2x2
        let push_dxt5 = |buf: &mut Vec<u8>, blocks: usize, alpha: u8, c565: u16| {
            for _ in 0..blocks {
                buf.extend_from_slice(&[alpha, alpha, 0, 0, 0, 0, 0, 0]);
                buf.extend_from_slice(&c565.to_le_bytes());
                buf.extend_from_slice(&c565.to_le_bytes());
                buf.extend_from_slice(&0u32.to_le_bytes());
            }
        };
        push_dxt5(&mut file, 4, 128, 0x0400); // mip 0 (8x8): alpha=128, g=130
        push_dxt5(&mut file, 1, 255, 0x0400); // mip 1 (4x4): alpha=255
        push_dxt5(&mut file, 1, 0, 0x0400); // mip 2 (2x2): alpha=0

        let decoded = read(&file).unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 8));
        assert_eq!(decoded.mip_count(), 3);
        assert_eq!(decoded.mips.len(), 2);
        assert_eq!(decoded.mips[0].len(), 4 * 4 * 4);
        assert_eq!(decoded.mips[1].len(), 2 * 2 * 4);
        assert_eq!(decoded.rgba[3], 128);
        assert_eq!(decoded.mips[0][3], 255);
        assert_eq!(decoded.mips[1][3], 0);

        // Capping to 4x4 steps into authored mip 1 and keeps mip 2.
        let capped_4 = capped(&decoded, 4);
        assert_eq!((capped_4.width, capped_4.height), (4, 4));
        assert_eq!(capped_4.mip_count(), 2);
        assert_eq!(capped_4.rgba[3], 255);
        assert_eq!(capped_4.mips[0][3], 0);

        // Unpacking normals preserves the authored mip chain.
        let unpacked = unpacked_normal(&decoded);
        assert_eq!(unpacked.mip_count(), 3);
        assert_eq!(unpacked.mips[0][0], 255); // mip 1 alpha=255 -> nx=+1 -> 255
        assert_eq!(unpacked.mips[1][0], 0); // mip 2 alpha=0 -> nx=-1 -> 0
    }

    #[test]
    fn mip_tail_and_has_higher_mips_detect_promotable_levels() {
        let mut file = header(8, 8, b"DXT5", 0, [0; 4]);
        file[28..32].copy_from_slice(&2u32.to_le_bytes()); // 2 mips: 8x8, 4x4
        file.extend_from_slice(&[0u8; 4 * 16 + 16]);

        assert!(has_higher_mips(&file, 4, Some(8)));
        assert!(!has_higher_mips(&file, 8, Some(8)));

        let tail = mip_tail(&file, 4).unwrap();
        assert_eq!((tail.width, tail.height), (4, 4));
        assert_eq!(tail.mip_count, 1);
        assert_eq!(tail.data.len(), 16);
    }
}
