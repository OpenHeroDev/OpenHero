use bevy::prelude::*;
use swtor_combat_data::fx::ResolvedFx;

use super::*;
use crate::bolt_lights::{EffectBolt, EffectLightBudget};

/// Maximum number of active FX lights (including lightsaber blade lights)
/// allowed to cast light at once, keeping the nearest lights to the camera.
pub const MAX_ACTIVE_FX_LIGHTS: usize = 10;

/// The same limit while the More Effect Lights option is on. The number is
/// OpenHero's own.
const MORE_ACTIVE_FX_LIGHTS: usize = 24;

/// How many effect lights can shine at once. `more` is the More Effect Lights
/// option.
fn fx_light_limit(more: bool) -> usize {
    if more {
        MORE_ACTIVE_FX_LIGHTS
    } else {
        MAX_ACTIVE_FX_LIGHTS
    }
}

impl FxInstance {
    /// The bolt that this effect draws while its own projectile flies. `None`
    /// for an effect that draws nothing, such as the unseen carrier of a laser,
    /// and for one whose file has a light of its own.
    pub(crate) fn flying_bolt(&self) -> Option<EffectBolt> {
        if !self.flying() || !self.spec.lights.is_empty() {
            return None;
        }
        Some(EffectBolt {
            flight: self.carrier_flight?.tx,
            carrier: self.carrier?,
            colour: bolt_colour(&self.spec)?,
        })
    }
}

/// The colour of a projectile effect: that of its first particles that have a
/// hue, or else of its first particles. The hue is read as the effect lights of
/// the same hue read it. `None` when the effect draws no particles.
fn bolt_colour(spec: &ResolvedFx) -> Option<Vec3> {
    let mut drawn = spec
        .emitters
        .iter()
        .filter(|e| e.tree.is_some() || e.texture.is_some());
    let first = drawn.clone().next()?;
    let hued = drawn.find_map(|e| {
        // An emitter can hold a ramp that it does not draw with.
        if e.emitter_use_hue
            && let Some(ramp) = &e.hue_ramp
        {
            return Some(swtor_combat_data::fx_hue::gradient_light_rgb(ramp));
        }
        let [_, _, [r, g, b, _], _] = e.particle_hues;
        e.use_particle_hueing.then_some([r, g, b])
    });
    Some(Vec3::from(hued.unwrap_or_else(|| {
        let [r, g, b, _] = first.color.sample(0.5);
        [r, g, b]
    })))
}

struct PendingLightUpdate {
    entity: Entity,
    dist_sq: f32,
    world_rot: Option<Quat>,
    next_lumens: f32,
    next_swtor_intensity: f32,
    next_rgb: [f32; 3],
    color: Color,
}

/// Reusable per-frame buffers for FX light selection and updates.
#[derive(Default)]
pub struct LightScratch {
    pending: Vec<PendingLightUpdate>,
    candidates: Vec<(Entity, u8, f32)>,
    allowed: std::collections::HashSet<Entity>,
}

/// Populates `out` with the entities allowed to cast light this frame,
/// prioritizing lower priority tier values (character/combat lights before
/// ambient FX) and then nearest distance to the camera.
fn fill_nearest_fx_lights(
    candidates: &mut Vec<(Entity, u8, f32)>,
    max_active: usize,
    out: &mut std::collections::HashSet<Entity>,
) {
    out.clear();
    if max_active == 0 {
        candidates.clear();
        return;
    }
    if candidates.len() > max_active {
        candidates.select_nth_unstable_by(max_active - 1, |a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.2.total_cmp(&b.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        candidates.truncate(max_active);
    }
    out.extend(candidates.iter().map(|(e, _, _)| *e));
}

#[cfg(test)]
fn select_nearest_fx_lights(
    candidates: &mut Vec<(Entity, u8, f32)>,
    max_active: usize,
) -> std::collections::HashSet<Entity> {
    let mut out = std::collections::HashSet::new();
    fill_nearest_fx_lights(candidates, max_active, &mut out);
    out
}

/// Advances timed meshes, point lights and lightning beams. It also tells
/// [`EffectLightBudget`] how many effect lights shine, so that the lights of
/// blaster bolts can take the places that are left.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn step_fx(
    mut commands: Commands,
    entities: &bevy::ecs::entity::Entities,
    time: Res<Time>,
    cameras: Query<(&GlobalTransform, Has<viewer::MainCamera>), With<Camera3d>>,
    places: Query<&GlobalTransform, Without<FxTimedMesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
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
        Option<&ViewVisibility>,
    )>,
    (skip_unseen, game, budget): (
        Option<Res<super::SkipUnseenFx>>,
        Option<Res<viewer::Game>>,
        Option<ResMut<EffectLightBudget>>,
    ),
    mut lights: Query<(
        Entity,
        &mut FxPointLight,
        Option<&mut PointLight>,
        Option<&mut SpotLight>,
        Option<&mut viewer::swtor_lights::SwtorLocalLightSource>,
        Option<&GlobalTransform>,
    )>,
    mut beams: Query<(
        Entity,
        &mut FxBeam,
        Option<&viewer_bodies::custom_saber::DrawnApart>,
    )>,
    mut node_transforms: Query<&mut Transform, Without<FxTimedMesh>>,
    mut ribbon: Local<super::lightning::Ribbon>,
    mut lightning_pool: Local<super::lightning::FxLightningBatchPool>,
    mut light_scratch: Local<LightScratch>,
) {
    let dt = time.delta_secs();
    let cam_pos = super::view_camera(cameras.iter()).map(|xf| xf.translation());

    for (entity, mut tm, mut tf, mut vis, l1_scroll, seen) in &mut timed_meshes {
        tm.age += dt;
        if tm.age < tm.delay {
            continue;
        }
        if *vis == Visibility::Hidden {
            *vis = Visibility::Inherited;
        }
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
        // What follows only changes the material.
        if skip_unseen.is_some() && seen.is_some_and(|seen| !seen.get()) {
            continue;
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
        let next_uv =
            (tm.u_scroll != 0.0 || tm.v_scroll != 0.0 || tm.u_tile != 1.0 || tm.v_tile != 1.0)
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
    }

    let light_scratch = &mut *light_scratch;
    light_scratch.pending.clear();
    light_scratch.candidates.clear();
    light_scratch.allowed.clear();

    for (entity, mut l, _, _, _, gtf) in &mut lights {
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
        let use_base = l.zero_intensity_curve && l.base_swtor_intensity > 1e-4;
        let curve_lumens = crate::fx_eval::fx_light_lumens(curve_intensity);
        let base_lumens = if use_base {
            l.base_intensity
        } else {
            curve_lumens.max(0.0)
        };
        let base_swtor = if use_base {
            l.base_swtor_intensity
        } else {
            curve_intensity
        };
        let mult = mult.clamp(0.0, 2.0);
        let next_lumens = base_lumens * mult;
        let next_swtor_intensity = base_swtor * mult;
        let rgba = l.color_curve.sample_at(elapsed, l.duration);
        let next_rgb = [rgba[0].max(0.0), rgba[1].max(0.0), rgba[2].max(0.0)];
        let color = Color::srgb(rgba[0], rgba[1], rgba[2]);
        let (dist_sq, world_rot) = match (cam_pos, gtf) {
            (Some(eye), Some(xf)) => (
                xf.translation().distance_squared(eye),
                Some(xf.to_scale_rotation_translation().1),
            ),
            (None, Some(xf)) => (0.0, Some(xf.to_scale_rotation_translation().1)),
            _ => (0.0, None),
        };
        if next_swtor_intensity > 1e-4 {
            light_scratch.candidates.push((entity, l.priority, dist_sq));
        }
        light_scratch.pending.push(PendingLightUpdate {
            entity,
            dist_sq,
            world_rot,
            next_lumens,
            next_swtor_intensity,
            next_rgb,
            color,
        });
    }

    let more = match &game {
        Some(game) => game.menu.gameplay.graphics.more_effect_lights,
        None => budget.as_ref().is_some_and(|b| b.more_without_game),
    };
    let limit = fx_light_limit(more);
    let cap_active = light_scratch.candidates.len() > limit && cam_pos.is_some();
    if cap_active {
        fill_nearest_fx_lights(
            &mut light_scratch.candidates,
            limit,
            &mut light_scratch.allowed,
        );
    }
    if let Some(mut budget) = budget {
        budget.limit = limit;
        // The selection above leaves only the lights that shine in the list.
        budget.lit = light_scratch.candidates.len();
    }

    for upd in light_scratch.pending.drain(..) {
        let Ok((_, _, point, spot, swtor, _)) = lights.get_mut(upd.entity) else {
            continue;
        };
        let is_allowed = !cap_active
            || light_scratch.allowed.contains(&upd.entity)
            || upd.next_swtor_intensity <= 1e-4;
        let _ = upd.dist_sq;
        let next_lumens = if is_allowed { upd.next_lumens } else { 0.0 };
        let next_swtor_intensity = if is_allowed {
            upd.next_swtor_intensity
        } else {
            0.0
        };
        let next_fade = if next_swtor_intensity <= 1e-4 {
            0.0
        } else {
            1.0
        };

        if let Some(mut p) = point
            && ((p.intensity - next_lumens).abs() > 1e-3 || p.color != upd.color)
        {
            p.intensity = next_lumens;
            p.color = upd.color;
        }
        if let Some(mut s) = spot
            && ((s.intensity - next_lumens).abs() > 1e-3 || s.color != upd.color)
        {
            s.intensity = next_lumens;
            s.color = upd.color;
        }
        if let Some(mut sl) = swtor {
            // `SpotLight` child carries a 180-degree Y rotation so Bevy's `-Z`
            // shines along the parent FX node's `+Z`; undo that to get `+Z`.
            let spot_basis = (sl.light_type == viewer::swtor_lights::SWTOR_LIGHT_TYPE_SPOT)
                .then_some(upd.world_rot)
                .flatten()
                .map(|r| {
                    viewer::swtor_lights::SwtorLocalLightSource::projection_basis(
                        r * Quat::from_rotation_y(std::f32::consts::PI),
                    )
                });
            let basis_changed = spot_basis.is_some_and(|(d, r, u)| {
                sl.dir.distance_squared(d) > 1e-6
                    || sl.proj_right.distance_squared(r) > 1e-6
                    || sl.proj_up.distance_squared(u) > 1e-6
            });
            if (sl.intensity - next_swtor_intensity).abs() > 1e-3
                || (sl.fade - next_fade).abs() > 1e-3
                || sl.color != upd.next_rgb
                || basis_changed
            {
                sl.intensity = next_swtor_intensity;
                sl.fade = next_fade;
                sl.color = upd.next_rgb;
                if let Some((d, r, u)) = spot_basis {
                    sl.dir = d;
                    sl.proj_right = r;
                    sl.proj_up = u;
                }
            }
        }
    }

    let clock = time.elapsed_secs_f64();
    lightning_pool.begin_frame(&mut commands, entities);
    for (entity, mut beam, apart) in &mut beams {
        // One that is drawn for another camera than the player's looks at that,
        // and shares its mesh with none.
        let slot = match apart {
            Some(_) => beam.batch_key.slot_of_its_own(entity),
            None => beam.batch_key.slot_for(entity),
        };
        let cam_pos = apart
            .and_then(|a| cameras.get(a.camera).ok())
            .map(|(at, _)| at.translation())
            .or(cam_pos);
        if let Some((light_ent, range_m)) = super::lightning::step_beam(
            &mut commands,
            entity,
            &mut beam,
            slot,
            dt,
            clock,
            cam_pos,
            &places,
            &mut node_transforms,
            &mut meshes,
            entities,
            &mut lightning_pool,
            &mut ribbon,
        ) && let Ok((_, _, point, _, swtor, _)) = lights.get_mut(light_ent)
        {
            if let Some(mut pl) = point
                && range_m > pl.range
            {
                pl.range = range_m;
            }
            if let Some(mut sl) = swtor
                && range_m > sl.range
            {
                sl.range = range_m;
                sl.half_extents = Vec3::splat(range_m);
            }
        }
        if let Some(apart) = apart
            && let Some(drawn) = lightning_pool.drawn_by(&slot)
        {
            commands.entity(drawn).try_insert(apart.layers.clone());
        }
    }
    lightning_pool.flush(&mut commands, &mut meshes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::fxspec::Curve;

    #[test]
    fn select_nearest_fx_lights_keeps_closest_entities() {
        let mut world = World::new();
        let mut candidates = Vec::new();
        let mut entities = Vec::new();
        for d in [15.0f32, 2.0, 9.0, 1.0, 25.0, 4.0] {
            let e = world.spawn_empty().id();
            entities.push((e, d));
            candidates.push((e, 1u8, d * d));
        }
        let kept = select_nearest_fx_lights(&mut candidates, 3);
        assert_eq!(kept.len(), 3);
        assert!(kept.contains(&entities[3].0)); // d=1.0
        assert!(kept.contains(&entities[1].0)); // d=2.0
        assert!(kept.contains(&entities[5].0)); // d=4.0
        assert!(!kept.contains(&entities[0].0)); // d=15.0
        assert!(!kept.contains(&entities[4].0)); // d=25.0
    }

    /// Runs [`step_fx`] once on effect lights 1 m apart, and counts those that
    /// shine. The world keeps its lights for the next run.
    fn lit_after_step(world: &mut World, more: bool) -> usize {
        use bevy::ecs::system::RunSystemOnce;
        world.resource_mut::<EffectLightBudget>().more_without_game = more;
        world.run_system_once(step_fx).expect("step_fx runs");
        let mut lights = world.query::<&viewer::swtor_lights::SwtorLocalLightSource>();
        lights.iter(world).filter(|l| l.fade > 0.0).count()
    }

    fn world_with_lights(count: usize) -> World {
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<EffectLightBudget>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<ProjectorDecalMaterial>>();
        world.spawn((Camera3d::default(), GlobalTransform::IDENTITY));
        for i in 0..count {
            world.spawn((
                FxPointLight {
                    age: 0.0,
                    delay: 0.0,
                    duration: f32::INFINITY,
                    base_intensity: 1.0,
                    base_swtor_intensity: 1.0,
                    zero_intensity_curve: false,
                    priority: 1,
                    intensity_curve: Curve::constant(1.0),
                    color_curve: Curve::constant([1.0; 4]),
                    fade_in: None,
                    fade_out: None,
                    fade_out_secs: 0.2,
                    how_to_stop: String::new(),
                    stopping: false,
                    stop_age: 0.0,
                },
                crate::bolt_lights::source(Vec3::ONE, 1.0),
                GlobalTransform::from_xyz(i as f32, 0.0, 0.0),
            ));
        }
        world
    }

    #[test]
    fn the_light_limit_follows_the_option_live() {
        let mut world = world_with_lights(30);
        for (more, limit) in [(false, 10), (true, 24), (false, 10)] {
            assert_eq!(lit_after_step(&mut world, more), limit);
            let budget = world.resource::<EffectLightBudget>();
            assert_eq!((budget.limit, budget.lit, budget.free()), (limit, limit, 0));
        }
        assert_eq!(MAX_ACTIVE_FX_LIGHTS, 10, "the default limit stays");
    }

    #[test]
    fn the_places_that_effect_lights_leave_are_free() {
        let mut world = world_with_lights(7);
        assert_eq!(lit_after_step(&mut world, false), 7);
        assert_eq!(world.resource::<EffectLightBudget>().free(), 3);
        assert_eq!(lit_after_step(&mut world, true), 7);
        assert_eq!(world.resource::<EffectLightBudget>().free(), 17);
    }

    #[test]
    fn a_projectile_effect_tells_the_colour_it_draws() {
        use swtor_combat_data::fx::{STAND_IN_COLOR, resolve_projectile_fallback};
        let resolve = |kind| resolve_projectile_fallback(kind, "fx_muzzle", "vfx_aim01", 4.0, 0.0);
        // A laser's carrier is not drawn.
        assert_eq!(bolt_colour(&resolve("blaster_bolt")), None);
        let mut fx = resolve("ice_shard");
        let [r, g, b, _] = STAND_IN_COLOR;
        assert_eq!(bolt_colour(&fx), Some(Vec3::new(r, g, b)));
        // The gun's hue wins, as it does in what is drawn.
        fx.emitters[0].emitter_use_hue = true;
        fx.apply_hue(&Curve::constant([0.1, 0.9, 0.2, 1.0]));
        assert_eq!(bolt_colour(&fx), Some(Vec3::new(0.1, 0.9, 0.2)));
        // A ramp that the effect does not draw with gives no colour.
        fx.emitters[0].emitter_use_hue = false;
        assert_eq!(bolt_colour(&fx), Some(Vec3::new(r, g, b)));
    }

    #[test]
    fn select_nearest_fx_lights_prioritizes_character_lights_over_ambient() {
        let mut world = World::new();
        let saber = world.spawn_empty().id();
        let ambient_near = world.spawn_empty().id();
        let ambient_mid = world.spawn_empty().id();
        let mut candidates = vec![
            (ambient_near, 1u8, 1.0),
            (ambient_mid, 1u8, 4.0),
            (saber, 0u8, 25.0),
        ];
        let kept = select_nearest_fx_lights(&mut candidates, 2);
        assert_eq!(kept.len(), 2);
        assert!(kept.contains(&saber));
        assert!(kept.contains(&ambient_near));
        assert!(!kept.contains(&ambient_mid));
    }
}
