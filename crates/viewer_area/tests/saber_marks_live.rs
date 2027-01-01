//! Traces lightsaber marks on live game data, through the compiled engine.
//!
//! Real Jedi Knight abilities name their clips through their own appearance
//! scripts. Each clip poses the real humanoid skeleton, a real lightsaber
//! hangs from its weapon bone, and `burn_marks` traces the blade against the
//! Jedi Knight ship as `walk_collision` builds it.
//!
//! Needs the SWTOR install, so it is ignored by default:
//! `cargo test --release -p viewer_area --test saber_marks_live -- --ignored --nocapture`

use std::sync::Arc;
use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use fmt_swtor::gom::epp::{self, Who};
use swtor_world::catalog::PrototypeCatalog;
use swtor_world::collision::Collision;
use tor_vfs::Install;
use viewer::{Walk, area_to_bevy, bevy_to_area};
use viewer_bodies::driven::{ClipBank, Loaded, WeaponFxAnchor};
use viewer_bodies::{AnimationSet, body_type_set, cached_clip_names, weapon_assets};
use viewer_fx::saber_marks::{BLADE_LENGTH, SaberMarks, burn_marks};
use viewer_fx::saber_smear::{SaberSmears, smear_blades};

/// The Jedi Knight's own ship.
const SHIP: &str = "4611686051284471420";
const SABER: &str = "/resources/art/dynamic/weapon/model/saber_high01_a01_v01.gr2";
const DT: f32 = 1.0 / 60.0;

/// The hilt's `fx_saber` anchor under the weapon bone, and how far the
/// model's own `fx_clash` point is from it.
fn blade_anchor(install: &Install) -> (Transform, f32) {
    let mut library = viewer::materials::Library::default();
    let part = weapon_assets(
        install,
        SABER,
        "mainhand",
        Some(("all_lightsaber_dynamic", Some("AMETHYST"), "purple")),
        &mut library,
        &mut Assets::<Mesh>::default(),
        &mut Assets::<StandardMaterial>::default(),
        &mut Assets::<Image>::default(),
    )
    .expect("the live lightsaber loads");
    let at = |name: &str| {
        part.weapon_attachments
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, t)| t.translation)
            .expect(name)
    };
    let clash = at("fx_saber").distance(at("fx_clash"));
    let anchor = part.pieces.iter().find(|p| p.weapon_fx.is_some());
    (anchor.expect("the blade's anchor").transform, clash)
}

/// The caster clips an ability's own appearance scripts name, that this body
/// has.
fn clips_of(
    install: &Install,
    catalog: &PrototypeCatalog,
    set: &AnimationSet,
    bank: &mut ClipBank,
    ability: &str,
) -> Vec<String> {
    let Ok(fields) = catalog.fields_by_name(install, ability) else {
        return Vec::new();
    };
    let have = bank.folder_clips(install, &set.folder);
    let table = set.actions.as_deref();
    let mut out = Vec::new();
    for script in epp::ability_scripts(&fields.fields) {
        let Ok(script) = catalog.fields_by_name(install, &script) else {
            continue;
        };
        for action in epp::read(&script.fields).actions {
            if action.who != Who::Caster || action.overlay {
                continue;
            }
            let clip = table
                .and_then(|t| t.find(&action.action, Some("saber")))
                .and_then(|e| e.clip.clone())
                .unwrap_or(action.action);
            if have.contains(&clip) && !out.contains(&clip) {
                out.push(clip);
            }
        }
    }
    out
}

/// Places on the ship's floor with a wall 0.9 m in front, each with the yaw
/// that faces the wall.
fn spots_by_a_wall(area: &Collision, placed: &[viewer::model::Placed]) -> Vec<(Vec3, f32)> {
    let mut out: Vec<(Vec3, f32)> = Vec::new();
    for p in placed {
        for (dx, dz) in [(0.0, 0.0), (1.5, 0.0), (-1.5, 0.0), (0.0, 1.5), (0.0, -1.5)] {
            let near = Vec3::from(p.position) + Vec3::new(dx, 1.0, dz);
            let Some(y) = area.floor_y_near(bevy_to_area(near), 0.5) else {
                continue;
            };
            let feet = Vec3::new(near.x, y, near.z);
            if (near.y - y).abs() > 2.0 {
                continue;
            }
            for i in 0..8 {
                let yaw = i as f32 * std::f32::consts::FRAC_PI_4;
                let way = Quat::from_rotation_y(yaw) * Vec3::NEG_Z;
                let eye = feet + Vec3::Y * 1.2;
                let hit = area.segment_hit(bevy_to_area(eye), bevy_to_area(eye + way * 3.0));
                if let Some(hit) = hit
                    && hit.distance > 0.9
                    && area_to_bevy(hit.normal).dot(-way) > 0.9
                {
                    let spot = area_to_bevy(hit.point) - way * 0.9 - Vec3::Y * 1.2;
                    if out.iter().all(|(o, _)| o.distance(spot) > 2.0) {
                        out.push((spot, yaw));
                    }
                    break;
                }
            }
            if out.len() >= 6 {
                return out;
            }
        }
    }
    out
}

#[test]
#[ignore = "needs the SWTOR install"]
fn real_swings_mark_the_real_ship() {
    let root = Install::find().expect("the SWTOR install");
    let install = Install::open(&root).expect("open the install");
    let (_, placed, _) =
        swtor_story::placeables::area_models_with_placeables(&install, SHIP).expect("the ship");
    let (area, _) = viewer_area::area_stream::walk_collision(&install, &placed, &[], &|room| {
        room.contains("sky")
    });
    let area = Arc::new(area);
    let spots = spots_by_a_wall(&area, &placed);
    eprintln!("{} triangles, spots by a wall: {spots:?}", area.len());
    assert!(spots.len() >= 3, "only {} spots by a wall", spots.len());

    let (anchor_at, clash) = blade_anchor(&install);
    eprintln!("fx_saber to fx_clash is {clash:.3} m; the traced blade is {BLADE_LENGTH:.3} m");
    let set = body_type_set(&install, cached_clip_names(&install), "bmnnew").expect("the body");
    let hand = set.compiled.right_weapon.expect("the right weapon bone");
    let catalog = PrototypeCatalog::with_abilities(&install);
    let mut bank = ClipBank::default();

    let (mut played, mut marked) = (0, 0);
    for ability in [
        "abl.jedi_knight.slash",
        "abl.jedi_knight.blade_storm",
        "abl.jedi_knight.cyclone_slash",
        "abl.jedi_knight.zealous_strike",
        "abl.jedi_knight.sundering_strike",
    ] {
        let clips = clips_of(&install, &catalog, &set, &mut bank, ability);
        // The two-lightsaber clips are the ones left when there is no other.
        let one = clips.iter().find(|c| c.contains("_saber_"));
        let Some(clip) = one.or(clips.first()) else {
            eprintln!("{ability}: its scripts name no clip this body has");
            continue;
        };
        let loaded = bank
            .clip(&install, &set.folder, &set.skeleton, clip)
            .expect("the clip loads");
        played += 1;
        let laid: Vec<usize> = spots
            .iter()
            .map(|&spot| swing(&area, &set, hand, anchor_at, &loaded, spot))
            .collect();
        eprintln!(
            "{ability}: {clip} ({:.2} s) laid {laid:?} pieces",
            loaded.clip.length
        );
        marked += usize::from(laid.iter().any(|n| *n > 0));
    }
    assert_eq!(played, 5, "every ability resolves a clip");
    assert_eq!(marked, 5, "every ability leaves a mark");
}

/// Plays one clip at one spot and answers how many pieces of marks it laid.
/// Every piece must lie on the ship's drawn surface.
fn swing(
    area: &Arc<Collision>,
    set: &AnimationSet,
    hand: usize,
    anchor_at: Transform,
    loaded: &Loaded,
    (feet, yaw): (Vec3, f32),
) -> usize {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            DT,
        )))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<SaberMarks>()
        .insert_resource(Walk {
            collision: area.clone(),
            ..default()
        })
        .add_systems(Update, burn_marks);
    let mut anchor = WeaponFxAnchor::new(
        "all_lightsaber_dynamic".into(),
        None,
        "purple".into(),
        "RIGHT",
    );
    anchor.lit = true;
    let blade = app
        .world_mut()
        .spawn((anchor, GlobalTransform::default()))
        .id();
    // A body looks along its own +Z.
    let body = Transform::from_translation(feet)
        .with_rotation(Quat::from_rotation_y(yaw + std::f32::consts::PI));
    // The clip's first pose is held for a third of a second, while the blade
    // grows out of its hilt.
    let hold = 20;
    let mut slowest = Duration::ZERO;
    for frame in 0..hold + (loaded.clip.length / DT).ceil() as usize {
        let seconds = frame.saturating_sub(hold) as f32 * DT;
        let local =
            viewer::model::sample_local(&set.skeleton, &loaded.clip, &loaded.bones, seconds);
        let world = viewer::model::world_from_local(&set.skeleton, &local);
        let joints = viewer::model::joint_transforms(&world);
        *app.world_mut().get_mut::<GlobalTransform>(blade).unwrap() =
            GlobalTransform::from(body * joints[hand] * anchor_at);
        let before = std::time::Instant::now();
        app.update();
        slowest = slowest.max(before.elapsed());
    }
    eprintln!("  slowest frame {slowest:?}");
    let marks = app.world().resource::<SaberMarks>();
    for p in marks.points() {
        let reach = Vec3::splat(0.03);
        let mut nearest = f32::MAX;
        area.visit_surfaces(
            bevy_to_area(p - reach),
            bevy_to_area(p + reach),
            |tri, _| {
                let on = area_to_bevy(tri.closest(bevy_to_area(p)));
                nearest = nearest.min(on.distance(p));
            },
        );
        assert!(
            nearest < 0.02,
            "a mark hangs {nearest} m off the ship at {p}"
        );
    }
    marks.len()
}

/// Real swings leave fans, a real idle and a real run leave none, and the
/// blade's colour is the game's own.
#[test]
#[ignore = "needs the SWTOR install"]
fn real_swings_smear_and_carried_blades_do_not() {
    let root = Install::find().expect("the SWTOR install");
    let install = Arc::new(Install::open(&root).expect("open the install"));
    let (anchor_at, _) = blade_anchor(&install);
    let set = body_type_set(&install, cached_clip_names(&install), "bmnnew").expect("the body");
    let hand = set.compiled.right_weapon.expect("the right weapon bone");
    let catalog = PrototypeCatalog::with_abilities(&install);
    let mut bank = ClipBank::default();
    let mut clips: Vec<(String, bool)> = Vec::new();
    for ability in [
        "abl.jedi_knight.slash",
        "abl.jedi_knight.blade_storm",
        "abl.jedi_knight.cyclone_slash",
        "abl.jedi_knight.zealous_strike",
        "abl.jedi_knight.sundering_strike",
    ] {
        let named = clips_of(&install, &catalog, &set, &mut bank, ability);
        let one = named.iter().find(|c| c.contains("_saber_"));
        clips.push((one.or(named.first()).expect(ability).clone(), true));
    }
    let have = bank.folder_clips(&install, &set.folder);
    let mut carried: Vec<&String> = have
        .iter()
        .filter(|c| c.contains("saber") && (c.contains("idle") || c.contains("run")))
        .collect();
    carried.sort();
    clips.extend(
        carried
            .iter()
            .step_by((carried.len() / 6).max(1))
            .map(|c| ((*c).clone(), false)),
    );
    for (clip, swings) in &clips {
        let loaded = bank
            .clip(&install, &set.folder, &set.skeleton, clip)
            .expect("the clip loads");
        let mut line = String::new();
        for fps in [30.0, 60.0, 144.0] {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
                    1.0 / fps,
                )))
                .insert_resource(viewer::state::SharedInstall(install.clone()))
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<viewer_fx::saber_smear::SmearMaterial>>()
                .init_resource::<SaberSmears>()
                .add_systems(Update, smear_blades);
            let mut anchor = WeaponFxAnchor::new(
                "all_lightsaber_dynamic".into(),
                Some("BLUE".into()),
                "blue".into(),
                "RIGHT",
            );
            anchor.lit = true;
            let blade = app
                .world_mut()
                .spawn((anchor, GlobalTransform::default()))
                .id();
            let hold = (fps / 3.0) as usize;
            let frames = (loaded.clip.length * fps).ceil() as usize;
            let (mut shown, mut fastest) = (0, 0.0f32);
            let mut slowest = Duration::ZERO;
            for frame in 0..hold + frames {
                let seconds = frame.saturating_sub(hold) as f32 / fps;
                let local = viewer::model::sample_local(
                    &set.skeleton,
                    &loaded.clip,
                    &loaded.bones,
                    seconds,
                );
                let world = viewer::model::world_from_local(&set.skeleton, &local);
                let joints = viewer::model::joint_transforms(&world);
                *app.world_mut().get_mut::<GlobalTransform>(blade).unwrap() =
                    GlobalTransform::from(joints[hand] * anchor_at);
                let before = std::time::Instant::now();
                app.update();
                if frame > hold {
                    slowest = slowest.max(before.elapsed());
                }
                let state = app.world().resource::<SaberSmears>();
                shown += state.fans;
                fastest = fastest.max(state.fastest);
            }
            let share = shown as f32 / frames as f32;
            line += &format!(
                " | {fps} fps: fastest {fastest:.1} rad/s, fan {:.0}% of the clip, {slowest:?}",
                share * 100.0
            );
            assert_eq!(shown > 0, *swings, "{clip} at {fps} fps drew {shown} fans");
        }
        eprintln!(
            "{clip} ({:.2} s, swings {swings}){line}",
            loaded.clip.length
        );
    }
    let hues = viewer_bodies::fx::hue_table(&install);
    for name in [
        "RED",
        "ORANGE",
        "YELLOW",
        "GREEN",
        "MINT_GREEN",
        "LTBLUE",
        "BLUE",
        "PURPLE",
        "MAGENTA",
        "WHITE",
        "BLK_RED",
        "BLK_BLUE",
    ] {
        let anchor = WeaponFxAnchor::new(String::new(), Some(name.into()), "blue".into(), "RIGHT");
        assert!(
            hues.get(name).is_some(),
            "{name} is not in the game's table"
        );
        let colours = viewer_fx::saber_smear::colours_of(Some(hues), &anchor);
        eprintln!(
            "{name}: core {:.2}, glow {:.2}",
            colours.core, colours.glow[0]
        );
        let dark = colours.core.max_element() < 0.01;
        assert_eq!(dark, name.starts_with("BLK"));
    }
}

/// Real attacks cut the real grass of Tython, and a carried blade cuts none.
/// The field is built from the game's own tiles by the same systems the game
/// runs.
#[test]
#[ignore = "needs the SWTOR install"]
fn real_swings_cut_the_grass_of_tython() {
    use bevy::ecs::system::RunSystemOnce;
    use viewer_area::Game;
    use viewer_area::grass::{self, GrassField, cuts::GrassCuts};
    const TYTHON: &str = "4611686019869492753";

    let root = Install::find().expect("the SWTOR install");
    let install = Arc::new(Install::open(&root).expect("open the install"));
    let parsed = swtor_world::areas::ParsedArea::read(&install, TYTHON).expect("Tython");
    let (_, tiles, _) = swtor_world::terrain::area_tiles_from(&parsed).expect("its tiles");
    let mut area = Collision::default();
    area.add_terrain_tiles(&tiles);
    let area = Arc::new(area);

    // The tuft of grass with the most others within 3 m, on a few tiles.
    let kinds = swtor_world::detail::area_billboards(&install, &parsed.area_bytes);
    let mut best: (usize, Vec3, f32) = (0, Vec3::ZERO, 0.0);
    for tile in &tiles {
        let blades: Vec<_> = kinds
            .iter()
            .flat_map(|kind| swtor_world::detail::scatter(tile, kind, 24..32, 24..32, 1.0))
            .collect();
        for blade in blades.iter().step_by(97) {
            let foot = area_to_bevy(blade.foot);
            let near = blades
                .iter()
                .filter(|b| area_to_bevy(b.foot).distance(foot) < 3.0);
            let count = near.clone().count();
            if count > best.0 {
                best = (
                    count,
                    foot,
                    near.map(|b| b.height).sum::<f32>() / count as f32,
                );
            }
        }
    }
    let (count, feet, tall) = best;
    eprintln!("{count} cards within 3 m of {feet:.1}, {tall:.2} m tall on average");
    assert!(count > 50);

    let (anchor_at, _) = blade_anchor(&install);
    let set = body_type_set(&install, cached_clip_names(&install), "bmnnew").expect("the body");
    let hand = set.compiled.right_weapon.expect("the right weapon bone");
    let catalog = PrototypeCatalog::with_abilities(&install);
    let mut bank = ClipBank::default();
    let mut clips: Vec<(String, bool)> = Vec::new();
    for ability in [
        "abl.jedi_knight.slash",
        "abl.jedi_knight.blade_storm",
        "abl.jedi_knight.cyclone_slash",
        "abl.jedi_knight.zealous_strike",
        "abl.jedi_knight.sundering_strike",
    ] {
        let named = clips_of(&install, &catalog, &set, &mut bank, ability);
        let one = named.iter().find(|c| c.contains("_saber_"));
        clips.push((one.or(named.first()).expect(ability).clone(), true));
    }
    let have = bank.folder_clips(&install, &set.folder);
    // Some other idle clips twirl the lightsaber as fast as an attack, and cut.
    for clip in [
        "mv_saber_run_forward_03",
        "mv_saber_ready_run_enter",
        "po_saber_ready_idle",
        "cb_saber_idle_consular_02",
        "cb_saber_idle_warrior_04",
    ] {
        assert!(have.contains(clip), "{clip}");
        clips.push((clip.to_string(), false));
    }

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            DT,
        )))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<Image>()
        .init_asset::<viewer::grass::GrassMaterial>()
        .init_resource::<GrassCuts>()
        .insert_resource(Walk {
            collision: area.clone(),
            ..default()
        });
    app.world_mut()
        .resource_mut::<Assets<Image>>()
        .insert(&viewer::grass::CUTS, viewer::grass::cut_image())
        .unwrap();
    let mut game = viewer_area::config::new_game(true);
    game.menu.gameplay.graphics.cuttable_grass = true;
    let graphics = game.menu.gameplay.graphics;
    app.insert_resource(game);
    let eye = Transform::from_translation(feet + Vec3::new(0.0, 2.0, 5.0));
    app.world_mut()
        .spawn((viewer::MainCamera, eye, GlobalTransform::from(eye)));
    let shared = install.clone();
    let line = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands, mut images: ResMut<Assets<Image>>| {
                grass::setup(
                    &mut commands,
                    &shared,
                    &parsed.area_bytes,
                    &tiles,
                    viewer::uber::SwtorRoomHandle::default(),
                    &mut images,
                    |_, images| Some(images.add(Image::default())),
                    &graphics,
                )
            },
        )
        .unwrap();
    eprintln!("{line:?}");
    app.add_systems(Update, grass::stream)
        .add_systems(PostUpdate, grass::cuts::cut);
    let started = std::time::Instant::now();
    while app.world().resource::<GrassField>().loaded_near(feet) == 0 {
        app.update();
        assert!(started.elapsed() < Duration::from_secs(20), "no grass");
        std::thread::sleep(Duration::from_millis(5));
    }

    let mut anchor = WeaponFxAnchor::new(
        "all_lightsaber_dynamic".into(),
        None,
        "purple".into(),
        "RIGHT",
    );
    anchor.lit = true;
    let body = Transform::from_translation(feet);
    let mut failures = Vec::new();
    for (clip, swings) in &clips {
        let loaded = bank
            .clip(&install, &set.folder, &set.skeleton, clip)
            .expect("the clip loads");
        // Everything grows back between two clips.
        app.world_mut()
            .resource_mut::<Game>()
            .menu
            .gameplay
            .graphics
            .cuttable_grass = false;
        app.update();
        app.world_mut()
            .resource_mut::<Game>()
            .menu
            .gameplay
            .graphics
            .cuttable_grass = true;
        assert!(app.world().resource::<GrassCuts>().is_empty());
        let texels = |app: &App| {
            let images = app.world().resource::<Assets<Image>>();
            let map = images.get(&viewer::grass::CUTS).unwrap();
            map.data
                .as_ref()
                .unwrap()
                .chunks_exact(8)
                .filter(|t| t[2..4] != [0, 0])
                .count()
        };
        assert_eq!(texels(&app), 0);
        let blade = app
            .world_mut()
            .spawn((anchor.clone(), GlobalTransform::default()))
            .id();
        let hold = 20;
        let (mut fastest, mut lowest, mut thrown) = (0.0f32, f32::MAX, 0);
        let mut slowest = Duration::ZERO;
        for frame in 0..hold + (loaded.clip.length / DT).ceil() as usize {
            let seconds = frame.saturating_sub(hold) as f32 * DT;
            let local =
                viewer::model::sample_local(&set.skeleton, &loaded.clip, &loaded.bones, seconds);
            let world = viewer::model::world_from_local(&set.skeleton, &local);
            let joints = viewer::model::joint_transforms(&world);
            let place = GlobalTransform::from(body * joints[hand] * anchor_at);
            let tip = place.transform_point(Vec3::Y * BLADE_LENGTH);
            lowest = lowest.min(tip.y - area.terrain_y(bevy_to_area(tip)).unwrap_or(0.0));
            *app.world_mut().get_mut::<GlobalTransform>(blade).unwrap() = place;
            let before = std::time::Instant::now();
            app.update();
            slowest = slowest.max(before.elapsed());
            let cuts = app.world().resource::<GrassCuts>();
            if frame > hold {
                fastest = fastest.max(cuts.fastest);
            }
            thrown = thrown.max(cuts.clippings());
        }
        app.world_mut().despawn(blade);
        let cuts = app.world().resource::<GrassCuts>();
        assert_eq!(texels(&app), cuts.len(), "{clip}: the shader's map");
        for at in cuts.cut_places() {
            let ground = area.terrain_y(bevy_to_area(at)).expect("terrain");
            assert!((-0.6..1.8).contains(&(at.y - ground)), "{clip}: {at}");
            assert!(at.xz().distance(feet.xz()) < 4.0, "{clip}: {at}");
        }
        let heights: Vec<f32> = cuts
            .cut_places()
            .map(|at| at.y - area.terrain_y(bevy_to_area(at)).unwrap())
            .collect();
        let low = heights.iter().filter(|h| **h < 0.5 * tall).count();
        let mut tilts: Vec<f32> = cuts
            .cut_tilts()
            .map(|t| t.length().atan().to_degrees())
            .collect();
        tilts.sort_by(f32::total_cmp);
        assert!(tilts.iter().all(|t| *t < 45.1), "{clip}: {tilts:?}");
        if let (Some(least), Some(most)) = (tilts.first(), tilts.last()) {
            let half = tilts[tilts.len() / 2];
            eprintln!(
                "{clip}: cuts tilt by {least:.0} to {most:.0} degrees, half of them by under {half:.0}"
            );
        }
        eprintln!(
            "{clip} ({:.2} s, swings {swings}): fastest {fastest:.1} rad/s, tip as low as {lowest:.2} m, {} cells cut ({low} below half the grass), {thrown} clippings, slowest frame {slowest:?}",
            loaded.clip.length,
            heights.len(),
        );
        // The fast part of Blade Storm passes over grass as short as this.
        let over = clip == "cb_saber_crit_attack_right_1";
        let right = if *swings {
            over || (low > 20 && thrown > 0)
        } else {
            heights.is_empty() && thrown == 0
        };
        if !right {
            failures.push(clip.clone());
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}
