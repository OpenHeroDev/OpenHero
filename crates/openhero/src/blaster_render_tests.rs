//! Draws SWTOR's blaster effects on the graphics card and checks that they
//! light the picture. It opens no window.
//!
//! `BLASTER_OUT=<folder>` saves the brightest picture of each effect.

use std::sync::{Arc, Mutex};

use bevy::camera::RenderTarget;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::time::TimeUpdateStrategy;
use viewer::MainCamera;

pub(crate) const WIDE: u32 = 640;
pub(crate) const TALL: u32 = 360;

/// SWTOR's standard muzzle flash, bolt and impact.
const EFFECTS: [&str; 3] = [
    "abilities/blasterfire/dynamic_standard_blaster_muzzle_flash",
    "abilities/blasterfire/dynamic_standard_blaster_bolt",
    "233",
];

pub(crate) fn game_app() -> (App, Handle<Image>) {
    let mut app = App::new();
    #[cfg(target_os = "linux")]
    crate::insert_dlss_project_id(&mut app);
    app.add_plugins(
        DefaultPlugins
            .set(crate::render_plugin())
            .set(bevy::window::WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::log::LogPlugin>(),
    );
    // Systems that need more of the game than this scene has are left out.
    app.set_error_handler(|_, _| {});
    app.add_plugins((
        viewer::setup::SetupPlugin,
        viewer::tune::TuningPlugin,
        viewer::uber::UberPlugin,
        crate::StagesPlugin,
        viewer_lighting::LightingPlugin,
        viewer_fx::FxPlugin,
    ));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_secs_f64(1.0 / 120.0),
    ));
    // These tests look at SWTOR's own flat bolts.
    let mut game = openhero_state::new_game(true);
    game.menu.gameplay.round_bolts = false;
    app.insert_resource(game);
    let mut image = Image::new_target_texture(WIDE, TALL, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let picture = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut().spawn((
        Camera3d::default(),
        RenderTarget::Image(picture.clone().into()),
        bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]),
        Tonemapping::None,
        Msaa::Off,
        DepthPrepass,
        Transform::from_xyz(1.5, 1.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
        MainCamera,
    ));
    (app, picture)
}

/// Plays `fx` at the middle of the picture and returns how many pixels the
/// brightest of its frames lights, and that frame.
fn lit_pixels(
    app: &mut App,
    picture: &Handle<Image>,
    fx: &swtor_combat_data::fx::ResolvedFx,
) -> (usize, Vec<u8>) {
    let fx = fx.clone();
    let mut commands = app.world_mut().commands();
    viewer_fx::fx::spawn_world_fx(&mut commands, fx, Vec3::ZERO);
    app.world_mut().flush();
    let best: Arc<Mutex<(usize, Vec<u8>)>> = default();
    for _ in 0..45 {
        let to = best.clone();
        app.world_mut()
            .spawn(Screenshot::image(picture.clone()))
            .observe(move |taken: On<ScreenshotCaptured>| {
                let data = taken.image.data.clone().unwrap_or_default();
                let dark = data
                    .get(..3)
                    .map_or(0, |p| p.iter().map(|&v| u32::from(v)).sum());
                let lit = data
                    .chunks_exact(4)
                    .filter(|p| p[..3].iter().map(|&v| u32::from(v)).sum::<u32>() > dark + 24)
                    .count();
                let mut best = to.lock().unwrap();
                if lit >= best.0 {
                    *best = (lit, data);
                }
            });
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    for _ in 0..10 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    let best = best.lock().unwrap().clone();
    best
}

/// Each effect plays in a scene of its own. The first plays wait for the
/// shaders and the pictures. The meshes the game readies in advance lie in the
/// GPU's vertex buffer before the ones that draw, which is what once hid every
/// small batch of particles.
#[test]
#[ignore = "needs the SWTOR install and a graphics driver"]
fn blaster_effects_light_the_picture() {
    let install = Arc::new(tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap());
    let mut dark = Vec::new();
    for name in EFFECTS {
        let (mut app, picture) = game_app();
        app.insert_resource(viewer::SharedInstall(install.clone()));
        app.finish();
        app.cleanup();
        let mut fx = swtor_combat_data::fx::resolve(&install, name, true).expect(name);
        // Only the particles count here, not the light they come with.
        fx.lights.clear();
        let mut best = (0, Vec::new());
        for _ in 0..4 {
            best = lit_pixels(&mut app, &picture, &fx);
            if best.0 >= 200 {
                break;
            }
        }
        let (lit, data) = best;
        println!("{name}: {lit} pixels");
        if let Ok(folder) = std::env::var("BLASTER_OUT") {
            let mut bytes = format!("P6 {WIDE} {TALL} 255\n").into_bytes();
            bytes.extend(data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            let file = name.rsplit('/').next().unwrap();
            std::fs::write(format!("{folder}/{file}.ppm"), bytes).unwrap();
        }
        if lit < 200 {
            dark.push(name);
        }
    }
    assert!(dark.is_empty(), "nothing is drawn for {dark:?}");
}

/// How many pixels of `picture` are clearly redder than they are blue or green.
fn red_pixels(picture: &[u8]) -> usize {
    let red = |p: &&[u8]| i32::from(p[0]) - i32::from(p[1].max(p[2])) > 60;
    picture.chunks_exact(4).filter(red).count()
}

/// A gun's colour wins over the grey colours in the bolt's own files, and an
/// impact without its sparks still flashes.
#[test]
#[ignore = "needs the SWTOR install and a graphics driver"]
fn a_red_gun_shoots_red_bolts() {
    let install = Arc::new(tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap());
    let red = viewer_bodies::fx::hue_table(&install).get("RED").unwrap();
    let mut draw = |fx: &swtor_combat_data::fx::ResolvedFx, file: &str| {
        let (mut app, picture) = game_app();
        app.insert_resource(viewer::SharedInstall(install.clone()));
        app.finish();
        app.cleanup();
        let mut best = (0, Vec::new());
        for _ in 0..4 {
            best = lit_pixels(&mut app, &picture, fx);
            if best.0 >= 200 {
                break;
            }
        }
        if let Ok(folder) = std::env::var("BLASTER_OUT") {
            let mut bytes = format!("P6 {WIDE} {TALL} 255\n").into_bytes();
            bytes.extend(best.1.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            std::fs::write(format!("{folder}/{file}.ppm"), bytes).unwrap();
        }
        best
    };
    let read = |name: &str| {
        let mut fx = swtor_combat_data::fx::resolve(&install, name, true).expect(name);
        fx.lights.clear();
        fx
    };
    let mut bolt = read(EFFECTS[1]);
    let plain = red_pixels(&draw(&bolt, "bolt_plain").1);
    bolt.apply_hue(red);
    let (lit, picture) = draw(&bolt, "bolt_red");
    let coloured = red_pixels(&picture);
    println!("bolt: {plain} red pixels without a colour, {coloured} of {lit} with red");
    let mut impact = read(EFFECTS[2]);
    assert!(impact.has_sparks());
    impact.remove_sparks();
    let (flash, _) = draw(&impact, "impact_without_sparks");
    println!("impact without sparks: {flash} pixels");
    assert!(coloured > plain + 200 && flash >= 200);
}

/// How many pixels of `picture` are brighter than its first.
fn lit(picture: &[u8]) -> usize {
    let sum = |p: &[u8]| p[..3].iter().map(|&v| u32::from(v)).sum::<u32>();
    let dark = picture.get(..4).map_or(0, sum);
    let bright = |p: &&[u8]| sum(p) > dark + 24;
    picture.chunks_exact(4).filter(bright).count()
}

/// Flies the effects `fx` together through the middle of the picture, and returns
/// the picture of the frame `at`, when they are there.
fn in_flight(
    install: &Arc<tor_vfs::Install>,
    fx: &[&swtor_combat_data::fx::ResolvedFx],
    at: usize,
) -> Vec<u8> {
    // A bolt without a carrier lies along the x axis, so it flies that way.
    const A_FRAME: Vec3 = Vec3::new(0.4, 0.0, 0.0);
    let (mut app, picture) = game_app();
    app.insert_resource(viewer::SharedInstall(install.clone()));
    app.finish();
    app.cleanup();
    let taken: Arc<Mutex<Vec<u8>>> = default();
    // The first flights wait for the shaders and the pictures.
    for _ in 0..4 {
        for fx in fx {
            let mut commands = app.world_mut().commands();
            viewer_fx::fx::spawn_world_fx(&mut commands, (*fx).clone(), A_FRAME * -(at as f32));
        }
        app.world_mut().flush();
        for frame in 0..40 {
            if frame == at {
                let to = taken.clone();
                app.world_mut()
                    .spawn(Screenshot::image(picture.clone()))
                    .observe(move |shot: On<ScreenshotCaptured>| {
                        *to.lock().unwrap() = shot.image.data.clone().unwrap_or_default();
                    });
            }
            app.update();
            let world = app.world_mut();
            // The meshes already lie in the world, so only their nodes move.
            let mut nodes = world.query_filtered::<&mut Transform, (
                With<viewer_fx::fx::FxNode>,
                Without<ChildOf>,
                Without<Mesh3d>,
            )>();
            for mut node in nodes.iter_mut(world) {
                node.translation += A_FRAME;
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        let mut old = app
            .world_mut()
            .query_filtered::<Entity, With<viewer_fx::fx::FxInstance>>();
        let old: Vec<Entity> = old.iter(app.world()).collect();
        for ent in old {
            app.world_mut()
                .entity_mut(ent)
                .insert(viewer_fx::fx::FxStopNow);
        }
        for _ in 0..60 {
            app.update();
        }
    }
    let picture = taken.lock().unwrap().clone();
    picture
}

/// The trooper's shots fly with a trail. The bolt has to show against it.
#[test]
#[ignore = "needs the SWTOR install and a graphics driver"]
fn a_bolt_stands_out_from_its_trail() {
    let install = Arc::new(tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap());
    let orange = viewer_bodies::fx::hue_table(&install)
        .get("ORANGE")
        .unwrap();
    let mut seen = Vec::new();
    for hue in [None, Some(orange)] {
        let read = |name: &str| {
            let mut fx = swtor_combat_data::fx::resolve(&install, name, true).expect(name);
            fx.lights.clear();
            // Nothing carries the effect here, so its parts go free.
            for e in &mut fx.emitters {
                if e.place.attach == swtor_combat_data::fx::NodeRef::Target {
                    e.place.attach = swtor_combat_data::fx::NodeRef::None;
                }
            }
            if let Some(hue) = hue {
                fx.apply_hue(hue);
            }
            fx
        };
        let bolt = read("abilities/blasterfire/dynamic_standard_blaster_bolt");
        let trail = read("abilities/blasterfire/dynamic_standard_blaster_bolt_trail");
        let word = if hue.is_some() { "orange" } else { "plain" };
        let mut pictures = Vec::new();
        for (what, fx) in [
            ("bolt", vec![&bolt]),
            ("trail", vec![&trail]),
            ("both", vec![&trail, &bolt]),
        ] {
            let picture = in_flight(&install, &fx, 8);
            if let Ok(folder) = std::env::var("BLASTER_OUT") {
                let mut bytes = format!("P6 {WIDE} {TALL} 255\n").into_bytes();
                bytes.extend(picture.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
                std::fs::write(format!("{folder}/flight_{word}_{what}.ppm"), bytes).unwrap();
            }
            pictures.push(picture);
        }
        let differs = |a: &[u8], b: &[u8]| {
            a.chunks_exact(4)
                .zip(b.chunks_exact(4))
                .filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 40))
                .count()
        };
        let shows = differs(&pictures[2], &pictures[1]);
        let trail = lit(&pictures[1]);
        assert!(trail > 100, "{word}: only {trail} pixels of trail");
        println!("{word}: the bolt changes {shows} pixels of its trail");
        seen.push(shows);
    }
    assert!(seen[1] > 200 && seen[1] > 2 * seen[0], "{seen:?}");
}
