//! SWTOR's interface movies, read into parts that [`super::stage`] can play.
//!
//! [`Library::load`] reads the movies it is asked for and every movie they
//! import from. The result never changes: sprites with one display list and
//! one script per frame, shapes as triangles, pictures and text fields. The
//! clips on the screen share it.
//!
//! A movie's classes are not read. The galaxy map's own behaviour is written
//! again in Rust in the other files of this folder. Only the small scripts on
//! the frames of the timelines are kept.
//!
//! Anything that the reader leaves out is written to the log once.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use bevy::math::{Affine2, Rect, Vec2};

use super::types::{Blend, ColourChange, Filter, Pixels, ShapeId};

mod mesh;
mod read;
pub(super) mod script;
#[cfg(test)]
pub(super) mod testing;

use read::{RawMovie, RawPlacement, RawSprite};
use script::Op;

/// Movies of which every exported clip is read, and not only the ones that
/// another movie imports. The map's code makes clips from them by name.
const WHOLE_MOVIES: [&str; 1] = ["bwaui_galaxymap_shared"];
/// Clips that the map's code makes by name from a movie that nothing imports.
/// This one is the small tooltip.
const EXTRA_CLIPS: [(&str, &str); 1] = [("bwaui_tooltip", "tooltipObject")];
/// The one font that the map's words have.
const FONT: &str = "SWTOREuro";
/// Exported clips with this start hold only code.
const CODE_EXPORTS: &str = "__Packages.";

/// Write a message to the log the first time it comes up.
pub(super) fn log_once(message: &str) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let Ok(mut seen) = SEEN.lock() else { return };
    if seen.get_or_insert_default().insert(message.to_string()) {
        bevy::log::warn!("interface movies: {message}");
    }
}

/// A key for [`Pixels`] that no other pixels of this folder's movies have. The
/// keys start high, so they also differ from keys counted up from 1.
pub(crate) fn pixels_key() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1 << 48);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A picture of the loaded movies, for [`Library::picture`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PictureId(pub(crate) u32);

/// A character of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CharId(pub(crate) u32);

/// A clip that code can put on the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Symbol(pub(super) CharId);

/// A clip to read for [`Library::load_clips`]: the movie and the exported name.
/// An empty name is the movie's main timeline.
pub(crate) type ClipName<'a> = (&'a str, &'a str);

/// Something a display list can place.
#[derive(Debug)]
pub(crate) enum Character {
    Sprite(Sprite),
    Shape(ShapeId),
    Field(FieldDef),
    /// A part that is missing.
    Empty,
}

/// A clip with a timeline.
#[derive(Debug, Default)]
pub(crate) struct Sprite {
    pub(crate) frames: Vec<Frame>,
    /// The first frame of each label, counted from 0. The labels are in lower
    /// case, because Flash does not tell the cases apart.
    pub(crate) labels: HashMap<String, u16>,
    /// The middle cell of a clip whose corners keep their size.
    pub(crate) grid: Option<Rect>,
}

#[derive(Debug, Clone)]
pub(crate) struct Frame {
    /// What the frame shows, by rising depth. Frames in a row that show the
    /// same share one list.
    pub(crate) list: Arc<[Placement]>,
    pub(crate) script: Option<Arc<[Op]>>,
}

/// One entry of a display list.
#[derive(Debug, Clone)]
pub(crate) struct Placement {
    pub(crate) depth: u16,
    /// The frame that put the character there. A clip that stays on the list
    /// keeps its state when the timeline moves.
    pub(crate) placed_at: u16,
    pub(crate) character: CharId,
    pub(crate) matrix: Affine2,
    pub(crate) colour: ColourChange,
    pub(crate) blend: Blend,
    pub(crate) filters: Option<Arc<[Filter]>>,
    /// Set for a mask. It cuts everything above it up to this depth.
    pub(crate) mask_to: Option<u16>,
    pub(crate) name: Option<Arc<str>>,
    /// The frame that the clip shows from the start, by its label. Icon clips
    /// have it as a property.
    pub(crate) start: Option<Arc<str>>,
    /// The shape cut along the grid of the sprite that holds it.
    pub(crate) slices: Option<Arc<Slices>>,
}

/// A shape cut into the nine cells of its parent's grid, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Slices(pub(crate) [Option<ShapeId>; 9]);

/// A shape as triangles.
#[derive(Debug, Clone, Default)]
pub(crate) struct ShapeMesh {
    /// The box Flash measures the shape by, in the shape's pixels.
    pub(crate) bounds: Rect,
    pub(crate) draws: Vec<MeshDraw>,
    /// Whether nothing in the shape can lie over something else in it.
    pub(crate) plain: bool,
    /// Whether every colour in it is fully clear. Such a shape only takes the
    /// mouse.
    pub(crate) clear: bool,
    /// The scale below which the shape's thinnest line would be thinner than a
    /// pixel on the screen. It is 0 for a shape without lines.
    pub(crate) thin_from: f32,
    /// The shape for smaller scales, with lines that are still one pixel wide.
    /// Each halving of the scale has [`THIN_STEPS`] of them.
    pub(crate) thin: Vec<ShapeId>,
    /// The shape's edges, for the mouse test.
    pub(crate) outline: Option<Arc<swf::Shape>>,
}

/// The steps of [`ShapeMesh::thin`] in each halving of the scale.
pub(super) const THIN_STEPS: f32 = 4.0;

impl ShapeMesh {
    /// The shape to draw at this scale.
    fn at_scale(&self, own: ShapeId, scale: f32) -> ShapeId {
        if self.thin.is_empty() || scale >= self.thin_from || scale <= 0.0 {
            return own;
        }
        let step = ((self.thin_from / scale).log2() * THIN_STEPS).round() as usize;
        match step {
            0 => own,
            step => self.thin[(step - 1).min(self.thin.len() - 1)],
        }
    }
}

/// Triangles with one paint.
#[derive(Debug, Clone)]
pub(crate) struct MeshDraw {
    pub(crate) paint: Paint,
    pub(crate) vertices: Vec<MeshVertex>,
    pub(crate) indices: Vec<u32>,
}

/// A corner, in the shape's pixels, with a straight sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeshVertex {
    pub(crate) at: [f32; 2],
    pub(crate) colour: [f32; 4],
}

/// What fills triangles.
#[derive(Debug, Clone)]
pub(crate) enum Paint {
    /// The colour of the corners.
    Flat,
    Picture {
        picture: PictureId,
        /// From the shape's pixels to 0 to 1 across the picture.
        to_uv: Affine2,
        smooth: bool,
        repeat: bool,
    },
    Gradient {
        radial: bool,
        /// From the shape's pixels to the gradient. The place in the ramp is
        /// the x of the result, or its length for a radial gradient.
        to_unit: Affine2,
        /// One row of 256 colours.
        ramp: Arc<Pixels>,
    },
}

/// A text field as its movie defines it.
#[derive(Debug, Clone)]
pub(crate) struct FieldDef {
    /// The field's box in its own pixels. Its corner is usually at (-2, -2).
    pub(crate) bounds: Rect,
    pub(crate) bold: bool,
    pub(crate) size: f32,
    pub(crate) colour: [u8; 4],
    pub(crate) align: swf::TextAlign,
    /// Left and right.
    pub(crate) margins: [f32; 2],
    pub(crate) indent: f32,
    pub(crate) leading: f32,
    /// Extra space after every letter. Movies give it only in the field's
    /// markup, and it stays when code writes other words.
    pub(crate) letter_spacing: f32,
    pub(crate) html: bool,
    pub(crate) multiline: bool,
    pub(crate) wrap: bool,
    pub(crate) auto_size: bool,
    pub(crate) text: String,
}

/// Every part of the movies that the map needs.
#[derive(Debug)]
pub(crate) struct Library {
    characters: Vec<Character>,
    /// By the movie's name in lower case and the exported name.
    exports: HashMap<(String, String), CharId>,
    roots: HashMap<String, CharId>,
    meshes: Vec<ShapeMesh>,
    pictures: Vec<Arc<Pixels>>,
    left_out: Vec<String>,
    /// What an unknown shape or picture gives.
    no_mesh: ShapeMesh,
    no_picture: Arc<Pixels>,
}

impl Library {
    /// A library with nothing in it.
    fn empty() -> Self {
        Self {
            characters: Vec::new(),
            exports: HashMap::new(),
            roots: HashMap::new(),
            meshes: Vec::new(),
            pictures: Vec::new(),
            left_out: Vec::new(),
            no_mesh: ShapeMesh::default(),
            no_picture: Arc::new(Pixels {
                key: pixels_key(),
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            }),
        }
    }

    /// Read the movies `roots` and every movie they import from. `read` returns
    /// a movie's plain SWF bytes by its name. This decodes pictures and cuts
    /// shapes into triangles, so call it on a background task.
    pub(crate) fn load(read: &dyn Fn(&str) -> Option<Arc<Vec<u8>>>, roots: &[&str]) -> Library {
        let mut builder = Builder::new(read);
        for movie in roots {
            builder.whole_movie(&stem(movie), true);
        }
        for movie in WHOLE_MOVIES {
            // Nothing is missing when no loaded movie uses it.
            if builder.movies.contains_key(movie) {
                builder.whole_movie(movie, false);
            }
        }
        for (movie, name) in EXTRA_CLIPS {
            if (builder.movies.contains_key(movie) || read(movie).is_some())
                && let Some(id) = builder.export(movie, name)
            {
                let key = (movie.to_string(), name.to_string());
                builder.library.exports.insert(key, id);
            }
        }
        builder.library
    }

    /// Read only these clips and everything in them. The rest of their movies
    /// is left out. Call it on a background task, as [`Library::load`].
    pub(crate) fn load_clips(
        read: &dyn Fn(&str) -> Option<Arc<Vec<u8>>>,
        clips: &[ClipName],
    ) -> Library {
        let mut builder = Builder::new(read);
        for (movie, name) in clips {
            let movie = stem(movie);
            if name.is_empty() {
                builder.main_timeline(&movie);
            } else if let Some(id) = builder.export(&movie, name) {
                builder
                    .library
                    .exports
                    .insert((movie, (*name).to_string()), id);
            }
        }
        builder.library
    }

    /// The clip inside another one that `path` leads to, as the first frames
    /// place it. The steps of the path are separated by dots. Each one is a
    /// clip's name, or `#` and the depth of a clip without a name.
    pub(crate) fn nested(&self, symbol: &Symbol, path: &str) -> Option<Symbol> {
        let mut at = symbol.0;
        for step in path.split('.').filter(|step| !step.is_empty()) {
            let depth = step.strip_prefix('#').and_then(|n| n.parse::<u16>().ok());
            let list = &self.sprite(at)?.frames.first()?.list;
            at = list
                .iter()
                .find(|placed| match depth {
                    Some(depth) => placed.depth == depth,
                    None => placed.name.as_deref() == Some(step),
                })?
                .character;
        }
        Some(Symbol(at))
    }

    /// Whether the clip's own timeline has a frame with this label.
    pub(crate) fn has_label(&self, symbol: &Symbol, label: &str) -> bool {
        self.sprite(symbol.0)
            .is_some_and(|sprite| sprite.labels.contains_key(&label.to_ascii_lowercase()))
    }

    /// An exported clip of a movie, by its name.
    pub(crate) fn symbol(&self, movie: &str, export: &str) -> Option<Symbol> {
        let key = (stem(movie), export.to_string());
        self.exports.get(&key).copied().map(Symbol)
    }

    /// The main timeline of one of the movies that [`Library::load`] was asked
    /// for.
    pub(crate) fn root(&self, movie: &str) -> Option<Symbol> {
        self.roots.get(&stem(movie)).copied().map(Symbol)
    }

    pub(crate) fn mesh(&self, shape: ShapeId) -> &ShapeMesh {
        self.meshes.get(shape.0 as usize).unwrap_or(&self.no_mesh)
    }

    pub(crate) fn picture(&self, id: PictureId) -> &Arc<Pixels> {
        self.pictures.get(id.0 as usize).unwrap_or(&self.no_picture)
    }

    /// The text field with this number.
    pub(crate) fn field(&self, id: CharId) -> Option<&FieldDef> {
        match self.character(id) {
            Character::Field(field) => Some(field),
            _ => None,
        }
    }

    /// The names of a movie's exported clips.
    #[cfg(test)]
    pub(super) fn names(&self, movie: &str) -> Vec<&str> {
        let all = self.exports.keys().filter(|key| key.0 == movie);
        all.map(|key| key.1.as_str()).collect()
    }

    /// Everything in the clips of this library that is not drawn or played as
    /// the movie asks.
    #[cfg(test)]
    pub(crate) fn left_out(&self) -> &[String] {
        &self.left_out
    }

    pub(super) fn character(&self, id: CharId) -> &Character {
        self.characters
            .get(id.0 as usize)
            .unwrap_or(&Character::Empty)
    }

    pub(super) fn sprite(&self, id: CharId) -> Option<&Sprite> {
        match self.character(id) {
            Character::Sprite(sprite) => Some(sprite),
            _ => None,
        }
    }

    /// The same shape with lines that are at least a pixel wide at this scale.
    pub(super) fn shape_at_scale(&self, shape: ShapeId, scale: f32) -> ShapeId {
        self.mesh(shape).at_scale(shape, scale)
    }
}

/// A movie's name as this file uses it, without its folder and its ending.
fn stem(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    let file = name.rsplit(['/', '\\']).next().unwrap_or_default();
    file.trim_end_matches(".swf")
        .trim_end_matches(".gfx")
        .to_string()
}

struct Builder<'a> {
    source: &'a dyn Fn(&str) -> Option<Arc<Vec<u8>>>,
    movies: HashMap<String, Option<Arc<RawMovie>>>,
    made: HashMap<(String, u16), CharId>,
    pictures: HashMap<(String, u16), PictureId>,
    /// Shapes that are already cut, by the shape and the cell borders in it.
    slices: HashMap<(ShapeId, [u32; 4], [bool; 2]), Arc<Slices>>,
    /// The clips that are being linked at the moment, each inside the one
    /// before it.
    open: Vec<CharId>,
    library: Library,
}

impl<'a> Builder<'a> {
    fn new(source: &'a dyn Fn(&str) -> Option<Arc<Vec<u8>>>) -> Self {
        Self {
            source,
            movies: HashMap::new(),
            made: HashMap::new(),
            pictures: HashMap::new(),
            slices: HashMap::new(),
            open: Vec::new(),
            library: Library::empty(),
        }
    }
}

impl Builder<'_> {
    /// Read a movie's main timeline.
    fn main_timeline(&mut self, movie: &str) {
        if let Some(raw) = self.movie(movie) {
            let sprite = self.sprite(movie, &raw.root);
            let id = self.push(Character::Sprite(sprite));
            self.library.roots.insert(movie.to_string(), id);
        }
    }

    fn note(&mut self, message: String) {
        log_once(&message);
        if !self.library.left_out.contains(&message) {
            self.library.left_out.push(message);
        }
    }

    fn movie(&mut self, name: &str) -> Option<Arc<RawMovie>> {
        if let Some(found) = self.movies.get(name) {
            return found.clone();
        }
        let parsed = match (self.source)(name) {
            None => {
                self.note(format!("the movie {name} is missing"));
                None
            }
            Some(bytes) => match read::read_movie(name, &bytes) {
                Ok(movie) => Some(Arc::new(movie)),
                Err(error) => {
                    self.note(format!("the movie {name} did not read: {error}"));
                    None
                }
            },
        };
        self.movies.insert(name.to_string(), parsed.clone());
        parsed
    }

    /// Read every clip that a movie exports, and its main timeline.
    fn whole_movie(&mut self, movie: &str, root: bool) {
        let Some(raw) = self.movie(movie) else {
            return;
        };
        let mut names: Vec<&String> = raw.exports.keys().collect();
        names.sort();
        for name in names {
            if name.starts_with(CODE_EXPORTS) {
                continue;
            }
            if let Some(id) = self.export(movie, name) {
                let key = (movie.to_string(), name.clone());
                self.library.exports.insert(key, id);
            }
        }
        if root {
            self.main_timeline(movie);
        }
    }

    fn export(&mut self, movie: &str, name: &str) -> Option<CharId> {
        let raw = self.movie(movie)?;
        let Some(id) = raw.exports.get(name) else {
            self.note(format!("the movie {movie} has no clip named {name}"));
            return None;
        };
        Some(self.character(movie, *id))
    }

    fn push(&mut self, character: Character) -> CharId {
        self.library.characters.push(character);
        CharId(self.library.characters.len() as u32 - 1)
    }

    fn push_mesh(&mut self, mesh: ShapeMesh) -> ShapeId {
        self.library.meshes.push(mesh);
        ShapeId(self.library.meshes.len() as u32 - 1)
    }

    /// Link one character and everything it places.
    fn character(&mut self, movie: &str, id: u16) -> CharId {
        let key = (movie.to_string(), id);
        if let Some(found) = self.made.get(&key).copied() {
            if self.open.contains(&found) {
                self.note(format!("{movie} places clip {id} inside itself"));
                return self.push(Character::Empty);
            }
            return found;
        }
        let made = self.push(Character::Empty);
        self.made.insert(key.clone(), made);
        let Some(raw) = self.movie(movie) else {
            return made;
        };
        if let Some((from, name)) = raw.imports.get(&id) {
            if let Some(found) = self.export(from, name) {
                self.made.insert(key, found);
                let key = (from.clone(), name.clone());
                self.library.exports.insert(key, found);
                return found;
            }
            return made;
        }
        let character = if let Some(sprite) = raw.sprites.get(&id) {
            self.open.push(made);
            let sprite = self.sprite(movie, sprite);
            self.open.pop();
            Character::Sprite(sprite)
        } else if let Some(shape) = raw.shapes.get(&id) {
            Character::Shape(self.shape(movie, &raw, shape))
        } else if let Some(field) = raw.fields.get(&id) {
            let mut def = field.def.clone();
            match field.font.and_then(|font| raw.fonts.get(&font)) {
                Some(font) => {
                    def.bold = font.bold;
                    if font.name != FONT {
                        self.note(format!("{movie} field {id} has the font {}", font.name));
                    }
                }
                None => self.note(format!("{movie} field {id} has an unknown font")),
            }
            Character::Field(def)
        } else {
            self.note(format!("{movie} places {id}, which is no drawing"));
            Character::Empty
        };
        self.library.characters[made.0 as usize] = character;
        made
    }

    fn sprite(&mut self, movie: &str, raw: &RawSprite) -> Sprite {
        for note in &raw.notes {
            self.note(note.clone());
        }
        let mut frames: Vec<Frame> = Vec::with_capacity(raw.frames.len().max(1));
        for (at, frame) in raw.frames.iter().enumerate() {
            let same = at
                .checked_sub(1)
                .filter(|last| Arc::ptr_eq(&raw.frames[*last].list, &frame.list));
            let list = match same {
                Some(last) => frames[last].list.clone(),
                None => frame
                    .list
                    .iter()
                    .map(|p| self.placement(movie, raw.grid, p))
                    .collect(),
            };
            frames.push(Frame {
                list,
                script: (!frame.script.is_empty()).then(|| frame.script.clone().into()),
            });
        }
        if frames.is_empty() {
            frames.push(Frame {
                list: Arc::new([]),
                script: None,
            });
        }
        Sprite {
            frames,
            labels: raw.labels.clone(),
            grid: raw.grid,
        }
    }

    fn placement(&mut self, movie: &str, grid: Option<Rect>, raw: &RawPlacement) -> Placement {
        let character = self.character(movie, raw.character);
        let shape = match self.library.character(character) {
            Character::Shape(shape) => Some(*shape),
            _ => None,
        };
        Placement {
            depth: raw.depth,
            placed_at: raw.placed_at,
            character,
            matrix: raw.matrix,
            colour: raw.colour,
            blend: raw.blend,
            filters: raw.filters.clone(),
            mask_to: raw.mask_to,
            name: raw.name.clone(),
            start: raw.start.clone(),
            slices: grid
                .zip(shape)
                .and_then(|(grid, shape)| self.slices(shape, grid, raw.matrix)),
        }
    }

    /// Cut a shape along the grid of the sprite that places it.
    fn slices(&mut self, shape: ShapeId, grid: Rect, matrix: Affine2) -> Option<Arc<Slices>> {
        let scale = Vec2::new(matrix.matrix2.x_axis.x, matrix.matrix2.y_axis.y);
        let skew = Vec2::new(matrix.matrix2.x_axis.y, matrix.matrix2.y_axis.x);
        if skew.abs().max_element() > 1e-4 || scale.abs().min_element() < 1e-6 {
            return None;
        }
        // The cells' borders in the shape's own pixels. A mirrored shape meets
        // them in the other order.
        let low = (grid.min - matrix.translation) / scale;
        let high = (grid.max - matrix.translation) / scale;
        let mirrored = [scale.x < 0.0, scale.y < 0.0];
        let key = (
            shape,
            [
                low.x.to_bits(),
                low.y.to_bits(),
                high.x.to_bits(),
                high.y.to_bits(),
            ],
            mirrored,
        );
        if let Some(found) = self.slices.get(&key) {
            return Some(found.clone());
        }
        let spans = |low: f32, high: f32, mirrored: bool| {
            if mirrored {
                [(low, f32::INFINITY), (high, low), (f32::NEG_INFINITY, high)]
            } else {
                [(f32::NEG_INFINITY, low), (low, high), (high, f32::INFINITY)]
            }
        };
        let columns = spans(low.x, high.x, mirrored[0]);
        let rows = spans(low.y, high.y, mirrored[1]);
        let whole = self.library.mesh(shape).clone();
        let mut cells = [None; 9];
        for (i, cell) in cells.iter_mut().enumerate() {
            let (x, y) = (columns[i % 3], rows[i / 3]);
            let area = Rect {
                min: Vec2::new(x.0, y.0),
                max: Vec2::new(x.1, y.1),
            };
            *cell = mesh::cut(&whole, area).map(|part| self.push_mesh(part));
        }
        let slices = Arc::new(Slices(cells));
        self.slices.insert(key, slices.clone());
        Some(slices)
    }

    /// Turn a shape into triangles, with one version for each small scale when
    /// it has lines.
    fn shape(&mut self, movie: &str, raw: &RawMovie, shape: &Arc<swf::Shape>) -> ShapeId {
        let found = mesh::describe(shape, &raw.bitmaps);
        for note in found.notes {
            self.note(format!("{movie} shape {}: {note}", shape.id));
        }
        let thin_from = found.thinnest.map_or(0.0, |width| 1.0 / width.max(0.03));
        // A place can be drawn several times as large as in the movie, and its
        // curves stay smooth there.
        let mut made = self.tessellate(movie, raw, shape, thin_from.max(8.0));
        made.plain = found.plain;
        made.outline = Some(shape.clone());
        made.thin_from = thin_from;
        if found.thinnest.is_some() {
            let mut scale = thin_from;
            while scale > 1.0 / 32.0 {
                scale *= 2f32.powf(-1.0 / THIN_STEPS);
                let mut thin = self.tessellate(movie, raw, shape, scale);
                thin.plain = found.plain;
                made.thin.push(self.push_mesh(thin));
            }
        }
        self.push_mesh(made)
    }

    fn tessellate(
        &mut self,
        movie: &str,
        raw: &RawMovie,
        shape: &swf::Shape,
        scale: f32,
    ) -> ShapeMesh {
        let (mesh, notes) = mesh::tessellate(shape, scale, &raw.bitmaps, &mut |id| {
            self.picture(movie, raw, id)
        });
        for note in notes {
            self.note(format!("{movie} shape {}: {note}", shape.id));
        }
        mesh
    }

    fn picture(&mut self, movie: &str, raw: &RawMovie, id: u16) -> Option<PictureId> {
        let key = (movie.to_string(), id);
        if let Some(found) = self.pictures.get(&key) {
            return Some(*found);
        }
        let Some(pixels) = raw.pixels(id) else {
            self.note(format!("{movie} has picture {id} missing or damaged"));
            return None;
        };
        self.library.pictures.push(Arc::new(pixels));
        let made = PictureId(self.library.pictures.len() as u32 - 1);
        self.pictures.insert(key, made);
        Some(made)
    }
}

#[cfg(test)]
mod tests;
