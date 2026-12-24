//! A lightsaber on the hip swings from its belt socket as the body moves.
//!
//! Adapted from KJK's `hilt_stow` module (MIT, see
//! `THIRD_PARTY_NOTICES.md`). SWTOR holds a stowed weapon rigidly on its
//! socket, so this is OpenHero's own and the options turn it on
//! (`Gameplay::holster_physics`). It is drawn only: nothing here reaches the
//! simulation.
//!
//! - **The resting pose is the game's.** KJK fits a belt loop to each body.
//!   Here the socket and the weapon's own row of `itmAppearanceDatatable`
//!   already say where the hilt hangs, so with the body still it hangs where
//!   it does with the option off.
//! - **The hilt** ([`HiltShape`]) is measured once from its model. Its higher
//!   end on the belt is where it hangs from.
//! - **The swing** ([`Swing`]) is a rigid rod stepped up to 240 times a second
//!   in the socket's frame. It feels part of the socket's starts, stops and
//!   turns, is pulled back to its resting pose, and stays in a cone about it.
//! - **The leg** is a capsule along the thigh and one along the shin. Their
//!   widths come from the body's rest pose: as wide as leaves the resting
//!   hilt just clear, so a hilt at rest is never pushed off its place.

use bevy::prelude::*;

use super::{AnimationSet, SkinnedBody};

/// The swing is stepped at most this many times a second.
const STEPS_A_SECOND: f32 = 240.0;
/// A frame is stepped in at most this many steps.
const MOST_STEPS: u32 = 8;
/// Gravity's pull (metres a second, a second).
const GRAVITY: f32 = 9.81;
/// How fast the swing dies away, 1 being the damping that stops it without
/// one swing past rest.
const DAMPING: f32 = 0.85;
/// The off hand's damping is this times the main hand's, so that two hilts
/// do not swing in step.
const OFF_HAND_DAMPING: f32 = 1.04;
/// How much of the socket's change of speed the hilt feels.
const INERTIA: f32 = 0.22;
/// The greatest change of speed the hilt feels (metres a second, a second). A
/// body here can start and stop at full speed within a frame, and felt whole
/// that would throw the hilt against its limit every time.
const ACCEL_MOST: f32 = 15.0;
/// Over how long (seconds) the socket's speed is averaged, twice over. The
/// change of speed is the difference of the two averages. It is limited only
/// after that: limiting single frames would skew the jerks of a body that is
/// moved in ticks, and rattle its hilt.
const SPEED_SMOOTH: f32 = 0.06;
/// How far (radians) the hilt may swing from rest: forward, back or outward,
/// and inward against the leg.
const CONE: f32 = 25.0 * std::f32::consts::PI / 180.0;
const CONE_IN: f32 = 4.0 * std::f32::consts::PI / 180.0;
/// From this part of the limit on, the hilt is pushed back toward rest, by
/// this many times gravity's pull for each radian past it.
const SOFT_FROM: f32 = 0.5;
const SOFT_PUSH: f32 = 6.0;
/// How fast a hilt sliding along the leg slows (a part of its speed a second,
/// as `e` to the minus this).
const FRICTION: f32 = 12.0;
/// A hilt farther than this (radians) from rest is not pushed farther by the
/// leg, so a kick cannot leave it stuck on the wrong side.
const TRAPPED_FROM: f32 = 15.0 * std::f32::consts::PI / 180.0;
/// How many times a step pushes the hilt out of the leg.
const CONTACT_PASSES: usize = 2;
/// The speed (metres a second) a hilt just put on the belt swings out with.
const SETTLE_SPEED: f32 = 0.20;
/// After a frame longer than this (seconds), or a socket that moved farther
/// than this (metres) or turned farther than this (radians) in one frame, the
/// hilt starts again at rest: the body was placed somewhere else.
const GAP_MOST: f32 = 0.25;
const JUMP_MOST: f32 = 1.5;
const TURN_MOST: f32 = 45.0 * std::f32::consts::PI / 180.0;
/// How much of the way the resting pose turns toward the world's down as the
/// body tilts. It fades out between these tilts (radians), so a body that
/// rolls or lies down keeps its hilt along it.
const TILT_SHARE: f32 = 0.5;
const TILT_FADE: (f32, f32) = (
    30.0 * std::f32::consts::PI / 180.0,
    60.0 * std::f32::consts::PI / 180.0,
);
/// The hilt hangs from this far (metres) below its upper end, or this part of
/// its length when that is less.
const COLLAR: f32 = 0.03;
const COLLAR_SHARE: f32 = 0.2;
/// The leg meets the hilt only beyond this distance (metres) from where it
/// hangs, and no hilt swings faster than a rod with this lever.
const LEVER_LEAST: f32 = 0.06;
/// How far (metres) the resting hilt stays clear of the leg's capsules, and
/// the widest a capsule may be.
const CLEARANCE: f32 = 0.003;
const LEG_RADIUS_MOST: f32 = 0.14;
/// The share of a hilt's vertices that lie within its radius.
const RADIUS_SHARE: f32 = 0.9;
/// Hilts swing within this distance (metres) of a camera. Farther bodies are
/// also posed less often, which would jolt the hilt.
const RANGE: f32 = 25.0;

/// A hilt's shape in its model's frame, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HiltShape {
    /// The two ends of its axis.
    pub ends: [Vec3; 2],
    /// How far most of it reaches out from the axis.
    pub radius: f32,
}

impl HiltShape {
    /// Measures a hilt from its vertices. `blade` is a point on the blade's
    /// line and the line's direction. Without one, the axis runs along the
    /// model's longest side.
    pub fn of(points: &[Vec3], blade: Option<(Vec3, Vec3)>) -> Option<Self> {
        let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for p in points {
            min = min.min(*p);
            max = max.max(*p);
        }
        let size = max - min;
        if points.is_empty() || !size.is_finite() {
            return None;
        }
        let (at, axis) = blade.unwrap_or_else(|| {
            let axis = if size.x >= size.y && size.x >= size.z {
                Vec3::X
            } else if size.y >= size.z {
                Vec3::Y
            } else {
                Vec3::Z
            };
            ((min + max) / 2.0, axis)
        });
        let axis = axis.try_normalize()?;
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        let mut reach: Vec<f32> = Vec::with_capacity(points.len());
        for p in points {
            let along = (*p - at).dot(axis);
            low = low.min(along);
            high = high.max(along);
            reach.push((*p - at - axis * along).length());
        }
        if high - low < 0.02 {
            return None;
        }
        reach.sort_by(f32::total_cmp);
        let radius = reach[((reach.len() - 1) as f32 * RADIUS_SHARE) as usize];
        Some(Self {
            ends: [at + axis * low, at + axis * high],
            radius,
        })
    }

    /// Measures a weapon model's hilt from its built meshes, both turned by
    /// `turn` as the weapon is.
    pub fn of_weapon<'a>(
        model: &fmt_swtor::gr2::Model,
        meshes: impl Iterator<Item = &'a Mesh>,
        turn: Quat,
    ) -> Option<Self> {
        let points: Vec<Vec3> = meshes
            .filter_map(|mesh| mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3())
            .flatten()
            .map(|p| turn * Vec3::from(*p))
            .collect();
        let point = |name: &str| {
            model
                .attachments
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(name))
                .map(|a| &a.matrix)
        };
        let blade = point("fx_saber").and_then(|m| {
            let from = Vec3::new(m[12], m[13], m[14]);
            let axis = point("fx_clash").map_or(Vec3::new(m[4], m[5], m[6]), |c| {
                Vec3::new(c[12], c[13], c[14]) - from
            });
            let axis = (turn * axis).try_normalize()?;
            Some((turn * from * viewer::model::GR2_TO_METRES, axis))
        });
        Self::of(&points, blade)
    }
}

/// A capsule: a segment and its radius, in the socket's frame.
#[derive(Debug, Clone, Copy)]
struct Capsule {
    ends: [Vec3; 2],
    radius: f32,
}

/// The hilt as it hangs, in the socket's frame.
#[derive(Debug, Clone, Copy)]
struct Rod {
    /// Where it hangs from.
    pivot: Vec3,
    /// The way from there to its lower end at rest (unit length).
    rest: Vec3,
    /// How far its lower end is from the pivot.
    length: f32,
    radius: f32,
    /// The way out from the body.
    out: Vec3,
    damping: f32,
}

/// What a swing is stepped with.
struct Moment<'a> {
    dt: f32,
    /// The pivot's place and the socket's turn in the world.
    pivot: Vec3,
    turn: Quat,
    /// The resting way now ([`HolsterSway::rest_now`]).
    rest: Vec3,
    legs: &'a [Capsule],
}

/// A hilt's swing, in the socket's frame.
#[derive(Debug, Clone)]
struct Swing {
    /// The way along the hilt, and how fast that turns (square to it).
    along: Vec3,
    turning: Vec3,
    /// The pivot and the socket's turn in the world when last stepped.
    pivot: Vec3,
    turn: Quat,
    /// The pivot's speed averaged once and twice, once two places are known.
    speed: Option<[Vec3; 2]>,
}

/// `v` less its part along `along` (unit length).
fn square_to(v: Vec3, along: Vec3) -> Vec3 {
    v - along * v.dot(along)
}

/// The nearest points of segments `a` and `b`.
fn closest(a: [Vec3; 2], b: [Vec3; 2]) -> (Vec3, Vec3) {
    let (d1, d2, r) = (a[1] - a[0], b[1] - b[0], a[0] - b[0]);
    let (aa, bb, ab) = (d1.length_squared(), d2.length_squared(), d1.dot(d2));
    let (c, f) = (d1.dot(r), d2.dot(r));
    if aa < 1e-12 || bb < 1e-12 {
        let t = if bb < 1e-12 {
            0.0
        } else {
            (f / bb).clamp(0.0, 1.0)
        };
        let q = b[0] + d2 * t;
        let s = if aa < 1e-12 {
            0.0
        } else {
            ((q - a[0]).dot(d1) / aa).clamp(0.0, 1.0)
        };
        return (a[0] + d1 * s, q);
    }
    let denom = aa * bb - ab * ab;
    let s = if denom > 1e-9 * aa * bb {
        ((ab * f - c * bb) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let t = ((ab * s + f) / bb).clamp(0.0, 1.0);
    let s = ((ab * t - c) / aa).clamp(0.0, 1.0);
    (a[0] + d1 * s, b[0] + d2 * t)
}

impl Swing {
    /// A swing at rest, with a small push outward when the hilt was `just_put`
    /// on the belt.
    fn new(rod: &Rod, at: &Moment, just_put: bool) -> Self {
        let turning = if just_put {
            let side = square_to(rod.out, at.rest).normalize_or_zero();
            side * (SETTLE_SPEED / rod.length.max(LEVER_LEAST))
        } else {
            Vec3::ZERO
        };
        Self {
            along: at.rest,
            turning,
            pivot: at.pivot,
            turn: at.turn,
            speed: None,
        }
    }

    /// Whether the body was placed somewhere else since the last step.
    fn stale(&self, at: &Moment) -> bool {
        at.dt > GAP_MOST
            || self.pivot.distance(at.pivot) > JUMP_MOST
            || self.turn.angle_between(at.turn) > TURN_MOST
            || !self.along.is_finite()
    }

    /// Steps the swing on to `at`. With no time gone by it stays as it is.
    fn step(&mut self, rod: &Rod, at: &Moment) {
        if at.dt <= 1e-5 {
            return;
        }
        let speed = (at.pivot - self.pivot) / at.dt;
        let share = 1.0 - (-at.dt / SPEED_SMOOTH).exp();
        let [once, twice] = self.speed.get_or_insert([speed; 2]);
        *once = once.lerp(speed, share);
        *twice = twice.lerp(*once, share);
        let accel = ((*once - *twice) / SPEED_SMOOTH).clamp_length_max(ACCEL_MOST);
        let accel = at.turn.inverse() * accel;
        self.pivot = at.pivot;
        self.turn = at.turn;

        let steps = ((at.dt * STEPS_A_SECOND).ceil() as u32).clamp(1, MOST_STEPS);
        let h = at.dt / steps as f32;
        // A rod hung by its end swings as a weight two thirds of the way down
        // would.
        let lever = (rod.length * 2.0 / 3.0).max(LEVER_LEAST);
        let keep = (-2.0 * (GRAVITY / lever).sqrt() * DAMPING * rod.damping * h).exp();
        for _ in 0..steps {
            let mut pull = (at.rest * GRAVITY - accel * INERTIA) / lever;
            let (off, limit, home) = cone(self.along, at.rest, rod.out);
            pull += home * ((off - limit * SOFT_FROM).max(0.0) * SOFT_PUSH * GRAVITY / lever);
            self.turning = square_to(self.turning + pull * h, self.along) * keep;
            self.along = (self.along + self.turning * h)
                .try_normalize()
                .unwrap_or(at.rest);
            self.turning = square_to(self.turning, self.along);
            self.keep_in(rod, at.rest);
            for _ in 0..CONTACT_PASSES {
                self.push_out(rod, at, h);
                self.keep_in(rod, at.rest);
            }
        }
    }

    /// Keeps the hilt in its cone. At the limit it loses its speed outward.
    fn keep_in(&mut self, rod: &Rod, rest: Vec3) {
        let (off, limit, _) = cone(self.along, rest, rod.out);
        if off <= limit {
            return;
        }
        let axis = rest.cross(self.along).normalize_or_zero();
        if axis == Vec3::ZERO {
            self.along = rest;
            self.turning = Vec3::ZERO;
            return;
        }
        self.along = (Quat::from_axis_angle(axis, limit) * rest).normalize();
        self.turning = square_to(self.turning, self.along);
        let away = axis.cross(self.along);
        self.turning -= away * self.turning.dot(away).max(0.0);
    }

    /// Turns the hilt out of the leg. It loses its speed into the leg, and
    /// slows along it.
    fn push_out(&mut self, rod: &Rod, at: &Moment, h: f32) {
        if rod.length <= LEVER_LEAST {
            return;
        }
        for leg in at.legs {
            let hilt = [LEVER_LEAST, rod.length].map(|d| rod.pivot + self.along * d);
            let (on_hilt, on_leg) = closest(hilt, leg.ends);
            let gap = on_hilt.distance(on_leg);
            let need = leg.radius + rod.radius;
            if gap >= need {
                continue;
            }
            let normal = (on_hilt - on_leg).try_normalize().unwrap_or(rod.out);
            let Some(push) = square_to(normal, self.along).try_normalize() else {
                continue;
            };
            if self.along.angle_between(at.rest) > TRAPPED_FROM
                && push.dot(at.rest - self.along) < 0.0
            {
                continue;
            }
            let reach = on_hilt.distance(rod.pivot).max(LEVER_LEAST);
            self.along = (self.along + push * ((need - gap) / reach))
                .try_normalize()
                .unwrap_or(at.rest);
            let turning = square_to(self.turning, self.along);
            let into = turning.dot(push);
            self.turning = push * into.max(0.0) + (turning - push * into) * (-FRICTION * h).exp();
        }
    }
}

/// How far `along` is from `rest` (radians), how far it may be that way, and
/// the way back.
fn cone(along: Vec3, rest: Vec3, out: Vec3) -> (f32, f32, Vec3) {
    let off = along.angle_between(rest);
    let Some(way) = square_to(along - rest, rest).try_normalize() else {
        return (off, CONE, Vec3::ZERO);
    };
    let out = way.dot(square_to(out, rest).normalize_or_zero());
    let most = if out < 0.0 { CONE_IN } else { CONE };
    // An ellipse: the narrow limit inward meets the wide ones smoothly.
    let across = (1.0 - out * out).max(0.0) / (CONE * CONE);
    let limit = 1.0 / (across + out * out / (most * most)).sqrt();
    let home = square_to(rest - along, along).normalize_or_zero();
    (off, limit, home)
}

/// On the point a stowed lightsaber hangs from: how it swings there.
#[derive(Component, Debug)]
pub struct HolsterSway {
    root: Entity,
    socket: Entity,
    /// The hip, knee and ankle on the hilt's side.
    leg: Option<[Entity; 3]>,
    leg_radii: [f32; 2],
    /// Where the game holds the weapon.
    base: Transform,
    rod: Rod,
    /// The world's down in the socket's frame, in the body's rest pose.
    down: Vec3,
    swing: Option<Swing>,
    was_stowed: bool,
}

/// The bones of each leg a hilt can lie against.
const LEGS: [[&str; 3]; 2] = [
    ["lefthip", "leftknee", "leftankle"],
    ["righthip", "rightknee", "rightankle"],
];

/// The bones that swinging hilts read. They need joints of their own even
/// when no garment is weighted to them.
pub(crate) fn leg_bones(set: &AnimationSet) -> impl Iterator<Item = usize> + '_ {
    LEGS.iter()
        .flatten()
        .filter_map(|name| set.compiled.index_of(name))
}

/// Whether a weapon stowed on `socket` hangs from the belt by itself.
pub(crate) fn hangs(socket: &str) -> bool {
    socket.to_ascii_lowercase().starts_with("socket_saber")
}

impl HolsterSway {
    /// The sway of a hilt of `shape` held at `base` on the socket bone
    /// `socket` of the body `root`, whose joints are `joints`.
    pub(crate) fn new(
        set: &AnimationSet,
        (root, joints): (Entity, &[Entity]),
        socket: usize,
        base: Transform,
        shape: &HiltShape,
        off_hand: bool,
    ) -> Option<Self> {
        let rest = &set.rest_joint_transforms;
        let at = *rest.get(socket)?;
        let ends = shape.ends.map(|p| base.transform_point(p));
        let height = |p: Vec3| at.transform_point(p).y;
        let [top, bottom] = if height(ends[0]) >= height(ends[1]) {
            ends
        } else {
            [ends[1], ends[0]]
        };
        let whole = top.distance(bottom);
        let along = (bottom - top).try_normalize()?;
        let collar = COLLAR.min(whole * COLLAR_SHARE);
        let pivot = top + along * collar;
        let turn = at.rotation.inverse();
        let mut rod = Rod {
            pivot,
            rest: along,
            length: whole - collar,
            radius: shape.radius * base.scale.abs().max_element(),
            out: Vec3::ZERO,
            damping: if off_hand { OFF_HAND_DAMPING } else { 1.0 },
        };
        // The leg nearest the hilt, as far as the body has one.
        let pivot_in_body = at.transform_point(pivot);
        let bones = LEGS
            .iter()
            .filter_map(|names| {
                let [a, b, c] = names.map(|n| set.compiled.index_of(n));
                let bones = [a?, b?, c?];
                bones.iter().all(|&b| b < rest.len()).then_some(bones)
            })
            .min_by(|a, b| {
                let far =
                    |bones: &[usize; 3]| rest[bones[0]].translation.distance_squared(pivot_in_body);
                far(a).total_cmp(&far(b))
            });
        let mut leg_radii = [0.0; 2];
        if let Some(bones) = bones {
            let hip = rest[bones[0]].translation;
            let out = pivot_in_body - hip;
            let out = Vec3::new(out.x, 0.0, out.z).normalize_or_zero();
            rod.out = turn * out;
            let points = bones.map(|b| to_socket(&at, rest[b].translation));
            let hilt = [LEVER_LEAST.min(rod.length), rod.length].map(|d| pivot + along * d);
            for part in 0..2 {
                let (a, b) = closest(hilt, [points[part], points[part + 1]]);
                leg_radii[part] =
                    (a.distance(b) - rod.radius - CLEARANCE).clamp(0.0, LEG_RADIUS_MOST);
            }
        }
        Some(Self {
            root,
            socket: *joints.get(socket)?,
            leg: bones.map(|bones| bones.map(|b| joints[b])),
            leg_radii,
            base,
            rod,
            down: turn * Vec3::NEG_Y,
            swing: None,
            was_stowed: true,
        })
    }

    /// The resting way with the world's down now at `down` in the socket's
    /// frame.
    fn rest_now(&self, down: Vec3) -> Vec3 {
        let tilt = self.down.angle_between(down);
        let (from, to) = TILT_FADE;
        let share = TILT_SHARE * (1.0 - ((tilt - from) / (to - from)).clamp(0.0, 1.0));
        if share <= 0.0 {
            return self.rod.rest;
        }
        let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(self.down, down), share);
        (turn * self.rod.rest).normalize()
    }

    /// The holster point with the hilt turned to `along` about its pivot.
    fn posed(&self, along: Vec3) -> Transform {
        let turn = Quat::from_rotation_arc(self.rod.rest, along);
        Transform {
            translation: self.rod.pivot + turn * (self.base.translation - self.rod.pivot),
            rotation: (turn * self.base.rotation).normalize(),
            scale: self.base.scale,
        }
    }
}

/// `p`, a point of the body, in the frame of its joint `socket`.
fn to_socket(socket: &Transform, p: Vec3) -> Vec3 {
    let scale = socket.scale.abs().max(Vec3::splat(1e-4));
    (socket.rotation.inverse() * (p - socket.translation)) / scale
}

/// Swings every stowed lightsaber near a camera, and puts the others where
/// the game holds them. Runs after the bodies are posed and their weapons
/// stowed.
pub fn sway_holsters(
    time: Res<Time>,
    game: Res<viewer::state::Game>,
    cutscene: Res<viewer::state::CutsceneState>,
    mut sways: Query<(Entity, &mut HolsterSway)>,
    bodies: Query<(&SkinnedBody, &Transform), Without<HolsterSway>>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut places: Query<&mut Transform, Without<SkinnedBody>>,
) {
    if sways.is_empty() {
        return;
    }
    // A scene that holds cloth still holds the hilts still too.
    let on = game.menu.gameplay.holster_physics && !cutscene.cloth_off;
    for (point, mut sway) in &mut sways {
        let sway = &mut *sway;
        let body = bodies.get(sway.root).ok();
        let stowed = body.is_some_and(|(body, _)| body.stowed);
        let just_put = stowed && !sway.was_stowed;
        sway.was_stowed = stowed;
        let near = |at: Vec3| {
            cameras
                .iter()
                .any(|c| c.translation().distance_squared(at) < RANGE * RANGE)
        };
        let next = match body {
            Some((_, root)) if on && stowed && near(root.translation) => {
                swung(sway, root, &places, time.delta_secs(), just_put)
            }
            _ => None,
        };
        if next.is_none() {
            sway.swing = None;
        }
        let next = next.unwrap_or(sway.base);
        if let Ok(mut place) = places.get_mut(point) {
            place.set_if_neq(next);
        }
    }
}

/// Steps one hilt and says where its holster point is now.
fn swung(
    sway: &mut HolsterSway,
    root: &Transform,
    places: &Query<&mut Transform, Without<SkinnedBody>>,
    dt: f32,
    just_put: bool,
) -> Option<Transform> {
    let socket = *places.get(sway.socket).ok()?;
    let mut legs = [Capsule {
        ends: [Vec3::ZERO; 2],
        radius: 0.0,
    }; 2];
    let mut count = 0;
    if let Some(leg) = sway.leg {
        let mut points = [Vec3::ZERO; 3];
        for (point, joint) in points.iter_mut().zip(leg) {
            *point = to_socket(&socket, places.get(joint).ok()?.translation);
        }
        for part in 0..2 {
            if sway.leg_radii[part] > 0.0 {
                legs[count] = Capsule {
                    ends: [points[part], points[part + 1]],
                    radius: sway.leg_radii[part],
                };
                count += 1;
            }
        }
    }
    let turn = root.rotation * socket.rotation;
    let at = Moment {
        dt,
        pivot: root.transform_point(socket.transform_point(sway.rod.pivot)),
        turn,
        rest: sway.rest_now(turn.inverse() * Vec3::NEG_Y),
        legs: &legs[..count],
    };
    if !at.pivot.is_finite() || !at.rest.is_finite() {
        return None;
    }
    let along = match &mut sway.swing {
        Some(swing) if !swing.stale(&at) => {
            swing.step(&sway.rod, &at);
            swing.along
        }
        swing => swing.insert(Swing::new(&sway.rod, &at, just_put)).along,
    };
    Some(sway.posed(along))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn rod() -> Rod {
        Rod {
            pivot: Vec3::new(0.2, 1.0, 0.0),
            rest: Vec3::NEG_Y,
            length: 0.25,
            radius: 0.02,
            out: Vec3::X,
            damping: 1.0,
        }
    }

    fn at(pivot: Vec3, legs: &[Capsule]) -> Moment<'_> {
        Moment {
            dt: DT,
            pivot,
            turn: Quat::IDENTITY,
            rest: Vec3::NEG_Y,
            legs,
        }
    }

    #[test]
    fn a_hilt_is_measured_along_its_blade() {
        let ring = |y: f32| {
            (0..8).map(move |i| {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                Vec3::new(0.02 * a.cos() + 0.1, y, 0.02 * a.sin())
            })
        };
        let points: Vec<Vec3> = ring(-0.1).chain(ring(0.2)).collect();
        for blade in [Some((Vec3::new(0.1, 0.2, 0.0), Vec3::Y)), None] {
            let shape = HiltShape::of(&points, blade).unwrap();
            assert!(shape.ends[0].abs_diff_eq(Vec3::new(0.1, -0.1, 0.0), 1e-4));
            assert!(shape.ends[1].abs_diff_eq(Vec3::new(0.1, 0.2, 0.0), 1e-4));
            assert!((shape.radius - 0.02).abs() < 1e-4);
        }
        assert!(HiltShape::of(&[], None).is_none());
        assert!(HiltShape::of(&[Vec3::ONE], None).is_none());
    }

    #[test]
    fn a_hilt_on_a_still_or_steadily_moving_body_hangs_at_rest() {
        for speed in [0.0, 6.0] {
            let rod = rod();
            let mut swing = Swing::new(&rod, &at(Vec3::ZERO, &[]), false);
            for i in 1..300 {
                swing.step(&rod, &at(Vec3::Z * (speed * DT * i as f32), &[]));
                assert!(swing.along.angle_between(rod.rest) < 0.01, "{speed}");
            }
        }
    }

    #[test]
    fn a_start_leaves_the_hilt_behind_and_it_comes_back() {
        let rod = rod();
        let mut swing = Swing::new(&rod, &at(Vec3::ZERO, &[]), false);
        let mut z = 0.0;
        let mut back: f32 = 0.0;
        for i in 0..240 {
            z += (i as f32 * DT * 20.0).min(6.0) * DT;
            swing.step(&rod, &at(Vec3::Z * z, &[]));
            back = back.min(swing.along.z);
            assert!((swing.along.length() - 1.0).abs() < 1e-3);
        }
        assert!(back < -0.05, "it trails the start: {back}");
        assert!(back > -(CONE + 0.01).sin(), "it stays in its cone: {back}");
        assert!(swing.along.angle_between(rod.rest) < 0.01);
    }

    #[test]
    fn a_start_within_one_frame_swings_the_hilt_alike_at_any_frame_rate() {
        let rod = rod();
        for rate in [30.0, 60.0, 144.0] {
            let dt = 1.0 / rate;
            let mut swing = Swing::new(&rod, &at(Vec3::ZERO, &[]), false);
            let (mut z, mut most) = (0.0, 0.0_f32);
            for i in 0..rate as i32 {
                if i > 3 {
                    z += 6.0 * dt;
                }
                swing.step(
                    &rod,
                    &Moment {
                        dt,
                        ..at(Vec3::Z * z, &[])
                    },
                );
                most = most.max(swing.along.angle_between(rod.rest).to_degrees());
            }
            assert!((5.0..16.0).contains(&most), "{rate}: {most} degrees");
        }
    }

    /// A body whose place changes only on the simulation's 40 ticks a second
    /// moves in jerks at higher frame rates, and its hilt must not rattle.
    #[test]
    fn a_body_moved_in_ticks_does_not_rattle_its_hilt() {
        let rod = rod();
        for rate in [60.0, 75.0, 144.0, 240.0, 360.0] {
            let dt = 1.0 / rate;
            let mut swing = Swing::new(&rod, &at(Vec3::ZERO, &[]), false);
            for i in 1..(rate as i32 * 4) {
                let z = (i as f32 * dt * 40.0).floor() / 40.0 * 6.0;
                swing.step(
                    &rod,
                    &Moment {
                        dt,
                        ..at(Vec3::Z * z, &[])
                    },
                );
                if i > rate as i32 {
                    let off = swing.along.angle_between(rod.rest).to_degrees();
                    assert!(off < 3.0, "{rate}: {off} degrees");
                }
            }
        }
    }

    #[test]
    fn a_shaken_hilt_stays_in_its_cone_at_any_frame_rate() {
        let rod = rod();
        for rate in [20.0, 60.0, 144.0, 360.0] {
            let dt = 1.0 / rate;
            let mut swing = Swing::new(&rod, &at(Vec3::ZERO, &[]), true);
            for i in 1..2000 {
                let t = i as f32 * dt;
                let pivot = Vec3::new((t * 9.0).sin(), (t * 7.0).cos(), (t * 11.0).sin()) * 0.4;
                swing.step(
                    &rod,
                    &Moment {
                        dt,
                        ..at(pivot, &[])
                    },
                );
                let (off, limit, _) = cone(swing.along, rod.rest, rod.out);
                assert!(off <= limit + 2e-3, "{rate}: {off} past {limit}");
                assert!(
                    swing.along.x > -(CONE_IN + 2e-3).sin(),
                    "{rate}: into the leg"
                );
            }
        }
    }

    #[test]
    fn a_leg_pushes_the_hilt_out_and_holds_it_still() {
        let rod = rod();
        // The thigh reaches 1 cm past where the resting hilt's side is.
        let leg = [Capsule {
            ends: [Vec3::new(0.09, 1.0, 0.0), Vec3::new(0.09, 0.5, 0.0)],
            radius: 0.10,
        }];
        let mut swing = Swing::new(&rod, &at(Vec3::ZERO, &leg), false);
        let mut last = swing.along;
        for i in 0..300 {
            swing.step(&rod, &at(Vec3::ZERO, &leg));
            if i > 200 {
                assert!(swing.along.distance(last) < 1e-3, "it trembles");
            }
            last = swing.along;
        }
        assert!(swing.along.x > 0.02, "pushed out: {:?}", swing.along);
        let hilt = [LEVER_LEAST, rod.length].map(|d| rod.pivot + swing.along * d);
        let (a, b) = closest(hilt, leg[0].ends);
        assert!(a.distance(b) > leg[0].radius + rod.radius - 2e-3);
    }

    #[test]
    fn a_teleport_or_a_snap_turn_starts_again() {
        let rod = rod();
        let swing = Swing::new(&rod, &at(Vec3::ZERO, &[]), false);
        assert!(!swing.stale(&at(Vec3::Z * 0.2, &[])));
        assert!(swing.stale(&at(Vec3::Z * 3.0, &[])));
        assert!(swing.stale(&Moment {
            turn: Quat::from_rotation_y(2.0),
            ..at(Vec3::ZERO, &[])
        }));
        assert!(swing.stale(&Moment {
            dt: 1.0,
            ..at(Vec3::ZERO, &[])
        }));
    }

    #[test]
    fn the_nearest_points_of_two_segments() {
        let (a, b) = closest(
            [Vec3::ZERO, Vec3::X],
            [Vec3::new(0.5, 1.0, -1.0), Vec3::new(0.5, 1.0, 1.0)],
        );
        assert!(a.abs_diff_eq(Vec3::X * 0.5, 1e-5));
        assert!(b.abs_diff_eq(Vec3::new(0.5, 1.0, 0.0), 1e-5));
        // Side by side, and a segment with no length.
        let (a, b) = closest([Vec3::ZERO, Vec3::X], [Vec3::Y, Vec3::new(1.0, 1.0, 0.0)]);
        assert!((a.distance(b) - 1.0).abs() < 1e-5);
        let (a, b) = closest([Vec3::ZERO, Vec3::X], [Vec3::new(2.0, 0.0, 0.0); 2]);
        assert!((a.distance(b) - 1.0).abs() < 1e-5);
    }
}
