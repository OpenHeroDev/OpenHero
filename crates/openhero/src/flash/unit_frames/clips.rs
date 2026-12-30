//! A copy of one of SWTOR's interface clips that code can move and change.
//!
//! [`ClipTree`] holds a symbol of the [`ArtLibrary`] with all the clips in
//! it. A frame's code finds the clips by their instance names, such as
//! `mc_healthBarContainer.mc_hpBar`, and changes them as SWTOR's scripts do:
//! position, size, alpha, colour, visibility and frame.
//!
//! [`ClipTree::paint`] turns the tree into a [`DrawList`], a plain list of
//! rectangles from the back to the front. The tree remembers whether anything
//! really changed since the last list, so setting a value it already has
//! costs nothing.
//!
//! A clip exists for every frame of its parent from the start. Moving a
//! timeline shows and hides clips but never replaces them, so a [`ClipId`]
//! stays good for as long as its tree.

use std::sync::Arc;

use bevy::math::{Rect, Vec2, Vec3, Vec4};

use super::art::{ArtLibrary, CharId, Character, Paint, Picture, Placement, Shape, log_once};
use super::text::{Font, TextBox, TextLayout};

/// One clip of a [`ClipTree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClipId(u32);

impl ClipId {
    /// The whole symbol.
    pub(crate) const ROOT: Self = Self(0);
    /// A clip that was not found. Every change to it does nothing.
    const NONE: Self = Self(u32::MAX);
}

/// A scale and an offset.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    scale: Vec2,
    offset: Vec2,
}

impl Place {
    const IDENTITY: Self = Self {
        scale: Vec2::ONE,
        offset: Vec2::ZERO,
    };

    /// The place of something that stands at `inner` within this place.
    fn then(self, inner: Self) -> Self {
        Self {
            scale: self.scale * inner.scale,
            offset: self.offset + self.scale * inner.offset,
        }
    }

    /// The rectangle after the scale and the offset. A negative scale
    /// mirrors it.
    fn rect(self, rect: Rect) -> Rect {
        Rect::from_corners(
            rect.min * self.scale + self.offset,
            rect.max * self.scale + self.offset,
        )
    }
}

/// Factors and offsets for a colour's red, green, blue and alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tint {
    mul: Vec4,
    add: Vec4,
}

impl Tint {
    const NONE: Self = Self {
        mul: Vec4::ONE,
        add: Vec4::ZERO,
    };

    /// The tint of something with `inner` inside something with this tint.
    fn then(self, inner: Self) -> Self {
        Self {
            mul: self.mul * inner.mul,
            add: self.mul * inner.add + self.add,
        }
    }
}

/// A clip that a display list places in its parent.
#[derive(Debug)]
struct Child {
    depth: u16,
    character: CharId,
    placed_at: u16,
    name: Option<Arc<str>>,
    id: ClipId,
}

#[derive(Debug)]
struct Label {
    style: TextBox,
    text: String,
    layout: TextLayout,
    /// The label as last drawn: the scale, and the picture with its corner.
    drawn: Option<(f32, Option<(Arc<Picture>, Vec2)>)>,
}

#[derive(Debug)]
struct Clip {
    character: CharId,
    frame: usize,
    place: Place,
    tint: Tint,
    /// Code moved or coloured the clip, so its timeline no longer does.
    scripted: bool,
    visible: bool,
    children: Vec<Child>,
    /// A picture on top of the clip, such as an ability's icon.
    picture: Option<Arc<Picture>>,
    label: Option<Label>,
}

/// Which texture an item shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Texture {
    /// Only the item's colour.
    Flat,
    /// The atlas that all frames share.
    Atlas,
    /// One of the list's own pictures.
    Own(usize),
}

/// Where the corners of a stretched picture end along one axis. All values
/// are parts of the whole side, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cuts {
    /// The end of the first corner and the start of the last, on the screen.
    pub(crate) shown: [f32; 2],
    /// The same two places in the picture.
    pub(crate) source: [f32; 2],
}

impl Cuts {
    pub(crate) const NONE: Self = Self {
        shown: [0.0, 1.0],
        source: [0.0, 1.0],
    };

    /// Slice a side that runs from `from` to `to`. The part between `low` and
    /// `high` stretches with `scale`, and the ends keep their size.
    fn new(from: f32, to: f32, low: f32, high: f32, scale: f32) -> Self {
        let scale = scale.abs();
        let whole = to - from;
        let first = (low - from).clamp(0.0, whole);
        let last = (to - high).clamp(0.0, whole);
        let total = whole * scale;
        if whole <= 0.0 || total <= 0.0 || first + last <= 0.0 || first + last > whole {
            return Self::NONE;
        }
        let source = [first / whole, 1.0 - last / whole];
        let shown = if total >= first + last {
            [first / total, 1.0 - last / total]
        } else {
            // Too small for both ends, so they shrink and meet.
            let meet = first / (first + last);
            [meet, meet]
        };
        Self { shown, source }
    }
}

/// One rectangle to draw. Positions are in the symbol's own pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawItem {
    pub(crate) rect: Rect,
    /// Nothing is drawn outside of this.
    pub(crate) clip: Rect,
    pub(crate) texture: Texture,
    /// The part of the texture to show, in pixels.
    pub(crate) part: Rect,
    pub(crate) cuts: [Cuts; 2],
    /// Mirrored left to right, and top to bottom.
    pub(crate) flip: [bool; 2],
    pub(crate) mul: Vec4,
    pub(crate) add: Vec4,
    /// Brightens what is behind it instead of covering it.
    pub(crate) additive: bool,
}

/// Everything a clip tree shows, from the back to the front.
#[derive(Debug, Clone, Default)]
pub(crate) struct DrawList {
    pub(crate) items: Vec<DrawItem>,
    /// The texts and icons that items with [`Texture::Own`] show.
    pub(crate) pictures: Vec<Arc<Picture>>,
}

impl DrawList {
    /// The box around everything that shows.
    pub(crate) fn bounds(&self) -> Option<Rect> {
        self.items
            .iter()
            .map(|item| item.rect.intersect(item.clip))
            .reduce(|a, b| a.union(b))
    }
}

/// Where a tree's pixels land on the screen. Labels use it to be sharp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct View {
    /// Screen pixels for each of the symbol's pixels.
    pub(crate) scale: f32,
    /// The screen position of the symbol's origin, in pixels.
    pub(crate) origin: Vec2,
}

/// What everything inside a clip takes over from the clips around it.
#[derive(Clone, Copy)]
struct Inherited {
    place: Place,
    tint: Tint,
    clip: Rect,
    additive: bool,
}

/// One of SWTOR's clips with everything in it.
#[derive(Debug)]
pub(crate) struct ClipTree {
    library: Arc<ArtLibrary>,
    font: Arc<Font>,
    clips: Vec<Clip>,
    dirty: bool,
}

impl ClipTree {
    /// Make a copy of an exported symbol, given as its movie and its name. A
    /// symbol that did not load gives a tree that draws nothing.
    pub(crate) fn new(library: Arc<ArtLibrary>, font: Arc<Font>, symbol: (&str, &str)) -> Self {
        let character = library.symbol(symbol);
        let mut tree = Self {
            library,
            font,
            clips: Vec::new(),
            dirty: true,
        };
        // An unknown character is an empty clip.
        let character = character.unwrap_or(CharId(u32::MAX));
        tree.add(character, Place::IDENTITY, Tint::NONE);
        tree
    }

    /// Add a clip and, for a sprite, every clip any of its frames holds.
    fn add(&mut self, character: CharId, place: Place, tint: Tint) -> ClipId {
        let id = ClipId(self.clips.len() as u32);
        self.clips.push(Clip {
            character,
            frame: 0,
            place,
            tint,
            scripted: false,
            visible: true,
            children: Vec::new(),
            picture: None,
            label: None,
        });
        let library = self.library.clone();
        let Some(sprite) = library.sprite(character) else {
            return id;
        };
        let mut children: Vec<Child> = Vec::new();
        for placement in sprite.frames.iter().flat_map(|frame| frame.iter()) {
            // Shapes need no clip, unless code can find them by their name.
            let shape = matches!(library.character(placement.character), Character::Shape(_));
            if (shape && placement.name.is_none()) || child_of(&children, placement).is_some() {
                continue;
            }
            let (place, tint) = placed(placement);
            children.push(Child {
                depth: placement.depth,
                character: placement.character,
                placed_at: placement.placed_at,
                name: placement.name.clone(),
                id: self.add(placement.character, place, tint),
            });
        }
        self.clips[id.0 as usize].children = children;
        id
    }

    fn get(&self, id: ClipId) -> Option<&Clip> {
        self.clips.get(id.0 as usize)
    }

    /// Change one clip. `change` says whether it changed anything.
    fn change(&mut self, id: ClipId, change: impl FnOnce(&mut Clip) -> bool) {
        if let Some(clip) = self.clips.get_mut(id.0 as usize) {
            self.dirty |= change(clip);
        }
    }

    /// Change a clip's place. Its timeline no longer moves it afterwards.
    fn move_clip(&mut self, id: ClipId, change: impl FnOnce(&mut Place)) {
        self.change(id, |clip| {
            let before = clip.place;
            change(&mut clip.place);
            clip.scripted = true;
            clip.place != before
        });
    }

    /// Find a clip by its instance names from the root, joined by dots. An
    /// unknown name is written to the log once, and the clip that comes back
    /// ignores every change.
    pub(crate) fn find(&self, path: &str) -> ClipId {
        let mut at = ClipId::ROOT;
        for name in path.split('.') {
            let next = self.get(at).and_then(|clip| {
                let mut children = clip.children.iter();
                children.find(|child| child.name.as_deref() == Some(name))
            });
            let Some(next) = next else {
                log_once(format!("there is no clip {path}"));
                return ClipId::NONE;
            };
            at = next.id;
        }
        at
    }

    /// Put the clip's origin at a place in its parent.
    pub(crate) fn set_position(&mut self, id: ClipId, position: Vec2) {
        self.move_clip(id, |place| place.offset = position);
    }

    /// The clip's origin in its parent.
    pub(crate) fn position(&self, id: ClipId) -> Vec2 {
        self.get(id).map_or(Vec2::ZERO, |clip| clip.place.offset)
    }

    /// Scale the clip, where 1 is its drawn size. A negative value mirrors
    /// it.
    pub(crate) fn set_scale(&mut self, id: ClipId, scale: Vec2) {
        self.move_clip(id, |place| place.scale = scale);
    }

    /// The clip's scale, where 1 is its drawn size.
    pub(crate) fn scale(&self, id: ClipId) -> Vec2 {
        self.get(id).map_or(Vec2::ONE, |clip| clip.place.scale)
    }

    /// Scale the clip sideways until it is `width` wide in its parent, as
    /// Flash's `_width` does.
    pub(crate) fn set_width(&mut self, id: ClipId, width: f32) {
        let own = self.own_bounds(id).map_or(0.0, |bounds| bounds.width());
        let scale = if own > 0.0 { width / own } else { 0.0 };
        self.move_clip(id, |place| place.scale.x = scale);
    }

    /// The width and height of the clip in its parent, as Flash's `_width`
    /// and `_height` give them. Hidden parts count.
    pub(crate) fn size(&self, id: ClipId) -> Vec2 {
        let own = self
            .own_bounds(id)
            .map_or(Vec2::ZERO, |bounds| bounds.size());
        own * self.scale(id).abs()
    }

    pub(crate) fn set_visible(&mut self, id: ClipId, visible: bool) {
        self.change(id, |clip| {
            std::mem::replace(&mut clip.visible, visible) != visible
        });
    }

    pub(crate) fn is_visible(&self, id: ClipId) -> bool {
        self.get(id).is_some_and(|clip| clip.visible)
    }

    /// Set how solid the clip is, from 0 to 1.
    pub(crate) fn set_alpha(&mut self, id: ClipId, alpha: f32) {
        self.change(id, |clip| {
            clip.scripted = true;
            std::mem::replace(&mut clip.tint.mul.w, alpha) != alpha
        });
    }

    /// Replace the clip's colour transform, as Flash's `ColorTransform` does.
    /// Each colour is multiplied by `mul`, and then `add` is added, where 255
    /// is full brightness. The clip becomes fully solid.
    pub(crate) fn set_colour(&mut self, id: ClipId, mul: [f32; 3], add: [f32; 3]) {
        let tint = Tint {
            mul: Vec3::from_array(mul).extend(1.0),
            add: (Vec3::from_array(add) / 255.0).extend(0.0),
        };
        self.change(id, |clip| {
            clip.scripted = true;
            std::mem::replace(&mut clip.tint, tint) != tint
        });
    }

    /// Show the frame with this label. The clip stays there.
    pub(crate) fn goto(&mut self, id: ClipId, label: &str) {
        let library = self.library.clone();
        let Some(clip) = self.get(id) else { return };
        let Some(sprite) = library.sprite(clip.character) else {
            return;
        };
        let Some(&frame) = sprite.labels.get(label) else {
            log_once(format!("a clip has no frame named {label}"));
            return;
        };
        if clip.frame == frame {
            return;
        }
        let Some(list) = sprite.frames.get(frame) else {
            return;
        };
        let moved: Vec<(ClipId, Placement)> = list
            .iter()
            .filter_map(|p| child_of(&clip.children, p).map(|child| (child, p.clone())))
            .collect();
        self.change(id, |clip| {
            clip.frame = frame;
            true
        });
        for (child, placement) in moved {
            self.change(child, |clip| {
                if !clip.scripted {
                    (clip.place, clip.tint) = placed(&placement);
                }
                false
            });
        }
    }

    /// Put a picture on the clip with its top left corner at the clip's
    /// origin, or take it off again.
    pub(crate) fn set_picture(&mut self, id: ClipId, picture: Option<Arc<Picture>>) {
        self.change(id, |clip| {
            let same = clip.picture.as_ref().map(|p| p.id) == picture.as_ref().map(|p| p.id);
            clip.picture = picture;
            !same
        });
    }

    /// Write text on the clip. See [`TextLayout::new`] for the markup.
    pub(crate) fn set_text(&mut self, id: ClipId, style: &TextBox, text: &str) {
        let font = self.font.clone();
        self.change(id, |clip| {
            if let Some(label) = &clip.label
                && label.style == *style
                && label.text == text
            {
                return false;
            }
            clip.label = Some(Label {
                style: *style,
                text: text.to_string(),
                layout: TextLayout::new(&font, style, text),
                drawn: None,
            });
            true
        });
    }

    /// The width and height of the clip's text without the empty border
    /// around it, as Flash's `textWidth` and `textHeight` give them.
    pub(crate) fn text_size(&self, id: ClipId) -> Vec2 {
        self.get(id)
            .and_then(|clip| clip.label.as_ref())
            .map_or(Vec2::ZERO, |label| label.layout.text_size)
    }

    /// The box around what a clip holds, before its own scale.
    fn own_bounds(&self, id: ClipId) -> Option<Rect> {
        let clip = self.get(id)?;
        let mut found: Vec<Rect> = Vec::new();
        match self.library.character(clip.character) {
            Character::Shape(shape) => found.push(shape.bounds),
            Character::Empty => {}
            Character::Sprite(sprite) => {
                for placement in sprite
                    .frames
                    .get(clip.frame)
                    .into_iter()
                    .flat_map(|f| f.iter())
                {
                    if let Some(child) = child_of(&clip.children, placement) {
                        let place = self.get(child)?.place;
                        found.extend(self.own_bounds(child).map(|b| place.rect(b)));
                    } else if let Character::Shape(shape) =
                        self.library.character(placement.character)
                    {
                        found.push(placed(placement).0.rect(shape.bounds));
                    }
                }
            }
        }
        if let Some(picture) = &clip.picture {
            found.push(Rect::from_corners(Vec2::ZERO, picture.size()));
        }
        if let Some(label) = &clip.label {
            found.push(label.layout.bounds);
        }
        found.into_iter().reduce(|a, b| a.union(b))
    }

    /// Whether anything changed since the last [`ClipTree::paint`].
    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// List everything the tree shows, from the back to the front.
    pub(crate) fn paint(&mut self, view: View) -> DrawList {
        self.dirty = false;
        let mut list = DrawList::default();
        let everything = Rect::from_center_half_size(Vec2::ZERO, Vec2::splat(1.0e6));
        let outside = Inherited {
            place: Place::IDENTITY,
            tint: Tint::NONE,
            clip: everything,
            additive: false,
        };
        self.paint_clip(ClipId::ROOT, outside, view, &mut list);
        list
    }

    fn paint_clip(&mut self, id: ClipId, outside: Inherited, view: View, list: &mut DrawList) {
        let library = self.library.clone();
        let Some(clip) = self.get(id) else { return };
        let inside = Inherited {
            place: outside.place.then(clip.place),
            tint: outside.tint.then(clip.tint),
            ..outside
        };
        if !clip.visible || inside.tint.mul.w + inside.tint.add.w <= 0.0 {
            return;
        }
        match library.character(clip.character) {
            Character::Shape(shape) => paint_shape(shape, inside, None, list),
            Character::Empty => {}
            Character::Sprite(sprite) => {
                let grid = sprite.grid.map(|grid| (grid, clip.place.scale));
                let empty: Arc<[Placement]> = Arc::new([]);
                let frame = sprite.frames.get(clip.frame).unwrap_or(&empty);
                // The masks that still cut, each with its last depth.
                let mut masks: Vec<(u16, Rect)> = Vec::new();
                for placement in frame.iter() {
                    masks.retain(|(last, _)| placement.depth <= *last);
                    let child = self.get(id).and_then(|c| child_of(&c.children, placement));
                    let (place, tint) = placed(placement);
                    if let Some(last) = placement.mask_to {
                        // An empty mask cuts nothing.
                        let character = library.character(placement.character);
                        let (place, bounds) = match (child, character) {
                            (Some(child), _) => {
                                let place = self.get(child).map_or(place, |clip| clip.place);
                                (place, self.own_bounds(child))
                            }
                            (None, Character::Shape(shape)) => (place, Some(shape.bounds)),
                            _ => (place, None),
                        };
                        if let Some(bounds) = bounds {
                            masks.push((last, inside.place.then(place).rect(bounds)));
                        }
                        continue;
                    }
                    let mut inner = inside;
                    inner.additive |= placement.additive;
                    for (_, mask) in &masks {
                        inner.clip = inner.clip.intersect(*mask);
                    }
                    if let Some(child) = child {
                        self.paint_clip(child, inner, view, list);
                    } else if let Character::Shape(shape) = library.character(placement.character) {
                        inner.place = inside.place.then(place);
                        inner.tint = inside.tint.then(tint);
                        let grid = grid.filter(|_| place == Place::IDENTITY);
                        paint_shape(shape, inner, grid, list);
                    }
                }
            }
        }
        let Some(clip) = self.clips.get_mut(id.0 as usize) else {
            return;
        };
        if let Some(picture) = &clip.picture {
            let rect = Rect::from_corners(Vec2::ZERO, picture.size());
            let own = Texture::Own(list.pictures.len());
            list.pictures.push(picture.clone());
            push_item(
                list,
                inside,
                inside.place.rect(rect),
                own,
                rect,
                [Cuts::NONE; 2],
            );
        }
        if let Some(label) = &mut clip.label {
            // A label is drawn at its size on the screen and is never
            // stretched, so its letters stay sharp.
            let scale = view.scale * inside.place.scale.x.abs();
            if label.drawn.as_ref().is_none_or(|(at, _)| *at != scale) {
                let drawn = label.layout.draw(&self.font, scale);
                label.drawn = Some((scale, drawn.map(|(p, corner)| (Arc::new(p), corner))));
            }
            if let Some((_, Some((picture, corner)))) = &label.drawn {
                let anchor = (view.origin + inside.place.offset * view.scale).round();
                let min = (anchor + *corner - view.origin) / view.scale;
                let rect = Rect {
                    min,
                    max: min + picture.size() / view.scale,
                };
                let part = Rect::from_corners(Vec2::ZERO, picture.size());
                let own = Texture::Own(list.pictures.len());
                list.pictures.push(picture.clone());
                push_item(list, inside, rect, own, part, [Cuts::NONE; 2]);
            }
        }
    }
}

/// The clip that a display list's entry stands for.
fn child_of(children: &[Child], placement: &Placement) -> Option<ClipId> {
    children
        .iter()
        .find(|child| {
            child.depth == placement.depth
                && child.character == placement.character
                && child.placed_at == placement.placed_at
        })
        .map(|child| child.id)
}

/// A display list entry's own place and colour.
fn placed(placement: &Placement) -> (Place, Tint) {
    (
        Place {
            scale: placement.scale,
            offset: placement.offset,
        },
        Tint {
            mul: placement.mul,
            add: placement.add,
        },
    )
}

/// List a shape's rectangles. `grid` is the middle cell and the scale of the
/// clip around the shape, when that clip keeps the size of its corners.
fn paint_shape(shape: &Shape, inside: Inherited, grid: Option<(Rect, Vec2)>, list: &mut DrawList) {
    for piece in &shape.pieces {
        let rect = inside.place.rect(piece.rect);
        match piece.paint {
            Paint::Flat(colour) => {
                let tint = inside.tint.then(Tint {
                    mul: colour,
                    add: Vec4::ZERO,
                });
                let flat = Inherited { tint, ..inside };
                push_item(
                    list,
                    flat,
                    rect,
                    Texture::Flat,
                    Rect::default(),
                    [Cuts::NONE; 2],
                );
            }
            Paint::Atlas(part) => {
                let cuts = grid.map_or([Cuts::NONE; 2], |(grid, scale)| {
                    let own = piece.rect;
                    [
                        Cuts::new(own.min.x, own.max.x, grid.min.x, grid.max.x, scale.x),
                        Cuts::new(own.min.y, own.max.y, grid.min.y, grid.max.y, scale.y),
                    ]
                });
                push_item(list, inside, rect, Texture::Atlas, part, cuts);
            }
        }
    }
}

fn push_item(
    list: &mut DrawList,
    inside: Inherited,
    rect: Rect,
    texture: Texture,
    part: Rect,
    cuts: [Cuts; 2],
) {
    if rect.intersect(inside.clip).is_empty() {
        return;
    }
    list.items.push(DrawItem {
        rect,
        clip: inside.clip,
        texture,
        part,
        cuts,
        flip: [inside.place.scale.x < 0.0, inside.place.scale.y < 0.0],
        mul: inside.tint.mul,
        add: inside.tint.add,
        additive: inside.additive,
    });
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::HashMap;

    use super::super::art::{Piece, Sprite};
    use super::super::text::tests::square_font;
    use super::*;

    pub(crate) fn placement(depth: u16, character: u32, name: &str) -> Placement {
        Placement {
            depth,
            character: CharId(character),
            placed_at: 0,
            scale: Vec2::ONE,
            offset: Vec2::ZERO,
            mul: Vec4::ONE,
            add: Vec4::ZERO,
            name: (!name.is_empty()).then(|| name.into()),
            mask_to: None,
            additive: false,
        }
    }

    pub(crate) fn sprite(frame: Vec<Placement>) -> Character {
        Character::Sprite(Sprite {
            frames: vec![frame.into()],
            ..Sprite::default()
        })
    }

    pub(crate) fn picture_shape(width: f32, height: f32) -> Character {
        let rect = Rect::new(0.0, 0.0, width, height);
        Character::Shape(Shape {
            bounds: rect,
            pieces: vec![Piece {
                rect,
                paint: Paint::Atlas(rect),
            }],
        })
    }

    pub(crate) fn tree(characters: Vec<Character>, root: u32) -> ClipTree {
        let library = ArtLibrary::from_characters(characters, CharId(root));
        ClipTree::new(Arc::new(library), Arc::new(square_font()), ("", "root"))
    }

    const VIEW: View = View {
        scale: 1.0,
        origin: Vec2::ZERO,
    };

    /// A clip `outer` at (10, 20) that holds a clip `inner` at (5, 0) with a
    /// picture of 20 by 10.
    fn nested() -> ClipTree {
        let mut outer = placement(1, 2, "outer");
        outer.offset = Vec2::new(10.0, 20.0);
        outer.scale = Vec2::splat(2.0);
        let mut inner = placement(1, 1, "inner");
        inner.offset = Vec2::new(5.0, 0.0);
        let characters = vec![
            picture_shape(20.0, 10.0),
            sprite(vec![placement(1, 0, "")]),
            sprite(vec![inner]),
            sprite(vec![outer]),
        ];
        tree(characters, 3)
    }

    #[test]
    fn places_multiply_from_the_outside_in() {
        let mut tree = nested();
        let list = tree.paint(VIEW);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].rect, Rect::new(20.0, 20.0, 60.0, 40.0));
        assert_eq!(list.bounds(), Some(Rect::new(20.0, 20.0, 60.0, 40.0)));
    }

    #[test]
    fn a_negative_scale_mirrors_to_the_left() {
        let mut tree = nested();
        let inner = tree.find("outer.inner");
        tree.set_scale(inner, Vec2::new(-1.0, 1.0));
        let item = tree.paint(VIEW).items[0];
        assert_eq!(item.rect, Rect::new(-20.0, 20.0, 20.0, 40.0));
        assert_eq!(item.flip, [true, false]);
        assert_eq!(tree.size(inner), Vec2::new(20.0, 10.0));
    }

    #[test]
    fn width_is_measured_in_the_parent() {
        let mut tree = nested();
        let outer = tree.find("outer");
        assert_eq!(tree.size(outer), Vec2::new(40.0, 20.0));
        tree.set_width(outer, 10.0);
        assert_eq!(tree.scale(outer), Vec2::new(0.5, 2.0));
        assert_eq!(tree.size(outer), Vec2::new(10.0, 20.0));
    }

    #[test]
    fn only_real_changes_need_a_new_list() {
        let mut tree = nested();
        assert!(tree.is_dirty());
        tree.paint(VIEW);
        let outer = tree.find("outer");
        tree.set_position(outer, Vec2::new(10.0, 20.0));
        tree.set_visible(outer, true);
        tree.set_alpha(outer, 1.0);
        assert!(!tree.is_dirty());
        tree.set_alpha(outer, 0.5);
        assert!(tree.is_dirty());
        assert_eq!(tree.paint(VIEW).items[0].mul.w, 0.5);
        tree.set_visible(outer, false);
        assert!(tree.paint(VIEW).items.is_empty());
    }

    #[test]
    fn a_missing_clip_ignores_changes() {
        let mut tree = nested();
        tree.paint(VIEW);
        let none = tree.find("outer.nothing");
        assert_eq!(none, ClipId::NONE);
        tree.set_width(none, 5.0);
        tree.set_text(none, &TextBox::new(None, [0; 3]), "a");
        tree.goto(none, "a");
        assert!(!tree.is_dirty());
        assert_eq!(tree.size(none), Vec2::ZERO);
    }

    #[test]
    fn a_missing_symbol_draws_nothing() {
        let library = ArtLibrary::load(&|_| None);
        let font = Arc::new(square_font());
        let mut tree = ClipTree::new(Arc::new(library), font, ("a", "b"));
        assert!(tree.paint(VIEW).items.is_empty());
    }

    #[test]
    fn colours_combine_from_the_outside_in() {
        let mut tree = nested();
        let outer = tree.find("outer");
        let inner = tree.find("outer.inner");
        tree.set_colour(outer, [0.5; 3], [51.0; 3]);
        tree.set_colour(inner, [0.5; 3], [51.0; 3]);
        let item = tree.paint(VIEW).items[0];
        assert!((item.mul - Vec4::new(0.25, 0.25, 0.25, 1.0)).length() < 1e-5);
        assert!((item.add - Vec4::new(0.3, 0.3, 0.3, 0.0)).length() < 1e-5);
    }

    #[test]
    fn a_mask_cuts_only_up_to_its_last_depth() {
        let mut mask = placement(1, 1, "mask");
        mask.mask_to = Some(3);
        let characters = vec![
            picture_shape(20.0, 10.0),
            sprite(vec![placement(1, 0, "")]),
            sprite(vec![mask, placement(3, 0, ""), placement(4, 0, "")]),
        ];
        let mut tree = tree(characters, 2);
        let mask = tree.find("mask");
        tree.set_width(mask, 5.0);
        let list = tree.paint(VIEW);
        assert_eq!(list.items.len(), 2);
        assert_eq!(list.items[0].clip, Rect::new(0.0, 0.0, 5.0, 10.0));
        assert!(list.items[1].clip.width() > 1000.0);
        // Cut to nothing, the masked picture is left out.
        tree.set_width(mask, 0.0);
        assert_eq!(tree.paint(VIEW).items.len(), 1);
    }

    #[test]
    fn a_label_moves_the_timeline_and_keeps_its_clips() {
        let mut late = placement(2, 1, "late");
        late.placed_at = 1;
        let mut moved = placement(1, 1, "part");
        moved.offset = Vec2::new(7.0, 0.0);
        let characters = vec![
            picture_shape(20.0, 10.0),
            sprite(vec![placement(1, 0, "")]),
            Character::Sprite(Sprite {
                frames: vec![
                    vec![placement(1, 1, "part")].into(),
                    vec![moved, late].into(),
                ],
                labels: HashMap::from([("full".to_string(), 1)]),
                grid: None,
            }),
        ];
        let mut tree = tree(characters, 2);
        let part = tree.find("part");
        assert_eq!(tree.paint(VIEW).items.len(), 1);
        tree.goto(ClipId::ROOT, "unknown");
        assert!(!tree.is_dirty());
        tree.goto(ClipId::ROOT, "full");
        assert_eq!(tree.paint(VIEW).items.len(), 2);
        assert_eq!(tree.find("part"), part);
        assert_eq!(tree.position(part), Vec2::new(7.0, 0.0));
    }

    #[test]
    fn code_keeps_a_clip_from_its_timeline() {
        let mut moved = placement(1, 1, "part");
        moved.offset = Vec2::new(7.0, 0.0);
        let characters = vec![
            picture_shape(20.0, 10.0),
            sprite(vec![placement(1, 0, "")]),
            Character::Sprite(Sprite {
                frames: vec![vec![placement(1, 1, "part")].into(), vec![moved].into()],
                labels: HashMap::from([("full".to_string(), 1)]),
                grid: None,
            }),
        ];
        let mut tree = tree(characters, 2);
        let part = tree.find("part");
        tree.set_position(part, Vec2::new(1.0, 2.0));
        tree.goto(ClipId::ROOT, "full");
        assert_eq!(tree.position(part), Vec2::new(1.0, 2.0));
    }

    #[test]
    fn corners_keep_their_size_when_a_picture_stretches() {
        // The health bar: 20 wide, its middle from 6.45 to 13.5, scaled 8
        // times.
        let cuts = Cuts::new(0.0, 20.0, 6.45, 13.5, 8.0);
        assert!((cuts.shown[0] * 160.0 - 6.45).abs() < 1e-3);
        assert!(((1.0 - cuts.shown[1]) * 160.0 - 6.5).abs() < 1e-3);
        assert!((cuts.source[0] * 20.0 - 6.45).abs() < 1e-3);
        // Narrower than both ends together, the middle is gone.
        let small = Cuts::new(0.0, 20.0, 6.45, 13.5, 0.25);
        assert_eq!(small.shown[0], small.shown[1]);
        assert!((small.shown[0] - 6.45 / 12.95).abs() < 1e-4);
        assert_eq!(Cuts::new(0.0, 0.0, 0.0, 0.0, 1.0), Cuts::NONE);
    }

    #[test]
    fn text_lands_on_whole_screen_pixels() {
        let mut tree = nested();
        let inner = tree.find("outer.inner");
        let style = TextBox::new(Some(10.0), [255; 3]);
        tree.set_text(inner, &style, "ab");
        assert_eq!(tree.text_size(inner), Vec2::new(10.0, 10.0));
        let view = View {
            scale: 1.5,
            origin: Vec2::new(100.3, 50.7),
        };
        let list = tree.paint(view);
        let text = list.items.last().unwrap();
        assert_eq!(text.texture, Texture::Own(0));
        let corner = text.rect.min * view.scale + view.origin;
        assert!((corner - corner.round()).length() < 1e-3);
        // Drawn at twice the clip's scale times the view's.
        let first = list.pictures[0].id;
        assert_eq!(tree.paint(view).pictures[0].id, first);
    }
}
