//! From SVG text to flat outlines and paints.

use std::fmt;
use std::sync::Arc;

use bevy::math::{Affine2, Mat2};
use bevy::prelude::*;
use usvg::tiny_skia_path::PathSegment;

use crate::{EVEN_ODD, MAX_STOPS, NO_PAINT, Outlines, Paint, Part, VectorArt};

#[derive(Debug)]
pub enum SvgError {
    Parse(usvg::Error),
    /// Nothing in it that can be drawn.
    Empty,
}

impl fmt::Display for SvgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "not a readable SVG: {e}"),
            Self::Empty => write!(f, "the SVG has no shapes to draw"),
        }
    }
}

impl std::error::Error for SvgError {}

/// What a path takes from the groups around it.
#[derive(Clone, Default)]
struct Around {
    fade: f32,
    ids: Vec<String>,
    /// Colour, then offset and blur.
    glow: Option<(Vec4, Vec4)>,
}

struct Reader {
    /// How far a flattened curve may stray.
    tolerance: f32,
    out: Outlines,
    parts: Vec<Part>,
}

pub(crate) fn read(text: &str) -> Result<VectorArt, SvgError> {
    let tree = usvg::Tree::from_str(text, &usvg::Options::default()).map_err(SvgError::Parse)?;
    let size = Vec2::new(tree.size().width(), tree.size().height());
    let mut reader = Reader {
        tolerance: size.max_element() / 8000.0,
        out: Outlines {
            size,
            segments: Vec::new(),
            paints: Vec::new(),
            ids: Vec::new(),
            boxes: Vec::new(),
            warnings: Vec::new(),
        },
        parts: Vec::new(),
    };
    if text.contains("<text") {
        reader.warn("text is left out: convert it to outlines");
    }
    let around = Around {
        fade: 1.0,
        ..default()
    };
    reader.group(tree.root(), &around);
    if reader.parts.is_empty() {
        return Err(SvgError::Empty);
    }
    Ok(VectorArt {
        outlines: Arc::new(reader.out),
        parts: reader.parts,
    })
}

fn affine(t: usvg::Transform) -> Affine2 {
    Affine2::from_mat2_translation(
        Mat2::from_cols(Vec2::new(t.sx, t.ky), Vec2::new(t.kx, t.sy)),
        Vec2::new(t.tx, t.ty),
    )
}

/// How much longer lengths get, on average over directions.
fn scale_of(t: &Affine2) -> f32 {
    t.matrix2.determinant().abs().sqrt()
}

fn rgba(c: usvg::Color, alpha: f32) -> Vec4 {
    Vec3::new(c.red as f32, c.green as f32, c.blue as f32).extend(0.0) / 255.0 + Vec4::W * alpha
}

impl Reader {
    fn warn(&mut self, text: &str) {
        if !self.out.warnings.iter().any(|w| w == text) {
            self.out.warnings.push(text.into());
        }
    }

    fn group(&mut self, group: &usvg::Group, around: &Around) {
        let mut inner = around.clone();
        inner.fade *= group.opacity().get();
        if !group.id().is_empty() {
            inner.ids.push(group.id().into());
        }
        if group.clip_path().is_some() {
            self.warn("clip paths are ignored");
        }
        if group.mask().is_some() {
            self.warn("masks are ignored");
        }
        if group.blend_mode() != usvg::BlendMode::Normal {
            self.warn("blend modes are ignored");
        }
        for primitive in group.filters().iter().flat_map(|f| f.primitives()) {
            let usvg::filter::Kind::DropShadow(shadow) = primitive.kind() else {
                self.warn("filters other than feDropShadow are ignored");
                continue;
            };
            let to_page = affine(group.abs_transform());
            let shift = to_page.transform_vector2(Vec2::new(shadow.dx(), shadow.dy()));
            let blur = shadow.std_dev_x().get().max(shadow.std_dev_y().get()) * scale_of(&to_page);
            inner.glow = Some((
                rgba(shadow.color(), shadow.opacity().get()),
                Vec4::new(shift.x, shift.y, blur.max(0.01), 0.0),
            ));
        }
        for node in group.children() {
            match node {
                usvg::Node::Group(g) => self.group(g, &inner),
                usvg::Node::Path(p) => self.path(p, &inner),
                usvg::Node::Image(_) => self.warn("images are left out"),
                usvg::Node::Text(_) => {}
            }
        }
    }

    fn path(&mut self, path: &usvg::Path, around: &Around) {
        if !path.is_visible() {
            return;
        }
        let to_page = affine(path.abs_transform());
        let fill = path
            .fill()
            .and_then(|f| self.paint(f.paint(), f.opacity().get(), to_page));
        let stroke = path
            .stroke()
            .and_then(|s| self.paint(s.paint(), s.opacity().get(), to_page));
        if fill.is_none() && stroke.is_none() {
            return;
        }
        let half_width = match path.stroke() {
            Some(s) if stroke.is_some() => {
                if s.dasharray().is_some() {
                    self.warn("dashed strokes are drawn solid");
                }
                s.width().get() * 0.5 * scale_of(&to_page)
            }
            _ => 0.0,
        };

        let first = self.out.segments.len();
        let closing = self.flatten(path.data(), to_page);
        let stroked = self.out.segments.len();
        self.out.segments.extend(closing);
        let end = self.out.segments.len();
        if first == end {
            return;
        }
        let outline = self.out.segments[first..end]
            .iter()
            .fold(Rect::EMPTY, |r, s| {
                r.union_point(s.xy()).union_point(s.zw())
            });

        let even_odd = path
            .fill()
            .is_some_and(|f| f.rule() == usvg::FillRule::EvenOdd);
        let (glow_color, glow) = around.glow.unwrap_or_default();
        let mut part = Part {
            bounds: Vec4::ZERO,
            tint: Vec4::ONE,
            glow_color,
            glow,
            reveal: Vec4::new(f32::MIN, f32::MAX, half_width, around.fade),
            range: UVec4::new(
                first as u32,
                stroked as u32,
                end as u32,
                if even_odd { EVEN_ODD } else { 0 },
            ),
            paints: UVec4::new(fill.unwrap_or(NO_PAINT), stroke.unwrap_or(NO_PAINT), 0, 0),
        };
        part.fit_bounds(outline);
        let mut ids = around.ids.clone();
        if !path.id().is_empty() {
            ids.push(path.id().into());
        }
        self.parts.push(part);
        self.out.ids.push(ids);
        self.out.boxes.push(outline);
    }

    /// Adds a path's segments, and returns those that would close its open
    /// outlines.
    fn flatten(&mut self, path: &usvg::tiny_skia_path::Path, to_page: Affine2) -> Vec<Vec4> {
        let at = |p: usvg::tiny_skia_path::Point| to_page.transform_point2(Vec2::new(p.x, p.y));
        let mut closing = Vec::new();
        let (mut start, mut from) = (Vec2::ZERO, Vec2::ZERO);
        for segment in path.segments() {
            match segment {
                PathSegment::MoveTo(p) => {
                    closing.push(Vec4::new(from.x, from.y, start.x, start.y));
                    start = at(p);
                    from = start;
                }
                PathSegment::LineTo(p) => self.line(&mut from, at(p)),
                PathSegment::QuadTo(a, p) => {
                    let (start, a, to) = (from, at(a), at(p));
                    // The same curve as a cubic.
                    let third = 2.0 / 3.0;
                    self.cubic(&mut from, start.lerp(a, third), to.lerp(a, third), to);
                }
                PathSegment::CubicTo(a, b, p) => self.cubic(&mut from, at(a), at(b), at(p)),
                PathSegment::Close => self.line(&mut from, start),
            }
        }
        closing.push(Vec4::new(from.x, from.y, start.x, start.y));
        closing.retain(|s| s.xy() != s.zw());
        closing
    }

    fn line(&mut self, from: &mut Vec2, to: Vec2) {
        if *from != to {
            self.out
                .segments
                .push(Vec4::new(from.x, from.y, to.x, to.y));
            *from = to;
        }
    }

    fn cubic(&mut self, from: &mut Vec2, a: Vec2, b: Vec2, to: Vec2) {
        let start = *from;
        let bend = (start - 2.0 * a + b)
            .length()
            .max((a - 2.0 * b + to).length());
        let steps = (0.75 * bend / self.tolerance).sqrt().ceil().max(1.0) as u32;
        for i in 1..steps {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            let p = start * (u * u * u)
                + a * (3.0 * u * u * t)
                + b * (3.0 * u * t * t)
                + to * (t * t * t);
            self.line(from, p);
        }
        self.line(from, to);
    }

    /// Keeps a paint and returns its number, or `None` if it cannot be drawn.
    fn paint(&mut self, paint: &usvg::Paint, fade: f32, to_page: Affine2) -> Option<u32> {
        let mut kept = Paint {
            row_x: Vec4::ZERO,
            row_y: Vec4::W,
            colors: default(),
            offsets: default(),
        };
        let gradient: &usvg::BaseGradient = match paint {
            usvg::Paint::Color(c) => {
                kept.colors[0] = rgba(*c, fade);
                return self.keep(kept);
            }
            usvg::Paint::LinearGradient(g) => {
                let start = Vec2::new(g.x1(), g.y1());
                let along = Vec2::new(g.x2(), g.y2()) - start;
                let inverse = (to_page * affine(g.transform())).inverse();
                // Distance along the gradient, 0 at its start and 1 at its end.
                let axis = along / along.length_squared().max(1e-12);
                let row = inverse.matrix2.transpose() * axis;
                kept.row_x = Vec4::new(row.x, row.y, (inverse.translation - start).dot(axis), 0.0);
                g
            }
            usvg::Paint::RadialGradient(g) => {
                let centre = Vec2::new(g.cx(), g.cy());
                if centre.distance(Vec2::new(g.fx(), g.fy())) > 1e-3 || g.fr().get() > 0.0 {
                    self.warn("radial gradients are centred: focal points are ignored");
                }
                let unit = Affine2::from_scale(Vec2::splat(1.0 / g.r().get()))
                    * Affine2::from_translation(-centre)
                    * (to_page * affine(g.transform())).inverse();
                let (m, t) = (unit.matrix2, unit.translation);
                kept.row_x = Vec4::new(m.x_axis.x, m.y_axis.x, t.x, 1.0);
                kept.row_y = Vec4::new(m.x_axis.y, m.y_axis.y, t.y, 0.0);
                g
            }
            usvg::Paint::Pattern(_) => {
                self.warn("pattern paints are left out");
                return None;
            }
        };
        if gradient.spread_method() != usvg::SpreadMethod::Pad {
            self.warn("repeating gradients are not repeated");
        }
        let stops = gradient.stops();
        if stops.len() > MAX_STOPS {
            self.warn("only the first 8 stops of a gradient are used");
        }
        let count = stops.len().min(MAX_STOPS);
        kept.row_y.w = count as f32;
        for (i, stop) in stops.iter().take(count).enumerate() {
            kept.colors[i] = rgba(stop.color(), stop.opacity().get() * fade);
            kept.offsets[i / 4][i % 4] = stop.offset().get();
        }
        self.keep(kept)
    }

    fn keep(&mut self, paint: Paint) -> Option<u32> {
        self.out.paints.push(paint);
        Some(self.out.paints.len() as u32 - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VectorShape;

    fn art(body: &str) -> VectorArt {
        read(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 100 50">{body}</svg>"#
        ))
        .unwrap()
    }

    #[test]
    fn the_view_box_scales_shapes_strokes_and_glows() {
        let a = art(
            r##"<filter id="g"><feDropShadow dx="0" dy="0" stdDeviation="3" flood-color="#0af"/></filter>
            <rect x="10" y="5" width="20" height="10" fill="red" stroke="blue" stroke-width="4" filter="url(#g)"/>"##,
        );
        assert_eq!(a.size(), Vec2::new(200.0, 100.0));
        assert_eq!(a.outlines.boxes[0], Rect::new(20.0, 10.0, 60.0, 30.0));
        assert_eq!(a.parts[0].reveal.z, 4.0);
        assert!((a.parts[0].glow.z - 6.0).abs() < 1e-4);
        assert!(a.warnings().is_empty(), "{:?}", a.warnings());
    }

    #[test]
    fn an_open_outline_is_closed_for_its_fill_only() {
        let a = art(r#"<path d="M0 0 H10 V10" fill="red" stroke="blue"/>"#);
        let range = a.parts[0].range;
        assert_eq!((range.y - range.x, range.z - range.x), (2, 3));
        assert_eq!(a.outlines.segments[2], Vec4::new(20.0, 20.0, 0.0, 0.0));
    }

    #[test]
    fn a_groups_id_reaches_its_paths() {
        let a = art(
            r#"<g id="bars"><rect id="health" width="100" height="5"/><rect id="power" y="9" width="100" height="5"/></g>"#,
        );
        let mut shape = VectorShape::new(&a);
        assert!(shape.reveal("health", 0.0, 0.25));
        assert_eq!(shape.0.parts[0].reveal.y, 50.0);
        assert_eq!(shape.0.parts[1].reveal.y, f32::MAX);
        assert!(shape.tint("bars", Color::NONE));
        assert!(shape.0.parts.iter().all(|p| p.tint.w == 0.0));
        assert!(!shape.reveal("missing", 0.0, 1.0));
    }

    #[test]
    fn a_linear_gradient_runs_from_its_start_to_its_end() {
        let a = art(
            r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="10" y1="0" x2="30" y2="0">
            <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>
            <rect width="40" height="10" fill="url(#g)"/>"##,
        );
        let row = a.outlines.paints[0].row_x;
        let along = |x: f32| row.x * x + row.z;
        assert!(along(20.0).abs() < 1e-5 && (along(60.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn what_cannot_be_drawn_is_reported() {
        let a = art(
            r##"<clipPath id="c"><circle r="5"/></clipPath><text>Hi</text>
            <rect width="9" height="9" clip-path="url(#c)" stroke="red" stroke-dasharray="2"/>"##,
        );
        assert_eq!(a.warnings().len(), 3, "{:?}", a.warnings());
        assert!(matches!(
            read(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#),
            Err(SvgError::Empty)
        ));
    }
}
