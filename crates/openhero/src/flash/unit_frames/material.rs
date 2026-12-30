//! Draws cast bars and nameplates with Bevy.
//!
//! One frame on the screen is one entity with a [`FrameSurface`]. It has one
//! interface node, one material and one draw call, whatever the number of
//! parts in it. The material holds the frame's [`DrawList`], and the shader
//! in `frames.wgsl` walks the list for each pixel.
//!
//! The parts are blended in the shader instead of on the screen for two
//! reasons. Flash blends sRGB values and the screen blends linear light, so
//! separate nodes would give other colours where parts overlap. A node for
//! each part would also cost far more entities, layout work and draw calls.
//!
//! A frame that does not change costs only a comparison. A nameplate that
//! moves or changes its size on the screen changes only its node's transform.
//! Its list and its material stay as they are.

use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilitySystems;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, BlendState, Extent3d, RenderPipelineDescriptor, ShaderType, TextureDimension,
    TextureFormat,
};
use bevy::shader::ShaderRef;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use bevy::ui::{UiScale, UiSystems};
use bevy::window::PrimaryWindow;

use super::art::{ArtLibrary, Picture, ShelfPacker, blit, log_once};
use super::clips::{ClipTree, DrawList, Texture, View};
use super::text::{Font, FontStyle};

/// The most parts one frame can show. The shader has the same number.
const MAX_ITEMS: usize = 24;
/// A frame's node starts and ends on a multiple of this many of the movie's
/// pixels, so a bar that grows does not need a new layout every time.
const AREA_STEP: f32 = 8.0;
/// Room around the parts for their smoothed edges.
const AREA_EDGE: f32 = 2.0;

/// Loads the artwork and draws every [`FrameSurface`].
pub(crate) struct FrameKitPlugin;

impl Plugin for FrameKitPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "frames.wgsl");
        app.add_plugins(UiMaterialPlugin::<FrameMaterial>::default())
            .add_systems(Update, load_kit.run_if(not(resource_exists::<FrameKit>)))
            .add_systems(
                PostUpdate,
                draw_surfaces
                    .before(UiSystems::Prepare)
                    .before(VisibilitySystems::VisibilityPropagate)
                    // A changed picture then reaches the screen in this frame.
                    .before(bevy::asset::AssetEventSystems),
            );
    }
}

/// The artwork, the font and the colours of SWTOR's interface. It appears a
/// moment after the installation is open, when the background task has read
/// them.
#[derive(Resource)]
pub(crate) struct FrameKit {
    game: Arc<flash_hud::GameData>,
    art: Arc<ArtLibrary>,
    font: Arc<Font>,
    colours: Vec<String>,
    atlas: Handle<Image>,
    atlas_size: Vec2,
    /// An empty texture for frames with no text and no icon.
    blank: Handle<Image>,
}

impl FrameKit {
    /// A new copy of one of the clips in [`super::art`], such as
    /// [`super::art::NAMEPLATE`].
    pub(crate) fn tree(&self, symbol: (&str, &str)) -> ClipTree {
        ClipTree::new(self.art.clone(), self.font.clone(), symbol)
    }

    /// The colour of one of SWTOR's numbered text styles.
    pub(crate) fn colour(&self, style: FontStyle) -> [u8; 3] {
        style.colour(&self.colours)
    }

    /// An ability's icon at the size SWTOR's cast bars ask for. `name` is the
    /// icon's file name without its ending. This can read the installation,
    /// so call it once when a cast starts.
    pub(crate) fn icon(&self, name: &str) -> Option<Arc<Picture>> {
        let address = format!("img://gfx/icons/{name}.dds:52,52");
        let image = self.game.image(&address)?;
        let picture = Picture::from_straight(image.width, image.height, image.rgba.clone());
        Some(Arc::new(picture))
    }
}

/// What the background task reads.
struct Loaded {
    game: Arc<flash_hud::GameData>,
    art: ArtLibrary,
    font: Font,
    colours: Vec<String>,
}

fn read_all(install: Arc<tor_vfs::Install>) -> Loaded {
    let game = flash_hud::GameData::from_install(install);
    let font = game
        .font_library_arc()
        .ok_or_else(|| "the font library is missing".to_string())
        .and_then(|library| Font::read(&library))
        .unwrap_or_else(|error| {
            log_once(error);
            Font::default()
        });
    let art = ArtLibrary::load(&|name| game.movie(name));
    let colours = game.colour_table();
    // The movies' texture sheets are packed into the atlas by now.
    game.clear_startup_caches();
    Loaded {
        game,
        art,
        font,
        colours,
    }
}

fn load_kit(
    mut commands: Commands,
    install: Option<Res<viewer::SharedInstall>>,
    mut task: Local<Option<Task<Loaded>>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(running) = task.as_mut() else {
        if let Some(install) = install {
            let install = install.0.clone();
            *task = Some(AsyncComputeTaskPool::get().spawn(async move { read_all(install) }));
        }
        return;
    };
    let Some(mut loaded) = block_on(poll_once(running)) else {
        return;
    };
    *task = None;
    let size = (loaded.art.atlas.width, loaded.art.atlas.height);
    // The graphics card gets the only copy of the atlas.
    let pixels = std::mem::take(&mut loaded.art.atlas.rgba);
    let atlas = images.add(sheet_image(size, pixels, RenderAssetUsages::RENDER_WORLD));
    let blank = images.add(sheet_image(
        (1, 1),
        vec![0; 4],
        RenderAssetUsages::RENDER_WORLD,
    ));
    commands.insert_resource(FrameKit {
        game: loaded.game,
        art: Arc::new(loaded.art),
        font: Arc::new(loaded.font),
        colours: loaded.colours,
        atlas,
        atlas_size: Vec2::new(size.0 as f32, size.1 as f32),
        blank,
    });
}

/// A texture whose sRGB values reach the shader unchanged.
fn sheet_image(size: (u32, u32), pixels: Vec<u8>, usage: RenderAssetUsages) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8Unorm,
        usage,
    );
    image.sampler = ImageSampler::linear();
    image
}

/// One part of a frame, as the shader reads it.
#[derive(Clone, Copy, Default, ShaderType)]
struct GpuItem {
    rect: Vec4,
    clip: Vec4,
    part: Vec4,
    cuts_x: Vec4,
    cuts_y: Vec4,
    mul: Vec4,
    add: Vec4,
    info: Vec4,
}

/// A whole frame, as the shader reads it.
#[derive(Clone, ShaderType)]
struct GpuFrame {
    area: Vec4,
    count: Vec4,
    items: [GpuItem; MAX_ITEMS],
}

/// Draws one frame. Its output is premultiplied.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub(crate) struct FrameMaterial {
    #[uniform(0)]
    frame: GpuFrame,
    #[texture(1)]
    #[sampler(2)]
    atlas: Handle<Image>,
    #[texture(3)]
    #[sampler(4)]
    own: Handle<Image>,
}

impl UiMaterial for FrameMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://openhero/flash/unit_frames/frames.wgsl".into()
    }

    fn specialize(descriptor: &mut RenderPipelineDescriptor, _key: UiMaterialKey<Self>) {
        if let Some(fragment) = descriptor.fragment.as_mut()
            && let Some(Some(target)) = fragment.targets.first_mut()
        {
            target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        }
    }
}

/// One frame on the screen. Change the tree and the public fields. Everything
/// else about the entity is kept up to date from them.
#[derive(Component)]
pub(crate) struct FrameSurface {
    pub(crate) tree: ClipTree,
    /// Where the clip's origin is in the window, in physical pixels.
    pub(crate) position: Vec2,
    /// Physical pixels for each of the movie's pixels.
    pub(crate) scale: f32,
    pub(crate) visible: bool,
    /// The frame follows something in the world. Its text is drawn at one of
    /// a few sizes and scaled from there, so moving costs almost nothing.
    /// The text of a frame that stays in place is drawn at its exact size.
    follows: bool,
    painted: Painted,
}

/// What the frame's node and material show now.
#[derive(Default)]
struct Painted {
    view: Option<View>,
    /// The part of the clip that the node covers. Empty with nothing to show.
    area: Option<Rect>,
    material: Option<Handle<FrameMaterial>>,
    own: Option<Handle<Image>>,
    own_size: (u32, u32),
    /// The pictures on the frame's own texture, and where they are.
    pictures: Vec<u64>,
    places: Vec<Option<(u32, u32)>>,
}

impl FrameSurface {
    /// Everything to spawn for a frame. `layer` is its place among all of the
    /// program's interface, and `order` its place among the frames of that
    /// layer. Higher numbers are in front. The frame is hidden until
    /// `visible` is set.
    pub(crate) fn bundle(tree: ClipTree, layer: i32, order: i32, follows: bool) -> impl Bundle {
        (
            Self {
                tree,
                position: Vec2::ZERO,
                scale: 1.0,
                visible: false,
                follows,
                painted: Painted::default(),
            },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            UiTransform::default(),
            Visibility::Hidden,
            GlobalZIndex(layer),
            ZIndex(order),
        )
    }

    /// Where the list of parts has to be drawn for.
    fn wanted_view(&self) -> View {
        if self.follows {
            let now = self.painted.view.map_or(0.0, |view| view.scale);
            View {
                scale: text_scale(now, self.scale),
                origin: Vec2::ZERO,
            }
        } else {
            View {
                scale: self.scale,
                origin: self.position,
            }
        }
    }
}

/// The scale to draw a moving frame's text at, in quarter steps. The text is
/// never enlarged, and it keeps its present scale while that is close enough.
fn text_scale(now: f32, wanted: f32) -> f32 {
    const STEP: f32 = 0.25;
    let next = (wanted / STEP).ceil().max(1.0) * STEP;
    if now >= wanted && now - next <= STEP {
        now
    } else {
        next
    }
}

/// The node's rectangle around everything a list shows.
fn node_area(bounds: Rect) -> Rect {
    Rect {
        min: ((bounds.min - AREA_EDGE) / AREA_STEP).floor() * AREA_STEP,
        max: ((bounds.max + AREA_EDGE) / AREA_STEP).ceil() * AREA_STEP,
    }
}

/// How far to move a node that lies in the window's corner with one physical
/// pixel for each of the movie's. Bevy scales a node around its middle.
fn node_offset(area: Rect, position: Vec2, scale: f32) -> Vec2 {
    position + area.min * scale + area.size() * (scale - 1.0) * 0.5
}

pub(crate) fn draw_surfaces(
    mut commands: Commands,
    kit: Option<Res<FrameKit>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    mut materials: ResMut<Assets<FrameMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut surfaces: Query<(
        Entity,
        &mut FrameSurface,
        &mut Node,
        &mut UiTransform,
        &mut Visibility,
    )>,
) {
    let (Some(kit), Ok(window)) = (kit, windows.single()) else {
        return;
    };
    // Bevy multiplies its own pixels by this to get physical ones.
    let factor = (window.scale_factor() * ui_scale.0).max(1e-3);
    for (entity, mut surface, mut node, mut transform, mut visibility) in &mut surfaces {
        let surface = &mut *surface;
        let shown = surface.visible && surface.scale > 0.0;
        if shown {
            let view = surface.wanted_view();
            if surface.tree.is_dirty() || surface.painted.view != Some(view) {
                let list = surface.tree.paint(view);
                surface.painted.view = Some(view);
                let had_material = surface.painted.material.is_some();
                update_material(
                    &mut surface.painted,
                    &list,
                    &kit,
                    &mut materials,
                    &mut images,
                );
                if !had_material && let Some(material) = &surface.painted.material {
                    commands
                        .entity(entity)
                        .insert(MaterialNode(material.clone()));
                }
            }
        }
        let area = surface.painted.area.filter(|_| shown);
        visibility.set_if_neq(if area.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        let Some(area) = area else { continue };
        let size = area.size() / factor;
        let (width, height) = (Val::Px(size.x), Val::Px(size.y));
        if node.width != width || node.height != height {
            node.width = width;
            node.height = height;
        }
        let offset = node_offset(area, surface.position, surface.scale) / factor;
        transform.set_if_neq(UiTransform {
            translation: Val2::px(offset.x, offset.y),
            scale: Vec2::splat(surface.scale),
            ..default()
        });
    }
}

/// Bring a frame's material and its own texture up to date with its list.
fn update_material(
    painted: &mut Painted,
    list: &DrawList,
    kit: &FrameKit,
    materials: &mut Assets<FrameMaterial>,
    images: &mut Assets<Image>,
) {
    painted.area = list.bounds().map(node_area);
    let Some(area) = painted.area else { return };
    let ids = list.pictures.iter().map(|picture| picture.id);
    if !ids.clone().eq(painted.pictures.iter().copied()) {
        painted.pictures = ids.collect();
        if !list.pictures.is_empty() {
            let (size, pixels, places) = pack(&list.pictures, painted.own_size);
            painted.places = places;
            painted.own_size = size;
            let image = sheet_image(size, pixels, RenderAssetUsages::default());
            if let Some(mut old) = painted.own.as_ref().and_then(|own| images.get_mut(own)) {
                *old = image;
            } else {
                painted.own = Some(images.add(image));
            }
        }
    }
    let frame = gpu_frame(list, area, painted, kit.atlas_size);
    let own = painted.own.as_ref().unwrap_or(&kit.blank).clone();
    // The material is written even when only the texture changed, because its
    // binding can still point at a texture of another size.
    let known = painted.material.as_ref();
    if let Some(mut material) = known.and_then(|known| materials.get_mut(known)) {
        material.frame = frame;
        material.own = own;
    } else {
        painted.material = Some(materials.add(FrameMaterial {
            frame,
            atlas: kit.atlas.clone(),
            own,
        }));
    }
}

/// Put a frame's texts and icons on one sheet that is at least `least` in
/// size. A sheet that keeps its size keeps its texture on the graphics card.
fn pack(
    pictures: &[Arc<Picture>],
    least: (u32, u32),
) -> ((u32, u32), Vec<u8>, Vec<Option<(u32, u32)>>) {
    let widest = pictures.iter().map(|p| p.width + 2).max().unwrap_or(1);
    let width = widest.next_power_of_two().max(least.0).max(64);
    let mut packer = ShelfPacker::new(width);
    let places: Vec<_> = pictures
        .iter()
        .map(|p| packer.place(p.width, p.height))
        .collect();
    let height = packer.height().next_power_of_two().max(least.1).max(32);
    let mut sheet = vec![0; width as usize * height as usize * 4];
    for (picture, place) in pictures.iter().zip(&places) {
        if let Some(at) = place {
            blit(&mut sheet, width, *at, picture);
        }
    }
    ((width, height), sheet, places)
}

fn corners(rect: Rect) -> Vec4 {
    Vec4::new(rect.min.x, rect.min.y, rect.max.x, rect.max.y)
}

fn gpu_frame(list: &DrawList, area: Rect, painted: &Painted, atlas_size: Vec2) -> GpuFrame {
    if list.items.len() > MAX_ITEMS {
        log_once(format!(
            "a frame has {} parts, and only the first {MAX_ITEMS} are drawn",
            list.items.len()
        ));
    }
    let own_size = Vec2::new(painted.own_size.0 as f32, painted.own_size.1 as f32);
    let mut items = [GpuItem::default(); MAX_ITEMS];
    let count = list.items.len().min(MAX_ITEMS);
    for (out, item) in items.iter_mut().zip(&list.items) {
        let (kind, part) = match item.texture {
            Texture::Flat => (0.0, Rect::default()),
            Texture::Atlas => (
                1.0,
                Rect {
                    min: item.part.min / atlas_size,
                    max: item.part.max / atlas_size,
                },
            ),
            Texture::Own(number) => {
                let place = painted.places.get(number).copied().flatten();
                let Some((x, y)) = place else { continue };
                let at = Vec2::new(x as f32, y as f32);
                (
                    2.0,
                    Rect {
                        min: (item.part.min + at) / own_size,
                        max: (item.part.max + at) / own_size,
                    },
                )
            }
        };
        let cuts = item.cuts.map(|cuts| {
            let ([a, b], [c, d]) = (cuts.shown, cuts.source);
            Vec4::new(a, b, c, d)
        });
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        *out = GpuItem {
            rect: corners(item.rect),
            clip: corners(item.clip),
            part: corners(part),
            cuts_x: cuts[0],
            cuts_y: cuts[1],
            mul: item.mul,
            add: item.add,
            info: Vec4::new(
                kind,
                flag(item.additive),
                flag(item.flip[0]),
                flag(item.flip[1]),
            ),
        };
    }
    GpuFrame {
        area: area.min.extend(area.width()).extend(area.height()),
        count: Vec4::new(count as f32, 0.0, 0.0, 0.0),
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::super::clips::tests::{picture_shape, placement, sprite, tree};
    use super::*;

    #[test]
    fn the_shader_reads_as_many_parts_as_a_frame_has() {
        let source = include_str!("frames.wgsl");
        assert!(source.contains(&format!("array<Item, {MAX_ITEMS}>")));
        // The import is Bevy's own, so the test stands in for it.
        let source = source.replace(
            "#import bevy_ui::ui_vertex_output::UiVertexOutput",
            "struct UiVertexOutput {
                @location(0) uv: vec2<f32>,
                @builtin(position) position: vec4<f32>,
            }",
        );
        let module = naga::front::wgsl::parse_str(&source).expect("the shader does not parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("the shader is not valid");
        assert_eq!(GpuItem::min_size().get(), 128);
    }

    #[test]
    fn a_scaled_node_lands_on_its_place() {
        let area = Rect::new(-16.0, -8.0, 48.0, 24.0);
        let (position, scale) = (Vec2::new(100.0, 200.0), 0.5);
        let middle = node_offset(area, position, scale) + area.size() * 0.5;
        let corner = middle - area.size() * scale * 0.5;
        assert!((corner - (position + area.min * scale)).length() < 1e-4);
    }

    #[test]
    fn a_node_covers_its_parts_in_whole_steps() {
        let area = node_area(Rect::new(-80.0, 0.0, 79.0, 13.0));
        assert_eq!(area, Rect::new(-88.0, -8.0, 88.0, 16.0));
    }

    #[test]
    fn moving_text_keeps_its_scale_for_small_changes() {
        assert_eq!(text_scale(0.0, 0.6), 0.75);
        assert_eq!(text_scale(0.75, 0.7), 0.75);
        assert_eq!(text_scale(0.75, 0.49), 0.75);
        assert_eq!(text_scale(0.75, 0.24), 0.25);
        assert_eq!(text_scale(0.75, 0.8), 1.0);
    }

    #[test]
    fn a_sheet_never_becomes_smaller() {
        let picture = |w: u32, h: u32| Arc::new(Picture::new(w, h, Vec::new()));
        let (size, pixels, places) = pack(&[picture(100, 20), picture(30, 20)], (0, 0));
        assert_eq!(size, (128, 64));
        assert_eq!(pixels.len(), 128 * 64 * 4);
        assert_eq!(places, vec![Some((1, 1)), Some((1, 23))]);
        let (size, _, _) = pack(&[picture(4, 4)], size);
        assert_eq!(size, (128, 64));
    }

    #[test]
    fn parts_reach_the_shader_in_order() {
        let characters = vec![
            picture_shape(20.0, 10.0),
            sprite(vec![placement(1, 0, ""), placement(2, 0, "")]),
        ];
        let list = tree(characters, 1).paint(View {
            scale: 1.0,
            origin: Vec2::ZERO,
        });
        let area = Rect::new(-8.0, -8.0, 24.0, 16.0);
        let frame = gpu_frame(&list, area, &Painted::default(), Vec2::new(40.0, 20.0));
        assert_eq!(frame.count.x, 2.0);
        assert_eq!(frame.area, Vec4::new(-8.0, -8.0, 32.0, 24.0));
        assert_eq!(frame.items[0].part, Vec4::new(0.0, 0.0, 0.5, 0.5));
        assert_eq!(frame.items[2].info, Vec4::ZERO);
    }
}
