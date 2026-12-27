//! Who the story still needs alive.
//!
//! The Dismemberment option cuts a body apart. That must never happen to a
//! character who is beaten in a fight and then talks, kneels or turns up in a
//! later scene. The game's records have no "survives this fight" flag, so the
//! rule here is the other way round: a character may be cut only when nothing
//! in the records gives them a part to play.
//!
//! [`SceneCast`] holds everyone the game's conversations name, as a speaker, a
//! listener, a cast member or an actor with a mark on a stage. A cutscene is a
//! conversation too. The same person often has several records (one to fight
//! and one to talk to), so a character also counts as cast when their record's
//! short name or their on-screen name is that of a cast member.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use fmt_swtor::gom::fields::{Field, Value};
use fmt_swtor::gom::known::SPN_HYDRA_SCRIPT;
use swtor_world::catalog::{NPC_CONVERSATION, PrototypeCatalog, field};
use tor_vfs::Install;

use crate::cutscene::actor_name;
use crate::hydra;

const NPC_HYDRA_SCRIPT: u64 = 0x4000_000a_4fa1_4a24;
const ENC_HYDRA_SCRIPT: u64 = 0x4000_000a_4fa1_4a26;

/// The languages a string table is looked for in, in order.
const LANGUAGES: [&str; 3] = ["en-us", "fr-fr", "de-de"];

/// Script commands that give a character something to do besides fighting.
const STAGED: [&str; 7] = [
    "play conversation",
    "play ambush conversation",
    "set faction",
    "play animation",
    "queue animation",
    "set posture",
    "snap to posture",
];

/// Why a character is kept whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kept {
    /// The game's data has no such record, or it cannot be read.
    Unknown,
    /// Their record names a conversation of their own.
    Talks,
    /// A conversation names their record.
    InScene,
    /// They share a cast member's short record name or on-screen name.
    SameName,
    /// They have no on-screen name to compare.
    Nameless,
    /// Their own, their spawner's or their encounter's script stages them.
    Scripted,
}

/// Everyone the game's conversations name.
#[derive(Debug, Default)]
pub struct SceneCast {
    /// Records (`npc.…`), in lower case.
    records: HashSet<String>,
    /// The records' short names ([`actor_name`]).
    short: HashSet<String>,
    /// On-screen names, trimmed and in lower case.
    shown: HashSet<String>,
    /// The string tables read so far, for the names of those asked about.
    names: Mutex<Names>,
}

/// On-screen names, each string table read once.
#[derive(Debug, Default)]
struct Names {
    tables: HashMap<String, HashMap<u32, String>>,
}

impl Names {
    fn of(&mut self, install: &Install, fields: &[Field]) -> Option<String> {
        let (table, id) = fmt_swtor::cnv::string_ref(fields)?;
        let strings = self.tables.entry(table).or_insert_with_key(|table| {
            let short = table.strip_prefix("str.").unwrap_or(table);
            LANGUAGES
                .iter()
                .find_map(|lang| {
                    let bytes = install.read(&fmt_swtor::stb::path(lang, short))?.ok()?;
                    let mut out = HashMap::new();
                    for e in fmt_swtor::stb::read(&bytes).ok()? {
                        // The first entry of an id is its plain form.
                        out.entry((e.id >> 32) as u32)
                            .or_insert_with(|| plain(e.text));
                    }
                    Some(out)
                })
                .unwrap_or_default()
        });
        strings
            .get(&((id >> 32) as u32))
            .filter(|s| !s.is_empty())
            .cloned()
    }
}

fn plain(name: &str) -> String {
    name.trim().to_lowercase()
}

impl SceneCast {
    /// Reads every conversation. It takes a few seconds, so it belongs on a
    /// worker thread.
    pub fn read(install: &Install, catalog: &PrototypeCatalog) -> Self {
        let mut ids: HashSet<u64> = HashSet::new();
        let mut records: HashSet<String> = HashSet::new();
        for name in catalog.names_starting_with("cnv.") {
            // Some conversation records have no lines and name no one.
            let Ok((_, c)) = catalog.find_conversation(install, &name) else {
                continue;
            };
            ids.extend(
                c.nodes
                    .iter()
                    .flat_map(|n| [n.speaker, n.listener])
                    .flatten(),
            );
            ids.extend(c.default_speaker);
            ids.extend(
                c.stage_groups
                    .iter()
                    .flat_map(|g| g.npcs.iter().map(|(npc, _)| *npc)),
            );
            records.extend(c.cast.into_iter().map(|(_, fqn)| fqn));
        }
        let mut ids: Vec<u64> = ids
            .into_iter()
            .chain(
                records
                    .iter()
                    .filter_map(|r| catalog.id_by_name(install, r)),
            )
            .collect();
        ids.sort_unstable();
        ids.dedup();
        records.extend(
            catalog
                .names_by_ids(install, ids.iter().copied())
                .into_values(),
        );
        catalog.sort_by_bucket(&mut ids);
        let mut names = Names::default();
        let shown: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                let fields = catalog
                    .find_fields_by_id(install, *id, &[fmt_swtor::cnv::LINE])
                    .ok()?;
                names.of(install, &fields)
            })
            .collect();
        Self {
            names: Mutex::new(names),
            ..Self::new(records, shown)
        }
    }

    /// The cast with these records and on-screen names.
    pub fn new(
        records: impl IntoIterator<Item = String>,
        shown: impl IntoIterator<Item = String>,
    ) -> Self {
        let records: HashSet<String> = records
            .into_iter()
            .map(|r| r.to_ascii_lowercase())
            .filter(|r| r.starts_with("npc."))
            .collect();
        Self {
            short: records.iter().map(|r| actor_name(r)).collect(),
            records,
            shown: shown.into_iter().map(|s| plain(&s)).collect(),
            names: Mutex::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// How many records and how many on-screen names the cast has.
    pub fn len(&self) -> (usize, usize) {
        (self.records.len(), self.shown.len())
    }

    /// Whether a conversation names this character, and how. `shown` is
    /// their on-screen name.
    pub fn names(&self, record: &str, shown: Option<&str>) -> Option<Kept> {
        let record = record.to_ascii_lowercase();
        if self.records.contains(&record) {
            Some(Kept::InScene)
        } else if self.short.contains(&actor_name(&record)) {
            Some(Kept::SameName)
        } else {
            match shown.map(plain).filter(|s| !s.is_empty()) {
                None => Some(Kept::Nameless),
                Some(s) => self.shown.contains(&s).then_some(Kept::SameName),
            }
        }
    }

    /// Why the character `record` must be kept whole, or `None` when nothing
    /// in the game's records needs them after they fall. `spawner` and
    /// `encounter` are the records that placed them, when an area did.
    pub fn keeps(
        &self,
        install: &Install,
        catalog: &PrototypeCatalog,
        record: &str,
        spawner: Option<&str>,
        encounter: Option<&str>,
    ) -> Option<Kept> {
        // An empty cast means the conversations could not be read.
        if self.is_empty() {
            return Some(Kept::Unknown);
        }
        let Ok(fields) = catalog.fields_by_name(install, record) else {
            return Some(Kept::Unknown);
        };
        if field(&fields, NPC_CONVERSATION).is_some_and(names_something) {
            return Some(Kept::Talks);
        }
        let shown = match self.names.lock() {
            Ok(mut names) => names.of(install, &fields.fields),
            Err(_) => return Some(Kept::Unknown),
        };
        if let Some(why) = self.names(record, shown.as_deref()) {
            return Some(why);
        }
        let mut scripts = vec![script_of(field(&fields, NPC_HYDRA_SCRIPT))];
        for (record, id) in [(spawner, SPN_HYDRA_SCRIPT), (encounter, ENC_HYDRA_SCRIPT)] {
            // A spawner can go by its room name, which is no record's.
            if let Some(Ok(fields)) = record.map(|r| catalog.fields_by_name(install, r)) {
                scripts.push(script_of(field(&fields, id)));
            }
        }
        for id in scripts.into_iter().flatten() {
            let Ok((name, fields)) = catalog.fields_and_name_by_id(install, id) else {
                return Some(Kept::Unknown);
            };
            if stages_someone(&hydra::read(&name, &fields.fields)) {
                return Some(Kept::Scripted);
            }
        }
        None
    }
}

fn names_something(value: &Value) -> bool {
    match value {
        Value::Str(s) => !s.trim().is_empty(),
        Value::Ref(id) | Value::Ref2(id) => *id != 0,
        _ => true,
    }
}

fn script_of(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Ref(id) | Value::Ref2(id) => Some(*id).filter(|id| *id != 0),
        _ => None,
    }
}

/// Whether a script gives someone a scene: it handles a fight they survive,
/// or makes someone talk, change sides or act.
fn stages_someone(script: &hydra::Script) -> bool {
    script.events.iter().any(|event| {
        event.name.eq_ignore_ascii_case("On Survive Combat")
            || event
                .actions
                .iter()
                .chain(event.groups.iter().flat_map(|g| &g.actions))
                .any(|a| STAGED.iter().any(|s| a.name.eq_ignore_ascii_case(s)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cast() -> SceneCast {
        SceneCast::new(
            [
                "npc.location.korriban.class.sith_warrior.overseer_tremel".to_string(),
                "stg.location.korriban.tomb".to_string(),
            ],
            ["Overseer Tremel ".to_string()],
        )
    }

    #[test]
    fn a_scene_s_own_record_is_kept() {
        let record = "npc.location.korriban.class.sith_warrior.Overseer_Tremel";
        assert_eq!(cast().names(record, None), Some(Kept::InScene));
    }

    #[test]
    fn another_record_of_the_same_person_is_kept() {
        let by_record = "npc.location.korriban.mob.overseer_tremel";
        assert_eq!(cast().names(by_record, Some("X")), Some(Kept::SameName));
        let by_name = "npc.location.korriban.mob.tremel_fight";
        assert_eq!(
            cast().names(by_name, Some("overseer tremel")),
            Some(Kept::SameName)
        );
    }

    #[test]
    fn someone_without_a_name_is_kept_and_a_stranger_is_not() {
        let record = "npc.location.korriban.mob.tomb_raider";
        assert_eq!(cast().names(record, None), Some(Kept::Nameless));
        assert_eq!(cast().names(record, Some("  ")), Some(Kept::Nameless));
        assert_eq!(cast().names(record, Some("Tomb Raider")), None);
    }

    #[test]
    fn a_script_that_stages_someone_is_told_from_one_that_does_not() {
        let script = |event: &str, action: &str| hydra::Script {
            events: vec![hydra::Event {
                name: event.into(),
                groups: vec![hydra::Group {
                    actions: vec![hydra::Action {
                        name: action.into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(stages_someone(&script("On Death", "Play Conversation")));
        assert!(stages_someone(&script("On Survive Combat", "Wait")));
        assert!(!stages_someone(&script("On Death", "Set Quest State")));
    }
}
