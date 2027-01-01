//! OpenHero patch: small text, drawn from pictures of its letters.
//!
//! The renderer smooths the edges of a shape with two or four samples a pixel.
//! That leaves a letter of a dozen pixels ragged, and its thin strokes come and
//! go from one letter to the next. A small letter is drawn on the CPU instead,
//! each pixel as far as the outline covers it, and kept in a font atlas for
//! every size and part of a pixel it stands at. It is then drawn pixel for
//! pixel. Its baseline and the lines its font's letters reach up to are moved
//! to whole pixels, which keeps the strokes along them sharp.
//!
//! Large, turned, slanted and mirrored letters are drawn as shapes, and so is
//! text that changes its size all the time.

use super::atlas::{FontAtlas, FontAtlasGlyph};
use ruffle_render::backend::RenderBackend;
use ruffle_render::bitmap::{Bitmap, BitmapFormat, BitmapSize};
use ruffle_render::transform::Transform;
use std::cell::Cell;
use swf::{Shape, ShapeRecord, Twips};

/// The largest picture of a letter, in pixels. Above it the samples of a shape
/// are fine enough.
const LARGEST: [f32; 2] = [96.0, 64.0];
/// How many places a letter can stand at between two pixels.
const PARTS: i32 = 4;
/// How many pictures one letter has at most: a few sizes, each at every part.
const MOST_PICTURES: usize = 32;
/// After how many frames without use a picture makes room for another.
const UNUSED_FRAMES: u32 = 90;
/// The atlas's pages.
const PAGE: BitmapSize = BitmapSize {
    width: 1024,
    height: 1024,
};

/// The pictures of small letters that one player has, for its renderer.
pub struct SmallText {
    atlas: FontAtlas,
    /// Counts the frames, to tell which pictures are no longer used.
    frame: Cell<u32>,
    /// Without it every letter is drawn as a shape.
    on: Cell<bool>,
}

impl Default for SmallText {
    fn default() -> Self {
        Self {
            atlas: FontAtlas::new(PAGE, BitmapFormat::Rgba),
            frame: Cell::new(0),
            on: Cell::new(std::env::var_os("OPENHERO_HUD_TEXT_SHAPES").is_none()),
        }
    }
}

impl SmallText {
    /// Draws small text from pictures or, for a comparison, as shapes.
    pub fn turn(&self, on: bool) {
        self.on.set(on);
    }

    pub fn next_frame(&self) {
        self.frame.set(self.frame.get().wrapping_add(1));
    }

    /// Hands the pictures made since the last time to the renderer.
    pub fn upload(&self, renderer: &mut dyn RenderBackend) {
        for page in self.atlas.pages() {
            page.handle(renderer);
        }
    }

    /// How many pages the pictures fill.
    #[cfg(test)]
    pub fn pages(&self) -> usize {
        self.atlas.pages().len()
    }
}

impl std::fmt::Debug for SmallText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmallText")
            .field("atlas", &self.atlas)
            .finish()
    }
}

/// How high the letters of a font are above the baseline, in the font's units:
/// the small ones, the capitals, and the small ones with a stem.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Heights([f32; 3]);

impl Heights {
    pub fn of<'a>(glyphs: impl Iterator<Item = (char, &'a swf::Glyph)>) -> Self {
        let mut heights = [0.0; 3];
        for (letter, glyph) in glyphs {
            let at = match letter {
                'x' => 0,
                'H' => 1,
                'd' => 2,
                _ => continue,
            };
            let bounds = ruffle_render::shape_utils::calculate_shape_bounds(&glyph.shape_records);
            if bounds.y_min < Twips::ZERO {
                heights[at] = -bounds.y_min.to_pixels() as f32;
            }
        }
        Self(heights)
    }
}

/// Moves the heights of a font to whole pixels, and what lies between them
/// along with them.
struct Fit(Vec<[f32; 2]>);

impl Fit {
    /// How far a round letter goes beyond a flat one, as a share of the height
    /// of the small letters. It is less than a pixel can show.
    const ROUND: f32 = 0.04;

    fn new(Heights(heights): Heights, scale: f32) -> Self {
        let beyond = heights[0] * scale * Self::ROUND;
        let mut lines = vec![[-beyond, 0.0], [0.0, 0.0]];
        let mut heights = heights.map(|h| h * scale);
        heights.sort_by(f32::total_cmp);
        for height in heights.into_iter().filter(|h| *h > 0.0) {
            let whole = height.round().max(1.0);
            // The line before may already have gone as far.
            let last = lines.last().map_or(0.0, |l| l[0]);
            lines.push([height.max(last), whole]);
            lines.push([(height + beyond).max(last), whole]);
        }
        Self(lines)
    }

    /// Where `height` above the baseline goes, both in pixels.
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

/// How large a letter is, and how far right of a whole pixel it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    scale: [f32; 2],
    part: u8,
}

/// Where a letter goes: its look, and the pixel its origin is at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    look: Look,
    x: i32,
    y: i32,
}

impl Place {
    /// The place `transform` puts a letter at, unless it turns, slants or
    /// mirrors it.
    pub fn of(transform: &Transform) -> Option<Self> {
        let m = &transform.matrix;
        let upright = m.a > 0.0
            && m.d > 0.0
            && m.b.abs() <= m.a * 1e-4
            && m.c.abs() <= m.d * 1e-4
            && transform.tz == 0.0
            && transform.perspective_projection.is_none();
        if !upright {
            return None;
        }
        let parts = (m.tx.to_pixels() * f64::from(PARTS)).round() as i32;
        Some(Self {
            look: Look {
                scale: [m.a, m.d],
                part: parts.rem_euclid(PARTS) as u8,
            },
            x: parts.div_euclid(PARTS),
            y: m.ty.to_pixels().round() as i32,
        })
    }
}

/// A picture of a letter, and where its corner is from the letter's origin.
#[derive(Debug, Clone)]
struct Picture {
    look: Look,
    used: u32,
    corner: [i32; 2],
    glyph: FontAtlasGlyph,
    /// The atlas it is in. A font can outlive a player, and another renderer
    /// does not have this one's pictures.
    atlas: *const (),
}

/// The pictures made of one letter.
#[derive(Debug, Clone, Default)]
pub struct Pictures(Vec<Picture>);

impl Pictures {
    /// The picture for `place` and the pixel its corner goes to, drawn now when
    /// there is none yet. `None` for a letter that has to be drawn as a shape.
    pub fn at(
        &mut self,
        shape: &Shape,
        heights: Heights,
        place: Place,
        text: &SmallText,
    ) -> Option<(FontAtlasGlyph, [i32; 2])> {
        if !text.on.get() {
            return None;
        }
        let frame = text.frame.get();
        let atlas = text.atlas.as_ptr();
        let known = self
            .0
            .iter_mut()
            .find(|p| p.look == place.look && p.atlas == atlas);
        let picture = match known {
            Some(picture) => {
                picture.used = frame;
                &*picture
            }
            None => {
                if self.0.len() >= MOST_PICTURES {
                    self.0
                        .retain(|p| p.atlas == atlas && frame.wrapping_sub(p.used) < UNUSED_FRAMES);
                }
                if self.0.len() >= MOST_PICTURES {
                    // Its size keeps changing.
                    return None;
                }
                let (bitmap, corner) = draw(shape, heights, place.look)?;
                self.0.push(Picture {
                    look: place.look,
                    used: frame,
                    corner,
                    glyph: text.atlas.new_glyph(bitmap, Twips::ZERO, Twips::ZERO),
                    atlas,
                });
                self.0.last()?
            }
        };
        let [left, top] = picture.corner;
        Some((picture.glyph.clone(), [place.x + left, place.y + top]))
    }
}

/// Draws a letter, white, and says where the picture's corner is from the
/// letter's origin. `None` when it is too large or has nothing to draw.
fn draw(shape: &Shape, heights: Heights, look: Look) -> Option<(Bitmap<'static>, [i32; 2])> {
    let bounds = &shape.shape_bounds;
    let size = [
        bounds.width().to_pixels() as f32 * look.scale[0],
        bounds.height().to_pixels() as f32 * look.scale[1],
    ];
    if !(size[0] <= LARGEST[0] && size[1] <= LARGEST[1]) {
        return None;
    }
    let edges = outline(shape, heights, look);
    let (first, _, _) = edges.first()?;
    let (mut low, mut high) = (*first, *first);
    for (from, to, _) in &edges {
        for point in [from, to] {
            for axis in 0..2 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
        }
    }
    // The bounds a font gives its letters can be wrong.
    if !(high[0] - low[0] <= 2.0 * LARGEST[0] && high[1] - low[1] <= 2.0 * LARGEST[1]) {
        return None;
    }
    let corner = low.map(|n| n.floor() as i32);
    let mut ink = Ink::new(
        (high[0].ceil() as i32 - corner[0]).max(1) as usize,
        (high[1].ceil() as i32 - corner[1]).max(1) as usize,
    );
    let local = |p: [f32; 2]| [p[0] - corner[0] as f32, p[1] - corner[1] as f32];
    for (from, to, side) in edges {
        ink.edge(local(from), local(to), side);
    }
    let pixels = ink.pixels()?;
    let bitmap = Bitmap::new(
        ink.width as u32,
        ink.height as u32,
        BitmapFormat::Rgba,
        pixels.into_iter().flat_map(|p| [p; 4]).collect::<Vec<u8>>(),
    );
    Some((bitmap, corner))
}

/// A straight piece of an outline in pixels, and which way the inside lies: 1
/// to its right, -1 to its left.
type Edge = ([f32; 2], [f32; 2], f32);

fn outline(shape: &Shape, heights: Heights, look: Look) -> Vec<Edge> {
    /// How far a straight piece may be off the curve, in pixels.
    const TOLERANCE: f32 = 0.03;

    let fit = Fit::new(heights, look.scale[1]);
    let fitted = |[x, y]: [f32; 2]| [x, -fit.at(-y)];
    let shift = f32::from(look.part) / PARTS as f32;
    let pixel = |x: Twips, y: Twips| {
        [
            x.to_pixels() as f32 * look.scale[0] + shift,
            y.to_pixels() as f32 * look.scale[1],
        ]
    };
    let (mut x, mut y) = (Twips::ZERO, Twips::ZERO);
    let (mut left, mut right) = (0, 0);
    let mut edges = Vec::new();
    for record in &shape.shape {
        match record {
            ShapeRecord::StyleChange(change) => {
                if let Some(to) = &change.move_to {
                    (x, y) = (to.x, to.y);
                }
                left = change.fill_style_0.unwrap_or(left);
                right = change.fill_style_1.unwrap_or(right);
            }
            ShapeRecord::StraightEdge { delta } => {
                let from = pixel(x, y);
                x += delta.dx;
                y += delta.dy;
                edges.push((fitted(from), fitted(pixel(x, y)), side(left, right)));
            }
            ShapeRecord::CurvedEdge {
                control_delta,
                anchor_delta,
            } => {
                let from = pixel(x, y);
                x += control_delta.dx;
                y += control_delta.dy;
                let control = pixel(x, y);
                x += anchor_delta.dx;
                y += anchor_delta.dy;
                let to = pixel(x, y);
                let bend = |axis: usize| from[axis] - 2.0 * control[axis] + to[axis];
                let pieces = (bend(0).hypot(bend(1)) / (4.0 * TOLERANCE))
                    .sqrt()
                    .ceil()
                    .clamp(1.0, 16.0);
                let mut last = from;
                for piece in 1..=pieces as usize {
                    let t = piece as f32 / pieces;
                    let next = [0, 1].map(|axis| {
                        let near = from[axis] + (control[axis] - from[axis]) * t;
                        let far = control[axis] + (to[axis] - control[axis]) * t;
                        near + (far - near) * t
                    });
                    edges.push((fitted(last), fitted(next), side(left, right)));
                    last = next;
                }
            }
        }
    }
    edges
}

/// A shape is filled to the left of its edges with one style and to their right
/// with another. A letter has the one style, on one of the two sides.
fn side(left: u32, right: u32) -> f32 {
    f32::from(u8::from(right != 0)) - f32::from(u8::from(left != 0))
}

/// How far an outline covers each pixel.
///
/// Every edge adds to the pixels it goes through what of them is right of it,
/// and a full height to the next one in the row. Added up along the row, that
/// is how much of each pixel is inside.
struct Ink {
    width: usize,
    height: usize,
    /// One row after another, each with room for what lies right of the last
    /// pixel.
    area: Vec<f32>,
}

impl Ink {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            area: vec![0.0; (width + 2) * height],
        }
    }

    /// Adds a straight edge, all of which lies within the picture.
    fn edge(&mut self, from: [f32; 2], to: [f32; 2], side: f32) {
        let rise = to[1] - from[1];
        if rise == 0.0 || side == 0.0 {
            return;
        }
        let (top, bottom) = if rise > 0.0 { (from, to) } else { (to, from) };
        let slope = (bottom[0] - top[0]) / (bottom[1] - top[1]);
        let first = top[1].floor().max(0.0) as usize;
        for row in first..self.height {
            let start = top[1].max(row as f32);
            let end = bottom[1].min(row as f32 + 1.0);
            if end <= start {
                break;
            }
            let x = |y: f32| top[0] + (y - top[1]) * slope;
            self.in_row(row, x(start), x(end), (end - start) * rise.signum() * side);
        }
    }

    /// Adds the piece of an edge that lies in one row: from `a` to `b`, over
    /// the part `height` of the row, negative on the way up.
    fn in_row(&mut self, row: usize, a: f32, b: f32, height: f32) {
        let (left, right) = (a.min(b), a.max(b));
        let (first, last) = (left.floor(), right.floor());
        if first == last || right - left < 1e-5 {
            self.in_pixel(row, first, (left + right) / 2.0 - first, height);
            return;
        }
        let per_pixel = height / (right - left);
        let mut column = first;
        while column <= last {
            let (from, to) = (left.max(column), right.min(column + 1.0));
            if to > from {
                self.in_pixel(
                    row,
                    column,
                    (from + to) / 2.0 - column,
                    per_pixel * (to - from),
                );
            }
            column += 1.0;
        }
    }

    /// Adds the piece of an edge that lies in one pixel, on average `within`
    /// from its left side.
    fn in_pixel(&mut self, row: usize, column: f32, within: f32, height: f32) {
        let column = (column.max(0.0) as usize).min(self.width);
        let at = row * (self.width + 2) + column;
        self.area[at] += height * (1.0 - within);
        self.area[at + 1] += height * within;
    }

    /// The pixels, 255 for one that is covered whole, or `None` when nothing
    /// is.
    fn pixels(&self) -> Option<Vec<u8>> {
        let mut pixels = Vec::with_capacity(self.width * self.height);
        for row in self.area.chunks_exact(self.width + 2) {
            let mut inside = 0.0_f32;
            for area in &row[..self.width] {
                inside += area;
                // Where two outlines overlap it is inside both.
                pixels.push(strength(inside.abs()));
            }
        }
        pixels.iter().any(|p| *p > 0).then_some(pixels)
    }
}

/// How strong a pixel is that a letter covers this much of. The interface mixes
/// colours as they are stored, where half of a light colour on a dark ground
/// looks like much less than half, and thin strokes fade. This makes up for a
/// part of it.
fn strength(covered: f32) -> u8 {
    (covered.min(1.0).powf(0.8) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_render::matrix::Matrix;
    use swf::{Point, PointDelta, StyleChangeData};

    fn px(n: f64) -> Twips {
        Twips::from_pixels(n)
    }

    /// Closed outlines through the points, filled to the right of the way.
    fn letter(outlines: &[&[(f64, f64)]]) -> Shape {
        let mut records = Vec::new();
        for (i, points) in outlines.iter().enumerate() {
            let at = |i: usize| points[i % points.len()];
            records.push(ShapeRecord::StyleChange(Box::new(StyleChangeData {
                move_to: Some(Point::new(px(at(0).0), px(at(0).1))),
                fill_style_0: None,
                fill_style_1: (i == 0).then_some(1),
                line_style: None,
                new_styles: None,
            })));
            for i in 0..points.len() {
                let (from, to) = (at(i), at(i + 1));
                records.push(ShapeRecord::StraightEdge {
                    delta: PointDelta::new(px(to.0) - px(from.0), px(to.1) - px(from.1)),
                });
            }
        }
        ruffle_render::shape_utils::swf_glyph_to_shape(swf::Glyph {
            shape_records: records,
            code: 0,
            advance: 0,
            bounds: None,
        })
    }

    fn at(x: f64, y: f64, scale: f32) -> Place {
        Place::of(&Transform {
            matrix: Matrix {
                a: scale,
                d: scale,
                tx: px(x),
                ty: px(y),
                ..Matrix::IDENTITY
            },
            ..Default::default()
        })
        .expect("upright")
    }

    /// How much of each pixel the picture of a letter covers, in percent, its
    /// width and its corner. The heights stay as they are.
    fn drawn(shape: &Shape, look: Look) -> (Vec<u8>, usize, [i32; 2]) {
        let (bitmap, corner) = draw(shape, Heights::default(), look).expect("a picture");
        let covered = |alpha: u8| (0..=100).find(|p| strength(f32::from(*p) / 100.0) >= alpha);
        let alpha = bitmap.data().iter().skip(3).step_by(4);
        let covered = alpha.map(|a| covered(*a).unwrap()).collect();
        (covered, bitmap.width() as usize, corner)
    }

    #[test]
    fn a_pixel_is_as_strong_as_the_letter_covers_it() {
        // 1.5 pixels wide and 2.25 high, on the baseline.
        let bar = letter(&[&[(0.0, -2.25), (1.5, -2.25), (1.5, 0.0), (0.0, 0.0)]]);
        let (pixels, width, corner) = drawn(&bar, at(0.0, 0.0, 1.0).look);
        assert_eq!((width, corner), (2, [0, -3]));
        assert_eq!(pixels, [25, 13, 100, 50, 100, 50]);
        // The way round does not matter.
        let other = letter(&[&[(0.0, 0.0), (1.5, 0.0), (1.5, -2.25), (0.0, -2.25)]]);
        assert_eq!(drawn(&other, at(0.0, 0.0, 1.0).look).0, pixels);
        // Half a pixel further right, both columns change.
        let (moved, width, _) = drawn(&bar, at(0.5, 0.0, 1.0).look);
        assert_eq!(width, 2);
        assert_eq!(moved[2..4], [50, 100]);
    }

    #[test]
    fn a_hole_stays_open_and_overlapping_strokes_do_not() {
        let square = |from: f64, to: f64| [(from, from), (to, from), (to, to), (from, to)];
        let mut inner = square(1.0, 3.0);
        inner.reverse();
        let ring = letter(&[&square(0.0, 4.0), &inner]);
        let (pixels, width, _) = drawn(&ring, at(0.0, 0.0, 1.0).look);
        assert_eq!(width, 4);
        assert_eq!(pixels[4..8], [100, 0, 0, 100]);
        let twice = letter(&[&square(0.0, 3.0), &square(1.0, 4.0)]);
        let (pixels, _, _) = drawn(&twice, at(0.0, 0.0, 1.0).look);
        assert_eq!(pixels[..4], [100, 100, 100, 0]);
        assert_eq!(pixels[4..8], [100; 4], "both cover its middle");
    }

    #[test]
    fn slanted_and_curved_edges_cover_their_area() {
        let total = |pixels: &[u8]| pixels.iter().map(|p| f64::from(*p) / 100.0).sum::<f64>();
        for scale in [0.3_f32, 0.77, 1.0, 2.6] {
            for x in [0.0, 0.25, 0.4, 0.75] {
                let area = 7.0 * 9.0 / 2.0 * f64::from(scale).powi(2);
                let triangle = letter(&[&[(0.0, 0.0), (7.0, 0.0), (0.0, -9.0)]]);
                let (pixels, _, _) = drawn(&triangle, at(x, 0.0, scale).look);
                assert!((total(&pixels) - area).abs() < 0.3, "{scale} {x}");
            }
        }
        // Under a curve through a corner of its box: five sixths of the box.
        let mut bow = letter(&[&[(0.0, 0.0), (0.0, -8.0)]]);
        bow.shape.pop();
        bow.shape.push(ShapeRecord::CurvedEdge {
            control_delta: PointDelta::new(px(8.0), px(0.0)),
            anchor_delta: PointDelta::new(px(0.0), px(8.0)),
        });
        bow.shape.push(ShapeRecord::StraightEdge {
            delta: PointDelta::new(px(-8.0), px(0.0)),
        });
        let (pixels, _, _) = drawn(&bow, at(0.0, 0.0, 1.0).look);
        let area = 64.0 * 5.0 / 6.0;
        assert!((total(&pixels) - area).abs() < 0.4, "{}", total(&pixels));
    }

    #[test]
    fn a_letter_stands_at_the_nearest_quarter_and_its_line_on_a_whole_pixel() {
        for (x, whole, part) in [
            (10.0, 10, 0),
            (10.1, 10, 0),
            (10.2, 10, 1),
            (10.9, 11, 0),
            (-0.25, -1, 3),
        ] {
            let place = at(x, 0.0, 1.0);
            assert_eq!((place.x, place.look.part), (whole, part), "{x}");
        }
        assert_eq!(at(0.0, 20.4, 1.0).y, 20);
        assert_eq!(at(0.0, 20.6, 1.0).y, 21);
    }

    #[test]
    fn turned_mirrored_and_large_letters_are_shapes() {
        let with = |matrix| {
            Place::of(&Transform {
                matrix,
                ..Default::default()
            })
        };
        assert!(with(Matrix::rotate(0.1)).is_none());
        assert!(with(Matrix::scale(-1.0, 1.0)).is_none());
        assert!(with(Matrix::scale(1.0, 0.8)).is_some());
        let bar = letter(&[&[(0.0, -20.0), (4.0, -20.0), (4.0, 0.0), (0.0, 0.0)]]);
        let picture = |shape: &Shape, scale| {
            draw(shape, Heights::default(), at(0.0, 0.0, scale).look).is_some()
        };
        assert!(picture(&bar, 1.0));
        assert!(!picture(&bar, 10.0));
        // Nothing to draw: a space.
        assert!(!picture(&letter(&[]), 1.0));
    }

    #[test]
    fn the_heights_of_a_font_are_on_whole_pixels() {
        let glyph = |height: f64| swf::Glyph {
            shape_records: letter(&[&[(0.0, -height), (3.0, -height), (3.0, 0.0), (0.0, 0.0)]])
                .shape,
            code: 0,
            advance: 0,
            bounds: None,
        };
        let font = [('x', glyph(5.4)), ('H', glyph(7.3)), ('d', glyph(7.6))];
        let heights = Heights::of(font.iter().map(|(c, g)| (*c, g)));
        assert_eq!(heights, Heights([5.4, 7.3, 7.6]));
        let fit = Fit::new(heights, 1.0);
        for (height, whole) in [
            (0.0, 0.0),
            (-0.1, 0.0),
            (5.4, 5.0),
            (5.55, 5.0),
            (7.3, 7.0),
            (7.6, 8.0),
        ] {
            assert!((fit.at(height) - whole).abs() < 1e-4, "{height}");
        }
        // What is higher stays higher, by no more than a pixel at a time.
        let heights: Vec<f32> = (-40..120).map(|i| fit.at(i as f32 * 0.1)).collect();
        for pair in heights.windows(2) {
            assert!((0.0..=1.05).contains(&(pair[1] - pair[0])), "{pair:?}");
        }

        // A small letter fills whole rows.
        let small = ruffle_render::shape_utils::swf_glyph_to_shape(font[0].1.clone());
        let look = at(0.0, 0.0, 1.0).look;
        let (bitmap, corner) = draw(&small, Heights([5.4, 7.3, 7.6]), look).unwrap();
        assert_eq!((bitmap.height(), corner), (5, [0, -5]));
        assert!(bitmap.data().iter().all(|p| *p == 255));
        let (_, corner) = draw(&small, Heights::default(), look).unwrap();
        assert_eq!(corner, [0, -6], "without them it is as it was");
    }

    #[test]
    fn a_picture_is_made_once_and_makes_room_when_it_is_not_used() {
        let bar = letter(&[&[(0.0, -9.0), (2.0, -9.0), (2.0, 0.0), (0.0, 0.0)]]);
        let text = SmallText::default();
        text.turn(true);
        let mut pictures = Pictures::default();
        let even = Heights::default();
        let (first, corner) = pictures.at(&bar, even, at(5.0, 30.0, 1.0), &text).unwrap();
        assert_eq!(corner, [5, 21]);
        let (again, corner) = pictures.at(&bar, even, at(9.0, 40.0, 1.0), &text).unwrap();
        assert_eq!(corner, [9, 31]);
        assert_eq!(first.atlas_region(), again.atlas_region());
        assert_eq!(pictures.0.len(), 1);

        // Text that grows: some sizes get a picture, and then it is a shape.
        let grown = (0..100)
            .filter(|i| {
                text.next_frame();
                let scale = 1.0 + *i as f32 * 0.01;
                pictures
                    .at(&bar, even, at(0.0, 0.0, scale), &text)
                    .is_some()
            })
            .count();
        assert!((MOST_PICTURES..100).contains(&grown), "{grown}");
        assert!(pictures.0.len() <= MOST_PICTURES);
        // Once it rests there is room again.
        for _ in 0..UNUSED_FRAMES {
            text.next_frame();
        }
        assert!(pictures.at(&bar, even, at(0.0, 0.0, 3.0), &text).is_some());
        assert_eq!(pictures.0.len(), 1);
        assert_eq!(text.pages(), 1);

        // Another player's renderer has pictures of its own.
        let other = SmallText::default();
        other.turn(true);
        let (theirs, _) = pictures.at(&bar, even, at(0.0, 0.0, 3.0), &other).unwrap();
        assert_eq!(pictures.0.len(), 2);
        assert_eq!(theirs.atlas_region().x_min, 1);
    }
}
