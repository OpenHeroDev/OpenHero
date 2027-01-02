//! Draws the moving cloud shadows on a floor. The shaders move them by
//! themselves, and the floor has to look the same as with clouds that the game
//! puts in place. It opens no window.
//!
//! `CLOUD_OUT=<folder>` saves the pictures.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::time::TimeUpdateStrategy;
use swtor_world::lighting::{Lighting, Profile, RoomZone, ScrollingLight};
use viewer::MainCamera;
use viewer_lighting::{AreaLighting, LoadedZone, build_room_ramps, room_light};

use crate::blaster_render_tests::{TALL, WIDE, game_app};

/// The places of the cloud offsets and of their speeds in a room's numbers.
const OFFSETS: usize = 14 * 16;
const SPEEDS: usize = 18 * 16;

/// Soft spots that are different in each channel and repeat without a seam.
fn spots(seed: u32) -> Image {
    const SIZE: u32 = 64;
    let mut texels = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            for channel in 0..4 {
                let waves = |i: u32| ((seed + channel * i) % 3 + 1) as f32;
                let turn = |at: u32, waves: f32| {
                    at as f32 / SIZE as f32 * waves * std::f32::consts::TAU + seed as f32
                };
                let light = turn(x, waves(1)).sin() * turn(y, waves(2)).cos();
                texels.push((light * 120.0 + 128.0) as u8);
            }
        }
    }
    let size = Extent3d {
        width: SIZE,
        height: SIZE,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new(
        size,
        TextureDimension::D2,
        texels,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    image.sampler = viewer::uber::default_cloud_image().sampler;
    image
}

/// Lets `seconds` go by in frames of a 45th of a second.
fn wait(app: &mut App, seconds: f64) {
    let frames = (seconds * 45.0) as u32;
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 45.0,
    )));
    for _ in 0..frames {
        app.update();
    }
}

/// Stops the clock and takes a picture.
fn picture(app: &mut App, target: &Handle<Image>, name: &str) -> Vec<u8> {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    let pause = || std::thread::sleep(Duration::from_millis(5));
    for _ in 0..6 {
        app.update();
        pause();
    }
    let taken: Arc<Mutex<Vec<u8>>> = default();
    let to = taken.clone();
    app.world_mut()
        .spawn(Screenshot::image(target.clone()))
        .observe(move |shot: On<ScreenshotCaptured>| {
            *to.lock().unwrap() = shot.image.data.clone().unwrap_or_default();
        });
    for _ in 0..60 {
        app.update();
        pause();
        if !taken.lock().unwrap().is_empty() {
            break;
        }
    }
    let data = std::mem::take(&mut *taken.lock().unwrap());
    assert!(!data.is_empty(), "no picture");
    if let Ok(folder) = std::env::var("CLOUD_OUT") {
        let mut file = format!("P6 {WIDE} {TALL} 255\n").into_bytes();
        file.extend(data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
        std::fs::write(format!("{folder}/{name}.ppm"), file).unwrap();
    }
    data
}

/// The largest and the average difference of two pictures, in steps of 255.
fn difference(a: &[u8], b: &[u8]) -> (u8, f32) {
    let apart = || a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    let sum: f32 = apart().map(f32::from).sum();
    (apart().max().unwrap_or(0), sum / a.len() as f32)
}

#[test]
#[ignore = "needs a graphics driver"]
fn the_shaders_move_the_clouds_to_their_real_place() {
    let (mut app, target) = game_app();
    let profile = Profile::read(
        "clouds",
        "~0|4|10|is_outdoor|4|true|24|cast_directional_shadows|4|true|18|static_light_model|8|textured|11|light_polar|3|135|",
    )
    .expect("a profile");
    let mut lighting = Lighting::of(&profile);
    lighting.scrolling = ScrollingLight {
        enabled: true,
        tile_rate: 1.0,
        u_speed: 0.11,
        v_speed: -0.07,
        mask_tile_rate: 1.7,
        mask_u_speed: 0.05,
        mask_v_speed: 0.03,
        ..default()
    };
    let speeds = [0.11, -0.07, 0.05 / 1.7, 0.03 / 1.7];

    let world = app.world_mut();
    let mut images = world.resource_mut::<Assets<Image>>();
    let clouds = Some(images.add(spots(1)));
    let mask = Some(images.add(spots(5)));
    let zone = LoadedZone {
        zone: RoomZone {
            room: "plaza".into(),
            min: [-500.0; 3],
            max: [500.0; 3],
            lighting: lighting.clone(),
        },
        room: room_light(&lighting, None, &[]),
        ramp: None,
        ramp_shadow: None,
        lamps: Vec::new(),
        environment: None,
        color_cube: None,
        cloud_texture: clouds.clone(),
        cloud_mask_texture: mask.clone(),
    };
    let area = AreaLighting {
        lighting,
        lamps: Vec::new(),
        fx_lights: Vec::new(),
        ramp: None,
        ramp_shadow: None,
        environment: None,
        color_cube: None,
        identity_lut: Handle::default(),
        cloud_texture: clouds,
        cloud_mask_texture: mask,
        zones: vec![zone],
        portals: default(),
        portal_quads: Vec::new(),
        sky_anchors: default(),
    };
    let ramps = build_room_ramps(&area, &mut images);
    let room = ramps.by_room["plaza"].clone();
    let numbers = room.lighting.clone();
    world.insert_resource(area);
    world.insert_resource(ramps);
    let floor = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(80.0, 0.2, 80.0));
    let paint = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::from(Color::srgb(0.7, 0.7, 0.7)));
    world.spawn((
        Mesh3d(floor),
        MeshMaterial3d(paint),
        viewer::uber::RoomLighting(room),
        Transform::from_xyz(0.0, -0.1, 0.0),
    ));
    world.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(3.0, 10.0, 2.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    world
        .resource_mut::<Time<Virtual>>()
        .set_max_delta(Duration::MAX);
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    let mut camera = world.query_filtered::<&mut Transform, With<MainCamera>>();
    for mut at in camera.iter_mut(world) {
        *at = Transform::from_xyz(0.0, 14.0, 12.0).looking_at(Vec3::ZERO, Vec3::Y);
    }
    // The shaders take a while.
    for _ in 0..40 {
        wait(&mut app, 0.1);
        std::thread::sleep(Duration::from_millis(50));
    }

    let mut last: Option<Vec<u8>> = None;
    for (place, seconds) in [3.0, 4.0, 3_580.0, 12.0].into_iter().enumerate() {
        if seconds > 60.0 {
            let jump = Duration::from_secs_f64(seconds);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(jump));
            app.update();
        } else {
            wait(&mut app, seconds);
        }
        let moved = picture(&mut app, &target, &format!("{place}-moved"));
        let time = app.world().resource::<Time>();
        let (now, clock) = (time.elapsed_secs_f64(), time.elapsed_secs_wrapped());

        // The same numbers with clouds that stand still in the right place.
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let mut image = images.get_mut(&numbers).expect("the numbers");
        let data = image.data.as_mut().expect("the numbers");
        let before = data.clone();
        for (i, speed) in speeds.into_iter().enumerate() {
            let offset = (speed * now % 16.0) as f32;
            data[OFFSETS + i * 4..][..4].copy_from_slice(&offset.to_le_bytes());
            data[SPEEDS + i * 4..][..4].copy_from_slice(&0.0_f32.to_le_bytes());
        }
        assert!(*data != before, "the shaders do not move the clouds");
        drop(image);
        let placed = picture(&mut app, &target, &format!("{place}-placed"));
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        images.get_mut(&numbers).unwrap().data = Some(before);

        let (most, average) = difference(&moved, &placed);
        println!("at {now:.1} s, clock {clock:.1}: {most} at most, {average:.4} on average");
        assert!(most <= 2, "the clouds are in another place at {now:.1} s");
        if let Some(last) = last.replace(moved) {
            let (most, average) = difference(&last, &placed);
            println!("   since the last picture: {most} at most, {average:.2} on average");
            assert!(average > 1.0, "the clouds stand still");
        }
    }
}
