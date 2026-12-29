use std::collections::HashMap;

use bevy::prelude::*;
use swtor_world::lighting::{Lighting as SwtorLighting, Profile, RoomZone};
use viewer::MainCamera;
use viewer::swtor_lights::{
    SWTOR_LIGHT_FLAG_DO_GRANNY, SWTOR_LIGHT_TYPE_OMNI, SWTOR_LIGHT_TYPE_SPOT, SwtorLocalLightSource,
};
use viewer::tune::{Lighting, Tunable, TuningPlugin};
use viewer_lighting::{
    AreaLighting, EVERY_LAMP, LampShadowLimit, LightFocus, LoadedZone, RoomLamp, RoomLightSlot,
    RoomTransition, can_reach_outdoor_room, lamp_shadow_count_with_limit, room_light,
    shadow_near_lamps, update_room_lighting,
};

fn test_lighting(outdoor: bool, shadows: bool, polar: f32) -> SwtorLighting {
    let profile = Profile::read(
        if outdoor {
            "outdoorAcceptance"
        } else {
            "indoorAcceptance"
        },
        &format!(
            "~0|4|10|is_outdoor|{}|24|cast_directional_shadows|{}|18|static_light_model|8|textured|11|light_polar|3|{polar}|",
            if outdoor { "4|true" } else { "5|false" },
            if shadows { "4|true" } else { "5|false" },
        ),
    )
    .expect("valid test profile");
    SwtorLighting::of(&profile)
}

fn test_zone(room: &str, min: [f32; 3], max: [f32; 3], lighting: SwtorLighting) -> LoadedZone {
    LoadedZone {
        zone: RoomZone {
            room: room.to_string(),
            min,
            max,
            lighting: lighting.clone(),
        },
        room: room_light(&lighting, None, &[]),
        ramp: None,
        ramp_shadow: None,
        lamps: Vec::new(),
        environment: None,
        color_cube: None,
        cloud_texture: None,
        cloud_mask_texture: None,
    }
}

fn test_lamp(room: &str, casts_shadows: bool) -> RoomLamp {
    RoomLamp {
        room: room.to_string(),
        strength: 1.0,
        restrict_to_room: true,
        casts_shadows,
        fade: 0.0,
        target_fade: 0.0,
    }
}

/// A lamp of `light_type` with a reach of 10 m that looks straight down.
fn test_source(light_type: u32) -> SwtorLocalLightSource {
    let down = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let (dir, proj_right, proj_up) = SwtorLocalLightSource::projection_basis(down);
    SwtorLocalLightSource {
        light_type,
        color: [1.0; 3],
        intensity: 1.0,
        range: 10.0,
        half_extents: Vec3::splat(10.0),
        inv_rear_falloff: 1.0,
        dir,
        proj_right,
        proj_up,
        inner_angle: 0.5,
        outer_angle: 1.0,
        shadow_angle: 1.0,
        shadow_dead_zone: 0.1,
        shadow_depth_bias: 0.0,
        range_factor: 1.0,
        flags: SWTOR_LIGHT_FLAG_DO_GRANNY,
        gobo_uv_rect: [0.0; 4],
        falloff_v: -1.0,
        ramp_v: -1.0,
        room: "atrium".into(),
        restrict_to_room: true,
        fade: 0.0,
        target_fade: 0.0,
    }
}

#[test]
fn lamp_shadow_slots_go_to_casting_lamps_of_every_kind_across_presets() {
    if std::env::var_os("OPENHERO_LAMP_SHADOWS").is_some() {
        return;
    }
    let defaults = Lighting::default();
    assert_eq!(defaults.lamp_shadows_near, 6);
    assert_eq!(defaults.lamp_shadow_reach, 30.0);
    Lighting::publish(defaults);

    assert_eq!(lamp_shadow_count_with_limit(None), 6);
    assert_eq!(
        lamp_shadow_count_with_limit(Some(&LampShadowLimit(None))),
        6
    );

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TuningPlugin));
    app.insert_resource(LightFocus(Some((Vec3::ZERO, false))));
    app.insert_resource(LampShadowLimit(None));
    app.add_systems(Update, shadow_near_lamps);

    app.world_mut()
        .spawn((MainCamera, GlobalTransform::from(Transform::IDENTITY)));

    let mut spawn = |distance: f32, light_type: u32, casts: bool| {
        app.world_mut()
            .spawn((
                GlobalTransform::from(Transform::from_xyz(0.0, 0.0, -distance)),
                Visibility::Inherited,
                test_lamp("atrium", casts),
                test_source(light_type),
            ))
            .id()
    };
    // Two lamps near the camera that never cast must not use up a slot.
    let silent = [
        spawn(2.0, SWTOR_LIGHT_TYPE_OMNI, false),
        spawn(3.0, SWTOR_LIGHT_TYPE_SPOT, false),
    ];
    let casting: Vec<Entity> = (0..20)
        .map(|i| {
            let kind = if i % 2 == 0 {
                SWTOR_LIGHT_TYPE_OMNI
            } else {
                SWTOR_LIGHT_TYPE_SPOT
            };
            spawn(4.0 + i as f32, kind, true)
        })
        .collect();
    // The camera is more than 30 m outside this lamp's reach.
    let beyond_reach = spawn(50.0, SWTOR_LIGHT_TYPE_OMNI, true);

    // The tuned default, then some limits. Without a limit, all 20 lamps cast.
    for (limit, slots) in [
        (None, 6),
        (Some(2), 2),
        (Some(EVERY_LAMP), 20),
        (Some(6), 6),
    ] {
        app.world_mut().resource_mut::<LampShadowLimit>().0 = limit;
        app.update();
        let casts = |lamp: Entity| {
            app.world()
                .get::<SpotLight>(lamp)
                .is_some_and(|light| light.shadow_maps_enabled)
        };
        for (index, &lamp) in casting.iter().enumerate() {
            assert_eq!(casts(lamp), index < slots, "lamp {index} of {slots}");
        }
        assert!(!silent.iter().any(|&lamp| casts(lamp)));
        assert!(!casts(beyond_reach));
    }
}

#[test]
fn room_lighting_culls_sun_shadows_in_enclosed_interiors_and_restores_across_multihop_portals() {
    Lighting::publish(Lighting::default());

    let outdoor = test_lighting(true, true, 135.0);
    let indoor = test_lighting(false, false, 175.0);

    let mut portals = HashMap::new();
    portals.insert(
        "courtyard".to_string(),
        ["atrium".to_string()].into_iter().collect(),
    );
    portals.insert(
        "atrium".to_string(),
        ["courtyard".to_string(), "inner_sanctum".to_string()]
            .into_iter()
            .collect(),
    );
    portals.insert(
        "inner_sanctum".to_string(),
        ["atrium".to_string()].into_iter().collect(),
    );
    portals.insert(
        "sealed_bunker".to_string(),
        ["sealed_vault".to_string()].into_iter().collect(),
    );
    portals.insert(
        "sealed_vault".to_string(),
        ["sealed_bunker".to_string()].into_iter().collect(),
    );

    let area_lighting = AreaLighting {
        lighting: outdoor.clone(),
        lamps: Vec::new(),
        fx_lights: Vec::new(),
        ramp: None,
        ramp_shadow: None,
        environment: None,
        color_cube: None,
        identity_lut: Handle::default(),
        cloud_texture: None,
        cloud_mask_texture: None,
        zones: vec![
            test_zone(
                "courtyard",
                [-20.0, -5.0, -20.0],
                [20.0, 20.0, 20.0],
                outdoor,
            ),
            test_zone(
                "atrium",
                [30.0, -5.0, -10.0],
                [50.0, 10.0, 10.0],
                indoor.clone(),
            ),
            test_zone(
                "inner_sanctum",
                [60.0, -5.0, -10.0],
                [80.0, 10.0, 10.0],
                indoor.clone(),
            ),
            test_zone(
                "sealed_bunker",
                [140.0, -5.0, -10.0],
                [160.0, 10.0, 10.0],
                indoor.clone(),
            ),
            test_zone(
                "sealed_vault",
                [170.0, -5.0, -10.0],
                [190.0, 10.0, 10.0],
                indoor,
            ),
        ],
        portals,
        portal_quads: Vec::new(),
        sky_anchors: HashMap::new(),
    };

    assert!(can_reach_outdoor_room(&area_lighting, "courtyard"));
    assert!(can_reach_outdoor_room(&area_lighting, "atrium"));
    assert!(can_reach_outdoor_room(&area_lighting, "inner_sanctum"));
    assert!(!can_reach_outdoor_room(&area_lighting, "sealed_bunker"));
    assert!(!can_reach_outdoor_room(&area_lighting, "sealed_vault"));

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TuningPlugin));
    app.insert_resource(ClearColor::default());
    app.insert_resource(LightFocus(Some((Vec3::new(70.0, 0.0, 0.0), false))));
    app.insert_resource(area_lighting);
    app.insert_resource(RoomTransition {
        active_zone: None,
        active_sky: None,
        lut_blend: 0.0,
        active_rim: 0.0,
    });
    app.add_systems(Update, update_room_lighting);

    app.world_mut().spawn((MainCamera, AmbientLight::default()));
    let dir_light = app
        .world_mut()
        .spawn((
            RoomLightSlot(0),
            DirectionalLight {
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::default(),
        ))
        .id();

    let shadows_enabled = |app: &App| {
        app.world()
            .get::<DirectionalLight>(dir_light)
            .unwrap()
            .shadow_maps_enabled
    };

    // Multi-hop indoor room (2 hops from courtyard) preserves directional shadows.
    app.update();
    assert!(shadows_enabled(&app));

    // Enclosed rooms disconnected from outdoor rooms disable directional shadows.
    app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(150.0, 0.0, 0.0), false));
    app.update();
    assert!(!shadows_enabled(&app));

    app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(180.0, 0.0, 0.0), false));
    app.update();
    assert!(!shadows_enabled(&app));

    // Moving back into a multi-hop connected indoor room restores shadows immediately.
    app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(70.0, 0.0, 0.0), false));
    app.update();
    assert!(shadows_enabled(&app));

    // Moving from enclosed back to outdoor courtyard also restores shadows immediately.
    app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(150.0, 0.0, 0.0), false));
    app.update();
    assert!(!shadows_enabled(&app));

    app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(0.0, 0.0, 0.0), false));
    app.update();
    assert!(shadows_enabled(&app));
}
