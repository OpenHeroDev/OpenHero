//! Who would offer the player a mission now: the area's NPCs whose own
//! conversation, opened today, reaches a node granting a quest the
//! character doesn't hold ([`swtor_world::talk::offers`]). The map and the
//! minimap mark them as mission givers (`QuestNpcGrant`).
//!
//! Each NPC's conversation is read once, on a worker (reading one takes a
//! few milliseconds, and an area has dozens), and what it offers is weighed
//! again twice a second against the quest log as it changes.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, mpsc};

use bevy::prelude::*;
use fmt_swtor::cnv::Conversation;
use fmt_swtor::qst::Quest;

/// How often what each NPC offers is weighed again, in seconds.
const REWEIGH_SECS: f32 = 0.5;

/// A conversation and the quest records its conditions read.
struct Read {
    conversation: Conversation,
    quests: HashMap<u64, Quest>,
}

#[derive(Resource, Default)]
pub(crate) struct MissionGivers {
    /// Conversation spec -> what was read (`None`: it could not be).
    read: HashMap<String, Option<Arc<Read>>>,
    asked: HashSet<String>,
    from_worker: Option<Mutex<mpsc::Receiver<(String, Option<Read>)>>>,
    to_worker: Option<mpsc::Sender<String>>,
    /// Conversation spec -> the quests it offers now.
    offers: HashMap<String, Vec<u64>>,
    since: f32,
    /// Counts the changes to `offers`, so the map's NPC icons are worked
    /// out again only when what someone offers changed.
    generation: u64,
}

impl MissionGivers {
    /// Goes up each time what any NPC offers changes.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// The missions `npc` would offer now.
    pub(crate) fn offers(&self, npc: &viewer::Npc) -> &[u64] {
        npc.conversation
            .as_ref()
            .and_then(|c| self.offers.get(c))
            .map_or(&[], Vec::as_slice)
    }
}

/// The conversation class and gender the player's talk uses.
fn player_class() -> (String, bool) {
    let class = viewer::run_env::var("OPENHERO_CLASS")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "jedi_knight".into());
    let female = viewer_talk::player_female();
    (class, female)
}

pub(crate) fn update_mission_givers(
    game: Res<crate::Game>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    time: Res<Time>,
    index: Option<Res<crate::QuestIndex>>,
    mut givers: ResMut<MissionGivers>,
) {
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return;
    };
    // One worker reads every conversation asked for, in turn.
    if givers.to_worker.is_none() {
        let (ask, asked) = mpsc::channel::<String>();
        let (send, got) = mpsc::channel();
        let (install, catalog) = (install.0.clone(), catalog.0.clone());
        std::thread::spawn(move || {
            while let Ok(spec) = asked.recv() {
                let read = catalog
                    .find_conversation(&install, &spec)
                    .ok()
                    .map(|(_, c)| {
                        let wanted = swtor_world::talk::quests_named(&c);
                        let quests = catalog.objects(&install, &wanted).quests;
                        Read {
                            conversation: c,
                            quests,
                        }
                    });
                if send.send((spec, read)).is_err() {
                    break;
                }
            }
        });
        givers.to_worker = Some(ask);
        givers.from_worker = Some(Mutex::new(got));
    }
    let wanted: Vec<String> = game
        .npcs
        .iter()
        .filter_map(|n| n.conversation.as_ref())
        .filter(|c| !givers.asked.contains(*c))
        .cloned()
        .collect();
    for spec in wanted {
        // Two NPCs can share one conversation, which is read once.
        if !givers.asked.insert(spec.clone()) {
            continue;
        }
        if let Some(ask) = &givers.to_worker {
            let _ = ask.send(spec);
        }
    }
    let done: Vec<_> = givers
        .from_worker
        .as_ref()
        .and_then(|m| m.lock().ok())
        .map(|got| got.try_iter().collect())
        .unwrap_or_default();
    let arrived = !done.is_empty();
    for (spec, read) in done {
        givers.read.insert(spec, read.map(Arc::new));
    }
    if arrived && givers.read.len() == givers.asked.len() {
        let unread = givers.read.values().filter(|r| r.is_none()).count();
        info!(
            "mission givers: {} NPC conversations read ({unread} could not be)",
            givers.read.len()
        );
    }
    givers.since += time.delta_secs();
    if !arrived && givers.since < REWEIGH_SECS {
        return;
    }
    givers.since = 0.0;
    let (class, female) = player_class();
    let log = &game.world.quests;
    let offers: HashMap<String, Vec<u64>> = game
        .npcs
        .iter()
        .filter(|n| !n.phased_out)
        .filter_map(|n| {
            let spec = n.conversation.as_ref()?;
            let read = givers.read.get(spec)?.as_ref()?;
            let quests =
                swtor_world::talk::offers(&read.conversation, &read.quests, log, &class, female);
            (!quests.is_empty()).then(|| (spec.clone(), quests))
        })
        .collect();
    if offers != givers.offers {
        let label = |q: u64| {
            index
                .as_deref()
                .and_then(|i| i.missions.as_ref()?.get(q))
                .map_or_else(|| format!("{q:016x}"), |m| m.label().to_string())
        };
        let mut who: Vec<String> = game
            .npcs
            .iter()
            .filter_map(|n| {
                let quests = offers.get(n.conversation.as_ref()?)?;
                let names: Vec<String> = quests.iter().map(|q| label(*q)).collect();
                Some(format!("{}: {}", n.name, names.join(" / ")))
            })
            .collect();
        who.sort_unstable();
        who.dedup();
        info!(
            "mission givers: {} offering ({})",
            who.len(),
            who.join("; ")
        );
        givers.generation += 1;
    }

    givers.offers = offers;
}
