//! The clips on the galaxy map, as Flash's stage holds them.
//!
//! [`Stage`] keeps a tree of clips made from a [`Library`]. Each clip plays its
//! own timeline by Flash's rules:
//!
//! - A clip that stays on its parent's display list keeps its state when the
//!   parent changes frames. Any other clip is made anew or goes away.
//! - A clip with one frame stands still, and a longer one starts again after
//!   its last frame.
//! - Code that moves, scales or fades a clip takes it off its parent's
//!   timeline. The clip then stays on the display list but no longer moves.
//! - The scripts of a frame run after all clips have moved to their frames.
//!
//! [`Stage::draw`] turns the tree into a [`DrawList`]. Positions in the root are
//! physical pixels of the window. Scales and alphas are in percent.

use std::sync::Arc;

use bevy::math::{Rect, Vec2};

use super::movie::{Library, Symbol};
use super::text::{Fonts, TextContent, TextLook};
use super::types::{DrawList, Pixels};

mod hit;
mod paint;
mod run;
#[cfg(test)]
mod tests;
mod world;

use world::{Kind, World};

/// Finds the picture of an `<img>` tag by its address.
type Pictures = Arc<dyn Fn(&str) -> Option<Arc<Pixels>> + Send + Sync>;

/// A clip on a [`Stage`]. It stays valid until the clip goes away. Flash makes
/// a clip anew when its parent's timeline places it again, and the new clip has
/// another id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ClipId {
    index: u32,
    generation: u32,
}

/// Where a timeline goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Frame<'a> {
    Label(&'a str),
    /// A frame, counted from 1.
    Number(u16),
}

/// What every clip reads and none changes.
struct Shared {
    library: Arc<Library>,
    fonts: Option<Arc<Fonts>>,
    pictures: Option<Pictures>,
}

pub(crate) struct Stage {
    shared: Shared,
    world: World,
    root: usize,
    /// The part of the root that the window shows.
    view: Option<Rect>,
    list: DrawList,
}

impl Stage {
    /// A stage with an empty root. `seed` decides the random numbers of the
    /// movies' scripts.
    pub(crate) fn new(library: Arc<Library>, seed: u64) -> Stage {
        let mut world = World::new(seed);
        let root = world.add_root();
        Stage {
            shared: Shared {
                library,
                fonts: None,
                pictures: None,
            },
            world,
            root,
            view: None,
            list: DrawList::default(),
        }
    }

    /// Set the font. Without it, a text has no size before the first
    /// [`Stage::draw`].
    pub(crate) fn set_fonts(&mut self, fonts: Arc<Fonts>) {
        self.shared.fonts = Some(fonts);
        self.world.forget_texts();
    }

    /// Set where the pictures inside texts come from.
    pub(crate) fn set_pictures(&mut self, pictures: Pictures) {
        self.shared.pictures = Some(pictures);
        self.world.forget_texts();
    }

    /// Set the window's size in physical pixels. Parts outside it are then left
    /// out of the draw list.
    pub(crate) fn set_view(&mut self, size: Vec2) {
        let view = Some(Rect {
            min: Vec2::ZERO,
            max: size,
        });
        if self.view != view {
            self.view = view;
            self.world.dirty = true;
        }
    }

    fn id(&self, index: usize) -> ClipId {
        ClipId {
            index: index as u32,
            generation: self.world.clips[index].generation,
        }
    }

    fn index(&self, clip: ClipId) -> Option<usize> {
        let index = clip.index as usize;
        let found = self.world.clips.get(index)?;
        (found.alive && found.generation == clip.generation).then_some(index)
    }

    pub(crate) fn root(&self) -> ClipId {
        self.id(self.root)
    }

    fn add(&mut self, parent: ClipId, name: &str, kind: impl FnOnce(&Shared) -> Kind) -> ClipId {
        let Some(parent) = self.index(parent) else {
            return ClipId {
                index: u32::MAX,
                generation: 0,
            };
        };
        let kind = kind(&self.shared);
        let made = self.world.attach(&self.shared, parent, name, kind);
        self.world.settle(&self.shared);
        self.id(made)
    }

    /// Put a clip above everything else in `parent`. A parent that is gone
    /// gives the id of no clip.
    pub(crate) fn attach(&mut self, parent: ClipId, symbol: &Symbol, name: &str) -> ClipId {
        let character = symbol.0;
        self.add(parent, name, |shared| {
            world::kind_of(shared, character, None)
        })
    }

    pub(crate) fn attach_empty(&mut self, parent: ClipId, name: &str) -> ClipId {
        self.add(parent, name, |_| Kind::Empty)
    }

    /// Put a picture above everything else in `parent`, `size` pixels large.
    pub(crate) fn attach_pixels(
        &mut self,
        parent: ClipId,
        name: &str,
        pixels: Arc<Pixels>,
        size: Vec2,
    ) -> ClipId {
        self.add(parent, name, |_| Kind::Pixels { pixels, size })
    }

    /// Take a clip and everything in it away. The root stays.
    pub(crate) fn remove(&mut self, clip: ClipId) {
        if let Some(index) = self.index(clip)
            && index != self.root
        {
            self.world.detach(index);
        }
    }

    #[cfg(test)]
    pub(crate) fn exists(&self, clip: ClipId) -> bool {
        self.index(clip).is_some()
    }

    /// The clip at a path such as `a.b.c`, as far as the clips show it in their
    /// current frames. An empty path gives `from`.
    pub(crate) fn find(&self, from: ClipId, path: &str) -> Option<ClipId> {
        let mut at = self.index(from)?;
        for name in path.split('.').filter(|name| !name.is_empty()) {
            at = self.world.child(at, name)?;
        }
        Some(self.id(at))
    }

    /// The child that the timeline placed at this depth in the parent's current
    /// frame. It does not need a name.
    pub(crate) fn child_at_depth(&self, parent: ClipId, depth: u16) -> Option<ClipId> {
        let parent = self.index(parent)?;
        let child = self.world.placed_at_depth(parent, depth)?;
        Some(self.id(child))
    }

    /// Move every playing clip on by one frame, then run the scripts of the new
    /// frames.
    pub(crate) fn tick(&mut self) {
        self.world.tick(&self.shared);
        self.world.settle(&self.shared);
    }

    #[cfg(test)]
    pub(crate) fn play(&mut self, clip: ClipId) {
        if let Some(index) = self.index(clip) {
            self.world.set_playing(index, true);
        }
    }

    #[cfg(test)]
    pub(crate) fn stop(&mut self, clip: ClipId) {
        if let Some(index) = self.index(clip) {
            self.world.set_playing(index, false);
        }
    }

    /// Whether the clip's own timeline moves. What is inside the clip does not
    /// count.
    pub(crate) fn is_playing(&self, clip: ClipId) -> bool {
        self.index(clip).is_some_and(|index| {
            matches!(
                self.world.clips[index].kind,
                Kind::Sprite { playing: true, .. }
            )
        })
    }

    /// Hide every text field that the clip shows now.
    pub(crate) fn hide_fields(&mut self, clip: ClipId) {
        let mut open: Vec<usize> = self.index(clip).into_iter().collect();
        while let Some(at) = open.pop() {
            if matches!(self.world.clips[at].kind, Kind::Field(_)) {
                self.world.set_visible(at, false);
            } else {
                open.extend(&self.world.clips[at].children);
            }
        }
    }

    fn goto(&mut self, clip: ClipId, frame: Frame, play: bool) {
        if let Some(index) = self.index(clip) {
            match frame {
                Frame::Label(label) => self.world.go_label(&self.shared, index, label, play),
                Frame::Number(number) => {
                    self.world
                        .go(&self.shared, index, number.saturating_sub(1), play);
                }
            }
            self.world.settle(&self.shared);
        }
    }

    /// Show a frame and stop there. The frame's script runs in the same call.
    /// A label that the clip does not have changes nothing.
    pub(crate) fn goto_and_stop(&mut self, clip: ClipId, frame: Frame) {
        self.goto(clip, frame, false);
    }

    pub(crate) fn goto_and_play(&mut self, clip: ClipId, frame: Frame) {
        self.goto(clip, frame, true);
    }

    /// `_x` and `_y`. A text field is placed by the corner of its box.
    pub(crate) fn position(&self, clip: ClipId) -> Vec2 {
        self.index(clip)
            .map_or(Vec2::ZERO, |index| self.world.position(index))
    }

    pub(crate) fn set_position(&mut self, clip: ClipId, position: Vec2) {
        if let Some(index) = self.index(clip) {
            self.world.set_position(index, position);
        }
    }

    /// `_xscale` and `_yscale`, in percent.
    pub(crate) fn scale(&self, clip: ClipId) -> Vec2 {
        self.index(clip).map_or(Vec2::splat(100.0), |index| {
            self.world.turn(index).scale * 100.0
        })
    }

    pub(crate) fn set_scale(&mut self, clip: ClipId, percent: Vec2) {
        if let Some(index) = self.index(clip) {
            self.world.set_scale(index, percent * 0.01);
        }
    }

    /// `_width` and `_height`. They are the size of the box around the clip in
    /// its parent's space.
    pub(crate) fn size(&self, clip: ClipId) -> Vec2 {
        self.index(clip)
            .map_or(Vec2::ZERO, |index| self.world.size(&self.shared, index))
    }

    /// Change the clip's scale so that it gets this size. A text field gets a
    /// larger box instead, and its letters stay as they are.
    pub(crate) fn set_size(&mut self, clip: ClipId, size: Vec2) {
        if let Some(index) = self.index(clip) {
            self.world.set_width(&self.shared, index, size.x);
            self.world.set_height(&self.shared, index, size.y);
        }
    }

    /// `_alpha`, in percent.
    #[cfg(test)]
    pub(crate) fn alpha(&self, clip: ClipId) -> f32 {
        self.index(clip)
            .map_or(0.0, |index| self.world.clips[index].colour.mul[3] * 100.0)
    }

    pub(crate) fn set_alpha(&mut self, clip: ClipId, percent: f32) {
        if let Some(index) = self.index(clip) {
            self.world.set_alpha(index, percent * 0.01);
        }
    }

    pub(crate) fn set_visible(&mut self, clip: ClipId, visible: bool) {
        if let Some(index) = self.index(clip) {
            self.world.set_visible(index, visible);
        }
    }

    /// Whether the mouse goes through the clip and everything in it.
    pub(crate) fn set_hit_test_disabled(&mut self, clip: ClipId, disabled: bool) {
        if let Some(index) = self.index(clip) {
            self.world.clips[index].no_mouse = disabled;
        }
    }

    /// The text field that `clip` is, or the lowest one in it.
    fn field_index(&self, clip: ClipId) -> Option<usize> {
        self.world.field_in(self.index(clip)?)
    }

    /// Replace a text field's words and look. For a clip that is no text field,
    /// this changes the lowest field in it.
    pub(crate) fn set_field(&mut self, clip: ClipId, text: TextContent) {
        if let Some(index) = self.field_index(clip) {
            self.world.set_field(index, text);
        }
    }

    /// The look that the movie gives a text field, whatever was written into
    /// it.
    pub(crate) fn field_look(&self, clip: ClipId) -> TextLook {
        self.field_index(clip)
            .and_then(|index| self.world.movie_look(&self.shared, index))
            .unwrap_or_default()
    }

    /// `textWidth` and `textHeight`.
    pub(crate) fn text_size(&self, clip: ClipId) -> Vec2 {
        self.field_index(clip)
            .and_then(|index| self.world.layout(&self.shared, index))
            .map_or(Vec2::ZERO, |layout| layout.size())
    }

    /// Put this line at the top of a text field, counted from 0.
    pub(crate) fn set_text_scroll(&mut self, clip: ClipId, lines: usize) {
        let last = self.text_scroll_max(clip);
        if let Some(index) = self.field_index(clip) {
            self.world.set_scroll(index, lines.min(last));
        }
    }

    /// The last line that can be at the top of a text field.
    pub(crate) fn text_scroll_max(&self, clip: ClipId) -> usize {
        self.field_index(clip)
            .and_then(|index| self.world.layout(&self.shared, index))
            .map_or(0, |layout| layout.last_first_line())
    }

    /// A point of the clip's own space in physical pixels of the window.
    pub(crate) fn to_stage(&self, clip: ClipId, point: Vec2) -> Vec2 {
        self.index(clip).map_or(point, |index| {
            self.world.to_root(index).transform_point2(point)
        })
    }

    /// A physical pixel of the window in the clip's own space.
    pub(crate) fn from_stage(&self, clip: ClipId, point: Vec2) -> Vec2 {
        self.index(clip)
            .and_then(|index| world::inverse(self.world.to_root(index)))
            .map_or(point, |back| back.transform_point2(point))
    }

    /// The box around a clip, in the space of another clip.
    pub(crate) fn bounds(&self, clip: ClipId, space: ClipId) -> Option<Rect> {
        let (clip, space) = (self.index(clip)?, self.index(space)?);
        let at = world::inverse(self.world.to_root(space))? * self.world.to_root(clip);
        self.world.bounds_under(&self.shared, clip, at)
    }

    /// The topmost of `targets` at a physical pixel of the window. The mouse
    /// meets a clip where its shapes are, even where they are fully clear.
    /// Clips that are not in a target let the mouse through.
    pub(crate) fn hit(&self, at: Vec2, targets: &[ClipId]) -> Option<ClipId> {
        let wanted: Vec<usize> = targets.iter().filter_map(|t| self.index(*t)).collect();
        self.world
            .hit(&self.shared, self.root, at, &wanted)
            .map(|index| self.id(index))
    }

    /// Everything to draw, from the back to the front.
    pub(crate) fn draw(&mut self, font: &Fonts) -> DrawList {
        if self.world.dirty {
            self.world.dirty = false;
            let ops = paint::paint(
                &self.shared,
                font,
                &mut self.world,
                self.root,
                self.view,
                self.list.ops.len(),
            );
            self.list = DrawList {
                ops,
                revision: self.list.revision + 1,
            };
        }
        self.list.clone()
    }
}
