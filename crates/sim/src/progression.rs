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
        assert!(
            world
                .events
                .contains(&Event::LevelUp { who: id, level: 2 })
        );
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

        assert_eq!(ev, Event::LevelUp { who: EntityId(7), level: 11 });
        assert_eq!(unit.level, 11);
        assert_eq!(unit.hp, unit.max_hp);
        assert_eq!(unit.resource.current, 0);
    }
}
