//! Quests (`qst.` game objects): their title, level, rewards, branches,
//! steps and tasks.
//!
//! A quest holds a list of branches; a branch a list of numbered steps; a
//! step a list of tasks. Each task carries a state value
//! (`...4164287098`) that conversations' quest conditions name
//! ([`crate::cnv::QuestCondition::steps`]): the Jedi Knight ship droid's
//! conversation starts its main node when its quest is at step 11, the one
//! step of that quest holding the value its condition names. Most values
//! are particular to one step; a few repeat across steps and quests
//! (likely shared placeholders). Worked out on that quest.
//!
//! The names in brackets below are the ones the emu's field list gives.
//! Checked against the install on 2026-12-03 with `tor gom --show` on
//! `qst.location.open_world.imperial.act_1.bounty_hunter.the_mandilorian_killer`
//! and `qst.location.hoth.bonus.republic.area.taking_inventory`.
//!
//! Two fields carry string ids rather than text: the quest's title
//! (`qstQuestDefinitionGUID`, whose low half is 0) and each task's line
//! (`qstTaskStringid`). Both resolve in `str.qst`: the title of the
//! Mandalorian Killer quest is entry 88, and its first task's line is
//! entry 1003, "Use Your Ship's Holoterminal". [`crate::stb::lookup`] takes
//! the whole id, and matches every entry sharing its high half.

use crate::gom::fields::{Field, Fields, Value};

pub const BRANCHES: u64 = 0x4000_0005_05a2_a6d3;
pub const BRANCH_NUMBER: u64 = 0x4000_0000_308a_97a4;
/// A branch that ends the quest early (`qstBranchIsAlternateEnding`).
pub const BRANCH_ALTERNATE_ENDING: u64 = 0x4000_0001_c755_bdc0;
/// Branch-specific credit reward row (`qstBranchRewardsCredits`).
pub const BRANCH_REWARDS_CREDITS: u64 = 0x4000_000b_8c27_9059;
/// Mapping from internal branch IDs to branch numbers (`qstBranchIdToBranchNumber`).
pub const BRANCH_ID_MAP: u64 = 0x4000_004e_6f67_7098;
pub const STEPS: u64 = 0x4000_0005_05a2_a6d1;
pub const STEP_NUMBER: u64 = 0x4000_0000_308a_9b02;
/// Journal entry string IDs for a step (`qstStepJournalEntryStringIdList`).
pub const STEP_JOURNAL_ENTRIES: u64 = 0x4000_0034_c8b8_9fb1;
pub const TASKS: u64 = 0x4000_0005_05a2_a6d0;
/// The quest variables a task or a step sets when it is done (a list of
/// variable ids). The Consular's "Recover the Northeast Hologram" sets
/// `qm_used_northeast_holo`, which its statue's script then answers with
/// "already used"; "Take the Taxi to the Gnarls" sets
/// `qm_gnarls_arrival_triggered`, which lets the first statue play.
pub const DONE_SETS: u64 = 0x4000_0034_c8b8_9fb0;
/// A step's phasing: spawners and encounters (by record id) the step shows
/// or hides, each an object carrying [`PHASE_SHOWN`] or [`PHASE_HIDDEN`].
/// One the step doesn't name keeps the state an earlier step gave it.
pub const STEP_PHASES: u64 = 0x4000_000a_731c_d8be;
/// The branches a step leads to when it is done, by number: a step where
/// the mission forks lists each way it can go (Dark Temptations' "Speak to
/// Ranna Tao'Ven" leads to 5 or 6), and a branch's last step names the one
/// it merges into (12). Empty: the next step of the same branch.
pub const STEP_NEXT_BRANCHES: u64 = 0x4000_0001_5a78_fe7d;
pub const PHASE_SHOWN: u64 = 0x4000_0000_5b20_eaaa;
pub const PHASE_HIDDEN: u64 = 0x4000_0000_3aef_5105;
/// Variable gating a spawner inside [`STEP_PHASES`] (`qstSpawnerVariable`).
pub const STEP_SPAWNER_VARIABLE: u64 = 0x4000_0034_d36c_a501;
/// Variable gating client-only spawner states on a step (`qstStepClientOnlySpawnerStateVariableId`).
pub const STEP_CLIENT_SPAWNER_VAR: u64 = 0x4000_0034_d42a_9fc9;
/// The quest's item variables: each counts one item record the player
/// holds for the quest ([`ITEM_VARIABLE_ITEM`]), up to its most
/// ([`TASK_MAX_COUNT`]). A task whose own variable ([`TASK_ID`]) is one of
/// them is done by holding its count of the item: High-Tech Savages'
/// "Recover a Key from a Flesh Raider Warmaster" tracks
/// `item_raider_lieutenants_key` (`itm.….flesh_raider_lieutenants_key`,
/// most 1), Pilgrim Medicine's "Collect Manka Cat Teeth" `manka_cat_teeth`
/// (most 6).
pub const ITEM_VARIABLES: u64 = 0x4000_0007_ad64_0054;
/// The item record an item variable counts.
pub const ITEM_VARIABLE_ITEM: u64 = 0x4000_000a_2d7b_8798;
/// The item variables whose items a step hands the player when it is
/// reached (High-Tech Savages' "take the weapons" branch gives
/// `itm_flesh_raider_weapons`).
pub const STEP_ITEMS_GIVEN: u64 = 0x4000_0034_d36c_a502;
/// The item variables whose items a step takes back when it is reached
/// (High-Tech Savages' last step takes the key and the weapons).
pub const STEP_ITEMS_TAKEN: u64 = 0x4000_0034_d36c_a504;

/// The quest's internal name (`qstQuestDefinitionName`), the same text as
/// the record's own name.
pub const NAME: u64 = 0x4000_0000_2afe_1a38;
/// The quest's on-screen title, as a string id in `str.qst`
/// (`qstQuestDefinitionGUID`; its low half is 0).
pub const TITLE: u64 = 0x4000_0000_2c1f_e412;
/// The level the quest is offered at (`qstXpLevel`).
pub const LEVEL: u64 = 0x4000_0000_ad6e_051c;
/// The level a player must be to take it (`qstReqMinLevel`).
pub const MIN_LEVEL: u64 = 0x4000_0000_2b8c_1cef;
pub const DIFFICULTY: u64 = 0x4000_0000_b0e9_baf2;
pub const CLASS_QUEST: u64 = 0x4000_0004_fea7_d8f4;
pub const BONUS_QUEST: u64 = 0x4000_0001_d217_0560;
pub const REPEATABLE: u64 = 0x4000_0000_2c98_4a81;
pub const ABANDONABLE: u64 = 0x4000_0018_9575_bff1;
/// The quest's row of the credits table (`qstRewardsCredits`): a key of
/// `qstrewardscreditsData`, whose row gives the credits by level.
pub const CREDITS: u64 = 0x4000_000b_8c27_905a;
/// The journal category's name, as a string id (`qstCategoryDisplayName`).
pub const CATEGORY: u64 = 0x4000_0035_0898_6660;
/// The quest's codex entry, as a codex id (`qstMissionIcon`).
pub const ICON: u64 = 0x4000_0029_e459_61b0;
pub const HIDDEN: u64 = 0x4000_0003_bdd6_f0f3;
/// The quest's category tags (`qstCategoryTags`), as map keys. Some of them
/// pick the icon the quest is shown with ([`MarkerKind::from_tags`]).
pub const CATEGORY_TAGS: u64 = 0x4000_010f_65a8_b3c0;
const TAG_STORY: i64 = -556_910_077_717_145_926;
const TAG_REPEATABLE: i64 = -7_504_336_769_529_289_130;
const TAG_EXPLORATION: i64 = 2_008_055_252_524_652_482;
const TAG_PVP: i64 = -9_183_069_649_482_714_247;
const TAG_ONBOARDING: i64 = 189_413_330_612_026_632;
const TAG_WORLD_ARC: i64 = 6_832_333_347_571_666_197;
/// What the character must have done to be given the quest, compiled the
/// way a conversation's condition is ([`crate::cnv::eval_condition`]):
/// A New Master asks for Slaying the Beast's [`QUEST_TERM_COMPLETED`].
pub const PREREQUISITE: u64 = 0x4000_0034_bc12_6755;
/// Conditional record reference (`qstReqCondition`).
pub const REQ_CONDITION: u64 = 0x4000_004e_3b32_6b48;

/// The quest terms the game works out rather than stores, named by their
/// number in a quest's variable space (`quest id << 16 | n`, as a world
/// script's toolbox names them): `is_on_quest`, `has_completed_quest` and
/// `is_eligible_for_quest`.
pub const QUEST_TERM_HELD: u64 = 1;
pub const QUEST_TERM_COMPLETED: u64 = 2;
pub const QUEST_TERM_ELIGIBLE: u64 = 4;
/// Neither held nor done.
pub const QUEST_TERM_NOT_STARTED: u64 = 5;

/// A task's own number within its step (`qstTaskId`), 1 to 18 seen.
pub const TASK_NUMBER: u64 = 0x4000_0000_4c85_bfc6;
/// The task's line, as a string id in `str.qst` (`qstTaskStringid`).
pub const TASK_TEXT: u64 = 0x4000_0000_2b8c_1db4;
/// The item the task tracks, when it tracks one (`qstTaskTrackingItemId`).
/// The emu's list of names gives the old name for this id; the record it
/// points at is the quest's own id with a low-half index, not an item.
pub const TASK_ID: u64 = 0x4000_0030_7860_fc01;
/// The state value conversations test.
pub const TASK_STATE: u64 = 0x4000_0041_6428_7098;
/// How many of the task's objects count (`qstTaskCountMax`).
pub const TASK_COUNT: u64 = 0x4000_0005_0862_14f0;
pub const TASK_MAX_COUNT: u64 = 0x4000_0000_2afe_250d;
/// The task's variable name (`qstVariableName`), such as `_b1_s1_t1`.
pub const TASK_VARIABLE: u64 = 0x4000_0000_2ade_c3c7;
/// The records a kill ticks: creature or placeable ids, as map keys
/// (`qstTaskObjects_2`).
pub const TASK_OBJECTS: u64 = 0x4000_0049_6ef4_d6a0;
/// The records an interaction ticks, as map keys
/// (`qstTaskInteractionObjects`).
pub const TASK_INTERACTS: u64 = 0x4000_0042_3de4_2f90;
/// The quest's variable lists, one per value type (`qstVariables…`): each
/// entry names a variable ([`TASK_VARIABLE`]) and gives its id
/// ([`VARIABLE_ID`]). A task's own variable is the one whose id is the
/// task's [`TASK_ID`]; conversations set variables by id
/// ([`crate::cnv::ACTION_EXPRESSION`]).
pub const VARIABLE_LISTS: [u64; 6] = [
    0x4000_0007_ad64_004f,
    0x4000_0007_ad64_0051,
    0x4000_0007_ad64_0052,
    0x4000_0007_ad64_0053,
    0x4000_0007_ad64_0054,
    0x4000_0007_ad64_005b,
];
/// Additional variable lists (instance, map note, utility, complex, link, permanent).
pub const EXTRA_VARIABLE_LISTS: [u64; 8] = [
    0x4000_0007_ad64_0055,
    0x4000_0007_ad64_0056,
    0x4000_0007_ad64_0057,
    0x4000_0007_ad64_0058,
    0x4000_0007_ad64_0059,
    0x4000_0007_ad64_005a,
    0x4000_0018_af9d_c3a6,
    0x4000_001b_6ad0_d201,
];
pub const VARIABLE_ID: u64 = 0x4000_0034_b21e_56a4;
/// A variable's starting value, which it holds until something sets it
/// (stored as an id-typed number). The Consular's hologram quest declares
/// `const_northeast` 1, `const_northwest` 2, `const_southeast` 3 and
/// `const_southwest` 4, which its masters' talks compare
/// `most_recently_used_holo` against.
pub const VARIABLE_DEFAULT: u64 = 0x4000_004e_3b39_9738;
/// An area a task points the player to (a map location's area id), found
/// anywhere inside the quest's tasks. "Take a Speeder to the Gnarls" names
/// Tython's.
pub const TASK_AREA: u64 = 0x4000_001c_e455_7d03;
/// Where a task sends the player: an object holding [`TASK_AREA`] and
/// [`TASK_MAP_PAGE`].
pub const TASK_LOCATION: u64 = 0x4000_0030_679d_7334;
/// The map page a task points to: FNV-1a of the page's `mapName` in upper
/// case, the page's own id ("Take a Speeder to the Gnarls" names the
/// Gnarls' page, "Secure the Gnarls Cavern" `map_int_gnarls_cave01`).
pub const TASK_MAP_PAGE: u64 = 0x4000_001c_e455_7d04;
/// The quest variable a task's script event sets ("Take a Speeder to the
/// Gnarls" names `hook_take_a_transport_to_the_gnarls`): one of the quest's
/// own variables, by id.
pub const TASK_HOOK: u64 = 0x4000_0034_d449_4960;
/// Variable that auto-completes this task when set (`qstTaskAutoCompleteVariable`).
pub const TASK_AUTO_COMPLETE_VAR: u64 = 0x4000_0034_d449_4961;
/// Flags on a task's hook (`qstHookFlags`).
pub const TASK_HOOK_FLAGS: u64 = 0x4000_004d_0336_6858;
/// The NPC a holocom task's call comes from (an `npc.…` name: "Click On
/// Your Holocom Button" in Attack of the Flesh Raiders names the holo
/// Derrin Weller, whose record names his conversation).
pub const TASK_HOLOCALL_NPC: u64 = 0x4000_0000_5d55_1476;
/// What the map marks for a task, as names: a map note
/// (`mpn.location.korriban.world.klorslug_infestation.egg_chamber`), a
/// spawner with the record it places and a number
/// (`spn.….overseer_tremel;npc.….overseer_tremel;291327631687680`), or an
/// encounter (`a:enc.….callef`).
pub const TASK_MAP_TARGETS: u64 = 0x4000_0004_bce1_f1c6;
/// Set on a task done by answering a holocom call (beside
/// [`TASK_HOLOCALL_NPC`]).
pub const TASK_HOLOCALL: u64 = 0x4000_0000_f61a_1708;
/// Hydra lifecycle hook objects attached to a quest step or task.
pub const HYDRA_ON_START: u64 = 0x4000_0003_e848_b9bb;
pub const HYDRA_ON_SUCCESS: u64 = 0x4000_0002_cdf0_591a;
pub const HYDRA_ON_INCREMENT: u64 = 0x4000_0003_daed_3b0a;
pub const HYDRA_FQN: u64 = 0x4000_000a_4fa1_4a1f;
pub const HYDRA_HOOK: u64 = 0x4000_0002_cdeb_4375;
pub const HYDRA_RUN_ONCE: u64 = 0x4000_0004_267b_45a3;
/// The shared state value of every quest's first step (branch 1, step 1),
/// which is also what a conversation sees for a quest the player has not
/// taken: the nodes that grant a quest test for it (`Master Satele Shan`
/// grants High-Tech Savages on a node that asks for it), and the Jedi
/// Knight's intro tests its global-variables quest, which nothing grants,
/// for it.
pub const UNSTARTED_STATE: i64 = 0x76f7_df05_cf70_f26c;

/// The shared state value of a quest's last step (4,189 of the install's
/// 9,442 quests end on it), which is also what a conversation sees for a
/// quest the player has finished: nodes test a quest for "not taken or
/// finished" as this and [`UNSTARTED_STATE`] together (Ranna Tao'Ven's
/// replies after the confrontation, which ends her extortion quest).
pub const FINAL_STATE: i64 = 0xc8db_32f4_ddab_5a75_u64 as i64;

/// A Hydra script hook attached to a quest step or task lifecycle event.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HydraScriptRef {
    /// The Hydra script prototype id (`qstHydraFQN`).
    pub script: u64,
    /// The custom event suffix (`qstHydraHook`).
    pub hook: String,
    /// Whether the hook is marked `qstHydraRunOnce`.
    pub run_once: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Task {
    /// Its number within the step (`qstTaskId`), from 1.
    pub number: i64,
    /// The item record this task tracks (`qstTaskTrackingItemId`).
    pub id: Option<u64>,
    /// Its line in `str.qst` (`qstTaskStringid`).
    pub text: Option<u64>,
    pub state: Option<i64>,
    /// How many objects count as one completion; 1 when the record leaves
    /// it out.
    pub count: i64,
    pub variable: Option<String>,
    /// The records a kill ticks, then those an interaction ticks.
    pub objects: Vec<u64>,
    pub interacts: Vec<u64>,
    /// The area it sends the player to ([`TASK_AREA`]).
    pub area: Option<u64>,
    /// The map page it points to ([`TASK_MAP_PAGE`]).
    pub map_page: Option<u64>,
    /// The quest variable its script event sets ([`TASK_HOOK`]).
    pub hook: Option<u64>,
    /// The NPC whose holocom call does this task ([`TASK_HOLOCALL_NPC`]).
    pub holocall_npc: Option<String>,
    /// Whether this task is done by answering a holocom call
    /// ([`TASK_HOLOCALL`]).
    pub holocall: bool,
    /// What the map marks for it ([`TASK_MAP_TARGETS`]), as stored.
    pub map_targets: Vec<String>,
    /// The quest variables it sets when done ([`DONE_SETS`]).
    pub done_sets: Vec<u64>,
    /// Variable that auto-completes this task when set (`qstTaskAutoCompleteVariable`).
    pub auto_complete: Option<u64>,
    /// Flags on the task hook (`qstHookFlags`).
    pub hook_flags: Option<i64>,
    /// Hydra hook run when this task begins (`qstHydraScriptOnStart`).
    pub hydra_on_start: Option<HydraScriptRef>,
    /// Hydra hook run when this task finishes (`qstHydraScriptOnSuccess`).
    pub hydra_on_success: Option<HydraScriptRef>,
    /// Hydra hook run when this task increments (`qstHydraScriptOnIncrement`).
    pub hydra_on_increment: Option<HydraScriptRef>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Step {
    pub number: i64,
    pub tasks: Vec<Task>,
    /// Journal description string IDs in `str.qst` (`qstStepJournalEntryStringIdList`).
    pub journal_entries: Vec<u64>,
    /// The records this step shows (`true`) or hides (`false`), from
    /// [`STEP_PHASES`]; a named record with neither flag is left out.
    pub phases: Vec<(u64, bool)>,
    /// Variable IDs gating spawners on this step (`qstSpawnerVariable`, `qstStepClientOnlySpawnerStateVariableId`).
    pub spawner_variables: Vec<u64>,
    /// The branches it leads to ([`STEP_NEXT_BRANCHES`]).
    pub next_branches: Vec<i64>,
    /// Compiled prerequisite condition expression on the step, when present (`qstReqExpression`).
    pub condition: Vec<u64>,
    /// Conditional record reference on the step, when present (`qstReqCondition`).
    pub req_condition: Option<u64>,
    /// The quest variables it sets when done ([`DONE_SETS`]).
    pub done_sets: Vec<u64>,
    /// The item variables whose items it gives ([`STEP_ITEMS_GIVEN`]) and
    /// takes back ([`STEP_ITEMS_TAKEN`]) when reached.
    pub items_given: Vec<u64>,
    pub items_taken: Vec<u64>,
    /// Hydra hook run when this step begins (`qstHydraScriptOnStart`).
    pub hydra_on_start: Option<HydraScriptRef>,
    /// Hydra hook run when this step finishes (`qstHydraScriptOnSuccess`).
    pub hydra_on_success: Option<HydraScriptRef>,
    /// Hydra hook run when a task in this step increments (`qstHydraScriptOnIncrement`).
    pub hydra_on_increment: Option<HydraScriptRef>,
}

/// The kind of icon a mission is shown with, over its giver's head and on the
/// map. The game goes by the mission's category tags, not by whether it
/// belongs to a class story or can be repeated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MarkerKind {
    #[default]
    Standard,
    Story,
    Repeatable,
    Exploration,
    Pvp,
    Onboarding,
    WorldArc,
}

impl MarkerKind {
    /// The kind a quest's category tags give it. With several of these tags,
    /// the first in this order counts.
    pub fn from_tags(tags: &[i64]) -> MarkerKind {
        [
            (TAG_STORY, MarkerKind::Story),
            (TAG_REPEATABLE, MarkerKind::Repeatable),
            (TAG_EXPLORATION, MarkerKind::Exploration),
            (TAG_PVP, MarkerKind::Pvp),
            (TAG_ONBOARDING, MarkerKind::Onboarding),
            (TAG_WORLD_ARC, MarkerKind::WorldArc),
        ]
        .into_iter()
        .find(|(tag, _)| tags.contains(tag))
        .map_or(MarkerKind::Standard, |(_, kind)| kind)
    }

    /// The kind to show for a character with a mission of this kind and one of
    /// kind `other`. A story mission wins, and any special kind wins over the
    /// standard one.
    pub fn or(self, other: MarkerKind) -> MarkerKind {
        if self == MarkerKind::Standard || other == MarkerKind::Story {
            other
        } else {
            self
        }
    }
}

/// One of a quest's item variables ([`ITEM_VARIABLES`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuestItem {
    /// The variable's id, in the quest's variable space.
    pub variable: u64,
    /// The item record it counts (`itm.…`).
    pub item: u64,
    /// The most of the item the quest lets the player hold; 1 when left out.
    pub max: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Branch {
    pub number: i64,
    /// Whether reaching this branch ends the quest (`qstBranchIsAlternateEnding`).
    pub alternate_ending: bool,
    /// Branch-specific credit reward row (`qstBranchRewardsCredits`).
    pub credits: Option<i64>,
    /// Compiled prerequisite condition expression on the branch, when present (`qstReqExpression`).
    pub condition: Vec<u64>,
    /// Conditional record reference on the branch, when present (`qstReqCondition`).
    pub req_condition: Option<u64>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quest {
    pub name: Option<String>,
    pub title: Option<u64>,
    pub level: Option<i64>,
    pub min_level: Option<i64>,
    pub difficulty: Option<i64>,
    pub class_quest: bool,
    pub bonus: bool,
    pub repeatable: bool,
    pub abandonable: bool,
    pub credits: Option<i64>,
    pub category: Option<u64>,
    pub icon: Option<String>,
    pub hidden: bool,
    /// The icon its category tags give it ([`CATEGORY_TAGS`]).
    pub marker: MarkerKind,
    pub branches: Vec<Branch>,
    /// Internal branch ID to branch number mapping (`qstBranchIdToBranchNumber`).
    pub branch_id_map: Vec<(i64, i64)>,
    /// Every variable the quest declares: its id and name.
    pub variables: Vec<(u64, String)>,
    /// The variables that start at a value ([`VARIABLE_DEFAULT`]): id and
    /// value.
    pub defaults: Vec<(u64, i64)>,
    /// The areas its tasks point to, first seen first, without repeats.
    pub areas: Vec<u64>,
    /// Its prerequisite ([`PREREQUISITE`]), as compiled tokens.
    pub prerequisite: Vec<u64>,
    /// Conditional record reference (`qstReqCondition`).
    pub req_condition: Option<u64>,
    /// Its item variables ([`ITEM_VARIABLES`]).
    pub items: Vec<QuestItem>,
}

impl Quest {
    /// Every step, branch by branch, with its branch's number.
    pub fn steps(&self) -> impl Iterator<Item = (&Branch, &Step)> {
        self.branches
            .iter()
            .flat_map(|b| b.steps.iter().map(move |s| (b, s)))
    }

    /// Every task in the quest.
    pub fn tasks(&self) -> impl Iterator<Item = (&Branch, &Step, &Task)> {
        self.steps()
            .flat_map(|(b, s)| s.tasks.iter().map(move |t| (b, s, t)))
    }

    /// The task a variable id belongs to: (branch, step, task number).
    pub fn task_of_variable(&self, variable: u64) -> Option<(i64, i64, i64)> {
        self.tasks()
            .find(|(_, _, t)| t.id == Some(variable))
            .map(|(b, s, t)| (b.number, s.number, t.number))
    }

    /// A variable's name, by id.
    pub fn variable_name(&self, variable: u64) -> Option<&str> {
        self.variables
            .iter()
            .find(|(id, _)| *id == variable)
            .map(|(_, name)| name.as_str())
    }

    /// The value a variable starts at, if the quest gives it one.
    pub fn default_of(&self, variable: u64) -> Option<i64> {
        self.defaults
            .iter()
            .find(|(id, _)| *id == variable)
            .map(|(_, v)| *v)
    }

    /// Whether any task of the quest carries `state`.
    pub fn has_state(&self, state: i64) -> bool {
        self.tasks().any(|(_, _, t)| t.state == Some(state))
    }

    /// The state values of step `number` (first branch that has it): what
    /// a conversation sees while the quest is at that step.
    /// `number` as a quest log names a step: its own number in the first
    /// branch, the branch in the thousands for a later one (branch 12's
    /// first step is 12001), as `swtor_world::quests::step_number` makes it.
    pub fn states_at(&self, number: i64) -> Vec<i64> {
        self.steps()
            .find(|(b, s)| {
                s.number == number || (b.number > 1 && b.number * 1000 + s.number == number)
            })
            .map(|(_, s)| s.tasks.iter().filter_map(|t| t.state).collect())
            .unwrap_or_default()
    }
}

/// A task's key in a quest log: its branch, its step and its number, packed
/// so that steps of 1,023 or fewer fit. The log stores counts by this key
/// ([`crate::qst::Task`] itself is data, not state).
pub fn task_key(branch: i64, step: i64, number: i64) -> u32 {
    let part = |n: i64| (n.clamp(0, 0x3ff) as u32) & 0x3ff;
    part(branch) << 20 | part(step) << 10 | part(number)
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn objects(v: Option<&Value>) -> impl Iterator<Item = &Vec<Field>> {
    let items: &[Value] = match v {
        Some(Value::List(items)) => items,
        _ => &[],
    };
    items.iter().filter_map(|x| match x {
        Value::Object(f) => Some(f),
        _ => None,
    })
}

/// A step's phasing map: each record with its show or hide flag.
fn phases(v: Option<&Value>) -> Vec<(u64, bool)> {
    let Some(Value::Map(entries)) = v else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|(k, v)| {
            let (Value::Ref(id) | Value::Ref2(id)) = *k else {
                return None;
            };
            let Value::Object(f) = v else {
                return None;
            };
            if flag(get(f, PHASE_HIDDEN)) {
                Some((id, false))
            } else if flag(get(f, PHASE_SHOWN)) {
                Some((id, true))
            } else {
                None
            }
        })
        .collect()
}

fn int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Int(i) | Value::Enum(i)) => Some(*i),
        _ => None,
    }
}

fn flag(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true)))
}

fn text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::Str(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// A string id, as the low 32 bits name in the table its high half picks.
fn string_id(v: Option<&Value>) -> Option<u64> {
    match v {
        Some(Value::Int(i)) if *i > 0 => Some(*i as u64),
        _ => None,
    }
}

fn ref_id(v: Option<&Value>) -> Option<u64> {
    match v {
        Some(Value::Ref(id) | Value::Ref2(id)) if *id != 0 => Some(*id),
        _ => None,
    }
}

/// The record ids a map holds as its keys.
fn map_keys(v: Option<&Value>) -> Vec<u64> {
    let entries = match v {
        Some(Value::Map(entries)) => entries,
        _ => return vec![],
    };
    let mut ids: Vec<u64> = entries
        .iter()
        .filter_map(|(key, _)| ref_id(Some(key)))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn hydra_ref(v: Option<&Value>) -> Option<HydraScriptRef> {
    let Value::Object(fields) = v? else {
        return None;
    };
    let script = ref_id(get(fields, HYDRA_FQN))?;
    let hook = text(get(fields, HYDRA_HOOK)).unwrap_or_default();
    if hook.is_empty() {
        return None;
    }
    Some(HydraScriptRef {
        script,
        hook: hook.trim().to_string(),
        run_once: flag(get(fields, HYDRA_RUN_ONCE)),
    })
}

fn task(fields: &[Field]) -> Task {
    Task {
        number: int(get(fields, TASK_NUMBER)).unwrap_or(0),
        id: ref_id(get(fields, TASK_ID)),
        text: string_id(get(fields, TASK_TEXT)),
        state: int(get(fields, TASK_STATE)),
        count: int(get(fields, TASK_COUNT))
            .or_else(|| int(get(fields, TASK_MAX_COUNT)))
            .filter(|n| *n > 0)
            .unwrap_or(1),
        variable: text(get(fields, TASK_VARIABLE)),
        objects: map_keys(get(fields, TASK_OBJECTS)),
        interacts: map_keys(get(fields, TASK_INTERACTS)),
        map_page: match get(fields, TASK_LOCATION) {
            Some(Value::Object(at)) => int(get(at, TASK_MAP_PAGE)).map(|p| p as u64),
            _ => None,
        },
        area: match get(fields, TASK_LOCATION) {
            Some(Value::Object(at)) => ref_id(get(at, TASK_AREA)).filter(|a| *a != 0),
            _ => None,
        },
        hook: ref_id(get(fields, TASK_HOOK)),
        holocall_npc: text(get(fields, TASK_HOLOCALL_NPC)).filter(|n| n.starts_with("npc.")),
        holocall: flag(get(fields, TASK_HOLOCALL)),
        map_targets: match get(fields, TASK_MAP_TARGETS) {
            Some(Value::List(items)) => items
                .iter()
                .filter_map(|i| match i {
                    Value::Str(s) if !s.is_empty() => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        },
        done_sets: ref_list(get(fields, DONE_SETS)),
        auto_complete: ref_id(get(fields, TASK_AUTO_COMPLETE_VAR)),
        hook_flags: int(get(fields, TASK_HOOK_FLAGS)),
        hydra_on_start: hydra_ref(get(fields, HYDRA_ON_START)),
        hydra_on_success: hydra_ref(get(fields, HYDRA_ON_SUCCESS)),
        hydra_on_increment: hydra_ref(get(fields, HYDRA_ON_INCREMENT)),
    }
}

/// Compiled expression tokens (`qstReqExpression`).
fn condition_tokens(v: Option<&Value>) -> Vec<u64> {
    match v {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|i| match i {
                Value::Ref(r) | Value::Ref2(r) => Some(*r),
                Value::Int(n) => Some(*n as u64),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Variable IDs referenced inside a step's phasing map (`qstSpawnerVariable`)
/// and client-only spawner variable (`qstStepClientOnlySpawnerStateVariableId`).
fn step_spawner_variables(fields: &[Field]) -> Vec<u64> {
    let mut vars = Vec::new();
    if let Some(id) = ref_id(get(fields, STEP_CLIENT_SPAWNER_VAR)) {
        vars.push(id);
    }
    if let Some(Value::Map(entries)) = get(fields, STEP_PHASES) {
        for (_, v) in entries {
            if let Value::Object(f) = v
                && let Some(id) = ref_id(get(f, STEP_SPAWNER_VARIABLE))
                && !vars.contains(&id)
            {
                vars.push(id);
            }
        }
    }
    vars
}

/// A list of record or variable ids.
fn ref_list(v: Option<&Value>) -> Vec<u64> {
    match v {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|v| match *v {
                Value::Ref(id) | Value::Ref2(id) if id != 0 => Some(id),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A quest's structure from its decoded fields; `None` if it has no
/// branches.
pub fn read(fields: &Fields) -> Option<Quest> {
    get(&fields.fields, BRANCHES)?;
    let branches = objects(get(&fields.fields, BRANCHES))
        .map(|b| Branch {
            number: int(get(b, BRANCH_NUMBER)).unwrap_or(0),
            alternate_ending: flag(get(b, BRANCH_ALTERNATE_ENDING)),
            credits: int(get(b, BRANCH_REWARDS_CREDITS)),
            condition: condition_tokens(get(b, PREREQUISITE)),
            req_condition: ref_id(get(b, REQ_CONDITION)),
            steps: objects(get(b, STEPS))
                .map(|s| {
                    let journal_entries = match get(s, STEP_JOURNAL_ENTRIES) {
                        Some(Value::List(items)) => items
                            .iter()
                            .filter_map(|v| match *v {
                                Value::Int(n) => Some(n as u64),
                                Value::Ref(id) | Value::Ref2(id) => Some(id),
                                _ => None,
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                    Step {
                        number: int(get(s, STEP_NUMBER)).unwrap_or(0),
                        tasks: objects(get(s, TASKS)).map(|t| task(t)).collect(),
                        journal_entries,
                        phases: phases(get(s, STEP_PHASES)),
                        spawner_variables: step_spawner_variables(s),
                        next_branches: match get(s, STEP_NEXT_BRANCHES) {
                            Some(Value::List(items)) => {
                                items.iter().filter_map(|v| int(Some(v))).collect()
                            }
                            _ => Vec::new(),
                        },
                        condition: condition_tokens(get(s, PREREQUISITE)),
                        req_condition: ref_id(get(s, REQ_CONDITION)),
                        done_sets: ref_list(get(s, DONE_SETS)),
                        items_given: ref_list(get(s, STEP_ITEMS_GIVEN)),
                        items_taken: ref_list(get(s, STEP_ITEMS_TAKEN)),
                        hydra_on_start: hydra_ref(get(s, HYDRA_ON_START)),
                        hydra_on_success: hydra_ref(get(s, HYDRA_ON_SUCCESS)),
                        hydra_on_increment: hydra_ref(get(s, HYDRA_ON_INCREMENT)),
                    }
                })
                .collect(),
        })
        .collect();
    let mut variables: Vec<(u64, String)> = Vec::new();
    let mut defaults: Vec<(u64, i64)> = Vec::new();
    for list in VARIABLE_LISTS.iter().chain(EXTRA_VARIABLE_LISTS.iter()) {
        for v in objects(get(&fields.fields, *list)) {
            let Some(id) = ref_id(get(v, VARIABLE_ID)) else {
                continue;
            };
            if let Some(name) = text(get(v, TASK_VARIABLE))
                && !variables.iter().any(|(existing, _)| *existing == id)
            {
                variables.push((id, name));
            }
            if let Some(val) = match get(v, VARIABLE_DEFAULT) {
                Some(Value::Ref(n) | Value::Ref2(n)) => Some(*n as i64),
                Some(Value::Int(n)) => Some(*n),
                _ => None,
            } && !defaults.iter().any(|(existing, _)| *existing == id)
            {
                defaults.push((id, val));
            }
        }
    }
    let branch_id_map = match get(&fields.fields, BRANCH_ID_MAP) {
        Some(Value::Map(entries)) => entries
            .iter()
            .filter_map(|(k, v)| Some((int(Some(k))?, int(Some(v))?)))
            .collect(),
        _ => Vec::new(),
    };
    Some(Quest {
        name: text(get(&fields.fields, NAME)),
        title: string_id(get(&fields.fields, TITLE)),
        level: int(get(&fields.fields, LEVEL)),
        min_level: int(get(&fields.fields, MIN_LEVEL)),
        difficulty: int(get(&fields.fields, DIFFICULTY)),
        class_quest: flag(get(&fields.fields, CLASS_QUEST)),
        bonus: flag(get(&fields.fields, BONUS_QUEST)),
        repeatable: flag(get(&fields.fields, REPEATABLE)),
        abandonable: flag(get(&fields.fields, ABANDONABLE)),
        credits: int(get(&fields.fields, CREDITS)),
        category: string_id(get(&fields.fields, CATEGORY)),
        icon: text(get(&fields.fields, ICON)),
        hidden: flag(get(&fields.fields, HIDDEN)),
        marker: match get(&fields.fields, CATEGORY_TAGS) {
            Some(Value::Map(entries)) => {
                let tags: Vec<i64> = entries.iter().filter_map(|(k, _)| int(Some(k))).collect();
                MarkerKind::from_tags(&tags)
            }
            _ => MarkerKind::Standard,
        },
        branches,
        branch_id_map,
        variables,
        defaults,
        prerequisite: condition_tokens(get(&fields.fields, PREREQUISITE)),
        req_condition: ref_id(get(&fields.fields, REQ_CONDITION)),
        items: objects(get(&fields.fields, ITEM_VARIABLES))
            .filter_map(|v| {
                Some(QuestItem {
                    variable: ref_id(get(v, VARIABLE_ID))?,
                    item: ref_id(get(v, ITEM_VARIABLE_ITEM))?,
                    max: int(get(v, TASK_MAX_COUNT)).filter(|n| *n > 0).unwrap_or(1),
                })
            })
            .collect(),
        areas: {
            let mut areas = vec![];
            for b in objects(get(&fields.fields, BRANCHES)) {
                find_refs(b, TASK_AREA, &mut areas);
            }
            areas
        },
    })
}

/// Every reference held by field `id` anywhere inside `fields`, appended to
/// `out` without repeats.
fn find_refs(fields: &[Field], id: u64, out: &mut Vec<u64>) {
    for f in fields {
        if f.id == id
            && let Some(r) = ref_id(Some(&f.value))
            && !out.contains(&r)
        {
            out.push(r);
        }
        walk_value(&f.value, id, out);
    }
}

fn walk_value(v: &Value, id: u64, out: &mut Vec<u64>) {
    match v {
        Value::Object(fields) => find_refs(fields, id, out),
        Value::List(items) => items.iter().for_each(|i| walk_value(i, id, out)),
        Value::Map(entries) => entries.iter().for_each(|(_, v)| walk_value(v, id, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn step(number: i64, state: i64) -> Value {
        Value::Object(vec![
            f(STEP_NUMBER, Value::Int(number)),
            f(
                TASKS,
                Value::List(vec![Value::Object(vec![
                    f(TASK_NUMBER, Value::Int(1)),
                    f(TASK_ID, Value::Ref(0xabcd_0000 + number as u64)),
                    f(TASK_STATE, Value::Int(state)),
                    f(TASK_TEXT, Value::Int(0x0001_79d2_0000_03eb)),
                    f(TASK_COUNT, Value::Int(3)),
                    f(
                        TASK_OBJECTS,
                        Value::Map(vec![(Value::Ref(0xaa), Value::Object(vec![]))]),
                    ),
                    f(
                        TASK_INTERACTS,
                        Value::Map(vec![(Value::Ref(0xbb), Value::Bool(true))]),
                    ),
                ])]),
            ),
        ])
    }

    fn quest() -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                f(NAME, Value::Str("qst.test".into())),
                f(TITLE, Value::Int(0x0001_79d2_0000_0000)),
                f(LEVEL, Value::Int(32)),
                f(MIN_LEVEL, Value::Int(30)),
                f(CLASS_QUEST, Value::Bool(true)),
                f(REPEATABLE, Value::Bool(true)),
                f(CREDITS, Value::Int(1500)),
                f(ICON, Value::Str("cdx.test".into())),
                f(
                    BRANCHES,
                    Value::List(vec![Value::Object(vec![
                        f(BRANCH_NUMBER, Value::Int(1)),
                        f(STEPS, Value::List(vec![step(1, 100), step(2, 200)])),
                    ])]),
                ),
            ],
        }
    }

    #[test]
    fn category_tags_pick_the_icon() {
        assert_eq!(read(&quest()).unwrap().marker, MarkerKind::Standard);
        let tagged = |tags: &[i64]| {
            let mut fields = quest();
            let tags = tags.iter().map(|t| (Value::Int(*t), Value::Bool(true)));
            fields
                .fields
                .push(f(CATEGORY_TAGS, Value::Map(tags.collect())));
            read(&fields).unwrap().marker
        };
        // A tag without an icon of its own leaves the standard one.
        assert_eq!(tagged(&[3_465_947_290_801_567_056]), MarkerKind::Standard);
        assert_eq!(
            tagged(&[3_739_806_813_211_293_751, TAG_STORY]),
            MarkerKind::Story
        );
        assert_eq!(
            tagged(&[1_458_754_606_880_826_505, TAG_REPEATABLE]),
            MarkerKind::Repeatable
        );
        assert_eq!(tagged(&[TAG_EXPLORATION]), MarkerKind::Exploration);
        assert_eq!(tagged(&[TAG_WORLD_ARC, TAG_PVP]), MarkerKind::Pvp);
    }

    #[test]
    fn a_story_mission_wins_the_icon() {
        use MarkerKind::*;
        assert_eq!(Standard.or(Repeatable), Repeatable);
        assert_eq!(Repeatable.or(Standard), Repeatable);
        assert_eq!(Repeatable.or(Exploration), Repeatable);
        assert_eq!(Repeatable.or(Story), Story);
        assert_eq!(Story.or(Repeatable), Story);
    }

    #[test]
    fn a_later_branch_step_is_found_by_its_log_number() {
        let step = |number, state| Step {
            number,
            tasks: vec![Task {
                state: Some(state),
                ..Task::default()
            }],
            ..Step::default()
        };
        let q = Quest {
            branches: vec![
                Branch {
                    number: 1,
                    steps: vec![step(1, 100)],
                    ..Branch::default()
                },
                Branch {
                    number: 12,
                    steps: vec![step(1, 1201)],
                    ..Branch::default()
                },
            ],
            ..Quest::default()
        };
        assert_eq!(q.states_at(1), [100]);
        assert_eq!(q.states_at(12001), [1201]);
        assert!(q.states_at(12002).is_empty());
    }

    #[test]
    fn reads_branches_steps_and_task_states() {
        let q = read(&quest()).unwrap();
        assert_eq!(q.branches.len(), 1);
        assert_eq!(q.steps().map(|(_, s)| s.number).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(q.states_at(2), [200]);
        assert!(q.states_at(3).is_empty());
        assert!(q.has_state(100) && !q.has_state(300));
        assert_eq!(q.branches[0].steps[0].tasks[0].id, Some(0xabcd_0001));
    }

    #[test]
    fn reads_the_quest_s_own_fields_and_a_task_s_line_and_targets() {
        let q = read(&quest()).unwrap();
        assert_eq!(q.name.as_deref(), Some("qst.test"));
        assert_eq!(q.title, Some(0x0001_79d2_0000_0000));
        assert_eq!((q.level, q.min_level), (Some(32), Some(30)));
        assert!(q.class_quest && q.repeatable);
        assert_eq!(q.credits, Some(1500));
        assert_eq!(q.icon.as_deref(), Some("cdx.test"));
        let (_, _, t) = q.tasks().next().unwrap();
        assert_eq!(
            (t.number, t.text, t.count),
            (1, Some(0x0001_79d2_0000_03eb), 3)
        );
        assert_eq!(t.objects, [0xaa]);
        assert_eq!(t.interacts, [0xbb]);
        assert_eq!(task_key(1, 2, 3), 1 << 20 | 2 << 10 | 3);
    }

    #[test]
    fn reads_item_variables_and_the_items_a_step_gives_and_takes() {
        // High-Tech Savages: `item_raider_lieutenants_key` counts the
        // warmaster's key, most 1; its last step takes the key back.
        let mut q = quest();
        q.fields.push(f(
            ITEM_VARIABLES,
            Value::List(vec![
                Value::Object(vec![
                    f(
                        TASK_VARIABLE,
                        Value::Str("item_raider_lieutenants_key".into()),
                    ),
                    f(TASK_MAX_COUNT, Value::Int(1)),
                    f(ITEM_VARIABLE_ITEM, Value::Ref(0xe000_6576_ff76_6533)),
                    f(VARIABLE_ID, Value::Ref(0x941a_e7d5_c4d8_00b9)),
                ]),
                // A variable without an item is no item variable.
                Value::Object(vec![f(VARIABLE_ID, Value::Ref(0x941a_e7d5_c4d8_00ba))]),
            ]),
        ));
        let Some(Field {
            value: Value::List(branches),
            ..
        }) = q.fields.iter_mut().find(|f| f.id == BRANCHES)
        else {
            unreachable!()
        };
        let Value::Object(branch) = &mut branches[0] else {
            unreachable!()
        };
        let Some(Field {
            value: Value::List(steps),
            ..
        }) = branch.iter_mut().find(|f| f.id == STEPS)
        else {
            unreachable!()
        };
        let Value::Object(last) = &mut steps[1] else {
            unreachable!()
        };
        last.push(f(
            STEP_ITEMS_TAKEN,
            Value::List(vec![Value::Ref(0x941a_e7d5_c4d8_00b9)]),
        ));
        let q = read(&q).unwrap();
        assert_eq!(
            q.items,
            [QuestItem {
                variable: 0x941a_e7d5_c4d8_00b9,
                item: 0xe000_6576_ff76_6533,
                max: 1
            }]
        );
        let steps = &q.branches[0].steps;
        assert!(steps[0].items_taken.is_empty() && steps[0].items_given.is_empty());
        assert_eq!(steps[1].items_taken, [0x941a_e7d5_c4d8_00b9]);
    }

    #[test]
    fn the_task_count_is_read_from_its_own_field() {
        // Attack of the Flesh Raiders, "Defeat Flesh Raiders": the task's
        // count (10) sits in this field; reading another left every count 1.
        assert_eq!(TASK_COUNT, 0x4000_0005_0862_14f0);
    }

    #[test]
    fn a_task_without_a_count_needs_one_object() {
        let mut fields = quest();
        let Value::List(branches) = &mut fields.fields[8].value else {
            panic!("the test builds a branch list")
        };
        let Value::Object(branch) = &mut branches[0] else {
            panic!("a branch is an object")
        };
        let Value::List(steps) = &mut branch[1].value else {
            panic!("a branch holds a step list")
        };
        let Value::Object(step) = &mut steps[0] else {
            panic!("a step is an object")
        };
        let Value::List(tasks) = &mut step[1].value else {
            panic!("a step holds a task list")
        };
        let Value::Object(task) = &mut tasks[0] else {
            panic!("a task is an object")
        };
        task.retain(|f| f.id != TASK_COUNT);
        let q = read(&fields).unwrap();
        assert_eq!(q.tasks().next().unwrap().2.count, 1);
    }

    #[test]
    fn reads_a_step_s_phasing() {
        let shown = Value::Object(vec![f(PHASE_SHOWN, Value::Bool(true))]);
        let hidden = Value::Object(vec![f(PHASE_HIDDEN, Value::Bool(true))]);
        let neither = Value::Object(vec![]);
        let map = Value::Map(vec![
            (Value::Ref(1), shown),
            (Value::Ref(2), hidden),
            (Value::Ref(3), neither),
        ]);
        assert_eq!(phases(Some(&map)), vec![(1, true), (2, false)]);
        assert!(phases(None).is_empty());
    }

    #[test]
    fn objects_without_branches_are_not_quests() {
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![],
        };
        assert!(read(&fields).is_none());
    }

    #[test]
    fn reads_step_and_task_hydra_lifecycle_hooks() {
        let hook_obj = |script: u64, hook: &str, run_once: bool| {
            Value::Object(vec![
                f(HYDRA_FQN, Value::Ref(script)),
                f(HYDRA_HOOK, Value::Str(hook.into())),
                f(HYDRA_RUN_ONCE, Value::Bool(run_once)),
            ])
        };
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![f(
                BRANCHES,
                Value::List(vec![Value::Object(vec![
                    f(BRANCH_NUMBER, Value::Int(1)),
                    f(
                        STEPS,
                        Value::List(vec![Value::Object(vec![
                            f(STEP_NUMBER, Value::Int(2)),
                            f(
                                HYDRA_ON_START,
                                hook_obj(0xe000_0001, "go_defeat_isric", false),
                            ),
                            f(HYDRA_ON_SUCCESS, hook_obj(0xe000_0001, "isric_done", true)),
                            f(
                                HYDRA_ON_INCREMENT,
                                hook_obj(0xe000_0001, "isric_progress", false),
                            ),
                            f(
                                TASKS,
                                Value::List(vec![Value::Object(vec![
                                    f(TASK_NUMBER, Value::Int(1)),
                                    f(HYDRA_ON_START, hook_obj(0xe000_0002, "task_start", false)),
                                    f(HYDRA_ON_INCREMENT, hook_obj(0xe000_0002, "task_inc", false)),
                                    f(HYDRA_ON_SUCCESS, hook_obj(0xe000_0002, "task_done", true)),
                                ])]),
                            ),
                        ])]),
                    ),
                ])]),
            )],
        };
        let q = read(&fields).unwrap();
        let step = &q.branches[0].steps[0];
        assert_eq!(
            step.hydra_on_start,
            Some(HydraScriptRef {
                script: 0xe000_0001,
                hook: "go_defeat_isric".into(),
                run_once: false,
            })
        );
        assert_eq!(
            step.hydra_on_success,
            Some(HydraScriptRef {
                script: 0xe000_0001,
                hook: "isric_done".into(),
                run_once: true,
            })
        );
        assert_eq!(
            step.hydra_on_increment,
            Some(HydraScriptRef {
                script: 0xe000_0001,
                hook: "isric_progress".into(),
                run_once: false,
            })
        );
        let task = &step.tasks[0];
        assert_eq!(
            task.hydra_on_start,
            Some(HydraScriptRef {
                script: 0xe000_0002,
                hook: "task_start".into(),
                run_once: false,
            })
        );
        assert_eq!(
            task.hydra_on_increment,
            Some(HydraScriptRef {
                script: 0xe000_0002,
                hook: "task_inc".into(),
                run_once: false,
            })
        );
        assert_eq!(
            task.hydra_on_success,
            Some(HydraScriptRef {
                script: 0xe000_0002,
                hook: "task_done".into(),
                run_once: true,
            })
        );
    }

    #[test]
    fn reads_branch_and_step_gate_fields_and_esseles_variable_lists() {
        let var_save = 0xa933_3dde_4d16_00a0;
        let var_kill = 0xa933_3dde_4d16_00a1;
        let var_done = 0xa933_3dde_4d16_00a3;
        let var_perm = 0xa933_3dde_4d16_0199;
        let var_auto = 0xa933_3dde_4d16_0250;
        let fields = Fields {
            header_ids: vec![],
            class: 99,
            fields: vec![
                f(
                    NAME,
                    Value::Str(
                        "qst.location.flashpoint.republic.act_one.capital.republic_transition_arc"
                            .into(),
                    ),
                ),
                f(
                    BRANCH_ID_MAP,
                    Value::Map(vec![
                        (Value::Int(2), Value::Int(2)),
                        (Value::Int(5), Value::Int(6)),
                        (Value::Int(6), Value::Int(5)),
                    ]),
                ),
                f(
                    VARIABLE_LISTS[1],
                    Value::List(vec![
                        Value::Object(vec![
                            f(VARIABLE_ID, Value::Ref(var_save)),
                            f(TASK_VARIABLE, Value::Str("chose_engineers_save".into())),
                        ]),
                        Value::Object(vec![
                            f(VARIABLE_ID, Value::Ref(var_kill)),
                            f(TASK_VARIABLE, Value::Str("chose_engineers_kill".into())),
                        ]),
                    ]),
                ),
                f(
                    EXTRA_VARIABLE_LISTS[6],
                    Value::List(vec![Value::Object(vec![
                        f(VARIABLE_ID, Value::Ref(var_perm)),
                        f(TASK_VARIABLE, Value::Str("perm_esseles_flag".into())),
                    ])]),
                ),
                f(
                    BRANCHES,
                    Value::List(vec![Value::Object(vec![
                        f(BRANCH_NUMBER, Value::Int(2)),
                        f(BRANCH_REWARDS_CREDITS, Value::Int(55)),
                        f(
                            PREREQUISITE,
                            Value::List(vec![Value::Ref(var_kill), Value::Int(1), Value::Int(11)]),
                        ),
                        f(REQ_CONDITION, Value::Ref(0xe000_0000_0000_0901)),
                        f(
                            STEPS,
                            Value::List(vec![Value::Object(vec![
                                f(STEP_NUMBER, Value::Int(1)),
                                f(STEP_NEXT_BRANCHES, Value::List(vec![Value::Int(4)])),
                                f(DONE_SETS, Value::List(vec![Value::Ref(var_done)])),
                                f(STEP_CLIENT_SPAWNER_VAR, Value::Ref(var_save)),
                                f(
                                    STEP_PHASES,
                                    Value::Map(vec![(
                                        Value::Ref(0xe000_134d_fb0a_fb66),
                                        Value::Object(vec![
                                            f(PHASE_SHOWN, Value::Bool(true)),
                                            f(STEP_SPAWNER_VARIABLE, Value::Ref(var_kill)),
                                        ]),
                                    )]),
                                ),
                                f(PREREQUISITE, Value::List(vec![Value::Ref(var_kill)])),
                                f(REQ_CONDITION, Value::Ref(0xe000_0000_0000_0902)),
                                f(
                                    TASKS,
                                    Value::List(vec![Value::Object(vec![
                                        f(TASK_NUMBER, Value::Int(1)),
                                        f(TASK_STATE, Value::Int(0x4091_efe4_4710_49c5)),
                                        f(TASK_HOOK, Value::Ref(var_done)),
                                        f(TASK_AUTO_COMPLETE_VAR, Value::Ref(var_auto)),
                                        f(TASK_HOOK_FLAGS, Value::Int(1)),
                                        f(DONE_SETS, Value::List(vec![Value::Ref(var_kill)])),
                                    ])]),
                                ),
                            ])]),
                        ),
                    ])]),
                ),
            ],
        };
        let q = read(&fields).unwrap();
        assert_eq!(q.branch_id_map, vec![(2, 2), (5, 6), (6, 5)]);
        assert_eq!(q.variable_name(var_save), Some("chose_engineers_save"));
        assert_eq!(q.variable_name(var_kill), Some("chose_engineers_kill"));
        assert_eq!(q.variable_name(var_perm), Some("perm_esseles_flag"));
        let br = &q.branches[0];
        assert_eq!(br.credits, Some(55));
        assert_eq!(br.condition, vec![var_kill, 1, 11]);
        assert_eq!(br.req_condition, Some(0xe000_0000_0000_0901));
        let st = &br.steps[0];
        assert_eq!(st.done_sets, vec![var_done]);
        assert_eq!(st.spawner_variables, vec![var_save, var_kill]);
        assert_eq!(st.condition, vec![var_kill]);
        assert_eq!(st.req_condition, Some(0xe000_0000_0000_0902));
        let t = &st.tasks[0];
        assert_eq!(t.hook, Some(var_done));
        assert_eq!(t.auto_complete, Some(var_auto));
        assert_eq!(t.hook_flags, Some(1));
        assert_eq!(t.done_sets, vec![var_kill]);
    }
}
