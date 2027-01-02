use super::*;
use bevy::ecs::world::CommandQueue;
use fmt_swtor::fxspec::Curve;
use swtor_combat_data::fx::{Placement, ResolvedLight, ResolvedSound};
use viewer_bodies::fx::{FxStopNow, PendingFxSpawn};

fn at(x: f32) -> PlacedEffect {
    PlacedEffect {
        spec: "smoke".into(),
        position: [x, 0.0, 0.0],
        rotation: [0.0; 3],
        scale: [2.0; 3],
    }
}

/// An effect with one light, which ends after `timeout` seconds unless that
/// is 0.
fn spec(timeout: f32) -> ResolvedFx {
    ResolvedFx {
        master_name: "smoke".into(),
        master_timeout: timeout,
        lights: vec![light()],
        ..Default::default()
    }
}

fn light() -> ResolvedLight {
    ResolvedLight {
        place: Placement::default(),
        name: "l".into(),
        gate: Default::default(),
        owner_name: String::new(),
        attach_target: Default::default(),
        attach_bone: String::new(),
        attach_to_node: None,
        when_to_start: FxTrigger::OnFxStart,
        start_fx_name: String::new(),
        when_to_stop: FxTrigger::Never,
        stop_fx_name: String::new(),
        how_to_start: String::new(),
        how_to_stop: String::new(),
        start_delay: 0.0,
        stop_delay: 0.0,
        start_tick: 0,
        stop_tick: 0,
        duration: 2.0,
        intensity: Curve::constant(1.0),
        range_he: 0.1,
        color: Curve::constant([1.0; 4]),
        is_spot: false,
        inner_angle: 0.0,
        outer_angle: 0.0,
        do_caster: false,
        do_target: false,
        do_characters: true,
        do_specular: false,
        do_bump: false,
        do_granny: true,
        do_heightmaps: true,
        do_water: false,
        do_speed_tree: false,
        reflect: false,
        falloff_map: None,
        illum_map: None,
        ramp_map: None,
        fade_in: None,
        fade_out: None,
        use_hue: false,
    }
}

fn sound(cutoff_distance: f32) -> ResolvedSound {
    ResolvedSound {
        place: Placement::default(),
        name: "hum".into(),
        gate: Default::default(),
        owner_name: String::new(),
        audio_start_event: "Play_hum".into(),
        audio_stop_event: "Stop_hum".into(),
        attach_target: Default::default(),
        attach_bone: String::new(),
        when_to_start: FxTrigger::OnFxStart,
        start_fx_name: String::new(),
        start_delay: 0.0,
        when_to_stop: FxTrigger::Never,
        stop_fx_name: String::new(),
        stop_delay: 0.0,
        volume: 1.0,
        is_3d: true,
        sound_size: String::new(),
        listener: String::new(),
        fade_in_length: 0.0,
        fade_out_length: 0.0,
        min_distance: 8.0,
        max_distance: 45.0,
        cutoff_distance,
        volume_outside_cones: 1.0,
    }
}

/// Places along the x axis that share one effect and start within 100 m.
fn effects(xs: &[f32], rules: EffectRules, spec: ResolvedFx) -> RoomEffects {
    let rules = EffectRules {
        max_m: Some(100.0),
        ..rules
    };
    RoomEffects {
        read: true,
        places: xs
            .iter()
            .map(|&x| Place::new("hall".into(), at(x), rules, None))
            .collect(),
        files: vec![(
            ("smoke".into(), true, false),
            File::Read(Some(prepare(spec, true, false))),
        )],
        ..Default::default()
    }
}

fn once() -> EffectRules {
    EffectRules {
        again_s: 0.0,
        ..Default::default()
    }
}

/// Looks once from `camera` along +x, and starts everything that is due.
fn look_with(
    world: &mut World,
    effects: &mut RoomEffects,
    camera: f32,
    now: f64,
    sees: bool,
    on: impl Fn(&Place) -> bool,
) {
    let mut queue = CommandQueue::default();
    {
        let there: &World = world;
        let mut commands = Commands::new(&mut queue, there);
        let at = Vec3::new(camera, 0.0, 0.0);
        let look = Look {
            at,
            forward: Vec3::X,
            now,
            sees: &|_| sees,
        };
        effects.look(&mut commands, |e| there.get_entity(e).is_ok(), on, &look);
        while !effects.queue.is_empty() {
            effects.start_some(&mut commands, at, now);
        }
    }
    queue.apply(world);
}

fn look(world: &mut World, effects: &mut RoomEffects, camera: f32, now: f64) {
    look_with(world, effects, camera, now, true, |_| true);
}

fn running(effects: &RoomEffects) -> Vec<usize> {
    (0..effects.places.len())
        .filter(|&i| !effects.places[i].drawn.live.is_empty())
        .collect()
}

#[test]
fn an_effect_starts_at_its_own_distance_and_stops_a_little_past_it() {
    let mut world = World::new();
    let mut effects = effects(&[0.0], once(), spec(0.0));
    look(&mut world, &mut effects, -101.0, 0.0);
    assert!(running(&effects).is_empty());
    look(&mut world, &mut effects, -99.0, 1.0);
    assert_eq!(running(&effects), [0]);
    let run = &effects.places[0].drawn.live[0];
    let (marker, instance) = (run.marker, run.instance);
    let stands = world.get::<Transform>(marker).unwrap();
    assert_eq!(
        (stands.translation, stands.scale),
        (Vec3::ZERO, Vec3::splat(2.0))
    );
    assert!(
        world
            .get::<PendingFxSpawn>(instance)
            .unwrap()
            .takes_caster_scale
    );

    // On the edge nothing changes, and it does not start twice.
    look(&mut world, &mut effects, -105.0, 2.0);
    assert_eq!(effects.places[0].drawn.live.len(), 1);
    assert_eq!(effects.places[0].drawn.live[0].instance, instance);

    // The marker stays until the effect has faded.
    look(&mut world, &mut effects, -111.0, 3.0);
    assert!(running(&effects).is_empty());
    assert!(world.get::<FxStopNow>(instance).is_some());
    assert!(world.get_entity(marker).is_ok());
    world.despawn(instance);
    look(&mut world, &mut effects, -111.0, 4.0);
    assert!(world.get_entity(marker).is_err());

    look(&mut world, &mut effects, -50.0, 5.0);
    assert_eq!(running(&effects), [0]);
}

#[test]
fn an_effect_with_a_least_distance_stops_when_the_camera_is_too_near() {
    let mut world = World::new();
    let rules = EffectRules {
        min_m: 40.0,
        ..once()
    };
    let mut effects = effects(&[0.0], rules, spec(0.0));
    look(&mut world, &mut effects, -30.0, 0.0);
    assert!(running(&effects).is_empty());
    look(&mut world, &mut effects, -50.0, 1.0);
    look(&mut world, &mut effects, -38.0, 2.0);
    assert_eq!(running(&effects), [0]);
    look(&mut world, &mut effects, -30.0, 3.0);
    assert!(running(&effects).is_empty());
}

#[test]
fn a_short_effect_starts_again_after_its_delay_and_an_endless_one_does_not() {
    let rules = EffectRules {
        again_s: 5.0,
        ..Default::default()
    };
    let mut world = World::new();
    let mut short = effects(&[10.0], rules, spec(4.0));
    look(&mut world, &mut short, 0.0, 0.0);
    let first = short.places[0].drawn.live[0].instance;
    look(&mut world, &mut short, 0.0, 4.0);
    assert_eq!(short.places[0].drawn.live.len(), 1);
    world.despawn(first);
    look(&mut world, &mut short, 0.0, 4.5);
    assert!(running(&short).is_empty());
    // It waits while the camera looks the other way, and then starts.
    look(&mut world, &mut short, 30.0, 6.0);
    assert!(running(&short).is_empty());
    look(&mut world, &mut short, 0.0, 6.5);
    assert_eq!(running(&short), [0]);

    let mut endless = effects(&[10.0], rules, spec(0.0));
    look(&mut world, &mut endless, 0.0, 0.0);
    look(&mut world, &mut endless, 0.0, 60.0);
    assert_eq!(endless.places[0].drawn.live.len(), 1);

    // One without a delay plays once while the camera stays.
    let mut single = effects(&[10.0], once(), spec(4.0));
    look(&mut world, &mut single, 0.0, 0.0);
    world.despawn(single.places[0].drawn.live[0].instance);
    look(&mut world, &mut single, 0.0, 60.0);
    assert!(running(&single).is_empty());
}

#[test]
fn starts_that_overlap_are_limited() {
    let rules = EffectRules {
        again_s: 0.1,
        ..Default::default()
    };
    let mut world = World::new();
    let mut effects = effects(&[10.0], rules, spec(30.0));
    for step in 0..20 {
        look(&mut world, &mut effects, 0.0, f64::from(step));
    }
    assert_eq!(effects.places[0].drawn.live.len(), MOST_AT_ONCE);
}

#[test]
fn the_nearest_effects_win_when_too_many_are_in_reach() {
    let mut world = World::new();
    let xs: Vec<f32> = (0..MOST_DRAWN + 10).map(|i| i as f32).collect();
    let mut effects = effects(&xs, once(), spec(0.0));
    look(&mut world, &mut effects, 0.0, 0.0);
    assert_eq!(running(&effects), (0..MOST_DRAWN).collect::<Vec<_>>());
    // A small step changes nothing, because a running effect counts as nearer.
    look(&mut world, &mut effects, 3.0, 1.0);
    assert_eq!(running(&effects), (0..MOST_DRAWN).collect::<Vec<_>>());
    look(&mut world, &mut effects, 73.0, 2.0);
    assert_eq!(running(&effects).len(), MOST_DRAWN);
    assert!(running(&effects).contains(&(MOST_DRAWN + 9)));
}

#[test]
fn an_effect_in_a_room_out_of_sight_stops_after_a_moment() {
    let mut world = World::new();
    let mut effects = effects(&[10.0], once(), spec(0.0));
    look_with(&mut world, &mut effects, 0.0, 0.0, false, |_| true);
    assert!(running(&effects).is_empty());
    look(&mut world, &mut effects, 0.0, 1.0);
    look_with(&mut world, &mut effects, 0.0, 3.0, false, |_| true);
    assert_eq!(running(&effects), [0]);
    look_with(&mut world, &mut effects, 0.0, 4.5, false, |_| true);
    assert!(running(&effects).is_empty());
}

#[test]
fn a_loud_effect_starts_its_sound_within_earshot() {
    let mut world = World::new();
    let mut whole = spec(0.0);
    whole.sounds.push(sound(50.0));
    let mut effects = effects(&[0.0], once(), whole);
    look(&mut world, &mut effects, -90.0, 0.0);
    assert_eq!(running(&effects), [0]);
    let drawn = effects.places[0].drawn.live[0].instance;
    let spec = &world.get::<PendingFxSpawn>(drawn).unwrap().spec;
    assert!(spec.sounds.is_empty() && !spec.lights.is_empty());
    assert!(effects.places[0].heard.live.is_empty());

    look(&mut world, &mut effects, -39.0, 1.0);
    let heard = effects.places[0].heard.live[0].instance;
    let spec = &world.get::<PendingFxSpawn>(heard).unwrap().spec;
    assert!(!spec.sounds.is_empty() && spec.lights.is_empty());
    // It plays on to the edge of earshot, and also from another room.
    look_with(&mut world, &mut effects, -49.0, 2.0, false, |_| true);
    assert_eq!(effects.places[0].heard.live.len(), 1);
    look(&mut world, &mut effects, -51.0, 3.0);
    assert!(effects.places[0].heard.live.is_empty());
    assert_eq!(running(&effects), [0]);
}

#[test]
fn only_the_nearest_sounds_play() {
    let mut world = World::new();
    let mut only_sound = spec(0.0);
    only_sound.lights.clear();
    only_sound.sounds.push(sound(60.0));
    let xs: Vec<f32> = (0..MOST_HEARD + 5).map(|i| i as f32).collect();
    let mut effects = effects(&xs, once(), only_sound);
    look(&mut world, &mut effects, 0.0, 0.0);
    let heard = |i: usize| !effects.places[i].heard.live.is_empty();
    assert!((0..xs.len()).all(|i| heard(i) == (i < MOST_HEARD)));
}

#[test]
fn the_lights_of_a_rooms_effect_are_left_to_the_lamps() {
    let of_placeable = prepare(spec(0.0), true, false);
    assert_eq!(of_placeable.drawn.unwrap().lights.len(), 1);
    // One of a room that is only a light has nothing left to run.
    let of_room = prepare(spec(0.0), false, false);
    assert!(of_room.drawn.is_none() && of_room.heard.is_none());
}

#[test]
fn a_sound_that_waits_on_a_drawn_part_stays_with_it() {
    let mut spec = spec(0.0);
    let mut waits = sound(50.0);
    waits.start_fx_name = "sparks".into();
    spec.sounds.push(waits);
    let loaded = prepare(spec.clone(), true, false);
    assert!(loaded.heard.is_none());
    assert_eq!(loaded.whole.unwrap().sounds.len(), 1);
    // A muted effect has no sounds at all.
    let muted = prepare(spec, true, true);
    assert!(muted.whole.is_none() && muted.heard.is_none());
}

#[test]
fn a_start_is_moved_within_the_spread() {
    let rules = EffectRules {
        spread: [1.0, 0.0, 3.0],
        ..once()
    };
    let mut place = at(5.0);
    assert_eq!(
        transform(&place, &rules, [0.5, 1.0, -1.0, 0.0]).translation,
        Vec3::new(6.0, 0.0, -6.0)
    );
    // The placement of a model and of an effect turn the same way.
    place.rotation = [0.0, 90.0, 0.0];
    let turned = transform(&place, &rules, [0.0; 4]);
    assert_eq!(turned.translation, Vec3::new(5.0, 0.0, 0.0));
    assert_eq!(
        turned.rotation,
        viewer::model::placement_rotation([0.0, 90.0, 0.0])
    );
}

fn door(from: &str, to: &str) -> RoomPortal {
    RoomPortal {
        from: from.into(),
        to: to.into(),
        center: [0.0; 3],
        corners: [[0.0; 3]; 4],
        normal: [0.0, 0.0, 1.0],
        axis_u: [1.0, 0.0, 0.0],
        axis_v: [0.0, 1.0, 0.0],
        half_extents_xz: [1.0, 1.0],
    }
}

#[test]
fn rooms_two_doorways_away_and_listed_rooms_are_in_sight() {
    let portals = [
        door("Hall", "a"),
        door("a", "b"),
        door("b", "c"),
        door("porch", "field"),
    ];
    let lists = HashMap::from([("hall".to_string(), vec!["Tower".to_string()])]);
    let open = OpenRooms {
        outdoor: HashSet::from(["field".to_string(), "wood".to_string()]),
        windowed: HashSet::new(),
    };
    let sorted = |room: &str| {
        let mut rooms: Vec<String> = rooms_in_sight(room, &open, &portals, &lists)?
            .into_iter()
            .collect();
        rooms.sort_unstable();
        Some(rooms)
    };
    assert_eq!(sorted("hall").unwrap(), ["a", "b", "hall", "tower"]);
    // From a doorway to open ground, all of the open ground is seen.
    assert_eq!(sorted("porch").unwrap(), ["field", "porch", "wood"]);
    assert_eq!(sorted("field"), None);
    assert_eq!(sorted("closet"), None);
}

/// A placeable with one effect that shows in the state `On` or `Closed`.
fn lamp_meta(on: &str, off: &str) -> PlaceableMeta {
    PlaceableMeta {
        start_state: Some(on.into()),
        piece_states: vec![swtor_story::placeables::DynPieceState {
            visual: Some("light.fxspec".into()),
            states: HashMap::from([(on.to_ascii_lowercase(), true), (off.into(), false)]),
        }],
        ..Default::default()
    }
}

fn lamp(record: &str) -> RoomEffects {
    let piece = Piece {
        record: record.into(),
        key: record.to_ascii_lowercase(),
        number: 2,
        name: "light.fxspec".into(),
        spawner_position: [1.0, 2.0, 3.0],
        spawned_by: vec!["spn.lamp".into()],
        shows_at_first: true,
        marker: None,
    };
    RoomEffects {
        places: vec![Place::new("hall".into(), at(0.0), once(), Some(piece))],
        ..Default::default()
    }
}

fn attach(
    world: &mut World,
    effects: &mut RoomEffects,
    placeables: &mut PhasedPlaceables,
    objects: &[Interactable],
) -> bool {
    let mut queue = CommandQueue::default();
    let any = effects.attach(&mut Commands::new(&mut queue, &*world), placeables, objects);
    queue.apply(world);
    any
}

#[test]
fn a_placeables_effect_is_listed_among_its_pieces_once() {
    let mut world = World::new();
    let mut effects = lamp("plc.lamp");
    effects
        .metas
        .insert("plc.lamp".into(), lamp_meta("On", "off"));
    let mut placeables = PhasedPlaceables::default();
    assert!(attach(&mut world, &mut effects, &mut placeables, &[]));
    assert!(!attach(&mut world, &mut effects, &mut placeables, &[]));
    assert_eq!(placeables.entries.len(), 1);
    let entry = &placeables.entries[0];
    assert_eq!(entry.meta.start_state.as_deref(), Some("On"));
    assert_eq!(placeables.spawners_of(0), [vec!["spn.lamp".to_string()]]);
    let marker = entry.child_pieces["light.fxspec"][0];
    assert!(world.get::<Visibility>(marker).is_some());

    // Setting the area up again lists the placeables anew.
    placeables.clear();
    assert!(attach(&mut world, &mut effects, &mut placeables, &[]));
    assert!(world.get_entity(marker).is_err());
    assert_eq!(placeables.entries[0].child_pieces["light.fxspec"].len(), 1);
}

#[test]
fn a_scenes_change_wins_over_the_state_and_never_doubles_the_effect() {
    let mut effects = lamp("plc.lamp");
    effects.places[0].piece.as_mut().unwrap().marker = Some((Entity::PLACEHOLDER, 0));
    let place = &effects.places[0];
    let mut scenes = PieceEffects::default();
    let on = |scenes: &PieceEffects, shows: bool| {
        States {
            scenes,
            placeables: None,
            phases: None,
            objects: HashMap::new(),
        }
        .on(place, |_| Some(shows))
    };
    assert!(on(&scenes, true));
    assert!(!on(&scenes, false));
    scenes.set(None, "plc.Lamp".into(), 2, false);
    assert!(!on(&scenes, true));
    scenes.set(None, "plc.Lamp".into(), 2, true);
    assert!(on(&scenes, false));

    // Shown by a scene and by its state, it is still one place and one effect.
    let mut world = World::new();
    let mut effects = self::effects(&[10.0], once(), spec(0.0));
    for (now, shown) in [(0.0, true), (1.0, true), (2.0, false)] {
        look_with(&mut world, &mut effects, 0.0, now, true, |_| shown);
        assert_eq!(effects.places[0].drawn.live.len(), usize::from(shown));
    }
}

#[test]
fn the_light_of_a_door_follows_the_door() {
    let record = "plc.generic.door.test";
    let meta = PlaceableMeta {
        door_states: HashMap::new(),
        ..lamp_meta("Closed", "open")
    };
    let item = |closed: bool| Interactable {
        id: 7,
        name: "door".into(),
        record: record.into(),
        kind: InteractableKind::Door,
        position: [1.0, 2.0, 3.0],
        bounds: None,
        reach_m: 3.0,
        channel_ms: 0,
        restricted: false,
        phased_out: false,
        closed,
        collider_index: None,
        destroys: false,
        use_ability: None,
    };
    assert_eq!(door_side(&item(true), &meta, Some("Closed")), None);
    assert_eq!(
        door_side(&item(false), &meta, Some("Closed")).as_deref(),
        Some("open")
    );
    let mut placeables = PhasedPlaceables::default();
    placeables.push(PhasedPlaceableEntry {
        record: record.into(),
        interactable_id: Some(7),
        root_entity: Entity::PLACEHOLDER,
        child_pieces: Default::default(),
        marker_entity: None,
        meta,
        collision_instances: vec![],
        blocks_walking: false,
        door_lock: DoorLock::Unlocked,
    });
    let mut world = World::new();
    let mut effects = lamp(record);
    // The effect joins the entry the door already has.
    assert!(attach(
        &mut world,
        &mut effects,
        &mut placeables,
        &[item(true)]
    ));
    assert_eq!(placeables.entries.len(), 1);
    let scenes = PieceEffects::default();
    for closed in [true, false] {
        let item = item(closed);
        let states = States {
            scenes: &scenes,
            placeables: Some(&placeables),
            phases: None,
            objects: HashMap::from([(7, &item)]),
        };
        assert_eq!(states.on(&effects.places[0], |_| Some(true)), closed);
    }
}

#[test]
fn leaving_the_area_stops_and_forgets_everything() {
    let mut world = World::new();
    let mut effects = effects(&[0.0, 5.0], once(), spec(0.0));
    look(&mut world, &mut effects, -1.0, 0.0);
    let runs: Vec<(Entity, Entity)> = effects
        .places
        .iter()
        .flat_map(|p| &p.drawn.live)
        .map(|run| (run.marker, run.instance))
        .collect();
    assert_eq!(runs.len(), 2);
    let mut queue = CommandQueue::default();
    effects.clear(&mut Commands::new(&mut queue, &world));
    queue.apply(&mut world);
    assert!(effects.places.is_empty() && effects.fading.is_empty() && !effects.read);
    for (marker, instance) in runs {
        assert!(world.get_entity(marker).is_err());
        assert!(world.get::<FxStopNow>(instance).is_some());
    }
}

/// Reads the effects of real areas as the game does, and prints how often each
/// is placed and what became of its file.
#[test]
fn live_effects_of_the_esseles_and_tython_resolve() {
    let Some(install) =
        tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
    else {
        eprintln!("skipped: no game install");
        return;
    };
    let install = Arc::new(install);
    let catalog = PrototypeCatalog::new(&install);
    for (area_id, name, in_rooms) in [
        ("4611686033507370314", "the Esseles", 95),
        ("4611686019869492753", "Tython", 933),
    ] {
        let area = ParsedArea::read(&install, area_id).expect(name);
        let found = read_area(&area, &catalog, &install);
        let rooms = found.places.iter().filter(|p| p.piece.is_none()).count();
        assert_eq!(rooms, in_rooms, "{name}");
        let files: Vec<Option<Loaded>> = found
            .files
            .iter()
            .map(|(key, _)| read_file(&install, key))
            .collect();
        let mut counts: std::collections::BTreeMap<(&str, bool), (usize, usize)> =
            Default::default();
        for place in &found.places {
            let count = counts
                .entry((place.at.spec.as_str(), place.piece.is_some()))
                .or_insert((0, place.file));
            count.0 += 1;
        }
        println!("{name}: {rooms} in rooms, {} in all", found.places.len());
        for ((spec, on_placeable), (count, file)) in counts {
            let what = match &files[file] {
                None => "NOT RESOLVED".to_string(),
                Some(loaded) => format!(
                    "drawn {}, sound {} ({:.0} m), ends {}",
                    loaded.drawn.is_some(),
                    loaded.heard.is_some() || loaded.whole.is_some(),
                    loaded.earshot_m,
                    loaded.ends
                ),
            };
            println!("{count:4} {spec} placeable {on_placeable}: {what}");
        }
        // Every file a room of these two areas names is in the install.
        for place in found.places.iter().filter(|p| p.piece.is_none()) {
            assert!(files[place.file].is_some(), "{name}: {}", place.at.spec);
        }
        if name == "Tython" {
            continue;
        }
        let near = |spec: &str, at: [f32; 3]| {
            found
                .places
                .iter()
                .find(|p| {
                    p.at.spec.contains(spec)
                        && Vec3::from(p.at.position).distance(Vec3::from(at)) < 0.1
                })
                .unwrap_or_else(|| panic!("{spec} at {at:?}"))
        };
        // The force field across the hangar stands in its room with no parent.
        let field = near("env_imp_blue_forcefield", [145.0, -1.0, 185.2]);
        assert_eq!((field.room.as_str(), field.reach_m), ("rep_hangar", 200.0));
        assert!((field.at.scale[0] - 1.0388).abs() < 1e-3);
        assert_eq!(field.rules.again_s, 0.0);
        // The speakers play music from the start, and the hallway's fire waits
        // for a scene.
        let speaker = near("cantina_music_test", [-70.99, -48.11, 124.06]);
        assert!(speaker.piece.as_ref().unwrap().shows_at_first);
        let loaded = files[speaker.file].as_ref().unwrap();
        assert!(loaded.drawn.is_none() && loaded.heard.is_some());
        let fire = near("env_ald_damage_fire_02", [-38.77, -49.93, 115.34]);
        assert!(!fire.piece.as_ref().unwrap().shows_at_first);
        assert!((fire.at.scale[0] - 2.306).abs() < 0.01);
        assert!(files[fire.file].as_ref().unwrap().drawn.is_some());
    }
}

/// A force field as the log of a real game showed it on Korriban.
fn field(spec: &str, position: [f32; 3], turn: f32) -> Place {
    let at = PlacedEffect {
        spec: spec.into(),
        position,
        rotation: [0.0, turn, 0.0],
        scale: [1.0; 3],
    };
    Place::new("room".into(), at, EffectRules::default(), None)
}

#[test]
fn a_force_field_that_sticks_out_of_a_doorway_is_left_out() {
    const SPEC: &str = "env_kor_forcefield_trapezoid.fxspec";
    let mut places = vec![
        // The first rooms of the Inquisitor and the Warrior. The second and the
        // fourth point through the doorways of the others.
        field(SPEC, [125.7, -9.4, -62.6], -90.0),
        field(SPEC, [129.2, -10.0, -62.0], -180.0),
        field(SPEC, [125.7, -9.4, -27.6], -90.0),
        field(SPEC, [131.3, -10.0, -27.1], 180.0),
        // Two kinds of field that fill one doorway together.
        field("env_kor_forcefield_trapezoid", [178.7, 5.3, 104.9], 150.0),
        field("env_kor_forcefield_blue_01", [178.6, 7.0, 105.0], 150.0),
        // Two doorways around the corner of one room.
        field(SPEC, [0.0, 0.0, 0.0], 0.0),
        field(SPEC, [5.0, 0.0, 5.0], 90.0),
    ];
    leave_out_stray_fields(&mut places);
    let left: Vec<[f32; 3]> = places.iter().map(|place| place.at.position).collect();
    assert_eq!(
        left,
        [
            [125.7, -9.4, -62.6],
            [125.7, -9.4, -27.6],
            [178.7, 5.3, 104.9],
            [178.6, 7.0, 105.0],
            [0.0, 0.0, 0.0],
            [5.0, 0.0, 5.0],
        ]
    );
}
