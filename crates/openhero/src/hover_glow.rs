//! SWTOR's hover glow: a thin blue-purple rim around the character under the
//! mouse, gone when the mouse leaves.
//!
//! The hovered body's meshes are put on [`GLOW_LAYER`] as well as their own
//! layers. A second camera, kept on the main camera's place and lens, draws
//! only that layer into a mask the size of the window, and a full-window UI
//! node under the nameplates draws the rim where the mask's edge is
//! (`hover_glow.wgsl`).

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::camera::primitives::Aabb;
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

/// Visual state category for the hovered actor silhouette rim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HoverKind {
    Hostile,
    Neutral,
    Friendly,
    Focus,
    /// ESO-style Action Mode Target Focus (`Tab` / `Action::LockTarget`): bright white outline.
    TargetFocus,
    LootCorpse,
    Interactable,
}

/// Returns the SWTOR silhouette rim colour for `kind`.
pub(crate) fn rim_color(kind: HoverKind) -> LinearRgba {
    match kind {
        HoverKind::Hostile => LinearRgba::new(0.88, 0.012, 0.012, 0.95),
        HoverKind::Neutral => LinearRgba::new(1.0, 0.84, 0.18, 0.95),
        HoverKind::Friendly => LinearRgba::new(0.05, 0.22, 1.0, 0.95),
        HoverKind::Focus => LinearRgba::new(0.22, 0.80, 1.0, 0.95),
        HoverKind::TargetFocus => LinearRgba::new(1.0, 1.0, 1.0, 1.0),
        HoverKind::LootCorpse => LinearRgba::new(1.0, 0.86, 0.28, 0.95),
        HoverKind::Interactable => LinearRgba::new(0.45, 0.42, 1.0, 0.95),
    }
}

/// What the glow draws into and who it is on.
#[derive(Resource)]
struct Glow {
    mask: Handle<Image>,
    material: Handle<GlowMaterial>,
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
    #[uniform(3)]
    uv_rect: Vec4,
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
                (
                    follow.before(bevy::transform::TransformSystems::Propagate),
                    project_glow_rect.after(bevy::transform::TransformSystems::Propagate),
                ),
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
    let material = materials.add(GlowMaterial {
        mask: mask.clone(),
        color: rim_color(HoverKind::Interactable),
        uv_rect: Vec4::new(0.0, 0.0, 1.0, 1.0),
    });
    let node = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            MaterialNode(material.clone()),
            // Under the nameplates (-3) and the HUD (-1).
            GlobalZIndex(-4),
            Visibility::Hidden,
        ))
        .id();
    commands.insert_resource(Glow {
        mask,
        material,
        size,
        node,
        on: None,
    });
}

/// Keeps the mask at the window's full physical resolution for crisp outlines.
fn fit(
    mut glow: ResMut<Glow>,
    mut images: ResMut<Assets<Image>>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let Ok(window) = windows.single() else { return };
    let phys = UVec2::new(window.physical_width(), window.physical_height());
    if phys.x == 0 || phys.y == 0 {
        return;
    }
    let size = UVec2::new(phys.x.max(1), phys.y.max(1));
    if size == glow.size {
        return;
    }
    glow.size = size;
    let image = mask_image(size);
    if let Some(mut old) = images.get_mut(&glow.mask) {
        *old = image;
    }
}

/// Puts the hovered body on the glow's layer, sets its state rim colour, and
/// takes the last one off.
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
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let picked: Option<(Entity, HoverKind)> = match hovered() {
        Some(Pick::Corpse(id)) if id != viewer::PLAYER => bodies
            .iter()
            .find(|(_, b, _)| b.is_some_and(|b| b.0 == id))
            .map(|(e, _, _)| (e, HoverKind::LootCorpse)),
        Some(Pick::Unit(id)) if id != viewer::PLAYER => bodies
            .iter()
            .find(|(_, b, _)| b.is_some_and(|b| b.0 == id))
            .map(|(e, _, _)| {
                let kind =
                    if game.rig.mode == play::camera::Mode::Action && game.soft.focus == Some(id) {
                        HoverKind::TargetFocus
                    } else if game.focus_target == Some(id) {
                        HoverKind::Focus
                    } else if let Some(u) = game.world.unit(id) {
                        if u.hostile {
                            let passive = game
                                .foe_spawners
                                .get(&id)
                                .and_then(|(spn, _)| game.npc_attitudes.get(spn))
                                .is_some_and(|&(_, aggressive)| !aggressive);
                            if passive {
                                HoverKind::Neutral
                            } else {
                                HoverKind::Hostile
                            }
                        } else {
                            HoverKind::Friendly
                        }
                    } else {
                        HoverKind::Interactable
                    };
                (e, kind)
            }),
        Some(Pick::Npc(i)) => game.npcs.get(i).and_then(|npc| {
            let at = viewer::to_bevy(npc.position);
            bodies
                .iter()
                .filter(|(_, b, _)| b.is_none())
                .map(|(e, _, t)| (e, t.translation().distance(at)))
                .filter(|(_, d)| *d <= 2.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(e, _)| {
                    let foe = crate::combat_input::is_unarmed_foe(&game, npc);
                    (
                        e,
                        if foe {
                            HoverKind::Hostile
                        } else {
                            HoverKind::Friendly
                        },
                    )
                })
        }),
        _ => None,
    }
    .or_else(|| {
        if game.rig.mode != play::camera::Mode::Action {
            return None;
        }
        let fid = game.soft.focus?;
        if !game.world.unit(fid).is_some_and(|u| u.alive()) {
            return None;
        }
        bodies
            .iter()
            .find(|(_, b, _)| b.is_some_and(|b| b.0 == fid))
            .map(|(e, _, _)| (e, HoverKind::TargetFocus))
    });
    let root = picked.map(|(e, _)| e);
    if let Some((_, kind)) = picked {
        let want = rim_color(kind);
        if materials
            .get(&glow.material)
            .is_some_and(|m| m.color != want)
            && let Some(mut mat) = materials.get_mut(&glow.material)
        {
            mat.color = want;
        }
    }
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
    mut glow: Query<(&Camera, &mut Transform, &mut Projection), With<GlowCamera>>,
) {
    let Ok((cam, mut t, mut p)) = glow.single_mut() else {
        return;
    };
    if !cam.is_active {
        return;
    }
    let Ok((at, lens)) = main.single() else {
        return;
    };
    *t = *at;
    *p = lens.clone();
}

/// Converts logical window rect `(left, top, width, height)` to Bevy UI
/// `Val::Px` coordinates by dividing out `UiScale`.
fn ui_rect_px(left: f32, top: f32, width: f32, height: f32, ui_scale: f32) -> (f32, f32, f32, f32) {
    let scale = ui_scale.max(0.001);
    (left / scale, top / scale, width / scale, height / scale)
}

/// Projects the hovered entity's world bounds to a tight screen-space UI `Node`
/// rect so the rim fragment shader only runs over the character's bounding box.
#[allow(clippy::too_many_arguments)]
fn project_glow_rect(
    glow: Res<Glow>,
    main: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    bounds: Query<(&GlobalTransform, Option<&Aabb>)>,
    mut nodes: Query<(&mut Node, &MaterialNode<GlowMaterial>)>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let Some((root, pieces)) = &glow.on else {
        return;
    };
    let Ok((cam, cam_tf)) = main.single() else {
        return;
    };
    let Ok(window) = windows.single() else {
        return;
    };
    let win_w = window.width();
    let win_h = window.height();
    if win_w <= 0.0 || win_h <= 0.0 {
        return;
    }

    let mut min_w = Vec3::splat(f32::INFINITY);
    let mut max_w = Vec3::splat(f32::NEG_INFINITY);
    let mut has_bounds = false;
    for &(piece, _) in pieces {
        if let Ok((gtf, Some(aabb))) = bounds.get(piece) {
            let center = Vec3::from(aabb.center);
            let half = Vec3::from(aabb.half_extents);
            for sx in [-1.0f32, 1.0] {
                for sy in [-1.0f32, 1.0] {
                    for sz in [-1.0f32, 1.0] {
                        let p = gtf.transform_point(center + half * Vec3::new(sx, sy, sz));
                        min_w = min_w.min(p);
                        max_w = max_w.max(p);
                        has_bounds = true;
                    }
                }
            }
        }
    }
    if !has_bounds && let Ok((gtf, _)) = bounds.get(*root) {
        let p = gtf.translation();
        min_w = p + Vec3::new(-1.0, -0.2, -1.0);
        max_w = p + Vec3::new(1.0, 2.4, 1.0);
        has_bounds = true;
    }

    let (left, top, width, height, uv_rect) = if !has_bounds {
        (0.0, 0.0, win_w, win_h, Vec4::new(0.0, 0.0, 1.0, 1.0))
    } else {
        let mut min_vp = Vec2::splat(f32::INFINITY);
        let mut max_vp = Vec2::splat(f32::NEG_INFINITY);
        let mut all_ok = true;
        for x in [min_w.x, max_w.x] {
            for y in [min_w.y, max_w.y] {
                for z in [min_w.z, max_w.z] {
                    match cam.world_to_viewport(cam_tf, Vec3::new(x, y, z)) {
                        Ok(vp) => {
                            min_vp = min_vp.min(vp);
                            max_vp = max_vp.max(vp);
                        }
                        Err(_) => {
                            all_ok = false;
                            break;
                        }
                    }
                }
                if !all_ok {
                    break;
                }
            }
            if !all_ok {
                break;
            }
        }
        if !all_ok {
            (0.0, 0.0, win_w, win_h, Vec4::new(0.0, 0.0, 1.0, 1.0))
        } else {
            let pad = 12.0;
            let l = (min_vp.x - pad).clamp(0.0, win_w);
            let t = (min_vp.y - pad).clamp(0.0, win_h);
            let r = (max_vp.x + pad).clamp(0.0, win_w);
            let b = (max_vp.y + pad).clamp(0.0, win_h);
            let w = (r - l).max(0.0);
            let h = (b - t).max(0.0);
            (
                l,
                t,
                w,
                h,
                Vec4::new(l / win_w, t / win_h, w / win_w, h / win_h),
            )
        }
    };

    let (ui_left, ui_top, ui_width, ui_height) = ui_rect_px(left, top, width, height, ui_scale.0);
    if let Ok((mut node, mat_node)) = nodes.get_mut(glow.node) {
        let new_left = Val::Px(ui_left);
        let new_top = Val::Px(ui_top);
        let new_width = Val::Px(ui_width);
        let new_height = Val::Px(ui_height);
        if node.left != new_left
            || node.top != new_top
            || node.width != new_width
            || node.height != new_height
        {
            node.left = new_left;
            node.top = new_top;
            node.width = new_width;
            node.height = new_height;
        }
        if let Some(mat) = materials.get(&mat_node.0)
            && mat.uv_rect != uv_rect
            && let Some(mut mat) = materials.get_mut(&mat_node.0)
        {
            mat.uv_rect = uv_rect;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_rim_colors_distinguish_all_world_states() {
        let hostile = rim_color(HoverKind::Hostile);
        let neutral = rim_color(HoverKind::Neutral);
        let friendly = rim_color(HoverKind::Friendly);
        let focus = rim_color(HoverKind::Focus);
        let loot = rim_color(HoverKind::LootCorpse);
        let interactable = rim_color(HoverKind::Interactable);

        assert!(hostile.red > hostile.green && hostile.red > hostile.blue);
        assert!(neutral.red > 0.8 && neutral.green > 0.7 && neutral.blue < 0.3);
        assert!(friendly.blue > 2.0 * friendly.green && friendly.blue > 2.0 * friendly.red);
        assert!(focus.blue > focus.red && focus.green > 0.5);
        assert_ne!(loot, interactable);
        assert_ne!(hostile, friendly);
        // The focus target's blue is far paler.
        assert!(focus.green > 2.0 * friendly.green);
    }

    #[test]
    fn ui_rect_px_divides_out_ui_scale() {
        let (l, t, w, h) = ui_rect_px(960.0, 540.0, 120.0, 240.0, 1.5);
        assert!((l - 640.0).abs() < 1e-4);
        assert!((t - 360.0).abs() < 1e-4);
        assert!((w - 80.0).abs() < 1e-4);
        assert!((h - 160.0).abs() < 1e-4);
    }
}
