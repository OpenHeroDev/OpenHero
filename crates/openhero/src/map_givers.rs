//! Who would offer the player a mission now: the area's NPCs whose own
//! conversation, opened today, reaches a node granting a quest the
//! character doesn't hold ([`swtor_world::talk::offers`]). The map and the
//! minimap mark them as mission givers (`QuestNpcGrant`).
//!
//! Each NPC's conversation is read once, on a worker (reading one takes a
//! few milliseconds, and an area has dozens), and what it offers is weighed
//! again twice a second against the quest log as it changes.
//!
//! A mission's steps can show and hide the person who gives it, as Landing
//! Party does with Skavak. Once the player has given such a mission up, nobody
//! would be left to give it again. So that person stays in sight
//! ([`MissionGivers::stays`]).

use std::collections::{BTreeSet, HashMap, HashSet};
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
    /// The missions it can give.
    gives: HashSet<u64>,
}

#[derive(Resource, Default)]
pub(crate) struct MissionGivers {
    /// Conversation spec -> what was read (`None`: it could not be).
    read: HashMap<String, Option<Arc<Read>>>,
    asked: HashSet<String>,
    from_worker: Option<Mutex<mpsc::Receiver<(String, Option<Read>)>>>,
    to_worker: Option<mpsc::Sender<String>>,
    /// An NPC's spawner -> the quests they offer now.
    offers: HashMap<String, Vec<u64>>,
    since: f32,
    /// Counts the changes to `offers`, so the map's NPC icons are worked
    /// out again only when what someone offers changed.
    generation: u64,
    /// The spawners of the NPCs who stay in sight.
    staying: BTreeSet<String>,
    /// Counts the changes to `staying`.
    stays_changed: u64,
}

impl MissionGivers {
    /// Goes up each time what any NPC offers changes.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// The missions `npc` would offer now.
    pub(crate) fn offers(&self, npc: &viewer::Npc) -> &[u64] {
        self.offers.get(&npc.record).map_or(&[], Vec::as_slice)
    }

    /// Whether the NPC of the spawner `record` stays in sight, whatever the
    /// player's missions say of them, to give back a mission that the player
    /// gave up.
    pub(crate) fn stays(&self, record: &str) -> bool {
        self.staying.contains(record)
    }

    /// Goes up each time someone else stays in sight.
    pub(crate) fn stays_changed(&self) -> u64 {
        self.stays_changed
    }
}

/// The spawners of the people who stay in sight: those the player's missions
/// would hide, though nobody else here can give back a mission that the player
/// gave up. `gives_back` are such missions of a person, and `staying` are the
/// spawners that stayed in sight until now.
///
/// The same person can have several spawners in an area, of which a mission
/// shows one at a time. The ones that are `there` while the player holds the
/// mission go first.
fn who_stays(
    npcs: &[viewer::Npc],
    staying: &BTreeSet<String>,
    gives_back: &dyn Fn(&viewer::Npc) -> Vec<u64>,
    there: &dyn Fn(&str, u64) -> bool,
) -> BTreeSet<String> {
    let givers = npcs.iter().map(|n| (n, gives_back(n)));
    let (hidden, in_sight): (Vec<_>, Vec<_>) = givers
        .filter(|(_, quests)| !quests.is_empty())
        .partition(|(n, _)| n.phased_out || staying.contains(&n.record));
    let quests_of = |givers: &[(&viewer::Npc, Vec<u64>)]| -> BTreeSet<u64> {
        givers
            .iter()
            .flat_map(|(_, quests)| quests.clone())
            .collect()
    };
    let mut out = BTreeSet::new();
    for quest in quests_of(&hidden).difference(&quests_of(&in_sight)) {
        let (shown, others): (Vec<&str>, Vec<&str>) = hidden
            .iter()
            .filter(|(_, quests)| quests.contains(quest))
            .map(|(n, _)| n.record.as_str())
            .partition(|spawner| there(spawner, *quest));
        let stay = if shown.is_empty() { others } else { shown };
        out.extend(stay.into_iter().map(String::from));
    }
    out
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
                            gives: swtor_world::talk::missions_given(&c),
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
    let first = |n: &viewer::Npc| crate::story::missions_of_intro(&n.name, log);
    let read_of = |n: &viewer::Npc| givers.read.get(n.conversation.as_ref()?)?.as_ref();
    let offered = |n: &viewer::Npc| {
        let read = read_of(n)?;
        let (c, quests) = (&read.conversation, &read.quests);
        Some(swtor_world::talk::offers(c, quests, log, &class, female))
    };
    let offers: HashMap<String, Vec<u64>> = game
        .npcs
        .iter()
        .filter(|n| !n.phased_out)
        .filter_map(|n| {
            let quests = Some(first(n)).filter(|q| !q.is_empty());
            let quests = quests.or_else(|| offered(n))?;
            (!quests.is_empty()).then(|| (n.record.clone(), quests))
        })
        .collect();
    let missions = index.as_deref().and_then(|i| i.missions.as_ref());
    let abandoned: Vec<u64> = log.abandoned().collect();
    let gives_back = |n: &viewer::Npc| {
        let mut quests = first(n);
        // Few people gave one of them, so only theirs are weighed.
        let gave = |q: &u64| read_of(n).is_some_and(|read| read.gives.contains(q));
        if quests.is_empty() && abandoned.iter().any(gave) {
            quests = offered(n).unwrap_or_default();
            quests.retain(|q| abandoned.contains(q));
        }
        quests
    };
    let there = |spawner: &str, quest: u64| {
        let mut held = log.clone();
        missions.is_some_and(|m| {
            m.grant(&mut held, quest).is_some() && m.phase(spawner, &held) == Some(true)
        })
    };
    let staying = who_stays(&game.npcs, &givers.staying, &gives_back, &there);
    if staying != givers.staying {
        info!("mission givers: these stay in sight to give a mission back: {staying:?}");
        givers.staying = staying;
        givers.stays_changed += 1;
    }
    if offers != givers.offers {
        let label = |q: u64| {
            missions
                .and_then(|m| m.get(q))
                .map_or_else(|| format!("{q:016x}"), |m| m.label().to_string())
        };
        let mut who: Vec<String> = game
            .npcs
            .iter()
            .filter_map(|n| {
                let quests = offers.get(&n.record)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mission_markers::sync_phase_visibility;
    use sim::quests::Log;
    use swtor_world::quests::{Mission, MissionStep, MissionTask, Missions};

    const TALK: &str = "cnv.test.skavak";

    fn npc(name: &str, phased_out: bool) -> viewer::Npc {
        viewer::Npc {
            name: name.into(),
            record: format!("spn.test.{name}"),
            position: [0; 3],
            conversation: Some(TALK.into()),
            screen_name: None,
            phased_out,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        }
    }

    #[test]
    fn only_people_without_a_stand_in_stay_in_sight() {
        let gives_back = |n: &viewer::Npc| match n.name.as_str() {
            "skavak" | "skavak_at_the_door" => vec![1],
            "corso" => vec![2],
            _ => vec![],
        };
        let there = |spawner: &str, _: u64| spawner == "spn.test.skavak_at_the_door";
        let stay = |npcs: &[viewer::Npc], staying: &[&str]| -> Vec<String> {
            let staying = staying.iter().map(|s| s.to_string()).collect();
            let stay = who_stays(npcs, &staying, &gives_back, &there);
            stay.into_iter().collect()
        };
        assert!(stay(&[npc("risha", true)], &[]).is_empty());
        assert!(stay(&[npc("corso", false)], &[]).is_empty());
        let corso = ["spn.test.corso"];
        assert_eq!(stay(&[npc("corso", true)], &[]), corso);
        assert_eq!(stay(&[npc("corso", false)], &corso), corso);
        // Of one person's two spawners, the one the mission itself shows.
        let skavak = |hidden| [npc("skavak", hidden), npc("skavak_at_the_door", true)];
        assert_eq!(stay(&skavak(true), &[]), ["spn.test.skavak_at_the_door"]);
        assert!(stay(&skavak(false), &[]).is_empty());
    }

    #[test]
    fn who_gave_a_mission_stays_in_sight_after_it_was_given_up() {
        const LANDING_PARTY: u64 = 0xe000_0000_0000_0011;
        let skavak = npc("skavak", false);
        let mut missions = Missions::from_list(vec![Mission {
            id: LANDING_PARTY,
            name: "qst.test.landing_party".into(),
            steps: vec![MissionStep {
                branch: 1,
                number: 1,
                phases: vec![(1, true)],
                tasks: vec![MissionTask {
                    number: 1,
                    count: 1,
                    text: Some("Speak to Skavak".into()),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }]);
        missions.index_phases(&[(1, &skavak.record)]);
        let conversation = Conversation {
            nodes: vec![fmt_swtor::cnv::Node {
                id: 1,
                grants: vec![LANDING_PARTY],
                ..Default::default()
            }],
            root: vec![1],
            ..Default::default()
        };
        let read = Read {
            gives: swtor_world::talk::missions_given(&conversation),
            conversation,
            quests: HashMap::new(),
        };
        let givers = MissionGivers {
            asked: [TALK.to_string()].into(),
            read: [(TALK.to_string(), Some(Arc::new(read)))].into(),
            ..Default::default()
        };
        let dir = std::env::temp_dir().join(format!("openhero_givers_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = Arc::new(tor_vfs::Install::open(&dir).unwrap());

        let mut world = World::new();
        let mut game = crate::new_game(false);
        game.npcs.push(skavak);
        world.insert_resource(game);
        world.insert_resource(crate::QuestIndex {
            missions: Some(missions),
            ..Default::default()
        });
        world.insert_resource(givers);
        world.insert_resource(viewer::SharedInstall(install));
        world.insert_resource(viewer::SharedCatalog(Default::default()));
        world.insert_resource(Time::<()>::default());
        let mut frame = Schedule::default();
        frame.add_systems((update_mission_givers, sync_phase_visibility).chain());
        // Whether Skavak is in sight after a change to the log, and what they
        // offer.
        let mut after = |change: fn(&mut Log)| {
            change(&mut world.resource_mut::<crate::Game>().world.quests);
            for _ in 0..3 {
                let a_second = std::time::Duration::from_secs(1);
                world.resource_mut::<Time>().advance_by(a_second);
                frame.run(&mut world);
            }
            let skavak = &world.resource::<crate::Game>().npcs[0];
            let offers = world.resource::<MissionGivers>().offers(skavak);
            (!skavak.phased_out, offers.to_vec())
        };
        assert_eq!(
            after(|_| {}),
            (false, vec![]),
            "the story has not come here"
        );
        assert_eq!(after(|log| log.take(LANDING_PARTY)), (true, vec![]));
        assert_eq!(
            after(|log| log.abandon(LANDING_PARTY)),
            (true, vec![LANDING_PARTY])
        );
        assert_eq!(after(|log| log.take(LANDING_PARTY)), (true, vec![]));
        assert_eq!(after(|log| log.finish(LANDING_PARTY)), (false, vec![]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
