//! Conversations in the viewer: find one in the install, read the quests
//! it checks, and pick where it starts from the player's quest log.
//! Reports node numbers and speakers; no dialogue text is shown yet.

use fmt_swtor::cnv::Conversation;
use fmt_swtor::qst::Quest;
use std::collections::HashMap;

/// A conversation by name (`cnv....`) or by 16-hex-digit id.
pub fn find_conversation(
    install: &tor_vfs::Install,
    spec: &str,
) -> Result<(String, Conversation), String> {
    use fmt_swtor::gom::prototype;
    let decode = |bytes: &[u8]| -> Option<(String, Conversation)> {
        let node = prototype::read(bytes).ok()?;
        let c = fmt_swtor::cnv::read(&node.decode().ok()?)?;
        Some((node.name.to_string(), c))
    };
    if spec.len() == 16
        && let Ok(id) = u64::from_str_radix(spec, 16)
    {
        let path = format!("/resources/systemgenerated/prototypes/{id}.node");
        let bytes = install
            .read(&path)
            .ok_or("no such conversation in the install")?
            .map_err(|e| e.to_string())?;
        return decode(&bytes).ok_or_else(|| "not a conversation".to_string());
    }
    for (h, _) in install.iter() {
        let Some(Ok(head)) = install.read_hash_prefix(*h, 4) else {
            continue;
        };
        if &head[..] != prototype::MAGIC {
            continue;
        }
        let Some(Ok(bytes)) = install.read_hash(*h) else {
            continue;
        };
        if let Ok(node) = prototype::read(&bytes)
            && node.name == spec
        {
            return decode(&bytes).ok_or_else(|| "not a conversation".to_string());
        }
    }
    Err("no such conversation in the install".into())
}

/// The conversation for a spawner name. A spawner carries only its short
/// name, so match it against the last part of a conversation's name, then
/// against any whole part of it. The closest match wins.
pub fn find_conversation_for_npc(
    install: &tor_vfs::Install,
    npc: &str,
) -> Result<(String, Conversation), String> {
    use fmt_swtor::gom::prototype;
    let needle = npc.rsplit('.').next().unwrap_or(npc).to_ascii_lowercase();
    if needle.is_empty() {
        return Err("the spawner has no name".into());
    }
    let mut best: Option<(u8, String, Conversation)> = None;
    for (h, _) in install.iter() {
        let Some(Ok(head)) = install.read_hash_prefix(*h, 4) else {
            continue;
        };
        if &head[..] != prototype::MAGIC {
            continue;
        }
        let Some(Ok(bytes)) = install.read_hash(*h) else {
            continue;
        };
        let Ok(node) = prototype::read(&bytes) else {
            continue;
        };
        let name = node.name.to_ascii_lowercase();
        let score = if name == needle {
            3
        } else if name.ends_with(&format!(".{needle}")) {
            2
        } else if name.split('.').any(|part| part == needle) {
            1
        } else {
            continue;
        };
        let Some(conversation) = node.decode().ok().and_then(|f| fmt_swtor::cnv::read(&f)) else {
            continue;
        };
        if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
            best = Some((score, node.name.to_string(), conversation));
            if score == 3 {
                break;
            }
        }
    }
    best.map(|(_, name, c)| (name, c))
        .ok_or_else(|| format!("no conversation for {npc}"))
}

/// What [`read_objects`] finds for the objects asked about.
#[derive(Debug, Default)]
pub struct Objects {
    pub quests: HashMap<u64, Quest>,
    /// Internal names (`npc.companion...`).
    pub names: HashMap<u64, String>,
    /// On-screen names, as string references (table, id).
    pub display: HashMap<u64, (String, u64)>,
}

/// The quests among `wanted`, and the names of every object among `wanted`,
/// read from the install's buckets.
pub fn read_objects(install: &tor_vfs::Install, wanted: &[u64]) -> Objects {
    use fmt_swtor::gom::bucket;
    let mut out = Objects::default();
    for (h, _) in install.iter() {
        let Some(Ok(head)) = install.read_hash_prefix(*h, 4) else {
            continue;
        };
        if &head[..] != bucket::MAGIC {
            continue;
        }
        let Some(Ok(bytes)) = install.read_hash(*h) else {
            continue;
        };
        for n in bucket::read(&bytes).unwrap_or_default() {
            if !wanted.contains(&n.id) {
                continue;
            }
            out.names.insert(n.id, n.name.to_string());
            let Ok(f) = n.decode() else { continue };
            if let Some(r) = fmt_swtor::cnv::string_ref(&f.fields) {
                out.display.insert(n.id, r);
            }
            if n.kind() == "qst"
                && let Some(q) = fmt_swtor::qst::read(&f)
            {
                out.quests.insert(n.id, q);
            }
        }
    }
    out
}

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

/// Where the conversation starts for a player with this quest log.
pub fn start(
    c: &Conversation,
    quests: &HashMap<u64, Quest>,
    log: &sim::quests::Log,
) -> Option<i64> {
    c.start(&|q| {
        let step = log.step(q)?;
        Some(
            quests
                .get(&q)
                .map(|quest| quest.states_at(step))
                .unwrap_or_default(),
        )
    })
    .map(|n| n.id)
}

/// Playing a conversation: the node it is at and what can follow.
#[derive(Debug, Clone)]
pub struct Walk {
    pub conversation: Conversation,
    pub at: Option<i64>,
}

/// A reply as the wheel shows it: one line, short enough not to run into
/// the next wedge. SWTOR keeps a separate short option string
/// (`LocalizedOptionText`); the cnv reader does not decode that field yet,
/// so this trims the spoken line at a word boundary until it does.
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
        Walk {
            conversation,
            at: Some(start),
        }
    }

    pub fn node(&self) -> Option<&fmt_swtor::cnv::Node> {
        self.conversation.node(self.at?)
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
    /// them, or a single line of the player's own. A single silent player
    /// node (no line) is just passed through with Space.
    pub fn is_choice(&self) -> bool {
        let o = self.options();
        o.len() > 1 || o.iter().any(|n| n.speaker.is_none() && n.line.is_some())
    }

    /// Follow option `i` (0-based); the end of the conversation when there
    /// is none. False if `i` is not an option.
    pub fn pick(&mut self, i: usize) -> bool {
        let options = self.options();
        if options.is_empty() {
            self.at = None;
            return true;
        }
        match options.get(i) {
            Some(n) => {
                self.at = Some(n.id);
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

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::cnv::{Node, QuestCondition};
    use fmt_swtor::qst::{Branch, Step, Task};

    #[test]
    fn the_log_picks_the_start() {
        let quest_id = 0xe000_0000_0000_00aa;
        let step = |number, state| Step {
            number,
            tasks: vec![Task {
                id: None,
                state: Some(state),
            }],
        };
        let quest = Quest {
            branches: vec![Branch {
                number: 1,
                steps: vec![step(1, 10), step(2, 20)],
            }],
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
        };
        let quests = HashMap::from([(quest_id, quest)]);
        let mut log = sim::quests::Log::default();
        assert_eq!(quests_checked(&conv), [quest_id]);
        assert_eq!(
            start(&conv, &quests, &log),
            Some(1),
            "no quest: the plain start"
        );
        log.take(quest_id);
        assert_eq!(
            start(&conv, &quests, &log),
            Some(1),
            "step 1 is not the one"
        );
        log.set_step(quest_id, 2);
        assert_eq!(
            start(&conv, &quests, &log),
            Some(2),
            "step 2 opens the main node"
        );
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
        }
    }

    #[test]
    fn wheel_text_stays_short_and_whole_worded() {
        assert_eq!(wheel_text("I should go."), "I should go.");
        assert_eq!(
            wheel_text("Welcome back, Master Jedi. The ship is fueled."),
            "Welcome back, Master Jedi. The…"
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
        };
        let mut w = Walk::new(conv, 1);
        assert!(!w.is_choice(), "one silent player node: Space continues");
        assert!(w.pick(0));
        assert!(
            w.is_choice(),
            "one spoken player line: still the player's to pick"
        );
    }
}
