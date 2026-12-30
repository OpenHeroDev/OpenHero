//! The words on cast bars and nameplates.
//!
//! [`Font`] holds the outlines of SWTOREuro from the game's font library.
//! [`TextLayout`] places letters the way SWTOR's text boxes do, and
//! [`TextLayout::draw`] turns them into a picture at the size they have on
//! the screen, with the dark outline that SWTOR calls a glow.
//!
//! Every box here has a colour and is not bold. SWTOR applies the box's own
//! format after the markup, so the only markup that shows is a letter size
//! and a line break.

use std::collections::HashMap;

use bevy::math::{Rect, Vec2};
use swf::{ShapeRecord, Tag};

use super::art::{Picture, log_once};

/// The font of every label in SWTOR's interface.
const FAMILY: &str = "SWTOREuro";
/// The empty border inside a Flash text box, on each side.
const GUTTER: f32 = 2.0;
/// The letter size of text that sets none.
const DEFAULT_SIZE: f32 = 12.0;
/// The colour SWTOR's interface shows when a colour's name is unknown.
const UNKNOWN_COLOUR: [u8; 3] = [255, 0, 255];
/// The largest side of a text picture, in pixels.
const MAX_SIDE: f32 = 2048.0;

/// One letter: its width and its outline as straight lines. All lengths are
/// parts of the letter size.
#[derive(Debug, Clone, Default)]
struct Glyph {
    advance: f32,
    lines: Vec<(Vec2, Vec2)>,
    bounds: Option<Rect>,
}

/// The regular face of SWTOR's interface font.
#[derive(Debug, Default)]
pub(crate) struct Font {
    ascent: f32,
    descent: f32,
    glyphs: HashMap<u16, Glyph>,
}

impl Font {
    /// Read the font from the game's font library, as plain SWF bytes.
    pub(crate) fn read(library: &[u8]) -> Result<Self, String> {
        let buffer = swf::decompress_swf(library).map_err(|e| e.to_string())?;
        let parsed = swf::parse_swf(&buffer).map_err(|e| e.to_string())?;
        let encoding = swf::SwfStr::encoding_for_version(parsed.header.version());
        for tag in &parsed.tags {
            let Tag::DefineFont2(font) = tag else {
                continue;
            };
            if font.glyphs.is_empty()
                || font.flags.contains(swf::FontFlag::IS_BOLD)
                || font.flags.contains(swf::FontFlag::IS_ITALIC)
                || !font
                    .name
                    .to_string_lossy(encoding)
                    .eq_ignore_ascii_case(FAMILY)
            {
                continue;
            }
            // The third version of the tag has 20 times finer outlines.
            let em = if font.version >= 3 { 20480.0 } else { 1024.0 };
            let (ascent, descent) = font.layout.as_ref().map_or((0.8, 0.2), |layout| {
                (
                    f32::from(layout.ascent) / em,
                    f32::from(layout.descent) / em,
                )
            });
            return Ok(Self {
                ascent,
                descent,
                glyphs: font
                    .glyphs
                    .iter()
                    .map(|glyph| (glyph.code, read_glyph(glyph, em)))
                    .collect(),
            });
        }
        Err(format!("the font library has no {FAMILY}"))
    }

    fn glyph(&self, code: u16) -> Option<&Glyph> {
        self.glyphs.get(&code)
    }
}

fn read_glyph(glyph: &swf::Glyph, em: f32) -> Glyph {
    const CURVE_STEPS: u8 = 6;
    let units = |x: swf::Twips, y: swf::Twips| Vec2::new(x.get() as f32, y.get() as f32) / em;
    let mut lines = Vec::new();
    let mut pen = Vec2::ZERO;
    for record in &glyph.shape_records {
        match record {
            ShapeRecord::StyleChange(change) => {
                if let Some(to) = &change.move_to {
                    pen = units(to.x, to.y);
                }
            }
            ShapeRecord::StraightEdge { delta } => {
                let to = pen + units(delta.dx, delta.dy);
                lines.push((pen, to));
                pen = to;
            }
            ShapeRecord::CurvedEdge {
                control_delta,
                anchor_delta,
            } => {
                let control = pen + units(control_delta.dx, control_delta.dy);
                let end = control + units(anchor_delta.dx, anchor_delta.dy);
                let start = pen;
                for step in 1..=CURVE_STEPS {
                    let t = f32::from(step) / f32::from(CURVE_STEPS);
                    let to = start.lerp(control, t).lerp(control.lerp(end, t), t);
                    lines.push((pen, to));
                    pen = to;
                }
                pen = end;
            }
        }
    }
    Glyph {
        advance: f32::from(glyph.advance) / em,
        bounds: lines
            .iter()
            .map(|(a, b)| Rect::from_corners(*a, *b))
            .reduce(|a, b| a.union(b)),
        lines,
    }
}

/// The dark or coloured outline of a label.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glow {
    pub(crate) colour: [u8; 3],
    pub(crate) alpha: f32,
    /// How far the outline spreads, in the movie's pixels.
    pub(crate) blur: f32,
    pub(crate) strength: f32,
    /// How many times the outline is smoothed.
    pub(crate) passes: u8,
}

impl Glow {
    /// SWTOR's first glow style. Every label of a cast bar or a nameplate
    /// has it. That SWTOR draws it black when the box names no colour is
    /// inferred.
    pub(crate) const STYLE_1: Self = Self {
        colour: [0, 0, 0],
        alpha: 0.9,
        blur: 1.5,
        strength: 6.0,
        passes: 1,
    };

    /// The glow SWTOR adds by itself: light text gets one, dark text does
    /// not.
    pub(crate) fn automatic(colour: [u8; 3]) -> Option<Self> {
        let [r, g, b] = colour.map(f32::from);
        let light = (0.299 * r * r + 0.587 * g * g + 0.114 * b * b).sqrt();
        (light > 127.5).then_some(Self::STYLE_1)
    }
}

/// STYLE TABLE. The numbered text styles that cast bars use. Nameplates use
/// no numbered style. Add the other windows' styles here when they move to
/// Bevy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FontStyle {
    /// Style 16, the ability's name and the time.
    CastText,
    /// Style 25, the word that says why a cast ended.
    CastWord,
    /// Style 29, the name and the time after a cast was stopped.
    CastStopped,
}

impl FontStyle {
    /// The name of the style's colour in the game's colour table.
    fn colour_name(self) -> &'static str {
        match self {
            Self::CastText => "clr.font.cyan_extremely_light",
            Self::CastWord => "clr.font.alert_extra_light",
            Self::CastStopped => "clr.font.alert_light",
        }
    }

    /// The style's colour. `table` is the game's colour table as a flat list
    /// of a name, its colour, the next name and so on.
    pub(crate) fn colour(self, table: &[String]) -> [u8; 3] {
        let name = self.colour_name();
        table
            .as_chunks::<2>()
            .0
            .iter()
            .find(|pair| pair[0] == name)
            .and_then(|pair| u32::from_str_radix(pair[1].trim(), 16).ok())
            .map_or(UNKNOWN_COLOUR, |rgb| {
                [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
            })
    }
}

/// How lines stand beside each other in their box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// How a box grows with its text. The box's position is the text's left
/// edge, its centre or its right edge.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum BoxWidth {
    #[default]
    GrowRight,
    GrowBoth,
    GrowLeft,
    /// The box has this width. Text that is longer ends in three dots.
    Fixed(f32),
}

/// Which part of the text stands at the box's position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Vertical {
    #[default]
    Top,
    Center,
    Bottom,
}

/// How one label looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextBox {
    /// The letter size. Without one, the markup sets the size.
    pub(crate) size: Option<f32>,
    pub(crate) colour: [u8; 3],
    pub(crate) glow: Option<Glow>,
    /// Extra space after every letter.
    pub(crate) letter_spacing: f32,
    pub(crate) align: Align,
    pub(crate) width: BoxWidth,
    pub(crate) vertical: Vertical,
}

impl TextBox {
    /// A box in one colour, with the glow SWTOR gives that colour.
    pub(crate) fn new(size: Option<f32>, colour: [u8; 3]) -> Self {
        Self {
            size,
            colour,
            glow: Glow::automatic(colour),
            letter_spacing: 0.0,
            align: Align::Left,
            width: BoxWidth::GrowRight,
            vertical: Vertical::Top,
        }
    }

    /// The name box of a nameplate. Its position is the text's lower left
    /// corner, and its lines are centred.
    pub(crate) fn nameplate(colour: [u8; 3]) -> Self {
        Self {
            glow: Some(Glow::STYLE_1),
            letter_spacing: 1.0,
            align: Align::Center,
            vertical: Vertical::Bottom,
            ..Self::new(None, colour)
        }
    }
}

/// One letter in its place.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Letter {
    code: u16,
    size: f32,
    /// The start of the letter on its base line, from the box's position.
    at: Vec2,
}

/// A label's letters in their places.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextLayout {
    /// The box around the text, from the box's position.
    pub(crate) bounds: Rect,
    /// The size of the text without the box's empty border.
    pub(crate) text_size: Vec2,
    letters: Vec<Letter>,
    colour: [u8; 3],
    glow: Option<Glow>,
}

impl TextLayout {
    /// Place `text`, which can hold `<font size='24'>` and `<br>`. A name
    /// from the game must go through [`escape`] first.
    pub(crate) fn new(font: &Font, style: &TextBox, text: &str) -> Self {
        let mut lines = read_markup(text, style.size);
        if let BoxWidth::Fixed(width) = style.width {
            for line in &mut lines {
                abbreviate(font, line, style.letter_spacing, width - GUTTER * 2.0);
            }
        }
        let widths: Vec<f32> = lines
            .iter()
            .map(|line| line_width(font, line, style.letter_spacing))
            .collect();
        let heights: Vec<f32> = lines
            .iter()
            .map(|line| {
                let size = line.iter().map(|(_, size)| *size).reduce(f32::max);
                size.unwrap_or(style.size.unwrap_or(DEFAULT_SIZE))
            })
            .collect();
        let text_size = Vec2::new(
            widths.iter().copied().fold(0.0, f32::max),
            heights.iter().sum::<f32>() * (font.ascent + font.descent),
        );
        let mut size = text_size + Vec2::splat(GUTTER * 2.0);
        let x = match style.width {
            BoxWidth::GrowRight => 0.0,
            BoxWidth::GrowBoth => size.x * -0.5,
            BoxWidth::GrowLeft => -size.x,
            BoxWidth::Fixed(width) => {
                size.x = width;
                0.0
            }
        };
        let y = match style.vertical {
            Vertical::Top => 0.0,
            Vertical::Center => size.y * -0.5,
            Vertical::Bottom => -size.y,
        };
        let min = Vec2::new(x, y);
        let mut letters = Vec::new();
        let mut top = min.y + GUTTER;
        for ((line, width), height) in lines.iter().zip(&widths).zip(&heights) {
            let room = size.x - GUTTER * 2.0 - width;
            let mut pen = min.x
                + GUTTER
                + match style.align {
                    Align::Left => 0.0,
                    Align::Center => room * 0.5,
                    Align::Right => room,
                };
            let base = top + height * font.ascent;
            for (code, size) in line {
                letters.push(Letter {
                    code: *code,
                    size: *size,
                    at: Vec2::new(pen, base),
                });
                pen += advance(font, *code, *size, style.letter_spacing);
            }
            top += height * (font.ascent + font.descent);
        }
        Self {
            bounds: Rect {
                min,
                max: min + size,
            },
            text_size,
            letters,
            colour: style.colour,
            glow: style.glow,
        }
    }

    /// Draw the letters with `scale` pixels for each of the movie's pixels.
    /// Returns the picture and where its top left corner is, in pixels from
    /// the box's position. Text with nothing to see gives no picture.
    pub(crate) fn draw(&self, font: &Font, scale: f32) -> Option<(Picture, Vec2)> {
        let spots: Vec<(&Glyph, f32, Vec2, Rect)> = self
            .letters
            .iter()
            .filter_map(|letter| {
                let glyph = font.glyph(letter.code)?;
                let size = letter.size * scale;
                let at = letter.at * scale;
                let bounds = glyph.bounds?;
                let bounds = Rect {
                    min: (bounds.min * size + at).floor(),
                    max: (bounds.max * size + at).ceil(),
                };
                Some((glyph, size, at, bounds))
            })
            .collect();
        let ink = spots.iter().map(|s| s.3).reduce(|a, b| a.union(b))?;
        let margin = self.glow.map_or(0.0, |glow| {
            (glow.blur * scale * 0.5 * f32::from(glow.passes)).ceil() + 1.0
        });
        let area = ink.inflate(margin);
        let size = area.size();
        if !(size.x >= 1.0 && size.y >= 1.0 && size.x <= MAX_SIDE && size.y <= MAX_SIDE) {
            log_once(format!(
                "a label of {} by {} pixels was left out",
                size.x, size.y
            ));
            return None;
        }
        let (width, height) = (size.x as usize, size.y as usize);
        let mut ink = vec![0.0f32; width * height];
        for (glyph, size, at, bounds) in spots {
            let mut tile = Coverage::new(bounds.width() as usize, bounds.height() as usize);
            for (a, b) in &glyph.lines {
                tile.line(*a * size + at - bounds.min, *b * size + at - bounds.min);
            }
            let corner = bounds.min - area.min;
            let (left, top) = (corner.x as usize, corner.y as usize);
            tile.each(|x, y, cover| {
                if let Some(px) = ink.get_mut((top + y) * width + left + x) {
                    *px = cover + *px * (1.0 - cover);
                }
            });
        }
        let glow = self.glow.map(|glow| {
            let mut spread = ink.clone();
            for _ in 0..glow.passes {
                spread = blur(&spread, width, height, 1, glow.blur * scale);
                spread = blur(&spread, width, height, width, glow.blur * scale);
            }
            (glow, spread)
        });
        let mut rgba = Vec::with_capacity(width * height * 4);
        for (i, cover) in ink.iter().enumerate() {
            let (glow_colour, glow_alpha) =
                glow.as_ref().map_or(([0; 3], 0.0), |(glow, spread)| {
                    let alpha = glow.alpha * (spread[i] * glow.strength).clamp(0.0, 1.0);
                    (glow.colour, alpha * (1.0 - cover))
                });
            for c in 0..3 {
                let ink = f32::from(self.colour[c]) * cover;
                let edge = f32::from(glow_colour[c]) * glow_alpha;
                rgba.push((ink + edge).round() as u8);
            }
            rgba.push(((cover + glow_alpha) * 255.0).round() as u8);
        }
        Some((Picture::new(width as u32, height as u32, rgba), area.min))
    }
}

fn advance(font: &Font, code: u16, size: f32, spacing: f32) -> f32 {
    font.glyph(code).map_or(0.0, |g| g.advance * size) + spacing
}

fn line_width(font: &Font, line: &[(u16, f32)], spacing: f32) -> f32 {
    line.iter()
        .map(|(code, size)| advance(font, *code, *size, spacing))
        .sum()
}

/// Shorten a line that is too wide, and end it in three dots.
///
/// INFERRED: SWTOR's client does the cut itself, and where it cuts was not
/// found. This keeps as many letters as fit together with the dots.
fn abbreviate(font: &Font, line: &mut Vec<(u16, f32)>, spacing: f32, width: f32) {
    if line_width(font, line, spacing) <= width {
        return;
    }
    let dot = u16::from(b'.');
    let size = line.first().map_or(DEFAULT_SIZE, |(_, size)| *size);
    let room = width - advance(font, dot, size, spacing) * 3.0;
    let mut used = 0.0;
    let mut keep = 0;
    for (code, size) in line.iter() {
        used += advance(font, *code, *size, spacing);
        if used > room {
            break;
        }
        keep += 1;
    }
    line.truncate(keep);
    line.extend([(dot, size); 3]);
}

/// Make a name safe to put between markup.
pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Split marked up text into lines of letters with their sizes. `size`
/// replaces every size in the markup.
fn read_markup(text: &str, size: Option<f32>) -> Vec<Vec<(u16, f32)>> {
    let mut lines = vec![Vec::new()];
    let mut sizes: Vec<f32> = Vec::new();
    let push = |lines: &mut Vec<Vec<(u16, f32)>>, sizes: &[f32], c: char| {
        let size = size.or(sizes.last().copied()).unwrap_or(DEFAULT_SIZE);
        let mut units = [0u16; 2];
        if let Some(line) = lines.last_mut() {
            line.extend(c.encode_utf16(&mut units).iter().map(|unit| (*unit, size)));
        }
    };
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && let Some(end) = rest.find('>')
        {
            let tag = rest[1..end]
                .trim()
                .trim_end_matches('/')
                .to_ascii_lowercase();
            let name = tag.split_whitespace().next().unwrap_or_default();
            match name {
                "br" => lines.push(Vec::new()),
                "font" => {
                    let above = sizes.last().copied().unwrap_or(DEFAULT_SIZE);
                    sizes.push(font_size(&tag).unwrap_or(above));
                }
                "/font" => {
                    sizes.pop();
                }
                _ => {}
            }
            rest = &rest[end + 1..];
            continue;
        }
        if c == '&' {
            let entity = [
                ("&lt;", '<'),
                ("&gt;", '>'),
                ("&amp;", '&'),
                ("&quot;", '"'),
                ("&apos;", '\''),
                ("&nbsp;", '\u{a0}'),
            ]
            .into_iter()
            .find(|(name, _)| rest.starts_with(name));
            if let Some((name, meant)) = entity {
                push(&mut lines, &sizes, meant);
                rest = &rest[name.len()..];
                continue;
            }
        }
        match c {
            '\n' | '\r' => lines.push(Vec::new()),
            c => push(&mut lines, &sizes, c),
        }
        rest = &rest[c.len_utf8()..];
    }
    lines
}

/// The number in a font tag's `size` attribute.
fn font_size(tag: &str) -> Option<f32> {
    let after = tag.split_once("size=")?.1;
    let number: String = after
        .trim_start_matches(['\'', '"'])
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    number.parse().ok().filter(|size| *size > 0.0)
}

/// Finds how much of each pixel a closed outline covers.
///
/// Every line adds its signed area to the pixels it crosses. The running sum
/// along a row is then the covered part of each pixel.
struct Coverage {
    width: usize,
    height: usize,
    /// One row has two pixels more than the picture, for lines that end on
    /// its right edge.
    sums: Vec<f32>,
}

impl Coverage {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            sums: vec![0.0; (width + 2) * height],
        }
    }

    fn line(&mut self, a: Vec2, b: Vec2) {
        if a.y == b.y {
            return;
        }
        let (sign, a, b) = if a.y < b.y { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (b.x - a.x) / (b.y - a.y);
        let end = (b.y.ceil().max(0.0) as usize).min(self.height);
        for y in a.y.max(0.0) as usize..end {
            let top = a.y.max(y as f32);
            let bottom = b.y.min(y as f32 + 1.0);
            if bottom <= top {
                continue;
            }
            let from = a.x + (top - a.y) * slope;
            let to = a.x + (bottom - a.y) * slope;
            self.span(y, from.min(to), from.max(to), sign * (bottom - top));
        }
    }

    /// Add a piece of a line that lies within one row, from `left` to
    /// `right`. `area` is its height with its direction.
    fn span(&mut self, y: usize, left: f32, right: f32, area: f32) {
        let limit = self.width as f32;
        let (left, right) = (left.clamp(0.0, limit), right.clamp(0.0, limit));
        let row = y * (self.width + 2);
        let first = left as usize;
        let last = right as usize;
        for x in first..=last {
            // The share of the piece that crosses this pixel's column.
            let start = left.max(x as f32);
            let stop = right.min(x as f32 + 1.0);
            let share = if right > left {
                (stop - start) / (right - left)
            } else {
                1.0
            };
            let part = area * share;
            // The pixel is covered from the line to its right edge.
            let covered = 1.0 - ((start + stop) * 0.5 - x as f32);
            self.sums[row + x] += part * covered;
            self.sums[row + x + 1] += part * (1.0 - covered);
        }
    }

    /// Call `draw` with the column, the row and the covered part of every
    /// pixel that is touched.
    fn each(&self, mut draw: impl FnMut(usize, usize, f32)) {
        for y in 0..self.height {
            let row = y * (self.width + 2);
            let mut sum = 0.0;
            for x in 0..self.width {
                sum += self.sums[row + x];
                let cover = sum.abs().min(1.0);
                if cover > 0.001 {
                    draw(x, y, cover);
                }
            }
        }
    }
}

/// Smooth along one direction with a box `full` pixels wide. `step` is 1
/// along a row and the width along a column.
fn blur(from: &[f32], width: usize, height: usize, step: usize, full: f32) -> Vec<f32> {
    if full <= 1.0 {
        return from.to_vec();
    }
    let radius = (full - 1.0) * 0.5;
    let whole = radius.ceil() as usize - 1;
    let end_weight = radius - whole as f32;
    let along = if step == 1 { width } else { height };
    let mut to = vec![0.0; from.len()];
    for (i, out) in to.iter_mut().enumerate() {
        let place = if step == 1 { i % width } else { i / width };
        let mut sum = from[i];
        for reach in 1..=whole + 1 {
            let weight = if reach > whole { end_weight } else { 1.0 };
            if place >= reach {
                sum += from[i - reach * step] * weight;
            }
            if place + reach < along {
                sum += from[i + reach * step] * weight;
            }
        }
        *out = sum / full;
    }
    to
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A font whose letters are all squares, half as wide as their size.
    pub(crate) fn square_font() -> Font {
        let corners = [
            Vec2::new(0.0, 0.0),
            Vec2::new(0.5, 0.0),
            Vec2::new(0.5, -0.5),
            Vec2::new(0.0, -0.5),
        ];
        let square = Glyph {
            advance: 0.5,
            lines: (0..4).map(|i| (corners[i], corners[(i + 1) % 4])).collect(),
            bounds: Some(Rect::new(0.0, -0.5, 0.5, 0.0)),
        };
        Font {
            ascent: 0.8,
            descent: 0.2,
            glyphs: (32..127).map(|code| (code, square.clone())).collect(),
        }
    }

    fn plain(size: f32) -> TextBox {
        TextBox::new(Some(size), [10, 10, 10])
    }

    fn near(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-3
    }

    #[test]
    fn a_growing_box_is_the_text_and_its_border() {
        let font = square_font();
        let right = TextLayout::new(&font, &plain(10.0), "abcd");
        assert!(near(right.bounds.min, Vec2::ZERO));
        assert!(near(right.bounds.max, Vec2::new(24.0, 14.0)));
        let mut style = plain(10.0);
        style.width = BoxWidth::GrowLeft;
        let left = TextLayout::new(&font, &style, "abcd");
        assert!(near(left.bounds.min, Vec2::new(-24.0, 0.0)));
        style.width = BoxWidth::GrowBoth;
        style.vertical = Vertical::Center;
        let both = TextLayout::new(&font, &style, "abcd");
        assert!(near(both.bounds.min, Vec2::new(-12.0, -7.0)));
    }

    #[test]
    fn a_nameplate_takes_its_sizes_from_the_markup() {
        let font = square_font();
        let style = TextBox::nameplate([255, 0, 0]);
        let text = "<font size='24'>ab</font><br><font size='16'>&lt;c&gt;</font>";
        let layout = TextLayout::new(&font, &style, text);
        assert!(near(layout.text_size, Vec2::new(27.0, 40.0)));
        assert!(near(layout.bounds.max, Vec2::new(31.0, 0.0)));
        assert_eq!(layout.letters.len(), 5);
        // The first line is one pixel narrower and stands in the middle.
        assert!((layout.letters[0].at.x - 2.5).abs() < 1e-3);
        assert_eq!(layout.letters[2].code, u16::from(b'<'));
    }

    #[test]
    fn long_text_ends_in_three_dots_that_fit() {
        let font = square_font();
        let mut style = plain(10.0);
        style.width = BoxWidth::Fixed(34.0);
        let layout = TextLayout::new(&font, &style, "abcdefghij");
        let codes: Vec<u16> = layout.letters.iter().map(|l| l.code).collect();
        assert_eq!(codes, "abc...".encode_utf16().collect::<Vec<_>>());
        let short = TextLayout::new(&font, &style, "abcdef");
        assert_eq!(short.letters.len(), 6);
        assert_eq!(short.bounds.width(), 34.0);
    }

    #[test]
    fn escaped_names_come_back_as_written() {
        let lines = read_markup(&escape("<A & B>"), None);
        let codes: Vec<u16> = lines[0].iter().map(|l| l.0).collect();
        assert_eq!(codes, "<A & B>".encode_utf16().collect::<Vec<_>>());
    }

    #[test]
    fn a_square_covers_its_own_area() {
        let mut cover = Coverage::new(4, 4);
        let corners = [
            Vec2::new(0.5, 1.0),
            Vec2::new(3.0, 1.0),
            Vec2::new(3.0, 2.5),
            Vec2::new(0.5, 2.5),
        ];
        for i in 0..4 {
            cover.line(corners[i], corners[(i + 1) % 4]);
        }
        let mut found = HashMap::new();
        cover.each(|x, y, c| {
            found.insert((x, y), c);
        });
        let total: f32 = found.values().sum();
        assert!((total - 3.75).abs() < 1e-4);
        assert!((found[&(0, 1)] - 0.5).abs() < 1e-5);
        assert!((found[&(1, 1)] - 1.0).abs() < 1e-5);
        assert!((found[&(1, 2)] - 0.5).abs() < 1e-5);
        assert!(!found.contains_key(&(3, 1)));
    }

    #[test]
    fn a_slanted_line_covers_half_of_its_pixels() {
        let mut cover = Coverage::new(3, 3);
        let corners = [Vec2::ZERO, Vec2::new(3.0, 3.0), Vec2::new(0.0, 3.0)];
        for i in 0..3 {
            cover.line(corners[i], corners[(i + 1) % 3]);
        }
        let mut total = 0.0;
        cover.each(|_, _, c| total += c);
        assert!((total - 4.5).abs() < 1e-4);
    }

    #[test]
    fn blur_keeps_the_total_away_from_the_edges() {
        let mut row = vec![0.0; 9];
        row[4] = 1.0;
        let out = blur(&row, 9, 1, 1, 2.5);
        assert!((out.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!((out[4] - 0.4).abs() < 1e-5);
        assert!((out[3] - 0.3).abs() < 1e-5);
        assert_eq!(blur(&row, 9, 1, 1, 1.0), row);
    }

    #[test]
    fn drawn_text_has_its_colour_and_a_dark_edge() {
        let font = square_font();
        let mut style = TextBox::new(Some(20.0), [200, 220, 240]);
        assert_eq!(style.glow, Some(Glow::STYLE_1));
        let layout = TextLayout::new(&font, &style, "a");
        let (picture, corner) = layout.draw(&font, 1.0).unwrap();
        let ink = layout.letters[0].at + Vec2::new(5.0, -5.0) - corner;
        let at = |p: Vec2| {
            let i = (p.y as usize * picture.width as usize + p.x as usize) * 4;
            &picture.rgba[i..i + 4]
        };
        assert_eq!(at(ink), &[200, 220, 240, 255]);
        let edge = at(ink + Vec2::new(5.0, 0.0));
        assert_eq!(&edge[..3], &[0, 0, 0]);
        assert!(edge[3] > 100);
        style.glow = None;
        let (bare, _) = TextLayout::new(&font, &style, "a")
            .draw(&font, 1.0)
            .unwrap();
        assert_eq!((bare.width, bare.height), (10, 10));
        assert!(
            TextLayout::new(&font, &style, "")
                .draw(&font, 1.0)
                .is_none()
        );
    }

    #[test]
    fn only_light_colours_get_a_glow_by_themselves() {
        assert!(Glow::automatic([0xb2, 0xea, 0xff]).is_some());
        assert!(Glow::automatic([0, 0x1c, 0x27]).is_none());
    }

    #[test]
    fn style_colours_come_from_the_games_table() {
        let table = ["clr.font.alert", "FF0000", "clr.font.alert_light", "FF4E4E"];
        let table: Vec<String> = table.iter().map(|s| (*s).to_string()).collect();
        assert_eq!(FontStyle::CastStopped.colour(&table), [255, 78, 78]);
        assert_eq!(FontStyle::CastText.colour(&table), UNKNOWN_COLOUR);
    }
}
