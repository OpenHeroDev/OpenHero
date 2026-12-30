//! Where a straight line, such as a blaster bolt's flight, meets the skin of a
//! body as it is posed now.

use bevy::prelude::*;
use viewer_bodies::SkinnedBody;

use crate::body_marks::{Bodies, NEAR, Skin, meet};

/// How far past its end a line is followed, in metres. A bolt can end at a
/// bone, or a little in front of the body.
const PAST_END: f32 = 0.5;

/// A place on a body's skin.
#[derive(Debug, Clone, Copy)]
pub struct SkinHit {
    /// The place in the world.
    pub at: Vec3,
    /// The place and the way the skin faces there, in the bind pose, which is
    /// the pose the body was modelled in.
    pub bind_at: Vec3,
    pub bind_normal: Vec3,
    /// The joint that holds this skin most, as the skin counts its joints.
    pub skin_joint: usize,
    /// The entity of that joint.
    pub joint: Entity,
    /// That joint's bone in the body's skeleton.
    pub bone: Option<usize>,
}

/// The first skin of `body` that the line from `from` to a little past `to`
/// meets. When the line misses, it is the skin nearest to the line, if that is
/// within 0.8 m.
///
/// This looks at every corner of the body's meshes, so call it for a hit and
/// not for every body in every frame.
pub fn skin_hit(
    bodies: &Bodies,
    meshes: &Assets<Mesh>,
    body: &SkinnedBody,
    from: Vec3,
    to: Vec3,
) -> Option<SkinHit> {
    let (shown, skin) = bodies.skin(body)?;
    let joints = bodies.joints(skin)?;
    let shown: Vec<&Mesh> = shown.iter().filter_map(|id| meshes.get(*id)).collect();
    let (at, found) = on_line(&shown, &joints, from, to)?;
    let joint = *skin.joints.get(found.joint)?;
    Some(SkinHit {
        at,
        bind_at: found.at,
        bind_normal: found.normal,
        skin_joint: found.joint,
        joint,
        bone: body
            .active_joints
            .iter()
            .find(|(_, entity)| *entity == joint)
            .map(|(bone, _)| *bone),
    })
}

/// The skin of `meshes` on the line, and its place in the world.
fn on_line(meshes: &[&Mesh], joints: &[Mat4], from: Vec3, to: Vec3) -> Option<(Vec3, Skin)> {
    let past = (to - from).try_normalize()? * PAST_END;
    let met = meet(meshes, joints, (from, to + past));
    let skin = met.touched.or_else(|| {
        let (off, skin) = met.nearest?;
        (off < NEAR * NEAR).then_some(skin)
    })?;
    let at = joints.get(skin.joint)?.transform_point3(skin.at);
    at.is_finite().then_some((at, skin))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body_marks::tests::post;

    #[test]
    fn a_line_meets_the_near_side_of_a_posed_body() {
        let post = post();
        // The upper half leans 1 m to the side of the lower half.
        let joints = [
            Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0)),
            Mat4::from_translation(Vec3::new(5.0, 0.0, 1.0)),
        ];
        let from = Vec3::new(-20.0, 1.5, 1.0);
        // It ends in front of the body, and still meets it.
        let (at, skin) = on_line(&[&post], &joints, from, Vec3::new(4.6, 1.5, 1.0)).expect("met");
        assert!(at.distance(Vec3::new(4.8, 1.5, 1.0)) < 0.1, "{at}");
        assert_eq!(skin.joint, 1);
        assert!(skin.at.distance(Vec3::new(-0.2, 1.5, 0.0)) < 0.1);
        assert!(skin.normal.x < -0.9);
    }

    #[test]
    fn a_line_beside_the_body_finds_the_nearest_skin_or_none() {
        let post = post();
        let still = [Mat4::IDENTITY; 2];
        let beside = |z| {
            let (from, to) = (Vec3::new(-9.0, 0.5, z), Vec3::new(0.0, 0.5, z));
            on_line(&[&post], &still, from, to)
        };
        let (at, skin) = beside(0.6).expect("near");
        assert!(at.z > 0.1 && (at.y - 0.5).abs() < 0.1, "{at}");
        assert_eq!(skin.joint, 0);
        assert!(beside(1.5).is_none());
        assert!(on_line(&[&post], &still, Vec3::Y, Vec3::Y).is_none());
    }
}
