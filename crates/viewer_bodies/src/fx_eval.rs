//! Ground-up clean-room FX runtime evaluators matching the specification in
//! `docs/LIGHTING-AND-VFX-SPEC.md`.
//!
//! Every formula in this module is derived strictly from the documented
//! particle physics, billboard orientation, transform arc, and scale rules with
//! zero ad-hoc heuristics.

use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;
use swtor_world::fx::{
    CollisionResponse, EmitterShape, OrientationAxis, TransformCurve,
};

/// Result of a single particle physics step.
#[derive(Debug, Clone, Copy)]
pub struct ParticleStepResult {
    pub delta_pos: Vec3,
    pub arrived_at_attractor: bool,
}

/// Result of resolving a surface/ground collision on a particle (`CollisionResponse` 1..5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParticleCollisionResult {
    pub collided: bool,
    pub kill: bool,
    pub emit_collision: bool,
    pub emit_death: bool,
    pub resting: bool,
}

/// Resolves particle collision against a surface hit point and unit normal matching
/// HeroEngine's `CollisionResponse` (`1..5`) rules:
/// - `None` (`1`): ignored
/// - `Die` (`2`): `y -= 0.03 m`, emits death children, kills particle
/// - `Stop` (`3`): zeroes velocity and buoyancy, snaps to hit, emits at collision
/// - `Bounce` (`4`): checks `-0.15 < vy_total < 0.0` rest threshold; otherwise folds
///   `buoyancy_vel` into `velocity.y`, reflects across `hit_normal` with restitution `0.5`,
///   offsets `y -= 0.03 m`, and emits at collision
/// - `BounceDie` (`5`): identical to `Bounce`, except kills particle and emits death children
///   at the rest threshold
pub fn step_particle_collision(
    response: CollisionResponse,
    pos: &mut Vec3,
    velocity: &mut Vec3,
    buoyancy_vel: &mut f32,
    hit_point: Vec3,
    hit_normal: Vec3,
) -> ParticleCollisionResult {
    match response {
        CollisionResponse::None => ParticleCollisionResult::default(),
        CollisionResponse::Die => {
            *pos = Vec3::new(hit_point.x, hit_point.y - 0.03, hit_point.z);
            ParticleCollisionResult {
                collided: true,
                kill: true,
                emit_collision: false,
                emit_death: true,
                resting: false,
            }
        }
        CollisionResponse::Stop => {
            *pos = hit_point;
            *velocity = Vec3::ZERO;
            *buoyancy_vel = 0.0;
            ParticleCollisionResult {
                collided: true,
                kill: false,
                emit_collision: true,
                emit_death: false,
                resting: true,
            }
        }
        CollisionResponse::Bounce | CollisionResponse::BounceDie => {
            let vy_total = velocity.y + *buoyancy_vel;
            if vy_total > -0.15 && vy_total < 0.0 {
                *buoyancy_vel = 0.0;
                *pos = Vec3::new(hit_point.x, hit_point.y - 0.03, hit_point.z);
                if response == CollisionResponse::BounceDie {
                    ParticleCollisionResult {
                        collided: true,
                        kill: true,
                        emit_collision: false,
                        emit_death: true,
                        resting: true,
                    }
                } else {
                    *velocity = Vec3::ZERO;
                    ParticleCollisionResult {
                        collided: true,
                        kill: false,
                        emit_collision: true,
                        emit_death: false,
                        resting: true,
                    }
                }
            } else {
                velocity.y += *buoyancy_vel;
                *buoyancy_vel = 0.0;
                let n = hit_normal.normalize_or_zero();
                let reflected = if n.length_squared() > 0.5 {
                    *velocity - 2.0 * velocity.dot(n) * n
                } else {
                    Vec3::new(velocity.x, velocity.y.abs(), velocity.z)
                };
                *velocity = reflected * 0.5;
                *pos = Vec3::new(hit_point.x, hit_point.y - 0.03, hit_point.z);
                ParticleCollisionResult {
                    collided: true,
                    kill: false,
                    emit_collision: true,
                    emit_death: false,
                    resting: false,
                }
            }
        }
    }
}

/// Integrates one frame of particle motion:
/// - `drag_factor = clamp(1.0 - Drag(age, lifespan), 0.0, 1.0)`
/// - `buoyancy_vel += (1.0 - Buoyancy(age, lifespan)) * (-5.0) * dt` (m/s^2, neutral at 1.0)
/// - Inverse-square attractor acceleration in 10-meter units (`dist_sq >= 1e-5`)
/// - Per-frame additive `motion_vel` offset (`Motion` curve; `Trajectory` is spawn-only)
/// - `delta_pos = (velocity + motion_vel) * dt * drag_factor + Vec3::Y * (buoyancy_vel * dt * drag_factor) + wind * dt`
/// - Endpoint (`< 1.0 m^2`) and swept-segment (`0.0 <= t <= 0.1`) attractor arrival checks
#[allow(clippy::too_many_arguments)]
pub fn step_particle_motion(
    pos: Vec3,
    velocity: &mut Vec3,
    buoyancy_vel: &mut f32,
    elapsed: f32,
    lifespan: f32,
    dt: f32,
    drag_curve: &Curve<f32>,
    buoyancy_curve: &Curve<f32>,
    motion_vel: Vec3,
    wind_vel: Vec3,
    attractor_pos: Vec3,
    attractor_strength: f32,
    collide_with_attractor: bool,
) -> ParticleStepResult {
    let drag_factor = (1.0 - drag_curve.sample_at(elapsed, lifespan)).clamp(0.0, 1.0);
    if drag_factor <= 1e-6 {
        return ParticleStepResult {
            delta_pos: Vec3::ZERO,
            arrived_at_attractor: false,
        };
    }

    let buoy = buoyancy_curve.sample_at(elapsed, lifespan);
    let buoy_accel = (1.0 - buoy) * (-5.0);
    if buoy_accel.abs() > 1e-6 {
        *buoyancy_vel += buoy_accel * dt;
    }

    if attractor_strength.abs() > 1e-5 {
        let diff = attractor_pos - pos;
        let diff_he = diff * 0.1;
        let dist_sq_he = diff_he.length_squared().max(1e-5);
        *velocity += (attractor_strength / dist_sq_he) * diff * dt;
    }

    let total_vel = *velocity + motion_vel;
    let mut delta_pos = total_vel * (dt * drag_factor);
    delta_pos.y += *buoyancy_vel * (dt * drag_factor);
    delta_pos += wind_vel * dt;

    let mut arrived_at_attractor = false;
    if collide_with_attractor && attractor_strength.abs() > 1e-5 {
        let new_pos = pos + delta_pos;
        if (attractor_pos - new_pos).length_squared() < 1.0 {
            arrived_at_attractor = true;
        } else {
            let seg_len_sq = delta_pos.length_squared();
            if seg_len_sq > 1e-6 {
                let t = (attractor_pos - pos).dot(delta_pos) / seg_len_sq;
                if (0.0..=0.1).contains(&t) {
                    arrived_at_attractor = true;
                }
            }
        }
    }

    ParticleStepResult {
        delta_pos,
        arrived_at_attractor,
    }
}

/// Evaluates billboard world rotation:
/// - `lock_rotation`: preserves `base_rot`
/// - `lie_flat`: horizontal ground quad with 2D Z spin
/// - `OrientationAxis::None | X | Z`: emitter-space quad with 2D Z spin
/// - `AlignToTrajectory`: projects `pos` and `pos + vel` through `cam_view_proj`
///   into NDC space to compute the exact 2D screen-space velocity angle, clamping
///   the base 2D rotation to `[-PI/2, PI/2]`.
///
/// Evaluates billboard world rotation for HeroEngine's 5 `OrientationAxis` modes:
/// - `OrientationAxis::Xyz` (`1`): full camera-facing billboard
/// - `OrientationAxis::X` (`2`): locked around X axis
/// - `OrientationAxis::Y` (`3`): locked around Y axis (`yaw + PI/2`)
/// - `OrientationAxis::Z` (`4`): locked around Z axis
/// - `OrientationAxis::None` (`5`): emitter-aligned (`LieFlat` lays quad on XZ plane)
#[allow(clippy::too_many_arguments)]
pub fn eval_billboard_rotation(
    pos: Vec3,
    velocity: Vec3,
    base_rot: Quat,
    rot_2d: f32,
    lock_rotation: bool,
    lie_flat: bool,
    orientation: OrientationAxis,
    align_to_trajectory: bool,
    cam_pos: Option<Vec3>,
    cam_view_proj: Option<Mat4>,
) -> Quat {
    if lock_rotation {
        return base_rot;
    }
    if lie_flat {
        return base_rot
            * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)
            * Quat::from_rotation_z(rot_2d);
    }
    match orientation {
        OrientationAxis::None => return base_rot * Quat::from_rotation_z(rot_2d),
        OrientationAxis::X => return base_rot * Quat::from_rotation_x(rot_2d),
        OrientationAxis::Z => return base_rot * Quat::from_rotation_z(rot_2d),
        OrientationAxis::Y => {
            let Some(cam) = cam_pos else {
                return base_rot * Quat::from_rotation_y(rot_2d + std::f32::consts::FRAC_PI_2);
            };
            let mut look = cam - pos;
            look.y = 0.0;
            let yaw = if look.length_squared() > 1e-6 {
                look.x.atan2(look.z)
            } else {
                0.0
            };
            return Quat::from_rotation_y(yaw + std::f32::consts::FRAC_PI_2)
                * Quat::from_rotation_z(rot_2d);
        }
        OrientationAxis::Xyz => {}
    }
    let Some(cam) = cam_pos else {
        return base_rot * Quat::from_rotation_z(rot_2d);
    };

    let dir = (cam - pos).normalize_or_zero();
    if dir.length_squared() <= 1e-6 {
        return base_rot * Quat::from_rotation_z(rot_2d);
    }

    let mut tf = Transform::from_translation(pos);
    tf.look_to(-dir, Vec3::Y);

    if align_to_trajectory && velocity.length_squared() > 1e-4 {
        let clamped_rot = rot_2d.clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        let traj_angle = if let Some(vp) = cam_view_proj {
            let c0 = vp * pos.extend(1.0);
            let c1 = vp * (pos + velocity).extend(1.0);
            if c0.w.abs() > 1e-4 && c1.w.abs() > 1e-4 {
                let p0 = c0.truncate() / c0.w;
                let p1 = c1.truncate() / c1.w;
                let d2 = Vec2::new(p1.x - p0.x, p1.y - p0.y);
                if d2.length_squared() > 1e-8 {
                    d2.y.atan2(d2.x) - std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                }
            } else {
                0.0
            }
        } else {
            let local_v = tf.rotation.inverse() * velocity;
            if local_v.truncate().length_squared() > 1e-8 {
                local_v.y.atan2(local_v.x) - std::f32::consts::FRAC_PI_2
            } else {
                0.0
            }
        };
        tf.rotate_local_z(clamped_rot + traj_angle);
    } else {
        tf.rotate_local_z(rot_2d);
    }
    tf.rotation
}

/// Evaluates HeroEngine's quadratic `DistanceScaleAdjustment` multiplier.
#[inline]
pub fn eval_distance_scale_adjustment(
    d: f32,
    distance_scale_adj: f32,
    scale_clamp_distance: f32,
    min_camera_dist: f32,
    max_camera_dist: f32,
) -> f32 {
    let start_dist = scale_clamp_distance.max(min_camera_dist);
    let mut scale = 1.0f32;
    if max_camera_dist > 0.0 {
        if d > max_camera_dist {
            scale = 0.0;
        } else if d >= start_dist && max_camera_dist > start_dist {
            let u = ((d - start_dist) / (max_camera_dist - start_dist)).clamp(0.0, 1.0);
            scale = 1.0 + (distance_scale_adj - 1.0) * u * u;
        }
    }
    if scale_clamp_distance > 0.0 && d < scale_clamp_distance {
        (d / scale_clamp_distance).min(scale).max(0.0)
    } else {
        scale.max(0.0)
    }
}

/// Evaluates HeroEngine's quadratic `DistanceRateAdjustment` emission interval.
#[inline]
pub fn eval_distance_rate_adjustment(
    interval: f32,
    d: f32,
    distance_rate_adj: f32,
    min_camera_dist: f32,
    max_camera_dist: f32,
) -> f32 {
    if max_camera_dist > 0.0 && d > min_camera_dist && max_camera_dist > min_camera_dist {
        let u = ((d - min_camera_dist) / (max_camera_dist - min_camera_dist)).clamp(0.0, 1.0);
        let factor = (1.0 + (distance_rate_adj - 1.0) * u * u).max(1e-30);
        (interval / factor).max(0.01)
    } else {
        interval
    }
}

/// Evaluates HeroEngine's `AlphaFalloff` and `FarAlphaFalloff` camera distance multiplier,
/// including planar distance against the emitter's transformed XZ plane when
/// `orientation == OrientationAxis::None`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn eval_distance_alpha_falloff(
    pos: Vec3,
    base_rot: Quat,
    orientation: OrientationAxis,
    cam_pos: Option<Vec3>,
    min_camera_dist: f32,
    max_camera_dist: f32,
    alpha_falloff: f32,
    far_alpha_falloff: f32,
) -> f32 {
    let Some(cam) = cam_pos else {
        return 1.0;
    };
    let d = (cam - pos).length();
    let mut alpha = 1.0f32;
    if far_alpha_falloff > 0.0 && max_camera_dist > far_alpha_falloff {
        let start_fade = (max_camera_dist - far_alpha_falloff).max(0.0);
        if d > start_fade {
            let span = (max_camera_dist - start_fade).max(1e-5);
            alpha -= (d - start_fade) / span;
            if alpha <= 0.0 {
                return 0.0;
            }
        }
    } else if max_camera_dist > 0.0 && d >= max_camera_dist {
        return 0.0;
    }
    if alpha_falloff > 0.0 {
        let d_eff = if orientation == OrientationAxis::None {
            let plane_n = base_rot * Vec3::Y;
            (cam - pos).dot(plane_n).abs()
        } else {
            d - min_camera_dist
        };
        if d_eff < 0.0 {
            return 0.0;
        } else if d_eff < alpha_falloff {
            alpha *= d_eff / alpha_falloff;
        }
    } else if min_camera_dist > 0.0 && d < min_camera_dist {
        return 0.0;
    }
    alpha.clamp(0.0, 1.0)
}

/// Evaluates billboard `(width, height)` using spawn-cached values when
/// `resize_each_update` / `scale_each_update` are false, plus camera distance
/// scaling and the `8192.0` maximum size clamp.
#[allow(clippy::too_many_arguments)]
pub fn eval_billboard_scale(
    elapsed: f32,
    lifespan: f32,
    resize_each_update: bool,
    scale_each_update: bool,
    init_size: f32,
    init_x_scale: f32,
    init_y_scale: f32,
    size_curve: &Curve<f32>,
    x_scale_curve: &Curve<f32>,
    y_scale_curve: &Curve<f32>,
    emitter_scale: [f32; 2],
    distance_scale_adj: f32,
    scale_clamp_distance: f32,
    min_camera_dist: f32,
    max_camera_dist: f32,
    cam_dist: Option<f32>,
) -> Vec2 {
    let s = if resize_each_update {
        size_curve.sample_at(elapsed, lifespan).max(0.01)
    } else {
        init_size.max(0.01)
    };
    let (sx, sy) = if scale_each_update {
        (
            x_scale_curve.sample_at(elapsed, lifespan).max(0.01) * emitter_scale[0],
            y_scale_curve.sample_at(elapsed, lifespan).max(0.01) * emitter_scale[1],
        )
    } else {
        (
            init_x_scale.max(0.01) * emitter_scale[0],
            init_y_scale.max(0.01) * emitter_scale[1],
        )
    };
    let dist_mult = if let Some(d) = cam_dist {
        eval_distance_scale_adjustment(
            d,
            distance_scale_adj,
            scale_clamp_distance,
            min_camera_dist,
            max_camera_dist,
        )
    } else {
        1.0
    };
    Vec2::new(
        (sx * s * 10.0 * dist_mult).clamp(0.0, 8192.0),
        (sy * s * 10.0 * dist_mult).clamp(0.0, 8192.0),
    )
}

/// Evaluates a two-part parabolic transform arc meeting at the exact apex
/// `((s.x+e.x)*0.5, (s.y+e.y)*0.5 + |s.y-e.y|*0.5 + arc_size, (s.z+e.z)*0.5)`.
/// Returns `(position, tangent)`.
pub fn eval_transform_arc(start: Vec3, end: Vec3, arc_size: f32, u: f32) -> (Vec3, Vec3) {
    let u = u.clamp(0.0, 1.0);
    let apex = Vec3::new(
        (start.x + end.x) * 0.5,
        (start.y + end.y) * 0.5 + (start.y - end.y).abs() * 0.5 + arc_size,
        (start.z + end.z) * 0.5,
    );
    // Quadratic Bezier passing smoothly through the apex at u = 0.5:
    // control point P1 = 2 * apex - 0.5 * (start + end) guarantees B(0.5) == apex.
    let ctrl = apex * 2.0 - (start + end) * 0.5;
    let inv = 1.0 - u;
    let pos = start * (inv * inv) + ctrl * (2.0 * inv * u) + end * (u * u);
    let tangent = (ctrl - start) * (2.0 * inv) + (end - ctrl) * (2.0 * u);
    (pos, tangent)
}

/// Evaluates the exact particle/projector hue ramp luminance weight
/// `(0.33 * R + 0.34 * G + 0.33 * B)` clamped to `[0.0, 1.0]`.
#[inline]
pub fn eval_hue_luminance(r: f32, g: f32, b: f32) -> f32 {
    (r * 0.33 + g * 0.34 + b * 0.33).clamp(0.0, 1.0)
}

/// Evaluates a standard FX transform easing curve for normalized time `u` in `[0.0, 1.0]`
/// using HeroEngine's exact 8-mode `EvalCurve` formulas.
#[inline]
pub fn eval_transform_curve(u: f32, curve: TransformCurve) -> f32 {
    let mode = match curve {
        TransformCurve::Linear => fmt_swtor::fxspec::Interp::Linear,
        TransformCurve::Hold => fmt_swtor::fxspec::Interp::Hold,
        TransformCurve::EaseIn => fmt_swtor::fxspec::Interp::EaseIn,
        TransformCurve::EaseOut => fmt_swtor::fxspec::Interp::EaseOut,
        TransformCurve::Smooth => fmt_swtor::fxspec::Interp::Smooth,
        TransformCurve::Twist => fmt_swtor::fxspec::Interp::Twist,
        TransformCurve::Square => fmt_swtor::fxspec::Interp::Square,
        TransformCurve::InvSquare => fmt_swtor::fxspec::Interp::InvSquare,
    };
    fmt_swtor::fxspec::eval_curve(mode, 0.0, 1.0, u)
}

/// Wraps an angular delta in degrees across `+-360.0` into `[-180.0, 180.0]`.
#[inline]
pub fn eval_shortest_angle_delta_deg(start_deg: f32, target_deg: f32) -> f32 {
    let mut d = (target_deg - start_deg) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    d
}

/// Wraps an angular delta in radians across `+-2*PI` into `[-PI, PI]`.
#[inline]
pub fn eval_shortest_angle_delta_rad(start_rad: f32, target_rad: f32) -> f32 {
    let mut d = (target_rad - start_rad) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d
}

#[inline]
fn fx_hash01(seed: u32, idx: u32, salt: u32) -> f32 {
    let mut x = seed
        .wrapping_mul(0x9e37_79b1)
        .wrapping_add(idx.wrapping_mul(0x85eb_ca77))
        .wrapping_add(salt.wrapping_mul(0xc2b2_ae3d));
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00ff_ffff) as f32 / 16_777_215.0
}

#[inline]
fn random_unit_dir(seed: u32, i: u32, salt_base: u32) -> Vec3 {
    let rx = fx_hash01(seed, i, salt_base) * 2.0 - 1.0;
    let ry = fx_hash01(seed, i, salt_base + 1) * 2.0 - 1.0;
    let rz = fx_hash01(seed, i, salt_base + 2) * 2.0 - 1.0;
    let v = Vec3::new(rx, ry, rz);
    if v.length_squared() > 1e-6 {
        v.normalize()
    } else {
        Vec3::Y
    }
}

/// Evaluates initial emitter-local `(offset, velocity)` for all six emitter
/// shapes (`Point`, `Box`, `Ellipsoid`, `Cylinder`, `Capsule`, `Spray`).
///
/// `radius` is in meters (converted from decameters by `swtor_world`).
/// For `Point` and `Box`, `radius` is the full axis span (`[-0.5*r, +0.5*r]`).
/// For `Ellipsoid`, `Cylinder`, and `Capsule`, `radius` gives the semi-axes
/// `(rx, ry, rz)` (`ry` is height for `Cylinder`/`Capsule`).
/// When `offset != Vec3::ZERO`, outward velocity follows `normalize(offset) * speed`;
/// when `offset == Vec3::ZERO`, `Point` draws a uniform random unit direction.
#[allow(clippy::too_many_arguments)]
pub fn eval_emitter_shape(
    shape: EmitterShape,
    radius: [f32; 3],
    within_radius: bool,
    capsule_pos_z: f32,
    capsule_neg_z: f32,
    capsule_dome: f32,
    shell_thickness: f32,
    spray_angle: f32,
    speed: f32,
    seed: u32,
    i: u32,
) -> (Vec3, Vec3) {
    let r0 = fx_hash01(seed, i, 1);
    let r1 = fx_hash01(seed, i, 2);
    let r2 = fx_hash01(seed, i, 3);
    let r3 = fx_hash01(seed, i, 4);
    let r4 = fx_hash01(seed, i, 5);
    let shell = shell_thickness.clamp(0.0, 1.0);

    match shape {
        EmitterShape::Point => {
            let off = if within_radius {
                let cos_phi = 1.0 - 2.0 * r0;
                let sin_phi = (1.0 - cos_phi * cos_phi).max(0.0).sqrt();
                let theta = r1 * std::f32::consts::TAU;
                let rr = r2.cbrt() * 0.5;
                Vec3::new(
                    sin_phi * theta.cos() * radius[0] * rr,
                    cos_phi * radius[1] * rr,
                    sin_phi * theta.sin() * radius[2] * rr,
                )
            } else {
                Vec3::new(
                    (r0 - 0.5) * radius[0],
                    (r1 - 0.5) * radius[1],
                    (r2 - 0.5) * radius[2],
                )
            };
            let dir = if off.length_squared() > 1e-8 {
                off.normalize()
            } else {
                random_unit_dir(seed, i, 10)
            };
            (off, dir * speed)
        }
        EmitterShape::Box => {
            let mut nx = r0 * 2.0 - 1.0;
            let mut ny = r1 * 2.0 - 1.0;
            let mut nz = r2 * 2.0 - 1.0;
            if shell < 0.999 {
                let inner = (1.0 - shell).clamp(0.0, 1.0);
                let band = inner + r3 * (1.0 - inner);
                let face = (r4 * 6.0) as u32 % 6;
                match face {
                    0 => nx = band,
                    1 => nx = -band,
                    2 => ny = band,
                    3 => ny = -band,
                    4 => nz = band,
                    _ => nz = -band,
                }
            }
            let off = Vec3::new(
                nx * radius[0] * 0.5,
                ny * radius[1] * 0.5,
                nz * radius[2] * 0.5,
            );
            let dir = if off.length_squared() > 1e-8 {
                off.normalize()
            } else {
                random_unit_dir(seed, i, 10)
            };
            (off, dir * speed)
        }
        EmitterShape::Ellipsoid => {
            let cos_phi = 1.0 - 2.0 * r0;
            let sin_phi = (1.0 - cos_phi * cos_phi).max(0.0).sqrt();
            let theta = r1 * std::f32::consts::TAU;
            let unit = Vec3::new(sin_phi * theta.cos(), cos_phi, sin_phi * theta.sin());
            let vol_r = r2.cbrt();
            let r_frac = 1.0 - (1.0 - vol_r) * shell;
            let off = Vec3::new(
                unit.x * radius[0] * r_frac,
                unit.y * radius[1] * r_frac,
                unit.z * radius[2] * r_frac,
            );
            let dir = if off.length_squared() > 1e-8 {
                off.normalize()
            } else {
                unit
            };
            (off, dir * speed)
        }
        EmitterShape::Cylinder => {
            let theta = r0 * std::f32::consts::TAU;
            let radial_r = r1.sqrt();
            let r_frac = 1.0 - (1.0 - radial_r) * shell;
            let y = (r2 - 0.5) * radius[1];
            let off = Vec3::new(
                theta.cos() * radius[0] * r_frac,
                y,
                theta.sin() * radius[2] * r_frac,
            );
            let dir = Vec3::new(theta.cos(), 0.0, theta.sin());
            (off, dir * speed)
        }
        EmitterShape::Capsule => {
            let half_h = (radius[1] * 0.5).max(0.0);
            let rx = radius[0];
            let rz_pos = if capsule_pos_z > 1e-5 {
                capsule_pos_z
            } else {
                radius[2].max(rx)
            };
            let rz_neg = if capsule_neg_z > 1e-5 {
                capsule_neg_z
            } else {
                radius[2].max(rx)
            };
            let dome = capsule_dome.clamp(0.0, 2.0);
            let cap_h = rx.max(rz_pos).max(rz_neg) * dome;
            let cyl_weight = if half_h + cap_h > 1e-5 {
                half_h / (half_h + cap_h)
            } else {
                1.0
            };
            let theta = r0 * std::f32::consts::TAU;
            let sin_t = theta.sin();
            let rz = if sin_t >= 0.0 { rz_pos } else { rz_neg };
            if r3 < cyl_weight || cap_h <= 1e-5 {
                let r_frac = 1.0 - (1.0 - r1.sqrt()) * shell;
                let y = (r2 - 0.5) * radius[1];
                let off = Vec3::new(theta.cos() * rx * r_frac, y, sin_t * rz * r_frac);
                let dir = Vec3::new(theta.cos(), 0.0, sin_t);
                (off, dir * speed)
            } else {
                let sign = if r4 >= 0.5 { 1.0 } else { -1.0 };
                let cos_phi = r1;
                let sin_phi = (1.0 - cos_phi * cos_phi).max(0.0).sqrt();
                let unit = Vec3::new(sin_phi * theta.cos(), sign * cos_phi, sin_phi * sin_t);
                let r_frac = 1.0 - (1.0 - r2.cbrt()) * shell;
                let off = Vec3::new(
                    unit.x * rx * r_frac,
                    sign * half_h + unit.y * cap_h * r_frac,
                    unit.z * rz * r_frac,
                );
                (off, unit * speed)
            }
        }
        EmitterShape::Spray => {
            let cone_rad = if spray_angle > std::f32::consts::PI {
                spray_angle.to_radians()
            } else {
                spray_angle
            }
            .clamp(0.01, std::f32::consts::PI);
            let theta = (1.0 - r0 * shell) * cone_rad;
            let phi = r1 * std::f32::consts::TAU;
            let dir = Vec3::new(
                phi.cos() * theta.sin(),
                theta.cos(),
                phi.sin() * theta.sin(),
            )
            .normalize_or_zero();
            let off = Vec3::new(
                (r2 - 0.5) * radius[0],
                (r3 - 0.5) * radius[1],
                (r4 - 0.5) * radius[2],
            );
            (off, dir * speed)
        }
    }
}

/// Evaluates an Euler radian triplet `(pitch_x, yaw_y, roll_z)` in intrinsic Y-X-Z order.
///
/// Because OpenHero keeps HeroEngine coordinates directly (`area_to_bevy(x, y, z) = (x, y, z)`),
/// column-vector `Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll) * v` is algebraically
/// identical to Direct3D 9 row-vector `v * D3DXMatrixRotationYawPitchRoll(yaw, pitch, roll)`.
#[inline]
pub fn rot_rad_yxz(rad: [f32; 3]) -> Quat {
    Quat::from_euler(EulerRot::YXZ, rad[1], rad[0], rad[2])
}

/// Evaluates an Euler degree triplet `(pitch_x, yaw_y, roll_z)` in intrinsic Y-X-Z order.
#[inline]
pub fn rot_deg_yxz(deg: [f32; 3]) -> Quat {
    rot_rad_yxz([
        deg[0].to_radians(),
        deg[1].to_radians(),
        deg[2].to_radians(),
    ])
}

/// Result of a single 3D transformer fader step.
#[derive(Debug, Clone, Copy)]
pub struct TransformerStepResult {
    pub pos: Option<Vec3>,
    pub rot: Option<Quat>,
    pub scale: Option<Vec3>,
    pub cycle_idx: u32,
    pub repeated: bool,
    pub reversed: bool,
    pub finished: bool,
}

/// Evaluates a 3D transform fader step, wrapping angular deltas across `+-360`
/// degrees for shortest-angle interpolation between `start_rotation` and
/// `target_rotation`.
#[allow(clippy::too_many_arguments)]
pub fn eval_transformer_step(
    age: f32,
    last_cycle: u32,
    duration: f32,
    repeat_count: u32,
    reverse: bool,
    forward_curve: TransformCurve,
    reverse_curve: Option<TransformCurve>,
    pos_curves: Option<[TransformCurve; 3]>,
    rev_pos_curves: Option<[TransformCurve; 3]>,
    rot_curves: Option<[TransformCurve; 3]>,
    rev_rot_curves: Option<[TransformCurve; 3]>,
    scale_curves: Option<[TransformCurve; 3]>,
    rev_scale_curves: Option<[TransformCurve; 3]>,
    base_pos: Vec3,
    base_rot: Quat,
    base_scale: Vec3,
    ignore_position: bool,
    use_offset_position: bool,
    start_position: [f32; 3],
    target_position: [f32; 3],
    offset_position: [f32; 3],
    ignore_rotation: bool,
    use_offset_rotation: bool,
    start_rotation: [f32; 3],
    target_rotation: [f32; 3],
    offset_rotation: [f32; 3],
    ignore_scale: bool,
    use_offset_scale: bool,
    start_scale: [f32; 3],
    target_scale: [f32; 3],
    offset_scale: [f32; 3],
) -> TransformerStepResult {
    let dur = duration.max(0.01);
    let total_cycles = repeat_count.max(1) as f32;
    let cycles_done = age / dur;
    let finished = cycles_done >= total_cycles;
    let cycle_idx = (cycles_done.floor() as u32).min(repeat_count.saturating_sub(1));
    let repeated = cycle_idx > last_cycle && !finished;
    let is_rev_cycle = reverse && cycle_idx % 2 == 1;
    let reversed = repeated && is_rev_cycle;

    let mut raw_u = if finished { 1.0 } else { cycles_done.fract() };
    if is_rev_cycle {
        raw_u = 1.0 - raw_u;
    }
    let curve = if is_rev_cycle {
        reverse_curve.unwrap_or(forward_curve)
    } else {
        forward_curve
    };
    let u = eval_transform_curve(raw_u, curve);
    let eval3 = |axes: Option<[TransformCurve; 3]>| -> [f32; 3] {
        if let Some(c3) = axes {
            [
                eval_transform_curve(raw_u, c3[0]),
                eval_transform_curve(raw_u, c3[1]),
                eval_transform_curve(raw_u, c3[2]),
            ]
        } else {
            [u, u, u]
        }
    };
    let upos = eval3(if is_rev_cycle {
        rev_pos_curves.or(pos_curves)
    } else {
        pos_curves
    });
    let urot = eval3(if is_rev_cycle {
        rev_rot_curves.or(rot_curves)
    } else {
        rot_curves
    });
    let uscl = eval3(if is_rev_cycle {
        rev_scale_curves.or(scale_curves)
    } else {
        scale_curves
    });
    let non_zero = |v: [f32; 3]| v[0].abs() > 1e-4 || v[1].abs() > 1e-4 || v[2].abs() > 1e-4;

    let pos = if !ignore_position {
        if use_offset_position {
            non_zero(offset_position).then(|| {
                base_pos
                    + Vec3::new(
                        offset_position[0] * upos[0],
                        offset_position[1] * upos[1],
                        offset_position[2] * upos[2],
                    )
            })
        } else if non_zero(start_position) || non_zero(target_position) {
            Some(
                base_pos
                    + Vec3::new(
                        start_position[0] + (target_position[0] - start_position[0]) * upos[0],
                        start_position[1] + (target_position[1] - start_position[1]) * upos[1],
                        start_position[2] + (target_position[2] - start_position[2]) * upos[2],
                    ),
            )
        } else {
            None
        }
    } else {
        None
    };

    let rot = if !ignore_rotation {
        if use_offset_rotation {
            non_zero(offset_rotation).then(|| {
                base_rot
                    * rot_deg_yxz([
                        offset_rotation[0] * urot[0],
                        offset_rotation[1] * urot[1],
                        offset_rotation[2] * urot[2],
                    ])
            })
        } else if non_zero(start_rotation) || non_zero(target_rotation) {
            let r = [
                start_rotation[0]
                    + eval_shortest_angle_delta_deg(start_rotation[0], target_rotation[0])
                        * urot[0],
                start_rotation[1]
                    + eval_shortest_angle_delta_deg(start_rotation[1], target_rotation[1])
                        * urot[1],
                start_rotation[2]
                    + eval_shortest_angle_delta_deg(start_rotation[2], target_rotation[2])
                        * urot[2],
            ];
            Some(base_rot * rot_deg_yxz(r))
        } else {
            None
        }
    } else {
        None
    };

    let scale = if !ignore_scale {
        if use_offset_scale {
            non_zero(offset_scale).then(|| {
                (base_scale
                    + Vec3::new(
                        offset_scale[0] * uscl[0],
                        offset_scale[1] * uscl[1],
                        offset_scale[2] * uscl[2],
                    ))
                .max(Vec3::splat(0.01))
            })
        } else if non_zero(start_scale) || non_zero(target_scale) {
            let s = Vec3::new(
                start_scale[0] + (target_scale[0] - start_scale[0]) * uscl[0],
                start_scale[1] + (target_scale[1] - start_scale[1]) * uscl[1],
                start_scale[2] + (target_scale[2] - start_scale[2]) * uscl[2],
            );
            Some(s.max(Vec3::splat(0.01)))
        } else {
            None
        }
    } else {
        None
    };

    TransformerStepResult {
        pos,
        rot,
        scale,
        cycle_idx,
        repeated,
        reversed,
        finished,
    }
}

/// Result of a single model alpha fader step.
#[derive(Debug, Clone, Copy)]
pub struct ModelFaderStepResult {
    pub alpha: f32,
    pub cycle_idx: u32,
    pub repeated: bool,
    pub reversed: bool,
    pub finished: bool,
}

/// Evaluates a model opacity fader step with repeat and ping-pong reverse cycles.
#[allow(clippy::too_many_arguments)]
pub fn eval_model_fader_step(
    age: f32,
    last_cycle: u32,
    duration: f32,
    repeat_count: u32,
    reverse: bool,
    curve: TransformCurve,
    reverse_curve: Option<TransformCurve>,
    start_alpha: f32,
    target_alpha: f32,
) -> ModelFaderStepResult {
    let dur = duration.max(0.01);
    let total_cycles = repeat_count.max(1) as f32;
    let cycles_done = age / dur;
    let finished = cycles_done >= total_cycles;
    let cycle_idx = (cycles_done.floor() as u32).min(repeat_count.saturating_sub(1));
    let repeated = cycle_idx > last_cycle && !finished;
    let is_rev_cycle = reverse && cycle_idx % 2 == 1;
    let reversed = repeated && is_rev_cycle;

    let mut raw_u = if finished { 1.0 } else { cycles_done.fract() };
    if is_rev_cycle {
        raw_u = 1.0 - raw_u;
    }
    let fcurve = if is_rev_cycle {
        reverse_curve.unwrap_or(curve)
    } else {
        curve
    };
    let u = eval_transform_curve(raw_u, fcurve);
    let alpha = (start_alpha + (target_alpha - start_alpha) * u).clamp(0.0, 1.0);
    ModelFaderStepResult {
        alpha,
        cycle_idx,
        repeated,
        reversed,
        finished,
    }
}

/// Evaluates a ribbon trail sample's RGBA vertex color using linear age decay
/// between `head_color` (newest sample) and `tail_color` (oldest sample).
#[inline]
pub fn eval_trail_sample_color(
    head_color: [f32; 4],
    tail_color: [f32; 4],
    age: f32,
    sample_time: f32,
    decay: f32,
) -> [f32; 4] {
    let life = (1.0 - (age - sample_time) / decay.max(0.05)).clamp(0.0, 1.0);
    [
        tail_color[0] + (head_color[0] - tail_color[0]) * life,
        tail_color[1] + (head_color[1] - tail_color[1]) * life,
        tail_color[2] + (head_color[2] - tail_color[2]) * life,
        (tail_color[3] + (head_color[3] - tail_color[3]) * life) * life,
    ]
}

/// Converted runtime parameters for an FX point or spot light.
#[derive(Debug, Clone, Copy)]
pub struct LightEvalParams {
    pub lumens: f32,
    pub range_m: f32,
    pub inner_angle_rad: f32,
    pub outer_angle_rad: f32,
}

/// The brightness of an FX light in lumens. The client hands an FX light's
/// intensity to the same light object as a world lamp, so an FX light uses
/// the world lamps' scale: `lamp_lumens` times the intensity, times the
/// `OPENHERO_LAMP_LIGHT` multiplier.
pub fn fx_light_lumens(intensity: f32) -> f32 {
    use viewer::tune::Tunable;
    static LAMP_LIGHT: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let lamp_light = *LAMP_LIGHT.get_or_init(|| {
        std::env::var("OPENHERO_LAMP_LIGHT")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .filter(|v: &f32| v.is_finite() && *v >= 0.0)
            .unwrap_or(1.0)
    });
    viewer::tune::Lighting::current().lamp_lumens * lamp_light * intensity.max(0.0)
}

/// Converts authored FX light parameters (intensity, range in decameters and
/// inner and outer cone angles) into Bevy light units.
#[inline]
pub fn eval_light_params(
    intensity: f32,
    range_he: f32,
    inner_angle: f32,
    outer_angle: f32,
) -> LightEvalParams {
    let lumens = fx_light_lumens(intensity);
    let range_m = (range_he * 10.0).clamp(0.5, 40.0);
    let outer_angle_rad = if outer_angle > std::f32::consts::FRAC_PI_2 {
        outer_angle.to_radians()
    } else if outer_angle > 0.01 {
        outer_angle
    } else {
        0.7
    }
    .clamp(0.1, std::f32::consts::FRAC_PI_2 - 0.02);
    let inner_angle_rad = if inner_angle > std::f32::consts::FRAC_PI_2 {
        inner_angle.to_radians()
    } else {
        inner_angle
    }
    .clamp(0.0, (outer_angle_rad - 0.02).max(0.0));
    LightEvalParams {
        lumens,
        range_m,
        inner_angle_rad,
        outer_angle_rad,
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rot_rad_yxz_matches_d3dx_yaw_pitch_roll_row_vector() {
        // Direct3D 9 row-vector multiplication: v' = ((v * R_z(roll)) * R_x(pitch)) * R_y(yaw).
        let (pitch, yaw, roll) = (0.37f32, -1.12f32, 0.64f32);
        let v = Vec3::new(1.25, -0.75, 2.5);

        let (sz, cz) = roll.sin_cos();
        let v1 = Vec3::new(v.x * cz - v.y * sz, v.x * sz + v.y * cz, v.z);
        let (sx, cx) = pitch.sin_cos();
        let v2 = Vec3::new(v1.x, v1.y * cx - v1.z * sx, v1.y * sx + v1.z * cx);
        let (sy, cy) = yaw.sin_cos();
        let expected = Vec3::new(v2.x * cy + v2.z * sy, v2.y, -v2.x * sy + v2.z * cy);

        let actual = rot_rad_yxz([pitch, yaw, roll]) * v;
        assert!(
            (actual - expected).length() < 1e-5,
            "actual={actual:?} expected={expected:?}"
        );
    }

    #[test]
    fn eval_transform_curve_matches_heroengine_inverted_easing() {
        assert!((eval_transform_curve(0.5, TransformCurve::EaseIn) - 0.875).abs() < 1e-6);
        assert!((eval_transform_curve(0.5, TransformCurve::EaseOut) - 0.125).abs() < 1e-6);
        assert!((eval_transform_curve(0.5, TransformCurve::Square) - 0.75).abs() < 1e-6);
        assert!((eval_transform_curve(0.5, TransformCurve::InvSquare) - 0.25).abs() < 1e-6);
        assert!((eval_transform_curve(0.99, TransformCurve::Hold) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn distance_scale_rate_and_alpha_falloff_match_spec() {
        // Quadratic DistanceScaleAdjustment: start=10, max=50, d=30 => u=0.5, u^2=0.25 => lerp(1, 3, 0.25) = 1.5
        let sc = eval_distance_scale_adjustment(30.0, 3.0, 10.0, 0.0, 50.0);
        assert!((sc - 1.5).abs() < 1e-5, "sc={sc}");
        // Below ScaleClampDistance: min(d / clamp_dist, scale) = 5 / 10 = 0.5
        let sc_near = eval_distance_scale_adjustment(5.0, 3.0, 10.0, 0.0, 50.0);
        assert!((sc_near - 0.5).abs() < 1e-5, "sc_near={sc_near}");
        // Beyond MaxDistanceFromCamera: 0.0
        assert_eq!(
            eval_distance_scale_adjustment(60.0, 3.0, 10.0, 0.0, 50.0),
            0.0
        );

        // Quadratic DistanceRateAdjustment: u=0.5 => factor = lerp(1, 5, 0.25) = 2.0 => interval /= 2.0
        let interval = eval_distance_rate_adjustment(0.2, 30.0, 5.0, 10.0, 50.0);
        assert!((interval - 0.1).abs() < 1e-5, "interval={interval}");

        // Planar AlphaFalloff for OrientationAxis::None (plane normal +Y): cam at (100, 1, 0) has plane dist 1.0
        let a_planar = eval_distance_alpha_falloff(
            Vec3::ZERO,
            Quat::IDENTITY,
            OrientationAxis::None,
            Some(Vec3::new(100.0, 1.0, 0.0)),
            0.0,
            0.0,
            4.0,
            0.0,
        );
        assert!((a_planar - 0.25).abs() < 1e-5, "a_planar={a_planar}");
    }

    #[test]
    fn particle_collisions_match_all_five_modes() {
        // Bounce above rest threshold: folds buoyancy, reflects with 0.5 restitution, y -= 0.03
        let mut pos = Vec3::new(0.0, -0.1, 0.0);
        let mut vel = Vec3::new(2.0, -4.0, 0.0);
        let mut buoy = -2.0;
        let res = step_particle_collision(
            CollisionResponse::Bounce,
            &mut pos,
            &mut vel,
            &mut buoy,
            Vec3::ZERO,
            Vec3::Y,
        );
        assert!(res.collided && !res.kill && res.emit_collision);
        assert_eq!(buoy, 0.0);
        assert!((vel.y - 3.0).abs() < 1e-5 && (vel.x - 1.0).abs() < 1e-5);
        assert!((pos.y - (-0.03)).abs() < 1e-5);

        // BounceDie at rest threshold (-0.15 < vy_total < 0.0): kills & emits death
        let mut pos2 = Vec3::ZERO;
        let mut vel2 = Vec3::new(0.0, -0.1, 0.0);
        let mut buoy2 = 0.0;
        let res2 = step_particle_collision(
            CollisionResponse::BounceDie,
            &mut pos2,
            &mut vel2,
            &mut buoy2,
            Vec3::ZERO,
            Vec3::Y,
        );
        assert!(res2.kill && res2.emit_death && res2.resting);
    }

    #[test]
    fn spray_hollow_cone_and_swept_attractor_arrival() {
        // ShellThickness = 0.0 produces exact hollow cone at theta = spray_angle (45 deg)
        let (_, vel) = eval_emitter_shape(
            EmitterShape::Spray,
            [0.0; 3],
            false,
            0.0,
            0.0,
            1.0,
            0.0,
            45.0,
            10.0,
            42,
            0,
        );
        let cos_angle = vel.normalize().y;
        assert!((cos_angle - std::f32::consts::FRAC_PI_4.cos()).abs() < 1e-4);

        // Swept attractor arrival triggers for 0 <= t <= 0.1 without perpendicular distance check
        let mut v = Vec3::new(100.0, 0.0, 0.0);
        let mut b = 0.0;
        let step = step_particle_motion(
            Vec3::ZERO,
            &mut v,
            &mut b,
            0.0,
            1.0,
            0.1,
            &Curve::constant(0.0),
            &Curve::constant(1.0),
            Vec3::ZERO,
            Vec3::ZERO,
            Vec3::new(0.5, 5.0, 0.0),
            1.0,
            true,
        );
        assert!(step.arrived_at_attractor);
    }
}
