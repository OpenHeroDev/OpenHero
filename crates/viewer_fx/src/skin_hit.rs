//! Where a straight line, such as a blaster bolt's flight, meets the skin of a
//! body as it is posed now.
//!
//! [`find_sight`] uses the same search for the place under the crosshair of the
//! action camera. The player's shots are drawn to that place (see [`Sight`]).

use bevy::prelude::*;
use play::EntityId;
use viewer::state::Game;
use viewer_bodies::SkinnedBody;
use viewer_bodies::fx::FxId;

use crate::blaster::BlasterBatchSystem;
use crate::body_marks::{Bodies, NEAR, Skin, meet};
use crate::fx::FxInstance;
use crate::projectile_oracle::{FlightEnd, FlightPath};

/// How far past its end a line is followed, in metres. A bolt can end at a
/// bone, or a little in front of the body.
const PAST_END: f32 = 0.5;

/// How far before and after the crosshair's place on a body its skin is
/// searched, in metres. The place comes from a rough shape around the body, and
/// a large creature's skin can be far behind the front of that shape.
const SIGHT_BEFORE: f32 = 3.0;
const SIGHT_PAST: f32 = 12.0;

/// The longest flight along the crosshair, in seconds. SWTOR lets no projectile
/// fly longer than 5 seconds.
const LONGEST: f32 = 4.9;
/// How far ahead of the muzzle a shot along the crosshair goes at least, in
/// metres.
const SHORTEST: f32 = 0.3;
/// The cosine of the largest angle between such a shot and the camera's way. It
/// is 45 degrees.
const MOST_ASIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// A place on a body, as a joint and an offset from it in the joint's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimPoint {
    pub joint: Entity,
    pub offset: Vec3,
}

impl AimPoint {
    pub(crate) fn on(joint: Entity) -> Self {
        AimPoint {
            joint,
            offset: Vec3::ZERO,
        }
    }

    /// The point `at` in the world, held by `joint`, which is at `stands`.
    fn held(joint: Entity, stands: &GlobalTransform, at: Vec3) -> Option<Self> {
        let offset = stands.affine().inverse().transform_point3(at);
        offset.is_finite().then_some(AimPoint { joint, offset })
    }

    /// Where the point is now, or `None` when its joint is gone.
    pub(crate) fn place(&self, places: &Query<&GlobalTransform>) -> Option<Vec3> {
        let joint = places.get(self.joint).ok()?;
        Some(joint.transform_point(self.offset))
    }
}

/// What the player's next shot is drawn at: the place under the crosshair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    /// The body there, whoever it is.
    pub on: Option<EntityId>,
    /// The place on that body. It moves with the body.
    pub spot: Option<AimPoint>,
    /// The place in the world.
    pub at: Vec3,
    /// The way the camera looks there, one metre long.
    pub way: Vec3,
    /// Whether a wall, the ground or an object is there.
    pub surface: bool,
}

impl Sight {
    /// The way of a shot from `from` at `speed` metres a second: the point it
    /// follows on a body, the place it flies to now, and its path. `own` says that
    /// the body there is the shot's own target.
    ///
    /// The crosshair starts beside the head, and the muzzle is farther ahead. A
    /// place close to the character can therefore lie beside the muzzle or behind
    /// it. The shot then ends a short way ahead, so that it does not leave the gun
    /// sideways.
    pub(crate) fn course(
        &self,
        from: Vec3,
        speed: f32,
        own: bool,
        places: &Query<&GlobalTransform>,
    ) -> (Option<AimPoint>, Vec3, FlightPath) {
        let fixed = |at, end| (None, at, FlightPath::Fixed { end });
        let spot = self.spot.and_then(|s| Some((s, s.place(places)?)));
        let to = spot.map_or(self.at, |(_, at)| at) - from;
        let ahead = to.dot(self.way);
        if self.way != Vec3::ZERO && ahead < SHORTEST.max(to.length() * MOST_ASIDE) {
            let end = if self.on.is_some() {
                FlightEnd::Body
            } else if self.surface {
                FlightEnd::Wall
            } else {
                FlightEnd::Air
            };
            return fixed(from + self.way * ahead.max(SHORTEST), end);
        }
        if self.on.is_some() {
            // The camera can see a body past a corner that the muzzle is behind.
            // Walls stop such a shot, except on its way to its own target.
            let stops = (!own).then_some(true);
            return match spot {
                Some((spot, at)) => (Some(spot), at, FlightPath::Homing { stops }),
                None => fixed(self.at, FlightEnd::Body),
            };
        }
        let most = speed * LONGEST;
        if to.length() > most {
            fixed(from + to.clamp_length_max(most), FlightEnd::Air)
        } else if self.surface {
            fixed(self.at, FlightEnd::Wall)
        } else {
            fixed(self.at, FlightEnd::Air)
        }
    }
}

/// The player's [`Sight`] in this frame. It is `None` when their shots do not
/// follow the crosshair.
#[derive(Resource, Default, Debug)]
pub struct CrosshairSight(pub Option<Sight>);

/// Works out the [`CrosshairSight`]. It runs right before each of the two systems
/// that launch projectiles. The skin is searched only when a shot along the
/// crosshair leaves now.
#[allow(clippy::too_many_arguments)]
pub fn find_sight(
    time: Res<Time>,
    game: Option<Res<Game>>,
    mut sight: ResMut<CrosshairSight>,
    bodies: Bodies,
    skinned: Query<(Entity, &FxId, &SkinnedBody)>,
    meshes: Res<Assets<Mesh>>,
    cameras: Query<(&GlobalTransform, Has<viewer::MainCamera>), With<Camera3d>>,
    instances: Query<&FxInstance>,
    bolts: Option<Res<viewer_bodies::driven::Bolts>>,
    blasters: Option<Res<BlasterBatchSystem>>,
) {
    let seen = game.and_then(|g| g.crosshair);
    let mut found = seen.map(|c| Sight {
        on: c.body,
        spot: None,
        at: c.point,
        way: c.way,
        surface: c.surface,
    });
    if let Some(sight) = &mut found
        && let Some(on) = sight.on
        && (instances.iter().any(FxInstance::leaves_along_crosshair)
            || bolts.is_some_and(|b| b.0.iter().any(|r| r.caster == Some(viewer::PLAYER)))
            || blasters.is_some_and(|b| b.leaves_along_crosshair(time.delta_secs())))
        && let Some((entity, _, body)) = skinned.iter().find(|(_, id, _)| id.0 == on)
    {
        let eye = crate::fx::view_camera(cameras.iter());
        let way = eye.and_then(|eye| (sight.at - eye.translation()).try_normalize());
        let skin = way.and_then(|way| {
            let (from, to) = (sight.at - way * SIGHT_BEFORE, sight.at + way * SIGHT_PAST);
            skin_hit(&bodies, &meshes, body, from, to)
        });
        let hold = |joint, at| AimPoint::held(joint, bodies.places.get(joint).ok()?, at);
        // Without skin there, the shot goes to the crosshair's own place.
        sight.spot = skin
            .and_then(|s| hold(s.joint, s.at))
            .or_else(|| hold(entity, sight.at));
        if let Some(at) = sight.spot.and_then(|s| s.place(&bodies.places)) {
            sight.at = at;
        }
    }
    if sight.0 != found {
        sight.0 = found;
    }
}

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
    fn a_shot_at_a_place_beside_or_behind_the_muzzle_goes_ahead() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        let mut state: SystemState<Query<&GlobalTransform>> = SystemState::new(&mut world);
        let places = state.get(&world).unwrap();
        let to = |at| {
            let sight = Sight {
                on: None,
                spot: None,
                at,
                way: Vec3::Z,
                surface: true,
            };
            sight.course(Vec3::ZERO, 40.0, false, &places).1
        };
        assert_eq!(to(Vec3::new(0.2, 0.0, -0.5)), Vec3::Z * SHORTEST);
        assert_eq!(to(Vec3::new(1.0, 0.0, 0.5)), Vec3::Z * 0.5);
        let far = Vec3::new(1.0, 0.0, 8.0);
        assert_eq!(to(far), far);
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
