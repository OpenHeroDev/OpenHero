//! Turns the clips into a list of drawing steps.
//!
//! Flash applies a clip's colour change to every shape in it. Only a clip with
//! a blend mode or a filter gets a layer of its own. A layer with a single
//! shape and no filter gives the same picture as the shape with the blend mode,
//! so the list then has only the shape.

use std::sync::Arc;

use bevy::math::{Affine2, Rect, Vec2};

use super::super::movie::Library;
use super::super::text::Fonts;
use super::super::types::{Blend, ColourChange, DrawOp, Filter, Pixels};
use super::Shared;
use super::world::{Drawn, Field, Kind, World, moved};

/// How far the scale of a moving text may be from the scale it was drawn at,
/// before its letters are drawn again.
const LOOSE: f32 = 1.1;
/// The smallest scale at which a text is drawn.
const SMALLEST_TEXT: f32 = 0.02;

/// Where the painter is in the tree.
#[derive(Clone, Copy)]
struct Place {
    /// How many physical pixels one of the filters' pixels has.
    window: Vec2,
    /// Inside a layer. A part outside the window can still reach into it
    /// through a filter.
    layer: bool,
    /// Inside a mask's shape.
    mask: bool,
}

struct Painter<'a> {
    shared: &'a Shared,
    fonts: &'a Fonts,
    world: &'a mut World,
    view: Option<Rect>,
    ops: Vec<DrawOp>,
    /// Whether a text has to be drawn again at its final scale.
    again: bool,
}

pub(super) fn paint(
    shared: &Shared,
    fonts: &Fonts,
    world: &mut World,
    root: usize,
    view: Option<Rect>,
    expected: usize,
) -> Vec<DrawOp> {
    let mut painter = Painter {
        shared,
        fonts,
        world: &mut *world,
        view,
        ops: Vec::with_capacity(expected + 16),
        again: false,
    };
    let place = Place {
        window: Vec2::ONE,
        layer: false,
        mask: false,
    };
    painter.clip(root, Affine2::IDENTITY, ColourChange::NONE, place);
    let Painter { ops, again, .. } = painter;
    if again {
        world.dirty = true;
    }
    ops
}

fn hides(colour: &ColourChange) -> bool {
    colour.mul[3] <= 0.0 && colour.add[3] <= 0.0
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.min.x < b.max.x && a.max.x > b.min.x && a.min.y < b.max.y && a.max.y > b.min.y
}

/// The box that a step draws into.
fn area_of(library: &Library, op: &DrawOp) -> Option<Rect> {
    match op {
        DrawOp::Shape { shape, at, .. } => {
            // Lines and smooth edges reach a little further than the shape.
            Some(moved(*at, library.mesh(*shape).bounds).inflate(1.0))
        }
        DrawOp::Pixels { at, .. } => Some(moved(
            *at,
            Rect {
                min: Vec2::ZERO,
                max: Vec2::ONE,
            },
        )),
        DrawOp::BeginLayer { area } => Some(*area),
        _ => None,
    }
}

/// How far a filter draws outside of its clip, in physical pixels.
fn spread(filter: &Filter, scale: Vec2) -> Vec2 {
    match filter {
        Filter::Blur { blur, passes } => *blur * 0.5 * f32::from(*passes) * scale + 1.0,
        Filter::Shadow {
            blur,
            distance,
            passes,
            ..
        } => (*blur * 0.5 * f32::from(*passes) + distance.abs()) * scale + 1.0,
        Filter::Colours(_) => Vec2::ZERO,
    }
}

impl Painter<'_> {
    fn clip(&mut self, index: usize, outer: Affine2, colour: ColourChange, place: Place) {
        let clip = &self.world.clips[index];
        if !place.mask && !clip.visible {
            return;
        }
        let at = outer * clip.matrix;
        if !(at.is_finite() && at.matrix2.determinant().abs() > 1e-9) {
            return;
        }
        if place.mask {
            self.contents(index, outer, at, ColourChange::NONE, place);
            return;
        }
        let colour = clip.colour.inside(colour);
        if hides(&colour) {
            return;
        }
        let blend = clip.blend;
        // A text field draws its own shadow.
        let own_shadow = matches!(clip.kind, Kind::Field(_));
        let filters: Vec<Filter> = clip.filters.as_ref().map_or_else(Vec::new, |filters| {
            filters
                .iter()
                .filter(|f| !(own_shadow && matches!(f, Filter::Shadow { .. })))
                .copied()
                .collect()
        });
        if blend == Blend::Normal && filters.is_empty() {
            self.contents(index, outer, at, colour, place);
            return;
        }
        let start = self.ops.len();
        self.ops.push(DrawOp::BeginLayer {
            area: Rect::default(),
        });
        let inside = Place {
            layer: true,
            ..place
        };
        self.contents(index, outer, at, ColourChange::NONE, inside);
        self.end_layer(start, filters, blend, colour, place);
    }

    fn end_layer(
        &mut self,
        start: usize,
        filters: Vec<Filter>,
        blend: Blend,
        colour: ColourChange,
        place: Place,
    ) {
        let library = &self.shared.library;
        let drawn = self.ops[start + 1..]
            .iter()
            .filter_map(|op| area_of(library, op))
            .reduce(|a, b| a.union(b));
        let Some(mut area) = drawn else {
            self.ops.truncate(start);
            return;
        };
        let reach: Vec2 = filters.iter().map(|f| spread(f, place.window)).sum();
        area.min -= reach;
        area.max += reach;
        if let Some(view) = self.view
            && !place.layer
        {
            if !overlap(area, view) {
                self.ops.truncate(start);
                return;
            }
            area.min = area.min.max(view.min - reach);
            area.max = area.max.min(view.max + reach);
        }
        if filters.is_empty() && self.ops.len() == start + 2 {
            let single = match &mut self.ops[start + 1] {
                DrawOp::Shape {
                    shape,
                    colour,
                    blend,
                    ..
                } if library.mesh(*shape).plain => Some((colour, blend)),
                DrawOp::Pixels { colour, blend, .. } => Some((colour, blend)),
                _ => None,
            };
            if let Some((own, mode)) = single
                && *mode == Blend::Normal
            {
                *own = own.inside(colour);
                *mode = blend;
                self.ops.remove(start);
                return;
            }
        }
        area.min = area.min.floor();
        area.max = area.max.ceil();
        self.ops[start] = DrawOp::BeginLayer { area };
        self.ops.push(DrawOp::EndLayer {
            filters,
            scale: place.window,
            colour,
            blend,
        });
    }

    /// Draw what is in a clip. `outer` is the matrix of the parent's space, and
    /// `at` the matrix of the clip's own space.
    fn contents(
        &mut self,
        index: usize,
        outer: Affine2,
        at: Affine2,
        colour: ColourChange,
        place: Place,
    ) {
        match &self.world.clips[index].kind {
            Kind::Shape(_) => self.shape(index, outer, at, colour, place),
            Kind::Field(_) => self.text(index, at, colour, place),
            Kind::Pixels { pixels, size } => {
                let (pixels, at) = (pixels.clone(), at * Affine2::from_scale(*size));
                self.add_pixels(pixels, at, colour, place);
            }
            Kind::Empty | Kind::Sprite { .. } => self.children(index, at, colour, place),
        }
    }

    fn children(&mut self, index: usize, at: Affine2, colour: ColourChange, place: Place) {
        // The masks that are open: the highest depth each one cuts, where its
        // steps begin, and where the steps that it cuts begin.
        let mut masks: Vec<(i32, usize, usize)> = Vec::new();
        for position in 0..self.world.clips[index].children.len() {
            let child = self.world.clips[index].children[position];
            let clip = &self.world.clips[child];
            let (depth, mask_to) = (clip.depth, clip.mask_to);
            while let Some(mask) = masks.pop_if(|mask| depth > mask.0) {
                self.end_mask(mask);
            }
            let window = if self.world.clips[index].parent.is_none() {
                // Filters keep their size in the movie's own pixels, so only
                // the scale of the whole window changes them.
                let axes = (at * self.world.clips[child].matrix).matrix2;
                Vec2::new(axes.x_axis.length(), axes.y_axis.length())
            } else {
                place.window
            };
            let inner = Place { window, ..place };
            let Some(to) = mask_to else {
                self.clip(child, at, colour, inner);
                continue;
            };
            if place.mask {
                continue;
            }
            let start = self.ops.len();
            self.ops.push(DrawOp::BeginMask);
            self.clip(
                child,
                at,
                ColourChange::NONE,
                Place {
                    mask: true,
                    ..inner
                },
            );
            self.ops.push(DrawOp::UseMask);
            masks.push((to, start, self.ops.len()));
        }
        while let Some(mask) = masks.pop() {
            self.end_mask(mask);
        }
    }

    fn end_mask(&mut self, (_, start, content): (i32, usize, usize)) {
        // A mask without a shape shows nothing of what it cuts.
        if self.ops.len() == content || content == start + 2 {
            self.ops.truncate(start);
        } else {
            self.ops.push(DrawOp::EndMask);
        }
    }

    /// Whether a part at this place can be seen in the window.
    fn in_view(&self, area: Rect, place: Place) -> bool {
        place.layer || self.view.is_none_or(|view| overlap(area, view))
    }

    fn add_pixels(&mut self, pixels: Arc<Pixels>, at: Affine2, colour: ColourChange, place: Place) {
        let op = DrawOp::Pixels {
            pixels,
            at,
            colour,
            blend: Blend::Normal,
        };
        if area_of(&self.shared.library, &op).is_some_and(|area| self.in_view(area, place)) {
            self.ops.push(op);
        }
    }

    fn shape(
        &mut self,
        index: usize,
        outer: Affine2,
        at: Affine2,
        colour: ColourChange,
        place: Place,
    ) {
        let clip = &self.world.clips[index];
        let Kind::Shape(shape) = clip.kind else {
            return;
        };
        let library = &self.shared.library;
        let mesh = library.mesh(shape);
        if mesh.draws.is_empty() || (mesh.clear && !place.mask && colour.add[3] <= 0.0) {
            return;
        }
        // A shape with fixed corners can end up elsewhere.
        if clip.slices.is_none() && !self.in_view(moved(at, mesh.bounds).inflate(1.0), place) {
            return;
        }
        let bends = clip
            .slices
            .as_ref()
            .zip(clip.parent)
            .and_then(|(slices, parent)| Some((slices, self.world.bends(self.shared, parent)?)));
        if let Some((slices, bends)) = bends {
            for (cell, part) in slices.0.iter().enumerate() {
                let Some(shape) = *part else { continue };
                let at = outer * bends.cell(cell) * clip.matrix;
                if at.matrix2.determinant().abs() > 1e-9 {
                    self.ops.push(DrawOp::Shape {
                        shape,
                        at,
                        colour,
                        blend: Blend::Normal,
                    });
                }
            }
            return;
        }
        self.ops.push(DrawOp::Shape {
            shape: library.shape_at_scale(shape, line_scale(at)),
            at,
            colour,
            blend: Blend::Normal,
        });
    }

    fn text(&mut self, index: usize, at: Affine2, colour: ColourChange, place: Place) {
        let scale = at.matrix2.determinant().abs().sqrt();
        let Kind::Field(field) = &mut self.world.clips[index].kind else {
            return;
        };
        if field.content.text.is_empty() || scale < SMALLEST_TEXT {
            return;
        }
        let field: &mut Field = field;
        let space = at * Affine2::from_translation(field.corner);
        // The shadow of a text reaches outside of its field.
        let area = field.layout(self.shared, self.fonts).field_box();
        let area = moved(space, area.inflate(16.0));
        if !place.layer && self.view.is_some_and(|view| !overlap(area, view)) {
            return;
        }
        let fresh = match &mut field.drawn {
            None => true,
            Some(drawn) => {
                let change = (scale / drawn.scale).max(drawn.scale / scale);
                let rests = (drawn.wanted / scale - 1.0).abs() < 1e-5;
                drawn.wanted = scale;
                if change < 1.0 + 1e-5 {
                    false
                } else if rests || change > LOOSE {
                    true
                } else {
                    // The text is still growing or shrinking. The next drawing
                    // looks at it again.
                    self.again = true;
                    false
                }
            }
        };
        if fresh {
            let layout = field.layout(self.shared, self.fonts);
            let text = layout.draw(self.fonts, scale, field.scroll);
            field.drawn = Some(Drawn {
                scale,
                wanted: scale,
                text,
            });
        }
        let Some((pixels, area)) = field.drawn.as_ref().and_then(|d| d.text.clone()) else {
            return;
        };
        let size = area.size();
        let at = space * Affine2::from_translation(area.min) * Affine2::from_scale(size);
        self.add_pixels(pixels, at, colour, place);
    }
}

/// The scale that decides how wide a line is under a matrix.
pub(super) fn line_scale(at: Affine2) -> f32 {
    let across = at.matrix2.x_axis + at.matrix2.y_axis;
    let scale = (across.length_squared() * 0.5).sqrt();
    if scale.is_finite() { scale } else { 1.0 }
}
