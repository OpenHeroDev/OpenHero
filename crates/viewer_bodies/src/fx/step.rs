use bevy::prelude::*;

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
    (mut anim_vfx_mats, mut anim_uv_mats, mut anim_fb_mats): (
        Option<ResMut<Assets<viewer::animated_vfx::AnimatedVfxMaterial>>>,
        Option<ResMut<Assets<viewer::animated_uv::AnimatedUvMaterial>>>,
        Option<ResMut<Assets<viewer::animated_flipbook::AnimatedFlipbookMaterial>>>,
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
        if tm.stopping {
            tm.stop_age += dt;
            if tm.stop_age >= tm.fade_out_secs.max(0.01) {
                commands.entity(entity).try_despawn();
                continue;
            }
        } else if tm.duration.is_finite() {
            let t = elapsed / tm.duration.max(0.01);
            if t >= 1.0 {
                commands.entity(entity).try_despawn();
                continue;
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
        let fade_in_alpha = tm
            .fade_in
            .as_ref()
            .map(|c| {
                let period = c.cycle_duration.unwrap_or(tm.duration).max(0.01);
                c.sample_at(elapsed, period).clamp(0.0, 1.0)
            })
            .unwrap_or(1.0);
        let fade_out_alpha = if tm.stopping {
            tm.fade_out
                .as_ref()
                .map(|c| {
                    c.sample_at(tm.stop_age, tm.fade_out_secs.max(0.01))
                        .clamp(0.0, 1.0)
                })
                .unwrap_or_else(|| (1.0 - tm.stop_age / tm.fade_out_secs.max(0.01)).clamp(0.0, 1.0))
        } else if tm.duration.is_finite() {
            tm.fade_out
                .as_ref()
                .map(|c| c.sample_at(elapsed, tm.duration).clamp(0.0, 1.0))
                .unwrap_or(1.0)
        } else {
            1.0
        };
        let fade_alpha = fade_in_alpha * fade_out_alpha;
        let next_color = (!tm.is_opaque || fade_alpha < 0.999).then(|| {
            let mut c = tm
                .color
                .as_ref()
                .map(|curve| curve.sample_at(elapsed, tm.duration))
                .unwrap_or([1.0, 1.0, 1.0, 1.0]);
            c[0] *= tm.tint[0];
            c[1] *= tm.tint[1];
            c[2] *= tm.tint[2];
            c[3] *= tm.tint[3] * fade_alpha;
            if tm.additive {
                let fade = c[3].clamp(0.0, 1.0);
                (
                    Color::srgba(c[0] * fade, c[1] * fade, c[2] * fade, 1.0),
                    false,
                )
            } else {
                (
                    Color::srgba(c[0], c[1], c[2], c[3]),
                    tm.is_opaque && c[3] < 0.999,
                )
            }
        });
        let next_uv = (tm.u_scroll != 0.0
            || tm.v_scroll != 0.0
            || tm.u_tile != 1.0
            || tm.v_tile != 1.0)
            .then(|| {
                bevy::math::Affine2::from_scale_angle_translation(
                    Vec2::new(tm.u_tile, tm.v_tile),
                    0.0,
                    Vec2::new(tm.u_scroll * elapsed, tm.v_scroll * elapsed),
                )
            });
        let next_l1_uv = l1_scroll.map(|s| {
            Vec4::new(
                s.u_tile,
                s.v_tile,
                s.u_scroll * elapsed,
                s.v_scroll * elapsed,
            )
        });
        let needs_tm_mat_update = |mat: &StandardMaterial| -> bool {
            let color_dirty = next_color.is_some_and(|(col, switch_blend)| {
                mat.base_color != col || (switch_blend && mat.alpha_mode == AlphaMode::Opaque)
            });
            let uv_dirty = next_uv.is_some_and(|uv| mat.uv_transform != uv);
            color_dirty || uv_dirty
        };
        let update_tm_mat = |mat: &mut StandardMaterial| {
            if let Some((col, switch_blend)) = next_color {
                if switch_blend && mat.alpha_mode == AlphaMode::Opaque {
                    mat.alpha_mode = AlphaMode::Blend;
                    viewer::materials::sync_double_sided_cull_mode(mat);
                }
                mat.base_color = col;
            }
            if let Some(uv) = next_uv {
                mat.uv_transform = uv;
            }
        };
        if let Some(ref handle) = tm.material
            && materials.get(handle).is_some_and(needs_tm_mat_update)
            && let Some(mut mat) = materials.get_mut(handle)
        {
            update_tm_mat(&mut mat);
        }
        if let Some(ref handle) = tm.anim_vfx_material
            && let Some(vfx_assets) = anim_vfx_mats.as_deref_mut()
            && vfx_assets
                .get(handle)
                .is_some_and(|mat| needs_tm_mat_update(&mat.base))
            && let Some(mut mat) = vfx_assets.get_mut(handle)
        {
            update_tm_mat(&mut mat.base);
        }
        if let Some(ref handle) = tm.anim_uv_material
            && let Some(uv_assets) = anim_uv_mats.as_deref_mut()
            && uv_assets
                .get(handle)
                .is_some_and(|mat| needs_tm_mat_update(&mat.base))
            && let Some(mut mat) = uv_assets.get_mut(handle)
        {
            update_tm_mat(&mut mat.base);
        }
        if let Some(ref handle) = tm.anim_flipbook_material
            && let Some(fb_assets) = anim_fb_mats.as_deref_mut()
            && fb_assets
                .get(handle)
                .is_some_and(|mat| needs_tm_mat_update(&mat.base))
            && let Some(mut mat) = fb_assets.get_mut(handle)
        {
            update_tm_mat(&mut mat.base);
        }
        if let Some(ref handle) = tm.decal_material
            && decal_materials.get(handle).is_some_and(|mat| {
                needs_tm_mat_update(&mat.base)
                    || next_l1_uv.is_some_and(|uv| mat.extension.layer1_uv_scale_offset != uv)
            })
            && let Some(mut mat) = decal_materials.get_mut(handle)
        {
            update_tm_mat(&mut mat.base);
            if let Some(uv) = next_l1_uv {
                mat.extension.layer1_uv_scale_offset = uv;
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
        if l.stopping {
            l.stop_age += dt;
            if l.stop_age >= l.fade_out_secs.max(0.01) {
                commands.entity(entity).try_despawn();
                continue;
            }
        } else if l.duration.is_finite() && elapsed >= l.duration.max(0.01) {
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
        if l.stopping {
            let fo_dur = l.fade_out_secs.max(0.01);
            let fo_val = l
                .fade_out
                .as_ref()
                .map(|fo| fo.sample_at(l.stop_age, fo_dur).clamp(0.0, 2.0))
                .unwrap_or_else(|| (1.0 - l.stop_age / fo_dur).clamp(0.0, 1.0));
            mult *= fo_val;
        } else if l.duration.is_finite()
            && let Some(fo) = &l.fade_out
        {
            let fo_dur = fo.cycle_duration.unwrap_or(0.2).max(0.05);
            let rem = l.duration - elapsed;
            if rem < fo_dur {
                mult *= fo.sample_at(fo_dur - rem, fo_dur).clamp(0.0, 2.0);
            }
        }
        let curve_intensity = l.intensity_curve.sample_at(elapsed, l.duration).max(0.0);
        let curve_lumens = crate::fx_eval::fx_light_lumens(curve_intensity);
        let base_lumens = if l.intensity_curve.keys.is_empty() {
            l.base_intensity
        } else {
            curve_lumens.max(0.0)
        };
        let mult = mult.clamp(0.0, 2.0);
        let rgba = l.color_curve.sample_at(elapsed, l.duration);
        let color = Color::srgb(rgba[0], rgba[1], rgba[2]);
        if let Some(mut p) = point {
            p.intensity = base_lumens * mult;
            p.color = color;
        }
        if let Some(mut s) = spot {
            s.intensity = base_lumens * mult;
            s.color = color;
        }
    }

    let clock = time.elapsed_secs_f64();
    for (entity, mut beam) in &mut beams {
        if let Some((light_ent, range_m)) = super::lightning::step_beam(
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
        ) && let Ok((_, _, Some(mut pl), _)) = lights.get_mut(light_ent)
        {
            pl.range = pl.range.max(range_m);
        }
    }

    model_batches.flush(&mut commands);
}
