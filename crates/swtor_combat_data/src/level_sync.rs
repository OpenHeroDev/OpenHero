//! Level sync and bolster: an area can have a character fight at another
//! level than their own.
//!
//! An area can set a highest level (`known::AreaInfos`), and so can the mode
//! a flashpoint is played in. The mode can also raise a lower character
//! (`phase_modes::PhaseModes`). A character's base stats, rating curves, base
//! health and standard damage and healing are then read at the level they
//! fight at. Their gear counts as premium gear of that level: better gear is
//! held down to it, and a raised character's weaker gear is lifted up to it.
//! What they have learned, their experience and their loot stay at their own
//! level.
//!
//! The lowering follows what the emulator (swtor-dx12-emu) worked out from
//! live play. It is an estimate for gear better than premium, for which the
//! live game gives something more ([verify]). The lifting is a guess that
//! mirrors it. The client only shows that a raised character's stats are to
//! be raised, not by how much ([verify]).

use crate::combat::Tables;
use crate::conditions::Place;
use fmt_swtor::gom::known::{self, ItemGrade};
use fmt_swtor::gom::phase_modes::{self, ModeLevels, PhaseMode, PhaseModes};
use swtor_world::catalog::PrototypeSource;

/// The mode the area `area_id` is played in, or `None` where there are no
/// modes. OpenHero is played alone, so every flashpoint and uprising runs in
/// its story mode. This is the one place that chooses, but the choice of a
/// flashpoint's enemies (`swtor_world::catalog::entity_rows`) counts on it: it
/// always takes the story mode's.
pub fn mode_of(area_id: u64) -> Option<PhaseMode> {
    (Place::of(area_id) == Some(Place::Flashpoint)).then_some(PhaseMode::Story)
}

/// The levels an area lets characters fight at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FightLevels {
    /// A lower character is raised to this level.
    pub floor: Option<u8>,
    /// A higher character is held to this level.
    pub cap: Option<u8>,
}

impl FightLevels {
    /// The levels in the area whose folder is `area_id`, from its own row in
    /// `areas` and the mode it is played in.
    pub fn of(source: &dyn PrototypeSource, areas: &known::AreaInfos, area_id: &str) -> Self {
        let mode = area_id
            .trim()
            .parse::<u64>()
            .ok()
            .and_then(|id| mode_levels(source, id, mode_of(id)?))
            .unwrap_or_default();
        Self::with_mode(areas.level_sync(area_id), mode)
    }

    /// The two limits together: the lower one holds. No character fights over
    /// the highest level there is, though some modes name a higher one.
    fn with_mode(area_cap: Option<u8>, mode: ModeLevels) -> Self {
        FightLevels {
            floor: mode.bolster.map(|l| l.min(crate::arsenal::MAX_LEVEL)),
            cap: [area_cap, mode.sync].into_iter().flatten().min(),
        }
    }

    /// The level a character of `level` fights at. The cap comes last.
    pub fn at(self, level: u8) -> u8 {
        let raised = self.floor.map_or(level, |floor| level.max(floor));
        self.cap.map_or(raised, |cap| raised.min(cap)).max(1)
    }
}

/// What `mode` of the phase that fills the area does to a character's level.
fn mode_levels(source: &dyn PrototypeSource, area_id: u64, mode: PhaseMode) -> Option<ModeLevels> {
    let instances = source.fields_by_name(phase_modes::PHASE_INSTANCES).ok()?;
    let phase = phase_modes::phase_of_area(&instances, area_id)?;
    let record = source.fields_by_id(phase).ok()?;
    Some(PhaseModes::from_fields(&record).levels(mode))
}

/// The stats a level shift changes on an item, by `modStatData` id: Endurance,
/// Presence, Mastery, Power, Critical, Defense and Absorption, as the live
/// game's own shift names them, and the Force and tech power of a weapon,
/// which follow its table. Accuracy, Alacrity and Shield Rating keep their
/// values.
const SHIFTED: [i64; 9] = [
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

    /// The gear as it counts under `shift`.
    pub fn shifted(&self, tables: &Tables, shift: GearShift) -> PlayerGear {
        let mut armour_change = 0;
        let parts = self
            .parts
            .iter()
            .map(|part| {
                let grade = shift.grade(tables, part.grade);
                if grade == part.grade {
                    return part.clone();
                }
                if let Some((weight, slot)) = part.armour {
                    let piece = |level| {
                        tables
                            .armor
                            .piece_rating(weight, grade.quality, level, slot)
                            .unwrap_or(0)
                    };
                    let change = piece(grade.item_level) - piece(part.grade.item_level);
                    armour_change += match shift {
                        GearShift::Down(_) => change.min(0),
                        GearShift::Up(_) => change.max(0),
                    };
                }
                let share = shift.stat_share(tables, part.grade);
                WornPart {
                    grade,
                    stats: part
                        .stats
                        .iter()
                        .map(|&(stat, value)| match SHIFTED.contains(&stat) {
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
            armor_rating: (i64::from(self.armor_rating) + armour_change).max(0) as u32,
        }
    }
}

/// What fighting at another level does to worn items, with the item rating
/// they are brought to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GearShift {
    /// Better items are held down to the rating. Nothing gets better.
    Down(i64),
    /// Weaker items are lifted up to the rating. Nothing gets worse.
    Up(i64),
}

impl GearShift {
    /// What the gear of a character of `level` who fights at `combat_level`
    /// goes through: nothing at their own level.
    pub fn of(tables: &Tables, level: u8, combat_level: u8) -> Option<GearShift> {
        use std::cmp::Ordering;
        let shift = match combat_level.cmp(&level) {
            Ordering::Less => GearShift::Down,
            Ordering::Greater => GearShift::Up,
            Ordering::Equal => return None,
        };
        tables.item_ratings.sync_limit(combat_level).map(shift)
    }

    /// An item of `grade` under the shift: the same quality at the item level
    /// that has the shift's rating.
    fn grade(self, tables: &Tables, grade: ItemGrade) -> ItemGrade {
        let ratings = &tables.item_ratings;
        let rating = match self {
            GearShift::Down(limit) => return ratings.limited(grade, limit),
            GearShift::Up(rating) => rating,
        };
        if ratings.rating_of(grade).is_none_or(|own| own >= rating) {
            return grade;
        }
        // A rating the quality skips takes the item level of the step below.
        ratings
            .to_level
            .range((grade.quality, i64::MIN)..=(grade.quality, rating))
            .next_back()
            .map_or(grade, |(_, level)| ItemGrade {
                item_level: (*level).max(grade.item_level),
                rating: Some(rating),
                ..grade
            })
    }

    /// How much of a stat an item of `grade` has under the shift: the stat
    /// one step of the game's rating curve buys at each rating.
    fn stat_share(self, tables: &Tables, grade: ItemGrade) -> f32 {
        let buys = |rating| tables.rating.at(rating).map(|step| step.stat);
        let own = tables.item_ratings.rating_of(grade).and_then(buys);
        let share = |rating| match (own, buys(rating)) {
            (Some(own), Some(shifted)) if own > 0.0 => shifted / own,
            _ => 1.0,
        };
        match self {
            GearShift::Down(limit) => share(limit).clamp(0.0, 1.0),
            GearShift::Up(rating) => share(rating).max(1.0),
        }
    }

    /// The damage of the equipped weapon `record` under the shift.
    pub fn weapon_damage(
        shift: Option<GearShift>,
        source: &dyn PrototypeSource,
        tables: &Tables,
        record: &str,
    ) -> Option<known::WeaponDamage> {
        let limit = match shift {
            None => None,
            Some(GearShift::Down(limit)) => Some(limit),
            Some(up @ GearShift::Up(_)) => {
                let fields = source.fields_by_name(record).ok()?;
                let item = known::WeaponItem::from_fields(&fields)?;
                let grade = up.grade(tables, ItemGrade::from_fields(&fields));
                return tables
                    .weapon
                    .damage(item.spec, item.quality, grade.item_level);
            }
        };
        crate::arsenal::weapon_damage_for_record(source, tables, record, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::{Field, Fields, Value};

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
    fn gear_follows_a_character_away_from_their_own_level_only() {
        let tables = tables();
        assert_eq!(GearShift::of(&tables, 80, 10), Some(GearShift::Down(40)));
        assert_eq!(GearShift::of(&tables, 10, 80), Some(GearShift::Up(320)));
        assert_eq!(GearShift::of(&tables, 10, 10), None);
        assert_eq!(GearShift::of(&tables, 80, 80), None);
        // No table row: nothing to bring the gear to.
        assert_eq!(GearShift::of(&tables, 80, 11), None);
    }

    #[test]
    fn gear_over_the_limit_loses_stats_and_armour_and_the_rest_keeps_them() {
        let tables = tables();
        let gear = PlayerGear {
            parts: vec![chest(80, 320)],
            armor_rating: 1_000,
        };
        let held = gear.shifted(&tables, GearShift::Down(40));
        // An eighth of the Endurance, and all of the Alacrity.
        assert_eq!(held.stats().collect::<Vec<_>>(), [(5, 100.0), (255, 80.0)]);
        // The piece drops from 900 to 25; the other 100 is untouched.
        assert_eq!(held.armor_rating, 125);

        let low = PlayerGear {
            parts: vec![chest(10, 40)],
            armor_rating: 25,
        };
        assert_eq!(low.shifted(&tables, GearShift::Down(40)), low);
    }

    #[test]
    fn gear_under_a_raised_level_gains_stats_and_armour_and_the_rest_keeps_them() {
        let tables = tables();
        let gear = PlayerGear {
            parts: vec![chest(10, 40)],
            armor_rating: 125,
        };
        let lifted = gear.shifted(&tables, GearShift::Up(320));
        // Eight times the Endurance, and the same Alacrity.
        assert_eq!(
            lifted.stats().collect::<Vec<_>>(),
            [(5, 6_400.0), (255, 80.0)]
        );
        // The piece rises from 25 to 900; the other 100 is untouched.
        assert_eq!(lifted.armor_rating, 1_000);

        let high = PlayerGear {
            parts: vec![chest(80, 320)],
            armor_rating: 900,
        };
        assert_eq!(high.shifted(&tables, GearShift::Up(320)), high);
        assert_eq!(high.shifted(&tables, GearShift::Up(40)), high);
    }

    /// Kaon Under Siege, and a phase with the values of each mode the records
    /// have: story, veteran, master and an uprising's fourth mode.
    const KAON: u64 = 4611686059528731402;
    const KAON_PHASE: u64 = 0xe000_0000_0000_0001;

    struct Phases;

    impl PrototypeSource for Phases {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            assert_eq!(name, phase_modes::PHASE_INSTANCES);
            let rows = vec![(Value::Ref(KAON), Value::Ref(KAON_PHASE))];
            Ok(record(vec![(phase_modes::PHASE_BY_AREA, Value::Map(rows))]))
        }

        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            assert_eq!(id, KAON_PHASE);
            let fields = record(vec![
                (phase_modes::STORY_BOLSTER, Value::Int(50)),
                (
                    phase_modes::SOLO_LEVEL_SYNC,
                    Value::Int(4215506814188615784),
                ),
                (phase_modes::NORMAL_BOLSTER, Value::Int(65)),
                (
                    phase_modes::NORMAL_LEVEL_SYNC,
                    Value::Int(4218309469328357948),
                ),
                (phase_modes::HARD_BOLSTER, Value::Int(85)),
                (phase_modes::MASTER_BOLSTER, Value::Int(85)),
                (
                    phase_modes::MASTER_LEVEL_SYNC,
                    Value::Int(-2756855943444957119),
                ),
            ]);
            Ok(("phs.test".into(), fields))
        }
    }

    fn record(fields: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: fields
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        }
    }

    #[test]
    fn each_mode_raises_a_low_character_and_holds_a_high_one() {
        for (mode, low, high) in [
            (PhaseMode::Story, 50, 50),
            (PhaseMode::Normal, 65, 65),
            // The records say 85, and 80 is the highest level there is.
            (PhaseMode::Hard, 80, 80),
            (PhaseMode::Master, 80, 80),
        ] {
            let levels = mode_levels(&Phases, KAON, mode).expect("the phase");
            let levels = FightLevels::with_mode(None, levels);
            assert_eq!((levels.at(10), levels.at(80)), (low, high), "{mode:?}");
        }
    }

    #[test]
    fn a_flashpoint_uses_its_story_mode_and_other_areas_their_own_limit() {
        let areas = known::AreaInfos {
            areas: vec![known::AreaInfo {
                name: String::new(),
                id: Some(2),
                level_sync: Some(12),
            }],
        };
        let of = |id: &str| FightLevels::of(&Phases, &areas, id);
        let story = FightLevels {
            floor: Some(50),
            cap: Some(50),
        };
        assert_eq!(of(&KAON.to_string()), story);
        let planet = of("2");
        assert_eq!((planet.floor, planet.cap), (None, Some(12)));
        assert_eq!((planet.at(5), planet.at(80)), (5, 12));
        assert_eq!(of("3"), FightLevels::default());
        assert_eq!(of("not an area"), FightLevels::default());
        assert_eq!(FightLevels::default().at(0), 1);
    }

    /// The mode chosen here and the one the difficulty conditions assume.
    #[test]
    fn the_mode_is_the_one_conditions_test_for() {
        assert_eq!(mode_of(KAON).map(PhaseMode::difficulty), Some(3));
        // Korriban, and The Eternity Vault, which is an operation.
        assert_eq!(mode_of(4611686022825732973), None);
        assert_eq!(mode_of(4611686096259570491), None);
    }

    /// Every story mode in the install, and the area table's own levels.
    #[test]
    fn live_story_modes_have_these_levels() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open install");
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let table = source.fields_by_name(known::AREA_INFO_TABLE).unwrap();
        let areas = known::AreaInfos::from_fields(&table);
        for (name, id, floor, cap) in [
            ("The Esseles", "4611686033507370314", None, Some(10)),
            ("Taral V", "4611686051463571693", None, Some(32)),
            ("Maelstrom Prison", "4611686051463571770", None, Some(36)),
            ("Directive 7", "4611686056896931332", None, Some(49)),
            ("Kaon", "4611686059528731402", Some(50), Some(50)),
            ("Blood Hunt", "4611686351202427000", Some(57), Some(57)),
            ("Rishi", "4611686350943797003", None, Some(60)),
            ("Kuat Drive Yards", "4611686349195367010", Some(60), None),
            ("Star Fortress", "4611686304016374002", None, Some(65)),
            ("Umbara", "4611686307844944001", Some(70), Some(70)),
            (
                "Objective Meridian",
                "4611686309928804006",
                Some(75),
                Some(75),
            ),
            ("Ruins of Nul", "4611686359978727001", Some(80), Some(80)),
            ("An uprising", "4611686306784644000", Some(80), None),
            ("Hammer Station", "4611686189079993896", None, None),
        ] {
            let levels = FightLevels::of(&source, &areas, id);
            assert_eq!((levels.floor, levels.cap), (floor, cap), "{name}");
        }
    }
}
