//! Quest progress: which step each quest a character has is at, and how
//! much of each task on that step is done.
//!
//! Quests are named by their game object id and steps by their number
//! within the quest (`fmt_swtor::qst`); what a step means is the game
//! data's business. A task's key packs its branch, step and number
//! ([`fmt_swtor::qst::task_key`]) so a count can be saved without keeping
//! the quest's whole record in memory.
//!
//! The log is part of the world (`World::hash`), and it saves as plain
//! text, one quest a line: `<id in hex> <step> [<key>:<count> ...]` or
//! `<id in hex> done`. A line without counts is a quest no task has ticked,
//! which is how the setting `OPENHERO_QUEST_STEP` writes one.
//!
//! A repeatable quest taken again after it was finished keeps a line of its
//! own (`finished <quest>`), so what asks whether it was ever done still
//! hears yes.
//!
//! The log also keeps what the character's choices left behind: every quest
//! variable a conversation set (`var <quest> <variable> <value>`, in hex
//! then decimal), the light and dark side points (`alignment <light>
//! <dark>`) and each companion's influence (`influence <companion> <points>`).

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    At(i64),
    Done,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Log {
    quests: BTreeMap<u64, Progress>,
    /// Quests finished at least once whose progress no longer says so: taken
    /// again since ([`Log::retake`]), and perhaps abandoned after that.
    finished_before: BTreeSet<u64>,
    /// Quest -> task key -> how many of the task's objects are done.
    tasks: BTreeMap<u64, BTreeMap<u32, i64>>,
    /// Quest -> variable -> value, for every variable a choice set.
    variables: BTreeMap<u64, BTreeMap<u64, i64>>,
    /// Light and dark side points.
    alignment: (i64, i64),
    /// Companion record id -> influence.
    influence: BTreeMap<u64, i64>,
    /// Unlocked companions, their influence, role, active state, and gear.
    companions: crate::companions::CompanionRoster,
}

/// The points each light or dark side tier starts at, tiers I to V
/// (`chrForceAlignmentData`).
pub const ALIGNMENT_TIERS: [i64; 5] = [300, 2000, 4000, 6750, 10000];

/// The tier (0 for none, 1 to 5) a light or dark total has reached.
pub fn alignment_tier(points: i64) -> usize {
    ALIGNMENT_TIERS.iter().filter(|t| points >= **t).count()
}

impl Log {
    /// Take a quest at its first step (1). Taking one already held or
    /// finished does nothing; [`Log::retake`] starts a finished one again.
    pub fn take(&mut self, quest: u64) {
        self.quests.entry(quest).or_insert(Progress::At(1));
    }

    /// Take a finished quest again at its first step, with no task done and
    /// none of its choices made. The log keeps that it was finished before
    /// ([`Log::has_finished`]). False, and nothing changes, unless the quest
    /// is finished. Whether a quest may be repeated is the caller's to know.
    pub fn retake(&mut self, quest: u64) -> bool {
        if self.progress(quest) != Some(Progress::Done) {
            return false;
        }
        self.quests.insert(quest, Progress::At(1));
        self.tasks.remove(&quest);
        self.variables.remove(&quest);
        self.finished_before.insert(quest);
        true
    }

    /// Whether the quest was ever finished, even if it is held again now.
    pub fn has_finished(&self, quest: u64) -> bool {
        self.progress(quest) == Some(Progress::Done) || self.finished_before.contains(&quest)
    }

    /// Every quest finished at least once, in id order.
    pub fn finished(&self) -> impl Iterator<Item = u64> + '_ {
        let done = self.iter().filter(|(_, p)| *p == Progress::Done);
        let all: BTreeSet<u64> = done
            .map(|(q, _)| q)
            .chain(self.finished_before.iter().copied())
            .collect();
        all.into_iter()
    }

    /// The quests [`Log::has_finished`] knows only from an earlier time
    /// through, in id order (for the world hash).
    pub fn finished_before(&self) -> impl Iterator<Item = u64> + '_ {
        self.finished_before.iter().copied()
    }

    /// Move a held quest to `step`. False if the quest isn't held or is done.
    pub fn set_step(&mut self, quest: u64, step: i64) -> bool {
        match self.quests.get_mut(&quest) {
            Some(p @ Progress::At(_)) => {
                *p = Progress::At(step);
                true
            }
            _ => false,
        }
    }

    pub fn finish(&mut self, quest: u64) {
        self.quests.insert(quest, Progress::Done);
        self.tasks.remove(&quest);
        self.finished_before.remove(&quest);
    }

    pub fn abandon(&mut self, quest: u64) {
        self.quests.remove(&quest);
        self.tasks.remove(&quest);
        // Its variables go with it: taken again (or reset), it starts
        // clean (the Consular's hologram statues read theirs).
        self.variables.remove(&quest);
    }

    /// Forget a quest altogether, as if it had never been taken: unlike
    /// [`Log::abandon`], also that it was ever finished. For testing.
    /// Answers whether there was anything to forget.
    pub fn forget(&mut self, quest: u64) -> bool {
        let known = self.quests.contains_key(&quest)
            || self.finished_before.contains(&quest)
            || self.variables.contains_key(&quest);
        self.abandon(quest);
        self.finished_before.remove(&quest);
        known
    }

    pub fn progress(&self, quest: u64) -> Option<Progress> {
        self.quests.get(&quest).copied()
    }

    /// The step a quest is at, if it is held and not done.
    pub fn step(&self, quest: u64) -> Option<i64> {
        match self.progress(quest)? {
            Progress::At(s) => Some(s),
            Progress::Done => None,
        }
    }

    /// Count `by` more of a task's objects on a held quest, and return the
    /// new count. A quest that isn't held, or is done, counts nothing and
    /// returns 0.
    pub fn add_task(&mut self, quest: u64, key: u32, by: i64) -> i64 {
        if self.step(quest).is_none() {
            return 0;
        }
        let count = self.tasks.entry(quest).or_default().entry(key).or_insert(0);
        *count += by.max(0);
        *count
    }

    /// How many of a task's objects are done, 0 when none.
    pub fn task_count(&self, quest: u64, key: u32) -> i64 {
        self.tasks
            .get(&quest)
            .and_then(|tasks| tasks.get(&key))
            .copied()
            .unwrap_or(0)
    }

    /// Every task count on a quest, in key order.
    pub fn tasks_of(&self, quest: u64) -> impl Iterator<Item = (u32, i64)> + '_ {
        self.tasks
            .get(&quest)
            .into_iter()
            .flat_map(|tasks| tasks.iter().map(|(key, count)| (*key, *count)))
    }

    /// Every quest and its progress, in id order (for the world hash).
    pub fn iter(&self) -> impl Iterator<Item = (u64, Progress)> + '_ {
        self.quests.iter().map(|(q, p)| (*q, *p))
    }

    pub fn is_empty(&self) -> bool {
        self.quests.is_empty() && self.finished_before.is_empty() && self.companions.is_empty()
    }

    pub fn companions(&self) -> &crate::companions::CompanionRoster {
        &self.companions
    }

    pub fn companions_mut(&mut self) -> &mut crate::companions::CompanionRoster {
        &mut self.companions
    }

    /// Keep a quest variable a choice set. A finished quest keeps its
    /// variables: later conversations may still ask what was chosen.
    pub fn set_variable(&mut self, quest: u64, variable: u64, value: i64) {
        self.variables
            .entry(quest)
            .or_default()
            .insert(variable, value);
    }

    /// A quest variable's value, when a choice set it.
    pub fn variable(&self, quest: u64, variable: u64) -> Option<i64> {
        self.variables.get(&quest)?.get(&variable).copied()
    }

    /// Every variable of every quest, finished ones too.
    pub fn variables(&self) -> impl Iterator<Item = (u64, i64)> + '_ {
        self.variables
            .values()
            .flat_map(|vars| vars.iter().map(|(id, value)| (*id, *value)))
    }

    /// Add light (`light`) or dark side points.
    pub fn add_alignment(&mut self, light: bool, points: i64) {
        let points = points.max(0);
        if light {
            self.alignment.0 += points;
        } else {
            self.alignment.1 += points;
        }
    }

    /// The light and dark side points so far.
    pub fn alignment(&self) -> (i64, i64) {
        self.alignment
    }

    /// Add (or with a negative amount take away) a companion's influence.
    pub fn add_influence(&mut self, companion: u64, points: i64) {
        if self.companions.get(companion).is_some() {
            self.companions.add_influence(companion, points);
        } else {
            *self.influence.entry(companion).or_insert(0) += points;
        }
    }

    pub fn influence(&self, companion: u64) -> i64 {
        self.companions
            .get(companion)
            .map(|c| c.influence)
            .unwrap_or_else(|| self.influence.get(&companion).copied().unwrap_or(0))
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (quest, progress) in self.iter() {
            match progress {
                Progress::At(step) => out += &format!("{quest:016x} {step}"),
                Progress::Done => {
                    out += &format!("{quest:016x} done\n");
                    continue;
                }
            }
            for (key, count) in self.tasks_of(quest) {
                out += &format!(" {key}:{count}");
            }
            out.push('\n');
        }
        for quest in &self.finished_before {
            out += &format!("finished {quest:016x}\n");
        }
        for (quest, vars) in &self.variables {
            for (variable, value) in vars {
                out += &format!("var {quest:016x} {variable:016x} {value}\n");
            }
        }
        if self.alignment != (0, 0) {
            out += &format!("alignment {} {}\n", self.alignment.0, self.alignment.1);
        }
        for (companion, points) in &self.influence {
            out += &format!("influence {companion:016x} {points}\n");
        }
        out += &self.companions.to_text();
        out
    }

    /// Reads [`Log::to_text`]'s form; lines it can't read are skipped and
    /// returned, so a hand edit gone wrong is reported rather than fatal.
    pub fn from_text(text: &str) -> (Log, Vec<String>) {
        let mut log = Log::default();
        let mut bad = vec![];
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let mut parts = line.split_whitespace();
            let hex = |s: Option<&str>| s.and_then(|s| u64::from_str_radix(s, 16).ok());
            let num = |s: Option<&str>| s.and_then(|s| s.parse::<i64>().ok());
            match line.split_whitespace().next() {
                Some("var") => {
                    parts.next();
                    match (hex(parts.next()), hex(parts.next()), num(parts.next())) {
                        (Some(q), Some(v), Some(n)) => log.set_variable(q, v, n),
                        _ => bad.push(line.to_string()),
                    }
                    continue;
                }
                Some("finished") => {
                    parts.next();
                    match hex(parts.next()) {
                        Some(q) => {
                            log.finished_before.insert(q);
                        }
                        None => bad.push(line.to_string()),
                    }
                    continue;
                }
                Some("alignment") => {
                    parts.next();
                    match (num(parts.next()), num(parts.next())) {
                        (Some(l), Some(d)) => log.alignment = (l, d),
                        _ => bad.push(line.to_string()),
                    }
                    continue;
                }
                Some("influence") => {
                    parts.next();
                    match (hex(parts.next()), num(parts.next())) {
                        (Some(c), Some(n)) => {
                            log.influence.insert(c, n);
                        }
                        _ => bad.push(line.to_string()),
                    }
                    continue;
                }
                Some("companion_off") => {
                    if !log.companions.read_off_line(line) {
                        bad.push(line.to_string());
                    }
                    continue;
                }
                Some("companion") => {
                    match crate::companions::CompanionRoster::parse_line(line) {
                        Some(c) => log.companions.insert(c),
                        None => bad.push(line.to_string()),
                    }
                    continue;
                }
                _ => {}
            }
            let quest = parts.next().and_then(|q| u64::from_str_radix(q, 16).ok());
            let progress = match parts.next() {
                Some("done") => Some(Progress::Done),
                Some(s) => s.parse().ok().map(Progress::At),
                None => None,
            };
            let Some((quest, progress)) = quest.zip(progress) else {
                bad.push(line.to_string());
                continue;
            };
            let mut counts = vec![];
            let mut wrong = false;
            for part in parts {
                match part.split_once(':') {
                    Some((key, count)) => match (key.parse::<u32>(), count.parse::<i64>()) {
                        (Ok(key), Ok(count)) => counts.push((key, count)),
                        _ => wrong = true,
                    },
                    None => wrong = true,
                }
            }
            if wrong {
                bad.push(line.to_string());
                continue;
            }
            log.quests.insert(quest, progress);
            if !counts.is_empty() {
                log.tasks.insert(quest, counts.into_iter().collect());
            }
        }
        (log, bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_abandoned_quest_forgets_its_variables() {
        let mut log = Log::default();
        log.take(Q);
        log.set_variable(Q, 0xdde9_0a0f_0005, 1);
        log.abandon(Q);
        assert_eq!(log.variable(Q, 0xdde9_0a0f_0005), None);
    }

    #[test]
    fn a_finished_quest_taken_again_starts_clean_but_is_remembered() {
        let mut log = Log::default();
        assert!(!log.retake(Q), "never taken");
        log.take(Q);
        assert!(!log.retake(Q), "held already");
        log.set_step(Q, 3);
        log.add_task(Q, 7, 2);
        log.set_variable(Q, 0xdde9_0a0f_0005, 1);
        log.finish(Q);
        log.take(Q);
        assert_eq!(log.progress(Q), Some(Progress::Done), "take leaves it done");

        assert!(log.retake(Q));
        assert_eq!(log.step(Q), Some(1));
        assert_eq!(log.task_count(Q, 7), 0);
        assert_eq!(log.variable(Q, 0xdde9_0a0f_0005), None);
        assert!(log.has_finished(Q));
        assert_eq!(log.finished().collect::<Vec<_>>(), [Q]);

        let (back, bad) = Log::from_text(&log.to_text());
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(back, log);

        // Giving up the second time through doesn't undo the first.
        log.abandon(Q);
        assert_eq!(log.progress(Q), None);
        assert!(log.has_finished(Q) && !log.is_empty());

        // Finished twice reads and saves as finished once does.
        log.take(Q);
        log.finish(Q);
        assert_eq!(log.finished().collect::<Vec<_>>(), [Q]);
        assert_eq!(log.finished_before().count(), 0);
        assert_eq!(Log::from_text("finished nonsense").1.len(), 1);
    }

    #[test]
    fn choices_survive_a_save_and_load() {
        let mut log = Log::default();
        log.take(Q);
        log.set_step(Q, 3);
        log.set_variable(Q, 0xdde9_0a0f_0005, 1);
        log.add_alignment(true, 50);
        log.add_alignment(false, 100);
        log.add_influence(0xe000_1234_5678_9abc, 250);
        log.add_influence(0xe000_1234_5678_9abc, -50);
        log.finish(Q);
        let (back, bad) = Log::from_text(&log.to_text());
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(back, log);
        assert_eq!(
            back.variable(Q, 0xdde9_0a0f_0005),
            Some(1),
            "kept after the quest ended"
        );
        assert_eq!(back.alignment(), (50, 100));
        assert_eq!(back.influence(0xe000_1234_5678_9abc), 200);
    }

    #[test]
    fn alignment_tiers_follow_the_game_data() {
        assert_eq!(alignment_tier(0), 0);
        assert_eq!(alignment_tier(299), 0);
        assert_eq!(alignment_tier(300), 1);
        assert_eq!(alignment_tier(6750), 4);
        assert_eq!(alignment_tier(25000), 5);
    }

    const Q: u64 = 0xe000_dde9_0a0f_682e;

    #[test]
    fn take_step_finish() {
        let mut log = Log::default();
        assert_eq!(log.step(Q), None);
        assert!(!log.set_step(Q, 3), "can't move a quest not held");
        log.take(Q);
        assert_eq!(log.step(Q), Some(1));
        assert!(log.set_step(Q, 11));
        log.take(Q);
        assert_eq!(log.step(Q), Some(11), "taking again keeps progress");
        log.finish(Q);
        assert_eq!((log.step(Q), log.progress(Q)), (None, Some(Progress::Done)));
        assert!(!log.set_step(Q, 2), "a done quest stays done");
        log.abandon(Q);
        assert_eq!(log.progress(Q), None);
    }

    #[test]
    fn saves_as_text_and_reads_back() {
        let mut log = Log::default();
        log.take(Q);
        log.set_step(Q, 11);
        log.finish(7);
        let text = log.to_text();
        assert_eq!(text, "0000000000000007 done\ne000dde90a0f682e 11\n");
        let (back, bad) = Log::from_text(&format!("# my quests\n{text}\nnonsense here\n"));
        assert_eq!(back, log);
        assert_eq!(bad, ["nonsense here"]);
    }

    #[test]
    fn task_counts_tick_only_a_held_quest_and_survive_a_save() {
        let mut log = Log::default();
        let key = fmt_swtor_qst_key();
        assert_eq!(
            log.add_task(Q, key, 1),
            0,
            "a quest not held counts nothing"
        );
        log.take(Q);
        assert_eq!(log.add_task(Q, key, 1), 1);
        assert_eq!(log.add_task(Q, key, 2), 3);
        assert_eq!(log.task_count(Q, key), 3);
        let text = log.to_text();
        assert_eq!(text, format!("e000dde90a0f682e 1 {key}:3\n"));
        let (back, bad) = Log::from_text(&text);
        assert!(bad.is_empty());
        assert_eq!(back, log);
        assert_eq!(back.task_count(Q, key), 3);
        log.finish(Q);
        assert_eq!(log.task_count(Q, key), 0, "a done quest drops its counts");
    }

    /// The key the quest reader packs for branch 1, step 1, task 1. Written
    /// out rather than called so this crate keeps no dependency on `qst`.
    fn fmt_swtor_qst_key() -> u32 {
        (1 << 20) | (1 << 10) | 1
    }

    #[test]
    fn a_line_with_a_bad_count_is_reported_and_skipped() {
        let (log, bad) = Log::from_text("e000dde90a0f682e 3 1050625:2\n0000000000000007 1 nope\n");
        assert_eq!(log.step(Q), Some(3));
        assert_eq!(log.task_count(Q, 1050625), 2);
        assert_eq!(bad, ["0000000000000007 1 nope"]);
    }

    #[test]
    fn companions_survive_quest_log_save_and_load() {
        let mut log = Log::default();
        assert!(log.is_empty());
        let kira = 0xe000_1111_2222_3333;
        log.companions_mut().grant(kira);
        log.companions_mut().summon(kira);
        log.add_influence(kira, 350);
        log.companions_mut()
            .set_role(kira, crate::companions::CompanionRole::Tank);
        log.companions_mut().set_gear(kira, vec![0xabcd]);
        log.companions_mut().toggle_ability(kira, 0x77);
        assert!(!log.is_empty());

        let (back, bad) = Log::from_text(&log.to_text());
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(back, log);
        assert_eq!(back.influence(kira), 350);
        assert_eq!(back.companions().summoned_id(), Some(kira));
    }
}
