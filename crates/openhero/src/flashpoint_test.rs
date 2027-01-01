//! Starting a flashpoint or a story chapter over for testing, from the menu bar's
//! Debug group and the Testing page of the Preferences window.
//!
//! The mission log's Reset puts a held run back to its start. This forgets
//! the flashpoint altogether, also that it was ever finished, so what a
//! first run does can be tested again. What earlier runs gave (experience,
//! credits, items, companion influence, light and dark side points) stays.

use bevy::prelude::*;

use crate::flash::mission_reward::PendingRewards;

/// A flashpoint these commands know, by its area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Flashpoint {
    name: &'static str,
    area: u64,
}

const ESSELES: Flashpoint = Flashpoint {
    name: "The Esseles",
    area: 4_611_686_033_507_370_314,
};
const BLACK_TALON: Flashpoint = Flashpoint {
    name: "The Black Talon",
    area: 4_611_686_027_378_771_320,
};
/// One area and mission for both factions, each with a branch and access
/// missions of its own.
const TYTHON: Flashpoint = Flashpoint {
    name: "Assault on Tython",
    area: 4_611_686_348_053_967_000,
};
const ALL: [Flashpoint; 3] = [ESSELES, BLACK_TALON, TYTHON];

/// A story chapter these commands know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Chapter {
    name: &'static str,
    mission: &'static str,
    area: u64,
    /// The level its mission needs.
    level: u8,
}

/// The first chapter of Knights of the Fallen Empire. Its area places the player
/// at the airlock, and the script of the area then launches the chapter.
const FALLEN_EMPIRE: Chapter = Chapter {
    name: "Knights of the Fallen Empire",
    mission: "qst.exp.seasons.01.ep_01_the_hunt",
    area: 4_611_686_303_496_684_000,
    level: 60,
};

/// What a menu item asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Request {
    /// Wipe one, take its mission afresh and load it from its start.
    Restart(&'static str, u64),
    /// Wipe a chapter, lift the character to its level, take its mission afresh
    /// and load it from its start.
    Chapter(Chapter),
    /// Wipe them all and stay here.
    WipeAll,
}

impl Request {
    /// The request of the menu item or option `id`.
    pub(crate) fn of(id: &str) -> Option<Request> {
        let restart = |f: Flashpoint| Some(Request::Restart(f.name, f.area));
        match id {
            "openhero_restart_esseles" => restart(ESSELES),
            "openhero_restart_black_talon" => restart(BLACK_TALON),
            "openhero_restart_assault_on_tython" => restart(TYTHON),
            "openhero_start_fallen_empire" => Some(Request::Chapter(FALLEN_EMPIRE)),
            "openhero_wipe_flashpoints" => Some(Request::WipeAll),
            _ => None,
        }
    }

    /// The request of the Preferences row `id`, only as it is ticked. The
    /// window sends the row again on Apply, and when it is unticked.
    pub(crate) fn of_option(command: &str, id: &str, value: &str) -> Option<Request> {
        (command == "cmdOptionPreChangeCallback" && matches!(value, "true" | "1"))
            .then(|| Request::of(id))
            .flatten()
    }

    pub(crate) fn run(self, world: &mut World) {
        if !world.contains_resource::<crate::QuestIndex>() {
            return;
        }
        world.resource_scope(|world, mut index: Mut<crate::QuestIndex>| {
            let missions = index.missions();
            let wiped = {
                let Some(mut game) = world.get_resource_mut::<crate::Game>() else {
                    return;
                };
                let Some(missions) = missions else {
                    game.log
                        .push("Flashpoints: the game's missions are not read.".to_string());
                    return;
                };
                let wiped = self.apply(missions, &mut game);
                crate::story::save_quests(&mut game);
                wiped
            };
            index.started_over.extend(&wiped);
            if world.contains_resource::<PendingRewards>() {
                world.resource_scope(|world, mut rewards: Mut<PendingRewards>| {
                    let overlay = world.get_resource::<crate::flash::Overlay>();
                    rewards.forget(&wiped, overlay.map(|o| &o.thread));
                });
            }
        });
    }

    /// Changes the log, and asks for the trip a restart makes. Answers the
    /// missions wiped.
    fn apply(self, missions: &swtor_world::quests::Missions, game: &mut crate::Game) -> Vec<u64> {
        // What an open conversation changed goes with it.
        if game.talk.is_some() {
            game.close_talk(true);
        }
        let targets = match self {
            Request::Restart(name, area) => vec![Flashpoint { name, area }],
            Request::WipeAll => ALL.to_vec(),
            Request::Chapter(chapter) => return chapter.start(missions, game),
        };
        let mut wiped = vec![];
        for f in targets {
            let line = match missions.wipe_flashpoint(&mut game.world.quests, f.area) {
                Some(n) => format!("{}: wiped ({n} missions had progress).", f.name),
                None => format!("{}: found no missions to wipe.", f.name),
            };
            info!("flashpoint test: {line}");
            game.log.push(line);
            wiped.extend(missions.flashpoint_missions(f.area));
        }
        if let Request::Restart(name, area) = self {
            let republic = crate::elevators::player_is_republic().unwrap_or(true);
            let quest = missions
                .give_flashpoint(&mut game.world.quests, area, republic)
                .map(|(quest, _)| quest);
            if quest.and_then(|q| missions.for_republic(q)) == Some(!republic) {
                let line = format!("{name}: only the other faction's mission was found.");
                info!("flashpoint test: {line}");
                game.log.push(line);
            }
            let given = quest.and_then(|q| missions.get(q)).map_or_else(
                || format!("{name}: no mission to take, loading it without one."),
                |m| format!("New mission: {}", m.label()),
            );
            info!("flashpoint test: {given}");
            game.log.push(given);
            set_out(game, area);
        }
        wiped
    }
}

/// Sends the player to the start of `area`.
fn set_out(game: &mut crate::Game, area: u64) {
    // A defeated player starts over alive.
    if game.defeat.take().is_some()
        && let Some(at) = game.world.unit(crate::PLAYER).map(|u| u.position)
    {
        sim::defeat::revive(&mut game.world, crate::PLAYER, at);
    }
    game.cut_talk();
    crate::area_exits::ask_trip(crate::area_exits::Trip {
        area: area.to_string(),
        path: None,
    });
}

impl Chapter {
    /// Answers the missions wiped. Without the chapter's mission nothing changes.
    fn start(self, missions: &swtor_world::quests::Missions, game: &mut crate::Game) -> Vec<u64> {
        let wiped = missions.chapter_missions(self.mission);
        let Some(&own) = wiped.first() else {
            let line = format!("{}: its mission was not found.", self.name);
            info!("chapter test: {line}");
            game.log.push(line);
            return wiped;
        };
        for mission in &wiped {
            game.world.quests.forget(*mission);
        }
        if crate::experience::raise_to_level(game, self.level) {
            let line = format!("{}: you are now level {}.", self.name, self.level);
            info!("chapter test: {line}");
            game.log.push(line);
        }
        let given = missions.grant(&mut game.world.quests, own);
        let given = match given.and_then(|_| missions.get(own)) {
            Some(mission) => format!("New mission: {}", mission.label()),
            None => format!("{}: its mission could not be taken.", self.name),
        };
        info!("chapter test: {given}");
        game.log.push(given);
        set_out(game, self.area);
        wiped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_flashpoint_item_in_the_menu_bar_does_something() {
        for id in [
            "openhero_restart_esseles",
            "openhero_restart_black_talon",
            "openhero_restart_assault_on_tython",
            "openhero_start_fallen_empire",
            "openhero_wipe_flashpoints",
        ] {
            assert!(flash_hud::menubar::find_item(id).is_some(), "{id}");
            assert!(Request::of(id).is_some(), "{id}");
        }
        assert_eq!(Request::of("openhero_reset_quests"), None);
    }

    #[test]
    fn the_chapter_starts_afresh_at_its_level() {
        use swtor_world::quests::{Mission, Missions};
        let mission = |id: u64, name: &str| Mission {
            id,
            name: name.into(),
            ..Default::default()
        };
        let missions = Missions::from_list(vec![
            mission(1, FALLEN_EMPIRE.mission),
            mission(2, "qst.exp.seasons.01_bonuses.ep_01_escape"),
            mission(3, "qst.location.tython.trial"),
        ]);
        let mut game = crate::new_game(false);
        game.player_level = 7;
        for quest in 1..=3 {
            game.world.quests.take(quest);
            game.world.quests.finish(quest);
        }
        let start = Request::Chapter(FALLEN_EMPIRE);
        assert_eq!(start.apply(&missions, &mut game), [1, 2]);
        assert_eq!(game.player_level, 60);
        assert_eq!(game.world.quests.step(1), Some(1));
        assert_eq!(game.world.quests.progress(2), None);
        assert_eq!(game.world.quests.finished().collect::<Vec<_>>(), vec![3]);
        // A character beyond that level keeps theirs.
        game.player_level = 80;
        start.apply(&missions, &mut game);
        assert_eq!(game.player_level, 80);
        // Without the mission the character and the log stay as they are.
        game.player_level = 7;
        assert!(
            start
                .apply(&Missions::from_list(vec![]), &mut game)
                .is_empty()
        );
        assert_eq!(game.player_level, 7);
    }

    #[test]
    fn a_preferences_row_acts_once_as_it_is_ticked() {
        let id = "openhero_wipe_flashpoints";
        let sent = |command, value| Request::of_option(command, id, value);
        assert_eq!(
            sent("cmdOptionPreChangeCallback", "true"),
            Some(Request::WipeAll)
        );
        assert_eq!(sent("cmdOptionPreChangeCallback", "false"), None);
        assert_eq!(sent("cmdSetOptionValue", "true"), None);
    }

    #[test]
    fn wiping_them_all_forgets_finished_runs_and_leaves_other_missions() {
        use swtor_world::quests::{Mission, Missions};
        let mission = |id: u64, name: &str, area: u64| Mission {
            id,
            name: name.into(),
            areas: vec![area],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![
            mission(1, "qst.location.flashpoint.a.run", ESSELES.area),
            mission(2, "qst.location.flashpoint.b.run", BLACK_TALON.area),
            mission(3, "qst.location.tython.trial", 9),
            mission(4, "qst.location.flashpoint.c.republic", TYTHON.area),
            mission(5, "qst.location.flashpoint.c.imperial", TYTHON.area),
        ]);
        let mut game = crate::new_game(false);
        for quest in 1..=5 {
            game.world.quests.take(quest);
            game.world.quests.finish(quest);
        }
        let mut wiped = Request::WipeAll.apply(&missions, &mut game);
        wiped.sort_unstable();
        assert_eq!(wiped, vec![1, 2, 4, 5]);
        assert_eq!(game.world.quests.finished().collect::<Vec<_>>(), vec![3]);
    }
}
