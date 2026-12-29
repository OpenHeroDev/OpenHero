//! When a finished daily or weekly mission can be taken again.
//!
//! A mission names a repeat interval and how many times it may be finished in
//! one. The `qstRepeatIntervalProto` record gives each interval the weekdays
//! it resets on and the weekdays it can be played on. Seven days make a daily
//! mission, and a single day makes a weekly one.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Fields, Value};
use sim::quests::Log;

/// The record that holds every repeat interval.
pub const REPEAT_INTERVALS: &str = "qstRepeatIntervalProto";
/// Interval id to the weekdays it resets on. Sunday is the lowest bit.
const RESET_DAYS: u64 = 0x4000_0027_95cf_8e70;
/// Interval id to the weekdays its missions can be played on.
const PLAYABLE_DAYS: u64 = 0x4000_0040_c612_4160;

const DAY: i64 = 86_400;
const EVERY_DAY: u8 = 0x7f;
/// The time of day missions reset, in seconds after midnight UTC. The records
/// give only weekdays. Noon UTC is what is reported of the live game.
const RESET_TIME: i64 = 12 * 3_600;

/// The weekdays of one repeat interval, Sunday in the lowest bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub resets: u8,
    pub playable: u8,
}

/// The stretch of time between two resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: i64,
    pub length: i64,
}

/// The game day `now` falls in, counted from 1970. It begins at the reset.
fn game_day(now: i64) -> i64 {
    (now - RESET_TIME).div_euclid(DAY)
}

/// The weekday bit of a game day. The first of January 1970 was a Thursday.
fn weekday_bit(day: i64) -> u8 {
    1 << (day + 4).rem_euclid(7)
}

impl Interval {
    /// The reset period `now` falls in. `None` when it never resets.
    pub fn period(self, now: i64) -> Option<Period> {
        let today = game_day(now);
        let resets = |day: &i64| self.resets & weekday_bit(*day) != 0;
        let from = (today - 6..=today).rev().find(resets)?;
        let to = (today + 1..=today + 7).find(resets)?;
        Some(Period {
            start: from * DAY + RESET_TIME,
            length: (to - from) * DAY,
        })
    }

    /// Whether its missions can be taken on the game day `now` falls in.
    pub fn is_playable(self, now: i64) -> bool {
        self.playable & weekday_bit(game_day(now)) != 0
    }

    /// Whether the finished mission `quest` may be taken again at `now`, when
    /// each period allows `amount` finishes. An amount below 1 counts as 1.
    pub fn allows(self, log: &Log, quest: u64, amount: usize, now: i64) -> bool {
        self.is_playable(now)
            && self
                .period(now)
                .is_none_or(|p| log.finishes_in(quest, now, p.start, p.length) < amount.max(1))
    }
}

/// Every repeat interval of the install.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Intervals(HashMap<i64, Interval>);

impl Intervals {
    pub fn read(fields: &Fields) -> Intervals {
        let masks = |id: u64| -> HashMap<i64, u8> {
            let map = fields.fields.iter().find(|f| f.id == id).map(|f| &f.value);
            let Some(Value::Map(entries)) = map else {
                return HashMap::new();
            };
            entries
                .iter()
                .filter_map(|(k, v)| match (k, v) {
                    (Value::Int(k), Value::Int(v)) => Some((*k, (*v & 0x7f) as u8)),
                    _ => None,
                })
                .collect()
        };
        let playable = masks(PLAYABLE_DAYS);
        Intervals(
            masks(RESET_DAYS)
                .into_iter()
                .map(|(id, resets)| {
                    let playable = playable.get(&id).copied().unwrap_or(EVERY_DAY);
                    (id, Interval { resets, playable })
                })
                .collect(),
        )
    }

    pub fn from_list(list: &[(i64, Interval)]) -> Intervals {
        Intervals(list.iter().copied().collect())
    }

    pub fn get(&self, id: i64) -> Option<Interval> {
        self.0.get(&id).copied()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: u64 = 0xe000_0000_0000_0007;
    const DAILY: Interval = Interval {
        resets: 0x7f,
        playable: 0x7f,
    };
    const WEEKLY: Interval = Interval {
        resets: 4,
        playable: 0x7f,
    };
    /// Tuesday the sixth of January 2026, 12:00 UTC.
    const TUESDAY_NOON: i64 = 1_767_700_800;
    const HOUR: i64 = 3_600;

    fn finished_at(times: &[i64]) -> Log {
        let mut log = Log::default();
        for t in times {
            log.set_clock(*t);
            if !log.retake(Q) {
                log.take(Q);
            }
            log.finish(Q);
        }
        log
    }

    #[test]
    fn a_daily_mission_returns_at_the_next_noon() {
        let mut log = finished_at(&[TUESDAY_NOON - HOUR]);
        log.set_clock(TUESDAY_NOON - 1);
        assert!(!DAILY.allows(&log, Q, 1, TUESDAY_NOON - 1));
        assert!(DAILY.allows(&log, Q, 1, TUESDAY_NOON));
        // The same after the game was closed for a while.
        let (log, _) = Log::from_text(&log.to_text());
        assert!(DAILY.allows(&log, Q, 1, TUESDAY_NOON + 40 * DAY));
    }

    #[test]
    fn a_weekly_mission_returns_on_the_weekday_the_data_names() {
        let log = finished_at(&[TUESDAY_NOON]);
        assert!(!WEEKLY.allows(&log, Q, 1, TUESDAY_NOON + 7 * DAY - 1));
        assert!(WEEKLY.allows(&log, Q, 1, TUESDAY_NOON + 7 * DAY));
        // Finished an hour before the reset, it is free an hour later.
        let log = finished_at(&[TUESDAY_NOON - HOUR]);
        assert!(WEEKLY.allows(&log, Q, 1, TUESDAY_NOON));
        let friday = Interval {
            resets: 32,
            playable: 32,
        };
        assert!(!friday.is_playable(TUESDAY_NOON));
        assert!(friday.is_playable(TUESDAY_NOON + 3 * DAY));
        assert_eq!(
            friday.period(TUESDAY_NOON).map(|p| p.start),
            Some(TUESDAY_NOON - 4 * DAY)
        );
    }

    #[test]
    fn an_amount_above_one_allows_that_many_in_a_period() {
        let log = finished_at(&[TUESDAY_NOON, TUESDAY_NOON + HOUR]);
        let now = TUESDAY_NOON + 2 * HOUR;
        assert!(WEEKLY.allows(&log, Q, 3, now));
        assert!(!WEEKLY.allows(&log, Q, 2, now));
    }

    #[test]
    fn a_clock_moved_back_neither_frees_nor_blocks_for_good() {
        let mut log = finished_at(&[TUESDAY_NOON + 30 * DAY]);
        // The clock was a month ahead and is put right.
        assert!(log.set_clock(TUESDAY_NOON - 1));
        assert!(!DAILY.allows(&log, Q, 1, TUESDAY_NOON - 1));
        // Passing the next reset right after gives no extra finish.
        log.set_clock(TUESDAY_NOON + 1);
        assert!(!DAILY.allows(&log, Q, 1, TUESDAY_NOON + 1));
        // The wait is one period, also when the game is closed meanwhile.
        let (mut log, _) = Log::from_text(&log.to_text());
        let later = TUESDAY_NOON + DAY;
        log.set_clock(later);
        assert!(DAILY.allows(&log, Q, 1, later));
        // The new finish counts by itself.
        assert!(log.retake(Q));
        log.finish(Q);
        assert!(!DAILY.allows(&log, Q, 1, later + HOUR));
        assert!(DAILY.allows(&log, Q, 1, later + DAY));
    }

    #[test]
    fn the_record_gives_the_weekdays() {
        let map = |id, entries: &[(i64, i64)]| fmt_swtor::gom::fields::Field {
            id,
            kind: 0,
            value: Value::Map(
                entries
                    .iter()
                    .map(|(k, v)| (Value::Int(*k), Value::Int(*v)))
                    .collect(),
            ),
        };
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                map(RESET_DAYS, &[(-5, 4), (8, 127)]),
                map(PLAYABLE_DAYS, &[(-5, 127)]),
            ],
        };
        let intervals = Intervals::read(&fields);
        assert_eq!(intervals.get(-5), Some(WEEKLY));
        assert_eq!(intervals.get(8), Some(DAILY));
        assert_eq!(intervals.get(1), None);
    }
}
