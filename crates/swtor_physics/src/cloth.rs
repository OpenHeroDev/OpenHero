//! Clean-room `.clo` to `.gr2` skeleton binding and runtime cloth instance.
//!
//! Appends cloth bones directly onto the character's `.gr2` skeleton in native
//! SWTOR skeleton space and `.gr2` units (1 unit = 10 metres), resolving bone
//! names by lowercase 32-bit FNV-1a hash against the base skeleton first and
//! the cloth bone list second.

use std::collections::HashMap;

use fmt_swtor::clo;
use fmt_swtor::gr2::{self, Mat4};
pub use physics::cloth::{
    ClothAngleDef, ClothBoneDef, ClothColliderDef, ClothDef, ClothEdgeDef, ClothLod,
    ClothParticleDef, ClothSim, ClothTriangleDef, CollidableParticleDef, ColliderType,
    GROUND_BONE_IDX, GlamMat4, PoseTransform, Quat, Vec3,
};

use swtor_world::spawners::GR2_TO_METRES;

/// One cloth bone appended to the character skeleton after the base skeleton bones.
#[derive(Debug, Clone, PartialEq)]
pub struct AttachedBone {
    pub name: String,
    /// Parent bone index in the combined `[base_skeleton..., cloth_bones...]` array.
    pub parent_idx: usize,
    /// Local rest transform relative to `parent_idx`, in `.gr2` units.
    pub bone_to_parent: PoseTransform,
    /// Inverse bind matrix in Bevy/model space (metres), directly from `root_to_bone`.
    pub inverse_bind_metres: Mat4,
}

/// A `.clo` asset bound to a specific `.gr2` skeleton.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundCloth {
    pub def: ClothDef,
    pub attached_bones: Vec<AttachedBone>,
    pub base_bone_count: usize,
}

/// Live simulation instance for one bound cloth piece.
#[derive(Debug, Clone)]
pub struct ClothInstance {
    pub bound: BoundCloth,
    pub sim: ClothSim,
    /// Scratch combined animated pose buffer (`base_bone_count + attached_bones.len()`).
    scratch_pose: Vec<PoseTransform>,
    /// Scratch posed cloth bone transforms (`attached_bones.len()`).
    scratch_posed: Vec<PoseTransform>,
    /// Scratch particle write-back buffer (`sim.def.particles.len()`).
    scratch_bone_transforms: Vec<(usize, PoseTransform)>,
}

impl ClothInstance {
    pub fn new(bound: BoundCloth) -> Self {
        let total_bones = bound.base_bone_count + bound.attached_bones.len();
        let cloth_n = bound.attached_bones.len();
        let particle_n = bound.def.particles.len();
        let sim = ClothSim::new(bound.def.clone());
        Self {
            bound,
            sim,
            scratch_pose: vec![PoseTransform::IDENTITY; total_bones],
            scratch_posed: Vec::with_capacity(cloth_n),
            scratch_bone_transforms: Vec::with_capacity(particle_n),
        }
    }

    /// Populates `self.scratch_pose` in `.gr2` units (SWTOR skeleton space) from
    /// the base skeleton's world matrices (in metres).
    fn build_combined_pose(&mut self, skeleton_world_metres: &[Mat4]) {
        let base_n = self.bound.base_bone_count;
        let total = base_n + self.bound.attached_bones.len();
        if self.scratch_pose.len() != total {
            self.scratch_pose.resize(total, PoseTransform::IDENTITY);
        }
        for i in 0..base_n {
            self.scratch_pose[i] = skeleton_world_metres
                .get(i)
                .map(mat4_metres_to_pose_gr2)
                .unwrap_or(PoseTransform::IDENTITY);
        }
        for (i, bone) in self.bound.attached_bones.iter().enumerate() {
            let parent = self
                .scratch_pose
                .get(bone.parent_idx)
                .copied()
                .unwrap_or(PoseTransform::IDENTITY);
            self.scratch_pose[base_n + i] = parent.mul(bone.bone_to_parent);
        }
    }

    /// Locks every cloth particle directly to its animated pose with zero velocity.
    pub fn snap_to_pose(
        &mut self,
        skeleton_world_metres: &[Mat4],
        world_rot: Quat,
        world_pos_metres: Vec3,
    ) {
        self.build_combined_pose(skeleton_world_metres);
        let sim_world = bevy_world_to_sim_world(world_rot, world_pos_metres);
        self.sim.snap_to_pose(&self.scratch_pose, sim_world);
    }

    /// Advances the cloth simulation by `dt` seconds.
    pub fn step(
        &mut self,
        skeleton_world_metres: &[Mat4],
        world_rot: Quat,
        world_pos_metres: Vec3,
        dt: f32,
        cam_dist_metres: Option<f32>,
    ) {
        self.build_combined_pose(skeleton_world_metres);
        let sim_world = bevy_world_to_sim_world(world_rot, world_pos_metres);
        let cam_dist_sq_gr2 = cam_dist_metres.map(|d| {
            let g = d / GR2_TO_METRES;
            g * g
        });
        self.sim
            .update(&self.scratch_pose, sim_world, dt, cam_dist_sq_gr2);
    }

    /// Writes one Bevy model-space joint matrix (in metres, with `HALF_TURN_Y`
    /// applied to match `viewer::model::joint_transforms`) for each bone in
    /// `self.bound.attached_bones` into `out`, reusing internal scratch buffers.
    pub fn joint_matrices_metres_into(
        &mut self,
        skeleton_world_metres: &[Mat4],
        out: &mut Vec<Mat4>,
    ) {
        self.build_combined_pose(skeleton_world_metres);
        let base_n = self.bound.base_bone_count;
        let cloth_n = self.bound.attached_bones.len();

        // Start from animated cloth bone poses so bones without particles still follow their parent.
        self.scratch_posed.clear();
        self.scratch_posed
            .extend_from_slice(&self.scratch_pose[base_n..base_n + cloth_n]);

        // Write back simulated particle positions and shortest-arc bone orientations.
        self.sim
            .bone_transforms_into(&self.scratch_pose, &mut self.scratch_bone_transforms);
        for &(bone_idx, xform) in &self.scratch_bone_transforms {
            if bone_idx >= base_n && bone_idx < base_n + cloth_n {
                self.scratch_posed[bone_idx - base_n] = xform;
            }
        }

        out.clear();
        out.extend(self.scratch_posed.iter().map(|&p| {
            let m = pose_gr2_to_mat4_metres(p);
            gr2::mul(&m, &gr2::HALF_TURN_Y)
        }));
    }

    /// Returns one Bevy model-space joint matrix (in metres, with `HALF_TURN_Y`
    /// applied to match `viewer::model::joint_transforms`) for each bone in
    /// `self.bound.attached_bones`.
    pub fn joint_matrices_metres(&mut self, skeleton_world_metres: &[Mat4]) -> Vec<Mat4> {
        let mut out = Vec::with_capacity(self.bound.attached_bones.len());
        self.joint_matrices_metres_into(skeleton_world_metres, &mut out);
        out
    }
}

/// Converts a Bevy world transform (model space -> world space, metres) into
/// SWTOR skeleton space -> world space (`.gr2` units).
#[inline]
pub fn bevy_world_to_sim_world(world_rot: Quat, world_pos_metres: Vec3) -> PoseTransform {
    PoseTransform {
        rot: (world_rot * Quat::from_rotation_y(std::f32::consts::PI)).normalize(),
        pos: world_pos_metres / GR2_TO_METRES,
    }
}

/// Converts a row-vector `gr2::Mat4` in metres to a rigid `PoseTransform` in `.gr2` units.
#[inline]
pub fn mat4_metres_to_pose_gr2(m: &Mat4) -> PoseTransform {
    let mat = GlamMat4::from_cols_array_2d(m);
    let rot = Quat::from_mat4(&mat).normalize();
    let pos = Vec3::new(m[3][0], m[3][1], m[3][2]) / GR2_TO_METRES;
    PoseTransform { rot, pos }
}

/// Converts a rigid `PoseTransform` in `.gr2` units to a row-vector `gr2::Mat4` in metres.
#[inline]
pub fn pose_gr2_to_mat4_metres(p: PoseTransform) -> Mat4 {
    GlamMat4::from_rotation_translation(p.rot.normalize(), p.pos * GR2_TO_METRES).to_cols_array_2d()
}

/// Binds a parsed `.clo` asset to `skeleton` using lowercase 32-bit FNV-1a bone
/// lookup (base skeleton first, then appended cloth bones).
pub fn bind(file: &clo::Cloth, skeleton: &gr2::Model) -> Result<BoundCloth, String> {
    let base_bone_count = skeleton.skeleton.len();
    let mut base_by_hash: HashMap<u32, usize> = HashMap::with_capacity(base_bone_count);
    for (i, bone) in skeleton.skeleton.iter().enumerate() {
        base_by_hash
            .entry(clo::fnv1a_lower(&bone.name))
            .or_insert(i);
    }

    // First register all cloth bone names by lowercase FNV-1a hash.
    let mut cloth_by_hash: HashMap<u32, usize> = HashMap::with_capacity(file.cloth_bones.len());
    for (i, cb) in file.cloth_bones.iter().enumerate() {
        let name = file.bone_name(cb.bone_name_idx);
        cloth_by_hash
            .entry(clo::fnv1a_lower(name))
            .or_insert(base_bone_count + i);
    }

    let ground_hash = clo::fnv1a_lower("vfx_groundbone");
    let resolve_bone = |name_idx: u32| -> Option<usize> {
        let name = file.bone_name(name_idx);
        if name.is_empty() {
            return None;
        }
        let hash = clo::fnv1a_lower(name);
        base_by_hash
            .get(&hash)
            .copied()
            .or_else(|| cloth_by_hash.get(&hash).copied())
            .or_else(|| (hash == ground_hash).then_some(GROUND_BONE_IDX))
    };

    // Build attached cloth bones.
    let mut attached_bones = Vec::with_capacity(file.cloth_bones.len());
    let mut cloth_bone_defs = Vec::with_capacity(file.cloth_bones.len());
    for (i, cb) in file.cloth_bones.iter().enumerate() {
        let name = file.bone_name(cb.bone_name_idx).to_string();
        let parent_name = file.bone_name(cb.parent_name_idx);
        let parent_idx = resolve_bone(cb.parent_name_idx)
            .ok_or_else(|| format!("{name}: skeleton has no parent bone {parent_name}"))?;
        let bone_to_parent = PoseTransform {
            rot: Quat::from_array(cb.bone_to_parent_rot).normalize(),
            pos: Vec3::from_array(cb.bone_to_parent_trans),
        };
        let r2b_pose = PoseTransform {
            rot: Quat::from_array(cb.root_to_bone_rot).normalize(),
            pos: Vec3::from_array(cb.root_to_bone_trans),
        };
        attached_bones.push(AttachedBone {
            name,
            parent_idx,
            bone_to_parent,
            inverse_bind_metres: pose_gr2_to_mat4_metres(r2b_pose),
        });
        cloth_bone_defs.push(ClothBoneDef {
            bone_idx: base_bone_count + i,
            rest_dir_local: Vec3::from_array(cb.rest_dir_local),
            start_particle: (cb.start_particle >= 0).then_some(cb.start_particle as usize),
            end_particle: (cb.end_particle >= 0).then_some(cb.end_particle as usize),
        });
    }

    // Build particle definitions.
    let mut particles = Vec::with_capacity(file.particles.len());
    for p in &file.particles {
        let bone_name = file.bone_name(p.bone_name_idx);
        let bone_idx = resolve_bone(p.bone_name_idx).ok_or_else(|| {
            format!("particle bone {bone_name} not found in skeleton or cloth bones")
        })?;
        particles.push(ClothParticleDef {
            bone_idx,
            damping: p.damping,
            movement_force_factor: p.movement_force_factor,
            inv_sim_weight: p.inv_sim_weight,
            is_pinned: p.is_pinned,
            is_fully_simulated: p.is_fully_simulated,
            collider_mask: p.collider_mask,
        });
    }

    let collidable_particles = file
        .collidable_particles
        .iter()
        .filter(|cp| (cp.particle_idx as usize) < particles.len())
        .map(|cp| CollidableParticleDef {
            particle_idx: cp.particle_idx as usize,
            collider_mask: cp.collider_mask,
            radius: cp.radius,
        })
        .collect();

    let edges = file
        .edges
        .iter()
        .filter(|e| (e.node1 as usize) < particles.len() && (e.node2 as usize) < particles.len())
        .map(|e| {
            let max_length = if e.max_length > 0.0 {
                e.max_length
            } else {
                e.rest_length * 1.25
            };
            ClothEdgeDef {
                node1: e.node1 as usize,
                node2: e.node2 as usize,
                rest_length: e.rest_length,
                min_length: e.min_length,
                max_length,
                spring_strength: e.spring_strength,
                weight_mode: e.weight_mode,
            }
        })
        .collect();

    // Colliders: resolve bone1 (required) and optional bone2 (for DualCapsule).
    // Preserve collider indices so bitmasks stay aligned; if a collider's primary
    // bone is missing, fail binding cleanly.
    let mut colliders = Vec::with_capacity(file.colliders.len().min(physics::cloth::MAX_COLLIDERS));
    for c in file.colliders.iter().take(physics::cloth::MAX_COLLIDERS) {
        let b1_name = file.bone_name(c.bone1_name_idx);
        let bone1_idx = resolve_bone(c.bone1_name_idx)
            .ok_or_else(|| format!("collider bone {b1_name} not found in skeleton"))?;
        let bone2_idx = resolve_bone(c.bone2_name_idx);
        let collider_type = match c.collider_type {
            clo::ColliderType::Plane => ColliderType::Plane,
            clo::ColliderType::Sphere => ColliderType::Sphere,
            clo::ColliderType::Capsule => ColliderType::Capsule,
            clo::ColliderType::DualCapsule => ColliderType::DualCapsule,
        };
        colliders.push(ClothColliderDef {
            local_rot: Quat::from_array(c.rot).normalize(),
            local_pos: Vec3::from_array(c.pos),
            bone1_idx,
            bone2_idx,
            collider_type,
            radius: c.radius,
            height: c.height,
            friction: c.friction,
        });
    }

    let angle_constraints = file
        .angle_constraints
        .iter()
        .filter(|a| {
            (a.node_a as usize) < particles.len()
                && (a.node_b as usize) < particles.len()
                && (a.node_c as usize) < particles.len()
        })
        .map(|a| ClothAngleDef {
            node_a: a.node_a as usize,
            node_b: a.node_b as usize,
            node_c: a.node_c as usize,
            spring_strength: a.spring_strength,
            cos_half_rest_angle: a.cos_half_rest_angle,
            weight_a: a.weight_a,
            weight_c: a.weight_c,
        })
        .collect();

    let triangles = file
        .triangles
        .iter()
        .filter(|t| {
            (t.p0 as usize) < particles.len()
                && (t.p1 as usize) < particles.len()
                && (t.p2 as usize) < particles.len()
        })
        .map(|t| ClothTriangleDef {
            p0: t.p0 as usize,
            p1: t.p1 as usize,
            p2: t.p2 as usize,
            collider_mask: t.collider_mask,
        })
        .collect();

    let def = ClothDef {
        gravity: Vec3::from_array(file.gravity),
        lod_scale: file.lod_scale,
        has_custom_lod_distances: file.has_custom_lod_distances(),
        lod_dist_sq: file.lod_dist_sq,
        bones: cloth_bone_defs,
        particles,
        collidable_particles,
        edges,
        colliders,
        angle_constraints,
        triangles,
    };

    Ok(BoundCloth {
        def,
        attached_bones,
        base_bone_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gr2::{Bone as Gr2Bone, Bounds, Kind, Model};

    fn test_skeleton() -> Model {
        let mut pelvis_local = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.1, 0.0, 1.0],
        ];
        pelvis_local[3][1] = 0.1;
        Model {
            kind: Kind::Skeleton,
            bounds: Bounds::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                Gr2Bone {
                    name: "Root".into(),
                    parent: None,
                    local: [
                        [1.0, 0.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                    ],
                    inverse_bind: Default::default(),
                },
                Gr2Bone {
                    name: "Pelvis".into(),
                    parent: Some(0),
                    local: pelvis_local,
                    inverse_bind: Default::default(),
                },
            ],
            attachments: vec![],
        }
    }

    #[test]
    fn binds_cloth_bones_after_skeleton_and_skins_identity_at_rest() {
        let skel = test_skeleton();
        let file = clo::Cloth {
            gravity: [0.0, -2.5, 0.0],
            flags: 0,
            lod_scale: 0.01,
            lod_dist_sq: [-1.0; 4],
            bone_names: vec!["Pelvis".into(), "cloth_0".into()],
            bone_name_hashes: vec![clo::fnv1a_lower("Pelvis"), clo::fnv1a_lower("cloth_0")],
            cloth_bones: vec![clo::ClothBone {
                bone_to_parent_rot: [0.0, 1.0, 0.0, 0.0], // 180 deg Y so W * H = Identity
                bone_to_parent_trans: [0.0, -0.02, 0.0],
                root_to_bone_rot: [0.0, 0.0, 0.0, 1.0],
                root_to_bone_trans: [0.0, -0.08, 0.0],
                rest_dir_local: [0.0, -1.0, 0.0],
                start_particle: -1,
                end_particle: -1,
                bone_name_idx: 1,
                parent_name_idx: 0,
            }],
            particles: vec![clo::Particle {
                damping: 0.2,
                movement_force_factor: 0.5,
                bone_name_idx: 1,
                inv_sim_weight: 1.0,
                is_pinned: true,
                is_fully_simulated: false,
                collider_mask: 0,
            }],
            init_positions: None,
            collidable_particles: vec![],
            edges: vec![],
            colliders: vec![],
            angle_constraints: vec![],
            triangles: vec![],
        };

        let bound = bind(&file, &skel).expect("bind succeeds");
        assert_eq!(bound.base_bone_count, 2);
        assert_eq!(bound.attached_bones.len(), 1);
        assert_eq!(bound.attached_bones[0].parent_idx, 1);

        let rest = swtor_world::skin::rest_world(&skel);
        let mut inst = ClothInstance::new(bound.clone());
        inst.snap_to_pose(&rest, Quat::IDENTITY, Vec3::ZERO);
        let joints = inst.joint_matrices_metres(&rest);
        // inverse_bind * joint_matrix should be identity at rest!
        let skin_mat = gr2::mul(&bound.attached_bones[0].inverse_bind_metres, &joints[0]);
        for (r, row) in skin_mat.iter().enumerate() {
            for (c, &val) in row.iter().enumerate() {
                let expected = if r == c { 1.0 } else { 0.0 };
                assert!(
                    (val - expected).abs() < 1e-4,
                    "skin_mat[{r}][{c}] = {val} (expected {expected})"
                );
            }
        }
    }

    #[test]
    fn joint_matrices_metres_into_matches_and_reuses_buffers() {
        let skel = test_skeleton();
        let file = clo::Cloth {
            gravity: [0.0, -2.5, 0.0],
            flags: 0,
            lod_scale: 0.01,
            lod_dist_sq: [-1.0; 4],
            bone_names: vec!["Pelvis".into(), "cloth_0".into(), "cloth_1".into()],
            bone_name_hashes: vec![
                clo::fnv1a_lower("Pelvis"),
                clo::fnv1a_lower("cloth_0"),
                clo::fnv1a_lower("cloth_1"),
            ],
            cloth_bones: vec![
                clo::ClothBone {
                    bone_to_parent_rot: [0.0, 0.0, 0.0, 1.0],
                    bone_to_parent_trans: [0.0, -0.02, 0.0],
                    root_to_bone_rot: [0.0, 0.0, 0.0, 1.0],
                    root_to_bone_trans: [0.0, -0.08, 0.0],
                    rest_dir_local: [0.0, -1.0, 0.0],
                    start_particle: 0,
                    end_particle: 1,
                    bone_name_idx: 1,
                    parent_name_idx: 0,
                },
                clo::ClothBone {
                    bone_to_parent_rot: [0.0, 0.0, 0.0, 1.0],
                    bone_to_parent_trans: [0.0, -0.02, 0.0],
                    root_to_bone_rot: [0.0, 0.0, 0.0, 1.0],
                    root_to_bone_trans: [0.0, -0.06, 0.0],
                    rest_dir_local: [0.0, -1.0, 0.0],
                    start_particle: -1,
                    end_particle: -1,
                    bone_name_idx: 2,
                    parent_name_idx: 1,
                },
            ],
            particles: vec![
                clo::Particle {
                    damping: 0.2,
                    movement_force_factor: 0.5,
                    bone_name_idx: 1,
                    inv_sim_weight: 1.0,
                    is_pinned: true,
                    is_fully_simulated: false,
                    collider_mask: 0,
                },
                clo::Particle {
                    damping: 0.2,
                    movement_force_factor: 0.5,
                    bone_name_idx: 2,
                    inv_sim_weight: 0.0,
                    is_pinned: false,
                    is_fully_simulated: true,
                    collider_mask: 0,
                },
            ],
            init_positions: None,
            collidable_particles: vec![],
            edges: vec![clo::Edge {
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

        let bound = bind(&file, &skel).expect("bind succeeds");
        let rest = swtor_world::skin::rest_world(&skel);
        let mut inst = ClothInstance::new(bound);
        inst.snap_to_pose(&rest, Quat::IDENTITY, Vec3::ZERO);

        let mut out = Vec::with_capacity(2);
        let ptr_before = out.as_ptr();
        let cap_before = out.capacity();
        for frame in 0..10 {
            inst.step(
                &rest,
                Quat::IDENTITY,
                Vec3::new(0.0, 0.0, -0.05 * frame as f32),
                1.0 / 60.0,
                None,
            );
            inst.joint_matrices_metres_into(&rest, &mut out);
            let direct = inst.joint_matrices_metres(&rest);
            assert_eq!(out.len(), direct.len());
            for (a, b) in out.iter().zip(&direct) {
                for r in 0..4 {
                    for c in 0..4 {
                        assert!((a[r][c] - b[r][c]).abs() < 1e-6);
                    }
                }
            }
        }
        assert_eq!(out.as_ptr(), ptr_before);
        assert_eq!(out.capacity(), cap_before);
    }

    /// The rows of cloth just below the waist stay on the body while a character
    /// stands still. The pinned waist row of these outfits sits inside the hip
    /// and back colliders, which must not throw the next row outward.
    /// Needs an install.
    #[test]
    fn live_waist_cloth_settles_against_the_body() {
        /// Largest outward movement of the first free row, in metres.
        const ROW_LIMIT: f32 = 0.05;
        /// Largest movement of any particle, in metres.
        const ANY_LIMIT: f32 = 0.12;

        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let read = |path: &str| {
            install
                .read(path)
                .and_then(Result::ok)
                .unwrap_or_else(|| panic!("the install has no {path}"))
        };
        for (body, piece) in [
            ("bfn", "chest_tightskin04_bfn_light_ge_mtx15_loin"),
            ("bmn", "chest_tightskin04_bmn_light_ge_mtx15_loin"),
            ("bfn", "chest_robe01_bfn_archetype"),
            ("bmn", "chest_armor02_bmn_heavy_jk_mtx16_cape"),
        ] {
            let skeleton = gr2::read(&read(&format!(
                "/resources/art/dynamic/spec/{body}new_skeleton.gr2"
            )))
            .expect("the skeleton reads");
            let file = clo::read(&read(&format!(
                "/resources/art/dynamic/chest/model/{piece}.clo"
            )))
            .expect("the cloth reads");
            let bound = bind(&file, &skeleton).expect("the cloth binds");
            let pelvis_idx = skeleton
                .skeleton
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case("Pelvis"))
                .expect("a pelvis bone");
            let rest = swtor_world::skin::rest_world(&skeleton);
            let mut inst = ClothInstance::new(bound);
            inst.snap_to_pose(&rest, Quat::IDENTITY, Vec3::ZERO);
            let start = inst.sim.pos.clone();
            let pelvis = mat4_metres_to_pose_gr2(&rest[pelvis_idx]).pos;

            for lod in [ClothLod::Lod0, ClothLod::Lod2] {
                inst.snap_to_pose(&rest, Quat::IDENTITY, Vec3::ZERO);
                inst.sim.set_lod(lod);
                for _ in 0..180 {
                    inst.step(&rest, Quat::IDENTITY, Vec3::ZERO, 1.0 / 60.0, None);
                }
                let def = &inst.sim.def;
                let mut row_len = 0;
                for (i, p) in def.particles.iter().enumerate() {
                    let moved = (inst.sim.pos[i] - start[i]) * GR2_TO_METRES;
                    assert!(
                        moved.length() < ANY_LIMIT,
                        "{piece} {lod:?}: particle {i} moved {moved:?} m"
                    );
                    let below_pinned = def.edges.iter().any(|e| {
                        (e.node1 == i && def.particles[e.node2].is_pinned)
                            || (e.node2 == i && def.particles[e.node1].is_pinned)
                    });
                    if p.is_pinned || !below_pinned {
                        continue;
                    }
                    row_len += 1;
                    let from_body = start[i] - pelvis;
                    let outward = Vec3::new(from_body.x, 0.0, from_body.z).normalize_or_zero();
                    assert!(
                        moved.dot(outward) < ROW_LIMIT,
                        "{piece} {lod:?}: the first free row moved out by {} m at particle {i}",
                        moved.dot(outward)
                    );
                }
                assert!(row_len > 0, "{piece}: no free row below a pinned one");
            }
        }
    }
}
