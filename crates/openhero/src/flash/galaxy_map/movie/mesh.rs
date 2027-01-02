//! Shapes of a movie as triangles.

use std::sync::Arc;

use bevy::math::{Affine2, Rect, Vec2};
use flash_hud::ruffle_render::backend::RenderBackend;
use flash_hud::ruffle_render::bitmap::{BitmapHandle, BitmapSize, BitmapSource};
use flash_hud::ruffle_render::shape_utils::{DistilledShape, DrawPath, GradientType};
use flash_hud::ruffle_render::tessellator::{DrawType, Gradient, ShapeTessellator};
use swf::FillStyle;

use super::super::types::Pixels;
use super::read::{Bitmaps, colour, pixels_rect};
use super::{MeshDraw, MeshVertex, Paint, PictureId, ShapeMesh, pixels_key};

/// Movies mark an unused bitmap fill with this id.
const NO_BITMAP: u16 = u16::MAX;
/// How many colours a gradient's ramp has.
const RAMP: u32 = 256;

/// What a shape holds, as far as it changes how it is drawn.
pub(super) struct Description {
    /// The width of the thinnest line, in pixels. Nothing for a shape without
    /// lines.
    pub(super) thinnest: Option<f32>,
    /// See [`ShapeMesh::plain`].
    pub(super) plain: bool,
    pub(super) notes: Vec<String>,
}

fn shows(fill: &FillStyle) -> bool {
    match fill {
        FillStyle::Color(colour) => colour.a > 0,
        FillStyle::Bitmap { id, .. } => *id != NO_BITMAP,
        _ => true,
    }
}

pub(super) fn describe(shape: &swf::Shape, bitmaps: &Bitmaps) -> Description {
    let mut found = Description {
        thinnest: None,
        plain: true,
        notes: Vec::new(),
    };
    let mut filled = false;
    for path in &DistilledShape::from(shape).paths {
        let fill = match path {
            DrawPath::Fill { style, .. } => {
                filled |= shows(style);
                *style
            }
            DrawPath::Stroke { style, .. } => {
                let width = style.width().to_pixels() as f32;
                found.thinnest = Some(found.thinnest.map_or(width, |w| w.min(width)));
                if !style.allow_scale_x() || !style.allow_scale_y() {
                    found
                        .notes
                        .push("a line that keeps its width, drawn as one that scales".into());
                }
                style.fill_style()
            }
        };
        match fill {
            FillStyle::Bitmap { id, .. } if *id != NO_BITMAP && !bitmaps.contains_key(id) => {
                found.notes.push(format!("picture {id} is missing"));
            }
            FillStyle::FocalGradient { .. } => {
                found
                    .notes
                    .push("a focal gradient, drawn as a radial one".into());
            }
            _ => {}
        }
    }
    let layered = shape.shape.iter().any(|record| {
        matches!(record, swf::ShapeRecord::StyleChange(change) if change.new_styles.is_some())
    });
    found.plain = !layered && !(filled && found.thinnest.is_some());
    found
}

/// Tells the tessellator how large the movie's pictures are.
struct Sizes<'a>(&'a Bitmaps);

impl BitmapSource for Sizes<'_> {
    fn bitmap_size(&self, id: u16) -> Option<BitmapSize> {
        let bitmap = self.0.get(&id)?;
        Some(BitmapSize {
            width: bitmap.width,
            height: bitmap.height,
        })
    }

    fn bitmap_handle(&self, _: u16, _: &mut dyn RenderBackend) -> Option<BitmapHandle> {
        None
    }
}

/// Cut a shape into triangles for drawing at `scale`. Lines are at least one
/// pixel wide at that scale, as in Flash. The second list names what is left
/// out.
pub(super) fn tessellate(
    shape: &swf::Shape,
    scale: f32,
    bitmaps: &Bitmaps,
    picture: &mut dyn FnMut(u16) -> Option<PictureId>,
) -> (ShapeMesh, Vec<String>) {
    let made = ShapeTessellator::new().tessellate_shape_with_scale(
        DistilledShape::from(shape),
        &Sizes(bitmaps),
        scale,
    );
    let mut notes = Vec::new();
    let mut draws = Vec::with_capacity(made.draws.len());
    for draw in made.draws {
        let paint = match &draw.draw_type {
            DrawType::Color => Paint::Flat,
            DrawType::Bitmap(bitmap) => {
                let to_uv = from_columns(&bitmap.matrix);
                let Some(picture) = picture(bitmap.bitmap_id).filter(|_| to_uv.is_finite()) else {
                    continue;
                };
                Paint::Picture {
                    picture,
                    to_uv,
                    smooth: bitmap.is_smoothed,
                    repeat: bitmap.is_repeating,
                }
            }
            DrawType::Gradient { matrix, gradient } => {
                let to_unit = from_columns(matrix);
                let Some(gradient) = made.gradients.get(*gradient) else {
                    continue;
                };
                if !to_unit.is_finite() {
                    continue;
                }
                if gradient.repeat_mode != swf::GradientSpread::Pad
                    || gradient.interpolation != swf::GradientInterpolation::Rgb
                {
                    notes.push("a gradient of another kind, drawn as a plain one".into());
                }
                let radial = gradient.gradient_type != GradientType::Linear;
                Paint::Gradient {
                    radial,
                    // The matrix puts the middle of the gradient at a half. A
                    // radial ramp starts there and ends at the rim.
                    to_unit: if radial {
                        Affine2::from_scale(Vec2::splat(2.0))
                            * Affine2::from_translation(Vec2::splat(-0.5))
                            * to_unit
                    } else {
                        to_unit
                    },
                    ramp: Arc::new(ramp(gradient)),
                }
            }
        };
        let vertices = draw
            .vertices
            .iter()
            .map(|v| MeshVertex {
                at: [v.x, v.y],
                colour: colour(&v.color),
            })
            .collect();
        draws.push(MeshDraw {
            paint,
            vertices,
            indices: draw.indices,
        });
    }
    let mesh = ShapeMesh {
        bounds: pixels_rect(&shape.shape_bounds),
        clear: is_clear(&draws),
        draws,
        ..ShapeMesh::default()
    };
    (mesh, notes)
}

fn is_clear(draws: &[MeshDraw]) -> bool {
    draws.iter().all(|draw| {
        matches!(draw.paint, Paint::Flat) && draw.vertices.iter().all(|v| v.colour[3] <= 0.0)
    })
}

/// A matrix that is stored as three columns.
fn from_columns(m: &[[f32; 3]; 3]) -> Affine2 {
    Affine2::from_cols_array(&[m[0][0], m[0][1], m[1][0], m[1][1], m[2][0], m[2][1]])
}

/// The colours of a gradient from its start to its end.
fn ramp(gradient: &Gradient) -> Pixels {
    let mut stops: Vec<(f32, [f32; 4])> = gradient
        .records
        .iter()
        .map(|stop| {
            let c = stop.color;
            let colour = [c.r, c.g, c.b, c.a].map(f32::from);
            (f32::from(stop.ratio), colour)
        })
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut rgba = Vec::with_capacity(RAMP as usize * 4);
    for i in 0..RAMP {
        let at = i as f32;
        let after = stops.iter().position(|stop| stop.0 >= at);
        let value = match after {
            None => stops.last().map_or([0.0; 4], |stop| stop.1),
            Some(0) => stops[0].1,
            Some(next) => {
                let (from, to) = (stops[next - 1], stops[next]);
                let part = (at - from.0) / (to.0 - from.0).max(1e-6);
                std::array::from_fn(|c| from.1[c] + (to.1[c] - from.1[c]) * part)
            }
        };
        rgba.extend(value.map(|c| c.round().clamp(0.0, 255.0) as u8));
    }
    Pixels {
        key: pixels_key(),
        width: RAMP,
        height: 1,
        rgba,
    }
}

/// The part of a shape inside `area`, or nothing when that is empty. A side of
/// `area` can be endless.
pub(super) fn cut(mesh: &ShapeMesh, area: Rect) -> Option<ShapeMesh> {
    let mut draws = Vec::new();
    for draw in &mesh.draws {
        let mut part = MeshDraw {
            paint: draw.paint.clone(),
            vertices: Vec::new(),
            indices: Vec::new(),
        };
        for triangle in draw.indices.chunks_exact(3) {
            let corner = |i: u32| draw.vertices.get(i as usize).copied();
            let (Some(a), Some(b), Some(c)) = (
                corner(triangle[0]),
                corner(triangle[1]),
                corner(triangle[2]),
            ) else {
                continue;
            };
            let mut polygon = vec![a, b, c];
            for (axis, border, keep_above) in [
                (0, area.min.x, true),
                (0, area.max.x, false),
                (1, area.min.y, true),
                (1, area.max.y, false),
            ] {
                if border.is_finite() {
                    polygon = cut_side(&polygon, axis, border, keep_above);
                }
            }
            if polygon.len() < 3 || size(&polygon) < 1e-6 {
                continue;
            }
            let first = part.vertices.len() as u32;
            for i in 1..polygon.len() as u32 - 1 {
                part.indices.extend([first, first + i, first + i + 1]);
            }
            part.vertices.extend(polygon);
        }
        if !part.indices.is_empty() {
            draws.push(part);
        }
    }
    (!draws.is_empty()).then(|| ShapeMesh {
        bounds: mesh.bounds.intersect(area),
        clear: is_clear(&draws),
        plain: mesh.plain,
        draws,
        ..ShapeMesh::default()
    })
}

/// The part of a polygon on one side of an upright or level border.
fn cut_side(polygon: &[MeshVertex], axis: usize, border: f32, keep_above: bool) -> Vec<MeshVertex> {
    let inside = |v: &MeshVertex| {
        if keep_above {
            v.at[axis] >= border
        } else {
            v.at[axis] <= border
        }
    };
    let mut out = Vec::with_capacity(polygon.len() + 1);
    for (i, to) in polygon.iter().enumerate() {
        let from = &polygon[(i + polygon.len() - 1) % polygon.len()];
        if inside(from) != inside(to) {
            let part = (border - from.at[axis]) / (to.at[axis] - from.at[axis]);
            let mut at: [f32; 2] =
                std::array::from_fn(|k| from.at[k] + (to.at[k] - from.at[k]) * part);
            at[axis] = border;
            out.push(MeshVertex {
                at,
                colour: std::array::from_fn(|k| {
                    from.colour[k] + (to.colour[k] - from.colour[k]) * part
                }),
            });
        }
        if inside(to) {
            out.push(*to);
        }
    }
    out
}

/// A polygon's area.
fn size(polygon: &[MeshVertex]) -> f32 {
    let mut twice = 0.0;
    for (i, to) in polygon.iter().enumerate() {
        let from = &polygon[(i + polygon.len() - 1) % polygon.len()];
        twice += from.at[0] * to.at[1] - to.at[0] * from.at[1];
    }
    twice.abs() * 0.5
}
