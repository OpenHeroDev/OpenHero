//! Action Mode (Elder Scrolls Online style) deterministic combat rules.
//!
//! Every rule in this module runs only when [`crate::Rules::action`] is true,
//! using integer arithmetic and fixed simulation ticks so co-op peers and
//! replays stay synchronized. Classic SWTOR (`Rules::action == false`) never
//! invokes these paths.
//!
//! Action Mode maneuvers spend each class's default resource (`Unit::resource`):
//! - Pool resources (Force, Energy, Ammo) and inverted resources (Heat) spend a
//!   percentage of `resource.max`.
//! - Builder resources (Jedi Knight Focus / Sith Warrior Rage) use scaled flat
//!   costs and passively regenerate up to a 4-point (`400` centi) baseline in
//!   Action Mode only.

use play::{AbilityId, Aim, EntityId};
use swtor_prep::combat::{self, CastEvent, Centi, Ms, Pool};

use crate::{
    AbilityDef, Alignment, AoE, Attack, Defence, Event, MELEE_REACH, Refusal, Sight, TargetRule,
    TICK, Unit, World, dist2, isqrt,
};

// --- Action Mode constants (integer-only, deterministic) -----------------

/// Delay after an Action Mode resource spend before passive regen resumes (ms).
pub const ACTION_REGEN_DELAY_MS: Ms = 500;

/// Focus/Rage Action-Mode-only passive baseline cap (4.00 points in hundredths).
pub const FOCUS_RAGE_BASELINE: Centi = 400;
/// Focus/Rage Action-Mode-only passive regen rate up to baseline (0.50/s = 1 pt per 2.0 s).
pub const FOCUS_RAGE_REGEN_PER_SEC: i64 = 50;

/// Pool/Heat percentage costs (of `resource.max`).
pub const BLOCK_HIT_COST_PCT: i64 = 18;
pub const PERFECT_BLOCK_COST_PCT: i64 = 9;
pub const DODGE_BASE_COST_PCT: i64 = 28;
pub const BASH_COST_PCT: i64 = 16;
pub const BREAK_FREE_COST_PCT: i64 = 40;
pub const ACTION_SPRINT_COST_PCT_PER_SEC: i64 = 11;

/// Focus/Rage flat costs (in hundredths, 100 = 1 Focus/Rage).
pub const FOCUS_RAGE_BLOCK_HIT_COST: Centi = 200;
pub const FOCUS_RAGE_PERFECT_BLOCK_COST: Centi = 100;
pub const FOCUS_RAGE_DODGE_BASE_COST: Centi = 200;
pub const FOCUS_RAGE_BASH_COST: Centi = 100;
pub const FOCUS_RAGE_BREAK_FREE_COST: Centi = 300;
pub const FOCUS_RAGE_SPRINT_COST_PER_SEC: i64 = 100;

/// Internal cooldown between block resource deductions (ms).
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
/// Extra Dodge resource cost per Dodge Fatigue stack (percent).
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

/// Combat Action Sprint speed bonus (percent).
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
/// Maximum reach for Action Mode melee cleave (cm).
pub const MELEE_CLEAVE_REACH_CM: i32 = 400;
/// Maximum targets hit by an Action Mode melee cleave (1 primary + up to 2 secondary).
pub const MELEE_CLEAVE_MAX_TARGETS: usize = 3;
/// Secondary splash damage share for Action Mode melee cleave (percent).
pub const MELEE_CLEAVE_SECONDARY_PCT: i64 = 50;
/// cos(45 deg) * 1000 for 90-degree melee frontal arc.
pub const MELEE_ARC_COS_1000: i64 = 707;
/// cos(8 deg) * 1000 for strict 8-degree ranged single-target line.
pub const RANGED_LINE_COS_1000: i64 = 990;

/// Synthetic ability id used for Bash events and combat log entries.
pub const BASH_ABILITY_ID: AbilityId = AbilityId(0xBA5B_0001);

/// Kind of enemy telegraph cue for Action Mode counterplay.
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

// --- Class-resource helpers for Action Mode ------------------------------

/// True when `pool` is a builder resource (Jedi Knight Focus / Sith Warrior Rage).
pub fn is_focus_rage(pool: &Pool) -> bool {
    !pool.inverted && pool.max <= 1_500 && pool.per_second == 0
}

/// Action Mode resource cost for a blocked hit (`perfect == true` halves cost).
pub fn block_hit_cost(pool: &Pool, perfect: bool) -> Centi {
    if is_focus_rage(pool) {
        if perfect {
            FOCUS_RAGE_PERFECT_BLOCK_COST
        } else {
            FOCUS_RAGE_BLOCK_HIT_COST
        }
    } else {
        let pct = if perfect {
            PERFECT_BLOCK_COST_PCT
        } else {
            BLOCK_HIT_COST_PCT
        };
        pool.max * pct / 100
    }
}

/// Action Mode resource cost for Roll Dodge with Dodge Fatigue stacks (+33%/stack).
pub fn dodge_cost(pool: &Pool, stacks: u8) -> Centi {
    let base = if is_focus_rage(pool) {
        FOCUS_RAGE_DODGE_BASE_COST
    } else {
        pool.max * DODGE_BASE_COST_PCT / 100
    };
    let pct = 100 + i64::from(stacks) * DODGE_FATIGUE_STEP_PCT;
    (base * pct + 50) / 100
}

/// Action Mode resource cost for Bash.
pub fn bash_cost(pool: &Pool) -> Centi {
    if is_focus_rage(pool) {
        FOCUS_RAGE_BASH_COST
    } else {
        pool.max * BASH_COST_PCT / 100
    }
}

/// Action Mode resource cost for Break Free.
pub fn break_free_cost(pool: &Pool) -> Centi {
    if is_focus_rage(pool) {
        FOCUS_RAGE_BREAK_FREE_COST
    } else {
        pool.max * BREAK_FREE_COST_PCT / 100
    }
}

/// Action Mode Combat Sprint resource drain per second (in hundredths).
pub fn sprint_cost_per_sec(pool: &Pool) -> i64 {
    if is_focus_rage(pool) {
        FOCUS_RAGE_SPRINT_COST_PER_SEC
    } else {
        pool.max * ACTION_SPRINT_COST_PCT_PER_SEC / 100
    }
}

/// True if `pool` has any spendable resource remaining for Combat Action Sprint.
pub fn can_action_sprint(pool: &Pool) -> bool {
    if pool.inverted {
        pool.current < pool.max
    } else {
        pool.current > 0
    }
}

/// Spends `cost` from `u.resource` and arms the 500 ms Action Mode regen delay.
pub fn spend_action_resource(u: &mut Unit, cost: Centi, now: Ms) -> bool {
    if !u.resource.spend(cost) {
        return false;
    }
    u.action_regen_delay_until = u.action_regen_delay_until.max(now + ACTION_REGEN_DELAY_MS);
    u.action_resource_carry = 0;
    true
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
    /// Steps Action Mode timers: timed Roll Dodge movement, Combat Action Sprint
    /// class-resource drain, Focus/Rage 4-point baseline passive regen, and
    /// Dodge Fatigue expiry. No-op when `self.rules.action` is false.
    pub(crate) fn step_action_mode(&mut self, now: Ms) {
        if !self.rules.action {
            return;
        }
        // 1. Step active Roll Dodges using the deterministic ease-out curve.
        for i in 0..self.units.len() {
            let Some(mut dodge) = self.units[i].dodge else {
                continue;
            };
            let id = self.units[i].id;
            if !self.units[i].alive() || self.units[i].staggered(now) {
                self.units[i].dodge = None;
                continue;
            }
            let target_cm = dodge.target_cm_at(now);
            let step_cm = (target_cm - dodge.moved_cm).max(0);
            if step_cm > 0 {
                let dx = (i64::from(dodge.dir[0]) * i64::from(step_cm) / 1_000) as i32;
                let dy = (i64::from(dodge.dir[1]) * i64::from(step_cm) / 1_000) as i32;
                if (dx, dy) != (0, 0) {
                    self.units[i].position[0] += dx;
                    self.units[i].position[1] += dy;
                    if self.units[i].in_cover {
                        self.units[i].in_cover = false;
                        self.cover_changed(id, false);
                    }
                }
                dodge.moved_cm = target_cm;
            }
            if now >= dodge.end {
                self.units[i].dodge = None;
            } else {
                self.units[i].dodge = Some(dodge);
            }
        }

        // 2. Tick Combat Action Sprint drain, Focus/Rage 4-point baseline regen, and Dodge Fatigue.
        for u in &mut self.units {
            if u.dodge_fatigue_stacks > 0 && now >= u.dodge_fatigue_until {
                u.dodge_fatigue_stacks = 0;
            }
            if !u.alive() || u.brain.is_some() || u.alignment != Alignment::Player {
                continue;
            }
            if u.action_sprinting {
                if u.blocking || u.dodge.is_some() || u.staggered(now) {
                    u.action_sprinting = false;
                    u.action_resource_carry = 0;
                } else {
                    let per_sec = sprint_cost_per_sec(&u.resource);
                    let total = per_sec * TICK as i64 + u.action_resource_carry;
                    let whole = total / 1_000;
                    u.action_resource_carry = total % 1_000;
                    u.action_regen_delay_until =
                        u.action_regen_delay_until.max(now + ACTION_REGEN_DELAY_MS);
                    if whole > 0 {
                        if !u.resource.spend(whole) {
                            // Exhausted remaining resource / hit max Heat: stop sprinting.
                            if u.resource.inverted {
                                u.resource.current = u.resource.max;
                            } else {
                                u.resource.current = 0;
                            }
                            u.action_sprinting = false;
                            u.action_resource_carry = 0;
                        } else if !can_action_sprint(&u.resource) {
                            u.action_sprinting = false;
                            u.action_resource_carry = 0;
                        }
                    }
                }
            } else if is_focus_rage(&u.resource)
                && !u.blocking
                && now >= u.action_regen_delay_until
            {
                let cap = FOCUS_RAGE_BASELINE.min(u.resource.max);
                if u.resource.current < cap {
                    let total = FOCUS_RAGE_REGEN_PER_SEC * TICK as i64 + u.action_resource_carry;
                    let whole = total / 1_000;
                    u.action_resource_carry = total % 1_000;
                    u.resource.current = (u.resource.current + whole).min(cap);
                    if u.resource.current >= cap {
                        u.action_resource_carry = 0;
                    }
                } else {
                    u.action_resource_carry = 0;
                }
            }
        }
    }

    /// Cancels light recovery, heavy charge, action sprint, and any active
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

    /// Initiates a timed Roll Dodge in Action Mode, spending the class resource.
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
        let cost = dodge_cost(&u.resource, stacks);
        if !u.resource.can_spend(cost) {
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
        spend_action_resource(u, cost, now);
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

    /// Executes `Intent::Bash` in Action Mode: spends class resource (16% or 1 Focus/Rage),
    /// 600ms cooldown, 350cm frontal cone, light physical damage, interrupts interruptible
    /// casts/channels and applies Off-Balance (5000ms) to interrupted staggerable foes.
    pub(crate) fn perform_bash(&mut self, who: EntityId) {
        if !self.rules.action {
            return;
        }
        let now = self.now;
        let Some(me) = self.unit(who) else { return };
        if !me.alive() || me.staggered(now) || now < me.bash_cd_until {
            return;
        }
        let cost = bash_cost(&me.resource);
        if !me.resource.can_spend(cost) {
            self.events.push(Event::ActionStaminaLow { who });
            return;
        }
        let me_pos = me.position;
        let me_facing = me.facing_deg;
        let me_alignment = me.alignment;

        // Defensive cancel priority (keep block raised if already blocking).
        self.defensive_cancel(who, false);
        if let Some(u) = self.unit_mut(who) {
            spend_action_resource(u, cost, now);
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

        // Light physical damage.
        let mut died = false;
        if let Some(tu) = self.unit_mut(target_id) {
            if !tu.god_mode {
                tu.hp = (tu.hp - BASH_DAMAGE).max(0);
            }
            died = !tu.alive();
            if died {
                tu.blocking = false;
                tu.in_cover = false;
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

    /// Executes `Intent::BreakFree` in Action Mode: spends class resource (40% or 3 Focus/Rage),
    /// clears stun/knockdown/stagger timers, grants 4000ms hard CC immunity integrated
    /// with Resolve.
    pub(crate) fn perform_break_free(&mut self, who: EntityId) {
        if !self.rules.action {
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
        let cost = break_free_cost(&u.resource);
        if !u.resource.can_spend(cost) {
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
            spend_action_resource(u, cost, now);
            u.stunned_until = 0;
            u.knocked_down_until = 0;
            u.staggered_until = 0;
            u.resolve_immune_until = u.resolve_immune_until.max(now + BREAK_FREE_IMMUNITY_MS);
            u.resolve_immune_until
        };
        self.events.push(Event::BrokeFree { who, immune_until });
    }

    /// Applies Off-Balance (5000ms duration, 15000ms immunity after) to a
    /// staggerable unit in Action Mode.
    pub fn apply_off_balance(&mut self, who: EntityId, by: EntityId) -> bool {
        if !self.rules.action {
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

    /// Executes `Intent::LightAttack` in Action Mode: 900ms independent
    /// cooldown, off GCD, immediate hit on wind-up, enters follow-through
    /// recovery that any GCD ability can cancel.
    pub(crate) fn perform_light_attack(&mut self, who: EntityId, ability: AbilityId, aim: Aim) {
        if !self.rules.action {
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
        self.deliver_action_weapon_strike(who, &def, aim, 100, false, false);
        self.restore_def_scratch(def);
    }

    /// Executes `Intent::HeavyAttack` (Medium or Full Heavy) in Action Mode.
    pub(crate) fn perform_heavy_attack(
        &mut self,
        who: EntityId,
        ability: AbilityId,
        aim: Aim,
        charge_ms: Ms,
        full: bool,
    ) {
        if !self.rules.action {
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
        self.deliver_action_weapon_strike(who, &def, aim, scale_pct, true, full);
        self.restore_def_scratch(def);
    }

    /// Delivers a Light or Heavy attack (with melee cleave on `Aim::Facing`,
    /// Full Heavy class-resource restoration, and Off-Balance exploitation).
    fn deliver_action_weapon_strike(
        &mut self,
        who: EntityId,
        def: &AbilityDef,
        aim: Aim,
        base_scale_pct: i64,
        is_heavy: bool,
        full_heavy: bool,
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
            self.land_inner_scaled(who, def, Some(t), i == 0, scale);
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

    fn valid_action_target(
        &self,
        who: EntityId,
        t: EntityId,
        reach: i32,
        min_range: i32,
    ) -> bool {
        let (Some(me), Some(tu)) = (self.unit(who), self.unit(t)) else {
            return false;
        };
        if !tu.alive() || !me.opposes(tu) {
            return false;
        }
        let d2 = dist2(me.position, tu.position);
        if reach > 0 && d2 > i64::from(reach).pow(2) {
            return false;
        }
        if min_range > 0 && d2 < i64::from(min_range).pow(2) {
            return false;
        }
        if self
            .sight
            .as_ref()
            .is_some_and(|s| s.blocked(me.position, tu.position))
        {
            return false;
        }
        true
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
            u.resource.gain(HEAVY_HEAT_VENT * mult);
        } else if is_focus_rage(&u.resource) {
            // Sith Warrior Rage / Jedi Knight Focus: build +3 (+6 on Off-Balance).
            u.resource.gain(HEAVY_RAGE_FOCUS_RESTORE * mult);
        } else {
            // Force, Energy, Ammo: restore 18% of max (36% on Off-Balance).
            let gain = u.resource.max * HEAVY_RESOURCE_RESTORE_PCT / 100 * mult;
            u.resource.gain(gain);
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
            if self
                .sight
                .as_ref()
                .is_some_and(|s| s.blocked(me.position, u.position))
            {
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

    /// Evaluates whether `def` is blockable in Action Mode (`Some(is_weapon)`),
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

    /// Returns whether unit `u` is currently in Action Mode melee cleave eligibility
    /// for an untargeted `Aim::Facing` ability.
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
