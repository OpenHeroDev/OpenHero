//! Draws lamps, a floor and people on the graphics card and checks that the
//! lamps' shadows reach the floor. It opens no window.
//!
//! `LAMP_SHADOW_OUT=<folder>` saves the pictures. `LAMP_SHADOW_AREA=1` adds
//! the lamps of the whole area to the Jedi Temple's hall, and
//! `LAMP_SHADOW_HALL=1` adds the hall's walls, floors and furniture in their
//! own textures, under the hall's own base light, fog and environment map.
//! The hall's pictures are also saved in colour, before the colour grade.
//! `LAMP_SHADOW_DARK=1` leaves the lamps out of them.

use std::sync::{Arc, Mutex};

use bevy::camera::RenderTarget;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use viewer::MainCamera;
use viewer::swtor_lights::{
    SWTOR_LIGHT_FLAG_CASTS_SHADOWS, SWTOR_LIGHT_FLAG_DO_CHARACTERS, SWTOR_LIGHT_FLAG_DO_GRANNY,
    SWTOR_LIGHT_TYPE_OMNI, SwtorLocalLightSource,
};
use viewer_lighting::shadow_casters::LampCasterCounts;
use viewer_lighting::{EVERY_LAMP, LampShadowLimit, LightingPlugin, RoomLamp};

const WIDE: u32 = 640;
const TALL: u32 = 360;

/// A lamp of the Jedi Temple's hall: half its box in metres, 4 m above the
/// floor, looking down.
fn temple_lamp(casts: bool) -> (SwtorLocalLightSource, RoomLamp) {
    let down = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let (dir, proj_right, proj_up) = SwtorLocalLightSource::projection_basis(down);
    let mut flags = SWTOR_LIGHT_FLAG_DO_GRANNY | SWTOR_LIGHT_FLAG_DO_CHARACTERS;
    if casts {
        flags |= SWTOR_LIGHT_FLAG_CASTS_SHADOWS;
    }
    let source = SwtorLocalLightSource {
        light_type: SWTOR_LIGHT_TYPE_OMNI,
        color: [1.0; 3],
        intensity: 0.75,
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
        flags,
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
        strength: 0.75,
        restrict_to_room: false,
        casts_shadows: casts,
        fade: 0.0,
        target_fade: 0.0,
    };
    (source, lamp)
}

/// One person beside the origin under `lamps`.
fn draw(casts: bool, lamps: &[Vec3]) -> (Vec<f32>, LampCasterCounts) {
    let setup = |app: &mut App| {
        let turn = Quat::from_rotation_arc(Vec3::NEG_Z, Vec3::NEG_Y);
        for &at in lamps {
            let place = Transform::from_translation(at).with_rotation(turn);
            app.world_mut()
                .spawn((place, Visibility::Hidden, temple_lamp(casts)));
        }
    };
    let eye = Transform::from_xyz(0.0, 6.0, 9.0).looking_at(Vec3::ZERO, Vec3::Y);
    draw_scene(
        setup,
        eye,
        eye,
        Vec3::new(0.0, -0.1, 0.0),
        &[Vec3::new(0.0, 0.9, 0.0)],
        "one-lamp",
    )
}

/// Writes a picture to the folder that `LAMP_SHADOW_OUT` names.
fn save(name: &str, kind: &str, light: &[f32]) {
    let Ok(folder) = std::env::var("LAMP_SHADOW_OUT") else {
        return;
    };
    let mut text = format!("P2 {WIDE} {TALL} 255\n");
    for value in light {
        text += &format!("{} ", (value * 255.0) as u8);
    }
    std::fs::write(format!("{folder}/{name}-{kind}.pgm"), text).unwrap();
}

/// Writes a colour picture to the folder that `LAMP_SHADOW_OUT` names.
fn save_colour(name: &str, rgba: &[u8]) {
    let Ok(folder) = std::env::var("LAMP_SHADOW_OUT") else {
        return;
    };
    let mut bytes = format!("P6 {WIDE} {TALL} 255\n").into_bytes();
    bytes.extend(rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    std::fs::write(format!("{folder}/{name}.ppm"), bytes).unwrap();
}

/// Draws a floor and `people` from `eye` after `setup` added the lamps.
/// Returns the brightness of each pixel, and the counts of lamps and casters.
fn draw_scene(
    setup: impl FnOnce(&mut App),
    first_eye: Transform,
    eye: Transform,
    ground: Vec3,
    people: &[Vec3],
    name: &str,
) -> (Vec<f32>, LampCasterCounts) {
    let mut app = App::new();
    #[cfg(target_os = "linux")]
    crate::insert_dlss_project_id(&mut app);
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
    .insert_resource(bevy::light::DirectionalLightShadowMap { size: 2048 })
    .insert_resource(LampShadowLimit(Some(EVERY_LAMP)));
    let mut image = Image::new_target_texture(WIDE, TALL, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let picture = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let (floor, man) = {
        let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
        (
            meshes.add(Cuboid::new(60.0, 0.2, 60.0)),
            meshes.add(Cuboid::new(0.6, 1.8, 0.6)),
        )
    };
    let paint = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::from(Color::srgb(0.7, 0.7, 0.7)));
    let world = app.world_mut();
    world.spawn((
        Camera3d::default(),
        RenderTarget::Image(picture.clone().into()),
        bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]),
        Tonemapping::None,
        Msaa::Off,
        DepthPrepass,
        first_eye,
        MainCamera,
        // The game's own clusters (`scene_setup::setup_base`).
        bevy::light::cluster::ClusterConfig::FixedZ {
            total: 4096,
            z_slices: 24,
            z_config: bevy::light::cluster::ClusterZConfig {
                first_slice_depth: 1.0,
                far_z_mode: bevy::light::cluster::ClusterFarZMode::Constant(
                    viewer::tune::Lighting::default().cluster_far,
                ),
            },
            dynamic_resizing: false,
        },
    ));
    world.spawn((
        Mesh3d(floor),
        MeshMaterial3d(paint.clone()),
        Transform::from_translation(ground),
    ));
    for &at in people {
        world.spawn((
            Mesh3d(man.clone()),
            MeshMaterial3d(paint.clone()),
            Transform::from_translation(at),
        ));
    }
    setup(&mut app);
    app.finish();
    app.cleanup();
    if let Some(HallMap(environment_map)) = app.world_mut().remove_resource() {
        let world = app.world_mut();
        let camera = world
            .query_filtered::<Entity, With<MainCamera>>()
            .single(world)
            .expect("the camera");
        world
            .entity_mut(camera)
            .insert(bevy::light::GeneratedEnvironmentMapLight {
                environment_map,
                ..default()
            });
    }
    for _ in 0..60 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    // The camera turns to the scene after the lamps got their shadows.
    let turned = app
        .world_mut()
        .query_filtered::<&mut Transform, With<MainCamera>>()
        .single_mut(app.world_mut())
        .map(|mut at| *at = eye);
    turned.expect("the camera");
    for _ in 0..40 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let shot: Arc<Mutex<Option<Image>>> = default();
    let to = shot.clone();
    app.world_mut().spawn(Screenshot::image(picture)).observe(
        move |taken: On<ScreenshotCaptured>| {
            *to.lock().unwrap() = Some(taken.image.clone());
        },
    );
    for _ in 0..60 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(15));
        if shot.lock().unwrap().is_some() {
            break;
        }
    }
    let counts = *app.world().resource::<LampCasterCounts>();
    let image = shot.lock().unwrap().take().expect("a picture");
    let data = image.data.expect("its pixels");
    save_colour(name, &data);
    let light = data
        .chunks_exact(4)
        .map(|p| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 765.0)
        .collect();
    (light, counts)
}

#[test]
#[ignore = "needs a graphics driver"]
fn a_temple_lamp_casts_the_shadow_of_a_person() {
    let (dark, _) = draw(false, &[]);
    let lamps = &[Vec3::new(-3.0, 4.0, 0.0)];
    let name = "one lamp";
    let (open, _) = draw(false, lamps);
    let (shaded, counts) = draw(true, lamps);
    let darker = |by: f32| {
        let count = open.iter().zip(&shaded).filter(|(o, s)| **s < **o * by);
        count.count() as f32 / open.len() as f32
    };
    let mean = |p: &[f32]| p.iter().sum::<f32>() / p.len() as f32;
    println!(
        "{name}: {counts:?}, brightness {:.3} without and {:.3} with shadows, \
         {:.4} of the picture under 95%, {:.4} under 60%",
        mean(&open),
        mean(&shaded),
        darker(0.95),
        darker(0.6)
    );
    let (at, share) = (0..open.len())
        .filter(|&i| open[i] > dark[i] + 0.05)
        .map(|i| (i, (shaded[i] - dark[i]) / (open[i] - dark[i])))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("a lit pixel");
    println!(
        "darkest at {},{}: {:.3} without lamps, {:.3} lit, {:.3} shaded, {share:.3} of the lamps' light",
        at as u32 % WIDE,
        at as u32 / WIDE,
        dark[at],
        open[at],
        shaded[at]
    );
    for (kind, light) in [("dark", &dark), ("open", &open), ("shaded", &shaded)] {
        save(name, kind, light);
    }
    assert_eq!(counts.lamps, lamps.len(), "{name}");
    assert!(darker(0.95) > 0.002, "{name} casts no shadow");
}

/// The environment map that the camera gets once Bevy has started.
#[derive(Resource)]
struct HallMap(Handle<Image>);

/// The base light and fog of the hall. It also leaves the hall's environment
/// map for the camera.
fn hall_light(
    world: &mut World,
    install: &tor_vfs::Install,
    area: &str,
) -> viewer::uber::RoomLighting {
    let zones = swtor_world::lighting::room_zones(install, area).unwrap();
    let hall = zones
        .iter()
        .find(|zone| zone.room.eq_ignore_ascii_case("academy_interior"))
        .expect("the hall");
    let ramp = hall.lighting.illumination_map.as_deref().expect("its ramp");
    let [shadow, lit] = swtor_world::lighting::ramp_2d(install, ramp).unwrap();
    println!(
        "the hall's ramp {ramp}: back {:?}, side {:?}, front {:?}",
        lit.first(),
        lit.get(lit.len() / 2),
        lit.last()
    );
    let pixels = viewer_lighting::build_zone_ramp_pixels(&hall.lighting, Some(&shadow), Some(&lit));
    let values = viewer_lighting::build_zone_lighting_uniform(&hall.lighting).to_image();
    let map = hall.lighting.environment_map.as_deref().expect("its map");
    let (size, faces) = swtor_world::lighting::environment_faces(install, map).unwrap();
    let mut images = world.resource_mut::<Assets<Image>>();
    let environment_map = images.add(viewer_lighting::cube_image(size, faces));
    let light = viewer::uber::RoomLighting(viewer::uber::SwtorRoomHandle {
        ramp: images.add(viewer::uber::make_ramp_image(pixels)),
        lighting: images.add(values),
        ..default()
    });
    world.insert_resource(HallMap(environment_map));
    light
}

/// Adds the walls, floors and furniture of the Jedi Temple's hall. Each piece
/// casts or does not cast by the rule of `viewer_area::area_stream`.
fn add_hall(world: &mut World, install: &tor_vfs::Install, area: &str) {
    let (_, placed, _) = viewer::model::area_models(install, area).unwrap();
    let near = |at: [f32; 3]| Vec3::from(at).distance(Vec3::new(-383.0, -55.0, -443.0)) < 90.0;
    let paint = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::from(Color::srgb(0.7, 0.7, 0.7)));
    let light = hall_light(world, install, area);
    let mut library = viewer::materials::Library::default();
    let mut read = std::collections::HashMap::new();
    let (mut casting, mut silent) = (0, 0);
    for part in viewer::model::placed_parts(install, &placed) {
        let piece = &placed[part.placement];
        if !near(piece.position) || !piece.room.to_ascii_lowercase().contains("academy_interior") {
            continue;
        }
        let flags = part.material.as_deref().and_then(|name| {
            let (name, _) = swtor_world::areas::split_tint(name);
            swtor_world::materials::flags(install, name)
        });
        if piece.path.contains("/fx/") {
            continue;
        }
        let meshes = read
            .entry(Arc::as_ptr(&piece.model))
            .or_insert_with(|| viewer::model::submeshes(&piece.model));
        let Some(mesh) = meshes.get(part.index).map(|m| m.mesh.clone()) else {
            continue;
        };
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let material =
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                let mut images = world.resource_mut::<Assets<Image>>();
                let name = part.material.as_deref()?;
                library.named(install, name, &mut materials, &mut images)
            });
        let silences = flags.is_some_and(|f| !f.casts_shadows) || !piece.casts_lamp_shadow;
        let mut spawned = world.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material.unwrap_or_else(|| paint.clone())),
            light.clone(),
            Transform::from_translation(Vec3::from(piece.position))
                .with_rotation(viewer::model::placement_rotation(piece.rotation))
                .with_scale(Vec3::from(piece.scale)),
        ));
        if silences {
            spawned.insert(bevy::light::NotShadowCaster);
            silent += 1;
        } else {
            casting += 1;
        }
    }
    println!("the hall has {casting} pieces that cast and {silent} that do not");
}

/// The Jedi Temple's hall: its real lamps over a plain floor at the height the
/// player stands at, with eight boxes the size of a person on it.
#[test]
#[ignore = "reads the game install and needs a graphics driver"]
fn the_temple_hall_shades_the_floor_behind_people() {
    let install = tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap();
    let lamps: Vec<_> = swtor_world::lighting::lamps(&install, "4611686019869492753")
        .unwrap()
        .into_iter()
        .filter(|lamp| {
            std::env::var_os("LAMP_SHADOW_AREA").is_some()
                || lamp.room.eq_ignore_ascii_case("academy_interior")
        })
        .collect();
    assert!(lamps.len() >= 19);
    let mut falloffs = Vec::new();
    let mut ramps = Vec::new();
    let mut gobos = Vec::new();
    for lamp in &lamps {
        if let Some(name) = &lamp.falloff
            && let Ok(curve) = swtor_world::lighting::falloff_1d(&install, name)
        {
            falloffs.push((name.clone(), curve));
        }
        if let Some(name) = &lamp.profile
            && let Ok([shadow, lit]) = swtor_world::lighting::ramp_2d(&install, name)
        {
            ramps.push((name.clone(), shadow, lit));
        }
        if let Some(name) = &lamp.lens
            && let Ok((w, h, rgba)) = swtor_world::lighting::light_texture_rgba(&install, name)
        {
            gobos.push((name.clone(), w, h, rgba));
        }
    }
    println!(
        "{} lamps, {} cast, {} falloffs, {} ramps, {} lenses",
        lamps.len(),
        lamps.iter().filter(|lamp| lamp.casts_shadows).count(),
        falloffs.len(),
        ramps.len(),
        gobos.len()
    );
    let floor = -67.23;
    let people: Vec<Vec3> = (0..8)
        .map(|i| {
            Vec3::new(
                -352.0 - (i / 2) as f32 * 6.0,
                floor + 0.9,
                -447.0 + (i % 2) as f32 * 8.0,
            )
        })
        .collect();
    // `only` leaves one lamp of the list lit.
    let run = |casts: bool, only: Option<usize>| {
        let setup = |app: &mut App| {
            let (gobo, gobo_rects) = viewer::swtor_lights::pack_gobo_atlas(&gobos);
            let (curves, falloff_rows, ramp_rows, height) =
                viewer::swtor_lights::pack_falloff_ramp_atlas(&falloffs, &ramps);
            let world = app.world_mut();
            let mut read = world
                .resource::<viewer::swtor_lights::SwtorLocalLightsResource>()
                .clone();
            read.gobo_rects = gobo_rects;
            read.falloff_rows = falloff_rows;
            read.ramp_rows = ramp_rows;
            read.falloff_ramp_height = height;
            let mut images = world.resource_mut::<Assets<Image>>();
            *images.get_mut(&read.gobo_atlas).unwrap() = gobo;
            *images.get_mut(&read.falloff_ramp_atlas).unwrap() = curves;
            let tune = viewer::tune::Lighting::default();
            let dark = std::env::var_os("LAMP_SHADOW_DARK").is_some();
            let lit = |at: usize| !dark && only.is_none_or(|only| only == at);
            for (_, lamp) in lamps.iter().enumerate().filter(|(at, _)| lit(*at)) {
                let (place, mut fade, source) =
                    crate::scene_setup::room_lamp_parts(lamp, &tune, Some(&read));
                fade.casts_shadows &= casts;
                if casts && lamps.len() == 19 {
                    println!(
                        "{:?} at {:.1} cone {:.2} map {} box {:.1} strength {}",
                        source.light_type,
                        place.translation,
                        source.shadow_cone_angle(1.4),
                        fade.casts_shadows && source.can_have_shadow_map(),
                        source.half_extents,
                        source.intensity
                    );
                }
                world.spawn((place, Visibility::Hidden, fade, source));
            }
            world.insert_resource(read);
            if std::env::var_os("LAMP_SHADOW_HALL").is_some() {
                add_hall(world, &install, "4611686019869492753");
            }
            // A sun that lights nothing takes the first four layers.
            world.spawn((
                DirectionalLight {
                    illuminance: 0.0,
                    shadow_maps_enabled: true,
                    ..default()
                },
                Transform::from_xyz(0.3, 1.0, 0.2).looking_at(Vec3::ZERO, Vec3::Y),
            ));
        };
        let eye = Transform::from_xyz(-341.0, floor + 3.0, -443.0)
            .looking_at(Vec3::new(-365.0, floor + 0.5, -443.0), Vec3::Y);
        let eye = match std::env::var_os("LAMP_SHADOW_HALL") {
            Some(_) => eye.looking_at(Vec3::new(-383.0, floor + 9.0, -443.0), Vec3::Y),
            None => eye,
        };
        let away = eye.with_rotation(Quat::from_rotation_y(std::f32::consts::PI) * eye.rotation);
        draw_scene(
            setup,
            away,
            eye,
            Vec3::new(-370.0, floor - 0.1, -443.0),
            &people,
            &match only {
                Some(at) => format!("lamp-{at:02}"),
                None if casts => "hall-shaded".to_string(),
                None => "hall-open".to_string(),
            },
        )
    };
    // One picture for each lamp, to find the lamp behind a bright surface.
    if std::env::var_os("LAMP_SHADOW_EACH").is_some() {
        for (at, lamp) in lamps.iter().enumerate() {
            println!("lamp {at}: {lamp:?}");
            run(true, Some(at));
        }
        return;
    }
    let (open, _) = run(false, None);
    let (shaded, counts) = run(true, None);
    println!("{counts:?}");
    save("hall", "open", &open);
    save("hall", "shaded", &shaded);
    let darker = |by: f32| {
        let count = open.iter().zip(&shaded).filter(|(o, s)| **s < **o * by);
        count.count() as f32 / open.len() as f32
    };
    println!(
        "under 95%: {:.4}, 80%: {:.4}, 60%: {:.4}",
        darker(0.95),
        darker(0.8),
        darker(0.6)
    );
    let dark = std::env::var_os("LAMP_SHADOW_DARK").is_some();
    assert!(
        dark || darker(0.8) > 0.002,
        "the people cast no shadow to see"
    );
}
