//! The small jolt a blaster bolt gives the body it hits.
//!
//! The idea and its amounts follow KJK's bolt jolt (MIT, see
//! `THIRD_PARTY_NOTICES.md`). SWTOR has nothing like it, so it is an option
//! that is off by default. The jolt is only a picture. It turns the hit part of
//! the body on top of whatever clip is playing, and changes nothing in the sim.

use bevy::prelude::*;
use viewer::model::CompiledSkeleton;

/// How far one bolt turns the part it hits, in degrees.
const TURN: f32 = 8.4;
/// How far all the bolts on a body turn it together, at most, in degrees.
const MOST: f32 = 16.8;
/// How long a jolt takes to reach its full turn, and to be over, in seconds.
const RISE: f32 = 0.04;
const LASTS: f32 = 0.3;
/// How much of a hit on the trunk the upper chest turns by as well.
const UPPER_CHEST: f32 = 0.4;

/// How near the body's place on the ground a bolt has to end, in metres, to say
/// nothing about the part it hit.
const AT_FEET: f32 = 0.3;

/// The parts of a person a bolt can turn: the bone that turns, the bone the
/// part ends at, and whether it is the trunk.
const PARTS: &[(&str, &str, bool)] = &[
    ("lowerback", "chest", true),
    ("chest", "chest2", true),
    ("head", "head", false),
    ("leftshoulder", "leftelbow", false),
    ("rightshoulder", "rightelbow", false),
    ("lefthip", "leftknee", false),
    ("righthip", "rightknee", false),
];

/// One bolt's jolt, in the body's own space.
#[derive(Debug, Clone, Copy)]
struct Jolt {
    /// Where the bolt hit.
    at: Vec3,
    /// The bone that holds the skin the bolt hit, when that is known.
    bone: Option<usize>,
    /// What the part turns around, so that its top goes the bolt's way.
    axis: Vec3,
    started: f32,
    /// The bone that turns and whether it is the trunk, chosen the first time
    /// the body is posed. The inner `None` is a body without such a bone.
    part: Option<Option<(usize, bool)>>,
}

/// The jolts a body is going through.
#[derive(Debug, Clone, Default)]
pub struct Jolts(Vec<Jolt>);

/// How much of its full turn a jolt has after `age` seconds, from 0 to 1.
fn strength(age: f32) -> f32 {
    if !(0.0..LASTS).contains(&age) {
        0.0
    } else if age < RISE {
        age / RISE
    } else {
        let back = (age - RISE) / (LASTS - RISE);
        0.5 + 0.5 * (back * std::f32::consts::PI).cos()
    }
}

/// How far `p` is from the line between `a` and `b`.
fn distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let along = b - a;
    let t = ((p - a).dot(along) / along.length_squared().max(1e-8)).clamp(0.0, 1.0);
    p.distance(a + along * t)
}

/// The bone that the body's own aim point hangs from. Every body of the game
/// has one, and it is the middle of the trunk on creatures and droids too.
fn aim_bone(compiled: &CompiledSkeleton) -> Option<usize> {
    let aim = compiled.index_of("vfx_aim01")?;
    (0..compiled.bone_count)
        .filter(|&b| {
            b != aim
                && compiled.tin[b] < compiled.tin[aim]
                && compiled.tout[b] >= compiled.tout[aim]
        })
        .max_by_key(|&b| compiled.tin[b])
}

/// The part of the body nearest to `at`. A body without a person's spine turns
/// at [`aim_bone`]. So does any body when `at` is its place on the ground,
/// because some abilities send their bolts there and not to a part of it.
fn nearest(compiled: &CompiledSkeleton, places: &[Transform], at: Vec3) -> Option<(usize, bool)> {
    let person = compiled.index_of("lowerback").is_some() && compiled.index_of("chest").is_some();
    if !person || at.length() < AT_FEET {
        return aim_bone(compiled)
            .or(compiled.root_spine)
            .map(|bone| (bone, person));
    }
    PARTS
        .iter()
        .filter_map(|&(bone, end, trunk)| {
            let bone = compiled.index_of(bone)?;
            let from = places.get(bone)?.translation;
            let to = compiled
                .index_of(end)
                .and_then(|end| places.get(end))
                .map_or(from, |end| end.translation);
            Some((distance(at, from, to), (bone, trunk)))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, part)| part)
}

/// The part of the body that moves with `bone`: the smallest part that holds
/// it. A person's hips and tail hang from no part, so they turn the trunk.
fn part_with(compiled: &CompiledSkeleton, bone: usize) -> Option<(usize, bool)> {
    let person = compiled.index_of("lowerback").is_some() && compiled.index_of("chest").is_some();
    if bone >= compiled.bone_count {
        return None;
    }
    PARTS
        .iter()
        .filter_map(|&(name, _, trunk)| Some((compiled.index_of(name)?, trunk)))
        .filter(|&(part, _)| {
            compiled.tin[part] <= compiled.tin[bone] && compiled.tout[part] >= compiled.tout[bone]
        })
        .max_by_key(|&(part, _)| compiled.tin[part])
        .or_else(|| {
            if person {
                Some((compiled.index_of("lowerback")?, true))
            } else {
                Some((aim_bone(compiled).or(compiled.root_spine)?, false))
            }
        })
}

/// Turns `bone` and everything that hangs from it.
fn turn(compiled: &CompiledSkeleton, places: &mut [Transform], bone: usize, by: Quat) {
    let n = places.len().min(compiled.bone_count);
    if bone >= n {
        return;
    }
    let pivot = places[bone].translation;
    let (first, last) = (compiled.tin[bone], compiled.tout[bone]);
    for (joint, place) in places[..n].iter_mut().enumerate() {
        if compiled.tin[joint] >= first && compiled.tout[joint] <= last {
            place.translation = pivot + by * (place.translation - pivot);
            place.rotation = (by * place.rotation).normalize();
        }
    }
}

impl Jolts {
    /// A bolt flying along `way` hits the body at `at`. Both are in the world,
    /// and `body` is where the body stands.
    pub fn hit(&mut self, body: &Transform, at: Vec3, way: Vec3, now: f32) {
        self.hit_bone(body, at, None, way, now);
    }

    /// [`Self::hit`] on the skin that `bone` of the skeleton holds. The part of
    /// the body with that bone is jolted. Without a bone, the part nearest to
    /// `at` is.
    pub fn hit_bone(
        &mut self,
        body: &Transform,
        at: Vec3,
        bone: Option<usize>,
        way: Vec3,
        now: f32,
    ) {
        let Some(axis) = Vec3::Y.cross(body.rotation.inverse() * way).try_normalize() else {
            return;
        };
        self.0.retain(|j| now - j.started < LASTS);
        self.0.push(Jolt {
            at: body.compute_affine().inverse().transform_point3(at),
            bone,
            axis,
            started: now,
            part: None,
        });
    }

    /// Whether a jolt still turns the body at `now`.
    pub fn active(&self, now: f32) -> bool {
        self.0.iter().any(|j| now - j.started < LASTS)
    }

    /// Turns the parts of the posed body that bolts hit.
    pub fn apply(&mut self, compiled: &CompiledSkeleton, places: &mut [Transform], now: f32) {
        let whole: f32 = self
            .0
            .iter()
            .map(|j| TURN * strength(now - j.started))
            .sum();
        let kept = (MOST / whole.max(MOST)).min(1.0);
        for jolt in &mut self.0 {
            let part = *jolt.part.get_or_insert_with(|| {
                jolt.bone
                    .and_then(|bone| part_with(compiled, bone))
                    .or_else(|| nearest(compiled, places, jolt.at))
            });
            let angle = (TURN * strength(now - jolt.started) * kept).to_radians();
            let Some((bone, trunk)) = part.filter(|_| angle > 1e-5) else {
                continue;
            };
            turn(
                compiled,
                places,
                bone,
                Quat::from_axis_angle(jolt.axis, angle),
            );
            if trunk && let Some(upper) = compiled.index_of("chest2") {
                let share = Quat::from_axis_angle(jolt.axis, angle * UPPER_CHEST);
                turn(compiled, places, upper, share);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pelvis at 1 m with a spine, a head and a left arm.
    fn body() -> (CompiledSkeleton, Vec<Transform>) {
        let bones: [(&str, Option<u32>, Vec3); 9] = [
            ("Pelvis", None, Vec3::new(0.0, 1.0, 0.0)),
            ("LowerBack", Some(0), Vec3::new(0.0, 1.1, 0.0)),
            ("Chest", Some(1), Vec3::new(0.0, 1.2, 0.0)),
            ("Chest2", Some(2), Vec3::new(0.0, 1.4, 0.0)),
            ("Head", Some(3), Vec3::new(0.0, 1.7, 0.0)),
            ("LeftShoulder", Some(3), Vec3::new(0.2, 1.45, 0.0)),
            ("LeftElbow", Some(5), Vec3::new(0.5, 1.45, 0.0)),
            ("LeftHip", Some(0), Vec3::new(0.1, 0.95, 0.0)),
            ("vfx_aim01", Some(2), Vec3::new(0.0, 1.3, 0.1)),
        ];
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let model = fmt_swtor::gr2::Model {
            skeleton: bones
                .iter()
                .map(|&(name, parent, _)| fmt_swtor::gr2::Bone {
                    name: name.into(),
                    parent,
                    local: identity,
                    inverse_bind: identity,
                })
                .collect(),
            kind: fmt_swtor::gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            attachments: vec![],
        };
        let places = bones
            .iter()
            .map(|b| Transform::from_translation(b.2))
            .collect();
        (CompiledSkeleton::new(&model), places)
    }

    /// Where the bones are at `now` after bolts along `way` hit at `at`.
    fn hit(stands: Transform, at: Vec3, way: Vec3, bolts: usize, now: f32) -> Vec<Transform> {
        let (compiled, mut places) = body();
        let mut jolts = Jolts::default();
        for _ in 0..bolts {
            jolts.hit(&stands, at, way, 10.0);
        }
        jolts.apply(&compiled, &mut places, now);
        places
    }

    #[test]
    fn a_jolt_rises_fast_eases_back_and_ends() {
        assert_eq!(strength(0.0), 0.0);
        assert!((strength(RISE) - 1.0).abs() < 1e-5);
        assert!((strength((RISE + LASTS) / 2.0) - 0.5).abs() < 1e-5);
        assert_eq!(strength(LASTS), 0.0);
        let mut jolts = Jolts::default();
        assert!(!jolts.active(10.0));
        jolts.hit(&Transform::IDENTITY, Vec3::Y, Vec3::Z, 10.0);
        assert!(jolts.active(10.0) && jolts.active(10.2) && !jolts.active(10.31));
    }

    #[test]
    fn a_chest_hit_pushes_the_head_along_the_bolt_and_leaves_the_legs() {
        let peak = 10.0 + RISE;
        let rest = body().1;
        for yaw in [0.0f32, 1.0, 2.5] {
            let stands =
                Transform::from_xyz(5.0, 2.0, -3.0).with_rotation(Quat::from_rotation_y(yaw));
            let way = Vec3::new(1.0, 0.0, 0.4).normalize();
            let at = stands.transform_point(Vec3::new(0.0, 1.25, 0.1));
            let places = hit(stands, at, way, 1, peak);
            let moved = stands.rotation * (places[4].translation - rest[4].translation);
            assert!(moved.dot(way) > 0.04, "{moved:?}");
            assert!(moved.dot(way) > 0.9 * moved.length(), "{moved:?}");
            assert_eq!(places[7], rest[7], "the leg stays");
        }
    }

    #[test]
    fn an_arm_hit_turns_only_the_arm() {
        let rest = body().1;
        let places = hit(
            Transform::IDENTITY,
            Vec3::new(0.45, 1.45, 0.0),
            Vec3::X,
            1,
            10.0 + RISE,
        );
        assert_ne!(places[6], rest[6]);
        assert_eq!(places[4], rest[4]);
    }

    #[test]
    fn the_bone_under_the_skin_chooses_the_part() {
        let (compiled, rest) = body();
        // Every bolt ends at the feet, so only the bone tells them apart.
        let turned = |bone| {
            let (_, mut places) = body();
            let mut jolts = Jolts::default();
            jolts.hit_bone(&Transform::IDENTITY, Vec3::ZERO, Some(bone), Vec3::X, 10.0);
            jolts.apply(&compiled, &mut places, 10.0 + RISE);
            (0..rest.len())
                .filter(|&i| places[i].rotation != rest[i].rotation)
                .collect::<Vec<_>>()
        };
        assert_eq!(turned(6), [5, 6], "the forearm turns the arm");
        assert_eq!(turned(7), [7], "the thigh turns the leg");
        assert_eq!(turned(4), [4], "the head turns alone");
        assert_eq!(turned(3), [2, 3, 4, 5, 6, 8], "the upper chest");
        assert_eq!(turned(0), [1, 2, 3, 4, 5, 6, 8], "the hips turn the trunk");
        assert_eq!(turned(99), turned(3), "no such bone");
    }

    #[test]
    fn a_bolt_at_the_feet_turns_the_trunk() {
        let rest = body().1;
        let places = hit(Transform::IDENTITY, Vec3::ZERO, Vec3::X, 1, 10.0 + RISE);
        assert!(places[4].translation.x > rest[4].translation.x + 0.02);
        assert_eq!(places[7], rest[7], "the leg stays");
    }

    #[test]
    fn many_bolts_together_stay_under_the_limit() {
        let turned = |bolts| {
            let at = Vec3::new(0.45, 1.45, 0.0);
            hit(Transform::IDENTITY, at, Vec3::X, bolts, 10.0 + RISE)[5]
                .rotation
                .angle_between(Quat::IDENTITY)
                .to_degrees()
        };
        assert!((turned(1) - TURN).abs() < 0.1);
        assert!((turned(2) - MOST).abs() < 0.1);
        assert!((turned(9) - MOST).abs() < 0.1);
    }
}
