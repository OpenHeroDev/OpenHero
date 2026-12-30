//! The mission script commands that give or take items and send mail.
//!
//! An action names an item by a short label, and the script's toolbox holds
//! the full name. A mission item is an item variable of its mission, kept in
//! the quest log, which the Mission Items tab and the save both read. Other
//! items go through a queue that the HUD empties into the bag.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;

use bevy::prelude::*;
use swtor_story::hydra::{Action, ActorType, Script, Term};
use swtor_story::letter_links::{self, Delivery};
use swtor_story::mail::{self, Enclosed, LetterTexts, MailAttachment};
use swtor_story::quests::{Change, Missions};
use swtor_story::talk::quest_of_variable;

use crate::Game;

/// Items a script gives the player or takes from the bag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BagChange {
    /// The character who played when the script ran.
    pub toon: Option<u32>,
    pub give: bool,
    /// The item's record name (`itm.…`).
    pub record: String,
    pub count: u32,
}

static BAG_CHANGES: Mutex<Vec<BagChange>> = Mutex::new(Vec::new());

/// Everything waiting for the bag, oldest first.
pub fn take_bag_changes() -> Vec<BagChange> {
    BAG_CHANGES
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// Puts back changes that could not be made yet, ahead of newer ones.
pub fn requeue_bag_changes(mut changes: Vec<BagChange>) {
    if let Ok(mut queue) = BAG_CHANGES.lock() {
        changes.append(&mut queue);
        *queue = changes;
    }
}

/// The toolbox entries of `kind` a label stands for: those whose name is the
/// label or ends in it. The script editor sometimes adds a number to a label
/// (`holocommunicator1`), so a label nothing matches is tried without it.
fn named<'a>(script: &'a Script, kind: ActorType, label: &str) -> Vec<&'a Term> {
    let ending = |label: &str| -> Vec<&'a Term> {
        let mut found: Vec<&Term> = Vec::new();
        for term in script.toolbox.iter().filter(|t| t.actor_type == kind) {
            let last = term.name.rsplit('.').next().unwrap_or_default();
            let fits = term.name.eq_ignore_ascii_case(label) || last.eq_ignore_ascii_case(label);
            if fits
                && !found
                    .iter()
                    .any(|t| t.name.eq_ignore_ascii_case(&term.name))
            {
                found.push(term);
            }
        }
        found
    };
    let label = label.trim();
    if label.is_empty() {
        return Vec::new();
    }
    let found = ending(label);
    let bare = label.trim_end_matches(|c: char| c.is_ascii_digit());
    if found.is_empty() && !bare.is_empty() && bare != label {
        return ending(bare);
    }
    found
}

/// The one item record a label stands for. A full record name stands for
/// itself. `None` when the toolbox has no such item, or has several.
pub fn bag_item(script: Option<&Script>, label: &str) -> Option<String> {
    let label = label.trim();
    if label.to_ascii_lowercase().starts_with("itm.") {
        return Some(label.to_string());
    }
    match named(script?, ActorType::Item, label)[..] {
        [term] => Some(term.name.clone()),
        _ => None,
    }
}

/// The item variables a label stands for. A script that serves both factions
/// has one for each faction's mission.
pub fn mission_items(script: Option<&Script>, label: &str) -> Vec<u64> {
    script
        .map(|s| named(s, ActorType::VariableItem, label))
        .unwrap_or_default()
        .iter()
        .filter_map(|t| t.id)
        .collect()
}

/// How many items a `Give Items` or `Take Items` action asks for.
pub fn asked_count(action: &Action) -> u32 {
    action
        .options
        .first_int()
        .or_else(|| action.options_str.as_deref()?.trim().parse().ok())
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n > 0)
        .unwrap_or(1)
}

/// Carries out `Give Items` or `Take Items`.
pub fn change_bag(script: Option<&Script>, action: &Action, give: bool) {
    let Some(record) = bag_item(script, &action.arg) else {
        warn!(
            "hydra_runner: {}: the script does not say which item {:?} is",
            action.name, action.arg
        );
        return;
    };
    queue_bag_change(give, record, asked_count(action));
}

/// Queues a change to the bag of the character now played.
pub fn queue_bag_change(give: bool, record: String, count: u32) {
    let change = BagChange {
        toon: (openhero_state::hooks().current_toon)(),
        give,
        record,
        count,
    };
    if let Ok(mut queue) = BAG_CHANGES.lock() {
        queue.push(change);
    }
}

/// What a change to a mission item did.
#[derive(Debug, Default, PartialEq)]
pub struct ItemChange {
    /// The mission it belongs to, by its place in the list.
    pub mission: usize,
    pub before: i64,
    pub after: i64,
    /// Tasks and steps the change finished.
    pub changes: Vec<Change>,
}

/// Gives or takes one of the mission item `variable`. A held mission's count
/// goes no higher than the mission allows and no lower than 0. `None` when
/// the player does not hold the mission or it has no such item.
pub fn change_mission_item(
    missions: &Missions,
    log: &mut sim::quests::Log,
    variable: u64,
    give: bool,
) -> Option<ItemChange> {
    let mission = missions.index_of(quest_of_variable(variable))?;
    let m = missions.by_index(mission)?;
    let item = m.items.iter().find(|i| i.variable == variable)?;
    log.step(m.id)?;
    let before = log.variable(m.id, variable).unwrap_or(0);
    let after = if give {
        (before + 1).min(item.max.max(before))
    } else {
        (before - 1).max(0)
    };
    log.set_variable(m.id, variable, after);
    Some(ItemChange {
        mission,
        before,
        after,
        // The tasks that count this item tick to what is held.
        changes: if give {
            missions.tick_held(log, mission)
        } else {
            Vec::new()
        },
    })
}

/// Carries out `Give Quest Item` or `Take Quest Item`. The commands carry no
/// number, so they move one item.
pub fn change_quest_item(world: &mut World, script: Option<&Script>, action: &Action, give: bool) {
    let variables = mission_items(script, &action.arg);
    if variables.is_empty() {
        warn!(
            "hydra_runner: {}: the script does not say which mission item {:?} is",
            action.name, action.arg
        );
        return;
    }
    if !world.contains_resource::<crate::QuestIndex>() {
        return;
    }
    world.resource_scope(|world, mut index: Mut<crate::QuestIndex>| {
        if index.loaded().is_none() {
            super::commands::wait_for_missions(
                &index,
                super::commands::MissionCommand::Item {
                    script: script.cloned(),
                    action: action.clone(),
                    give,
                },
            );
            return;
        }
        let Some(missions) = index.loaded() else {
            return;
        };
        let Some(mut game) = world.get_resource_mut::<Game>() else {
            return;
        };
        let mut held = false;
        for variable in variables {
            let Some(done) = change_mission_item(missions, &mut game.world.quests, variable, give)
            else {
                continue;
            };
            held = true;
            if done.before == done.after {
                continue;
            }
            let label = missions.by_index(done.mission).map_or("", |m| m.label());
            game.log.push(format!(
                "mission {label}: {} is now {}",
                action.arg, done.after
            ));
            if !done.changes.is_empty() {
                (openhero_state::hooks().report_mission_changes)(&mut game, missions, done.changes);
            }
            (openhero_state::hooks().save_quests)(&mut game);
        }
        if !held {
            info!(
                "hydra_runner: {} {}: the player does not have its mission",
                action.name, action.arg
            );
        }
    });
}

/// The records of the mission items the player holds, and how many of each, for
/// `Has Item`.
pub fn held_mission_items(world: &World) -> Vec<(String, i64)> {
    let (Some(missions), Some(game), Some(install), Some(catalog)) = (
        world
            .get_resource::<crate::QuestIndex>()
            .and_then(|i| i.missions.as_ref()),
        world.get_resource::<Game>(),
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) else {
        return Vec::new();
    };
    missions
        .held_items(&game.world.quests)
        .iter()
        .filter_map(|held| Some((catalog.0.name_by_id(&install.0, held.item)?, held.count)))
        .collect()
}

/// The mission a mail record belongs to, by its id, and that mission's title.
/// `mail.<mission>.<outcome>` goes with `qst.<mission>`. Failing that, it is
/// the only mission the script names.
fn mission_of_letter<'a>(
    missions: &'a Missions,
    script: Option<&Script>,
    letter: &str,
) -> Option<(u64, Option<&'a str>)> {
    let rest = letter.strip_prefix("mail.").unwrap_or(letter);
    let mut name = rest;
    // The records end in at most two words that the mission lacks.
    for _ in 0..3 {
        let full = format!("qst.{name}");
        if let Some(m) = missions
            .find(&full)
            .filter(|m| m.name.eq_ignore_ascii_case(&full))
        {
            return Some((m.id, m.title.as_deref()));
        }
        let Some((shorter, _)) = name.rsplit_once('.') else {
            break;
        };
        name = shorter;
    }
    let named: BTreeSet<u64> = script?
        .toolbox
        .iter()
        .filter(|t| t.name.starts_with("qst."))
        .filter_map(|t| {
            let id = t.id?;
            Some(if t.actor_type == ActorType::Quest {
                id
            } else {
                quest_of_variable(id)
            })
        })
        .collect();
    match named.len() {
        1 => {
            let m = missions.get(*named.first()?)?;
            Some((m.id, m.title.as_deref()))
        }
        _ => None,
    }
}

/// Delivers the letter `record` to a character, once for each time through its
/// mission. `repeat` counts those from 0. True when it was sent now.
pub fn deliver_letter(
    settings_dir: &Path,
    char_id: &str,
    record: &str,
    install: Option<&tor_vfs::Install>,
    mission: Option<&str>,
    repeat: u64,
    enclosed: Enclosed,
) -> bool {
    let sent = mail::edit(settings_dir, char_id, |inbox| {
        if inbox.was_delivered_in(record, repeat) {
            return None;
        }
        let texts = LetterTexts::script(install, record, mission);
        inbox.deliver_repeat_letter(record, repeat, texts, enclosed, mail::now_secs())
    });
    match sent {
        Ok(id) => id.is_some(),
        Err(e) => {
            warn!("hydra_runner: the letter {record} was not delivered: {e}");
            false
        }
    }
}

/// The items of a letter, with the names of their records. An item that the
/// install does not hold is left out.
fn enclosed_items(world: &World, letter: &str, delivery: &Delivery) -> Vec<MailAttachment> {
    let game = world
        .get_resource::<viewer::SharedInstall>()
        .zip(world.get_resource::<viewer::SharedCatalog>());
    let mut out = Vec::with_capacity(delivery.items.len());
    for &(id, count) in &delivery.items {
        match game.and_then(|(install, catalog)| catalog.0.name_by_id(&install.0, id)) {
            Some(record) => out.push(MailAttachment { record, count }),
            None => warn!("hydra_runner: the item {id} of the letter {letter} was not found"),
        }
    }
    out
}

/// Carries out `Send Mail`. The letter has its own title, words, delay,
/// credits and items, which `letter_links` reads from
/// `data/quests/letters.txt`. A letter that is not in that list arrives at once
/// with a note that gives its name. A mission that repeats sends its letters
/// again each time.
pub fn send_mail(world: &mut World, script: Option<&Script>, letter: &str) {
    let letter = letter.trim();
    let Some(dir) = ::input::settings_dir().filter(|_| !letter.is_empty()) else {
        return;
    };
    let char_id = (openhero_state::hooks().current_toon)().map_or_else(
        || swtor_story::save::DEFAULT_CHAR_ID.to_string(),
        |id| id.to_string(),
    );
    let delivery = letter_links::delivery(letter);
    let mut credits = 0;
    let mut mission: Option<(u64, Option<String>)> = None;
    if world.contains_resource::<crate::QuestIndex>() && world.contains_resource::<Game>() {
        let waits = world.resource_scope(|world, mut index: Mut<crate::QuestIndex>| {
            if index.loaded().is_none() {
                return super::commands::wait_for_missions(
                    &index,
                    super::commands::MissionCommand::Mail {
                        script: script.cloned(),
                        letter: letter.to_string(),
                    },
                );
            }
            if let Some(missions) = index.loaded() {
                let game = world.resource::<Game>();
                if let Some(tier) = delivery.and_then(|d| d.credits) {
                    let level = i64::from(game.player_level.max(1));
                    credits = missions.rewards.letter_credits(tier, level);
                }
                let log = &game.world.quests;
                mission = mission_of_letter(missions, script, letter).map(|(quest, title)| {
                    (
                        missions.repeat_number(log, quest),
                        title.map(str::to_string),
                    )
                });
            }
            false
        });
        if waits {
            return;
        }
    }
    let (repeat, title) = mission.unwrap_or_default();
    let enclosed = delivery.map_or_else(Enclosed::default, |d| Enclosed {
        credits,
        items: enclosed_items(world, letter, d),
        delay_secs: d.delay_secs,
    });
    let about = format!(
        "{} credits, {} item(s), {} s on its way",
        enclosed.credits,
        enclosed.items.len(),
        enclosed.delay_secs
    );
    let install = world
        .get_resource::<viewer::SharedInstall>()
        .map(|i| i.0.clone());
    let came = deliver_letter(
        &dir,
        &char_id,
        letter,
        install.as_deref(),
        title.as_deref(),
        repeat,
        enclosed,
    );
    info!("hydra_runner: Send Mail {letter}: new letter {came}, {about}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::qst::QuestItem;
    use swtor_story::quests::Mission;

    const QUEST: u64 = 0xe000_0000_0000_0055;
    /// Item variables of `QUEST`: the quest's number and theirs.
    const KEY: u64 = 0x55_0001;
    const SPARE: u64 = 0x55_0002;

    fn term(name: &str, kind: ActorType, id: Option<u64>) -> Term {
        Term {
            name: name.into(),
            id,
            actor_type: kind,
            ..Default::default()
        }
    }

    fn script() -> Script {
        Script {
            toolbox: vec![
                term("itm.loot.token.badge", ActorType::Item, None),
                term("itm.a.scaling_blaster", ActorType::Item, None),
                term("itm.b.scaling_blaster", ActorType::Item, None),
                term("qst.a.itm_key", ActorType::VariableItem, Some(KEY)),
                term("qst.a.itm_key", ActorType::VariableItem, Some(KEY)),
                term("qst.a.badge", ActorType::Variable, Some(9)),
            ],
            ..Default::default()
        }
    }

    fn missions() -> Missions {
        let item = |variable, max| QuestItem {
            variable,
            // Both variables count the same item.
            item: 77,
            max,
        };
        Missions::from_list(vec![Mission {
            id: QUEST,
            name: "qst.a".into(),
            title: Some("The Key".into()),
            items: vec![item(KEY, 1), item(SPARE, 2)],
            ..Default::default()
        }])
    }

    #[test]
    fn labels_stand_for_toolbox_entries() {
        let s = script();
        assert_eq!(
            bag_item(Some(&s), "Badge").as_deref(),
            Some("itm.loot.token.badge")
        );
        assert_eq!(
            bag_item(Some(&s), "badge1").as_deref(),
            Some("itm.loot.token.badge")
        );
        // Two records share the name, so neither is picked.
        assert_eq!(bag_item(Some(&s), "scaling_blaster"), None);
        assert_eq!(bag_item(Some(&s), "Token Return"), None);
        assert_eq!(bag_item(None, "badge"), None);
        assert_eq!(bag_item(None, "itm.x.y").as_deref(), Some("itm.x.y"));
        assert_eq!(mission_items(Some(&s), "itm_key"), [KEY]);
        assert!(mission_items(Some(&s), "badge").is_empty());
    }

    #[test]
    fn the_count_comes_from_the_options() {
        let mut action = Action::default();
        assert_eq!(asked_count(&action), 1);
        action.options_str = Some(" 40 ".into());
        assert_eq!(asked_count(&action), 40);
        action.options.int_values = vec![(1, 4000)];
        assert_eq!(asked_count(&action), 4000);
        action.options.int_values = vec![(1, -3)];
        assert_eq!(asked_count(&action), 1);
    }

    #[test]
    fn a_mission_item_is_counted_in_the_quest_log() {
        let missions = missions();
        let mut log = sim::quests::Log::default();
        // Without the mission nothing is given.
        assert_eq!(change_mission_item(&missions, &mut log, SPARE, true), None);
        log.take(QUEST);
        let count = |log: &sim::quests::Log, v| log.variable(QUEST, v).unwrap_or(0);

        for held in [1, 2, 2] {
            let done = change_mission_item(&missions, &mut log, SPARE, true).unwrap();
            assert_eq!(done.after, held);
        }
        // The other variable of the same item is left alone.
        assert_eq!(count(&log, KEY), 0);
        // The Mission Items tab reads the same count.
        let tab = missions.held_items(&log);
        assert_eq!(tab.len(), 1);
        assert_eq!((tab[0].item, tab[0].count), (77, 2));

        for held in [1, 0, 0] {
            let done = change_mission_item(&missions, &mut log, SPARE, false).unwrap();
            assert_eq!(done.after, held);
        }
        assert!(missions.held_items(&log).is_empty());
        assert_eq!(
            change_mission_item(&missions, &mut log, 0x55_0009, true),
            None
        );
    }

    #[test]
    fn mission_items_come_back_after_a_reload() {
        let missions = missions();
        let mut log = sim::quests::Log::default();
        log.take(QUEST);
        change_mission_item(&missions, &mut log, KEY, true).unwrap();
        change_mission_item(&missions, &mut log, SPARE, true).unwrap();
        change_mission_item(&missions, &mut log, SPARE, true).unwrap();
        let back = sim::quests::Log::from_text(&log.to_text()).0;
        assert_eq!(back.variable(QUEST, KEY), Some(1));
        assert_eq!(back.variable(QUEST, SPARE), Some(2));
    }

    #[test]
    fn a_letter_is_titled_after_its_mission() {
        let missions = missions();
        let title = |s: Option<&Script>, name| mission_of_letter(&missions, s, name);
        let the_key = Some((QUEST, Some("The Key")));
        assert_eq!(title(None, "mail.a.completed"), the_key);
        assert_eq!(title(None, "mail.a"), the_key);
        assert_eq!(title(None, "mail.other.thing"), None);
        let mut s = Script::default();
        s.toolbox
            .push(term("qst.a.itm_key", ActorType::VariableItem, Some(KEY)));
        assert_eq!(title(Some(&s), "mail.other.thing"), the_key);
    }

    #[test]
    fn a_letter_comes_once_for_each_repeat() {
        let dir = std::env::temp_dir().join(format!("openhero_send_mail_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let send = |repeat| {
            let title = Some("The Key");
            let enclosed = Enclosed {
                credits: 40,
                delay_secs: 60,
                ..Default::default()
            };
            deliver_letter(
                &dir,
                "hero_1",
                "mail.a.completed",
                None,
                title,
                repeat,
                enclosed,
            )
        };
        assert!(send(0));
        assert!(!send(0));
        assert!(send(1));
        assert!(!send(1));
        assert!(!send(0));
        let inbox = mail::MailInbox::load(&dir, "hero_1").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(inbox.messages.len(), 2);
        assert_eq!(inbox.messages[0].subject, "The Key");
        assert_eq!(inbox.messages[0].credits, 40);
        assert_eq!(inbox.unread_count(mail::now_secs()), 0, "on its way");
    }
}
