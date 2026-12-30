//! A defeated player: the fight ends and SWTOR's revive window offers two
//! ways back: the nearest medical center, with health back, or reviving
//! where they fell, with part of it. The window waits for the choice, as
//! SWTOR's does: nothing takes the player back on its own.
//!
//! A unit at zero health is already dead to the world (`Unit::alive`), so it
//! can neither act nor be struck. This module holds the rest of the rule:
//! how long the way back takes, and what it restores.

use crate::World;
use play::EntityId;

/// The seconds SWTOR gives a defeated player before the way back opens.
pub const RETURN_MS: u64 = 5_000;

/// A unit's defeat: who fell, when, where the way back puts them, and how
/// long it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Defeat {
    /// The unit that fell.
    pub who: EntityId,
    /// When it fell, in sim milliseconds.
    pub at: u64,
    /// Where the way back puts it, in sim centimetres.
    pub return_to: [i32; 3],
    /// The countdown's length in milliseconds.
    pub wait: u64,
}

impl Defeat {
    /// A defeat that starts at `at`, with its way back at `return_to`.
    pub fn start(who: EntityId, at: u64, return_to: [i32; 3]) -> Self {
        Defeat {
            who,
            at,
            return_to,
            wait: RETURN_MS,
        }
    }

    /// How long until the way back opens, in milliseconds.
    pub fn remaining(&self, now: u64) -> u64 {
        (self.at + self.wait).saturating_sub(now)
    }

    /// Whether the countdown has run out.
    pub fn ready(&self, now: u64) -> bool {
        self.remaining(now) == 0
    }
}

/// The revive window's two choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// "Return to Medical Center": the way back, with full health.
    MedicalCenter,
    /// "Revive": where the unit fell, with
    /// `tuning::REVIVE_HERE_HEALTH_PER_MILLE` of its health.
    Here,
}

/// One tick of a defeat: takes the player's choice, and waits while there
/// is none. Clears `defeat` when it does, and answers
/// whether the unit came back.
pub fn tick(world: &mut World, defeat: &mut Option<Defeat>, key: bool) -> bool {
    tick_choice(world, defeat, key.then_some(Choice::MedicalCenter))
}

/// As [`tick`], with either choice.
pub fn tick_choice(world: &mut World, defeat: &mut Option<Defeat>, choice: Option<Choice>) -> bool {
    let Some(d) = *defeat else {
        return false;
    };
    let choice = match choice {
        Some(choice) => choice,
        None => return false,
    };
    *defeat = None;
    match choice {
        Choice::MedicalCenter => revive(world, d.who, d.return_to),
        Choice::Here => {
            let Some(at) = world.unit(d.who).map(|u| u.position) else {
                return false;
            };
            if !revive(world, d.who, at) {
                return false;
            }
            if let Some(me) = world.units.iter_mut().find(|u| u.id == d.who) {
                me.hp = (me.max_hp * crate::tuning::REVIVE_HERE_HEALTH_PER_MILLE / 1000).max(1);
            }
            true
        }
    }
}

/// The medical center nearest to `at`, of those the area places; `None`
/// when it places none.
pub fn nearest_medical_center(centers: &[[i32; 3]], at: [i32; 3]) -> Option<[i32; 3]> {
    centers
        .iter()
        .min_by_key(|c| crate::dist2(**c, at))
        .copied()
}

/// Opens or closes the medical center at `at`. A closed one is out of the
/// list, so nobody returns to it.
pub fn switch_medical_center(centers: &mut Vec<[i32; 3]>, at: [i32; 3], open: bool) {
    centers.retain(|c| *c != at);
    if open {
        centers.push(at);
    }
}

/// An area hazard takes `amount` of health from `who`. Nobody attacked, so
/// the hit is reported as their own, armor and shields do not lessen it, and
/// no enemy gains threat. Answers whether it defeated them.
///
/// The game's data gives a hazard's share of health and its damage type. It
/// does not say whether armor counts, so leaving armor out is our choice.
pub fn hurt_by_area(
    world: &mut World,
    who: EntityId,
    ability: play::AbilityId,
    amount: i64,
) -> bool {
    let Some(me) = world.unit_mut(who) else {
        return false;
    };
    if !me.alive() || me.god_mode || amount <= 0 {
        return false;
    }
    me.hp = (me.hp - amount).max(0);
    let died = !me.alive();
    if died {
        me.blocking = false;
    }
    world.events.push(crate::Event::Hit {
        by: who,
        on: who,
        ability,
        amount,
        critical: false,
        shielded: false,
        absorbed: 0,
        periodic: false,
    });
    if died {
        world.falls(who, who);
    }
    died
}

/// Sends an enemy home by the same steps as a broken leash: it drops its
/// fight, evades, walks to its post and heals there. Answers whether it had
/// a fight to drop.
pub fn send_home(world: &mut World, who: EntityId) -> bool {
    let Some(foe) = world.unit(who) else {
        return false;
    };
    let fighting = foe.target.is_some()
        || foe.in_combat
        || foe.brain.as_ref().is_some_and(|b| !b.threat.is_empty());
    if !foe.alive() || foe.brain.is_none() || foe.evading || !fighting {
        return false;
    }
    let (hp, max_hp) = (foe.hp, foe.max_hp);
    world.scrub_unit_combat_state(who, true);
    if let Some(foe) = world.unit_mut(who) {
        foe.engaged_by_player = false;
        foe.evading = true;
    }
    world.events.push(crate::Event::Leashed { who, hp, max_hp });
    true
}

/// Brings `who` back at `at` with full health, and clears what the fight
/// left on them: a stun, a slow, a block, a guard, a leap, a target.
///
/// Every enemy that had them targeted lets go, so the way back is not a
/// second ambush. Engaged enemies reset their health, position, threat, and
/// active casts, and hostile ground zones, periodic DoTs, and projectiles in
/// flight against `who` are cleared. Answers whether there was a dead unit to
/// bring back.
pub fn revive(world: &mut World, who: EntityId, at: [i32; 3]) -> bool {
    let now = world.now;
    let Some(me_idx) = world.units.iter().position(|u| u.id == who) else {
        return false;
    };
    if world.units[me_idx].alive() {
        return false;
    }
    world.leave_cover(who);
    let any_other_friendly_alive = world
        .units
        .iter()
        .any(|u| !u.hostile && u.id != who && u.alive());
    // Scrub active auras on the revived unit except persistent ones (e.g. Stims).
    let mut removed = Vec::new();
    world.auras.retain(|a| {
        if a.target == who && !a.def.persists_through_defeat {
            removed.push(a.clone());
            false
        } else {
            true
        }
    });
    for a in removed {
        if a.health_added != 0
            && let Some(me) = world.units.iter_mut().find(|u| u.id == who)
        {
            me.max_hp = (me.max_hp - a.health_added).max(1);
        }
        world.events.push(crate::Event::AuraRemoved {
            who,
            aura: a.def.id,
        });
    }
    {
        let me = &mut world.units[me_idx];
        me.hp = me.max_hp;
        me.position = at;
        me.target = None;
        me.clear_extra_state();
        me.staggered_until = 0;
        me.stagger_immune_until = 0;
        me.stunned_until = 0;
        me.knocked_down_until = 0;
        me.leaping = None;
        me.gcd_until = now;
        me.in_combat = false;
        me.caster.activating = None;
        me.cast_origin = None;
        me.cast_pushed_ms = 0;
        me.resolve = 0;
        me.resolve_immune_until = 0;
        me.resolve_grace_until = 0;
        me.resolve_carry = 0;
        me.medpac_used_in_combat = false;
        me.adrenal_used_in_combat = false;
    }
    let mut reset_enemies: Vec<EntityId> = Vec::new();
    for enemy in world.units.iter_mut().filter(|u| u.hostile) {
        let engaged_with_who = if any_other_friendly_alive {
            enemy.target == Some(who)
                || (enemy.engaged_by_player
                    && (enemy.target.is_none() || enemy.target == Some(who)))
                || enemy.brain.as_ref().is_some_and(|b| {
                    !b.threat.is_empty() && b.threat.iter().all(|(id, _)| *id == who)
                })
        } else {
            enemy.target == Some(who)
                || enemy.engaged_by_player
                || enemy.brain.as_ref().is_some_and(|b| !b.threat.is_empty())
        };
        if engaged_with_who {
            reset_enemies.push(enemy.id);
            if enemy.alive() {
                enemy.hp = enemy.max_hp;
            }
            enemy.target = None;
            enemy.engaged_by_player = false;
            enemy.in_combat = false;
            enemy.caster.activating = None;
            enemy.caster.cooldowns.clear();
            enemy.cast_origin = None;
            enemy.cast_pushed_ms = 0;
            enemy.leaping = None;
            if let Some(brain) = &mut enemy.brain {
                enemy.position = brain.home;
                brain.threat.clear();
                brain.forced = None;
                brain.ready_at = 0;
            }
        } else if let Some(brain) = &mut enemy.brain {
            brain.threat.retain(|(id, _)| *id != who);
            if brain.forced.is_some_and(|(id, _)| id == who) {
                brain.forced = None;
            }
            brain.ready_at = 0;
        }
    }
    let units = &world.units;
    let is_hostile = |id: EntityId| units.iter().any(|u| u.id == id && u.hostile);
    world.ground_zones.retain(|z| {
        if !is_hostile(z.source) {
            return true;
        }
        if !any_other_friendly_alive {
            return false;
        }
        !reset_enemies.contains(&z.source)
    });
    world
        .periodics
        .retain(|p| !(p.target == who && is_hostile(p.source)));
    world
        .flights
        .retain(|f| !(f.target == who && (f.shooter.hostile || is_hostile(f.by))));
    true
}

#[cfg(test)]
mod choice_tests {
    use super::*;
    use crate::{Unit, World};

    const ME: EntityId = EntityId(1);

    fn fallen() -> (World, Option<Defeat>) {
        let mut w = World::default();
        let mut me = Unit::new(ME, 30_000, [700, 0, 0], false);
        me.hp = 0;
        w.units.push(me);
        let d = Defeat::start(ME, 0, [5, 5, 5]);
        (w, Some(d))
    }

    #[test]
    fn reviving_here_keeps_the_place_and_part_of_the_health() {
        let (mut w, mut d) = fallen();
        assert!(tick_choice(&mut w, &mut d, Some(Choice::Here)));
        let me = w.unit(ME).unwrap();
        assert_eq!(me.position, [700, 0, 0]);
        assert_eq!(
            me.hp,
            30_000 * crate::tuning::REVIVE_HERE_HEALTH_PER_MILLE / 1000
        );
        assert!(d.is_none());
    }

    #[test]
    fn the_window_waits_for_the_players_choice() {
        let (mut w, mut d) = fallen();
        w.now = RETURN_MS * 100;
        assert!(!tick_choice(&mut w, &mut d, None), "no way back on its own");
        assert!(d.is_some());
        assert!(tick_choice(&mut w, &mut d, Some(Choice::MedicalCenter)));
        let me = w.unit(ME).unwrap();
        assert_eq!((me.position, me.hp), ([5, 5, 5], 30_000));
    }

    #[test]
    fn the_nearest_medical_center_wins() {
        let centers = [[0, 0, 0], [1_000, 0, 0], [-5_000, 0, 0]];
        assert_eq!(
            nearest_medical_center(&centers, [800, 0, 0]),
            Some([1_000, 0, 0])
        );
        assert_eq!(nearest_medical_center(&[], [0, 0, 0]), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Unit, World};

    const ME: EntityId = EntityId(1);
    const FOE: EntityId = EntityId(2);

    fn arena() -> World {
        let mut w = World::default();
        w.units.push(Unit::new(ME, 30_000, [0, 550, 0], false));
        w.units.push(Unit::new(FOE, 60_000, [500, 0, 0], true));
        w
    }

    #[test]
    fn a_defeat_counts_down_to_the_way_back() {
        let d = Defeat::start(ME, 1_000, [40, 0, 0]);
        assert_eq!(d.remaining(1_000), RETURN_MS);
        assert_eq!(d.remaining(4_000), 2_000);
        assert!(!d.ready(4_999));
        assert!(d.ready(6_000), "the way back opens when the countdown ends");
    }

    #[test]
    fn nothing_happens_without_a_choice() {
        let mut w = arena();
        w.units.iter_mut().find(|u| u.id == ME).unwrap().hp = 0;
        w.now = 1_000;
        let mut d = Some(Defeat::start(ME, 1_000, [9, 9, 9]));
        w.now = 4_000;
        assert!(!tick(&mut w, &mut d, false));
        assert!(d.is_some(), "the way back is still closed");
        assert_eq!(w.unit(ME).unwrap().hp, 0);
        w.now = 600_000;
        assert!(!tick(&mut w, &mut d, false), "still waiting");
        assert!(tick(&mut w, &mut d, true));
        assert!(d.is_none());
        assert_eq!(w.unit(ME).unwrap().position, [9, 9, 9]);
    }

    #[test]
    fn a_key_takes_the_way_back_at_once() {
        let mut w = arena();
        w.units.iter_mut().find(|u| u.id == ME).unwrap().hp = 0;
        w.now = 1_000;
        let mut d = Some(Defeat::start(ME, 1_000, [7, 7, 7]));
        assert!(tick(&mut w, &mut d, true));
        assert!(d.is_none());
        let me = w.unit(ME).unwrap();
        assert!(me.alive());
        assert_eq!(me.position, [7, 7, 7]);
    }

    #[test]
    fn the_way_back_restores_the_player_and_puts_them_at_the_entrance() {
        let mut w = arena();
        let me = w.units.iter_mut().find(|u| u.id == ME).unwrap();
        me.hp = 0;
        me.stunned_until = 3_000;
        me.blocking = true;
        assert!(!me.alive());
        assert!(revive(&mut w, ME, [12, 34, 56]));
        let me = w.unit(ME).unwrap();
        assert_eq!(me.hp, me.max_hp, "the player comes back at full health");
        assert_eq!(me.position, [12, 34, 56], "at the way in");
        assert!(me.alive());
        assert!(!me.blocking);
        assert_eq!(me.stunned_until, 0);
    }

    #[test]
    fn the_way_back_lets_the_enemies_go() {
        let mut w = arena();
        w.units.iter_mut().find(|u| u.id == ME).unwrap().hp = 0;
        w.units.iter_mut().find(|u| u.id == FOE).unwrap().target = Some(ME);
        assert!(revive(&mut w, ME, [0, 0, 0]));
        assert_eq!(w.unit(FOE).unwrap().target, None, "the foe lets go");
    }

    #[test]
    fn defeat_scrubs_auras_and_resolve() {
        use crate::aura::AuraDef;
        use play::rotation::ability;
        let mut w = arena();
        let mut debuff = AuraDef::new(ability("t.dot"), 10_000);
        debuff.positive = false;
        w.apply_aura(FOE, ME, &debuff);
        let me = w.units.iter_mut().find(|u| u.id == ME).unwrap();
        me.hp = 0;
        me.resolve = 800;
        me.resolve_immune_until = 5_000;
        me.resolve_grace_until = 5_000;
        me.knocked_down_until = 5_000;
        assert!(revive(&mut w, ME, [0, 0, 0]));
        let me = w.unit(ME).unwrap();
        assert_eq!(w.auras_on(ME).count(), 0, "active auras are scrubbed");
        assert_eq!(me.resolve, 0);
        assert_eq!(me.resolve_immune_until, 0);
        assert_eq!(me.resolve_grace_until, 0);
        assert_eq!(me.knocked_down_until, 0);
        assert!(!w.resolve_immune(ME));
    }

    #[test]
    fn a_closed_medical_center_takes_nobody_back() {
        let mut centers = vec![[0, 0, 0], [1_000, 0, 0]];
        switch_medical_center(&mut centers, [1_000, 0, 0], false);
        assert_eq!(
            nearest_medical_center(&centers, [900, 0, 0]),
            Some([0, 0, 0])
        );
        switch_medical_center(&mut centers, [1_000, 0, 0], true);
        switch_medical_center(&mut centers, [1_000, 0, 0], true);
        assert_eq!(centers.len(), 2, "it opens once");
        assert_eq!(
            nearest_medical_center(&centers, [900, 0, 0]),
            Some([1_000, 0, 0])
        );
    }

    #[test]
    fn an_area_hazard_hurts_and_defeats() {
        let mut w = arena();
        let hazard = play::AbilityId(9);
        assert!(!hurt_by_area(&mut w, ME, hazard, 750));
        assert_eq!(w.unit(ME).unwrap().hp, 29_250);
        assert!(hurt_by_area(&mut w, ME, hazard, 30_000));
        assert!(
            w.events
                .iter()
                .any(|e| matches!(e, crate::Event::Died { who } if *who == ME))
        );
        assert!(!hurt_by_area(&mut w, ME, hazard, 1), "already defeated");
        w.units.iter_mut().find(|u| u.id == ME).unwrap().hp = 500;
        w.units.iter_mut().find(|u| u.id == ME).unwrap().god_mode = true;
        assert!(!hurt_by_area(&mut w, ME, hazard, 500));
        assert_eq!(w.unit(ME).unwrap().hp, 500);
    }

    #[test]
    fn an_enemy_sent_home_evades_and_lets_go() {
        let mut w = arena();
        assert!(!send_home(&mut w, FOE), "it has no post to go to");
        {
            let foe = w.units.iter_mut().find(|u| u.id == FOE).unwrap();
            foe.brain = Some(crate::ai::Brain::swtor(
                [2_000, 0, 0],
                vec![],
                400,
                1_200,
                None,
            ));
        }
        assert!(!send_home(&mut w, FOE), "it has no fight to drop");
        {
            let foe = w.units.iter_mut().find(|u| u.id == FOE).unwrap();
            foe.target = Some(ME);
            foe.engaged_by_player = true;
            foe.brain.as_mut().unwrap().add_threat(ME, 100);
        }
        assert!(send_home(&mut w, FOE));
        let foe = w.unit(FOE).unwrap();
        assert!(foe.evading && !foe.engaged_by_player);
        assert_eq!(foe.target, None);
        assert!(foe.brain.as_ref().unwrap().threat.is_empty());
        assert!(
            w.events
                .iter()
                .any(|e| matches!(e, crate::Event::Leashed { who, .. } if *who == FOE))
        );
    }

    #[test]
    fn a_living_player_has_nothing_to_bring_back() {
        let mut w = arena();
        assert!(!revive(&mut w, ME, [1, 2, 3]));
        assert_eq!(w.unit(ME).unwrap().position, [0, 550, 0]);
    }

    #[test]
    fn reviving_here_resets_engaged_enemies_hazards_periodics_and_flights() {
        use crate::resolve::{Attack, DamageType};
        use crate::{AbilityDef, Flight, GroundZone, PeriodicInstance, ai};
        use play::AbilityId;
        use swtor_prep::combat::Activation;

        let mut w = World::default();
        let ability_id = AbilityId(77);
        w.abilities
            .push(AbilityDef::instant(ability_id, 500, 3_000));

        let mut me = Unit::new(ME, 30_000, [700, 0, 0], false);
        me.hp = 0;
        w.units.push(me);

        let home = [2_000, 1_000, 0];
        let mut boss = Unit::new(FOE, 100_000, [750, 0, 0], true);
        boss.hp = 42_000;
        boss.target = Some(ME);
        boss.engaged_by_player = true;
        boss.in_combat = true;
        let _ = boss.caster.start(
            100,
            0,
            Some(ME.0),
            Activation::Cast { ms: 2_000 },
            true,
            100,
        );
        let mut brain = ai::Brain::swtor(home, vec![ability_id], 400, 1_200, None);
        brain.add_threat(ME, 5_000);
        brain.taunt(ME, 6_000);
        brain.ready_at = 1_500;
        boss.brain = Some(brain);
        w.units.push(boss);

        let dead_add = EntityId(3);
        let mut add = Unit::new(dead_add, 10_000, [900, 0, 0], true);
        add.hp = 0;
        add.engaged_by_player = true;
        w.units.push(add);

        // Hostile ground zone, DoT, and projectile in flight, plus a friendly ground zone.
        w.ground_zones.push(GroundZone {
            ability: ability_id,
            source: FOE,
            center: [700, 0, 0],
            radius_cm: 500,
            max_targets: 8,
            tick_amount: 400,
            interval_ms: 1_000,
            next_tick: 1_000,
            ends: 10_000,
            attack: Attack::Force,
            damage_type: DamageType::Internal,
            can_crit: true,
            is_heal: false,
        });
        w.ground_zones.push(GroundZone {
            ability: ability_id,
            source: ME,
            center: [700, 0, 0],
            radius_cm: 500,
            max_targets: 8,
            tick_amount: 300,
            interval_ms: 1_000,
            next_tick: 1_000,
            ends: 10_000,
            attack: Attack::Force,
            damage_type: DamageType::Internal,
            can_crit: false,
            is_heal: true,
        });
        w.periodics.push(PeriodicInstance {
            ability: ability_id,
            source: FOE,
            target: ME,
            tick_amount: 250,
            interval_ms: 1_000,
            next_tick: 1_000,
            ends: 8_000,
            is_heal: false,
            attack: Attack::Tech,
            damage_type: DamageType::Elemental,
            can_crit: true,
            lifesteal: 0,
            threat_multiplier: 100,
        });
        let shooter = crate::Shooter::of(w.unit(FOE).unwrap(), ability_id);
        w.flights.push(Flight {
            at: 500,
            by: FOE,
            ability: ability_id,
            target: ME,
            shot: Default::default(),
            from: [0, 0, 0],
            clear: true,
            shooter,
        });

        let mut defeat = Some(Defeat::start(ME, 100, [0, 0, 0]));
        assert!(tick_choice(&mut w, &mut defeat, Some(Choice::Here)));
        assert!(defeat.is_none());

        let me_after = w.unit(ME).unwrap();
        assert_eq!(me_after.position, [700, 0, 0]);
        assert!(me_after.alive());

        let boss_after = w.unit(FOE).unwrap();
        assert_eq!(boss_after.hp, boss_after.max_hp);
        assert_eq!(boss_after.position, home);
        assert_eq!(boss_after.target, None);
        assert!(!boss_after.engaged_by_player);
        assert!(!boss_after.in_combat);
        assert!(boss_after.caster.activating.is_none());
        let b_after = boss_after.brain.as_ref().unwrap();
        assert!(b_after.threat.is_empty());
        assert_eq!(b_after.forced, None);
        assert_eq!(b_after.ready_at, 0);

        assert!(!w.unit(dead_add).unwrap().alive(), "dead add stays dead");
        assert_eq!(
            w.ground_zones.len(),
            1,
            "hostile ground zone cleared while player zone remains"
        );
        assert_eq!(w.ground_zones[0].source, ME);
        assert!(w.periodics.is_empty(), "hostile DoT on player cleared");
        assert!(w.flights.is_empty(), "hostile projectile cleared");
    }
}
