//! The interface's own pictures, loaded for the HUD.
//!
//! `data/ui/pictures.txt` names the art in the game's `main_gfx` archives by
//! the hash the archive files it under. The HUD asks for a picture by its
//! name, so the names are the only thing this module needs to know: the table
//! is compiled in, and the pixels come from the install at start-up.
//!
//! `data/ui/sprites.txt` does the same for a *part* of a picture: a piece a
//! Scaleform movie cuts out of one. The table names the movie and the piece,
//! and the movie says where the art sits, so a game update that packs the
//! atlases anew moves the cut with it.
//!
//! `data/ui/slices.txt` says how far in from each edge a picture or a cut
//! stops being its own corner. A name with insets is drawn nine-sliced, so a
//! 27 texel window body or a 28 texel button keeps its corners at any size;
//! a name without them is stretched, as before.
//!
//! Nothing is fatal. A machine without an install, a patch that drops a
//! picture, or art the reader cannot decode leaves that name without a
//! handle, and the HUD keeps the flat panel it drew before.

use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::{BorderRect, SliceScaleMode, TextureSlicer};
use fmt_swtor::gfx::Rect;
use std::collections::HashMap;

/// The pictures the HUD draws whole, by the name the table gives them. Every
/// one is a whole widget rather than a cut from a larger atlas.
pub const PICTURES: [&str; 3] = ["window.frame", "frame.slots", "frame.rounded"];

/// The largest side a picture is decoded at. The window chrome is 2048 by
/// 1024 and is drawn at a few hundred pixels; the rest are small already.
const MAX_SIDE: u32 = 1024;

/// The interface's pictures and sprites that could be read, by name.
#[derive(Debug, Default)]
pub struct Art {
    pictures: HashMap<&'static str, Handle<Image>>,
    slices: HashMap<&'static str, Slice>,
    /// The element the GUI profile places the player's frame with, when the
    /// install gave a profile to read.
    player_frame: Option<swtor_world::ui::Element>,
}

impl Art {
    /// The handle for a picture or a sprite, or none when the install did not
    /// give one.
    pub fn get(&self, name: &str) -> Option<Handle<Image>> {
        self.pictures.get(name).cloned()
    }

    /// The nine-slice insets a name was given, if it has any.
    pub fn slice(&self, name: &str) -> Option<Slice> {
        self.slices.get(name).copied()
    }

    /// How an image of this name should be drawn: nine-sliced when the table
    /// has insets for it, stretched otherwise. A widget that keeps its
    /// corners is the whole point of the table, so this is the only place a
    /// widget asks and the only place the answer can differ.
    pub fn mode(&self, name: &str) -> NodeImageMode {
        let Some(slice) = self.slice(name) else {
            return NodeImageMode::Stretch;
        };
        NodeImageMode::Sliced(TextureSlicer {
            border: slice.border(),
            center_scale_mode: SliceScaleMode::Stretch,
            sides_scale_mode: if slice.tile {
                SliceScaleMode::Tile { stretch_value: 1.0 }
            } else {
                SliceScaleMode::Stretch
            },
            max_corner_scale: 1.0,
        })
    }

    /// Where the profile puts the player's frame: its anchor code and the
    /// offsets from that anchor. None when the install gave no profile, and
    /// the HUD then uses the numbers the shipped profile carries.
    pub fn player_frame(&self) -> Option<&swtor_world::ui::Element> {
        self.player_frame.as_ref()
    }

    /// How many of the HUD's pictures and sprites were read.
    pub fn len(&self) -> usize {
        self.pictures.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }
}

/// The shipped name table, compiled in: the release folder carries `data/`,
/// but a build run from anywhere should still know its own names.
pub const TABLE: &str = include_str!("../../../data/ui/pictures.txt");

/// The shipped sprite table, compiled in for the same reason.
pub const SPRITES: &str = include_str!("../../../data/ui/sprites.txt");

/// The shipped slice table, compiled in for the same reason.
pub const SLICES: &str = include_str!("../../../data/ui/slices.txt");

/// How far in from each edge a picture's own art stops, so a widget can be
/// any size with its corners unchanged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slice {
    /// Insets from the left, right, top and bottom edges, in the decoded
    /// picture's texels.
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    /// The sides repeat rather than stretch, for art drawn as a pattern.
    pub tile: bool,
}

impl Slice {
    /// These insets as Bevy's own border, which is a minimum corner and a
    /// maximum one rather than four sides.
    pub fn border(self) -> BorderRect {
        BorderRect {
            min_inset: Vec2::new(self.left, self.top),
            max_inset: Vec2::new(self.right, self.bottom),
        }
    }

    /// Whether the insets leave something to stretch in a picture of this
    /// size. Insets that meet or cross would ask Bevy to slice a corner out
    /// of nothing.
    pub fn fits(self, width: u32, height: u32) -> bool {
        self.left + self.right < width as f32 && self.top + self.bottom < height as f32
    }
}

/// Read the HUD's pictures and sprites out of the install.
pub fn load(images: &mut Assets<Image>) -> Art {
    let install = tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok());
    load_with_install(install.as_ref(), images)
}

/// Read the HUD's pictures and sprites from an already-opened install.
pub fn load_with_install(install: Option<&tor_vfs::Install>, images: &mut Assets<Image>) -> Art {
    let mut art = Art::default();
    let Ok(names) = swtor_world::ui::read_names(TABLE) else {
        return art;
    };
    let Some(install) = install else {
        return art;
    };
    // The player's frame takes its place from the profile rather than from a
    // number typed into the HUD, because that is where the game keeps it.
    art.player_frame = swtor_world::ui::profile(install).ok().and_then(|elements| {
        elements
            .into_iter()
            .find(|element| element.name == "PlayerPortrait")
    });
    // Every picture's size, so a slice row can be checked against the art it
    // claims to slice before it is used.
    let mut sizes: HashMap<&'static str, (u32, u32)> = HashMap::new();
    for name in PICTURES {
        let Some(named) = names.iter().find(|named| named.name == name) else {
            continue;
        };
        let Ok(picture) = install
            .read_hash(named.hash)
            .and_then(Result::ok)
            .ok_or_else(|| "not in the install".to_string())
            .and_then(|bytes| fmt_swtor::dds::read_capped(&bytes, MAX_SIDE))
        else {
            continue;
        };
        sizes.insert(name, (picture.width, picture.height));
        art.pictures.insert(name, texture(images, &picture));
    }
    let whole = art.pictures.len();
    for (name, cut) in cut_sprites(install, SPRITES) {
        sizes.insert(name, (cut.width, cut.height));
        art.pictures.insert(name, texture(images, &cut));
    }
    let mut kept = 0usize;
    for (name, slice) in read_slices(SLICES).unwrap_or_default() {
        let Some(&(width, height)) = sizes.get(name) else {
            continue;
        };
        if !slice.fits(width, height) {
            warn!(
                "ui art: `{name}` is {width} by {height} and its insets \
                 {},{}/{},{} leave nothing to stretch",
                slice.left, slice.right, slice.top, slice.bottom
            );
            continue;
        }
        art.slices.insert(name, slice);
        kept += 1;
    }
    // The counts say whether the HUD is drawing the game's art or the flat
    // panels it falls back to, which a screenshot alone cannot tell.
    info!(
        "ui art: {whole} whole picture(s), {} sprite cut(s) and {kept} nine-slice(s) read",
        art.pictures.len() - whole
    );
    art
}

/// Reads the pieces a sprite table names, for a window that keeps its own
/// table. A piece the install does not have is left out.
pub fn load_sprites(
    install: &tor_vfs::Install,
    table: &'static str,
    images: &mut Assets<Image>,
) -> HashMap<&'static str, Handle<Image>> {
    sprites(&cut_sprites(install, table), images)
}

/// The pictures of pieces that [`cut_sprites`] has cut.
pub fn sprites(
    cut: &[(&'static str, fmt_swtor::dds::Decoded)],
    images: &mut Assets<Image>,
) -> HashMap<&'static str, Handle<Image>> {
    cut.iter()
        .map(|(name, cut)| (*name, texture(images, cut)))
        .collect()
}

/// The pixels of each piece a sprite table names.
pub fn cut_sprites(
    install: &tor_vfs::Install,
    table: &'static str,
) -> Vec<(&'static str, fmt_swtor::dds::Decoded)> {
    let sprites = match read_sprites(table) {
        Ok(sprites) => sprites,
        Err(error) => {
            warn!("ui art: {error}");
            return Vec::new();
        }
    };
    let read = |file: &str| install.read(&format!("{MOVIES}/{file}"))?.ok();
    let mut movies: HashMap<&str, Option<fmt_swtor::gfx::Movie>> = HashMap::new();
    let mut sheets: HashMap<String, Option<fmt_swtor::dds::Decoded>> = HashMap::new();
    let mut out = Vec::new();
    for (name, movie, part) in sprites {
        let source = movies
            .entry(movie)
            .or_insert_with(|| fmt_swtor::gfx::read(&read(&format!("{movie}.gfx"))?).ok())
            .as_ref()
            .and_then(|movie| find_part(movie, &part));
        let Some((file, rect)) = source else {
            warn!("ui art: {movie} has no {part:?} for `{name}`");
            continue;
        };
        let picture = sheets
            .entry(file)
            .or_insert_with_key(|file| fmt_swtor::dds::read(&read(file)?).ok());
        if let Some(cut) = picture.as_ref().and_then(|picture| crop(picture, rect)) {
            out.push((name, cut));
        }
    }
    out
}

/// Where the install keeps the movies and the atlases they cut.
const MOVIES: &str = "/resources/gfx/gfx_production";

/// What a movie calls the piece a sprite line wants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece<'a> {
    /// The symbol it exports the piece as.
    Symbol(&'a str),
    /// The size of a cut it places, in texels.
    Size(f32, f32),
    /// The n-th region of a size, counted from 0 in the movie's own order.
    /// A library movie exports its art and places none of it, so its pieces
    /// are found this way.
    Region(f32, f32, usize),
}

/// The atlas `movie` has a piece in and the piece's rectangle there; `None`
/// when the movie holds no such piece.
pub fn find_part(movie: &fmt_swtor::gfx::Movie, piece: &Piece) -> Option<(String, Rect)> {
    let (image, rect) = match *piece {
        Piece::Symbol(name) => {
            let region = movie
                .regions
                .iter()
                .find(|region| movie.symbol_of(region) == Some(name))?;
            (movie.image_of_region(region)?, region.source)
        }
        Piece::Size(width, height) => {
            let cut = movie.cuts.iter().find(|cut| {
                let source = cut.source.rounded();
                (source.width, source.height) == (width, height)
            })?;
            (movie.image_of(cut)?, cut.source)
        }
        Piece::Region(width, height, nth) => {
            let region = movie
                .regions
                .iter()
                .filter(|region| {
                    let source = region.source.rounded();
                    (source.width, source.height) == (width, height)
                })
                .nth(nth)?;
            (movie.image_of_region(region)?, region.source)
        }
    };
    Some((image.file.clone(), rect.rounded()))
}

/// One sprite table line: the name the HUD asks for, the movie that cuts it
/// and what the movie calls the piece.
pub fn read_sprites(text: &str) -> Result<Vec<(&str, &str, Piece<'_>)>, String> {
    let mut sprites: Vec<(&str, &str, Piece)> = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let line_number = number + 1;
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() != 3 {
            return Err(format!(
                "line {line_number}: a sprite is a name, a movie and a piece of it"
            ));
        }
        let name = words[0];
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Err(format!(
                "line {line_number}: `{name}` holds a character a name should not"
            ));
        }
        if sprites.iter().any(|sprite| sprite.0 == name) {
            return Err(format!("line {line_number}: `{name}` is named twice"));
        }
        let (size_word, nth) = match words[2].split_once('@') {
            Some((size, nth)) => (size, nth.parse::<usize>().ok()),
            None => (words[2], None),
        };
        let size = size_word
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u16>().ok()?, h.parse::<u16>().ok()?)));
        let piece = match size {
            Some((0, _) | (_, 0)) => {
                return Err(format!("line {line_number}: `{name}` has no area"));
            }
            Some((width, height)) => match nth {
                Some(nth) => Piece::Region(width.into(), height.into(), nth),
                None => Piece::Size(width.into(), height.into()),
            },
            None => Piece::Symbol(words[2]),
        };
        sprites.push((name, words[1], piece));
    }
    Ok(sprites)
}

/// One slice table line: a picture or a sprite's name, and how far in from
/// each edge its own art stops. Read the way [`read_sprites`] reads its own
/// table: a comment starts at `#`, a bad line is reported with its number
/// and never skipped, and a name used twice is an error rather than the
/// second line winning.
pub fn read_slices(text: &str) -> Result<Vec<(&str, Slice)>, String> {
    let mut slices: Vec<(&str, Slice)> = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let line_number = number + 1;
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() != 5 && words.len() != 6 {
            return Err(format!(
                "line {line_number}: a slice is a name, four insets and an optional `tile`"
            ));
        }
        let name = words[0];
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Err(format!(
                "line {line_number}: `{name}` holds a character a name should not"
            ));
        }
        if slices.iter().any(|(other, _)| *other == name) {
            return Err(format!("line {line_number}: `{name}` is named twice"));
        }
        let mut insets = [0.0f32; 4];
        for (slot, word) in insets.iter_mut().zip(&words[1..5]) {
            let Ok(value) = word.parse::<f32>() else {
                return Err(format!(
                    "line {line_number}: `{word}` is not a number of texels"
                ));
            };
            if value < 0.0 || !value.is_finite() {
                return Err(format!(
                    "line {line_number}: `{word}` is not a number of texels"
                ));
            }
            *slot = value;
        }
        let tile = match words.get(5) {
            None => false,
            Some(&"tile") => true,
            Some(other) => {
                return Err(format!(
                    "line {line_number}: `{other}` is not the word `tile`"
                ));
            }
        };
        slices.push((
            name,
            Slice {
                left: insets[0],
                right: insets[1],
                top: insets[2],
                bottom: insets[3],
                tile,
            },
        ));
    }
    Ok(slices)
}

/// The part of a picture a rectangle covers, in whole texels and clipped to
/// the picture's edge. A rectangle entirely outside it gives none.
pub fn crop(picture: &fmt_swtor::dds::Decoded, rect: Rect) -> Option<fmt_swtor::dds::Decoded> {
    let rect = rect.rounded();
    let left = rect.x.max(0.0) as u32;
    let top = rect.y.max(0.0) as u32;
    let right = (rect.x + rect.width).min(picture.width as f32).max(0.0) as u32;
    let bottom = (rect.y + rect.height).min(picture.height as f32).max(0.0) as u32;
    if right <= left || bottom <= top {
        return None;
    }
    let width = right - left;
    let height = bottom - top;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in top..bottom {
        let from = ((y * picture.width + left) * 4) as usize;
        let to = from + (width * 4) as usize;
        rgba.extend_from_slice(&picture.rgba[from..to]);
    }
    Some(fmt_swtor::dds::Decoded::new(width, height, rgba))
}

/// A picture's pixels as an image a node can show.
pub fn texture(images: &mut Assets<Image>, picture: &fmt_swtor::dds::Decoded) -> Handle<Image> {
    images.add(Image::new(
        Extent3d {
            width: picture.width,
            height: picture.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        picture.rgba.clone(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_the_hud_draws_has_a_name() {
        let names = swtor_world::ui::read_names(TABLE).expect("the shipped table reads");
        for name in PICTURES {
            assert!(
                names.iter().any(|named| named.name == name),
                "`{name}` is not in data/ui/pictures.txt"
            );
        }
    }

    #[test]
    fn a_picture_that_was_not_read_has_no_handle() {
        let art = Art::default();
        assert!(art.get("window.frame").is_none());
        assert!(art.is_empty());
    }

    #[test]
    fn the_shipped_sprite_table_reads() {
        let sprites = read_sprites(SPRITES).expect("the shipped table reads");
        assert!(!sprites.is_empty(), "the shipped table cuts nothing");
        for (name, ..) in &sprites {
            assert!(
                !PICTURES.contains(name),
                "`{name}` is both a whole picture and a sprite"
            );
        }
    }

    /// The installed movies hold every piece the table names, at the size it
    /// says. Needs the install.
    #[test]
    fn the_installed_movies_hold_every_sprite() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            eprintln!("no install; skipped");
            return;
        };
        for (name, movie, piece) in read_sprites(SPRITES).expect("the shipped table reads") {
            let read = |file: &str| {
                install
                    .read(&format!("{MOVIES}/{file}"))
                    .and_then(Result::ok)
                    .unwrap_or_else(|| panic!("`{name}`: no {file}"))
            };
            let movie = fmt_swtor::gfx::read(&read(&format!("{movie}.gfx"))).expect("a movie");
            let (file, rect) =
                find_part(&movie, &piece).unwrap_or_else(|| panic!("`{name}`: no {piece:?}"));
            let atlas = fmt_swtor::dds::read(&read(&file)).expect("an atlas");
            let cut = crop(&atlas, rect).unwrap_or_else(|| panic!("`{name}` is off {file}"));
            assert!(
                cut.rgba.iter().skip(3).step_by(4).any(|alpha| *alpha > 0),
                "`{name}` is empty in {file} at {rect:?}"
            );
        }
    }

    #[test]
    fn a_slice_line_reads_its_insets() {
        let slices =
            read_slices("window.body 9 8 7 6\nbtn.frame 3 3 3 3 tile  # a comment\n").unwrap();
        assert_eq!(
            slices,
            vec![
                (
                    "window.body",
                    Slice {
                        left: 9.0,
                        right: 8.0,
                        top: 7.0,
                        bottom: 6.0,
                        tile: false
                    }
                ),
                (
                    "btn.frame",
                    Slice {
                        left: 3.0,
                        right: 3.0,
                        top: 3.0,
                        bottom: 3.0,
                        tile: true
                    }
                ),
            ]
        );
    }

    #[test]
    fn a_slice_line_with_a_number_missing_is_reported_with_its_line() {
        let err = read_slices("window.body 9 9 9\n").unwrap_err();
        assert!(err.contains("line 1"), "{err}");
        let err = read_slices("window.body -9 9 9 9\n").unwrap_err();
        assert!(err.contains("not a number of texels"), "{err}");
    }

    #[test]
    fn insets_must_leave_something_to_stretch() {
        let slice = Slice {
            left: 20.0,
            right: 20.0,
            top: 4.0,
            bottom: 4.0,
            tile: false,
        };
        assert!(slice.fits(84, 28));
        assert!(!slice.fits(40, 28), "the left and right insets meet");
        assert!(!slice.fits(84, 8), "the top and bottom insets meet");
    }

    #[test]
    fn the_shipped_slice_table_names_art_the_hud_loads() {
        let pictures = swtor_world::ui::read_names(TABLE).expect("the shipped table reads");
        let sprites = read_sprites(SPRITES).expect("the shipped table reads");
        let slices = read_slices(SLICES).expect("the shipped slice table reads");
        assert!(!slices.is_empty(), "the shipped slice table slices nothing");
        for (name, slice) in &slices {
            assert!(
                PICTURES.contains(name)
                    || sprites.iter().any(|(sprite, ..)| sprite == name)
                    || pictures.iter().any(|named| named.name == *name),
                "`{name}` is sliced but not loaded"
            );
            assert!(
                slice.left > 0.0 || slice.top > 0.0,
                "`{name}` has an inset of nothing on two sides"
            );
        }
    }

    #[test]
    fn a_sprite_line_reads_its_movie_and_piece() {
        let sprites = read_sprites(
            "slot.frame bwaui_lib_textboxes 28x28  # a size\nbar.hueable bwaui_bars hueable\n",
        )
        .unwrap();
        assert_eq!(
            sprites,
            vec![
                ("slot.frame", "bwaui_lib_textboxes", Piece::Size(28.0, 28.0)),
                ("bar.hueable", "bwaui_bars", Piece::Symbol("hueable")),
            ]
        );
        assert!(read_sprites("slot.frame bwaui_lib_textboxes 0x28\n").is_err());
    }

    #[test]
    fn a_sprite_line_with_a_word_missing_is_reported_with_its_line() {
        let err = read_sprites("slot.frame bwaui_lib_textboxes\n").unwrap_err();
        assert!(err.contains("line 1"), "{err}");
    }

    #[test]
    fn two_sprites_cannot_share_a_name() {
        let err = read_sprites("a bwaui_bars hueable\nb bwaui_bars notch\na bwaui_portrait 4x4\n")
            .unwrap_err();
        assert!(err.contains("named twice"), "{err}");
    }

    #[test]
    fn a_crop_takes_the_rectangle_out_of_the_picture() {
        // A 4 by 3 picture whose red channel counts texels left to right.
        let mut rgba = Vec::new();
        for y in 0..3u32 {
            for x in 0..4u32 {
                rgba.extend([(y * 4 + x) as u8, 0, 0, 255]);
            }
        }
        let picture = fmt_swtor::dds::Decoded::new(4, 3, rgba);
        let cut = crop(
            &picture,
            Rect {
                x: 1.0,
                y: 1.0,
                width: 2.0,
                height: 2.0,
            },
        )
        .expect("the rectangle is inside the picture");
        assert_eq!((cut.width, cut.height), (2, 2));
        assert_eq!(&cut.rgba[..8], &[5, 0, 0, 255, 6, 0, 0, 255]);
        assert_eq!(&cut.rgba[8..], &[9, 0, 0, 255, 10, 0, 0, 255]);
    }

    #[test]
    fn a_crop_past_the_edge_keeps_what_fits() {
        let picture = fmt_swtor::dds::Decoded::new(2, 2, vec![255; 2 * 2 * 4]);
        let cut = crop(
            &picture,
            Rect {
                x: 1.0,
                y: 1.0,
                width: 4.0,
                height: 4.0,
            },
        )
        .expect("one texel is inside");
        assert_eq!((cut.width, cut.height), (1, 1));
        assert!(
            crop(
                &picture,
                Rect {
                    x: 5.0,
                    y: 5.0,
                    width: 2.0,
                    height: 2.0
                }
            )
            .is_none()
        );
    }
}
