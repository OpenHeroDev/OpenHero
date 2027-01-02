//! The first person view looks from the eyes of the character's own body. The
//! camera takes only a part of the chest's motion, so the body moves by the rest.
//! Its eyes are always where the camera is, and no shoulder gets into the picture.

use bevy::prelude::*;
use play::camera::{EYE_HEIGHT, EyeFollow, Rig, lean_ahead};
use viewer_bodies::own_body::{OwnBody, OwnPose};

/// What the first person view remembers from one frame to the next.
#[derive(Default)]
pub struct OwnEyes {
    follow: EyeFollow,
    lies: bool,
    sits: bool,
}

/// A body whose hips are more upright than this is shown, and one whose hips are
/// less upright than the other number is not. In a roll the camera would look
/// through the body.
const SHOWN_UPRIGHT: f32 = 0.6;
const HIDDEN_UPRIGHT: f32 = 0.4;

impl OwnEyes {
    /// Puts the camera of `rig` at the character's eyes, and answers how far the
    /// body has to move for that. `body_yaw` is the way that the body faces, and
    /// `bob` is how much of the chest's motion the camera takes.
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
        if self.sits != pose.seat.is_some() {
            *self = Self {
                sits: pose.seat.is_some(),
                ..Self::default()
            };
        }
        self.lies = match pose.seat {
            Some(_) => false,
            None if self.lies => pose.upright < SHOWN_UPRIGHT,
            None => pose.upright < HIDDEN_UPRIGHT,
        };
        let look = viewer::first_person_frame(rig.yaw);
        let body = match &pose.seat {
            Some(seat) => seat.turn,
            None => viewer::first_person_frame(body_yaw),
        };
        // From here on all places are metres to the left, up and ahead of the
        // camera's yaw.
        let seen = look.inverse() * body;
        // A chest that tilts ahead takes the neck and the eyes with it, and the
        // character looks down by that much less.
        let up = seen * pose.chest_up;
        let tilt = up.z.atan2(up.y);
        let lean = lean_ahead(-rig.pitch - tilt);
        let (camera, shift) = if let Some(seat) = &pose.seat {
            let head = self.follow.step(pose.head.to_array(), bob, dt).seated();
            let at = look.inverse() * seat.at + seen * Vec3::from(head);
            (at + pose.above_head + Vec3::Z * lean, Vec3::ZERO)
        } else {
            let level = pose.stands + seen * pose.moved;
            let camera = self.follow.step(level.to_array(), bob, dt).on_foot(lean);
            let eyes =
                seen * pose.neck + Quat::from_rotation_x(tilt) * pose.above_neck + Vec3::Z * lean;
            (Vec3::from(camera), Vec3::from(camera) - eyes)
        };
        rig.eyes = (camera - Vec3::Y * EYE_HEIGHT).to_array();
        look * shift * rig.head_share()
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
    use viewer_bodies::own_body::Seat;

    const FRAME: f32 = 1.0 / 60.0;

    /// A character who stands as they were modelled.
    fn standing() -> OwnPose {
        OwnPose {
            stands: Vec3::new(0.0, 1.75, 0.13),
            moved: Vec3::ZERO,
            neck: Vec3::new(0.0, 1.55, 0.0),
            above_neck: Vec3::new(0.0, 0.2, 0.13),
            chest_up: Vec3::Y,
            head: Vec3::new(0.0, 1.67, 0.01),
            above_head: Vec3::new(0.0, 0.08, 0.12),
            upright: 1.0,
            seat: None,
        }
    }

    /// The same character, who aims a gun down by so many radians. The chest turns
    /// about the lower chest, which is 0.35 metres below the neck.
    fn aiming(down: f32) -> OwnPose {
        let tilt = Quat::from_rotation_x(down);
        OwnPose {
            neck: Vec3::new(0.0, 1.2, 0.0) + tilt * Vec3::new(0.0, 0.35, 0.0),
            chest_up: tilt * Vec3::Y,
            ..standing()
        }
    }

    fn in_head(yaw: f32, down: f32) -> Rig {
        Rig {
            yaw,
            pitch: -down,
            into_head: 1.0,
            ..Rig::default()
        }
    }

    fn camera(rig: &Rig) -> Vec3 {
        viewer::camera_view(rig, Vec3::ZERO, &Default::default()).0
    }

    #[test]
    fn the_eyes_of_the_body_are_always_where_the_camera_is() {
        for (yaw, body_yaw, down) in [(0.0, 0.0, 0.0), (1.2, 0.7, 0.9), (4.0, 5.1, 1.4)] {
            let mut eyes = OwnEyes::default();
            let mut rig = in_head(yaw, down);
            for frame in 0..200 {
                let t = frame as f32 * FRAME;
                // A run, and then a low guard far ahead of the feet.
                let moved = if frame < 100 {
                    Vec3::new(0.03 * (t * 9.0).sin(), 0.04 * (t * 18.0).sin(), 0.2)
                } else {
                    Vec3::new(-0.15, -0.5, 0.35)
                };
                let mut now = standing();
                now.moved = moved;
                now.neck += moved;
                let shift = eyes.step(&mut rig, Some(&now), body_yaw, 0.5, FRAME);
                let camera = camera(&rig);
                let ahead = now.above_neck + Vec3::Z * lean_ahead(down);
                let seen = shift
                    + viewer::first_person_frame(body_yaw) * now.neck
                    + viewer::first_person_frame(yaw) * ahead;
                assert!((seen - camera).length() < 1e-4, "{frame}: {seen} {camera}");
                // The camera stays over the feet.
                assert!(camera.xz().length() < 0.28, "{frame}: {camera}");
                assert_eq!(eyes.shown(&rig, Some(&now)), OwnBody::NoHead);
            }
        }
    }

    #[test]
    fn nobody_looks_into_their_own_clothes() {
        // The widest view on a Steam Deck: 110 degrees from left to right.
        let wide = (f32::to_radians(110.0) / 2.0).tan();
        let high = wide / 1.6;
        for degrees in 0..=85 {
            let down = f32::to_radians(degrees as f32);
            for pose in [standing(), aiming(down.min(f32::to_radians(75.0)))] {
                let mut rig = in_head(0.0, down);
                let shift = OwnEyes::default().step(&mut rig, Some(&pose), 0.0, 0.5, FRAME);
                let camera = camera(&rig);
                let frame = viewer::first_person_frame(0.0);
                let view = frame * Quat::from_rotation_x(down);
                let tilt = Quat::from_rotation_arc(Vec3::Y, pose.chest_up);
                // The opening of a wide collar, a little above the neck's joint.
                for around in 0..36 {
                    let (x, z) = f32::to_radians(around as f32 * 10.0).sin_cos();
                    let rim = pose.neck + tilt * Vec3::new(0.14 * x, 0.06, 0.14 * z);
                    let at = view.inverse() * (shift + frame * rim - camera);
                    let seen = at.z > 0.0 && at.x.abs() < wide * at.z && at.y.abs() < high * at.z;
                    assert!(!seen, "{degrees} degrees down: {at}");
                }
            }
        }
    }

    #[test]
    fn a_taller_character_sees_from_higher_up() {
        let height = |tall: f32| {
            let mut rig = in_head(0.0, 0.0);
            let mut pose = standing();
            pose.stands.y = tall;
            OwnEyes::default().step(&mut rig, Some(&pose), 0.0, 0.5, FRAME);
            camera(&rig).y
        };
        assert!((height(1.55) - 1.55).abs() < 1e-3);
        assert!((height(1.95) - 1.95).abs() < 1e-3);
    }

    #[test]
    fn a_gun_that_is_aimed_up_or_down_leaves_the_body_and_the_camera_where_they_are() {
        for degrees in [-75.0, -40.0, 40.0, 75.0] {
            let down = f32::to_radians(degrees);
            let mut eyes = OwnEyes::default();
            let mut rig = in_head(0.0, down);
            eyes.step(&mut rig, Some(&aiming(down)), 0.0, 0.5, FRAME);
            assert!((camera(&rig).y - 1.75).abs() < 1e-3, "{degrees}");
            assert_eq!(eyes.shown(&rig, Some(&aiming(down))), OwnBody::NoHead);
        }
    }

    #[test]
    fn a_body_in_a_roll_is_not_drawn() {
        let mut eyes = OwnEyes::default();
        let mut rig = in_head(0.0, 0.0);
        let mut shown = |upright: f32| {
            let now = OwnPose {
                upright,
                ..standing()
            };
            eyes.step(&mut rig, Some(&now), 0.0, 0.5, FRAME);
            eyes.shown(&rig, Some(&now)) == OwnBody::NoHead
        };
        // It does not flicker at a limit.
        let turns = [1.0, 0.5, 0.3, 0.5, -1.0, 0.5, 0.7, 0.5];
        let want = [true, true, false, false, false, false, true, true];
        assert_eq!(turns.map(&mut shown), want);
    }

    #[test]
    fn a_passenger_sees_from_the_seat_and_stays_in_it() {
        let seat = Seat {
            turn: Quat::from_rotation_y(0.8) * Quat::from_rotation_z(0.4),
            at: Vec3::new(0.3, 0.5, -0.2),
        };
        // A rider who leans far over the handles of a speeder bike.
        let now = OwnPose {
            head: Vec3::new(0.0, 0.9, 0.5),
            chest_up: Quat::from_rotation_x(1.0) * Vec3::Y,
            upright: 0.3,
            seat: Some(seat),
            ..standing()
        };
        let mut eyes = OwnEyes::default();
        // The camera walked before, so it has another place to leave.
        let mut rig = in_head(2.0, 0.2);
        eyes.step(&mut rig, Some(&standing()), 0.0, 0.5, FRAME);
        let shift = eyes.step(&mut rig, Some(&now), 0.0, 0.5, FRAME);
        assert_eq!(shift, Vec3::ZERO);
        let want =
            seat.at + seat.turn * now.head + viewer::first_person_frame(2.0) * now.above_head;
        let camera = camera(&rig);
        assert!((camera - want).length() < 1e-3, "{camera} {want}");
        assert_eq!(eyes.shown(&rig, Some(&now)), OwnBody::NoHead);
    }

    #[test]
    fn the_body_is_hidden_on_the_way_into_the_head_and_without_a_pose() {
        let mut eyes = OwnEyes::default();
        let now = standing();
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
