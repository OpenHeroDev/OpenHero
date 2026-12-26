//! Level sync: an area can hold a character to a lower level than their own.
//!
//! The limit is the install's (`known::AreaInfos`). A character at or under
//! it is unchanged. Over it, their base stats, rating curves, base health and
//! standard damage and healing are read at the area's level, and their gear
//! is held to a premium item's rating at that level. What they have learned,
//! their experience and their loot stay at their own level.
//!
//! The scaling follows what the emulator (swtor-dx12-emu) worked out from
//! live play. It is an estimate for gear better than premium, for which the
//! live game gives something more ([verify]).

use crate::combat::Tables;
use fmt_swtor::gom::known::{self, ItemGrade};

/// The stats level sync lowers on an item, by `modStatData` id: Endurance,
/// Presence, Mastery, Power, Critical, Defense and Absorption, as the live
/// game's own shift names them, and the Force and tech power of a weapon,
/// which follow its table. Accuracy, Alacrity and Shield Rating keep their
/// values.
const LOWERED: [i64; 9] = [
    5,
    6,
    414,
    155,
    156,
    163,
    160,
    known::STAT_FORCE_POWER,
    known::STAT_TECH_POWER,
];

/// One worn item, or one modification in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WornPart {
    pub grade: ItemGrade,
    /// Stat id and value.
    pub stats: Vec<(i64, f32)>,
    /// The armour weight and slot of an armour piece.
    pub armour: Option<(i64, i64)>,
}

/// What a character wears, as the combat numbers read it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerGear {
    pub parts: Vec<WornPart>,
    /// The worn armour's total rating.
    pub armor_rating: u32,
}

impl PlayerGear {
    /// Every stat the gear carries, one entry per item and stat.
    pub fn stats(&self) -> impl Iterator<Item = (i64, f32)> + '_ {
        self.parts
            .iter()
            .flat_map(|part| part.stats.iter().copied())
    }

    /// The gear held to the item rating `limit`. Nothing gets better.
    pub fn limited(&self, tables: &Tables, limit: i64) -> PlayerGear {
        let mut lost_armour = 0;
        let parts = self
            .parts
            .iter()
            .map(|part| {
                let grade = tables.item_ratings.limited(part.grade, limit);
                if grade == part.grade {
                    return part.clone();
                }
                if let Some((weight, slot)) = part.armour {
                    // The inventory counted the piece at its item rating;
                    // the lowered one is read at its item level.
                    let piece = |level| {
                        tables
                            .armor
                            .piece_rating(weight, grade.quality, level, slot)
                            .unwrap_or(0)
                    };
                    let counted = piece(part.grade.rating.unwrap_or(part.grade.item_level).max(1));
                    lost_armour += (counted - piece(grade.item_level)).max(0);
                }
                let share = stat_share(tables, part.grade, limit);
                WornPart {
                    grade,
                    stats: part
                        .stats
                        .iter()
                        .map(|&(stat, value)| match LOWERED.contains(&stat) {
                            true => (stat, value * share),
                            false => (stat, value),
                        })
                        .collect(),
                    armour: part.armour,
                }
            })
            .collect();
        PlayerGear {
            parts,
            armor_rating: (i64::from(self.armor_rating) - lost_armour).max(0) as u32,
        }
    }
}

/// How much of a stat is left on an item held to the rating `limit`: the
/// stat one step of the game's rating curve buys at each rating.
fn stat_share(tables: &Tables, grade: ItemGrade, limit: i64) -> f32 {
    let buys = |rating| tables.rating.at(rating).map(|step| step.stat);
    let own = tables.item_ratings.rating_of(grade).and_then(buys);
    match (own, buys(limit)) {
        (Some(own), Some(held)) if own > 0.0 => (held / own).clamp(0.0, 1.0),
        _ => 1.0,
    }
}

/// The item rating a character's gear is held to: none unless they fight
/// under their own level.
pub fn gear_limit(tables: &Tables, level: u8, combat_level: u8) -> Option<i64> {
    (combat_level < level)
        .then(|| tables.item_ratings.sync_limit(combat_level))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Premium items at levels 10 and 80 rate 40 and 320, and a rating buys
    /// as many points as its own number.
    fn tables() -> Tables {
        let steps = (1..=400)
            .map(|rating| known::RatingStep {
                stat: rating as f32,
                ..Default::default()
            })
            .collect();
        Tables {
            rating: known::RatingTable { steps },
            item_ratings: known::ItemRatings {
                by_level: [((10, 3), 40), ((80, 3), 320)].into(),
                to_level: [((3, 40), 10), ((3, 320), 80)].into(),
            },
            armor: known::ArmorTable {
                by_weight: vec![(
                    known::ARMOR_LIGHT,
                    vec![(3, vec![(10, vec![(7, 25)]), (80, vec![(7, 900)])])],
                )],
            },
            ..Default::default()
        }
    }

    fn chest(item_level: i64, rating: i64) -> WornPart {
        WornPart {
            grade: ItemGrade {
                quality: 3,
                item_level,
                rating: Some(rating),
            },
            // Endurance, Alacrity.
            stats: vec![(5, 800.0), (255, 80.0)],
            armour: Some((known::ARMOR_LIGHT, 7)),
        }
    }

    #[test]
    fn only_a_character_over_the_limit_has_their_gear_held_down() {
        let tables = tables();
        assert_eq!(gear_limit(&tables, 80, 10), Some(40));
        assert_eq!(gear_limit(&tables, 10, 10), None);
        assert_eq!(gear_limit(&tables, 80, 80), None);
        // No table row: nothing to hold the gear to.
        assert_eq!(gear_limit(&tables, 80, 11), None);
    }

    #[test]
    fn gear_over_the_limit_loses_stats_and_armour_and_the_rest_keeps_them() {
        let tables = tables();
        let gear = PlayerGear {
            parts: vec![chest(80, 320)],
            armor_rating: 1_000,
        };
        let held = gear.limited(&tables, 40);
        // An eighth of the Endurance, and all of the Alacrity.
        assert_eq!(held.stats().collect::<Vec<_>>(), [(5, 100.0), (255, 80.0)]);
        // The piece drops from 900 to 25; the other 100 is untouched.
        assert_eq!(held.armor_rating, 125);

        let low = PlayerGear {
            parts: vec![chest(10, 40)],
            armor_rating: 25,
        };
        assert_eq!(low.limited(&tables, 40), low);
    }
}
