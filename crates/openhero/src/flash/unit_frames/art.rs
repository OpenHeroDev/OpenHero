//! The artwork of SWTOR's cast bars and nameplates, read from the game's own
//! interface movies.
//!
//! [`ArtLibrary::load`] reads the movies in [`ROOTS`] and everything they
//! place. The result is a list of characters: sprites with one display list
//! per frame, and shapes made of rectangles that hold one picture or one flat
//! colour. Every picture is packed into one atlas, so all frames on the
//! screen share one texture.
//!
//! The two movies only move and scale their parts, and all their shapes are
//! rectangles or straight lines. The loader therefore does not keep rotation,
//! gradients or curves. It names anything it leaves out in the log once.
//!
//! The scripts of these movies are not run. The only timeline scripts in them
//! are stops, and SWTOR moves these clips with `gotoAndStop` alone, so a clip
//! here never plays by itself.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use bevy::math::{Rect, Vec2, Vec4};
use swf::{FillStyle, PlaceObjectAction, ShapeRecord, Tag};

/// The clips that frames are built from: the movie and its exported name.
const ROOTS: [(&str, &str); 2] = [CASTBAR, NAMEPLATE];

/// One cast bar, with its icon, texts and glows.
pub(crate) const CASTBAR: (&str, &str) = ("bwaui_castbar_container", "castbar");
/// One nameplate, with its bars, name, arrow and badges.
pub(crate) const NAMEPLATE: (&str, &str) = ("bwaui_nameplate_component", "Nameplate");

/// Movies whose clips are left empty. OpenHero has no flair and no guild
/// heraldry on nameplates.
const SKIPPED_MOVIES: [&str; 2] = ["bwaui_flair", "bwaui_heraldry"];

/// The width of the shared atlas. Its height grows with the pictures.
const ATLAS_WIDTH: u32 = 1024;
/// A line of a movie is written in twips, 20 to a pixel.
const TWIPS: f32 = 20.0;

/// Write a message to the log the first time it comes up.
pub(crate) fn log_once(message: String) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let Ok(mut seen) = SEEN.lock() else { return };
    if seen.get_or_insert_default().insert(message.clone()) {
        eprintln!("unit frames: {message}");
    }
}

/// A picture with premultiplied sRGB pixels, row by row.
#[derive(Debug)]
pub(crate) struct Picture {
    /// Different for every picture made in this run.
    pub(crate) id: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

impl Picture {
    /// Wrap premultiplied pixels. Missing pixels are filled with nothing.
    pub(crate) fn new(width: u32, height: u32, mut rgba: Vec<u8>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        rgba.resize(width as usize * height as usize * 4, 0);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            rgba,
        }
    }

    /// Make a picture from straight (not premultiplied) pixels, which is how
    /// ability icons are decoded.
    pub(crate) fn from_straight(width: u32, height: u32, mut rgba: Vec<u8>) -> Self {
        for px in rgba.chunks_exact_mut(4) {
            let a = u32::from(px[3]);
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
        Self::new(width, height, rgba)
    }

    pub(crate) fn size(&self) -> Vec2 {
        Vec2::new(self.width as f32, self.height as f32)
    }
}

/// Places pictures on a sheet in rows. Every picture gets a border of one
/// pixel that repeats its edge, so smooth sampling never mixes in a
/// neighbour.
#[derive(Debug, Clone)]
pub(crate) struct ShelfPacker {
    width: u32,
    x: u32,
    y: u32,
    row: u32,
}

impl ShelfPacker {
    pub(crate) fn new(width: u32) -> Self {
        Self {
            width,
            x: 0,
            y: 0,
            row: 0,
        }
    }

    /// The top left corner of the picture's own pixels, or nothing when the
    /// picture is wider than the sheet.
    pub(crate) fn place(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        let (w, h) = (width + 2, height + 2);
        if w > self.width {
            return None;
        }
        if self.x + w > self.width {
            self.x = 0;
            self.y += self.row;
            self.row = 0;
        }
        let at = (self.x + 1, self.y + 1);
        self.x += w;
        self.row = self.row.max(h);
        Some(at)
    }

    /// How many rows of pixels are used.
    pub(crate) fn height(&self) -> u32 {
        self.y + self.row
    }
}

/// Copy a picture and its one pixel border onto a sheet.
pub(crate) fn blit(sheet: &mut [u8], sheet_width: u32, at: (u32, u32), picture: &Picture) {
    if picture.width == 0 || picture.height == 0 {
        return;
    }
    let row = |y: u32| (y * picture.width) as usize * 4;
    for dy in 0..picture.height + 2 {
        let from = row(dy.saturating_sub(1).min(picture.height - 1));
        let source = &picture.rgba[from..from + picture.width as usize * 4];
        let to = ((at.1 - 1 + dy) * sheet_width + at.0 - 1) as usize * 4;
        let Some(target) = sheet.get_mut(to..to + (picture.width as usize + 2) * 4) else {
            return;
        };
        let end = target.len();
        target[..4].copy_from_slice(&source[..4]);
        target[4..end - 4].copy_from_slice(source);
        target[end - 4..].copy_from_slice(&source[source.len() - 4..]);
    }
}

/// A character of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct CharId(pub(crate) u32);

/// Something a display list can place.
#[derive(Debug, Clone)]
pub(crate) enum Character {
    Sprite(Sprite),
    Shape(Shape),
    /// A text field, a clip that is left out, or a part that is missing.
    Empty,
}

/// A clip with a timeline.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sprite {
    /// What each frame shows, by rising depth. Frames that show the same
    /// share one list.
    pub(crate) frames: Vec<Arc<[Placement]>>,
    /// The first frame of each label, counted from 0.
    pub(crate) labels: HashMap<String, usize>,
    /// The middle cell of a clip whose corners keep their size.
    pub(crate) grid: Option<Rect>,
}

/// One entry of a display list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Placement {
    pub(crate) depth: u16,
    pub(crate) character: CharId,
    /// The frame that put the character there. A clip that stays on the list
    /// keeps its state when the timeline moves.
    pub(crate) placed_at: u16,
    pub(crate) scale: Vec2,
    pub(crate) offset: Vec2,
    pub(crate) mul: Vec4,
    pub(crate) add: Vec4,
    pub(crate) name: Option<Arc<str>>,
    /// Set for a mask. It cuts everything above it up to this depth.
    pub(crate) mask_to: Option<u16>,
    pub(crate) additive: bool,
}

/// A shape made of rectangles.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shape {
    /// The box Flash measures the shape by, which can be larger than what is
    /// drawn.
    pub(crate) bounds: Rect,
    pub(crate) pieces: Vec<Piece>,
}

/// One rectangle of a shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Piece {
    pub(crate) rect: Rect,
    pub(crate) paint: Paint,
}

/// What fills a rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Paint {
    /// A straight colour with values from 0 to 1.
    Flat(Vec4),
    /// A part of the shared atlas, in pixels.
    Atlas(Rect),
}

/// Every character the frames need, and their shared atlas.
#[derive(Debug)]
pub(crate) struct ArtLibrary {
    characters: Vec<Character>,
    exports: HashMap<(String, String), CharId>,
    pub(crate) atlas: Picture,
}

impl ArtLibrary {
    /// Read every movie the frames need. `movie` returns a movie's plain SWF
    /// bytes by its name. This decodes pictures, so call it on a background
    /// task.
    pub(crate) fn load(movie: &dyn Fn(&str) -> Option<Arc<Vec<u8>>>) -> Self {
        let mut builder = Builder {
            source: movie,
            movies: HashMap::new(),
            characters: Vec::new(),
            made: HashMap::new(),
            pictures: Vec::new(),
            uses: Vec::new(),
        };
        let mut exports = HashMap::new();
        for (movie, name) in ROOTS {
            if let Some(id) = builder.export(movie, name) {
                exports.insert((movie.to_string(), name.to_string()), id);
            }
        }
        builder.finish(exports)
    }

    /// A library made by hand, for tests.
    #[cfg(test)]
    pub(crate) fn from_characters(characters: Vec<Character>, root: CharId) -> Self {
        let exports = HashMap::from([((String::new(), "root".to_string()), root)]);
        Self {
            characters,
            exports,
            atlas: Picture::new(1, 1, Vec::new()),
        }
    }

    /// The exported clip `symbol`, as (movie, name).
    pub(crate) fn symbol(&self, symbol: (&str, &str)) -> Option<CharId> {
        let key = (symbol.0.to_string(), symbol.1.to_string());
        self.exports.get(&key).copied()
    }

    pub(crate) fn character(&self, id: CharId) -> &Character {
        self.characters
            .get(id.0 as usize)
            .unwrap_or(&Character::Empty)
    }

    pub(crate) fn sprite(&self, id: CharId) -> Option<&Sprite> {
        match self.character(id) {
            Character::Sprite(sprite) => Some(sprite),
            _ => None,
        }
    }
}

/// One movie's parts, before they are linked together.
#[derive(Default)]
struct RawMovie {
    sprites: HashMap<u16, RawSprite>,
    shapes: HashMap<u16, RawShape>,
    bitmaps: HashMap<u16, Arc<Picture>>,
    exports: HashMap<String, u16>,
    /// A local character id, with the movie and the name it comes from.
    imports: HashMap<u16, (String, String)>,
}

#[derive(Default)]
struct RawSprite {
    frames: Vec<Vec<RawPlacement>>,
    labels: HashMap<String, usize>,
    grid: Option<Rect>,
}

#[derive(Clone, PartialEq)]
struct RawPlacement {
    character: u16,
    placement: Placement,
}

#[derive(Default)]
struct RawShape {
    bounds: Rect,
    pieces: Vec<(Rect, RawPaint)>,
}

#[derive(Clone, Copy)]
enum RawPaint {
    Flat(Vec4),
    /// A bitmap, with the scale and the offset of its pixels in the shape.
    Bitmap(u16, Vec2, Vec2),
}

struct Builder<'a> {
    source: &'a dyn Fn(&str) -> Option<Arc<Vec<u8>>>,
    movies: HashMap<String, Option<Arc<RawMovie>>>,
    characters: Vec<Character>,
    made: HashMap<(String, u16), CharId>,
    /// The bitmaps in use.
    pictures: Vec<Arc<Picture>>,
    /// The pieces that show a bitmap: the shape, the piece's number in it and
    /// the bitmap's number in `pictures`.
    uses: Vec<(CharId, usize, usize)>,
}

impl Builder<'_> {
    fn movie(&mut self, name: &str) -> Option<Arc<RawMovie>> {
        if let Some(found) = self.movies.get(name) {
            return found.clone();
        }
        let parsed = match (self.source)(name) {
            None => {
                log_once(format!("the movie {name} is missing"));
                None
            }
            Some(bytes) => match read_movie(name, &bytes) {
                Ok(movie) => Some(Arc::new(movie)),
                Err(error) => {
                    log_once(format!("the movie {name} did not read: {error}"));
                    None
                }
            },
        };
        self.movies.insert(name.to_string(), parsed.clone());
        parsed
    }

    fn export(&mut self, movie: &str, name: &str) -> Option<CharId> {
        let raw = self.movie(movie)?;
        let Some(id) = raw.exports.get(name) else {
            log_once(format!("the movie {movie} has no clip named {name}"));
            return None;
        };
        Some(self.character(movie, *id))
    }

    fn push(&mut self, character: Character) -> CharId {
        self.characters.push(character);
        CharId(self.characters.len() as u32 - 1)
    }

    /// Link one character and everything it places.
    fn character(&mut self, movie: &str, id: u16) -> CharId {
        let key = (movie.to_string(), id);
        if let Some(found) = self.made.get(&key) {
            return *found;
        }
        // The empty entry also ends a movie that places a clip in itself.
        let made = self.push(Character::Empty);
        self.made.insert(key.clone(), made);
        let Some(raw) = self.movie(movie) else {
            return made;
        };
        if let Some((from, name)) = raw.imports.get(&id) {
            if !SKIPPED_MOVIES.contains(&from.as_str())
                && let Some(found) = self.export(from, name)
            {
                self.made.insert(key, found);
                return found;
            }
            return made;
        }
        let character = if let Some(sprite) = raw.sprites.get(&id) {
            let mut frames: Vec<Arc<[Placement]>> = Vec::with_capacity(sprite.frames.len());
            for (at, frame) in sprite.frames.iter().enumerate() {
                if at > 0 && sprite.frames[at - 1] == *frame {
                    let same = frames[at - 1].clone();
                    frames.push(same);
                    continue;
                }
                let list: Vec<Placement> = frame
                    .iter()
                    .map(|p| Placement {
                        character: self.character(movie, p.character),
                        ..p.placement.clone()
                    })
                    .collect();
                frames.push(list.into());
            }
            Character::Sprite(Sprite {
                frames,
                labels: sprite.labels.clone(),
                grid: sprite.grid,
            })
        } else if let Some(shape) = raw.shapes.get(&id) {
            let mut pieces = Vec::with_capacity(shape.pieces.len());
            for (rect, paint) in &shape.pieces {
                let paint = match paint {
                    RawPaint::Flat(colour) => Paint::Flat(*colour),
                    RawPaint::Bitmap(id, scale, offset) => {
                        let Some(picture) = raw.bitmaps.get(id) else {
                            log_once(format!("the movie {movie} lacks picture {id}"));
                            continue;
                        };
                        let number = self.picture(picture);
                        self.uses.push((made, pieces.len(), number));
                        Paint::Atlas(bitmap_part(*rect, *scale, *offset, picture.size()))
                    }
                };
                pieces.push(Piece { rect: *rect, paint });
            }
            Character::Shape(Shape {
                bounds: shape.bounds,
                pieces,
            })
        } else {
            // A text field. Its text is drawn by the label on the clip.
            Character::Empty
        };
        self.characters[made.0 as usize] = character;
        made
    }

    fn picture(&mut self, picture: &Arc<Picture>) -> usize {
        if let Some(at) = self.pictures.iter().position(|p| p.id == picture.id) {
            return at;
        }
        self.pictures.push(picture.clone());
        self.pictures.len() - 1
    }

    /// Pack the atlas and point every piece at its place in it.
    fn finish(mut self, exports: HashMap<(String, String), CharId>) -> ArtLibrary {
        let mut order: Vec<usize> = (0..self.pictures.len()).collect();
        order.sort_by_key(|i| {
            let picture = &self.pictures[*i];
            std::cmp::Reverse((picture.height, picture.width))
        });
        let mut packer = ShelfPacker::new(ATLAS_WIDTH);
        let mut places = vec![None; self.pictures.len()];
        for i in order {
            let picture = &self.pictures[i];
            places[i] = packer.place(picture.width, picture.height);
            if places[i].is_none() {
                log_once(format!(
                    "a picture is {} pixels wide, too wide",
                    picture.width
                ));
            }
        }
        let height = packer.height().max(1);
        let mut sheet = vec![0; (ATLAS_WIDTH * height) as usize * 4];
        for (picture, place) in self.pictures.iter().zip(&places) {
            if let Some(at) = place {
                blit(&mut sheet, ATLAS_WIDTH, *at, picture);
            }
        }
        for (shape, piece, picture) in &self.uses {
            let Some(Character::Shape(shape)) = self.characters.get_mut(shape.0 as usize) else {
                continue;
            };
            let Some(piece) = shape.pieces.get_mut(*piece) else {
                continue;
            };
            if let Paint::Atlas(part) = piece.paint {
                piece.paint = match places[*picture] {
                    Some(at) => Paint::Atlas(part.translate(Vec2::new(at.0 as f32, at.1 as f32))),
                    None => Paint::Flat(Vec4::ZERO),
                };
            }
        }
        ArtLibrary {
            characters: self.characters,
            exports,
            atlas: Picture::new(ATLAS_WIDTH, height, sheet),
        }
    }
}

/// The part of a bitmap that `rect` shows, in the bitmap's own pixels.
fn bitmap_part(rect: Rect, scale: Vec2, offset: Vec2, size: Vec2) -> Rect {
    Rect {
        min: ((rect.min - offset) / scale).clamp(Vec2::ZERO, size),
        max: ((rect.max - offset) / scale).clamp(Vec2::ZERO, size),
    }
}

/// Read one movie's own parts.
fn read_movie(name: &str, bytes: &[u8]) -> Result<RawMovie, String> {
    let buffer = swf::decompress_swf(bytes).map_err(|e| e.to_string())?;
    let parsed = swf::parse_swf(&buffer).map_err(|e| e.to_string())?;
    let encoding = swf::SwfStr::encoding_for_version(parsed.header.version());
    let text = |s: &swf::SwfStr| s.to_string_lossy(encoding);
    let mut movie = RawMovie::default();
    let mut grids = Vec::new();
    for tag in &parsed.tags {
        match tag {
            Tag::DefineSprite(sprite) => {
                let read = read_sprite(name, sprite, &text);
                movie.sprites.insert(sprite.id, read);
            }
            Tag::DefineShape(shape) => {
                movie.shapes.insert(shape.id, read_shape(name, shape));
            }
            Tag::DefineBitsLossless(bitmap) => {
                if let Some(picture) = read_bitmap(name, bitmap) {
                    movie.bitmaps.insert(bitmap.id, Arc::new(picture));
                }
            }
            Tag::DefineScalingGrid { id, splitter_rect } => {
                grids.push((*id, rect_pixels(splitter_rect)));
            }
            Tag::ExportAssets(list) => {
                for export in list {
                    movie.exports.insert(text(export.name), export.id);
                }
            }
            Tag::ImportAssets { url, imports } | Tag::ImportAssets2 { url, imports } => {
                let url = text(url).to_ascii_lowercase();
                let file = url.rsplit(['/', '\\']).next().unwrap_or_default();
                let from = file.trim_end_matches(".swf").trim_end_matches(".gfx");
                for import in imports {
                    movie
                        .imports
                        .insert(import.id, (from.to_string(), text(import.name)));
                }
            }
            _ => {}
        }
    }
    for (id, grid) in grids {
        // Movies write an empty grid for a clip that has none.
        if let Some(sprite) = movie.sprites.get_mut(&id)
            && grid.width() > 0.0
            && grid.height() > 0.0
            && (grid.max.x > 1.0 || grid.max.y > 1.0)
        {
            sprite.grid = Some(grid);
        }
    }
    Ok(movie)
}

fn rect_pixels(rect: &swf::Rectangle<swf::Twips>) -> Rect {
    Rect::new(
        rect.x_min.to_pixels() as f32,
        rect.y_min.to_pixels() as f32,
        rect.x_max.to_pixels() as f32,
        rect.y_max.to_pixels() as f32,
    )
}

/// A matrix's scale and offset in pixels. The frames use no rotation.
fn scale_and_offset(movie: &str, matrix: &swf::Matrix) -> (Vec2, Vec2) {
    if matrix.b.to_f32().abs() > 1e-4 || matrix.c.to_f32().abs() > 1e-4 {
        log_once(format!("{movie} rotates a part, which is drawn straight"));
    }
    (
        Vec2::new(matrix.a.to_f32(), matrix.d.to_f32()),
        Vec2::new(matrix.tx.to_pixels() as f32, matrix.ty.to_pixels() as f32),
    )
}

fn read_sprite(
    movie: &str,
    sprite: &swf::Sprite<'_>,
    text: &dyn Fn(&swf::SwfStr) -> String,
) -> RawSprite {
    let mut read = RawSprite::default();
    let mut list: BTreeMap<u16, RawPlacement> = BTreeMap::new();
    for tag in &sprite.tags {
        match tag {
            Tag::ShowFrame => read.frames.push(list.values().cloned().collect()),
            Tag::FrameLabel(label) => {
                let at = read.frames.len();
                read.labels.entry(text(label.label)).or_insert(at);
            }
            Tag::RemoveObject(remove) => {
                list.remove(&remove.depth);
            }
            Tag::PlaceObject(place) => {
                let entry = match place.action {
                    PlaceObjectAction::Place(character) => {
                        let fresh = RawPlacement {
                            character,
                            placement: Placement {
                                depth: place.depth,
                                character: CharId(0),
                                placed_at: read.frames.len() as u16,
                                scale: Vec2::ONE,
                                offset: Vec2::ZERO,
                                mul: Vec4::ONE,
                                add: Vec4::ZERO,
                                name: None,
                                mask_to: None,
                                additive: false,
                            },
                        };
                        list.insert(place.depth, fresh);
                        list.get_mut(&place.depth)
                    }
                    PlaceObjectAction::Replace(character) => {
                        let entry = list.get_mut(&place.depth);
                        entry.map(|entry| {
                            entry.character = character;
                            entry.placement.placed_at = read.frames.len() as u16;
                            entry
                        })
                    }
                    PlaceObjectAction::Modify | PlaceObjectAction::None => {
                        list.get_mut(&place.depth)
                    }
                };
                let Some(entry) = entry else { continue };
                let target = &mut entry.placement;
                if let Some(matrix) = &place.matrix {
                    (target.scale, target.offset) = scale_and_offset(movie, matrix);
                }
                if let Some(colour) = &place.color_transform {
                    target.mul = Vec4::from_array(colour.mult_rgba_normalized());
                    target.add = Vec4::from_array(colour.add_rgba_normalized());
                }
                if let Some(name) = place.name {
                    target.name = Some(text(name).into());
                }
                if let Some(depth) = place.clip_depth {
                    target.mask_to = Some(depth);
                }
                match place.blend_mode {
                    None => {}
                    Some(swf::BlendMode::Add) => target.additive = true,
                    Some(swf::BlendMode::Normal | swf::BlendMode::Layer) => {
                        target.additive = false;
                    }
                    Some(other) => {
                        log_once(format!("{movie} blends with {other:?}, drawn as normal"));
                    }
                }
            }
            _ => {}
        }
    }
    read
}

fn read_bitmap<D: AsRef<[u8]>>(
    movie: &str,
    bitmap: &swf::DefineBitsLossless<D>,
) -> Option<Picture> {
    let (width, height) = (u32::from(bitmap.width), u32::from(bitmap.height));
    let length = width as usize * height as usize * 4;
    if !matches!(bitmap.format, swf::BitmapFormat::Rgb32) {
        log_once(format!(
            "{movie} has picture {} in an old format",
            bitmap.id
        ));
        return None;
    }
    let argb = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
        bitmap.data.as_ref(),
        length + 1024,
    )
    .ok()
    .filter(|argb| argb.len() >= length);
    let Some(argb) = argb else {
        log_once(format!("{movie} has picture {} damaged", bitmap.id));
        return None;
    };
    let rgba = argb[..length]
        .chunks_exact(4)
        .flat_map(|px| {
            let alpha = if bitmap.version == 2 { px[0] } else { 255 };
            [px[1], px[2], px[3], alpha]
        })
        .collect();
    Some(Picture::new(width, height, rgba))
}

/// The box around every edge of one fill style, and whether an edge is not
/// level or upright.
#[derive(Default, Clone, Copy)]
struct FillBox {
    bounds: Option<Rect>,
    slanted: bool,
}

/// Read a shape as rectangles: one for each fill, and one for each line.
fn read_shape(movie: &str, shape: &swf::Shape) -> RawShape {
    let mut fills: Vec<&FillStyle> = shape.styles.fill_styles.iter().collect();
    let mut lines: Vec<&swf::LineStyle> = shape.styles.line_styles.iter().collect();
    let mut boxes = vec![FillBox::default(); fills.len()];
    let mut strokes = Vec::new();
    let mut slanted_line = false;
    // Style numbers count from 1 within the newest set of styles.
    let (mut fill_base, mut line_base) = (0, 0);
    let (mut fill0, mut fill1, mut line) = (0usize, 0usize, 0usize);
    let mut pen = Vec2::ZERO;
    for record in &shape.shape {
        let delta = match record {
            ShapeRecord::StyleChange(change) => {
                if let Some(styles) = &change.new_styles {
                    fill_base = fills.len();
                    line_base = lines.len();
                    fills.extend(&styles.fill_styles);
                    lines.extend(&styles.line_styles);
                    boxes.resize(fills.len(), FillBox::default());
                    (fill0, fill1, line) = (0, 0, 0);
                }
                let number = |style: u32, base: usize| match style {
                    0 => 0,
                    style => base + style as usize,
                };
                if let Some(to) = &change.move_to {
                    pen = Vec2::new(to.x.to_pixels() as f32, to.y.to_pixels() as f32);
                }
                if let Some(style) = change.fill_style_0 {
                    fill0 = number(style, fill_base);
                }
                if let Some(style) = change.fill_style_1 {
                    fill1 = number(style, fill_base);
                }
                if let Some(style) = change.line_style {
                    line = number(style, line_base);
                }
                continue;
            }
            ShapeRecord::StraightEdge { delta } => pixels(delta),
            ShapeRecord::CurvedEdge {
                control_delta,
                anchor_delta,
            } => pixels(control_delta) + pixels(anchor_delta),
        };
        let straight = matches!(record, ShapeRecord::StraightEdge { .. })
            && (delta.x.abs() < 1e-3 || delta.y.abs() < 1e-3);
        let edge = Rect::from_corners(pen, pen + delta);
        pen += delta;
        for style in [fill0, fill1] {
            if let Some(found) = style.checked_sub(1).and_then(|i| boxes.get_mut(i)) {
                found.bounds = Some(found.bounds.map_or(edge, |b| b.union(edge)));
                found.slanted |= !straight;
            }
        }
        if let Some(style) = line.checked_sub(1).and_then(|i| lines.get(i)) {
            slanted_line |= !straight;
            if straight && let FillStyle::Color(colour) = style.fill_style() {
                let half = style.width().to_pixels() as f32 * 0.5;
                // The line is as wide as its style and as long as its edge.
                let grow = if delta.x.abs() < 1e-3 {
                    Vec2::new(half, 0.0)
                } else {
                    Vec2::new(0.0, half)
                };
                let rect = Rect {
                    min: edge.min - grow,
                    max: edge.max + grow,
                };
                strokes.push((rect, RawPaint::Flat(colour_vec(colour))));
            }
        }
    }
    let mut pieces = Vec::new();
    for (style, found) in fills.iter().zip(&boxes) {
        let Some(rect) = found.bounds else { continue };
        let paint = match style {
            // A shape with no visible colour only catches the mouse.
            FillStyle::Color(colour) if colour.a <= 1 => continue,
            FillStyle::Color(colour) => RawPaint::Flat(colour_vec(colour)),
            // Movies mark an unused fill with the last id.
            FillStyle::Bitmap { id: u16::MAX, .. } => continue,
            FillStyle::Bitmap { id, matrix, .. } => {
                let (scale, offset) = scale_and_offset(movie, matrix);
                let scale = scale / TWIPS;
                if scale.x.abs() < 1e-6 || scale.y.abs() < 1e-6 {
                    continue;
                }
                RawPaint::Bitmap(*id, scale, offset)
            }
            _ => {
                log_once(format!(
                    "{movie} shape {} has a gradient, not drawn",
                    shape.id
                ));
                continue;
            }
        };
        if found.slanted {
            log_once(format!(
                "{movie} shape {} is not a rectangle, not drawn",
                shape.id
            ));
            continue;
        }
        pieces.push((rect, paint));
    }
    if slanted_line {
        log_once(format!(
            "{movie} shape {} has a curved line, not drawn",
            shape.id
        ));
    }
    // Flash draws a shape's lines over its fills.
    pieces.extend(strokes);
    RawShape {
        bounds: rect_pixels(&shape.shape_bounds),
        pieces,
    }
}

fn pixels(delta: &swf::PointDelta<swf::Twips>) -> Vec2 {
    Vec2::new(delta.dx.to_pixels() as f32, delta.dy.to_pixels() as f32)
}

fn colour_vec(colour: &swf::Color) -> Vec4 {
    Vec4::new(
        f32::from(colour.r),
        f32::from(colour.g),
        f32::from(colour.b),
        f32::from(colour.a),
    ) / 255.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packer_starts_a_new_row_when_the_first_is_full() {
        let mut packer = ShelfPacker::new(20);
        assert_eq!(packer.place(8, 4), Some((1, 1)));
        assert_eq!(packer.place(8, 6), Some((11, 1)));
        assert_eq!(packer.place(8, 2), Some((1, 9)));
        assert_eq!(packer.height(), 12);
        assert_eq!(packer.place(19, 1), None);
    }

    #[test]
    fn blit_repeats_the_edge_around_a_picture() {
        let picture = Picture::new(1, 1, vec![9, 8, 7, 6]);
        let mut sheet = vec![0; 4 * 4 * 4];
        blit(&mut sheet, 4, (1, 1), &picture);
        for (x, y) in [(0, 0), (2, 0), (1, 1), (2, 2)] {
            let at = (y * 4 + x) * 4;
            assert_eq!(&sheet[at..at + 4], &[9, 8, 7, 6]);
        }
        assert_eq!(&sheet[12..16], &[0; 4]);
    }

    #[test]
    fn bitmap_part_undoes_the_fill_matrix() {
        let rect = Rect::new(-20.0, -19.0, 20.0, 21.0);
        let offset = Vec2::new(-20.0, -19.0);
        let part = bitmap_part(rect, Vec2::ONE, offset, Vec2::splat(40.0));
        assert_eq!(part, Rect::new(0.0, 0.0, 40.0, 40.0));
        let stretched = Rect::new(0.0, 0.0, 262.0, 10.0);
        let scale = Vec2::new(16.375, 0.625);
        let part = bitmap_part(stretched, scale, Vec2::ZERO, Vec2::splat(16.0));
        assert!((part.max - Vec2::splat(16.0)).length() < 0.01);
    }

    #[test]
    fn straight_pixels_are_premultiplied() {
        let picture = Picture::from_straight(1, 1, vec![255, 100, 0, 128]);
        assert_eq!(picture.rgba, vec![128, 50, 0, 128]);
    }

    #[test]
    fn a_missing_movie_gives_an_empty_library() {
        let library = ArtLibrary::load(&|_| None);
        assert_eq!(library.symbol(CASTBAR), None);
        assert_eq!(library.symbol(NAMEPLATE), None);
    }
}
