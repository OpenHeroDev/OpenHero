//! What a mission record says beyond its tasks: when it fails, which scripts
//! run when it fails, is given up or is finished, which bonus missions it
//! starts, and how often it repeats.
//!
//! [`crate::quests::Missions`] keeps one [`QuestExtras`] for each mission that
//! has any, and [`crate::mission_watch`] acts on them.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::qst;

use crate::quests::step_number;

const ON_FAILURE: u64 = 0x4000_0002_cdf0_5962;
const ON_ABANDON: u64 = 0x4000_0003_e4c1_67cd;
/// The mission's own script for leaving without finishing. The field is named
/// for failing, but most of its events are named for abandoning.
const ON_LEAVE: u64 = 0x4000_0003_e4c1_67cc;
const ON_COMPLETION: u64 = 0x4000_0045_debd_1140;

const FAIL_TIME: u64 = 0x4000_0000_2b8c_1d8e;
const HIDE_TIMER: u64 = 0x4000_000c_cca9_bef7;
const FAIL_OBJECTS: u64 = 0x4000_0049_6ef4_d6a1;
const CARRY_OVER_FAILURE: u64 = 0x4000_003d_0888_6730;

const BONUS_MISSIONS: u64 = 0x4000_0004_dc01_e9d4;
const BONUS_MISSION: u64 = 0x4000_0030_7860_fc07;
const BONUS_TRIGGER: u64 = 0x4000_0001_d217_2763;

const CLIENT_SPAWNERS: u64 = 0x4000_001c_e781_4186;
const CLIENT_SPAWNER_ON: u64 = 0x4000_001c_e781_4182;
const CLIENT_SPAWNER_OFF: u64 = 0x4000_001c_e781_4183;

const INSTANCES_GIVEN: u64 = 0x4000_0030_7bd6_2590;
const INSTANCES_TAKEN: u64 = 0x4000_0030_7bd6_2591;
const MAP_NOTES_GIVEN: u64 = 0x4000_0034_c8b8_9fb2;
const MAP_NOTES_TAKEN: u64 = 0x4000_0034_c8b8_9fb3;

const DROP_RARITY: u64 = 0x4000_0004_9af6_0277;
const ENDING_VARIABLE: u64 = 0x4000_001c_e4ee_1382;
const REPEAT_INTERVAL: u64 = 0x4000_0027_95cf_8e6e;
const REPEAT_AMOUNT: u64 = 0x4000_0044_b40d_4abb;

/// The object a step's timer stands for, in a step's fail objects and in the
/// tasks a timer finishes. No record has this id.
pub const TIMER_OBJECT: u64 = 0xe000_71c7_44fe_c416;
/// The state of a task that is done when its step's timer runs out.
pub const TIMER_RAN_OUT: i64 = -1_634_134_112_749_681_032;

/// A script event a mission names: the script's record id and the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook {
    pub script: u64,
    pub event: String,
}

/// When a task (or step) starts or ends the bonus mission it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BonusTrigger {
    /// It starts when the task is done. The field is left out for this one.
    StartWhenDone,
    /// It starts when the task becomes current.
    StartWhenCurrent,
    /// It ends when the task is done.
    EndWhenDone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bonus {
    pub mission: u64,
    pub trigger: BonusTrigger,
}

/// What a step or a task does when it is done, and the bonus missions and
/// client-only spawners it names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects {
    pub on_failure: Option<Hook>,
    pub bonuses: Vec<Bonus>,
    /// Records shown (`true`) or hidden (`false`) for this player alone while
    /// it is current.
    pub client_spawners: Vec<(u64, bool)>,
    /// Quest variables set when it is done: instances and map notes given.
    pub given: Vec<u64>,
    /// Quest variables cleared when it is done: instances and map notes taken.
    pub taken: Vec<u64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskExtras {
    pub effects: Effects,
    /// How often a body holds the task's item, in percent. `None` for always.
    pub drop_chance: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepExtras {
    pub effects: Effects,
    /// The step's timer, in seconds.
    pub fail_time: Option<i64>,
    pub hide_timer: bool,
    /// The records whose death fails the mission. [`TIMER_OBJECT`] among them
    /// means that the timer running out does.
    pub fail_objects: Vec<u64>,
    /// The timer of the step before runs on in this one.
    pub carries_timer: bool,
    /// By the task's key in the quest log.
    pub tasks: HashMap<u32, TaskExtras>,
}

impl StepExtras {
    /// Whether the mission fails when the step's timer runs out.
    pub fn fails_on_timer(&self) -> bool {
        self.fail_objects.contains(&TIMER_OBJECT)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuestExtras {
    pub on_leave: Option<Hook>,
    pub on_completion: Option<Hook>,
    /// The quest variable set to 1 when the mission ends on an alternate
    /// branch.
    pub ending_variable: Option<u64>,
    /// The repeat interval ([`crate::quest_resets::Intervals`]) and how many
    /// times the mission may be finished in one.
    pub repeat_interval: Option<i64>,
    pub repeat_amount: i64,
    /// By branch number.
    pub on_abandon: HashMap<i64, Hook>,
    /// By the step's number in the quest log.
    pub steps: HashMap<i64, StepExtras>,
}

impl QuestExtras {
    /// Every script it names.
    pub fn scripts(&self) -> impl Iterator<Item = u64> + '_ {
        let effects = self
            .steps
            .values()
            .flat_map(|s| std::iter::once(&s.effects).chain(s.tasks.values().map(|t| &t.effects)));
        [&self.on_leave, &self.on_completion]
            .into_iter()
            .flatten()
            .chain(self.on_abandon.values())
            .chain(effects.filter_map(|e| e.on_failure.as_ref()))
            .map(|h| h.script)
    }

    pub fn read(fields: &Fields) -> QuestExtras {
        let top = fields.fields.as_slice();
        let mut out = QuestExtras {
            on_leave: hook(top, ON_LEAVE),
            on_completion: hook(top, ON_COMPLETION),
            // The id is stored as a signed number.
            ending_variable: int(top, ENDING_VARIABLE).map(|v| v as u64),
            repeat_interval: int(top, REPEAT_INTERVAL).filter(|i| *i != 0),
            repeat_amount: int(top, REPEAT_AMOUNT).unwrap_or(1),
            ..Default::default()
        };
        for branch in objects(top, qst::BRANCHES) {
            let Some(number) = int(branch, qst::BRANCH_NUMBER) else {
                continue;
            };
            if let Some(h) = hook(branch, ON_ABANDON) {
                out.on_abandon.insert(number, h);
            }
            for step in objects(branch, qst::STEPS) {
                let Some(at) = int(step, qst::STEP_NUMBER) else {
                    continue;
                };
                let extras = step_extras(step, number, at);
                if extras != StepExtras::default() {
                    out.steps.insert(step_number(number, at), extras);
                }
            }
        }
        out
    }
}

fn step_extras(step: &[Field], branch: i64, at: i64) -> StepExtras {
    let mut out = StepExtras {
        effects: effects(step),
        fail_time: int(step, FAIL_TIME).filter(|t| *t > 0),
        hide_timer: flag(step, HIDE_TIMER),
        fail_objects: map(step, FAIL_OBJECTS)
            .iter()
            .filter(|(_, v)| *v == Value::Bool(true))
            .filter_map(|(k, _)| reference(k))
            .collect(),
        carries_timer: flag(step, CARRY_OVER_FAILURE),
        tasks: HashMap::new(),
    };
    for task in objects(step, qst::TASKS) {
        let extras = TaskExtras {
            effects: effects(task),
            drop_chance: match get(task, DROP_RARITY) {
                Some(Value::Str(s)) => drop_chance(s),
                _ => None,
            },
        };
        if extras != TaskExtras::default() {
            let number = int(task, qst::TASK_NUMBER).unwrap_or(0);
            out.tasks.insert(qst::task_key(branch, at, number), extras);
        }
    }
    out
}

fn effects(fields: &[Field]) -> Effects {
    let mut given = refs(fields, INSTANCES_GIVEN);
    given.extend(refs(fields, MAP_NOTES_GIVEN));
    let mut taken = refs(fields, INSTANCES_TAKEN);
    taken.extend(refs(fields, MAP_NOTES_TAKEN));
    Effects {
        on_failure: hook(fields, ON_FAILURE),
        bonuses: objects(fields, BONUS_MISSIONS)
            .filter_map(|b| {
                Some(Bonus {
                    mission: get(b, BONUS_MISSION).and_then(reference)?,
                    trigger: match int(b, BONUS_TRIGGER) {
                        Some(2) => BonusTrigger::StartWhenCurrent,
                        Some(3) => BonusTrigger::EndWhenDone,
                        _ => BonusTrigger::StartWhenDone,
                    },
                })
            })
            .collect(),
        client_spawners: map(fields, CLIENT_SPAWNERS)
            .iter()
            .filter_map(|(k, v)| {
                let Value::Object(state) = v else {
                    return None;
                };
                let shown = if flag(state, CLIENT_SPAWNER_OFF) {
                    false
                } else if flag(state, CLIENT_SPAWNER_ON) {
                    true
                } else {
                    return None;
                };
                Some((reference(k)?, shown))
            })
            .collect(),
        given,
        taken,
    }
}

/// The percentage a drop rarity stands for, `None` for always.
///
/// Some records spell the rule out after the name: `Rare` is a roll of 1 to
/// 100 that has to reach 70, which is 31%. No record does so for `Often` and
/// `Common`, so their 60% and 75% are estimates.
pub fn drop_chance(rarity: &str) -> Option<u8> {
    let rarity = rarity.trim();
    if let Some((_, least)) = rarity.split_once(">=")
        && let Ok(least) = least.trim().parse::<u8>()
        && (1..=100).contains(&least)
    {
        return Some(101 - least).filter(|c| *c < 100);
    }
    let word = rarity.split_whitespace().next().unwrap_or("");
    match word.to_ascii_lowercase().as_str() {
        "rare" => Some(31),
        "often" => Some(60),
        "common" => Some(75),
        _ => None,
    }
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn int(fields: &[Field], id: u64) -> Option<i64> {
    match get(fields, id)? {
        Value::Int(i) | Value::Enum(i) => Some(*i),
        _ => None,
    }
}

fn flag(fields: &[Field], id: u64) -> bool {
    matches!(get(fields, id), Some(Value::Bool(true)))
}

fn reference(value: &Value) -> Option<u64> {
    match value {
        Value::Ref(r) | Value::Ref2(r) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn refs(fields: &[Field], id: u64) -> Vec<u64> {
    match get(fields, id) {
        Some(Value::List(list)) => list.iter().filter_map(reference).collect(),
        _ => vec![],
    }
}

fn map(fields: &[Field], id: u64) -> &[(Value, Value)] {
    match get(fields, id) {
        Some(Value::Map(entries)) => entries,
        _ => &[],
    }
}

fn objects(fields: &[Field], id: u64) -> impl Iterator<Item = &[Field]> {
    let list = match get(fields, id) {
        Some(Value::List(list)) => list.as_slice(),
        _ => &[],
    };
    list.iter().filter_map(|v| match v {
        Value::Object(o) => Some(o.as_slice()),
        _ => None,
    })
}

fn hook(fields: &[Field], id: u64) -> Option<Hook> {
    let Some(Value::Object(h)) = get(fields, id) else {
        return None;
    };
    let Some(Value::Str(event)) = get(h, qst::HYDRA_HOOK) else {
        return None;
    };
    let event = event.trim();
    Some(Hook {
        script: get(h, qst::HYDRA_FQN).and_then(reference)?,
        event: (!event.is_empty()).then(|| event.to_string())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn hook_value(script: u64, event: &str) -> Value {
        Value::Object(vec![
            f(qst::HYDRA_FQN, Value::Ref(script)),
            f(qst::HYDRA_HOOK, Value::Str(event.into())),
        ])
    }

    #[test]
    fn rarities_become_chances() {
        assert_eq!(drop_chance("Always"), None);
        assert_eq!(drop_chance("Always -- 100%"), None);
        assert_eq!(drop_chance("Rare   -- RandInt(1,100) >= 70"), Some(31));
        assert_eq!(drop_chance("Rare"), Some(31));
        assert_eq!(drop_chance("Often"), Some(60));
    }

    /// The failing step of `dead_pulse`, a bonus link as `blizz_recruitment`
    /// has it and a branch's abandon script, in one record.
    #[test]
    fn reads_failure_bonus_and_abandon_fields() {
        let task = Value::Object(vec![
            f(qst::TASK_NUMBER, Value::Int(1)),
            f(DROP_RARITY, Value::Str("Rare".into())),
            f(
                BONUS_MISSIONS,
                Value::List(vec![
                    Value::Object(vec![
                        f(BONUS_TRIGGER, Value::Enum(2)),
                        f(BONUS_MISSION, Value::Ref(21)),
                    ]),
                    Value::Object(vec![f(BONUS_MISSION, Value::Ref(22))]),
                ]),
            ),
        ]);
        let step = Value::Object(vec![
            f(qst::STEP_NUMBER, Value::Int(3)),
            f(FAIL_TIME, Value::Int(35)),
            f(ON_FAILURE, hook_value(5, "FailQuest")),
            f(
                FAIL_OBJECTS,
                Value::Map(vec![(Value::Ref(TIMER_OBJECT), Value::Bool(true))]),
            ),
            f(INSTANCES_GIVEN, Value::List(vec![Value::Ref(71)])),
            f(
                CLIENT_SPAWNERS,
                Value::Map(vec![(
                    Value::Ref(81),
                    Value::Object(vec![f(CLIENT_SPAWNER_OFF, Value::Bool(true))]),
                )]),
            ),
            f(qst::TASKS, Value::List(vec![task])),
        ]);
        let branch = Value::Object(vec![
            f(qst::BRANCH_NUMBER, Value::Int(1)),
            f(ON_ABANDON, hook_value(6, "abandonment-hidden")),
            f(qst::STEPS, Value::List(vec![step])),
        ]);
        let extras = QuestExtras::read(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                f(qst::BRANCHES, Value::List(vec![branch])),
                f(REPEAT_INTERVAL, Value::Int(-9)),
                f(REPEAT_AMOUNT, Value::Int(3)),
            ],
        });
        assert_eq!(
            (extras.repeat_interval, extras.repeat_amount),
            (Some(-9), 3)
        );
        assert_eq!(extras.on_abandon[&1].event, "abandonment-hidden");
        let step = &extras.steps[&3];
        assert!(step.fails_on_timer());
        assert_eq!(step.fail_time, Some(35));
        assert_eq!(step.effects.given, [71]);
        assert_eq!(step.effects.client_spawners, [(81, false)]);
        let task = &step.tasks[&qst::task_key(1, 3, 1)];
        assert_eq!(task.drop_chance, Some(31));
        assert_eq!(
            task.effects.bonuses,
            [
                Bonus {
                    mission: 21,
                    trigger: BonusTrigger::StartWhenCurrent
                },
                Bonus {
                    mission: 22,
                    trigger: BonusTrigger::StartWhenDone
                },
            ]
        );
        let mut scripts: Vec<u64> = extras.scripts().collect();
        scripts.sort_unstable();
        assert_eq!(scripts, [5, 6]);
    }
}
