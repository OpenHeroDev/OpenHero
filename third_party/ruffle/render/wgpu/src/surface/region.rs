//! OpenHero patch: the part of the stage that a render target covers.
//!
//! Ruffle draws every frame, blend layer and alpha mask layer into textures as
//! large as the whole stage. Most frames of an interface change a small part of
//! it, and most layers hold one small picture. A target can therefore cover
//! only a region of the stage. Every command keeps its stage coordinates, and
//! the globals matrix moves the region to the corner of the target.

use crate::backend::accumulate_command_bounds;
use ruffle_render::commands::{Command, CommandList, RenderBlendMode};
use ruffle_render::transform::Transform;
use std::sync::OnceLock;

/// The smallest side of a region, unless the region around it is smaller.
const SMALLEST_SIDE: u32 = 64;

/// A region starts at a multiple of this many pixels where it can, so that a
/// picture that moves a little keeps using the same globals.
const ORIGIN_STEP: u32 = 16;

/// How far, in pixels, a command may draw outside its worked out bounds. It
/// covers smoothed edges and the width of a line.
const BOUNDS_PAD: f32 = 4.0;

/// Whether targets may cover less than the whole stage. Setting the
/// environment variable `OPENHERO_HUD_FULL_REDRAW` to 1 turns that off, so that
/// both ways can be timed and compared. The variable is read once.
pub fn regions_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("OPENHERO_HUD_FULL_REDRAW").is_none_or(|value| value != "1")
    })
}

/// A rectangle of whole stage pixels.
#[derive(Copy, Clone, Debug, Hash, Eq, PartialEq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Region {
    pub fn whole(size: wgpu::Extent3d) -> Self {
        Self {
            x: 0,
            y: 0,
            width: size.width,
            height: size.height,
        }
    }

    pub fn size(self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        }
    }

    /// A region inside `within` that holds everything of `bounds` that lies in
    /// `within`, or `None` when nothing does. `bounds` is
    /// `[x_min, y_min, x_max, y_max]`. The sides are rounded up to the steps of
    /// `rounded_side`, because the texture pool keeps textures by exact size.
    pub fn covering(bounds: [f32; 4], within: Self) -> Option<Self> {
        let [x_min, y_min, x_max, y_max] = bounds;
        let (x, width) = covering_side(x_min, x_max, within.x, within.width)?;
        let (y, height) = covering_side(y_min, y_max, within.y, within.height)?;
        Some(Self {
            x,
            y,
            width,
            height,
        })
    }

    /// Whether `bounds` has no pixel in common with this region.
    fn misses(self, bounds: [f32; 4]) -> bool {
        let [x_min, y_min, x_max, y_max] = bounds;
        x_max <= self.x as f32
            || y_max <= self.y as f32
            || x_min >= (self.x + self.width) as f32
            || y_min >= (self.y + self.height) as f32
    }
}

/// The start and length of one side of `Region::covering`.
fn covering_side(min: f32, max: f32, start: u32, length: u32) -> Option<(u32, u32)> {
    let end = start + length;
    let first = min.floor().clamp(start as f32, end as f32) as u32;
    let last = max.ceil().clamp(start as f32, end as f32) as u32;
    if last <= first {
        return None;
    }
    let first = (first - first % ORIGIN_STEP).max(start);
    let side = rounded_side(last - first).min(length);
    // A side that was rounded up past the end is moved back instead.
    Some((first.min(end - side), side))
}

/// Rounds up to 64, 96, 128, 192, 256, 384 and so on, which is two sizes for
/// every doubling. A 3840 by 2160 stage has 13 possible widths and 12 possible
/// heights, counting its own.
fn rounded_side(side: u32) -> u32 {
    let mut step = SMALLEST_SIDE;
    loop {
        if side <= step {
            return step;
        }
        if side <= step + step / 2 {
            return step + step / 2;
        }
        step *= 2;
    }
}

/// Whether the list holds something that is only drawn into a target of the
/// whole stage: Stage3D, a PixelBender shader blend or a transform with depth
/// or perspective.
pub fn needs_whole_stage(commands: &CommandList) -> bool {
    let has_depth =
        |transform: &Transform| transform.tz != 0.0 || transform.perspective_projection.is_some();
    commands.commands.iter().any(|command| match command {
        Command::RenderStage3D { .. } | Command::Blend(_, RenderBlendMode::Shader(_)) => true,
        Command::RenderBitmap { transform, .. } | Command::RenderShape { transform, .. } => {
            has_depth(transform)
        }
        Command::Blend(layer, RenderBlendMode::Builtin(_)) => needs_whole_stage(layer),
        Command::RenderAlphaMask {
            maskee_commands,
            mask_commands,
        } => needs_whole_stage(maskee_commands) || needs_whole_stage(mask_commands),
        _ => false,
    })
}

/// Whether a PixelBender shader blend stands anywhere in the list. It may read
/// and change any pixel of the target it is drawn into.
pub fn has_shader_blend(commands: &CommandList) -> bool {
    commands.commands.iter().any(|command| match command {
        Command::Blend(_, RenderBlendMode::Shader(_)) => true,
        Command::Blend(layer, RenderBlendMode::Builtin(_)) => has_shader_blend(layer),
        Command::RenderAlphaMask {
            maskee_commands,
            mask_commands,
        } => has_shader_blend(maskee_commands) || has_shader_blend(mask_commands),
        _ => false,
    })
}

/// Whether a blend layer or alpha mask is part of a mask's own shape, anywhere
/// in the list.
///
/// Such a layer is drawn into the stencil as one rectangle, and its transparent
/// pixels count as well. The mask therefore lets through whatever the layer's
/// texture covers, which in Ruffle is the whole stage. A frame with such a mask
/// has to keep textures of that size, or it would show less.
pub fn has_layer_in_mask_shape(commands: &CommandList) -> bool {
    let mut only_stencil = false;
    commands.commands.iter().any(|command| match command {
        Command::PushMask | Command::DeactivateMask => {
            only_stencil = true;
            false
        }
        Command::ActivateMask | Command::PopMask => {
            only_stencil = false;
            false
        }
        Command::Blend(layer, _) => only_stencil || has_layer_in_mask_shape(layer),
        Command::RenderAlphaMask {
            maskee_commands,
            mask_commands,
        } => {
            only_stencil
                || has_layer_in_mask_shape(maskee_commands)
                || has_layer_in_mask_shape(mask_commands)
        }
        _ => false,
    })
}

/// Where a command list puts color.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ContentBounds {
    /// It cannot be told, so it may be anywhere.
    Unknown,
    /// Nowhere.
    Empty,
    /// Only within `[x_min, y_min, x_max, y_max]`, in stage pixels.
    Within([f32; 4]),
}

impl ContentBounds {
    pub fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Empty, bounds) | (bounds, Self::Empty) => bounds,
            (Self::Within(a), Self::Within(b)) => Self::Within([
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]),
        }
    }

    pub fn intersection(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Empty, _) | (_, Self::Empty) => Self::Empty,
            (Self::Within(a), Self::Within(b)) => {
                let both = [
                    a[0].max(b[0]),
                    a[1].max(b[1]),
                    a[2].min(b[2]),
                    a[3].min(b[3]),
                ];
                if both[0] < both[2] && both[1] < both[3] {
                    Self::Within(both)
                } else {
                    Self::Empty
                }
            }
        }
    }

    /// The region a layer with this content needs, or `None` when it has
    /// nothing in `within`.
    pub fn region(self, within: Region) -> Option<Region> {
        match self {
            Self::Unknown => Some(within),
            Self::Empty => None,
            Self::Within(bounds) => Region::covering(bounds, within),
        }
    }
}

/// Works out where a layer that starts out transparent gets any color.
///
/// The shapes that draw or clear a mask only write to the stencil, so they do
/// not count. A builtin blend mode changes nothing where its layer is
/// transparent: the shaders of the complex modes discard those pixels, and the
/// blend states of the trivial modes keep the old color.
pub fn content_bounds(commands: &CommandList) -> ContentBounds {
    let mut bounds = ContentBounds::Empty;
    let mut only_stencil = false;
    for command in &commands.commands {
        let drawn = match command {
            Command::PushMask | Command::DeactivateMask => {
                only_stencil = true;
                continue;
            }
            Command::ActivateMask | Command::PopMask => {
                only_stencil = false;
                continue;
            }
            command => drawn_bounds(command),
        };
        if drawn == ContentBounds::Unknown {
            return ContentBounds::Unknown;
        }
        if !only_stencil {
            bounds = bounds.union(drawn);
        }
    }
    bounds
}

/// Where one command can change its target, in color or in the stencil.
///
/// A mask command changes no pixel by itself. For a layer this holds only where
/// it is not part of a mask's shape. See `has_layer_in_mask_shape`.
pub fn drawn_bounds(command: &Command) -> ContentBounds {
    match command {
        Command::PushMask | Command::ActivateMask | Command::DeactivateMask | Command::PopMask => {
            ContentBounds::Empty
        }
        Command::Blend(_, RenderBlendMode::Shader(_)) => ContentBounds::Unknown,
        Command::Blend(layer, RenderBlendMode::Builtin(_)) => content_bounds(layer),
        Command::RenderAlphaMask {
            maskee_commands,
            mask_commands,
        } => content_bounds(maskee_commands).intersection(content_bounds(mask_commands)),
        command => command_bounds(command),
    }
}

/// The bounds of one command that is not a layer.
fn command_bounds(command: &Command) -> ContentBounds {
    let mut bounds = None;
    if !accumulate_command_bounds(command, BOUNDS_PAD, &mut bounds) {
        return ContentBounds::Unknown;
    }
    bounds.map_or(ContentBounds::Unknown, ContentBounds::Within)
}

/// Whether a picture, shape, rectangle or line lies wholly outside `region`.
///
/// Such a command may be left out wherever it stands, also between the mask
/// commands. It would touch no pixel of the target, neither its color nor its
/// stencil. Mask commands and layers always answer `false` here.
pub fn is_outside(command: &Command, region: Region) -> bool {
    match command {
        Command::RenderBitmap { .. }
        | Command::RenderShape { .. }
        | Command::DrawRect { .. }
        | Command::DrawLine { .. }
        | Command::DrawLineRect { .. } => match command_bounds(command) {
            ContentBounds::Within(bounds) => region.misses(bounds),
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_render::commands::CommandHandler;
    use ruffle_render::matrix::Matrix;
    use swf::{BlendMode, Color, Twips};

    const STAGE: Region = Region {
        x: 0,
        y: 0,
        width: 3840,
        height: 2160,
    };

    fn square(commands: &mut CommandList, x: i32, y: i32, side: f32) {
        commands.draw_rect(
            Color::RED,
            Matrix::create_box(
                side,
                side,
                Twips::from_pixels_i32(x),
                Twips::from_pixels_i32(y),
            ),
        );
    }

    #[test]
    fn a_region_holds_the_bounds_and_stays_inside() {
        let parents = [
            STAGE,
            Region {
                x: 3000,
                y: 1000,
                width: 768,
                height: 96,
            },
        ];
        for within in parents {
            for x in (0..4000).step_by(37) {
                for (y, w, h) in [(0, 1, 1), (1001, 65, 90), (2100, 700, 300)] {
                    let bounds = [x as f32, y as f32, (x + w) as f32, (y + h) as f32];
                    let x_end = (x + w).min(within.x + within.width);
                    let y_end = (y + h).min(within.y + within.height);
                    let x_start = x.max(within.x);
                    let y_start = y.max(within.y);
                    let Some(region) = Region::covering(bounds, within) else {
                        assert!(x_end <= x_start || y_end <= y_start);
                        continue;
                    };
                    assert!(region.x <= x_start && region.x + region.width >= x_end);
                    assert!(region.y <= y_start && region.y + region.height >= y_end);
                    assert!(region.x >= within.x && region.y >= within.y);
                    assert!(region.x + region.width <= within.x + within.width);
                    assert!(region.y + region.height <= within.y + within.height);
                }
            }
        }
    }

    #[test]
    fn regions_come_in_few_sizes() {
        let widths: std::collections::BTreeSet<_> = (1..=STAGE.width)
            .map(|w| {
                Region::covering([0.0, 0.0, w as f32, 1.0], STAGE)
                    .unwrap()
                    .width
            })
            .collect();
        assert_eq!(widths.len(), 13, "{widths:?}");
        assert_eq!(widths.last(), Some(&STAGE.width));
    }

    #[test]
    fn a_stage_smaller_than_the_smallest_side_is_kept() {
        let stage = Region {
            x: 0,
            y: 0,
            width: 20,
            height: 10,
        };
        assert_eq!(Region::covering([3.0, 3.0, 4.0, 4.0], stage), Some(stage));
    }

    #[test]
    fn masks_and_layers_count_only_where_they_color() {
        let mut layer = CommandList::new();
        square(&mut layer, 500, 500, 10.0);
        let mut commands = CommandList::new();
        commands.push_mask();
        square(&mut commands, 0, 0, 3000.0);
        commands.activate_mask();
        square(&mut commands, 100, 200, 10.0);
        commands.blend(layer, RenderBlendMode::Builtin(BlendMode::Invert));
        commands.deactivate_mask();
        square(&mut commands, 0, 0, 3000.0);
        commands.pop_mask();
        assert_eq!(
            content_bounds(&commands),
            ContentBounds::Within([96.0, 196.0, 514.0, 514.0])
        );
        assert_eq!(content_bounds(&CommandList::new()), ContentBounds::Empty);
    }

    #[test]
    fn an_alpha_mask_colors_only_where_both_layers_do() {
        let mut maskee = CommandList::new();
        square(&mut maskee, 0, 0, 100.0);
        let mut mask = CommandList::new();
        square(&mut mask, 50, 50, 100.0);
        let mut commands = CommandList::new();
        commands.render_alpha_mask(maskee.clone(), mask);
        assert_eq!(
            content_bounds(&commands),
            ContentBounds::Within([46.0, 46.0, 104.0, 104.0])
        );
        let mut commands = CommandList::new();
        commands.render_alpha_mask(maskee, CommandList::new());
        assert_eq!(content_bounds(&commands), ContentBounds::Empty);
    }

    #[test]
    fn layers_in_mask_shapes_are_found_at_any_depth() {
        let layer = |inner: CommandList| {
            let mut commands = CommandList::new();
            commands.blend(inner, RenderBlendMode::Builtin(BlendMode::Layer));
            commands
        };
        let masked = |shape: &CommandList, content: &CommandList| {
            let mut commands = CommandList::new();
            commands.push_mask();
            commands.commands.extend(shape.commands.iter().cloned());
            commands.activate_mask();
            commands.commands.extend(content.commands.iter().cloned());
            commands.deactivate_mask();
            commands.commands.extend(shape.commands.iter().cloned());
            commands.pop_mask();
            commands
        };
        let mut plain = CommandList::new();
        square(&mut plain, 0, 0, 10.0);
        let blended = layer(plain.clone());
        assert!(!has_layer_in_mask_shape(&masked(&plain, &blended)));
        assert!(has_layer_in_mask_shape(&masked(&blended, &plain)));
        assert!(has_layer_in_mask_shape(&layer(masked(&blended, &plain))));
    }

    #[test]
    fn only_drawing_outside_the_region_is_left_out() {
        let region = Region {
            x: 128,
            y: 128,
            width: 64,
            height: 64,
        };
        let mut commands = CommandList::new();
        square(&mut commands, 0, 0, 100.0);
        square(&mut commands, 0, 0, 126.0);
        square(&mut commands, 0, 0, 3000.0);
        commands.draw_rect(Color::RED, Matrix::scale(f32::NAN, 1.0));
        commands.push_mask();
        let outside: Vec<_> = commands
            .commands
            .iter()
            .map(|command| is_outside(command, region))
            .collect();
        assert_eq!(outside, [true, false, false, false, false]);
    }
}
