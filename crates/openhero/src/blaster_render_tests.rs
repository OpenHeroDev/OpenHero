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

const WIDE: u32 = 640;
const TALL: u32 = 360;

/// SWTOR's standard muzzle flash, bolt and impact.
const EFFECTS: [&str; 3] = [
    "abilities/blasterfire/dynamic_standard_blaster_muzzle_flash",
    "abilities/blasterfire/dynamic_standard_blaster_bolt",
    "233",
];

fn game_app() -> (App, Handle<Image>) {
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
    app.insert_resource(openhero_state::new_game(true));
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
