//! Missions without a window: every `qst.` record read once, its title and
//! each task's line from the English `str.qst` table, the records a kill or
//! an interaction ticks, and the step the log moves to when every task on
//! the current one is done.
//!
//! The viewer and the `tor` command both read missions through this module,
//! so what a command reports is what a fight would tick.

use fmt_swtor::qst::{self, Quest};
use fmt_swtor::stb;
use sim::quests::{Log, Progress};
use std::collections::HashMap;

use crate::quest_extras::{Hook, QuestExtras, StepExtras, TIMER_OBJECT};
use crate::quest_resets::Intervals;
use swtor_world::catalog::PrototypeCatalog;

/// One task of a step, with its line already resolved.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MissionTask {
    /// Its number within the step (`qstTaskId`).
    pub number: i64,
    /// Its key in the log ([`qst::task_key`]).
    pub key: u32,
    pub text: Option<String>,
    pub state: Option<i64>,
    /// How many objects complete it.
    pub count: i64,
    /// The records whose death ticks it, and those an interaction ticks.
    pub kills: Vec<u64>,
    pub talks: Vec<u64>,
    /// The task's own quest variable (`qstTaskTrackingItemId`): a
    /// conversation that sets it does the task.
    pub variable: Option<u64>,
    /// The map page it sends the player to (`qst::TASK_MAP_PAGE`): a task
    /// with nothing to kill or use is done on arriving there.
    pub map_page: Option<u64>,
    /// The area it sends the player to (`qst::TASK_AREA`).
    pub area: Option<u64>,
    /// The name of the quest variable its script event sets
    /// (`hook_take_a_transport_to_the_gnarls`).
    pub hook: Option<String>,
    /// The NPC whose holocom call does this task (`npc.…`): its record
    /// names the conversation the call plays.
    pub holocall_npc: Option<String>,
    /// Done by answering a holocom call ("Click On Your Holocom Button").
    pub holocall: bool,
    /// What the map marks for it while it is open ([`qst::TASK_MAP_TARGETS`]).
    pub map_targets: Vec<MapTarget>,
    /// The quest variables set when it is done ([`qst::DONE_SETS`]).
    pub done_sets: Vec<u64>,
    /// The item it counts, when its variable is one of the quest's item
    /// variables ([`qst::ITEM_VARIABLES`]): the task is done by holding
    /// its count of the item, not by the kill or use of its records, whose
    /// bodies drop the item instead ("Recover a Key from a Flesh Raider
    /// Warmaster": the warmaster's corpse holds the key).
    pub item: Option<u64>,
    /// Variable that auto-completes this task when set (`qstTaskAutoCompleteVariable`).
    pub auto_complete: Option<u64>,
    /// Flags on the task hook (`qstHookFlags`).
    pub hook_flags: Option<i64>,
    /// Hydra script `(script_fqn, hook)` run when this task begins.
    pub hydra_on_start: Option<(String, String)>,
    /// Hydra script `(script_fqn, hook)` run when this task finishes.
    pub hydra_on_success: Option<(String, String)>,
    /// Hydra script `(script_fqn, hook)` run when this task increments.
    pub hydra_on_increment: Option<(String, String)>,
}

impl MissionTask {
    fn starts_with(&self, words: &[&str]) -> bool {
        self.text
            .as_deref()
            .and_then(|t| t.split_whitespace().next())
            .is_some_and(|first| words.iter().any(|w| first.eq_ignore_ascii_case(w)))
    }

    /// Whether its line asks for someone's defeat ("Defeat the Flesh Raider
    /// Ravager Chieftain"). The records alone don't tell: such a task lists
    /// its foe to use as well.
    pub fn wants_a_fight(&self) -> bool {
        !self.kills.is_empty()
            && self.starts_with(&[
                "Defeat",
                "Kill",
                "Slay",
                "Eliminate",
                "Destroy",
                "Assassinate",
                "Execute",
            ])
    }

    /// Whether its line asks for a talk ("Speak to Master Bela Kiwiiks") that
    /// neither names who with nor waits for a script's event: only the
    /// conversation, gated on its state, can do it.
    pub fn wants_a_talk(&self) -> bool {
        self.hook.is_none() && self.state.is_some() && self.starts_with(&["Speak", "Talk"])
    }
}

/// One thing the map marks for a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapTarget {
    /// A map note, by its record's name (`mpn.…`).
    Note(String),
    /// A placed spawner (`spn.…`) and the record it places.
    Spawner { spawner: String, record: String },
    /// A placed encounter (`enc.…`).
    Encounter(String),
}

impl MapTarget {
    /// One entry as the quest stores it: `mpn.…`, `spn.…;npc.…;<number>`
    /// or `a:enc.…`.
    pub fn parse(raw: &str) -> Option<MapTarget> {
        let raw = raw.trim();
        if let Some(enc) = raw.strip_prefix("a:") {
            return enc
                .starts_with("enc.")
                .then(|| MapTarget::Encounter(enc.to_string()));
        }
        if raw.starts_with("mpn.") {
            return Some(MapTarget::Note(raw.to_string()));
        }
        let mut parts = raw.split(';');
        let spawner = parts.next().filter(|p| p.starts_with("spn."))?;
        Some(MapTarget::Spawner {
            spawner: spawner.to_string(),
            record: parts.next().unwrap_or("").to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MissionStep {
    pub branch: i64,
    pub number: i64,
    pub tasks: Vec<MissionTask>,
    pub journal_text: Option<String>,
    /// The spawners and encounters (record ids) this step shows (`true`)
    /// or hides (`false`); one it doesn't name keeps its earlier state.
    pub phases: Vec<(u64, bool)>,
    /// Variable IDs gating spawners on this step (`qstSpawnerVariable`, `qstStepClientOnlySpawnerStateVariableId`).
    pub spawner_variables: Vec<u64>,
    /// The branches it leads to when done (`qst::STEP_NEXT_BRANCHES`).
    pub next_branches: Vec<i64>,
    /// Compiled branch-entry condition expression on this step (`qstReqExpression`), when present.
    pub condition: Vec<u64>,
    /// The quest variables set when it is done ([`qst::DONE_SETS`]).
    pub done_sets: Vec<u64>,
    /// The item variables whose items reaching it gives the player
    /// ([`qst::STEP_ITEMS_GIVEN`]) and takes back
    /// ([`qst::STEP_ITEMS_TAKEN`]).
    pub items_given: Vec<u64>,
    pub items_taken: Vec<u64>,
    /// Hydra script `(script_fqn, hook)` run when this step begins.
    pub hydra_on_start: Option<(String, String)>,
    /// Hydra script `(script_fqn, hook)` run when this step finishes.
    pub hydra_on_success: Option<(String, String)>,
    /// Hydra script `(script_fqn, hook)` run when a task on this step increments.
    pub hydra_on_increment: Option<(String, String)>,
}

/// An item a defeated record leaves on its body for a mission
/// ([`Missions::loot_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drop {
    /// The mission's index in [`Missions`].
    pub mission: usize,
    /// The item record (`itm.…`).
    pub item: u64,
}

/// A held mission's item ([`Missions::held_items`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldItem {
    pub mission: usize,
    pub item: u64,
    pub count: i64,
}

/// A holocom call waiting for the player ([`Missions::waiting_calls`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingCall {
    /// The mission's index in [`Missions`].
    pub mission: usize,
    pub quest: u64,
    pub step: i64,
    /// The call task's key in the log.
    pub key: u32,
    /// The NPC calling (`npc.…`), whose record names the conversation.
    pub npc: String,
}

/// One branch of a mission, with any explicit GOM gate condition.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionBranch {
    pub number: i64,
    pub alternate_ending: bool,
    pub condition: Vec<u64>,
}

/// One mission, as the journal and a report see it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mission {
    pub id: u64,
    /// Its internal name (`qst.…`).
    pub name: String,
    /// Its on-screen title, in the run's language.
    pub title: Option<String>,
    pub level: Option<i64>,
    pub min_level: Option<i64>,
    pub class_quest: bool,
    pub bonus: bool,
    pub repeatable: bool,
    /// Kept out of the journal and the tracker (`qstIsHiddenQuest`): a
    /// class's variables (`JK Global Variables`) and the like.
    pub hidden: bool,
    /// The kind of icon its givers and the map show for it.
    pub marker: qst::MarkerKind,
    pub branches: Vec<MissionBranch>,
    pub steps: Vec<MissionStep>,
    /// Every variable the quest declares, by id, with its name.
    pub variables: Vec<(u64, String)>,
    /// Choice variables from sibling quests in the same arc (for example
    /// `republic_transition_arc`), resolved cross-quest via
    /// [`crate::talk::quest_of_variable`].
    pub related_variables: Vec<(u64, String)>,
    /// The variables that start at a value, by id, with the value
    /// ([`fmt_swtor::qst::Quest::defaults`]): its constants.
    pub defaults: Vec<(u64, i64)>,
    /// The areas its tasks point the player to, first first.
    pub areas: Vec<u64>,
    /// Its difficulty (`qstDifficulty`: 4 is normal), which scales its
    /// experience and credits.
    pub difficulty: Option<i64>,
    /// Its row of the credits table (`qstRewardsCredits`).
    pub credits_row: Option<i64>,
    /// The picture the mission log shows (`qstMissionIcon`): a codex
    /// image's name, such as `cdx.location.tython.the_gnarls`.
    pub image: Option<String>,
    /// Its item variables ([`qst::ITEM_VARIABLES`]).
    pub items: Vec<qst::QuestItem>,
}

impl Mission {
    /// Reads `variable` from `log` using its owning quest via
    /// [`crate::talk::quest_of_variable`], falling back to `self.id` for
    /// synthetic test quests without the `0xe000` prefix.
    fn log_variable(&self, log: &Log, variable: u64) -> Option<i64> {
        let quest = crate::talk::quest_of_variable(variable);
        log.variable(quest, variable).or_else(|| {
            (quest != self.id)
                .then(|| log.variable(self.id, variable))
                .flatten()
        })
    }

    /// How many of `item` the player holds for this mission (its item
    /// variable, 0 when unset or not one of its items).
    pub fn item_count(&self, log: &Log, item: u64) -> i64 {
        self.items
            .iter()
            .filter(|i| i.item == item)
            .map(|i| self.log_variable(log, i.variable).unwrap_or(0))
            .max()
            .unwrap_or(0)
    }

    /// The area it is played in: the one most of its tasks point to, the
    /// first of them when several tie. Its [`Self::areas`] also hold any
    /// other place a task sends the player (the fleet to report back to).
    pub fn own_area(&self) -> Option<u64> {
        let tasks_in = |area: u64| {
            self.steps
                .iter()
                .flat_map(|s| &s.tasks)
                .filter(|t| t.area == Some(area))
                .count()
        };
        self.areas
            .iter()
            .copied()
            .filter(|a| *a != 0)
            .rev()
            .max_by_key(|a| tasks_in(*a))
    }

    /// The title when the install has one, else the internal name.
    pub fn label(&self) -> &str {
        self.title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&self.name)
    }

    /// The value variable `id` starts at, if it is given one.
    pub fn starting_value(&self, id: u64) -> Option<i64> {
        self.defaults
            .iter()
            .find(|(v, _)| *v == id)
            .map(|(_, value)| *value)
    }

    pub fn step(&self, number: i64) -> Option<&MissionStep> {
        self.steps.iter().find(|s| s.number == number)
    }

    /// Every task of the step.
    pub fn tasks_at(&self, number: i64) -> &[MissionTask] {
        self.step(number).map_or(&[], |s| s.tasks.as_slice())
    }

    /// Whether step `number` only stands for "taken": tasks with no line and
    /// nothing to kill or use. Every mission's first step is one; a mission
    /// is handed out past it.
    pub fn is_placeholder(&self, number: i64) -> bool {
        let tasks = self.tasks_at(number);
        !tasks.is_empty()
            && tasks
                .iter()
                .all(|t| t.text.is_none() && t.kills.is_empty() && t.talks.is_empty())
    }

    /// The step a mission stands at when it is handed out: past its empty
    /// first step when it has one ([`Self::is_placeholder`]), else 1.
    pub fn granted_step(&self) -> i64 {
        if self.is_placeholder(1)
            && let Some(next) = self.next_step(1)
        {
            next
        } else {
            1
        }
    }

    /// The step after `number` in the same branch, if any. A branch holds
    /// one path through the mission, and two branches are alternatives
    /// rather than a sequence, so a step never leads into another branch.
    pub fn next_step(&self, number: i64) -> Option<i64> {
        self.next_step_with(number, None, false)
    }

    /// The step after `number`, routed the way the mission's data routes it.
    /// A step that lists branches ([`MissionStep::next_branches`]) leads to
    /// the first step of one of them: with several, the one that fits the
    /// player's choice (`intent`: `Some(true)` a fight, `Some(false)` a
    /// peaceful end), the fighting branch for a fight and the other for a
    /// peaceful end, else the first listed. Otherwise the next step of the
    /// same branch; but when the step was just finished by a peaceful
    /// choice (`by_choice`), a next step that is a fight is skipped for
    /// where the branch's last step leads (Dark Temptations: "Go in peace"
    /// skips "Defeat Scout Chief Moorint" and its aftermath for the merge,
    /// "Speak to T7").
    pub fn next_step_with(
        &self,
        number: i64,
        intent: Option<bool>,
        by_choice: bool,
    ) -> Option<i64> {
        let at = self.steps.iter().position(|s| s.number == number)?;
        let here = &self.steps[at];
        let first_of = |branch: i64| {
            self.steps
                .iter()
                .find(|s| s.branch == branch)
                .map(|s| s.number)
        };
        if !here.next_branches.is_empty() {
            let pick = match (here.next_branches.len(), intent) {
                (1, _) | (_, None) => here.next_branches.first(),
                (_, Some(fight)) => here
                    .next_branches
                    .iter()
                    .find(|&&b| self.branch_fights(b) == fight)
                    .or(here.next_branches.first()),
            };
            return pick.and_then(|&b| first_of(b));
        }
        let next = self.steps[at + 1..]
            .iter()
            .find(|s| s.branch == here.branch)?;
        let fights = next.tasks.iter().any(|t| !t.kills.is_empty());
        if by_choice && intent == Some(false) && fights {
            let merge = self
                .steps
                .iter()
                .rev()
                .find(|s| s.branch == here.branch)
                .and_then(|last| last.next_branches.first())
                .and_then(|&b| first_of(b));
            if merge.is_some() {
                return merge;
            }
        }
        Some(next.number)
    }

    /// The step after `number`, routed against `log` first by explicit GOM
    /// branch/step conditions, then by recorded nonzero quest variables,
    /// `DONE_SETS`, and `Set Quest State` / Hydra hooks (resolving cross-quest
    /// variables via [`crate::talk::quest_of_variable`]), and finally falling
    /// back to `intent` / `branch_fights` and the first listed branch.
    pub fn next_step_for_log(
        &self,
        number: i64,
        log: &Log,
        intent: Option<bool>,
        by_choice: bool,
    ) -> Option<i64> {
        let at = self.steps.iter().position(|s| s.number == number)?;
        let here = &self.steps[at];
        let first_of = |branch: i64| {
            self.steps
                .iter()
                .find(|s| s.branch == branch)
                .map(|s| s.number)
        };
        let effective_intent = intent.or_else(|| self.choice_intent(log));

        if here.next_branches.is_empty() {
            let next = self.steps[at + 1..]
                .iter()
                .find(|s| s.branch == here.branch)?;
            let fights = next.tasks.iter().any(|t| !t.kills.is_empty());
            if by_choice && effective_intent == Some(false) && fights {
                let merge = self
                    .steps
                    .iter()
                    .rev()
                    .find(|s| s.branch == here.branch)
                    .and_then(|last| last.next_branches.first())
                    .and_then(|&b| first_of(b));
                if merge.is_some() {
                    return merge;
                }
            }
            return Some(next.number);
        }

        if here.next_branches.len() == 1 {
            return here.next_branches.first().and_then(|&b| first_of(b));
        }

        // 1) Explicit branch / first-step compiled condition predicates.
        let mut any_conditioned = false;
        let mut unconditioned_fallback: Option<i64> = None;
        let mut all_conditioned_failed = true;
        for &b in &here.next_branches {
            let b_cond = self
                .branches
                .iter()
                .find(|br| br.number == b)
                .map(|br| br.condition.as_slice())
                .unwrap_or(&[]);
            let s_cond = self
                .steps
                .iter()
                .find(|s| s.branch == b)
                .map(|s| s.condition.as_slice())
                .unwrap_or(&[]);
            if b_cond.is_empty() && s_cond.is_empty() {
                if unconditioned_fallback.is_none() {
                    unconditioned_fallback = Some(b);
                }
                continue;
            }
            any_conditioned = true;
            let b_truth = (!b_cond.is_empty()).then(|| self.eval_branch_condition(b_cond, log));
            let s_truth = (!s_cond.is_empty()).then(|| self.eval_branch_condition(s_cond, log));
            let b_ok = b_truth.is_none_or(|t| t == fmt_swtor::cnv::Truth::True);
            let s_ok = s_truth.is_none_or(|t| t == fmt_swtor::cnv::Truth::True);
            if b_ok && s_ok {
                return first_of(b);
            }
            let failed = b_truth == Some(fmt_swtor::cnv::Truth::False)
                || s_truth == Some(fmt_swtor::cnv::Truth::False);
            if !failed {
                all_conditioned_failed = false;
            }
        }

        // 2) Active nonzero quest variables, DONE_SETS, and Set Quest State / Hydra hooks.
        if let Some(picked) = self.pick_branch_from_log(&here.next_branches, log) {
            return first_of(picked);
        }

        if any_conditioned
            && all_conditioned_failed
            && let Some(b) = unconditioned_fallback
        {
            return first_of(b);
        }

        // 3) Fallback to combat-vs-peace intent heuristic, then first listed branch.
        if let Some(fight) = effective_intent {
            return here
                .next_branches
                .iter()
                .find(|&&b| self.branch_fights(b) == fight)
                .or(here.next_branches.first())
                .and_then(|&b| first_of(b));
        }
        here.next_branches.first().and_then(|&b| first_of(b))
    }

    /// Where step `number` leads for one side, when it opens onto a branch
    /// for each (Assault on Tython: one mission, with bosses of its own for
    /// the Republic and for the Empire). The branches are told apart by the
    /// journal, which says whose advance is held up ("... are preventing
    /// Republic forces from ..."). `None` unless exactly one branch is that
    /// side's.
    fn side_step(&self, number: i64, republic: bool) -> Option<i64> {
        let held_up = |republic: bool| {
            if republic {
                "preventing republic forces"
            } else {
                "preventing imperial forces"
            }
        };
        let tells = |branch: i64, republic: bool| {
            self.steps
                .iter()
                .filter(|s| s.branch == branch)
                .filter_map(|s| s.journal_text.as_deref())
                .any(|t| t.to_ascii_lowercase().contains(held_up(republic)))
        };
        let mut sides = self
            .step(number)?
            .next_branches
            .iter()
            .copied()
            .filter(|b| tells(*b, republic) && !tells(*b, !republic));
        let branch = sides.next().filter(|_| sides.next().is_none())?;
        self.steps
            .iter()
            .find(|s| s.branch == branch)
            .map(|s| s.number)
    }

    fn eval_branch_condition(&self, tokens: &[u64], log: &Log) -> fmt_swtor::cnv::Truth {
        let term = |r: u64| -> Option<i64> {
            if let Some(v) = self.log_variable(log, r) {
                return Some(v);
            }
            let quest = crate::talk::quest_of_variable(r);
            let n = r & 0xffff;
            if (n == qst::QUEST_TERM_HELD || n == qst::QUEST_TERM_COMPLETED)
                && !self.variables.iter().any(|(id, _)| *id == r)
            {
                let progress = log.progress(quest);
                return Some(match n {
                    qst::QUEST_TERM_HELD => i64::from(matches!(progress, Some(Progress::At(_)))),
                    _ => i64::from(log.has_finished(quest)),
                });
            }
            if let Some(v) = self.starting_value(r) {
                return Some(v);
            }
            (r > 0xfff).then_some(0)
        };
        fmt_swtor::cnv::eval_condition(tokens, &term)
    }

    fn pick_branch_from_log(&self, candidates: &[i64], log: &Log) -> Option<i64> {
        // Known cross-quest Esseles choice variables on `republic_transition_arc`
        // (`0xe000_a933_3dde_4d16`) for Branch 2 vs 3.
        const ESSELES_ENGINEERS_SAVE: u64 = 0xa933_3dde_4d16_00a0;
        const ESSELES_ENGINEERS_KILL: u64 = 0xa933_3dde_4d16_00a1;

        let mut active_vars: Vec<(u64, Option<&str>)> = Vec::new();
        for (id, name) in self.variables.iter().chain(&self.related_variables) {
            if !active_vars.iter().any(|(seen, _)| *seen == *id)
                && self.log_variable(log, *id).unwrap_or(0) != 0
            {
                active_vars.push((*id, Some(name.as_str())));
            }
        }
        for &b in candidates {
            for s in self.steps.iter().filter(|s| s.branch == b) {
                for &id in s
                    .spawner_variables
                    .iter()
                    .chain(&s.done_sets)
                    .chain(s.tasks.iter().filter_map(|t| t.auto_complete.as_ref()))
                    .chain(s.tasks.iter().filter_map(|t| t.variable.as_ref()))
                    .chain(s.tasks.iter().flat_map(|t| &t.done_sets))
                {
                    if !active_vars.iter().any(|(seen, _)| *seen == id)
                        && self.log_variable(log, id).unwrap_or(0) != 0
                    {
                        let name = self
                            .variables
                            .iter()
                            .chain(&self.related_variables)
                            .find(|(vid, _)| *vid == id)
                            .map(|(_, n)| n.as_str());
                        active_vars.push((id, name));
                    }
                }
            }
        }
        for (id, fallback_name) in [
            (ESSELES_ENGINEERS_SAVE, "chose_engineers_save"),
            (ESSELES_ENGINEERS_KILL, "chose_engineers_kill"),
        ] {
            if !active_vars.iter().any(|(seen, _)| *seen == id)
                && self.log_variable(log, id).unwrap_or(0) != 0
            {
                active_vars.push((id, Some(fallback_name)));
            }
        }

        // Collect per-branch variable IDs and hook names, excluding any that
        // appear in multiple candidate branches so shared completion flags
        // (e.g. `qm_engineering_complete`) never bias selection.
        let branch_var_ids = |b: i64| -> Vec<(u64, u8)> {
            let mut ids = Vec::new();
            for s in self.steps.iter().filter(|s| s.branch == b) {
                for &id in &s.spawner_variables {
                    ids.push((id, 3));
                }
                for t in &s.tasks {
                    if let Some(id) = t.auto_complete {
                        ids.push((id, 3));
                    }
                    if let Some(id) = t.variable {
                        ids.push((id, 2));
                    }
                    for &id in &t.done_sets {
                        ids.push((id, 1));
                    }
                }
                for &id in &s.done_sets {
                    ids.push((id, 1));
                }
            }
            ids
        };
        let all_ids: Vec<(i64, Vec<(u64, u8)>)> =
            candidates.iter().map(|&b| (b, branch_var_ids(b))).collect();
        let mut id_scores: Vec<(i64, usize)> = Vec::new();
        for &(b, ref ids) in &all_ids {
            let mut score = 0usize;
            for &(id, weight) in ids {
                let shared = all_ids
                    .iter()
                    .filter(|(other, list)| *other != b && list.iter().any(|(oid, _)| *oid == id))
                    .count()
                    > 0;
                if !shared && active_vars.iter().any(|(aid, _)| *aid == id) {
                    score += usize::from(weight);
                }
            }
            if score > 0 {
                id_scores.push((b, score));
            }
        }
        if let Some(&(best_b, best_score)) = id_scores.iter().max_by_key(|(_, s)| *s)
            && id_scores.iter().filter(|(_, s)| *s == best_score).count() == 1
        {
            return Some(best_b);
        }

        // 2b) Match unique task hooks and step/task Hydra hooks on candidate branches.
        let branch_hooks = |b: i64| -> Vec<String> {
            let mut out = Vec::new();
            for s in self.steps.iter().filter(|s| s.branch == b) {
                for h in [
                    &s.hydra_on_start,
                    &s.hydra_on_success,
                    &s.hydra_on_increment,
                ]
                .into_iter()
                .flatten()
                {
                    out.push(h.1.clone());
                }
                for t in &s.tasks {
                    if let Some(h) = &t.hook {
                        out.push(h.clone());
                    }
                    for h in [
                        &t.hydra_on_start,
                        &t.hydra_on_success,
                        &t.hydra_on_increment,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        out.push(h.1.clone());
                    }
                }
            }
            out
        };
        let norm_hook = |s: &str| -> String {
            let lower = s.trim().to_ascii_lowercase();
            lower
                .strip_prefix("hook_")
                .or_else(|| lower.strip_prefix("cnv_"))
                .or_else(|| lower.strip_prefix("qm_"))
                .unwrap_or(&lower)
                .to_string()
        };
        let hook_matches_var = |hook: &str, var_name: &str| -> bool {
            if hook.eq_ignore_ascii_case(var_name) {
                return true;
            }
            let nh = norm_hook(hook);
            let nv = norm_hook(var_name);
            if !nh.is_empty() && nh == nv {
                return true;
            }
            if nh == "chose_dest_cor"
                && matches!(
                    nv.as_str(),
                    "chose_dest_coruscant" | "dest_cor" | "dest_coruscant"
                )
            {
                return true;
            }
            if nh == "chose_dest_lobby"
                && matches!(
                    nv.as_str(),
                    "chose_dest_fleet" | "chose_dest_republic_fleet" | "dest_lobby" | "dest_fleet"
                )
            {
                return true;
            }
            false
        };
        let all_hooks: Vec<(i64, Vec<String>)> =
            candidates.iter().map(|&b| (b, branch_hooks(b))).collect();
        let mut hook_scores: Vec<(i64, usize)> = Vec::new();
        for &(b, ref hooks) in &all_hooks {
            let mut score = 0usize;
            for h in hooks {
                let nh = norm_hook(h);
                let shared = all_hooks
                    .iter()
                    .any(|(other, list)| *other != b && list.iter().any(|oh| norm_hook(oh) == nh));
                if !shared
                    && active_vars
                        .iter()
                        .filter_map(|(_, n)| *n)
                        .any(|vn| hook_matches_var(h, vn))
                {
                    score += 1;
                }
            }
            if score > 0 {
                hook_scores.push((b, score));
            }
        }
        if let Some(&(best_b, best_score)) = hook_scores.iter().max_by_key(|(_, s)| *s)
            && hook_scores.iter().filter(|(_, s)| *s == best_score).count() == 1
        {
            return Some(best_b);
        }

        // 2c) Esseles semantic choice bindings when GOM leaves the link in
        // conversation variables rather than branch predicates.
        if candidates.contains(&2) && candidates.contains(&3) {
            let mut eng_kill = false;
            let mut eng_save = false;
            for (id, name) in &active_vars {
                if *id == ESSELES_ENGINEERS_KILL {
                    eng_kill = true;
                } else if *id == ESSELES_ENGINEERS_SAVE {
                    eng_save = true;
                } else if let Some(n) = name {
                    let lower = n.to_ascii_lowercase();
                    if lower.contains("engineers_kill") || lower.contains("kill_engineers") {
                        eng_kill = true;
                    } else if lower.contains("engineers_save") || lower.contains("save_engineers") {
                        eng_save = true;
                    }
                }
            }
            match (eng_kill, eng_save) {
                (true, false) => return Some(2),
                (false, true) => return Some(3),
                _ => {}
            }
        }

        if candidates.contains(&5) && candidates.contains(&6) {
            let mut dest_cor = false;
            let mut dest_lobby = false;
            let mut asara_leave = false;
            let mut asara_save = false;
            for (_, name) in &active_vars {
                let Some(n) = name else { continue };
                let lower = n.to_ascii_lowercase();
                if lower.contains("dest_cor") || lower.contains("coruscant") {
                    dest_cor = true;
                } else if lower.contains("dest_lobby")
                    || lower.contains("dest_fleet")
                    || lower.contains("republic_fleet")
                {
                    dest_lobby = true;
                } else if lower.contains("asara_leave") {
                    asara_leave = true;
                } else if lower.contains("asara_save") {
                    asara_save = true;
                }
            }
            match (dest_cor, dest_lobby) {
                (true, false) => return Some(5),
                (false, true) => return Some(6),
                (false, false) => {
                    let has_dest_hooks = all_hooks.iter().any(|(b, hooks)| {
                        (*b == 5 || *b == 6)
                            && hooks
                                .iter()
                                .any(|h| h.to_ascii_lowercase().contains("chose_dest_"))
                    });
                    if !has_dest_hooks {
                        match (asara_leave, asara_save) {
                            (true, false) => return Some(5),
                            (false, true) => return Some(6),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }

        None
    }

    /// Whether any step of `branch` has something to defeat.
    fn branch_fights(&self, branch: i64) -> bool {
        self.steps
            .iter()
            .filter(|s| s.branch == branch)
            .any(|s| s.tasks.iter().any(|t| !t.kills.is_empty()))
    }

    /// What the choices this character made in conversations say about how
    /// the mission goes on: the quest's `cnv_` variables that are set, read
    /// by their names (`cnv_chose_to_fight_pilgrims` a fight,
    /// `cnv_dealt_peacefully_pilgrims` a peaceful end). `None` when none of
    /// them says, or they disagree.
    pub fn choice_intent(&self, log: &Log) -> Option<bool> {
        let mut fight = false;
        let mut peace = false;
        for (id, name) in &self.variables {
            if !name.starts_with("cnv_") || self.log_variable(log, *id).unwrap_or(0) == 0 {
                continue;
            }
            match intent_of(name) {
                Some(true) => fight = true,
                Some(false) => peace = true,
                None => {}
            }
        }
        match (fight, peace) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }
}

/// What a conversation choice's variable name says: `Some(true)` a fight,
/// `Some(false)` a peaceful end, `None` neither.
pub fn intent_of(name: &str) -> Option<bool> {
    const FIGHT: [&str; 5] = ["fight", "attack", "kill", "violen", "murder"];
    const PEACE: [&str; 5] = ["peace", "spare", "mercy", "persuade", "let_go"];
    let name = name.to_ascii_lowercase();
    let fight = FIGHT.iter().any(|w| name.contains(w));
    let peace = PEACE.iter().any(|w| name.contains(w));
    match (fight, peace) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// A record name without its last spawner-variant suffix: a placement word
/// (`_wanderer`, `_patrol`, `_ambient`, `_static`, `_idle`) or a number
/// (`_02`). None when it has none.
fn strip_variant(record: &str) -> Option<&str> {
    const WORDS: [&str; 8] = [
        "wanderer",
        "wander",
        "patrol",
        "patroller",
        "ambient",
        "static",
        "idle",
        "roamer",
    ];
    let (head, last) = record.rsplit_once('_')?;
    let leaf_start = record.rfind('.').map_or(0, |i| i + 1);
    let variant =
        WORDS.contains(&last) || (!last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()));
    (variant && head.len() > leaf_start).then_some(head)
}

/// The number a step goes by in the log. Each branch numbers its steps from
/// 1, so a step of another branch than the first is told apart by its
/// branch in the thousands (branch 3, step 2 is 3002). The first branch's
/// steps keep their own numbers, as saved logs and settings name them.
pub fn step_number(branch: i64, step: i64) -> i64 {
    if branch <= 1 {
        step
    } else {
        branch * 1000 + step
    }
}

/// One thing a kill or an interaction does to a mission's log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// A task's count rose.
    Tick {
        mission: usize,
        step: i64,
        key: u32,
        count: i64,
        needed: i64,
    },
    /// Every task of the step was done, and the mission moved on.
    Advanced { mission: usize, from: i64, to: i64 },
    /// The mission's last step was done.
    Completed { mission: usize },
}

/// A place where one record's death or interaction counts towards a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Objective {
    pub mission: usize,
    pub step: i64,
    pub key: u32,
    pub count: i64,
}

/// Encounters that come and go with another one, as (follower, leader).
///
/// This is an exception, because the game data names nothing that shows the
/// followers. Ironfist's two men on the bridge of the Esseles have an encounter
/// of their own. Its places are the ones that Ironfist's encounter lists beside
/// Ironfist and leaves empty, and the two men stand on either side of Ironfist.
const PHASED_WITH: &[(&str, &str)] = &[(
    "enc.location.flashpoint.republic.act_one.capital.event.rep_bridge.enc_ironfist_guards",
    "enc.location.flashpoint.republic.act_one.capital.event.rep_bridge.enc_ironfist",
)];

/// Every mission the install holds, and the records that tick them.
#[derive(Debug, Default)]
pub struct Missions {
    missions: Vec<Mission>,
    by_name: HashMap<String, usize>,
    by_name_lower: HashMap<String, usize>,
    by_id: HashMap<u64, usize>,
    kills_by_name: HashMap<String, Vec<Objective>>,
    /// Inverted index from objective to the kill target names attached to it.
    kill_names_by_objective: HashMap<Objective, Vec<String>>,
    talks_by_name: HashMap<String, Vec<Objective>>,
    kills_by_id: HashMap<u64, Vec<Objective>>,
    talks_by_id: HashMap<u64, Vec<Objective>>,
    /// The records whose bodies hold an item task's item, by name and id
    /// ([`MissionTask::item`]).
    drops_by_name: HashMap<String, Vec<Objective>>,
    drops_by_id: HashMap<u64, Vec<Objective>>,
    /// The missions whose steps show or hide a record, by its name.
    phased_by_name: HashMap<String, Vec<usize>>,
    /// A phased record's id, by its name.
    phase_ids: HashMap<String, u64>,
    /// The records some step of some mission shows: they exist only while
    /// a mission shows them ([`Missions::phase`]), when their own default
    /// is not known.
    phased_in: std::collections::HashSet<u64>,
    /// A phased record's own state when no current step names it: whether
    /// the spawner starts by itself (`spnAutoStart`); an encounter, whether
    /// it is active and any of its slots' spawners starts.
    phase_defaults: HashMap<u64, bool>,
    /// The phased encounters that are not active, each with the records of the
    /// spawners in its slots and of the people these spawn.
    waiting_groups: HashMap<u64, Vec<u64>>,
    /// Per-(mission_id, step_number) `plcStateObject` overrides from
    /// `qstSpawners` entries, storing `(record_id, state_object)`.
    phase_state_objects: HashMap<(u64, i64), Vec<(u64, String)>>,
    /// Reverse lookup from phased record id to its indexed name.
    phase_names_by_id: HashMap<u64, String>,
    /// How each mission fails, repeats and starts others, by mission id.
    extras: HashMap<u64, QuestExtras>,
    /// The scripts the missions name, by record id.
    script_names: HashMap<u64, String>,
    /// The repeat intervals of daily and weekly missions.
    intervals: Intervals,
    /// The mission steps a record's death fails, by its name and id.
    fails_by_name: HashMap<String, Vec<(usize, i64)>>,
    fails_by_id: HashMap<u64, Vec<(usize, i64)>>,
    /// Drop rolls made so far, and what this run's rolls start from.
    loot_rolls: std::sync::atomic::AtomicU64,
    loot_seed: u64,
    /// Records whose fields did not decode, or held no branch list.
    pub unreadable: usize,
    /// Quests whose title the string table did not hold.
    pub untitled: usize,
    /// Tasks whose line the string table did not hold.
    pub unlettered: usize,
    /// What missions give: experience, credits and items.
    pub rewards: crate::quest_rewards::RewardTables,
}

impl Missions {
    pub fn len(&self) -> usize {
        self.missions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.missions.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Mission> {
        self.missions.iter()
    }

    pub fn get(&self, id: u64) -> Option<&Mission> {
        self.by_id.get(&id).and_then(|&i| self.missions.get(i))
    }

    /// Missions given directly, indexed by name only: for tests and tools
    /// that build missions themselves rather than reading the install.
    pub fn from_list(mut missions: Vec<Mission>) -> Missions {
        missions.sort_by(|a, b| a.name.cmp(&b.name));
        let by_name = missions
            .iter()
            .enumerate()
            .map(|(i, m)| (m.name.clone(), i))
            .collect();
        let by_name_lower = missions
            .iter()
            .enumerate()
            .map(|(i, m)| (m.name.to_ascii_lowercase(), i))
            .collect();
        let by_id = missions
            .iter()
            .enumerate()
            .map(|(i, m)| (m.id, i))
            .collect();
        let mut out = Missions {
            missions,
            by_name,
            by_name_lower,
            by_id,
            ..Default::default()
        };
        out.index_objectives_by_id();
        out.link_related_variables();
        out
    }

    /// What the mission's record says beyond its tasks.
    pub fn extras(&self, quest: u64) -> Option<&QuestExtras> {
        self.extras.get(&quest)
    }

    /// The same for one step, by its number in the quest log.
    pub fn step_extras(&self, quest: u64, step: i64) -> Option<&StepExtras> {
        self.extras.get(&quest)?.steps.get(&step)
    }

    /// Sets a mission's extras, for missions given by [`Missions::from_list`].
    pub fn set_extras(&mut self, quest: u64, extras: QuestExtras) {
        self.extras.insert(quest, extras);
        self.index_failures(&HashMap::new());
    }

    /// Names a script record, for missions given by [`Missions::from_list`].
    pub fn set_script_name(&mut self, id: u64, name: &str) {
        self.script_names.insert(id, name.to_string());
    }

    /// Sets the repeat intervals, for missions given by
    /// [`Missions::from_list`].
    pub fn set_intervals(&mut self, intervals: Intervals) {
        self.intervals = intervals;
    }

    /// A hook as the script queue takes it: the script's name and the event.
    pub fn script_event(&self, hook: &Hook) -> Option<(String, String)> {
        let script = self.script_names.get(&hook.script)?;
        Some((script.clone(), hook.event.clone()))
    }

    /// Indexes the records whose death fails a mission step.
    fn index_failures(&mut self, names: &HashMap<u64, String>) {
        self.fails_by_id.clear();
        self.fails_by_name.clear();
        for (index, m) in self.missions.iter().enumerate() {
            let Some(extras) = self.extras.get(&m.id) else {
                continue;
            };
            for (step, s) in &extras.steps {
                for id in s.fail_objects.iter().filter(|id| **id != TIMER_OBJECT) {
                    self.fails_by_id
                        .entry(*id)
                        .or_default()
                        .push((index, *step));
                    if let Some(name) = names.get(id) {
                        self.fails_by_name
                            .entry(name.clone())
                            .or_default()
                            .push((index, *step));
                    }
                }
            }
        }
    }

    /// Fails every held mission whose current step is among `steps`. Answers
    /// whether there was one.
    fn fail_steps(&self, log: &mut Log, steps: &[(usize, i64)]) -> bool {
        let mut failed = false;
        for (mission, step) in steps {
            let quest = self.missions[*mission].id;
            if log.step(quest) == Some(*step) {
                failed |= self.fail(log, quest);
            }
        }
        failed
    }

    /// Fails the held missions whose current step says that `npc` must not
    /// die, and answers whether there was one. `npc` is the record's name, as
    /// for [`Self::record_kill`]. This is for a death the player did not
    /// cause, such as an ally's: it counts no kill and gives nothing.
    /// [`Self::record_kill`] fails these missions itself, so a death needs
    /// only one of the two.
    pub fn fail_for_death(&self, log: &mut Log, npc: &str) -> bool {
        self.fail_steps(log, self.failed_by(npc))
    }

    /// The mission steps `record`'s death fails, a spawner's variant counting
    /// as the record as for [`Self::kills`].
    fn failed_by(&self, record: &str) -> &[(usize, i64)] {
        let mut name = record;
        loop {
            if let Some(found) = self.fails_by_name.get(name) {
                return found;
            }
            match strip_variant(name) {
                Some(shorter) => name = shorter,
                None => return &[],
            }
        }
    }

    /// Fails a held mission, which takes it out of the log. A class story
    /// mission goes back to its start instead, because nobody gives it again
    /// and the story would end there. The mission watcher
    /// ([`crate::mission_watch`]) runs its failure scripts.
    pub fn fail(&self, log: &mut Log, quest: u64) -> bool {
        if !log.fail(quest) {
            return false;
        }
        if let Some(m) = self.get(quest)
            && m.class_quest
            && !m.hidden
        {
            log.take(quest);
            log.set_step(quest, m.granted_step());
        }
        true
    }

    /// Whether a mission's daily or weekly limit leaves room for another time
    /// through. True for a mission without one, and while the log has not been
    /// told the time.
    pub fn is_reset(&self, log: &Log, quest: u64) -> bool {
        let Some(now) = log.clock() else {
            return true;
        };
        let Some(extras) = self.extras.get(&quest) else {
            return true;
        };
        if !self.get(quest).is_some_and(|m| m.repeatable) {
            return true;
        }
        let interval = extras.repeat_interval.and_then(|i| self.intervals.get(i));
        let amount = usize::try_from(extras.repeat_amount).unwrap_or(1);
        interval.is_none_or(|i| i.allows(log, quest, amount, now))
    }

    /// The length in seconds of the reset period of a daily or weekly mission
    /// at `now`. `None` for a mission without one.
    pub fn reset_length(&self, quest: u64, now: i64) -> Option<i64> {
        let interval = self.extras.get(&quest)?.repeat_interval?;
        Some(self.intervals.get(interval)?.period(now)?.length)
    }

    /// The daily and weekly missions that can't be played on the weekday `now`
    /// falls on.
    pub fn not_playable(&self, now: i64) -> impl Iterator<Item = u64> + '_ {
        self.extras
            .iter()
            .filter(move |(_, extras)| {
                extras
                    .repeat_interval
                    .and_then(|i| self.intervals.get(i))
                    .is_some_and(|i| !i.is_playable(now))
            })
            .map(|(quest, _)| *quest)
            .filter(move |quest| self.get(*quest).is_some_and(|m| m.repeatable))
    }

    /// Which time through `quest` its scripts run in, counted from 0. It is
    /// the number of times a repeatable mission was finished. A mission that
    /// does not repeat always answers 0. A letter comes once for each number
    /// ([`crate::mail::MailInbox::deliver_repeat_letter`]).
    pub fn repeat_number(&self, log: &Log, quest: u64) -> u64 {
        if self.get(quest).is_some_and(|m| m.repeatable) {
            log.times_finished(quest)
        } else {
            0
        }
    }

    /// Indexes what each task asks to kill and use by record id, from the
    /// missions alone. Reading an install indexes again, with the records'
    /// names and the drops.
    fn index_objectives_by_id(&mut self) {
        for (mission, m) in self.missions.iter().enumerate() {
            for (step, task) in m
                .steps
                .iter()
                .flat_map(|s| s.tasks.iter().map(move |t| (s.number, t)))
                .filter(|(_, t)| t.item.is_none())
            {
                let objective = Objective {
                    mission,
                    step,
                    key: task.key,
                    count: task.count,
                };
                for (records, ids) in [
                    (&task.kills, &mut self.kills_by_id),
                    (&task.talks, &mut self.talks_by_id),
                ] {
                    for record in records {
                        ids.entry(*record).or_default().push(objective);
                    }
                }
            }
        }
    }

    /// Shares choice variables (`chose_*`) across sibling missions in the same
    /// quest folder (for example `republic_transition_arc` into `the_esseles`)
    /// so `next_step_for_log` reads cross-quest variables via
    /// [`crate::talk::quest_of_variable`] even when a mission lacks them in
    /// its own `variables` list.
    fn link_related_variables(&mut self) {
        let mut sources: Vec<(String, u64, Vec<(u64, String)>)> = Vec::new();
        for m in &self.missions {
            let Some((folder, _)) = m.name.rsplit_once('.') else {
                continue;
            };
            let choices: Vec<(u64, String)> = m
                .variables
                .iter()
                .filter(|(_, n)| n.starts_with("chose_"))
                .cloned()
                .collect();
            if !choices.is_empty() {
                sources.push((folder.to_string(), m.id, choices));
            }
        }
        if sources.is_empty() {
            return;
        }
        for m in &mut self.missions {
            let Some((folder, _)) = m.name.rsplit_once('.') else {
                continue;
            };
            for (src_folder, src_id, choices) in &sources {
                if *src_id == m.id || src_folder != folder {
                    continue;
                }
                for (id, name) in choices {
                    if !m.variables.iter().any(|(vid, _)| *vid == *id)
                        && !m.related_variables.iter().any(|(vid, _)| *vid == *id)
                    {
                        m.related_variables.push((*id, name.clone()));
                    }
                }
            }
        }
    }

    /// A mission's index ([`Missions::by_index`]) by its id.
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.by_id.get(&id).copied()
    }

    pub fn by_index(&self, index: usize) -> Option<&Mission> {
        self.missions.get(index)
    }

    /// Whether the catalog holds a mission whose internal name matches `name`
    /// ignoring ASCII case, in O(1) without scanning every mission.
    pub fn contains_name_ignore_ascii_case(&self, name: &str) -> bool {
        if self.by_name.contains_key(name) {
            return true;
        }
        if !name.bytes().any(|b| b.is_ascii_uppercase()) {
            return self.by_name_lower.contains_key(name);
        }
        if name.len() <= 256 {
            let mut buf = [0u8; 256];
            for (dst, &src) in buf.iter_mut().zip(name.as_bytes()) {
                *dst = src.to_ascii_lowercase();
            }
            if let Ok(lower) = std::str::from_utf8(&buf[..name.len()]) {
                return self.by_name_lower.contains_key(lower);
            }
        }
        self.by_name_lower.contains_key(&name.to_ascii_lowercase())
    }

    /// A mission by 16-hex-digit id, exact name, then the shortest name it
    /// names uniquely, and finally a title.
    pub fn find(&self, spec: &str) -> Option<&Mission> {
        let spec = spec.trim();
        if spec.len() == 16
            && let Ok(id) = u64::from_str_radix(spec, 16)
            && let Some(mission) = self.get(id)
        {
            return Some(mission);
        }
        if let Some(index) = self.by_name.get(spec) {
            return self.by_index(*index);
        }
        let lower = spec.to_ascii_lowercase();
        let suffix: Vec<&Mission> = self
            .missions
            .iter()
            .filter(|m| {
                m.name
                    .to_ascii_lowercase()
                    .strip_suffix(&lower)
                    .is_some_and(|head| head.ends_with('.') || head.is_empty())
            })
            .collect();
        if suffix.len() == 1 {
            return suffix.first().copied();
        }
        self.missions.iter().find(|m| {
            m.title
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(spec) || t.starts_with(spec))
        })
    }

    /// Every mission whose name or title holds `text`, ignoring case.
    pub fn search(&self, text: &str) -> Vec<&Mission> {
        let lower = text.to_ascii_lowercase();
        self.missions
            .iter()
            .filter(|m| {
                m.name.to_ascii_lowercase().contains(&lower)
                    || m.title
                        .as_deref()
                        .is_some_and(|t| t.to_ascii_lowercase().contains(&lower))
            })
            .collect()
    }

    /// The objectives a record's death ticks. A spawner's variant of a
    /// record (`..._wanderer`, `..._patrol`, `..._02`) counts as the record
    /// a task names when the variant itself is named by none.
    pub fn kills(&self, record: &str) -> &[Objective] {
        let mut name = record;
        loop {
            if let Some(found) = self.kills_by_name.get(name) {
                return found;
            }
            match strip_variant(name) {
                Some(shorter) => name = shorter,
                None => return &[],
            }
        }
    }

    /// Whether a held mission's current step has the player defeat
    /// `record` (by name) and that task isn't done yet: the moment the
    /// game's encounter scripts turn a target on the player (Callef, who
    /// talks first and fights once "Defeat Callef" is the task).
    pub fn current_kill_target(&self, log: &Log, record: &str) -> bool {
        self.kills(record)
            .iter()
            .chain(self.drops(record))
            .any(|o| {
                let quest = self.missions[o.mission].id;
                log.step(quest) == Some(o.step) && log.task_count(quest, o.key) < o.count
            })
    }

    /// Whether some mission has the player defeat, search or meet `record`.
    pub fn asks_for(&self, record: &str) -> bool {
        !(self.kills(record).is_empty()
            && self.talks(record).is_empty()
            && self.drops(record).is_empty())
    }

    /// Whether a held mission's current step has the player use `record`
    /// (by name) and that task isn't done yet.
    pub fn current_use_target(&self, log: &Log, record: &str) -> bool {
        self.talks(record).iter().any(|o| {
            let quest = self.missions[o.mission].id;
            log.step(quest) == Some(o.step) && log.task_count(quest, o.key) < o.count
        })
    }

    /// Whether `record`'s own talk is what a held mission waits for: its task
    /// was done as the talk opened ([`Missions::record_greeting`]), and the
    /// step that led to has no line of its own, as the talk's choice decides
    /// it. A player who left the talk without choosing has to be able to
    /// open it again.
    pub fn talk_undecided(&self, log: &Log, record: &str) -> bool {
        self.talks(record).iter().any(|o| {
            let m = &self.missions[o.mission];
            let greeted = m
                .tasks_at(o.step)
                .iter()
                .any(|t| t.key == o.key && t.state.is_none() && t.kills.is_empty());
            let Some(step) = log.step(m.id) else {
                return false;
            };
            let now = m.tasks_at(step);
            greeted
                && log.task_count(m.id, o.key) >= o.count
                && !now.is_empty()
                && now.iter().all(|t| t.text.is_none())
        })
    }

    /// Whether the player has already done a task naming `record` (by name),
    /// in a held or a done mission.
    pub fn target_done(&self, log: &Log, record: &str) -> bool {
        self.talks(record)
            .iter()
            .chain(self.kills(record))
            .any(|o| {
                let quest = self.missions[o.mission].id;
                log.progress(quest) == Some(Progress::Done)
                    || log.task_count(quest, o.key) >= o.count
            })
    }

    /// The objectives a record's death ticks, by record id.
    pub fn kills_by_id(&self, id: u64) -> &[Objective] {
        self.kills_by_id.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The item tasks whose item a record's body holds ([`MissionTask::item`]),
    /// a spawner's variant counting as the record as for [`Self::kills`].
    pub fn drops(&self, record: &str) -> &[Objective] {
        let mut name = record;
        loop {
            if let Some(found) = self.drops_by_name.get(name) {
                return found;
            }
            match strip_variant(name) {
                Some(shorter) => name = shorter,
                None => return &[],
            }
        }
    }

    pub fn drops_by_id(&self, id: u64) -> &[Objective] {
        self.drops_by_id.get(&id).map_or(&[], Vec::as_slice)
    }

    /// What the body of `record` (by name), defeated now, holds for the
    /// player: one of each item a held mission's current step still needs
    /// from it. As SWTOR, a mission item drops only for a player on that
    /// task, and not once they hold the task's count.
    ///
    /// A task's drop rarity decides whether a body holds its item, so each
    /// call rolls again. An object (`plc.`) always holds it, because it stays
    /// empty until the area is loaded again and a miss would stop the mission.
    pub fn loot_for(&self, log: &Log, record: &str) -> Vec<Drop> {
        self.loot_from(log, self.drops(record), record.starts_with("plc."))
    }

    pub fn loot_for_id(&self, log: &Log, id: u64) -> Vec<Drop> {
        self.loot_from(log, self.drops_by_id(id), false)
    }

    fn rolls_under(&self, chance: u8) -> bool {
        let n = self
            .loot_rolls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        percent_roll(self.loot_seed.wrapping_add(n)) <= chance
    }

    fn loot_from(&self, log: &Log, objectives: &[Objective], always: bool) -> Vec<Drop> {
        let mut out: Vec<Drop> = vec![];
        for o in objectives {
            let m = &self.missions[o.mission];
            if log.step(m.id) != Some(o.step) {
                continue;
            }
            let Some(task) = m.tasks_at(o.step).iter().find(|t| t.key == o.key) else {
                continue;
            };
            let Some(item) = task.item else {
                continue;
            };
            if m.item_count(log, item) >= task.count {
                continue;
            }
            let chance = self
                .step_extras(m.id, o.step)
                .and_then(|s| s.tasks.get(&o.key)?.drop_chance);
            if !always && chance.is_some_and(|c| !self.rolls_under(c)) {
                continue;
            }
            let drop = Drop {
                mission: o.mission,
                item,
            };
            if !out.contains(&drop) {
                out.push(drop);
            }
        }
        out
    }

    /// The player has taken a mission item from a body (one of `item` for
    /// `mission`): the mission's item variable counts it, up to its most,
    /// and each task of the current step tracking that item ticks to the
    /// count held, which may finish the step.
    pub fn record_loot(&self, log: &mut Log, mission: usize, item: u64) -> Vec<Change> {
        let Some(m) = self.by_index(mission) else {
            return vec![];
        };
        let Some(qi) = m.items.iter().find(|i| i.item == item) else {
            return vec![];
        };
        if log.step(m.id).is_none() {
            return vec![];
        }
        let held = (log.variable(m.id, qi.variable).unwrap_or(0) + 1).min(qi.max);
        log.set_variable(m.id, qi.variable, held);
        self.tick_held(log, mission)
    }

    /// The player has destroyed one of a mission's items: its item
    /// variable counts one fewer. Tasks already ticked stay ticked; while
    /// the step that drops it is current, its foes drop another
    /// ([`Self::loot_for`] counts what is held). False when none was held.
    pub fn destroy_item(&self, log: &mut Log, mission: usize, item: u64) -> bool {
        let Some(m) = self.by_index(mission) else {
            return false;
        };
        let Some(qi) = m.items.iter().find(|i| i.item == item) else {
            return false;
        };
        let held = log.variable(m.id, qi.variable).unwrap_or(0);
        if held <= 0 {
            return false;
        }
        log.set_variable(m.id, qi.variable, held - 1);
        true
    }

    /// Ticks each item task of a mission's current step to the count of its
    /// item held.
    pub fn tick_held(&self, log: &mut Log, mission: usize) -> Vec<Change> {
        let Some(m) = self.by_index(mission) else {
            return vec![];
        };
        let Some(step) = log.step(m.id) else {
            return vec![];
        };
        let mut objectives = vec![];
        for t in m.tasks_at(step) {
            let Some(item) = t.item else {
                continue;
            };
            let want = m.item_count(log, item).min(t.count);
            let have = log.task_count(m.id, t.key);
            if want <= have {
                continue;
            }
            // All but the last count quietly; the last ticks (and may
            // finish the step).
            if want - have > 1 {
                log.add_task(m.id, t.key, want - have - 1);
            }
            objectives.push(Objective {
                mission,
                step,
                key: t.key,
                count: t.count,
            });
        }
        self.tick(log, &objectives)
    }

    /// The mission items the player holds: each held (not done) mission's
    /// item variables above 0, in mission then declaration order.
    pub fn held_items(&self, log: &Log) -> Vec<HeldItem> {
        let mut out = vec![];
        for (quest, _) in log.iter() {
            if log.step(quest).is_none() {
                continue;
            }
            let Some(&mission) = self.by_id.get(&quest) else {
                continue;
            };
            for qi in &self.missions[mission].items {
                let count = log.variable(quest, qi.variable).unwrap_or(0);
                if count > 0 {
                    out.push(HeldItem {
                        mission,
                        item: qi.item,
                        count,
                    });
                }
            }
        }
        out
    }

    /// The objectives an interaction with a record ticks.
    pub fn talks(&self, record: &str) -> &[Objective] {
        self.talks_by_name.get(record).map_or(&[], Vec::as_slice)
    }

    pub fn talks_by_id(&self, id: u64) -> &[Objective] {
        self.talks_by_id.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Whether the player's missions show (`Some(true)`) or hide
    /// (`Some(false)`) the spawner or encounter `record`, or leave it alone
    /// (`None`: no mission phases it). The current step of each held
    /// mission decides the records it names (hidden wins between two). A
    /// record no current step names stays hidden if a step the player has
    /// been through, in a held or a done mission, last named it hidden: a
    /// hide holds (AFR's captured Benor Unaw, hidden from step 8 and not
    /// named after step 10, is not in the Gnarls cave again; the armory's
    /// warblade, taken at Arm Yourself 6, is not back on its rack). A show
    /// lasts only while its step is current: otherwise the record is in its
    /// own default state ([`Missions::set_phase_defaults`]), so a spawner
    /// that starts by itself is there and any other is not. Designers repeat
    /// a record on every step it should stay shown (Landing Party lists
    /// Skavak and the ship on each), so Corso Riggs's no-conversation
    /// spawner, shown at step 4 only, is gone when step 5 shows the one the
    /// player speaks to, and Overseer Tremel's office spawner is empty from
    /// Arm Yourself 4 to 7 while his intro one stands. Missions not taken
    /// decide nothing. A record whose default is not known is hidden when
    /// some step anywhere shows it.
    ///
    /// An encounter that is not active is empty by default. It is there all the
    /// same while a mission asks for one of its people
    /// ([`Missions::group_asked_for`]).
    ///
    /// A record in [`PHASED_WITH`] gets the answer of the record it belongs to.
    pub fn phase(&self, record: &str, log: &Log) -> Option<bool> {
        let record = PHASED_WITH
            .iter()
            .find(|(follower, _)| *follower == record)
            .map_or(record, |(_, leader)| leader);
        let missions = self.phased_by_name.get(record)?;
        let id = *self.phase_ids.get(record)?;
        let (mut current, mut hidden, mut shown_before) = (None, false, false);
        for &i in missions {
            let m = &self.missions[i];
            let walked: Vec<i64> = log
                .tasks_of(m.id)
                .map(|(key, _)| i64::from(key >> 20))
                .collect();
            match phase_at(m, id, log.progress(m.id), &walked) {
                Some(StepPhase::Current(shown)) => {
                    current = Some(current.unwrap_or(true) && shown);
                }
                Some(StepPhase::HiddenEarlier) => hidden = true,
                None => {
                    let before = flag_before(m, id, log.progress(m.id), &walked);
                    shown_before |= before == Some(true);
                }
            }
        }
        current
            .or_else(|| self.client_spawner(missions, id, log))
            .or(hidden.then_some(false))
            .or_else(|| {
                self.group_asked_for(missions, id, log, shown_before)
                    .then_some(true)
            })
            .or_else(|| self.phase_defaults.get(&id).copied())
            .or_else(|| self.phased_in.contains(&id).then_some(false))
    }

    /// Whether a mission asks for someone of an encounter that is not active.
    ///
    /// One of the missions that phase the encounter (`phased_by`) counts while
    /// its current step asks. It names the encounter on the steps that show it,
    /// so the group goes again with the next step. Any other mission, such as a
    /// bonus mission or a daily one, says nothing about the encounter. It counts
    /// from the step that asks and after it is done, so that nobody disappears
    /// in the middle of the fight when it ends.
    ///
    /// `shown_before` is whether a mission that phases the encounter has shown
    /// it on an earlier step and moved on. The encounter is over then, and only
    /// a step that still asks keeps it. Ironfist would otherwise stand on the
    /// bridge again after the fight.
    fn group_asked_for(&self, phased_by: &[usize], id: u64, log: &Log, shown_before: bool) -> bool {
        let Some(people) = self.waiting_groups.get(&id) else {
            return false;
        };
        std::iter::once(&id)
            .chain(people)
            .flat_map(|record| {
                [&self.kills_by_id, &self.talks_by_id, &self.drops_by_id]
                    .into_iter()
                    .filter_map(move |by_id| by_id.get(record))
            })
            .flatten()
            .any(|o| {
                let quest = self.missions[o.mission].id;
                match log.progress(quest) {
                    None => false,
                    Some(Progress::At(step)) if step == o.step => true,
                    Some(_) if shown_before || phased_by.contains(&o.mission) => false,
                    Some(Progress::Done) => true,
                    // The log keeps the count of a task it has moved on from.
                    Some(Progress::At(_)) => log.tasks_of(quest).any(|(key, _)| key == o.key),
                }
            })
    }

    /// What the client-only spawner lists of the held missions say of a
    /// record: those of each current step and of its tasks still open. Hidden
    /// wins between two.
    fn client_spawner(&self, missions: &[usize], id: u64, log: &Log) -> Option<bool> {
        let mut state = None;
        for &i in missions {
            let m = &self.missions[i];
            let Some(step) = log.step(m.id) else {
                continue;
            };
            let Some(extras) = self.step_extras(m.id, step) else {
                continue;
            };
            let open = m
                .tasks_at(step)
                .iter()
                .filter(|t| log.task_count(m.id, t.key) < t.count)
                .filter_map(|t| extras.tasks.get(&t.key).map(|t| &t.effects));
            for (record, shown) in std::iter::once(&extras.effects)
                .chain(open)
                .flat_map(|e| &e.client_spawners)
            {
                if *record == id {
                    state = Some(state.unwrap_or(true) && *shown);
                }
            }
        }
        state
    }

    /// Sets phased records' own states when no current step names them
    /// (record id, whether it is there by itself).
    pub fn set_phase_defaults(&mut self, defaults: impl IntoIterator<Item = (u64, bool)>) {
        self.phase_defaults.extend(defaults);
    }

    /// Sets the phased encounters that are not active, each with the records
    /// of its slots' spawners and of the people these spawn. They are empty
    /// when no current step names them.
    pub fn set_waiting_groups(&mut self, groups: impl IntoIterator<Item = (u64, Vec<u64>)>) {
        for (id, people) in groups {
            self.phase_defaults.insert(id, false);
            self.waiting_groups.insert(id, people);
        }
    }

    /// Sets `plcStateObject` overrides for `(mission_id, step)` from
    /// `qstSpawners` entries.
    pub fn set_phase_state_objects(
        &mut self,
        mission_id: u64,
        step: i64,
        entries: impl IntoIterator<Item = (u64, String)>,
    ) {
        let entries: Vec<(u64, String)> = entries.into_iter().collect();
        if !entries.is_empty() {
            self.phase_state_objects.insert((mission_id, step), entries);
        }
    }

    /// Returns the `plcStateObject` override for `record` on any active
    /// mission's current step in `log`, if one is set.
    pub fn phase_state_object(&self, record: &str, log: &Log) -> Option<&str> {
        let missions = self.phased_by_name.get(record)?;
        let id = *self.phase_ids.get(record)?;
        for &i in missions {
            let m = &self.missions[i];
            let Some(Progress::At(at)) = log.progress(m.id) else {
                continue;
            };
            if let Some(entries) = self.phase_state_objects.get(&(m.id, at))
                && let Some((_, state)) = entries.iter().find(|(rec_id, _)| *rec_id == id)
            {
                return Some(state.as_str());
            }
        }
        None
    }

    /// Returns the record names explicitly named in `qstSpawners` on
    /// `(quest_id, step)` so callers can invalidate Hydra overrides only for
    /// records touched by a newly entered quest step.
    pub fn records_named_on_step(&self, quest_id: u64, step: i64) -> Vec<&str> {
        let Some(mission) = self.get(quest_id) else {
            return Vec::new();
        };
        let Some(step_data) = mission.step(step) else {
            return Vec::new();
        };
        let mut ids: Vec<u64> = step_data.phases.iter().map(|(id, _)| *id).collect();
        if let Some(states) = self.phase_state_objects.get(&(quest_id, step)) {
            for (id, _) in states {
                if !ids.contains(id) {
                    ids.push(*id);
                }
            }
        }
        ids.into_iter()
            .filter_map(|id| self.phase_names_by_id.get(&id).map(String::as_str))
            .collect()
    }

    /// Indexes the phasing of missions given by [`Missions::from_list`],
    /// with the names of the records their steps phase (the install's
    /// missions are indexed from the catalog).
    pub fn index_phases(&mut self, names: &[(u64, &str)]) {
        for &(id, name) in names {
            self.phase_names_by_id
                .entry(id)
                .or_insert_with(|| name.to_string());
        }
        for (index, mission) in self.missions.iter().enumerate() {
            for &(id, name) in names {
                let named: Vec<bool> = mission
                    .steps
                    .iter()
                    .flat_map(|s| s.phases.iter().filter(|p| p.0 == id).map(|p| p.1))
                    .collect();
                if named.is_empty() {
                    continue;
                }
                if named.contains(&true) {
                    self.phased_in.insert(id);
                }
                self.phased_by_name
                    .entry(name.to_string())
                    .or_default()
                    .push(index);
                self.phase_ids.insert(name.to_string(), id);
            }
        }
    }

    /// How many distinct records a kill ticks, and how many an interaction
    /// ticks.
    pub fn objective_records(&self) -> (usize, usize) {
        (self.kills_by_name.len(), self.talks_by_name.len())
    }

    /// A task's line, by mission index, step and key.
    pub fn task_text(&self, mission: usize, step: i64, key: u32) -> Option<&str> {
        self.by_index(mission)?
            .step(step)?
            .tasks
            .iter()
            .find(|t| t.key == key)?
            .text
            .as_deref()
    }

    /// Whether the character could be given `quest` now: they don't hold it,
    /// and have not finished it unless it is repeatable. A daily or weekly
    /// mission also has to have reset ([`Self::is_reset`]).
    pub fn can_take(&self, log: &Log, quest: u64) -> bool {
        match log.progress(quest) {
            None => self.is_reset(log, quest),
            Some(Progress::At(_)) => false,
            Some(Progress::Done) => {
                self.get(quest).is_some_and(|m| m.repeatable) && self.is_reset(log, quest)
            }
        }
    }

    /// Gives the character `quest` at the step a grant puts it at, and
    /// answers that step. A finished repeatable mission starts again with
    /// its tasks and choices cleared. `None`, and nothing changes, when they
    /// can't take it ([`Self::can_take`]).
    pub fn grant(&self, log: &mut Log, quest: u64) -> Option<i64> {
        if !self.can_take(log, quest) {
            return None;
        }
        if !log.retake(quest) {
            log.take(quest);
        }
        let step = self.get(quest).map_or(1, Mission::granted_step);
        log.set_step(quest, step);
        Some(step)
    }

    /// Take a mission at its first step.
    pub fn take(&self, log: &mut Log, mission: usize) {
        if let Some(m) = self.by_index(mission) {
            log.take(m.id);
        }
    }

    /// Mends a log saved while a run's quest-step setting put every mission
    /// a conversation checked at its empty first step (the tracker showed
    /// them with no task). A grant never leaves a mission there, so a held
    /// mission at that step with no task done was never given (The Last
    /// Flight and Big Chief, which Braden's and Mako's conversations only ask
    /// about) and is taken out; one with tasks done was put back from further
    /// on (Attack of the Flesh Raiders) and goes forward again past every
    /// step its counts finish. A hidden mission (the class's global
    /// variables) is left alone: an intro's first node grants it at that
    /// step, and taking it out would make the intro start again. Answers
    /// what changed: each mission with its new step, `None` for one taken
    /// out.
    pub fn settle(&self, log: &mut Log) -> Vec<(u64, Option<i64>)> {
        let mut changed = vec![];
        let held: Vec<u64> = log
            .iter()
            .filter(|(_, p)| *p == Progress::At(1))
            .map(|(q, _)| q)
            .collect();
        for quest in held {
            let (Some(m), Some(index)) = (self.get(quest), self.index_of(quest)) else {
                continue;
            };
            if m.hidden || !m.is_placeholder(1) {
                continue;
            }
            if log.tasks_of(quest).all(|(_, count)| count <= 0) {
                log.remove(quest);
                changed.push((quest, None));
                continue;
            }
            let to = m.granted_step();
            if to == 1 || !log.set_step(quest, to) {
                continue;
            }
            // Steps whose tasks the saved counts already finish.
            for _ in 0..m.steps.len() {
                if self.advance(log, index).is_empty() {
                    break;
                }
            }
            changed.push((quest, log.step(quest)));
        }
        changed
    }

    /// Sets the variables the steps a held mission has passed set when done
    /// ([`qst::DONE_SETS`]), and its done tasks' on the current step: a log
    /// saved before these were kept (a Consular at the holograms without
    /// `qm_gnarls_arrival_triggered`) reads as the game would have it.
    /// Earlier steps of the current step's own branch count as passed.
    pub fn mend_done_variables(&self, log: &mut Log) {
        let held: Vec<(u64, i64)> = log
            .iter()
            .filter_map(|(q, p)| match p {
                Progress::At(step) => Some((q, step)),
                Progress::Done => None,
            })
            .collect();
        for (quest, at) in held {
            let Some(m) = self.get(quest) else {
                continue;
            };
            let Some(branch) = m.step(at).map(|s| s.branch) else {
                continue;
            };
            let mut ids = vec![];
            for s in &m.steps {
                if s.branch == branch && s.number < at {
                    ids.extend(s.done_sets.iter().copied());
                    ids.extend(s.tasks.iter().flat_map(|t| t.done_sets.iter().copied()));
                } else if s.number == at {
                    ids.extend(
                        s.tasks
                            .iter()
                            .filter(|t| log.task_count(quest, t.key) >= t.count)
                            .flat_map(|t| t.done_sets.iter().copied()),
                    );
                }
            }
            set_done_variables(log, ids);
        }
    }

    /// Puts a held mission back to the start (the mission log's Reset): the
    /// step a grant puts it at, with no task done.
    ///
    /// A flashpoint's run starts over whole, from its access mission or any
    /// mission of its own: those are taken out, for arriving to give afresh
    /// ([`Self::grant_entered_area_quests`]). Answers the flashpoint's area,
    /// which has to be built again if the player is in it; `None` for any
    /// other mission.
    pub fn reset(&self, log: &mut Log, quest: u64) -> Option<u64> {
        log.step(quest)?;
        let mut area = None;
        if let Some(inner) = self.run_of(log, quest) {
            let held: Vec<u64> = log
                .iter()
                .filter(|(_, p)| matches!(p, Progress::At(_)))
                .map(|(q, _)| q)
                .filter(|q| {
                    *q == inner.id || self.get(*q).is_some_and(|m| self.played_beside(inner, m))
                })
                .collect();
            for q in &held {
                log.abandon(*q);
            }
            if !held.is_empty() {
                area = inner.own_area();
            }
            if held.contains(&quest) {
                return area;
            }
        }
        let to = self.get(quest).map_or(1, Mission::granted_step);
        log.abandon(quest);
        log.take(quest);
        log.set_step(quest, to);
        area
    }

    /// The flashpoint mission whose run the held mission `quest` belongs to:
    /// the one `quest` gives the way into, or the one `quest` is or is played
    /// beside, while a held access mission's current step would give it back.
    fn run_of(&self, log: &Log, quest: u64) -> Option<&Mission> {
        let mission = self.get(quest)?;
        if let Some(inner) = self.access_to(mission) {
            return Some(inner);
        }
        log.iter()
            .filter_map(|(access, _)| {
                let step = log.step(access)?;
                let access = self.get(access)?;
                let inner = self.access_to(access)?;
                access
                    .tasks_at(step)
                    .iter()
                    .any(|t| t.talks.contains(&inner.id) || t.kills.contains(&inner.id))
                    .then_some(inner)
            })
            .find(|inner| inner.id == quest || self.played_beside(inner, mission))
    }

    /// Whether `m` is another mission of the flashpoint `inner` is the main
    /// one of (a bonus mission): in its folder, played in its area as far as
    /// its tasks say, and not one that only leads to or counts missions.
    fn played_beside(&self, inner: &Mission, m: &Mission) -> bool {
        let folder = |m: &Mission| m.name.rsplit_once('.').map(|(f, _)| f.to_string());
        m.id != inner.id
            && inner.name.contains("flashpoint")
            && folder(m) == folder(inner)
            && (m.areas.is_empty() || inner.own_area().is_some_and(|a| m.areas.contains(&a)))
            && !m
                .steps
                .iter()
                .flat_map(|s| &s.tasks)
                .flat_map(|t| t.talks.iter().chain(&t.kills))
                .any(|id| self.get(*id).is_some())
    }

    /// A mission's death ticks `record` counts towards.
    pub fn record_kill(&self, log: &mut Log, record: &str) -> Vec<Change> {
        self.fail_steps(log, self.failed_by(record));
        self.tick(log, self.kills(record))
    }

    pub fn record_kill_by_id(&self, log: &mut Log, id: u64) -> Vec<Change> {
        self.fail_steps(log, self.fails_by_id.get(&id).map_or(&[], Vec::as_slice));
        self.tick(log, self.kills_by_id(id))
    }

    /// The open tasks `encounter`'s defeat counts towards when nobody they
    /// name is left (`stands`: whether anyone of an encounter is) are done: a
    /// task can ask for more groups than the area places ("Clear Lord
    /// Vivicar's Forces in the Hangar" wants 11 of 9).
    pub fn record_none_left(
        &self,
        log: &mut Log,
        encounter: &str,
        stands: impl Fn(&str) -> bool,
    ) -> Vec<Change> {
        let mut over = vec![];
        for o in self.kills(encounter) {
            let quest = self.missions[o.mission].id;
            let missing = o.count - log.task_count(quest, o.key);
            if log.step(quest) != Some(o.step) || missing <= 0 {
                continue;
            }
            let left = self
                .kill_names_by_objective
                .get(o)
                .is_some_and(|names| names.iter().any(|name| stands(name)));
            if !left {
                // The tick below is the last of them.
                if missing > 1 {
                    log.add_task(quest, o.key, missing - 1);
                }
                over.push(*o);
            }
        }
        self.tick(log, &over)
    }

    /// A mission's interaction ticks `record` counts towards.
    pub fn record_interact(&self, log: &mut Log, record: &str) -> Vec<Change> {
        self.tick(log, self.talks(record))
    }

    /// The player has used the object `record`, and what the use set off (its
    /// script's "Set Quest State", the talk it opened) may have moved missions
    /// on already. `before` is the log as the use found it. One use counts
    /// once: it does only the tasks that were open then and have not moved
    /// since. `as_death` counts it as the object's destruction.
    pub fn record_use(
        &self,
        log: &mut Log,
        before: &Log,
        record: &str,
        as_death: bool,
    ) -> Vec<Change> {
        let named = if as_death {
            self.fail_steps(log, self.failed_by(record));
            self.kills(record)
        } else {
            self.talks(record)
        };
        let untouched: Vec<Objective> = named
            .iter()
            .filter(|o| {
                let quest = self.missions[o.mission].id;
                before.step(quest) == Some(o.step)
                    && log.step(quest) == Some(o.step)
                    && before.task_count(quest, o.key) == log.task_count(quest, o.key)
            })
            .copied()
            .collect();
        self.tick(log, &untouched)
    }

    /// The player has spoken with `record` to the end. As
    /// [`Self::record_interact`], but a task to defeat them is not done by
    /// talking: the Ravager Chieftain's "Defeat …" names him to use as well as
    /// to kill, and the talk before the fight did it.
    pub fn record_talk(&self, log: &mut Log, record: &str) -> Vec<Change> {
        let objectives: Vec<Objective> = self
            .talks(record)
            .iter()
            .filter(|o| {
                !self.missions[o.mission]
                    .tasks_at(o.step)
                    .iter()
                    .any(|t| t.key == o.key && t.wants_a_fight())
            })
            .cloned()
            .collect();
        self.tick(log, &objectives)
    }

    /// The player has started talking to `record`: the "speak to" tasks
    /// naming it that no conversation can test (they carry no state value,
    /// as Attack of the Flesh Raiders' "Speak to Master Satele Shan" in her
    /// meditation room) are done now, before the conversation picks its
    /// opening. Such a step leads into the branch the conversation is
    /// gated on (her talk opens only at branch 2 or 3), so taken at the
    /// conversation's end it played her one-line greeting instead. Tasks
    /// with a state are left to the conversation.
    pub fn record_greeting(&self, log: &mut Log, record: &str) -> Vec<Change> {
        let objectives: Vec<Objective> = self
            .talks(record)
            .iter()
            .filter(|o| {
                self.missions[o.mission]
                    .tasks_at(o.step)
                    .iter()
                    .any(|t| t.key == o.key && t.state.is_none() && t.kills.is_empty())
            })
            .cloned()
            .collect();
        self.tick(log, &objectives)
    }

    pub fn record_interact_by_id(&self, log: &mut Log, id: u64) -> Vec<Change> {
        self.tick(log, self.talks_by_id(id))
    }

    /// The player has arrived on the map page `page` (its id, as
    /// [`fmt_swtor::qst::TASK_MAP_PAGE`] holds it): every held mission whose
    /// step has a task with nothing to kill or use that points there ("Take
    /// a Speeder to the Gnarls", "Go to the Jedi Temple") does that task.
    /// A task with no line is the mission's own bookkeeping, done by a
    /// conversation or a script (Dark Temptations' confrontation with
    /// Ranna points at the Matriarch's building), so arriving doesn't. Nor
    /// does it do a "speak to" ([`MissionTask::wants_a_talk`]): Master Bela
    /// Kiwiiks waits where the player has just fought.
    pub fn record_arrival(&self, log: &mut Log, page: u64) -> Vec<Change> {
        let mut objectives = vec![];
        for (quest, _) in log.iter() {
            let (Some(step), Some(&index)) = (log.step(quest), self.by_id.get(&quest)) else {
                continue;
            };
            for t in self.missions[index].tasks_at(step) {
                if t.map_page == Some(page)
                    && t.text.is_some()
                    && t.kills.is_empty()
                    && t.talks.is_empty()
                    && !t.wants_a_talk()
                    && log.task_count(quest, t.key) < t.count
                {
                    objectives.push(Objective {
                        mission: index,
                        step,
                        key: t.key,
                        count: t.count,
                    });
                }
            }
        }
        self.tick(log, &objectives)
    }

    /// When entering `area_id`, grants any internal flashpoint/area mission
    /// referenced in `talks` or `kills` of a currently held access mission's
    /// active step (provided the inner mission's `areas` includes `area_id`),
    /// and advances past any initial pure area-entry step (such as "Board the
    /// Republic Transport Esseles") to the first interior step. Returns
    /// `(quest_id, step)` for every newly granted or advanced mission.
    pub fn grant_entered_area_quests(&self, log: &mut Log, area_id: u64) -> Vec<(u64, i64)> {
        let is_entry_step = |m: &Mission, step_num: i64, require_board_text: bool| -> bool {
            if step_num != m.granted_step() {
                return false;
            }
            let tasks = m.tasks_at(step_num);
            !tasks.is_empty()
                && tasks.iter().all(|t| {
                    t.kills.is_empty()
                        && t.talks.is_empty()
                        && !t.holocall
                        && (!require_board_text
                            || t.text.as_deref().is_some_and(|s| s.starts_with("Board ")))
                })
        };
        let held: Vec<(u64, i64)> = log
            .iter()
            .filter_map(|(q, p)| match p {
                Progress::At(step) => Some((q, step)),
                Progress::Done => None,
            })
            .collect();
        let mut out = Vec::new();
        for (q, step) in &held {
            let Some(outer) = self.get(*q) else {
                continue;
            };
            for t in outer.tasks_at(*step) {
                for &inner_id in t.talks.iter().chain(t.kills.iter()) {
                    let Some(inner) = self.get(inner_id) else {
                        continue;
                    };
                    if !inner.areas.contains(&area_id) {
                        continue;
                    }
                    let Some(mut start_step) = self.grant(log, inner_id) else {
                        continue;
                    };
                    if is_entry_step(inner, start_step, false)
                        && let Some(next) = self
                            .for_republic(*q)
                            .and_then(|republic| inner.side_step(start_step, republic))
                            .or_else(|| inner.next_step_for_log(start_step, log, None, false))
                    {
                        if let Some(done_step) = inner.step(start_step) {
                            for &v in &done_step.done_sets {
                                log.set_variable(inner_id, v, 1);
                            }
                        }
                        start_step = next;
                    }
                    log.set_step(inner_id, start_step);
                    if !out.iter().any(|(id, _)| *id == inner_id) {
                        out.push((inner_id, start_step));
                    }
                }
            }
        }
        for (q, step) in held {
            let Some(m) = self.get(q) else {
                continue;
            };
            if !m.areas.contains(&area_id) || !is_entry_step(m, step, true) {
                continue;
            }
            if let Some(next) = m.next_step_for_log(step, log, None, false) {
                if let Some(done_step) = m.step(step) {
                    for &v in &done_step.done_sets {
                        log.set_variable(q, v, 1);
                    }
                }
                log.set_step(q, next);
                if !out.iter().any(|(id, _)| *id == q) {
                    out.push((q, next));
                }
            }
        }
        out
    }

    /// A taxi ride has landed at the terminal `terminal` (its `tax.*`
    /// record's name). A held mission's task with nothing to kill whose
    /// event is taking a transport somewhere
    /// (`hook_take_a_transport_to_the_gnarls`) is done when every word of
    /// that place is in the terminal's name (`tax.tython.poi_gnarlsoutpost…`).
    /// The task may also name the pad to leave from as its object (the
    /// Consular's "Take the Taxi to the Gnarls" names the Jedi Retreat's
    /// pad 2): the event is still the landing. When the pad it names is one
    /// at that place, it is that one ("Take a Taxi to the Lower Wilds" names
    /// the Wilds' first pad, not the field research station's).
    pub fn record_transport(&self, log: &mut Log, terminal: &str) -> Vec<Change> {
        let objectives = self.transport_objectives(log, terminal);
        self.tick(log, &objectives)
    }

    /// Whether a held mission's current task is to take a transport to the
    /// terminal `terminal`, whose landing would do it.
    pub fn sends_by_transport(&self, log: &Log, terminal: &str) -> bool {
        !self.transport_objectives(log, terminal).is_empty()
    }

    fn transport_objectives(&self, log: &Log, terminal: &str) -> Vec<Objective> {
        let terminal = terminal.to_ascii_lowercase();
        let pad_of = |record: &str| record.rsplit('.').next().unwrap_or_default().to_string();
        let goes_to = |hook: &str, place_name: &str| {
            let hook = hook.to_ascii_lowercase();
            let Some(place) = ["transport_to_", "taxi_to_", "speeder_to_", "shuttle_to_"]
                .iter()
                .find_map(|k| hook.split_once(k).map(|(_, p)| p.to_string()))
            else {
                return false;
            };
            let words: Vec<&str> = place
                .split('_')
                .filter(|w| !w.is_empty() && *w != "the")
                .collect();
            !words.is_empty() && words.iter().all(|w| place_name.contains(w))
        };
        // The pads a task names as its objects, where it goes to one.
        let named_pads = |mission: usize, key: u32, hook: &str| -> Vec<String> {
            self.talks_by_name
                .iter()
                .filter(|(_, found)| found.iter().any(|o| o.mission == mission && o.key == key))
                .map(|(name, _)| name.to_ascii_lowercase())
                .filter(|name| name.contains(".taxi.") && goes_to(hook, name))
                .map(|name| pad_of(&name))
                .collect()
        };
        let mut objectives = vec![];
        for (quest, _) in log.iter() {
            let (Some(step), Some(&index)) = (log.step(quest), self.by_id.get(&quest)) else {
                continue;
            };
            for t in self.missions[index].tasks_at(step) {
                let Some(hook) = t.hook.as_deref().filter(|h| goes_to(h, &terminal)) else {
                    continue;
                };
                if !t.kills.is_empty() || log.task_count(quest, t.key) >= t.count {
                    continue;
                }
                let pads = named_pads(index, t.key, hook);
                if pads.is_empty() || pads.contains(&pad_of(&terminal)) {
                    objectives.push(Objective {
                        mission: index,
                        step,
                        key: t.key,
                        count: t.count,
                    });
                }
            }
        }
        objectives
    }

    /// The quest variable `variable` of mission `quest` (by name) has been
    /// set by a world script ("Set Quest State" as the player walks into a
    /// volume): records any matching variable on `log` and completes the held
    /// mission's open task on its current step that waits on that variable.
    pub fn record_hook(&self, log: &mut Log, quest: &str, variable: &str) -> Vec<Change> {
        if let Some(&index) = self.by_name.get(quest) {
            let m = &self.missions[index];
            if let Some(&(var_id, _)) = m
                .variables
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(variable))
            {
                let var_quest = crate::talk::quest_of_variable(var_id);
                let target_quest = if var_quest == m.id || self.by_id.contains_key(&var_quest) {
                    var_quest
                } else {
                    m.id
                };
                if log.variable(target_quest, var_id).unwrap_or(0) == 0 {
                    log.set_variable(target_quest, var_id, 1);
                }
            }
        }
        let objectives = self.hook_objectives(log, quest, variable);
        self.tick(log, &objectives)
    }

    /// A conversation node is about to fire hook `hook` of mission `quest`:
    /// a mission waiting at the first step of one branch, when the hook is
    /// that of another branch the same step opens onto, waits there instead.
    /// The choice is what tells the branches apart, and the mission had to
    /// wait somewhere until it was made: at the Tech Cache, taking the
    /// weapons is branch 2's hook and sabotaging them branch 3's. What the
    /// branch it leaves had handed over goes back.
    pub fn turn_to_hook(&self, log: &mut Log, quest: u64, hook: i64) {
        let (Some(at), Some(m)) = (log.step(quest), self.get(quest)) else {
            return;
        };
        let first_of = |branch: i64| m.steps.iter().find(|s| s.branch == branch);
        let Some(here) = m.step(at) else {
            return;
        };
        let waiting = !here.tasks.is_empty()
            && here.tasks.iter().all(|t| {
                t.text.is_none() && t.state != Some(hook) && log.task_count(quest, t.key) == 0
            });
        if !waiting || first_of(here.branch).map(|s| s.number) != Some(at) {
            return;
        }
        let Some(there) = m
            .steps
            .iter()
            .filter(|s| {
                s.next_branches.contains(&here.branch)
                    && s.tasks
                        .iter()
                        .all(|t| log.task_count(quest, t.key) >= t.count)
            })
            .flat_map(|s| &s.next_branches)
            .filter_map(|&b| first_of(b))
            .find(|s| s.tasks.iter().any(|t| t.state == Some(hook)))
        else {
            return;
        };
        for &v in &here.items_given {
            let held = log.variable(quest, v).unwrap_or(0);
            log.set_variable(quest, v, (held - 1).max(0));
        }
        log.set_step(quest, there.number);
        for &v in &there.items_given {
            let max = m
                .items
                .iter()
                .find(|i| i.variable == v)
                .map_or(1, |i| i.max);
            let held = log.variable(quest, v).unwrap_or(0);
            log.set_variable(quest, v, (held + 1).min(max));
        }
    }

    /// A conversation node has fired hook `hook` of mission `quest` with
    /// `count` ([`fmt_swtor::cnv::NODE_HOOK`]): each open task of the held
    /// mission's current step whose hook id (`qstHookId`, our
    /// [`MissionTask::state`]) it is takes that count, up to its own. The
    /// Consular's hologram talks credit the statue's own "Recover the …
    /// Hologram" and the master's hidden task this way.
    pub fn record_node_hook(
        &self,
        log: &mut Log,
        quest: u64,
        hook: i64,
        count: i64,
    ) -> Vec<Change> {
        let (Some(step), Some(&index)) = (log.step(quest), self.by_id.get(&quest)) else {
            return vec![];
        };
        let mut changes = vec![];
        for t in self.missions[index].tasks_at(step) {
            let had = log.task_count(quest, t.key);
            if t.state != Some(hook) || had >= t.count {
                continue;
            }
            let count = log.add_task(quest, t.key, count.clamp(1, t.count - had));
            changes.push(Change::Tick {
                mission: index,
                step,
                key: t.key,
                count,
                needed: t.count,
            });
        }
        if !changes.is_empty() {
            changes.extend(self.advance(log, index));
        }
        changes
    }

    /// Whether [`Self::record_hook`] would do a task now.
    pub fn waits_on_hook(&self, log: &Log, quest: &str, variable: &str) -> bool {
        !self.hook_objectives(log, quest, variable).is_empty()
    }

    fn hook_objectives(&self, log: &Log, quest: &str, variable: &str) -> Vec<Objective> {
        let Some(&index) = self.by_name.get(quest) else {
            return vec![];
        };
        let m = &self.missions[index];
        let Some(step) = log.step(m.id) else {
            return vec![];
        };
        m.tasks_at(step)
            .iter()
            .filter(|t| {
                t.hook
                    .as_deref()
                    .is_some_and(|h| h.eq_ignore_ascii_case(variable))
                    && log.task_count(m.id, t.key) < t.count
            })
            .map(|t| Objective {
                mission: index,
                step,
                key: t.key,
                count: t.count,
            })
            .collect()
    }

    /// The open tasks of held missions' current steps that wait on a quest
    /// variable a script sets, as (mission index, step, the task).
    pub fn hooked_tasks<'a>(&'a self, log: &Log) -> Vec<(usize, i64, &'a MissionTask)> {
        let mut out = vec![];
        for (quest, _) in log.iter() {
            let (Some(step), Some(&index)) = (log.step(quest), self.by_id.get(&quest)) else {
                continue;
            };
            for t in self.missions[index].tasks_at(step) {
                if t.hook.is_some() && log.task_count(quest, t.key) < t.count {
                    out.push((index, step, t));
                }
            }
        }
        out
    }

    /// A conversation has been played to its end, and its nodes tested the
    /// missions in `tested` (quest, the task states a node required it at):
    /// a held mission's "speak to" task on its current step whose state one
    /// of those nodes required is done. The game's server finishes such a
    /// task when the conversation ends; the task itself may name only an
    /// object the client doesn't have ("Talk to Callef" names a placed
    /// encounter of the server's), while the conversation's opening line
    /// is gated on exactly that task's state.
    pub fn record_conversation(&self, log: &mut Log, tested: &[(u64, Vec<i64>)]) -> Vec<Change> {
        let mut objectives = vec![];
        for (quest, states) in tested {
            let (Some(step), Some(&index)) = (log.step(*quest), self.by_id.get(quest)) else {
                continue;
            };
            for t in self.missions[index].tasks_at(step) {
                if t.kills.is_empty()
                    && (!t.talks.is_empty() || t.wants_a_talk())
                    && !t.holocall
                    && t.state.is_some_and(|s| states.contains(&s))
                    && log.task_count(*quest, t.key) < t.count
                    && !objectives
                        .iter()
                        .any(|o: &Objective| o.key == t.key && o.mission == index)
                {
                    objectives.push(Objective {
                        mission: index,
                        step,
                        key: t.key,
                        count: t.count,
                    });
                }
            }
        }
        self.tick(log, &objectives)
    }

    /// `npcs` (`npc.` records) spoke in a scene the player opened by using an
    /// object: each held mission's current "speak with" task for one of them
    /// is done, as a talk of their own would do it. The Tech Cache's scene
    /// goes on into the talk with T7, which "Speak with T7" asks for once the
    /// cache is dealt with. A task with a state is left to
    /// [`Missions::record_conversation`].
    pub fn record_spoken(&self, log: &mut Log, npcs: &[String]) -> Vec<Change> {
        let mut objectives = vec![];
        for (quest, _) in log.iter() {
            let (Some(step), Some(&index)) = (log.step(quest), self.by_id.get(&quest)) else {
                continue;
            };
            for t in self.missions[index].tasks_at(step) {
                let asks_for_one = t.map_targets.iter().any(|target| {
                    matches!(target, MapTarget::Spawner { record, .. }
                        if npcs.iter().any(|npc| npc.eq_ignore_ascii_case(record)))
                });
                if t.state.is_none()
                    && t.kills.is_empty()
                    && !t.talks.is_empty()
                    && !t.holocall
                    && asks_for_one
                    && log.task_count(quest, t.key) < t.count
                {
                    objectives.push(Objective {
                        mission: index,
                        step,
                        key: t.key,
                        count: t.count,
                    });
                }
            }
        }
        self.tick(log, &objectives)
    }

    /// The step timer of a held mission has run out: its open tasks that wait
    /// for that are done ([`crate::quest_extras::TIMER_RAN_OUT`]).
    pub fn record_timer(&self, log: &mut Log, quest: u64) -> Vec<Change> {
        let (Some(mission), Some(step)) = (self.index_of(quest), log.step(quest)) else {
            return vec![];
        };
        let waits = |t: &&MissionTask| {
            t.state == Some(crate::quest_extras::TIMER_RAN_OUT)
                || t.kills.contains(&TIMER_OBJECT)
                || t.talks.contains(&TIMER_OBJECT)
        };
        let objectives: Vec<Objective> = self.missions[mission]
            .tasks_at(step)
            .iter()
            .filter(waits)
            .map(|t| Objective {
                mission,
                step,
                key: t.key,
                count: t.count,
            })
            .collect();
        self.tick(log, &objectives)
    }

    /// The holocom calls waiting for the player: every held mission whose
    /// step has a task done by answering a call (`qst::TASK_HOLOCALL`, "Click
    /// On Your Holocom Button") that isn't done yet, with the NPC calling.
    /// In mission order, one call per mission.
    pub fn waiting_calls(&self, log: &Log) -> Vec<WaitingCall> {
        let mut calls = vec![];
        for (quest, _) in log.iter() {
            let (Some(step), Some(&index)) = (log.step(quest), self.by_id.get(&quest)) else {
                continue;
            };
            let found = self.missions[index].tasks_at(step).iter().find(|t| {
                t.holocall && t.holocall_npc.is_some() && log.task_count(quest, t.key) < t.count
            });
            if let Some(t) = found {
                calls.push(WaitingCall {
                    mission: index,
                    quest,
                    step,
                    key: t.key,
                    npc: t.holocall_npc.clone().unwrap_or_default(),
                });
            }
        }
        calls.sort_by_key(|c| c.mission);
        calls
    }

    /// The player has answered mission `mission`'s holocom call and played
    /// it to its end: its call task at the step it is at is done.
    pub fn record_holocall(&self, log: &mut Log, mission: usize) -> Vec<Change> {
        let objectives: Vec<Objective> = self
            .waiting_calls(log)
            .into_iter()
            .filter(|c| c.mission == mission)
            .filter_map(|c| {
                let count = self.missions[c.mission]
                    .tasks_at(c.step)
                    .iter()
                    .find(|t| t.key == c.key)?
                    .count;
                Some(Objective {
                    mission: c.mission,
                    step: c.step,
                    key: c.key,
                    count,
                })
            })
            .collect();
        // A call is one conversation: it does the whole task.
        for o in &objectives {
            let Some(m) = self.by_index(o.mission) else {
                continue;
            };
            let had = log.task_count(m.id, o.key);
            if o.count - had > 1 {
                log.add_task(m.id, o.key, o.count - had - 1);
            }
        }
        self.tick(log, &objectives)
    }

    fn tick(&self, log: &mut Log, objectives: &[Objective]) -> Vec<Change> {
        let mut changes = vec![];
        // One event completes at most one step of a mission: a record that
        // names a task on two steps must not tick the second one as well.
        let mut moved: Vec<usize> = vec![];
        for objective in objectives {
            if moved.contains(&objective.mission) {
                continue;
            }
            let Some(mission) = self.by_index(objective.mission) else {
                continue;
            };
            if log.step(mission.id) != Some(objective.step) {
                continue;
            }
            // A task done counts no further ("Kill K'lor'slugs: 6/6").
            if log.task_count(mission.id, objective.key) >= objective.count {
                continue;
            }
            let count = log.add_task(mission.id, objective.key, 1);
            changes.push(Change::Tick {
                mission: objective.mission,
                step: objective.step,
                key: objective.key,
                count,
                needed: objective.count,
            });
            let advanced = self.advance(log, objective.mission);
            if !advanced.is_empty() {
                moved.push(objective.mission);
            }
            changes.extend(advanced);
        }
        changes
    }

    /// Move a held mission on when every task of the step it is at is done,
    /// and finish it when its last step is.
    pub fn advance(&self, log: &mut Log, mission: usize) -> Vec<Change> {
        self.advance_with(log, mission, None)
    }

    /// [`Self::advance`] for a step a conversation choice just finished:
    /// `intent` is what the choice's variable says ([`intent_of`]), so a
    /// peaceful choice skips a fight that would follow.
    pub fn advance_by_choice(
        &self,
        log: &mut Log,
        mission: usize,
        intent: Option<bool>,
    ) -> Vec<Change> {
        self.advance_with(log, mission, Some(intent))
    }

    fn advance_with(
        &self,
        log: &mut Log,
        mission: usize,
        choice: Option<Option<bool>>,
    ) -> Vec<Change> {
        let Some(m) = self.by_index(mission) else {
            return vec![];
        };
        let Some(step) = log.step(m.id) else {
            return vec![];
        };
        // A task done sets its variables, as the step does when all are.
        set_done_variables(
            log,
            m.tasks_at(step)
                .iter()
                .filter(|t| log.task_count(m.id, t.key) >= t.count)
                .flat_map(|t| t.done_sets.clone())
                .collect(),
        );
        let extras = self.step_extras(m.id, step);
        if let Some(extras) = extras {
            let given = m
                .tasks_at(step)
                .iter()
                .filter(|t| log.task_count(m.id, t.key) >= t.count)
                .filter_map(|t| extras.tasks.get(&t.key))
                .flat_map(|t| t.effects.given.clone())
                .collect();
            set_done_variables(log, given);
        }
        if !self.step_done(log, m, step) {
            return vec![];
        }
        if let Some(s) = m.step(step) {
            set_done_variables(log, s.done_sets.clone());
        }
        if let Some(extras) = extras {
            set_done_variables(log, extras.effects.given.clone());
            let tasks = extras.tasks.values().map(|t| &t.effects);
            for &v in tasks
                .chain(std::iter::once(&extras.effects))
                .flat_map(|e| &e.taken)
            {
                log.set_variable(crate::talk::quest_of_variable(v), v, 0);
            }
        }
        let intent = choice.flatten().or_else(|| m.choice_intent(log));
        match m.next_step_for_log(step, log, intent, choice.is_some()) {
            Some(next) => {
                log.set_step(m.id, next);
                let mut changes = vec![Change::Advanced {
                    mission,
                    from: step,
                    to: next,
                }];
                // The step reached hands its items over and takes others
                // back; an item the new step's tasks track may finish them
                // at once (one picked up before the step asked for it).
                if let Some(s) = m.step(next) {
                    for &v in &s.items_given {
                        let max = m
                            .items
                            .iter()
                            .find(|i| i.variable == v)
                            .map_or(1, |i| i.max);
                        let held = log.variable(m.id, v).unwrap_or(0);
                        log.set_variable(m.id, v, (held + 1).min(max));
                    }
                    for &v in &s.items_taken {
                        log.set_variable(m.id, v, 0);
                    }
                }
                changes.extend(self.tick_held(log, mission));
                changes
            }
            None => {
                self.note_ending(log, m.id, step);
                log.finish(m.id);
                // Its mission items leave with it.
                for i in &m.items {
                    if log.variable(m.id, i.variable).is_some() {
                        log.set_variable(m.id, i.variable, 0);
                    }
                }
                let mut changes = vec![Change::Completed { mission }];
                changes.extend(self.record_finished(log, m.id));
                changes
            }
        }
    }

    /// Keeps that a mission ends at `step` on one of its alternate branches,
    /// which later conversations ask its ending variable about.
    pub fn note_ending(&self, log: &mut Log, quest: u64, step: i64) {
        let Some(m) = self.get(quest) else {
            return;
        };
        let alternate = m.step(step).is_some_and(|s| {
            m.branches
                .iter()
                .any(|b| b.number == s.branch && b.alternate_ending)
        });
        if alternate && let Some(v) = self.extras(quest).and_then(|e| e.ending_variable) {
            log.set_variable(quest, v, 1);
        }
    }

    /// Mission `quest` has just been finished: every held mission whose
    /// current step has a task naming it as its object ("Board the Esseles
    /// and Complete the Flashpoint" names the flashpoint's own mission) does
    /// that task. [`Self::advance`] calls this itself; a conversation that
    /// ends a mission outright has to.
    ///
    /// A run is one mode's: of several access missions for the flashpoint
    /// (`fpaccess_solo_…` and a group one) only one is done, the solo one
    /// when it is held. The others wait for a run of their own.
    pub fn record_finished(&self, log: &mut Log, quest: u64) -> Vec<Change> {
        let mut objectives: Vec<Objective> = vec![];
        // A task may name the mission both as what to kill and what to use.
        for o in self
            .kills_by_id(quest)
            .iter()
            .chain(self.talks_by_id(quest))
        {
            if !objectives
                .iter()
                .any(|had| had.mission == o.mission && had.key == o.key)
            {
                objectives.push(*o);
            }
        }
        let way_in = |o: &Objective| {
            self.by_index(o.mission).filter(|m| {
                log.step(m.id) == Some(o.step)
                    && m.name
                        .rsplit('.')
                        .next()
                        .is_some_and(|n| n.starts_with("fpaccess"))
            })
        };
        let used = objectives
            .iter()
            .filter_map(way_in)
            .min_by_key(|m| !m.name.contains("solo"))
            .map(|m| m.id);
        objectives.retain(|o| way_in(o).is_none_or(|m| Some(m.id) == used));
        self.tick(log, &objectives)
    }

    /// The flashpoint mission `access` gives the way into: the one mission
    /// its tasks name, when that is repeatable and has areas of its own. A
    /// weekly naming several missions gives the way into none.
    fn access_to(&self, access: &Mission) -> Option<&Mission> {
        let mut named = access
            .steps
            .iter()
            .flat_map(|s| &s.tasks)
            .flat_map(|t| t.talks.iter().chain(&t.kills))
            .filter_map(|id| self.get(*id));
        let inner = named.next()?;
        (inner.id != access.id
            && inner.repeatable
            && !inner.areas.is_empty()
            && named.all(|m| m.id == inner.id))
        .then_some(inner)
    }

    /// Every mission of the flashpoint in `area_id`: those played in its
    /// area, the others in their folders, and the access missions that lead
    /// to them. A weekly that only counts the flashpoint is not one, nor is
    /// a story mission that sends the player there (`fpwrapper_…`, Forged
    /// Alliances), though it may be in the same folder.
    pub fn flashpoint_missions(&self, area_id: u64) -> Vec<u64> {
        let story = |m: &Mission| {
            m.name
                .rsplit('.')
                .next()
                .is_some_and(|n| n.starts_with("fpwrapper"))
        };
        let folder = |m: &Mission| m.name.rsplit_once('.').map(|(f, _)| f.to_string());
        let folders: std::collections::HashSet<String> = self
            .missions
            .iter()
            .filter(|m| m.areas.contains(&area_id) && m.name.contains("flashpoint"))
            .filter_map(folder)
            .collect();
        let played = |m: &Mission| folder(m).is_some_and(|f| folders.contains(&f));
        self.missions
            .iter()
            .filter(|m| !story(m))
            .filter(|m| played(m) || self.access_to(m).is_some_and(played))
            .map(|m| m.id)
            .collect()
    }

    /// For testing: forgets everything about the flashpoint in `area_id`
    /// ([`Self::flashpoint_missions`]), also that it was ever finished.
    /// Answers how many missions there were to forget, and `None` when the
    /// install has no missions for it.
    pub fn wipe_flashpoint(&self, log: &mut Log, area_id: u64) -> Option<usize> {
        let missions = self.flashpoint_missions(area_id);
        if missions.is_empty() {
            return None;
        }
        Some(missions.into_iter().filter(|q| log.forget(*q)).count())
    }

    /// The missions of the story chapter whose mission is `name`: that one and its
    /// bonus missions. The chapter's own comes first. Empty when the install lacks it.
    pub fn chapter_missions(&self, name: &str) -> Vec<u64> {
        let Some(own) = self.missions.iter().find(|m| m.name == name) else {
            return Vec::new();
        };
        // `….seasons.01.ep_01_the_hunt` has its bonuses in
        // `….seasons.01_bonuses.ep_01_…`.
        let bonuses = name.rsplit_once('.').and_then(|(folder, last)| {
            let number = last.split('_').nth(1)?;
            Some(format!("{folder}_bonuses.ep_{number}_"))
        });
        let bonuses = self.missions.iter().filter(|m| {
            bonuses
                .as_ref()
                .is_some_and(|b| m.name.starts_with(b.as_str()))
        });
        std::iter::once(own).chain(bonuses).map(|m| m.id).collect()
    }

    /// Whether `quest` is the Republic's (`Some(true)`) or the Empire's, as
    /// its name says, or else the name of the mission it gives the way into.
    /// `None` when neither names one side.
    pub fn for_republic(&self, quest: u64) -> Option<bool> {
        let side = |m: &Mission| {
            let has = |sides: &[&str]| m.name.split(['.', '_']).any(|w| sides.contains(&w));
            let republic = has(&["republic", "rep", "pub"]);
            (republic != has(&["empire", "imperial", "imp"])).then_some(republic)
        };
        let mission = self.get(quest)?;
        side(mission).or_else(|| side(self.access_to(mission)?))
    }

    /// For testing: hands out the flashpoint in `area_id`, just wiped, for a
    /// first run: its access mission (the solo one when it has several), or
    /// its own mission when it has none. Two factions can have missions of
    /// their own in one area (Assault on Tython): the player's is given,
    /// the other's only when there is no other. Answers the mission and its
    /// step.
    pub fn give_flashpoint(
        &self,
        log: &mut Log,
        area_id: u64,
        republic: bool,
    ) -> Option<(u64, i64)> {
        let others = |m: &Mission| self.for_republic(m.id) == Some(!republic);
        let missions: Vec<&Mission> = self
            .flashpoint_missions(area_id)
            .into_iter()
            .filter_map(|q| self.get(q))
            .collect();
        let leads_here = |m: &&&Mission| {
            self.access_to(m)
                .is_some_and(|inner| inner.areas.contains(&area_id))
        };
        let first = missions
            .iter()
            .filter(leads_here)
            .min_by_key(|m| (others(m), !m.name.contains("solo")))
            .or_else(|| {
                missions
                    .iter()
                    .filter(|m| m.areas.contains(&area_id))
                    .min_by_key(|m| (others(m), m.hidden))
            })?;
        self.grant(log, first.id).map(|step| (first.id, step))
    }

    /// The player sets out for `area_id`. When it is a flashpoint whose
    /// access mission they have finished and may repeat, that is taken
    /// again, so arriving starts a new run
    /// ([`Self::grant_entered_area_quests`]). Nothing changes while the
    /// flashpoint's mission or a way into it is still held. When the access
    /// mission waits for its weekly reset, the flashpoint's own mission is
    /// taken alone, so the run still has one. Answers the mission taken and
    /// its step.
    pub fn retake_access(&self, log: &mut Log, area_id: u64) -> Option<(u64, i64)> {
        let mut finished = None;
        for (quest, progress) in log.iter() {
            let Some(access) = self.get(quest) else {
                continue;
            };
            let Some(inner) = self.access_to(access) else {
                continue;
            };
            if inner.own_area() != Some(area_id) {
                continue;
            }
            if progress != Progress::Done || log.step(inner.id).is_some() {
                return None;
            }
            if access.repeatable
                && (finished.is_none()
                    || finished.is_some_and(|(q, _)| !self.can_take(log, q))
                        && self.can_take(log, quest))
            {
                finished = Some((quest, inner.id));
            }
        }
        let (access, inner) = finished?;
        [access, inner]
            .into_iter()
            .find_map(|q| self.grant(log, q).map(|step| (q, step)))
    }

    /// Whether every task of `step` has its count. A task's state value is
    /// the kind of task it is, which a step's tasks often share ("Defeat
    /// Suri", "Defeat Tannac", "Defeat Tannac's Followers" all carry the
    /// same one), so it never makes tasks alternatives: each is needed. A
    /// step with no tasks is not done by this test; nothing would tick it.
    fn step_done(&self, log: &Log, mission: &Mission, step: i64) -> bool {
        let tasks = mission.tasks_at(step);
        !tasks.is_empty()
            && tasks
                .iter()
                .all(|t| log.task_count(mission.id, t.key) >= t.count)
    }

    /// Every mission in the install, read from the catalog's one walk.
    pub fn load(install: &tor_vfs::Install, catalog: &PrototypeCatalog, lang: &str) -> Self {
        let strings = string_table(install, lang);
        let mut out = Missions::default();
        let mut parsed = Vec::new();
        let mut hydra_ids = Vec::new();
        for (id, name, fields) in catalog.records_starting_with(install, "qst.") {
            let Some(quest) = qst::read(&fields) else {
                out.unreadable += 1;
                continue;
            };
            for (step_num, entries) in extract_phase_state_objects(&fields) {
                out.phase_state_objects.insert((id, step_num), entries);
            }
            let extras = QuestExtras::read(&fields);
            hydra_ids.extend(extras.scripts());
            out.extras.insert(id, extras);
            for (_, step) in quest.steps() {
                for hook in [
                    &step.hydra_on_start,
                    &step.hydra_on_success,
                    &step.hydra_on_increment,
                ]
                .into_iter()
                .flatten()
                {
                    hydra_ids.push(hook.script);
                }
                for task in &step.tasks {
                    for hook in [
                        &task.hydra_on_start,
                        &task.hydra_on_success,
                        &task.hydra_on_increment,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        hydra_ids.push(hook.script);
                    }
                }
            }
            parsed.push((id, name, quest));
        }
        hydra_ids.sort_unstable();
        hydra_ids.dedup();
        let mut hydra_names = catalog.names_by_ids(install, hydra_ids.iter().copied());
        for id in hydra_ids {
            if !hydra_names.contains_key(&id)
                && let Ok((name, _)) = catalog.fields_and_name_by_id(install, id)
            {
                hydra_names.insert(id, name);
            }
        }
        for (id, name, quest) in parsed {
            let mission = out.mission(id, name, quest, &strings, &hydra_names);
            out.missions.push(mission);
        }
        out.script_names = hydra_names;
        if let Ok(fields) = catalog.fields_by_name(install, crate::quest_resets::REPEAT_INTERVALS) {
            out.intervals = Intervals::read(&fields);
        }
        out.loot_seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        out.missions.sort_by(|a, b| a.name.cmp(&b.name));
        for (i, m) in out.missions.iter().enumerate() {
            out.by_name.insert(m.name.clone(), i);
            out.by_name_lower.insert(m.name.to_ascii_lowercase(), i);
            out.by_id.insert(m.id, i);
        }
        out.reindex(install, catalog);
        out.link_related_variables();
        out.rewards = crate::quest_rewards::RewardTables::load(install, catalog);
        out
    }

    fn mission(
        &mut self,
        id: u64,
        name: String,
        quest: Quest,
        strings: &Table,
        hydra_names: &HashMap<u64, String>,
    ) -> Mission {
        let resolve_hydra = |h: &Option<qst::HydraScriptRef>| -> Option<(String, String)> {
            let h = h.as_ref()?;
            let script = hydra_names.get(&h.script)?.clone();
            (!h.hook.is_empty()).then_some((script, h.hook.clone()))
        };
        let title = quest.title.and_then(|s| strings.get(s));
        if title.is_none() {
            self.untitled += 1;
        }
        let branches: Vec<MissionBranch> = quest
            .branches
            .iter()
            .map(|b| MissionBranch {
                number: b.number,
                alternate_ending: b.alternate_ending,
                condition: b.condition.clone(),
            })
            .collect();
        let mut steps = vec![];
        for (branch, step) in quest.steps() {
            let tasks = step
                .tasks
                .iter()
                .map(|t| {
                    if let Some(id) = t.text
                        && strings.get(id).is_none()
                    {
                        self.unlettered += 1;
                    }
                    MissionTask {
                        number: t.number,
                        key: qst::task_key(branch.number, step.number, t.number),
                        text: t.text.and_then(|s| strings.get(s)),
                        state: t.state,
                        count: t.count,
                        kills: t.objects.clone(),
                        talks: t.interacts.clone(),
                        variable: t.id,
                        map_page: t.map_page,
                        area: t.area,
                        hook: t.hook.and_then(|h| {
                            quest
                                .variables
                                .iter()
                                .find(|(id, _)| *id == h)
                                .map(|v| v.1.clone())
                        }),
                        holocall_npc: t.holocall_npc.clone(),
                        holocall: t.holocall,
                        map_targets: t
                            .map_targets
                            .iter()
                            .filter_map(|r| MapTarget::parse(r))
                            .collect(),
                        done_sets: t.done_sets.clone(),
                        item: t.id.and_then(|v| {
                            quest.items.iter().find(|i| i.variable == v).map(|i| i.item)
                        }),
                        auto_complete: t.auto_complete,
                        hook_flags: t.hook_flags,
                        hydra_on_start: resolve_hydra(&t.hydra_on_start),
                        hydra_on_success: resolve_hydra(&t.hydra_on_success),
                        hydra_on_increment: resolve_hydra(&t.hydra_on_increment),
                    }
                })
                .collect();
            let journal_lines: Vec<String> = step
                .journal_entries
                .iter()
                .filter_map(|&sid| strings.get(sid))
                .filter(|s| !s.trim().is_empty())
                .collect();
            let journal_text = (!journal_lines.is_empty()).then(|| journal_lines.join("\n\n"));
            steps.push(MissionStep {
                branch: branch.number,
                number: step_number(branch.number, step.number),
                tasks,
                journal_text,
                phases: step.phases.clone(),
                spawner_variables: step.spawner_variables.clone(),
                next_branches: step.next_branches.clone(),
                condition: step.condition.clone(),
                done_sets: step.done_sets.clone(),
                items_given: step.items_given.clone(),
                items_taken: step.items_taken.clone(),
                hydra_on_start: resolve_hydra(&step.hydra_on_start),
                hydra_on_success: resolve_hydra(&step.hydra_on_success),
                hydra_on_increment: resolve_hydra(&step.hydra_on_increment),
            });
        }
        Mission {
            id,
            name,
            title,
            level: quest.level,
            min_level: quest.min_level,
            class_quest: quest.class_quest,
            bonus: quest.bonus,
            repeatable: quest.repeatable,
            hidden: quest.hidden,
            marker: quest.marker,
            branches,
            steps,
            variables: quest.variables,
            related_variables: Vec::new(),
            defaults: quest.defaults,
            areas: quest.areas,
            difficulty: quest.difficulty,
            credits_row: quest.credits,
            image: quest.icon.filter(|i| !i.is_empty()),
            items: quest.items,
        }
    }

    /// Fill both indexes, once the missions are in their final order. A
    /// caller that holds a record's id (game data) and one that holds its
    /// name (the viewer's combatants do) each find its objectives.
    fn reindex(&mut self, install: &tor_vfs::Install, catalog: &PrototypeCatalog) {
        let mut by_name: (
            HashMap<String, Vec<Objective>>,
            HashMap<String, Vec<Objective>>,
        ) = Default::default();
        let mut by_id: (HashMap<u64, Vec<Objective>>, HashMap<u64, Vec<Objective>>) =
            Default::default();
        let mut drops: (
            HashMap<String, Vec<Objective>>,
            HashMap<u64, Vec<Objective>>,
        ) = Default::default();
        // Every target's name in one pass, bucket by bucket.
        let names_of = catalog.names_by_ids(
            install,
            self.missions
                .iter()
                .flat_map(|m| &m.steps)
                .flat_map(|s| &s.tasks)
                .flat_map(|t| t.kills.iter().chain(&t.talks).copied()),
        );
        for (index, mission) in self.missions.iter().enumerate() {
            for step in &mission.steps {
                for task in &step.tasks {
                    let objective = Objective {
                        mission: index,
                        step: step.number,
                        key: task.key,
                        count: task.count,
                    };
                    // An item task's records hold its item: neither their
                    // death nor their use ticks it.
                    if task.item.is_some() {
                        for record in task.kills.iter().chain(&task.talks) {
                            let ids = drops.1.entry(*record).or_default();
                            if !ids.contains(&objective) {
                                ids.push(objective);
                            }
                            if let Some(name) = names_of.get(record) {
                                let names = drops.0.entry(name.clone()).or_default();
                                if !names.contains(&objective) {
                                    names.push(objective);
                                }
                            }
                        }
                        continue;
                    }
                    for (records, names, ids) in [
                        (&task.kills, &mut by_name.0, &mut by_id.0),
                        (&task.talks, &mut by_name.1, &mut by_id.1),
                    ] {
                        for record in records {
                            ids.entry(*record).or_default().push(objective);
                            if let Some(name) = names_of.get(record) {
                                names.entry(name.clone()).or_default().push(objective);
                            }
                        }
                    }
                }
            }
        }
        let fail_objects = catalog.names_by_ids(
            install,
            self.extras
                .values()
                .flat_map(|e| e.steps.values())
                .flat_map(|s| s.fail_objects.iter().copied())
                .filter(|id| *id != TIMER_OBJECT),
        );
        self.index_failures(&fail_objects);
        // The client-only spawners each mission names.
        let client: HashMap<u64, Vec<(u64, bool)>> = self
            .extras
            .iter()
            .map(|(quest, e)| {
                let states = e
                    .steps
                    .values()
                    .flat_map(|s| {
                        std::iter::once(&s.effects).chain(s.tasks.values().map(|t| &t.effects))
                    })
                    .flat_map(|e| e.client_spawners.iter().copied())
                    .collect::<Vec<_>>();
                (*quest, states)
            })
            .filter(|(_, states)| !states.is_empty())
            .collect();
        let phased = catalog.names_by_ids(
            install,
            self.missions
                .iter()
                .flat_map(|m| &m.steps)
                .flat_map(|s| s.phases.iter().map(|(id, _)| *id))
                .chain(
                    self.phase_state_objects
                        .values()
                        .flat_map(|entries| entries.iter().map(|(id, _)| *id)),
                )
                .chain(client.values().flatten().map(|(id, _)| *id)),
        );
        for (id, name) in &phased {
            self.phase_names_by_id
                .entry(*id)
                .or_insert_with(|| name.clone());
        }
        for (index, mission) in self.missions.iter().enumerate() {
            let client = client.get(&mission.id).map_or(&[][..], Vec::as_slice);
            let mut ids: Vec<u64> = mission
                .steps
                .iter()
                .flat_map(|s| s.phases.iter().map(|(id, _)| *id))
                .chain(
                    mission
                        .steps
                        .iter()
                        .filter_map(|s| self.phase_state_objects.get(&(mission.id, s.number)))
                        .flat_map(|entries| entries.iter().map(|(id, _)| *id)),
                )
                .chain(client.iter().map(|(id, _)| *id))
                .collect();
            ids.sort_unstable();
            ids.dedup();
            for id in ids {
                if mission
                    .steps
                    .iter()
                    .any(|s| s.phases.iter().any(|&(p, shown)| p == id && shown))
                    || client.contains(&(id, true))
                {
                    self.phased_in.insert(id);
                }
                if let Some(name) = phased.get(&id) {
                    self.phased_by_name
                        .entry(name.clone())
                        .or_default()
                        .push(index);
                    self.phase_ids.insert(name.clone(), id);
                }
            }
        }
        let (defaults, waiting) = phase_defaults(install, catalog, phased.keys().copied());
        self.phase_defaults = defaults;
        self.waiting_groups.clear();
        self.set_waiting_groups(waiting);
        self.kill_names_by_objective.clear();
        for (name, tasks) in &by_name.0 {
            for &objective in tasks {
                let names = self.kill_names_by_objective.entry(objective).or_default();
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        self.kills_by_name = by_name.0;
        self.talks_by_name = by_name.1;
        self.kills_by_id = by_id.0;
        self.talks_by_id = by_id.1;
        self.drops_by_name = drops.0;
        self.drops_by_id = drops.1;
    }
}

/// Sets each quest variable in `ids` (a variable id names its quest) to
/// true, as a task or step done does ([`qst::DONE_SETS`]).
fn set_done_variables(log: &mut Log, ids: Vec<u64>) {
    for id in ids {
        let quest = crate::talk::quest_of_variable(id);
        if log.variable(quest, id).unwrap_or(0) == 0 {
            log.set_variable(quest, id, 1);
        }
    }
}

/// `spnAutoStart`: the spawner places its NPC or object by itself.
const SPAWNER_AUTO_START: u64 = 0x4000_0000_293d_be27;
/// `plcStateObject` override inside a `qstSpawners` entry: the state the
/// object takes when the step starts, and the one it has when the area loads
/// during the step.
const PLC_STATE_OBJECT: u64 = 0x4000_000d_bd7c_6f8d;
const PLC_SPIN_UP_STATE: u64 = 0x4000_000d_632d_5101;
const PLC_STEP_START_STATE: u64 = 0x4000_000d_632d_5102;

/// A number from 1 to 100, spread evenly over the seeds.
fn percent_roll(seed: u64) -> u8 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) % 100) as u8 + 1
}

fn extract_phase_state_objects(
    fields: &fmt_swtor::gom::fields::Fields,
) -> Vec<(i64, Vec<(u64, String)>)> {
    use fmt_swtor::gom::fields::{Field, Value};
    fn get_field(list: &[Field], id: u64) -> Option<&Value> {
        list.iter().find(|f| f.id == id).map(|f| &f.value)
    }
    let as_int = |v: Option<&Value>| match v {
        Some(Value::Int(i) | Value::Enum(i)) => Some(*i),
        _ => None,
    };
    let Some(Value::List(branches)) = get_field(&fields.fields, qst::BRANCHES) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for branch in branches {
        let Value::Object(bf) = branch else {
            continue;
        };
        let Some(branch_num) = as_int(get_field(bf, qst::BRANCH_NUMBER)) else {
            continue;
        };
        let Some(Value::List(steps)) = get_field(bf, qst::STEPS) else {
            continue;
        };
        for step in steps {
            let Value::Object(sf) = step else {
                continue;
            };
            let Some(step_num) = as_int(get_field(sf, qst::STEP_NUMBER)) else {
                continue;
            };
            let Some(Value::Map(entries)) = get_field(sf, qst::STEP_PHASES) else {
                continue;
            };
            let mut state_objects = Vec::new();
            for (k, v) in entries {
                let (Value::Ref(rec_id) | Value::Ref2(rec_id)) = *k else {
                    continue;
                };
                let Value::Object(ef) = v else {
                    continue;
                };
                let Some(Value::Object(states)) = get_field(ef, PLC_STATE_OBJECT) else {
                    continue;
                };
                let state = [PLC_STEP_START_STATE, PLC_SPIN_UP_STATE]
                    .into_iter()
                    .find_map(|id| match get_field(states, id) {
                        Some(Value::Str(s)) => Some(s.trim()).filter(|s| !s.is_empty()),
                        _ => None,
                    });
                if let Some(state) = state {
                    state_objects.push((rec_id, state.to_string()));
                }
            }
            if !state_objects.is_empty() {
                out.push((step_number(branch_num, step_num), state_objects));
            }
        }
    }
    out
}
/// An encounter's slots, each with the spawner record it uses.
const ENCOUNTER_SLOT_SPAWNERS: u64 = 0x4000_0006_5f88_74e4;

/// Each phased record's own state: a spawner's `spnAutoStart`, an
/// encounter's (`enc.`) whether any slot's spawner starts by itself.
/// Records that are neither are left out.
///
/// The second map holds the encounters that would start by their spawners but
/// are not active themselves, each with its spawners and their people. The
/// real servers leave these empty. That comes from what the authors of a
/// third-party emulator observed, and not from the client. World-event
/// encounters are not among them, because their event decides about them.
fn phase_defaults(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    ids: impl IntoIterator<Item = u64>,
) -> (HashMap<u64, bool>, HashMap<u64, Vec<u64>>) {
    use fmt_swtor::gom::fields::Value;
    use swtor_world::catalog::{ENCOUNTER_ACTIVE, SPAWNED_ID, SPAWNER_ROWS};
    let field = |f: &fmt_swtor::gom::fields::Fields, id: u64| {
        f.fields
            .iter()
            .find(|x| x.id == id)
            .map(|x| x.value.clone())
    };
    let auto = |f: &fmt_swtor::gom::fields::Fields| {
        matches!(field(f, SPAWNER_AUTO_START), Some(Value::Bool(true)))
    };
    // Read in bucket order, the encounters' slot spawners in a second pass
    // (also in bucket order): each bucket is decompressed about once. Read
    // in hash order the bucket cache thrashed and this took 15-20 s.
    let mut ids: Vec<u64> = ids.into_iter().collect();
    catalog.sort_by_bucket(&mut ids);
    let mut out = HashMap::new();
    let mut waiting = HashMap::new();
    let mut encounters: Vec<(u64, Vec<u64>, bool)> = Vec::new();
    for id in ids {
        let Ok((name, f)) = catalog.fields_and_name_by_id(install, id) else {
            continue;
        };
        if name.starts_with("spn.") {
            out.insert(id, auto(&f));
        } else if name.starts_with("enc.")
            && let Some(Value::Map(slots)) = field(&f, ENCOUNTER_SLOT_SPAWNERS)
        {
            let refs: Vec<u64> = slots
                .iter()
                .filter_map(|(_, v)| match v {
                    Value::Ref(r) | Value::Ref2(r) => Some(*r),
                    _ => None,
                })
                .collect();
            let active = matches!(field(&f, ENCOUNTER_ACTIVE), Some(Value::Bool(true)))
                || swtor_world::spawners::is_event_content(&name);
            encounters.push((id, refs, active));
        }
    }
    let mut slots: Vec<u64> = encounters
        .iter()
        .flat_map(|(_, r, _)| r.iter().copied())
        .collect();
    slots.sort_unstable();
    slots.dedup();
    catalog.sort_by_bucket(&mut slots);
    let people = |f: &fmt_swtor::gom::fields::Fields| -> Vec<u64> {
        let rows = field(f, SPAWNER_ROWS);
        rows.as_ref()
            .map(swtor_world::catalog::rows)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| swtor_world::catalog::object_field(row, SPAWNED_ID))
            .filter_map(swtor_world::catalog::as_id)
            .filter(|person| *person != 0)
            .collect()
    };
    let starts: HashMap<u64, (bool, Vec<u64>)> = slots
        .into_iter()
        .filter_map(|r| {
            let (_, f) = catalog.fields_and_name_by_id(install, r).ok()?;
            Some((r, (auto(&f), people(&f))))
        })
        .collect();
    for (id, refs, active) in encounters {
        let known: Vec<&(bool, Vec<u64>)> = refs.iter().filter_map(|r| starts.get(r)).collect();
        if known.is_empty() {
            continue;
        }
        let starts = known.iter().any(|(auto, _)| *auto);
        out.insert(id, starts);
        // A slot whose spawner cannot be read leaves the group as it was.
        if starts && !active && known.len() == refs.len() {
            let spawned = known.iter().flat_map(|(_, people)| people.iter().copied());
            waiting.insert(id, refs.iter().copied().chain(spawned).collect());
        }
    }
    (out, waiting)
}

/// What one mission says of a phased record ([`phase_at`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepPhase {
    /// Its current step shows (`true`) or hides (`false`) the record.
    Current(bool),
    /// No current step names it, and the last step the player went through
    /// that did hid it.
    HiddenEarlier,
}

/// What mission `m` says of `record` with the player at `progress`:
/// the current step's flag when it names the record, else
/// [`StepPhase::HiddenEarlier`] when the last step walked that named it hid
/// it (a done mission: the last of all its walked steps), else `None`.
/// `walked` lists the branches the log has done tasks in.
pub fn phase_at(
    m: &Mission,
    record: u64,
    progress: Option<Progress>,
    walked: &[i64],
) -> Option<StepPhase> {
    if let Some(Progress::At(at)) = progress
        && let Some(shown) = m.step(at).and_then(|s| step_flag(s, record))
    {
        return Some(StepPhase::Current(shown));
    }
    (flag_before(m, record, progress, walked) == Some(false)).then_some(StepPhase::HiddenEarlier)
}

/// Whether `step` shows or hides `record`, when it names it.
fn step_flag(step: &MissionStep, record: u64) -> Option<bool> {
    let mut phases = step.phases.iter();
    phases.find(|(id, _)| *id == record).map(|p| p.1)
}

/// What the last step that named `record` said of it, among the steps of
/// mission `m` that the player has left behind.
fn flag_before(
    m: &Mission,
    record: u64,
    progress: Option<Progress>,
    walked: &[i64],
) -> Option<bool> {
    let path = walked_steps(m, progress?, walked)?;
    let before = match progress? {
        Progress::At(_) => &path[..path.len().saturating_sub(1)],
        Progress::Done => &path[..],
    };
    before.iter().rev().find_map(|s| step_flag(s, record))
}

/// The steps the player has been through in mission `m`, in order, the
/// current one last. Held: the branches walked to the current step, back
/// to branch 1, each the one whose step leads into the next (a branch the
/// log has done tasks in first; Judge and Executioner's second judgement
/// follows the first's). Done: branch 1 and every branch walked.
fn walked_steps<'a>(
    m: &'a Mission,
    progress: Progress,
    walked: &[i64],
) -> Option<Vec<&'a MissionStep>> {
    match progress {
        Progress::At(at) => {
            let here = m.step(at)?;
            let mut chain = vec![here.branch];
            while let Some(&last) = chain.last()
                && last != 1
                && chain.len() < 16
            {
                let into = |s: &&MissionStep| s.next_branches.contains(&last);
                let from = m
                    .steps
                    .iter()
                    .filter(into)
                    .map(|s| s.branch)
                    .filter(|b| !chain.contains(b))
                    .min_by_key(|b| (!walked.contains(b), *b == 1));
                match from {
                    Some(b) => chain.push(b),
                    None => {
                        chain.push(1);
                        break;
                    }
                }
            }
            chain.reverse();
            let mut path: Vec<&MissionStep> = vec![];
            for pair in chain.windows(2) {
                for s in m.steps.iter().filter(|s| s.branch == pair[0]) {
                    path.push(s);
                    if s.next_branches.contains(&pair[1]) {
                        break;
                    }
                }
            }
            for s in m.steps.iter().filter(|s| s.branch == here.branch) {
                path.push(s);
                if s.number == at {
                    break;
                }
            }
            Some(path)
        }
        Progress::Done => Some(
            m.steps
                .iter()
                .filter(|s| s.branch == 1 || walked.contains(&s.branch))
                .collect(),
        ),
    }
}

/// The `str.qst` table, keyed both ways a string id can arrive: exactly,
/// and by the page its high half names (a reference may carry a variant
/// the table does not).
#[derive(Default)]
struct Table {
    exact: HashMap<u64, String>,
    page: HashMap<u32, String>,
}

impl Table {
    fn get(&self, id: u64) -> Option<String> {
        self.exact
            .get(&id)
            .or_else(|| self.page.get(&((id >> 32) as u32)))
            .cloned()
    }
}

fn string_table(install: &tor_vfs::Install, lang: &str) -> Table {
    let mut table = Table::default();
    let path = stb::path(lang, "qst");
    let Some(Ok(bytes)) = install.read(&path) else {
        return table;
    };
    let Ok(entries) = stb::read(&bytes) else {
        return table;
    };
    for entry in entries {
        table
            .page
            .entry((entry.id >> 32) as u32)
            .or_insert_with(|| entry.text.to_string());
        table.exact.insert(entry.id, entry.text.to_string());
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::qst::task_key;

    #[test]
    fn a_fork_and_a_peaceful_choice_route_by_the_branch_data() {
        // Dark Temptations' shape: 1 forks to 5 or 6; 5 is quiet; 6 fights
        // and then speaks; both lead to 12.
        let step = |branch: i64, number: i64, kills: bool, next: &[i64]| MissionStep {
            branch,
            number,
            tasks: vec![MissionTask {
                number: 1,
                kills: if kills { vec![0xaa] } else { vec![] },
                count: 1,
                ..Default::default()
            }],
            next_branches: next.to_vec(),
            ..Default::default()
        };
        let m = Mission {
            id: 0xe000_a9cb_998f_eba9,
            steps: vec![
                step(1, 6, false, &[5, 6]),
                step(5, 5001, false, &[]),
                step(5, 5002, false, &[12]),
                step(6, 6001, false, &[]),
                step(6, 6002, true, &[]),
                step(6, 6003, false, &[12]),
                step(12, 12001, false, &[]),
            ],
            variables: vec![
                (
                    0xa9cb_998f_eba9_00ce,
                    "cnv_dealt_peacefully_pilgrims".into(),
                ),
                (0xa9cb_998f_eba9_026a, "cnv_chose_to_fight_pilgrims".into()),
                (
                    0xa9cb_998f_eba9_00b0,
                    "qm_force_flesh_raiders_killed".into(),
                ),
            ],
            ..Default::default()
        };
        assert_eq!(
            m.next_step(6),
            Some(5001),
            "no choice: the first branch listed"
        );
        assert_eq!(
            m.next_step_with(6, Some(true), false),
            Some(6001),
            "a fight: the fighting branch"
        );
        assert_eq!(m.next_step_with(6, Some(false), false), Some(5001));
        assert_eq!(
            m.next_step(5002),
            Some(12001),
            "a branch's end leads to its merge"
        );
        // "Go in peace" at 6001 skips the fight and its aftermath.
        assert_eq!(m.next_step_with(6001, Some(false), true), Some(12001));
        // Not finished by that choice: the branch goes on as written.
        assert_eq!(m.next_step_with(6001, Some(false), false), Some(6002));
        assert_eq!(m.next_step_with(6001, Some(true), true), Some(6002));
        assert_eq!(intent_of("cnv_chose_to_fight_pilgrims"), Some(true));
        assert_eq!(intent_of("cnv_dealt_peacefully_pilgrims"), Some(false));
        assert_eq!(intent_of("cnv_called_upon_dark_side"), None);
        // Only set conversation choices count, not the quest's kill counter.
        let mut log = Log::default();
        log.set_variable(m.id, 0xa9cb_998f_eba9_00b0, 1);
        assert_eq!(m.choice_intent(&log), None);
        log.set_variable(m.id, 0xa9cb_998f_eba9_00ce, 1);
        assert_eq!(m.choice_intent(&log), Some(false));
    }

    #[allow(clippy::type_complexity)]
    fn mission(id: u64, name: &str, steps: &[(i64, &[(i64, i64, &[u64])])]) -> Mission {
        Mission {
            id,
            name: name.into(),
            title: Some(name.to_uppercase()),
            steps: steps
                .iter()
                .map(|(number, tasks)| MissionStep {
                    branch: 1,
                    number: *number,
                    tasks: tasks
                        .iter()
                        .map(|(task, count, kills)| MissionTask {
                            number: *task,
                            key: task_key(1, *number, *task),
                            count: *count,
                            kills: kills.to_vec(),
                            ..Default::default()
                        })
                        .collect(),
                    journal_text: None,
                    phases: Vec::new(),
                    next_branches: Vec::new(),
                    done_sets: Vec::new(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn catalog_with(missions: Vec<Mission>) -> Missions {
        let mut out = Missions {
            missions,
            ..Default::default()
        };
        for (index, mission) in out.missions.iter().enumerate() {
            out.by_id.insert(mission.id, index);
            out.by_name.insert(mission.name.clone(), index);
            out.by_name_lower
                .insert(mission.name.to_ascii_lowercase(), index);
            for step in &mission.steps {
                for task in &step.tasks {
                    let objective = Objective {
                        mission: index,
                        step: step.number,
                        key: task.key,
                        count: task.count,
                    };
                    for record in &task.kills {
                        if task.item.is_some() {
                            out.drops_by_id.entry(*record).or_default().push(objective);
                        } else {
                            out.kills_by_id.entry(*record).or_default().push(objective);
                        }
                    }
                }
            }
        }
        out
    }

    const Q: u64 = 0xe000_0000_0000_00aa;
    const K: u64 = 0xe000_0000_0000_0011;

    /// High-Tech Savages' shape: step 1 asks for the warmaster's key (an
    /// item task whose record is the warmaster), step 2 is a talk, and step
    /// 3, the last, takes the key back.
    fn key_mission() -> Missions {
        const KEY: u64 = 0xe000_6576_ff76_6533;
        const VAR: u64 = 0x941a_e7d5_c4d8_00b9;
        let mut m = mission(
            Q,
            "qst.hts",
            &[
                (1, &[(1, 1, &[K])]),
                (2, &[(1, 1, &[])]),
                (3, &[(1, 1, &[])]),
            ],
        );
        m.items = vec![qst::QuestItem {
            variable: VAR,
            item: KEY,
            max: 1,
        }];
        m.steps[0].tasks[0].item = Some(KEY);
        m.steps[0].tasks[0].variable = Some(VAR);
        m.steps[2].items_taken = vec![VAR];
        catalog_with(vec![m])
    }

    #[test]
    fn an_item_task_s_record_drops_its_item_instead_of_ticking_on_death() {
        const KEY: u64 = 0xe000_6576_ff76_6533;
        let missions = key_mission();
        let mut log = Log::default();
        assert!(
            missions.loot_for_id(&log, K).is_empty(),
            "not on the mission"
        );
        log.take(Q);
        assert!(
            missions.record_kill_by_id(&mut log, K).is_empty(),
            "the kill ticks nothing"
        );
        assert_eq!(log.step(Q), Some(1));
        assert_eq!(
            missions.loot_for_id(&log, K),
            [Drop {
                mission: 0,
                item: KEY
            }]
        );
        assert!(
            missions.loot_for_id(&log, 0x99).is_empty(),
            "another record holds nothing"
        );
        // Taking the key does the task and moves the mission on.
        let changes = missions.record_loot(&mut log, 0, KEY);
        assert!(matches!(
            changes[0],
            Change::Tick {
                count: 1,
                needed: 1,
                ..
            }
        ));
        assert!(changes.contains(&Change::Advanced {
            mission: 0,
            from: 1,
            to: 2
        }));
        assert_eq!(
            missions.held_items(&log),
            [HeldItem {
                mission: 0,
                item: KEY,
                count: 1
            }]
        );
        // No second key drops once the step has passed.
        assert!(missions.loot_for_id(&log, K).is_empty());
    }

    #[test]
    fn a_destroyed_mission_item_drops_again_while_its_step_is_current() {
        const KEY: u64 = 0xe000_6576_ff76_6533;
        let missions = key_mission();
        let mut log = Log::default();
        log.take(Q);
        log.set_variable(Q, 0x941a_e7d5_c4d8_00b9, 1);
        assert!(missions.loot_for_id(&log, K).is_empty(), "held");
        assert!(missions.destroy_item(&mut log, 0, KEY));
        assert!(missions.held_items(&log).is_empty());
        assert_eq!(missions.loot_for_id(&log, K).len(), 1, "drops again");
        assert!(!missions.destroy_item(&mut log, 0, KEY), "none left");
        assert!(!missions.destroy_item(&mut log, 0, 0x1234), "not its item");
    }

    #[test]
    fn a_mission_item_drops_only_until_the_task_s_count_is_held() {
        const KEY: u64 = 0xe000_6576_ff76_6533;
        let missions = key_mission();
        let mut log = Log::default();
        log.take(Q);
        log.set_variable(Q, 0x941a_e7d5_c4d8_00b9, 1);
        assert!(missions.loot_for_id(&log, K).is_empty(), "already held");
        // Held before the step asked for it, the next tick finishes it.
        let changes = missions.record_loot(&mut log, 0, KEY);
        assert!(changes.contains(&Change::Advanced {
            mission: 0,
            from: 1,
            to: 2
        }));
        assert_eq!(missions.held_items(&log)[0].count, 1, "capped at its most");
    }

    #[test]
    fn the_step_that_takes_a_mission_item_back_empties_the_tab() {
        const KEY: u64 = 0xe000_6576_ff76_6533;
        let missions = key_mission();
        let mut log = Log::default();
        log.take(Q);
        missions.record_loot(&mut log, 0, KEY);
        assert_eq!(missions.held_items(&log).len(), 1);
        log.add_task(Q, task_key(1, 2, 1), 1);
        let changes = missions.advance(&mut log, 0);
        assert!(changes.contains(&Change::Advanced {
            mission: 0,
            from: 2,
            to: 3
        }));
        assert!(missions.held_items(&log).is_empty(), "step 3 takes the key");
    }

    #[test]
    fn a_finished_mission_s_items_leave_with_it() {
        const KEY: u64 = 0xe000_6576_ff76_6533;
        let mut missions = key_mission();
        missions.missions[0].steps[2].items_taken.clear();
        let mut log = Log::default();
        log.take(Q);
        missions.record_loot(&mut log, 0, KEY);
        log.set_step(Q, 3);
        log.add_task(Q, task_key(1, 3, 1), 1);
        assert!(
            missions
                .advance(&mut log, 0)
                .contains(&Change::Completed { mission: 0 })
        );
        assert!(missions.held_items(&log).is_empty());
        assert_eq!(log.variable(Q, 0x941a_e7d5_c4d8_00b9), Some(0));
    }

    #[test]
    fn a_death_the_player_did_not_cause_fails_the_step_and_counts_nothing() {
        const ALLY: u64 = 9_001;
        const FOE: u64 = 9_002;
        let mut all = catalog_with(vec![
            mission(
                1,
                "qst.test.guard",
                &[(1, &[(1, 1, &[FOE])]), (2, &[(1, 1, &[FOE])])],
            ),
            mission(2, "qst.test.hunt", &[(1, &[(1, 2, &[ALLY])])]),
        ]);
        let step = StepExtras {
            fail_objects: vec![ALLY],
            ..Default::default()
        };
        let extras = QuestExtras {
            steps: HashMap::from([(1, step)]),
            ..Default::default()
        };
        all.set_extras(1, extras);
        all.index_failures(&HashMap::from([(ALLY, "npc.test.ally".to_string())]));
        let mut log = Log::default();
        log.take(1);
        log.take(2);
        let before = log.clone();
        assert!(!all.fail_for_death(&mut log, "npc.test.other"));
        assert_eq!(log, before);
        // A spawner's variant counts as its record.
        assert!(all.fail_for_death(&mut log, "npc.test.ally_2"));
        assert_eq!(log.progress(1), None);
        assert_eq!(log.tasks_of(2).count(), 0, "it is no kill");
        // Another step of the mission does not name the ally.
        log.take(1);
        log.set_step(1, 2);
        assert!(!all.fail_for_death(&mut log, "npc.test.ally"));
        assert_eq!(log.step(1), Some(2));
    }

    #[test]
    fn a_kill_ticks_the_task_only_while_the_mission_is_at_its_step() {
        let missions = catalog_with(vec![mission(Q, "qst.test", &[(1, &[(1, 2, &[K])])])]);
        let mut log = Log::default();
        assert!(
            missions.record_kill_by_id(&mut log, K).is_empty(),
            "not held"
        );
        log.take(Q);
        let changes = missions.record_kill_by_id(&mut log, K);
        assert_eq!(
            changes,
            [Change::Tick {
                mission: 0,
                step: 1,
                key: task_key(1, 1, 1),
                count: 1,
                needed: 2
            }]
        );
        assert_eq!(log.step(Q), Some(1));
        let changes = missions.record_kill_by_id(&mut log, K);
        assert_eq!(
            changes.last(),
            Some(&Change::Completed { mission: 0 }),
            "the last step done finishes the mission"
        );
        assert_eq!(log.progress(Q), Some(sim::quests::Progress::Done));
        assert!(missions.record_kill_by_id(&mut log, K).is_empty(), "done");
    }

    #[test]
    fn map_targets_read_as_the_quest_stores_them() {
        assert_eq!(
            MapTarget::parse("mpn.location.korriban.world.klorslug_infestation.egg_chamber"),
            Some(MapTarget::Note(
                "mpn.location.korriban.world.klorslug_infestation.egg_chamber".into()
            ))
        );
        assert_eq!(
            MapTarget::parse("spn.a.overseer_tremel;npc.b.overseer_tremel;291327631687680"),
            Some(MapTarget::Spawner {
                spawner: "spn.a.overseer_tremel".into(),
                record: "npc.b.overseer_tremel".into()
            })
        );
        assert_eq!(
            MapTarget::parse("a:enc.location.tython.callef"),
            Some(MapTarget::Encounter("enc.location.tython.callef".into()))
        );
        assert_eq!(MapTarget::parse("something else"), None);
    }

    #[test]
    fn a_script_setting_a_task_s_hook_does_the_task() {
        let mut m = mission(Q, "qst.test", &[(1, &[(1, 1, &[])]), (2, &[(1, 1, &[K])])]);
        m.steps[0].tasks[0].hook = Some("hook_go_tremels_office".into());
        let missions = catalog_with(vec![m]);
        let mut log = Log::default();
        log.take(Q);
        assert!(missions.waits_on_hook(&log, "qst.test", "hook_go_tremels_office"));
        assert!(!missions.waits_on_hook(&log, "qst.test", "hook_other"));
        assert!(
            missions
                .record_hook(&mut log, "qst.other", "hook_go_tremels_office")
                .is_empty()
        );
        missions.record_hook(&mut log, "qst.test", "hook_go_tremels_office");
        assert_eq!(log.step(Q), Some(2));
        assert!(missions.hooked_tasks(&log).is_empty());
    }

    /// Names `record` in the tasks (step, task) of the only mission.
    fn named_in(missions: &mut Missions, record: &str, tasks: &[(i64, i64)]) {
        for &(step, number) in tasks {
            let key = task_key(1, step, number);
            let count = missions.missions[0]
                .tasks_at(step)
                .iter()
                .find(|t| t.key == key)
                .unwrap()
                .count;
            missions
                .talks_by_name
                .entry(record.into())
                .or_default()
                .push(Objective {
                    mission: 0,
                    step,
                    key,
                    count,
                });
        }
    }

    /// Makeb's uprising asks for six relics. Each relic's script sets the
    /// task's variable, and the task names the relic to use as well.
    #[test]
    fn a_relic_counts_once_for_its_script_and_its_use() {
        const RELIC: &str = "plc.test.relic";
        let mut m = mission(Q, "qst.test", &[(2, &[(1, 6, &[])]), (3, &[(1, 1, &[])])]);
        m.steps[0].tasks[0].hook = Some("hook_find_relic".into());
        let mut missions = catalog_with(vec![m]);
        // The Voss shrine is named again by the step its script leads to.
        named_in(&mut missions, RELIC, &[(2, 1), (3, 1)]);
        let mut log = Log::default();
        log.take(Q);
        log.set_step(Q, 2);
        for found in 1..=6 {
            let before = log.clone();
            missions.record_hook(&mut log, "qst.test", "hook_find_relic");
            let again = missions.record_use(&mut log, &before, RELIC, false);
            assert!(again.is_empty(), "{again:?}");
            if found < 6 {
                assert_eq!(log.step(Q), Some(2));
                assert_eq!(log.task_count(Q, task_key(1, 2, 1)), found);
            }
        }
        assert_eq!(log.step(Q), Some(3));
        // The next use is one of its own.
        let before = log.clone();
        let changes = missions.record_use(&mut log, &before, RELIC, false);
        assert!(!changes.is_empty());
    }

    /// The antennas on Alderaan: a script counts for the task the player
    /// sees, and the use for a hidden task of that one console.
    #[test]
    fn a_use_still_counts_for_a_task_its_script_did_not_do() {
        let tasks: &[(i64, i64, &[u64])] = &[(1, 2, &[]), (2, 1, &[]), (3, 1, &[])];
        let mut m = mission(Q, "qst.test", &[(2, tasks), (3, &[(1, 1, &[])])]);
        m.steps[0].tasks[0].hook = Some("hook_aligned_antenna".into());
        let mut missions = catalog_with(vec![m]);
        named_in(&mut missions, "plc.test.dish_1", &[(2, 2)]);
        named_in(&mut missions, "plc.test.dish_2", &[(2, 3)]);
        let mut log = Log::default();
        log.take(Q);
        log.set_step(Q, 2);
        for (dish, step) in [("plc.test.dish_1", 2), ("plc.test.dish_2", 3)] {
            let before = log.clone();
            missions.record_hook(&mut log, "qst.test", "hook_aligned_antenna");
            missions.record_use(&mut log, &before, dish, false);
            assert_eq!(log.step(Q), Some(step));
        }
    }

    /// The engineers' console on the Esseles is named by the step that sends
    /// the player to it and by the next one, which waits for what the player
    /// tells the engineers. Starting the talk does the first. Only the answer
    /// does the second.
    #[test]
    fn the_engineers_console_leaves_the_choice_to_the_talk() {
        const CONSOLE: &str = "plc.test.comm_console";
        const SAVE_THEM: i64 = 0x49c5;
        let steps: &[(i64, &[(i64, i64, &[u64])])] = &[
            (8, &[(1, 1, &[])]),
            (9, &[(1, 1, &[])]),
            (10, &[(1, 1, &[])]),
        ];
        let mut m = mission(Q, "qst.test", steps);
        m.steps[1].tasks[0].state = Some(SAVE_THEM);
        let mut missions = catalog_with(vec![m]);
        named_in(&mut missions, CONSOLE, &[(8, 1), (9, 1)]);
        let mut log = Log::default();
        log.take(Q);
        log.set_step(Q, 8);
        let before = log.clone();
        missions.record_greeting(&mut log, CONSOLE);
        assert_eq!(log.step(Q), Some(9));

        // A talk that ends with no answer leaves the step open.
        let mut unanswered = log.clone();
        missions.record_use(&mut unanswered, &before, CONSOLE, false);
        assert_eq!(unanswered.step(Q), Some(9));

        missions.record_node_hook(&mut log, Q, SAVE_THEM, 1);
        assert_eq!(log.step(Q), Some(10));
        missions.record_use(&mut log, &before, CONSOLE, false);
        assert_eq!(log.step(Q), Some(10));
        assert_eq!(log.task_count(Q, task_key(1, 10, 1)), 0);
    }

    #[test]
    fn a_conversation_hook_credits_the_task_on_it() {
        // The Path of a Jedi step 4: each hologram's talk credits the
        // statue used (by its hook) and the master's hidden task.
        let mut m = mission(
            Q,
            "qst.test",
            &[
                (4, &[(1, 1, &[]), (2, 1, &[]), (5, 1, &[])]),
                (5, &[(1, 1, &[])]),
            ],
        );
        for (t, hook) in m.steps[0].tasks.iter_mut().zip([0x41, 0x42, 0x45]) {
            t.state = Some(hook);
        }
        m.steps[0].tasks[1].done_sets = vec![(Q << 16) | 0x28b];
        m.steps[0].done_sets = vec![(Q << 16) | 0x271];
        let missions = catalog_with(vec![m]);
        let mut log = Log::default();
        log.take(Q);
        log.set_step(Q, 4);
        // A hook of no open task, or of another mission, does nothing.
        assert!(missions.record_node_hook(&mut log, Q, 0x99, 1).is_empty());
        assert!(missions.record_node_hook(&mut log, K, 0x42, 1).is_empty());
        missions.record_node_hook(&mut log, Q, 0x42, 1);
        assert_eq!(log.task_count(Q, task_key(1, 4, 2)), 1);
        // The task done set its variable; the step isn't done yet.
        assert_eq!(log.variable(Q, (Q << 16) | 0x28b), Some(1));
        assert_eq!(log.variable(Q, (Q << 16) | 0x271), None);
        // Again: done tasks count no further.
        assert!(missions.record_node_hook(&mut log, Q, 0x42, 1).is_empty());
        missions.record_node_hook(&mut log, Q, 0x41, 1);
        let changes = missions.record_node_hook(&mut log, Q, 0x45, 1);
        assert!(matches!(
            changes.last(),
            Some(Change::Advanced { from: 4, to: 5, .. })
        ));
        assert_eq!(log.variable(Q, (Q << 16) | 0x271), Some(1));
    }

    #[test]
    fn a_log_saved_without_done_variables_is_mended() {
        let mut m = mission(
            Q,
            "qst.test",
            &[(3, &[(1, 1, &[])]), (4, &[(1, 1, &[]), (2, 1, &[])])],
        );
        m.steps[0].done_sets = vec![(Q << 16) | 0x271];
        m.steps[1].tasks[0].done_sets = vec![(Q << 16) | 0x28a];
        m.steps[1].tasks[1].done_sets = vec![(Q << 16) | 0x28b];
        let missions = catalog_with(vec![m]);
        let mut log = Log::default();
        log.take(Q);
        log.set_step(Q, 4);
        log.add_task(Q, task_key(1, 4, 1), 1);
        missions.mend_done_variables(&mut log);
        assert_eq!(
            log.variable(Q, (Q << 16) | 0x271),
            Some(1),
            "the step passed"
        );
        assert_eq!(log.variable(Q, (Q << 16) | 0x28a), Some(1), "the task done");
        assert_eq!(log.variable(Q, (Q << 16) | 0x28b), None, "the task open");
    }

    #[test]
    fn a_done_task_counts_no_further() {
        // K'lor'slug Infestation: six kills and the explosives on one step;
        // kills past six leave the count at six.
        let other = 0xe000_0000_0000_0022;
        let missions = catalog_with(vec![mission(
            Q,
            "qst.test",
            &[
                (1, &[(1, 2, &[K]), (2, 1, &[other])]),
                (2, &[(1, 1, &[other])]),
            ],
        )]);
        let mut log = Log::default();
        log.take(Q);
        missions.record_kill_by_id(&mut log, K);
        missions.record_kill_by_id(&mut log, K);
        assert!(missions.record_kill_by_id(&mut log, K).is_empty());
        assert_eq!(log.task_count(Q, task_key(1, 1, 1)), 2);
        assert_eq!(log.step(Q), Some(1), "the explosives are still to do");
        missions.record_kill_by_id(&mut log, other);
        assert_eq!(log.step(Q), Some(2));
    }

    #[test]
    fn tasks_sharing_a_state_are_all_needed() {
        // Dark Temptations' ambush: Defeat Scout Chief Moorint, Saylew and
        // Eseni all carry one state value, and all three must fall.
        let other = 0xe000_0000_0000_0022;
        let third = 0xe000_0000_0000_0033;
        let mut m = mission(
            Q,
            "qst.test",
            &[
                (1, &[(1, 1, &[K]), (2, 1, &[other])]),
                (2, &[(1, 1, &[third])]),
            ],
        );
        for t in &mut m.steps[0].tasks {
            t.state = Some(7);
        }
        let missions = catalog_with(vec![m]);
        let mut log = Log::default();
        log.take(Q);
        let changes = missions.record_kill_by_id(&mut log, other);
        assert!(
            !changes.iter().any(|c| matches!(c, Change::Advanced { .. })),
            "one of two is not the step"
        );
        let changes = missions.record_kill_by_id(&mut log, K);
        assert!(changes.contains(&Change::Advanced {
            mission: 0,
            from: 1,
            to: 2
        }));
    }

    #[test]
    fn a_spawner_variant_counts_as_its_record() {
        assert_eq!(
            strip_variant("npc.tython.flesh_raider_wanderer"),
            Some("npc.tython.flesh_raider")
        );
        assert_eq!(
            strip_variant("npc.tython.flesh_raider_02"),
            Some("npc.tython.flesh_raider")
        );
        assert_eq!(strip_variant("npc.tython.flesh_raider"), None);
        assert_eq!(
            strip_variant("npc.tython.patrol"),
            None,
            "a leaf is never emptied"
        );
    }

    #[test]
    fn steps_of_other_branches_get_their_own_numbers() {
        assert_eq!(step_number(1, 2), 2, "the first branch keeps its numbers");
        assert_eq!(step_number(3, 2), 3002);
        assert_ne!(step_number(2, 1), step_number(3, 1));
    }

    #[test]
    fn a_step_advances_only_when_all_of_its_tasks_are_done() {
        let other = 0xe000_0000_0000_0022;
        let third = 0xe000_0000_0000_0033;
        let missions = catalog_with(vec![mission(
            Q,
            "qst.test",
            &[
                (1, &[(1, 1, &[K]), (2, 1, &[other])]),
                (2, &[(1, 1, &[third])]),
            ],
        )]);
        let mut log = Log::default();
        log.take(Q);
        assert_eq!(
            missions.record_kill_by_id(&mut log, K),
            [Change::Tick {
                mission: 0,
                step: 1,
                key: task_key(1, 1, 1),
                count: 1,
                needed: 1
            }]
        );
        assert_eq!(log.step(Q), Some(1), "the second task is still open");
        let changes = missions.record_kill_by_id(&mut log, other);
        assert!(changes.contains(&Change::Advanced {
            mission: 0,
            from: 1,
            to: 2
        }));
        assert_eq!(log.step(Q), Some(2));
        assert_eq!(
            missions.record_kill_by_id(&mut log, K),
            [],
            "step 1's tasks no longer tick"
        );
        assert_eq!(
            missions.record_kill_by_id(&mut log, other),
            [],
            "the record that finished step 1 does not tick step 2 in the same event"
        );
        assert_eq!(
            missions.record_kill_by_id(&mut log, third),
            [
                Change::Tick {
                    mission: 0,
                    step: 2,
                    key: task_key(1, 2, 1),
                    count: 1,
                    needed: 1
                },
                Change::Completed { mission: 0 }
            ]
        );
    }

    #[test]
    fn a_record_name_finds_its_objectives() {
        let missions = catalog_with(vec![mission(Q, "qst.test", &[(1, &[(1, 1, &[K])])])]);
        assert_eq!(missions.kills_by_id(K).len(), 1);
        assert!(missions.kills("npc.test.guard").is_empty());
        assert!(missions.kills_by_id(0).is_empty());
    }

    #[test]
    fn a_mission_is_found_by_id_name_suffix_or_title() {
        let missions = catalog_with(vec![mission(Q, "qst.location.test.joyride", &[])]);
        assert_eq!(
            missions.find("e0000000000000aa").map(|m| m.name.clone()),
            Some("qst.location.test.joyride".into())
        );
        assert_eq!(
            missions.find("qst.location.test.joyride").map(|m| m.id),
            Some(Q)
        );
        assert_eq!(missions.find("joyride").map(|m| m.id), Some(Q));
        assert_eq!(
            missions.find("QST.LOCATION.TEST.JOYRIDE").map(|m| m.id),
            Some(Q)
        );
        assert!(missions.search("joy").len() == 1);
        assert!(missions.find("nothing").is_none());
    }

    #[test]
    fn a_show_lasts_its_step_and_a_hide_holds() {
        // Landing Party: Corso Riggs's no-conversation spawner is shown at
        // step 4 only; step 5 shows the one the player speaks to and leaves
        // the first out, so it is gone. Attack of the Flesh Raiders: the
        // captured Benor is hidden at step 8 and not named at 11: he stays
        // hidden, also once the mission is done. A later branch's step
        // decides on its own (Judge and Executioner's 4001 shows the caged
        // Solentz the first judgement's 2002 hid).
        let (nc, battle, benor, solentz) = (1u64, 2u64, 3u64, 4u64);
        let step =
            |branch: i64, number: i64, phases: Vec<(u64, bool)>, next: Vec<i64>| MissionStep {
                branch,
                number,
                phases,
                next_branches: next,
                ..Default::default()
            };
        let m = Mission {
            id: 9,
            steps: vec![
                step(1, 3, vec![(benor, true)], vec![]),
                step(1, 4, vec![(nc, true)], vec![]),
                step(1, 5, vec![(battle, true)], vec![]),
                step(1, 8, vec![(benor, false)], vec![]),
                step(1, 11, vec![], vec![2, 4]),
                step(2, 2002, vec![(solentz, false)], vec![]),
                step(2, 2003, vec![], vec![4]),
                step(4, 4001, vec![(solentz, true)], vec![]),
                step(4, 4002, vec![], vec![]),
            ],
            ..Default::default()
        };
        let at = |s| Some(Progress::At(s));
        let (shown, hidden) = (
            Some(StepPhase::Current(true)),
            Some(StepPhase::Current(false)),
        );
        let earlier = Some(StepPhase::HiddenEarlier);
        assert_eq!(phase_at(&m, nc, at(4), &[]), shown);
        assert_eq!(
            phase_at(&m, nc, at(5), &[]),
            None,
            "a show ends: its default"
        );
        assert_eq!(phase_at(&m, battle, at(5), &[]), shown);
        assert_eq!(phase_at(&m, benor, at(5), &[]), None);
        assert_eq!(phase_at(&m, benor, at(8), &[]), hidden);
        assert_eq!(phase_at(&m, benor, at(11), &[]), earlier);
        assert_eq!(phase_at(&m, benor, Some(Progress::Done), &[]), earlier);
        assert_eq!(
            phase_at(&m, battle, Some(Progress::Done), &[]),
            None,
            "done"
        );
        assert_eq!(phase_at(&m, battle, None, &[]), None, "not taken");
        assert_eq!(phase_at(&m, solentz, at(2003), &[1, 2]), earlier);
        assert_eq!(phase_at(&m, solentz, at(4001), &[1, 2]), shown);
        assert_eq!(
            phase_at(&m, solentz, at(4002), &[1, 2]),
            None,
            "shown last: default"
        );
        assert_eq!(phase_at(&m, solentz, at(4002), &[1]), None, "from branch 1");
    }

    /// The data names Ironfist's encounter on two steps and never names the one
    /// that holds Ironfist's two men, so they must follow Ironfist.
    #[test]
    fn ironfist_s_men_come_and_go_with_ironfist() {
        let [(men, ironfist)] = PHASED_WITH else {
            panic!("one pair is known");
        };
        let step = |number: i64, phases: Vec<(u64, bool)>| MissionStep {
            branch: 4,
            number,
            phases,
            ..Default::default()
        };
        let mut missions = Missions::from_list(vec![Mission {
            id: 10,
            name: "qst.bridge".into(),
            steps: vec![
                step(4002, vec![]),
                step(4003, vec![(1, true)]),
                step(4004, vec![(1, true)]),
                step(4005, vec![]),
            ],
            ..Default::default()
        }]);
        missions.index_phases(&[(1, ironfist)]);
        let mut log = Log::default();
        assert_eq!(missions.phase(men, &log), Some(false), "not taken");
        log.take(10);
        for (at, shown) in [(4002, false), (4003, true), (4004, true), (4005, false)] {
            log.set_step(10, at);
            assert_eq!(missions.phase(men, &log), Some(shown), "step {at}");
            assert_eq!(missions.phase(ironfist, &log), Some(shown), "step {at}");
        }
        // The men Ironfist calls for later wait for a script instead.
        assert_eq!(missions.phase(&format!("{ironfist}_wave1"), &log), None);
    }

    /// The guards at a gate have an encounter that is not active. The main
    /// mission shows them at step 2 and asks for them at step 4 without naming
    /// them. A bonus mission counts them.
    #[test]
    fn an_encounter_that_is_not_active_waits_for_a_mission() {
        const GUARDS: &str = "enc.test.gate_guards";
        const GUARD: u64 = 5;
        let step = |number: i64, phases: Vec<(u64, bool)>, kills: Vec<u64>| MissionStep {
            branch: 1,
            number,
            phases,
            tasks: vec![MissionTask {
                number: 1,
                key: qst::task_key(1, number, 1),
                count: 2,
                kills,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mission = |id: u64, name: &str, steps| Mission {
            id,
            name: name.into(),
            steps,
            ..Default::default()
        };
        let mut missions = Missions::from_list(vec![
            mission(
                10,
                "qst.gate",
                vec![
                    step(1, vec![], vec![]),
                    step(2, vec![(1, true)], vec![]),
                    step(3, vec![], vec![]),
                    step(4, vec![], vec![GUARD]),
                    step(5, vec![], vec![]),
                ],
            ),
            mission(
                11,
                "qst.gate_bonus",
                vec![step(1, vec![], vec![GUARD]), step(2, vec![], vec![])],
            ),
        ]);
        missions.index_phases(&[(1, GUARDS)]);
        missions.set_waiting_groups([(1, vec![4, GUARD])]);
        let mut log = Log::default();
        assert_eq!(missions.phase(GUARDS, &log), Some(false), "not taken");
        log.take(10);
        for (number, shown) in [(1, false), (2, true), (3, false), (4, true), (5, false)] {
            log.set_step(10, number);
            assert_eq!(missions.phase(GUARDS, &log), Some(shown), "step {number}");
        }
        // The bonus mission keeps them there while it asks for them. The main
        // mission has shown them and moved on, so they are not back later.
        log.take(11);
        assert_eq!(missions.phase(GUARDS, &log), Some(true), "bonus held");
        log.add_task(11, qst::task_key(1, 1, 1), 2);
        log.set_step(11, 2);
        assert_eq!(missions.phase(GUARDS, &log), Some(false), "bonus moved on");
        log.finish(11);
        assert_eq!(missions.phase(GUARDS, &log), Some(false), "bonus done");
        // Nobody disappears when the bonus ends before the main mission has
        // come to them.
        log.set_step(10, 1);
        assert_eq!(missions.phase(GUARDS, &log), Some(true), "main not there");
    }

    #[test]
    fn a_record_no_step_holds_is_in_its_own_default_state() {
        // Overseer Tremel's spots: the intro one starts by itself (shown at
        // steps 1-2, hidden at 3, shown again at 4); his office one is there
        // only while a step shows it (3, then 8); a judging one another
        // mission shows; one talking that starts by itself and step 6 hides.
        let (intro, office, judge, talking) = (1u64, 2u64, 3u64, 4u64);
        let step = |number: i64, phases: Vec<(u64, bool)>| MissionStep {
            branch: 1,
            number,
            phases,
            tasks: vec![MissionTask {
                count: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        let arm = Mission {
            id: 10,
            name: "qst.arm".into(),
            steps: vec![
                step(1, vec![(intro, true)]),
                step(2, vec![(intro, true)]),
                step(3, vec![(intro, false), (office, true)]),
                step(4, vec![(intro, true)]),
                step(5, vec![]),
                step(6, vec![(intro, false), (talking, false)]),
                step(8, vec![(office, true), (talking, false)]),
            ],
            ..Default::default()
        };
        let beast = Mission {
            id: 11,
            name: "qst.beast".into(),
            steps: vec![step(1, vec![(judge, true)]), step(2, vec![(judge, false)])],
            ..Default::default()
        };
        let mut missions = Missions::from_list(vec![arm, beast]);
        missions.index_phases(&[
            (intro, "spn.intro"),
            (office, "spn.office"),
            (judge, "spn.judge"),
            (talking, "spn.talking"),
        ]);
        missions.set_phase_defaults([(intro, true), (office, false), (talking, true)]);
        let mut log = Log::default();
        // No mission held: each record as it starts.
        assert_eq!(missions.phase("spn.intro", &log), Some(true));
        assert_eq!(missions.phase("spn.office", &log), Some(false));
        assert_eq!(missions.phase("spn.talking", &log), Some(true));
        assert_eq!(
            missions.phase("spn.judge", &log),
            Some(false),
            "default unknown, shown by a step: hidden"
        );
        assert_eq!(missions.phase("spn.other", &log), None);
        log.take(10);
        log.set_step(10, 3);
        assert_eq!(missions.phase("spn.intro", &log), Some(false));
        assert_eq!(missions.phase("spn.office", &log), Some(true));
        log.set_step(10, 4);
        assert_eq!(missions.phase("spn.intro", &log), Some(true));
        assert_eq!(
            missions.phase("spn.office", &log),
            Some(false),
            "one Tremel"
        );
        log.set_step(10, 5);
        assert_eq!(
            missions.phase("spn.intro", &log),
            Some(true),
            "shown at 4: default"
        );
        log.set_step(10, 6);
        assert_eq!(missions.phase("spn.office", &log), Some(false));
        assert_eq!(missions.phase("spn.talking", &log), Some(false));
        log.set_step(10, 8);
        assert_eq!(missions.phase("spn.office", &log), Some(true));
        assert_eq!(
            missions.phase("spn.intro", &log),
            Some(false),
            "hidden at 6"
        );
        log.finish(10);
        assert_eq!(missions.phase("spn.office", &log), Some(false), "done");
        assert_eq!(
            missions.phase("spn.talking", &log),
            Some(false),
            "hidden at 8"
        );
        assert_eq!(missions.phase("spn.intro", &log), Some(false));
    }

    #[test]
    fn arriving_on_a_task_s_page_does_a_task_with_nothing_to_kill_or_use() {
        const GNARLS: u64 = 0xc661_dfb6_9e26_89bc;
        let task = |step: i64, page: Option<u64>, kills: Vec<u64>| MissionTask {
            number: 1,
            key: task_key(1, step, 1),
            count: 1,
            kills,
            map_page: page,
            text: Some("Take a Speeder to the Gnarls".into()),
            ..Default::default()
        };
        let step = |number: i64, t: MissionTask| MissionStep {
            branch: 1,
            number,
            tasks: vec![t],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![Mission {
            id: 9,
            name: "qst.speeder".into(),
            steps: vec![
                step(3, task(3, Some(GNARLS), vec![])),
                step(4, task(4, Some(GNARLS), vec![0xaa])),
            ],
            ..Default::default()
        }]);
        let mut log = Log::default();
        log.take(9);
        log.set_step(9, 3);
        // Elsewhere: nothing.
        assert!(missions.record_arrival(&mut log, 1).is_empty());
        let changes = missions.record_arrival(&mut log, GNARLS);
        assert!(changes.contains(&Change::Advanced {
            mission: 0,
            from: 3,
            to: 4
        }));
        // Step 4 has foes to defeat: being there is not enough.
        assert!(missions.record_arrival(&mut log, GNARLS).is_empty());
        assert_eq!(log.step(9), Some(4));
        // A task with no line (a conversation's or a script's) is not done
        // by arriving where it points.
        let mut quiet = task(3, Some(GNARLS), vec![]);
        quiet.text = None;
        let missions = Missions::from_list(vec![Mission {
            id: 9,
            steps: vec![step(3, quiet), step(4, task(4, None, vec![0xaa]))],
            ..Default::default()
        }]);
        let mut log = Log::default();
        log.take(9);
        log.set_step(9, 3);
        assert!(missions.record_arrival(&mut log, GNARLS).is_empty());
    }

    #[test]
    fn a_taxi_landing_where_a_task_s_event_says_does_it() {
        let missions = Missions::from_list(vec![Mission {
            id: 9,
            name: "qst.speeder".into(),
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 3,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 3, 1),
                        count: 1,
                        hook: Some("hook_take_a_transport_to_the_gnarls".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 4,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }]);
        let mut log = Log::default();
        log.take(9);
        log.set_step(9, 3);
        assert!(
            missions
                .record_transport(&mut log, "tax.tython.poi_jedi_temple")
                .is_empty()
        );
        missions.record_transport(&mut log, "tax.tython.poi_gnarlsoutpost_to_temple");
        assert_eq!(log.step(9), Some(4));
    }

    #[test]
    fn a_conversation_gated_on_a_speak_to_task_does_it() {
        let speak = |state: i64| MissionStep {
            branch: 1,
            number: 7,
            tasks: vec![MissionTask {
                number: 1,
                key: task_key(1, 7, 1),
                text: Some("Talk to Callef".into()),
                state: Some(state),
                count: 1,
                talks: vec![0xe000_7527],
                ..Default::default()
            }],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![Mission {
            id: 9,
            name: "qst.afr".into(),
            steps: vec![
                speak(77),
                MissionStep {
                    branch: 1,
                    number: 8,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }]);
        let mut log = Log::default();
        log.take(9);
        log.set_step(9, 7);
        assert!(
            missions
                .record_conversation(&mut log, &[(9, vec![5])])
                .is_empty()
        );
        assert!(
            missions
                .record_conversation(&mut log, &[(8, vec![77])])
                .is_empty()
        );
        missions.record_conversation(&mut log, &[(9, vec![77])]);
        assert_eq!(log.step(9), Some(8));
    }

    #[test]
    fn a_kill_target_is_current_only_at_its_step() {
        let mut missions = Missions::from_list(vec![class_mission(5)]);
        missions.kills_by_name.insert(
            "npc.raider".into(),
            vec![Objective {
                mission: 0,
                step: 3,
                key: task_key(1, 3, 1),
                count: 2,
            }],
        );
        let mut log = Log::default();
        log.take(5);
        log.set_step(5, 2);
        assert!(!missions.current_kill_target(&log, "npc.raider"));
        log.set_step(5, 3);
        assert!(missions.current_kill_target(&log, "npc.raider"));
        assert!(!missions.current_kill_target(&log, "npc.other"));
    }

    #[test]
    fn a_taxi_task_naming_its_pad_is_done_by_the_landing() {
        let missions = Missions::from_list(vec![Mission {
            id: 9,
            name: "qst.path".into(),
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 3,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 3, 1),
                        count: 1,
                        talks: vec![77],
                        hook: Some("hook_take_the_transport_to_the_gnarls".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 4,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }]);
        let mut log = Log::default();
        log.take(9);
        log.set_step(9, 3);
        missions.record_transport(&mut log, "tax.tython.poi_gnarlsoutpost_to_temple");
        assert_eq!(log.step(9), Some(4));
    }

    /// The Sith Warrior's "Take a Taxi to the Lower Wilds": both of the
    /// Wilds' terminals have its event's words, and its object names one.
    #[test]
    fn a_taxi_task_goes_to_the_pad_it_names() {
        let mut missions = Missions::from_list(vec![Mission {
            id: 9,
            name: "qst.beast".into(),
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 2,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 2, 1),
                        count: 1,
                        talks: vec![77],
                        hook: Some("hook_take_a_speeder_to_the_korriban_wilds".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 3,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }]);
        missions.talks_by_name.insert(
            "spn.location.korriban.taxi.taxi_wilds_poi01_wilds_taxi_pad_emp".into(),
            vec![Objective {
                mission: 0,
                step: 2,
                key: task_key(1, 2, 1),
                count: 1,
            }],
        );
        let wilds = "tax.korriban.taxi_wilds_poi01_wilds_taxi_pad_emp";
        let research = "tax.korriban.taxi_wilds_poi02_field_research_emp";
        let academy = "tax.korriban.taxi_valley_poi08_sith_academy_emp";
        let mut log = Log::default();
        assert!(!missions.sends_by_transport(&log, wilds));
        log.take(9);
        log.set_step(9, 2);
        assert!(missions.sends_by_transport(&log, wilds));
        assert!(!missions.sends_by_transport(&log, research));
        assert!(!missions.sends_by_transport(&log, academy));
        let pad = "spn.location.korriban.taxi.taxi_wilds_poi01_wilds_taxi_pad_emp";
        assert!(!missions.target_done(&log, pad));
        assert!(missions.record_transport(&mut log, research).is_empty());
        missions.record_transport(&mut log, wilds);
        assert_eq!(log.step(9), Some(3));
        assert!(!missions.sends_by_transport(&log, wilds));
        // Its task is behind the player now, and still is once the mission
        // is done.
        assert!(missions.target_done(&log, pad));
        log.finish(9);
        assert!(missions.target_done(&log, pad));
    }

    /// The same on the installed mission.
    #[test]
    fn the_sith_warrior_s_taxi_task_goes_to_the_lower_wilds() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = PrototypeCatalog::new(&install);
        let missions = Missions::load(&install, &catalog, "en-us");
        let beast = missions
            .find("qst.location.korriban.class.sith_warrior.slaying_the_beast")
            .expect("slaying_the_beast");
        let mut log = Log::default();
        log.take(beast.id);
        log.set_step(beast.id, 2);
        let sent = |t: &str| missions.sends_by_transport(&log, t);
        assert!(sent("tax.korriban.taxi_wilds_poi01_wilds_taxi_pad_emp"));
        assert!(!sent("tax.korriban.taxi_wilds_poi02_field_research_emp"));
    }

    /// Enemy Force on the installed mission: the Ravager Chieftain talks,
    /// then he and his ravagers have to be defeated, and Master Bela Kiwiiks
    /// spoken to on the spot.
    #[test]
    fn talking_to_the_ravager_chieftain_does_not_defeat_him() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = PrototypeCatalog::new(&install);
        let missions = Missions::load(&install, &catalog, "en-us");
        let force = missions
            .find("qst.location.tython.class.jedi_knight.enemy_force")
            .expect("enemy_force");
        let chieftain = "enc.location.tython.class.jedi_knight.enemy_force.flesh_raider_leader";
        let ravagers = format!("{chieftain}_ravagers");
        let mut log = Log::default();
        log.take(force.id);
        log.set_step(force.id, 4);
        assert!(missions.record_talk(&mut log, chieftain).is_empty());
        missions.record_kill(&mut log, &ravagers);
        assert_eq!(log.step(force.id), Some(4));
        missions.record_kill(&mut log, chieftain);
        assert_eq!(log.step(force.id), Some(5));
        // A hangar with fewer groups than its task asks for.
        let party = missions
            .iter()
            .find(|m| {
                m.name.ends_with(".welcome_party") && m.tasks_at(2).iter().any(|t| t.count == 11)
            })
            .expect("welcome_party");
        let group = missions
            .kills_by_name
            .iter()
            .find(|(name, tasks)| {
                name.starts_with("enc.")
                    && tasks
                        .iter()
                        .any(|o| missions.missions[o.mission].id == party.id && o.count == 11)
            })
            .map(|(name, _)| name.clone())
            .expect("the hangar's groups");
        let mut hangar = Log::default();
        hangar.take(party.id);
        hangar.set_step(party.id, 2);
        missions.record_kill(&mut hangar, &group);
        assert!(
            missions
                .record_none_left(&mut hangar, &group, |_| true)
                .is_empty()
        );
        assert_eq!(hangar.step(party.id), Some(2));
        missions.record_none_left(&mut hangar, &group, |_| false);
        assert_ne!(hangar.step(party.id), Some(2));
        // Standing at the shrine is not the talk; her conversation is.
        let task = &force.tasks_at(5)[0];
        let page = task.map_page.expect("page");
        assert!(missions.record_arrival(&mut log, page).is_empty());
        let tested = [(force.id, vec![task.state.expect("state")])];
        missions.record_conversation(&mut log, &tested);
        assert_eq!(log.step(force.id), Some(6));
        // The step before is a place to arrive at.
        let shrine = &force.tasks_at(2)[0];
        log.set_step(force.id, 2);
        missions.record_arrival(&mut log, shrine.map_page.expect("page"));
        assert_eq!(log.step(force.id), Some(3));
    }

    /// The Tech Cache's choice on the installed mission: sabotaging it takes
    /// its own branch, without the weapons the other one hands over.
    #[test]
    fn the_tech_caches_choice_takes_its_own_branch() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = PrototypeCatalog::new(&install);
        let missions = Missions::load(&install, &catalog, "en-us");
        let savages = missions
            .find("qst.location.tython.class.jedi_knight.high_tech_savages")
            .expect("high_tech_savages");
        let (take, sabotage) = (0x4091_eee4_4710_4812, 0x4091_efe4_4710_49c5);
        let weapons = savages.step(2001).expect("step 2001").items_given[0];
        let mut at_choice = Log::default();
        at_choice.take(savages.id);
        at_choice.set_step(savages.id, 7);
        missions.record_greeting(
            &mut at_choice,
            "plc.location.tython.class.jedi_knight.high_tech_savages.tech_cache",
        );
        let choose = |hook: i64| {
            let mut log = at_choice.clone();
            missions.turn_to_hook(&mut log, savages.id, hook);
            missions.record_node_hook(&mut log, savages.id, hook, 1);
            (log.step(savages.id), log.variable(savages.id, weapons))
        };
        assert_eq!(choose(take), (Some(2002), Some(1)));
        assert_eq!(choose(sabotage), (Some(3002), Some(0)));
    }

    /// A mission shaped like the class ones: an empty first step, then a
    /// "speak to", then a fight of `count`, then a last speak-to.
    fn class_mission(id: u64) -> Mission {
        let step = |number: i64, text: Option<&str>, kills: Vec<u64>, count: i64| MissionStep {
            branch: 1,
            number,
            tasks: vec![MissionTask {
                number: 1,
                key: task_key(1, number, 1),
                text: text.map(String::from),
                count,
                kills,
                ..Default::default()
            }],
            ..Default::default()
        };
        Mission {
            id,
            name: format!("qst.{id}"),
            steps: vec![
                step(1, None, vec![], 1),
                step(2, Some("Speak to Derrin"), vec![], 1),
                step(3, Some("Defeat Flesh Raiders"), vec![0xaa], 10),
                step(4, Some("Speak to Derrin"), vec![], 1),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn a_mission_is_handed_out_past_its_empty_first_step() {
        let m = class_mission(9);
        assert!(m.is_placeholder(1) && !m.is_placeholder(2));
        assert_eq!(m.granted_step(), 2);
    }

    #[test]
    fn a_log_left_at_empty_first_steps_is_mended() {
        // What the quest-step setting left: one mission it handed out
        // (never given: no task done), one it put back from step 4 (its
        // counts say steps 1 to 3 were done).
        let variables = Mission {
            hidden: true,
            ..class_mission(3)
        };
        let missions = Missions::from_list(vec![class_mission(1), class_mission(2), variables]);
        let mut log = Log::default();
        log.take(1);
        log.take(2);
        log.take(3);
        log.add_task(2, task_key(1, 1, 1), 1);
        log.add_task(2, task_key(1, 2, 1), 1);
        log.add_task(2, task_key(1, 3, 1), 10);
        let changed = missions.settle(&mut log);
        assert_eq!(changed, vec![(1, None), (2, Some(4))]);
        assert_eq!(log.progress(1), None, "never given: taken out");
        assert_eq!(log.step(2), Some(4), "back where its counts put it");
        assert_eq!(log.step(3), Some(1), "a class's variables stay held");
        assert!(missions.settle(&mut log).is_empty(), "nothing left to mend");
    }

    #[test]
    fn a_reset_mission_starts_again_at_its_first_task() {
        let missions = Missions::from_list(vec![class_mission(1)]);
        let mut log = Log::default();
        log.take(1);
        log.set_step(1, 3);
        log.add_task(1, task_key(1, 3, 1), 4);
        missions.reset(&mut log, 1);
        assert_eq!(log.step(1), Some(2));
        assert_eq!(log.task_count(1, task_key(1, 3, 1)), 0);
    }

    #[test]
    fn a_holocom_call_waits_until_it_is_answered() {
        const DERRIN: &str = "npc.location.tython.class.jedi_knight.derrin_weller";
        let missions = Missions::from_list(vec![Mission {
            id: 9,
            name: "qst.flesh_raiders".into(),
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 5,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 5, 1),
                        text: Some("Click On Your Holocom Button".into()),
                        count: 1,
                        holocall: true,
                        holocall_npc: Some(DERRIN.into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 6,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }]);
        let mut log = Log::default();
        log.take(9);
        log.set_step(9, 4);
        assert!(
            missions.waiting_calls(&log).is_empty(),
            "no call before step 5"
        );
        log.set_step(9, 5);
        let calls = missions.waiting_calls(&log);
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0].quest, calls[0].step, calls[0].npc.as_str()),
            (9, 5, DERRIN)
        );
        missions.record_holocall(&mut log, calls[0].mission);
        assert_eq!(
            log.step(9),
            Some(6),
            "answering the call moves the mission on"
        );
        assert!(missions.waiting_calls(&log).is_empty());
    }

    #[test]
    fn contains_name_ignore_ascii_case_matches_linear_lookup_and_is_fast() {
        let mut list = Vec::with_capacity(5_000);
        for i in 0..5_000u64 {
            list.push(Mission {
                id: 0xe000_0000_0000_0000 + i,
                name: format!("qst.location.tython.mission_{i:04}"),
                ..Default::default()
            });
        }
        list.push(Mission {
            id: 0xe000_0000_0000_9999,
            name: "qst.MixedCase.Special".into(),
            ..Default::default()
        });
        let missions = Missions::from_list(list);

        let queries = [
            "qst.location.tython.mission_0000",
            "QST.LOCATION.TYTHON.MISSION_2500",
            "qst.mixedcase.special",
            "QST.MIXEDCASE.SPECIAL",
            "location",
            "tython",
            "mission_0000",
            "qst.location.tython.missing",
            "",
        ];
        for q in queries {
            let legacy = missions
                .find(q)
                .is_some_and(|f| f.name.eq_ignore_ascii_case(q));
            let direct = missions.iter().any(|m| m.name.eq_ignore_ascii_case(q));
            assert_eq!(
                missions.contains_name_ignore_ascii_case(q),
                direct,
                "mismatch for {q:?}"
            );
            assert_eq!(
                missions.contains_name_ignore_ascii_case(q),
                legacy,
                "legacy find parity mismatch for {q:?}"
            );
        }

        // Long (>256 byte) mixed-case name fallback check.
        let long_name = format!("qst.{}", "a".repeat(300));
        let long_upper = long_name.to_ascii_uppercase();
        let long_missions = Missions::from_list(vec![Mission {
            id: 1,
            name: long_name.clone(),
            ..Default::default()
        }]);
        assert!(long_missions.contains_name_ignore_ascii_case(&long_name));
        assert!(long_missions.contains_name_ignore_ascii_case(&long_upper));
        assert!(!long_missions.contains_name_ignore_ascii_case("qst.other"));

        // Timing comparison: 200 missing folder queries over 5,000 missions.
        let missing_queries: Vec<String> = (0..200).map(|i| format!("folder_{i}")).collect();
        let t_fast = std::time::Instant::now();
        let mut fast_hits = 0usize;
        for q in &missing_queries {
            if missions.contains_name_ignore_ascii_case(q) {
                fast_hits += 1;
            }
        }
        let fast_us = t_fast.elapsed().as_secs_f64() * 1e6;

        let t_legacy = std::time::Instant::now();
        let mut legacy_hits = 0usize;
        for q in &missing_queries {
            if missions
                .find(q)
                .is_some_and(|f| f.name.eq_ignore_ascii_case(q))
            {
                legacy_hits += 1;
            }
        }
        let legacy_us = t_legacy.elapsed().as_secs_f64() * 1e6;
        assert_eq!(fast_hits, 0);
        assert_eq!(legacy_hits, 0);
        eprintln!(
            "quests::contains_name_ignore_ascii_case (200 misses / 5000 missions): fast={fast_us:.1} us vs legacy_find={legacy_us:.1} us"
        );
    }

    #[test]
    fn contains_name_ignore_ascii_case_handles_utf8_lengths_empty_and_case_duplicates() {
        // Empty name present vs absent.
        let empty_catalog = Missions::from_list(vec![Mission {
            id: 1,
            name: String::new(),
            ..Default::default()
        }]);
        assert!(empty_catalog.contains_name_ignore_ascii_case(""));
        assert!(!empty_catalog.contains_name_ignore_ascii_case("qst.a"));

        // Exact 256-byte boundary, 257-byte heap fallback, and non-ASCII UTF-8 mixed with ASCII uppercase.
        let boundary_256 = format!("qst.{}", "a".repeat(252));
        assert_eq!(boundary_256.len(), 256);
        let fallback_257 = format!("qst.{}", "b".repeat(253));
        assert_eq!(fallback_257.len(), 257);
        let utf8_short = "qst.Café_ÜBER_É_Mission";
        let utf8_long = format!("qst.Café_ÜBER_{}", "z".repeat(250));
        assert!(utf8_long.len() > 256);

        let catalog = Missions::from_list(vec![
            Mission {
                id: 10,
                name: boundary_256.clone(),
                ..Default::default()
            },
            Mission {
                id: 11,
                name: fallback_257.clone(),
                ..Default::default()
            },
            Mission {
                id: 12,
                name: utf8_short.to_string(),
                ..Default::default()
            },
            Mission {
                id: 13,
                name: utf8_long.clone(),
                ..Default::default()
            },
            // Exact-case vs mixed-case duplicates in from_list.
            Mission {
                id: 14,
                name: "qst.DuplicateCase".to_string(),
                ..Default::default()
            },
            Mission {
                id: 15,
                name: "qst.duplicatecase".to_string(),
                ..Default::default()
            },
        ]);

        let cases = [
            boundary_256.as_str(),
            &boundary_256.to_ascii_uppercase(),
            fallback_257.as_str(),
            &fallback_257.to_ascii_uppercase(),
            "qst.café_über_é_mission",
            "QST.CAFé_ÜBER_É_MISSION",
            // Non-ASCII case change ('é' -> 'É') must NOT match ASCII-case-insensitive lookup.
            "qst.cafÉ_über_é_mission",
            utf8_long.as_str(),
            &utf8_long.to_ascii_uppercase(),
            "qst.DuplicateCase",
            "qst.duplicatecase",
            "QST.DUPLICATECASE",
            "",
        ];
        for q in cases {
            let expected = catalog.iter().any(|m| m.name.eq_ignore_ascii_case(q));
            assert_eq!(
                catalog.contains_name_ignore_ascii_case(q),
                expected,
                "contains_name_ignore_ascii_case mismatch for {q:?}"
            );
        }
    }

    #[test]
    fn mission_exposes_step_and_task_hydra_lifecycle_hooks() {
        let hook = |script: u64, name: &str| {
            Some(qst::HydraScriptRef {
                script,
                hook: name.into(),
                run_once: false,
            })
        };
        let quest = Quest {
            name: Some("qst.esseles".into()),
            branches: vec![qst::Branch {
                number: 1,
                steps: vec![qst::Step {
                    number: 2,
                    hydra_on_start: hook(0xe000_0001, "go_defeat_vokk"),
                    hydra_on_success: hook(0xe000_0001, "vokk_done"),
                    hydra_on_increment: hook(0xe000_0001, "vokk_inc"),
                    tasks: vec![qst::Task {
                        number: 1,
                        count: 1,
                        hydra_on_start: hook(0xe000_0002, "task_start"),
                        hydra_on_success: hook(0xe000_0002, "task_success"),
                        hydra_on_increment: hook(0xe000_0002, "task_inc"),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut out = Missions::default();
        let names = HashMap::from([
            (0xe000_0001, "hyd.esseles.quest".to_string()),
            (0xe000_0002, "hyd.esseles.task".to_string()),
        ]);
        let mission = out.mission(
            0xe000_9999,
            "qst.esseles".into(),
            quest,
            &Table::default(),
            &names,
        );
        let step = mission.step(2).unwrap();
        assert_eq!(
            step.hydra_on_start,
            Some(("hyd.esseles.quest".into(), "go_defeat_vokk".into()))
        );
        assert_eq!(
            step.hydra_on_success,
            Some(("hyd.esseles.quest".into(), "vokk_done".into()))
        );
        assert_eq!(
            step.hydra_on_increment,
            Some(("hyd.esseles.quest".into(), "vokk_inc".into()))
        );
        let task = &step.tasks[0];
        assert_eq!(
            task.hydra_on_start,
            Some(("hyd.esseles.task".into(), "task_start".into()))
        );
        assert_eq!(
            task.hydra_on_success,
            Some(("hyd.esseles.task".into(), "task_success".into()))
        );
        assert_eq!(
            task.hydra_on_increment,
            Some(("hyd.esseles.task".into(), "task_inc".into()))
        );
    }

    #[test]
    fn esseles_branches_2_vs_3_and_5_vs_6_route_from_quest_variables_and_cross_quest_log() {
        const ARC: u64 = 0xe000_a933_3dde_4d16;
        const ESSELES_OTHER: u64 = 0xe000_1111_2222_3333;
        const SAVE_ENG: u64 = 0xa933_3dde_4d16_00a0;
        const KILL_ENG: u64 = 0xa933_3dde_4d16_00a1;
        const ENG_DONE: u64 = 0xa933_3dde_4d16_00a3;
        const DEST_COR: u64 = 0xa933_3dde_4d16_0101;
        const DEST_LOBBY: u64 = 0xa933_3dde_4d16_0102;
        const ASARA_SAVE: u64 = 0xa933_3dde_4d16_0103;

        let step = |branch: i64, number: i64, kills: bool, next: &[i64]| MissionStep {
            branch,
            number,
            tasks: vec![MissionTask {
                number: 1,
                key: task_key(branch, number % 1000, 1),
                kills: if kills { vec![0xaa] } else { vec![] },
                count: 1,
                ..Default::default()
            }],
            next_branches: next.to_vec(),
            ..Default::default()
        };

        let mut s2002 = step(2, 2002, true, &[]);
        s2002.hydra_on_start = Some((
            "hyd.esseles.qst_events".into(),
            "go_disable_conduits".into(),
        ));
        s2002.done_sets = vec![ENG_DONE];

        let mut s2003 = step(2, 2003, false, &[4]);
        s2003.hydra_on_start = Some(("hyd.esseles.qst_events".into(), "go_talk_to_asara".into()));

        let mut s3001 = step(3, 3001, false, &[]);
        s3001.done_sets = vec![ENG_DONE];

        let mut s3002 = step(3, 3002, false, &[4]);
        s3002.hydra_on_start = Some(("hyd.esseles.qst_events".into(), "go_talk_to_asara".into()));

        let mut s5002 = step(5, 5002, false, &[]);
        s5002.hydra_on_success = Some(("hyd.esseles.qst_events".into(), "chose_dest_Cor".into()));

        let mut s6002 = step(6, 6002, false, &[]);
        s6002.hydra_on_success = Some(("hyd.esseles.qst_events".into(), "chose_dest_lobby".into()));

        let arc_mission = Mission {
            id: ARC,
            name: "qst.location.flashpoint.republic.act_one.capital.republic_transition_arc".into(),
            steps: vec![
                step(1, 8, false, &[2, 3]),
                step(2, 2001, false, &[]),
                s2002.clone(),
                s2003.clone(),
                s3001.clone(),
                s3002.clone(),
                step(4, 4015, false, &[6, 5]),
                step(6, 6001, false, &[]),
                s6002.clone(),
                step(5, 5001, false, &[]),
                s5002.clone(),
            ],
            variables: vec![
                (SAVE_ENG, "chose_engineers_save".into()),
                (KILL_ENG, "chose_engineers_kill".into()),
                (ENG_DONE, "qm_engineering_complete".into()),
                (DEST_COR, "chose_dest_Cor".into()),
                (DEST_LOBBY, "chose_dest_lobby".into()),
                (ASARA_SAVE, "chose_asara_save".into()),
            ],
            ..Default::default()
        };

        // Branch 2 vs 3 via engineers decision on the Esseles quest itself.
        let mut log_save = Log::default();
        log_save.set_variable(ARC, SAVE_ENG, 1);
        assert_eq!(
            arc_mission.next_step_for_log(8, &log_save, None, false),
            Some(3001)
        );

        let mut log_kill = Log::default();
        log_kill.set_variable(ARC, KILL_ENG, 1);
        assert_eq!(
            arc_mission.next_step_for_log(8, &log_kill, None, false),
            Some(2001)
        );

        // Cross-quest resolution: variables recorded on `republic_transition_arc`
        // (`ARC`) are still read when advancing a separate quest (`ESSELES_OTHER`)
        // that lacks those variables in its own `variables` list, via
        // `quest_of_variable` and `Missions::link_related_variables`.
        let cross_mission = Mission {
            id: ESSELES_OTHER,
            name: "qst.location.flashpoint.republic.act_one.capital.the_esseles".into(),
            steps: arc_mission.steps.clone(),
            ..Default::default()
        };
        let linked = Missions::from_list(vec![arc_mission.clone(), cross_mission]);
        let cross = linked.get(ESSELES_OTHER).unwrap();
        assert!(cross.variables.is_empty());
        assert_eq!(
            cross.next_step_for_log(8, &log_save, None, false),
            Some(3001)
        );
        assert_eq!(
            cross.next_step_for_log(8, &log_kill, None, false),
            Some(2001)
        );

        // Branch 5 vs 6: earlier choices (`chose_engineers_kill` and `chose_asara_save`)
        // remain nonzero in `log` and must not derail Step 4015 destination routing.
        let mut log_cor = log_kill.clone();
        log_cor.set_variable(ARC, ASARA_SAVE, 1);
        log_cor.set_variable(ARC, DEST_COR, 1);
        assert_eq!(
            arc_mission.next_step_for_log(4015, &log_cor, None, false),
            Some(5001)
        );
        assert_eq!(
            cross.next_step_for_log(4015, &log_cor, None, false),
            Some(5001)
        );

        let mut log_lobby = log_kill.clone();
        log_lobby.set_variable(ARC, ASARA_SAVE, 1);
        log_lobby.set_variable(ARC, DEST_LOBBY, 1);
        assert_eq!(
            arc_mission.next_step_for_log(4015, &log_lobby, None, false),
            Some(6001)
        );
        assert_eq!(
            cross.next_step_for_log(4015, &log_lobby, None, false),
            Some(6001)
        );

        // Cross-quest Asara fallback when candidate branches 5/6 carry no `chose_dest_*` hooks.
        const ASARA_LEAVE: u64 = 0xa933_3dde_4d16_0104;
        let mut arc_asara = arc_mission.clone();
        arc_asara
            .variables
            .push((ASARA_LEAVE, "chose_asara_leave".into()));
        let cross_asara_only = Mission {
            id: ESSELES_OTHER,
            name: "qst.location.flashpoint.republic.act_one.capital.the_esseles".into(),
            steps: vec![
                step(4, 4015, false, &[5, 6]),
                step(5, 5001, false, &[]),
                step(6, 6001, false, &[]),
            ],
            ..Default::default()
        };
        let linked_asara = Missions::from_list(vec![arc_asara, cross_asara_only]);
        let cross_asara = linked_asara.get(ESSELES_OTHER).unwrap();
        let mut log_asara_leave = Log::default();
        log_asara_leave.set_variable(ARC, ASARA_LEAVE, 1);
        assert_eq!(
            cross_asara.next_step_for_log(4015, &log_asara_leave, None, false),
            Some(5001)
        );
        let mut log_asara_save = Log::default();
        log_asara_save.set_variable(ARC, ASARA_SAVE, 1);
        assert_eq!(
            cross_asara.next_step_for_log(4015, &log_asara_save, None, false),
            Some(6001)
        );
    }

    #[test]
    fn branch_conditions_done_sets_and_set_quest_state_route_advance_with() {
        const Q_ESSELES: u64 = 0xe000_a933_3dde_4d16;
        const GATE_B2: u64 = 0xa933_3dde_4d16_0110;
        const GATE_B3: u64 = 0xa933_3dde_4d16_0111;
        const HOOK_B2: u64 = 0xa933_3dde_4d16_0112;
        const HOOK_B3: u64 = 0xa933_3dde_4d16_0113;

        let mut step_8 = MissionStep {
            branch: 1,
            number: 8,
            tasks: vec![MissionTask {
                number: 1,
                key: task_key(1, 8, 1),
                count: 1,
                hook: Some("hook_salen_console".into()),
                ..Default::default()
            }],
            next_branches: vec![2, 3],
            ..Default::default()
        };
        let cond_mission = Mission {
            id: Q_ESSELES,
            name: "qst.esseles.cond".into(),
            branches: vec![
                MissionBranch {
                    number: 2,
                    condition: vec![GATE_B2, 1, 11],
                    ..Default::default()
                },
                MissionBranch {
                    number: 3,
                    condition: vec![GATE_B3, 1, 11],
                    ..Default::default()
                },
            ],
            steps: vec![
                step_8.clone(),
                MissionStep {
                    branch: 2,
                    number: 2001,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(2, 1, 1),
                        count: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 3,
                    number: 3001,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(3, 1, 1),
                        count: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            variables: vec![(GATE_B2, "gate_b2".into()), (GATE_B3, "gate_b3".into())],
            ..Default::default()
        };

        let missions = Missions::from_list(vec![cond_mission]);
        let mut log = Log::default();
        log.take(Q_ESSELES);
        log.set_step(Q_ESSELES, 8);
        log.set_variable(Q_ESSELES, GATE_B3, 1);
        let changes = missions.record_hook(&mut log, "qst.esseles.cond", "hook_salen_console");
        assert!(changes.contains(&Change::Advanced {
            mission: 0,
            from: 8,
            to: 3001,
        }));

        // Unique DONE_SETS / Set Quest State variable on candidate branch.
        step_8.tasks[0].hook = Some("hook_go_next".into());
        let hook_mission = Mission {
            id: Q_ESSELES,
            name: "qst.esseles.hooks".into(),
            steps: vec![
                step_8,
                MissionStep {
                    branch: 2,
                    number: 2001,
                    done_sets: vec![HOOK_B2],
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(2, 1, 1),
                        count: 1,
                        hook: Some("hook_b2".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 3,
                    number: 3001,
                    done_sets: vec![HOOK_B3],
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(3, 1, 1),
                        count: 1,
                        hook: Some("hook_b3".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            variables: vec![(HOOK_B2, "hook_b2".into()), (HOOK_B3, "hook_b3".into())],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![hook_mission]);
        let mut log = Log::default();
        log.take(Q_ESSELES);
        log.set_step(Q_ESSELES, 8);
        // Set Quest State / DONE_SETS sets `hook_b3` on `log`.
        missions.record_hook(&mut log, "qst.esseles.hooks", "hook_b3");
        let changes = missions.record_hook(&mut log, "qst.esseles.hooks", "hook_go_next");
        assert!(changes.contains(&Change::Advanced {
            mission: 0,
            from: 8,
            to: 3001,
        }));
    }

    #[test]
    fn a_chapter_has_its_own_mission_first_and_then_its_bonuses() {
        let mission = |id: u64, name: &str| Mission {
            id,
            name: name.into(),
            ..Default::default()
        };
        let missions = Missions::from_list(vec![
            mission(1, "qst.exp.seasons.01_bonuses.ep_01_escape"),
            mission(2, "qst.exp.seasons.01_bonuses.ep_10_break_out"),
            mission(3, "qst.exp.seasons.01.ep_01_the_hunt"),
            mission(4, "qst.exp.seasons.02_bonuses.ep_01_support"),
        ]);
        let chapter = missions.chapter_missions("qst.exp.seasons.01.ep_01_the_hunt");
        assert_eq!(chapter, [3, 1]);
        assert!(
            missions
                .chapter_missions("qst.exp.seasons.09.ep_01")
                .is_empty()
        );
    }

    #[test]
    fn grant_entered_area_quests_grants_and_advances_esseles_from_access_quest() {
        const ESSELES_AREA: u64 = 4_611_686_033_507_370_314;
        const ACCESS: u64 = 0xe000_a42c_7d51_82ae;
        const ARC: u64 = 0xe000_a933_3dde_4d16;

        let access = Mission {
            id: ACCESS,
            name: "qst.location.flashpoint.republic.act_one.capital.fpaccess_solo_the_esseles"
                .into(),
            repeatable: true,
            steps: vec![MissionStep {
                branch: 1,
                number: 2,
                tasks: vec![MissionTask {
                    number: 1,
                    key: task_key(1, 2, 1),
                    text: Some("Board the Esseles and Complete the Flashpoint".into()),
                    count: 1,
                    talks: vec![ARC],
                    kills: vec![ARC],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let arc = Mission {
            id: ARC,
            name: "qst.location.flashpoint.republic.act_one.capital.republic_transition_arc".into(),
            repeatable: true,
            areas: vec![ESSELES_AREA],
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 1,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 1, 1),
                        count: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 2,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 2, 1),
                        text: Some("Board the Republic Transport Esseles".into()),
                        count: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 3,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, 3, 1),
                        text: Some("Talk to the Esseles Passenger in the Lounge".into()),
                        count: 1,
                        talks: vec![0xe000_0e43_7e31_c748],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![access, arc]);
        let mut log = Log::default();
        log.take(ACCESS);
        log.set_step(ACCESS, 2);

        let granted = missions.grant_entered_area_quests(&mut log, ESSELES_AREA);
        assert_eq!(granted, vec![(ARC, 3)]);
        assert_eq!(log.step(ARC), Some(3));

        // Re-entering or ticking again is a no-op once at step 3.
        assert!(
            missions
                .grant_entered_area_quests(&mut log, ESSELES_AREA)
                .is_empty()
        );
        assert_eq!(log.step(ARC), Some(3));

        // Finished, the repeatable flashpoint can be run again: it is held
        // at its first interior step, not only reported as given.
        log.finish(ARC);
        let granted = missions.grant_entered_area_quests(&mut log, ESSELES_AREA);
        assert_eq!(granted, vec![(ARC, 3)]);
        assert_eq!(log.step(ARC), Some(3));
        assert!(log.has_finished(ARC));
    }

    const RUN_ACCESS: u64 = 100;
    const RUN: u64 = 101;
    const RUN_WEEKLY: u64 = 102;
    const RUN_AREA: u64 = 55;

    /// A flashpoint of two steps, its access mission, and a weekly that asks
    /// for it or another one, three times.
    fn flashpoint() -> Missions {
        let mission = |id: u64, steps: Vec<MissionStep>| Mission {
            id,
            name: format!("qst.test.{id}"),
            repeatable: true,
            steps,
            ..Default::default()
        };
        let step = |number: i64, task: MissionTask| MissionStep {
            branch: 1,
            number,
            tasks: vec![MissionTask {
                number: 1,
                key: task_key(1, number, 1),
                text: Some("Do it".into()),
                count: task.count.max(1),
                ..task
            }],
            ..Default::default()
        };
        let access = mission(
            RUN_ACCESS,
            vec![step(
                1,
                MissionTask {
                    talks: vec![RUN],
                    kills: vec![RUN],
                    ..Default::default()
                },
            )],
        );
        let mut run = mission(
            RUN,
            vec![
                step(
                    1,
                    MissionTask {
                        kills: vec![7],
                        ..Default::default()
                    },
                ),
                step(
                    2,
                    MissionTask {
                        kills: vec![8],
                        ..Default::default()
                    },
                ),
            ],
        );
        run.areas = vec![RUN_AREA];
        let mut other = mission(103, vec![]);
        other.areas = vec![56];
        let weekly = mission(
            RUN_WEEKLY,
            vec![step(
                1,
                MissionTask {
                    talks: vec![RUN, 103],
                    kills: vec![RUN, 103],
                    count: 3,
                    ..Default::default()
                },
            )],
        );
        Missions::from_list(vec![access, run, other, weekly])
    }

    #[test]
    fn a_rare_mission_item_drops_in_about_a_third_of_the_bodies() {
        use crate::quest_extras::TaskExtras;
        let key = task_key(1, 1, 1);
        let mut missions = Missions::from_list(vec![Mission {
            id: 5,
            steps: vec![MissionStep {
                branch: 1,
                number: 1,
                tasks: vec![MissionTask {
                    key,
                    count: 1,
                    item: Some(50),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }]);
        let objective = [Objective {
            mission: 0,
            step: 1,
            key,
            count: 1,
        }];
        let mut log = Log::default();
        log.take(5);
        let drops = |missions: &Missions, always: bool| {
            (0..1000)
                .filter(|_| !missions.loot_from(&log, &objective, always).is_empty())
                .count()
        };
        assert_eq!(drops(&missions, false), 1000, "no rarity means always");
        let rare = TaskExtras {
            drop_chance: Some(31),
            ..Default::default()
        };
        let step = StepExtras {
            tasks: HashMap::from([(key, rare)]),
            ..Default::default()
        };
        missions.set_extras(
            5,
            QuestExtras {
                steps: HashMap::from([(1, step)]),
                ..Default::default()
            },
        );
        assert!((250..370).contains(&drops(&missions, false)));
        assert_eq!(drops(&missions, true), 1000, "a placed object always does");
    }

    #[test]
    fn an_alternate_ending_sets_the_mission_s_ending_variable() {
        const Q: u64 = 0xe000_4af7_7448_ebb0;
        const ENDING: u64 = 0x4af7_7448_ebb0_0107;
        let step = |branch: i64| MissionStep {
            branch,
            number: step_number(branch, 1),
            ..Default::default()
        };
        let branch = |number: i64, alternate_ending: bool| MissionBranch {
            number,
            alternate_ending,
            ..Default::default()
        };
        let mut missions = Missions::from_list(vec![Mission {
            id: Q,
            branches: vec![branch(1, false), branch(5, true)],
            steps: vec![step(1), step(5)],
            ..Default::default()
        }]);
        missions.set_extras(
            Q,
            QuestExtras {
                ending_variable: Some(ENDING),
                ..Default::default()
            },
        );
        let mut log = Log::default();
        missions.note_ending(&mut log, Q, 1);
        assert_eq!(log.variable(Q, ENDING), None);
        missions.note_ending(&mut log, Q, step_number(5, 1));
        assert_eq!(log.variable(Q, ENDING), Some(1));
    }

    #[test]
    fn finishing_a_flashpoint_finishes_its_access_mission_every_run() {
        let missions = flashpoint();
        let weekly_key = task_key(1, 1, 1);
        let mut log = Log::default();
        missions.grant(&mut log, RUN_WEEKLY);
        missions.grant(&mut log, RUN_ACCESS);
        for run in 1..=2 {
            assert_eq!(
                missions.grant_entered_area_quests(&mut log, RUN_AREA),
                vec![(RUN, 1)]
            );
            missions.record_kill_by_id(&mut log, 7);
            assert_eq!(log.step(RUN_ACCESS), Some(1), "not before the end");
            assert_eq!(missions.retake_access(&mut log, RUN_AREA), None);
            let changes = missions.record_kill_by_id(&mut log, 8);
            for quest in [RUN, RUN_ACCESS] {
                let mission = missions.index_of(quest).unwrap();
                assert_eq!(
                    changes
                        .iter()
                        .filter(|c| **c == Change::Completed { mission })
                        .count(),
                    1
                );
                assert_eq!(log.progress(quest), Some(Progress::Done));
            }
            // A task naming it as both kill and use counts it once.
            assert_eq!(log.task_count(RUN_WEEKLY, weekly_key), run);

            // Being there (a save loaded after the end) starts nothing;
            // setting out for it again does, though the weekly is held.
            assert!(missions.grant_entered_area_quests(&mut log, 1).is_empty());
            assert_eq!(missions.retake_access(&mut log, 56), None);
            assert_eq!(
                missions.retake_access(&mut log, RUN_AREA),
                Some((RUN_ACCESS, 1))
            );
        }
    }

    #[test]
    fn a_wiped_flashpoint_is_as_if_never_played() {
        let mission = |id: u64, name: &str, areas: &[u64], names: &[u64]| Mission {
            id,
            name: name.into(),
            repeatable: true,
            areas: areas.to_vec(),
            steps: vec![MissionStep {
                branch: 1,
                number: 1,
                tasks: vec![MissionTask {
                    number: 1,
                    key: task_key(1, 1, 1),
                    text: Some("Do it".into()),
                    count: 1,
                    kills: names.to_vec(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        const GROUP: u64 = 1;
        const SOLO: u64 = 2;
        const INNER: u64 = 3;
        const BONUS: u64 = 4;
        const OTHER: u64 = 5;
        const WEEKLY: u64 = 6;
        let missions = Missions::from_list(vec![
            mission(
                GROUP,
                "qst.location.flashpoint.access.a_group",
                &[],
                &[INNER],
            ),
            mission(SOLO, "qst.location.flashpoint.access.b_solo", &[], &[INNER]),
            mission(INNER, "qst.location.flashpoint.ship.arc", &[RUN_AREA], &[7]),
            mission(BONUS, "qst.location.flashpoint.ship.bonus", &[], &[8]),
            mission(OTHER, "qst.location.flashpoint.base.arc", &[56], &[9]),
            mission(WEEKLY, "qst.weekly", &[RUN_AREA], &[INNER, OTHER]),
        ]);
        let mut log = Log::default();
        for quest in [GROUP, INNER, BONUS, OTHER, WEEKLY] {
            missions.grant(&mut log, quest);
            log.set_variable(quest, quest << 16 | 5, 1);
        }
        missions.record_kill_by_id(&mut log, 7);
        missions.grant(&mut log, INNER);
        assert!(log.has_finished(INNER));

        assert_eq!(missions.wipe_flashpoint(&mut log, RUN_AREA), Some(3));
        for quest in [GROUP, SOLO, INNER, BONUS] {
            assert_eq!(log.progress(quest), None);
            assert!(!log.has_finished(quest));
            assert_eq!(log.variable(quest, quest << 16 | 5), None);
        }
        for quest in [OTHER, WEEKLY] {
            assert!(log.progress(quest).is_some(), "not this flashpoint's");
        }
        assert_eq!(
            missions.give_flashpoint(&mut log, RUN_AREA, true),
            Some((SOLO, 1))
        );
        assert_eq!(
            missions.grant_entered_area_quests(&mut log, RUN_AREA),
            vec![(INNER, 1)]
        );
        assert_eq!(missions.wipe_flashpoint(&mut log, 99), None);
    }

    /// Assault on Tython as the game has it: one mission with a branch for
    /// each side, access missions for each, and a story mission beside them.
    #[test]
    fn each_side_plays_its_own_branch_of_a_shared_flashpoint() {
        const SHARED: u64 = 10;
        const STORY: u64 = 11;
        let step = |branch: i64, at: i64, kill: Option<u64>, journal: &str| MissionStep {
            branch,
            number: branch * 1000 + at,
            journal_text: Some(journal.into()),
            tasks: vec![MissionTask {
                number: 1,
                key: task_key(branch, at, 1),
                text: Some("Do it".into()),
                count: 1,
                kills: kill.into_iter().collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mission = |id: u64, name: &str, steps: Vec<MissionStep>| Mission {
            id,
            name: format!("qst.qtr.flashpoint.tython.{name}"),
            repeatable: true,
            steps,
            ..Default::default()
        };
        let access = |id: u64, name: &str| {
            let mut at = step(1, 1, Some(SHARED), "");
            at.number = 1;
            mission(id, name, vec![at])
        };
        let mut start = step(1, 1, None, "");
        start.number = 1;
        start.next_branches = vec![3, 4];
        let mut shared = mission(
            SHARED,
            "flashpoint_tython",
            vec![
                start,
                step(3, 1, Some(31), "Defeat the occupying Imperial forces."),
                step(3, 2, Some(32), "Shields are preventing Republic forces."),
                step(4, 1, Some(41), "Defeat the Republic forces."),
                step(4, 2, Some(42), "Shields are preventing Imperial forces."),
            ],
        );
        shared.areas = vec![RUN_AREA];
        let missions = Missions::from_list(vec![
            access(1, "fpaccess_imp_hard_tython"),
            access(2, "fpaccess_imp_solo_tython"),
            access(3, "fpaccess_rep_hard_tython"),
            access(4, "fpaccess_rep_solo_tython"),
            shared,
            access(STORY, "fpwrapper_rep_tython_korriban"),
        ]);
        for (republic, solo, first, foes) in [(true, 4, 3001, [31, 32]), (false, 2, 4001, [41, 42])]
        {
            let mut log = Log::default();
            log.take(STORY);
            log.finish(STORY);
            missions.wipe_flashpoint(&mut log, RUN_AREA);
            assert!(log.has_finished(STORY), "the story is not wiped");
            assert_eq!(
                missions.give_flashpoint(&mut log, RUN_AREA, republic),
                Some((solo, 1))
            );
            assert_eq!(
                missions.grant_entered_area_quests(&mut log, RUN_AREA),
                vec![(SHARED, first)]
            );
            for foe in foes {
                missions.record_kill_by_id(&mut log, foe);
            }
            assert_eq!(log.progress(SHARED), Some(Progress::Done));
            assert_eq!(log.progress(solo), Some(Progress::Done));
        }
    }

    #[test]
    fn a_flashpoint_left_midway_keeps_its_step_until_it_is_reset() {
        let missions = flashpoint();
        for reset in [RUN_ACCESS, RUN] {
            let mut log = Log::default();
            missions.grant(&mut log, RUN_WEEKLY);
            missions.grant(&mut log, RUN_ACCESS);
            missions.grant_entered_area_quests(&mut log, RUN_AREA);
            missions.record_kill_by_id(&mut log, 7);
            log.set_variable(RUN, 0x65_0005, 1);
            assert_eq!(missions.retake_access(&mut log, RUN_AREA), None);
            missions.grant_entered_area_quests(&mut log, RUN_AREA);
            assert_eq!(log.step(RUN), Some(2), "come back to it");

            assert_eq!(missions.reset(&mut log, reset), Some(RUN_AREA));
            assert_eq!(log.step(RUN_ACCESS), Some(1));
            assert_eq!(log.variable(RUN, 0x65_0005), None);
            assert_eq!(
                missions.grant_entered_area_quests(&mut log, RUN_AREA),
                vec![(RUN, 1)]
            );
        }
        // Without its access mission nothing would give it back: it stays.
        let mut log = Log::default();
        missions.grant(&mut log, RUN);
        missions.record_kill_by_id(&mut log, 7);
        assert_eq!(missions.reset(&mut log, RUN), None);
        assert_eq!(log.step(RUN), Some(1));
    }

    /// A flashpoint under its install-like names: a solo and a group access
    /// mission, the main mission, which ends by reporting to another area,
    /// and a bonus mission.
    fn named_flashpoint() -> Missions {
        let mission = |id: u64, name: &str, steps: &[(u64, Option<u64>)]| Mission {
            id,
            name: format!("qst.location.flashpoint.ship.{name}"),
            repeatable: true,
            areas: match id {
                RUN => vec![FLEET, RUN_AREA],
                BONUS => vec![RUN_AREA],
                _ => vec![],
            },
            steps: (1..)
                .zip(steps)
                .map(|(number, (kill, area))| MissionStep {
                    branch: 1,
                    number,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, number, 1),
                        text: Some("Do it".into()),
                        count: 1,
                        kills: vec![*kill],
                        area: *area,
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let here = Some(RUN_AREA);
        Missions::from_list(vec![
            mission(GROUP_ACCESS, "fpaccess_group_ship", &[(RUN, None)]),
            mission(RUN_ACCESS, "fpaccess_solo_ship", &[(RUN, None)]),
            mission(RUN, "arc", &[(6, Some(FLEET)), (7, here), (8, here)]),
            mission(BONUS, "bonus", &[(17, here), (18, here)]),
        ])
    }

    const GROUP_ACCESS: u64 = 99;
    const BONUS: u64 = 104;
    const FLEET: u64 = 56;

    #[test]
    fn only_a_trip_to_the_flashpoint_itself_takes_its_access_again() {
        let missions = named_flashpoint();
        assert_eq!(missions.get(RUN).unwrap().own_area(), Some(RUN_AREA));
        let mut log = Log::default();
        log.take(RUN_ACCESS);
        log.finish(RUN_ACCESS);
        log.take(RUN);
        log.finish(RUN);
        assert_eq!(missions.retake_access(&mut log, FLEET), None);
        assert_eq!(
            missions.retake_access(&mut log, RUN_AREA),
            Some((RUN_ACCESS, 1))
        );
    }

    #[test]
    fn resetting_any_mission_of_a_run_starts_the_whole_run_over() {
        let missions = named_flashpoint();
        for reset in [RUN_ACCESS, RUN, BONUS] {
            let mut log = Log::default();
            missions.grant(&mut log, RUN_ACCESS);
            missions.grant_entered_area_quests(&mut log, RUN_AREA);
            missions.grant(&mut log, BONUS);
            for foe in [6, 7, 17] {
                missions.record_kill_by_id(&mut log, foe);
            }
            assert_eq!((log.step(RUN), log.step(BONUS)), (Some(3), Some(2)));
            assert_eq!(missions.reset(&mut log, reset), Some(RUN_AREA));
            assert_eq!(log.step(RUN_ACCESS), Some(1));
            assert_eq!((log.progress(RUN), log.progress(BONUS)), (None, None));
        }
    }

    #[test]
    fn one_run_finishes_one_access_mission() {
        let missions = named_flashpoint();
        let mut log = Log::default();
        missions.grant(&mut log, GROUP_ACCESS);
        missions.grant(&mut log, RUN_ACCESS);
        for done in [RUN_ACCESS, GROUP_ACCESS] {
            assert_ne!(log.progress(done), Some(Progress::Done));
            missions.grant_entered_area_quests(&mut log, RUN_AREA);
            for foe in [6, 7, 8] {
                missions.record_kill_by_id(&mut log, foe);
            }
            assert_eq!(log.progress(done), Some(Progress::Done));
            assert_eq!(
                log.step(GROUP_ACCESS).is_some(),
                done == RUN_ACCESS,
                "the group one waits for its own run"
            );
        }
    }

    #[test]
    fn grant_entered_area_quests_live_esseles_check() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let Ok(install) = tor_vfs::Install::open(&root) else {
            return;
        };
        let catalog = PrototypeCatalog::new(&install);
        let missions = Missions::load(&install, &catalog, "en-us");
        const ESSELES_AREA: u64 = 4_611_686_033_507_370_314;
        let arc = missions
            .find("qst.location.flashpoint.republic.act_one.capital.republic_transition_arc")
            .expect("republic_transition_arc");
        assert_eq!(arc.own_area(), Some(ESSELES_AREA));
        let access = missions
            .find("qst.location.flashpoint.republic.act_one.capital.fpaccess_solo_the_esseles")
            .expect("fpaccess_solo_the_esseles");
        let mut log = Log::default();
        log.take(access.id);
        log.set_step(access.id, 2);
        let granted = missions.grant_entered_area_quests(&mut log, ESSELES_AREA);
        assert_eq!(granted, vec![(arc.id, 3)]);
        let asara_phase = missions.phase(
            "enc.location.flashpoint.republic.act_one.capital.event.rep_lounge.enc_asara_initial",
            &log,
        );
        assert_eq!(asara_phase, Some(true));
        let (_, asara_cnv) = catalog
            .find_conversation(
                &install,
                "cnv.location.republic_transition.world_arc.republic.ambassador_asara_disguise",
            )
            .expect("ambassador_asara_disguise");
        let mut quests_map = std::collections::HashMap::new();
        for qid in crate::talk::quests_checked(&asara_cnv) {
            if let Ok((_, qf)) = catalog.fields_and_name_by_id(&install, qid)
                && let Some(q) = fmt_swtor::qst::read(&qf)
            {
                quests_map.insert(qid, q);
            }
        }
        assert_eq!(
            crate::talk::start(&asara_cnv, &quests_map, &log, "jedi_wizard", false),
            Some(232)
        );
    }

    #[test]
    fn phase_state_object_and_records_named_on_step_resolve_overrides() {
        let mut missions = Missions::from_list(vec![Mission {
            id: 500,
            name: "qst.test.warblade".into(),
            branches: vec![MissionBranch {
                number: 1,
                ..Default::default()
            }],
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 1,
                    phases: vec![(101, true), (102, false)],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 2,
                    phases: vec![(101, false)],
                    ..Default::default()
                },
            ],
            ..Default::default()
        }]);
        missions.index_phases(&[(101, "plc.test.pedestal"), (102, "spn.test.guardian")]);
        missions.set_phase_state_objects(500, 1, vec![(101, "Active".to_string())]);
        missions.set_phase_state_objects(500, 2, vec![(101, "Looted".to_string())]);

        let mut log = Log::default();
        assert_eq!(missions.phase_state_object("plc.test.pedestal", &log), None);

        log.take(500);
        log.set_step(500, 1);
        assert_eq!(
            missions.phase_state_object("plc.test.pedestal", &log),
            Some("Active")
        );
        assert_eq!(missions.phase_state_object("spn.test.guardian", &log), None);
        assert_eq!(
            missions.records_named_on_step(500, 1),
            vec!["plc.test.pedestal", "spn.test.guardian"]
        );

        log.set_step(500, 2);
        assert_eq!(
            missions.phase_state_object("plc.test.pedestal", &log),
            Some("Looted")
        );
        assert_eq!(
            missions.records_named_on_step(500, 2),
            vec!["plc.test.pedestal"]
        );
        assert!(missions.records_named_on_step(500, 99).is_empty());
    }

    #[test]
    fn extract_phase_state_objects_decodes_qst_spawners_plc_state_object() {
        use fmt_swtor::gom::fields::{Field, Fields, Value};
        let fields = Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: vec![Field {
                id: qst::BRANCHES,
                kind: 0,
                value: Value::List(vec![Value::Object(vec![
                    Field {
                        id: qst::BRANCH_NUMBER,
                        kind: 0,
                        value: Value::Int(1),
                    },
                    Field {
                        id: qst::STEPS,
                        kind: 0,
                        value: Value::List(vec![Value::Object(vec![
                            Field {
                                id: qst::STEP_NUMBER,
                                kind: 0,
                                value: Value::Int(3),
                            },
                            Field {
                                id: qst::STEP_PHASES,
                                kind: 0,
                                value: Value::Map(vec![(
                                    Value::Ref(9001),
                                    Value::Object(vec![
                                        Field {
                                            id: qst::PHASE_SHOWN,
                                            kind: 0,
                                            value: Value::Bool(true),
                                        },
                                        Field {
                                            id: PLC_STATE_OBJECT,
                                            kind: 0,
                                            value: Value::Object(vec![Field {
                                                id: PLC_SPIN_UP_STATE,
                                                kind: 0,
                                                value: Value::Str("Open".to_string()),
                                            }]),
                                        },
                                    ]),
                                )]),
                            },
                        ])]),
                    },
                ])]),
            }],
        };

        let extracted = extract_phase_state_objects(&fields);
        assert_eq!(extracted, vec![(3, vec![(9001, "Open".to_string())])]);
    }
}
