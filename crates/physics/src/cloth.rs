//! Clean-room cloth, lekku, and hair physics simulation.
//!
//! Implements the fixed-timestep damped Verlet particle solver, edge spring
//! and distance projection constraints, three-particle angle springs, body
//! colliders (plane, sphere, capsule, dual capsule) with tangential friction,
//! level-of-detail switching, teleport reset, and bone orientation write-back.
//!
//! All coordinates, lengths, radii, heights, and gravity vectors are in native
//! `.gr2` units (1 unit = 10 metres) in the character's skeleton frame.

pub use glam::{Mat4 as GlamMat4, Quat, Vec3};

/// Rigid bone or character transform in `.gr2` units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoseTransform {
    pub rot: Quat,
    pub pos: Vec3,
}

impl PoseTransform {
    pub const IDENTITY: Self = Self {
        rot: Quat::IDENTITY,
        pos: Vec3::ZERO,
    };

    /// Composes `self` (parent) with `child` (local): `parent * child`.
    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn mul(self, child: Self) -> Self {
        Self {
            rot: (self.rot * child.rot).normalize(),
            pos: self.pos + self.rot * child.pos,
        }
    }

    /// Transforms a point from local space to parent/world space.
    #[inline]
    pub fn transform_point(self, p: Vec3) -> Vec3 {
        self.pos + self.rot * p
    }

    /// Inverse of a rigid transform.
    #[inline]
    pub fn inverse(self) -> Self {
        let inv_rot = self.rot.conjugate();
        Self {
            rot: inv_rot,
            pos: -(inv_rot * self.pos),
        }
    }

    /// Linearly interpolates position and spherically interpolates rotation,
    /// falling back to normalized linear interpolation when `dot > 0.996195`.
    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let mut q1 = other.rot;
        let mut dot = self.rot.dot(q1);
        if dot < 0.0 {
            q1 = -q1;
            dot = -dot;
        }
        let rot = if dot > 0.996_195 {
            self.rot.lerp(q1, t).normalize()
        } else {
            self.rot.slerp(q1, t)
        };
        Self {
            rot,
            pos: self.pos.lerp(other.pos, t),
        }
    }
}

/// Simulation level of detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClothLod {
    /// 1/64 s substep, 5 constraint iterations, triangle collision.
    Lod0 = 0,
    /// 1/32 s substep, 10 constraint iterations, triangle collision.
    Lod1 = 1,
    /// 1/64 s substep, 5 constraint iterations, analytic particle collision.
    Lod2 = 2,
    /// 1/32 s substep, 10 constraint iterations, analytic particle collision.
    Lod3 = 3,
}

impl ClothLod {
    #[inline]
    pub fn fixed_dt(self) -> f32 {
        match self {
            Self::Lod0 | Self::Lod2 => 1.0 / 64.0,
            Self::Lod1 | Self::Lod3 => 1.0 / 32.0,
        }
    }

    #[inline]
    pub fn constraint_iters(self) -> usize {
        match self {
            Self::Lod0 | Self::Lod2 => 5,
            Self::Lod1 | Self::Lod3 => 10,
        }
    }

    #[inline]
    pub fn use_particle_collision(self) -> bool {
        matches!(self, Self::Lod2 | Self::Lod3)
    }
}

/// Collider primitive shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColliderType {
    Plane = 0,
    Sphere = 1,
    Capsule = 2,
    DualCapsule = 3,
}

/// One cloth bone definition for orientation write-back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClothBoneDef {
    /// Index into the combined pose array (base skeleton + cloth bones).
    pub bone_idx: usize,
    /// Unit rest direction vector in bone-local space.
    pub rest_dir_local: Vec3,
    /// Start particle index, or `None` when unused.
    pub start_particle: Option<usize>,
    /// End particle index, or `None` when unused.
    pub end_particle: Option<usize>,
}

/// One simulation particle definition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClothParticleDef {
    /// Index into the combined pose array for the bone driven by this particle.
    pub bone_idx: usize,
    pub damping: f32,
    pub movement_force_factor: f32,
    pub inv_sim_weight: f32,
    pub is_pinned: bool,
    pub is_fully_simulated: bool,
    pub collider_mask: u32,
}

/// One particle with a finite collision radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollidableParticleDef {
    pub particle_idx: usize,
    pub collider_mask: u32,
    pub radius: f32,
}

/// One spring and distance constraint edge between two particles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClothEdgeDef {
    pub node1: usize,
    pub node2: usize,
    pub rest_length: f32,
    pub min_length: f32,
    pub max_length: f32,
    pub spring_strength: f32,
    pub weight_mode: u32,
}

/// One body collider attached to one or two skeleton bones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClothColliderDef {
    pub local_rot: Quat,
    pub local_pos: Vec3,
    /// Primary bone index in the combined pose array.
    pub bone1_idx: usize,
    /// Optional secondary bone index for [`ColliderType::DualCapsule`].
    pub bone2_idx: Option<usize>,
    pub collider_type: ColliderType,
    pub radius: f32,
    pub height: f32,
    pub friction: f32,
}

/// One three-particle angular bending spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClothAngleDef {
    pub node_a: usize,
    pub node_b: usize,
    pub node_c: usize,
    pub spring_strength: f32,
    pub cos_half_rest_angle: f32,
    pub weight_a: f32,
    pub weight_c: f32,
}

/// One cloth collision triangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClothTriangleDef {
    pub p0: usize,
    pub p1: usize,
    pub p2: usize,
    pub collider_mask: u32,
}

/// Complete resolved cloth asset definition ready for simulation.
#[derive(Debug, Clone, PartialEq)]
pub struct ClothDef {
    pub gravity: Vec3,
    pub lod_scale: f32,
    pub has_custom_lod_distances: bool,
    pub lod_dist_sq: [f32; 4],
    pub bones: Vec<ClothBoneDef>,
    pub particles: Vec<ClothParticleDef>,
    pub collidable_particles: Vec<CollidableParticleDef>,
    pub edges: Vec<ClothEdgeDef>,
    pub colliders: Vec<ClothColliderDef>,
    pub angle_constraints: Vec<ClothAngleDef>,
    pub triangles: Vec<ClothTriangleDef>,
}

/// Maximum active colliders per cloth instance (matches 32-bit collider bitmask limit).
pub const MAX_COLLIDERS: usize = 31;

/// Sentinel bone index representing the virtual ground bone (`vfx_groundbone`),
/// which evaluates to [`PoseTransform::IDENTITY`] at the character's feet.
pub const GROUND_BONE_IDX: usize = usize::MAX;

/// Edge spring force distribution weights `(node1, node2)` per weight mode `0..=5`.
const SPRING_WEIGHTS: [(f32, f32); 6] = [
    (0.0, -1.0),
    (1.0, -1.0),
    (1.0, -1.0),
    (1.0, -1.0),
    (1.0, 0.0),
    (0.0, 0.0),
];

/// Edge distance projection weights `(node1, node2)` per weight mode `0..=5`.
const PROJ_WEIGHTS: [(f32, f32); 6] = [
    (0.0, -1.0),
    (0.25, -0.75),
    (0.5, -0.5),
    (0.75, -0.25),
    (1.0, 0.0),
    (0.0, 0.0),
];

/// Squared translation jump threshold triggering a simulation reset (`0.4^2` in `.gr2` units).
const RESET_DIST_SQ: f32 = 0.4 * 0.4;

/// Rotation jump threshold in radians triggering a simulation reset.
const RESET_ANGLE_RAD: f32 = 1.0;

/// Minimum squared particle displacement per substep required for collider friction.
const FRICTION_DISP_SQ_EPS: f32 = 0.0001 * 0.0001;

/// Squared distance at or below which a collider's core counts as touching the
/// cloth. The solver then leaves the cloth alone, because the direction that
/// leads out of the collider is unknown.
const CORE_TOUCH_SQ_EPS: f32 = f32::EPSILON;

/// Minimum squared arm length for angle constraints.
const ANGLE_ARM_LEN_SQ_EPS: f32 = 0.0001;

#[derive(Debug, Clone, Copy)]
struct RuntimeCollider {
    def: ClothColliderDef,
    initialized: bool,
    cur_rot: Quat,
    cur_pos: Vec3,
    prev_rot: Quat,
    prev_pos: Vec3,
    inv_prev_rot: Quat,
    inv_prev_pos: Vec3,
    /// Primary endpoint (or sphere center / plane origin) in model space.
    p0: Vec3,
    /// Secondary endpoint for capsules and dual capsules in model space.
    p1: Vec3,
    /// Plane normal (`+Y` rotated by `cur_rot`) for plane colliders.
    plane_normal: Vec3,
    /// Dynamic height (updated every substep for dual capsules).
    height: f32,
    aabb_min: Vec3,
    aabb_max: Vec3,
}

impl RuntimeCollider {
    fn new(def: ClothColliderDef) -> Self {
        Self {
            def,
            initialized: false,
            cur_rot: Quat::IDENTITY,
            cur_pos: Vec3::ZERO,
            prev_rot: Quat::IDENTITY,
            prev_pos: Vec3::ZERO,
            inv_prev_rot: Quat::IDENTITY,
            inv_prev_pos: Vec3::ZERO,
            p0: Vec3::ZERO,
            p1: Vec3::ZERO,
            plane_normal: Vec3::Y,
            height: def.height,
            aabb_min: Vec3::splat(f32::MAX),
            aabb_max: Vec3::splat(f32::MIN),
        }
    }

    fn update(&mut self, anim_pose: &[PoseTransform]) {
        let b1 = anim_pose
            .get(self.def.bone1_idx)
            .copied()
            .unwrap_or(PoseTransform::IDENTITY);
        let new_rot = (b1.rot * self.def.local_rot).normalize();
        let new_pos = b1.pos + b1.rot * self.def.local_pos;

        if !self.initialized {
            self.prev_rot = new_rot;
            self.prev_pos = new_pos;
            self.initialized = true;
        } else {
            self.prev_rot = self.cur_rot;
            self.prev_pos = self.cur_pos;
        }
        self.inv_prev_rot = self.prev_rot.conjugate();
        self.inv_prev_pos = -(self.inv_prev_rot * self.prev_pos);
        self.cur_rot = new_rot;
        self.cur_pos = new_pos;

        let r = Vec3::splat(self.def.radius);
        match self.def.collider_type {
            ColliderType::Plane => {
                self.p0 = new_pos;
                self.p1 = new_pos;
                self.plane_normal = (new_rot * Vec3::Y).normalize_or_zero();
                self.aabb_min = Vec3::splat(-1e6);
                self.aabb_max = Vec3::splat(1e6);
            }
            ColliderType::Sphere => {
                self.p0 = new_pos;
                self.p1 = new_pos;
                self.aabb_min = new_pos - r;
                self.aabb_max = new_pos + r;
            }
            ColliderType::Capsule => {
                let half = new_rot * Vec3::new(0.0, self.def.height * 0.5, 0.0);
                self.p0 = new_pos + half;
                self.p1 = new_pos - half;
                self.height = self.def.height;
                self.aabb_min = self.p0.min(self.p1) - r;
                self.aabb_max = self.p0.max(self.p1) + r;
            }
            ColliderType::DualCapsule => {
                let b2 = self
                    .def
                    .bone2_idx
                    .and_then(|idx| anim_pose.get(idx).copied())
                    .unwrap_or(PoseTransform::IDENTITY);
                self.p0 = new_pos;
                self.p1 = b2.pos + b2.rot * self.def.local_pos;
                self.height = (self.p1 - self.p0).length();
                self.aabb_min = self.p0.min(self.p1) - r;
                self.aabb_max = self.p0.max(self.p1) + r;
            }
        }
    }
}

/// Live simulation state for one cloth piece.
#[derive(Debug, Clone)]
pub struct ClothSim {
    pub def: ClothDef,
    /// Current particle positions in `.gr2` units (skeleton space).
    pub pos: Vec<Vec3>,
    /// Previous substep particle positions in `.gr2` units (skeleton space).
    pub prev_pos: Vec<Vec3>,
    /// Runtime angle constraints (with `cos_half_rest_angle` recomputed on `init`).
    angle_constraints: Vec<ClothAngleDef>,
    /// Runtime colliders (clamped to [`MAX_COLLIDERS`]).
    colliders: Vec<RuntimeCollider>,
    /// Per-particle bitmask of colliders hit during the current substep.
    hit_mask_cur: Vec<u32>,
    /// Per-particle bitmask of colliders hit during the previous substep.
    hit_mask_prev: Vec<u32>,
    /// Active level of detail.
    lod: ClothLod,
    /// Fixed timestep accumulator in seconds.
    accum: f32,
    /// Whether `init` has run.
    initialized: bool,
    /// Character world transform from the previous frame.
    prev_world: PoseTransform,
    /// Animated pose from the previous frame.
    prev_anim_pose: Vec<PoseTransform>,
    /// Reusable force buffer (zero heap allocations per substep).
    scratch_forces: Vec<Vec3>,
    /// Reusable interpolated animated pose buffer.
    scratch_pose: Vec<PoseTransform>,
    /// Deduplicated bone indices referenced by cloth particles or colliders.
    active_bones: Vec<usize>,
    /// Reusable write-back target direction per particle.
    scratch_writeback_dir: Vec<Option<(Vec3, Vec3)>>,
}

impl ClothSim {
    /// Creates a new uninitialized cloth simulator from `def`.
    pub fn new(def: ClothDef) -> Self {
        let n = def.particles.len();
        let angle_constraints = def.angle_constraints.clone();
        let colliders: Vec<RuntimeCollider> = def
            .colliders
            .iter()
            .take(MAX_COLLIDERS)
            .copied()
            .map(RuntimeCollider::new)
            .collect();
        let mut active_bones = Vec::with_capacity(n + colliders.len() * 2);
        for p in &def.particles {
            active_bones.push(p.bone_idx);
        }
        for c in &colliders {
            active_bones.push(c.def.bone1_idx);
            if let Some(b2) = c.def.bone2_idx {
                active_bones.push(b2);
            }
        }
        active_bones.sort_unstable();
        active_bones.dedup();
        Self {
            def,
            pos: vec![Vec3::ZERO; n],
            prev_pos: vec![Vec3::ZERO; n],
            angle_constraints,
            colliders,
            hit_mask_cur: vec![0; n],
            hit_mask_prev: vec![0; n],
            lod: ClothLod::Lod0,
            accum: 0.0,
            initialized: false,
            prev_world: PoseTransform::IDENTITY,
            prev_anim_pose: Vec::new(),
            scratch_forces: vec![Vec3::ZERO; n],
            scratch_pose: Vec::new(),
            active_bones,
            scratch_writeback_dir: vec![None; n],
        }
    }

    /// Returns the currently active level of detail.
    pub fn lod(&self) -> ClothLod {
        self.lod
    }

    /// Selects the level of detail from the squared camera distance (in `.gr2` units squared).
    /// Returns `None` when the cloth is too far away to simulate.
    pub fn select_lod(&self, cam_dist_sq: f32) -> Option<ClothLod> {
        if self.def.has_custom_lod_distances {
            if cam_dist_sq < self.def.lod_dist_sq[0] {
                Some(ClothLod::Lod0)
            } else if cam_dist_sq < self.def.lod_dist_sq[1] {
                Some(ClothLod::Lod1)
            } else if cam_dist_sq < self.def.lod_dist_sq[2] {
                Some(ClothLod::Lod2)
            } else if cam_dist_sq < self.def.lod_dist_sq[3] {
                Some(ClothLod::Lod3)
            } else {
                None
            }
        } else {
            let ratio = self.def.lod_scale / cam_dist_sq.max(1e-12);
            if ratio > 0.003 {
                Some(ClothLod::Lod0)
            } else if ratio > 0.0015 {
                Some(ClothLod::Lod1)
            } else if ratio > 0.0008 {
                Some(ClothLod::Lod2)
            } else if ratio > 0.0003 {
                Some(ClothLod::Lod3)
            } else {
                None
            }
        }
    }

    /// Sets the active level of detail directly.
    pub fn set_lod(&mut self, lod: ClothLod) {
        self.lod = lod;
    }

    /// Initializes particle positions from `anim_pose` and recomputes rest half-angles.
    pub fn init(&mut self, anim_pose: &[PoseTransform], world: PoseTransform) {
        for (i, p) in self.def.particles.iter().enumerate() {
            let pos = anim_pose
                .get(p.bone_idx)
                .map(|t| t.pos)
                .unwrap_or(Vec3::ZERO);
            self.pos[i] = pos;
            self.prev_pos[i] = pos;
            self.hit_mask_cur[i] = 0;
            self.hit_mask_prev[i] = 0;
        }
        for ang in &mut self.angle_constraints {
            if let (Some(&pa), Some(&pb), Some(&pc)) = (
                self.pos.get(ang.node_a),
                self.pos.get(ang.node_b),
                self.pos.get(ang.node_c),
            ) {
                let va = (pa - pb).normalize_or_zero();
                let vc = (pc - pb).normalize_or_zero();
                if va.length_squared() > 0.0 && vc.length_squared() > 0.0 {
                    let half_angle = 0.5 * va.dot(vc).clamp(-1.0, 1.0).acos();
                    ang.cos_half_rest_angle = half_angle.cos();
                }
            }
        }
        for c in &mut self.colliders {
            c.initialized = false;
        }
        self.prev_world = world;
        self.prev_anim_pose.clear();
        self.prev_anim_pose.extend_from_slice(anim_pose);
        self.accum = 0.0;
        self.initialized = true;
    }

    /// Locks every particle directly to its animated bone pose with zero velocity.
    pub fn snap_to_pose(&mut self, anim_pose: &[PoseTransform], world: PoseTransform) {
        self.init(anim_pose, world);
    }

    /// Resets particle positions by transporting them from the previous pose into the
    /// current pose with zero velocity (used on teleport, sharp turns, or frame spikes).
    pub fn reset(&mut self, anim_pose: &[PoseTransform], world: PoseTransform) {
        for (i, p) in self.def.particles.iter().enumerate() {
            let prev_bone = self
                .prev_anim_pose
                .get(p.bone_idx)
                .copied()
                .unwrap_or(PoseTransform::IDENTITY);
            let cur_bone = anim_pose
                .get(p.bone_idx)
                .copied()
                .unwrap_or(PoseTransform::IDENTITY);
            let local = prev_bone.rot.conjugate() * (self.pos[i] - prev_bone.pos);
            let new_pos = cur_bone.pos + cur_bone.rot * local;
            self.pos[i] = new_pos;
            self.prev_pos[i] = new_pos;
            self.hit_mask_cur[i] = 0;
            self.hit_mask_prev[i] = 0;
        }
        for c in &mut self.colliders {
            c.initialized = false;
        }
        self.prev_world = world;
        self.prev_anim_pose.clear();
        self.prev_anim_pose.extend_from_slice(anim_pose);
        self.accum = self.lod.fixed_dt() + 0.0001;
    }

    /// Advances the simulation by `dt` seconds given the current animated skeleton
    /// pose, character world transform, and optional squared camera distance (in
    /// `.gr2` units squared) for automatic LOD selection.
    pub fn update(
        &mut self,
        anim_pose: &[PoseTransform],
        world: PoseTransform,
        dt: f32,
        cam_dist_sq: Option<f32>,
    ) {
        if self.pos.is_empty() || !(dt > 0.0 && dt.is_finite()) {
            return;
        }
        if let Some(dist_sq) = cam_dist_sq {
            match self.select_lod(dist_sq) {
                Some(lod) => self.lod = lod,
                None => {
                    self.snap_to_pose(anim_pose, world);
                    return;
                }
            }
        }
        if !self.initialized || self.prev_anim_pose.len() != anim_pose.len() {
            self.init(anim_pose, world);
            return;
        }

        let fixed_dt = self.lod.fixed_dt();
        self.accum += dt;

        // Check teleport, sharp rotation, or accumulator overflow reset conditions.
        let dist_sq = (world.pos - self.prev_world.pos).length_squared();
        let rot_dot = world.rot.dot(self.prev_world.rot).abs().min(1.0);
        let rot_angle = 2.0 * rot_dot.acos();
        if dist_sq > RESET_DIST_SQ || rot_angle > RESET_ANGLE_RAD || self.accum > fixed_dt * 8.0 {
            self.reset(anim_pose, world);
        }

        let steps = (self.accum / fixed_dt).floor() as usize;
        if steps == 0 {
            return;
        }
        self.accum -= steps as f32 * fixed_dt;

        let mut sub_prev_world = self.prev_world;
        self.scratch_pose
            .resize(anim_pose.len(), PoseTransform::IDENTITY);

        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let sub_world = self.prev_world.lerp(world, t);
            for &bone_idx in &self.active_bones {
                if let (Some(dst), Some(a), Some(b)) = (
                    self.scratch_pose.get_mut(bone_idx),
                    self.prev_anim_pose.get(bone_idx),
                    anim_pose.get(bone_idx),
                ) {
                    *dst = a.lerp(*b, t);
                }
            }

            // Stage 1: Update colliders.
            for c in &mut self.colliders {
                c.update(&self.scratch_pose);
            }

            // Stage 2: Force accumulation and damped Verlet integration.
            self.forces_and_verlet(fixed_dt, sub_prev_world, sub_world);

            // Stage 3: Edge distance projection and collision resolution.
            self.constraints_and_collisions();

            sub_prev_world = sub_world;
        }

        self.prev_world = world;
        self.prev_anim_pose.clear();
        self.prev_anim_pose.extend_from_slice(anim_pose);
    }

    fn forces_and_verlet(
        &mut self,
        fixed_dt: f32,
        sub_prev_world: PoseTransform,
        sub_world: PoseTransform,
    ) {
        self.scratch_forces.fill(Vec3::ZERO);

        // Edge springs.
        for edge in &self.def.edges {
            let p1 = self.pos[edge.node1];
            let p2 = self.pos[edge.node2];
            let delta = p2 - p1;
            let len = delta.length();
            if len <= 1e-6 {
                continue;
            }
            let dir = delta / len;
            let force = dir * ((len.min(1.0) - edge.rest_length) * edge.spring_strength);
            let (w1, w2) = SPRING_WEIGHTS[(edge.weight_mode as usize).min(5)];
            self.scratch_forces[edge.node1] += force * w1;
            self.scratch_forces[edge.node2] += force * w2;
        }

        // Angle springs.
        for ang in &self.angle_constraints {
            let pb = self.pos[ang.node_b];
            let da = self.pos[ang.node_a] - pb;
            let dc = self.pos[ang.node_c] - pb;
            if da.length_squared() <= ANGLE_ARM_LEN_SQ_EPS
                || dc.length_squared() <= ANGLE_ARM_LEN_SQ_EPS
            {
                continue;
            }
            let va = da.normalize();
            let vc = dc.normalize();
            let d = va.dot(vc);
            let ta = (va * d - vc).normalize_or_zero();
            let tc = (vc * d - va).normalize_or_zero();
            let bisector = ((va + vc) * 0.5).normalize_or_zero();
            let mag = (bisector.dot(va) - ang.cos_half_rest_angle) * ang.spring_strength;
            self.scratch_forces[ang.node_a] += ta * (mag * ang.weight_a);
            self.scratch_forces[ang.node_c] += tc * (mag * ang.weight_c);
        }

        // Per-particle damped Verlet integration.
        let dt_sq = fixed_dt * fixed_dt;
        let inv_dt = 1.0 / fixed_dt;
        let inv_cur_world_rot = sub_world.rot.conjugate();

        for i in 0..self.def.particles.len() {
            let p = self.def.particles[i];
            let cur = self.pos[i];
            let prev = self.prev_pos[i];

            self.hit_mask_prev[i] = self.hit_mask_cur[i];
            self.hit_mask_cur[i] = 0;

            if p.is_pinned {
                let anim_pos = self
                    .scratch_pose
                    .get(p.bone_idx)
                    .map(|t| t.pos)
                    .unwrap_or(cur);
                self.prev_pos[i] = cur;
                self.pos[i] = anim_pos;
                continue;
            }

            // Character movement inertia.
            let prev_world_of_old = sub_prev_world.transform_point(prev);
            let cur_world_of_old = sub_world.transform_point(prev);
            let inertia = (inv_cur_world_rot * (prev_world_of_old - cur_world_of_old))
                * (4.0 * inv_dt * p.movement_force_factor);

            let mut accel = self.def.gravity + self.scratch_forces[i] + inertia;

            // Collider tangential friction for colliders contacted on the previous substep.
            let disp_sq = (cur - prev).length_squared();
            let hit_prev = self.hit_mask_prev[i];
            if disp_sq > FRICTION_DISP_SQ_EPS && hit_prev != 0 {
                for (ci, coll) in self.colliders.iter().enumerate() {
                    if (hit_prev & (1u32 << ci)) == 0 {
                        continue;
                    }
                    // Transform `prev` into collider's previous local frame, then into its current model frame.
                    let prev_local = coll.inv_prev_rot * prev + coll.inv_prev_pos;
                    let carried = coll.cur_pos + coll.cur_rot * prev_local;
                    let rel = cur - carried;
                    let normal = collider_outward_normal(coll, cur);
                    let tangent = rel - normal * rel.dot(normal);
                    accel += tangent * (-10.0 * inv_dt * coll.def.friction);
                }
            }

            let k = 1.0 - p.damping;
            let mut next = cur * (1.0 + k) - prev * k + accel * dt_sq;

            if !p.is_fully_simulated {
                let anim_pos = self
                    .scratch_pose
                    .get(p.bone_idx)
                    .map(|t| t.pos)
                    .unwrap_or(next);
                next = next * (1.0 - p.inv_sim_weight) + anim_pos * p.inv_sim_weight;
            }

            self.prev_pos[i] = cur;
            self.pos[i] = next;
        }
    }

    fn constraints_and_collisions(&mut self) {
        // 1. Edge distance projection.
        let iters = self.lod.constraint_iters();
        for _ in 0..iters {
            for edge in &self.def.edges {
                let p1 = self.pos[edge.node1];
                let p2 = self.pos[edge.node2];
                let delta = p2 - p1;
                let dist_sq = delta.length_squared();
                let max_sq = edge.max_length * edge.max_length;
                let min_sq = edge.min_length * edge.min_length;
                let target_sq = if dist_sq > max_sq {
                    max_sq
                } else if dist_sq < min_sq {
                    min_sq
                } else {
                    continue;
                };
                if dist_sq <= 1e-12 {
                    continue;
                }
                let corr = delta * (1.0 - (target_sq / dist_sq).sqrt());
                let (w1, w2) = PROJ_WEIGHTS[(edge.weight_mode as usize).min(5)];
                self.pos[edge.node1] = p1 + corr * w1;
                self.pos[edge.node2] = p2 + corr * w2;
            }
        }

        // 2. Triangle collision (LOD 0 / 1) or analytic particle collision (LOD 2 / 3).
        if !self.colliders.is_empty() {
            if self.lod.use_particle_collision() {
                self.resolve_particle_collisions();
            } else {
                self.resolve_triangle_collisions();
            }
        }

        // 3. Particle-radius collision (all LODs).
        if !self.def.collidable_particles.is_empty() && !self.colliders.is_empty() {
            self.resolve_collidable_particle_collisions();
        }
    }

    /// Pushes the free vertices of each cloth triangle out of the body colliders.
    ///
    /// Only the free vertices take part in the distance test. The pinned waist
    /// row of a skirt or a cape sits inside the body colliders on purpose, so
    /// counting it as a contact would throw the first free row outward on every
    /// substep.
    fn resolve_triangle_collisions(&mut self) {
        for tri in &self.def.triangles {
            let mask = tri.collider_mask;
            if mask == 0 {
                continue;
            }
            let mut free = [Vec3::ZERO; 3];
            let mut free_idx = [0usize; 3];
            let mut free_count = 0;
            for idx in [tri.p0, tri.p1, tri.p2] {
                if !self.def.particles[idx].is_pinned {
                    free[free_count] = self.pos[idx];
                    free_idx[free_count] = idx;
                    free_count += 1;
                }
            }
            if free_count == 0 {
                continue;
            }
            let free = &free[..free_count];
            let free_min = free.iter().copied().fold(Vec3::MAX, Vec3::min);
            let free_max = free.iter().copied().fold(Vec3::MIN, Vec3::max);

            let a = self.pos[tri.p0];
            let edge1 = self.pos[tri.p1] - a;
            let edge2 = self.pos[tri.p2] - a;
            let Some(normal) = edge1.cross(edge2).try_normalize() else {
                continue;
            };

            // Every collider is tested against the positions the triangle had
            // before its first push, and the pushes add up.
            for (ci, coll) in self.colliders.iter().enumerate() {
                let bit = 1u32 << ci;
                if (mask & bit) == 0 {
                    continue;
                }
                if free_max.cmplt(coll.aabb_min).any() || free_min.cmpgt(coll.aabb_max).any() {
                    continue;
                }
                if !collider_reaches_triangle_plane(a, normal, coll) {
                    continue;
                }
                if let Some((push, part_mask)) = free_vertices_vs_collider_push(free, coll) {
                    let share = push / part_mask.count_ones() as f32;
                    for (slot, &idx) in free_idx[..free_count].iter().enumerate() {
                        if (part_mask & (1u8 << slot)) != 0 {
                            self.pos[idx] += share;
                            self.hit_mask_cur[idx] |= bit;
                        }
                    }
                }
            }
        }
    }

    fn resolve_particle_collisions(&mut self) {
        for i in 0..self.def.particles.len() {
            let p = self.def.particles[i];
            if p.is_pinned || p.collider_mask == 0 {
                continue;
            }
            let mut pos = self.pos[i];
            for (ci, coll) in self.colliders.iter().enumerate() {
                let bit = 1u32 << ci;
                if (p.collider_mask & bit) == 0 {
                    continue;
                }
                if pos.cmplt(coll.aabb_min).any() || pos.cmpgt(coll.aabb_max).any() {
                    continue;
                }
                if let Some(push) = point_vs_collider_push(pos, coll, coll.def.radius) {
                    pos += push;
                    self.hit_mask_cur[i] |= bit;
                }
            }
            self.pos[i] = pos;
        }
    }

    fn resolve_collidable_particle_collisions(&mut self) {
        for cp in &self.def.collidable_particles {
            let idx = cp.particle_idx;
            if self.def.particles[idx].is_pinned || cp.collider_mask == 0 {
                continue;
            }
            let mut pos = self.pos[idx];
            let pr = Vec3::splat(cp.radius);
            for (ci, coll) in self.colliders.iter().enumerate() {
                let bit = 1u32 << ci;
                if (cp.collider_mask & bit) == 0 {
                    continue;
                }
                if (pos + pr).cmplt(coll.aabb_min).any() || (pos - pr).cmpgt(coll.aabb_max).any() {
                    continue;
                }
                let combined_r = cp.radius + coll.def.radius;
                if let Some(push) = point_vs_collider_push(pos, coll, combined_r) {
                    pos += push;
                    self.hit_mask_cur[idx] |= bit;
                }
            }
            self.pos[idx] = pos;
        }
    }

    /// Computes the final model-space `(rot, pos)` transform for every particle's
    /// driven cloth bone, applying shortest-arc orientation write-back for each
    /// cloth bone that names a `start_particle` and `end_particle`.
    pub fn bone_transforms(&mut self, anim_pose: &[PoseTransform]) -> Vec<(usize, PoseTransform)> {
        let mut out = Vec::with_capacity(self.def.particles.len());
        self.bone_transforms_into(anim_pose, &mut out);
        out
    }

    /// Writes the final model-space `(bone_idx, PoseTransform)` pairs into `out`
    /// without allocating once `out` has capacity for `self.def.particles.len()`.
    pub fn bone_transforms_into(
        &mut self,
        anim_pose: &[PoseTransform],
        out: &mut Vec<(usize, PoseTransform)>,
    ) {
        out.clear();
        self.scratch_writeback_dir.fill(None);
        for bone in &self.def.bones {
            if let (Some(sp), Some(ep)) = (bone.start_particle, bone.end_particle)
                && sp < self.pos.len()
                && ep < self.pos.len()
            {
                let sim_dir = (self.pos[ep] - self.pos[sp]).normalize_or_zero();
                if sim_dir.length_squared() > 0.0 {
                    self.scratch_writeback_dir[sp] = Some((sim_dir, bone.rest_dir_local));
                }
            }
        }

        for (i, p) in self.def.particles.iter().enumerate() {
            let anim = anim_pose
                .get(p.bone_idx)
                .copied()
                .unwrap_or(PoseTransform::IDENTITY);
            let mut rot = anim.rot;
            if let Some((sim_dir, rest_dir_local)) = self.scratch_writeback_dir[i] {
                let expected_dir = (rot * rest_dir_local).normalize_or_zero();
                if expected_dir.length_squared() > 0.0 && expected_dir.dot(sim_dir) < 0.9999 {
                    let delta = Quat::from_rotation_arc(expected_dir, sim_dir);
                    rot = (delta * rot).normalize();
                }
            }
            out.push((
                p.bone_idx,
                PoseTransform {
                    rot,
                    pos: self.pos[i],
                },
            ));
        }
    }
}

/// Outward surface normal of `coll` at point `p`, used to project tangential friction.
fn collider_outward_normal(coll: &RuntimeCollider, p: Vec3) -> Vec3 {
    match coll.def.collider_type {
        ColliderType::Plane => coll.plane_normal,
        ColliderType::Sphere => (p - coll.p0).normalize_or_zero(),
        ColliderType::Capsule | ColliderType::DualCapsule => {
            let on = closest_point_on_segment(p, coll.p0, coll.p1);
            (p - on).normalize_or_zero()
        }
    }
}

/// Analytic push-out vector for a single point against a collider with effective radius `radius`.
fn point_vs_collider_push(p: Vec3, coll: &RuntimeCollider, radius: f32) -> Option<Vec3> {
    match coll.def.collider_type {
        ColliderType::Plane => {
            let dist = (p - coll.p0).dot(coll.plane_normal);
            if dist < radius {
                Some(coll.plane_normal * (radius - dist))
            } else {
                None
            }
        }
        ColliderType::Sphere => {
            let delta = p - coll.p0;
            let dist_sq = delta.length_squared();
            push_out_of_core(delta, dist_sq, radius)
        }
        ColliderType::Capsule | ColliderType::DualCapsule => {
            let on = closest_point_on_segment(p, coll.p0, coll.p1);
            let delta = p - on;
            let dist_sq = delta.length_squared();
            push_out_of_core(delta, dist_sq, radius)
        }
    }
}

/// Push along `delta`, the vector from the collider's core to the cloth, that
/// brings the cloth to `radius`. A point on the core itself has no outward
/// direction, so it gets no push.
#[inline]
fn push_out_of_core(delta: Vec3, dist_sq: f32, radius: f32) -> Option<Vec3> {
    if dist_sq <= 1e-12 || dist_sq >= radius * radius {
        return None;
    }
    Some(delta * (radius / dist_sq.sqrt() - 1.0))
}

/// Whether `coll` comes within its radius of the unbounded plane through a cloth
/// triangle. The plane passes through `on_plane` and has the unit normal `normal`.
fn collider_reaches_triangle_plane(on_plane: Vec3, normal: Vec3, coll: &RuntimeCollider) -> bool {
    let radius = coll.def.radius;
    match coll.def.collider_type {
        ColliderType::Plane => true,
        ColliderType::Sphere => (coll.p0 - on_plane).dot(normal).abs() <= radius,
        ColliderType::Capsule | ColliderType::DualCapsule => {
            let d0 = (coll.p0 - on_plane).dot(normal);
            let d1 = (coll.p1 - on_plane).dot(normal);
            d0 * d1 <= 0.0 || d0.abs().min(d1.abs()) <= radius
        }
    }
}

/// Push-out vector for the one, two or three free vertices of a cloth triangle
/// against `coll`, returned as `(push, participating_vertex_mask)`.
///
/// The free vertices form a point, a segment or a triangle. The push leads from
/// the closest point of the collider's core to the closest point of that shape.
/// The mask names the vertices of the corner, edge or face that holds the
/// closest point. There is no push when the core touches or crosses the shape.
fn free_vertices_vs_collider_push(free: &[Vec3], coll: &RuntimeCollider) -> Option<(Vec3, u8)> {
    let radius = coll.def.radius;
    let (on_cloth, on_coll, part_mask) = match (coll.def.collider_type, free) {
        (ColliderType::Plane, _) => return free_vertices_vs_plane_push(free, coll),
        (ColliderType::Sphere, &[a, b, c]) => {
            let (on_tri, part_mask) = closest_point_on_triangle(coll.p0, a, b, c);
            (on_tri, coll.p0, part_mask)
        }
        (_, &[a, b, c]) => closest_triangle_segment(a, b, c, coll.p0, coll.p1)?,
        (_, &[a, b]) => closest_segments(a, b, coll.p0, coll.p1),
        (_, &[a]) => (a, closest_point_on_segment(a, coll.p0, coll.p1), 0b001),
        _ => return None,
    };
    let delta = on_cloth - on_coll;
    let dist_sq = delta.length_squared();
    if dist_sq <= CORE_TOUCH_SQ_EPS {
        return None;
    }
    push_out_of_core(delta, dist_sq, radius).map(|push| (push, part_mask))
}

/// Push-out vector for free cloth vertices against a plane collider. The vertex
/// nearest to the plane takes the whole push, and there is no push while the
/// vertices lie on both sides of the plane.
fn free_vertices_vs_plane_push(free: &[Vec3], coll: &RuntimeCollider) -> Option<(Vec3, u8)> {
    let radius = coll.def.radius;
    let mut nearest = f32::MAX;
    let mut nearest_slot = 0;
    let mut above = false;
    let mut below = false;
    for (slot, &p) in free.iter().enumerate() {
        let dist = (p - coll.p0).dot(coll.plane_normal);
        above |= dist > 0.0;
        below |= dist <= 0.0;
        if dist.abs() < nearest.abs() {
            nearest = dist;
            nearest_slot = slot;
        }
    }
    if above == below || nearest * nearest <= CORE_TOUCH_SQ_EPS || nearest.abs() >= radius {
        return None;
    }
    let depth = (radius - nearest.abs()) * nearest.signum();
    Some((coll.plane_normal * depth, 1u8 << nearest_slot))
}

#[inline]
fn closest_point_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-12 {
        return a;
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    a + ab * t
}

/// Closest point on triangle `(a, b, c)` to point `p` (Ericson, Real-Time Collision Detection),
/// with the mask of the vertices of the corner, edge or face that holds it.
fn closest_point_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, u8) {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, 0b001);
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, 0b010);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, 0b011);
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, 0b100);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, 0b101);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, 0b110);
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    (a + ab * v + ac * w, 0b111)
}

/// Closest points `(on_seg1, on_seg2, seg1_vertex_mask)` between two line segments.
/// The mask names one end of the first segment, or both ends when the closest
/// point lies between them.
fn closest_segments(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (Vec3, Vec3, u8) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    let (s, t) = if a <= 1e-12 && e <= 1e-12 {
        (0.0, 0.0)
    } else if a <= 1e-12 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= 1e-12 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom.abs() > 1e-12 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    let mask = if s <= 0.0 {
        0b01
    } else if s >= 1.0 {
        0b10
    } else {
        0b11
    };
    (p1 + d1 * s, p2 + d2 * t, mask)
}

/// Closest points `(on_triangle, on_segment, triangle_vertex_mask)` between triangle
/// `(a, b, c)` and segment `(s0, s1)`, or `None` when the segment crosses the triangle.
fn closest_triangle_segment(
    a: Vec3,
    b: Vec3,
    c: Vec3,
    s0: Vec3,
    s1: Vec3,
) -> Option<(Vec3, Vec3, u8)> {
    let seg = s1 - s0;
    let n = (b - a).cross(c - a);
    let denom = n.dot(seg);
    if denom.abs() > 1e-12 {
        let t = n.dot(a - s0) / denom;
        if (0.0..=1.0).contains(&t) {
            let hit = s0 + seg * t;
            let (on_tri, _) = closest_point_on_triangle(hit, a, b, c);
            if (on_tri - hit).length_squared() <= CORE_TOUCH_SQ_EPS {
                return None;
            }
        }
    }

    // Compare closest pairs: segment endpoints vs triangle, and segment vs all 3 triangle edges.
    let (on_tri, mask) = closest_point_on_triangle(s0, a, b, c);
    let mut best = (on_tri, s0, mask);
    let mut best_d2 = (on_tri - s0).length_squared();

    let (on_tri, mask) = closest_point_on_triangle(s1, a, b, c);
    let d2 = (on_tri - s1).length_squared();
    if d2 < best_d2 {
        best_d2 = d2;
        best = (on_tri, s1, mask);
    }

    for (e0, e1, bit0, bit1) in [
        (a, b, 0b001, 0b010),
        (b, c, 0b010, 0b100),
        (c, a, 0b100, 0b001),
    ] {
        let (on_e, on_s, ends) = closest_segments(e0, e1, s0, s1);
        let d2 = (on_e - on_s).length_squared();
        if d2 < best_d2 {
            best_d2 = d2;
            let mut mask = 0u8;
            if (ends & 0b01) != 0 {
                mask |= bit0;
            }
            if (ends & 0b10) != 0 {
                mask |= bit1;
            }
            best = (on_e, on_s, mask);
        }
    }

    Some(best)
}

#[cfg(test)]
pub(crate) mod alloc_counter {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    /// The current thread's id, read without TLS lazy init or allocation.
    #[cfg(not(windows))]
    fn thread_id() -> u64 {
        unsafe extern "C" {
            fn pthread_self() -> usize;
        }
        // SAFETY: `pthread_self` has no preconditions and never allocates.
        unsafe { pthread_self() as u64 }
    }

    /// The current thread's id, read without TLS lazy init or allocation.
    #[cfg(windows)]
    fn thread_id() -> u64 {
        unsafe extern "system" {
            fn GetCurrentThreadId() -> u32;
        }
        // SAFETY: `GetCurrentThreadId` has no preconditions and never allocates.
        u64::from(unsafe { GetCurrentThreadId() })
    }

    struct CountingAlloc;

    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static OWNER_TID: AtomicU64 = AtomicU64::new(0);
    static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
    static REALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
    static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[global_allocator]
    static GLOBAL: CountingAlloc = CountingAlloc;

    #[inline]
    fn is_tracked_thread() -> bool {
        if !ACTIVE.load(Ordering::Relaxed) {
            return false;
        }
        OWNER_TID.load(Ordering::Relaxed) == thread_id()
    }

    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if is_tracked_thread() {
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
            }
            unsafe { System.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            if is_tracked_thread() {
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
            }
            unsafe { System.alloc_zeroed(layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            if is_tracked_thread() {
                REALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
            }
            unsafe { System.realloc(ptr, layout, new_size) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    pub(crate) fn measure<R>(f: impl FnOnce() -> R) -> (R, usize, usize, usize) {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        OWNER_TID.store(thread_id(), Ordering::SeqCst);
        ALLOC_COUNT.store(0, Ordering::SeqCst);
        REALLOC_COUNT.store(0, Ordering::SeqCst);
        ALLOC_BYTES.store(0, Ordering::SeqCst);
        ACTIVE.store(true, Ordering::SeqCst);
        let res = f();
        ACTIVE.store(false, Ordering::SeqCst);
        (
            res,
            ALLOC_COUNT.load(Ordering::SeqCst),
            REALLOC_COUNT.load(Ordering::SeqCst),
            ALLOC_BYTES.load(Ordering::SeqCst),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_particle_strand() -> (ClothDef, Vec<PoseTransform>) {
        let def = ClothDef {
            gravity: Vec3::new(0.0, -2.5, 0.0),
            lod_scale: 0.01,
            has_custom_lod_distances: false,
            lod_dist_sq: [-1.0; 4],
            bones: vec![ClothBoneDef {
                bone_idx: 0,
                rest_dir_local: Vec3::NEG_Y,
                start_particle: Some(0),
                end_particle: Some(1),
            }],
            particles: vec![
                ClothParticleDef {
                    bone_idx: 0,
                    damping: 0.2,
                    movement_force_factor: 0.5,
                    inv_sim_weight: 1.0,
                    is_pinned: true,
                    is_fully_simulated: false,
                    collider_mask: 0,
                },
                ClothParticleDef {
                    bone_idx: 1,
                    damping: 0.2,
                    movement_force_factor: 0.5,
                    inv_sim_weight: 0.0,
                    is_pinned: false,
                    is_fully_simulated: true,
                    collider_mask: 0,
                },
            ],
            collidable_particles: vec![],
            edges: vec![ClothEdgeDef {
                node1: 0,
                node2: 1,
                rest_length: 0.02,
                min_length: 0.015,
                max_length: 0.025,
                spring_strength: 4.0,
                weight_mode: 0,
            }],
            colliders: vec![],
            angle_constraints: vec![],
            triangles: vec![],
        };
        let pose = vec![
            PoseTransform {
                rot: Quat::IDENTITY,
                pos: Vec3::new(0.0, 0.1, 0.0),
            },
            PoseTransform {
                rot: Quat::IDENTITY,
                pos: Vec3::new(0.0, 0.08, 0.0),
            },
        ];
        (def, pose)
    }

    #[test]
    fn pinned_root_holds_and_edge_projection_clamps_length() {
        let (def, pose) = two_particle_strand();
        let mut sim = ClothSim::new(def);
        sim.init(&pose, PoseTransform::IDENTITY);
        for _ in 0..60 {
            sim.update(&pose, PoseTransform::IDENTITY, 1.0 / 60.0, None);
        }
        assert!((sim.pos[0] - pose[0].pos).length() < 1e-6);
        let len = (sim.pos[1] - sim.pos[0]).length();
        assert!(
            (0.0149..=0.0251).contains(&len),
            "edge length {len} outside [0.015, 0.025]"
        );
    }

    #[test]
    fn character_forward_movement_trails_free_particle_behind() {
        let (def, pose) = two_particle_strand();
        let mut sim = ClothSim::new(def);
        let mut world = PoseTransform::IDENTITY;
        sim.init(&pose, world);
        // Move character along -Z in skeleton space (forward in model space).
        for _ in 0..10 {
            world.pos.z -= 0.01;
            sim.update(&pose, world, 1.0 / 60.0, None);
        }
        // Particle 1 should trail toward +Z in skeleton space.
        assert!(
            sim.pos[1].z > 0.001,
            "expected particle to trail toward +Z, got {:?}",
            sim.pos[1]
        );
    }

    #[test]
    fn teleport_resets_particles_without_explosion() {
        let (def, pose) = two_particle_strand();
        let mut sim = ClothSim::new(def);
        sim.init(&pose, PoseTransform::IDENTITY);
        let far = PoseTransform {
            rot: Quat::IDENTITY,
            pos: Vec3::new(5.0, 0.0, 0.0),
        };
        sim.update(&pose, far, 1.0 / 60.0, None);
        assert!(
            (sim.pos[1] - pose[1].pos).length() < 0.01,
            "teleport flung particle to {:?}",
            sim.pos[1]
        );
    }

    #[test]
    fn capsule_collider_pushes_cloth_triangle_out() {
        let def = ClothDef {
            gravity: Vec3::ZERO,
            lod_scale: 0.01,
            has_custom_lod_distances: false,
            lod_dist_sq: [-1.0; 4],
            bones: vec![],
            particles: (0..3)
                .map(|i| ClothParticleDef {
                    bone_idx: i,
                    damping: 0.2,
                    movement_force_factor: 0.0,
                    inv_sim_weight: 0.0,
                    is_pinned: false,
                    is_fully_simulated: true,
                    collider_mask: 0x1,
                })
                .collect(),
            collidable_particles: vec![],
            edges: vec![],
            colliders: vec![ClothColliderDef {
                local_rot: Quat::IDENTITY,
                local_pos: Vec3::ZERO,
                bone1_idx: 3,
                bone2_idx: None,
                collider_type: ColliderType::Capsule,
                radius: 0.02,
                height: 0.04,
                friction: 0.5,
            }],
            angle_constraints: vec![],
            triangles: vec![ClothTriangleDef {
                p0: 0,
                p1: 1,
                p2: 2,
                collider_mask: 0x1,
            }],
        };
        let pose = vec![
            PoseTransform {
                rot: Quat::IDENTITY,
                pos: Vec3::new(-0.02, 0.0, 0.005),
            },
            PoseTransform {
                rot: Quat::IDENTITY,
                pos: Vec3::new(0.02, 0.0, 0.005),
            },
            PoseTransform {
                rot: Quat::IDENTITY,
                pos: Vec3::new(0.0, 0.02, 0.005),
            },
            PoseTransform::IDENTITY,
        ];
        let mut sim = ClothSim::new(def);
        sim.init(&pose, PoseTransform::IDENTITY);
        for _ in 0..10 {
            sim.update(&pose, PoseTransform::IDENTITY, 1.0 / 60.0, None);
        }
        let (on_tri, on_seg, _) = closest_triangle_segment(
            sim.pos[0],
            sim.pos[1],
            sim.pos[2],
            Vec3::new(0.0, 0.02, 0.0),
            Vec3::new(0.0, -0.02, 0.0),
        )
        .expect("the capsule's axis stays off the triangle");
        assert!(
            (on_tri - on_seg).length() >= 0.019,
            "triangle still inside capsule: dist={}",
            (on_tri - on_seg).length()
        );
    }

    #[test]
    fn writeback_rotates_bone_to_face_simulated_end_particle() {
        let (def, pose) = two_particle_strand();
        let mut sim = ClothSim::new(def);
        sim.init(&pose, PoseTransform::IDENTITY);
        // Swing particle 1 to +X (90 degrees from -Y).
        sim.pos[1] = sim.pos[0] + Vec3::new(0.02, 0.0, 0.0);
        let out = sim.bone_transforms(&pose);
        let rotated_dir = out[0].1.rot * Vec3::NEG_Y;
        assert!(
            (rotated_dir - Vec3::X).length() < 1e-4,
            "expected bone dir +X, got {rotated_dir:?}"
        );
    }

    #[test]
    fn bone_transforms_into_matches_and_has_zero_steady_state_allocations() {
        let count = 12;
        let particles: Vec<ClothParticleDef> = (0..count)
            .map(|i| ClothParticleDef {
                bone_idx: i,
                damping: 0.2,
                movement_force_factor: 0.5,
                inv_sim_weight: if i == 0 { 1.0 } else { 0.0 },
                is_pinned: i == 0,
                is_fully_simulated: i > 0,
                collider_mask: 0x1,
            })
            .collect();
        let bones: Vec<ClothBoneDef> = (0..count - 1)
            .map(|i| ClothBoneDef {
                bone_idx: i,
                rest_dir_local: Vec3::NEG_Y,
                start_particle: Some(i),
                end_particle: Some(i + 1),
            })
            .collect();
        let edges: Vec<ClothEdgeDef> = (0..count - 1)
            .map(|i| ClothEdgeDef {
                node1: i,
                node2: i + 1,
                rest_length: 0.02,
                min_length: 0.015,
                max_length: 0.025,
                spring_strength: 6.0,
                weight_mode: 1,
            })
            .collect();
        let angle_constraints: Vec<ClothAngleDef> = (0..count - 2)
            .map(|i| ClothAngleDef {
                node_a: i,
                node_b: i + 1,
                node_c: i + 2,
                spring_strength: 2.0,
                cos_half_rest_angle: 1.0,
                weight_a: 0.5,
                weight_c: 0.5,
            })
            .collect();
        let triangles: Vec<ClothTriangleDef> = (0..count - 2)
            .map(|i| ClothTriangleDef {
                p0: i,
                p1: i + 1,
                p2: i + 2,
                collider_mask: 0x1,
            })
            .collect();
        let def = ClothDef {
            gravity: Vec3::new(0.0, -2.5, 0.0),
            lod_scale: 0.01,
            has_custom_lod_distances: false,
            lod_dist_sq: [-1.0; 4],
            bones,
            particles,
            collidable_particles: vec![CollidableParticleDef {
                particle_idx: count - 1,
                collider_mask: 0x1,
                radius: 0.005,
            }],
            edges,
            colliders: vec![ClothColliderDef {
                local_rot: Quat::IDENTITY,
                local_pos: Vec3::new(0.0, 0.05, 0.02),
                bone1_idx: 0,
                bone2_idx: None,
                collider_type: ColliderType::Sphere,
                radius: 0.03,
                height: 0.0,
                friction: 0.4,
            }],
            angle_constraints,
            triangles,
        };
        let pose: Vec<PoseTransform> = (0..count)
            .map(|i| PoseTransform {
                rot: Quat::IDENTITY,
                pos: Vec3::new(0.0, 0.2 - i as f32 * 0.02, 0.0),
            })
            .collect();

        let mut sim = ClothSim::new(def);
        let mut world = PoseTransform::IDENTITY;
        sim.init(&pose, world);

        let mut out = Vec::with_capacity(count);
        // Warmup frames so internal pose/scratch buffers reach steady-state capacity.
        for frame in 0..8 {
            world.pos.z = -0.005 * frame as f32;
            sim.update(&pose, world, 1.0 / 60.0, None);
            sim.bone_transforms_into(&pose, &mut out);
        }

        let expected = sim.bone_transforms(&pose);
        assert_eq!(out.len(), expected.len());
        for ((bi_a, xf_a), (bi_b, xf_b)) in out.iter().zip(&expected) {
            assert_eq!(bi_a, bi_b);
            assert!((xf_a.pos - xf_b.pos).length() < 1e-6);
            assert!(xf_a.rot.angle_between(xf_b.rot) < 1e-6);
        }

        let (_, allocs, reallocs, bytes) = alloc_counter::measure(|| {
            for frame in 8..38 {
                world.pos.z = -0.005 * frame as f32;
                sim.update(&pose, world, 1.0 / 60.0, None);
                sim.bone_transforms_into(&pose, &mut out);
            }
        });
        assert_eq!(
            (allocs, reallocs, bytes),
            (0, 0, 0),
            "expected zero heap allocations in steady-state ClothSim::update + bone_transforms_into, got allocs={allocs}, reallocs={reallocs}, bytes={bytes}"
        );
    }

    #[test]
    fn triangle_push_only_moves_participating_vertices() {
        let (mut def, pose) = two_particle_strand();
        def.particles.push(ClothParticleDef {
            bone_idx: 2,
            damping: 0.1,
            movement_force_factor: 0.0,
            inv_sim_weight: 0.0,
            is_pinned: false,
            is_fully_simulated: true,
            collider_mask: 0x1,
        });
        def.triangles.push(ClothTriangleDef {
            p0: 0,
            p1: 1,
            p2: 2,
            collider_mask: 0x1,
        });
        // The sphere covers vertices 0 and 1 and lies on the far side of vertex 1
        // from vertex 2, so vertex 1 is the closest point of the free edge.
        def.colliders.push(ClothColliderDef {
            local_rot: Quat::IDENTITY,
            local_pos: Vec3::new(-0.02, -0.01, 0.0),
            bone1_idx: 0,
            bone2_idx: None,
            collider_type: ColliderType::Sphere,
            radius: 0.05,
            height: 0.0,
            friction: 0.0,
        });
        let mut pose3 = pose;
        pose3.push(PoseTransform {
            rot: Quat::IDENTITY,
            pos: Vec3::new(0.5, 0.09, 0.0),
        });
        let mut sim = ClothSim::new(def);
        sim.init(&pose3, PoseTransform::IDENTITY);
        sim.update(&pose3, PoseTransform::IDENTITY, 1.0 / 64.0, Some(0.0));
        let center = Vec3::new(-0.02, 0.09, 0.0);
        assert_eq!(sim.pos[0], pose3[0].pos, "the pinned vertex moved");
        assert!(
            ((sim.pos[1] - center).length() - 0.05).abs() < 1e-5,
            "vertex 1 is not on the sphere: {:?}",
            sim.pos[1]
        );
        assert!((sim.pos[2].x - 0.5).abs() < 1e-6);
        assert_eq!(sim.hit_mask_cur, [0, 1, 0]);
    }

    /// One cloth triangle without gravity or edges, tested against `colliders`,
    /// which all hang from the model origin. Each vertex is `(position, pinned)`.
    fn lone_triangle(
        vertices: [(Vec3, bool); 3],
        colliders: Vec<ClothColliderDef>,
    ) -> (ClothSim, Vec<PoseTransform>) {
        let mask = (1u32 << colliders.len()) - 1;
        let def = ClothDef {
            gravity: Vec3::ZERO,
            lod_scale: 0.01,
            has_custom_lod_distances: false,
            lod_dist_sq: [-1.0; 4],
            bones: vec![],
            particles: vertices
                .iter()
                .enumerate()
                .map(|(i, &(_, pinned))| ClothParticleDef {
                    bone_idx: i,
                    damping: 0.2,
                    movement_force_factor: 0.0,
                    inv_sim_weight: if pinned { 1.0 } else { 0.0 },
                    is_pinned: pinned,
                    is_fully_simulated: !pinned,
                    collider_mask: mask,
                })
                .collect(),
            collidable_particles: vec![],
            edges: vec![],
            colliders,
            angle_constraints: vec![],
            triangles: vec![ClothTriangleDef {
                p0: 0,
                p1: 1,
                p2: 2,
                collider_mask: mask,
            }],
        };
        let mut pose: Vec<PoseTransform> = vertices
            .iter()
            .map(|&(pos, _)| PoseTransform {
                rot: Quat::IDENTITY,
                pos,
            })
            .collect();
        pose.push(PoseTransform::IDENTITY);
        let mut sim = ClothSim::new(def);
        sim.init(&pose, PoseTransform::IDENTITY);
        (sim, pose)
    }

    /// A collider at the model origin, 0.02 units in radius. A capsule's axis
    /// runs from y = -0.01 to y = 0.01.
    fn origin_collider(collider_type: ColliderType) -> ClothColliderDef {
        ClothColliderDef {
            local_rot: Quat::IDENTITY,
            local_pos: Vec3::ZERO,
            bone1_idx: 3,
            bone2_idx: None,
            collider_type,
            radius: 0.02,
            height: 0.02,
            friction: 0.0,
        }
    }

    fn step(sim: &mut ClothSim, pose: &[PoseTransform], substeps: usize) {
        for _ in 0..substeps {
            sim.update(pose, PoseTransform::IDENTITY, 1.0 / 64.0, None);
        }
    }

    #[test]
    fn pinned_vertices_inside_a_capsule_do_not_push_the_free_row() {
        // The pinned vertices are 0.005 units from the capsule's axis, and the
        // free vertices are outside the capsule.
        let one_free = [
            (Vec3::new(-0.01, 0.0, 0.005), true),
            (Vec3::new(0.01, 0.0, 0.005), true),
            (Vec3::new(0.0, -0.04, 0.02), false),
        ];
        let two_free = [
            (Vec3::new(0.0, 0.0, 0.005), true),
            (Vec3::new(-0.01, -0.04, 0.02), false),
            (Vec3::new(0.01, -0.04, 0.02), false),
        ];
        for vertices in [one_free, two_free] {
            let (mut sim, pose) =
                lone_triangle(vertices, vec![origin_collider(ColliderType::Capsule)]);
            step(&mut sim, &pose, 64);
            for (i, &(rest, _)) in vertices.iter().enumerate() {
                assert!(
                    (sim.pos[i] - rest).length() < 1e-6,
                    "vertex {i} moved from {rest:?} to {:?}",
                    sim.pos[i]
                );
            }
        }
    }

    #[test]
    fn capsule_axis_that_crosses_the_free_shape_does_not_push() {
        let free_triangle = [
            (Vec3::new(-0.02, 0.0, -0.02), false),
            (Vec3::new(0.02, 0.0, -0.02), false),
            (Vec3::new(0.0, 0.0, 0.03), false),
        ];
        let free_edge = [
            (Vec3::new(-0.03, 0.0, 0.0), false),
            (Vec3::new(0.03, 0.0, 0.0), false),
            (Vec3::new(0.0, 0.03, 0.01), true),
        ];
        for vertices in [free_triangle, free_edge] {
            let (mut sim, pose) =
                lone_triangle(vertices, vec![origin_collider(ColliderType::Capsule)]);
            step(&mut sim, &pose, 1);
            for (i, &(rest, _)) in vertices.iter().enumerate() {
                assert!((sim.pos[i] - rest).length() < 1e-6, "vertex {i} moved");
            }
            assert_eq!(sim.hit_mask_cur, [0; 3]);
        }
    }

    #[test]
    fn capsule_contact_shares_the_push_among_the_closest_free_vertices() {
        // One free vertex is 0.01 units inside the capsule and takes the whole push.
        let (mut sim, pose) = lone_triangle(
            [
                (Vec3::new(-0.02, 0.04, 0.01), true),
                (Vec3::new(0.02, 0.04, 0.01), true),
                (Vec3::new(0.0, 0.0, 0.01), false),
            ],
            vec![origin_collider(ColliderType::Capsule)],
        );
        step(&mut sim, &pose, 1);
        assert!((sim.pos[2] - Vec3::new(0.0, 0.0, 0.02)).length() < 1e-6);
        assert_eq!(sim.hit_mask_cur, [0, 0, 1]);

        // The middle of a free edge is 0.01 units inside, and each end takes half.
        let (mut sim, pose) = lone_triangle(
            [
                (Vec3::new(0.0, 0.04, 0.01), true),
                (Vec3::new(-0.02, 0.0, 0.01), false),
                (Vec3::new(0.02, 0.0, 0.01), false),
            ],
            vec![origin_collider(ColliderType::Capsule)],
        );
        step(&mut sim, &pose, 1);
        assert!((sim.pos[1] - Vec3::new(-0.02, 0.0, 0.015)).length() < 1e-6);
        assert!((sim.pos[2] - Vec3::new(0.02, 0.0, 0.015)).length() < 1e-6);
        step(&mut sim, &pose, 30);
        assert!(sim.pos[1].z > 0.0199 && sim.pos[2].z > 0.0199);
    }

    #[test]
    fn pushes_from_several_colliders_on_one_triangle_add_up() {
        let (mut sim, pose) = lone_triangle(
            [
                (Vec3::new(-0.02, 0.04, 0.01), true),
                (Vec3::new(0.02, 0.04, 0.01), true),
                (Vec3::new(0.0, 0.0, 0.01), false),
            ],
            vec![
                origin_collider(ColliderType::Sphere),
                origin_collider(ColliderType::Capsule),
            ],
        );
        step(&mut sim, &pose, 1);
        assert!((sim.pos[2].z - 0.03).abs() < 1e-6, "{:?}", sim.pos[2]);
        assert_eq!(sim.hit_mask_cur, [0, 0, 0b11]);
    }

    #[test]
    fn plane_pushes_the_lowest_free_vertex() {
        let vertices = [
            (Vec3::new(0.0, -0.03, 0.0), true),
            (Vec3::new(0.05, 0.01, 0.0), false),
            (Vec3::new(0.0, 0.015, 0.05), false),
        ];
        let (mut sim, pose) = lone_triangle(vertices, vec![origin_collider(ColliderType::Plane)]);
        step(&mut sim, &pose, 1);
        assert!((sim.pos[1] - Vec3::new(0.05, 0.02, 0.0)).length() < 1e-6);
        assert!((sim.pos[2] - vertices[2].0).length() < 1e-6);
    }
}
