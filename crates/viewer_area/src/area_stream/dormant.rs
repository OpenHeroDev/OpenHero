//! The groups of an area that are not there when it opens, such as the crews of
//! the boarding pods on the Esseles.
//!
//! A spawner and its encounter say in their records whether they start by
//! themselves ([`SpawnStart`]). One that does not is brought by a mission step
//! or by a script's "Set Active". OpenHero shows a spawner it knows nothing more
//! of, so the ones that do not start are looked up here and kept back.
//!
//! The rule comes from what the authors of a third-party server emulator
//! observed on the real servers. It is not read from the client. A group is kept
//! in sight where the rule could take away somebody a mission needs ([`Kept`]
//! and [`WaitingGroup::is_needed`]).

use std::collections::{HashMap, HashSet};

use fmt_swtor::gom::fields::Fields;
use fmt_swtor::gom::known::SPN_HYDRA_SCRIPT;
use swtor_story::hydra::{self, Action, Script, SearchScope};
use swtor_world::areas::ParsedArea;
use swtor_world::catalog::{
    InstallSource, PLACEABLE_PROGRAM, PrototypeCatalog, SpawnStart, as_id, field, spawn_start_from,
    spawner_fields_from, spawner_script_from,
};
use swtor_world::spawners::{Spawner, SpawnerKind, is_event_content};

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

/// The event of an encounter whose fight is broken off.
const LEASHED: &str = "on encounter leashed";

/// Why a group that does not start by itself stays in sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kept {
    /// A script of the area brings it by an event of another kind, such as a
    /// timer, or brings only one of its several copies or one of its members.
    ByAnotherEvent,
    /// Its encounter is active, but the spawners of its members do not start.
    /// Such a group can belong to a phase and start with it, and OpenHero does
    /// not know which ones do.
    MayStartWithPhase,
    /// A world event decides about it.
    WorldEvent,
    /// It belongs to an operation. The install names nothing that brings the
    /// bosses of most operations, so the server must do it.
    Operation,
    /// It is the terminal of a speeder. The map of the speeders offers a place
    /// whether its terminal stands there or not.
    Speeder,
    /// Someone in it talks and stands nowhere else in the area.
    OnlyPlaceOfTalker,
    /// It is a vendor, and every vendor of the area waits.
    OnlyVendors,
}

/// A group that does not start by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingGroup {
    /// The spawner's record, or the encounter's.
    pub record: String,
    /// Whether a script of the area brings it after something the player does.
    /// A script that asks for the nearest copy does not count, also when there
    /// is only one. The group then stays in sight if a mission needs it.
    pub by_script: bool,
    /// Why it stays in sight. `None` when it is hidden from the start.
    pub kept: Option<Kept>,
    /// For a hidden group that no script of the area brings, the characters in
    /// it who stand nowhere else in the area, except in other such groups
    /// ([`WaitingGroup::is_needed`]).
    pub only_here: Vec<String>,
}

impl WaitingGroup {
    /// Whether some mission has the player defeat or meet this group, or
    /// somebody who stands nowhere else in the area, and no script of the area
    /// brings it. Such a group stays in sight.
    ///
    /// Scripts of abilities bring many of these groups, and the player casts
    /// the ability with a mission item. OpenHero does not run those scripts, so
    /// the mission could not be finished.
    ///
    /// `asks` tells whether a mission asks for a record
    /// ([`swtor_story::quests::Missions::asks_for`]).
    pub fn is_needed(&self, asks: impl Fn(&str) -> bool) -> bool {
        self.kept.is_none()
            && !self.by_script
            && (asks(&self.record) || self.only_here.iter().any(|person| asks(person)))
    }
}

/// What the scripts of an area say about bringing groups in, by the lower-case
/// names of the records they bring.
#[derive(Debug, Default, PartialEq, Eq)]
struct Brought {
    by_player: HashSet<String>,
    /// Brought by an event of another kind, such as a timer or a character's
    /// own arrival. The targets of staged fights are kept up this way. These
    /// are not kept back.
    otherwise: HashSet<String>,
    /// Brought by something the player does, but only the nearest copy. The
    /// helpers Ironfist calls on the Esseles are brought this way, although
    /// the area places them once ([`Brought::settle_nearest`]).
    nearest: HashSet<String>,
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

/// The lower-case names of the spawners and encounters `script` brings, by any
/// event. The census of the waiting groups asks this of every script.
pub fn brought_by(script: &Script) -> HashSet<String> {
    let mut brought = Brought::default();
    brought.read(script);
    brought.by_player.extend(brought.otherwise);
    brought.by_player.extend(brought.nearest);
    brought.by_player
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
                // "A:enc.…" means one member of a group. OpenHero cannot bring
                // a single member, so the group is not kept back.
                let (one_member, record) = match record.split_once(':') {
                    Some((_, group)) if group.starts_with("enc.") => (true, group),
                    _ => (false, record),
                };
                // Only one of several copies is brought. The others would need
                // a rule of their own.
                let one_copy = action
                    .subject
                    .as_ref()
                    .is_some_and(|term| term.search_scope == Some(SearchScope::TagNearest));
                // One that a script brings back after a broken off fight was
                // there before it.
                let list = if !by_player || one_member || (one_copy && name == LEASHED) {
                    &mut self.otherwise
                } else if one_copy {
                    &mut self.nearest
                } else {
                    &mut self.by_player
                };
                list.insert(record.to_ascii_lowercase());
            }
        }
    }

    /// Settles the records of which a script brings only the nearest copy. One
    /// of several copies needs a rule of its own, so those are not kept back.
    /// `placed_once` tells whether the area places a record, by its lower-case
    /// name, a single time.
    fn settle_nearest(&mut self, placed_once: impl Fn(&str) -> bool) {
        for record in std::mem::take(&mut self.nearest) {
            if !placed_once(&record) {
                self.otherwise.insert(record);
            }
        }
    }

    /// Whether `record` is there only after something the player does.
    fn waits(&self, record: &str) -> bool {
        let record = record.to_ascii_lowercase();
        self.by_player.contains(&record) && !self.otherwise.contains(&record)
    }
}

/// The records among `starts` that do not start by themselves, each with
/// whether its encounter is active all the same. A group is there when any of
/// its members starts, or when a record it needs cannot be read. A member that
/// joins later says nothing about the others.
fn not_starting<'a>(starts: impl Iterator<Item = (&'a str, SpawnStart)>) -> HashMap<&'a str, bool> {
    let mut by_record: HashMap<&str, HashSet<SpawnStart>> = HashMap::new();
    for (record, start) in starts {
        by_record.entry(record).or_default().insert(start);
    }
    by_record
        .into_iter()
        .filter(|(_, starts)| {
            !starts.contains(&SpawnStart::Starts)
                && !starts.contains(&SpawnStart::Unreadable)
                && *starts != HashSet::from([SpawnStart::LaterWave])
        })
        .map(|(record, starts)| {
            let active =
                record.starts_with("enc.") && !starts.contains(&SpawnStart::EncounterWaits);
            (record, active)
        })
        .collect()
}

/// Whether a group that no script of the area brings stays in sight, by its
/// name alone. `active` is whether its encounter is active. `Some(None)` hides
/// it, and `None` leaves the question to the people in it.
fn kept_by_name(record: &str, active: bool) -> Option<Option<Kept>> {
    let record = record.to_ascii_lowercase();
    let kept = if active {
        Kept::MayStartWithPhase
    } else if is_event_content(&record) {
        Kept::WorldEvent
    } else if record.contains(".test.") {
        return Some(None);
    } else if record.starts_with("enc.operation.")
        || record.starts_with("spn.operation.")
        || record.contains(".raid.")
    {
        Kept::Operation
    } else if record.contains(".taxi.") {
        Kept::Speeder
    } else {
        return None;
    };
    Some(Some(kept))
}

/// The lower-case names of the creature records that the area places a single
/// time. All members of one placed encounter together are one placing.
fn placed_once(spawners: &[Spawner]) -> HashSet<String> {
    let mut placings: HashMap<&str, HashSet<(Option<u64>, usize)>> = HashMap::new();
    for (at, s) in spawners.iter().enumerate() {
        if s.kind != SpawnerKind::Creature {
            continue;
        }
        let placing = match s.encounter_instance {
            Some(encounter) => (Some(encounter), 0),
            None => (None, at),
        };
        placings.entry(&s.fqn).or_default().insert(placing);
    }
    placings
        .into_iter()
        .filter(|(_, placings)| placings.len() == 1)
        .map(|(record, _)| record.to_ascii_lowercase())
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

/// The creature spawners and encounters of the area that are not there when it
/// opens. The caller still shows those that a mission needs
/// ([`WaitingGroup::is_needed`]).
pub fn dormant_spawners(
    parsed: &ParsedArea,
    catalog: &PrototypeCatalog,
    install: &tor_vfs::Install,
    spawners: &[Spawner],
) -> Vec<WaitingGroup> {
    let mut groups = waiting_groups(parsed, catalog, install, spawners);
    groups.retain(|group| group.kept.is_none());
    groups
}

/// Every creature spawner and encounter of the area that does not start by
/// itself, by name, with why it stays in sight if it does.
///
/// The scripts looked at are those of the area's trigger volumes, characters,
/// encounters and objects, and the scripts these run. A script that only a
/// mission, a conversation or an ability runs is not looked at. A group that
/// only such a script brings counts as one that nothing brings. It is hidden
/// too, unless a mission needs it, and the script shows it when it runs.
pub fn waiting_groups(
    parsed: &ParsedArea,
    catalog: &PrototypeCatalog,
    install: &tor_vfs::Install,
    spawners: &[Spawner],
) -> Vec<WaitingGroup> {
    let source = InstallSource { catalog, install };
    let slot_of = |s: &Spawner| s.encounter.as_ref().map(|e| e.slot.clone());
    let mut asked: HashSet<(&str, Option<String>)> = HashSet::new();
    let waiting = not_starting(
        spawners
            .iter()
            .filter(|s| s.kind == SpawnerKind::Creature && !s.fqn.contains(".companion."))
            .filter(|s| asked.insert((s.fqn.as_str(), slot_of(s))))
            .map(|s| (s.fqn.as_str(), spawn_start_from(&source, s))),
    );
    if waiting.is_empty() {
        return Vec::new();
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
    // The records that place each character.
    let mut places: HashMap<String, HashSet<&str>> = HashMap::new();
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
        for (person, fields) in catalog
            .spawned_records(install, spawner)
            .unwrap_or_default()
        {
            ids.extend(script_in(&fields, NPC_HYDRA_SCRIPT));
            ids.extend(script_in(&fields, PLACEABLE_PROGRAM));
            if spawner.kind == SpawnerKind::Creature {
                places.entry(person).or_default().insert(&spawner.fqn);
            }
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
    let once = placed_once(spawners);
    brought.settle_nearest(|record| once.contains(record));

    let mut groups = Vec::with_capacity(waiting.len());
    // The groups that only their people decide about.
    let mut open: HashMap<&str, usize> = HashMap::new();
    for (record, active) in waiting {
        let by_script = brought.waits(record);
        let mut kept = None;
        if !by_script {
            if brought.otherwise.contains(&record.to_ascii_lowercase()) {
                kept = Some(Kept::ByAnotherEvent);
            } else if let Some(by_name) = kept_by_name(record, active) {
                kept = by_name;
            } else {
                open.insert(record, groups.len());
            }
        }
        groups.push(WaitingGroup {
            record: record.to_string(),
            by_script,
            kept,
            only_here: Vec::new(),
        });
    }
    if !open.is_empty() {
        for (person, records) in &places {
            if records.iter().all(|record| open.contains_key(record)) {
                for record in records {
                    groups[open[record]].only_here.push(person.clone());
                }
            }
        }
        for (_, records) in places.iter().filter(|(_, records)| records.len() == 1) {
            for record in records {
                let Some(&at) = open.get(record) else {
                    continue;
                };
                let talks = groups[at].kept.is_none()
                    && spawners
                        .iter()
                        .filter(|s| s.fqn == **record)
                        .any(|s| catalog.conversation_spec_for_spawner(install, s).is_ok());
                if talks {
                    groups[at].kept = Some(Kept::OnlyPlaceOfTalker);
                }
            }
        }
        let sells = |s: &Spawner| {
            let (packages, repairs) =
                crate::area_prefetch::spawner_vendor_info(catalog, install, s);
            !packages.is_empty() || repairs
        };
        let vendors: HashSet<usize> = spawners
            .iter()
            .filter(|s| s.kind == SpawnerKind::Creature)
            .filter_map(|s| Some((s, *open.get(s.fqn.as_str())?)))
            .filter(|(s, _)| sells(s))
            .map(|(_, at)| at)
            .collect();
        let others_sell = || {
            spawners
                .iter()
                .filter(|s| s.kind == SpawnerKind::Creature)
                .any(|s| !open.contains_key(s.fqn.as_str()) && sells(s))
        };
        if !vendors.is_empty() && !others_sell() {
            for at in vendors {
                groups[at].kept.get_or_insert(Kept::OnlyVendors);
            }
        }
    }
    groups.sort_unstable_by(|a, b| a.record.cmp(&b.record));
    groups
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
        const WAVE: &str = "enc.test.boss_wave";
        const BOSS: &str = "enc.test.boss";
        let near = |record: &str| {
            let mut near = action("Set Active", "true", record);
            near.subject.as_mut().unwrap().search_scope = Some(SearchScope::TagNearest);
            near
        };
        let mut brought = Brought::default();
        brought.read(&script("On Use", near("spn.test.captive")));
        brought.read(&script("On Custom:spawn_adds", near(WAVE)));
        brought.read(&script("On Encounter Leashed", near(BOSS)));
        brought.settle_nearest(|record| record != "spn.test.captive");
        assert!(!brought.waits("spn.test.captive"));
        assert!(brought.otherwise.contains("spn.test.captive"));
        // A group that is placed once has no other copies to look after, so
        // the script does not keep it in sight.
        assert!(!brought.otherwise.contains(WAVE));
        assert!(!brought.waits(WAVE));
        // The boss stood there before the fight was broken off.
        assert!(brought.otherwise.contains(BOSS));
    }

    #[test]
    fn a_group_with_three_members_is_placed_once() {
        let spawner = |record: &str, encounter: Option<u64>| Spawner {
            name: String::new(),
            path: String::new(),
            fqn: record.into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: encounter,
            idle: None,
            position: [0.0; 3],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        let once = placed_once(&[
            spawner("enc.test.Wave", Some(1)),
            spawner("enc.test.Wave", Some(1)),
            spawner("enc.test.Wave", Some(1)),
            spawner("enc.test.patrol", Some(2)),
            spawner("enc.test.patrol", Some(3)),
            spawner("spn.test.lone", None),
            spawner("spn.test.captive", None),
            spawner("spn.test.captive", None),
        ]);
        let names = ["enc.test.wave", "spn.test.lone"].map(String::from);
        assert_eq!(once, HashSet::from(names));
    }

    /// OpenHero cannot bring one member of a group, so the whole group stays.
    #[test]
    fn a_group_of_which_a_script_brings_one_member_is_not_kept_back() {
        const GROUP: &str = "enc.test.group";
        let mut brought = Brought::default();
        let member = format!("A:{GROUP}");
        brought.read(&script("On Enter", action("Set Active", "true", &member)));
        assert!(!brought.waits(GROUP));
        assert!(brought.otherwise.contains(GROUP));
    }

    #[test]
    fn a_group_is_there_when_one_of_its_members_starts() {
        use SpawnStart::*;
        let waiting = not_starting(
            [
                ("enc.a", SpawnerWaits),
                ("enc.a", Starts),
                ("enc.active", SpawnerWaits),
                ("enc.active", LaterWave),
                ("enc.waits", EncounterWaits),
                ("enc.waits", EncounterWaits),
                ("enc.only_later", LaterWave),
                ("enc.half_read", SpawnerWaits),
                ("enc.half_read", Unreadable),
                ("spn.starts", Starts),
                ("spn.waits", SpawnerWaits),
                ("spn.unreadable", Unreadable),
            ]
            .into_iter(),
        );
        assert_eq!(
            waiting,
            HashMap::from([
                ("enc.active", true),
                ("enc.waits", false),
                ("spn.waits", false),
            ])
        );
    }

    /// A mission item reveals the cloaked man, and OpenHero does not run the
    /// script that does it.
    #[test]
    fn a_group_that_a_mission_needs_stays_in_sight() {
        const MAN: &str = "npc.test.cloaked_man";
        let asks = |name: &str| name == MAN;
        let group = |by_script: bool, kept: Option<Kept>, person: &str| WaitingGroup {
            record: "enc.test.cloaked".into(),
            by_script,
            kept,
            only_here: vec![person.into()],
        };
        assert!(group(false, None, MAN).is_needed(asks));
        assert!(!group(false, None, "npc.test.other").is_needed(asks));
        assert!(!group(true, None, MAN).is_needed(asks));
        assert!(!group(false, Some(Kept::Operation), MAN).is_needed(asks));
    }

    #[test]
    fn a_name_can_keep_a_group_nothing_brings_in_sight() {
        let kept = |record: &str| kept_by_name(record, false);
        assert_eq!(kept("enc.location.somewhere.patrol"), None);
        assert_eq!(kept("spn.generic.vendor.imperial.planetary.tier005"), None);
        assert_eq!(
            kept("enc.operation.somewhere.boss"),
            Some(Some(Kept::Operation))
        );
        assert_eq!(
            kept("enc.qtr.1x1.raid.palace.enc_boss"),
            Some(Some(Kept::Operation))
        );
        assert_eq!(kept("enc.event.fair.crowd"), Some(Some(Kept::WorldEvent)));
        assert_eq!(
            kept("spn.location.somewhere.taxi.pad"),
            Some(Some(Kept::Speeder))
        );
        // The authors' own test characters are never kept.
        assert_eq!(kept("spn.test.someone.conversation"), Some(None));
        // The members of an active encounter may start with their phase.
        assert_eq!(
            kept_by_name("enc.location.somewhere.patrol", true),
            Some(Some(Kept::MayStartWithPhase))
        );
    }
}
