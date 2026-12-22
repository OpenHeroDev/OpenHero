//! Model and clip math without a renderer: which way a mesh's triangles
//! wind, which clip bone matches which skeleton bone, and where a skeleton's
//! joints sit at a moment into a clip. The viewer turns these answers into
//! meshes; nothing here needs a window, so it is tested without a GPU.

use fmt_swtor::gr2;
use fmt_swtor::jba::Jba;

use crate::occlusion::Box3;
use crate::spawners::GR2_TO_METRES;

/// Whether these triangles of a mesh wind the way its own normals say they
/// face (counter-clockwise, as most renderers draw front faces). Decided by
/// majority, so a few odd triangles don't flip a whole model.
pub fn winds_counter_clockwise(m: &gr2::Mesh) -> bool {
    winds(m, &m.indices)
}

/// [`winds_counter_clockwise`] for a subset of a mesh's triangles, which is
/// how a mesh split by material is checked one part at a time.
pub fn winds(m: &gr2::Mesh, indices: &[u16]) -> bool {
    let mut votes = 0i64;
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize].position);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let face = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let n = m.vertices[t[0] as usize].normal;
        let dot = face[0] * n[0] + face[1] * n[1] + face[2] * n[2];
        votes += dot.signum() as i64;
    }
    votes >= 0
}

/// [`winds`] for a compact [`gr2::StaticMesh`].
pub fn winds_static(m: &gr2::StaticMesh, indices: &[u16]) -> bool {
    let mut votes = 0i64;
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize].position);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let face = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let n = m.vertices[t[0] as usize].normal;
        let dot = face[0] * n[0] + face[1] * n[1] + face[2] * n[2];
        votes += dot.signum() as i64;
    }
    votes >= 0
}

/// The box a part of a mesh fills, in metres. A mesh split by material draws
/// one part at a time, and what a part hides, or is hidden by, goes by its
/// own box rather than the whole model's.
/// Whether a mesh is drawn. A mesh with no vertices is not. Nor is a
/// position-only mesh (12-byte vertices, which the game names
/// `generated_collision`): it is the invisible shell the game collides
/// with, and has no normals or texture coordinates to draw with. Walking
/// still uses it, because `collision` reads every placed triangle apart
/// from what is drawn. The viewer and `tor occlusion` both ask this, so
/// they agree part for part.
pub fn drawn(m: &gr2::Mesh) -> bool {
    !m.vertices.is_empty() && m.vertex_size >= 24
}

/// [`drawn`] for a compact [`gr2::StaticMesh`].
pub fn drawn_static(m: &gr2::StaticMesh) -> bool {
    !m.vertices.is_empty() && m.vertex_size >= 24
}

/// A mesh's level of detail when its model stores several as separate
/// meshes: the number after a final `_l` or `_lod` in its name (`_l0` is
/// the finest). SWTOR's SpeedTree trees carry `_l0`, `_l1` and `_l2`, each a
/// whole tree; drawn together they cost 35% of Tython's vertices.
pub fn lod_level(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    for tag in ["_lod", "_l"] {
        if let Some(at) = lower.rfind(tag) {
            let digits = &lower[at + tag.len()..];
            if !digits.is_empty() && digits.len() <= 2 && digits.bytes().all(|b| b.is_ascii_digit())
            {
                return digits.parse().ok();
            }
        }
    }
    None
}

/// For each drawn mesh of a model that stores levels of detail, its level
/// and the model's coarsest level; `None` for a mesh of a model with only
/// one level.
pub fn lod_levels(model: &gr2::Model) -> Vec<Option<(u32, u32)>> {
    let levels: Vec<Option<u32>> = model.meshes.iter().map(|m| lod_level(&m.name)).collect();
    let coarsest = levels.iter().flatten().copied().max().unwrap_or(0);
    levels
        .into_iter()
        .map(|l| l.filter(|_| coarsest > 0).map(|l| (l, coarsest)))
        .collect()
}

/// [`lod_levels`] for a compact [`gr2::StaticModel`].
pub fn lod_levels_static(model: &gr2::StaticModel) -> Vec<Option<(u32, u32)>> {
    let levels: Vec<Option<u32>> = model.meshes.iter().map(|m| lod_level(&m.name)).collect();
    let coarsest = levels.iter().flatten().copied().max().unwrap_or(0);
    levels
        .into_iter()
        .map(|l| l.filter(|_| coarsest > 0).map(|l| (l, coarsest)))
        .collect()
}

pub fn part_bounds(m: &gr2::Mesh, indices: &[u16]) -> Box3 {
    Box3::of_points(
        indices
            .iter()
            .map(|i| m.vertices[*i as usize].position.map(|x| x * GR2_TO_METRES)),
    )
    .unwrap_or(Box3::new([0.0; 3], [0.0; 3]))
}

/// [`part_bounds`] for a compact [`gr2::StaticMesh`].
pub fn part_bounds_static(m: &gr2::StaticMesh, indices: &[u16]) -> Box3 {
    Box3::of_points(
        indices
            .iter()
            .map(|i| m.vertices[*i as usize].position.map(|x| x * GR2_TO_METRES)),
    )
    .unwrap_or(Box3::new([0.0; 3], [0.0; 3]))
}

/// Every joint's rest place, in metres, y up: the skeleton as its bones
/// place each other, before any clip. A look assembled from parts is drawn
/// here until it is skinned.
pub fn rest_joints(skeleton: &gr2::Model) -> Vec<[f32; 3]> {
    skeleton
        .world_transforms()
        .iter()
        .map(|m| [m[3][0], m[3][1], m[3][2]].map(|x| x * GR2_TO_METRES))
        .collect()
}

/// For each skeleton bone, the clip bone of the same name, if any.
pub fn match_bones(skeleton: &gr2::Model, clip: &Jba) -> Vec<Option<usize>> {
    skeleton
        .skeleton
        .iter()
        .map(|b| {
            clip.bones
                .iter()
                .position(|c| c.name.as_deref() == Some(b.name.as_str()))
        })
        .collect()
}

/// Every joint's place at `seconds` into the clip, in metres, y up. The
/// skeleton is y up already, in units of 10 m.
pub fn mannequin_joints(
    skeleton: &gr2::Model,
    clip: &Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
) -> Vec<[f32; 3]> {
    let pose = clip.skeleton_pose_at(seconds);
    let index: std::collections::HashMap<&str, usize> = skeleton
        .skeleton
        .iter()
        .zip(clip_bone)
        .filter_map(|(b, c)| Some((b.name.as_str(), (*c)?)))
        .collect();
    skeleton
        .posed(&|name: &str| index.get(name).map(|&i| pose[i]))
        .iter()
        .map(|m| [m[3][0], m[3][1], m[3][2]].map(|x| x * GR2_TO_METRES))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lod_names() {
        assert_eq!(lod_level("tyt_speedtree_main_pine02_l2"), Some(2));
        assert_eq!(lod_level("rock_lod1"), Some(1));
        assert_eq!(lod_level("wall_large"), None);
        assert_eq!(lod_level("all_arch_l"), None);
    }
    use fmt_swtor::gr2::{Mesh as GMesh, Vertex};

    fn quad(indices: Vec<u16>) -> GMesh {
        let v = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            normal: [0.0, 0.0, 1.0],
            ..Default::default()
        };
        GMesh {
            name: "quad".into(),
            vertex_size: 24,
            vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)],
            indices,
            pieces: vec![],
            bones: vec![],
        }
    }

    #[test]
    fn a_part_box_is_in_metres_and_reads_only_the_vertices_it_names() {
        let mesh = quad(vec![0, 1, 2, 0, 2, 3]);
        let bounds = part_bounds(&mesh, &[0, 1, 2, 0, 2, 3]);
        assert_eq!(bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.max, [10.0, 10.0, 0.0], "a unit is 10 m");
        // A part that names two corners keeps only those.
        let bounds = part_bounds(&mesh, &[0, 1]);
        assert_eq!(bounds.max, [10.0, 0.0, 0.0]);
    }

    #[test]
    fn rest_joints_follow_the_bones_own_placement() {
        let local = |at: [f32; 3]| {
            let mut m = [[0.0f32; 4]; 4];
            m[0][0] = 1.0;
            m[1][1] = 1.0;
            m[2][2] = 1.0;
            m[3][3] = 1.0;
            m[3][0] = at[0];
            m[3][1] = at[1];
            m[3][2] = at[2];
            m
        };
        let skeleton = gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                gr2::Bone {
                    name: "Root".into(),
                    parent: None,
                    local: local([1.0, 2.0, 3.0]),
                    inverse_bind: local([0.0; 3]),
                },
                gr2::Bone {
                    name: "Head".into(),
                    parent: Some(0),
                    local: local([0.0, 0.0, 1.0]),
                    inverse_bind: local([0.0; 3]),
                },
            ],
            attachments: vec![],
        };
        let joints = rest_joints(&skeleton);
        let at = |v: [f32; 3]| v.map(|x| x * GR2_TO_METRES);
        assert_eq!(joints[0], at([1.0, 2.0, 3.0]));
        assert_eq!(joints[1], at([1.0, 2.0, 4.0]));
    }

    #[test]
    fn winding_follows_the_normals() {
        // Facing +z: counter-clockwise seen from +z.
        assert!(winds_counter_clockwise(&quad(vec![0, 1, 2, 0, 2, 3])));
        assert!(!winds_counter_clockwise(&quad(vec![0, 2, 1, 0, 3, 2])));
    }
}
