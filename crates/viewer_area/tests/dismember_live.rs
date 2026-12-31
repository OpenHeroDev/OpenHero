//! Traces dismemberment on live game data, through the compiled engine.
//!
//! A real Jedi Knight ability kills a real dressed enemy. The kill is taken
//! from the sim's own events, the real driver and ragdoll throw the body down,
//! and the real cut parts its pieces. The parted skin is then posed as the
//! graphics card poses it, and no triangle may be drawn out across the cut.
//!
//! Needs the SWTOR install, so it is ignored by default:
//! `cargo test --release -p viewer_area --test dismember_live -- --ignored --nocapture`

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use bevy::mesh::VertexAttributeValues;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use bevy::transform::TransformPlugin;
use play::{Aim, EntityId, Intent};
use swtor_story::scene_cast::SceneCast;
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;
use viewer::state::{AreaMaterials, CutsceneState, SharedCatalog, SharedInstall};
use viewer::{Game, PLAYER, Walk, to_bevy};
use viewer_bodies::dismember::{self, Cast, GLOW_SECS, Kills, Place, Severed, Wounds};
use viewer_bodies::driven::{self, Asks, ClipBank};
use viewer_bodies::{AreaLook, Body, SkinnedBody};

const SABER: &str = "/resources/art/dynamic/weapon/model/saber_high01_a01_v01.gr2";
const FOE: EntityId = EntityId(77);
const DT: f32 = 1.0 / 60.0;

/// A record's look, with a lightsaber in its hand when `armed`.
fn look(install: &Install, catalog: &PrototypeCatalog, record: &str, armed: bool) -> AreaLook {
    use viewer::appearance as ap;
    let own = ap::appearance_for_record(install, catalog, record).unwrap_or_else(|e| {
        let near = catalog.names_starting_with("npc.companion.");
        panic!("{e}; there are {near:?}")
    });
    let weapons = if armed {
        swtor_world::appearance::WeaponMeshes {
            melee: Some(SABER.into()),
            melee_fx_spec: Some("all_lightsaber_dynamic".into()),
            melee_hue: Some("AMETHYST".into()),
            melee_weapon_color: Some("purple".into()),
            ..Default::default()
        }
    } else {
        Default::default()
    };
    AreaLook {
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
    }
}

struct Data {
    install: Arc<Install>,
    catalog: Arc<PrototypeCatalog>,
    cast: Arc<OnceLock<SceneCast>>,
}

fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| {
        let root = Install::find().expect("the SWTOR install");
        let install = Arc::new(Install::open(&root).expect("open the install"));
        let catalog = Arc::new(PrototypeCatalog::with_abilities(&install));
        let cast = Arc::new(OnceLock::new());
        let _ = cast.set(SceneCast::read(&install, &catalog));
        Data {
            install,
            catalog,
            cast,
        }
    })
}

/// The game's own step from a sim event to the asks of the bodies.
fn react(game: Res<Game>, mut asks: ResMut<Asks>, mut seen: Local<u64>) {
    if std::mem::replace(&mut *seen, game.world.now) != game.world.now {
        driven::asks_from_events_at(&game.world.events, game.world.now, &mut asks);
    }
}

/// A foe of this record in front of the player, dressed and standing.
fn stage(record: &str) -> (App, Entity) {
    let d = data();
    let mut game = viewer_area::config::new_game(false);
    game.world.rules = Default::default();
    game.world.units.clear();
    let mut player = sim::Unit::new(PLAYER, 1_000_000_000, [0; 3], false);
    player.blade = sim::Blade::Lightsaber;
    game.world.units.push(player);
    let mut foe = sim::Unit::new(FOE, 1, [0, 150, 0], true);
    foe.toughness = 3;
    game.world.units.push(foe);
    game.foe_records.insert(FOE, record.to_string());
    game.menu.gameplay.graphics.dismemberment = true;

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            DT,
        )))
        .insert_resource(SharedInstall(d.install.clone()))
        .insert_resource(SharedCatalog(d.catalog.clone()))
        .insert_resource(AreaMaterials {
            install: d.install.clone(),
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
        })
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
        .init_resource::<CutsceneState>()
        .init_resource::<viewer_bodies::ClipClock>()
        .init_resource::<ClipBank>()
        .init_resource::<Asks>()
        .init_resource::<driven::DefeatRagdolls>()
        .init_resource::<driven::PlayerLocked>()
        .init_resource::<driven::Bolts>()
        .init_resource::<driven::CombatSoundQueue>()
        .init_resource::<Walk>()
        .init_resource::<Kills>()
        .insert_resource(Cast(Some(d.cast.clone())))
        .add_systems(
            Update,
            (
                react,
                viewer_bodies::attach_drivers,
                dismember::mend,
                dismember::choose,
                viewer_bodies::animate_skinned_bodies,
                dismember::dismember,
                dismember::cool,
            )
                .chain(),
        )
        .add_systems(
            PostUpdate,
            viewer_bodies::bind_skins.before(bevy::transform::TransformSystems::Propagate),
        );

    let look = look(&d.install, &d.catalog, record, false);
    let spawner = viewer::model::Spawner {
        name: record.into(),
        path: record.into(),
        fqn: record.into(),
        kind: viewer::model::SpawnerKind::Creature,
        encounter: None,
        encounter_instance: None,
        idle: None,
        position: to_bevy([0, 150, 0]).to_array(),
        rotation: fmt_swtor::math::Quat::IDENTITY,
    };
    let mut library = viewer::materials::Library::default();
    let world = app.world_mut();
    let out = world.resource_scope(|w, mut meshes: Mut<Assets<Mesh>>| {
        w.resource_scope(|w, mut materials: Mut<Assets<StandardMaterial>>| {
            w.resource_scope(|w, mut images: Mut<Assets<Image>>| {
                viewer_bodies::dress_area_npc(
                    &mut w.commands(),
                    &mut game,
                    &d.install,
                    &d.catalog,
                    &spawner,
                    Some(&look),
                    &mut HashMap::new(),
                    &mut None,
                    &mut Vec::new(),
                    &mut HashMap::new(),
                    &mut library,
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
    world
        .entity_mut(root)
        .insert((Body(FOE), Transform::from_translation(to_bevy([0, 150, 0]))));
    app.insert_resource(game);
    app.update();
    // There is no camera here, and a body no camera sees is not posed.
    let pieces = app.world().get::<SkinnedBody>(root).expect("a body");
    for piece in pieces.pieces.clone() {
        app.world_mut().entity_mut(piece).remove::<ViewVisibility>();
    }
    finish_clip_loads(&mut app);
    for _ in 0..20 {
        app.update();
    }
    finish_clip_loads(&mut app);
    (app, root)
}

/// Waits with the clock stopped until every clip the body has asked for is
/// decoded. The clips decode on other threads, so without the wait two runs of
/// the same death could start it on different frames.
fn finish_clip_loads(app: &mut App) {
    let running = std::mem::replace(
        &mut *app.world_mut().resource_mut::<TimeUpdateStrategy>(),
        TimeUpdateStrategy::ManualDuration(Duration::ZERO),
    );
    let started = Instant::now();
    loop {
        app.update();
        if app.world().resource::<ClipBank>().in_flight_count() == 0 {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the clips never finished loading"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    app.insert_resource(running);
}

/// Kills the foe with a real ability of the sim, and takes the kill from the
/// sim's events as the game does.
fn kill(app: &mut App, place: Option<Place>) {
    let id = play::rotation::ability("abl.jedi_knight.slash");
    let intents = [
        (PLAYER, Intent::SetTarget(Some(FOE))),
        (
            PLAYER,
            Intent::Use {
                ability: id,
                aim: Aim::Target(FOE),
            },
        ),
    ];
    let mut dead = false;
    for _ in 0..100 {
        {
            let world = &mut app.world_mut().resource_mut::<Game>().world;
            if world.abilities.is_empty() || world.ability(id).is_none() {
                let mut def = sim::AbilityDef::instant(id, 1_000, 450);
                def.on_gcd = false;
                world.abilities = vec![def];
            }
            world.step(&intents);
            dead = !world.unit(FOE).expect("the foe").alive();
        }
        app.world_mut()
            .run_system_cached(dismember::note_kills)
            .expect("note_kills runs");
        if dead {
            break;
        }
    }
    assert!(dead, "the foe never died");
    if place.is_some() {
        let mut kills = app.world_mut().resource_mut::<Kills>();
        let kill = kills.waiting.get_mut(&FOE).expect("a lightsaber kill");
        kill.forced = place;
    }
}

/// The most any triangle is drawn out, in metres: those of the body's skin,
/// and those a cloth's own joints hold, which swing. Then how many triangles
/// the body has.
fn drawn_out(world: &World, root: Entity) -> ([f32; 2], usize) {
    let body = world.get::<SkinnedBody>(root).expect("a body");
    let children = world.get::<Children>(root).expect("children");
    let wounds = children
        .iter()
        .filter(|c| world.get::<Wounds>(*c).is_some());
    let bones = body.set.skeleton.skeleton.len();
    let (mut worst, mut count) = ([0.0f32; 2], 0);
    for piece in body.pieces.iter().copied().chain(wounds) {
        let skin = world.get::<SkinnedMesh>(piece).expect("skinned");
        let binds = world.resource::<Assets<SkinnedMeshInverseBindposes>>();
        let binds = binds.get(&skin.inverse_bindposes).expect("bind pose");
        let joints: Vec<Mat4> = skin
            .joints
            .iter()
            .zip(binds.iter())
            .map(|(j, b)| world.get::<GlobalTransform>(*j).expect("joint").to_matrix() * *b)
            .collect();
        let mesh = world.resource::<Assets<Mesh>>();
        let mesh = mesh
            .get(&world.get::<Mesh3d>(piece).expect("mesh").0)
            .expect("kept");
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
            panic!("not a skinned mesh");
        };
        let own: Vec<bool> = skin
            .joints
            .iter()
            .map(|j| body.joints.iter().position(|b| b == j) >= Some(bones))
            .collect();
        let swings = |v: usize| (0..4).any(|k| weights[v][k] > 0.0 && own[usize::from(held[v][k])]);
        let bent: Vec<Vec3> = (0..at.len())
            .map(|i| {
                let p = Vec3::from_array(at[i]);
                (0..4)
                    .map(|k| joints[usize::from(held[i][k])].transform_point3(p) * weights[i][k])
                    .sum()
            })
            .collect();
        let list: Vec<usize> = mesh.indices().expect("indexed").iter().collect();
        for t in list.chunks_exact(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let rest = Vec3::from_array(at[a]).distance(Vec3::from_array(at[b]));
                let kind = usize::from(swings(a) || swings(b));
                worst[kind] = worst[kind].max(bent[a].distance(bent[b]) - rest);
            }
            count += 1;
        }
    }
    (worst, count)
}

/// How far the cut part's joint is from the joint above it.
fn apart(world: &World, root: Entity, node: &str, above: &str) -> f32 {
    let body = world.get::<SkinnedBody>(root).expect("a body");
    let place = |name: &str| {
        let bones = &body.set.skeleton.skeleton;
        let at = bones.iter().position(|b| b.name == name).expect(name);
        world
            .get::<GlobalTransform>(body.joint(at).expect("a drawn joint"))
            .expect("placed")
            .translation()
    };
    place(node).distance(place(above))
}

/// The lowest and the highest place of the drawn joints. The skeleton's own
/// root and camera joints move no skin, and are left out.
fn heights(world: &World, root: Entity) -> (f32, f32) {
    let body = world.get::<SkinnedBody>(root).expect("a body");
    body.active_joints
        .iter()
        .filter(|(i, _)| {
            let name = body.set.skeleton.skeleton.get(*i).map(|b| b.name.as_str());
            // An empty weapon's place has no skin either.
            !matches!(name, Some("GrannyRootBone" | "Bip01" | "Camera"))
                && !name.is_some_and(|n| n.starts_with("socket_") || n.starts_with("vfx_"))
        })
        .map(|(_, j)| world.get::<GlobalTransform>(*j).expect("placed"))
        .map(|t| t.translation().y)
        .fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)))
}

const FOES: [&str; 5] = [
    "npc.location.belsavis.mob.humanoid.escaped_prisoners.anomid_eliminator",
    "npc.location.hoth.mob.humanoid.imperial.imperial_bloodsworn",
    "npc.location.flashpoint.republic.revan.enemy.prison_sith_warrior",
    "npc.location.tatooine.bronze.imperial.tresspassing.elite_troopers",
    "npc.location.voss.class.trooper.kill_gormak_snipers.gormak_sniper",
];

const PLACES: [(Place, &str, &str); 8] = [
    (Place::Head, "Head", "Neck"),
    (Place::Waist, "LowerBack", "Pelvis"),
    (Place::LeftArm, "LeftShoulder", "Chest"),
    (Place::RightArm, "RightShoulder", "Chest"),
    (Place::LeftForearm, "LeftElbow", "LeftShoulder"),
    (Place::RightForearm, "RightElbow", "RightShoulder"),
    (Place::LeftLeg, "LeftHip", "Pelvis"),
    (Place::RightLeg, "RightHip", "Pelvis"),
];

fn trace(record: &str) {
    let mut whole_stretch = [0.0f32; 2];
    let more = |a: [f32; 2], b: [f32; 2]| [a[0].max(b[0]), a[1].max(b[1])];
    let mut refused = Vec::new();
    let mut failed = Vec::new();
    // The same fall without a cut, to compare with.
    {
        let (mut app, root) = stage(record);
        kill(&mut app, None);
        app.world_mut().resource_mut::<Kills>().waiting.clear();
        for _ in 0..120 {
            // Nothing waits to cut it, so it is told to fall every frame.
            app.world_mut()
                .resource_mut::<driven::DefeatRagdolls>()
                .falls
                .insert(
                    FOE,
                    driven::Fall {
                        up: Vec3::Y,
                        acted: false,
                    },
                );
            app.update();
            whole_stretch = more(whole_stretch, drawn_out(app.world(), root).0);
        }
        assert!(app.world().get::<Severed>(root).is_none());
        let ragdolls = app.world().resource::<driven::DefeatRagdolls>();
        assert!(ragdolls.is_active(FOE), "the whole body fell as a ragdoll");
    }
    for (place, node, above) in PLACES {
        let (mut app, root) = stage(record);
        let (_, before) = drawn_out(app.world(), root);
        let start = Instant::now();
        kill(&mut app, Some(place));
        let (mut cut_at, mut worst, mut wounds) = (None, [0.0f32; 2], 0);
        let mut joined = 0.0;
        let mut slowest = (Duration::ZERO, 0);
        let (mut frames, mut cutting) = (Vec::new(), Duration::ZERO);
        for frame in 0..120 {
            // At about the pace of the game, for the worker that parts it.
            // `OPENHERO_TEST_PACE` sets other milliseconds a frame.
            let pace = std::env::var("OPENHERO_TEST_PACE").ok();
            let pace = pace.and_then(|p| p.parse().ok()).unwrap_or(4);
            std::thread::sleep(Duration::from_millis(pace));
            let t = Instant::now();
            app.update();
            let took = t.elapsed();
            slowest = slowest.max((took, frame));
            frames.push(took);
            if cut_at.is_none() && app.world().get::<Severed>(root).is_some() {
                cut_at = Some(frame);
                cutting = took;
                let heard = &app.world().resource::<driven::CombatSoundQueue>().0;
                let heard: Vec<_> = heard
                    .iter()
                    .filter(|s| s.event.starts_with("cut_"))
                    .collect();
                let names: Vec<&str> = heard.iter().map(|s| s.event).collect();
                eprintln!("    {place:?} sounds {names:?}");
                assert!(
                    swtor_combat_data::combat_audio::SABER_CUTS
                        .iter()
                        .any(|cut| cut.layers == names),
                    "one whole sound: {names:?}"
                );
                assert!(heard.iter().all(|s| s.at == to_bevy([0, 150, 0])));
                let edge = app.world().get::<Severed>(root).unwrap().edge;
                eprintln!(
                    "    {place:?} edge {:.2} m, {:.0}% capped, {:.1} mm off the flat cut",
                    edge.length,
                    edge.capped * 100.0,
                    edge.off * 1000.0
                );
                // The elbow has no other part of the body beside it, so the
                // cut there is flat all the way round.
                let forearm = matches!(place, Place::LeftForearm | Place::RightForearm);
                assert!(
                    !forearm || (edge.off < 5e-4 && edge.capped > 0.99),
                    "{edge:?}"
                );
                assert!(edge.off < 0.04 && edge.capped > 0.5, "{place:?}: {edge:?}");
                joined = apart(app.world(), root, node, above);
                wounds = drawn_out(app.world(), root).1 - before;
            }
            if cut_at.is_some() {
                worst = more(worst, drawn_out(app.world(), root).0);
            }
        }
        frames.sort();
        eprintln!(
            "    cutting frame {:.1} ms, median frame {:.1} ms",
            cutting.as_secs_f64() * 1000.0,
            frames[frames.len() / 2].as_secs_f64() * 1000.0
        );
        let Some(cut_at) = cut_at else {
            // Cloth held on both sides of the cut keeps it together.
            refused.push(place);
            let world = app.world();
            let dolls = world.resource::<driven::DefeatRagdolls>();
            let driven = world.get::<driven::Driven>(root).expect("driven");
            eprintln!(
                "  {place:?} refused: ragdoll {}, part {:?}, creature {}, waiting {:?}",
                dolls.is_active(FOE),
                dolls.part_named(FOE, place.part()),
                driven.sets().creature,
                world.resource::<Kills>().waiting.get(&FOE),
            );
            continue;
        };
        let gone = apart(app.world(), root, node, above) - joined;
        let (low, high) = heights(app.world(), root);
        eprintln!(
            "  {place:?}: frame {cut_at}, {wounds} cap triangles, {gone:.2} m apart, joints from {low:.2} to {high:.2} m, skin drawn out {:.0} mm (whole {:.0}), cloth {:.0} mm (whole {:.0}), slowest frame {} at {:.1} ms, {:.1} s",
            worst[0] * 1000.0,
            whole_stretch[0] * 1000.0,
            worst[1] * 1000.0,
            whole_stretch[1] * 1000.0,
            slowest.1,
            slowest.0.as_secs_f64() * 1000.0,
            start.elapsed().as_secs_f64(),
        );
        if wounds == 0
            || gone < 0.05
            || low < -0.15
            || high > 1.2
            || worst[0] > whole_stretch[0] + 0.08
            || worst[1] > whole_stretch[1] + 0.25
        {
            failed.push(place);
        }
        // The wounds cool to black.
        for _ in 0..(GLOW_SECS / DT) as usize {
            app.update();
        }
        let world = app.world_mut();
        let laid: Vec<_> = world
            .query::<&Wounds>()
            .iter(world)
            .map(|w| w.material.clone())
            .collect();
        assert_eq!(laid.len(), 1);
        let material = world
            .resource::<Assets<StandardMaterial>>()
            .get(&laid[0])
            .expect("the caps' material");
        // The viewer swaps a lit material for a copy that never cools.
        assert!(material.unlit);
        let hot = material.base_color.to_linear().red > 0.01;
        assert!(!hot, "{place:?}: the wounds still glow");
        // It gets up whole.
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.world.reset_unit_for_respawn(FOE);
        }
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().get::<Severed>(root).is_none(), "{place:?}");
        assert_eq!(drawn_out(app.world(), root).1, before, "{place:?}");
    }
    eprintln!("  refused for cloth: {refused:?}");
    assert!(failed.is_empty(), "{record}: bad cuts {failed:?}");
    assert!(refused.len() <= 2, "{record}: nearly nothing can be cut");
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_real_enemy_is_cut_0() {
    eprintln!("== {}", FOES[0]);
    trace(FOES[0]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_real_enemy_is_cut_1() {
    eprintln!("== {}", FOES[1]);
    trace(FOES[1]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_real_enemy_is_cut_2() {
    eprintln!("== {}", FOES[2]);
    trace(FOES[2]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_real_enemy_is_cut_3() {
    eprintln!("== {}", FOES[3]);
    trace(FOES[3]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_real_enemy_is_cut_4() {
    eprintln!("== {}", FOES[4]);
    trace(FOES[4]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn the_story_s_people_stay_whole() {
    for record in [
        "npc.location.flashpoint.republic.revan.maelstrom_prison.enemy.difficulty_2.boss.kilran.grand_moff_kilran",
        "npc.alliance.legacy_reborn.mob.hidden_chain_brawler",
        "npc.location.corellia.mob.humanoid.imperial.imperial_sympathizer",
    ] {
        let (mut app, root) = stage(record);
        kill(&mut app, Some(Place::Head));
        for _ in 0..60 {
            app.update();
            assert!(app.world().get::<Severed>(root).is_none(), "{record}");
        }
        // It falls with its own death animation.
        let driven = app.world().get::<driven::Driven>(root).expect("driven");
        assert!(driven.driver.dead(), "{record} stands");
        let ragdolls = app.world().resource::<driven::DefeatRagdolls>();
        assert!(!ragdolls.is_active(FOE), "{record}");
    }
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_scene_makes_a_cut_body_whole_and_no_one_is_cut_in_one() {
    let (mut app, root) = stage(FOES[0]);
    kill(&mut app, Some(Place::Head));
    for _ in 0..60 {
        // At about the pace of the game, for the worker that parts it.
        std::thread::sleep(Duration::from_millis(4));
        app.update();
    }
    assert!(app.world().get::<Severed>(root).is_some());
    {
        let mut scene = app.world_mut().resource_mut::<CutsceneState>();
        scene.active = true;
        scene.primary_npc = Some(root);
    }
    app.update();
    assert!(app.world().get::<Severed>(root).is_none());

    let (mut app, root) = stage(FOES[0]);
    app.world_mut().resource_mut::<CutsceneState>().active = true;
    kill(&mut app, Some(Place::Head));
    for _ in 0..60 {
        app.update();
        assert!(app.world().get::<Severed>(root).is_none());
    }
}

/// A scene that starts while a killing blow is still on its way stops the cut.
#[test]
#[ignore = "needs the SWTOR install"]
fn a_scene_stops_a_cut_that_was_already_picked() {
    let (mut app, root) = stage(FOES[0]);
    kill(&mut app, Some(Place::Head));
    app.update();
    let falls = |app: &App| {
        let dolls = app.world().resource::<driven::DefeatRagdolls>();
        dolls.falls.contains_key(&FOE)
    };
    assert!(falls(&app), "the cut was picked");
    app.world_mut().resource_mut::<CutsceneState>().active = true;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(4));
        app.update();
        assert!(app.world().get::<Severed>(root).is_none());
    }
    assert!(!falls(&app), "it falls with its death animation");
}

/// The marks on a body's skin are parted with it, and keep the mesh that the
/// killing blow's own mark still grows in.
#[test]
#[ignore = "needs the SWTOR install"]
fn a_mark_on_the_skin_is_cut_and_keeps_its_mesh() {
    let (mut app, root) = stage(FOES[0]);
    let world = app.world_mut();
    // A copy of each piece stands in for a mark, some of them across the waist.
    let pieces = world.get::<SkinnedBody>(root).unwrap().pieces.clone();
    let of = |world: &World, piece: Entity| world.get::<Mesh3d>(piece).unwrap().0.clone();
    let count = |world: &World, mesh: &Handle<Mesh>| {
        let mesh = world.resource::<Assets<Mesh>>().get(mesh).expect("kept");
        mesh.count_vertices()
    };
    let mut marks = Vec::new();
    for piece in pieces {
        let skin = world.get::<SkinnedMesh>(piece).unwrap().clone();
        let whole = of(world, piece);
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let copy = meshes.get(&whole).unwrap().clone();
        let copy = meshes.add(copy);
        let layers = [(); 2].map(|()| {
            let layer = (dismember::SkinMark, Mesh3d(copy.clone()), skin.clone());
            world.spawn((layer, ChildOf(root))).id()
        });
        marks.push((piece, count(world, &whole), copy, layers));
    }
    kill(&mut app, Some(Place::Waist));
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(4));
        app.update();
    }
    let world = app.world();
    assert!(world.get::<Severed>(root).is_some());
    let mut grown = 0;
    for (piece, before, copy, layers) in marks {
        for layer in layers {
            assert_eq!(of(world, layer), copy);
        }
        // Both layers share the mesh, and it is parted once, as the piece is.
        let parted = count(world, &of(world, piece));
        assert_eq!(count(world, &copy), parted);
        grown += usize::from(parted > before);
    }
    assert!(grown > 0, "a mark goes across the waist");
}

/// How far apart the drawn joints of two frames are at most, the cut part's
/// and its own left out.
fn jump(
    world: &World,
    root: Entity,
    last: &mut Vec<(usize, Vec3)>,
    limb: &[&str],
) -> (f32, String) {
    let body = world.get::<SkinnedBody>(root).expect("a body");
    let bones = &body.set.skeleton.skeleton;
    let on_limb = |mut at: usize| loop {
        if limb.contains(&bones[at].name.as_str()) {
            return true;
        }
        match bones[at].parent {
            Some(up) => at = up as usize,
            None => return false,
        }
    };
    let now: Vec<(usize, Vec3)> = body
        .active_joints
        .iter()
        .filter(|(i, _)| *i < bones.len() && !on_limb(*i))
        .filter(|(i, _)| {
            !matches!(
                bones[*i].name.as_str(),
                "GrannyRootBone" | "Bip01" | "Camera"
            )
        })
        .map(|(i, j)| {
            (
                *i,
                world
                    .get::<GlobalTransform>(*j)
                    .expect("placed")
                    .translation(),
            )
        })
        .collect();
    let most = now
        .iter()
        .zip(last.iter())
        .map(|((i, a), (_, b))| (a.distance(*b), bones[*i].name.clone()))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or_default();
    *last = now;
    most
}

/// With Animated Deaths on, a body moves as in its death animation until it
/// drops, and then falls to the floor without a jump.
fn acts_out(record: &str) {
    {
        // The death animation by itself.
        let (mut app, root) = stage(record);
        kill(&mut app, None);
        app.world_mut().resource_mut::<Kills>().waiting.clear();
        let hips = |app: &App| {
            let body = app.world().get::<SkinnedBody>(root).unwrap();
            let bones = &body.set.skeleton.skeleton;
            let at = bones.iter().position(|b| b.name == "Pelvis").unwrap();
            let joint = body.joint(at).unwrap();
            app.world()
                .get::<GlobalTransform>(joint)
                .unwrap()
                .translation()
        };
        let mut plain = Vec::new();
        let mut last = Vec::new();
        let mut moved = Vec::new();
        for _ in 0..150 {
            app.update();
            plain.push(hips(&app));
            let far = jump(app.world(), root, &mut last, &[]);
            moved.push(far.0);
        }
        let tenths: Vec<f32> = plain.iter().step_by(6).map(|p| p.y).collect();
        eprintln!("{record}\n  hips of its death animation: {tenths:.2?}");
        for (place, node) in [(Place::Head, "Head"), (Place::RightForearm, "RightElbow")] {
            for acted in [true, false] {
                let (mut app, own) = stage(record);
                assert_eq!(own, root);
                app.world_mut()
                    .resource_mut::<Game>()
                    .menu
                    .gameplay
                    .graphics
                    .animated_deaths = acted;
                kill(&mut app, Some(place));
                let (mut cut_at, mut limp_at) = (None, None);
                let (mut last, mut most, mut off) =
                    (Vec::new(), (0.0f32, String::new(), 0), 0.0f32);
                for frame in 0..200 {
                    std::thread::sleep(Duration::from_millis(4));
                    app.update();
                    let dolls = app.world().resource::<driven::DefeatRagdolls>();
                    let (active, acting) = (dolls.is_active(FOE), dolls.is_acting(FOE));
                    if active && !acting && limp_at.is_none() {
                        limp_at = Some(frame);
                    }
                    if cut_at.is_none() && app.world().get::<Severed>(root).is_some() {
                        cut_at = Some(frame);
                    }
                    if limp_at.is_none() && frame < plain.len() {
                        off = off.max(hips(&app).distance(plain[frame]));
                    }
                    let far = jump(app.world(), root, &mut last, &[node]);
                    if cut_at.is_some_and(|at| frame > at + 1) && far.0 > most.0 {
                        most = (far.0, far.1, frame);
                    }
                }
                let (low, high) = heights(app.world(), root);
                // As fast as the animation moves it by itself, once it is
                // under way.
                let plain_jump = moved.iter().skip(20).copied().fold(0.0, f32::max);
                eprintln!(
                    "  {place:?}, acted {acted}: cut in frame {cut_at:?}, limp in {limp_at:?}, {:.0} mm off the animation, most a joint moved {:.0} mm, {} in frame {} (animation {:.0}, in that frame {:.0}), joints from {low:.2} to {high:.2} m",
                    off * 1000.0,
                    most.0 * 1000.0,
                    most.1,
                    most.2,
                    plain_jump * 1000.0,
                    moved.get(most.2).unwrap_or(&0.0) * 1000.0
                );
                let (cut_at, limp_at) = (cut_at.expect("cut"), limp_at.expect("limp"));
                if acted {
                    assert!(limp_at >= cut_at + 8, "it went limp at once");
                    assert!(limp_at <= cut_at + 60, "it never went limp");
                    assert!(off < 0.001, "it left its animation");
                    assert!(most.0 < plain_jump.max(0.12) * 1.5, "it jumped");
                    assert!(most.2 != limp_at || most.0 < plain_jump, "it popped");
                }
                assert!(low > -0.15 && high < 1.2, "it does not lie on the floor");
            }
        }
    }
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_cut_body_acts_out_its_death_0() {
    acts_out(FOES[0]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_cut_body_acts_out_its_death_1() {
    acts_out(FOES[1]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_cut_body_acts_out_its_death_2() {
    acts_out(FOES[2]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_cut_body_acts_out_its_death_3() {
    acts_out(FOES[3]);
}

#[test]
#[ignore = "needs the SWTOR install"]
fn a_cut_body_acts_out_its_death_4() {
    acts_out(FOES[4]);
}

/// Every death animation of the humanoid bodies: how long it moves a cut
/// body before that goes limp.
#[test]
#[ignore = "needs the SWTOR install"]
fn every_death_animation_hands_over_in_time() {
    let d = data();
    let mut bank = ClipBank::default();
    for name in ["bmnnew", "bfnnew", "bmsnew", "bmanew"] {
        let clips = viewer_bodies::cached_clip_names(&d.install);
        let Ok(set) = viewer_bodies::body_type_set(&d.install, clips, name) else {
            eprintln!("{name}: no such body");
            continue;
        };
        let bones = &set.skeleton.skeleton;
        let pelvis = bones.iter().position(|b| b.name == "Pelvis").expect("hips");
        let mut deaths: Vec<String> = bank
            .folder_clips(&d.install, &set.folder)
            .iter()
            // The fights' own, without the poses of the already dead.
            .filter(|c| c.starts_with("dg_death_") && !c.contains("pose") && !c.contains("twitch"))
            .cloned()
            .collect();
        deaths.sort();
        let mut at = Vec::new();
        for clip in &deaths {
            let Some(loaded) = bank.clip(&d.install, &set.folder, &set.skeleton, clip) else {
                continue;
            };
            let hips = |seconds: f32| {
                let local = viewer::model::sample_local(
                    &set.skeleton,
                    &loaded.clip,
                    &loaded.bones,
                    seconds,
                );
                let world = viewer::model::world_from_local(&set.skeleton, &local);
                viewer::model::joint_transforms(&world)[pelvis]
                    .translation
                    .y
            };
            let (first, mut last, mut time) = (hips(0.0), hips(0.0), 0.0f32);
            loop {
                time += DT;
                let now = hips(time.min(loaded.clip.length));
                if driven::goes_limp(f64::from(time), (last - now) / DT, first - now) {
                    break;
                }
                last = now;
            }
            at.push((time, first, last, clip.clone(), loaded.clip.length));
        }
        eprintln!("{name}: {} death clips", at.len());
        assert!(at.len() >= 10, "{name} has hardly any death clip");
        for (time, first, last, clip, long) in &at {
            assert!(*last > first * 0.6, "{clip} lets go of a body on the floor");
            eprintln!("  {time:.2} s, hips {first:.2} -> {last:.2} m, {clip} ({long:.2} s)");
        }
    }
}
