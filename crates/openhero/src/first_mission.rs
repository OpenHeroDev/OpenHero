//! The way back to a class's first mission.
//!
//! A character is made with that mission, so no conversation gives it. Every
//! opening of the conversation that plays the story's intro asks for it, so a
//! player who gave it up could not get it back. The person who plays the intro
//! had nothing to say to them.
//!
//! While a character has no mission of their class's story, that person starts
//! the story over. The intro plays again when the player talks to them, and it
//! puts the mission back in the quest log ([`crate::story::reopen_intro`]).
//! Only the log decides this, so it also helps a character who gave the mission
//! up in an earlier build.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, mpsc};

use bevy::prelude::*;
use swtor_world::catalog::PrototypeCatalog;
use swtor_world::quests::{Mission, Missions};
use swtor_world::story::{ClassStart, Story};

use crate::story::{Intro, StoryIndex};

/// How often the quest log is looked at, in seconds.
const LOOK_AGAIN_SECS: f32 = 0.5;

/// What [`offer_first_mission`] keeps from one look to the next.
#[derive(Default)]
pub(crate) struct Looked {
    since: f32,
    /// The class whose start a worker is reading, and where it comes in.
    reading: Option<(String, mpsc::Receiver<Result<ClassStart, String>>)>,
    /// The classes whose start could not be read.
    unknown: HashSet<String>,
}

/// Lets a character without any mission of their class's story start it over
/// with the person who plays its intro.
#[allow(clippy::too_many_arguments)]
pub(crate) fn offer_first_mission(
    game: Res<crate::Game>,
    mut index: ResMut<crate::QuestIndex>,
    mut stories: ResMut<StoryIndex>,
    (run, start, area): (
        Option<Res<crate::story::StoryRun>>,
        Option<Res<crate::story::StoryStart>>,
        Option<Res<viewer::AreaPlay>>,
    ),
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    time: Res<Time>,
    mut looked: Local<Looked>,
) {
    looked.since += time.delta_secs();
    if looked.since < LOOK_AGAIN_SECS {
        return;
    }
    looked.since = 0.0;
    // The log is read before the area starts. A new character's intro plays by
    // itself, and a conversation can still be left, which undoes what it did.
    if area.is_none()
        || run.is_some()
        || start.is_some()
        || game.scene.intro_waits
        || game.talk.is_some()
        || crate::charselect::active()
        || crate::ccs::active()
        || crate::story::current_toon().is_none()
    {
        return;
    }
    let Some(class) = crate::charselect::origin_key() else {
        return;
    };
    let Some(missions) = index.loaded() else {
        return;
    };
    let story = stories.ready();
    let files = install
        .zip(catalog)
        .map(|(i, c)| (i.0.clone(), c.0.clone()));
    let starts = &mut stories.starts;
    let story = story.as_deref();
    look(&game, class, missions, story, starts, &mut looked, files);
}

/// One look at the log of the played character, whose story is the one of
/// `class`. `story` is there once it was read. `starts` is where the stories
/// start, as far as it was read, and `files` are where it is read from.
fn look(
    game: &crate::Game,
    class: &str,
    missions: &Missions,
    story: Option<&Story>,
    starts: &mut HashMap<String, ClassStart>,
    looked: &mut Looked,
    files: Option<(Arc<tor_vfs::Install>, Arc<PrototypeCatalog>)>,
) {
    let log = &game.world.quests;
    let offered = crate::story::intro_starts_over(log);
    // Only the story tells a mission from a reward, which a conversation grants
    // and ends at once. Reading the story can take most of a minute after the
    // game starts. A log without either does not have to wait for it.
    let nothing_read = Story::default();
    if story
        .unwrap_or(&nothing_read)
        .is_under_way(missions, log, class)
    {
        // It went on some other way, so it must not start over any more.
        if offered && story.is_some() {
            crate::story::forget_intro();
        }
        return;
    }
    if offered || looked.unknown.contains(class) {
        return;
    }
    let Some(start) = starts.get(class) else {
        match looked
            .reading
            .as_ref()
            .map(|(of, read)| (of, read.try_recv()))
        {
            Some((_, Err(mpsc::TryRecvError::Empty))) => {}
            Some((of, Ok(Ok(start)))) => {
                info!("first mission: the story of {of} starts with {start:?}");
                starts.insert(of.clone(), start);
                looked.reading = None;
            }
            Some((of, read)) => {
                warn!("first mission: where the story of {of} starts was not read: {read:?}");
                looked.unknown.insert(of.clone());
                looked.reading = None;
            }
            None => looked.reading = files.map(|files| read_start(files, missions, class)),
        }
        return;
    };
    let plays_it = |n: &&viewer::Npc| Some(&n.record) == start.spawner.as_ref();
    let Some(npc) = game.npcs.iter().find(plays_it) else {
        return;
    };
    let title = missions.get(start.quest).map_or("?", |m| m.label());
    info!(
        "first mission: {title} can be taken again from {}",
        npc.name
    );
    let all = class_missions(missions, class).map(|m| m.id).collect();
    crate::story::offer_intro(Intro::new(start, &npc.name).starting_over(all));
}

/// The missions of the story of `class`, with the hidden ones that keep its
/// variables and without its companions' own.
fn class_missions<'a>(missions: &'a Missions, class: &str) -> impl Iterator<Item = &'a Mission> {
    let tag = format!(".class.{class}.");
    missions
        .iter()
        .filter(move |m| m.name.contains(&tag) && !m.name.contains(".companion."))
}

/// Starts to read where the story of `class` starts, on a worker.
fn read_start(
    (install, catalog): (Arc<tor_vfs::Install>, Arc<PrototypeCatalog>),
    missions: &Missions,
    class: &str,
) -> (String, mpsc::Receiver<Result<ClassStart, String>>) {
    let own = class_missions(missions, class).cloned().collect();
    let (send, read) = mpsc::channel();
    let of = class.to_string();
    std::thread::spawn(move || {
        tor_vfs::priority::background();
        let missions = Missions::from_list(own);
        let start = crate::story::read_class_start(&install, &catalog, &missions, &of);
        let _ = send.send(start.map(|(start, ..)| start));
    });
    (class.to_string(), read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::story::{has_pending_intro, missions_of_intro, reopen_intro};
    use fmt_swtor::cnv::{Conversation, Node};
    use sim::quests::Progress;
    use swtor_world::quests::{MissionStep, MissionTask};

    const CLASS: &str = "sith_sorcerer";
    const FIRST: u64 = 0xe000_0000_0000_0001;
    const SECOND: u64 = 0xe000_0000_0000_0002;
    const VARIABLES: u64 = 0xe000_0000_0000_0003;
    const REWARD: u64 = 0xe000_0000_0000_0004;
    const SIDE: u64 = 0xe000_0000_0000_0005;

    fn missions() -> Missions {
        let mission = |id, name: &str, hidden| Mission {
            id,
            name: format!("qst.location.test.{name}"),
            hidden,
            steps: vec![MissionStep {
                branch: 1,
                number: 1,
                tasks: vec![MissionTask {
                    number: 1,
                    count: 1,
                    text: Some("Speak to the Overseer".into()),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        Missions::from_list(vec![
            mission(FIRST, "class.sith_sorcerer.first", false),
            mission(SECOND, "class.sith_sorcerer.second", false),
            mission(VARIABLES, "class.sith_sorcerer.variables", true),
            mission(REWARD, "class.sith_sorcerer.reward", false),
            mission(SIDE, "world.side", false),
        ])
    }

    /// A story whose intro gives a reward, which is a mission that is granted
    /// and ended at once.
    fn story() -> Story {
        let reward = Node {
            id: 1,
            grants: vec![REWARD],
            ends: vec![REWARD],
            ..Default::default()
        };
        let intro = Conversation {
            nodes: vec![reward],
            root: vec![1],
            ..Default::default()
        };
        Story::from_conversations([("cnv.test.overseer".to_string(), intro)])
    }

    fn start() -> ClassStart {
        ClassStart {
            class: CLASS.into(),
            script: String::new(),
            conversation: "cnv.test.overseer".into(),
            npc: "npc.test.overseer".into(),
            quest: FIRST,
            step: 2,
            held: vec![(FIRST, 2)],
            node: 1,
            spawner: Some("spn.test.overseer".into()),
            area: None,
        }
    }

    fn overseer() -> viewer::Npc {
        viewer::Npc {
            name: "overseer".into(),
            record: "spn.test.overseer".into(),
            position: [0; 3],
            conversation: None,
            screen_name: None,
            phased_out: false,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        }
    }

    #[test]
    fn a_first_mission_given_up_can_be_taken_again_from_who_plays_the_intro() {
        let _intro = crate::story::INTRO_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::story::forget_intro();
        let (missions, story) = (missions(), story());
        let mut starts = HashMap::new();
        let mut looked = Looked::default();
        let mut game = crate::new_game(false);
        let mut look = |game: &crate::Game, starts: &mut HashMap<String, ClassStart>| {
            let story = Some(&story);
            look(game, CLASS, &missions, story, starts, &mut looked, None);
            has_pending_intro("overseer")
        };
        game.npcs.push(overseer());
        game.world.quests.take(FIRST);
        game.world.quests.take(SIDE);
        // What the intro has left behind.
        game.world.quests.take(VARIABLES);
        game.world.quests.set_variable(VARIABLES, 7, 1);
        game.world.quests.take(REWARD);
        game.world.quests.finish(REWARD);

        game.world.quests.abandon(FIRST);
        assert!(!look(&game, &mut starts), "its start was not read yet");
        starts.insert(CLASS.to_string(), start());
        game.world.quests.take(FIRST);
        assert!(!look(&game, &mut starts), "the mission is held");
        // An earlier build did not remember what was given up.
        game.world.quests.remove(FIRST);
        let who = game.npcs.pop().unwrap();
        assert!(!look(&game, &mut starts), "nobody here plays the intro");
        game.npcs.push(who);
        assert!(look(&game, &mut starts));
        let log = &game.world.quests;
        assert_eq!(missions_of_intro("overseer", log), [FIRST]);
        assert!(missions_of_intro("someone else", log).is_empty());

        // The mission comes back even when the game has no scene for it, and the
        // story starts as if it had never begun.
        let dir = std::env::temp_dir().join(format!("openhero_first_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = tor_vfs::Install::open(&dir).unwrap();
        let catalog = PrototypeCatalog::default();
        let before = game.world.quests.clone();
        assert!(!reopen_intro(
            &mut game,
            "overseer",
            Some(&install),
            Some(&catalog)
        ));
        let log = &game.world.quests;
        assert_eq!(log.progress(FIRST), Some(Progress::At(2)));
        assert_eq!(log.progress(SIDE), Some(Progress::At(1)));
        assert_eq!(log.progress(VARIABLES), None);
        assert_eq!(log.variable(VARIABLES, 7), None);
        assert!(missions_of_intro("overseer", log).is_empty());
        let _ = std::fs::remove_dir_all(&dir);

        // Left part way, the intro waits for the next time.
        game.world.quests = before;
        assert!(look(&game, &mut starts));
        // The story of a character who is further on never starts over.
        game.world.quests.take(SECOND);
        game.world.quests.finish(SECOND);
        assert!(!look(&game, &mut starts));
        assert!(!look(&game, &mut starts));
    }

    #[test]
    fn a_log_without_the_story_does_not_wait_until_the_story_is_read() {
        let _intro = crate::story::INTRO_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::story::forget_intro();
        let missions = missions();
        let mut starts = HashMap::from([(CLASS.to_string(), start())]);
        let mut looked = Looked::default();
        let mut game = crate::new_game(false);
        let mut look = |game: &crate::Game| {
            look(game, CLASS, &missions, None, &mut starts, &mut looked, None);
            has_pending_intro("overseer")
        };
        game.npcs.push(overseer());
        game.world.quests.take(SIDE);
        game.world.quests.take(REWARD);
        game.world.quests.finish(REWARD);
        assert!(!look(&game), "a reward could be a mission of the story");
        game.world.quests.forget(REWARD);
        assert!(look(&game));
        crate::story::forget_intro();
    }
}
