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
use crate::combat_input::{Pick, hovered};

/// The game's picture of the ring.
const PICTURE: &str = "/resources/art/fx/texture/symbol/all_proj_selection_targeting.dds";
/// How wide the projector's square is on the ground, metres (the effect's
/// 0.2 scale of the engine projector).
const ACROSS: f32 = 2.0;
/// How far above the feet it lies, so the floor does not cut it.
const LIFT: f32 = 0.03;
/// The effects' colours (`_fxProjectionColor`).
const FRIEND: LinearRgba = LinearRgba::rgb(0.0, 1.0, 0.0);
const NEUTRAL: LinearRgba = LinearRgba::rgb(1.0, 0.85, 0.15);
const ENEMY: LinearRgba = LinearRgba::rgb(1.0, 0.0, 0.0);
const FOCUS: LinearRgba = LinearRgba::rgb(0.25, 0.78, 1.0);
const CAST_INTERRUPTIBLE: LinearRgba = LinearRgba::rgb(1.0, 0.52, 0.08);
const CAST_UNINTERRUPTIBLE: LinearRgba = LinearRgba::rgb(0.85, 0.15, 0.55);
/// `_fxProjectionColorIntensity`: up from nothing over this many seconds.
const FADE_IN: f32 = 0.5;
/// `_fxAnimatedScale`: from 90% to full size and back, each way this long.
const BREATHE: f32 = 2.0;

/// Visual state variant for a ground targeting ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetRingKind {
    Friendly,
    Neutral,
    Hostile,
    Focus,
    CastInterruptible,
    CastUninterruptible,
}

/// Returns the projection colour for a given target ring state variant.
pub(crate) fn target_ring_color(kind: TargetRingKind) -> LinearRgba {
    match kind {
        TargetRingKind::Friendly => FRIEND,
        TargetRingKind::Neutral => NEUTRAL,
        TargetRingKind::Hostile => ENEMY,
        TargetRingKind::Focus => FOCUS,
        TargetRingKind::CastInterruptible => CAST_INTERRUPTIBLE,
        TargetRingKind::CastUninterruptible => CAST_UNINTERRUPTIBLE,
    }
}

/// Checks whether a ground-targeted AoE point (in Bevy metres) lies within
/// `[min_range_cm, max_range_cm]` of the player's sim position (in cm).
pub(crate) fn reticle_in_range(
    player_cm: [i32; 3],
    ground_bevy: [f32; 3],
    min_range_cm: i32,
    max_range_cm: i32,
) -> bool {
    let p = viewer::to_bevy(player_cm);
    let dx = ground_bevy[0] - p.x;
    let dz = ground_bevy[2] - p.z;
    let dist_cm = (dx * dx + dz * dz).sqrt() * 100.0;
    let min_ok = min_range_cm <= 0 || dist_cm >= min_range_cm as f32;
    let max_ok = max_range_cm <= 0 || dist_cm <= max_range_cm as f32;
    min_ok && max_ok
}

#[derive(Component)]
struct Ring;

#[derive(Component)]
struct FocusRing;

#[derive(Component)]
struct HoverRing;

#[derive(Component)]
struct Reticle;

#[derive(Component)]
struct TelegraphRing;

/// Red warning rings for enemy ground casts, at most this many at once.
const TELEGRAPH_RINGS: usize = 8;

/// The ring's materials once its picture is read, and whom it is under.
#[derive(Default)]
struct Shown {
    material: Option<Handle<StandardMaterial>>,
    focus_material: Option<Handle<StandardMaterial>>,
    hover_material: Option<Handle<StandardMaterial>>,
    reticle_material: Option<Handle<StandardMaterial>>,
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
    let ring_plane = meshes.add(Plane3d::default().mesh().size(ACROSS, ACROSS));
    commands.spawn((
        Ring,
        Mesh3d(ring_plane.clone()),
        Transform::default(),
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
    ));
    commands.spawn((
        FocusRing,
        Mesh3d(ring_plane.clone()),
        Transform::default(),
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
    ));
    commands.spawn((
        HoverRing,
        Mesh3d(ring_plane),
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

/// Puts the ring under the current target, focus target, and off-target mouseover,
/// in their state colours; updates ground reticle range colour and enemy telegraphs.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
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
        (
            With<Ring>,
            Without<FocusRing>,
            Without<HoverRing>,
            Without<Reticle>,
            Without<TelegraphRing>,
        ),
    >,
    mut focus_ring: Query<
        (Entity, &mut Transform, &mut Visibility),
        (
            With<FocusRing>,
            Without<Ring>,
            Without<HoverRing>,
            Without<Reticle>,
            Without<TelegraphRing>,
        ),
    >,
    mut hover_ring: Query<
        (Entity, &mut Transform, &mut Visibility),
        (
            With<HoverRing>,
            Without<Ring>,
            Without<FocusRing>,
            Without<Reticle>,
            Without<TelegraphRing>,
        ),
    >,
    mut reticle: Query<
        (&mut Transform, &mut Visibility, &MeshMaterial3d<StandardMaterial>),
        (
            With<Reticle>,
            Without<Ring>,
            Without<FocusRing>,
            Without<HoverRing>,
            Without<TelegraphRing>,
        ),
    >,
    mut telegraphs: Query<
        (&mut Transform, &mut Visibility),
        (
            With<TelegraphRing>,
            Without<Ring>,
            Without<FocusRing>,
            Without<HoverRing>,
            Without<Reticle>,
        ),
    >,
    mut shown: Local<Shown>,
) {
    let g = &*game;
    // The player's ground-targeted reticle follows the chosen point and tints
    // by whether the placement lies inside [min_range, max_range].
    if let Ok((mut at, mut visible, mat_handle)) = reticle.single_mut() {
        if shown.reticle_material.is_none() {
            shown.reticle_material = Some(mat_handle.0.clone());
        }
        let aimed = g.ground_aim.and_then(|ability| {
            let def = g.world.ability(ability)?;
            let point = g.ground_point?;
            let radius_cm = match def.aoe {
                sim::AoE::GroundCircle { radius_cm, .. } => radius_cm,
                _ => def.ground_reticule_cm,
            }
            .max(300);
            let in_range = g.world.unit(viewer::PLAYER).is_none_or(|me| {
                reticle_in_range(me.position, point, def.min_range, def.range)
            });
            Some((point, radius_cm, in_range))
        });
        match aimed {
            Some((point, radius_cm, in_range)) => {
                let want_at = Transform {
                    translation: Vec3::from(point) + Vec3::Y * (LIFT + 0.01),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::splat((radius_cm as f32 / 100.0) * 2.0),
                };
                if *at != want_at {
                    *at = want_at;
                }
                if *visible != Visibility::Visible {
                    *visible = Visibility::Visible;
                }
                let want = if in_range {
                    Color::srgba(0.25, 0.90, 0.35, 0.45)
                } else {
                    Color::srgba(1.0, 0.16, 0.14, 0.48)
                };
                if let Some(ref handle) = shown.reticle_material
                    && materials.get(handle).is_some_and(|m| m.base_color != want)
                    && let Some(mut mat) = materials.get_mut(handle)
                {
                    mat.base_color = want;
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
                let want_at = Transform {
                    translation: Vec3::from(point) + Vec3::Y * (LIFT - 0.01),
                    rotation: Quat::IDENTITY,
                    scale: Vec3::splat((radius_cm as f32 / 100.0) * 2.0),
                };
                if *at != want_at {
                    *at = want_at;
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
                let tex = images.add(image);
                let mk_mat = |color: LinearRgba| {
                    StandardMaterial {
                        base_color: color.into(),
                        base_color_texture: Some(tex.clone()),
                        // Additive, as the projector's ADDITIVE type: its black
                        // adds nothing.
                        alpha_mode: AlphaMode::Add,
                        unlit: true,
                        cull_mode: None,
                        depth_bias: 50.0,
                        ..default()
                    }
                };
                let material = materials.add(mk_mat(FRIEND));
                let focus_mat = materials.add(mk_mat(FOCUS));
                let hover_mat = materials.add(mk_mat(NEUTRAL * 0.55));
                commands
                    .entity(ring_entity)
                    .insert(MeshMaterial3d(material.clone()));
                if let Ok((fe, _, _)) = focus_ring.single() {
                    commands
                        .entity(fe)
                        .insert(MeshMaterial3d(focus_mat.clone()));
                }
                if let Ok((he, _, _)) = hover_ring.single() {
                    commands
                        .entity(he)
                        .insert(MeshMaterial3d(hover_mat.clone()));
                }
                shown.material = Some(material);
                shown.focus_material = Some(focus_mat);
                shown.hover_material = Some(hover_mat);
            }
            Err(why) => warn!("target ring: {PICTURE}: {why}"),
        }
    }
    let Some(material) = shown.material.clone() else {
        return;
    };
    let classify_unit = |id: EntityId| -> TargetRingKind {
        let Some(u) = game.world.unit(id) else {
            return TargetRingKind::Friendly;
        };
        if u.hostile {
            if let Some(act) = u.caster.activating
                && let Some(def) = game.world.abilities.get(act.ability as usize)
            {
                return if def.interruptible {
                    TargetRingKind::CastInterruptible
                } else {
                    TargetRingKind::CastUninterruptible
                };
            }
            let passive = game
                .foe_spawners
                .get(&id)
                .and_then(|(spn, _)| game.npc_attitudes.get(spn))
                .is_some_and(|&(_, aggressive)| !aggressive);
            if passive {
                TargetRingKind::Neutral
            } else {
                TargetRingKind::Hostile
            }
        } else {
            TargetRingKind::Friendly
        }
    };
    let unit = game.world.unit(viewer::PLAYER).and_then(|me| me.target);
    let found = match unit {
        Some(id) => bodies
            .iter()
            .find(|(_, b, _)| b.is_some_and(|b| b.0 == id))
            .map(|(e, _, t)| (e, *t, classify_unit(id))),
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
                    .map(|(e, t, _)| (e, t, TargetRingKind::Friendly))
            }),
    };
    let player_pos = bodies
        .iter()
        .find(|(_, b, _)| b.is_some_and(|b| b.0 == viewer::PLAYER))
        .map(|(_, _, t)| t.translation());
    if let Some((target, root, kind)) = found {
        let now = time.elapsed_secs();
        if shown.on != Some(target) {
            shown.on = Some(target);
            shown.since = now;
        }
        let age = now - shown.since;
        let here = root.translation();
        let toward = player_pos
            .map(|p| Vec3::new(p.x - here.x, 0.0, p.z - here.z))
            .filter(|d| d.length_squared() > 1e-4)
            .unwrap_or(Vec3::Z);
        let swing = (age / BREATHE).rem_euclid(2.0);
        let breathe = 0.9 + 0.1 * if swing < 1.0 { swing } else { 2.0 - swing };
        let want_at = Transform {
            translation: here + Vec3::Y * LIFT,
            rotation: Quat::from_rotation_y(toward.x.atan2(toward.z)),
            scale: Vec3::splat(breathe),
        };
        if *at != want_at {
            *at = want_at;
        }
        if *visible != Visibility::Visible {
            *visible = Visibility::Visible;
        }
        let strength = (age / FADE_IN).clamp(0.0, 1.0);
        let colour = target_ring_color(kind) * strength;
        let want: Color = colour.into();
        if materials
            .get(&material)
            .is_some_and(|m| m.base_color != want)
            && let Some(mut m) = materials.get_mut(&material)
        {
            m.base_color = want;
        }
    } else {
        if *visible != Visibility::Hidden {
            *visible = Visibility::Hidden;
        }
        shown.on = None;
    }

    // Focus target ring: cyan ring beneath the persistent focus target when it
    // differs from the primary target.
    if let Ok((_, mut fat, mut fvis)) = focus_ring.single_mut() {
        let focus_tf = game
            .focus_target
            .filter(|&fid| Some(fid) != unit)
            .and_then(|fid| {
                bodies
                    .iter()
                    .find(|(_, b, _)| b.is_some_and(|b| b.0 == fid))
                    .map(|(_, _, t)| *t)
            });
        if let Some(tf) = focus_tf {
            let here = tf.translation();
            let toward = player_pos
                .map(|p| Vec3::new(p.x - here.x, 0.0, p.z - here.z))
                .filter(|d| d.length_squared() > 1e-4)
                .unwrap_or(Vec3::Z);
            let want_fat = Transform {
                translation: here + Vec3::Y * (LIFT + 0.005),
                rotation: Quat::from_rotation_y(toward.x.atan2(toward.z)),
                scale: Vec3::splat(0.95),
            };
            if *fat != want_fat {
                *fat = want_fat;
            }
            if *fvis != Visibility::Visible {
                *fvis = Visibility::Visible;
            }
        } else {
            if *fvis != Visibility::Hidden {
                *fvis = Visibility::Hidden;
            }
        }
    }

    // Off-target mouseover indicator: subtle ring beneath a hovered combatant
    // that is neither the primary target nor the player.
    if let Ok((_, mut hat, mut hvis)) = hover_ring.single_mut() {
        let hover_unit = match hovered() {
            Some(Pick::Unit(id)) if id != viewer::PLAYER && Some(id) != unit => Some(id),
            _ => None,
        };
        let hover_tf = hover_unit.and_then(|hid| {
            bodies
                .iter()
                .find(|(_, b, _)| b.is_some_and(|b| b.0 == hid))
                .map(|(_, _, t)| (*t, classify_unit(hid)))
        });
        if let Some((tf, kind)) = hover_tf {
            let here = tf.translation();
            let want_hat = Transform {
                translation: here + Vec3::Y * (LIFT - 0.005),
                rotation: Quat::IDENTITY,
                scale: Vec3::splat(0.88),
            };
            if *hat != want_hat {
                *hat = want_hat;
            }
            if *hvis != Visibility::Visible {
                *hvis = Visibility::Visible;
            }
            if let Some(ref hmat) = shown.hover_material {
                let want: Color = (target_ring_color(kind) * 0.55).into();
                if materials.get(hmat).is_some_and(|m| m.base_color != want)
                    && let Some(mut m) = materials.get_mut(hmat)
                {
                    m.base_color = want;
                }
            }
        } else {
            if *hvis != Visibility::Hidden {
                *hvis = Visibility::Hidden;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_ring_variants_have_distinct_colors() {
        let colors = [
            target_ring_color(TargetRingKind::Friendly),
            target_ring_color(TargetRingKind::Neutral),
            target_ring_color(TargetRingKind::Hostile),
            target_ring_color(TargetRingKind::Focus),
            target_ring_color(TargetRingKind::CastInterruptible),
            target_ring_color(TargetRingKind::CastUninterruptible),
        ];
        for i in 0..colors.len() {
            for j in (i + 1)..colors.len() {
                assert_ne!(colors[i], colors[j], "variants {i} and {j} must differ");
            }
        }
    }

    #[test]
    fn ground_reticle_checks_min_and_max_range() {
        let player = [0, 0, 0];
        // 15 m away on X (1500 cm): inside [1000, 3000]
        assert!(reticle_in_range(player, [15.0, 0.0, 0.0], 1_000, 3_000));
        // 5 m away: inside min_range (10 m) -> out of range
        assert!(!reticle_in_range(player, [5.0, 0.0, 0.0], 1_000, 3_000));
        // 35 m away: beyond max_range (30 m) -> out of range
        assert!(!reticle_in_range(player, [35.0, 0.0, 0.0], 1_000, 3_000));
    }
}
