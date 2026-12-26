//! Scaleform `img://` URL parsing, resizing, and DDS/TGA/PVR decoding.

use super::Image;
#[cfg(test)]
use super::profiles::parse_default_profiles_xml;
#[cfg(test)]
use super::strings::translate_with;

/// Default dimensions (in pixels) for `img://` URLs that omit `:<w>,<h>`.
pub const DEFAULT_IMAGE_SIZE: (u32, u32) = (52, 52);

/// Built-in Scaleform render target default dimensions when `:<w>,<h>` is
/// omitted from the `img://` URL.
pub fn builtin_rtt_default_size(normalized_path: &str) -> Option<(u32, u32)> {
    match normalized_path {
        "rtt_worldmap" => Some((1024, 1024)),
        "rtt_smallmap" | "rtt_minimap" => Some((256, 256)),
        _ => None,
    }
}

/// Parsed `img://<path>[:<width>,<height>]` address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedImageAddress {
    /// Normalized lowercase path with forward slashes and no leading `/`.
    pub path: String,
    /// Explicit dimensions supplied by `:<width>,<height>`, when valid.
    pub explicit_size: Option<(u32, u32)>,
    /// Effective Scaleform target dimensions (explicit size, built-in RTT
    /// default size, or [`DEFAULT_IMAGE_SIZE`]).
    pub target_size: (u32, u32),
    /// Whether the path resolves as a dynamic engine render target (`rtt_*`).
    pub is_render_target: bool,
}

pub(crate) fn normalize_image_key(address: &str) -> String {
    let rest = address.strip_prefix("img://").unwrap_or(address);
    let base = match rest.rsplit_once(':') {
        Some((path, size)) if size.contains(',') => path,
        _ => rest,
    };
    let trimmed = base
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase();
    format!("img://{trimmed}")
}

/// Parse an `img://<path>[:<width>,<height>]` URL into its normalized path,
/// optional explicit size, Scaleform target size, and render-target flag.
pub fn resolve_image_address(address: &str) -> Option<ParsedImageAddress> {
    let rest = address.strip_prefix("img://")?;
    let (raw_path, explicit_size) = match rest.rsplit_once(':') {
        Some((path, size)) if size.contains(',') => {
            let (w, h) = size.split_once(',')?;
            let w = w
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)?
                .round() as u32;
            let h = h
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)?
                .round() as u32;
            (
                path,
                (w > 0 && h > 0 && w <= 4096 && h <= 4096).then_some((w, h)),
            )
        }
        _ => (rest, None),
    };
    let path = raw_path
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase();
    if path.is_empty() {
        return None;
    }
    let builtin_size = builtin_rtt_default_size(&path);
    let is_render_target = builtin_size.is_some() || path.starts_with("rtt_");
    let target_size = explicit_size.or(builtin_size).unwrap_or(DEFAULT_IMAGE_SIZE);
    Some(ParsedImageAddress {
        path,
        explicit_size,
        target_size,
        is_render_target,
    })
}

/// Split a Scaleform image address into its path under `/resources/` and
/// its size: `img://gfx/icons/a.dds:62,62` is `gfx/icons/a.dds` at 62 by 62.
/// The path is lower-cased, as the archives hash it.
pub fn parse_image_address(address: &str) -> Option<(String, Option<(u32, u32)>)> {
    let parsed = resolve_image_address(address)?;
    Some((parsed.path, parsed.explicit_size))
}

/// Which texels of a row (or column) of `from` make up each of `to` pixels, and
/// how much of each: the first one, and the weights from there on, which add up
/// to one.
fn filter_weights(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let ratio = from as f32 / to as f32;
    // Enlarging takes the two texels around the pixel. Shrinking takes all the
    // pixel covers, with a Catmull-Rom curve, which keeps edges crisp.
    let shrinking = ratio > 1.0;
    let (reach, stretch) = if shrinking {
        (2.0 * ratio, ratio)
    } else {
        (1.0, 1.0)
    };
    let curve = |x: f32| {
        let x = (x / stretch).abs();
        match x {
            _ if !shrinking => (1.0 - x).max(0.0),
            _ if x < 1.0 => (1.5 * x - 2.5) * x * x + 1.0,
            _ if x < 2.0 => ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0,
            _ => 0.0,
        }
    };
    (0..to)
        .map(|pixel| {
            let centre = (pixel as f32 + 0.5) * ratio - 0.5;
            let first = (centre - reach).ceil().max(0.0) as usize;
            let last = ((centre + reach).floor() as usize).min(from - 1);
            let mut weights: Vec<_> = (first..=last).map(|t| curve(t as f32 - centre)).collect();
            let sum: f32 = weights.iter().sum();
            weights.iter_mut().for_each(|w| *w /= sum);
            (first, weights)
        })
        .collect()
}

/// Scale a picture to `width` by `height`. Colour is weighted by alpha, so a
/// transparent edge does not bleed dark.
pub fn resize(image: &Image, width: u32, height: u32) -> Image {
    let (sw, sh) = (image.width as usize, image.height as usize);
    let (dw, dh) = (width as usize, height as usize);
    if sw == 0 || sh == 0 {
        return Image {
            width,
            height,
            rgba: vec![0; dw * dh * 4],
        };
    }
    let texels: Vec<[f32; 4]> = image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| {
            let a = f32::from(a) / 255.0;
            [f32::from(r) * a, f32::from(g) * a, f32::from(b) * a, a]
        })
        .collect();
    let blend = |weights: &[f32], texel: &dyn Fn(usize) -> [f32; 4]| {
        let mut sum = [0f32; 4];
        for (i, weight) in weights.iter().enumerate() {
            let texel = texel(i);
            for k in 0..4 {
                sum[k] += texel[k] * weight;
            }
        }
        sum
    };

    let columns = filter_weights(sw, dw);
    let mut narrowed = Vec::with_capacity(dw * sh);
    for row in texels.chunks_exact(sw) {
        for (first, weights) in &columns {
            narrowed.push(blend(weights, &|i| row[first + i]));
        }
    }
    let mut rgba = Vec::with_capacity(dw * dh * 4);
    for (first, weights) in filter_weights(sh, dh) {
        for x in 0..dw {
            let [r, g, b, a] = blend(&weights, &|i| narrowed[(first + i) * dw + x]);
            // The curve dips below zero, so a sum can end up out of range.
            if a <= 0.0 {
                rgba.extend([0; 4]);
                continue;
            }
            let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
            rgba.extend([byte(r / a), byte(g / a), byte(b / a), byte(a * 255.0)]);
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

/// The size to keep more of a picture's own pixels at, for when it is drawn
/// larger than the size it was `asked` for: at most twice that, so that drawing
/// it needs no better filter. `None` when it has no more pixels.
pub(crate) fn detail_size(own: (u32, u32), asked: (u32, u32)) -> Option<(u32, u32)> {
    let size = (own.0.min(asked.0 * 2), own.1.min(asked.1 * 2));
    (size.0 >= asked.0 && size.1 >= asked.1 && size != asked).then_some(size)
}

/// Decode a `.dds`, `.tga`, or `.pvr` texture into RGBA8 [`Image`] pixels.
pub(super) fn decode_texture_rgba(bytes: &[u8], path: &str) -> Option<Image> {
    if path.ends_with(".tga")
        && let Some(img) = decode_tga(bytes)
    {
        return Some(img);
    }
    if path.ends_with(".pvr")
        && let Some(img) = decode_pvr(bytes)
    {
        return Some(img);
    }
    if let Ok(decoded) = fmt_swtor::dds::read(bytes) {
        return Some(Image {
            width: decoded.width,
            height: decoded.height,
            rgba: decoded.rgba,
        });
    }
    decode_tga(bytes).or_else(|| decode_pvr(bytes))
}

/// Decode an uncompressed PowerVR (`.pvr`) v2 or v3 texture (RGBA8888,
/// BGRA8888, RGB888, or L8) into RGBA8 pixels.
pub fn decode_pvr(bytes: &[u8]) -> Option<Image> {
    if bytes.len() < 52 {
        return None;
    }
    // PVR v3 magic: `0x03525650` ("PVR\x03" little-endian).
    let version = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if version == 0x0352_5650 {
        let pixel_format = u64::from_le_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]);
        let height = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
        let width = u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]);
        let meta_size = u32::from_le_bytes([bytes[48], bytes[49], bytes[50], bytes[51]]) as usize;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }
        let data_start = 52usize.checked_add(meta_size)?;
        let pixel_count = (width as usize).checked_mul(height as usize)?;
        let mut rgba = vec![0u8; pixel_count.checked_mul(4)?];
        // PVR v3 uncompressed channel encoding: low 32 bits = 4 channel ASCII bytes,
        // high 32 bits = 4 channel bit depths.
        let ch = pixel_format.to_le_bytes();
        let channels = &ch[0..4];
        let bits = &ch[4..8];
        if channels == b"rgba" && bits == [8, 8, 8, 8] {
            let end = data_start.checked_add(pixel_count * 4)?;
            if end > bytes.len() {
                return None;
            }
            rgba.copy_from_slice(&bytes[data_start..end]);
            return Some(Image {
                width,
                height,
                rgba,
            });
        }
        if channels == b"bgra" && bits == [8, 8, 8, 8] {
            let end = data_start.checked_add(pixel_count * 4)?;
            if end > bytes.len() {
                return None;
            }
            for (i, p) in bytes[data_start..end].as_chunks::<4>().0.iter().enumerate() {
                rgba[i * 4..i * 4 + 4].copy_from_slice(&[p[2], p[1], p[0], p[3]]);
            }
            return Some(Image {
                width,
                height,
                rgba,
            });
        }
        if channels == b"rgb\0" && bits == [8, 8, 8, 0] {
            let end = data_start.checked_add(pixel_count * 3)?;
            if end > bytes.len() {
                return None;
            }
            for (i, p) in bytes[data_start..end].as_chunks::<3>().0.iter().enumerate() {
                rgba[i * 4..i * 4 + 4].copy_from_slice(&[p[0], p[1], p[2], 255]);
            }
            return Some(Image {
                width,
                height,
                rgba,
            });
        }
        if channels == b"l\0\0\0" && bits == [8, 0, 0, 0] {
            let end = data_start.checked_add(pixel_count)?;
            if end > bytes.len() {
                return None;
            }
            for (i, &l) in bytes[data_start..end].iter().enumerate() {
                rgba[i * 4..i * 4 + 4].copy_from_slice(&[l, l, l, 255]);
            }
            return Some(Image {
                width,
                height,
                rgba,
            });
        }
        eprintln!(
            "flash hud: unsupported PVR v3 pixel format 0x{pixel_format:016x} ({:?}, bits={bits:?})",
            String::from_utf8_lossy(channels),
        );
        return None;
    }
    // PVR v2 header: 52 bytes, magic "PVR!" at offset 44.
    if version == 52 && &bytes[44..48] == b"PVR!" {
        let height = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let width = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let flags = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let pixel_type = flags & 0xff;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }
        let pixel_count = (width as usize).checked_mul(height as usize)?;
        let mut rgba = vec![0u8; pixel_count.checked_mul(4)?];
        let data = &bytes[52..];
        match pixel_type {
            // OGL_RGBA_8888 (0x12)
            0x12 => {
                if data.len() < pixel_count * 4 {
                    return None;
                }
                rgba.copy_from_slice(&data[..pixel_count * 4]);
                return Some(Image {
                    width,
                    height,
                    rgba,
                });
            }
            // OGL_RGB_888 (0x15)
            0x15 => {
                if data.len() < pixel_count * 3 {
                    return None;
                }
                for (i, p) in data[..pixel_count * 3]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .enumerate()
                {
                    rgba[i * 4..i * 4 + 4].copy_from_slice(&[p[0], p[1], p[2], 255]);
                }
                return Some(Image {
                    width,
                    height,
                    rgba,
                });
            }
            // OGL_I_8 (0x16)
            0x16 => {
                if data.len() < pixel_count {
                    return None;
                }
                for (i, &l) in data[..pixel_count].iter().enumerate() {
                    rgba[i * 4..i * 4 + 4].copy_from_slice(&[l, l, l, 255]);
                }
                return Some(Image {
                    width,
                    height,
                    rgba,
                });
            }
            // OGL_BGRA_8888 (0x1A)
            0x1A => {
                if data.len() < pixel_count * 4 {
                    return None;
                }
                for (i, p) in data[..pixel_count * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                {
                    rgba[i * 4..i * 4 + 4].copy_from_slice(&[p[2], p[1], p[0], p[3]]);
                }
                return Some(Image {
                    width,
                    height,
                    rgba,
                });
            }
            other => {
                eprintln!("flash hud: unsupported PVR v2 pixel format 0x{other:02x}");
                return None;
            }
        }
    }
    None
}

/// Decode an uncompressed or RLE true-color (24/32-bit) or grayscale (8-bit)
/// TGA image into top-down RGBA8 pixels.
pub fn decode_tga(bytes: &[u8]) -> Option<Image> {
    if bytes.len() < 18 {
        return None;
    }
    let id_len = bytes[0] as usize;
    let color_map_type = bytes[1];
    let image_type = bytes[2];
    if color_map_type != 0 {
        return None;
    }
    let width = u16::from_le_bytes([bytes[12], bytes[13]]) as u32;
    let height = u16::from_le_bytes([bytes[14], bytes[15]]) as u32;
    let bpp = bytes[16];
    let descriptor = bytes[17];
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return None;
    }
    let is_rle = matches!(image_type, 10 | 11);
    let is_gray = matches!(image_type, 3 | 11);
    let is_rgb = matches!(image_type, 2 | 10);
    if !is_gray && !is_rgb {
        return None;
    }
    let bytes_per_pixel = match (is_gray, bpp) {
        (true, 8) => 1usize,
        (false, 24) => 3usize,
        (false, 32) => 4usize,
        _ => return None,
    };
    let mut cur = 18usize.checked_add(id_len)?;
    if cur > bytes.len() {
        return None;
    }
    let total_pixels = (width as usize).checked_mul(height as usize)?;
    let mut raw = vec![0u8; total_pixels.checked_mul(4)?];

    let read_pixel = |slice: &[u8]| -> [u8; 4] {
        match bytes_per_pixel {
            1 => [slice[0], slice[0], slice[0], 255],
            3 => [slice[2], slice[1], slice[0], 255],
            _ => [slice[2], slice[1], slice[0], slice[3]],
        }
    };

    let mut px = 0usize;
    if !is_rle {
        let needed = total_pixels.checked_mul(bytes_per_pixel)?;
        if cur.checked_add(needed)? > bytes.len() {
            return None;
        }
        while px < total_pixels {
            let p = read_pixel(&bytes[cur..cur + bytes_per_pixel]);
            raw[px * 4..px * 4 + 4].copy_from_slice(&p);
            cur += bytes_per_pixel;
            px += 1;
        }
    } else {
        while px < total_pixels {
            if cur >= bytes.len() {
                return None;
            }
            let header = bytes[cur];
            cur += 1;
            let count = ((header & 0x7f) as usize) + 1;
            if px + count > total_pixels {
                return None;
            }
            if header & 0x80 != 0 {
                if cur + bytes_per_pixel > bytes.len() {
                    return None;
                }
                let p = read_pixel(&bytes[cur..cur + bytes_per_pixel]);
                cur += bytes_per_pixel;
                for _ in 0..count {
                    raw[px * 4..px * 4 + 4].copy_from_slice(&p);
                    px += 1;
                }
            } else {
                let needed = count * bytes_per_pixel;
                if cur + needed > bytes.len() {
                    return None;
                }
                for _ in 0..count {
                    let p = read_pixel(&bytes[cur..cur + bytes_per_pixel]);
                    raw[px * 4..px * 4 + 4].copy_from_slice(&p);
                    cur += bytes_per_pixel;
                    px += 1;
                }
            }
        }
    }

    let top_origin = (descriptor & 0x20) != 0;
    let rgba = if top_origin {
        raw
    } else {
        let row_bytes = width as usize * 4;
        let mut flipped = vec![0u8; raw.len()];
        for y in 0..height as usize {
            let src_y = height as usize - 1 - y;
            flipped[y * row_bytes..(y + 1) * row_bytes]
                .copy_from_slice(&raw[src_y * row_bytes..(src_y + 1) * row_bytes]);
        }
        flipped
    };

    Some(Image {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn image_address_splits_into_path_and_size() {
        assert_eq!(
            parse_image_address("img://gfx/icons/ForceLeap.dds:62,62"),
            Some(("gfx/icons/forceleap.dds".into(), Some((62, 62))))
        );
        assert_eq!(
            parse_image_address("img://rtt_uitarget"),
            Some(("rtt_uitarget".into(), None))
        );
        assert_eq!(parse_image_address("gfx/icons/a.dds"), None);
        assert_eq!(parse_image_address("img://"), None);
    }

    #[test]
    fn resolve_image_address_applies_default_and_builtin_rtt_sizes() {
        let icon = resolve_image_address("img://gfx\\icons\\ForceLeap.dds").unwrap();
        assert_eq!(icon.path, "gfx/icons/forceleap.dds");
        assert_eq!(icon.explicit_size, None);
        assert_eq!(icon.target_size, (52, 52));
        assert!(!icon.is_render_target);

        let world = resolve_image_address("img://RTT_WorldMap").unwrap();
        assert_eq!(world.path, "rtt_worldmap");
        assert_eq!(world.target_size, (1024, 1024));
        assert!(world.is_render_target);

        let small = resolve_image_address("img://rtt_smallmap").unwrap();
        assert_eq!(small.target_size, (256, 256));
        assert!(small.is_render_target);

        let mini = resolve_image_address("img://rtt_minimap").unwrap();
        assert_eq!(mini.target_size, (256, 256));
        assert!(mini.is_render_target);

        let override_mini = resolve_image_address("img://rtt_minimap:128,128").unwrap();
        assert_eq!(override_mini.explicit_size, Some((128, 128)));
        assert_eq!(override_mini.target_size, (128, 128));
        assert!(override_mini.is_render_target);

        let float_vr = resolve_image_address("img://rtt_csheet_pc:473.95,558.05").unwrap();
        assert_eq!(float_vr.explicit_size, Some((474, 558)));
        assert_eq!(float_vr.target_size, (474, 558));
        assert!(float_vr.is_render_target);
    }

    #[test]
    fn parses_default_profiles_manifest() {
        let xml = r#"
<GUIProfiles>
  <Profile Filename="default.xml" DisplayName="Default"/>
  <Profile Filename="extended.xml" DisplayName="Extended Quickbars"/>
</GUIProfiles>"#;
        assert_eq!(
            parse_default_profiles_xml(xml),
            vec![
                ("Default".into(), "default".into()),
                ("Extended Quickbars".into(), "extended".into()),
            ]
        );
    }

    #[test]
    fn translate_with_defaults_bare_loc_keys_to_scaleform_table() {
        let lookup = |table: &str, id: u32| -> Option<String> {
            match (table, id) {
                ("scaleform", 42) => Some("Confirm".into()),
                ("hud", 7) => Some("Health".into()),
                _ => None,
            }
        };
        assert_eq!(translate_with("plain text", lookup), None);
        assert_eq!(translate_with("loc:42", lookup).as_deref(), Some("Confirm"));
        assert_eq!(
            translate_with("loc:42:u", lookup).as_deref(),
            Some("CONFIRM")
        );
        assert_eq!(
            translate_with("loc:42: ready", lookup).as_deref(),
            Some("Confirm: ready")
        );
        assert_eq!(
            translate_with("loc:7:hud and loc:7:hud:u", lookup).as_deref(),
            Some("Health and HEALTH")
        );
    }

    #[test]
    fn decode_tga_handles_uncompressed_bottom_up_and_rle_top_down() {
        // 2x2 uncompressed 32-bit BGRA, bottom-up origin (descriptor = 0x08).
        let mut tga = vec![0u8; 18];
        tga[2] = 2;
        tga[12..14].copy_from_slice(&2u16.to_le_bytes());
        tga[14..16].copy_from_slice(&2u16.to_le_bytes());
        tga[16] = 32;
        tga[17] = 0x08;
        // Bottom row: red, green; Top row: blue, white.
        tga.extend_from_slice(&[0, 0, 255, 255, 0, 255, 0, 255]);
        tga.extend_from_slice(&[255, 0, 0, 255, 255, 255, 255, 255]);
        let img = decode_tga(&tga).expect("uncompressed TGA should decode");
        assert_eq!((img.width, img.height), (2, 2));
        // Top row should now be blue then white; bottom row red then green.
        assert_eq!(
            &img.rgba,
            &[
                0, 0, 255, 255, 255, 255, 255, 255, // top row
                255, 0, 0, 255, 0, 255, 0, 255, // bottom row
            ]
        );

        // 2x1 RLE 24-bit BGR, top-down origin (descriptor = 0x20).
        let mut rle = vec![0u8; 18];
        rle[2] = 10;
        rle[12..14].copy_from_slice(&2u16.to_le_bytes());
        rle[14..16].copy_from_slice(&1u16.to_le_bytes());
        rle[16] = 24;
        rle[17] = 0x20;
        rle.extend_from_slice(&[0x81, 10, 20, 30]); // repeat 2x BGR(10, 20, 30) -> RGB(30, 20, 10)
        let img2 = decode_tga(&rle).expect("RLE TGA should decode");
        assert_eq!((img2.width, img2.height), (2, 1));
        assert_eq!(&img2.rgba, &[30, 20, 10, 255, 30, 20, 10, 255]);
    }

    #[test]
    fn resize_keeps_a_flat_colour_and_its_size() {
        let image = Image {
            width: 2,
            height: 2,
            rgba: [10, 20, 30, 255].repeat(4),
        };
        let out = resize(&image, 5, 3);
        assert_eq!((out.width, out.height, out.rgba.len()), (5, 3, 60));
        assert!(
            out.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [10, 20, 30, 255])
        );
    }

    /// Black and white columns, two of each, at a third of their size. Taking
    /// only the four nearest texels gave some pixels all white, others black.
    #[test]
    fn shrinking_counts_every_texel() {
        let row: Vec<u8> = (0..48)
            .flat_map(|x| if x % 4 < 2 { [0, 0, 0, 255] } else { [255; 4] })
            .collect();
        let image = Image {
            width: 48,
            height: 48,
            rgba: row.repeat(48),
        };
        let out = resize(&image, 6, 6);
        for pixel in out.rgba.as_chunks::<4>().0 {
            assert!((90..=165).contains(&pixel[0]), "{pixel:?}");
            assert_eq!(pixel[3], 255);
        }
    }

    #[test]
    fn shrinking_does_not_darken_a_transparent_edge() {
        // Left half white, right half clear with black behind it.
        let row: Vec<u8> = (0..16)
            .flat_map(|x| if x < 7 { [255; 4] } else { [0; 4] })
            .collect();
        let image = Image {
            width: 16,
            height: 16,
            rgba: row.repeat(16),
        };
        let out = resize(&image, 5, 5);
        for pixel in out.rgba.as_chunks::<4>().0 {
            assert!(pixel[3] == 0 || pixel[0] == 255, "{pixel:?}");
        }
        assert_eq!(out.rgba[3], 255);
        assert_eq!(out.rgba[4 * 4 + 3], 0);
    }

    #[test]
    fn detail_is_kept_up_to_twice_the_size() {
        assert_eq!(detail_size((128, 128), (52, 52)), Some((104, 104)));
        assert_eq!(detail_size((64, 64), (52, 52)), Some((64, 64)));
        assert_eq!(detail_size((52, 52), (52, 52)), None);
        assert_eq!(detail_size((40, 128), (52, 52)), None);
    }
}
