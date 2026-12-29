use fmt_swtor::gom::fields::Field;
use swtor_world::catalog::PrototypeSource;

use super::*;
use crate::hydra::{ACTOR_OBJECT_SELF, Action, ActionBlock, Event, Group, Script};
use crate::placeables::{DynPieceState, placeable_meta};

fn fields(pairs: Vec<(u64, Value)>) -> Fields {
    Fields {
        header_ids: Vec::new(),
        class: 0,
        fields: object(pairs),
    }
}

fn object(pairs: Vec<(u64, Value)>) -> Vec<Field> {
    pairs
        .into_iter()
        .map(|(id, value)| Field { id, kind: 0, value })
        .collect()
}

fn text(s: &str) -> Value {
    Value::Str(s.into())
}

const REPUBLIC_50: User = User {
    level: 50,
    republic: Some(true),
    instigator: true,
};

fn row(from: &str, to: &str, hook: Option<&str>) -> Transition {
    Transition {
        from: from.into(),
        to: to.into(),
        hook: hook.map(str::to_string),
        event: hook.map(|_| HookEvent::default()),
    }
}

#[test]
fn use_rules_are_read_from_a_record() {
    let rules = read_use_rules(&fields(vec![
        (PLC_USE_DISTANCE, Value::Float(1.5)),
        (PLC_REQUIRED_LEVEL, Value::Int(25)),
        (PLC_FACTION, Value::Int(faction_id(true))),
        (PLC_INSTIGATOR_ONLY, Value::Bool(true)),
        (PLC_CODEX, Value::Ref(77)),
        (PLC_PARTIAL_LOOT_TIME, Value::Time(120_000)),
        (PLC_LOOT_STATE, text("Looting")),
    ]));
    assert_eq!(rules.reach_m, Some(15.0));
    assert_eq!(rules.required_level, Some(25));
    assert_eq!(rules.faction, Some(faction_id(true)));
    assert!(rules.instigator_only);
    assert_eq!(rules.codex_id, Some(77));
    assert_eq!(rules.partial_loot_ms, Some(120_000));
    assert_eq!(rules.loot_state.as_deref(), Some("Looting"));
    assert_eq!(read_use_rules(&fields(vec![])), UseRules::default());
}

#[test]
fn a_tiny_use_distance_still_reaches_past_the_players_own_body() {
    let rules = read_use_rules(&fields(vec![(PLC_USE_DISTANCE, Value::Float(0.035))]));
    assert_eq!(rules.reach_m, Some(SHORTEST_REACH_M));
}

#[test]
fn a_player_below_the_required_level_is_refused() {
    let rules = UseRules {
        required_level: Some(25),
        ..Default::default()
    };
    let low = User {
        level: 24,
        ..REPUBLIC_50
    };
    assert_eq!(rules.may_use(low), Err(Refusal::Level(25)));
    assert_eq!(
        Refusal::Level(25).to_string(),
        "You must be level 25 to use this."
    );
    assert_eq!(rules.may_use(User { level: 25, ..low }), Ok(()));
}

#[test]
fn only_the_other_sides_objects_are_refused() {
    let of = |faction| UseRules {
        faction,
        ..Default::default()
    };
    let empire = of(Some(faction_id(false)));
    assert_eq!(empire.may_use(REPUBLIC_50), Err(Refusal::OtherSide(false)));
    let imperial = User {
        republic: Some(false),
        ..REPUBLIC_50
    };
    assert_eq!(empire.may_use(imperial), Ok(()));
    // A neutral object, and a player whose side is not known.
    assert_eq!(of(Some(1)).may_use(REPUBLIC_50), Ok(()));
    let unknown = User {
        republic: None,
        ..REPUBLIC_50
    };
    assert_eq!(empire.may_use(unknown), Ok(()));
}

#[test]
fn an_instigators_object_is_refused_to_everyone_else() {
    let rules = UseRules {
        instigator_only: true,
        ..Default::default()
    };
    assert_eq!(rules.may_use(REPUBLIC_50), Ok(()));
    let other = User {
        instigator: false,
        ..REPUBLIC_50
    };
    assert_eq!(rules.may_use(other), Err(Refusal::NotInstigator));
}

/// A script with one event of one group, whose blocks start at the given
/// seconds.
fn script_with(event: &str, blocks: Vec<(f32, Vec<Action>)>) -> Script {
    let action_blocks = blocks
        .into_iter()
        .map(|(action_time, actions)| ActionBlock {
            action_time,
            actions,
        })
        .collect();
    Script {
        events: vec![Event {
            name: event.into(),
            groups: vec![Group {
                action_blocks,
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn action(name: &str, arg: &str) -> Action {
    Action {
        name: name.into(),
        arg: arg.into(),
        subject_key: Some(ACTOR_OBJECT_SELF),
        ..Default::default()
    }
}

#[test]
fn a_rows_event_is_read_for_what_it_does_to_its_object() {
    let does = |hook: &str, blocks| {
        let mut transitions = Transitions {
            script: Some("hyd.test".into()),
            rows: vec![row("Closed", "Open", Some("On Custom:Closed-Open"))],
            ..Default::default()
        };
        transitions.read_events(&script_with(hook, blocks));
        transitions
            .hook(Some("Closed"), "Open")
            .map(|hook| (hook.does.sets_state, hook.does.last_ms))
    };
    let event = "On Custom:Closed-Open";
    let set = || action("Set Dynamic Placeable State", "Open");
    assert_eq!(does("On Custom:Other", vec![(0.0, vec![set()])]), None);
    let animates = vec![(0.0, vec![action("Play Animation", "mag.doors.open")])];
    assert_eq!(does(event, animates), Some((false, 0)));
    assert_eq!(does(event, vec![(0.0, vec![set()])]), Some((true, 0)));
    let waits = vec![(1.0, vec![action("Wait", "2"), set()])];
    assert_eq!(does(event, waits), Some((true, 3_000)));
    let ignored = Action {
        ignored: true,
        ..set()
    };
    let others = Action {
        subject_key: Some(crate::hydra::ACTOR_INSTIGATOR),
        ..set()
    };
    assert_eq!(
        does(event, vec![(0.0, vec![ignored, others])]),
        Some((false, 0))
    );
    let asks = vec![(0.0, vec![action("Transition to State", "Open")])];
    assert_eq!(does(event, asks), Some((true, 0)));
}

#[test]
fn a_transition_is_found_by_both_of_its_states() {
    let mut transitions = read_transitions(&fields(vec![
        (DYN_TRANSITION_SCRIPT, Value::Ref(9)),
        (
            DYN_TRANSITIONS,
            Value::List(vec![
                Value::Object(object(vec![
                    (TRANSITION_START, text("Closed")),
                    (TRANSITION_END, text("Open")),
                    (TRANSITION_HOOK, text("On Custom:Open")),
                ])),
                Value::Object(object(vec![
                    (TRANSITION_START, text("Open")),
                    (TRANSITION_END, text("Closed")),
                ])),
            ]),
        ),
    ]));
    assert_eq!(transitions.script_id, Some(9));
    transitions.script = Some("hyd.door".into());
    // The script is not known to have the event yet.
    assert_eq!(transitions.hook(Some("closed"), "OPEN"), None);
    transitions.read_events(&script_with("On Custom:Open", vec![]));
    assert_eq!(
        transitions.hook(Some("closed"), "OPEN"),
        Some(Hook {
            script: "hyd.door",
            event: "On Custom:Open",
            does: HookEvent::default(),
        })
    );
    // A row without an event, a change with no row, and no known start.
    assert_eq!(transitions.hook(Some("Open"), "Closed"), None);
    assert_eq!(transitions.hook(Some("Locked"), "Open"), None);
    assert_eq!(transitions.hook(None, "Open"), None);
}

#[test]
fn a_door_goes_to_its_other_side_and_back() {
    let meta = PlaceableMeta {
        start_state: Some("Sealed".into()),
        end_state: Some("Ajar".into()),
        door_states: HashMap::from([("sealed".into(), DOOR_CLOSED), ("ajar".into(), DOOR_OPEN)]),
        ..Default::default()
    };
    let after = |current| meta.state_after_use("plc.door", UsedAs::Door, Some(current));
    assert_eq!(after("Sealed").as_deref(), Some("Ajar"));
    assert_eq!(after("Ajar").as_deref(), Some("Sealed"));
    assert_eq!(after("Unheard of"), None);
}

#[test]
fn an_object_goes_to_its_end_state_unless_its_script_moves_it() {
    let mut meta = PlaceableMeta {
        end_state: Some("Off".into()),
        ..Default::default()
    };
    let after = |meta: &PlaceableMeta, used_as, current| {
        meta.state_after_use("plc.lever", used_as, Some(current))
    };
    assert_eq!(after(&meta, UsedAs::Object, "On").as_deref(), Some("Off"));
    assert_eq!(after(&meta, UsedAs::Object, "off"), None);
    meta.script_sets_state = true;
    assert_eq!(after(&meta, UsedAs::Object, "On"), None);
    meta.rules.loot_state = Some("Looting".into());
    assert_eq!(
        after(&meta, UsedAs::Container, "Closed").as_deref(),
        Some("Looting")
    );
}

#[test]
fn a_state_the_record_leaves_out_cannot_be_used() {
    let meta = PlaceableMeta {
        start_state: Some("Idle".into()),
        end_state: Some("Off".into()),
        rules: UseRules {
            loot_state: Some("Looting".into()),
            ..Default::default()
        },
        usable_states: HashMap::from([("on".into(), true)]),
        ..Default::default()
    };
    assert_eq!(meta.usable_in("On"), Some(true));
    assert_eq!(meta.usable_in("Off"), Some(false));
    assert_eq!(meta.usable_in("Idle"), None);
    assert_eq!(meta.usable_in("Looting"), Some(true));
    assert_eq!(PlaceableMeta::default().usable_in("Off"), None);
}

#[test]
fn an_objects_own_state_goes_before_its_records() {
    let mut states = HashMap::from([("plc.crate".to_string(), "Closed".to_string())]);
    states.insert(object_key("plc.crate", 7), "Open".into());
    let of = |id| object_state(&states, "plc.crate", id).map(String::as_str);
    assert_eq!(of(Some(7)), Some("Open"));
    assert_eq!(of(Some(8)), Some("Closed"));
    assert_eq!(of(None), Some("Closed"));
    assert!(is_object_of("plc.crate#7", "plc.crate"));
    assert!(!is_object_of("plc.crate", "plc.crate"));
    assert!(!is_object_of("plc.crate_2#7", "plc.crate"));
}

#[test]
fn a_repeated_model_is_told_apart_by_its_row() {
    let shows = |on: bool| {
        let entry = if on {
            object(vec![(1, Value::Int(1))])
        } else {
            vec![]
        };
        Value::Map(vec![(text("On"), Value::Object(entry))])
    };
    let piece = |on: bool| {
        Value::Object(object(vec![
            (crate::placeables::DYN_VISUAL, text("/art/egg.gr2")),
            (crate::placeables::DYN_OBJECT_STATES, shows(on)),
        ]))
    };
    let pieces = crate::placeables::piece_states(&fields(vec![(
        crate::placeables::DYN_OBJECT_LIST,
        Value::List(vec![piece(true), piece(true), piece(false)]),
    )]));
    let names: Vec<_> = pieces.iter().map(|p| p.visual.as_deref()).collect();
    assert_eq!(
        names,
        [
            Some("/art/egg.gr2"),
            Some("/art/egg.gr2"),
            Some("/art/egg.gr2#2")
        ]
    );
    let meta = PlaceableMeta {
        piece_states: pieces,
        ..Default::default()
    };
    assert!(meta.shows_piece("/art/egg.gr2", Some("On")));
    assert!(!meta.shows_piece("/art/egg.gr2#2", Some("On")));
}

/// The state a script's event sets on the object that runs it.
fn state_set_by(source: &dyn PrototypeSource, script: &str, event: &str) -> Option<String> {
    let fields = source.fields_by_name(script).ok()?;
    let script = crate::hydra::read(script, &fields.fields);
    script
        .event_named(event)?
        .groups
        .iter()
        .flat_map(|group| &group.actions)
        .find(|a| {
            ["Set Dynamic Placeable State", "Transition to State"]
                .iter()
                .any(|name| a.name.trim().eq_ignore_ascii_case(name))
        })
        .map(|a| a.arg.trim().to_string())
}

/// Objects of the game's data, each followed from who may use it to the
/// state its own transition script leaves it in.
#[test]
fn real_objects_follow_their_records_from_use_to_final_state() {
    let Some(install) =
        tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
    else {
        eprintln!("skipped: no game install");
        return;
    };
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let read = |record: &str| {
        let fields = source.fields_by_name(record).expect(record);
        let mut meta = placeable_meta(&source, &fields);
        meta.name_records(&mut |id| source.fields_and_name_by_id(id).ok().map(|(n, _)| n));
        if let Some(name) = meta.transitions.script.clone() {
            let fields = source.fields_by_name(&name).expect("a script");
            let script = crate::hydra::read(&name, &fields.fields);
            meta.transitions.read_events(&script);
        }
        meta
    };
    // Plays one change as the game does: the event the row names, and then
    // the state that event sets.
    let play = |meta: &PlaceableMeta, from: &str, to: &str| {
        let hook = meta.transitions.hook(Some(from), to).expect("a transition");
        assert!(hook.does.sets_state);
        state_set_by(&source, hook.script, hook.event).expect("a state")
    };
    let shown = |meta: &PlaceableMeta, state: &str| {
        meta.piece_states
            .iter()
            .filter(|p: &&DynPieceState| {
                p.shows_in_state(state)
                    && p.visual
                        .as_deref()
                        .is_some_and(|v| v.to_ascii_lowercase().contains(".gr2"))
            })
            .count()
    };

    // A treasure chest needs level 25, is looted, and then goes away.
    let record = "plc.location.universal.treasure_chests.medium.treasure_medium_lvl_28_29";
    let chest = read(record);
    let level = |level| User {
        level,
        ..REPUBLIC_50
    };
    assert_eq!(chest.rules.may_use(level(24)), Err(Refusal::Level(25)));
    assert_eq!(chest.rules.may_use(level(25)), Ok(()));
    assert_eq!(chest.rules.reach_m, Some(2.0));
    let looting = chest
        .state_after_use(record, UsedAs::Container, Some("Closed"))
        .expect("a loot state");
    assert_eq!(play(&chest, "Closed", &looting), "Looting");
    let end = chest.end_state.clone().expect("an end state");
    assert_eq!(play(&chest, "Looting", &end), "Open");
    assert_eq!(chest.rules.partial_loot_ms, Some(120_000));
    assert!(chest.despawn_on_use);
    assert_eq!(chest.despawn_time_ms, Some(15_000));

    // A planet's sign gives a codex entry and never changes.
    let record = "plc.codex.lore.tatooine.history_of_tatooine_imp";
    let sign = read(record);
    assert_eq!(sign.rules.reach_m, Some(15.0));
    assert_eq!(
        sign.rules.codex.as_deref(),
        Some("cdx.lore.tatooine.history_of_tatooine")
    );
    assert_eq!(
        sign.state_after_use(record, UsedAs::Object, Some("Attached")),
        None
    );

    // The rod is taken: its models go at once and the object 5 s later.
    let record = "plc.location.korriban.class.sith_sorcerer.a_map_for_the_future.rod_of_despair";
    let rod = read(record);
    let end = rod
        .state_after_use(record, UsedAs::Object, Some("On"))
        .expect("an end state");
    assert_eq!(play(&rod, "On", &end), "Off");
    assert_eq!(rod.despawn_time_ms, Some(5_000));
    assert!(shown(&rod, "On") > 0);
    assert_eq!(shown(&rod, "Off"), 0);
    assert_eq!(rod.usable_in("Off"), Some(false));

    // Bait is planted on the crate, which then shows a carcass as well.
    let record = "plc.location.korriban.world.brains_of_the_beast.bait_crate";
    let bait = read(record);
    let end = bait
        .state_after_use(record, UsedAs::Object, Some("On"))
        .expect("an end state");
    assert_eq!(play(&bait, "On", &end), "Planted");
    assert_eq!(shown(&bait, "Planted"), shown(&bait, "On") + 1);
    assert_eq!(bait.despawn_time_ms, Some(30_000));

    // A locked door opens, and its record then lets nobody close it.
    let record = "plc.location.ord_mantell.class.trooper.mannett_point.dynamic_med_bay_door";
    let door = read(record);
    assert_eq!(door.closed_in(record, "Locked"), Some(true));
    let open = door
        .state_after_use(record, UsedAs::Door, Some("Locked"))
        .expect("an open state");
    assert_eq!(play(&door, "Locked", &open), "Open");
    assert_eq!(door.closed_in(record, "Open"), Some(false));
    assert_eq!(door.usable_in("Open"), Some(false));

    // This door's event only plays animations, so the state is set for it.
    let cave = read("plc.exp.01.makeb.world.imperial.hub_2.the_specialists.tech_cave_door");
    let hook = cave
        .transitions
        .hook(Some("Closed"), "Open")
        .expect("a transition");
    assert_eq!(hook.event, "On Custom:Closed-Open");
    assert_eq!(hook.does, HookEvent::default());

    // This projector's event asks for the very change it plays.
    let projector =
        read("plc.location.flashpoint.shared.ilum.event.station_hangars.arkis_holoprojector");
    let hook = projector
        .transitions
        .hook(Some("On"), "Off")
        .expect("a transition");
    assert_eq!(hook.event, "On Custom:On-Off");
    assert!(hook.does.sets_state);
    assert_eq!(
        state_set_by(&source, hook.script, hook.event).as_deref(),
        Some("Off")
    );
}
