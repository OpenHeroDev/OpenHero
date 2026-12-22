//! Action Mode combat VFX: weapon-clash/deflect sparks on `Event::Blocked`,
//! yellow and red radiating spark telegraph emitters on enemies, and the
//! Break Free burst effect.
//!
//! All effects in this module are strictly gated behind `Rules::action` so
//! Classic SWTOR visuals are completely unaffected when Action Mode is off.

use bevy::prelude::*;
use play::EntityId;

use crate::{Body, SkinnedBody};

/// Kind of character-attached spark telegraph in Action Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionTelegraphKind {
    YellowSparks,
    RedSparks,
}

/// Queued Action Mode VFX trigger drained each frame by [`step_action_fx`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionFxTrigger {
    BlockSparks {
        defender: EntityId,
        attacker: EntityId,
        perfect: bool,
    },
    StartTelegraph {
        who: EntityId,
        kind: ActionTelegraphKind,
        until_ms: u64,
    },
    StopTelegraph {
        who: EntityId,
    },
    BreakFreeBurst {
        who: EntityId,
    },
}

/// Queue of Action Mode VFX triggers.
#[derive(Resource, Default)]
pub struct ActionFxQueue(pub Vec<ActionFxTrigger>);

/// Translates simulation events into Action Mode VFX triggers when
/// `rules_action` is true. Leaves `queue` untouched when Action Mode is off.
pub fn push_action_fx_events(
    events: &[sim::Event],
    rules_action: bool,
    queue: &mut ActionFxQueue,
) {
    if !rules_action {
        return;
    }
    for e in events {
        match *e {
            sim::Event::Blocked {
                by,
                on,
                perfect,
                ..
            } => {
                queue.0.push(ActionFxTrigger::BlockSparks {
                    defender: on,
                    attacker: by,
                    perfect,
                });
            }
            sim::Event::Telegraph {
                by,
                kind: sim::TelegraphKind::YellowSparks,
                until,
                ..
            } => {
                queue.0.push(ActionFxTrigger::StartTelegraph {
                    who: by,
                    kind: ActionTelegraphKind::YellowSparks,
                    until_ms: until,
                });
            }
            sim::Event::Telegraph {
                by,
                kind: sim::TelegraphKind::RedSparks,
                until,
                ..
            } => {
                queue.0.push(ActionFxTrigger::StartTelegraph {
                    who: by,
                    kind: ActionTelegraphKind::RedSparks,
                    until_ms: until,
                });
            }
            sim::Event::Interrupted { who, .. }
            | sim::Event::CastBroken { by: who, .. }
            | sim::Event::Died { who }
            | sim::Event::Stunned { who, .. } => {
                queue.0.push(ActionFxTrigger::StopTelegraph { who });
            }
            sim::Event::BrokeFree { who, .. } => {
                queue.0.push(ActionFxTrigger::BreakFreeBurst { who });
            }
            _ => {}
        }
    }
}

#[derive(Component)]
pub struct ActionTelegraphEmitter {
    pub who: EntityId,
    pub kind: ActionTelegraphKind,
    pub until_ms: u64,
    pub emit_accum: f32,
    pub seed: u32,
}

#[derive(Component)]
pub struct ActionSparkParticle {
    pub vel: Vec3,
    pub gravity: f32,
    pub age: f32,
    pub lifetime: f32,
    pub base_scale: Vec3,
}

#[derive(Component)]
pub struct ActionBurstRing {
    pub age: f32,
    pub lifetime: f32,
    pub start_scale: f32,
    pub end_scale: f32,
}

#[derive(Component)]
pub struct ActionFlashLight {
    pub age: f32,
    pub lifetime: f32,
    pub base_intensity: f32,
}

/// Shared meshes and materials for Action Mode spark/burst VFX.
pub struct ActionFxAssets {
    pub spark_mesh: Handle<Mesh>,
    pub ring_mesh: Handle<Mesh>,
    pub block_mat: Handle<StandardMaterial>,
    pub perfect_mat: Handle<StandardMaterial>,
    pub yellow_mat: Handle<StandardMaterial>,
    pub red_mat: Handle<StandardMaterial>,
    pub break_free_mat: Handle<StandardMaterial>,
}

impl ActionFxAssets {
    fn new(
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        let spark_mesh = meshes.add(Cuboid::new(0.025, 0.025, 0.22));
        let ring_mesh = meshes.add(Torus::new(0.04, 0.42));
        let mk_mat = |materials: &mut Assets<StandardMaterial>, color: Color| {
            materials.add(StandardMaterial {
                base_color: color,
                emissive: color.into(),
                unlit: true,
                alpha_mode: AlphaMode::Add,
                cull_mode: None,
                double_sided: true,
                ..default()
            })
        };
        Self {
            spark_mesh,
            ring_mesh,
            block_mat: mk_mat(materials, Color::srgb(2.6, 1.45, 0.35)),
            perfect_mat: mk_mat(materials, Color::srgb(3.6, 3.1, 1.25)),
            yellow_mat: mk_mat(materials, Color::srgb(3.4, 2.4, 0.22)),
            red_mat: mk_mat(materials, Color::srgb(3.8, 0.25, 0.15)),
            break_free_mat: mk_mat(materials, Color::srgb(1.4, 2.8, 3.6)),
        }
    }
}

#[inline]
fn next_unit(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    ((*seed >> 8) as f32) / 16_777_216.0
}

#[inline]
fn radial_dir(seed: &mut u32) -> Vec3 {
    let theta = next_unit(seed) * std::f32::consts::TAU;
    let z = next_unit(seed) * 2.0 - 1.0;
    let r = (1.0 - z * z).max(0.0).sqrt();
    Vec3::new(r * theta.cos(), z, r * theta.sin()).normalize_or_zero()
}

fn actor_anchor_pos(
    who: EntityId,
    bodies: &Query<(Entity, &Body, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
    bone_names: &[&str],
    fallback_y: f32,
) -> Option<(Entity, Vec3)> {
    let (ent, _, skinned, root_xf) = bodies.iter().find(|(_, b, _, _)| b.0 == who)?;
    let pos = skinned
        .and_then(|s| {
            bone_names.iter().find_map(|name| {
                s.set
                    .compiled
                    .index_of(name)
                    .and_then(|idx| s.joint(idx))
                    .and_then(|j| places.get(j).ok())
                    .map(|xf| xf.translation())
            })
        })
        .unwrap_or_else(|| root_xf.translation() + Vec3::Y * fallback_y);
    Some((ent, pos))
}

#[allow(clippy::too_many_arguments)]
fn spawn_spark(
    commands: &mut Commands,
    assets: &ActionFxAssets,
    mat: Handle<StandardMaterial>,
    origin: Vec3,
    vel: Vec3,
    gravity: f32,
    lifetime: f32,
    scale: Vec3,
) {
    let rot = if vel.length_squared() > 1e-5 {
        Transform::IDENTITY.looking_to(vel.normalize(), Vec3::Y).rotation
    } else {
        Quat::IDENTITY
    };
    commands.spawn((
        Mesh3d(assets.spark_mesh.clone()),
        MeshMaterial3d(mat),
        Transform::from_translation(origin)
            .with_rotation(rot)
            .with_scale(scale),
        Visibility::Visible,
        bevy::light::NotShadowCaster,
        ActionSparkParticle {
            vel,
            gravity,
            age: 0.0,
            lifetime,
            base_scale: scale,
        },
    ));
}

/// Drains [`ActionFxQueue`] and steps active Action Mode spark particles,
/// telegraph emitters, burst rings, and flash lights.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn step_action_fx(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<viewer::Game>>,
    mut queue: ResMut<ActionFxQueue>,
    bodies: Query<(Entity, &Body, Option<&SkinnedBody>, &GlobalTransform)>,
    places: Query<&GlobalTransform>,
    mut emitters: Query<(Entity, &mut ActionTelegraphEmitter)>,
    mut sparks: Query<(Entity, &mut Transform, &mut ActionSparkParticle)>,
    mut rings: Query<(Entity, &mut Transform, &mut ActionBurstRing), Without<ActionSparkParticle>>,
    mut lights: Query<(Entity, &mut PointLight, &mut ActionFlashLight)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut assets_cache: Local<Option<ActionFxAssets>>,
    mut seed: Local<u32>,
) {
    let dt = time.delta_secs().min(0.05);
    if *seed == 0 {
        *seed = 0x9a1c_3e77;
    }

    let action_enabled = game.as_ref().is_some_and(|g| g.world.rules.action);
    if !action_enabled {
        queue.0.clear();
        for (ent, _) in &emitters {
            commands.entity(ent).despawn();
        }
    }

    let assets = assets_cache.get_or_insert_with(|| ActionFxAssets::new(&mut meshes, &mut materials));

    // 1. Process queued triggers when Action Mode is active.
    if action_enabled && let Some(game) = game.as_ref() {
        for trigger in queue.0.drain(..) {
            match trigger {
                ActionFxTrigger::BlockSparks {
                    defender,
                    attacker,
                    perfect,
                } => {
                    let Some((_, def_pos)) = actor_anchor_pos(
                        defender,
                        &bodies,
                        &places,
                        &["vfx_hand_right", "RightWeapon", "vfx_chest", "Chest"],
                        1.25,
                    ) else {
                        continue;
                    };
                    let atk_pos = actor_anchor_pos(
                        attacker,
                        &bodies,
                        &places,
                        &["vfx_chest", "Chest"],
                        1.25,
                    )
                    .map(|(_, p)| p)
                    .unwrap_or(def_pos + Vec3::Z);
                    let toward_atk = (atk_pos - def_pos).xz().normalize_or_zero();
                    let clash_pos =
                        def_pos + Vec3::new(toward_atk.x, 0.0, toward_atk.y) * 0.35;

                    let count = if perfect { 20 } else { 10 };
                    let mat = if perfect {
                        assets.perfect_mat.clone()
                    } else {
                        assets.block_mat.clone()
                    };
                    for _ in 0..count {
                        let dir = (radial_dir(&mut seed)
                            + Vec3::new(toward_atk.x, 0.25, toward_atk.y) * 0.5)
                            .normalize_or_zero();
                        let speed = if perfect {
                            3.2 + next_unit(&mut seed) * 3.8
                        } else {
                            2.0 + next_unit(&mut seed) * 2.4
                        };
                        let scale = if perfect {
                            Vec3::new(1.3, 1.3, 1.7)
                        } else {
                            Vec3::ONE
                        };
                        spawn_spark(
                            &mut commands,
                            assets,
                            mat.clone(),
                            clash_pos,
                            dir * speed,
                            -6.5,
                            if perfect { 0.32 } else { 0.22 },
                            scale,
                        );
                    }
                    if perfect {
                        commands.spawn((
                            Mesh3d(assets.ring_mesh.clone()),
                            MeshMaterial3d(assets.perfect_mat.clone()),
                            Transform::from_translation(clash_pos)
                                .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
                                .with_scale(Vec3::splat(0.25)),
                            Visibility::Visible,
                            bevy::light::NotShadowCaster,
                            ActionBurstRing {
                                age: 0.0,
                                lifetime: 0.24,
                                start_scale: 0.25,
                                end_scale: 1.85,
                            },
                        ));
                    }
                    commands.spawn((
                        PointLight {
                            color: if perfect {
                                Color::srgb(1.0, 0.92, 0.55)
                            } else {
                                Color::srgb(1.0, 0.62, 0.25)
                            },
                            intensity: if perfect { 9000.0 } else { 4000.0 },
                            range: if perfect { 5.0 } else { 3.2 },
                            shadow_maps_enabled: false,
                            ..default()
                        },
                        Transform::from_translation(clash_pos),
                        ActionFlashLight {
                            age: 0.0,
                            lifetime: if perfect { 0.22 } else { 0.14 },
                            base_intensity: if perfect { 9000.0 } else { 4000.0 },
                        },
                    ));
                }
                ActionFxTrigger::StartTelegraph {
                    who,
                    kind,
                    until_ms,
                } => {
                    if let Some((_, mut em)) =
                        emitters.iter_mut().find(|(_, e)| e.who == who)
                    {
                        em.kind = kind;
                        em.until_ms = until_ms;
                    } else {
                        commands.spawn(ActionTelegraphEmitter {
                            who,
                            kind,
                            until_ms,
                            emit_accum: 0.06,
                            seed: who.0.wrapping_mul(7919).max(1),
                        });
                    }
                }
                ActionFxTrigger::StopTelegraph { who } => {
                    for (ent, em) in &emitters {
                        if em.who == who {
                            commands.entity(ent).despawn();
                        }
                    }
                }
                ActionFxTrigger::BreakFreeBurst { who } => {
                    let Some((_, pos)) = actor_anchor_pos(
                        who,
                        &bodies,
                        &places,
                        &["vfx_chest", "Chest"],
                        1.15,
                    ) else {
                        continue;
                    };
                    for _ in 0..24 {
                        let dir = radial_dir(&mut seed);
                        let speed = 3.5 + next_unit(&mut seed) * 3.0;
                        spawn_spark(
                            &mut commands,
                            assets,
                            assets.break_free_mat.clone(),
                            pos + dir * 0.35,
                            dir * speed,
                            -1.5,
                            0.35,
                            Vec3::new(1.2, 1.2, 1.9),
                        );
                    }
                    commands.spawn((
                        Mesh3d(assets.ring_mesh.clone()),
                        MeshMaterial3d(assets.break_free_mat.clone()),
                        Transform::from_translation(pos).with_scale(Vec3::splat(0.35)),
                        Visibility::Visible,
                        bevy::light::NotShadowCaster,
                        ActionBurstRing {
                            age: 0.0,
                            lifetime: 0.35,
                            start_scale: 0.35,
                            end_scale: 2.6,
                        },
                    ));
                    commands.spawn((
                        PointLight {
                            color: Color::srgb(0.45, 0.85, 1.0),
                            intensity: 8500.0,
                            range: 5.5,
                            shadow_maps_enabled: false,
                            ..default()
                        },
                        Transform::from_translation(pos),
                        ActionFlashLight {
                            age: 0.0,
                            lifetime: 0.25,
                            base_intensity: 8500.0,
                        },
                    ));
                }
            }
        }

        // 2. Step attached enemy telegraph emitters (visible outside dressed character meshes).
        let now_ms = game.world.now;
        for (ent, mut em) in &mut emitters {
            let alive = game
                .world
                .unit(em.who)
                .is_some_and(|u| u.alive() && u.stunned_until <= now_ms);
            if !alive || now_ms >= em.until_ms {
                commands.entity(ent).despawn();
                continue;
            }
            let bone_names: &[&str] = match em.kind {
                ActionTelegraphKind::YellowSparks => {
                    &["vfx_hand_right", "RightWeapon", "vfx_chest", "Chest"]
                }
                ActionTelegraphKind::RedSparks => &["vfx_chest", "Chest", "Head"],
            };
            let Some((_, anchor)) =
                actor_anchor_pos(em.who, &bodies, &places, bone_names, 1.35)
            else {
                continue;
            };
            em.emit_accum += dt;
            const EMIT_INTERVAL: f32 = 0.045;
            while em.emit_accum >= EMIT_INTERVAL {
                em.emit_accum -= EMIT_INTERVAL;
                let mat = match em.kind {
                    ActionTelegraphKind::YellowSparks => assets.yellow_mat.clone(),
                    ActionTelegraphKind::RedSparks => assets.red_mat.clone(),
                };
                for _ in 0..2 {
                    let dir = radial_dir(&mut em.seed);
                    // Spawn at 0.50 m outward so sparks clear robes, pauldrons, and armour.
                    let origin = anchor + dir * 0.50;
                    let speed = 1.8 + next_unit(&mut em.seed) * 1.4;
                    spawn_spark(
                        &mut commands,
                        assets,
                        mat.clone(),
                        origin,
                        dir * speed,
                        0.0,
                        0.22,
                        Vec3::new(1.15, 1.15, 1.75),
                    );
                }
            }
        }
    }

    // 3. Step active spark particles, burst rings, and flash lights.
    for (ent, mut tf, mut p) in &mut sparks {
        p.age += dt;
        if p.age >= p.lifetime {
            commands.entity(ent).despawn();
            continue;
        }
        p.vel.y += p.gravity * dt;
        tf.translation += p.vel * dt;
        if p.vel.length_squared() > 1e-5 {
            tf.look_to(p.vel.normalize(), Vec3::Y);
        }
        let fade = (1.0 - p.age / p.lifetime).clamp(0.0, 1.0);
        tf.scale = p.base_scale * fade;
    }

    for (ent, mut tf, mut r) in &mut rings {
        r.age += dt;
        if r.age >= r.lifetime {
            commands.entity(ent).despawn();
            continue;
        }
        let t = (r.age / r.lifetime).clamp(0.0, 1.0);
        let s = r.start_scale + (r.end_scale - r.start_scale) * t;
        let thickness = (1.0 - t).max(0.05);
        tf.scale = Vec3::new(s, s * thickness, s);
    }

    for (ent, mut light, mut f) in &mut lights {
        f.age += dt;
        if f.age >= f.lifetime {
            commands.entity(ent).despawn();
            continue;
        }
        let fade = (1.0 - f.age / f.lifetime).clamp(0.0, 1.0);
        light.intensity = f.base_intensity * fade * fade;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_fx_queue_starts_empty_and_accepts_triggers() {
        let mut q = ActionFxQueue::default();
        assert!(q.0.is_empty());
        q.0.push(ActionFxTrigger::BlockSparks {
            defender: EntityId(1),
            attacker: EntityId(2),
            perfect: true,
        });
        q.0.push(ActionFxTrigger::StartTelegraph {
            who: EntityId(3),
            kind: ActionTelegraphKind::YellowSparks,
            until_ms: 5000,
        });
        q.0.push(ActionFxTrigger::BreakFreeBurst { who: EntityId(1) });
        assert_eq!(q.0.len(), 3);
    }

    #[test]
    fn push_action_fx_events_is_a_noop_when_action_mode_is_off() {
        let events = vec![
            sim::Event::Blocked {
                by: EntityId(2),
                on: EntityId(1),
                ability: play::AbilityId(10),
                amount: 50,
                perfect: true,
            },
            sim::Event::Telegraph {
                by: EntityId(2),
                ability: play::AbilityId(11),
                kind: sim::TelegraphKind::YellowSparks,
                center: [0, 0, 0],
                radius_cm: 200,
                until: 2000,
            },
            sim::Event::BrokeFree {
                who: EntityId(1),
                immune_until: 5000,
            },
        ];
        let mut q = ActionFxQueue::default();
        push_action_fx_events(&events, false, &mut q);
        assert!(q.0.is_empty());

        push_action_fx_events(&events, true, &mut q);
        assert_eq!(q.0.len(), 3);
    }
}
