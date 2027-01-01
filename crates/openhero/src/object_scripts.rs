//! What using an object does when it has a script (a `hyd.…` record that its
//! spawner or its own `plc.…` record names): the script's "On Use" groups are tried in
//! order against the character's quest log, and the first whose conditions
//! hold runs. Its conversation plays (the Jedi Temple's council door plays
//! Master Orgus Din's council scene for a Knight reporting to the Council;
//! the supply crate in his chambers plays his call) and the quest variables
//! it sets are set. The use itself counts for the missions naming the
//! object when that conversation is played to its end
//! (`story::follow_conversations`), so the mission moves as the scene does.

use bevy::prelude::*;
use swtor_world::catalog::{InstallSource, PrototypeCatalog, PrototypeSource};
use swtor_world::hydra::{self, Script};

use crate::Game;

/// The script an object's record runs when used, if it names one.
fn program_of(
    catalog: &PrototypeCatalog,
    install: &tor_vfs::Install,
    record: &str,
) -> Option<Script> {
    let source = InstallSource { catalog, install };
    let fields = source.fields_by_name(record).ok()?;
    let id = match swtor_world::catalog::field(&fields, swtor_world::catalog::PLACEABLE_PROGRAM) {
        Some(fmt_swtor::gom::fields::Value::Ref(id)) if *id != 0 => *id,
        _ => return None,
    };
    let (name, fields) = source.fields_and_name_by_id(id).ok()?;
    Some(hydra::read(&name, &fields.fields))
}

/// The script of the object of `record` that stands at `at`, as the area read
/// it. Its spawner can give it another one than its record names.
fn placed_script(g: &Game, record: &str, at: [f32; 3]) -> Option<Script> {
    let object = g
        .interactables
        .iter()
        .find(|i| i.record == record && i.position == at)?;
    g.object_scripts
        .get(&object.id)
        .map(|script| (**script).clone())
}

/// Filters `actions` into the slice to pass to `hydra_runner::enqueue`,
/// removing `Set Quest State`, quest-variable assignments already applied
/// synchronously, and any non-delayed or already-blocked conversation actions.
/// Returns `(remaining_actions, enqueued_conversation, hold_player)`. The player
/// is held while the screen goes black, while the script moves them, and while a
/// conversation is still to come. A script that only waits lets them walk on.
fn filter_enqueued_actions(
    actions: &[hydra::Action],
    talk_was_open: bool,
) -> (Vec<hydra::Action>, bool, bool) {
    let mut remaining = Vec::new();
    let mut enqueued_cnv = false;
    let mut delayed = false;

    for a in actions {
        let lower = a.name.trim().to_ascii_lowercase();
        let is_delay_or_travel = matches!(
            lower.as_str(),
            "wait" | "fade to black" | "teleport to" | "travel to" | "travel to via path"
        );
        if is_delay_or_travel {
            delayed = true;
        }
        if lower == "set quest state" {
            continue;
        }
        if matches!(lower.as_str(), "=" | "+=" | "-=")
            && a.subject.as_ref().and_then(|s| s.id).is_some()
        {
            continue;
        }
        let is_cnv = a.name.contains("Conversation") && a.arg.starts_with("cnv.");
        if is_cnv {
            if talk_was_open || !delayed {
                continue;
            }
            enqueued_cnv = true;
        }
        remaining.push(a.clone());
    }

    let hold_player = enqueued_cnv
        || remaining.iter().any(|a| {
            let n = a.name.trim();
            n.eq_ignore_ascii_case("Fade to Black") || n.eq_ignore_ascii_case("Teleport To")
        });

    (remaining, enqueued_cnv, hold_player)
}

/// Runs the "On Interact" event of an object's or NPC's Hydra script when the
/// player interacts with it.
pub(crate) fn run_on_interact(
    record: &str,
    area_id: &str,
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    self_pos: Option<[f32; 3]>,
) {
    let Some(script) = program_of(catalog, install, record) else {
        return;
    };
    if script.event_named("On Interact").is_none() {
        return;
    }
    let ctx = crate::hydra_runner::ActorContext {
        self_actor: Some(record.to_string()),
        object_self: Some(record.to_string()),
        instigator: Some("player".to_string()),
        phase_owner: Some("player".to_string()),
        self_pos,
        ..Default::default()
    };
    crate::hydra_runner::enqueue_event(&script.name, "On Interact", area_id, false, ctx);
}

/// Runs the "On Use" of the object `record` for the player. Returns `true`
/// whenever a conversation opens immediately or is enqueued by the script,
/// whose end then counts the use. `self_pos` is where the object stands, which
/// tells its script which of several placed copies are its own.
pub(crate) fn run_on_use(
    g: &mut Game,
    record: &str,
    area_id: &str,
    missions: &swtor_world::quests::Missions,
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    self_pos: Option<[f32; 3]>,
) -> bool {
    let Some(script) = self_pos
        .and_then(|at| placed_script(g, record, at))
        .or_else(|| program_of(catalog, install, record))
    else {
        return false;
    };
    run_script_on_use(
        g,
        record,
        area_id,
        &script,
        missions,
        Some(install),
        Some(catalog),
        self_pos,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_script_on_use(
    g: &mut Game,
    record: &str,
    area_id: &str,
    script: &Script,
    missions: &swtor_world::quests::Missions,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&PrototypeCatalog>,
    self_pos: Option<[f32; 3]>,
) -> bool {
    // An object a group uses together runs "On Party Gathered" once all
    // are at it; alone, the player is the whole party.
    let Some(on_use) = script
        .event_named("On Use")
        .or_else(|| script.event_named("On Party Gathered"))
    else {
        return false;
    };
    missions.mend_done_variables(&mut g.world.quests);
    let ctx = crate::hydra_runner::ActorContext {
        self_actor: Some(record.to_string()),
        object_self: Some(record.to_string()),
        instigator: Some("player".to_string()),
        phase_owner: Some("player".to_string()),
        self_pos,
        ..Default::default()
    };
    let eval_ctx =
        viewer_area::hydra_runner::conditions::EvalContext::in_play(g, area_id, ctx.clone());
    let Some(group) =
        crate::hydra_runner::select_group_with_ctx(script, on_use, &eval_ctx).cloned()
    else {
        info!("object script: {} ({record}): no group holds", script.name);
        return false;
    };
    info!(
        "object script: {} ({record}) runs {:?}",
        script.name,
        group
            .actions
            .iter()
            .map(|a| format!("{} {}", a.name, a.arg))
            .collect::<Vec<_>>()
    );
    // Leaving the conversation it plays undoes the use, so that the object can
    // be used again.
    if g.talk.is_none()
        && group
            .actions
            .iter()
            .any(viewer_area::area_triggers::is_conversation_action)
    {
        g.begin_scene();
    }
    // Its quest variable assignments first: the conversation it plays
    // reads them (which hologram statue was used).
    let assigned = {
        let log = &g.world.quests;
        group.assignments(|id| {
            log.variable(swtor_world::talk::quest_of_variable(id), id)
                .or_else(|| eval_ctx.starting_value(id))
                .unwrap_or(0)
        })
    };
    for (id, value) in assigned {
        g.world
            .quests
            .set_variable(swtor_world::talk::quest_of_variable(id), id, value);
    }
    for (quest, variable) in group.sets() {
        let changes = missions.record_hook(&mut g.world.quests, &quest, &variable);
        if !changes.is_empty() {
            crate::combat_input::report_mission_changes(g, missions, changes);
            crate::story::save_quests(g);
        }
    }

    let talk_was_open = g.talk.is_some();
    let mut opened_now = false;
    if !talk_was_open && let (Some(install), Some(catalog)) = (install, catalog) {
        for a in &group.actions {
            let lower = a.name.trim().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "wait" | "fade to black" | "teleport to" | "travel to" | "travel to via path"
            ) {
                break;
            }
            if !(a.name.contains("Conversation") && a.arg.starts_with("cnv.")) {
                continue;
            }
            let c = &a.arg;
            let on = a.subject.as_ref().map(|t| t.name.clone());
            // With the one the conversation is with: the spawner the action
            // names, else one shown whose conversation it is.
            let npc = on
                .and_then(|spawner| {
                    g.npcs
                        .iter()
                        .find(|n| !n.phased_out && n.record.eq_ignore_ascii_case(&spawner))
                        .map(|n| n.name.clone())
                })
                .or_else(|| crate::area_triggers::speaker_of(g, c).map(|n| n.name.clone()));
            info!("object script: plays {c} with {npc:?}");
            // A task no conversation can test is done by starting the talk, as
            // with an NPC's: the Tech Cache's scene is gated on the branches
            // its step leads into.
            let changes = missions.record_greeting(&mut g.world.quests, record);
            if !changes.is_empty() {
                crate::combat_input::report_mission_changes(g, missions, changes);
                crate::story::save_quests(g);
            }
            match npc {
                Some(npc) => viewer_talk::open_npc_conversation_with(
                    g,
                    &npc,
                    Some(c),
                    Some(install),
                    Some(catalog),
                ),
                None => viewer_talk::open_conversation_with(g, c, Some(install), Some(catalog)),
            }
            if g.talk.is_some() {
                g.talk_object = Some(record.to_string());
                opened_now = true;
                break;
            }
        }
    }

    let (remaining, enqueued_cnv, hold_player) =
        filter_enqueued_actions(&group.actions, talk_was_open);
    if !remaining.is_empty() {
        let talk_obj = enqueued_cnv.then(|| record.to_string());
        crate::hydra_runner::enqueue_actions_with_ctx(
            &script.name,
            remaining,
            area_id,
            hold_player,
            talk_obj,
            ctx.clone(),
        );
    }
    // In solo play the player is the full party: if the script authored both
    // `On Use` and `On Party Gathered`, fire `On Party Gathered` right after.
    if script.event_named("On Use").is_some() && script.event_named("On Party Gathered").is_some() {
        crate::hydra_runner::enqueue_event(&script.name, "On Party Gathered", area_id, false, ctx);
    }
    opened_now || enqueued_cnv
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::hydra::{Action, Condition, Event, Group, Term};

    fn act(name: &str, arg: &str, subj: Option<(&str, Option<u64>)>) -> Action {
        Action {
            name: name.into(),
            arg: arg.into(),
            subject: subj.map(|(n, id)| Term {
                name: n.into(),
                id,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn filter_enqueued_actions_prevents_double_quest_state_and_assignments() {
        let actions = vec![
            act("=", "2", Some(("qst.x.holo", Some(0xa1)))),
            act("Set Quest State", "qst.x.hook_use", None),
            act("Play Conversation", "cnv.x.council", None),
            act("Broadcast String", "Console unlocked", None),
            act(
                "Set Dynamic Placeable State",
                "Open",
                Some(("plc.x.door", None)),
            ),
        ];
        let (remaining, enqueued_cnv, hold_player) = filter_enqueued_actions(&actions, false);
        assert!(!enqueued_cnv);
        assert!(!hold_player);
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].name, "Broadcast String");
        assert_eq!(remaining[1].name, "Set Dynamic Placeable State");
    }

    #[test]
    fn filter_enqueued_actions_sets_hold_player_for_blocking_sequences_and_keeps_delayed_cnv() {
        let actions = vec![
            act("Fade to Black", "1.0", None),
            act("Wait", "1.0", None),
            act("Teleport To", "bridge_marker", None),
            act("Play Conversation", "cnv.x.after_fade", None),
        ];
        let (remaining, enqueued_cnv, hold_player) = filter_enqueued_actions(&actions, false);
        assert!(enqueued_cnv);
        assert!(hold_player);
        assert_eq!(remaining.len(), 4);

        // When a conversation is already open, delayed conversation is not enqueued.
        let (remaining_busy, enqueued_busy, hold_busy) = filter_enqueued_actions(&actions, true);
        assert!(!enqueued_busy);
        assert!(hold_busy);
        assert_eq!(remaining_busy.len(), 3);
    }

    /// The cages of Captured Padawans: the captive walks off and is gone after
    /// a few seconds, and the player need not stand and watch.
    #[test]
    fn a_script_that_only_waits_lets_the_player_walk_on() {
        let actions = vec![
            act("Wait", "2", None),
            act("Use Move Point", "1", Some(("npc.x.captive", None))),
            act("Wait", "5", None),
            act("Set Active", "false", Some(("spn.x.captive", None))),
        ];
        let (remaining, enqueued_cnv, hold_player) = filter_enqueued_actions(&actions, false);
        assert_eq!(remaining.len(), 4);
        assert!(!enqueued_cnv);
        assert!(!hold_player);

        // A conversation that comes after a wait still finds the player there.
        let actions = vec![
            act("Wait", "2", None),
            act("Play Conversation", "cnv.x.after_wait", None),
        ];
        let (_, enqueued_cnv, hold_player) = filter_enqueued_actions(&actions, false);
        assert!(enqueued_cnv && hold_player);
    }

    /// An object's script asks about more than the quest log. The script runner
    /// remembers the rest for it.
    #[test]
    fn an_objects_script_sees_what_the_script_runner_last_saw() {
        let _guard = viewer_area::hydra_runner::test_guard();
        const CHOICE: u64 = 0xa1_0070;
        let set = |value: &str| Group {
            actions: vec![act("=", value, Some(("qst.a.choice", Some(CHOICE))))],
            ..Default::default()
        };
        let script = Script {
            name: "hyd.test.event_console".into(),
            events: vec![Event {
                name: "On Use".into(),
                groups: vec![
                    Group {
                        conditions: vec![Condition {
                            op: "Is Event Active".into(),
                            value: "Test_Event".into(),
                            ..Default::default()
                        }],
                        ..set("1")
                    },
                    set("2"),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut game = crate::new_game(false);
        let missions = swtor_world::quests::Missions::from_list(vec![]);
        let mut world = World::new();
        let mut phases = openhero_state::phases::PhaseState::default();
        phases.0.active_world_events.insert("Test_Event".into());
        world.insert_resource(phases);
        viewer_area::hydra_runner::conditions::remember_surroundings(&world);

        run_script_on_use(
            &mut game,
            "plc.test.console",
            "1",
            &script,
            &missions,
            None,
            None,
            None,
        );
        let quest = swtor_world::talk::quest_of_variable(CHOICE);
        assert_eq!(game.world.quests.variable(quest, CHOICE), Some(1));
    }

    /// Two objects of one record, of which a spawner gave one a script.
    #[test]
    fn an_object_runs_the_script_of_its_own_place() {
        let mut game = crate::new_game(false);
        let object = |id, x| play::interact::Interactable {
            id,
            name: "console".into(),
            record: "plc.test.console".into(),
            kind: play::interact::InteractableKind::MissionObject,
            position: [x, 0.0, 0.0],
            bounds: None,
            reach_m: 2.0,
            channel_ms: 0,
            destroys: false,
            use_ability: None,
            restricted: false,
            closed: false,
            phased_out: false,
            collider_index: None,
        };
        game.interactables = vec![object(1, 0.0), object(2, 5.0)];
        let script = Script {
            name: "hyd.test.console".into(),
            ..Default::default()
        };
        game.object_scripts.insert(2, std::sync::Arc::new(script));
        let name = |x| placed_script(&game, "plc.test.console", [x, 0.0, 0.0]).map(|s| s.name);
        assert_eq!(name(0.0), None);
        assert_eq!(name(5.0).as_deref(), Some("hyd.test.console"));
    }

    #[test]
    fn select_group_uses_faction_and_explicit_conditions() {
        let script = Script {
            name: "hyd.test.on_use".into(),
            events: vec![Event {
                name: "On Use".into(),
                actions: vec![],
                groups: vec![
                    Group {
                        conditions: vec![Condition {
                            subject: None,
                            op: "Is Faction".into(),
                            value: "empire".into(),
                            negated: false,
                            ..Default::default()
                        }],
                        actions: vec![act("Broadcast String", "Empire only", None)],
                        any: false,
                        ..Default::default()
                    },
                    Group {
                        conditions: vec![Condition {
                            subject: None,
                            op: "Is Faction".into(),
                            value: "republic".into(),
                            negated: false,
                            ..Default::default()
                        }],
                        actions: vec![act("Broadcast String", "Republic only", None)],
                        any: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            toolbox: vec![],
            ..Default::default()
        };
        let log = sim::quests::Log::default();
        let rep = crate::hydra_runner::select_group(&script, &script.events[0], &log, Some(true))
            .unwrap();
        assert_eq!(rep.actions[0].arg, "Republic only");
        let imp = crate::hydra_runner::select_group(&script, &script.events[0], &log, Some(false))
            .unwrap();
        assert_eq!(imp.actions[0].arg, "Empire only");
    }
}
