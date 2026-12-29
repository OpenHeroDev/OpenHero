//! What follows from the quest log changing, whoever changed it: bonus
//! missions start and end with the tasks that name them, step timers run, and
//! the scripts for failing, giving up and finishing a mission are found.
//!
//! Kills, conversations, scripts and the mission log all change the quest log
//! in their own places. The watcher compares it with what it saw last, so
//! none of them has to know about any of this. The caller runs the scripts it
//! answers and tells the player the rest.

use std::collections::{BTreeSet, HashMap};

use sim::quests::{Log, Progress, Timer};

use crate::quest_extras::{Bonus, BonusTrigger, Effects, Hook};
use crate::quests::{Change, Missions, step_number};

/// Something the player is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// A bonus mission started at this step. Its step's start scripts have not
    /// run yet.
    Started { quest: u64, step: i64 },
    /// The mission a bonus mission belonged to has taken it back.
    Ended { quest: u64 },
    /// A mission failed. `again` holds the step it was put back to, if it was
    /// not taken out of the log.
    Failed { quest: u64, again: Option<i64> },
    /// The mission fails unless its step is done in this many seconds.
    TimeLimit { quest: u64, seconds: i64 },
}

/// What one look at the log found.
#[derive(Debug, Default)]
pub struct Watched {
    /// Scripts to run: the mission, the script's name and its event.
    pub scripts: Vec<(u64, String, String)>,
    /// What timers running out did.
    pub changes: Vec<Change>,
    pub notes: Vec<Note>,
    /// Whether the quest log has to be saved.
    pub save: bool,
}

impl Watched {
    fn run(&mut self, missions: &Missions, quest: u64, hook: Option<&Hook>) {
        let Some((script, event)) = hook.and_then(|h| missions.script_event(h)) else {
            return;
        };
        let run = (quest, script, event);
        // A step and its mission often name the same event.
        if !self.scripts.contains(&run) {
            self.scripts.push(run);
        }
    }
}

/// How often the log is saved while a timer runs that can fail a mission.
const SAVE_TIMER_EVERY_MS: i64 = 5_000;

/// A held mission as the watcher last saw it.
#[derive(Debug, Clone, Default, PartialEq)]
struct Seen {
    step: i64,
    counts: Vec<(u32, i64)>,
    done: BTreeSet<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct MissionWatch {
    seen: HashMap<u64, Seen>,
    /// The time the daily and weekly limits were last worked out for.
    limits_at: Option<i64>,
    /// How long a timer that can fail a mission has run since the last save.
    unsaved_ms: i64,
}

impl MissionWatch {
    /// Looks at the log once. `started_over` are missions a reset took out,
    /// `now` is the time in seconds since 1970, and `dt_ms` is how long ago the
    /// last look was.
    pub fn update(
        &mut self,
        missions: &Missions,
        log: &mut Log,
        started_over: &[u64],
        now: i64,
        dt_ms: i64,
    ) -> Watched {
        let mut out = Watched {
            save: log.set_clock(now),
            ..Default::default()
        };
        if !log.mark_watched() {
            // Another character's log, or one just loaded: nothing in it has
            // happened just now.
            self.unsaved_ms = 0;
            log.take_failed();
            log.take_removed();
            log.take_finished();
            self.seen = held(log)
                .into_iter()
                .map(|(q, step)| (q, look(missions, log, q, step)))
                .collect();
            self.limits_at = None;
            self.missed_bonuses(missions, log, &mut out);
        }
        for q in started_over {
            self.seen.remove(q);
            close_bonuses(missions, log, *q);
            out.save = true;
        }
        if run_timers(missions, log, dt_ms, &mut out) {
            self.unsaved_ms += dt_ms.max(0);
            out.save |= self.unsaved_ms >= SAVE_TIMER_EVERY_MS;
        }
        self.failures(missions, log, &mut out);
        self.finishes(missions, log, &mut out);
        self.departures(missions, log, &mut out);
        self.progress(missions, log, &mut out);
        if self.limits_at != Some(now) {
            self.limits_at = Some(now);
            let stamped: Vec<u64> = log.stamped().collect();
            for q in &stamped {
                if let Some(length) = missions.reset_length(*q, now) {
                    out.save |= log.drop_finishes_ahead(*q, now, length);
                }
            }
            let held_back = stamped
                .into_iter()
                .filter(|q| log.progress(*q) == Some(Progress::Done))
                .filter(|q| !missions.is_reset(log, *q))
                .chain(missions.not_playable(now))
                .collect();
            log.set_held_back(held_back);
        }
        out.save |= !out.notes.is_empty() || !out.changes.is_empty();
        if out.save {
            self.unsaved_ms = 0;
        }
        out
    }

    /// Starts the bonus missions of the steps a log just loaded is at. A save
    /// from before bonus missions were followed never had them. One the player
    /// finished before does not come back, and neither does one whose parent
    /// the log already names, because that one was started and given up.
    fn missed_bonuses(&self, missions: &Missions, log: &mut Log, out: &mut Watched) {
        let mut held: Vec<(&u64, &Seen)> = self.seen.iter().collect();
        held.sort_unstable_by_key(|(quest, _)| **quest);
        for (quest, seen) in held {
            for b in current_bonuses(missions, *quest, seen) {
                if !log.has_finished(b) {
                    start_bonus(missions, log, b, Some(*quest), out);
                }
            }
        }
    }

    fn failures(&mut self, missions: &Missions, log: &mut Log, out: &mut Watched) {
        for failed in log.take_failed() {
            let quest = failed.quest;
            if let Some(extras) = missions.step_extras(quest, failed.step) {
                let tasks = missions
                    .get(quest)
                    .map_or(&[][..], |m| m.tasks_at(failed.step));
                for t in tasks {
                    let count = failed.tasks.get(&t.key).copied().unwrap_or(0);
                    if count < t.count
                        && let Some(task) = extras.tasks.get(&t.key)
                    {
                        out.run(missions, quest, task.effects.on_failure.as_ref());
                    }
                }
                out.run(missions, quest, extras.effects.on_failure.as_ref());
            }
            let on_leave = missions.extras(quest).and_then(|e| e.on_leave.as_ref());
            out.run(missions, quest, on_leave);
            out.notes.push(Note::Failed {
                quest,
                again: log.step(quest),
            });
            self.seen.remove(&quest);
            close_bonuses(missions, log, quest);
        }
    }

    fn finishes(&mut self, missions: &Missions, log: &mut Log, out: &mut Watched) {
        for quest in log.take_finished() {
            let seen = self.seen.remove(&quest);
            let extras = missions.extras(quest);
            // The mission's last task can be what ends a bonus mission. Every
            // other task that ends one is over now too.
            if let Some(extras) = extras {
                let effects = extras.steps.values().flat_map(|s| {
                    std::iter::once(&s.effects).chain(s.tasks.values().map(|t| &t.effects))
                });
                end_bonuses(log, quest, effects, out);
            }
            close_bonuses(missions, log, quest);
            self.limits_at = None;
            out.save = true;
            let Some(extras) = extras else {
                continue;
            };
            if let Some(seen) = seen {
                // A conversation can finish a mission outright.
                missions.note_ending(log, quest, seen.step);
                if let Some(step) = extras.steps.get(&seen.step) {
                    let tasks = step
                        .tasks
                        .iter()
                        .filter(|(key, _)| !seen.done.contains(*key))
                        .map(|(_, t)| &t.effects);
                    // The mission is over, so these belong to it no longer.
                    for b in bonuses(tasks.chain([&step.effects]), BonusTrigger::StartWhenDone) {
                        start_bonus(missions, log, b, None, out);
                    }
                }
            }
            out.run(missions, quest, extras.on_completion.as_ref());
        }
    }

    /// Missions that left the log without being finished or failed.
    fn departures(&mut self, missions: &Missions, log: &mut Log, out: &mut Watched) {
        let removed = log.take_removed();
        let mut gone: Vec<u64> = self
            .seen
            .keys()
            .copied()
            .filter(|q| log.step(*q).is_none())
            .collect();
        gone.sort_unstable();
        for quest in gone {
            let step = self.seen.remove(&quest).map_or(1, |s| s.step);
            close_bonuses(missions, log, quest);
            out.save = true;
            if removed.contains(&quest) {
                continue;
            }
            let Some(extras) = missions.extras(quest) else {
                continue;
            };
            let branch = missions
                .get(quest)
                .and_then(|m| m.step(step))
                .map_or(1, |s| s.branch);
            out.run(missions, quest, extras.on_abandon.get(&branch));
            out.run(missions, quest, extras.on_leave.as_ref());
        }
    }

    /// Bonus missions of the steps reached and the tasks done since last time.
    fn progress(&mut self, missions: &Missions, log: &mut Log, out: &mut Watched) {
        for (quest, step) in held(log) {
            // A bonus mission its parent has just taken back.
            if log.step(quest) != Some(step) {
                continue;
            }
            let old = self.seen.get(&quest);
            if old
                .is_some_and(|s| s.step == step && s.counts.iter().copied().eq(log.tasks_of(quest)))
            {
                continue;
            }
            let new = look(missions, log, quest, step);
            // A mission put back to its start has tasks undone again.
            let restarted = old.is_some_and(|s| !s.done.is_subset(&new.done));
            let entered = restarted || old.is_none_or(|s| s.step != step);
            let left = old.filter(|s| !restarted && s.step != step).map(|s| s.step);
            let just_done: Vec<u32> = new
                .done
                .iter()
                .copied()
                .filter(|k| restarted || old.is_none_or(|s| !s.done.contains(k)))
                .collect();
            if restarted {
                close_bonuses(missions, log, quest);
            }
            self.seen.insert(quest, new.clone());
            let Some(extras) = missions.extras(quest) else {
                continue;
            };
            let mut done: Vec<&Effects> = just_done
                .iter()
                .filter_map(|k| extras.steps.get(&step_of(*k))?.tasks.get(k))
                .map(|t| &t.effects)
                .collect();
            done.extend(left.and_then(|s| extras.steps.get(&s)).map(|s| &s.effects));
            end_bonuses(log, quest, done.iter().copied(), out);
            for b in bonuses(done.iter().copied(), BonusTrigger::StartWhenDone) {
                start_bonus(missions, log, b, Some(quest), out);
            }
            if entered {
                for b in current_bonuses(missions, quest, &new) {
                    start_bonus(missions, log, b, Some(quest), out);
                }
            }
        }
    }
}

fn held(log: &Log) -> Vec<(u64, i64)> {
    log.iter()
        .filter_map(|(q, p)| match p {
            Progress::At(step) => Some((q, step)),
            Progress::Done => None,
        })
        .collect()
}

/// The step, as the quest log numbers it, that a task's key belongs to.
fn step_of(key: u32) -> i64 {
    step_number(i64::from(key >> 20), i64::from((key >> 10) & 0x3ff))
}

fn look(missions: &Missions, log: &Log, quest: u64, step: i64) -> Seen {
    let counts: Vec<(u32, i64)> = log.tasks_of(quest).collect();
    let mission = missions.get(quest);
    let done = counts
        .iter()
        .filter(|(key, count)| {
            mission
                .and_then(|m| m.tasks_at(step_of(*key)).iter().find(|t| t.key == *key))
                .is_some_and(|t| *count >= t.count)
        })
        .map(|(key, _)| *key)
        .collect();
    Seen { step, counts, done }
}

fn bonuses<'a>(effects: impl Iterator<Item = &'a Effects>, trigger: BonusTrigger) -> BTreeSet<u64> {
    effects
        .flat_map(|e| &e.bonuses)
        .filter(|b: &&Bonus| b.trigger == trigger)
        .map(|b| b.mission)
        .collect()
}

/// The bonus missions that start because the step a mission is at, or a task
/// of it that is still open, became current.
fn current_bonuses(missions: &Missions, quest: u64, at: &Seen) -> BTreeSet<u64> {
    let Some(here) = missions.step_extras(quest, at.step) else {
        return BTreeSet::new();
    };
    let tasks = here
        .tasks
        .iter()
        .filter(|(key, _)| !at.done.contains(*key))
        .map(|(_, t)| &t.effects);
    bonuses(tasks.chain([&here.effects]), BonusTrigger::StartWhenCurrent)
}

/// Takes the held bonus missions that `effects` end out of the log, as far as
/// `parent` started them.
fn end_bonuses<'a>(
    log: &mut Log,
    parent: u64,
    effects: impl Iterator<Item = &'a Effects>,
    out: &mut Watched,
) {
    for b in bonuses(effects, BonusTrigger::EndWhenDone) {
        if log.bonus_parent(b) == Some(parent) && log.step(b).is_some() {
            log.remove(b);
            out.notes.push(Note::Ended { quest: b });
        }
    }
}

/// Gives the player a bonus mission, once for each time through its parent.
fn start_bonus(
    missions: &Missions,
    log: &mut Log,
    bonus: u64,
    parent: Option<u64>,
    out: &mut Watched,
) {
    if missions.get(bonus).is_none() || log.bonus_parent(bonus).is_some() {
        return;
    }
    let Some(step) = missions.grant(log, bonus) else {
        return;
    };
    if let Some(parent) = parent {
        log.set_bonus_parent(bonus, parent);
    }
    out.notes.push(Note::Started { quest: bonus, step });
}

/// The mission `parent` is over: the hidden missions it started go with it. A
/// bonus mission the player can see stays in the log.
fn close_bonuses(missions: &Missions, log: &mut Log, parent: u64) {
    for bonus in log.bonuses_of(parent) {
        if log.step(bonus).is_some() && missions.get(bonus).is_some_and(|m| m.hidden) {
            log.remove(bonus);
        }
    }
    log.clear_bonuses_of(parent);
}

/// Starts, runs and ends the step timers of every held mission. Answers
/// whether one that can fail its mission still runs.
fn run_timers(missions: &Missions, log: &mut Log, dt_ms: i64, out: &mut Watched) -> bool {
    let mut can_fail = false;
    for (quest, step) in held(log) {
        let old = log.timer(quest);
        let extras = missions.step_extras(quest, step);
        let Some(extras) = extras.filter(|e| e.fail_time.is_some() || e.carries_timer) else {
            if old.is_some() {
                log.set_timer(quest, None);
            }
            continue;
        };
        let mut timer = match (old, extras.fail_time) {
            (Some(t), _) if t.step == step => t,
            (Some(t), _) if extras.carries_timer && t.left_ms > 0 => Timer { step, ..t },
            (_, Some(seconds)) => {
                let hidden = missions.get(quest).is_none_or(|m| m.hidden);
                if extras.fails_on_timer() && !extras.hide_timer && !hidden {
                    out.notes.push(Note::TimeLimit { quest, seconds });
                }
                out.save = true;
                let left_ms = seconds.saturating_mul(1000);
                log.set_timer(quest, Some(Timer { step, left_ms }));
                continue;
            }
            _ => continue,
        };
        let was_running = timer.left_ms > 0;
        timer.left_ms = (timer.left_ms - dt_ms.max(0)).max(0);
        log.set_timer(quest, Some(timer));
        if !was_running || timer.left_ms > 0 {
            can_fail |= was_running && extras.fails_on_timer();
            continue;
        }
        out.save = true;
        if extras.fails_on_timer() {
            missions.fail(log, quest);
        } else {
            out.changes.extend(missions.record_timer(log, quest));
        }
    }
    can_fail
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quest_extras::{QuestExtras, StepExtras, TIMER_OBJECT, TIMER_RAN_OUT, TaskExtras};
    use crate::quest_resets::{Interval, Intervals};
    use crate::quests::{Mission, MissionBranch, MissionStep, MissionTask};
    use fmt_swtor::qst::task_key;

    const PARENT: u64 = 0xe000_0000_0000_0010;
    const BONUS: u64 = 0xe000_0000_0000_0020;
    const SCRIPT: u64 = 0xe000_0000_0000_0030;
    const NOW: i64 = 1_767_700_800;

    /// A mission of `steps` steps with one task each, done by killing record
    /// 100 + step.
    fn mission(id: u64, steps: i64) -> Mission {
        Mission {
            id,
            name: format!("qst.test.m{id:x}"),
            branches: vec![MissionBranch {
                number: 1,
                ..Default::default()
            }],
            steps: (1..=steps)
                .map(|n| MissionStep {
                    branch: 1,
                    number: n,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: task_key(1, n, 1),
                        text: Some(format!("task {n}")),
                        count: 1,
                        kills: vec![100 + n as u64],
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn hook(event: &str) -> Option<Hook> {
        Some(Hook {
            script: SCRIPT,
            event: event.into(),
        })
    }

    fn events(w: &Watched) -> Vec<&str> {
        w.scripts.iter().map(|(_, _, e)| e.as_str()).collect()
    }

    fn setup(list: Vec<Mission>, extras: Vec<(u64, QuestExtras)>) -> (Missions, Log, MissionWatch) {
        let mut missions = Missions::from_list(list);
        missions.set_script_name(SCRIPT, "hyd.test.hooks");
        for (id, e) in extras {
            missions.set_extras(id, e);
        }
        let (mut log, mut watch) = (Log::default(), MissionWatch::default());
        watch.update(&missions, &mut log, &[], NOW, 0);
        (missions, log, watch)
    }

    fn bonus_task(step: i64, trigger: BonusTrigger) -> StepExtras {
        let task = TaskExtras {
            effects: Effects {
                bonuses: vec![Bonus {
                    mission: BONUS,
                    trigger,
                }],
                ..Default::default()
            },
            drop_chance: None,
        };
        StepExtras {
            tasks: HashMap::from([(task_key(1, step, 1), task)]),
            ..Default::default()
        }
    }

    #[test]
    fn a_bonus_mission_starts_and_ends_with_its_tasks() {
        let extras = QuestExtras {
            steps: HashMap::from([
                (1, bonus_task(1, BonusTrigger::StartWhenCurrent)),
                (2, bonus_task(2, BonusTrigger::EndWhenDone)),
            ]),
            ..Default::default()
        };
        let list = vec![mission(PARENT, 3), mission(BONUS, 9)];
        let (missions, mut log, mut watch) = setup(list, vec![(PARENT, extras)]);
        missions.grant(&mut log, PARENT);
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(
            w.notes,
            [Note::Started {
                quest: BONUS,
                step: 1
            }]
        );
        assert!(w.save);
        // Given up, it does not start again, also after a load.
        log.abandon(BONUS);
        assert!(
            watch
                .update(&missions, &mut log, &[], NOW, 16)
                .notes
                .is_empty()
        );
        let mut log = Log::from_text(&log.to_text()).0;
        assert!(
            watch
                .update(&missions, &mut log, &[], NOW, 16)
                .notes
                .is_empty()
        );
        assert_eq!(log.step(BONUS), None);

        missions.grant(&mut log, BONUS);
        watch.update(&missions, &mut log, &[], NOW, 16);
        log.set_step(PARENT, 2);
        watch.update(&missions, &mut log, &[], NOW, 16);
        assert!(log.step(BONUS).is_some());
        missions.record_kill_by_id(&mut log, 102);
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(w.notes, [Note::Ended { quest: BONUS }]);
        assert_eq!(log.step(BONUS), None);
        assert!(
            watch
                .update(&missions, &mut log, &[], NOW, 16)
                .scripts
                .is_empty()
        );
    }

    #[test]
    fn the_last_step_of_a_mission_ends_its_bonus_mission() {
        let extras = QuestExtras {
            steps: HashMap::from([
                (1, bonus_task(1, BonusTrigger::StartWhenCurrent)),
                (2, bonus_task(2, BonusTrigger::EndWhenDone)),
            ]),
            ..Default::default()
        };
        let list = vec![mission(PARENT, 2), mission(BONUS, 9)];
        let (missions, mut log, mut watch) = setup(list, vec![(PARENT, extras)]);
        missions.grant(&mut log, PARENT);
        watch.update(&missions, &mut log, &[], NOW, 16);
        log.set_step(PARENT, 2);
        watch.update(&missions, &mut log, &[], NOW, 16);
        assert!(log.step(BONUS).is_some());
        missions.record_kill_by_id(&mut log, 102);
        assert_eq!(log.progress(PARENT), Some(Progress::Done));
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(w.notes, [Note::Ended { quest: BONUS }]);
        assert_eq!(log.progress(BONUS), None);
        assert!(log.bonuses_of(PARENT).is_empty());
    }

    #[test]
    fn a_save_from_before_bonus_missions_gets_those_of_its_steps() {
        let extras = || QuestExtras {
            steps: HashMap::from([(1, bonus_task(1, BonusTrigger::StartWhenCurrent))]),
            ..Default::default()
        };
        let list = || {
            let mut bonus = mission(BONUS, 9);
            bonus.repeatable = true;
            vec![mission(PARENT, 3), bonus]
        };
        let (missions, _, mut watch) = setup(list(), vec![(PARENT, extras())]);
        let mut log = Log::from_text(&format!("{PARENT:016x} 1\n")).0;
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(
            w.notes,
            [Note::Started {
                quest: BONUS,
                step: 1
            }]
        );
        assert_eq!(log.bonus_parent(BONUS), Some(PARENT));
        // One finished before stays finished, even if it repeats.
        for before in ["done", "finished"] {
            let line = match before {
                "done" => format!("{BONUS:016x} done\n"),
                _ => format!("finished {BONUS:016x}\n"),
            };
            let mut log = Log::from_text(&format!("{PARENT:016x} 1\n{line}")).0;
            let w = watch.update(&missions, &mut log, &[], NOW, 16);
            assert!(w.notes.is_empty(), "{before}");
            assert_eq!(log.step(BONUS), None);
        }
    }

    #[test]
    fn a_mission_that_leaves_the_log_is_saved() {
        let (missions, mut log, mut watch) = setup(vec![mission(PARENT, 2)], vec![]);
        missions.grant(&mut log, PARENT);
        watch.update(&missions, &mut log, &[], NOW, 16);
        assert!(!watch.update(&missions, &mut log, &[], NOW, 16).save);
        log.abandon(PARENT);
        assert!(watch.update(&missions, &mut log, &[], NOW, 16).save);
        assert!(!watch.update(&missions, &mut log, &[], NOW, 16).save);
    }

    #[test]
    fn the_log_is_saved_every_few_seconds_while_a_timer_can_fail_it() {
        let timed = |fail_objects| QuestExtras {
            steps: HashMap::from([(
                1,
                StepExtras {
                    fail_time: Some(60),
                    fail_objects,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        for (fails, saves) in [(vec![TIMER_OBJECT], 2), (vec![], 0)] {
            let list = vec![(PARENT, timed(fails))];
            let (missions, mut log, mut watch) = setup(vec![mission(PARENT, 2)], list);
            missions.grant(&mut log, PARENT);
            assert!(watch.update(&missions, &mut log, &[], NOW, 16).save);
            let saved = (0..11)
                .filter(|_| watch.update(&missions, &mut log, &[], NOW, 1_000).save)
                .count();
            assert_eq!(saved, saves);
        }
    }

    #[test]
    fn a_finish_time_ahead_of_the_clock_does_not_count_twice() {
        const DAY: i64 = 86_400;
        let extras = QuestExtras {
            repeat_interval: Some(8),
            repeat_amount: 1,
            ..Default::default()
        };
        let mut daily = mission(PARENT, 1);
        daily.repeatable = true;
        let (mut missions, mut log, mut watch) = setup(vec![daily], vec![(PARENT, extras)]);
        let every_day = Interval {
            resets: 127,
            playable: 127,
        };
        missions.set_intervals(Intervals::from_list(&[(8, every_day)]));
        // It is finished while the clock is five days ahead.
        missions.grant(&mut log, PARENT);
        watch.update(&missions, &mut log, &[], NOW + 5 * DAY, 0);
        log.finish(PARENT);
        watch.update(&missions, &mut log, &[], NOW + 5 * DAY, 0);
        // The clock is put right, and the wait is one day.
        watch.update(&missions, &mut log, &[], NOW, 0);
        assert!(log.is_held_back(PARENT));
        let w = watch.update(&missions, &mut log, &[], NOW + DAY, 0);
        assert!(w.save);
        assert!(!log.is_held_back(PARENT));
        // The clock reaches the finish time.
        watch.update(&missions, &mut log, &[], NOW + 5 * DAY + 1, 0);
        assert!(!log.is_held_back(PARENT));
        assert_eq!(log.times_finished(PARENT), 1);
    }

    #[test]
    fn a_mission_of_another_weekday_is_held_back() {
        let extras = QuestExtras {
            repeat_interval: Some(6),
            repeat_amount: 1,
            ..Default::default()
        };
        let mut friday = mission(PARENT, 1);
        friday.repeatable = true;
        let (mut missions, mut log, mut watch) = setup(vec![friday], vec![(PARENT, extras)]);
        let fridays = Interval {
            resets: 32,
            playable: 32,
        };
        missions.set_intervals(Intervals::from_list(&[(6, fridays)]));
        // `NOW` is a Tuesday.
        watch.update(&missions, &mut log, &[], NOW + 1, 0);
        assert!(log.is_held_back(PARENT));
        watch.update(&missions, &mut log, &[], NOW + 3 * 86_400, 0);
        assert!(!log.is_held_back(PARENT));
    }

    #[test]
    fn a_bonus_named_without_a_trigger_starts_when_the_task_is_done() {
        let extras = QuestExtras {
            steps: HashMap::from([(1, bonus_task(1, BonusTrigger::StartWhenDone))]),
            ..Default::default()
        };
        let mut hidden = mission(BONUS, 9);
        hidden.hidden = true;
        let list = vec![mission(PARENT, 2), hidden];
        let (missions, mut log, mut watch) = setup(list, vec![(PARENT, extras)]);
        missions.grant(&mut log, PARENT);
        assert!(
            watch
                .update(&missions, &mut log, &[], NOW, 16)
                .notes
                .is_empty()
        );
        missions.record_kill_by_id(&mut log, 101);
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(
            w.notes,
            [Note::Started {
                quest: BONUS,
                step: 1
            }]
        );
        // A hidden one goes when its parent does.
        log.abandon(PARENT);
        watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(log.step(BONUS), None);
    }

    #[test]
    fn a_step_whose_time_runs_out_fails_the_mission_and_runs_its_scripts() {
        let step = StepExtras {
            fail_time: Some(35),
            fail_objects: vec![TIMER_OBJECT],
            effects: Effects {
                on_failure: hook("FailQuest"),
                ..Default::default()
            },
            ..Default::default()
        };
        let extras = QuestExtras {
            on_leave: hook("FailQuest"),
            on_abandon: HashMap::from([(1, hook("abandonment").unwrap())]),
            steps: HashMap::from([(1, step)]),
            ..Default::default()
        };
        let (missions, mut log, mut watch) =
            setup(vec![mission(PARENT, 2)], vec![(PARENT, extras)]);
        missions.grant(&mut log, PARENT);
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(
            w.notes,
            [Note::TimeLimit {
                quest: PARENT,
                seconds: 35
            }]
        );
        assert!(
            watch
                .update(&missions, &mut log, &[], NOW, 34_999)
                .scripts
                .is_empty()
        );
        // The rest of the time survives closing the game.
        let mut log = Log::from_text(&log.to_text()).0;
        let w = watch.update(&missions, &mut log, &[], NOW, 1);
        assert_eq!(events(&w), ["FailQuest"], "the same event runs once");
        assert_eq!(
            w.notes,
            [Note::Failed {
                quest: PARENT,
                again: None
            }]
        );
        assert_eq!(log.progress(PARENT), None);

        // Giving it up runs the branch's script, and then the mission's.
        missions.grant(&mut log, PARENT);
        watch.update(&missions, &mut log, &[], NOW, 16);
        log.abandon(PARENT);
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(events(&w), ["abandonment", "FailQuest"]);
        // A script that takes the mission out runs neither.
        missions.grant(&mut log, PARENT);
        watch.update(&missions, &mut log, &[], NOW, 16);
        log.remove(PARENT);
        assert!(
            watch
                .update(&missions, &mut log, &[], NOW, 16)
                .scripts
                .is_empty()
        );
    }

    #[test]
    fn a_timer_that_fails_nothing_does_the_tasks_waiting_for_it() {
        let mut waits = mission(PARENT, 2);
        waits.steps[0].tasks[0].kills = vec![TIMER_OBJECT];
        waits.steps[0].tasks[0].state = Some(TIMER_RAN_OUT);
        let step = StepExtras {
            fail_time: Some(1),
            ..Default::default()
        };
        let extras = QuestExtras {
            steps: HashMap::from([(1, step)]),
            ..Default::default()
        };
        let (missions, mut log, mut watch) = setup(vec![waits], vec![(PARENT, extras)]);
        log.take(PARENT);
        watch.update(&missions, &mut log, &[], NOW, 16);
        let w = watch.update(&missions, &mut log, &[], NOW, 1_000);
        assert!(w.changes.contains(&Change::Advanced {
            mission: 0,
            from: 1,
            to: 2
        }));
        assert_eq!(log.step(PARENT), Some(2));
    }

    #[test]
    fn a_timer_runs_on_into_a_step_that_carries_it_over() {
        let timed = StepExtras {
            fail_time: Some(10),
            fail_objects: vec![TIMER_OBJECT],
            ..Default::default()
        };
        let carried = StepExtras {
            carries_timer: true,
            fail_objects: vec![TIMER_OBJECT],
            ..Default::default()
        };
        let extras = QuestExtras {
            steps: HashMap::from([(1, timed), (2, carried)]),
            ..Default::default()
        };
        let mut story = mission(PARENT, 2);
        story.class_quest = true;
        let (missions, mut log, mut watch) = setup(vec![story], vec![(PARENT, extras)]);
        missions.grant(&mut log, PARENT);
        watch.update(&missions, &mut log, &[], NOW, 0);
        watch.update(&missions, &mut log, &[], NOW, 6_000);
        log.set_step(PARENT, 2);
        watch.update(&missions, &mut log, &[], NOW, 3_000);
        assert_eq!(log.timer(PARENT).map(|t| t.left_ms), Some(1_000));
        let w = watch.update(&missions, &mut log, &[], NOW, 1_000);
        // A class story mission starts over instead of leaving the log.
        assert_eq!(
            w.notes,
            [Note::Failed {
                quest: PARENT,
                again: Some(1)
            }]
        );
        assert_eq!(log.step(PARENT), Some(1));
    }

    #[test]
    fn a_death_the_step_names_fails_the_mission() {
        let step = StepExtras {
            fail_objects: vec![777],
            ..Default::default()
        };
        let extras = QuestExtras {
            steps: HashMap::from([(1, step)]),
            ..Default::default()
        };
        let (missions, mut log, _) = setup(vec![mission(PARENT, 2)], vec![(PARENT, extras)]);
        missions.grant(&mut log, PARENT);
        missions.record_kill_by_id(&mut log, 777);
        assert_eq!(log.progress(PARENT), None);
        assert_eq!(log.take_failed().len(), 1);
    }

    #[test]
    fn a_finished_mission_runs_its_script_and_waits_for_its_reset() {
        let extras = QuestExtras {
            on_completion: hook("done"),
            repeat_interval: Some(-5),
            repeat_amount: 1,
            ..Default::default()
        };
        let mut weekly = mission(PARENT, 1);
        weekly.repeatable = true;
        let (mut missions, mut log, mut watch) = setup(vec![weekly], vec![(PARENT, extras)]);
        missions.set_intervals(Intervals::from_list(&[(
            -5,
            Interval {
                resets: 4,
                playable: 127,
            },
        )]));
        missions.grant(&mut log, PARENT);
        watch.update(&missions, &mut log, &[], NOW, 16);
        missions.record_kill_by_id(&mut log, 101);
        let w = watch.update(&missions, &mut log, &[], NOW + 1, 16);
        assert_eq!(events(&w), ["done"]);
        assert!(log.is_held_back(PARENT));
        assert!(!missions.can_take(&log, PARENT));
        assert_eq!(missions.grant(&mut log, PARENT), None);
        // Another character's log, loaded a week later, runs no script.
        let mut log = Log::from_text(&log.to_text()).0;
        let w = watch.update(&missions, &mut log, &[], NOW + 7 * 86_400, 16);
        assert!(w.scripts.is_empty());
        assert!(!log.is_held_back(PARENT));
        assert_eq!(missions.grant(&mut log, PARENT), Some(1));
    }

    /// Missions read from the game's own files.
    #[test]
    fn real_missions_with_a_bonus_a_failure_and_an_abandon_script() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            eprintln!("skipped: no game install");
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let missions = Missions::load(&install, &catalog, "en-us");
        let find = |name: &str| missions.find(name).map(|m| m.id).expect(name);
        let start = || {
            let (mut log, mut watch) = (Log::default(), MissionWatch::default());
            watch.update(&missions, &mut log, &[], NOW, 0);
            (log, watch)
        };

        let blizz = find("qst.alliance.alerts.companions.blizz.blizz_recruitment");
        let winter = find("qst.alliance.alerts.companions.blizz.winter_of_their_discontent");
        let (mut log, mut watch) = start();
        log.take(blizz);
        log.set_step(blizz, 8);
        watch.update(&missions, &mut log, &[], NOW, 16);
        assert!(log.step(winter).is_some(), "the bonus mission started");

        // The bonus mission starts at step 3, and the last step ends it.
        let ground = find("qst.location.ord_mantell.class.trooper.hit_the_ground_running");
        let village = find("qst.location.ord_mantell.bonus.solo.taking_back_dreliad_village");
        let (mut log, mut watch) = start();
        log.take(ground);
        log.set_step(ground, 3);
        watch.update(&missions, &mut log, &[], NOW, 16);
        assert!(log.step(village).is_some());
        log.set_step(ground, 8);
        watch.update(&missions, &mut log, &[], NOW, 16);
        assert!(log.step(village).is_some());
        log.finish(ground);
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert!(w.notes.contains(&Note::Ended { quest: village }));
        assert_eq!(log.step(village), None);

        let pulse = find("qst.daily_area.ziost.world.dead_pulse");
        let (mut log, mut watch) = start();
        log.take(pulse);
        log.set_step(pulse, 3);
        watch.update(&missions, &mut log, &[], NOW, 16);
        assert_eq!(log.timer(pulse).map(|t| t.left_ms), Some(35_000));
        let w = watch.update(&missions, &mut log, &[], NOW, 35_000);
        assert_eq!(events(&w), ["FailQuest"]);
        assert_eq!(
            w.scripts[0].1,
            "hyd.daily_area.ziost.world.dead_pulse.inst_qm_hooks"
        );
        assert_eq!(log.progress(pulse), None);

        let last = find("qst.alliance.alerts.companions.broonmark.the_last_of_his_kind");
        let (mut log, mut watch) = start();
        log.take(last);
        watch.update(&missions, &mut log, &[], NOW, 16);
        log.abandon(last);
        let w = watch.update(&missions, &mut log, &[], NOW, 16);
        assert!(
            events(&w).iter().any(|e| e.starts_with("abandonment")),
            "{:?}",
            w.scripts
        );
    }
}
