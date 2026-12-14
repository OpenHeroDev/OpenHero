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

/// Exclusive seat claim registry so two crowd NPCs never sit on the same seat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeatRegistry {
    occupants: Vec<Option<u64>>,
}

impl SeatRegistry {
    pub fn reset(&mut self, seat_count: usize) {
        self.occupants.clear();
        self.occupants.resize(seat_count, None);
    }

    pub fn is_claimed(&self, seat_idx: usize) -> bool {
        self.occupants.get(seat_idx).is_some_and(Option::is_some)
    }

    /// Claims the nearest unclaimed seat within `max_dist_sq` of `pos` for `occupant_key`.
    pub fn claim_nearest_free(
        &mut self,
        occupant_key: u64,
        pos: [f32; 3],
        seat_positions: &[[f32; 3]],
        max_dist_sq: f32,
    ) -> Option<usize> {
        if self.occupants.len() != seat_positions.len() {
            self.reset(seat_positions.len());
        }
        if let Some(existing) = self
            .occupants
            .iter()
            .position(|o| *o == Some(occupant_key))
        {
            return Some(existing);
        }
        let mut best: Option<(usize, f32)> = None;
        for (idx, seat_pos) in seat_positions.iter().enumerate() {
            if self.occupants[idx].is_some() {
                continue;
            }
            let dx = seat_pos[0] - pos[0];
            let dy = seat_pos[1] - pos[1];
            let dz = seat_pos[2] - pos[2];
            if dy.abs() > 2.0 {
                continue;
            }
            let d2 = dx * dx + dz * dz;
            if d2 <= max_dist_sq && best.is_none_or(|(_, bd)| d2 < bd) {
                best = Some((idx, d2));
            }
        }
        if let Some((idx, _)) = best {
            self.occupants[idx] = Some(occupant_key);
            Some(idx)
        } else {
            None
        }
    }

    /// Releases any seat currently claimed by `occupant_key`.
    pub fn release_by_occupant(&mut self, occupant_key: u64) {
        for slot in &mut self.occupants {
            if *slot == Some(occupant_key) {
                *slot = None;
            }
        }
    }
}

/// Exclusive vendor chat claim registry so one wandering shopper chats with a
/// vendor at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VendorChatRegistry {
    /// `(vendor_key, visitor_key)`
    claims: Vec<(u64, u64)>,
}

impl VendorChatRegistry {
    pub fn clear(&mut self) {
        self.claims.clear();
    }

    pub fn is_busy(&self, vendor_key: u64) -> bool {
        self.claims.iter().any(|(v, _)| *v == vendor_key)
    }

    pub fn claim_vendor(&mut self, vendor_key: u64, visitor_key: u64) -> bool {
        if self.is_busy(vendor_key) || self.claims.iter().any(|(_, c)| *c == visitor_key) {
            return false;
        }
        self.claims.push((vendor_key, visitor_key));
        true
    }

    pub fn release_by_visitor(&mut self, visitor_key: u64) {
        self.claims.retain(|(_, c)| *c != visitor_key);
    }
}

/// Finds the nearest eligible paused partner within `max_dist_sq` on the same floor.
pub fn pick_chat_partner(
    seeker_key: u64,
    seeker_pos: [f32; 3],
    candidates: &[(u64, [f32; 3], bool)],
    max_dist_sq: f32,
) -> Option<u64> {
    let mut best: Option<(u64, f32)> = None;
    for &(key, pos, eligible) in candidates {
        if !eligible || key == seeker_key || (pos[1] - seeker_pos[1]).abs() > 1.5 {
            continue;
        }
        let dx = pos[0] - seeker_pos[0];
        let dz = pos[2] - seeker_pos[2];
        let d2 = dx * dx + dz * dz;
        if d2 <= max_dist_sq && d2 >= 0.4 * 0.4 && best.is_none_or(|(_, bd)| d2 < bd) {
            best = Some((key, d2));
        }
    }
    best.map(|(k, _)| k)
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

    #[test]
    fn seat_registry_claims_exclusively_and_releases() {
        let seats = [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]];
        let mut reg = SeatRegistry::default();
        assert_eq!(reg.claim_nearest_free(101, [0.5, 0.0, 0.0], &seats, 100.0), Some(0));
        assert!(reg.is_claimed(0));
        // Second NPC cannot claim seat 0; gets seat 1 instead.
        assert_eq!(reg.claim_nearest_free(102, [0.5, 0.0, 0.0], &seats, 100.0), Some(1));
        assert!(reg.is_claimed(1));
        // Third NPC gets None when all seats are claimed.
        assert_eq!(reg.claim_nearest_free(103, [2.0, 0.0, 0.0], &seats, 100.0), None);
        // Releasing NPC 101 frees seat 0 for NPC 103.
        reg.release_by_occupant(101);
        assert!(!reg.is_claimed(0));
        assert_eq!(reg.claim_nearest_free(103, [0.1, 0.0, 0.0], &seats, 100.0), Some(0));
    }

    #[test]
    fn vendor_chat_registry_claims_exclusively_and_releases() {
        let mut reg = VendorChatRegistry::default();
        assert!(reg.claim_vendor(1, 10));
        assert!(reg.is_busy(1));
        // Same vendor cannot be claimed by another shopper while busy.
        assert!(!reg.claim_vendor(1, 20));
        // Same shopper cannot claim a second vendor while already chatting.
        assert!(!reg.claim_vendor(2, 10));
        reg.release_by_visitor(10);
        assert!(!reg.is_busy(1));
        assert!(reg.claim_vendor(1, 20));
    }

    #[test]
    fn pick_chat_partner_respects_range_eligibility_and_floor() {
        let candidates = [
            (1, [0.0, 0.0, 0.0], true),
            (2, [2.0, 0.0, 0.0], true),
            (3, [1.5, 5.0, 0.0], true),  // different floor
            (4, [1.2, 0.0, 0.0], false), // ineligible
            (5, [8.0, 0.0, 0.0], true),  // too far
        ];
        assert_eq!(
            pick_chat_partner(1, [0.0, 0.0, 0.0], &candidates, 3.2 * 3.2),
            Some(2)
        );
    }
}
