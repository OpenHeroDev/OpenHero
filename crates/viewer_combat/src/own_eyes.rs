//! The first person view looks from the eyes of the character's own body. The
//! camera takes only a part of the head's motion, so the body moves by the rest.
//! Its eyes are always where the camera is, and no shoulder gets into the picture.

use bevy::prelude::*;
use play::camera::{EYE_HEIGHT, EyeFollow, Rig};
use viewer_bodies::own_body::OwnBody;

/// The player's body in the pose that was drawn last.
pub struct OwnPose {
    /// The joint of the head, as it stands on the body.
    pub head: Vec3,
    /// Where the eyes are, from that joint, while the character looks ahead.
    pub eyes: Vec3,
    /// How upright the neck is ([`viewer_bodies::own_body::upright`]).
    pub upright: f32,
    /// The size of the body.
    pub size: Vec3,
}

/// What the first person view remembers from one frame to the next.
#[derive(Default)]
pub struct OwnEyes {
    follow: EyeFollow,
    lies: bool,
}

/// A body whose neck is more upright than this is shown, and one whose neck is less
/// upright than the other number is not. In a roll the camera would look through
/// the body.
const SHOWN_UPRIGHT: f32 = 0.6;
const HIDDEN_UPRIGHT: f32 = 0.4;

impl OwnEyes {
    /// Puts the camera of `rig` at the character's eyes, and answers how far the
    /// body has to move for that. `body_yaw` is the way that the body faces, and
    /// `bob` is how much of the head's motion the camera takes.
    pub fn step(
        &mut self,
        rig: &mut Rig,
        pose: Option<&OwnPose>,
        body_yaw: f32,
        bob: f32,
        dt: f32,
    ) -> Vec3 {
        let Some(pose) = pose.filter(|_| rig.into_head > 0.0) else {
            *self = Self::default();
            rig.eyes = [0.0; 3];
            return Vec3::ZERO;
        };
        self.lies = if self.lies {
            pose.upright < SHOWN_UPRIGHT
        } else {
            pose.upright < HIDDEN_UPRIGHT
        };
        let look = viewer::first_person_frame(rig.yaw);
        let body = viewer::first_person_frame(body_yaw);
        let eyes = look.inverse() * (body * (pose.size * pose.head)) + pose.size * pose.eyes;
        let camera = Vec3::from(self.follow.step(eyes.to_array(), bob, dt));
        rig.eyes = (camera - Vec3::Y * EYE_HEIGHT).to_array();
        look * (camera - eyes) * rig.head_share()
    }

    /// What the world's camera shows of the body while it is in the head.
    pub fn shown(&self, rig: &Rig, pose: Option<&OwnPose>) -> OwnBody {
        if pose.is_some() && rig.into_head >= 1.0 && !self.lies {
            OwnBody::NoHead
        } else {
            OwnBody::OnlyShadow
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    fn pose(head: Vec3, upright: f32) -> OwnPose {
        OwnPose {
            head,
            eyes: Vec3::new(0.0, 0.08, 0.12),
            upright,
            size: Vec3::splat(1.05),
        }
    }

    fn in_head(yaw: f32) -> Rig {
        Rig {
            yaw,
            into_head: 1.0,
            ..Rig::default()
        }
    }

    #[test]
    fn the_eyes_of_the_body_are_always_where_the_camera_is() {
        for (yaw, body_yaw) in [(0.0, 0.0), (1.2, 0.7), (4.0, 5.1)] {
            let mut eyes = OwnEyes::default();
            let mut rig = in_head(yaw);
            for frame in 0..200 {
                let t = frame as f32 * FRAME;
                // A run, and then a low guard far ahead of the feet.
                let head = if frame < 100 {
                    Vec3::new(0.03 * (t * 9.0).sin(), 1.6 + 0.04 * (t * 18.0).sin(), 0.2)
                } else {
                    Vec3::new(-0.15, 1.2, 0.35)
                };
                let now = pose(head, 0.9);
                let shift = eyes.step(&mut rig, Some(&now), body_yaw, 0.5, FRAME);
                let (camera, ..) = viewer::camera_view(&rig, Vec3::ZERO, &Default::default());
                let body = viewer::first_person_frame(body_yaw) * (now.size * now.head);
                let seen = shift + body + viewer::first_person_frame(yaw) * (now.size * now.eyes);
                assert!((seen - camera).length() < 1e-4, "{frame}: {seen} {camera}");
                // The camera stays over the feet.
                assert!(camera.xz().length() < 0.2, "{frame}: {camera}");
                assert_eq!(eyes.shown(&rig, Some(&now)), OwnBody::NoHead);
            }
        }
    }

    #[test]
    fn a_taller_character_sees_from_higher_up() {
        let height = |head: f32| {
            let mut rig = in_head(0.0);
            OwnEyes::default().step(&mut rig, Some(&pose(Vec3::Y * head, 1.0)), 0.0, 0.5, FRAME);
            viewer::camera_view(&rig, Vec3::ZERO, &Default::default())
                .0
                .y
        };
        assert!((height(1.5) - 1.05 * 1.58).abs() < 1e-3);
        assert!((height(1.8) - 1.05 * 1.88).abs() < 1e-3);
    }

    #[test]
    fn a_body_in_a_roll_is_not_drawn() {
        let mut eyes = OwnEyes::default();
        let mut rig = in_head(0.0);
        let mut shown = |upright: f32| {
            let now = pose(Vec3::Y * 1.6, upright);
            eyes.step(&mut rig, Some(&now), 0.0, 0.5, FRAME);
            eyes.shown(&rig, Some(&now)) == OwnBody::NoHead
        };
        // It does not flicker at a limit.
        let turns = [1.0, 0.5, 0.3, 0.5, -1.0, 0.5, 0.7, 0.5];
        let want = [true, true, false, false, false, false, true, true];
        assert_eq!(turns.map(&mut shown), want);
    }

    #[test]
    fn the_body_is_hidden_on_the_way_into_the_head_and_without_a_pose() {
        let mut eyes = OwnEyes::default();
        let now = pose(Vec3::Y * 1.6, 1.0);
        let mut rig = Rig {
            into_head: 0.9,
            ..Rig::default()
        };
        eyes.step(&mut rig, Some(&now), 0.0, 0.5, FRAME);
        assert_eq!(eyes.shown(&rig, Some(&now)), OwnBody::OnlyShadow);
        rig.into_head = 1.0;
        assert_eq!(eyes.step(&mut rig, None, 0.0, 0.5, FRAME), Vec3::ZERO);
        assert_eq!(eyes.shown(&rig, None), OwnBody::OnlyShadow);
        assert_eq!(rig.eyes, [0.0; 3]);
        // A camera behind the character leaves the body where it is.
        rig.into_head = 0.0;
        assert_eq!(eyes.step(&mut rig, Some(&now), 0.0, 0.5, FRAME), Vec3::ZERO);
    }
}
