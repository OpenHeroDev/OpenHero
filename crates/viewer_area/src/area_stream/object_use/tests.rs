use play::interact::Interactable;
use swtor_combat_data::conditions::faction_id;
use swtor_story::placeables::PlaceableMeta;
use swtor_story::placeables::rules::{HookEvent, Transition, Transitions, UseRules};

use super::*;

const RECORD: &str = "plc.test.object_use.lever";
const AT: [f32; 3] = [3.0, 0.0, 4.0];

fn lever(id: u64, at: [f32; 3]) -> Interactable {
    Interactable {
        id,
        name: "lever".into(),
        record: RECORD.into(),
        kind: InteractableKind::MissionObject,
        position: at,
        bounds: None,
        reach_m: 2.0,
        channel_ms: 0,
        destroys: false,
        use_ability: None,
        restricted: false,
        closed: false,
        phased_out: false,
        collider_index: None,
    }
}

fn placed(id: u64, meta: PlaceableMeta) -> PhasedPlaceableEntry {
    PhasedPlaceableEntry {
        record: RECORD.into(),
        interactable_id: Some(id),
        root_entity: Entity::PLACEHOLDER,
        child_pieces: Default::default(),
        marker_entity: None,
        meta,
        collision_instances: Vec::new(),
        blocks_walking: true,
        door_lock: Default::default(),
    }
}

/// Two levers of one record, and the game they stand in.
fn two_levers(meta: PlaceableMeta) -> (Game, PhasedPlaceables) {
    let mut g = openhero_state::new_game(false);
    g.interactables = vec![lever(1, AT), lever(2, [9.0, 0.0, 9.0])];
    let mut placeables = PhasedPlaceables::default();
    placeables.push(placed(1, meta.clone()));
    placeables.push(placed(2, meta));
    (g, placeables)
}

fn using(id: u64) -> Use<'static> {
    Use {
        id,
        area: "test",
        mission_state: None,
    }
}

fn on_off() -> PlaceableMeta {
    PlaceableMeta {
        start_state: Some("On".into()),
        end_state: Some("Off".into()),
        ..Default::default()
    }
}

#[test]
fn a_refusal_tells_the_player_the_level() {
    let (mut g, placeables) = two_levers(PlaceableMeta {
        rules: UseRules {
            required_level: Some(25),
            // Neither side's id, so both may use it.
            faction: Some(faction_id(true) ^ 1),
            ..Default::default()
        },
        ..Default::default()
    });
    g.player_level = 24;
    assert_eq!(
        refusal(&g, Some(&placeables), 1).as_deref(),
        Some("You must be level 25 to use this.")
    );
    g.player_level = 25;
    assert_eq!(refusal(&g, Some(&placeables), 1), None);
    assert_eq!(refusal(&g, None, 1), None);
}

#[test]
fn using_one_object_leaves_its_twin_and_takes_it_away_later() {
    let (mut g, placeables) = two_levers(PlaceableMeta {
        despawn_on_use: true,
        despawn_time_ms: Some(5_000),
        ..on_off()
    });
    g.world.now = 1_000;
    let mut states = PhaseState::new();
    finish_use(&g, &mut states, &placeables, using(1), None);
    let state = |id| object_state(&states.0.placeable_states, RECORD, Some(id)).map(String::as_str);
    assert_eq!(state(1), Some("Off"));
    assert_eq!(state(2), None);
    assert_eq!(
        states.0.despawned_placeables.get(&1),
        Some(&PlaceableTimer::Despawn {
            hide_at_ms: 6_000,
            respawn_at_ms: None
        })
    );
}

#[test]
fn an_object_that_shows_no_change_goes_at_once() {
    let (mut g, placeables) = two_levers(PlaceableMeta {
        despawn_on_use: true,
        despawn_time_ms: Some(5_000),
        ..Default::default()
    });
    g.world.now = 1_000;
    let mut states = PhaseState::new();
    finish_use(&g, &mut states, &placeables, using(1), None);
    assert_eq!(
        states.0.despawned_placeables.get(&1),
        Some(&PlaceableTimer::Despawn {
            hide_at_ms: 1_000,
            respawn_at_ms: None
        })
    );
}

#[test]
fn a_transition_script_is_matched_to_its_own_object() {
    let (g, placeables) = two_levers(PlaceableMeta {
        transitions: Transitions {
            script_id: Some(5),
            script: Some("hyd.test.lever".into()),
            rows: vec![Transition {
                from: "On".into(),
                to: "Off".into(),
                hook: Some("On Custom:Off".into()),
                event: None,
            }],
        },
        ..on_off()
    });
    let mut world = World::new();
    world.insert_resource(g);
    world.insert_resource(placeables);
    let ctx = own_context(RECORD, Some(AT));
    let key = |script, ctx: &ActorContext| own_object_key(&world, RECORD, Some(script), ctx);
    assert_eq!(key("hyd.test.lever", &ctx), Some(object_key(RECORD, 1)));
    assert_eq!(key("hyd.test.other", &ctx), None);
    assert_eq!(key("hyd.test.lever", &own_context(RECORD, None)), None);
}

#[test]
fn an_object_that_can_be_used_again_is_back_in_its_first_state() {
    let _guard = crate::hydra_runner::test_guard();
    let (mut g, placeables) = two_levers(PlaceableMeta {
        disable_on_use: true,
        disable_time_ms: Some(75_000),
        ..on_off()
    });
    let mut states = PhaseState::new();
    states.0.area_id = "test_again".into();
    finish_use(&g, &mut states, &placeables, using(1), None);
    let ends = g.world.now + 75_000;
    g.world.now = ends;
    let mut app = App::new();
    app.insert_resource(g)
        .insert_resource(states)
        .insert_resource(placeables)
        .add_systems(Update, tick_used_objects);
    app.update();
    let set = |app: &App| {
        let states = app.world().resource::<PhaseState>();
        states
            .0
            .placeable_states
            .contains_key(&object_key(RECORD, 1))
    };
    assert!(set(&app));
    // `tick_placeable_timers` takes the finished timer away.
    let mut states = app.world_mut().resource_mut::<PhaseState>();
    states.0.despawned_placeables = HashMap::new();
    app.update();
    assert!(!set(&app));
}

#[test]
fn a_container_stays_until_it_is_empty_and_then_closes_for_good() {
    let _guard = crate::hydra_runner::test_guard();
    let corpse = EntityId(0x1000_0001);
    let meta = PlaceableMeta {
        rules: UseRules {
            loot_state: Some("Looting".into()),
            partial_loot_ms: Some(120_000),
            ..Default::default()
        },
        despawn_on_use: true,
        despawn_time_ms: Some(15_000),
        ..on_off()
    };
    let (mut g, placeables) = two_levers(meta);
    g.interactables[0].kind = InteractableKind::LootChest;
    g.world.now = 0;
    let mut states = PhaseState::new();
    states.0.area_id = "test_container".into();
    let mut app = App::new();
    app.insert_resource(states)
        .insert_resource(placeables)
        .insert_resource(g)
        .add_systems(Update, tick_used_objects);
    // The first run starts the area; the chest is opened after it.
    app.update();
    app.world_mut()
        .resource_scope(|world, mut states: Mut<PhaseState>| {
            let (g, placeables) = (
                world.resource::<Game>(),
                world.resource::<PhasedPlaceables>(),
            );
            finish_use(g, &mut states, placeables, using(1), Some(corpse));
        });
    let seen = |app: &App| {
        let states = &app.world().resource::<PhaseState>().0;
        (
            object_state(&states.placeable_states, RECORD, Some(1)).cloned(),
            states.despawned_placeables.get(&1).copied(),
        )
    };
    let hides = |hide_at_ms| {
        Some(PlaceableTimer::Despawn {
            hide_at_ms,
            respawn_at_ms: None,
        })
    };
    app.update();
    assert_eq!(seen(&app), (Some("Looting".into()), hides(120_000)));
    container_emptied(corpse);
    app.update();
    assert_eq!(seen(&app), (Some("Off".into()), hides(15_000)));
}

#[test]
fn only_objects_that_close_off_no_way_stay_solid() {
    let mut item = lever(1, AT);
    let meta = PlaceableMeta::default();
    assert!(never_a_way(&item, &meta, "/art/props/crate_large.gr2"));
    assert!(!never_a_way(&item, &meta, "/art/props/forcefield_red.gr2"));
    let gone_when_used = PlaceableMeta {
        despawn_on_use: true,
        ..Default::default()
    };
    assert!(!never_a_way(
        &item,
        &gone_when_used,
        "/art/props/crate_large.gr2"
    ));
    item.kind = InteractableKind::AreaExit;
    assert!(!never_a_way(&item, &meta, "/art/props/crate_large.gr2"));
}

/// A lever whose change from On to Off names an event that does `event`.
fn played_by(script: &str, event: Option<HookEvent>) -> PlaceableMeta {
    PlaceableMeta {
        transitions: Transitions {
            script_id: Some(5),
            script: Some(script.into()),
            rows: vec![Transition {
                from: "On".into(),
                to: "Off".into(),
                hook: Some("On Custom:On-Off".into()),
                event,
            }],
        },
        ..on_off()
    }
}

const SETS_LATER: HookEvent = HookEvent {
    sets_state: true,
    last_ms: 2_000,
};

/// What was queued for `script`.
fn queued_for(script: &str) -> Vec<String> {
    crate::hydra_runner::take_queued()
        .into_iter()
        .filter(|(title, _)| title == script)
        .map(|(_, what)| what)
        .collect()
}

#[test]
fn a_change_no_event_makes_is_made_at_once() {
    let _guard = crate::hydra_runner::test_guard();
    let script = "hyd.test.only_animates";
    for (event, queued) in [
        // The script lacks the event.
        (None, vec![]),
        // The event plays an animation and sets no state.
        (Some(HookEvent::default()), vec!["On Custom:On-Off"]),
    ] {
        let (g, placeables) = two_levers(played_by(script, event));
        let mut states = PhaseState::new();
        queued_for(script);
        finish_use(&g, &mut states, &placeables, using(2), None);
        let state = object_state(&states.0.placeable_states, RECORD, Some(2));
        assert_eq!(state.map(String::as_str), Some("Off"));
        assert_eq!(queued_for(script), queued);
    }
}

#[test]
fn a_change_its_event_fails_to_make_is_made_when_the_event_is_over() {
    let _guard = crate::hydra_runner::test_guard();
    let script = "hyd.test.waits_or_not";
    let (g, placeables) = two_levers(played_by(script, Some(SETS_LATER)));
    let mut states = PhaseState::new();
    states.0.area_id = "test_unfinished".into();
    let mut app = App::new();
    app.insert_resource(g)
        .insert_resource(states)
        .insert_resource(placeables)
        .insert_resource(Time::<()>::default())
        .add_systems(Update, tick_used_objects);
    app.update();
    let use_it = |app: &mut App| {
        app.world_mut()
            .resource_scope(|world, mut states: Mut<PhaseState>| {
                let (g, placeables) = (
                    world.resource::<Game>(),
                    world.resource::<PhasedPlaceables>(),
                );
                finish_use(g, &mut states, placeables, using(2), None);
            });
    };
    let pass = |app: &mut App, ms| {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(ms));
        app.update();
    };
    queued_for(script);
    use_it(&mut app);
    assert_eq!(queued_for(script), ["On Custom:On-Off"]);
    pass(&mut app, 2_000);
    assert!(queued_for(script).is_empty());
    pass(&mut app, 500);
    assert_eq!(queued_for(script), ["Off"]);
    pass(&mut app, 5_000);
    assert!(queued_for(script).is_empty());

    // An event that sets the state leaves nothing to do.
    use_it(&mut app);
    queued_for(script);
    app.world_mut()
        .resource_mut::<PhaseState>()
        .set_placeable_state(object_key(RECORD, 2), "Off");
    pass(&mut app, 5_000);
    assert!(queued_for(script).is_empty());
}

#[test]
fn an_event_that_asks_for_its_own_change_does_not_queue_itself() {
    let _guard = crate::hydra_runner::test_guard();
    let script = "hyd.test.asks_itself";
    let (g, placeables) = two_levers(played_by(script, Some(SETS_LATER)));
    let mut world = World::new();
    world.insert_resource(g);
    world.insert_resource(placeables);
    world.insert_resource(PhaseState::new());
    queued_for(script);
    let ctx = own_context(RECORD, Some([9.0, 0.0, 9.0]));
    let ask = |from| request_transition(&world, RECORD, None, "Off", from, "test", &ctx);
    assert!(!ask((Some(script), Some("On Custom:On-Off"))));
    assert!(queued_for(script).is_empty());
    // Another event of the script plays the change, but only once.
    assert!(ask((Some(script), Some("On Custom:Other"))));
    assert_eq!(queued_for(script), ["On Custom:On-Off"]);
    assert!(!ask((Some(script), Some("On Custom:Other"))));
    assert!(queued_for(script).is_empty());
    forget_playing(2);
}

#[test]
fn a_script_opens_an_object_whose_event_only_animates() {
    let _guard = crate::hydra_runner::test_guard();
    let script = "hyd.test.cave_door";
    let (g, placeables) = two_levers(played_by(script, Some(HookEvent::default())));
    let mut world = World::new();
    world.insert_resource(g);
    world.insert_resource(placeables);
    world.insert_resource(PhaseState::new());
    queued_for(script);
    let ctx = ActorContext::default();
    let from = (Some("hyd.test.computer"), Some("On Use"));
    assert!(request_transition(
        &world, RECORD, None, "Off", from, "test", &ctx
    ));
    // Both levers of the record: the event, and then the state.
    let one = ["On Custom:On-Off", "Off"];
    assert_eq!(queued_for(script), [one, one].concat());
}

/// A script's toolbox gives the room's id of the one object it means.
#[test]
fn a_script_changes_only_the_copy_it_names() {
    use fmt_swtor::area::{Area, Instance, POSITION, Prop};

    let _guard = crate::hydra_runner::test_guard();
    let script = "hyd.test.one_of_two";
    let (g, placeables) = two_levers(played_by(script, Some(HookEvent::default())));
    let mut world = World::new();
    world.insert_resource(g);
    world.insert_resource(placeables);
    world.insert_resource(PhaseState::new());
    let instance = |id, at| Instance {
        id,
        asset: 1,
        props: vec![(POSITION, Prop::Vec3(at))],
    };
    // Room files count in tens of metres.
    let room = vec![
        instance(70, [0.3, 0.0, 0.4]),
        instance(71, [0.9, 0.0, 0.9]),
    ];
    world.insert_resource(openhero_state::ParsedAreaCache(std::sync::Arc::new(
        swtor_world::areas::ParsedArea {
            area_id: "test".into(),
            area_bytes: Vec::new(),
            area: Area {
                rooms: vec!["room".into()],
                assets: Vec::new(),
                paths: Vec::new(),
                name: "test".into(),
                id: 1,
            },
            rooms: vec![("room".into(), Some(Ok(room)))],
            room_schemes: vec![None],
        },
    )));
    let term = |id| Term {
        name: RECORD.into(),
        id,
        ..Default::default()
    };
    assert_eq!(named_copy(&world, Some(&term(Some(70)))), Some(1));
    let second = named_copy(&world, Some(&term(Some(71))));
    assert_eq!(second, Some(2));
    // Without a placed id the record alone counts.
    assert_eq!(named_copy(&world, Some(&term(Some(99)))), None);
    assert_eq!(named_copy(&world, Some(&term(None))), None);
    assert_eq!(named_copy(&world, None), None);

    queued_for(script);
    let ctx = ActorContext::default();
    let from = (Some("hyd.test.volume"), Some("On Enter"));
    assert!(request_transition(
        &world, RECORD, second, "Off", from, "test", &ctx
    ));
    assert_eq!(queued_for(script), ["On Custom:On-Off", "Off"]);
}

#[test]
fn a_record_is_in_a_state_when_all_its_objects_are() {
    let _guard = crate::hydra_runner::test_guard();
    let (mut g, mut placeables) = two_levers(on_off());
    let record = "plc.test.object_use.shared_state";
    for item in &mut g.interactables {
        item.record = record.into();
    }
    for entry in &mut placeables.entries {
        entry.record = record.into();
    }
    let mut states = PhaseState::new();
    tell_record_state(&g, &states, &placeables, record);
    assert_eq!(actors::actor_state(record).as_deref(), Some("On"));
    finish_use(&g, &mut states, &placeables, using(1), None);
    assert_eq!(actors::actor_state(record).as_deref(), Some("On"));
    finish_use(&g, &mut states, &placeables, using(2), None);
    assert_eq!(actors::actor_state(record).as_deref(), Some("Off"));
}
