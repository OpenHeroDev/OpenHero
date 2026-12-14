//! Shared animation blending for both gameplay locomotion and cutscene gestures.
//!
//! A character's pose is assembled in three layers:
//! 1. Base locomotion (`Locomotion`): a 9-way directional and speed blend with
//!    exponential weight easing and normalized-phase sync so walks and runs
//!    stay in step.
//! 2. Overlay stack (`OverlayStack`): one active clip (such as a cutscene
//!    gesture or a future combat ability) plus any fading-out previous clips,
//!    blended with smoothstep curves and optional per-bone masks (`BoneMask`).
//!    Replacing one gesture with another crossfades directly from the outgoing
//!    clip into the incoming clip instead of snapping back through idle.
//! 3. Additive aim and look-at (`AimLook`): turns the spine and neck chain in
//!    yaw and pitch while leaving the pelvis and legs on the locomotion facing.

use std::sync::Arc;

use bevy::math::{Quat, Vec3};
use bevy::transform::components::Transform;
use fmt_swtor::facefx::SkeletonKey;
use fmt_swtor::gr2::{self, Mat4, Model};
use fmt_swtor::jba::Jba;

use crate::model::{CompiledSkeleton, LocalBone};

/// Maximum outgoing clips kept alive during rapid transitions.
const MAX_OUTGOING: usize = 3;

/// Default exponential time constant for locomotion weight transitions (seconds).
pub const LOCOMOTION_EASE: f32 = 0.18;

/// Default exponential time constant for aim and look-at transitions (seconds).
pub const AIM_EASE: f32 = 0.12;

/// Spine and neck bones sharing the yaw turn, summing to 1.0.
pub const YAW_CHAIN: &[(&str, f32)] = &[
    ("LowerBack", 0.10),
    ("Chest", 0.20),
    ("Chest1", 0.20),
    ("Chest2", 0.20),
    ("Neck", 0.20),
    ("Neck1", 0.10),
];

/// Upper spine and neck bones sharing the pitch turn, summing to 1.0.
pub const PITCH_CHAIN: &[(&str, f32)] = &[("Chest2", 0.20), ("Neck", 0.40), ("Neck1", 0.40)];

/// Cubic smoothstep mapping `[0, 1]` to `[0, 1]` with zero slope at both ends.
pub fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Which subset of a skeleton an overlay clip affects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoneMask {
    /// Every joint in the skeleton.
    Full,
    /// `RootSpine` and all of its descendants (torso, arms, head), leaving
    /// `Pelvis` and the legs on the base locomotion pose.
    UpperBody,
    /// `Neck` and all of its descendants (neck, head, facial bones).
    HeadOnly,
}

impl BoneMask {
    /// Resolves this mask against `skeleton` into one boolean per joint.
    /// Returns `None` for `BoneMask::Full` (no filtering needed) or if the
    /// anchor bone does not exist in `skeleton` (falls back to full body).
    pub fn resolve(self, skeleton: &Model) -> Option<Vec<bool>> {
        let compiled = CompiledSkeleton::new(skeleton);
        self.resolve_compiled(&compiled).map(|s| s.to_vec())
    }

    /// Returns a pre-resolved mask slice from `compiled` with zero allocations.
    pub fn resolve_compiled(self, compiled: &CompiledSkeleton) -> Option<&[bool]> {
        match self {
            BoneMask::Full => None,
            BoneMask::UpperBody => compiled.upper_body_mask.as_deref(),
            BoneMask::HeadOnly => compiled.head_only_mask.as_deref(),
        }
    }
}

/// Whether `bone` is `ancestor` or a descendant of `ancestor` in `skeleton`.
pub fn is_descendant(skeleton: &Model, mut bone: usize, ancestor: usize) -> bool {
    loop {
        if bone == ancestor {
            return true;
        }
        match skeleton.skeleton.get(bone).and_then(|b| b.parent) {
            Some(parent) => bone = parent as usize,
            None => return false,
        }
    }
}

/// Parameters controlling how an overlay clip plays and fades.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaySpec {
    /// Initial playback position in seconds.
    pub start_time: f32,
    /// Whether the clip loops until replaced or stopped.
    pub looping: bool,
    /// Fade-in duration in seconds (also used as the crossfade duration when
    /// replacing a previous clip).
    pub fade_in: f32,
    /// Fade-out duration in seconds at the end of a non-looping clip.
    pub fade_out: f32,
    /// Which bones the clip drives.
    pub mask: BoneMask,
}

impl Default for PlaySpec {
    fn default() -> Self {
        Self {
            start_time: 0.0,
            looping: false,
            fade_in: 0.20,
            fade_out: 0.25,
            mask: BoneMask::Full,
        }
    }
}

/// One clip currently playing or fading out inside an [`OverlayStack`].
#[derive(Clone)]
pub struct OverlayClip {
    pub clip: Arc<Jba>,
    pub bone_map: Vec<Option<usize>>,
    pub time: f32,
    pub looping: bool,
    /// Raw linear progress in `[0, 1]`, shaped with [`smoothstep`] when blending.
    pub alpha: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub mask: BoneMask,
}

impl OverlayClip {
    /// Effective blend weight in `[0, 1]` after smoothstep shaping.
    pub fn weight(&self) -> f32 {
        smoothstep(self.alpha)
    }
}

/// Crossfading overlay stack shared by cutscene gestures and gameplay actions.
///
/// When a new clip starts while another clip is active, the previous clip moves
/// to `outgoing` and fades down while the new clip fades up, avoiding a snap
/// back to idle between consecutive gestures.
#[derive(Default, Clone)]
pub struct OverlayStack {
    current: Option<OverlayClip>,
    outgoing: Vec<OverlayClip>,
}

impl OverlayStack {
    /// Starts a new overlay clip, smoothly crossfading from any active clip.
    pub fn play(&mut self, clip: Arc<Jba>, bone_map: Vec<Option<usize>>, spec: PlaySpec) {
        let crossfade = spec.fade_in.max(0.01);
        if let Some(mut prev) = self.current.take()
            && prev.alpha > 0.01
        {
            prev.fade_out = crossfade;
            self.push_outgoing(prev);
        }
        self.current = Some(OverlayClip {
            clip,
            bone_map,
            time: spec.start_time.max(0.0),
            looping: spec.looping,
            alpha: if spec.fade_in <= 1e-4 { 1.0 } else { 0.0 },
            fade_in: spec.fade_in.max(0.0),
            fade_out: spec.fade_out.max(0.0),
            mask: spec.mask,
        });
    }

    /// Fades the active clip back to the base pose over `fade_out` seconds.
    pub fn stop(&mut self, fade_out: f32) {
        if let Some(mut prev) = self.current.take() {
            if fade_out <= 1e-4 || prev.alpha <= 0.01 {
                return;
            }
            prev.fade_out = fade_out;
            self.push_outgoing(prev);
        }
    }

    /// Immediately clears all active and fading clips.
    pub fn clear(&mut self) {
        self.current = None;
        self.outgoing.clear();
    }

    /// Whether any active or fading overlay clip is present.
    pub fn is_active(&self) -> bool {
        self.current.is_some() || !self.outgoing.is_empty()
    }

    /// The currently active (non-outgoing) overlay clip, if any.
    pub fn current(&self) -> Option<&OverlayClip> {
        self.current.as_ref()
    }

    /// Fading-out previous clips, ordered oldest to newest.
    pub fn outgoing(&self) -> &[OverlayClip] {
        &self.outgoing
    }

    /// Advances playback time and fade weights by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        // Step outgoing clips and drop any that finish fading out.
        for clip in &mut self.outgoing {
            let len = clip.clip.length.max(0.01);
            clip.time += dt;
            if clip.looping {
                clip.time %= len;
            } else {
                clip.time = clip.time.min(len);
            }
            let rate = 1.0 / clip.fade_out.max(0.01);
            clip.alpha = (clip.alpha - dt * rate).max(0.0);
        }
        self.outgoing.retain(|clip| clip.alpha > 1e-4);

        // Step the active clip.
        let mut finished = false;
        if let Some(clip) = &mut self.current {
            let len = clip.clip.length.max(0.01);
            clip.time += dt;
            if clip.looping {
                clip.time %= len;
                if clip.fade_in <= 1e-4 {
                    clip.alpha = 1.0;
                } else {
                    clip.alpha = (clip.alpha + dt / clip.fade_in).min(1.0);
                }
            } else if clip.time >= len {
                finished = true;
            } else if clip.fade_out > 1e-4
                && len > clip.fade_out + 0.05
                && clip.time > len - clip.fade_out
            {
                let tail = ((len - clip.time) / clip.fade_out).clamp(0.0, 1.0);
                clip.alpha = clip.alpha.min(tail);
            } else if clip.fade_in <= 1e-4 {
                clip.alpha = 1.0;
            } else {
                clip.alpha = (clip.alpha + dt / clip.fade_in).min(1.0);
            }
        }
        if finished {
            self.current = None;
        }
    }

    fn push_outgoing(&mut self, clip: OverlayClip) {
        self.outgoing.push(clip);
        while self.outgoing.len() > MAX_OUTGOING {
            // Drop the weakest outgoing clip to stay bounded.
            if let Some((idx, _)) = self
                .outgoing
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.alpha.total_cmp(&b.1.alpha))
            {
                self.outgoing.remove(idx);
            } else {
                break;
            }
        }
    }
}

/// Smoothed additive yaw and pitch applied to the spine and neck chain.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AimLook {
    /// Horizontal turn in radians (positive turns left).
    pub yaw: f32,
    /// Vertical turn in radians (positive looks up).
    pub pitch: f32,
}

impl AimLook {
    /// Eases `self` toward `(target_yaw, target_pitch)` with `AIM_EASE`.
    pub fn ease_toward(&mut self, target_yaw: f32, target_pitch: f32, dt: f32) {
        let k = 1.0 - (-dt.max(0.0) / AIM_EASE).exp();
        self.yaw += (target_yaw - self.yaw) * k;
        self.pitch += (target_pitch - self.pitch) * k;
    }
}

/// Blends `overlay` into `base` in local bone space with weight `weight` in
/// `[0, 1]`, optionally restricted to joints where `mask[i]` is true.
///
/// Blending in local space before forward kinematics preserves exact bone
/// lengths during swings instead of shrinking limbs across the chord.
/// Whether a clip is additive: SWTOR's `cineaction.ad_…` gestures (a head
/// turn, a nod, a smile) store only the change from the pose under them,
/// so nearly every bone's offset is zero (a few, such as the female body's
/// eyes, keep one). Played as a whole pose, such a clip folds the body to a
/// point for its length. A whole-pose clip has an offset on almost every
/// bone.
pub fn is_additive(clip: &fmt_swtor::jba::Jba) -> bool {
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

/// Lays an additive clip's turns over `base`, at `weight`: each bone the
/// clip drives (`map`, skeleton bone to clip bone) turns by the clip's
/// turn on top of its own, and keeps its offset.
pub fn add_local(base: &mut [LocalBone], delta: &[LocalBone], map: &[Option<usize>], weight: f32) {
    let w = weight.clamp(0.0, 1.0);
    if w <= 1e-4 {
        return;
    }
    for (i, (place, d)) in base.iter_mut().zip(delta).enumerate() {
        if map.get(i).copied().flatten().is_none() {
            continue;
        }
        place.rotation = (place.rotation * Quat::IDENTITY.slerp(d.rotation, w)).normalize();
    }
}

pub fn blend_local_masked(
    base: &mut [LocalBone],
    overlay: &[LocalBone],
    weight: f32,
    mask: Option<&[bool]>,
) {
    let w = weight.clamp(0.0, 1.0);
    if w <= 1e-4 {
        return;
    }
    for (i, (place, next)) in base.iter_mut().zip(overlay).enumerate() {
        if let Some(m) = mask
            && !m.get(i).copied().unwrap_or(false)
        {
            continue;
        }
        if w >= 0.999 {
            *place = *next;
        } else {
            place.translation = place.translation.lerp(next.translation, w);
            place.rotation = place.rotation.slerp(next.rotation, w);
        }
    }
}

/// Evaluates all outgoing and active overlay clips in `stack` in local bone
/// space and blends them onto `base` in order, respecting each clip's
/// [`BoneMask`].
pub fn apply_overlays_local(skeleton: &Model, base: &mut [LocalBone], stack: &OverlayStack) {
    let compiled = CompiledSkeleton::new(skeleton);
    let mut scratch = Vec::with_capacity(compiled.bone_count);
    apply_overlays_local_into(&compiled, base, stack, &mut scratch);
}

/// Evaluates all outgoing and active overlay clips in `stack` in local bone
/// space using `compiled` and `scratch` with zero heap allocations once
/// `scratch` has capacity for `compiled.bone_count`.
pub fn apply_overlays_local_into(
    compiled: &CompiledSkeleton,
    base: &mut [LocalBone],
    stack: &OverlayStack,
    scratch: &mut Vec<LocalBone>,
) {
    let mut sample_and_blend = |base: &mut [LocalBone], overlay: &OverlayClip| {
        let w = overlay.weight();
        if w <= 1e-4 {
            return;
        }
        let t = overlay.time.clamp(0.0, overlay.clip.length.max(0.0));
        crate::model::sample_local_into(compiled, &overlay.clip, &overlay.bone_map, t, scratch);
        let mask = overlay.mask.resolve_compiled(compiled);
        blend_local_masked(base, scratch, w, mask);
    };

    for outgoing in stack.outgoing() {
        sample_and_blend(base, outgoing);
    }
    if let Some(current) = stack.current() {
        sample_and_blend(base, current);
    }
}

/// Blends `overlay` into `base` with weight `w` in `[0, 1]`, optionally
/// restricted to joints where `mask[i]` is true.
pub fn blend_masked(
    base: &mut [Transform],
    overlay: &[Transform],
    weight: f32,
    mask: Option<&[bool]>,
) {
    let w = weight.clamp(0.0, 1.0);
    if w <= 1e-4 {
        return;
    }
    for (i, (place, next)) in base.iter_mut().zip(overlay).enumerate() {
        if let Some(m) = mask
            && !m.get(i).copied().unwrap_or(false)
        {
            continue;
        }
        if w >= 0.999 {
            *place = *next;
        } else {
            place.translation = place.translation.lerp(next.translation, w);
            place.rotation = place.rotation.slerp(next.rotation, w);
            place.scale = place.scale.lerp(next.scale, w);
        }
    }
}

/// Evaluates all outgoing and active overlay clips in `stack` and blends them
/// onto `base` in order. FaceFX lip-sync keys, when present, are applied inside
/// each sampled pose so speech stays synced during gestures and transitions.
pub fn apply_overlays(
    skeleton: &Model,
    base: &mut [Transform],
    stack: &OverlayStack,
    face_keys: Option<&[SkeletonKey]>,
) {
    let sample_and_blend = |base: &mut [Transform], overlay: &OverlayClip| {
        let w = overlay.weight();
        if w <= 1e-4 {
            return;
        }
        let t = overlay.time.clamp(0.0, overlay.clip.length.max(0.0));
        let world = match face_keys {
            Some(keys) => crate::model::pose_world_with_face(
                skeleton,
                &overlay.clip,
                &overlay.bone_map,
                t,
                keys,
            ),
            None => crate::model::pose_world(skeleton, &overlay.clip, &overlay.bone_map, t),
        };
        let places = crate::model::joint_transforms(&world);
        let mask = overlay.mask.resolve(skeleton);
        blend_masked(base, &places, w, mask.as_deref());
    };

    for outgoing in stack.outgoing() {
        sample_and_blend(base, outgoing);
    }
    if let Some(current) = stack.current() {
        sample_and_blend(base, current);
    }
}

/// Maximum horizontal head/spine turn (60 degrees).
pub const MAX_LOOK_YAW: f32 = std::f32::consts::FRAC_PI_3;

/// Maximum vertical head/spine tilt (30 degrees).
pub const MAX_LOOK_PITCH: f32 = std::f32::consts::FRAC_PI_6;

/// Computes the additive spine/neck [`AimLook`] for an actor at
/// `actor_transform` (whose rest pose faces local `+Z` with `+Y` up) looking
/// from `eye_height` metres above its feet toward `target_world`.
///
/// Targets behind the actor (beyond 110 degrees off forward) return a neutral
/// gaze so characters do not twist their necks backwards.
pub fn look_at_angles(actor_transform: &Transform, eye_height: f32, target_world: Vec3) -> AimLook {
    let eye = actor_transform.translation + Vec3::Y * eye_height;
    let delta = target_world - eye;
    if delta.length_squared() < 1e-4 {
        return AimLook::default();
    }
    let local = actor_transform.rotation.inverse() * delta;
    let horiz = (local.x * local.x + local.z * local.z).sqrt();
    if horiz < 1e-4 {
        return AimLook::default();
    }
    let yaw = local.x.atan2(local.z);
    if yaw.abs() > 110.0_f32.to_radians() {
        return AimLook::default();
    }
    let pitch = local.y.atan2(horiz);
    AimLook {
        yaw: yaw.clamp(-MAX_LOOK_YAW, MAX_LOOK_YAW),
        pitch: pitch.clamp(-MAX_LOOK_PITCH, MAX_LOOK_PITCH),
    }
}

/// Applies additive spine/neck yaw and pitch from `look` onto `places` without
/// moving the pelvis or legs.
pub fn apply_aim_look(skeleton: &Model, places: &mut [Transform], look: AimLook) {
    if look.yaw.abs() < 1e-5 && look.pitch.abs() < 1e-5 {
        return;
    }
    let compiled = CompiledSkeleton::new(skeleton);
    apply_aim_look_compiled(&compiled, places, look);
}

/// Applies additive spine/neck yaw and pitch from `look` onto `places` using
/// precompiled chains and Euler ancestry checks in `compiled`.
pub fn apply_aim_look_compiled(
    compiled: &CompiledSkeleton,
    places: &mut [Transform],
    look: AimLook,
) {
    if look.yaw.abs() >= 1e-5 {
        rotate_chain_compiled(compiled, places, &compiled.yaw_chain, Vec3::Y, look.yaw);
    }
    if look.pitch.abs() >= 1e-5 {
        // Positive pitch looks up (+Y), which is a negative rotation around +X
        // for a model facing +Z.
        rotate_chain_compiled(
            compiled,
            places,
            &compiled.pitch_chain,
            Vec3::X,
            -look.pitch,
        );
    }
}

fn rotate_chain_compiled(
    compiled: &CompiledSkeleton,
    places: &mut [Transform],
    chain: &[(usize, f32)],
    axis: Vec3,
    angle: f32,
) {
    let n = places.len().min(compiled.bone_count);
    for &(index, share) in chain {
        if index >= n {
            continue;
        }
        let pivot = places[index].translation;
        let turn = Quat::from_axis_angle(axis, angle * share);
        let tin_p = compiled.tin[index];
        let tout_p = compiled.tout[index];
        for (joint, place) in places[..n].iter_mut().enumerate() {
            if compiled.tin[joint] < tin_p || compiled.tout[joint] > tout_p {
                continue;
            }
            place.translation = pivot + turn * (place.translation - pivot);
            place.rotation = (turn * place.rotation).normalize();
        }
    }
}

/// Converts Bevy joint transforms back into SWTOR clip-frame world matrices
/// (used by cloth simulation).
pub fn world_from_transforms(places: &[Transform]) -> Vec<Mat4> {
    let mut out = Vec::with_capacity(places.len());
    world_from_transforms_into(places, &mut out);
    out
}

/// Writes [`world_from_transforms`] into a reusable `out` buffer with zero
/// allocations once `out` has capacity for `places.len()`.
pub fn world_from_transforms_into(places: &[Transform], out: &mut Vec<Mat4>) {
    out.clear();
    out.reserve(places.len());
    for place in places {
        out.push(gr2::mul(
            &place.to_matrix().to_cols_array_2d(),
            &gr2::HALF_TURN_Y,
        ));
    }
}

/// Normalizes a 9-gait locomotion weight array so its positive entries sum to 1.
pub fn normalize_weights(weights: &mut [f32; 9]) {
    let sum: f32 = weights.iter().copied().sum();
    if sum > 1e-5 {
        for weight in weights.iter_mut() {
            *weight /= sum;
        }
    } else {
        *weights = [0.0; 9];
        weights[0] = 1.0;
    }
}

/// Eases `weights` toward `target` over `dt` seconds using `LOCOMOTION_EASE`.
pub fn ease_weights(weights: &mut [f32; 9], target: [f32; 9], dt: f32) {
    let k = 1.0 - (-dt.max(0.0) / LOCOMOTION_EASE).exp();
    for (weight, goal) in weights.iter_mut().zip(target) {
        *weight += (goal - *weight) * k;
    }
    normalize_weights(weights);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gr2::{Bone, Bounds, Kind, Model};
    use fmt_swtor::jba::RootMotion;

    const ID: Mat4 = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    fn dummy_clip(length: f32) -> Arc<Jba> {
        Arc::new(Jba {
            length,
            fps: 30.0,
            frames: (length * 30.0) as usize,
            bones: Vec::new(),
            root_motion: RootMotion::default(),
        })
    }

    fn test_skeleton() -> Model {
        let bone = |name: &str, parent: Option<u32>| Bone {
            name: name.to_string(),
            parent,
            local: ID,
            inverse_bind: ID,
        };
        Model {
            kind: Kind::Skeleton,
            bounds: Bounds {
                min: [0.0; 3],
                max: [0.0; 3],
            },
            meshes: Vec::new(),
            materials: Vec::new(),
            skeleton: vec![
                bone("Root", None),
                bone("Pelvis", Some(0)),
                bone("LeftLeg", Some(1)),
                bone("RootSpine", Some(0)),
                bone("Chest2", Some(3)),
                bone("Neck", Some(4)),
                bone("Neck1", Some(5)),
            ],
            attachments: Vec::new(),
        }
    }

    #[test]
    fn smoothstep_is_zero_half_one() {
        assert_eq!(smoothstep(0.0), 0.0);
        assert!((smoothstep(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(smoothstep(1.0), 1.0);
        assert_eq!(smoothstep(-1.0), 0.0);
        assert_eq!(smoothstep(2.0), 1.0);
    }

    #[test]
    fn replacing_a_gesture_crossfades_without_snapping_to_idle() {
        let mut stack = OverlayStack::default();
        let spec = PlaySpec {
            start_time: 0.0,
            looping: true,
            fade_in: 0.2,
            fade_out: 0.2,
            mask: BoneMask::Full,
        };
        stack.play(dummy_clip(2.0), Vec::new(), spec);
        // Fully fade in gesture A.
        stack.step(0.25);
        assert!((stack.current().unwrap().weight() - 1.0).abs() < 1e-5);

        // Replace with gesture B: A moves to outgoing instead of vanishing.
        stack.play(dummy_clip(2.0), Vec::new(), spec);
        assert_eq!(stack.outgoing().len(), 1);
        assert!(stack.outgoing()[0].weight() > 0.99);
        assert_eq!(stack.current().unwrap().weight(), 0.0);

        // Mid-crossfade: both clips have ~0.5 weight.
        stack.step(0.1);
        assert!((stack.outgoing()[0].weight() - 0.5).abs() < 0.05);
        assert!((stack.current().unwrap().weight() - 0.5).abs() < 0.05);

        // End of crossfade: A is pruned and B is at full weight.
        stack.step(0.15);
        assert!(stack.outgoing().is_empty());
        assert!((stack.current().unwrap().weight() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn stop_fades_out_smoothly() {
        let mut stack = OverlayStack::default();
        stack.play(
            dummy_clip(2.0),
            Vec::new(),
            PlaySpec {
                looping: true,
                fade_in: 0.0,
                ..Default::default()
            },
        );
        stack.stop(0.2);
        assert!(stack.current().is_none());
        assert_eq!(stack.outgoing().len(), 1);
        stack.step(0.1);
        assert!((stack.outgoing()[0].weight() - 0.5).abs() < 0.05);
        stack.step(0.15);
        assert!(!stack.is_active());
    }

    #[test]
    fn upper_body_mask_leaves_pelvis_and_legs_untouched() {
        let skeleton = test_skeleton();
        let mask = BoneMask::UpperBody.resolve(&skeleton).unwrap();
        let mut base = vec![Transform::from_xyz(0.0, 0.0, 0.0); skeleton.skeleton.len()];
        let overlay = vec![Transform::from_xyz(1.0, 2.0, 3.0); skeleton.skeleton.len()];
        blend_masked(&mut base, &overlay, 1.0, Some(&mask));

        // Root (0), Pelvis (1), LeftLeg (2) stay at origin.
        for joint in &base[..=2] {
            assert_eq!(joint.translation, Vec3::ZERO);
        }
        // RootSpine (3), Chest2 (4), Neck (5), Neck1 (6) take the overlay.
        for joint in &base[3..=6] {
            assert_eq!(joint.translation, Vec3::new(1.0, 2.0, 3.0));
        }
    }

    #[test]
    fn aim_look_turns_spine_and_neck_on_yaw_and_pitch_without_moving_pelvis() {
        let skeleton = test_skeleton();
        let mut places: Vec<Transform> = (0..skeleton.skeleton.len())
            .map(|i| Transform::from_xyz(0.0, i as f32 * 0.2, 0.0))
            .collect();
        apply_aim_look(
            &skeleton,
            &mut places,
            AimLook {
                yaw: 0.5,
                pitch: 0.3,
            },
        );
        // Pelvis (1) and LeftLeg (2) stay unrotated.
        assert_eq!(places[1].rotation, Quat::IDENTITY);
        assert_eq!(places[2].rotation, Quat::IDENTITY);
        // Neck1 (6) received both yaw and pitch.
        assert_ne!(places[6].rotation, Quat::IDENTITY);
    }

    #[test]
    fn look_at_angles_tracks_left_right_and_up_and_ignores_behind() {
        let actor = Transform::from_xyz(0.0, 0.0, 0.0);
        // Target ahead and to the actor's left (+X, +Z) and higher (+Y).
        let up_left = look_at_angles(&actor, 1.6, Vec3::new(1.0, 2.6, 2.0));
        assert!(up_left.yaw > 0.0, "left target gives positive yaw");
        assert!(up_left.pitch > 0.0, "higher target gives positive pitch");

        // Positive pitch tilts +Z upward (+Y).
        let skeleton = test_skeleton();
        let mut places: Vec<Transform> = (0..skeleton.skeleton.len())
            .map(|i| Transform::from_xyz(0.0, i as f32 * 0.2, 0.0))
            .collect();
        apply_aim_look(
            &skeleton,
            &mut places,
            AimLook {
                yaw: 0.0,
                pitch: 0.4,
            },
        );
        let forward = places[6].rotation * Vec3::Z;
        assert!(forward.y > 0.0, "positive pitch must tilt forward upward");

        // Target directly behind returns neutral gaze.
        let behind = look_at_angles(&actor, 1.6, Vec3::new(0.0, 1.6, -2.0));
        assert_eq!(behind, AimLook::default());
    }

    #[test]
    fn local_space_blend_preserves_exact_bone_lengths() {
        let bone = |name: &str, parent: Option<u32>| Bone {
            name: name.to_string(),
            parent,
            local: ID,
            inverse_bind: ID,
        };
        let arm = Model {
            kind: Kind::Skeleton,
            bounds: Bounds {
                min: [0.0; 3],
                max: [0.0; 3],
            },
            meshes: Vec::new(),
            materials: Vec::new(),
            skeleton: vec![
                bone("Shoulder", None),
                bone("Elbow", Some(0)),
                bone("Hand", Some(1)),
            ],
            attachments: Vec::new(),
        };
        // Pose A: arm pointing along +Z (bone length 0.1 gr2 units = 1.0 m).
        let mut pose_a = vec![
            LocalBone {
                rotation: Quat::IDENTITY,
                translation: Vec3::ZERO,
            },
            LocalBone {
                rotation: Quat::IDENTITY,
                translation: Vec3::new(0.0, 0.0, 0.1),
            },
            LocalBone {
                rotation: Quat::IDENTITY,
                translation: Vec3::new(0.0, 0.0, 0.1),
            },
        ];
        // Pose B: shoulder rotated 90 degrees around Y.
        let mut pose_b = pose_a.clone();
        pose_b[0].rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);

        blend_local_masked(&mut pose_a, &pose_b, 0.5, None);
        let world = crate::model::world_from_local(&arm, &pose_a);
        let pos = |i: usize| Vec3::new(world[i][3][0], world[i][3][1], world[i][3][2]);
        let upper_len = (pos(1) - pos(0)).length();
        let lower_len = (pos(2) - pos(1)).length();
        assert!(
            (upper_len - 1.0).abs() < 1e-5,
            "upper arm length must stay 1.0 m, got {upper_len}"
        );
        assert!(
            (lower_len - 1.0).abs() < 1e-5,
            "forearm length must stay 1.0 m, got {lower_len}"
        );
    }
}
