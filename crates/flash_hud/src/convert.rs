//! SWTOR's Scaleform movies (CFX) turned into plain SWF files Ruffle plays.
//!
//! A CFX file is a zlib-compressed SWF with three of Scaleform's own tags.
//! Tag 1009 asks for an outside picture by file name, such as
//! `bwa_uitexture_41.dds`, with the size the movie expects. Tag 1008 cuts a
//! rectangle from that picture and gives the cut a character id, which bitmap
//! fills then use. A bitmap fill can also use the whole picture through the id
//! in tag 1009. Tag 1000 names the movie for the exporter.
//!
//! The conversion swaps each 1008 cut for a DefineBitsLossless2 (tag 36) that
//! holds the cut pixels. It does the same for each 1009 picture that a shape
//! fills with directly, and drops the other 1009 tags. It also drops 1000 and
//! the background colour (tag 9), because the HUD is drawn over the game. Every
//! other tag is copied unchanged, so the movie's shapes, sprites, fonts and
//! scripts stay as built.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ruffle_core::swf;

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
    /// Whole pictures written as bitmaps, because a shape uses them uncut.
    pub whole: usize,
    /// Pictures a movie asked for that the lookup did not supply. Their cuts
    /// are drawn as a magenta checker so they stand out. A missing picture that
    /// is used uncut is not drawn.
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
    let uncut = uncut_pictures(&body, header_end, version);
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
                if uncut.contains(&id) && width > 0 && height > 0 {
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
                images.insert(id, (name, width, height));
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

/// The ids of the 1009 pictures that shapes fill with directly. Picture ids
/// and character ids are counted separately, so an id that the movie also gives
/// to a cut or to another character does not count.
fn uncut_pictures(body: &[u8], start: usize, version: u8) -> HashSet<u16> {
    let mut pictures = HashSet::new();
    let mut taken = HashSet::new();
    let mut shapes = Vec::new();
    let mut at = start;
    while let Ok((code, data, whole, next)) = next_tag(body, at) {
        match code {
            1009 => pictures.extend(u16_at(data, 0)),
            // Every tag that starts with the id of a character it defines.
            2
            | 6
            | 7
            | 10
            | 11
            | 14
            | 20..=22
            | 32..=37
            | 39
            | 46
            | 48
            | 60
            | 75
            | 83
            | 84
            | 87
            | 90
            | 91
            | 1008 => taken.extend(u16_at(data, 0)),
            _ => {}
        }
        if matches!(code, 2 | 22 | 32 | 83) {
            shapes.push(whole);
        }
        at = next;
        if code == 0 || at >= body.len() {
            break;
        }
    }
    pictures.retain(|id| !taken.contains(id));
    let mut used = HashSet::new();
    if pictures.is_empty() {
        return used;
    }
    for tag in shapes {
        let Ok(swf::Tag::DefineShape(shape)) = swf::read::Reader::new(tag, version).read_tag()
        else {
            continue;
        };
        let later = shape.shape.iter().filter_map(|record| match record {
            swf::ShapeRecord::StyleChange(change) => change.new_styles.as_ref(),
            _ => None,
        });
        for styles in std::iter::once(&shape.styles).chain(later) {
            let lines = styles.line_styles.iter().map(swf::LineStyle::fill_style);
            for fill in styles.fill_styles.iter().chain(lines) {
                if let swf::FillStyle::Bitmap { id, .. } = fill
                    && pictures.contains(id)
                {
                    used.insert(*id);
                }
            }
        }
    }
    used
}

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

    /// A movie with two 2x1 pictures. A shape fills with picture 7 directly,
    /// and nothing uses picture 8.
    fn uncut_movie() -> Vec<u8> {
        let mut body = vec![0x28, 0, 0, 0, 0, 24, 1, 0];
        for (id, name) in [(7, b"a.dds"), (8, b"b.dds")] {
            let mut image = vec![id, 0, 9, 0, 14, 0, 2, 0, 1, 0, 0, 5];
            image.extend_from_slice(name);
            body.extend(tag(1009, &image));
        }
        let bounds = swf::Rectangle {
            x_min: swf::Twips::ZERO,
            x_max: swf::Twips::new(40),
            y_min: swf::Twips::ZERO,
            y_max: swf::Twips::new(20),
        };
        let shape = swf::Shape {
            version: 1,
            id: 1,
            shape_bounds: bounds.clone(),
            edge_bounds: bounds,
            flags: swf::ShapeFlag::empty(),
            styles: swf::ShapeStyles {
                fill_styles: vec![swf::FillStyle::Bitmap {
                    id: 7,
                    matrix: swf::Matrix::IDENTITY,
                    is_smoothed: true,
                    is_repeating: true,
                }],
                line_styles: vec![],
            },
            shape: vec![],
        };
        swf::write::write_tag(&swf::Tag::DefineShape(Box::new(shape)), 10, &mut body).unwrap();
        body.extend(tag(1, &[]));
        body.extend(tag(0, &[]));
        let mut out = b"GFX\x0a".to_vec();
        out.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn a_picture_used_without_a_cut_becomes_a_bitmap() {
        let picture = Arc::new(Picture {
            width: 2,
            height: 1,
            rgba: vec![10, 20, 30, 255, 40, 50, 60, 255],
        });
        let mut asked = Vec::new();
        let (swf, report) = convert(&uncut_movie(), |name| {
            asked.push(name.to_string());
            Some(picture.clone())
        })
        .unwrap();
        assert_eq!(asked, vec!["a.dds".to_string()]);
        assert_eq!((report.cuts, report.whole), (0, 1));
        let tags = walk(&swf);
        let codes: Vec<u16> = tags.iter().map(|(c, _)| *c).collect();
        assert_eq!(codes, vec![36, 2, 1, 0]);
        assert_eq!(u16_at(&tags[0].1, 0), Some(7));
        let argb = miniz_oxide::inflate::decompress_to_vec_zlib(&tags[0].1[7..]).unwrap();
        assert_eq!(argb, vec![255, 10, 20, 30, 255, 40, 50, 60]);
    }

    #[test]
    fn a_missing_picture_used_without_a_cut_is_only_reported() {
        let (swf, report) = convert(&uncut_movie(), |_| None).unwrap();
        assert_eq!(report.missing, vec!["a.dds".to_string()]);
        assert_eq!(report.whole, 0);
        assert!(walk(&swf).iter().all(|(code, _)| *code != 36));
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
