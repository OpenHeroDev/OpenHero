//! The two kinds of bar that cast bars and nameplates use, with SWTOR's own
//! arithmetic.

use bevy::math::Vec2;

use super::clips::{ClipId, ClipTree};

/// The bar of a cast bar. A mask uncovers the fill from the left, and a
/// bright tail sits on the fill's end.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BarWithTail {
    clip: ClipId,
    bar: ClipId,
    mask: ClipId,
    tail: ClipId,
    /// The width of the full bar.
    width: f32,
}

impl BarWithTail {
    /// Use the bar clip at `path`, `width` wide when it is full. It starts
    /// empty.
    ///
    /// The movie has a second mask over the tail, `mc_mask2`. SWTOR's script
    /// looks for it under another name and never moves it, so it stays as
    /// drawn here as well.
    pub(crate) fn new(tree: &mut ClipTree, path: &str, width: f32) -> Self {
        let part = |name: &str| tree.find(&format!("{path}.{name}"));
        let bar = Self {
            clip: tree.find(path),
            bar: part("mc_bar"),
            mask: part("mc_mask"),
            tail: part("mc_tail"),
            width,
        };
        let hotspot = part("mc_hotspot");
        tree.set_width(bar.bar, width);
        tree.set_width(hotspot, width);
        bar.set(tree, 0.0);
        bar
    }

    /// The clip that holds the whole bar.
    pub(crate) fn clip(&self) -> ClipId {
        self.clip
    }

    /// Fill the bar to a part of its width, from 0 to 1. A time divided by a
    /// length of zero counts as empty.
    pub(crate) fn set(&self, tree: &mut ClipTree, part: f32) {
        let part = if part.is_nan() {
            0.0
        } else {
            part.clamp(0.0, 1.0)
        };
        let filled = self.width * part;
        tree.set_width(self.mask, filled);
        tree.set_visible(self.tail, part > 0.0 && part < 1.0);
        if part > 0.0 {
            let start = tree.position(self.mask).x;
            let at = tree.position(self.tail);
            let half = tree.size(self.tail).x * 0.5;
            tree.set_position(self.tail, Vec2::new(start + filled - half, at.y));
        }
    }
}

/// A bar of a nameplate. The fill itself becomes wider and keeps its corners.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlateBar {
    fill: ClipId,
    /// The width of the fill at 0 and at 1.
    empty: f32,
    full: f32,
}

impl PlateBar {
    /// The empty edge around the fill of the health bar and the Resolve bar,
    /// on both sides together.
    const PADDING: f32 = 6.0;
    /// The room for the icon, to the left of the cast bar's fill.
    const CAST_LEFT: f32 = 40.0;
    /// The empty edge to the right of the cast bar's fill.
    const CAST_RIGHT: f32 = 4.0;

    /// The health bar or the Resolve bar, from its fill and its background.
    pub(crate) fn health(tree: &ClipTree, fill: ClipId, background: ClipId) -> Self {
        Self {
            fill,
            empty: Self::PADDING,
            full: tree.size(background).x,
        }
    }

    /// The small cast bar, from its fill and its background.
    pub(crate) fn cast(tree: &ClipTree, fill: ClipId, background: ClipId) -> Self {
        Self {
            fill,
            empty: Self::CAST_RIGHT,
            full: tree.size(background).x - Self::CAST_LEFT,
        }
    }

    /// Fill the bar to a part of its width, from 0 to 1. From 98% on, the
    /// fill has a finished right end.
    pub(crate) fn set(&self, tree: &mut ClipTree, part: f32) {
        let part = if part.is_nan() {
            0.0
        } else {
            part.clamp(0.0, 1.0)
        };
        let label = if part < 0.98 {
            "notFullState"
        } else {
            "fullState"
        };
        tree.goto(self.fill, label);
        tree.set_width(self.fill, (self.full - self.empty) * part + self.empty);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::art::{Character, Sprite};
    use super::super::clips::tests::{picture_shape, placement, sprite, tree};
    use super::*;

    /// The parts of SWTOR's cast bar fill, with their real sizes.
    fn cast_tree() -> ClipTree {
        let mut mask = placement(1, 1, "mc_mask");
        mask.mask_to = Some(5);
        let characters = vec![
            picture_shape(9.0, 10.0),
            sprite(vec![placement(1, 0, "")]),
            picture_shape(262.0, 10.0),
            sprite(vec![placement(1, 2, "")]),
            picture_shape(66.0, 10.0),
            sprite(vec![placement(1, 4, "")]),
            sprite(vec![
                mask,
                placement(3, 3, "mc_bar"),
                placement(9, 5, "mc_tail"),
                placement(14, 3, "mc_hotspot"),
            ]),
            sprite(vec![placement(1, 6, "mc_castBar")]),
        ];
        tree(characters, 7)
    }

    #[test]
    fn the_tail_sits_on_the_end_of_the_fill() {
        let mut tree = cast_tree();
        let bar = BarWithTail::new(&mut tree, "mc_castBar", 216.0);
        let find = |tree: &ClipTree, name: &str| tree.find(&format!("mc_castBar.{name}"));
        let tail = find(&tree, "mc_tail");
        let mask = find(&tree, "mc_mask");
        let fill = find(&tree, "mc_bar");
        assert!(!tree.is_visible(tail));
        assert!((tree.size(fill).x - 216.0).abs() < 1e-3);
        bar.set(&mut tree, 0.5);
        assert!((tree.size(mask).x - 108.0).abs() < 1e-3);
        assert!((tree.position(tail).x - 75.0).abs() < 1e-3);
        assert!(tree.is_visible(tail));
        bar.set(&mut tree, 1.5);
        assert!((tree.size(mask).x - 216.0).abs() < 1e-3);
        assert!(!tree.is_visible(tail));
        bar.set(&mut tree, f32::NAN);
        assert_eq!(tree.size(mask).x, 0.0);
        assert!(!tree.is_visible(tail));
    }

    fn plate_tree() -> ClipTree {
        let fill = |shape: u32| vec![placement(1, shape, "")];
        let mut full = fill(0);
        full[0].placed_at = 1;
        let characters = vec![
            picture_shape(20.0, 12.0),
            Character::Sprite(Sprite {
                frames: vec![fill(0).into(), full.into()],
                labels: HashMap::from([
                    ("notFullState".to_string(), 0),
                    ("fullState".to_string(), 1),
                ]),
                grid: None,
            }),
            picture_shape(160.0, 14.0),
            sprite(vec![placement(1, 2, "")]),
            sprite(vec![placement(1, 3, "back"), placement(2, 1, "fill")]),
        ];
        tree(characters, 4)
    }

    #[test]
    fn a_plates_fill_runs_from_its_edge_to_the_whole_width() {
        let mut tree = plate_tree();
        let (fill, back) = (tree.find("fill"), tree.find("back"));
        let health = PlateBar::health(&tree, fill, back);
        for (part, width) in [(0.0, 6.0), (0.5, 83.0), (1.0, 160.0)] {
            health.set(&mut tree, part);
            assert!((tree.size(fill).x - width).abs() < 1e-3);
        }
        let cast = PlateBar::cast(&tree, fill, back);
        for (part, width) in [(0.0, 4.0), (0.5, 62.0), (1.0, 120.0)] {
            cast.set(&mut tree, part);
            assert!((tree.size(fill).x - width).abs() < 1e-3);
        }
    }
}
