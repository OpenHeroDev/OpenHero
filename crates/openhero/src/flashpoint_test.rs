//! Starting the first two flashpoints over for testing, from the menu bar's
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

/// What a menu item asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Request {
    /// Wipe one, take its mission afresh and load it from its start.
    Restart(&'static str, u64),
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
            "openhero_wipe_flashpoints",
        ] {
            assert!(flash_hud::menubar::find_item(id).is_some(), "{id}");
            assert!(Request::of(id).is_some(), "{id}");
        }
        assert_eq!(Request::of("openhero_reset_quests"), None);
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
