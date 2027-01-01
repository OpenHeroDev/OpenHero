use crate::context::RenderContext;
use crate::drawing::Drawing;
use crate::font::FontAtlasGlyph;
use crate::font::small_text::{Heights, Pictures, Place};
use ruffle_render::backend::null::NullBitmapSource;
use ruffle_render::backend::{RenderBackend, ShapeHandle};
use ruffle_render::matrix::Matrix;
use ruffle_render::transform::Transform;
use std::cell::{Ref, RefCell};
use swf::{Point, Twips};

#[derive(Debug, Clone)]
enum SwfGlyphOrShape {
    Glyph(swf::Glyph),
    Shape {
        shape: swf::Shape,
        // Handle to registered shape, loaded lazily on first render of this glyph.
        handle: Option<ShapeHandle>,
        // OpenHero patch: what small text is drawn with.
        pictures: Pictures,
    },
    Poisoned,
}

impl SwfGlyphOrShape {
    fn shape(&mut self) -> (&mut swf::Shape, &mut Option<ShapeHandle>, &mut Pictures) {
        if let Self::Glyph(_) = self
            && let Self::Glyph(glyph) = core::mem::replace(self, Self::Poisoned)
        {
            *self = Self::Shape {
                shape: ruffle_render::shape_utils::swf_glyph_to_shape(glyph),
                handle: None,
                pictures: Pictures::default(),
            };
        }

        match self {
            SwfGlyphOrShape::Shape {
                shape,
                handle,
                pictures,
            } => (shape, handle, pictures),
            _ => unreachable!(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum GlyphRenderData {
    Shape(ShapeHandle),
    AtlasGlyph(FontAtlasGlyph),
}

impl GlyphRenderData {
    pub fn from_shape(shape_handle: ShapeHandle) -> Self {
        Self::Shape(shape_handle)
    }

    pub fn from_atlas(atlas_glyph: FontAtlasGlyph) -> Self {
        Self::AtlasGlyph(atlas_glyph)
    }
}

#[derive(Debug, Clone)]
enum GlyphShape {
    Swf(Box<RefCell<SwfGlyphOrShape>>),
    Drawing(Box<Drawing>),
    AtlasGlyph(FontAtlasGlyph),
    None,
}

impl GlyphShape {
    pub fn hit_test(&self, point: Point<Twips>, local_matrix: &Matrix) -> bool {
        match self {
            GlyphShape::Swf(glyph) => {
                let mut glyph = glyph.borrow_mut();
                let (shape, _, _) = glyph.shape();
                shape.shape_bounds.contains(point)
                    && ruffle_render::shape_utils::shape_hit_test(shape, point, local_matrix)
            }
            GlyphShape::Drawing(drawing) => drawing.hit_test(point, local_matrix),
            GlyphShape::AtlasGlyph(_) => {
                // TODO Implement this.
                true
            }
            GlyphShape::None => false,
        }
    }

    pub fn register(&self, renderer: &mut dyn RenderBackend) -> Option<GlyphRenderData> {
        match self {
            GlyphShape::Swf(glyph) => {
                let mut glyph = glyph.borrow_mut();
                let (shape, handle, _) = glyph.shape();
                handle.get_or_insert_with(|| {
                    renderer.register_shape((&*shape).into(), &NullBitmapSource)
                });
                handle.clone().map(GlyphRenderData::from_shape)
            }
            GlyphShape::Drawing(drawing) => drawing
                .register_or_replace(renderer)
                .map(GlyphRenderData::from_shape),
            GlyphShape::AtlasGlyph(atlas_glyph) => atlas_glyph
                .atlas_handle(renderer)
                .as_ref()
                .map(|_| GlyphRenderData::from_atlas(atlas_glyph.clone())),
            GlyphShape::None => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Glyph {
    shape: GlyphShape,
    advance: Twips,

    // The character this glyph represents.
    character: char,

    // OpenHero patch: how high its font's letters are, for small text.
    heights: Heights,
}

impl Glyph {
    /// Tells the glyph how high the letters of its font are.
    pub fn with_heights(mut self, heights: Heights) -> Self {
        self.heights = heights;
        self
    }

    /// Returns an empty glyph with zero advance.
    pub fn empty(character: char) -> Self {
        Self {
            shape: GlyphShape::None,
            advance: Twips::ZERO,
            character,
            heights: Heights::default(),
        }
    }

    pub fn whitespace(character: char, advance: Twips) -> Self {
        Self {
            shape: GlyphShape::None,
            advance,
            character,
            heights: Heights::default(),
        }
    }

    pub fn from_drawing(character: char, advance: Twips, drawing: Drawing) -> Self {
        Self {
            shape: GlyphShape::Drawing(Box::new(drawing)),
            advance,
            character,
            heights: Heights::default(),
        }
    }

    pub fn from_swf(character: char, swf_glyph: swf::Glyph) -> Self {
        Self {
            advance: Twips::new(swf_glyph.advance.into()),
            shape: GlyphShape::Swf(Box::new(RefCell::new(SwfGlyphOrShape::Glyph(swf_glyph)))),
            character,
            heights: Heights::default(),
        }
    }

    pub fn from_atlas(character: char, atlas_glyph: FontAtlasGlyph, advance: Twips) -> Self {
        Self {
            shape: GlyphShape::AtlasGlyph(atlas_glyph),
            advance,
            character,
            heights: Heights::default(),
        }
    }

    pub fn glyph_render_data(&self, renderer: &mut dyn RenderBackend) -> Option<GlyphRenderData> {
        self.shape.register(renderer)
    }

    pub fn hit_test(&self, point: Point<Twips>, local_matrix: &Matrix) -> bool {
        self.shape.hit_test(point, local_matrix)
    }

    pub fn advance(&self) -> Twips {
        self.advance
    }

    pub fn character(&self) -> char {
        self.character
    }

    pub fn as_ref(&self) -> GlyphRef<'_> {
        GlyphRef::Direct(self)
    }

    pub fn rendered_at_baseline(&self) -> bool {
        match self.shape {
            GlyphShape::Swf(_) => true,
            GlyphShape::Drawing(_) => true,
            GlyphShape::AtlasGlyph(_) => false,
            GlyphShape::None => false,
        }
    }

    pub fn renderable(&self, context: &mut RenderContext) -> bool {
        // A shape can always be drawn. It is not made ready before it is: small
        // text does without it (OpenHero patch).
        matches!(self.shape, GlyphShape::Swf(_))
            || self.glyph_render_data(context.renderer).is_some()
    }

    /// OpenHero patch: draws a small letter from a picture of it. Answers
    /// whether it did.
    fn render_small(&self, context: &mut RenderContext) -> bool {
        use ruffle_render::commands::CommandHandler;

        let GlyphShape::Swf(glyph) = &self.shape else {
            return false;
        };
        // A mask is cut out along the shape.
        if context.commands.drawing_mask() {
            return false;
        }
        let transform = context.transform_stack.transform();
        let Some(place) = Place::of(&transform) else {
            return false;
        };
        let mut glyph = glyph.borrow_mut();
        let (shape, _, pictures) = glyph.shape();
        let text = context.library.small_text();
        let Some((picture, [x, y])) = pictures.at(shape, self.heights, place, text) else {
            return false;
        };
        // A frame's new letters go to the renderer together, at its end. What
        // is drawn to a bitmap is drawn at once.
        let handle = if context.is_offscreen {
            picture.atlas_handle(context.renderer)
        } else {
            picture.atlas_handle_before_update(context.renderer)
        };
        let Some(handle) = handle else {
            return false;
        };
        context.commands.render_bitmap(
            handle,
            Transform {
                matrix: Matrix::translate(Twips::from_pixels_i32(x), Twips::from_pixels_i32(y)),
                ..transform
            },
            false,
            ruffle_render::bitmap::PixelSnapping::Never,
            picture.atlas_region(),
        );
        true
    }

    pub fn render(&self, context: &mut RenderContext) {
        use ruffle_render::commands::CommandHandler;

        if self.render_small(context) {
            return;
        }
        let Some(render_data) = self.glyph_render_data(context.renderer) else {
            return;
        };

        match render_data {
            GlyphRenderData::Shape(shape_handle) => {
                context
                    .commands
                    .render_shape(shape_handle, context.transform_stack.transform());
            }
            GlyphRenderData::AtlasGlyph(atlas_glyph) => {
                let handle = atlas_glyph.atlas_handle(context.renderer);
                let Some(handle) = handle else {
                    return;
                };

                context.transform_stack.push(&Transform {
                    matrix: Matrix::translate(atlas_glyph.tx(), atlas_glyph.ty()),
                    ..Default::default()
                });

                context.commands.render_bitmap(
                    handle,
                    context.transform_stack.transform(),
                    true,
                    ruffle_render::bitmap::PixelSnapping::Auto,
                    atlas_glyph.atlas_region(),
                );

                context.transform_stack.pop();
            }
        }
    }
}

pub enum GlyphRef<'a> {
    Direct(&'a Glyph),
    Ref(Ref<'a, Glyph>),
}

impl std::ops::Deref for GlyphRef<'_> {
    type Target = Glyph;

    fn deref(&self) -> &Self::Target {
        match self {
            GlyphRef::Direct(r) => r,
            GlyphRef::Ref(r) => r.deref(),
        }
    }
}
