//! The world's scripts (`hyd.…` records): what an event (a trigger
//! volume's "On Enter", a phase's "On Exit") does, read as data.
//!
//! A script maps event names to groups of actions. An action has a name
//! ("Set Quest State", "Play Conversation") and an argument: a record name,
//! or a key of the script's own toolbox, which names the quest variable a
//! "Set Quest State" sets (`qst.….arm_yourself.hook_go_tremels_office`).
//! Each group carries its conditions (a quest variable compared with a
//! value, joined by "and" or "or"); the game runs the first group whose
//! conditions hold ([`Event::first_group`]). A trigger volume's quest
//! variable is what the player's current task waits on, which is the check
//! that matters there; an object's "On Use" picks its group by them (the
//! Jedi Temple's council door plays the conversation of whichever class
//! story stands at its door).
//!
//! Trigger volumes are `\engine\trigger.trg` instances in an area's rooms;
//! the script they run is named on the instance ([`TRIGGER_SCRIPT`]).

use fmt_swtor::gom::fields::{Field, Value};

/// A script's events, by name (`hydScriptMap`).
const EVENTS: u64 = 0x4000_0001_e389_e2e3;
/// An event's groups (`hydScriptBlocks`).
const GROUPS: u64 = 0x4000_0001_e52e_3b17;
/// A group's action blocks (`hydActionBlocks`), each holding actions.
const ACTION_BLOCKS: u64 = 0x4000_0001_e52e_42ef;
const ACTIONS: u64 = 0x4000_0001_e534_715a;
/// An action's name and its argument.
const ACTION_NAME: u64 = 0x4000_0001_e534_6fa0;
const ACTION_ARG: u64 = 0x4000_0001_e534_6faf;
/// The script's toolbox: key -> a named entry (`hydToolbox`).
const TOOLBOX: u64 = 0x4000_001c_ed10_e6a0;
const TOOLBOX_NAME: u64 = 0x4000_0002_080c_e2d2;
/// A toolbox entry's record or quest variable id
/// (`qst.….go_get_supplies_orgus_room` is `0x941a_e7d5_c4d8_0068`).
const TOOLBOX_REF: u64 = 0x4000_0002_080c_e2f1;
/// A group's conditions: the list, and how they join ("and" / "or").
const GROUP_CONDITIONS: u64 = 0x4000_0001_e52e_4395;
const CONDITION_LIST: u64 = 0x4000_0002_9e1f_7013;
const CONDITION_JOIN: u64 = 0x4000_0002_9e1f_7025;
/// A condition's negation: the text `not` turns its test round
/// ("not Has Tag …is_polymorphed…": the player is not polymorphed).
const CONDITION_NOT: u64 = 0x4000_0002_9014_4511;
/// What an action or a condition is about, as a toolbox key (the
/// variable a condition tests, the spawner an ambush plays on).
const SUBJECT: u64 = 0x4000_001c_ed10_e6a4;
/// The subject key that names nothing.
const NO_SUBJECT: i64 = -7_813_765_306_377_090_648;

/// The room instance property naming the script a trigger volume runs.
pub const TRIGGER_SCRIPT: u32 = 0xd84f_b395;

/// One action of a script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// "Set Quest State", "Play Conversation", …
    pub name: String,
    /// Its argument as stored, resolved through the toolbox when it is a
    /// key of it (a quest variable's or a record's full name).
    pub arg: String,
    /// What it acts on, when the toolbox names it (the spawner a "Play
    /// Ambush Conversation" plays on).
    pub subject: Option<Term>,
}

/// A toolbox entry: a record's or a quest variable's full name, and its
/// id when the toolbox gives one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub name: String,
    pub id: Option<u64>,
}

/// One test of a group: `subject op value`, such as
/// `qst.….high_tech_savages.is_on_quest == true`. `value` is a literal
/// (`true`, `False`, a number) or another variable's full name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    pub subject: Option<Term>,
    /// "==", "!=", "<", … or a named test ("Is Phase Owner").
    pub op: String,
    pub value: String,
    /// The test is turned round: it holds when `subject op value` does not.
    pub negated: bool,
}

/// One group of an event: its actions and the conditions that let it run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Group {
    pub actions: Vec<Action>,
    pub conditions: Vec<Condition>,
    /// The conditions join with "or" rather than "and".
    pub any: bool,
}

impl Group {
    /// Whether the group may run, given each condition's truth (`None`
    /// when it can't be told). Unknown conditions count as holding.
    pub fn holds(&self, test: &mut dyn FnMut(&Condition) -> Option<bool>) -> bool {
        if self.conditions.is_empty() {
            return true;
        }
        let mut results = self.conditions.iter().map(|c| test(c).unwrap_or(true));
        if self.any {
            results.any(|r| r)
        } else {
            results.all(|r| r)
        }
    }

    /// The conversations the group plays.
    pub fn conversations(&self) -> Vec<String> {
        self.actions
            .iter()
            .filter(|a| a.name.contains("Conversation") && a.arg.starts_with("cnv."))
            .map(|a| a.arg.clone())
            .collect()
    }

    /// The quest variables the group sets ("Set Quest State").
    pub fn sets(&self) -> Vec<(String, String)> {
        self.actions
            .iter()
            .filter(|a| a.name.eq_ignore_ascii_case("Set Quest State"))
            .filter_map(|a| split_variable(&a.arg))
            .collect()
    }

    /// The quest variables the group assigns (`= 1 …most_recently_used_holo`:
    /// the Consular's hologram statues note which one was used, and the
    /// conversation they play reads it), as (variable id, its new value
    /// given the current one). `=`, `+=` and `-=` with a literal number or
    /// truth.
    pub fn assignments(&self, current: impl Fn(u64) -> i64) -> Vec<(u64, i64)> {
        self.actions
            .iter()
            .filter_map(|a| {
                let id = a.subject.as_ref()?.id?;
                let v = a.arg.trim();
                let n = if v.eq_ignore_ascii_case("true") {
                    1
                } else if v.eq_ignore_ascii_case("false") {
                    0
                } else {
                    v.parse::<i64>().ok()?
                };
                Some(match a.name.trim() {
                    "=" => (id, n),
                    "+=" => (id, current(id) + n),
                    "-=" => (id, current(id) - n),
                    _ => return None,
                })
            })
            .collect()
    }
}

/// One event of a script and every action its groups hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub name: String,
    pub actions: Vec<Action>,
    pub groups: Vec<Group>,
}

impl Event {
    /// The group the game runs: the first, in order, whose conditions hold.
    pub fn first_group(&self, mut test: impl FnMut(&Condition) -> Option<bool>) -> Option<&Group> {
        self.groups.iter().find(|g| g.holds(&mut test))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Script {
    pub name: String,
    pub events: Vec<Event>,
    /// The toolbox's entries: what its conditions and actions name.
    pub toolbox: Vec<Term>,
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn str_of(v: Option<&Value>) -> Option<&str> {
    match v {
        Some(Value::Str(s)) => Some(s),
        _ => None,
    }
}

fn objects(v: Option<&Value>) -> impl Iterator<Item = &Vec<Field>> {
    let items: &[Value] = match v {
        Some(Value::List(items)) => items,
        _ => &[],
    };
    items.iter().filter_map(|i| match i {
        Value::Object(f) => Some(f),
        _ => None,
    })
}

/// A script from its record's fields.
pub fn read(name: &str, fields: &[Field]) -> Script {
    let mut toolbox: Vec<(i64, Term)> = vec![];
    if let Some(Value::Map(entries)) = get(fields, TOOLBOX) {
        for (k, v) in entries {
            if let (Value::Int(k), Value::Object(f)) = (k, v)
                && let Some(n) = str_of(get(f, TOOLBOX_NAME))
            {
                let id = match get(f, TOOLBOX_REF) {
                    Some(Value::Ref(id)) => Some(*id),
                    _ => None,
                };
                toolbox.push((
                    *k,
                    Term {
                        name: n.to_string(),
                        id,
                    },
                ));
            }
        }
    }
    let term = |k: i64| {
        toolbox
            .iter()
            .find(|(t, _)| *t == k)
            .map(|(_, term)| term.clone())
    };
    let resolve = |arg: &str| {
        arg.trim()
            .parse::<i64>()
            .ok()
            .and_then(term)
            .map_or_else(|| arg.to_string(), |t| t.name)
    };
    let subject = |f: &[Field]| match get(f, SUBJECT) {
        Some(Value::Int(k)) if *k != NO_SUBJECT => term(*k),
        _ => None,
    };
    let mut events = vec![];
    if let Some(Value::Map(entries)) = get(fields, EVENTS) {
        for (k, v) in entries {
            let (Value::Str(event), Value::Object(f)) = (k, v) else {
                continue;
            };
            let mut groups = vec![];
            for group in objects(get(f, GROUPS)) {
                let mut g = Group::default();
                for block in objects(get(group, ACTION_BLOCKS)) {
                    for action in objects(get(block, ACTIONS)) {
                        let Some(name) = str_of(get(action, ACTION_NAME)) else {
                            continue;
                        };
                        let arg = str_of(get(action, ACTION_ARG)).unwrap_or("");
                        g.actions.push(Action {
                            name: name.to_string(),
                            arg: resolve(arg),
                            subject: subject(action),
                        });
                    }
                }
                if let Some(Value::Object(c)) = get(group, GROUP_CONDITIONS) {
                    g.any = str_of(get(c, CONDITION_JOIN))
                        .is_some_and(|j| j.trim().eq_ignore_ascii_case("or"));
                    for test in objects(get(c, CONDITION_LIST)) {
                        let Some(op) = str_of(get(test, ACTION_NAME)) else {
                            continue;
                        };
                        g.conditions.push(Condition {
                            subject: subject(test),
                            op: op.trim().to_string(),
                            value: resolve(str_of(get(test, ACTION_ARG)).unwrap_or("")),
                            negated: str_of(get(test, CONDITION_NOT))
                                .is_some_and(|n| n.trim().eq_ignore_ascii_case("not")),
                        });
                    }
                }
                groups.push(g);
            }
            events.push(Event {
                name: event.clone(),
                actions: groups.iter().flat_map(|g| g.actions.clone()).collect(),
                groups,
            });
        }
    }
    Script {
        name: name.to_string(),
        events,
        toolbox: toolbox.into_iter().map(|(_, t)| t).collect(),
    }
}

impl Script {
    /// A toolbox entry by its full name (a condition's value may name
    /// another variable: `qst.companion.….kira_carsen`).
    pub fn term_named(&self, name: &str) -> Option<&Term> {
        self.toolbox
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name.trim()))
    }

    /// An event by name ("On Use"), when the script has it.
    pub fn event_named(&self, name: &str) -> Option<&Event> {
        self.events
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }

    fn event(&self, name: &str) -> impl Iterator<Item = &Action> {
        self.events
            .iter()
            .filter(move |e| e.name.eq_ignore_ascii_case(name))
            .flat_map(|e| &e.actions)
    }

    /// The quest variables an event sets ("Set Quest State"), each as its
    /// quest's name and the variable's (`hook_go_tremels_office`).
    pub fn sets(&self, event: &str) -> Vec<(String, String)> {
        self.event(event)
            .filter(|a| a.name.eq_ignore_ascii_case("Set Quest State"))
            .filter_map(|a| split_variable(&a.arg))
            .collect()
    }

    /// The conversations an event plays.
    pub fn conversations(&self, event: &str) -> Vec<String> {
        self.event(event)
            .filter(|a| a.name.contains("Conversation") && a.arg.starts_with("cnv."))
            .map(|a| a.arg.clone())
            .collect()
    }
}

/// The truth of a condition, with `value_of` giving a toolbox entry's
/// value (`None` when it can't be told). A value that is no literal
/// (`true`, `False`, a number) is another entry of the script's toolbox.
/// Named tests ("Is Phase Owner") and unreadable sides are unknown. A
/// negated condition's known truth is turned round; an unknown one stays
/// unknown.
pub fn test_condition(
    script: &Script,
    c: &Condition,
    value_of: &dyn Fn(&Term) -> Option<i64>,
) -> Option<bool> {
    test_unnegated(script, c, value_of).map(|holds| holds != c.negated)
}

fn test_unnegated(
    script: &Script,
    c: &Condition,
    value_of: &dyn Fn(&Term) -> Option<i64>,
) -> Option<bool> {
    let left = value_of(c.subject.as_ref()?)?;
    let literal = |v: &str| -> Option<i64> {
        let v = v.trim();
        if v.eq_ignore_ascii_case("true") {
            Some(1)
        } else if v.eq_ignore_ascii_case("false") {
            Some(0)
        } else {
            v.parse::<i64>()
                .ok()
                .or_else(|| v.parse::<f64>().ok().map(|f| f as i64))
        }
    };
    let right = literal(&c.value).or_else(|| value_of(script.term_named(&c.value)?))?;
    Some(match c.op.as_str() {
        "==" => left == right,
        "!=" => left != right,
        "<" => left < right,
        ">" => left > right,
        "<=" => left <= right,
        ">=" => left >= right,
        _ => return None,
    })
}

/// A quest variable's value for a character's quest log: whether the
/// quest is held (`is_on_quest`) or done (`has_completed_quest`), else
/// what a conversation set it to, 0 (false) until one does, as the server
/// starts them. Eligibility and entries that are not quest variables are
/// unknown.
pub fn quest_value(t: &Term, log: &sim::quests::Log) -> Option<i64> {
    let id = t.id?;
    let (_, var) = split_variable(&t.name)?;
    let quest = crate::talk::quest_of_variable(id);
    let progress = log.progress(quest);
    Some(match var.to_ascii_lowercase().as_str() {
        "is_on_quest" => i64::from(matches!(progress, Some(sim::quests::Progress::At(_)))),
        "has_completed_quest" => i64::from(progress == Some(sim::quests::Progress::Done)),
        "is_eligible_for_quest" => return None,
        _ => log.variable(quest, id).unwrap_or(0),
    })
}

/// A quest variable's full name as its quest's name and its own:
/// `qst.a.b.hook_x` is (`qst.a.b`, `hook_x`).
pub fn split_variable(full: &str) -> Option<(String, String)> {
    let (quest, var) = full.rsplit_once('.')?;
    quest
        .starts_with("qst.")
        .then(|| (quest.to_string(), var.to_string()))
}

/// A trigger volume an area's rooms place, and the script it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub script: String,
    /// Its centre, in the frame and unit spawners use (metres).
    pub centre: [f32; 3],
    /// Half its size along each axis, in metres.
    pub half: [f32; 3],
}

/// A non-Hydra trigger volume (such as a phase gateway transition trigger).
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseTrigger {
    pub name: String,
    /// Its centre, in the frame and unit spawners use (metres).
    pub centre: [f32; 3],
    /// Half its size along each axis, in metres.
    pub half: [f32; 3],
    /// Y-axis yaw rotation in radians.
    pub yaw_rad: f32,
}

/// The instance properties giving a trigger volume's size along x, y and
/// z, in the rooms' unit (tens of metres).
const TRIGGER_SIZE: [u32; 3] = [0x16b4_f247, 0xd9dd_f326, 0x1b20_5d23];

impl Trigger {
    /// Whether a point (same frame as [`Trigger::centre`]) is inside. The
    /// volume is taken as a box along the world's axes.
    pub fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| (p[i] - self.centre[i]).abs() <= self.half[i])
    }
}

fn collect_triggers<T>(
    parsed: &crate::areas::ParsedArea,
    build: &mut dyn FnMut(&str, [f32; 3], [f32; 3], f32) -> Option<T>,
) -> Vec<T> {
    use fmt_swtor::area::Prop;
    let assets = parsed.area.asset_map();
    let mut out = vec![];
    for (_, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let objects: std::collections::HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for inst in instances {
            let is_trigger = assets
                .get(&inst.asset)
                .is_some_and(|p| p.to_ascii_lowercase().ends_with("trigger.trg"));
            if !is_trigger {
                continue;
            }
            let Some(script) = inst.props.iter().find_map(|(id, v)| match v {
                Prop::Str(s) if *id == TRIGGER_SCRIPT => {
                    let trimmed = s.trim();
                    (!trimmed.is_empty()).then_some(trimmed)
                }
                _ => None,
            }) else {
                continue;
            };
            let Some((at, turn)) = crate::spawners::world_transform(&objects, inst.id) else {
                continue;
            };
            let scale = inst.scale().unwrap_or([1.0; 3]);
            let size = TRIGGER_SIZE.map(|id| {
                inst.props
                    .iter()
                    .find_map(|(p, v)| match v {
                        Prop::Word(b) if *p == id => Some(f32::from_le_bytes(*b)),
                        _ => None,
                    })
                    .unwrap_or(0.1)
            });
            let m = crate::spawners::GR2_TO_METRES;
            let centre = [at.x * m, at.y * m, at.z * m];
            let half = [0, 1, 2].map(|i| (size[i] * scale[i]).abs() * m * 0.5);
            let fwd = turn.rotate(fmt_swtor::math::V3::new(0.0, 0.0, 1.0));
            let yaw_rad = fwd.x.atan2(fwd.z);
            if let Some(item) = build(script, centre, half, yaw_rad) {
                out.push(item);
            }
        }
    }
    out
}

/// Every trigger volume of an area that runs a Hydra script (`hyd.*`).
pub fn area_triggers(parsed: &crate::areas::ParsedArea) -> Vec<Trigger> {
    collect_triggers(parsed, &mut |script, centre, half, _| {
        script.starts_with("hyd.").then(|| Trigger {
            script: script.to_string(),
            centre,
            half,
        })
    })
}

/// Every non-Hydra trigger volume of an area (such as phase gateway triggers).
pub fn phase_triggers(parsed: &crate::areas::ParsedArea) -> Vec<PhaseTrigger> {
    collect_triggers(parsed, &mut |script, centre, half, yaw_rad| {
        (!script.starts_with("hyd.")).then(|| PhaseTrigger {
            name: script.to_string(),
            centre,
            half,
            yaw_rad,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    #[test]
    fn an_enter_event_sets_a_hook_and_plays_a_conversation() {
        let action = |name: &str, arg: &str| {
            Value::Object(vec![
                f(ACTION_NAME, Value::Str(name.into())),
                f(ACTION_ARG, Value::Str(arg.into())),
            ])
        };
        let fields = vec![
            f(
                EVENTS,
                Value::Map(vec![(
                    Value::Str("On Enter".into()),
                    Value::Object(vec![f(
                        GROUPS,
                        Value::List(vec![Value::Object(vec![f(
                            ACTION_BLOCKS,
                            Value::List(vec![Value::Object(vec![f(
                                ACTIONS,
                                Value::List(vec![
                                    action("Set Quest State", "-26"),
                                    action("Play Conversation", "cnv.x.vemrin2"),
                                ]),
                            )])]),
                        )])]),
                    )]),
                )]),
            ),
            f(
                TOOLBOX,
                Value::Map(vec![(
                    Value::Int(-26),
                    Value::Object(vec![f(
                        TOOLBOX_NAME,
                        Value::Str("qst.x.arm_yourself.hook_go_tremels_office".into()),
                    )]),
                )]),
            ),
        ];
        let s = read("hyd.x.trig", &fields);
        assert_eq!(
            s.sets("On Enter"),
            [(
                "qst.x.arm_yourself".to_string(),
                "hook_go_tremels_office".to_string()
            )]
        );
        assert_eq!(s.conversations("on enter"), ["cnv.x.vemrin2"]);
        assert!(s.sets("On Exit").is_empty());
    }

    #[test]
    fn an_object_runs_the_first_group_whose_conditions_hold() {
        let action = |name: &str, arg: &str| {
            Value::Object(vec![
                f(ACTION_NAME, Value::Str(name.into())),
                f(ACTION_ARG, Value::Str(arg.into())),
                f(SUBJECT, Value::Int(NO_SUBJECT)),
            ])
        };
        let test = |key: i64, op: &str, value: &str| {
            Value::Object(vec![
                f(ACTION_NAME, Value::Str(op.into())),
                f(ACTION_ARG, Value::Str(value.into())),
                f(SUBJECT, Value::Int(key)),
            ])
        };
        let group = |actions: Vec<Value>, tests: Vec<Value>| {
            Value::Object(vec![
                f(
                    ACTION_BLOCKS,
                    Value::List(vec![Value::Object(vec![f(ACTIONS, Value::List(actions))])]),
                ),
                f(
                    GROUP_CONDITIONS,
                    Value::Object(vec![
                        f(CONDITION_LIST, Value::List(tests)),
                        f(CONDITION_JOIN, Value::Str("and".into())),
                    ]),
                ),
            ])
        };
        let entry = |name: &str, id: u64| {
            Value::Object(vec![
                f(TOOLBOX_NAME, Value::Str(name.into())),
                f(TOOLBOX_REF, Value::Ref(id)),
            ])
        };
        let fields = vec![
            f(
                EVENTS,
                Value::Map(vec![(
                    Value::Str("On Use".into()),
                    Value::Object(vec![f(
                        GROUPS,
                        Value::List(vec![
                            group(
                                vec![action("Play Conversation", "cnv.x.satele")],
                                vec![test(1, "==", "true")],
                            ),
                            group(
                                vec![action("Play Conversation", "cnv.x.orgus")],
                                vec![test(2, "==", "true"), test(3, "==", "false")],
                            ),
                            group(vec![action("Broadcast String", "181")], vec![]),
                        ]),
                    )]),
                )]),
            ),
            f(
                TOOLBOX,
                Value::Map(vec![
                    (Value::Int(1), entry("qst.a.qm_arrived", 0xa1)),
                    (Value::Int(2), entry("qst.b.is_on_quest", 0xb1)),
                    (Value::Int(3), entry("qst.b.go_get_supplies", 0xb68)),
                ]),
            ),
        ];
        let s = read("hyd.x.inst_council_convos", &fields);
        let on_use = s.event_named("on use").unwrap();
        let cond = &on_use.groups[1].conditions[1];
        assert_eq!(cond.subject.as_ref().unwrap().id, Some(0xb68));
        assert_eq!((cond.op.as_str(), cond.value.as_str()), ("==", "false"));
        // Story B held, its supplies not yet sent for: Orgus's scene.
        let state = |c: &Condition| {
            let name = &c.subject.as_ref()?.name;
            let v = name.ends_with("is_on_quest");
            Some(v == c.value.eq_ignore_ascii_case("true"))
        };
        let picked = on_use.first_group(state).unwrap();
        assert_eq!(picked.conversations(), ["cnv.x.orgus"]);
        // Nothing holds but the unconditioned last group: no conversation.
        let picked = on_use.first_group(|_| Some(false)).unwrap();
        assert!(picked.conversations().is_empty());
        assert_eq!(on_use.actions.len(), 3);
        // Against a quest log: B held (its terms), its variable unset.
        let mut log = sim::quests::Log::default();
        let quest_b = crate::talk::quest_of_variable(0xb1);
        log.take(quest_b);
        let value = |t: &Term| quest_value(t, &log);
        let test = |c: &Condition| test_condition(&s, c, &value);
        let picked = on_use.first_group(test).unwrap();
        assert_eq!(picked.conversations(), ["cnv.x.orgus"]);
        log.set_variable(quest_b, 0xb68, 1);
        let value = |t: &Term| quest_value(t, &log);
        let test = |c: &Condition| test_condition(&s, c, &value);
        assert!(on_use.first_group(test).unwrap().conversations().is_empty());
    }

    #[test]
    fn a_negated_condition_holds_when_its_test_fails() {
        // As the Iokath docking ring's floors: "not Has Tag …polymorphed",
        // and a quest test written with `not`.
        let test = |key: i64, op: &str, value: &str, not: bool| {
            let mut fields = vec![
                f(ACTION_NAME, Value::Str(op.into())),
                f(ACTION_ARG, Value::Str(value.into())),
                f(SUBJECT, Value::Int(key)),
            ];
            if not {
                fields.push(f(CONDITION_NOT, Value::Str("not".into())));
            }
            Value::Object(fields)
        };
        let fields = vec![
            f(
                EVENTS,
                Value::Map(vec![(
                    Value::Str("On Custom:Floor_1".into()),
                    Value::Object(vec![f(
                        GROUPS,
                        Value::List(vec![Value::Object(vec![f(
                            GROUP_CONDITIONS,
                            Value::Object(vec![
                                f(
                                    CONDITION_LIST,
                                    Value::List(vec![
                                        test(NO_SUBJECT, "Has Tag", "tag.x.is_polymorphed", true),
                                        test(1, "==", "true", true),
                                        test(1, "==", "false", false),
                                    ]),
                                ),
                                f(CONDITION_JOIN, Value::Str("and".into())),
                            ]),
                        )])]),
                    )]),
                )]),
            ),
            f(
                TOOLBOX,
                Value::Map(vec![(
                    Value::Int(1),
                    Value::Object(vec![
                        f(TOOLBOX_NAME, Value::Str("qst.a.is_on_quest".into())),
                        f(TOOLBOX_REF, Value::Ref(0xa1)),
                    ]),
                )]),
            ),
        ];
        let s = read("hyd.x.inst_wonka", &fields);
        let floor = s.event_named("On Custom:Floor_1").unwrap();
        let conds = &floor.groups[0].conditions;
        assert_eq!(
            conds.iter().map(|c| c.negated).collect::<Vec<_>>(),
            [true, true, false]
        );
        // The quest is not held: "not is_on_quest == true" holds, and so
        // does "is_on_quest == false". The named test stays unknown.
        let log = sim::quests::Log::default();
        let value = |t: &Term| quest_value(t, &log);
        assert_eq!(test_condition(&s, &conds[0], &value), None);
        assert_eq!(test_condition(&s, &conds[1], &value), Some(true));
        assert_eq!(test_condition(&s, &conds[2], &value), Some(true));
        // Held: both quest tests now fail.
        let mut log = sim::quests::Log::default();
        log.take(crate::talk::quest_of_variable(0xa1));
        let value = |t: &Term| quest_value(t, &log);
        assert_eq!(test_condition(&s, &conds[1], &value), Some(false));
        assert_eq!(test_condition(&s, &conds[2], &value), Some(false));
    }

    #[test]
    fn a_group_assigns_quest_variables() {
        let set = |name: &str, arg: &str, id: u64| Action {
            name: name.into(),
            arg: arg.into(),
            subject: Some(Term {
                name: format!("qst.x.v{id}"),
                id: Some(id),
            }),
        };
        let g = Group {
            actions: vec![
                set("=", "2", 0xa),
                set("+=", "3", 0xb),
                set("=", "True", 0xc),
                set("Play Conversation", "cnv.x", 0xd),
            ],
            ..Default::default()
        };
        assert_eq!(
            g.assignments(|_| 4),
            [(0xa, 2), (0xb, 7), (0xc, 1)],
            "the conversation is no assignment"
        );
    }

    #[test]
    fn a_trigger_holds_the_points_inside_its_box() {
        let t = Trigger {
            script: "hyd.x".into(),
            centre: [-270.0, 18.0, 87.0],
            half: [4.0, 6.0, 9.0],
        };
        assert!(t.contains([-268.0, 15.0, 80.0]));
        assert!(!t.contains([-260.0, 15.0, 80.0]));
    }
}
