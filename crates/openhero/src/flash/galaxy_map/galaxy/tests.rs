use std::sync::{Arc, OnceLock};

use super::super::types::{DrawOp, EventInfo, MissionInfo, ShapeId, ZoneInfo};
use super::super::widgets::SOUND_ROLL_OVER;
use super::super::{run_for_tests, window_for_tests};
use super::*;

const SCREEN: Vec2 = Vec2::new(1920.0, 1080.0);
const MISSION_CLASS: u32 = 1 << 4;

#[test]
fn only_special_places_always_show_their_names() {
    assert!(!always_shown(mark::PLACE, false));
    assert!(!always_shown(mark::BATTLE | mark::EVENT_LOCAL, false));
    assert!(always_shown(mark::PLACE, true));
    for marks in [mark::MISSION, mark::FLEET, mark::EVENT_GALACTIC] {
        assert!(always_shown(marks, false));
    }
}

#[test]
fn the_red_light_rises_and_falls() {
    assert_eq!(pulse_alpha(0.0), 0.0);
    assert_eq!(pulse_alpha(375.0), 50.0);
    assert_eq!(pulse_alpha(750.0), 100.0);
    assert_eq!(pulse_alpha(1_125.0), 50.0);
}

#[test]
fn new_missions_keep_the_buttons() {
    let old = data();
    let mut new = old.clone();
    new.places[1].zones[0].missions.push(MissionInfo::default());
    assert!(same_places(&old.places, &new.places));
    new.places[1].zones[0].area = 99;
    assert!(!same_places(&old.places, &new.places));
}

/// Three places in Hutt Space. Tython has a mission and two landing zones,
/// of which the second is closed. Hoth has nothing. The third is a fleet.
fn data() -> MapData {
    let region = |id, clip: &str| RegionInfo {
        id,
        name: clip.into(),
        clip: clip.into(),
        zoom_to: Vec2::new(-900.0, -500.0),
        zoom_percent: 200.0,
    };
    let zone = |area, name: &str, at, open| ZoneInfo {
        area,
        name: name.into(),
        at,
        callout: Some(7),
        icon: 1,
        faction: 2,
        faction_name: "Republic".into(),
        description: "A world of the Jedi. ".repeat(80),
        min_level: 1,
        max_level: 10,
        open,
        distance: "Distance: 1,652 Parsecs".into(),
        cost: 50,
        ..Default::default()
    };
    let place = |area, name: &str, at, zones| PlaceInfo {
        area,
        name: name.into(),
        region: 5,
        region_name: "Hutt Space".into(),
        at,
        callout: Some(7),
        image: "PLA_Tython".into(),
        movie: "bwaui_gmpoi_test".into(),
        zones,
    };
    let mut places = vec![
        place(
            1,
            "Tython",
            Vec2::new(800.0, 400.0),
            vec![
                zone(10, "Tython", Vec2::new(350.0, 350.0), true),
                zone(11, "Ruins", Vec2::new(700.0, 700.0), false),
            ],
        ),
        place(
            2,
            "Hoth",
            Vec2::new(950.0, 500.0),
            vec![zone(20, "Hoth", Vec2::new(500.0, 500.0), true)],
        ),
        place(
            3,
            "Fleet",
            Vec2::new(1_100.0, 400.0),
            vec![zone(30, "Fleet", Vec2::new(500.0, 500.0), true)],
        ),
    ];
    places[0].zones[0].missions.push(MissionInfo {
        id: 1,
        title: "The Hero of Tython".into(),
        kinds: MISSION_CLASS,
        complete: false,
    });
    places[2].zones[0].icon = 3;
    MapData {
        regions: vec![
            region(5, "mc_regionHuttSpace"),
            region(6, "mc_regionWildSpace"),
        ],
        places,
        player: "Hero".into(),
        credits: 1_000,
        ..Default::default()
    }
}

/// A window on the game's own movies, or `None` without the game.
fn live(size: Vec2) -> Option<GalaxyWindow> {
    static INSTALL: OnceLock<Option<Arc<tor_vfs::Install>>> = OnceLock::new();
    let install = INSTALL.get_or_init(|| {
        let root = tor_vfs::Install::find()?;
        tor_vfs::Install::open(&root).ok().map(Arc::new)
    });
    let Some(install) = install else {
        eprintln!("skipping a galaxy map test: no SWTOR install found");
        return None;
    };
    let mut window = window_for_tests(install.clone(), size).expect("read the map's movies");
    window.set_data(Arc::new(data()));
    run_for_tests(&mut window, 3.0);
    window.take_actions();
    Some(window)
}

fn target(window: &GalaxyWindow, id: MapTargetId) -> Option<MapTarget> {
    window.targets().into_iter().find(|target| target.id == id)
}

fn middle(window: &GalaxyWindow, id: MapTargetId) -> Vec2 {
    match target(window, id) {
        Some(target) => target.rect.center(),
        None => panic!("{id:?} cannot be pressed in {:?}", window.view()),
    }
}

fn click(window: &mut GalaxyWindow, id: MapTargetId) -> Vec<MapAction> {
    let at = middle(window, id);
    window.take_actions();
    window.input(MapInput::Move(at));
    window.input(MapInput::Press(at));
    window.input(MapInput::Release(at));
    run_for_tests(window, 1.0);
    window.take_actions()
}

/// A point over the map where no part takes the pointer.
fn empty_point(window: &mut GalaxyWindow) -> Vec2 {
    for x in (200..1_700).step_by(50) {
        window.set_mouse(Vec2::new(x as f32, 300.0));
        if window.part_at_mouse().is_none() && window.wheel_reaches_map() {
            return window.scene.mouse;
        }
    }
    panic!("the whole map is covered");
}

#[test]
fn the_wheel_and_a_drag_move_the_live_map() {
    let Some(mut window) = live(SCREEN) else {
        return;
    };
    let still = |zoomed| MapView::Galaxy {
        zoomed,
        moving: false,
    };
    assert_eq!(window.view(), still(false));
    assert!(target(&window, MapTargetId::Place(1)).is_some());
    assert!(target(&window, MapTargetId::Place(3)).is_some());
    assert!(
        target(&window, MapTargetId::Place(2)).is_none(),
        "an ordinary place is only a dot on the whole map"
    );
    let region = |window: &GalaxyWindow, id| target(window, MapTargetId::Region(id));
    assert!(!region(&window, 5).expect("Hutt Space").disabled);
    assert!(region(&window, 6).is_none_or(|region| region.disabled));

    window.input(MapInput::Wheel(middle(&window, MapTargetId::Place(1)), 1.0));
    assert!(matches!(
        window.view(),
        MapView::Galaxy {
            zoomed: true,
            moving: true
        }
    ));
    run_for_tests(&mut window, 10.0);
    assert_eq!(window.view(), still(true));
    assert!(target(&window, MapTargetId::Place(2)).is_some());
    assert!(region(&window, 5).is_none());

    let before = middle(&window, MapTargetId::Place(1));
    let from = empty_point(&mut window);
    window.input(MapInput::Press(from));
    for step in 1..=4 {
        window.input(MapInput::Move(from - Vec2::new(20.0 * step as f32, 0.0)));
        run_for_tests(&mut window, 0.1);
    }
    window.input(MapInput::Release(from - Vec2::new(80.0, 0.0)));
    run_for_tests(&mut window, 10.0);
    let moved = middle(&window, MapTargetId::Place(1)).x - before.x;
    assert!(moved < -40.0, "the map moved by {moved}");
    assert_eq!(window.view(), still(true));
}

#[test]
fn a_click_on_a_region_zooms_the_live_map() {
    let Some(mut window) = live(SCREEN) else {
        return;
    };
    let rect = target(&window, MapTargetId::Region(5)).unwrap().rect;
    // The region's own shape does not fill its box.
    let mut found = None;
    for i in 0..400 {
        let share = Vec2::new((i % 20) as f32 + 0.5, (i / 20) as f32 + 0.5) / 20.0;
        window.set_mouse(rect.min + rect.size() * share);
        if matches!(window.part_at_mouse(), Some(Part::Region(_))) {
            found = Some(window.scene.mouse);
            break;
        }
    }
    let at = found.expect("the region takes the pointer somewhere");
    window.input(MapInput::Move(at));
    window.input(MapInput::Press(at));
    window.input(MapInput::Release(at));
    assert!(
        window
            .take_actions()
            .contains(&MapAction::Sound(SOUND_REGION))
    );
    run_for_tests(&mut window, 10.0);
    assert_eq!(window.motion.scale, 200.0);
    window.take_actions();
    window.cancel();
    assert_eq!(window.take_actions(), [MapAction::Close]);
}

#[test]
fn a_trip_goes_through_the_live_close_view() {
    let Some(mut window) = live(SCREEN) else {
        return;
    };
    let at = middle(&window, MapTargetId::Place(1));
    window.input(MapInput::Move(at));
    let tooltip = window.scene.tooltip_text().expect("a tooltip").to_string();
    assert!(tooltip.contains("The Hero of Tython"), "{tooltip}");
    window.input(MapInput::Press(at));
    let place = |zone| MapView::Place {
        area: 1,
        zone: Some(zone),
    };
    assert_eq!(window.view(), place(10), "the press opens the close view");
    assert_eq!(window.scene.tooltip_text(), None);
    window.input(MapInput::Release(at));
    assert!(
        window
            .take_actions()
            .contains(&MapAction::Sound(SOUND_PLACE))
    );
    run_for_tests(&mut window, 2.0);

    click(&mut window, MapTargetId::Zone(11));
    assert_eq!(window.view(), place(11));
    assert!(target(&window, MapTargetId::Travel).unwrap().disabled);
    let actions = click(&mut window, MapTargetId::Travel);
    assert!(!actions.iter().any(|a| matches!(a, MapAction::Travel(_))));

    click(&mut window, MapTargetId::Zone(10));
    assert!(!target(&window, MapTargetId::Travel).unwrap().disabled);
    let actions = click(&mut window, MapTargetId::Travel);
    assert!(actions.contains(&MapAction::Travel(10)), "{actions:?}");

    window.cancel();
    assert!(matches!(window.view(), MapView::Galaxy { .. }));
    let sound = MapAction::Sound(SOUND_LEAVE_PLACE);
    assert_eq!(window.take_actions(), [sound]);
    window.cancel();
    assert_eq!(window.take_actions(), [MapAction::Close]);
}

#[test]
fn every_live_button_does_its_work() {
    for size in [SCREEN, Vec2::new(1280.0, 800.0), Vec2::new(3840.0, 2160.0)] {
        let Some(mut window) = live(size) else {
            return;
        };
        let actions = click(&mut window, MapTargetId::WorldMap);
        assert!(actions.contains(&MapAction::WorldMap), "{size} {actions:?}");
        let actions = click(&mut window, MapTargetId::Ship);
        assert!(actions.contains(&MapAction::Ship), "{size} {actions:?}");
        let actions = click(&mut window, MapTargetId::Exit);
        assert!(actions.contains(&MapAction::Close), "{size} {actions:?}");

        window.open_at(20);
        let hoth = MapView::Place {
            area: 2,
            zone: Some(20),
        };
        assert_eq!(window.view(), hoth);
        run_for_tests(&mut window, 2.0);
        click(&mut window, MapTargetId::Back);
        assert!(matches!(window.view(), MapView::Galaxy { .. }));
    }
}

#[test]
fn a_gamepad_presses_the_same_live_parts() {
    let Some(mut window) = live(SCREEN) else {
        return;
    };
    window.activate(&MapTargetId::Place(2));
    assert!(
        matches!(window.view(), MapView::Galaxy { .. }),
        "a dot cannot be pressed"
    );
    window.zoom(1.0);
    run_for_tests(&mut window, 10.0);
    window.activate(&MapTargetId::Place(2));
    assert!(matches!(window.view(), MapView::Place { area: 2, .. }));
    window.take_actions();
    window.activate(&MapTargetId::Travel);
    assert!(window.take_actions().contains(&MapAction::Travel(20)));
    window.activate(&MapTargetId::Back);
    assert!(matches!(window.view(), MapView::Galaxy { .. }));
}

#[test]
fn new_contents_reach_the_open_live_window() {
    let Some(mut window) = live(SCREEN) else {
        return;
    };
    let mut new = data();
    new.in_combat = true;
    new.places[1].zones[0].events.push(EventInfo {
        kind: 1 << 19,
        icon: 1,
        title: "Invasion".into(),
        seconds_left: 1_200,
        ..Default::default()
    });
    window.set_data(Arc::new(new.clone()));
    assert!(
        target(&window, MapTargetId::Place(2)).is_some(),
        "a galactic event shows the whole icon"
    );
    window.open_at(2);
    run_for_tests(&mut window, 2.0);
    let planet = window.planet.as_ref().expect("the close view");
    let hud = planet.hud();
    assert!(
        window
            .scene
            .find(hud, "cntCodexAndEvents.cntEvents.lst")
            .is_some()
    );
    let title = window.scene.find(hud, "tfPOI").expect("the title");
    assert!(window.scene.stage.text_size(title).x > 0.0);
    let parts = window.pointer_clips();
    let row = Part::Planet(PlanetPart::Row(0));
    assert!(parts.iter().any(|(_, part)| *part == row));

    // A place that goes away closes its view.
    new.places.remove(1);
    window.set_data(Arc::new(new));
    assert!(matches!(window.view(), MapView::Galaxy { .. }));
}

/// The shapes that the window draws now.
fn shapes(window: &mut GalaxyWindow) -> Vec<ShapeId> {
    let list = window.draw();
    let shape = |op: &DrawOp| match op {
        DrawOp::Shape { shape, .. } => Some(*shape),
        _ => None,
    };
    list.ops.iter().filter_map(shape).collect()
}

#[test]
fn each_class_has_its_own_live_ship() {
    let Some(mut window) = live(SCREEN) else {
        return;
    };
    // Nothing else changes, because no frame passes between the pictures.
    let unset = shapes(&mut window);
    let mut seen: Vec<Vec<ShapeId>> = Vec::new();
    for ship in [
        "agent",
        "bountyhunter",
        "jedi",
        "sith",
        "smuggler",
        "trooper",
    ] {
        window.set_data(Arc::new(MapData { ship, ..data() }));
        let shown = shapes(&mut window);
        assert!(!seen.contains(&shown), "{ship} looks like another class");
        seen.push(shown);
    }
    assert_eq!(seen[0], unset, "the movie starts with the agent's ship");
    window.set_data(Arc::new(data()));
    assert_eq!(shapes(&mut window), seen[5], "no class keeps the old ship");
}

#[test]
fn the_mission_tracker_highlights_a_live_place() {
    let Some(mut window) = live(SCREEN) else {
        return;
    };
    let state = |window: &GalaxyWindow, place: usize| {
        let place = &window.places[place];
        place.look.button.state_frame()
    };
    let roll_over = [MapAction::Sound(SOUND_ROLL_OVER)];

    // The second place by its landing zone, and then the first by its own id.
    window.highlight(Some(20));
    assert_eq!(state(&window, 1), "hoverState");
    assert_eq!(state(&window, 0), "defaultState");
    assert_eq!(window.take_actions(), roll_over);
    assert_eq!(window.scene.tooltip_text(), None);
    window.highlight(Some(1));
    assert_eq!(window.take_actions(), roll_over);
    run_for_tests(&mut window, 1.0);
    assert_eq!(state(&window, 0), "hoverState", "the look stays");

    window.highlight(None);
    assert_eq!(state(&window, 0), "defaultState");
    assert_eq!(state(&window, 1), "defaultState");
    window.take_actions();

    window.highlight(Some(99));
    window.places[0].look.button.disabled = true;
    window.highlight(Some(1));
    assert_eq!(state(&window, 0), "disabledState");
    window.places[0].look.button.disabled = false;
    window.highlight(None);
    window.open_at(2);
    window.highlight(Some(1));
    assert_eq!(state(&window, 0), "defaultState", "only in the galaxy view");
    assert!(window.take_actions().is_empty());
}
