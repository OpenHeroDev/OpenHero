//! Character progression helpers: stat recalculation and full restoration on level-up.

use swtor_prep::stats::{Curves, Ratings, Sheet};

use crate::resolve::stats_from_sheet;
use crate::{Event, Unit};

/// Restores `unit`'s health to 100% of `max_hp` and its class resource pool to
/// 100% capacity (`0` for inverted pools such as Heat, `max` for all others).
pub fn restore_unit_full(unit: &mut Unit) {
    unit.hp = unit.max_hp;
    unit.resource.current = if unit.resource.inverted {
        0
    } else {
        unit.resource.max
    };
    unit.resource_debt = 0;
}

/// Applies a recalculated [`Sheet`] for `new_level` onto `unit`, restores HP
/// and class resource to 100%, and returns the [`Event::LevelUp`] event.
pub fn apply_level_up_sheet(unit: &mut Unit, new_level: u8, sheet: &Sheet) -> Event {
    let level = new_level.max(1);
    unit.level = level;
    unit.stats = stats_from_sheet(sheet);
    unit.max_hp = ((sheet.max_health.round() as i64).max(1)) * 100;
    unit.pace = u32::from(sheet.pace_percent);
    restore_unit_full(unit);
    Event::LevelUp {
        who: unit.id,
        level,
    }
}

/// Recalculates `unit`'s stats from `ratings` and `curves` at `new_level`,
/// restores HP and class resource to 100%, and returns [`Event::LevelUp`].
pub fn recalculate_stats_and_restore(
    unit: &mut Unit,
    new_level: u8,
    ratings: &Ratings,
    curves: &Curves,
) -> Event {
    let level = new_level.max(1);
    let leveled_ratings = Ratings { level, ..*ratings };
    let sheet = swtor_prep::stats::sheet(&leveled_ratings, curves);
    apply_level_up_sheet(unit, level, &sheet)
}

/// Player-selectable XP rate multiplier (`1x`, `2x`, or `12x Class Story`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum XpRateMultiplier {
    #[default]
    OneX,
    TwoX,
    TwelveXClassStory,
}

impl XpRateMultiplier {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "2" | "2x" => Self::TwoX,
            "12" | "12x" | "12x_class_story" | "12x class story" => Self::TwelveXClassStory,
            _ => Self::OneX,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OneX => "1x",
            Self::TwoX => "2x",
            Self::TwelveXClassStory => "12x_class_story",
        }
    }

    pub fn factor(self, is_class_story: bool) -> f32 {
        match self {
            Self::OneX => 1.0,
            Self::TwoX => 2.0,
            Self::TwelveXClassStory => {
                if is_class_story {
                    12.0
                } else {
                    1.0
                }
            }
        }
    }

    pub fn apply(self, base_xp: u32, is_class_story: bool) -> u32 {
        let scaled = (f64::from(base_xp) * f64::from(self.factor(is_class_story))).round();
        scaled.clamp(0.0, f64::from(u32::MAX)) as u32
    }
}

/// The level SWTOR's subscriber experience bonus starts at, as players report.
const SUBSCRIBER_XP_LEVEL: u8 = 20;

/// `xp` with the 20% more that SWTOR gives subscribers, for a character of
/// `level`.
pub fn with_subscriber_bonus(xp: u32, level: u8) -> u32 {
    if level < SUBSCRIBER_XP_LEVEL {
        return xp;
    }
    let raised = (u64::from(xp) * 6 + 2) / 5;
    u32::try_from(raised).unwrap_or(u32::MAX)
}

/// Seconds of rest that build one whole level of rested experience, in a rest
/// area: twice as fast as [`AWAY_SECS_PER_LEVEL`]. From the emulator.
pub const REST_SECS_PER_LEVEL: f64 = 4.0 * 86_400.0;
/// The same for a character left outside a rest area while nobody plays them.
/// From the emulator, and players report about an eighth of a level a day.
pub const AWAY_SECS_PER_LEVEL: f64 = 8.0 * 86_400.0;

/// `reserve` after `secs` of rest at `secs_per_level`, no higher than the
/// `needed` experience of the current level. One frame of rest is worth far
/// less than a point, so what does not make a whole one is kept in `part`.
pub fn rested_after(
    reserve: u32,
    part: &mut f64,
    needed: u32,
    secs: f64,
    secs_per_level: f64,
) -> u32 {
    if reserve >= needed || secs <= 0.0 {
        return reserve;
    }
    let gain = *part + f64::from(needed) * secs / secs_per_level;
    let whole = gain.floor().min(f64::from(u32::MAX));
    *part = gain - whole;
    reserve.saturating_add(whole as u32).min(needed)
}

/// `reserve` after `secs` in which nobody played the character, who was left
/// in a rest area or not.
pub fn rested_while_away(reserve: u32, needed: u32, secs: u64, in_rest_area: bool) -> u32 {
    let rate = if in_rest_area {
        REST_SECS_PER_LEVEL
    } else {
        AWAY_SECS_PER_LEVEL
    };
    rested_after(reserve, &mut 0.0, needed, secs as f64, rate)
}

/// Externalized XP-to-next-level curve (`1..=80`) parsed from
/// `data/combat/progression.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressionTable {
    pub default_rate: &'static str,
    pub xp_to_next: [u32; 80],
}

impl Default for ProgressionTable {
    /// The curve OpenHero ships with.
    fn default() -> Self {
        let empty = Self {
            default_rate: "1x",
            xp_to_next: [0; 80],
        };
        empty
            .with_lines(include_str!("../../../data/combat/progression.txt"))
            .expect("the shipped progression table is valid")
    }
}

impl ProgressionTable {
    /// Parses `data/combat/progression.txt`. A level it leaves out keeps the
    /// shipped cost.
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::default().with_lines(text)
    }

    fn with_lines(self, text: &str) -> Result<Self, String> {
        let mut table = self;
        let mut seen_levels = 0usize;
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(kind) = parts.next() else {
                continue;
            };
            match kind {
                "rate_default" => {
                    if let Some(rate) = parts.next() {
                        table.default_rate = XpRateMultiplier::parse(rate).as_str();
                    }
                }
                "level" => {
                    let lvl_str = parts.next().ok_or("missing level number")?;
                    let xp_str = parts.next().ok_or("missing xp_to_next value")?;
                    let lvl: usize = lvl_str
                        .parse()
                        .map_err(|e| format!("invalid level {lvl_str}: {e}"))?;
                    if !(1..=80).contains(&lvl) {
                        return Err(format!("level out of range 1..=80: {lvl}"));
                    }
                    let xp: u32 = xp_str
                        .parse()
                        .map_err(|e| format!("invalid xp {xp_str}: {e}"))?;
                    table.xp_to_next[lvl - 1] = xp;
                    seen_levels += 1;
                }
                _ => return Err(format!("unknown progression directive: {kind}")),
            }
        }
        if seen_levels == 0 {
            return Err("progression table contained no level entries".into());
        }
        Ok(table)
    }

    /// Loads `data/combat/progression.txt` from disk, falling back to
    /// [`Self::default`] when absent.
    pub fn load_default() -> Self {
        std::fs::read_to_string("data/combat/progression.txt")
            .ok()
            .and_then(|s| Self::parse(&s).ok())
            .unwrap_or_default()
    }

    /// [`Self::load_default`], read once a run.
    pub fn shared() -> &'static Self {
        static TABLE: std::sync::OnceLock<ProgressionTable> = std::sync::OnceLock::new();
        TABLE.get_or_init(Self::load_default)
    }

    /// Experience required to advance from `level` to `level + 1` (`0` at 80).
    pub fn xp_needed(&self, level: u8) -> u32 {
        if !(1..=80).contains(&level) {
            return 0;
        }
        self.xp_to_next[usize::from(level - 1)]
    }
}

/// SWTOR Light/Dark alignment rank thresholds (I through V).
pub const ALIGNMENT_THRESHOLDS: [i64; 5] = [300, 2_000, 4_000, 6_750, 10_000];

/// Force alignment rank (`Neutral`, `Light(1..=5)`, or `Dark(1..=5)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignmentRank {
    Neutral,
    Light(u8),
    Dark(u8),
}

impl AlignmentRank {
    pub fn tier_id(self) -> i64 {
        match self {
            Self::Neutral => 0,
            Self::Light(n) => i64::from(n),
            Self::Dark(n) => -i64::from(n),
        }
    }

    pub fn label(self) -> String {
        const ROMAN: [&str; 5] = ["I", "II", "III", "IV", "V"];
        match self {
            Self::Neutral => "Neutral".to_string(),
            Self::Light(n) => format!("Light {}", ROMAN[usize::from(n.clamp(1, 5) - 1)]),
            Self::Dark(n) => format!("Dark {}", ROMAN[usize::from(n.clamp(1, 5) - 1)]),
        }
    }
}

/// Computes the [`AlignmentRank`] for `light_points` and `dark_points`.
pub fn alignment_rank(light_points: i64, dark_points: i64) -> AlignmentRank {
    let net = light_points - dark_points;
    let reached = ALIGNMENT_THRESHOLDS
        .iter()
        .take_while(|&&t| net.abs() >= t)
        .count() as u8;
    if reached == 0 {
        AlignmentRank::Neutral
    } else if net >= 0 {
        AlignmentRank::Light(reached)
    } else {
        AlignmentRank::Dark(reached)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntityId, World};
    use swtor_prep::combat::Pool;

    #[test]
    fn level_up_recalculates_stats_and_restores_hp_and_standard_resource() {
        let mut world = World::default();
        let id = EntityId(1);
        let mut unit = Unit::new(id, 10_000, [0, 0, 0], false);
        unit.level = 1;
        unit.hp = 2_500; // 25% HP
        unit.resource = Pool::new(2_000, 10_000, 500, 0); // 20% Energy/Force
        world.units.push(unit);

        let mut curves = Curves::level_50();
        curves.base_health = 140.0;
        let ratings = Ratings {
            level: 2,
            endurance: 15.0,
            mastery: 25.0,
            power: 10.0,
            ..Ratings::default()
        };

        assert!(world.level_up_unit(id, 2, &ratings, &curves));

        let updated = world.unit(id).expect("unit exists");
        assert_eq!(updated.level, 2);
        // 140 base + 15 * 10 endurance = 290 HP = 29,000 centi.
        assert_eq!(updated.max_hp, 29_000);
        assert_eq!(updated.hp, updated.max_hp);
        assert_eq!(updated.resource.current, updated.resource.max);
        assert!(updated.stats.bonus_damage > 0);
        assert!(world.events.contains(&Event::LevelUp { who: id, level: 2 }));
    }

    #[test]
    fn level_up_restores_inverted_heat_pool_to_zero_heat() {
        let mut unit = Unit::new(EntityId(7), 20_000, [0, 0, 0], false);
        unit.level = 10;
        unit.hp = 1_000;
        unit.resource = Pool::new(8_500, 10_000, -500, 0).inverted(); // 85% heat

        let curves = Curves::level_50();
        let ratings = Ratings {
            level: 11,
            endurance: 40.0,
            ..Ratings::default()
        };
        let ev = recalculate_stats_and_restore(&mut unit, 11, &ratings, &curves);

        assert_eq!(
            ev,
            Event::LevelUp {
                who: EntityId(7),
                level: 11
            }
        );
        assert_eq!(unit.level, 11);
        assert_eq!(unit.hp, unit.max_hp);
        assert_eq!(unit.resource.current, 0);
    }

    #[test]
    fn subscribers_earn_a_fifth_more_from_level_20() {
        assert_eq!(with_subscriber_bonus(1_000, 19), 1_000);
        assert_eq!(with_subscriber_bonus(1_000, 20), 1_200);
        assert_eq!(with_subscriber_bonus(3, 80), 4);
        assert_eq!(with_subscriber_bonus(u32::MAX, 80), u32::MAX);
    }

    #[test]
    fn rest_builds_up_frame_by_frame_to_one_level() {
        // An hour at 64 frames a second, each worth a tiny part of a point.
        let (mut reserve, mut part) = (0, 0.0);
        for _ in 0..3600 * 64 {
            reserve = rested_after(reserve, &mut part, 9_600, 1.0 / 64.0, REST_SECS_PER_LEVEL);
        }
        // 9,600 points in 96 hours.
        assert!((99..=100).contains(&reserve), "{reserve}");
        let full = rested_after(reserve, &mut part, 9_600, 1e9, REST_SECS_PER_LEVEL);
        assert_eq!(full, 9_600);
        // The next level needs more, so there is room again.
        let more = rested_after(full, &mut part, 12_000, 86_400.0, REST_SECS_PER_LEVEL);
        assert_eq!(more, 12_000);
    }

    #[test]
    fn time_away_rests_a_character_faster_in_a_rest_area() {
        const DAY: u64 = 86_400;
        assert_eq!(rested_while_away(0, 8_000, DAY, false), 1_000);
        assert_eq!(rested_while_away(0, 8_000, DAY, true), 2_000);
        assert_eq!(rested_while_away(500, 8_000, DAY, false), 1_500);
        assert_eq!(rested_while_away(0, 8_000, 30 * DAY, false), 8_000);
        assert_eq!(rested_while_away(70, 8_000, 0, true), 70);
        // The level cap needs nothing, and gives nothing.
        assert_eq!(rested_while_away(0, 0, DAY, true), 0);
    }

    #[test]
    fn progression_table_and_xp_rate_multipliers() {
        let table = ProgressionTable::parse(include_str!("../../../data/combat/progression.txt"))
            .expect("valid progression.txt");
        // Costs the live game sent.
        for (level, cost) in [(1, 805), (4, 5_270), (19, 61_540), (56, 799_170)] {
            assert_eq!(table.xp_needed(level), cost, "level {level}");
        }
        assert!((1..79).all(|l| table.xp_needed(l) < table.xp_needed(l + 1)));
        assert_eq!(table.xp_needed(80), 0);
        // A file that sets one level keeps the shipped cost of the rest.
        let edited = ProgressionTable::parse("level 1 10").unwrap();
        assert_eq!((edited.xp_needed(1), edited.xp_needed(4)), (10, 5_270));

        assert_eq!(XpRateMultiplier::OneX.apply(100, false), 100);
        assert_eq!(XpRateMultiplier::TwoX.apply(100, false), 200);
        assert_eq!(XpRateMultiplier::TwelveXClassStory.apply(100, true), 1_200);
        assert_eq!(XpRateMultiplier::TwelveXClassStory.apply(100, false), 100);
    }

    #[test]
    fn light_and_dark_alignment_rank_transitions() {
        assert_eq!(alignment_rank(0, 0), AlignmentRank::Neutral);
        assert_eq!(alignment_rank(299, 0), AlignmentRank::Neutral);
        assert_eq!(alignment_rank(300, 0), AlignmentRank::Light(1));
        assert_eq!(alignment_rank(2_000, 0), AlignmentRank::Light(2));
        assert_eq!(alignment_rank(4_000, 0), AlignmentRank::Light(3));
        assert_eq!(alignment_rank(6_750, 0), AlignmentRank::Light(4));
        assert_eq!(alignment_rank(10_000, 0), AlignmentRank::Light(5));
        assert_eq!(alignment_rank(0, 300), AlignmentRank::Dark(1));
        assert_eq!(alignment_rank(0, 2_000), AlignmentRank::Dark(2));
        assert_eq!(alignment_rank(0, 4_000), AlignmentRank::Dark(3));
        assert_eq!(alignment_rank(0, 6_750), AlignmentRank::Dark(4));
        assert_eq!(alignment_rank(0, 10_000), AlignmentRank::Dark(5));
        assert_eq!(AlignmentRank::Dark(4).label(), "Dark IV");
        assert_eq!(AlignmentRank::Light(5).tier_id(), 5);
    }
}
