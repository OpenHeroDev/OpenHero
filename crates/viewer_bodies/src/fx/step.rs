use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;

use super::*;

/// Advances timed meshes, point lights and lightning beams.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn step_fx(
    mut commands: Commands,
    time: Res<Time>,
    cameras: Query<(&GlobalTransform, Has<viewer::MainCamera>), With<Camera3d>>,
    places: Query<&GlobalTransform, Without<FxTimedMesh>>,
    (mut model_batches, mut meshes): (
        ResMut<crate::fx_batches::FxModelBatches>,
        ResMut<Assets<Mesh>>,
    ),
    (mut materials, mut decal_materials): (
        ResMut<Assets<StandardMaterial>>,
        ResMut<Assets<ProjectorDecalMaterial>>,
    ),
    mut timed_meshes: Query<(
        Entity,
        &mut FxTimedMesh,
        &mut Transform,
        &mut Visibility,
        Option<&FxProjectorLayer1Scroll>,
    )>,
    mut lights: Query<(
        Entity,
        &mut FxPointLight,
        Option<&mut PointLight>,
        Option<&mut SpotLight>,
    )>,
    mut beams: Query<(Entity, &mut FxBeam)>,
    mut node_transforms: Query<&mut Transform, Without<FxTimedMesh>>,
    mut ribbon: Local<super::lightning::Ribbon>,
) {
    let dt = time.delta_secs();
    let cam_pos = super::view_camera(cameras.iter()).map(|xf| xf.translation());
    model_batches.begin_frame();

    for (entity, mut tm, mut tf, mut vis, l1_scroll) in &mut timed_meshes {
        tm.age += dt;
        if tm.age < tm.delay {
            continue;
        }
        *vis = Visibility::Visible;
        let elapsed = tm.age - tm.delay;
        let t = elapsed / tm.duration.max(0.01);
        if t >= 1.0 {
            commands.entity(entity).try_despawn();
            continue;
        }
        if tm.velocity.length_squared() > 1e-6 || tm.buoyancy.abs() > 1e-4 {
            let drag_curve = Curve::constant(tm.drag);
            let buoy_val = 1.0 - (tm.buoyancy / -5.0);
            let buoy_curve = Curve::constant(buoy_val);
            let mut vel_tmp = tm.velocity;
            let mut buoy_vel = 0.0f32;
            let res = crate::fx_eval::step_particle_motion(
                tf.translation,
                &mut vel_tmp,
                &mut buoy_vel,
                elapsed,
                tm.duration,
                dt,
                &drag_curve,
                &buoy_curve,
                Vec3::ZERO,
                Vec3::ZERO,
                Vec3::ZERO,
                0.0,
                false,
            );
            vel_tmp.y += buoy_vel;
            tm.velocity = vel_tmp;
            tf.translation += res.delta_pos;
        }
        if tm.delta_rot_3d.length_squared() > 1e-6 {
            let dr = tm.delta_rot_3d * dt;
            let dq = Quat::from_euler(EulerRot::YXZ, dr.y, dr.x, dr.z);
            if tm.delta_rot_local {
                tf.rotation *= dq;
            } else {
                tf.rotation = dq * tf.rotation;
            }
        }
        if let Some(anim_p) = &tm.animated_position {
            let pv = anim_p.sample_at(elapsed, tm.duration);
            tf.translation = tm.base_pos + tm.base_rot * Vec3::from_array(pv);
        }
        if let Some(anim_s) = &tm.animated_scale {
            let sv = anim_s.sample_at(elapsed, tm.duration);
            tf.scale = tm.base_scale * Vec3::new(sv[0], sv[1], sv[2]);
        }
        if let Some(anim_fr) = &tm.animated_full_rotation_deg {
            let deg = anim_fr.sample_at(elapsed, tm.duration);
            tf.rotation = tm.base_rot * rot_deg_yxz(deg);
        } else if let Some(anim_r) = &tm.animated_rotation {
            let angle = anim_r.sample_at(elapsed, tm.duration);
            tf.rotation = tm.base_rot * Quat::from_rotation_z(angle);
        }
        let update_tm_mat = |mat: &mut StandardMaterial| {
            if !tm.is_opaque {
                let mut c = tm
                    .color
                    .as_ref()
                    .map(|curve| curve.sample_at(elapsed, tm.duration))
                    .unwrap_or([1.0, 1.0, 1.0, 1.0]);
                c[0] *= tm.tint[0];
                c[1] *= tm.tint[1];
                c[2] *= tm.tint[2];
                c[3] *= tm.tint[3];
                if let Some(fade_in_curve) = &tm.fade_in {
                    c[3] *= fade_in_curve
                        .sample_at(elapsed, tm.duration)
                        .clamp(0.0, 1.0);
                }
                if let Some(fade_curve) = &tm.fade_out {
                    c[3] *= fade_curve.sample_at(elapsed, tm.duration).clamp(0.0, 1.0);
                }
                if tm.additive {
                    let fade = c[3].clamp(0.0, 1.0);
                    mat.base_color = Color::srgba(c[0] * fade, c[1] * fade, c[2] * fade, 1.0);
                } else {
                    mat.base_color = Color::srgba(c[0], c[1], c[2], c[3]);
                }
            }
            if tm.u_scroll != 0.0 || tm.v_scroll != 0.0 || tm.u_tile != 1.0 || tm.v_tile != 1.0 {
                mat.uv_transform = bevy::math::Affine2::from_scale_angle_translation(
                    Vec2::new(tm.u_tile, tm.v_tile),
                    0.0,
                    Vec2::new(tm.u_scroll * elapsed, tm.v_scroll * elapsed),
                );
            }
        };
        if let Some(ref handle) = tm.material
            && let Some(mut mat) = materials.get_mut(handle)
        {
            update_tm_mat(&mut mat);
        }
        if let Some(ref handle) = tm.decal_material
            && let Some(mut mat) = decal_materials.get_mut(handle)
        {
            update_tm_mat(&mut mat.base);
            if let Some(l1_scroll) = l1_scroll {
                mat.extension.layer1_uv_scale_offset = Vec4::new(
                    l1_scroll.u_tile,
                    l1_scroll.v_tile,
                    l1_scroll.u_scroll * elapsed,
                    l1_scroll.v_scroll * elapsed,
                );
            }
        }
        if let (Some(bmesh), Some(bmat)) = (&tm.batched_mesh, &tm.material) {
            model_batches.submit(crate::fx_batches::ModelBatchEntry {
                mesh: bmesh.clone(),
                material: bmat.clone(),
                transform: *tf,
            });
        }
    }

    for (entity, mut l, point, spot) in &mut lights {
        l.age += dt;
        if l.age < l.delay {
            continue;
        }
        let elapsed = l.age - l.delay;
        if l.duration.is_finite() && elapsed >= l.duration.max(0.01) {
            commands.entity(entity).try_despawn();
            continue;
        }
        let mut mult = 1.0f32;
        if let Some(fi) = &l.fade_in {
            let fi_dur = fi.cycle_duration.unwrap_or(0.2).max(0.05);
            let fi_val = if elapsed < fi_dur {
                fi.sample_at(elapsed, fi_dur)
            } else {
                fi.sample(1.0)
            };
            mult *= fi_val.clamp(0.0, 2.0);
        }
        if l.duration.is_finite()
            && let Some(fo) = &l.fade_out
        {
            let fo_dur = fo.cycle_duration.unwrap_or(0.2).max(0.05);
            let rem = l.duration - elapsed;
            if rem < fo_dur {
                mult *= fo.sample_at(fo_dur - rem, fo_dur).clamp(0.0, 2.0);
            }
        }
        if l.fade_in.is_none() && l.fade_out.is_none() {
            mult = if l.duration.is_finite() {
                1.0 - (elapsed / l.duration.max(0.01))
            } else {
                1.0
            };
        }
        let mult = mult.clamp(0.0, 2.0);
        if let Some(mut p) = point {
            p.intensity = l.base_intensity * mult;
        }
        if let Some(mut s) = spot {
            s.intensity = l.base_intensity * mult;
        }
    }

    let clock = time.elapsed_secs_f64();
    for (entity, mut beam) in &mut beams {
        super::lightning::step_beam(
            &mut commands,
            entity,
            &mut beam,
            dt,
            clock,
            cam_pos,
            &places,
            &mut node_transforms,
            &mut meshes,
            &mut ribbon,
        );
    }

    model_batches.flush(&mut commands);
}
