//! When a lined-up action is used, and what happens to one that can't be.
//!
//! This only asks the world (`World::check_aim`); the caller sends the
//! action on as an ordinary `Intent::Use`. So a fight played by pausing and
//! lining up actions gives what the same key presses would.
//!
//! An action that can't be used yet waits, and one that never can be is
//! skipped so that it does not hold up those behind it:
//!
//! - the global cooldown, a cast, a stun or a silence: it waits as long as
//!   that lasts;
//! - moving, for an ability that a step would break off: it waits until the
//!   character stands still;
//! - a target that has fallen or gone, or an ability the character no longer
//!   has: skipped at once;
//! - a cooldown longer than [`PATIENCE_MS`]: skipped at once;
//! - a bag item: it waits only for a cast to end, since items are off the
//!   global cooldown. The bag's own rules say whether it does anything;
//! - an enemy out of reach: the character walks there ([`approach`]), and
//!   the wait below starts again as long as that brings them nearer;
//! - anything else (range, line of sight, cost, a short cooldown): it waits
//!   up to [`PATIENCE_MS`], then is skipped.

use crate::{AbilityDef, Refusal, TargetRule, Unit, World, dist2, isqrt};
use play::queue::Press;
use play::tactical::{AutoAttack, Order, Orders};
use play::{AbilityId, Aim, EntityId};
use swtor_prep::combat::Ms;

/// How long the first action may be held up by something that might never
/// end, in sim time. Time spent paused does not count.
pub const PATIENCE_MS: Ms = 5_000;

/// What the line does this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Next {
    /// Nothing is lined up.
    Empty,
    /// The first action can't be used yet.
    Wait,
    /// Use this now. It has left the line.
    Use { ability: AbilityId, aim: Aim },
    /// Use this bag item now. It has left the line.
    Item(u32),
    /// It was dropped for this reason. The one-button rotation names no
    /// ability when it found none to use.
    Skipped {
        ability: Option<AbilityId>,
        why: Refusal,
    },
}

/// The order for a press made now, aimed so that a later change of target
/// does not move it. A heal with no ally targeted is its caster's, as in
/// SWTOR. The rotation chooses for the target of the moment it is used.
pub fn order(
    world: &World,
    who: EntityId,
    press: Press,
    aim: Aim,
    target: Option<EntityId>,
) -> Order {
    let aim = match (press, aim) {
        (Press::Rotation, _) => Aim::None,
        (Press::Ability(a), Aim::None | Aim::Target(_)) => {
            let t = match aim {
                Aim::Target(t) => Some(t),
                _ => target,
            };
            let heal = world.ability(a).is_some_and(|d| d.heal.is_some());
            let ally = |t: &EntityId| match (world.unit(who), world.unit(*t)) {
                (Some(me), Some(u)) => u.alive() && !me.opposes(u),
                _ => false,
            };
            if heal {
                Aim::Target(t.filter(ally).unwrap_or(who))
            } else {
                t.map_or(Aim::None, Aim::Target)
            }
        }
        (_, aim) => aim,
    };
    Order { press, aim }
}

/// Judges the first action of `who`'s line. `rotation` is what the
/// one-button rotation would use now, and `moving` whether `who` also takes a
/// step this tick.
pub fn next(
    world: &World,
    who: EntityId,
    orders: &mut Orders,
    moving: bool,
    rotation: impl FnOnce() -> Option<AbilityId>,
) -> Next {
    let Some(first) = orders.first() else {
        return Next::Empty;
    };
    let ability = match first.press {
        Press::Ability(a) => Some(a),
        Press::Rotation => rotation(),
        Press::Item(item) => {
            return match world.unit(who) {
                Some(u) if u.alive() && u.caster.activating.is_some() => Next::Wait,
                Some(u) if u.alive() => {
                    orders.remove(0);
                    Next::Item(item)
                }
                _ => {
                    orders.remove(0);
                    Next::Skipped {
                        ability: None,
                        why: Refusal::Dead,
                    }
                }
            };
        }
    };
    let refusal = match ability {
        Some(a) => refusal(world, who, a, first.aim),
        None => Some(no_rotation(world, who)),
    };
    let Some(why) = refusal else {
        if moving && ability.is_some_and(|a| world.needs_standing(who, a)) {
            // It could be used, so what held it up before is over.
            orders.unstick();
            return Next::Wait;
        }
        orders.remove(0);
        return Next::Use {
            ability: ability.expect("a missing ability is refused"),
            aim: first.aim,
        };
    };
    let skip = match why {
        Refusal::Gcd | Refusal::Busy => false,
        // What held it up before this has its whole time again afterwards.
        Refusal::Staggered | Refusal::Silenced => {
            orders.unstick();
            false
        }
        Refusal::Dead
        | Refusal::UnknownAbility
        | Refusal::NoTarget
        | Refusal::InvalidTarget
        | Refusal::InCombat
        | Refusal::CombatLockout => true,
        Refusal::Cooling
            if ability
                .and_then(|a| world.cooldown_of(who, a))
                .is_some_and(|(ready, _)| ready > world.now + PATIENCE_MS) =>
        {
            true
        }
        _ => orders.stuck_for(world.now) >= PATIENCE_MS,
    };
    if !skip {
        return Next::Wait;
    }
    orders.remove(0);
    Next::Skipped { ability, why }
}

/// Whether `who`'s fight with `foe` is on: an enemy is after `who`, or `foe`
/// is after anyone, such as a companion who holds its attention.
fn fighting(world: &World, who: EntityId, foe: EntityId) -> bool {
    world.unit(who).is_some_and(|u| u.in_combat)
        || world.unit(foe).is_some_and(|u| u.target.is_some())
}

/// How far away an enemy may be for the character to walk there, in cm: as
/// far as the autopilot looks.
pub const WALK_CM: i64 = crate::autopilot::SEEK_CM as i64;

/// The way `who` has to walk for the first action to reach its enemy, as a
/// unit vector in the world's plane, or `None` when it reaches, or when
/// walking is no help. `basic` stands in for the one-button rotation when
/// that finds nothing to use.
pub fn approach(
    world: &World,
    who: EntityId,
    orders: &mut Orders,
    basic: AbilityId,
    rotation: impl FnOnce() -> Option<AbilityId>,
) -> Option<(f32, f32)> {
    let first = orders.first()?;
    let me = world.unit(who).filter(|u| u.alive())?;
    if me.staggered(world.now) || me.caster.activating.is_some() || world.rooted(who) {
        return None;
    }
    let ability = match first.press {
        Press::Ability(a) => a,
        Press::Rotation if world.now >= me.gcd_until && rotation().is_none() => basic,
        Press::Rotation | Press::Item(_) => return None,
    };
    let foe = match first.aim {
        Aim::Target(t) => t,
        Aim::None => me.target?,
        _ => return None,
    };
    let foe = world.unit(foe).filter(|u| u.alive() && me.opposes(u))?;
    let def = world.ability(ability)?;
    if def.heal.is_some() || def.range <= 0 || def.target_rule == TargetRule::Friendly {
        return None;
    }
    // One that is skipped for its cooldown is no reason to walk.
    if world
        .cooldown_of(who, ability)
        .is_some_and(|(ready, _)| ready > world.now + PATIENCE_MS)
    {
        return None;
    }
    if reaches(world, me, foe, def) {
        return None;
    }
    let way = way_to(me, foe)?;
    orders.on_the_way(isqrt(dist2(me.position, foe.position)));
    Some(way)
}

/// Whether `foe` is near enough for `def` and in sight.
fn reaches(world: &World, me: &Unit, foe: &Unit, def: &AbilityDef) -> bool {
    dist2(me.position, foe.position) <= i64::from(world.reach_of(me.id, def)).pow(2)
        && (!def.flags.requires_line_of_sight || !world.sight_blocked(me.id, foe.id))
}

/// The straight way to a foe near enough to walk to.
fn way_to(me: &Unit, foe: &Unit) -> Option<(f32, f32)> {
    if dist2(me.position, foe.position) > WALK_CM.pow(2) {
        return None;
    }
    let [dx, dy] = [0, 1].map(|n| i64::from(foe.position[n] - me.position[n]));
    let length = isqrt(dx * dx + dy * dy);
    (length >= 50).then(|| (dx as f32 / length as f32, dy as f32 / length as f32))
}

/// The way `who` walks to keep the enemy they are autoattacking in reach of
/// `basic`, once it has reached them. `stepping` is whether the player moves
/// the character: walking out of reach ends the following until `basic`
/// reaches again, so a player can back away. A character that comes less than
/// a metre along in [`PATIENCE_MS`] stops.
pub fn follow(
    world: &World,
    who: EntityId,
    auto: &mut AutoAttack,
    basic: AbilityId,
    stepping: bool,
) -> Option<(f32, f32)> {
    let me = world.unit(who).filter(|u| u.alive())?;
    let foe = world
        .unit(auto.foe)
        .filter(|u| u.alive() && me.opposes(u))?;
    if reaches(world, me, foe, world.ability(basic)?) {
        auto.follows = true;
        auto.since = None;
        return None;
    }
    if stepping {
        auto.follows = false;
    }
    let held = me.staggered(world.now) || me.caster.activating.is_some() || world.rooted(who);
    if !auto.follows || held || under_control(world, auto.foe) {
        auto.since = None;
        return None;
    }
    let way = way_to(me, foe)?;
    match auto.since {
        Some((at, when)) if dist2(at, me.position) < 100 * 100 => {
            if world.now >= when + PATIENCE_MS {
                auto.follows = false;
                return None;
            }
        }
        _ => auto.since = Some((me.position, world.now)),
    }
    Some(way)
}

/// Whether `foe` is under crowd control that damage would break.
fn under_control(world: &World, foe: EntityId) -> bool {
    world
        .auras_on(foe)
        .any(|a| a.def.breaks_on_damage && !a.def.positive)
}

/// The autoattack that `who` using `ability` on `aim` starts. Anything used
/// against an enemy starts one, but not crowd control that damage breaks.
/// `basic` is the attack that goes on.
pub fn engage(
    world: &World,
    who: EntityId,
    ability: AbilityId,
    aim: Aim,
    basic: AbilityId,
) -> Option<AutoAttack> {
    let me = world.unit(who)?;
    let foe = match aim {
        Aim::Target(t) => t,
        Aim::None => me.target?,
        _ => return None,
    };
    let def = world.ability(ability)?;
    let sleep = |u: &crate::aura::AuraUse| !u.on_self && u.aura.breaks_on_damage;
    let attacks = def.heal.is_none() && !def.auras.iter().any(sleep);
    let enemy = world.unit(foe).filter(|u| u.alive() && me.opposes(u))?;
    (attacks && def.range > 0).then(|| AutoAttack {
        foe,
        fought: fighting(world, who, foe),
        follows: world
            .ability(basic)
            .is_some_and(|b| reaches(world, me, enemy, b)),
        since: None,
    })
}

/// Whether `who` may use `basic` on the enemy they are autoattacking this
/// tick, facing aside. Ends the autoattack once that enemy is dead or gone,
/// or the fight is over.
///
/// It holds off, without ending, while `who` moves, and while the enemy is
/// under crowd control that the damage would break.
pub fn auto_attack(
    world: &World,
    who: EntityId,
    auto: &mut Option<AutoAttack>,
    basic: AbilityId,
    moving: bool,
) -> Option<EntityId> {
    let on = auto.as_mut()?;
    let foe = on.foe;
    let me = world.unit(who).filter(|u| u.alive());
    let enemy = |me: &crate::Unit| world.unit(foe).is_some_and(|u| u.alive() && me.opposes(u));
    let fighting = fighting(world, who, foe);
    if !me.is_some_and(enemy) || (on.fought && !fighting) {
        *auto = None;
        return None;
    }
    on.fought |= fighting;
    if moving || under_control(world, foe) {
        return None;
    }
    match world.check_aim(who, basic, Aim::Target(foe)) {
        Ok(_) | Err(Refusal::OutOfArc) => Some(foe),
        Err(_) => None,
    }
}

/// Why `who` can't use `ability` on `aim` now, if they can't.
fn refusal(world: &World, who: EntityId, ability: AbilityId, aim: Aim) -> Option<Refusal> {
    // `check_aim` gives a heal whose target has fallen to its caster, and
    // looks at who its target is only after the global cooldown. An action
    // lined up for someone in particular is theirs alone.
    if let (Aim::Target(t), Some(def)) = (aim, world.ability(ability))
        && t != who
        && (def.range > 0 || def.target_rule == TargetRule::Enemy)
        && !world.unit(t).is_some_and(|u| u.alive())
    {
        return Some(Refusal::NoTarget);
    }
    world.check_aim(who, ability, aim).err()
}

/// Why the rotation found nothing to use.
fn no_rotation(world: &World, who: EntityId) -> Refusal {
    let Some(u) = world.unit(who).filter(|u| u.alive()) else {
        return Refusal::Dead;
    };
    if world.now < u.gcd_until || u.caster.activating.is_some() {
        Refusal::Gcd
    } else if u
        .target
        .and_then(|t| world.unit(t))
        .is_some_and(|t| t.alive())
    {
        // Out of range, out of resource or cooling down: any may pass.
        Refusal::OutOfRange
    } else {
        Refusal::NoTarget
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Heal, TICK};
    use play::Intent;
    use play::tactical::Tactical;

    const ME: EntityId = EntityId(1);
    const FOE: EntityId = EntityId(2);
    const OTHER: EntityId = EntityId(3);
    const ALLY: EntityId = EntityId(4);
    const HIT: AbilityId = AbilityId(1);
    const SLOW_HIT: AbilityId = AbilityId(2);
    const MEND: AbilityId = AbilityId(3);

    fn world() -> World {
        let mut w = World::default();
        w.abilities.push(AbilityDef::instant(HIT, 1_000, 500));
        let mut slow = AbilityDef::instant(SLOW_HIT, 1_000, 500);
        slow.cooldown = 30_000;
        w.abilities.push(slow);
        w.abilities.push(AbilityDef::healing(
            MEND,
            Heal {
                coefficient: 1.0,
                standard_health: 100.0,
                share: (0.1, 0.1),
            },
            1_000,
        ));
        w.units.push(Unit::new(ME, 1_000_000, [0, 0, 0], false));
        w.units.push(Unit::new(FOE, 1_000_000, [0, 200, 0], true));
        w.units
            .push(Unit::new(OTHER, 1_000_000, [100, 200, 0], true));
        w.units.push(Unit::new(ALLY, 1_000_000, [0, 100, 0], false));
        w.units[0].target = Some(FOE);
        w
    }

    fn unit(w: &mut World, id: EntityId) -> &mut Unit {
        w.units.iter_mut().find(|u| u.id == id).unwrap()
    }

    fn line_up(w: &World, orders: &mut Orders, ability: AbilityId) {
        let target = w.unit(ME).unwrap().target;
        assert!(orders.push(order(w, ME, Press::Ability(ability), Aim::None, target)));
    }

    /// One tick of the game as the viewer runs it.
    fn tick(w: &mut World, t: &mut Tactical) -> Next {
        if t.paused {
            return Next::Wait;
        }
        let n = next(w, ME, &mut t.orders, false, || None);
        match n {
            Next::Use { ability, aim } => w.step(&[(ME, Intent::Use { ability, aim })]),
            _ => w.step(&[]),
        }
        n
    }

    /// Runs until the line does something other than wait.
    fn settle(w: &mut World, t: &mut Tactical, limit: Ms) -> Next {
        let until = w.now + limit;
        while w.now < until {
            let n = tick(w, t);
            if n != Next::Wait {
                return n;
            }
        }
        Next::Wait
    }

    #[test]
    fn actions_are_used_in_order_as_each_can_be() {
        let mut w = world();
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, SLOW_HIT);
        line_up(&w, &mut t.orders, HIT);
        assert!(matches!(tick(&mut w, &mut t), Next::Use { ability, .. } if ability == SLOW_HIT));
        let first = w.now;
        assert_eq!(tick(&mut w, &mut t), Next::Wait, "the global cooldown runs");
        assert!(
            matches!(settle(&mut w, &mut t, 5_000), Next::Use { ability, .. } if ability == HIT)
        );
        assert!(w.now >= first + crate::GCD);
        assert_eq!(tick(&mut w, &mut t), Next::Empty);
        assert!(!w.events.iter().any(|e| matches!(e, Event::Refused { .. })));
    }

    #[test]
    fn a_first_action_out_of_reach_walks_to_the_enemy_and_starts_the_fight() {
        let mut w = world();
        unit(&mut w, FOE).position = [0, 3_500, 0];
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        let until = w.now + 20_000;
        let mut used = false;
        while w.now < until && !used {
            let way = approach(&w, ME, &mut t.orders, HIT, || None);
            let n = next(&w, ME, &mut t.orders, false, || None);
            assert!(!matches!(n, Next::Skipped { .. }), "{n:?}");
            let mut intents = vec![];
            if let Next::Use { ability, aim } = n {
                assert_eq!(way, None, "it stands as it attacks");
                intents.push((ME, Intent::Use { ability, aim }));
                used = true;
            }
            if let Some((x, y)) = way {
                intents.push((ME, Intent::Move { x, y }));
            }
            w.step(&intents);
        }
        assert!(used);
    }

    #[test]
    fn a_way_that_leads_nowhere_ends_the_wait() {
        let mut w = world();
        unit(&mut w, FOE).position = [0, 3_500, 0];
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        let until = w.now + PATIENCE_MS + 1_000;
        let mut skipped = false;
        while w.now < until && !skipped {
            // Held by a wall: the character never comes nearer.
            assert!(approach(&w, ME, &mut t.orders, HIT, || None).is_some());
            skipped = matches!(tick(&mut w, &mut t), Next::Skipped { .. });
        }
        assert!(skipped);
    }

    #[test]
    fn only_an_enemy_out_of_reach_is_walked_to() {
        let mut w = world();
        let way = |w: &World, a, aim| {
            let mut orders = Orders::default();
            orders.push(order(w, ME, Press::Ability(a), aim, None));
            approach(w, ME, &mut orders, HIT, || None)
        };
        assert_eq!(way(&w, HIT, Aim::Target(FOE)), None, "in reach");
        unit(&mut w, FOE).position = [0, 2_000, 0];
        unit(&mut w, ALLY).position = [0, 2_000, 0];
        assert_eq!(way(&w, HIT, Aim::Target(FOE)), Some((0.0, 1.0)));
        assert_eq!(way(&w, HIT, Aim::Target(ALLY)), None);
        assert_eq!(way(&w, MEND, Aim::Target(ALLY)), None);
        unit(&mut w, FOE).position = [0, 9_000, 0];
        assert_eq!(way(&w, HIT, Aim::Target(FOE)), None, "too far");
    }

    fn auto(w: &World, on: &mut Option<AutoAttack>, moving: bool) -> Option<EntityId> {
        auto_attack(w, ME, on, HIT, moving)
    }

    fn hit(w: &mut World) {
        w.step(&[(
            ME,
            Intent::Use {
                ability: HIT,
                aim: Aim::Target(FOE),
            },
        )]);
    }

    #[test]
    fn only_an_attack_on_an_enemy_starts_the_autoattack() {
        let w = world();
        let foe = |aim| engage(&w, ME, HIT, aim, HIT).map(|a| a.foe);
        assert_eq!(foe(Aim::Target(OTHER)), Some(OTHER));
        assert_eq!(foe(Aim::None), Some(FOE), "the target of the moment");
        assert_eq!(foe(Aim::Target(ALLY)), None);
        assert_eq!(engage(&w, ME, MEND, Aim::Target(FOE), HIT), None);
    }

    #[test]
    fn the_autoattack_goes_again_each_global_cooldown_until_the_enemy_falls() {
        let mut w = world();
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT);
        unit(&mut w, FOE).target = Some(ME);
        hit(&mut w);
        assert_eq!(auto(&w, &mut on, false), None, "the global cooldown runs");
        let mut hits = 0;
        let until = w.now + 10 * crate::GCD;
        while w.now < until {
            if auto(&w, &mut on, false).is_some() {
                hits += 1;
                hit(&mut w);
            } else {
                w.step(&[]);
            }
        }
        assert!((9..=10).contains(&hits), "{hits}");
        assert!(on.is_some_and(|a| a.fought));
        unit(&mut w, FOE).hp = 0;
        assert_eq!(auto(&w, &mut on, false), None);
        assert_eq!(on, None, "no other enemy is picked");
    }

    #[test]
    fn the_autoattack_holds_off_for_a_step_and_for_range() {
        let mut w = world();
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT);
        assert_eq!(auto(&w, &mut on, true), None);
        assert_eq!(auto(&w, &mut on, false), Some(FOE));
        unit(&mut w, FOE).position = [0, 9_000, 0];
        assert_eq!(auto(&w, &mut on, false), None);
        unit(&mut w, FOE).position = [0, 200, 0];
        assert_eq!(auto(&w, &mut on, false), Some(FOE));
    }

    #[test]
    fn the_autoattack_follows_an_enemy_who_moves_away() {
        let mut w = world();
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT).unwrap();
        assert_eq!(follow(&w, ME, &mut on, HIT, false), None, "in reach");
        unit(&mut w, FOE).position = [0, 2_000, 0];
        let until = w.now + 20_000;
        while let Some((x, y)) = follow(&w, ME, &mut on, HIT, false) {
            assert!(w.now < until, "it gets there");
            w.step(&[(ME, Intent::Move { x, y })]);
        }
        assert!(w.check_aim(ME, HIT, Aim::Target(FOE)).is_ok());

        // Too far off: it stays.
        unit(&mut w, FOE).position = [0, 9_000, 0];
        assert_eq!(follow(&w, ME, &mut on, HIT, false), None);
    }

    #[test]
    fn it_does_not_follow_after_the_player_backs_away() {
        let mut w = world();
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT).unwrap();
        unit(&mut w, FOE).position = [0, 2_000, 0];
        assert_eq!(follow(&w, ME, &mut on, HIT, true), None);
        assert_eq!(follow(&w, ME, &mut on, HIT, false), None);
        // The enemy comes back into reach, and leaves again.
        unit(&mut w, FOE).position = [0, 200, 0];
        assert_eq!(follow(&w, ME, &mut on, HIT, false), None);
        unit(&mut w, FOE).position = [0, 2_000, 0];
        assert_eq!(follow(&w, ME, &mut on, HIT, false), Some((0.0, 1.0)));
    }

    #[test]
    fn a_shot_from_afar_does_not_walk_into_reach_of_a_short_basic_attack() {
        const SHOT: AbilityId = AbilityId(50);
        let mut w = world();
        w.abilities.push(AbilityDef::instant(SHOT, 1_000, 3_000));
        unit(&mut w, FOE).position = [0, 2_500, 0];
        let mut on = engage(&w, ME, SHOT, Aim::Target(FOE), HIT).unwrap();
        assert_eq!(follow(&w, ME, &mut on, HIT, false), None);
        // A blaster's basic attack reaches from there, and follows only far
        // enough to keep doing so.
        let mut on = engage(&w, ME, SHOT, Aim::Target(FOE), SHOT).unwrap();
        assert_eq!(follow(&w, ME, &mut on, SHOT, false), None);
        unit(&mut w, FOE).position = [0, 3_500, 0];
        assert!(follow(&w, ME, &mut on, SHOT, false).is_some());
        unit(&mut w, ME).position = [0, 501, 0];
        assert_eq!(follow(&w, ME, &mut on, SHOT, false), None);
    }

    #[test]
    fn a_blocked_way_ends_the_following() {
        let mut w = world();
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT).unwrap();
        unit(&mut w, FOE).position = [0, 2_000, 0];
        let start = w.now;
        // Held by a wall: the character never moves.
        while follow(&w, ME, &mut on, HIT, false).is_some() {
            assert!(w.now <= start + PATIENCE_MS);
            w.step(&[]);
        }
        assert!(w.now >= start + PATIENCE_MS);
        assert_eq!(follow(&w, ME, &mut on, HIT, false), None);
    }

    #[test]
    fn the_autoattack_ends_with_the_fight() {
        let mut w = world();
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT);
        assert!(auto(&w, &mut on, false).is_some(), "not begun yet");
        unit(&mut w, ME).in_combat = true;
        auto(&w, &mut on, false);
        unit(&mut w, ME).in_combat = false;
        assert_eq!(auto(&w, &mut on, false), None);
        assert_eq!(on, None);
    }

    #[test]
    fn the_autoattack_goes_on_while_a_companion_holds_the_enemy() {
        let mut w = world();
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT);
        unit(&mut w, ME).in_combat = true;
        unit(&mut w, FOE).target = Some(ME);
        auto(&w, &mut on, false);
        unit(&mut w, ME).in_combat = false;
        unit(&mut w, FOE).target = Some(ALLY);
        assert_eq!(auto(&w, &mut on, false), Some(FOE));
        unit(&mut w, FOE).target = None;
        assert_eq!(auto(&w, &mut on, false), None);
        assert_eq!(on, None);
    }

    #[test]
    fn the_autoattack_does_not_wake_a_sleeping_enemy() {
        let mut w = world();
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT);
        let mut sleep = crate::aura::AuraDef::new(AbilityId(50), 2_000);
        sleep.stun = true;
        sleep.positive = false;
        sleep.breaks_on_damage = true;
        w.apply_aura(ME, FOE, &sleep);
        assert_eq!(auto(&w, &mut on, false), None);
        assert!(on.is_some(), "it only waits");
        let until = w.now + 2_500;
        while w.now < until {
            w.step(&[]);
        }
        let mut on = engage(&w, ME, HIT, Aim::Target(FOE), HIT);
        assert_eq!(auto(&w, &mut on, false), Some(FOE));
    }

    #[test]
    fn a_pause_changes_nothing_in_the_fight() {
        let run = |pause: bool| {
            let mut w = world();
            let mut t = Tactical::default();
            for a in [HIT, SLOW_HIT, HIT] {
                line_up(&w, &mut t.orders, a);
            }
            for n in 0..400 {
                if pause && n % 50 == 10 {
                    t.paused = true;
                    let before = (w.hash(), w.now, t.clone());
                    for _ in 0..1_000 {
                        tick(&mut w, &mut t);
                    }
                    assert_eq!((w.hash(), w.now, t.clone()), before);
                    t.paused = false;
                }
                tick(&mut w, &mut t);
            }
            assert!(t.orders.is_empty());
            w.hash()
        };
        assert_eq!(run(true), run(false));
    }

    #[test]
    fn a_line_gives_what_the_same_presses_would() {
        let mut lined = world();
        let mut t = Tactical::default();
        for a in [HIT, HIT, HIT] {
            line_up(&lined, &mut t.orders, a);
        }
        let mut pressed = world();
        let mut left = 3;
        for _ in 0..400 {
            tick(&mut lined, &mut t);
            let free = pressed.check(ME, HIT, Some(FOE)).is_ok();
            if left > 0 && free {
                left -= 1;
                pressed.step(&[(
                    ME,
                    Intent::Use {
                        ability: HIT,
                        aim: Aim::None,
                    },
                )]);
            } else {
                pressed.step(&[]);
            }
        }
        assert_eq!(left, 0);
        assert_eq!(lined.hash(), pressed.hash());
    }

    #[test]
    fn an_action_keeps_the_target_it_was_lined_up_for() {
        let mut w = world();
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        unit(&mut w, ME).target = Some(OTHER);
        assert_eq!(
            tick(&mut w, &mut t),
            Next::Use {
                ability: HIT,
                aim: Aim::Target(FOE)
            }
        );
        assert_eq!(w.unit(ME).unwrap().target, Some(OTHER));
    }

    #[test]
    fn a_fallen_target_is_skipped_at_once() {
        let mut w = world();
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        unit(&mut w, ME).target = Some(OTHER);
        line_up(&w, &mut t.orders, HIT);
        unit(&mut w, FOE).hp = 0;
        // Even during the global cooldown.
        unit(&mut w, ME).gcd_until = w.now + 1_000;
        assert_eq!(
            tick(&mut w, &mut t),
            Next::Skipped {
                ability: Some(HIT),
                why: Refusal::NoTarget
            }
        );
        assert_eq!(
            settle(&mut w, &mut t, 2_000),
            Next::Use {
                ability: HIT,
                aim: Aim::Target(OTHER)
            }
        );
    }

    #[test]
    fn out_of_range_waits_then_gives_up() {
        let far = [0, 5_000, 0];
        let mut w = world();
        let mut t = Tactical::default();
        unit(&mut w, FOE).position = far;
        line_up(&w, &mut t.orders, HIT);
        assert_eq!(next(&w, ME, &mut t.orders, false, || None), Next::Wait);
        w.now += PATIENCE_MS - TICK;
        assert_eq!(next(&w, ME, &mut t.orders, false, || None), Next::Wait);
        // Walking up in time uses it.
        let mut near = w.clone();
        unit(&mut near, FOE).position = [0, 200, 0];
        assert!(matches!(
            next(&near, ME, &mut t.orders.clone(), false, || None),
            Next::Use { .. }
        ));
        w.now += TICK;
        assert_eq!(
            next(&w, ME, &mut t.orders, false, || None),
            Next::Skipped {
                ability: Some(HIT),
                why: Refusal::OutOfRange
            }
        );
        assert!(t.orders.is_empty());
    }

    #[test]
    fn a_long_cooldown_is_skipped_and_the_rest_go_on() {
        let mut w = world();
        let mut t = Tactical::default();
        for a in [SLOW_HIT, SLOW_HIT, HIT] {
            line_up(&w, &mut t.orders, a);
        }
        assert!(matches!(tick(&mut w, &mut t), Next::Use { .. }));
        assert_eq!(
            settle(&mut w, &mut t, 5_000),
            Next::Skipped {
                ability: Some(SLOW_HIT),
                why: Refusal::Cooling
            }
        );
        assert!(matches!(tick(&mut w, &mut t), Next::Use { ability, .. } if ability == HIT));
    }

    #[test]
    fn a_stun_is_waited_out() {
        let mut w = world();
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        unit(&mut w, ME).stunned_until = w.now + 2 * PATIENCE_MS;
        assert!(matches!(
            settle(&mut w, &mut t, 3 * PATIENCE_MS),
            Next::Use { .. }
        ));
        assert!(w.now >= 2 * PATIENCE_MS);
    }

    #[test]
    fn a_stun_does_not_use_up_the_patience() {
        let mut w = world();
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        unit(&mut w, FOE).position = [0, 5_000, 0];
        assert_eq!(tick(&mut w, &mut t), Next::Wait);
        let stun = w.now + PATIENCE_MS + 1_000;
        unit(&mut w, ME).stunned_until = stun;
        while w.now < stun + PATIENCE_MS - TICK {
            assert_eq!(tick(&mut w, &mut t), Next::Wait, "at {}", w.now);
        }
        assert!(matches!(
            settle(&mut w, &mut t, 1_000),
            Next::Skipped { .. }
        ));
    }

    #[test]
    fn a_cast_waits_until_the_player_stands_still() {
        let mut w = world();
        let cast = w.abilities.iter_mut().find(|d| d.id == HIT).unwrap();
        cast.activation = Some(crate::Activation::Cast { ms: 1_500 });
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        // Back and forth in reach of the foe, for longer than the patience.
        for n in 0..1_000 {
            assert_eq!(next(&w, ME, &mut t.orders, true, || None), Next::Wait);
            let x = if n % 2 == 0 { 1.0 } else { -1.0 };
            w.step(&[(ME, Intent::Move { x, y: 0.0 })]);
        }
        unit(&mut w, ME).position = [0, 0, 0];
        assert!(matches!(tick(&mut w, &mut t), Next::Use { .. }));
        // One that goes on while moving, or takes no time, needs no stop.
        line_up(&w, &mut t.orders, SLOW_HIT);
        assert!(!w.needs_standing(ME, SLOW_HIT));
        let cast = w.abilities.iter_mut().find(|d| d.id == HIT).unwrap();
        cast.flags.cast_while_moving = true;
        assert!(!w.needs_standing(ME, HIT));
    }

    #[test]
    fn a_cast_held_back_by_moving_has_its_whole_patience_again() {
        let mut w = world();
        let cast = w.abilities.iter_mut().find(|d| d.id == HIT).unwrap();
        cast.activation = Some(crate::Activation::Cast { ms: 1_500 });
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        let near = w.unit(FOE).unwrap().position;
        let far = [0, 5_000, 0];
        for (at, wait) in [(far, 0), (near, PATIENCE_MS + 1_000), (far, 0)] {
            unit(&mut w, FOE).position = at;
            w.now += wait;
            assert_eq!(next(&w, ME, &mut t.orders, true, || None), Next::Wait);
        }
    }

    #[test]
    fn heals_go_to_the_ally_or_the_caster() {
        let mut w = world();
        let press = Press::Ability(MEND);
        assert_eq!(
            order(&w, ME, press, Aim::None, Some(ALLY)).aim,
            Aim::Target(ALLY)
        );
        assert_eq!(
            order(&w, ME, press, Aim::None, Some(FOE)).aim,
            Aim::Target(ME)
        );
        assert_eq!(order(&w, ME, press, Aim::None, None).aim, Aim::Target(ME));
        // An ally who falls first is not swapped for the caster.
        let mut t = Tactical::default();
        t.orders.push(order(&w, ME, press, Aim::None, Some(ALLY)));
        unit(&mut w, ALLY).hp = 0;
        assert!(matches!(
            tick(&mut w, &mut t),
            Next::Skipped {
                why: Refusal::NoTarget,
                ..
            }
        ));
    }

    #[test]
    fn the_rotation_chooses_when_it_is_used() {
        let mut w = world();
        let mut orders = Orders::default();
        orders.push(order(&w, ME, Press::Rotation, Aim::None, Some(FOE)));
        orders.push(order(&w, ME, Press::Rotation, Aim::None, Some(FOE)));
        assert_eq!(
            next(&w, ME, &mut orders, false, || Some(HIT)),
            Next::Use {
                ability: HIT,
                aim: Aim::None
            }
        );
        assert_eq!(next(&w, ME, &mut orders, false, || None), Next::Wait);
        unit(&mut w, ME).target = None;
        assert_eq!(
            next(&w, ME, &mut orders, false, || None),
            Next::Skipped {
                ability: None,
                why: Refusal::NoTarget
            }
        );
    }

    #[test]
    fn a_defeated_character_uses_nothing() {
        let mut w = world();
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        unit(&mut w, ME).hp = 0;
        assert!(matches!(
            tick(&mut w, &mut t),
            Next::Skipped {
                why: Refusal::Dead,
                ..
            }
        ));
    }

    #[test]
    fn an_item_keeps_its_place_and_needs_no_global_cooldown() {
        let mut w = world();
        let mut t = Tactical::default();
        line_up(&w, &mut t.orders, HIT);
        let item = order(&w, ME, Press::Item(7), Aim::None, Some(FOE));
        assert_eq!(item.aim, Aim::None);
        t.orders.push(item);
        assert!(matches!(tick(&mut w, &mut t), Next::Use { .. }));
        assert_eq!(tick(&mut w, &mut t), Next::Item(7));
        assert_eq!(tick(&mut w, &mut t), Next::Empty);
        t.orders.push(item);
        unit(&mut w, ME).hp = 0;
        assert!(matches!(
            tick(&mut w, &mut t),
            Next::Skipped {
                why: Refusal::Dead,
                ..
            }
        ));
    }
}
