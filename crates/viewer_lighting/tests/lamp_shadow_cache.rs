//! Draws lamps, a floor and a box the size of a person on the graphics card,
//! and checks that the lamps' shadow maps are kept while nothing moves and are
//! right again after something did. It opens no window.
//!
//! `cargo test -p viewer_lighting --test lamp_shadow_cache -- --ignored`

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::camera::RenderTarget;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::pbr::{SpotLightShadowMap, SpotShadowMapCounts};
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::renderer::RenderDevice;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use viewer::MainCamera;
use viewer::swtor_lights::{
    SWTOR_LIGHT_FLAG_CASTS_SHADOWS, SWTOR_LIGHT_FLAG_DO_CHARACTERS, SWTOR_LIGHT_FLAG_DO_GRANNY,
    SWTOR_LIGHT_TYPE_OMNI, SwtorLocalLightSource,
};
use viewer_lighting::{EVERY_LAMP, LampShadowLimit, LightingPlugin, RoomLamp};

const WIDE: u32 = 320;
const TALL: u32 = 180;

/// A lamp of this strength that looks down and casts shadows.
fn lamp(strength: f32) -> (SwtorLocalLightSource, RoomLamp) {
    let down = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let (dir, proj_right, proj_up) = SwtorLocalLightSource::projection_basis(down);
    let source = SwtorLocalLightSource {
        light_type: SWTOR_LIGHT_TYPE_OMNI,
        color: [1.0; 3],
        intensity: strength,
        range: 18.5,
        half_extents: Vec3::new(19.3, 47.6, 18.5),
        inv_rear_falloff: 1.0,
        dir,
        proj_right,
        proj_up,
        inner_angle: 0.5,
        outer_angle: 1.0,
        shadow_angle: 1.0,
        shadow_dead_zone: 0.01,
        shadow_depth_bias: 0.0,
        range_factor: 1.0,
        flags: SWTOR_LIGHT_FLAG_DO_GRANNY
            | SWTOR_LIGHT_FLAG_DO_CHARACTERS
            | SWTOR_LIGHT_FLAG_CASTS_SHADOWS,
        gobo_uv_rect: [0.0; 4],
        falloff_v: -1.0,
        ramp_v: -1.0,
        room: "hall".into(),
        restrict_to_room: false,
        fade: 0.0,
        target_fade: 0.0,
    };
    let lamp = RoomLamp {
        room: "hall".into(),
        strength,
        restrict_to_room: false,
        casts_shadows: true,
        fade: 0.0,
        target_fade: 0.0,
    };
    (source, lamp)
}

struct Scene {
    app: App,
    picture: Handle<Image>,
    man: Entity,
}

/// Out of every lamp's reach.
const AWAY: Vec3 = Vec3::new(0.0, 0.0, 500.0);

impl Scene {
    /// A floor and a man at `man`, under `lamps` lamps whose maps are
    /// `map_size` pixels wide.
    fn new(lamps: usize, map_size: usize, man: Vec3) -> Scene {
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(bevy::window::WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::log::LogPlugin>(),
        )
        .add_plugins((
            viewer::tune::TuningPlugin,
            viewer::uber::UberPlugin,
            LightingPlugin,
        ))
        .insert_resource(SpotLightShadowMap { size: map_size })
        .insert_resource(LampShadowLimit(Some(EVERY_LAMP)));
        let mut image = Image::new_target_texture(WIDE, TALL, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let world = app.world_mut();
        let picture = world.resource_mut::<Assets<Image>>().add(image);
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let floor = meshes.add(Cuboid::new(60.0, 0.2, 60.0));
        let body = meshes.add(Cuboid::new(0.6, 1.8, 0.6));
        let paint = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::from(Color::srgb(0.7, 0.7, 0.7)));
        world.spawn((
            Camera3d::default(),
            RenderTarget::Image(picture.clone().into()),
            bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]),
            Tonemapping::None,
            Msaa::Off,
            DepthPrepass,
            Transform::from_xyz(0.0, 6.0, 9.0).looking_at(Vec3::ZERO, Vec3::Y),
            MainCamera,
        ));
        world.spawn((
            Mesh3d(floor),
            MeshMaterial3d(paint.clone()),
            Transform::from_xyz(0.0, -0.1, 0.0),
        ));
        let man = world
            .spawn((
                Mesh3d(body),
                MeshMaterial3d(paint),
                Transform::from_translation(man),
            ))
            .id();
        app.finish();
        app.cleanup();
        let mut scene = Scene { app, picture, man };
        // Too much light would wash the shadows out.
        scene.add_lamps(0..lamps, 2.0 / lamps as f32);
        scene.run(90);
        scene
    }

    /// Lamps at the places with these numbers.
    fn add_lamps(&mut self, places: std::ops::Range<usize>, strength: f32) -> Vec<Entity> {
        let turn = Quat::from_rotation_arc(Vec3::NEG_Z, Vec3::NEG_Y);
        let world = self.app.world_mut();
        places
            .map(|index| {
                let at = Vec3::new(-3.0 + 1.3 * index as f32, 4.0, -0.5 * index as f32);
                world
                    .spawn((
                        Transform::from_translation(at).with_rotation(turn),
                        Visibility::Hidden,
                        lamp(strength),
                    ))
                    .id()
            })
            .collect()
    }

    /// How many bytes the texture of the lamps' shadow maps takes.
    fn shadow_texture_bytes(&self) -> u64 {
        let device = self.app.world().resource::<RenderDevice>().wgpu_device();
        let report = device.generate_allocator_report().expect("a report");
        let textures = report.allocations.iter();
        textures
            .filter(|made| made.name == "spot_light_shadow_map_texture")
            .map(|made| made.size)
            .sum()
    }

    fn run(&mut self, frames: usize) {
        for _ in 0..frames {
            self.app.update();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// How many lamp shadow maps the newest frame drew and kept.
    fn maps(&self) -> (usize, usize) {
        let counts = self.app.world().resource::<SpotShadowMapCounts>();
        (counts.drawn(), counts.kept())
    }

    fn move_man(&mut self, to: Vec3) {
        let mut place = self.app.world_mut().get_mut::<Transform>(self.man);
        place.as_mut().unwrap().translation = to;
    }

    fn move_camera(&mut self, by: Vec3) {
        let world = self.app.world_mut();
        world
            .query_filtered::<&mut Transform, With<MainCamera>>()
            .single_mut(world)
            .unwrap()
            .translation += by;
    }

    /// The brightness of each pixel, as the mean of several frames. The game's
    /// shaders move their shadow samples in each frame, so the edges of a
    /// shadow flicker in a single one.
    fn shoot(&mut self) -> Vec<f32> {
        const SHOTS: usize = 16;
        let mut sum = vec![0.0; (WIDE * TALL) as usize];
        for _ in 0..SHOTS {
            for (sum, value) in sum.iter_mut().zip(self.shoot_once()) {
                *sum += value / SHOTS as f32;
            }
        }
        sum
    }

    fn shoot_once(&mut self) -> Vec<f32> {
        let shot: Arc<Mutex<Option<Image>>> = default();
        let to = shot.clone();
        self.app
            .world_mut()
            .spawn(Screenshot::image(self.picture.clone()))
            .observe(move |taken: On<ScreenshotCaptured>| {
                *to.lock().unwrap() = Some(taken.image.clone());
            });
        for _ in 0..60 {
            self.run(1);
            if let Some(image) = shot.lock().unwrap().take() {
                return image
                    .data
                    .expect("its pixels")
                    .chunks_exact(4)
                    .map(|p| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 765.0)
                    .collect();
            }
        }
        panic!("no picture");
    }
}

/// The share of the picture that is clearly different.
fn difference(a: &[f32], b: &[f32]) -> f32 {
    let count = a.iter().zip(b).filter(|(a, b)| (*a - *b).abs() > 0.03);
    count.count() as f32 / a.len() as f32
}

fn check(lamps: usize, map_size: usize) {
    let here = Vec3::new(0.0, 0.9, 0.0);
    let there = Vec3::new(2.0, 0.9, 1.0);

    let mut scene = Scene::new(lamps, map_size, here);
    assert_eq!(scene.maps(), (0, lamps), "nothing moves");
    let at_first = scene.shoot();
    let reference = Scene::new(lamps, map_size, there).shoot();
    let moved = difference(&at_first, &reference);
    println!("{lamps} lamps, maps of {map_size}: the two places differ in {moved:.4}");
    assert!(moved > 0.01);

    // Every frame of a walk draws the maps, and the last place is right.
    let mut drawn = 0;
    for step in 1..=10 {
        scene.move_man(here.lerp(there, step as f32 / 10.0));
        scene.run(1);
        drawn += usize::from(scene.maps().0 > 0);
    }
    assert!(drawn >= 8, "{drawn} of 10 frames drew a map");
    scene.run(10);
    assert_eq!(scene.maps(), (0, lamps), "the man stopped");
    let left = difference(&scene.shoot(), &reference);
    println!("after the walk {left:.4} is wrong");
    assert!(left < 0.001);

    // The man moves while no lamp is in view.
    scene.move_camera(AWAY);
    scene.run(5);
    assert_eq!(scene.maps(), (0, 0), "no lamp is in view");
    scene.move_man(here);
    scene.run(5);
    scene.move_camera(-AWAY);
    scene.run(90);
    assert_eq!(scene.maps(), (0, lamps), "the lamps are in view again");
    let left = difference(&scene.shoot(), &at_first);
    println!("after a trip away {left:.4} is wrong");
    assert!(left < 0.001);

    // The man's body changes in place.
    let world = scene.app.world_mut();
    let mesh = world.get::<Mesh3d>(scene.man).unwrap().id();
    let _ = world
        .resource_mut::<Assets<Mesh>>()
        .insert(mesh, Cuboid::new(2.0, 1.8, 2.0).into());
    scene.run(10);
    assert_eq!(scene.maps(), (0, lamps), "the body changed once");
    let wide = scene.shoot();
    // The same body as another mesh, which every map is drawn anew for.
    let world = scene.app.world_mut();
    let other = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(2.0, 1.8, 2.0));
    world.entity_mut(scene.man).insert(Mesh3d(other));
    scene.run(10);
    let left = difference(&wide, &scene.shoot());
    println!("after a new body {left:.4} is wrong");
    assert!(left < 0.001);

    // The man goes away.
    scene.app.world_mut().despawn(scene.man);
    scene.run(10);
    let empty = scene.shoot();
    assert!(difference(&empty, &wide) > 0.01);
}

#[test]
#[ignore = "needs a graphics driver"]
fn lamp_shadow_maps_are_kept_while_nothing_moves() {
    check(3, 512);
}

/// With maps wider than 2048 four small ones share a layer.
#[test]
#[ignore = "needs a graphics driver"]
fn maps_that_share_a_layer_are_kept_as_well() {
    check(7, 4096);
}

#[test]
#[ignore = "needs a graphics driver"]
fn the_shadow_texture_keeps_its_size_while_lamps_come_and_go() {
    let mut scene = Scene::new(1, 1024, AWAY);
    let bytes = scene.shadow_texture_bytes();
    assert!(bytes >= 8 * 4 * 1024 * 1024, "{bytes} bytes");
    let more = scene.add_lamps(1..6, 0.3);
    for _ in 0..30 {
        scene.run(1);
        assert_eq!(scene.shadow_texture_bytes(), bytes);
    }
    assert_eq!(scene.maps(), (0, 6), "all six have a map now");
    for lamp in more {
        scene.app.world_mut().despawn(lamp);
    }
    // Layers that nobody uses went after 300 frames.
    scene.run(320);
    assert_eq!(scene.shadow_texture_bytes(), bytes);
}
