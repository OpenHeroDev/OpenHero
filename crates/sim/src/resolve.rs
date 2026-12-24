//! How an attack lands, as SWTOR resolves it (§0 of DESIGN.md: faithful
//! first). The final numbers were the game's servers', so the order of
//! rolls and the base values here come from documented community testing;
//! each is marked [verify] until checked against the game's own data or
//! careful measurement.
//!
//! 1. **Hit.** Weapon attacks (melee, ranged) roll accuracy against the
//!    target's defence; Force and tech attacks roll only against a resist
//!    chance (none, without a buff that grants it). Accuracy over 100%
//!    eats into defence or resist. Periodic ticks don't roll to hit.
//! 2. **Critical or shield**, on one roll from 0 to 100%. A critical hit
//!    takes the start of the roll, as wide as the attacker's critical
//!    chance. A shield takes the next stretch, as wide as the target's
//!    shield chance, so a shield loses chance only when the two add up to
//!    more than 100%. A critical adds the attacker's surge, and any
//!    critical chance over 100% adds to the surge as well. A shielded hit
//!    loses the absorb share. Shields apply only to kinetic and energy
//!    damage, whatever the attack type. The single roll and the damage type
//!    rule are swtor-dx12-emu's, which matches the game's own combat log.
//! 3. **Armour** cuts kinetic and energy damage; internal and elemental
//!    damage ignore it.
//!
//! All shares are in tenths of a percent (per mille) and rolls are integer,
//! so every peer computes the same result from the same seed.

use swtor_prep::combat::Centi;

/// What kind of attack an ability makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Attack {
    #[default]
    Melee,
    Ranged,
    Force,
    Tech,
}

impl Attack {
    /// Weapon attacks can be defended against; Force and tech only resisted.
    pub fn is_weapon(self) -> bool {
        matches!(self, Attack::Melee | Attack::Ranged)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DamageType {
    #[default]
    Kinetic,
    Energy,
    Internal,
    Elemental,
}

impl DamageType {
    pub fn armour_applies(self) -> bool {
        matches!(self, DamageType::Kinetic | DamageType::Energy)
    }
}

/// A unit's combat statistics, in per mille (1000 = 100%), except the two
/// bonuses, which are in hundredths of a point (`Centi`) as health is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub accuracy: i32,
    /// Chance to avoid a weapon attack.
    pub defence: i32,
    /// Chance to resist a Force or tech attack.
    pub resist: i32,
    pub crit: i32,
    /// Extra damage on a critical: 500 is +50%.
    pub surge: i32,
    /// Chance to shield a hit (0 without a shield).
    pub shield: i32,
    /// Share of a shielded hit absorbed.
    pub absorb: i32,
    /// Share of kinetic and energy damage removed by armour.
    pub armour: i32,
    /// What abilities add on top of their standard-health share.
    pub bonus_damage: Centi,
    /// The same for heals.
    pub bonus_healing: Centi,
}

impl Stats {
    /// A player character with no gear bonuses. [verify] 100% accuracy,
    /// 5% defence, 5% critical chance, +50% surge.
    pub const PLAYER: Stats = Stats {
        accuracy: 1000,
        defence: 50,
        resist: 0,
        crit: 50,
        surge: 500,
        shield: 0,
        absorb: 0,
        armour: 0,
        bonus_damage: 0,
        bonus_healing: 0,
    };

    /// A standard enemy: 100% accuracy, 5% defense against a weapon attack
    /// and 5% resistance against a tech or Force one. The emulator
    /// (swtor-dx12-emu) captured live enemies with 5% or 10% melee and
    /// ranged defense; 5% is the lower of the two ([verify] per enemy). No
    /// enemy capture shows Force or tech resistance, so 5% there is a guess.
    /// No NPC record names a shield, so the shield chance stays 0 here, and
    /// nothing in the install carries a crit chance for an NPC.
    pub const STANDARD_ENEMY: Stats = Stats {
        accuracy: 1000,
        defence: 50,
        resist: 50,
        crit: 50,
        surge: 500,
        shield: 0,
        absorb: 0,
        armour: 0,
        bonus_damage: 0,
        bonus_healing: 0,
    };

    /// NPC base combat stats scaled by `toughness` (`2` weak, `3` standard,
    /// `4` strong, `5+` boss/champion) and `armour` damage reduction in per mille.
    /// Bosses (`toughness >= 5`) receive 10% PvE defense and resist (`100`),
    /// while non-bosses receive 5% (`50`).
    pub const fn for_npc(toughness: u8, armour: i32) -> Stats {
        let avoid = if toughness >= 5 { 100 } else { 50 };
        Stats {
            accuracy: 1000,
            defence: avoid,
            resist: avoid,
            crit: 50,
            surge: 500,
            shield: 0,
            absorb: 0,
            armour,
            bonus_damage: 0,
            bonus_healing: 0,
        }
    }
}

impl Default for Stats {
    fn default() -> Self {
        Stats::PLAYER
    }
}

/// Armour's damage reduction, in per mille, from an armour rating and the
/// defender's level, by the game's own per-level numbers
/// (`swtor_prep::stats::armour_reduction`), at most 75%.
pub fn armour_reduction(rating: i64, level: i64) -> i32 {
    if rating <= 0 {
        return 0;
    }
    let level = level.clamp(1, i64::from(u8::MAX)) as u8;
    (swtor_prep::stats::armour_reduction(rating as f32, level) * 10.0).round() as i32
}

/// Scales armor rating by `modifier_permille` (e.g. `+615` for +61.5%
/// from Soresu Form / Ion Cell / Ion Gas Cylinder) before computing armor
/// damage reduction at `level`. Falls back to scaling `base_dr` when
/// `rating` or `level` is 0.
pub fn scaled_armour_reduction(
    base_dr: i32,
    rating: i64,
    level: i64,
    modifier_permille: i32,
) -> i32 {
    if rating > 0 && level > 0 {
        let scaled_rating = rating * i64::from((1_000 + modifier_permille).max(0)) / 1_000;
        armour_reduction(scaled_rating, level)
    } else {
        (base_dr * (1_000 + modifier_permille) / 1_000).clamp(0, 750)
    }
}

/// An ability's direct damage before the attack roll, from its numbers in
/// the game's data (`fmt_swtor::gom::known::Damage`): the commonly cited
/// formula, coefficient x bonus damage + standard-health share x standard
/// health + (1 + amount modifier) x weapon damage. The amount modifier
/// scales the weapon's part only, and at -1 or below removes it. Standard
/// health is a per-level table, bonus damage comes from the attacker's
/// stats and the weapon's damage from the weapon table
/// (`cbtWeaponPerLevelPrototype`); `weapon_min..weapon_max` is 0 for an
/// ability that strikes with no weapon. `roll` picks between each range's
/// minimum and maximum, 0..=1000. [verify] the rounding against the game.
#[allow(clippy::too_many_arguments)]
pub fn ability_damage(
    coefficient: f32,
    standard_health_min: f32,
    standard_health_max: f32,
    amount_modifier: f32,
    bonus_damage: f32,
    standard_health: f32,
    weapon_min: f32,
    weapon_max: f32,
    roll: i32,
) -> Centi {
    let t = roll.clamp(0, 1000) as f32 / 1000.0;
    let share = standard_health_min + (standard_health_max - standard_health_min) * t;
    // NPC attacks carry -1 with a standard-health share (Hilt Strike, Rifle
    // Shot): no weapon part, the share alone.
    let weapon = if amount_modifier <= -1.0 {
        0.0
    } else {
        (1.0 + amount_modifier) * (weapon_min + (weapon_max - weapon_min) * t)
    };
    let raw = coefficient * bonus_damage + share * standard_health + weapon;
    (raw * 100.0).round() as Centi
}

#[cfg(test)]
mod ability_damage_tests {
    use super::*;

    #[test]
    fn an_amount_modifier_of_minus_one_keeps_the_share() {
        // Hilt Strike: coefficient 1, share 0.09..0.115, modifier -1.
        let low = ability_damage(1.0, 0.09, 0.115, -1.0, 0.0, 10_000.0, 500.0, 900.0, 0);
        let high = ability_damage(1.0, 0.09, 0.115, -1.0, 0.0, 10_000.0, 500.0, 900.0, 1000);
        assert_eq!((low, high), (90_000, 115_000), "-1 drops the weapon");
    }

    #[test]
    fn the_amount_modifier_scales_only_the_weapon() {
        // Slash: share 0.1 of 10,000 and a 100..200 weapon at +8%.
        assert_eq!(
            ability_damage(1.66, 0.1, 0.1, 0.08, 0.0, 10_000.0, 100.0, 200.0, 0),
            100_000 + 10_800
        );
        assert_eq!(
            ability_damage(1.66, 0.1, 0.1, 0.08, 0.0, 10_000.0, 100.0, 200.0, 1000),
            100_000 + 21_600
        );
        // Bonus damage is never scaled by it.
        assert_eq!(
            ability_damage(1.0, 0.0, 0.0, -0.5, 1_000.0, 10_000.0, 100.0, 100.0, 0),
            100_000 + 5_000
        );
    }
}

/// An ability's healing before the roll, from its numbers in the game's
/// data: coefficient x bonus healing + standard-health share x standard
/// health. A heal has no amount modifier and no weapon, so the damage
/// formula's other terms do not apply. `roll` picks between the share's
/// minimum and maximum, 0..=1000. [verify] the formula against the game.
pub fn ability_healing(
    coefficient: f32,
    standard_health_min: f32,
    standard_health_max: f32,
    bonus_healing: f32,
    standard_health: f32,
    roll: i32,
) -> Centi {
    let share = standard_health_min
        + (standard_health_max - standard_health_min) * (roll.clamp(0, 1000) as f32 / 1000.0);
    ((coefficient * bonus_healing + share * standard_health) * 100.0).round() as Centi
}

/// A character sheet ([`swtor_prep::stats::Sheet`]) as the percentages an
/// attack's resolution reads, in per mille.
pub fn stats_from_sheet(sheet: &swtor_prep::stats::Sheet) -> Stats {
    let per_mille = |percent: f32| (percent * 10.0).round() as i32;
    Stats {
        accuracy: per_mille(sheet.accuracy_percent),
        defence: per_mille(sheet.defence_percent),
        resist: 0,
        crit: per_mille(sheet.crit_percent),
        surge: per_mille(sheet.surge_percent),
        shield: per_mille(sheet.shield_percent),
        absorb: per_mille(sheet.absorb_percent),
        armour: per_mille(sheet.damage_reduction_percent),
        bonus_damage: (sheet.bonus_damage * 100.0).round() as Centi,
        bonus_healing: (sheet.bonus_healing * 100.0).round() as Centi,
    }
}

/// A heal as the world resolves it: the ability's own numbers through
/// [`ability_healing`] with the caster's bonus healing, a roll inside the
/// ability's range, and a critical when the caster's critical chance says
/// so (a critical adds their surge). Heals never roll to hit, are never
/// shielded and lose nothing to armour. [verify] that a heal can crit, and
/// that nothing cuts it.
pub fn heal(
    coefficient: f32,
    standard_health_min: f32,
    standard_health_max: f32,
    standard_health: f32,
    stats: &Stats,
    rng: &mut Rng,
) -> (Centi, bool) {
    let roll = (rng.next_u64() % 1001) as i32;
    let base = ability_healing(
        coefficient,
        standard_health_min,
        standard_health_max,
        stats.bonus_healing as f32 / 100.0,
        standard_health,
        roll,
    );
    if rng.chance(stats.crit) {
        (base * (1000 + i64::from(stats.surge)) / 1000, true)
    } else {
        (base, false)
    }
}

/// A small, fast, seedable random number generator (SplitMix64). Its state
/// is part of the world, so peers stay in step and replays repeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A roll from 0 to 999, for a table of chances in per mille.
    pub fn roll(&mut self) -> i32 {
        (self.next_u64() % 1000) as i32
    }

    /// True with a chance of `per_mille` in 1000.
    pub fn chance(&mut self, per_mille: i32) -> bool {
        if per_mille <= 0 {
            return false;
        }
        if per_mille >= 1000 {
            return true;
        }
        ((self.next_u64() % 1000) as i32) < per_mille
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A weapon attack that did not land. `missed` is true when the roll
    /// fell in the attacker's own accuracy shortfall (below 100%), and
    /// false when the target's defence turned it aside.
    Defended { missed: bool },
    /// A Force or tech attack the target resisted.
    Resisted,
    Hit {
        amount: Centi,
        critical: bool,
        shielded: bool,
    },
}

/// An attack's description, as its ability gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Strike {
    pub attack: Attack,
    pub damage_type: DamageType,
    pub damage: Centi,
    pub can_crit: bool,
    /// A periodic tick: never rolls to hit. [verify]
    pub periodic: bool,
}

/// Resolves one attack. Rolls are drawn in a fixed order, only as needed.
pub fn resolve(s: Strike, attacker: &Stats, target: &Stats, rng: &mut Rng) -> Outcome {
    resolve_with_dr(s, attacker, target, 0, rng)
}

/// Resolves one attack with an explicit `internal_elemental_dr` (in per mille,
/// clamped to `0..=750`) applied when `Internal` or `Elemental` damage
/// bypasses armor.
pub fn resolve_with_dr(
    s: Strike,
    attacker: &Stats,
    target: &Stats,
    internal_elemental_dr: i32,
    rng: &mut Rng,
) -> Outcome {
    if !s.periodic {
        // The attack lands when the roll is under accuracy less avoidance:
        // accuracy over 100% eats into the target's avoidance, and
        // accuracy under 100% (an off-hand strike) misses more.
        let avoid = if s.attack.is_weapon() {
            target.defence
        } else {
            target.resist
        };
        // One roll from 0 to 999, drawn only when the chance is neither 0
        // nor certain, as `Rng::chance` draws it. The attacker's accuracy
        // shortfall takes the start of the avoided stretch and the
        // target's avoidance takes the rest.
        let avoided = (1000 - (attacker.accuracy - avoid)).clamp(0, 1000);
        if avoided > 0 {
            let roll = if avoided >= 1000 { 0 } else { rng.roll() };
            if roll < avoided {
                let shortfall = (1000 - attacker.accuracy).max(0);
                return if s.attack.is_weapon() {
                    Outcome::Defended {
                        missed: roll < shortfall,
                    }
                } else {
                    Outcome::Resisted
                };
            }
        }
    }
    // Roll 2: critical hits first, then the shield, on one roll. The game
    // has no glancing blow of its own: its "glance" stats are the shield's.
    let crit_chance = if s.can_crit { attacker.crit.max(0) } else { 0 };
    let shield_chance = if s.damage_type.armour_applies() {
        target.shield.clamp(0, 1000)
    } else {
        0
    };
    let (critical, shielded) = if crit_chance >= 1000 {
        (true, false)
    } else if crit_chance > 0 || shield_chance > 0 {
        let roll = rng.roll();
        (
            roll < crit_chance,
            roll >= crit_chance && roll < crit_chance + shield_chance,
        )
    } else {
        (false, false)
    };
    let mut amount = s.damage;
    if critical {
        let overflow = (crit_chance - 1000).max(0);
        amount += amount * (attacker.surge + overflow) as i64 / 1000;
    }
    if shielded {
        amount -= amount * target.absorb as i64 / 1000;
    }
    if s.damage_type.armour_applies() {
        amount -= amount * target.armour as i64 / 1000;
    } else {
        let dr = internal_elemental_dr.clamp(0, 750) as i64;
        if dr > 0 {
            amount -= amount * dr / 1000;
        }
    }
    Outcome::Hit {
        amount: amount.max(0),
        critical,
        shielded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(n: u32, mut f: impl FnMut() -> bool) -> i32 {
        ((0..n).filter(|_| f()).count() as u64 * 1000 / n as u64) as i32
    }

    #[test]
    fn weapon_attacks_land_about_accuracy_minus_defence() {
        let mut rng = Rng(7);
        let s = Strike {
            attack: Attack::Melee,
            damage: 1000,
            ..Default::default()
        };
        let landed = rate(20_000, || {
            matches!(
                resolve(s, &Stats::PLAYER, &Stats::STANDARD_ENEMY, &mut rng),
                Outcome::Hit { .. }
            )
        });
        // The install's avoidance is 5%, so 95% of weapon attacks land.
        assert!((935..=965).contains(&landed), "{landed}");
        // 105% accuracy cancels 5% defence, and more never hurts.
        let sharp = Stats {
            accuracy: 1100,
            ..Stats::PLAYER
        };
        let landed = rate(5_000, || {
            matches!(
                resolve(s, &sharp, &Stats::STANDARD_ENEMY, &mut rng),
                Outcome::Hit { .. }
            )
        });
        assert_eq!(landed, 1000);
    }

    #[test]
    fn a_shortfall_misses_and_defence_turns_aside() {
        let mut rng = Rng(3);
        let s = Strike {
            attack: Attack::Melee,
            damage: 1000,
            ..Default::default()
        };
        // 70% accuracy against no defence: every failure is a miss.
        let weak = Stats {
            accuracy: 700,
            ..Stats::PLAYER
        };
        let open = Stats {
            defence: 0,
            ..Stats::STANDARD_ENEMY
        };
        let mut misses = 0;
        for _ in 0..2_000 {
            match resolve(s, &weak, &open, &mut rng) {
                Outcome::Defended { missed } => {
                    assert!(missed);
                    misses += 1;
                }
                Outcome::Hit { .. } => {}
                Outcome::Resisted => panic!("a weapon attack is never resisted"),
            }
        }
        assert!((500..=700).contains(&misses), "{misses}");
        // Full accuracy against 30% defence: no failure is a miss.
        let guarded = Stats {
            defence: 300,
            ..Stats::STANDARD_ENEMY
        };
        for _ in 0..2_000 {
            if let Outcome::Defended { missed } = resolve(s, &Stats::PLAYER, &guarded, &mut rng) {
                assert!(!missed);
            }
        }
    }

    #[test]
    fn force_and_tech_ignore_defence() {
        let mut rng = Rng(1);
        let s = Strike {
            attack: Attack::Force,
            damage: 1000,
            ..Default::default()
        };
        // Defence alone, so the enemy's own 5% Force resistance does not
        // stand in for a dodge.
        let dodgy = Stats {
            defence: 900,
            resist: 0,
            ..Stats::STANDARD_ENEMY
        };
        let landed = rate(2_000, || {
            matches!(
                resolve(s, &Stats::PLAYER, &dodgy, &mut rng),
                Outcome::Hit { .. }
            )
        });
        assert_eq!(landed, 1000);
        let resists = Stats {
            resist: 1000,
            ..Stats::STANDARD_ENEMY
        };
        assert_eq!(
            resolve(s, &Stats::PLAYER, &resists, &mut rng),
            Outcome::Resisted
        );
    }

    #[test]
    fn criticals_shields_and_armour() {
        let mut rng = Rng(3);
        let always = Stats {
            crit: 1000,
            ..Stats::PLAYER
        };
        let s = Strike {
            attack: Attack::Tech,
            damage: 1000,
            can_crit: true,
            ..Default::default()
        };
        assert_eq!(
            resolve(s, &always, &Stats::PLAYER, &mut rng),
            Outcome::Hit {
                amount: 1500,
                critical: true,
                shielded: false
            }
        );
        let tank = Stats {
            shield: 1000,
            absorb: 300,
            armour: 400,
            ..Stats::PLAYER
        };
        let never = Stats {
            crit: 0,
            ..Stats::PLAYER
        };
        assert_eq!(
            resolve(s, &never, &tank, &mut rng),
            Outcome::Hit {
                amount: 420,
                critical: false,
                shielded: true
            },
            "1000, 30% absorbed, then 40% armour"
        );
        let internal = Strike {
            damage_type: DamageType::Internal,
            ..s
        };
        assert_eq!(
            resolve(internal, &never, &tank, &mut rng),
            Outcome::Hit {
                amount: 1000,
                critical: false,
                shielded: false
            },
            "internal damage ignores shields and armour"
        );
    }

    /// Roll 2 is one table. With 30% critical chance and 50% shield, the
    /// first 30% of rolls crit, the next 50% are shielded and the last 20%
    /// are plain hits. With 70% and 50%, the shield only gets the last 30%.
    #[test]
    fn roll2_single_table_crit_pushes_shield() {
        let attacker = |crit| Stats {
            crit,
            ..Stats::PLAYER
        };
        let tank = Stats {
            shield: 500,
            absorb: 300,
            ..Stats::PLAYER
        };
        let s = Strike {
            attack: Attack::Tech,
            damage: 1000,
            can_crit: true,
            ..Default::default()
        };
        let tally = |crit: i32| {
            let mut rng = Rng(11);
            let (mut c, mut sh, mut plain) = (0, 0, 0);
            for _ in 0..20_000 {
                match resolve(s, &attacker(crit), &tank, &mut rng) {
                    Outcome::Hit {
                        critical: true,
                        shielded,
                        ..
                    } => {
                        assert!(!shielded, "a critical is never shielded");
                        c += 1
                    }
                    Outcome::Hit { shielded: true, .. } => sh += 1,
                    _ => plain += 1,
                }
            }
            (c * 1000 / 20_000, sh * 1000 / 20_000, plain * 1000 / 20_000)
        };
        let (c, sh, plain) = tally(300);
        assert!((285..=315).contains(&c), "{c}");
        assert!((485..=515).contains(&sh), "{sh}");
        assert!((185..=215).contains(&plain), "{plain}");
        let (c, sh, plain) = tally(700);
        assert!((685..=715).contains(&c), "{c}");
        assert!((285..=315).contains(&sh), "{sh}");
        assert!(plain <= 5, "{plain}");
        // Critical chance over 100% adds its overflow to the surge.
        let mut rng = Rng(1);
        assert_eq!(
            resolve(s, &attacker(1100), &tank, &mut rng),
            Outcome::Hit {
                amount: 1600,
                critical: true,
                shielded: false
            }
        );
    }

    /// Internal and elemental damage is never shielded and ignores armour.
    #[test]
    fn internal_elemental_bypass_armor_and_shield() {
        let mut rng = Rng(3);
        let tank = Stats {
            shield: 1000,
            absorb: 300,
            armour: 400,
            ..Stats::PLAYER
        };
        let never = Stats {
            crit: 0,
            ..Stats::PLAYER
        };
        for damage_type in [DamageType::Internal, DamageType::Elemental] {
            let s = Strike {
                attack: Attack::Tech,
                damage_type,
                damage: 1000,
                can_crit: true,
                ..Default::default()
            };
            assert_eq!(
                resolve(s, &never, &tank, &mut rng),
                Outcome::Hit {
                    amount: 1000,
                    critical: false,
                    shielded: false
                },
                "{damage_type:?}"
            );
        }
        // Energy is shielded and armoured, whatever the attack type.
        let s = Strike {
            attack: Attack::Force,
            damage_type: DamageType::Energy,
            damage: 1000,
            can_crit: true,
            ..Default::default()
        };
        assert_eq!(
            resolve(s, &never, &tank, &mut rng),
            Outcome::Hit {
                amount: 420,
                critical: false,
                shielded: true
            }
        );
    }

    #[test]
    fn periodic_ticks_never_miss() {
        let mut rng = Rng(9);
        let s = Strike {
            attack: Attack::Melee,
            damage: 100,
            periodic: true,
            ..Default::default()
        };
        let wall = Stats {
            defence: 1000,
            ..Stats::STANDARD_ENEMY
        };
        assert!(matches!(
            resolve(s, &Stats::PLAYER, &wall, &mut rng),
            Outcome::Hit { .. }
        ));
    }

    #[test]
    fn same_seed_same_rolls() {
        let (mut a, mut b) = (Rng(42), Rng(42));
        assert!((0..100).all(|_| a.next_u64() == b.next_u64()));
        assert_ne!(Rng(1).next_u64(), Rng(2).next_u64());
    }

    #[test]
    fn ability_damage_formula() {
        // 1.87 x 1000 bonus + 0.167..0.207 of 10000 standard health.
        // 1,870 + 1,670, no weapon.
        assert_eq!(
            ability_damage(1.87, 0.167, 0.207, 0.01, 1000.0, 10000.0, 0.0, 0.0, 0),
            354_000
        );
        let low = ability_damage(1.87, 0.167, 0.207, 0.01, 1000.0, 10000.0, 0.0, 0.0, 0);
        let high = ability_damage(1.87, 0.167, 0.207, 0.01, 1000.0, 10000.0, 0.0, 0.0, 1000);
        assert!(high > low);
    }

    #[test]
    fn ability_healing_formula() {
        // 1.8 x 500 bonus healing + 0.12..0.14 of 10,000 standard health.
        let low = ability_healing(1.8, 0.12, 0.14, 500.0, 10_000.0, 0);
        let high = ability_healing(1.8, 0.12, 0.14, 500.0, 10_000.0, 1000);
        assert_eq!(low, 210_000);
        assert_eq!(high, 230_000);
        assert!(high > low);
    }

    #[test]
    fn a_sheet_becomes_the_percentages_an_attack_reads() {
        let sheet = swtor_prep::stats::sheet(
            &swtor_prep::stats::Ratings {
                level: 50,
                crit: 400.0,
                surge: 200.0,
                ..swtor_prep::stats::Ratings::default()
            },
            &swtor_prep::stats::Curves::level_50(),
        );
        let stats = stats_from_sheet(&sheet);
        assert_eq!(stats.accuracy, 1000);
        assert_eq!(stats.defence, 50);
        assert_eq!(stats.surge, (sheet.surge_percent * 10.0).round() as i32);
        assert!(stats.crit > 50);
    }

    #[test]
    fn armour_formula() {
        assert_eq!(armour_reduction(0, 50), 0);
        // 8000 armour on a level 50 defender: 8000 / (8000 + 10000 + 800),
        // 42.55%.
        assert_eq!(armour_reduction(8_000, 50), 426);
    }

    #[test]
    fn soresu_scales_armor_rating_rather_than_damage_reduction() {
        let base_rating = 8_000;
        let base_dr = armour_reduction(base_rating, 50);
        let scaled = scaled_armour_reduction(base_dr, base_rating, 50, 615);
        // 8000 * 1.615 = 12,920 -> 12920 / (12920 + 10800) = 54.47% (545 per mille).
        // Scaling base_dr (426) directly would have given 688 per mille.
        assert_eq!(scaled, 545);
        assert!(scaled < (base_dr * 1615 / 1000));
    }

    #[test]
    fn internal_and_elemental_use_internal_elemental_dr_not_armour() {
        let mut rng = Rng(1);
        let attacker = Stats {
            crit: 0,
            ..Stats::PLAYER
        };
        let target = Stats {
            defence: 0,
            resist: 0,
            armour: 500,
            shield: 0,
            ..Stats::STANDARD_ENEMY
        };
        let kinetic = Strike {
            damage_type: DamageType::Kinetic,
            damage: 1_000,
            can_crit: false,
            ..Default::default()
        };
        let internal = Strike {
            damage_type: DamageType::Internal,
            damage: 1_000,
            can_crit: false,
            ..Default::default()
        };
        assert_eq!(
            resolve_with_dr(kinetic, &attacker, &target, 100, &mut rng),
            Outcome::Hit {
                amount: 500,
                critical: false,
                shielded: false,
            }
        );
        assert_eq!(
            resolve_with_dr(internal, &attacker, &target, 100, &mut rng),
            Outcome::Hit {
                amount: 900,
                critical: false,
                shielded: false,
            }
        );
    }

    #[test]
    fn npc_stats_scale_by_toughness() {
        let std_npc = Stats::for_npc(3, 200);
        let boss = Stats::for_npc(6, 350);
        assert_eq!(std_npc.defence, 50);
        assert_eq!(std_npc.resist, 50);
        assert_eq!(boss.defence, 100);
        assert_eq!(boss.resist, 100);
        assert_eq!(
            crate::tuning::npc_armour_weight(2),
            crate::tuning::NPC_ARMOUR_LIGHT
        );
        assert_eq!(
            crate::tuning::npc_armour_weight(3),
            crate::tuning::NPC_ARMOUR_MEDIUM
        );
        assert_eq!(
            crate::tuning::npc_armour_weight(6),
            crate::tuning::NPC_ARMOUR_HEAVY
        );
    }
}
