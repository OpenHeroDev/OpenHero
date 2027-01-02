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
//! A quest the character gave up or failed keeps a line of its own too
//! (`abandoned <quest>`) until it is taken again, so whoever gave it knows to
//! give it once more.
//!
//! The log also keeps what the character's choices left behind: every quest
//! variable a conversation set (`var <quest> <variable> <value>`, in hex
//! then decimal), the light and dark side points (`alignment <light>
//! <dark>`) and each companion's influence (`influence <companion> <points>`).
//!
//! Once the log has been told the time ([`Log::set_clock`]) it also keeps when
//! each quest was finished (`times <quest> <total> <behind or -> <seconds,...>`),
//! which is what daily and weekly quests are held back by. A running quest
//! timer (`timer <quest> <step> <milliseconds left>`) and the quest that
//! started a bonus quest (`bonus <bonus> <parent>`) are kept as well. None of
//! these lines appears in a log that has none, and older saves still load.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    At(i64),
    Done,
}

/// How long a finish time is kept. The longest reset period in the game data is
/// a week, so an older one can no longer hold a quest back.
const KEEP_FINISH_SECS: i64 = 8 * 86_400;
/// The most finish times kept for one quest. The data's largest limit is 99.
const KEEP_FINISHES: usize = 128;

/// When a quest was finished, and how often.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Finishes {
    /// How many times it was finished in all.
    total: u64,
    /// The latest finish times, in seconds since 1970, in the order they came.
    times: Vec<i64>,
    /// The earliest time the clock has shown since it fell behind one of
    /// [`Self::times`]. `None` while the clock is ahead of them all.
    behind: Option<i64>,
}

/// A quest's running step timer.
///
/// Two timers are equal when they are for the same step and both still run or
/// have both run out. The time left changes every frame, and what compares
/// two logs to see whether a quest changed must not see that as a change.
#[derive(Debug, Clone, Copy)]
pub struct Timer {
    /// The step it was last seen on.
    pub step: i64,
    /// What is left of it. It stays at 0 once it has run out, so the step
    /// does not start it again.
    pub left_ms: i64,
}

impl Timer {
    pub fn has_run_out(&self) -> bool {
        self.left_ms <= 0
    }
}

impl PartialEq for Timer {
    fn eq(&self, other: &Self) -> bool {
        self.step == other.step && self.has_run_out() == other.has_run_out()
    }
}

impl Eq for Timer {}

/// A quest that has just failed, as it stood at that moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub quest: u64,
    pub step: i64,
    pub tasks: BTreeMap<u32, i64>,
}

/// What the log knows only while the game runs. It is never saved, and two
/// logs that hold the same quests are equal whatever theirs says.
#[derive(Debug, Clone, Default)]
struct Session {
    /// The time now, in seconds since 1970, once something has set it.
    clock: Option<i64>,
    /// Whether the mission watcher has seen this log. A log just loaded or
    /// just made has not been seen.
    watched: bool,
    failed: Vec<Failure>,
    /// Quests taken out without being failed or given up.
    removed: BTreeSet<u64>,
    /// Quests finished since the watcher last looked.
    finished: BTreeSet<u64>,
    /// Quests that can't be taken now: finished ones before their next reset,
    /// and those whose weekday it is not.
    held_back: BTreeSet<u64>,
}

impl PartialEq for Session {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Session {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Log {
    quests: BTreeMap<u64, Progress>,
    /// Quests finished at least once whose progress no longer says so: taken
    /// again since ([`Log::retake`]), and perhaps abandoned after that.
    finished_before: BTreeSet<u64>,
    /// Quests given up or failed, and not taken again since.
    abandoned: BTreeSet<u64>,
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
    /// Quest -> when it was finished and how often.
    finishes: BTreeMap<u64, Finishes>,
    /// Quest -> its step timer.
    timers: BTreeMap<u64, Timer>,
    /// Bonus quest -> the quest that started it, until that quest ends.
    bonus_parents: BTreeMap<u64, u64>,
    session: Session,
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
        self.abandoned.remove(&quest);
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

    /// The quests the character gave up or failed and has not taken again, in
    /// id order.
    pub fn abandoned(&self) -> impl Iterator<Item = u64> + '_ {
        self.abandoned.iter().copied()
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
        if self.progress(quest) != Some(Progress::Done) {
            self.stamp_finish(quest);
            self.session.finished.insert(quest);
        }
        self.quests.insert(quest, Progress::Done);
        self.tasks.remove(&quest);
        self.timers.remove(&quest);
        self.finished_before.remove(&quest);
        self.abandoned.remove(&quest);
    }

    /// Gives a quest up. The log remembers a held one until it is taken again
    /// ([`Log::abandoned`]).
    pub fn abandon(&mut self, quest: u64) {
        if self.step(quest).is_some() {
            self.abandoned.insert(quest);
        }
        self.take_out(quest);
    }

    /// Takes a quest out of the log with all that belongs to it.
    fn take_out(&mut self, quest: u64) {
        self.quests.remove(&quest);
        self.tasks.remove(&quest);
        // Its variables go with it: taken again (or reset), it starts
        // clean (the Consular's hologram statues read theirs).
        self.variables.remove(&quest);
        self.timers.remove(&quest);
    }

    /// Takes a held quest out because it failed. The mission watcher runs its
    /// failure scripts from what [`Log::take_failed`] answers.
    pub fn fail(&mut self, quest: u64) -> bool {
        let Some(step) = self.step(quest) else {
            return false;
        };
        let tasks = self.tasks.get(&quest).cloned().unwrap_or_default();
        self.session.failed.push(Failure { quest, step, tasks });
        self.abandon(quest);
        true
    }

    /// Takes a quest out without it having failed or been given up, so that
    /// neither kind of script runs for it.
    pub fn remove(&mut self, quest: u64) {
        if self.step(quest).is_some() {
            self.session.removed.insert(quest);
        }
        self.take_out(quest);
    }

    /// The quests that failed since the last call.
    pub fn take_failed(&mut self) -> Vec<Failure> {
        std::mem::take(&mut self.session.failed)
    }

    /// The quests [`Log::remove`] took out since the last call.
    pub fn take_removed(&mut self) -> BTreeSet<u64> {
        std::mem::take(&mut self.session.removed)
    }

    /// The quests finished since the last call.
    pub fn take_finished(&mut self) -> BTreeSet<u64> {
        std::mem::take(&mut self.session.finished)
    }

    /// Marks the log as seen by the mission watcher, and answers whether it
    /// already was. A log that was just loaded answers `false` once.
    pub fn mark_watched(&mut self) -> bool {
        std::mem::replace(&mut self.session.watched, true)
    }

    /// Tells the log the time, in seconds since 1970. Every quest finished
    /// from now on is stamped with it. Answers whether the log has to be saved
    /// because the clock was found to have moved backwards, or to have caught
    /// up again.
    pub fn set_clock(&mut self, now: i64) -> bool {
        self.session.clock = Some(now);
        let mut changed = false;
        for f in self.finishes.values_mut() {
            let behind = f
                .times
                .iter()
                .any(|t| *t > now)
                .then(|| f.behind.map_or(now, |b| b.min(now)));
            if behind != f.behind {
                f.behind = behind;
                changed = true;
            }
        }
        changed
    }

    /// The time last given to [`Log::set_clock`].
    pub fn clock(&self) -> Option<i64> {
        self.session.clock
    }

    fn stamp_finish(&mut self, quest: u64) {
        let Some(now) = self.session.clock else {
            return;
        };
        let before = self.has_finished(quest);
        let f = self.finishes.entry(quest).or_insert_with(|| Finishes {
            // Finished before finish times were kept.
            total: u64::from(before),
            ..Default::default()
        });
        f.total += 1;
        f.times.retain(|t| *t >= now - KEEP_FINISH_SECS);
        f.times.push(now);
        if f.times.len() > KEEP_FINISHES {
            f.times.remove(0);
        }
    }

    /// How many times the quest was finished. A quest finished only before
    /// finish times were kept counts once.
    pub fn times_finished(&self, quest: u64) -> u64 {
        self.finishes
            .get(&quest)
            .map_or(u64::from(self.has_finished(quest)), |f| f.total)
    }

    /// When the quest was last finished, if that is known.
    pub fn last_finished(&self, quest: u64) -> Option<i64> {
        self.finishes.get(&quest)?.times.last().copied()
    }

    /// Every quest whose finish times are known.
    pub fn stamped(&self) -> impl Iterator<Item = u64> + '_ {
        self.finishes.keys().copied()
    }

    /// How many finishes of `quest` count against the reset period that began
    /// at `since` and is `length` seconds long.
    ///
    /// A finish time ahead of the clock means the clock was moved backwards.
    /// It counts until one whole period has passed on the clock as it now
    /// runs, so moving the clock back neither frees the quest early nor holds
    /// it for longer than one period.
    pub fn finishes_in(&self, quest: u64, now: i64, since: i64, length: i64) -> usize {
        let Some(f) = self.finishes.get(&quest) else {
            return 0;
        };
        let waited = now - f.behind.unwrap_or(now);
        f.times
            .iter()
            .filter(|t| {
                if **t > now {
                    waited < length
                } else {
                    **t >= since
                }
            })
            .count()
    }

    /// Drops the finish times of `quest` that lie ahead of the clock once they
    /// no longer count ([`Log::finishes_in`]), which is when `length` seconds
    /// have passed since the clock fell behind them. They would count a second
    /// time when the clock reaches them. Answers whether any were dropped.
    pub fn drop_finishes_ahead(&mut self, quest: u64, now: i64, length: i64) -> bool {
        let Some(f) = self.finishes.get_mut(&quest) else {
            return false;
        };
        if f.behind.is_none_or(|behind| now - behind < length) {
            return false;
        }
        let before = f.times.len();
        f.times.retain(|t| *t <= now);
        f.behind = None;
        f.times.len() != before
    }

    /// Sets which quests can't be taken now, because they wait for their reset
    /// or because it is not their weekday.
    pub fn set_held_back(&mut self, quests: BTreeSet<u64>) {
        self.session.held_back = quests;
    }

    /// Whether `quest` is not held and can't be taken now, because it waits for
    /// its next reset or because it is not its weekday, as far as the mission
    /// watcher last worked out.
    pub fn is_held_back(&self, quest: u64) -> bool {
        self.session.held_back.contains(&quest) && self.step(quest).is_none()
    }

    pub fn timer(&self, quest: u64) -> Option<Timer> {
        self.timers.get(&quest).copied()
    }

    /// Sets or, with `None`, clears a held quest's step timer.
    pub fn set_timer(&mut self, quest: u64, timer: Option<Timer>) {
        match timer {
            Some(t) if self.step(quest).is_some() => {
                self.timers.insert(quest, t);
            }
            _ => {
                self.timers.remove(&quest);
            }
        }
    }

    /// The quest that started the bonus quest `bonus` and has not ended yet.
    pub fn bonus_parent(&self, bonus: u64) -> Option<u64> {
        self.bonus_parents.get(&bonus).copied()
    }

    pub fn set_bonus_parent(&mut self, bonus: u64, parent: u64) {
        self.bonus_parents.insert(bonus, parent);
    }

    /// The bonus quests `parent` started, held or not.
    pub fn bonuses_of(&self, parent: u64) -> Vec<u64> {
        self.bonus_parents
            .iter()
            .filter(|(_, p)| **p == parent)
            .map(|(b, _)| *b)
            .collect()
    }

    /// Forgets which bonus quests `parent` started.
    pub fn clear_bonuses_of(&mut self, parent: u64) {
        self.bonus_parents.retain(|_, p| *p != parent);
    }

    /// Forget a quest altogether, as if it had never been taken: unlike
    /// [`Log::abandon`], also that it was ever finished. For testing.
    /// Answers whether there was anything to forget.
    pub fn forget(&mut self, quest: u64) -> bool {
        let known = self.quests.contains_key(&quest)
            || self.finished_before.contains(&quest)
            || self.abandoned.contains(&quest)
            || self.variables.contains_key(&quest);
        self.take_out(quest);
        self.abandoned.remove(&quest);
        self.finished_before.remove(&quest);
        self.finishes.remove(&quest);
        self.bonus_parents.remove(&quest);
        self.clear_bonuses_of(quest);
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
        self.quests.is_empty()
            && self.finished_before.is_empty()
            && self.abandoned.is_empty()
            && self.companions.is_empty()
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
        for quest in &self.abandoned {
            out += &format!("abandoned {quest:016x}\n");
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
        for (quest, f) in &self.finishes {
            let behind = f.behind.map_or("-".to_string(), |b| b.to_string());
            let times: Vec<String> = f.times.iter().map(i64::to_string).collect();
            let times = if times.is_empty() {
                "-".to_string()
            } else {
                times.join(",")
            };
            out += &format!("times {quest:016x} {} {behind} {times}\n", f.total);
        }
        for (quest, t) in &self.timers {
            out += &format!("timer {quest:016x} {} {}\n", t.step, t.left_ms);
        }
        for (bonus, parent) in &self.bonus_parents {
            out += &format!("bonus {bonus:016x} {parent:016x}\n");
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
                Some("abandoned") => {
                    parts.next();
                    match hex(parts.next()) {
                        Some(q) => {
                            log.abandoned.insert(q);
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
                Some("times") => {
                    match finishes_line(line) {
                        Some((q, f)) => {
                            log.finishes.insert(q, f);
                        }
                        None => bad.push(line.to_string()),
                    }
                    continue;
                }
                Some("timer") => {
                    parts.next();
                    match (hex(parts.next()), num(parts.next()), num(parts.next())) {
                        (Some(q), Some(step), Some(left_ms)) => {
                            log.timers.insert(q, Timer { step, left_ms });
                        }
                        _ => bad.push(line.to_string()),
                    }
                    continue;
                }
                Some("bonus") => {
                    parts.next();
                    match (hex(parts.next()), hex(parts.next())) {
                        (Some(bonus), Some(parent)) => log.set_bonus_parent(bonus, parent),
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

/// Reads a `times` line of [`Log::to_text`].
fn finishes_line(line: &str) -> Option<(u64, Finishes)> {
    let mut parts = line.split_whitespace().skip(1);
    let quest = u64::from_str_radix(parts.next()?, 16).ok()?;
    let total = parts.next()?.parse().ok()?;
    let behind = match parts.next()? {
        "-" => None,
        t => Some(t.parse().ok()?),
    };
    let times = match parts.next()? {
        "-" => vec![],
        list => list
            .split(',')
            .map(|t| t.parse().ok())
            .collect::<Option<Vec<i64>>>()?,
    };
    Some((
        quest,
        Finishes {
            total,
            times,
            behind,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_times_timers_and_bonuses_survive_a_save() {
        let mut log = Log::default();
        log.set_clock(1_000);
        log.take(Q);
        log.finish(Q);
        log.finish(Q);
        assert_eq!(log.times_finished(Q), 1, "a quest already done counts once");
        assert!(log.retake(Q));
        log.set_timer(
            Q,
            Some(Timer {
                step: 1,
                left_ms: 2_500,
            }),
        );
        log.set_bonus_parent(9, Q);
        assert!(log.set_clock(900), "the clock fell behind the finish");
        let (back, bad) = Log::from_text(&log.to_text());
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(back, log);
        assert_eq!(back.last_finished(Q), Some(1_000));
        assert_eq!(back.timer(Q).map(|t| t.left_ms), Some(2_500));
        assert_eq!(back.bonuses_of(Q), [9]);
        assert_eq!(Log::from_text("times 7 x - -\ntimer 7\nbonus 7").1.len(), 3);
    }

    #[test]
    fn the_time_left_is_no_change_until_it_runs_out() {
        let log_with = |step, left_ms| {
            let mut log = Log::default();
            log.take(Q);
            log.set_timer(Q, Some(Timer { step, left_ms }));
            log
        };
        assert_eq!(log_with(1, 2_500), log_with(1, 2_484));
        assert_ne!(log_with(1, 16), log_with(1, 0), "it ran out");
        assert_ne!(log_with(1, 16), log_with(2, 16), "it is another step's");
        assert!(log_with(1, 2_484).to_text().contains(" 1 2484\n"));
    }

    #[test]
    fn a_save_without_finish_times_loads_and_counts_once() {
        let (mut log, bad) = Log::from_text("0000000000000007 done\n");
        assert!(bad.is_empty());
        assert_eq!(log.times_finished(7), 1);
        assert_eq!(log.last_finished(7), None);
        assert_eq!(log.finishes_in(7, 1_000, 0, 86_400), 0);
        log.set_clock(2_000);
        assert!(log.retake(7));
        log.finish(7);
        assert_eq!(log.times_finished(7), 2);
        assert_eq!(log.finishes_in(7, 2_000, 0, 86_400), 1);
    }

    #[test]
    fn a_failed_quest_leaves_what_its_scripts_need() {
        let mut log = Log::default();
        log.take(Q);
        log.set_step(Q, 3);
        log.add_task(Q, 5, 1);
        assert!(log.fail(Q));
        assert!(!log.fail(Q), "no longer held");
        assert_eq!(log.progress(Q), None);
        let failed = log.take_failed();
        assert_eq!((failed[0].step, failed[0].tasks[&5]), (3, 1));
        assert!(log.take_failed().is_empty());
    }

    #[test]
    fn an_abandoned_quest_forgets_its_variables() {
        let mut log = Log::default();
        log.take(Q);
        log.set_variable(Q, 0xdde9_0a0f_0005, 1);
        log.abandon(Q);
        assert_eq!(log.variable(Q, 0xdde9_0a0f_0005), None);
    }

    #[test]
    fn a_quest_given_up_or_failed_is_remembered_until_it_is_taken_again() {
        let mut log = Log::default();
        let abandoned = |log: &Log| log.abandoned().collect::<Vec<_>>();
        log.abandon(Q);
        assert!(log.is_empty(), "it was never held");
        log.take(Q);
        log.take(7);
        log.take(8);
        log.abandon(Q);
        log.fail(7);
        log.remove(8);
        assert_eq!(abandoned(&log), [7, Q], "nobody gave up 8");
        assert!(!log.is_empty());

        let (back, bad) = Log::from_text(&log.to_text());
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(back, log);
        assert_eq!(Log::from_text("abandoned nonsense").1.len(), 1);

        log.take(Q);
        assert_eq!(abandoned(&log), [7]);
        log.finish(7);
        assert_eq!(abandoned(&log), [0; 0]);
        log.abandon(Q);
        assert!(log.forget(Q), "there was a quest to forget");
        assert_eq!(abandoned(&log), [0; 0]);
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
