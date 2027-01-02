//! Combat and world visual effects for the OpenHero program.
//!
//! [`FxPlugin`] registers the FX materials, resources, and update/post-update
//! systems that execute `.fxspec` node graphs, particle emitters, lightning
//! beams, ground/character projectors, blaster bolt batches, and distortion
//! overlays.

pub mod accum_trails;
pub mod blaster;
pub mod blaster_marks;
pub mod body_marks;
pub mod bolt_hits;
pub mod bolt_lights;
pub mod distortion;
pub mod fx;
pub mod fx_batches;
pub mod fx_budget;
pub mod fx_eval;
pub mod projectile_oracle;
pub mod saber_hits;
pub mod saber_marks;
pub mod saber_smear;
pub mod skin_hit;
mod skin_points;
pub mod surface_marks;

use bevy::prelude::*;
use viewer::*;

/// Adds the resources, materials, and systems that run visual effects.
pub struct FxPlugin;

impl Plugin for FxPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "soft_particle.wgsl");
        bevy::asset::embedded_asset!(app, "projector_decal.wgsl");
        bevy::asset::embedded_asset!(app, "blaster_bolt.wgsl");
        bevy::asset::embedded_asset!(app, "saber_blade.wgsl");
        bevy::asset::embedded_asset!(app, "post_accum_blend.wgsl");
        bevy::asset::embedded_asset!(app, "distortion.wgsl");
        app.add_plugins(MaterialPlugin::<fx::SoftParticleMaterial>::default())
            .add_plugins(MaterialPlugin::<fx::ProjectorDecalMaterial>::default())
            .add_plugins(MaterialPlugin::<fx::SaberBladeMaterial>::default())
            .add_plugins(MaterialPlugin::<saber_smear::SmearMaterial>::default())
            .init_resource::<fx::RoundBlades>()
            .init_resource::<fx::ReadyBlades>()
            .add_plugins(MaterialPlugin::<blaster::BlasterBoltMaterial>::default())
            .add_plugins(MaterialPlugin::<accum_trails::PostAccumBlendMaterial>::default())
            .add_plugins(MaterialPlugin::<distortion::DistortionMaterial>::default())
            .insert_resource(fx::SkipUnseenFx)
            .init_resource::<blaster::BlasterBatchSystem>()
            .init_resource::<fx_batches::FxAccumTrailState>()
            .init_resource::<fx_budget::FxRelevanceBudget>()
            .init_resource::<projectile_oracle::ProjectileOracle>()
            .init_resource::<saber_marks::SaberMarks>()
            .init_resource::<surface_marks::SurfaceMarks>()
            .init_resource::<saber_smear::SaberSmears>()
            .init_resource::<body_marks::BodyMarks>()
            .init_resource::<bolt_hits::BoltHits>()
            .init_resource::<bolt_lights::EffectLightBudget>()
            .init_resource::<bolt_lights::BoltLights>()
            .init_resource::<skin_hit::CrosshairSight>()
            .init_resource::<blaster_marks::BlasterMarks>()
            .init_resource::<saber_hits::SaberHits>()
            .init_resource::<viewer_bodies::held_hits::HeldHits>()
            .init_resource::<fx::FxCues>()
            .init_resource::<fx::FxStops>()
            .init_resource::<fx::FxLookStops>()
            .init_resource::<fx::FxAppearances>()
            .init_resource::<fx::FxScripts>()
            .init_resource::<fx::FxCameraShake>()
            .init_resource::<fx::FxAreaWind>()
            .init_resource::<fx::FxSoundQueue>()
            .init_resource::<fx::FxTextureCache>()
            .init_resource::<viewer_bodies::fx::EffectsOnTheirWay>()
            .init_resource::<fx::FxBillboardBatchPool>()
            .init_resource::<fx::ActionFxQueue>()
            .add_systems(
                Update,
                (
                    (
                        release_held_hits,
                        bolt_hits::jolt_bodies,
                        fx::cue_cover_effects,
                        fx::spawn_fx,
                        fx::watch_activations,
                    )
                        .chain()
                        .after(viewer_bodies::attach_drivers)
                        .before(viewer_bodies::animate_skinned_bodies),
                    (blaster::watch_round_bolts, skin_hit::find_sight, fly_bolts)
                        .chain()
                        .after(viewer_bodies::animate_skinned_bodies),
                    fx::end_appearances.after(viewer_bodies::animate_skinned_bodies),
                    fx::step_scripts.after(fly_bolts).after(fx::end_appearances),
                )
                    .in_set(Stage::Animation),
            )
            .add_systems(
                PostUpdate,
                fx::apply_camera_shake.before(bevy::transform::TransformSystems::Propagate),
            )
            .add_systems(
                PostUpdate,
                (
                    saber_marks::burn_marks,
                    body_marks::mark_bodies,
                    blaster_marks::mark_bolts,
                    surface_marks::mark_surfaces,
                    saber_smear::smear_blades,
                )
                    .after(bevy::transform::TransformSystems::Propagate)
                    .before(bevy::asset::AssetEventSystems),
            )
            .add_systems(
                PostUpdate,
                body_marks::hit_swept.after(body_marks::mark_bodies),
            )
            .add_systems(
                PostUpdate,
                saber_hits::sound_hits
                    .after(body_marks::mark_bodies)
                    .after(fx::step_fx_instances),
            )
            .add_systems(
                PostUpdate,
                (
                    fx::mirror_body_ids.before(fx::step_fx_instances),
                    fx::follow_room_ramp.before(fx::step_fx_instances),
                    fx::sort_sky_projectors.before(fx::step_fx_instances),
                    fx::materialize_pending_fx_spawns.before(fx::step_fx_instances),
                    fx::ready_blades.before(fx::step_fx_instances),
                    skin_hit::find_sight.before(fx::step_fx_instances),
                    fx::place_on_skin.before(fx::step_fx_instances),
                    fx::meet_blades,
                    (
                        fx::step_fx_instances,
                        fx::keep_apart,
                        fx::step_fx,
                        fx::step_particle_systems,
                        fx::keep_apart,
                        fx::round_blades,
                        fx::sync_stealth_and_interact_vfx,
                        fx::step_action_fx,
                        accum_trails::sync_post_accum_blend,
                    )
                        .chain(),
                    fx::follow_projector_boxes.after(fx::step_fx),
                    bolt_lights::light_bolts.after(fx::step_fx),
                    (fx::step_decal_shells, fx::step_projector_fresnel)
                        .chain()
                        .after(fx::step_fx),
                )
                    .after(bevy::transform::TransformSystems::Propagate)
                    .after(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
            );
    }
}

/// Lets go of the held hits whose projectile landed this frame: their hit
/// scripts start, their bodies react and their damage numbers show. Runs
/// before [`fx::spawn_fx`] and the bodies, so all three start in the frame
/// the projectile lands.
pub fn release_held_hits(
    time: Res<Time>,
    mut hits: ResMut<viewer_bodies::held_hits::HeldHits>,
    mut oracle: ResMut<projectile_oracle::ProjectileOracle>,
    blaster_sys: Res<blaster::BlasterBatchSystem>,
    (mut scripts, appearances): (ResMut<fx::FxScripts>, Res<fx::FxAppearances>),
    mut cues: ResMut<fx::FxCues>,
    mut asks: ResMut<viewer_bodies::driven::Asks>,
    mut sounds: ResMut<viewer_bodies::driven::CombatSoundQueue>,
    (mut bolts, game): (ResMut<bolt_hits::BoltHits>, Option<Res<Game>>),
) {
    let now = time.elapsed_secs();
    // `fx::spawn_fx` takes the cues out in every frame, so each use is seen once.
    for cue in cues.0.iter().filter(|cue| !cue.on_hit) {
        hits.new_use(now, cue.caster, cue.ability);
    }
    let landed = oracle.drain_impacts();
    let seen = oracle.drain_seen_impacts();
    if let Some(game) = game.filter(|g| bolt_hits::needs_contact(g)) {
        bolts.land(&landed, &game);
        bolts.land(&seen, &game);
    }
    if landed.iter().any(|ev| ev.shot.seen.is_some()) {
        scripts.note_shots(now, &landed);
    }
    if hits.is_empty() && !hits.has_arrivals() && landed.is_empty() {
        return;
    }
    let arrivals: Vec<_> = landed.iter().map(|ev| ev.arrival(now)).collect();
    let out = hits.release_arrivals(now, &arrivals, |h| {
        let flies = |p: &projectile_oracle::TrackedProjectile| {
            p.brings(h.by, h.ability, &h.targets, h.blow)
        };
        oracle.in_flight().any(flies)
            || h.targets
                .iter()
                .any(|t| blaster_sys.has_active_for(h.by, *t, h.ability))
            || scripts.may_launch(now, &appearances, h)
    });
    for h in out {
        scripts.note_blow(now, &h);
        cues.0.extend(h.cues);
        sounds.0.extend(h.sounds);
        asks.0.extend(
            h.asks
                .into_iter()
                .map(|(who, ask, wait)| (who, ask, viewer_bodies::held_hits::reaction_now(wait))),
        );
    }
}

/// Spawns the bolts the guns fired this frame and moves the ones in flight,
/// removing each when it reaches its target.
#[allow(clippy::too_many_arguments)]
pub fn fly_bolts(
    mut commands: Commands,
    time: Res<Time>,
    mut bolts: ResMut<viewer_bodies::driven::Bolts>,
    mut blaster_sys: ResMut<blaster::BlasterBatchSystem>,
    mut oracle: ResMut<projectile_oracle::ProjectileOracle>,
    install: Option<Res<SharedInstall>>,
    places: Query<&GlobalTransform>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<blaster::BlasterBoltMaterial>>,
    (game, sight): (Option<Res<Game>>, Option<Res<skin_hit::CrosshairSight>>),
) {
    blaster_sys.sight = sight.and_then(|s| s.0);
    let hue_table = install.as_deref().map(|i| fx::hue_table(&i.0));
    for req in bolts.0.drain(..) {
        let config_id = if req.crystal_color.is_some() || req.projectile_name.is_some() {
            blaster_sys.config_for_crystal(
                req.crystal_color.as_deref(),
                req.projectile_name.as_deref(),
                req.speed_m,
                hue_table,
            )
        } else {
            req.config_id
        };
        let oracle_meta = req.caster.map(|c| {
            (
                c,
                req.target,
                req.ability.unwrap_or(play::AbilityId(0)),
                1.5f32,
            )
        });
        let spawn_from = req
            .muzzle
            .and_then(|m| places.get(m).ok())
            .map(|xf| xf.translation())
            .unwrap_or(req.fallback_from);
        blaster_sys.fire_bolt(
            config_id,
            req.muzzle,
            spawn_from,
            req.to,
            req.wait_secs,
            Some(req.speed_m.unwrap_or(viewer_bodies::driven::BOLT_SPEED)),
            oracle_meta,
            Some(&mut oracle),
        );
        blaster_sys.mark_hue(req.crystal_color, &mut oracle);
        if let Some(shot) = req.free {
            blaster_sys.mark_free(shot, &mut oracle);
        }
        if req.unseen {
            blaster_sys.hide();
        }
        // An unseen bolt goes where the laser or the blast of its script goes,
        // which is the target. A plain bolt at the player's own body is no attack,
        // and one without a target and without a place has nothing to follow.
        let at_somebody = req.target.is_some_and(|t| Some(t) != req.caster);
        if let (Some(game), Some(caster), Some(ability)) = (&game, req.caster, req.ability)
            && (at_somebody || req.free.is_some())
            && !req.unseen
            && bolt_hits::follows_crosshair(game, caster, req.target, ability)
        {
            blaster_sys.follow_crosshair(&places, &mut oracle);
        }
    }
    blaster_sys.step(
        time.delta_secs(),
        &places,
        Some(&mut oracle),
        &mut commands,
        &mut meshes,
        &mut materials,
    );
}

#[cfg(test)]
mod held_hits_oracle_tests {
    use super::*;
    use crate::projectile_oracle::{ProjectileOracle, ProjectileTriggerKind};
    use play::{AbilityId, EntityId};
    use sim::Event;
    use viewer_bodies::held_hits::{HeldHits, number_blows, split_events};

    const A: EntityId = EntityId(1);
    const B: EntityId = EntityId(2);
    const BOLT: AbilityId = AbilityId(10);

    #[test]
    fn flight_impact_matches_oracle_transaction() {
        let mut w = sim::World::default();
        let mut bolt = sim::AbilityDef::instant(BOLT, 100, 3_000);
        bolt.travel = Some(sim::Travel {
            ms: 300,
            cm_per_s: 0,
        });
        w.abilities = vec![bolt];
        w.units.push(sim::Unit::new(A, 100_000, [0, 0, 0], false));
        w.units
            .push(sim::Unit::new(B, 100_000, [1_000, 0, 0], true));
        let mut oracle = ProjectileOracle::default();
        let mut hits = HeldHits::default();
        oracle.register(
            A,
            Some(B),
            BOLT,
            "bolt",
            Vec3::ZERO,
            Vec3::new(10.0, 0.0, 0.0),
            20.0,
            0.0,
            5.0,
        );
        let dt = sim::TICK as f32 / 1000.0;
        let mut landed_sim = None;
        let mut shown = None;
        for tick in 0..40 {
            let intents = if tick == 0 {
                vec![(
                    A,
                    play::Intent::Use {
                        ability: BOLT,
                        aim: play::Aim::Target(B),
                    },
                )]
            } else {
                Vec::new()
            };
            w.step(&intents);
            let blows = number_blows(&w.events, |a| a == BOLT);
            let (_, held) = split_events(&w.events, &blows, |a| a == BOLT);
            for h in held {
                landed_sim.get_or_insert(tick);
                hits.hold(w.now, h);
            }
            oracle.step(dt, |_| None, |_, _| None);
            let _ = oracle.drain_events();
            let landed = oracle.drain_impacts();
            let now = tick as f32 * dt;
            let arrivals: Vec<_> = landed.iter().map(|ev| ev.arrival(now)).collect();
            let out = hits.release_arrivals(now, &arrivals, |h| {
                oracle
                    .in_flight()
                    .any(|p| p.brings(h.by, h.ability, &h.targets, h.blow))
            });
            if !out.is_empty() {
                assert!(
                    out[0]
                        .events
                        .iter()
                        .any(|e| matches!(e, Event::Hit { on, .. } if *on == B))
                );
                assert!(
                    landed
                        .iter()
                        .any(|l| l.kind == ProjectileTriggerKind::Collide),
                    "the hit shows on the bolt's collision"
                );
                shown = Some(tick);
                break;
            }
        }
        let (landed_sim, shown) = (
            landed_sim.expect("the sim landed the bolt"),
            shown.expect("the hit showed"),
        );
        assert!(
            landed_sim < shown,
            "the sim lands first ({landed_sim}), the hit shows later ({shown})"
        );
        // The bolt arrives a metre before its target.
        assert!((18..=20).contains(&shown), "shown at step {shown}");
    }

    #[test]
    fn fx_materials_disable_prepass_and_shadows() {
        use bevy::pbr::Material;

        fn assert_disabled<M: Material>(name: &str) {
            assert!(!M::enable_prepass(), "{name} enable_prepass()");
            assert!(!M::enable_shadows(), "{name} enable_shadows()");
        }

        assert_disabled::<fx::SoftParticleMaterial>("SoftParticleMaterial");
        assert_disabled::<fx::SaberBladeMaterial>("SaberBladeMaterial");
        assert_disabled::<fx::ProjectorDecalMaterial>("ProjectorDecalMaterial");
        assert_disabled::<blaster::BlasterBoltMaterial>("BlasterBoltMaterial");
        assert_disabled::<accum_trails::PostAccumBlendMaterial>("PostAccumBlendMaterial");
        assert_disabled::<distortion::DistortionMaterial>("DistortionMaterial");
    }
}
