//! SWTOR's hover glow: a thin blue-purple rim around the character under the
//! mouse, gone when the mouse leaves.
//!
//! The hovered body's meshes are put on [`GLOW_LAYER`] as well as their own
//! layers. A second camera, kept on the main camera's place and lens, draws
//! only that layer into a mask the size of the window, and a full-window UI
//! node under the nameplates draws the rim where the mask's edge is
//! (`hover_glow.wgsl`).

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, TextureDimension, TextureFormat, TextureUsages,
};
use bevy::shader::ShaderRef;
use bevy::window::PrimaryWindow;
use viewer::MainCamera;
use viewer_bodies::{Body, SkinnedBody};

use crate::Game;
use crate::combat_input::{Pick, hovered};

/// The layer only the glow's mask camera draws.
pub const GLOW_LAYER: usize = 3;

/// The rim's colour: SWTOR's blue-purple.
const RIM: LinearRgba = LinearRgba::new(0.45, 0.42, 1.0, 0.95);

/// What the glow draws into and who it is on.
#[derive(Resource)]
struct Glow {
    mask: Handle<Image>,
    size: UVec2,
    node: Entity,
    /// The glowing body's root, and its meshes with the layers they had.
    on: Option<(Entity, Vec<(Entity, Option<RenderLayers>)>)>,
}

#[derive(Component)]
struct GlowCamera;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct GlowMaterial {
    #[texture(0)]
    #[sampler(1)]
    mask: Handle<Image>,
    #[uniform(2)]
    color: LinearRgba,
}

impl UiMaterial for GlowMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://openhero/hover_glow.wgsl".into()
    }
}

pub struct HoverGlowPlugin;

impl Plugin for HoverGlowPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "hover_glow.wgsl");
        app.add_plugins(UiMaterialPlugin::<GlowMaterial>::default())
            .add_systems(Startup, setup)
            .add_systems(Update, (fit, mark).chain().after(viewer::Stage::Input))
            .add_systems(
                PostUpdate,
                follow.before(bevy::transform::TransformSystems::Propagate),
            );
    }
}

fn mask_image(size: UVec2) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: size.x.max(1),
            height: size.y.max(1),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage |=
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    image
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let size = UVec2::splat(16);
    let image = mask_image(size);
    let mask = images.add(image);
    commands.spawn((
        GlowCamera,
        Camera3d::default(),
        Camera {
            order: -1,
            is_active: false,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
        RenderTarget::Image(ImageRenderTarget {
            handle: mask.clone(),
            scale_factor: 1.0,
        }),
        Projection::default(),
        Transform::default(),
        RenderLayers::layer(GLOW_LAYER),
        Msaa::Off,
        Tonemapping::None,
    ));
    let node = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            MaterialNode(materials.add(GlowMaterial {
                mask: mask.clone(),
                color: RIM,
            })),
            // Under the nameplates (-3) and the HUD (-1).
            GlobalZIndex(-4),
            Visibility::Hidden,
        ))
        .id();
    commands.insert_resource(Glow {
        mask,
        size,
        node,
        on: None,
    });
}

/// Keeps the mask the window's size.
fn fit(
    mut glow: ResMut<Glow>,
    mut images: ResMut<Assets<Image>>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let Ok(window) = windows.single() else { return };
    let size = UVec2::new(window.physical_width(), window.physical_height());
    if size == glow.size || size.x == 0 || size.y == 0 {
        return;
    }
    glow.size = size;
    let image = mask_image(size);
    if let Some(mut old) = images.get_mut(&glow.mask) {
        *old = image;
    }
}

/// Puts the hovered body on the glow's layer, and takes the last one off.
#[allow(clippy::too_many_arguments)]
fn mark(
    mut commands: Commands,
    mut glow: ResMut<Glow>,
    game: Res<Game>,
    bodies: Query<(Entity, Option<&Body>, &GlobalTransform), With<SkinnedBody>>,
    children: Query<&Children>,
    meshes: Query<Option<&RenderLayers>, With<Mesh3d>>,
    mut cameras: Query<&mut Camera, With<GlowCamera>>,
    mut shown: Query<&mut Visibility>,
) {
    let root = match hovered() {
        // A corpse answers the pointer only while it holds loot.
        Some(Pick::Unit(id) | Pick::Corpse(id)) if id != viewer::PLAYER => bodies
            .iter()
            .find(|(_, b, _)| b.is_some_and(|b| b.0 == id))
            .map(|(e, _, _)| e),
        Some(Pick::Npc(i)) => game.npcs.get(i).and_then(|npc| {
            let at = viewer::to_bevy(npc.position);
            bodies
                .iter()
                .filter(|(_, b, _)| b.is_none())
                .map(|(e, _, t)| (e, t.translation().distance(at)))
                .filter(|(_, d)| *d <= 2.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(e, _)| e)
        }),
        _ => None,
    };
    if glow.on.as_ref().map(|(e, _)| *e) == root {
        return;
    }
    // The last body gets its own layers back.
    if let Some((_, pieces)) = glow.on.take() {
        for (e, layers) in pieces {
            if let Ok(mut entity) = commands.get_entity(e) {
                match layers {
                    Some(l) => entity.insert(l),
                    None => entity.remove::<RenderLayers>(),
                };
            }
        }
    }
    if let Some(root) = root {
        let mut pieces = Vec::new();
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if let Ok(layers) = meshes.get(e) {
                let had = layers.cloned();
                let with = had.clone().unwrap_or_default().with(GLOW_LAYER);
                commands.entity(e).insert(with);
                pieces.push((e, had));
            }
            if let Ok(ch) = children.get(e) {
                stack.extend(ch.iter());
            }
        }
        debug!("hover glow: on {root} ({} meshes)", pieces.len());
        glow.on = Some((root, pieces));
    }
    let on = glow.on.is_some();
    for mut camera in &mut cameras {
        camera.is_active = on;
    }
    if let Ok(mut v) = shown.get_mut(glow.node) {
        *v = if on {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}

/// Keeps the mask camera where the main camera is, with its lens.
fn follow(
    main: Query<(&Transform, &Projection), (With<MainCamera>, Without<GlowCamera>)>,
    mut glow: Query<(&mut Transform, &mut Projection), With<GlowCamera>>,
) {
    let Ok((at, lens)) = main.single() else {
        return;
    };
    for (mut t, mut p) in &mut glow {
        *t = *at;
        *p = lens.clone();
    }
}
