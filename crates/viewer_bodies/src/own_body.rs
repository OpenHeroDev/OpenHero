//! The player's own body in the first person view. The camera stands at the
//! character's eyes, so the head is not drawn there, and neither are the hair, the
//! helmet and a hood. Their shadow is still drawn. The portrait and the character
//! sheet keep the whole character.

use crate::{Body, SkinnedBody};
use bevy::mesh::skinning::SkinnedMesh;
use bevy::prelude::*;
use std::sync::atomic::{AtomicU8, Ordering};

/// What the world's camera shows of the player's own body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OwnBody {
    /// The camera is outside the body and shows all of it.
    #[default]
    Whole,
    /// The camera stands at the eyes. The head and everything on it is gone, and
    /// only its shadow is left.
    NoHead,
    /// The camera is in the head without standing at the eyes. Only the shadow of
    /// the body is left.
    OnlyShadow,
}

static SHOWN: AtomicU8 = AtomicU8::new(OwnBody::Whole as u8);

/// What the world's camera shows of the player in this frame.
pub fn shown() -> OwnBody {
    let now = SHOWN.load(Ordering::Relaxed);
    [OwnBody::NoHead, OwnBody::OnlyShadow]
        .into_iter()
        .find(|body| *body as u8 == now)
        .unwrap_or_default()
}

/// Says what the world's camera shows of the player from this frame on.
pub fn show(body: OwnBody) {
    SHOWN.store(body as u8, Ordering::Relaxed);
}

/// Everything that is on a body's head, such as the face, the hair and a helmet.
#[derive(Component, Debug, Clone, Default)]
pub struct HeadParts(pub Vec<Entity>);

/// Where the eyes are if the skeleton does not say it, in metres from the head's
/// joint. Like all places here it has the model's axes: +X is the character's
/// left, +Y is up and +Z is ahead.
const USUAL_EYES: Vec3 = Vec3::new(0.0, 0.08, 0.10);

/// How far the camera stands ahead of the middle of the eyeballs, in metres.
const AHEAD_OF_EYES: f32 = 0.02;

/// A joint of `body` while the character stands as it was modelled.
fn modelled(body: &SkinnedBody, bone: usize) -> Option<Transform> {
    let at = body.set.base_inverse_binds.get(bone)?.inverse();
    Some(Transform::from_matrix(at)).filter(Transform::is_finite)
}

/// Where the eyes are, from the joint of the head.
pub fn eyes_from_head(body: &SkinnedBody) -> Vec3 {
    let bones = &body.set.compiled;
    let place = |bone: usize| modelled(body, bone).map(|at| at.translation);
    let found = || {
        let head = place(bones.head?)?;
        let eyes: Vec<Vec3> = ["fc_eye_left", "fc_eye_right"]
            .into_iter()
            .filter_map(|name| place(bones.index_of(name)?))
            .collect();
        let middle = eyes.iter().sum::<Vec3>() / eyes.len().max(1) as f32 - head;
        // A skeleton without eyes, or with eyes far from the head, says nothing.
        let sound = (0.0..0.25).contains(&middle.y) && (0.02..0.25).contains(&middle.z);
        (!eyes.is_empty() && sound).then_some(Vec3::new(0.0, middle.y, middle.z + AHEAD_OF_EYES))
    };
    found().unwrap_or(USUAL_EYES)
}

/// How upright the neck is: 1 for a character who stands, 0 for one who lies
/// down, and -1 upside down. `neck` is the joint of the neck as it is now.
pub fn upright(body: &SkinnedBody, neck: &Transform) -> f32 {
    let Some(stood) = neck_bone(body).and_then(|bone| modelled(body, bone)) else {
        return 1.0;
    };
    (neck.rotation * stood.rotation.inverse() * Vec3::Y).y
}

fn neck_bone(body: &SkinnedBody) -> Option<usize> {
    body.set.compiled.neck.or(body.set.compiled.head)
}

/// The joint whose turn [`upright`] reads.
pub fn neck_joint(body: &SkinnedBody) -> Option<Entity> {
    body.joint(neck_bone(body)?)
}

/// Where the head comes off: the bone that goes with everything above it, and the
/// joint below it, which closes the gap. The upper neck goes too, because a
/// collar on it would be right below the camera.
fn cut_of_head(body: &SkinnedBody) -> Option<(usize, Entity)> {
    let bones = &body.set.compiled;
    let head = bones.head?;
    let cut = bones
        .index_of("Neck1")
        .filter(|&neck| bones.is_descendant(neck, head))
        .unwrap_or(head);
    let parent = |bone: usize| Some(body.set.skeleton.skeleton.get(bone)?.parent? as usize);
    // A bone that nothing hangs from has no joint.
    let below = std::iter::successors(parent(cut), |&bone| parent(bone))
        .take(bones.bone_count)
        .find_map(|bone| body.joint(bone))?;
    Some((cut, below))
}

/// The joints of `body` for a skinned piece that has lost its head: `stump`
/// stands in for the bone `cut` and for all bones above it. Cloth has bones of its
/// own, which belong to the head if they begin higher than `cut`.
fn joints_without_head(body: &SkinnedBody, cut: usize, stump: Entity) -> Vec<Entity> {
    let bones = &body.set.compiled;
    let height = |inverse: &Mat4| inverse.inverse().w_axis.y;
    let top = body.set.base_inverse_binds.get(cut).map(height);
    let cloth_on_head = |bone: usize| {
        let cloth = body
            .inverse_bind
            .get(bone)
            .filter(|_| bone >= bones.bone_count);
        cloth
            .zip(top)
            .is_some_and(|(cloth, top)| height(cloth) > top)
    };
    let joints = body.joints.iter().enumerate();
    joints
        .map(|(bone, &joint)| {
            if bones.is_descendant(cut, bone) || cloth_on_head(bone) {
                stump
            } else {
                joint
            }
        })
        .collect()
}

/// The size of a stump. At 0 a piece would have no direction that light falls on.
const STUMP_SIZE: f32 = 0.001;

/// A tiny joint on the player's neck. In the first person view it stands in for
/// the head's joints, so a hood that is one piece with the clothes shrinks to a
/// point there and closes the gap.
#[derive(Component)]
pub struct Stump(Entity);

/// Takes the head's joints from the player's clothes when the first person view
/// begins, and gives them back when it ends. A piece that comes on meanwhile loses
/// them as well.
pub fn cut_head(
    mut commands: Commands,
    bodies: Query<(
        Entity,
        &Body,
        &SkinnedBody,
        Option<&HeadParts>,
        Option<&Stump>,
    )>,
    parents: Query<&ChildOf>,
    mut skins: Query<&mut SkinnedMesh>,
) {
    let off = shown() == OwnBody::NoHead;
    for (root, who, body, head, stump) in &bodies {
        if who.0 != viewer::PLAYER || (!off && stump.is_none()) {
            continue;
        }
        let Some((cut, neck)) = cut_of_head(body) else {
            continue;
        };
        // A body that was dressed again has new joints.
        let stump = stump
            .map(|stump| stump.0)
            .filter(|&stump| parents.get(stump).is_ok_and(|on| on.parent() == neck))
            .unwrap_or_else(|| {
                let size = Transform::from_scale(Vec3::splat(STUMP_SIZE));
                let stump = commands
                    .spawn((size, Visibility::Inherited, ChildOf(neck)))
                    .id();
                commands.entity(root).insert(Stump(stump));
                stump
            });
        for &piece in &body.pieces {
            let Ok(skin) = skins.get(piece) else {
                continue;
            };
            let on_head = head.is_some_and(|head| head.0.contains(&piece));
            let is_off = skin.joints.get(cut) == Some(&stump);
            if on_head || is_off == off {
                continue;
            }
            if let Ok(mut skin) = skins.get_mut(piece) {
                skin.joints = if off {
                    joints_without_head(body, cut, stump)
                } else {
                    body.joints.clone()
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AnimationSet;
    use bevy::ecs::system::RunSystemOnce;
    use std::sync::Arc;
    use viewer::PLAYER;

    /// The bones of the test body, with the number of the one below and the place
    /// while the character stands.
    const BONES: [(&str, Option<u32>, [f32; 3]); 9] = [
        ("Root", None, [0.0, 0.0, 0.0]),
        ("Chest2", Some(0), [0.0, 1.3, 0.0]),
        ("Neck", Some(1), [0.0, 1.5, -0.02]),
        ("Neck1", Some(2), [0.0, 1.58, 0.0]),
        ("Head", Some(3), [0.0, 1.65, 0.02]),
        ("fc_eye_left", Some(4), [0.03, 1.72, 0.11]),
        ("fc_eye_right", Some(4), [-0.03, 1.72, 0.11]),
        ("HoodTip", Some(4), [0.0, 1.8, -0.1]),
        ("LeftCollar", Some(1), [0.1, 1.45, 0.0]),
    ];

    /// Two bones of cloth: one of a hood, and one of a cape.
    const CLOTH: [[f32; 3]; 2] = [[0.0, 1.75, -0.1], [0.0, 1.2, -0.15]];

    fn body(bones: usize, pieces: Vec<Entity>, joints: Vec<Entity>) -> SkinnedBody {
        use fmt_swtor::gr2::{Bone, Kind, Model};
        let id = Mat4::IDENTITY.to_cols_array_2d();
        let skeleton = Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: BONES[..bones]
                .iter()
                .map(|&(name, parent, _)| Bone {
                    name: name.into(),
                    parent,
                    local: id,
                    inverse_bind: id,
                })
                .collect(),
            attachments: vec![],
        };
        let clip = Arc::new(fmt_swtor::jba::Jba {
            length: 1.0,
            fps: 1.0,
            frames: 1,
            bones: vec![],
            root_motion: Default::default(),
        });
        let map = viewer::model::match_bones(&skeleton, &clip);
        let set = AnimationSet {
            folder: "test".into(),
            rig: "test".into(),
            anim_path: None,
            actions: None,
            compiled: Arc::new(viewer::model::CompiledSkeleton::new(&skeleton)),
            skeleton: Arc::new(skeleton),
            idle: clip.clone(),
            walk: clip.clone(),
            run: clip.clone(),
            walk_back: clip.clone(),
            run_back: clip,
            idle_bone: map.clone(),
            walk_bone: map.clone(),
            run_bone: map.clone(),
            walk_back_bone: map.clone(),
            run_back_bone: map,
            rest_joint_transforms: vec![],
            base_inverse_binds: BONES[..bones]
                .iter()
                .map(|(_, _, at)| Mat4::from_translation(-Vec3::from(*at)))
                .collect(),
        };
        SkinnedBody {
            set: Arc::new(set),
            joints,
            active_joints: vec![],
            helper_joint: None,
            pieces,
            speaks: false,
            body_type: "bfn".into(),
            spawner: None,
            weights: [1.0, 0.0, 0.0, 0.0, 0.0],
            phase: 0.0,
            aim: 0.0,
            cutscene_anim: Default::default(),
            weapon: None,
            weapon_color: None,
            melee_sound_type: None,
            melee_offhand_sound_type: None,
            ranged_sound_type: None,
            ranged_offhand_sound_type: None,
            muzzle: None,
            weapon_attachments: vec![],
            ranged_weapon: None,
            weapon_homes: vec![],
            stowed: true,
            stow_wait: 0.0,
            melee_pieces: vec![],
            ranged_pieces: vec![],
            weapon_drawn: false,
            placement: Transform::IDENTITY,
            head_pieces: vec![],
            helmet_pieces: vec![],
            helmet_hidden: false,
            look_at_target: None,
            look_at_yaw: 0.0,
            look_at_pitch: 0.0,
            inverse_bind: (BONES.iter().map(|bone| bone.2))
                .chain(CLOTH)
                .map(|at| Mat4::from_translation(-Vec3::from(at)))
                .collect(),
            cloth: vec![],
            snap_cloth_only: false,
            cloth_skipped_secs: 0.0,
            scratch: Default::default(),
            posed_once: false,
            shadow_culled: false,
            last_reported_weapon: None,
            last_aabb: None,
        }
    }

    #[test]
    fn the_eyes_are_where_the_skeleton_has_them() {
        let eyes = eyes_from_head(&body(9, vec![], vec![]));
        assert!(
            (eyes - Vec3::new(0.0, 0.07, 0.11)).length() < 1e-4,
            "{eyes}"
        );
        // Without bones for the eyes they are at the usual place.
        assert_eq!(eyes_from_head(&body(5, vec![], vec![])), USUAL_EYES);
    }

    #[test]
    fn the_neck_says_how_upright_the_character_is() {
        let body = body(9, vec![], vec![]);
        for (degrees, want) in [(0.0, 1.0), (60.0, 0.5), (90.0, 0.0), (180.0, -1.0)] {
            let neck = Transform::from_rotation(Quat::from_rotation_x(f32::to_radians(degrees)));
            assert!((upright(&body, &neck) - want).abs() < 1e-4, "{degrees}");
        }
    }

    #[test]
    fn a_hood_goes_with_the_head_and_comes_back() {
        let mut world = World::new();
        let mut dress = |who| {
            let root = world.spawn(Body(who)).id();
            let joints: Vec<Entity> = (0..BONES.len() + CLOTH.len())
                .map(|_| world.spawn(ChildOf(root)).id())
                .collect();
            let skin = SkinnedMesh {
                inverse_bindposes: default(),
                joints: joints.clone(),
            };
            let [robe, face] = [0, 1].map(|_| world.spawn((skin.clone(), ChildOf(root))).id());
            let body = body(BONES.len(), vec![robe, face], joints.clone());
            world.entity_mut(root).insert((body, HeadParts(vec![face])));
            (robe, face, joints)
        };
        let (robe, face, joints) = dress(PLAYER);
        let (other, _, others) = dress(play::EntityId(77));
        let on =
            |world: &World, piece: Entity| world.get::<SkinnedMesh>(piece).unwrap().joints.clone();

        show(OwnBody::NoHead);
        world.run_system_once(cut_head).unwrap();
        let cut = on(&world, robe);
        let stump = cut[4];
        assert_eq!(world.get::<ChildOf>(stump).unwrap().parent(), joints[2]);
        assert!(world.get::<Transform>(stump).unwrap().scale.max_element() < 0.01);
        for (bone, (name, ..)) in BONES.iter().enumerate() {
            let gone = (3..8).contains(&bone);
            assert_eq!(cut[bone], if gone { stump } else { joints[bone] }, "{name}");
        }
        assert_eq!(
            cut[BONES.len()..],
            [stump, joints[BONES.len() + 1]],
            "cloth"
        );
        // The face keeps its joints for its shadow, and so does everyone else.
        assert_eq!(on(&world, face), joints);
        assert_eq!(on(&world, other), others);

        // Clothes that are put on meanwhile lose the hood too, at the same stump.
        world.get_mut::<SkinnedMesh>(robe).unwrap().joints = joints.clone();
        world.run_system_once(cut_head).unwrap();
        assert_eq!(on(&world, robe), cut);

        show(OwnBody::Whole);
        world.run_system_once(cut_head).unwrap();
        assert_eq!(on(&world, robe), joints);
    }
}
