//! Clips whose bone lengths do not match the skeleton they play on.
//!
//! A clip stores a position for every bone it drives, as well as a turn.
//! A clip made for a skeleton puts each bone at that skeleton's own rest
//! offset, give or take a centimetre. Some clips in the install do not. The
//! dwarf folder's `cc_stand_idle_1` carries bone offsets about 2.3 times the
//! dwarf skeleton's own, so an Ewok such as Treek stretches at the knees and
//! ankles while it plays. The dwarf folder's walk fits the same skeleton
//! within 2 cm on 99 of its 101 bones.
//!
//! [`measure`] says how well a clip fits. [`retarget`] keeps the clip's turns
//! and moves every bone back to the skeleton's rest offset. A bone's own
//! movement through the clip, such as the root bobbing, is kept, scaled by
//! how much longer the clip's bones are than the skeleton's.

use fmt_swtor::gr2::Model;
use fmt_swtor::jba::{Jba, SkeletonSpace};
use fmt_swtor::math::V3;

/// How far a bone may sit from its rest offset, in skeleton units (10 m),
/// before it counts as off. 0.002 is 2 cm.
pub const OFF_BY: f32 = 0.002;

/// The hip bone. Its offset is the character's hip height, so a stretched
/// clip's hip is scaled down rather than moved to rest, and a crouch stays a
/// crouch.
pub const HIP: &str = "Root";

/// How far the off bones' lengths may differ from the skeleton's, as a
/// share, before a clip is retargeted. 0.05 is 5%.
pub const SAME_LENGTH: f32 = 0.05;

/// On a skeleton with no leg chain, how many times longer or shorter the
/// off bones must be before a clip is retargeted.
pub const GROSS: f32 = 1.5;

/// The bone the leg's length is measured down to.
pub const ANKLE: &str = "LeftAnkle";

/// A clip offset shorter than this (1 mm, in skeleton units) is empty: some
/// clips leave bones they do not use at the origin.
pub const EMPTY: f32 = 0.0001;

/// The share of driven bones that may be off before a clip does not fit.
pub const MOST_OFF: f32 = 0.2;

/// How well a clip fits a skeleton, measured on the clip's first frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// Skeleton bones the clip drives.
    pub driven: usize,
    /// Driven bones more than [`OFF_BY`] from their rest offset.
    pub off: usize,
    /// The clip's bone lengths over the skeleton's. It is the leg's length
    /// from the hip to the ankle where the skeleton has that chain.
    /// Otherwise it is the summed clip lengths of the off bones over their
    /// summed rest lengths, leaving out the hip and its siblings (the camera
    /// and nameplate markers). 1.0 when no bone is off.
    pub length_ratio: f32,
    /// The off bones' summed clip lengths over their summed rest lengths,
    /// leaving out the hip and its siblings. A clip whose bones sit off rest
    /// but are not longer or shorter (the astromech's parts start at other
    /// offsets) is near 1.0 here, and is left alone.
    pub off_length_ratio: f32,
    /// Whether the skeleton has a leg chain from the hip to [`ANKLE`]. A
    /// humanoid-shaped body plays clips shared from other skeletons. A
    /// skeleton without one (droids, most creatures) plays clips made for
    /// it, whose parts may start away from rest on purpose.
    pub has_leg: bool,
    /// Whether the skeleton has both arms, from the shoulder to the wrist
    /// ([`ARM_BONES`]): a humanoid body. Its clips are shared between body
    /// types, so shorter off bones mean a slimmer body's clip, not parts
    /// pulled in on purpose.
    pub has_arms: bool,
}

/// The bones a skeleton needs to count as having arms.
pub const ARM_BONES: [&str; 6] = [
    "LeftShoulder",
    "LeftElbow",
    "LeftWrist",
    "RightShoulder",
    "RightElbow",
    "RightWrist",
];

impl Fit {
    /// Whether the clip can play as it is.
    ///
    /// It fits when few bones are off ([`MOST_OFF`]), or when the off bones
    /// are no more than [`SAME_LENGTH`] longer or shorter. On a skeleton with
    /// no leg chain it also fits unless the off bones are more than
    /// [`GROSS`] times longer or shorter. On a skeleton with a leg chain it
    /// also fits when the legs fit and the off bones are shorter: the
    /// astromech's idle starts with its tools and guns pulled in, which is
    /// animation, not another rig. A clip from a bigger skeleton has longer
    /// bones: the bfn folder's shared clips are about 1.2 times longer in
    /// the shoulders and arms while the legs are within 3%. That last rule
    /// does not apply to a skeleton with arms ([`Fit::has_arms`]). The bmf
    /// folder's clips carry the slimmer bma body's shoulders and arms, 14%
    /// shorter than the bmf skeleton's while the legs are within 4%, and
    /// played as stored they pull a large body's shoulders 14 cm inward.
    pub fn fits(&self) -> bool {
        if self.driven == 0 || (self.off as f32) <= MOST_OFF * self.driven as f32 {
            return true;
        }
        let r = self.off_length_ratio;
        if (r - 1.0).abs() <= SAME_LENGTH {
            return true;
        }
        if !self.has_leg {
            return r < GROSS && r > 1.0 / GROSS;
        }
        // The legs fit, and the off bones are shorter: parts the clip pulls
        // in (the astromech's tools and guns), not a bigger skeleton's clip.
        // A humanoid body with shorter off bones plays a slimmer body's clip.
        !self.has_arms && (self.length_ratio - 1.0).abs() <= SAME_LENGTH && r < 1.0
    }
}

fn rest_offset(local: &[[f32; 4]; 4]) -> V3 {
    V3::new(local[3][0], local[3][1], local[3][2])
}

/// A skeleton-space point back in the clip's own space: the inverse of
/// [`SkeletonSpace::point`].
fn clip_point(p: V3) -> V3 {
    V3::new(p.x, -p.z, p.y) * SkeletonSpace::SCALE
}

/// How well `clip` fits `skeleton`. `map` gives, for each skeleton bone, the
/// clip bone that drives it (`models::match_bones`).
pub fn measure(clip: &Jba, skeleton: &Model, map: &[Option<usize>]) -> Fit {
    let mut driven = 0;
    let mut off = 0;
    // The hip's parent: its other children are markers, not limbs.
    let hip_parent = skeleton
        .skeleton
        .iter()
        .find(|b| b.name == HIP)
        .and_then(|b| b.parent);
    let (mut clip_sum, mut rest_sum) = (0.0f32, 0.0f32);
    for (bone, c) in skeleton.skeleton.iter().zip(map) {
        let Some(c) = *c else { continue };
        let Some(first) = clip.bones.get(c).and_then(|k| k.translations.first()) else {
            continue;
        };
        driven += 1;
        let rest = rest_offset(&bone.local);
        let at = SkeletonSpace::point(*first);
        if (at - rest).length() <= OFF_BY {
            continue;
        }
        off += 1;
        // A bone the clip leaves at the origin says nothing about lengths.
        let limb = bone.name != HIP && (hip_parent.is_none() || bone.parent != hip_parent);
        if limb && at.length() >= EMPTY {
            clip_sum += at.length();
            rest_sum += rest.length();
        }
    }
    let weighted = if rest_sum > EMPTY {
        clip_sum / rest_sum
    } else {
        1.0
    };
    let leg = leg_ratio(clip, skeleton, map);
    let has_leg = leg.is_some();
    let has_arms = ARM_BONES
        .iter()
        .all(|name| skeleton.skeleton.iter().any(|b| b.name == *name));
    let length_ratio = if off == 0 {
        1.0
    } else {
        leg.unwrap_or(weighted)
    };
    Fit {
        driven,
        off,
        length_ratio,
        off_length_ratio: weighted,
        has_leg,
        has_arms,
    }
}

/// The leg's length in the clip over its length on the skeleton, measured
/// from the hip down to [`ANKLE`]. The thigh and shin keep their length in
/// every pose, so this holds for a crouch as well as a stand. `None` for a
/// skeleton with no such chain, such as most creatures.
fn leg_ratio(clip: &Jba, skeleton: &Model, map: &[Option<usize>]) -> Option<f32> {
    let bones = &skeleton.skeleton;
    let mut at = bones.iter().position(|b| b.name == ANKLE)?;
    let (mut clip_len, mut rest_len) = (0.0f32, 0.0f32);
    while bones[at].name != HIP {
        let c = map.get(at).copied().flatten()?;
        let first = clip.bones.get(c)?.translations.first()?;
        clip_len += SkeletonSpace::point(*first).length();
        rest_len += rest_offset(&bones[at].local).length();
        at = bones[at].parent? as usize;
    }
    (rest_len > EMPTY && clip_len > EMPTY).then(|| clip_len / rest_len)
}

/// Moves every bone `clip` drives on `skeleton` to the skeleton's rest
/// offset, keeping the clip's turns. Each bone's movement away from its
/// first frame is kept, divided by the fit's length ratio. The hip bone
/// ([`HIP`]) is not moved to rest: its whole offset is divided by the ratio,
/// so the hip height fits the skeleton and a crouch stays a crouch. The
/// clip's root motion is divided by the ratio too.
pub fn retarget(clip: &mut Jba, skeleton: &Model, map: &[Option<usize>], fit: &Fit) {
    let scale = if fit.length_ratio.is_finite() && fit.length_ratio > 0.0 {
        1.0 / fit.length_ratio
    } else {
        1.0
    };
    for (bone, c) in skeleton.skeleton.iter().zip(map) {
        let Some(c) = *c else { continue };
        let Some(keys) = clip.bones.get_mut(c) else {
            continue;
        };
        let Some(first) = keys.translations.first().copied() else {
            continue;
        };
        if bone.name == HIP && SkeletonSpace::point(first).length() >= EMPTY {
            for t in &mut keys.translations {
                *t = *t * scale;
            }
            continue;
        }
        let rest = clip_point(rest_offset(&bone.local));
        for t in &mut keys.translations {
            *t = rest + (*t - first) * scale;
        }
    }
    for t in &mut clip.root_motion.translations {
        *t = *t * scale;
    }
}

/// A bone's rest turn, from its local matrix (columns as the file stores
/// them).
fn rest_turn(local: &[[f32; 4]; 4]) -> fmt_swtor::math::Quat {
    let col = |i: usize| V3::new(local[i][0], local[i][1], local[i][2]);
    fmt_swtor::math::Quat::from_columns(col(0), col(1), col(2)).normalized()
}

/// A clip made for `source` played on `target`, a skeleton with the same
/// bone names but other rest turns: each driven bone keeps the clip's turn
/// away from the source's rest (`clip × source rest⁻¹`) and takes it from its
/// own rest. The Bounty Hunter's transport flies on the Republic dropship's
/// clips, whose `Root` rests turned a third of a way round the diagonal; the
/// transport's rests unturned, and played as stored it landed on its tail.
/// Answers how many bones were turned.
pub fn swap_rest(clip: &mut Jba, source: &Model, target: &Model, map: &[Option<usize>]) -> usize {
    let axis = fmt_swtor::math::Quat::from_axis_degrees(V3::X, 90.0);
    let mut turned = 0;
    for (bone, c) in target.skeleton.iter().zip(map) {
        let Some(c) = *c else { continue };
        let Some(from) = source.skeleton.iter().find(|b| b.name == bone.name) else {
            continue;
        };
        let (src, tgt) = (rest_turn(&from.local), rest_turn(&bone.local));
        if src.same_turn(tgt, 0.001) {
            continue;
        }
        let Some(keys) = clip.bones.get_mut(c) else {
            continue;
        };
        let swap = src.inverse() * tgt;
        for q in &mut keys.rotations {
            let own = SkeletonSpace::rotation(*q) * swap;
            *q = (axis * own * axis.inverse()).normalized();
        }
        turned += 1;
    }
    turned
}

/// Re-anchors neck, head, and `fc_*` facial bone translation tracks to
/// `skeleton`'s own rest offset, preserving any per-frame movement (`t - first`).
/// Humanoid body types (`bmh`, `bms`, `bfh`, `bfs`) share `.jba` clips authored
/// on `bmanew`/`bmnnew` whose neck/head/face offsets differ by 5–20 mm — below
/// `OFF_BY` (2 cm) or skipped by `Fit::fits` when legs match, which otherwise
/// elongates the skinny male neck, crushes heavy male faces inward, and pokes
/// teeth or gums through the lips and nostrils.
fn reanchor_head_and_face_bones(clip: &mut Jba, skeleton: &Model, map: &[Option<usize>]) {
    for (bone, c) in skeleton.skeleton.iter().zip(map) {
        let is_head_or_face = bone.name.starts_with("fc_")
            || bone.name.eq_ignore_ascii_case("Neck")
            || bone.name.eq_ignore_ascii_case("Neck1")
            || bone.name.eq_ignore_ascii_case("Head")
            || bone.name.eq_ignore_ascii_case("HeadTop");
        if !is_head_or_face {
            continue;
        }
        let Some(c) = *c else { continue };
        let Some(keys) = clip.bones.get_mut(c) else {
            continue;
        };
        let Some(first) = keys.translations.first().copied() else {
            continue;
        };
        // An additive gesture's tracks (`cineaction.ad_*`) carry no offset:
        // they only turn bones over the pose beneath. Giving them a rest
        // offset makes the clip read as a whole pose, which folds the body
        // to a point while it plays.
        if first.x * first.x + first.y * first.y + first.z * first.z < 1e-6 {
            continue;
        }
        let rest = clip_point(rest_offset(&bone.local));
        for t in &mut keys.translations {
            *t = rest + (*t - first);
        }
    }
}

/// Returns true when at least three quarters of `clip`'s bones have near-zero
/// first-frame translation, matching `viewer::blend::is_additive`.
fn is_additive(clip: &Jba) -> bool {
    if clip.bones.is_empty() {
        return false;
    }
    let still = clip
        .bones
        .iter()
        .filter(|b| {
            b.translations
                .first()
                .is_none_or(|t| t.x * t.x + t.y * t.y + t.z * t.z < 1e-6)
        })
        .count();
    still * 4 >= clip.bones.len() * 3
}

/// [`measure`], then [`retarget`] when the clip does not fit. Always
/// re-anchors neck, head, and `fc_*` facial bone translations to `skeleton`'s
/// own rest pose. Additive clips (`cineaction.ad_*`) are left untouched so
/// their zero-offset tracks are not overwritten with rest translations.
pub fn fit_to(clip: &mut Jba, skeleton: &Model, map: &[Option<usize>]) -> Fit {
    if is_additive(clip) {
        return Fit {
            driven: 0,
            off: 0,
            length_ratio: 1.0,
            off_length_ratio: 1.0,
            has_leg: false,
            has_arms: false,
        };
    }
    let fit = measure(clip, skeleton, map);
    if !fit.fits() {
        retarget(clip, skeleton, map, &fit);
    } else {
        reanchor_head_and_face_bones(clip, skeleton, map);
    }
    fit
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gr2::Bone;
    use fmt_swtor::jba::{BoneKeys, Decoding, RootMotion};
    use fmt_swtor::math::Quat;

    fn at(x: f32, y: f32, z: f32) -> [[f32; 4]; 4] {
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, y, z, 1.0],
        ]
    }

    fn name(i: usize) -> String {
        if i == 0 {
            HIP.to_string()
        } else {
            format!("b{i}")
        }
    }

    fn skeleton(offsets: &[V3]) -> Model {
        Model {
            kind: fmt_swtor::gr2::Kind::Skeleton,
            bounds: fmt_swtor::gr2::Bounds::default(),
            meshes: vec![],
            materials: vec![],
            attachments: vec![],
            skeleton: offsets
                .iter()
                .enumerate()
                .map(|(i, o)| Bone {
                    name: name(i),
                    parent: i.checked_sub(1).map(|p| p as u32),
                    local: at(o.x, o.y, o.z),
                    inverse_bind: at(0.0, 0.0, 0.0),
                })
                .collect(),
        }
    }

    /// A clip whose bones sit at `offsets` (skeleton space) times `stretch`,
    /// the first bone bobbing by `bob` on its second frame.
    fn clip(offsets: &[V3], stretch: f32, bob: f32) -> Jba {
        let bones = offsets
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let p = clip_point(*o * stretch);
                let lift = if i == 0 {
                    clip_point(V3::new(0.0, bob, 0.0))
                } else {
                    V3::new(0.0, 0.0, 0.0)
                };
                BoneKeys {
                    name: Some(name(i)),
                    decoding: Decoding::default(),
                    rotations: vec![Quat::IDENTITY; 2],
                    translations: vec![p, p + lift],
                    moves: true,
                }
            })
            .collect();
        Jba {
            length: 1.0 / 30.0,
            fps: 30.0,
            frames: 2,
            bones,
            root_motion: RootMotion {
                fps: 30.0,
                rotations: vec![Quat::IDENTITY; 2],
                translations: vec![V3::new(0.0, 0.0, 0.0), V3::new(100.0, 0.0, 0.0)],
            },
        }
    }

    fn offsets() -> Vec<V3> {
        vec![
            V3::new(0.0, 0.05, 0.0),
            V3::new(0.0, -0.023, 0.0),
            V3::new(0.0, -0.016, 0.0),
            V3::new(0.01, 0.0, 0.0),
        ]
    }

    fn map(n: usize) -> Vec<Option<usize>> {
        (0..n).map(Some).collect()
    }

    #[test]
    fn a_clip_made_for_the_skeleton_fits_and_is_left_alone() {
        let offsets = offsets();
        let model = skeleton(&offsets);
        let mut c = clip(&offsets, 1.0, 0.01);
        let before = c.clone();
        let fit = fit_to(&mut c, &model, &map(offsets.len()));
        assert!(fit.fits(), "{fit:?}");
        assert!((fit.length_ratio - 1.0).abs() < 1e-3, "{fit:?}");
        assert_eq!(c, before);
    }

    #[test]
    fn an_additive_gestures_face_tracks_keep_no_offset() {
        let offsets = offsets();
        let mut model = skeleton(&offsets);
        model.skeleton[2].name = "Head".into();
        model.skeleton[3].name = "fc_jaw".into();
        let mut c = clip(&offsets, 1.0, 0.0);
        for bone in &mut c.bones {
            bone.translations = vec![V3::new(0.0, 0.0, 0.0); 2];
        }
        let before = c.clone();
        reanchor_head_and_face_bones(&mut c, &model, &map(offsets.len()));
        assert_eq!(c, before);
    }

    #[test]
    fn a_stretched_clip_is_moved_to_the_skeletons_lengths_and_keeps_its_scaled_bob() {
        let offsets = offsets();
        let model = skeleton(&offsets);
        let mut c = clip(&offsets, 2.5, 0.05);
        let fit = fit_to(&mut c, &model, &map(offsets.len()));
        assert!(!fit.fits(), "{fit:?}");
        assert!((fit.length_ratio - 2.5).abs() < 1e-3, "{fit:?}");
        let pose = c.skeleton_pose_at(0.0);
        for (i, o) in offsets.iter().enumerate() {
            assert!(
                (pose[i].1 - *o).length() < 1e-5,
                "bone {i}: {:?}",
                pose[i].1
            );
        }
        // The first bone's 5 cm bob shrinks to 2 cm, and the root motion
        // by the same share.
        let later = c.skeleton_pose_at(1.0);
        assert!(
            (later[0].1.y - (0.05 + 0.02)).abs() < 1e-5,
            "{:?}",
            later[0].1
        );
        assert!((c.root_motion.translations[1].x - 40.0).abs() < 1e-3);
    }

    #[test]
    fn fit_to_preserves_additive_clip_even_with_outlier_bones() {
        let offsets = offsets();
        let model = skeleton(&offsets);
        let mut c = clip(&offsets, 1.0, 0.0);
        // Zero all bones except one (80%+ still -> additive), with a non-zero
        // translation on one bone (like bfanew eye bones in ad_face_* clips).
        for b in &mut c.bones {
            for t in &mut b.translations {
                *t = V3::new(0.0, 0.0, 0.0);
            }
        }
        c.bones[1].translations[0] = V3::new(0.5, 0.5, 0.5);
        let before = c.clone();
        let fit = fit_to(&mut c, &model, &map(offsets.len()));
        assert!(fit.fits());
        assert_eq!(c, before);
    }
}
