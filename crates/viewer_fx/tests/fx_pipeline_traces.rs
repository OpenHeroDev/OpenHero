//! Compiled-pipeline acceptance trace suite for `viewer_fx::fx` and `driven`.
//!
//! Exercises 5 representative live-archive abilities/effects end to end through
//! `tor_vfs::Install` -> `PrototypeCatalog` / `AppearanceScript` -> `swtor_combat_data::fx`
//! -> `bevy::MinimalPlugins` + `viewer_fx::fx` / `driven` systems and components.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use bevy::app::App;
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use bevy::transform::{TransformPlugin, TransformSystems};
use fmt_swtor::aam::ActionTable;
use fmt_swtor::fxparticle::ParticleType;
use fmt_swtor::gom::epp::{self, ActorRole, ProjectileTrajectory, Who};
use play::{AbilityId, EntityId};
use swtor_combat_data::abilities::{Ability, AppearanceOrigin};
use swtor_combat_data::appearance_script::{ClipChoice, Gate, ScriptPlan, Start, weapon_slots};
use swtor_combat_data::effect_program::{EffectProgram, Phase};
use swtor_combat_data::fx::{AppearanceHold, AttachTarget, ParticleTree, ResolvedFx};
use swtor_world::catalog::{InstallSource, PrototypeCatalog};
use swtor_world::clipset::{Role, Weapon};
use swtor_world::sfx::SoundBanks;
use tor_vfs::Install;
use viewer::MainCamera;
use viewer::animated_flipbook::AnimatedFlipbookMaterial;
use viewer::animated_uv::AnimatedUvMaterial;
use viewer::animated_vfx::AnimatedVfxMaterial;
use viewer::state::{FreeShot, Game, SharedInstall};
use viewer_bodies::driven::{Ask, Asks, Bolts, ClipBank, CombatSoundQueue, Driven, PlayerLocked};
use viewer_bodies::held_hits::HeldHits;
use viewer_bodies::{AnimationSet, body_type_set, cached_clip_names, weapon_assets};
use viewer_fx::blaster::BlasterBatchSystem;
use viewer_fx::bolt_lights::{BoltLight, BoltLights, EffectLightBudget, light_bolts};
use viewer_fx::distortion::DistortionMaterial;
use viewer_fx::fx::{
    FxAppearances, FxAreaWind, FxBeam, FxBillboardBatchPool, FxCameraShake, FxCue, FxCues,
    FxDecalOverlay, FxDecalShell, FxId, FxInstance, FxLookStops, FxNode, FxParticleSystem,
    FxProjectorFresnel, FxScripts, FxSoundQueue, FxStops, FxTextureCache, HitPart,
    ProjectorDecalMaterial, SoftParticleMaterial, caster_action_finished, caster_action_playing,
    caster_action_started, end_appearances, follow_projector_boxes, hue_table,
    materialize_pending_fx_spawns, mirror_body_ids, push_body_notes, set_ability_scripts, spawn_fx,
    spawn_weapon_fx, step_decal_shells, step_fx, step_fx_instances, step_particle_systems,
    step_projector_fresnel, step_scripts, watch_activations,
};
use viewer_fx::fx_budget::FxRelevanceBudget;
use viewer_fx::projectile_oracle::ProjectileOracle;
use viewer_fx::saber_smear::SmearMaterial;

/// Global mutex to serialize tests that touch `viewer_bodies`'s process-wide
/// statics (`ABILITY_SCRIPTS`, `PLAYING`, `ENDED`, `BODY_NOTES`, `SCRIPT_ACTIONS`).
static TEST_SERIAL: Mutex<()> = Mutex::new(());

struct LiveEnv {
    install: Arc<Install>,
    catalog: PrototypeCatalog,
    sound_banks: SoundBanks,
    humanoid_table: ActionTable,
}

fn live_env() -> &'static LiveEnv {
    static ENV: OnceLock<LiveEnv> = OnceLock::new();
    ENV.get_or_init(|| {
        let root = Install::find()
            .expect("live SWTOR installation not found (required for compiled-pipeline traces)");
        let install = Arc::new(Install::open(&root).expect("open live SWTOR install"));
        let catalog = PrototypeCatalog::with_abilities(&install);
        let sound_banks = SoundBanks::load(&root).expect("load Wwise SoundBanks");
        let humanoid_table =
            swtor_combat_data::actions::table_for_body(&install, "bfnnew").unwrap_or_default();
        LiveEnv {
            install,
            catalog,
            sound_banks,
            humanoid_table,
        }
    })
}

fn build_fx_app(install: Arc<Install>) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    app.insert_resource(SharedInstall(install));
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<SmearMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<SoftParticleMaterial>>()
        .init_resource::<Assets<ProjectorDecalMaterial>>()
        .init_resource::<Assets<DistortionMaterial>>()
        .init_resource::<Assets<AnimatedVfxMaterial>>()
        .init_resource::<Assets<AnimatedUvMaterial>>()
        .init_resource::<Assets<AnimatedFlipbookMaterial>>()
        .init_resource::<ClipBank>()
        .init_resource::<Asks>()
        .init_resource::<PlayerLocked>()
        .init_resource::<Bolts>()
        .init_resource::<CombatSoundQueue>()
        .init_resource::<BlasterBatchSystem>()
        .init_resource::<FxRelevanceBudget>()
        .init_resource::<ProjectileOracle>()
        .init_resource::<HeldHits>()
        .init_resource::<FxCues>()
        .init_resource::<FxStops>()
        .init_resource::<FxLookStops>()
        .init_resource::<FxAppearances>()
        .init_resource::<FxScripts>()
        .init_resource::<FxCameraShake>()
        .init_resource::<FxAreaWind>()
        .init_resource::<FxSoundQueue>()
        .init_resource::<FxTextureCache>()
        .init_resource::<FxBillboardBatchPool>()
        .init_resource::<EffectLightBudget>()
        .init_resource::<BoltLights>();

    app.add_systems(
        Update,
        (spawn_fx, watch_activations, end_appearances, step_scripts).chain(),
    );
    app.add_systems(
        PostUpdate,
        (
            mirror_body_ids,
            materialize_pending_fx_spawns,
            step_fx_instances,
            step_fx,
            light_bolts,
            step_particle_systems,
            follow_projector_boxes,
            step_decal_shells,
            step_projector_fresnel,
        )
            .chain()
            .after(TransformSystems::Propagate),
    );
    app
}

fn step_app(app: &mut App, dt_secs: f32) {
    *app.world_mut().resource_mut::<TimeUpdateStrategy>() =
        TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(dt_secs));
    app.update();
}

/// What one visible effect entity draws, in world metres.
struct DrawnFx {
    entity: Entity,
    /// The corners of its quads, or the vertices of its mesh.
    points: Vec<Vec3>,
    /// The point the renderer sorts it by, which is the middle of its mesh
    /// under its transform.
    sort_point: Vec3,
    /// Whether the quads come from an instance texture.
    instanced: bool,
}

/// Every visible effect mesh. Billboards are read from the instance texture
/// their material draws, in the layout `soft_particle.wgsl` reads.
fn drawn_fx(world: &mut World) -> Vec<DrawnFx> {
    let mut q = world.query::<(
        Entity,
        &Mesh3d,
        &GlobalTransform,
        &Visibility,
        Option<&MeshMaterial3d<SoftParticleMaterial>>,
    )>();
    let meshes = world.resource::<Assets<Mesh>>();
    let materials = world.resource::<Assets<SoftParticleMaterial>>();
    let images = world.resource::<Assets<Image>>();
    let mut drawn = Vec::new();
    for (entity, mesh, place, visible, material) in q.iter(world) {
        let Some(mesh) = meshes.get(&mesh.0) else {
            continue;
        };
        if *visible != Visibility::Visible {
            continue;
        }
        let Some(aabb) = bevy::camera::primitives::MeshAabb::compute_aabb(mesh) else {
            continue;
        };
        let sort_point = place.transform_point(Vec3::from(aabb.center));
        let instances = material
            .and_then(|m| materials.get(&m.0))
            .filter(|m| m.extension.instance_count > 0)
            .and_then(|m| {
                let image = images.get(m.extension.instance_data.as_ref()?)?;
                Some((m.extension.instance_count as usize, image.data.as_ref()?))
            });
        let points = if let Some((count, data)) = instances {
            let texels: Vec<Vec4> = data
                .chunks_exact(16)
                .take(count * 5)
                .map(|t| {
                    let f = |i: usize| f32::from_le_bytes([t[i], t[i + 1], t[i + 2], t[i + 3]]);
                    Vec4::new(f(0), f(4), f(8), f(12))
                })
                .collect();
            assert_eq!(texels.len(), count * 5, "the texture holds every quad");
            texels
                .chunks_exact(5)
                .flat_map(|t| {
                    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| {
                        t[0].truncate()
                            + t[1].truncate() * (x - t[0].w)
                            + t[2].truncate() * (y - t[1].w)
                    })
                })
                .collect()
        } else if let Some(VertexAttributeValues::Float32x3(pos)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        {
            pos.iter()
                .map(|p| place.transform_point(Vec3::from_array(*p)))
                .collect()
        } else {
            continue;
        };
        drawn.push(DrawnFx {
            entity,
            points,
            sort_point,
            instanced: instances.is_some(),
        });
    }
    drawn
}

/// The lightning bolts that have drawn and whose batch is visible, each with
/// its batch's mesh and material.
fn drawn_bolts(world: &mut World) -> Vec<(Handle<Mesh>, Handle<SoftParticleMaterial>)> {
    let looks: Vec<Handle<SoftParticleMaterial>> = world
        .query::<&FxBeam>()
        .iter(world)
        .filter(|beam| beam.has_drawn())
        .map(|beam| beam.material().clone())
        .collect();
    let mut batches =
        world.query::<(&Mesh3d, &MeshMaterial3d<SoftParticleMaterial>, &Visibility)>();
    looks
        .into_iter()
        .filter_map(|look| {
            batches
                .iter(world)
                .find(|(_, material, visible)| {
                    material.0.id() == look.id() && **visible == Visibility::Visible
                })
                .map(|(mesh, ..)| (mesh.0.clone(), look))
        })
        .collect()
}

fn ability_id(name: &str) -> AbilityId {
    play::rotation::ability(name)
}

fn action_choices_for(table: &ActionTable, action: &str, weapon: &str) -> Vec<ClipChoice> {
    let entry = table.find(action, Some(weapon));
    let full = entry.is_some_and(|e| e.full_body || e.locked);
    let mut names: Vec<String> = Vec::new();
    names.extend(entry.and_then(|e| e.clip.clone()));
    names.push(action.to_string());
    let mut out = Vec::new();
    for clip in names {
        if out.iter().any(|c: &ClipChoice| c.clip == clip) {
            continue;
        }
        out.push(ClipChoice {
            clip,
            full_body: full,
            locked: entry.is_some_and(|e| e.locked),
            looped: entry.is_some_and(|e| e.ambient),
            blend_in: entry.and_then(|e| e.blend_in),
            blend_out: entry.and_then(|e| e.blend_out),
        });
    }
    out
}

fn load_ability_plans(
    env: &LiveEnv,
    table: &ActionTable,
    name: &str,
    weapon: &str,
) -> Vec<ScriptPlan> {
    let source = InstallSource {
        install: &env.install,
        catalog: &env.catalog,
    };
    let fields = env
        .catalog
        .fields_by_name(&env.install, name)
        .unwrap_or_else(|e| panic!("ability {name} not in catalog: {e}"));
    let ability = Ability::from_record(name, &fields).with_effects(&source);
    let program = Arc::new(EffectProgram::from_ids(
        &ability.numbers.effect_ids,
        &source,
    ));

    let mut activation: Vec<String> = epp::ability_scripts(&fields.fields);
    for a in &ability.appearances {
        if a.origin == AppearanceOrigin::Activation
            && !activation.iter().any(|s| s.eq_ignore_ascii_case(&a.script))
        {
            activation.push(a.script.clone());
        }
    }
    let mut wanted: Vec<(String, Start, Option<Gate>)> = activation
        .iter()
        .map(|s| (s.clone(), Start::Use, None))
        .collect();
    for p in program.every_play() {
        if activation.iter().any(|s| s.eq_ignore_ascii_case(&p.script)) {
            continue;
        }
        let start = match p.phase {
            Phase::Hit => Start::Hit,
            Phase::Remove => Start::End,
        };
        wanted.push((
            p.script,
            start,
            Some(Gate {
                program: program.clone(),
                site: p.site,
                results: p.results.clone(),
            }),
        ));
    }

    let role_default_bone = |role: Option<ActorRole>| -> Option<&'static str> {
        match role? {
            ActorRole::CasterPrimaryMelee => Some("fx_saber"),
            ActorRole::CasterSecondaryMelee => Some("leftweapon"),
            ActorRole::CasterPrimaryRanged => Some("fx_muzzle"),
            ActorRole::CasterSecondaryRanged => Some("leftweapon"),
            ActorRole::TargetPrimaryMelee => Some("fx_clash"),
            _ => None,
        }
    };
    let map_who = |w: Who| match w {
        Who::Caster => AttachTarget::Caster,
        Who::Target => AttachTarget::Target,
    };

    let mut plans = Vec::new();
    for (script_name, start, gate) in wanted {
        let Ok(sf) = env.catalog.fields_by_name(&env.install, &script_name) else {
            continue;
        };
        let script = epp::read(&sf.fields);
        let hold = AppearanceHold {
            known: true,
            animation: script
                .actions
                .iter()
                .any(|p| p.who == Who::Caster && !p.overlay),
            projectile: script.effects.iter().any(|o| {
                o.projectile_speed.is_some_and(|s| s > 0.01)
                    || o.projectile_constant_time.is_some_and(|t| t > 0.0)
            }),
            buff: ability.appearances.iter().any(|a| {
                a.script.eq_ignore_ascii_case(&script_name)
                    && matches!(
                        a.origin,
                        AppearanceOrigin::AppearanceList { on_apply: true, .. }
                    )
            }),
        };
        let mut effects = Vec::with_capacity(script.effects.len());
        for fx in &script.effects {
            let caster_bone = fx
                .caster_bone
                .as_deref()
                .or_else(|| role_default_bone(fx.fx_caster_role));
            let target_bone = if fx.projectile_trajectory == ProjectileTrajectory::Ground {
                Some("root")
            } else {
                fx.target_bone
                    .as_deref()
                    .or_else(|| role_default_bone(fx.fx_target_role))
            };
            let default_on_target = start != Start::Use;
            let resolved = if swtor_world::sfx::is_sound_dummy(&fx.fx) {
                swtor_combat_data::fx::resolve_sound_dummy(
                    &env.install,
                    &fx.fx,
                    default_on_target,
                    &fx.params,
                )
            } else {
                swtor_combat_data::fx::resolve_with_params(
                    &env.install,
                    &fx.fx,
                    default_on_target,
                    &fx.params,
                )
            }
            .or_else(|| {
                fx.projectile_speed.map(|spd| {
                    swtor_combat_data::fx::resolve_projectile_fallback(
                        &fx.fx,
                        caster_bone.unwrap_or("fx_muzzle"),
                        target_bone.unwrap_or("vfx_aim01"),
                        spd,
                        fx.projectile_arc.unwrap_or(0.0),
                    )
                })
            });
            let Some(mut resolved) = resolved else {
                effects.push(None);
                continue;
            };
            resolved.is_looping = fx.is_looping;
            resolved.appearance_script = script_name.clone();
            resolved.appearance_hold = hold;
            resolved.projectile_start_offset = (fx.projectile_start_offset * 10.0).clamp(0.0, 20.0);
            if fx.projectile_name.is_some() {
                resolved.projectile_name = fx.projectile_name.clone();
            }
            let speed = fx.projectile_speed.filter(|&s| s > 0.01);
            resolved.dynamic_travel_speed = speed.map(|s| s * 10.0);
            resolved.fallback_travel_time = fx
                .projectile_constant_time
                .or_else(|| speed.map(|s| (12.0 / (s * 10.0)).max(0.05)));
            resolved.implicit_bindings = fx.implicit_bindings.clone();
            resolved.apply_bone_overrides(caster_bone, target_bone);
            resolved.caster_override = fx.fx_caster.map(map_who);
            resolved.target_override = fx.fx_target.map(map_who);
            effects.push(Some(Arc::new(resolved)));
        }
        let action_clips = script
            .actions
            .iter()
            .map(|a| {
                if a.who == Who::Caster && !a.overlay {
                    action_choices_for(table, &a.action, weapon)
                } else {
                    Vec::new()
                }
            })
            .collect();
        plans.push(ScriptPlan {
            name: script_name,
            start,
            script,
            effects,
            voices: Vec::new(),
            weapons: Vec::new(),
            caster_weapons: weapon_slots(weapon),
            gate,
            action_clips,
        });
    }
    plans
}

fn spawn_camera(app: &mut App, at: Vec3) -> Entity {
    app.world_mut()
        .spawn((
            Camera3d::default(),
            MainCamera,
            Transform::from_translation(at).looking_at(Vec3::ZERO, Vec3::Y),
            GlobalTransform::default(),
        ))
        .id()
}

fn spawn_actor(app: &mut App, id: EntityId, pos: Vec3) -> Entity {
    app.world_mut()
        .spawn((
            FxId(id),
            Transform::from_translation(pos),
            GlobalTransform::from_translation(pos),
            Visibility::Visible,
        ))
        .id()
}

fn has_repeat_forever(banks: &SoundBanks, event_name: &str) -> bool {
    let layers = banks.event_layers(event_name);
    !layers.is_empty() && layers.iter().any(|layer| layer.repeat.loops())
}

fn has_any_sound_layer(banks: &SoundBanks, event_name: &str) -> bool {
    !banks.event_layers(event_name).is_empty()
}

fn tree_contains_do_child_emitter(tree: &ParticleTree) -> bool {
    tree.spec.do_child_emitter
        || tree
            .child
            .as_deref()
            .is_some_and(tree_contains_do_child_emitter)
}

fn tree_contains_emit_fx_spec(tree: &ParticleTree) -> bool {
    (tree.spec.particle_type == ParticleType::FxSpec && tree.spec.emit_fx_spec.is_some())
        || tree
            .child
            .as_deref()
            .is_some_and(tree_contains_emit_fx_spec)
}

fn tree_contains_alpha_ref_emitter_life(tree: &ParticleTree) -> bool {
    (tree.spec.alpha_ref_uses_emitter_lifespan && tree.spec.alpha_test_reference.is_some())
        || tree
            .child
            .as_deref()
            .is_some_and(tree_contains_alpha_ref_emitter_life)
}

// ---------------------------------------------------------------------------
// Trace 1: Force Barrier (ModelsInFxOnly + geo_sphere + world_to_proj + curve + SoundBanks)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_1_force_barrier_projector_and_looping_sound() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let abl_name = "abl.sith_inquisitor.force_barrier";
    let abl_id = ability_id(abl_name);
    let plans = load_ability_plans(env, &env.humanoid_table, abl_name, "Saber");
    assert!(
        !plans.is_empty(),
        "expected appearance script plans for {abl_name}"
    );

    let bastion_plan = plans
        .iter()
        .find(|p| {
            p.name
                .eq_ignore_ascii_case("epp.sith_inquisitor.force_barrier.enduring_bastion.loop")
        })
        .expect("expected enduring_bastion.loop script plan");
    let bastion_fx = Arc::clone(
        bastion_plan
            .effects
            .iter()
            .flatten()
            .find(|fx| fx.name.contains("si_enduring_bastion_loop"))
            .expect("expected si_enduring_bastion_loop resolved fx"),
    );
    let proj = bastion_fx
        .projectors
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("proj_force_barrier"))
        .expect("expected proj_force_barrier in si_enduring_bastion_loop");
    assert!(
        proj.project_on_models_in_fx_only,
        "proj_force_barrier must set project_on_models_in_fx_only"
    );
    assert!(
        bastion_fx
            .models
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case("geo_sphere")),
        "si_enduring_bastion_loop must contain geo_sphere model"
    );

    set_ability_scripts(abl_id, plans);

    let mut app = build_fx_app(env.install.clone());
    spawn_camera(&mut app, Vec3::new(0.0, 2.0, 6.0));
    let caster_id = EntityId(1001);
    let caster_ent = spawn_actor(&mut app, caster_id, Vec3::ZERO);

    app.world_mut().resource_mut::<FxCues>().0.push(FxCue {
        caster: caster_id,
        target: Some(caster_id),
        ability: abl_id,
        on_hit: true,
        ground_pos: None,
        result: Some(1),
        part: HitPart::Whole,
        blow: None,
    });

    // Frame 1: spawn_fx + step_fx_instances + queue_fx_model_overlays must bind overlays on the same frame.
    let dt = 1.0 / 60.0;
    step_app(&mut app, dt);

    let overlay_mats: Vec<Handle<ProjectorDecalMaterial>> = {
        let world = app.world_mut();
        let mut q = world.query::<(&FxDecalOverlay, &MeshMaterial3d<ProjectorDecalMaterial>)>();
        q.iter(world).map(|(_, m)| m.0.clone()).collect()
    };
    assert!(
        !overlay_mats.is_empty(),
        "ModelsInFxOnly must bind geo_sphere FxDecalOverlay entities on the spawn frame"
    );
    let shell_count = {
        let world = app.world_mut();
        let mut q = world.query::<(&FxDecalShell, &FxProjectorFresnel)>();
        q.iter(world).count()
    };
    assert!(
        shell_count >= 1,
        "expected FxDecalShell + FxProjectorFresnel"
    );

    let (mat_0, angle1_expected) = {
        let mats = app.world().resource::<Assets<ProjectorDecalMaterial>>();
        let mat = mats
            .get(&overlay_mats[0])
            .expect("projector decal material present");
        let l1 = proj.layer1.as_ref().expect("proj_force_barrier layer1");
        let expected_a1_y = l1
            .falloff_angle_start
            .sample_at(dt, proj.duration)
            .clamp(0.0, 180.0)
            .to_radians()
            .cos();
        (mat.extension.clone(), expected_a1_y)
    };
    assert!(
        (mat_0.angle1.x - 1.0).abs() < 1e-5 && (mat_0.angle1.y - angle1_expected).abs() < 1e-3,
        "expected angle1=(1.0, {angle1_expected:.4}, 0.0, 0.0), got {:?}",
        mat_0.angle1
    );
    let local_at_origin = mat_0.world_to_proj.transform_point3(Vec3::ZERO);
    let inv_scale_0 = mat_0.world_to_proj.transform_vector3(Vec3::X).length();
    let expected_inv_scale = 1.0 / 1.95; // geo_sphere scale 1.3 * half-extent 1.5 = 1.95
    assert!(
        (inv_scale_0 - expected_inv_scale).abs() < 1e-3,
        "world_to_proj must reflect geo_sphere 1.3 scale (expected inv_scale {expected_inv_scale:.6}, got {inv_scale_0:.6})"
    );

    // Move caster to (6, 0, -4) and step across several frames (< BUFF_GRACE 0.5s).
    let pos_1 = Vec3::new(6.0, 0.0, -4.0);
    app.world_mut()
        .entity_mut(caster_ent)
        .get_mut::<Transform>()
        .unwrap()
        .translation = pos_1;
    for _ in 0..8 {
        step_app(&mut app, dt);
    }

    let mat_1 = app
        .world()
        .resource::<Assets<ProjectorDecalMaterial>>()
        .get(&overlay_mats[0])
        .expect("projector material still alive at t=0.15s")
        .extension
        .clone();
    let local_at_pos1 = mat_1.world_to_proj.transform_point3(pos_1);
    let stale_at_pos1 = mat_0.world_to_proj.transform_point3(pos_1);
    assert!(
        (local_at_pos1.length() - local_at_origin.length()).abs() < 1e-3,
        "world_to_proj must track moved caster radius: |local_at_pos1|={} vs |local_at_origin|={}",
        local_at_pos1.length(),
        local_at_origin.length()
    );
    assert!(
        stale_at_pos1.length() > 1.5,
        "initial world_to_proj should not match moved position {pos_1:?}"
    );
    assert!(
        mat_1.fresnel1.y > mat_0.fresnel1.y + 0.3,
        "fresnel_facing_layer1 must advance along curve: t0={} t1={}",
        mat_0.fresnel1.y,
        mat_1.fresnel1.y
    );

    // Move caster again to (-3.5, 2.0, 5.0) and step further.
    let pos_2 = Vec3::new(-3.5, 2.0, 5.0);
    app.world_mut()
        .entity_mut(caster_ent)
        .get_mut::<Transform>()
        .unwrap()
        .translation = pos_2;
    for _ in 0..10 {
        step_app(&mut app, dt);
    }

    let mat_2 = app
        .world()
        .resource::<Assets<ProjectorDecalMaterial>>()
        .get(&overlay_mats[0])
        .expect("projector material still alive at t=0.317s")
        .extension
        .clone();
    let local_at_pos2 = mat_2.world_to_proj.transform_point3(pos_2);
    let stale_at_pos2 = mat_0.world_to_proj.transform_point3(pos_2);
    let inv_scale_2 = mat_2.world_to_proj.transform_vector3(Vec3::X).length();
    let basis_delta = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .map(|v| {
            (mat_2.world_to_proj.transform_vector3(v) - mat_0.world_to_proj.transform_vector3(v))
                .length()
        })
        .fold(0.0f32, f32::max);
    assert!(
        (local_at_pos2.length() - local_at_origin.length()).abs() < 1e-3,
        "world_to_proj must track second caster move radius: |local_at_pos2|={} vs |local_at_origin|={}",
        local_at_pos2.length(),
        local_at_origin.length()
    );
    assert!(
        (inv_scale_2 - expected_inv_scale).abs() < 1e-3,
        "world_to_proj must preserve geo_sphere 1.3 scale across frames (expected {expected_inv_scale:.6}, got {inv_scale_2:.6})"
    );
    assert!(
        basis_delta > 0.05 || (local_at_pos2 - local_at_origin).length() > 0.05,
        "world_to_proj must rotate with _fxAnimatedFullRotationDeg across frames (basis_delta={basis_delta:.4}, point_delta={:.4})",
        (local_at_pos2 - local_at_origin).length()
    );
    assert!(
        stale_at_pos2.length() > 1.5,
        "initial world_to_proj should not match second moved position {pos_2:?}"
    );
    assert!(
        mat_2.fresnel1.y > mat_1.fresnel1.y + 0.3,
        "fresnel_facing_layer1 must keep sampling upward: t1={} t2={}",
        mat_1.fresnel1.y,
        mat_2.fresnel1.y
    );

    // Verify Force Barrier looping sound queued and resolves Repeat::Forever in SoundBanks.
    let sound_events: Vec<String> = app
        .world()
        .resource::<FxSoundQueue>()
        .0
        .iter()
        .map(|s| s.start_event.clone())
        .collect();
    assert!(
        sound_events
            .iter()
            .any(|e| e.eq_ignore_ascii_case("Play_ability_jediconsular_unity_buffloop")),
        "expected Force Barrier loop sound in FxSoundQueue, got {sound_events:?}"
    );
    assert!(
        has_repeat_forever(&env.sound_banks, "Play_ability_jediconsular_unity_buffloop"),
        "Play_ability_jediconsular_unity_buffloop must resolve Repeat::Forever in SoundBanks"
    );

    eprintln!(
        "[trace 1] Force Barrier: overlays={}, shell_count={}, angle1={:?}, fresnel_facing_l1=({:.3} -> {:.3} -> {:.3}), inv_scale={:.6}, basis_delta={basis_delta:.4}, radius_err={:.6}, sound=Play_ability_jediconsular_unity_buffloop (Repeat::Forever=true)",
        overlay_mats.len(),
        shell_count,
        mat_2.angle1,
        mat_0.fresnel1.y,
        mat_1.fresnel1.y,
        mat_2.fresnel1.y,
        inv_scale_2,
        (local_at_pos2.length() - local_at_origin.length()).abs(),
    );

    set_ability_scripts(abl_id, Vec::new());
}

// ---------------------------------------------------------------------------
// Trace 2: Saber blade glow & weapon FX (all_lightsaber_dynamic + live saber .gr2)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_2_saber_blade_glow_and_weapon_fx() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let saber_path = "/resources/art/dynamic/weapon/model/saber_high01_a01_v01.gr2";

    let mut app = build_fx_app(env.install.clone());
    spawn_camera(&mut app, Vec3::new(3.0, 1.5, 4.0));
    let caster_id = EntityId(2001);
    let body_ent = spawn_actor(&mut app, caster_id, Vec3::ZERO);

    let anchor_tf = {
        let mut library = viewer::materials::Library::default();
        let world = app.world_mut();
        world.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                let mut images = world.resource_mut::<Assets<Image>>();
                let part = weapon_assets(
                    &env.install,
                    saber_path,
                    "mainhand",
                    Some(("all_lightsaber_dynamic", Some("AMETHYST"), "purple")),
                    &mut library,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
                .expect("load live saber weapon_assets");

                let (_, saber_att) = part
                    .weapon_attachments
                    .iter()
                    .find(|(n, _)| n == "fx_saber")
                    .expect("fx_saber attachment on live saber gr2");
                let (_, clash_att) = part
                    .weapon_attachments
                    .iter()
                    .find(|(n, _)| n == "fx_clash")
                    .expect("fx_clash attachment on live saber gr2");
                let expected_axis = (clash_att.translation - saber_att.translation).normalize();
                let anchor_piece = part
                    .pieces
                    .iter()
                    .find(|p| p.weapon_fx.is_some())
                    .expect("WeaponFxSpec piece on saber");
                let dot = (anchor_piece.transform.rotation * Vec3::Y)
                    .normalize()
                    .dot(expected_axis);
                assert!(
                    dot > 0.999,
                    "fx_saber +Y must align along fx_saber -> fx_clash (dot={dot:.5})"
                );
                anchor_piece.transform
            })
        })
    };

    // Mount the saber anchor under the actor and tilt the actor forward slightly so
    // the blade axis is non-trivial in world space.
    app.world_mut()
        .entity_mut(body_ent)
        .insert(Transform::from_rotation(Quat::from_rotation_x(0.4)));
    let anchor_ent = app
        .world_mut()
        .spawn((
            anchor_tf,
            GlobalTransform::default(),
            Visibility::Visible,
            ChildOf(body_ent),
        ))
        .id();

    // Propagate initial GlobalTransform so spawn_weapon_fx / step_fx_instances sees live anchor pose.
    step_app(&mut app, 1.0 / 60.0);

    let ht = hue_table(&env.install);
    let params = vec![
        ("ON".to_string(), "TRUE".to_string()),
        ("TRAILS".to_string(), "TRUE".to_string()),
        ("WEAPONHAND".to_string(), "RIGHT".to_string()),
    ];
    let fx_ent = {
        let mut cmds = app.world_mut().commands();
        spawn_weapon_fx(
            &mut cmds,
            &env.install,
            ht,
            "all_lightsaber_dynamic",
            Some("AMETHYST"),
            &params,
            caster_id,
            anchor_ent,
        )
        .expect("spawn_weapon_fx all_lightsaber_dynamic")
    };
    app.world_mut().flush();

    for _ in 0..20 {
        step_app(&mut app, 1.0 / 60.0);
    }

    let inst = app
        .world()
        .get::<FxInstance>(fx_ent)
        .expect("all_lightsaber_dynamic FxInstance alive");
    assert_eq!(inst.spec_name(), "all_lightsaber_dynamic");

    let anchor_xf = *app.world().get::<GlobalTransform>(anchor_ent).unwrap();
    let (_, anchor_rot, anchor_pos) = anchor_xf.to_scale_rotation_translation();
    let blade_axis = (anchor_rot * Vec3::Y).normalize();

    let emitters = {
        let world = app.world_mut();
        world.query::<&FxParticleSystem>().iter(world).count()
    };
    assert!(
        emitters >= 2,
        "expected blade and glow FxParticleSystems from all_lightsaber_dynamic, got {emitters}"
    );

    let mut visible_upward_systems = 0usize;
    let mut overall_max_proj = f32::NEG_INFINITY;
    let mut overall_min_proj = f32::INFINITY;
    // The blade and the glow have materials of their own, so each is a batch.
    for batch in drawn_fx(app.world_mut()).iter().filter(|d| d.instanced) {
        let mut min_p = f32::INFINITY;
        let mut max_p = f32::NEG_INFINITY;
        for p in &batch.points {
            let proj = (*p - anchor_pos).dot(blade_axis);
            min_p = min_p.min(proj);
            max_p = max_p.max(proj);
        }
        overall_max_proj = overall_max_proj.max(max_p);
        overall_min_proj = overall_min_proj.min(min_p);
        assert!(
            min_p > -0.15 && max_p > 0.0,
            "saber/glow quads must not extend downward off the hand (min={min_p:.3}, max={max_p:.3})"
        );
        if max_p > 0.5 {
            visible_upward_systems += 1;
        }
    }
    assert!(
        visible_upward_systems >= 2 && overall_max_proj > 0.7,
        "expected >= 2 visible upward blade/glow particle systems reaching >0.7 m, got {visible_upward_systems} (max={overall_max_proj:.3})"
    );

    // Check saber hum loops in FxSoundQueue and SoundBanks.
    let queued_events: Vec<String> = app
        .world()
        .resource::<FxSoundQueue>()
        .0
        .iter()
        .map(|s| s.start_event.clone())
        .collect();
    assert!(
        queued_events
            .iter()
            .any(|e| e.eq_ignore_ascii_case("play_weapon_melee_righthand_activeloop")),
        "expected play_weapon_melee_righthand_activeloop in FxSoundQueue, got {queued_events:?}"
    );
    assert!(
        has_repeat_forever(&env.sound_banks, "play_weapon_melee_righthand_activeloop"),
        "play_weapon_melee_righthand_activeloop must resolve Repeat::Forever"
    );
    assert!(
        has_repeat_forever(
            &env.sound_banks,
            swtor_combat_data::combat_audio::SABER_HUM_LOOP
        ),
        "SABER_HUM_LOOP must resolve Repeat::Forever"
    );

    eprintln!(
        "[trace 2] Saber FX: systems={emitters}, visible_upward={visible_upward_systems}, blade_proj=[{overall_min_proj:.3} m .. {overall_max_proj:.3} m], sounds={queued_events:?}"
    );
}

// ---------------------------------------------------------------------------
// Trace 3: Particles, trails & sub-effects (force_leap, full_auto, EmitFXSpec, DoChildEmitter, AlphaRefUsesEmitterLifeSpan)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_3_particles_trails_and_sub_effects() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();

    // Part A: Run abl.jedi_knight.force_leap and abl.trooper.full_auto through AppearanceScript -> FxScripts -> particle_sim.
    let leap_id = ability_id("abl.jedi_knight.force_leap");
    let full_auto_id = ability_id("abl.trooper.full_auto");
    let leap_plans = load_ability_plans(
        env,
        &env.humanoid_table,
        "abl.jedi_knight.force_leap",
        "Saber",
    );
    let fa_plans = load_ability_plans(env, &env.humanoid_table, "abl.trooper.full_auto", "Cannon");
    assert!(!leap_plans.is_empty() && !fa_plans.is_empty());
    set_ability_scripts(leap_id, leap_plans);
    set_ability_scripts(full_auto_id, fa_plans);

    let mut app = build_fx_app(env.install.clone());
    spawn_camera(&mut app, Vec3::new(4.0, 3.0, 8.0));
    let caster_a = EntityId(3001);
    let target_a = EntityId(3002);
    let caster_a_ent = spawn_actor(&mut app, caster_a, Vec3::ZERO);
    spawn_actor(&mut app, target_a, Vec3::new(0.0, 0.0, 12.0));

    let caster_b = EntityId(3003);
    let target_b = EntityId(3004);
    spawn_actor(&mut app, caster_b, Vec3::new(10.0, 0.0, 0.0));
    spawn_actor(&mut app, target_b, Vec3::new(10.0, 0.0, 15.0));

    // Trigger force_leap (Hit/apply) and full_auto (Use).
    caster_action_started(caster_a, leap_id);
    caster_action_started(caster_b, full_auto_id);
    {
        let mut cues = app.world_mut().resource_mut::<FxCues>();
        cues.0.push(FxCue {
            caster: caster_a,
            target: Some(target_a),
            ability: leap_id,
            on_hit: true,
            ground_pos: None,
            result: Some(1),
            part: HitPart::Whole,
            blow: None,
        });
        cues.0.push(FxCue {
            caster: caster_b,
            target: Some(target_b),
            ability: full_auto_id,
            on_hit: false,
            ground_pos: None,
            result: None,
            part: HitPart::Whole,
            blow: None,
        });
    }
    push_body_notes(caster_a, &[0, 12, 18, 49, 64]);
    push_body_notes(caster_b, &[1, 7, 17]);

    let mut peak_particles = 0usize;
    let mut peak_trails = 0usize;
    let mut peak_instances = 0usize;
    for frame in 0..24 {
        // Move caster_a forward so trails stretch across space.
        app.world_mut()
            .entity_mut(caster_a_ent)
            .get_mut::<Transform>()
            .unwrap()
            .translation = Vec3::new(0.0, 0.0, frame as f32 * 0.25);
        step_app(&mut app, 1.0 / 60.0);
        let world = app.world_mut();
        let mut ps_q = world.query::<&FxParticleSystem>();
        let (mut p_sum, mut t_sum) = (0usize, 0usize);
        for ps in ps_q.iter(world) {
            p_sum += ps.particle_count();
            t_sum += ps.trail_count();
        }
        let inst_count = world.query::<&FxInstance>().iter(world).count();
        peak_particles = peak_particles.max(p_sum);
        peak_trails = peak_trails.max(t_sum);
        peak_instances = peak_instances.max(inst_count);
    }
    assert!(
        peak_instances >= 2 && peak_particles > 0,
        "expected force_leap + full_auto to spawn live FxInstances and particles (inst={peak_instances}, particles={peak_particles})"
    );

    // Stop both casts cleanly and verify appearance holds tear down un-timed instances.
    app.world_mut()
        .resource_mut::<FxStops>()
        .0
        .extend([(caster_a, Some(leap_id)), (caster_b, Some(full_auto_id))]);
    caster_action_finished(caster_a, true);
    caster_action_finished(caster_b, true);
    for _ in 0..10 {
        step_app(&mut app, 1.0 / 60.0);
    }

    set_ability_scripts(leap_id, Vec::new());
    set_ability_scripts(full_auto_id, Vec::new());

    // Part B: Discover live EmitFXSpec, DoChildEmitter, and AlphaRefUsesEmitterLifeSpan effects
    // from live catalog abilities and step each through the compiled pipeline.
    let mut emit_fx_sample: Option<(String, Arc<ResolvedFx>)> = None;
    let mut child_emitter_sample: Option<(String, Arc<ResolvedFx>)> = None;
    let mut alpha_ref_sample: Option<(String, Arc<ResolvedFx>)> = None;
    let mut trail_sample: Option<(String, Arc<ResolvedFx>)> = None;

    let mut candidate_abilities: Vec<String> = Vec::new();
    for prefix in [
        "abl.jedi_knight.",
        "abl.jedi_consular.",
        "abl.trooper.",
        "abl.smuggler.",
        "abl.sith_warrior.",
        "abl.sith_inquisitor.",
        "abl.bounty_hunter.",
        "abl.agent.",
    ] {
        candidate_abilities.extend(
            env.catalog
                .names_starting_with(prefix)
                .into_iter()
                .filter(|n| !n.contains('/')),
        );
    }
    let mut seen_fx = HashSet::new();
    for abl in &candidate_abilities {
        if emit_fx_sample.is_some()
            && child_emitter_sample.is_some()
            && alpha_ref_sample.is_some()
            && trail_sample.is_some()
        {
            break;
        }
        let Ok(fields) = env.catalog.fields_by_name(&env.install, abl) else {
            continue;
        };
        for sname in epp::ability_scripts(&fields.fields) {
            let Ok(sf) = env.catalog.fields_by_name(&env.install, &sname) else {
                continue;
            };
            let sc = epp::read(&sf.fields);
            for cmd in &sc.effects {
                let key = cmd.fx.to_ascii_lowercase();
                if !seen_fx.insert(key) {
                    continue;
                }
                let Some(resolved) = swtor_combat_data::fx::resolve_with_params(
                    &env.install,
                    &cmd.fx,
                    false,
                    &cmd.params,
                ) else {
                    continue;
                };
                let resolved = Arc::new(resolved);
                for e in &resolved.emitters {
                    let Some(tree) = e.tree.as_deref() else {
                        continue;
                    };
                    if e.gate.passes(&resolved.condition_values) {
                        if emit_fx_sample.is_none()
                            && tree_contains_emit_fx_spec(tree)
                            && e.particle_fx.is_some()
                        {
                            emit_fx_sample = Some((cmd.fx.clone(), resolved.clone()));
                        }
                        if child_emitter_sample.is_none() && tree_contains_do_child_emitter(tree) {
                            child_emitter_sample = Some((cmd.fx.clone(), resolved.clone()));
                        }
                        if trail_sample.is_none()
                            && tree.child.as_ref().is_some_and(|c| c.spec.do_trail)
                        {
                            trail_sample = Some((cmd.fx.clone(), resolved.clone()));
                        }
                    }
                    if alpha_ref_sample.is_none()
                        && (tree_contains_alpha_ref_emitter_life(tree)
                            || tree.spec.alpha_test_reference.is_some()
                            || tree
                                .child
                                .as_deref()
                                .is_some_and(|c| c.spec.alpha_test_reference.is_some()))
                    {
                        eprintln!(
                            "[trace 3 scan] alpha_test candidate fx={} (uses_emitter_life={})",
                            cmd.fx,
                            tree_contains_alpha_ref_emitter_life(tree)
                        );
                        alpha_ref_sample = Some((cmd.fx.clone(), resolved.clone()));
                    }
                    if let Some(sub_fx) = e.particle_fx.as_ref() {
                        for se in &sub_fx.emitters {
                            if let Some(stree) = se.tree.as_deref()
                                && alpha_ref_sample.is_none()
                                && tree_contains_alpha_ref_emitter_life(stree)
                            {
                                eprintln!(
                                    "[trace 3 scan] sub_fx alpha_ref_emitter_life fx={}",
                                    sub_fx.name
                                );
                                alpha_ref_sample = Some((sub_fx.name.clone(), sub_fx.clone()));
                            }
                        }
                    }
                }
            }
        }
    }

    if alpha_ref_sample.is_none() {
        let fx_path = "operations/iokath/boss/scyva/fx_boss_scyva_death_blast";
        if let Some(resolved) =
            swtor_combat_data::fx::resolve_with_params(&env.install, fx_path, false, &[])
        {
            alpha_ref_sample = Some((fx_path.to_string(), Arc::new(resolved)));
        }
    }
    let (emit_fx_name, emit_fx_res) =
        emit_fx_sample.expect("expected live EmitFXSpec effect in catalog");
    let (child_em_name, child_em_res) =
        child_emitter_sample.expect("expected live DoChildEmitter effect in catalog");
    let (alpha_ref_name, alpha_ref_res) =
        alpha_ref_sample.expect("expected live AlphaRefUsesEmitterLifeSpan effect in catalog");
    let (trail_name, trail_res) = trail_sample.expect("expected live trail effect in catalog");

    // Verify EmitFXSpec spawns a nested FxInstance and stops it cleanly on stop_world_fx.
    let mut sub_app = build_fx_app(env.install.clone());
    spawn_camera(&mut sub_app, Vec3::new(0.0, 2.0, 8.0));
    let emit_parent_ent = {
        let mut cmds = sub_app.world_mut().commands();
        viewer_fx::fx::spawn_world_fx(&mut cmds, (*emit_fx_res).clone(), Vec3::ZERO)
    };
    sub_app.world_mut().flush();
    for _ in 0..20 {
        step_app(&mut sub_app, 1.0 / 60.0);
    }
    let spawned_insts: Vec<String> = {
        let world = sub_app.world_mut();
        let mut q = world.query::<&FxInstance>();
        q.iter(world).map(|i| i.spec_name().to_string()).collect()
    };
    assert!(
        spawned_insts.len() >= 2,
        "EmitFXSpec {emit_fx_name} must spawn nested child FxInstance(s), got {spawned_insts:?}"
    );
    {
        let mut cmds = sub_app.world_mut().commands();
        viewer_fx::fx::stop_world_fx(&mut cmds, emit_parent_ent);
    }
    sub_app.world_mut().flush();
    for _ in 0..10 {
        step_app(&mut sub_app, 1.0 / 60.0);
    }

    // Verify DoChildEmitter spawns child FxParticleSystems and cleans up FxNodes when stopped.
    let mut child_app = build_fx_app(env.install.clone());
    spawn_camera(&mut child_app, Vec3::new(0.0, 2.0, 8.0));
    let child_parent_ent = {
        let mut cmds = child_app.world_mut().commands();
        viewer_fx::fx::spawn_world_fx(&mut cmds, (*child_em_res).clone(), Vec3::ZERO)
    };
    child_app.world_mut().flush();
    let mut peak_ps = 0usize;
    for _ in 0..30 {
        step_app(&mut child_app, 1.0 / 60.0);
        let world = child_app.world_mut();
        let count = world.query::<&FxParticleSystem>().iter(world).count();
        peak_ps = peak_ps.max(count);
    }
    assert!(
        peak_ps >= 2,
        "DoChildEmitter {child_em_name} must spawn parent + child FxParticleSystems, peak={peak_ps}"
    );
    {
        let mut cmds = child_app.world_mut().commands();
        viewer_fx::fx::stop_world_fx(&mut cmds, child_parent_ent);
    }
    child_app.world_mut().flush();
    // Advance long enough for stopped child emitters and master_destroy_at (5s) to finish and clean up.
    for _ in 0..420 {
        step_app(&mut child_app, 1.0 / 60.0);
    }
    let remaining_ps = {
        let world = child_app.world_mut();
        world.query::<&FxParticleSystem>().iter(world).count()
    };
    // A shared batch stays hidden for 300 idle frames before it is removed.
    for _ in 0..310 {
        step_app(&mut child_app, 1.0 / 60.0);
    }
    let remaining_nodes = {
        let world = child_app.world_mut();
        world
            .query_filtered::<Entity, With<FxNode>>()
            .iter(world)
            .count()
    };
    assert_eq!(
        remaining_ps, 0,
        "DoChildEmitter {child_em_name} must finish all particle systems after stop"
    );
    assert_eq!(
        remaining_nodes, 0,
        "DoChildEmitter {child_em_name} leaked {remaining_nodes} FxNode entities after stop"
    );

    // Verify AlphaRefUsesEmitterLifeSpan and trail particle systems execute cleanly.
    let mut misc_app = build_fx_app(env.install.clone());
    spawn_camera(&mut misc_app, Vec3::new(0.0, 2.0, 8.0));
    let mover_id = EntityId(3050);
    let mover_ent = spawn_actor(&mut misc_app, mover_id, Vec3::ZERO);
    {
        let mut cmds = misc_app.world_mut().commands();
        viewer_fx::fx::spawn_world_fx(&mut cmds, (*alpha_ref_res).clone(), Vec3::ZERO);
        viewer_fx::fx::spawn_actor_fx(&mut cmds, (*trail_res).clone(), mover_id);
    }
    misc_app.world_mut().flush();
    let mut erode_values = Vec::new();
    let mut trail_max = 0usize;
    for i in 0..40 {
        misc_app
            .world_mut()
            .entity_mut(mover_ent)
            .get_mut::<Transform>()
            .unwrap()
            .translation = Vec3::new(i as f32 * 0.2, 0.0, 0.0);
        step_app(&mut misc_app, 1.0 / 60.0);
        let world = misc_app.world_mut();
        let mut q = world.query::<(
            &FxParticleSystem,
            Option<&MeshMaterial3d<SoftParticleMaterial>>,
        )>();
        let mut mat_handles = Vec::new();
        for (ps, m) in q.iter(world) {
            trail_max = trail_max.max(ps.trail_count());
            if let Some(m) = m {
                mat_handles.push(m.0.clone());
            }
        }
        let sm = world.resource::<Assets<SoftParticleMaterial>>();
        for mh in mat_handles {
            if let Some(mat) = sm.get(&mh)
                && (mat.extension.has_mask == 2 || mat.extension.erode_threshold > 0.0)
            {
                erode_values.push(mat.extension.erode_threshold);
            }
        }
    }
    assert!(
        !erode_values.is_empty(),
        "AlphaRefUsesEmitterLifeSpan {alpha_ref_name} must update SoftParticleMaterial::erode_threshold"
    );
    assert!(
        trail_max > 0,
        "live trail effect {trail_name} must produce active trails, got {trail_max}"
    );

    eprintln!(
        "[trace 3] Particles/Trails/SubFX: leap+full_auto peak=(inst={peak_instances}, particles={peak_particles}, trails={peak_trails}), EmitFXSpec={emit_fx_name} (instances={:?}), DoChildEmitter={child_em_name} (peak_ps={peak_ps}, cleaned=true), AlphaRef={alpha_ref_name} (erode_samples={}), Trail={trail_name} (trail_max={trail_max})",
        spawned_insts,
        erode_values.len()
    );
}

// ---------------------------------------------------------------------------
// Trace 4: Lightning (force_lightning + chain_lightning)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_4_lightning_force_lightning_and_chain() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();

    let fl_name = "abl.sith_inquisitor.force_lightning";
    let cl_name = "abl.sith_inquisitor.skill.lightning.chain_lightning";
    let fl_id = ability_id(fl_name);
    let cl_id = ability_id(cl_name);
    let fl_plans = load_ability_plans(env, &env.humanoid_table, fl_name, "Saber");
    let cl_plans = load_ability_plans(env, &env.humanoid_table, cl_name, "Saber");
    assert!(!fl_plans.is_empty(), "expected scripts for {fl_name}");
    assert!(!cl_plans.is_empty(), "expected scripts for {cl_name}");

    set_ability_scripts(fl_id, fl_plans);
    set_ability_scripts(cl_id, cl_plans);

    let mut app = build_fx_app(env.install.clone());
    spawn_camera(&mut app, Vec3::new(4.0, 3.0, -4.0));
    let caster_id = EntityId(4001);
    let target_id = EntityId(4002);
    spawn_actor(&mut app, caster_id, Vec3::new(0.0, 1.0, 0.0));
    spawn_actor(&mut app, target_id, Vec3::new(0.0, 1.0, 8.0));

    // Step 1: Start Force Lightning channel with note 12 so si_force_lightning_caster fires.
    caster_action_started(caster_id, fl_id);
    app.world_mut().resource_mut::<FxCues>().0.push(FxCue {
        caster: caster_id,
        target: Some(target_id),
        ability: fl_id,
        on_hit: false,
        ground_pos: None,
        result: None,
        part: HitPart::Whole,
        blow: None,
    });
    push_body_notes(caster_id, &[12, 48]);

    for _ in 0..16 {
        step_app(&mut app, 1.0 / 60.0);
    }

    // The bolts share pooled meshes, so each bolt is followed to its batch.
    let fl_beams = drawn_bolts(app.world_mut());
    let visible_bolts = fl_beams.len();
    assert!(
        visible_bolts >= 4,
        "expected >= 4 visible Force Lightning bolts, got {visible_bolts}"
    );
    {
        let meshes = app.world().resource::<Assets<Mesh>>();
        let soft_mats = app.world().resource::<Assets<SoftParticleMaterial>>();
        for (mesh_h, mat_h) in &fl_beams {
            let mesh = meshes.get(mesh_h).expect("bolt mesh present");
            let Some(VertexAttributeValues::Float32x3(pos)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("missing bolt positions");
            };
            assert!(
                pos.iter().flatten().all(|v| v.is_finite()),
                "lightning bolt vertices must be finite"
            );
            assert!(
                pos.iter().any(|p| p != &pos[0]),
                "a visible batch must hold a bolt with some length"
            );
            let mat = soft_mats.get(mat_h).expect("bolt material present");
            assert_eq!(
                mat.extension.use_hue_ramp, 1,
                "Force Lightning bolt material must enable hue ramp"
            );
            assert_eq!(
                mat.extension.is_additive, 1,
                "Force Lightning bolt material must use additive blend"
            );
        }
    }

    // Check caster loop sound event & SoundBanks Repeat::Forever.
    let fl_sounds: Vec<String> = app
        .world()
        .resource::<FxSoundQueue>()
        .0
        .iter()
        .map(|s| s.start_event.clone())
        .collect();
    assert!(
        fl_sounds.iter().any(
            |e| e.eq_ignore_ascii_case("Play_ability_sithinquisitor_forcelightning_casterloop")
        ),
        "expected Force Lightning caster loop sound in FxSoundQueue, got {fl_sounds:?}"
    );
    assert!(
        has_repeat_forever(
            &env.sound_banks,
            "Play_ability_sithinquisitor_forcelightning_casterloop"
        ),
        "Force Lightning caster loop must resolve Repeat::Forever"
    );
    assert!(
        fl_sounds.iter().any(
            |e| e.eq_ignore_ascii_case("Play_ability_sithinquisitor_forcelightning_targetloop")
        ),
        "expected Force Lightning target loop sound in FxSoundQueue, got {fl_sounds:?}"
    );
    assert!(
        has_repeat_forever(
            &env.sound_banks,
            "Play_ability_sithinquisitor_forcelightning_targetloop"
        ),
        "Force Lightning target loop must resolve Repeat::Forever"
    );

    // Stop Force Lightning and verify channel_end runs + stop event posts.
    app.world_mut()
        .resource_mut::<FxStops>()
        .0
        .push((caster_id, Some(fl_id)));
    caster_action_finished(caster_id, true);
    for _ in 0..8 {
        step_app(&mut app, 1.0 / 60.0);
    }
    let stop_events: Vec<String> = app
        .world()
        .resource::<FxSoundQueue>()
        .0
        .iter()
        .filter(|s| !s.stop_event.is_empty() && s.start_event.is_empty())
        .map(|s| s.stop_event.clone())
        .collect();
    assert!(
        stop_events.iter().any(
            |e| e.eq_ignore_ascii_case("Stop_ability_sithinquisitor_forcelightning_casterloop")
        ),
        "expected Stop_ability_sithinquisitor_forcelightning_casterloop on end, got {stop_events:?}"
    );

    // Step 2: Run Chain Lightning through the compiled pipeline as well.
    let caster_cl = EntityId(4010);
    let target_cl = EntityId(4011);
    spawn_actor(&mut app, caster_cl, Vec3::new(0.0, 1.0, 20.0));
    spawn_actor(&mut app, target_cl, Vec3::new(0.0, 1.0, 28.0));
    caster_action_started(caster_cl, cl_id);
    {
        let mut cues = app.world_mut().resource_mut::<FxCues>();
        cues.0.push(FxCue {
            caster: caster_cl,
            target: Some(target_cl),
            ability: cl_id,
            on_hit: false,
            ground_pos: None,
            result: None,
            part: HitPart::Whole,
            blow: None,
        });
        cues.0.push(FxCue {
            caster: caster_cl,
            target: Some(target_cl),
            ability: cl_id,
            on_hit: true,
            ground_pos: None,
            result: Some(1),
            part: HitPart::Whole,
            blow: None,
        });
    }
    push_body_notes(caster_cl, &[0, 12, 18, 49, 64]);
    for _ in 0..16 {
        step_app(&mut app, 1.0 / 60.0);
    }
    let cl_visible_beams = drawn_bolts(app.world_mut()).len();
    assert!(
        cl_visible_beams >= 2,
        "expected visible Chain Lightning bolts, got {cl_visible_beams}"
    );

    eprintln!(
        "[trace 4] Lightning: force_lightning bolts={visible_bolts}, sounds={fl_sounds:?}, stop_events={stop_events:?}, chain_lightning_visible_bolts={cl_visible_beams}"
    );

    set_ability_scripts(fl_id, Vec::new());
    set_ability_scripts(cl_id, Vec::new());
}

// ---------------------------------------------------------------------------
// Trace 5: Creature ability (Driven::ask Role::Attack fallback + FX/sound phase)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_5_creature_ability_fallback_and_fx() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();

    let clip_names = cached_clip_names(&env.install);
    let creature_set: Arc<AnimationSet> = Arc::new(
        body_type_set(&env.install, clip_names, "acklay")
            .expect("build live acklay creature AnimationSet"),
    );
    let creature_table = creature_set.actions.as_deref().cloned().unwrap_or_default();

    // Find a live creature NPC (acklay or beast) and/or a live ability from PrototypeCatalog
    // that lacks a clip matching the creature's AnimationSet and has no arena_role.
    let source = InstallSource {
        install: &env.install,
        catalog: &env.catalog,
    };
    let creature_npc_name = env
        .catalog
        .names_starting_with("npc.")
        .into_iter()
        .find(|n| {
            let l = n.to_ascii_lowercase();
            l.contains("acklay") && !l.contains("placeable")
        });
    let mut chosen_abl_name = swtor_combat_data::arsenal::NPC_MELEE_BASIC.to_string();
    if let Some(npc_name) = creature_npc_name.as_deref()
        && let Ok(npc_fields) = env.catalog.fields_by_name(&env.install, npc_name)
        && let Ok(packages) =
            swtor_combat_data::loadout::npc_packages(&source, &npc_fields, &mut Vec::new())
    {
        let packages: Vec<_> = packages.into_iter().map(|(_, fields)| fields).collect();
        let (abilities, _) = swtor_combat_data::loadout::read_packages(&source, &packages);
        for (a, _) in abilities {
            if !a.scripts.is_empty() {
                chosen_abl_name = a.name;
                break;
            }
        }
    }

    let abl_id = ability_id(&chosen_abl_name);
    let plans = load_ability_plans(env, &creature_table, &chosen_abl_name, "Unarmed");
    assert!(
        !plans.is_empty(),
        "expected appearance script plans for live creature ability {chosen_abl_name}"
    );
    // Confirm the ability's script actions do not resolve to an explicit clip on the creature.
    let mut bank = ClipBank::default();
    let folder_clips = bank.folder_clips(&env.install, &creature_set.folder);
    let has_direct_clip = plans.iter().any(|p| {
        p.action_clips
            .iter()
            .flatten()
            .any(|c| folder_clips.contains(&c.clip))
    });
    assert!(
        !has_direct_clip,
        "expected {chosen_abl_name} to lack a direct clip in {} for fallback test",
        creature_set.folder
    );

    // Check which sound/FX triggers exist on the ability's scripts.
    let has_hit_scripts = plans.iter().any(|p| p.start == Start::Hit);
    set_ability_scripts(abl_id, plans);

    let mut app = build_fx_app(env.install.clone());
    spawn_camera(&mut app, Vec3::new(0.0, 2.0, 6.0));
    let creature_id = EntityId(5001);
    let target_id = EntityId(5002);
    spawn_actor(&mut app, creature_id, Vec3::ZERO);
    spawn_actor(&mut app, target_id, Vec3::new(0.0, 0.0, 2.5));

    let mut driven = Driven::new(
        &mut bank,
        &env.install,
        &creature_set,
        Weapon::Unarmed,
        5001,
    );
    assert!(
        driven.sets().creature,
        "acklay AnimationSet must be classified as creature"
    );
    let attack_clip_expected = driven
        .sets()
        .clip(
            swtor_world::clipset::Stance::Combat(Weapon::Unarmed),
            Role::Attack,
        )
        .expect("acklay has Role::Attack clip")
        .to_string();

    // Queue the FX cue and step once so scripts push their ScriptActions onto Driven.
    app.world_mut().resource_mut::<FxCues>().0.push(FxCue {
        caster: creature_id,
        target: Some(target_id),
        ability: abl_id,
        on_hit: has_hit_scripts,
        ground_pos: None,
        result: Some(1),
        part: HitPart::Whole,
        blow: None,
    });
    step_app(&mut app, 1.0 / 60.0);

    // Drain any ScriptActions pushed by step_scripts into Driven and execute Ask::Ability.
    for sa in viewer_bodies::driven::take_script_actions() {
        if sa.who == creature_id {
            driven.script_actions.push(sa);
        }
    }
    driven.ask(Ask::Ability(abl_id), &mut bank, &env.install, &creature_set);
    assert!(
        driven.ability_clip.is_some(),
        "creature ability {chosen_abl_name} must fall back to Role::Attack and select a clip"
    );
    let chosen_clip = driven.ability_clip.as_deref().unwrap().to_string();
    assert!(
        chosen_clip.starts_with(
            attack_clip_expected.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_')
        ),
        "expected Role::Attack family around {attack_clip_expected}, got {chosen_clip}"
    );
    assert!(
        caster_action_playing(creature_id),
        "Driven::ask must mark caster_action_playing for {chosen_abl_name}"
    );

    // Step Driven to advance animation and emit clip/script note events.
    let motion = swtor_physics::driver::Motion::default();
    let mut anim_started = false;
    for _ in 0..8 {
        driven.step(
            1.0 / 60.0,
            motion,
            None,
            &mut bank,
            &env.install,
            &creature_set,
        );
        if driven
            .pose
            .as_ref()
            .is_some_and(|p| p.full.is_some() || p.upper.is_some())
        {
            anim_started = true;
        }
        push_body_notes(creature_id, &[0, 12, 18, 64, 65]);
        step_app(&mut app, 1.0 / 60.0);
    }
    assert!(
        anim_started,
        "Driven::step must drive an active attack pose"
    );

    let inst_count = {
        let world = app.world_mut();
        world.query::<&FxInstance>().iter(world).count()
    };
    let fx_sounds: Vec<String> = app
        .world()
        .resource::<FxSoundQueue>()
        .0
        .iter()
        .map(|s| s.start_event.clone())
        .collect();
    assert!(
        inst_count > 0 || !fx_sounds.is_empty(),
        "expected creature ability {chosen_abl_name} to resolve FX ({inst_count}) or sound ({fx_sounds:?})"
    );
    if let Some(first_sound) = fx_sounds.first() {
        assert!(
            has_any_sound_layer(&env.sound_banks, first_sound),
            "expected sound event {first_sound} to resolve in SoundBanks"
        );
    }

    eprintln!(
        "[trace 5] Creature ability: npc={creature_npc_name:?}, ability={chosen_abl_name}, clip={chosen_clip} (fallback from {attack_clip_expected}), fx_instances={inst_count}, sounds={fx_sounds:?}"
    );

    caster_action_finished(creature_id, true);
    set_ability_scripts(abl_id, Vec::new());
}

#[test]
#[ignore = "needs the SWTOR install"]
fn trace_6_humanoid_roll_dodge_clips() {
    let _guard = TEST_SERIAL.lock().unwrap();
    let env = live_env();
    let mut bank = ClipBank::default();
    let clips = bank.folder_clips(&env.install, "bfnnew");
    let matching: Vec<&String> = clips
        .iter()
        .filter(|c| {
            let l = c.to_ascii_lowercase();
            l.contains("roll")
                || l.contains("scamper")
                || l.contains("exfiltrate")
                || l.contains("tumble")
                || l.contains("dive")
                || l.contains("evade")
                || l.contains("dodge")
                || l.starts_with("ev_")
        })
        .collect();
    eprintln!(
        "[trace 6] bfnnew roll/dodge matching clips ({}): {:?}",
        matching.len(),
        matching
    );
    for w in Weapon::ALL {
        for dir in [
            viewer_bodies::action_anim::RollDir::Forward,
            viewer_bodies::action_anim::RollDir::Back,
            viewer_bodies::action_anim::RollDir::Left,
            viewer_bodies::action_anim::RollDir::Right,
        ] {
            let picked = viewer_bodies::action_anim::find_dodge_clip(&clips, w, dir)
                .expect("expected live dive-roll clip");
            assert!(
                picked.contains("dive_roll"),
                "expected dive_roll clip for {w:?}/{dir:?}, got {picked}"
            );
        }
    }
    let set =
        body_type_set(&env.install, cached_clip_names(&env.install), "bfnnew").expect("bfnnew set");
    for w in Weapon::ALL {
        let picked = viewer_bodies::action_anim::find_dodge_clip(
            &clips,
            w,
            viewer_bodies::action_anim::RollDir::Forward,
        )
        .unwrap();
        let loaded = bank.clip(&env.install, "bfnnew", &set.skeleton, &picked);
        assert!(loaded.is_some(), "failed to load {picked} from .tor");
    }
}

#[test]
#[ignore = "needs the SWTOR install"]
fn trace_7_blaster_combat_pipeline() {
    let _guard = TEST_SERIAL.lock().unwrap();
    let env = live_env();

    // Verify audio_weapon_ranged_fireright_normal.fxspec Wwise sound name in live .tor
    let audio_fx_path = "audio_weapon_ranged_fireright_normal";
    if let Some(resolved) =
        swtor_combat_data::fx::resolve_with_params(&env.install, audio_fx_path, false, &[])
    {
        eprintln!(
            "[trace 7] audio_weapon_ranged_fireright_normal sounds: {:?}",
            resolved
                .sounds
                .iter()
                .map(|s| &s.audio_start_event)
                .collect::<Vec<_>>()
        );
    }

    let set =
        body_type_set(&env.install, cached_clip_names(&env.install), "bfnnew").expect("bfnnew set");
    let mut bank = ClipBank::default();

    // 1. Verify multi-event RIGHT_WEAPON_FIRE extraction and crisp AAM flags/blends
    let mut drv = Driven::new(&mut bank, &env.install, &set, Weapon::DualPistol, 1);
    drv.ask(Ask::Fight, &mut bank, &env.install, &set);

    let rapid_entry = env
        .humanoid_table
        .find("RangeFireRapid", Some("pistol"))
        .expect("RangeFireRapid in am_humanoid.xml");
    assert!(
        !rapid_entry.full_body,
        "RangeFireRapid must not be fullBody"
    );
    assert!(!rapid_entry.locked, "RangeFireRapid must not be locked");
    eprintln!(
        "[trace 7] RangeFireRapid: full_body={}, locked={}, blend_in={:?}, blend_out={:?}",
        rapid_entry.full_body, rapid_entry.locked, rapid_entry.blend_in, rapid_entry.blend_out
    );

    let cb_pistol_fire_3 = bank
        .clip(&env.install, "bfnnew", &set.skeleton, "cb_pistol_fire_3")
        .expect("cb_pistol_fire_3 clip");
    // Each numbered pistol shot is an attack of its own with its own shots.
    for (clip, shots) in [
        ("cb_pistol_fire_1", 1),
        ("cb_pistol_fire_2", 2),
        ("cb_pistol_fire_3", 5),
        ("cb_pistol_fire_4", 9),
        ("cb_pistol_fire_5", 7),
        ("cb_rifle_fire_1", 1),
        // This body's clip fires 11 shots, and the male one fires 9.
        ("cb_2pistol_fire_3", 11),
    ] {
        let loaded = bank
            .clip(&env.install, "bfnnew", &set.skeleton, clip)
            .unwrap_or_else(|| panic!("{clip} clip"));
        eprintln!("[trace 7] {clip} fires {:?}", loaded.fires);
        assert_eq!(loaded.fires.len(), shots, "{clip}: {:?}", loaded.fires);
    }
    eprintln!(
        "[trace 7] Flurry of Bolts clip=cb_pistol_fire_3 fires({}): {:?}",
        cb_pistol_fire_3.fires.len(),
        cb_pistol_fire_3.fires
    );

    // Flurry of Bolts plays the clip its network picks, every time.
    let mut shooter = Driven::new(&mut bank, &env.install, &set, Weapon::Pistol, 1);
    shooter.ask(Ask::Fight, &mut bank, &env.install, &set);
    let flurry = ability_id("abl.smuggler.flurry_of_bolts_optimize");
    for _ in 0..8 {
        shooter
            .script_actions
            .push(viewer_bodies::driven::ScriptAction {
                who: EntityId(1),
                ability: flurry,
                action: "RangeFireRapid".to_string(),
                choices: Vec::new(),
            });
        shooter.ask(Ask::Ability(flurry), &mut bank, &env.install, &set);
        assert_eq!(shooter.ability_clip.as_deref(), Some("cb_pistol_fire_3"));
        assert_eq!(shooter.fires.len(), 5);
    }

    // 2. Verify upper-body crossfade + non-locked movement across consecutive shots
    let mut app = build_fx_app(env.install.clone());
    app.init_resource::<Assets<viewer_fx::blaster::BlasterBoltMaterial>>();

    let caster_id = EntityId(701);
    let target_id = EntityId(702);
    let muzzle_pos = Vec3::new(0.45, 1.35, 0.85);
    let target_pos = Vec3::new(0.0, 1.1, 18.0);

    let muzzle_ent = app
        .world_mut()
        .spawn(GlobalTransform::from(Transform::from_translation(
            muzzle_pos,
        )))
        .id();
    let caster_ent = app
        .world_mut()
        .spawn((
            FxId(caster_id),
            GlobalTransform::from(Transform::from_translation(Vec3::ZERO)),
            Transform::default(),
            Visibility::Visible,
        ))
        .id();
    let _target_ent = app
        .world_mut()
        .spawn((
            FxId(target_id),
            GlobalTransform::from(Transform::from_translation(target_pos)),
            Transform::default(),
            Visibility::Visible,
        ))
        .id();

    // Verify 4 representative blaster abilities through live ability -> EPP -> FxPlugin -> BlasterBatchSystem
    let find_abl = |prefixes: &[&str], needle: &str| -> String {
        for p in prefixes {
            if let Some(hit) = env
                .catalog
                .names_starting_with(p)
                .into_iter()
                .find(|n| n.to_ascii_lowercase().contains(needle))
            {
                return hit;
            }
        }
        panic!("ability containing {needle:?} not found under {prefixes:?}");
    };
    let abilities = [
        (
            find_abl(&["abl.flurry.", "abl.smuggler."], "flurry_of_bolts"),
            "pistol",
        ),
        (find_abl(&["abl.trooper."], "hammer_shot"), "rifle"),
        (find_abl(&["abl.smuggler."], "charged_burst"), "pistol"),
        (
            find_abl(&["abl.trooper.", "abl.bounty_hunter."], "full_auto"),
            "rifle",
        ),
    ];

    for (idx, (abl_fqn, weapon_str)) in abilities.iter().enumerate() {
        let abl = ability_id(abl_fqn);
        let plans = load_ability_plans(env, &env.humanoid_table, abl_fqn, weapon_str);
        assert!(!plans.is_empty(), "expected live ScriptPlans for {abl_fqn}");
        let launches_epp = plans.iter().any(|p| {
            p.start == Start::Use
                && p.script
                    .effects
                    .iter()
                    .any(|e| e.projectile_speed.is_some() || e.projectile_constant_time.is_some())
        });
        set_ability_scripts(abl, plans);
        assert_eq!(
            viewer_bodies::fx::ability_launches_projectile(abl),
            launches_epp
        );

        let mut blaster_sys = BlasterBatchSystem::default();
        let mut oracle = ProjectileOracle::default();

        if !launches_epp {
            // Non-EPP-projectile path: delayed bolt registers with Oracle on launch and uses fx_muzzle
            blaster_sys.fire_bolt(
                viewer_fx::blaster::DEFAULT_BLASTER_CONFIG_ID,
                Some(muzzle_ent),
                Vec3::new(0.0, 1.4, 0.6),
                target_pos,
                0.05,
                Some(40.0),
                Some((caster_id, Some(target_id), abl, 1.5)),
                Some(&mut oracle),
            );
            assert!(blaster_sys.has_active_for(caster_id, target_id, abl));
        }

        // Spawn live FxCue + push OnAnimationNote (RIGHT_WEAPON_FIRE = 7)
        app.world_mut().resource_mut::<FxCues>().0.push(FxCue {
            caster: caster_id,
            target: Some(target_id),
            ability: abl,
            on_hit: false,
            ground_pos: None,
            result: None,
            part: HitPart::Whole,
            blow: None,
        });
        caster_action_started(caster_id, abl);
        push_body_notes(caster_id, &[fmt_swtor::aam::RIGHT_WEAPON_FIRE]);

        for _ in 0..4 {
            step_app(&mut app, 1.0 / 60.0);
        }

        // Verify OnAnimationNote delivery to live FxInstance
        let mut note_delivered = 0usize;
        {
            let mut q = app.world_mut().query::<&mut FxInstance>();
            for mut inst in q.iter_mut(app.world_mut()) {
                if inst.caster_id() == caster_id {
                    inst.push_animation_note("right_weapon_fire");
                    note_delivered += 1;
                }
            }
        }
        let oracle_active = app
            .world()
            .resource::<ProjectileOracle>()
            .has_active_for(caster_id, target_id, abl);
        let fx_sounds: Vec<String> = app
            .world()
            .resource::<FxSoundQueue>()
            .0
            .iter()
            .map(|s| s.start_event.clone())
            .collect();

        eprintln!(
            "[trace 7.{idx}] {abl_fqn} ({weapon_str}): epp_projectile={launches_epp}, oracle_active={oracle_active}, fx_note_targets={note_delivered}, sounds={fx_sounds:?}"
        );
        if abl_fqn.contains("charged_burst") {
            assert!(
                viewer_bodies::fx::ability_has_weapon_fire_sound(abl),
                "the script of the hit plays the sounds of charged_burst's shots"
            );
        } else if abl_fqn.contains("full_auto") {
            assert!(
                viewer_bodies::fx::ability_has_weapon_fire_sound(abl),
                "full_auto has weapon-fire audio in .epp"
            );
        }
        assert!(
            swtor_combat_data::combat_audio::clip_event_sound(
                fmt_swtor::aam::RIGHT_WEAPON_FIRE,
                Weapon::Pistol
            )
            .is_some()
        );
        if launches_epp {
            assert!(
                oracle_active || note_delivered > 0,
                "{abl_fqn} should launch projectile in Oracle or spawn FX instances"
            );
        }

        caster_action_finished(caster_id, true);
        set_ability_scripts(abl, Vec::new());
    }
    let _ = caster_ent;
}

/// A saber shown lit from the start has its whole blade within a few frames,
/// and its white core and its glow sort from the same point wherever the
/// saber is in the world, so the core is always drawn last.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_8_saber_lit_at_once_and_core_over_glow() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let blade_after = |at_once: bool, frames: usize| -> (f32, Vec<Vec3>) {
        let mut app = build_fx_app(env.install.clone());
        let at = Vec3::new(210.0, -9.0, 45.0);
        spawn_camera(&mut app, at + Vec3::new(3.0, 1.5, 4.0));
        let who = EntityId(2101);
        let body = spawn_actor(&mut app, who, at);
        app.world_mut()
            .entity_mut(body)
            .insert(Transform::from_translation(at).with_rotation(Quat::from_rotation_x(1.2)));
        let anchor = app
            .world_mut()
            .spawn((
                Transform::IDENTITY,
                GlobalTransform::default(),
                Visibility::Visible,
                ChildOf(body),
            ))
            .id();
        step_app(&mut app, 1.0 / 60.0);
        spawn_weapon_fx(
            &mut app.world_mut().commands(),
            &env.install,
            hue_table(&env.install),
            "all_lightsaber_dynamic",
            Some("RED"),
            &viewer_bodies::weapon_on_params(at_once, "RIGHT"),
            who,
            anchor,
        )
        .expect("the saber's effect");
        app.world_mut().flush();
        for _ in 0..frames {
            step_app(&mut app, 1.0 / 60.0);
        }
        let xf = *app.world().get::<GlobalTransform>(anchor).unwrap();
        let axis = xf.rotation() * Vec3::Y;
        let mut reach = 0.0f32;
        let mut centres = Vec::new();
        for drawn in drawn_fx(app.world_mut()) {
            let far = drawn
                .points
                .iter()
                .map(|p| (*p - xf.translation()).dot(axis))
                .fold(0.0, f32::max);
            reach = reach.max(far);
            // The hilt's small flare is not part of the blade.
            if far > 0.3 {
                centres.push(drawn.sort_point);
            }
        }
        (reach, centres)
    };
    let (full, centres) = blade_after(true, 30);
    let (early, _) = blade_after(true, 4);
    let (igniting, _) = blade_after(false, 4);
    eprintln!(
        "[trace 8] blade {full:.2} m; lit at once {early:.2} m and igniting {igniting:.2} m after 4 frames; centres {centres:?}"
    );
    assert!(full > 0.6);
    assert!(
        early > full * 0.9,
        "the blade is not whole at once: {early} of {full}"
    );
    assert!(igniting < full * 0.9, "the ignition is skipped");
    assert!(centres.len() >= 2, "core and glow");
    for c in &centres {
        assert!(
            c.distance(centres[0]) < 0.02,
            "core and glow sort apart: {centres:?}"
        );
    }
}

/// Two swung sabers of one colour, metres apart, each draw their glow, then
/// their smear, then their white core, from every side.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_9_smear_sorts_between_glow_and_core() {
    use viewer_bodies::driven::WeaponFxAnchor;
    use viewer_fx::saber_smear::{SaberSmears, smear_blades};
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let mut app = build_fx_app(env.install.clone());
    app.init_resource::<viewer_fx::fx::FxBillboardBatchPool>()
        .init_resource::<SaberSmears>()
        .add_systems(PostUpdate, smear_blades.after(TransformSystems::Propagate));
    let places = [Vec3::new(210.0, -9.0, 45.0), Vec3::new(214.0, -9.0, 48.0)];
    spawn_camera(&mut app, places[0] + Vec3::new(3.0, 1.5, 4.0));
    let mut anchors = Vec::new();
    for (i, at) in places.into_iter().enumerate() {
        let who = EntityId(2201 + i as u32);
        let body = spawn_actor(&mut app, who, at);
        let mut blade = WeaponFxAnchor::new(
            "all_lightsaber_dynamic".into(),
            Some("RED".into()),
            "red".into(),
            "RIGHT",
        );
        blade.lit = true;
        let anchor = app
            .world_mut()
            .spawn((
                blade,
                Transform::IDENTITY,
                GlobalTransform::default(),
                Visibility::Visible,
                InheritedVisibility::VISIBLE,
                ChildOf(body),
            ))
            .id();
        step_app(&mut app, 1.0 / 60.0);
        spawn_weapon_fx(
            &mut app.world_mut().commands(),
            &env.install,
            hue_table(&env.install),
            "all_lightsaber_dynamic",
            Some("RED"),
            &viewer_bodies::weapon_on_params(true, "RIGHT"),
            who,
            anchor,
        )
        .expect("the saber's effect");
        anchors.push(anchor);
    }
    app.world_mut().flush();
    let mut checked = 0;
    for frame in 0..60 {
        for (i, anchor) in anchors.iter().enumerate() {
            let turn = Quat::from_rotation_x(0.6 + i as f32)
                * Quat::from_rotation_z(20.0 * frame as f32 / 60.0);
            app.world_mut()
                .get_mut::<Transform>(*anchor)
                .unwrap()
                .rotation = turn;
        }
        step_app(&mut app, 1.0 / 60.0);
        if frame < 40 {
            continue;
        }
        let blades: Vec<GlobalTransform> = anchors
            .iter()
            .map(|a| *app.world().get::<GlobalTransform>(*a).unwrap())
            .collect();
        let world = app.world_mut();
        let mut q = world.query::<(
            &Mesh3d,
            &Visibility,
            Option<&MeshMaterial3d<SoftParticleMaterial>>,
            Option<&MeshMaterial3d<SmearMaterial>>,
            Option<&Name>,
            &GlobalTransform,
        )>();
        let meshes = world.resource::<Assets<Mesh>>();
        let soft = world.resource::<Assets<SoftParticleMaterial>>();
        let fans = world.resource::<Assets<SmearMaterial>>();
        for xf in &blades {
            let mid = xf.transform_point(Vec3::Y * 0.5);
            let (mut under, mut smear, mut over) = (Vec::new(), Vec::new(), Vec::new());
            for (mesh, vis, soft_mat, fan_mat, name, place) in q.iter(world) {
                if *vis != Visibility::Visible {
                    continue;
                }
                let Some(mesh) = meshes.get(&mesh.0) else {
                    continue;
                };
                let Some(b) = bevy::camera::primitives::MeshAabb::compute_aabb(mesh) else {
                    continue;
                };
                // A particle's quads are in its material, and its place is
                // where they are sorted from.
                let centre = place.transform_point(b.center.into());
                if centre.distance(mid) > 0.3 {
                    continue;
                }
                if name.is_some_and(|n| n.as_str() == "lightsaber smear") {
                    let bias = fans.get(&fan_mat.unwrap().0).unwrap().base.depth_bias;
                    smear.push((centre, bias));
                } else if let Some(m) = soft_mat {
                    let bias = soft.get(&m.0).unwrap().base.depth_bias;
                    if bias < 0.0 { &mut under } else { &mut over }.push((centre, bias));
                }
            }
            if frame == 40 {
                eprintln!(
                    "[trace 9] blade middle {mid:?}\n  glow {under:?}\n  smear {smear:?}\n  core {over:?}"
                );
            }
            assert_eq!(smear.len(), 1, "one fan for each blade");
            assert!(!under.is_empty() && !over.is_empty(), "{under:?} {over:?}");
            for i in 0..64 {
                // The ways a camera can look, spread over a sphere.
                let y = 1.0 - (i as f32 + 0.5) / 32.0;
                let round = i as f32 * 2.399_963;
                let look =
                    Vec3::new(round.cos(), 0.0, round.sin()) * (1.0 - y * y).sqrt() + Vec3::Y * y;
                let key = |(c, bias): &(Vec3, f32)| (*c - mid).dot(look) + bias;
                let fan = key(&smear[0]);
                assert!(under.iter().all(|g| key(g) < fan), "glow over the smear");
                assert!(over.iter().all(|c| key(c) > fan), "smear over the core");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 40);
}

/// Special lightsabers, from their row in the weapon table to what is drawn.
/// Each blade has its own effect's planes once, the round blade stands for
/// them, and the smear is drawn between its glow and its core.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_12_special_sabers_draw_each_blade_once() {
    use viewer_bodies::driven::{WeaponFxAnchor, is_lightsaber};
    use viewer_bodies::{OutfitAssets, attach_outfit};
    use viewer_fx::fx::{BladeQuad, RoundBlades, SaberBladeMaterial, round_blades};
    use viewer_fx::saber_smear::{SaberSmears, smear_blades};
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let set = Arc::new(
        body_type_set(&env.install, cached_clip_names(&env.install), "bfnnew").expect("bfnnew set"),
    );
    // `OPENHERO_TRACE_SABER` picks one, so they can run side by side.
    let only = std::env::var("OPENHERO_TRACE_SABER").ok();
    // The row's name, and how many main blades the weapon has.
    for (row, blades) in [
        ("bad_saber", 1),
        ("saber_unstable_a01", 1),
        ("saber_unstable_vented_a01_v01", 1),
        ("saber_mtx06_a01", 1),
        ("dualsaber_unstable_a01", 2),
        ("dualsaber_mtx06_a01_v01", 2),
        ("custom.pvp.season11.dualsaber_high42_a01", 2),
    ] {
        if only.as_deref().is_some_and(|name| name != row) {
            continue;
        }
        let entry = env.catalog.weapon_row(&env.install, row).expect(row);
        let spec = entry.fx_spec.clone().expect("an effect");
        let raw = entry.model.clone().expect("a model").replace('\\', "/");
        let model = format!("/resources/{}", raw.trim_start_matches('/'));
        assert!(is_lightsaber(Some(&model), &spec), "{row}");

        let mut app = build_fx_app(env.install.clone());
        app.init_resource::<SaberSmears>()
            .init_resource::<RoundBlades>()
            .init_resource::<Assets<SaberBladeMaterial>>()
            .add_systems(
                PostUpdate,
                (round_blades, smear_blades)
                    .chain()
                    .after(step_particle_systems),
            );
        let option = |app: &mut App, on: bool| {
            app.world_mut().resource_mut::<RoundBlades>().without_game = on;
        };
        option(&mut app, true);
        let at = Vec3::new(210.0, -9.0, 45.0);
        spawn_camera(&mut app, at + Vec3::new(3.0, 1.5, 4.0));
        let who = EntityId(2301);
        let body = spawn_actor(&mut app, who, at);
        let mut library = viewer::materials::Library::default();
        let part = {
            let world = app.world_mut();
            world.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
                world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                    let mut images = world.resource_mut::<Assets<Image>>();
                    weapon_assets(
                        &env.install,
                        &model,
                        "mainhand",
                        Some((spec.as_str(), Some("RED"), "red")),
                        &mut library,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                    .expect("the weapon's model")
                })
            })
        };
        let outfit = OutfitAssets {
            parts: vec![part],
            notes: Vec::new(),
            cloth: Vec::new(),
            cloth_inverse_binds: Vec::new(),
        };
        attach_outfit(
            &mut app.world_mut().commands(),
            &set,
            body,
            outfit,
            false,
            ("bfnnew", None),
        );
        app.world_mut().flush();
        step_app(&mut app, 1.0 / 60.0);
        let world = app.world_mut();
        let anchors: Vec<(Entity, WeaponFxAnchor)> = world
            .query::<(Entity, &WeaponFxAnchor)>()
            .iter(world)
            .map(|(e, a)| (e, a.clone()))
            .collect();
        for (entity, anchor) in &anchors {
            let fx = spawn_weapon_fx(
                &mut app.world_mut().commands(),
                &env.install,
                hue_table(&env.install),
                &anchor.fx_spec,
                Some("RED"),
                &viewer_bodies::weapon_on_params(true, "RIGHT"),
                who,
                *entity,
            )
            .expect("the saber's effect");
            app.world_mut().flush();
            app.world_mut().entity_mut(fx).insert(anchor.points.clone());
            app.world_mut()
                .entity_mut(*entity)
                .insert(InheritedVisibility::VISIBLE);
            let mut anchor = app.world_mut().get_mut::<WeaponFxAnchor>(*entity).unwrap();
            anchor.active_fx = Some(fx);
            anchor.lit = true;
        }
        assert_eq!(
            anchors.iter().filter(|(_, a)| a.saber).count(),
            blades,
            "{row}: main blades"
        );
        // The turn is across the blade.
        let way = {
            let (main, _) = anchors.iter().find(|(_, a)| a.saber).unwrap();
            app.world().get::<GlobalTransform>(*main).unwrap().up()
        };
        let across = way.any_orthonormal_vector();
        let swing = |app: &mut App, frame: usize| {
            app.world_mut().get_mut::<Transform>(body).unwrap().rotation =
                Quat::from_axis_angle(across, 20.0 * frame as f32 / 60.0);
            step_app(app, 1.0 / 60.0);
        };
        for frame in 0..60 {
            swing(&mut app, frame);
        }

        let quads_of = |app: &App, fx: Entity| -> Vec<(Entity, BladeQuad, i32)> {
            let world = app.world();
            let inst = world.get::<FxInstance>(fx).expect("a live effect");
            inst.owned_entities()
                .iter()
                .filter_map(|e| {
                    let (quad, order) = world.get::<FxParticleSystem>(*e)?.blade_quad()?;
                    Some((*e, quad, order))
                })
                .collect()
        };
        let mut planes = Vec::new();
        let mut wanted = Vec::new();
        for (entity, _) in &anchors {
            let anchor = app.world().get::<WeaponFxAnchor>(*entity).unwrap();
            let quads = quads_of(&app, anchor.active_fx.unwrap());
            eprintln!("[trace 12] {row} at {}:", anchor.points.own);
            for (_, q, order) in &quads {
                eprintln!(
                    "    order {order}: {:.3?} to {:.3?}, half width {:.3}, turned {:.0}",
                    q.local_base,
                    q.local_tip,
                    q.side.length(),
                    q.side.angle_between(quads[0].1.side).to_degrees(),
                );
            }
            for (i, (_, a, x)) in quads.iter().enumerate() {
                for (_, b, y) in &quads[i + 1..] {
                    let same = x == y
                        && a.base.distance(b.base) < 0.005
                        && a.tip.distance(b.tip) < 0.005
                        && a.side.normalize().cross(b.side.normalize()).length() < 0.05
                        && (a.side.length() - b.side.length()).abs() < 0.005;
                    assert!(
                        !same,
                        "{row}: a plane is drawn twice on {}",
                        anchor.points.own
                    );
                }
            }
            if !anchor.saber {
                continue;
            }
            // Its blade stands on its own point.
            let blade: Vec<_> = quads
                .iter()
                .filter(|(_, q, _)| q.local_tip.y - q.local_base.y > 0.8)
                .collect();
            assert!(blade.len() >= 4, "{row}: a glow and a core");
            for (_, q, _) in &blade {
                assert!(
                    Vec2::new(q.local_base.x, q.local_base.z).length() < 0.03,
                    "{row}: {q:?}"
                );
            }
            planes.extend(blade.iter().map(|(e, ..)| *e));
            let core = blade
                .iter()
                .min_by(|a, b| a.1.side.length().total_cmp(&b.1.side.length()))
                .unwrap();
            let glow = blade
                .iter()
                .max_by(|a, b| a.1.side.length().total_cmp(&b.1.side.length()))
                .unwrap();
            wanted.push((core.1, core.2, glow.1, glow.2));
        }

        // Each plane draws its own quads, which are in its own material.
        let own: std::collections::HashSet<_> = planes
            .iter()
            .map(|e| {
                let material = app.world().get::<MeshMaterial3d<SoftParticleMaterial>>(*e);
                let soft = app.world().resource::<Assets<SoftParticleMaterial>>();
                let look = soft.get(&material.expect("a material").0).expect("kept");
                look.extension.instance_data.as_ref().expect("quads").id()
            })
            .collect();
        assert_eq!(own.len(), planes.len(), "{row}: planes share their quads");

        // The round blades stand for the planes, and give them back.
        let seen = |app: &App, on: bool| {
            for e in &planes {
                let vis = *app.world().get::<Visibility>(*e).unwrap();
                assert_eq!(vis == Visibility::Hidden, on, "{row}: a plane is {vis:?}");
            }
        };
        let layers = app.world().resource::<RoundBlades>().layers;
        eprintln!(
            "[trace 12] {row}: {layers} round layers for {} planes",
            planes.len()
        );
        if layers < blades * 2 {
            for e in &planes {
                let mat = app.world().get::<MeshMaterial3d<SoftParticleMaterial>>(*e);
                let soft = app.world().resource::<Assets<SoftParticleMaterial>>();
                eprintln!(
                    "    {:?}",
                    mat.and_then(|m| soft.get(&m.0)).map(|m| &m.extension)
                );
            }
        }
        assert!(layers >= blades * 2, "{row}: {layers} layers");
        seen(&app, true);
        option(&mut app, false);
        swing(&mut app, 60);
        assert_eq!(app.world().resource::<RoundBlades>().layers, 0);
        seen(&app, false);

        for (entity, _) in &anchors {
            let anchor = app.world().get::<WeaponFxAnchor>(*entity).unwrap();
            let orders: Vec<i32> = quads_of(&app, anchor.active_fx.unwrap())
                .iter()
                .map(|(.., order)| *order)
                .collect();
            let way = app.world().get::<GlobalTransform>(*entity).unwrap().up();
            eprintln!(
                "[trace 12] {row} at {}: {:.2} across the turn, planes {orders:?}, fastest {}",
                anchor.points.own,
                way.dot(across).abs(),
                app.world().resource::<SaberSmears>().fastest
            );
        }
        // Each smear is at its blade's middle, between the glow and the core.
        let world = app.world_mut();
        let mut q = world.query::<(&Name, &Visibility, &Mesh3d, &MeshMaterial3d<SmearMaterial>)>();
        let meshes = world.resource::<Assets<Mesh>>();
        let fans = world.resource::<Assets<SmearMaterial>>();
        let smears: Vec<(Vec3, f32)> = q
            .iter(world)
            .filter(|(n, v, ..)| n.as_str() == "lightsaber smear" && **v == Visibility::Visible)
            .map(|(_, _, mesh, mat)| {
                let mesh = meshes.get(&mesh.0).unwrap();
                let b = bevy::camera::primitives::MeshAabb::compute_aabb(mesh).unwrap();
                (b.center.into(), fans.get(&mat.0).unwrap().base.depth_bias)
            })
            .collect();
        assert_eq!(smears.len(), blades, "{row}: a fan for each blade");
        let mut biases: Vec<(f32, f32)> = Vec::new();
        for (core, core_order, glow, glow_order) in wanted {
            let bias = |order: i32| -(order as f32) * 0.05;
            biases.push((bias(glow_order), bias(core_order)));
            assert!(
                (core.base + core.tip).distance(glow.base + glow.tip) < 0.03,
                "{row}: the glow and the core sort from other points"
            );
        }
        for (_, bias) in &smears {
            assert!(
                biases
                    .iter()
                    .any(|(glow, core)| glow < bias && (bias < core || core < glow)),
                "{row}: a smear at {bias} among {biases:?}"
            );
        }
        for (entity, _) in &anchors {
            let anchor = app.world().get::<WeaponFxAnchor>(*entity).unwrap();
            if !anchor.saber {
                continue;
            }
            let (_, q, _) = quads_of(&app, anchor.active_fx.unwrap())
                .into_iter()
                .filter(|(_, q, _)| q.local_tip.y - q.local_base.y > 0.8)
                .min_by(|a, b| a.1.side.length().total_cmp(&b.1.side.length()))
                .unwrap();
            let middle = (q.base + q.tip) * 0.5;
            assert!(
                smears.iter().any(|(at, _)| at.distance(middle) < 0.01),
                "{row}: no smear at {middle}, but {smears:?}"
            );
        }

        // The trail of the game's basic attacks is not drawn over a smear. It
        // is drawn again when the blade has none.
        let trail = swtor_combat_data::fx::resolve(
            &env.install,
            "abilities/all/all_dynamic_standard_saber_trail",
            true,
        )
        .expect("the basic attacks' trail");
        viewer_bodies::fx::spawn_actor_fx_at(&mut app.world_mut().commands(), trail, who, who);
        app.world_mut().flush();
        let trails = |app: &mut App| {
            let world = app.world_mut();
            let alive: usize = world
                .query::<&FxParticleSystem>()
                .iter(world)
                .map(FxParticleSystem::trail_count)
                .sum();
            let shown = world
                .query_filtered::<&Visibility, With<viewer_fx::fx::FxParticleTrail>>()
                .iter(world)
                .filter(|v| **v != Visibility::Hidden)
                .count();
            (alive, shown)
        };
        for frame in 61..70 {
            swing(&mut app, frame);
        }
        let (alive, shown) = trails(&mut app);
        assert!(alive > 0, "{row}: the trail does not run");
        assert_eq!(shown, 0, "{row}: a trail is drawn over the smear");
        for (entity, _) in &anchors {
            app.world_mut()
                .get_mut::<WeaponFxAnchor>(*entity)
                .unwrap()
                .lit = false;
        }
        for frame in 70..74 {
            swing(&mut app, frame);
        }
        let (alive, shown) = trails(&mut app);
        assert!(
            alive > 0 && shown > 0,
            "{row}: {alive} trails, {shown} drawn"
        );
    }
}

/// An item's lightsaber effect comes from its row in the weapon table, and
/// the effect's file is always in the install.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_13_items_name_their_own_saber_effects() {
    let env = live_env();
    let items = swtor_world::designer_catalog::DesignerCatalog::load(&env.install)
        .expect("the item catalog")
        .items;
    let mut sabers: Vec<_> = items
        .values()
        .filter(|i| {
            i.weapon_appearance_spec
                .as_deref()
                .is_some_and(|row| row.contains("saber"))
        })
        .collect();
    // The Arbiter's come first, because a slow disk cuts the list short.
    sabers.sort_by_key(|i| (!i.name.contains("Unstable Arbiter"), i.id));
    let started = std::time::Instant::now();
    let mut effects = std::collections::BTreeMap::<String, usize>::new();
    let (mut read, mut arbiter) = (0, 0);
    for item in &sabers {
        if started.elapsed() > Duration::from_secs(40) {
            break;
        }
        read += 1;
        let (fx, hue, _) =
            swtor_world::appearance::weapon_fx_from_item(&env.install, &env.catalog, item.id, true);
        let fx = fx.expect("a saber always has a blade");
        if item.name.contains("Unstable Arbiter") {
            eprintln!(
                "[trace 13] {} ({:?}): {fx}, {hue:?}",
                item.name, item.weapon_appearance_spec
            );
            assert_ne!(fx, "all_lightsaber_dynamic", "{}", item.name);
            arbiter += 1;
        }
        *effects.entry(fx).or_default() += 1;
    }
    for fx in effects.keys() {
        assert!(
            swtor_combat_data::fx::resolve(&env.install, fx, true).is_some(),
            "{fx} cannot be read"
        );
    }
    eprintln!(
        "[trace 13] {read} of {} sabers read, with {} effects: {effects:?}",
        sabers.len(),
        effects.len()
    );
    assert!(arbiter > 0, "no Unstable Arbiter's saber was found");

    // The two blades of every double hilt come out of opposite ends.
    let models: std::collections::BTreeSet<String> = sabers
        .iter()
        .filter_map(|i| {
            env.catalog
                .weapon_row(&env.install, i.weapon_appearance_spec.as_deref()?)
        })
        .filter_map(|row| Some(row.model.as_deref()?.replace('\\', "/")))
        .map(|path| format!("/resources/{}", path.trim_start_matches('/')))
        .collect();
    let (mut double, mut bent) = (0, Vec::new());
    for path in &models {
        let Some(Ok(bytes)) = env.install.read(path) else {
            continue;
        };
        let Ok(model) = fmt_swtor::gr2::read(&bytes) else {
            continue;
        };
        let [one, two] = ["_01", "_02"].map(|end| viewer_bodies::blade_way(&model, end));
        if one == Vec3::ZERO || two == Vec3::ZERO {
            continue;
        }
        double += 1;
        if one.dot(two) > -0.98 {
            bent.push((path.rsplit('/').next().unwrap(), one.dot(two)));
        }
    }
    eprintln!(
        "[trace 13] {} hilts, {double} of them double, not straight: {bent:?}",
        models.len()
    );
    // Every point of these two hilts, blade and clash, is turned the same way.
    assert!(
        bent.iter().all(|(name, _)| {
            [
                "dualsaber_mtx03_a02_v01.gr2",
                "dualsaber_mtx_tyth_a01_v01.gr2",
            ]
            .contains(name)
        }),
        "{bent:?}"
    );
}

/// The Sith Inquisitor's arrival: the shuttle the film flies in comes to rest
/// level and on the heading of the parked one that takes its place. The marks
/// and the 13.25 degree turn are the film's own (nodes 1017 and 911).
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_9_the_landing_shuttle_rests_as_the_parked_one() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let dir = "Cinematics/location/korriban";
    let ship = |fx: &str, at: Vec3, yaw: f32, seconds: f32| -> (Vec3, Quat) {
        let mut app = build_fx_app(env.install.clone());
        spawn_camera(&mut app, at + Vec3::new(-20.0, 8.0, -10.0));
        let who = EntityId(9001);
        let actor = spawn_actor(&mut app, who, at);
        app.world_mut().entity_mut(actor).insert(
            Transform::from_translation(at).with_rotation(Quat::from_rotation_y(yaw.to_radians())),
        );
        step_app(&mut app, 1.0 / 60.0);
        let spec = swtor_combat_data::fx::resolve(&env.install, &format!("{dir}/{fx}"), false)
            .unwrap_or_else(|| panic!("{fx}"));
        let id = viewer_bodies::fx::spawn_actor_fx(&mut app.world_mut().commands(), spec, who);
        app.world_mut().flush();
        for _ in 0..(seconds * 60.0) as usize {
            step_app(&mut app, 1.0 / 60.0);
        }
        let node = app
            .world()
            .get::<FxInstance>(id)
            .and_then(|i| i.node("geo_zak_dropship_Main"))
            .expect("the ship");
        let (_, turn, pos) = app
            .world()
            .get::<GlobalTransform>(node)
            .unwrap()
            .to_scale_rotation_translation();
        (pos, turn)
    };
    let approach = "inquisitor/cine_inquisitor_kor_intro_shuttle_approach_01";
    let parked = "warrior/cine_warrior_kor_intro_shuttle_approach_01_static";
    let (park_at, park) = ship(parked, Vec3::new(186.65, -8.77, -43.15), 111.0, 2.0);
    let heading = |q: Quat| {
        let f = q * Vec3::Z;
        f.x.atan2(f.z).to_degrees()
    };
    let tilt = |q: Quat| (q * Vec3::Y).angle_between(Vec3::Y).to_degrees();
    eprintln!(
        "[trace 9] parked at {park_at:.2?}, heading {:.1}, tilt {:.1}",
        heading(park),
        tilt(park)
    );
    for seconds in [4.0, 8.0, 10.0, 12.0] {
        let (at, turn) = ship(
            approach,
            Vec3::new(185.88, -8.96, -45.05),
            93.0 + 13.25,
            seconds,
        );
        eprintln!(
            "[trace 9] landing after {seconds} s at {at:.2?}, heading {:.1}, tilt {:.1}",
            heading(turn),
            tilt(turn)
        );
        if seconds == 12.0 {
            let off = (heading(turn) - heading(park) + 540.0).rem_euclid(360.0) - 180.0;
            assert!(off.abs() < 6.0, "{off} degrees off the parked ship");
            assert!(at.distance(park_at) < 3.0, "{at} against {park_at}");
        }
    }
    assert!(tilt(park) < 2.0, "the parked ship leans");
}

/// Uses every ability of the eight classes once, with its hit, ends its
/// animation, and waits. No effect of a finished attack may stay in the air.
///
/// It takes one ability in eight. `OPENHERO_TRACE_SHARD=0` to `7` picks which,
/// so eight runs side by side cover every ability.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_10_no_finished_attack_leaves_an_effect() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let classes = [
        "sith_inquisitor",
        "sith_warrior",
        "bounty_hunter",
        "agent",
        "jedi_knight",
        "jedi_consular",
        "smuggler",
        "trooper",
        "flurry",
    ];
    let mut names: Vec<String> = Vec::new();
    for class in classes {
        names.extend(env.catalog.names_starting_with(&format!("abl.{class}.")));
    }
    names.sort();
    names.dedup();
    let shard: usize = std::env::var("OPENHERO_TRACE_SHARD")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let names: Vec<String> = names.into_iter().skip(shard).step_by(8).collect();
    let mut used = 0;
    let mut left: Vec<String> = Vec::new();
    for (batch, chunk) in names.chunks(60).enumerate() {
        let mut app = build_fx_app(env.install.clone());
        spawn_camera(&mut app, Vec3::new(4.0, 3.0, -4.0));
        let mut casters = Vec::new();
        for (i, name) in chunk.iter().enumerate() {
            let plans = load_ability_plans(env, &env.humanoid_table, name, "Saber");
            if plans.iter().all(|p| p.effects.iter().all(Option::is_none)) {
                continue;
            }
            let id = ability_id(name);
            set_ability_scripts(id, plans);
            let base = 20_000 + (batch * 200 + i * 2) as u32;
            let (caster, target) = (EntityId(base), EntityId(base + 1));
            let x = (i % 10) as f32 * 2.0;
            spawn_actor(&mut app, caster, Vec3::new(x, 1.0, 0.0));
            spawn_actor(&mut app, target, Vec3::new(x, 1.0, 8.0));
            casters.push((caster, target, id, name.clone()));
        }
        used += casters.len();
        let cue = |app: &mut App, on_hit: bool| {
            for &(caster, target, ability, _) in &casters {
                app.world_mut().resource_mut::<FxCues>().0.push(FxCue {
                    caster,
                    target: Some(target),
                    ability,
                    on_hit,
                    ground_pos: Some(Vec3::new(0.0, 0.0, 8.0)),
                    result: None,
                    part: HitPart::Whole,
                    blow: None,
                });
            }
        };
        let run = |app: &mut App, seconds: f32| {
            for _ in 0..(seconds * 30.0) as usize {
                step_app(app, 1.0 / 30.0);
            }
        };
        for &(caster, _, ability, _) in &casters {
            caster_action_started(caster, ability);
        }
        cue(&mut app, false);
        run(&mut app, 0.3);
        let notes: Vec<u32> = (1..=130).collect();
        for &(caster, ..) in &casters {
            push_body_notes(caster, &notes);
        }
        run(&mut app, 0.5);
        cue(&mut app, true);
        run(&mut app, 0.7);
        for &(caster, ..) in &casters {
            caster_action_finished(caster, false);
        }
        // The longest time limit these effects set for themselves is 30 seconds.
        run(&mut app, 31.0);
        let world = app.world_mut();
        let mut q = world.query::<&FxInstance>();
        for inst in q.iter(world) {
            let name = casters
                .iter()
                .find(|(c, t, ..)| *c == inst.caster_id() || *t == inst.caster_id())
                .map_or("?", |c| c.3.as_str());
            left.push(format!(
                "{name}: {} age {:.1}",
                inst.spec_name(),
                inst.age()
            ));
        }
        let mut shown = world
            .query_filtered::<(Entity, &GlobalTransform, &Visibility), (With<FxNode>, With<Mesh3d>)>();
        let loose: Vec<(Entity, Vec3)> = shown
            .iter(world)
            .filter(|(_, _, v)| **v == Visibility::Visible)
            .map(|(e, g, _)| (e, g.translation()))
            .collect();
        for (e, at) in loose {
            let parts: Vec<String> = world
                .inspect_entity(e)
                .unwrap()
                .map(|c| c.name().shortname().to_string())
                .filter(|n| n.contains("Fx") || n.contains("Material") || n == "ChildOf")
                .collect();
            let near =
                &casters[((at.x / 2.0).round().clamp(0.0, 9.0) as usize).min(casters.len() - 1)].3;
            left.push(format!(
                "batch {batch} at {at:.1?} (column of {near}): {parts:?}"
            ));
        }
    }
    eprintln!(
        "[trace 10] {used} abilities used, {} effects left",
        left.len()
    );
    for l in &left {
        eprintln!("[trace 10]   {l}");
    }
    assert!(used > 100);
    assert!(left.is_empty(), "{} effects never ended", left.len());
}

#[test]
#[ignore = "needs the SWTOR install"]
fn trace_11_lightsaber_local_light_chain() {
    use viewer_fx::fx::{FxPointLight, FxStopNow};
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let ht = hue_table(&env.install);

    let mut app = build_fx_app(env.install.clone());
    spawn_camera(&mut app, Vec3::new(0.0, 1.5, 3.0));

    let caster_id = EntityId(4101);
    let body_ent = spawn_actor(&mut app, caster_id, Vec3::ZERO);
    let anchor_ent = app
        .world_mut()
        .spawn((
            Transform::from_translation(Vec3::new(0.3, 1.0, 0.2)),
            GlobalTransform::default(),
            Visibility::Visible,
            ChildOf(body_ent),
        ))
        .id();
    step_app(&mut app, 1.0 / 60.0);

    let params = vec![
        ("ON".to_string(), "TRUE".to_string()),
        ("TRAILS".to_string(), "TRUE".to_string()),
        ("WEAPONHAND".to_string(), "RIGHT".to_string()),
    ];
    let fx_ent = {
        let mut cmds = app.world_mut().commands();
        spawn_weapon_fx(
            &mut cmds,
            &env.install,
            ht,
            "all_lightsaber_dynamic",
            Some("AMETHYST"),
            &params,
            caster_id,
            anchor_ent,
        )
        .expect("spawn_weapon_fx all_lightsaber_dynamic")
    };
    app.world_mut().flush();

    // Advance past the 0.2s fade_in.
    for _ in 0..20 {
        step_app(&mut app, 1.0 / 60.0);
    }

    let (light_ent, initial_pos, initial_intensity, initial_color, initial_flags, initial_range) = {
        let world = app.world_mut();
        let mut q = world.query::<(
            Entity,
            &GlobalTransform,
            &PointLight,
            &viewer::swtor_lights::SwtorLocalLightSource,
            &FxPointLight,
        )>();
        let (e, xf, _pl, sl, _) = q
            .iter(world)
            .next()
            .expect("lightsaber_light spawned with SwtorLocalLightSource");
        (
            e,
            xf.translation(),
            sl.intensity,
            sl.color,
            sl.flags,
            sl.range,
        )
    };
    assert!(
        initial_intensity > 0.5,
        "lightsaber_light SwtorLocalLightSource intensity must ramp up via fade_in, got {initial_intensity}"
    );
    assert!(
        initial_color[2] > initial_color[1],
        "AMETHYST lightsaber_light must be purple/violet, got {initial_color:?}"
    );
    assert!(
        (initial_flags & viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_CHARACTERS) != 0
            && (initial_flags & viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_GRANNY) != 0,
        "lightsaber_light must light characters and granny world meshes, flags={initial_flags:#x}"
    );
    assert!(
        (initial_range - 0.75).abs() < 0.05,
        "lightsaber_light range_m should be 0.75m (0.075 HE), got {initial_range}"
    );

    // Swing the weapon bone: light world position must track the anchor.
    app.world_mut()
        .entity_mut(anchor_ent)
        .insert(Transform::from_translation(Vec3::new(-0.8, 1.4, 0.7)));
    step_app(&mut app, 1.0 / 60.0);
    let swung_pos = app
        .world()
        .get::<GlobalTransform>(light_ent)
        .expect("light alive after swing")
        .translation();
    assert!(
        swung_pos.distance(initial_pos) > 0.5,
        "lightsaber_light must move with weapon bone during swings ({initial_pos:?} -> {swung_pos:?})"
    );

    // Sheathe the saber: FxStopNow fades out and despawns the light cleanly.
    app.world_mut().entity_mut(fx_ent).insert(FxStopNow);
    for _ in 0..25 {
        step_app(&mut app, 1.0 / 60.0);
    }
    assert!(
        app.world().get::<FxPointLight>(light_ent).is_none(),
        "lightsaber_light must despawn cleanly after sheathing"
    );

    // Black-core crystal (`BLACK`) must also cast non-zero light.
    let black_fx = {
        let mut cmds = app.world_mut().commands();
        spawn_weapon_fx(
            &mut cmds,
            &env.install,
            ht,
            "all_lightsaber_dynamic",
            Some("BLACK"),
            &params,
            caster_id,
            anchor_ent,
        )
        .expect("spawn_weapon_fx BLACK")
    };
    app.world_mut().flush();
    for _ in 0..20 {
        step_app(&mut app, 1.0 / 60.0);
    }
    {
        let world = app.world_mut();
        let mut q = world.query::<(&viewer::swtor_lights::SwtorLocalLightSource, &FxPointLight)>();
        let (sl, _) = q.iter(world).next().expect("BLACK saber light alive");
        let peak = sl.color[0].max(sl.color[1]).max(sl.color[2]);
        assert!(
            peak > 0.25 && sl.intensity > 0.5,
            "BLACK crystal must cast non-zero light, color={:?} intensity={}",
            sl.color,
            sl.intensity
        );
    }
    app.world_mut().entity_mut(black_fx).insert(FxStopNow);
    for _ in 0..25 {
        step_app(&mut app, 1.0 / 60.0);
    }

    // Distance cap: 12 active blade lights keep only the 10 nearest lit.
    let mut anchors = Vec::new();
    for i in 0..12 {
        let id = EntityId(4200 + i as u32);
        let b = spawn_actor(&mut app, id, Vec3::new(0.0, 0.0, -(i as f32) * 3.0));
        let a = app
            .world_mut()
            .spawn((
                Transform::from_translation(Vec3::new(0.0, 1.0, 0.0)),
                GlobalTransform::default(),
                Visibility::Visible,
                ChildOf(b),
            ))
            .id();
        anchors.push((id, a));
    }
    step_app(&mut app, 1.0 / 60.0);
    for &(id, a) in &anchors {
        let mut cmds = app.world_mut().commands();
        spawn_weapon_fx(
            &mut cmds,
            &env.install,
            ht,
            "all_lightsaber_dynamic",
            Some("AMETHYST"),
            &params,
            id,
            a,
        );
    }
    app.world_mut().flush();
    for _ in 0..20 {
        step_app(&mut app, 1.0 / 60.0);
    }
    {
        let world = app.world_mut();
        let mut q = world.query::<(&viewer::swtor_lights::SwtorLocalLightSource, &FxPointLight)>();
        let mut lit_count = 0usize;
        let mut total_count = 0usize;
        for (sl, _) in q.iter(world) {
            total_count += 1;
            if sl.fade > 0.5 && sl.intensity > 0.5 {
                lit_count += 1;
            }
        }
        assert_eq!(total_count, 12, "all 12 blade lights spawned");
        assert_eq!(
            lit_count,
            viewer_fx::fx::MAX_ACTIVE_FX_LIGHTS,
            "only the {} nearest blade lights should cast light",
            viewer_fx::fx::MAX_ACTIVE_FX_LIGHTS
        );
        assert_eq!(world.resource::<EffectLightBudget>().free(), 0);
    }
    // With More Effect Lights every blade shines, and bolts have 12 places left.
    app.world_mut()
        .resource_mut::<EffectLightBudget>()
        .more_without_game = true;
    step_app(&mut app, 1.0 / 60.0);
    let world = app.world_mut();
    let mut q = world.query::<(&viewer::swtor_lights::SwtorLocalLightSource, &FxPointLight)>();
    let lit = q.iter(world).filter(|(light, _)| light.fade > 0.5).count();
    assert_eq!(lit, 12, "all 12 blades shine");
    let budget = world.resource::<EffectLightBudget>();
    assert_eq!((budget.limit, budget.lit, budget.free()), (24, 12, 12));
}

/// A live effect file, named by the hash of its path in the archives.
fn live_effect(env: &LiveEnv, name: &str, hash: u64) -> ResolvedFx {
    swtor_combat_data::fx::resolve_with(name, |path| {
        let read = if path.ends_with(&format!("{name}.fxspec")) {
            env.install.read_hash(hash)
        } else {
            env.install.read(path)
        };
        read.and_then(Result::ok).map(|bytes| bytes.into_owned())
    })
    .unwrap_or_else(|| panic!("{name} resolves from the live archives"))
}

fn play_at(app: &mut App, fx: &ResolvedFx, at: Vec3) {
    let mut commands = app.world_mut().commands();
    viewer_fx::fx::spawn_world_fx(&mut commands, fx.clone(), at);
    app.world_mut().flush();
}

/// The particles of every batch that drew, with their material, whose material
/// passes `wanted`. Each particle is its five instance texels.
fn batches_with(
    world: &World,
    wanted: impl Fn(&SoftParticleMaterial) -> bool,
) -> Vec<Vec<[[f32; 4]; 5]>> {
    let materials = world.resource::<Assets<SoftParticleMaterial>>();
    world
        .resource::<FxBillboardBatchPool>()
        .drawn()
        .filter(|(_, material, _)| materials.get(*material).is_some_and(&wanted))
        .map(|(_, _, texels)| texels.as_chunks::<5>().0.to_vec())
        .collect()
}

// ---------------------------------------------------------------------------
// Trace 12: The smoke of a ship explosion (lit by the room, alpha blended, sorted)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_12_explosion_smoke_is_lit_by_the_room_and_sorted() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let fx = live_effect(env, "trace_ship_explosion", 11_992_078_361_762_190_606);

    let mut app = build_fx_app(env.install.clone());
    app.add_systems(
        PostUpdate,
        viewer_fx::fx::follow_room_ramp.before(step_fx_instances),
    );
    let room = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::default());
    app.insert_resource(viewer::uber::SwtorRampTexture {
        handle: room.clone(),
        lighting: Handle::default(),
        cloud_texture: Handle::default(),
        cloud_mask_texture: Handle::default(),
        local_lights: Handle::default(),
        gobo_atlas: Handle::default(),
        falloff_ramp_atlas: Handle::default(),
    });
    let camera = spawn_camera(&mut app, Vec3::new(0.0, 5.0, 60.0));
    play_at(&mut app, &fx, Vec3::ZERO);

    let lit = |material: &SoftParticleMaterial| material.extension.room_ramp.is_some();
    let mut sides = [Vec3::new(0.0, 5.0, 60.0), Vec3::new(5.0, 5.0, -60.0)]
        .into_iter()
        .cycle();
    let mut checked = 0;
    for frame in 0..300 {
        // The camera changes sides, so an order that is not renewed fails.
        let eye = sides.next().unwrap();
        *app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y);
        step_app(&mut app, 1.0 / 30.0);
        for particles in batches_with(app.world(), lit) {
            let far: Vec<f32> = particles
                .iter()
                .map(|p| Vec3::new(p[0][0], p[0][1], p[0][2]).distance(eye))
                .collect();
            assert!(
                far.is_sorted_by(|a, b| *a >= *b - 1e-3),
                "frame {frame}: the farthest smoke draws first: {far:?}"
            );
            checked += usize::from(particles.len() >= 5);
        }
    }
    assert!(checked >= 10, "the lit smoke drew in {checked} frames");

    let materials = app.world().resource::<Assets<SoftParticleMaterial>>();
    let smoke = materials
        .iter()
        .map(|(_, m)| &m.extension)
        .find(|e| e.room_ramp.as_ref() == Some(&room) && e.lit_intensity == 5.0)
        .expect("the smoke reads the room's ramp with the file's light multiplier");
    assert_eq!(smoke.normal_curvature, 1.0);
}

// ---------------------------------------------------------------------------
// Trace 13: A burning banner (each particle erodes by its own age)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_13_burning_banners_share_a_draw_and_erode_apart() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let fx = live_effect(env, "trace_banner_burn", 13_601_410_632_733_586_062);

    let mut app = build_fx_app(env.install.clone());
    spawn_camera(&mut app, Vec3::new(0.0, 2.0, 12.0));
    play_at(&mut app, &fx, Vec3::new(-2.0, 0.0, 0.0));
    let erodes = |material: &SoftParticleMaterial| material.extension.has_mask == 2;
    let mut widest: Vec<f32> = Vec::new();
    for frame in 0..95 {
        if frame == 10 {
            play_at(&mut app, &fx, Vec3::new(2.0, 0.0, 0.0));
        }
        step_app(&mut app, 0.1);
        for particles in batches_with(app.world(), erodes) {
            let cuts: Vec<f32> = particles.iter().map(|p| p[2][3]).collect();
            let gap = |cuts: &[f32]| {
                let most = cuts.iter().copied().fold(f32::MIN, f32::max);
                let least = cuts.iter().copied().fold(f32::MAX, f32::min);
                if cuts.is_empty() { 0.0 } else { most - least }
            };
            if gap(&cuts) > gap(&widest) {
                widest = cuts;
            }
        }
    }
    assert!(widest.len() >= 2, "two banners in one batch: {widest:?}");
    assert!(
        widest.iter().any(|a| widest.iter().any(|b| a - b > 0.05)),
        "the older banner is burned further: {widest:?}"
    );
}

// ---------------------------------------------------------------------------
// Trace 14: The slowing area on the ground (a turning projector over a step)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_14_area_telegraph_lies_on_a_step_and_turns_in_place() {
    use viewer::bevy_to_area;
    use viewer::collision::{Collision, Triangle};

    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let fx = live_effect(env, "trace_area_slow", 8_674_906_834_053_241_939);
    let telegraph = fx
        .projectors
        .iter()
        .find(|p| p.project_on_heightmaps && p.project_on_objects)
        .expect("the effect paints the ground");
    assert!(telegraph.animated_full_rotation_deg.is_some());

    // A floor, and a step 0.4 m high that starts at x = 0.
    let level = |y: f32, x: [f32; 2]| {
        let [a, b, c, d] = [
            Vec3::new(x[0], y, -50.0),
            Vec3::new(x[0], y, 50.0),
            Vec3::new(x[1], y, 50.0),
            Vec3::new(x[1], y, -50.0),
        ]
        .map(bevy_to_area);
        [Triangle::new(a, b, c), Triangle::new(a, c, d)]
    };
    let floor = [level(0.0, [-50.0, 0.0]), level(0.4, [0.0, 50.0])].concat();
    let mut app = build_fx_app(env.install.clone());
    app.insert_resource(viewer::state::Walk {
        collision: Arc::new(Collision::from_triangles(floor)),
        ..default()
    });
    spawn_camera(&mut app, Vec3::new(0.0, 6.0, 12.0));
    play_at(&mut app, &fx, Vec3::ZERO);

    let read = |app: &mut App| -> Vec<(Mat4, Vec<Vec3>)> {
        let world = app.world_mut();
        let mut q = world.query::<(
            &Mesh3d,
            &GlobalTransform,
            &MeshMaterial3d<ProjectorDecalMaterial>,
        )>();
        let meshes = world.resource::<Assets<Mesh>>();
        let materials = world.resource::<Assets<ProjectorDecalMaterial>>();
        q.iter(world)
            .map(|(mesh, place, material)| {
                let points = meshes
                    .get(&mesh.0)
                    .and_then(|m| m.attribute(Mesh::ATTRIBUTE_POSITION))
                    .and_then(VertexAttributeValues::as_float3)
                    .expect("the decal has a mesh")
                    .iter()
                    .map(|p| place.transform_point(Vec3::from_array(*p)))
                    .collect();
                let material = materials.get(&material.0).expect("a live material");
                (material.extension.world_to_proj, points)
            })
            .collect()
    };
    for _ in 0..5 {
        step_app(&mut app, 0.1);
    }
    let early = read(&mut app);
    assert!(!early.is_empty(), "the telegraph is drawn");
    for (_, points) in &early {
        assert!(points.iter().any(|p| (p.y - 0.04).abs() < 0.01));
        assert!(points.iter().any(|p| (p.y - 0.44).abs() < 0.01));
        assert!(
            points.iter().all(
                |p| (p.y - if p.x < -0.01 { 0.04 } else { 0.44 }).abs() < 0.01 || p.x.abs() <= 0.01
            ),
            "every point lies on its own floor"
        );
    }
    // The box looks down on the floor and is as wide as the file says.
    let (to_box, _) = &early[0];
    let half = telegraph.scale[0] * 0.5;
    let up = to_box.transform_vector3(Vec3::Y);
    assert!(up.z > 0.0 && up.truncate().length() < 1e-3, "{up}");
    let side = to_box.transform_vector3(Vec3::X * half).length();
    assert!((side - 1.0).abs() < 1e-2, "{side}");

    // A second later the picture has turned by 36 degrees and the floor has not.
    for _ in 0..10 {
        step_app(&mut app, 0.1);
    }
    let late = read(&mut app);
    assert_eq!(early.len(), late.len());
    let turned = early.iter().any(|(was, _)| {
        let was = was.transform_vector3(Vec3::X).normalize();
        late.iter().all(|(now, _)| {
            let now = now.transform_vector3(Vec3::X).normalize();
            (was.angle_between(now).to_degrees() - 36.0).abs() < 3.0
        })
    });
    assert!(turned, "the picture turns with the file's own speed");
    assert_eq!(early[0].1, late[0].1, "the surfaces stay in place");
}

/// A running game with nothing in it.
fn empty_game() -> Game {
    Game {
        world: sim::World::default(),
        rotation: Default::default(),
        mapper: Default::default(),
        rig: Default::default(),
        soft: Default::default(),
        repeat: Default::default(),
        queue: Default::default(),
        style: Default::default(),
        tactical: Default::default(),
        queued: vec![],
        movement: (0.0, 0.0),
        frame: Default::default(),
        facing: 0.0,
        sprinting: false,
        walking: false,
        holster: false,
        sit: false,
        talk_left: false,
        talk_tail: vec![],
        scene: Default::default(),
        escape: false,
        autorun: false,
        focus_target: None,
        camera_height: Default::default(),
        camera_boom: Default::default(),
        hover: None,
        interactables: vec![],
        object_scripts: Default::default(),
        interact_channel: None,
        item_cast: None,
        combat_log_file: None,
        steer_keys: Default::default(),
        steered: false,
        turn_rate: 0.0,
        log: vec![],
        caption: String::new(),
        talk: None,
        respawn: vec![],
        alignment_flash: vec![],
        defeat: None,
        revive_choice: None,
        holocall: None,
        holocall_caller: None,
        talk_object: None,
        object_use: None,
        return_to: [0, 0, 0],
        med_centers: vec![],
        orbit: false,
        mouse_steer: false,
        mouse_run: false,
        zoom_target: 4.0,
        body_yaw: 0.0,
        loco_bearing: 0.0,
        npcs: vec![],
        foe_names: Default::default(),
        companion_records: Default::default(),
        overlay_requests: vec![],
        overlay_preload: vec![],
        foe_records: Default::default(),
        foe_respawns: Default::default(),
        foe_died_at: Default::default(),
        corpse_loot: Default::default(),
        loot_request: None,
        interact_target: None,
        answer_call: false,
        player_level: 1,
        player_xp: 0,
        player_xp_needed: 0,
        player_rested_xp: 0,
        player_is_resting: false,
        player_rested_ready: false,
        progress_toon: None,
        used_object: None,
        destroyed_objects: Default::default(),
        destroyed_spots: vec![],
        stats_level: 0,
        kit_level: 0,
        area_level_cap: None,
        area_level_floor: None,
        foe_spawners: Default::default(),
        npc_attitudes: Default::default(),
        phased_units: vec![],
        foe_levels: Default::default(),
        foe_toughness: Default::default(),
        bar: vec![],
        bar_layout: vec![],
        wheel_places: Default::default(),
        bar_keys: vec![],
        hud_pointer: false,
        hud_clicks: vec![],
        hud_cancel_effects: vec![],
        basic: play::AbilityId(0),
        known: vec![],
        ground_aim: None,
        ground_point: None,
        ground_last_press: None,
        player_weapons: None,
        interact: false,
        picked_npc: None,
        menu: Default::default(),
        flash_hud: false,
        flash_prefs_open: false,
        flash_window_open: false,
        hud_hidden: false,
        creating: false,
        attack_charge: Default::default(),
        action_bars: Default::default(),
        action_bar_pool: vec![],
        action_fov_kick: Default::default(),
        aim_zoom: Default::default(),
        weapon_feel: Default::default(),
        reticle_bloom: 0.0,
        cover_mark: None,
        ability_wheel: Default::default(),
        action_camera_shake: 0.0,
        action_camera_shake_phase: 0.0,
        action_hitstop_secs: 0.0,
        action_reticle_pulse: 0.0,
        action_soft_aim_yaw: None,
        action_weapon_drawn: false,
        action_double_tap: Default::default(),
        action_ground_held: None,
        action_telegraphs: vec![],
        action_suspicious_until: 0,
        free_shot: None,
        crosshair: None,
        struck_along: None,
    }
}

/// Fires blaster abilities without a target up at the sky, down at the floor
/// and at a wall. Each shot has to leave the muzzle, fly straight to its end
/// and stop there. It plays an impact only on a surface.
///
/// The caster stands in for the player's body and has no skeleton, so a
/// launch from the `fx_muzzle` bone starts at the caster's own place, which
/// this trace puts where the muzzle is. The bolts that the body system asks
/// for are asked for here with the same request.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_15_blaster_shots_without_a_target() {
    use viewer_bodies::driven::{BoltRequest, set_body_weapon};
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    const DT: f32 = 1.0 / 60.0;
    let old_target = EntityId(1502);
    let muzzle = Vec3::new(0.4, 1.4, 0.0);
    let ends = [
        ("sky", Vec3::new(4.0, 24.0, -12.0), false),
        ("floor", Vec3::new(1.0, 0.0, -4.0), true),
        ("wall", Vec3::new(-6.0, 2.0, -9.0), true),
    ];
    let world_fx = EntityId(u32::MAX);
    let impact_sound = "Play_damage_laser_impact";
    let mut impacts_seen = 0;
    for (name, batched) in [
        ("abl.trooper.hammer_shot", true),
        ("abl.trooper.full_auto", false),
    ] {
        let abl = ability_id(name);
        let plans = load_ability_plans(env, &env.humanoid_table, name, "rifle");
        assert!(!plans.is_empty(), "{name} has scripts");
        set_ability_scripts(abl, plans);
        assert_ne!(viewer_bodies::fx::ability_launches_projectile(abl), batched);
        set_body_weapon(viewer::PLAYER, Weapon::Rifle);
        for (place, point, surface) in ends {
            let what = format!("{name} at the {place}");
            let shot = FreeShot { point, surface };
            let mut app = build_fx_app(env.install.clone());
            app.init_resource::<Assets<viewer_fx::blaster::BlasterBoltMaterial>>();
            app.add_systems(
                Update,
                viewer_fx::fly_bolts
                    .after(end_appearances)
                    .before(step_scripts),
            );
            let mut game = empty_game();
            let mut me = sim::Unit::new(viewer::PLAYER, 100_000, [0, 0, 0], false);
            // The enemy of an older attack stands to the side.
            me.target = Some(old_target);
            game.world.units.push(me);
            game.world
                .units
                .push(sim::Unit::new(old_target, 100_000, [900, 0, 0], true));
            game.world.abilities = vec![sim::AbilityDef::instant(abl, 100, 3_000)];
            game.free_shot = Some(shot);
            app.insert_resource(game);
            spawn_camera(&mut app, Vec3::new(6.0, 4.0, 6.0));
            let caster = spawn_actor(&mut app, viewer::PLAYER, muzzle);
            spawn_actor(&mut app, old_target, Vec3::new(9.0, 1.0, 0.0));
            step_app(&mut app, DT);

            app.world_mut().resource_mut::<FxCues>().0.push(FxCue {
                caster: viewer::PLAYER,
                target: None,
                ability: abl,
                on_hit: false,
                ground_pos: Some(point),
                result: None,
                part: HitPart::Whole,
                blow: None,
            });
            caster_action_started(viewer::PLAYER, abl);
            push_body_notes(viewer::PLAYER, &[fmt_swtor::aam::RIGHT_WEAPON_FIRE]);
            if batched {
                // The three shots of one clip.
                for wait_secs in [0.0, 0.1, 0.2] {
                    app.world_mut().resource_mut::<Bolts>().0.push(BoltRequest {
                        muzzle: Some(caster),
                        fallback_from: muzzle,
                        to: point,
                        wait_secs,
                        config_id: viewer_fx::blaster::DEFAULT_BLASTER_CONFIG_ID,
                        speed_m: None,
                        crystal_color: None,
                        projectile_name: None,
                        caster: Some(viewer::PLAYER),
                        target: None,
                        ability: Some(abl),
                        free: Some(shot),
                        unseen: false,
                    });
                }
            }

            let way = (point - muzzle).normalize();
            let mut flown = std::collections::HashMap::new();
            let mut impacts: HashSet<Entity> = HashSet::new();
            let mut sounds: HashSet<String> = HashSet::new();
            for frame in 0..60 * 12 {
                if frame == 60 {
                    caster_action_finished(viewer::PLAYER, false);
                }
                step_app(&mut app, DT);
                let world = app.world_mut();
                for p in world.resource::<ProjectileOracle>().in_flight() {
                    assert_eq!(p.target, None, "{what}: no shot has a target");
                    assert_eq!(p.free, Some(shot), "{what}");
                    assert!(p.target_pos.distance(point) < 1e-3, "{what}: its end");
                    // A bolt and its trail are one shot, and either can lead.
                    let own = if p.shot.number == 0 { p.tx_id.0 } else { 0 };
                    let shot_key = (p.shot.run, p.shot.number, own);
                    let path: &mut Vec<Vec3> = flown.entry(shot_key).or_default();
                    if path
                        .last()
                        .is_none_or(|at| (p.position - *at).dot(way) > 0.0)
                    {
                        path.push(p.position);
                    }
                }
                let mut q = world.query::<(Entity, &FxInstance)>();
                for (e, inst) in q.iter(world) {
                    assert_ne!(inst.caster_id(), old_target, "{what}: {}", inst.spec_name());
                    assert_ne!(
                        inst.target_id(),
                        Some(old_target),
                        "{what}: {}",
                        inst.spec_name()
                    );
                    if inst.caster_id() == world_fx {
                        impacts.insert(e);
                    }
                }
                for s in world.resource_mut::<FxSoundQueue>().0.drain(..) {
                    if s.start_event == impact_sound {
                        let at = s.world_pos.expect("the impact sound has a place");
                        assert!(at.distance(point) < 0.5, "{what}: impact sound at {at}");
                    }
                    sounds.insert(s.start_event);
                }
            }
            eprintln!(
                "[trace 15] {what}: {} shots, {} impacts, sounds {sounds:?}",
                flown.len(),
                impacts.len()
            );
            assert!(flown.len() >= if batched { 3 } else { 1 }, "{what}: shots");
            for path in flown.values() {
                let first = path[0].distance(muzzle);
                assert!(first < 2.5, "{what}: starts {first} m from the muzzle");
                for at in path {
                    let off = (*at - muzzle).cross(way).length();
                    assert!(off < 0.05, "{what}: {off} m beside its line");
                }
                assert!(
                    path.windows(2).all(|w| (w[1] - w[0]).dot(way) > 0.0),
                    "{what}: flies toward its end"
                );
                let last = path.last().unwrap().distance(point);
                assert!(last < 2.5, "{what}: last seen {last} m before its end");
            }
            assert_eq!(
                impacts.len(),
                if surface { flown.len() } else { 0 },
                "{what}: one impact for each shot on a surface"
            );
            assert_eq!(sounds.contains(impact_sound), surface, "{what}");
            impacts_seen += impacts.len();
            // The script plays the shot's sound, or else the body does.
            let shot_sound = sounds
                .iter()
                .any(|s| s.to_ascii_lowercase().contains("_fire"));
            let body_sound = swtor_combat_data::combat_audio::clip_event_sound(
                fmt_swtor::aam::RIGHT_WEAPON_FIRE,
                Weapon::Rifle,
            );
            assert!(
                shot_sound
                    || (!viewer_bodies::fx::ability_has_weapon_fire_sound(abl)
                        && body_sound.is_some()),
                "{what}: the shot sounds"
            );

            let world = app.world_mut();
            let left: Vec<String> = world
                .query::<&FxInstance>()
                .iter(world)
                .map(|i| format!("{} age {:.1}", i.spec_name(), i.age()))
                .collect();
            assert!(left.is_empty(), "{what}: {left:?} stayed");
            assert_eq!(world.resource::<ProjectileOracle>().active_count(), 0);
            assert_eq!(world.resource::<BlasterBatchSystem>().active_count(), 0);
            let shown = world
                .query_filtered::<&Visibility, (With<FxNode>, With<Mesh3d>)>()
                .iter(world)
                .filter(|v| **v == Visibility::Visible)
                .count();
            assert_eq!(shown, 0, "{what}: parts of effects stayed");
        }
        set_ability_scripts(abl, Vec::new());
    }
    assert!(impacts_seen > 0);
}

// ---------------------------------------------------------------------------
// Trace 16: Innervate (its look depends on whether the caster is the target)
// ---------------------------------------------------------------------------
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_16_innervate_on_its_caster_and_on_an_ally() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let name = "abl.sith_inquisitor.skill.corruption.innervate";
    let id = ability_id(name);
    let plans = load_ability_plans(env, &env.humanoid_table, name, "Saber");
    assert!(!plans.is_empty(), "expected scripts for {name}");
    set_ability_scripts(id, plans);

    let (caster, ally) = (EntityId(4101), EntityId(4102));
    let ally_at = Vec3::new(0.0, 1.0, 8.0);
    for target in [caster, ally] {
        let mut app = build_fx_app(env.install.clone());
        spawn_camera(&mut app, Vec3::new(4.0, 3.0, -4.0));
        spawn_actor(&mut app, caster, Vec3::new(0.0, 1.0, 0.0));
        spawn_actor(&mut app, ally, ally_at);
        caster_action_started(caster, id);
        app.world_mut().resource_mut::<FxCues>().0.push(FxCue {
            caster,
            target: Some(target),
            ability: id,
            on_hit: false,
            ground_pos: None,
            result: None,
            part: HitPart::Whole,
            blow: None,
        });
        // Note 12 starts the bolts, and note 1 starts the look of a caster
        // who heals themselves.
        push_body_notes(caster, &[1, 12]);
        let mut seen: HashSet<String> = HashSet::new();
        for _ in 0..16 {
            step_app(&mut app, 1.0 / 60.0);
            let world = app.world_mut();
            for fx in world.query::<&FxInstance>().iter(world) {
                assert_eq!(fx.caster_id(), caster);
                let spec = fx.spec_name().replace('\\', "/").to_ascii_lowercase();
                let spec = spec.rsplit('/').next().unwrap_or_default();
                seen.insert(spec.trim_end_matches(".fxspec").to_string());
            }
        }
        let on_self = target == caster;
        assert_eq!(
            seen.contains("si_innervate_caster_is_target"),
            on_self,
            "target {target:?}: {seen:?}"
        );
        assert_eq!(
            seen.contains("si_innervate_caster"),
            !on_self,
            "target {target:?}: {seen:?}"
        );
        let bolts = drawn_bolts(app.world_mut());
        assert_eq!(bolts.len(), if on_self { 0 } else { 4 }, "{target:?}");
        let meshes = app.world().resource::<Assets<Mesh>>();
        for (mesh, _) in &bolts {
            let points = meshes
                .get(mesh)
                .and_then(|m| m.attribute(Mesh::ATTRIBUTE_POSITION))
                .and_then(VertexAttributeValues::as_float3)
                .expect("the bolt has a mesh");
            let nearest = points
                .iter()
                .map(|p| Vec3::from_array(*p).distance(ally_at))
                .fold(f32::MAX, f32::min);
            assert!(nearest < 1.5, "a bolt ends {nearest} m from the ally");
        }
        eprintln!(
            "[trace 16] target {target:?}: {seen:?}, {} bolts",
            bolts.len()
        );
        caster_action_finished(caster, true);
        app.update();
    }
    set_ability_scripts(id, Vec::new());
}

/// Dresses `record` as the foe `id` at `at`, as an area does.
fn dress_foe(app: &mut App, env: &LiveEnv, game: &mut Game, record: &str, id: EntityId, at: Vec3) {
    dress_armed(app, env, game, record, id, at, Default::default());
}

/// The same, with `weapons` in its hands.
fn dress_armed(
    app: &mut App,
    env: &LiveEnv,
    game: &mut Game,
    record: &str,
    id: EntityId,
    at: Vec3,
    weapons: swtor_world::appearance::WeaponMeshes,
) {
    use viewer::appearance as ap;
    let (install, catalog) = (&env.install, &env.catalog);
    let own = ap::appearance_for_record(install, catalog, record).expect(record);
    let look = viewer_bodies::AreaLook {
        skin: ap::skin_colour(install, &own),
        skin_palette: ap::skin_palette_with_catalog(install, catalog, &own),
        dyes: ap::look_dyes_with_catalog(install, catalog, &own),
        face: ap::face_layers(install, &own),
        weapon_materials: vec![],
        weapons,
        prefetched_models: Default::default(),
        outfit: ap::outfit_for_appearance(install, &own),
        scale: 1.0,
        placement: ([0.0; 3], [0.0; 3]),
    };
    let spawner = viewer::model::Spawner {
        name: record.into(),
        path: record.into(),
        fqn: record.into(),
        kind: viewer::model::SpawnerKind::Creature,
        encounter: None,
        encounter_instance: None,
        idle: None,
        position: at.to_array(),
        rotation: fmt_swtor::math::Quat::IDENTITY,
    };
    let world = app.world_mut();
    let out = world.resource_scope(|w, mut meshes: Mut<Assets<Mesh>>| {
        w.resource_scope(|w, mut materials: Mut<Assets<StandardMaterial>>| {
            w.resource_scope(|w, mut images: Mut<Assets<Image>>| {
                viewer_bodies::dress_area_npc(
                    &mut w.commands(),
                    game,
                    install,
                    catalog,
                    &spawner,
                    Some(&look),
                    &mut Default::default(),
                    &mut None,
                    &mut Vec::new(),
                    &mut Default::default(),
                    &mut viewer::materials::Library::default(),
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
            })
        })
    });
    world.flush();
    let viewer_bodies::DressAreaOutcome::Spawned(root) = out else {
        panic!("{record} is not dressed: {:?}", game.log);
    };
    world.entity_mut(root).insert((
        viewer_bodies::Body(id),
        FxId(id),
        Transform::from_translation(at).with_rotation(Quat::from_rotation_y(0.7)),
    ));
}

/// Fires real blaster abilities at real dressed bodies, with the jolt option
/// on, off, and on against a target that dodges. The bolts fly and land in the
/// engine's own systems. Only the first case may change the pose, and there the
/// body has to move along the bolt's way and come back.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_17_blaster_bolts_jolt_the_bodies_they_hit() {
    use viewer_bodies::driven::{BOLT_SPEED, BoltRequest, HIT_DELAY, set_body_weapon};
    use viewer_bodies::{SkinnedBody, animate_skinned_bodies, attach_drivers};
    use viewer_fx::bolt_hits::{BoltHits, jolt_bodies, note_results};
    const DT: f32 = 1.0 / 60.0;
    const FOE: EntityId = EntityId(1702);
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let foe_at = Vec3::new(0.0, 0.0, -10.0);
    let muzzle = Vec3::new(0.0, 1.4, 0.0);

    // Where the head is in each frame.
    let run = |record: &str, name: &str, weapon: (&str, Weapon), jolts: bool, dodged: bool| {
        let abl = ability_id(name);
        let plans = load_ability_plans(env, &env.humanoid_table, name, weapon.0);
        for fx in plans.iter().flat_map(|p| &p.script.effects) {
            if fx.projectile_speed.is_some() && jolts && !dodged {
                eprintln!(
                    "[trace 17] {name} launches {} at {:?}, {:?}",
                    fx.fx, fx.target_bone, fx.projectile_trajectory
                );
            }
        }
        set_ability_scripts(abl, plans);
        set_body_weapon(viewer::PLAYER, weapon.1);
        let mut app = build_fx_app(env.install.clone());
        app.init_resource::<Assets<viewer_fx::blaster::BlasterBoltMaterial>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .init_resource::<viewer::state::CutsceneState>()
            .init_resource::<viewer::Walk>()
            .init_resource::<viewer_bodies::ClipClock>()
            .init_resource::<viewer_bodies::driven::DefeatRagdolls>()
            .init_resource::<BoltHits>()
            .insert_resource(viewer::state::AreaMaterials {
                install: env.install.clone(),
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false,
                draw_distance: 0.0,
                prop_budget: 0,
                decode_budget: 0,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .add_systems(
                Update,
                (
                    note_results,
                    attach_drivers,
                    viewer_fx::release_held_hits,
                    jolt_bodies,
                )
                    .chain()
                    .before(spawn_fx),
            )
            .add_systems(
                Update,
                (animate_skinned_bodies, viewer_fx::fly_bolts)
                    .chain()
                    .after(watch_activations)
                    .before(end_appearances),
            )
            .add_systems(
                PostUpdate,
                viewer_bodies::bind_skins.before(TransformSystems::Propagate),
            );
        let mut game = empty_game();
        game.menu.gameplay.bolt_jolts = jolts;
        let mut me = sim::Unit::new(viewer::PLAYER, 1_000_000, [0; 3], false);
        me.target = Some(FOE);
        game.world.units.push(me);
        game.world
            .units
            .push(sim::Unit::new(FOE, 1_000_000_000, [0, 1_000, 0], true));
        let mut def = sim::AbilityDef::instant(abl, 100, 3_000);
        def.attack = sim::resolve::Attack::Ranged;
        def.on_gcd = false;
        game.world.abilities = vec![def];
        dress_foe(&mut app, env, &mut game, record, FOE, foe_at);
        app.insert_resource(game);
        let eye = Vec3::new(6.0, 4.0, 6.0);
        spawn_camera(&mut app, eye);
        let round = jolts.then_some(eye);
        app.world_mut()
            .resource_mut::<BlasterBatchSystem>()
            .round_from = round;
        spawn_actor(&mut app, viewer::PLAYER, muzzle);
        for _ in 0..30 {
            step_app(&mut app, DT);
        }
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            let shot = play::Intent::Use {
                ability: abl,
                aim: play::Aim::Target(FOE),
            };
            let hit = (0..50).any(|_| {
                game.world.step(&[(viewer::PLAYER, shot.clone())]);
                let hits = |e: &sim::Event| matches!(e, sim::Event::Hit { on: FOE, .. });
                game.world.events.iter().any(hits)
            });
            assert!(hit, "{name} never hits");
            if dodged {
                game.world.events = vec![sim::Event::Defended {
                    by: viewer::PLAYER,
                    on: FOE,
                    ability: abl,
                    how: sim::Avoided::Dodge,
                }];
            }
        }
        let scripted = viewer_bodies::fx::ability_launches_projectile(abl);
        app.world_mut().resource_mut::<FxCues>().0.push(FxCue {
            caster: viewer::PLAYER,
            target: Some(FOE),
            ability: abl,
            on_hit: false,
            ground_pos: None,
            result: None,
            part: HitPart::Whole,
            blow: None,
        });
        caster_action_started(viewer::PLAYER, abl);
        push_body_notes(viewer::PLAYER, &[fmt_swtor::aam::RIGHT_WEAPON_FIRE]);
        if !scripted {
            app.world_mut().resource_mut::<Bolts>().0.push(BoltRequest {
                muzzle: None,
                fallback_from: muzzle,
                to: foe_at + Vec3::Y * 1.2,
                wait_secs: HIT_DELAY,
                config_id: viewer_fx::blaster::DEFAULT_BLASTER_CONFIG_ID,
                speed_m: Some(BOLT_SPEED),
                crystal_color: None,
                projectile_name: None,
                caster: Some(viewer::PLAYER),
                target: Some(FOE),
                ability: Some(abl),
                free: None,
                unseen: false,
            });
        }
        if jolts && !dodged && name.ends_with("hammer_shot") {
            // Nothing here works out what is visible, so every piece is shown.
            let world = app.world_mut();
            for mut seen in world
                .query_filtered::<&mut InheritedVisibility, With<bevy::mesh::skinning::SkinnedMesh>>()
                .iter_mut(world)
            {
                *seen = InheritedVisibility::VISIBLE;
            }
            check_skin_hits(&mut app, record, muzzle, foe_at);
        }
        let mut round_quads = 0;
        let mut last_drawn = 0;
        let mut poses: Vec<Vec<Vec3>> = Vec::new();
        let mut shots = std::collections::BTreeMap::new();
        for frame in 0..240 {
            step_app(&mut app, DT);
            for p in app.world().resource::<ProjectileOracle>().in_flight() {
                let shot = (
                    p.projectile_name.clone(),
                    p.target,
                    p.position,
                    p.target_pos,
                );
                shots.insert(p.tx_id.0, (frame, shot));
            }
            let mut systems = app.world_mut().query::<&viewer_fx::fx::FxParticleSystem>();
            let drawn = systems.iter(app.world()).map(|s| s.round_quads()).sum();
            round_quads = round_quads.max(drawn);
            if drawn > 0 {
                last_drawn = frame;
            }
            let mut bodies = app.world_mut().query::<&SkinnedBody>();
            let body = bodies.single(app.world()).expect("the foe's body");
            // A bolt jolts the part it hits, which can be a leg, so every joint
            // counts.
            let places: Vec<Vec3> = body
                .joints
                .iter()
                .filter_map(|j| Some(app.world().get::<GlobalTransform>(*j)?.translation()))
                .collect();
            poses.push(places);
        }
        if jolts && !dodged {
            eprintln!("[trace 17] {name}: shots, each when last seen: {shots:?}");
            eprintln!(
                "[trace 17] {name}: up to {round_quads} quads turned to the camera, last in frame {last_drawn}"
            );
        }
        assert!(
            jolts || round_quads == 0,
            "{name}: flat with the option off"
        );
        // Full Auto flies SWTOR's own standard bolt, one flat strip.
        assert!(
            !jolts || dodged || !name.contains("full_auto") || round_quads > 0,
            "{name}: SWTOR's bolt is not drawn, or stays flat"
        );
        // The flight takes 0.25 s, and the bolt goes when it lands.
        assert!(
            last_drawn < 30,
            "{name}: the bolt stays in its target, last seen in frame {last_drawn}"
        );
        caster_action_finished(viewer::PLAYER, true);
        set_ability_scripts(abl, Vec::new());
        (poses, scripted)
    };

    let flurry = ["abl.flurry.", "abl.smuggler."]
        .iter()
        .flat_map(|p| env.catalog.names_starting_with(p))
        .find(|n| n.to_ascii_lowercase().contains("flurry_of_bolts"))
        .expect("Flurry of Bolts");
    let mut failed = Vec::new();
    for record in [
        "npc.companion.jedi_knight.kira_carsen",
        "npc.companion.jedi_knight.t7",
        "npc.blueprints.creature.cat.manka_cat.standard",
    ] {
        for (name, weapon) in [
            ("abl.trooper.hammer_shot", ("rifle", Weapon::Rifle)),
            ("abl.trooper.full_auto", ("rifle", Weapon::Rifle)),
            ("abl.smuggler.charged_burst", ("pistol", Weapon::Pistol)),
            (flurry.as_str(), ("pistol", Weapon::Pistol)),
        ] {
            let (still, scripted) = run(record, name, weapon, false, false);
            let (jolted, _) = run(record, name, weapon, true, false);
            let (dodged, _) = run(record, name, weapon, true, true);
            // How far the joint that moves most is from its place, per frame.
            let moves = |poses: &[Vec<Vec3>]| -> Vec<Vec3> {
                let most = |(a, b): (&Vec<Vec3>, &Vec<Vec3>)| {
                    a.iter()
                        .zip(b)
                        .map(|(a, b)| *a - *b)
                        .max_by(|a, b| a.length().total_cmp(&b.length()))
                        .unwrap_or(Vec3::ZERO)
                };
                poses.iter().zip(&still).map(most).collect()
            };
            let (on, off) = (moves(&jolted), moves(&dodged));
            let first = on.iter().position(|m| m.length() > 1e-4);
            let most = on
                .iter()
                .copied()
                .max_by(|a, b| a.length().total_cmp(&b.length()))
                .unwrap();
            let after = on.last().unwrap().length();
            let ghost = off.iter().map(|m| m.length()).fold(0.0, f32::max);
            eprintln!(
                "[trace 17] {name} on {record}: scripted={scripted}, starts at {:?} s, moves a joint {most:.3?} m, {after:.4} m at the end, {ghost:.4} m when dodged",
                first.map(|f| f as f32 * DT),
            );
            // The bolt flies along z. The top of the part goes its way, and what
            // hangs below its joint goes the other way.
            if !(0.005..0.4).contains(&most.z.abs()) || after > 1e-3 || ghost > 1e-4 {
                failed.push(format!("{name} on {record}"));
            }
        }
    }
    assert!(failed.is_empty(), "no good jolt: {failed:?}");
}

/// Looks for the skin on lines from the muzzle to several heights of the body,
/// as a landing bolt does.
fn check_skin_hits(app: &mut App, record: &str, from: Vec3, stands: Vec3) {
    use viewer_bodies::SkinnedBody;
    let mut state = bevy::ecs::system::SystemState::<(
        viewer_fx::body_marks::Bodies,
        Res<Assets<Mesh>>,
        Query<&SkinnedBody>,
        Query<&GlobalTransform>,
    )>::new(app.world_mut());
    let (bodies, meshes, foe, places) = state.get(app.world()).expect("the bodies");
    let body = foe.single().expect("the foe's body");
    let mut found = 0;
    for height in [0.3f32, 0.6, 1.0, 1.3, 1.6] {
        let to = stands + Vec3::Y * height;
        let hit = viewer_fx::skin_hit::skin_hit(&bodies, &meshes, body, from, to);
        let Some(hit) = hit else {
            eprintln!("[trace 17] {record}: no skin at {height} m");
            continue;
        };
        found += 1;
        let bone = hit.bone.expect("the joint is a bone of the skeleton");
        let bones = &body.set.compiled.bone_indices;
        let (name, _) = bones.iter().find(|(_, i)| **i == bone).expect("its name");
        eprintln!(
            "[trace 17] {record}: skin at {height} m is {:.2?} on {name}",
            hit.at
        );
        let way = (to - from).normalize();
        let off = (hit.at - from).reject_from_normalized(way).length();
        assert!(off < 0.8, "{off} m beside the line");
        let joint = places.get(hit.joint).expect("the joint").translation();
        assert!(joint.distance(hit.at) < 1.5, "{name} is at {joint}");
        assert!(hit.at.distance(stands) < 3.0, "on the body");
    }
    assert!(found >= 3, "{record}: skin on {found} of 5 lines");
}

// ---------------------------------------------------------------------------
// Trace 18: the bolts that a hit script launches are drawn
// ---------------------------------------------------------------------------

/// Every quad the billboards draw: its middle, its half sides, its colour, and
/// the material that draws it.
fn drawn_quads(world: &mut World) -> Vec<(Vec3, Vec3, Vec3, Vec4, Handle<SoftParticleMaterial>)> {
    let mut q = world.query::<(&MeshMaterial3d<SoftParticleMaterial>, &Visibility)>();
    let materials = world.resource::<Assets<SoftParticleMaterial>>();
    let images = world.resource::<Assets<Image>>();
    let mut out = Vec::new();
    for (material, visible) in q.iter(world) {
        if *visible != Visibility::Visible {
            continue;
        }
        let Some(m) = materials.get(&material.0) else {
            continue;
        };
        let Some(data) = m
            .extension
            .instance_data
            .as_ref()
            .and_then(|i| images.get(i)?.data.as_ref())
        else {
            continue;
        };
        let texels: Vec<Vec4> = data
            .chunks_exact(16)
            .take(m.extension.instance_count as usize * 5)
            .map(|t| {
                let f = |i: usize| f32::from_le_bytes([t[i], t[i + 1], t[i + 2], t[i + 3]]);
                Vec4::new(f(0), f(4), f(8), f(12))
            })
            .collect();
        for t in texels.chunks_exact(5) {
            out.push((
                t[0].truncate(),
                t[1].truncate(),
                t[2].truncate(),
                t[4],
                material.0.clone(),
            ));
        }
    }
    out
}

/// Fires three shots of a burst through the script of its landing, as the game
/// does, and looks at what is drawn along the flight.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_18_the_bolts_of_a_hit_script_are_drawn() {
    use viewer_bodies::driven::{set_body_hue, set_body_weapon};
    use viewer_bodies::fx::Blow;
    const DT: f32 = 1.0 / 60.0;
    const FOE: EntityId = EntityId(1802);
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    // Far from the middle of the map, where a part without a place would be.
    let muzzle = Vec3::new(-270.0, 26.4, -200.0);
    let foe_at = muzzle + Vec3::new(0.0, -0.4, -15.0);
    for (name, weapon) in [
        ("abl.bounty_hunter.rapid_shots", ("pistol", Weapon::Pistol)),
        ("abl.trooper.hammer_shot", ("rifle", Weapon::Rifle)),
        ("abl.flurry.npc.ranged", ("rifle", Weapon::Rifle)),
    ] {
        let abl = ability_id(name);
        let plans = load_ability_plans(env, &env.humanoid_table, name, weapon.0);
        for p in &plans {
            eprintln!(
                "[trace 18] {name}: {} {:?}, launches {}",
                p.name,
                p.start,
                p.launches_projectile()
            );
        }
        set_ability_scripts(abl, plans);
        set_body_weapon(viewer::PLAYER, weapon.1);
        set_body_hue(viewer::PLAYER, Some("RED".into()));
        let mut app = build_fx_app(env.install.clone());
        let mut game = empty_game();
        game.menu.gameplay.graphics.bolt_lights = true;
        let mut me = sim::Unit::new(viewer::PLAYER, 100_000, [0; 3], false);
        me.target = Some(FOE);
        game.world.units.push(me);
        game.world
            .units
            .push(sim::Unit::new(FOE, 100_000, [0, 1_500, 0], true));
        let mut def = sim::AbilityDef::instant(abl, 100, 3_000);
        def.attack = sim::resolve::Attack::Ranged;
        game.world.abilities = vec![def];
        app.insert_resource(game);
        // Behind the shooter's shoulder, as in the game.
        let eye = muzzle + Vec3::new(1.0, 1.2, 5.0);
        spawn_camera(&mut app, eye);
        spawn_actor(&mut app, viewer::PLAYER, muzzle);
        spawn_actor(&mut app, FOE, foe_at);
        step_app(&mut app, DT);
        let cue = |on_hit: bool, index: u16, part: HitPart| FxCue {
            caster: viewer::PLAYER,
            target: Some(FOE),
            ability: abl,
            on_hit,
            ground_pos: None,
            result: on_hit.then_some(1),
            part,
            blow: on_hit.then_some(Blow {
                event: 1_800_000,
                index,
                of: 3,
            }),
        };
        {
            let mut cues = app.world_mut().resource_mut::<FxCues>();
            cues.0.push(cue(false, 0, HitPart::Whole));
            cues.0.extend((0..3).map(|i| cue(true, i, HitPart::Result)));
        }
        caster_action_started(viewer::PLAYER, abl);
        let mut shots = HashSet::new();
        let mut seen = HashSet::new();
        // How far the bolt's strip is turned around its length, per frame.
        let mut turns: Vec<f32> = Vec::new();
        // Whether the flash of the shot shows at the gun.
        let mut flash = false;
        // Where the lights of flying bolts stood after the last frame, how
        // many of them were checked, and how far the worst was off.
        let mut lights: Vec<Vec3> = Vec::new();
        let (mut lit, mut worst) = (0, 0.0f32);
        for frame in 0..90 {
            if [2, 12, 22].contains(&frame) {
                push_body_notes(viewer::PLAYER, &[fmt_swtor::aam::RIGHT_WEAPON_FIRE]);
            }
            step_app(&mut app, DT);
            let flying: Vec<(u64, Vec3)> = app
                .world()
                .resource::<ProjectileOracle>()
                .in_flight()
                .map(|p| (p.tx_id.0, p.position))
                .collect();
            // A trail must not reach back to the middle of the map.
            for fx in drawn_fx(app.world_mut()) {
                for p in &fx.points {
                    let along = (muzzle.z - p.z).clamp(0.0, 15.0);
                    let off = p.distance(muzzle.lerp(foe_at, along / 15.0));
                    assert!(off < 6.0, "{name} f{frame}: {p} is {off} m off the flight");
                }
            }
            let quads = drawn_quads(app.world_mut());
            // The list of lights is made before the effects of a frame are
            // stepped, and the quads are read after that. So a light reaches
            // the screen together with the quads of the next frame, and it has
            // to stand where its bolt's strip is then.
            for light in lights.drain(..) {
                let off = quads
                    .iter()
                    .filter(|(_, r, u, ..)| (u.length() - 0.6).abs() < 0.05 && r.length() < 0.3)
                    .map(|(mid, ..)| mid.distance(light))
                    .fold(f32::INFINITY, f32::min);
                eprintln!(
                    "[trace 18] {name} f{frame}: light at {light:.2}, {off:.3} m off its bolt"
                );
                worst = worst.max(off);
                lit += 1;
            }
            let world = app.world_mut();
            let mut q = world.query_filtered::<(
                &GlobalTransform,
                &viewer::swtor_lights::SwtorLocalLightSource,
            ), With<BoltLight>>();
            for (at, light) in q.iter(world) {
                // A light that fades belongs to a bolt that has ended.
                if light.fade == 0.0 || light.intensity < 0.599 {
                    continue;
                }
                // The gun is red.
                assert!(
                    light.color[0] == 1.0 && light.color[1] < 0.5 && light.color[2] < 0.5,
                    "{name}: the light has the gun's colour, not {:?}",
                    light.color
                );
                lights.push(at.translation());
            }
            flash |= quads.iter().any(|(c, r, u, ..)| {
                let long = r.length().max(u.length()) > 2.0 * r.length().min(u.length());
                !long && c.distance(muzzle) < 0.6
            });
            for (tx, at) in flying {
                shots.insert(tx);
                let near: Vec<_> = quads
                    .iter()
                    .filter(|(c, r, u, ..)| c.distance(at) < r.length() + u.length() + 0.3)
                    .collect();
                for (c, r, u, colour, look) in near {
                    let to_eye = (eye - *c).normalize();
                    let facing = r.cross(*u).normalize_or_zero().dot(to_eye).abs();
                    let m = app.world().resource::<Assets<SoftParticleMaterial>>();
                    let m = m.get(look).unwrap();
                    let texture = m.base.base_color_texture.as_ref().and_then(|t| {
                        let i = app.world().resource::<Assets<Image>>().get(t)?;
                        Some((i.width(), i.height(), i.data.as_ref().map(Vec::len)))
                    });
                    eprintln!(
                        "[trace 18] {name} f{frame} tx{tx} at {at:.2}: mid {c:.2} right {r:.3} up {u:.3} faces {facing:.2} colour {colour:.2} texture {texture:?} {:?}",
                        m.base.alpha_mode
                    );
                    seen.insert(tx);
                    // The strip is 0.4 m wide and 1.2 m long.
                    if (u.length() - 0.6).abs() < 0.05 && r.length() < 0.3 {
                        let way = (foe_at - muzzle).normalize();
                        assert!(u.normalize().dot(way).abs() > 0.99, "along the flight");
                        turns.push(r.normalize().dot(Vec3::Y).abs());
                    }
                }
            }
        }
        eprintln!(
            "[trace 18] {name}: {} projectiles, {} drawn",
            shots.len(),
            seen.len()
        );
        assert!(shots.len() >= 3, "{name}: every shot flies");
        assert!(flash, "{name}: the gun flashes");
        eprintln!("[trace 18] {name}: {lit} lights checked, the worst {worst:.3} m off");
        assert!(lit >= 3, "{name}: the bolts carry lights");
        assert!(worst < 0.3, "{name}: a light is {worst} m off its bolt");
        assert_eq!(
            app.world().resource::<BoltLights>().shining(),
            0,
            "{name}: every light goes out with its bolt"
        );
        assert_eq!(shots, seen, "{name}: every projectile is drawn");
        // SWTOR spins the flat strip, so it is not edge-on all the way.
        let flat = turns.iter().filter(|t| **t < 0.7).count();
        assert!(flat * 4 > turns.len(), "{name}: {flat} of {}", turns.len());
        caster_action_finished(viewer::PLAYER, true);
        set_ability_scripts(abl, Vec::new());
        set_body_hue(viewer::PLAYER, None);
    }
}

/// Every blade effect and tuning of the lightsaber workbench, on a built
/// hilt, from the picked effect to what is drawn. The game's own weapon system
/// lights the blade and puts it out.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_19_workbench_effects_and_tunings_are_drawn() {
    use saber_parts::catalog::Catalog;
    use saber_parts::design::Hilt;
    use saber_parts::effect::{BLADES, TUNINGS};
    use viewer_bodies::driven::WeaponFxAnchor;
    use viewer_bodies::{DrawnForShow, OutfitAssets, attach_outfit, holster_weapons};
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let set = Arc::new(
        body_type_set(&env.install, cached_clip_names(&env.install), "bfnnew").expect("bfnnew set"),
    );
    let parts = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/saber-parts");
    let parts = Catalog::read([parts]);
    // `OPENHERO_TRACE_SABER` picks some by their ids, with commas between them,
    // so they can run side by side. `OPENHERO_TRACE_PART=0/4` does the first of
    // every four cases, for `scripts/test-changed.py`.
    let only = std::env::var("OPENHERO_TRACE_SABER").ok();
    let (share, shares) = trace_part();
    let cases = BLADES
        .iter()
        .map(|e| (e, true))
        .chain(TUNINGS.iter().map(|e| (e, false)))
        .flat_map(|(e, blade)| [(e, blade, false), (e, blade, true)])
        .skip(share)
        .step_by(shares);
    let mut wrong = Vec::new();
    for (effect, is_blade, double) in cases {
        if only
            .as_deref()
            .is_some_and(|ids| !ids.split(',').any(|id| id == effect.id))
        {
            continue;
        }
        let mut hilt = if double {
            Hilt::double("wraith_emitter", "sentinel_shroud", None)
        } else {
            Hilt::single("vanguard_emitter", "rook_shroud", "fusion_pommel")
        };
        if is_blade {
            hilt.effect = Some(effect);
        } else {
            hilt.tuning = Some(effect);
        }
        let model = if double {
            "/resources/art/dynamic/weapon/model/dualsaber_high36_a02_v02.gr2"
        } else {
            "/resources/art/dynamic/weapon/model/saber_high36_a01_v01.gr2"
        };
        let own = if double {
            "all_dynamic_pole_saber_01"
        } else {
            "all_lightsaber_dynamic"
        };

        let mut app = build_fx_app(env.install.clone());
        app.insert_resource(empty_game());
        app.add_systems(Update, holster_weapons);
        let at = Vec3::new(210.0, -9.0, 45.0);
        spawn_camera(&mut app, at + Vec3::new(3.0, 1.5, 4.0));
        let body = spawn_actor(&mut app, EntityId(2401), at);
        let mut library = viewer::materials::Library::default();
        let part = app
            .world_mut()
            .resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
                world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                    let mut images = world.resource_mut::<Assets<Image>>();
                    let mut part = weapon_assets(
                        &env.install,
                        model,
                        "mainhand",
                        Some((own, Some("RED"), "red")),
                        &mut library,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                    .expect("the weapon's model");
                    viewer_bodies::custom_saber::refit(
                        &mut part,
                        &hilt,
                        &parts,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                    .expect("the hilt fits");
                    part
                })
            });
        let outfit = OutfitAssets {
            parts: vec![part],
            notes: Vec::new(),
            cloth: Vec::new(),
            cloth_inverse_binds: Vec::new(),
        };
        attach_outfit(
            &mut app.world_mut().commands(),
            &set,
            body,
            outfit,
            false,
            ("bfnnew", None),
        );
        app.world_mut().flush();
        // The body takes its place before the blade is lit.
        for _ in 0..30 {
            step_app(&mut app, 1.0 / 30.0);
        }

        let anchors: Vec<Entity> = {
            let world = app.world_mut();
            let mut q = world.query_filtered::<Entity, With<WeaponFxAnchor>>();
            q.iter(world).collect()
        };
        assert_eq!(anchors.len(), if double { 2 } else { 1 });
        for anchor in &anchors {
            let place = app.world().get::<GlobalTransform>(*anchor).unwrap();
            assert!(place.translation().distance(at) < 3.0, "{place:?}");
        }
        app.world_mut().entity_mut(body).insert(DrawnForShow);
        // What is drawn, by its kind: how far it reaches across the blade, below
        // the blade's start and above it, and the most points of one shape.
        let mut most = std::collections::BTreeMap::new();
        let mut sounds = std::collections::BTreeSet::new();
        for frame in 0..90 {
            step_app(&mut app, 1.0 / 30.0);
            for cue in &app.world().resource::<FxSoundQueue>().0 {
                sounds.insert(cue.start_event.clone());
            }
            if frame % 6 != 5 {
                continue;
            }
            let mut all: Vec<(Entity, Vec<Vec3>)> = drawn_fx(app.world_mut())
                .into_iter()
                .map(|d| (d.entity, d.points))
                .collect();
            // The shapes of a model hang from its node.
            let world = app.world_mut();
            let mut q = world.query_filtered::<(Entity, &Mesh3d, &GlobalTransform), (
                With<ChildOf>,
                Without<MeshMaterial3d<SoftParticleMaterial>>,
            )>();
            let up = |of: Entity| {
                std::iter::successors(Some(of), |e| world.get::<ChildOf>(*e).map(|c| c.parent()))
            };
            let meshes = world.resource::<Assets<Mesh>>();
            for (entity, mesh, place) in q.iter(world) {
                let hidden =
                    up(entity).any(|e| world.get::<Visibility>(e) == Some(&Visibility::Hidden));
                let points = meshes
                    .get(&mesh.0)
                    .and_then(|m| m.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3());
                // A new shape has its place one frame after its node.
                if let Some(points) = points
                    && !hidden
                    && *place != GlobalTransform::IDENTITY
                    && up(entity).any(|e| world.get::<FxNode>(e).is_some())
                    && all.iter().all(|(e, _)| *e != entity)
                {
                    let points = points.iter().map(|p| place.transform_point((*p).into()));
                    all.push((entity, points.collect()));
                }
            }
            // The blade's own effect is not a tuning's.
            let blade: Vec<Entity> = anchors
                .iter()
                .filter_map(|e| world.get::<WeaponFxAnchor>(*e)?.active_fx)
                .filter_map(|fx| world.get::<FxInstance>(fx))
                .flat_map(|live| live.owned_entities().to_vec())
                .collect();
            for (entity, points) in all {
                let of_blade = up(entity).any(|e| blade.contains(&e));
                // An empty shape is not seen.
                let first = points.first().copied().unwrap_or_default();
                if of_blade != is_blade || points.iter().all(|p| p.distance(first) < 1e-4) {
                    continue;
                }
                let kind = if world.get::<FxParticleSystem>(entity).is_some() {
                    "particles"
                } else if up(entity).any(|e| world.get::<FxBeam>(e).is_some()) {
                    "bolt"
                } else if world
                    .get::<MeshMaterial3d<ProjectorDecalMaterial>>(entity)
                    .is_some()
                {
                    "projector"
                } else {
                    "model"
                };
                // By the nearer of the blades.
                let [across, down, up, count] = most.entry(kind).or_insert([0.0f32; 4]);
                *count = count.max(points.len() as f32);
                for p in points {
                    let near = anchors
                        .iter()
                        .map(|e| {
                            let start = world.get::<GlobalTransform>(*e).unwrap().affine();
                            start.inverse().transform_point3(p)
                        })
                        .max_by(|a, b| a.y.total_cmp(&b.y))
                        .unwrap();
                    *across = across.max(Vec2::new(near.x, near.z).length());
                    *down = down.min(near.y);
                    *up = up.max(near.y);
                }
            }
        }
        let bolts = drawn_bolts(app.world_mut()).len();
        let world = app.world();
        let mut blades = Vec::new();
        for entity in &anchors {
            let anchor = world.get::<WeaponFxAnchor>(*entity).unwrap();
            assert!(anchor.lit);
            let of = |fx: Option<Entity>| fx.and_then(|fx| world.get::<FxInstance>(fx));
            let planes = of(anchor.active_fx).map_or(0, |live| {
                live.owned_entities()
                    .iter()
                    .filter_map(|e| world.get::<FxParticleSystem>(*e)?.blade_quad())
                    .filter(|(q, _)| q.local_tip.distance(q.local_base) > 0.8)
                    .count()
            });
            blades.push(planes);
            if of(anchor.tuning_fx).is_some() == is_blade {
                wrong.push(format!("{}: the tuning's effect", effect.id));
            }
        }
        eprintln!(
            "[trace 19] {} {} double {double}: blade planes {blades:?}, drawn {most:.2?}, bolts {bolts}, sounds {sounds:?}",
            if is_blade { "blade" } else { "tuning" },
            effect.id
        );
        // Nothing is drawn at the middle of the map, 215 m away. The flare of
        // one tuning flies more than 10 m.
        if most.values().any(|m| m[..3].iter().any(|d| d.abs() > 30.0)) {
            wrong.push(format!("{} double {double}: {most:.1?}", effect.id));
        }
        // The game has the planes of both blades on the first in some effects.
        if blades.iter().sum::<usize>() < 4 * blades.len() {
            wrong.push(format!("{} double {double}: planes {blades:?}", effect.id));
        }
        if bolts == 0 && most.is_empty() {
            wrong.push(format!("{} double {double}: nothing drawn", effect.id));
        }

        // Put away: every effect ends by itself.
        app.world_mut().entity_mut(body).remove::<DrawnForShow>();
        for _ in 0..450 {
            step_app(&mut app, 1.0 / 30.0);
        }
        let world = app.world_mut();
        let left: Vec<String> = drawn_fx(world)
            .iter()
            .filter_map(|d| Some(world.get::<Name>(d.entity)?.to_string()))
            .collect();
        eprintln!("[trace 19]     when it is out: {left:?}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The share of a long trace to do, from `OPENHERO_TRACE_PART`: `0/4` is the
/// first of every four cases.
fn trace_part() -> (usize, usize) {
    let (share, shares) = std::env::var("OPENHERO_TRACE_PART").map_or((0, 1), |text| {
        let (part, parts) = text.split_once('/').expect("a part and a count");
        let read = |n: &str| n.parse::<usize>().expect("a number");
        (read(part), read(parts))
    });
    assert!(share < shares, "part {share} of {shares}");
    (share, shares)
}

/// Every blade effect of the workbench is lit, swung by a walking character
/// and put out, in each hand, with flat and with round blades. Every plane of
/// a blade moves with the hilt. The Unstable Arbiter's blade grows on a node
/// that is removed when the blade is lit, and its planes stayed in the air.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_20_no_blade_stays_in_the_air() {
    use saber_parts::effect::BLADES;
    use viewer_fx::fx::{BladeQuad, RoundBlades, SaberBladeMaterial, round_blades, stop_world_fx};
    const DT: f32 = 1.0 / 60.0;
    /// The frame in which the blade is put out. The longest ignition takes 0.8
    /// seconds.
    const OUT: usize = 120;
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let only = std::env::var("OPENHERO_TRACE_SABER").ok();
    let (share, shares) = trace_part();
    let mut wrong = Vec::new();
    for (effect, double, round) in BLADES
        .iter()
        .flat_map(|e| [(e, false), (e, true)])
        .flat_map(|(e, double)| [(e, double, false), (e, double, true)])
        .skip(share)
        .step_by(shares)
    {
        if only
            .as_deref()
            .is_some_and(|ids| !ids.split(',').any(|id| id == effect.id))
        {
            continue;
        }
        let case = format!("{} double {double} round {round}", effect.id);
        let mut app = build_fx_app(env.install.clone());
        app.init_resource::<RoundBlades>()
            .init_resource::<Assets<SaberBladeMaterial>>()
            .add_systems(PostUpdate, round_blades.after(step_particle_systems));
        app.world_mut().resource_mut::<RoundBlades>().without_game = round;
        let at = Vec3::new(210.0, -9.0, 45.0);
        spawn_camera(&mut app, at + Vec3::new(3.0, 1.5, 9.0));
        let who = EntityId(2501);
        let body = spawn_actor(&mut app, who, at);
        let hands = [("RIGHT", 0.4), ("LEFT", -0.4)].map(|(hand, x)| {
            let anchor = app
                .world_mut()
                .spawn((
                    Transform::from_xyz(x, 1.0, 0.0),
                    GlobalTransform::default(),
                    Visibility::Visible,
                    ChildOf(body),
                ))
                .id();
            (hand, anchor)
        });
        step_app(&mut app, DT);
        let play = |app: &mut App, params: &dyn Fn(&str) -> Vec<(String, String)>| {
            hands.map(|(hand, anchor)| {
                let fx = spawn_weapon_fx(
                    &mut app.world_mut().commands(),
                    &env.install,
                    hue_table(&env.install),
                    effect.file(double),
                    Some("RED"),
                    &params(hand),
                    who,
                    anchor,
                )
                .expect("the blade's effect");
                app.world_mut().flush();
                fx
            })
        };
        let lit = play(&mut app, &|hand| {
            viewer_bodies::weapon_on_params(false, hand)
        });

        let mut before: std::collections::HashMap<Entity, BladeQuad> = Default::default();
        let (mut moved, mut stuck, mut far) = (0, 0, 0.0f32);
        let mut layers = 0;
        for frame in 0..OUT + 330 {
            if frame == OUT {
                // As the weapon system puts a blade out.
                for fx in lit {
                    stop_world_fx(&mut app.world_mut().commands(), fx);
                }
                play(&mut app, &|hand| {
                    vec![
                        ("OFF".to_string(), "TRUE".to_string()),
                        ("WEAPONHAND".to_string(), hand.to_string()),
                    ]
                });
            }
            // The character walks at 3 m/s and turns, so the hilts swing.
            let time = frame as f32 * DT;
            *app.world_mut().get_mut::<Transform>(body).unwrap() =
                Transform::from_translation(at + Vec3::X * 3.0 * time)
                    .with_rotation(Quat::from_rotation_z((time * 9.0).sin()));
            step_app(&mut app, DT);

            let hilts = hands.map(|(_, anchor)| {
                let place = app.world().get::<GlobalTransform>(anchor).unwrap();
                place.translation()
            });
            let near = |p: Vec3| hilts.iter().map(|h| h.distance(p)).fold(f32::MAX, f32::min);
            let world = app.world_mut();
            let now: std::collections::HashMap<Entity, BladeQuad> = world
                .query::<(Entity, &FxParticleSystem)>()
                .iter(world)
                .filter_map(|(e, sys)| Some((e, sys.blade_quad()?.0)))
                .filter(|(_, q)| q.base.distance(q.tip) > 0.8)
                .collect();
            for (entity, q) in &now {
                far = far.max(near(q.base).min(near(q.tip)));
                if let Some(old) = before.get(entity) {
                    let still = old.base.distance(q.base) < 1e-3 && old.tip.distance(q.tip) < 1e-3;
                    if still {
                        stuck += 1;
                    } else {
                        moved += 1;
                    }
                }
            }
            before = now;
            layers = layers.max(world.resource::<RoundBlades>().layers);
        }
        let left = before.len();
        let round_left = app.world().resource::<RoundBlades>().layers;
        eprintln!(
            "[trace 20] {case}: {moved} planes moved, {stuck} stood still, at most {far:.2} m from a hilt, {layers} round layers, {left} planes and {round_left} layers left"
        );
        if moved == 0 || (round && layers == 0) {
            wrong.push(format!("{case}: no blade is drawn"));
        }
        if stuck > 0 || far > 1.0 {
            wrong.push(format!(
                "{case}: {stuck} still planes, {far:.2} m from a hilt"
            ));
        }
        if left > 0 {
            wrong.push(format!("{case}: {left} planes are left when it is out"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Gives a body its weapons: the slot, the model's file name and the effect.
fn arm(app: &mut App, set: &Arc<AnimationSet>, body: Entity, weapons: &[(&str, &str, &str)]) {
    use viewer_bodies::{OutfitAssets, attach_outfit};
    let env = live_env();
    let mut library = viewer::materials::Library::default();
    let parts = app
        .world_mut()
        .resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                let mut images = world.resource_mut::<Assets<Image>>();
                weapons
                    .iter()
                    .map(|(slot, model, spec)| {
                        weapon_assets(
                            &env.install,
                            &format!("/resources/art/dynamic/weapon/model/{model}.gr2"),
                            slot,
                            Some((*spec, Some("RED"), "red")),
                            &mut library,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                        )
                        .expect(model)
                    })
                    .collect()
            })
        });
    let outfit = OutfitAssets {
        parts,
        notes: Vec::new(),
        cloth: Vec::new(),
        cloth_inverse_binds: Vec::new(),
    };
    attach_outfit(
        &mut app.world_mut().commands(),
        set,
        body,
        outfit,
        false,
        ("bfnnew", None),
    );
    app.world_mut().flush();
}

/// Plays the effect of one blade's anchor, as the weapon system does.
fn play_weapon_fx(
    app: &mut App,
    who: EntityId,
    anchor: Entity,
    params: &[(String, String)],
) -> Entity {
    use viewer_bodies::driven::WeaponFxAnchor;
    let env = live_env();
    let look = app.world().get::<WeaponFxAnchor>(anchor).unwrap().clone();
    let fx = spawn_weapon_fx(
        &mut app.world_mut().commands(),
        &env.install,
        hue_table(&env.install),
        &look.fx_spec,
        Some("RED"),
        params,
        who,
        anchor,
    )
    .expect("the weapon's effect");
    app.world_mut().flush();
    app.world_mut().entity_mut(fx).insert(look.points);
    fx
}

/// The corners of an entity's mesh in the world.
fn mesh_corners(world: &World, entity: Entity) -> Vec<Vec3> {
    let place = world.get::<GlobalTransform>(entity).unwrap();
    let mesh = &world.get::<Mesh3d>(entity).unwrap().0;
    let mesh = world.resource::<Assets<Mesh>>().get(mesh);
    mesh.and_then(|m| m.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3())
        .unwrap_or_default()
        .iter()
        .map(|p| place.transform_point((*p).into()))
        .collect()
}

/// The glow that a weapon's projectors lay on its own metal is on that weapon,
/// inside the projector's box, and on no other. It goes to the holster with
/// the weapon and ends with the effect.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_21_weapon_projectors_paint_their_own_weapon() {
    use viewer_bodies::SkinnedBody;
    use viewer_bodies::driven::WeaponFxAnchor;
    use viewer_fx::fx::stop_world_fx;
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let set = Arc::new(
        body_type_set(&env.install, cached_clip_names(&env.install), "bfnnew").expect("bfnnew set"),
    );
    // The model, its effect, and whether the picture's box is on the hilt and
    // on the effect's moving parts.
    let cases = [
        (
            "vibroblade_mtx03_a01_v01",
            "mtx/vibroblade_mtx03_a01_v01",
            true,
            false,
        ),
        (
            "electroblade_mtx21_a01_v01",
            "mtx/mtx_electroblade_mtx21_a01_v01",
            true,
            false,
        ),
        (
            "electroblade_mtx31_a01_v01",
            "electroblade_mtx31_a01_v01",
            true,
            false,
        ),
        (
            "electroblade_mtx54_a01_v01",
            // Its glow is for the flintlock of the rifle it was made after,
            // which this weapon never shows.
            "mtx/mtx_electroblade_mtx54_a01_v01",
            false,
            false,
        ),
        (
            "electroblade_mtx56_a01_v01",
            "mtx/electroblade_mtx56_a01_v01",
            true,
            true,
        ),
        (
            "electroblade_mtx57_a01_v01",
            "mtx/electroblade_mtx57_a01_v01",
            true,
            false,
        ),
        (
            "electrostaff_mtx22_a01_v01",
            "mtx/mtx_electrostaff_mtx22_a01_v01",
            false,
            true,
        ),
        (
            "electrostaff_mtx30_a01_v01",
            "mtx/electrostaff_tarnux_a01_v01",
            true,
            true,
        ),
        (
            "electrostaff_mtx31_a01_v01",
            "mtx/mtx_electrostaff_mtx31_a01_v01",
            true,
            false,
        ),
        (
            "electrostaff_mtx56_a01_v01",
            "mtx/electrostaff_mtx56_a01_v01",
            true,
            true,
        ),
        (
            "electrostaff_mtx57_a01_v01",
            "mtx/electrostaff_mtx57_a01_v01",
            true,
            false,
        ),
        (
            "saber_mtx55_a01_v01",
            "mtx/mtx_saber_mtx55_a01_v01",
            true,
            false,
        ),
        (
            "dualsaber_mtx55_a01_v01",
            "mtx/mtx_dualsaber_mtx55_a01_v01",
            true,
            false,
        ),
    ];
    let (share, shares) = trace_part();
    let mut wrong = Vec::new();
    for (model, spec, on_hilt, on_parts) in cases.into_iter().skip(share).step_by(shares) {
        let mut app = build_fx_app(env.install.clone());
        let at = Vec3::new(210.0, -9.0, 45.0);
        spawn_camera(&mut app, at + Vec3::new(3.0, 1.5, 4.0));
        let who = EntityId(2601);
        let body = spawn_actor(&mut app, who, at);
        let double = model.starts_with("electrostaff") || model.starts_with("dualsaber");
        let both = [("mainhand", model, spec), ("offhand", model, spec)];
        arm(
            &mut app,
            &set,
            body,
            if double { &both[..1] } else { &both },
        );
        step_app(&mut app, 1.0 / 30.0);

        // Only the weapon in the main hand is lit.
        let world = app.world_mut();
        let anchors: Vec<Entity> = world
            .query::<(Entity, &WeaponFxAnchor)>()
            .iter(world)
            .filter(|(_, a)| a.hand == "RIGHT")
            .map(|(e, _)| e)
            .collect();
        assert!(!anchors.is_empty(), "{model}");
        let hand = world.get::<ChildOf>(anchors[0]).unwrap().parent();
        let own: Vec<Entity> = world
            .get::<SkinnedBody>(body)
            .unwrap()
            .melee_pieces
            .iter()
            .copied()
            .filter(|e| world.get::<ChildOf>(*e).is_some_and(|c| c.parent() == hand))
            .collect();
        let lit: Vec<Entity> = anchors
            .iter()
            .map(|anchor| {
                let params = viewer_bodies::weapon_on_params(false, "RIGHT");
                play_weapon_fx(&mut app, who, *anchor, &params)
            })
            .collect();

        // The most corners in a box: on the hilt, on the parts, elsewhere.
        let painted = |app: &mut App| {
            let world = app.world_mut();
            let all: Vec<(Entity, Entity, Handle<ProjectorDecalMaterial>)> = world
                .query_filtered::<(Entity, &ChildOf, &MeshMaterial3d<ProjectorDecalMaterial>), With<FxDecalOverlay>>()
                .iter(world)
                .map(|(e, on, look)| (e, on.parent(), look.0.clone()))
                .collect();
            let looks = world.resource::<Assets<ProjectorDecalMaterial>>();
            let mut most = [0usize; 3];
            for (entity, on, look) in &all {
                let to_box = looks.get(look).unwrap().extension.world_to_proj;
                let inside = mesh_corners(world, *entity)
                    .into_iter()
                    .filter(|p| to_box.transform_point3(*p).abs().max_element() <= 1.0)
                    .count();
                let kind = if own.contains(on) {
                    0
                } else if world.get::<FxNode>(*on).is_some() {
                    1
                } else {
                    2
                };
                // A picture anywhere else is wrong wherever its box is.
                most[kind] = most[kind].max(if kind == 2 { 1 } else { inside });
            }
            (all.len(), most)
        };
        let mut most = [0usize; 3];
        for _ in 0..150 {
            step_app(&mut app, 1.0 / 30.0);
            let (_, now) = painted(&mut app);
            for (most, now) in most.iter_mut().zip(now) {
                *most = (*most).max(now);
            }
        }
        // The weapon goes to its socket. Its glow and the boxes go with it.
        let world = app.world_mut();
        let homes = world.get::<SkinnedBody>(body).unwrap().weapon_homes.clone();
        for (piece, _, socket) in homes {
            world.entity_mut(socket).add_child(piece);
        }
        // Some boxes grow from nothing again and again, for 3 seconds each.
        let (mut count, mut stowed) = (0, [0usize; 3]);
        for frame in 0..100 {
            step_app(&mut app, 1.0 / 30.0);
            if frame < 3 {
                continue;
            }
            let (pictures, now) = painted(&mut app);
            count = pictures;
            for (most, now) in stowed.iter_mut().zip(now) {
                *most = (*most).max(now);
            }
        }
        for fx in lit {
            stop_world_fx(&mut app.world_mut().commands(), fx);
        }
        // A stopped effect is gone after 5 seconds at the latest.
        for _ in 0..200 {
            step_app(&mut app, 1.0 / 30.0);
        }
        let (left, _) = painted(&mut app);
        eprintln!(
            "[trace 21] {model}: corners in the box {most:?}, at the socket {stowed:?} of {count} pictures, {left} left"
        );
        if (on_hilt && most[0] == 0) || (on_parts && most[1] == 0) {
            wrong.push(format!("{model}: not painted, {most:?}"));
        }
        if most[2] > 0 || stowed[2] > 0 {
            wrong.push(format!("{model}: something else is painted"));
        }
        if !on_hilt && !on_parts {
            if count > 0 {
                wrong.push(format!("{model}: painted, {count} pictures"));
            }
        } else if stowed[0] + stowed[1] == 0 {
            wrong.push(format!("{model}: the glow is lost at the socket"));
        }
        if left > 0 {
            wrong.push(format!("{model}: {left} pictures are left"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The Classic Vibrosword's blade is a part of its effect. It slides 0.29 m out
/// of the hilt when the weapon is drawn and back when it is put away.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_22_the_classic_vibrosword_deploys() {
    use viewer_bodies::driven::WeaponFxAnchor;
    use viewer_fx::fx::stop_world_fx;
    const DT: f32 = 1.0 / 60.0;
    /// How far the tip is up the weapon with the blade in and out, in metres.
    const IN: f32 = 0.857;
    const OUT: f32 = 1.147;
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let set = Arc::new(
        body_type_set(&env.install, cached_clip_names(&env.install), "bfnnew").expect("bfnnew set"),
    );
    let mut app = build_fx_app(env.install.clone());
    let at = Vec3::new(210.0, -9.0, 45.0);
    spawn_camera(&mut app, at + Vec3::new(3.0, 1.5, 4.0));
    let who = EntityId(2701);
    let body = spawn_actor(&mut app, who, at);
    let model = "electroblade_mtx01_a01_v01";
    let spec = "mtx/mtx_electroblade_mtx01_a01_v01";
    arm(&mut app, &set, body, &[("mainhand", model, spec)]);
    step_app(&mut app, DT);
    let world = app.world_mut();
    let (anchor, points) = world
        .query::<(Entity, &WeaponFxAnchor)>()
        .iter(world)
        .map(|(e, a)| (e, a.points.clone()))
        .next()
        .expect("the weapon's anchor");
    let (_, whole) = points
        .points
        .iter()
        .find(|(name, _)| name.is_empty())
        .expect("the weapon itself");
    // The reach of each blade up the weapon, and how far it is from its middle.
    let blades = |app: &mut App| -> Vec<(f32, f32)> {
        let world = app.world_mut();
        let meshes: Vec<Entity> = world
            .query_filtered::<Entity, (
                With<Mesh3d>,
                Without<FxDecalOverlay>,
                Without<MeshMaterial3d<SoftParticleMaterial>>,
            )>()
            .iter(world)
            .collect();
        let world: &World = world;
        let up = |of: Entity| {
            std::iter::successors(Some(of), move |e| {
                world.get::<ChildOf>(*e).map(|c| c.parent())
            })
        };
        let weapon = world.get::<GlobalTransform>(*whole).unwrap().affine();
        let to_weapon = weapon.inverse();
        meshes
            .into_iter()
            // A new node has its place a frame later.
            .filter(|e| up(*e).skip(1).any(|e| world.get::<FxNode>(e).is_some()))
            .filter(|e| *world.get::<GlobalTransform>(*e).unwrap() != GlobalTransform::IDENTITY)
            .map(|e| {
                let corners = mesh_corners(world, e);
                let corners = corners.into_iter().map(|p| to_weapon.transform_point3(p));
                corners.fold((0.0f32, 0.0f32), |(reach, aside), p| {
                    (reach.max(-p.z), aside.max(p.truncate().length()))
                })
            })
            .collect()
    };
    let run = |app: &mut App, secs: f32| {
        for _ in 0..(secs / DT) as usize {
            step_app(app, DT);
        }
    };
    let check = |app: &mut App, when: &str, want: f32| {
        let now = blades(app);
        eprintln!("[trace 22] {when}: {now:.3?}");
        assert!(!now.is_empty(), "{when}: there is no blade");
        for (reach, aside) in now {
            assert!((reach - want).abs() < 0.01, "{when}: the tip is at {reach}");
            assert!(aside < 0.15, "{when}: the blade is {aside} m aside");
        }
    };

    let on = viewer_bodies::weapon_on_params(false, "RIGHT");
    let lit = play_weapon_fx(&mut app, who, anchor, &on);
    run(&mut app, 0.4);
    check(&mut app, "before it slides", IN);
    run(&mut app, 1.1);
    check(&mut app, "drawn", OUT);

    stop_world_fx(&mut app.world_mut().commands(), lit);
    let off: [(String, String); 2] =
        [("OFF", "TRUE"), ("WEAPONHAND", "RIGHT")].map(|(k, v)| (k.into(), v.into()));
    play_weapon_fx(&mut app, who, anchor, &off);
    run(&mut app, 1.5);
    check(&mut app, "put away", IN);
}

/// Every blade effect and tuning on the lightsaber workbench's own stage, by
/// the functions the workbench lights them with. All they draw is on the
/// workbench's layer and near its stage, they make no sound, and nothing is
/// left once the blade is taken down.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_23_workbench_blades_stay_on_their_stage() {
    use bevy::camera::visibility::RenderLayers;
    use saber_parts::design::Hilt;
    use saber_parts::effect::{BLADES, TUNINGS};
    use viewer_bodies::custom_saber::{DrawnApart, built_blades, light_apart, place_apart};
    use viewer_bodies::driven::WeaponFxAnchor;
    use viewer_fx::fx::{
        FxPointLight, RoundBlades, SaberBladeMaterial, clear_apart, keep_apart, round_blades,
    };
    const DT: f32 = 1.0 / 60.0;
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let only = std::env::var("OPENHERO_TRACE_SABER").ok();
    let (share, shares) = trace_part();
    let cases = BLADES
        .iter()
        .map(|e| (e, true))
        .chain(TUNINGS.iter().map(|e| (e, false)))
        .flat_map(|(e, blade)| [(e, blade, false), (e, blade, true)])
        .flat_map(|(e, blade, double)| [(e, blade, double, false), (e, blade, double, true)])
        .skip(share)
        .step_by(shares);
    let mut wrong = Vec::new();
    for (effect, is_blade, double, round) in cases {
        if only
            .as_deref()
            .is_some_and(|ids| !ids.split(',').any(|id| id == effect.id))
        {
            continue;
        }
        let case = format!("{} double {double} round {round}", effect.id);
        let mut app = build_fx_app(env.install.clone());
        app.init_resource::<RoundBlades>()
            .init_resource::<Assets<SaberBladeMaterial>>()
            .add_systems(
                PostUpdate,
                (
                    keep_apart.after(step_fx_instances).before(step_fx),
                    (keep_apart, round_blades)
                        .chain()
                        .after(step_particle_systems),
                ),
            );
        let mut game = empty_game();
        game.menu.gameplay.graphics.round_sabers = round;
        app.insert_resource(game);
        spawn_camera(&mut app, Vec3::new(3.0, 1.5, 4.0));
        let stage = Vec3::new(0.0, -1000.0, 0.0);
        let camera = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                Transform::from_translation(stage + Vec3::Z * 4.0),
            ))
            .id();
        let root = app
            .world_mut()
            .spawn((Transform::from_translation(stage), Visibility::Visible))
            .id();
        let mut hilt = if double {
            Hilt::double("wraith_emitter", "sentinel_shroud", None)
        } else {
            Hilt::single("vanguard_emitter", "rook_shroud", "fusion_pommel")
        };
        if is_blade {
            hilt.effect = Some(effect);
        } else {
            hilt.tuning = Some(effect);
        }
        let starts: &[(f32, bool)] = if double {
            &[(0.2, true), (-0.2, false)]
        } else {
            &[(0.15, true)]
        };
        let apart = DrawnApart {
            layers: RenderLayers::layer(7),
            camera,
        };
        let blades = built_blades(&hilt, starts, None, false);
        let (anchors, points) = place_apart(&mut app.world_mut().commands(), root, &blades, &apart);
        app.world_mut().flush();
        for anchor in &anchors {
            // The test has no visibility systems.
            app.world_mut()
                .entity_mut(*anchor)
                .insert(InheritedVisibility::VISIBLE);
        }
        step_app(&mut app, DT);
        for entity in &anchors {
            let mut anchor = app.world().get::<WeaponFxAnchor>(*entity).unwrap().clone();
            light_apart(
                &mut app.world_mut().commands(),
                &env.install,
                *entity,
                &mut anchor,
                &apart,
                false,
            );
            app.world_mut().flush();
            assert!(anchor.active_fx.is_some(), "{case}: no effect");
            assert_eq!(anchor.tuning_fx.is_some(), !is_blade, "{case}");
            app.world_mut().entity_mut(*entity).insert(anchor);
        }

        let (mut most, mut lights, mut astray, mut far) = (0, 0, 0, 0.0f32);
        let mut sounds = 0;
        let mut shines = false;
        let mut strays: Vec<Entity> = Vec::new();
        for _ in 0..120 {
            step_app(&mut app, DT);
            let world = app.world_mut();
            let queue = &world.resource::<FxSoundQueue>().0;
            sounds += queue.iter().filter(|s| !s.start_event.is_empty()).count();
            let mut all = world.query_filtered::<(Option<&RenderLayers>, Has<FxPointLight>), Or<(
                With<Mesh3d>,
                With<FxPointLight>,
            )>>();
            let (mut now, mut lit) = (0, 0);
            for (layers, light) in all.iter(world) {
                now += 1;
                lit += usize::from(light);
                astray += usize::from(layers != Some(&apart.layers));
            }
            (most, lights) = (most.max(now), lights.max(lit));
            shines = world.resource::<RoundBlades>().layers > 0;
            let mut now = Vec::new();
            for drawn in drawn_fx(world) {
                shines = true;
                let away = drawn.points.iter().map(|p| p.distance(stage));
                let away = away.fold(0.0, f32::max);
                // A new shape is at the origin of the world until the end of
                // its first frame, out of the workbench camera's sight.
                if away > 100.0 && !strays.contains(&drawn.entity) {
                    now.push(drawn.entity);
                } else {
                    far = far.max(away);
                }
            }
            strays = now;
        }
        for entity in anchors.into_iter().chain(points) {
            app.world_mut().entity_mut(entity).despawn();
        }
        clear_apart(app.world_mut());
        step_app(&mut app, DT);
        step_app(&mut app, DT);
        let world = app.world_mut();
        let mut all =
            world.query_filtered::<(), Or<(With<Mesh3d>, With<FxNode>, With<FxInstance>)>>();
        let left = all.iter(world).count();
        eprintln!(
            "[trace 23] {case}: {most} shapes at most, {lights} lights, {astray} off the layer, \
             {far:.2} m from the stage, {sounds} sounds, {left} left behind"
        );
        // It must still be there after two seconds.
        if !shines || most == 0 || astray > 0 || far > 10.0 || sounds > 0 || left > 0 {
            wrong.push(case);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

// ---------------------------------------------------------------------------
// Trace 24: The effects that stand in the rooms of the Esseles and of Tython
// ---------------------------------------------------------------------------
/// Starts each effect as `viewer_area::area_stream::room_effects` does, at its
/// real place, turn and scale. It has to be drawn and heard there, and nothing
/// may be left of it after it was stopped.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_24_room_effects_stand_in_their_place_and_go() {
    struct Case {
        spec: &'static str,
        at: Vec3,
        yaw_deg: f32,
        scale: Vec3,
        drawn: bool,
        sound: bool,
    }
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let case = |spec, at: [f32; 3], yaw_deg, scale: [f32; 3], drawn, sound| Case {
        spec,
        at: Vec3::from(at),
        yaw_deg,
        scale: Vec3::from(scale),
        drawn,
        sound,
    };
    let cases = [
        // The hangar's force field. Its sound list is empty.
        case(
            "environments/space/transition_arcs/imp_revan_arc_1_repship/env_imp_blue_forcefield.fxspec",
            [145.0, -1.0, 185.2],
            -90.0,
            [1.039, 0.98, 1.0],
            true,
            false,
        ),
        // The hallway after the attack.
        case(
            "environments/alderaan/env_ald_damage_fire_02",
            [-38.77, -49.93, 115.34],
            0.0,
            [2.306; 3],
            true,
            true,
        ),
        case(
            "environments/all/env_all_pipe_steam.fxspec",
            [-61.78, -49.55, 109.44],
            0.0,
            [1.142; 3],
            true,
            true,
        ),
        // The battle outside the ship is only heard.
        case(
            "worlddesign/flashpoint/republic_ambient_battle.fxspec",
            [-3.6, -15.57, 211.63],
            0.0,
            [0.767; 3],
            false,
            true,
        ),
        // The ground mist of Tython.
        case(
            "env_tyt_mist",
            [40.0, 5.0, -60.0],
            30.0,
            [1.0; 3],
            true,
            false,
        ),
    ];
    for case in cases {
        let name = case.spec;
        let fx = swtor_combat_data::fx::resolve(&env.install, name, false)
            .unwrap_or_else(|| panic!("{name} resolves"));
        let mut app = build_fx_app(env.install.clone());
        spawn_camera(&mut app, case.at + Vec3::new(0.0, 2.0, 12.0));
        let place = Transform::from_translation(case.at)
            .with_rotation(Quat::from_rotation_y(case.yaw_deg.to_radians()))
            .with_scale(case.scale);
        let mut commands = app.world_mut().commands();
        let marker = commands.spawn((place, Visibility::default())).id();
        let caster = viewer_bodies::fx::actor_fx_id(&mut commands, marker, None);
        let instance = commands
            .spawn(viewer_bodies::fx::PendingFxSpawn {
                spec: Arc::new(fx),
                caster,
                target: None,
                ability: AbilityId(0),
                ground_pos: None,
                anchor_override: None,
                target_entity: None,
                takes_caster_scale: true,
                is_weapon: false,
            })
            .id();
        app.world_mut().flush();

        let (mut points, mut sounds) = (Vec::new(), Vec::new());
        for _ in 0..40 {
            step_app(&mut app, 0.1);
            points.extend(drawn_fx(app.world_mut()).into_iter().flat_map(|d| d.points));
            let queue = &mut app.world_mut().resource_mut::<FxSoundQueue>().0;
            let started = queue.drain(..).filter(|s| !s.start_event.is_empty());
            sounds.extend(started.map(|s| (s.start_event, s.world_pos)));
        }
        assert_eq!(!points.is_empty(), case.drawn, "{name} is drawn");
        assert_eq!(
            !sounds.is_empty(),
            case.sound,
            "{name} is heard: {sounds:?}"
        );
        let away = |p: Vec3| p.distance(case.at);
        let low = points.iter().copied().fold(Vec3::MAX, Vec3::min) - case.at;
        let high = points.iter().copied().fold(Vec3::MIN, Vec3::max) - case.at;
        println!("{name}: from {low:.2} to {high:.2} around its place");
        let farthest = points.iter().copied().map(away).fold(0.0, f32::max);
        println!(
            "{name}: {} points, up to {farthest:.2} m away, sounds {sounds:?}",
            points.len()
        );
        // The corners of a large quad are far away, such as 45 m for the lines
        // of the force field. What is drawn has to lie around the place.
        if case.drawn {
            let slack = Vec3::splat(3.0);
            assert!(
                low.cmple(slack).all() && high.cmpge(-slack).all() && farthest < 60.0,
                "{name} stands in its place"
            );
        }
        for (event, at) in &sounds {
            let at = at.unwrap_or_else(|| panic!("{event} has a place"));
            assert!(away(at) < 10.0, "{event} sounds in its place: {at}");
        }

        if app.world().get_entity(instance).is_ok() {
            let mut commands = app.world_mut().commands();
            viewer_bodies::fx::stop_world_fx(&mut commands, instance);
            app.world_mut().flush();
        }
        for _ in 0..200 {
            step_app(&mut app, 0.1);
        }
        assert!(app.world().get_entity(instance).is_err(), "{name} is over");
        assert!(
            drawn_fx(app.world_mut()).is_empty(),
            "nothing of {name} is left"
        );
    }
}

// ---------------------------------------------------------------------------
// Trace 25: The guns of the cruiser outside the Esseles
// ---------------------------------------------------------------------------
/// The cruiser's guns are about 4.5 km from the bridge, and each bolt is an
/// effect of its own that a particle starts. The bridge door is the middle of
/// the area, where the bolts stood while the budget refused their guns. SWTOR
/// draws no particle more than 200 m from the camera, so the bolts themselves show
/// only to a camera near the guns.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_25_bolts_of_a_far_ship_stay_at_its_guns() {
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let name = "environments/all/env_all_red_blasterbolt_large.fxspec";
    let fx = swtor_combat_data::fx::resolve(&env.install, name, false)
        .unwrap_or_else(|| panic!("{name} resolves"));
    let fx = Arc::new(fx);
    let first_gun = Vec3::new(-3806.0, 366.0, -2338.0);
    let bridge = Vec3::new(0.0, 3.0, 25.0);
    let near = first_gun + Vec3::new(75.0, 20.0, 90.0);
    for (in_room, camera) in [(true, near), (true, bridge), (false, bridge)] {
        let mut app = build_fx_app(env.install.clone());
        spawn_camera(&mut app, camera);
        let mut commands = app.world_mut().commands();
        for gun in 0..16 {
            let at = first_gun + Vec3::X * (gun as f32 * 10.0);
            let marker = commands
                .spawn((Transform::from_translation(at), Visibility::default()))
                .id();
            let caster = viewer_bodies::fx::actor_fx_id(&mut commands, marker, None);
            commands.spawn(viewer_bodies::fx::PendingFxSpawn {
                spec: fx.clone(),
                caster,
                target: None,
                ability: AbilityId(0),
                ground_pos: None,
                anchor_override: None,
                target_entity: None,
                takes_caster_scale: in_room,
                is_weapon: false,
            });
        }
        app.world_mut().flush();

        let (mut drawn, mut nearest, mut farthest) = (0, f32::MAX, 0.0f32);
        for _ in 0..240 {
            step_app(&mut app, 0.05);
            for point in drawn_fx(app.world_mut()).into_iter().flat_map(|d| d.points) {
                drawn += 1;
                nearest = nearest.min(point.length());
                farthest = farthest.max(point.distance(first_gun));
            }
        }
        println!(
            "in a room {in_room}: {drawn} points, {nearest:.0} m from the bridge door at the nearest, up to {farthest:.0} m from the first gun"
        );
        assert!(nearest > 1000.0, "no bolt is drawn near the bridge");
        if camera == near {
            assert!(drawn > 0, "the bolts of a room's effect are drawn");
            assert!(farthest < 2000.0, "the bolts stay near their guns");
        }
    }
}

// ---------------------------------------------------------------------------
// Trace 26: Impacts on droids play where the weapon touched them
// ---------------------------------------------------------------------------
/// A Jedi Knight swings real abilities at a small droid, a battle droid and a
/// large war droid, near and from the end of a melee attack's reach. A rifle
/// shoots at each of them too. The clips, the scripts and the effects run in the
/// engine's own systems. Every impact has to start on the droid's skin, and the
/// impacts of the abilities must not all be in one place.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_26_impacts_play_where_the_weapon_touched_the_droid() {
    use viewer_bodies::driven::{Ask, BOLT_SPEED, BoltRequest, HIT_DELAY, Wait, set_body_weapon};
    use viewer_bodies::{SkinnedBody, animate_skinned_bodies, attach_drivers, saber_blades};
    const DT: f32 = 1.0 / 60.0;
    const FOE: EntityId = EntityId(2602);
    const KNIGHT: &str = "npc.companion.jedi_knight.kira_carsen";
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();

    // Where the impacts of one attack are, as seen from the droid's feet.
    let run = |record: &str, name: &str, apart: f32| -> Vec<Vec3> {
        let shoots = name.contains("trooper");
        let abl = ability_id(name);
        let weapon = if shoots { "rifle" } else { "saber" };
        set_ability_scripts(
            abl,
            load_ability_plans(env, &env.humanoid_table, name, weapon),
        );
        let mut app = build_fx_app(env.install.clone());
        app.init_resource::<Assets<viewer_fx::blaster::BlasterBoltMaterial>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .init_resource::<viewer::state::CutsceneState>()
            .init_resource::<viewer::Walk>()
            .init_resource::<viewer_bodies::ClipClock>()
            .init_resource::<viewer_bodies::driven::DefeatRagdolls>()
            .init_resource::<viewer_fx::bolt_hits::BoltHits>()
            .insert_resource(viewer::state::AreaMaterials {
                install: env.install.clone(),
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false,
                draw_distance: 0.0,
                prop_budget: 0,
                decode_budget: 0,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .add_systems(
                Update,
                (attach_drivers, viewer_fx::release_held_hits)
                    .chain()
                    .before(spawn_fx),
            )
            .add_systems(
                Update,
                (animate_skinned_bodies, saber_blades, viewer_fx::fly_bolts)
                    .chain()
                    .after(watch_activations)
                    .before(end_appearances),
            )
            .add_systems(
                PostUpdate,
                (
                    viewer_bodies::bind_skins.before(TransformSystems::Propagate),
                    viewer_fx::fx::place_on_skin
                        .after(TransformSystems::Propagate)
                        .before(step_fx_instances),
                ),
            );
        let foe_at = Vec3::new(0.0, 0.0, -apart);
        let mut game = empty_game();
        let mut me = sim::Unit::new(viewer::PLAYER, 1_000_000, [0; 3], false);
        me.target = Some(FOE);
        game.world.units.push(me);
        let there = [0, (apart * 100.0) as i32, 0];
        game.world
            .units
            .push(sim::Unit::new(FOE, 1_000_000_000, there, true));
        let mut def = sim::AbilityDef::instant(abl, 100, 3_000);
        if shoots {
            def.attack = sim::resolve::Attack::Ranged;
        }
        def.on_gcd = false;
        game.world.abilities = vec![def];
        dress_foe(&mut app, env, &mut game, record, FOE, foe_at);
        if shoots {
            set_body_weapon(viewer::PLAYER, Weapon::Rifle);
            spawn_actor(&mut app, viewer::PLAYER, Vec3::Y * 1.4);
        } else {
            let weapons = swtor_world::appearance::WeaponMeshes {
                melee: Some("/resources/art/dynamic/weapon/model/saber_high01_a01_v01.gr2".into()),
                melee_fx_spec: Some("all_lightsaber_dynamic".into()),
                melee_hue: Some("AMETHYST".into()),
                melee_weapon_color: Some("purple".into()),
                ..Default::default()
            };
            let me = viewer::PLAYER;
            dress_armed(&mut app, env, &mut game, KNIGHT, me, Vec3::ZERO, weapons);
        }
        app.insert_resource(game);
        spawn_camera(&mut app, Vec3::new(6.0, 4.0, 6.0));
        // They face each other. A body faces its own +Z.
        let world = app.world_mut();
        for (id, mut place) in world.query::<(&FxId, &mut Transform)>().iter_mut(world) {
            if id.0 == viewer::PLAYER {
                place.rotation = Quat::from_rotation_y(std::f32::consts::PI);
            } else if id.0 == FOE {
                place.rotation = Quat::IDENTITY;
            }
        }
        app.world_mut().resource_mut::<Asks>().0.push((
            viewer::PLAYER,
            Ask::Fight,
            Wait::Seconds(0.0),
        ));
        for _ in 0..90 {
            step_app(&mut app, DT);
        }
        // Nothing here works out what is visible, so every piece is shown.
        let world = app.world_mut();
        for mut seen in world
            .query_filtered::<&mut InheritedVisibility, With<bevy::mesh::skinning::SkinnedMesh>>()
            .iter_mut(world)
        {
            *seen = InheritedVisibility::VISIBLE;
        }
        let cue = |on_hit: bool| FxCue {
            caster: viewer::PLAYER,
            target: Some(FOE),
            ability: abl,
            on_hit,
            ground_pos: None,
            result: on_hit.then_some(1),
            part: HitPart::Whole,
            blow: None,
        };
        let scripted = viewer_bodies::fx::ability_launches_projectile(abl);
        let mut cues = app.world_mut().resource_mut::<FxCues>();
        cues.0.push(cue(false));
        cues.0.push(cue(true));
        if !shoots {
            // The swing begins in the same frame, after the cues were answered.
            app.world_mut().resource_mut::<Asks>().0.push((
                viewer::PLAYER,
                Ask::Ability(abl),
                Wait::Seconds(0.0),
            ));
        }
        if shoots {
            caster_action_started(viewer::PLAYER, abl);
            push_body_notes(viewer::PLAYER, &[fmt_swtor::aam::RIGHT_WEAPON_FIRE]);
            if !scripted {
                app.world_mut().resource_mut::<Bolts>().0.push(BoltRequest {
                    muzzle: None,
                    fallback_from: Vec3::Y * 1.4,
                    to: foe_at + Vec3::Y * 1.2,
                    wait_secs: HIT_DELAY,
                    config_id: viewer_fx::blaster::DEFAULT_BLASTER_CONFIG_ID,
                    speed_m: Some(BOLT_SPEED),
                    crystal_color: None,
                    projectile_name: None,
                    caster: Some(viewer::PLAYER),
                    target: Some(FOE),
                    ability: Some(abl),
                    free: None,
                    unseen: false,
                });
            }
        }
        let mut seen: HashSet<Entity> = HashSet::new();
        let mut found = Vec::new();
        for frame in 0..180 {
            step_app(&mut app, DT);
            let world = app.world_mut();
            let points: Vec<Entity> = world
                .query::<&FxInstance>()
                .iter(world)
                .filter_map(FxInstance::struck_point)
                .filter(|p| seen.insert(*p))
                .collect();
            for point in points {
                let place = *world.get::<GlobalTransform>(point).expect("its place");
                let joint = world.get::<ChildOf>(point).expect("its joint").parent();
                let (off, aim) = world
                    .query::<(&FxId, &SkinnedBody)>()
                    .iter(world)
                    .find(|(id, _)| id.0 == FOE)
                    .map(|(_, body)| {
                        assert!(body.joints.contains(&joint), "the droid holds it");
                        let skeleton = &body.set.compiled;
                        let aim = skeleton.index_of("vfx_aim01").and_then(|i| body.joint(i));
                        let skin = body.pieces.iter().flat_map(|p| skin_corners(world, *p));
                        let off = skin
                            .map(|c| c.distance(place.translation()))
                            .fold(f32::MAX, f32::min);
                        let aim = aim.and_then(|j| world.get::<GlobalTransform>(j));
                        (off, aim.map(|a| a.translation() - foe_at))
                    })
                    .expect("the droid");
                let at = place.translation() - foe_at;
                println!(
                    "[trace 26] {name} on {record} from {apart} m, frame {frame}: {at:.2?} from the feet, {off:.2} m from the nearest corner, chest point {aim:.2?}"
                );
                // The corners of a droid's large plates are far apart.
                assert!(off < 0.5, "{name} on {record}: {off} m off the skin");
                found.push(at);
            }
        }
        if shoots {
            caster_action_finished(viewer::PLAYER, true);
        }
        set_ability_scripts(abl, Vec::new());
        found
    };

    let mut failed = Vec::new();
    for record in [
        "npc.companion.jedi_knight.t7",
        "npc.blueprints.droid.battle_droid.imp.strong",
        "npc.blueprints.droid.battle_droid.warbot.standard",
    ] {
        let mut blades = Vec::new();
        for name in [
            "abl.jedi_knight.slash",
            "abl.flurry.npc.melee",
            "abl.jedi_knight.cyclone_slash",
        ] {
            for apart in [1.8, 3.8] {
                let found = run(record, name, apart);
                if found.is_empty() {
                    failed.push(format!("{name} on {record} from {apart} m"));
                }
                blades.extend(found);
            }
        }
        let widest = blades
            .iter()
            .flat_map(|a| blades.iter().map(|b| a.distance(*b)))
            .fold(0.0, f32::max);
        if widest < 0.1 {
            failed.push(format!("every blow on {record} is in one place"));
        }
        // The script sends some bolts at a limb, where they play at its bone.
        if (0..8).all(|_| run(record, "abl.trooper.hammer_shot", 10.0).is_empty()) {
            failed.push(format!("the bolt on {record}"));
        }
    }
    assert!(failed.is_empty(), "no contact: {failed:?}");
}

/// The corners of a skinned piece in the world, each moved by the joint that
/// holds it most.
fn skin_corners(world: &World, piece: Entity) -> Vec<Vec3> {
    use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
    let Some(skin) = world.get::<SkinnedMesh>(piece) else {
        return Vec::new();
    };
    let binds = world.resource::<Assets<SkinnedMeshInverseBindposes>>();
    let binds = binds.get(&skin.inverse_bindposes).expect("bind pose");
    let joints: Vec<Mat4> = skin
        .joints
        .iter()
        .zip(binds.iter())
        .map(|(j, b)| world.get::<GlobalTransform>(*j).expect("joint").to_matrix() * *b)
        .collect();
    let meshes = world.resource::<Assets<Mesh>>();
    let mesh = meshes.get(&world.get::<Mesh3d>(piece).expect("mesh").0);
    let mesh = mesh.expect("kept");
    let (
        Some(VertexAttributeValues::Float32x3(at)),
        Some(VertexAttributeValues::Uint16x4(held)),
        Some(VertexAttributeValues::Float32x4(weights)),
    ) = (
        mesh.attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX),
        mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT),
    )
    else {
        return Vec::new();
    };
    at.iter()
        .zip(held)
        .zip(weights)
        .map(|((at, held), weights)| {
            let most = (1..4).fold(0, |m, k| if weights[k] > weights[m] { k } else { m });
            joints[usize::from(held[most])].transform_point3(Vec3::from_array(*at))
        })
        .collect()
}

/// The three ways to hold lightsabers: the kind, the main hand's model, the off
/// hand's model and the look of the blades.
const GUARD_SABERS: [(Weapon, &str, Option<&str>, &str); 3] = [
    (
        Weapon::Saber,
        "saber_high36_a01_v01",
        None,
        "all_lightsaber_dynamic",
    ),
    (
        Weapon::DualSaber,
        "saber_high36_a01_v01",
        Some("saber_high36_a01_v01"),
        "all_lightsaber_dynamic",
    ),
    (
        Weapon::Staff,
        "dualsaber_high36_a02_v02",
        None,
        "all_dynamic_pole_saber_01",
    ),
];

/// A player who holds the block with these lightsabers and faces the enemy `foe`,
/// who stands `apart` metres away, holds `arms` and has the attack `def`. The
/// guard has been up for a while.
fn blocking_player(
    env: &LiveEnv,
    (_, main, off, spec): (Weapon, &str, Option<&str>, &str),
    (foe, arms, apart): (EntityId, Weapon, f32),
    def: sim::AbilityDef,
) -> App {
    use viewer_bodies::{animate_skinned_bodies, attach_drivers};
    let me = viewer::PLAYER;
    let model = |file: &str| Some(format!("/resources/art/dynamic/weapon/model/{file}.gr2"));
    let mut app = build_fx_app(env.install.clone());
    app.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
        .init_resource::<viewer::state::CutsceneState>()
        .init_resource::<viewer::Walk>()
        .init_resource::<viewer_bodies::ClipClock>()
        .init_resource::<viewer_bodies::driven::DefeatRagdolls>()
        .insert_resource(viewer::state::AreaMaterials {
            install: env.install.clone(),
            library: viewer::materials::Library::default(),
            reported: 0,
            enabled: false,
            draw_distance: 0.0,
            prop_budget: 0,
            decode_budget: 0,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: std::time::Instant::now(),
            decoding: Default::default(),
            decoded: Default::default(),
        })
        .add_systems(Update, attach_drivers.before(spawn_fx))
        .add_systems(
            Update,
            animate_skinned_bodies
                .after(watch_activations)
                .before(end_appearances),
        );
    let mut game = empty_game();
    game.world.rules = sim::Rules::all_extras();
    let there = [0, (apart * 100.0) as i32, 0];
    let mut unit = sim::Unit::new(me, 1_000_000, [0; 3], false);
    unit.target = Some(foe);
    unit.blade = sim::Blade::Lightsaber;
    unit.blocking = true;
    game.world.units.push(unit);
    game.world
        .units
        .push(sim::Unit::new(foe, 1_000_000, there, true));
    game.world.abilities = vec![def];
    let weapons = swtor_world::appearance::WeaponMeshes {
        melee: model(main),
        melee_offhand: off.and_then(model),
        melee_fx_spec: Some(spec.into()),
        melee_offhand_fx_spec: off.map(|_| spec.into()),
        melee_hue: Some("AMETHYST".into()),
        melee_weapon_color: Some("purple".into()),
        ..Default::default()
    };
    let knight = "npc.companion.jedi_knight.kira_carsen";
    dress_armed(&mut app, env, &mut game, knight, me, Vec3::ZERO, weapons);
    viewer_bodies::driven::set_body_weapon(foe, arms);
    spawn_actor(&mut app, foe, Vec3::new(0.0, 1.4, -apart));
    app.insert_resource(game);
    spawn_camera(&mut app, Vec3::new(6.0, 4.0, 6.0));
    // The player faces the enemy. A body faces its own +Z.
    let world = app.world_mut();
    for (id, mut place) in world.query::<(&FxId, &mut Transform)>().iter_mut(world) {
        if id.0 == me {
            place.rotation = Quat::from_rotation_y(std::f32::consts::PI);
        }
    }
    for _ in 0..90 {
        step_app(&mut app, 1.0 / 60.0);
    }
    app
}

/// Where the clash point of the player's blade and the main hand are, and the clip,
/// its time and its length that the body plays over its guard.
type GuardSeen = (Vec3, Vec3, Option<(String, f32, f32)>);

fn look_at_guard(app: &mut App, weapon: Weapon) -> GuardSeen {
    use viewer_bodies::SkinnedBody;
    let world = app.world_mut();
    let (clash, hand, play) = world
        .query::<(&FxId, &SkinnedBody, &Driven)>()
        .iter(world)
        .find(|(id, ..)| id.0 == viewer::PLAYER)
        .map(|(_, body, d)| {
            let clash = body
                .weapon_attachments
                .iter()
                .find(|(name, _)| {
                    // The blades of a double-bladed one have numbers.
                    ["fx_clash", "fx_clash_01"]
                        .iter()
                        .any(|point| name.eq_ignore_ascii_case(point))
                })
                .expect("the blade's clash point")
                .1;
            let hand = body
                .set
                .compiled
                .index_of("RightWeapon")
                .and_then(|i| body.joint(i))
                .expect("the hand");
            assert_eq!(d.driver.weapon, weapon);
            let play = d.action.reaction.as_ref();
            let play = play.map(|p| (p.now.clip.clone(), p.now.time, p.now.length));
            (clash, hand, play)
        })
        .expect("the player");
    let at = |e: Entity| world.get::<GlobalTransform>(e).unwrap().translation();
    (at(clash), at(hand), play)
}

/// An enemy's burst at a blocking player, with one lightsaber, with two and with a
/// double-bladed one. Each bolt flies to the blade and another one leaves it. The
/// body plays the deflection of its own weapon over the guard, and the hand never
/// jumps. A bolt without a script gets a deflection when it lands.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_27_a_blocking_lightsaber_turns_each_bolt_aside() {
    use viewer_bodies::driven::Wait;
    use viewer_bodies::fx::Blow;
    const DT: f32 = 1.0 / 60.0;
    const FOE: EntityId = EntityId(2702);
    const SHOTS: u16 = 6;
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let name = "abl.flurry.npc.ranged";
    let abl = ability_id(name);
    let me = viewer::PLAYER;
    for saber in GUARD_SABERS {
        let weapon = saber.0;
        set_ability_scripts(
            abl,
            load_ability_plans(env, &env.humanoid_table, name, "rifle"),
        );
        let mut def = sim::AbilityDef::instant(abl, 100, 3_000);
        def.attack = sim::resolve::Attack::Ranged;
        let mut app = blocking_player(env, saber, (FOE, Weapon::Rifle, 12.0), def);
        let (_, mut hand, none) = look_at_guard(&mut app, weapon);
        assert_eq!(none, None, "{weapon:?}: a guard without a bolt only holds");
        let cue = |index: Option<u16>| FxCue {
            caster: FOE,
            target: Some(me),
            ability: abl,
            on_hit: index.is_some(),
            ground_pos: None,
            result: index.map(|_| 53),
            part: if index.is_some() {
                HitPart::Result
            } else {
                HitPart::Whole
            },
            blow: index.map(|index| Blow {
                event: 2_700_000,
                index,
                of: SHOTS,
            }),
        };
        {
            let mut cues = app.world_mut().resource_mut::<FxCues>();
            cues.0.push(cue(None));
            cues.0.extend((0..SHOTS).map(|i| cue(Some(i))));
        }
        caster_action_started(FOE, abl);
        let (mut to_blade, mut back) = (HashSet::new(), HashSet::new());
        let mut clips: Vec<String> = Vec::new();
        let mut fastest = 0.0f32;
        for frame in 0..180u32 {
            if frame % 9 == 2 && frame < 9 * u32::from(SHOTS) {
                push_body_notes(FOE, &[fmt_swtor::aam::RIGHT_WEAPON_FIRE]);
            }
            step_app(&mut app, DT);
            let (clash, now, play) = look_at_guard(&mut app, weapon);
            let moved = now.distance(hand);
            if moved > 0.3 {
                println!(
                    "[trace 27] {weapon:?} f{frame}: the hand moves {moved:.2} m from {hand} to {now}"
                );
            }
            fastest = fastest.max(moved);
            hand = now;
            for p in app.world().resource::<ProjectileOracle>().in_flight() {
                if p.caster != FOE && !p.shot.returning {
                    continue;
                }
                if p.shot.returning {
                    if back.insert(p.tx_id.0) {
                        // It may leave the blade anywhere, also at its hilt. Its
                        // flight starts a little ahead of the blade.
                        let blade = clash - now;
                        let way = (p.target_pos - p.start).normalize();
                        let off = (0..=40)
                            .map(|i| p.start - (now + blade * (i as f32 / 20.0)))
                            .filter(|from| (-0.2..0.8).contains(&from.dot(way)))
                            .map(|from| from.reject_from_normalized(way).length())
                            .fold(f32::MAX, f32::min);
                        println!(
                            "[trace 27] {weapon:?} f{frame}: a bolt leaves {off:.2} m off the blade, {:.2} m from its clash point",
                            p.start.distance(clash)
                        );
                        assert!(off < 0.35, "{weapon:?}: it leaves {off} m off the blade");
                    }
                } else {
                    to_blade.insert(p.tx_id.0);
                    let off = p.target_pos.distance(clash);
                    assert!(off < 0.6, "{weapon:?}: it flies {off} m off the blade");
                }
            }
            if let Some((clip, time, length)) = play
                && clips.last() != Some(&clip)
            {
                println!("[trace 27] {weapon:?} f{frame}: {clip} from {time:.2} of {length:.2} s");
                let own = format!("cb_{}_deflect_high_right_", weapon.token());
                assert!(clip.starts_with(&own), "{weapon:?}: {clip}");
                assert!((length - 14.0 / 15.0).abs() < 0.05, "{clip}: {length} s");
                clips.push(clip);
            }
        }
        println!(
            "[trace 27] {weapon:?}: {} bolts to the blade, {} off it, {} clips, hand at most {fastest:.2} m a frame",
            to_blade.len(),
            back.len(),
            clips.len()
        );
        assert!(!to_blade.is_empty() && !back.is_empty(), "{weapon:?}");
        assert!(!clips.is_empty(), "{weapon:?}: no deflection");
        assert!(fastest < 0.5, "{weapon:?}: the hand jumps {fastest} m");
        assert_eq!(
            look_at_guard(&mut app, weapon).2,
            None,
            "{weapon:?}: back to the guard"
        );

        // A bolt that no script turned, as it lands.
        app.world_mut().resource_mut::<Asks>().0.push((
            me,
            Ask::BlockReaction {
                by: FOE,
                ability: abl,
                perfect: false,
            },
            Wait::Seconds(0.0),
        ));
        step_app(&mut app, DT);
        let (clip, time, _) = look_at_guard(&mut app, weapon)
            .2
            .expect("a deflection of its own");
        assert!((0.25..0.3).contains(&time), "{clip} from {time} s");
        assert_ne!(Some(&clip), clips.last(), "{weapon:?}: another clip");
        caster_action_finished(FOE, true);
        set_ability_scripts(abl, Vec::new());
    }
}

/// An enemy's melee flurry at a blocking player, with each kind of lightsaber. The
/// flurry's script asks the player for a parry as well. Each blocked hit shows one
/// movement over the guard: SWTOR's block, or its parry for a Perfect Block. Hits
/// close together share one, the hand never jumps, and the movement goes down with
/// the guard.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_28_a_guard_shows_each_blocked_melee_hit_once() {
    use viewer_bodies::action_anim::BLOCK_CONTACT_SECS;
    use viewer_bodies::driven::Wait;
    const DT: f32 = 1.0 / 60.0;
    const FOE: EntityId = EntityId(2802);
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let name = "abl.flurry.npc.melee";
    let abl = ability_id(name);
    let me = viewer::PLAYER;
    let plans = load_ability_plans(env, &env.humanoid_table, name, "saber");
    let parries = |p: &ScriptPlan| {
        let mut actions = p.script.actions.iter();
        actions.any(|a| a.who == Who::Target && a.action.eq_ignore_ascii_case("Parry"))
    };
    assert!(
        plans.iter().any(parries),
        "{name}: its script asks for a parry"
    );
    for saber in GUARD_SABERS {
        let weapon = saber.0;
        set_ability_scripts(abl, plans.clone());
        let def = sim::AbilityDef::instant(abl, 100, 400);
        let mut app = blocking_player(env, saber, (FOE, Weapon::Saber, 2.5), def);
        // One blocked hit: its event and its script.
        let hit = |app: &mut App, perfect: bool| {
            let world = app.world_mut();
            world.resource_mut::<Asks>().0.push((
                me,
                Ask::BlockReaction {
                    by: FOE,
                    ability: abl,
                    perfect,
                },
                Wait::Before(FOE, BLOCK_CONTACT_SECS),
            ));
            for on_hit in [false, true] {
                world.resource_mut::<FxCues>().0.push(FxCue {
                    caster: FOE,
                    target: Some(me),
                    ability: abl,
                    on_hit,
                    ground_pos: None,
                    result: on_hit.then_some(1),
                    part: HitPart::Whole,
                    blow: None,
                });
            }
        };
        let mut hand = look_at_guard(&mut app, weapon).1;
        // Plays `frames` frames and lists the clips that start over the guard.
        let mut watch = |app: &mut App, frames: u32| -> Vec<String> {
            let mut clips: Vec<(String, f32)> = Vec::new();
            for frame in 0..frames {
                step_app(app, DT);
                let (_, now, play) = look_at_guard(app, weapon);
                let step = now.distance(hand);
                assert!(step < 0.5, "{weapon:?} f{frame}: the hand jumps {step} m");
                hand = now;
                if let Some((clip, time, length)) = play {
                    let starts = clips.last().is_none_or(|(c, t)| *c != clip || time < *t);
                    if starts {
                        println!(
                            "[trace 28] {weapon:?} f{frame}: {clip} from {time:.2} of {length:.2} s"
                        );
                        clips.push((clip, time));
                    } else if let Some(last) = clips.last_mut() {
                        last.1 = time;
                    }
                }
            }
            clips.into_iter().map(|(clip, _)| clip).collect()
        };
        let own = |kind: &str| format!("cb_{}_{kind}_high_right_", weapon.token());
        for (perfect, kind) in [(false, "block"), (true, "parry")] {
            hit(&mut app, perfect);
            caster_action_started(FOE, abl);
            let clips = watch(&mut app, 90);
            assert_eq!(clips.len(), 1, "{weapon:?} {kind}: {clips:?}");
            assert!(clips[0].starts_with(&own(kind)), "{weapon:?}: {clips:?}");
            caster_action_finished(FOE, true);
            watch(&mut app, 60);
        }
        // Four hits in 0.3 s blend from one movement into the next.
        for _ in 0..4 {
            hit(&mut app, false);
            watch(&mut app, 6);
        }
        let after = watch(&mut app, 90);
        assert!(after.len() <= 2, "{weapon:?}: {after:?}");
        // The guard goes down in the middle of a block.
        hit(&mut app, false);
        watch(&mut app, 10);
        assert!(look_at_guard(&mut app, weapon).2.is_some(), "{weapon:?}");
        let mut game = app.world_mut().resource_mut::<Game>();
        let unit = game.world.units.iter_mut().find(|u| u.id == me).unwrap();
        unit.blocking = false;
        watch(&mut app, 12);
        assert_eq!(look_at_guard(&mut app, weapon).2, None, "{weapon:?}");
        caster_action_finished(FOE, true);
        set_ability_scripts(abl, Vec::new());
    }
}

/// The player's basic attack with each kind of lightsaber, swung each way that the
/// movement keys can choose. The body plays a swing of that way, the blade's clash
/// point travels that way during its cut, and the hand never jumps. Each swing is
/// the second of its attack too, so both ways to start one are covered.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_29_the_keys_send_each_lightsaber_their_way() {
    use viewer_bodies::SkinnedBody;
    use viewer_bodies::driven::{FlurryHit, Wait, push_flurry_hit, wait_for_player_swings};
    use viewer_bodies::swing_ways::{self, Way};
    const DT: f32 = 1.0 / 60.0;
    const FOE: EntityId = EntityId(2902);
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let me = viewer::PLAYER;
    let mut wrong = Vec::new();
    for saber in GUARD_SABERS {
        let weapon = saber.0;
        // A Jedi Knight has no swing with a double-bladed lightsaber.
        let name = if weapon == Weapon::Staff {
            "abl.flurry.sith_inquisitor.saber_strike_optimize"
        } else {
            "abl.flurry.jedi_knight.strike_optimize"
        };
        let abl = ability_id(name);
        let plans = load_ability_plans(env, &env.humanoid_table, name, weapon.token());
        assert!(!plans.is_empty(), "{name}");
        set_ability_scripts(abl, plans);
        let def = sim::AbilityDef::instant(abl, 100, 400);
        let mut app = blocking_player(env, saber, (FOE, Weapon::Saber, 2.5), def);
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            let unit = game.world.units.iter_mut().find(|u| u.id == me).unwrap();
            unit.blocking = false;
        }
        for _ in 0..60 {
            step_app(&mut app, DT);
        }
        for way in Way::ALL {
            swing_ways::set(Some((abl, way)));
            swing_ways::attack_began(true);
            wait_for_player_swings(None);
            let world = app.world_mut();
            world.resource_mut::<FxCues>().0.push(FxCue {
                caster: me,
                target: Some(FOE),
                ability: abl,
                on_hit: false,
                ground_pos: None,
                result: None,
                part: HitPart::Whole,
                blow: None,
            });
            world
                .resource_mut::<Asks>()
                .0
                .push((me, Ask::Ability(abl), Wait::Seconds(0.0)));
            push_flurry_hit(FlurryHit {
                who: me,
                ability: abl,
                blows: 2,
            });
            // The path of the blade in each clip, by the clip's time.
            let mut seen: Vec<(String, Vec<(f32, Vec3)>)> = Vec::new();
            let mut hand = look_at_guard(&mut app, weapon).1;
            let mut fastest = 0.0f32;
            for _ in 0..110 {
                step_app(&mut app, DT);
                let (clash, now, _) = look_at_guard(&mut app, weapon);
                fastest = fastest.max(now.distance(hand));
                hand = now;
                let world = app.world_mut();
                let play = world
                    .query::<(&FxId, &SkinnedBody, &Driven)>()
                    .iter(world)
                    .find(|(id, ..)| id.0 == me)
                    .and_then(|(_, _, d)| {
                        let pose = d.pose.as_ref()?;
                        let play = pose.full.as_ref().or(pose.upper.as_ref())?;
                        Some((play.clip.clone(), play.time))
                    });
                let Some((clip, time)) = play else { continue };
                let new = seen
                    .last()
                    .is_none_or(|(c, path)| *c != clip || path.last().is_some_and(|p| time < p.0));
                if new {
                    seen.push((clip, Vec::new()));
                }
                seen.last_mut().unwrap().1.push((time, clash));
            }
            let listed = swing_ways::clips(weapon, way);
            println!(
                "[trace 29] {weapon:?} {way:?}: {:?}, hand at most {fastest:.2} m a frame",
                seen.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>()
            );
            let swings: Vec<_> = seen
                .iter()
                .filter(|(c, _)| listed.contains(&c.as_str()))
                .collect();
            if swings.len() != 2 || seen.len() != 2 {
                wrong.push(format!("{weapon:?} {way:?}: {} swings", swings.len()));
            }
            if fastest > 0.6 {
                wrong.push(format!("{weapon:?} {way:?}: the hand jumps {fastest} m"));
            }
            // The player faces -Z, so their right is +X.
            let goal = match way {
                Way::Down => Vec3::NEG_Y,
                Way::Right => Vec3::X,
                Way::Left => Vec3::NEG_X,
                Way::DownRight => Vec3::new(1.0, -1.0, 0.0),
                Way::DownLeft => Vec3::new(-1.0, -1.0, 0.0),
                Way::UpRight => Vec3::new(1.0, 1.0, 0.0),
                Way::UpLeft => Vec3::new(-1.0, 1.0, 0.0),
            }
            .normalize();
            for (n, (clip, path)) in swings.into_iter().enumerate() {
                // The furthest that either blade goes that way in 0.2 s.
                let best = path
                    .iter()
                    .enumerate()
                    .flat_map(|(i, a)| path[i..].iter().map(move |b| (a, b)))
                    .filter(|(a, b)| b.0 - a.0 <= 0.2 && a.0 < 0.45)
                    .map(|(a, b)| (b.1 - a.1, a.0))
                    .max_by(|a, b| a.0.dot(goal).total_cmp(&b.0.dot(goal)));
                let (go, at) = best.unwrap_or_default();
                println!(
                    "[trace 29]   {clip} from {at:.2} s: right {:.2}, up {:.2}, ahead {:.2} m",
                    go.x, go.y, -go.z
                );
                // The second swing starts before the first one is quite through.
                let least = if n == 0 { 0.3 } else { 0.5 };
                if go.dot(goal) < least {
                    wrong.push(format!("{weapon:?} {way:?}: {clip} goes {go}"));
                }
            }
        }
        set_ability_scripts(abl, Vec::new());
    }
    swing_ways::set(None);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The ranged basic attacks with One Shot per Click. The player asks for each shot
/// by itself. Each ask plays a part of the burst's animation and sends out the bolts
/// of one shot, and not those of the whole burst.
#[test]
#[ignore = "needs the SWTOR install"]
fn trace_30_each_click_fires_one_shot() {
    use viewer_bodies::SkinnedBody;
    use viewer_bodies::driven::{Wait, play_player_shot, set_body_weapon};
    use viewer_bodies::fx::Blow;
    use viewer_bodies::{animate_skinned_bodies, attach_drivers};
    const DT: f32 = 1.0 / 60.0;
    const FOE: EntityId = EntityId(3002);
    // The bursts have at most this many blows, and a shot has one.
    const BLOWS: u16 = 4;
    let _guard = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = live_env();
    let me = viewer::PLAYER;
    let basics: Vec<String> = ["abl.flurry.", "abl.trooper.", "abl.bounty_hunter."]
        .iter()
        .chain(&["abl.smuggler.", "abl.agent."])
        .flat_map(|start| env.catalog.names_starting_with(start))
        .collect();
    let find = |needle: &str| -> String {
        let fits = |n: &&String| n.ends_with(needle) || n.ends_with(&format!("{needle}_optimize"));
        let all: Vec<&String> = basics.iter().filter(fits).collect();
        println!("[trace 30] {needle}: {all:?}");
        let best = all.iter().find(|n| n.starts_with("abl.flurry."));
        best.or(all.first()).expect(needle).to_string()
    };
    let mut wrong = Vec::new();
    for (needle, weapon) in [
        ("hammer_shot", Weapon::Rifle),
        ("rapid_shots", Weapon::Pistol),
        ("rapid_shots", Weapon::DualPistol),
        ("flurry_of_bolts", Weapon::Pistol),
        ("flurry_of_bolts", Weapon::DualPistol),
        ("rifle_shot", Weapon::Rifle),
    ] {
        let name = find(needle);
        let abl = ability_id(&name);
        let plans = load_ability_plans(env, &env.humanoid_table, &name, weapon.token());
        assert!(!plans.is_empty(), "{name}");
        set_ability_scripts(abl, plans);
        set_body_weapon(me, weapon);
        let mut app = build_fx_app(env.install.clone());
        app.init_resource::<Assets<viewer_fx::blaster::BlasterBoltMaterial>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .init_resource::<viewer::state::CutsceneState>()
            .init_resource::<viewer::Walk>()
            .init_resource::<viewer_bodies::ClipClock>()
            .init_resource::<viewer_bodies::driven::DefeatRagdolls>()
            .insert_resource(viewer::state::AreaMaterials {
                install: env.install.clone(),
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false,
                draw_distance: 0.0,
                prop_budget: 0,
                decode_budget: 0,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .add_systems(Update, attach_drivers.before(spawn_fx))
            .add_systems(
                Update,
                (animate_skinned_bodies, viewer_fx::fly_bolts)
                    .chain()
                    .after(watch_activations)
                    .before(end_appearances),
            );
        let mut game = empty_game();
        let mut unit = sim::Unit::new(me, 1_000_000, [0; 3], false);
        unit.target = Some(FOE);
        // The scripts of two pistols ask for this, as the game sets it.
        unit.dual_wielding = weapon == Weapon::DualPistol;
        game.world.units.push(unit);
        game.world
            .units
            .push(sim::Unit::new(FOE, 1_000_000, [0, 1_000, 0], true));
        let mut def = sim::AbilityDef::instant(abl, 100, 3_000);
        def.attack = sim::resolve::Attack::Ranged;
        game.world.abilities = vec![def];
        let body = "npc.companion.jedi_knight.kira_carsen";
        dress_foe(&mut app, env, &mut game, body, me, Vec3::ZERO);
        // The body gets its clips by the weapon in its hands.
        let world = app.world_mut();
        for mut body in world.query::<&mut SkinnedBody>().iter_mut(world) {
            body.weapon = Some(weapon);
        }
        spawn_actor(&mut app, FOE, Vec3::new(0.0, 1.2, -10.0));
        app.insert_resource(game);
        spawn_camera(&mut app, Vec3::new(6.0, 4.0, 6.0));
        step_app(&mut app, DT);
        // The weapon is out before the first shot.
        let fight = (me, Ask::Fight, Wait::Seconds(0.0));
        app.world_mut().resource_mut::<Asks>().0.push(fight);
        for _ in 0..90 {
            step_app(&mut app, DT);
        }
        let mut event = 3_000_000;
        // One ask, and what it brings in the time until `frames` have passed: the
        // bolts, and the clip with the least and the greatest time it was at.
        let mut ask = |shot: Option<u32>, frames: usize| {
            play_player_shot(shot.map(|n| (abl, n)));
            let world = app.world_mut();
            // A use begins the attack, and each shot lands as an event of its own.
            // The scripts of a landing send the bolts.
            event += 1;
            let of = if shot.is_some() { 1 } else { BLOWS };
            let cue = |index: Option<u16>| FxCue {
                caster: me,
                target: Some(FOE),
                ability: abl,
                on_hit: index.is_some(),
                ground_pos: None,
                result: index.map(|_| 1),
                part: index.map_or(HitPart::Whole, |_| HitPart::Result),
                blow: index.map(|index| Blow { event, index, of }),
            };
            let mut cues = world.resource_mut::<FxCues>();
            if shot.is_none_or(|n| n == 0) {
                cues.0.push(cue(None));
            }
            cues.0.extend((0..of).map(|index| cue(Some(index))));
            let asked = (me, Ask::Ability(abl), Wait::Seconds(0.0));
            world.resource_mut::<Asks>().0.push(asked);
            let mut bolts = std::collections::BTreeMap::new();
            let mut played: Option<(String, f32, f32)> = None;
            for frame in 0..frames {
                step_app(&mut app, DT);
                let oracle = app.world().resource::<ProjectileOracle>();
                for p in oracle.in_flight() {
                    bolts.entry(p.tx_id.0).or_insert(frame);
                }
                let world = app.world_mut();
                let play = world
                    .query::<(&FxId, &SkinnedBody, &Driven)>()
                    .iter(world)
                    .find(|(id, ..)| id.0 == me)
                    .and_then(|(_, _, d)| {
                        assert_eq!(d.driver.weapon, weapon);
                        let pose = d.pose.as_ref()?;
                        let play = pose.upper.as_ref().or(pose.full.as_ref())?;
                        Some((play.clip.clone(), play.time))
                    });
                if let Some((clip, time)) = play {
                    let seen = played.get_or_insert((clip.clone(), time, time));
                    if seen.0 == clip {
                        (seen.1, seen.2) = (seen.1.min(time), seen.2.max(time));
                    } else {
                        *seen = (clip, time, time);
                    }
                }
            }
            (bolts, played)
        };
        let (burst, whole) = ask(None, 240);
        println!("[trace 30] {name} {weapon:?}: the burst {whole:.2?} has bolts at {burst:?}");
        let mut shots = Vec::new();
        for number in 0..4 {
            // The time between two shots of SWTOR's longest burst is 0.14 s. The last
            // shot has the time to end.
            let (bolts, played) = ask(Some(number), if number == 3 { 120 } else { 9 });
            println!("[trace 30]   shot {number}: {played:.2?}, bolts at {bolts:?}");
            shots.extend(bolts.into_keys());
        }
        shots.sort_unstable();
        shots.dedup();
        // A shot has one bolt, or one from each gun.
        if burst.is_empty() || !(4..=8).contains(&shots.len()) {
            let (count, all) = (shots.len(), burst.len());
            wrong.push(format!(
                "{name} {weapon:?}: {count} bolts for 4 shots, {all} in a burst"
            ));
        }
        play_player_shot(None);
        caster_action_finished(me, true);
        set_ability_scripts(abl, Vec::new());
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
