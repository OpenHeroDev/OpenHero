//! Camera, lighting, sky, texture upscaling, and animated material setup.

use super::*;

/// Builds what every run needs before an area is chosen: the main camera
/// with the settings that do not depend on the area, the HUD and the
/// crosshair. The area's own lighting is added to the camera by [`setup`].
pub(crate) fn setup_base(
    tune: Res<Tuned<Lighting>>,
    mut commands: Commands,
    shared_install: Option<Res<viewer::SharedInstall>>,
    mut images: ResMut<Assets<Image>>,
) {
    let started = std::time::Instant::now();
    commands.spawn((
        Camera3d::default(),
        bevy::camera::visibility::RenderLayers::from_layers(&[0, 2]),
        // The pass judges props from `play`'s frame, and `tor occlusion`
        // reads the same one: said out loud rather than left to Bevy's
        // default, so the two cannot drift.
        Projection::Perspective(PerspectiveProjection {
            fov: FOV_Y.to_radians(),
            far: 10_000.0,
            ..default()
        }),
        // SWTOR's shaders output display-ready sRGB into the 3D color LUT with
        // no filmic tonemapper and no extra post-saturation pass.
        Tonemapping::None,
        default_color_grading(),
        DebandDither::Enabled,
        // SMAA keeps edges smooth at low cost with MSAA off. The explicit
        // `DepthPrepass` gives soft particles and depth-tested distortion
        // live scene depth.
        //
        // Bevy's SSAO is left off. Without temporal anti-aliasing it leaves a
        // fixed per-pixel noise pattern, and the character shaders square it
        // into the sun and cutscene key light, which drew stripes and a
        // dotted grid on lit faces and clothes. The game's own ambient
        // occlusion (`viewer::swtor_ssao`) blurs its noise away instead.
        // `graphics::sync_graphics` adds it from the settings, and the
        // shaders read 1.0 while it is off.
        Msaa::Off,
        bevy::core_pipeline::prepass::DepthPrepass,
        Smaa::default(),
        // Bevy builds the light cluster grid from the previous frame's
        // contents unless it is told otherwise: the far plane follows the
        // farthest light seen and `dynamic_resizing` follows the index
        // count. A ship with 121 lamps gives those two rules something to
        // oscillate over, and the room strobes between two brightnesses a
        // frame apart. A fixed grid answers the same way every frame.
        ClusterConfig::FixedZ {
            total: 4096,
            z_slices: 24,
            z_config: ClusterZConfig {
                first_slice_depth: 1.0,
                far_z_mode: ClusterFarZMode::Constant(tune.cluster_far),
            },
            dynamic_resizing: false,
        },
        Transform::from_xyz(0.0, 3.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
        MainCamera,
    ));
    let install = open_or_shared_install(&mut commands, shared_install.as_deref());
    // The record catalog takes seconds to build and every area needs it:
    // start it now, on a worker, while the picker or the loading screen is
    // up (`CatalogBuild`).
    if let Some(install) = &install {
        start_catalog_build(&mut commands, install.clone());
    }
    // The run's clips and skeleton likewise (`viewer_bodies::prepare_clips`).
    commands.insert_resource(ClipsBuild(
        bevy::tasks::AsyncComputeTaskPool::get().spawn(async { viewer_bodies::prepare_clips() }),
    ));
    let art = hud::uiart::load_with_install(install.as_deref(), &mut images);
    info!(
        "perf: setup_base (uiart) took {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    if art.is_empty() {
        eprintln!("hud: the game's interface pictures were not read; drawing the flat panels");
    } else {
        eprintln!("hud: {} interface pictures from the game", art.len());
    }
    hud::spawn(&mut commands, &mut images, &art);
}

/// Neutral Bevy [`ColorGrading`] with `post_saturation == 1.0` so 3D color LUT
/// grading matches SWTOR without double-saturation.
pub(crate) fn default_color_grading() -> bevy::render::view::ColorGrading {
    bevy::render::view::ColorGrading::default()
}

/// Builds a cascaded shadow configuration with `default_cascades` cascades
/// (clamped to 1..=4, or overridden by `OPENHERO_SHADOW_CASCADES`), a near
/// cascade around the player (`8.0..=16.0` m), and `0.1` cascade overlap.
pub(crate) fn directional_shadow_cascades_for(
    maximum_distance: f32,
    default_cascades: usize,
) -> bevy::light::CascadeShadowConfig {
    let max_dist = maximum_distance.clamp(
        input::options::SHADOW_DISTANCE_MIN as f32,
        input::options::SHADOW_DISTANCE_MAX as f32,
    );
    // Past 260 m the first cascade shrinks again, towards the game's 8 m at
    // 500 m.
    let long = ((max_dist - 260.0) / 240.0).clamp(0.0, 1.0);
    let first_far = (max_dist * 0.075)
        .clamp(8.0, 16.0 - 8.0 * long)
        .min(max_dist * 0.4);
    // Bevy packs up to 4 cascades in `DirectionalLight.cascades`, so
    // `OPENHERO_SHADOW_CASCADES` is clamped to 1..=4 to avoid silent truncation.
    static ENV_CASCADES: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let cascades = ENV_CASCADES
        .get_or_init(|| {
            std::env::var("OPENHERO_SHADOW_CASCADES")
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .unwrap_or(default_cascades)
        .clamp(1, 4);
    let mut config = bevy::light::CascadeShadowConfigBuilder {
        num_cascades: cascades,
        minimum_distance: 0.1,
        first_cascade_far_bound: first_far,
        maximum_distance: max_dist,
        overlap_proportion: 0.1,
    }
    .build();
    if cascades == GAME_CASCADE_ENDS.len() && max_dist == GAME_CASCADE_ENDS[3] {
        config.bounds = GAME_CASCADE_ENDS.to_vec();
    }
    config
}

/// Where the four cascades of the game's 4-cascade setting end, in metres.
const GAME_CASCADE_ENDS: [f32; 4] = [8.0, 32.0, 130.0, 500.0];

/// Builds the default 4-cascade directional shadow configuration scaled out to
/// `maximum_distance`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn directional_shadow_cascades(
    maximum_distance: f32,
) -> bevy::light::CascadeShadowConfig {
    directional_shadow_cascades_for(maximum_distance, 4)
}

/// Keeps `DirectionalLightShadowMap`, `SpotLightShadowMap`,
/// `PointLightShadowMap`, `LampShadowLimit`,
/// `ShadowQualityTier`, `SmoothShadowEdges`, `ShorelineFoam`, `DepthPrepass`, and every `DirectionalLight` entity's
/// `CascadeShadowConfig` in sync with the player's Graphics Shadow Distance,
/// Shadow Quality, Shadow Map Resolution and Shadow Map Cascades preferences.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn point_shadow_size(tier: u32) -> usize {
    match tier {
        0 => 512,
        _ => 1024,
    }
}

pub(crate) fn sync_shadow_settings(
    mut commands: Commands,
    game: Res<Game>,
    mut shadow_map: Option<ResMut<bevy::light::DirectionalLightShadowMap>>,
    mut spot_shadow_map: Option<ResMut<bevy::pbr::SpotLightShadowMap>>,
    mut point_shadow_map: Option<ResMut<bevy::light::PointLightShadowMap>>,
    mut lamp_limit: Option<ResMut<viewer_lighting::LampShadowLimit>>,
    mut lit_lamps: Option<ResMut<viewer_lighting::LitLampLimit>>,
    mut quality_tier: Option<ResMut<viewer_lighting::ShadowQualityTier>>,
    mut smooth_edges: Option<ResMut<viewer_lighting::SmoothShadowEdges>>,
    mut foam: Option<ResMut<viewer::water::ShorelineFoam>>,
    mut foliage_shadows: Option<ResMut<viewer::vegetation::FoliageShadowsEnabled>>,
    mut last_cascades: Local<Option<(u32, usize, usize)>>,
    added_lights: Query<(), Added<DirectionalLight>>,
    mut lights: Query<&mut bevy::light::CascadeShadowConfig, With<DirectionalLight>>,
    main_cam: Query<
        (
            Entity,
            Has<bevy::core_pipeline::prepass::DepthPrepass>,
            Has<viewer::swtor_dof::SwtorDepthOfField>,
            Has<viewer::hologram::HologramComposite>,
        ),
        With<MainCamera>,
    >,
) {
    let lamp_shadows = game.menu.gameplay.lamp_shadows();
    let tier = game.menu.gameplay.shadow_quality.min(2) as u32;
    let point_size = point_shadow_size(tier);
    let graphics = game.menu.gameplay.graphics;
    let map_size = graphics.shadow_map_size();
    let cascade_count = graphics.shadow_cascades();
    if let Some(map) = shadow_map.as_deref_mut()
        && map.size != map_size
    {
        map.size = map_size;
    }
    if let Some(map) = spot_shadow_map.as_mut() {
        map.set_if_neq(bevy::pbr::SpotLightShadowMap {
            size: viewer_lighting::spot_shadow_size(map_size, cascade_count),
        });
    }
    if let Some(map) = point_shadow_map.as_deref_mut()
        && map.size != point_size
    {
        map.size = point_size;
    }
    if let Some(limit) = lamp_limit.as_deref_mut()
        && limit.0 != Some(lamp_shadows)
    {
        limit.0 = Some(lamp_shadows);
    }
    if let Some(lit) = lit_lamps.as_mut() {
        lit.set_if_neq(viewer_lighting::LitLampLimit(graphics.lit_lamps()));
    }
    if let Some(qt) = quality_tier.as_deref_mut()
        && qt.0 != tier
    {
        qt.0 = tier;
    }
    if let Some(smooth) = smooth_edges.as_mut() {
        smooth.set_if_neq(viewer_lighting::SmoothShadowEdges(graphics.smooth_shadows));
    }
    if let Some(foam) = foam.as_mut() {
        foam.set_if_neq(viewer::water::ShorelineFoam(graphics.shoreline_foam));
    }
    if let Some(fs) = foliage_shadows.as_deref_mut() {
        let want = tier >= 1;
        if fs.0 != want {
            fs.0 = want;
        }
    }

    static FORCE_DISABLE_PREPASS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let force_disable_prepass = *FORCE_DISABLE_PREPASS
        .get_or_init(|| std::env::var_os("OPENHERO_DEPTH_PREPASS").is_some_and(|v| v == "0"));
    // DLSS and ambient occlusion read the depth prepass, so it stays on while
    // either runs, even at the lowest shadow quality. Shoreline foam finds the
    // water's edge with it. Depth of field needs it only while a conversation
    // or a character screen is filmed, and a hologram needs it to be hidden by
    // what stands in front of it.
    let need_prepass = (!force_disable_prepass && (tier >= 1 || graphics.shoreline_foam))
        || crate::graphics::dlss_active(graphics)
        || graphics.ambient_occlusion_active();
    for (cam_ent, has_prepass, has_focus, has_hologram) in &main_cam {
        let need_prepass = need_prepass || has_focus || has_hologram;
        if need_prepass && !has_prepass {
            commands
                .entity(cam_ent)
                .insert(bevy::core_pipeline::prepass::DepthPrepass);
        } else if !need_prepass && has_prepass {
            commands
                .entity(cam_ent)
                .remove::<bevy::core_pipeline::prepass::DepthPrepass>();
        }
    }
    let target_distance = game.menu.gameplay.shadow_distance.clamp(
        input::options::SHADOW_DISTANCE_MIN,
        input::options::SHADOW_DISTANCE_MAX,
    );
    let light_count = lights.iter().count();
    if light_count == 0 {
        *last_cascades = None;
        return;
    }
    let key = (target_distance, cascade_count, light_count);
    if *last_cascades == Some(key) && added_lights.is_empty() {
        return;
    }
    let config = directional_shadow_cascades_for(target_distance as f32, cascade_count);
    for mut cascades in &mut lights {
        *cascades = config.clone();
    }
    *last_cascades = Some(key);
}

/// The half angle in radians of the shadow map of a lamp that names none. That
/// the game takes 60 degrees here is inferred.
const LAMP_SHADOW_ANGLE_DEFAULT: f32 = std::f32::consts::FRAC_PI_3;

/// The half angle of a lamp's shadow map with its range worked in.
fn lamp_shadow_angle_or_default(lamp: &swtor_world::lighting::Lamp) -> f32 {
    lamp.shadow_angle.unwrap_or_else(|| {
        swtor_world::lighting::lamp_shadow_angle(LAMP_SHADOW_ANGLE_DEFAULT, Some(lamp.range_factor))
    })
}

/// What one lamp of a room is spawned with: its place, its fade state and what
/// the shaders read of it.
pub(crate) fn room_lamp_parts(
    lamp: &swtor_world::lighting::Lamp,
    tune: &Lighting,
    local_lights_res: Option<&viewer::swtor_lights::SwtorLocalLightsResource>,
) -> (
    Transform,
    RoomLamp,
    viewer::swtor_lights::SwtorLocalLightSource,
) {
    let rot = viewer::model::placement_rotation(lamp.rotation);
    let (dir, proj_right, proj_up) =
        viewer::swtor_lights::SwtorLocalLightSource::projection_basis(rot);
    let turn = Quat::from_rotation_arc(Vec3::NEG_Z, dir);
    let pos = Vec3::from(lamp.position);
    let inv_rear_falloff = if lamp.light_type == swtor_world::lighting::LightType::Omni {
        1.0 / (1.0 - lamp.source_offset).max(0.01)
    } else {
        1.0
    };
    let falloff_scale = viewer_lighting::falloff_inner_scale(lamp.falloff.as_deref());
    let outer_raw = lamp.outer_angle.unwrap_or(tune.lamp_outer_angle);
    let inner_raw = lamp
        .inner_angle
        .unwrap_or(tune.lamp_inner_angle * falloff_scale);
    let (inner_angle, outer_angle) =
        viewer_lighting::lamp_cone(inner_raw.min(outer_raw), outer_raw);
    let gobo_uv_rect = lamp
        .lens
        .as_deref()
        .and_then(|n| {
            local_lights_res?
                .gobo_rects
                .get(&n.to_ascii_lowercase())
                .copied()
        })
        .unwrap_or([0.0; 4]);
    let falloff_v = lamp
        .falloff
        .as_deref()
        .and_then(|n| {
            local_lights_res?
                .falloff_rows
                .get(&n.to_ascii_lowercase())
                .copied()
        })
        .unwrap_or(-1.0);
    let ramp_v = lamp
        .profile
        .as_deref()
        .and_then(|n| {
            local_lights_res?
                .ramp_rows
                .get(&n.to_ascii_lowercase())
                .copied()
        })
        .unwrap_or(-1.0);
    let light_type_u32 = match lamp.light_type {
        swtor_world::lighting::LightType::Directional => {
            viewer::swtor_lights::SWTOR_LIGHT_TYPE_DIRECTIONAL
        }
        swtor_world::lighting::LightType::Omni => viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI,
        swtor_world::lighting::LightType::Projected => {
            viewer::swtor_lights::SWTOR_LIGHT_TYPE_PROJECTED
        }
        _ => viewer::swtor_lights::SWTOR_LIGHT_TYPE_SPOT,
    };
    let flags = viewer::swtor_lights::SwtorLocalLightSource::build_flags(
        lamp.do_characters,
        lamp.do_specular,
        lamp.do_bump,
        lamp.reflect,
        lamp.do_heightmaps,
        lamp.do_granny,
        lamp.do_speed_tree,
        lamp.do_water,
        lamp.casts_shadows,
        gobo_uv_rect[2] > 0.0 && gobo_uv_rect[3] > 0.0,
        falloff_v >= 0.0,
        ramp_v >= 0.0,
    );
    let swtor_source = viewer::swtor_lights::SwtorLocalLightSource {
        light_type: light_type_u32,
        color: lamp.colour,
        intensity: lamp.intensity,
        range: lamp.range,
        half_extents: Vec3::from(lamp.half_extents),
        inv_rear_falloff,
        dir,
        proj_right,
        proj_up,
        inner_angle,
        outer_angle,
        shadow_angle: lamp_shadow_angle_or_default(lamp),
        shadow_dead_zone: lamp.shadow_dead_zone,
        shadow_depth_bias: lamp.shadow_depth_bias_modifier,
        range_factor: lamp.range_factor,
        flags,
        gobo_uv_rect,
        falloff_v,
        ramp_v,
        room: lamp.room.to_ascii_lowercase(),
        restrict_to_room: lamp.restrict_to_room,
        fade: 0.0,
        target_fade: 0.0,
    };
    let room_lamp = RoomLamp {
        room: lamp.room.to_ascii_lowercase(),
        strength: lamp.intensity,
        restrict_to_room: lamp.restrict_to_room,
        casts_shadows: lamp.casts_shadows,
        fade: 0.0,
        target_fade: 0.0,
    };
    let transform = Transform::from_translation(pos).with_rotation(turn);
    (transform, room_lamp, swtor_source)
}

// Bevy system parameters are resources, not one argument list.
#[allow(clippy::too_many_arguments)]
pub(crate) fn setup(
    tune: Res<Tuned<Lighting>>,
    mut commands: Commands,
    game: Res<Game>,
    area_play: Option<Res<AreaPlay>>,
    lighting: Option<Res<AreaLighting>>,
    local_lights_res: Option<Res<viewer::swtor_lights::SwtorLocalLightsResource>>,
    animation: Option<Res<AnimationSet>>,
    camera: Single<Entity, With<MainCamera>>,
    mut clear_color: ResMut<ClearColor>,
    mut cluster_settings: Option<ResMut<GlobalClusterSettings>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // Areas like player ships and stations place 100+ point lights, which can
    // overflow the default 1024 Z-slice cluster capacity on the first frames.
    if let Some(settings) = cluster_settings.as_deref_mut()
        && let Some(gpu) = settings.gpu_clustering.as_mut()
    {
        gpu.initial_z_slice_list_capacity = gpu.initial_z_slice_list_capacity.max(4096);
    }
    let area_mode = area_play.is_some();
    // The practice arena and outdoor areas stand under a daytime sky; indoor
    // rooms below turn it dark again.
    // The clear colour keeps alpha 0: the bloom pass reads alpha as each
    // pixel's bloom amount, and empty background must not bloom.
    clear_color.0 = Color::srgba(0.52, 0.62, 0.72, 0.0);
    if let Some(area_light) = &lighting
        && !viewer_lighting::has_outdoor_sun(&area_light.lighting)
    {
        // Indoor rooms and space-facing interiors sit in dark space rather
        // than a bright daytime sky.
        clear_color.0 = Color::srgba(0.02, 0.03, 0.05, 0.0);
    }
    // A room lights itself from its profile; the practice arena keeps a sun.
    let room = lighting.as_ref().map(|lighting| {
        room_light(
            &lighting.lighting,
            lighting.ramp.as_deref(),
            &lighting.lamps,
        )
    });
    let ambient = match &room {
        Some(room) => AmbientLight {
            color: room.ambient,
            // A room with an environment map lights itself from that, so the
            // flat fill stays low and preserves shadow contrast.
            brightness: ambient_light()
                * if lighting
                    .as_ref()
                    .is_some_and(|lighting| lighting.environment.is_some())
                {
                    room.brightness * tune.environment_ambient
                } else {
                    room.brightness
                },
            ..default()
        },
        None => AmbientLight {
            color: Color::srgb(0.92, 0.95, 1.0),
            brightness: tune.arena_ambient * light_scale(),
            ..default()
        },
    };
    let room_bloom = lighting
        .as_ref()
        .map_or(1.0, |l| l.lighting.bloom_intensity);
    let camera = camera.entity();
    commands.entity(camera).insert(ambient);
    // SWTOR 3-tier `BloomComposite` replaces Bevy's legacy HDR `Bloom`, and
    // two-color sky-elevation fog runs directly inside SWTOR's world/character
    // shaders via `SwtorRampTexture` rather than Bevy's linear `DistanceFog`.
    commands
        .entity(camera)
        .insert(viewer::swtor_bloom::SwtorBloomParams::for_room(
            room_bloom,
            bloom_light(),
            tune.bloom,
            tune.bloom_max,
        ));
    // The room's own cubemap, filtered on the GPU into its diffuse and
    // specular light by Bevy's probe pass.
    if let Some((environment, mean)) = lighting.as_ref().and_then(|lighting| {
        lighting
            .environment
            .as_ref()
            .map(|(handle, mean)| (handle.clone(), *mean))
    }) {
        commands
            .entity(camera)
            .insert(bevy::light::GeneratedEnvironmentMapLight {
                environment_map: environment,
                intensity: tune.environment_light
                    * environment_share(&lighting.as_ref().unwrap().lighting)
                    * environment_light()
                    / mean.max(0.0001),
                ..default()
            });
    }
    if let Some(area_light) = &lighting {
        let active_lut = area_light
            .color_cube
            .clone()
            .unwrap_or_else(|| area_light.identity_lut.clone());
        let lut_strength = if area_light.color_cube.is_some() {
            lut_light().clamp(0.0, 1.0)
        } else {
            0.0
        };
        commands.entity(camera).insert((
            viewer::colorcube::ColorCube {
                lut_a: active_lut.clone(),
                lut_b: active_lut,
            },
            viewer::colorcube::ColorCubeParams::new(0.0, lut_strength),
        ));
        commands.insert_resource(RoomTransition {
            active_zone: None,
            active_sky: area_light
                .lighting
                .skyscene_room
                .as_deref()
                .map(str::to_ascii_lowercase),
            lut_blend: 1.0,
            active_rim: area_light.lighting.rim,
        });
    }
    let shadow_distance = game.menu.gameplay.shadow_distance as f32;
    let cascade_config = directional_shadow_cascades_for(
        shadow_distance,
        game.menu.gameplay.graphics.shadow_cascades(),
    );
    match &room {
        Some(room) => {
            for (slot, light) in room.lights.iter().enumerate() {
                let shadows_on = light.shadows && light.illuminance > 5.0;
                let tf = light_transform(light.toward);
                commands.spawn((
                    DirectionalLight {
                        color: light.colour,
                        illuminance: light.illuminance,
                        shadow_maps_enabled: shadows_on,
                        shadow_depth_bias: 0.02,
                        shadow_normal_bias: 1.6,
                        ..default()
                    },
                    cascade_config.clone(),
                    tf,
                    RoomLightSlot(slot),
                ));
            }
        }
        None => {
            let sun_tf = Transform::from_xyz(4.0, 10.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y);
            commands.spawn((
                DirectionalLight {
                    illuminance: tune.arena_sun * light_scale(),
                    shadow_maps_enabled: true,
                    shadow_depth_bias: 0.02,
                    shadow_normal_bias: 1.6,
                    ..default()
                },
                cascade_config,
                sun_tf,
                ArenaSun,
            ));
        }
    }
    // The lights the rooms place. Instance positions in `*.dat` are already in
    // Y-up Bevy metres (same space as placed props). Each lamp's range comes
    // from its instance scale (10-metre game units), and its turn is the
    // fixture's own: a lamp's light leaves it along its local +Z, which the
    // ship's own turns point down for 92% of them.
    if let Some(lighting) = &lighting {
        for lamp in &lighting.lamps {
            let (transform, room_lamp, swtor_source) =
                room_lamp_parts(lamp, &tune, local_lights_res.as_deref());
            // `viewer_lighting::shadow_near_lamps` adds a Bevy `SpotLight` to the
            // lamps that get a shadow map, and only to those. The map of every
            // kind of lamp looks along the lamp's own direction.
            commands.spawn((transform, Visibility::Hidden, room_lamp, swtor_source));
        }
        // Spawn dynamic `_fxLightList` point lights declared by area
        // `\engine\fxplaceable.fxp` nodes (torches, braziers, holo consoles).
        for fx_light in &lighting.fx_lights {
            // An effect light uses the world lamps' brightness scale, because
            // the client hands both to the same light object.
            let base_intensity = viewer::tune::Lighting::current().lamp_lumens
                * fx_light.intensity.max(0.0)
                * lamp_light();
            let fx_flags = viewer::swtor_lights::SwtorLocalLightSource::build_flags(
                true, true, true, true, true, true, true, true, false, false, false, false,
            );
            let fx_source = viewer::swtor_lights::SwtorLocalLightSource {
                light_type: viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI,
                color: fx_light.colour,
                intensity: fx_light.intensity.max(0.0),
                range: fx_light.range,
                half_extents: Vec3::splat(fx_light.range),
                inv_rear_falloff: 1.0,
                dir: Vec3::NEG_Y,
                proj_right: Vec3::X,
                proj_up: Vec3::Z,
                inner_angle: 0.0,
                outer_angle: 1.5,
                shadow_angle: 1.570_796_4,
                shadow_dead_zone: 0.01,
                shadow_depth_bias: 0.0,
                range_factor: 1.0,
                flags: fx_flags,
                gobo_uv_rect: [0.0; 4],
                falloff_v: -1.0,
                ramp_v: -1.0,
                room: fx_light.room.clone(),
                restrict_to_room: false,
                fade: 0.0,
                target_fade: 0.0,
            };
            commands.spawn((
                Transform::from_translation(Vec3::from(fx_light.position)),
                Visibility::Hidden,
                viewer_lighting::FxAreaLamp {
                    room: fx_light.room.clone(),
                    base_intensity,
                    fade: 0.0,
                },
                fx_source,
            ));
        }
    }
    let capsule = meshes.add(Capsule3d::new(0.35, 1.1));
    let nose = meshes.add(Cuboid::new(0.2, 0.2, 0.4));
    // `show_area` builds the player's dressed body (defaulting to Vette) once
    // the install is open; the placeholder would otherwise stand in the same place.
    // SWTOR's creator dresses its own.
    let dressed_player = area_mode
        && (creator::swtor_screen()
            || !viewer::run_env::var("OPENHERO_PLAYER").is_ok_and(|value| {
                let v = value.trim();
                v.is_empty() || v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("off")
            }));
    for u in &game.world.units {
        if area_mode && u.id != PLAYER {
            continue;
        }
        if u.id == PLAYER && dressed_player {
            continue;
        }
        let colour = if !u.hostile {
            Color::srgb(0.25, 0.45, 0.85)
        } else if u.brain.as_ref().is_some_and(|b| b.reach > 1_000) {
            Color::srgb(0.75, 0.35, 0.25) // ranged
        } else {
            Color::srgb(0.8, 0.22, 0.22) // melee
        };
        let material = materials.add(colour);
        let root = commands
            .spawn((
                Transform::default(),
                Visibility::Inherited,
                Body(u.id),
                Tint(material.clone(), colour),
            ))
            .id();
        let animated = animation
            .as_ref()
            .filter(|_| u.id == PLAYER)
            .map(|set| std::sync::Arc::new((**set).clone()));
        if let Some(set) = animated {
            attach_animated_body(&mut commands, &mut meshes, set, root, material, None);
        } else {
            commands
                .entity(root)
                .insert((Mesh3d(capsule.clone()), MeshMaterial3d(material.clone())))
                .with_children(|c| {
                    // Shows which way the body faces.
                    c.spawn((
                        Mesh3d(nose.clone()),
                        MeshMaterial3d(material),
                        Transform::from_xyz(0.0, 0.35, -0.4),
                    ));
                });
        }
    }
    if !area_mode {
        commands.spawn((
            Mesh3d(meshes.add(Torus::new(0.5, 0.62))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgb(1.0, 0.85, 0.2),
                unlit: true,
                ..default()
            })),
            Transform::default(),
            Visibility::Hidden,
            TargetMarker,
        ));
    }
}

/// The light levels a room's profile is turned into are in
/// `data/tuning/lighting.txt` (`viewer::tune::Lighting`), so they can be
/// changed while the viewer runs.
use viewer::tune::{Lighting, Tuned};

/// Texture swaps for the current upscale mode, keyed by the texture to
/// replace.
#[allow(dead_code)]
pub(crate) type TextureSwaps = std::collections::HashMap<AssetId<Image>, Handle<Image>>;

#[allow(dead_code)]
pub(crate) fn wants_swap(mat: &StandardMaterial, swaps: &TextureSwaps) -> bool {
    [&mat.base_color_texture, &mat.normal_map_texture]
        .into_iter()
        .any(|tex| tex.as_ref().is_some_and(|h| swaps.contains_key(&h.id())))
}

#[allow(dead_code)]
pub(crate) fn swap_textures(mat: &mut StandardMaterial, swaps: &TextureSwaps) {
    for tex in [&mut mat.base_color_texture, &mut mat.normal_map_texture] {
        if let Some(h) = tex
            && let Some(to) = swaps.get(&h.id())
        {
            *h = to.clone();
        }
    }
}

/// Changes only the assets that `differs` picks and returns how many.
/// `Assets::iter_mut` would flag every asset as modified, so the render
/// world re-prepares all of them and the collection reads as changed again
/// next frame.
#[allow(dead_code)]
pub(crate) fn set_where<A: Asset>(
    assets: &mut ResMut<Assets<A>>,
    differs: impl Fn(&A) -> bool,
    mut apply: impl FnMut(&mut A),
) -> usize {
    let ids: Vec<AssetId<A>> = assets
        .iter()
        .filter(|(_, a)| differs(a))
        .map(|(id, _)| id)
        .collect();
    for &id in &ids {
        if let Some(mut a) = assets.get_mut(id) {
            apply(&mut a);
        }
    }
    ids.len()
}

/// Updates skin normal strength across character materials.
pub(crate) fn sync_character_texture_options(
    game: Res<Game>,
    mut skin_normal_strength: ResMut<viewer::skin::SkinNormalStrength>,
) {
    let desired_skin_normal = game.menu.subtitle.skin_normal_strength_value();
    if (skin_normal_strength.0 - desired_skin_normal).abs() > f32::EPSILON {
        skin_normal_strength.0 = desired_skin_normal;
    }
}

/// Tells the room lighting where to judge the active room from this frame.
/// During normal gameplay it uses the player's position (matching the game's
/// follow-camera target). During cutscenes and conversations it uses the
/// active cutscene camera's position (`shot.eye`, or `MainCamera`), matching
/// the game's active-room selection when the stage camera has no follow target.
pub(crate) fn light_focus(
    game: Res<Game>,
    cutscene: Res<CutsceneState>,
    creating: Option<Res<creator::CreatorScreen>>,
    camera: Query<&Transform, With<MainCamera>>,
    (mut focus, mut room): (ResMut<LightFocus>, ResMut<viewer_lighting::LightRoom>),
    mut studio: ResMut<viewer_lighting::StudioLighting>,
    mut cinematic: ResMut<viewer_lighting::CinematicLighting>,
) {
    // The creator's stage: where the character stands on it, or where it is
    // filmed from with no one on it.
    let on_stage = creating.as_deref().and_then(|s| {
        s.stand
            .or(s.shot.map(|(t, _)| t.translation))
            .filter(|_| s.shot.is_some() && crate::ccs::stage_in_place())
    });
    // A stage in the front end is lit by its room, which has lamps for the
    // character as the class rooms have. Elsewhere the studio lights them.
    studio.active = creating.is_some() && on_stage.is_none();
    if let Some(screen) = creating.as_deref() {
        studio.facing = screen.yaw;
    }
    // SWTOR's creator films from its stage marks with its own lighting.
    studio.css = creating
        .as_deref()
        .and_then(|s| s.shot)
        .map(|(t, _)| t.forward().as_vec3());
    let cutscene_shot_eye = game
        .talk
        .as_ref()
        .and_then(|t| t.director.as_ref())
        .and_then(|d| d.shot)
        .map(|s| Vec3::from(s.eye));
    let in_cutscene = cutscene.player_pose.is_some() || cutscene_shot_eye.is_some();
    // The cutscene light rig at its defaults, with the scene's own lighting
    // actions on top (`Set CSS Enabled`, `Adjust Auto Lighting`, `Enable
    // Auto Lighting`). Directions are degrees relative to the camera, as the
    // rig's own are.
    {
        let base = viewer_lighting::CinematicLighting::default();
        let scene = cutscene.lighting;
        let mut rig = viewer_lighting::CinematicLighting {
            active: in_cutscene && creating.is_none(),
            ..base
        };
        if let Some(([h, v], intensity)) = scene.auto_adjust {
            rig.cine_light_horizontal_deg = h;
            rig.cine_light_vertical_deg = v;
            rig.directional_intensity = intensity;
        }
        if scene.auto_off {
            rig.shadow_flags.force_use_directional_off = true;
        }
        if scene.css {
            if let Some([h, v]) = scene.key_direction {
                rig.key_horizontal_deg = h;
                rig.key_vertical_deg = v;
            }
            if let Some(c) = scene.key_color {
                rig.key_color = c;
            }
            if let Some([h, v]) = scene.ambient_direction {
                rig.ambient_horizontal_deg = h;
                rig.ambient_vertical_deg = v;
            }
            if let Some(c) = scene.ambient_color {
                rig.ambient_color = c;
            }
            if let Some(i) = scene.environment_intensity {
                rig.directional_intensity = i;
            }
        }
        if *cinematic != rig {
            *cinematic = rig;
        }
    }
    let player_pos = cutscene
        .player_pose
        .map(|pose| Vec3::from(pose.position))
        .or_else(|| {
            game.world
                .units
                .iter()
                .find(|u| u.id == PLAYER)
                .map(|player| viewer::to_bevy(player.position))
        });
    room.0 = creating
        .is_none()
        .then(crate::charselect::shown_room)
        .flatten();
    let active_pos = if let Some(at) = on_stage {
        Some(at)
    } else if in_cutscene {
        cutscene_shot_eye
            .or_else(|| camera.single().ok().map(|tf| tf.translation))
            .or(player_pos)
    } else {
        player_pos
    };
    focus.0 = active_pos.map(|pos| (pos, in_cutscene));
}

/// The plain materials that the meshes in the scene wear.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct WornMaterials<'w, 's> {
    meshes: Query<'w, 's, &'static MeshMaterial3d<StandardMaterial>>,
    /// A mesh that is new, or that was given another material.
    changed: Query<'w, 's, (), Changed<MeshMaterial3d<StandardMaterial>>>,
    removed: RemovedComponents<'w, 's, MeshMaterial3d<StandardMaterial>>,
    /// `None` until they are gathered, and after a frame that did not look.
    worn: Local<'s, Option<std::collections::HashSet<AssetId<StandardMaterial>>>>,
}

impl WornMaterials<'_, '_> {
    /// For a frame that does not need them. What changes in it goes unseen, so
    /// the next call to [`Self::current`] gathers them all again.
    fn skip(&mut self) {
        *self.worn = None;
    }

    /// The materials worn now. They are gathered again only when a mesh came,
    /// went or was given another material.
    fn current(&mut self) -> &std::collections::HashSet<AssetId<StandardMaterial>> {
        let removed = self.removed.read().count() > 0;
        if removed || !self.changed.is_empty() {
            *self.worn = None;
        }
        self.worn
            .get_or_insert_with(|| self.meshes.iter().map(|m| m.0.id()).collect())
    }
}

/// Scrolls `uv_transform` on active, un-upgraded `AnimatedUV`
/// `StandardMaterial`s. The `AnimatedUV` shader turns the materials that
/// rotate, which all have a second texture and are upgraded to it.
pub(crate) fn animate_materials(
    time: Res<Time>,
    area: Option<Res<AreaMaterials>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut worn: WornMaterials,
) {
    let Some(area) = area.filter(|area| !area.library.animated.is_empty()) else {
        worn.skip();
        return;
    };
    let worn = worn.current();
    let elapsed = time.elapsed_secs();
    for anim in &area.library.animated {
        if anim.scroll.length_squared() <= 1e-10 {
            continue;
        }
        if !worn.contains(&anim.handle.id()) {
            continue;
        }
        let offset = Vec2::new(
            (anim.scroll.x * elapsed).fract(),
            (anim.scroll.y * elapsed).fract(),
        );
        let scale = bevy::math::Affine2::from_scale(anim.scale);
        let translate = bevy::math::Affine2::from_translation(offset);
        let next_transform = translate * scale;
        if let Some(existing) = materials.get(&anim.handle)
            && existing.uv_transform == next_transform
        {
            continue;
        }
        if let Some(mut mat) = materials.get_mut(&anim.handle) {
            mat.uv_transform = next_transform;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the last frame found, and whether it is to look at all.
    #[derive(Resource, Default)]
    struct Found {
        skip: bool,
        worn: std::collections::HashSet<AssetId<StandardMaterial>>,
    }

    fn find_worn(mut worn: WornMaterials, mut found: ResMut<Found>) {
        if found.skip {
            worn.skip();
        } else {
            found.worn = worn.current().clone();
        }
    }

    #[test]
    fn the_worn_materials_follow_every_change_of_the_meshes() {
        let mut app = App::new();
        app.init_resource::<Found>().add_systems(Update, find_worn);
        let mut materials = Assets::<StandardMaterial>::default();
        let [grey, own, late] = [(); 3].map(|()| materials.add(StandardMaterial::default()));
        let worn = |app: &mut App| {
            app.update();
            app.world().resource::<Found>().worn.clone()
        };
        let of = |handles: &[&Handle<StandardMaterial>]| {
            handles
                .iter()
                .map(|h| h.id())
                .collect::<std::collections::HashSet<_>>()
        };
        let prop = app.world_mut().spawn(MeshMaterial3d(grey.clone())).id();
        assert_eq!(worn(&mut app), of(&[&grey]));
        assert_eq!(worn(&mut app), of(&[&grey]));

        // A prop waits in grey and then gets its own material.
        app.world_mut()
            .entity_mut(prop)
            .insert(MeshMaterial3d(own.clone()));
        assert_eq!(worn(&mut app), of(&[&own]));
        app.world_mut()
            .entity_mut(prop)
            .get_mut::<MeshMaterial3d<StandardMaterial>>()
            .unwrap()
            .0 = grey.clone();
        assert_eq!(worn(&mut app), of(&[&grey]));

        // A mesh that came while nobody looked is found afterwards.
        app.world_mut().resource_mut::<Found>().skip = true;
        app.world_mut().spawn(MeshMaterial3d(late.clone()));
        app.update();
        app.update();
        app.world_mut().resource_mut::<Found>().skip = false;
        assert_eq!(worn(&mut app), of(&[&grey, &late]));

        app.world_mut().despawn(prop);
        assert_eq!(worn(&mut app), of(&[&late]));
    }

    #[test]
    fn trace_three_live_rooms_with_omni_spot_projected_and_flag_masks() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping live 3-room lamp trace: no SWTOR install found");
            return;
        };
        let Ok(install) = tor_vfs::Install::open(&root) else {
            eprintln!("skipping live 3-room lamp trace: failed to open SWTOR install");
            return;
        };
        // Representative live rooms across Coruscant, Dromund Kaas, and Nar Shaddaa
        // covering Omni, Spot (including `lightBox` gobo projection), Directional,
        // `DoCharacters = false`, and `DoSpecular = false` `.lit` lamps.
        let targets: &[(&str, &str)] = &[
            ("4611686019047870293", "area_jedi_temple_destroyed_atrium"), // Coruscant: Omni + Spot + Directional + DoCharacters=false
            ("4611686019618382666", "dro_citadel_mandalorian_wing_arena"), // Dromund Kaas: 31 Omni + 8 DoCharacters=false
            ("4611686027681070173", "_Design_Numbers"), // Nar Shaddaa: Omni + 3 DoCharacters=false + 3 DoSpecular=false
            ("4611686027681070173", "hub3_red_floor1_torture_foyer"), // Nar Shaddaa: Omni + 4 Spot (`lightBox` gobo)
            ("4611686027681070173", "area_promenade_REBUILD"), // Nar Shaddaa: 43 Omni + 2 Spot + DoCharacters=false
        ];
        let mut parsed_cache: std::collections::HashMap<&str, swtor_world::areas::ParsedArea> =
            std::collections::HashMap::new();
        let mut traced_rooms = 0usize;
        let mut saw_omni = false;
        let mut saw_spot = false;
        let mut saw_no_chars = false;
        let mut saw_no_spec = false;
        let mut saw_gobo = false;
        let mut saw_falloff = false;
        let mut saw_ramp = false;

        for &(area_id, target_room) in targets {
            let parsed = parsed_cache.entry(area_id).or_insert_with(|| {
                swtor_world::areas::ParsedArea::read(&install, area_id).unwrap()
            });
            let r_lamps: Vec<_> = swtor_world::lighting::lamps_from(parsed)
                .into_iter()
                .filter(|l| l.room.eq_ignore_ascii_case(target_room))
                .collect();
            assert!(
                !r_lamps.is_empty(),
                "expected lamps in {area_id}/{target_room}"
            );

            let n_omni = r_lamps
                .iter()
                .filter(|l| l.light_type == swtor_world::lighting::LightType::Omni)
                .count();
            let n_spot = r_lamps
                .iter()
                .filter(|l| l.light_type == swtor_world::lighting::LightType::Spot)
                .count();
            let n_dir = r_lamps
                .iter()
                .filter(|l| l.light_type == swtor_world::lighting::LightType::Directional)
                .count();
            let n_no_chars = r_lamps.iter().filter(|l| !l.do_characters).count();
            let n_no_spec = r_lamps.iter().filter(|l| !l.do_specular).count();

            // Pack every lamp's gobo, falloff, and per-light ramp through the compiled pipeline.
            let mut gobos = Vec::new();
            let mut falloffs = Vec::new();
            let mut ramps = Vec::new();
            let mut seen_g = std::collections::HashSet::new();
            let mut seen_f = std::collections::HashSet::new();
            let mut seen_r = std::collections::HashSet::new();
            for l in &r_lamps {
                if let Some(n) = l.lens.as_deref()
                    && seen_g.insert(n.to_ascii_lowercase())
                    && let Ok((w, h, rgba)) = swtor_world::lighting::light_texture_rgba(&install, n)
                {
                    gobos.push((n.to_string(), w, h, rgba));
                }
                if let Some(n) = l.falloff.as_deref()
                    && seen_f.insert(n.to_ascii_lowercase())
                    && let Ok(c) = swtor_world::lighting::falloff_1d(&install, n)
                {
                    falloffs.push((n.to_string(), c));
                }
                if let Some(n) = l.profile.as_deref()
                    && seen_r.insert(n.to_ascii_lowercase())
                    && let Ok([s, lit]) = swtor_world::lighting::ramp_2d(&install, n)
                {
                    ramps.push((n.to_string(), s, lit));
                }
            }
            let (_g_img, gobo_rects) = viewer::swtor_lights::pack_gobo_atlas(&gobos);
            let (_fr_img, f_rows, r_rows, fr_h) =
                viewer::swtor_lights::pack_falloff_ramp_atlas(&falloffs, &ramps);

            let mut gpu_batch = Vec::with_capacity(r_lamps.len());
            for l in &r_lamps {
                let rot = viewer::model::placement_rotation(l.rotation);
                let (dir, right, up) =
                    viewer::swtor_lights::SwtorLocalLightSource::projection_basis(rot);
                let gobo_rect = l
                    .lens
                    .as_deref()
                    .and_then(|n| gobo_rects.get(&n.to_ascii_lowercase()).copied())
                    .unwrap_or([0.0; 4]);
                let falloff_v = l
                    .falloff
                    .as_deref()
                    .and_then(|n| f_rows.get(&n.to_ascii_lowercase()).copied())
                    .unwrap_or(-1.0);
                let ramp_v = l
                    .profile
                    .as_deref()
                    .and_then(|n| r_rows.get(&n.to_ascii_lowercase()).copied())
                    .unwrap_or(-1.0);
                let lt = match l.light_type {
                    swtor_world::lighting::LightType::Directional => {
                        viewer::swtor_lights::SWTOR_LIGHT_TYPE_DIRECTIONAL
                    }
                    swtor_world::lighting::LightType::Omni => {
                        viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI
                    }
                    swtor_world::lighting::LightType::Projected => {
                        viewer::swtor_lights::SWTOR_LIGHT_TYPE_PROJECTED
                    }
                    _ => viewer::swtor_lights::SWTOR_LIGHT_TYPE_SPOT,
                };
                let flags = viewer::swtor_lights::SwtorLocalLightSource::build_flags(
                    l.do_characters,
                    l.do_specular,
                    l.do_bump,
                    l.reflect,
                    l.do_heightmaps,
                    l.do_granny,
                    l.do_speed_tree,
                    l.do_water,
                    l.casts_shadows,
                    gobo_rect[2] > 0.0,
                    falloff_v >= 0.0,
                    ramp_v >= 0.0,
                );
                let src = viewer::swtor_lights::SwtorLocalLightSource {
                    light_type: lt,
                    color: l.colour,
                    intensity: l.intensity,
                    range: l.range,
                    half_extents: Vec3::from(l.half_extents),
                    inv_rear_falloff: if l.light_type == swtor_world::lighting::LightType::Omni {
                        1.0 / (1.0 - l.source_offset).max(0.01)
                    } else {
                        1.0
                    },
                    dir,
                    proj_right: right,
                    proj_up: up,
                    inner_angle: l.inner_angle.unwrap_or(0.35),
                    outer_angle: l.outer_angle.unwrap_or(0.9),
                    shadow_angle: lamp_shadow_angle_or_default(l),
                    shadow_dead_zone: l.shadow_dead_zone,
                    shadow_depth_bias: l.shadow_depth_bias_modifier,
                    range_factor: l.range_factor,
                    flags,
                    gobo_uv_rect: gobo_rect,
                    falloff_v,
                    ramp_v,
                    room: l.room.to_ascii_lowercase(),
                    restrict_to_room: l.restrict_to_room,
                    fade: 1.0,
                    target_fade: 1.0,
                };
                let gpu = src.to_gpu(Vec3::from(l.position), 1.0, l.casts_shadows, fr_h);
                assert_eq!(
                    (gpu.meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_CHARACTERS) != 0,
                    l.do_characters
                );
                assert_eq!(
                    (gpu.meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_SPECULAR) != 0,
                    l.do_specular
                );
                assert_eq!(
                    (gpu.meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_BUMP) != 0,
                    l.do_bump
                );
                assert_eq!(
                    (gpu.meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_REFLECT) != 0,
                    l.reflect
                );
                gpu_batch.push(gpu);
            }
            assert_eq!(gpu_batch.len(), r_lamps.len());
            saw_omni |= n_omni > 0;
            saw_spot |= n_spot > 0;
            saw_no_chars |= n_no_chars > 0;
            saw_no_spec |= n_no_spec > 0;
            saw_gobo |= !gobo_rects.is_empty();
            saw_falloff |= !f_rows.is_empty();
            saw_ramp |= !r_rows.is_empty();
            traced_rooms += 1;
            eprintln!(
                "TRACE room={area_id}/{target_room}: total={} omni={n_omni} spot={n_spot} dir={n_dir} do_chars_false={n_no_chars} do_spec_false={n_no_spec} gobos={} falloffs={} ramps={}",
                r_lamps.len(),
                gobo_rects.len(),
                f_rows.len(),
                r_rows.len()
            );
        }

        // Also trace a `LightType::Projected` (`4`) lamp with a real `lightBox` gobo
        // through the exact same GPU encoding pipeline (retail `.dat` rooms across
        // all 282 areas contain 0 `LightType = 4` entries, using `Spot` + `lightBox`
        // instead, while the engine enum still supports `Projected = 4`).
        let (dir, right, up) = viewer::swtor_lights::SwtorLocalLightSource::projection_basis(
            viewer::model::placement_rotation([45.0, 0.0, 0.0]),
        );
        let proj_src = viewer::swtor_lights::SwtorLocalLightSource {
            light_type: viewer::swtor_lights::SWTOR_LIGHT_TYPE_PROJECTED,
            color: [0.9, 0.85, 0.7],
            intensity: 1.5,
            range: 20.0,
            half_extents: Vec3::splat(20.0),
            inv_rear_falloff: 1.0,
            dir,
            proj_right: right,
            proj_up: up,
            inner_angle: 0.4,
            outer_angle: 0.8,
            shadow_angle: 1.2,
            shadow_dead_zone: 0.25,
            shadow_depth_bias: 0.0,
            range_factor: 1.0,
            flags: viewer::swtor_lights::SwtorLocalLightSource::build_flags(
                false, false, true, true, true, true, true, true, true, true, true, true,
            ),
            gobo_uv_rect: [0.01, 0.01, 0.48, 0.48],
            falloff_v: 0.125,
            ramp_v: 0.375,
            room: "hub3_red_floor1_torture_foyer".into(),
            restrict_to_room: true,
            fade: 1.0,
            target_fade: 1.0,
        };
        let proj_gpu = proj_src.to_gpu(Vec3::new(1.0, 2.0, 3.0), 1.0, true, 8);
        assert_eq!(
            proj_gpu.meta.x,
            viewer::swtor_lights::SWTOR_LIGHT_TYPE_PROJECTED
        );
        assert!((proj_gpu.proj_right_cos_inner.xyz().length() - 1.0).abs() < 1e-4);
        assert!((proj_gpu.proj_up_tan_outer.xyz().length() - 1.0).abs() < 1e-4);
        assert_eq!(
            proj_gpu.meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_CHARACTERS,
            0
        );
        assert_eq!(
            proj_gpu.meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_SPECULAR,
            0
        );

        assert!(traced_rooms >= 3);
        assert!(saw_omni, "expected at least one Omni lamp");
        assert!(saw_spot, "expected at least one Spot lamp");
        assert!(
            saw_no_chars,
            "expected at least one DoCharacters=false lamp"
        );
        assert!(saw_no_spec, "expected at least one DoSpecular=false lamp");
        assert!(saw_gobo, "expected packed gobo atlas entries");
        assert!(saw_falloff, "expected packed falloff atlas entries");
        assert!(saw_ramp, "expected packed per-light ramp atlas entries");
    }

    #[test]
    fn clip_space_fog_distance_matches_forward_z_and_screen_edges() {
        let near = 0.1f32;
        let far = 10_000.0f32;
        let proj = Mat4::perspective_rh(60.0f32.to_radians(), 16.0 / 9.0, far, near);

        // Screen center at 100 m should match forward-Z clip depth (~99.901), not reverse-Z (~0.1).
        let center_100 = viewer::uber::swtor_clip_fog_distance(proj, Vec3::new(0.0, 0.0, -100.0));
        let expected_fwd_z = (100.0 - near) * far / (far - near);
        assert!(
            (center_100 - expected_fwd_z).abs() < 1e-3,
            "expected forward-Z clip fog distance ~{expected_fwd_z}, got {center_100}"
        );

        // Near plane at screen center should have ~0 clip-space fog distance.
        let at_near = viewer::uber::swtor_clip_fog_distance(proj, Vec3::new(0.0, 0.0, -near));
        assert!(
            at_near.abs() < 1e-3,
            "expected ~0 at near plane, got {at_near}"
        );

        // Off-center world point at the same view depth has larger clip-space distance.
        let edge_100 = viewer::uber::swtor_clip_fog_distance(proj, Vec3::new(50.0, 0.0, -100.0));
        assert!(
            edge_100 > center_100 + 10.0,
            "expected off-center clip fog distance ({edge_100}) > center ({center_100})"
        );
    }

    #[test]
    fn default_color_grading_has_neutral_post_saturation() {
        let grading = default_color_grading();
        assert!(
            (grading.global.post_saturation - 1.0).abs() < 1e-6,
            "expected post_saturation == 1.0 without double-saturation, got {}",
            grading.global.post_saturation
        );
    }

    #[test]
    fn lamp_half_extents_and_omni_rear_falloff_pack_cleanly() {
        use fmt_swtor::area::{Instance, POSITION, Prop, SCALE};
        use swtor_world::lighting::{
            LAMP_LIGHT_TYPE, LAMP_RANGE, LAMP_SOURCE_OFFSET, LIGHT_ASSET, Lamp,
        };

        // 1. Both SCALE and LAMP_RANGE present: per-axis |scale| * range * 10.0.
        let both = Instance {
            id: 1,
            asset: 1,
            props: vec![
                (POSITION, Prop::Vec3([1.0, 2.0, 3.0])),
                (SCALE, Prop::Vec3([0.5, 0.25, 0.8])),
                (LAMP_RANGE, Prop::Str("2.0".into())),
                (LAMP_LIGHT_TYPE, Prop::Str("OMNI".into())),
                (LAMP_SOURCE_OFFSET, Prop::Word(0.8f32.to_le_bytes())),
            ],
        };
        let lamp = Lamp::of("bridge", LIGHT_ASSET, &both).unwrap();
        assert!((lamp.half_extents[0] - 10.0).abs() < 1e-4);
        assert!((lamp.half_extents[1] - 5.0).abs() < 1e-4);
        assert!((lamp.half_extents[2] - 16.0).abs() < 1e-4);
        assert!((lamp.range - 16.0).abs() < 1e-4);
        assert!((lamp.source_offset - 0.8).abs() < 1e-5);

        // 2. Only SCALE present: LAMP_RANGE defaults to 1.0.
        let scale_only = Instance {
            id: 2,
            asset: 1,
            props: vec![
                (POSITION, Prop::Vec3([0.0; 3])),
                (SCALE, Prop::Vec3([0.6, 0.15, 0.4])),
            ],
        };
        let lamp2 = Lamp::of("bridge", LIGHT_ASSET, &scale_only).unwrap();
        assert!((lamp2.half_extents[0] - 6.0).abs() < 1e-4);
        assert!((lamp2.half_extents[1] - 1.5).abs() < 1e-4);
        assert!((lamp2.half_extents[2] - 4.0).abs() < 1e-4);
        assert!((lamp2.range - 6.0).abs() < 1e-4);

        // 3. Zero scale falls back cleanly to LAMP_RANGE or DEFAULT_LAMP_RANGE.
        let zero_scale = Instance {
            id: 3,
            asset: 1,
            props: vec![
                (POSITION, Prop::Vec3([0.0; 3])),
                (SCALE, Prop::Vec3([0.0, 0.0, 0.0])),
                (LAMP_RANGE, Prop::Str("1.5".into())),
            ],
        };
        let lamp3 = Lamp::of("bridge", LIGHT_ASSET, &zero_scale).unwrap();
        assert!((lamp3.half_extents[0] - 15.0).abs() < 1e-4);
        assert!((lamp3.half_extents[1] - 15.0).abs() < 1e-4);
        assert!((lamp3.half_extents[2] - 15.0).abs() < 1e-4);

        // 4. The basis is the lamp's own +Z, +X and +Y.
        let (dir, right, up) =
            viewer::swtor_lights::SwtorLocalLightSource::projection_basis(Quat::IDENTITY);
        assert!((dir - Vec3::Z).length() < 1e-5);
        assert!((right - Vec3::X).length() < 1e-5);
        assert!((up - Vec3::Y).length() < 1e-5);
        assert!(dir.dot(right).abs() < 1e-5);
        assert!(dir.dot(up).abs() < 1e-5);
        assert!(right.dot(up).abs() < 1e-5);
    }

    #[test]
    fn trace_jedi_ship_lamps_and_falloff_curves() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let Ok(install) = tor_vfs::Install::open(&root) else {
            return;
        };
        let parsed = swtor_world::areas::ParsedArea::read(&install, "4611686051284476033").unwrap();
        let ship_lamps = swtor_world::lighting::lamps_from(&parsed);
        assert_eq!(ship_lamps.len(), 121);
        let non_uniform = ship_lamps
            .iter()
            .filter(|l| {
                let min_e = l.half_extents[0]
                    .min(l.half_extents[1])
                    .min(l.half_extents[2]);
                let max_e = l.half_extents[0]
                    .max(l.half_extents[1])
                    .max(l.half_extents[2]);
                max_e - min_e > 0.5
            })
            .count();
        let with_offset = ship_lamps
            .iter()
            .filter(|l| l.source_offset.abs() > 0.01)
            .count();
        let dir_down = ship_lamps
            .iter()
            .filter(|l| {
                let rot = viewer::model::placement_rotation(l.rotation);
                let (dir, _, _) =
                    viewer::swtor_lights::SwtorLocalLightSource::projection_basis(rot);
                dir.y < -0.5
            })
            .count();
        let directional_count = ship_lamps
            .iter()
            .filter(|l| l.light_type == swtor_world::lighting::LightType::Directional)
            .count();
        let spot_count = ship_lamps
            .iter()
            .filter(|l| l.light_type == swtor_world::lighting::LightType::Spot)
            .count();
        eprintln!(
            "JEDI SHIP: total={} non_uniform_boxes={non_uniform} with_source_offset={with_offset} dir_down={dir_down} directional={directional_count} spot={spot_count}",
            ship_lamps.len()
        );
        assert!(
            dir_down > 100,
            "expected majority of ship lamps to point downward"
        );
        assert_eq!(
            directional_count, 1,
            "expected 1 directional box lamp on Jedi ship"
        );
        assert_eq!(
            spot_count, 3,
            "expected 3 non-uniform spot lamps on Jedi ship"
        );
        assert!(
            non_uniform > 0,
            "expected non-uniform light box extents on the Jedi ship"
        );

        let mut seen = std::collections::BTreeSet::new();
        for l in &ship_lamps {
            if let Some(f) = l.falloff.as_deref() {
                seen.insert(f.to_ascii_lowercase());
            }
        }
        for extra in ["art/lights/falloff_spotlight", "art/lights/lightBox"] {
            seen.insert(extra.to_ascii_lowercase());
        }
        for name in &seen {
            if let Ok(curve) = swtor_world::lighting::falloff_1d(&install, name) {
                let n = curve.len();
                eprintln!(
                    "FALLOFF {name} (len={n}): u=0.0 -> {:.3}, u=0.125 -> {:.3}, u=0.25 -> {:.3}, u=0.5 -> {:.3}, u=0.75 -> {:.3}, u=1.0 -> {:.3}",
                    curve[0][0],
                    curve[n / 8][0],
                    curve[n / 4][0],
                    curve[n / 2][0],
                    curve[(3 * n) / 4][0],
                    curve[n - 1][0],
                );
            }
        }
    }

    #[test]
    fn directional_shadow_cascades_defaults_to_four_cascades_and_tight_near_bound() {
        if std::env::var_os("OPENHERO_SHADOW_CASCADES").is_some() {
            return;
        }
        for distance in [40.0f32, 80.0, 140.0, 200.0, 260.0, 380.0, 500.0] {
            let config = directional_shadow_cascades(distance);
            assert_eq!(config.bounds.len(), 4);
            assert!((config.overlap_proportion - 0.1).abs() < 1e-6);
            assert!(
                (8.0..=16.0).contains(&config.bounds[0]),
                "expected first_cascade_far_bound in 8.0..=16.0 for distance {distance}, got {}",
                config.bounds[0]
            );
            assert!((*config.bounds.last().unwrap() - distance).abs() < 1e-4);
        }
        // The longest distance splits where the game's four cascades do.
        let long = directional_shadow_cascades(500.0);
        assert_eq!(long.bounds, [8.0, 32.0, 130.0, 500.0]);

        let low = directional_shadow_cascades_for(140.0, 3);
        assert_eq!(low.bounds.len(), 3);
        assert!((low.overlap_proportion - 0.1).abs() < 1e-6);
    }

    #[test]
    fn depth_of_field_keeps_the_depth_prepass_on_at_the_lowest_quality() {
        use bevy::core_pipeline::prepass::DepthPrepass;
        use viewer::swtor_dof::SwtorDepthOfField;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let mut game = crate::config::new_game(false);
        game.menu.gameplay.set_shadow_quality(0); // Low
        game.menu.gameplay.graphics.ambient_occlusion = false;
        game.menu.gameplay.graphics.upscaler = 0;
        app.insert_resource(game);
        app.insert_resource(bevy::light::DirectionalLightShadowMap { size: 2048 });
        app.insert_resource(viewer_lighting::LampShadowLimit(None));
        app.add_systems(Update, sync_shadow_settings);
        let camera = app.world_mut().spawn(MainCamera).id();
        app.update();
        assert!(app.world().get::<DepthPrepass>(camera).is_none());

        let focus = swtor_prep::camera::Focus::new(0.1, 1.0, 0.2, 0.5);
        app.world_mut()
            .entity_mut(camera)
            .insert(SwtorDepthOfField(focus));
        app.update();
        assert!(app.world().get::<DepthPrepass>(camera).is_some());

        app.world_mut()
            .entity_mut(camera)
            .remove::<SwtorDepthOfField>();
        app.update();
        assert!(app.world().get::<DepthPrepass>(camera).is_none());
    }

    #[test]
    fn shoreline_foam_turns_on_the_depth_prepass_at_the_lowest_quality() {
        use bevy::core_pipeline::prepass::DepthPrepass;
        use viewer::water::ShorelineFoam;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let mut game = crate::config::new_game(false);
        game.menu.gameplay.set_shadow_quality(0); // Low
        game.menu.gameplay.graphics.ambient_occlusion = false;
        game.menu.gameplay.graphics.upscaler = 0;
        app.insert_resource(game);
        app.init_resource::<ShorelineFoam>();
        app.add_systems(Update, sync_shadow_settings);
        let camera = app.world_mut().spawn(MainCamera).id();
        for on in [false, true, false] {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.menu.gameplay.graphics.shoreline_foam = on;
            app.update();
            assert_eq!(app.world().get::<DepthPrepass>(camera).is_some(), on);
            assert_eq!(app.world().resource::<ShorelineFoam>().0, on);
        }
    }

    #[test]
    fn sync_shadow_settings_applies_presets_at_runtime() {
        if std::env::var_os("OPENHERO_SHADOW_CASCADES").is_some() {
            return;
        }
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        let mut game = crate::config::new_game(false);
        game.menu.gameplay.shadow_distance = 140;
        game.menu.gameplay.set_shadow_quality(0); // Low
        app.insert_resource(game);
        app.insert_resource(bevy::light::DirectionalLightShadowMap { size: 2048 });
        app.insert_resource(bevy::pbr::SpotLightShadowMap { size: 512 });
        app.insert_resource(viewer_lighting::LampShadowLimit(None));
        app.add_systems(Update, sync_shadow_settings);

        let sun = app
            .world_mut()
            .spawn((
                DirectionalLight::default(),
                directional_shadow_cascades(140.0),
            ))
            .id();

        app.update();
        assert_eq!(
            app.world()
                .resource::<bevy::light::DirectionalLightShadowMap>()
                .size,
            1024
        );
        assert_eq!(
            app.world().resource::<bevy::pbr::SpotLightShadowMap>().size,
            2048
        );
        assert_eq!(
            app.world().resource::<viewer_lighting::LampShadowLimit>().0,
            Some(0)
        );
        assert_eq!(
            app.world()
                .get::<bevy::light::CascadeShadowConfig>(sun)
                .unwrap()
                .bounds
                .len(),
            3
        );

        app.world_mut()
            .resource_mut::<Game>()
            .menu
            .gameplay
            .set_shadow_quality(1); // Medium
        app.update();
        assert_eq!(
            app.world()
                .resource::<bevy::light::DirectionalLightShadowMap>()
                .size,
            1024
        );
        assert_eq!(
            app.world().resource::<bevy::pbr::SpotLightShadowMap>().size,
            2048
        );
        assert_eq!(
            app.world().resource::<viewer_lighting::LampShadowLimit>().0,
            Some(viewer_lighting::EVERY_LAMP)
        );
        assert_eq!(
            app.world()
                .get::<bevy::light::CascadeShadowConfig>(sun)
                .unwrap()
                .bounds
                .len(),
            4
        );

        app.world_mut()
            .resource_mut::<Game>()
            .menu
            .gameplay
            .set_shadow_quality(2); // High
        app.update();
        assert_eq!(
            app.world()
                .resource::<bevy::light::DirectionalLightShadowMap>()
                .size,
            2048
        );
        assert_eq!(
            app.world().resource::<bevy::pbr::SpotLightShadowMap>().size,
            4096
        );
        assert_eq!(
            app.world().resource::<viewer_lighting::LampShadowLimit>().0,
            Some(viewer_lighting::EVERY_LAMP)
        );
        assert_eq!(
            app.world()
                .get::<bevy::light::CascadeShadowConfig>(sun)
                .unwrap()
                .bounds
                .len(),
            4
        );

        // Switching back to Low and spawning a new DirectionalLight updates the new light too.
        app.world_mut()
            .resource_mut::<Game>()
            .menu
            .gameplay
            .set_shadow_quality(0);
        let second_sun = app
            .world_mut()
            .spawn((
                DirectionalLight::default(),
                directional_shadow_cascades(140.0),
            ))
            .id();
        app.update();
        assert_eq!(
            app.world()
                .get::<bevy::light::CascadeShadowConfig>(second_sun)
                .unwrap()
                .bounds
                .len(),
            3
        );
    }
}
