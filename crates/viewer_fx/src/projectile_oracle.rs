//! Every combat projectile in flight.
//!
//! An ability's scripts launch projectiles and listen for three events of
//! their flight: the projectile comes near (`Near`), it arrives (`Collide`), or
//! it ends without arriving (`Timeout`). This module moves the projectiles and
//! raises those events.
//!
//! A homing projectile aims at its target again in every frame. SWTOR never
//! tests one against walls. OpenHero does, when the line to the target was
//! clear at the launch: a wall that the projectile meets on its way then stops
//! it. When something was in the way already, because the shooter sees over an
//! object that the muzzle does not clear, the projectile ignores walls. A
//! projectile that flies to a fixed point always stops at a wall. None flies
//! farther than [`FARTHEST`] from its start.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use swtor_combat_data::appearance_script::EffResult;
use viewer::collision::Collision;
use viewer::state::{FreeShot, bevy_to_area};
use viewer_bodies::fx::Blow;
use viewer_bodies::held_hits::Arrival;

/// How far from its start a projectile flies at most, in metres.
pub const FARTHEST: f32 = 100.0;

/// A homing projectile arrives when it is this close to its target, in metres.
const ARRIVES: f32 = 1.0;

/// A projectile that flies to a fixed point arrives this close to it, in
/// metres. OpenHero's own bound.
const AT_POINT: f32 = 0.15;

/// How long the oracle remembers that a shot has ended, in seconds. The bolt
/// and the trail of one shot end within this time of each other.
const SHOT_KEPT: f32 = 10.0;

/// The most shots at surfaces that wait for their marks.
const MOST_STRUCK: usize = 32;

/// Unique identifier for a tracked combat projectile transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectileTransactionId(pub u64);

/// Lifecycle trigger emitted when a tracked projectile reaches a milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectileTriggerKind {
    /// The time left to the end of the flight fell below the authored one.
    Near,
    /// The projectile reached a body or a surface.
    Collide,
    /// The projectile ended without reaching anything.
    Timeout,
}

/// Where a projectile is when it raises an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlightEnd {
    /// It still flies.
    Flying,
    /// It reached the body it was aimed at.
    Body,
    /// It reached the place on the ground that it was sent to.
    Place,
    /// It stopped at a wall, at the ground or at another surface.
    Wall,
    /// It ended in the air.
    Air,
}

/// What a projectile was launched for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shot {
    /// The appearance whose script launched it. `None` for a plain bolt that
    /// the body fired without a script.
    pub run: Option<u64>,
    /// The projectiles that one step launches for one blow share this number,
    /// such as a bolt and its trail. They count as one shot. 0 for a
    /// projectile that is a shot of its own.
    pub number: u64,
    /// The blow it was launched for, when that was known at the launch.
    pub blow: Option<Blow>,
    /// Whether a script of the use launched it. The blow is then only the one
    /// the script knew last, and the projectile brings whichever is next.
    pub on_use: bool,
    /// The result it was launched with, when that was known at the launch.
    pub result: Option<EffResult>,
    /// The name of its hue, when it has one.
    pub hue: Option<String>,
    /// The target sends it back to the shooter. It brings no blow.
    pub returning: bool,
    /// The shooter does not see the target. The scripts then see a miss when
    /// this projectile raises an event.
    pub blind: bool,
}

impl Shot {
    /// The blow that this projectile brings, when it is known.
    pub fn brings(&self) -> Option<Blow> {
        self.blow.filter(|_| !self.on_use)
    }
}

/// How a projectile finds its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlightPath {
    /// It aims at its target again in every frame. `stops` says whether walls
    /// stop it, and `None` that its first step has yet to find out.
    Homing { stops: Option<bool> },
    /// It flies to a fixed point. `end` is what it reaches there.
    Fixed { end: FlightEnd },
}

/// Event delivered to the FX graph when a projectile milestone fires.
#[derive(Debug, Clone)]
pub struct ProjectileTriggerEvent {
    pub tx_id: ProjectileTransactionId,
    pub kind: ProjectileTriggerKind,
    pub end: FlightEnd,
    pub caster: EntityId,
    pub target: Option<EntityId>,
    pub ability: AbilityId,
    pub projectile_name: String,
    pub position: Vec3,
    /// Where the projectile was just before `position`.
    pub came_from: Vec3,
    /// The way it flew, one metre long. Zero when it did not move.
    pub direction: Vec3,
    /// How long it flew, in seconds.
    pub age: f32,
    /// What it was launched for: the run, the blow, the result and the hue.
    pub shot: Shot,
    /// Whether this is the first projectile of its shot to end. The trail that
    /// ends after its bolt is not. Always false for [`ProjectileTriggerKind::Near`].
    pub first: bool,
    /// Set for a shot without a target (see [`ProjectileOracle::mark_free`]).
    pub free: Option<FreeShot>,
}

impl ProjectileTriggerEvent {
    /// The landing that this projectile's end brings, at app time `now`.
    pub fn arrival(&self, now: f32) -> Arrival {
        Arrival {
            caster: self.caster,
            ability: self.ability,
            target: self.target,
            blow: self.shot.brings(),
            left_at: now - self.age,
        }
    }
}

/// Active projectile flight state stored inside [`ProjectileOracle`].
#[derive(Debug, Clone)]
pub struct TrackedProjectile {
    pub tx_id: ProjectileTransactionId,
    pub caster: EntityId,
    pub target: Option<EntityId>,
    pub ability: AbilityId,
    pub projectile_name: String,
    /// Where it left from.
    pub start: Vec3,
    pub position: Vec3,
    pub target_pos: Vec3,
    pub speed_m: f32,
    /// The age at which it arrives, for a projectile with a constant flight
    /// time. Its speed then follows from the time that is left.
    pub arrive_at: Option<f32>,
    /// The near event fires when less than this time is left, in seconds.
    pub near_secs: f32,
    pub age: f32,
    pub timeout_secs: f32,
    pub near_fired: bool,
    pub path: FlightPath,
    pub direction: Vec3,
    /// Whether the oracle's own target lookup moves the destination. A
    /// launched effect projectile sets its destination itself (see
    /// [`ProjectileOracle::set_destination`]).
    pub track_target: bool,
    pub shot: Shot,
    /// Set for a shot without a target (see [`ProjectileOracle::mark_free`]).
    pub free: Option<FreeShot>,
}

impl TrackedProjectile {
    fn event(&self, kind: ProjectileTriggerKind, end: FlightEnd) -> ProjectileTriggerEvent {
        ProjectileTriggerEvent {
            tx_id: self.tx_id,
            kind,
            end,
            caster: self.caster,
            target: self.target,
            ability: self.ability,
            projectile_name: self.projectile_name.clone(),
            position: self.position,
            came_from: self.position,
            direction: self.direction,
            age: self.age,
            shot: self.shot.clone(),
            first: false,
            free: self.free,
        }
    }

    /// Whether it brings a landing of `caster`'s `ability` to one of `targets`.
    /// `blow` is the landing's own number, when it has one.
    pub fn brings(
        &self,
        caster: EntityId,
        ability: AbilityId,
        targets: &[EntityId],
        blow: Option<Blow>,
    ) -> bool {
        self.caster == caster
            && self.ability == ability
            && self.free.is_none()
            && !self.shot.returning
            && self.target.is_none_or(|t| targets.contains(&t))
            && match (self.shot.brings(), blow) {
                (Some(own), Some(blow)) => own.event == blow.event,
                _ => true,
            }
    }
}

/// Central registry tracking active combat projectiles by transaction ID.
#[derive(Resource, Default, Debug)]
pub struct ProjectileOracle {
    next_id: u64,
    active: HashMap<ProjectileTransactionId, TrackedProjectile>,
    /// The time the oracle has run, in seconds.
    clock: f32,
    /// The shots that have ended, and when.
    ended: HashMap<u64, f32>,
    /// Events produced on the most recent frame, drained by FX systems.
    pub pending_events: Vec<ProjectileTriggerEvent>,
    /// The end of each shot at a target, once per shot, for what waits on it.
    pub recent_impacts: Vec<ProjectileTriggerEvent>,
    /// The shots that stopped at a surface, once per shot, for the marks they
    /// burn.
    pub struck: Vec<ProjectileTriggerEvent>,
    /// The same events, kept for the appearance script runner.
    pub script_events: Vec<ProjectileTriggerEvent>,
}

impl ProjectileOracle {
    /// Allocates a new transaction ID and registers a projectile in flight. It
    /// homes in on the body of `target`.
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
        near_secs: f32,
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
                start: start_pos,
                position: start_pos,
                target_pos,
                speed_m: if speed_m.is_finite() && speed_m > 0.0 {
                    speed_m
                } else {
                    0.01
                },
                arrive_at: None,
                near_secs: near_secs.max(0.0),
                age: 0.0,
                timeout_secs: if timeout_secs.is_finite() && timeout_secs > 0.0 {
                    timeout_secs
                } else {
                    5.0
                },
                near_fired: false,
                path: FlightPath::Homing { stops: None },
                direction: (target_pos - start_pos).normalize_or_zero(),
                track_target: true,
                shot: Shot::default(),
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
        arrive_at: Option<f32>,
        near_secs: f32,
        timeout_secs: f32,
        path: FlightPath,
        shot: Shot,
    ) -> ProjectileTransactionId {
        let tx = self.register(
            caster,
            target,
            ability,
            projectile_name,
            start_pos,
            target_pos,
            speed_m,
            near_secs,
            timeout_secs,
        );
        if let Some(p) = self.active.get_mut(&tx) {
            p.track_target = false;
            p.arrive_at = arrive_at;
            p.path = path;
            p.shot = shot;
        }
        tx
    }

    /// Marks a projectile as a shot without a target. It flies to a fixed
    /// point. Its arrival is no hit on a body, so it never reaches
    /// [`Self::recent_impacts`] and lets go of no held hit. Its other events
    /// carry the mark.
    pub fn mark_free(&mut self, tx_id: ProjectileTransactionId, shot: FreeShot) {
        if let Some(p) = self.active.get_mut(&tx_id) {
            p.free = Some(shot);
            p.target = None;
            p.path = FlightPath::Fixed {
                end: if shot.surface {
                    FlightEnd::Wall
                } else {
                    FlightEnd::Air
                },
            };
        }
    }

    /// Gives a projectile the name of its hue.
    pub fn mark_hue(&mut self, tx_id: ProjectileTransactionId, hue: Option<String>) {
        if let Some(p) = self.active.get_mut(&tx_id) {
            p.shot.hue = hue;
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

    /// Drops every launched projectile whose carrier is gone, without an event.
    /// `carried` are the ones that still have one.
    pub fn keep_carried(&mut self, carried: &HashSet<ProjectileTransactionId>) {
        self.active
            .retain(|tx, p| p.track_target || carried.contains(tx));
    }

    /// Every projectile in flight.
    pub fn in_flight(&self) -> impl Iterator<Item = &TrackedProjectile> {
        self.active.values()
    }

    /// The appearances whose scripts have a projectile in flight.
    pub fn flying_runs(&self) -> HashSet<u64> {
        self.active.values().filter_map(|p| p.shot.run).collect()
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

    /// Advances every tracked projectile by `dt` seconds. `lookup_target` gives
    /// the place of a body for the projectiles that no carrier steers. `wall`
    /// gives the first place where something solid lies between two points. It
    /// is asked for the whole line once, and then for each frame's own part.
    pub fn step(
        &mut self,
        dt: f32,
        mut lookup_target: impl FnMut(EntityId) -> Option<Vec3>,
        mut wall: impl FnMut(Vec3, Vec3) -> Option<Vec3>,
    ) {
        if dt <= 0.0 {
            return;
        }
        self.clock += dt;
        let clock = self.clock;
        self.ended.retain(|_, at| clock - *at <= SHOT_KEPT);
        let mut ends: Vec<ProjectileTriggerEvent> = Vec::new();
        for proj in self.active.values_mut() {
            let left = proj.arrive_at.map(|at| (at - proj.age).max(dt));
            proj.age += dt;
            if proj.track_target
                && matches!(proj.path, FlightPath::Homing { .. })
                && let Some(live) = proj.target.and_then(&mut lookup_target)
            {
                proj.target_pos = live;
            }
            let delta = proj.target_pos - proj.position;
            let dist = delta.length();
            if let Some(left) = left {
                proj.speed_m = (dist / left).max(0.01);
            }
            if dist > 1e-4 {
                proj.direction = delta / dist;
            }
            let (stops, reach) = match &mut proj.path {
                FlightPath::Homing { stops } => {
                    let stops = *stops
                        .get_or_insert_with(|| wall(proj.position, proj.target_pos).is_none());
                    (stops, ARRIVES)
                }
                FlightPath::Fixed { .. } => (true, AT_POINT),
            };
            let came_from = proj.position;
            let step = proj.speed_m * dt;
            let arrives = dist <= step.max(reach);
            let mut next = if arrives {
                proj.target_pos
            } else {
                came_from + proj.direction * step
            };
            // A target can run away from a projectile for a long time.
            let too_far = next.distance(proj.start) >= FARTHEST;
            if too_far {
                next = proj.start + (next - proj.start).normalize_or_zero() * FARTHEST;
            }
            let end = if let Some(at) = stops.then(|| wall(came_from, next)).flatten() {
                next = at;
                Some(match proj.path {
                    // The ground it is sent to is a surface too.
                    FlightPath::Fixed { end } if at.distance(proj.target_pos) < ARRIVES => {
                        if end == FlightEnd::Air {
                            FlightEnd::Wall
                        } else {
                            end
                        }
                    }
                    _ => FlightEnd::Wall,
                })
            } else if too_far {
                Some(FlightEnd::Air)
            } else if arrives {
                Some(match proj.path {
                    FlightPath::Homing { .. } => FlightEnd::Body,
                    FlightPath::Fixed { end } => end,
                })
            } else if proj.age >= proj.timeout_secs {
                next = came_from;
                Some(FlightEnd::Air)
            } else {
                None
            };
            proj.position = next;
            let kind = match end {
                None => ProjectileTriggerKind::Near,
                Some(FlightEnd::Air) => ProjectileTriggerKind::Timeout,
                Some(_) => ProjectileTriggerKind::Collide,
            };
            // A projectile that arrives has come near first.
            let time_left = proj.target_pos.distance(next) / proj.speed_m;
            if !proj.near_fired
                && proj.near_secs > 0.0
                && match kind {
                    ProjectileTriggerKind::Near => time_left < proj.near_secs,
                    kind => kind == ProjectileTriggerKind::Collide,
                }
            {
                proj.near_fired = true;
                let near = proj.event(ProjectileTriggerKind::Near, FlightEnd::Flying);
                self.pending_events.push(near);
            }
            if let Some(end) = end {
                ends.push(ProjectileTriggerEvent {
                    came_from,
                    ..proj.event(kind, end)
                });
            }
        }
        // The map has no order, and the blows of a volley go in theirs.
        ends.sort_by_key(|ev| ev.tx_id.0);
        for mut ev in ends {
            self.active.remove(&ev.tx_id);
            ev.first = ev.shot.number == 0 || self.ended.insert(ev.shot.number, clock).is_none();
            self.pending_events.push(ev.clone());
            if ev.end == FlightEnd::Wall && ev.first && self.struck.len() < MOST_STRUCK {
                self.struck.push(ev.clone());
            }
            if ev.free.is_none() && ev.first && !ev.shot.returning {
                self.recent_impacts.push(ev);
            }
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

    /// Drains the ends of the shots at a target: each shot once, whatever it
    /// reached.
    pub fn drain_impacts(&mut self) -> Vec<ProjectileTriggerEvent> {
        std::mem::take(&mut self.recent_impacts)
    }
}

/// The first place where a wall, an object or the ground lies between two
/// points. What the camera passes through, such as a fence, does not count.
pub fn first_wall(area: &Collision, from: Vec3, to: Vec3) -> Option<Vec3> {
    // The pieces are short, because the test looks at the ground only in the
    // middle of a piece, and not at all when an end is half a metre under it.
    const PIECE: f32 = 0.3;
    let length = from.distance(to);
    if area.is_empty() || !length.is_finite() || length < 1e-4 {
        return None;
    }
    let way = (to - from) / length;
    let blocked = |a: Vec3, b: Vec3| area.segment_blocked(bevy_to_area(a), bevy_to_area(b));
    let pieces = (length / PIECE).ceil().max(1.0) as usize;
    for i in 0..pieces {
        let a = from + way * (i as f32 * PIECE);
        let b = from + way * ((i + 1) as f32 * PIECE).min(length);
        if !blocked(a, b) {
            continue;
        }
        // Halve the piece until the place is known to about 5 mm.
        let (mut clear, mut hit) = (a, b);
        for _ in 0..6 {
            let mid = clear.midpoint(hit);
            if blocked(a, mid) {
                hit = mid;
            } else {
                clear = mid;
            }
        }
        return Some(hit);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUNNER: EntityId = EntityId(1);
    const FOE: EntityId = EntityId(2);
    const DT: f32 = 0.02;

    /// Two triangles across the way at `z`, 40 m wide and as high.
    fn wall_at(z: f32) -> Collision {
        use viewer::collision::Triangle;
        let p = |x: f32, y: f32| bevy_to_area(Vec3::new(x, y, z));
        Collision::from_triangles([
            Triangle::new(p(-20.0, -20.0), p(20.0, -20.0), p(20.0, 20.0)),
            Triangle::new(p(-20.0, -20.0), p(20.0, 20.0), p(-20.0, 20.0)),
        ])
    }

    fn launch(
        oracle: &mut ProjectileOracle,
        to: Vec3,
        path: FlightPath,
        shot: Shot,
    ) -> ProjectileTransactionId {
        oracle.launch(
            GUNNER,
            Some(FOE),
            AbilityId(42),
            "bolt",
            Vec3::ZERO,
            to,
            40.0,
            None,
            0.05,
            5.0,
            path,
            shot,
        )
    }

    const HOMING: FlightPath = FlightPath::Homing { stops: None };

    /// Steps until nothing flies any more, and gives the events.
    fn fly(oracle: &mut ProjectileOracle, area: &Collision) -> Vec<ProjectileTriggerEvent> {
        let mut out = Vec::new();
        for _ in 0..400 {
            oracle.step(DT, |_| None, |a, b| first_wall(area, a, b));
            out.extend(oracle.drain_events());
        }
        assert_eq!(oracle.active_count(), 0);
        out
    }

    #[test]
    fn near_fires_by_the_time_left_and_then_the_projectile_collides() {
        let mut oracle = ProjectileOracle::default();
        let tx = oracle.register(
            GUNNER,
            Some(FOE),
            AbilityId(42),
            "blaster_bolt",
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 10.0),
            20.0,
            0.15,
            5.0,
        );
        // After 0.3 s it has 4 m to go, which is 0.2 s.
        oracle.step(0.30, |_| None, |_, _| None);
        assert!(oracle.drain_events().is_empty());
        // After 0.4 s it has 2 m to go, which is 0.1 s.
        oracle.step(0.10, |_| None, |_, _| None);
        let evs = oracle.drain_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, ProjectileTriggerKind::Near);
        assert_eq!(evs[0].end, FlightEnd::Flying);
        assert_eq!(evs[0].tx_id, tx);
        oracle.step(0.15, |_| None, |_, _| None);
        let evs = oracle.drain_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, ProjectileTriggerKind::Collide);
        assert_eq!(evs[0].end, FlightEnd::Body);
        assert!(evs[0].direction.distance(Vec3::Z) < 1e-4);
        assert_eq!(oracle.active_count(), 0);
    }

    #[test]
    fn a_projectile_that_arrives_at_once_still_comes_near_first() {
        let mut oracle = ProjectileOracle::default();
        launch(&mut oracle, Vec3::Z * 0.5, HOMING, Shot::default());
        let kinds: Vec<_> = fly(&mut oracle, &Collision::default())
            .iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(
            kinds,
            [ProjectileTriggerKind::Near, ProjectileTriggerKind::Collide]
        );
    }

    #[test]
    fn a_wall_stops_a_homing_projectile_whose_line_was_clear() {
        let mut oracle = ProjectileOracle::default();
        let tx = launch(&mut oracle, Vec3::X * 20.0, HOMING, Shot::default());
        let area = wall_at(5.0);
        let wall = |a, b| first_wall(&area, a, b);
        oracle.step(DT, |_| None, wall);
        // The target runs behind the wall.
        oracle.set_destination(tx, Vec3::new(0.0, 0.0, 20.0));
        let ends = fly(&mut oracle, &area);
        let end = ends.last().unwrap();
        assert_eq!(end.kind, ProjectileTriggerKind::Collide);
        assert_eq!(end.end, FlightEnd::Wall);
        assert!((end.position.z - 5.0).abs() < 0.02, "{}", end.position);
        // Its blow is still brought.
        assert_eq!(oracle.drain_impacts().len(), 1);
    }

    #[test]
    fn a_line_blocked_at_the_launch_lets_the_projectile_through() {
        let mut oracle = ProjectileOracle::default();
        launch(&mut oracle, Vec3::Z * 20.0, HOMING, Shot::default());
        let ends = fly(&mut oracle, &wall_at(5.0));
        assert_eq!(ends.last().unwrap().end, FlightEnd::Body);
    }

    #[test]
    fn a_fixed_flight_always_stops_at_a_wall() {
        for at_point in [FlightEnd::Air, FlightEnd::Wall, FlightEnd::Place] {
            let mut oracle = ProjectileOracle::default();
            let path = FlightPath::Fixed { end: at_point };
            launch(&mut oracle, Vec3::Z * 20.0, path, Shot::default());
            let ends = fly(&mut oracle, &wall_at(5.0));
            let end = ends.last().unwrap();
            assert_eq!(end.end, FlightEnd::Wall);
            assert!((end.position.z - 5.0).abs() < 0.02);
            // Without the wall, the end itself decides.
            launch(&mut oracle, Vec3::Z * 20.0, path, Shot::default());
            let ends = fly(&mut oracle, &Collision::default());
            let end = ends.last().unwrap();
            assert_eq!(end.end, at_point);
            assert_eq!(
                end.kind == ProjectileTriggerKind::Timeout,
                at_point == FlightEnd::Air
            );
        }
    }

    #[test]
    fn no_projectile_flies_farther_than_the_limit() {
        let fixed = FlightPath::Fixed {
            end: FlightEnd::Wall,
        };
        for path in [HOMING, fixed] {
            let mut oracle = ProjectileOracle::default();
            launch(&mut oracle, Vec3::Z * 150.0, path, Shot::default());
            let ends = fly(&mut oracle, &Collision::default());
            let end = ends.last().unwrap();
            assert_eq!(end.kind, ProjectileTriggerKind::Timeout);
            assert_eq!(end.end, FlightEnd::Air);
            assert!((end.position.z - FARTHEST).abs() < 1e-3);
        }
    }

    #[test]
    fn a_bolt_and_its_trail_are_one_arrival_and_a_returned_bolt_is_none() {
        let mut oracle = ProjectileOracle::default();
        let shot = |number, returning| Shot {
            number,
            returning,
            ..default()
        };
        for shot in [
            shot(7, false),
            shot(7, false),
            shot(8, false),
            shot(9, true),
        ] {
            launch(&mut oracle, Vec3::Z * 10.0, HOMING, shot);
        }
        let ends = fly(&mut oracle, &Collision::default());
        let collides = |e: &&ProjectileTriggerEvent| e.kind == ProjectileTriggerKind::Collide;
        assert_eq!(ends.iter().filter(collides).count(), 4);
        let numbers: Vec<u64> = oracle
            .drain_impacts()
            .iter()
            .map(|e| e.shot.number)
            .collect();
        assert_eq!(numbers, [7, 8]);
    }

    #[test]
    fn a_projectile_without_its_carrier_never_lands() {
        let mut oracle = ProjectileOracle::default();
        let gone = launch(&mut oracle, Vec3::Z * 10.0, HOMING, Shot::default());
        let kept = launch(&mut oracle, Vec3::Z * 10.0, HOMING, Shot::default());
        oracle.keep_carried(&HashSet::from([kept]));
        let ends = fly(&mut oracle, &Collision::default());
        assert!(ends.iter().all(|e| e.tx_id != gone));
        assert_eq!(oracle.drain_impacts().len(), 1);
    }

    #[test]
    fn a_constant_time_flight_arrives_on_time_at_a_target_that_moves() {
        let mut oracle = ProjectileOracle::default();
        let tx = oracle.launch(
            GUNNER,
            Some(FOE),
            AbilityId(3),
            "arc",
            Vec3::ZERO,
            Vec3::Z * 20.0,
            10.0,
            Some(1.0),
            0.0,
            2.0,
            HOMING,
            Shot::default(),
        );
        for _ in 0..25 {
            oracle.step(DT, |_| None, |_, _| None);
        }
        oracle.set_destination(tx, Vec3::Z * 40.0);
        let ends = fly(&mut oracle, &Collision::default());
        assert_eq!(ends[0].end, FlightEnd::Body);
        assert!((0.9..=1.05).contains(&ends[0].age), "{}", ends[0].age);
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
            GUNNER,
            Some(FOE),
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
        oracle.step(0.2, old_target, |_, _| None);
        oracle.step(0.2, old_target, |_, _| None);
        let evs = oracle.drain_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, ProjectileTriggerKind::Collide);
        assert_eq!(evs[0].end, FlightEnd::Wall);
        assert_eq!(evs[0].target, None);
        assert_eq!(evs[0].free, Some(shot));
        assert!(evs[0].position.distance(end) < 1e-4);
        assert!(evs[0].came_from.distance(end) > 1.0);
        assert!(oracle.drain_impacts().is_empty(), "no body was hit");
        assert_eq!(oracle.active_count(), 0);
    }

    #[test]
    fn a_projectile_that_is_too_slow_times_out() {
        let mut oracle = ProjectileOracle::default();
        oracle.register(
            GUNNER,
            Some(FOE),
            AbilityId(99),
            "missile",
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 50.0),
            10.0,
            0.1,
            0.5,
        );
        oracle.step(0.6, |_| None, |_, _| None);
        let evs = oracle.drain_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, ProjectileTriggerKind::Timeout);
        assert_eq!(evs[0].end, FlightEnd::Air);
        assert_eq!(oracle.active_count(), 0);
    }

    #[test]
    fn a_shot_at_the_ground_reaches_its_place() {
        let mut oracle = ProjectileOracle::default();
        let path = FlightPath::Fixed {
            end: FlightEnd::Place,
        };
        launch(&mut oracle, Vec3::Z * 5.1, path, Shot::default());
        let ends = fly(&mut oracle, &wall_at(5.0));
        assert_eq!(ends.last().unwrap().end, FlightEnd::Place);
    }
}
