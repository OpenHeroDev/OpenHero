//! A simple autopilot for the player's character, so a fight can be watched
//! without input. It is the viewer's Autoplay option.
//!
//! Each tick the autopilot keeps the player's target while that target is
//! alive and hostile, and otherwise picks the nearest hostile unit within
//! [`SEEK_CM`]. It uses the ability the player's rotation suggests when the
//! world allows it, and otherwise the basic attack. When neither can be used
//! because the target is too far away, it walks the player toward the
//! target until the target is within 85% of the suggested ability's reach.
//! It acts through the same intents a player's input makes, so it obeys the
//! same rules: the global cooldown, casts, range and stuns.

use crate::{World, dist2, isqrt};
use play::{AbilityId, EntityId};

/// How far the autopilot looks for a new target, in centimetres (40 m).
pub const SEEK_CM: i32 = 4_000;

/// What the autopilot does this tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Plan {
    /// The target the player should have, or `None` when there is no foe
    /// to fight.
    pub target: Option<EntityId>,
    /// The direction to walk in the world's plane, as a unit vector, or
    /// `None` to stand still.
    pub heading: Option<(f32, f32)>,
    /// The ability to use on the target this tick.
    pub ability: Option<AbilityId>,
}

/// The plan for `me` this tick. `suggested` is what the player's rotation
/// suggests, and `basic` is the player's basic attack.
pub fn plan(w: &World, me: EntityId, suggested: Option<AbilityId>, basic: AbilityId) -> Plan {
    let Some(unit) = w.unit(me) else {
        return Plan::default();
    };
    if !unit.alive() {
        return Plan::default();
    }
    let hostile = |id: EntityId| w.unit(id).is_some_and(|u| u.alive() && unit.opposes(u));
    let target = unit.target.filter(|t| hostile(*t)).or_else(|| {
        w.units
            .iter()
            .filter(|u| u.alive() && unit.opposes(u))
            .map(|u| (dist2(u.position, unit.position), u.id))
            .filter(|(d, _)| *d <= (SEEK_CM as i64).pow(2))
            .min()
            .map(|(_, id)| id)
    });
    let Some(t) = target else {
        return Plan::default();
    };
    let mut plan = Plan {
        target: Some(t),
        ..Plan::default()
    };
    // A cast in progress is left alone: moving would break it.
    if unit.caster.activating.is_some() {
        return plan;
    }
    // The rotation's view reads the player's current target, so a target
    // picked this tick is only used from the next one.
    if unit.target == Some(t) {
        plan.ability = suggested
            .into_iter()
            .chain([basic])
            .find(|a| w.check(me, *a, Some(t)).is_ok());
    }
    if plan.ability.is_some() {
        return plan;
    }
    let reach = suggested
        .and_then(|a| w.ability(a))
        .map(|d| w.reach_of(me, d))
        .filter(|r| *r > 0)
        .or_else(|| w.ability(basic).map(|d| w.reach_of(me, d)))
        .unwrap_or(0);
    let approach = (reach * 85 / 100).max(50);
    let foe = w.unit(t).unwrap();
    let goal = foe.position;
    if !unit.reaches(foe, approach) {
        let (dx, dy) = (
            (goal[0] - unit.position[0]) as i64,
            (goal[1] - unit.position[1]) as i64,
        );
        let length = isqrt(dx * dx + dy * dy).max(1) as f32;
        plan.heading = Some((dx as f32 / length, dy as f32 / length));
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{BASIC_ATTACK, PLAYER, demo_world};
    use crate::{Intent, Unit};
    use play::rotation::ability;

    /// The demo arena with only one foe, standing `distance` cm north of
    /// the player.
    fn one_foe(distance: i32) -> World {
        let (mut w, _) = demo_world();
        w.units.retain(|u| u.id == PLAYER);
        let mut foe = Unit::new(EntityId(50), 60_000, [0, distance, 0], true);
        foe.speed = 0;
        w.units.push(foe);
        w
    }

    #[test]
    fn it_picks_the_nearest_foe_then_walks_into_reach() {
        let w = one_foe(2_000);
        let basic = ability(BASIC_ATTACK);
        let first = plan(&w, PLAYER, None, basic);
        assert_eq!(first.target, Some(EntityId(50)));
        assert_eq!(first.ability, None);
        let (x, y) = first.heading.unwrap();
        assert!(x.abs() < 1e-3 && (y - 1.0).abs() < 1e-3);
    }

    #[test]
    fn it_attacks_a_target_in_reach_and_ignores_far_foes() {
        let mut w = one_foe(300);
        let basic = ability(BASIC_ATTACK);
        w.step(&[(PLAYER, Intent::SetTarget(Some(EntityId(50))))]);
        let p = plan(&w, PLAYER, None, basic);
        assert_eq!(p.ability, Some(basic));
        assert_eq!(p.heading, None);
        let far = one_foe(SEEK_CM + 500);
        assert_eq!(plan(&far, PLAYER, None, basic), Plan::default());
    }
}
