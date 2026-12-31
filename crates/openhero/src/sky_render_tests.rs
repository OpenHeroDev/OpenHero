//! Draws the cloud layers of Tython's sky on the graphics card, in the places
//! the area gives them, and measures what each one adds to a plain blue sky. It
//! opens no window.

use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use viewer::MainCamera;

use crate::blaster_render_tests::game_app;

const TYTHON: &str = "4611686019869492753";
/// About the colour of Tython's sky dome halfway up, in sRGB.
const SKY: [f32; 3] = [0.40, 0.70, 1.0];

/// The mean change of each channel, and how uneven the change of the green one
/// is, both in steps of 255.
#[derive(Debug, Clone, Copy)]
struct Change {
    mean: [f32; 3],
    uneven: f32,
}

fn change(picture: &[u8]) -> Change {
    let count = (picture.len() / 4) as f32;
    let off = |p: &[u8], i: usize| f32::from(p[i]) - (SKY[i] * 255.0).round();
    let mean = [0, 1, 2].map(|i| picture.chunks_exact(4).map(|p| off(p, i)).sum::<f32>() / count);
    let spread = picture
        .chunks_exact(4)
        .map(|p| (off(p, 1) - mean[1]).powi(2))
        .sum::<f32>();
    Change {
        mean,
        uneven: (spread / count).sqrt(),
    }
}

/// What the sky effect `spec` of Tython adds, looking up by `pitch` degrees.
fn measure(
    install: &Arc<tor_vfs::Install>,
    area: &swtor_world::areas::ParsedArea,
    spec: &str,
    pitch: f32,
) -> Change {
    let anchor = swtor_world::lighting::sky_anchor_from(area, "skyscene").expect("an anchor");
    let placed = swtor_world::lighting::placed_effects_from(area, "skyscene");
    let (mut app, picture) = game_app();
    let [r, g, b] = SKY;
    app.insert_resource(ClearColor(Color::srgb(r, g, b)));
    app.insert_resource(viewer::SharedInstall(install.clone()));
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    let mut camera = world.query_filtered::<&mut Transform, With<MainCamera>>();
    for mut at in camera.iter_mut(world) {
        *at = Transform::from_rotation(Quat::from_rotation_x(pitch.to_radians()));
    }
    let mut found = 0;
    for fx in placed.iter().filter(|fx| fx.spec.contains(spec)) {
        found += 1;
        let resolved = swtor_combat_data::fx::resolve(install, &fx.spec, false).expect(spec);
        let mut commands = world.commands();
        let marker = commands
            .spawn((
                Transform::from_translation(Vec3::from(fx.position) - Vec3::from(anchor))
                    .with_rotation(viewer::model::placement_rotation(fx.rotation))
                    .with_scale(Vec3::from(fx.scale)),
                Visibility::Inherited,
                viewer::skydome::SkysceneFxRoot { scale: 1.0 },
            ))
            .id();
        let id = viewer_bodies::fx::actor_fx_id(&mut commands, marker, None);
        viewer_bodies::fx::spawn_room_fx(&mut commands, resolved, id);
        world.flush();
    }
    assert!(found > 0, "Tython has no {spec}");
    // The layers fade in for a second, and the shaders take a while.
    for _ in 0..240 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    let taken: Arc<Mutex<Vec<u8>>> = default();
    let to = taken.clone();
    app.world_mut().spawn(Screenshot::image(picture)).observe(
        move |shot: On<ScreenshotCaptured>| {
            *to.lock().unwrap() = shot.image.data.clone().unwrap_or_default();
        },
    );
    for _ in 0..20 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    let data = taken.lock().unwrap().clone();
    assert!(!data.is_empty(), "no picture");
    change(&data)
}

#[test]
#[ignore = "needs the SWTOR install and a graphics driver"]
fn tythons_clouds_stay_faint() {
    let install = Arc::new(tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap());
    let area = swtor_world::areas::ParsedArea::read(&install, TYTHON).unwrap();
    for spec in ["aurora_clouds", "noctilucent_clouds", "cloudbank"] {
        for pitch in [20.0, 50.0, 85.0] {
            let change = measure(&install, &area, spec, pitch);
            println!("{spec} at {pitch} degrees: {change:.1?}");
            // SWTOR's own sky is within about 25 steps of its plain dome here.
            assert!(change.mean.iter().all(|m| m.abs() < 30.0), "{spec}");
        }
    }
}
