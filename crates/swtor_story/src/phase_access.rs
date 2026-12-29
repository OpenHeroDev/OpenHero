//! Who may enter a story phase, as the missions and the phase's script say.
//!
//! Each step of a mission lists the phases it lets the player into, by the
//! number in the phase record's `phsNameID`. A phase that some mission lists
//! is closed to a player who is on none of those steps.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known::PhaseRecord;
use fmt_swtor::qst::{BRANCH_NUMBER, BRANCHES, STEP_NUMBER, STEPS};
use sim::quests::Log;
use swtor_combat_data::arsenal::MAX_LEVEL;

use crate::hydra::{Script, Term};

/// The phases a mission step lets the player into (`qstStepInstanceData`): a
/// map from the phase's number to a kind of access, which is 1 or 2. What
/// tells the two apart is not known, and either one lets the player in.
const STEP_PHASE_ACCESS: u64 = 0x4000_000c_d3b8_816f;

/// The developers' own test missions. One of them lists nearly every phase,
/// and no player can hold them.
const TEST_MISSIONS: &str = "qst.test.";

/// The mission steps that let the player into each phase.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhaseAccess {
    /// By the phase's number: missions and their steps, numbered as the
    /// quest log numbers them.
    steps: HashMap<i64, Vec<(u64, i64)>>,
}

impl PhaseAccess {
    /// Reads every mission of the install. This takes seconds, so it belongs
    /// on a worker thread.
    pub fn load(
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
    ) -> Self {
        let mut out = Self::default();
        for (id, name, fields) in catalog.records_starting_with(install, "qst.") {
            if !name.to_ascii_lowercase().starts_with(TEST_MISSIONS) {
                out.add(id, &fields);
            }
        }
        out
    }

    /// Adds the phases one mission's steps list.
    pub fn add(&mut self, quest: u64, fields: &Fields) {
        for branch in objects(value(&fields.fields, BRANCHES)) {
            let branch_number = number(value(branch, BRANCH_NUMBER));
            for step in objects(value(branch, STEPS)) {
                let Some(Value::Map(phases)) = value(step, STEP_PHASE_ACCESS) else {
                    continue;
                };
                let at =
                    crate::quests::step_number(branch_number, number(value(step, STEP_NUMBER)));
                for (phase, _) in phases {
                    if let Value::Int(phase) = phase {
                        self.steps.entry(*phase).or_default().push((quest, at));
                    }
                }
            }
        }
    }

    /// Whether any mission lists the phase.
    pub fn lists(&self, phase: i64) -> bool {
        self.steps.contains_key(&phase)
    }

    /// Whether the player is on a step that lists the phase.
    pub fn granted(&self, phase: i64, log: &Log) -> bool {
        self.steps
            .get(&phase)
            .is_some_and(|steps| steps.iter().any(|&(q, at)| log.step(q) == Some(at)))
    }
}

/// Who a phase's record lets in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntryRules {
    /// The phase asks for no mission.
    always_enter: bool,
    /// The level the phase asks for, at most [`MAX_LEVEL`].
    level: u8,
    /// The classes that may enter. Every class may when there are none.
    classes: Vec<u64>,
    /// Missions that let the player in, in any mode of the phase.
    missions: Vec<u64>,
    /// The number mission steps list the phase by.
    phase: Option<i64>,
}

/// What the entry rules look at.
pub struct Entrant<'a> {
    pub level: u8,
    pub class: Option<u64>,
    pub log: &'a Log,
    /// `None` until the missions are read. Until then only the missions the
    /// phase's own record names are asked for.
    pub access: Option<&'a PhaseAccess>,
}

/// Why a player may not enter a phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Class,
    /// The level the phase asks for.
    Level(u8),
    Mission,
    /// The phase's script has a rule of its own, and it does not hold.
    Script,
}

impl Refusal {
    /// What the player is told.
    pub fn message(self) -> String {
        match self {
            Refusal::Class => "Your class cannot enter this area.".into(),
            Refusal::Level(level) => format!("You must be level {level} to enter this area."),
            Refusal::Mission => "You need a mission that leads here to enter this area.".into(),
            Refusal::Script => "You cannot enter this area yet.".into(),
        }
    }
}

impl EntryRules {
    /// The rules of a phase's record. The raids ask for level 85, which no
    /// character reaches, so the level stops at the highest one there is.
    pub fn of(record: &PhaseRecord) -> Self {
        let level = record.required_level.unwrap_or(0);
        Self {
            always_enter: record.always_enter,
            level: level.clamp(0, i64::from(MAX_LEVEL)) as u8,
            classes: record.required_classes.clone(),
            missions: [
                &record.access_quests,
                &record.normal_mode_access_quests,
                &record.hard_mode_access_quests,
                &record.solo_mode_access_quests,
                &record.only_solo_mode_access_quests,
                &record.master_mode_access_quests,
            ]
            .into_iter()
            .flatten()
            .copied()
            .collect(),
            phase: record.name_id,
        }
    }

    /// Why the player may not enter, or `None` when they may. The class and
    /// the level always count. A phase that a mission step lists, or whose
    /// record names missions, needs one of those. `phsAlwaysEnter` waives the
    /// missions. The rule of the phase's `script` closes the phase only when it
    /// is known not to hold.
    pub fn refusal(&self, script: Option<&Script>, player: &Entrant) -> Option<Refusal> {
        if !self.classes.is_empty() && player.class.is_none_or(|c| !self.classes.contains(&c)) {
            Some(Refusal::Class)
        } else if player.level < self.level {
            Some(Refusal::Level(self.level))
        } else if !self.always_enter && !self.missions_allow(player) {
            Some(Refusal::Mission)
        } else if script.is_some_and(|s| script_allows(s, player.log) == Some(false)) {
            Some(Refusal::Script)
        } else {
            None
        }
    }

    fn missions_allow(&self, player: &Entrant) -> bool {
        let listed = self
            .phase
            .zip(player.access)
            .filter(|(phase, access)| access.lists(*phase));
        (listed.is_none() && self.missions.is_empty())
            || listed.is_some_and(|(phase, access)| access.granted(phase, player.log))
            || self
                .missions
                .iter()
                .any(|&q| player.log.progress(q).is_some() || player.log.has_finished(q))
    }
}

/// Whether a phase's script lets the player in. The groups of its "On Enter"
/// event that have a condition and do nothing are the rule, and one of them
/// must hold. `None` when there is no such group or it can't be told.
///
/// A mission variable nothing has set counts as unknown and not as false. The
/// class hangars test whether the player has a ship, and no mission step sets
/// that variable.
pub fn script_allows(script: &Script, log: &Log) -> Option<bool> {
    let value_of = |term: &Term| {
        let id = term.id?;
        let (_, name) = crate::hydra::split_variable(&term.name)?;
        match name.to_ascii_lowercase().as_str() {
            "is_on_quest" | "has_completed_quest" => crate::hydra::quest_value(term, log),
            _ => log.variable(crate::talk::quest_of_variable(id), id),
        }
    };
    let mut unknown = false;
    let mut refused = false;
    for group in &script.event_named("On Enter")?.groups {
        if !group.actions.is_empty() || group.conditions.iter().all(|c| c.ignored) {
            continue;
        }
        match group.eval_three_valued(&mut |c| crate::hydra::test_condition(script, c, &value_of)) {
            Some(true) => return Some(true),
            Some(false) => refused = true,
            None => unknown = true,
        }
    }
    (refused && !unknown).then_some(false)
}

fn value(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn objects(value: Option<&Value>) -> impl Iterator<Item = &[Field]> {
    let items: &[Value] = match value {
        Some(Value::List(items)) => items,
        _ => &[],
    };
    items.iter().filter_map(|v| match v {
        Value::Object(fields) => Some(fields.as_slice()),
        _ => None,
    })
}

fn number(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hydra::{Action, Condition, Event, Group};

    fn field(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    #[test]
    fn a_phase_opens_on_the_steps_that_list_it() {
        let step = |n: i64, phases: Vec<i64>| {
            let phases = phases
                .into_iter()
                .map(|p| (Value::Int(p), Value::Enum(1)))
                .collect();
            Value::Object(vec![
                field(STEP_NUMBER, Value::Int(n)),
                field(STEP_PHASE_ACCESS, Value::Map(phases)),
            ])
        };
        let branch = |n: i64, steps: Vec<Value>| {
            Value::Object(vec![
                field(BRANCH_NUMBER, Value::Int(n)),
                field(STEPS, Value::List(steps)),
            ])
        };
        let mission = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![field(
                BRANCHES,
                Value::List(vec![
                    branch(1, vec![step(1, vec![]), step(2, vec![-7])]),
                    branch(3, vec![step(1, vec![-7])]),
                ]),
            )],
        };
        let mut access = PhaseAccess::default();
        access.add(5, &mission);
        assert!(access.lists(-7) && !access.lists(8));

        let mut log = Log::default();
        assert!(!access.granted(-7, &log));
        log.take(5);
        for (at, open) in [(1, false), (2, true), (3001, true), (3002, false)] {
            log.set_step(5, at);
            assert_eq!(access.granted(-7, &log), open, "step {at}");
        }
    }

    #[test]
    fn a_raid_that_asks_for_level_85_opens_at_the_highest_level() {
        let raid = EntryRules::of(&PhaseRecord {
            required_level: Some(85),
            ..Default::default()
        });
        let log = Log::default();
        let refusal = |level: u8| {
            let player = Entrant {
                level,
                class: None,
                log: &log,
                access: None,
            };
            raid.refusal(None, &player)
        };
        assert_eq!(refusal(79), Some(Refusal::Level(80)));
        assert_eq!(refusal(80), None);
    }

    #[test]
    fn a_mission_of_any_mode_opens_the_phase() {
        let rules = EntryRules::of(&PhaseRecord {
            normal_mode_access_quests: vec![1],
            hard_mode_access_quests: vec![2],
            solo_mode_access_quests: vec![3],
            only_solo_mode_access_quests: vec![4],
            master_mode_access_quests: vec![5],
            ..Default::default()
        });
        for mission in 0..=5 {
            let mut log = Log::default();
            log.take(mission);
            let player = Entrant {
                level: 1,
                class: None,
                log: &log,
                access: None,
            };
            let refused = rules.refusal(None, &player);
            let expected = (mission == 0).then_some(Refusal::Mission);
            assert_eq!(refused, expected, "mission {mission}");
        }
    }

    #[test]
    fn only_groups_that_do_nothing_are_the_scripts_rule() {
        // A variable's id holds its mission's id.
        let variable = 0xe000_1234_5678_0001_u64;
        let group = |value: &str| Group {
            conditions: vec![Condition {
                subject: Some(Term {
                    name: "qst.test_ship.glb_has_ship".into(),
                    id: Some(variable),
                    ..Default::default()
                }),
                op: "==".into(),
                value: value.into(),
                ..Default::default()
            }],
            condition_op: "and".into(),
            ..Default::default()
        };
        let script = |group: Group| Script {
            events: vec![Event {
                name: "On Enter".into(),
                groups: vec![group],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut log = Log::default();
        let rule = script(group("true"));
        assert_eq!(script_allows(&rule, &log), None);
        let quest = crate::talk::quest_of_variable(variable);
        log.set_variable(quest, variable, 0);
        assert_eq!(script_allows(&rule, &log), Some(false));
        log.set_variable(quest, variable, 1);
        assert_eq!(script_allows(&rule, &log), Some(true));

        // A group that does something says when it does it, not who enters.
        let mut acts = group("false");
        acts.actions.push(Action::default());
        assert_eq!(script_allows(&script(acts), &log), None);
    }
}
