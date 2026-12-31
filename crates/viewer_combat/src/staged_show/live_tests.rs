//! Plays the scene outside Tython's Gnarls from the game's own data, through
//! the compiled engine: the area's spawners, their scripts, the bodies with
//! their animations, and the effects with their projectiles and sounds.
//!
//! Needs the SWTOR install, so it is ignored by default:
//! `cargo test --release -p viewer_combat gnarls -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use bevy::time::TimeUpdateStrategy;
use bevy::transform::TransformSystems;
use viewer::model::{Spawner, SpawnerKind};
use viewer::state::{AreaMaterials, SharedCatalog, SharedInstall};
use viewer_fx::fx;

use super::*;

const TYTHON: &str = "4611686019869492753";
const SCENE: &str = "enc.location.tython.mob.poi02.e01_gnarls_staged0";
const GUARD: &str = "npc.location.tython.mob.humanoid.gnarls_guard";
/// The middle of the scene, in Bevy's metres.
const MIDDLE: Vec3 = Vec3::new(-100.0, -32.0, -1003.0);
const DT: f32 = 1.0 / 30.0;

fn armory(catalog: Arc<PrototypeCatalog>, install: &tor_vfs::Install) -> Armory {
    let mut armory = Armory::for_scenes(catalog);
    armory.actions = swtor_combat_data::actions::table_for_body(install, "bfnnew")
        .ok()
        .map(Arc::new);
    armory
}

#[test]
#[ignore = "needs the SWTOR install"]
fn the_scene_outside_the_gnarls_plays() {
    let root = tor_vfs::Install::find().expect("the SWTOR install");
    let install = Arc::new(tor_vfs::Install::open(&root).expect("open the install"));
    let catalog = Arc::new(PrototypeCatalog::with_abilities(&install));
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let area = Arc::new(swtor_world::areas::ParsedArea::read(&install, TYTHON).unwrap());
    let (_, spawners, _) = swtor_world::spawners::area_spawners_from(&area);
    let cast: Vec<Spawner> = spawners
        .into_iter()
        .filter(|s| s.kind == SpawnerKind::Creature && s.fqn.starts_with(SCENE))
        .filter(|s| Vec3::from(s.position).distance(MIDDLE) < 45.0)
        .collect();

    let mut game = crate::new_game(false);
    game.world.units.clear();
    let mut player = sim::Unit::new(PLAYER, 1_000_000, [0; 3], false);
    player.position = viewer::from_bevy(MIDDLE).map(|v| v.round() as i32);
    game.world.units.push(player);
    let mut ledger = SpawnLedger::default();
    let mut walk = Walk::default();
    let mut names = HashMap::new();
    let (mut guards, mut staging) = (vec![], 0);
    for (n, spawner) in cast.iter().enumerate() {
        let id = EntityId(100 + n as u32);
        let record = swtor_combat_data::encounter::posted_record(&source, spawner).unwrap();
        let script = swtor_world::catalog::spawner_script_from(&source, spawner)
            .filter(|script| is_show(&install, &catalog, *script));
        staging += usize::from(script.is_some());
        ledger.place(id, spawner.position, script);
        let at = viewer::from_bevy(Vec3::from(spawner.position)).map(|v| v.round() as i32);
        game.world
            .units
            .push(sim::Unit::new(id, 1_000_000, at, record != GUARD));
        game.foe_records.insert(id, record.clone());
        walk.foes.insert(id, Default::default());
        if record == GUARD {
            guards.push(id);
        }
        names.insert(
            id,
            format!("{} {}", record.rsplit('.').next().unwrap(), id.0),
        );
    }
    println!(
        "{} characters, {staging} of them with a scene: {names:?}",
        cast.len()
    );
    assert_eq!(guards.len(), 4, "the guards");
    assert!(staging >= 3, "the raiders have scripts");

    // Each guard has one head, and they do not all look the same.
    let looks: Vec<_> = cast
        .iter()
        .zip(100..)
        .filter(|(_, id)| guards.contains(&EntityId(*id)))
        .map(|(s, id)| {
            let look = viewer::appearance::appearance_for_spawner(&install, &catalog, s).unwrap();
            let of = |slot| look.slots.iter().filter(|s| s.slot == slot).count();
            assert_eq!(of("head"), 1);
            assert!(of("hair") <= 1);
            let slots: Vec<_> = look.slots.iter().map(|s| (&s.slot, s.model)).collect();
            println!("guard {id}: {slots:?}");
            format!("{slots:?}")
        })
        .collect();
    assert!(looks.iter().collect::<BTreeSet<_>>().len() > 2);

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            DT,
        )))
        .insert_resource(SharedInstall(install.clone()))
        .insert_resource(SharedCatalog(catalog.clone()))
        .insert_resource(openhero_state::ParsedAreaCache(area.clone()))
        .insert_resource(armory(catalog.clone(), &install))
        .insert_resource(AreaMaterials {
            install: install.clone(),
            library: viewer::materials::Library::default(),
            reported: 0,
            enabled: false,
            draw_distance: 0.0,
            prop_budget: 0,
            decode_budget: 0,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: Instant::now(),
            decoding: Default::default(),
            decoded: Default::default(),
        });
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<fx::SoftParticleMaterial>>()
        .init_resource::<Assets<fx::ProjectorDecalMaterial>>()
        .init_resource::<Assets<viewer_fx::distortion::DistortionMaterial>>()
        .init_resource::<Assets<viewer::animated_vfx::AnimatedVfxMaterial>>()
        .init_resource::<Assets<viewer::animated_uv::AnimatedUvMaterial>>()
        .init_resource::<Assets<viewer::animated_flipbook::AnimatedFlipbookMaterial>>()
        .init_resource::<Assets<viewer_fx::blaster::BlasterBoltMaterial>>()
        .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
        .init_resource::<viewer::state::CutsceneState>()
        .init_resource::<viewer_bodies::ClipClock>()
        .init_resource::<driven::DefeatRagdolls>()
        .init_resource::<driven::ClipBank>()
        .init_resource::<driven::PlayerLocked>()
        .init_resource::<driven::Bolts>()
        .init_resource::<driven::CombatSoundQueue>()
        .init_resource::<Asks>()
        .init_resource::<viewer_bodies::held_hits::HeldHits>()
        .init_resource::<viewer_fx::bolt_hits::BoltHits>()
        .init_resource::<viewer_fx::blaster::BlasterBatchSystem>()
        .init_resource::<viewer_fx::fx_budget::FxRelevanceBudget>()
        .init_resource::<viewer_fx::projectile_oracle::ProjectileOracle>()
        .init_resource::<viewer_fx::bolt_lights::EffectLightBudget>()
        .init_resource::<viewer_fx::bolt_lights::BoltLights>()
        .init_resource::<fx::FxCues>()
        .init_resource::<fx::FxStops>()
        .init_resource::<fx::FxLookStops>()
        .init_resource::<fx::FxAppearances>()
        .init_resource::<fx::FxScripts>()
        .init_resource::<fx::FxCameraShake>()
        .init_resource::<fx::FxAreaWind>()
        .init_resource::<fx::FxSoundQueue>()
        .init_resource::<fx::FxTextureCache>()
        .init_resource::<fx::FxBillboardBatchPool>()
        .init_resource::<StagedShows>()
        .add_systems(
            Update,
            (
                play_shows,
                viewer_bodies::attach_drivers,
                viewer_fx::release_held_hits,
                fx::spawn_fx,
                fx::watch_activations,
                viewer_bodies::animate_skinned_bodies,
                viewer_fx::fly_bolts,
                fx::end_appearances,
                fx::step_scripts,
            )
                .chain(),
        )
        .add_systems(
            PostUpdate,
            viewer_bodies::bind_skins.before(TransformSystems::Propagate),
        )
        .add_systems(
            PostUpdate,
            (
                fx::mirror_body_ids,
                fx::materialize_pending_fx_spawns,
                fx::step_fx_instances,
                fx::step_fx,
            )
                .chain()
                .after(TransformSystems::Propagate),
        );
    for (spawner, id) in cast.iter().zip(100..) {
        let world = app.world_mut();
        let out = world.resource_scope(|w, mut meshes: Mut<Assets<Mesh>>| {
            w.resource_scope(|w, mut materials: Mut<Assets<StandardMaterial>>| {
                w.resource_scope(|w, mut images: Mut<Assets<Image>>| {
                    viewer_bodies::dress_area_npc(
                        &mut w.commands(),
                        &mut game,
                        &install,
                        &catalog,
                        spawner,
                        None,
                        &mut HashMap::new(),
                        &mut None,
                        &mut Vec::new(),
                        &mut HashMap::new(),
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
            panic!("{} is not dressed: {:?}", spawner.name, game.log);
        };
        world.entity_mut(root).insert((
            viewer_bodies::Body(EntityId(id)),
            viewer_bodies::fx::FxId(EntityId(id)),
            Transform::from_translation(Vec3::from(spawner.position)),
        ));
    }
    app.insert_resource(game)
        .insert_resource(ledger)
        .insert_resource(walk);
    app.world_mut().spawn((
        Camera3d::default(),
        viewer::MainCamera,
        Transform::from_translation(MIDDLE).looking_at(MIDDLE + Vec3::X * 15.0, Vec3::Y),
    ));

    let mut effects: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen: BTreeSet<Entity> = BTreeSet::new();
    let mut sounds: BTreeMap<String, usize> = BTreeMap::new();
    let mut flights = HashMap::new();
    let mut parried: BTreeSet<u32> = BTreeSet::new();
    let started = Instant::now();
    for frame in 0..(30.0 / DT) as u32 {
        app.update();
        if frame < 90 {
            // The scripts, the clips and the effects are read on other threads.
            std::thread::sleep(Duration::from_millis(15));
        }
        let world = app.world_mut();
        for p in world
            .resource::<viewer_fx::projectile_oracle::ProjectileOracle>()
            .in_flight()
        {
            let flight = flights.entry(p.tx_id).or_insert((
                p.caster,
                p.target,
                p.position,
                p.position,
                p.target_pos,
            ));
            flight.3 = p.position;
        }
        let mut q = world.query::<(Entity, &fx::FxInstance)>();
        for (e, inst) in q.iter(world) {
            if seen.insert(e) {
                let name = |id: EntityId| names.get(&id).cloned().unwrap_or("nobody".into());
                let who = name(inst.caster_id());
                let on = inst.target_id().map_or("a place".into(), name);
                *effects
                    .entry(format!("{who} on {on}: {}", inst.spec_name()))
                    .or_default() += 1;
            }
        }
        for s in world.resource_mut::<fx::FxSoundQueue>().0.drain(..) {
            *sounds.entry(s.start_event).or_default() += 1;
        }
        let mut bodies = world.query::<(&viewer_bodies::Body, &driven::Driven)>();
        for (body, driven) in bodies.iter(world) {
            if guards.contains(&body.0) && driven.is_acting() {
                parried.insert(body.0.0);
            }
        }
    }
    // The shots still on their way when the time is up have no end yet.
    for p in app
        .world()
        .resource::<viewer_fx::projectile_oracle::ProjectileOracle>()
        .in_flight()
    {
        flights.remove(&p.tx_id);
    }
    println!(
        "{:.1} s for 30 s of the scene",
        started.elapsed().as_secs_f32()
    );
    for (what, n) in &effects {
        println!("  {n:>3} x {what}");
    }
    println!("sounds: {sounds:?}\nguards that parry or act: {parried:?}");
    let shows = app.world().resource::<StagedShows>();
    for (id, part) in &shows.parts {
        println!(
            "{}: clock {:.1}, timers {:?}",
            names[id], part.now, part.timers
        );
    }
    let (mut at_guards, mut at_places, mut returned) = (0, 0, 0);
    for (caster, target, from, to, end) in flights.values() {
        let game = app.world().resource::<Game>();
        let feet = |id| viewer::to_bevy(game.world.unit(id).unwrap().position);
        println!(
            "shot of {} at {target:?}: {from:.1} to {to:.1}, aimed at {end:.1}",
            names[caster]
        );
        assert!(to.distance(*end) < 4.0, "it reaches its end");
        let start = match target {
            Some(on) if on == caster => {
                // A deflected shot flies back from a guard.
                returned += 1;
                assert!(guards.iter().any(|g| from.distance(feet(*g)) < 6.0));
                continue;
            }
            Some(on) if guards.contains(caster) => {
                assert!(!guards.contains(on), "the guards move only the raiders");
                *caster
            }
            Some(on) => {
                assert!(guards.contains(on), "the raiders shoot at the guards");
                at_guards += 1;
                *caster
            }
            None => {
                at_places += 1;
                *caster
            }
        };
        assert!(from.distance(feet(start)) < 5.0, "it starts at the shooter");
    }
    println!("{at_guards} shots at guards, {at_places} at places, {returned} sent back");
    assert!(at_guards > 0 && at_places > 0);
    assert!(!parried.is_empty(), "a guard parries");
    assert!(!sounds.is_empty(), "the scene sounds");
}

/// Every placed character of Tython as the game dresses it. Nobody has two
/// heads, and those who share a record do not all look the same.
#[test]
#[ignore = "needs the SWTOR install"]
fn characters_of_a_shared_record_look_different() {
    let root = tor_vfs::Install::find().expect("the SWTOR install");
    let install = tor_vfs::Install::open(&root).expect("open the install");
    let catalog = PrototypeCatalog::new(&install);
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let area = swtor_world::areas::ParsedArea::read(&install, TYTHON).unwrap();
    let (_, spawners, _) = swtor_world::spawners::area_spawners_from(&area);
    let mut looks: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in spawners.iter().filter(|s| s.kind == SpawnerKind::Creature) {
        let Ok(record) = swtor_combat_data::encounter::posted_record(&source, s) else {
            continue;
        };
        let Ok(look) = viewer::appearance::appearance_for_spawner(&install, &catalog, s) else {
            continue;
        };
        for slot in ["head", "hair", "chest"] {
            let worn = look.slots.iter().filter(|s| s.slot == slot).count();
            assert!(worn <= 1, "{record} has {worn} of {slot}");
        }
        let slots: Vec<_> = look.slots.iter().map(|s| (&s.slot, s.model)).collect();
        let look = format!("{} {slots:?}", look.body_type);
        looks.entry(record).or_default().push(look);
    }
    let mut mixed = 0;
    for (record, all) in &looks {
        let different = all.iter().collect::<BTreeSet<_>>().len();
        if different > 1 {
            mixed += 1;
            println!("{record}: {different} looks among {}", all.len());
        }
    }
    println!("{mixed} of {} records come in several looks", looks.len());
    assert!(looks[GUARD].iter().collect::<BTreeSet<_>>().len() > 2);
    assert!(mixed >= 5);
}
