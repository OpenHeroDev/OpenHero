//! Draws the galaxy map's [`DrawList`] with the graphics card.
//!
//! [`MapSurface`] is what the window wants to show. The list is drawn into one
//! texture of the window's size, and one interface node shows that texture.
//! The list is only drawn again when its revision or the size changes. A map
//! that stands still costs one textured rectangle per frame.
//!
//! Drawing has two halves. [`Planner`] turns the list into a [`Plan`] on the
//! processor: which textures are needed, and which triangles go into which one
//! in which order. [`Painter`] holds everything on the graphics card and
//! carries the plan out. The plan has no handles of the graphics card, so the
//! tests can read it.
//!
//! The shared controls of OpenHero's other windows use the same code for their
//! sheet of pictures. Each [`SheetPicture`] is drawn once, and nothing of it
//! stays here afterwards.
//!
//! All blending is done on sRGB values, as Flash does it. Colours are
//! premultiplied with their alpha in every texture.

use std::collections::HashMap;
use std::num::NonZero;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilitySystems;
use bevy::image::ImageSampler;
use bevy::math::{Affine2, IVec2, Rect, URect, UVec2, Vec2};
use bevy::mesh::VertexBufferLayout;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer_sized};
use bevy::render::render_resource::{
    AddressMode, AsBindGroup, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor,
    BindGroupLayoutEntries, BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer,
    BufferBinding, BufferDescriptor, BufferUsages, CachedRenderPipelineId, ColorTargetState,
    ColorWrites, CommandEncoder, CommandEncoderDescriptor, CompareFunction, DepthStencilState,
    Extent3d, FilterMode, FragmentState, IndexFormat, LoadOp, MipmapFilterMode, MultisampleState,
    Operations, PipelineCache, RenderPassColorAttachment, RenderPassDepthStencilAttachment,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderStages, StencilFaceState, StencilOperation, StencilState, StoreOp,
    TexelCopyBufferLayout, Texture, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, VertexFormat,
    VertexState, VertexStepMode,
};
use bevy::render::renderer::{
    PendingCommandBuffers, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue,
};
use bevy::render::texture::GpuImage;
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, RenderApp};
use bevy::shader::ShaderRef;
use bevy::ui::UiSystems;

use super::movie::{Library, Paint, PictureId, ShapeMesh};
use super::text;
use super::types::{Blend, ColourChange, DrawList, DrawOp, Filter, Pixels, ShapeId};

/// The format of every colour texture here.
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
const STENCIL: TextureFormat = TextureFormat::Stencil8;
/// The format of a [`SheetPicture`], which ordinary interface nodes show.
const SHEET_FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;
/// How many samples of a pixel smooth the edges of the shapes.
const SAMPLES: u32 = 4;
/// How long the textures stay after the map closes.
const LINGER: Duration = Duration::from_secs(3);
/// How long a picture stays that is no longer drawn.
const UNUSED: Duration = Duration::from_secs(5);
/// The sides of a layer's texture are multiples of this. Layers whose size
/// changes a little then keep using the same textures.
const LAYER_STEP: u32 = 64;
/// Numbers for one pass, as the shader's `Params` has them.
const PARAMS: usize = 24;
/// The space of one set of these numbers in their buffer. Graphics cards ask
/// for at most this.
const PARAMS_STRIDE: usize = 256;
/// Below this size a picture is not drawn from smaller copies of itself.
const SMALLEST_MIPPED: u32 = 64;
/// A picture that is drawn smaller than this share of its size uses smaller
/// copies of itself.
const MIPPED_BELOW: f32 = 0.75;
/// Moves the choice between the smaller copies towards the larger one, which
/// keeps small pictures from looking soft.
const MIP_BIAS: f32 = -0.5;

/// Draws [`MapSurface`] on the screen.
pub(crate) struct MapRenderPlugin;

impl Plugin for MapRenderPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "map.wgsl");
        bevy::asset::embedded_asset!(app, "map_present.wgsl");
        let shader: Handle<Shader> = bevy::asset::load_embedded_asset!(&*app, "map.wgsl");
        app.add_plugins(UiMaterialPlugin::<MapMaterial>::default())
            .init_resource::<MapSurface>()
            .init_resource::<MapImage>()
            .init_resource::<SheetSurface>()
            .add_systems(
                PostUpdate,
                present
                    .before(UiSystems::Prepare)
                    .before(VisibilitySystems::VisibilityPropagate)
                    // A new texture then reaches the screen in this frame.
                    .before(bevy::asset::AssetEventSystems),
            );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(Wanted {
                shader,
                ..Default::default()
            })
            .init_gpu_resource::<Painter>()
            .init_resource::<WantedSheets>()
            .add_systems(ExtractSchedule, (extract, extract_sheets))
            .add_systems(
                RenderGraph,
                // The cameras draw in `Render`, and the last one draws the
                // interface that shows the map.
                (draw_map, draw_sheets)
                    .chain()
                    .after(RenderGraphSystems::Begin)
                    .before(RenderGraphSystems::Render),
            );
    }
}

/// What the map's window shows.
#[derive(Resource, Default)]
pub(crate) struct MapSurface {
    /// The movies. The list's shapes come from here.
    pub(crate) library: Option<Arc<Library>>,
    pub(crate) list: Arc<DrawList>,
    /// The window's size in physical pixels.
    pub(crate) size: UVec2,
    pub(crate) shown: bool,
}

/// A picture that is drawn once, for the shared controls.
pub(crate) struct SheetPicture {
    /// The movies. The list's shapes come from here.
    pub(crate) library: Arc<Library>,
    pub(crate) list: DrawList,
    /// The texture from [`sheet_image`]. Its size is the picture's.
    pub(crate) image: Handle<Image>,
    /// Set once the graphics card has the picture.
    pub(crate) drawn: AtomicBool,
}

/// The sheets that still have to be drawn. Whoever adds one takes it away again
/// after it is drawn, and that frees its movies.
#[derive(Resource, Default)]
pub(crate) struct SheetSurface(pub(crate) Vec<Arc<SheetPicture>>);

/// An empty texture for a [`SheetPicture`]. Its pixels are straight sRGB, so an
/// `ImageNode` can show it.
pub(crate) fn sheet_image(size: UVec2) -> Image {
    let mut image = Image::new_uninit(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        SHEET_FORMAT,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.label = Some("interface sheet");
    image.texture_descriptor.usage |= TextureUsages::RENDER_ATTACHMENT;
    image.sampler = ImageSampler::linear();
    image
}

/// Shows the finished picture of the map.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub(crate) struct MapMaterial {
    #[texture(0)]
    #[sampler(1)]
    texture: Handle<Image>,
}

impl UiMaterial for MapMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://openhero/flash/galaxy_map/map_present.wgsl".into()
    }

    fn specialize(descriptor: &mut RenderPipelineDescriptor, _key: UiMaterialKey<Self>) {
        if let Some(fragment) = descriptor.fragment.as_mut()
            && let Some(Some(target)) = fragment.targets.first_mut()
        {
            target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        }
    }
}

/// The texture the map is drawn into, and the node that shows it.
#[derive(Resource, Default)]
struct MapImage {
    image: Option<Handle<Image>>,
    size: UVec2,
    node: Option<Entity>,
    hidden_at: Option<Instant>,
    /// Counts the pictures of the map that were drawn.
    drawn: Arc<AtomicU64>,
}

/// Show or hide the map's node, and give it a texture of the right size.
fn present(
    mut commands: Commands,
    surface: Res<MapSurface>,
    mut held: ResMut<MapImage>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<MapMaterial>>,
) {
    if !surface.shown || surface.size.min_element() == 0 {
        if let Some(node) = held.node.take() {
            commands.entity(node).despawn();
        }
        if held.image.is_some() {
            let hidden_at = *held.hidden_at.get_or_insert_with(Instant::now);
            if hidden_at.elapsed() > LINGER {
                held.image = None;
            }
        }
        return;
    }
    held.hidden_at = None;
    let fresh = held.image.is_none() || held.size != surface.size;
    if fresh {
        held.size = surface.size;
        held.image = Some(images.add(target_image(surface.size)));
    }
    let Some(texture) = held.image.clone() else {
        return;
    };
    match held.node {
        Some(node) if fresh => {
            commands
                .entity(node)
                .insert(MaterialNode(materials.add(MapMaterial { texture })));
        }
        Some(_) => {}
        None => {
            let node = commands.spawn((
                Name::new("Galaxy map"),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                MaterialNode(materials.add(MapMaterial { texture })),
                // Just above the Flash HUD and below the viewer's own windows.
                GlobalZIndex(-1),
                ZIndex(-1),
            ));
            held.node = Some(node.id());
        }
    }
}

/// An empty texture that only the graphics card fills.
fn target_image(size: UVec2) -> Image {
    let size = Extent3d {
        width: size.x,
        height: size.y,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new_uninit(
        size,
        TextureDimension::D2,
        FORMAT,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.label = Some("galaxy map");
    image.texture_descriptor.usage |= TextureUsages::RENDER_ATTACHMENT;
    image.sampler = ImageSampler::linear();
    image
}

// --- Triangles ------------------------------------------------------------

/// The bytes of a corner: its place, its place in the paint, its colour and
/// the kind of its paint.
const VERTEX_BYTES: usize = 24;
/// The bytes of an instance: its transform and its colour change.
const INSTANCE_BYTES: usize = 56;

// The kinds of paint, as `map.wgsl` has them.
const KIND_FLAT: u32 = 0;
const KIND_PICTURE: u32 = 1;
const KIND_LINEAR: u32 = 2;
const KIND_RADIAL: u32 = 3;

/// The two triangles of the unit square come first.
const QUAD: Range<u32> = 0..6;

/// The texture that triangles read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    /// None. The triangles have only the colours of their corners.
    White,
    Picture {
        key: u64,
        /// Whether smaller copies of the picture are used.
        mips: bool,
        smooth: bool,
        repeat: bool,
    },
    /// One of the plan's textures.
    Layer(usize),
}

/// Triangles of a shape that are drawn at once.
#[derive(Debug, Clone)]
struct Part {
    indices: Range<u32>,
    source: Source,
    pixels: Option<Arc<Pixels>>,
    bounds: Rect,
}

/// The triangles of every shape that was drawn so far, as the graphics card
/// reads them.
struct Geometry {
    vertices: Vec<u8>,
    indices: Vec<u8>,
    shapes: HashMap<ShapeId, Arc<[Part]>>,
}

impl Default for Geometry {
    fn default() -> Self {
        let mut geometry = Self {
            vertices: Vec::new(),
            indices: Vec::new(),
            shapes: HashMap::new(),
        };
        for corner in [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y] {
            geometry.vertex(corner, corner, [1.0; 4], KIND_PICTURE);
        }
        geometry.triangles(0, &[0, 1, 2, 0, 2, 3]);
        geometry
    }
}

impl Geometry {
    fn vertex(&mut self, at: Vec2, uv: Vec2, colour: [f32; 4], kind: u32) {
        for value in [at.x, at.y, uv.x, uv.y] {
            self.vertices.extend(value.to_le_bytes());
        }
        let colour = colour.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8);
        self.vertices.extend(colour);
        self.vertices.extend(kind.to_le_bytes());
    }

    fn triangles(&mut self, first: u32, indices: &[u32]) {
        for index in indices {
            self.indices.extend((first + index).to_le_bytes());
        }
    }

    /// Add a shape's triangles. Neighbours that can share a texture become one
    /// part.
    fn add(
        &mut self,
        id: ShapeId,
        mesh: &ShapeMesh,
        picture: &dyn Fn(PictureId) -> Arc<Pixels>,
    ) -> Arc<[Part]> {
        let mut parts: Vec<Part> = Vec::new();
        for draw in &mesh.draws {
            let (kind, to_uv, paint) = match &draw.paint {
                Paint::Flat => (KIND_FLAT, Affine2::IDENTITY, None),
                Paint::Picture {
                    picture: id,
                    to_uv,
                    smooth,
                    repeat,
                } => {
                    let pixels = picture(*id);
                    let large = pixels.width.max(pixels.height) >= SMALLEST_MIPPED;
                    let source = Source::Picture {
                        key: pixels.key,
                        mips: *smooth && large,
                        smooth: *smooth,
                        repeat: *repeat,
                    };
                    (KIND_PICTURE, *to_uv, Some((source, pixels)))
                }
                Paint::Gradient {
                    radial,
                    to_unit,
                    ramp,
                } => {
                    let kind = if *radial { KIND_RADIAL } else { KIND_LINEAR };
                    let source = Source::Picture {
                        key: ramp.key,
                        mips: false,
                        smooth: true,
                        repeat: false,
                    };
                    (kind, *to_unit, Some((source, ramp.clone())))
                }
            };
            let Some(bounds) = draw
                .vertices
                .iter()
                .map(|vertex| Vec2::from(vertex.at))
                .map(|at| Rect { min: at, max: at })
                .reduce(|a, b| a.union(b))
            else {
                continue;
            };
            let first = (self.vertices.len() / VERTEX_BYTES) as u32;
            for vertex in &draw.vertices {
                let at = Vec2::from(vertex.at);
                let colour = if kind == KIND_FLAT {
                    vertex.colour
                } else {
                    [1.0; 4]
                };
                self.vertex(at, to_uv.transform_point2(at), colour, kind);
            }
            let start = (self.indices.len() / 4) as u32;
            self.triangles(first, &draw.indices);
            let end = (self.indices.len() / 4) as u32;
            let (source, pixels) = match paint {
                Some((source, pixels)) => (source, Some(pixels)),
                None => (Source::White, None),
            };
            // Flat triangles do not care which texture is bound.
            match parts.last_mut() {
                Some(last)
                    if last.source == source
                        || last.source == Source::White
                        || source == Source::White =>
                {
                    last.indices.end = end;
                    last.bounds = last.bounds.union(bounds);
                    if last.source == Source::White {
                        last.source = source;
                        last.pixels = pixels;
                    }
                }
                _ => parts.push(Part {
                    indices: start..end,
                    source,
                    pixels,
                    bounds,
                }),
            }
        }
        let parts: Arc<[Part]> = parts.into();
        self.shapes.insert(id, parts.clone());
        parts
    }
}

// --- The plan -------------------------------------------------------------

/// How triangles reach their target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Pipe {
    Normal,
    Add,
    Multiply,
    Darken,
    Lighten,
    /// Shapes a mask in the stencil buffer.
    Mask,
    /// Takes a mask away again.
    Unmask,
}

impl Pipe {
    const ALL: [Self; 7] = [
        Self::Normal,
        Self::Add,
        Self::Multiply,
        Self::Darken,
        Self::Lighten,
        Self::Mask,
        Self::Unmask,
    ];

    /// Whether the blend needs to read what is below it. The graphics card
    /// cannot do these blends by itself.
    fn reads_below(self) -> bool {
        matches!(self, Self::Multiply | Self::Darken | Self::Lighten)
    }

    fn is_mask(self) -> bool {
        matches!(self, Self::Mask | Self::Unmask)
    }
}

impl From<Blend> for Pipe {
    fn from(blend: Blend) -> Self {
        match blend {
            Blend::Normal => Self::Normal,
            Blend::Add => Self::Add,
            Blend::Multiply => Self::Multiply,
            Blend::Darken => Self::Darken,
            Blend::Lighten => Self::Lighten,
        }
    }
}

/// A pass over a whole texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Pass {
    Blur,
    Shadow,
    Colours,
    /// Copies a picture to half its size.
    Copy,
    /// Writes a finished sheet with colours that are not multiplied by their
    /// alpha.
    Straight,
}

impl Pass {
    const ALL: [Self; 5] = [
        Self::Blur,
        Self::Shadow,
        Self::Colours,
        Self::Copy,
        Self::Straight,
    ];

    /// The format of the texture that the pass writes.
    fn format(self) -> TextureFormat {
        match self {
            Self::Straight => SHEET_FORMAT,
            _ => FORMAT,
        }
    }
}

/// One draw call.
#[derive(Debug, Clone, PartialEq)]
struct Batch {
    pipe: Pipe,
    source: Source,
    /// What is below, for the blends that read it.
    below: Option<usize>,
    /// How many masks a pixel has to be inside of.
    level: u32,
    /// The only part of the target that it may change.
    cut: Option<URect>,
    indices: Range<u32>,
    instances: Range<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Use {
    /// Colours with several samples for each pixel.
    Samples,
    Stencil,
    /// Colours with one sample for each pixel.
    Plain,
}

/// A texture that the plan needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Spec {
    kind: Use,
    size: UVec2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resolve {
    /// The finished picture.
    Window,
    Texture(usize),
}

/// One render pass. Textures and sets of numbers are places in the plan.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    Draw {
        colour: usize,
        stencil: Option<usize>,
        /// Whether the target starts empty.
        clear: bool,
        /// Whether a later pass goes on with this target.
        keep: bool,
        resolve: Resolve,
        batches: Range<usize>,
        params: usize,
    },
    Filter {
        pass: Pass,
        first: usize,
        second: Option<usize>,
        into: usize,
        params: usize,
    },
}

/// Everything the graphics card has to do for one picture of the map.
#[derive(Default)]
struct Plan {
    steps: Vec<Step>,
    batches: Vec<Batch>,
    instances: Vec<u8>,
    params: Vec<[f32; PARAMS]>,
    textures: Vec<Spec>,
    /// The pictures that the batches read, by their key and whether smaller
    /// copies are needed.
    pictures: HashMap<(u64, bool), Arc<Pixels>>,
}

impl Plan {
    /// The textures that a step reads and writes.
    fn textures_of(&self, step: &Step) -> Vec<usize> {
        match step {
            Step::Draw {
                colour,
                stencil,
                resolve,
                batches,
                ..
            } => {
                let mut used = vec![*colour];
                used.extend(*stencil);
                if let Resolve::Texture(texture) = resolve {
                    used.push(*texture);
                }
                for batch in &self.batches[batches.clone()] {
                    used.extend(batch.below);
                    if let Source::Layer(texture) = batch.source {
                        used.push(texture);
                    }
                }
                used
            }
            Step::Filter {
                first,
                second,
                into,
                ..
            } => [Some(*first), *second, Some(*into)]
                .into_iter()
                .flatten()
                .collect(),
        }
    }

    /// Let textures take turns. Returns the place of each texture in a shorter
    /// list, and that list. Two textures of the same kind and size share a
    /// place when the last use of one is before the first use of the other.
    fn share(&self) -> (Vec<usize>, Vec<Spec>) {
        let uses: Vec<Vec<usize>> = self
            .steps
            .iter()
            .map(|step| self.textures_of(step))
            .collect();
        let mut last = vec![0; self.textures.len()];
        for (at, used) in uses.iter().enumerate() {
            for texture in used {
                last[*texture] = at;
            }
        }
        let mut places: Vec<Option<usize>> = vec![None; self.textures.len()];
        let mut made: Vec<Spec> = Vec::new();
        let mut free: Vec<usize> = Vec::new();
        for (at, used) in uses.iter().enumerate() {
            for texture in used {
                if places[*texture].is_some() {
                    continue;
                }
                let spec = self.textures[*texture];
                let found = free.iter().position(|place| made[*place] == spec);
                places[*texture] = Some(match found {
                    Some(found) => free.swap_remove(found),
                    None => {
                        made.push(spec);
                        made.len() - 1
                    }
                });
            }
            for texture in used {
                if last[*texture] == at
                    && let Some(place) = places[*texture]
                    && !free.contains(&place)
                {
                    free.push(place);
                }
            }
        }
        let places = places.into_iter().map(Option::unwrap_or_default).collect();
        (places, made)
    }
}

/// What a canvas does with the shapes of a mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mask {
    /// Shapes go into the mask.
    Shaping,
    /// Shapes show inside the mask.
    Showing,
    /// A mask inside a mask's own shape. Its shapes are left out, and what it
    /// would show shapes the outer mask in full.
    Ignored { shaping: bool },
}

/// A target that is being drawn.
struct Canvas {
    /// The window's pixel at its corner.
    min: IVec2,
    size: UVec2,
    colour: usize,
    stencil: Option<usize>,
    params: usize,
    /// Whether an earlier pass already drew into it.
    started: bool,
    /// Whether anything but masks was drawn into it.
    painted: bool,
    pending: Vec<Batch>,
    masks: Vec<Mask>,
    level: u32,
    cut: Option<URect>,
    /// A copy of what was drawn, and where it is out of date.
    copy: Option<usize>,
    dirty: Option<Rect>,
}

impl Canvas {
    fn area(&self) -> Rect {
        let min = self.min.as_vec2();
        Rect {
            min,
            max: min + self.size.as_vec2(),
        }
    }

    fn shaping(&self) -> bool {
        self.masks.contains(&Mask::Shaping)
    }

    fn left_out(&self) -> bool {
        self.masks.contains(&Mask::Ignored { shaping: true })
    }
}

/// Turns a [`DrawList`] into a [`Plan`].
struct Planner<'a> {
    library: &'a Library,
    geometry: &'a mut Geometry,
    plan: Plan,
    /// The largest side of a texture.
    limit: u32,
}

impl<'a> Planner<'a> {
    fn plan(
        library: &'a Library,
        geometry: &'a mut Geometry,
        list: &DrawList,
        size: UVec2,
        limit: u32,
    ) -> Plan {
        let mut planner = Self {
            library,
            geometry,
            plan: Plan::default(),
            limit,
        };
        let mut canvas = planner.canvas(IVec2::ZERO, size, has_masks(&list.ops));
        planner.draw(&mut canvas, &list.ops);
        planner.flush(&mut canvas, Resolve::Window, false);
        planner.plan
    }

    fn texture(&mut self, kind: Use, size: UVec2) -> usize {
        self.plan.textures.push(Spec { kind, size });
        self.plan.textures.len() - 1
    }

    fn params(&mut self, values: &[[f32; 4]]) -> usize {
        let mut params = [0.0; PARAMS];
        for (to, from) in params.chunks_exact_mut(4).zip(values) {
            to.copy_from_slice(from);
        }
        self.plan.params.push(params);
        self.plan.params.len() - 1
    }

    fn canvas(&mut self, min: IVec2, size: UVec2, masks: bool) -> Canvas {
        let scale = Vec2::new(2.0, -2.0) / size.as_vec2();
        let shift = Vec2::new(-1.0, 1.0) - min.as_vec2() * scale;
        let params = self.params(&[
            [scale.x, scale.y, shift.x, shift.y],
            [MIP_BIAS, 0.0, 0.0, 0.0],
        ]);
        Canvas {
            min,
            size,
            colour: self.texture(Use::Samples, size),
            stencil: masks.then(|| self.texture(Use::Stencil, size)),
            params,
            started: false,
            painted: false,
            pending: Vec::new(),
            masks: Vec::new(),
            level: 0,
            cut: None,
            copy: None,
            dirty: None,
        }
    }

    /// End the canvas's pass and copy its picture to `resolve`.
    fn flush(&mut self, canvas: &mut Canvas, resolve: Resolve, keep: bool) {
        let first = self.plan.batches.len();
        self.plan.batches.append(&mut canvas.pending);
        self.plan.steps.push(Step::Draw {
            colour: canvas.colour,
            stencil: canvas.stencil,
            clear: !canvas.started,
            keep,
            resolve,
            batches: first..self.plan.batches.len(),
            params: canvas.params,
        });
        canvas.started = true;
    }

    fn draw(&mut self, canvas: &mut Canvas, ops: &[DrawOp]) {
        let mut at = 0;
        while let Some(op) = ops.get(at) {
            match op {
                DrawOp::Shape {
                    shape,
                    at,
                    colour,
                    blend,
                } => self.shape(canvas, *shape, *at, *colour, *blend),
                DrawOp::Pixels {
                    pixels,
                    at,
                    colour,
                    blend,
                } => self.pixels(canvas, pixels, *at, *colour, *blend),
                DrawOp::BeginLayer { area } => {
                    // A mask only takes the outlines of its shapes, so a layer
                    // in it has no effect.
                    if !canvas.shaping()
                        && let Some(end) = matching_end(ops, at)
                    {
                        if let DrawOp::EndLayer {
                            filters,
                            scale,
                            colour,
                            blend,
                        } = &ops[end]
                        {
                            let inside = &ops[at + 1..end];
                            self.layer(canvas, inside, *area, filters, *scale, *colour, *blend);
                        }
                        at = end;
                    }
                }
                // The end of a layer that has no effect.
                DrawOp::EndLayer { .. } => {}
                DrawOp::BeginCut { area } => {
                    let shift = canvas.min.as_vec2();
                    let most = canvas.size.as_vec2();
                    let min = (area.min - shift).floor().clamp(Vec2::ZERO, most);
                    let max = (area.max - shift).ceil().clamp(min, most);
                    canvas.cut = Some(URect::from_corners(min.as_uvec2(), max.as_uvec2()));
                }
                DrawOp::EndCut => canvas.cut = None,
                DrawOp::BeginMask => {
                    let mask = if canvas.shaping() {
                        Mask::Ignored { shaping: true }
                    } else {
                        Mask::Shaping
                    };
                    canvas.masks.push(mask);
                }
                DrawOp::UseMask => {
                    if let Some(mask) = canvas.masks.last_mut() {
                        match *mask {
                            Mask::Shaping => {
                                *mask = Mask::Showing;
                                canvas.level += 1;
                            }
                            Mask::Ignored { .. } => *mask = Mask::Ignored { shaping: false },
                            Mask::Showing => {}
                        }
                    }
                }
                DrawOp::EndMask => {
                    let level = canvas.level;
                    match canvas.masks.pop() {
                        Some(Mask::Showing) => {
                            self.unmask(canvas, level);
                            canvas.level -= 1;
                        }
                        Some(Mask::Shaping) => self.unmask(canvas, level + 1),
                        _ => {}
                    }
                }
            }
            at += 1;
        }
    }

    /// Take the mask of this level out of the stencil buffer.
    fn unmask(&mut self, canvas: &mut Canvas, level: u32) {
        let area = canvas.area();
        let at = Affine2::from_scale_angle_translation(area.size(), 0.0, area.min);
        self.push(
            canvas,
            Pipe::Unmask,
            Source::White,
            level,
            QUAD,
            at,
            ColourChange::NONE,
            area,
        );
    }

    fn shape(
        &mut self,
        canvas: &mut Canvas,
        id: ShapeId,
        at: Affine2,
        colour: ColourChange,
        blend: Blend,
    ) {
        if canvas.left_out() || (!canvas.shaping() && invisible(&colour)) {
            return;
        }
        let parts = match self.geometry.shapes.get(&id) {
            Some(parts) => parts.clone(),
            None => {
                let library = self.library;
                self.geometry
                    .add(id, library.mesh(id), &|id| library.picture(id).clone())
            }
        };
        let pipe = Pipe::from(blend);
        if pipe.reads_below() && !canvas.shaping() {
            // The parts of a shape are one picture to the blend.
            let Some(bounds) = parts
                .iter()
                .map(|part| moved(part.bounds, at))
                .reduce(|a, b| a.union(b))
            else {
                return;
            };
            let inside = [DrawOp::Shape {
                shape: id,
                at,
                colour,
                blend: Blend::Normal,
            }];
            self.layer(
                canvas,
                &inside,
                bounds,
                &[],
                Vec2::ONE,
                ColourChange::NONE,
                blend,
            );
            return;
        }
        let level = canvas.level;
        for part in parts.iter() {
            let bounds = moved(part.bounds, at);
            if !overlap(bounds, canvas.area()) {
                continue;
            }
            self.read(part.source, part.pixels.as_ref());
            let pipe = if canvas.shaping() { Pipe::Mask } else { pipe };
            self.push(
                canvas,
                pipe,
                part.source,
                level,
                part.indices.clone(),
                at,
                colour,
                bounds,
            );
        }
    }

    fn pixels(
        &mut self,
        canvas: &mut Canvas,
        pixels: &Arc<Pixels>,
        at: Affine2,
        colour: ColourChange,
        blend: Blend,
    ) {
        if canvas.left_out() || (!canvas.shaping() && invisible(&colour)) {
            return;
        }
        let at = snapped(pixels, at);
        let bounds = moved(Rect::new(0.0, 0.0, 1.0, 1.0), at);
        if !overlap(bounds, canvas.area()) {
            return;
        }
        let pipe = Pipe::from(blend);
        if pipe.reads_below() && !canvas.shaping() {
            let inside = [DrawOp::Pixels {
                pixels: pixels.clone(),
                at,
                colour,
                blend: Blend::Normal,
            }];
            self.layer(
                canvas,
                &inside,
                bounds,
                &[],
                Vec2::ONE,
                ColourChange::NONE,
                blend,
            );
            return;
        }
        let share = Vec2::new(
            at.matrix2.x_axis.length() / pixels.width.max(1) as f32,
            at.matrix2.y_axis.length() / pixels.height.max(1) as f32,
        );
        let source = Source::Picture {
            key: pixels.key,
            mips: !text::is_text(pixels) && share.min_element() < MIPPED_BELOW,
            smooth: true,
            repeat: false,
        };
        self.read(source, Some(pixels));
        let pipe = if canvas.shaping() { Pipe::Mask } else { pipe };
        let level = canvas.level;
        self.push(canvas, pipe, source, level, QUAD, at, colour, bounds);
    }

    /// Note that a batch reads these pixels.
    fn read(&mut self, source: Source, pixels: Option<&Arc<Pixels>>) {
        if let Source::Picture { key, mips, .. } = source
            && let Some(pixels) = pixels
        {
            self.plan
                .pictures
                .entry((key, mips))
                .or_insert_with(|| pixels.clone());
        }
    }

    /// Add one instance of triangles. It joins the last draw call when that
    /// has the same triangles and looks.
    fn push(
        &mut self,
        canvas: &mut Canvas,
        pipe: Pipe,
        source: Source,
        level: u32,
        indices: Range<u32>,
        at: Affine2,
        colour: ColourChange,
        bounds: Rect,
    ) {
        let instance = (self.plan.instances.len() / INSTANCE_BYTES) as u32;
        let (x, y) = (at.matrix2.x_axis, at.matrix2.y_axis);
        let shift = at.translation;
        for value in [x.x, x.y, y.x, y.y, shift.x, shift.y]
            .iter()
            .chain(&colour.mul)
            .chain(&colour.add)
        {
            self.plan.instances.extend(value.to_le_bytes());
        }
        let below = if pipe.reads_below() {
            canvas.copy
        } else {
            None
        };
        if !pipe.is_mask() {
            canvas.painted = true;
            canvas.dirty = Some(canvas.dirty.map_or(bounds, |dirty| dirty.union(bounds)));
        }
        match canvas.pending.last_mut() {
            Some(last)
                if last.pipe == pipe
                    && last.source == source
                    && last.below == below
                    && last.level == level
                    && last.cut == canvas.cut
                    && last.indices == indices
                    && last.instances.end == instance
                    // Every one of these blends has to read the one before it.
                    && !pipe.reads_below() =>
            {
                last.instances.end += 1;
            }
            _ => canvas.pending.push(Batch {
                pipe,
                source,
                below,
                level,
                cut: canvas.cut,
                indices,
                instances: instance..instance + 1,
            }),
        }
    }

    /// Draw `ops` on a layer of its own and put it on the canvas.
    fn layer(
        &mut self,
        canvas: &mut Canvas,
        ops: &[DrawOp],
        area: Rect,
        filters: &[Filter],
        scale: Vec2,
        colour: ColourChange,
        blend: Blend,
    ) {
        if invisible(&colour) {
            return;
        }
        // The filters need room around the layer. They can also bring in what
        // is outside of the canvas.
        let reach = filters
            .iter()
            .map(|filter| reach(filter, scale))
            .fold(Vec2::ONE, |a, b| a + b);
        let grown = |rect: Rect| Rect {
            min: rect.min - reach,
            max: rect.max + reach,
        };
        let around = grown(canvas.area());
        let area = grown(area);
        let min = area.min.max(around.min).floor();
        let max = area.max.min(around.max).ceil();
        if !(max.x > min.x && max.y > min.y) {
            return;
        }
        let size = (max - min).as_uvec2();
        let size = UVec2::new(
            size.x.next_multiple_of(LAYER_STEP).min(self.limit),
            size.y.next_multiple_of(LAYER_STEP).min(self.limit),
        );
        let mut inner = self.canvas(min.as_ivec2(), size, has_masks(ops));
        self.draw(&mut inner, ops);
        if !inner.painted {
            return;
        }
        let mut picture = self.texture(Use::Plain, size);
        self.flush(&mut inner, Resolve::Texture(picture), false);
        for filter in filters {
            picture = self.filter(picture, size, filter, scale);
        }
        self.composite(canvas, picture, inner.area(), colour, blend);
    }

    /// Put a finished layer on the canvas.
    fn composite(
        &mut self,
        canvas: &mut Canvas,
        picture: usize,
        area: Rect,
        colour: ColourChange,
        blend: Blend,
    ) {
        let mut pipe = Pipe::from(blend);
        if pipe.reads_below() {
            if !canvas.painted {
                // Above nothing, these blends show the layer as it is.
                pipe = Pipe::Normal;
            } else if canvas.copy.is_none()
                || canvas.dirty.is_some_and(|dirty| overlap(dirty, area))
            {
                let copy = self.texture(Use::Plain, canvas.size);
                self.flush(canvas, Resolve::Texture(copy), true);
                canvas.copy = Some(copy);
                canvas.dirty = None;
            }
        }
        let at = Affine2::from_scale_angle_translation(area.size(), 0.0, area.min);
        let level = canvas.level;
        self.push(
            canvas,
            pipe,
            Source::Layer(picture),
            level,
            QUAD,
            at,
            colour,
            area,
        );
    }

    /// Put a filter on a texture. Returns the texture with the result.
    fn filter(&mut self, picture: usize, size: UVec2, filter: &Filter, scale: Vec2) -> usize {
        match *filter {
            Filter::Blur { blur, passes } => self.blur(picture, size, blur * scale, passes),
            Filter::Shadow {
                colour,
                blur,
                angle,
                distance,
                strength,
                passes,
            } => {
                let blurred = self.blur(picture, size, blur * scale, passes);
                let offset = Vec2::from_angle(angle) * distance * scale / size.as_vec2();
                let params = self.params(&[colour, [offset.x, offset.y, strength, 0.0]]);
                self.pass(Pass::Shadow, blurred, Some(picture), size, params)
            }
            Filter::Colours(matrix) => {
                let params = self.params(&matrix_params(&matrix));
                self.pass(Pass::Colours, picture, None, size, params)
            }
        }
    }

    fn blur(&mut self, mut picture: usize, size: UVec2, blur: Vec2, passes: u8) -> usize {
        for _ in 0..passes {
            for (full, step) in [
                (blur.x, Vec2::new(1.0 / size.x as f32, 0.0)),
                (blur.y, Vec2::new(0.0, 1.0 / size.y as f32)),
            ] {
                if let Some(values) = blur_params(full, step) {
                    let params = self.params(&values);
                    picture = self.pass(Pass::Blur, picture, None, size, params);
                }
            }
        }
        picture
    }

    fn pass(
        &mut self,
        pass: Pass,
        first: usize,
        second: Option<usize>,
        size: UVec2,
        params: usize,
    ) -> usize {
        let into = self.texture(Use::Plain, size);
        self.plan.steps.push(Step::Filter {
            pass,
            first,
            second,
            into,
            params,
        });
        into
    }
}

/// Where the layer that begins at `begin` ends.
fn matching_end(ops: &[DrawOp], begin: usize) -> Option<usize> {
    let mut depth = 0;
    for (at, op) in ops.iter().enumerate().skip(begin) {
        match op {
            DrawOp::BeginLayer { .. } => depth += 1,
            DrawOp::EndLayer { .. } => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether these steps use a mask outside of their own layers.
fn has_masks(ops: &[DrawOp]) -> bool {
    let mut at = 0;
    while let Some(op) = ops.get(at) {
        match op {
            DrawOp::BeginMask => return true,
            DrawOp::BeginLayer { .. } => at = matching_end(ops, at).unwrap_or(at),
            _ => {}
        }
        at += 1;
    }
    false
}

fn invisible(colour: &ColourChange) -> bool {
    colour.mul[3] <= 0.0 && colour.add[3] <= 0.0
}

/// The upright box around a moved and turned box.
fn moved(rect: Rect, at: Affine2) -> Rect {
    let corners = [
        rect.min,
        Vec2::new(rect.max.x, rect.min.y),
        rect.max,
        Vec2::new(rect.min.x, rect.max.y),
    ]
    .map(|corner| at.transform_point2(corner));
    let (mut min, mut max) = (corners[0], corners[0]);
    for corner in corners {
        min = min.min(corner);
        max = max.max(corner);
    }
    Rect { min, max }
}

/// Whether two boxes share any pixel. A thin line counts although its box can
/// have no width.
fn overlap(a: Rect, b: Rect) -> bool {
    a.min.x <= b.max.x && a.max.x >= b.min.x && a.min.y <= b.max.y && a.max.y >= b.min.y
}

/// Move a drawn text to whole pixels. Its letters are drawn for that, and
/// would become soft between two pixels. A text that is turned or has another
/// size keeps its place.
fn snapped(pixels: &Pixels, at: Affine2) -> Affine2 {
    const SAME: f32 = 0.05;
    let size = Vec2::new(pixels.width as f32, pixels.height as f32);
    let (x, y) = (at.matrix2.x_axis, at.matrix2.y_axis);
    let exact = (x - Vec2::new(size.x, 0.0)).abs().max_element() < SAME
        && (y - Vec2::new(0.0, size.y)).abs().max_element() < SAME;
    if text::is_text(pixels) && exact {
        Affine2::from_scale_angle_translation(size, 0.0, at.translation.round())
    } else {
        at
    }
}

/// How far a filter carries colour, in whole physical pixels.
fn reach(filter: &Filter, scale: Vec2) -> Vec2 {
    let spread = |blur: Vec2, passes: u8| {
        ((blur * scale - 1.0).max(Vec2::ZERO) * 0.5).ceil() * f32::from(passes)
    };
    match *filter {
        Filter::Blur { blur, passes } => spread(blur, passes),
        Filter::Shadow {
            blur,
            angle,
            distance,
            passes,
            ..
        } => {
            let offset = Vec2::from_angle(angle) * distance * scale;
            spread(blur, passes) + offset.abs().ceil()
        }
        Filter::Colours(_) => Vec2::ZERO,
    }
}

/// The numbers for one pass of a box blur that is `full` pixels wide. `step`
/// is the way to the next pixel. `None` is a box that changes nothing.
fn blur_params(full: f32, step: Vec2) -> Option<[[f32; 4]; 2]> {
    if full.is_nan() || full <= 1.0 {
        return None;
    }
    let full = full.min(255.0);
    let radius = (full - 1.0) / 2.0;
    let whole = radius.ceil() - 1.0;
    let outer = ((radius - whole) * 255.0).floor() / 255.0;
    // The last sample reads a whole pixel and an outer one at once.
    let last = outer / (1.0 + outer);
    Some([
        [step.x, step.y, full, whole],
        [outer, last, 1.0 + outer, 0.0],
    ])
}

/// A colour matrix as the shader reads it: a row for each channel, and then the
/// constants in 0 to 1.
fn matrix_params(matrix: &[f32; 20]) -> [[f32; 4]; 5] {
    let mut out = [[0.0; 4]; 5];
    for (channel, row) in matrix.chunks_exact(5).enumerate() {
        out[channel].copy_from_slice(&row[..4]);
        out[4][channel] = row[4] / 255.0;
    }
    out
}

// --- The graphics card ----------------------------------------------------

/// What the map's window wants, in the render world.
#[derive(Resource, Default)]
struct Wanted {
    shader: Handle<Shader>,
    library: Option<Arc<Library>>,
    list: Option<Arc<DrawList>>,
    size: UVec2,
    image: Option<AssetId<Image>>,
    drawn: Arc<AtomicU64>,
}

fn extract(
    mut wanted: ResMut<Wanted>,
    surface: Extract<Option<Res<MapSurface>>>,
    held: Extract<Option<Res<MapImage>>>,
) {
    let (Some(surface), Some(held)) = (&*surface, &*held) else {
        return;
    };
    let shown = surface.shown && surface.size.min_element() > 0;
    if !shown && wanted.list.is_none() && wanted.library.is_some() == surface.library.is_some() {
        return;
    }
    wanted.library.clone_from(&surface.library);
    wanted.list = shown.then(|| surface.list.clone());
    wanted.size = surface.size;
    wanted.image = held.image.as_ref().map(|image| image.id());
    wanted.drawn = held.drawn.clone();
}

/// The sheets that are not drawn yet, in the render world.
#[derive(Resource, Default)]
struct WantedSheets(Vec<Arc<SheetPicture>>);

fn extract_sheets(mut wanted: ResMut<WantedSheets>, surface: Extract<Option<Res<SheetSurface>>>) {
    let Some(surface) = &*surface else {
        return;
    };
    if !(surface.0.is_empty() && wanted.0.is_empty()) {
        wanted.0.clone_from(&surface.0);
    }
}

/// The pipelines and the layouts of what they read.
struct Pipelines {
    numbers: BindGroupLayoutDescriptor,
    picture: BindGroupLayoutDescriptor,
    below: BindGroupLayoutDescriptor,
    /// By the blend and whether the target has a stencil buffer.
    scene: HashMap<(Pipe, bool), CachedRenderPipelineId>,
    passes: HashMap<Pass, CachedRenderPipelineId>,
}

impl Pipelines {
    /// Ask for every pipeline. They are made in the background.
    fn new(cache: &PipelineCache, shader: &Handle<Shader>) -> Self {
        let numbers = BindGroupLayoutDescriptor::new(
            "galaxy map numbers",
            &BindGroupLayoutEntries::single(
                ShaderStages::VERTEX_FRAGMENT,
                uniform_buffer_sized(true, NonZero::new(PARAMS as u64 * 4)),
            ),
        );
        let colours = || texture_2d(TextureSampleType::Float { filterable: true });
        let picture = BindGroupLayoutDescriptor::new(
            "galaxy map picture",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (colours(), sampler(SamplerBindingType::Filtering)),
            ),
        );
        let below = BindGroupLayoutDescriptor::new(
            "galaxy map below",
            &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, colours()),
        );

        let corners = VertexBufferLayout::from_vertex_formats(
            VertexStepMode::Vertex,
            [
                VertexFormat::Float32x2,
                VertexFormat::Float32x2,
                VertexFormat::Unorm8x4,
                VertexFormat::Uint32,
            ],
        );
        let instances = VertexBufferLayout::from_vertex_formats(
            VertexStepMode::Instance,
            [
                VertexFormat::Float32x4,
                VertexFormat::Float32x2,
                VertexFormat::Float32x4,
                VertexFormat::Float32x4,
            ],
        )
        .offset_locations_by(4);

        let scene_pipeline = |pipe: Pipe, stencil: bool| {
            let entry = match pipe {
                Pipe::Normal | Pipe::Add => "scene",
                Pipe::Multiply => "scene_multiply",
                Pipe::Darken => "scene_darken",
                Pipe::Lighten => "scene_lighten",
                Pipe::Mask | Pipe::Unmask => "mask",
            };
            let over = BlendComponent::OVER;
            let blend = match pipe {
                Pipe::Normal => Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                Pipe::Add => Some(BlendState {
                    color: BlendComponent {
                        src_factor: BlendFactor::One,
                        dst_factor: BlendFactor::One,
                        operation: BlendOperation::Add,
                    },
                    alpha: over,
                }),
                // These shaders return the finished colour.
                _ => None,
            };
            let face = StencilFaceState {
                compare: CompareFunction::Equal,
                fail_op: StencilOperation::Keep,
                depth_fail_op: StencilOperation::Keep,
                pass_op: match pipe {
                    Pipe::Mask => StencilOperation::IncrementClamp,
                    Pipe::Unmask => StencilOperation::DecrementClamp,
                    _ => StencilOperation::Keep,
                },
            };
            let mut layout = vec![numbers.clone()];
            if !pipe.is_mask() {
                layout.push(picture.clone());
            }
            if pipe.reads_below() {
                layout.push(below.clone());
            }
            cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(format!("galaxy map {pipe:?}").into()),
                layout,
                vertex: VertexState {
                    shader: shader.clone(),
                    entry_point: Some("scene_vertex".into()),
                    buffers: vec![corners.clone(), instances.clone()],
                    ..Default::default()
                },
                depth_stencil: stencil.then(|| {
                    DepthStencilState::stencil(
                        STENCIL,
                        StencilState {
                            front: face,
                            back: face,
                            read_mask: 0xff,
                            write_mask: 0xff,
                        },
                    )
                }),
                multisample: MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(FragmentState {
                    shader: shader.clone(),
                    entry_point: Some(entry.into()),
                    targets: vec![Some(ColorTargetState {
                        format: FORMAT,
                        blend,
                        write_mask: if pipe.is_mask() {
                            ColorWrites::empty()
                        } else {
                            ColorWrites::ALL
                        },
                    })],
                    ..Default::default()
                }),
                ..Default::default()
            })
        };
        let mut scene = HashMap::new();
        for pipe in Pipe::ALL {
            scene.insert((pipe, true), scene_pipeline(pipe, true));
            if !pipe.is_mask() {
                scene.insert((pipe, false), scene_pipeline(pipe, false));
            }
        }

        let mut passes = HashMap::new();
        for pass in Pass::ALL {
            let entry = match pass {
                Pass::Blur => "blur",
                Pass::Shadow => "shadow",
                Pass::Colours => "colours",
                Pass::Copy => "copy",
                Pass::Straight => "straight",
            };
            let mut layout = vec![numbers.clone(), picture.clone()];
            if pass == Pass::Shadow {
                layout.push(below.clone());
            }
            let pipeline = cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(format!("galaxy map {pass:?}").into()),
                layout,
                vertex: VertexState {
                    shader: shader.clone(),
                    entry_point: Some("full_vertex".into()),
                    ..Default::default()
                },
                fragment: Some(FragmentState {
                    shader: shader.clone(),
                    entry_point: Some(entry.into()),
                    targets: vec![Some(pass.format().into())],
                    ..Default::default()
                }),
                ..Default::default()
            });
            passes.insert(pass, pipeline);
        }
        Self {
            numbers,
            picture,
            below,
            scene,
            passes,
        }
    }

    /// Every pipeline, once all of them are made.
    fn ready<'a>(&self, cache: &'a PipelineCache) -> Option<Ready<'a>> {
        Some(Ready {
            scene: self
                .scene
                .iter()
                .map(|(key, id)| Some((*key, cache.get_render_pipeline(*id)?)))
                .collect::<Option<_>>()?,
            passes: self
                .passes
                .iter()
                .map(|(key, id)| Some((*key, cache.get_render_pipeline(*id)?)))
                .collect::<Option<_>>()?,
        })
    }
}

struct Ready<'a> {
    scene: HashMap<(Pipe, bool), &'a RenderPipeline>,
    passes: HashMap<Pass, &'a RenderPipeline>,
}

/// A buffer on the graphics card that grows when it has to.
#[derive(Default)]
struct GrowingBuffer {
    buffer: Option<Buffer>,
    /// How many bytes of the last data are on the graphics card.
    written: usize,
}

impl GrowingBuffer {
    /// Put `bytes` into the buffer. With `append`, what was written before did
    /// not change and only the rest is sent.
    fn write(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        usage: BufferUsages,
        bytes: &[u8],
        append: bool,
    ) -> Buffer {
        let fits = |buffer: &&Buffer| buffer.size() >= bytes.len() as u64;
        let buffer = match self.buffer.as_ref().filter(fits) {
            Some(buffer) => buffer.clone(),
            None => {
                self.written = 0;
                device.create_buffer(&BufferDescriptor {
                    label: Some("galaxy map buffer"),
                    size: bytes.len().next_power_of_two().max(4096) as u64,
                    usage: usage | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            }
        };
        let from = if append {
            self.written.min(bytes.len())
        } else {
            0
        };
        if from < bytes.len() {
            queue.write_buffer(&buffer, from as u64, &bytes[from..]);
        }
        self.written = bytes.len();
        self.buffer = Some(buffer.clone());
        buffer
    }
}

/// A picture on the graphics card.
struct Uploaded {
    view: TextureView,
    used: Instant,
}

/// A texture for layers and filters.
struct Target {
    spec: Spec,
    view: TextureView,
}

impl Target {
    fn new(device: &RenderDevice, spec: Spec) -> Self {
        let (format, samples, extra) = match spec.kind {
            Use::Samples => (FORMAT, SAMPLES, TextureUsages::empty()),
            Use::Stencil => (STENCIL, SAMPLES, TextureUsages::empty()),
            Use::Plain => (FORMAT, 1, TextureUsages::TEXTURE_BINDING),
        };
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("galaxy map layer"),
            size: Extent3d {
                width: spec.size.x,
                height: spec.size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | extra,
            view_formats: &[],
        });
        Self {
            spec,
            view: texture.create_view(&TextureViewDescriptor::default()),
        }
    }
}

/// What the last picture of the map was drawn from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Drawn {
    revision: u64,
    image: AssetId<Image>,
}

/// Everything of the map that is on the graphics card.
#[derive(Resource, Default)]
struct Painter {
    pipelines: Option<Pipelines>,
    /// The library that the triangles come from.
    library: Option<Arc<Library>>,
    geometry: Geometry,
    vertices: GrowingBuffer,
    indices: GrowingBuffer,
    instances: GrowingBuffer,
    params: GrowingBuffer,
    /// By whether they are smooth and whether they repeat.
    samplers: HashMap<(bool, bool), Sampler>,
    pictures: HashMap<(u64, bool), Uploaded>,
    /// What [`Source::White`] and the pictures are bound with.
    binds: HashMap<Source, BindGroup>,
    targets: Vec<Target>,
    drawn: Option<Drawn>,
    closed_at: Option<Instant>,
}

impl Painter {
    /// Give back everything but the pipelines.
    fn free(&mut self) {
        *self = Self {
            pipelines: self.pipelines.take(),
            ..Default::default()
        };
    }

    fn holds_anything(&self) -> bool {
        self.library.is_some()
    }

    fn sampler(&mut self, device: &RenderDevice, smooth: bool, repeat: bool) -> Sampler {
        self.samplers
            .entry((smooth, repeat))
            .or_insert_with(|| {
                let address = if repeat {
                    AddressMode::Repeat
                } else {
                    AddressMode::ClampToEdge
                };
                let (filter, mipmap_filter) = if smooth {
                    (FilterMode::Linear, MipmapFilterMode::Linear)
                } else {
                    (FilterMode::Nearest, MipmapFilterMode::Nearest)
                };
                device.create_sampler(&SamplerDescriptor {
                    label: Some("galaxy map sampler"),
                    address_mode_u: address,
                    address_mode_v: address,
                    mag_filter: filter,
                    min_filter: filter,
                    mipmap_filter,
                    ..Default::default()
                })
            })
            .clone()
    }

    /// Put a picture on the graphics card, with smaller copies of itself when
    /// `mips` is set.
    fn upload(
        &mut self,
        gpu: &mut Gpu,
        pixels: &Pixels,
        mips: bool,
        layout: &BindGroupLayoutDescriptor,
        numbers: &BindGroup,
    ) -> Option<TextureView> {
        let (width, height) = (pixels.width, pixels.height);
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let bytes = width as usize * height as usize * 4;
        if bytes == 0 || width > limit || height > limit || pixels.rgba.len() < bytes {
            return None;
        }
        let levels = if mips {
            width.max(height).ilog2() + 1
        } else {
            1
        };
        let mut usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
        if levels > 1 {
            usage |= TextureUsages::RENDER_ATTACHMENT;
        }
        let size = Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture: Texture = gpu.device.create_texture(&TextureDescriptor {
            label: Some("galaxy map picture"),
            size,
            mip_level_count: levels,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: FORMAT,
            usage,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            texture.as_image_copy(),
            &premultiplied(&pixels.rgba[..bytes]),
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            size,
        );
        let level = |level: u32| {
            texture.create_view(&TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let smooth = self.sampler(gpu.device, true, false);
        for to in 1..levels {
            let bind = gpu.picture_bind(layout, &level(to - 1), &smooth);
            gpu.full_pass(Pass::Copy, &level(to), numbers, 0, &bind, None);
        }
        Some(texture.create_view(&TextureViewDescriptor::default()))
    }

    /// Carry out a plan. `window` is the texture of the finished picture.
    fn paint(&mut self, gpu: &mut Gpu, pipelines: &Pipelines, plan: &Plan, window: &TextureView) {
        let now = Instant::now();
        // The numbers of all passes go into one buffer.
        let mut numbers = vec![0; plan.params.len() * PARAMS_STRIDE];
        for (to, from) in numbers.chunks_exact_mut(PARAMS_STRIDE).zip(&plan.params) {
            for (to, value) in to.chunks_exact_mut(4).zip(from) {
                to.copy_from_slice(&value.to_le_bytes());
            }
        }
        let (device, queue) = (gpu.device, gpu.queue);
        let numbers = self
            .params
            .write(device, queue, BufferUsages::UNIFORM, &numbers, false);
        let numbers = device.create_bind_group(
            "galaxy map numbers",
            &gpu.cache.get_bind_group_layout(&pipelines.numbers),
            &BindGroupEntries::single(BufferBinding {
                buffer: &numbers,
                offset: 0,
                size: NonZero::new(PARAMS as u64 * 4),
            }),
        );
        let vertices = self.vertices.write(
            device,
            queue,
            BufferUsages::VERTEX,
            &self.geometry.vertices,
            true,
        );
        let indices = self.indices.write(
            device,
            queue,
            BufferUsages::INDEX,
            &self.geometry.indices,
            true,
        );
        let instances =
            self.instances
                .write(device, queue, BufferUsages::VERTEX, &plan.instances, false);

        // Pictures that are not on the graphics card yet.
        for ((key, mips), pixels) in &plan.pictures {
            if let Some(known) = self.pictures.get_mut(&(*key, *mips)) {
                known.used = now;
            } else if let Some(view) = self.upload(gpu, pixels, *mips, &pipelines.picture, &numbers)
            {
                self.pictures
                    .insert((*key, *mips), Uploaded { view, used: now });
            }
        }
        let empty = |painter: &mut Self, gpu: &mut Gpu| {
            let pixels = Pixels {
                key: 0,
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            };
            painter.upload(gpu, &pixels, false, &pipelines.picture, &numbers)
        };
        for batch in &plan.batches {
            let (smooth, repeat, view) = match batch.source {
                _ if self.binds.contains_key(&batch.source) => continue,
                Source::Layer(_) => continue,
                Source::White => (true, false, None),
                Source::Picture {
                    key,
                    mips,
                    smooth,
                    repeat,
                } => {
                    let view = self.pictures.get(&(key, mips)).map(|p| p.view.clone());
                    (smooth, repeat, view)
                }
            };
            // A picture that could not be uploaded shows nothing.
            let Some(view) = view.or_else(|| empty(self, gpu)) else {
                continue;
            };
            let sampler = self.sampler(device, smooth, repeat);
            let bind = gpu.picture_bind(&pipelines.picture, &view, &sampler);
            self.binds.insert(batch.source, bind);
        }

        // The layers' textures. The ones from the last picture are used again.
        let (places, specs) = plan.share();
        let mut old = std::mem::take(&mut self.targets);
        for spec in specs {
            let target = match old.iter().position(|target| target.spec == spec) {
                Some(at) => old.swap_remove(at),
                None => Target::new(device, spec),
            };
            self.targets.push(target);
        }
        let smooth = self.sampler(device, true, false);
        let mut layers: HashMap<usize, BindGroup> = HashMap::new();
        let mut below: HashMap<usize, BindGroup> = HashMap::new();
        let sources = plan.batches.iter().filter_map(|batch| match batch.source {
            Source::Layer(texture) => Some(texture),
            _ => None,
        });
        let firsts = plan.steps.iter().filter_map(|step| match step {
            Step::Filter { first, .. } => Some(*first),
            Step::Draw { .. } => None,
        });
        for texture in sources.chain(firsts) {
            let view = &self.targets[places[texture]].view;
            layers
                .entry(texture)
                .or_insert_with(|| gpu.picture_bind(&pipelines.picture, view, &smooth));
        }
        let backs = plan.batches.iter().filter_map(|batch| batch.below);
        let seconds = plan.steps.iter().filter_map(|step| match step {
            Step::Filter { second, .. } => *second,
            Step::Draw { .. } => None,
        });
        for texture in backs.chain(seconds) {
            let view = &self.targets[places[texture]].view;
            below.entry(texture).or_insert_with(|| {
                device.create_bind_group(
                    "galaxy map below",
                    &gpu.cache.get_bind_group_layout(&pipelines.below),
                    &BindGroupEntries::single(view),
                )
            });
        }

        let view = |texture: usize| &self.targets[places[texture]].view;
        for step in &plan.steps {
            match step {
                Step::Filter {
                    pass,
                    first,
                    second,
                    into,
                    params,
                } => {
                    let second = second.and_then(|texture| below.get(&texture));
                    gpu.full_pass(
                        *pass,
                        view(*into),
                        &numbers,
                        *params,
                        &layers[first],
                        second,
                    );
                }
                Step::Draw {
                    colour,
                    stencil,
                    clear,
                    keep,
                    resolve,
                    batches,
                    params,
                } => {
                    let store = if *keep {
                        StoreOp::Store
                    } else {
                        StoreOp::Discard
                    };
                    let resolve = match resolve {
                        Resolve::Window => window,
                        Resolve::Texture(texture) => view(*texture),
                    };
                    let mut pass = gpu.encoder.begin_render_pass(&RenderPassDescriptor {
                        label: Some("galaxy map shapes"),
                        color_attachments: &[Some(RenderPassColorAttachment {
                            view: view(*colour),
                            depth_slice: None,
                            resolve_target: Some(&**resolve),
                            ops: Operations {
                                load: if *clear {
                                    LoadOp::Clear(Default::default())
                                } else {
                                    LoadOp::Load
                                },
                                store,
                            },
                        })],
                        depth_stencil_attachment: stencil.map(|stencil| {
                            RenderPassDepthStencilAttachment {
                                view: view(stencil),
                                depth_ops: None,
                                stencil_ops: Some(Operations {
                                    load: if *clear {
                                        LoadOp::Clear(0)
                                    } else {
                                        LoadOp::Load
                                    },
                                    store,
                                }),
                            }
                        }),
                        ..Default::default()
                    });
                    pass.set_bind_group(0, &*numbers, &[(params * PARAMS_STRIDE) as u32]);
                    pass.set_vertex_buffer(0, *vertices.slice(..));
                    pass.set_vertex_buffer(1, *instances.slice(..));
                    pass.set_index_buffer(*indices.slice(..), IndexFormat::Uint32);
                    let mut pipe = None;
                    let mut level = None;
                    let mut source = None;
                    let mut cut = None;
                    for batch in &plan.batches[batches.clone()] {
                        if batch.cut.is_some_and(|cut| cut.is_empty()) {
                            continue;
                        }
                        if cut != batch.cut {
                            cut = batch.cut;
                            let whole =
                                URect::from_corners(UVec2::ZERO, plan.textures[*colour].size);
                            let box_ = cut.unwrap_or(whole);
                            let size = box_.size();
                            pass.set_scissor_rect(box_.min.x, box_.min.y, size.x, size.y);
                        }
                        if pipe != Some(batch.pipe) {
                            pipe = Some(batch.pipe);
                            pass.set_pipeline(gpu.ready.scene[&(batch.pipe, stencil.is_some())]);
                        }
                        if level != Some(batch.level) {
                            level = Some(batch.level);
                            pass.set_stencil_reference(batch.level);
                        }
                        // Flat colours and masks work with any texture.
                        let any = batch.source == Source::White && source.is_some();
                        if !any && source != Some(batch.source) {
                            let bind = match batch.source {
                                Source::Layer(texture) => layers.get(&texture),
                                other => self.binds.get(&other),
                            };
                            let Some(bind) = bind else {
                                continue;
                            };
                            source = Some(batch.source);
                            pass.set_bind_group(1, &**bind, &[]);
                        }
                        if let Some(bind) = batch.below.and_then(|texture| below.get(&texture)) {
                            pass.set_bind_group(2, &**bind, &[]);
                        }
                        pass.draw_indexed(batch.indices.clone(), 0, batch.instances.clone());
                    }
                }
            }
        }

        // Pictures that were not drawn for a while make room.
        self.pictures
            .retain(|_, picture| now.duration_since(picture.used) < UNUSED);
        let pictures = &self.pictures;
        self.binds.retain(|source, _| match source {
            Source::Picture { key, mips, .. } => pictures.contains_key(&(*key, *mips)),
            _ => true,
        });
    }
}

/// What drawing needs from the render world.
struct Gpu<'a> {
    device: &'a RenderDevice,
    queue: &'a RenderQueue,
    cache: &'a PipelineCache,
    ready: Ready<'a>,
    encoder: CommandEncoder,
}

impl Gpu<'_> {
    fn picture_bind(
        &self,
        layout: &BindGroupLayoutDescriptor,
        view: &TextureView,
        sampler: &Sampler,
    ) -> BindGroup {
        self.device.create_bind_group(
            "galaxy map picture",
            &self.cache.get_bind_group_layout(layout),
            &BindGroupEntries::sequential((view, sampler)),
        )
    }

    /// Fill the texture `into` with one pass over `first`.
    fn full_pass(
        &mut self,
        pass: Pass,
        into: &TextureView,
        numbers: &BindGroup,
        params: usize,
        first: &BindGroup,
        second: Option<&BindGroup>,
    ) {
        let mut encoder = self.encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("galaxy map filter"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: into,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Default::default()),
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        encoder.set_pipeline(self.ready.passes[&pass]);
        encoder.set_bind_group(0, &**numbers, &[(params * PARAMS_STRIDE) as u32]);
        encoder.set_bind_group(1, &**first, &[]);
        if let Some(second) = second {
            encoder.set_bind_group(2, &**second, &[]);
        }
        encoder.draw(0..3, 0..1);
    }
}

/// The bytes of a picture with its colours multiplied by their alpha.
fn premultiplied(rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for pixel in out.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        if alpha < 255 {
            for value in &mut pixel[..3] {
                *value = ((u32::from(*value) * alpha + 127) / 255) as u8;
            }
        }
    }
    out
}

/// Draw the map when it changed, and free its textures after it closed.
fn draw_map(
    wanted: Res<Wanted>,
    painter: Option<ResMut<Painter>>,
    images: Res<RenderAssets<GpuImage>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut pending: ResMut<PendingCommandBuffers>,
) {
    let Some(mut painter) = painter else {
        return;
    };
    let Some(library) = &wanted.library else {
        if painter.holds_anything() {
            painter.free();
        }
        return;
    };
    if painter.pipelines.is_none() {
        // They are made in the background while the map is still closed.
        painter.pipelines = Some(Pipelines::new(&cache, &wanted.shader));
    }
    let Some(list) = &wanted.list else {
        if painter.holds_anything() {
            // Another map can count its revisions from the start again.
            painter.drawn = None;
            let closed_at = *painter.closed_at.get_or_insert_with(Instant::now);
            if closed_at.elapsed() > LINGER {
                painter.free();
            }
        }
        return;
    };
    painter.closed_at = None;
    let Some(image) = wanted.image else {
        return;
    };
    let same_library = painter
        .library
        .as_ref()
        .is_some_and(|old| Arc::ptr_eq(old, library));
    if !same_library {
        painter.free();
        painter.library = Some(library.clone());
    }
    let drawn = Drawn {
        revision: list.revision,
        image,
    };
    if painter.drawn == Some(drawn) {
        return;
    }
    let Some(window) = images.get(image) else {
        return;
    };
    let Some(pipelines) = painter.pipelines.take() else {
        return;
    };
    if let Some(ready) = pipelines.ready(&cache) {
        let painter = &mut *painter;
        let extent = window.texture_descriptor.size;
        let plan = Planner::plan(
            library,
            &mut painter.geometry,
            list,
            UVec2::new(extent.width, extent.height),
            device.limits().max_texture_dimension_2d,
        );
        let mut gpu = Gpu {
            device: &device,
            queue: &queue,
            cache: &cache,
            ready,
            encoder: device.create_command_encoder(&CommandEncoderDescriptor {
                label: Some("galaxy map"),
            }),
        };
        painter.paint(&mut gpu, &pipelines, &plan, &window.texture_view);
        pending.push([gpu.encoder.finish()]);
        painter.drawn = Some(drawn);
        wanted.drawn.fetch_add(1, Ordering::Relaxed);
    }
    painter.pipelines = Some(pipelines);
}

/// Draw the sheets that are new. Each one has a painter of its own that is gone
/// afterwards. Only the pipelines are shared with the map.
#[allow(clippy::too_many_arguments)]
fn draw_sheets(
    sheets: Res<WantedSheets>,
    wanted: Res<Wanted>,
    painter: Option<ResMut<Painter>>,
    images: Res<RenderAssets<GpuImage>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut pending: ResMut<PendingCommandBuffers>,
) {
    let open = |sheet: &&Arc<SheetPicture>| !sheet.drawn.load(Ordering::Relaxed);
    let Some(mut painter) = painter else {
        return;
    };
    if !sheets.0.iter().any(|sheet| open(&sheet)) {
        return;
    }
    let pipelines = painter
        .pipelines
        .get_or_insert_with(|| Pipelines::new(&cache, &wanted.shader));
    for sheet in sheets.0.iter().filter(open) {
        let Some(image) = images.get(&sheet.image) else {
            continue;
        };
        let Some(ready) = pipelines.ready(&cache) else {
            return;
        };
        let extent = image.texture_descriptor.size;
        let size = UVec2::new(extent.width, extent.height);
        let mut own = Painter::default();
        let plan = Planner::plan(
            &sheet.library,
            &mut own.geometry,
            &sheet.list,
            size,
            device.limits().max_texture_dimension_2d,
        );
        let mut gpu = Gpu {
            device: &device,
            queue: &queue,
            cache: &cache,
            ready,
            encoder: device.create_command_encoder(&CommandEncoderDescriptor {
                label: Some("interface sheet"),
            }),
        };
        let kind = Use::Plain;
        let premultiplied = Target::new(&device, Spec { kind, size });
        own.paint(&mut gpu, pipelines, &plan, &premultiplied.view);
        // This pass reads no numbers, but every pass has to be given some. The
        // plan's own are in the buffer already, and `true` leaves them alone.
        let numbers = own.params.write(
            &device,
            &queue,
            BufferUsages::UNIFORM,
            &[0; PARAMS_STRIDE],
            true,
        );
        let numbers = device.create_bind_group(
            "galaxy map numbers",
            &cache.get_bind_group_layout(&pipelines.numbers),
            &BindGroupEntries::single(BufferBinding {
                buffer: &numbers,
                offset: 0,
                size: NonZero::new(PARAMS as u64 * 4),
            }),
        );
        let sampler = own.sampler(&device, true, false);
        let bind = gpu.picture_bind(&pipelines.picture, &premultiplied.view, &sampler);
        gpu.full_pass(
            Pass::Straight,
            &image.texture_view,
            &numbers,
            0,
            &bind,
            None,
        );
        pending.push([gpu.encoder.finish()]);
        sheet.drawn.store(true, Ordering::Relaxed);
    }
}

/// Draw a list without a window and return its pixels, row by row from the
/// top. They are premultiplied sRGB, with four bytes for each pixel. This needs
/// a graphics driver.
#[cfg(test)]
pub(crate) fn draw_to_pixels(library: Arc<Library>, list: DrawList, size: UVec2) -> Vec<u8> {
    use bevy::render::RenderPlugin;
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    use std::sync::Mutex;

    /// The longest wait for the picture, in updates of 10 milliseconds.
    const PATIENCE: usize = 3000;

    let mut app = App::new();
    #[cfg(target_os = "linux")]
    crate::insert_dlss_project_id(&mut app);
    app.add_plugins(
        DefaultPlugins
            .set(bevy::window::WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>(),
    )
    .add_plugins(MapRenderPlugin);
    app.finish();
    app.cleanup();
    app.insert_resource(MapSurface {
        library: Some(library),
        list: Arc::new(list),
        size,
        shown: true,
    });
    let found: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
    let mut asked = false;
    for _ in 0..PATIENCE {
        app.update();
        std::thread::sleep(Duration::from_millis(10));
        let held = app.world().resource::<MapImage>();
        if !asked && held.drawn.load(Ordering::Relaxed) > 0 {
            let image = held.image.clone().expect("the map's texture");
            let found = found.clone();
            app.world_mut().spawn(Readback::texture(image)).observe(
                move |event: On<ReadbackComplete>| {
                    *found.lock().unwrap() = Some(event.data.clone());
                },
            );
            asked = true;
        }
        if let Some(bytes) = found.lock().unwrap().take() {
            // The graphics card pads each row to a multiple of 256 bytes.
            let row = size.x as usize * 4;
            let padded = bytes.len() / size.y as usize;
            return bytes
                .chunks_exact(padded)
                .flat_map(|line| line[..row].to_vec())
                .collect();
        }
    }
    panic!("the map was not drawn");
}

#[cfg(test)]
mod tests {
    use super::super::movie::{MeshDraw, MeshVertex};
    use super::*;

    const SIZE: UVec2 = UVec2::new(256, 128);

    fn library() -> Library {
        Library::load(&|_| None, &[])
    }

    fn pixels(key: u64, width: u32, height: u32, colour: [u8; 4]) -> Arc<Pixels> {
        Arc::new(Pixels {
            key,
            width,
            height,
            rgba: colour.repeat((width * height) as usize),
        })
    }

    /// A picture in the box from `min` to `max`.
    fn picture(pixels: &Arc<Pixels>, min: [f32; 2], max: [f32; 2], blend: Blend) -> DrawOp {
        let (min, max) = (Vec2::from(min), Vec2::from(max));
        DrawOp::Pixels {
            pixels: pixels.clone(),
            at: Affine2::from_scale_angle_translation(max - min, 0.0, min),
            colour: ColourChange::NONE,
            blend,
        }
    }

    fn begin(min: [f32; 2], max: [f32; 2]) -> DrawOp {
        DrawOp::BeginLayer {
            area: Rect {
                min: min.into(),
                max: max.into(),
            },
        }
    }

    fn end(filters: Vec<Filter>, blend: Blend) -> DrawOp {
        DrawOp::EndLayer {
            filters,
            scale: Vec2::ONE,
            colour: ColourChange::NONE,
            blend,
        }
    }

    fn plan(ops: Vec<DrawOp>) -> Plan {
        plan_with(&mut Geometry::default(), ops)
    }

    fn plan_with(geometry: &mut Geometry, ops: Vec<DrawOp>) -> Plan {
        let list = DrawList { ops, revision: 1 };
        Planner::plan(&library(), geometry, &list, SIZE, 8192)
    }

    fn pipes(plan: &Plan) -> Vec<Pipe> {
        plan.batches.iter().map(|batch| batch.pipe).collect()
    }

    #[test]
    fn the_shaders_are_valid() {
        let present = include_str!("map_present.wgsl").replace(
            // The import is Bevy's own, so the test stands in for it.
            "#import bevy_ui::ui_vertex_output::UiVertexOutput",
            "struct UiVertexOutput {
                @location(0) uv: vec2<f32>,
                @builtin(position) position: vec4<f32>,
            }",
        );
        for source in [include_str!("map.wgsl"), &present] {
            let module = naga::front::wgsl::parse_str(source).expect("the shader does not parse");
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .expect("the shader is not valid");
        }
        let source = include_str!("map.wgsl");
        assert!(source.contains(&format!("array<vec4<f32>, {}>", PARAMS / 4)));
        for (name, kind) in [
            ("PICTURE", KIND_PICTURE),
            ("LINEAR", KIND_LINEAR),
            ("RADIAL", KIND_RADIAL),
        ] {
            assert!(source.contains(&format!("const {name}: u32 = {kind}u;")));
        }
    }

    #[test]
    fn an_empty_list_still_clears_the_picture() {
        let plan = plan(Vec::new());
        assert_eq!(plan.steps.len(), 1);
        assert!(matches!(
            plan.steps[0],
            Step::Draw {
                clear: true,
                keep: false,
                resolve: Resolve::Window,
                stencil: None,
                ..
            }
        ));
    }

    #[test]
    fn neighbours_with_the_same_look_share_a_draw_call() {
        let (a, b) = (pixels(1, 4, 4, [255; 4]), pixels(2, 4, 4, [255; 4]));
        let at = |pixels, x: f32, blend| picture(pixels, [x, 0.0], [x + 4.0, 4.0], blend);
        let plan = plan(vec![
            at(&a, 0.0, Blend::Normal),
            at(&a, 10.0, Blend::Normal),
            at(&a, 20.0, Blend::Add),
            at(&b, 30.0, Blend::Add),
            // The order never changes, so this starts a new call.
            at(&a, 40.0, Blend::Normal),
            // This one is outside of the window.
            at(&a, 400.0, Blend::Normal),
        ]);
        let instances: Vec<_> = plan.batches.iter().map(|b| b.instances.clone()).collect();
        assert_eq!(instances, [0..2, 2..3, 3..4, 4..5]);
        assert_eq!(plan.instances.len(), 5 * INSTANCE_BYTES);
        assert_eq!(plan.pictures.len(), 2);
    }

    #[test]
    fn flat_triangles_join_the_picture_beside_them() {
        let corner = |x: f32, y: f32| MeshVertex {
            at: [x, y],
            colour: [1.0, 0.0, 0.0, 1.0],
        };
        let draw = |paint| MeshDraw {
            paint,
            vertices: vec![corner(0.0, 0.0), corner(10.0, 0.0), corner(0.0, 10.0)],
            indices: vec![0, 1, 2],
        };
        let fill = |id| Paint::Picture {
            picture: PictureId(id),
            to_uv: Affine2::from_scale(Vec2::splat(0.1)),
            smooth: true,
            repeat: false,
        };
        let mesh = ShapeMesh {
            draws: vec![
                draw(Paint::Flat),
                draw(fill(1)),
                draw(Paint::Flat),
                draw(fill(2)),
            ],
            ..Default::default()
        };
        let mut geometry = Geometry::default();
        let parts = geometry.add(ShapeId(7), &mesh, &|id| {
            pixels(id.0.into(), 128, 128, [255; 4])
        });
        let ranges: Vec<_> = parts.iter().map(|part| part.indices.clone()).collect();
        assert_eq!(ranges, [6..15, 15..18]);
        assert!(matches!(
            parts[0].source,
            Source::Picture {
                key: 1,
                mips: true,
                ..
            }
        ));
        assert_eq!(geometry.vertices.len(), (4 + 12) * VERTEX_BYTES);
        // The same shape twice is one call for each part, in the right order.
        let shape = |x: f32| DrawOp::Shape {
            shape: ShapeId(7),
            at: Affine2::from_translation(Vec2::new(x, 0.0)),
            colour: ColourChange::NONE,
            blend: Blend::Normal,
        };
        let plan = plan_with(&mut geometry, vec![shape(0.0), shape(20.0)]);
        assert_eq!(plan.batches.len(), 4);
    }

    #[test]
    fn a_layer_is_finished_before_the_pass_that_shows_it() {
        let red = pixels(1, 4, 4, [255, 0, 0, 255]);
        let blur = Filter::Blur {
            blur: Vec2::new(5.0, 1.0),
            passes: 2,
        };
        let plan = plan(vec![
            picture(&red, [0.0, 0.0], [10.0, 10.0], Blend::Normal),
            begin([20.0, 20.0], [30.0, 30.0]),
            picture(&red, [20.0, 20.0], [30.0, 30.0], Blend::Normal),
            end(vec![blur], Blend::Add),
        ]);
        // The layer, two blurs across and none down, and the window.
        assert_eq!(plan.steps.len(), 4);
        let Step::Filter { into, .. } = plan.steps[2] else {
            panic!("the third step is a blur");
        };
        assert!(matches!(
            plan.steps[3],
            Step::Draw {
                resolve: Resolve::Window,
                clear: true,
                ..
            }
        ));
        let last = plan.batches.last().unwrap();
        assert_eq!((last.pipe, last.source), (Pipe::Add, Source::Layer(into)));
        // The layer has room for the blur: 10 pixels, and 5 on each side.
        assert_eq!(plan.textures[into].size, UVec2::new(64, 64));
    }

    #[test]
    fn a_blend_that_reads_below_gets_a_copy() {
        let red = pixels(1, 4, 4, [255, 0, 0, 255]);
        let blend = Blend::Multiply;
        let plan = plan(vec![
            // Nothing is below the first one.
            picture(&red, [0.0, 0.0], [10.0, 10.0], blend),
            picture(&red, [0.0, 0.0], [10.0, 10.0], blend),
            // This one is beside the others, so the copy is still right.
            picture(&red, [200.0, 0.0], [210.0, 10.0], blend),
            picture(&red, [0.0, 0.0], [10.0, 10.0], blend),
        ]);
        let window: Vec<_> = plan
            .batches
            .iter()
            .filter(|batch| matches!(batch.source, Source::Layer(_)))
            .collect();
        let found: Vec<_> = window.iter().map(|batch| batch.pipe).collect();
        let multiply = Pipe::Multiply;
        assert_eq!(found, [Pipe::Normal, multiply, multiply, multiply]);
        assert_eq!(window[0].below, None);
        assert_eq!(window[1].below, window[2].below);
        assert_ne!(window[2].below, window[3].below);
        let clears = plan
            .steps
            .iter()
            .filter(|step| matches!(step, Step::Draw { clear, params: 0, .. } if *clear));
        assert_eq!(clears.count(), 1);
    }

    #[test]
    fn masks_count_up_and_down() {
        let red = pixels(1, 4, 4, [255, 0, 0, 255]);
        let dot = || picture(&red, [0.0, 0.0], [10.0, 10.0], Blend::Normal);
        let plan = plan(vec![
            DrawOp::BeginMask,
            dot(),
            DrawOp::UseMask,
            dot(),
            DrawOp::BeginMask,
            dot(),
            DrawOp::UseMask,
            dot(),
            DrawOp::EndMask,
            DrawOp::EndMask,
            dot(),
        ]);
        let levels: Vec<_> = plan.batches.iter().map(|b| (b.pipe, b.level)).collect();
        assert_eq!(
            levels,
            [
                (Pipe::Mask, 0),
                (Pipe::Normal, 1),
                (Pipe::Mask, 1),
                (Pipe::Normal, 2),
                (Pipe::Unmask, 2),
                (Pipe::Unmask, 1),
                (Pipe::Normal, 0),
            ]
        );
        assert!(plan.textures.iter().any(|spec| spec.kind == Use::Stencil));
    }

    #[test]
    fn a_mask_ignores_the_layers_and_masks_in_its_shape() {
        let red = pixels(1, 4, 4, [255, 0, 0, 255]);
        let dot = || picture(&red, [0.0, 0.0], [10.0, 10.0], Blend::Add);
        let plan = plan(vec![
            DrawOp::BeginMask,
            begin([0.0, 0.0], [10.0, 10.0]),
            dot(),
            end(Vec::new(), Blend::Multiply),
            DrawOp::BeginMask,
            dot(),
            DrawOp::UseMask,
            dot(),
            DrawOp::EndMask,
            DrawOp::UseMask,
            DrawOp::EndMask,
        ]);
        assert_eq!(pipes(&plan), [Pipe::Mask, Pipe::Unmask]);
        assert_eq!(plan.batches[0].instances.len(), 2);
        assert_eq!(plan.steps.len(), 1);
    }

    #[test]
    fn textures_take_turns() {
        let red = pixels(1, 4, 4, [255, 0, 0, 255]);
        let mut ops = Vec::new();
        for _ in 0..5 {
            ops.push(begin([0.0, 0.0], [10.0, 10.0]));
            ops.push(picture(&red, [0.0, 0.0], [10.0, 10.0], Blend::Normal));
            let blur = Filter::Blur {
                blur: Vec2::splat(4.0),
                passes: 3,
            };
            ops.push(end(vec![blur], Blend::Normal));
        }
        let plan = plan(ops);
        let (places, made) = plan.share();
        assert_eq!(places.len(), plan.textures.len());
        for (place, spec) in places.iter().zip(&plan.textures) {
            assert_eq!(made[*place], *spec);
        }
        // The window, the samples of one layer, the five finished layers and
        // one more for the blurs.
        assert_eq!(made.len(), 8);
        // No step reads the texture that it writes.
        for step in &plan.steps {
            let mut used: Vec<usize> = plan
                .textures_of(step)
                .into_iter()
                .map(|texture| places[texture])
                .collect();
            let count = used.len();
            used.sort_unstable();
            used.dedup();
            assert_eq!(used.len(), count);
        }
    }

    /// The share of each pixel, from the left end of the box to the right one,
    /// as the shader adds them up.
    fn kernel(full: f32) -> Vec<f32> {
        let [[_, _, full, whole], [outer, last, weight, _]] =
            blur_params(full, Vec2::X).expect("a blur");
        let whole = whole as usize;
        let mut shares = vec![0.0; whole * 2 + 3];
        shares[0] += outer;
        // A sample between two pixels reads half of each.
        for share in &mut shares[1..=whole * 2] {
            *share += 1.0;
        }
        shares[whole * 2 + 1] += weight * (1.0 - last);
        shares[whole * 2 + 2] += weight * last;
        shares.iter().map(|share| share / full).collect()
    }

    #[test]
    fn a_blur_spreads_all_of_a_pixel_evenly() {
        assert!(blur_params(1.0, Vec2::X).is_none());
        assert!(blur_params(f32::NAN, Vec2::X).is_none());
        for full in [1.5, 2.0, 3.0, 4.4, 5.0, 20.0, 60.0] {
            let shares = kernel(full);
            let sum: f32 = shares.iter().sum();
            assert!((sum - 1.0).abs() < 0.01, "{full} adds up to {sum}");
            let count = shares.len();
            for at in 0..count {
                assert!((shares[at] - shares[count - 1 - at]).abs() < 1e-4);
            }
        }
        assert_eq!(kernel(3.0), [1.0 / 3.0; 3]);
    }

    #[test]
    fn a_filter_reaches_as_far_as_it_blurs() {
        let shadow = Filter::Shadow {
            colour: [0.0, 0.0, 0.0, 1.0],
            blur: Vec2::new(5.0, 2.0),
            angle: 0.0,
            distance: 4.0,
            strength: 1.0,
            passes: 3,
        };
        assert_eq!(reach(&shadow, Vec2::ONE), Vec2::new(10.0, 3.0));
        assert_eq!(reach(&shadow, Vec2::splat(2.0)), Vec2::new(23.0, 6.0));
    }

    #[test]
    fn a_colour_matrix_keeps_its_rows() {
        let mut matrix = [0.0; 20];
        matrix[1] = 0.5;
        matrix[4] = 51.0;
        matrix[18] = 1.0;
        let params = matrix_params(&matrix);
        assert_eq!(params[0], [0.0, 0.5, 0.0, 0.0]);
        assert_eq!(params[3], [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(params[4], [0.2, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn only_text_moves_to_whole_pixels() {
        let at = Affine2::from_scale_angle_translation(Vec2::splat(4.0), 0.0, Vec2::splat(1.4));
        let plain = pixels(1, 4, 4, [255; 4]);
        assert_eq!(snapped(&plain, at).translation, Vec2::splat(1.4));
        let text = pixels(u64::MAX, 4, 4, [255; 4]);
        assert_eq!(snapped(&text, at).translation, Vec2::ONE);
        let larger = pixels(u64::MAX, 8, 8, [255; 4]);
        assert_eq!(snapped(&larger, at).translation, Vec2::splat(1.4));
    }

    /// Flash's blends on straight colours, written out. The result is
    /// premultiplied.
    fn blended(blend: Blend, above: [f32; 4], below: [f32; 4]) -> [f32; 4] {
        let (a, b) = (above[3], below[3]);
        let mut out = [0.0, 0.0, 0.0, a + b * (1.0 - a)];
        for channel in 0..3 {
            let (s, d) = (above[channel], below[channel]);
            let mixed = match blend {
                Blend::Normal => s,
                Blend::Add => {
                    out[channel] = (s * a + d * b).min(1.0);
                    continue;
                }
                Blend::Multiply => s * d,
                Blend::Darken => s.min(d),
                Blend::Lighten => s.max(d),
            };
            out[channel] = s * a * (1.0 - b) + d * b * (1.0 - a) + mixed * a * b;
        }
        out
    }

    #[test]
    fn blends_of_solid_and_clear_colours() {
        let (grey, orange) = ([0.5, 0.5, 0.5, 1.0], [1.0, 0.25, 0.0, 1.0]);
        assert_eq!(
            blended(Blend::Multiply, grey, orange),
            [0.5, 0.125, 0.0, 1.0]
        );
        assert_eq!(blended(Blend::Darken, grey, orange), [0.5, 0.25, 0.0, 1.0]);
        assert_eq!(blended(Blend::Lighten, grey, orange), [1.0, 0.5, 0.5, 1.0]);
        assert_eq!(blended(Blend::Add, grey, orange), [1.0, 0.75, 0.5, 1.0]);
        for blend in [Blend::Multiply, Blend::Darken, Blend::Lighten] {
            assert_eq!(blended(blend, [0.0; 4], orange), orange);
            assert_eq!(blended(blend, orange, [0.0; 4]), orange);
        }
    }

    #[test]
    fn colours_are_multiplied_by_their_alpha() {
        assert_eq!(
            premultiplied(&[255, 128, 0, 128, 9, 8, 7, 255]),
            [128, 64, 0, 128, 9, 8, 7, 255]
        );
    }

    /// Draws blends, a mask, a blur and a shadow and checks their pixels.
    ///
    /// `cargo test -p openhero the_graphics_card_draws_the_list -- --ignored`
    #[test]
    #[ignore = "needs a graphics driver"]
    fn the_graphics_card_draws_the_list() {
        let (above, below) = ([204, 102, 51, 128], [51, 153, 255, 255]);
        let top = pixels(1, 4, 4, above);
        let bottom = pixels(2, 4, 4, below);
        let blends = [
            Blend::Normal,
            Blend::Add,
            Blend::Multiply,
            Blend::Darken,
            Blend::Lighten,
        ];
        let mut ops = Vec::new();
        for (at, blend) in blends.into_iter().enumerate() {
            let x = at as f32 * 20.0;
            ops.push(picture(&bottom, [x, 0.0], [x + 16.0, 16.0], Blend::Normal));
            ops.push(picture(&top, [x, 0.0], [x + 16.0, 16.0], blend));
        }
        // A mask over the left half of a picture, and a picture after it.
        ops.extend([
            DrawOp::BeginMask,
            picture(&bottom, [0.0, 32.0], [8.0, 48.0], Blend::Normal),
            DrawOp::UseMask,
            picture(&bottom, [0.0, 32.0], [16.0, 48.0], Blend::Normal),
            DrawOp::EndMask,
            picture(&bottom, [20.0, 32.0], [36.0, 48.0], Blend::Normal),
        ]);
        // A blurred layer and one with a shadow to its right.
        let white = pixels(3, 4, 4, [255; 4]);
        let blur = Filter::Blur {
            blur: Vec2::new(5.0, 1.0),
            passes: 1,
        };
        let shadow = Filter::Shadow {
            colour: [1.0, 0.0, 0.0, 1.0],
            blur: Vec2::ZERO,
            angle: 0.0,
            distance: 6.0,
            strength: 1.0,
            passes: 1,
        };
        ops.extend([
            begin([100.0, 32.0], [110.0, 42.0]),
            picture(&white, [100.0, 32.0], [110.0, 42.0], Blend::Normal),
            end(vec![blur], Blend::Normal),
            begin([140.0, 32.0], [150.0, 42.0]),
            picture(&white, [140.0, 32.0], [150.0, 42.0], Blend::Normal),
            end(vec![shadow], Blend::Normal),
        ]);
        // A large picture of thin stripes, drawn small.
        let stripes = Arc::new(Pixels {
            key: 4,
            width: 256,
            height: 256,
            rgba: (0..256 * 256)
                .flat_map(|at| {
                    if at % 2 == 0 {
                        [255; 4]
                    } else {
                        [0, 0, 0, 255]
                    }
                })
                .collect(),
        });
        ops.push(picture(
            &stripes,
            [200.0, 32.0],
            [216.0, 48.0],
            Blend::Normal,
        ));

        // A width whose rows need padding.
        let size = UVec2::new(250, 64);
        let list = DrawList { ops, revision: 1 };
        let found = draw_to_pixels(Arc::new(library()), list, size);
        assert_eq!(found.len(), (size.x * size.y * 4) as usize);
        let at = |x: usize, y: usize| {
            let at = (y * size.x as usize + x) * 4;
            [0, 1, 2, 3].map(|channel| found[at + channel])
        };
        let near = |x: usize, y: usize, want: [f32; 4]| {
            for (got, want) in at(x, y).into_iter().zip(want) {
                let off = (f32::from(got) - want * 255.0).abs();
                assert!(off <= 2.5, "{x}, {y} is {:?} and not {want}", at(x, y));
            }
        };
        let unit = |colour: [u8; 4]| colour.map(|value| f32::from(value) / 255.0);
        for (at, blend) in blends.into_iter().enumerate() {
            near(at * 20 + 8, 8, blended(blend, unit(above), unit(below)));
            near(at * 20 + 18, 8, [0.0; 4]);
        }
        near(4, 40, unit(below));
        near(12, 40, [0.0; 4]);
        near(28, 40, unit(below));
        // The blur's box is 5 pixels wide.
        near(105, 36, [1.0; 4]);
        near(100, 36, [0.6; 4]);
        near(98, 36, [0.2; 4]);
        near(96, 36, [0.0; 4]);
        near(145, 36, [1.0; 4]);
        near(153, 36, [1.0, 0.0, 0.0, 1.0]);
        near(158, 36, [0.0; 4]);
        near(208, 40, [0.5, 0.5, 0.5, 1.0]);
    }
}
