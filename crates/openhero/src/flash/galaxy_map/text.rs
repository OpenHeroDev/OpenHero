//! The words on the galaxy map.
//!
//! [`Fonts`] holds the outlines of SWTOREuro, regular and bold, from the
//! game's font library. [`TextLayout`] places letters by the rules of the
//! movies' text fields. [`TextLayout::draw`] turns them into pixels at the
//! size they have on the screen, with the field's shadow or glow.
//!
//! A text field keeps its lengths in twentieths of a pixel and drops what is
//! smaller. The layout does the same, because the places where long lines
//! break depend on it.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bevy::math::{Rect, Vec2};
use swf::{ShapeRecord, Tag};

use super::types::{Filter, Pixels};

/// The font of every label on the map.
const FAMILY: &str = "SWTOREuro";
/// The steps in one pixel that a text field counts in.
const TWIPS: f32 = 20.0;
/// The empty border inside a text field, on each side, in those steps.
const GUTTER: i32 = 40;
/// The smallest height that shrinking gives to a line, in those steps.
const SMALLEST_LINE: f32 = 120.0;
/// The side of an inline picture whose address names no size. SWTOR uses it
/// for every such picture, however large the picture's file is.
const PICTURE_SIDE: f32 = 52.0;
/// The largest side of a drawn text, in physical pixels.
const MAX_SIDE: f32 = 8192.0;

/// How lines stand beside each other in their field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Where the text stands in a field that is taller than it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Vertical {
    #[default]
    Top,
    Center,
    Bottom,
}

/// Which side of a field stays in its place when the field takes the size of
/// its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum AutoSize {
    /// The field keeps its own size.
    #[default]
    None,
    Left,
    Center,
    Right,
}

/// How a text field looks. Lengths are in the field's own pixels.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextLook {
    /// The letter size.
    pub(crate) size: f32,
    /// Straight sRGB. The alpha applies to the whole text. A colour in the
    /// markup replaces only the red, green and blue.
    pub(crate) colour: [u8; 4],
    pub(crate) bold: bool,
    pub(crate) align: Align,
    pub(crate) vertical: Vertical,
    /// Extra space between two lines.
    pub(crate) leading: f32,
    /// Extra space after every letter.
    pub(crate) letter_spacing: f32,
    /// Extra space before the first line of a paragraph.
    pub(crate) indent: f32,
    /// Empty space at the left and the right of every line.
    pub(crate) margins: [f32; 2],
    /// Whether `<br>` and `<p>` start new lines.
    pub(crate) multiline: bool,
    /// Whether long lines break.
    pub(crate) wrap: bool,
    pub(crate) auto_size: AutoSize,
    /// Whether text that is too large for the field gets smaller.
    pub(crate) shrink: bool,
    /// Whether all letters show as capitals.
    pub(crate) upper: bool,
    /// The field's [`Filter::Shadow`]. Other filters have no effect here.
    pub(crate) shadow: Option<Filter>,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Default for TextLook {
    fn default() -> Self {
        Self {
            size: 12.0,
            colour: [255; 4],
            bold: false,
            align: Align::Left,
            vertical: Vertical::Top,
            leading: 0.0,
            letter_spacing: 0.0,
            indent: 0.0,
            margins: [0.0; 2],
            multiline: false,
            wrap: false,
            auto_size: AutoSize::None,
            shrink: false,
            upper: false,
            shadow: None,
            width: 100.0,
            height: 100.0,
        }
    }
}

/// The words of a text field and how they look.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextContent {
    pub(crate) look: TextLook,
    /// Whether `text` is markup. Names from the game have to be escaped
    /// before they go into markup.
    pub(crate) html: bool,
    pub(crate) text: String,
}

/// Text pixels have keys in the upper half of the numbers. The pictures of the
/// movies have far lower keys, so the two never meet.
const TEXT_KEYS: u64 = 1 << 63;

fn next_key() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(TEXT_KEYS);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Whether these pixels are a drawn text. The drawing code puts them on whole
/// pixels of the window.
pub(crate) fn is_text(pixels: &Pixels) -> bool {
    pixels.key >= TEXT_KEYS
}

/// A piece of a letter's outline, in parts of the letter size. `control` is
/// set for a curve. `side` is 1 or -1, by the side that is filled.
#[derive(Debug, Clone, Copy)]
struct Piece {
    from: Vec2,
    control: Option<Vec2>,
    to: Vec2,
    side: f32,
}

#[derive(Debug, Clone, Default)]
struct Glyph {
    advance: f32,
    pieces: Vec<Piece>,
    bounds: Option<Rect>,
}

/// One weight of the font. Lengths are in parts of the letter size.
#[derive(Debug, Clone, Default)]
struct Face {
    ascent: f32,
    descent: f32,
    /// How high `x`, `H` and `d` reach above the base line.
    heights: [f32; 3],
    glyphs: HashMap<u16, Glyph>,
}

impl Face {
    fn read(font: &swf::Font) -> Self {
        // The third version of the tag has 20 times finer outlines.
        let em = if font.version >= 3 { 20480.0 } else { 1024.0 };
        let (ascent, descent) = font.layout.as_ref().map_or((0.8, 0.2), |layout| {
            (
                f32::from(layout.ascent) / em,
                f32::from(layout.descent) / em,
            )
        });
        let glyphs = font
            .glyphs
            .iter()
            .map(|glyph| (glyph.code, read_glyph(glyph, em)))
            .collect();
        Self::new(ascent, descent, glyphs)
    }

    fn new(ascent: f32, descent: f32, glyphs: HashMap<u16, Glyph>) -> Self {
        let height = |letter: char| {
            glyphs
                .get(&(letter as u16))
                .and_then(|glyph| glyph.bounds)
                .map_or(0.0, |bounds| (-bounds.min.y).max(0.0))
        };
        Self {
            ascent,
            descent,
            heights: [height('x'), height('H'), height('d')],
            glyphs,
        }
    }

    fn glyph(&self, code: u16) -> Option<&Glyph> {
        // A font without a fixed space shows its normal space.
        self.glyphs
            .get(&code)
            .or_else(|| (code == 0xa0).then(|| self.glyphs.get(&0x20))?)
    }
}

fn read_glyph(glyph: &swf::Glyph, em: f32) -> Glyph {
    let units = |x: swf::Twips, y: swf::Twips| Vec2::new(x.get() as f32, y.get() as f32) / em;
    let side =
        |left: u32, right: u32| f32::from(u8::from(right != 0)) - f32::from(u8::from(left != 0));
    let mut pieces: Vec<Piece> = Vec::new();
    let mut pen = Vec2::ZERO;
    let (mut left, mut right) = (0, 0);
    for record in &glyph.shape_records {
        match record {
            ShapeRecord::StyleChange(change) => {
                if let Some(to) = &change.move_to {
                    pen = units(to.x, to.y);
                }
                left = change.fill_style_0.unwrap_or(left);
                right = change.fill_style_1.unwrap_or(right);
            }
            ShapeRecord::StraightEdge { delta } => {
                let to = pen + units(delta.dx, delta.dy);
                pieces.push(Piece {
                    from: pen,
                    control: None,
                    to,
                    side: side(left, right),
                });
                pen = to;
            }
            ShapeRecord::CurvedEdge {
                control_delta,
                anchor_delta,
            } => {
                let control = pen + units(control_delta.dx, control_delta.dy);
                let to = control + units(anchor_delta.dx, anchor_delta.dy);
                pieces.push(Piece {
                    from: pen,
                    control: Some(control),
                    to,
                    side: side(left, right),
                });
                pen = to;
            }
        }
    }
    Glyph {
        advance: f32::from(glyph.advance) / em,
        bounds: bounds_of(&pieces),
        pieces,
    }
}

/// The box around an outline. A curve counts with its highest and lowest
/// points, not with its control point.
fn bounds_of(pieces: &[Piece]) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;
    let mut add = |at: Vec2| {
        let point = Rect { min: at, max: at };
        bounds = Some(bounds.map_or(point, |b| Rect {
            min: b.min.min(at),
            max: b.max.max(at),
        }));
    };
    for piece in pieces {
        add(piece.from);
        add(piece.to);
        if let Some(control) = piece.control {
            for axis in 0..2 {
                let (a, b, c) = (piece.from[axis], control[axis], piece.to[axis]);
                let bend = a - 2.0 * b + c;
                let t = (a - b) / bend;
                if t > 0.0 && t < 1.0 {
                    add(on_curve(piece.from, control, piece.to, t));
                }
            }
        }
    }
    bounds
}

fn on_curve(from: Vec2, control: Vec2, to: Vec2, t: f32) -> Vec2 {
    from.lerp(control, t).lerp(control.lerp(to, t), t)
}

/// The two weights of SWTOR's interface font.
#[derive(Debug, Clone, Default)]
pub(crate) struct Fonts {
    regular: Face,
    /// `None` when the library has no bold letters. The regular ones then
    /// take their place.
    bold: Option<Face>,
}

impl Fonts {
    /// Read the font from the game's font library, as plain SWF bytes.
    pub(crate) fn read(library: &[u8]) -> Result<Self, String> {
        let buffer = swf::decompress_swf(library).map_err(|e| e.to_string())?;
        let parsed = swf::parse_swf(&buffer).map_err(|e| e.to_string())?;
        let encoding = swf::SwfStr::encoding_for_version(parsed.header.version());
        let (mut regular, mut bold) = (None, None);
        for tag in &parsed.tags {
            let Tag::DefineFont2(font) = tag else {
                continue;
            };
            if font.glyphs.is_empty()
                || font.flags.contains(swf::FontFlag::IS_ITALIC)
                || !font
                    .name
                    .to_string_lossy(encoding)
                    .eq_ignore_ascii_case(FAMILY)
            {
                continue;
            }
            let face = if font.flags.contains(swf::FontFlag::IS_BOLD) {
                &mut bold
            } else {
                &mut regular
            };
            if face.is_none() {
                *face = Some(Face::read(font));
            }
        }
        Ok(Self {
            regular: regular.ok_or_else(|| format!("the font library has no {FAMILY}"))?,
            bold,
        })
    }

    fn face(&self, bold: bool) -> &Face {
        match &self.bold {
            Some(face) if bold => face,
            _ => &self.regular,
        }
    }

    /// A font for tests. Every letter from `!` to `~` is a solid block. It is
    /// half the letter size wide with its space, and bold is 0.6 wide.
    #[cfg(test)]
    pub(crate) fn blocks() -> Self {
        let face = |advance: f32| {
            let corners = [(0.1, 0.0), (0.1, -0.7), (0.4, -0.7), (0.4, 0.0), (0.1, 0.0)]
                .map(|(x, y)| Vec2::new(x, y));
            let pieces: Vec<Piece> = corners
                .windows(2)
                .map(|pair| Piece {
                    from: pair[0],
                    control: None,
                    to: pair[1],
                    side: 1.0,
                })
                .collect();
            let mut glyphs: HashMap<u16, Glyph> = (0x21..0x7f)
                .map(|code| {
                    let glyph = Glyph {
                        advance,
                        bounds: bounds_of(&pieces),
                        pieces: pieces.clone(),
                    };
                    (code, glyph)
                })
                .collect();
            glyphs.insert(
                0x20,
                Glyph {
                    advance,
                    ..Default::default()
                },
            );
            Face::new(0.8, 0.2, glyphs)
        };
        Self {
            regular: face(0.5),
            bold: Some(face(0.6)),
        }
    }
}

/// What a letter of the text looks like.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Style {
    size: f32,
    bold: bool,
    colour: [u8; 3],
    spacing: f32,
    leading: f32,
    align: Align,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    Letter(u16),
    /// The end of a paragraph.
    Break,
    /// An inline picture, by its place in the list of pictures.
    Picture(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Item {
    what: What,
    style: Style,
}

/// An `<img>` tag.
#[derive(Debug, Clone, PartialEq)]
struct Image {
    address: String,
    /// The size it is drawn at.
    size: Vec2,
    /// How far its top is above the base line.
    ascent: f32,
}

fn push_text(items: &mut Vec<Item>, text: &str, style: Style, upper: bool) {
    let mut before = '\0';
    for letter in text.chars() {
        match letter {
            '\n' if before == '\r' => {}
            '\n' | '\r' => items.push(Item {
                what: What::Break,
                style,
            }),
            _ => {
                let mut add = |letter: char| {
                    let mut units = [0; 2];
                    // A letter outside the basic set has no glyph in any font
                    // of the game. Its two halves then take no space.
                    for code in letter.encode_utf16(&mut units) {
                        items.push(Item {
                            what: What::Letter(*code),
                            style,
                        });
                    }
                };
                if upper {
                    letter.to_uppercase().for_each(&mut add);
                } else {
                    add(letter);
                }
            }
        }
        before = letter;
    }
}

/// The value of an attribute in the inside of a tag.
fn attribute(tag: &str, wanted: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let equals = rest.find('=')?;
        let name = rest[..equals]
            .trim_end()
            .rsplit(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or_default();
        let value = rest[equals + 1..].trim_start();
        let (value, after) = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split_once(quote).unwrap_or((&value[1..], "")),
            _ => value.split_at(value.find(char::is_whitespace).unwrap_or(value.len())),
        };
        if name.eq_ignore_ascii_case(wanted) {
            return Some(unescape(value));
        }
        rest = after;
    }
}

/// Replace the entities of markup with their letters.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let known = rest.find(';').and_then(|end| {
            let name = &rest[1..end];
            let letter = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((letter, end))
        });
        match known {
            Some((letter, end)) => {
                out.push(letter);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn read_colour(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().strip_prefix('#')?;
    let rgb = u32::from_str_radix(digits, 16).ok()?;
    Some([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8])
}

fn read_align(text: &str) -> Option<Align> {
    match text.trim().to_ascii_lowercase().as_str() {
        "left" => Some(Align::Left),
        "center" => Some(Align::Center),
        "right" => Some(Align::Right),
        _ => None,
    }
}

fn read_image(tag: &str) -> Image {
    let number = |name: &str| attribute(tag, name).and_then(|v| v.trim().parse::<f32>().ok());
    let mut address = attribute(tag, "src").unwrap_or_default();
    // An address can end in the picture's own size, such as `:64,32`.
    let own = address.rsplit_once(':').and_then(|(_, size)| {
        let (width, height) = size.split_once(',')?;
        let own = Vec2::new(width.parse().ok()?, height.parse().ok()?);
        (own.x > 0.0 && own.y > 0.0).then_some((own, size.len() + 1))
    });
    let own = match own {
        Some((own, ending)) => {
            address.truncate(address.len() - ending);
            own
        }
        None => Vec2::splat(PICTURE_SIDE),
    };
    let side = |name: &str, own: f32| number(name).filter(|v| *v > 0.0).unwrap_or(own);
    let size = Vec2::new(side("width", own.x), side("height", own.y));
    Image {
        address,
        size,
        // `vspace` counts in the picture's own pixels, not in the drawn ones.
        ascent: (own.y + number("vspace").unwrap_or(0.0)) * size.y / own.y,
    }
}

/// Split a field's text into letters, line ends and pictures.
fn read_items(content: &TextContent) -> (Vec<Item>, Vec<Image>) {
    let look = &content.look;
    let [r, g, b, _] = look.colour;
    let mut style = Style {
        size: look.size,
        bold: look.bold,
        colour: [r, g, b],
        spacing: look.letter_spacing,
        leading: look.leading,
        align: look.align,
    };
    let (mut items, mut images) = (Vec::new(), Vec::new());
    if !content.html {
        push_text(&mut items, &content.text, style, look.upper);
        return (items, images);
    }
    // The open tags, each with the style from before it.
    let mut open: Vec<(String, Style)> = Vec::new();
    let mut rest = content.text.as_str();
    while !rest.is_empty() {
        let (words, tag, after) = match rest.split_once('<') {
            Some((words, tail)) => match tail.split_once('>') {
                Some((tag, after)) => (words, Some(tag), after),
                // A tag without an end hides the rest of the text.
                None => (words, None, ""),
            },
            None => (rest, None, ""),
        };
        push_text(&mut items, &unescape(words), style, look.upper);
        rest = after;
        let Some(tag) = tag else {
            continue;
        };
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim().to_ascii_lowercase();
            // An end tag that does not fit the last open tag does nothing.
            if open.last().is_some_and(|(last, _)| *last == name)
                && let Some((_, before)) = open.pop()
            {
                if name == "p" && look.multiline {
                    items.push(Item {
                        what: What::Break,
                        style,
                    });
                }
                style = before;
            }
            continue;
        }
        let name: String = tag
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '/')
            .collect::<String>()
            .to_ascii_lowercase();
        match name.as_str() {
            "br" | "sbr" => {
                if look.multiline {
                    items.push(Item {
                        what: What::Break,
                        style,
                    });
                }
                continue;
            }
            "img" => {
                items.push(Item {
                    what: What::Picture(images.len()),
                    style,
                });
                images.push(read_image(tag));
                continue;
            }
            _ => {}
        }
        if !tag.ends_with('/') {
            open.push((name.clone(), style));
        }
        match name.as_str() {
            "b" => style.bold = true,
            "p" => {
                if let Some(align) = attribute(tag, "align").as_deref().and_then(read_align) {
                    style.align = align;
                }
            }
            "textformat" => {
                if let Some(leading) =
                    attribute(tag, "leading").and_then(|v| v.trim().parse::<f32>().ok())
                {
                    style.leading = leading;
                }
            }
            "font" => {
                if let Some(size) = attribute(tag, "size") {
                    let size = size.trim();
                    if let Ok(number) = size.parse::<f32>() {
                        // A sign makes it a change of the size so far.
                        style.size = if size.starts_with(['+', '-']) {
                            (style.size + number).max(1.0)
                        } else {
                            number.max(1.0)
                        };
                    }
                }
                if let Some(colour) = attribute(tag, "color").as_deref().and_then(read_colour) {
                    style.colour = colour;
                }
                if let Some(spacing) =
                    attribute(tag, "letterspacing").and_then(|v| v.trim().parse::<f32>().ok())
                {
                    style.spacing = spacing;
                }
            }
            _ => {}
        }
    }
    (items, images)
}

fn to_twips(pixels: f32) -> i32 {
    (pixels * TWIPS) as i32
}

fn is_space(what: What) -> bool {
    matches!(what, What::Letter(0x20 | 0x09 | 0x3000))
}

/// Whether a line can break beside this letter of an East Asian script.
fn breaks_anywhere(what: What) -> bool {
    match what {
        What::Letter(code) => {
            matches!(code, 0x2e80..=0x9fff | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xff00..=0xffef)
        }
        What::Picture(_) => true,
        What::Break => false,
    }
}

/// Punctuation that never starts a line.
fn never_first(what: What) -> bool {
    matches!(
        what,
        What::Letter(
            0x3001
                | 0x3002
                | 0xff01
                | 0xff09
                | 0xff0c
                | 0xff0e
                | 0xff1a
                | 0xff1b
                | 0xff1f
                | 0x300d
                | 0x300f
        )
    )
}

/// Whether a line can end after `a` when `b` follows it.
fn can_break(a: What, b: What) -> bool {
    is_space(a)
        || a == What::Letter(0x2d)
        || ((breaks_anywhere(a) || breaks_anywhere(b)) && !is_space(b) && !never_first(b))
}

/// One line, in twentieths of a pixel and before shrinking.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    items: Range<usize>,
    /// Whether it is the first line of a paragraph.
    first: bool,
    /// Its width with the spaces at its end, and without them.
    width: i32,
    inked: i32,
    top: i32,
    ascent: i32,
    descent: i32,
    align: Align,
}

impl Line {
    fn height(&self) -> i32 {
        self.ascent + self.descent
    }
}

/// One letter in its place. `at` is the start of the letter on its base line,
/// in the field's pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Letter {
    code: u16,
    bold: bool,
    size: f32,
    colour: [u8; 3],
    at: Vec2,
    line: usize,
}

/// An inline picture in its place, in the field's pixels.
#[derive(Debug, Clone)]
struct PlacedPicture {
    pixels: Arc<Pixels>,
    place: Rect,
    line: usize,
}

/// A text with its letters in their places.
#[derive(Debug, Clone)]
pub(crate) struct TextLayout {
    size: Vec2,
    field: Rect,
    /// The top and the bottom of every line, from the field's inner top.
    lines: Vec<[f32; 2]>,
    /// How far the text is moved down in a field that is taller than it.
    drop: f32,
    letters: Vec<Letter>,
    pictures: Vec<PlacedPicture>,
    alpha: f32,
    shadow: Option<Filter>,
}

/// How much room every item takes along its line.
fn advances(fonts: &Fonts, items: &[Item], images: &[Image]) -> Vec<i32> {
    items
        .iter()
        .map(|item| match item.what {
            What::Letter(code) => fonts.face(item.style.bold).glyph(code).map_or(0, |glyph| {
                to_twips(glyph.advance * item.style.size) + to_twips(item.style.spacing)
            }),
            What::Picture(index) => (images[index].size.x * TWIPS).round() as i32,
            What::Break => 0,
        })
        .collect()
}

/// Break the text into lines. `room` is the width of a line, and `indent` is
/// how much less the first line of a paragraph has. Without `room`, a line
/// only ends with its paragraph.
fn break_lines(
    items: &[Item],
    advances: &[i32],
    room: Option<i32>,
    indent: i32,
) -> Vec<(Range<usize>, bool)> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut first = true;
    while start < items.len() {
        let limit = room.map(|room| if first { room - indent } else { room });
        let mut width = 0;
        let mut last_break = None;
        let mut at = start;
        let end = loop {
            let Some(item) = items.get(at) else {
                break at;
            };
            if item.what == What::Break {
                break at;
            }
            if at > start && can_break(items[at - 1].what, item.what) {
                last_break = Some(at);
            }
            width += advances[at];
            // Spaces at the end of a line never push it into a new one.
            if !is_space(item.what) && at > start && limit.is_some_and(|limit| width > limit) {
                // A word that is longer than the line breaks at any letter.
                break last_break.unwrap_or(at);
            }
            at += 1;
        };
        lines.push((start..end, first));
        first = items.get(end).is_some_and(|item| item.what == What::Break);
        start = if first { end + 1 } else { end };
    }
    lines
}

impl TextLayout {
    /// Place the text of a field. `pictures` finds the picture of an `<img>`
    /// tag by its address. A picture that is not found leaves its space empty.
    pub(crate) fn new(
        fonts: &Fonts,
        content: &TextContent,
        pictures: &dyn Fn(&str) -> Option<Arc<Pixels>>,
    ) -> Self {
        let look = &content.look;
        let (items, images) = read_items(content);
        let advances = advances(fonts, &items, &images);
        let margins = look.margins.map(to_twips);
        let indent = to_twips(look.indent);
        let field = [to_twips(look.width), to_twips(look.height)];
        let room = field[0] - GUTTER * 2 - margins[0] - margins[1];

        let mut lines: Vec<Line> = Vec::new();
        let mut top = 0;
        for (range, first) in break_lines(&items, &advances, look.wrap.then_some(room), indent) {
            // An empty line is as high as the letters that would be in it.
            let measured = if range.is_empty() {
                range.start..(range.start + 1).min(items.len())
            } else {
                range.clone()
            };
            let (mut ascent, mut descent, mut leading) = (0, 0, i32::MIN);
            for item in &items[measured.clone()] {
                let (above, below) = match item.what {
                    What::Picture(index) => {
                        let image = &images[index];
                        (image.ascent, image.size.y - image.ascent)
                    }
                    _ => {
                        let face = fonts.face(item.style.bold);
                        (
                            face.ascent * item.style.size,
                            face.descent * item.style.size,
                        )
                    }
                };
                ascent = ascent.max(to_twips(above));
                descent = descent.max(to_twips(below));
                leading = leading.max(to_twips(item.style.leading));
            }
            let width = advances[range.clone()].iter().sum::<i32>();
            let spaces = items[range.clone()]
                .iter()
                .rev()
                .take_while(|item| is_space(item.what))
                .count();
            let inked = advances[range.start..range.end - spaces].iter().sum();
            let line = Line {
                align: items[measured.start].style.align,
                items: range,
                first,
                width,
                inked,
                top,
                ascent,
                descent,
            };
            top += line.height() + if leading == i32::MIN { 0 } else { leading };
            lines.push(line);
        }

        let before = |line: &Line| margins[0] + if line.first { indent } else { 0 };
        let widest = lines
            .iter()
            .map(|line| {
                let width = if look.wrap { line.inked } else { line.width };
                width + before(line) + margins[1]
            })
            .max()
            .unwrap_or(0);
        let highest = lines.last().map_or(0, |line| line.top + line.height());

        // Shrinking makes everything smaller by one factor. The lines keep the
        // places where they break.
        let mut fit = 1.0f32;
        if look.shrink && look.auto_size == AutoSize::None && highest > 0 {
            let inside = field.map(|side| (side - GUTTER * 2).max(0) as f32);
            if !look.wrap && widest as f32 > inside[0] {
                fit = fit.min(inside[0] / widest as f32);
            }
            if highest as f32 > inside[1] {
                fit = fit.min(inside[1] / highest as f32);
            }
            let smallest = lines.iter().map(Line::height).filter(|h| *h > 0).min();
            if let Some(smallest) = smallest {
                fit = fit.max((SMALLEST_LINE / smallest as f32).min(1.0));
            }
        }
        let size = Vec2::new(widest as f32, highest as f32) * fit / TWIPS;

        let gutter = GUTTER as f32 / TWIPS;
        let mut min_x = 0.0;
        let mut whole = Vec2::new(look.width, look.height);
        if look.auto_size != AutoSize::None {
            if !look.wrap {
                let width = size.x + gutter * 2.0;
                min_x = match look.auto_size {
                    AutoSize::Center => (look.width - width) * 0.5,
                    AutoSize::Right => look.width - width,
                    _ => 0.0,
                };
                whole.x = width;
            }
            whole.y = size.y + gutter * 2.0;
        }
        let field = Rect {
            min: Vec2::new(min_x, 0.0),
            max: Vec2::new(min_x + whole.x, whole.y),
        };
        let spare = (whole.y - gutter * 2.0 - size.y).max(0.0);
        let drop = match look.vertical {
            Vertical::Top => 0.0,
            Vertical::Center => spare * 0.5,
            Vertical::Bottom => spare,
        };

        let mut letters = Vec::new();
        let mut placed = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let before = before(line) as f32 / TWIPS;
            let after = margins[1] as f32 / TWIPS;
            let space = whole.x - gutter * 2.0 - before - after - line.inked as f32 * fit / TWIPS;
            // A line that is too long for its field starts at the left edge.
            let space = space.max(0.0);
            let start = field.min.x
                + gutter
                + before
                + match line.align {
                    Align::Left => 0.0,
                    Align::Center => space * 0.5,
                    Align::Right => space,
                };
            let base = gutter + (line.top + line.ascent) as f32 * fit / TWIPS;
            let mut pen = 0;
            for at in line.items.clone() {
                let item = &items[at];
                let x = start + pen as f32 * fit / TWIPS;
                match item.what {
                    What::Letter(code) => letters.push(Letter {
                        code,
                        bold: item.style.bold,
                        size: item.style.size * fit,
                        colour: item.style.colour,
                        at: Vec2::new(x, base),
                        line: index,
                    }),
                    What::Picture(picture) => {
                        let image = &images[picture];
                        if let Some(pixels) = pictures(&image.address) {
                            let min = Vec2::new(x, base - image.ascent * fit);
                            placed.push(PlacedPicture {
                                pixels,
                                place: Rect {
                                    min,
                                    max: min + image.size * fit,
                                },
                                line: index,
                            });
                        }
                    }
                    What::Break => {}
                }
                pen += advances[at];
            }
        }
        let edge = |twips: i32| twips as f32 * fit / TWIPS;
        Self {
            size,
            field,
            lines: lines
                .iter()
                .map(|line| [edge(line.top), edge(line.top + line.height())])
                .collect(),
            drop,
            letters,
            pictures: placed,
            alpha: f32::from(look.colour[3]) / 255.0,
            shadow: look.shadow,
        }
    }

    /// The size of the text without the field's empty border.
    pub(crate) fn size(&self) -> Vec2 {
        self.size
    }

    /// The field's box, from the place where the field stands. A field that
    /// takes the size of its text has the new box here.
    pub(crate) fn field_box(&self) -> Rect {
        self.field
    }

    pub(crate) fn lines(&self) -> usize {
        self.lines.len()
    }

    /// The height inside the field, without its empty border.
    fn view(&self) -> f32 {
        // The small share makes up for rounding.
        self.field.height() - GUTTER as f32 / TWIPS * 2.0 + 0.01
    }

    /// How many lines show in full when `first` is at the top. It is at least
    /// 1 when there is a line.
    pub(crate) fn visible_lines(&self, first: usize) -> usize {
        let Some(shown) = self.lines.get(first..) else {
            return 0;
        };
        let Some([top, _]) = shown.first() else {
            return 0;
        };
        let whole = shown
            .iter()
            .take_while(|[_, bottom]| bottom - top <= self.view())
            .count();
        whole.max(1)
    }

    /// The last line that can be at the top of the field. Below it there is no
    /// more text to scroll to.
    pub(crate) fn last_first_line(&self) -> usize {
        let hidden = self.size.y - self.view();
        if hidden <= 0.0 {
            return 0;
        }
        self.lines
            .iter()
            .position(|[top, _]| *top >= hidden)
            .unwrap_or(self.lines.len().saturating_sub(1))
    }

    /// Draw the text with `scale` physical pixels for each of the field's
    /// pixels, and with `first_line` at the top of the field. Returns the
    /// pixels and their box in the field's pixels. The box is on whole
    /// physical pixels when the field's corner is. Text with nothing to see
    /// gives `None`.
    pub(crate) fn draw(
        &self,
        fonts: &Fonts,
        scale: f32,
        first_line: usize,
    ) -> Option<(Arc<Pixels>, Rect)> {
        if !(scale > 0.0 && scale.is_finite()) {
            return None;
        }
        let first = first_line.min(self.last_first_line());
        let up = match first {
            0 => -self.drop,
            _ => self.lines.get(first).map_or(0.0, |line| line[0]),
        };
        let shift = Vec2::new(0.0, -up);
        // The text shows between the field's empty borders at the left and the
        // right, and over the field's whole height.
        let gutter = Vec2::new(GUTTER as f32 / TWIPS, 0.0);
        let window = Rect {
            min: ((self.field.min + gutter) * scale).floor(),
            max: ((self.field.max - gutter) * scale).ceil(),
        };

        let stamps: Vec<(Stamp, [u8; 3])> = self
            .letters
            .iter()
            .filter(|letter| letter.line >= first)
            .filter_map(|letter| {
                let face = fonts.face(letter.bold);
                let glyph = face.glyph(letter.code)?;
                let at = (letter.at + shift) * scale;
                let outline = glyph.bounds?;
                let size = letter.size * scale;
                // Skip letters far outside before their outline is drawn.
                if at.y + outline.min.y * size > window.max.y + 1.0
                    || at.y + outline.max.y * size < window.min.y - 1.0
                    || at.x + outline.min.x * size > window.max.x + 1.0
                    || at.x + outline.max.x * size < window.min.x - 1.0
                {
                    return None;
                }
                Some((stamp(face, glyph, size, at)?, letter.colour))
            })
            .collect();
        let pictures: Vec<(&Pixels, Rect)> = self
            .pictures
            .iter()
            .filter(|picture| picture.line >= first)
            .filter_map(|picture| {
                let min = ((picture.place.min + shift) * scale).round();
                let size = (picture.place.size() * scale).round().max(Vec2::ONE);
                (min.y < window.max.y && min.y + size.y > window.min.y).then(|| {
                    let place = Rect {
                        min,
                        max: min + size,
                    };
                    (&*picture.pixels, place)
                })
            })
            .collect();

        let inked = stamps
            .iter()
            .map(|(stamp, _)| {
                let min = stamp.corner.as_vec2();
                let size = Vec2::new(stamp.width as f32, stamp.height as f32);
                Rect {
                    min,
                    max: min + size,
                }
                .intersect(window)
            })
            .filter(|ink| !ink.is_empty())
            .reduce(|a, b| a.union(b));
        let shadow = self.shadow.and_then(|filter| Shadow::new(filter, scale));
        let area = pictures
            .iter()
            .map(|(_, place)| *place)
            .chain(inked.map(|ink| ink.inflate(shadow.map_or(0.0, |s| s.reach()))))
            .reduce(|a, b| a.union(b))?;
        let size = area.size();
        if !(size.x >= 1.0 && size.y >= 1.0 && size.x <= MAX_SIDE && size.y <= MAX_SIDE) {
            bevy::log::warn!("a text of {} by {} pixels was left out", size.x, size.y);
            return None;
        }

        let mut canvas = Canvas::new(size.x as usize, size.y as usize);
        for (stamp, colour) in &stamps {
            canvas.stamp(stamp, *colour, self.alpha, area.min, window);
        }
        if let Some(shadow) = shadow {
            shadow.draw(&mut canvas);
        }
        for (pixels, place) in pictures {
            canvas.picture(pixels, place, area.min, self.alpha);
        }
        let pixels = Pixels {
            key: next_key(),
            width: canvas.width as u32,
            height: canvas.height as u32,
            rgba: canvas.straight(),
        };
        let place = Rect {
            min: area.min / scale,
            max: area.max / scale,
        };
        Some((Arc::new(pixels), place))
    }
}

/// How far one letter covers each pixel. `corner` is where its top left pixel
/// goes.
struct Stamp {
    corner: bevy::math::IVec2,
    width: usize,
    height: usize,
    cover: Vec<f32>,
}

/// Draw one letter with its base line's start at `at`.
///
/// A small letter stands on a whole pixel of height and on a quarter of a
/// pixel across. The heights of the letters `x`, `H` and `d` move to whole
/// pixels, which keeps the strokes along them sharp. OpenHero's other windows
/// draw small text in the same way.
fn stamp(face: &Face, glyph: &Glyph, size: f32, at: Vec2) -> Option<Stamp> {
    /// The largest letter that is moved to whole pixels.
    const SMALL: Vec2 = Vec2::new(96.0, 64.0);
    /// How many places a letter can stand at between two pixels.
    const PARTS: f32 = 4.0;
    /// Makes thin strokes a little stronger.
    const WEIGHT: f32 = 0.8;

    let bounds = glyph.bounds?;
    let small = (bounds.size() * size).cmple(SMALL).all();
    let fit = small.then(|| Fit::new(face.heights, size));
    let origin = if small {
        Vec2::new((at.x * PARTS).round() / PARTS, at.y.round())
    } else {
        at
    };
    let place = |point: Vec2| {
        let point = point * size;
        let y = fit.as_ref().map_or(point.y, |fit| -fit.at(-point.y));
        Vec2::new(point.x, y) + origin
    };

    let mut edges: Vec<(Vec2, Vec2, f32)> = Vec::with_capacity(glyph.pieces.len() * 4);
    for piece in &glyph.pieces {
        let Some(control) = piece.control else {
            edges.push((place(piece.from), place(piece.to), piece.side));
            continue;
        };
        /// How far a straight piece may be off the curve, in pixels.
        const TOLERANCE: f32 = 0.03;
        let bend = (piece.from - 2.0 * control + piece.to).length() * size;
        let steps = (bend / (4.0 * TOLERANCE)).sqrt().ceil().clamp(1.0, 32.0);
        let mut last = piece.from;
        for step in 1..=steps as usize {
            let next = on_curve(piece.from, control, piece.to, step as f32 / steps);
            edges.push((place(last), place(next), piece.side));
            last = next;
        }
    }
    let (mut low, mut high) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
    for (from, to, _) in &edges {
        low = low.min(*from).min(*to);
        high = high.max(*from).max(*to);
    }
    let (low, high) = (low.floor(), high.ceil());
    let extent = high - low;
    if !(extent.x >= 1.0 && extent.y >= 1.0 && extent.x <= MAX_SIDE && extent.y <= MAX_SIDE) {
        return None;
    }
    let mut ink = Ink::new(extent.x as usize, extent.y as usize);
    for (from, to, side) in edges {
        ink.edge(from - low, to - low, side);
    }
    let mut cover = ink.cover();
    if small {
        for value in &mut cover {
            *value = value.powf(WEIGHT);
        }
    }
    Some(Stamp {
        corner: low.as_ivec2(),
        width: ink.width,
        height: ink.height,
        cover,
    })
}

/// Moves the heights of a font to whole pixels, and what lies between them
/// along with them. Each entry has a height and where it goes.
struct Fit(Vec<[f32; 2]>);

impl Fit {
    /// How far a round letter goes beyond a flat one, as a share of the height
    /// of the letter `x`.
    const ROUND: f32 = 0.04;

    fn new(heights: [f32; 3], size: f32) -> Self {
        let beyond = heights[0] * size * Self::ROUND;
        let mut lines = vec![[-beyond, 0.0], [0.0, 0.0]];
        let mut heights = heights.map(|height| height * size);
        heights.sort_by(f32::total_cmp);
        for height in heights.into_iter().filter(|height| *height > 0.0) {
            let whole = height.round().max(1.0);
            let last = lines.last().map_or(0.0, |line| line[0]);
            lines.push([height.max(last), whole]);
            lines.push([(height + beyond).max(last), whole]);
        }
        Self(lines)
    }

    /// Where `height` above the base line goes.
    fn at(&self, height: f32) -> f32 {
        let (Some(first), Some(last)) = (self.0.first(), self.0.last()) else {
            return height;
        };
        if height <= first[0] {
            return height - first[0] + first[1];
        }
        for pair in self.0.windows(2) {
            let [[from, low], [to, high]] = [pair[0], pair[1]];
            if height <= to {
                let share = if to > from {
                    (height - from) / (to - from)
                } else {
                    1.0
                };
                return low + (high - low) * share;
            }
        }
        height - last[0] + last[1]
    }
}

/// Measures how far an outline covers each pixel.
///
/// Every edge adds to its row how much the cover changes at each pixel. The
/// running sum along the row is the cover.
struct Ink {
    width: usize,
    height: usize,
    /// Rows with room for two more values, for edges on the right border.
    change: Vec<f32>,
}

impl Ink {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            change: vec![0.0; (width + 2) * height],
        }
    }

    /// Add a straight edge. All of it has to lie inside the picture.
    fn edge(&mut self, from: Vec2, to: Vec2, side: f32) {
        if from.y == to.y || side == 0.0 {
            return;
        }
        let (top, bottom, sign) = if from.y < to.y {
            (from, to, side)
        } else {
            (to, from, -side)
        };
        let slope = (bottom.x - top.x) / (bottom.y - top.y);
        let most = self.width as f32;
        for row in top.y.max(0.0) as usize..self.height {
            let start = top.y.max(row as f32);
            let end = bottom.y.min(row as f32 + 1.0);
            if end <= start {
                break;
            }
            let x = |y: f32| (top.x + (y - top.y) * slope).clamp(0.0, most);
            let (a, b) = (x(start), x(end));
            self.slab(row, a.min(b), a.max(b), (end - start) * sign);
        }
    }

    /// Add the part of an edge in one row. It goes from `left` to `right` and
    /// is `rise` high.
    fn slab(&mut self, row: usize, left: f32, right: f32, rise: f32) {
        let row = &mut self.change[row * (self.width + 2)..][..self.width + 2];
        let first = left as usize;
        // How much of pixel `at` and of all pixels left of it is right of the
        // edge, as a share of `rise`.
        let covered = |at: usize| {
            let (low, high) = (at as f32, at as f32 + 1.0);
            if right - left < 1e-6 {
                return (high - left).clamp(0.0, 1.0);
            }
            // The edge is a ramp from 0 at `left` to 1 at `right`. This is the
            // ramp's mean over the pixel.
            let area = |x: f32| {
                let x = x - left;
                let wide = right - left;
                if x <= 0.0 {
                    0.0
                } else if x >= wide {
                    wide * 0.5 + (x - wide)
                } else {
                    x * x / (2.0 * wide)
                }
            };
            area(high) - area(low)
        };
        let mut before = 0.0;
        for (at, change) in row.iter_mut().enumerate().skip(first) {
            let now = covered(at);
            *change += (now - before) * rise;
            before = now;
            if at as f32 >= right {
                break;
            }
        }
    }

    fn cover(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.width * self.height);
        for row in self.change.chunks_exact(self.width + 2) {
            let mut sum = 0.0f32;
            for change in &row[..self.width] {
                sum += change;
                out.push(sum.abs().min(1.0));
            }
        }
        out
    }
}

/// Premultiplied colours while a text is drawn.
struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![[0.0; 4]; width * height],
        }
    }

    fn over(&mut self, x: usize, y: usize, colour: [f32; 4]) {
        let below = &mut self.pixels[y * self.width + x];
        for channel in 0..4 {
            below[channel] = colour[channel] + below[channel] * (1.0 - colour[3]);
        }
    }

    /// Draw a letter. `corner` is where the canvas starts. Only the part
    /// inside `window` shows.
    fn stamp(&mut self, stamp: &Stamp, colour: [u8; 3], alpha: f32, corner: Vec2, window: Rect) {
        let colour = colour.map(|c| f32::from(c) / 255.0);
        for y in 0..stamp.height {
            for x in 0..stamp.width {
                let cover = stamp.cover[y * stamp.width + x] * alpha;
                let at = stamp.corner + bevy::math::IVec2::new(x as i32, y as i32);
                let middle = at.as_vec2() + 0.5;
                if cover <= 0.0 || !window.contains(middle) {
                    continue;
                }
                let to = at.as_vec2() - corner;
                if to.x < 0.0 || to.y < 0.0 {
                    continue;
                }
                let (to_x, to_y) = (to.x as usize, to.y as usize);
                if to_x < self.width && to_y < self.height {
                    let [r, g, b] = colour.map(|c| c * cover);
                    self.over(to_x, to_y, [r, g, b, cover]);
                }
            }
        }
    }

    /// Draw a picture into `place`. Each pixel takes the mean of the part of
    /// the picture that it shows.
    fn picture(&mut self, picture: &Pixels, place: Rect, corner: Vec2, alpha: f32) {
        let (width, height) = (picture.width as usize, picture.height as usize);
        if width == 0 || height == 0 || picture.rgba.len() < width * height * 4 {
            return;
        }
        let texel = |x: i32, y: i32| {
            let x = x.clamp(0, width as i32 - 1) as usize;
            let y = y.clamp(0, height as i32 - 1) as usize;
            let at = (y * width + x) * 4;
            let [r, g, b, a] =
                [0, 1, 2, 3].map(|channel| f32::from(picture.rgba[at + channel]) / 255.0);
            [r * a, g * a, b * a, a]
        };
        let sample = |at: Vec2| {
            let at = at - 0.5;
            let low = at.floor();
            let part = at - low;
            let (x, y) = (low.x as i32, low.y as i32);
            let corners = [
                texel(x, y),
                texel(x + 1, y),
                texel(x, y + 1),
                texel(x + 1, y + 1),
            ];
            [0, 1, 2, 3].map(|channel| {
                let [a, b, c, d] = corners.map(|corner| corner[channel]);
                let top = a + (b - a) * part.x;
                let bottom = c + (d - c) * part.x;
                top + (bottom - top) * part.y
            })
        };
        let size = place.size();
        let step = Vec2::new(width as f32, height as f32) / size;
        let taps = step.ceil().clamp(Vec2::ONE, Vec2::splat(16.0));
        let start = place.min - corner;
        for y in 0..size.y as usize {
            for x in 0..size.x as usize {
                let mut sum = [0.0; 4];
                for tap_y in 0..taps.y as usize {
                    for tap_x in 0..taps.x as usize {
                        let tap = (Vec2::new(tap_x as f32, tap_y as f32) + 0.5) / taps;
                        let found = sample((Vec2::new(x as f32, y as f32) + tap) * step);
                        for channel in 0..4 {
                            sum[channel] += found[channel];
                        }
                    }
                }
                let share = alpha / (taps.x * taps.y);
                let (to_x, to_y) = (start.x as usize + x, start.y as usize + y);
                if to_x < self.width && to_y < self.height {
                    self.over(to_x, to_y, sum.map(|value| value * share));
                }
            }
        }
    }

    fn straight(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|[r, g, b, a]| {
                let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                let straight = |value: f32| if *a > 0.0 { byte(value / a) } else { 0 };
                [straight(*r), straight(*g), straight(*b), byte(*a)]
            })
            .collect()
    }
}

/// A field's shadow or glow, in physical pixels.
#[derive(Debug, Clone, Copy)]
struct Shadow {
    colour: [f32; 4],
    blur: Vec2,
    offset: Vec2,
    strength: f32,
    passes: u8,
}

impl Shadow {
    fn new(filter: Filter, scale: f32) -> Option<Self> {
        let Filter::Shadow {
            colour,
            blur,
            angle,
            distance,
            strength,
            passes,
        } = filter
        else {
            return None;
        };
        Some(Self {
            colour,
            blur: blur * scale,
            offset: Vec2::from_angle(angle) * distance * scale,
            strength,
            passes,
        })
    }

    /// How far the shadow goes beyond the letters, in whole pixels.
    fn reach(&self) -> f32 {
        let blur = ((self.blur - 1.0).max(Vec2::ZERO) * 0.5).ceil() * f32::from(self.passes);
        (blur + self.offset.abs().ceil()).max_element() + 1.0
    }

    /// Put the shadow below what is on the canvas.
    fn draw(&self, canvas: &mut Canvas) {
        let (width, height) = (canvas.width, canvas.height);
        let mut alpha: Vec<f32> = canvas.pixels.iter().map(|pixel| pixel[3]).collect();
        for _ in 0..self.passes {
            alpha = blur_rows(&alpha, width, self.blur.x);
            alpha = turn(&alpha, width);
            alpha = blur_rows(&alpha, height, self.blur.y);
            alpha = turn(&alpha, height);
        }
        let read = |x: i32, y: i32| {
            if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
                0.0
            } else {
                alpha[y as usize * width + x as usize]
            }
        };
        for y in 0..height {
            for x in 0..width {
                let at = Vec2::new(x as f32, y as f32) - self.offset;
                let low = at.floor();
                let part = at - low;
                let (left, top) = (low.x as i32, low.y as i32);
                let upper = read(left, top) * (1.0 - part.x) + read(left + 1, top) * part.x;
                let lower = read(left, top + 1) * (1.0 - part.x) + read(left + 1, top + 1) * part.x;
                let cover = upper + (lower - upper) * part.y;
                let shade = self.colour[3] * (cover * self.strength).clamp(0.0, 1.0);
                let pixel = &mut canvas.pixels[y * width + x];
                let free = 1.0 - pixel[3];
                for channel in 0..3 {
                    pixel[channel] += self.colour[channel] * shade * free;
                }
                pixel[3] += shade * free;
            }
        }
    }
}

/// Swap rows and columns. `width` is the length of a row before.
fn turn(values: &[f32], width: usize) -> Vec<f32> {
    let height = values.len() / width.max(1);
    (0..width)
        .flat_map(|x| (0..height).map(move |y| values[y * width + x]))
        .collect()
}

/// Smooth every row with a box that is `full` pixels wide. The two outer
/// pixels count in part when the box does not end between pixels.
fn blur_rows(values: &[f32], width: usize, full: f32) -> Vec<f32> {
    let full = full.min(255.0);
    if full <= 1.0 || width == 0 {
        return values.to_vec();
    }
    let radius = (full - 1.0) * 0.5;
    let whole = radius.ceil() as usize - 1;
    let end = radius - whole as f32;
    let mut out = Vec::with_capacity(values.len());
    let mut sums = vec![0.0f32; width + 1];
    for row in values.chunks_exact(width) {
        for (at, value) in row.iter().enumerate() {
            sums[at + 1] = sums[at] + value;
        }
        for at in 0..width {
            let low = at.saturating_sub(whole);
            let high = (at + whole + 1).min(width);
            let mut sum = sums[high] - sums[low];
            if let Some(before) = at.checked_sub(whole + 1) {
                sum += row[before] * end;
            }
            if let Some(after) = row.get(at + whole + 1) {
                sum += after * end;
            }
            out.push(sum / full);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> TextLook {
        TextLook {
            size: 10.0,
            multiline: true,
            width: 104.0,
            height: 54.0,
            ..Default::default()
        }
    }

    fn lay(look: TextLook, html: bool, text: &str) -> TextLayout {
        let content = TextContent {
            look,
            html,
            text: text.to_owned(),
        };
        TextLayout::new(&Fonts::blocks(), &content, &|_| None)
    }

    /// The letters of each line.
    fn words(layout: &TextLayout) -> Vec<String> {
        let mut lines = vec![String::new(); layout.lines()];
        for letter in &layout.letters {
            lines[letter.line].push(char::from_u32(letter.code.into()).unwrap());
        }
        lines
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.01, "{a} is not {b}");
    }

    #[test]
    fn a_field_has_a_border_of_two_pixels() {
        let layout = lay(look(), false, "abcd");
        assert_eq!(layout.size(), Vec2::new(20.0, 10.0));
        assert_eq!(layout.letters[0].at, Vec2::new(2.0, 10.0));
        near(layout.letters[3].at.x, 17.0);
        assert_eq!(layout.field_box(), Rect::new(0.0, 0.0, 104.0, 54.0));
    }

    #[test]
    fn lines_stand_left_centred_or_right() {
        for (align, x) in [
            (Align::Left, 2.0),
            (Align::Center, 47.0),
            (Align::Right, 92.0),
        ] {
            let layout = lay(TextLook { align, ..look() }, false, "ab");
            near(layout.letters[0].at.x, x);
        }
    }

    #[test]
    fn text_stands_at_the_top_the_middle_or_the_bottom() {
        for (vertical, y) in [
            (Vertical::Top, 0.0),
            (Vertical::Center, 20.0),
            (Vertical::Bottom, 40.0),
        ] {
            near(lay(TextLook { vertical, ..look() }, false, "a").drop, y);
        }
    }

    #[test]
    fn leading_is_only_between_lines() {
        let layout = lay(
            TextLook {
                leading: 2.0,
                ..look()
            },
            false,
            "a\nb\nc",
        );
        near(layout.size().y, 34.0);
        near(layout.letters[1].at.y - layout.letters[0].at.y, 12.0);
    }

    #[test]
    fn long_lines_break_at_spaces_and_hyphens() {
        // A line has room for 20 letters.
        let wrapped = TextLook {
            wrap: true,
            ..look()
        };
        let layout = lay(wrapped.clone(), false, "aaaaaaaaaa bbbbbbbbb ccc");
        assert_eq!(words(&layout), ["aaaaaaaaaa bbbbbbbbb ", "ccc"]);
        let layout = lay(wrapped.clone(), false, "aaaaaaaaaaaaaa-bbbbbbbbb");
        assert_eq!(words(&layout), ["aaaaaaaaaaaaaa-", "bbbbbbbbb"]);
        let layout = lay(wrapped.clone(), false, &"a".repeat(45));
        assert_eq!(
            words(&layout).iter().map(String::len).collect::<Vec<_>>(),
            [20, 20, 5]
        );
        // A field that is too narrow for one letter still takes one each line.
        let narrow = TextLook {
            width: 5.0,
            ..wrapped
        };
        assert_eq!(lay(narrow, false, "abc").lines(), 3);
    }

    #[test]
    fn spaces_at_the_end_of_a_line_do_not_move_it() {
        let centred = TextLook {
            align: Align::Center,
            wrap: true,
            ..look()
        };
        let one = lay(centred.clone(), false, "aaaaaaaaaaaaaaa bbbbbbbbb");
        let two = lay(centred, false, "aaaaaaaaaaaaaaa");
        near(one.letters[0].at.x, two.letters[0].at.x);
    }

    #[test]
    fn the_first_line_of_a_paragraph_is_indented() {
        let layout = lay(
            TextLook {
                indent: 10.0,
                margins: [3.0, 0.0],
                wrap: true,
                ..look()
            },
            false,
            "aaaaaaaaaaaaaa bbbbbbbbb",
        );
        near(layout.letters[0].at.x, 15.0);
        let second = layout.letters.iter().find(|l| l.line == 1).unwrap();
        near(second.at.x, 5.0);
    }

    #[test]
    fn a_field_can_take_the_size_of_its_text() {
        for (auto_size, x) in [
            (AutoSize::Left, 0.0),
            (AutoSize::Center, 40.0),
            (AutoSize::Right, 80.0),
        ] {
            let layout = lay(
                TextLook {
                    auto_size,
                    ..look()
                },
                false,
                "abcd",
            );
            near(layout.field_box().min.x, x);
            assert_eq!(layout.field_box().size(), Vec2::new(24.0, 14.0));
            near(layout.letters[0].at.x, x + 2.0);
        }
        // A field that breaks its lines keeps its width.
        let layout = lay(
            TextLook {
                auto_size: AutoSize::Center,
                wrap: true,
                ..look()
            },
            false,
            "abcd",
        );
        assert_eq!(layout.field_box(), Rect::new(0.0, 0.0, 104.0, 14.0));
    }

    #[test]
    fn text_that_is_too_large_shrinks_by_one_factor() {
        let small = TextLook {
            shrink: true,
            ..look()
        };
        let layout = lay(small.clone(), false, &"a".repeat(25));
        near(layout.size().x, 100.0);
        near(layout.letters[0].size, 8.0);
        // A line never gets lower than 6 pixels.
        let layout = lay(small, false, &"a".repeat(200));
        near(layout.letters[0].size, 6.0);
    }

    #[test]
    fn markup_sets_size_colour_weight_and_lines() {
        let layout = lay(
            look(),
            true,
            "a<font size='20' color=\"#21BDDF\">b<b>c</b></font>d<br/>e &amp; &#102;&#x67;&lt;",
        );
        assert_eq!(words(&layout), ["abcd", "e & fg<"]);
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| layout.letters[i]);
        assert_eq!((a.size, a.colour, a.bold), (10.0, [255; 3], false));
        assert_eq!((b.size, b.colour), (20.0, [0x21, 0xbd, 0xdf]));
        assert!(c.bold && !b.bold);
        assert_eq!((d.size, d.colour, d.bold), (10.0, [255; 3], false));
        // The bold letter is wider, and all letters share one base line.
        near(d.at.x - c.at.x, 12.0);
        near(a.at.y, 18.0);
        near(d.at.y, 18.0);
    }

    #[test]
    fn paragraphs_align_their_lines_and_end_them() {
        let layout = lay(look(), true, "<p align='right'>a</p><p>b</p>");
        assert_eq!(layout.lines(), 2);
        near(layout.letters[0].at.x, 97.0);
        near(layout.letters[1].at.x, 2.0);
        near(layout.size().y, 20.0);
    }

    #[test]
    fn a_wrong_end_tag_and_a_lone_ampersand_are_harmless() {
        let layout = lay(look(), true, "a</b> & b</font>");
        assert_eq!(words(&layout), ["a & b"]);
    }

    #[test]
    fn a_single_line_field_ignores_line_tags() {
        let layout = lay(
            TextLook {
                multiline: false,
                ..look()
            },
            true,
            "a<br>b",
        );
        assert_eq!(layout.lines(), 1);
    }

    #[test]
    fn capitals_change_words_and_not_tags() {
        let layout = lay(
            TextLook {
                upper: true,
                ..look()
            },
            true,
            "a<b>b</b>&amp;",
        );
        assert_eq!(words(&layout), ["AB&"]);
        assert!(layout.letters[1].bold);
    }

    #[test]
    fn a_picture_takes_space_and_raises_its_line() {
        let red = Arc::new(Pixels {
            key: 1,
            width: 1,
            height: 1,
            rgba: vec![255, 0, 0, 255],
        });
        let content = TextContent {
            look: look(),
            html: true,
            text: "a<img src='img://x.dds' width='26' height='26' vspace='-12'/>b".to_owned(),
        };
        let fonts = Fonts::blocks();
        let layout = TextLayout::new(&fonts, &content, &|address| {
            assert_eq!(address, "img://x.dds");
            Some(red.clone())
        });
        // The top is (52 - 12) * 26 / 52 = 20 pixels above the base line.
        near(layout.letters[0].at.y, 22.0);
        near(layout.letters[1].at.x, 33.0);
        near(layout.size().y, 26.0);
        assert_eq!(layout.pictures[0].place, Rect::new(7.0, 2.0, 33.0, 28.0));
        let (pixels, place) = layout.draw(&fonts, 1.0, 0).unwrap();
        let at = (Vec2::new(20.0, 10.0) - place.min).as_uvec2();
        let at = ((at.y * pixels.width + at.x) * 4) as usize;
        assert_eq!(pixels.rgba[at..at + 4], [255, 0, 0, 255]);
    }

    #[test]
    fn an_address_can_name_the_pictures_own_size() {
        let image = read_image("img src='img://a.dds:20,10' vspace='-5'/");
        assert_eq!(image.address, "img://a.dds");
        assert_eq!(image.size, Vec2::new(20.0, 10.0));
        near(image.ascent, 5.0);
    }

    #[test]
    fn a_long_text_scrolls_by_lines() {
        // Five lines fit.
        let layout = lay(look(), false, "a\nb\nc\nd\ne\nf\ng\nh");
        assert_eq!(layout.lines(), 8);
        assert_eq!(layout.visible_lines(0), 5);
        assert_eq!(layout.visible_lines(6), 2);
        assert_eq!(layout.visible_lines(8), 0);
        assert_eq!(layout.last_first_line(), 3);
        assert_eq!(lay(look(), false, "a\nb").last_first_line(), 0);
        let fonts = Fonts::blocks();
        let top = layout.draw(&fonts, 1.0, 0).unwrap().1;
        let scrolled = layout.draw(&fonts, 1.0, 3).unwrap().1;
        assert_eq!(top.min, scrolled.min);
    }

    #[test]
    fn letters_are_drawn_on_whole_pixels() {
        let layout = lay(look(), false, "H");
        let fonts = Fonts::blocks();
        let (pixels, place) = layout.draw(&fonts, 2.0, 0).unwrap();
        // The block is 6 by 14 physical pixels and starts at 6, 6.
        assert_eq!(place, Rect::new(3.0, 3.0, 6.0, 10.0));
        assert_eq!((pixels.width, pixels.height), (6, 14));
        assert!(pixels.rgba.iter().all(|byte| *byte == 255));
        assert!(is_text(&pixels));
    }

    #[test]
    fn text_outside_its_field_does_not_show() {
        let layout = lay(
            TextLook {
                width: 9.0,
                ..look()
            },
            false,
            "HHHH",
        );
        let (_, place) = layout.draw(&Fonts::blocks(), 1.0, 0).unwrap();
        assert!(place.max.x <= 7.0);
    }

    #[test]
    fn a_shadow_goes_around_the_letters() {
        let shadow = Filter::Shadow {
            colour: [0.0, 0.0, 0.0, 1.0],
            blur: Vec2::splat(2.0),
            angle: std::f32::consts::FRAC_PI_4,
            distance: 0.0,
            strength: 5.0,
            passes: 3,
        };
        let layout = lay(
            TextLook {
                shadow: Some(shadow),
                ..look()
            },
            false,
            "H",
        );
        let (pixels, place) = layout.draw(&Fonts::blocks(), 2.0, 0).unwrap();
        let at = |x: f32, y: f32| {
            let at = (Vec2::new(x, y) - place.min * 2.0).as_uvec2();
            let at = ((at.y * pixels.width + at.x) * 4) as usize;
            [0, 1, 2, 3].map(|i| pixels.rgba[at + i])
        };
        // The letter keeps its colour. The pixel beside it is black.
        assert_eq!(at(8.0, 12.0), [255; 4]);
        assert_eq!(at(5.0, 12.0), [0, 0, 0, 255]);
        // The outermost pixel has nothing.
        assert_eq!(pixels.rgba[3], 0);
    }

    #[test]
    fn a_box_blur_has_parts_of_pixels_at_its_ends() {
        let row = [0.0, 0.0, 1.0, 0.0, 0.0];
        for (got, want) in blur_rows(&row, 5, 2.0)
            .iter()
            .zip([0.0, 0.25, 0.5, 0.25, 0.0])
        {
            near(*got, want);
        }
        for got in blur_rows(&row, 5, 5.0) {
            near(got, 0.2);
        }
        assert_eq!(blur_rows(&row, 5, 1.0), row);
    }

    #[test]
    fn an_outline_covers_parts_of_pixels() {
        // A triangle with the corners (0, 0), (2, 0) and (0, 2).
        let mut ink = Ink::new(2, 2);
        let corners = [Vec2::ZERO, Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0)];
        for i in 0..3 {
            ink.edge(corners[i], corners[(i + 1) % 3], 1.0);
        }
        for (got, want) in ink.cover().iter().zip([1.0, 0.5, 0.5, 0.0]) {
            near(*got, want);
        }
        // A flat slope through several pixels of one row.
        let mut ink = Ink::new(4, 1);
        let corners = [Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(0.0, 1.0)];
        for i in 0..3 {
            ink.edge(corners[i], corners[(i + 1) % 3], 1.0);
        }
        for (got, want) in ink.cover().iter().zip([0.875, 0.625, 0.375, 0.125]) {
            near(*got, want);
        }
    }

    #[test]
    fn heights_of_letters_go_to_whole_pixels() {
        let fit = Fit::new([0.5, 0.7, 0.75], 13.0);
        near(fit.at(0.0), 0.0);
        near(fit.at(6.5), 7.0);
        near(fit.at(9.1), 9.0);
        near(fit.at(-3.26), -3.0);
    }
}
