//! The groups of an area that wait for a script, such as the crews of the
//! boarding pods on the Esseles.
//!
//! A spawner says in its record whether it starts by itself. One that does not
//! is brought by a mission step or by a script's "Set Active". OpenHero shows
//! a spawner it knows nothing more of, so the ones a script brings are looked
//! up here and kept back until their script runs.

use std::collections::{HashMap, HashSet};

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::SPN_HYDRA_SCRIPT;
use swtor_story::hydra::{self, Action, Script, SearchScope};
use swtor_world::areas::ParsedArea;
use swtor_world::catalog::{
    InstallSource, PLACEABLE_PROGRAM, PrototypeCatalog, SPN_AUTO_START, as_id, field,
    spawner_fields_from, spawner_script_from,
};
use swtor_world::spawners::{Spawner, SpawnerKind};

/// The script an `npc.` record names.
const NPC_HYDRA_SCRIPT: u64 = 0x4000_000a_4fa1_4a24;
/// The script an `enc.` record names.
const ENC_HYDRA_SCRIPT: u64 = 0x4000_000a_4fa1_4a26;

/// The events that happen because of something the player does, and that
/// OpenHero runs. A group brought by one of these is not there before it.
const PLAYER_EVENTS: [&str; 14] = [
    "on enter",
    "on exit",
    "on use",
    "on interact",
    "on loot",
    "on party gathered",
    "on perceive",
    "on enter combat",
    "on damaged",
    "on death",
    "on encounter aggro",
    "on encounter cleared",
    "on encounter leashed",
    "on custom",
];

/// What the scripts of an area say about bringing groups in, by the lower-case
/// names of the records they bring.
#[derive(Debug, Default, PartialEq, Eq)]
struct Brought {
    by_player: HashSet<String>,
    /// Brought by an event of another kind, such as a timer or a character's
    /// own arrival. The targets of staged fights are kept up this way. These
    /// are not kept back.
    otherwise: HashSet<String>,
}

/// The record a command brings in, if it does.
fn brings(action: &Action) -> Option<&str> {
    if action.ignored {
        return None;
    }
    let subject = action.subject.as_ref().map(|term| term.name.trim());
    let record = match action.name.trim().to_ascii_lowercase().as_str() {
        "set active" if !action.arg.trim().eq_ignore_ascii_case("false") => subject,
        "set active and owned" => subject,
        "activate" | "spawn" => subject.or(Some(action.arg.trim())),
        _ => None,
    };
    record.filter(|name| !name.is_empty())
}

impl Brought {
    fn read(&mut self, script: &Script) {
        for event in &script.events {
            let name = event.name.trim().to_ascii_lowercase();
            let name = name.split(':').next().unwrap_or(&name).trim_end();
            let by_player = PLAYER_EVENTS.contains(&name);
            let actions = event
                .actions
                .iter()
                .chain(event.groups.iter().flat_map(|group| &group.actions));
            for action in actions {
                let Some(record) = brings(action) else {
                    continue;
                };
                // Only one of several copies is brought. The others would need
                // a rule of their own.
                let one_copy = action
                    .subject
                    .as_ref()
                    .is_some_and(|term| term.search_scope == Some(SearchScope::TagNearest));
                let list = if by_player && !one_copy {
                    &mut self.by_player
                } else {
                    &mut self.otherwise
                };
                list.insert(record.to_ascii_lowercase());
            }
        }
    }

    /// Whether `record` is there only after something the player does.
    fn waits(&self, record: &str) -> bool {
        let record = record.to_ascii_lowercase();
        self.by_player.contains(&record) && !self.otherwise.contains(&record)
    }
}

/// The records among `starts` that do not start by themselves. An encounter
/// starts when the spawner of any of its slots does. A spawner whose record
/// cannot be read (`None`) counts as one that starts.
fn not_starting<'a>(starts: impl Iterator<Item = (&'a str, Option<bool>)>) -> HashSet<&'a str> {
    let mut by_record: HashMap<&str, bool> = HashMap::new();
    for (record, start) in starts {
        *by_record.entry(record).or_default() |= start.unwrap_or(true);
    }
    by_record
        .into_iter()
        .filter_map(|(record, starts)| (!starts).then_some(record))
        .collect()
}

/// The scripts another script runs ("Execute Hydra Script").
fn called(script: &Script) -> impl Iterator<Item = String> + '_ {
    script
        .events
        .iter()
        .flat_map(|event| {
            event
                .actions
                .iter()
                .chain(event.groups.iter().flat_map(|group| &group.actions))
        })
        .filter(|a| !a.ignored && a.name.trim().eq_ignore_ascii_case("execute hydra script"))
        .filter(|a| a.arg.trim().starts_with("hyd."))
        .filter_map(|a| swtor_world::elevators::script_call(&a.arg).map(|(name, _)| name))
}

/// The creature spawners and encounters of the area that wait for a script.
///
/// The scripts looked at are those of its trigger volumes, characters,
/// encounters and objects, and the scripts these run. Scripts that only a
/// mission or a conversation runs are not looked at, so a group only they
/// bring is still there from the start.
pub fn dormant_spawners(
    parsed: &ParsedArea,
    catalog: &PrototypeCatalog,
    install: &tor_vfs::Install,
    spawners: &[Spawner],
) -> HashSet<String> {
    let source = InstallSource { catalog, install };
    let waiting = not_starting(
        spawners
            .iter()
            .filter(|s| s.kind == SpawnerKind::Creature && !s.fqn.contains(".companion."))
            .map(|s| {
                let start = spawner_fields_from(&source, s).ok().map(|fields| {
                    matches!(field(&fields, SPN_AUTO_START), Some(Value::Bool(true)))
                });
                (s.fqn.as_str(), start)
            }),
    );
    if waiting.is_empty() {
        return HashSet::new();
    }

    let mut names: Vec<String> = hydra::area_triggers(parsed)
        .into_iter()
        .map(|trigger| trigger.script)
        .collect();
    let mut ids: HashSet<u64> = HashSet::new();
    let script_in = |fields: &Fields, id: u64| {
        field(fields, id)
            .and_then(as_id)
            .filter(|script| *script != 0)
    };
    let mut encounters: HashSet<&str> = HashSet::new();
    let mut read: HashSet<(&str, Option<&str>)> = HashSet::new();
    for spawner in spawners {
        if let Some(encounter) = &spawner.encounter
            && encounters.insert(encounter.fqn.as_str())
            && let Ok(fields) = catalog.fields_by_name(install, &encounter.fqn)
        {
            ids.extend(script_in(&fields, ENC_HYDRA_SCRIPT));
        }
        // The row a spawner uses depends on its place, so each one is asked.
        ids.extend(spawner_script_from(&source, spawner));
        let slot = spawner.encounter.as_ref().map(|e| e.slot.as_str());
        if !read.insert((spawner.fqn.as_str(), slot)) {
            continue;
        }
        if let Ok(fields) = spawner_fields_from(&source, spawner) {
            ids.extend(script_in(&fields, SPN_HYDRA_SCRIPT));
        }
        for (_, fields) in catalog
            .spawned_records(install, spawner)
            .unwrap_or_default()
        {
            ids.extend(script_in(&fields, NPC_HYDRA_SCRIPT));
            ids.extend(script_in(&fields, PLACEABLE_PROGRAM));
        }
    }
    let mut ids: Vec<u64> = ids.into_iter().collect();
    catalog.sort_by_bucket(&mut ids);
    names.extend(ids.into_iter().filter_map(|id| {
        catalog.name_by_id(install, id).or_else(|| {
            let (name, _) = catalog.fields_and_name_by_id(install, id).ok()?;
            Some(name)
        })
    }));

    let mut brought = Brought::default();
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(name) = names.pop() {
        if !seen.insert(name.to_ascii_lowercase()) {
            continue;
        }
        let Some(script) = crate::hydra_runner::script_named(install, catalog, &name) else {
            continue;
        };
        brought.read(&script);
        names.extend(called(&script));
    }
    waiting
        .into_iter()
        .filter(|record| brought.waits(record))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_story::hydra::{Event, Group, Term};

    fn action(name: &str, arg: &str, on: &str) -> Action {
        Action {
            name: name.into(),
            arg: arg.into(),
            subject: Some(Term {
                name: on.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn script(event: &str, action: Action) -> Script {
        Script {
            events: vec![Event {
                name: event.into(),
                groups: vec![Group {
                    actions: vec![action],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_boarding_pods_crew_waits_for_the_volume_that_brings_it() {
        const CREW: &str = "enc.test.attack_pod_1";
        const WAVE: &str = "enc.test.boss_wave";
        const DUMMY: &str = "spn.test.staged_target";
        const HIDDEN: &str = "enc.test.only_hidden";
        let mut brought = Brought::default();
        brought.read(&script("On Enter", action("Set Active", "true", CREW)));
        // The boss puts its helpers away when it arrives and calls them later.
        brought.read(&script("On Spawn", action("Set Active", "false", WAVE)));
        brought.read(&script(
            "On Custom:spawn_adds",
            action("Set Active and Owned", "INSTIGATOR GROUP", WAVE),
        ));
        // A staged fight keeps its own target up.
        brought.read(&script("On Spawn", action("Set Active", "true", DUMMY)));
        brought.read(&script("On Death", action("Set Active", "true", DUMMY)));
        brought.read(&script("On Use", action("Set Active", "false", HIDDEN)));
        assert!(brought.waits(CREW));
        assert!(brought.waits(WAVE));
        assert!(!brought.waits(DUMMY));
        assert!(!brought.waits(HIDDEN));
        assert!(!brought.waits("enc.test.nobody_brings_it"));
    }

    #[test]
    fn the_nearest_of_several_copies_is_not_kept_back() {
        let mut near = action("Set Active", "true", "spn.test.captive");
        near.subject.as_mut().unwrap().search_scope = Some(SearchScope::TagNearest);
        let mut brought = Brought::default();
        brought.read(&script("On Use", near));
        assert!(!brought.waits("spn.test.captive"));
    }

    #[test]
    fn an_encounter_starts_when_one_of_its_slots_does() {
        let waiting = not_starting(
            [
                ("enc.a", Some(false)),
                ("enc.a", Some(true)),
                ("enc.b", Some(false)),
                ("enc.b", Some(false)),
                ("spn.unreadable", None),
            ]
            .into_iter(),
        );
        assert_eq!(waiting, HashSet::from(["enc.b"]));
    }
}
