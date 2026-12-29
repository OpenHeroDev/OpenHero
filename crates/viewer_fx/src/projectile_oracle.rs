//! Transaction-keyed combat projectile lifecycle oracle.
//!
//! Ability appearance scripts launch projectiles and listen for three flight
//! events: proximity arrival (`Near`), impact arrival (`Collide`), and flight
//! expiration (`Timeout`). This module tracks active projectiles by transaction
//! identifier and emits those trigger events as projectiles move through world
//! space.

use std::collections::HashMap;

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use viewer::state::FreeShot;

/// Unique identifier for a tracked combat projectile transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectileTransactionId(pub u64);

/// Lifecycle trigger emitted when a tracked projectile reaches a milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectileTriggerKind {
    /// Projectile entered its configured `NearDistance` radius around the target.
    Near,
    /// Projectile reached its destination target or impact point.
    Collide,
    /// Projectile exceeded its maximum flight duration without colliding.
    Timeout,
}

/// Event delivered to the FX graph when a projectile milestone fires.
#[derive(Debug, Clone)]
pub struct ProjectileTriggerEvent {
    pub tx_id: ProjectileTransactionId,
    pub kind: ProjectileTriggerKind,
    pub caster: EntityId,
    pub target: Option<EntityId>,
    pub ability: AbilityId,
    pub projectile_name: String,
    pub position: Vec3,
    /// Where the projectile was just before `position`.
    pub came_from: Vec3,
    /// Set for a shot without a target (see [`ProjectileOracle::mark_free`]).
    pub free: Option<FreeShot>,
}

/// Active projectile flight state stored inside [`ProjectileOracle`].
#[derive(Debug, Clone)]
pub struct TrackedProjectile {
    pub tx_id: ProjectileTransactionId,
    pub caster: EntityId,
    pub target: Option<EntityId>,
    pub ability: AbilityId,
    pub projectile_name: String,
    pub position: Vec3,
    pub target_pos: Vec3,
    pub speed_m: f32,
    pub near_distance_m: f32,
    pub age: f32,
    pub timeout_secs: f32,
    pub near_fired: bool,
    /// Whether the oracle's own target lookup moves the destination. A
    /// launched effect projectile sets its destination itself (see
    /// [`ProjectileOracle::set_destination`]).
    pub track_target: bool,
    /// Set for a shot without a target (see [`ProjectileOracle::mark_free`]).
    pub free: Option<FreeShot>,
}

/// Central registry tracking active combat projectiles by transaction ID.
#[derive(Resource, Default, Debug)]
pub struct ProjectileOracle {
    next_id: u64,
    active: HashMap<ProjectileTransactionId, TrackedProjectile>,
    /// Events produced on the most recent frame, drained by FX systems.
    pub pending_events: Vec<ProjectileTriggerEvent>,
    /// Impact (`Collide` or `Timeout`) events queued for UI/combat-text consumers.
    pub recent_impacts: Vec<ProjectileTriggerEvent>,
    /// The same events, kept for the appearance script runner.
    pub script_events: Vec<ProjectileTriggerEvent>,
}

impl ProjectileOracle {
    /// Allocates a new transaction ID and registers a projectile in flight.
    #[allow(clippy::too_many_arguments)]
    pub fn register(
        &mut self,
        caster: EntityId,
        target: Option<EntityId>,
        ability: AbilityId,
        projectile_name: impl Into<String>,
        start_pos: Vec3,
        target_pos: Vec3,
        speed_m: f32,
        near_distance_m: f32,
        timeout_secs: f32,
    ) -> ProjectileTransactionId {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let tx_id = ProjectileTransactionId(self.next_id);
        self.active.insert(
            tx_id,
            TrackedProjectile {
                tx_id,
                caster,
                target,
                ability,
                projectile_name: projectile_name.into(),
                position: start_pos,
                target_pos,
                speed_m: if speed_m.is_finite() && speed_m > 0.0 {
                    speed_m
                } else {
                    0.01
                },
                near_distance_m: near_distance_m.max(0.0),
                age: 0.0,
                timeout_secs: if timeout_secs.is_finite() && timeout_secs > 0.0 {
                    timeout_secs
                } else {
                    5.0
                },
                near_fired: false,
                track_target: true,
                free: None,
            },
        );
        tx_id
    }

    /// Registers an effect projectile launched the client's way. Its
    /// destination is set each frame by its carrier (the destination bone).
    #[allow(clippy::too_many_arguments)]
    pub fn launch(
        &mut self,
        caster: EntityId,
        target: Option<EntityId>,
        ability: AbilityId,
        projectile_name: impl Into<String>,
        start_pos: Vec3,
        target_pos: Vec3,
        speed_m: f32,
        near_distance_m: f32,
        timeout_secs: f32,
    ) -> ProjectileTransactionId {
        let tx = self.register(
            caster,
            target,
            ability,
            projectile_name,
            start_pos,
            target_pos,
            speed_m,
            near_distance_m,
            timeout_secs,
        );
        if let Some(p) = self.active.get_mut(&tx) {
            p.track_target = false;
        }
        tx
    }

    /// Registers a projectile obeying client flight rules: non-constant-time
    /// flights clamp travel distance to `speed * 5.0` (max `5.0 s`), while
    /// constant-time flights expire at `time + 1.0 s`.
    #[allow(clippy::too_many_arguments)]
    pub fn register_client_projectile(
        &mut self,
        caster: EntityId,
        target: Option<EntityId>,
        ability: AbilityId,
        projectile_name: impl Into<String>,
        start_pos: Vec3,
        target_pos: Vec3,
        speed_m: f32,
        constant_time: Option<f32>,
        near_distance_m: f32,
    ) -> ProjectileTransactionId {
        let delta = target_pos - start_pos;
        let dist = delta.length();
        let (clamped_start, eff_speed, timeout_secs) =
            if let Some(t) = constant_time.filter(|t| t.is_finite() && *t > 0.0) {
                ((start_pos), (dist / t).max(0.01), t + 1.0)
            } else {
                let s = if speed_m.is_finite() && speed_m > 0.0 {
                    speed_m
                } else {
                    0.01
                };
                let max_dist = s * 5.0;
                let s_pos = if dist > max_dist && dist > 1e-4 {
                    target_pos - (delta / dist) * max_dist
                } else {
                    start_pos
                };
                (s_pos, s, 5.0)
            };
        self.register(
            caster,
            target,
            ability,
            projectile_name,
            clamped_start,
            target_pos,
            eff_speed,
            near_distance_m,
            timeout_secs,
        )
    }

    /// Marks a projectile as a shot without a target. Its arrival is no hit on
    /// a body, so it never reaches [`Self::recent_impacts`] and lets go of no
    /// held hit. Its other events carry the mark.
    pub fn mark_free(&mut self, tx_id: ProjectileTransactionId, shot: FreeShot) {
        if let Some(p) = self.active.get_mut(&tx_id) {
            p.free = Some(shot);
            p.target = None;
        }
    }

    /// Moves a launched projectile's destination.
    pub fn set_destination(&mut self, tx_id: ProjectileTransactionId, pos: Vec3) {
        if let Some(p) = self.active.get_mut(&tx_id) {
            p.target_pos = pos;
        }
    }

    /// A live projectile's position and destination.
    pub fn flight(&self, tx_id: ProjectileTransactionId) -> Option<(Vec3, Vec3)> {
        self.active.get(&tx_id).map(|p| (p.position, p.target_pos))
    }

    /// Reassigns a live projectile to a new target entity and destination point.
    pub fn reassign(
        &mut self,
        tx_id: ProjectileTransactionId,
        new_target: Option<EntityId>,
        new_target_pos: Vec3,
    ) -> bool {
        if let Some(proj) = self.active.get_mut(&tx_id) {
            proj.target = new_target;
            proj.target_pos = new_target_pos;
            true
        } else {
            false
        }
    }

    /// Removes a projectile from the oracle without emitting further events.
    pub fn unregister(&mut self, tx_id: ProjectileTransactionId) -> bool {
        self.active.remove(&tx_id).is_some()
    }

    /// Every projectile in flight.
    pub fn in_flight(&self) -> impl Iterator<Item = &TrackedProjectile> {
        self.active.values()
    }

    /// Returns the number of currently tracked projectiles.
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    /// Returns true if a tracked projectile is currently in flight for `(caster, target, ability)`.
    pub fn has_active_for(&self, caster: EntityId, target: EntityId, ability: AbilityId) -> bool {
        self.active
            .values()
            .any(|p| p.caster == caster && p.ability == ability && p.target == Some(target))
    }

    /// Advances every tracked projectile by `dt` seconds, updating destination
    /// positions from `lookup_target` and pushing triggered lifecycle events
    /// into [`Self::pending_events`].
    pub fn step<F>(&mut self, dt: f32, mut lookup_target: F)
    where
        F: FnMut(EntityId) -> Option<Vec3>,
    {
        if self.active.is_empty() || dt <= 0.0 {
            return;
        }
        let mut finished = Vec::new();
        for (&tx_id, proj) in &mut self.active {
            proj.age += dt;
            if proj.track_target
                && let Some(tid) = proj.target
                && let Some(live_pos) = lookup_target(tid)
            {
                proj.target_pos = live_pos;
            }

            let delta = proj.target_pos - proj.position;
            let dist = delta.length();
            let step_dist = proj.speed_m * dt;

            if !proj.near_fired
                && proj.near_distance_m > 0.0
                && dist <= proj.near_distance_m + step_dist
            {
                proj.near_fired = true;
                self.pending_events.push(ProjectileTriggerEvent {
                    tx_id,
                    kind: ProjectileTriggerKind::Near,
                    caster: proj.caster,
                    target: proj.target,
                    ability: proj.ability,
                    projectile_name: proj.projectile_name.clone(),
                    position: proj.position,
                    came_from: proj.position,
                    free: proj.free,
                });
            }

            if dist <= step_dist.max(0.15) {
                let came_from = std::mem::replace(&mut proj.position, proj.target_pos);
                let ev = ProjectileTriggerEvent {
                    tx_id,
                    kind: ProjectileTriggerKind::Collide,
                    caster: proj.caster,
                    target: proj.target,
                    ability: proj.ability,
                    projectile_name: proj.projectile_name.clone(),
                    position: proj.target_pos,
                    came_from,
                    free: proj.free,
                };
                self.pending_events.push(ev.clone());
                if ev.free.is_none() {
                    self.recent_impacts.push(ev);
                }
                finished.push(tx_id);
            } else if proj.age >= proj.timeout_secs {
                let ev = ProjectileTriggerEvent {
                    tx_id,
                    kind: ProjectileTriggerKind::Timeout,
                    caster: proj.caster,
                    target: proj.target,
                    ability: proj.ability,
                    projectile_name: proj.projectile_name.clone(),
                    position: proj.position,
                    came_from: proj.position,
                    free: proj.free,
                };
                self.pending_events.push(ev.clone());
                if ev.free.is_none() {
                    self.recent_impacts.push(ev);
                }
                finished.push(tx_id);
            } else {
                proj.position += delta / dist * step_dist;
            }
        }

        for tx_id in finished {
            self.active.remove(&tx_id);
        }
    }

    /// Drains all lifecycle events produced since the last call.
    pub fn drain_events(&mut self) -> Vec<ProjectileTriggerEvent> {
        self.script_events
            .extend(self.pending_events.iter().cloned());
        std::mem::take(&mut self.pending_events)
    }

    /// Drains the events the appearance script runner has not seen yet.
    pub fn drain_script_events(&mut self) -> Vec<ProjectileTriggerEvent> {
        std::mem::take(&mut self.script_events)
    }

    /// Drains all projectile impact (`Collide` / `Timeout`) events for UI consumers.
    pub fn drain_impacts(&mut self) -> Vec<ProjectileTriggerEvent> {
        std::mem::take(&mut self.recent_impacts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projectile_fires_near_then_collide() {
        let mut oracle = ProjectileOracle::default();
        let tx = oracle.register(
            EntityId(1),
            Some(EntityId(2)),
            AbilityId(42),
            "blaster_bolt",
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 10.0),
            20.0, // 20 m/s -> 0.5 s flight
            3.0,  // NearDistance = 3 m
            5.0,
        );
        assert_eq!(oracle.active_count(), 1);

        // Advance 0.30 s -> 6 m travelled (4 m remaining > 3 m near).
        oracle.step(0.30, |_| None);
        assert!(oracle.drain_events().is_empty());

        // Advance 0.10 s -> 8 m travelled (2 m remaining <= 3 m near).
        oracle.step(0.10, |_| None);
        let evs = oracle.drain_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, ProjectileTriggerKind::Near);
        assert_eq!(evs[0].tx_id, tx);

        // Advance 0.15 s -> arrives and collides.
        oracle.step(0.15, |_| None);
        let evs = oracle.drain_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, ProjectileTriggerKind::Collide);
        assert_eq!(oracle.active_count(), 0);
    }

    #[test]
    fn a_shot_without_a_target_arrives_but_is_no_hit() {
        let mut oracle = ProjectileOracle::default();
        let end = Vec3::new(0.0, 8.0, 6.0);
        let shot = FreeShot {
            point: end,
            surface: true,
        };
        let tx = oracle.register(
            EntityId(1),
            Some(EntityId(2)),
            AbilityId(42),
            "blaster_bolt",
            Vec3::ZERO,
            end,
            40.0,
            0.0,
            5.0,
        );
        oracle.mark_free(tx, shot);
        // The old target moves, and the shot does not follow it.
        let old_target = |_| Some(Vec3::new(50.0, 0.0, 0.0));
        oracle.step(0.2, old_target);
        oracle.step(0.2, old_target);
        let evs = oracle.drain_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, ProjectileTriggerKind::Collide);
        assert_eq!(evs[0].target, None);
        assert_eq!(evs[0].free, Some(shot));
        assert!(evs[0].position.distance(end) < 1e-4);
        assert!(evs[0].came_from.distance(end) > 1.0);
        assert!(oracle.drain_impacts().is_empty(), "no body was hit");
        assert_eq!(oracle.active_count(), 0);
    }

    #[test]
    fn projectile_fires_timeout_and_supports_reassign() {
        let mut oracle = ProjectileOracle::default();
        let tx = oracle.register(
            EntityId(1),
            Some(EntityId(2)),
            AbilityId(99),
            "missile",
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 500.0),
            10.0,
            0.0,
            0.5,
        );
        assert!(oracle.reassign(tx, Some(EntityId(3)), Vec3::new(0.0, 0.0, 600.0)));
        oracle.step(0.6, |_| None);
        let evs = oracle.drain_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, ProjectileTriggerKind::Timeout);
        assert_eq!(evs[0].target, Some(EntityId(3)));
        assert_eq!(oracle.active_count(), 0);
    }

    #[test]
    fn client_projectile_rules_preserve_bounds_and_enforce_5s_and_t_plus_1s() {
        let mut oracle = ProjectileOracle::default();
        // Raw speed (< 1.0) and raw timeout (> 15.0 or < 0.1) are not clamped by register().
        let tx_raw = oracle.register(
            EntityId(1),
            None,
            AbilityId(1),
            "slow",
            Vec3::ZERO,
            Vec3::new(100.0, 0.0, 0.0),
            0.25,
            0.0,
            25.0,
        );
        let p_raw = oracle.active.get(&tx_raw).unwrap();
        assert!((p_raw.speed_m - 0.25).abs() < 1e-5);
        assert!((p_raw.timeout_secs - 25.0).abs() < 1e-5);

        // Non-constant-time clamps start within speed * 5.0 and caps timeout at 5.0 s.
        let tx_nct = oracle.register_client_projectile(
            EntityId(1),
            None,
            AbilityId(2),
            "bolt",
            Vec3::ZERO,
            Vec3::new(500.0, 0.0, 0.0),
            40.0,
            None,
            0.0,
        );
        let p_nct = oracle.active.get(&tx_nct).unwrap();
        assert!((p_nct.position.x - 300.0).abs() < 1e-3);
        assert!((p_nct.timeout_secs - 5.0).abs() < 1e-5);

        // Constant-time expires at time + 1.0 s.
        let tx_ct = oracle.register_client_projectile(
            EntityId(1),
            None,
            AbilityId(3),
            "arc",
            Vec3::ZERO,
            Vec3::new(20.0, 0.0, 0.0),
            10.0,
            Some(1.5),
            0.0,
        );
        let p_ct = oracle.active.get(&tx_ct).unwrap();
        assert!((p_ct.timeout_secs - 2.5).abs() < 1e-5);
    }
}
