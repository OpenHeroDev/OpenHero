//! The extra combat rules, in the style of The Elder Scrolls Online.
//!
//! Each rule here has its own switch in [`crate::Rules`], and does nothing
//! while that switch is off. Everything uses whole numbers and fixed ticks,
//! so co-op peers and replays stay in step.
//!
//! Dodging, bashing, breaking free and sprinting spend endurance
//! (`Unit::endurance`), a bar of 100 points that every class shares. Blocked
//! hits spend the class's own resource instead ([`block_cost`]), and a full
//! heavy attack gives some of that resource back.

use play::{AbilityId, Aim, EntityId};
use swtor_prep::combat::{self, CastEvent, Centi, Ms, Pool};

use crate::{
    AbilityDef, AoE, Attack, Defence, Event, MELEE_REACH, Refusal, Rules, SIGHT_EYE_HEIGHT_CM,
    Sight, Stats, TICK, TargetRule, Unit, World, dist2, isqrt,
};

// --- Constants (whole numbers, deterministic) ----------------------------

/// A full endurance bar, in hundredths of a point.
pub const ENDURANCE_MAX: Centi = 10_000;
/// Endurance that comes back each second, in hundredths.
pub const ENDURANCE_REGEN_PER_SEC: i64 = 500;
/// How long after spending endurance it starts to come back (ms).
pub const ENDURANCE_REGEN_DELAY_MS: Ms = 500;

/// What a dodge spends without Dodge Fatigue, in hundredths of a point.
pub const DODGE_COST: Centi = 2_800;
/// What a bash spends.
pub const BASH_COST: Centi = 1_600;
/// What breaking free spends.
pub const BREAK_FREE_COST: Centi = 4_000;
/// What sprinting in combat spends each second.
pub const SPRINT_COST_PER_SEC: i64 = 1_100;

/// Accuracy that aiming adds to a Ranged or Tech attack, per mille.
pub const AIM_ACCURACY_BONUS: i32 = 50;
/// Critical chance that aiming adds to a Ranged or Tech attack, per mille.
pub const AIM_CRIT_BONUS: i32 = 100;
/// Critical chance that a headshot adds, per mille. This is a starting value
/// to tune in play.
pub const HEADSHOT_CRIT_BONUS: i32 = 400;

/// What a blocked hit costs in Focus or Rage, in hundredths of a point.
pub const BLOCK_COST_FOCUS_RAGE: Centi = 100;
/// What a blocked hit costs in Energy, in cells or in a Force pool of 100
/// points. It is also the heat that a blocked hit adds.
pub const BLOCK_COST_SMALL_POOL: Centi = 1_000;
/// What a blocked hit costs from a Force pool of 600 points.
pub const BLOCK_COST_LARGE_POOL: Centi = 3_000;
/// A pool with at least this maximum pays [`BLOCK_COST_LARGE_POOL`]. It lies
/// between the two Force pools, so a talent that raises the smaller one
/// changes nothing.
const LARGE_POOL_MIN: Centi = 30_000;
/// What a hit inside the Perfect Block window builds in Focus or Rage.
pub const PERFECT_BLOCK_BUILDS: Centi = 100;
/// The most Focus or Rage that a unit can owe for blocked hits.
pub const BLOCK_DEBT_MAX: Centi = 300;

/// The Perfect Block window opens at most once in this time (ms), so tapping
/// the block button is not better than timing it.
pub const PERFECT_BLOCK_PAUSE_MS: Ms = 1_000;
/// Time between two payments for blocked hits (ms). Hits in between cost
/// nothing.
pub const BLOCK_COST_COOLDOWN_MS: Ms = 250;
/// Perfect Block window after raising block (ms).
pub const PERFECT_BLOCK_WINDOW_MS: Ms = 250;
/// Share of damage that gets through a normal weapon block (50% mitigation).
pub const BLOCK_WEAPON_THROUGH_PCT: i64 = 50;
/// Share of damage that gets through a normal Force/Tech single-target block (35% mitigation).
pub const BLOCK_FORCE_TECH_THROUGH_PCT: i64 = 65;
/// Share of damage that gets through a Perfect Block (75% mitigation).
pub const PERFECT_BLOCK_THROUGH_PCT: i64 = 25;

/// Timed Roll Dodge duration (ms).
pub const DODGE_DURATION_MS: Ms = 500;
/// Timed Roll Dodge total travel distance (cm).
pub const DODGE_DISTANCE_CM: i32 = 450;
/// Invulnerability frames granted at the start of Roll Dodge (ms).
pub const DODGE_IFRAMES_MS: Ms = 400;
/// Slow immunity duration granted by Roll Dodge (ms).
pub const DODGE_SLOW_IMMUNITY_MS: Ms = 1_000;
/// Dodge Fatigue stack expiry window after the last roll (ms).
pub const DODGE_FATIGUE_WINDOW_MS: Ms = 4_000;
/// Extra endurance a dodge costs per Dodge Fatigue stack (percent).
pub const DODGE_FATIGUE_STEP_PCT: i64 = 33;

/// Bash cooldown (ms).
pub const BASH_COOLDOWN_MS: Ms = 600;
/// Bash frontal cone reach (cm).
pub const BASH_RANGE_CM: i32 = 350;
/// Bash light physical damage (hundredths).
pub const BASH_DAMAGE: Centi = 300;
/// Bash interrupt ability lockout duration (ms).
pub const BASH_INTERRUPT_LOCK_MS: Ms = 4_000;

/// Break Free hard CC immunity duration (ms).
pub const BREAK_FREE_IMMUNITY_MS: Ms = 4_000;

/// Combat sprint speed bonus (percent).
pub const ACTION_SPRINT_BONUS_PCT: i32 = 35;

/// Light Attack independent cooldown (ms).
pub const LIGHT_ATTACK_COOLDOWN_MS: Ms = 900;
/// Light Attack visual follow-through recovery window (ms), cancellable by GCD abilities.
pub const LIGHT_ATTACK_RECOVERY_MS: Ms = 350;
/// Melee Heavy Attack full charge time (ms).
pub const HEAVY_MELEE_CHARGE_MS: Ms = 1_200;
/// Ranged Heavy Attack full charge time (ms).
pub const HEAVY_RANGED_CHARGE_MS: Ms = 1_400;
/// Minimum charge time for a Medium Attack (ms).
pub const MEDIUM_ATTACK_MIN_MS: Ms = 400;
/// Percentage of Force/Energy/Ammo restored by a Fully Charged Heavy Attack.
pub const HEAVY_RESOURCE_RESTORE_PCT: i64 = 18;
/// Rage/Focus restored by a Fully Charged Heavy Attack (3.00 in hundredths).
pub const HEAVY_RAGE_FOCUS_RESTORE: Centi = 300;
/// Heat vented by a Fully Charged Heavy Attack (18.00 in hundredths).
pub const HEAVY_HEAT_VENT: Centi = 1_800;

/// Off-Balance debuff duration (ms).
pub const OFF_BALANCE_DURATION_MS: Ms = 5_000;
/// Off-Balance immunity window after Off-Balance ends (ms).
pub const OFF_BALANCE_IMMUNITY_MS: Ms = 15_000;
/// Bonus damage percentage for a Fully Charged Heavy Attack against an Off-Balance foe.
pub const OFF_BALANCE_HEAVY_BONUS_PCT: i64 = 40;
/// Knockdown duration when a Fully Charged Heavy Attack exploits Off-Balance (ms).
pub const OFF_BALANCE_KNOCKDOWN_MS: Ms = 2_000;

/// Vertical elevation tolerance for melee free-aim and cleave (cm).
pub const MELEE_VERTICAL_TOLERANCE_CM: i32 = 250;
/// Maximum reach for a free aim melee cleave (cm).
pub const MELEE_CLEAVE_REACH_CM: i32 = 400;
/// Maximum targets hit by a free aim melee cleave (1 primary + up to 2 secondary).
pub const MELEE_CLEAVE_MAX_TARGETS: usize = 3;
/// Secondary splash damage share for a free aim melee cleave (percent).
pub const MELEE_CLEAVE_SECONDARY_PCT: i64 = 50;
/// cos(45 deg) * 1000 for 90-degree melee frontal arc.
pub const MELEE_ARC_COS_1000: i64 = 707;
/// cos(8 deg) * 1000 for strict 8-degree ranged single-target line.
pub const RANGED_LINE_COS_1000: i64 = 990;
/// Heights above an enemy's feet that a ranged line is tested against, in cm.
/// Together they stand for a body 1.8 m tall.
const BODY_HEIGHTS_CM: [i64; 5] = [20, 60, 100, 140, 180];
/// A ranged line that passes this close to a body strikes it, in cm. Near the
/// shooter this is wider than the 8 degrees, which cover only a hand's width
/// there.
const BODY_RADIUS_CM: i64 = 50;

/// Synthetic ability id used for Bash events and combat log entries.
pub const BASH_ABILITY_ID: AbilityId = AbilityId(0xBA5B_0001);

/// Kind of enemy telegraph cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TelegraphKind {
    /// Heavy attack wind-up (`Defence::Staggers`): golden sparks signalling Block.
    YellowSparks,
    /// Interruptible cast or channel: red sparks signalling Bash.
    RedSparks,
    /// Ground-targeted AoE circle: red ground decal signalling Roll Dodge / Move Out.
    #[default]
    GroundArea,
    /// Frontal cone hazard: red ground wedge signalling Roll Dodge / Move Out.
    ConeArea,
}

/// Active timed Roll Dodge state on a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DodgeState {
    /// Normalized horizontal direction scaled by 1000 (`[dx, dy]`).
    pub dir: [i32; 2],
    pub start: Ms,
    pub end: Ms,
    /// Cumulative distance moved so far (cm).
    pub moved_cm: i32,
    /// Total distance to cover across `end - start` (cm).
    pub total_cm: i32,
}

impl DodgeState {
    /// Cumulative ease-out distance at `now` using deterministic quadratic
    /// ease-out: `total * (2*d*e - e*e) / (d*d)`.
    pub fn target_cm_at(&self, now: Ms) -> i32 {
        let dur = self.end.saturating_sub(self.start).max(1) as i64;
        let elapsed = now.saturating_sub(self.start).min(dur as Ms) as i64;
        let num = i64::from(self.total_cm) * (2 * dur * elapsed - elapsed * elapsed);
        (num / (dur * dur)) as i32
    }
}

/// How a unit was aiming when it made an attack. A cast, a channel and a
/// strike in flight carry it, so what the player does afterwards changes
/// nothing. Every tick of a channel uses the aim it started with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShotAim {
    /// The unit was aiming its weapon, with the aim bonus rule on.
    pub aimed: bool,
    /// Whose head the crosshair was on, with the headshot rule on.
    pub head: Option<EntityId>,
    /// The direction the attack was made along, times 1000, with the free aim
    /// rule on. `None` for an attack made at a target or at a point.
    pub dir: Option<[i32; 3]>,
}

impl ShotAim {
    /// The same aim without its headshot, for an attack's extra targets.
    pub(crate) fn without_head(self) -> Self {
        ShotAim { head: None, ..self }
    }

    /// The aim as one number, for the world's hash.
    pub(crate) fn bits(self) -> i64 {
        let head = self.head.map_or(0, |t| i64::from(t.0) + 1);
        (head << 1) | i64::from(self.aimed)
    }

    /// The direction as one number, for the world's hash. It is -1 without a
    /// direction.
    pub(crate) fn dir_bits(self) -> i64 {
        dir_bits(self.dir)
    }
}

/// A direction times 1000 as one number, for the world's hash.
pub(crate) fn dir_bits(dir: Option<[i32; 3]>) -> i64 {
    dir.map_or(-1, |d| {
        d.iter()
            .fold(0i64, |bits, v| (bits << 12) | i64::from(v + 1_000))
    })
}

/// `dir` as a whole-number direction of length 1000. It is all zeros when
/// `dir` has no length.
pub(crate) fn dir_1000(dir: [f32; 3]) -> [i32; 3] {
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if len == 0.0 || !len.is_finite() {
        return [0; 3];
    }
    dir.map(|v| (v / len * 1_000.0).round() as i32)
}

/// Whether a ranged attack along `dir` (length 1000) strikes a body that
/// stands at `feet`. The line starts at the eyes of a shooter who stands at
/// `from`. It strikes within 8 degrees of any part of the body, or within
/// [`BODY_RADIUS_CM`] of it.
pub(crate) fn line_strikes_body(from: [i32; 3], dir: [i32; 3], feet: [i32; 3]) -> bool {
    let [dx, dy, dz] = dir.map(i64::from);
    let ox = i64::from(feet[0] - from[0]);
    let oy = i64::from(feet[1] - from[1]);
    let rise = i64::from(feet[2] - from[2]) - i64::from(SIGHT_EYE_HEIGHT_CM);
    let near2 = BODY_RADIUS_CM * BODY_RADIUS_CM;
    BODY_HEIGHTS_CM.iter().any(|height| {
        let oz = rise + height;
        let d2 = ox * ox + oy * oy + oz * oz;
        if d2 <= near2 {
            return true;
        }
        let dot = ox * dx + oy * dy + oz * dz;
        dot > 0
            && (dot >= RANGED_LINE_COS_1000 * isqrt(d2)
                || d2 * 1_000_000 - dot * dot <= near2 * 1_000_000)
    })
}

/// What a [`ShotAim`] adds to one attack on one target.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AimGain {
    accuracy: i32,
    crit: i32,
    /// The attack counts as a headshot.
    pub(crate) headshot: bool,
}

impl AimGain {
    /// Adds the gain to the attacker's own numbers. It never lifts the
    /// critical chance past 100%, and leaves a higher chance as it is.
    pub(crate) fn apply(self, s: &mut Stats) {
        s.accuracy += self.accuracy;
        s.crit = s.crit.max((s.crit + self.crit).min(1_000));
    }
}

/// True when `pool` is a builder resource (Jedi Knight Focus / Sith Warrior Rage).
pub fn is_focus_rage(pool: &Pool) -> bool {
    !pool.inverted && pool.max <= 1_500 && pool.per_second == 0
}

/// What one blocked hit costs from `pool`, in hundredths of a point. A heat
/// pool gains this much heat.
pub fn block_cost(pool: &Pool) -> Centi {
    if is_focus_rage(pool) {
        BLOCK_COST_FOCUS_RAGE
    } else if !pool.inverted && pool.max >= LARGE_POOL_MIN {
        BLOCK_COST_LARGE_POOL
    } else {
        BLOCK_COST_SMALL_POOL
    }
}

/// Endurance a dodge costs with `stacks` of Dodge Fatigue (+33% for each).
pub fn dodge_cost(stacks: u8) -> Centi {
    let pct = 100 + i64::from(stacks) * DODGE_FATIGUE_STEP_PCT;
    (DODGE_COST * pct + 50) / 100
}

impl Unit {
    /// Gives the unit `amount` of its class resource. Focus and Rage pay back
    /// what the unit borrowed for blocks first. Everything that adds to a
    /// unit's resource goes through here.
    pub fn gain_resource(&mut self, amount: Centi) {
        let mut left = amount;
        if self.resource_debt > 0 && is_focus_rage(&self.resource) {
            let paid = self.resource_debt.min(amount.max(0));
            self.resource_debt -= paid;
            left -= paid;
        }
        self.resource.gain(left);
    }

    /// Pays `cost` for a blocked hit. Focus and Rage users with too few
    /// points borrow the rest, up to [`BLOCK_DEBT_MAX`] in all. `false`
    /// changes nothing.
    fn pay_for_block(&mut self, cost: Centi) -> bool {
        if self.resource.spend(cost) {
            return true;
        }
        if !is_focus_rage(&self.resource) {
            return false;
        }
        let have = self.resource.current;
        let debt = self.resource_debt + cost - have;
        if debt > BLOCK_DEBT_MAX {
            return false;
        }
        self.resource.spend(have);
        self.resource_debt = debt;
        true
    }

    /// Holds endurance back for a moment, as spending it does.
    pub(crate) fn delay_endurance(&mut self, now: Ms) {
        self.endurance_delay_until = self
            .endurance_delay_until
            .max(now + ENDURANCE_REGEN_DELAY_MS);
        self.endurance_carry = 0;
    }

    /// Spends `cost` endurance, if there is that much. `false` changes
    /// nothing.
    pub(crate) fn spend_endurance(&mut self, cost: Centi, now: Ms) -> bool {
        if self.endurance < cost {
            return false;
        }
        self.endurance -= cost;
        self.delay_endurance(now);
        true
    }

    fn fill_endurance(&mut self) {
        self.endurance = ENDURANCE_MAX;
        self.endurance_delay_until = 0;
        self.endurance_carry = 0;
    }

    fn clear_dodge(&mut self) {
        self.dodge = None;
        self.dodge_iframes_until = 0;
        self.slow_immune_until = 0;
        self.dodge_fatigue_stacks = 0;
        self.dodge_fatigue_until = 0;
    }

    fn clear_block(&mut self) {
        self.blocking = false;
        self.block_cost_cd_until = 0;
        self.block_started_at = 0;
        self.resource_debt = 0;
    }

    fn clear_light_heavy(&mut self) {
        self.light_attack_cd_until = 0;
        self.light_recovery_until = 0;
        self.heavy_charge_started_at = None;
    }

    fn clear_off_balance(&mut self) {
        self.off_balance_until = 0;
        self.off_balance_immune_until = 0;
    }

    /// Puts everything the extra rules keep on the unit back to rest, with
    /// full endurance: for a respawn or a revival. `head_aim` stays, because
    /// the client reports it only when it changes.
    pub(crate) fn clear_extra_state(&mut self) {
        self.fill_endurance();
        self.clear_dodge();
        self.clear_block();
        self.clear_light_heavy();
        self.clear_off_balance();
        self.bash_cd_until = 0;
        self.action_sprinting = false;
        self.aiming = false;
        self.cover_ready_at = 0;
        self.free_shot = None;
    }
}

/// Exact integer `cos(deg) * 1000` for `0..=90` degrees (deterministic, no float).
const COS_DEG_1000: [i32; 91] = [
    1000, 1000, 999, 999, 998, 996, 995, 993, 990, 988, 985, 982, 978, 974, 970, 966, 961, 956,
    951, 946, 940, 934, 927, 921, 914, 906, 899, 891, 883, 875, 866, 857, 848, 839, 829, 819, 809,
    799, 788, 777, 766, 755, 743, 731, 719, 707, 695, 682, 669, 656, 643, 629, 616, 602, 588, 574,
    559, 545, 530, 515, 500, 485, 469, 454, 438, 423, 407, 391, 375, 358, 342, 326, 309, 292, 276,
    259, 242, 225, 208, 191, 174, 156, 139, 122, 105, 87, 70, 52, 35, 17, 0,
];

/// Deterministic `(sin(deg)*1000, cos(deg)*1000)` where `0 deg` is `+y` (`(0, 1000)`).
pub fn facing_vec_1000(deg: i32) -> (i64, i64) {
    let d = deg.rem_euclid(360) as usize;
    let (s, c) = if d <= 90 {
        (COS_DEG_1000[90 - d], COS_DEG_1000[d])
    } else if d <= 180 {
        (COS_DEG_1000[d - 90], -COS_DEG_1000[180 - d])
    } else if d <= 270 {
        (-COS_DEG_1000[270 - d], -COS_DEG_1000[d - 180])
    } else {
        (-COS_DEG_1000[d - 270], COS_DEG_1000[360 - d])
    };
    (i64::from(s), i64::from(c))
}

/// Returns true if `target_pos` lies within `±half_arc_deg` of `defender_facing_deg`
/// from `defender_pos` on the horizontal plane. Uses integer arithmetic only.
pub fn in_frontal_arc(
    defender_pos: [i32; 3],
    defender_facing_deg: i32,
    target_pos: [i32; 3],
    half_arc_deg: u16,
) -> bool {
    let ox = i64::from(target_pos[0] - defender_pos[0]);
    let oy = i64::from(target_pos[1] - defender_pos[1]);
    let d2 = ox * ox + oy * oy;
    if d2 == 0 {
        return true;
    }
    let (fx, fy) = facing_vec_1000(defender_facing_deg);
    let dot = ox * fx + oy * fy;
    if half_arc_deg == 90 {
        return dot >= 0;
    }
    let half = half_arc_deg.min(180) as usize;
    let cos_min = if half <= 90 {
        i64::from(COS_DEG_1000[half])
    } else {
        -i64::from(COS_DEG_1000[180 - half])
    };
    let dist = isqrt(d2);
    dot >= cos_min * dist
}

impl World {
    /// Changes the rules the world plays by, and clears what each rule that
    /// goes off left on the units: a roll, a held block, a charge, a sprint,
    /// aiming and off balance. Endurance fills up when nothing spends it any
    /// more.
    pub fn set_rules(&mut self, rules: Rules) {
        let old = std::mem::replace(&mut self.rules, rules);
        if old == rules {
            return;
        }
        // With no rule left on, nothing should stay held either.
        let all_off = !rules.any();
        for u in &mut self.units {
            if old.dodge && !rules.dodge {
                u.clear_dodge();
            }
            if old.block && !rules.block {
                u.clear_block();
            }
            if old.light_heavy && !rules.light_heavy {
                u.clear_light_heavy();
            }
            if old.bash && !rules.bash {
                u.bash_cd_until = 0;
            }
            if old.off_balance && !rules.off_balance {
                u.clear_off_balance();
            }
            if old.sprint && !rules.sprint {
                u.action_sprinting = false;
                u.endurance_carry = 0;
            }
            if all_off || (old.aim_bonus && !rules.aim_bonus) {
                u.aiming = false;
            }
            if all_off || (old.headshots && !rules.headshots) {
                u.head_aim = None;
            }
            if old.free_aim && !rules.free_aim {
                u.free_shot = None;
            }
            if old.spends_endurance() && !rules.spends_endurance() {
                u.fill_endurance();
            }
        }
    }

    /// How `who` is aiming now, for an attack it is about to make with `aim`.
    pub(crate) fn shot_of(&self, who: EntityId, aim: Aim) -> ShotAim {
        self.unit(who).map_or(ShotAim::default(), |u| ShotAim {
            aimed: self.rules.aim_bonus && u.aiming,
            head: u.head_aim.filter(|_| self.rules.headshots),
            dir: match aim {
                Aim::Facing(dir) if self.rules.free_aim => Some(dir_1000(dir)),
                _ => None,
            },
        })
    }

    /// The direction, times 1000 and in the sim's axes, of `who`'s latest or
    /// current attack, if that attack went along a direction and has no
    /// target. A cast or a channel keeps the direction it started with. It is
    /// `None` after an attack with a target.
    pub fn free_shot(&self, who: EntityId) -> Option<[i32; 3]> {
        self.unit(who)?.free_shot.filter(|dir| *dir != [0; 3])
    }

    /// `t` pays for a hit it blocked, and answers whether its guard holds. A
    /// hit in the Perfect Block window costs nothing, and builds a point for
    /// a unit with Focus or Rage. Only a player pays or builds. No enemy and
    /// no companion blocks today, and their pools are not made for it.
    pub(crate) fn pay_for_blocked_hit(&mut self, t: EntityId, perfect: bool) -> bool {
        let now = self.now;
        let pays = self.unit(t).is_some_and(|u| {
            self.is_player_unit(u) && u.master.is_none() && u.companion_brain.is_none()
        });
        let Some(u) = self.unit_mut(t) else {
            return false;
        };
        if !pays || now < u.block_cost_cd_until {
            return true;
        }
        if perfect {
            if is_focus_rage(&u.resource) {
                let before = u.resource.current - u.resource_debt;
                u.gain_resource(PERFECT_BLOCK_BUILDS);
                let amount = u.resource.current - u.resource_debt - before;
                if amount > 0 {
                    u.block_cost_cd_until = now + BLOCK_COST_COOLDOWN_MS;
                    self.events.push(Event::BlockBuilt { who: t, amount });
                }
            }
            return true;
        }
        if u.pay_for_block(block_cost(&u.resource)) {
            u.block_cost_cd_until = now + BLOCK_COST_COOLDOWN_MS;
            return true;
        }
        // The guard breaks: the block drops and the blow lands in full.
        u.blocking = false;
        false
    }

    /// What `shot` adds to `by`'s strikes with `def` on `t`. Only direct
    /// damage gains anything: heals, damage over time and the pulses of an
    /// area on the ground never ask. A headshot needs a single-target Ranged,
    /// Tech or Melee attack that can crit, made by a player.
    pub(crate) fn aim_gain(
        &self,
        by: EntityId,
        t: EntityId,
        def: &AbilityDef,
        shot: ShotAim,
    ) -> AimGain {
        let mut gain = AimGain::default();
        let strikes = def.damage > 0 || !def.follow_ups.is_empty() || !def.off_hand.is_empty();
        if !strikes {
            return gain;
        }
        if shot.aimed && self.rules.aim_bonus && matches!(def.attack, Attack::Ranged | Attack::Tech)
        {
            gain.accuracy = AIM_ACCURACY_BONUS;
            gain.crit = AIM_CRIT_BONUS;
        }
        let area = def.aoe != AoE::None
            || matches!(
                def.target_rule,
                TargetRule::GroundAoE | TargetRule::PersistentGround
            );
        if shot.head == Some(t)
            && self.rules.headshots
            && !area
            && def.can_crit
            && matches!(def.attack, Attack::Ranged | Attack::Tech | Attack::Melee)
            && self.unit(by).is_some_and(|u| {
                self.is_player_unit(u) && u.master.is_none() && u.companion_brain.is_none()
            })
        {
            gain.crit += HEADSHOT_CRIT_BONUS;
            gain.headshot = true;
        }
        gain
    }

    /// Steps what the extra rules keep on the units: rolls, Dodge Fatigue,
    /// and the endurance that sprinting drains and time gives back.
    pub(crate) fn step_action_mode(&mut self, now: Ms) {
        // A change of weapon in the middle of a hold ends it.
        for u in &mut self.units {
            if u.ranged_style {
                u.blocking = false;
            } else {
                u.aiming = false;
            }
        }
        if self.rules.dodge {
            self.step_dodges(now);
        }
        if !self.rules.spends_endurance() {
            return;
        }
        let sprint = self.rules.sprint;
        for u in &mut self.units {
            if !u.alive() {
                continue;
            }
            if sprint && u.action_sprinting {
                if u.blocking || u.dodge.is_some() || u.staggered(now) {
                    u.action_sprinting = false;
                    u.endurance_carry = 0;
                    continue;
                }
                let total = SPRINT_COST_PER_SEC * TICK as i64 + u.endurance_carry;
                u.endurance = (u.endurance - total / 1_000).max(0);
                u.delay_endurance(now);
                u.endurance_carry = total % 1_000;
                if u.endurance == 0 {
                    u.action_sprinting = false;
                    u.endurance_carry = 0;
                }
            } else if u.endurance < ENDURANCE_MAX && !u.blocking && now >= u.endurance_delay_until {
                // Holding a block keeps endurance from coming back, though
                // blocked hits do not spend it. Nobody recovers behind a
                // raised guard.
                let total = ENDURANCE_REGEN_PER_SEC * TICK as i64 + u.endurance_carry;
                u.endurance = (u.endurance + total / 1_000).min(ENDURANCE_MAX);
                u.endurance_carry = if u.endurance == ENDURANCE_MAX {
                    0
                } else {
                    total % 1_000
                };
            }
        }
    }

    /// Moves every roll on along its ease-out curve, and lets old Dodge
    /// Fatigue go.
    fn step_dodges(&mut self, now: Ms) {
        for i in 0..self.units.len() {
            let u = &mut self.units[i];
            if u.dodge_fatigue_stacks > 0 && now >= u.dodge_fatigue_until {
                u.dodge_fatigue_stacks = 0;
            }
            let Some(mut dodge) = u.dodge else {
                continue;
            };
            let id = u.id;
            if !u.alive() || u.staggered(now) {
                u.dodge = None;
                continue;
            }
            let target_cm = dodge.target_cm_at(now);
            let step_cm = (target_cm - dodge.moved_cm).max(0);
            let mut moved = false;
            if step_cm > 0 {
                let dx = (i64::from(dodge.dir[0]) * i64::from(step_cm) / 1_000) as i32;
                let dy = (i64::from(dodge.dir[1]) * i64::from(step_cm) / 1_000) as i32;
                u.position[0] += dx;
                u.position[1] += dy;
                moved = (dx, dy) != (0, 0);
                dodge.moved_cm = target_cm;
            }
            u.dodge = (now < dodge.end).then_some(dodge);
            if moved {
                self.leave_cover(id);
            }
        }
    }

    /// Cancels light recovery, heavy charge, combat sprint, and any active
    /// cast/channel when a defensive maneuver (Block, Dodge, Bash) fires.
    pub(crate) fn defensive_cancel(&mut self, who: EntityId, drop_block: bool) {
        let now = self.now;
        let mut broken_id = None;
        if let Some(u) = self.unit_mut(who) {
            u.light_recovery_until = 0;
            u.heavy_charge_started_at = None;
            u.action_sprinting = false;
            if drop_block {
                u.blocking = false;
            }
            if let Some(CastEvent::Broken { ability, .. }) =
                u.caster.break_off(now, combat::Break::Cancelled)
            {
                u.cast_origin = None;
                u.cast_ground = None;
                u.cast_pushed_ms = 0;
                broken_id = Some(self.abilities[ability as usize].id);
            }
        }
        if let Some(ability) = broken_id {
            self.events.push(Event::CastBroken { by: who, ability });
        }
    }

    /// Starts a timed Roll Dodge, which spends endurance.
    pub(crate) fn start_action_dodge(&mut self, who: EntityId, x: f32, y: f32) {
        let now = self.now;
        let Some(u) = self.unit(who) else { return };
        if !u.alive()
            || u.staggered(now)
            || u.leaping.is_some()
            || u.dodge.is_some()
            || self.rooted(who)
        {
            return;
        }
        let stacks = if now >= u.dodge_fatigue_until {
            0
        } else {
            u.dodge_fatigue_stacks
        };
        let cost = dodge_cost(stacks);
        if u.endurance < cost {
            self.events.push(Event::ActionStaminaLow { who });
            return;
        }
        let facing_deg = u.facing_deg;
        let len = (x * x + y * y).sqrt();
        let dir = if len > 1e-4 {
            [
                (x / len * 1_000.0).round() as i32,
                (y / len * 1_000.0).round() as i32,
            ]
        } else {
            // Zero movement input rolls backward relative to character facing.
            let (fx, fy) = facing_vec_1000(facing_deg);
            [(-fx) as i32, (-fy) as i32]
        };

        self.defensive_cancel(who, true);

        // Break active movement slows on `who` (hard roots were already rejected above).
        let mut broke_slow = false;
        for a in &mut self.auras {
            if a.target == who && a.ends > now && a.def.slow.is_some() && !a.def.root {
                a.ends = now;
                a.cut = true;
                broke_slow = true;
            }
        }
        if broke_slow {
            self.expire_auras(now);
        }

        let Some(u) = self.unit_mut(who) else { return };
        u.spend_endurance(cost, now);
        u.aiming = false;
        u.dodge = Some(DodgeState {
            dir,
            start: now,
            end: now + DODGE_DURATION_MS,
            moved_cm: 0,
            total_cm: DODGE_DISTANCE_CM,
        });
        u.dodge_iframes_until = now + DODGE_IFRAMES_MS;
        u.slow_immune_until = u.slow_immune_until.max(now + DODGE_SLOW_IMMUNITY_MS);
        u.dodge_fatigue_stacks = stacks.saturating_add(1);
        u.dodge_fatigue_until = now + DODGE_FATIGUE_WINDOW_MS;
        self.events.push(Event::Dodged {
            who,
            dir,
            duration_ms: DODGE_DURATION_MS,
        });
    }

    /// Executes `Intent::Bash`: spends 16 endurance, 600ms cooldown, 350cm frontal cone,
    /// light physical damage, interrupts interruptible casts/channels and applies
    /// Off-Balance (5000ms) to interrupted staggerable foes.
    pub(crate) fn perform_bash(&mut self, who: EntityId) {
        if !self.rules.bash {
            return;
        }
        let now = self.now;
        let Some(me) = self.unit(who) else { return };
        if !me.alive() || me.staggered(now) || now < me.bash_cd_until {
            return;
        }
        if me.endurance < BASH_COST {
            self.events.push(Event::ActionStaminaLow { who });
            return;
        }
        let me_pos = me.position;
        let me_facing = me.facing_deg;
        let me_alignment = me.alignment;

        // Defensive cancel priority (keep block raised if already blocking).
        self.defensive_cancel(who, false);
        if let Some(u) = self.unit_mut(who) {
            u.spend_endurance(BASH_COST, now);
            u.bash_cd_until = now + BASH_COOLDOWN_MS;
        }
        self.set_stealth(who, false);

        // Pick best opposing target inside 350 cm frontal cone (±45 deg, ±250 cm vertical).
        // Prioritize an enemy currently casting an interruptible ability, then closest.
        let r2 = i64::from(BASH_RANGE_CM).pow(2);
        let mut best: Option<(bool, i64, EntityId)> = None;
        for u in &self.units {
            if !u.alive() || !me_alignment.opposes(u.alignment) || u.evading {
                continue;
            }
            if (u.position[2] - me_pos[2]).abs() > MELEE_VERTICAL_TOLERANCE_CM {
                continue;
            }
            let ox = i64::from(u.position[0] - me_pos[0]);
            let oy = i64::from(u.position[1] - me_pos[1]);
            let d2 = ox * ox + oy * oy;
            if d2 > r2 {
                continue;
            }
            if !in_frontal_arc(me_pos, me_facing, u.position, 45) {
                continue;
            }
            if self
                .sight
                .as_ref()
                .is_some_and(|s| s.blocked(me_pos, u.position))
            {
                continue;
            }
            let interruptible_cast = u.caster.activating.is_some_and(|a| a.interruptible);
            let better = match best {
                None => true,
                Some((best_int, best_d2, _)) => {
                    (interruptible_cast && !best_int)
                        || (interruptible_cast == best_int && d2 < best_d2)
                }
            };
            if better {
                best = Some((interruptible_cast, d2, u.id));
            }
        }

        let Some((_, _, target_id)) = best else {
            self.events.push(Event::Whiffed {
                by: who,
                ability: BASH_ABILITY_ID,
            });
            return;
        };

        self.rouse(target_id);
        // Light physical damage.
        let mut died = false;
        if let Some(tu) = self.unit_mut(target_id) {
            if !tu.god_mode {
                tu.hp = (tu.hp - BASH_DAMAGE).max(0);
            }
            died = !tu.alive();
            if died {
                tu.blocking = false;
            }
        }
        self.events.push(Event::Hit {
            by: who,
            on: target_id,
            ability: BASH_ABILITY_ID,
            amount: BASH_DAMAGE,
            critical: false,
            shielded: false,
            absorbed: 0,
        });
        self.record_damage_threat(who, target_id, BASH_DAMAGE, 100);

        let mut interrupted = false;
        if !died {
            let broken = self
                .unit_mut(target_id)
                .and_then(|tu| tu.caster.interrupt(now, BASH_INTERRUPT_LOCK_MS));
            if let Some(CastEvent::Broken { ability, .. }) = broken {
                interrupted = true;
                let id = self.abilities[ability as usize].id;
                self.events.push(Event::Interrupted {
                    who: target_id,
                    ability: id,
                    by: who,
                });
                self.apply_off_balance(target_id, who);
            }
        }

        self.events.push(Event::Bashed {
            by: who,
            on: target_id,
            interrupted,
        });

        if died {
            self.falls(target_id, who);
        }
    }

    /// Executes `Intent::BreakFree`: spends 40 endurance, clears the stun, knockdown
    /// and stagger timers, and grants 4000ms hard CC immunity integrated
    /// with Resolve.
    pub(crate) fn perform_break_free(&mut self, who: EntityId) {
        if !self.rules.break_free {
            return;
        }
        let now = self.now;
        let Some(u) = self.unit(who) else { return };
        if !u.alive() {
            return;
        }
        let has_stun_aura = self.auras_on(who).any(|a| a.def.stun);
        if !u.staggered(now) && !has_stun_aura {
            return;
        }
        if u.endurance < BREAK_FREE_COST {
            self.events.push(Event::ActionStaminaLow { who });
            return;
        }
        // Expire any active stun/mezz auras.
        let mut broke_cc = false;
        for a in &mut self.auras {
            if a.target == who && a.ends > now && a.def.stun {
                a.ends = now;
                a.cut = true;
                broke_cc = true;
            }
        }
        if broke_cc {
            self.expire_auras(now);
        }
        let immune_until = {
            let Some(u) = self.unit_mut(who) else { return };
            u.spend_endurance(BREAK_FREE_COST, now);
            u.stunned_until = 0;
            u.knocked_down_until = 0;
            u.staggered_until = 0;
            u.resolve_immune_until = u.resolve_immune_until.max(now + BREAK_FREE_IMMUNITY_MS);
            u.resolve_immune_until
        };
        self.events.push(Event::BrokeFree { who, immune_until });
    }

    /// Applies Off-Balance (5000ms duration, 15000ms immunity after) to a
    /// staggerable unit, when the off balance rule is on.
    pub fn apply_off_balance(&mut self, who: EntityId, by: EntityId) -> bool {
        if !self.rules.off_balance {
            return false;
        }
        let now = self.now;
        let Some(u) = self.unit_mut(who) else {
            return false;
        };
        if !u.alive() || !u.staggerable || now < u.off_balance_immune_until {
            return false;
        }
        let until = now + OFF_BALANCE_DURATION_MS;
        u.off_balance_until = until;
        u.off_balance_immune_until = until + OFF_BALANCE_IMMUNITY_MS;
        self.events.push(Event::OffBalance { who, by, until });
        true
    }

    /// Executes `Intent::LightAttack`: 900ms independent
    /// cooldown, off GCD, immediate hit on wind-up, enters follow-through
    /// recovery that any GCD ability can cancel.
    pub(crate) fn perform_light_attack(&mut self, who: EntityId, ability: AbilityId, aim: Aim) {
        if !self.rules.light_heavy {
            return;
        }
        let now = self.now;
        let Some(u) = self.unit(who) else { return };
        if !u.alive() {
            self.events.push(Event::Refused {
                by: who,
                ability,
                why: Refusal::Dead,
            });
            return;
        }
        if u.staggered(now) {
            self.events.push(Event::Refused {
                by: who,
                ability,
                why: Refusal::Staggered,
            });
            return;
        }
        if u.blocking {
            self.events.push(Event::Refused {
                by: who,
                ability,
                why: Refusal::Blocking,
            });
            return;
        }
        if u.dodge.is_some() || u.caster.activating.is_some() {
            self.events.push(Event::Refused {
                by: who,
                ability,
                why: Refusal::Busy,
            });
            return;
        }
        if now < u.light_attack_cd_until {
            self.events.push(Event::Refused {
                by: who,
                ability,
                why: Refusal::Cooling,
            });
            return;
        }
        let Some(idx) = self.ability_idx_mut(ability) else {
            self.events.push(Event::Refused {
                by: who,
                ability,
                why: Refusal::UnknownAbility,
            });
            return;
        };
        let def = self.take_def_scratch(idx);
        let shot = self.shot_of(who, aim);
        let aim = match self.weapon_strike_aim(who, &def, aim) {
            Ok(aim) => aim,
            Err(why) => {
                self.events.push(Event::Refused {
                    by: who,
                    ability,
                    why,
                });
                self.restore_def_scratch(def);
                return;
            }
        };
        if let Some(u) = self.unit_mut(who) {
            u.light_attack_cd_until = now + LIGHT_ATTACK_COOLDOWN_MS;
            u.light_recovery_until = now + LIGHT_ATTACK_RECOVERY_MS;
            u.heavy_charge_started_at = None;
        }
        self.events.push(Event::Used {
            by: who,
            ability,
            at: now,
        });
        self.set_stealth(who, false);
        self.deliver_action_weapon_strike(who, &def, aim, 100, false, false, shot);
        self.restore_def_scratch(def);
    }

    /// Executes `Intent::HeavyAttack` (Medium or Full Heavy).
    pub(crate) fn perform_heavy_attack(
        &mut self,
        who: EntityId,
        ability: AbilityId,
        aim: Aim,
        charge_ms: Ms,
        full: bool,
    ) {
        if !self.rules.light_heavy {
            return;
        }
        let now = self.now;
        if let Some(u) = self.unit_mut(who) {
            u.heavy_charge_started_at = None;
            u.light_recovery_until = 0;
        }
        let Some(u) = self.unit(who) else { return };
        if !u.alive()
            || u.staggered(now)
            || u.blocking
            || u.dodge.is_some()
            || u.caster.activating.is_some()
        {
            return;
        }
        let Some(idx) = self.ability_idx_mut(ability) else {
            self.events.push(Event::Refused {
                by: who,
                ability,
                why: Refusal::UnknownAbility,
            });
            return;
        };
        let def = self.take_def_scratch(idx);
        let shot = self.shot_of(who, aim);
        let aim = match self.weapon_strike_aim(who, &def, aim) {
            Ok(aim) => aim,
            Err(why) => {
                self.events.push(Event::Refused {
                    by: who,
                    ability,
                    why,
                });
                self.restore_def_scratch(def);
                return;
            }
        };
        let scale_pct: i64 = if full {
            160
        } else {
            let clamped = charge_ms.clamp(MEDIUM_ATTACK_MIN_MS, HEAVY_MELEE_CHARGE_MS);
            110 + ((clamped - MEDIUM_ATTACK_MIN_MS) as i64 * 35
                / (HEAVY_MELEE_CHARGE_MS - MEDIUM_ATTACK_MIN_MS) as i64)
        };
        self.events.push(Event::Used {
            by: who,
            ability,
            at: now,
        });
        self.set_stealth(who, false);
        self.deliver_action_weapon_strike(who, &def, aim, scale_pct, true, full, shot);
        self.restore_def_scratch(def);
    }

    /// Where a light or heavy attack goes. With free aim it goes where it was
    /// aimed. Without it, a direction means the current target, and the
    /// attack is refused as SWTOR refuses any other when that target cannot
    /// be struck, so a player's aim alone never makes it miss.
    fn weapon_strike_aim(&self, who: EntityId, def: &AbilityDef, aim: Aim) -> Result<Aim, Refusal> {
        if self.rules.free_aim {
            return Ok(aim);
        }
        let t = match aim {
            Aim::Target(t) => Some(t),
            _ => self.unit(who).and_then(|u| u.target),
        }
        .ok_or(Refusal::NoTarget)?;
        self.check_action_target(who, t, self.reach_of(who, def), def.min_range)?;
        Ok(Aim::Target(t))
    }

    /// Delivers a Light or Heavy attack (with melee cleave on `Aim::Facing`,
    /// Full Heavy class-resource restoration, and Off-Balance exploitation).
    #[allow(clippy::too_many_arguments)]
    fn deliver_action_weapon_strike(
        &mut self,
        who: EntityId,
        def: &AbilityDef,
        aim: Aim,
        base_scale_pct: i64,
        is_heavy: bool,
        full_heavy: bool,
        shot: ShotAim,
    ) {
        let reach = self.reach_of(who, def);
        let is_melee = def.attack == Attack::Melee && reach > 0 && reach <= MELEE_REACH;

        let mut targets: [Option<EntityId>; MELEE_CLEAVE_MAX_TARGETS] =
            [None; MELEE_CLEAVE_MAX_TARGETS];
        let mut count = 0usize;

        match aim {
            Aim::Facing(dir) => {
                if is_melee {
                    let (arr, n) = self.melee_cleave_targets(who, reach, def.min_range, dir);
                    targets = arr;
                    count = n;
                } else if let Some(t) = self.along_with_min(who, reach, def.min_range, dir) {
                    targets[0] = Some(t);
                    count = 1;
                }
            }
            Aim::Target(t) => {
                if self.valid_action_target(who, t, reach, def.min_range) {
                    targets[0] = Some(t);
                    count = 1;
                }
            }
            Aim::None => {
                if let Some(t) = self.unit(who).and_then(|u| u.target)
                    && self.valid_action_target(who, t, reach, def.min_range)
                {
                    targets[0] = Some(t);
                    count = 1;
                }
            }
            Aim::Ground(_) => {}
        }

        if let Some(u) = self.unit_mut(who) {
            u.free_shot = shot.dir.filter(|_| count == 0);
        }
        if count == 0 {
            self.events.push(Event::Whiffed {
                by: who,
                ability: def.id,
            });
            return;
        }

        let now = self.now;
        let mut any_off_balance = false;
        for i in 0..count {
            let Some(t) = targets[i] else { continue };
            let mut scale = if i == 0 {
                base_scale_pct
            } else {
                base_scale_pct * MELEE_CLEAVE_SECONDARY_PCT / 100
            };
            let exploit = full_heavy
                && self.rules.off_balance
                && self
                    .unit(t)
                    .is_some_and(|u| u.alive() && now < u.off_balance_until);
            if exploit {
                any_off_balance = true;
                scale = scale * (100 + OFF_BALANCE_HEAVY_BONUS_PCT) / 100;
                if let Some(tu) = self.unit_mut(t) {
                    tu.off_balance_until = 0;
                }
            }
            // Only the first target can be a headshot.
            let shot = if i == 0 { shot } else { shot.without_head() };
            self.land_inner_scaled(who, def, Some(t), i == 0, scale, shot);
            if is_heavy {
                self.events.push(Event::HeavyImpact {
                    by: who,
                    on: t,
                    ability: def.id,
                    full: full_heavy,
                    off_balance_exploit: exploit,
                });
            }
            if exploit && self.unit(t).is_some_and(|u| u.alive() && u.staggerable) {
                self.knock_down(who, t, def.id, OFF_BALANCE_KNOCKDOWN_MS);
            }
        }

        if full_heavy {
            let mult: i64 = if any_off_balance { 2 } else { 1 };
            self.restore_heavy_resources(who, mult);
        }
    }

    fn valid_action_target(&self, who: EntityId, t: EntityId, reach: i32, min_range: i32) -> bool {
        self.check_action_target(who, t, reach, min_range).is_ok()
    }

    /// Why a light or heavy attack by `who` cannot strike `t`, if it cannot.
    fn check_action_target(
        &self,
        who: EntityId,
        t: EntityId,
        reach: i32,
        min_range: i32,
    ) -> Result<(), Refusal> {
        let (Some(me), Some(tu)) = (self.unit(who), self.unit(t)) else {
            return Err(Refusal::NoTarget);
        };
        if !tu.alive() {
            return Err(Refusal::NoTarget);
        }
        if !me.opposes(tu) {
            return Err(Refusal::InvalidTarget);
        }
        let d2 = dist2(me.position, tu.position);
        if reach > 0 && d2 > i64::from(reach).pow(2) {
            return Err(Refusal::OutOfRange);
        }
        if min_range > 0 && d2 < i64::from(min_range).pow(2) {
            return Err(Refusal::TooClose);
        }
        if self.sight_to(me, tu) {
            return Err(Refusal::NoLineOfSight);
        }
        Ok(())
    }

    /// Restores class primary resource on a Fully Charged Heavy Attack
    /// (`mult == 2` when exploiting Off-Balance).
    fn restore_heavy_resources(&mut self, who: EntityId, mult: i64) {
        let Some(u) = self.unit_mut(who) else { return };
        if !u.alive() {
            return;
        }
        if u.resource.inverted {
            // Bounty Hunter Heat: vent 18 Heat (36 on Off-Balance).
            u.gain_resource(HEAVY_HEAT_VENT * mult);
        } else if is_focus_rage(&u.resource) {
            // Sith Warrior Rage / Jedi Knight Focus: build +3 (+6 on Off-Balance).
            u.gain_resource(HEAVY_RAGE_FOCUS_RESTORE * mult);
        } else {
            // Force, Energy, Ammo: restore 18% of max (36% on Off-Balance).
            let gain = u.resource.max * HEAVY_RESOURCE_RESTORE_PCT / 100 * mult;
            u.gain_resource(gain);
        }
    }

    /// Collects up to `MELEE_CLEAVE_MAX_TARGETS` (3) opposing visible enemies
    /// inside a 90° frontal arc (`±45°`) within `min(reach, 400 cm)` and `±250 cm`
    /// vertical elevation. Primary target is nearest the center aim line;
    /// up to 2 secondary targets follow. Zero heap allocations.
    pub(crate) fn melee_cleave_targets(
        &self,
        who: EntityId,
        reach: i32,
        min_range: i32,
        dir: [f32; 3],
    ) -> ([Option<EntityId>; MELEE_CLEAVE_MAX_TARGETS], usize) {
        let mut out = [None; MELEE_CLEAVE_MAX_TARGETS];
        let Some(me) = self.unit(who) else {
            return (out, 0);
        };
        let len2d = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
        if len2d == 0.0 {
            return (out, 0);
        }
        let dx = (dir[0] / len2d * 1_000.0).round() as i64;
        let dy = (dir[1] / len2d * 1_000.0).round() as i64;

        let primary_r2 = i64::from(reach).pow(2);
        let cleave_r2 = i64::from(reach.min(MELEE_CLEAVE_REACH_CM)).pow(2);
        let min_r2 = i64::from(min_range).pow(2);

        let mut best: [(i64, i64, EntityId); MELEE_CLEAVE_MAX_TARGETS] =
            [(i64::MAX, i64::MAX, EntityId(0)); MELEE_CLEAVE_MAX_TARGETS];
        let mut count = 0usize;

        for u in &self.units {
            if !u.alive() || !me.opposes(u) {
                continue;
            }
            let oz = (u.position[2] - me.position[2]).abs();
            if oz > MELEE_VERTICAL_TOLERANCE_CM {
                continue;
            }
            let ox = i64::from(u.position[0] - me.position[0]);
            let oy = i64::from(u.position[1] - me.position[1]);
            let d2 = ox * ox + oy * oy;
            if d2 > primary_r2 {
                continue;
            }
            if min_range > 0 && d2 < min_r2 {
                continue;
            }
            let dist = isqrt(d2);
            let cos_1000 = if dist == 0 {
                1_000
            } else {
                let dot = ox * dx + oy * dy;
                if dot < MELEE_ARC_COS_1000 * dist {
                    continue;
                }
                dot / dist
            };
            if self.sight_to(me, u) {
                continue;
            }
            let key = (-cos_1000, d2, u.id);
            if count < MELEE_CLEAVE_MAX_TARGETS {
                best[count] = key;
                count += 1;
                let mut j = count - 1;
                while j > 0 && best[j] < best[j - 1] {
                    best.swap(j, j - 1);
                    j -= 1;
                }
            } else if key < best[MELEE_CLEAVE_MAX_TARGETS - 1] {
                best[MELEE_CLEAVE_MAX_TARGETS - 1] = key;
                let mut j = MELEE_CLEAVE_MAX_TARGETS - 1;
                while j > 0 && best[j] < best[j - 1] {
                    best.swap(j, j - 1);
                    j -= 1;
                }
            }
        }

        let mut final_count = 0usize;
        for i in 0..count {
            if i > 0 && best[i].1 > cleave_r2 {
                continue;
            }
            out[final_count] = Some(best[i].2);
            final_count += 1;
        }
        (out, final_count)
    }

    /// Evaluates whether `def` is blockable (`Some(is_weapon)`),
    /// or unblockable (`None`).
    pub(crate) fn action_blockable(&self, def: &AbilityDef) -> Option<bool> {
        if matches!(
            def.target_rule,
            TargetRule::GroundAoE | TargetRule::PersistentGround
        ) || matches!(def.aoe, AoE::GroundCircle { .. })
        {
            return None;
        }
        if def.attack.is_weapon() {
            if def.defence == Defence::Unblockable {
                None
            } else {
                Some(true)
            }
        } else {
            // Non-telegraphed Force/Tech single-target hits are blockable at 35% mitigation.
            if def.activation.is_none() && def.aoe == AoE::None {
                Some(false)
            } else {
                None
            }
        }
    }

    /// Whether `def` used along a direction sweeps like a melee cleave.
    pub(crate) fn is_action_melee_cleave(def: &AbilityDef, aim: Aim) -> bool {
        matches!(aim, Aim::Facing(_))
            && def.aoe == AoE::None
            && def.attack == Attack::Melee
            && def.range > 0
            && def.range <= MELEE_REACH
            && def.damage > 0
            && def.heal.is_none()
    }
}

/// Checks if a unit is currently holding a block and is within the Perfect Block window.
pub fn is_perfect_block(u: &Unit, now: Ms) -> bool {
    u.blocking && now.saturating_sub(u.block_started_at) <= PERFECT_BLOCK_WINDOW_MS
}
