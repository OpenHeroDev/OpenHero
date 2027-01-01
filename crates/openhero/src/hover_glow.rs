//! SWTOR's hover glow: a thin blue-purple rim around the character under the
//! mouse, gone when the mouse leaves.
//!
//! The hovered body's meshes get lightweight unlit mask proxies on
//! [`GLOW_LAYER`]. A second camera, kept on the main camera's place and lens,
//! draws only that layer into a half-resolution mask, and a UI node under the
//! nameplates draws the rim where the mask's edge is (`hover_glow.wgsl`).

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
    /// The target the player locked in the action camera
    /// (`Action::LockTarget`): a bright white outline.
    Locked,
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
        HoverKind::Locked => LinearRgba::new(1.0, 1.0, 1.0, 1.0),
        HoverKind::LootCorpse => LinearRgba::new(1.0, 0.86, 0.28, 0.95),
        HoverKind::Interactable => LinearRgba::new(0.45, 0.42, 1.0, 0.95),
    }
}

/// The enemy the player has locked in the action camera.
pub(crate) fn locked_target(game: &Game) -> Option<play::EntityId> {
    game.soft
        .current
        .filter(|_| game.soft.locked && game.rig.mode == play::camera::Mode::Action)
}

/// What the glow draws into and who it is on.
#[derive(Resource)]
struct Glow {
    mask: Handle<Image>,
    material: Handle<GlowMaterial>,
    mask_material: Handle<StandardMaterial>,
    size: UVec2,
    node: Entity,
    /// The glowing body's root, its source mesh entities, and the
    /// `GLOW_LAYER`-only unlit mask proxy entities.
    on: Option<(Entity, Vec<Entity>, Vec<Entity>)>,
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
            .add_systems(Update, (fit, mark).chain().in_set(viewer::Stage::Hud))
            .add_systems(
                PostUpdate,
                (
                    follow
                        .after(viewer_fx::fx::apply_camera_shake)
                        .before(bevy::transform::TransformSystems::Propagate),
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
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |=
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    image
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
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
    let mask_material = std_materials.add(StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        ..default()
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
        mask_material,
        size,
        node,
        on: None,
    });
}

fn half_res_mask_size(phys: UVec2) -> UVec2 {
    UVec2::new((phys.x / 2).max(1), (phys.y / 2).max(1))
}

/// Keeps the mask at half the window's physical resolution to cut fill-rate by 4x.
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
    let size = half_res_mask_size(phys);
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
    meshes: Query<(&Mesh3d, Option<&bevy::mesh::skinning::SkinnedMesh>)>,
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
                let kind = if locked_target(&game) == Some(id) {
                    HoverKind::Locked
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
            let at = viewer::to_bevy(npc.stands_at());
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
        // A locked target keeps its outline while the mouse is over nobody.
        let id = locked_target(&game)?;
        if !game.world.unit(id).is_some_and(|u| u.alive()) {
            return None;
        }
        bodies
            .iter()
            .find(|(_, b, _)| b.is_some_and(|b| b.0 == id))
            .map(|(e, _, _)| (e, HoverKind::Locked))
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
    if glow.on.as_ref().map(|(e, _, _)| *e) == root {
        return;
    }
    if let Some((_, _, proxies)) = glow.on.take() {
        for proxy in proxies {
            if let Ok(mut entity) = commands.get_entity(proxy) {
                entity.despawn();
            }
        }
    }
    if let Some(root) = root {
        let mut pieces = Vec::new();
        let mut proxies = Vec::new();
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if let Ok((mesh, skinned)) = meshes.get(e) {
                pieces.push(e);
                let mut proxy = commands.spawn((
                    ChildOf(e),
                    Transform::IDENTITY,
                    Mesh3d(mesh.0.clone()),
                    MeshMaterial3d(glow.mask_material.clone()),
                    RenderLayers::layer(GLOW_LAYER),
                    bevy::light::NotShadowCaster,
                ));
                if let Some(skinned) = skinned {
                    proxy.insert(skinned.clone());
                }
                proxies.push(proxy.id());
            }
            if let Ok(ch) = children.get(e) {
                stack.extend(ch.iter());
            }
        }
        debug!("hover glow: on {root} ({} meshes)", pieces.len());
        glow.on = Some((root, pieces, proxies));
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
    let Some((root, pieces, _)) = &glow.on else {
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
    for &piece in pieces {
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
        assert_ne!(rim_color(HoverKind::Locked), focus);
        assert_ne!(hostile, friendly);
        // The focus target's blue is far paler.
        assert!(focus.green > 2.0 * friendly.green);
    }

    #[test]
    fn only_a_locked_target_of_the_action_camera_is_marked() {
        let mut g = crate::config::new_game(false);
        g.rig.mode = play::camera::Mode::Action;
        g.soft.current = Some(play::EntityId(7));
        g.soft.locked = false;
        assert_eq!(locked_target(&g), None);
        g.soft.locked = true;
        assert_eq!(locked_target(&g), Some(play::EntityId(7)));
        g.rig.mode = play::camera::Mode::Classic;
        assert_eq!(locked_target(&g), None);
    }

    #[test]
    fn ui_rect_px_divides_out_ui_scale() {
        let (l, t, w, h) = ui_rect_px(960.0, 540.0, 120.0, 240.0, 1.5);
        assert!((l - 640.0).abs() < 1e-4);
        assert!((t - 360.0).abs() < 1e-4);
        assert!((w - 80.0).abs() < 1e-4);
        assert!((h - 160.0).abs() < 1e-4);
    }

    #[test]
    fn half_res_mask_size_halves_and_clamps_to_one() {
        assert_eq!(
            half_res_mask_size(UVec2::new(1920, 1080)),
            UVec2::new(960, 540)
        );
        assert_eq!(half_res_mask_size(UVec2::new(1, 1)), UVec2::new(1, 1));
    }
}
