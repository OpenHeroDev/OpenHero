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
                .init_resource::<Assets<StandardMaterial>>()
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
