//! Choosing targets: tab order for classic play and gamepads, the reticle's
//! two-stage soft target and Target Focus for the action camera.

use crate::EntityId;

/// Default Stage 2 magnetism cone half-angle in radians (~10.3 degrees).
pub const DEFAULT_MAGNETISM_CONE_RAD: f32 = 0.18;
/// Default sticky decay grace period (ms) before a soft target drops after leaving the cone.
pub const DEFAULT_GRACE_MS: u64 = 400;
/// Default enemy bounding capsule width in metres.
pub const DEFAULT_CAPSULE_WIDTH_M: f32 = 0.8;
/// Default enemy bounding capsule radius in metres (`DEFAULT_CAPSULE_WIDTH_M * 0.5`).
pub const DEFAULT_CAPSULE_RADIUS_M: f32 = 0.4;
/// Default enemy bounding capsule height in metres.
pub const DEFAULT_CAPSULE_HEIGHT_M: f32 = 1.9;
/// Default Target Focus priority cone half-angle in radians (25 degrees).
pub const TARGET_FOCUS_CONE_RAD: f32 = 25.0 * std::f32::consts::PI / 180.0;

#[derive(Debug, Clone, Copy)]
pub struct Candidate {
    pub id: EntityId,
    pub position: [f32; 3],
    pub hostile: bool,
    pub visible: bool,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

/// Tests whether a ray from `eye` along unit `forward` intersects a vertical
/// capsule centered at `center` with `radius` and total `height`, within `max_range`.
/// Returns the closest non-negative hit distance along the ray.
pub fn ray_hits_capsule(
    eye: [f32; 3],
    forward: [f32; 3],
    center: [f32; 3],
    radius: f32,
    height: f32,
    max_range: f32,
) -> Option<f32> {
    if radius <= 0.0 || max_range <= 0.0 {
        return None;
    }
    let half_seg = ((height - 2.0 * radius) * 0.5).max(0.0);
    let a = [center[0], center[1], center[2] - half_seg];
    let b = [center[0], center[1], center[2] + half_seg];

    // Segment AB is vertical along Z, from a[2] to b[2].
    let ox = eye[0] - center[0];
    let oy = eye[1] - center[1];
    let dx = forward[0];
    let dy = forward[1];

    let mut best_t: Option<f32> = None;
    let mut consider = |t: f32| {
        if t >= 0.0 && t <= max_range {
            best_t = Some(best_t.map_or(t, |cur| cur.min(t)));
        }
    };

    // Infinite cylinder intersection in XY.
    let cyl_a = dx * dx + dy * dy;
    let cyl_b = 2.0 * (ox * dx + oy * dy);
    let cyl_c = ox * ox + oy * oy - radius * radius;
    if cyl_a > 1e-8 {
        let disc = cyl_b * cyl_b - 4.0 * cyl_a * cyl_c;
        if disc >= 0.0 {
            let sq = disc.sqrt();
            for t in [(-cyl_b - sq) / (2.0 * cyl_a), (-cyl_b + sq) / (2.0 * cyl_a)] {
                let z = eye[2] + forward[2] * t;
                if z >= a[2] && z <= b[2] {
                    consider(t);
                }
            }
        }
    }

    // Hemispherical end-cap spheres at `a` and `b`.
    for cap in [a, b] {
        let m = sub(eye, cap);
        let b_term = dot(m, forward);
        let c_term = dot(m, m) - radius * radius;
        let disc = b_term * b_term - c_term;
        if disc >= 0.0 {
            let sq = disc.sqrt();
            consider(-b_term - sq);
            consider(-b_term + sq);
        }
    }

    best_t
}

/// Stage 1 reticle targeting: returns the nearest visible hostile whose bounding
/// capsule is directly intersected by the center ray within `range`.
pub fn ray_capsule_target(
    eye: [f32; 3],
    forward: [f32; 3],
    cands: &[Candidate],
    radius: f32,
    height: f32,
    range: f32,
) -> Option<EntityId> {
    let mut best: Option<(f32, EntityId)> = None;
    for c in cands.iter().filter(|c| c.hostile && c.visible) {
        if let Some(t) = ray_hits_capsule(eye, forward, c.position, radius, height, range) {
            let better = match best {
                None => true,
                Some((best_t, best_id)) => {
                    t < best_t - 1e-4 || ((t - best_t).abs() <= 1e-4 && c.id < best_id)
                }
            };
            if better {
                best = Some((t, c.id));
            }
        }
    }
    best.map(|(_, id)| id)
}

/// Stage 2 magnetism cone: the visible hostile nearest the reticle, within
/// `cone` radians of the look direction and `range`. Ties go to the nearer body.
/// `forward` must be a unit vector.
pub fn soft_target(
    eye: [f32; 3],
    forward: [f32; 3],
    cands: &[Candidate],
    cone: f32,
    range: f32,
) -> Option<EntityId> {
    let mut best: Option<(f32, f32, EntityId)> = None;
    for c in cands.iter().filter(|c| c.hostile && c.visible) {
        let d = sub(c.position, eye);
        let dist = len(d);
        if dist == 0.0 || dist > range {
            continue;
        }
        let angle = (dot(d, forward) / dist).clamp(-1.0, 1.0).acos();
        if angle > cone {
            continue;
        }
        let better = match best {
            None => true,
            Some((a, r, _)) => angle < a - 1e-4 || ((angle - a).abs() <= 1e-4 && dist < r),
        };
        if better {
            best = Some((angle, dist, c.id));
        }
    }
    best.map(|b| b.2)
}

/// Two-stage reticle targeting over time:
/// 1. Stage 1 exact capsule raycast against enemy bounding capsules.
/// 2. Stage 2 tighter magnetism cone (`0.18` rad) with sticky decay (`grace_ms`,
///    default `400` ms) when leaving the cone.
/// 3. Distinct Target Focus (`focus`) with a generous `25°` priority cone.
#[derive(Debug, Clone, Copy)]
pub struct Soft {
    pub current: Option<EntityId>,
    /// Optional ESO-style Target Focus (`Tab` priority), distinct from `current`.
    pub focus: Option<EntityId>,
    pub locked: bool,
    /// Radians a new enemy must be closer to the reticle's centre than the
    /// current one before it takes over.
    pub switch_margin: f32,
    /// Stage 2 magnetism cone half-angle in radians.
    pub cone: f32,
    /// Target Focus priority cone half-angle in radians (default 25 degrees).
    pub focus_cone: f32,
    /// In the same units as the candidates' positions (metres in unit tests,
    /// centimetres in `openhero`).
    pub range: f32,
    /// Stage 1 capsule radius in the same units as `range`.
    pub capsule_radius: f32,
    /// Stage 1 capsule height in the same units as `range`.
    pub capsule_height: f32,
    /// Sticky decay grace period in milliseconds when `current` leaves `cone`.
    pub grace_ms: u64,
    grace_until_ms: Option<u64>,
}

impl Default for Soft {
    fn default() -> Self {
        Soft {
            current: None,
            focus: None,
            locked: false,
            switch_margin: 0.12,
            cone: DEFAULT_MAGNETISM_CONE_RAD,
            focus_cone: TARGET_FOCUS_CONE_RAD,
            range: 30.0,
            capsule_radius: DEFAULT_CAPSULE_RADIUS_M,
            capsule_height: DEFAULT_CAPSULE_HEIGHT_M,
            grace_ms: DEFAULT_GRACE_MS,
            grace_until_ms: None,
        }
    }
}

fn angle_to(eye: [f32; 3], forward: [f32; 3], p: [f32; 3]) -> Option<(f32, f32)> {
    let d = sub(p, eye);
    let dist = len(d);
    (dist > 0.0).then(|| ((dot(d, forward) / dist).clamp(-1.0, 1.0).acos(), dist))
}

impl Soft {
    /// Sets or clears the ESO-style Target Focus.
    pub fn set_focus(&mut self, target: Option<EntityId>) {
        self.focus = target;
    }

    /// Toggles Target Focus on `candidate` (clears if already focused on it).
    pub fn toggle_focus(&mut self, candidate: Option<EntityId>) {
        match (self.focus, candidate) {
            (Some(cur), Some(c)) if cur == c => self.focus = None,
            (_, Some(c)) => self.focus = Some(c),
            (_, None) => self.focus = None,
        }
    }

    /// Frame update with millisecond timestamp `now_ms` for `grace_ms` sticky decay.
    pub fn update_at(
        &mut self,
        eye: [f32; 3],
        forward: [f32; 3],
        cands: &[Candidate],
        now_ms: u64,
    ) -> Option<EntityId> {
        // Clear Target Focus if the focused enemy is gone, dead, or non-hostile.
        if let Some(fid) = self.focus {
            let alive = cands.iter().any(|c| c.id == fid && c.hostile);
            if !alive {
                self.focus = None;
            }
        }

        let cur = self
            .current
            .and_then(|id| cands.iter().find(|c| c.id == id && c.hostile && c.visible));
        let cur_angle = cur
            .and_then(|c| angle_to(eye, forward, c.position))
            .filter(|(_, d)| *d <= self.range);

        if self.locked {
            if cur_angle.is_none() {
                self.locked = false;
                self.current = None;
                self.grace_until_ms = None;
            }
            return self.current;
        }

        // Target Focus priority: if the focused enemy is visible, in range, and inside
        // the 25-degree priority cone, select it immediately.
        if let Some(fid) = self.focus {
            if let Some(fc) = cands.iter().find(|c| c.id == fid && c.hostile && c.visible) {
                if let Some((angle, dist)) = angle_to(eye, forward, fc.position) {
                    if dist <= self.range && angle <= self.focus_cone {
                        self.current = Some(fid);
                        self.grace_until_ms = None;
                        return self.current;
                    }
                }
            }
        }

        // Stage 1: exact capsule raycast.
        if let Some(hit) = ray_capsule_target(
            eye,
            forward,
            cands,
            self.capsule_radius,
            self.capsule_height,
            self.range,
        ) {
            self.current = Some(hit);
            self.grace_until_ms = None;
            return self.current;
        }

        // Stage 2: tighter magnetism cone with sticky grace decay.
        let best = soft_target(eye, forward, cands, self.cone, self.range);
        match (cur_angle, best) {
            (Some((a, _)), Some(b)) if a <= self.cone => {
                self.grace_until_ms = None;
                let b_angle = cands
                    .iter()
                    .find(|c| c.id == b)
                    .and_then(|c| angle_to(eye, forward, c.position))
                    .map_or(f32::MAX, |x| x.0);
                if b_angle + self.switch_margin < a {
                    self.current = Some(b);
                }
            }
            (Some(_), None) => {
                // Current target slipped out of the cone and nothing else is in it:
                // hold it until `grace_ms` expires, then clear cleanly.
                let deadline = *self
                    .grace_until_ms
                    .get_or_insert_with(|| now_ms.saturating_add(self.grace_ms));
                if now_ms >= deadline {
                    self.current = None;
                    self.grace_until_ms = None;
                }
            }
            (_, b) => {
                self.current = b;
                self.grace_until_ms = None;
            }
        }
        self.current
    }

    /// Call each frame. Returns the target to show and use.
    pub fn update(
        &mut self,
        eye: [f32; 3],
        forward: [f32; 3],
        cands: &[Candidate],
    ) -> Option<EntityId> {
        self.update_at(eye, forward, cands, 0)
    }

    /// Lock the current target, or unlock if locked.
    pub fn toggle_lock(&mut self) {
        self.locked = !self.locked && self.current.is_some();
    }
}

/// The yaw that faces `to` from `from` (Z up, yaw 0 along +Y, as the camera).
/// In the action camera, using an ability on a target turns the character
/// to it first, so abilities never miss for facing.
pub fn face_yaw(from: [f32; 3], to: [f32; 3]) -> f32 {
    (to[0] - from[0])
        .atan2(to[1] - from[1])
        .rem_euclid(std::f32::consts::TAU)
}

/// Tab targeting: visible hostiles in range, nearest first, cycling from
/// the current target. `step` is +1 (next) or -1 (previous).
pub fn cycle(
    me: [f32; 3],
    cands: &[Candidate],
    current: Option<EntityId>,
    range: f32,
    step: i32,
) -> Option<EntityId> {
    let mut list: Vec<_> = cands
        .iter()
        .filter(|c| c.hostile && c.visible)
        .map(|c| (len(sub(c.position, me)), c.id))
        .filter(|(d, _)| *d <= range)
        .collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    if list.is_empty() {
        return None;
    }
    let n = list.len() as i32;
    let at = current.and_then(|c| list.iter().position(|(_, id)| *id == c));
    let i = match at {
        Some(i) => (i as i32 + step).rem_euclid(n),
        None => {
            if step >= 0 {
                0
            } else {
                n - 1
            }
        }
    };
    Some(list[i as usize].1)
}

/// Default forward cone half-angle for SWTOR tab-targeting (`60°` = `pi / 3`).
pub const TAB_CONE_HALF_RAD: f32 = std::f32::consts::FRAC_PI_3;

/// SWTOR cone-weighted tab targeting: prioritizes visible hostiles inside
/// `cone_rad` of `forward` (sorted by distance) before cycling remaining
/// hostiles within `range` outside the cone.
pub fn cycle_cone(
    me: [f32; 3],
    forward: [f32; 3],
    cands: &[Candidate],
    current: Option<EntityId>,
    range: f32,
    cone_rad: f32,
    step: i32,
) -> Option<EntityId> {
    let mut in_cone: Vec<(f32, EntityId)> = Vec::new();
    let mut outside: Vec<(f32, EntityId)> = Vec::new();
    for c in cands.iter().filter(|c| c.hostile && c.visible) {
        let d = sub(c.position, me);
        let dist = len(d);
        if dist > range {
            continue;
        }
        let angle = if dist > 0.0 {
            (dot(d, forward) / dist).clamp(-1.0, 1.0).acos()
        } else {
            0.0
        };
        if angle <= cone_rad {
            in_cone.push((dist, c.id));
        } else {
            outside.push((dist, c.id));
        }
    }
    in_cone.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    outside.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let list: Vec<EntityId> = in_cone
        .into_iter()
        .chain(outside)
        .map(|(_, id)| id)
        .collect();
    if list.is_empty() {
        return None;
    }
    let n = list.len() as i32;
    let at = current.and_then(|c| list.iter().position(|id| *id == c));
    let i = match at {
        Some(i) => (i as i32 + step).rem_euclid(n),
        None => {
            if step >= 0 {
                0
            } else {
                n - 1
            }
        }
    };
    Some(list[i as usize])
}

/// Auto-target closest enemy: returns the nearest visible hostile within
/// `range`, preferring targets in front of `forward`.
pub fn nearest_hostile(
    me: [f32; 3],
    forward: [f32; 3],
    cands: &[Candidate],
    range: f32,
) -> Option<EntityId> {
    cycle_cone(me, forward, cands, None, range, TAB_CONE_HALF_RAD, 1)
}

/// Cycles visible friendly units within `range`, nearest first.
pub fn cycle_friendly(
    me: [f32; 3],
    cands: &[Candidate],
    current: Option<EntityId>,
    range: f32,
    step: i32,
) -> Option<EntityId> {
    let mut list: Vec<_> = cands
        .iter()
        .filter(|c| !c.hostile && c.visible)
        .map(|c| (len(sub(c.position, me)), c.id))
        .filter(|(d, _)| *d <= range)
        .collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    if list.is_empty() {
        return None;
    }
    let n = list.len() as i32;
    let at = current.and_then(|c| list.iter().position(|(_, id)| *id == c));
    let i = match at {
        Some(i) => (i as i32 + step).rem_euclid(n),
        None => {
            if step >= 0 {
                0
            } else {
                n - 1
            }
        }
    };
    Some(list[i as usize].1)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(id: u32, p: [f32; 3]) -> Candidate {
        Candidate {
            id: EntityId(id),
            position: p,
            hostile: true,
            visible: true,
        }
    }

    #[test]
    fn reticle_prefers_centre_then_nearness() {
        let cs = [
            c(1, [3.0, 10.0, 0.0]),
            c(2, [0.2, 20.0, 0.0]),
            c(3, [0.0, -5.0, 0.0]),
        ];
        assert_eq!(
            soft_target([0.0; 3], [0.0, 1.0, 0.0], &cs, 0.5, 30.0),
            Some(EntityId(2))
        );
        assert_eq!(
            soft_target([0.0; 3], [0.0, 1.0, 0.0], &cs, 0.5, 15.0),
            Some(EntityId(1))
        );
        assert_eq!(soft_target([0.0; 3], [1.0, 0.0, 0.0], &cs, 0.3, 30.0), None);
    }

    #[test]
    fn soft_target_is_sticky_and_locks() {
        let mut t = Soft {
            cone: 0.35,
            ..Soft::default()
        };
        let fwd = [0.0, 1.0, 0.0];
        let mut cs = vec![c(1, [1.0, 10.0, 0.0]), c(2, [3.0, 10.0, 0.0])];
        assert_eq!(t.update([0.0; 3], fwd, &cs), Some(EntityId(1)));
        // Enemy 2 drifts slightly more central than 1: not enough to switch.
        cs[1].position = [0.7, 10.0, 0.0];
        assert_eq!(t.update([0.0; 3], fwd, &cs), Some(EntityId(1)));
        // Clearly more central now: it takes over.
        cs[1].position = [0.0, 10.0, 0.0];
        cs[0].position = [3.0, 10.0, 0.0];
        assert_eq!(t.update([0.0; 3], fwd, &cs), Some(EntityId(2)));
        // Locked: looking away keeps it.
        t.toggle_lock();
        assert_eq!(t.update([0.0; 3], [1.0, 0.0, 0.0], &cs), Some(EntityId(2)));
        // It dies (gone from the list): the lock ends.
        cs.remove(1);
        assert_eq!(t.update([0.0; 3], fwd, &cs), None);
        assert!(!t.locked);
    }

    #[test]
    fn stage_1_capsule_raycast_hits_and_ignores_occluded() {
        let cs = [
            Candidate {
                id: EntityId(1),
                position: [0.0, 10.0, 0.0],
                hostile: true,
                visible: false,
            },
            c(2, [0.3, 15.0, 0.7]),
        ];
        // Enemy 1 is occluded (`visible: false`), so Enemy 2 is hit via capsule.
        let hit = ray_capsule_target(
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            &cs,
            DEFAULT_CAPSULE_RADIUS_M,
            DEFAULT_CAPSULE_HEIGHT_M,
            30.0,
        );
        assert_eq!(hit, Some(EntityId(2)));
    }

    #[test]
    fn stage_2_grace_timer_decays_cleanly() {
        let mut t = Soft::default();
        let cs = [c(1, [0.0, 10.0, 0.0])];
        assert_eq!(
            t.update_at([0.0; 3], [0.0, 1.0, 0.0], &cs, 1_000),
            Some(EntityId(1))
        );
        // Look away outside the 0.18 rad cone: held during 400ms grace.
        let away = [1.0, 0.0, 0.0];
        assert_eq!(t.update_at([0.0; 3], away, &cs, 1_200), Some(EntityId(1)));
        assert_eq!(t.update_at([0.0; 3], away, &cs, 1_399), Some(EntityId(1)));
        // Grace expires at 1_200 + 400 = 1_600 ms.
        assert_eq!(t.update_at([0.0; 3], away, &cs, 1_600), None);
    }

    #[test]
    fn target_focus_takes_priority_inside_25_deg_cone() {
        let mut t = Soft::default();
        let cs = [c(1, [-3.0, 10.0, 0.0]), c(2, [3.0, 10.0, 0.0])];
        t.set_focus(Some(EntityId(2)));
        // Enemy 2 is Focused and within 25 degrees of +Y (atan2(3, 10) ~= 16.7 deg < 25 deg).
        assert_eq!(
            t.update_at([0.0; 3], [0.0, 1.0, 0.0], &cs, 100),
            Some(EntityId(2))
        );
        // Look directly at Enemy 1 so Enemy 2 is outside 25 degrees (~33.4 deg):
        // Stage 1 selects Enemy 1.
        let left_len = (3.0_f32 * 3.0 + 10.0 * 10.0).sqrt();
        let left = [-3.0 / left_len, 10.0 / left_len, 0.0];
        assert_eq!(t.update_at([0.0; 3], left, &cs, 200), Some(EntityId(1)));
    }

    #[test]
    fn facing() {
        assert!((face_yaw([0.0; 3], [1.0, 0.0, 0.0]) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!(face_yaw([0.0; 3], [0.0, 5.0, 0.0]).abs() < 1e-6);
    }

    #[test]
    fn tab_cycles_nearest_first() {
        let cs = [
            c(1, [5.0, 0.0, 0.0]),
            c(2, [2.0, 0.0, 0.0]),
            c(3, [9.0, 0.0, 0.0]),
        ];
        let t = cycle([0.0; 3], &cs, None, 30.0, 1);
        assert_eq!(t, Some(EntityId(2)));
        let t = cycle([0.0; 3], &cs, t, 30.0, 1);
        assert_eq!(t, Some(EntityId(1)));
        assert_eq!(
            cycle([0.0; 3], &cs, Some(EntityId(2)), 30.0, -1),
            Some(EntityId(3))
        );
    }
}
