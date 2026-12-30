//! Companion follower and combat AI (`CompanionBrain`).
//!
//! A companion follows its owner at a trailing offset, teleports when left
//! more than ~30 metres behind, regenerates out of combat like a player,
//! never pulls a fight the owner has not started, and fights according to its
//! chosen [`CompanionRole`] and [`CompanionStance`].

use crate::ai::{
    AggroGrid, LOS_CACHE_MS, facing_toward, pick_flank_deg, step_toward, step_toward_or_flank,
    threshold_allows,
};
use crate::companions::CompanionRole;
use crate::{Alignment, Event, Refusal, World, dist2, isqrt};
use play::{AbilityId, Aim, EntityId};
use swtor_prep::combat::Ms;

/// Default trailing follow distance behind the owner in centimetres (2.5 m).
pub const DEFAULT_FOLLOW_DISTANCE_CM: i32 = 250;
/// Default lateral offset so the companion does not stand directly behind
/// the owner or block narrow doorways (0.8 m).
pub const DEFAULT_SIDE_OFFSET_CM: i32 = 80;
/// Default catch-up teleport distance in centimetres (30 m).
pub const DEFAULT_CATCH_UP_DISTANCE_CM: i32 = 3_000;
/// Default target movement distance before re-planning cached path (1 m).
pub const DEFAULT_PATH_REPLAN_CM: i32 = 100;
/// Default party HP threshold percentage for healer companions.
pub const DEFAULT_HEAL_THRESHOLD_PCT: u32 = 80;
/// Extra threat generated per tank action so the tank holds aggro.
pub const TANK_EXTRA_THREAT: i64 = 500;
/// How near a companion walks to a target it cannot see, in cm. It stops
/// sooner, at its reach, once it sees the target.
const BLOCKED_STOP_CM: i32 = 50;
/// How long an ability the player pressed waits for the companion to finish
/// what it is doing (its global cooldown or a cast) before it is refused.
pub const PRESS_WAIT_MS: Ms = 3_000;

/// An ability the player pressed on the companion's quickbar, still to be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Press {
    pub ability: AbilityId,
    /// What the owner had targeted when it was pressed.
    pub target: Option<EntityId>,
    /// When it is given up.
    pub until: Ms,
}

/// Combat engagement stance for a [`CompanionBrain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompanionStance {
    /// Follows owner and engages targets in fights the owner has started.
    #[default]
    Follow,
    /// Engages whatever attacks the owner or what the owner fights.
    Active,
    /// Never attacks; disengages and returns to the owner.
    Passive,
}

/// Deterministic companion AI state attached to a companion [`crate::Unit`].
#[derive(Debug, Clone, PartialEq)]
pub struct CompanionBrain {
    pub owner: EntityId,
    /// Trailing follow distance behind the owner in centimetres.
    pub follow_distance: i32,
    /// Distance in centimetres beyond which the companion teleports to the owner.
    pub catch_up_distance: i32,
    pub stance: CompanionStance,
    pub role: CompanionRole,
    /// Ability list in package order.
    pub abilities: Vec<AbilityId>,
    /// Those of `abilities` the player switched off. The companion never picks
    /// one by itself, and uses one only when the player presses it.
    pub switched_off: Vec<AbilityId>,
    /// The ability the player pressed, until it is used or refused.
    pub pressed: Option<Press>,
    /// Selection weight (`1..=250`) per ability.
    pub chances: Vec<u32>,
    /// Priority tier per ability (highest first).
    pub priorities: Vec<i64>,
    /// Health threshold percentage per ability (`0` = none).
    pub thresholds: Vec<u32>,
    /// Whether `thresholds[i]` checks the target's HP rather than caster's HP.
    pub target_thresholds: Vec<bool>,
    /// Combat reach in centimetres.
    pub reach: i32,
    /// Party HP percentage threshold below which a healer heals before attacking.
    pub heal_threshold_pct: u32,
    /// Timestamp when the companion may next act.
    pub ready_at: Ms,
    /// Cached path target position (re-planned when target moves > `path_replan_cm`).
    pub cached_goal: Option<[i32; 3]>,
    /// Cached intermediate steering waypoint.
    pub cached_waypoint: Option<[i32; 3]>,
    /// Re-plan threshold in centimetres (default 100 cm = 1 m).
    pub path_replan_cm: i32,
    /// Next timestamp to refresh LoS / flank raycast.
    pub next_los_check: Ms,
    pub cached_los_target: Option<EntityId>,
    pub cached_los_blocked: bool,
    pub cached_flank_deg: Option<i16>,
}

impl CompanionBrain {
    pub fn new(
        owner: EntityId,
        role: CompanionRole,
        abilities: Vec<AbilityId>,
        reach: i32,
    ) -> Self {
        Self {
            owner,
            follow_distance: DEFAULT_FOLLOW_DISTANCE_CM,
            catch_up_distance: DEFAULT_CATCH_UP_DISTANCE_CM,
            stance: CompanionStance::Follow,
            role,
            abilities,
            switched_off: Vec::new(),
            pressed: None,
            chances: Vec::new(),
            priorities: Vec::new(),
            thresholds: Vec::new(),
            target_thresholds: Vec::new(),
            reach,
            heal_threshold_pct: DEFAULT_HEAL_THRESHOLD_PCT,
            ready_at: 0,
            cached_goal: None,
            cached_waypoint: None,
            path_replan_cm: DEFAULT_PATH_REPLAN_CM,
            next_los_check: 0,
            cached_los_target: None,
            cached_los_blocked: false,
            cached_flank_deg: None,
        }
    }
}

/// Computes the trailing offset behind `owner_pos` based on `owner_facing_deg`.
pub fn trailing_spot(owner_pos: [i32; 3], owner_facing_deg: i32, follow_distance: i32) -> [i32; 3] {
    let rad = (owner_facing_deg as f32).to_radians();
    // Facing 0 is +y, 90 is +x.
    let fwd_x = rad.sin();
    let fwd_y = rad.cos();
    let right_x = fwd_y;
    let right_y = -fwd_x;
    let dx =
        (-fwd_x * follow_distance as f32 + right_x * DEFAULT_SIDE_OFFSET_CM as f32).round() as i32;
    let dy =
        (-fwd_y * follow_distance as f32 + right_y * DEFAULT_SIDE_OFFSET_CM as f32).round() as i32;
    [owner_pos[0] + dx, owner_pos[1] + dy, owner_pos[2]]
}

/// Advances one companion unit's AI for the current tick.
pub(crate) fn turn(w: &mut World, idx: usize, grid: Option<&AggroGrid>) {
    let now = w.now;
    let (
        id,
        mut position,
        hp,
        max_hp,
        alignment,
        speed,
        activating,
        owner_id,
        follow_distance,
        catch_up_distance,
        stance,
        role,
        reach,
        heal_threshold_pct,
        ready_at,
        ability_count,
        path_replan_cm,
    ) = {
        let me = &w.units[idx];
        if !me.alive() || me.staggered(now) {
            return;
        }
        let Some(cb) = me.companion_brain.as_ref() else {
            return;
        };
        (
            me.id,
            me.position,
            me.hp,
            me.max_hp,
            me.alignment,
            w.speed_of(me.id),
            me.caster.activating.is_some(),
            cb.owner,
            cb.follow_distance,
            cb.catch_up_distance,
            cb.stance,
            cb.role,
            cb.reach,
            cb.heal_threshold_pct,
            cb.ready_at,
            cb.abilities.len(),
            cb.path_replan_cm,
        )
    };

    let Some((owner_pos, owner_facing, owner_alive, owner_in_combat, owner_target, owner_party)) =
        w.unit(owner_id).map(|o| {
            (
                o.position,
                o.facing_deg,
                o.alive(),
                o.in_combat,
                o.target,
                o.party,
            )
        })
    else {
        return;
    };
    if !owner_alive {
        return;
    }

    let mut follow_spot = trailing_spot(owner_pos, owner_facing, follow_distance);
    if w.way_blocked(owner_pos, follow_spot) {
        follow_spot = owner_pos;
    }

    // Teleport to owner when left more than catch_up_distance (~30 m) behind.
    let catch_up_sq = i64::from(catch_up_distance.max(100)).pow(2);
    if dist2(position, owner_pos) > catch_up_sq {
        position = follow_spot;
        if let Some(u) = w.unit_mut(id) {
            u.position = follow_spot;
            u.facing_deg = owner_facing;
            if let Some(cb) = &mut u.companion_brain {
                cb.cached_goal = None;
                cb.cached_waypoint = None;
            }
        }
        if stance == CompanionStance::Passive {
            return;
        }
    }

    if use_pressed(w, idx, id, owner_id, role) {
        return;
    }

    // Passive stance: never attacks, clears target, returns to owner.
    if stance == CompanionStance::Passive {
        if let Some(u) = w.unit_mut(id) {
            u.target = None;
        }
        move_with_cached_path(
            w,
            grid,
            idx,
            id,
            position,
            follow_spot,
            speed,
            path_replan_cm,
            100,
        );
        return;
    }

    // Determine combat target without ever pulling a fight the owner has not started.
    let target = pick_combat_target(
        w,
        id,
        alignment,
        owner_id,
        owner_in_combat,
        owner_target,
        stance,
    );

    // Healer scans party health first when in combat (or if owner is hurt in combat).
    if role == CompanionRole::Heal
        && (owner_in_combat || target.is_some())
        && now >= ready_at
        && !activating
        && try_heal_party(
            w,
            idx,
            id,
            alignment,
            owner_id,
            owner_party,
            reach,
            heal_threshold_pct,
            ability_count,
        )
    {
        return;
    }

    let Some(t) = target else {
        if let Some(u) = w.unit_mut(id) {
            u.target = None;
        }
        move_with_cached_path(
            w,
            grid,
            idx,
            id,
            position,
            follow_spot,
            speed,
            path_replan_cm,
            100,
        );
        return;
    };

    if let Some(u) = w.unit_mut(id) {
        u.target = Some(t);
    }
    let Some(goal) = w.unit(t).map(|u| u.position) else {
        return;
    };
    if let Some(f) = facing_toward(position, goal)
        && let Some(u) = w.unit_mut(id)
    {
        u.facing_deg = f;
    }

    if now < ready_at || activating {
        return;
    }

    let (los_blocked, _flank_deg) = cached_los(w, idx, id, position, t, goal, now);

    // Tank role: if target is not focused on the companion, try a taunt ability first.
    if role == CompanionRole::Tank {
        let target_on_me = w.unit(t).is_some_and(|u| u.target == Some(id));
        if !target_on_me {
            for i in 0..ability_count {
                let cb = w.units[idx].companion_brain.as_ref().unwrap();
                let a = cb.abilities[i];
                // Taunts are not picked by chance, so `chances` cannot stop one.
                if cb.switched_off.contains(&a) {
                    continue;
                }
                let is_taunt = w.ability(a).is_some_and(|d| d.taunt);
                if is_taunt
                    && w.check_with_los(id, a, Some(t), Some(los_blocked)).is_ok()
                    && w.use_ability(id, a, Aim::Target(t)).is_ok()
                {
                    add_tank_threat(w, t, id, TANK_EXTRA_THREAT);
                    return;
                }
            }
        }
    }

    // Select best ready ability using Brain's priority and health-threshold rules.
    let (target_hp, target_max_hp) = w.unit(t).map_or((0, 0), |u| (u.hp, u.max_hp));
    let mut best_tier: Option<i64> = None;
    let mut candidates: Vec<(AbilityId, u32)> = Vec::new();
    for i in 0..ability_count {
        let (a, priority, threshold, target_thresh, chance) = {
            let cb = w.units[idx].companion_brain.as_ref().unwrap();
            if cb.switched_off.contains(&cb.abilities[i]) {
                continue;
            }
            (
                cb.abilities[i],
                cb.priorities.get(i).copied().unwrap_or(0),
                cb.thresholds.get(i).copied().unwrap_or(0),
                cb.target_thresholds.get(i).copied().unwrap_or(false),
                cb.chances.get(i).copied().unwrap_or(100),
            )
        };
        if chance == 0 || best_tier.is_some_and(|bp| priority < bp) {
            continue;
        }
        // Skip friendly heals in the offensive loop.
        if w.ability(a)
            .is_some_and(|d| d.target_rule == crate::TargetRule::Friendly && d.heal.is_some())
        {
            continue;
        }
        let (chk_hp, chk_max) = if target_thresh {
            (target_hp, target_max_hp)
        } else {
            (hp, max_hp)
        };
        if !threshold_allows(threshold, chk_hp, chk_max) {
            continue;
        }
        if w.check_with_los(id, a, Some(t), Some(los_blocked)).is_ok() {
            match best_tier {
                None => {
                    best_tier = Some(priority);
                    candidates.push((a, chance));
                }
                Some(bp) if priority > bp => {
                    best_tier = Some(priority);
                    candidates.clear();
                    candidates.push((a, chance));
                }
                Some(bp) if priority == bp => {
                    candidates.push((a, chance));
                }
                _ => {}
            }
        }
    }

    if !candidates.is_empty() {
        let picked = if candidates.len() == 1 {
            candidates[0].0
        } else {
            let total: u64 = candidates.iter().map(|&(_, wt)| u64::from(wt)).sum();
            let mut roll = w.rng.next_u64() % total.max(1);
            let mut chosen = candidates[0].0;
            for &(a, weight) in &candidates {
                let w64 = u64::from(weight);
                if roll < w64 {
                    chosen = a;
                    break;
                }
                roll -= w64;
            }
            chosen
        };
        if w.use_ability(id, picked, Aim::Target(t)).is_ok() {
            if role == CompanionRole::Tank {
                add_tank_threat(w, t, id, TANK_EXTRA_THREAT);
            }
            return;
        }
    }

    // Close to attack reach using cached pathing. The range checks take the
    // larger body off the distance, so it comes on top here. With something
    // in the way the companion walks on until it sees its target.
    let body = w
        .unit(t)
        .zip(w.unit(id))
        .map_or(0, |(foe, me)| me.body_with(foe));
    let approach = if los_blocked {
        BLOCKED_STOP_CM
    } else {
        (reach * 85 / 100).max(50) + body
    };
    move_with_cached_path(
        w,
        grid,
        idx,
        id,
        position,
        goal,
        speed,
        path_replan_cm,
        approach,
    );
}

impl World {
    /// Has `companion` use `ability` because the player pressed it, switched
    /// on or off and in any stance. It is aimed at what the owner has targeted
    /// now, and used on the companion's next turn, or as soon as it finishes
    /// what it is doing. One that then can't be used is an [`Event::Refused`].
    pub fn press_companion_ability(
        &mut self,
        companion: EntityId,
        ability: AbilityId,
    ) -> Result<(), Refusal> {
        let now = self.now;
        let owner = self
            .unit(companion)
            .and_then(|u| u.companion_brain.as_ref())
            .map(|cb| cb.owner);
        let target = owner.and_then(|o| self.unit(o)).and_then(|o| o.target);
        let u = self.unit_mut(companion).ok_or(Refusal::Dead)?;
        if !u.alive() {
            return Err(Refusal::Dead);
        }
        let cb = u.companion_brain.as_mut().ok_or(Refusal::UnknownAbility)?;
        if !cb.abilities.contains(&ability) {
            return Err(Refusal::UnknownAbility);
        }
        cb.pressed = Some(Press {
            ability,
            target,
            until: now + PRESS_WAIT_MS,
        });
        Ok(())
    }
}

/// Uses the ability the player pressed, if one waits. Returns whether that
/// took the companion's turn.
fn use_pressed(
    w: &mut World,
    idx: usize,
    id: EntityId,
    owner_id: EntityId,
    role: CompanionRole,
) -> bool {
    let now = w.now;
    let Some(press) = w.units[idx]
        .companion_brain
        .as_ref()
        .and_then(|cb| cb.pressed)
    else {
        return false;
    };
    // A press left over from before a stun is not used late.
    let used = if now > press.until {
        Err(Refusal::Busy)
    } else {
        // A friendly ability goes to the friend the owner targeted, or else to
        // the owner. Any other goes to the owner's enemy, or else to the one
        // the companion fights.
        let friendly = w
            .ability(press.ability)
            .is_some_and(|d| d.heal.is_some() || d.target_rule == crate::TargetRule::Friendly);
        let fits = |t: &EntityId| {
            w.unit(*t)
                .is_some_and(|t| t.alive() && w.units[idx].opposes(t) != friendly)
        };
        let fallback = if friendly {
            Some(owner_id)
        } else {
            w.units[idx].target
        };
        let target = press.target.filter(fits).or_else(|| fallback.filter(fits));
        let facing = target
            .and_then(|t| w.unit(t))
            .and_then(|t| facing_toward(w.units[idx].position, t.position));
        if let Some(facing) = facing
            && w.units[idx].caster.activating.is_none()
        {
            w.units[idx].facing_deg = facing;
        }
        w.use_ability(id, press.ability, target.map_or(Aim::None, Aim::Target))
            .map(|()| target.filter(|_| !friendly))
    };
    if matches!(used, Err(Refusal::Gcd | Refusal::Busy)) && now < press.until {
        return false;
    }
    if let Some(cb) = &mut w.units[idx].companion_brain {
        cb.pressed = None;
    }
    match used {
        Ok(foe) => {
            if role == CompanionRole::Tank
                && let Some(foe) = foe
            {
                add_tank_threat(w, foe, id, TANK_EXTRA_THREAT);
            }
            true
        }
        Err(why) => {
            w.events.push(Event::Refused {
                by: id,
                ability: press.ability,
                why,
            });
            false
        }
    }
}

fn pick_combat_target(
    w: &World,
    my_id: EntityId,
    alignment: Alignment,
    owner_id: EntityId,
    owner_in_combat: bool,
    owner_target: Option<EntityId>,
    stance: CompanionStance,
) -> Option<EntityId> {
    let is_valid_foe = |tid: EntityId| {
        w.unit(tid)
            .is_some_and(|u| u.alive() && alignment.opposes(u.alignment) && !u.evading)
    };

    // Any enemy actively attacking the owner or companion is a started fight.
    let attacker_on_owner = w
        .units
        .iter()
        .find(|u| {
            u.alive() && alignment.opposes(u.alignment) && !u.evading && u.target == Some(owner_id)
        })
        .map(|u| u.id);
    if stance == CompanionStance::Active
        && let Some(att) = attacker_on_owner
    {
        return Some(att);
    }

    // Owner's target, only when the owner has started the fight (`owner_in_combat`)
    // or that enemy is already targeting the owner/companion.
    if let Some(ot) = owner_target
        && is_valid_foe(ot)
        && (owner_in_combat
            || w.unit(ot)
                .is_some_and(|u| u.target == Some(owner_id) || u.target == Some(my_id)))
    {
        return Some(ot);
    }

    if let Some(att) = attacker_on_owner {
        return Some(att);
    }

    w.units
        .iter()
        .find(|u| {
            u.alive() && alignment.opposes(u.alignment) && !u.evading && u.target == Some(my_id)
        })
        .map(|u| u.id)
}

#[allow(clippy::too_many_arguments)]
fn try_heal_party(
    w: &mut World,
    idx: usize,
    id: EntityId,
    alignment: Alignment,
    owner_id: EntityId,
    owner_party: u32,
    reach: i32,
    heal_threshold_pct: u32,
    ability_count: usize,
) -> bool {
    for i in 0..ability_count {
        let (a, threshold, chance) = {
            let cb = w.units[idx].companion_brain.as_ref().unwrap();
            if cb.switched_off.contains(&cb.abilities[i]) {
                continue;
            }
            (
                cb.abilities[i],
                cb.thresholds.get(i).copied().unwrap_or(0),
                cb.chances.get(i).copied().unwrap_or(100),
            )
        };
        if chance == 0 {
            continue;
        }
        let Some((heal_range, is_friendly_heal)) = w.ability(a).map(|def| {
            (
                if def.range > 0 { def.range } else { reach },
                def.target_rule == crate::TargetRule::Friendly && def.heal.is_some(),
            )
        }) else {
            continue;
        };
        if !is_friendly_heal {
            continue;
        }
        let Some(me) = w.unit(id) else { return false };
        let eff_thresh = if threshold == 0 {
            heal_threshold_pct
        } else {
            threshold
        };
        let ally = w
            .units
            .iter()
            .filter(|u| {
                u.alive()
                    && (u.id == owner_id
                        || u.id == id
                        || (owner_party != 0 && u.party == owner_party)
                        || u.alignment == alignment)
                    && u.hp < u.max_hp
                    && me.reaches(u, heal_range)
                    && threshold_allows(eff_thresh, u.hp, u.max_hp)
            })
            .min_by_key(|u| (u.hp * 1_000 / u.max_hp.max(1), u.id))
            .map(|u| u.id);
        if let Some(ally_id) = ally
            && w.check(id, a, Some(ally_id)).is_ok()
        {
            return w.use_ability(id, a, Aim::Target(ally_id)).is_ok();
        }
    }
    false
}

fn add_tank_threat(w: &mut World, target: EntityId, companion_id: EntityId, amount: i64) {
    if let Some(tu) = w.unit_mut(target)
        && let Some(b) = &mut tu.brain
    {
        b.add_threat(companion_id, amount);
    }
}

fn cached_los(
    w: &mut World,
    idx: usize,
    id: EntityId,
    position: [i32; 3],
    target: EntityId,
    goal: [i32; 3],
    now: Ms,
) -> (bool, Option<i16>) {
    let cached = w.units[idx].companion_brain.as_ref().and_then(|cb| {
        (cb.cached_los_target == Some(target) && now < cb.next_los_check)
            .then_some((cb.cached_los_blocked, cb.cached_flank_deg))
    });
    if let Some(hit) = cached {
        return hit;
    }
    let blocked = w.sight_blocked(id, target);
    let flank = if blocked {
        pick_flank_deg(w, position, goal)
    } else {
        None
    };
    if let Some(cb) = &mut w.units[idx].companion_brain {
        cb.next_los_check = now + LOS_CACHE_MS;
        cb.cached_los_target = Some(target);
        cb.cached_los_blocked = blocked;
        cb.cached_flank_deg = flank;
    }
    (blocked, flank)
}

/// Moves toward `goal`, caching the planned waypoint and only re-planning when
/// `goal` moves more than `path_replan_cm` (1 m by default).
#[allow(clippy::too_many_arguments)]
fn move_with_cached_path(
    w: &mut World,
    grid: Option<&AggroGrid>,
    idx: usize,
    id: EntityId,
    position: [i32; 3],
    goal: [i32; 3],
    speed: i32,
    path_replan_cm: i32,
    stop_within_cm: i32,
) {
    if dist2(position, goal) <= i64::from(stop_within_cm).pow(2) {
        return;
    }
    let replan_sq = i64::from(path_replan_cm.max(1)).pow(2);
    let (needs_replan, cached_wp) = {
        let cb = w.units[idx].companion_brain.as_ref().unwrap();
        let moved = cb
            .cached_goal
            .is_none_or(|prev| dist2(prev, goal) > replan_sq);
        let reached_wp = cb
            .cached_waypoint
            .is_some_and(|wp| dist2(position, wp) <= 50 * 50);
        (moved || reached_wp, cb.cached_waypoint)
    };

    let (los_blocked, flank_deg, waypoint) = if needs_replan {
        let blocked = w.way_blocked(position, goal);
        let flank = if blocked {
            pick_flank_deg(w, position, goal)
        } else {
            None
        };
        let wp = if blocked && let Some(deg) = flank {
            let (dx, dy) = (
                (goal[0] - position[0]) as f32,
                (goal[1] - position[1]) as f32,
            );
            let len = isqrt(
                i64::from(goal[0] - position[0]).pow(2) + i64::from(goal[1] - position[1]).pow(2),
            ) as f32;
            if len > 1.0 {
                let rad = dy.atan2(dx) + (deg as f32).to_radians();
                let step = 300.0f32.min(len);
                [
                    position[0] + (rad.cos() * step).round() as i32,
                    position[1] + (rad.sin() * step).round() as i32,
                    position[2],
                ]
            } else {
                goal
            }
        } else {
            goal
        };
        if let Some(cb) = &mut w.units[idx].companion_brain {
            cb.cached_goal = Some(goal);
            cb.cached_waypoint = Some(wp);
        }
        (blocked, flank, wp)
    } else {
        let wp = cached_wp.unwrap_or(goal);
        (false, None, wp)
    };

    let blocked = needs_replan.then_some(los_blocked);
    if let Some(to) = crate::route::heading(w, id, position, goal, blocked, speed) {
        step_toward(w, grid, id, position, to, speed);
        return;
    }
    step_toward_or_flank(
        w,
        grid,
        id,
        position,
        waypoint,
        speed,
        los_blocked,
        flank_deg,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Brain;
    use crate::tuning;
    use crate::{AbilityDef, Heal, Sight, SightHook, Unit, World, dist2};

    const OWNER: EntityId = EntityId(1);
    const COMP: EntityId = EntityId(2);
    const FOE: EntityId = EntityId(3);

    fn ability(id: u64, damage: i64) -> AbilityDef {
        AbilityDef::instant(AbilityId(id), damage, 3_000)
    }

    struct DoorWall {
        /// Wall along x = 300, with a doorway gap for y in [-100, 100].
        wall_x: i32,
    }

    impl Sight for DoorWall {
        fn blocked(&self, from: [i32; 3], to: [i32; 3]) -> bool {
            let min_x = from[0].min(to[0]);
            let max_x = from[0].max(to[0]);
            if !(min_x <= self.wall_x && self.wall_x <= max_x) {
                return false;
            }
            let dx = to[0] - from[0];
            if dx == 0 {
                return false;
            }
            let t = (self.wall_x - from[0]) as f32 / dx as f32;
            let y_at_wall = from[1] as f32 + t * (to[1] - from[1]) as f32;
            !(-100.0..=100.0).contains(&y_at_wall)
        }
    }

    #[test]
    fn follower_crosses_room_door_without_stopping() {
        let mut w = World::default();
        w.sight = Some(SightHook::new(DoorWall { wall_x: 300 }));
        let owner = Unit::new(OWNER, 10_000, [500, 0, 0], false);
        let mut comp = Unit::new(COMP, 8_000, [100, 200, 0], false);
        comp.companion_brain = Some(CompanionBrain::new(
            OWNER,
            CompanionRole::Damage,
            vec![],
            400,
        ));
        w.units = vec![owner, comp];

        for _ in 0..80 {
            w.step(&[]);
        }
        let pos = w.unit(COMP).unwrap().position;
        assert!(
            pos[0] > 300,
            "companion should cross doorway at x=300, got {pos:?}"
        );
        assert!(dist2(pos, [500, 0, 0]) <= 350 * 350);
    }

    #[test]
    fn follower_teleports_when_40m_behind_and_regenerates_out_of_combat() {
        let mut w = World::default();
        let owner = Unit::new(OWNER, 10_000, [4_000, 0, 0], false);
        let mut comp = Unit::new(COMP, 8_000, [0, 0, 0], false);
        comp.hp = 4_000;
        comp.left_combat_at = 0;
        comp.companion_brain = Some(CompanionBrain::new(
            OWNER,
            CompanionRole::Damage,
            vec![],
            400,
        ));
        w.units = vec![owner, comp];

        w.step(&[]);
        let pos = w.unit(COMP).unwrap().position;
        assert!(
            dist2(pos, [4_000, 0, 0]) <= 400 * 400,
            "companion 40m behind must teleport beside owner, got {pos:?}"
        );

        // Advance past OUT_OF_COMBAT_DELAY_MS and confirm out-of-combat regen works.
        let ticks = (tuning::OUT_OF_COMBAT_DELAY_MS / crate::TICK) as usize + 5;
        for _ in 0..ticks {
            w.step(&[]);
        }
        assert!(w.unit(COMP).unwrap().hp > 4_000);
    }

    #[test]
    fn passive_stance_never_attacks_even_when_owner_is_attacked() {
        let mut w = World::default();
        let hit = ability(1, 100);
        w.abilities.push(hit.clone());

        let owner = Unit::new(OWNER, 10_000, [0, 0, 0], false);
        let mut comp = Unit::new(COMP, 8_000, [-200, 0, 0], false);
        let mut cb = CompanionBrain::new(OWNER, CompanionRole::Damage, vec![hit.id], 3_000);
        cb.stance = CompanionStance::Passive;
        comp.companion_brain = Some(cb);

        let mut foe = Unit::new(FOE, 10_000, [300, 0, 0], true);
        foe.target = Some(OWNER);
        foe.brain = Some(Brain::new([300, 0, 0], vec![hit.id], 400));

        w.units = vec![owner, comp, foe];
        for _ in 0..20 {
            w.step(&[]);
        }
        assert_eq!(
            w.unit(FOE).unwrap().hp,
            10_000,
            "passive companion must not attack"
        );
        assert_eq!(w.unit(COMP).unwrap().target, None);
    }

    #[test]
    fn companion_never_pulls_unstarted_fight() {
        let mut w = World::default();
        let hit = ability(1, 100);
        w.abilities.push(hit.clone());

        let mut owner = Unit::new(OWNER, 10_000, [0, 0, 0], false);
        owner.target = Some(FOE); // Targeted only, not in combat yet.
        let mut comp = Unit::new(COMP, 8_000, [-200, 0, 0], false);
        comp.companion_brain = Some(CompanionBrain::new(
            OWNER,
            CompanionRole::Damage,
            vec![hit.id],
            3_000,
        ));
        let foe = Unit::new(FOE, 10_000, [300, 0, 0], true);
        w.units = vec![owner, comp, foe];

        for _ in 0..10 {
            w.step(&[]);
        }
        assert_eq!(
            w.unit(FOE).unwrap().hp,
            10_000,
            "companion must not pull unstarted fight"
        );
    }

    #[test]
    fn three_role_fight_behaviors_healer_tank_and_dps() {
        // 1. Healer heals damaged owner before attacking.
        let mut heal = AbilityDef::healing(
            AbilityId(10),
            Heal {
                coefficient: 0.0,
                standard_health: 20_000.0,
                share: (0.1, 0.1),
            },
            3_000,
        );
        heal.target_rule = crate::TargetRule::Friendly;
        let attack = ability(11, 100);

        let mut w = World::default();
        w.abilities.push(heal.clone());
        w.abilities.push(attack.clone());
        let mut owner = Unit::new(OWNER, 10_000, [0, 0, 0], false);
        owner.hp = 5_000;
        owner.in_combat = true;
        owner.target = Some(FOE);
        let mut comp = Unit::new(COMP, 8_000, [-200, 0, 0], false);
        comp.companion_brain = Some(CompanionBrain::new(
            OWNER,
            CompanionRole::Heal,
            vec![heal.id, attack.id],
            3_000,
        ));
        let mut foe = Unit::new(FOE, 10_000, [500, 0, 0], true);
        foe.target = Some(OWNER);
        w.units = vec![owner, comp, foe];
        w.step(&[]);
        assert!(
            w.unit(OWNER).unwrap().hp > 5_000,
            "healer should heal wounded owner first"
        );
        assert_eq!(
            w.unit(FOE).unwrap().hp,
            10_000,
            "healer should heal before attacking"
        );

        // 2. Tank uses taunt and builds threat via Brain::add_threat.
        let mut taunt = AbilityDef::instant(AbilityId(20), 0, 3_000);
        taunt.taunt = true;
        let mut w_tank = World::default();
        w_tank.abilities.push(taunt.clone());
        w_tank.abilities.push(attack.clone());
        let mut owner = Unit::new(OWNER, 10_000, [0, 0, 0], false);
        owner.in_combat = true;
        owner.target = Some(FOE);
        let mut comp = Unit::new(COMP, 12_000, [-200, 0, 0], false);
        comp.companion_brain = Some(CompanionBrain::new(
            OWNER,
            CompanionRole::Tank,
            vec![taunt.id, attack.id],
            3_000,
        ));
        let mut foe = Unit::new(FOE, 10_000, [500, 0, 0], true);
        foe.target = Some(OWNER);
        foe.brain = Some(Brain::new([500, 0, 0], vec![], 400));
        w_tank.units = vec![owner, comp, foe];
        w_tank.step(&[]);
        let foe_brain = w_tank.unit(FOE).unwrap().brain.as_ref().unwrap();
        assert!(
            foe_brain.forced.is_some_and(|(who, _)| who == COMP),
            "tank should taunt foe onto itself"
        );
        assert!(
            foe_brain
                .threat
                .iter()
                .any(|(who, amt)| *who == COMP && *amt >= TANK_EXTRA_THREAT),
            "tank should add threat via Brain::add_threat"
        );

        // 3. DPS uses higher-priority burst ability first.
        let burst = ability(30, 2_000);
        let filler = ability(31, 200);
        let mut w_dps = World::default();
        w_dps.abilities.push(burst.clone());
        w_dps.abilities.push(filler.clone());
        let mut owner = Unit::new(OWNER, 10_000, [0, 0, 0], false);
        owner.in_combat = true;
        owner.target = Some(FOE);
        let mut comp = Unit::new(COMP, 8_000, [-200, 0, 0], false);
        let mut cb = CompanionBrain::new(
            OWNER,
            CompanionRole::Damage,
            vec![filler.id, burst.id],
            3_000,
        );
        cb.priorities = vec![0, 10];
        comp.companion_brain = Some(cb);
        let mut foe = Unit::new(FOE, 10_000, [500, 0, 0], true);
        foe.target = Some(OWNER);
        w_dps.units = vec![owner, comp, foe];
        w_dps.step(&[]);
        assert_eq!(
            w_dps.unit(FOE).unwrap().hp,
            8_000,
            "DPS should use burst ability first"
        );
    }

    #[test]
    fn a_companion_walks_on_until_it_sees_its_target() {
        let mut w = World::default();
        w.sight = Some(SightHook::new(DoorWall { wall_x: 300 }));
        let mut hit = ability(1, 100);
        hit.flags.requires_line_of_sight = true;
        w.abilities.push(hit.clone());
        let mut owner = Unit::new(OWNER, 10_000, [500, 200, 0], false);
        owner.in_combat = true;
        owner.target = Some(FOE);
        // The foe is well inside the companion's 30 m, behind the wall.
        let start = [100, 600, 0];
        let mut comp = Unit::new(COMP, 8_000, start, false);
        comp.companion_brain = Some(CompanionBrain::new(
            OWNER,
            CompanionRole::Damage,
            vec![hit.id],
            3_000,
        ));
        let mut foe = Unit::new(FOE, 10_000, [500, 0, 0], true);
        foe.target = Some(OWNER);
        w.units = vec![owner, comp, foe];

        w.step(&[]);
        assert_eq!(w.unit(FOE).unwrap().hp, 10_000, "nothing to shoot at yet");
        for _ in 0..4 {
            w.step(&[]);
        }
        assert_ne!(w.unit(COMP).unwrap().position, start, "it does not wait");
        for _ in 0..200 {
            w.step(&[]);
        }
        assert!(w.unit(FOE).unwrap().hp < 10_000, "it found a clear line");
    }

    const TAUNT: AbilityId = AbilityId(20);
    const HEAL: AbilityId = AbilityId(10);
    const HIT: AbilityId = AbilityId(11);

    /// A started fight: the foe is on the wounded owner, and the companion
    /// has a heal, a taunt and an attack.
    fn fight(role: CompanionRole, switched_off: &[AbilityId]) -> World {
        let mut heal = AbilityDef::healing(
            HEAL,
            Heal {
                coefficient: 0.0,
                standard_health: 20_000.0,
                share: (0.1, 0.1),
            },
            3_000,
        );
        heal.target_rule = crate::TargetRule::Friendly;
        let mut taunt = AbilityDef::instant(TAUNT, 0, 3_000);
        taunt.taunt = true;
        let mut w = World::default();
        w.abilities = vec![heal, taunt, ability(11, 100)];
        let mut owner = Unit::new(OWNER, 10_000, [0, 0, 0], false);
        owner.hp = 5_000;
        owner.in_combat = true;
        owner.target = Some(FOE);
        let mut comp = Unit::new(COMP, 8_000, [-200, 0, 0], false);
        let mut cb = CompanionBrain::new(OWNER, role, vec![HEAL, TAUNT, HIT], 3_000);
        cb.switched_off = switched_off.to_vec();
        comp.companion_brain = Some(cb);
        let mut foe = Unit::new(FOE, 1_000_000, [500, 0, 0], true);
        foe.target = Some(OWNER);
        foe.brain = Some(Brain::new([500, 0, 0], vec![], 400));
        w.units = vec![owner, comp, foe];
        w
    }

    fn refused(w: &World) -> Vec<Refusal> {
        w.events
            .iter()
            .filter_map(|e| match e {
                Event::Refused { by: COMP, why, .. } => Some(*why),
                _ => None,
            })
            .collect()
    }

    fn healed(w: &World) -> bool {
        w.unit(OWNER).unwrap().hp > 5_000
    }

    fn taunted(w: &World) -> bool {
        let brain = w.unit(FOE).unwrap().brain.as_ref().unwrap();
        brain.forced.is_some_and(|(who, _)| who == COMP)
    }

    fn hurt(w: &World) -> bool {
        w.unit(FOE).unwrap().hp < 1_000_000
    }

    #[test]
    fn no_role_picks_a_switched_off_ability_by_itself() {
        for role in [
            CompanionRole::Tank,
            CompanionRole::Heal,
            CompanionRole::Damage,
        ] {
            let mut w = fight(role, &[HEAL, TAUNT, HIT]);
            for _ in 0..200 {
                w.step(&[]);
                assert!(!healed(&w) && !taunted(&w) && !hurt(&w), "{role:?}");
            }
        }
        let run = |role, off: &[AbilityId]| {
            let mut w = fight(role, off);
            w.step(&[]);
            (healed(&w), taunted(&w), hurt(&w))
        };
        // Switched on, each role does its own job; switched off, it attacks.
        assert_eq!(run(CompanionRole::Tank, &[]), (false, true, false));
        assert_eq!(run(CompanionRole::Tank, &[TAUNT]), (false, false, true));
        assert_eq!(run(CompanionRole::Heal, &[]), (true, false, false));
        assert_eq!(
            run(CompanionRole::Heal, &[HEAL, TAUNT]),
            (false, false, true)
        );
    }

    #[test]
    fn a_pressed_ability_is_used_once_though_switched_off() {
        for role in [
            CompanionRole::Tank,
            CompanionRole::Heal,
            CompanionRole::Damage,
        ] {
            for stance in [CompanionStance::Follow, CompanionStance::Passive] {
                let all = [HEAL, TAUNT, HIT];
                let pressed = |a: AbilityId| {
                    let mut w = fight(role, &all);
                    let cb = w.unit_mut(COMP).unwrap().companion_brain.as_mut().unwrap();
                    cb.stance = stance;
                    w.press_companion_ability(COMP, a).unwrap();
                    w.step(&[]);
                    assert!(refused(&w).is_empty(), "{:?}", refused(&w));
                    let cb = w.unit(COMP).unwrap().companion_brain.as_ref().unwrap();
                    assert_eq!(cb.pressed, None);
                    (healed(&w), taunted(&w), hurt(&w))
                };
                // The heal goes to the owner, who has an enemy targeted.
                assert_eq!(pressed(HEAL), (true, false, false));
                assert_eq!(pressed(TAUNT), (false, true, false));
                assert_eq!(pressed(HIT), (false, false, true));
            }
        }
    }

    #[test]
    fn a_press_waits_for_the_global_cooldown() {
        let mut w = fight(CompanionRole::Damage, &[HEAL, TAUNT]);
        w.step(&[]);
        assert!(hurt(&w));
        w.press_companion_ability(COMP, HEAL).unwrap();
        w.step(&[]);
        assert!(!healed(&w), "still on the global cooldown");
        while w.now < crate::GCD + 500 {
            w.step(&[]);
            assert!(refused(&w).is_empty());
        }
        assert!(healed(&w));
    }

    #[test]
    fn a_press_that_cannot_be_used_is_refused_once() {
        let mut w = fight(CompanionRole::Tank, &[HEAL, TAUNT, HIT]);
        w.unit_mut(FOE).unwrap().position = [20_000, 0, 0];
        w.press_companion_ability(COMP, TAUNT).unwrap();
        w.step(&[]);
        assert_eq!(refused(&w), [Refusal::OutOfRange]);
        w.events.clear();
        w.step(&[]);
        assert!(refused(&w).is_empty());

        assert_eq!(
            w.press_companion_ability(COMP, AbilityId(99)),
            Err(Refusal::UnknownAbility)
        );
        w.unit_mut(COMP).unwrap().hp = 0;
        assert_eq!(w.press_companion_ability(COMP, HIT), Err(Refusal::Dead));
    }
}
