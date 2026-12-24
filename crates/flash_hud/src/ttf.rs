//! Convert a Flash `DefineFont2`/`DefineFont3` tag (from SWTOR's
//! `/resources/gfx/fonts/swtor_fonts.gfx`) into a TrueType (`.ttf`) font in
//! memory so Bevy's UI can draw with the game's own typeface.
//!
//! SWF `DefineFont3` stores every glyph as quadratic Bezier curves on a
//! 20,480-unit EM square, which is the exact same curve representation as
//! TrueType's `glyf` table.

use std::collections::HashMap;

use ruffle_core::swf::{self, FontFlag, ShapeRecord, SwfStr, Tag};

/// Standard TrueType units per EM. SWF `DefineFont3` uses 20,480 twips per EM,
/// so dividing by 10 maps cleanly onto 2,048 units per EM.
const UNITS_PER_EM: i16 = 2048;

/// Extract a named font from a converted `swtor_fonts` SWF and encode it as
/// TrueType (`.ttf`) bytes.
pub fn extract_ttf(
    swf_bytes: &[u8],
    family: &str,
    bold: bool,
    italic: bool,
) -> Result<Vec<u8>, String> {
    let buf = swf::decompress_swf(swf_bytes).map_err(|e| e.to_string())?;
    let parsed = swf::parse_swf(&buf).map_err(|e| e.to_string())?;
    let encoding = SwfStr::encoding_for_version(parsed.header.version());
    for tag in parsed.tags {
        let Tag::DefineFont2(font) = tag else {
            continue;
        };
        if font.glyphs.is_empty() {
            continue;
        }
        let name = font.name.to_string_lossy(encoding);
        if name.eq_ignore_ascii_case(family)
            && font.flags.contains(FontFlag::IS_BOLD) == bold
            && font.flags.contains(FontFlag::IS_ITALIC) == italic
        {
            return encode_ttf(&font, &name);
        }
    }
    Err(format!(
        "font \"{family}\" (bold={bold}, italic={italic}) not found in font library"
    ))
}

/// Extract both Regular and Bold (non-italic) TTF fonts for `family` in a
/// single SWF decompression and parse pass.
pub fn extract_ttf_pair(swf_bytes: &[u8], family: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
    let buf = swf::decompress_swf(swf_bytes).map_err(|e| e.to_string())?;
    let parsed = swf::parse_swf(&buf).map_err(|e| e.to_string())?;
    let encoding = SwfStr::encoding_for_version(parsed.header.version());
    let mut regular = None;
    let mut bold = None;
    for tag in parsed.tags {
        let Tag::DefineFont2(font) = tag else {
            continue;
        };
        if font.glyphs.is_empty() || font.flags.contains(FontFlag::IS_ITALIC) {
            continue;
        }
        let name = font.name.to_string_lossy(encoding);
        if !name.eq_ignore_ascii_case(family) {
            continue;
        }
        if font.flags.contains(FontFlag::IS_BOLD) {
            if bold.is_none() {
                bold = Some(encode_ttf(&font, &name)?);
            }
        } else if regular.is_none() {
            regular = Some(encode_ttf(&font, &name)?);
        }
        if regular.is_some() && bold.is_some() {
            break;
        }
    }
    match (regular, bold) {
        (Some(r), Some(b)) => Ok((r, b)),
        (None, _) => Err(format!(
            "font \"{family}\" (Regular) not found in font library"
        )),
        (_, None) => Err(format!(
            "font \"{family}\" (Bold) not found in font library"
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Pt {
    x: i16,
    y: i16,
}

#[derive(Clone, Copy, Debug)]
struct Edge {
    start: Pt,
    ctrl: Option<Pt>,
    end: Pt,
}

#[derive(Clone, Debug)]
struct TtfPoint {
    x: i16,
    y: i16,
    on_curve: bool,
}

struct EncodedGlyph {
    code: Option<u16>,
    advance: u16,
    lsb: i16,
    bbox: [i16; 4], // xMin, yMin, xMax, yMax
    glyf: Vec<u8>,
}

fn scale_coord(twips: i32, define_font_version: u8) -> i16 {
    let scaled = if define_font_version >= 3 {
        // DefineFont3: 20480 -> 2048 (divide by 10, rounded).
        if twips >= 0 {
            (twips + 5) / 10
        } else {
            (twips - 5) / 10
        }
    } else {
        // DefineFont2: 1024 -> 2048 (multiply by 2).
        twips * 2
    };
    scaled.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

/// Convert one SWF glyph's `ShapeRecord` list into TrueType contours with
/// clockwise outer winding and counter-clockwise holes.
fn glyph_contours(records: &[ShapeRecord], version: u8) -> Vec<Vec<TtfPoint>> {
    let mut edges: Vec<Edge> = Vec::new();
    let mut cx: i32 = 0;
    let mut cy: i32 = 0;
    let mut fill0: u32 = 0;
    let mut fill1: u32 = 0;

    let pt = |x: i32, y: i32| Pt {
        x: scale_coord(x, version),
        // SWF +Y is down; TrueType +Y is up.
        y: scale_coord(-y, version),
    };

    for rec in records {
        match rec {
            ShapeRecord::StyleChange(sc) => {
                if let Some(m) = sc.move_to {
                    cx = m.x.get();
                    cy = m.y.get();
                }
                if let Some(f0) = sc.fill_style_0 {
                    fill0 = f0;
                }
                if let Some(f1) = sc.fill_style_1 {
                    fill1 = f1;
                }
            }
            ShapeRecord::StraightEdge { delta } => {
                let nx = cx + delta.dx.get();
                let ny = cy + delta.dy.get();
                let p0 = pt(cx, cy);
                let p1 = pt(nx, ny);
                cx = nx;
                cy = ny;
                if p0 == p1 {
                    continue;
                }
                // After flipping Y (+Y down -> +Y up), fill0 (left in SWF) has
                // interior on the right (TrueType clockwise outer winding).
                if fill0 != 0 && fill1 == 0 {
                    edges.push(Edge {
                        start: p0,
                        ctrl: None,
                        end: p1,
                    });
                } else if fill1 != 0 && fill0 == 0 {
                    edges.push(Edge {
                        start: p1,
                        ctrl: None,
                        end: p0,
                    });
                }
            }
            ShapeRecord::CurvedEdge {
                control_delta,
                anchor_delta,
            } => {
                let mx = cx + control_delta.dx.get();
                let my = cy + control_delta.dy.get();
                let nx = mx + anchor_delta.dx.get();
                let ny = my + anchor_delta.dy.get();
                let p0 = pt(cx, cy);
                let pc = pt(mx, my);
                let p1 = pt(nx, ny);
                cx = nx;
                cy = ny;
                if p0 == p1 {
                    continue;
                }
                if fill0 != 0 && fill1 == 0 {
                    edges.push(Edge {
                        start: p0,
                        ctrl: Some(pc),
                        end: p1,
                    });
                } else if fill1 != 0 && fill0 == 0 {
                    edges.push(Edge {
                        start: p1,
                        ctrl: Some(pc),
                        end: p0,
                    });
                }
            }
        }
    }

    if edges.is_empty() {
        return Vec::new();
    }

    // Chain directed edges into closed contours.
    let mut by_start: HashMap<Pt, Vec<usize>> = HashMap::new();
    for (i, e) in edges.iter().enumerate() {
        by_start.entry(e.start).or_default().push(i);
    }
    let mut used = vec![false; edges.len()];
    let mut contours = Vec::new();

    for first in 0..edges.len() {
        if used[first] {
            continue;
        }
        let mut pts: Vec<TtfPoint> = Vec::new();
        let mut cur = first;
        let start_pt = edges[first].start;
        loop {
            used[cur] = true;
            let e = edges[cur];
            pts.push(TtfPoint {
                x: e.start.x,
                y: e.start.y,
                on_curve: true,
            });
            if let Some(c) = e.ctrl {
                pts.push(TtfPoint {
                    x: c.x,
                    y: c.y,
                    on_curve: false,
                });
            }
            if e.end == start_pt {
                break;
            }
            let next = by_start
                .get(&e.end)
                .and_then(|list| list.iter().copied().find(|&idx| !used[idx]));
            let Some(next) = next else {
                break;
            };
            cur = next;
        }
        if pts.len() >= 3 {
            contours.push(pts);
        }
    }
    contours
}

fn encode_simple_glyph(contours: &[Vec<TtfPoint>]) -> ([i16; 4], Vec<u8>) {
    if contours.is_empty() {
        return ([0, 0, 0, 0], Vec::new());
    }
    let mut x_min = i16::MAX;
    let mut y_min = i16::MAX;
    let mut x_max = i16::MIN;
    let mut y_max = i16::MIN;
    let mut end_pts: Vec<u16> = Vec::with_capacity(contours.len());
    let mut all_pts: Vec<&TtfPoint> = Vec::new();

    for c in contours {
        for p in c {
            x_min = x_min.min(p.x);
            y_min = y_min.min(p.y);
            x_max = x_max.max(p.x);
            y_max = y_max.max(p.y);
            all_pts.push(p);
        }
        end_pts.push((all_pts.len() - 1) as u16);
    }

    let mut out = Vec::new();
    // numberOfContours, xMin, yMin, xMax, yMax
    put_i16(&mut out, contours.len() as i16);
    put_i16(&mut out, x_min);
    put_i16(&mut out, y_min);
    put_i16(&mut out, x_max);
    put_i16(&mut out, y_max);
    for end in &end_pts {
        put_u16(&mut out, *end);
    }
    // instructionLength = 0
    put_u16(&mut out, 0);

    // Flags: bit 0 = ON_CURVE; we emit 16-bit signed deltas for simplicity.
    for p in &all_pts {
        out.push(u8::from(p.on_curve));
    }
    // X deltas (i16)
    let mut prev_x: i16 = 0;
    for p in &all_pts {
        put_i16(&mut out, p.x.wrapping_sub(prev_x));
        prev_x = p.x;
    }
    // Y deltas (i16)
    let mut prev_y: i16 = 0;
    for p in &all_pts {
        put_i16(&mut out, p.y.wrapping_sub(prev_y));
        prev_y = p.y;
    }
    // Pad glyph to 4-byte boundary for loca table alignment.
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
    ([x_min, y_min, x_max, y_max], out)
}

fn encode_ttf(font: &swf::Font<'_>, family: &str) -> Result<Vec<u8>, String> {
    let bold = font.flags.contains(FontFlag::IS_BOLD);
    let italic = font.flags.contains(FontFlag::IS_ITALIC);

    let (ascent, descent, leading) = match &font.layout {
        Some(layout) => (
            scale_coord(i32::from(layout.ascent), font.version).max(1),
            -scale_coord(i32::from(layout.descent), font.version).abs(),
            scale_coord(i32::from(layout.leading), font.version),
        ),
        None => (1638, -410, 0),
    };

    // Glyph 0 is `.notdef` (empty box).
    let mut glyphs: Vec<EncodedGlyph> = Vec::with_capacity(font.glyphs.len() + 1);
    glyphs.push(EncodedGlyph {
        code: None,
        advance: (UNITS_PER_EM / 2) as u16,
        lsb: 0,
        bbox: [0, 0, 0, 0],
        glyf: Vec::new(),
    });

    for g in &font.glyphs {
        let contours = glyph_contours(&g.shape_records, font.version);
        let (bbox, glyf) = encode_simple_glyph(&contours);
        let advance = scale_coord(i32::from(g.advance), font.version).max(0) as u16;
        let lsb = if glyf.is_empty() { 0 } else { bbox[0] };
        glyphs.push(EncodedGlyph {
            code: Some(g.code),
            advance,
            lsb,
            bbox,
            glyf,
        });
    }

    let num_glyphs = glyphs.len() as u16;
    let mut global_bbox = [i16::MAX, i16::MAX, i16::MIN, i16::MIN];
    let mut max_advance: u16 = 0;
    let mut max_points: u16 = 0;
    let mut max_contours: u16 = 0;
    for g in &glyphs {
        max_advance = max_advance.max(g.advance);
        if !g.glyf.is_empty() {
            global_bbox[0] = global_bbox[0].min(g.bbox[0]);
            global_bbox[1] = global_bbox[1].min(g.bbox[1]);
            global_bbox[2] = global_bbox[2].max(g.bbox[2]);
            global_bbox[3] = global_bbox[3].max(g.bbox[3]);
            let contours = i16::from_be_bytes([g.glyf[0], g.glyf[1]]) as u16;
            max_contours = max_contours.max(contours);
            let last_end_off = 10 + usize::from(contours - 1) * 2;
            let pts = u16::from_be_bytes([g.glyf[last_end_off], g.glyf[last_end_off + 1]]) + 1;
            max_points = max_points.max(pts);
        }
    }
    if global_bbox[0] > global_bbox[2] {
        global_bbox = [0, descent, UNITS_PER_EM / 2, ascent];
    }

    // Build `glyf` and `loca` (32-bit offsets, format 1).
    let mut glyf_table = Vec::new();
    let mut loca_table = Vec::with_capacity((glyphs.len() + 1) * 4);
    for g in &glyphs {
        put_u32(&mut loca_table, glyf_table.len() as u32);
        glyf_table.extend_from_slice(&g.glyf);
    }
    put_u32(&mut loca_table, glyf_table.len() as u32);
    if glyf_table.is_empty() {
        glyf_table.resize(4, 0);
    }

    // Build `hmtx`.
    let mut hmtx_table = Vec::with_capacity(glyphs.len() * 4);
    for g in &glyphs {
        put_u16(&mut hmtx_table, g.advance);
        put_i16(&mut hmtx_table, g.lsb);
    }

    // Build `cmap` (format 4, BMP).
    let cmap_table = build_cmap(&glyphs);

    // Build `head`.
    let mut head_table = Vec::with_capacity(54);
    put_u32(&mut head_table, 0x0001_0000); // majorVersion=1, minorVersion=0
    put_u32(&mut head_table, 0x0001_0000); // fontRevision=1.0
    put_u32(&mut head_table, 0); // checkSumAdjustment (filled at end)
    put_u32(&mut head_table, 0x5F0F_3CF5); // magicNumber
    put_u16(&mut head_table, 0x000B); // flags
    put_u16(&mut head_table, UNITS_PER_EM as u16);
    put_u32(&mut head_table, 0);
    put_u32(&mut head_table, 0); // created
    put_u32(&mut head_table, 0);
    put_u32(&mut head_table, 0); // modified
    for b in global_bbox {
        put_i16(&mut head_table, b);
    }
    let mac_style = u16::from(bold) | (u16::from(italic) << 1);
    put_u16(&mut head_table, mac_style);
    put_u16(&mut head_table, 8); // lowestRecPPEM
    put_i16(&mut head_table, 2); // fontDirectionHint
    put_i16(&mut head_table, 1); // indexToLocFormat = 1 (long 32-bit offsets)
    put_i16(&mut head_table, 0); // glyphDataFormat

    // Build `hhea`.
    let mut hhea_table = Vec::with_capacity(36);
    put_u32(&mut hhea_table, 0x0001_0000);
    put_i16(&mut hhea_table, ascent);
    put_i16(&mut hhea_table, descent);
    put_i16(&mut hhea_table, leading);
    put_u16(&mut hhea_table, max_advance);
    put_i16(&mut hhea_table, global_bbox[0]);
    put_i16(&mut hhea_table, 0);
    put_i16(&mut hhea_table, global_bbox[2]);
    put_i16(&mut hhea_table, 1); // caretSlopeRise
    put_i16(&mut hhea_table, 0); // caretSlopeRun
    put_i16(&mut hhea_table, 0); // caretOffset
    for _ in 0..4 {
        put_i16(&mut hhea_table, 0); // reserved
    }
    put_i16(&mut hhea_table, 0); // metricDataFormat
    put_u16(&mut hhea_table, num_glyphs); // numberOfHMetrics

    // Build `maxp` (version 1.0, 32 bytes).
    let mut maxp_table = Vec::with_capacity(32);
    put_u32(&mut maxp_table, 0x0001_0000);
    put_u16(&mut maxp_table, num_glyphs);
    put_u16(&mut maxp_table, max_points);
    put_u16(&mut maxp_table, max_contours);
    for _ in 0..11 {
        put_u16(&mut maxp_table, 0);
    }

    // Build `OS/2` (version 4, 96 bytes) with actual character bounds.
    let (first_char, last_char) = glyphs
        .iter()
        .filter_map(|g| g.code.filter(|&c| c < 0xFFFF))
        .fold((u16::MAX, 0u16), |(lo, hi), c| (lo.min(c), hi.max(c)));
    let (first_char, last_char) = if first_char <= last_char {
        (first_char, last_char)
    } else {
        (0x0020, 0x0020)
    };
    let os2_table = build_os2(
        ascent, descent, leading, bold, italic, first_char, last_char,
    );

    // Build `name`.
    let subfamily = match (bold, italic) {
        (true, true) => "Bold Italic",
        (true, false) => "Bold",
        (false, true) => "Italic",
        (false, false) => "Regular",
    };
    let name_table = build_name(family, subfamily);

    // Build `post` (version 3.0, 32 bytes).
    let mut post_table = Vec::with_capacity(32);
    put_u32(&mut post_table, 0x0003_0000);
    put_u32(&mut post_table, 0); // italicAngle
    put_i16(&mut post_table, -100); // underlinePosition
    put_i16(&mut post_table, 50); // underlineThickness
    put_u32(&mut post_table, 0); // isFixedPitch
    for _ in 0..4 {
        put_u32(&mut post_table, 0);
    }

    // Assemble SFNT container with tables sorted by tag.
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"OS/2", os2_table),
        (*b"cmap", cmap_table),
        (*b"glyf", glyf_table),
        (*b"head", head_table),
        (*b"hhea", hhea_table),
        (*b"hmtx", hmtx_table),
        (*b"loca", loca_table),
        (*b"maxp", maxp_table),
        (*b"name", name_table),
        (*b"post", post_table),
    ];
    if let Some(layout) = &font.layout
        && !layout.kerning.is_empty()
        && let Some(kern_table) = build_kern(&glyphs, &layout.kerning, font.version)
    {
        tables.push((*b"kern", kern_table));
    }
    tables.sort_by_key(|(tag, _)| *tag);

    let num_tables = tables.len() as u16;
    let entry_selector = (num_tables as u32).ilog2() as u16;
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = num_tables * 16 - search_range;

    let mut sfnt = Vec::new();
    put_u32(&mut sfnt, 0x0001_0000); // sfntVersion (TrueType)
    put_u16(&mut sfnt, num_tables);
    put_u16(&mut sfnt, search_range);
    put_u16(&mut sfnt, entry_selector);
    put_u16(&mut sfnt, range_shift);

    let mut offset = 12 + usize::from(num_tables) * 16;
    let mut head_offset = 0usize;
    for (tag, data) in &tables {
        if tag == b"head" {
            head_offset = offset;
        }
        sfnt.extend_from_slice(tag);
        put_u32(&mut sfnt, table_checksum(data));
        put_u32(&mut sfnt, offset as u32);
        put_u32(&mut sfnt, data.len() as u32);
        offset += (data.len() + 3) & !3;
    }
    for (_, data) in &tables {
        sfnt.extend_from_slice(data);
        while !sfnt.len().is_multiple_of(4) {
            sfnt.push(0);
        }
    }

    // Write `head.checkSumAdjustment` = 0xB1B0AFBA - whole-file checksum.
    let adjustment = 0xB1B0_AFBAu32.wrapping_sub(table_checksum(&sfnt));
    sfnt[head_offset + 8..head_offset + 12].copy_from_slice(&adjustment.to_be_bytes());
    Ok(sfnt)
}

fn build_cmap(glyphs: &[EncodedGlyph]) -> Vec<u8> {
    let mut map: Vec<(u16, u16)> = glyphs
        .iter()
        .enumerate()
        .filter_map(|(gid, g)| g.code.filter(|&c| c < 0xFFFF).map(|c| (c, gid as u16)))
        .collect();
    map.sort_by_key(|&(code, _)| code);
    map.dedup_by_key(|(code, _)| *code);

    // Group contiguous (code, gid) runs into format-4 segments.
    let mut segments: Vec<(u16, u16, i16)> = Vec::new(); // (start, end, idDelta)
    for (code, gid) in map {
        let delta = gid.wrapping_sub(code) as i16;
        if let Some(last) = segments.last_mut()
            && code == last.1 + 1
            && delta == last.2
        {
            last.1 = code;
            continue;
        }
        segments.push((code, code, delta));
    }
    // Required sentinel segment.
    segments.push((0xFFFF, 0xFFFF, 1));

    let seg_count = segments.len() as u16;
    let seg_count_x2 = seg_count * 2;
    let entry_selector = (seg_count as u32).ilog2() as u16;
    let search_range = (1u16 << entry_selector) * 2;
    let range_shift = seg_count_x2 - search_range;

    let mut sub = Vec::new();
    put_u16(&mut sub, 4); // format 4
    let sub_len = 16 + usize::from(seg_count) * 8;
    put_u16(&mut sub, sub_len as u16);
    put_u16(&mut sub, 0); // language
    put_u16(&mut sub, seg_count_x2);
    put_u16(&mut sub, search_range);
    put_u16(&mut sub, entry_selector);
    put_u16(&mut sub, range_shift);
    for &(_, end, _) in &segments {
        put_u16(&mut sub, end);
    }
    put_u16(&mut sub, 0); // reservedPad
    for &(start, _, _) in &segments {
        put_u16(&mut sub, start);
    }
    for &(_, _, delta) in &segments {
        put_i16(&mut sub, delta);
    }
    for _ in &segments {
        put_u16(&mut sub, 0); // idRangeOffset = 0
    }

    let mut cmap = Vec::new();
    put_u16(&mut cmap, 0); // version
    put_u16(&mut cmap, 1); // numTables
    // Platform 3 (Windows), Encoding 1 (Unicode BMP).
    put_u16(&mut cmap, 3);
    put_u16(&mut cmap, 1);
    put_u32(&mut cmap, 12); // offset to subtable
    cmap.extend_from_slice(&sub);
    cmap
}

fn build_os2(
    ascent: i16,
    descent: i16,
    leading: i16,
    bold: bool,
    italic: bool,
    first_char: u16,
    last_char: u16,
) -> Vec<u8> {
    let mut os2 = Vec::with_capacity(96);
    put_u16(&mut os2, 4); // version 4
    put_i16(&mut os2, UNITS_PER_EM / 2); // xAvgCharWidth
    put_u16(&mut os2, if bold { 700 } else { 400 }); // usWeightClass
    put_u16(&mut os2, 5); // usWidthClass (normal)
    put_u16(&mut os2, 0); // fsType
    for v in [
        1331i16, 1434, 0, 286, 1331, 1434, 0, 983, 102, 530, // sub/super/strike
    ] {
        put_i16(&mut os2, v);
    }
    put_i16(&mut os2, 0); // sFamilyClass
    os2.extend_from_slice(&[0u8; 10]); // panose
    for _ in 0..4 {
        put_u32(&mut os2, 0); // ulUnicodeRange1..4
    }
    os2.extend_from_slice(b"OHRO"); // achVendID
    let fs_selection = match (bold, italic) {
        (true, true) => 0x0021,
        (true, false) => 0x0020,
        (false, true) => 0x0001,
        (false, false) => 0x0040, // REGULAR
    };
    put_u16(&mut os2, fs_selection);
    put_u16(&mut os2, first_char); // usFirstCharIndex
    put_u16(&mut os2, last_char); // usLastCharIndex
    put_i16(&mut os2, ascent); // sTypoAscender
    put_i16(&mut os2, descent); // sTypoDescender
    put_i16(&mut os2, leading); // sTypoLineGap
    put_u16(&mut os2, ascent.max(0) as u16); // usWinAscent
    put_u16(&mut os2, descent.unsigned_abs()); // usWinDescent
    put_u32(&mut os2, 1); // ulCodePageRange1 (Latin 1)
    put_u32(&mut os2, 0); // ulCodePageRange2
    put_i16(&mut os2, (ascent * 5) / 8); // sxHeight
    put_i16(&mut os2, (ascent * 7) / 8); // sCapHeight
    put_u16(&mut os2, 0); // usDefaultChar
    put_u16(&mut os2, 0x0020); // usBreakChar
    put_u16(&mut os2, 0); // usMaxContext
    os2
}

fn build_kern(
    glyphs: &[EncodedGlyph],
    kerning: &[swf::KerningRecord],
    font_version: u8,
) -> Option<Vec<u8>> {
    let mut code_to_gid: HashMap<u16, u16> = HashMap::with_capacity(glyphs.len());
    for (gid, g) in glyphs.iter().enumerate() {
        if let Some(code) = g.code.filter(|&c| c < 0xFFFF) {
            code_to_gid.entry(code).or_insert(gid as u16);
        }
    }
    let mut pairs: Vec<(u16, u16, i16)> = Vec::new();
    for rec in kerning {
        let Some(&left) = code_to_gid.get(&rec.left_code) else {
            continue;
        };
        let Some(&right) = code_to_gid.get(&rec.right_code) else {
            continue;
        };
        let value = scale_coord(rec.adjustment.get(), font_version);
        if value != 0 {
            pairs.push((left, right, value));
        }
    }
    if pairs.is_empty() {
        return None;
    }
    pairs.sort_by_key(|&(l, r, _)| (l, r));
    pairs.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    // Format-0 kern subtable length is u16, so at most 10,920 pairs fit.
    const MAX_PAIRS: usize = (u16::MAX as usize - 14) / 6;
    if pairs.len() > MAX_PAIRS {
        pairs.truncate(MAX_PAIRS);
    }

    let n_pairs = pairs.len() as u16;
    let entry_selector = (n_pairs as u32).ilog2() as u16;
    let search_range = (1u16 << entry_selector) * 6;
    let range_shift = n_pairs * 6 - search_range;
    let subtable_len = 14 + n_pairs * 6;

    let mut out = Vec::with_capacity(4 + usize::from(subtable_len));
    // kern header: version = 0, nTables = 1
    put_u16(&mut out, 0);
    put_u16(&mut out, 1);
    // subtable header: version = 0, length, coverage = 1 (horizontal format 0)
    put_u16(&mut out, 0);
    put_u16(&mut out, subtable_len);
    put_u16(&mut out, 1);
    // format 0 header
    put_u16(&mut out, n_pairs);
    put_u16(&mut out, search_range);
    put_u16(&mut out, entry_selector);
    put_u16(&mut out, range_shift);
    for (left, right, value) in pairs {
        put_u16(&mut out, left);
        put_u16(&mut out, right);
        put_i16(&mut out, value);
    }
    Some(out)
}

fn build_name(family: &str, subfamily: &str) -> Vec<u8> {
    let full = if subfamily == "Regular" {
        family.to_string()
    } else {
        format!("{family} {subfamily}")
    };
    let ps = full.replace(' ', "-");
    let entries: [(u16, &str); 6] = [
        (1, family),
        (2, subfamily),
        (3, &full),
        (4, &full),
        (5, "Version 1.0"),
        (6, &ps),
    ];
    let mut storage = Vec::new();
    let mut records = Vec::new();
    for (name_id, text) in entries {
        let offset = storage.len() as u16;
        for unit in text.encode_utf16() {
            put_u16(&mut storage, unit);
        }
        let length = (storage.len() as u16) - offset;
        records.push((name_id, length, offset));
    }
    let header_len = 6 + records.len() * 12;
    let mut out = Vec::with_capacity(header_len + storage.len());
    put_u16(&mut out, 0); // format 0
    put_u16(&mut out, records.len() as u16);
    put_u16(&mut out, header_len as u16);
    for (name_id, length, offset) in records {
        put_u16(&mut out, 3); // Windows
        put_u16(&mut out, 1); // Unicode BMP
        put_u16(&mut out, 0x0409); // en-US
        put_u16(&mut out, name_id);
        put_u16(&mut out, length);
        put_u16(&mut out, offset);
    }
    out.extend_from_slice(&storage);
    out
}

fn table_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let (chunks, rem) = data.as_chunks::<4>();
    for c in chunks {
        sum = sum.wrapping_add(u32::from_be_bytes(*c));
    }
    if !rem.is_empty() {
        let mut tail = [0u8; 4];
        tail[..rem.len()].copy_from_slice(rem);
        sum = sum.wrapping_add(u32::from_be_bytes(tail));
    }
    sum
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_i16(out: &mut Vec<u8>, v: i16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use ruffle_core::font::{FontFace, FontFileData};
    use ruffle_core::swf::{
        FontLayout, Glyph, Language, Point, PointDelta, StyleChangeData, Twips,
    };

    #[test]
    fn encodes_a_define_font_3_glyph_into_a_valid_ttf() {
        let square = vec![
            ShapeRecord::StyleChange(Box::new(StyleChangeData {
                move_to: Some(Point::new(Twips::new(0), Twips::new(-10000))),
                fill_style_0: Some(1),
                fill_style_1: None,
                line_style: None,
                new_styles: None,
            })),
            ShapeRecord::StraightEdge {
                delta: PointDelta::new(Twips::new(10000), Twips::new(0)),
            },
            ShapeRecord::StraightEdge {
                delta: PointDelta::new(Twips::new(0), Twips::new(10000)),
            },
            ShapeRecord::StraightEdge {
                delta: PointDelta::new(Twips::new(-10000), Twips::new(0)),
            },
            ShapeRecord::StraightEdge {
                delta: PointDelta::new(Twips::new(0), Twips::new(-10000)),
            },
        ];
        let font = swf::Font {
            version: 3,
            id: 1,
            name: SwfStr::from_utf8_str("SWTOREuro"),
            language: Language::Latin,
            layout: Some(FontLayout {
                ascent: 16000,
                descent: 4000,
                leading: 480,
                kerning: Vec::new(),
            }),
            glyphs: vec![Glyph {
                shape_records: square,
                code: u16::from(b'A'),
                advance: 12000,
                bounds: None,
            }],
            flags: FontFlag::HAS_LAYOUT | FontFlag::HAS_WIDE_CODES,
        };
        let ttf = encode_ttf(&font, "SWTOREuro").expect("encode_ttf should succeed");
        let face = FontFace::new(FontFileData::new_shared(Arc::new(ttf)), 0)
            .expect("ttf_parser should accept the generated TTF");
        assert!(face.get_glyph('A').is_some());
    }

    #[test]
    #[ignore]
    fn converts_real_swtor_fonts_gfx_to_ttf() {
        let path = std::env::var("OPENHERO_FONTS_GFX")
            .unwrap_or_else(|_| "/tmp/swtor_fonts_test/resources/gfx/fonts/swtor_fonts.gfx".into());
        let raw = std::fs::read(&path).expect("swtor_fonts.gfx should be readable");
        let (swf, _) = crate::convert::convert(&raw, |_| None).expect("convert should succeed");
        let ttf = extract_ttf(&swf, "SWTOREuro", false, false).expect("SWTOREuro should extract");
        if let Ok(out) = std::env::var("OPENHERO_DUMP_TTF") {
            std::fs::write(&out, &ttf).expect("write ttf");
        }
        let face = FontFace::new(FontFileData::new_shared(Arc::new(ttf)), 0)
            .expect("ttf_parser should parse real SWTOREuro TTF");
        for ch in ['A', 'B', 'O', 'e', 'g', '8', '0', ' '] {
            assert!(face.get_glyph(ch).is_some(), "missing glyph for {ch:?}");
        }
    }
}
