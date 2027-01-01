//! The skin of a body as a few thousand points, for finding out cheaply where a
//! blade or a bolt touches it.
//!
//! A mesh is turned into points once, when it is hit for the first time, and the
//! points are kept. Every later hit looks at the points alone. They lie about 4 cm
//! apart on a person. They lie further apart on a very large droid, so that it does
//! not get many more points than a person. They also lie inside large triangles,
//! where the mesh itself has no corners.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;

use crate::body_marks::{NEAR, parts};

/// The least distance between two points, in metres.
const LEAST_GAP: f32 = 0.04;
/// About how many points a mesh gets at most. A larger mesh gets larger gaps.
const MOST: f32 = 4_000.0;
/// The most steps along one side of a triangle.
const MOST_STEPS: usize = 32;
/// How near a line has to come to a point to touch it, in metres. It is at least
/// the gap between the points.
const TOUCH: f32 = 0.06;
/// How many meshes are kept before those that are gone are thrown away.
const KEPT: usize = 256;

/// A point of the skin in the bind pose, the way the skin faces there, and the
/// joint that holds it most.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Point {
    pub at: Vec3,
    pub normal: Vec3,
    pub joint: usize,
}

/// The points of one mesh.
#[derive(Debug)]
pub(crate) struct Points {
    points: Vec<Point>,
    /// About how far apart they lie, in metres.
    gap: f32,
}

impl Points {
    /// Spreads points over the triangles of a skinned mesh.
    pub(crate) fn of(mesh: &Mesh) -> Option<Self> {
        let parts = parts(mesh)?;
        let count = parts.at.len();
        let indices: Vec<usize> = match mesh.indices() {
            Some(list) => list.iter().collect(),
            None => (0..count).collect(),
        };
        let corner = |i: usize| Vec3::from_array(parts.at[i]);
        let triangles: Vec<[usize; 3]> = indices
            .chunks_exact(3)
            .filter(|t| t.iter().all(|i| *i < count))
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        let area: f32 = triangles
            .iter()
            .map(|&[a, b, c]| {
                let (a, b, c) = (corner(a), corner(b), corner(c));
                (b - a).cross(c - a).length() / 2.0
            })
            .filter(|area| area.is_finite())
            .sum();
        let gap = (area / MOST).sqrt().max(LEAST_GAP);
        let holder = |i: usize| {
            let weights = parts.weights[i];
            let most = (1..4).fold(0, |m, k| if weights[k] > weights[m] { k } else { m });
            usize::from(parts.joints[i][most])
        };
        let mut taken = HashSet::new();
        let mut points = Vec::new();
        for corners in triangles {
            let at = corners.map(corner);
            let normals = corners.map(|i| Vec3::from_array(parts.normals[i]));
            let held = corners.map(holder);
            let longest = at[0]
                .distance(at[1])
                .max(at[1].distance(at[2]))
                .max(at[2].distance(at[0]));
            if !longest.is_finite() {
                continue;
            }
            let steps = ((longest / gap).ceil() as usize).clamp(1, MOST_STEPS);
            for i in 0..=steps {
                for j in 0..=steps - i {
                    let share = [i, j, steps - i - j].map(|n| n as f32 / steps as f32);
                    let mix = |v: [Vec3; 3]| v[0] * share[0] + v[1] * share[1] + v[2] * share[2];
                    let Some(normal) = mix(normals).try_normalize() else {
                        continue;
                    };
                    let at = mix(at);
                    let nearest = (1..3).fold(0, |m, k| if share[k] > share[m] { k } else { m });
                    let joint = held[nearest];
                    // Both sides of a thin plate keep their points.
                    let side = normal.abs().max_position();
                    let key = (
                        joint,
                        (at / gap).floor().as_ivec3(),
                        (side, normal[side] > 0.0),
                    );
                    if taken.insert(key) {
                        points.push(Point { at, normal, joint });
                    }
                }
            }
        }
        (!points.is_empty()).then_some(Points { points, gap })
    }
}

/// The points of the meshes that were hit.
#[derive(Default)]
pub struct SkinPoints(HashMap<AssetId<Mesh>, Option<Arc<Points>>>);

impl SkinPoints {
    /// The points of the meshes `ids`. A mesh that is asked for the first time is
    /// read here.
    pub(crate) fn of(&mut self, ids: &[AssetId<Mesh>], meshes: &Assets<Mesh>) -> Vec<Arc<Points>> {
        if self.0.len() >= KEPT {
            self.0.retain(|id, _| meshes.contains(*id));
        }
        ids.iter()
            .filter_map(|id| {
                if let Some(known) = self.0.get(id) {
                    return known.clone();
                }
                let made = Points::of(meshes.get(*id)?).map(Arc::new);
                self.0.insert(*id, made.clone());
                made
            })
            .collect()
    }
}

/// The skin that a line from `from` to `to` touches first, and the skin nearest
/// to the line with its distance. Only skin that faces the start of the line
/// counts. `joints` carry the bind pose into the world.
fn search(
    skins: &[Arc<Points>],
    joints: &[Mat4],
    (from, to): (Vec3, Vec3),
) -> (Option<Point>, Option<(f32, Point)>) {
    // The line goes into the bind pose of each joint, so no point has to be posed.
    let lines: Vec<Option<(Vec3, Vec3, f32)>> = joints
        .iter()
        .map(|joint| {
            let back = joint.inverse();
            let (a, b) = (back.transform_point3(from), back.transform_point3(to));
            let along = b - a;
            (a.is_finite() && b.is_finite() && along.length_squared() > 1e-6)
                .then(|| (a, along, 1.0 / along.length_squared()))
        })
        .collect();
    let (mut first, mut touched) = (f32::MAX, None);
    let mut nearest: Option<(f32, Point)> = None;
    for skin in skins {
        let touch = skin.gap.max(TOUCH).powi(2);
        for point in &skin.points {
            let Some((start, along, inverse)) = lines.get(point.joint).copied().flatten() else {
                continue;
            };
            let t = ((point.at - start).dot(along) * inverse).clamp(0.0, 1.0);
            let off = point.at.distance_squared(start + along * t);
            let touches = off < touch && t < first;
            let nearer = nearest.is_none_or(|(least, _)| off < least);
            if !touches && !nearer || point.normal.dot(along) >= 0.0 {
                continue;
            }
            if touches {
                first = t;
                touched = Some(*point);
            }
            if nearer {
                nearest = Some((off, *point));
            }
        }
    }
    (touched, nearest.map(|(off, point)| (off.sqrt(), point)))
}

/// The skin that a shot along the line meets first. When the line misses, it is
/// the skin nearest to the line, if that is within 0.8 m.
pub(crate) fn on_line(skins: &[Arc<Points>], joints: &[Mat4], line: (Vec3, Vec3)) -> Option<Point> {
    let (touched, nearest) = search(skins, joints, line);
    touched.or_else(|| {
        nearest
            .filter(|(off, _)| *off < NEAR)
            .map(|(_, point)| point)
    })
}

/// The skin that a blade touches.
pub(crate) fn on_blade(
    skins: &[Arc<Points>],
    joints: &[Mat4],
    blade: (Vec3, Vec3),
) -> Option<Point> {
    search(skins, joints, blade).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body_marks::tests::post;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};

    /// A box that one joint holds, with corners at its edges only.
    fn hull(half: Vec3, middle: Vec3) -> Mesh {
        let (mut at, mut normals, mut indices) = (vec![], vec![], vec![]);
        for axis in 0..3 {
            for sign in [-1.0, 1.0] {
                let mut normal = Vec3::ZERO;
                normal[axis] = sign;
                let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                let base = at.len() as u32;
                for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let mut corner = normal;
                    corner[a] = x;
                    corner[b] = y;
                    at.push((middle + corner * half).to_array());
                    normals.push(normal.to_array());
                }
                indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
            }
        }
        let count = at.len();
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, at)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(vec![[0; 4]; count]),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_WEIGHT,
            vec![[1.0f32, 0.0, 0.0, 0.0]; count],
        )
        .with_inserted_indices(Indices::U32(indices))
    }

    #[test]
    fn a_large_hull_has_points_between_its_corners() {
        // A war droid's body, 4 m wide, 5 m high and 4 m deep.
        let hull = hull(Vec3::new(2.0, 2.5, 2.0), Vec3::Y * 2.5);
        let points = Points::of(&hull).expect("points");
        assert!(points.points.len() < 20_000, "{}", points.points.len());
        let skins = [Arc::new(points)];
        for (x, y) in [(0.0, 1.0), (1.3, 3.1), (-1.7, 0.4)] {
            let line = (Vec3::new(x, y, 12.0), Vec3::new(x, y, 0.0));
            let met = on_line(&skins, &[Mat4::IDENTITY], line).expect("met");
            assert!(met.at.distance(Vec3::new(x, y, 2.0)) < 0.25, "{}", met.at);
            assert!(met.normal.z > 0.99);
        }
    }

    #[test]
    fn a_line_meets_the_near_side_of_a_posed_body() {
        let skins = [Arc::new(Points::of(&post()).expect("points"))];
        // The upper half leans 1 m to the side of the lower half.
        let joints = [
            Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0)),
            Mat4::from_translation(Vec3::new(5.0, 0.0, 1.0)),
        ];
        let line = (Vec3::new(-2.0, 1.5, 1.0), Vec3::new(5.0, 1.5, 1.0));
        let met = on_line(&skins, &joints, line).expect("met");
        let at = joints[met.joint].transform_point3(met.at);
        assert_eq!(met.joint, 1);
        assert!(at.distance(Vec3::new(4.8, 1.5, 1.0)) < 0.1, "{at}");
        assert!(met.normal.x < -0.9);
        // Far beside the body there is nothing.
        let beside = (Vec3::new(-2.0, 1.5, 4.0), Vec3::new(5.0, 1.5, 4.0));
        assert!(on_line(&skins, &joints, beside).is_none());
        assert!(on_blade(&skins, &joints, beside).is_none());
    }

    #[test]
    fn a_mesh_is_read_once() {
        let mut meshes = Assets::<Mesh>::default();
        let post = meshes.add(post());
        let mut skins = SkinPoints::default();
        let first = skins.of(&[post.id()], &meshes);
        let again = skins.of(&[post.id()], &meshes);
        assert!(Arc::ptr_eq(&first[0], &again[0]));
    }
}
