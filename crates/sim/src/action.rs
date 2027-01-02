//! The extra combat rules, in the style of The Elder Scrolls Online.
//!
//! Each rule here has its own switch in [`crate::Rules`], and does nothing
//! while that switch is off. Everything uses whole numbers and fixed ticks,
//! so co-op peers and replays stay in step.
//!
//! Dodging, bashing, breaking free and sprinting cost nothing. Each has a
//! cooldown of its own.
//! Blocked hits spend the class's own resource ([`block_cost`]), and a full
//! heavy attack gives some of that resource back.

use play::{AbilityId, Aim, EntityId};
use swtor_prep::combat::{self, Activation, CastEvent, Centi, Ms, Pool};

use crate::{
    AbilityDef, AoE, Attack, Defence, Event, MELEE_REACH, Refusal, RolledBlows, Rules, Stats,
    TargetRule, Unit, World, follow_up_lands, isqrt, within,
};

// --- Constants (whole numbers, deterministic) ----------------------------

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

/// Roll Dodge cooldown, from the start of the roll (ms).
pub const DODGE_COOLDOWN_MS: Ms = 2_000;
/// Timed Roll Dodge duration (ms).
pub const DODGE_DURATION_MS: Ms = 500;
/// Timed Roll Dodge total travel distance (cm).
pub const DODGE_DISTANCE_CM: i32 = 450;
/// Invulnerability frames granted at the start of Roll Dodge (ms).
pub const DODGE_IFRAMES_MS: Ms = 400;
/// Slow immunity duration granted by Roll Dodge (ms).
pub const DODGE_SLOW_IMMUNITY_MS: Ms = 1_000;
/// Bash cooldown (ms).
pub const BASH_COOLDOWN_MS: Ms = 3_000;
/// Bash frontal cone reach (cm).
pub const BASH_RANGE_CM: i32 = 350;
/// Bash light physical damage (hundredths).
pub const BASH_DAMAGE: Centi = 300;
/// Bash interrupt ability lockout duration (ms).
pub const BASH_INTERRUPT_LOCK_MS: Ms = 4_000;

/// Break Free hard CC immunity duration (ms).
pub const BREAK_FREE_IMMUNITY_MS: Ms = 4_000;
/// Break Free cooldown (ms).
pub const BREAK_FREE_COOLDOWN_MS: Ms = 15_000;

/// Combat sprint speed bonus (percent).
pub const ACTION_SPRINT_BONUS_PCT: i32 = 35;
/// The longest that one combat sprint lasts (ms).
pub const SPRINT_MAX_MS: Ms = 8_000;
/// How many times as long as it sprinted a unit has to rest before it can
/// sprint again.
pub const SPRINT_REST_FACTOR: Ms = 2;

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
/// How far above a shooter's feet a freely aimed shot starts, in cm. It lies
/// close to the camera's own height, because the player aims with the camera.
const AIM_EYE_HEIGHT_CM: i32 = 150;

/// Synthetic ability id used for Bash events and combat log entries.
pub const BASH_ABILITY_ID: AbilityId = AbilityId(0xBA5B_0001);

/// A move of the extra rules that a unit has to wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Maneuver {
    Dodge,
    Bash,
    BreakFree,
    Sprint,
}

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
    let rise = i64::from(feet[2] - from[2]) - i64::from(AIM_EYE_HEIGHT_CM);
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

/// How long an attack's later swings wait to be asked for, in ms: one global
/// cooldown, after which the attack can be made again anyway.
const SWINGS_WAIT_MS: Ms = 1_500;
/// How much farther than the attack's own range a target can have moved by a
/// later swing, in centimetres. It was in range when the attack began.
const SWING_SLACK_CM: i32 = 200;

/// The time between two swings of one attack, in ms: the same spacing that the
/// animation plays them at (inferred, see
/// `swtor_combat_data::effect_program::flurry_spacing_ms`).
fn swing_spacing_ms(follow_ups: usize) -> Ms {
    (900 / follow_ups.max(1) as Ms).clamp(140, 320)
}

/// 1 when `def` strikes before its follow-ups, and 0 when it has only those.
fn first_strikes(def: &AbilityDef) -> usize {
    usize::from(def.damage > 0 || def.formula.is_some())
}

/// A melee attack whose weapon can hurt whoever it passes through
/// (`Rules::sweep`).
#[derive(Debug, Clone)]
pub(crate) struct Sweep {
    by: EntityId,
    ability: AbilityId,
    damage_scale_pct: i64,
    /// How often the attack can strike each of them: once for each swing that
    /// was made.
    swings: usize,
    /// The least time between two strikes on the same unit, so that two blades,
    /// or a blade that swings back, strike it once.
    apart: Ms,
    until: Ms,
    /// Those the attack itself is aimed at. It hurts them on its own.
    spared: Vec<EntityId>,
    /// Who was struck, how often, and when last.
    struck: Vec<(EntityId, usize, Ms)>,
}

impl Sweep {
    /// Feeds everything a later step depends on to the world's hash.
    pub(crate) fn hash_into(&self, eat: &mut impl FnMut(i64)) {
        eat(self.ability.0 as i64 ^ (i64::from(self.by.0) << 20));
        eat(self.damage_scale_pct);
        eat(self.swings as i64);
        eat(self.until as i64);
        for id in &self.spared {
            eat(i64::from(id.0));
        }
        for (id, times, last) in &self.struck {
            eat(i64::from(id.0) ^ ((*times as i64) << 40));
            eat(*last as i64);
        }
    }
}

/// The swings of one melee attack on one target that have not been made yet
/// (`Unit::one_swing_at_a_time`). Every swing of the attack is made, because
/// the whole flurry is seen when its swings are not split. Those that the
/// attack's roll left out land nothing. The shots of a ranged attack wait here
/// too, and every one of them can land.
#[derive(Debug, Clone)]
pub(crate) struct WaitingSwings {
    by: EntityId,
    /// `None` for an attack that hit nobody, or whose first strike was the
    /// end of it. Its swings are still made, and land nothing. Each shot of a
    /// ranged attack finds its own target, and this is whom the last shot hit.
    on: Option<EntityId>,
    ability: AbilityId,
    /// The place in `AbilityDef::follow_ups` of the next one.
    next: usize,
    damage_scale_pct: i64,
    gain: AimGain,
    rolled: Option<RolledBlows>,
    /// When the next one can land.
    ready_at: Ms,
    /// When the rest are given up.
    until: Ms,
}

impl WaitingSwings {
    /// Feeds everything a later step depends on to the world's hash.
    pub(crate) fn hash_into(&self, eat: &mut impl FnMut(i64)) {
        eat(self.ability.0 as i64 ^ (i64::from(self.by.0) << 20));
        eat(self.on.map_or(-1, |t| i64::from(t.0)));
        eat(self.next as i64);
        eat(self.damage_scale_pct);
        eat(i64::from(self.gain.accuracy) ^ (i64::from(self.gain.crit) << 32));
        eat(self
            .rolled
            .map_or(-1, |r| i64::from(r.count) ^ (i64::from(r.most) << 32)));
        eat(self.ready_at as i64);
        eat(self.until as i64);
    }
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

impl Unit {
    /// Gives the unit `amount` of its class resource. Focus and Rage pay back
    /// what the unit borrowed for blocks first. Everything that adds to a
    /// unit's resource goes through here. The dead gain nothing.
    pub fn gain_resource(&mut self, amount: Centi) {
        if !self.alive() {
            return;
        }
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

    fn clear_dodge(&mut self) {
        self.dodge = None;
        self.dodge_iframes_until = 0;
        self.slow_immune_until = 0;
        self.dodge_cd_until = 0;
    }

    fn clear_sprint(&mut self) {
        self.action_sprinting = false;
        self.sprint_started_at = 0;
        self.sprint_ready_at = 0;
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
    /// no cooldowns: for a respawn or a revival.
    /// `head_aim` stays, because the client reports it only when it changes.
    pub(crate) fn clear_extra_state(&mut self) {
        self.clear_dodge();
        self.clear_block();
        self.clear_light_heavy();
        self.clear_off_balance();
        self.clear_sprint();
        self.bash_cd_until = 0;
        self.break_free_cd_until = 0;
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
    /// aiming, off balance and cooldowns.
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
            if old.break_free && !rules.break_free {
                u.break_free_cd_until = 0;
            }
            if old.off_balance && !rules.off_balance {
                u.clear_off_balance();
            }
            if old.sprint && !rules.sprint {
                u.clear_sprint();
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

    /// Steps what the extra rules keep on the units: rolls and sprints.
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
        if !self.rules.sprint {
            return;
        }
        for u in &mut self.units {
            if !u.alive() || !u.action_sprinting {
                continue;
            }
            // The rest grows with the sprint, so it is right however the
            // sprint ends.
            let ran = now.saturating_sub(u.sprint_started_at);
            u.sprint_ready_at = now + ran * SPRINT_REST_FACTOR;
            if u.blocking || u.dodge.is_some() || u.staggered(now) || ran >= SPRINT_MAX_MS {
                u.action_sprinting = false;
            }
        }
    }

    /// Moves every roll on along its ease-out curve.
    fn step_dodges(&mut self, now: Ms) {
        for i in 0..self.units.len() {
            let u = &mut self.units[i];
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

    /// Starts a timed Roll Dodge, if its cooldown is over.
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
        if now < u.dodge_cd_until {
            self.not_ready(who, Maneuver::Dodge);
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
        u.dodge_cd_until = now + DODGE_COOLDOWN_MS;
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
        self.events.push(Event::Dodged {
            who,
            dir,
            duration_ms: DODGE_DURATION_MS,
        });
    }

    /// Reports that `who` asked for a move that is still on its cooldown.
    fn not_ready(&mut self, who: EntityId, what: Maneuver) {
        self.events.push(Event::ManeuverNotReady { who, what });
    }

    /// Starts a combat sprint, if the unit has rested long enough.
    pub(crate) fn start_action_sprint(&mut self, who: EntityId) {
        let now = self.now;
        let Some(u) = self.unit_mut(who) else { return };
        if !u.alive() || u.staggered(now) || u.blocking || u.dodge.is_some() || u.action_sprinting {
            return;
        }
        if now < u.sprint_ready_at {
            self.not_ready(who, Maneuver::Sprint);
            return;
        }
        u.action_sprinting = true;
        u.sprint_started_at = now;
        u.aiming = false;
    }

    /// Executes `Intent::Bash`: 3000ms cooldown, 350cm frontal cone,
    /// light physical damage, interrupts interruptible casts/channels and applies
    /// Off-Balance (5000ms) to interrupted staggerable foes.
    pub(crate) fn perform_bash(&mut self, who: EntityId) {
        if !self.rules.bash {
            return;
        }
        let now = self.now;
        let Some(me) = self.unit(who) else { return };
        if !me.alive() || me.staggered(now) {
            return;
        }
        if now < me.bash_cd_until {
            self.not_ready(who, Maneuver::Bash);
            return;
        }
        let me_pos = me.position;
        let me_facing = me.facing_deg;
        let me_alignment = me.alignment;

        // Defensive cancel priority (keep block raised if already blocking).
        self.defensive_cancel(who, false);
        if let Some(u) = self.unit_mut(who) {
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
            if self.way_blocked(me_pos, u.position) {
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
        let share = self.damage_share(who, target_id, crate::resolve::Attack::Melee);
        let damage = BASH_DAMAGE * share / 100;
        let mut died = false;
        if let Some(tu) = self.unit_mut(target_id) {
            if !tu.god_mode {
                tu.hp = (tu.hp - damage).max(0);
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
            amount: damage,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic: false,
        });
        self.record_damage_threat(who, target_id, damage, 100);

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

    /// Executes `Intent::BreakFree`: 15000ms cooldown, clears the stun, knockdown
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
        if now < u.break_free_cd_until {
            self.not_ready(who, Maneuver::BreakFree);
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
            u.break_free_cd_until = now + BREAK_FREE_COOLDOWN_MS;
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

    /// Whether `by` lands `def`'s swings one at a time, or fires its shots so.
    /// A ranged attack must go off at once and hit one target. A cast, a
    /// channel and a shot with a flight time of its own stay whole.
    pub(crate) fn lands_one_swing(&self, by: EntityId, def: &AbilityDef) -> bool {
        let splits = match def.attack {
            Attack::Melee => true,
            Attack::Ranged => {
                def.activation.is_none() && def.travel.is_none() && def.aoe == AoE::None
            }
            _ => false,
        };
        splits
            && !def.follow_ups.is_empty()
            && self
                .unit(by)
                .is_some_and(|u| u.one_swing_at_a_time == Some(def.id))
    }

    /// Keeps the swings after the first until they are asked for.
    pub(crate) fn wait_for_swings(
        &mut self,
        by: EntityId,
        on: EntityId,
        def: &AbilityDef,
        damage_scale_pct: i64,
        gain: AimGain,
        rolled: Option<RolledBlows>,
    ) {
        self.waiting_swings.push(WaitingSwings {
            by,
            on: Some(on),
            ability: def.id,
            next: 0,
            damage_scale_pct,
            gain,
            rolled,
            ready_at: self.now + swing_spacing_ms(def.follow_ups.len()),
            until: self.now + SWINGS_WAIT_MS,
        });
    }

    /// An attack of `by` was made. If none of its targets is left to swing at,
    /// because it hit nobody, missed, was blocked or killed, its later swings
    /// can still be made and land nothing.
    pub(crate) fn swing_on(&mut self, by: EntityId, def: &AbilityDef) {
        if !self.lands_one_swing(by, def) || self.waiting_swings.iter().any(|w| w.by == by) {
            return;
        }
        self.waiting_swings.push(WaitingSwings {
            by,
            on: None,
            ability: def.id,
            next: 0,
            damage_scale_pct: 100,
            gain: AimGain::default(),
            rolled: None,
            ready_at: self.now + swing_spacing_ms(def.follow_ups.len()),
            until: self.now + SWINGS_WAIT_MS,
        });
    }

    /// How hard an attack without a target strikes the others in front, in
    /// percent of the first.
    pub(crate) fn cleave_pct(&self) -> i64 {
        if self.rules.sweep {
            100
        } else {
            MELEE_CLEAVE_SECONDARY_PCT
        }
    }

    /// A player's attack begins, aimed at `target`. With `Rules::sweep`, a
    /// melee attack on a single target can then hurt whoever its weapon passes
    /// through. It ends the one before in any case. An area attack picks its
    /// own targets, and one with a cast time lands only after it.
    pub(crate) fn start_sweep(
        &mut self,
        by: EntityId,
        def: &AbilityDef,
        damage_scale_pct: i64,
        target: Option<EntityId>,
    ) {
        self.sweeps.retain(|s| s.by != by);
        let strikes = first_strikes(def) + def.follow_ups.len();
        let sweeps = self.rules.sweep
            && self
                .unit(by)
                .is_some_and(|u| u.brain.is_none() && self.is_player_unit(u))
            && def.attack == Attack::Melee
            && def.aoe == AoE::None
            && (1..=MELEE_REACH).contains(&def.range)
            && strikes > 0
            && def.heal.is_none()
            && def.travel.is_none();
        let (swings, apart, lasts) = match def.activation {
            None if self.lands_one_swing(by, def) => {
                (1, swing_spacing_ms(def.follow_ups.len()), SWINGS_WAIT_MS)
            }
            None => (
                strikes,
                swing_spacing_ms(def.follow_ups.len()),
                SWINGS_WAIT_MS,
            ),
            Some(Activation::Channel {
                interval,
                ticks,
                ms,
                ..
            }) => (strikes * ticks as usize, interval, ms + interval),
            Some(Activation::Cast { .. }) => return,
        };
        if sweeps {
            self.sweeps.push(Sweep {
                by,
                ability: def.id,
                damage_scale_pct,
                swings,
                apart: apart * 3 / 4,
                until: self.now + lasts,
                spared: target.into_iter().collect(),
                struck: Vec::new(),
            });
        }
    }

    /// The attack of `by` strikes `on` by itself, so its weapon does not do it
    /// again.
    pub(crate) fn spare_from_sweep(&mut self, by: EntityId, on: Option<EntityId>) {
        if let Some(sweep) = self.sweeps.iter_mut().find(|s| s.by == by) {
            sweep.spared.extend(on);
        }
    }

    /// Executes `Intent::SweepHit`: the weapon of the attack that `by` makes
    /// passes through `on`, who takes what a target would. It deals only the
    /// damage. The off hand does not strike again, and no effect of the
    /// attack is put on `on`.
    pub(crate) fn sweep_hit(&mut self, by: EntityId, on: EntityId) {
        let now = self.now;
        if !self.rules.sweep {
            return;
        }
        let Some(at) = self
            .sweeps
            .iter()
            .position(|s| s.by == by && now < s.until && !s.spared.contains(&on))
        else {
            return;
        };
        let (ability, scale) = (self.sweeps[at].ability, self.sweeps[at].damage_scale_pct);
        let Some(idx) = self.ability_idx_mut(ability) else {
            return;
        };
        let def = self.take_def_scratch(idx);
        let reach = self.reach_of(by, &def) + SWING_SLACK_CM;
        let touches = self.unit(by).zip(self.unit(on)).is_some_and(|(me, them)| {
            me.alive()
                && them.alive()
                && !them.evading
                && me.opposes(them)
                && me.reaches(them, reach)
                && !self.sight_to(me, them)
        });
        let sweep = &mut self.sweeps[at];
        let struck = &mut sweep.struck;
        let known = struck.iter().position(|(id, ..)| *id == on);
        let times = known.map_or(0, |i| struck[i].1);
        let again = known.is_none_or(|i| now >= struck[i].2 + sweep.apart);
        if !touches || !again || times >= sweep.swings {
            self.restore_def_scratch(def);
            return;
        }
        match known {
            Some(i) => struck[i] = (on, times + 1, now),
            None => struck.push((on, 1, now)),
        }
        // The strikes come in the attack's own order.
        let first = first_strikes(&def);
        let strike = times % (first + def.follow_ups.len());
        let amount = if strike < first {
            self.strike_amount(by, &def).map_or(0, |(_, amount)| amount)
        } else {
            let i = strike - first;
            self.follow_up_amount(by, &def, i, def.follow_ups[i])
        };
        let attacker = self.effective_stats(by, def.attack);
        if self.extra_strike(by, on, &def, &attacker, amount * scale / 100) {
            if let Some(u) = self.unit_mut(on) {
                u.engaged_by_player = true;
            }
            self.break_on_damage(on);
            if self.unit(on).is_some_and(|u| u.alive()) {
                self.set_stealth(on, false);
                self.push_back_cast(on);
            } else {
                self.falls(on, by);
            }
        }
        self.restore_def_scratch(def);
    }

    /// Gives up the swings that `who` has not made.
    pub fn drop_waiting_swings(&mut self, who: EntityId) {
        self.waiting_swings.retain(|w| w.by != who);
    }

    /// The attack of `who` that has swings left.
    pub fn waiting_attack(&self, who: EntityId) -> Option<AbilityId> {
        let mut waiting = self.waiting_swings.iter();
        waiting.find(|w| w.by == who).map(|w| w.ability)
    }

    /// Whether an attack of `who` has swings left to ask for.
    pub fn has_waiting_swings(&self, who: EntityId) -> bool {
        self.waiting_swings
            .iter()
            .any(|w| w.by == who && self.now < w.until)
    }

    /// Whether the next of those swings can land now.
    pub fn next_swing_ready(&self, who: EntityId) -> bool {
        self.waiting_swings
            .iter()
            .any(|w| w.by == who && (w.ready_at..w.until).contains(&self.now))
    }

    /// Whether `who` can go on with an attack: no block, dodge, cast, stagger
    /// or stun stops it.
    fn free_to_strike(&self, who: EntityId) -> bool {
        let now = self.now;
        self.unit(who).is_some_and(|u| {
            u.alive()
                && !u.staggered(now)
                && u.stunned_until <= now
                && !u.blocking
                && u.dodge.is_none()
                && u.caster.activating.is_none()
        })
    }

    /// Executes `Intent::NextSwing`: lands the next swing of the attack on
    /// each of its targets. The off hand strikes with the last swing. A
    /// block, a dodge, a cast, a stagger or a stun ends the attack.
    pub(crate) fn next_swing(&mut self, who: EntityId) {
        if !self.next_swing_ready(who) {
            return;
        }
        let now = self.now;
        let free = self.free_to_strike(who);
        let (mine, others) = std::mem::take(&mut self.waiting_swings)
            .into_iter()
            .partition::<Vec<_>, _>(|w| w.by == who);
        self.waiting_swings = others;
        let Some(ability) = mine.first().map(|w| w.ability).filter(|_| free) else {
            return;
        };
        let Some(idx) = self.ability_idx_mut(ability) else {
            return;
        };
        let def = self.take_def_scratch(idx);
        self.events.push(Event::Swing { by: who, ability });
        if let Some(sweep) = self.sweeps.iter_mut().find(|s| s.by == who) {
            sweep.swings += 1;
            sweep.until = now + SWINGS_WAIT_MS;
        }
        let reach = self.reach_of(who, &def) + SWING_SLACK_CM;
        for mut w in mine {
            let on = w.on.filter(|&t| {
                self.unit(t).is_some_and(|t| {
                    t.alive() && self.unit(who).is_some_and(|u| u.reaches(t, reach))
                })
            });
            if let Some(on) = on.filter(|_| follow_up_lands(w.next, w.rolled)) {
                let mut attacker = self.effective_stats(who, def.attack);
                w.gain.apply(&mut attacker);
                self.follow_up_strike(
                    who,
                    on,
                    &def,
                    w.next,
                    w.damage_scale_pct,
                    &attacker,
                    w.rolled,
                );
            }
            w.next += 1;
            if w.next < def.follow_ups.len() {
                w.ready_at = now + swing_spacing_ms(def.follow_ups.len());
                self.waiting_swings.push(w);
            } else if let Some(on) = on {
                self.off_hand_strikes(who, on, &def, w.damage_scale_pct, w.gain);
            }
            // The target was alive before this swing.
            if let Some(on) = on.filter(|&t| !self.unit(t).is_some_and(|t| t.alive())) {
                self.falls(on, who);
            }
        }
        self.restore_def_scratch(def);
    }

    /// Whom the next shot of `who` strikes, as a light attack finds its
    /// target. With free aim a shot along a direction can strike nobody.
    /// Without free aim a shot needs a target that can be struck.
    fn shot_strikes(
        &self,
        who: EntityId,
        def: &AbilityDef,
        aim: Aim,
    ) -> Result<Option<EntityId>, Refusal> {
        let reach = self.reach_of(who, def);
        if let Aim::Facing(dir) = aim
            && self.rules.free_aim
        {
            return Ok(self.along_with_min(who, reach, def.min_range, dir));
        }
        let t = match aim {
            Aim::Target(t) => Some(t),
            _ => self.unit(who).and_then(|u| u.target),
        }
        .ok_or(Refusal::NoTarget)?;
        self.check_action_target(who, t, reach, def.min_range)?;
        Ok(Some(t))
    }

    /// Whether `who` can fire the next shot of its attack now, aimed with
    /// `aim`. A shot that cannot be fired goes on waiting.
    pub fn can_fire_next_shot(&self, who: EntityId, aim: Aim) -> bool {
        self.next_swing_ready(who)
            && self
                .waiting_swings
                .iter()
                .find(|w| w.by == who)
                .and_then(|w| self.ability(w.ability))
                .is_some_and(|def| self.shot_strikes(who, def, aim).is_ok())
    }

    /// Executes `Intent::NextShot`: fires the next shot of the attack where
    /// `aim` points now. The off hand strikes with the last shot. What ends a
    /// melee attack early ends this one too ([`Self::next_swing`]).
    pub(crate) fn next_shot(&mut self, who: EntityId, aim: Aim) {
        if !self.next_swing_ready(who) {
            return;
        }
        if !self.free_to_strike(who) {
            self.drop_waiting_swings(who);
            return;
        }
        let Some(at) = self.waiting_swings.iter().position(|w| w.by == who) else {
            return;
        };
        let ability = self.waiting_swings[at].ability;
        let Some(idx) = self.ability_idx_mut(ability) else {
            return;
        };
        let def = self.take_def_scratch(idx);
        let Ok(on) = self.shot_strikes(who, &def, aim) else {
            self.restore_def_scratch(def);
            return;
        };
        let mut w = self.waiting_swings.remove(at);
        let shot = self.shot_of(who, aim);
        if let Some(u) = self.unit_mut(who) {
            u.free_shot = shot.dir.filter(|_| on.is_none());
        }
        self.events.push(Event::Shot {
            by: who,
            ability,
            number: w.next as u32 + 1,
        });
        let last = w.next + 1 >= def.follow_ups.len();
        if let Some(t) = on {
            let gain = self.aim_gain(who, t, &def, shot);
            let mut attacker = self.effective_stats(who, def.attack);
            gain.apply(&mut attacker);
            let scale = w.damage_scale_pct;
            let before = self.unit(t).map_or(0, |u| u.hp);
            let mut landed =
                self.follow_up_strike(who, t, &def, w.next, scale, &attacker, w.rolled);
            if last {
                landed |= self.off_hand_strikes(who, t, &def, scale, gain);
            }
            if landed && gain.headshot {
                self.events.push(Event::Headshot { by: who, on: t });
            }
            if landed && w.on != Some(t) {
                self.first_shot_landed(who, t, before);
                w.on = Some(t);
            }
            // The target was alive before this shot.
            if !self.unit(t).is_some_and(|u| u.alive()) {
                self.falls(t, who);
            }
        } else {
            self.events.push(Event::Whiffed {
                by: who,
                ability: def.id,
            });
        }
        if !last {
            w.next += 1;
            w.ready_at = self.now + swing_spacing_ms(def.follow_ups.len());
            self.waiting_swings.push(w);
        }
        self.restore_def_scratch(def);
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
        self.drop_waiting_swings(who);
        self.deliver_action_weapon_strike(who, &def, aim, 100, false, false, shot);
        self.swing_on(who, &def);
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
            medium_scale_pct(charge_ms, def.attack == Attack::Ranged)
        };
        self.events.push(Event::Used {
            by: who,
            ability,
            at: now,
        });
        self.set_stealth(who, false);
        self.drop_waiting_swings(who);
        // A charged attack lands all its swings.
        let split = self
            .unit_mut(who)
            .and_then(|u| u.one_swing_at_a_time.take());
        self.deliver_action_weapon_strike(who, &def, aim, scale_pct, true, full, shot);
        if let Some(u) = self.unit_mut(who) {
            u.one_swing_at_a_time = split;
        }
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
        self.start_sweep(who, def, base_scale_pct, None);
        for t in &targets[..count] {
            self.spare_from_sweep(who, *t);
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
                base_scale_pct * self.cleave_pct() / 100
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
        if reach > 0 && !me.reaches(tu, reach) {
            return Err(Refusal::OutOfRange);
        }
        if me.too_close(tu, min_range) {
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
    /// inside a 90° frontal arc (`±45°`) within `min(reach, 400 cm)` of the edge
    /// of the larger body, and `±250 cm` vertical elevation.
    /// Primary target is nearest the center aim line;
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

        let cleave_reach = reach.min(MELEE_CLEAVE_REACH_CM);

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
            let body = me.body_with(u);
            if !within(d2, reach + body) {
                continue;
            }
            if min_range > 0 && d2 < i64::from(min_range + body).pow(2) {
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
            let near = self
                .unit(best[i].2)
                .is_some_and(|u| within(best[i].1, cleave_reach + me.body_with(u)));
            if i > 0 && !near {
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

/// How hard a medium attack strikes, in percent of the light one: 110 at the
/// shortest charge, rising to 145 at the full charge time of the weapon. That
/// time is [`HEAVY_RANGED_CHARGE_MS`] for a ranged weapon and
/// [`HEAVY_MELEE_CHARGE_MS`] for any other.
pub fn medium_scale_pct(charge_ms: Ms, ranged: bool) -> i64 {
    let full = if ranged {
        HEAVY_RANGED_CHARGE_MS
    } else {
        HEAVY_MELEE_CHARGE_MS
    };
    let charged = charge_ms.clamp(MEDIUM_ATTACK_MIN_MS, full) - MEDIUM_ATTACK_MIN_MS;
    110 + charged as i64 * 35 / (full - MEDIUM_ATTACK_MIN_MS) as i64
}

/// Checks if a unit is currently holding a block and is within the Perfect Block window.
pub fn is_perfect_block(u: &Unit, now: Ms) -> bool {
    u.blocking && now.saturating_sub(u.block_started_at) <= PERFECT_BLOCK_WINDOW_MS
}
