//! Traces lightsaber cuts on characters on live game data, through the
//! compiled engine.
//!
//! The sim uses a real Jedi Knight ability on a target. Its own appearance
//! scripts name the clip, the body driver plays it on a real dressed body
//! holding a real lightsaber, and `mark_bodies` cuts a real dressed target.
//!
//! Needs the SWTOR install, so it is ignored by default:
//! `cargo test --release -p viewer_area --test body_marks_live -- --ignored --nocapture`

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy::mesh::VertexAttributeValues;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use bevy::transform::{TransformPlugin, TransformSystems};
use fmt_swtor::gom::epp::{self, Who};
use play::{AbilityId, Aim, EntityId, Intent};
use swtor_combat_data::appearance_script::{ClipChoice, ScriptPlan, Start, weapon_slots};
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;
use viewer::state::{AreaMaterials, CutsceneState, SharedInstall};
use viewer::{Game, PLAYER, Walk, to_bevy};
use viewer_bodies::driven::{self, Asks, ClipBank, Driven};
use viewer_bodies::{AreaLook, Body, SkinnedBody};
use viewer_fx::body_marks::{BodyMarks, hit_swept, mark_bodies, note_strikes};
use viewer_fx::fx;

const SABER: &str = "/resources/art/dynamic/weapon/model/saber_high01_a01_v01.gr2";
const KNIGHT: &str = "npc.companion.jedi_knight.kira_carsen";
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

/// Hands the driver the clips the ability's own scripts name for a
/// lightsaber.
fn load_scripts(install: &Install, catalog: &PrototypeCatalog, folder: &str, ability: &str) {
    let table = swtor_combat_data::actions::table_for_body(install, folder).unwrap_or_default();
    let fields = catalog.fields_by_name(install, ability).expect(ability);
    let mut plans = Vec::new();
    for name in epp::ability_scripts(&fields.fields) {
        let Ok(record) = catalog.fields_by_name(install, &name) else {
            continue;
        };
        let script = epp::read(&record.fields);
        let clips = |action: &str| -> Vec<ClipChoice> {
            let entry = table.find(action, Some("saber"));
            let named = entry.and_then(|e| e.clip.clone());
            named
                .into_iter()
                .chain([action.to_string()])
                .map(|clip| ClipChoice {
                    clip,
                    full_body: entry.is_some_and(|e| e.full_body || e.locked),
                    locked: entry.is_some_and(|e| e.locked),
                    looped: entry.is_some_and(|e| e.ambient),
                    blend_in: entry.and_then(|e| e.blend_in),
                    blend_out: entry.and_then(|e| e.blend_out),
                })
                .collect()
        };
        let action_clips = script
            .actions
            .iter()
            .map(|a| {
                if a.who == Who::Caster && !a.overlay {
                    clips(&a.action)
                } else {
                    Vec::new()
                }
            })
            .collect();
        plans.push(ScriptPlan {
            name,
            start: Start::Use,
            effects: vec![None; script.effects.len()],
            script,
            voices: Vec::new(),
            weapons: Vec::new(),
            caster_weapons: weapon_slots("saber"),
            gate: None,
            action_clips,
        });
    }
    fx::set_ability_scripts(play::rotation::ability(ability), plans);
}

/// The game's own step from a sim event to the asks and cues of the bodies
/// (`combat_input`), for a use and a hit.
fn cue_events(
    game: Res<Game>,
    mut asks: ResMut<Asks>,
    mut cues: ResMut<fx::FxCues>,
    mut seen: Local<u64>,
) {
    if std::mem::replace(&mut *seen, game.world.now) == game.world.now {
        return;
    }
    driven::asks_from_events_at(&game.world.events, game.world.now, &mut asks);
    for event in &game.world.events {
        if let sim::Event::Used { by, ability, .. } = *event {
            cues.0.push(fx::FxCue {
                caster: by,
                target: game.world.unit(by).and_then(|u| u.target),
                ability,
                on_hit: false,
                ground_pos: None,
                result: None,
                part: fx::HitPart::Whole,
                blow: None,
            });
        }
    }
}

struct Stage {
    app: App,
    knight: Entity,
    foe: Entity,
}

/// The Knight at the origin and a foe `apart` centimetres north, facing each
/// other.
fn stage(
    install: &Arc<Install>,
    catalog: &PrototypeCatalog,
    record: &str,
    apart: i32,
    others: &[(EntityId, [i32; 3])],
) -> Stage {
    let mut game = viewer_area::config::new_game(false);
    game.world.rules = Default::default();
    game.world.units.clear();
    game.world
        .units
        .push(sim::Unit::new(PLAYER, 1_000_000_000, [0; 3], false));
    let foe = sim::Unit::new(FOE, 1_000_000_000, [0, apart, 0], true);
    game.world.units.push(foe);
    for (id, at) in others {
        game.world
            .units
            .push(sim::Unit::new(*id, 1_000_000_000, *at, true));
    }
    game.menu.gameplay.graphics.saber_marks = true;

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            DT,
        )))
        .insert_resource(SharedInstall(install.clone()))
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
        .init_resource::<fx::FxCues>()
        .init_resource::<fx::FxStops>()
        .init_resource::<fx::FxLookStops>()
        .init_resource::<fx::FxAppearances>()
        .init_resource::<fx::FxScripts>()
        .init_resource::<fx::FxCameraShake>()
        .init_resource::<fx::FxSoundQueue>()
        .init_resource::<BodyMarks>()
        .init_resource::<viewer_fx::saber_hits::SaberHits>()
        .add_systems(
            Update,
            (
                note_strikes,
                cue_events,
                viewer_bodies::attach_drivers,
                fx::spawn_fx,
                viewer_bodies::animate_skinned_bodies,
                viewer_bodies::saber_blades,
            )
                .chain(),
        )
        .add_systems(
            PostUpdate,
            (
                (viewer_bodies::bind_skins, fx::mirror_body_ids)
                    .before(TransformSystems::Propagate),
                (mark_bodies, hit_swept)
                    .chain()
                    .after(TransformSystems::Propagate),
            ),
        );

    let mut library = viewer::materials::Library::default();
    let mut roots = Vec::new();
    let mut cast = vec![
        (PLAYER, KNIGHT, [0; 3], std::f32::consts::PI, true),
        (FOE, record, [0, apart, 0], 0.0, false),
    ];
    cast.extend(others.iter().map(|(id, at)| (*id, record, *at, 0.0, false)));
    for (id, record, at, yaw, armed) in cast {
        let look = look(install, catalog, record, armed);
        let spawner = viewer::model::Spawner {
            name: record.into(),
            path: record.into(),
            fqn: record.into(),
            kind: viewer::model::SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: to_bevy(at).to_array(),
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        let world = app.world_mut();
        let out = world.resource_scope(|w, mut meshes: Mut<Assets<Mesh>>| {
            w.resource_scope(|w, mut materials: Mut<Assets<StandardMaterial>>| {
                w.resource_scope(|w, mut images: Mut<Assets<Image>>| {
                    viewer_bodies::dress_area_npc(
                        &mut w.commands(),
                        &mut game,
                        install,
                        catalog,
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
        world.entity_mut(root).insert((
            Body(id),
            Transform::from_translation(to_bevy(at)).with_rotation(Quat::from_rotation_y(yaw)),
        ));
        roots.push(root);
    }
    app.insert_resource(game);
    Stage {
        app,
        knight: roots[0],
        foe: roots[1],
    }
}

/// The corners of a skinned mesh in the world, bent as the graphics card
/// bends them, and with their texture coordinates.
fn posed(world: &World, piece: Entity) -> Vec<(Vec3, Vec2)> {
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
    let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(uvs)) => uvs.clone(),
        _ => vec![[0.0; 2]; at.len()],
    };
    (0..at.len())
        .map(|i| {
            let p = Vec3::from_array(at[i]);
            let bent = (0..4)
                .map(|k| joints[usize::from(held[i][k])].transform_point3(p) * weights[i][k])
                .sum();
            (bent, Vec2::from_array(uvs[i]))
        })
        .collect()
}

fn cuts(app: &mut App) -> Vec<Entity> {
    let mut named = app.world_mut().query::<(Entity, &Name)>();
    named
        .iter(app.world())
        .filter(|(_, n)| n.as_str() == "lightsaber cut")
        .map(|(e, _)| e)
        .collect()
}

/// The cuts on one body that are not among `old`.
fn cuts_on(app: &mut App, body: Entity, old: &[Entity]) -> Vec<Entity> {
    let all = cuts(app);
    let world = app.world();
    let on = |c: &Entity| world.get::<ChildOf>(*c).is_some_and(|p| p.parent() == body);
    all.into_iter()
        .filter(|c| !old.contains(c) && on(c))
        .collect()
}

/// How far the drawn part of a cut is off the body's skin at most.
fn off_skin(app: &App, foe: Entity, cut: Entity) -> f32 {
    let body = app.world().get::<SkinnedBody>(foe).expect("the foe's body");
    let skin: Vec<Vec3> = body
        .pieces
        .iter()
        .flat_map(|p| posed(app.world(), *p))
        .map(|(p, _)| p)
        .collect();
    posed(app.world(), cut)
        .iter()
        .map(|(p, _)| skin.iter().map(|s| s.distance(*p)).fold(f32::MAX, f32::min))
        .fold(0.0, f32::max)
}

#[test]
#[ignore = "needs the SWTOR install"]
fn real_hits_cut_real_bodies() {
    let root = Install::find().expect("the SWTOR install");
    let install = Arc::new(Install::open(&root).expect("open the install"));
    let catalog = PrototypeCatalog::with_abilities(&install);
    let abilities = [
        "abl.jedi_knight.slash",
        "abl.jedi_knight.blade_storm",
        "abl.jedi_knight.cyclone_slash",
        "abl.jedi_knight.zealous_strike",
        "abl.jedi_knight.sundering_strike",
    ];
    let mut failed = Vec::new();
    for (record, apart) in [
        (KNIGHT, 120),
        (
            "npc.location.flashpoint.republic.revan.enemy.prison_sith_warrior",
            380,
        ),
        ("npc.blueprints.creature.cat.manka_cat.standard", 250),
        ("npc.companion.jedi_knight.t7", 250),
    ] {
        let mut s = stage(&install, &catalog, record, apart, &[]);
        let folder = s
            .app
            .world()
            .get::<SkinnedBody>(s.knight)
            .unwrap()
            .set
            .folder
            .clone();
        s.app.world_mut().resource_mut::<Asks>().0.push((
            PLAYER,
            driven::Ask::Fight,
            driven::Wait::Seconds(0.0),
        ));
        for _ in 0..90 {
            s.app.update();
        }
        eprintln!("== {record}, {apart} cm away");
        for ability in abilities {
            load_scripts(&install, &catalog, &folder, ability);
            if !swing(&mut s, play::rotation::ability(ability), ability) {
                failed.push(format!("{ability} on {record}"));
            }
        }
    }
    assert!(failed.is_empty(), "no good cut: {failed:?}");
}

/// Uses the ability until it hits, and checks the cut it leaves.
fn swing(s: &mut Stage, id: AbilityId, name: &str) -> bool {
    {
        let mut game = s.app.world_mut().resource_mut::<Game>();
        let world = &mut game.world;
        let mut def = sim::AbilityDef::instant(id, 1_000, 450);
        def.on_gcd = false;
        world.abilities = vec![def];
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
        let hit = (0..50).any(|_| {
            world.step(&intents);
            world
                .events
                .iter()
                .any(|e| matches!(e, sim::Event::Hit { on: FOE, .. }))
        });
        assert!(hit, "{name} never hits: {:?}", world.events);
    }
    let old = cuts(&mut s.app);
    let (mut laid, mut slowest, mut strike) = (None, Duration::ZERO, None);
    let mut worst = 0.0f32;
    let mut clip = None;
    for frame in 0..180 {
        let before = Instant::now();
        s.app.update();
        slowest = slowest.max(before.elapsed());
        if frame == 5 {
            let driven = s.app.world().get::<Driven>(s.knight).expect("driven");
            strike = driven.strike;
            clip = driven.ability_clip.clone();
        }
        let new = cuts_on(&mut s.app, s.foe, &old);
        if let Some(cut) = new.first() {
            let at = *laid.get_or_insert(frame);
            if (frame - at) % 20 == 0 {
                worst = worst.max(off_skin(&s.app, s.foe, *cut));
            }
        }
    }
    let new = cuts_on(&mut s.app, s.foe, &old);
    let Some(laid) = laid.zip(new.first()).map(|(at, _)| at) else {
        eprintln!("{name}: {clip:?} strikes at {strike:?} and leaves no cut");
        return false;
    };
    let shape = posed(s.app.world(), new[0]);
    let shown = |uv: &Vec2| uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all();
    let mid = |v: &[(Vec3, Vec2)]| v.iter().map(|(p, _)| *p).sum::<Vec3>() / v.len() as f32;
    let foe = s
        .app
        .world()
        .get::<GlobalTransform>(s.foe)
        .unwrap()
        .translation();
    let middle = mid(&shape) - foe;
    let inside = shape.iter().filter(|(_, uv)| shown(uv)).count();
    eprintln!(
        "{name}: {} strikes at {strike:?} s, {} cut(s), first at {:.2} s, middle {middle:.2?} from the feet, {} corners ({inside} inside), {:.1} mm off the skin at most, slowest frame {slowest:.1?}",
        clip.as_deref().unwrap_or("no clip"),
        new.len(),
        laid as f32 * DT,
        shape.len(),
        worst * 1000.0,
    );
    let due = strike.unwrap_or(driven::HIT_DELAY);
    let late = laid as f32 * DT - due;
    (-0.1..0.45).contains(&late) && worst < 0.03 && middle.y > 0.0
}

/// One foe is attacked and three others stand around the Knight. The sim hits
/// only the first, and the blade cuts each of the others exactly when it
/// passes through them. With the rule for it, whoever is cut is also hurt.
#[test]
#[ignore = "needs the SWTOR install"]
fn a_swing_cuts_the_others_it_passes_through() {
    let root = Install::find().expect("the SWTOR install");
    let install = Arc::new(Install::open(&root).expect("open the install"));
    let catalog = PrototypeCatalog::with_abilities(&install);
    const OTHERS: [(EntityId, [i32; 3]); 4] = [
        (EntityId(80), [90, 60, 0]),
        (EntityId(81), [-90, 60, 0]),
        (EntityId(82), [60, 110, 0]),
        (EntityId(83), [600, 600, 0]),
    ];
    let mut s = stage(&install, &catalog, KNIGHT, 110, &OTHERS);
    let folder = s
        .app
        .world()
        .get::<SkinnedBody>(s.knight)
        .unwrap()
        .set
        .folder
        .clone();
    s.app.world_mut().resource_mut::<Asks>().0.push((
        PLAYER,
        driven::Ask::Fight,
        driven::Wait::Seconds(0.0),
    ));
    for _ in 0..90 {
        s.app.update();
    }
    assert!(
        cuts(&mut s.app).is_empty(),
        "a drawn blade alone cuts nobody"
    );
    let mut others = 0;
    s.app.world_mut().resource_mut::<Game>().world.rules.sweep = true;
    for ability in [
        "abl.jedi_knight.slash",
        "abl.jedi_knight.blade_storm",
        "abl.jedi_knight.cyclone_slash",
        "abl.jedi_knight.sundering_strike",
    ] {
        load_scripts(&install, &catalog, &folder, ability);
        let old = cuts(&mut s.app);
        assert!(
            swing(&mut s, play::rotation::ability(ability), ability),
            "{ability}"
        );
        let mut on = std::collections::BTreeMap::<u32, usize>::new();
        for cut in cuts(&mut s.app).into_iter().filter(|c| !old.contains(c)) {
            let body = s.app.world().get::<ChildOf>(cut).unwrap().parent();
            *on.entry(s.app.world().get::<Body>(body).unwrap().0.0)
                .or_default() += 1;
            let off = off_skin(&s.app, body, cut);
            assert!(off < 0.03, "{ability}: a cut hangs {off} m off");
        }
        eprintln!("  cuts by body: {on:?}");
        assert!(!on.contains_key(&PLAYER.0), "nobody cuts themselves");
        assert!(!on.contains_key(&83), "the far one is not touched");
        let cut: Vec<u32> = on.keys().copied().filter(|id| *id != FOE.0).collect();
        others += cut.len();
        // The sim was told of the same ones, and each of them is struck.
        let mut game = s.app.world_mut().resource_mut::<Game>();
        let told = std::mem::take(&mut game.queued);
        let mut struck = std::collections::BTreeSet::new();
        for intent in told {
            game.world.step(&[(PLAYER, intent)]);
            struck.extend(game.world.events.iter().filter_map(|e| match e {
                sim::Event::Hit { on, .. } => Some(on.0),
                // The swing reached them too, and they turned it away.
                sim::Event::Blocked { on, .. }
                | sim::Event::Defended { on, .. }
                | sim::Event::Avoided { on, .. } => {
                    eprintln!("  {} turned the swing away", on.0);
                    Some(on.0)
                }
                _ => None,
            }));
        }
        assert_eq!(struck.into_iter().collect::<Vec<_>>(), cut, "{ability}");
        for _ in 0..60 {
            s.app.update();
        }
    }
    assert!(others >= 4, "only {others} of the others were cut");
}
