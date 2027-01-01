//! The ragdolls' world: their bodies and joints, the level's faces near
//! them, and the drives that pull them toward their targets.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use glam::{Mat3, Quat, Vec3};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::partitioning::TraversalAction;
use rapier3d::prelude::*;

use crate::ragdoll::Frame;
use crate::ragdoll::body::{Joint, JointKind, Part, Solid, Template};

/// The physics step (s): 120 a second.
const STEP: f32 = 1.0 / 120.0;
/// At most this many steps per call: a long hitch slows the ragdolls
/// instead of piling up steps.
const MAX_STEPS: u32 = 6;
const GRAVITY: f32 = 9.81;
/// How quickly the drives close a gap (s): the time constant of the pull
/// toward the target, on top of moving as it moves.
const HOLD_TIME: f32 = 0.045;
const TONE_TIME: f32 = 0.05;
/// Ball joints swinging further than this (degrees) hold their twist
/// softly (`wide`).
const WIDE_CONE: f32 = 40.0;
/// How quickly a joint twisted past its limit is turned back (s), and by
/// how much (radians) it may be past before it is: a hard stop chatters
/// against the floor.
const TWIST_TIME: f32 = 0.12;
const TWIST_SLACK: f32 = 0.03;
/// The share of the velocity gap a drive at full strength closes each
/// step: below one half the pull settles without ringing.
const GAIN: f32 = 0.4;
/// The strongest turn a joint's muscle makes at full tone (N·m): anything
/// harder bends the joint.
const MAX_TORQUE: f32 = 450.0;
/// The strongest pull of the hold at full strength (m/s² of change,
/// times a body's mass).
const MAX_HOLD: f32 = 120.0;
/// The fastest a body is thrown (m/s): across, and up or down.
const MAX_THROW: (f32, f32) = (5.0, 3.5);
/// The level's friction and bounce (a body's own come from its material).
const FRICTION: f32 = 0.85;
const BOUNCE: f32 = 0.05;
/// Moving bodies lose speed to the air and their own floppiness.
const LINEAR_DAMPING: f32 = 0.05;
const ANGULAR_DAMPING: f32 = 0.6;
/// The smallest share of a body's largest inertia that it keeps about any
/// axis. A krayt dragon has a capsule 10 m long and 0.6 m across. Such a
/// capsule spins about its own axis far more freely than end over end.
/// The joint solver then blows the body apart within a second of free fall
/// (issue 558).
const ROUNDEST: f32 = 0.25;
/// A level face's `user_data`: no ragdoll's.
const LEVEL: u128 = u128::MAX;
/// Half the thickness of a ground patch, in metres.
const SLAB_DEPTH: f32 = 2.0;
/// A ground patch's `user_data` tag (bit 126 set, bit 127 clear).
const GROUND_PATCH_TAG: u128 = 1 << 126;
/// An unowned ground patch's `user_data` (collides with every ragdoll).
const GROUND_PATCH_UNOWNED: u128 = GROUND_PATCH_TAG | (1 << 125);

#[inline]
fn is_ground_patch(user_data: u128) -> bool {
    (user_data >> 126) == 1
}

#[inline]
fn is_owned_ground_patch(user_data: u128) -> bool {
    is_ground_patch(user_data) && user_data != GROUND_PATCH_UNOWNED
}

#[inline]
fn patch_user_data(owner: Option<Id>) -> u128 {
    match owner {
        Some(id) => GROUND_PATCH_TAG | (id.0 as u128),
        None => GROUND_PATCH_UNOWNED,
    }
}
/// A ragdoll let go (no hold) none of whose bodies moves farther than this (metres,
/// radians) in `SETTLE` seconds is put to sleep: it has come to rest. By
/// place, not speed: a joint at its limit and the floor push against each
/// other at a standstill.
const STILL: (f32, f32) = (0.01, 0.05);
const SETTLE: f32 = 0.4;
/// A ragdoll let go and slower than this (m/s, every body) is all but down: its
/// damping rises to `RESTING_DAMPING` so it stops chattering on the floor.
const SLOW: f32 = 0.25;
const RESTING_DAMPING: (f32, f32) = (5.0, 12.0);
/// A ragdoll let go that has been that slow this long (s) is put to sleep
/// however it creeps: a limb whose joint is held at its limit against the
/// floor can roll on for ever, a little too fast to count as still.
const SLOW_FOR: f32 = 1.5;
/// A ragdoll touching one that falls asleep sleeps with it only when its
/// muscles are fully let go and it has been all but down this long (s). A
/// dying body can stand still for a moment, and asleep it would stand for
/// ever.
const SLOW_FOR_TOGETHER: f32 = 0.5;
/// A ragdoll let go is put to sleep after this long (s) whatever it does.
/// A body whose light parts hang on much heavier ones can shake on the
/// floor for ever: Kashyyyk's Czerka defense turrets did, and each one cost
/// a physics step every frame for as long as its wreck lay there.
const LIMP_AT_MOST: f32 = 6.0;
/// The fastest a body turns when its animation lets it go (rad/s).
const MOST_SPIN: f32 = 12.0;

/// How strongly a ragdoll follows its targets: `hold` pulls each body to
/// its target in the world, `tone` turns each toward its target about its
/// parent (0 to 1 each).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Muscles {
    pub hold: f32,
    pub tone: f32,
}

impl Muscles {
    pub const LIMP: Muscles = Muscles {
        hold: 0.0,
        tone: 0.0,
    };

    /// Active-ragdoll muscle relaxation schedule for a defeated actor.
    ///
    /// Brief initial hold (`0.0..0.18 s`) carries the opening stagger of the
    /// death clip, while joint muscle tone fades out over `0.0..0.35 s` so
    /// the body collapses naturally into full limp physics.
    pub fn death_schedule(elapsed: f32) -> Muscles {
        let t = elapsed.max(0.0);
        let hold = if t >= 0.18 {
            0.0
        } else {
            0.55 * (1.0 - t / 0.18)
        };
        let tone = if t >= 0.35 {
            0.0
        } else {
            0.45 * (1.0 - t / 0.35)
        };
        Muscles { hold, tone }
    }
}

/// A body's mass (kg) and its inertia about its centre. The inertia is
/// kept twice. The drives use it as a matrix in the body's frame, and
/// Rapier takes it as mass properties. A box has a box's inertia. A
/// capsule has the inertia of a cylinder as long as the whole capsule. No
/// axis has less than `ROUNDEST` of the largest inertia.
#[derive(Debug, Clone, Copy)]
struct Mass {
    mass: f32,
    inertia: Mat3,
    props: MassProperties,
}

impl Mass {
    fn of(mass: f32, solid: &Solid) -> Mass {
        let (principal, frame) = match *solid {
            Solid::Capsule {
                ends: [a, b],
                radius,
            } => {
                let length = a.distance(b) + 2.0 * radius;
                let across = mass * (length * length / 12.0 + radius * radius / 4.0);
                let along = mass * radius * radius / 2.0;
                let axis = (b - a).try_normalize().unwrap_or(Vec3::Z);
                (
                    Vec3::new(along, across, across),
                    Quat::from_rotation_arc(Vec3::X, axis),
                )
            }
            Solid::Cuboid { turn, half, .. } => {
                let size = half * 2.0;
                let squared = size * size;
                let own = Vec3::new(
                    squared.y + squared.z,
                    squared.x + squared.z,
                    squared.x + squared.y,
                ) * (mass / 12.0);
                (own, turn)
            }
        };
        let principal = principal.max(Vec3::splat(principal.max_element() * ROUNDEST));
        let turn = Mat3::from_quat(frame);
        Mass {
            mass,
            inertia: turn * Mat3::from_diagonal(principal) * turn.transpose(),
            props: MassProperties::with_principal_inertia_frame(
                vector(solid.centre()),
                mass,
                vector(principal),
                rotation(frame),
            ),
        }
    }

    /// The impulse that changes its spin by `spin` (world) turned so.
    fn turning(&self, rotation: Quat, spin: Vec3) -> Vec3 {
        rotation * (self.inertia * (rotation.inverse() * spin))
    }

    /// Its inertia about `axis` (world, unit) turned so.
    fn about(&self, rotation: Quat, axis: Vec3) -> f32 {
        let local = rotation.inverse() * axis;
        local.dot(self.inertia * local).max(1e-5)
    }
}

/// The inertia two bodies share about `axis` turned against each other.
fn shared(a: (&Mass, Quat), b: (&Mass, Quat), axis: Vec3) -> f32 {
    let (a, b) = (a.0.about(a.1, axis), b.0.about(b.1, axis));
    a * b / (a + b)
}

/// A ragdoll in a world.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u32);

struct Ragdoll {
    template: Arc<Template>,
    bodies: Vec<RigidBodyHandle>,
    masses: Vec<Mass>,
    /// Each body's target (world) and the target's linear and angular
    /// velocity, and when they were set (s).
    targets: Vec<Frame>,
    moving: Vec<(Vec3, Vec3)>,
    targets_at: Option<f64>,
    /// The velocity it was spawned with, and whether it has since been set
    /// moving as its animation moves.
    spawned: Vec3,
    launched: bool,
    muscles: Muscles,
    /// Since when it has lain still: how long (s), and where it was then.
    still_for: Option<f32>,
    still_places: Vec<Frame>,
    /// How long it has been all but down (s).
    slow_for: f32,
    /// How long it has been let go and awake (s).
    limp_for: f32,
    /// The speed that each part lately fell with (m/s).
    fell: Vec<f32>,
    /// Each part's joint to its parent, while the joint holds.
    joints: Vec<Option<ImpulseJointHandle>>,
    /// Each part's joint as it was hung, after `eased`.
    hung: Vec<Option<Joint>>,
    /// The parts cut off the body (bit per part): limp, and touching what
    /// they were cut from.
    cut_off: u64,
    /// Whether an animation moves the body, all but its cut off parts
    /// ([`World::puppet`]).
    puppet: bool,
}

impl Ragdoll {
    fn cut(&self, part: usize) -> bool {
        self.cut_off & 1 << part != 0
    }

    /// The uppermost part that still hangs together with `part`.
    fn piece_of(&self, mut part: usize) -> usize {
        while self.joints[part].is_some()
            && let Some(up) = self.template.parts[part].parent
        {
            part = up;
        }
        part
    }
}

/// Persistent scratch buffers reused across `World::spawn`, `World::drive`,
/// and `World::step` to avoid per-step heap allocations.
#[derive(Default)]
struct WorldScratch {
    joined: Vec<Frame>,
    kept: Vec<Frame>,
    places: Vec<Frame>,
    slept: Vec<usize>,
    touching: Vec<usize>,
    pulls: Vec<(usize, usize, Vec3)>,
    drive_state: Vec<Option<(Frame, Vec3, Vec3)>>,
    drive_pushes: Vec<Vec3>,
}

/// A part that falls slower than this (m/s) lands without a [`Landing`].
const LANDS_AT: f32 = 1.2;
/// What is left of the speed that a part lately fell with after each step.
/// Half of it is gone after a fifth of a second.
const FORGETS_FALL: f32 = 0.971;
/// At most this many landings wait to be taken.
const MAX_LANDINGS: usize = 64;

/// A part of a ragdoll that fell on the floor, or on another ragdoll.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landing {
    pub id: Id,
    /// The uppermost part of the piece it belongs to. This is the root for the
    /// body, and the part at the cut for a piece that was cut off.
    pub piece: usize,
    /// The mass of the part alone (kg).
    pub mass: f32,
    /// Where it was (world).
    pub at: Vec3,
    /// How fast it fell (m/s).
    pub speed: f32,
}

/// Ragdolls and the level they fall in.
pub struct World {
    physics: PhysicsWorld,
    ragdolls: Vec<Option<Ragdoll>>,
    /// The level's faces taken in so far, by their key.
    faces: BTreeSet<u32>,
    /// Handles of the level `TriMesh` colliders stored in `physics.colliders`.
    level_colliders: Vec<ColliderHandle>,
    /// Ground patch colliders keyed by their patch key so they can be removed.
    ground_patches: BTreeMap<u32, ColliderHandle>,
    /// Time not stepped yet (s).
    behind: f32,
    /// Landings that nobody has taken yet.
    landings: Vec<Landing>,
    scratch: WorldScratch,
}

impl Default for World {
    fn default() -> World {
        World::new()
    }
}

/// Which pairs collide: a ragdoll's own parts only as its template says.
struct Touching<'a>(&'a [Option<Ragdoll>]);

impl PhysicsHooks for Touching<'_> {
    fn filter_contact_pair(&self, context: &PairFilterContext) -> Option<SolverFlags> {
        let data = |handle| context.colliders.get(handle).map_or(LEVEL, |c| c.user_data);
        let (a, b) = (data(context.collider1), data(context.collider2));
        if is_ground_patch(a) || is_ground_patch(b) {
            let (patch, other) = if is_ground_patch(a) { (a, b) } else { (b, a) };
            if other == LEVEL || is_ground_patch(other) {
                return None;
            }
            if patch == GROUND_PATCH_UNOWNED {
                return Some(SolverFlags::COMPUTE_RIGID_IMPULSES);
            }
            let owner_slot = (patch & ((1u128 << 64) - 1)) as usize;
            let ragdoll_slot = (other >> 8) as usize;
            return (owner_slot == ragdoll_slot).then_some(SolverFlags::COMPUTE_RIGID_IMPULSES);
        }
        if a == LEVEL || b == LEVEL || a >> 8 != b >> 8 {
            return Some(SolverFlags::COMPUTE_RIGID_IMPULSES);
        }
        let ragdoll = self.0.get((a >> 8) as usize)?.as_ref()?;
        let (a, b) = ((a & 0xff) as usize, (b & 0xff) as usize);
        // A puppet would throw a part that starts inside it far away.
        if ragdoll.puppet && ragdoll.cut(a) != ragdoll.cut(b) {
            return None;
        }
        (ragdoll.cut(a) != ragdoll.cut(b) || ragdoll.template.touches(a, b))
            .then_some(SolverFlags::COMPUTE_RIGID_IMPULSES)
    }
}

fn vector(v: Vec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

fn vec3(v: Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn rotation(q: Quat) -> Rotation {
    Rotation::from_xyzw(q.x, q.y, q.z, q.w)
}

fn quat(q: Rotation) -> Quat {
    Quat::from_xyzw(q.x, q.y, q.z, q.w)
}

fn pose(frame: Frame) -> Pose {
    Pose::from_parts(vector(frame.translation), rotation(frame.rotation))
}

fn frame(pose: &Pose) -> Frame {
    Frame::new(vec3(pose.translation), quat(pose.rotation))
}

/// The turn from `from` to `to` as a scaled axis (radians), the shorter
/// way.
fn turn(from: Quat, to: Quat) -> Vec3 {
    let mut delta = to * from.inverse();
    if delta.w < 0.0 {
        delta = -delta;
    }
    let (axis, angle) = delta.to_axis_angle();
    if angle.is_finite() {
        axis * angle
    } else {
        Vec3::ZERO
    }
}

impl World {
    pub fn new() -> World {
        let mut physics = PhysicsWorld::new();
        physics.gravity = Vector::new(0.0, 0.0, -GRAVITY);
        physics.integration_parameters.dt = STEP;
        physics.integration_parameters.num_solver_iterations = 8;
        World {
            physics,
            ragdolls: Vec::new(),
            faces: BTreeSet::new(),
            level_colliders: Vec::new(),
            ground_patches: BTreeMap::new(),
            behind: 0.0,
            landings: Vec::new(),
            scratch: WorldScratch::default(),
        }
    }

    /// Takes in the level's faces (world space), each with a key (its
    /// brush): faces under a key taken in by an earlier call are skipped.
    /// One fixed mesh of them.
    pub fn add_faces(&mut self, faces: impl IntoIterator<Item = (u32, [Vec3; 3])>) {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut added = BTreeSet::new();
        for (key, corners) in faces {
            if self.faces.contains(&key) {
                continue;
            }
            added.insert(key);
            let first = vertices.len() as u32;
            vertices.extend(corners.map(vector));
            indices.push([first, first + 1, first + 2]);
        }
        self.faces.extend(added);
        if indices.is_empty() {
            return;
        }
        let flags = TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED;
        if let Ok(mesh) = ColliderBuilder::trimesh_with_flags(vertices, indices, flags) {
            let mesh = mesh
                .friction(FRICTION)
                .restitution(BOUNCE)
                .user_data(LEVEL)
                .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS);
            let handle = self.physics.insert_collider(mesh, None);
            self.level_colliders.push(handle);
        }
    }

    /// A ragdoll of `template`, with every body moving at `velocity`. Its
    /// bodies start where `places` puts them (world, by part). They are
    /// then moved to meet at their joints (`joined`). The whole body is
    /// lifted onto the floor when the root starts under it (`lifted`).
    /// Every body is kept on the root's side of the level's faces
    /// (`kept_near`).
    ///
    /// A `settled` ragdoll died before it was seen. It lies as its dead
    /// clip has it, and it is neither lifted nor kept near. A part that
    /// starts in the ground stays there (`buried`), because the ground
    /// holds it. The other parts sag onto the floor. The krayt dragon's
    /// dead clip lays it on its belly. The middle of its chest is then
    /// 0.8 m under the Dune Sea's sand, and its right legs are deeper. When
    /// the level threw those parts out, or when the body was lifted clear
    /// by 2.8 m and dropped, the corpse ended up humped and 2 m from where
    /// it lay (issue 558).
    pub fn spawn(
        &mut self,
        template: Arc<Template>,
        places: &[Frame],
        velocity: Vec3,
        settled: bool,
    ) -> Id {
        joined_into(&template, places, &mut self.scratch.joined);
        let places = if settled {
            self.scratch.joined.as_slice()
        } else {
            self.scratch.kept.clear();
            self.scratch.kept.extend_from_slice(&self.scratch.joined);
            lifted_in_place(
                &self.physics.colliders,
                &self.level_colliders,
                &template,
                &mut self.scratch.kept,
            );
            kept_near_in_place(
                &self.physics.colliders,
                &self.level_colliders,
                &template,
                &mut self.scratch.kept,
            );
            self.scratch.kept.as_slice()
        };
        let (friction, bounce) = template.material.surface();
        let top = template
            .parts
            .iter()
            .zip(places)
            .map(|(part, place)| place.point(part.solid.centre()).z)
            .fold(f32::MIN, f32::max);
        let slot = self
            .ragdolls
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.ragdolls.len());
        let mut bodies: Vec<RigidBodyHandle> = Vec::with_capacity(template.parts.len());
        let mut masses = Vec::with_capacity(template.parts.len());
        let mut joints = Vec::with_capacity(template.parts.len());
        let mut hung = Vec::with_capacity(template.parts.len());
        for (index, (part, place)) in template.parts.iter().zip(places).enumerate() {
            let held = settled && self.buried(part, *place, top);
            let body = if held {
                RigidBodyBuilder::fixed()
            } else {
                RigidBodyBuilder::dynamic()
            };
            let body = body
                .pose(pose(*place))
                .linvel(vector(thrown(velocity)))
                .linear_damping(LINEAR_DAMPING)
                .angular_damping(ANGULAR_DAMPING)
                .ccd_enabled(index == 0 || velocity.length_squared() > 25.0);
            let part_mass = part.mass * template.mass;
            let (shape, at) = match part.solid {
                Solid::Capsule {
                    ends: [a, b],
                    radius,
                } => (
                    ColliderBuilder::capsule_from_endpoints(vector(a), vector(b), radius),
                    pose(Frame::IDENTITY),
                ),
                Solid::Cuboid { centre, turn, half } => (
                    ColliderBuilder::cuboid(half.x, half.y, half.z),
                    pose(Frame::new(centre, turn)),
                ),
            };
            let mass = Mass::of(part_mass, &part.solid);
            // Rapier takes a collider's mass properties in the collider's
            // own frame.
            let collider = shape
                .position(at)
                .mass_properties(mass.props.transform_by(&at.inverse()))
                .friction(friction)
                .restitution(bounce)
                .user_data((slot as u128) << 8 | index as u128)
                .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS);
            let (handle, _) = self.physics.insert(body, collider);
            masses.push(mass);
            let joint = part
                .parent
                .zip(part.joint)
                .map(|(parent, joint)| eased(joint, (places[parent], *place)));
            hung.push(joint);
            if let (Some(parent), Some(joint)) = (part.parent, joint) {
                let data = match joint.kind {
                    JointKind::Ball { cone, twist } => {
                        let ball = GenericJointBuilder::new(JointAxesMask::LOCKED_SPHERICAL_AXES)
                            .coupled_axes(JointAxesMask::ANG_Y | JointAxesMask::ANG_Z)
                            .limits(JointAxis::AngY, [0.0, cone])
                            .limits(JointAxis::AngZ, [0.0, cone]);
                        if wide(cone) {
                            ball
                        } else {
                            ball.limits(JointAxis::AngX, [-twist, twist])
                        }
                    }
                    JointKind::Hinge { max } => {
                        GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
                            .limits(JointAxis::AngX, [0.0, max])
                    }
                };
                let data = data
                    .local_frame1(pose(joint.on_parent))
                    .local_frame2(pose(joint.on_child))
                    .contacts_enabled(false)
                    .build();
                joints.push(Some(self.physics.insert_impulse_joint(
                    bodies[parent],
                    handle,
                    data,
                )));
            } else {
                joints.push(None);
            }
            bodies.push(handle);
        }
        let ragdoll = Ragdoll {
            targets: places.to_vec(),
            moving: vec![(thrown(velocity), Vec3::ZERO); places.len()],
            targets_at: None,
            spawned: thrown(velocity),
            launched: false,
            template,
            bodies,
            masses,
            muscles: Muscles::LIMP,
            still_for: None,
            still_places: Vec::with_capacity(places.len()),
            slow_for: 0.0,
            limp_for: 0.0,
            fell: vec![0.0; places.len()],
            joints,
            hung,
            cut_off: 0,
            puppet: false,
        };
        if slot == self.ragdolls.len() {
            self.ragdolls.push(Some(ragdoll));
        } else {
            self.ragdolls[slot] = Some(ragdoll);
        }
        Id(slot as u32)
    }

    /// Whether a part at `place` (world) dips under the floor beneath it.
    /// It does when an upward face lies between its lowest point and `top`,
    /// the body's highest point.
    fn buried(&self, part: &Part, place: Frame, top: f32) -> bool {
        let under = place
            .point(part.solid.centre())
            .with_z(lowest(&part.solid, place));
        let mut hit = false;
        visit_crossings(
            &self.physics.colliders,
            &self.level_colliders,
            under,
            under.with_z(top.max(under.z + 1e-3)),
            |_, corners| {
                if faces_up(corners) {
                    hit = true;
                    return false;
                }
                true
            },
        );
        hit
    }

    /// Where each of the ragdoll's bodies should be at `seconds` (world, by
    /// part), and how strongly it follows: their velocities are taken from
    /// the last targets set.
    pub fn drive(&mut self, id: Id, targets: &[Frame], muscles: Muscles, seconds: f64) {
        let World {
            physics,
            ragdolls,
            scratch,
            ..
        } = self;
        let Some(ragdoll) = ragdolls.get_mut(id.0 as usize).and_then(Option::as_mut) else {
            return;
        };
        joined_into(&ragdoll.template, targets, &mut scratch.joined);
        let targets = scratch.joined.as_slice();
        if let Some(was) = ragdoll.targets_at {
            let dt = (seconds - was) as f32;
            if dt > 1e-4 {
                for ((moving, old), new) in
                    ragdoll.moving.iter_mut().zip(&ragdoll.targets).zip(targets)
                {
                    *moving = (
                        (new.translation - old.translation) / dt,
                        turn(old.rotation, new.rotation) / dt,
                    );
                }
            }
        }
        ragdoll.targets.clear();
        ragdoll.targets.extend_from_slice(targets);
        let first_velocities = ragdoll.targets_at.is_some() && !ragdoll.launched;
        ragdoll.targets_at = Some(seconds);
        if first_velocities {
            ragdoll.launched = true;
            launch(&mut physics.bodies, ragdoll);
        }
        ragdoll.muscles = muscles;
        // Only the hold carries a body on: tone alone (a droid's locked
        // servos) leaves one at rest asleep.
        if muscles.hold > 0.0 {
            for &handle in &ragdoll.bodies {
                if physics.bodies.get(handle).is_some_and(|b| b.is_sleeping()) {
                    physics.wake_up(handle, true);
                }
            }
        }
    }

    /// Moves the ragdoll as its animation moves, in place of physics: each
    /// body is at its target (world, by part) at `seconds`. Parts that are
    /// cut off fall all the same. It lasts until [`World::let_go`].
    pub fn puppet(&mut self, id: Id, targets: &[Frame], seconds: f64) {
        let World {
            physics,
            ragdolls,
            scratch,
            ..
        } = self;
        let Some(ragdoll) = ragdolls.get_mut(id.0 as usize).and_then(Option::as_mut) else {
            return;
        };
        joined_into(&ragdoll.template, targets, &mut scratch.joined);
        let dt = ragdoll.targets_at.map_or(0.0, |was| (seconds - was) as f32);
        if dt > 1e-4 {
            for ((moving, old), new) in ragdoll
                .moving
                .iter_mut()
                .zip(&ragdoll.targets)
                .zip(&scratch.joined)
            {
                *moving = (
                    thrown((new.translation - old.translation) / dt),
                    turn(old.rotation, new.rotation) / dt,
                );
            }
        }
        ragdoll.targets.clone_from(&scratch.joined);
        ragdoll.targets_at = Some(seconds);
        ragdoll.muscles = Muscles::LIMP;
        // It gets its speed from the animation when it is let go.
        ragdoll.launched = true;
        let first = !std::mem::replace(&mut ragdoll.puppet, true);
        for (index, &handle) in ragdoll.bodies.iter().enumerate() {
            if ragdoll.cut(index) {
                continue;
            }
            let Some(body) = physics.bodies.get_mut(handle) else {
                continue;
            };
            if first {
                body.set_body_type(RigidBodyType::KinematicPositionBased, true);
            }
            let to = pose(ragdoll.targets[index]);
            body.set_position(to, true);
            body.set_next_kinematic_position(to);
        }
    }

    /// Lets a puppet fall, each body as fast as its animation moved it.
    pub fn let_go(&mut self, id: Id) {
        let Some(ragdoll) = self
            .ragdolls
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
        else {
            return;
        };
        if !std::mem::take(&mut ragdoll.puppet) {
            return;
        }
        let cut = ragdoll.cut_off;
        set_loose(&mut self.physics.bodies, ragdoll, |index| {
            cut & 1 << index == 0
        });
        ragdoll.still_for = None;
        ragdoll.slow_for = 0.0;
        ragdoll.limp_for = 0.0;
        for &handle in &ragdoll.bodies {
            self.physics.wake_up(handle, true);
        }
    }

    /// Adds a flat horizontal ground patch (two upward-facing triangles) at
    /// height `z` centered on `center_xy` with half-width `half_extent` under
    /// brush key `key`. Used as a local floor probe beneath a defeated actor
    /// when full level collision meshes are not loaded.
    pub fn add_ground_patch(&mut self, key: u32, center_xy: [f32; 2], z: f32, half_extent: f32) {
        self.add_ground_patch_for(key, center_xy, z, half_extent, None);
    }

    /// Adds a flat horizontal ground patch owned by `owner` (when `Some(id)`,
    /// only that ragdoll collides with it).
    pub fn add_ground_patch_for(
        &mut self,
        key: u32,
        center_xy: [f32; 2],
        z: f32,
        half_extent: f32,
        owner: Option<Id>,
    ) {
        let [x, y] = center_xy;
        self.add_ground_slab(key, Vec3::new(x, y, z), Vec3::Z, half_extent, owner);
    }

    /// Adds a flat ground patch through `at` that faces `up`, owned by
    /// `owner` as in [`World::add_ground_patch_for`].
    ///
    /// The patch is solid below, so a foot that starts a little under the
    /// floor is pushed back up.
    pub fn add_ground_slab(
        &mut self,
        key: u32,
        at: Vec3,
        up: Vec3,
        half_extent: f32,
        owner: Option<Id>,
    ) {
        if self.faces.contains(&key) {
            return;
        }
        let up = up.try_normalize().unwrap_or(Vec3::Z);
        let half = half_extent.max(0.5);
        let place = Frame::new(at - up * SLAB_DEPTH, Quat::from_rotation_arc(Vec3::Z, up));
        let slab = ColliderBuilder::cuboid(half, half, SLAB_DEPTH)
            .position(pose(place))
            .friction(FRICTION)
            .restitution(BOUNCE)
            .user_data(patch_user_data(owner))
            .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS);
        let handle = self.physics.insert_collider(slab, None);
        self.faces.insert(key);
        self.level_colliders.push(handle);
        self.ground_patches.insert(key, handle);
    }

    /// Removes a ground patch previously added under `key`, removing its
    /// collider, `level_colliders` entry, and `faces` entry.
    pub fn remove_ground_patch(&mut self, key: u32) {
        self.faces.remove(&key);
        if let Some(handle) = self.ground_patches.remove(&key) {
            self.level_colliders.retain(|&h| h != handle);
            self.physics.remove_collider(handle);
        }
    }

    /// Total number of colliders currently registered in the physics world.
    pub fn collider_count(&self) -> usize {
        self.physics.colliders.len()
    }

    /// Applies a clamped fatal-strike impulse (`impulse`, N·s, world space) at
    /// the center of `preferred_part` (falling back to the root part 0 if out
    /// of range).
    pub fn apply_fatal_impulse(&mut self, id: Id, impulse: Vec3, preferred_part: usize) {
        let mag = impulse.length();
        if !mag.is_finite() || mag <= 1e-4 {
            return;
        }
        let clamped = if mag > 600.0 {
            impulse * (600.0 / mag)
        } else {
            impulse
        };
        let Some(ragdoll) = self.ragdolls.get(id.0 as usize).and_then(Option::as_ref) else {
            return;
        };
        if ragdoll.bodies.is_empty() {
            return;
        }
        let part = if preferred_part < ragdoll.bodies.len() {
            preferred_part
        } else {
            0
        };
        let Some(body) = self.physics.bodies.get_mut(ragdoll.bodies[part]) else {
            return;
        };
        let point = vec3(body.translation());
        body.apply_impulse_at_point(vector(clamped), vector(point), true);
    }

    /// A blow: `impulse` (N·s, world) at `point` on part `part`.
    pub fn strike(&mut self, id: Id, part: usize, impulse: Vec3, point: Vec3) {
        let Some(ragdoll) = self.ragdolls.get(id.0 as usize).and_then(Option::as_ref) else {
            return;
        };
        if let Some(body) = ragdoll
            .bodies
            .get(part)
            .and_then(|&handle| self.physics.bodies.get_mut(handle))
        {
            body.apply_impulse_at_point(vector(impulse), vector(point), true);
        }
    }

    /// Cuts part `part` (and all that hangs on it) off the body: its joint
    /// goes, it goes limp, it touches what it was cut from, and it is sent
    /// off by `impulse` (N·s, world) at `point` with `spin` (N·m·s), as far
    /// on as that takes it in `ahead` (s: a cut seen late). False for the
    /// root, or a part already cut off or hanging from one.
    pub fn sever(
        &mut self,
        id: Id,
        part: usize,
        (impulse, point, spin): (Vec3, Vec3, Vec3),
        ahead: f32,
    ) -> bool {
        let Some(ragdoll) = self
            .ragdolls
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
        else {
            return false;
        };
        // A part already cut, or hanging from one, keeps its joint.
        if ragdoll.cut(part) {
            return false;
        }
        let Some(joint) = ragdoll.joints.get_mut(part).and_then(Option::take) else {
            return false;
        };
        self.physics.remove_impulse_joint(joint);
        // The parts below: those whose chain of parents reaches it.
        let parts = &ragdoll.template.parts;
        let mut loose = 0u64;
        for index in 0..parts.len() {
            let mut at = Some(index);
            while let Some(p) = at {
                if p == part {
                    loose |= 1 << index;
                    break;
                }
                at = parts[p].parent;
            }
        }
        ragdoll.cut_off |= loose;
        if ragdoll.puppet {
            set_loose(&mut self.physics.bodies, ragdoll, |index| {
                loose & 1 << index != 0
            });
        }
        let Some(body) = self.physics.bodies.get_mut(ragdoll.bodies[part]) else {
            return true;
        };
        body.apply_impulse_at_point(vector(impulse), vector(point), true);
        body.apply_torque_impulse(vector(spin), true);
        // The limb and all that hangs on it moved on together.
        let shift = vector(vec3(body.linvel()) * ahead);
        for (index, &handle) in ragdoll.bodies.iter().enumerate() {
            if loose & 1 << index != 0
                && let Some(body) = self.physics.bodies.get_mut(handle)
            {
                let to = body.translation() + shift;
                body.set_translation(to, true);
            }
        }
        true
    }

    /// Takes the ragdoll out of the world, its bodies and joints with it:
    /// its slot is free for the next.
    pub fn remove(&mut self, id: Id) {
        let Some(ragdoll) = self.ragdolls.get_mut(id.0 as usize).and_then(Option::take) else {
            return;
        };
        for handle in ragdoll.bodies {
            self.physics.remove_body(handle);
        }
        // Its slot may go to another ragdoll.
        self.landings.retain(|l| l.id != id);
    }

    /// Whether part `part` of the ragdoll is cut off its body.
    pub fn cut_off(&self, id: Id, part: usize) -> bool {
        self.ragdolls
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .is_some_and(|ragdoll| ragdoll.cut(part))
    }

    /// The parts whose joints to their parents were cut (bit per part).
    /// Each one is the first part of a piece that lies apart from the
    /// body: the part itself and all that still hangs on it.
    pub fn severed(&self, id: Id) -> u64 {
        let Some(ragdoll) = self.ragdolls.get(id.0 as usize).and_then(Option::as_ref) else {
            return 0;
        };
        let parts = &ragdoll.template.parts;
        (0..parts.len())
            .filter(|&part| parts[part].parent.is_some() && ragdoll.joints[part].is_none())
            .fold(0, |severed, part| severed | 1 << part)
    }

    /// Writes each body of the ragdoll (world, by part) into `out`, reusing
    /// its allocation. Returns `false` if the ragdoll or any body is missing.
    pub fn places_into(&self, id: Id, out: &mut Vec<Frame>) -> bool {
        out.clear();
        let Some(ragdoll) = self.ragdolls.get(id.0 as usize).and_then(Option::as_ref) else {
            return false;
        };
        for &handle in &ragdoll.bodies {
            let Some(body) = self.physics.bodies.get(handle) else {
                out.clear();
                return false;
            };
            out.push(frame(body.position()));
        }
        true
    }

    /// Each body of the ragdoll (world, by part).
    pub fn places(&self, id: Id) -> Option<Vec<Frame>> {
        let mut out = Vec::new();
        self.places_into(id, &mut out).then_some(out)
    }

    /// Whether every body of the ragdoll has come to rest (and sleeps).
    pub fn resting(&self, id: Id) -> bool {
        self.ragdolls
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .is_some_and(|ragdoll| asleep(&self.physics.bodies, ragdoll))
    }

    /// How many ragdolls there are, and how many bodies move.
    pub fn counts(&self) -> (usize, usize) {
        let ragdolls = self.ragdolls.iter().flatten().count();
        let moving = self
            .physics
            .bodies
            .iter()
            .filter(|(_, body)| body.is_dynamic() && !body.is_sleeping())
            .count();
        (ragdolls, moving)
    }

    /// Takes the landings since the last call, oldest first.
    pub fn take_landings(&mut self) -> Vec<Landing> {
        std::mem::take(&mut self.landings)
    }

    /// Notes the parts that stopped falling after a step: they touch something
    /// that is not their own ragdoll, and lost at least half of the speed that
    /// they lately fell with. A floor and the joints stop a part over several
    /// steps. A part that an animation moves does not count.
    fn note_landings(&mut self) {
        let World {
            physics,
            ragdolls,
            landings,
            ..
        } = self;
        for (slot, ragdoll) in ragdolls.iter_mut().enumerate() {
            let Some(ragdoll) = ragdoll else { continue };
            for part in 0..ragdoll.bodies.len() {
                let Some(body) = physics.bodies.get(ragdoll.bodies[part]) else {
                    continue;
                };
                if body.is_sleeping() || (ragdoll.puppet && !ragdoll.cut(part)) {
                    ragdoll.fell[part] = 0.0;
                    continue;
                }
                let speed = -vec3(body.linvel()).z;
                let fell = ragdoll.fell[part];
                if speed >= fell {
                    ragdoll.fell[part] = speed;
                    continue;
                }
                if fell < LANDS_AT || speed > fell * 0.5 || !touches_another(physics, slot, body) {
                    ragdoll.fell[part] = (fell * FORGETS_FALL).max(speed);
                    continue;
                }
                ragdoll.fell[part] = speed.max(0.0);
                if landings.len() >= MAX_LANDINGS {
                    continue;
                }
                let piece = ragdoll.piece_of(part);
                let mass = ragdoll.template.parts[part].mass * ragdoll.template.mass;
                landings.push(Landing {
                    id: Id(slot as u32),
                    piece,
                    mass,
                    at: vec3(body.translation()),
                    speed: fell,
                });
            }
        }
    }

    /// Runs the world on by `seconds`, in fixed steps.
    pub fn step(&mut self, seconds: f32) {
        let any_awake = self
            .ragdolls
            .iter()
            .flatten()
            .any(|ragdoll| !asleep(&self.physics.bodies, ragdoll));
        if !any_awake {
            self.behind = 0.0;
            return;
        }
        self.behind = (self.behind + seconds.max(0.0)).min(STEP * MAX_STEPS as f32);
        while self.behind >= STEP {
            self.behind -= STEP;
            {
                let World {
                    physics,
                    ragdolls,
                    scratch,
                    ..
                } = self;
                for ragdoll in ragdolls.iter().flatten() {
                    if asleep(&physics.bodies, ragdoll) {
                        continue;
                    }
                    drive(
                        &mut physics.bodies,
                        ragdoll,
                        &mut scratch.drive_state,
                        &mut scratch.drive_pushes,
                    );
                    rub(&mut physics.bodies, ragdoll);
                    limit_twists(&physics.bodies, ragdoll, &mut scratch.pulls);
                    for &(child, parent, pull) in &scratch.pulls {
                        turn_apart(&mut physics.bodies, ragdoll, (child, parent), pull);
                    }
                }
            }
            let hooks = Touching(&self.ragdolls);
            self.physics.step_with_events(&hooks, &());
            self.note_landings();
            self.scratch.slept.clear();
            for (slot, ragdoll) in self.ragdolls.iter_mut().enumerate() {
                if let Some(ragdoll) = ragdoll
                    && settle(&mut self.physics.bodies, ragdoll, &mut self.scratch.places)
                {
                    self.scratch.slept.push(slot);
                }
            }
            // A sleeping body wakes at the touch of one awake. Bodies lying on
            // each other must therefore sleep together, or they wake each
            // other for as long as one of them still moves a little.
            while let Some(slot) = self.scratch.slept.pop() {
                fill_touching(
                    &self.ragdolls,
                    &self.physics,
                    slot,
                    &mut self.scratch.touching,
                );
                for i in 0..self.scratch.touching.len() {
                    let other = self.scratch.touching[i];
                    let bodies = &mut self.physics.bodies;
                    if let Some(ragdoll) = self.ragdolls[other].as_mut()
                        && ragdoll.muscles.hold == 0.0
                        && ragdoll.muscles.tone == 0.0
                        && ragdoll.slow_for >= SLOW_FOR_TOGETHER
                        && !asleep(bodies, ragdoll)
                        && slow(bodies, ragdoll)
                    {
                        sleep(bodies, ragdoll);
                        self.scratch.slept.push(other);
                    }
                }
            }
        }
    }
}

/// Whether `body`, a part of ragdoll `slot`, touches the level or another
/// ragdoll.
fn touches_another(physics: &PhysicsWorld, slot: usize, body: &RigidBody) -> bool {
    let own = |handle| {
        physics.colliders.get(handle).is_some_and(|c| {
            let data = c.user_data;
            data != LEVEL && !is_ground_patch(data) && (data >> 8) as usize == slot
        })
    };
    body.colliders().iter().any(|&collider| {
        physics
            .narrow_phase
            .contact_pairs_with(collider)
            .any(|pair| {
                pair.has_any_active_contact() && !(own(pair.collider1) && own(pair.collider2))
            })
    })
}

/// Fills `out` with the sorted, unique slots of other ragdolls in active
/// contact with ragdoll `slot`.
fn fill_touching(
    ragdolls: &[Option<Ragdoll>],
    physics: &PhysicsWorld,
    slot: usize,
    out: &mut Vec<usize>,
) {
    out.clear();
    let Some(ragdoll) = ragdolls.get(slot).and_then(Option::as_ref) else {
        return;
    };
    let owner = |handle| {
        let data = physics.colliders.get(handle)?.user_data;
        (data != LEVEL).then_some((data >> 8) as usize)
    };
    for &handle in &ragdoll.bodies {
        let Some(body) = physics.bodies.get(handle) else {
            continue;
        };
        for &collider in body.colliders() {
            for pair in physics.narrow_phase.contact_pairs_with(collider) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                for col in [pair.collider1, pair.collider2] {
                    if let Some(other) = owner(col)
                        && other != slot
                    {
                        out.push(other);
                    }
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
}

/// Visits every level face whose `TriMesh` BVH leaf AABB overlaps the segment
/// from `from` to `to` and crosses that segment, calling `visit(share, corners)`.
/// Stops early if `visit` returns `false`.
fn visit_crossings(
    colliders: &ColliderSet,
    level_colliders: &[ColliderHandle],
    from: Vec3,
    to: Vec3,
    mut visit: impl FnMut(f32, &[Vec3; 3]) -> bool,
) {
    let margin = Vec3::splat(1e-3);
    let query_aabb = Aabb::new(vector(from.min(to) - margin), vector(from.max(to) + margin));
    let mut stopped = false;
    for &handle in level_colliders {
        let Some(collider) = colliders.get(handle) else {
            continue;
        };
        if is_owned_ground_patch(collider.user_data) {
            continue;
        }
        let Some(trimesh) = collider.shape().as_trimesh() else {
            continue;
        };
        trimesh.bvh().traverse(|node| {
            if !node.aabb().intersects(&query_aabb) {
                return TraversalAction::Prune;
            }
            if let Some(tri_idx) = node.leaf_data() {
                let tri = trimesh.triangle(tri_idx);
                let corners = [vec3(tri.a), vec3(tri.b), vec3(tri.c)];
                if let Some(share) = crossing(from, to, &corners)
                    && !visit(share, &corners)
                {
                    stopped = true;
                    return TraversalAction::EarlyExit;
                }
            }
            TraversalAction::Continue
        });
        if stopped {
            break;
        }
    }
}

/// Where the segment from `from` to `to` first meets a level face, as a share
/// of its length.
fn first_face(
    colliders: &ColliderSet,
    level_colliders: &[ColliderHandle],
    from: Vec3,
    to: Vec3,
) -> Option<f32> {
    let mut best: Option<f32> = None;
    visit_crossings(colliders, level_colliders, from, to, |share, _| {
        best = Some(match best {
            Some(prev) if prev.total_cmp(&share).is_le() => prev,
            _ => share,
        });
        true
    });
    best
}

/// `kept` (world, by part) updated in place with each non-root part moved back
/// toward the root's middle where a level face stands between the root's middle
/// and the part.
fn kept_near_in_place(
    colliders: &ColliderSet,
    level_colliders: &[ColliderHandle],
    template: &Template,
    kept: &mut [Frame],
) {
    let (Some(root), Some(&root_place)) = (template.parts.first(), kept.first()) else {
        return;
    };
    let from = root_place.point(root.solid.centre());
    for (part, place) in template.parts.iter().zip(kept.iter_mut()).skip(1) {
        let (reach, count, radius) = match part.solid {
            Solid::Capsule { ends, radius } => (ends, 2, radius),
            Solid::Cuboid { centre, half, .. } => ([centre, Vec3::ZERO], 1, half.min_element()),
        };
        let back = reach[..count]
            .iter()
            .filter_map(|&end| {
                let to = place.point(end);
                let hit = first_face(colliders, level_colliders, from, to)?;
                let way = (to - from).try_normalize()?;
                let stop = (from.distance(to) * hit - radius).max(0.0);
                Some(way * (stop - from.distance(to)))
            })
            .max_by(|a, b| a.length().total_cmp(&b.length()));
        if let Some(back) = back {
            place.translation += back;
        }
    }
}

/// `lifted` (world, by part) raised together in place so that the root's solid
/// rests on the highest floor between the root's middle and the highest part's
/// middle, when a floor is there.
fn lifted_in_place(
    colliders: &ColliderSet,
    level_colliders: &[ColliderHandle],
    template: &Template,
    lifted: &mut [Frame],
) {
    let (Some(root), Some(&root_place)) = (template.parts.first(), lifted.first()) else {
        return;
    };
    let from = root_place.point(root.solid.centre());
    let top = template
        .parts
        .iter()
        .zip(lifted.iter())
        .map(|(part, place)| place.point(part.solid.centre()).z)
        .fold(from.z, f32::max);
    let mut floor: Option<f32> = None;
    visit_crossings(
        colliders,
        level_colliders,
        from,
        from.with_z(top),
        |share, corners| {
            if faces_up(corners) {
                let z = from.z + (top - from.z) * share;
                floor = Some(match floor {
                    Some(prev) if prev.total_cmp(&z).is_ge() => prev,
                    _ => z,
                });
            }
            true
        },
    );
    if let Some(floor) = floor {
        let lift = Vec3::Z * (floor - lowest(&root.solid, root_place));
        for place in lifted {
            place.translation += lift;
        }
    }
}

/// Puts a ragdoll that was let go to sleep. This happens once it has lain
/// still for `SETTLE`, has been all but down for `SLOW_FOR`, or has been
/// let go for `LIMP_AT_MOST`. A ragdoll that is all but down is damped hard
/// until then. Returns whether the ragdoll was put to sleep.
fn settle(
    bodies: &mut RigidBodySet,
    ragdoll: &mut Ragdoll,
    scratch_places: &mut Vec<Frame>,
) -> bool {
    if ragdoll.muscles.hold > 0.0 || asleep(bodies, ragdoll) {
        ragdoll.still_for = None;
        ragdoll.slow_for = 0.0;
        ragdoll.limp_for = 0.0;
        return false;
    }
    ragdoll.limp_for += STEP;
    let slow = slow(bodies, ragdoll);
    ragdoll.slow_for = if slow { ragdoll.slow_for + STEP } else { 0.0 };
    let (linear, angular) = if slow {
        RESTING_DAMPING
    } else {
        (LINEAR_DAMPING, ANGULAR_DAMPING)
    };
    scratch_places.clear();
    for &handle in &ragdoll.bodies {
        if let Some(body) = bodies.get(handle) {
            scratch_places.push(frame(body.position()));
            if body.linear_damping() == linear && body.angular_damping() == angular {
                continue;
            }
        }
        if let Some(body) = bodies.get_mut(handle) {
            body.set_linear_damping(linear);
            body.set_angular_damping(angular);
        }
    }
    let still = |then: &[Frame]| {
        then.iter().zip(scratch_places.iter()).all(|(a, b)| {
            a.translation.distance(b.translation) < STILL.0
                && a.rotation.angle_between(b.rotation) < STILL.1
        })
    };
    let settled = match &mut ragdoll.still_for {
        Some(seconds) if still(&ragdoll.still_places) => {
            *seconds += STEP;
            *seconds >= SETTLE
        }
        _ => {
            ragdoll.still_places.clear();
            ragdoll.still_places.extend_from_slice(scratch_places);
            ragdoll.still_for = Some(0.0);
            false
        }
    };
    let settling = settled || ragdoll.slow_for >= SLOW_FOR || ragdoll.limp_for >= LIMP_AT_MOST;
    if settling {
        sleep(bodies, ragdoll);
    }
    settling
}

/// Whether every body of the ragdoll is all but down (slower than `SLOW`).
fn slow(bodies: &RigidBodySet, ragdoll: &Ragdoll) -> bool {
    ragdoll
        .bodies
        .iter()
        .filter_map(|&handle| bodies.get(handle))
        .all(|body| body.linvel().length() < SLOW)
}

fn sleep(bodies: &mut RigidBodySet, ragdoll: &mut Ragdoll) {
    for &handle in &ragdoll.bodies {
        if let Some(body) = bodies.get_mut(handle) {
            body.sleep();
        }
    }
    ragdoll.still_for = None;
    ragdoll.slow_for = 0.0;
    ragdoll.limp_for = 0.0;
}

/// Whether every body of the ragdoll sleeps. A body held in the ground
/// always counts as asleep.
fn asleep(bodies: &RigidBodySet, ragdoll: &Ragdoll) -> bool {
    ragdoll.bodies.iter().all(|&handle| {
        bodies
            .get(handle)
            .is_none_or(|body| !body.is_dynamic() || body.is_sleeping())
    })
}

/// A turn `pull` (N·m·s) on part `child`, and the same the other way on
/// `parent`: what a joint's own forces do.
fn turn_apart(
    bodies: &mut RigidBodySet,
    ragdoll: &Ragdoll,
    (child, parent): (usize, usize),
    pull: Vec3,
) {
    for (part, pull) in [(child, pull), (parent, -pull)] {
        if let Some(body) = bodies.get_mut(ragdoll.bodies[part]) {
            body.apply_torque_impulse(vector(pull), true);
        }
    }
}

/// Each joint's friction, once the hold has let go: it takes a share of
/// the joint's relative spin and holds it fast below a spin, so a limp
/// arm on the floor does not roll on for ever under its forearm's weight.
fn rub(bodies: &mut RigidBodySet, ragdoll: &Ragdoll) {
    if ragdoll.muscles.hold > 0.0 {
        return;
    }
    let (share, fast) = ragdoll.template.material.joint_friction();
    for (index, part) in ragdoll.template.parts.iter().enumerate() {
        let Some(parent) = part.parent.filter(|_| ragdoll.joints[index].is_some()) else {
            continue;
        };
        let (Some(child), Some(held)) = (
            bodies.get(ragdoll.bodies[index]),
            bodies.get(ragdoll.bodies[parent]),
        ) else {
            continue;
        };
        let spin = vec3(child.angvel()) - vec3(held.angvel());
        let Some(axis) = spin.try_normalize() else {
            continue;
        };
        // Held fast: all of a slow spin, at once.
        let taken = if spin.length() < fast { 1.0 } else { share };
        let inertia = shared(
            (&ragdoll.masses[index], quat(*child.rotation())),
            (&ragdoll.masses[parent], quat(*held.rotation())),
            axis,
        );
        turn_apart(bodies, ragdoll, (index, parent), -spin * inertia * taken);
    }
}

/// Whether a ball joint swings so far that its twist is held by
/// `limit_twists`: Rapier's twist limit pushes about the parent's axis,
/// which fights the cone once the bone swings far from it; below this a
/// hard limit holds (a droid's stiff joints).
/// Where the segment from `from` to `to` crosses triangle `corners`, as a
/// share of its length (either face of it).
fn crossing(from: Vec3, to: Vec3, [a, b, c]: &[Vec3; 3]) -> Option<f32> {
    let way = to - from;
    let (ab, ac) = (*b - *a, *c - *a);
    let p = way.cross(ac);
    let det = ab.dot(p);
    if det.abs() < f32::EPSILON {
        return None;
    }
    let off = from - *a;
    let u = off.dot(p) / det;
    let q = off.cross(ab);
    let v = way.dot(q) / det;
    let t = ac.dot(q) / det;
    ((0.0..=1.0).contains(&u) && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&t)).then_some(t)
}

/// `places` (world, by part) with each part moved so that its joint meets
/// its parent's anchor, parents first, written into `joined`.
fn joined_into(template: &Template, places: &[Frame], joined: &mut Vec<Frame>) {
    joined.clear();
    joined.extend_from_slice(places);
    for (index, part) in template.parts.iter().enumerate() {
        if let (Some(parent), Some(joint)) = (part.parent, part.joint)
            && parent < index
        {
            let anchor = joined[parent].then(joint.on_parent).translation;
            let place = &mut joined[index];
            place.translation = anchor - place.rotation * joint.on_child.translation;
        }
    }
}

/// Whether a level face faces up, as a floor does. A face's corners turn
/// anticlockwise seen from outside its brush.
fn faces_up([a, b, c]: &[Vec3; 3]) -> bool {
    (*b - *a).cross(*c - *a).z > 0.0
}

/// The lowest point of a solid placed at `place` (world z).
fn lowest(solid: &Solid, place: Frame) -> f32 {
    match *solid {
        Solid::Capsule { ends, radius } => {
            ends.iter()
                .map(|end| place.point(*end).z)
                .fold(f32::MAX, f32::min)
                - radius
        }
        Solid::Cuboid { centre, turn, half } => (0..8)
            .map(|corner| {
                let sign = |bit: i32| if corner & bit == 0 { -1.0 } else { 1.0 };
                place
                    .point(centre + turn * (Vec3::new(sign(1), sign(2), sign(4)) * half))
                    .z
            })
            .fold(f32::MAX, f32::min),
    }
}

fn wide(cone: f32) -> bool {
    cone > WIDE_CONE.to_radians()
}

/// Turns back each wide ball joint twisted past its limit, about the bone's own
/// axis (the joint frame's X on the child), the parent turned the other
/// way, writing pulls into `pulls`.
fn limit_twists(bodies: &RigidBodySet, ragdoll: &Ragdoll, pulls: &mut Vec<(usize, usize, Vec3)>) {
    pulls.clear();
    for (index, part) in ragdoll.template.parts.iter().enumerate() {
        let (Some(parent), Some(joint), Some(_)) =
            (part.parent, ragdoll.hung[index], ragdoll.joints[index])
        else {
            continue;
        };
        let JointKind::Ball { twist: limit, cone } = joint.kind else {
            continue;
        };
        if !wide(cone) {
            continue;
        }
        let (Some(child), Some(held)) = (
            bodies.get(ragdoll.bodies[index]),
            bodies.get(ragdoll.bodies[parent]),
        ) else {
            continue;
        };
        let on_child = quat(*child.rotation()) * joint.on_child.rotation;
        let on_parent = quat(*held.rotation()) * joint.on_parent.rotation;
        let relative = on_parent.inverse() * on_child;
        let relative = if relative.w < 0.0 {
            -relative
        } else {
            relative
        };
        let twist = 2.0 * relative.x.atan2(relative.w);
        let excess = twist - twist.clamp(-limit, limit);
        if excess.abs() <= TWIST_SLACK {
            continue;
        }
        let axis = on_child * Vec3::X;
        let spin = (vec3(child.angvel()) - vec3(held.angvel())).dot(axis);
        let wanted = -excess / TWIST_TIME;
        // Only ever back toward the limit.
        let change = if excess > 0.0 {
            (wanted - spin).min(0.0)
        } else {
            (wanted - spin).max(0.0)
        };
        let inertia = shared(
            (&ragdoll.masses[index], quat(*child.rotation())),
            (&ragdoll.masses[parent], quat(*held.rotation())),
            axis,
        );
        pulls.push((index, parent, axis * change * inertia * GAIN));
    }
}

/// `joint` with its limits turned to take in the bodies where they start
/// (`parent` and `child`, world). A ball joint's cone is turned toward the
/// child's bone by as much as the bone's swing exceeds the cone. The
/// middle of its twist is turned by as much as the twist exceeds its
/// limit. A start pose outside the limits therefore sits at a limit, never
/// beyond it. A dead clip bends a krayt dragon's paws 60° to 100° from
/// their rest on its forearms. The solver snapped them back and threw a
/// leg 8 m into the air (issue 558).
fn eased(joint: Joint, (parent, child): (Frame, Frame)) -> Joint {
    let JointKind::Ball { cone, twist: limit } = joint.kind else {
        return joint;
    };
    let mut on_parent = parent.rotation * joint.on_parent.rotation;
    let on_child = child.rotation * joint.on_child.rotation;
    let (from, to) = (on_parent * Vec3::X, on_child * Vec3::X);
    let swing = from.angle_between(to);
    if swing > cone
        && let Some(axis) = from.cross(to).try_normalize()
    {
        on_parent = Quat::from_axis_angle(axis, swing - cone) * on_parent;
    }
    let relative = on_parent.inverse() * on_child;
    let relative = if relative.w < 0.0 {
        -relative
    } else {
        relative
    };
    let twist = 2.0 * relative.x.atan2(relative.w);
    let excess = twist - twist.clamp(-limit, limit);
    if excess != 0.0 {
        on_parent = Quat::from_axis_angle(to, excess) * on_parent;
    }
    Joint {
        on_parent: Frame::new(
            joint.on_parent.translation,
            parent.rotation.inverse() * on_parent,
        ),
        ..joint
    }
}

/// `velocity` as fast as a body is ever thrown: JA flings its dead at the
/// speed of its knockback, far past what a blow does to a person.
fn thrown(velocity: Vec3) -> Vec3 {
    let across = velocity.with_z(0.0).clamp_length_max(MAX_THROW.0);
    across.with_z(velocity.z.clamp(-MAX_THROW.1, MAX_THROW.1))
}

/// Gives a puppet's bodies that `which` picks over to physics, each as fast
/// as its animation moved it.
fn set_loose(bodies: &mut RigidBodySet, ragdoll: &Ragdoll, which: impl Fn(usize) -> bool) {
    for (index, (&handle, &(linear, angular))) in
        ragdoll.bodies.iter().zip(&ragdoll.moving).enumerate()
    {
        if which(index)
            && let Some(body) = bodies.get_mut(handle)
        {
            body.set_body_type(RigidBodyType::Dynamic, true);
            body.set_linvel(vector(linear), true);
            body.set_angvel(vector(angular.clamp_length_max(MOST_SPIN)), true);
        }
    }
}

/// Sets the whole body moving as its animation moves it (its centre of
/// mass's velocity), once, in place of the velocity it was spawned with:
/// what struck it since (the killing blow) stays. From then on only
/// momentum, gravity and what it hits carry it, the drives being internal.
fn launch(bodies: &mut RigidBodySet, ragdoll: &Ragdoll) {
    let (mut mass, mut wanted) = (0.0, Vec3::ZERO);
    for ((&handle, body), (target, _)) in ragdoll
        .bodies
        .iter()
        .zip(&ragdoll.masses)
        .zip(&ragdoll.moving)
    {
        if bodies.get(handle).is_some() {
            mass += body.mass;
            wanted += *target * body.mass;
        }
    }
    if mass <= 0.0 {
        return;
    }
    let change = thrown(wanted / mass) - ragdoll.spawned;
    for &handle in &ragdoll.bodies {
        if let Some(rigid) = bodies.get_mut(handle) {
            let linvel = vec3(rigid.linvel()) + change;
            rigid.set_linvel(vector(linvel), true);
        }
    }
}

/// One step of a ragdoll's drives, as impulses: the hold on each body
/// toward its place in the animation, less their sum (so it shapes the
/// body but never carries it: a puppet's strings would hold it up in the
/// air), and the tone between each body and its parent (equal and
/// opposite, as a muscle pulls).
fn drive(
    bodies: &mut RigidBodySet,
    ragdoll: &Ragdoll,
    state: &mut Vec<Option<(Frame, Vec3, Vec3)>>,
    pushes: &mut Vec<Vec3>,
) {
    let Muscles { hold, tone } = ragdoll.muscles;
    if hold <= 0.0 && tone <= 0.0 {
        return;
    }
    state.clear();
    state.extend(ragdoll.bodies.iter().map(|&handle| {
        let body = bodies.get(handle)?;
        Some((
            frame(body.position()),
            vec3(body.linvel()),
            vec3(body.angvel()),
        ))
    }));
    pushes.clear();
    pushes.resize(state.len(), Vec3::ZERO);
    for (index, part) in ragdoll.template.parts.iter().enumerate() {
        let Some((place, linvel, angvel)) = state[index].filter(|_| !ragdoll.cut(index)) else {
            continue;
        };
        let target = ragdoll.targets[index];
        let (target_linvel, target_angvel) = ragdoll.moving[index];
        let body = &ragdoll.masses[index];
        let mut push = Vec3::ZERO;
        let mut twist = Vec3::ZERO;
        if hold > 0.0 {
            let wanted = target_linvel + (target.translation - place.translation) / HOLD_TIME;
            push = ((wanted - linvel) * body.mass * GAIN * hold)
                .clamp_length_max(MAX_HOLD * body.mass * STEP * hold);
            let wanted = target_angvel + turn(place.rotation, target.rotation) / HOLD_TIME;
            twist = body.turning(place.rotation, (wanted - angvel) * GAIN * hold);
        }
        // The muscle about the parent's joint.
        if let (true, Some(parent)) = (tone > 0.0, part.parent)
            && let Some((parent_place, _, parent_angvel)) = state[parent]
        {
            let parent_target = ragdoll.targets[parent];
            let (_, parent_target_angvel) = ragdoll.moving[parent];
            let wanted_relative = parent_target.rotation.inverse() * target.rotation;
            let wanted = parent_place.rotation * wanted_relative;
            let error = turn(place.rotation, wanted);
            let wanted_spin = (target_angvel - parent_target_angvel) + error / TONE_TIME;
            let change = wanted_spin - (angvel - parent_angvel);
            let inertia = change.try_normalize().map_or(0.0, |axis| {
                shared(
                    (body, place.rotation),
                    (&ragdoll.masses[parent], parent_place.rotation),
                    axis,
                )
            });
            let muscle =
                (change * inertia * GAIN * tone).clamp_length_max(MAX_TORQUE * STEP * tone);
            turn_apart(bodies, ragdoll, (index, parent), muscle);
        }
        pushes[index] = push;
        if let Some(body) = bodies.get_mut(ragdoll.bodies[index]) {
            body.apply_torque_impulse(vector(twist), true);
        }
    }
    // Netted over the body still whole: what was cut off goes its own way.
    let whole = |index: &usize| !ragdoll.cut(*index);
    let mass: f32 = (0..pushes.len())
        .filter(whole)
        .map(|i| ragdoll.masses[i].mass)
        .sum();
    let net = pushes.iter().sum::<Vec3>() / mass.max(1e-3);
    for index in (0..pushes.len()).filter(whole) {
        if let Some(rigid) = bodies.get_mut(ragdoll.bodies[index]) {
            let push = pushes[index] - net * ragdoll.masses[index].mass;
            rigid.apply_impulse(vector(push), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ragdoll::body::{Group, Material};

    fn multi_limb_template() -> Arc<Template> {
        let parts = vec![
            Part {
                name: "pelvis",
                node: 0,
                parent: None,
                rest: Frame::new(Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
                solid: Solid::Capsule {
                    ends: [Vec3::new(-0.1, 0.0, 0.0), Vec3::new(0.1, 0.0, 0.0)],
                    radius: 0.12,
                },
                mass: 0.30,
                joint: None,
                group: Group::Core,
            },
            Part {
                name: "torso",
                node: 1,
                parent: Some(0),
                rest: Frame::new(Vec3::new(0.0, 0.0, 1.3), Quat::IDENTITY),
                solid: Solid::Capsule {
                    ends: [Vec3::new(0.0, 0.0, -0.1), Vec3::new(0.0, 0.0, 0.2)],
                    radius: 0.14,
                },
                mass: 0.30,
                joint: Some(Joint {
                    on_parent: Frame::new(Vec3::new(0.0, 0.0, 0.15), Quat::IDENTITY),
                    on_child: Frame::new(Vec3::new(0.0, 0.0, -0.15), Quat::IDENTITY),
                    kind: JointKind::Ball {
                        cone: 35.0_f32.to_radians(),
                        twist: 25.0_f32.to_radians(),
                    },
                }),
                group: Group::Core,
            },
            Part {
                name: "head",
                node: 2,
                parent: Some(1),
                rest: Frame::new(Vec3::new(0.0, 0.0, 1.65), Quat::IDENTITY),
                solid: Solid::Capsule {
                    ends: [Vec3::new(0.0, 0.0, -0.05), Vec3::new(0.0, 0.0, 0.12)],
                    radius: 0.10,
                },
                mass: 0.12,
                joint: Some(Joint {
                    // Wide ball joint (> WIDE_CONE = 40 deg) exercises `limit_twists`.
                    on_parent: Frame::new(Vec3::new(0.0, 0.0, 0.22), Quat::IDENTITY),
                    on_child: Frame::new(Vec3::new(0.0, 0.0, -0.13), Quat::IDENTITY),
                    kind: JointKind::Ball {
                        cone: 65.0_f32.to_radians(),
                        twist: 45.0_f32.to_radians(),
                    },
                }),
                group: Group::Head,
            },
            Part {
                name: "left_arm",
                node: 3,
                parent: Some(1),
                rest: Frame::new(Vec3::new(-0.25, 0.0, 1.45), Quat::IDENTITY),
                solid: Solid::Capsule {
                    ends: [Vec3::ZERO, Vec3::new(-0.25, 0.0, 0.0)],
                    radius: 0.05,
                },
                mass: 0.10,
                joint: Some(Joint {
                    on_parent: Frame::new(Vec3::new(-0.18, 0.0, 0.15), Quat::IDENTITY),
                    on_child: Frame::new(Vec3::new(0.07, 0.0, 0.0), Quat::IDENTITY),
                    kind: JointKind::Ball {
                        cone: 80.0_f32.to_radians(),
                        twist: 60.0_f32.to_radians(),
                    },
                }),
                group: Group::ArmLeft,
            },
            Part {
                name: "left_forearm",
                node: 4,
                parent: Some(3),
                rest: Frame::new(Vec3::new(-0.55, 0.0, 1.45), Quat::IDENTITY),
                solid: Solid::Capsule {
                    ends: [Vec3::ZERO, Vec3::new(-0.25, 0.0, 0.0)],
                    radius: 0.04,
                },
                mass: 0.08,
                joint: Some(Joint {
                    on_parent: Frame::new(Vec3::new(-0.27, 0.0, 0.0), Quat::IDENTITY),
                    on_child: Frame::new(Vec3::new(0.03, 0.0, 0.0), Quat::IDENTITY),
                    kind: JointKind::Hinge {
                        max: 140.0_f32.to_radians(),
                    },
                }),
                group: Group::ArmLeft,
            },
            Part {
                name: "pack",
                node: 5,
                parent: Some(1),
                rest: Frame::new(Vec3::new(0.0, -0.18, 1.35), Quat::IDENTITY),
                solid: Solid::Cuboid {
                    centre: Vec3::ZERO,
                    turn: Quat::IDENTITY,
                    half: Vec3::new(0.10, 0.06, 0.14),
                },
                mass: 0.10,
                joint: Some(Joint {
                    on_parent: Frame::new(Vec3::new(0.0, -0.14, 0.05), Quat::IDENTITY),
                    on_child: Frame::new(Vec3::new(0.0, 0.04, 0.0), Quat::IDENTITY),
                    kind: JointKind::Ball {
                        cone: 20.0_f32.to_radians(),
                        twist: 15.0_f32.to_radians(),
                    },
                }),
                group: Group::ArmRight,
            },
        ];
        Arc::new(Template::new(parts, 75.0, Material::Flesh))
    }

    fn quad_up(x0: f32, x1: f32, y0: f32, y1: f32, z: f32) -> [[Vec3; 3]; 2] {
        let a = Vec3::new(x0, y0, z);
        let b = Vec3::new(x1, y0, z);
        let c = Vec3::new(x1, y1, z);
        let d = Vec3::new(x0, y1, z);
        [[a, b, c], [a, c, d]]
    }

    fn quad_down(x0: f32, x1: f32, y0: f32, y1: f32, z: f32) -> [[Vec3; 3]; 2] {
        let a = Vec3::new(x0, y0, z);
        let b = Vec3::new(x1, y0, z);
        let c = Vec3::new(x1, y1, z);
        let d = Vec3::new(x0, y1, z);
        [[a, c, b], [a, d, c]]
    }

    fn reference_lifted(faces: &[[Vec3; 3]], template: &Template, places: &[Frame]) -> Vec<Frame> {
        let mut lifted = places.to_vec();
        let (Some(root), Some(root_place)) = (template.parts.first(), places.first()) else {
            return lifted;
        };
        let from = root_place.point(root.solid.centre());
        let top = template
            .parts
            .iter()
            .zip(places)
            .map(|(part, place)| place.point(part.solid.centre()).z)
            .fold(from.z, f32::max);
        let floor = faces
            .iter()
            .filter_map(|corners| Some((crossing(from, from.with_z(top), corners)?, corners)))
            .filter(|(_, corners)| faces_up(corners))
            .map(|(share, _)| from.z + (top - from.z) * share)
            .max_by(f32::total_cmp);
        if let Some(floor) = floor {
            let lift = Vec3::Z * (floor - lowest(&root.solid, *root_place));
            for place in &mut lifted {
                place.translation += lift;
            }
        }
        lifted
    }

    fn reference_buried(faces: &[[Vec3; 3]], part: &Part, place: Frame, top: f32) -> bool {
        let under = place
            .point(part.solid.centre())
            .with_z(lowest(&part.solid, place));
        let to = under.with_z(top.max(under.z + 1e-3));
        faces
            .iter()
            .any(|corners| crossing(under, to, corners).is_some() && faces_up(corners))
    }

    fn reference_kept_near(
        faces: &[[Vec3; 3]],
        template: &Template,
        places: &[Frame],
    ) -> Vec<Frame> {
        let mut kept = places.to_vec();
        let (Some(root), Some(root_place)) = (template.parts.first(), places.first()) else {
            return kept;
        };
        let from = root_place.point(root.solid.centre());
        for (part, place) in template.parts.iter().zip(kept.iter_mut()).skip(1) {
            let (reach, radius) = match part.solid {
                Solid::Capsule { ends, radius } => (ends.to_vec(), radius),
                Solid::Cuboid { centre, half, .. } => (vec![centre], half.min_element()),
            };
            let back = reach
                .into_iter()
                .filter_map(|end| {
                    let to = place.point(end);
                    let hit = faces
                        .iter()
                        .filter_map(|corners| crossing(from, to, corners))
                        .min_by(f32::total_cmp)?;
                    let way = (to - from).try_normalize()?;
                    let stop = (from.distance(to) * hit - radius).max(0.0);
                    Some(way * (stop - from.distance(to)))
                })
                .max_by(|a, b| a.length().total_cmp(&b.length()));
            if let Some(back) = back {
                place.translation += back;
            }
        }
        kept
    }

    #[test]
    fn overhang_lifted_buried_and_kept_near_match_reference() {
        let mut world = World::new();
        let mut raw_faces = Vec::new();
        // Lower floor at z = 0.0 (upward-facing).
        raw_faces.extend(quad_up(-6.0, 6.0, -6.0, 6.0, 0.0));
        // Overhanging ceiling at z = 1.4 (downward-facing).
        raw_faces.extend(quad_down(-6.0, 6.0, -6.0, 6.0, 1.4));
        // Upper overhang floor at z = 1.6 (upward-facing) over x in [1.0, 5.0].
        raw_faces.extend(quad_up(1.0, 5.0, -4.0, 4.0, 1.6));
        // Vertical wall at x = -0.35 facing +X/-X between root and left arm.
        raw_faces.push([
            Vec3::new(-0.35, -2.0, 0.0),
            Vec3::new(-0.35, 2.0, 0.0),
            Vec3::new(-0.35, 2.0, 3.0),
        ]);
        raw_faces.push([
            Vec3::new(-0.35, -2.0, 0.0),
            Vec3::new(-0.35, 2.0, 3.0),
            Vec3::new(-0.35, -2.0, 3.0),
        ]);

        world.add_faces(
            raw_faces
                .iter()
                .enumerate()
                .map(|(i, &tri)| (i as u32, tri)),
        );

        let template = multi_limb_template();
        let base_places: Vec<Frame> = template
            .parts
            .iter()
            .map(|p| Frame::new(p.rest.translation - Vec3::Z * 1.2, p.rest.rotation))
            .collect();

        // Case 1: Under downward-facing ceiling (`x = -2.0`). Must lift to floor z = 0.0, NOT ceiling z = 1.4.
        let under_ceiling: Vec<Frame> = base_places
            .iter()
            .map(|f| Frame::new(f.translation + Vec3::X * -2.0, f.rotation))
            .collect();
        let mut joined_ceiling = Vec::new();
        joined_into(&template, &under_ceiling, &mut joined_ceiling);
        let mut got_ceiling = joined_ceiling.clone();
        lifted_in_place(
            &world.physics.colliders,
            &world.level_colliders,
            &template,
            &mut got_ceiling,
        );
        let ref_ceiling = reference_lifted(&raw_faces, &template, &joined_ceiling);
        for (a, b) in got_ceiling.iter().zip(&ref_ceiling) {
            assert!((a.translation - b.translation).length() < 1e-6);
        }
        // Root lowest point should now sit at z = 0.0 (floor), not z = 1.4 (ceiling).
        assert!((lowest(&template.parts[0].solid, got_ceiling[0]) - 0.0).abs() < 1e-5);

        // Case 2: Under multi-hit overhang (`x = 2.0`, floor z=0, ceiling z=1.4, upper floor z=1.6).
        let multi_hit: Vec<Frame> = template
            .parts
            .iter()
            .map(|p| {
                Frame::new(
                    p.rest.translation + Vec3::new(2.0, 0.0, -0.8),
                    p.rest.rotation,
                )
            })
            .collect();
        let mut joined_multi = Vec::new();
        joined_into(&template, &multi_hit, &mut joined_multi);
        // Stretch head above z = 1.6 so segment [from.z, top] spans floor (0.0), ceiling (1.4), and upper floor (1.6).
        joined_multi[2].translation.z = 1.9;
        let mut got_multi = joined_multi.clone();
        lifted_in_place(
            &world.physics.colliders,
            &world.level_colliders,
            &template,
            &mut got_multi,
        );
        let ref_multi = reference_lifted(&raw_faces, &template, &joined_multi);
        for (a, b) in got_multi.iter().zip(&ref_multi) {
            assert!((a.translation - b.translation).length() < 1e-6);
        }
        assert!((lowest(&template.parts[0].solid, got_multi[0]) - 1.6).abs() < 1e-5);

        // Case 3: `buried()` must ignore downward-facing ceiling and detect upward-facing floor.
        let part_under_ceiling = Frame::new(Vec3::new(-2.0, 0.0, 0.5), Quat::IDENTITY);
        assert!(!world.buried(&template.parts[0], part_under_ceiling, 1.5));
        assert_eq!(
            world.buried(&template.parts[0], part_under_ceiling, 1.5),
            reference_buried(&raw_faces, &template.parts[0], part_under_ceiling, 1.5)
        );
        let part_under_upper_floor = Frame::new(Vec3::new(2.0, 0.0, 0.5), Quat::IDENTITY);
        assert!(world.buried(&template.parts[0], part_under_upper_floor, 1.9));
        assert_eq!(
            world.buried(&template.parts[0], part_under_upper_floor, 1.9),
            reference_buried(&raw_faces, &template.parts[0], part_under_upper_floor, 1.9)
        );

        // Case 4: `kept_near` across wall at x = -0.35.
        let across_wall: Vec<Frame> = template
            .parts
            .iter()
            .map(|p| Frame::new(p.rest.translation + Vec3::Z * 0.1, p.rest.rotation))
            .collect();
        let mut got_kept = across_wall.clone();
        kept_near_in_place(
            &world.physics.colliders,
            &world.level_colliders,
            &template,
            &mut got_kept,
        );
        let ref_kept = reference_kept_near(&raw_faces, &template, &across_wall);
        for (a, b) in got_kept.iter().zip(&ref_kept) {
            assert!((a.translation - b.translation).length() < 1e-6);
        }
        // Left forearm reached past x=-0.35 and must have been pulled right toward x=-0.35.
        assert!(got_kept[4].translation.x > across_wall[4].translation.x + 0.05);
    }

    #[test]
    fn ragdoll_step_trajectory_parity_and_converges() {
        let mut world = World::new();
        let mut faces = Vec::new();
        faces.extend(quad_up(-10.0, 10.0, -10.0, 10.0, 0.0));
        faces.extend(quad_down(-10.0, 10.0, -10.0, 10.0, 4.0));
        world.add_faces(faces.into_iter().enumerate().map(|(i, f)| (i as u32, f)));
        let template = multi_limb_template();
        let start: Vec<Frame> = template
            .parts
            .iter()
            .map(|p| Frame::new(p.rest.translation + Vec3::Z * 0.2, p.rest.rotation))
            .collect();
        let id = world.spawn(template, &start, Vec3::new(1.2, 0.3, 0.5), false);

        for step_idx in 0..360 {
            let t = step_idx as f64 / 60.0;
            if step_idx < 25 {
                let mut targets = start.clone();
                targets[2].rotation = Quat::from_rotation_z(0.8);
                world.drive(
                    id,
                    &targets,
                    Muscles {
                        hold: 0.7,
                        tone: 0.6,
                    },
                    t,
                );
            } else if step_idx == 25 {
                world.drive(id, &start, Muscles::LIMP, t);
            }
            // Verify `limit_twists` and `drive` scratch outputs match fresh allocations bit-for-bit.
            if step_idx % 30 == 0 {
                let ragdoll = world.ragdolls[id.0 as usize].as_ref().unwrap();
                let mut scratch_pulls = Vec::new();
                limit_twists(&world.physics.bodies, ragdoll, &mut scratch_pulls);
                let mut fresh_pulls = Vec::new();
                limit_twists(&world.physics.bodies, ragdoll, &mut fresh_pulls);
                assert_eq!(scratch_pulls, fresh_pulls);
            }
            world.step(1.0 / 60.0);
            let places = world.places(id).unwrap();
            for p in &places {
                assert!(p.translation.is_finite());
                assert!(p.rotation.is_finite());
            }
        }
        assert!(world.resting(id), "ragdoll should settle to rest");
    }

    #[test]
    fn ragdoll_world_step_zero_alloc_steady_state() {
        let mut world = World::new();
        let floor = quad_up(-10.0, 10.0, -10.0, 10.0, 0.0);
        world.add_faces(floor.into_iter().enumerate().map(|(i, f)| (i as u32, f)));
        let template = multi_limb_template();
        let start_a: Vec<Frame> = template
            .parts
            .iter()
            .map(|p| {
                Frame::new(
                    p.rest.translation + Vec3::new(0.0, 0.0, -0.5),
                    p.rest.rotation,
                )
            })
            .collect();
        let start_b: Vec<Frame> = template
            .parts
            .iter()
            .map(|p| {
                Frame::new(
                    p.rest.translation + Vec3::new(0.15, 0.0, -0.5),
                    p.rest.rotation,
                )
            })
            .collect();

        let id_a = world.spawn(template.clone(), &start_a, Vec3::ZERO, false);
        let id_b = world.spawn(template, &start_b, Vec3::ZERO, false);

        // Drive with twisted head so `drive`, `rub`, `limit_twists`, `settle`, and `touching` all run.
        let mut driven = start_a.clone();
        driven[2].rotation = Quat::from_rotation_z(1.1);

        // Warmup frames so WorldScratch, still_places, touching, and Rapier's modified_bodies
        // buffers reach steady-state capacity.
        for i in 0..24 {
            let t = i as f64 * (1.0 / 120.0);
            world.drive(
                id_a,
                &driven,
                Muscles {
                    hold: 0.6,
                    tone: 0.5,
                },
                t,
            );
            world.drive(
                id_b,
                &start_b,
                Muscles {
                    hold: 0.4,
                    tone: 0.4,
                },
                t,
            );
            world.step(1.0 / 120.0);
        }
        for slot in 0..world.ragdolls.len() {
            fill_touching(
                &world.ragdolls,
                &world.physics,
                slot,
                &mut world.scratch.touching,
            );
        }

        // Measure OpenHero's own non-Rapier allocations across `World::drive`, `limit_twists`,
        // `rub`, `settle`, `fill_touching`, `lifted_in_place`, `kept_near_in_place`, `buried`,
        // and `first_face`, plus `drive` with Rapier's `modified_bodies` primed for one tick:
        // must perform strictly 0 heap allocations.
        let mut scratch_kept = start_a.clone();
        lifted_in_place(
            &world.physics.colliders,
            &world.level_colliders,
            &world.ragdolls[id_a.0 as usize].as_ref().unwrap().template,
            &mut scratch_kept,
        );
        kept_near_in_place(
            &world.physics.colliders,
            &world.level_colliders,
            &world.ragdolls[id_a.0 as usize].as_ref().unwrap().template,
            &mut scratch_kept,
        );
        // Prime `bodies.modified_bodies` for the two ragdolls' bodies since Rapier's
        // `PhysicsPipeline::step` calls `core::mem::take(&mut bodies.modified_bodies)` each step.
        for ragdoll in world.ragdolls.iter().flatten() {
            for &handle in &ragdoll.bodies {
                let _ = world.physics.bodies.get_mut(handle);
            }
        }
        let (_, allocs_world, reallocs_world, bytes_world) =
            crate::cloth::alloc_counter::measure(|| {
                let t = 25.0 * (1.0 / 120.0);
                world.drive(
                    id_a,
                    &driven,
                    Muscles {
                        hold: 0.6,
                        tone: 0.5,
                    },
                    t,
                );
                world.drive(
                    id_b,
                    &start_b,
                    Muscles {
                        hold: 0.4,
                        tone: 0.4,
                    },
                    t,
                );
                let World {
                    physics,
                    ragdolls,
                    level_colliders,
                    scratch,
                    ..
                } = &mut world;
                for ragdoll in ragdolls.iter().flatten() {
                    if asleep(&physics.bodies, ragdoll) {
                        continue;
                    }
                    drive(
                        &mut physics.bodies,
                        ragdoll,
                        &mut scratch.drive_state,
                        &mut scratch.drive_pushes,
                    );
                    rub(&mut physics.bodies, ragdoll);
                    limit_twists(&physics.bodies, ragdoll, &mut scratch.pulls);
                    for &(child, parent, pull) in &scratch.pulls {
                        turn_apart(&mut physics.bodies, ragdoll, (child, parent), pull);
                    }
                    lifted_in_place(
                        &physics.colliders,
                        level_colliders,
                        &ragdoll.template,
                        &mut scratch_kept,
                    );
                    kept_near_in_place(
                        &physics.colliders,
                        level_colliders,
                        &ragdoll.template,
                        &mut scratch_kept,
                    );
                    let under = scratch_kept[0]
                        .point(ragdoll.template.parts[0].solid.centre())
                        .with_z(lowest(&ragdoll.template.parts[0].solid, scratch_kept[0]));
                    visit_crossings(
                        &physics.colliders,
                        level_colliders,
                        under,
                        under.with_z(2.0),
                        |_, corners| !faces_up(corners),
                    );
                }
                for ragdoll in ragdolls.iter_mut().flatten() {
                    let _ = settle(&mut physics.bodies, ragdoll, &mut scratch.places);
                }
                for slot in 0..ragdolls.len() {
                    fill_touching(ragdolls, physics, slot, &mut scratch.touching);
                }
                let _ = first_face(
                    &physics.colliders,
                    level_colliders,
                    Vec3::new(0.0, 0.0, 2.0),
                    Vec3::new(0.0, 0.0, -1.0),
                );
            });
        assert_eq!(
            (allocs_world, reallocs_world, bytes_world),
            (0, 0, 0),
            "expected zero heap allocations in ragdoll::World steady-state code, got allocs={allocs_world}, reallocs={reallocs_world}, bytes={bytes_world}"
        );

        // Also test limp-settling phase (`settle` + `still_places` + `fill_touching`) and verify 0 allocs
        // inside OpenHero's `settle` + `fill_touching` over 30 steady-state ticks after warmup.
        world.drive(id_a, &start_a, Muscles::LIMP, 0.5);
        world.drive(id_b, &start_b, Muscles::LIMP, 0.5);
        for _ in 0..24 {
            world.step(1.0 / 120.0);
        }

        let (_, allocs_limp, reallocs_limp, bytes_limp) =
            crate::cloth::alloc_counter::measure(|| {
                for _ in 0..30 {
                    let World {
                        physics,
                        ragdolls,
                        scratch,
                        ..
                    } = &mut world;
                    for ragdoll in ragdolls.iter_mut().flatten() {
                        let _ = settle(&mut physics.bodies, ragdoll, &mut scratch.places);
                    }
                    for slot in 0..ragdolls.len() {
                        fill_touching(ragdolls, physics, slot, &mut scratch.touching);
                    }
                }
            });
        assert_eq!(
            (allocs_limp, reallocs_limp, bytes_limp),
            (0, 0, 0),
            "expected zero heap allocations in limp settle + fill_touching, got allocs={allocs_limp}, reallocs={reallocs_limp}, bytes={bytes_limp}"
        );

        // Also check `World::step` wrappers (`asleep` + `settle`) once bodies are asleep: must be 0 allocs!
        // Each is put to sleep within `LIMP_AT_MOST`, and one can wake the other.
        for _ in 0..(2.0 * LIMP_AT_MOST / STEP) as u32 {
            world.step(1.0 / 120.0);
            if world.resting(id_a) && world.resting(id_b) {
                break;
            }
        }
        assert!(world.resting(id_a) && world.resting(id_b));
        let (_, allocs_asleep, reallocs_asleep, bytes_asleep) =
            crate::cloth::alloc_counter::measure(|| {
                for _ in 0..30 {
                    let World {
                        physics,
                        ragdolls,
                        scratch,
                        ..
                    } = &mut world;
                    for ragdoll in ragdolls.iter().flatten() {
                        assert!(asleep(&physics.bodies, ragdoll));
                    }
                    scratch.slept.clear();
                    for ragdoll in ragdolls.iter_mut().flatten() {
                        assert!(!settle(&mut physics.bodies, ragdoll, &mut scratch.places));
                    }
                }
            });
        assert_eq!(
            (allocs_asleep, reallocs_asleep, bytes_asleep),
            (0, 0, 0),
            "expected zero heap allocations in resting World::step wrappers, got allocs={allocs_asleep}, reallocs={reallocs_asleep}, bytes={bytes_asleep}"
        );
    }

    #[test]
    fn ground_patch_cleanup_returns_collider_count_to_start() {
        let template = multi_limb_template();
        let places: Vec<Frame> = template.parts.iter().map(|part| part.rest).collect();
        let mut world = World::new();
        let start_colliders = world.collider_count();
        let start_level = world.level_colliders.len();
        let start_faces = world.faces.len();

        for i in 1..=100u32 {
            let id = world.spawn(template.clone(), &places, Vec3::ZERO, false);
            world.add_ground_patch_for(i, [0.0, 0.0], 0.0, 8.0, Some(id));
            world.step(1.0 / 60.0);
            world.remove(id);
            world.remove_ground_patch(i);
        }

        assert_eq!(
            world.collider_count(),
            start_colliders,
            "collider count must return to start after 100 spawns and removals"
        );
        assert_eq!(world.level_colliders.len(), start_level);
        assert_eq!(world.faces.len(), start_faces);
    }

    #[test]
    fn a_sloped_slab_holds_a_ragdoll_on_its_slope() {
        let template = multi_limb_template();
        let places: Vec<Frame> = template
            .parts
            .iter()
            .map(|part| Frame::new(part.rest.translation + Vec3::Z * 0.5, part.rest.rotation))
            .collect();
        let mut world = World::new();
        let id = world.spawn(template, &places, Vec3::ZERO, false);
        let up = Vec3::new(-0.3, 0.0, 1.0).normalize();
        world.add_ground_slab(1, Vec3::ZERO, up, 8.0, Some(id));
        for _ in 0..240 {
            world.step(1.0 / 60.0);
        }
        for place in world.places(id).unwrap() {
            let over = place.translation.dot(up);
            assert!((-0.1..1.0).contains(&over), "{over} m over the slope");
        }
    }

    #[test]
    fn a_body_and_a_piece_cut_off_it_each_land_and_then_lie_silent() {
        let template = multi_limb_template();
        let places: Vec<Frame> = template
            .parts
            .iter()
            .map(|part| Frame::new(part.rest.translation + Vec3::Z, part.rest.rotation))
            .collect();
        let mut world = World::new();
        let id = world.spawn(template, &places, Vec3::ZERO, false);
        world.add_ground_slab(1, Vec3::ZERO, Vec3::Z, 8.0, Some(id));
        world.step(1.0 / 60.0);
        assert!(world.take_landings().is_empty(), "it is still in the air");
        let head = 2;
        let away = (
            Vec3::new(8.0, 0.0, 0.0),
            places[head].translation,
            Vec3::ZERO,
        );
        assert!(world.sever(id, head, away, 0.0));
        let mut landed = Vec::new();
        for _ in 0..240 {
            world.step(1.0 / 60.0);
            landed.extend(world.take_landings());
        }
        let of = |piece| landed.iter().find(|l| l.piece == piece);
        let (body, head) = (of(0).expect("the body"), of(head).expect("the head"));
        assert!(body.speed > 2.0 && head.speed > 2.0, "{body:?} {head:?}");
        for _ in 0..240 {
            world.step(1.0 / 60.0);
        }
        assert!(world.take_landings().is_empty(), "it lies still");
    }

    #[test]
    fn removed_and_owned_patches_do_not_hold_up_second_ragdoll() {
        let template = multi_limb_template();
        let mut world = World::new();
        // Real level floor at z = 0.0.
        world.add_faces(quad_up(-10.0, 10.0, -10.0, 10.0, 0.0).map(|f| (9000, f)));

        // Spawn first ragdoll with an owned patch 1 m above the floor, then remove both.
        let high_places: Vec<Frame> = template
            .parts
            .iter()
            .map(|part| Frame::new(part.rest.translation + Vec3::Z * 1.2, part.rest.rotation))
            .collect();
        let id1 = world.spawn(template.clone(), &high_places, Vec3::ZERO, false);
        world.add_ground_patch_for(1, [0.0, 0.0], 1.0, 8.0, Some(id1));
        world.step(1.0 / 60.0);
        world.remove(id1);
        world.remove_ground_patch(1);

        // Spawn second ragdoll above z = 1.0; it must fall past z = 1.0 onto the z = 0.0 floor.
        let id2 = world.spawn(template.clone(), &high_places, Vec3::ZERO, false);
        world.add_ground_patch_for(2, [0.0, 0.0], 0.0, 8.0, Some(id2));
        for _ in 0..120 {
            world.step(1.0 / 60.0);
        }
        let z2 = world.places(id2).unwrap()[0].translation.z;
        assert!(
            z2 < 0.7,
            "second ragdoll should fall past the removed 1.0 m patch to the floor (z={z2})"
        );

        // Also verify an active owned patch at z = 1.0 does not hold up another ragdoll
        // spawned nearby (offset in X so it does not land on ragdoll 3's body, yet still
        // inside ragdoll 3's 8 m half-extent patch).
        let id3 = world.spawn(template.clone(), &high_places, Vec3::ZERO, false);
        world.add_ground_patch_for(3, [0.0, 0.0], 1.0, 8.0, Some(id3));
        let offset_places: Vec<Frame> = high_places
            .iter()
            .map(|p| Frame::new(p.translation + Vec3::X * 3.0, p.rotation))
            .collect();
        let id4 = world.spawn(template, &offset_places, Vec3::ZERO, false);
        world.add_ground_patch_for(4, [3.0, 0.0], 0.0, 8.0, Some(id4));
        for _ in 0..120 {
            world.step(1.0 / 60.0);
        }
        let z4 = world.places(id4).unwrap()[0].translation.z;
        assert!(
            z4 < 0.7,
            "ragdoll 4 must not stand on ragdoll 3's owned 1.0 m patch (z={z4})"
        );
    }
}
