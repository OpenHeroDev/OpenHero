//! `tor quest --check`: whether each mission can be finished.
//!
//! A task is done in one of a few ways. Its target is killed or used, a
//! conversation or a script does it, the player arrives somewhere, or a call
//! is answered. This module follows the same rules the game's own mission log
//! follows (`swtor_story::quests`), and asks of each task whether at least one
//! of its ways exists in the install. Every task that cannot be finished
//! carries the reason.
//!
//! "Cannot be found" and "could not be checked" are kept apart. The first
//! means the place to look was read and the thing is not there. The second
//! means this check does not know enough to say.
//!
//! The install is read one record and one area at a time, and only names and
//! ids are kept, so the memory used does not grow with the number of areas.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use fmt_swtor::cnv::{self, Conversation};
use fmt_swtor::gom::fields::{Fields, Value};
use swtor_story::hydra::{self, Action, Script};
use swtor_story::quests::{Mission, MissionStep, MissionTask, Missions};
use swtor_story::script_support::{self, Support};
use swtor_story::story::{self, Story};
use swtor_world::areas::ParsedArea;
use swtor_world::catalog::{
    CONVERSATION_NAME, ENCOUNTER_SPAWNERS, NPC_CONVERSATION, PLACEABLE_CONVERSATION,
    PLACEABLE_PROGRAM, PrototypeCatalog, SPAWNED_FQN, SPAWNER_ROWS, as_id, as_text,
    conversation_specs, object_field, rows, spec_from_value,
};
use swtor_world::spawners::{is_event_content, spawners_in_room_with_events};
use tor_vfs::Install;
use tor_vfs::hash::game_path_hash;

use crate::json;

/// The version of the JSON this module and `tor planet` write. `tor diff`
/// refuses a report of another version.
pub const SCHEMA: i64 = 1;

/// The language missions are checked in. The mission log tells a "speak to"
/// task by its English line, so only voices are looked up in another one.
pub const RULES_LANG: &str = "en-us";

/// The eight classes, by the game's own names.
pub const CLASSES: [&str; 8] = [
    "jedi_knight",
    "jedi_wizard",
    "trooper",
    "smuggler",
    "sith_warrior",
    "sith_sorcerer",
    "bounty_hunter",
    "spy",
];

/// Each side's first flashpoint, and the name its area's data carries.
const FIRST_FLASHPOINTS: [(&str, &str); 2] = [
    ("the_esseles", "rep_transition_flashpoint"),
    ("the_black_talon", "imp_transition_flashpoint"),
];

/// How a task, a mission or a spawner came out, worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum State {
    /// Something it needs cannot be found.
    Missing,
    /// This check cannot tell.
    Unchecked,
    /// It can be done, but something that belongs to it is missing.
    Gap,
    Ok,
}

impl State {
    pub const ALL: [State; 4] = [State::Ok, State::Gap, State::Unchecked, State::Missing];

    pub fn word(self) -> &'static str {
        match self {
            State::Missing => "missing",
            State::Unchecked => "unchecked",
            State::Gap => "gap",
            State::Ok => "ok",
        }
    }

    pub fn parse(word: &str) -> Option<State> {
        State::ALL.into_iter().find(|s| s.word() == word)
    }
}

/// One line of a report: a mission, a task, an area or a spawner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Its kind and name, such as `task:qst.a.b#3.1` for task 1 of step 3.
    pub id: String,
    /// A fingerprint of what the game's own record says, whatever this check
    /// made of it. `tor diff` uses it to tell a changed record.
    pub data: u64,
    /// The area it belongs to (`area:<id>`), when it names one.
    pub area: Option<String>,
    pub state: State,
    /// What was found for it.
    pub how: BTreeSet<String>,
    /// What cannot be found.
    pub problems: BTreeSet<String>,
    /// What could not be checked.
    pub unknown: BTreeSet<String>,
}

impl Item {
    pub fn new(id: String, data: u64) -> Item {
        Item {
            id,
            data,
            area: None,
            state: State::Ok,
            how: BTreeSet::new(),
            problems: BTreeSet::new(),
            unknown: BTreeSet::new(),
        }
    }

    pub fn json(&self) -> String {
        format!(
            "{{\"id\":{},\"data\":\"{:016x}\",\"area\":{},\"state\":\"{}\",\"how\":{},\"problems\":{},\"unknown\":{}}}",
            json::str(&self.id),
            self.data,
            self.area
                .as_deref()
                .map_or_else(|| "null".to_string(), json::str),
            self.state.word(),
            json::list(&self.how),
            json::list(&self.problems),
            json::list(&self.unknown)
        )
    }

    /// Everything that is wrong or unknown, for a line of text.
    pub fn reasons(&self) -> String {
        self.problems
            .iter()
            .cloned()
            .chain(self.unknown.iter().map(|u| format!("not checked: {u}")))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// How many of `items` came out each way, best first.
pub fn tally<'a>(items: impl IntoIterator<Item = &'a Item>) -> [usize; 4] {
    let mut out = [0; 4];
    for item in items {
        if let Some(at) = State::ALL.iter().position(|s| *s == item.state) {
            out[at] += 1;
        }
    }
    out
}

/// `tally` as a JSON object.
pub fn tally_json(counts: [usize; 4]) -> String {
    let parts: Vec<String> = State::ALL
        .iter()
        .zip(counts)
        .map(|(s, n)| format!("\"{}\":{n}", s.word()))
        .collect();
    format!("{{{}}}", parts.join(","))
}

/// `tally` as words.
pub fn tally_text(counts: [usize; 4]) -> String {
    format!(
        "{} can be finished, {} can be finished with something missing, \
         {} could not be checked, {} cannot be finished",
        counts[0], counts[1], counts[2], counts[3]
    )
}

/// A stable fingerprint of `text` (64-bit FNV-1a), the same in every build.
pub fn fingerprint(text: &[u8]) -> u64 {
    text.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The game's own files and the player's addons, each as one fingerprint.
/// The time stamps in the manifest are left out, because a reinstall of the
/// same patch changes them.
pub fn install_ids(manifest: &str) -> (u64, u64) {
    let (mut game, mut addons) = (String::new(), String::new());
    for line in manifest.lines() {
        let (name, print) = line.split_once('\t').unwrap_or((line, ""));
        if name == "override" || name.starts_with("addon.") {
            addons.push_str(line);
            addons.push('\n');
            continue;
        }
        let parts: Vec<&str> = print.split(':').collect();
        let print = match parts.as_slice() {
            [len, _modified, tables] => format!("{len}:{tables}"),
            _ => print.to_string(),
        };
        game.push_str(&format!("{name}\t{print}\n"));
    }
    (fingerprint(game.as_bytes()), fingerprint(addons.as_bytes()))
}

/// The start of a report's JSON, shared with `tor planet`.
pub fn head_json(install: &Install, kind: &str, planet: Option<&str>, lang: &str) -> String {
    let (game, addons) = install_ids(&install.manifest());
    format!(
        "\"report\":{},\"schema\":{SCHEMA},\"planet\":{},\"game\":\"{game:016x}\",\"addons\":\"{addons:016x}\",\"lang\":{}",
        json::str(kind),
        planet.map_or_else(|| "null".to_string(), json::str),
        json::str(lang)
    )
}

/// The game's developers' own test missions, which no player is given.
pub fn is_test(name: &str) -> bool {
    name.starts_with("qst.test.")
}

// ---------------------------------------------------------------------------
// What the install holds, as names and ids only.

/// What the areas that were read place.
#[derive(Debug, Default)]
pub struct Places {
    /// Every placed spawner, encounter, NPC and object by its record's name in
    /// lower case, and whether it is only there while a world event runs.
    placed: HashMap<String, bool>,
    /// Whether every area was read.
    whole: bool,
    read: HashSet<u64>,
    /// Areas that are here but hold a room that would not read.
    unread: HashSet<u64>,
}

impl Places {
    fn place(&mut self, name: &str, event: bool) {
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return;
        }
        let only_event = self.placed.entry(name).or_insert(event);
        *only_event &= event;
    }

    /// Whether a thing that is not placed is known not to be: the area it
    /// should be in was read in full.
    fn covers(&self, area: Option<u64>) -> bool {
        match area {
            Some(area) if self.unread.contains(&area) => false,
            Some(area) => self.whole || self.read.contains(&area),
            None => self.whole,
        }
    }
}

/// One conversation, as far as missions need it.
#[derive(Debug, Default)]
struct Cnv {
    name: String,
    /// A fingerprint of its nodes, as [`Item::data`] wants one.
    data: u64,
    /// It has lines of its own to voice, and its bank is not in the install.
    voice_missing: bool,
    /// The scripts its nodes run, and the event of each.
    hooks: Vec<(u64, String)>,
}

/// What conversations do to missions. The numbers index [`Talk::cnvs`].
#[derive(Debug, Default)]
pub struct Talk {
    cnvs: Vec<Cnv>,
    by_name: HashMap<String, usize>,
    /// (quest, task state) a node asks for.
    gates: HashMap<(u64, i64), Vec<usize>>,
    /// (quest, task state) a node fires as a hook.
    hooks: HashMap<(u64, i64), Vec<usize>>,
    /// The quest variables a node sets.
    sets: HashMap<u64, Vec<usize>>,
    /// The quests with a variable that some node sets.
    acts_on: HashMap<u64, Vec<usize>>,
    grants: HashMap<u64, Vec<usize>>,
}

impl Talk {
    pub fn add(&mut self, name: &str, c: &Conversation, voice_missing: bool) {
        fn push<K: std::hash::Hash + Eq>(map: &mut HashMap<K, Vec<usize>>, key: K, at: usize) {
            let list = map.entry(key).or_default();
            if list.last() != Some(&at) {
                list.push(at);
            }
        }
        let at = self.cnvs.len();
        let mut hooks = vec![];
        for n in &c.nodes {
            for condition in &n.quests {
                for state in &condition.steps {
                    push(&mut self.gates, (condition.quest, *state), at);
                }
            }
            if let Some((quest, hook, _)) = n.hook {
                push(&mut self.hooks, (quest, hook), at);
            }
            if let Some((quest, expression)) = &n.action
                && let Some(variable) = expression.first()
            {
                push(&mut self.sets, *variable, at);
                push(&mut self.acts_on, *quest, at);
            }
            for quest in &n.grants {
                push(&mut self.grants, *quest, at);
            }
            hooks.extend(n.hydra_hooks.iter().map(|h| (h.hydra, h.hook.clone())));
        }
        self.by_name.insert(name.to_ascii_lowercase(), at);
        self.cnvs.push(Cnv {
            name: name.to_string(),
            data: fingerprint(
                format!(
                    "{:?}",
                    c.nodes
                        .iter()
                        .map(|n| (n.id, &n.next, &n.line))
                        .collect::<Vec<_>>()
                )
                .as_bytes(),
            ),
            voice_missing,
            hooks,
        });
    }

    /// The names of the conversations that have a part in any of `quests`.
    pub fn about(&self, quests: &HashSet<u64>) -> BTreeSet<String> {
        let gated = self.gates.iter().chain(&self.hooks);
        gated
            .map(|((quest, _), cnvs)| (quest, cnvs))
            .chain(&self.acts_on)
            .chain(&self.grants)
            .filter(|(quest, _)| quests.contains(quest))
            .flat_map(|(_, cnvs)| cnvs)
            .map(|at| self.cnvs[*at].name.clone())
            .collect()
    }

    /// A conversation's own row: whether it is there, and voiced.
    pub fn item(&self, name: &str) -> Item {
        let mut item = Item::new(format!("conversation:{name}"), 0);
        match self
            .by_name
            .get(&name.to_ascii_lowercase())
            .map(|at| &self.cnvs[*at])
        {
            None => {
                item.state = State::Missing;
                item.problems.insert("conversation missing".into());
            }
            Some(c) => {
                item.data = c.data;
                if c.voice_missing {
                    item.state = State::Gap;
                    item.problems.insert("voice missing".into());
                }
            }
        }
        item
    }

    pub fn len(&self) -> usize {
        self.cnvs.len()
    }
}

/// Whether a conversation needs a bank of its own: an NPC line that no shared
/// bank holds. The player's generic lines are in banks of their own too.
fn wants_a_bank(c: &Conversation) -> bool {
    c.nodes.iter().any(|n| {
        n.line.is_some()
            && !n.player
            && !n.empty
            && n.generic.is_none()
            && n.shared_voice().is_none()
    })
}

/// One event of a script, as far as missions need it.
#[derive(Debug, Default)]
struct ScriptEvent {
    name: String,
    /// The commands in it that OpenHero does not carry out.
    gaps: BTreeSet<String>,
    /// The scripts and events it runs.
    calls: Vec<(String, String)>,
    /// The conversations it plays.
    plays: Vec<String>,
}

/// A script's name in lower case, and the number of its event.
type EventAt = (String, usize);

/// What mission scripts do.
#[derive(Debug, Default)]
pub struct Scripts {
    by_name: HashMap<String, Vec<ScriptEvent>>,
    /// (quest, variable), both by name in lower case, that "Set Quest State"
    /// sets. This is the only command that finishes a task.
    sets: HashMap<(String, String), Vec<EventAt>>,
    grants: HashMap<String, Vec<EventAt>>,
    /// The items a script hands over, by record name.
    gives: HashMap<String, Vec<EventAt>>,
    /// The spawners, encounters and characters a script brings in.
    spawns: HashSet<String>,
}

impl Scripts {
    pub fn add(&mut self, script: &Script) {
        let key = script.name.to_ascii_lowercase();
        let mut events = vec![];
        for (number, event) in script.events.iter().enumerate() {
            let mut out = ScriptEvent {
                name: event.name.clone(),
                ..Default::default()
            };
            let at = || (key.clone(), number);
            for action in event.actions.iter().filter(|a| !a.ignored) {
                let command = action.name.trim().to_ascii_lowercase();
                if script_support::support(&command) != Support::Working {
                    out.gaps.insert(command.clone());
                }
                let arg = action.arg.trim();
                match command.as_str() {
                    "set quest state" => {
                        if let Some((quest, variable)) = hydra::split_variable(arg) {
                            self.sets
                                .entry((quest.to_ascii_lowercase(), variable.to_ascii_lowercase()))
                                .or_default()
                                .push(at());
                        }
                    }
                    "set quest granted" => self
                        .grants
                        .entry(arg.to_ascii_lowercase())
                        .or_default()
                        .push(at()),
                    "give items" | "give quest item" => {
                        let item = if arg.is_empty() {
                            action.subject.as_ref().map_or("", |s| s.name.as_str())
                        } else {
                            arg
                        };
                        self.gives
                            .entry(item.trim().to_ascii_lowercase())
                            .or_default()
                            .push(at());
                    }
                    "execute hydra script" => {
                        out.calls.extend(called(action, &script.name));
                    }
                    "spawn"
                    | "activate"
                    | "set active"
                    | "set active and owned"
                    | "set visible"
                        if !arg.eq_ignore_ascii_case("false") =>
                    {
                        let names = action
                            .subject
                            .iter()
                            .map(|s| s.name.as_str())
                            .chain([arg])
                            .map(|n| n.trim().to_ascii_lowercase())
                            .filter(|n| is_placeable_kind(n));
                        self.spawns.extend(names);
                    }
                    "play conversation" | "play ambush conversation" | "play transmission"
                        if arg.starts_with("cnv.") =>
                    {
                        out.plays.push(arg.to_string());
                    }
                    _ => {}
                }
            }
            events.push(out);
        }
        self.by_name.insert(key, events);
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    /// The event `wanted` names, found the way the viewer's script runner
    /// finds it: a bare word is a custom event's.
    fn event(&self, script: &str, wanted: &str) -> Option<EventAt> {
        let key = script.trim().to_ascii_lowercase();
        let events = self.by_name.get(&key)?;
        let named = |name: &str| {
            events
                .iter()
                .position(|e| e.name.eq_ignore_ascii_case(name))
        };
        let wanted = wanted.trim();
        let at = if wanted.is_empty() || wanted.eq_ignore_ascii_case("on use") {
            named("On Use").or_else(|| named("On Trigger"))
        } else if wanted.to_ascii_lowercase().starts_with("on ") {
            named(wanted)
        } else {
            named(&format!("On Custom:{wanted}")).or_else(|| named(wanted))
        }?;
        Some((key, at))
    }

    /// What is missing once `from` runs, with every script it runs in turn:
    /// the commands that do nothing, and the scripts and conversations that
    /// are not there.
    fn gaps_from(&self, from: &EventAt, talk: &Talk) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut seen: HashSet<EventAt> = HashSet::new();
        let mut open = vec![from.clone()];
        while let Some(at) = open.pop() {
            if !seen.insert(at.clone()) {
                continue;
            }
            let Some(event) = self.by_name.get(&at.0).and_then(|e| e.get(at.1)) else {
                continue;
            };
            for command in &event.gaps {
                out.insert(match script_support::support(command) {
                    Support::LogOnly => format!("script command {command} is only logged"),
                    _ => format!("script command {command} has no handler"),
                });
            }
            for name in &event.plays {
                if !talk.by_name.contains_key(&name.to_ascii_lowercase()) {
                    out.insert(format!("conversation missing: {name}"));
                }
            }
            for (script, wanted) in &event.calls {
                match self.event(script, wanted) {
                    Some(next) => open.push(next),
                    None if self.by_name.contains_key(&script.to_ascii_lowercase()) => {
                        out.insert(format!("script event missing: {script} {wanted}"));
                    }
                    None => {
                        out.insert(format!("script missing: {script}"));
                    }
                }
            }
        }
        out
    }
}

/// The script and event an "Execute Hydra Script" action names, read the way
/// the viewer's script runner reads it.
fn called(action: &Action, current: &str) -> Option<(String, String)> {
    let arg = action.arg.trim();
    if arg.starts_with("hyd.") {
        let (script, event) = arg
            .split_once(':')
            .or_else(|| arg.split_once(';'))
            .unwrap_or((arg, "On Custom"));
        return Some((script.trim().to_string(), event.trim().to_string()));
    }
    // The runner takes any other colon for a floor button's call, which names a
    // script too, and finds none.
    if arg.is_empty() || arg.contains(':') {
        return None;
    }
    let script = action
        .subject
        .as_ref()
        .map(|s| s.name.trim())
        .filter(|s| s.starts_with("hyd."))
        .unwrap_or(current);
    Some((script.to_string(), arg.to_string()))
}

/// Whether a record's name is of a kind that stands in the world.
fn is_placeable_kind(name: &str) -> bool {
    ["npc.", "plc.", "spn.", "enc."]
        .iter()
        .any(|kind| name.starts_with(kind))
}

/// Everything the check looks things up in.
#[derive(Debug, Default)]
pub struct Evidence {
    /// The records that missions and conversations name by id. An id that is
    /// not here has no record in the install.
    names: HashMap<u64, String>,
    pub places: Places,
    pub talk: Talk,
    pub scripts: Scripts,
    /// Whether an NPC's or an object's own record leads to a conversation that
    /// exists, for the records a "speak to" task needs it of.
    talkers: HashMap<String, bool>,
    /// The records that the spawners missions name bring in.
    spawned: HashMap<String, Vec<String>>,
    /// The areas tasks point to that the install does not hold.
    lost_areas: HashSet<u64>,
    taxis: Vec<String>,
    /// Scripts that a mission's own record names and the install lacks, by
    /// quest, step and task number. A step's own scripts have no task.
    lost_scripts: HashMap<(u64, i64, Option<i64>), Vec<u64>>,
}

// ---------------------------------------------------------------------------
// The check itself.

impl Evidence {
    /// What is missing in any event of a script, or that the script is.
    pub fn script_problems(&self, script: &str) -> BTreeSet<String> {
        let key = script.to_ascii_lowercase();
        match self.scripts.by_name.get(&key) {
            None => BTreeSet::from([format!("script missing: {script}")]),
            Some(events) => (0..events.len())
                .flat_map(|at| self.scripts.gaps_from(&(key.clone(), at), &self.talk))
                .collect(),
        }
    }
}

/// What was found for one task before its state is settled.
#[derive(Default)]
struct Finding {
    how: BTreeSet<String>,
    problems: BTreeSet<String>,
    unknown: BTreeSet<String>,
    gaps: BTreeSet<String>,
    cnvs: BTreeSet<usize>,
}

impl Finding {
    fn talks(&mut self, cnvs: Option<&Vec<usize>>) -> bool {
        let Some(cnvs) = cnvs.filter(|c| !c.is_empty()) else {
            return false;
        };
        self.how.insert("conversation".into());
        self.cnvs.extend(cnvs.iter().copied());
        true
    }

    /// A script event that does the task. Several may: the one with the least
    /// missing counts, because one is enough.
    fn scripts(&mut self, ev: &Evidence, events: Option<&Vec<EventAt>>) -> bool {
        let Some(best) = events.and_then(|events| {
            events
                .iter()
                .map(|e| ev.scripts.gaps_from(e, &ev.talk))
                .min_by_key(BTreeSet::len)
        }) else {
            return false;
        };
        self.how.insert("script".into());
        self.gaps.extend(best);
        true
    }
}

/// A task's own data, without its text, as one fingerprint.
fn task_data(t: &MissionTask) -> u64 {
    fingerprint(
        format!(
            "{:?}",
            (
                (&t.kills, &t.talks, t.state, t.count, &t.hook, t.item),
                (t.variable, t.map_page, t.area, &t.holocall_npc, t.holocall),
                (
                    t.auto_complete,
                    &t.hydra_on_start,
                    &t.hydra_on_success,
                    &t.hydra_on_increment
                ),
            )
        )
        .as_bytes(),
    )
}

/// Whether a taxi terminal lies at the place a "take a transport to" variable
/// names. The mission log uses the same rule (`Missions::record_transport`).
fn transport_exists(hook: &str, taxis: &[String]) -> Option<bool> {
    let hook = hook.to_ascii_lowercase();
    let place = ["transport_to_", "taxi_to_", "speeder_to_", "shuttle_to_"]
        .iter()
        .find_map(|k| hook.split_once(k).map(|(_, place)| place.to_string()))?;
    let words: Vec<&str> = place
        .split('_')
        .filter(|w| !w.is_empty() && *w != "the")
        .collect();
    Some(
        !words.is_empty()
            && taxis
                .iter()
                .any(|taxi| words.iter().all(|w| taxi.contains(w))),
    )
}

/// Looks for a task's kill and use targets. One that is there is enough,
/// because each of them counts towards the task.
fn check_targets(
    f: &mut Finding,
    m: &Mission,
    t: &MissionTask,
    missions: &Missions,
    ev: &Evidence,
) {
    let mut targets: Vec<u64> = t.kills.iter().chain(&t.talks).copied().collect();
    targets.sort_unstable();
    targets.dedup();
    let area = t.area.filter(|a| *a != 0).or_else(|| m.own_area());
    // What a "speak to" task needs is a talk, not only somebody standing there.
    let needs_talk = t.wants_a_talk() && t.kills.is_empty() && !f.how.contains("conversation");
    for id in targets {
        let Some(name) = ev.names.get(&id) else {
            f.problems
                .insert(format!("target has no record: {id:016x}"));
            continue;
        };
        if name.starts_with("qst.") {
            if missions.get(id).is_some() {
                f.how.insert("another mission".into());
            } else {
                f.problems
                    .insert(format!("target mission cannot be read: {name}"));
            }
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if !is_placeable_kind(&lower) {
            f.unknown
                .insert(format!("targets of this kind are not looked for: {name}"));
            continue;
        }
        match ev.places.placed.get(&lower) {
            Some(false) => {
                if needs_talk && !can_talk(&lower, ev) {
                    f.problems
                        .insert(format!("conversation missing: {name} leads to none"));
                } else {
                    f.how.insert("target".into());
                }
            }
            Some(true) => {
                f.unknown.insert(format!(
                    "target is placed only while a world event runs: {name}"
                ));
            }
            None if ev.scripts.spawns.contains(&lower) => {
                f.unknown
                    .insert(format!("target is brought in only by a script: {name}"));
            }
            None if ev.places.covers(area) => {
                f.problems
                    .insert(format!("target is not placed in any area: {name}"));
            }
            None => {
                f.unknown
                    .insert(format!("the area of the target was not read: {name}"));
            }
        }
    }
}

/// Whether talking to a placed target can start a conversation. An encounter,
/// or a record that was not looked up, gets the benefit of the doubt.
fn can_talk(name: &str, ev: &Evidence) -> bool {
    let own = [name.to_string()];
    let records: &[String] = match ev.spawned.get(name) {
        Some(records) => records,
        None => &own,
    };
    let known: Vec<bool> = records
        .iter()
        .filter_map(|r| ev.talkers.get(r).copied())
        .collect();
    known.is_empty() || known.contains(&true)
}

/// One task, with every way of doing it looked for.
fn check_task(
    m: &Mission,
    step: &MissionStep,
    t: &MissionTask,
    missions: &Missions,
    ev: &Evidence,
) -> Item {
    let mut f = Finding::default();
    let quest = m.id;
    let objectless = t.kills.is_empty() && t.talks.is_empty();

    if let Some(state) = t.state {
        // The rule of `Missions::record_conversation`.
        if t.kills.is_empty() && (!t.talks.is_empty() || t.wants_a_talk()) && !t.holocall {
            f.talks(ev.talk.gates.get(&(quest, state)));
        }
        f.talks(ev.talk.hooks.get(&(quest, state)));
    }
    if let Some(variable) = t.variable {
        f.talks(ev.talk.sets.get(&variable));
    }
    if let Some(hook) = &t.hook {
        // A conversation that sets the variable moves a step on only when the
        // step has nothing to kill or use (`story::apply_node`).
        if step
            .tasks
            .iter()
            .all(|t| t.kills.is_empty() && t.talks.is_empty())
        {
            for (id, _) in m
                .variables
                .iter()
                .filter(|(_, n)| n.eq_ignore_ascii_case(hook))
            {
                f.talks(ev.talk.sets.get(id));
            }
        }
        let key = (m.name.to_ascii_lowercase(), hook.to_ascii_lowercase());
        let mut found = f.scripts(ev, ev.scripts.sets.get(&key));
        if t.kills.is_empty() {
            match transport_exists(hook, &ev.taxis) {
                Some(true) => {
                    f.how.insert("taxi".into());
                    found = true;
                }
                Some(false) if !found => {
                    f.problems.insert(format!("taxi terminal missing: {hook}"));
                    found = true;
                }
                _ => {}
            }
        }
        if !found && f.how.is_empty() {
            f.problems.insert(format!(
                "no script or conversation sets the task's variable: {hook}"
            ));
        }
    }
    if t.holocall {
        match &t.holocall_npc {
            Some(npc) => match ev.talkers.get(&npc.to_ascii_lowercase()) {
                Some(true) => {
                    f.how.insert("holocom call".into());
                }
                Some(false) => {
                    f.problems
                        .insert(format!("conversation missing: {npc} leads to none"));
                }
                None => {
                    f.unknown.insert(format!("the caller was not read: {npc}"));
                }
            },
            None if f.how.is_empty() => {
                f.unknown.insert("the call names no caller".into());
            }
            None => {}
        }
    }
    if let Some(item) = t.item {
        // The targets of such a task carry the item. It can also be handed
        // over by a step or by a script.
        match ev.names.get(&item) {
            None => {
                f.problems
                    .insert(format!("item has no record: {item:016x}"));
            }
            Some(name) => {
                f.scripts(ev, ev.scripts.gives.get(&name.to_ascii_lowercase()));
            }
        }
        if t.variable
            .is_some_and(|v| m.steps.iter().any(|s| s.items_given.contains(&v)))
        {
            f.how.insert("given by a step".into());
        }
    }
    check_targets(&mut f, m, t, missions, ev);
    // The rule of `Missions::record_arrival`.
    if objectless && t.map_page.is_some() && t.text.is_some() && !t.wants_a_talk() {
        match t.area.filter(|a| ev.lost_areas.contains(a)) {
            Some(area) => {
                f.problems
                    .insert(format!("area is not in the install: {area}"));
            }
            None => {
                f.how.insert("arrival".into());
            }
        }
    }
    if step.number == 1 && m.is_placeholder(1) {
        f.how.insert("start".into());
    }
    if f.how.is_empty() && f.problems.is_empty() && f.unknown.is_empty() {
        if t.wants_a_talk() && objectless {
            f.problems
                .insert("conversation missing: none asks for this task".into());
        } else if ev.talk.acts_on.contains_key(&quest) {
            f.unknown
                .insert("a conversation changes this mission, but none names this task".into());
        } else {
            f.unknown
                .insert("nothing that was read says how this task is done".into());
        }
    }

    // What belongs to the task without being needed to finish it.
    if !f.cnvs.is_empty() && f.cnvs.iter().all(|c| ev.talk.cnvs[*c].voice_missing) {
        for c in &f.cnvs {
            f.gaps
                .insert(format!("voice missing: {}", ev.talk.cnvs[*c].name));
        }
    }
    for hook in [
        &t.hydra_on_start,
        &t.hydra_on_success,
        &t.hydra_on_increment,
    ]
    .into_iter()
    .flatten()
    {
        f.gaps.extend(script_gaps(ev, &hook.0, &hook.1));
    }
    if let Some(ids) = ev.lost_scripts.get(&(quest, step.number, Some(t.number))) {
        f.gaps
            .extend(ids.iter().map(|id| format!("script missing: {id:016x}")));
    }

    let mut item = Item::new(
        format!("task:{}#{}.{}", m.name, step.number, t.number),
        task_data(t),
    );
    item.area = t
        .area
        .filter(|a| *a != 0)
        .or_else(|| m.own_area())
        .map(|a| format!("area:{a}"));
    item.state = if f.how.is_empty() {
        if f.unknown.is_empty() {
            State::Missing
        } else {
            State::Unchecked
        }
    } else if f.gaps.is_empty() {
        State::Ok
    } else {
        State::Gap
    };
    if f.how.is_empty() {
        // The reasons it cannot be done. A task with a way left has none: a
        // target that is missing beside one that is there does not stop it.
        item.problems = f.problems;
        item.unknown = f.unknown;
    }
    item.problems.extend(f.gaps);
    item.how = f.how;
    item
}

fn script_gaps(ev: &Evidence, script: &str, event: &str) -> BTreeSet<String> {
    match ev.scripts.event(script, event) {
        Some(at) => ev.scripts.gaps_from(&at, &ev.talk),
        None if ev
            .scripts
            .by_name
            .contains_key(&script.to_ascii_lowercase()) =>
        {
            BTreeSet::from([format!("script event missing: {script} {event}")])
        }
        None => BTreeSet::from([format!("script missing: {script}")]),
    }
}

/// The best state a mission can be brought to its end in. Its branches are
/// choices, so one way through is enough.
fn best_way_through(m: &Mission, steps: &HashMap<i64, State>) -> State {
    [State::Ok, State::Gap, State::Unchecked]
        .into_iter()
        .find(|floor| passes(m, steps, *floor))
        .unwrap_or(State::Missing)
}

fn passes(m: &Mission, steps: &HashMap<i64, State>, floor: State) -> bool {
    let mut seen = HashSet::new();
    let mut open = vec![m.granted_step()];
    while let Some(number) = open.pop() {
        if !seen.insert(number) {
            continue;
        }
        if steps.get(&number).is_none_or(|state| *state < floor) {
            continue;
        }
        let Some(at) = m.steps.iter().position(|s| s.number == number) else {
            continue;
        };
        let here = &m.steps[at];
        if here.next_branches.is_empty() {
            match m.steps[at + 1..].iter().find(|s| s.branch == here.branch) {
                Some(next) => open.push(next.number),
                None => return true,
            }
        } else {
            for branch in &here.next_branches {
                match m.steps.iter().find(|s| s.branch == *branch) {
                    Some(next) => open.push(next.number),
                    // The mission log ends a mission that leads nowhere.
                    None => return true,
                }
            }
        }
    }
    false
}

/// A mission's own row, then one for each of its tasks.
pub fn check_mission(
    m: &Mission,
    missions: &Missions,
    named: &HashSet<u64>,
    ev: &Evidence,
) -> Vec<Item> {
    let mut tasks = vec![];
    let mut steps = HashMap::new();
    let mut row = Item::new(
        format!("mission:{}", m.name),
        fingerprint(
            format!(
                "{:?}",
                (
                    m.steps
                        .iter()
                        .map(|s| (s.number, &s.next_branches, s.tasks.len()))
                        .collect::<Vec<_>>(),
                    missions
                        .rewards
                        .items(m.id)
                        .iter()
                        .map(|r| (r.item, r.count))
                        .collect::<Vec<_>>(),
                )
            )
            .as_bytes(),
        ),
    );
    row.area = m.own_area().map(|a| format!("area:{a}"));
    for step in &m.steps {
        let found: Vec<Item> = step
            .tasks
            .iter()
            .map(|t| check_task(m, step, t, missions, ev))
            .collect();
        let state = found.iter().map(|i| i.state).min();
        match state {
            Some(State::Missing) => {
                row.problems
                    .insert(format!("step {} cannot be finished", step.number));
            }
            Some(State::Unchecked) => {
                row.unknown
                    .insert(format!("step {} could not be checked", step.number));
            }
            Some(_) => {}
            None => {
                row.unknown
                    .insert(format!("step {} has no task", step.number));
            }
        }
        steps.insert(step.number, state.unwrap_or(State::Unchecked));
        tasks.extend(found);
        for hook in [
            &step.hydra_on_start,
            &step.hydra_on_success,
            &step.hydra_on_increment,
        ]
        .into_iter()
        .flatten()
        {
            row.problems.extend(script_gaps(ev, &hook.0, &hook.1));
        }
        if let Some(ids) = ev.lost_scripts.get(&(m.id, step.number, None)) {
            row.problems
                .extend(ids.iter().map(|id| format!("script missing: {id:016x}")));
        }
    }
    let through = best_way_through(m, &steps);

    let mut given = false;
    if let Some(cnvs) = ev.talk.grants.get(&m.id) {
        given = true;
        row.how.insert("given by a conversation".into());
        for c in cnvs {
            let cnv = &ev.talk.cnvs[*c];
            if cnv.voice_missing {
                row.problems.insert(format!("voice missing: {}", cnv.name));
            }
            for (id, event) in &cnv.hooks {
                match ev.names.get(id) {
                    Some(script) => row.problems.extend(script_gaps(ev, script, event)),
                    None => {
                        row.problems.insert(format!("script missing: {id:016x}"));
                    }
                }
            }
        }
    }
    if ev.scripts.grants.contains_key(&m.name.to_ascii_lowercase()) {
        given = true;
        row.how.insert("given by a script".into());
    }
    if named.contains(&m.id) {
        given = true;
        row.how.insert("named by another mission".into());
    }
    if !given {
        row.unknown
            .insert("nothing that was read gives this mission".into());
    }
    for reward in missions.rewards.items(m.id) {
        if !ev.names.contains_key(&reward.item) {
            row.problems
                .insert(format!("reward missing: {:016x}", reward.item));
        }
    }
    // A step that is blocked on a branch the player need not take leaves a
    // problem behind, and the mission can still be finished.
    row.state = match through {
        State::Missing => State::Missing,
        State::Unchecked => State::Unchecked,
        _ if !given => State::Unchecked,
        State::Ok if row.problems.is_empty() => State::Ok,
        _ => State::Gap,
    };
    let mut out = vec![row];
    out.extend(tasks);
    out
}

/// The missions some other mission's task names as its target, such as the
/// flashpoint behind its access mission. Entering or finishing goes by these.
pub fn named_by_others(missions: &Missions) -> HashSet<u64> {
    missions
        .iter()
        .flat_map(|m| {
            m.steps
                .iter()
                .flat_map(|s| &s.tasks)
                .flat_map(|t| t.kills.iter().chain(&t.talks))
                .copied()
                .filter(move |id| *id != m.id)
        })
        .filter(|id| missions.get(*id).is_some())
        .collect()
}

// ---------------------------------------------------------------------------
// Reading the install.

/// Which areas to read for placements.
pub enum Areas {
    /// Every area the install holds.
    All,
    /// These alone. What is not found is then only known to be missing when
    /// its own area is one of them.
    Only(BTreeSet<u64>),
}

/// One area that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaRead {
    pub id: u64,
    pub name: String,
    pub data: u64,
    /// The rooms that are there and would not read.
    pub bad_rooms: usize,
}

impl AreaRead {
    pub fn item(&self) -> Item {
        let mut item = Item::new(format!("area:{}", self.id), self.data);
        if self.bad_rooms > 0 {
            item.state = State::Gap;
            item.problems
                .insert(format!("{} rooms could not be read", self.bad_rooms));
        }
        item
    }
}

/// What reading the install came to.
pub struct Gathered {
    pub evidence: Evidence,
    pub story: Story,
    pub areas: Vec<AreaRead>,
}

fn note(text: &str) {
    eprintln!("{text}");
}

/// Reads all the check needs. `each_area` is shown every area while its rooms
/// are in memory, so that `tor planet` does not read them twice.
pub fn gather(
    install: &Install,
    catalog: &PrototypeCatalog,
    missions: &Missions,
    lang: &str,
    wanted: &Areas,
    each_area: &mut dyn FnMut(&ParsedArea),
) -> Gathered {
    let mut ev = Evidence::default();

    note("reading conversations");
    let names = catalog.names_starting_with("cnv.");
    let mut talk = Talk::default();
    let story = Story::from_conversations(names.into_iter().filter_map(|name| {
        let c = cnv::read(&catalog.fields_by_name(install, &name).ok()?)?;
        let voice_missing =
            wants_a_bank(&c) && install.locate(&cnv::voice_bank_path(lang, &name)).is_none();
        talk.add(&name, &c, voice_missing);
        Some((name, c))
    }));
    ev.talk = talk;

    note("reading scripts");
    in_bucket_order(
        install,
        catalog,
        catalog.names_starting_with("hyd."),
        |name, fields| ev.scripts.add(&hydra::read(name, &fields.fields)),
    );

    note("reading missions' own records");
    let mut script_ids = vec![];
    let mut script_refs = vec![];
    in_bucket_order(
        install,
        catalog,
        catalog.names_starting_with("qst."),
        |name, fields| {
            let (Some(quest), Some(m)) = (fmt_swtor::qst::read(fields), missions.find(name)) else {
                return;
            };
            for (branch, step) in quest.steps() {
                let number = swtor_story::quests::step_number(branch.number, step.number);
                let mut refer = |task: Option<i64>, script: &fmt_swtor::qst::HydraScriptRef| {
                    script_ids.push(script.script);
                    script_refs.push(((m.id, number, task), script.script));
                };
                for hook in [
                    &step.hydra_on_start,
                    &step.hydra_on_success,
                    &step.hydra_on_increment,
                ]
                .into_iter()
                .flatten()
                {
                    refer(None, hook);
                }
                for task in &step.tasks {
                    for hook in [
                        &task.hydra_on_start,
                        &task.hydra_on_success,
                        &task.hydra_on_increment,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        refer(Some(task.number), hook);
                    }
                }
            }
        },
    );

    let mut ids: Vec<u64> = missions
        .iter()
        .flat_map(|m| {
            let tasks = m.steps.iter().flat_map(|s| &s.tasks);
            tasks
                .flat_map(|t| t.kills.iter().chain(&t.talks).chain(&t.item).copied())
                .chain(missions.rewards.items(m.id).iter().map(|r| r.item))
        })
        .chain(script_ids)
        .chain(
            ev.talk
                .cnvs
                .iter()
                .flat_map(|c| c.hooks.iter().map(|(id, _)| *id)),
        )
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ev.names = catalog.names_by_ids(install, ids.iter().copied());
    for id in ids {
        // The records kept in files of their own are not in the buckets.
        if !ev.names.contains_key(&id)
            && let Ok((name, _)) = catalog.fields_and_name_by_id(install, id)
        {
            ev.names.insert(id, name);
        }
    }
    for (at, script) in script_refs {
        if !ev.names.contains_key(&script) {
            ev.lost_scripts.entry(at).or_default().push(script);
        }
    }

    ev.taxis = catalog
        .names_starting_with("tax.")
        .into_iter()
        .map(|n| n.to_ascii_lowercase())
        .collect();
    ev.lost_areas = missions
        .iter()
        .flat_map(|m| m.steps.iter().flat_map(|s| &s.tasks))
        .filter_map(|t| t.area)
        .filter(|a| *a != 0)
        .collect::<HashSet<u64>>()
        .into_iter()
        .filter(|a| !area_is_here(install, *a))
        .collect();

    note("reading areas");
    let area_ids: Vec<u64> = match wanted {
        Areas::Only(ids) => ids.iter().copied().collect(),
        Areas::All => {
            // The list file only adds to what the records name, so a missing
            // one is not an error.
            let listed =
                swtor_world::arealist::listed(&swtor_world::arealist::path()).unwrap_or_default();
            let mut ids: Vec<u64> =
                swtor_world::arealist::catalog_with_gom(install, catalog, &listed)
                    .iter()
                    .filter_map(|a| a.id.parse().ok())
                    .collect();
            ids.sort_unstable();
            ids
        }
    };
    let areas = read_places(install, catalog, missions, &area_ids, &mut ev, each_area);
    ev.places.whole = matches!(wanted, Areas::All);
    read_talkers(install, catalog, missions, &mut ev);
    Gathered {
        evidence: ev,
        story,
        areas,
    }
}

pub fn area_is_here(install: &Install, id: u64) -> bool {
    install
        .locate(&format!(
            "{}/area.dat",
            swtor_world::areas::area_folder(&id.to_string())
        ))
        .is_some()
}

/// Shows `each` every named record, one at a time. Records are read in the
/// order their buckets hold them, so each bucket is unpacked about once and
/// no more than one record is held.
fn in_bucket_order(
    install: &Install,
    catalog: &PrototypeCatalog,
    names: Vec<String>,
    mut each: impl FnMut(&str, &Fields),
) {
    let mut ids: Vec<u64> = names
        .iter()
        .filter_map(|n| catalog.id_by_name(install, n))
        .collect();
    drop(names);
    ids.sort_unstable();
    ids.dedup();
    catalog.sort_by_bucket(&mut ids);
    for id in ids {
        if let Ok((name, fields)) = catalog.fields_and_name_by_id(install, id) {
            each(&name, &fields);
        }
    }
}

/// Reads each area's rooms, then the records of the spawners and encounters
/// they place, so that a target can be looked up by any of their names.
fn read_places(
    install: &Install,
    catalog: &PrototypeCatalog,
    missions: &Missions,
    area_ids: &[u64],
    ev: &mut Evidence,
    each_area: &mut dyn FnMut(&ParsedArea),
) -> Vec<AreaRead> {
    // Whether each spawner is there only for an event, and the encounters'
    // slots that the rooms place.
    let mut spawners: HashMap<String, bool> = HashMap::new();
    let mut slots: HashMap<String, (bool, BTreeSet<String>)> = HashMap::new();
    let mut out = vec![];
    for id in area_ids {
        let parsed = match ParsedArea::read(install, &id.to_string()) {
            Ok(parsed) => parsed,
            Err(_) => {
                if area_is_here(install, *id) {
                    ev.places.unread.insert(*id);
                }
                continue;
            }
        };
        let assets = parsed.area.asset_map();
        let mut bad_rooms = 0;
        for (_, instances) in &parsed.rooms {
            let instances = match instances {
                Some(Ok(instances)) => instances,
                Some(Err(_)) => {
                    bad_rooms += 1;
                    continue;
                }
                None => continue,
            };
            for inst in instances {
                if let Some(path) = assets.get(&inst.asset)
                    && let Some(name) = encounter_name(path)
                {
                    let event = is_event_content(&name);
                    ev.places.place(&name, event);
                }
            }
            for s in spawners_in_room_with_events(&parsed.area, instances, &["all"]) {
                let event = is_event_content(&s.fqn);
                ev.places.place(&s.fqn, event);
                match &s.encounter {
                    Some(slot) => {
                        let entry = slots
                            .entry(slot.fqn.clone())
                            .or_insert_with(|| (event, BTreeSet::new()));
                        entry.0 &= event;
                        entry.1.insert(slot.slot.clone());
                    }
                    None => {
                        *spawners.entry(s.fqn.clone()).or_insert(event) &= event;
                    }
                }
            }
        }
        if bad_rooms > 0 {
            ev.places.unread.insert(*id);
        }
        ev.places.read.insert(*id);
        each_area(&parsed);
        out.push(AreaRead {
            id: *id,
            name: parsed.area.name.clone(),
            data: area_data(install, &parsed),
            bad_rooms,
        });
    }

    let targets: HashSet<String> = missions
        .iter()
        .flat_map(|m| m.steps.iter().flat_map(|s| &s.tasks))
        .flat_map(|t| t.kills.iter().chain(&t.talks))
        .filter_map(|id| ev.names.get(id))
        .filter(|n| n.starts_with("spn."))
        .map(|n| n.to_ascii_lowercase())
        .collect();

    // An encounter's record says which spawner fills each slot.
    let encounters: Vec<String> = slots.keys().cloned().collect();
    wanted_fields(
        install,
        catalog,
        encounters,
        &[ENCOUNTER_SPAWNERS, SPAWNER_ROWS],
        |encounter, fields| {
            let Some((event, used)) = slots.get(encounter) else {
                return;
            };
            let map = fields.iter().find(|f| f.id == ENCOUNTER_SPAWNERS);
            if let Some(Value::Map(entries)) = map.map(|f| &f.value) {
                for (slot, spawner) in entries {
                    let placed = as_text(slot)
                        .is_some_and(|s| used.iter().any(|u| u.eq_ignore_ascii_case(s)));
                    if let Some(spawner) = as_text(spawner).filter(|s| placed && !s.is_empty()) {
                        ev.places.place(spawner, *event);
                        *spawners.entry(spawner.to_string()).or_insert(*event) &= *event;
                    }
                }
            }
            // Some of these paths name a spawner's own record.
            for name in spawned_names(fields) {
                ev.places.place(&name, *event);
            }
        },
    );
    // A spawner's record says which characters or objects it brings in.
    let names: Vec<String> = spawners
        .keys()
        .filter(|n| !n.starts_with("npc.") && !n.starts_with("plc."))
        .cloned()
        .collect();
    wanted_fields(
        install,
        catalog,
        names,
        &[SPAWNER_ROWS],
        |spawner, fields| {
            let event = spawners.get(spawner).copied().unwrap_or(false);
            let names = spawned_names(fields);
            for name in &names {
                ev.places.place(name, event);
            }
            let key = spawner.to_ascii_lowercase();
            if targets.contains(&key) {
                ev.spawned.insert(key, names);
            }
        },
    );
    out
}

/// A fingerprint of an area's own file and of each of its rooms', since the
/// rooms hold what is placed.
fn area_data(install: &Install, parsed: &ParsedArea) -> u64 {
    let base = swtor_world::areas::area_folder(&parsed.area_id);
    let mut text = format!("{:016x}", fingerprint(&parsed.area_bytes));
    for (room, _) in &parsed.rooms {
        let key = install.content_key(game_path_hash(&format!("{base}/{room}.dat")));
        text.push_str(&format!("\n{room} {:?}", key.map(|k| (k.crc, k.size))));
    }
    fingerprint(text.as_bytes())
}

/// Reads only the `wanted` fields of each named record, bucket by bucket. A
/// name with no record is tried by its last part, as the viewer does.
fn wanted_fields(
    install: &Install,
    catalog: &PrototypeCatalog,
    names: Vec<String>,
    wanted: &[u64],
    mut each: impl FnMut(&str, &[fmt_swtor::gom::fields::Field]),
) {
    let mut by_id: HashMap<u64, Vec<String>> = HashMap::new();
    for name in names {
        let leaf = name.rsplit(['.', ':']).next().unwrap_or(&name);
        if let Some(id) = catalog
            .id_by_name(install, &name)
            .or_else(|| catalog.id_by_name(install, leaf))
        {
            by_id.entry(id).or_default().push(name);
        }
    }
    let mut ids: Vec<u64> = by_id.keys().copied().collect();
    catalog.sort_by_bucket(&mut ids);
    for id in ids {
        if let Ok(fields) = catalog.find_fields_by_id(install, id, wanted) {
            for name in &by_id[&id] {
                each(name, &fields);
            }
        }
    }
}

/// The records a spawner's rows name, in lower case.
fn spawned_names(fields: &[fmt_swtor::gom::fields::Field]) -> Vec<String> {
    fields
        .iter()
        .find(|f| f.id == SPAWNER_ROWS)
        .map(|f| rows(&f.value))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| object_field(row, SPAWNED_FQN).and_then(as_text))
        .filter(|n| !n.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// `\enc\a\b.enc` as `enc.a.b`; `None` for any other asset.
fn encounter_name(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    let name = lower.strip_suffix(".enc")?;
    Some(
        name.trim_start_matches(['\\', '/'])
            .replace(['\\', '/'], "."),
    )
}

/// Looks up whether the records that "speak to" tasks and calls need a talk
/// from lead to a conversation.
fn read_talkers(
    install: &Install,
    catalog: &PrototypeCatalog,
    missions: &Missions,
    ev: &mut Evidence,
) {
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    for t in missions
        .iter()
        .flat_map(|m| m.steps.iter().flat_map(|s| &s.tasks))
    {
        if let Some(npc) = &t.holocall_npc {
            wanted.insert(npc.to_ascii_lowercase());
        }
        if !t.wants_a_talk() {
            continue;
        }
        for name in t.talks.iter().filter_map(|id| ev.names.get(id)) {
            let name = name.to_ascii_lowercase();
            match ev.spawned.get(&name) {
                Some(records) => wanted.extend(records.iter().cloned()),
                None if name.starts_with("npc.") || name.starts_with("plc.") => {
                    wanted.insert(name);
                }
                None => {}
            }
        }
    }
    let mut found: HashMap<String, bool> = HashMap::new();
    wanted_fields(
        install,
        catalog,
        wanted.iter().cloned().collect(),
        &[
            NPC_CONVERSATION,
            CONVERSATION_NAME,
            PLACEABLE_CONVERSATION,
            PLACEABLE_PROGRAM,
        ],
        |name, fields| {
            let record = Fields {
                header_ids: vec![],
                class: 0,
                fields: fields.to_vec(),
            };
            let value = |id: u64| record.fields.iter().find(|f| f.id == id).map(|f| &f.value);
            let mut specs = conversation_specs(&record);
            specs.extend(value(PLACEABLE_CONVERSATION).and_then(spec_from_value));
            let talks = specs.iter().any(|spec| {
                ev.talk.by_name.contains_key(&spec.to_ascii_lowercase())
                    || u64::from_str_radix(spec, 16).is_ok_and(|id| {
                        catalog
                            .fields_and_name_by_id(install, id)
                            .is_ok_and(|(name, _)| name.starts_with("cnv."))
                    })
            });
            // An object's own script may choose the conversation.
            let scripted = value(PLACEABLE_PROGRAM)
                .and_then(as_id)
                .is_some_and(|id| id != 0);
            found.insert(name.to_string(), talks || scripted);
        },
    );
    for name in wanted {
        // A caller with no record leads to no conversation.
        let talks = found.get(&name).copied().unwrap_or(false);
        ev.talkers.insert(name, talks);
    }
}

// ---------------------------------------------------------------------------
// The report.

/// A named set of missions the report always shows: a class's starting story,
/// or a side's first flashpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub name: String,
    /// The missions, in order, with the state of each.
    pub missions: Vec<(String, State)>,
    /// Why the set is empty or its start cannot be played.
    pub problem: Option<String>,
}

impl Shown {
    fn counts(&self) -> [usize; 4] {
        State::ALL.map(|s| self.missions.iter().filter(|(_, m)| *m == s).count())
    }

    fn json(&self) -> String {
        let missions: Vec<String> = self
            .missions
            .iter()
            .map(|(name, state)| {
                format!(
                    "{{\"name\":{},\"state\":\"{}\"}}",
                    json::str(name),
                    state.word()
                )
            })
            .collect();
        format!(
            "{{\"name\":{},\"counts\":{},\"problem\":{},\"missions\":[{}]}}",
            json::str(&self.name),
            tally_json(self.counts()),
            self.problem
                .as_deref()
                .map_or_else(|| "null".to_string(), json::str),
            missions.join(",")
        )
    }
}

/// The whole result.
pub struct Report {
    /// Every row, sorted by id.
    pub items: Vec<Item>,
    pub stories: Vec<Shown>,
    pub flashpoints: Vec<Shown>,
    pub tests_left_out: usize,
    pub unreadable: usize,
    pub conversations: usize,
    pub scripts: usize,
}

/// Gives rows that share an id a number, so that each id is one row's.
pub fn settle_ids(items: &mut [Item]) {
    items.sort_by(|a, b| a.id.cmp(&b.id).then(a.data.cmp(&b.data)));
    let mut last = String::new();
    let mut same = 1;
    for item in items {
        if item.id == last {
            same += 1;
            item.id = format!("{last}~{same}");
        } else {
            last = item.id.clone();
            same = 1;
        }
    }
}

/// The rows for the missions `take` picks.
pub fn mission_items(
    missions: &Missions,
    ev: &Evidence,
    take: impl Fn(&Mission) -> bool,
) -> Vec<Item> {
    let named = named_by_others(missions);
    missions
        .iter()
        .filter(|m| take(m))
        .flat_map(|m| check_mission(m, missions, &named, ev))
        .collect()
}

/// The part of a class story that is played on the planet it starts on.
fn starting_story<'a>(chain: &[&'a str]) -> Vec<&'a str> {
    let Some(first) = chain.first().map(|n| crate::story::planet(n)) else {
        return vec![];
    };
    chain
        .iter()
        .copied()
        .take_while(|n| crate::story::planet(n) == first)
        .collect()
}

fn build(
    install: &Install,
    catalog: &PrototypeCatalog,
    missions: &Missions,
    gathered: &Gathered,
) -> Report {
    let mut items = mission_items(missions, &gathered.evidence, |m| !is_test(&m.name));
    let states: HashMap<String, State> = items
        .iter()
        .filter_map(|i| Some((i.id.strip_prefix("mission:")?.to_string(), i.state)))
        .collect();
    let shown = |names: Vec<&str>| -> Vec<(String, State)> {
        names
            .into_iter()
            .map(|n| {
                (
                    n.to_string(),
                    states.get(n).copied().unwrap_or(State::Unchecked),
                )
            })
            .collect()
    };
    let stories = CLASSES
        .iter()
        .map(|class| {
            let chain = gathered.story.chain(missions, class);
            let names: Vec<&str> = chain
                .iter()
                .filter_map(|link| missions.get(link.quest))
                .map(|m| m.name.as_str())
                .collect();
            Shown {
                name: (*class).to_string(),
                missions: shown(starting_story(&names)),
                problem: story::class_start(install, catalog, missions, class).err(),
            }
        })
        .collect();
    let flashpoints = FIRST_FLASHPOINTS
        .iter()
        .map(|(name, area_name)| {
            let area = gathered.areas.iter().find(|a| a.name == *area_name);
            let names: Vec<&str> = area
                .map(|a| missions.flashpoint_missions(a.id))
                .unwrap_or_default()
                .into_iter()
                .filter_map(|id| missions.get(id))
                .map(|m| m.name.as_str())
                .collect();
            let problem = match area {
                None => Some(format!("area {area_name} was not read")),
                Some(_) if names.is_empty() => Some(format!("no mission is played in {area_name}")),
                Some(_) => None,
            };
            Shown {
                name: (*name).to_string(),
                missions: shown(names),
                problem,
            }
        })
        .collect();
    items.extend(gathered.areas.iter().map(AreaRead::item));
    settle_ids(&mut items);
    Report {
        items,
        stories,
        flashpoints,
        tests_left_out: missions.iter().filter(|m| is_test(&m.name)).count(),
        unreadable: missions.unreadable,
        conversations: gathered.evidence.talk.len(),
        scripts: gathered.evidence.scripts.len(),
    }
}

/// The rows of one kind, by the start of their ids.
pub fn of_kind<'a>(items: &'a [Item], kind: &'a str) -> impl Iterator<Item = &'a Item> {
    items.iter().filter(move |i| i.id.starts_with(kind))
}

/// How many rows give each reason, by the words before its first colon, most
/// common first.
pub fn reasons<'a>(items: impl IntoIterator<Item = &'a Item>) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in items {
        let kinds: BTreeSet<String> = item
            .problems
            .iter()
            .map(|p| (p, ""))
            .chain(item.unknown.iter().map(|u| (u, "not checked: ")))
            .map(|(reason, mark)| format!("{mark}{}", reason.split(':').next().unwrap_or(reason)))
            .collect();
        for kind in kinds {
            *counts.entry(kind).or_default() += 1;
        }
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Lists rows under a heading, and says how many a limit left out.
pub fn list_lines(heading: &str, items: &[&Item], limit: usize) -> Vec<String> {
    if items.is_empty() {
        return vec![];
    }
    let mut out = vec![format!("{heading} ({}):", items.len())];
    out.extend(
        items
            .iter()
            .take(limit)
            .map(|i| format!("  {}  {}", i.id, i.reasons())),
    );
    if items.len() > limit {
        out.push(format!(
            "  {} more are not shown (--limit n shows more, and --json holds all)",
            items.len() - limit
        ));
    }
    out
}

impl Report {
    pub fn lines(&self, limit: usize) -> Vec<String> {
        let mut out = vec![format!(
            "{} conversations and {} scripts read; {} test missions left out; {} missions could not be read",
            self.conversations, self.scripts, self.tests_left_out, self.unreadable
        )];
        out.push(format!(
            "missions: {}",
            tally_text(tally(of_kind(&self.items, "mission:")))
        ));
        out.push(format!(
            "tasks: {}",
            tally_text(tally(of_kind(&self.items, "task:")))
        ));
        for (heading, sets) in [
            ("starting class stories", &self.stories),
            ("first flashpoints", &self.flashpoints),
        ] {
            out.push(format!("{heading}:"));
            for set in sets {
                out.push(format!(
                    "  {}: {} missions; {}",
                    set.name,
                    set.missions.len(),
                    tally_text(set.counts())
                ));
                if let Some(problem) = &set.problem {
                    out.push(format!("    problem: {problem}"));
                }
                for (name, state) in set.missions.iter().filter(|(_, s)| *s != State::Ok) {
                    out.push(format!("    {}  {name}", state.word()));
                }
            }
        }
        out.push("reasons, by the number of tasks:".into());
        out.extend(
            reasons(of_kind(&self.items, "task:"))
                .into_iter()
                .map(|(reason, n)| format!("  {n:>6}  {reason}")),
        );
        let missing: Vec<&Item> = of_kind(&self.items, "task:")
            .filter(|i| i.state == State::Missing)
            .collect();
        out.extend(list_lines("tasks that cannot be finished", &missing, limit));
        out
    }

    /// The report as JSON. It holds names, ids and counts, and no game text.
    pub fn json(&self, head: &str) -> String {
        let sets = |sets: &[Shown]| sets.iter().map(Shown::json).collect::<Vec<_>>().join(",");
        let items: Vec<String> = self.items.iter().map(Item::json).collect();
        format!(
            "{{{head},\"unreadable\":{},\"tests_left_out\":{},\"missions\":{},\"tasks\":{},\"stories\":[{}],\"flashpoints\":[{}],\"items\":[{}]}}",
            self.unreadable,
            self.tests_left_out,
            tally_json(tally(of_kind(&self.items, "mission:"))),
            tally_json(tally(of_kind(&self.items, "task:"))),
            sets(&self.stories),
            sets(&self.flashpoints),
            items.join(",\n")
        )
    }
}

/// `tor quest --check`: the counts of what was read, then the check.
pub fn show(install: &Install, lang: &str, as_json: bool, limit: usize) {
    let catalog = PrototypeCatalog::new(install);
    note("reading missions");
    let missions = Missions::load(install, &catalog, RULES_LANG);
    if !as_json {
        // The counts of titles and task lines are the chosen language's.
        let lines = if lang == RULES_LANG {
            read_lines(&missions)
        } else {
            read_lines(&Missions::load(install, &catalog, lang))
        };
        for line in lines {
            println!("{line}");
        }
    }
    let gathered = gather(install, &catalog, &missions, lang, &Areas::All, &mut |_| {});
    let report = build(install, &catalog, &missions, &gathered);
    if as_json {
        println!(
            "{}",
            report.json(&head_json(install, "quest-check", None, lang))
        );
        return;
    }
    for line in report.lines(limit) {
        println!("{line}");
    }
}

/// How much of the mission records and their text was read.
fn read_lines(all: &Missions) -> Vec<String> {
    let tasks = || all.iter().flat_map(|m| &m.steps).flat_map(|s| &s.tasks);
    let (kill_records, talk_records) = all.objective_records();
    vec![
        format!(
            "missions: {} read, {} unreadable; {} with a title, {} with steps",
            all.len(),
            all.unreadable,
            all.iter().filter(|m| m.title.is_some()).count(),
            all.iter().filter(|m| !m.steps.is_empty()).count()
        ),
        format!(
            "  tasks: {}, {} with a line, {} with a kill target, {} with an interaction target",
            tasks().count(),
            tasks().filter(|t| t.text.is_some()).count(),
            tasks().filter(|t| !t.kills.is_empty()).count(),
            tasks().filter(|t| !t.talks.is_empty()).count()
        ),
        format!(
            "  records a task ticks: {kill_records} by death, {talk_records} by interaction; \
             {} titles and {} task lines the table did not hold",
            all.untitled, all.unlettered
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::cnv::{Node, QuestCondition};
    use swtor_story::hydra::{Event, Term};

    const QUEST: u64 = 0xe000_0000_0000_0001;
    const FOE: u64 = 0xe000_0000_0000_0002;
    const AREA: u64 = 77;

    fn task(number: i64) -> MissionTask {
        MissionTask {
            number,
            count: 1,
            area: Some(AREA),
            text: Some("Do the thing".into()),
            ..Default::default()
        }
    }

    fn mission(steps: Vec<(i64, Vec<i64>, Vec<MissionTask>)>) -> Mission {
        Mission {
            id: QUEST,
            name: "qst.test_planet.one".into(),
            areas: vec![AREA],
            steps: steps
                .into_iter()
                .map(|(number, next_branches, tasks)| MissionStep {
                    branch: if number > 1000 { number / 1000 } else { 1 },
                    number,
                    next_branches,
                    tasks,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    /// Evidence with every area read and the foe's record known.
    fn evidence() -> Evidence {
        let mut ev = Evidence::default();
        ev.places.whole = true;
        ev.names.insert(FOE, "npc.test_planet.foe".into());
        ev
    }

    fn check(m: Mission, ev: &Evidence) -> Vec<Item> {
        let missions = Missions::from_list(vec![m]);
        let mut items = mission_items(&missions, ev, |_| true);
        settle_ids(&mut items);
        items
    }

    fn row<'a>(items: &'a [Item], id: &str) -> &'a Item {
        items
            .iter()
            .find(|i| i.id == id)
            .unwrap_or_else(|| panic!("no row {id}"))
    }

    fn kill() -> MissionTask {
        MissionTask {
            kills: vec![FOE],
            ..task(1)
        }
    }

    const TASK: &str = "task:qst.test_planet.one#1.1";
    const MISSION: &str = "mission:qst.test_planet.one";

    fn action(name: &str, arg: &str) -> Action {
        Action {
            name: name.into(),
            arg: arg.into(),
            ..Default::default()
        }
    }

    fn script(name: &str, event: &str, actions: Vec<Action>) -> Script {
        Script {
            name: name.into(),
            events: vec![Event {
                name: event.into(),
                actions,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_placed_target_can_be_reached_and_an_unplaced_one_has_a_reason() {
        let mut ev = evidence();
        let items = check(mission(vec![(1, vec![], vec![kill()])]), &ev);
        assert_eq!(row(&items, TASK).state, State::Missing);
        assert!(
            row(&items, TASK)
                .problems
                .contains("target is not placed in any area: npc.test_planet.foe")
        );
        assert_eq!(row(&items, MISSION).state, State::Missing);

        ev.places.place("NPC.test_planet.foe", false);
        let items = check(mission(vec![(1, vec![], vec![kill()])]), &ev);
        assert_eq!(row(&items, TASK).state, State::Ok);
        assert!(row(&items, TASK).problems.is_empty());
    }

    #[test]
    fn a_target_without_a_record_is_told_from_an_unplaced_one() {
        let mut ev = evidence();
        ev.names.clear();
        let items = check(mission(vec![(1, vec![], vec![kill()])]), &ev);
        assert!(
            row(&items, TASK)
                .problems
                .contains("target has no record: e000000000000002")
        );
    }

    #[test]
    fn a_scripted_event_or_unread_target_is_unchecked_not_missing() {
        let m = || mission(vec![(1, vec![], vec![kill()])]);
        let mut ev = evidence();
        ev.scripts.add(&script(
            "hyd.a",
            "On Use",
            vec![Action {
                subject: Some(Term {
                    name: "npc.test_planet.foe".into(),
                    ..Default::default()
                }),
                ..action("Spawn", "")
            }],
        ));
        assert_eq!(row(&check(m(), &ev), TASK).state, State::Unchecked);

        let mut ev = evidence();
        ev.places.place("npc.test_planet.foe", true);
        assert_eq!(row(&check(m(), &ev), TASK).state, State::Unchecked);

        let mut ev = evidence();
        ev.places.whole = false;
        assert_eq!(row(&check(m(), &ev), TASK).state, State::Unchecked);
        ev.places.read.insert(AREA);
        assert_eq!(row(&check(m(), &ev), TASK).state, State::Missing);
        ev.places.unread.insert(AREA);
        assert_eq!(row(&check(m(), &ev), TASK).state, State::Unchecked);
    }

    #[test]
    fn a_place_outside_an_event_wins_over_one_inside() {
        let mut places = Places::default();
        places.place("spn.a", true);
        assert!(places.placed["spn.a"]);
        places.place("spn.a", false);
        places.place("spn.a", true);
        assert!(!places.placed["spn.a"]);
    }

    #[test]
    fn a_conversation_does_a_talk_task_and_a_missing_voice_is_a_gap() {
        let talk = || MissionTask {
            text: Some("Speak to the Master".into()),
            state: Some(5),
            ..task(1)
        };
        let c = Conversation {
            nodes: vec![Node {
                id: 1,
                quests: vec![QuestCondition {
                    quest: QUEST,
                    flag: None,
                    steps: vec![5],
                }],
                grants: vec![QUEST],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut ev = evidence();
        let items = check(mission(vec![(1, vec![], vec![talk()])]), &ev);
        assert_eq!(row(&items, TASK).state, State::Missing);
        assert!(
            row(&items, TASK)
                .reasons()
                .starts_with("conversation missing")
        );

        ev.talk.add("cnv.a", &c, false);
        let items = check(mission(vec![(1, vec![], vec![talk()])]), &ev);
        assert_eq!(row(&items, TASK).state, State::Ok);
        assert_eq!(row(&items, MISSION).state, State::Ok);

        let mut ev = evidence();
        ev.talk.add("cnv.a", &c, true);
        let items = check(mission(vec![(1, vec![], vec![talk()])]), &ev);
        assert_eq!(row(&items, TASK).state, State::Gap);
        assert!(row(&items, TASK).problems.contains("voice missing: cnv.a"));
        assert_eq!(row(&items, MISSION).state, State::Gap);
    }

    #[test]
    fn a_script_that_sets_the_hook_does_the_task_and_its_dead_commands_are_named() {
        // Any command the list calls log only will do, as they get done one by
        // one.
        let Some((logged, _)) = script_support::COMMANDS
            .iter()
            .find(|(_, s)| *s == Support::LogOnly)
        else {
            return;
        };
        let hooked = || MissionTask {
            hook: Some("hook_door".into()),
            ..task(1)
        };
        let mut ev = evidence();
        let items = check(mission(vec![(1, vec![], vec![hooked()])]), &ev);
        assert!(
            row(&items, TASK)
                .problems
                .contains("no script or conversation sets the task's variable: hook_door")
        );

        ev.scripts.add(&script(
            "hyd.door",
            "On Use",
            vec![
                action("Set Quest State", "qst.test_planet.one.hook_door"),
                action("Execute Hydra Script", "hyd.next:go"),
                action("Execute Hydra Script", "hyd.gone:go"),
            ],
        ));
        ev.scripts.add(&script(
            "hyd.next",
            "On Custom:go",
            vec![action(logged, ""), action("No Such Command", "")],
        ));
        let items = check(mission(vec![(1, vec![], vec![hooked()])]), &ev);
        let found = row(&items, TASK);
        assert_eq!(found.state, State::Gap);
        for problem in [
            format!("script command {logged} is only logged"),
            "script command no such command has no handler".to_string(),
            "script missing: hyd.gone".to_string(),
        ] {
            assert!(found.problems.contains(&problem), "{:?}", found.problems);
        }
    }

    #[test]
    fn a_transport_task_needs_a_terminal_at_its_place() {
        let taxis = vec!["tax.tython.poi_gnarlsoutpost_to_temple".to_string()];
        let hook = "hook_take_a_transport_to_the_gnarls";
        assert_eq!(transport_exists(hook, &taxis), Some(true));
        assert_eq!(transport_exists(hook, &[]), Some(false));
        assert_eq!(transport_exists("hook_door", &taxis), None);
    }

    #[test]
    fn a_blocked_branch_does_not_stop_a_mission_that_has_another() {
        let arrive = |n: i64| MissionTask {
            map_page: Some(3),
            ..task(n)
        };
        let m = |next: Vec<i64>| {
            mission(vec![
                (1, next, vec![arrive(1)]),
                (2001, vec![], vec![kill()]),
                (3001, vec![], vec![arrive(1)]),
            ])
        };
        let mut ev = evidence();
        ev.talk.add(
            "cnv.giver",
            &Conversation {
                nodes: vec![Node {
                    grants: vec![QUEST],
                    ..Default::default()
                }],
                ..Default::default()
            },
            false,
        );
        let items = check(m(vec![2, 3]), &ev);
        assert_eq!(row(&items, MISSION).state, State::Gap);
        assert!(
            row(&items, MISSION)
                .problems
                .contains("step 2001 cannot be finished")
        );
        let items = check(m(vec![2]), &ev);
        assert_eq!(row(&items, MISSION).state, State::Missing);
    }

    #[test]
    fn every_task_that_cannot_be_finished_or_checked_has_a_reason() {
        let bare = task(1);
        let call = MissionTask {
            holocall: true,
            holocall_npc: Some("npc.caller".into()),
            ..task(2)
        };
        let mut ev = evidence();
        ev.talkers.insert("npc.caller".into(), false);
        let items = check(mission(vec![(1, vec![], vec![bare, kill(), call])]), &ev);
        for item in of_kind(&items, "task:") {
            assert!(item.state <= State::Unchecked, "{item:?}");
            assert!(!item.reasons().is_empty(), "{item:?}");
        }
    }

    #[test]
    fn a_missing_script_and_reward_ids_are_named_by_id() {
        let mut ev = evidence();
        ev.places.place("npc.test_planet.foe", false);
        ev.lost_scripts
            .insert((QUEST, 1, Some(1)), vec![0xe000_0000_0000_00aa]);
        let items = check(mission(vec![(1, vec![], vec![kill()])]), &ev);
        assert!(
            row(&items, TASK)
                .problems
                .contains("script missing: e0000000000000aa")
        );
    }

    #[test]
    fn the_json_holds_no_game_text() {
        let mut m = mission(vec![(1, vec![], vec![kill()])]);
        m.title = Some("A Secret Title".into());
        let items = check(m, &evidence());
        let report = Report {
            items,
            stories: vec![],
            flashpoints: vec![],
            tests_left_out: 0,
            unreadable: 0,
            conversations: 0,
            scripts: 0,
        };
        let out = report.json("\"report\":\"quest-check\"");
        assert!(out.contains(TASK), "{out}");
        assert!(!out.contains("Secret") && !out.contains("Do the thing"));
    }

    #[test]
    fn a_story_starts_on_the_planet_of_its_first_mission() {
        let chain = [
            "qst.location.tython.class.a.one",
            "qst.location.tython.class.a.two",
            "qst.location.coruscant.class.a.three",
            "qst.location.tython.class.a.four",
        ];
        assert_eq!(starting_story(&chain), chain[..2]);
        assert!(starting_story(&[]).is_empty());
    }

    #[test]
    fn the_game_id_ignores_time_stamps_and_addons() {
        let a = install_ids("main\t10:111:abcd\naddon.x\t01\n");
        let b = install_ids("main\t10:222:abcd\naddon.x\t02\n");
        let c = install_ids("main\t10:111:eeee\naddon.x\t01\n");
        assert_eq!(a.0, b.0);
        assert_ne!(a.1, b.1);
        assert_ne!(a.0, c.0);
        assert_eq!(a.1, c.1);
    }

    #[test]
    fn rows_that_share_an_id_are_numbered() {
        let mut items = vec![
            Item::new("a".into(), 2),
            Item::new("a".into(), 1),
            Item::new("b".into(), 1),
        ];
        settle_ids(&mut items);
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["a", "a~2", "b"]);
    }

    #[test]
    fn an_encounter_asset_gives_its_records_name() {
        assert_eq!(
            encounter_name(r"\enc\location\a\Camp.enc").as_deref(),
            Some("enc.location.a.camp")
        );
        assert_eq!(encounter_name(r"\spn\a.spn_c"), None);
    }
}
