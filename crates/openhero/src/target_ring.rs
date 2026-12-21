//! SWTOR's target ring: the selected character's reticle on the ground, as
//! the game's `abilities/all/all_ui_targeting_reticle_<colour>` effects draw
//! it. Their `proj_outer_ring` projector lays
//! `art/fx/texture/symbol/all_proj_selection_targeting.dds` (two brackets
//! and a pointer) flat on the ground, added to what is there, in pure green
//! for a friend or red for an enemy. It fades in over half a second, then
//! breathes between 90% and 100% of its size every two seconds. Clearing the
//! target (Escape, a click on nothing) takes it away.

use bevy::prelude::*;
use play::EntityId;
use viewer_bodies::{Body, SkinnedBody};

use crate::Game;

/// The game's picture of the ring.
const PICTURE: &str = "/resources/art/fx/texture/symbol/all_proj_selection_targeting.dds";
/// How wide the projector's square is on the ground, metres (the effect's
/// 0.2 scale of the engine projector).
const ACROSS: f32 = 2.0;
/// How far above the feet it lies, so the floor does not cut it.
const LIFT: f32 = 0.03;
/// The effects' colours (`_fxProjectionColor`).
const FRIEND: LinearRgba = LinearRgba::rgb(0.0, 1.0, 0.0);
const ENEMY: LinearRgba = LinearRgba::rgb(1.0, 0.0, 0.0);
/// `_fxProjectionColorIntensity`: up from nothing over this many seconds.
const FADE_IN: f32 = 0.5;
/// `_fxAnimatedScale`: from 90% to full size and back, each way this long.
const BREATHE: f32 = 2.0;

#[derive(Component)]
struct Ring;

#[derive(Component)]
struct Reticle;

#[derive(Component)]
struct TelegraphRing;

/// Red warning rings for enemy ground casts, at most this many at once.
const TELEGRAPH_RINGS: usize = 8;

/// The ring's material once its picture is read, and whom it is under.
#[derive(Default)]
struct Shown {
    material: Option<Handle<StandardMaterial>>,
    tried: bool,
    on: Option<Entity>,
    since: f32,
}

pub struct TargetRingPlugin;

impl Plugin for TargetRingPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup).add_systems(
            PostUpdate,
            place.before(bevy::transform::TransformSystems::Propagate),
        );
    }
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Ring,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(ACROSS, ACROSS))),
        Transform::default(),
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
    ));
    let reticle_material = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 0.55, 0.1, 0.45),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        depth_bias: 40.0,
        ..default()
    });
    let telegraph_material = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 0.1, 0.1, 0.35),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        depth_bias: 30.0,
        ..default()
    });
    let unit_plane = meshes.add(Plane3d::default().mesh().size(1.0, 1.0));
    commands.spawn((
        Reticle,
        Mesh3d(unit_plane.clone()),
        MeshMaterial3d(reticle_material),
        Transform::default(),
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
    ));
    for _ in 0..TELEGRAPH_RINGS {
        commands.spawn((
            TelegraphRing,
            Mesh3d(unit_plane.clone()),
            MeshMaterial3d(telegraph_material.clone()),
            Transform::default(),
            Visibility::Hidden,
            bevy::light::NotShadowCaster,
        ));
    }
}

/// Puts the ring under the current target, its pointer towards the player,
/// in the target's side's colour; hides it with no target.
#[allow(clippy::too_many_arguments)]
fn place(
    mut commands: Commands,
    game: Res<Game>,
    time: Res<Time>,
    install: Option<Res<viewer::SharedInstall>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    bodies: Query<(Entity, Option<&Body>, &GlobalTransform), With<SkinnedBody>>,
    mut ring: Query<
        (Entity, &mut Transform, &mut Visibility),
        (With<Ring>, Without<Reticle>, Without<TelegraphRing>),
    >,
    mut reticle: Query<
        (&mut Transform, &mut Visibility),
        (With<Reticle>, Without<Ring>, Without<TelegraphRing>),
    >,
    mut telegraphs: Query<
        (&mut Transform, &mut Visibility),
        (With<TelegraphRing>, Without<Ring>, Without<Reticle>),
    >,
    mut shown: Local<Shown>,
) {
    let g = &*game;
    // The player's ground-targeted reticle follows the chosen point.
    if let Ok((mut at, mut visible)) = reticle.single_mut() {
        let aimed = g.ground_aim.and_then(|ability| {
            let def = g.world.ability(ability)?;
            let point = g.ground_point?;
            let radius_cm = match def.aoe {
                sim::AoE::GroundCircle { radius_cm, .. } => radius_cm,
                _ => def.ground_reticule_cm,
            }
            .max(300);
            Some((point, radius_cm))
        });
        match aimed {
            Some((point, radius_cm)) => {
                let want = Transform {
                    translation: Vec3::from(point) + Vec3::Y * (LIFT + 0.01),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::splat((radius_cm as f32 / 100.0) * 2.0),
                };
                if *at != want {
                    *at = want;
                }
                if *visible != Visibility::Visible {
                    *visible = Visibility::Visible;
                }
            }
            None => {
                if *visible != Visibility::Hidden {
                    *visible = Visibility::Hidden;
                }
            }
        }
    }
    // Red rings under enemy ground-targeted casts and channels.
    let mut active = g
        .world
        .units
        .iter()
        .filter(|u| u.hostile && u.alive())
        .filter_map(|u| {
            let a = u.caster.activating?;
            let def = g.world.abilities.get(a.ability as usize)?;
            let ground = matches!(
                def.target_rule,
                sim::TargetRule::GroundAoE | sim::TargetRule::PersistentGround
            ) || matches!(def.aoe, sim::AoE::GroundCircle { .. });
            if !ground {
                return None;
            }
            let center = u
                .cast_ground
                .or_else(|| a.target.and_then(|t| g.world.unit(EntityId(t)).map(|x| x.position)))
                .unwrap_or(u.position);
            let radius_cm = match def.aoe {
                sim::AoE::GroundCircle { radius_cm, .. } => radius_cm,
                _ => def.ground_reticule_cm,
            }
            .max(100);
            let p = viewer::to_bevy(center);
            Some(([p.x, p.y, p.z], radius_cm))
        });
    for (mut at, mut visible) in &mut telegraphs {
        match active.next() {
            Some((point, radius_cm)) => {
                let want = Transform {
                    translation: Vec3::from(point) + Vec3::Y * (LIFT - 0.01),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::splat((radius_cm as f32 / 100.0) * 2.0),
                };
                if *at != want {
                    *at = want;
                }
                if *visible != Visibility::Visible {
                    *visible = Visibility::Visible;
                }
            }
            None => {
                if *visible != Visibility::Hidden {
                    *visible = Visibility::Hidden;
                }
            }
        }
    }
    let Ok((ring_entity, mut at, mut visible)) = ring.single_mut() else {
        return;
    };
    // The picture, read once from the install.
    if shown.material.is_none() && !shown.tried {
        let Some(install) = install else { return };
        shown.tried = true;
        let picture = install
            .0
            .read(PICTURE)
            .and_then(Result::ok)
            .ok_or_else(|| "not in the install".to_string())
            .and_then(|bytes| viewer::dds::image(&bytes));
        match picture {
            Ok(image) => {
                let material = materials.add(StandardMaterial {
                    base_color: FRIEND.into(),
                    base_color_texture: Some(images.add(image)),
                    // Additive, as the projector's ADDITIVE type: its black
                    // adds nothing.
                    alpha_mode: AlphaMode::Add,
                    unlit: true,
                    cull_mode: None,
                    depth_bias: 50.0,
                    ..default()
                });
                commands
                    .entity(ring_entity)
                    .insert(MeshMaterial3d(material.clone()));
                shown.material = Some(material);
            }
            Err(why) => warn!("target ring: {PICTURE}: {why}"),
        }
    }
    let Some(material) = shown.material.clone() else {
        return;
    };
    let unit = game.world.unit(viewer::PLAYER).and_then(|me| me.target);
    let found = match unit {
        Some(id) => bodies
            .iter()
            .find(|(_, b, _)| b.is_some_and(|b| b.0 == id))
            .map(|(e, _, t)| (e, *t, game.world.unit(id).is_some_and(|u| u.hostile))),
        None => game
            .picked_npc
            .and_then(|i| game.npcs.get(i))
            .and_then(|npc| {
                let near = viewer::to_bevy(npc.position);
                bodies
                    .iter()
                    .filter(|(_, b, _)| b.is_none())
                    .map(|(e, _, t)| (e, *t, t.translation().distance(near)))
                    .filter(|(_, _, d)| *d <= 2.0)
                    .min_by(|a, b| a.2.total_cmp(&b.2))
                    .map(|(e, t, _)| (e, t, false))
            }),
    };
    let Some((target, root, hostile)) = found else {
        if *visible != Visibility::Hidden {
            *visible = Visibility::Hidden;
        }
        shown.on = None;
        return;
    };
    let now = time.elapsed_secs();
    if shown.on != Some(target) {
        shown.on = Some(target);
        shown.since = now;
    }
    let age = now - shown.since;
    // The pointer, at the picture's foot (the plane's +Z), towards the
    // player.
    let here = root.translation();
    let player = bodies
        .iter()
        .find(|(_, b, _)| b.is_some_and(|b| b.0 == viewer::PLAYER))
        .map(|(_, _, t)| t.translation());
    let toward = player
        .map(|p| Vec3::new(p.x - here.x, 0.0, p.z - here.z))
        .filter(|d| d.length_squared() > 1e-4)
        .unwrap_or(Vec3::Z);
    let swing = (age / BREATHE).rem_euclid(2.0);
    let breathe = 0.9 + 0.1 * if swing < 1.0 { swing } else { 2.0 - swing };
    let want_transform = Transform {
        translation: here + Vec3::Y * LIFT,
        rotation: Quat::from_rotation_y(toward.x.atan2(toward.z)),
        scale: Vec3::splat(breathe),
    };
    if *at != want_transform {
        *at = want_transform;
    }
    if *visible != Visibility::Visible {
        *visible = Visibility::Visible;
    }
    let strength = (age / FADE_IN).clamp(0.0, 1.0);
    let colour = (if hostile { ENEMY } else { FRIEND }) * strength;
    let want: Color = colour.into();
    if materials
        .get(&material)
        .is_some_and(|m| m.base_color != want)
        && let Some(mut m) = materials.get_mut(&material)
    {
        m.base_color = want;
    }
}
