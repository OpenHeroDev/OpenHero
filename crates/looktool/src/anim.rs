//! Static rest/bind-pose skeleton rig helper for the Outfit Designer.
//!
//! Evaluates hierarchical `.gr2` skeletons in rest pose via
//! `swtor_world::models` (`rest_joints`) and `swtor_world::skin` (`rest_world`,
//! `inverse_bind_rest`), exposing GPU-ready skinning matrices and
//! model-space attachment socket transforms (`RightWeapon`, `LeftWeapon`,
//! `Head`, stow sockets) without `.jba` clip decoding or cloth physics.

use std::collections::HashMap;

use fmt_swtor::gr2::{self, Mat4 as Gr2Mat4};
use swtor_world::models::rest_joints;
use swtor_world::skin::{inverse_bind_rest, joint_matrix, rest_world};

/// Evaluates static rest/bind-pose skinning matrices and weapon/head
/// attachment socket transforms for a `.gr2` skeleton.
#[derive(Debug, Clone)]
pub struct CharacterRigPlayer {
    /// Full per-bone skinning matrices in column-major order for GLSL UBO,
    /// bone texture, or per-submesh compacted palettes.
    pub bone_matrices: Vec<glam::Mat4>,
    /// Ordered bone names matching `bone_matrices` 1:1.
    pub bone_names: Vec<String>,
    /// Model-space rest transform of the `RightWeapon` socket bone.
    pub right_hand: glam::Mat4,
    /// Model-space rest transform of the `LeftWeapon` socket bone.
    pub left_hand: glam::Mat4,
    /// Model-space rest transform of the `Head` bone.
    pub head: glam::Mat4,

    skeleton: Option<gr2::Model>,
    socket_matrices: Vec<glam::Mat4>,
    bone_index_by_lower: HashMap<String, usize>,
}

impl Default for CharacterRigPlayer {
    fn default() -> Self {
        Self::empty()
    }
}

impl CharacterRigPlayer {
    /// Creates an empty rig player with no skeleton loaded.
    pub fn empty() -> Self {
        Self {
            bone_matrices: Vec::new(),
            bone_names: Vec::new(),
            right_hand: glam::Mat4::IDENTITY,
            left_hand: glam::Mat4::IDENTITY,
            head: glam::Mat4::IDENTITY,
            skeleton: None,
            socket_matrices: Vec::new(),
            bone_index_by_lower: HashMap::new(),
        }
    }

    /// Initializes a rig player from a `.gr2` skeleton in static rest/bind pose.
    pub fn from_skeleton(skeleton: gr2::Model) -> Self {
        let base_count = skeleton.skeleton.len();
        let rest_world_matrices: Vec<Gr2Mat4> = rest_world(&skeleton);
        let base_inverse_bind: Vec<Gr2Mat4> = inverse_bind_rest(&skeleton);

        let mut bone_names = Vec::with_capacity(base_count);
        let mut bone_index_by_lower = HashMap::with_capacity(base_count);
        let mut bone_matrices = Vec::with_capacity(base_count);
        let mut socket_matrices = Vec::with_capacity(base_count);

        for (i, bone) in skeleton.skeleton.iter().enumerate() {
            bone_names.push(bone.name.clone());
            bone_index_by_lower
                .entry(bone.name.to_ascii_lowercase())
                .or_insert(i);

            let skin_row = joint_matrix(&base_inverse_bind[i], &rest_world_matrices[i]);
            bone_matrices.push(sanitize_mat4(glam::Mat4::from_cols_array_2d(&skin_row)));

            let socket_row = gr2::mul(&rest_world_matrices[i], &gr2::HALF_TURN_Y);
            socket_matrices.push(sanitize_mat4(glam::Mat4::from_cols_array_2d(&socket_row)));
        }

        let mut player = Self {
            bone_matrices,
            bone_names,
            right_hand: glam::Mat4::IDENTITY,
            left_hand: glam::Mat4::IDENTITY,
            head: glam::Mat4::IDENTITY,
            skeleton: Some(skeleton),
            socket_matrices,
            bone_index_by_lower,
        };
        player.refresh_sockets();
        player
    }

    /// Returns the number of bones in the skeleton.
    pub fn bone_count(&self) -> usize {
        self.bone_matrices.len()
    }

    /// Returns the base skeleton's rest joint positions in metres (`swtor_world::models::rest_joints`).
    pub fn rest_joints_metres(&self) -> Vec<[f32; 3]> {
        self.skeleton.as_ref().map(rest_joints).unwrap_or_default()
    }

    /// Looks up a bone index by case-insensitive name (`RightWeapon`,
    /// `LeftWeapon`, `Head`, `socket_saber_left`, etc.).
    pub fn bone_index(&self, name: &str) -> Option<usize> {
        self.bone_index_by_lower
            .get(&name.trim().to_ascii_lowercase())
            .copied()
    }

    /// Returns the model-space rest transform for any named bone.
    pub fn bone_transform(&self, name: &str) -> Option<glam::Mat4> {
        self.bone_index(name)
            .and_then(|idx| self.socket_matrices.get(idx).copied())
    }

    /// Returns the underlying `.gr2` skeleton model, if loaded.
    pub fn skeleton(&self) -> Option<&gr2::Model> {
        self.skeleton.as_ref()
    }

    /// Evaluates the rig cleanly at bind pose (static rest pose, ignoring `dt`
    /// and `playing` while preserving deterministic finite transforms).
    pub fn step(&mut self, _dt: f32, _playing: bool) {
        self.refresh_sockets();
    }

    /// Resets cached socket transforms to the skeleton's rest bind pose.
    pub fn reset_to_bind_pose(&mut self) {
        self.refresh_sockets();
    }

    fn refresh_sockets(&mut self) {
        self.right_hand = self
            .bone_transform("RightWeapon")
            .unwrap_or(glam::Mat4::IDENTITY);
        self.left_hand = self
            .bone_transform("LeftWeapon")
            .unwrap_or(glam::Mat4::IDENTITY);
        self.head = self.bone_transform("Head").unwrap_or(glam::Mat4::IDENTITY);
    }
}

fn sanitize_mat4(m: glam::Mat4) -> glam::Mat4 {
    if m.is_finite() {
        m
    } else {
        glam::Mat4::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gr2::{Bone, Bounds, Kind, Model};

    fn identity_gr2() -> Gr2Mat4 {
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    }

    fn translation_gr2(x: f32, y: f32, z: f32) -> Gr2Mat4 {
        let mut m = identity_gr2();
        m[3] = [x, y, z, 1.0];
        m
    }

    fn test_skeleton() -> Model {
        Model {
            kind: Kind::Skeleton,
            bounds: Bounds::default(),
            meshes: Vec::new(),
            materials: Vec::new(),
            skeleton: vec![
                Bone {
                    name: "Root".into(),
                    parent: None,
                    local: identity_gr2(),
                    inverse_bind: identity_gr2(),
                },
                Bone {
                    name: "Head".into(),
                    parent: Some(0),
                    local: translation_gr2(0.0, 0.16, 0.0),
                    inverse_bind: identity_gr2(),
                },
                Bone {
                    name: "RightWeapon".into(),
                    parent: Some(0),
                    local: translation_gr2(-0.04, 0.09, 0.02),
                    inverse_bind: identity_gr2(),
                },
                Bone {
                    name: "LeftWeapon".into(),
                    parent: Some(0),
                    local: translation_gr2(0.04, 0.09, 0.02),
                    inverse_bind: identity_gr2(),
                },
            ],
            attachments: Vec::new(),
        }
    }

    #[test]
    fn bind_pose_produces_identity_skinning_and_finite_sockets() {
        let skel = test_skeleton();
        let mut rig = CharacterRigPlayer::from_skeleton(skel);
        assert_eq!(
            rig.bone_names,
            ["Root", "Head", "RightWeapon", "LeftWeapon"]
        );
        assert_eq!(rig.bone_matrices.len(), 4);
        assert_eq!(rig.bone_count(), 4);

        let before = rig.bone_matrices.clone();
        rig.step(f32::NAN, true);
        rig.step(0.016, true);
        rig.step(0.5, false);
        assert_eq!(rig.bone_matrices, before);

        for m in &rig.bone_matrices {
            assert!(m.is_finite());
            let diff = (*m - glam::Mat4::IDENTITY)
                .to_cols_array()
                .iter()
                .map(|v| v.abs())
                .fold(0.0f32, f32::max);
            assert!(
                diff < 1e-5,
                "expected identity skinning at bind pose, diff={diff}"
            );
        }

        // Sockets are in model space (half-turn Y from skeleton space, scaled by 10).
        assert!(rig.head.is_finite());
        assert!(rig.right_hand.is_finite());
        assert!(rig.left_hand.is_finite());
        let head_pos = rig.head.w_axis.truncate();
        assert!((head_pos - glam::Vec3::new(0.0, 1.6, 0.0)).length() < 1e-4);
        let right_pos = rig.right_hand.w_axis.truncate();
        assert!((right_pos - glam::Vec3::new(0.4, 0.9, -0.2)).length() < 1e-4);
        let left_pos = rig.left_hand.w_axis.truncate();
        assert!((left_pos - glam::Vec3::new(-0.4, 0.9, -0.2)).length() < 1e-4);

        assert_eq!(rig.bone_transform("head"), Some(rig.head));
        assert_eq!(rig.bone_transform("rightweapon"), Some(rig.right_hand));
        assert_eq!(rig.bone_transform("leftweapon"), Some(rig.left_hand));
        assert_eq!(rig.bone_transform("unknown_bone"), None);
    }

    #[test]
    fn empty_rig_steps_cleanly_without_panicking() {
        let mut rig = CharacterRigPlayer::empty();
        assert_eq!(rig.bone_count(), 0);
        assert!(rig.rest_joints_metres().is_empty());
        rig.step(0.016, true);
        rig.reset_to_bind_pose();
        assert_eq!(rig.right_hand, glam::Mat4::IDENTITY);
        assert_eq!(rig.left_hand, glam::Mat4::IDENTITY);
        assert_eq!(rig.head, glam::Mat4::IDENTITY);
    }
}
