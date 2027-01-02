//! One movie's own parts, before [`super::Library`] links the movies together.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use bevy::math::{Affine2, Rect};
use swf::{PlaceObjectAction, Tag};

use super::super::types::{Blend, ColourChange, Filter, Pixels};
use super::script::{self, Op};
use super::{FieldDef, pixels_key};

/// The longest side of a picture in a movie.
const MAX_SIDE: u32 = 8192;

pub(super) struct RawMovie {
    /// The movie's bytes, for the pictures.
    data: Vec<u8>,
    pub(super) sprites: HashMap<u16, RawSprite>,
    pub(super) shapes: HashMap<u16, Arc<swf::Shape>>,
    pub(super) bitmaps: Bitmaps,
    pub(super) fields: HashMap<u16, RawField>,
    pub(super) fonts: HashMap<u16, RawFont>,
    pub(super) exports: HashMap<String, u16>,
    /// A local character id, with the movie and the name it comes from.
    pub(super) imports: HashMap<u16, (String, String)>,
    /// The movie's main timeline.
    pub(super) root: RawSprite,
}

pub(super) type Bitmaps = HashMap<u16, RawBitmap>;

/// Where a picture's packed pixels are in the movie.
#[derive(Debug, Clone, Copy)]
pub(super) struct RawBitmap {
    pub(super) width: u32,
    pub(super) height: u32,
    /// Whether the pixels have an alpha.
    alpha: bool,
    /// Whether the pixels are in the one format that the converter writes.
    known: bool,
    start: usize,
    length: usize,
}

pub(super) struct RawField {
    pub(super) def: FieldDef,
    pub(super) font: Option<u16>,
}

pub(super) struct RawFont {
    pub(super) name: String,
    pub(super) bold: bool,
}

#[derive(Default)]
pub(super) struct RawSprite {
    pub(super) frames: Vec<RawFrame>,
    pub(super) labels: HashMap<String, u16>,
    pub(super) grid: Option<Rect>,
    /// What the reader leaves out of this sprite.
    pub(super) notes: Vec<String>,
}

pub(super) struct RawFrame {
    pub(super) list: Arc<[RawPlacement]>,
    pub(super) script: Vec<Op>,
}

#[derive(Clone)]
pub(super) struct RawPlacement {
    pub(super) depth: u16,
    pub(super) placed_at: u16,
    pub(super) character: u16,
    pub(super) matrix: Affine2,
    pub(super) colour: ColourChange,
    pub(super) blend: Blend,
    pub(super) filters: Option<Arc<[Filter]>>,
    pub(super) mask_to: Option<u16>,
    pub(super) name: Option<Arc<str>>,
    pub(super) start: Option<Arc<str>>,
}

impl RawMovie {
    /// A picture's pixels, straight and not premultiplied.
    pub(super) fn pixels(&self, id: u16) -> Option<Pixels> {
        let bitmap = self.bitmaps.get(&id)?;
        if !bitmap.known || bitmap.width.max(bitmap.height) > MAX_SIDE {
            return None;
        }
        let packed = self.data.get(bitmap.start..)?.get(..bitmap.length)?;
        let length = bitmap.width as usize * bitmap.height as usize * 4;
        let argb =
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, length + 1024).ok()?;
        let mut rgba = Vec::with_capacity(length);
        for px in argb.get(..length)?.chunks_exact(4) {
            if !bitmap.alpha {
                rgba.extend_from_slice(&[px[1], px[2], px[3], 255]);
                continue;
            }
            let alpha = u32::from(px[0]);
            let straight = |c: u8| match alpha {
                0 => 0,
                alpha => ((u32::from(c) * 255 + alpha / 2) / alpha).min(255) as u8,
            };
            rgba.extend_from_slice(&[straight(px[1]), straight(px[2]), straight(px[3]), px[0]]);
        }
        Some(Pixels {
            key: pixels_key(),
            width: bitmap.width,
            height: bitmap.height,
            rgba,
        })
    }
}

type Text<'a> = &'a dyn Fn(&swf::SwfStr) -> String;

/// Read a movie's plain SWF bytes.
pub(super) fn read_movie(name: &str, bytes: &[u8]) -> Result<RawMovie, String> {
    let buffer = swf::decompress_swf(bytes).map_err(|e| e.to_string())?;
    let parsed = swf::parse_swf(&buffer).map_err(|e| e.to_string())?;
    let encoding = swf::SwfStr::encoding_for_version(parsed.header.version());
    let text = |s: &swf::SwfStr| s.to_string_lossy(encoding);
    let begin = buffer.data.as_ptr() as usize;
    let mut movie = RawMovie {
        data: Vec::new(),
        sprites: HashMap::new(),
        shapes: HashMap::new(),
        bitmaps: HashMap::new(),
        fields: HashMap::new(),
        fonts: HashMap::new(),
        exports: HashMap::new(),
        imports: HashMap::new(),
        root: read_timeline(&format!("{name} main timeline"), &parsed.tags, &text),
    };
    let mut grids = Vec::new();
    for tag in parsed.tags {
        match tag {
            Tag::DefineSprite(sprite) => {
                let title = format!("{name} sprite {}", sprite.id);
                let read = read_timeline(&title, &sprite.tags, &text);
                movie.sprites.insert(sprite.id, read);
            }
            Tag::DefineShape(shape) => {
                movie.shapes.insert(shape.id, Arc::new(*shape));
            }
            Tag::DefineBitsLossless(bitmap) => {
                let raw = RawBitmap {
                    width: u32::from(bitmap.width),
                    height: u32::from(bitmap.height),
                    alpha: bitmap.version == 2,
                    known: matches!(bitmap.format, swf::BitmapFormat::Rgb32),
                    start: (bitmap.data.as_ptr() as usize).wrapping_sub(begin),
                    length: bitmap.data.len(),
                };
                movie.bitmaps.insert(bitmap.id, raw);
            }
            Tag::DefineEditText(field) => {
                movie.fields.insert(field.id(), read_field(&field, &text));
            }
            Tag::DefineFont2(font) => {
                let raw = RawFont {
                    name: text(font.name).trim_end_matches('\0').to_string(),
                    bold: font.flags.contains(swf::FontFlag::IS_BOLD),
                };
                movie.fonts.insert(font.id, raw);
            }
            Tag::DefineScalingGrid { id, splitter_rect } => {
                grids.push((id, pixels_rect(&splitter_rect)));
            }
            Tag::ExportAssets(list) => {
                for export in list {
                    movie.exports.insert(text(export.name), export.id);
                }
            }
            Tag::ImportAssets { url, imports } | Tag::ImportAssets2 { url, imports } => {
                let from = super::stem(&text(url));
                for import in imports {
                    let source = (from.clone(), text(import.name));
                    movie.imports.insert(import.id, source);
                }
            }
            _ => {}
        }
    }
    for (id, grid) in grids {
        // Movies write a grid of one pixel at the corner for a clip that has
        // none.
        if let Some(sprite) = movie.sprites.get_mut(&id)
            && grid.width() > 0.0
            && grid.height() > 0.0
            && (grid.min.x.abs() > 0.0
                || grid.min.y.abs() > 0.0
                || grid.max.x > 1.0
                || grid.max.y > 1.0)
        {
            sprite.grid = Some(grid);
        }
    }
    movie.data = buffer.data;
    Ok(movie)
}

pub(super) fn pixels_rect(rect: &swf::Rectangle<swf::Twips>) -> Rect {
    if !rect.is_valid() {
        return Rect::default();
    }
    Rect::new(
        rect.x_min.to_pixels() as f32,
        rect.y_min.to_pixels() as f32,
        rect.x_max.to_pixels() as f32,
        rect.y_max.to_pixels() as f32,
    )
}

pub(super) fn affine(matrix: &swf::Matrix) -> Affine2 {
    Affine2::from_cols_array(&[
        matrix.a.to_f32(),
        matrix.b.to_f32(),
        matrix.c.to_f32(),
        matrix.d.to_f32(),
        matrix.tx.to_pixels() as f32,
        matrix.ty.to_pixels() as f32,
    ])
}

pub(super) fn colour(colour: &swf::Color) -> [f32; 4] {
    [colour.r, colour.g, colour.b, colour.a].map(|c| f32::from(c) / 255.0)
}

fn read_field(field: &swf::EditText<'_>, text: Text<'_>) -> RawField {
    let layout = field.layout();
    let length = |value: Option<swf::Twips>| value.map_or(0.0, |v| v.to_pixels() as f32);
    let colour = field.color().unwrap_or(swf::Color::BLACK);
    let words = field.initial_text().map(text).unwrap_or_default();
    RawField {
        font: field.font_id(),
        def: FieldDef {
            bounds: pixels_rect(field.bounds()),
            bold: false,
            size: field.height().map_or(12.0, |size| size.to_pixels() as f32),
            colour: [colour.r, colour.g, colour.b, colour.a],
            align: layout.map_or(swf::TextAlign::Left, |l| l.align),
            margins: [
                length(layout.map(|l| l.left_margin)),
                length(layout.map(|l| l.right_margin)),
            ],
            indent: length(layout.map(|l| l.indent)),
            leading: length(layout.map(|l| l.leading)),
            html: field.is_html(),
            multiline: field.is_multiline(),
            wrap: field.is_word_wrap(),
            auto_size: field.is_auto_size(),
            letter_spacing: letter_spacing(&words),
            text: words,
        },
    }
}

/// The space after letters that a field's markup asks for.
fn letter_spacing(markup: &str) -> f32 {
    markup
        .split_once("letterSpacing=\"")
        .and_then(|(_, rest)| rest.split('"').next())
        .and_then(|value| value.parse().ok())
        .filter(|value: &f32| value.is_finite())
        .unwrap_or(0.0)
}

/// Play a list of tags once, and keep what each frame shows.
fn read_timeline(title: &str, tags: &[Tag<'_>], text: Text<'_>) -> RawSprite {
    let mut sprite = RawSprite::default();
    let mut list: BTreeMap<u16, RawPlacement> = BTreeMap::new();
    let mut shown: Arc<[RawPlacement]> = Arc::new([]);
    let mut changed = false;
    let mut script = Vec::new();
    for tag in tags {
        let at = sprite.frames.len() as u16;
        match tag {
            Tag::ShowFrame => {
                if changed {
                    shown = list.values().cloned().collect();
                    changed = false;
                }
                sprite.frames.push(RawFrame {
                    list: shown.clone(),
                    script: std::mem::take(&mut script),
                });
            }
            Tag::FrameLabel(label) => {
                let label = text(label.label).to_ascii_lowercase();
                sprite.labels.entry(label).or_insert(at);
            }
            Tag::DoAction(code) => {
                let (ops, notes) = script::compile(code, text);
                script.extend(ops);
                let notes = notes
                    .into_iter()
                    .map(|n| format!("{title} frame {}: {n}", at + 1));
                sprite.notes.extend(notes);
            }
            Tag::RemoveObject(remove) => {
                changed |= list.remove(&remove.depth).is_some();
            }
            Tag::PlaceObject(place) => {
                changed = true;
                let notes = &mut sprite.notes;
                let note = &mut |n: String| notes.push(format!("{title} frame {}: {n}", at + 1));
                read_place(place, at, &mut list, text, note);
            }
            _ => {}
        }
    }
    sprite
}

fn read_place(
    place: &swf::PlaceObject<'_>,
    frame: u16,
    list: &mut BTreeMap<u16, RawPlacement>,
    text: Text<'_>,
    note: &mut dyn FnMut(String),
) {
    match place.action {
        PlaceObjectAction::Place(character) => {
            if list.contains_key(&place.depth) {
                // Flash ignores a second clip at a depth that is in use.
                return;
            }
            let fresh = RawPlacement {
                depth: place.depth,
                placed_at: frame,
                character,
                matrix: Affine2::IDENTITY,
                colour: ColourChange::NONE,
                blend: Blend::Normal,
                filters: None,
                mask_to: None,
                name: None,
                start: None,
            };
            list.insert(place.depth, fresh);
        }
        PlaceObjectAction::Replace(character) => {
            if let Some(entry) = list.get_mut(&place.depth) {
                entry.character = character;
                entry.placed_at = frame;
            }
        }
        PlaceObjectAction::Modify | PlaceObjectAction::None => {}
    }
    let Some(entry) = list.get_mut(&place.depth) else {
        return;
    };
    if let Some(matrix) = &place.matrix {
        entry.matrix = affine(matrix);
    }
    if let Some(colour) = &place.color_transform {
        entry.colour = ColourChange {
            mul: colour.mult_rgba_normalized(),
            add: colour.add_rgba_normalized(),
        };
    }
    if let Some(name) = place.name {
        entry.name = Some(text(name).into());
    }
    if let Some(depth) = place.clip_depth {
        entry.mask_to = Some(depth);
    }
    if let Some(mode) = place.blend_mode {
        entry.blend = match mode {
            swf::BlendMode::Normal | swf::BlendMode::Layer => Blend::Normal,
            swf::BlendMode::Add => Blend::Add,
            swf::BlendMode::Multiply => Blend::Multiply,
            swf::BlendMode::Darken => Blend::Darken,
            swf::BlendMode::Lighten => Blend::Lighten,
            other => {
                note(format!("blend mode {other}, drawn as normal"));
                Blend::Normal
            }
        };
    }
    if let Some(filters) = &place.filters {
        let read: Vec<Filter> = filters
            .iter()
            .filter_map(|f| read_filter(f, note))
            .collect();
        entry.filters = (!read.is_empty()).then(|| read.into());
    }
    if place.is_visible == Some(false) {
        note("a hidden clip, drawn".into());
    }
    if let Some(actions) = &place.clip_actions {
        for record in &actions.records {
            if record.events == swf::ClipEventFlag::CONSTRUCT {
                entry.start = script::start_frame(record.action_data, text);
            } else {
                note(format!("a clip event {:?}", record.events));
            }
        }
    }
}

/// A filter, or nothing for one that changes nothing.
fn read_filter(filter: &swf::Filter, note: &mut dyn FnMut(String)) -> Option<Filter> {
    use bevy::math::Vec2;
    match filter {
        swf::Filter::BlurFilter(blur) => (!blur.impotent()).then(|| Filter::Blur {
            blur: Vec2::new(blur.blur_x.to_f32(), blur.blur_y.to_f32()),
            passes: blur.num_passes(),
        }),
        swf::Filter::DropShadowFilter(shadow) => {
            if shadow.is_inner() || shadow.is_knockout() || shadow.hide_object() {
                note("a shadow inside or without its clip, drawn outside".into());
            }
            Some(Filter::Shadow {
                colour: colour(&shadow.color),
                blur: Vec2::new(shadow.blur_x.to_f32(), shadow.blur_y.to_f32()),
                angle: shadow.angle.to_f32(),
                distance: shadow.distance.to_f32(),
                strength: shadow.strength.to_f32(),
                passes: shadow.num_passes(),
            })
        }
        swf::Filter::GlowFilter(glow) => {
            if glow.is_inner() || glow.is_knockout() {
                note("a glow inside or without its clip, drawn outside".into());
            }
            Some(Filter::Shadow {
                colour: colour(&glow.color),
                blur: Vec2::new(glow.blur_x.to_f32(), glow.blur_y.to_f32()),
                angle: 0.0,
                distance: 0.0,
                strength: glow.strength.to_f32(),
                passes: glow.num_passes(),
            })
        }
        swf::Filter::ColorMatrixFilter(colours) => {
            (!colours.impotent()).then_some(Filter::Colours(colours.matrix))
        }
        _ => {
            note("a filter of another kind".into());
            None
        }
    }
}
