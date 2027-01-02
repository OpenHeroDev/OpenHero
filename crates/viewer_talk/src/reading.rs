//! What a conversation needs from the install before it opens: its nodes, its
//! texts, the names of its people, its stage and which voice files there are.
//!
//! All of it takes up to half a second to read. A worker reads it for the
//! person that the player walks up to ([`TalkAhead`]), so that the game does
//! not stand still when the talk opens.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use bevy::prelude::Resource;
use bevy::tasks::{Task, block_on};
use fmt_swtor::cnv::Conversation;
use swtor_world::catalog::Objects;
use viewer::talk::{PrototypeCatalog, StageToPlace};

use crate::{active_lang, conversation_class, generic_lines, lines_of, node_lines};
use crate::{player_female, resolve_strings, shows_text};

/// A conversation as the install has it.
pub(crate) struct Reading {
    pub(crate) name: String,
    pub(crate) conversation: Conversation,
    /// Its quests and its people.
    pub(crate) objects: Objects,
    /// Read later for a conversation that may have no line to start from.
    texts: Option<Texts>,
    /// How long each part took, for the log.
    pub(crate) took: Vec<(&'static str, f32)>,
}

/// What a conversation needs once it has a line to start from.
pub(crate) struct Texts {
    pub(crate) lines: HashMap<i64, String>,
    pub(crate) wheel_lines: HashMap<i64, String>,
    /// The replies that the player says with a line of their class.
    pub(crate) generic: HashMap<i64, i64>,
    /// The voice file for those, and whether the install has it.
    pub(crate) generic_bank: (String, bool),
    pub(crate) speakers: HashMap<u64, String>,
    pub(crate) speaker_fqns: HashMap<u64, String>,
    /// How many speakers there are, and how many have a name to show.
    pub(crate) asked: usize,
    pub(crate) named: usize,
    /// The conversation's own voice file, and whether the install has it.
    pub(crate) bank: (String, bool),
    pub(crate) stage: Result<StageToPlace, String>,
}

impl Reading {
    /// The conversation `spec` with its quests and people.
    pub(crate) fn new(
        install: &tor_vfs::Install,
        catalog: &PrototypeCatalog,
        spec: &str,
    ) -> Result<Self, String> {
        let start = Instant::now();
        let (name, c) = catalog.find_conversation(install, spec)?;
        let found = start.elapsed();
        let mut wanted = viewer::talk::quests_checked(&c);
        wanted.extend(c.nodes.iter().filter_map(|n| n.speaker));
        // The quests whose variables its conditions read, for their starting
        // values (a quest's constants).
        let mut read: Vec<u64> = c
            .nodes
            .iter()
            .flat_map(|n| fmt_swtor::cnv::condition_references(&n.condition))
            .filter(|&r| fmt_swtor::cnv::player_term(r, "", false).is_none())
            .map(viewer::talk::quest_of_variable)
            .filter(|q| !wanted.contains(q))
            .collect();
        read.sort_unstable();
        read.dedup();
        wanted.extend(read);
        let objects = catalog.objects(install, &wanted);
        let people = start.elapsed() - found;
        Ok(Self {
            name,
            conversation: c,
            objects,
            texts: None,
            took: vec![
                ("nodes", found.as_secs_f32() * 1000.0),
                ("quests and people", people.as_secs_f32() * 1000.0),
            ],
        })
    }

    /// Its texts, which are read now unless a worker did so before.
    pub(crate) fn texts(
        &mut self,
        install: &tor_vfs::Install,
        catalog: &PrototypeCatalog,
        class: &str,
        female: bool,
    ) -> Texts {
        let read = self.texts.take();
        read.unwrap_or_else(|| self.read_texts(install, catalog, class, female))
    }

    fn read_texts(
        &mut self,
        install: &tor_vfs::Install,
        catalog: &PrototypeCatalog,
        class: &str,
        female: bool,
    ) -> Texts {
        let c = &self.conversation;
        let mut last = Instant::now();
        let took = &mut self.took;
        let mut mark = |part: &'static str| {
            took.push((part, last.elapsed().as_secs_f32() * 1000.0));
            last = Instant::now();
        };
        let (lang, show_text) = (active_lang(), shows_text());
        let on_hand = |path: String| {
            let there = install.content_key(tor_vfs::hash::game_path_hash(&path));
            (path, there.is_some())
        };
        let (mut lines, wheel_lines) = node_lines(install, c, show_text);
        mark("lines");
        // Replies the player says with a shared generic line: the class's
        // wording is the subtitle (unless the reply has its own) and the
        // class's generic bank holds the voice.
        let mut generic = HashMap::new();
        if c.nodes.iter().any(|n| n.player && n.generic.is_some())
            && let Some(all) = generic_lines(catalog, install)
        {
            let said: Vec<_> = c
                .nodes
                .iter()
                .filter(|n| n.player)
                .filter_map(|n| {
                    let said = fmt_swtor::cnv::generic_line(all, n.generic?, class, female)?;
                    Some((n.id, said))
                })
                .collect();
            let (said_lines, _) = lines_of(install, said.iter().map(|(_, s)| *s), show_text);
            for (reply, said) in said {
                generic.insert(reply, said.id);
                if !lines.contains_key(&reply)
                    && let Some(text) = said_lines.get(&said.id)
                {
                    lines.insert(reply, text.clone());
                }
            }
            mark("lines of the class");
        }
        // On-screen names from the install's string tables when text is
        // shown; the internal name's last part otherwise.
        let mut speaker_fqns = self.objects.names.clone();
        swtor_story::cutscene::name_from_cast(c, &mut speaker_fqns);
        let mut speakers: HashMap<u64, String> = speaker_fqns
            .iter()
            .map(|(k, v)| (*k, v.rsplit('.').next().unwrap_or(v).to_string()))
            .collect();
        let asked: HashSet<u64> = c.nodes.iter().filter_map(|n| n.speaker).collect();
        let mut tables: HashMap<&str, Vec<(u64, u64)>> = HashMap::new();
        for (id, (table, string)) in &self.objects.display {
            if asked.contains(id) {
                tables.entry(table).or_default().push((*id, *string));
            }
        }
        let mut named = 0;
        for (table, people) in tables {
            let names = resolve_strings(install, table, people.iter().map(|(_, s)| *s));
            for ((id, _), name) in people.iter().zip(names) {
                let Some(name) = name else { continue };
                named += 1;
                if show_text {
                    speakers.insert(*id, name);
                }
            }
        }
        mark("names");
        let stage = viewer::talk::read_stage(catalog, install, c);
        mark("stage");
        Texts {
            lines,
            wheel_lines,
            generic,
            generic_bank: on_hand(fmt_swtor::cnv::generic_bank_path(&lang, class, female)),
            speakers,
            speaker_fqns,
            asked: asked.len(),
            named,
            bank: on_hand(fmt_swtor::cnv::voice_bank_path(&lang, &self.name)),
            stage,
        }
    }
}

/// The conversation of the person that the player walks up to. A worker reads
/// it before the player talks to them.
#[derive(Resource, Default)]
pub struct TalkAhead {
    of: Option<Wanted>,
    reading: Option<Task<Option<Reading>>>,
}

/// What a worker's reading holds for. The texts of the player's replies go by
/// class and gender, and an addon can replace any file.
#[derive(PartialEq)]
struct Wanted {
    conversation: String,
    class: String,
    female: bool,
    addons: Vec<(String, u64)>,
}

impl Wanted {
    fn new(game: &viewer::Game, conversation: &str, install: &tor_vfs::Install) -> Self {
        Self {
            conversation: conversation.to_string(),
            class: conversation_class(game),
            female: player_female(),
            addons: install.addons(),
        }
    }
}

impl TalkAhead {
    /// Has a worker read `conversation`, unless it did so before or still
    /// reads another one.
    pub fn read(
        &mut self,
        game: &viewer::Game,
        conversation: &str,
        install: &Arc<tor_vfs::Install>,
        catalog: &Arc<PrototypeCatalog>,
    ) {
        if self
            .reading
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        let wanted = Wanted::new(game, conversation, install);
        if self.of.as_ref() == Some(&wanted) {
            return;
        }
        let (install, catalog) = (install.clone(), catalog.clone());
        let (spec, class) = (wanted.conversation.clone(), wanted.class.clone());
        let female = wanted.female;
        self.of = Some(wanted);
        // The game stands still for it when the talk opens before it is read, so
        // it does not queue behind what the shared threads do.
        self.reading = Some(viewer::loaders::pool().spawn(async move {
            let mut reading = Reading::new(&install, &catalog, &spec).ok()?;
            let texts = reading.read_texts(&install, &catalog, &class, female);
            reading.texts = Some(texts);
            Some(reading)
        }));
    }

    /// What the worker read for `conversation`. It waits for the worker when
    /// that is still at it, because it started earlier than the game could
    /// now.
    pub(crate) fn take(
        &mut self,
        game: &viewer::Game,
        conversation: &str,
        install: &tor_vfs::Install,
    ) -> Option<Reading> {
        if self.of.as_ref()? != &Wanted::new(game, conversation, install) {
            return None;
        }
        self.of = None;
        block_on(self.reading.take()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::tasks::{AsyncComputeTaskPool, TaskPoolBuilder};
    use fmt_swtor::cnv;
    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use fmt_swtor::gom::write::{bucket_of, bucket_record};
    use tor_vfs::{hash, myp};

    fn fields(values: Vec<(u64, Value)>) -> Vec<Field> {
        let field = |(id, value)| Field { id, kind: 0, value };
        values.into_iter().map(field).collect()
    }

    /// What a record says in string `id` of `table`.
    fn says(table: &str, id: i64) -> (u64, Value) {
        let string = fields(vec![
            (cnv::LINE_TABLE, Value::Str(table.into())),
            (cnv::LINE_STRING, Value::Int(id)),
        ]);
        let strings = vec![(Value::Str("text".into()), Value::Object(string))];
        (cnv::LINE, Value::Map(strings))
    }

    fn next(nodes: &[i64]) -> (u64, Value) {
        let nodes = nodes.iter().map(|n| Value::Int(*n)).collect();
        (cnv::NEXT, Value::List(nodes))
    }

    /// A record of a conversation with these nodes, which starts at the first.
    fn conversation(id: u64, name: &str, nodes: Vec<(i64, Vec<(u64, Value)>)>) -> Vec<u8> {
        let root = fields(vec![next(&[nodes[0].0])]);
        let node = |(id, mut values): (i64, Vec<(u64, Value)>)| {
            values.push((cnv::NODE_ID, Value::Int(id)));
            (Value::Int(id), Value::Object(fields(values)))
        };
        let nodes = nodes.into_iter().map(node).collect();
        record(
            id,
            name,
            vec![
                (cnv::NODES, Value::Map(nodes)),
                (cnv::ROOT, Value::Object(root)),
            ],
        )
    }

    fn record(id: u64, name: &str, values: Vec<(u64, Value)>) -> Vec<u8> {
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: fields(values),
        };
        bucket_record(id, name, &fields)
    }

    fn string_table(texts: &[(u64, &str)]) -> Vec<u8> {
        let mut out = vec![1, 0, 0];
        out.extend((texts.len() as u32).to_le_bytes());
        let mut offset = 7 + 26 * texts.len();
        for (id, text) in texts {
            let length = (text.len() as u32).to_le_bytes();
            out.extend(id.to_le_bytes());
            out.extend([0; 6]);
            out.extend(length);
            out.extend((offset as u32).to_le_bytes());
            out.extend(length);
            offset += text.len();
        }
        out.extend(texts.iter().flat_map(|(_, text)| text.bytes()));
        out
    }

    const SOMEBODY: u64 = 22;
    /// Somebody's name, and the title that comes with it.
    const NAME: u64 = (7 << 32) | 5;
    const TITLE: u64 = (7 << 32) | 6;

    /// An install with one conversation. Somebody says a line, and the player
    /// answers with a reply of its own or with a line of their class.
    fn install(dir: &std::path::Path) -> tor_vfs::Install {
        let player = || (cnv::PLAYER_NODE, Value::Bool(true));
        let talk = vec![
            (
                1,
                vec![
                    (cnv::SPEAKER, Value::Ref(SOMEBODY)),
                    says("str.cnv.test.talk", 101),
                    next(&[2, 3]),
                ],
            ),
            (2, vec![player(), says("str.cnv.test.talk", 102), next(&[])]),
            (
                3,
                vec![player(), (cnv::GENERIC_NODE, Value::Int(57)), next(&[])],
            ),
        ];
        let of_classes = vec![
            (57, vec![next(&[58])]),
            (58, vec![says("str.cnv.misc.generic_lines", 201), next(&[])]),
        ];
        let bucket = bucket_of(&[
            conversation(31, "cnv.test.talk", talk),
            conversation(32, cnv::GENERIC_LINES, of_classes),
            record(
                SOMEBODY,
                "npc.test.somebody",
                vec![says("str.npc", NAME as i64)],
            ),
        ]);
        let texts = |table| hash::file_hash(&fmt_swtor::stb::path("en-us", table));
        let voices = cnv::voice_bank_path("en-us", "cnv.test.talk");
        let own = [(101, "Hello"), (102, "I am well"), (102, "Well"), (9, "-")];
        let archive = myp::build(&[
            (
                hash::file_hash("/resources/test/bucket.pbuk"),
                &bucket,
                false,
            ),
            (texts("cnv.test.talk"), &string_table(&own), false),
            (
                texts("cnv.misc.generic_lines"),
                &string_table(&[(200, "No"), (201, "What is it?")]),
                false,
            ),
            (
                texts("npc"),
                &string_table(&[(TITLE, "Trainer"), (NAME, "Somebody"), (8 << 32, "Else")]),
                false,
            ),
            (hash::file_hash(&voices), &fmt_swtor::acb::build(&[]), false),
        ]);
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        std::fs::write(dir.join("Assets/test_1.tor"), archive).unwrap();
        let install = tor_vfs::Install::open(dir).unwrap();
        install.set_override_dir(None);
        install
    }

    #[test]
    fn a_talk_that_a_worker_read_is_the_same_as_one_read_now() {
        // Something long is on every shared thread meanwhile.
        let shared =
            AsyncComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(1).build());
        let (go_on, wait) = std::sync::mpsc::channel::<()>();
        let wait = Arc::new(std::sync::Mutex::new(wait));
        let long: Vec<_> = (0..shared.thread_num())
            .map(|_| {
                let wait = wait.clone();
                shared.spawn(async move {
                    let _ = wait.lock().map(|wait| wait.recv());
                })
            })
            .collect();
        let dir = std::env::temp_dir().join(format!("openhero-reading-{}", std::process::id()));
        let install = Arc::new(install(&dir));
        let catalog = Arc::new(PrototypeCatalog::new(&install));
        let spec = "cnv.test.talk";
        let open = |ahead: Option<&mut TalkAhead>| {
            let mut game = openhero_state::new_game(true);
            crate::open_npc_conversation_ahead(
                &mut game,
                "Somebody",
                Some(spec),
                Some(&*install),
                Some(&*catalog),
                ahead,
            );
            let log = game.log.join("\n");
            game.talk
                .unwrap_or_else(|| panic!("it did not open: {log}"))
        };

        let now = open(None);
        assert_eq!(now.walk.at, Some(1));
        assert_eq!(now.npc.as_deref(), Some("Somebody"));
        assert_eq!(now.lines[&1], "(line 101, 5 characters)");
        assert_eq!(now.lines[&2], "(line 102, 9 characters)");
        assert_eq!(now.wheel_lines[&2], "(reply 102, 4 characters)");
        assert_eq!(now.lines[&3], "(line 201, 11 characters)");
        assert_eq!(now.generic[&3], 58);
        assert_eq!(now.speakers[&SOMEBODY], "somebody");
        assert_eq!(now.bank, Some(cnv::voice_bank_path("en-us", spec)));
        assert_eq!(now.generic_bank, None, "the install lacks that file");

        let game = openhero_state::new_game(true);
        let mut ahead = TalkAhead::default();
        ahead.read(&game, spec, &install, &catalog);
        assert!(ahead.take(&game, "cnv.test.other", &install).is_none());
        let then = open(Some(&mut ahead));
        assert!(ahead.take(&game, spec, &install).is_none(), "it was used");
        assert_eq!(then.walk.at, now.walk.at);
        assert_eq!(then.lines, now.lines);
        assert_eq!(then.wheel_lines, now.wheel_lines);
        assert_eq!(then.generic, now.generic);
        assert_eq!(then.speakers, now.speakers);
        assert_eq!(then.speaker_fqns, now.speaker_fqns);
        assert_eq!((then.bank, then.generic_bank), (now.bank, now.generic_bank));

        // Somebody without a talk of that name opens nothing.
        ahead.read(&game, "cnv.test.other", &install, &catalog);
        assert!(ahead.take(&game, "cnv.test.other", &install).is_none());
        drop(go_on);
        for task in long {
            block_on(task);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_come_in_the_order_they_are_asked_for() {
        let dir = std::env::temp_dir().join(format!("openhero-names-{}", std::process::id()));
        let install = install(&dir);
        let ids = [NAME, 9 << 32, TITLE, (7 << 32) | 1, 8 << 32];
        let names = resolve_strings(&install, "str.npc", ids);
        let names: Vec<_> = names.iter().map(|n| n.as_deref()).collect();
        // The fourth has no text of its own, so it gets the first of the same
        // owner.
        let expected = [
            Some("Somebody"),
            None,
            Some("Trainer"),
            Some("Trainer"),
            Some("Else"),
        ];
        assert_eq!(names, expected);
        assert_eq!(resolve_strings(&install, "str.missing", [NAME]), [None]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
