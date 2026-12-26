//! Draws built lightsaber hilts to a picture, with the game's character
//! shader and the character sheet's lighting. Needs no install and no window.
//!
//! ```bash
//! cargo run -p viewer_bodies --example saber_preview -- <saber-parts folder> <out.png> <hilt>...
//! ```
//!
//! A `<hilt>` is a number, which picks a random hilt (`d` and a number a
//! double-bladed one), or a saved `saber.txt`.

use bevy::app::ScheduleRunnerPlugin;
use bevy::camera::RenderTarget;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::window::ExitCondition;
use saber_parts::catalog::Catalog;
use saber_parts::design::{Design, Hilt};
use viewer::materials::CharacterShader;
use viewer::uber_hueable::UberHueableMesh;

/// The metres each hilt has across, and the picture's height.
const ACROSS: f32 = 0.1;
const TALL: f32 = 0.72;
/// How far the hilts lean back, so that the light's highlight runs along them.
const LEAN: f32 = 21.0;
const PIXELS_PER_METRE: f32 = 2000.0;
/// Marks the light as a preview's (`portrait.rs`, `swtor_preview_view`).
const PREVIEW_LIGHT_MARK: f32 = 7777.0;

#[derive(Resource)]
struct Job {
    catalog: Catalog,
    hilts: Vec<Hilt>,
    out: String,
}

fn hilt(catalog: &Catalog, arg: &str) -> Option<Hilt> {
    let (double, number) = match arg.strip_prefix('d') {
        Some(rest) => (true, rest),
        None => (false, arg),
    };
    if let Ok(seed) = number.parse() {
        return catalog.random(seed, double);
    }
    let text = std::fs::read_to_string(arg).ok()?;
    Design::parse(&text).ok()?.main_hand
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, out, wanted @ ..] = args.as_slice() else {
        panic!("usage: saber_preview <saber-parts folder> <out.png> <hilt>...");
    };
    let catalog = Catalog::read([folder]);
    for problem in &catalog.problems {
        eprintln!("{problem}");
    }
    let hilts = wanted
        .iter()
        .map(|arg| hilt(&catalog, arg).unwrap_or_else(|| panic!("no hilt from {arg}")))
        .collect();
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>(),
        )
        .add_plugins(ScheduleRunnerPlugin::run_loop(
            std::time::Duration::from_millis(10),
        ))
        .add_plugins((
            viewer::uber::UberPlugin,
            viewer::uber_hueable::UberHueablePlugin,
        ))
        .insert_resource(Job {
            catalog,
            hilts,
            out: out.clone(),
        })
        .add_systems(Startup, spawn)
        .add_systems(Update, shoot)
        .run();
}

#[derive(Resource)]
struct Picture(Handle<Image>);

fn spawn(
    mut commands: Commands,
    job: Res<Job>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let wide = ACROSS * job.hilts.len() as f32;
    let mut picture = Image::new_target_texture(
        (wide * PIXELS_PER_METRE) as u32,
        (TALL * PIXELS_PER_METRE) as u32,
        TextureFormat::Rgba8UnormSrgb,
        None,
    );
    picture.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let picture = images.add(picture);
    commands.insert_resource(Picture(picture.clone()));
    let mut lens = OrthographicProjection::default_3d();
    lens.scaling_mode = bevy::camera::ScalingMode::Fixed {
        width: wide,
        height: TALL,
    };
    commands.spawn((
        Camera3d::default(),
        Camera {
            clear_color: ClearColorConfig::Custom(Color::srgb(0.2, 0.22, 0.26)),
            ..default()
        },
        RenderTarget::Image(picture.into()),
        Projection::Orthographic(lens),
        Transform::from_xyz(0.0, 0.0, 2.0),
        Msaa::Sample4,
        Tonemapping::KhronosPbrNeutral,
        AmbientLight {
            color: Color::srgb(0.864, 0.864, 1.0),
            brightness: 35.0,
            ..default()
        },
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 3200.0,
            shadow_depth_bias: PREVIEW_LIGHT_MARK,
            ..default()
        },
        Transform::from_xyz(-0.383, 0.643, 0.663).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    for (i, hilt) in job.hilts.iter().enumerate() {
        let layout = job
            .catalog
            .layout(hilt)
            .unwrap_or_else(|e| panic!("hilt {}: {e}", i + 1));
        println!("{}: {:.0} mm", i + 1, layout.length * 1000.0);
        let across = ACROSS * (i as f32 + 0.5) - wide / 2.0;
        let at = Transform::from_xyz(across, 0.0, 0.0)
            .with_rotation(Quat::from_rotation_x(-LEAN.to_radians()))
            * Transform::from_xyz(0.0, -layout.length / 2.0, 0.0);
        let started = std::time::Instant::now();
        let pieces = viewer_bodies::custom_saber::hilt_pieces(
            hilt,
            &layout,
            at,
            &job.catalog,
            &mut meshes,
            &mut materials,
            &mut images,
        )
        .unwrap_or_else(|e| panic!("hilt {}: {e}", i + 1));
        println!("   made in {:.0} ms", started.elapsed().as_secs_f64() * 1e3);
        for piece in pieces {
            let (
                Some(mesh),
                Some(CharacterShader::UberHueable {
                    hue1,
                    hue2,
                    gloss_map,
                    palette_mask,
                    uses_fur,
                }),
            ) = (piece.mesh, piece.shader)
            else {
                continue;
            };
            commands.spawn((
                Mesh3d(mesh),
                MeshMaterial3d(piece.material),
                piece.transform,
                UberHueableMesh {
                    hue1,
                    hue2,
                    gloss_map,
                    palette_mask,
                    uses_fur,
                },
            ));
        }
    }
}

fn shoot(
    mut commands: Commands,
    job: Res<Job>,
    picture: Res<Picture>,
    shots: Query<(), With<Screenshot>>,
    mut frame: Local<u32>,
    mut exit: MessageWriter<AppExit>,
) {
    // The shaders take a few frames to be ready.
    *frame += 1;
    if *frame == 60 {
        commands
            .spawn(Screenshot::image(picture.0.clone()))
            .observe(save_to_disk(job.out.clone()));
    } else if *frame > 70 && shots.is_empty() {
        exit.write(AppExit::Success);
    }
}
