//! Deterministic faction opposition, ally defense, and real-damage rules.

use std::collections::{BTreeMap, BTreeSet};

/// Compact per-faction combat rules stored inside [`crate::World`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactionEntry {
    pub republic_hostile: bool,
    pub empire_hostile: bool,
    pub deal_real_damage_to_npcs: bool,
    pub opposing_factions: BTreeSet<i64>,
    pub defended_factions: BTreeSet<i64>,
}

/// Deterministic faction matrix mapping faction package IDs to player
/// attitudes, opposing factions, defended allies, and NPC damage lethality.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactionMatrix {
    /// `false` for Republic players, `true` for Empire players.
    pub empire_player: bool,
    pub entries: BTreeMap<i64, FactionEntry>,
}

impl FactionMatrix {
    pub fn new(empire_player: bool) -> Self {
        Self {
            empire_player,
            entries: BTreeMap::new(),
        }
    }

    pub fn insert(&mut self, id: i64, entry: FactionEntry) {
        self.entries.insert(id, entry);
    }

    pub fn get(&self, id: i64) -> Option<&FactionEntry> {
        self.entries.get(&id)
    }

    /// Returns whether `faction_id` is hostile to the current player faction,
    /// or `None` if `faction_id` is not registered in the matrix.
    pub fn is_hostile_to_player(&self, faction_id: i64) -> Option<bool> {
        let entry = self.entries.get(&faction_id)?;
        Some(if self.empire_player {
            entry.empire_hostile
        } else {
            entry.republic_hostile
        })
    }

    /// Returns whether `a_faction` lists `b_faction` in its opposing factions.
    pub fn opposes_faction(&self, a_faction: i64, b_faction: i64) -> bool {
        self.entries
            .get(&a_faction)
            .is_some_and(|e| e.opposing_factions.contains(&b_faction))
    }

    /// Returns whether `helper_faction` defends `ally_faction` when attacked.
    pub fn defends_faction(&self, helper_faction: i64, ally_faction: i64) -> bool {
        self.entries
            .get(&helper_faction)
            .is_some_and(|e| e.defended_factions.contains(&ally_faction))
    }

    /// Returns whether `faction_id` deals lethal damage in NPC-vs-NPC combat.
    pub fn deals_real_damage(&self, faction_id: i64) -> bool {
        self.entries
            .get(&faction_id)
            .is_some_and(|e| e.deal_real_damage_to_npcs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Alignment, Rules, Unit, World, demo};
    use play::EntityId;

    const REP: i64 = 1_086_966_210_362_573_345;
    const IMP: i64 = -1_855_280_666_668_608_219;
    const HOSTILE1: i64 = 2_335_203_698_424_887_668;
    const HOSTILE2: i64 = 134_927_758_664_102_568;
    const GUARD_HELP: i64 = 42;

    fn sample_matrix(empire_player: bool) -> FactionMatrix {
        let mut m = FactionMatrix::new(empire_player);
        m.insert(
            REP,
            FactionEntry {
                republic_hostile: false,
                empire_hostile: true,
                deal_real_damage_to_npcs: true,
                opposing_factions: BTreeSet::from([IMP, HOSTILE1]),
                defended_factions: BTreeSet::from([REP]),
            },
        );
        m.insert(
            IMP,
            FactionEntry {
                republic_hostile: true,
                empire_hostile: false,
                deal_real_damage_to_npcs: true,
                opposing_factions: BTreeSet::from([REP]),
                defended_factions: BTreeSet::from([IMP]),
            },
        );
        m.insert(
            HOSTILE1,
            FactionEntry {
                republic_hostile: true,
                empire_hostile: true,
                deal_real_damage_to_npcs: false,
                opposing_factions: BTreeSet::from([REP, IMP, HOSTILE2]),
                defended_factions: BTreeSet::new(),
            },
        );
        m.insert(
            HOSTILE2,
            FactionEntry {
                republic_hostile: true,
                empire_hostile: true,
                deal_real_damage_to_npcs: false,
                opposing_factions: BTreeSet::new(),
                defended_factions: BTreeSet::new(),
            },
        );
        m.insert(
            GUARD_HELP,
            FactionEntry {
                republic_hostile: false,
                empire_hostile: false,
                deal_real_damage_to_npcs: true,
                opposing_factions: BTreeSet::from([HOSTILE1]),
                defended_factions: BTreeSet::from([REP]),
            },
        );
        m
    }

    fn test_world(empire_player: bool) -> World {
        let mut w = World::default();
        w.rules = Rules::default();
        w.factions = sample_matrix(empire_player);
        w
    }

    #[test]
    fn crowd_never_opposes_or_defends() {
        let mut w = test_world(false);
        let mut crowd = Unit::new(EntityId(10), 100, [0, 0, 0], false);
        crowd.alignment = Alignment::Crowd;
        crowd.faction_id = Some(HOSTILE1);

        let player = Unit::new(demo::PLAYER, 100, [0, 0, 0], false);
        let mut rep_npc = Unit::new(EntityId(20), 100, [0, 0, 0], false);
        rep_npc.faction_id = Some(REP);

        assert!(!w.opposes(&crowd, &player));
        assert!(!w.opposes(&player, &crowd));
        assert!(!w.opposes(&crowd, &rep_npc));
        assert!(!w.opposes(&rep_npc, &crowd));
        assert!(!w.defends(&crowd, &rep_npc));
        assert!(!w.defends(&rep_npc, &crowd));
        w.units.push(crowd);
    }

    #[test]
    fn player_and_companion_use_faction_attitude_with_hostile_fallback() {
        let mut w = test_world(false);
        let player = Unit::new(demo::PLAYER, 100, [0, 0, 0], false);
        let mut comp = Unit::new(EntityId(2), 100, [0, 0, 0], false);
        comp.master = Some(demo::PLAYER);

        let mut rep_npc = Unit::new(EntityId(10), 100, [0, 0, 0], true);
        rep_npc.faction_id = Some(REP);
        let mut imp_npc = Unit::new(EntityId(11), 100, [0, 0, 0], false);
        imp_npc.faction_id = Some(IMP);
        let fallback_hostile = Unit::new(EntityId(12), 100, [0, 0, 0], true);
        let fallback_friendly = Unit::new(EntityId(13), 100, [0, 0, 0], false);

        w.units.push(player.clone());
        w.units.push(comp.clone());

        // Republic player: rep_npc is friendly despite u.hostile=true; imp_npc is hostile.
        assert!(!w.opposes(&player, &rep_npc));
        assert!(!w.opposes(&rep_npc, &player));
        assert!(w.opposes(&player, &imp_npc));
        assert!(w.opposes(&comp, &imp_npc));
        assert!(!w.opposes(&player, &comp));
        assert!(w.opposes(&player, &fallback_hostile));
        assert!(!w.opposes(&player, &fallback_friendly));

        // Switch to Empire player: attitudes invert.
        w.factions.empire_player = true;
        assert!(w.opposes(&player, &rep_npc));
        assert!(!w.opposes(&player, &imp_npc));
        assert!(!w.opposes(&comp, &imp_npc));
    }

    #[test]
    fn npc_vs_npc_uses_opposing_factions_and_threat_symmetry() {
        let w = test_world(false);
        let mut h1 = Unit::new(EntityId(10), 100, [0, 0, 0], true);
        h1.faction_id = Some(HOSTILE1);
        let mut h2 = Unit::new(EntityId(11), 100, [0, 0, 0], true);
        h2.faction_id = Some(HOSTILE2);

        // HOSTILE1 opposes HOSTILE2, but HOSTILE2 does not list HOSTILE1 unless threatened.
        assert!(w.opposes(&h1, &h2));
        assert!(!w.opposes(&h2, &h1));

        // Once h1 targets h2, h2 opposes h1 symmetrically.
        h1.target = Some(h2.id);
        assert!(w.opposes(&h2, &h1));
    }

    #[test]
    fn alignment_fallback_applies_only_when_faction_id_missing() {
        let w = test_world(false);
        let mut pop_friendly = Unit::new(EntityId(10), 100, [0, 0, 0], false);
        pop_friendly.alignment = Alignment::FriendlyPop;
        let mut pop_mob = Unit::new(EntityId(11), 100, [0, 0, 0], true);
        pop_mob.alignment = Alignment::Mob;
        let mut pop_mob2 = Unit::new(EntityId(12), 100, [0, 0, 0], true);
        pop_mob2.alignment = Alignment::Mob;

        assert!(w.opposes(&pop_friendly, &pop_mob));
        assert!(w.opposes(&pop_mob, &pop_friendly));
        assert!(!w.opposes(&pop_mob, &pop_mob2));
    }

    #[test]
    fn defends_checks_defended_factions() {
        let w = test_world(false);
        let mut guard = Unit::new(EntityId(10), 100, [0, 0, 0], false);
        guard.faction_id = Some(GUARD_HELP);
        let mut rep_npc = Unit::new(EntityId(11), 100, [0, 0, 0], false);
        rep_npc.faction_id = Some(REP);
        let mut imp_npc = Unit::new(EntityId(12), 100, [0, 0, 0], true);
        imp_npc.faction_id = Some(IMP);

        assert!(w.defends(&guard, &rep_npc));
        assert!(!w.defends(&guard, &imp_npc));
        assert!(!w.defends(&guard, &guard));
    }
}
