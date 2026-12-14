//! Simulated population (`sim_pop`) rules: multi-faction alignment,
//! non-lethal combat floors, quest-protection checks, and archetype states.
//!
//! Pure deterministic rules with no viewer or SWTOR install dependency.

use play::EntityId;
use swtor_prep::combat::{Centi, Ms};

/// Who a unit fights and who fights it.
///
/// `Crowd` units are non-combatants: they never oppose any unit, and no unit
/// opposes or aggros them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alignment {
    Player,
    Crowd,
    FriendlyPop,
    Mob,
    PvpStandin,
}

impl Alignment {
    /// Whether a unit with `self` alignment treats `other` as a valid foe.
    pub fn opposes(self, other: Self) -> bool {
        match (self, other) {
            (Self::Crowd, _) | (_, Self::Crowd) => false,
            (Self::Player, Self::Mob | Self::PvpStandin) => true,
            (Self::FriendlyPop, Self::Mob | Self::PvpStandin) => true,
            (Self::Mob, Self::Player | Self::FriendlyPop | Self::PvpStandin) => true,
            (Self::PvpStandin, Self::Player | Self::FriendlyPop | Self::Mob) => true,
            _ => false,
        }
    }
}

/// The four simulated player archetypes from `docs/SIMULATED-POPULATION-DESIGN.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopArchetype {
    Crowd,
    CombatSquad,
    Quester,
    PvpStandin,
}

/// High-level behavior state for a simulated population unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopBehavior {
    Wander {
        waypoint: usize,
        pause_until_ms: Ms,
    },
    Patrol {
        waypoint: usize,
        leader: Option<EntityId>,
        formation_offset: [i32; 2],
    },
    TrekOut {
        waypoint: usize,
    },
    AssistPlayer {
        player: EntityId,
    },
    ReturnToHub {
        anchor: [i32; 3],
    },
    DespawnOffscreen,
    RoamPvpZone {
        waypoint: usize,
    },
}

/// Clamps `hp_after` to a non-lethal floor when `floor_pct` is set and the
/// target has not been engaged by the real player.
pub fn clamp_non_lethal_hp(
    hp_after: Centi,
    max_hp: Centi,
    floor_pct: Option<u8>,
    engaged_by_player: bool,
) -> Centi {
    if engaged_by_player {
        return hp_after.max(0);
    }
    let Some(pct) = floor_pct else {
        return hp_after.max(0);
    };
    let floor = (max_hp.max(1) * i64::from(pct) / 100).max(1);
    hp_after.max(floor)
}

/// Whether a simulated unit of `archetype` is allowed to kill a target.
pub fn can_kill(
    archetype: PopArchetype,
    target_quest_protected: bool,
    engaged_by_player: bool,
) -> bool {
    match archetype {
        PopArchetype::Crowd => false,
        PopArchetype::CombatSquad => engaged_by_player,
        PopArchetype::Quester => !target_quest_protected || engaged_by_player,
        PopArchetype::PvpStandin => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AbilityDef, Unit, World, ai, ai::Brain};
    use play::{AbilityId, Aim, Intent};

    #[test]
    fn alignment_opposes_matrix() {
        let all = [
            Alignment::Player,
            Alignment::Crowd,
            Alignment::FriendlyPop,
            Alignment::Mob,
            Alignment::PvpStandin,
        ];
        // Crowd never opposes anyone and nobody opposes Crowd.
        for a in all {
            assert!(!Alignment::Crowd.opposes(a));
            assert!(!a.opposes(Alignment::Crowd));
        }
        assert!(!Alignment::Player.opposes(Alignment::Player));
        assert!(!Alignment::Player.opposes(Alignment::FriendlyPop));
        assert!(Alignment::Player.opposes(Alignment::Mob));
        assert!(Alignment::Player.opposes(Alignment::PvpStandin));

        assert!(!Alignment::FriendlyPop.opposes(Alignment::Player));
        assert!(!Alignment::FriendlyPop.opposes(Alignment::FriendlyPop));
        assert!(Alignment::FriendlyPop.opposes(Alignment::Mob));
        assert!(Alignment::FriendlyPop.opposes(Alignment::PvpStandin));

        assert!(Alignment::Mob.opposes(Alignment::Player));
        assert!(Alignment::Mob.opposes(Alignment::FriendlyPop));
        assert!(!Alignment::Mob.opposes(Alignment::Mob));
        assert!(Alignment::Mob.opposes(Alignment::PvpStandin));

        assert!(Alignment::PvpStandin.opposes(Alignment::Player));
        assert!(Alignment::PvpStandin.opposes(Alignment::FriendlyPop));
        assert!(Alignment::PvpStandin.opposes(Alignment::Mob));
        assert!(!Alignment::PvpStandin.opposes(Alignment::PvpStandin));
    }

    #[test]
    fn crowd_is_ignored_by_mob_aggro() {
        let mut world = World::default();
        let slash = AbilityId(1);
        world.abilities.push(AbilityDef::instant(slash, 500, 300));

        let mut mob = Unit::new(EntityId(1), 10_000, [0, 0, 0], true);
        mob.brain = Some(Brain::new([0, 0, 0], vec![slash], 200));

        let mut crowd = Unit::new(EntityId(2), 10_000, [100, 0, 0], false);
        crowd.alignment = Alignment::Crowd;

        world.units.push(mob);
        world.units.push(crowd);

        ai::act(&mut world);
        assert_eq!(world.unit(EntityId(1)).unwrap().target, None);
        assert!(!world.in_combat(EntityId(2)));
    }

    #[test]
    fn non_lethal_floor_clamps_until_player_engages() {
        assert_eq!(clamp_non_lethal_hp(100, 10_000, Some(50), false), 5_000);
        assert_eq!(clamp_non_lethal_hp(0, 10_000, Some(50), false), 5_000);
        assert_eq!(clamp_non_lethal_hp(0, 10_000, Some(50), true), 0);
        assert_eq!(clamp_non_lethal_hp(0, 10_000, None, false), 0);

        let mut world = World::default();
        let strike = AbilityId(1);
        let mut def = AbilityDef::instant(strike, 6_000, 500);
        def.cooldown = 0;
        world.abilities.push(def);

        let mut friendly = Unit::new(EntityId(10), 10_000, [0, 0, 0], false);
        friendly.alignment = Alignment::FriendlyPop;
        let mut brain = Brain::new([0, 0, 0], vec![strike], 300);
        brain.non_lethal_floor_pct = Some(50);
        friendly.brain = Some(brain);
        friendly.stats.accuracy = 1000;
        friendly.stats.crit = 0;

        let mut player = Unit::new(EntityId(1), 10_000, [100, 0, 0], false);
        player.alignment = Alignment::Player;
        player.stats.accuracy = 1000;

        let mut mob = Unit::new(EntityId(20), 10_000, [150, 0, 0], true);
        mob.stats.defence = 0;
        mob.stats.armour = 0;

        world.units.push(friendly);
        world.units.push(player);
        world.units.push(mob);

        // FriendlyPop hits Mob for ~6000; Mob stays clamped at 50% (5000).
        world.step(&[(EntityId(10), Intent::Use { ability: strike, aim: Aim::Target(EntityId(20)) })]);
        let mob_after_friendly = world.unit(EntityId(20)).unwrap();
        assert_eq!(mob_after_friendly.hp, 5_000);
        assert!(!mob_after_friendly.engaged_by_player);

        // Player hits Mob: engaged_by_player flips true and Mob can drop below 50%.
        world.step(&[(EntityId(1), Intent::Use { ability: strike, aim: Aim::Target(EntityId(20)) })]);
        let mob_after_player = world.unit(EntityId(20)).unwrap();
        assert!(mob_after_player.engaged_by_player);
        assert_eq!(mob_after_player.hp, 0);
    }

    #[test]
    fn can_kill_respects_archetype_and_quest_protection() {
        assert!(!can_kill(PopArchetype::Crowd, false, false));
        assert!(!can_kill(PopArchetype::Crowd, true, true));

        assert!(!can_kill(PopArchetype::CombatSquad, false, false));
        assert!(can_kill(PopArchetype::CombatSquad, false, true));

        assert!(can_kill(PopArchetype::Quester, false, false));
        assert!(!can_kill(PopArchetype::Quester, true, false));
        assert!(can_kill(PopArchetype::Quester, true, true));

        assert!(can_kill(PopArchetype::PvpStandin, true, false));
    }
}
