//! SWTOR stats as the numbers KJK's combat reads.
//!
//! KJK's real-time combat keeps KOTOR's numbers (`docs/COMBAT.md`, "A
//! hit"): the share of a blow that lands is `p = (21 + AB − defence) / 20`
//! (held to 5–95%), Strength adds to melee damage, Dexterity to defence up
//! to the armour's cap, a weapon crits on its threat range with its
//! multiplier, and items guard each damage type in percent. This module
//! works out the fields of `sim::combat::sheet::Sheet` (and the weapon's)
//! that give a SWTOR character the same expected results, so that KJK's
//! combat code and rulebook stay as they are.
//!
//! The mapping:
//!
//! | SWTOR | KJK |
//! |---|---|
//! | Endurance / max health | `max_hp` (Constitution stays 10) |
//! | Mastery | Strength (melee) or Dexterity (ranged); Wisdom and Charisma for Force users |
//! | Power | the weapon's damage bonus (and ranged Mastery, which KOTOR's DEX does not add to damage) |
//! | Accuracy, Defense | attack and defence, so that `p` is accuracy − defense |
//! | Critical chance and size | the weapon's threat range and multiplier |
//! | Alacrity | a pace, for the attack cadence and cooldowns |
//! | Armor rating | immunity in percent against kinetic (bludgeoning, piercing, slashing) and energy |
//! | Force pool | `max_fp` |
//!
//! Internal and elemental damage ignore armour in SWTOR: give those blows a
//! damage type that the armour's immunity leaves alone.
//!
//! Every coefficient is in [`Calibration`]; its defaults are placeholders
//! to tune against a test fight (hits to kill, damage per hit), as KJK's
//! `kjk combat worked` checks KOTOR's fights.

/// `Ability` order in KJK (`sim::combat::sheet::Ability`).
pub const STRENGTH: usize = 0;
pub const DEXTERITY: usize = 1;
pub const CONSTITUTION: usize = 2;
pub const INTELLIGENCE: usize = 3;
pub const WISDOM: usize = 4;
pub const CHARISMA: usize = 5;

/// KOTOR's damage type rows (`sim::combat::sheet::type_rows`).
pub const BLUDGEONING: usize = 0;
pub const PIERCING: usize = 1;
pub const SLASHING: usize = 2;
pub const ENERGY: usize = 12;
/// `sim::combat::sheet::DAMAGE_TYPES`.
pub const DAMAGE_TYPES: usize = 13;

/// How the character's main weapon delivers its blows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Melee,
    Ranged,
}

/// A SWTOR character's stats, as the character sheet shows them
/// (percentages already worked out from ratings: [`diminishing`] does
/// that where only a rating is known).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwtorStats {
    pub level: u8,
    pub delivery: Delivery,
    pub force_user: bool,
    /// Maximum health.
    pub max_health: f32,
    pub mastery: f32,
    pub power: f32,
    /// Chance to hit before the target's defense, percent (100 is SWTOR's
    /// base for weapon attacks).
    pub accuracy_percent: f32,
    /// Chance to avoid a weapon attack, percent.
    pub defense_percent: f32,
    /// Critical chance, percent.
    pub critical_percent: f32,
    /// What a critical adds, percent (50 is half again).
    pub critical_bonus_percent: f32,
    /// Activation speed, percent.
    pub alacrity_percent: f32,
    /// Damage reduction from armour, percent (kinetic and energy).
    pub damage_reduction_percent: f32,
    /// The Force pool, for a Force user.
    pub force_pool: f32,
}

/// How a SWTOR critical becomes KOTOR's threat range and multiplier, whose
/// steps are coarse (5% of a d20, and whole multiples).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CritModel {
    /// Keep the average damage crits add: a ×2 multiplier, its threat
    /// range sized so that chance × extra matches SWTOR's. Crits come as
    /// often as their size allows, so smaller SWTOR crits come less often.
    KeepAverage,
    /// Keep the chance (in 5% steps), the multiplier rounded.
    KeepChance,
}

/// Every coefficient of the mapping. The defaults are placeholders.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calibration {
    /// KOTOR hit points per SWTOR health point (SWTOR's thousands become
    /// KOTOR's tens or hundreds).
    pub hp_per_health: f32,
    /// KOTOR Force points per point of the SWTOR Force pool.
    pub fp_per_force: f32,
    /// Ability score points per point of Mastery, before the level's
    /// share: Mastery grows with level, so its score is Mastery ÷ level ×
    /// this.
    pub score_per_mastery_per_level: f32,
    /// Base attack bonus per level (KOTOR's Jedi classes give 1).
    pub bab_per_level: f32,
    /// Weapon damage bonus per point of Power, and of ranged Mastery, per
    /// level (the same level share as above).
    pub damage_per_power_per_level: f32,
    pub critical_model: CritModel,
    /// The highest ability score the mapping gives.
    pub score_cap: u8,
}

impl Default for Calibration {
    fn default() -> Calibration {
        Calibration {
            hp_per_health: 0.02,
            fp_per_force: 1.0,
            score_per_mastery_per_level: 0.12,
            bab_per_level: 1.0,
            damage_per_power_per_level: 0.05,
            critical_model: CritModel::KeepAverage,
            score_cap: 40,
        }
    }
}

/// The KJK numbers for a SWTOR character. Copy each into its field:
/// `abilities`, `level`, `bab`, `max_hp`, `max_fp`, `defence` and `attack`
/// onto the `Sheet`; `crit_threat`, `crit_mult` and `damage_bonus` onto
/// its main `Weapon` (adding to the weapon's own); `immunity` into its
/// `Guards`; `pace_percent` wherever the cadence and cooldowns are scaled.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetFields {
    pub abilities: [u8; 6],
    pub level: u8,
    pub bab: u8,
    pub max_hp: u16,
    pub max_fp: u16,
    /// `Sheet::defence`: what defence needs beyond 10 + the Dexterity
    /// modifier (no armour cap assumed) to reach SWTOR's defense.
    pub defence: i8,
    /// `Sheet::attack`: what the attack bonus needs beyond the base attack
    /// bonus and the delivery's ability modifier to reach SWTOR's accuracy.
    pub attack: i8,
    pub crit_threat: u8,
    pub crit_mult: u8,
    pub damage_bonus: i8,
    pub immunity: [i8; DAMAGE_TYPES],
    pub pace_percent: u16,
}

/// KOTOR's ability modifier.
pub fn modifier(score: u8) -> i32 {
    (i32::from(score) - 10).div_euclid(2)
}

/// The attack bonus and defence KJK's margin needs for `accuracy` against
/// `defense` (both percent): `p = (21 + AB − D) / 20` equals accuracy −
/// defense when AB is 20 × accuracy − 11 and D is 10 + 20 × defense.
pub fn margin_targets(accuracy_percent: f32, defense_percent: f32) -> (i32, i32) {
    let ab = (20.0 * accuracy_percent / 100.0 - 11.0).round() as i32;
    let defence = (10.0 + 20.0 * defense_percent / 100.0).round() as i32;
    (ab, defence)
}

/// KJK's share of a blow that lands (`docs/COMBAT.md`, "A hit").
pub fn landing_share(attack_bonus: i32, defence: i32) -> f32 {
    ((21 + attack_bonus - defence) as f32 / 20.0).clamp(0.05, 0.95)
}

/// The threat range (faces of the d20 that crit) and multiplier for a
/// critical chance and size.
pub fn critical(chance_percent: f32, bonus_percent: f32, model: CritModel) -> (u8, u8) {
    match model {
        CritModel::KeepAverage => {
            // Extra damage per blow on average: chance × bonus. With a ×2
            // multiplier a crit adds 100%, so the range covers chance ×
            // bonus ÷ 100 of the die, in 5% faces.
            let extra = chance_percent * bonus_percent / 100.0;
            ((extra / 5.0).round().clamp(1.0, 20.0) as u8, 2)
        }
        CritModel::KeepChance => {
            let threat = (chance_percent / 5.0).round().clamp(1.0, 20.0) as u8;
            let mult = (1.0 + bonus_percent / 100.0).round().clamp(2.0, 5.0) as u8;
            (threat, mult)
        }
    }
}

/// SWTOR's diminishing returns, rating to percent, in the shape its early
/// community formulas take: `cap × (1 − (1 − 0.01 ÷ cap)^((rating ÷
/// level) ÷ coefficient))`, with `cap` and the result as fractions of 1 and
/// the level at least `level_floor`. [verify] the constants for the build
/// you read: they changed with the level cap.
pub fn diminishing(rating: f32, level: u8, cap: f32, coefficient: f32, level_floor: u8) -> f32 {
    let level = f32::from(level.max(level_floor).max(1));
    let cap = cap.max(1e-6);
    let base = (1.0 - 0.01 / cap).max(0.0);
    100.0 * cap * (1.0 - base.powf((rating.max(0.0) / level) / coefficient.max(1e-6)))
}

/// The per-level multiplier in the armour formula, levels 1 to 85, from the
/// game's `dcvCombatSystemsPerLevelPrototype`
/// (`dcvArmorDamageReductionLevelMultiplier_2`). It is 200 for every level
/// up to 50, and 389.99 from level 80 on.
const ARMOUR_LEVEL_MULTIPLIER_51_TO_80: [f32; 30] = [
    208.0, 216.0, 224.0, 232.0, 240.0, 244.0, 248.0, 252.0, 256.0, 260.0, // 51-60
    268.0, 275.0, 283.0, 290.0, 298.0, 299.0, 301.0, 302.0, 304.0, 305.0, // 61-70
    314.0, 323.0, 331.0, 340.0, 349.0, 357.8, 366.3, 374.45, 382.3, 389.99, // 71-80
];

/// The multiplier for `level` (see [`armour_reduction`]).
pub fn armour_level_multiplier(level: u8) -> f32 {
    match level {
        0..=50 => 200.0,
        51..=80 => ARMOUR_LEVEL_MULTIPLIER_51_TO_80[usize::from(level - 51)],
        _ => 389.99,
    }
}

/// The armour formula's constant term at every level
/// (`dcvArmorDamageReductionAdditive_2`).
pub const ARMOUR_ADDITIVE: f32 = 800.0;
/// The most damage armour can take away, percent, at every level
/// (`dcvArmorDamageReductionMax_2`, 0.75).
pub const ARMOUR_REDUCTION_CAP: f32 = 75.0;

/// Damage reduction from an armour rating, percent, at the defender's
/// level: `armor ÷ (armor + multiplier × level + 800)`, at most 75%. The
/// numbers are the game's own (`dcvCombatSystemsPerLevelPrototype`). The
/// formula's shape and the use of the defender's level are the emulator's
/// (swtor-dx12-emu), and they reproduce the level 75 constant the game was
/// measured at, 26,975.
pub fn armour_reduction(armor: f32, level: u8) -> f32 {
    let armor = armor.max(0.0);
    let level = level.max(1);
    let divisor = armor + armour_level_multiplier(level) * f32::from(level) + ARMOUR_ADDITIVE;
    (100.0 * armor / divisor.max(1e-6)).min(ARMOUR_REDUCTION_CAP)
}

/// SWTOR's NPC ranks (from the NPC classification and `npp` packages).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NpcRank {
    Weak,
    Standard,
    Strong,
    Elite,
    Champion,
    Boss,
}

impl NpcRank {
    /// How much health a rank has against a standard enemy of its level.
    /// Placeholders, to tune with the rest.
    pub fn health_multiplier(self) -> f32 {
        match self {
            NpcRank::Weak => 0.5,
            NpcRank::Standard => 1.0,
            NpcRank::Strong => 2.0,
            NpcRank::Elite => 4.0,
            NpcRank::Champion => 8.0,
            NpcRank::Boss => 12.0,
        }
    }
}

fn clamp_i8(v: f32) -> i8 {
    v.round().clamp(f32::from(i8::MIN), f32::from(i8::MAX)) as i8
}

fn clamp_u16(v: f32) -> u16 {
    v.round().clamp(0.0, f32::from(u16::MAX)) as u16
}

/// The KJK numbers for `stats`.
pub fn sheet_fields(stats: &SwtorStats, calibration: &Calibration) -> SheetFields {
    let level = stats.level.max(1);
    let per_level = 1.0 / f32::from(level);
    let mastery_score = {
        let score =
            10.0 + stats.mastery.max(0.0) * per_level * calibration.score_per_mastery_per_level;
        score.round().clamp(3.0, f32::from(calibration.score_cap)) as u8
    };

    let mut abilities = [10u8; 6];
    let primary = match stats.delivery {
        Delivery::Melee => STRENGTH,
        Delivery::Ranged => DEXTERITY,
    };
    abilities[primary] = mastery_score;
    if stats.force_user {
        abilities[WISDOM] = mastery_score;
        abilities[CHARISMA] = mastery_score;
    }
    let _ = (CONSTITUTION, INTELLIGENCE); // stay at 10: health is set directly

    let bab = (f32::from(level) * calibration.bab_per_level)
        .round()
        .clamp(0.0, 255.0) as u8;
    let (ab_target, defence_target) = margin_targets(stats.accuracy_percent, stats.defense_percent);
    // KJK adds the delivery's modifier to the attack bonus (STR melee, DEX
    // ranged) and DEX to defence: take them back out, so Mastery changes
    // damage only, as in SWTOR.
    let attack = ab_target - i32::from(bab) - modifier(abilities[primary]);
    let defence = defence_target - 10 - modifier(abilities[DEXTERITY]);

    let (crit_threat, crit_mult) = critical(
        stats.critical_percent,
        stats.critical_bonus_percent,
        calibration.critical_model,
    );

    // KOTOR adds STR to melee damage already; ranged Mastery has no such
    // way in, so it joins Power here.
    let damage_points = stats.power.max(0.0)
        + match stats.delivery {
            Delivery::Melee => 0.0,
            Delivery::Ranged => stats.mastery.max(0.0),
        };
    let damage_bonus = clamp_i8(damage_points * per_level * calibration.damage_per_power_per_level);

    let reduction = clamp_i8(stats.damage_reduction_percent.clamp(0.0, 100.0));
    let mut immunity = [0i8; DAMAGE_TYPES];
    for row in [BLUDGEONING, PIERCING, SLASHING, ENERGY] {
        immunity[row] = reduction;
    }

    SheetFields {
        abilities,
        level,
        bab,
        max_hp: clamp_u16(stats.max_health * calibration.hp_per_health).max(1),
        max_fp: if stats.force_user {
            clamp_u16(stats.force_pool * calibration.fp_per_force)
        } else {
            0
        },
        defence: clamp_i8(defence as f32),
        attack: clamp_i8(attack as f32),
        crit_threat,
        crit_mult,
        damage_bonus,
        immunity,
        pace_percent: clamp_u16(100.0 + stats.alacrity_percent.max(0.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knight() -> SwtorStats {
        SwtorStats {
            level: 10,
            delivery: Delivery::Melee,
            force_user: true,
            max_health: 4200.0,
            mastery: 220.0,
            power: 60.0,
            accuracy_percent: 100.0,
            defense_percent: 12.0,
            critical_percent: 20.0,
            critical_bonus_percent: 50.0,
            alacrity_percent: 3.0,
            damage_reduction_percent: 30.0,
            force_pool: 100.0,
        }
    }

    /// The attack bonus KJK totals for a sheet: base, the delivery's
    /// modifier and the sheet's own attack.
    fn kjk_attack_bonus(f: &SheetFields, delivery: Delivery) -> i32 {
        let ability = match delivery {
            Delivery::Melee => STRENGTH,
            Delivery::Ranged => DEXTERITY,
        };
        i32::from(f.bab) + modifier(f.abilities[ability]) + i32::from(f.attack)
    }

    fn kjk_defence(f: &SheetFields) -> i32 {
        10 + modifier(f.abilities[DEXTERITY]) + i32::from(f.defence)
    }

    #[test]
    fn landing_share_is_accuracy_less_defense() {
        for (acc, def) in [(100.0, 10.0), (100.0, 25.0), (110.0, 30.0), (95.0, 5.0)] {
            let (ab, d) = margin_targets(acc, def);
            let want = ((acc - def) / 100.0f32).clamp(0.05, 0.95);
            assert!((landing_share(ab, d) - want).abs() < 0.026, "{acc} {def}");
        }
    }

    #[test]
    fn mastery_changes_damage_not_the_landing_share() {
        let cal = Calibration::default();
        for delivery in [Delivery::Melee, Delivery::Ranged] {
            let mut weak = knight();
            weak.delivery = delivery;
            weak.mastery = 50.0;
            let mut strong = weak;
            strong.mastery = 900.0;
            let (a, b) = (sheet_fields(&weak, &cal), sheet_fields(&strong, &cal));
            assert_eq!(
                kjk_attack_bonus(&a, delivery),
                kjk_attack_bonus(&b, delivery),
                "{delivery:?}"
            );
            assert_eq!(kjk_defence(&a), kjk_defence(&b), "{delivery:?}");
            match delivery {
                Delivery::Melee => assert!(b.abilities[STRENGTH] > a.abilities[STRENGTH]),
                Delivery::Ranged => assert!(b.damage_bonus > a.damage_bonus),
            }
        }
    }

    #[test]
    fn sheet_reaches_the_targets() {
        let s = knight();
        let f = sheet_fields(&s, &Calibration::default());
        let (ab, d) = margin_targets(s.accuracy_percent, s.defense_percent);
        assert_eq!(kjk_attack_bonus(&f, Delivery::Melee), ab);
        assert_eq!(kjk_defence(&f), d);
        assert_eq!(f.abilities[WISDOM], f.abilities[STRENGTH]);
        assert_eq!(f.abilities[CONSTITUTION], 10);
        assert_eq!(f.max_hp, 84);
        assert_eq!(f.max_fp, 100);
        assert_eq!(f.immunity[SLASHING], 30);
        assert_eq!(f.immunity[ENERGY], 30);
        assert_eq!(f.immunity[8], 0, "fire (elemental) is not reduced");
        assert_eq!(f.pace_percent, 103);
    }

    #[test]
    fn crit_keeps_the_average_extra_damage() {
        // 20% chance of +50% is +10% on average: two faces of a ×2 crit.
        assert_eq!(critical(20.0, 50.0, CritModel::KeepAverage), (2, 2));
        assert_eq!(critical(30.0, 100.0, CritModel::KeepAverage), (6, 2));
        // Keeping the chance instead: four faces, ×2 (1.5 rounds up).
        assert_eq!(critical(20.0, 50.0, CritModel::KeepChance), (4, 2));
        // Never less than a natural 20.
        assert_eq!(critical(1.0, 10.0, CritModel::KeepAverage).0, 1);
    }

    #[test]
    fn non_force_users_have_no_force_points() {
        let mut s = knight();
        s.force_user = false;
        let f = sheet_fields(&s, &Calibration::default());
        assert_eq!(f.max_fp, 0);
        assert_eq!(f.abilities[WISDOM], 10);
    }

    #[test]
    fn diminishing_returns_rise_toward_the_cap() {
        let at = |rating| diminishing(rating, 50, 0.3, 0.45, 20);
        assert_eq!(at(0.0), 0.0);
        assert!(at(100.0) < at(400.0));
        assert!(at(400.0) - at(300.0) < at(100.0) - at(0.0));
        assert!(at(1e6) <= 30.0 + 1e-3);
    }

    #[test]
    fn armour_reduction_rises_and_stays_under_100() {
        assert_eq!(armour_reduction(0.0, 50), 0.0);
        let a = armour_reduction(3000.0, 50);
        let b = armour_reduction(6000.0, 50);
        assert!(a < b && b < 100.0);
        // 3000 / (3000 + 200 × 50 + 800)
        assert!((a - 21.739).abs() < 0.01, "{a}");
        // Level 75's divisor is the measured 26,975, and level 80's
        // multiplier is 389.99.
        let at_75 = armour_reduction(26_975.0, 75);
        assert!((at_75 - 50.0).abs() < 0.01, "{at_75}");
        assert_eq!(armour_level_multiplier(80), 389.99);
        assert_eq!(armour_level_multiplier(85), 389.99);
        assert_eq!(armour_level_multiplier(51), 208.0);
        // Never more than 75%.
        assert_eq!(armour_reduction(1e9, 10), 75.0);
    }

    #[test]
    fn modifier_rounds_down_like_kotor() {
        assert_eq!(modifier(10), 0);
        assert_eq!(modifier(11), 0);
        assert_eq!(modifier(9), -1);
        assert_eq!(modifier(18), 4);
    }
}

// ---------------------------------------------------------------------
// The character sheet's numbers
// ---------------------------------------------------------------------

/// A rating's conversion to a percentage: the share it approaches (`cap`,
/// as a fraction of 1) and the divisor the level's rating is divided by
/// ([`diminishing`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    pub cap: f32,
    pub divisor: f32,
}

/// The curves and constants of one level cap.
///
/// Two caps are measured widely enough to use: 50, the original formulas,
/// and 75, the 7.0 set. They hold at their own cap only; between caps the
/// game mixes the two sets and the mix is not known here, so
/// [`for_cap`](Curves::for_cap) takes the nearer set and a level in between
/// is [verify]. A divisor is "rating per 1% at that level", as the
/// community's formula lists put it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curves {
    pub accuracy: Curve,
    pub crit: Curve,
    pub crit_from_mastery: Curve,
    pub surge: Curve,
    pub alacrity: Curve,
    pub defence: Curve,
    pub shield: Curve,
    pub absorb: Curve,
    pub health_per_endurance: f32,
    pub base_health: f32,
}

impl Curves {
    /// The original formulas, valid at level 50.
    pub fn level_50() -> Curves {
        let c = |cap, divisor| Curve { cap, divisor };
        Curves {
            accuracy: c(0.3, 0.55),
            // The install's level 50 rows: critical rating feeds critical
            // chance and the critical bonus alike, both at 0.8.
            crit: c(0.3, 0.8),
            crit_from_mastery: c(0.3, 2.5),
            surge: c(0.3, 0.8),
            alacrity: c(0.3, 0.55),
            defence: c(0.3, 0.55),
            shield: c(0.5, 0.32),
            absorb: c(0.5, 0.18),
            health_per_endurance: 10.0,
            base_health: 2_500.0,
        }
    }

    /// The 7.0 formulas, valid at level 75.
    pub fn level_75() -> Curves {
        let c = |cap, divisor| Curve { cap, divisor };
        Curves {
            accuracy: c(0.3, 2.015),
            crit: c(0.3, 1.503),
            crit_from_mastery: c(0.2, 8.43),
            surge: c(0.3, 1.503),
            alacrity: c(0.3, 2.015),
            defence: c(0.3, 2.125),
            shield: c(0.5, 1.279),
            absorb: c(0.5, 1.066),
            health_per_endurance: 14.0,
            // 52,295 maximum health at 900 Endurance, less 900 x 14.
            base_health: 39_695.0,
        }
    }

    /// The install's own caps and coefficients for one class at one level,
    /// from `modDerivedStatMappingList` and `modDerivedStatModifiersList`
    /// (`known::DerivedStats`). Each curve is the capped rule whose rating
    /// feeds that stat. The mapping carries two kinds of row: one per class,
    /// and a default one under class 0 (no class ref), which is where most
    /// of the ratings sit, so a class that has no row of its own falls back
    /// to the default. A stat the install does not feed at all keeps the
    /// measured set's curve. Critical rating (156) feeds two sets of stats
    /// through two rules with the same numbers: critical chance (116, 122,
    /// 133 and 135) and the critical bonus, surge (117, 123, 134 and 136).
    pub fn from_derived(
        derived: &fmt_swtor::gom::known::DerivedStats,
        class: u64,
        level: u8,
    ) -> Curves {
        let base = Curves::for_cap(level);
        let at = i64::from(level);
        // The class's own row first, then the default one under class 0.
        let owners = if class == 0 { vec![0] } else { vec![class, 0] };
        let capped = |source: i64, target: Option<i64>| -> Option<Curve> {
            owners.iter().find_map(|owner| {
                derived
                    .links
                    .iter()
                    .filter(|link| {
                        link.class == *owner
                            && link.source == source
                            && target.is_none_or(|target| link.target == target)
                    })
                    .find_map(|link| {
                        let row = derived.row(link.rule, at)?;
                        Some(Curve {
                            cap: row.cap?,
                            divisor: row.coefficient?,
                        })
                    })
            })
        };
        let factor = |source: i64| -> Option<f32> {
            owners.iter().find_map(|owner| {
                derived
                    .links
                    .iter()
                    .filter(|link| link.class == *owner && link.source == source)
                    .find_map(|link| derived.row(link.rule, at).and_then(|row| row.factor))
            })
        };
        Curves {
            accuracy: capped(154, None).unwrap_or(base.accuracy),
            crit: capped(156, Some(116))
                .or_else(|| capped(156, Some(133)))
                .or_else(|| capped(156, None))
                .unwrap_or(base.crit),
            surge: capped(156, Some(117))
                .or_else(|| capped(156, Some(134)))
                .unwrap_or(base.surge),
            crit_from_mastery: capped(414, Some(116))
                .or_else(|| capped(414, Some(122)))
                .unwrap_or(base.crit_from_mastery),
            alacrity: capped(255, None).unwrap_or(base.alacrity),
            defence: capped(163, None).unwrap_or(base.defence),
            shield: capped(128, None).unwrap_or(base.shield),
            absorb: capped(160, None).unwrap_or(base.absorb),
            health_per_endurance: factor(5).unwrap_or(base.health_per_endurance),
            ..base
        }
    }

    /// Interpolates between the measured level-50 and level-75 sets for
    /// mid-cap levels (`51..75`) when `DerivedStats` has no row at that level.
    pub fn for_cap(cap: u8) -> Curves {
        if cap <= 50 {
            return Curves::level_50();
        }
        if cap >= 75 {
            return Curves::level_75();
        }
        let t = f32::from(cap - 50) / 25.0;
        let lo = Curves::level_50();
        let hi = Curves::level_75();
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        let lerp_curve = |a: Curve, b: Curve| Curve {
            cap: lerp(a.cap, b.cap),
            divisor: lerp(a.divisor, b.divisor),
        };
        Curves {
            accuracy: lerp_curve(lo.accuracy, hi.accuracy),
            crit: lerp_curve(lo.crit, hi.crit),
            crit_from_mastery: lerp_curve(lo.crit_from_mastery, hi.crit_from_mastery),
            surge: lerp_curve(lo.surge, hi.surge),
            alacrity: lerp_curve(lo.alacrity, hi.alacrity),
            defence: lerp_curve(lo.defence, hi.defence),
            shield: lerp_curve(lo.shield, hi.shield),
            absorb: lerp_curve(lo.absorb, hi.absorb),
            health_per_endurance: lerp(lo.health_per_endurance, hi.health_per_endurance),
            base_health: lerp(lo.base_health, hi.base_health),
        }
    }

    /// One rating's percentage at `level`, the base every character has
    /// taken out (add it back where the sheet's base applies).
    pub fn percent(&self, curve: Curve, rating: f32, level: u8) -> f32 {
        diminishing(rating, level, curve.cap, curve.divisor, 20)
    }
}

/// Base player health for levels 1 through 10 before Endurance.
pub const STARTER_BASE_HEALTH: [f32; 10] = [
    130.0, 140.0, 150.0, 165.0, 180.0, 195.0, 215.0, 235.0, 255.0, 280.0,
];

/// Builds [`Curves`] from `derived` for `class` and `level`, overriding
/// `base_health` with [`STARTER_BASE_HEALTH`] for levels 1–10 or
/// `standard_health` for higher levels when available.
pub fn curves_for_level(
    derived: &fmt_swtor::gom::known::DerivedStats,
    class: u64,
    level: u8,
    standard_health: Option<f32>,
) -> Curves {
    let level = level.max(1);
    let mut curves = Curves::from_derived(derived, class, level);
    if let Some(&starter) = STARTER_BASE_HEALTH.get(usize::from(level - 1)) {
        curves.base_health = starter;
    } else if let Some(health) = standard_health.filter(|h| *h > 0.0) {
        curves.base_health = health;
    }
    curves
}

/// Computes a character's [`Sheet`] at `ratings.level` using
/// [`Curves::from_derived`] and per-level standard health.
pub fn sheet_for_level(
    ratings: &Ratings,
    derived: &fmt_swtor::gom::known::DerivedStats,
    class: u64,
    standard_health: Option<f32>,
) -> Sheet {
    let level = ratings.level.max(1);
    let curves = curves_for_level(derived, class, level, standard_health);
    sheet(&Ratings { level, ..*ratings }, &curves)
}

/// Damage each point of Mastery, of Power and of Force or tech power adds,
/// and the same for healing: linear, with no diminishing returns.
pub const DAMAGE_PER_MASTERY: f32 = 0.2;
pub const DAMAGE_PER_POWER: f32 = 0.23;
pub const HEALING_PER_MASTERY: f32 = 0.14;
pub const HEALING_PER_POWER: f32 = 0.17;

/// Bonus damage, as the character sheet shows it and an ability's
/// coefficient multiplies.
pub fn bonus_damage(mastery: f32, power: f32, force_power: f32) -> f32 {
    mastery.max(0.0) * DAMAGE_PER_MASTERY
        + power.max(0.0) * DAMAGE_PER_POWER
        + force_power.max(0.0) * DAMAGE_PER_POWER
}

/// Bonus healing: the same shape with the healing coefficients (Mastery
/// adds less to a heal than to a blow).
pub fn bonus_healing(mastery: f32, power: f32, force_power: f32) -> f32 {
    mastery.max(0.0) * HEALING_PER_MASTERY
        + power.max(0.0) * HEALING_PER_POWER
        + force_power.max(0.0) * HEALING_PER_POWER
}

/// A character's ratings, as gear and buffs give them.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ratings {
    pub level: u8,
    pub mastery: f32,
    pub power: f32,
    /// Force or tech power, whichever the class's attacks read.
    pub force_power: f32,
    pub endurance: f32,
    pub presence: f32,
    pub crit: f32,
    /// Surge rating, a stat of builds before 7.0. This build feeds the
    /// critical bonus from critical rating instead.
    pub surge: f32,
    pub accuracy: f32,
    pub alacrity: f32,
    pub defence: f32,
    pub shield: f32,
    pub absorb: f32,
    pub armour: f32,
    /// Shield chance and shield absorption a shield generator gives
    /// outright, as shares of one (stats 118 and 119), on top of what
    /// shield and absorption rating buy.
    pub shield_chance: f32,
    pub shield_absorb: f32,
}

impl Ratings {
    /// Adds one stat the install names, by that stat's id, to the ratings.
    /// An id the sheet has no field for is ignored, so a new stat the game
    /// adds cannot silently land in the wrong place. The ids are the ones
    /// `modStatData` names: 5 Endurance, 414 Mastery, 155 Power, 158 Force
    /// power, 161 tech power, 156 critical rating, 154 accuracy, 255
    /// alacrity, 163 defence, 128 shield, 160 absorption, 48 armour, and a
    /// shield generator's 118 shield chance and 119 shield absorption.
    pub fn add_stat(&mut self, stat: i64, value: f32) {
        let value = value.max(0.0);
        match stat {
            5 => self.endurance += value,
            6 => self.presence += value,
            414 => self.mastery += value,
            155 => self.power += value,
            158 | 161 => self.force_power += value,
            156 => self.crit += value,
            154 => self.accuracy += value,
            255 => self.alacrity += value,
            163 => self.defence += value,
            128 => self.shield += value,
            160 => self.absorb += value,
            48 => self.armour += value,
            118 => self.shield_chance += value,
            119 => self.shield_absorb += value,
            _ => {}
        }
    }
}

/// The character sheet's derived numbers: everything its attacks' formula
/// takes, so a blow need not know where any of it came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    pub level: u8,
    pub bonus_damage: f32,
    pub bonus_healing: f32,
    pub max_health: f32,
    /// Chance to hit with an ability (Force and tech attacks start at 100%,
    /// the free basic attack at 90%: this is the 100% one).
    pub accuracy_percent: f32,
    pub crit_percent: f32,
    /// What a critical adds, percent (50 is half again).
    pub surge_percent: f32,
    pub alacrity_percent: f32,
    pub defence_percent: f32,
    pub shield_percent: f32,
    pub absorb_percent: f32,
    pub damage_reduction_percent: f32,
    /// Alacrity as a pace in whole percent, for [`crate::combat::paced`].
    pub pace_percent: u16,
}

/// The bases every character has before any rating: 100% on an ability, 5%
/// critical chance, +50% critical, 5% defence. Shield and absorb start at
/// nothing without a generator, which is the wearer's gear, not a curve.
pub const BASE_ACCURACY: f32 = 100.0;
pub const BASE_CRIT: f32 = 5.0;
pub const BASE_SURGE: f32 = 50.0;
pub const BASE_DEFENCE: f32 = 5.0;

/// The sheet for `ratings` under `curves`.
pub fn sheet(ratings: &Ratings, curves: &Curves) -> Sheet {
    let level = ratings.level.max(1);
    let alacrity = curves.percent(curves.alacrity, ratings.alacrity, level);
    Sheet {
        level,
        bonus_damage: bonus_damage(ratings.mastery, ratings.power, ratings.force_power),
        bonus_healing: bonus_healing(ratings.mastery, ratings.power, ratings.force_power),
        max_health: curves.base_health + ratings.endurance.max(0.0) * curves.health_per_endurance,
        accuracy_percent: BASE_ACCURACY + curves.percent(curves.accuracy, ratings.accuracy, level),
        crit_percent: BASE_CRIT
            + curves.percent(curves.crit, ratings.crit, level)
            + curves.percent(curves.crit_from_mastery, ratings.mastery, level),
        // Critical rating raises the critical bonus too. Surge rating is
        // kept for builds before 7.0, which had it as its own stat.
        surge_percent: BASE_SURGE
            + curves.percent(curves.surge, ratings.crit + ratings.surge, level),
        alacrity_percent: alacrity,
        defence_percent: BASE_DEFENCE + curves.percent(curves.defence, ratings.defence, level),
        shield_percent: curves.percent(curves.shield, ratings.shield, level)
            + 100.0 * ratings.shield_chance.max(0.0),
        absorb_percent: curves.percent(curves.absorb, ratings.absorb, level)
            + 100.0 * ratings.shield_absorb.max(0.0),
        damage_reduction_percent: armour_reduction(ratings.armour, level),
        pace_percent: (100.0 + alacrity).round().clamp(1.0, 65_535.0) as u16,
    }
}

/// Planetary or instance Level Sync cap clamping primary and power stats
/// when a character's level exceeds the zone's effective level ceiling.
/// Exact retail per-planet caps are server-side, so `for_level` provides
/// an estimate scaled by the cap level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelSyncCap {
    pub level: u8,
    pub mastery: f32,
    pub endurance: f32,
    pub power: f32,
}

impl LevelSyncCap {
    /// Estimates a planetary Level Sync ceiling for `sync_level`.
    pub fn for_level(sync_level: u8) -> Self {
        let lvl = f32::from(sync_level.max(1));
        Self {
            level: sync_level.max(1),
            mastery: (lvl * 16.0).round(),
            endurance: (lvl * 15.0).round(),
            power: (lvl * 10.0).round(),
        }
    }
}

/// Clamps `ratings` to `cap` when `ratings.level > cap.level`, lowering
/// the effective level and capping `mastery`, `endurance`, and `power`.
pub fn apply_level_sync(ratings: &mut Ratings, cap: &LevelSyncCap) {
    if ratings.level > cap.level {
        ratings.level = cap.level;
        ratings.mastery = ratings.mastery.min(cap.mastery);
        ratings.endurance = ratings.endurance.min(cap.endurance);
        ratings.power = ratings.power.min(cap.power);
    }
}

/// Account-wide Legacy companion story unlock bonuses (+1% each when
/// all five companion roles are unlocked).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LegacyBonuses {
    pub accuracy: bool,
    pub crit: bool,
    pub surge: bool,
    pub max_health: bool,
    pub healing_received: bool,
}

impl LegacyBonuses {
    pub const ALL: Self = Self {
        accuracy: true,
        crit: true,
        surge: true,
        max_health: true,
        healing_received: true,
    };
}

/// Returns `(bonus_health, bonus_damage, bonus_healing)` contributed to a
/// companion by `presence`.
pub fn companion_presence_bonuses(presence: f32) -> (f32, f32, f32) {
    let p = presence.max(0.0);
    (p * 10.0, p * 0.2, p * 0.14)
}

/// Origin class buffs active on the character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClassBuffs {
    /// +5% Mastery and +5% Endurance (Mark of Power / Force Valor).
    pub mastery_endurance: bool,
    /// +5% Critical Chance (Lucky Shots / Coordination).
    pub critical_chance: bool,
    /// +5% Bonus Damage and Bonus Healing (Force Might / Unnatural Might).
    pub bonus_damage_healing: bool,
    /// +10% Internal and Elemental Damage Reduction (Hunter's Boon / Fortification).
    pub internal_elemental_dr: bool,
}

impl ClassBuffs {
    pub const ALL: Self = Self {
        mastery_endurance: true,
        critical_chance: true,
        bonus_damage_healing: true,
        internal_elemental_dr: true,
    };
}

/// Guild perks affecting combat stats (such as the `Zeal` +5% Alacrity perk).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GuildPerks {
    /// Additive alacrity percentage from guild perks (e.g. 5.0 for Zeal).
    pub zeal_alacrity_percent: f32,
}

impl GuildPerks {
    pub const ZEAL: Self = Self {
        zeal_alacrity_percent: 5.0,
    };
}

/// Extra percentage modifiers from Legacy unlocks, Class Buffs, and Guild
/// Perks that sit outside the base `Sheet` fields.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SheetExtras {
    pub internal_elemental_dr_percent: f32,
    pub healing_received_percent: f32,
}

/// Computes a [`Sheet`] and [`SheetExtras`] with optional Level Sync,
/// Legacy companion bonuses, Class Buffs, and Guild Perks applied.
pub fn sheet_with_bonuses(
    base_ratings: &Ratings,
    curves: &Curves,
    level_sync: Option<&LevelSyncCap>,
    legacy: LegacyBonuses,
    class_buffs: ClassBuffs,
    guild_perks: GuildPerks,
) -> (Sheet, SheetExtras) {
    let mut ratings = *base_ratings;
    if let Some(cap) = level_sync {
        apply_level_sync(&mut ratings, cap);
    }
    if class_buffs.mastery_endurance {
        ratings.mastery *= 1.05;
        ratings.endurance *= 1.05;
    }
    let mut out = sheet(&ratings, curves);
    if class_buffs.critical_chance {
        out.crit_percent += 5.0;
    }
    if class_buffs.bonus_damage_healing {
        out.bonus_damage *= 1.05;
        out.bonus_healing *= 1.05;
    }
    if legacy.accuracy {
        out.accuracy_percent += 1.0;
    }
    if legacy.crit {
        out.crit_percent += 1.0;
    }
    if legacy.surge {
        out.surge_percent += 1.0;
    }
    if legacy.max_health {
        out.max_health *= 1.01;
    }
    if guild_perks.zeal_alacrity_percent > 0.0 {
        out.alacrity_percent += guild_perks.zeal_alacrity_percent;
        out.pace_percent = (100.0 + out.alacrity_percent).round().clamp(1.0, 65_535.0) as u16;
    }
    let extras = SheetExtras {
        internal_elemental_dr_percent: if class_buffs.internal_elemental_dr {
            10.0
        } else {
            0.0
        },
        healing_received_percent: if legacy.healing_received { 1.0 } else { 0.0 },
    };
    (out, extras)
}

#[cfg(test)]
mod sheet_tests {
    use super::*;

    #[test]
    fn the_installs_own_curves_reach_the_published_level_80_alacrity() {
        use fmt_swtor::gom::known::{DerivedLink, DerivedRow, DerivedStats};
        // 2,173 alacrity rating at level 80 reads 7.5%, the pair the
        // community's level-80 gearing notes give. The install's own
        // coefficient of 3.2 under a 30% cap reproduces it.
        let derived = DerivedStats {
            links: vec![DerivedLink {
                class: 7,
                source: 255,
                target: 256,
                rule: 9,
            }],
            rules: vec![(
                9,
                vec![(
                    80,
                    DerivedRow {
                        factor: None,
                        coefficient: Some(3.2),
                        cap: Some(0.3),
                    },
                )],
            )],
        };
        let curves = Curves::from_derived(&derived, 7, 80);
        assert!((curves.alacrity.cap - 0.3).abs() < 1e-6);
        assert!((curves.alacrity.divisor - 3.2).abs() < 1e-6);
        let percent = curves.percent(curves.alacrity, 2_173.0, 80);
        assert!((percent - 7.5).abs() < 0.05, "{percent}");
        // A class the install does not name keeps the measured set.
        let other = Curves::from_derived(&derived, 8, 80);
        assert_eq!(other.alacrity, Curves::level_75().alacrity);
        // A class with nothing of its own takes class 0's default rows.
        let mut shared = derived.clone();
        shared.links[0].class = 0;
        let by_default = Curves::from_derived(&shared, 8, 80);
        assert_eq!(by_default.alacrity, curves.alacrity);
    }

    #[test]
    fn the_level_75_alacrity_curve_reaches_the_published_tiers() {
        // 1,214 rating is the first 1.4 s global cooldown; 3,206 the first
        // 1.3 s. The curve is the one the community's stat equations give.
        let c = Curves::level_75();
        let at = |rating| c.percent(c.alacrity, rating, 75);
        assert!((at(1_214.0) - 7.15).abs() < 0.05, "{}", at(1_214.0));
        assert!((at(3_206.0) - 15.38).abs() < 0.05, "{}", at(3_206.0));
        assert!(at(1_213.0) < 7.15);
        assert!(at(0.0) == 0.0);
    }

    /// Critical rating raises the critical bonus above the base 50% along
    /// the same curve it raises critical chance, at level 75 and from the
    /// install's own rows.
    #[test]
    fn surge_dr_scaling() {
        let c = Curves::level_75();
        let ratings = Ratings {
            level: 75,
            crit: 2_000.0,
            ..Ratings::default()
        };
        let s = sheet(&ratings, &c);
        let gain = c.percent(c.crit, 2_000.0, 75);
        assert!(gain > 5.0, "{gain}");
        assert!((s.surge_percent - (BASE_SURGE + gain)).abs() < 1e-3);
        assert!((s.crit_percent - (BASE_CRIT + gain)).abs() < 1e-3);
        // More rating buys less: diminishing returns under the 30% cap.
        let more = sheet(
            &Ratings {
                crit: 4_000.0,
                ..ratings
            },
            &c,
        );
        assert!(more.surge_percent - BASE_SURGE < 2.0 * gain);
        assert!(more.surge_percent < BASE_SURGE + 30.0);
        // The install's rows: the surge rule follows critical rating.
        use fmt_swtor::gom::known::{DerivedLink, DerivedRow, DerivedStats};
        let row = |divisor| DerivedRow {
            factor: None,
            coefficient: Some(divisor),
            cap: Some(0.3),
        };
        let derived = DerivedStats {
            links: vec![
                DerivedLink {
                    class: 0,
                    source: 156,
                    target: 116,
                    rule: 1,
                },
                DerivedLink {
                    class: 0,
                    source: 156,
                    target: 117,
                    rule: 2,
                },
            ],
            rules: vec![(1, vec![(80, row(2.41))]), (2, vec![(80, row(2.0))])],
        };
        let curves = Curves::from_derived(&derived, 7, 80);
        assert!((curves.crit.divisor - 2.41).abs() < 1e-6);
        assert!((curves.surge.divisor - 2.0).abs() < 1e-6);
    }

    #[test]
    fn bonus_damage_and_healing_are_linear() {
        assert_eq!(bonus_damage(250.0, 60.0, 0.0), 63.8);
        assert_eq!(bonus_damage(0.0, 0.0, 100.0), 23.0);
        assert_eq!(bonus_healing(250.0, 60.0, 0.0), 45.2);
        assert_eq!(bonus_healing(0.0, 0.0, 100.0), 17.0);
        // Negative ratings (a debuff) never subtract damage.
        assert_eq!(bonus_damage(-500.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn an_ungeared_level_fifty_has_the_bases() {
        let c = Curves::level_50();
        let s = sheet(
            &Ratings {
                level: 50,
                endurance: 225.0,
                ..Ratings::default()
            },
            &c,
        );
        assert_eq!(s.accuracy_percent, 100.0);
        assert_eq!(s.crit_percent, 5.0);
        assert_eq!(s.surge_percent, 50.0);
        assert_eq!(s.defence_percent, 5.0);
        assert_eq!(s.shield_percent, 0.0);
        assert_eq!(s.alacrity_percent, 0.0);
        assert_eq!(s.pace_percent, 100);
        assert_eq!(s.max_health, 2_500.0 + 2_250.0);
        assert_eq!(s.bonus_damage, 0.0);
    }

    #[test]
    fn ratings_raise_the_sheet_without_passing_the_caps() {
        let c = Curves::level_50();
        let bare = sheet(&Ratings::default(), &c);
        let geared = sheet(
            &Ratings {
                level: 50,
                mastery: 1_000.0,
                crit: 400.0,
                surge: 200.0,
                accuracy: 300.0,
                alacrity: 400.0,
                defence: 300.0,
                shield: 400.0,
                absorb: 300.0,
                armour: 3_000.0,
                ..Ratings::default()
            },
            &c,
        );
        for (low, high, cap) in [
            (bare.crit_percent, geared.crit_percent, 5.0 + 30.0 + 30.0),
            (bare.surge_percent, geared.surge_percent, 80.0),
            (bare.accuracy_percent, geared.accuracy_percent, 130.0),
            (bare.defence_percent, geared.defence_percent, 35.0),
            (bare.shield_percent, geared.shield_percent, 50.0),
            (bare.absorb_percent, geared.absorb_percent, 50.0),
        ] {
            assert!(high > low, "{high} > {low}");
            assert!(high <= cap + 1e-3, "{high} within {cap}");
        }
        assert!(geared.damage_reduction_percent > 0.0);
        assert!(geared.alacrity_percent > 0.0);
        assert!(geared.pace_percent > 100);
    }

    #[test]
    fn sheet_for_level_uses_starter_and_standard_health() {
        use fmt_swtor::gom::known::DerivedStats;
        let derived = DerivedStats::default();
        let lvl2 = sheet_for_level(
            &Ratings {
                level: 2,
                endurance: 10.0,
                ..Ratings::default()
            },
            &derived,
            0,
            Some(9_999.0),
        );
        assert_eq!(lvl2.max_health, 140.0 + 10.0 * 10.0);

        let lvl20 = sheet_for_level(
            &Ratings {
                level: 20,
                endurance: 50.0,
                ..Ratings::default()
            },
            &derived,
            0,
            Some(1_500.0),
        );
        assert_eq!(lvl20.max_health, 1_500.0 + 50.0 * 10.0);
    }

    #[test]
    fn mid_cap_curves_interpolate_smoothly_between_50_and_75() {
        let c50 = Curves::for_cap(50);
        let c62 = Curves::for_cap(62);
        let c63 = Curves::for_cap(63);
        let c75 = Curves::for_cap(75);
        assert_eq!(c50, Curves::level_50());
        assert_eq!(c75, Curves::level_75());
        assert!(c50.crit.divisor < c62.crit.divisor);
        assert!(c62.crit.divisor < c63.crit.divisor);
        assert!(c63.crit.divisor < c75.crit.divisor);
        assert!(c50.health_per_endurance < c62.health_per_endurance);
        assert!(c62.health_per_endurance < c75.health_per_endurance);
    }

    #[test]
    fn level_sync_clamps_level_and_primary_stats() {
        let mut r = Ratings {
            level: 80,
            mastery: 9_000.0,
            endurance: 8_500.0,
            power: 6_000.0,
            ..Ratings::default()
        };
        let cap = LevelSyncCap::for_level(30);
        apply_level_sync(&mut r, &cap);
        assert_eq!(r.level, 30);
        assert_eq!(r.mastery, cap.mastery);
        assert_eq!(r.endurance, cap.endurance);
        assert_eq!(r.power, cap.power);
    }

    #[test]
    fn legacy_class_buffs_and_guild_zeal_apply_to_sheet() {
        let c = Curves::level_75();
        let base = Ratings {
            level: 75,
            mastery: 1_000.0,
            endurance: 1_000.0,
            power: 500.0,
            presence: 200.0,
            ..Ratings::default()
        };
        let (plain, plain_extras) = sheet_with_bonuses(
            &base,
            &c,
            None,
            LegacyBonuses::default(),
            ClassBuffs::default(),
            GuildPerks::default(),
        );
        let (buffed, extras) = sheet_with_bonuses(
            &base,
            &c,
            None,
            LegacyBonuses::ALL,
            ClassBuffs::ALL,
            GuildPerks::ZEAL,
        );
        assert!((buffed.accuracy_percent - (plain.accuracy_percent + 1.0)).abs() < 1e-4);
        assert!((buffed.surge_percent - (plain.surge_percent + 1.0)).abs() < 1e-4);
        assert!((buffed.alacrity_percent - (plain.alacrity_percent + 5.0)).abs() < 1e-4);
        assert_eq!(buffed.pace_percent, 105);
        assert!(buffed.crit_percent > plain.crit_percent + 6.0);
        assert!(buffed.max_health > plain.max_health);
        assert!(buffed.bonus_damage > plain.bonus_damage * 1.05);
        assert_eq!(plain_extras.internal_elemental_dr_percent, 0.0);
        assert_eq!(extras.internal_elemental_dr_percent, 10.0);
        assert_eq!(extras.healing_received_percent, 1.0);
        assert_eq!(
            companion_presence_bonuses(base.presence),
            (2_000.0, 40.0, 28.0)
        );
    }
}
