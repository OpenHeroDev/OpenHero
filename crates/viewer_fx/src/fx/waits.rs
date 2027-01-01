//! Effects that wait for their pictures and models.
//!
//! An effect that starts asks for every picture and model that its nodes show.
//! Reading them takes up to a few hundred milliseconds, and the game stood
//! still for that long when the main thread did it. So an effect whose files
//! are not read yet starts a moment later, and threads in the background read
//! them in the meantime.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use swtor_combat_data::fx::ResolvedFx;

use super::FxTextureCache;
use super::materials::{PrewarmJob, read_first};

/// How long an effect waits at most. It then starts anyway, and the main thread
/// reads what is still missing.
const LIMIT: Duration = Duration::from_secs(3);

/// An effect that has not started yet, because its pictures and models are
/// still read.
#[derive(Component)]
pub struct WaitsForFiles {
    since: Instant,
    missing: Vec<PrewarmJob>,
}

/// Whether the effect has to wait for files in this frame. The ones it lacks
/// are read before those of effects that nobody has started yet.
pub(super) fn for_files(
    commands: &mut Commands,
    cache: &FxTextureCache,
    effect: Entity,
    spec: &ResolvedFx,
    waits: Option<Mut<WaitsForFiles>>,
) -> bool {
    let Some(mut waits) = waits else {
        let missing = cache.missing_files(spec);
        if missing.is_empty() {
            return false;
        }
        read_first(&missing);
        commands.entity(effect).try_insert(WaitsForFiles {
            since: Instant::now(),
            missing,
        });
        return true;
    };
    waits.missing.retain(|file| !cache.holds(file));
    if !waits.missing.is_empty() && waits.since.elapsed() < LIMIT {
        return true;
    }
    commands.entity(effect).try_remove::<WaitsForFiles>();
    false
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use fmt_swtor::fxspec::{Curve, CurveLoopMode, Interp, Keyframe};
    use fmt_swtor::mat::Material as MatFile;
    use play::EntityId;
    use swtor_combat_data::fx::{ModelBlend, ResolvedModelMaterial};
    use viewer::state::SharedInstall;
    use viewer_bodies::fx::{
        EffectsOnTheirWay, FxStopNow, PendingFxSpawn, spawn_actor_fx_at, spawn_world_fx,
    };

    use super::*;
    use crate::fx::{
        FxId, FxInstance, FxSoundQueue, ProjectorDecalMaterial, SoftParticleMaterial,
        materialize_pending_fx_spawns, step_fx_instances,
    };

    /// An effect with a node for each way to ask for a file.
    fn effect_with_everything() -> ResolvedFx {
        let spec = br"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxEmitterList'>
                <e><f name='_fxName'>sparks</f><f name='_fxResourceName'>\art\fx\particles\sparks_e.prt</f></e>
                <e><f name='_fxName'>rocks</f><f name='_fxResourceName'>\art\fx\particles\rocks_e.prt</f></e>
                <e><f name='_fxName'>jets</f><f name='_fxResourceName'>\art\fx\particles\jets_e.prt</f></e>
            </f>
            <f name='_fxModelList'>
                <e><f name='_fxName'>plain</f><f name='_fxResourceName'>\art\fx\plain.gr2</f></e>
                <e><f name='_fxName'>bends</f><f name='_fxResourceName'>\art\fx\shockwave.gr2</f></e>
                <e><f name='_fxName'>moves</f><f name='_fxResourceName'>\art\fx\moves.gr2</f></e>
                <e><f name='_fxName'>hull</f><f name='_fxResourceName'>\art\fx\hull.gr2</f></e>
                <e><f name='_fxName'>glows</f><f name='_fxResourceName'>\art\fx\glows.gr2</f></e>
            </f>
            <f name='_fxProjectorList'>
                <e><f name='_fxName'>still</f><f name='_fxProjectionTexture'>still.dds</f></e>
                <e>
                    <f name='_fxName'>scrolls</f>
                    <f name='_fxProjectionTexture'>scrolls.dds</f>
                    <f name='_fxUScrollRate'>0.1</f>
                    <f name='_fxProjectionTexture_layer1'>layer.dds</f>
                </e>
            </f>
            <f name='_fxLightningList'>
                <e>
                    <f name='_fxName'>bolt</f>
                    <f name='_fxTextureName'>bolt.dds</f>
                    <f name='_fxAttachTo'>CASTER</f>
                    <f name='_fxTargetName'>TARGET</f>
                </e>
            </f>
        </node></marshalData></nodeWClasses>";
        let particles = |settings: &[&str]| {
            let settings = settings.join("\n.");
            Some(format!("!\n! Particle Specification\n[SETTINGS]\n.{settings}\n").into_bytes())
        };
        let mut fx = swtor_combat_data::fx::resolve_with("test/everything", |path| {
            match path.rsplit('/').next().unwrap() {
                "everything.fxspec" => Some(spec.to_vec()),
                "sparks_e.prt" => particles(&["EmitSpec=sparks_p.prt"]),
                "sparks_p.prt" => particles(&[
                    "ParticleType=BILLBOARD_POINT",
                    "LifeSpan=1",
                    "TextureName=spark.dds",
                    "TextureName2=spark_mask.dds",
                    "DoTrail=true",
                    "TrailTexture=trail.dds",
                    "EmitAtDeathSpec=ash_e.prt",
                ]),
                "ash_e.prt" => particles(&["EmitSpec=ash_p.prt"]),
                "ash_p.prt" => particles(&[
                    "ParticleType=BILLBOARD_POINT",
                    "LifeSpan=1",
                    "TextureName=ash.dds",
                ]),
                "rocks_e.prt" => particles(&["EmitSpec=rocks_p.prt"]),
                "rocks_p.prt" => particles(&[
                    "LifeSpan=1",
                    "ParticleType=GRANNY",
                    "GrannyFileName=\\art\\fx\\rock.gr2",
                ]),
                "jets_e.prt" => particles(&["DoChildEmitter=true", "EmitSpec=jets_c.prt"]),
                "jets_c.prt" => particles(&["ParticleType=BASIC_EMITTER", "EmitSpec=jets_p.prt"]),
                "jets_p.prt" => particles(&[
                    "ParticleType=BILLBOARD_POINT",
                    "LifeSpan=1",
                    "TextureName=jet.dds",
                ]),
                _ => None,
            }
        })
        .expect("the effect resolves");

        // What the files of the models would say.
        let material = |derived: &str, pictures: &[(&str, &str)]| {
            let inputs: String = pictures
                .iter()
                .map(|(name, file)| {
                    format!(
                        "<input><semantic>{name}</semantic><type>texture</type><value>{file}</value></input>"
                    )
                })
                .collect();
            MatFile::read(&format!(
                "<Material><Derived>{derived}</Derived>{inputs}</Material>"
            ))
            .unwrap()
        };
        let picture = |name: &str| Some(format!("/resources/art/{name}.dds"));
        let slot = ResolvedModelMaterial {
            blend: ModelBlend::Opaque,
            ..default()
        };
        let [plain, bends, moves, hull, glows] = &mut fx.models[..] else {
            panic!("{} models", fx.models.len());
        };
        plain.diffuse_texture = picture("skin");
        plain.mask_texture = picture("skin_mask");
        plain.materials = vec![ResolvedModelMaterial {
            diffuse_texture: picture("slot"),
            ..slot.clone()
        }];
        bends.mask_texture = picture("ripple");
        moves.blend = ModelBlend::Opaque;
        moves.materials = vec![
            ResolvedModelMaterial {
                hidden: true,
                anim_vfx: material(
                    "AnimatedVFX",
                    &[
                        ("RotationMap1", "art\\turn"),
                        ("AnimatedTexture1", "art\\fire"),
                        ("AnimatedTexture2", "art\\smoke"),
                    ],
                )
                .anim_vfx(),
                ..slot.clone()
            },
            ResolvedModelMaterial {
                anim_layers: material(
                    "AnimatedUV",
                    &[
                        ("AnimatedTexture1", "art\\fog"),
                        ("AnimatedTexture2", "art\\haze"),
                        ("FresnelGradient", "art\\rim"),
                    ],
                )
                .anim_layers(),
                ..slot.clone()
            },
        ];
        hull.materials = vec![ResolvedModelMaterial {
            material_name: "Ship_Hull".into(),
            world_surface: true,
            ..slot.clone()
        }];
        // Its colour changes, so it cannot share the surface.
        glows.blend = ModelBlend::Opaque;
        glows.color = Some(Curve {
            keys: [0.0, 1.0]
                .map(|t| Keyframe {
                    t,
                    value: [t, 1.0, 1.0, 1.0],
                    interp: Interp::Linear,
                })
                .to_vec(),
            loop_mode: CurveLoopMode::Once,
            cycle_duration: None,
        });
        glows.materials = vec![ResolvedModelMaterial {
            material_name: "ship_glow".into(),
            diffuse_texture: picture("glow"),
            world_surface: true,
            ..slot
        }];
        fx
    }

    /// A world that plays effects, without the game's files.
    fn world() -> (World, Schedule) {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(bevy::transform::StaticTransformOptimizations::default());
        world.init_resource::<FxTextureCache>();
        world.init_resource::<crate::fx_budget::FxRelevanceBudget>();
        world.init_resource::<crate::projectile_oracle::ProjectileOracle>();
        world.init_resource::<crate::blaster::BlasterBatchSystem>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<SoftParticleMaterial>>();
        world.init_resource::<Assets<ProjectorDecalMaterial>>();
        world.init_resource::<Assets<crate::distortion::DistortionMaterial>>();
        world.init_resource::<FxSoundQueue>();
        let mut schedule = Schedule::default();
        schedule.add_systems((materialize_pending_fx_spawns, step_fx_instances).chain());
        (world, schedule)
    }

    /// What a reading thread and [`FxTextureCache::drain_prewarm`] leave behind.
    fn put(world: &mut World, file: &PrewarmJob) {
        let picture = world.resource_mut::<Assets<Image>>().add(Image::default());
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::default()));
        let look = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        world
            .resource_mut::<FxTextureCache>()
            .put(file, picture, mesh, look);
    }

    #[test]
    fn an_effect_lists_exactly_the_files_that_its_nodes_ask_for() {
        let fx = Arc::new(effect_with_everything());
        let files = FxTextureCache::default().missing_files(&fx);
        assert_eq!(files.len(), 26, "{files:#?}");
        for left_out in &files {
            let (mut world, mut schedule) = world();
            for file in files.iter().filter(|file| *file != left_out) {
                put(&mut world, file);
            }
            let held = world.resource::<FxTextureCache>().files_held();
            let who = EntityId(30);
            world.spawn((FxId(who), Transform::IDENTITY, GlobalTransform::IDENTITY));
            let effect = spawn_actor_fx_at(&mut world.commands(), (*fx).clone(), who, who);
            world.flush();
            for _ in 0..3 {
                world
                    .resource_mut::<Time>()
                    .advance_by(Duration::from_secs_f32(0.02));
                schedule.run(&mut world);
            }
            assert!(world.get::<FxInstance>(effect).is_some());
            let cache = world.resource::<FxTextureCache>();
            assert!(cache.holds(left_out), "nothing asks for {left_out:?}");
            assert_eq!(
                cache.files_held(),
                held + 1,
                "without {left_out:?}, a file that is not in the list was asked for"
            );
        }
    }

    /// A world in which effects wait, and an effect that lacks one picture.
    fn waiting_effect() -> (World, Schedule, Entity, PrewarmJob) {
        let (mut world, _) = world();
        let tmp = std::env::temp_dir().join("openhero-fx-waits");
        let _ = std::fs::create_dir_all(tmp.join("Assets"));
        let install = tor_vfs::Install::open(&tmp).expect("an install without files");
        world.insert_resource(SharedInstall(Arc::new(install)));
        world.init_resource::<EffectsOnTheirWay>();
        let mut schedule = Schedule::default();
        schedule.add_systems(materialize_pending_fx_spawns);

        let spec = br"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxProjectorList'>
                <e><f name='_fxName'>glow</f><f name='_fxProjectionTexture'>waits_for_this.dds</f></e>
            </f>
        </node></marshalData></nodeWClasses>";
        let fx = swtor_combat_data::fx::resolve_with("test/glow", |path| {
            path.ends_with("glow.fxspec").then(|| spec.to_vec())
        })
        .expect("the effect resolves");
        let missing = world.resource::<FxTextureCache>().missing_files(&fx);
        let [missing] = &missing[..] else {
            panic!("{missing:?}");
        };
        let effect = spawn_world_fx(&mut world.commands(), fx, Vec3::ZERO);
        world.flush();
        (world, schedule, effect, missing.clone())
    }

    fn plays(world: &World, effect: Entity) -> bool {
        let plays = world.get::<FxInstance>(effect).is_some();
        assert_eq!(plays, world.get::<PendingFxSpawn>(effect).is_none());
        plays
    }

    fn waiting(world: &World) -> usize {
        world.resource::<EffectsOnTheirWay>().0
    }

    #[test]
    fn an_effect_starts_once_its_files_are_read() {
        let (mut world, mut schedule, effect, missing) = waiting_effect();
        for _ in 0..3 {
            schedule.run(&mut world);
            assert!(!plays(&world, effect));
            assert_eq!(waiting(&world), 1);
        }
        put(&mut world, &missing);
        schedule.run(&mut world);
        assert!(plays(&world, effect));
        assert!(world.get::<WaitsForFiles>(effect).is_none());
        assert_eq!(waiting(&world), 0);

        // The next one of its kind does not wait.
        let fx = world.get::<FxInstance>(effect).unwrap().spec.clone();
        let next = spawn_world_fx(&mut world.commands(), (*fx).clone(), Vec3::ZERO);
        world.flush();
        schedule.run(&mut world);
        assert!(plays(&world, next));
    }

    #[test]
    fn an_effect_does_not_wait_forever() {
        let (mut world, mut schedule, effect, _) = waiting_effect();
        schedule.run(&mut world);
        assert!(!plays(&world, effect));
        world.get_mut::<WaitsForFiles>(effect).unwrap().since -= LIMIT;
        schedule.run(&mut world);
        assert!(plays(&world, effect));
        assert_eq!(waiting(&world), 0);
    }

    #[test]
    fn an_effect_that_is_stopped_while_it_waits_never_starts() {
        let (mut world, mut schedule, effect, missing) = waiting_effect();
        schedule.run(&mut world);
        world.entity_mut(effect).insert(FxStopNow);
        put(&mut world, &missing);
        schedule.run(&mut world);
        assert!(world.get_entity(effect).is_err());
        assert_eq!(waiting(&world), 0);
    }

    #[test]
    fn a_weapon_and_a_program_without_the_count_do_not_wait() {
        let (mut world, mut schedule, effect, _) = waiting_effect();
        world.get_mut::<PendingFxSpawn>(effect).unwrap().is_weapon = true;
        schedule.run(&mut world);
        assert!(plays(&world, effect));

        let (mut world, mut schedule, effect, _) = waiting_effect();
        world.remove_resource::<EffectsOnTheirWay>();
        schedule.run(&mut world);
        assert!(plays(&world, effect));
    }
}
