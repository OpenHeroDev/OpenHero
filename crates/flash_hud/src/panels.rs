//! Real game-state snapshots for SWTOR's Mission Tracker / Mission Log,
//! World Map / Minimap, Character Sheet, and Inventory panels.

use crate::Value;

/// One active quest shown in `MissionTracker` and `LogWindow`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionEntry {
    pub id: u32,
    pub title: String,
    pub category: String,
    pub level: u32,
    pub is_tracked: bool,
    pub is_repeatable: bool,
    pub is_class_quest: bool,
    pub journal_entry: String,
    /// The current step's tasks.
    pub tasks: Vec<MissionTask>,
    /// The log's picture of the mission: a codex image's name, or empty
    /// for the log's own default.
    pub image: String,
    /// What it gives on completion.
    pub rewards: MissionRewards,
}

/// What a mission gives, as the log's MISSION REWARDS box shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionRewards {
    pub experience: u32,
    pub credits: u32,
    /// The items it hands out ("Provided Rewards").
    pub items: Vec<RewardItemEntry>,
}

/// One item a mission hands out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RewardItemEntry {
    pub id: u32,
    pub name: String,
    pub icon: String,
    pub quality: u32,
    /// How many it gives; 0 for an item that does not stack, whose icon
    /// shows no number.
    pub count: u32,
    /// `true` for a Provided ("All") reward; `false` for a Selectable ("Choose one") reward.
    pub is_provided: bool,
}

/// One task line of a mission's current step.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionTask {
    /// The line as the game words it ("Speak to Derrin Weller").
    pub text: String,
    /// How many of `max` are done.
    pub current: u32,
    /// How many it asks for; 0 when the data gives no count.
    pub max: u32,
}

impl MissionTask {
    pub fn is_complete(&self) -> bool {
        self.max > 0 && self.current >= self.max
    }

    /// The journal's line: the count after the text when it asks for more than one.
    pub fn journal_label(&self) -> String {
        if self.max > 1 {
            format!("{}: {}/{}", self.text, self.current, self.max)
        } else {
            self.text.clone()
        }
    }
}

/// `MissionRenderer.parseTrackedMission`'s `questType` bits
/// (`MathUtility.isBitSet(questType, QUEST_TYPE_*)`, bit n is `1 << (n - 1)`).
const QUEST_TYPE_CLASS_BIT: u32 = 1 << (crate::hsl_enums::QUEST_TYPE_CLASS - 1);
const QUEST_TYPE_REPEATABLE_BIT: u32 = 1 << (crate::hsl_enums::QUEST_TYPE_REPEATABLE - 1);

impl MissionEntry {
    /// The task lines the tracker shows: the open ones. As in SWTOR, a
    /// task done leaves the tracker while the rest of its step stays
    /// ("Disable Signal Jammer Alpha" goes, Beta and Delta stay); the
    /// tracker's task renderer has no look for a finished task, and the
    /// mission log still lists it, ticked.
    pub fn tracked_tasks(&self) -> impl Iterator<Item = &MissionTask> {
        self.tasks.iter().filter(|t| !t.is_complete())
    }

    /// Build the exact array `MissionsDataProvider.parseJournalDetails` expects
    /// as the return value of `getsQuestJournalDetails(missionId, ownerId)`.
    pub fn journal_details_value(&self) -> Value {
        let mut out = Vec::with_capacity(23 + self.tasks.len() * 2);
        out.push(Value::String(self.title.clone())); // 0: label
        out.push(Value::Bool(self.is_tracked)); // 1: isTracked
        out.push(Value::Bool(true)); // 2: isTrackable
        out.push(Value::Bool(false)); // 3: isPlayButtonVisible
        out.push(Value::Bool(self.is_repeatable)); // 4: isRepeatable
        out.push(Value::Number(0.0)); // 5: repeatsRemaining
        out.push(Value::Number(0.0)); // 6: gmMappedId
        out.push(Value::Number(0.0)); // 7: resetTime
        out.push(Value::Number(0.0)); // 8: timeSpan
        out.push(Value::Bool(false)); // 9: isEpisode
        out.push(Value::Bool(true)); // 10: showTaskOutline
        out.push(Value::Bool(true)); // 11: isShareable
        out.push(Value::Bool(false)); // 12: isAbleToBeReset
        out.push(Value::Bool(false)); // 13: canDifficultyScale
        out.push(Value::Bool(false)); // 14: isCCDelivered
        out.push(Value::Number(f64::from(self.level))); // 15: level
        out.push(Value::Number(crate::hsl_enums::QST_DIFFICULTY_STORY)); // 16: difficulty
        out.push(Value::String(self.image.clone())); // 17: questImg
        out.push(Value::Number(0.0)); // 18: groupMembersOnQuestBitfield
        out.push(Value::String(self.journal_entry.clone())); // 19: journalEntry
        out.push(Value::String(self.category.clone())); // 20: categoryName
        out.push(Value::Number(self.tasks.len() as f64)); // 21: taskCount
        for task in &self.tasks {
            out.push(Value::String(task.journal_label()));
            out.push(Value::Bool(task.is_complete()));
        }
        self.rewards.push_values(&mut out);
        Value::List(out)
    }
}

impl MissionRewards {
    /// The rest of `getsQuestJournalDetails`, as
    /// `MissionRewards.setAllRewardsFromParamList` reads it: experience,
    /// credits, command points (a row shows only above 0), then each item as
    /// `IconButtonIdItem.update` reads it and whether it is one to choose
    /// (an item given outright is "Provided Rewards").
    pub fn push_values(&self, out: &mut Vec<Value>) {
        out.push(Value::Number(f64::from(self.experience)));
        out.push(Value::Number(f64::from(self.credits)));
        out.push(Value::Number(0.0)); // command points
        for item in &self.items {
            out.push(Value::Number(ICON_TYPE_ITEM));
            out.push(Value::Number(f64::from(item.id)));
            out.push(Value::String(item.name.clone()));
            out.push(Value::String(item.icon.clone()));
            // `ConversionIconButton.setQuantityText` shows the quantity as
            // text when it has any: a weapon's icon shows none.
            out.push(if item.count == 0 {
                Value::String(String::new())
            } else {
                Value::Number(f64::from(item.count))
            });
            out.push(Value::Number(f64::from(item.quality)));
            out.push(Value::Number(0.0)); // containerID
            out.push(Value::Number(0.0)); // timerID
            out.push(Value::Number(0.0)); // rangeEnum
            out.push(Value::Bool(!item.is_provided)); // selectable
        }
    }
}

/// Build the invoke argument list for `onAddQuests` (`MissionsDataProvider.onAddQuests`).
pub fn build_add_quests_args(owner_id: f64, missions: &[MissionEntry]) -> Vec<Value> {
    let mut args = Vec::with_capacity(1 + missions.len() * 8);
    args.push(Value::Number(owner_id));
    for m in missions {
        args.push(Value::Number(f64::from(m.id))); // missionId
        args.push(Value::String(m.category.clone())); // categoryName
        args.push(Value::String(m.title.clone())); // label
        args.push(Value::Number(0.0)); // parentId
        args.push(Value::Number(f64::from(m.level))); // level
        args.push(Value::Bool(true)); // isTrackable
        args.push(Value::Bool(m.is_tracked)); // isTracked
        args.push(Value::Number(f64::from(quest_icon(m)))); // type
    }
    args
}

/// The arguments of `onRemoveQuests` and `onUpdateQuests`: the missions' owner
/// once, and then every mission's id.
pub fn build_quest_ids_args(owner_id: f64, ids: impl IntoIterator<Item = u32>) -> Vec<Value> {
    std::iter::once(owner_id)
        .chain(ids.into_iter().map(f64::from))
        .map(Value::Number)
        .collect()
}

/// The quest's icon type, which both lists read as its type: the log's row
/// (`MissionLogTreeListViewNode.setQuestType`) shows its purple story
/// highlight for `QUEST_ICON_STORY`, and the tracker picks its icon by it.
fn quest_icon(m: &MissionEntry) -> u32 {
    if m.is_class_quest {
        crate::hsl_enums::QUEST_ICON_STORY
    } else if m.is_repeatable {
        crate::hsl_enums::QUEST_ICON_REPEATABLE
    } else {
        crate::hsl_enums::QUEST_ICON_STANDARD
    }
}

/// Build the invoke argument list for `onUpdateTrackedQuests`
/// (`MissionTracker.onUpdateTrackedQuests`): the tracked missions one after
/// another, each read by `MissionRenderer.parseTrackedMission` and its tasks
/// by `TaskRenderer.parseTrackedMissionTasks`.
pub fn build_tracked_quests_args(missions: &[MissionEntry]) -> Vec<Value> {
    let mut args = Vec::new();
    for m in missions.iter().filter(|m| m.is_tracked) {
        let mut quest_type = 0;
        if m.is_class_quest {
            quest_type |= QUEST_TYPE_CLASS_BIT;
        }
        if m.is_repeatable {
            quest_type |= QUEST_TYPE_REPEATABLE_BIT;
        }
        let icon = quest_icon(m);
        args.push(Value::Number(f64::from(m.id))); // questId
        args.push(Value::Number(0.0)); // gmMappedId
        args.push(Value::Number(0.0)); // resetTime
        args.push(Value::Number(0.0)); // timeSpan
        args.push(Value::String(m.title.clone())); // label
        args.push(Value::String(String::new())); // desc
        args.push(Value::Number(0.0)); // parentId
        args.push(Value::Bool(false)); // showPlay
        args.push(Value::Number(f64::from(quest_type))); // questType
        args.push(Value::Number(f64::from(icon))); // questIconType
        args.push(Value::Number(0.0)); // deIndex
        args.push(Value::Number(0.0)); // deLevel
        args.push(Value::String(String::new())); // deLevelLabel
        args.push(Value::Number(m.tracked_tasks().count() as f64)); // numTasks
        for task in m.tracked_tasks() {
            // A count the line shows after it ("Kill Flesh Raiders: 2/6"),
            // or the line alone.
            let display = if task.max > 1 {
                crate::hsl_enums::TASK_TYPE_SHOWCOUNT
            } else {
                crate::hsl_enums::TASK_TYPE_HIDECOUNT
            };
            args.push(Value::Number(0.0)); // slotIndex: no usable item
            args.push(Value::Number(f64::from(task.current))); // current
            args.push(Value::Number(f64::from(task.max))); // max
            args.push(Value::Number(f64::from(display))); // displayType
            args.push(Value::String(task.text.clone())); // trackingStr
        }
    }
    args
}

/// The calls that bring `MissionTracker` from the missions it was last sent
/// (`prev`) to `missions`, in order: `onRemoveTrackedQuests` with the ids
/// of the missions that leave it (finished, abandoned or untracked), then
/// `onUpdateTrackedQuests` with every tracked mission.
///
/// The tracker's update reads a mission it already holds back into the
/// same entry (`MissionRenderer.parseTrackedMission` fills the entry it
/// keeps by quest id, and the task list is rebuilt from the new lines), so
/// a task done, a count going up or a new step all change the mission in
/// place. A removal is only for a mission that leaves the tracker: removing
/// one and sending it again in the same frame drops it from the list and
/// has it rebuilt later, which can leave the old lines or no mission at all.
pub fn tracker_calls(
    prev: &[MissionEntry],
    missions: &[MissionEntry],
) -> Vec<(&'static str, Vec<Value>)> {
    let mut calls = Vec::new();
    let leaving: Vec<Value> = prev
        .iter()
        .filter(|old| old.is_tracked)
        .filter(|old| !missions.iter().any(|m| m.id == old.id && m.is_tracked))
        .map(|old| Value::Number(f64::from(old.id)))
        .collect();
    if !leaving.is_empty() {
        calls.push(("onRemoveTrackedQuests", leaving));
    }
    let tracked = build_tracked_quests_args(missions);
    if !tracked.is_empty() {
        calls.push(("onUpdateTrackedQuests", tracked));
    }
    calls
}

/// Current area metadata for `HudWorldMap` (`getsDebugCurrentMapInfo` and `getsRequestMapBounds`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapInfo {
    pub area_name: String,
    pub area_id: String,
    pub map_name: String,
    /// Real world-space area bounds `[min_x, min_y, min_z, max_x, max_y, max_z]`.
    pub bounds: Option<[f64; 6]>,
}

/// Real player summary tooltips and stats for `CharacterSheet` and `CharacterPortrait`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CharacterSheetInfo {
    pub level_tooltip: String,
    pub damage_tooltip: String,
    pub survivability_tooltip: String,
    pub support_tooltip: String,
    pub item_rating_tooltip: String,
    pub damage_stat: String,
    pub survivability_stat: String,
    pub support_stat: String,
    pub item_rating_stat: String,
    pub hide_helmet: bool,
    pub unify_colors: bool,
    pub dark_side_corruption: bool,
    pub has_armor_proficiency: bool,
}

/// What a hit with a weapon does: its damage range and kind, as the item's
/// tooltip names them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WeaponStats {
    pub min: u32,
    pub max: u32,
    /// `Energy` or `Kinetic`.
    pub damage_type: String,
}

/// One item in inventory or equipment, answered via `as.GetsItem`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemEntry {
    pub id: u32,
    pub name: String,
    pub icon: String,
    pub quality: u32,
    pub item_rating: u32,
    pub armor_rating: u32,
    pub owner_id: u32,
    /// Target 1-based equipment slot (`1..=15`) when this item can be equipped.
    pub equip_slot: Option<u8>,
    pub stack_count: u32,
    pub is_consumable: bool,
    /// Its damage, for a weapon.
    pub weapon: Option<WeaponStats>,
}

/// `IconButtonId` type constant for items (`ICONBUTTONID_TYPE_ITEM`).
pub const ICON_TYPE_ITEM: f64 = 6.0;

/// Build the 10-element argument list for `onChangedPlayerEquipmentSlot`,
/// `onChangedInventorySlot`, and `getsPlayerEquipmentSlots` entries, matching
/// `SlotPanel.setupSlotValues` and `IconButtonIdItem.update`.
pub fn item_slot_tuple(slot_num: u8, item: &ItemEntry) -> [Value; 10] {
    [
        Value::Number(f64::from(slot_num)),
        Value::Number(ICON_TYPE_ITEM),
        Value::Number(f64::from(item.id)),
        Value::String(item.name.clone()),
        Value::String(item.icon.clone()),
        Value::Number(f64::from(item.stack_count.max(1))),
        Value::Number(f64::from(item.quality)),
        Value::Number(0.0),
        Value::Number(0.0),
        Value::Number(0.0),
    ]
}

/// One Codex category row for `getsCodexCategories` (stride 4).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CodexCategoryEntry {
    pub fqn: String,
    pub name: String,
    pub unlocked: u32,
    pub total: u32,
}

/// One Codex entry for `getsCodexCategoryCodices` and `getsCodexDetails`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CodexEntry {
    pub id: u32,
    pub category_fqn: String,
    pub title: String,
    pub body: String,
    pub image: String,
    /// Not opened yet: the list marks it as new.
    pub unread: bool,
}

/// The Codex entries the player opened since the host last asked, by id.
static CODEX_OPENED: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn note_codex_opened(id: u32) {
    if let Ok(mut opened) = CODEX_OPENED.lock()
        && !opened.contains(&id)
    {
        opened.push(id);
    }
}

/// Takes the ids of the Codex entries opened since the last call.
pub fn take_codex_opened() -> Vec<u32> {
    CODEX_OPENED
        .lock()
        .map(|mut opened| std::mem::take(&mut *opened))
        .unwrap_or_default()
}

/// One Discipline choice for `getsDisciplineChoices`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DisciplineEntry {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub role: String,
}

/// One Currency row for `Inventory.Currency.updateCurrency` (`getsGuiCurrency`,
/// sprite 21365): 9-element `IconButtonIdItem` payload + 7 more fields = 16 elements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CurrencyEntry {
    pub id: u32,
    pub name: String,
    pub icon: String,
    pub amount: u32,
    pub quality: u32,
    pub max_allowed: u32,
    pub max_weekly: u32,
    pub current_weekly: u32,
    /// Its place inside its category.
    pub order: u32,
    pub category: u32,
    pub category_label: String,
    /// The place of its category in the tab.
    pub category_order: u32,
    /// The tooltip line that says whether the legacy shares it.
    pub type_line: String,
}

impl CurrencyEntry {
    /// Pack into the exact 16-element flat layout expected by `Inventory.Currency.updateCurrency`.
    pub fn push_values(&self, out: &mut Vec<Value>) {
        out.push(Value::Number(ICON_TYPE_ITEM));
        out.push(Value::Number(f64::from(self.id)));
        out.push(Value::String(self.name.clone()));
        out.push(Value::String(self.icon.clone()));
        out.push(Value::Number(f64::from(self.amount)));
        out.push(Value::Number(f64::from(self.quality)));
        out.push(Value::Number(0.0)); // containerID
        out.push(Value::Number(0.0)); // timerID
        out.push(Value::Number(0.0)); // rangeEnum
        out.push(Value::Number(f64::from(self.max_allowed)));
        out.push(Value::Number(f64::from(self.max_weekly)));
        out.push(Value::Number(f64::from(self.current_weekly)));
        out.push(Value::Number(f64::from(self.order)));
        out.push(Value::Number(f64::from(self.category)));
        out.push(Value::String(self.category_label.clone()));
        out.push(Value::Number(f64::from(self.category_order)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removed_and_updated_missions_come_after_their_owner() {
        assert_eq!(
            build_quest_ids_args(1.0, [70, 71]),
            [1.0, 70.0, 71.0].map(Value::Number)
        );
    }

    #[test]
    fn a_tracked_class_mission_reaches_the_tracker_as_parse_tracked_mission_reads_it() {
        let speak = MissionEntry {
            id: 7,
            title: "Attack of the Flesh Raiders".into(),
            is_tracked: true,
            is_class_quest: true,
            tasks: vec![
                MissionTask {
                    text: "Speak to Derrin Weller".into(),
                    current: 0,
                    max: 1,
                },
                MissionTask {
                    text: "Kill Flesh Raiders".into(),
                    current: 2,
                    max: 6,
                },
            ],
            ..Default::default()
        };
        let hidden = MissionEntry {
            id: 8,
            is_tracked: false,
            ..Default::default()
        };
        let args = build_tracked_quests_args(&[speak.clone(), hidden]);
        // 14 fields, then 5 a task; the untracked mission is left out.
        assert_eq!(args.len(), 14 + 2 * 5);
        assert_eq!(args[0], Value::Number(7.0));
        assert_eq!(args[4], Value::String("Attack of the Flesh Raiders".into()));
        assert_eq!(args[8], Value::Number(1.0), "the class bit");
        assert_eq!(args[13], Value::Number(2.0), "two tasks");
        // The line alone, then a line with its count.
        assert_eq!(args[17], Value::Number(2.0));
        assert_eq!(args[18], Value::String("Speak to Derrin Weller".into()));
        assert_eq!(&args[20..22], &[Value::Number(2.0), Value::Number(6.0)]);
        assert_eq!(args[22], Value::Number(3.0));
        // A task done leaves the tracker; the step's others stay.
        let mut done = speak;
        done.tasks[0].current = 1;
        let args = build_tracked_quests_args(&[done]);
        assert_eq!(args.len(), 14 + 5);
        assert_eq!(args[13], Value::Number(1.0), "one task left");
        assert_eq!(args[18], Value::String("Kill Flesh Raiders".into()));
    }

    #[test]
    fn a_task_done_updates_the_tracked_mission_in_place_and_only_a_finished_one_leaves() {
        let task = |text: &str, current, max| MissionTask {
            text: text.into(),
            current,
            max,
        };
        let holograms = MissionEntry {
            id: 9,
            title: "The Path of a Jedi".into(),
            is_tracked: true,
            is_class_quest: true,
            tasks: ["Northeast", "Northwest", "Southeast", "Southwest"]
                .iter()
                .map(|w| task(&format!("Recover the {w} Hologram"), 0, 1))
                .collect(),
            ..Default::default()
        };
        let raiders = MissionEntry {
            id: 4,
            title: "Attack of the Flesh Raiders".into(),
            is_tracked: true,
            tasks: vec![task("Kill Flesh Raiders", 2, 6)],
            ..Default::default()
        };
        let lines = |args: &[Value]| -> Vec<String> {
            args.iter()
                .filter_map(|v| match v {
                    Value::String(s) if s.starts_with("Recover") || s.starts_with("Kill") => {
                        Some(s.clone())
                    }
                    _ => None,
                })
                .collect()
        };
        let before = vec![holograms.clone(), raiders.clone()];

        // One hologram recovered: no removal, the mission comes back with the
        // other three lines and the other mission stays.
        let mut one = holograms.clone();
        one.tasks[0].current = 1;
        let calls = tracker_calls(&before, &[one.clone(), raiders.clone()]);
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(calls[0].0, "onUpdateTrackedQuests");
        assert_eq!(calls[0].1[0], Value::Number(9.0));
        assert_eq!(calls[0].1[13], Value::Number(3.0), "three tasks left");
        assert_eq!(
            lines(&calls[0].1),
            [
                "Recover the Northwest Hologram",
                "Recover the Southeast Hologram",
                "Recover the Southwest Hologram",
                "Kill Flesh Raiders",
            ]
        );

        // Three of four: the last line stays, the mission never leaves.
        let mut three = one.clone();
        three.tasks[1].current = 1;
        three.tasks[3].current = 1;
        let calls = tracker_calls(&[one.clone()], &[three.clone()]);
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(lines(&calls[0].1), ["Recover the Southeast Hologram"]);

        // The step moves on: the next step's line, still no removal.
        let mut next = three.clone();
        next.tasks = vec![task("Report to Master Yuon Par", 0, 1)];
        let calls = tracker_calls(&[three], &[next.clone()]);
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(
            calls[0].1[18],
            Value::String("Report to Master Yuon Par".into())
        );

        // A kill count goes up: the same line with the new count.
        let mut kill = raiders.clone();
        kill.tasks[0].current = 3;
        let calls = tracker_calls(&[next.clone(), raiders], &[next.clone(), kill]);
        assert_eq!(calls.len(), 1, "{calls:?}");
        let k = calls[0].1.len() - 5;
        assert_eq!(
            &calls[0].1[k + 1..k + 3],
            &[Value::Number(3.0), Value::Number(6.0)]
        );

        // Handed in: the mission leaves the tracker and nothing is sent back.
        let calls = tracker_calls(&[next.clone()], &[]);
        assert_eq!(calls, [("onRemoveTrackedQuests", vec![Value::Number(9.0)])]);

        // Untracked from the log: it leaves too.
        let mut untracked = next.clone();
        untracked.is_tracked = false;
        let calls = tracker_calls(&[next], &[untracked]);
        assert_eq!(calls, [("onRemoveTrackedQuests", vec![Value::Number(9.0)])]);
    }

    #[test]
    fn the_journal_ends_with_the_rewards_as_the_log_reads_them() {
        let mission = MissionEntry {
            title: "Attack of the Flesh Raiders".into(),
            image: "cdx.location.tython.the_gnarls".into(),
            tasks: vec![MissionTask {
                text: "Defeat Flesh Raiders".into(),
                current: 0,
                max: 10,
            }],
            rewards: MissionRewards {
                experience: 448,
                credits: 15,
                items: vec![RewardItemEntry {
                    id: 3,
                    name: "Medpac".into(),
                    icon: "minormedpac".into(),
                    quality: 2,
                    count: 1,
                    is_provided: true,
                }],
            },
            ..Default::default()
        };
        let Value::List(args) = mission.journal_details_value() else {
            panic!("a list");
        };
        assert_eq!(args[16], Value::Number(1.0), "story difficulty");
        assert_eq!(
            args[17],
            Value::String("cdx.location.tython.the_gnarls".into())
        );
        assert_eq!(args[22], Value::String("Defeat Flesh Raiders: 0/10".into()));
        let rewards = &args[24..];
        assert_eq!(
            &rewards[..3],
            &[
                Value::Number(448.0),
                Value::Number(15.0),
                Value::Number(0.0)
            ]
        );
        assert_eq!(rewards[3], Value::Number(ICON_TYPE_ITEM));
        assert_eq!(rewards[6], Value::String("minormedpac".into()));
        assert_eq!(rewards.len(), 3 + 10);
        assert_eq!(rewards[12], Value::Bool(false));
    }

    #[test]
    fn the_journal_shows_a_count_only_when_a_task_asks_for_more_than_one() {
        let one = MissionTask {
            text: "Speak to Derrin Weller".into(),
            current: 1,
            max: 1,
        };
        assert_eq!(one.journal_label(), "Speak to Derrin Weller");
        assert!(one.is_complete());
        let six = MissionTask {
            text: "Kill Flesh Raiders".into(),
            current: 2,
            max: 6,
        };
        assert_eq!(six.journal_label(), "Kill Flesh Raiders: 2/6");
        assert!(!six.is_complete());
    }

    #[test]
    fn a_class_mission_reaches_the_log_list_as_a_story_quest() {
        let m = MissionEntry {
            id: 7,
            is_class_quest: true,
            ..Default::default()
        };
        let args = build_add_quests_args(1.0, &[m]);
        assert_eq!(
            args.last(),
            Some(&Value::Number(f64::from(
                crate::hsl_enums::QUEST_ICON_STORY
            )))
        );
    }

    #[test]
    fn mission_rewards_push_values_marks_provided_vs_selectable_items() {
        let rewards = MissionRewards {
            experience: 120,
            credits: 50,
            items: vec![
                RewardItemEntry {
                    id: 10,
                    name: "Provided Armor".into(),
                    icon: "chest_icon".into(),
                    quality: 2,
                    count: 1,
                    is_provided: true,
                },
                RewardItemEntry {
                    id: 11,
                    name: "Selectable Saber".into(),
                    icon: "saber_icon".into(),
                    quality: 3,
                    count: 0,
                    is_provided: false,
                },
            ],
        };
        let mut out = Vec::new();
        rewards.push_values(&mut out);
        assert_eq!(out.len(), 3 + 2 * 10);
        // First item is provided -> selectable = false.
        assert_eq!(out[12], Value::Bool(false));
        // Second item is selectable -> selectable = true, and count 0 omits text.
        assert_eq!(out[17], Value::String(String::new()));
        assert_eq!(out[22], Value::Bool(true));
    }
}
