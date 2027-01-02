//! SWTOR's Scaleform movies (CFX) turned into plain SWF files Ruffle plays.
//!
//! A CFX file is a zlib-compressed SWF with three of Scaleform's own tags.
//! Tag 1009 asks for an outside picture by file name, such as
//! `bwa_uitexture_41.dds`, with the size the movie expects. It comes in two
//! kinds. A sheet holds many small pictures, and its id is only for tag 1008,
//! which cuts a rectangle from the sheet and gives the cut a character id. A
//! single picture is a character itself, and its id is a character id. The two
//! kinds of id are counted separately, so a sheet and a single picture can have
//! the same one. Bitmap fills use characters. Tag 1000 names the movie for the
//! exporter.
//!
//! The conversion swaps each 1008 cut and each single picture for a
//! DefineBitsLossless2 (tag 36) that holds the pixels, and drops the sheets. It
//! also drops 1000 and the background colour (tag 9), because the HUD is drawn
//! over the game. Every other tag is copied unchanged, so the movie's shapes,
//! sprites, fonts and scripts stay as built.

use std::collections::HashMap;
use std::sync::Arc;

/// A picture's pixels, straight (not premultiplied) RGBA, row by row.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The longest inflated movie read. The largest SWTOR movie, `ui_hud`,
/// inflates to 6.6 MB.
const MAX_INFLATED: usize = 64 << 20;

/// What a conversion did, for the log.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Cuts written as bitmaps.
    pub cuts: usize,
    /// Single pictures written as bitmaps.
    pub whole: usize,
    /// Pictures a movie asked for that the lookup did not supply. Their cuts
    /// are drawn as a magenta checker so they stand out. A missing single
    /// picture is not drawn.
    pub missing: Vec<String>,
}

/// Turn one CFX (or uncompressed GFX) movie into SWF bytes. `picture` is
/// asked once per picture name the movie uses.
pub fn convert(
    movie: &[u8],
    mut picture: impl FnMut(&str) -> Option<Arc<Picture>>,
) -> Result<(Vec<u8>, Report), String> {
    let magic = movie.get(..3).ok_or("the movie is empty")?;
    let version = *movie.get(3).ok_or("the movie header is short")?;
    let body = match magic {
        b"CFX" | b"CWS" => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
            movie.get(8..).ok_or("the movie header is short")?,
            MAX_INFLATED,
        )
        .map_err(|e| format!("the movie did not inflate: {e:?}"))?,
        b"GFX" | b"FWS" => movie.get(8..).ok_or("the movie header is short")?.to_vec(),
        _ => return Err("not a Scaleform or Flash movie".into()),
    };
    let nbits = usize::from(*body.first().ok_or("the movie body is empty")? >> 3);
    let header_end = (5 + 4 * nbits).div_ceil(8) + 4;
    if body.len() < header_end {
        return Err("the movie header is short".into());
    }

    let mut out = body[..header_end].to_vec();
    let mut images: HashMap<u16, (String, u16, u16)> = HashMap::new();
    let mut opened: HashMap<String, Option<Arc<Picture>>> = HashMap::new();
    let mut report = Report::default();
    let mut at = header_end;
    loop {
        let (code, data, whole, next) = next_tag(&body, at)?;
        at = next;
        match code {
            // Strip Scaleform-only metadata/font/exporter tags (1000, 1002..=1007, 1010)
            // and background colour (9) so Ruffle does not emit parse warnings.
            1000 | 1002..=1007 | 1010 | 9 => {}
            1009 => {
                let Some((id, name, width, height)) = external_image(data) else {
                    continue;
                };
                if u16_at(data, 2) == Some(SHEET) {
                    images.insert(id, (name, width, height));
                } else if width > 0 && height > 0 {
                    let source = opened
                        .entry(name.clone())
                        .or_insert_with(|| picture(&name))
                        .clone();
                    if let Some(source) = source {
                        let whole = Cut {
                            character: id,
                            image: id,
                            x0: 0,
                            y0: 0,
                            x1: width,
                            y1: height,
                        };
                        let pixels = crop(Some(source.as_ref()), &whole, width, height);
                        out.extend(lossless2(id, &pixels)?);
                        report.whole += 1;
                    } else if !report.missing.contains(&name) {
                        report.missing.push(name.clone());
                    }
                }
            }
            1008 => {
                let Some(cut) = sub_image(data) else {
                    continue;
                };
                let Some((name, width, height)) = images.get(&cut.image).cloned() else {
                    continue;
                };
                let source = opened
                    .entry(name.clone())
                    .or_insert_with(|| picture(&name))
                    .clone();
                if source.is_none() && !report.missing.contains(&name) {
                    report.missing.push(name.clone());
                }
                let pixels = crop(source.as_deref(), &cut, width, height);
                out.extend(lossless2(cut.character, &pixels)?);
                report.cuts += 1;
            }
            _ => out.extend_from_slice(whole),
        }
        if code == 0 || at >= body.len() {
            break;
        }
    }
    let mut swf = Vec::with_capacity(out.len() + 8);
    swf.extend_from_slice(b"FWS");
    swf.push(version);
    swf.extend_from_slice(&((out.len() + 8) as u32).to_le_bytes());
    swf.extend_from_slice(&out);
    Ok((swf, report))
}

/// One tag: its code, body, the whole tag with its header, and where the next
/// one starts.
type Tag<'a> = (u16, &'a [u8], &'a [u8], usize);

fn next_tag(body: &[u8], at: usize) -> Result<Tag<'_>, String> {
    let header = u16_at(body, at).ok_or("a tag header runs past the end")?;
    let code = header >> 6;
    let mut length = usize::from(header & 0x3f);
    let mut start = at + 2;
    if length == 0x3f {
        length = u32_at(body, start).ok_or("a tag's long length runs past the end")? as usize;
        start += 4;
    }
    let end = start
        .checked_add(length)
        .filter(|end| *end <= body.len())
        .ok_or_else(|| format!("tag {code} runs past the end of the movie"))?;
    Ok((code, &body[start..end], &body[at..end], end))
}

/// The kind of a 1009 picture that is a sheet for 1008 to cut from. The single
/// pictures in SWTOR's movies have 0 here.
const SHEET: u16 = 9;

/// Tag 1009: the picture id, its file name and the size the movie expects.
/// The tag holds the id, a format, the size, then two counted names: the
/// art's name before packing (may be empty) and the file the player loads.
fn external_image(tag: &[u8]) -> Option<(u16, String, u16, u16)> {
    let id = u16_at(tag, 0)?;
    let width = u16_at(tag, 6)?;
    let height = u16_at(tag, 8)?;
    let original = usize::from(*tag.get(10)?);
    let at = 11 + original;
    let length = usize::from(*tag.get(at)?);
    let name = tag.get(at + 1..at + 1 + length)?;
    Some((
        id,
        String::from_utf8_lossy(name).into_owned(),
        width,
        height,
    ))
}

/// One cut from tag 1008, always twelve bytes: the character id fills use,
/// the picture id, and the rectangle in the picture's declared texels.
struct Cut {
    character: u16,
    image: u16,
    x0: u16,
    y0: u16,
    x1: u16,
    y1: u16,
}

fn sub_image(tag: &[u8]) -> Option<Cut> {
    let cut = Cut {
        character: u16_at(tag, 0)?,
        image: u16_at(tag, 2)?,
        x0: u16_at(tag, 4)?,
        y0: u16_at(tag, 6)?,
        x1: u16_at(tag, 8)?,
        y1: u16_at(tag, 10)?,
    };
    (cut.x1 > cut.x0 && cut.y1 > cut.y0).then_some(cut)
}

/// The cut's pixels. A picture shipped at another size than the movie
/// declares is cut at the same fractions; a missing one gives a checker.
fn crop(source: Option<&Picture>, cut: &Cut, declared_w: u16, declared_h: u16) -> Picture {
    let width = u32::from(cut.x1 - cut.x0);
    let height = u32::from(cut.y1 - cut.y0);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    let Some(source) = source else {
        for y in 0..height {
            for x in 0..width {
                let on = ((x / 8) + (y / 8)) % 2 == 0;
                rgba.extend_from_slice(if on {
                    &[255, 0, 255, 255]
                } else {
                    &[40, 0, 40, 255]
                });
            }
        }
        return Picture {
            width,
            height,
            rgba,
        };
    };
    let declared_w = u32::from(declared_w.max(1));
    let declared_h = u32::from(declared_h.max(1));
    let max_x = source.width.saturating_sub(1);
    let max_y = source.height.saturating_sub(1);
    if source.width == declared_w && source.height == declared_h {
        for y in 0..height {
            let py = (u32::from(cut.y0) + y).min(max_y);
            for x in 0..width {
                let px = (u32::from(cut.x0) + x).min(max_x);
                let at = ((py * source.width + px) * 4) as usize;
                rgba.extend_from_slice(source.rgba.get(at..at + 4).unwrap_or(&[0, 0, 0, 0]));
            }
        }
    } else {
        let sx = source.width as f32 / declared_w as f32;
        let sy = source.height as f32 / declared_h as f32;
        let sample = |px: u32, py: u32| -> [u8; 4] {
            let at = ((py * source.width + px) * 4) as usize;
            source
                .rgba
                .get(at..at + 4)
                .and_then(|s| s.try_into().ok())
                .unwrap_or([0, 0, 0, 0])
        };
        for y in 0..height {
            let fy = ((f32::from(cut.y0) + y as f32 + 0.5) * sy - 0.5).clamp(0.0, max_y as f32);
            let y0 = fy.floor() as u32;
            let y1 = (y0 + 1).min(max_y);
            let wy = fy - y0 as f32;
            let wy0 = 1.0 - wy;
            for x in 0..width {
                let fx = ((f32::from(cut.x0) + x as f32 + 0.5) * sx - 0.5).clamp(0.0, max_x as f32);
                let x0 = fx.floor() as u32;
                let x1 = (x0 + 1).min(max_x);
                let wx = fx - x0 as f32;
                let wx0 = 1.0 - wx;
                let p00 = sample(x0, y0);
                let p10 = sample(x1, y0);
                let p01 = sample(x0, y1);
                let p11 = sample(x1, y1);
                let w00 = wx0 * wy0;
                let w10 = wx * wy0;
                let w01 = wx0 * wy;
                let w11 = wx * wy;
                for c in 0..4 {
                    let v = f32::from(p00[c]) * w00
                        + f32::from(p10[c]) * w10
                        + f32::from(p01[c]) * w01
                        + f32::from(p11[c]) * w11;
                    rgba.push(v.round().clamp(0.0, 255.0) as u8);
                }
            }
        }
    }
    Picture {
        width,
        height,
        rgba,
    }
}

/// DefineBitsLossless2 (tag 36), format 5: premultiplied ARGB, zlib packed.
fn lossless2(character: u16, picture: &Picture) -> Result<Vec<u8>, String> {
    let width = u16::try_from(picture.width).map_err(|_| "a cut is too wide")?;
    let height = u16::try_from(picture.height).map_err(|_| "a cut is too tall")?;
    let mut argb = Vec::with_capacity(picture.rgba.len());
    for px in picture.rgba.as_chunks::<4>().0 {
        let a = u16::from(px[3]);
        argb.extend_from_slice(&[
            px[3],
            (u16::from(px[0]) * a / 255) as u8,
            (u16::from(px[1]) * a / 255) as u8,
            (u16::from(px[2]) * a / 255) as u8,
        ]);
    }
    // Store uncompressed zlib blocks: Ruffle inflates them immediately on load,
    // so skipping deflate level 6 saves startup CPU without changing the tag.
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&argb, 0);
    let mut data = Vec::with_capacity(packed.len() + 7);
    data.extend_from_slice(&character.to_le_bytes());
    data.push(5);
    data.extend_from_slice(&width.to_le_bytes());
    data.extend_from_slice(&height.to_le_bytes());
    data.extend_from_slice(&packed);
    let mut tag = Vec::with_capacity(data.len() + 6);
    tag.extend_from_slice(&((36u16 << 6) | 0x3f).to_le_bytes());
    tag.extend_from_slice(&(data.len() as u32).to_le_bytes());
    tag.extend_from_slice(&data);
    Ok(tag)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(code: u16, body: &[u8]) -> Vec<u8> {
        let mut t = Vec::new();
        if body.len() < 0x3f {
            t.extend_from_slice(&((code << 6) | body.len() as u16).to_le_bytes());
        } else {
            t.extend_from_slice(&((code << 6) | 0x3f).to_le_bytes());
            t.extend_from_slice(&(body.len() as u32).to_le_bytes());
        }
        t.extend_from_slice(body);
        t
    }

    /// A movie with one 4x2 picture, one 2x1 cut from it, and a show-frame.
    fn movie() -> Vec<u8> {
        // Stage rectangle with 5-bit fields, all zero: one byte of nbits=5
        // plus 20 bits of zeros fits in 4 bytes, then rate and frame count.
        let mut body = vec![0x28, 0, 0, 0, 0, 24, 1, 0];
        body.extend(tag(9, &[1, 2, 3]));
        let mut image = vec![7, 0, 9, 0, 14, 0, 4, 0, 2, 0, 0];
        image.push(5);
        image.extend_from_slice(b"a.dds");
        body.extend(tag(1009, &image));
        body.extend(tag(1008, &[3, 0, 7, 0, 1, 0, 0, 0, 3, 0, 1, 0]));
        body.extend(tag(1, &[]));
        body.extend(tag(0, &[]));
        let mut out = b"CFX\x0a".to_vec();
        out.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        out.extend(miniz_oxide::deflate::compress_to_vec_zlib(&body, 6));
        out
    }

    fn walk(swf: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let body = &swf[8..];
        let mut at = 8;
        let mut tags = Vec::new();
        loop {
            let (code, data, _, next) = next_tag(body, at).unwrap();
            tags.push((code, data.to_vec()));
            at = next;
            if code == 0 {
                return tags;
            }
        }
    }

    #[test]
    fn a_cut_becomes_a_bitmap_and_scaleform_tags_go() {
        let picture = Arc::new(Picture {
            width: 4,
            height: 2,
            rgba: (0..32).map(|i| i as u8 * 8).collect(),
        });
        let (swf, report) = convert(&movie(), |name| {
            assert_eq!(name, "a.dds");
            Some(picture.clone())
        })
        .unwrap();
        assert_eq!(&swf[..4], b"FWS\x0a");
        assert_eq!(u32_at(&swf, 4).unwrap() as usize, swf.len());
        assert_eq!(
            report,
            Report {
                cuts: 1,
                whole: 0,
                missing: vec![]
            }
        );
        let tags = walk(&swf);
        let codes: Vec<u16> = tags.iter().map(|(c, _)| *c).collect();
        assert_eq!(codes, vec![36, 1, 0]);
        let bitmap = &tags[0].1;
        assert_eq!(u16_at(bitmap, 0), Some(3));
        assert_eq!(bitmap[2], 5);
        assert_eq!((u16_at(bitmap, 3), u16_at(bitmap, 5)), (Some(2), Some(1)));
        let argb = miniz_oxide::inflate::decompress_to_vec_zlib(&bitmap[7..]).unwrap();
        // Texels (1,0) and (2,0): RGBA 32..36 and 48..52, premultiplied.
        let a = 56u16;
        assert_eq!(argb[0], 56);
        assert_eq!(argb[1], (32 * a / 255) as u8);
        assert_eq!(argb.len(), 8);
    }

    /// A movie with a sheet and a single picture, both 2x1 and both number 7,
    /// and a cut from the sheet.
    fn movie_with_a_shared_number() -> Vec<u8> {
        let mut body = vec![0x28, 0, 0, 0, 0, 24, 1, 0];
        for (kind, name) in [(9, b"a.dds"), (0, b"b.dds")] {
            let mut image = vec![7, 0, kind, 0, 14, 0, 2, 0, 1, 0, 0, 5];
            image.extend_from_slice(name);
            body.extend(tag(1009, &image));
        }
        body.extend(tag(1008, &[3, 0, 7, 0, 0, 0, 0, 0, 2, 0, 1, 0]));
        body.extend(tag(1, &[]));
        body.extend(tag(0, &[]));
        let mut out = b"GFX\x0a".to_vec();
        out.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn a_sheet_and_a_single_picture_can_share_a_number() {
        let one_colour = |red: u8| {
            Arc::new(Picture {
                width: 2,
                height: 1,
                rgba: [red, 0, 0, 255].repeat(2),
            })
        };
        let (swf, report) = convert(&movie_with_a_shared_number(), |name| {
            Some(one_colour(if name == "a.dds" { 10 } else { 20 }))
        })
        .unwrap();
        assert_eq!((report.cuts, report.whole), (1, 1));
        let bitmaps: Vec<(Option<u16>, u8)> = walk(&swf)
            .iter()
            .filter(|(code, _)| *code == 36)
            .map(|(_, data)| {
                let argb = miniz_oxide::inflate::decompress_to_vec_zlib(&data[7..]).unwrap();
                (u16_at(data, 0), argb[1])
            })
            .collect();
        // The single picture is character 7, and the cut is from the sheet.
        assert_eq!(bitmaps, vec![(Some(7), 20), (Some(3), 10)]);
    }

    #[test]
    fn a_missing_single_picture_is_only_reported() {
        let (swf, report) = convert(&movie_with_a_shared_number(), |_| None).unwrap();
        assert_eq!(report.missing, vec!["b.dds", "a.dds"]);
        assert_eq!((report.cuts, report.whole), (1, 0));
        let bitmaps = walk(&swf).iter().filter(|(code, _)| *code == 36).count();
        assert_eq!(bitmaps, 1);
    }

    #[test]
    fn a_missing_picture_is_reported_and_drawn_as_a_checker() {
        let (_, report) = convert(&movie(), |_| None).unwrap();
        assert_eq!(report.missing, vec!["a.dds".to_string()]);
        assert_eq!(report.cuts, 1);
    }

    #[test]
    fn mismatched_atlas_size_uses_bilinear_interpolation() {
        // 2x1 source with [0, 0, 0, 255] and [200, 100, 50, 255], declared as 1x1.
        let source = Picture {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 255, 200, 100, 50, 255],
        };
        let cut = Cut {
            character: 1,
            image: 1,
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        };
        let out = crop(Some(&source), &cut, 1, 1);
        assert_eq!((out.width, out.height), (1, 1));
        assert_eq!(out.rgba, vec![100, 50, 25, 255]);
    }
}
