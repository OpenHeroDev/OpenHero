//! Conversations without a window: find one in the install, read the quests
//! it checks, pick where it starts from the player's quest log, walk it node
//! to node, and work out the camera each line asks for. The viewer draws
//! what this decides; nothing here needs one, so it is tested without a GPU.

use fmt_swtor::cnv::{CameraAction, CameraActionKind, Conversation, Node, QuestCondition, Truth};
use fmt_swtor::qst::{Quest, UNSTARTED_STATE};
use sim::quests::Progress;
use std::collections::{HashMap, HashSet, VecDeque};

use swtor_prep::camera::{self, CameraClip, CameraPose, Conventions, Easing, Placement};
use swtor_prep::conventions::{self, FramedCamera};
use swtor_prep::math::{Quat, Transform, V3};
/// The catalog and what a conversation's objects resolve to, re-exported
/// so a caller needs one path for both.
pub use swtor_world::catalog::{Objects, PrototypeCatalog, find_conversation};

/// Every quest a conversation's nodes check, without repeats.
pub fn quests_checked(c: &Conversation) -> Vec<u64> {
    let mut out: Vec<u64> = c
        .nodes
        .iter()
        .flat_map(|n| n.quests.iter().map(|q| q.quest))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Every quest whose record says who the conversation can be had with and
/// what it offers: those it checks ([`quests_checked`]) and those it grants.
pub fn quests_named(c: &Conversation) -> Vec<u64> {
    let mut out = quests_checked(c);
    out.extend(c.nodes.iter().flat_map(|n| n.grants.iter().copied()));
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether the finished mission `quest` can be taken again now. A daily or
/// weekly mission can't until it has reset, nor on a weekday it is not
/// played on.
fn is_repeatable(quest: u64, quests: &HashMap<u64, Quest>, log: &sim::quests::Log) -> bool {
    quests.get(&quest).is_some_and(|q| q.repeatable) && !log.is_held_back(quest)
}

/// The states conversations see `quest` in, `None` when it is not held.
fn states_of(quest: u64, quests: &HashMap<u64, Quest>, log: &sim::quests::Log) -> Option<Vec<i64>> {
    match log.progress(quest)? {
        Progress::At(step) => Some(
            quests
                .get(&quest)
                .map(|record| record.states_at(step))
                .unwrap_or_default(),
        ),
        // A finished quest is in the shared state of a quest's last
        // step, as the game shows it to conversations. One that can be
        // taken again is also in the state the nodes that grant it test
        // for [verify: the two together].
        Progress::Done => {
            let mut states = vec![fmt_swtor::qst::FINAL_STATE];
            if is_repeatable(quest, quests, log) {
                states.push(UNSTARTED_STATE);
            }
            Some(states)
        }
    }
}

/// Whether a quest condition holds for a quest in `states` (`None`: not held).
fn holds(q: &QuestCondition, states: Option<Vec<i64>>) -> bool {
    match (states, q.steps.is_empty()) {
        (Some(states), false) => q.steps.iter().any(|s| states.contains(s)),
        (None, false) => q.steps.contains(&UNSTARTED_STATE),
        (at, true) => q.flag.is_none_or(|f| f == at.is_some()),
    }
}

/// The value of a condition's term `r` for this player, as far as it is known.
fn value_of(
    r: u64,
    quests: &HashMap<u64, Quest>,
    log: &sim::quests::Log,
    class: &str,
    female: bool,
) -> Option<i64> {
    fmt_swtor::cnv::player_term(r, class, female)
        .or_else(|| log.variable(quest_of_variable(r), r))
        .or_else(|| quest_term(r, quests, log, 0))
        .or_else(|| starting_value(r, quests))
}

/// The nodes that can follow `from`, which comes first, through branches that
/// are `open`. It walks 400 nodes at most.
fn reachable<'a>(c: &'a Conversation, from: i64, open: &dyn Fn(&Node) -> bool) -> Vec<&'a Node> {
    const MAX_NODES: usize = 400;
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([from]);
    let mut out = Vec::new();
    while let Some(id) = queue.pop_front() {
        if seen.len() >= MAX_NODES || !seen.insert(id) {
            continue;
        }
        let Some(node) = c.resolve(id) else {
            continue;
        };
        out.push(node);
        let next = node.next.iter().filter_map(|n| c.resolve(*n));
        queue.extend(next.filter(|n| open(n)).map(|n| n.id));
    }
    out
}

/// The missions that `n` gives. It grants them, or its hook starts them. One
/// that it ends as well is a reward and no mission to play.
fn given_by(n: &Node) -> impl Iterator<Item = u64> + '_ {
    let started = n.hook.filter(|(_, state, _)| *state == UNSTARTED_STATE);
    let given = n.grants.iter().copied();
    given
        .chain(started.map(|(quest, ..)| quest))
        .filter(|q| !n.ends.contains(q))
}

/// The missions that a conversation can give.
pub fn missions_given(c: &Conversation) -> HashSet<u64> {
    c.nodes.iter().flat_map(given_by).collect()
}

/// Where the conversation starts for a player of `class` with this quest
/// log: its quest steps, and the quest variables earlier choices saved
/// ([`fmt_swtor::cnv::Conversation::start_with`]). If that start is about no
/// mission they hold and offers none, the conversation gives a mission that they
/// gave up once more ([`start_again`]).
pub fn start(
    c: &Conversation,
    quests: &HashMap<u64, Quest>,
    log: &sim::quests::Log,
    class: &str,
    female: bool,
) -> Option<i64> {
    opening(c, quests, log, class, female).map(|(start, _)| start)
}

/// [`start`], and the missions the player gave up that it gives once more.
fn opening(
    c: &Conversation,
    quests: &HashMap<u64, Quest>,
    log: &sim::quests::Log,
    class: &str,
    female: bool,
) -> Option<(i64, Vec<u64>)> {
    let usual = c
        .start_with(&|q| states_of(q, quests, log), &|r| {
            value_of(r, quests, log, class, female)
        })
        .map(|n| n.id);
    start_again(c, quests, log, class, female, usual).or_else(|| Some((usual?, Vec::new())))
}

/// The start that gives a mission the player gave up or failed once more, and
/// the missions it gives.
///
/// The talk that ends one mission often gives the next one, and it opens only
/// on the last step of the first. That step is over for good, so a mission
/// given up after such a talk was lost. What the talk asks of a finished
/// mission therefore counts as met here, as it was when the mission was given.
///
/// The start the talk opens on otherwise, `usual`, goes first if it is about a
/// mission the player holds or offers them one.
fn start_again(
    c: &Conversation,
    quests: &HashMap<u64, Quest>,
    log: &sim::quests::Log,
    class: &str,
    female: bool,
    usual: Option<i64>,
) -> Option<(i64, Vec<u64>)> {
    let gives = |n: &Node, q: &u64| given_by(n).any(|given| given == *q);
    let given_up: Vec<u64> = log
        .abandoned()
        .filter(|q| log.progress(*q).is_none() && !log.is_held_back(*q))
        .filter(|q| c.nodes.iter().any(|n| gives(n, q)))
        .collect();
    if given_up.is_empty() {
        return None;
    }
    if let Some(usual) = usual {
        let held = |q: u64| log.step(q).is_some();
        let shown = |q: u64| quests.get(&q).is_some_and(|q| !q.hidden);
        let about_held = |n: &&Node| {
            let asks = n.quests.iter().map(|q| q.quest);
            let sets = n.action.iter().map(|(q, _)| *q);
            asks.chain(sets).any(|q| held(q) && shown(q))
                || n.ends.iter().any(|q| held(*q))
                || n.hook.is_some_and(|(q, ..)| held(q))
        };
        let nodes = open_nodes(c, usual, quests, log, class, female);
        if nodes.iter().any(about_held) || !offered(&nodes, quests, log).is_empty() {
            return None;
        }
    }
    let over = |q: u64| log.progress(q) == Some(Progress::Done);
    let met = |q: &QuestCondition| {
        if over(q.quest) {
            q.steps.is_empty() && q.flag != Some(false)
                || q.steps.iter().any(|s| *s != UNSTARTED_STATE)
        } else {
            holds(q, states_of(q.quest, quests, log))
        }
    };
    let states = |q: u64| {
        if !over(q) {
            return states_of(q, quests, log);
        }
        let asked = c.nodes.iter().flat_map(|n| &n.quests);
        let steps = asked.filter(|a| a.quest == q).flat_map(|a| &a.steps);
        Some(steps.copied().filter(|s| *s != UNSTARTED_STATE).collect())
    };
    // The choices saved in finished missions decide among the starts. If they
    // rule out every start, they were made in this talk, so they count as not
    // made yet.
    for choices_made in [true, false] {
        let value = |r: u64| {
            let quest = quest_of_variable(r);
            let changed = over(quest) || given_up.contains(&quest);
            if changed && quest_term(r, quests, log, 0).is_some() {
                // Whether it was held or finished was different then.
                None
            } else if over(quest) && !choices_made {
                starting_value(r, quests)
            } else {
                value_of(r, quests, log, class, female)
            }
        };
        let term = |r: u64| value(r).or_else(|| c.sets_variable(r).then_some(0));
        let open = |n: &Node| {
            n.allows(class, female)
                && n.quests.iter().all(met)
                && fmt_swtor::cnv::eval_condition(&n.condition, &term) != Truth::False
        };
        let given_from = |start: i64| -> Vec<u64> {
            let nodes = reachable(c, start, &open);
            let given = |q: &u64| nodes.iter().any(|n| gives(n, q));
            given_up.iter().copied().filter(given).collect()
        };
        let giving: Vec<i64> = c
            .root
            .iter()
            .copied()
            .filter(|id| c.resolve(*id).is_some_and(open) && !given_from(*id).is_empty())
            .collect();
        if let Some(n) = c.start_among(&giving, &states, &value) {
            return Some((n.id, given_from(n.id)));
        }
    }
    None
}

/// The missions a conversation would offer this player now: from the start
/// it opens on ([`start`]), every node reachable through branches this
/// player could take (condition not false, quest steps holding, class and
/// gender allowed) that grants a quest they don't hold, and have not finished
/// unless `quests` says it is repeatable. A mission that is not played on
/// this weekday is no offer, nor is one whose prerequisite the player has not
/// met. A prerequisite that can't be worked out does not count against it.
/// A quest granted and
/// ended on the same node is a reward or a flag, not an offer. How the
/// game's map knows a mission giver (`QuestNpcGrant`).
pub fn offers(
    c: &Conversation,
    quests: &HashMap<u64, Quest>,
    log: &sim::quests::Log,
    class: &str,
    female: bool,
) -> Vec<u64> {
    let Some((start, again)) = opening(c, quests, log, class, female) else {
        return Vec::new();
    };
    let nodes = open_nodes(c, start, quests, log, class, female);
    let mut out = offered(&nodes, quests, log);
    for q in again {
        if !out.contains(&q) {
            out.push(q);
        }
    }
    out
}

/// The nodes this player can come to from `start`.
fn open_nodes<'a>(
    c: &'a Conversation,
    start: i64,
    quests: &HashMap<u64, Quest>,
    log: &sim::quests::Log,
    class: &str,
    female: bool,
) -> Vec<&'a Node> {
    // A variable this conversation sets but the character hasn't is 0, as
    // in `Conversation::start_with`.
    let term = |r: u64| {
        value_of(r, quests, log, class, female).or_else(|| c.sets_variable(r).then_some(0))
    };
    let met = |q: &QuestCondition| {
        let states = match log.progress(q.quest) {
            Some(Progress::Done) if is_repeatable(q.quest, quests, log) => {
                Some(vec![UNSTARTED_STATE])
            }
            Some(Progress::Done) => Some(vec![]),
            _ => states_of(q.quest, quests, log),
        };
        holds(q, states)
    };
    // A branch the character can't take is dropped, as the game would
    // (unlike a walk, which keeps them all rather than stall).
    reachable(c, start, &|n| {
        n.allows(class, female)
            && n.quests.iter().all(met)
            && fmt_swtor::cnv::eval_condition(&n.condition, &term) != Truth::False
    })
}

/// The missions that `nodes` grant and the player could take now.
fn offered(nodes: &[&Node], quests: &HashMap<u64, Quest>, log: &sim::quests::Log) -> Vec<u64> {
    let mut out = Vec::new();
    for node in nodes {
        for q in &node.grants {
            let can_take = match log.progress(*q) {
                None => !log.is_held_back(*q),
                Some(Progress::At(_)) => false,
                Some(Progress::Done) => is_repeatable(*q, quests, log),
            };
            let eligible = ((*q & 0xffff_ffff_ffff) << 16) | fmt_swtor::qst::QUEST_TERM_ELIGIBLE;
            if can_take
                && !node.ends.contains(q)
                && !out.contains(q)
                && quest_term(eligible, quests, log, 0) != Some(0)
            {
                out.push(*q);
            }
        }
    }
    out
}

/// The value of a quest term the game works out rather than saves
/// (`fmt_swtor::qst::QUEST_TERM_*`): whether the character holds the quest,
/// has ever completed it, or may be given it (not held, not completed
/// unless it is repeatable, and its prerequisite holds). A conversation start that hands out A New Master asks for its
/// eligibility, which Slaying the Beast's completion gives; taken as
/// unknown it opened Overseer Tremel's talk at A New Master for a Sith
/// Warrior still on Arm Yourself. `None` for a variable the quest declares
/// itself, or a quest not in `quests` when its prerequisite is needed.
pub fn quest_term(
    variable: u64,
    quests: &HashMap<u64, Quest>,
    log: &sim::quests::Log,
    depth: u8,
) -> Option<i64> {
    use fmt_swtor::qst::{QUEST_TERM_COMPLETED, QUEST_TERM_ELIGIBLE, QUEST_TERM_HELD};
    let quest = quest_of_variable(variable);
    let n = variable & 0xffff;
    if ![QUEST_TERM_HELD, QUEST_TERM_COMPLETED, QUEST_TERM_ELIGIBLE].contains(&n) || depth > 4 {
        return None;
    }
    let record = quests.get(&quest);
    if record.is_some_and(|q| q.variables.iter().any(|(id, _)| *id == variable)) {
        return None;
    }
    let progress = log.progress(quest);
    Some(match n {
        QUEST_TERM_HELD => i64::from(matches!(progress, Some(sim::quests::Progress::At(_)))),
        QUEST_TERM_COMPLETED => i64::from(log.has_finished(quest)),
        _ => {
            let again = progress == Some(sim::quests::Progress::Done)
                && record.is_some_and(|q| q.repeatable)
                && !log.is_held_back(quest);
            let not_today = progress.is_none() && log.is_held_back(quest);
            if (progress.is_some() && !again) || not_today {
                0
            } else {
                let q = record?;
                let term = |r: u64| {
                    log.variable(quest_of_variable(r), r)
                        .or_else(|| quest_term(r, quests, log, depth + 1))
                };
                match fmt_swtor::cnv::eval_condition(&q.prerequisite, &term) {
                    fmt_swtor::cnv::Truth::True => 1,
                    fmt_swtor::cnv::Truth::False => 0,
                    fmt_swtor::cnv::Truth::Unknown => return None,
                }
            }
        }
    })
}

/// The value a quest variable starts at, as its quest in `quests`
/// declares it ([`fmt_swtor::qst::Quest::defaults`]).
pub fn starting_value(variable: u64, quests: &HashMap<u64, Quest>) -> Option<i64> {
    quests
        .get(&quest_of_variable(variable))?
        .default_of(variable)
}

/// The quest a quest variable belongs to: the variable's id is the quest's
/// without its top 16 bits, shifted up 16, plus the variable's number.
pub fn quest_of_variable(variable: u64) -> u64 {
    0xe000_0000_0000_0000 | (variable >> 16)
}

/// Playing a conversation: the node it is at and what can follow.
#[derive(Debug, Clone)]
pub struct Walk {
    pub conversation: Conversation,
    pub at: Option<i64>,
    /// Every node the walk has entered, in order, start included: the game
    /// drains it to apply what each node does to the quest log
    /// (`fmt_swtor::cnv::Node::grants`, `ends`, `action`), silent routing
    /// nodes too.
    pub entered: Vec<i64>,
    /// The quest variables this character has, as far as the walk knows:
    /// the saved ones it started with ([`Walk::know`]) and what the nodes it
    /// has entered set since. Branches are weighed against them.
    pub known: HashMap<u64, i64>,
    /// The starting values ([`fmt_swtor::qst::Quest::defaults`]) of the
    /// variables its conditions read: what one holds while the character
    /// hasn't set it. A quest's constants are never set (the Consular's
    /// hologram talks branch on `most_recently_used_holo` equalling
    /// `const_northeast` 1 to `const_southwest` 4).
    pub starting: HashMap<u64, i64>,
    /// Nodes whose line says nothing: the string is empty (the player's
    /// unspoken replies, "Goodbye." or "[Attack]" on the wheel, whose only
    /// text is the wheel's paraphrase) or the install lacks it. Nothing is
    /// shown or voiced for them; they play their own timeline, if any, and
    /// pass on like a node with no line ([`Walk::says_something`]).
    pub mute: std::collections::HashSet<i64>,
    /// The player's lines that have no text for the wheel. One that is the
    /// only thing to follow is spoken without asking ([`Walk::speaks_alone`]).
    pub unprompted: std::collections::HashSet<i64>,
    /// The player picked a reply that says nothing, and nobody has said
    /// anything since.
    silent_reply: bool,
}

/// Returns the real `.stb` dialogue-wheel paraphrase when present, falling back
/// to [`wheel_text`] on the spoken line only when the string table omits a
/// paraphrase variant.
pub fn wheel_text_or_paraphrase(paraphrase: Option<&str>, spoken: &str) -> String {
    if let Some(short) = paraphrase.map(str::trim).filter(|s| !s.is_empty()) {
        return short.to_string();
    }
    wheel_text(spoken)
}

/// Fallback wheel text when a line's `.stb` entry has no paraphrase variant:
/// trims the spoken line to one short phrase at a word boundary so it fits in
/// its wedge.
pub fn wheel_text(line: &str) -> String {
    const MAX: usize = 32;
    let one_line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= MAX {
        return one_line;
    }
    let mut cut: String = one_line.chars().take(MAX).collect();
    if let Some((at, _)) = cut.rsplit_once(' ') {
        cut.truncate(at.len());
    }
    let cut = cut.trim_end_matches([' ', ',', '.', ';', ':', '!', '?', '-']);
    format!("{cut}…")
}

impl Walk {
    pub fn new(conversation: Conversation, start: i64) -> Walk {
        let mut walk = Walk {
            conversation,
            at: Some(start),
            entered: vec![start],
            known: HashMap::new(),
            starting: HashMap::new(),
            mute: Default::default(),
            unprompted: Default::default(),
            silent_reply: false,
        };
        walk.note_action(start);
        walk
    }

    /// The same conversation played again from `start`, knowing what `log`
    /// holds; its starting values and silent lines are kept.
    pub fn restart_at(&mut self, start: i64, log: &sim::quests::Log) {
        let starting = std::mem::take(&mut self.starting);
        let mute = std::mem::take(&mut self.mute);
        let unprompted = std::mem::take(&mut self.unprompted);
        let conversation = std::mem::take(&mut self.conversation);
        *self = Walk::new(conversation, start);
        self.starting = starting;
        self.mute = mute;
        self.unprompted = unprompted;
        self.know(log);
    }

    /// The quest variables this conversation's conditions read.
    fn read_variables(&self) -> Vec<u64> {
        self.conversation
            .nodes
            .iter()
            .flat_map(|n| fmt_swtor::cnv::condition_references(&n.condition))
            .filter(|&r| fmt_swtor::cnv::player_term(r, "", false).is_none())
            .collect()
    }

    /// Takes in the quest variables `log` holds for every variable this
    /// conversation's conditions read, so its branches follow the choices
    /// the character saved; one it doesn't hold has its starting value
    /// ([`Walk::know_starting_values`]).
    pub fn know(&mut self, log: &sim::quests::Log) {
        let none = HashMap::new();
        for r in self.read_variables() {
            // A saved variable, else whether a quest is held or completed.
            if let Some(v) = log
                .variable(quest_of_variable(r), r)
                .or_else(|| quest_term(r, &none, log, 0))
                .or_else(|| self.starting.get(&r).copied())
            {
                self.known.insert(r, v);
            }
        }
    }

    /// Takes in the starting values `quests` declare for the variables this
    /// conversation's conditions read, for those not known already.
    pub fn know_starting_values(&mut self, quests: &HashMap<u64, Quest>) {
        for r in self.read_variables() {
            let Some(v) = starting_value(r, quests) else {
                continue;
            };
            self.starting.insert(r, v);
            self.known.entry(r).or_insert(v);
        }
    }

    /// What entering node `id` sets, as the game will save it.
    fn note_action(&mut self, id: i64) {
        let Some((_, expression)) = self.conversation.node(id).and_then(|n| n.action.clone())
        else {
            return;
        };
        if let Some(&variable) = expression.first() {
            let before = self.known.get(&variable).copied().unwrap_or(0);
            let (known, starting) = (&self.known, &self.starting);
            let after = crate::story::expression_result_with(&expression, before, &|v| {
                known.get(&v).or_else(|| starting.get(&v)).copied()
            });
            self.known.insert(variable, after);
        }
    }

    /// Move to `id`, or end the walk with `None`, noting a node entered.
    fn go(&mut self, id: Option<i64>) {
        if let Some(id) = id {
            self.entered.push(id);
            self.note_action(id);
        }
        self.at = id;
        if let Some(n) = self.node() {
            let reply = n.speaker.is_none() && n.line.is_some();
            self.silent_reply = !self.says_something(n) && (reply || self.silent_reply);
        }
    }

    /// Whether the player's line `n` is spoken without a wheel, being the only
    /// node that follows the current one. That is so for a line without a text
    /// for the wheel. It is also so when the player has just picked a reply that
    /// says nothing, because the line then gives that reply its voice (Relnex:
    /// "I'll bring them back." leads to "We'll get them back."). Any other
    /// single reply is a prompt, such as "[Open the backpack]". One that costs
    /// something is always asked for.
    fn speaks_alone(&self, n: &fmt_swtor::cnv::Node) -> bool {
        self.node().is_some_and(|at| at.next.len() == 1)
            && n.transaction_cost.is_none()
            && (self.unprompted.contains(&n.id) || (self.silent_reply && self.says_something(n)))
    }

    pub fn node(&self) -> Option<&fmt_swtor::cnv::Node> {
        self.conversation.node(self.at?)
    }

    /// Whether node `n` has a line to show and speak: one that is not
    /// [`Walk::mute`].
    pub fn says_something(&self, n: &fmt_swtor::cnv::Node) -> bool {
        n.line.is_some() && !self.mute.contains(&n.id)
    }

    /// The nodes that can follow the current one, through link nodes.
    /// Several, or any spoken by the player, are choices; one spoken by
    /// someone else is simply what comes next.
    pub fn options(&self) -> Vec<&fmt_swtor::cnv::Node> {
        let Some(n) = self.node() else { return vec![] };
        n.next
            .iter()
            .filter_map(|id| self.conversation.resolve(*id))
            .collect()
    }

    /// Whether the player must pick among [`Walk::options`]: several of
    /// them, or a single line of the player's own that is not spoken without
    /// asking. A single silent player node (no line) is just passed through
    /// with Space.
    pub fn is_choice(&self) -> bool {
        let o = self.options();
        o.len() > 1
            || o.iter()
                .any(|n| n.speaker.is_none() && n.line.is_some() && !self.speaks_alone(n))
    }

    /// Follow-on nodes that a player of `class` and gender may enter. A
    /// node can be limited to some classes and to one gender. If none of the
    /// nodes is allowed, all of them are offered, so a conversation never
    /// stalls.
    pub fn options_for(&self, class: &str, female: bool) -> Vec<&fmt_swtor::cnv::Node> {
        let all = self.options();
        let filtered: Vec<&fmt_swtor::cnv::Node> = all
            .iter()
            .copied()
            .filter(|n| n.allows(class, female))
            .collect();
        let allowed = if filtered.is_empty() { all } else { filtered };
        // The player's replies keep their order on the wheel; the game's
        // own branches go to the one the character's choices decide.
        let wheel = allowed
            .iter()
            .any(|n| n.speaker.is_none() && n.line.is_some());
        let value = |r: u64| {
            fmt_swtor::cnv::player_term(r, class, female).or_else(|| self.known.get(&r).copied())
        };
        self.conversation.weigh_branches(allowed, &value, wheel)
    }

    /// Whether the player must pick a response on the dialogue wheel for
    /// `class`: at least one eligible follow-on node is a spoken player line.
    /// Multiple NPC-spoken branches are automatic engine branches, not wheel
    /// choices.
    pub fn is_choice_for(&self, class: &str, female: bool) -> bool {
        self.options_for(class, female)
            .iter()
            .any(|n| n.speaker.is_none() && n.line.is_some() && !self.speaks_alone(n))
    }

    /// Follow option `i` (0-based) among the `class`-eligible options, ending
    /// the conversation when there are none.
    pub fn pick_for(&mut self, class: &str, female: bool, i: usize) -> bool {
        let options = self.options_for(class, female);
        if options.is_empty() {
            self.go(None);
            return true;
        }
        match options.get(i) {
            Some(n) => {
                self.go(Some(n.id));
                true
            }
            None => false,
        }
    }

    /// Steps automatically past pure routing nodes (no line that says
    /// something and no timed cinematic beat) as long as they do not present a player wheel
    /// choice. Stops at the first spoken line, timed silent beat, choice hub,
    /// or conversation end (at most 16 hops so a cycle cannot hang).
    pub fn skip_silent_routing(&mut self, class: &str, female: bool) {
        for _ in 0..16 {
            let Some(node) = self.node() else { break };
            let has_line = self.says_something(node);
            let has_beat = node.duration(class, female).is_some();
            if has_line || has_beat || self.is_choice_for(class, female) {
                break;
            }
            let next_id = self.options_for(class, female).first().map(|n| n.id);
            match next_id {
                Some(id) if Some(id) != self.at => self.go(Some(id)),
                _ => {
                    if self.options_for(class, female).is_empty() {
                        self.go(None);
                    }
                    break;
                }
            }
        }
    }

    /// Follow option `i` (0-based); the end of the conversation when there
    /// is none. False if `i` is not an option.
    pub fn pick(&mut self, i: usize) -> bool {
        let options = self.options();
        if options.is_empty() {
            self.go(None);
            return true;
        }
        match options.get(i) {
            Some(n) => {
                self.go(Some(n.id));
                true
            }
            None => false,
        }
    }

    pub fn ended(&self) -> bool {
        self.at.is_none()
    }

    /// What to show: the current node and its options, one line each.
    /// `line` gives a node's text if it may be shown, else a stand-in is
    /// shown (its line's number and length).
    pub fn panel(
        &self,
        speaker: &dyn Fn(Option<u64>) -> String,
        line: &dyn Fn(&fmt_swtor::cnv::Node) -> String,
    ) -> Vec<String> {
        let Some(n) = self.node() else {
            return vec!["(the conversation has ended: Esc to close)".into()];
        };
        let mut out = vec![format!(
            "[node {}] {}: {}",
            n.id,
            speaker(n.speaker),
            line(n)
        )];
        let options = self.options();
        if options.is_empty() {
            out.push("  Space: end".into());
        } else if self.is_choice() {
            for (i, o) in options.iter().enumerate() {
                out.push(format!("  {}: [node {}] {}", i + 1, o.id, line(o)));
            }
        } else {
            out.push("  Space: continue".into());
        }
        out
    }
}

/// Keys a second in a pan's clip.
pub const PAN_KEYS_PER_SECOND: f32 = 30.0;

/// A conversation's stage, placed in the area: its camera marks, their
/// angles read the stage's own way, relative to `origin`.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    /// The stage object's name (`stg.…`).
    pub name: String,
    /// Where the stage stands in the area, in game space (metres, Z up).
    pub origin: Transform,
    /// How the stage's marks are read: its axes, angle signs and field of
    /// view, settled from the stage's own data (`swtor_prep::conventions`).
    pub conventions: Conventions,
    /// The stage's camera marks, their angles as the stage's reading gives
    /// them.
    pub marks: Vec<FramedCamera>,
}

impl Stage {
    /// Mark `index` as a camera in the area.
    pub fn pose(&self, index: usize) -> CameraPose {
        camera::camera_pose(&self.origin, &self.marks[index].mark, &self.conventions)
    }

    /// The mark a line's instruction names (`CAM2`), by name.
    pub fn mark_named(&self, name: &str) -> Option<usize> {
        self.marks
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(name))
    }
}

/// One shot of a conversation: a cut to a mark, or a pan between two.
#[derive(Debug, Clone, PartialEq)]
pub enum Shot {
    /// The camera cut to a mark and holds it.
    Cut(CameraPose),
    /// The camera pans to a mark over the clip's length.
    Pan(CameraClip),
}

impl Shot {
    /// Where the camera stands and looks `seconds` into the shot. A pan's
    /// keys are blended as the clip the game plays; past its end it holds
    /// its last key.
    pub fn pose_at(&self, seconds: f32) -> CameraPose {
        match self {
            Shot::Cut(pose) => *pose,
            Shot::Pan(clip) => {
                let t = seconds.clamp(0.0, clip.length.max(0.0));
                let (eye, rotation) = blend(&clip.positions, &clip.orientations, t);
                CameraPose {
                    eye,
                    rotation,
                    field_of_view: clip.field_of_view,
                }
            }
        }
    }
}

/// The eye and turn of a clip at `seconds`: the keys either side of it,
/// blended in a straight line and the short way round.
fn blend(
    positions: &[(f32, [f32; 3])],
    orientations: &[(f32, [f32; 4])],
    seconds: f32,
) -> (V3, Quat) {
    if positions.is_empty() {
        return (V3::ZERO, Quat::IDENTITY);
    }
    let key = |i: usize| {
        let (at, position) = positions[i];
        let rotation = orientations.get(i).map_or(Quat::IDENTITY, |(_, q)| Quat {
            x: q[0],
            y: q[1],
            z: q[2],
            w: q[3],
        });
        (at, V3::from_array(position), rotation)
    };
    let last = positions.len() - 1;
    let i = positions
        .iter()
        .rposition(|(at, _)| *at <= seconds)
        .unwrap_or(0)
        .min(last);
    if i == last {
        let (_, eye, rotation) = key(last);
        return (eye, rotation);
    }
    let (t0, a, qa) = key(i);
    let (t1, b, qb) = key(i + 1);
    let span = (t1 - t0).max(1e-6);
    let f = ((seconds - t0) / span).clamp(0.0, 1.0);
    (a.lerp(b, f), qa.slerp(qb, f))
}

/// Films a conversation from its stage: the mark the camera last cut or
/// panned to, and how many pans it has made.
#[derive(Debug, Clone)]
pub struct Camera {
    pub stage: Stage,
    /// The mark the camera is on, an index into `stage.marks`.
    pub mark: Option<usize>,
    /// Pans made so far, which number the clips they make.
    pub pans: usize,
}

impl Camera {
    pub fn new(stage: Stage) -> Camera {
        Camera {
            stage,
            mark: None,
            pans: 0,
        }
    }

    /// The shot a line's instructions give, from the mark the camera is on,
    /// and what it did. A cut is immediate; a pan goes from the mark the
    /// camera is on to the one named, over the instruction's seconds. A pan
    /// with no earlier mark has nothing to start from, so it cuts to its own
    /// mark instead: a conversation's first instruction can only be a cut.
    pub fn shot_for(&mut self, actions: &[CameraAction]) -> Option<(Shot, String)> {
        let mut out = None;
        for action in actions {
            let Some(index) = action.mark_name().and_then(|n| self.stage.mark_named(n)) else {
                continue;
            };
            let name = self.stage.marks[index].name.clone();
            if action.kind == CameraActionKind::Set {
                self.mark = Some(index);
                let pose = self.stage.pose(index);
                out = Some((Shot::Cut(pose), format!("cut to {name}")));
                continue;
            }
            let (Some(from), Some(seconds)) = (self.mark, action.seconds) else {
                self.mark = Some(index);
                let pose = self.stage.pose(index);
                out = Some((
                    Shot::Cut(pose),
                    format!("cut to {name} (no mark to pan from)"),
                ));
                continue;
            };
            let clip = camera::move_between(
                self.pans,
                &self.stage.origin,
                &self.stage.marks[from].mark,
                &self.stage.marks[index].mark,
                &self.stage.conventions,
                seconds,
                Easing::Smooth,
                PAN_KEYS_PER_SECOND,
            );
            let from_name = self.stage.marks[from].name.clone();
            self.mark = Some(index);
            match clip {
                Some(clip) => {
                    self.pans += 1;
                    out = Some((
                        Shot::Pan(clip),
                        format!("pan {from_name} -> {name} over {seconds:.2} s"),
                    ));
                }
                None => {
                    let pose = self.stage.pose(index);
                    out = Some((
                        Shot::Cut(pose),
                        format!("cut to {name} (past the last clip number)"),
                    ));
                }
            }
        }
        out
    }
}

/// A conversation's stage, placed in the area by the player's own actor
/// mark: the stage's actor mark for the player says where it stands, so
/// undoing that from the player's place gives the stage's origin.
pub fn stage(
    catalog: &PrototypeCatalog,
    install: &tor_vfs::Install,
    conversation: &Conversation,
    place: Placement,
) -> Result<Stage, String> {
    let want = conversation
        .stage
        .as_deref()
        .ok_or("the conversation names no stage")?;
    let (name, decoded) = catalog
        .stage(install, want)
        .ok_or_else(|| format!("no stage matching {want:?} (or no marks in one)"))?;
    let (conventions, findings) = conventions::stage_conventions(&decoded)
        .ok_or_else(|| format!("{name}: no camera framed an actor it has"))?;
    let best = findings
        .best()
        .ok_or_else(|| format!("{name}: no reading of its cameras"))?;
    let known = conventions::Stage::from_stage(&decoded);
    let player = known
        .actors
        .iter()
        .find(|(mark, _)| player_mark(mark))
        .map(|(_, mark)| *mark);
    let Some(player) = player else {
        return Err(format!("{name}: no player mark (PC1) to place it by"));
    };
    let origin = camera::stage_origin(&place, &player, &conventions);
    let marks = known
        .cameras
        .into_iter()
        .map(|camera_mark| FramedCamera {
            mark: conventions::reading_mark(&camera_mark.mark, best),
            ..camera_mark
        })
        .collect();
    Ok(Stage {
        name,
        origin,
        conventions,
        marks,
    })
}

/// Whether an actor mark is the player's: SWTOR stages name it `PC1` (or
/// `PLAYER`). [verify] against a stage whose shot is known.
fn player_mark(name: &str) -> bool {
    let name = name.trim().to_ascii_uppercase();
    name == "PLAYER" || name.starts_with("PC")
}

/// A conversation camera as a renderer wants it: the eye in metres, the
/// camera's turn, and its vertical field of view in degrees (0 when the mark
/// stored none).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub eye: [f32; 3],
    pub turn: Quat,
    pub field_of_view: f32,
}

/// The renderer's view of a conversation camera's pose. Game space is metres,
/// Z up, forward +Y; a camera everywhere looks down its own −Z with +Y up, so
/// game (x, y, z) is (x, z, −y) — a quarter turn about X — and the camera's
/// own frame takes the same quarter turn. [verify] the axes against a shot
/// once one can be drawn.
pub fn view(pose: &CameraPose) -> View {
    let frame = Quat::from_axis_degrees(V3::X, -90.0);
    View {
        eye: [pose.eye.x, pose.eye.z, -pose.eye.y],
        turn: frame * pose.rotation,
        field_of_view: pose.field_of_view,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn quest_terms_the_game_works_out() {
        let beast: u64 = 0xe000_bdca_4b3f_b368;
        let master: u64 = 0xe000_eaf4_516c_a07d;
        let term = |q: u64, n: u64| ((q & 0xffff_ffff_ffff) << 16) | n;
        let mut quests = HashMap::new();
        quests.insert(
            master,
            Quest {
                prerequisite: vec![term(beast, 2)],
                ..Default::default()
            },
        );
        let mut log = sim::quests::Log::default();
        let eligible = term(master, fmt_swtor::qst::QUEST_TERM_ELIGIBLE);
        assert_eq!(
            quest_term(eligible, &quests, &log, 0),
            Some(0),
            "beast not done"
        );
        // A rival quest that must not have been done ("not", 10).
        let rival = 0xe000_1111_2222_3333;
        let barred = 0xe000_4444_5555_6666;
        quests.insert(
            barred,
            Quest {
                prerequisite: vec![term(rival, 2), 10],
                ..Default::default()
            },
        );
        assert_eq!(quest_term(term(barred, 4), &quests, &log, 0), Some(1));
        log.take(rival);
        log.finish(rival);
        assert_eq!(quest_term(term(barred, 4), &quests, &log, 0), Some(0));
        log.take(beast);
        assert_eq!(quest_term(term(beast, 1), &quests, &log, 0), Some(1));
        log.finish(beast);
        assert_eq!(quest_term(term(beast, 2), &quests, &log, 0), Some(1));
        assert_eq!(quest_term(eligible, &quests, &log, 0), Some(1));
        log.take(master);
        assert_eq!(
            quest_term(eligible, &quests, &log, 0),
            Some(0),
            "held already"
        );
        assert_eq!(quest_term(term(master, 0x10f), &quests, &log, 0), None);
        log.finish(master);
        assert_eq!(quest_term(eligible, &quests, &log, 0), Some(0), "done");
        if let Some(q) = quests.get_mut(&master) {
            q.repeatable = true;
        }
        assert_eq!(quest_term(eligible, &quests, &log, 0), Some(1), "again");
        assert!(log.retake(master));
        assert_eq!(quest_term(eligible, &quests, &log, 0), Some(0), "held");
        assert_eq!(
            quest_term(term(master, 2), &quests, &log, 0),
            Some(1),
            "completed before still counts"
        );
    }

    use super::*;
    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use fmt_swtor::qst::{Branch, Step, Task};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use swtor_world::catalog::{
        CONVERSATION_NAME, ENCOUNTER_SPAWNERS, HYD_ACTION, HYD_ARGUMENT, HYD_EVENT_GROUPS,
        HYD_EVENTS, HYD_GROUP_ACTIONS, HYD_GROUP_CONDITION, HYD_GUARDS, NPC_CONVERSATION,
        PLACEABLE_CONVERSATION, PLACEABLE_PROGRAM, PrototypeSource, SPAWNED_FQN, SPAWNED_ID,
        SPAWNER_ROWS, as_id, as_text, conversation_specs, object_field, rows, unguarded_actions,
    };
    use swtor_world::spawners::{Spawner, SpawnerKind};
    use tor_vfs::{Install, hash, myp};

    fn fields(values: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: values
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        }
    }

    #[test]
    fn a_short_name_finds_records_by_its_last_part() {
        let mut catalog = PrototypeCatalog::default();
        for (name, hash) in [
            ("npc.companion.generic.c2n2", 1),
            ("npp.companion.generic.c2n2", 2),
            ("npc.companion.generic.c2n2_variant", 3),
        ] {
            catalog.index_name(name, hash);
        }
        assert_eq!(
            catalog.names_ending_with("c2n2"),
            ["npc.companion.generic.c2n2", "npp.companion.generic.c2n2"]
        );
        assert_eq!(catalog.names_ending_with(" C2N2 ").len(), 2);
        assert!(
            catalog.names_ending_with("c2").is_empty(),
            "the last part is matched whole, not as a prefix"
        );
    }

    #[test]
    fn spawn_rows_read_object_and_map_entries() {
        let object = Value::Object(vec![
            Field {
                id: SPAWNED_FQN,
                kind: 0,
                value: Value::Str("npc.crew".into()),
            },
            Field {
                id: SPAWNED_ID,
                kind: 0,
                value: Value::Ref(0xe000_0000_0000_00aa),
            },
        ]);
        let map = Value::Map(vec![(
            Value::Int(SPAWNED_FQN as i64),
            Value::Str("npc.other".into()),
        )]);
        assert_eq!(
            object_field(&object, SPAWNED_FQN).and_then(as_text),
            Some("npc.crew")
        );
        assert_eq!(
            object_field(&object, SPAWNED_ID).and_then(as_id),
            Some(0xe000_0000_0000_00aa)
        );
        assert_eq!(
            object_field(&map, SPAWNED_FQN).and_then(as_text),
            Some("npc.other")
        );
        assert_eq!(rows(&Value::List(vec![object, map])).len(), 2);
    }

    fn object(values: Vec<(u64, Value)>) -> Value {
        Value::Object(
            values
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        )
    }

    struct FixtureSource {
        by_name: HashMap<String, Fields>,
        by_id: HashMap<u64, (String, Fields)>,
    }

    impl PrototypeSource for FixtureSource {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.by_name
                .get(name)
                .cloned()
                .ok_or_else(|| format!("no fixture {name}"))
        }

        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            self.by_id
                .get(&id)
                .cloned()
                .ok_or_else(|| format!("no fixture id {id:#x}"))
        }
    }

    fn fixture_conversation() -> Fields {
        fields(vec![
            (
                fmt_swtor::cnv::NODES,
                Value::Map(vec![(
                    Value::Int(1),
                    Value::Object(vec![
                        Field {
                            id: fmt_swtor::cnv::NODE_ID,
                            kind: 0,
                            value: Value::Int(1),
                        },
                        Field {
                            id: fmt_swtor::cnv::NEXT,
                            kind: 0,
                            value: Value::List(vec![]),
                        },
                    ]),
                )]),
            ),
            (
                fmt_swtor::cnv::ROOT,
                Value::Object(vec![Field {
                    id: fmt_swtor::cnv::NEXT,
                    kind: 0,
                    value: Value::List(vec![Value::Int(1)]),
                }]),
            ),
        ])
    }

    fn spawner_row(record: &str, id: u64) -> Value {
        object(vec![
            (SPAWNED_FQN, Value::Str(record.into())),
            (SPAWNED_ID, Value::Ref(id)),
        ])
    }

    fn encounter_fields(slot: &str, spawner: &str) -> Fields {
        fields(vec![(
            ENCOUNTER_SPAWNERS,
            Value::Map(vec![(Value::Str(slot.into()), Value::Str(spawner.into()))]),
        )])
    }

    fn fixture() -> FixtureSource {
        let conversation = fixture_conversation();
        let npc_id = 0xe000_0000_0000_0101;
        let conversation_id = 0xe000_0000_0000_0201;
        let placeable_id = 0xe000_0000_0000_0102;
        let direct_placeable_id = 0xe000_0000_0000_0103;
        let program_id = 0xe000_0000_0000_0202;
        let action = object(vec![
            (HYD_ACTION, Value::Str("Play Conversation".into())),
            (HYD_ARGUMENT, Value::Str("cnv.ship.placeable".into())),
        ]);
        let program = fields(vec![(
            HYD_EVENTS,
            Value::Map(vec![(
                Value::Str("On Use".into()),
                object(vec![(
                    HYD_EVENT_GROUPS,
                    Value::List(vec![object(vec![(
                        HYD_GROUP_ACTIONS,
                        Value::List(vec![action]),
                    )])]),
                )]),
            )]),
        )]);
        let mut by_name = HashMap::new();
        by_name.insert(
            "enc.ship.crew".into(),
            encounter_fields("CREW", "spn.ship.crew"),
        );
        by_name.insert(
            "spn.ship.crew".into(),
            fields(vec![(
                SPAWNER_ROWS,
                Value::List(vec![spawner_row("npc.ship.crew", npc_id)]),
            )]),
        );
        by_name.insert(
            "enc.ship.placeable".into(),
            encounter_fields("SHOP", "spn.ship.placeable"),
        );
        by_name.insert(
            "spn.ship.placeable".into(),
            fields(vec![(
                SPAWNER_ROWS,
                Value::List(vec![spawner_row("plc.ship.placeable", placeable_id)]),
            )]),
        );
        by_name.insert("cnv.ship.placeable".into(), conversation.clone());
        by_name.insert(
            "enc.ship.direct".into(),
            encounter_fields("DIRECT", "spn.ship.direct"),
        );
        by_name.insert(
            "spn.ship.direct".into(),
            fields(vec![(
                SPAWNER_ROWS,
                Value::List(vec![spawner_row("plc.ship.direct", direct_placeable_id)]),
            )]),
        );
        by_name.insert("cnv.ship.direct".into(), conversation.clone());
        let mut by_id = HashMap::new();
        by_id.insert(
            npc_id,
            (
                "npc.ship.crew".into(),
                fields(vec![(NPC_CONVERSATION, Value::Ref(conversation_id))]),
            ),
        );
        by_id.insert(
            conversation_id,
            ("cnv.ship.crew".into(), conversation.clone()),
        );
        by_id.insert(
            placeable_id,
            (
                "plc.ship.placeable".into(),
                fields(vec![(PLACEABLE_PROGRAM, Value::Ref(program_id))]),
            ),
        );
        by_id.insert(program_id, ("hyd.ship.placeable".into(), program));
        by_id.insert(
            direct_placeable_id,
            (
                "plc.ship.direct".into(),
                fields(vec![(
                    PLACEABLE_CONVERSATION,
                    Value::Str("cnv.ship.direct".into()),
                )]),
            ),
        );
        FixtureSource { by_name, by_id }
    }

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn temp_install(bucket: &[u8]) -> (TempDir, Install) {
        let path = std::env::temp_dir().join(format!(
            "openhero-talk-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("Assets")).unwrap();
        let hash = hash::file_hash("/resources/test/bucket.pbuk");
        std::fs::write(
            path.join("Assets/test_1.tor"),
            myp::build(&[(hash, bucket, false)]),
        )
        .unwrap();
        let install = Install::open(&path).unwrap();
        install.set_override_dir(None);
        (TempDir(path), install)
    }

    /// A bucket's bytes around already-built records.
    fn bucket_of(records: &[Vec<u8>]) -> Vec<u8> {
        let mut bucket = b"PBUK".to_vec();
        bucket.extend(2u16.to_le_bytes());
        bucket.extend(5u16.to_le_bytes());
        bucket.extend(12u32.to_le_bytes());
        bucket.extend(b"DBLB");
        bucket.extend(2u32.to_le_bytes());
        bucket.extend(0u32.to_le_bytes());
        bucket.extend(0u32.to_le_bytes());
        bucket.extend(b"DBLB");
        bucket.extend(2u32.to_le_bytes());
        for record in records {
            bucket.extend(record);
            // Aligned from where the records start (36), as in real buckets.
            while !(bucket.len() - 36).is_multiple_of(8) {
                bucket.push(0);
            }
        }
        bucket.extend(0u32.to_le_bytes());
        bucket
    }

    /// One bucket record: its id, its name at 40, and its fields as the game
    /// stores them, from the record's data offset on.
    fn bucket_record(id: u64, name: &str, fields: &Fields) -> Vec<u8> {
        const NAME_AT: usize = 40;
        let data_at = NAME_AT + name.len() + 1;
        let mut record = vec![0; NAME_AT];
        record[8..16].copy_from_slice(&id.to_le_bytes());
        record[16..18].copy_from_slice(&15u16.to_le_bytes());
        record[18..20].copy_from_slice(&(data_at as u16).to_le_bytes());
        record[20..22].copy_from_slice(&(NAME_AT as u16).to_le_bytes());
        record.extend(name.as_bytes());
        record.push(0);
        let stream = field_stream(fields, data_at);
        record.extend(miniz_oxide::deflate::compress_to_vec_zlib(&stream, 6));
        let len = record.len() as u32;
        record[0..4].copy_from_slice(&len.to_le_bytes());
        record
    }

    /// A bucket with an empty, valid field stream per record. The point is
    /// the record's full name and id, not its decoded fields.
    fn empty_bucket(records: &[(u64, &str)]) -> Vec<u8> {
        let empty = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![],
        };
        let built: Vec<Vec<u8>> = records
            .iter()
            .map(|(id, name)| bucket_record(*id, name, &empty))
            .collect();
        bucket_of(&built)
    }

    /// A record's field stream as the game stores it: padding up to where the
    /// stream sits in its record, its class, its field count, then the fields
    /// with their ids as differences (none of these carry header ids).
    fn field_stream(fields: &Fields, data_at: usize) -> Vec<u8> {
        let mut out = vec![0; (8 - data_at % 8) % 8];
        number(&mut out, fields.class);
        stream_fields(&mut out, &fields.fields);
        out
    }

    /// The field count, then each field's id (a difference from the last),
    /// its type byte and its value. Ids go out in order, as the reader reads
    /// them.
    fn stream_fields(out: &mut Vec<u8>, fields: &[Field]) {
        let mut ordered: Vec<&Field> = fields.iter().collect();
        ordered.sort_by_key(|field| field.id);
        number(out, ordered.len() as i64);
        let mut previous = 0;
        for field in ordered {
            number(out, (field.id - previous) as i64);
            previous = field.id;
            out.push(kind_of(&field.value));
            stream_value(out, &field.value);
        }
    }

    /// The type byte the reader expects for a value.
    fn kind_of(value: &Value) -> u8 {
        match value {
            Value::Ref(_) => 1,
            Value::Int(_) => 2,
            Value::Bool(_) => 3,
            Value::Float(_) => 4,
            Value::Enum(_) => 5,
            Value::Str(_) => 6,
            Value::List(_) => 7,
            Value::Map(_) => 8,
            Value::Object(_) => 9,
            Value::Ref2(_) => 0x0f,
            Value::Vec3(_) => 0x12,
            Value::Time(_) => 0x14,
        }
    }

    /// A number as the stream stores it: one byte below 0xc0, else a lead byte
    /// and its big-endian magnitude.
    fn number(out: &mut Vec<u8>, n: i64) {
        let magnitude = n.unsigned_abs();
        let len = (64 - magnitude.leading_zeros() as usize).div_ceil(8);
        if n >= 0 && magnitude < 0xc0 {
            out.push(magnitude as u8);
            return;
        }
        out.push(if n < 0 { 0xbf + len } else { 0xc7 + len } as u8);
        out.extend_from_slice(&magnitude.to_be_bytes()[8 - len..]);
    }

    /// A value's bytes after its type byte (for list and map elements, whose
    /// type is written once for the whole shape).
    fn stream_value(out: &mut Vec<u8>, value: &Value) {
        match value {
            Value::Ref(id) | Value::Ref2(id) => number(out, *id as i64),
            Value::Int(i) | Value::Enum(i) | Value::Time(i) => number(out, *i),
            Value::Bool(b) => out.push(*b as u8),
            Value::Float(f) => out.extend_from_slice(&f.to_le_bytes()),
            Value::Vec3(v) => {
                for x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
            }
            Value::Str(s) => {
                number(out, s.len() as i64);
                out.extend_from_slice(s.as_bytes());
            }
            Value::List(items) => {
                out.push(items.first().map_or(2, kind_of));
                number(out, items.len() as i64);
                number(out, items.len() as i64);
                for (i, item) in items.iter().enumerate() {
                    number(out, i as i64);
                    stream_value(out, item);
                }
            }
            Value::Map(entries) => {
                let (key, value) = match entries.first() {
                    Some((key, value)) => (kind_of(key), kind_of(value)),
                    None => (6, 2),
                };
                out.push(key);
                out.push(value);
                number(out, entries.len() as i64);
                number(out, entries.len() as i64);
                for (k, v) in entries {
                    if key == 6 {
                        out.push(0); // string keys carry a prefix byte
                    }
                    stream_value(out, k);
                    stream_value(out, v);
                }
            }
            Value::Object(fields) => {
                out.push(0); // marker byte
                stream_fields(out, fields);
            }
        }
    }

    #[test]
    fn prototype_catalog_indexes_full_names_and_ids_in_buckets() {
        let spn = "spn.location.ship.generic.c2n2";
        let npc = "npc.alliance.c2n2";
        let plc = "plc.generic.social.chair_rep_ship_01_sit_normal";
        let enc = "enc.location.ship.jedi_knight.enc_c2n2";
        let stg = "stg.location.ship.c2n2";
        let bucket = empty_bucket(&[(10, spn), (11, npc), (12, plc), (13, enc), (14, stg)]);
        let (_dir, install) = temp_install(&bucket);
        let catalog = PrototypeCatalog::new(&install);
        for name in [spn, npc, plc, enc, stg] {
            assert!(
                catalog.fields_by_name(&install, name).is_ok(),
                "missing bucket object {name}"
            );
        }
        assert_eq!(catalog.fields_and_name_by_id(&install, 11).unwrap().0, npc);
    }

    #[test]
    fn the_catalog_resolves_a_conversation_s_quests_and_speakers() {
        use fmt_swtor::cnv::{LINE, LINE_STRING, LINE_TABLE};
        use fmt_swtor::qst::{BRANCH_NUMBER, BRANCHES, STEPS};
        let quest_id = 21;
        let speaker_id = 22;
        let quest = fields(vec![(
            BRANCHES,
            Value::List(vec![object(vec![
                (BRANCH_NUMBER, Value::Int(5)),
                (STEPS, Value::List(vec![])),
            ])]),
        )]);
        let speaker = fields(vec![(
            LINE,
            Value::Map(vec![(
                Value::Str("npc".into()),
                object(vec![
                    (LINE_TABLE, Value::Str("str.npc".into())),
                    (LINE_STRING, Value::Int(7)),
                ]),
            )]),
        )]);
        let bucket = bucket_of(&[
            bucket_record(quest_id, "qst.location.ship.c2n2", &quest),
            bucket_record(speaker_id, "npc.alliance.c2n2", &speaker),
        ]);
        let (_dir, install) = temp_install(&bucket);
        let catalog = PrototypeCatalog::new(&install);
        let objects = catalog.objects(&install, &[quest_id, speaker_id, 999]);
        assert_eq!(objects.names[&quest_id], "qst.location.ship.c2n2");
        assert_eq!(objects.names[&speaker_id], "npc.alliance.c2n2");
        assert!(!objects.names.contains_key(&999), "an id no bucket holds");
        assert_eq!(objects.display[&speaker_id], ("str.npc".to_string(), 7));
        assert_eq!(objects.quests[&quest_id].branches.len(), 1);
        assert_eq!(objects.quests[&quest_id].branches[0].number, 5);
        assert_eq!(
            catalog.name_by_id(&install, speaker_id).as_deref(),
            Some("npc.alliance.c2n2")
        );
    }

    #[test]
    fn a_full_spawner_fqn_reaches_its_npc_conversation() {
        let npc_id = 0xe000_0000_0000_0101;
        let conversation_id = 0xe000_0000_0000_0201;
        let mut by_name = HashMap::new();
        by_name.insert(
            "spn.location.ship.generic.c2n2".into(),
            fields(vec![(
                SPAWNER_ROWS,
                Value::List(vec![spawner_row("npc.alliance.c2n2", npc_id)]),
            )]),
        );
        by_name.insert(
            "npc.alliance.c2n2".into(),
            fields(vec![(NPC_CONVERSATION, Value::Ref(conversation_id))]),
        );
        let source = FixtureSource {
            by_name,
            by_id: HashMap::new(),
        };
        let spawner = Spawner {
            name: "c2n2".into(),
            path: "\\spn\\location\\ship\\generic\\c2n2.spn_c".into(),
            fqn: "spn.location.ship.generic.c2n2".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0; 3],
            rotation: Quat::IDENTITY,
        };
        assert_eq!(
            swtor_world::catalog::conversation_spec_for_spawner_from(&source, &spawner).unwrap(),
            format!("{conversation_id:016x}")
        );
    }

    fn fixture_spawner(kind: SpawnerKind, encounter: &str, slot: &str) -> Spawner {
        Spawner {
            name: "fixture".into(),
            path: "\\fixture.spn".into(),
            fqn: encounter.into(),
            kind,
            encounter: Some(swtor_world::spawners::EncounterSlot {
                fqn: encounter.into(),
                slot: slot.into(),
            }),
            encounter_instance: None,
            idle: None,
            position: [0.0; 3],
            rotation: Quat::IDENTITY,
        }
    }

    #[test]
    fn encounter_slot_chain_reaches_the_npc_conversation() {
        let source = fixture();
        let spawner = fixture_spawner(SpawnerKind::Creature, "enc.ship.crew", "CREW");
        let (name, conversation) =
            swtor_world::catalog::conversation_for_spawner_from(&source, &spawner).unwrap();
        assert_eq!(name, "cnv.ship.crew");
        assert_eq!(conversation.nodes.len(), 1);
    }

    #[test]
    fn encounter_slot_chain_reaches_a_placeable_hydra_conversation() {
        let source = fixture();
        let spawner = fixture_spawner(SpawnerKind::Placeable, "enc.ship.placeable", "SHOP");
        let (name, conversation) =
            swtor_world::catalog::conversation_for_spawner_from(&source, &spawner).unwrap();
        assert_eq!(name, "cnv.ship.placeable");
        assert_eq!(conversation.nodes.len(), 1);
    }

    #[test]
    fn encounter_slot_chain_reaches_a_placeable_direct_conversation() {
        let source = fixture();
        let spawner = fixture_spawner(SpawnerKind::Placeable, "enc.ship.direct", "DIRECT");
        let (name, conversation) =
            swtor_world::catalog::conversation_for_spawner_from(&source, &spawner).unwrap();
        assert_eq!(name, "cnv.ship.direct");
        assert_eq!(conversation.nodes.len(), 1);
    }

    #[test]
    fn a_guarded_placeable_conversation_is_reported_as_dynamic() {
        let placeable_id = 0xe000_0000_0000_0104;
        let program_id = 0xe000_0000_0000_0204;
        let guarded = |spec: &str| {
            let action = object(vec![
                (HYD_ACTION, Value::Str("Play Conversation".into())),
                (HYD_ARGUMENT, Value::Str(spec.into())),
            ]);
            object(vec![
                (
                    HYD_GROUP_CONDITION,
                    object(vec![(HYD_GUARDS[0], Value::List(vec![Value::Int(1)]))]),
                ),
                (HYD_GROUP_ACTIONS, Value::List(vec![action])),
            ])
        };
        let on_use = object(vec![(
            HYD_EVENT_GROUPS,
            Value::List(vec![
                guarded("cnv.ship.dynamic.a"),
                guarded("cnv.ship.dynamic.b"),
                guarded("cnv.ship.dynamic.a"),
            ]),
        )]);
        let program = fields(vec![(
            HYD_EVENTS,
            Value::Map(vec![(Value::Str("On Use".into()), on_use)]),
        )]);
        let mut by_name = HashMap::new();
        by_name.insert(
            "spn.ship.dynamic".into(),
            fields(vec![(
                SPAWNER_ROWS,
                Value::List(vec![spawner_row("plc.ship.dynamic", placeable_id)]),
            )]),
        );
        let mut by_id = HashMap::new();
        by_id.insert(
            placeable_id,
            (
                "plc.ship.dynamic".into(),
                fields(vec![(PLACEABLE_PROGRAM, Value::Ref(program_id))]),
            ),
        );
        by_id.insert(program_id, ("hyd.ship.dynamic".into(), program));
        let source = FixtureSource { by_name, by_id };
        let spawner = Spawner {
            name: "dynamic".into(),
            path: "\\spn\\ship\\dynamic.spn_p".into(),
            fqn: "spn.ship.dynamic".into(),
            kind: SpawnerKind::Placeable,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0; 3],
            rotation: Quat::IDENTITY,
        };
        let error =
            swtor_world::catalog::conversation_for_spawner_from(&source, &spawner).unwrap_err();
        assert!(
            error.contains("dynamic conversation: 2 conditional Play Conversation choices"),
            "unexpected error: {error}"
        );
        assert!(
            error.contains("cnv.ship.dynamic.a, cnv.ship.dynamic.b"),
            "unexpected error: {error}"
        );
        assert!(
            error.contains("game-state selection required"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn an_encounter_slot_with_no_mapping_is_an_error() {
        let source = fixture();
        let spawner = fixture_spawner(SpawnerKind::Creature, "enc.ship.crew", "MISSING");
        let error = swtor_world::catalog::conversation_spec_for_spawner_from(&source, &spawner)
            .unwrap_err();
        assert!(
            error.contains("no spawner for slot MISSING"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn hydra_actions_find_a_conversation_and_skip_guarded_groups() {
        let action = object(vec![
            (HYD_ACTION, Value::Str("Play Conversation".into())),
            (HYD_ARGUMENT, Value::Str("cnv.ship.crew".into())),
        ]);
        let group = object(vec![(HYD_GROUP_ACTIONS, Value::List(vec![action.clone()]))]);
        let event = object(vec![(HYD_EVENT_GROUPS, Value::List(vec![group]))]);
        let mut found = vec![];
        unguarded_actions(&event, &mut found);
        assert_eq!(found.len(), 1);

        let guarded = object(vec![
            (
                HYD_GROUP_CONDITION,
                object(vec![(HYD_GUARDS[0], Value::List(vec![Value::Int(1)]))]),
            ),
            (HYD_GROUP_ACTIONS, Value::List(vec![action])),
        ]);
        let event = object(vec![(HYD_EVENT_GROUPS, Value::List(vec![guarded]))]);
        let mut found = vec![];
        unguarded_actions(&event, &mut found);
        assert!(found.is_empty());
    }

    #[test]
    fn a_conversation_link_wins_over_a_conversation_name() {
        let npc = fields(vec![
            (NPC_CONVERSATION, Value::Ref(0xe000_0000_0000_00bb)),
            (CONVERSATION_NAME, Value::Str("cnv.other.name".into())),
        ]);
        assert_eq!(
            conversation_specs(&npc),
            ["e0000000000000bb".to_string(), "cnv.other.name".to_string()]
        );
        let named = fields(vec![(
            CONVERSATION_NAME,
            Value::Str("cnv.ship.crew".into()),
        )]);
        assert_eq!(conversation_specs(&named), ["cnv.ship.crew".to_string()]);
    }

    #[test]
    fn the_log_picks_the_start() {
        let quest_id = 0xe000_0000_0000_00aa;
        let step = |number, state| Step {
            number,
            tasks: vec![Task {
                state: Some(state),
                ..Default::default()
            }],
            journal_entries: Vec::new(),
            phases: Vec::new(),
            next_branches: Vec::new(),
            done_sets: Vec::new(),
            ..Default::default()
        };
        let quest = Quest {
            branches: vec![Branch {
                number: 1,
                steps: vec![step(1, 10), step(2, 20)],
                ..Default::default()
            }],
            ..Default::default()
        };
        let conv = Conversation {
            nodes: vec![
                Node {
                    id: 1,
                    plain_start: true,
                    ..Default::default()
                },
                Node {
                    id: 2,
                    quests: vec![QuestCondition {
                        quest: quest_id,
                        flag: None,
                        steps: vec![20],
                    }],
                    ..Default::default()
                },
            ],
            links: vec![],
            root: vec![1, 2],
            ..Default::default()
        };
        let quests = HashMap::from([(quest_id, quest)]);
        let mut log = sim::quests::Log::default();
        assert_eq!(quests_checked(&conv), [quest_id]);
        assert_eq!(
            start(&conv, &quests, &log, "jedi_knight", false),
            Some(1),
            "no quest: the plain start"
        );
        log.take(quest_id);
        assert_eq!(
            start(&conv, &quests, &log, "jedi_knight", false),
            Some(1),
            "step 1 is not the one"
        );
        log.set_step(quest_id, 2);
        assert_eq!(
            start(&conv, &quests, &log, "jedi_knight", false),
            Some(2),
            "step 2 opens the main node"
        );
        // A node for "not taken, or finished" (Ranna's replies after the
        // confrontation ends her extortion quest) holds once it's done.
        let mut after = conv.clone();
        after.nodes[1].quests[0].steps =
            vec![fmt_swtor::qst::UNSTARTED_STATE, fmt_swtor::qst::FINAL_STATE];
        assert_eq!(
            start(&after, &quests, &log, "jedi_knight", false),
            Some(1),
            "in progress: neither"
        );
        log.finish(quest_id);
        assert_eq!(
            start(&after, &quests, &log, "jedi_knight", false),
            Some(2),
            "finished: the quest's final state"
        );
    }

    #[test]
    fn the_game_branch_follows_the_choice_the_walk_saw_or_the_log_saved() {
        const VAR_CD: u64 = 0xa9cb_998f_eba9_00cd;
        const VAR_CE: u64 = 0xa9cb_998f_eba9_00ce;
        let quest = 0xe000_a9cb_998f_eba9;
        let npc = Some(0xe000_0000_0000_0007);
        let line = |id: i64| Some((String::new(), id as u64));
        let branch = |id: i64, var: u64| Node {
            id,
            speaker: npc,
            line: line(id),
            condition: vec![1, 1, 1, var, 1, 11, 8, 8, 8],
            ..Default::default()
        };
        // 1 sets 0xce (Ranna's "Go in peace" outcome) and leads to 2, which
        // branches to 24 (pilgrims killed) or 18 (dealt peacefully).
        let conv = Conversation {
            nodes: vec![
                Node {
                    id: 1,
                    next: vec![2],
                    speaker: npc,
                    line: line(1),
                    action: Some((quest, vec![VAR_CE, 1, 11])),
                    ..Default::default()
                },
                Node {
                    id: 2,
                    next: vec![24, 18],
                    speaker: npc,
                    line: line(2),
                    ..Default::default()
                },
                branch(24, VAR_CD),
                branch(18, VAR_CE),
            ],
            root: vec![1, 2],
            ..Default::default()
        };
        // In the same conversation: entering node 1 counts.
        let mut w = Walk::new(conv.clone(), 1);
        assert!(w.pick_for("jedi_knight", false, 0));
        let first = |w: &Walk| w.options_for("jedi_knight", false)[0].id;
        assert_eq!(
            first(&w),
            18,
            "the peaceful branch after the peaceful choice"
        );
        // Another conversation later: the saved variable counts.
        let mut log = sim::quests::Log::default();
        let mut later = Walk::new(conv.clone(), 2);
        later.know(&log);
        assert_eq!(first(&later), 24, "nothing saved: the data's order");
        log.set_variable(quest, VAR_CE, 1);
        let mut later = Walk::new(conv, 2);
        later.know(&log);
        assert_eq!(first(&later), 18, "saved: the peaceful branch");
    }

    #[test]
    fn a_hologram_talk_branches_on_the_statue_used() {
        // Garon Jard's node 20: four branches, each crediting one statue,
        // gated on `most_recently_used_holo` equalling one of the quest's
        // constants (`const_northeast` 1, `const_northwest` 2,
        // `const_southeast` 3, `const_southwest` 4).
        let quest = 0xe000_aadd_c631_3899;
        const USED: u64 = 0xaadd_c631_3899_027f;
        let consts = [
            0xaadd_c631_3899_0280_u64,
            0xaadd_c631_3899_0281,
            0xaadd_c631_3899_034a,
            0xaadd_c631_3899_0283,
        ];
        let wizard = fmt_swtor::cnv::CLASS_REF_JEDI_WIZARD;
        let branch = |id: i64, c: u64| Node {
            id,
            speaker: Some(1),
            condition: vec![1, 1, wizard, 1, 11, USED, c, 12, 8, 8, 8],
            ..Default::default()
        };
        let conv = Conversation {
            nodes: vec![
                Node {
                    id: 20,
                    next: vec![45, 46, 47, 48],
                    ..Default::default()
                },
                branch(45, consts[0]),
                branch(46, consts[1]),
                branch(47, consts[2]),
                branch(48, consts[3]),
            ],
            root: vec![20],
            ..Default::default()
        };
        let mut quests = HashMap::new();
        quests.insert(
            quest,
            Quest {
                defaults: consts.iter().copied().zip(1..=4).collect(),
                ..Default::default()
            },
        );
        for (used, want) in [(1, 45), (2, 46), (3, 47), (4, 48)] {
            let mut log = sim::quests::Log::default();
            log.set_variable(quest, USED, used);
            let mut w = Walk::new(conv.clone(), 20);
            w.know(&log);
            w.know_starting_values(&quests);
            assert_eq!(
                w.options_for("jedi_wizard", false)[0].id,
                want,
                "statue {used}"
            );
            // Played again from the start, it still knows the constants.
            w.restart_at(20, &log);
            assert_eq!(w.options_for("jedi_wizard", false)[0].id, want);
        }
        // Without the constants every branch is open: the first one played,
        // crediting the northeast statue whichever was used.
        let mut log = sim::quests::Log::default();
        log.set_variable(quest, USED, 4);
        let mut w = Walk::new(conv, 20);
        w.know(&log);
        assert_eq!(w.options_for("jedi_wizard", false)[0].id, 45);
    }

    #[test]
    fn a_conversation_offers_the_missions_the_player_could_be_given() {
        const VAR: u64 = 0xa9cb_998f_eba9_00cd;
        let quest = 0xe000_a9cb_998f_eba9;
        let (offered, instant, barred) = (
            0xe000_0000_0000_0001,
            0xe000_0000_0000_0002,
            0xe000_0000_0000_0003,
        );
        // Start 1 leads to a grant (2), a reward granted and ended at once
        // (3) and a grant behind a condition on a saved choice (4).
        let conv = Conversation {
            nodes: vec![
                Node {
                    id: 1,
                    plain_start: true,
                    next: vec![2, 3, 4],
                    line: Some((String::new(), 1)),
                    ..Default::default()
                },
                Node {
                    id: 2,
                    grants: vec![offered],
                    ..Default::default()
                },
                Node {
                    id: 3,
                    grants: vec![instant],
                    ends: vec![instant],
                    ..Default::default()
                },
                Node {
                    id: 4,
                    grants: vec![barred],
                    condition: vec![1, 1, 1, VAR, 1, 11, 8, 8, 8],
                    ..Default::default()
                },
            ],
            root: vec![1],
            ..Default::default()
        };
        let quests = HashMap::new();
        let mut log = sim::quests::Log::default();
        assert_eq!(
            offers(&conv, &quests, &log, "jedi_knight", false),
            [offered, barred],
            "nothing saved: the conditioned grant may still be reached"
        );
        log.set_variable(quest, VAR, 0);
        assert_eq!(
            offers(&conv, &quests, &log, "jedi_knight", false),
            [offered],
            "the saved choice rules the conditioned grant out"
        );
        log.take(offered);
        assert!(
            offers(&conv, &quests, &log, "jedi_knight", false).is_empty(),
            "a mission held is no longer offered"
        );
        log.finish(offered);
        assert!(
            offers(&conv, &quests, &log, "jedi_knight", false).is_empty(),
            "nor a one-time mission finished"
        );
        assert_eq!(quests_named(&conv), [offered, instant, barred]);
        let quests = HashMap::from([(
            offered,
            Quest {
                repeatable: true,
                ..Default::default()
            },
        )]);
        assert_eq!(
            offers(&conv, &quests, &log, "jedi_knight", false),
            [offered],
            "a repeatable one is offered again"
        );
        // One that is not played on this weekday is no offer, taken before or
        // not.
        for mut log in [log, sim::quests::Log::default()] {
            log.set_variable(quest, VAR, 0);
            log.set_held_back([offered].into());
            assert!(offers(&conv, &quests, &log, "jedi_knight", false).is_empty());
            let eligible = (offered << 16) | fmt_swtor::qst::QUEST_TERM_ELIGIBLE;
            assert_eq!(quest_term(eligible, &quests, &log, 0), Some(0));
        }
    }

    #[test]
    fn a_mission_whose_prerequisite_is_not_met_is_no_offer() {
        let (wanted, before) = (0xe000_0000_0000_0001, 0xe000_0000_0000_0002);
        let conv = Conversation {
            nodes: vec![Node {
                id: 1,
                plain_start: true,
                grants: vec![wanted],
                line: Some((String::new(), 1)),
                ..Default::default()
            }],
            root: vec![1],
            ..Default::default()
        };
        let with_prerequisite = |prerequisite: Vec<u64>| {
            HashMap::from([(
                wanted,
                Quest {
                    prerequisite,
                    ..Default::default()
                },
            )])
        };
        let term = |n: u64| ((before & 0xffff_ffff_ffff) << 16) | n;
        let quests = with_prerequisite(vec![term(fmt_swtor::qst::QUEST_TERM_COMPLETED)]);
        let mut log = sim::quests::Log::default();
        assert!(offers(&conv, &quests, &log, "jedi_knight", false).is_empty());
        log.take(before);
        log.finish(before);
        assert_eq!(offers(&conv, &quests, &log, "jedi_knight", false), [wanted]);
        // A variable nobody has set yet leaves the answer open.
        let unknown = with_prerequisite(vec![term(258)]);
        assert_eq!(
            offers(&conv, &unknown, &log, "jedi_knight", false),
            [wanted]
        );
    }

    #[test]
    fn a_finished_repeatable_mission_opens_on_the_node_that_grants_it() {
        const DAILY: u64 = 0xe000_0000_0000_0001;
        let mut give = Node {
            id: 1,
            grants: vec![DAILY],
            ..Default::default()
        };
        give.quests = vec![QuestCondition {
            quest: DAILY,
            steps: vec![fmt_swtor::qst::UNSTARTED_STATE],
            ..Default::default()
        }];
        let greet = Node {
            id: 2,
            plain_start: true,
            line: Some((String::new(), 1)),
            ..Default::default()
        };
        let conv = Conversation {
            nodes: vec![give, greet],
            root: vec![1, 2],
            ..Default::default()
        };
        let mut log = sim::quests::Log::default();
        log.take(DAILY);
        log.finish(DAILY);
        for (repeatable, opens_on) in [(false, 2), (true, 1)] {
            let quests = HashMap::from([(
                DAILY,
                Quest {
                    repeatable,
                    ..Default::default()
                },
            )]);
            assert_eq!(
                start(&conv, &quests, &log, "jedi_knight", false),
                Some(opens_on)
            );
        }
    }

    const ENDED: u64 = 0xe000_0000_0000_0011;
    const GIVEN: u64 = 0xe000_0000_0000_0012;
    const OTHER: u64 = 0xe000_0000_0000_0013;

    /// The state a mission made by [`chain`] is in at `step`.
    fn state(quest: u64, step: i64) -> i64 {
        (quest & 0xff) as i64 * 0x100 + step
    }

    /// An opening for a player who is at `step` of `quest`.
    fn opening_at(id: i64, quest: u64, step: i64, next: &[i64]) -> Node {
        Node {
            id,
            quests: vec![QuestCondition {
                quest,
                steps: vec![state(quest, step)],
                ..Default::default()
            }],
            line: Some((String::new(), id as u64)),
            next: next.to_vec(),
            ..Default::default()
        }
    }

    /// The person who ends one mission and gives the next: opening 1 is for
    /// the last step of [`ENDED`], and leads to node 2, which ends it and gives
    /// [`GIVEN`]. Opening 3 is for the last step of that one. Each mission has
    /// two steps. The log is from after the talk, with [`GIVEN`] at its first
    /// step.
    fn chain() -> (Conversation, HashMap<u64, Quest>, sim::quests::Log) {
        let conversation = Conversation {
            nodes: vec![
                opening_at(1, ENDED, 2, &[2]),
                Node {
                    id: 2,
                    ends: vec![ENDED],
                    grants: vec![GIVEN],
                    ..Default::default()
                },
                opening_at(3, GIVEN, 2, &[]),
            ],
            root: vec![1, 3],
            ..Default::default()
        };
        let quest = |id: u64| Quest {
            branches: vec![Branch {
                number: 1,
                steps: [1, 2]
                    .map(|number| Step {
                        number,
                        tasks: vec![Task {
                            state: Some(state(id, number)),
                            ..Default::default()
                        }],
                        ..Default::default()
                    })
                    .into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let quests = [ENDED, GIVEN, OTHER].map(|id| (id, quest(id))).into();
        let mut log = sim::quests::Log::default();
        log.take(ENDED);
        log.finish(ENDED);
        (conversation, quests, log)
    }

    #[test]
    fn a_mission_given_up_can_be_taken_from_the_same_person_again() {
        let (mut c, quests, mut log) = chain();
        let opens_on = |c: &Conversation, log: &sim::quests::Log| {
            let offered = offers(c, &quests, log, "jedi_knight", false);
            (start(c, &quests, log, "jedi_knight", false), offered)
        };
        assert_eq!(opens_on(&c, &log), (None, vec![]), "it was never given");
        log.take(GIVEN);
        assert_eq!(opens_on(&c, &log), (None, vec![]), "it is held");
        log.abandon(GIVEN);
        assert_eq!(opens_on(&c, &log), (Some(1), vec![GIVEN]));
        // It is given by the same talk, which ends nothing a second time.
        let missions = crate::quests::Missions::from_list(
            [ENDED, GIVEN]
                .map(|id| crate::quests::Mission {
                    id,
                    name: format!("qst.test.{id:x}"),
                    ..Default::default()
                })
                .into(),
        );
        let given = crate::story::apply_node_in(&missions, &mut log, &c.nodes[1], Some(&c));
        let granted = crate::story::Event::Granted {
            quest: GIVEN,
            step: 1,
        };
        assert_eq!(given, [granted]);
        assert_eq!(opens_on(&c, &log), (None, vec![]), "it is held again");

        // A person who only has a greeting left gives it too, and a mission can
        // start by its hook.
        c.nodes.push(Node {
            id: 4,
            plain_start: true,
            line: Some((String::new(), 4)),
            ..Default::default()
        });
        c.root.push(4);
        c.nodes[1].grants.clear();
        c.nodes[1].hook = Some((GIVEN, UNSTARTED_STATE, 1));
        assert_eq!(opens_on(&c, &log), (Some(4), vec![]));
        log.abandon(GIVEN);
        assert_eq!(opens_on(&c, &log), (Some(1), vec![GIVEN]));
        log.set_held_back([GIVEN].into());
        assert_eq!(opens_on(&c, &log), (Some(4), vec![]), "not on this day");
    }

    #[test]
    fn a_mission_given_up_waits_for_what_the_talk_is_about() {
        let (mut c, mut quests, mut log) = chain();
        log.take(GIVEN);
        log.abandon(GIVEN);
        // The person also waits for the last step of another mission, and then
        // has one more to give.
        const LATER: u64 = 0xe000_0000_0000_0014;
        c.nodes.extend([
            opening_at(5, OTHER, 2, &[]),
            Node {
                id: 6,
                plain_start: true,
                line: Some((String::new(), 6)),
                next: vec![7],
                ..Default::default()
            },
            Node {
                id: 7,
                grants: vec![LATER],
                ..Default::default()
            },
        ]);
        c.root.extend([5, 6]);
        log.take(LATER);
        log.take(OTHER);
        let opens_on = |quests: &HashMap<u64, Quest>, log: &sim::quests::Log| {
            start(&c, quests, log, "jedi_knight", false)
        };
        assert_eq!(opens_on(&quests, &log), Some(1), "nothing else to say yet");
        log.set_step(OTHER, 2);
        assert_eq!(opens_on(&quests, &log), Some(5));
        // A hidden mission is only the game's own notes.
        quests.get_mut(&OTHER).expect("made above").hidden = true;
        assert_eq!(opens_on(&quests, &log), Some(1));
        log.finish(OTHER);
        log.forget(LATER);
        assert_eq!(
            opens_on(&quests, &log),
            Some(6),
            "a mission never given yet"
        );
        log.take(LATER);
        assert_eq!(opens_on(&quests, &log), Some(1));
    }

    #[test]
    fn a_mission_given_up_is_given_the_way_it_was() {
        let (mut c, quests, mut log) = chain();
        let of_ended = |n: u64| ((ENDED & 0xffff_ffff_ffff) << 16) | n;
        let (choice, met) = (of_ended(0x100), of_ended(0x101));
        let is = |variable: u64, value: u64| vec![variable, value, 11];
        // Opening 1 is for one choice in the mission before, and opening 8 for
        // the other. Both need that mission to be held. Node 2 notes that the
        // two have met, and neither opens after that.
        let held = of_ended(fmt_swtor::qst::QUEST_TERM_HELD);
        let asks = |value: u64| [is(choice, value), is(met, 0), vec![8, held, 8]].concat();
        c.nodes.push(Node {
            condition: asks(1),
            ..opening_at(8, ENDED, 2, &[2])
        });
        c.nodes[0].condition = asks(0);
        c.nodes[1].action = Some((ENDED, vec![met, 1, 11]));
        c.root.push(8);
        log.take(GIVEN);
        log.abandon(GIVEN);
        let opens_on = |log: &sim::quests::Log| start(&c, &quests, log, "jedi_knight", false);
        log.set_variable(ENDED, choice, 1);
        assert_eq!(opens_on(&log), Some(8));
        log.set_variable(ENDED, choice, 0);
        assert_eq!(opens_on(&log), Some(1));
        log.set_variable(ENDED, met, 1);
        assert_eq!(opens_on(&log), Some(1), "as if they had never met");
    }

    fn talk() -> Conversation {
        let npc = Some(0xe000_0000_0000_0001);
        let node = |id, next: &[i64], speaker| Node {
            id,
            next: next.to_vec(),
            speaker,
            ..Default::default()
        };
        Conversation {
            // 1 (npc) -> choices 2, 3 (player); 2 -> 4 (npc); 3 -> link 9 -> 4.
            nodes: vec![
                node(1, &[2, 3], npc),
                node(2, &[4], None),
                node(3, &[9], None),
                node(4, &[], npc),
            ],
            links: vec![(9, 4)],
            root: vec![1],
            ..Default::default()
        }
    }

    #[test]
    fn wheel_text_stays_short_and_whole_worded() {
        assert_eq!(wheel_text("I should go."), "I should go.");
        assert_eq!(
            wheel_text("Welcome back, traveller. The engines are warm."),
            "Welcome back, traveller. The…"
        );
        assert_eq!(wheel_text("one\n  two"), "one two");
        assert!(wheel_text(&"word ".repeat(20)).ends_with('…'));
    }

    #[test]
    fn walking_through_choices_and_links() {
        let mut w = Walk::new(talk(), 1);
        assert!(w.is_choice());
        assert_eq!(w.options().iter().map(|n| n.id).collect::<Vec<_>>(), [2, 3]);
        assert!(!w.pick(5), "no fifth option");
        assert!(w.pick(1));
        assert_eq!(w.at, Some(3));
        // The player's line leads, through link 9, to node 4.
        assert!(!w.is_choice());
        assert!(w.pick(0));
        assert_eq!(w.at, Some(4));
        assert!(w.options().is_empty());
        assert!(w.pick(0));
        assert!(w.ended());
    }

    #[test]
    fn the_panel_shows_nodes_and_choices() {
        let w = Walk::new(talk(), 1);
        let speaker = |s: Option<u64>| {
            if s.is_some() {
                "npc".into()
            } else {
                "you".into()
            }
        };
        let line = |n: &Node| format!("line of node {}", n.id);
        assert_eq!(
            w.panel(&speaker, &line),
            [
                "[node 1] npc: line of node 1",
                "  1: [node 2] line of node 2",
                "  2: [node 3] line of node 3",
            ]
        );
    }

    #[test]
    fn a_silent_player_node_is_not_a_choice() {
        let npc = Some(0xe000_0000_0000_0001);
        let conv = Conversation {
            nodes: vec![
                Node {
                    id: 1,
                    next: vec![2],
                    speaker: npc,
                    ..Default::default()
                },
                // The player's turn, but nothing to say: no line.
                Node {
                    id: 2,
                    next: vec![3],
                    speaker: None,
                    ..Default::default()
                },
                Node {
                    id: 3,
                    speaker: None,
                    line: Some(("str.cnv.t".into(), 1)),
                    ..Default::default()
                },
            ],
            links: vec![],
            root: vec![1],
            ..Default::default()
        };
        let mut w = Walk::new(conv, 1);
        assert!(!w.is_choice(), "one silent player node: Space continues");
        assert!(w.pick(0));
        assert!(
            w.is_choice(),
            "one spoken player line: still the player's to pick"
        );
    }

    #[test]
    fn an_unspoken_reply_with_no_beat_passes_straight_on() {
        // Braden's "Let's talk credits.": a wheel reply whose string holds
        // only the wheel's paraphrase (nothing spoken, no voice) and no
        // timeline leads on to the NPC's answer at once.
        let npc = Some(0xe000_0000_0000_0001);
        let line = |n: u64| Some(("str.cnv.t".to_string(), n));
        let conv = Conversation {
            nodes: vec![
                Node {
                    id: 1,
                    next: vec![2, 3],
                    speaker: npc,
                    line: line(1),
                    ..Default::default()
                },
                Node {
                    id: 2,
                    next: vec![4],
                    player: true,
                    line: line(2),
                    ..Default::default()
                },
                Node {
                    id: 3,
                    player: true,
                    line: line(3),
                    ..Default::default()
                },
                Node {
                    id: 4,
                    speaker: npc,
                    line: line(4),
                    ..Default::default()
                },
            ],
            root: vec![1],
            ..Default::default()
        };
        let mut w = Walk::new(conv, 1);
        w.mute.insert(2);
        assert!(
            w.is_choice_for("bounty_hunter", false),
            "still on the wheel"
        );
        assert!(w.pick_for("bounty_hunter", false, 0));
        assert_eq!(w.at, Some(2));
        assert!(!w.says_something(w.node().unwrap()));
        w.skip_silent_routing("bounty_hunter", false);
        assert_eq!(w.at, Some(4), "the NPC answers at once");
        assert_eq!(w.entered, vec![1, 2, 4], "the reply still counts");
    }

    /// Relnex: "I'll bring them back." says nothing, and the one line after it
    /// gives it its voice. The same line is a reply of its own elsewhere.
    #[test]
    fn a_single_line_that_voices_the_picked_reply_is_not_asked_for() {
        let npc = Some(0xe000_0000_0000_0001);
        let line = |n: u64| Some(("str.cnv.t".to_string(), n));
        let node = |id: i64, next: &[i64], speaker: Option<u64>, says: bool| Node {
            id,
            next: next.to_vec(),
            speaker,
            line: says.then(|| line(id as u64)).flatten(),
            ..Default::default()
        };
        let conv = Conversation {
            nodes: vec![
                node(1, &[2, 5], npc, true),
                node(2, &[3], None, true),
                node(3, &[4], npc, false),
                node(4, &[6], None, true),
                node(5, &[], None, true),
                node(6, &[7], npc, true),
                node(7, &[], None, true),
            ],
            root: vec![1],
            ..Default::default()
        };
        let mut w = Walk::new(conv.clone(), 1);
        w.mute.insert(2);
        assert!(w.is_choice_for("jedi_wizard", false));
        assert!(w.pick_for("jedi_wizard", false, 0));
        w.skip_silent_routing("jedi_wizard", false);
        assert_eq!(w.at, Some(4), "the voiced line follows at once");
        // Someone has spoken since, so a single reply is a prompt again.
        assert!(w.pick_for("jedi_wizard", false, 0));
        assert_eq!(w.at, Some(6));
        assert!(w.is_choice_for("jedi_wizard", false));
        assert!(w.is_choice());
        // Without a text for the wheel there is nothing to ask.
        w.unprompted.insert(7);
        assert!(!w.is_choice_for("jedi_wizard", false));
        assert!(!w.is_choice());

        // One that costs something is asked for all the same.
        let mut costly = conv;
        costly.nodes[3].transaction_cost = Some(Default::default());
        let mut w = Walk::new(costly, 1);
        w.mute.insert(2);
        assert!(w.pick_for("jedi_wizard", false, 0));
        w.skip_silent_routing("jedi_wizard", false);
        assert_eq!(w.at, Some(3));
        assert!(w.is_choice_for("jedi_wizard", false));
    }

    /// A stage with two camera marks, for filming without an install.
    fn two_cameras() -> Stage {
        use swtor_prep::camera::CameraMark;
        let mark = |name: &str, position: [f32; 3], yaw: f32| FramedCamera {
            name: name.into(),
            mark: CameraMark {
                position: V3::from_array(position),
                angles: [0.0, yaw, 0.0],
                field_of_view: 20.0,
            },
            frames: vec![],
        };
        Stage {
            name: "stg.test".into(),
            origin: Transform::IDENTITY,
            conventions: Conventions::GUESS,
            marks: vec![
                mark("CAM1", [0.0, 0.0, 1.6], 0.0),
                mark("CAM2", [2.0, 0.0, 1.6], 90.0),
            ],
        }
    }

    fn instruction(kind: CameraActionKind, mark: &str, seconds: Option<f32>) -> CameraAction {
        CameraAction {
            field: 1,
            kind,
            mark: Some(mark.into()),
            mark_ref: None,
            seconds,
            numbers: vec![],
        }
    }

    #[test]
    fn a_line_cuts_to_its_mark_then_pans_from_it() {
        let mut camera = Camera::new(two_cameras());
        let (shot, what) = camera
            .shot_for(&[instruction(CameraActionKind::Set, "CAM1", None)])
            .expect("a cut");
        assert!(matches!(shot, Shot::Cut(_)), "{what}");
        assert_eq!(camera.mark, Some(0));
        let (shot, what) = camera
            .shot_for(&[instruction(CameraActionKind::Move, "CAM2", Some(2.0))])
            .expect("a pan");
        let Shot::Pan(_) = &shot else {
            panic!("a move pans: {what}")
        };
        assert_eq!(camera.mark, Some(1));
        assert_eq!(camera.pans, 1);
        // Halfway through a smooth pan of two seconds, the eye is halfway
        // between the two marks (smoothstep(0.5) is 0.5).
        let from = camera.stage.pose(0);
        let to = camera.stage.pose(1);
        let mid = shot.pose_at(1.0);
        let half = from.eye.lerp(to.eye, 0.5);
        assert!(
            swtor_prep::math::close_v3(mid.eye, half, 1e-3),
            "{:?} vs {:?}",
            mid.eye,
            half
        );
        // Past its end the pan holds its last key.
        let end = shot.pose_at(9.0);
        assert!(swtor_prep::math::close_v3(end.eye, to.eye, 1e-3));
    }

    #[test]
    fn a_pan_with_no_mark_to_start_from_cuts() {
        let mut camera = Camera::new(two_cameras());
        let (shot, what) = camera
            .shot_for(&[instruction(CameraActionKind::Move, "CAM2", Some(1.0))])
            .expect("a shot");
        assert!(matches!(shot, Shot::Cut(_)), "{what}");
        assert_eq!(camera.mark, Some(1));
        assert_eq!(camera.pans, 0, "no clip was made");
    }

    #[test]
    fn an_instruction_naming_no_mark_of_the_stage_has_no_shot() {
        let mut camera = Camera::new(two_cameras());
        assert!(
            camera
                .shot_for(&[instruction(CameraActionKind::Set, "CAM9", None)])
                .is_none()
        );
        assert_eq!(camera.mark, None);
    }

    #[test]
    fn the_player_mark_is_the_pc_one() {
        assert!(player_mark("PC1"));
        assert!(player_mark("player"));
        assert!(!player_mark("NPC1"));
        assert!(!player_mark("CAM1"));
    }

    #[test]
    fn a_conversation_camera_becomes_the_renderers_own() {
        use swtor_prep::camera::hook_rotation;
        // Looking along the game's forward (+Y) with +Z up: in the renderer
        // that is the camera's own frame, looking down -Z with +Y up.
        let pose = CameraPose {
            eye: V3::new(1.0, 2.0, 0.5),
            rotation: hook_rotation(V3::Y, V3::Z),
            field_of_view: 25.0,
        };
        let view = view(&pose);
        assert_eq!(view.eye, [1.0, 0.5, -2.0]);
        let forward = view.turn.rotate(V3::new(0.0, 0.0, -1.0));
        assert!(forward.dot(V3::new(0.0, 0.0, -1.0)) > 0.999, "{forward:?}");
        let up = view.turn.rotate(V3::Y);
        assert!(up.dot(V3::Y) > 0.999, "{up:?}");
        assert_eq!(view.field_of_view, 25.0);
    }

    #[test]
    fn a_turned_conversation_camera_keeps_its_direction() {
        use swtor_prep::camera::hook_rotation;
        // A mark turned 90 degrees from forward: looking along -X.
        let look = V3::new(-1.0, 0.0, 0.0);
        let pose = CameraPose {
            eye: V3::ZERO,
            rotation: hook_rotation(look, V3::Z),
            field_of_view: 0.0,
        };
        let view = view(&pose);
        // Game -X is the renderer's -X, so the camera looks along -X.
        let forward = view.turn.rotate(V3::new(0.0, 0.0, -1.0));
        assert!(forward.dot(V3::new(-1.0, 0.0, 0.0)) > 0.999, "{forward:?}");
        assert_eq!(
            view.field_of_view, 0.0,
            "a mark with no field of view says so"
        );
    }
}
