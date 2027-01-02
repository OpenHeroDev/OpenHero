//! Finds the clip under the mouse.

use bevy::math::{Affine2, Rect, Vec2};
use flash_hud::ruffle_render::matrix::Matrix;
use flash_hud::ruffle_render::shape_utils::shape_hit_test;
use swf::Twips;

use super::Shared;
use super::paint::line_scale;
use super::world::{Kind, World, inverse};

fn holds(area: Rect, at: Vec2, slack: f32) -> bool {
    at.x >= area.min.x - slack
        && at.x <= area.max.x + slack
        && at.y >= area.min.y - slack
        && at.y <= area.max.y + slack
}

impl World {
    /// The topmost of `targets` at a physical pixel.
    pub(super) fn hit(
        &self,
        shared: &Shared,
        root: usize,
        at: Vec2,
        targets: &[usize],
    ) -> Option<usize> {
        if targets.is_empty() || !at.is_finite() {
            return None;
        }
        self.hit_clip(shared, root, Affine2::IDENTITY, at, None, targets)
    }

    /// `outer` is the matrix of the parent's space, `point` a physical pixel
    /// and `target` the innermost target around the clip.
    fn hit_clip(
        &self,
        shared: &Shared,
        index: usize,
        outer: Affine2,
        point: Vec2,
        target: Option<usize>,
        targets: &[usize],
    ) -> Option<usize> {
        let clip = &self.clips[index];
        if !clip.visible || clip.no_mouse {
            return None;
        }
        let at = outer * clip.matrix;
        // The parent can bend a shape with slices away from its own box.
        if clip.slices.is_none() && !self.is_near(shared, index, at, point) {
            return None;
        }
        let target = if targets.contains(&index) {
            Some(index)
        } else {
            target
        };
        for child in clip.children.iter().rev() {
            if self.clips[*child].mask_to.is_some() {
                continue;
            }
            let found = self.hit_clip(shared, *child, at, point, target, targets);
            if found.is_some() && self.masks_show(shared, index, *child, at, point) {
                return found;
            }
        }
        target.filter(|_| self.leaf_holds(shared, index, outer, point))
    }

    /// Whether the clip's box holds the point, with a pixel to spare for thin
    /// lines.
    fn is_near(&self, shared: &Shared, index: usize, at: Affine2, point: Vec2) -> bool {
        let (Some(area), Some(back)) = (self.own_bounds(shared, index), inverse(at)) else {
            return false;
        };
        let axes = back.matrix2;
        let pixel = axes.x_axis.abs().max_element() + axes.y_axis.abs().max_element();
        holds(area, back.transform_point2(point), pixel)
    }

    /// Whether every mask that cuts `child` has a shape at the point.
    fn masks_show(
        &self,
        shared: &Shared,
        index: usize,
        child: usize,
        at: Affine2,
        point: Vec2,
    ) -> bool {
        let depth = self.clips[child].depth;
        self.clips[index].children.iter().all(|mask| {
            let clip = &self.clips[*mask];
            clip.mask_to
                .is_none_or(|to| clip.depth >= depth || to < depth)
                || self.covers(shared, *mask, at, point)
        })
    }

    /// Whether any shape in a clip holds the point.
    fn covers(&self, shared: &Shared, index: usize, outer: Affine2, point: Vec2) -> bool {
        let at = outer * self.clips[index].matrix;
        (self.clips[index].slices.is_some() || self.is_near(shared, index, at, point))
            && (self.leaf_holds(shared, index, outer, point)
                || self.clips[index]
                    .children
                    .iter()
                    .any(|child| self.covers(shared, *child, at, point)))
    }

    /// Whether what the clip itself draws holds the point.
    fn leaf_holds(&self, shared: &Shared, index: usize, outer: Affine2, point: Vec2) -> bool {
        let clip = &self.clips[index];
        let at = outer * clip.matrix;
        match &clip.kind {
            Kind::Empty | Kind::Sprite { .. } => false,
            Kind::Pixels { .. } | Kind::Field(_) => {
                match (self.own_bounds(shared, index), inverse(at)) {
                    (Some(area), Some(back)) => holds(area, back.transform_point2(point), 0.0),
                    _ => false,
                }
            }
            Kind::Shape(shape) => {
                let Some(outline) = &shared.library.mesh(*shape).outline else {
                    return false;
                };
                let bends = clip
                    .slices
                    .as_ref()
                    .and(clip.parent)
                    .and_then(|parent| self.bends(shared, parent));
                let local = match bends {
                    None => inverse(at).map(|back| back.transform_point2(point)),
                    Some(bends) => inverse(outer).zip(inverse(clip.matrix)).map(|(out, back)| {
                        back.transform_point2(bends.undo(out.transform_point2(point)))
                    }),
                };
                let Some(local) = local.filter(|local| local.is_finite()) else {
                    return false;
                };
                // Flash makes a line at least one pixel wide for the mouse too.
                // The test wants to know how large a pixel is in the shape.
                let pixel = 1.0 / line_scale(at).max(1e-4);
                let matrix = Matrix {
                    a: pixel,
                    b: 0.0,
                    c: 0.0,
                    d: pixel,
                    tx: Twips::ZERO,
                    ty: Twips::ZERO,
                };
                let local = swf::Point::from_pixels(f64::from(local.x), f64::from(local.y));
                shape_hit_test(outline, local, &matrix)
            }
        }
    }
}
