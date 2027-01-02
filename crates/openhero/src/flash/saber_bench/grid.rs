//! The soft grid behind the hilt.
//!
//! It is one picture with exactly as many pixels as the display area, so its
//! lines are sharp at every size of the window. It is made again only when the
//! display area changes its size. Drawing it costs one rectangle in each frame.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use super::stage::steady_size;
use crate::flash::retail_ui::TITLE_BLUE;

/// The side of a cell, in the units the window's inside is laid out in.
const CELL: f32 = 24.0;
/// Every so many cells a line is stronger.
const STRONG_EVERY: i32 = 4;
/// How solid a line is, and how solid a stronger one is, from 0 to 1.
const LINE: f32 = 0.05;
const STRONG_LINE: f32 = 0.10;
/// The part of the width and of the height over which the grid fades out at
/// each edge.
const FADE: f32 = 0.25;

/// The grid's picture, and what it was made for.
#[derive(Default)]
pub(super) struct Grid {
    size: UVec2,
    cell: u32,
    line: u32,
    image: Option<Handle<Image>>,
}

impl Grid {
    pub fn image(&self) -> Option<&Handle<Image>> {
        self.image.as_ref()
    }

    /// Makes the picture for a display area of `size` pixels, unless it is
    /// there already. `unit` is how many pixels a layout unit has.
    pub fn fit(&mut self, images: &mut Assets<Image>, size: UVec2, unit: f32) {
        let size = steady_size(self.size, size.min(UVec2::splat(4096)));
        let cell = (CELL * unit).round().max(4.0) as u32;
        let line = (0.75 * unit).round().max(1.0) as u32;
        let same = (self.size, self.cell, self.line) == (size, cell, line);
        if size.min_element() == 0 || (same && self.image.is_some()) {
            return;
        }
        let mut image = Image::new(
            Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            dots(size, cell, line),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::nearest();
        *self = Grid {
            size,
            cell,
            line,
            image: Some(images.add(image)),
        };
    }
}

/// How strong the grid's line is at each place along one side. It is 0 between
/// the lines. A strong line goes through the middle.
fn lines(length: u32, cell: u32, line: u32) -> Vec<f32> {
    let first = (length / 2) as i32 - (line / 2) as i32;
    (0..length as i32)
        .map(|place| {
            let from = place - first;
            if from.rem_euclid(cell as i32) >= line as i32 {
                0.0
            } else if from.div_euclid(cell as i32).rem_euclid(STRONG_EVERY) == 0 {
                STRONG_LINE
            } else {
                LINE
            }
        })
        .collect()
}

/// How much of the grid is left at each place along one side, from 0 at the
/// edges to 1 in the middle.
fn fade(length: u32) -> Vec<f32> {
    (0..length)
        .map(|place| {
            let at = (place as f32 + 0.5) / length as f32;
            let in_from_edge = (at.min(1.0 - at) / FADE).min(1.0);
            in_from_edge * in_from_edge * (3.0 - 2.0 * in_from_edge)
        })
        .collect()
}

/// The pixels of the picture. Only the lines are written, because the rest is
/// clear.
fn dots(size: UVec2, cell: u32, line: u32) -> Vec<u8> {
    let (across, down) = (lines(size.x, cell, line), lines(size.y, cell, line));
    let (fade_x, fade_y) = (fade(size.x), fade(size.y));
    let upright: Vec<usize> = (0..across.len()).filter(|x| across[*x] > 0.0).collect();
    let [red, green, blue, _] = TITLE_BLUE.to_srgba().to_u8_array();
    let wide = size.x as usize;
    let mut pixels = vec![0; wide * size.y as usize * 4];
    for (y, row) in pixels.chunks_exact_mut(wide * 4).enumerate() {
        let mut dot = |x: usize| {
            let solid = across[x].max(down[y]) * fade_x[x] * fade_y[y];
            let solid = (solid * 255.0).round() as u8;
            row[x * 4..x * 4 + 4].copy_from_slice(&[red, green, blue, solid]);
        };
        if down[y] > 0.0 {
            (0..wide).for_each(&mut dot);
        } else {
            upright.iter().copied().for_each(&mut dot);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_is_faint_and_fades_out() {
        let (size, cell, line) = (UVec2::new(1001, 401), 40, 1);
        let pixels = dots(size, cell, line);
        let solid = |x: u32, y: u32| pixels[((y * size.x + x) * 4 + 3) as usize];
        let middle = size / 2;
        // The strong line of the middle, the next line, and the space between.
        assert_eq!(solid(middle.x, middle.y + 10), 26);
        assert_eq!(solid(middle.x + cell, middle.y + 10), 13);
        assert_eq!(solid(middle.x + 10, middle.y + 10), 0);
        assert_eq!(solid(middle.x + 4 * cell, middle.y + 10), 26);
        for x in 0..size.x {
            assert_eq!(solid(x, 0), 0);
            assert_eq!(solid(x, size.y - 1), 0);
        }
        for y in 0..size.y {
            assert_eq!(solid(0, y), 0);
            assert_eq!(solid(size.x - 1, y), 0);
        }
    }

    /// The picture is kept while the display area keeps its size, also when a
    /// window that moves rounds that size differently.
    #[test]
    fn the_grid_is_made_once_for_a_size() {
        let mut images = Assets::<Image>::default();
        let mut grid = Grid::default();
        grid.fit(&mut images, UVec2::ZERO, 1.0);
        assert!(grid.image().is_none());
        grid.fit(&mut images, UVec2::new(900, 300), 1.0);
        let first = grid.image().cloned();
        assert!(first.is_some());
        grid.fit(&mut images, UVec2::new(901, 299), 1.0);
        assert_eq!(grid.image().cloned(), first);
        grid.fit(&mut images, UVec2::new(950, 300), 1.0);
        assert_ne!(grid.image().cloned(), first);
    }
}
