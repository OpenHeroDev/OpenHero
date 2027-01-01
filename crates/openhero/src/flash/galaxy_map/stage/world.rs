//! The tree of clips and the rules that move it.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

use bevy::math::{Affine2, Mat2, Rect, Vec2};

use super::super::movie::script::Op;
use super::super::movie::{CharId, Character, FieldDef, Placement, Slices, log_once};
use super::super::text::{Align, AutoSize, Fonts, TextContent, TextLayout, TextLook};
use super::super::types::{Blend, ColourChange, Filter, Pixels, ShapeId};
use super::Shared;

/// Clips that code attaches have depths from 0, and the timelines' clips are
/// below them, as in Flash.
const TIMELINE: i32 = -16384;
/// The most scripts that run after one step. Two scripts that send each other
/// back and forth end here.
const MAX_SCRIPTS: usize = 20_000;

fn timeline_depth(depth: u16) -> i32 {
    TIMELINE + i32::from(depth)
}

pub(super) enum Kind {
    Empty,
    Sprite {
        id: CharId,
        /// Counted from 0.
        frame: u16,
        frames: u16,
        playing: bool,
    },
    Shape(ShapeId),
    Field(Box<Field>),
    Pixels {
        pixels: Arc<Pixels>,
        size: Vec2,
    },
}

/// A text field on the stage.
pub(super) struct Field {
    def: CharId,
    /// The corner of the field's box in its own space.
    pub(super) corner: Vec2,
    pub(super) content: TextContent,
    pub(super) layout: OnceLock<TextLayout>,
    /// The line at the top.
    pub(super) scroll: usize,
    pub(super) drawn: Option<Drawn>,
}

/// A field's text as it was last drawn.
pub(super) struct Drawn {
    pub(super) scale: f32,
    /// The scale that the last drawing asked for.
    pub(super) wanted: f32,
    pub(super) text: Option<(Arc<Pixels>, Rect)>,
}

impl Field {
    pub(super) fn layout(&self, shared: &Shared, fonts: &Fonts) -> &TextLayout {
        self.layout.get_or_init(|| {
            TextLayout::new(fonts, &self.content, &|address| {
                shared.pictures.as_ref().and_then(|find| find(address))
            })
        })
    }

    fn forget(&mut self) {
        self.layout = OnceLock::new();
        self.drawn = None;
    }
}

/// A clip's matrix in the parts that code can change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Turn {
    /// 1 is the clip's own size.
    pub(super) scale: Vec2,
    /// In radians.
    pub(super) rotation: f32,
    /// How much further the y axis is turned than the x axis.
    skew: f32,
}

impl Turn {
    fn of(matrix: Mat2) -> Self {
        let (x, y) = (matrix.x_axis, matrix.y_axis);
        let rotation = x.y.atan2(x.x);
        Self {
            scale: Vec2::new(x.length(), y.length()),
            rotation,
            skew: (-y.x).atan2(y.y) - rotation,
        }
    }

    fn matrix(self) -> Mat2 {
        if self.rotation == 0.0 && self.skew == 0.0 {
            return Mat2::from_diagonal(self.scale);
        }
        let (sin, cos) = self.rotation.sin_cos();
        let (skew_sin, skew_cos) = (self.rotation + self.skew).sin_cos();
        Mat2::from_cols(
            Vec2::new(cos, sin) * self.scale.x,
            Vec2::new(-skew_sin, skew_cos) * self.scale.y,
        )
    }
}

pub(super) struct Clip {
    /// Counts the clips that had this place before.
    pub(super) generation: u32,
    pub(super) alive: bool,
    pub(super) parent: Option<usize>,
    /// From the lowest to the highest.
    pub(super) children: Vec<usize>,
    pub(super) depth: i32,
    pub(super) name: Option<Arc<str>>,
    /// The frame and the character that put the clip on its parent's timeline.
    /// It is the same clip only while both stay the same.
    origin: Option<(u16, CharId)>,
    pub(super) matrix: Affine2,
    /// Set once code asks for a part of the matrix. A scale of 0 would lose
    /// the rotation otherwise.
    turn: Option<Turn>,
    pub(super) colour: ColourChange,
    pub(super) blend: Blend,
    pub(super) filters: Option<Arc<[Filter]>>,
    /// The highest depth that this mask cuts.
    pub(super) mask_to: Option<i32>,
    pub(super) slices: Option<Arc<Slices>>,
    pub(super) visible: bool,
    pub(super) no_mouse: bool,
    /// Whether code took the clip off its parent's timeline.
    scripted: bool,
    /// Whether the clip is in [`World::playing`].
    listed: bool,
    pub(super) kind: Kind,
    /// The box around the clip's contents in its own space. When it is set, it
    /// is set for everything in the clip too.
    bounds: OnceLock<Option<Rect>>,
}

impl Clip {
    fn new(generation: u32, kind: Kind) -> Self {
        Self {
            generation,
            alive: true,
            parent: None,
            children: Vec::new(),
            depth: 0,
            name: None,
            origin: None,
            matrix: Affine2::IDENTITY,
            turn: None,
            colour: ColourChange::NONE,
            blend: Blend::Normal,
            filters: None,
            mask_to: None,
            slices: None,
            visible: true,
            no_mouse: false,
            scripted: false,
            listed: false,
            kind,
            bounds: OnceLock::new(),
        }
    }
}

enum Job {
    Script(Arc<[Op]>),
    /// Go to the frame that the clip starts with.
    Start(Arc<str>),
}

pub(super) struct World {
    pub(super) clips: Vec<Clip>,
    free: Vec<usize>,
    /// The clips that may move to another frame, with their generations.
    playing: Vec<(usize, u32)>,
    jobs: VecDeque<(usize, u32, Job)>,
    random: u64,
    /// Whether the next drawing differs from the last one.
    pub(super) dirty: bool,
}

/// What a character is on the stage. `filters` are the ones that the timeline
/// gives it.
pub(super) fn kind_of(shared: &Shared, id: CharId, filters: Option<&[Filter]>) -> Kind {
    match shared.library.character(id) {
        Character::Empty => Kind::Empty,
        Character::Shape(shape) => Kind::Shape(*shape),
        Character::Sprite(sprite) => Kind::Sprite {
            id,
            frame: 0,
            frames: sprite.frames.len().min(usize::from(u16::MAX)) as u16,
            playing: sprite.frames.len() > 1,
        },
        Character::Field(def) => Kind::Field(Box::new(Field {
            def: id,
            corner: def.bounds.min,
            content: TextContent {
                look: look_of(def, filters),
                html: def.html,
                text: def.text.clone(),
            },
            layout: OnceLock::new(),
            scroll: 0,
            drawn: None,
        })),
    }
}

/// The look of a text field in its movie.
fn look_of(def: &FieldDef, filters: Option<&[Filter]>) -> TextLook {
    TextLook {
        size: def.size,
        colour: def.colour,
        // In a field with markup, only the markup makes letters bold or spaces
        // them out. A script that writes plain words into it gets neither, as
        // the headings and the buttons of SWTOR's map show.
        bold: def.bold && !def.html,
        align: match def.align {
            swf::TextAlign::Center => Align::Center,
            swf::TextAlign::Right => Align::Right,
            swf::TextAlign::Left | swf::TextAlign::Justify => Align::Left,
        },
        leading: def.leading,
        letter_spacing: if def.html { 0.0 } else { def.letter_spacing },
        indent: def.indent,
        margins: def.margins,
        multiline: def.multiline,
        wrap: def.wrap,
        auto_size: if def.auto_size {
            AutoSize::Left
        } else {
            AutoSize::None
        },
        shadow: filters
            .unwrap_or_default()
            .iter()
            .find(|f| matches!(f, Filter::Shadow { .. }))
            .copied(),
        width: def.bounds.width(),
        height: def.bounds.height(),
        ..TextLook::default()
    }
}

/// The inverse of a matrix, or nothing when it flattens the clip.
pub(super) fn inverse(matrix: Affine2) -> Option<Affine2> {
    if !matrix.is_finite() || matrix.matrix2.determinant().abs() <= 1e-12 {
        return None;
    }
    Some(matrix.inverse()).filter(|back| back.is_finite())
}

/// Whether a matrix turns nothing, apart from mirroring.
fn is_straight(matrix: Mat2) -> bool {
    matrix.x_axis.y.abs() < 1e-5 && matrix.y_axis.x.abs() < 1e-5
}

/// The upright box around a box that a matrix moves.
pub(super) fn moved(matrix: Affine2, area: Rect) -> Rect {
    let half = (area.max - area.min) * 0.5;
    let middle = matrix.transform_point2(area.min + half);
    let reach = matrix.matrix2.x_axis.abs() * half.x + matrix.matrix2.y_axis.abs() * half.y;
    Rect {
        min: middle - reach,
        max: middle + reach,
    }
}

/// How a clip with fixed corners bends its shapes, for columns or for rows.
/// Each of the three cells has a factor and an offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Bend {
    pub(super) cells: [(f32, f32); 3],
    /// The borders of the middle cell before the bend.
    borders: [f32; 2],
}

impl Bend {
    /// The corners of a shape from `low` to `high` keep their size in a clip
    /// that is stretched by `scale`. The middle cell takes the rest.
    pub(super) fn new(low: f32, high: f32, grid: [f32; 2], scale: f32) -> Option<Self> {
        let borders = grid.map(|border| border.max(low).min(high));
        let (first, last) = (borders[0] - low, high - borders[1]);
        let corners = first + last;
        if !(corners > 0.0 && scale > 1e-4) {
            return None;
        }
        let total = (high - low) * scale;
        // A clip that is smaller than its corners presses them together.
        let fit = (total / corners).min(1.0);
        let corner = fit / scale;
        let middle = borders[1] - borders[0];
        let stretch = if middle > 0.0 {
            (total - corners).max(0.0) / middle / scale
        } else {
            0.0
        };
        Some(Self {
            cells: [
                (corner, low - low * corner),
                (stretch, low + first * corner - borders[0] * stretch),
                (corner, high - high * corner),
            ],
            borders,
        })
    }

    /// Where a point was before the bend.
    fn undo(&self, at: f32) -> f32 {
        let [first, middle, last] = self.cells;
        let back = |(factor, offset): (f32, f32)| (at - offset) / factor;
        if at <= self.borders[0] * first.0 + first.1 {
            back(first)
        } else if at >= self.borders[1] * last.0 + last.1 {
            back(last)
        } else if middle.0 > 0.0 {
            back(middle)
        } else {
            self.borders[0]
        }
    }
}

/// The columns and the rows of a clip with fixed corners.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bends {
    pub(super) columns: Bend,
    pub(super) rows: Bend,
}

impl Bends {
    /// The matrix of one of the nine cells, row by row.
    pub(super) fn cell(&self, cell: usize) -> Affine2 {
        let (column, row) = (self.columns.cells[cell % 3], self.rows.cells[cell / 3]);
        Affine2::from_mat2_translation(
            Mat2::from_diagonal(Vec2::new(column.0, row.0)),
            Vec2::new(column.1, row.1),
        )
    }

    pub(super) fn undo(&self, at: Vec2) -> Vec2 {
        Vec2::new(self.columns.undo(at.x), self.rows.undo(at.y))
    }
}

impl World {
    pub(super) fn new(seed: u64) -> Self {
        Self {
            clips: Vec::new(),
            free: Vec::new(),
            playing: Vec::new(),
            jobs: VecDeque::new(),
            random: seed,
            dirty: true,
        }
    }

    pub(super) fn add_root(&mut self) -> usize {
        self.allocate(Kind::Empty)
    }

    /// A number from 0 up to but not including `below`.
    pub(super) fn random(&mut self, below: u32) -> u32 {
        // The SplitMix64 generator.
        self.random = self.random.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        if below == 0 {
            return 0;
        }
        (((z >> 32) * u64::from(below)) >> 32) as u32
    }

    // Making and removing clips.

    fn allocate(&mut self, kind: Kind) -> usize {
        let index = match self.free.pop() {
            Some(index) => {
                let generation = self.clips[index].generation;
                self.clips[index] = Clip::new(generation, kind);
                index
            }
            None => {
                self.clips.push(Clip::new(1, kind));
                self.clips.len() - 1
            }
        };
        if matches!(self.clips[index].kind, Kind::Sprite { playing: true, .. }) {
            self.list_playing(index);
        }
        index
    }

    /// Free a clip and everything in it. The parent's list is not changed.
    fn release(&mut self, index: usize) {
        for child in std::mem::take(&mut self.clips[index].children) {
            self.release(child);
        }
        let clip = &mut self.clips[index];
        clip.alive = false;
        clip.generation = clip.generation.wrapping_add(1);
        clip.kind = Kind::Empty;
        clip.parent = None;
        self.free.push(index);
    }

    /// Show a new clip's first frame and queue its script.
    fn open(&mut self, shared: &Shared, index: usize) {
        let Kind::Sprite { id, .. } = self.clips[index].kind else {
            return;
        };
        let Some(first) = shared.library.sprite(id).and_then(|s| s.frames.first()) else {
            return;
        };
        self.show_list(shared, index, &first.list);
        if let Some(script) = &first.script {
            self.queue(index, Job::Script(script.clone()));
        }
    }

    /// Put a clip above everything else in `parent`.
    pub(super) fn attach(
        &mut self,
        shared: &Shared,
        parent: usize,
        name: &str,
        kind: Kind,
    ) -> usize {
        let highest = self.clips[parent].children.last();
        let depth = highest.map_or(0, |top| (self.clips[*top].depth + 1).max(0));
        let index = self.allocate(kind);
        let clip = &mut self.clips[index];
        clip.parent = Some(parent);
        clip.depth = depth;
        clip.name = (!name.is_empty()).then(|| name.into());
        self.clips[parent].children.push(index);
        self.resized(Some(parent));
        self.open(shared, index);
        index
    }

    pub(super) fn detach(&mut self, index: usize) {
        if let Some(parent) = self.clips[index].parent {
            self.clips[parent].children.retain(|child| *child != index);
            self.resized(Some(parent));
        }
        self.release(index);
    }

    fn place(&mut self, shared: &Shared, parent: usize, placement: &Placement) -> usize {
        let kind = kind_of(shared, placement.character, placement.filters.as_deref());
        let index = self.allocate(kind);
        let clip = &mut self.clips[index];
        clip.parent = Some(parent);
        clip.depth = timeline_depth(placement.depth);
        clip.name = placement.name.clone();
        clip.origin = Some((placement.placed_at, placement.character));
        clip.matrix = placement.matrix;
        clip.colour = placement.colour;
        clip.blend = placement.blend;
        clip.filters = placement.filters.clone();
        clip.mask_to = placement.mask_to.map(timeline_depth);
        clip.slices = placement.slices.clone();
        self.open(shared, index);
        if let Some(start) = &placement.start {
            self.queue(index, Job::Start(start.clone()));
        }
        index
    }

    /// Whether the clip is the one that the placement put there.
    fn is_same(&self, index: usize, placement: &Placement) -> bool {
        let clip = &self.clips[index];
        clip.depth == timeline_depth(placement.depth)
            && clip.origin == Some((placement.placed_at, placement.character))
    }

    /// Make the timeline's clips in `index` match a display list.
    fn show_list(&mut self, shared: &Shared, index: usize, list: &[Placement]) {
        let old = std::mem::take(&mut self.clips[index].children);
        let placed = old
            .iter()
            .take_while(|child| self.clips[**child].depth < 0)
            .count();
        let unchanged = placed == list.len()
            && old
                .iter()
                .zip(list)
                .all(|(child, placement)| self.is_same(*child, placement));
        if unchanged {
            for (child, placement) in old.iter().zip(list) {
                self.follow(*child, placement);
            }
            self.clips[index].children = old;
            return;
        }
        let mut next = Vec::with_capacity(list.len() + old.len() - placed);
        let mut at = 0;
        for placement in list {
            while at < placed && self.clips[old[at]].depth < timeline_depth(placement.depth) {
                self.release(old[at]);
                at += 1;
            }
            if at < placed && self.is_same(old[at], placement) {
                self.follow(old[at], placement);
                next.push(old[at]);
                at += 1;
            } else {
                // A clip that is in the way goes away in the next round.
                next.push(self.place(shared, index, placement));
            }
        }
        for child in &old[at..placed] {
            self.release(*child);
        }
        next.extend_from_slice(&old[placed..]);
        self.clips[index].children = next;
        self.resized(Some(index));
    }

    /// Move a clip to where its parent's timeline has it.
    fn follow(&mut self, index: usize, placement: &Placement) {
        let clip = &mut self.clips[index];
        if clip.scripted {
            return;
        }
        let same_filters = match (&clip.filters, &placement.filters) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        let moved = clip.matrix != placement.matrix;
        if !moved
            && same_filters
            && clip.colour == placement.colour
            && clip.blend == placement.blend
        {
            return;
        }
        clip.colour = placement.colour;
        clip.blend = placement.blend;
        if !same_filters {
            clip.filters.clone_from(&placement.filters);
        }
        self.dirty = true;
        if moved {
            clip.matrix = placement.matrix;
            clip.slices.clone_from(&placement.slices);
            clip.turn = None;
            let parent = clip.parent;
            self.resized(parent);
        }
    }

    /// Forget the boxes of a clip and of everything around it.
    fn resized(&mut self, from: Option<usize>) {
        self.dirty = true;
        let mut at = from;
        while let Some(index) = at {
            let clip = &mut self.clips[index];
            if clip.bounds.take().is_none() {
                return;
            }
            at = clip.parent;
        }
    }

    // Timelines.

    fn list_playing(&mut self, index: usize) {
        let clip = &mut self.clips[index];
        if !clip.listed {
            clip.listed = true;
            self.playing.push((index, clip.generation));
        }
    }

    pub(super) fn set_playing(&mut self, index: usize, play: bool) {
        if let Kind::Sprite {
            playing, frames, ..
        } = &mut self.clips[index].kind
        {
            *playing = play && *frames > 1;
            if *playing {
                self.list_playing(index);
            }
        }
    }

    fn queue(&mut self, index: usize, job: Job) {
        let generation = self.clips[index].generation;
        self.jobs.push_back((index, generation, job));
    }

    /// Show a frame, counted from 0. A number past the end shows the last
    /// frame.
    fn show_frame(&mut self, shared: &Shared, index: usize, to: u16) {
        let Kind::Sprite { id, frame, .. } = &mut self.clips[index].kind else {
            return;
        };
        let Some(sprite) = shared.library.sprite(*id) else {
            return;
        };
        let to = to.min(sprite.frames.len().saturating_sub(1) as u16);
        if *frame == to {
            return;
        }
        let Some(old) = sprite.frames.get(usize::from(*frame)) else {
            return;
        };
        let new = &sprite.frames[usize::from(to)];
        *frame = to;
        if !Arc::ptr_eq(&old.list, &new.list) {
            self.show_list(shared, index, &new.list);
        }
        if let Some(script) = &new.script {
            self.queue(index, Job::Script(script.clone()));
        }
    }

    pub(super) fn go(&mut self, shared: &Shared, index: usize, to: u16, play: bool) {
        self.show_frame(shared, index, to);
        self.set_playing(index, play);
    }

    pub(super) fn go_label(&mut self, shared: &Shared, index: usize, label: &str, play: bool) {
        let Kind::Sprite { id, .. } = self.clips[index].kind else {
            return;
        };
        let Some(sprite) = shared.library.sprite(id) else {
            return;
        };
        let found = sprite.labels.get(label);
        match found.or_else(|| sprite.labels.get(&label.to_ascii_lowercase())) {
            Some(frame) => self.go(shared, index, *frame, play),
            None => {
                let name = self.clips[index].name.as_deref().unwrap_or("a clip");
                log_once(&format!("{name} has no frame named {label}"));
            }
        }
    }

    /// The clip's frame, counted from 0.
    pub(super) fn frame(&self, index: usize) -> u16 {
        match self.clips[index].kind {
            Kind::Sprite { frame, .. } => frame,
            _ => 0,
        }
    }

    pub(super) fn tick(&mut self, shared: &Shared) {
        // Clips that appear during this step are added to a new list, so they
        // keep their first frame until the next step.
        let mut playing = std::mem::take(&mut self.playing);
        playing.retain(|(index, generation)| {
            let clip = &mut self.clips[*index];
            if !clip.alive || clip.generation != *generation {
                return false;
            }
            let Kind::Sprite {
                frame,
                frames,
                playing: true,
                ..
            } = clip.kind
            else {
                clip.listed = false;
                return false;
            };
            let next = if frame + 1 < frames { frame + 1 } else { 0 };
            self.show_frame(shared, *index, next);
            true
        });
        playing.append(&mut self.playing);
        self.playing = playing;
    }

    /// Run every script that waits.
    pub(super) fn settle(&mut self, shared: &Shared) {
        let mut count = 0;
        while let Some((index, generation, job)) = self.jobs.pop_front() {
            count += 1;
            if count > MAX_SCRIPTS {
                log_once("the movies' scripts did not come to an end");
                self.jobs.clear();
                return;
            }
            if !self.clips[index].alive || self.clips[index].generation != generation {
                continue;
            }
            match job {
                Job::Script(ops) => self.run(shared, index, &ops),
                Job::Start(label) => self.go_label(shared, index, &label, false),
            }
        }
    }

    // Looking at clips.

    /// The lowest child with this name.
    pub(super) fn child(&self, index: usize, name: &str) -> Option<usize> {
        let clip = &self.clips[index];
        let named = |child: &&usize| self.clips[**child].name.as_deref() == Some(name);
        match clip.children.iter().find(named) {
            Some(child) => Some(*child),
            None if name == "_parent" => clip.parent,
            None => None,
        }
    }

    /// The child that the timeline placed at this depth.
    pub(super) fn placed_at_depth(&self, index: usize, depth: u16) -> Option<usize> {
        let depth = timeline_depth(depth);
        let mut children = self.clips[index].children.iter().copied();
        children.find(|child| {
            let clip = &self.clips[*child];
            clip.depth == depth && clip.origin.is_some()
        })
    }

    pub(super) fn to_root(&self, index: usize) -> Affine2 {
        let mut matrix = self.clips[index].matrix;
        let mut at = self.clips[index].parent;
        while let Some(parent) = at {
            matrix = self.clips[parent].matrix * matrix;
            at = self.clips[parent].parent;
        }
        matrix
    }

    /// The box around what the clip itself draws.
    fn leaf_box(&self, shared: &Shared, index: usize) -> Option<Rect> {
        let area = match &self.clips[index].kind {
            Kind::Empty | Kind::Sprite { .. } => return None,
            Kind::Shape(shape) => shared.library.mesh(*shape).bounds,
            Kind::Pixels { size, .. } => Rect {
                min: Vec2::ZERO,
                max: *size,
            },
            Kind::Field(field) => {
                let look = &field.content.look;
                let fixed = Rect {
                    min: Vec2::ZERO,
                    max: Vec2::new(look.width, look.height),
                };
                let area = match &shared.fonts {
                    Some(fonts) if look.auto_size != AutoSize::None => {
                        field.layout(shared, fonts).field_box()
                    }
                    _ => fixed,
                };
                Rect {
                    min: field.corner + area.min,
                    max: field.corner + area.max,
                }
            }
        };
        (area.size().max_element() > 0.0).then_some(area)
    }

    pub(super) fn own_bounds(&self, shared: &Shared, index: usize) -> Option<Rect> {
        *self.clips[index]
            .bounds
            .get_or_init(|| self.bounds_under(shared, index, Affine2::IDENTITY))
    }

    /// The box around a clip's contents after `matrix` moves them.
    pub(super) fn bounds_under(
        &self,
        shared: &Shared,
        index: usize,
        matrix: Affine2,
    ) -> Option<Rect> {
        if let Some(area) = self.leaf_box(shared, index) {
            return Some(moved(matrix, area));
        }
        let mut all: Option<Rect> = None;
        for child in &self.clips[index].children {
            // This also fills the child's own box, which `resized` needs.
            let Some(own) = self.own_bounds(shared, *child) else {
                continue;
            };
            let at = matrix * self.clips[*child].matrix;
            let area = if is_straight(at.matrix2) || self.clips[*child].children.is_empty() {
                Some(moved(at, own))
            } else {
                self.bounds_under(shared, *child, at)
            };
            if let Some(area) = area {
                all = Some(all.map_or(area, |all| Rect {
                    min: all.min.min(area.min),
                    max: all.max.max(area.max),
                }));
            }
        }
        all
    }

    /// How a clip bends the shapes in it, when its corners keep their size.
    pub(super) fn bends(&self, shared: &Shared, index: usize) -> Option<Bends> {
        let clip = &self.clips[index];
        let Kind::Sprite { id, .. } = clip.kind else {
            return None;
        };
        let grid = shared.library.sprite(id)?.grid?;
        let axes = clip.matrix.matrix2;
        if !is_straight(axes) {
            return None;
        }
        let scale = Vec2::new(axes.x_axis.x, axes.y_axis.y).abs();
        if (scale - Vec2::ONE).abs().max_element() < 1e-4 {
            return None;
        }
        let area = clip
            .children
            .iter()
            .filter(|child| self.clips[**child].slices.is_some())
            .filter_map(|child| {
                let own = self.own_bounds(shared, *child)?;
                Some(moved(self.clips[*child].matrix, own))
            })
            .reduce(|a, b| a.union(b))?;
        // An axis without corners stretches as a whole.
        let plain = Bend {
            cells: [(1.0, 0.0); 3],
            borders: [area.min.x, area.min.x],
        };
        let columns = Bend::new(area.min.x, area.max.x, [grid.min.x, grid.max.x], scale.x);
        let rows = Bend::new(area.min.y, area.max.y, [grid.min.y, grid.max.y], scale.y);
        Some(Bends {
            columns: columns.unwrap_or(plain),
            rows: rows.unwrap_or(plain),
        })
    }

    // Properties that code reads and sets.

    pub(super) fn turn(&self, index: usize) -> Turn {
        let clip = &self.clips[index];
        clip.turn.unwrap_or_else(|| Turn::of(clip.matrix.matrix2))
    }

    fn set_matrix(&mut self, index: usize, matrix: Affine2) {
        let clip = &mut self.clips[index];
        clip.scripted = true;
        if clip.matrix != matrix && matrix.is_finite() {
            clip.matrix = matrix;
            let parent = clip.parent;
            self.resized(parent);
        }
    }

    fn set_turn(&mut self, index: usize, turn: Turn) {
        let mut matrix = self.clips[index].matrix;
        matrix.matrix2 = turn.matrix();
        if matrix.is_finite() {
            self.clips[index].turn = Some(turn);
        }
        self.set_matrix(index, matrix);
    }

    pub(super) fn set_scale(&mut self, index: usize, scale: Vec2) {
        let turn = self.turn(index);
        self.set_turn(index, Turn { scale, ..turn });
    }

    pub(super) fn set_rotation(&mut self, index: usize, rotation: f32) {
        let turn = self.turn(index);
        self.set_turn(index, Turn { rotation, ..turn });
    }

    /// The corner that a text field is placed by.
    fn corner(&self, index: usize) -> Vec2 {
        match &self.clips[index].kind {
            Kind::Field(field) => field.corner,
            _ => Vec2::ZERO,
        }
    }

    pub(super) fn position(&self, index: usize) -> Vec2 {
        self.clips[index].matrix.translation + self.corner(index)
    }

    pub(super) fn set_position(&mut self, index: usize, position: Vec2) {
        let mut matrix = self.clips[index].matrix;
        matrix.translation = position - self.corner(index);
        self.set_matrix(index, matrix);
    }

    pub(super) fn size(&self, shared: &Shared, index: usize) -> Vec2 {
        // A missing box is the one of an empty clip.
        self.own_bounds(shared, index)
            .and_then(|_| self.bounds_under(shared, index, self.clips[index].matrix))
            .map_or(Vec2::ZERO, |area| area.size())
    }

    pub(super) fn set_width(&mut self, shared: &Shared, index: usize, width: f32) {
        self.set_side(shared, index, width, 0);
    }

    pub(super) fn set_height(&mut self, shared: &Shared, index: usize, height: f32) {
        self.set_side(shared, index, height, 1);
    }

    /// Set the width (0) or the height (1) as Flash does. Without a rotation
    /// only the scale along that side changes. On a turned clip both change,
    /// and the result only comes close to the wanted size.
    fn set_side(&mut self, shared: &Shared, index: usize, value: f32, side: usize) {
        if !value.is_finite() {
            return;
        }
        let turn = self.turn(index);
        if let Kind::Field(field) = &mut self.clips[index].kind {
            let look = &mut field.content.look;
            let own = if side == 0 {
                &mut look.width
            } else {
                &mut look.height
            };
            let length = value.max(0.0) / turn.scale[side].abs().max(1e-4);
            if *own != length {
                *own = length;
                field.forget();
                self.resized(Some(index));
            }
            self.clips[index].scripted = true;
            return;
        }
        let Some(own) = self.own_bounds(shared, index) else {
            return;
        };
        let length = own.size()[side];
        let other = own.size()[1 - side];
        let (sin, cos) = turn.rotation.sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        let mut scale = turn.scale;
        if sin < 1e-6 {
            scale[side] = if length > 0.0 { value / length } else { 0.0 };
        } else {
            let ratio = other / length;
            let (along, across) = (value / length, value / other);
            let share = ratio * cos + sin;
            scale[side] = ratio * (cos * along + sin * across) / ((cos + ratio * sin) * share);
            scale[1 - side] = (sin * turn.scale[side] + ratio * cos * turn.scale[1 - side]) / share;
            for part in [&mut scale.x, &mut scale.y] {
                if !part.is_finite() {
                    *part = 0.0;
                }
            }
        }
        self.set_turn(index, Turn { scale, ..turn });
    }

    pub(super) fn set_alpha(&mut self, index: usize, alpha: f32) {
        let clip = &mut self.clips[index];
        clip.scripted = true;
        if clip.colour.mul[3] != alpha && alpha.is_finite() {
            clip.colour.mul[3] = alpha;
            self.dirty = true;
        }
    }

    pub(super) fn set_visible(&mut self, index: usize, visible: bool) {
        let clip = &mut self.clips[index];
        if clip.visible != visible {
            clip.visible = visible;
            self.dirty = true;
        }
    }

    // Text fields.

    pub(super) fn field_in(&self, index: usize) -> Option<usize> {
        let clip = &self.clips[index];
        if matches!(clip.kind, Kind::Field(_)) {
            return Some(index);
        }
        clip.children.iter().find_map(|child| self.field_in(*child))
    }

    pub(super) fn set_field(&mut self, index: usize, content: TextContent) {
        if let Kind::Field(field) = &mut self.clips[index].kind
            && field.content != content
        {
            field.content = content;
            field.forget();
            field.scroll = 0;
            self.resized(Some(index));
        }
    }

    pub(super) fn movie_look(&self, shared: &Shared, index: usize) -> Option<TextLook> {
        let clip = &self.clips[index];
        let Kind::Field(field) = &clip.kind else {
            return None;
        };
        let def = shared.library.field(field.def)?;
        Some(look_of(def, clip.filters.as_deref()))
    }

    pub(super) fn layout<'a>(&'a self, shared: &Shared, index: usize) -> Option<&'a TextLayout> {
        let Kind::Field(field) = &self.clips[index].kind else {
            return None;
        };
        Some(field.layout(shared, shared.fonts.as_deref()?))
    }

    pub(super) fn set_scroll(&mut self, index: usize, line: usize) {
        if let Kind::Field(field) = &mut self.clips[index].kind
            && field.scroll != line
        {
            field.scroll = line;
            field.drawn = None;
            self.dirty = true;
        }
    }

    /// Lay every text out again.
    pub(super) fn forget_texts(&mut self) {
        for index in 0..self.clips.len() {
            if let Kind::Field(field) = &mut self.clips[index].kind {
                field.forget();
                self.resized(Some(index));
            }
        }
    }
}
