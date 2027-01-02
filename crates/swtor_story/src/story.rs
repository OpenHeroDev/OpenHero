//! Class stories: how the game hands a player from one mission to the next,
//! and what a conversation does to the quest log as it plays.
//!
//! Nothing in a mission (`qst.`) names the mission after it. The links live
//! in conversations: each node can grant quests (`cnvNodeQuestGrants`), end
//! them (`cnvNodeQuestEnds`), and set one quest variable
//! (`cnvActionQuest` with a compiled expression); see `fmt_swtor::cnv`. A
//! class mission ends on a node that also grants the next one, or leads to a
//! node that does: Master Orgus Din's node 292 ends The Face of the Enemy
//! and grants Dark Temptations. Following those links from the one class
//! mission no conversation grants gives the class story in order
//! ([`Story::chain`]).
//!
//! The first mission is given when the character is made. A script in the
//! starting area then plays the intro: for the Jedi Knight,
//! `hyd.location.tython.class.jedi_knight.intro.trig_forced_conversation_derrin_walker`
//! plays Derrin Weller's conversation as an "ambush" when the player walks
//! out of the arrival spot. That conversation's start asks for Attack of
//! the Flesh Raiders at step 2, the step after the mission's empty first
//! one ([`class_start`] reads all of this from the install).
//!
//! Quest variables: a task's own variable is the task's tracking id
//! (`qstTaskTrackingItemId`), so a node whose action sets it does the task.
//! Other variables (`go_taxi_to_gnarls`) feed the game's quest scripts,
//! which are not read; those are reported, not acted on.

use crate::quests::{Change, Missions};
use fmt_swtor::cnv::{self, Conversation, Node};
use fmt_swtor::gom::fields::{Field, Value};
use sim::quests::{Log, Progress};
use std::collections::{HashMap, HashSet, VecDeque};
use swtor_world::catalog::PrototypeCatalog;

/// A node of a named conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeAt {
    pub conversation: String,
    pub node: i64,
}

impl NodeAt {
    /// Who the conversation belongs to, from its name's last part:
    /// `cnv.….master_orgus_din` is "Master Orgus Din".
    pub fn who(&self) -> String {
        words(
            self.conversation
                .rsplit('.')
                .next()
                .unwrap_or(&self.conversation),
        )
    }
}

/// `master_orgus_din` as "Master Orgus Din".
pub fn words(name: &str) -> String {
    name.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How far after a node that ends a quest the next grant is looked for.
const NEXT_SEARCH_NODES: usize = 64;

/// Which conversations grant and end each quest, and what each ending hands
/// on to.
#[derive(Debug, Default)]
pub struct Story {
    granted_by: HashMap<u64, Vec<NodeAt>>,
    ended_by: HashMap<u64, Vec<NodeAt>>,
    /// Quest -> the quests granted on a node that ends it, or on a node
    /// reached from one in the same conversation.
    next: HashMap<u64, Vec<u64>>,
}

impl Story {
    /// Every conversation in the install read once (about 3.5 s for
    /// 10,752).
    pub fn load(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> Story {
        let conversations = catalog
            .records_starting_with(install, "cnv.")
            .into_iter()
            .filter_map(|(_, name, fields)| Some((name, cnv::read(&fields)?)));
        Story::from_conversations(conversations)
    }

    pub fn from_conversations(
        conversations: impl IntoIterator<Item = (String, Conversation)>,
    ) -> Story {
        let mut story = Story::default();
        for (name, c) in conversations {
            for n in &c.nodes {
                let at = || NodeAt {
                    conversation: name.clone(),
                    node: n.id,
                };
                for q in &n.grants {
                    story.granted_by.entry(*q).or_default().push(at());
                }
                if n.ends.is_empty() {
                    continue;
                }
                let handed_on = grants_from(&c, n.id);
                for q in &n.ends {
                    story.ended_by.entry(*q).or_default().push(at());
                    let next = story.next.entry(*q).or_default();
                    for g in &handed_on {
                        if g != q && !next.contains(g) {
                            next.push(*g);
                        }
                    }
                }
            }
        }
        story
    }

    pub fn granted_by(&self, quest: u64) -> &[NodeAt] {
        self.granted_by.get(&quest).map_or(&[], Vec::as_slice)
    }

    pub fn ended_by(&self, quest: u64) -> &[NodeAt] {
        self.ended_by.get(&quest).map_or(&[], Vec::as_slice)
    }

    /// The quests the conversations that end `quest` hand on to.
    pub fn next_after(&self, quest: u64) -> &[u64] {
        self.next.get(&quest).map_or(&[], Vec::as_slice)
    }

    /// Whether a quest is granted and ended on the same node: a reward or a
    /// flag rather than a mission the player follows.
    pub fn is_instant(&self, quest: u64) -> bool {
        let (granted, ended) = (self.granted_by(quest), self.ended_by(quest));
        !granted.is_empty() && granted.iter().all(|g| ended.contains(g))
    }

    /// Whether `m` is one of the story missions of `class` that the player
    /// follows.
    fn is_class_mission(&self, m: &crate::quests::Mission, class: &str) -> bool {
        m.name.contains(&format!(".class.{class}."))
            && !m.name.contains(".companion.")
            && !self.is_instant(m.id)
            && m.steps
                .iter()
                .flat_map(|s| &s.tasks)
                .any(|t| t.text.is_some())
    }

    /// Whether the character holds a mission of the story of `class`, or has
    /// finished one. Without one they have to start the story over, because
    /// no conversation grants its first mission.
    pub fn is_under_way(&self, missions: &Missions, log: &Log, class: &str) -> bool {
        log.iter()
            .filter_map(|(quest, _)| missions.get(quest))
            .any(|m| !m.hidden && self.is_class_mission(m, class))
    }

    /// A class's story missions in the order they hand on, from the one no
    /// conversation grants. `class` is the data's class name (`jedi_knight`,
    /// `jedi_wizard`, `sith_sorcerer`, ...). Where no conversation hands on
    /// (a planet change runs through a shared transition), the next mission
    /// is the lowest-level one not yet listed, marked as a gap.
    pub fn chain(&self, missions: &Missions, class: &str) -> Vec<ChainLink> {
        let ours: Vec<&crate::quests::Mission> = missions
            .iter()
            .filter(|m| self.is_class_mission(m, class))
            .collect();
        let level = |id: u64| missions.get(id).and_then(|m| m.level).unwrap_or(i64::MAX);
        let mut left: HashSet<u64> = ours.iter().map(|m| m.id).collect();
        // The first is the one no conversation grants; when every one is
        // granted (an intro conversation hands out the first), the lowest.
        let key = |m: &&&crate::quests::Mission| (m.level.unwrap_or(i64::MAX), m.name.clone());
        let first = ours
            .iter()
            .filter(|m| self.granted_by(m.id).is_empty())
            .min_by_key(key)
            .or_else(|| ours.iter().min_by_key(key))
            .map(|m| m.id);
        let mut out = vec![];
        let mut at = first.map(|q| (q, false));
        while let Some((quest, gap)) = at {
            left.remove(&quest);
            let next: Vec<u64> = self
                .next_after(quest)
                .iter()
                .copied()
                .filter(|q| left.contains(q))
                .collect();
            out.push(ChainLink {
                quest,
                gap,
                given_by: self.granted_by(quest).to_vec(),
                ended_by: self.ended_by(quest).to_vec(),
                next: next.clone(),
            });
            at = next
                .iter()
                .copied()
                .min_by_key(|q| level(*q))
                .map(|q| (q, false))
                .or_else(|| {
                    let here = level(quest);
                    left.iter()
                        .copied()
                        .filter(|q| level(*q) >= here)
                        .min_by_key(|q| (level(*q), missions.get(*q).map(|m| m.name.clone())))
                        .map(|q| (q, true))
                });
        }
        out
    }
}

/// One mission of a class story.
#[derive(Debug, Clone, PartialEq)]
pub struct ChainLink {
    pub quest: u64,
    /// Reached by level because no conversation hands on to it.
    pub gap: bool,
    /// Where it is given; empty for the first mission, given when the
    /// character is made.
    pub given_by: Vec<NodeAt>,
    pub ended_by: Vec<NodeAt>,
    /// The story missions its end hands on to.
    pub next: Vec<u64>,
}

/// Quests granted at `from` or on nodes reached from it, nearest first.
fn grants_from(c: &Conversation, from: i64) -> Vec<u64> {
    let mut out = vec![];
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([from]);
    while let Some(id) = queue.pop_front() {
        if seen.len() >= NEXT_SEARCH_NODES || !seen.insert(id) {
            continue;
        }
        let Some(n) = c.resolve(id) else { continue };
        for q in &n.grants {
            if !out.contains(q) {
                out.push(*q);
            }
        }
        queue.extend(n.next.iter().copied());
    }
    out
}

/// What playing a conversation node did to the quest log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The quest was taken, and stands at this step.
    Granted {
        quest: u64,
        step: i64,
    },
    /// The node set the variable of a task on the quest's current step.
    TaskDone {
        quest: u64,
        step: i64,
        key: u32,
    },
    Advanced {
        quest: u64,
        from: i64,
        to: i64,
    },
    Completed {
        quest: u64,
    },
    /// The node set a quest variable that no task owns (a quest script
    /// reads it), or a task's on another step than the quest's.
    Set {
        quest: u64,
        variable: String,
    },
}

/// Light or dark side points for each size of side reward a node names
/// (`cnv::FORCE_REWARD_SIZE`), smallest (most common) first. The node gives
/// the size as an id, not a number, so the points are estimates in SWTOR's
/// 50-point steps, ranked by how often each size occurs.
pub const SIDE_POINTS_BY_SIZE: [(u64, i64); 4] = [
    (0x2914_07cd_ef51_d9ac, 50),  // on 1,744 nodes
    (0x082e_fc89_ea77_a7b6, 100), // 1,034
    (0xdd64_7002_f793_a2f4, 150), // 325
    (0x5050_34aa_6092_4b6e, 200), // 70
];

/// Points for a side choice that names no size (12 nodes): the smallest.
pub const SIDE_POINTS_UNSIZED: i64 = 50;

/// The light or dark side points a node with a side gives.
pub fn side_points(node: &Node) -> i64 {
    node.force_reward_size
        .and_then(|size| SIDE_POINTS_BY_SIZE.iter().find(|(id, _)| *id == size))
        .map_or(SIDE_POINTS_UNSIZED, |(_, points)| *points)
}

/// Whether playing `node` changes anything kept in the log.
pub fn node_matters(node: &Node) -> bool {
    !node.grants.is_empty()
        || !node.ends.is_empty()
        || node.action.is_some()
        || node.hook.is_some()
        || node.force_reward != fmt_swtor::cnv::ForceReward::None
        || node.has_transaction()
}

/// Whether `node` is a root/opening node that lists multiple candidate quests in
/// `grants` for mission-giver discovery while downstream nodes handle the
/// actual per-quest grant via start hooks or individual grants.
pub fn is_deferred_multi_grant_opener(conversation: &Conversation, node: &Node) -> bool {
    if node.grants.len() <= 1 || !conversation.root.contains(&node.id) {
        return false;
    }
    let mut downstream_grants = 0usize;
    for q in &node.grants {
        let has_downstream = conversation.nodes.iter().any(|n| {
            n.id != node.id && (n.hook.is_some_and(|(hq, _, _)| hq == *q) || n.grants.contains(q))
        });
        if has_downstream {
            downstream_grants += 1;
        }
    }
    downstream_grants >= 2
}

/// Apply what `node` does as it plays: its grants, then its action, then
/// its ends. The choice's light or dark side points and companion
/// influence are kept in the log too.
pub fn apply_node(missions: &Missions, log: &mut Log, node: &Node) -> Vec<Event> {
    apply_node_in(missions, log, node, None)
}

/// Like [`apply_node`], with the enclosing `conversation` so multi-quest
/// opening preview nodes do not grant every candidate branch up front.
pub fn apply_node_in(
    missions: &Missions,
    log: &mut Log,
    node: &Node,
    conversation: Option<&Conversation>,
) -> Vec<Event> {
    let mut events = vec![];
    match node.force_reward {
        fmt_swtor::cnv::ForceReward::LightSide => log.add_alignment(true, side_points(node)),
        fmt_swtor::cnv::ForceReward::DarkSide => log.add_alignment(false, side_points(node)),
        fmt_swtor::cnv::ForceReward::None => {}
    }
    for (companion, points) in node.transaction_reward.iter().flat_map(|t| &t.influence) {
        log.add_influence(*companion, *points);
    }
    for (companion, points) in node.transaction_cost.iter().flat_map(|t| &t.influence) {
        log.add_influence(*companion, -*points);
    }
    let defer_grants = conversation.is_some_and(|c| is_deferred_multi_grant_opener(c, node));
    if !defer_grants {
        for q in &node.grants {
            // Granted and ended on one node it is a reward or a flag, given
            // once however often the conversation is played.
            if log.progress(*q).is_some() && node.ends.contains(q) {
                continue;
            }
            if let Some(step) = missions.grant(log, *q) {
                events.push(Event::Granted { quest: *q, step });
            }
        }
    }
    if let Some((q, hook, _)) = node.hook {
        missions.turn_to_hook(log, q, hook);
    }
    if let Some((q, expression)) = &node.action
        && let Some(variable) = expression.first().copied()
    {
        // Kept whether or not a task owns it: it is the choice's memory.
        // Record under both the action quest and the variable's owning quest
        // (via `quest_of_variable`) before advancing so `next_step_for_log`
        // sees every choice variable flipped on this node.
        let var_quest = crate::talk::quest_of_variable(variable);
        let before = log
            .variable(*q, variable)
            .or_else(|| {
                (var_quest != *q)
                    .then(|| log.variable(var_quest, variable))
                    .flatten()
            })
            .or_else(|| missions.get(*q)?.starting_value(variable))
            .or_else(|| {
                (var_quest != *q)
                    .then(|| missions.get(var_quest)?.starting_value(variable))
                    .flatten()
            })
            .unwrap_or(0);
        let after = expression_result_with(expression, before, &|v| {
            let quest = crate::talk::quest_of_variable(v);
            log.variable(quest, v)
                .or_else(|| (quest != *q).then(|| log.variable(*q, v)).flatten())
                .or_else(|| missions.get(quest)?.starting_value(v))
                .or_else(|| {
                    (quest != *q)
                        .then(|| missions.get(*q)?.starting_value(v))
                        .flatten()
                })
        });
        log.set_variable(*q, variable, after);
        if var_quest != *q && missions.get(var_quest).is_some() {
            log.set_variable(var_quest, variable, after);
        }
        if after != 0 {
            events.extend(set_variable(missions, log, *q, variable));
        }
    }
    // The quest hook it fires: either a start hook for a mission not held
    // (for example, choosing a Flashpoint difficulty on a branch node) or
    // the held step's tasks on that hook.
    if let Some((q, hook, count)) = node.hook {
        let is_start_hook = missions.can_take(log, q)
            && (hook == fmt_swtor::qst::UNSTARTED_STATE
                || missions
                    .get(q)
                    .and_then(|m| m.steps.first())
                    .is_some_and(|s| s.tasks.iter().any(|t| t.state == Some(hook))));
        if is_start_hook {
            if let Some(step) = missions.grant(log, q) {
                events.push(Event::Granted { quest: q, step });
            }
        } else {
            // Finishing one mission can move on another that waits for it.
            let quest_of = |mission| missions.by_index(mission).map_or(q, |m| m.id);
            for change in missions.record_node_hook(log, q, hook, count) {
                events.push(match change {
                    Change::Tick {
                        mission,
                        step,
                        key,
                        count,
                        needed,
                    } if count >= needed => Event::TaskDone {
                        quest: quest_of(mission),
                        step,
                        key,
                    },
                    Change::Tick { .. } => continue,
                    Change::Advanced { mission, from, to } => Event::Advanced {
                        quest: quest_of(mission),
                        from,
                        to,
                    },
                    Change::Completed { mission } => Event::Completed {
                        quest: quest_of(mission),
                    },
                });
            }
        }
    }
    for q in &node.ends {
        if log.progress(*q) != Some(Progress::Done) {
            log.finish(*q);
            events.push(Event::Completed { quest: *q });
            let changes = missions.record_finished(log, *q);
            events.extend(step_events(missions, changes));
        }
    }
    events
}

/// A node action's compiled expression `[variable, operand, operator]`
/// applied to the variable's current value. Across the install's
/// conversations the operator is 11 (set, 8,677 actions), 14 (add, 460),
/// 15 (subtract, 71) or 12 (set from another variable, 1,183: 1,021 of
/// them one of the quest's constants, as conditions compare with 12); the
/// operand is a small literal or a variable. An unknown operator or
/// operand sets the variable to 1, the "this happened" a choice leaves
/// behind.
pub fn expression_result(expression: &[u64], current: i64) -> i64 {
    expression_result_with(expression, current, &|_| None)
}

/// [`expression_result`] with `operand` giving a variable operand's value
/// (what the character holds, else its starting value).
pub fn expression_result_with(
    expression: &[u64],
    current: i64,
    operand: &dyn Fn(u64) -> Option<i64>,
) -> i64 {
    let value = expression.get(1).and_then(|&v| {
        if v < 0x1000 {
            Some(v as i64)
        } else {
            operand(v)
        }
    });
    match (expression.get(2), value) {
        (Some(11 | 12), Some(v)) => v,
        (Some(14), Some(v)) => current + v,
        (Some(15), Some(v)) => current - v,
        _ => 1,
    }
}

/// What `changes` did to each mission, under that mission's own id:
/// finishing one can move on another that waits for it.
fn step_events(missions: &Missions, changes: Vec<Change>) -> Vec<Event> {
    let quest_of = |mission| missions.by_index(mission).map(|m| m.id);
    changes
        .into_iter()
        .filter_map(|change| match change {
            Change::Advanced { mission, from, to } => Some(Event::Advanced {
                quest: quest_of(mission)?,
                from,
                to,
            }),
            Change::Completed { mission } => Some(Event::Completed {
                quest: quest_of(mission)?,
            }),
            Change::Tick {
                mission,
                step,
                key,
                count,
                needed,
            } if count >= needed => Some(Event::TaskDone {
                quest: quest_of(mission)?,
                step,
                key,
            }),
            Change::Tick { .. } => None,
        })
        .collect()
}

/// A conversation sets one quest variable: the quest's id with its top 16
/// bits dropped, shifted up 16, and the variable's number below.
fn set_variable(missions: &Missions, log: &mut Log, quest: u64, variable: u64) -> Vec<Event> {
    let Some(index) = missions.index_of(quest) else {
        return vec![];
    };
    let Some(m) = missions.by_index(index) else {
        return vec![];
    };
    // Ensure the nonzero variable is present in `log` before advancing so
    // `next_step_for_log` reads the newly chosen variable.
    if log.variable(quest, variable).unwrap_or(0) == 0 {
        log.set_variable(quest, variable, 1);
    }
    let var_quest = crate::talk::quest_of_variable(variable);
    if var_quest != quest
        && missions.get(var_quest).is_some()
        && log.variable(var_quest, variable).unwrap_or(0) == 0
    {
        log.set_variable(var_quest, variable, 1);
    }
    let name = || {
        m.variables
            .iter()
            .find(|(id, _)| *id == variable)
            .map_or_else(|| format!("{variable:016x}"), |(_, n)| n.clone())
    };
    let task = m.steps.iter().find_map(|s| {
        s.tasks
            .iter()
            .find(|t| t.variable == Some(variable))
            .map(|t| (s.number, t.key, t.count))
    });
    match task {
        Some((step, key, count)) if log.step(quest) == Some(step) => {
            let had = log.task_count(quest, key);
            log.add_task(quest, key, (count - had).max(0));
            let mut events = vec![Event::TaskDone { quest, step, key }];
            let changes = missions.advance(log, index);
            events.extend(step_events(missions, changes));
            events
        }
        // A variable no task owns, while the quest is at a step only a
        // conversation or a script can finish (nothing to kill or use): the
        // quest's script would move on when it sees the variable, so the
        // step is done. Otherwise it is only kept.
        None if log.step(quest).is_some_and(|step| {
            let tasks = m.tasks_at(step);
            !tasks.is_empty()
                && tasks
                    .iter()
                    .all(|t| t.kills.is_empty() && t.talks.is_empty())
        }) =>
        {
            let step = log.step(quest).unwrap_or_default();
            for t in m.tasks_at(step) {
                let had = log.task_count(quest, t.key);
                log.add_task(quest, t.key, (t.count - had).max(0));
            }
            let mut events = vec![Event::Set {
                quest,
                variable: name(),
            }];
            let intent = crate::quests::intent_of(&name());
            let changes = missions.advance_by_choice(log, index, intent);
            events.extend(step_events(missions, changes));
            events
        }
        _ => vec![Event::Set {
            quest,
            variable: name(),
        }],
    }
}

/// Where a class story starts, read from the install.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassStart {
    pub class: String,
    /// The script that plays the intro.
    pub script: String,
    /// The conversation it plays, and the NPC record that speaks it.
    pub conversation: String,
    pub npc: String,
    /// The first mission, and the step the intro's start node asks for.
    pub quest: u64,
    pub step: i64,
    /// Every mission the intro's start asks for, at its step (the first is
    /// `quest` at `step`).
    pub held: Vec<(u64, i64)>,
    /// The conversation's start node the intro is: played from there, as
    /// other starts' conditions this reader does not know could pick another.
    pub node: i64,
    /// The spawner the player meets at that step (its talk objective).
    pub spawner: Option<String>,
    /// The area the mission's tasks point to.
    pub area: Option<u64>,
}

/// `hyd` action fields, the same ids a conversation's timeline uses.
const SCRIPT_ACTION: &str = "Play Ambush Conversation";

/// The class's intro: the starting area's script that plays a conversation
/// (`hyd.location.<planet>.class.<class>.intro.*`), the mission that
/// conversation's start asks for, and where that mission is.
pub fn class_start(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    missions: &Missions,
    class: &str,
) -> Result<ClassStart, String> {
    let tag = format!(".class.{class}.intro.");
    let scripts: Vec<String> = catalog
        .names_starting_with("hyd.location.")
        .into_iter()
        .filter(|n| n.contains(&tag))
        .collect();
    let (script, conversation, npc) = scripts
        .iter()
        .find_map(|name| {
            let fields = catalog.fields_by_name(install, name).ok()?;
            let (conversation, actor) = ambush(&fields.fields)?;
            let npc = cast_fqn(&fields.fields, actor)
                .filter(|n| n.starts_with("npc."))
                .unwrap_or_default();
            Some((name.clone(), conversation, npc))
        })
        .ok_or_else(|| format!("no intro script for {class} (looked at {})", scripts.len()))?;
    let (_, c) = catalog.find_conversation(install, &conversation)?;
    // A script that names no speaker (the Trooper's, the Agent's): the
    // conversation's own first speaker.
    let npc = if npc.is_empty() {
        c.root
            .iter()
            .filter_map(|id| c.resolve(*id))
            .chain(c.nodes.iter())
            .filter_map(|n| n.speaker)
            .find_map(|id| catalog.name_by_id(install, id))
            .unwrap_or_default()
    } else {
        npc
    };
    let class_tag = format!(".class.{class}.");
    // Each start of the conversation asks for some missions at some steps.
    // The intro is the start whose asks can all be met by holding this
    // class's missions at a step (a mission asked for in its untaken state
    // is left untaken): a silent cinematic beat first (Derrin Weller's node
    // 110, Braden's 298), then the earliest step (Derrin greets the player
    // at step 2 and checks on them at step 5).
    let story_mission = |q: u64| {
        missions.get(q).filter(|m| {
            m.name.contains(&class_tag)
                && m.steps
                    .iter()
                    .flat_map(|s| &s.tasks)
                    .any(|t| t.text.is_some())
        })
    };
    #[allow(clippy::type_complexity)]
    let mut best: Option<((i64, bool, bool, i64), Vec<(u64, i64)>, i64)> = None;
    for n in c.root.iter().filter_map(|id| c.resolve(*id)) {
        if n.quests.is_empty() {
            continue;
        }
        let mut held = vec![];
        let mut ok = true;
        for cond in &n.quests {
            if cond.steps.is_empty() || cond.steps.contains(&fmt_swtor::qst::UNSTARTED_STATE) {
                continue;
            }
            let Some(m) = story_mission(cond.quest) else {
                ok = false;
                break;
            };
            match m.steps.iter().find(|s| {
                s.tasks
                    .iter()
                    .any(|t| t.state.is_some_and(|v| cond.steps.contains(&v)))
            }) {
                Some(s) => held.push((m.id, s.number)),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || held.is_empty() {
            continue;
        }
        // The earliest mission first: Overseer Harkun's starts ask for
        // every Korriban mission, and his intro is the level-3 one's.
        let level = held
            .iter()
            .filter_map(|(q, _)| missions.get(*q).and_then(|m| m.level))
            .max()
            .unwrap_or(i64::MAX);
        let key = (
            level,
            n.line.is_some(),
            n.timelines.is_empty(),
            held.iter().map(|(_, s)| *s).max().unwrap_or(0),
        );
        if best.as_ref().is_none_or(|(k, _, _)| key < *k) {
            best = Some((key, held, n.id));
        }
    }
    let (held, node) = best
        .map(|(_, held, node)| (held, node))
        .ok_or_else(|| format!("{conversation} asks for no {class} mission step"))?;
    let (quest, step) = held[0];
    let m = missions.get(quest).ok_or("mission not read")?;
    let spawner = m
        .tasks_at(step)
        .iter()
        .flat_map(|t| &t.talks)
        .filter_map(|id| catalog.fields_and_name_by_id(install, *id).ok())
        .map(|(name, _)| name)
        .find(|n| n.starts_with("spn."))
        // Only the speaker's own spawner: the Consular's step names a crystal
        // formation to use, not Master Syo Bakarn.
        .filter(|s| {
            let squash = |t: &str| t.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            let who = squash(npc.rsplit('.').next().unwrap_or(&npc));
            !who.is_empty() && squash(s.rsplit('.').next().unwrap_or(s)).contains(&who)
        });
    Ok(ClassStart {
        class: class.to_string(),
        script,
        conversation,
        npc,
        quest,
        step,
        held,
        node,
        spawner,
        area: m.areas.first().copied(),
    })
}

/// The conversation and actor slot of a script's "Play Ambush
/// Conversation" action, found anywhere in it.
fn ambush(fields: &[Field]) -> Option<(String, i64)> {
    let name = fields.iter().find(|f| f.id == cnv::ACTION_NAME);
    // "Play Ambush Conversation" (the Knight's), "Play Conversation" (the
    // Bounty Hunter's) and the like: any action that plays a `cnv.`.
    if let Some(Field {
        value: Value::Str(action),
        ..
    }) = name
        && (action == SCRIPT_ACTION || action.contains("Conversation"))
        && fields.iter().any(|f| matches!(&f.value, Value::Str(s) if f.id == cnv::ACTION_ARG && s.starts_with("cnv.")))
    {
        let arg = fields.iter().find_map(|f| match (&f.value, f.id) {
            (Value::Str(s), cnv::ACTION_ARG) => Some(s.clone()),
            _ => None,
        })?;
        let actor = fields
            .iter()
            .find_map(|f| match (&f.value, f.id) {
                (Value::Int(i), cnv::ACTION_ACTOR) => Some(*i),
                _ => None,
            })
            .unwrap_or(0);
        return Some((arg, actor));
    }
    fields.iter().find_map(|f| ambush_in(&f.value))
}

fn ambush_in(v: &Value) -> Option<(String, i64)> {
    match v {
        Value::Object(fields) => ambush(fields),
        Value::List(items) => items.iter().find_map(ambush_in),
        Value::Map(entries) => entries.iter().find_map(|(_, v)| ambush_in(v)),
        _ => None,
    }
}

/// The record a script's cast slot names.
fn cast_fqn(fields: &[Field], actor: i64) -> Option<String> {
    let Some(Value::Map(cast)) = fields.iter().find(|f| f.id == cnv::CAST).map(|f| &f.value) else {
        return None;
    };
    cast.iter().find_map(|(k, v)| match (k, v) {
        (Value::Int(id), Value::Object(slot)) if *id == actor => {
            slot.iter().find_map(|f| match (&f.value, f.id) {
                (Value::Str(s), cnv::CAST_FQN) => Some(s.clone()),
                _ => None,
            })
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_action_sets_adds_or_takes_away() {
        let var = 0xa9cb_998f_eba9_00cf;
        assert_eq!(super::expression_result(&[var, 1, 11], 0), 1);
        assert_eq!(super::expression_result(&[var, 0, 11], 1), 0);
        assert_eq!(super::expression_result(&[var, 1, 14], 2), 3);
        assert_eq!(super::expression_result(&[var, 1, 15], 2), 1);
        // Set from a variable: its value, else "it happened".
        let constant = 0xa9cb_998f_eba9_00d0;
        let known = |v: u64| (v == constant).then_some(4);
        assert_eq!(
            super::expression_result_with(&[var, constant, 12], 0, &known),
            4
        );
        assert_eq!(
            super::expression_result_with(&[var, constant, 14], 1, &known),
            5
        );
        assert_eq!(super::expression_result(&[var, constant, 12], 0), 1);
        assert_eq!(super::expression_result(&[var, 3, 12], 0), 3);
        assert_eq!(super::expression_result(&[var], 0), 1);
    }

    use super::*;
    use crate::quests::{Mission, MissionStep, MissionTask};
    use fmt_swtor::qst::task_key;

    fn task(step: i64, text: bool, variable: u64) -> MissionTask {
        MissionTask {
            number: 1,
            key: task_key(1, step, 1),
            text: text.then(|| format!("task {step}")),
            count: 1,
            variable: Some(variable),
            ..Default::default()
        }
    }

    fn mission(id: u64, name: &str, level: i64, steps: i64) -> Mission {
        Mission {
            id,
            name: name.into(),
            level: Some(level),
            steps: (1..=steps)
                .map(|s| MissionStep {
                    branch: 1,
                    number: s,
                    tasks: vec![task(s, s > 1, (id << 16) | s as u64)],
                    journal_text: None,
                    phases: Vec::new(),
                    next_branches: Vec::new(),
                    done_sets: Vec::new(),
                    ..Default::default()
                })
                .collect(),
            variables: vec![((id << 16) | 0x99, "go_somewhere".into())],
            ..Default::default()
        }
    }

    fn node(id: i64, next: &[i64]) -> Node {
        Node {
            id,
            next: next.to_vec(),
            ..Default::default()
        }
    }

    /// Two class missions handed on by one master's conversation, a reward
    /// granted and ended on one node, and a third reached only by level.
    fn fixture() -> (Missions, Story) {
        let missions = Missions::from_list(vec![
            mission(1, "qst.location.p.class.knight.first", 1, 3),
            mission(2, "qst.location.p.class.knight.second", 3, 3),
            mission(3, "qst.location.q.class.knight.third", 9, 2),
            mission(4, "qst.location.p.class.knight.reward", 2, 2),
            mission(5, "qst.location.p.class.other.first", 1, 2),
        ]);
        let mut end = node(10, &[11]);
        end.ends = vec![1];
        let mut give = node(11, &[]);
        give.grants = vec![2, 4];
        give.ends = vec![4];
        let master = Conversation {
            nodes: vec![end, give],
            ..Default::default()
        };
        let story = Story::from_conversations([(
            "cnv.p.class.knight.master_orgus_din".to_string(),
            master,
        )]);
        (missions, story)
    }

    #[test]
    fn chain_follows_the_conversation_that_ends_each_mission() {
        let (missions, story) = fixture();
        assert!(story.is_instant(4));
        assert_eq!(story.next_after(1), &[2, 4]);
        let chain = story.chain(&missions, "knight");
        let ids: Vec<(u64, bool)> = chain.iter().map(|l| (l.quest, l.gap)).collect();
        assert_eq!(ids, vec![(1, false), (2, false), (3, true)]);
        assert!(chain[0].given_by.is_empty());
        assert_eq!(chain[1].given_by[0].who(), "Master Orgus Din");
    }

    #[test]
    fn a_story_is_under_way_once_one_of_its_missions_was_taken() {
        let (missions, story) = fixture();
        let mut variables = mission(6, "qst.location.p.class.knight.variables", 1, 3);
        variables.hidden = true;
        let all = missions.iter().cloned().chain([
            variables,
            mission(7, "qst.location.p.class.knight.companion.talk", 1, 3),
            mission(8, "qst.location.p.world.side", 1, 3),
        ]);
        let missions = Missions::from_list(all.collect());
        let under_way = |log: &Log| story.is_under_way(&missions, log, "knight");
        let mut log = Log::default();
        assert!(!under_way(&log));
        // A reward, another class's mission, the story's variables, a talk
        // with a companion and a side mission.
        for other in 4..=8 {
            log.take(other);
        }
        log.finish(4);
        assert!(!under_way(&log));
        assert!(story.is_under_way(&missions, &log, "other"));
        log.take(1);
        assert!(under_way(&log));
        log.abandon(1);
        assert!(!under_way(&log));
        log.take(1);
        log.finish(1);
        assert!(under_way(&log));
    }

    #[test]
    fn a_granted_mission_skips_its_empty_first_step() {
        let (missions, _) = fixture();
        let mut log = Log::default();
        let mut give = node(1, &[]);
        give.grants = vec![2];
        assert_eq!(
            apply_node(&missions, &mut log, &give),
            vec![Event::Granted { quest: 2, step: 2 }]
        );
        assert_eq!(log.step(2), Some(2));
        // Granting again does nothing.
        assert!(apply_node(&missions, &mut log, &give).is_empty());
    }

    #[test]
    fn only_a_repeatable_mission_is_given_and_finished_twice() {
        use crate::quests::{Mission, Missions};
        const DAILY: u64 = 7;
        const STORY: u64 = 8;
        let missions = Missions::from_list(vec![
            Mission {
                id: DAILY,
                repeatable: true,
                ..Default::default()
            },
            Mission {
                id: STORY,
                ..Default::default()
            },
        ]);
        let mut give = node(1, &[]);
        give.grants = vec![DAILY, STORY];
        let mut turn_in = node(2, &[]);
        turn_in.ends = vec![DAILY, STORY];
        let mut log = Log::default();
        apply_node(&missions, &mut log, &give);
        apply_node(&missions, &mut log, &turn_in);
        log.set_variable(DAILY, 0x7_0005, 1);
        log.set_variable(STORY, 0x8_0005, 1);

        assert_eq!(
            apply_node(&missions, &mut log, &give),
            vec![Event::Granted {
                quest: DAILY,
                step: 1
            }]
        );
        assert_eq!(log.variable(DAILY, 0x7_0005), None, "its choices are open");
        assert_eq!(log.progress(STORY), Some(Progress::Done));
        assert_eq!(log.variable(STORY, 0x8_0005), Some(1), "a story is kept");
        // The event the rewards are paid on comes again.
        assert_eq!(
            apply_node(&missions, &mut log, &turn_in),
            vec![Event::Completed { quest: DAILY }]
        );

        // A repeatable flag granted and ended at once is not a mission taken
        // again.
        let mut flag = node(3, &[]);
        flag.grants = vec![DAILY];
        flag.ends = vec![DAILY];
        assert!(apply_node(&missions, &mut log, &flag).is_empty());
    }

    #[test]
    fn a_conversation_that_ends_a_flashpoint_finishes_its_access_mission() {
        use crate::quests::{Mission, MissionStep, MissionTask, Missions};
        const ACCESS: u64 = 7;
        const RUN: u64 = 8;
        let missions = Missions::from_list(vec![
            Mission {
                id: ACCESS,
                name: "qst.access".into(),
                steps: vec![MissionStep {
                    branch: 1,
                    number: 1,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: fmt_swtor::qst::task_key(1, 1, 1),
                        count: 1,
                        kills: vec![RUN],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            },
            Mission {
                id: RUN,
                name: "qst.run".into(),
                ..Default::default()
            },
        ]);
        let mut log = Log::default();
        log.take(ACCESS);
        log.take(RUN);
        let mut end = node(1, &[]);
        end.ends = vec![RUN];
        assert_eq!(
            apply_node(&missions, &mut log, &end),
            vec![
                Event::Completed { quest: RUN },
                Event::TaskDone {
                    quest: ACCESS,
                    step: 1,
                    key: fmt_swtor::qst::task_key(1, 1, 1),
                },
                Event::Completed { quest: ACCESS }
            ]
        );
    }

    #[test]
    fn a_choice_keeps_its_side_points_influence_and_variable() {
        let (missions, _) = fixture();
        let mut log = Log::default();
        let mut light = node(1, &[]);
        light.force_reward = fmt_swtor::cnv::ForceReward::LightSide;
        light.force_reward_size = Some(SIDE_POINTS_BY_SIZE[1].0);
        light.transaction_reward = Some(fmt_swtor::cnv::Transaction {
            influence: vec![(0xe000_0000_0000_0007, 300)],
            ..Default::default()
        });
        light.action = Some((0xe000_0000_0000_0099, vec![0x0000_0000_0099_0003]));
        apply_node(&missions, &mut log, &light);
        let mut dark = node(2, &[]);
        dark.force_reward = fmt_swtor::cnv::ForceReward::DarkSide;
        apply_node(&missions, &mut log, &dark);
        assert_eq!(log.alignment(), (100, SIDE_POINTS_UNSIZED));
        assert_eq!(log.influence(0xe000_0000_0000_0007), 300);
        assert_eq!(
            log.variable(0xe000_0000_0000_0099, 0x0000_0000_0099_0003),
            Some(1),
            "a variable no task owns is still kept"
        );
    }

    #[test]
    fn setting_a_tasks_variable_does_it_and_moves_the_mission_on() {
        let (missions, _) = fixture();
        let mut log = Log::default();
        log.take(1);
        log.set_step(1, 2);
        let mut act = node(1, &[]);
        act.action = Some((1, vec![(1 << 16) | 2, 1, 11]));
        let events = apply_node(&missions, &mut log, &act);
        assert_eq!(
            events,
            vec![
                Event::TaskDone {
                    quest: 1,
                    step: 2,
                    key: task_key(1, 2, 1)
                },
                Event::Advanced {
                    quest: 1,
                    from: 2,
                    to: 3
                },
            ]
        );
        // A script variable no task owns, set while the quest is at a step
        // only a conversation can finish (the last one here), finishes it.
        act.action = Some((1, vec![(1 << 16) | 0x99, 1, 11]));
        assert_eq!(
            apply_node(&missions, &mut log, &act),
            vec![
                Event::Set {
                    quest: 1,
                    variable: "go_somewhere".into()
                },
                Event::Completed { quest: 1 }
            ]
        );
        assert_eq!(log.progress(1), Some(Progress::Done));
        assert_eq!(log.variable(1, (1 << 16) | 0x99), Some(1), "and is kept");
    }

    #[test]
    fn the_confrontations_last_choice_moves_the_mission_down_its_branch() {
        use crate::quests::{Mission, MissionStep, MissionTask, Missions};
        // Dark Temptations at 6001: "Go in peace" (#340) sets the peaceful
        // flag and skips the fight; "You made a deal with a monster" ends
        // on #836, which sets the fight flag, and the fight step follows.
        const QUEST: u64 = 0xe000_a9cb_998f_eba9;
        const PEACE: u64 = 0xa9cb_998f_eba9_00ce;
        const FIGHT: u64 = 0xa9cb_998f_eba9_026a;
        let step = |branch: i64, number: i64, kills: bool, next: &[i64]| MissionStep {
            branch,
            number,
            tasks: vec![MissionTask {
                number: 1,
                key: number as u32,
                kills: if kills { vec![0xaa] } else { vec![] },
                count: 1,
                ..Default::default()
            }],
            next_branches: next.to_vec(),
            ..Default::default()
        };
        let missions = Missions::from_list(vec![Mission {
            id: QUEST,
            steps: vec![
                step(6, 6001, false, &[]),
                step(6, 6002, true, &[]),
                step(6, 6003, false, &[12]),
                step(12, 12001, false, &[]),
            ],
            variables: vec![
                (PEACE, "cnv_dealt_peacefully_pilgrims".into()),
                (FIGHT, "cnv_chose_to_fight_pilgrims".into()),
            ],
            ..Default::default()
        }]);
        for (flag, to) in [(FIGHT, 6002), (PEACE, 12001)] {
            let mut log = Log::default();
            log.take(QUEST);
            log.set_step(QUEST, 6001);
            let mut choice = node(836, &[]);
            choice.action = Some((QUEST, vec![flag, 1, 0xb]));
            let events = apply_node(&missions, &mut log, &choice);
            assert!(
                events.contains(&Event::Advanced {
                    quest: QUEST,
                    from: 6001,
                    to
                }),
                "{flag:x}: {events:?}"
            );
        }
    }

    #[test]
    fn an_end_completes_and_a_grant_then_end_is_done_at_once() {
        let (missions, story) = fixture();
        let _ = story;
        let mut log = Log::default();
        let mut reward = node(1, &[]);
        reward.grants = vec![4];
        reward.ends = vec![4];
        let events = apply_node(&missions, &mut log, &reward);
        assert_eq!(
            events,
            vec![
                Event::Granted { quest: 4, step: 2 },
                Event::Completed { quest: 4 }
            ]
        );
        assert_eq!(log.progress(4), Some(Progress::Done));
    }

    #[test]
    fn set_variable_updates_log_before_advancing_esseles_branches() {
        use crate::quests::{Mission, MissionStep, MissionTask, Missions};
        const ESSELES: u64 = 0xe000_a933_3dde_4d16;
        const CHOSE_SAVE: u64 = 0xa933_3dde_4d16_00a0;
        const CHOSE_KILL: u64 = 0xa933_3dde_4d16_00a1;

        let step = |branch: i64, number: i64, kills: bool, next: &[i64]| MissionStep {
            branch,
            number,
            tasks: vec![MissionTask {
                number: 1,
                key: task_key(branch, number % 1000, 1),
                kills: if kills { vec![0xbb] } else { vec![] },
                count: 1,
                ..Default::default()
            }],
            next_branches: next.to_vec(),
            ..Default::default()
        };
        let missions = Missions::from_list(vec![Mission {
            id: ESSELES,
            name: "qst.location.flashpoint.republic.act_one.capital.republic_transition_arc".into(),
            steps: vec![
                step(1, 8, false, &[2, 3]),
                step(2, 2001, false, &[]),
                step(2, 2002, true, &[]),
                step(3, 3001, false, &[]),
            ],
            variables: vec![
                (CHOSE_SAVE, "chose_engineers_save".into()),
                (CHOSE_KILL, "chose_engineers_kill".into()),
            ],
            ..Default::default()
        }]);

        let mut log = Log::default();
        log.take(ESSELES);
        log.set_step(ESSELES, 8);
        let events = set_variable(&missions, &mut log, ESSELES, CHOSE_SAVE);
        assert_eq!(log.variable(ESSELES, CHOSE_SAVE), Some(1));
        assert!(events.contains(&Event::Advanced {
            quest: ESSELES,
            from: 8,
            to: 3001,
        }));
        assert_eq!(log.step(ESSELES), Some(3001));
    }

    #[test]
    fn multi_grant_opening_node_defers_to_chosen_difficulty_hook() {
        use crate::quests::{Mission, MissionStep, MissionTask, Missions};
        const VET: u64 = 0xe000_0a45_a0df_1656;
        const STORY: u64 = 0xe000_a42c_7d51_82ae;
        const MASTER: u64 = 0xe000_c918_07e8_2cb3;

        let access_mission = |id: u64, name: &str| Mission {
            id,
            name: name.into(),
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 1,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 1, 1),
                        state: Some(fmt_swtor::qst::UNSTARTED_STATE),
                        count: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 2,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 2, 1),
                        text: Some("Board the Esseles".into()),
                        count: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![
            access_mission(VET, "qst.fp.veteran"),
            access_mission(STORY, "qst.fp.story"),
            access_mission(MASTER, "qst.fp.master"),
        ]);

        let mut opener = node(1, &[93, 95, 96]);
        opener.grants = vec![VET, STORY, MASTER];

        let mut pick_vet = node(93, &[]);
        pick_vet.hook = Some((VET, fmt_swtor::qst::UNSTARTED_STATE, 1));
        let mut pick_story = node(95, &[]);
        pick_story.hook = Some((STORY, fmt_swtor::qst::UNSTARTED_STATE, 1));
        let mut pick_master = node(96, &[]);
        pick_master.hook = Some((MASTER, fmt_swtor::qst::UNSTARTED_STATE, 1));

        let conv = Conversation {
            root: vec![1],
            nodes: vec![opener.clone(), pick_vet, pick_story.clone(), pick_master],
            ..Default::default()
        };

        let mut log = Log::default();
        assert!(apply_node_in(&missions, &mut log, &opener, Some(&conv)).is_empty());
        assert_eq!(log.progress(VET), None);
        assert_eq!(log.progress(STORY), None);
        assert_eq!(log.progress(MASTER), None);

        let events = apply_node_in(&missions, &mut log, &pick_story, Some(&conv));
        assert_eq!(
            events,
            vec![Event::Granted {
                quest: STORY,
                step: 2
            }]
        );
        assert_eq!(log.step(STORY), Some(2));
        assert_eq!(log.progress(VET), None);
        assert_eq!(log.progress(MASTER), None);
    }
}
