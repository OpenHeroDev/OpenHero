//! Stealth detection: whether a unit notices a stealthed one.
//!
//! The numbers are the game's global combat values (`dcvStealth*`). How
//! they combine is inferred, because the game runs the check on its server:
//!
//! - A looker starts from a detection score of 100 and loses some for each
//!   metre between the two units: 6.25 a metre when the stealthed unit is in
//!   front of it, 20 when it is to a side and 25 when it is behind.
//! - The score gains 5 for each level the looker has over the stealthed
//!   unit, and loses 5 for each level it lacks.
//! - It gains 5 for each point of the looker's detection level, and loses 5
//!   for each point of the stealthed unit's stealth level. A class stealth
//!   gives 15 stealth levels, and the vanishing abilities give 100.
//! - Weak enemies lose 15. Strong, elite and boss enemies, players and
//!   companions gain 15.
//! - Within 1 metre the score gains 500, so walking into a unit gives the
//!   stealthed one away even under a vanish.
//! - An enemy notices the stealthed unit at a score of 50 or more, and a
//!   player at 25 or more.
//! - An enemy whose score is at least 25 but under 50 is suspicious of the
//!   stealthed unit. It stops and turns to watch it ([inferred]).
//! - An enemy runs this check once every 0.2 to 0.5 seconds, not every
//!   step. OpenHero picks each wait from the unit and the time, so a run
//!   repeats exactly.
//!
//! With those numbers, a standard enemy of the same level sees a unit with
//! no stealth levels from 8 metres in front, 2.5 metres to its side and 2
//! metres behind. It sees a class-stealthed unit of its own level only
//! within 1 metre.

use play::EntityId;

use crate::{ImpactQuadrant, Ms, Unit, World, aura::Stat, impact_quadrant};

/// `dcvStealthBaseDetect`.
pub const BASE: i64 = 100;
/// `dcvStealthDetectFrontFalloff`, `SideFalloff` and `BackFalloff`: score
/// lost per metre, in hundredths.
pub const FALLOFF_FRONT: i64 = 625;
pub const FALLOFF_SIDE: i64 = 2_000;
pub const FALLOFF_BACK: i64 = 2_500;
/// `dcvStealthDetectLevelDifferenceMod`.
pub const PER_LEVEL: i64 = 5;
/// `dcvStealthDetectStealthRatingMod`.
pub const PER_STEALTH_LEVEL: i64 = 5;
/// `dcvStealthDetectDetectionRatingMod`.
pub const PER_DETECTION_LEVEL: i64 = 5;
/// `dcvStealthDetectWeakNPCMod`.
pub const WEAK: i64 = -15;
/// `dcvStealthDetectStrongNPCMod`, `BossNPCMod` and `PlayerMod`.
pub const STRONG: i64 = 15;
/// `dcvStealthDetectAutoDetectRadius` (1 m) and `AutoDetectMod`.
pub const AUTO_RADIUS_CM: i64 = 100;
pub const AUTO_BONUS: i64 = 500;
/// `dcvStealthDetectNPCThreshold`.
pub const NPC_THRESHOLD: i64 = 50;
/// `dcvStealthDetectPlayerThreshold`.
pub const PLAYER_THRESHOLD: i64 = 25;
/// `dcvStealthDetectSuspiciousThreshold`: an enemy at this score or more,
/// but under `NPC_THRESHOLD`, is suspicious.
pub const SUSPICIOUS_THRESHOLD: i64 = 25;
/// The shortest and longest wait between an enemy's detection checks, in
/// milliseconds (`dcvStealthDetectInterval` minimum and maximum).
pub const INTERVAL_MIN_MS: Ms = 200;
pub const INTERVAL_MAX_MS: Ms = 500;

/// How long the unit `who` waits after a check at `now` before its next
/// one: a spread between the two limits that depends only on the unit and
/// the time, so it draws nothing from the world's random numbers.
pub fn detect_interval(who: EntityId, now: Ms) -> Ms {
    let mut x = u64::from(who.0) ^ (now as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 29;
    let span = (INTERVAL_MAX_MS - INTERVAL_MIN_MS) as u64 + 1;
    INTERVAL_MIN_MS + (x % span) as Ms
}

/// The rank's change to a looker's score (`toughness`, `cbtToughness_*`).
fn rank_mod(toughness: u8) -> i64 {
    match toughness {
        2 => WEAK,
        4..=11 => STRONG,
        _ => 0,
    }
}

impl World {
    /// The stealth level of `who` (`cbtStealthEffectiveLevel`, stat 49):
    /// the sum its auras give.
    pub fn stealth_level(&self, who: EntityId) -> i64 {
        i64::from(self.aura_stat(who, Stat::StealthLevel)) / 1_000
    }

    /// The detection level of `who` (`cbtStealthDetectEffectiveLevel`,
    /// stat 50).
    pub fn detection_level(&self, who: EntityId) -> i64 {
        i64::from(self.aura_stat(who, Stat::DetectionLevel)) / 1_000
    }

    /// The detection score `looker` has against the stealthed `target`,
    /// `d2` square centimetres away (see the module notes).
    pub fn detection_score(&self, looker: &Unit, target: &Unit, d2: i64) -> i64 {
        let dx = (target.position[0] - looker.position[0]) as f32;
        let dy = (target.position[1] - looker.position[1]) as f32;
        let from = dx.atan2(dy).to_degrees().round() as i32;
        let falloff = match impact_quadrant(looker.facing_deg, from) {
            ImpactQuadrant::Front => FALLOFF_FRONT,
            ImpactQuadrant::LeftFlank | ImpactQuadrant::RightFlank => FALLOFF_SIDE,
            ImpactQuadrant::Rear => FALLOFF_BACK,
        };
        let cm = crate::isqrt(d2);
        let mut score = BASE * 100 - cm * falloff / 100;
        // Units of unknown level (0) count as the same level.
        if looker.level > 0 && target.level > 0 {
            score += (i64::from(looker.level) - i64::from(target.level)) * PER_LEVEL * 100;
        }
        score += self.detection_level(looker.id) * PER_DETECTION_LEVEL * 100;
        score -= self.stealth_level(target.id) * PER_STEALTH_LEVEL * 100;
        score += rank_mod(looker.toughness) * 100;
        if d2 <= AUTO_RADIUS_CM * AUTO_RADIUS_CM {
            score += AUTO_BONUS * 100;
        }
        score / 100
    }

    /// Whether `looker` notices `target`, `d2` square centimetres away. A
    /// unit out of stealth is always seen; the aggro radius limits that.
    pub fn detects(&self, looker: &Unit, target: &Unit, d2: i64) -> bool {
        if !target.stealthed {
            return true;
        }
        let threshold = if looker.brain.is_some() {
            NPC_THRESHOLD
        } else {
            PLAYER_THRESHOLD
        };
        self.detection_score(looker, target, d2) >= threshold
    }

    /// Whether the enemy `looker` is suspicious of the stealthed `target`:
    /// its score is at the suspicion threshold but short of noticing.
    pub fn suspects(&self, looker: &Unit, target: &Unit, d2: i64) -> bool {
        if !target.stealthed || looker.brain.is_none() {
            return false;
        }
        let score = self.detection_score(looker, target, d2);
        (SUSPICIOUS_THRESHOLD..NPC_THRESHOLD).contains(&score)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aura::{AuraDef, PERMANENT};
    use play::rotation::ability;

    fn pair(at: [i32; 3]) -> (World, EntityId, EntityId) {
        let mut w = World::default();
        let mut npc = Unit::new(EntityId(1), 1_000, [0, 0, 0], true);
        npc.brain = Some(crate::ai::Brain::new([0, 0, 0], vec![], 3_000));
        npc.toughness = 3;
        let mut sneak = Unit::new(EntityId(2), 1_000, at, false);
        sneak.stealthed = true;
        w.units = vec![npc, sneak];
        (w, EntityId(1), EntityId(2))
    }

    fn sees(w: &World) -> bool {
        let (a, b) = (&w.units[0], &w.units[1]);
        w.detects(a, b, crate::dist2(a.position, b.position))
    }

    #[test]
    fn detection_reaches_eight_metres_in_front_and_two_behind() {
        // Facing 0 looks along +y.
        assert!(sees(&pair([0, 790, 0]).0));
        assert!(!sees(&pair([0, 820, 0]).0));
        assert!(sees(&pair([0, -190, 0]).0));
        assert!(!sees(&pair([0, -220, 0]).0));
        assert!(sees(&pair([240, 0, 0]).0));
        assert!(!sees(&pair([270, 0, 0]).0));
    }

    #[test]
    fn stealth_levels_shrink_detection_to_a_metre() {
        let (mut w, _, sneak) = pair([0, 300, 0]);
        let mut cloak = AuraDef::new(ability("t.stealth"), PERMANENT);
        cloak.stats.push((Stat::StealthLevel, 15_000));
        w.apply_aura(sneak, sneak, &cloak);
        assert_eq!(w.stealth_level(sneak), 15);
        assert!(!sees(&w), "a class stealth hides at 3 m");
        w.units[1].position = [0, 90, 0];
        assert!(sees(&w), "within 1 m it is given away");
    }

    #[test]
    fn levels_ranks_and_detection_widen_it() {
        let (mut w, npc, _) = pair([0, 900, 0]);
        assert!(!sees(&w));
        w.units[0].toughness = 4;
        assert!(sees(&w), "a strong enemy sees 2.4 m further");
        w.units[0].toughness = 3;
        w.units[0].level = 72;
        w.units[1].level = 70;
        assert!(sees(&w), "two levels up adds 1.6 m");
        w.units[0].level = 70;
        let mut eyes = AuraDef::new(ability("t.eyes"), PERMANENT);
        eyes.stats.push((Stat::DetectionLevel, 3_000));
        w.apply_aura(npc, npc, &eyes);
        assert!(sees(&w), "3 detection levels add 2.4 m");
    }
}
