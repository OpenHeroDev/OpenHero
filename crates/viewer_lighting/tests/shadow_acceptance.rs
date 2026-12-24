use std::collections::HashMap;

use bevy::prelude::*;
use swtor_world::lighting::{Lighting as SwtorLighting, Profile, RoomZone};
use viewer::MainCamera;
use viewer::tune::{Lighting, Tunable, TuningPlugin};
use viewer_lighting::{
    AreaLighting, LampShadowLimit, LightFocus, LoadedZone, RoomLamp, RoomLightSlot, RoomTransition,
    can_reach_outdoor_room, lamp_shadow_count_with_limit, room_light, shadow_near_lamps,
    update_room_lighting,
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
        falloff_inner_scale: 1.0,
        authored_inner_angle: None,
        authored_outer_angle: None,
        restrict_to_room: true,
        casts_shadows,
        fade: 0.0,
        target_fade: 0.0,
    }
}

#[test]
fn spot_shadow_slot_allocation_across_presets_skips_non_shadow_lamps() {
    if std::env::var_os("OPENHERO_LAMP_SHADOWS").is_some() {
        return;
    }
    let defaults = Lighting::default();
    assert_eq!(defaults.lamp_shadows_near, 2);
    assert_eq!(defaults.lamp_shadow_reach, 30.0);
    Lighting::publish(defaults);

    assert_eq!(lamp_shadow_count_with_limit(None), 2);
    assert_eq!(
        lamp_shadow_count_with_limit(Some(&LampShadowLimit(None))),
        2
    );

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TuningPlugin));
    app.insert_resource(LightFocus(Some((Vec3::ZERO, false))));
    app.insert_resource(LampShadowLimit(None));
    app.add_systems(Update, shadow_near_lamps);

    app.world_mut()
        .spawn((MainCamera, GlobalTransform::from(Transform::IDENTITY)));

    // Two nearer non-shadow-casting spot lamps and a nearer point lamp must never
    // consume spot shadow slots ahead of shadow-casting spots inside reach.
    let no_shadow_a = app
        .world_mut()
        .spawn((
            GlobalTransform::from(Transform::from_xyz(0.0, 0.0, -2.0)),
            SpotLight::default(),
            Visibility::Inherited,
            test_lamp("atrium", false),
        ))
        .id();
    let no_shadow_b = app
        .world_mut()
        .spawn((
            GlobalTransform::from(Transform::from_xyz(0.0, 0.0, -3.0)),
            SpotLight::default(),
            Visibility::Inherited,
            test_lamp("atrium", false),
        ))
        .id();
    let point_lamp = app
        .world_mut()
        .spawn((
            GlobalTransform::from(Transform::from_xyz(0.0, 0.0, -4.0)),
            PointLight::default(),
            Visibility::Inherited,
            test_lamp("atrium", true),
        ))
        .id();

    let shadow_spots: Vec<Entity> = [6.0_f32, 8.0, 10.0, 12.0]
        .into_iter()
        .map(|dist| {
            app.world_mut()
                .spawn((
                    GlobalTransform::from(Transform::from_xyz(0.0, 0.0, -dist)),
                    SpotLight::default(),
                    Visibility::Inherited,
                    test_lamp("atrium", true),
                ))
                .id()
        })
        .collect();

    let beyond_reach = app
        .world_mut()
        .spawn((
            GlobalTransform::from(Transform::from_xyz(0.0, 0.0, -35.0)),
            SpotLight::default(),
            Visibility::Inherited,
            test_lamp("atrium", true),
        ))
        .id();

    let assert_state = |app: &App, expected_enabled: usize| {
        assert!(
            !app.world()
                .get::<SpotLight>(no_shadow_a)
                .unwrap()
                .shadow_maps_enabled
        );
        assert!(
            !app.world()
                .get::<SpotLight>(no_shadow_b)
                .unwrap()
                .shadow_maps_enabled
        );
        assert!(
            !app.world()
                .get::<PointLight>(point_lamp)
                .unwrap()
                .shadow_maps_enabled
        );
        assert!(
            !app.world()
                .get::<SpotLight>(beyond_reach)
                .unwrap()
                .shadow_maps_enabled
        );
        for (idx, &entity) in shadow_spots.iter().enumerate() {
            let enabled = app
                .world()
                .get::<SpotLight>(entity)
                .unwrap()
                .shadow_maps_enabled;
            assert_eq!(
                enabled,
                idx < expected_enabled,
                "spot index {idx} expected shadow_maps_enabled={} when limit={expected_enabled}",
                idx < expected_enabled
            );
        }
    };

    // Unset LampShadowLimit falls back to tuned default (2).
    app.update();
    assert_state(&app, 2);

    // Low preset (1), High preset (4), Medium preset (2).
    for limit in [1usize, 4, 2] {
        app.world_mut().resource_mut::<LampShadowLimit>().0 = Some(limit);
        app.update();
        assert_state(&app, limit);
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
