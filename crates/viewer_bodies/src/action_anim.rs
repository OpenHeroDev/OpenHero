//! Action Mode character animation state: guard posture, roll dodge, heavy
//! attack wind-up/release, bash hilt-shove, and 35 ms hitstop.
//!
//! Every feature in this module is active only when `Rules::action` is true.
//! When Action Mode is off, [`ActionAnimState::reset`] clears all state so
//! Classic SWTOR animations are completely unaffected.

use std::collections::BTreeSet;

use bevy::prelude::*;
use swtor_physics::driver::Sets;
use swtor_world::clipset::{Role, Stance, Weapon};

use crate::AnimationSet;
use crate::driven::{ClipBank, clip_fits};

/// Fixed duration of an Action Mode Roll Dodge in seconds (500 ms).
pub const ROLL_DODGE_DURATION_SECS: f32 = 0.5;

/// Fixed duration of Action Mode impact hitstop in seconds (35 ms).
pub const HITSTOP_DURATION_SECS: f32 = 0.035;

/// Duration of the Bash hilt-shove / pommel-strike clip in seconds.
pub const BASH_DURATION_SECS: f32 = 0.35;

/// Direction of a Roll Dodge relative to the character's facing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RollDir {
    #[default]
    Forward,
    Back,
    Left,
    Right,
}

impl RollDir {
    pub fn as_str(self) -> &'static str {
        match self {
            RollDir::Forward => "forward",
            RollDir::Back => "back",
            RollDir::Left => "left",
            RollDir::Right => "right",
        }
    }

    /// Computes roll direction from a sim 2D `dir` (`[dx, dy]`) and the
    /// character's Bevy forward vector (`transform.rotation * Vec3::Z`).
    pub fn from_sim_dir(dir: [i32; 2], body_fwd: Vec3) -> Self {
        let world_dir = Vec3::new(dir[0] as f32, 0.0, -(dir[1] as f32)).normalize_or_zero();
        if world_dir.length_squared() < 1e-4 {
            return RollDir::Back;
        }
        let fwd = Vec3::new(body_fwd.x, 0.0, body_fwd.z).normalize_or_zero();
        if fwd.length_squared() < 1e-4 {
            return RollDir::Forward;
        }
        let left = Vec3::Y.cross(fwd);
        let dot_fwd = world_dir.dot(fwd);
        let dot_left = world_dir.dot(left);
        if dot_fwd.abs() >= dot_left.abs() {
            if dot_fwd >= 0.0 {
                RollDir::Forward
            } else {
                RollDir::Back
            }
        } else if dot_left >= 0.0 {
            RollDir::Left
        } else {
            RollDir::Right
        }
    }
}

/// What one-shot Action Mode override clip is currently playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionOverrideKind {
    RollDodge,
    HeavyRelease { full: bool },
    Bash,
}

/// Active timed Action Mode animation override on a body.
#[derive(Debug, Clone)]
pub struct ActionOverride {
    pub kind: ActionOverrideKind,
    pub clip: Option<String>,
    pub elapsed: f32,
    pub duration: f32,
    pub full_body: bool,
    /// Normalized start offset in `[0.0, 1.0)` within the sampled `.jba` clip.
    pub clip_start_frac: f32,
}

impl ActionOverride {
    pub fn progress(&self) -> f32 {
        (self.elapsed / self.duration.max(0.001)).clamp(0.0, 1.0)
    }

    pub fn blend_weight(&self) -> f32 {
        let p = self.progress();
        let fade_in = (p / 0.12).min(1.0);
        let fade_out = ((1.0 - p) / 0.18).min(1.0);
        fade_in.min(fade_out).clamp(0.0, 1.0)
    }
}

/// Per-body Action Mode animation state held inside [`crate::driven::Driven`].
#[derive(Debug, Default, Clone)]
pub struct ActionAnimState {
    pub action_mode: bool,
    pub blocking: bool,
    pub guard_weight: f32,
    pub heavy_charging: bool,
    pub charge_weight: f32,
    pub charge_elapsed: f32,
    pub hitstop_remaining: f32,
    pub override_clip: Option<ActionOverride>,
}

impl ActionAnimState {
    /// Clears all Action Mode animation state (used when Action Mode is off).
    pub fn reset(&mut self) {
        self.action_mode = false;
        self.blocking = false;
        self.guard_weight = 0.0;
        self.heavy_charging = false;
        self.charge_weight = 0.0;
        self.charge_elapsed = 0.0;
        self.hitstop_remaining = 0.0;
        self.override_clip = None;
    }

    /// Triggers a hitstop pause of `secs` seconds (keeping the longest active pause).
    pub fn trigger_hitstop(&mut self, secs: f32) {
        if secs > self.hitstop_remaining {
            self.hitstop_remaining = secs;
        }
    }

    /// Consumes hitstop against `dt` and returns the effective `dt` for
    /// animation progression (`0.0` while paused).
    pub fn step_hitstop(&mut self, dt: f32) -> f32 {
        if self.hitstop_remaining <= 0.0 {
            return dt;
        }
        self.hitstop_remaining = (self.hitstop_remaining - dt).max(0.0);
        0.0
    }

    /// Whether any Action Mode animation layer is currently influencing the skeleton.
    pub fn is_active(&self) -> bool {
        self.action_mode
            && (self.guard_weight > 1e-3
                || self.charge_weight > 1e-3
                || self.override_clip.is_some())
    }

    /// Advances guard, heavy-charge, and override timers by `eff_dt`.
    pub fn step(&mut self, eff_dt: f32) {
        if !self.action_mode {
            self.reset();
            return;
        }
        let guard_target = if self.blocking && self.override_clip.is_none() {
            1.0
        } else {
            0.0
        };
        let guard_rate = 10.0 * eff_dt;
        if self.guard_weight < guard_target {
            self.guard_weight = (self.guard_weight + guard_rate).min(guard_target);
        } else {
            self.guard_weight = (self.guard_weight - guard_rate).max(guard_target);
        }

        let charge_target = if self.heavy_charging && self.override_clip.is_none() {
            1.0
        } else {
            0.0
        };
        let charge_rate = 8.0 * eff_dt;
        if self.charge_weight < charge_target {
            self.charge_weight = (self.charge_weight + charge_rate).min(charge_target);
        } else {
            self.charge_weight = (self.charge_weight - charge_rate).max(charge_target);
        }
        if self.heavy_charging {
            self.charge_elapsed += eff_dt;
        } else {
            self.charge_elapsed = 0.0;
        }

        if let Some(ov) = self.override_clip.as_mut() {
            ov.elapsed += eff_dt;
            if ov.elapsed >= ov.duration {
                self.override_clip = None;
            }
        }
    }

    /// Starts a timed Roll Dodge override scaled to 500 ms.
    pub fn start_roll_dodge(
        &mut self,
        present: &BTreeSet<String>,
        weapon: Weapon,
        dir: RollDir,
        duration: f32,
    ) {
        if !self.action_mode {
            return;
        }
        let clip = find_dodge_clip(present, weapon, dir);
        self.heavy_charging = false;
        self.charge_weight = 0.0;
        self.override_clip = Some(ActionOverride {
            kind: ActionOverrideKind::RollDodge,
            clip,
            elapsed: 0.0,
            duration: if duration > 0.05 {
                duration
            } else {
                ROLL_DODGE_DURATION_SECS
            },
            full_body: true,
            clip_start_frac: 0.0,
        });
    }

    /// Starts a Bash hilt-shove / pommel-strike override.
    pub fn start_bash(&mut self, present: &BTreeSet<String>, sets: &Sets, weapon: Weapon) {
        if !self.action_mode {
            return;
        }
        let clip = find_bash_clip(present, sets, weapon);
        self.heavy_charging = false;
        self.charge_weight = 0.0;
        self.override_clip = Some(ActionOverride {
            kind: ActionOverrideKind::Bash,
            clip,
            elapsed: 0.0,
            duration: BASH_DURATION_SECS,
            full_body: false,
            clip_start_frac: 0.0,
        });
    }

    /// Releases into a strong strike clip on Heavy Attack release.
    pub fn start_heavy_release(
        &mut self,
        present: &BTreeSet<String>,
        sets: &Sets,
        weapon: Weapon,
        full: bool,
    ) {
        if !self.action_mode {
            return;
        }
        let clip = find_heavy_release_clip(present, sets, weapon, full);
        self.heavy_charging = false;
        self.charge_weight = 0.0;
        self.override_clip = Some(ActionOverride {
            kind: ActionOverrideKind::HeavyRelease { full },
            clip,
            elapsed: 0.0,
            duration: if full { 0.45 } else { 0.35 },
            full_body: false,
            clip_start_frac: 0.22,
        });
    }

    /// Applies Action Mode animation layers (guard pose, heavy wind-up, and
    /// roll/bash/heavy-release overrides) onto `local`.
    #[allow(clippy::too_many_arguments)]
    /// Pre-resolves any clips [`Self::apply_cached`] will sample for this frame.
    pub fn prewarm_clips(
        &self,
        sets: &Sets,
        weapon: Weapon,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        if !self.action_mode {
            return;
        }
        let present = bank.folder_clips(install, &set.folder);
        if self.guard_weight > 1e-3
            && let Some(clip_name) = find_guard_clip(&present, sets, weapon)
        {
            let _ = bank.clip(install, &set.folder, &set.skeleton, &clip_name);
        }
        if self.charge_weight > 1e-3
            && let Some(clip_name) = find_heavy_charge_clip(&present, sets, weapon)
        {
            let _ = bank.clip(install, &set.folder, &set.skeleton, &clip_name);
        }
        if let Some(ov) = &self.override_clip {
            if let Some(clip_name) = ov.clip.as_deref() {
                let _ = bank.clip(install, &set.folder, &set.skeleton, clip_name);
            } else if ov.kind == ActionOverrideKind::RollDodge
                && let Some(run_name) = sets
                    .clip(Stance::Combat(weapon), Role::RunForward)
                    .or_else(|| sets.clip(Stance::Normal, Role::RunForward))
            {
                let _ = bank.clip(install, &set.folder, &set.skeleton, run_name);
            }
        }
    }

    /// Applies active Action Mode layers using read-only [`ClipBank`] lookups.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_cached(
        &self,
        local: &mut [viewer::model::LocalBone],
        upper_mask: Option<&[bool]>,
        sets: &Sets,
        weapon: Weapon,
        bank: &ClipBank,
        set: &AnimationSet,
        scratch: &mut Vec<viewer::model::LocalBone>,
    ) {
        if !self.action_mode {
            return;
        }
        let Some(present) = bank.folder_clips_cached(&set.folder) else {
            return;
        };

        if self.guard_weight > 1e-3
            && let Some(clip_name) = find_guard_clip(present, sets, weapon)
            && let Some(loaded) = bank.clip_cached(&set.folder, &set.skeleton, &clip_name)
        {
            let t = (loaded.clip.length * 0.35).min(loaded.clip.length.max(0.0));
            viewer::model::sample_local_into(
                &set.compiled,
                &loaded.clip,
                &loaded.bones,
                t,
                scratch,
            );
            viewer::blend::blend_local_masked(local, scratch, self.guard_weight, upper_mask);
        }

        if self.charge_weight > 1e-3
            && let Some(clip_name) = find_heavy_charge_clip(present, sets, weapon)
            && let Some(loaded) = bank.clip_cached(&set.folder, &set.skeleton, &clip_name)
        {
            let hold_frac = (0.14 + (self.charge_elapsed * 0.08).min(0.08)).min(0.24);
            let t = (loaded.clip.length * hold_frac).min(loaded.clip.length.max(0.0));
            viewer::model::sample_local_into(
                &set.compiled,
                &loaded.clip,
                &loaded.bones,
                t,
                scratch,
            );
            viewer::blend::blend_local_masked(local, scratch, self.charge_weight, upper_mask);
        }

        if let Some(ov) = &self.override_clip {
            let p = ov.progress();
            let w = ov.blend_weight();
            let mask = if ov.full_body { None } else { upper_mask };
            if let Some(clip_name) = ov.clip.as_deref()
                && let Some(loaded) = bank.clip_cached(&set.folder, &set.skeleton, clip_name)
            {
                let span = (1.0 - ov.clip_start_frac).max(0.1);
                let frac = (ov.clip_start_frac + p * span).clamp(0.0, 1.0);
                let t = (frac * loaded.clip.length).min(loaded.clip.length.max(0.0));
                viewer::model::sample_local_into(
                    &set.compiled,
                    &loaded.clip,
                    &loaded.bones,
                    t,
                    scratch,
                );
                if ov.kind == ActionOverrideKind::RollDodge {
                    keep_roll_over_body(&set.skeleton, &set.compiled, local, scratch);
                }
                viewer::blend::blend_local_masked(local, scratch, w, mask);
            } else if ov.kind == ActionOverrideKind::RollDodge {
                if let Some(run_name) = sets
                    .clip(Stance::Combat(weapon), Role::RunForward)
                    .or_else(|| sets.clip(Stance::Normal, Role::RunForward))
                    && let Some(loaded) = bank.clip_cached(&set.folder, &set.skeleton, run_name)
                {
                    let t = ((p * 2.0) % 1.0) * loaded.clip.length.max(0.0);
                    viewer::model::sample_local_into(
                        &set.compiled,
                        &loaded.clip,
                        &loaded.bones,
                        t,
                        scratch,
                    );
                    viewer::blend::blend_local_masked(local, scratch, w, None);
                }
                apply_crouch_dash_pose(&set.compiled, local, w);
            }
        }
    }

    pub fn apply(
        &self,
        local: &mut [viewer::model::LocalBone],
        upper_mask: Option<&[bool]>,
        sets: &Sets,
        weapon: Weapon,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
        scratch: &mut Vec<viewer::model::LocalBone>,
    ) {
        if !self.action_mode {
            return;
        }
        let present = bank.folder_clips(install, &set.folder);

        // 1. Upper-body weapon guard / parry-ready posture while blocking.
        if self.guard_weight > 1e-3
            && let Some(clip_name) = find_guard_clip(&present, sets, weapon)
            && let Some(loaded) = bank.clip(install, &set.folder, &set.skeleton, &clip_name)
        {
            let t = (loaded.clip.length * 0.35).min(loaded.clip.length.max(0.0));
            viewer::model::sample_local_into(
                &set.compiled,
                &loaded.clip,
                &loaded.bones,
                t,
                scratch,
            );
            viewer::blend::blend_local_masked(local, scratch, self.guard_weight, upper_mask);
        }

        // 2. Upper-body wind-up pose while charging a Heavy Attack.
        if self.charge_weight > 1e-3
            && let Some(clip_name) = find_heavy_charge_clip(&present, sets, weapon)
            && let Some(loaded) = bank.clip(install, &set.folder, &set.skeleton, &clip_name)
        {
            let hold_frac = (0.14 + (self.charge_elapsed * 0.08).min(0.08)).min(0.24);
            let t = (loaded.clip.length * hold_frac).min(loaded.clip.length.max(0.0));
            viewer::model::sample_local_into(
                &set.compiled,
                &loaded.clip,
                &loaded.bones,
                t,
                scratch,
            );
            viewer::blend::blend_local_masked(local, scratch, self.charge_weight, upper_mask);
        }

        // 3. Active one-shot override (Roll Dodge, Bash, or Heavy Release).
        if let Some(ov) = &self.override_clip {
            let p = ov.progress();
            let w = ov.blend_weight();
            let mask = if ov.full_body { None } else { upper_mask };
            if let Some(clip_name) = ov.clip.as_deref()
                && let Some(loaded) = bank.clip(install, &set.folder, &set.skeleton, clip_name)
            {
                let span = (1.0 - ov.clip_start_frac).max(0.1);
                let frac = (ov.clip_start_frac + p * span).clamp(0.0, 1.0);
                let t = (frac * loaded.clip.length).min(loaded.clip.length.max(0.0));
                viewer::model::sample_local_into(
                    &set.compiled,
                    &loaded.clip,
                    &loaded.bones,
                    t,
                    scratch,
                );
                if ov.kind == ActionOverrideKind::RollDodge {
                    keep_roll_over_body(&set.skeleton, &set.compiled, local, scratch);
                }
                viewer::blend::blend_local_masked(local, scratch, w, mask);
            } else if ov.kind == ActionOverrideKind::RollDodge {
                // Fast crouch-dash fallback when a body lacks a native dodge/roll clip.
                if let Some(run_name) = sets
                    .clip(Stance::Combat(weapon), Role::RunForward)
                    .or_else(|| sets.clip(Stance::Normal, Role::RunForward))
                    && let Some(loaded) = bank.clip(install, &set.folder, &set.skeleton, run_name)
                {
                    let t = ((p * 2.0) % 1.0) * loaded.clip.length.max(0.0);
                    viewer::model::sample_local_into(
                        &set.compiled,
                        &loaded.clip,
                        &loaded.bones,
                        t,
                        scratch,
                    );
                    viewer::blend::blend_local_masked(local, scratch, w, None);
                }
                apply_crouch_dash_pose(&set.compiled, local, w);
            }
        }
    }
}

/// Where `bone` stands in the skeleton's own space (y up) under `local`.
fn bone_place(
    skeleton: &fmt_swtor::gr2::Model,
    local: &[viewer::model::LocalBone],
    bone: usize,
) -> Option<Vec3> {
    let mut place = local.get(bone)?.translation;
    let mut at = bone;
    while let Some(up) = parent_of(skeleton, at) {
        let b = local.get(up)?;
        place = b.rotation * place + b.translation;
        at = up;
    }
    Some(place)
}

/// The bone `bone` hangs from, by the rule `world_from_local` poses with.
fn parent_of(skeleton: &fmt_swtor::gr2::Model, bone: usize) -> Option<usize> {
    let up = skeleton.skeleton.get(bone)?.parent? as usize;
    (up < bone).then_some(up)
}

/// Takes a roll clip's own travel out of `roll`: the whole pose slides level
/// until its pelvis is over the spot where `base` has it. The sim moves the
/// body through a Roll Dodge, so travel in the clip as well would draw it
/// away from where it stands. The clip's rise and fall stays.
fn keep_roll_over_body(
    skeleton: &fmt_swtor::gr2::Model,
    compiled: &viewer::model::CompiledSkeleton,
    base: &[viewer::model::LocalBone],
    roll: &mut [viewer::model::LocalBone],
) {
    let Some(pelvis) = compiled.index_of("Pelvis") else {
        return;
    };
    let (Some(want), Some(have)) = (
        bone_place(skeleton, base, pelvis),
        bone_place(skeleton, roll, pelvis),
    ) else {
        return;
    };
    let slide = Vec3::new(want.x - have.x, 0.0, want.z - have.z);
    // A skeleton can have several roots (the spine's may not be the
    // pelvis's), and all of them slide together.
    for (i, bone) in roll.iter_mut().enumerate() {
        if parent_of(skeleton, i).is_none() {
            bone.translation += slide;
        }
    }
}

/// Applies a procedural crouch-forward lean onto `Pelvis`, `LowerBack`, and
/// `Chest` for the Roll Dodge fallback when no native dodge/roll clip exists.
pub fn apply_crouch_dash_pose(
    compiled: &viewer::model::CompiledSkeleton,
    local: &mut [viewer::model::LocalBone],
    weight: f32,
) {
    if weight <= 1e-4 {
        return;
    }
    if let Some(pelvis) = compiled.index_of("Pelvis")
        && let Some(b) = local.get_mut(pelvis)
    {
        // Drop hip height ~2.5 dm (0.25 m in GR2 decimetres) during the dash.
        b.translation.y -= 2.5 * weight;
    }
    let lean = Quat::from_rotation_x(0.32 * weight);
    for name in ["LowerBack", "Chest"] {
        if let Some(idx) = compiled.index_of(name)
            && let Some(b) = local.get_mut(idx)
        {
            b.rotation = (b.rotation * lean).normalize();
        }
    }
}

/// Picks a weapon guard / parry-ready clip for `weapon` from `present` or `sets`.
pub fn find_guard_clip(present: &BTreeSet<String>, sets: &Sets, weapon: Weapon) -> Option<String> {
    let tok = weapon.token();
    let candidates = [
        format!("cb_{tok}_block_high_right_1"),
        format!("cb_{tok}_parry_high_right_1"),
        format!("cb_{tok}_parry_north_right_1"),
        format!("cb_{tok}_deflect_high_right_1"),
        format!("cb_{tok}_parry_low_right_1"),
        format!("cb_knight_{tok}_parry_1"),
    ];
    for c in candidates {
        if present.contains(&c) {
            return Some(c);
        }
    }
    sets.clip(Stance::Combat(weapon), Role::Parry)
        .or_else(|| sets.clip(Stance::Combat(weapon), Role::Idle))
        .map(str::to_string)
}

/// Picks a native SWTOR dive-roll / dodge clip for `weapon` and `dir` from
/// `present`, prioritizing real directional dive-roll `.jba` clips before
/// standing evade clips.
pub fn find_dodge_clip(present: &BTreeSet<String>, weapon: Weapon, dir: RollDir) -> Option<String> {
    let tok = weapon.token();
    let d = dir.as_str();
    let roll_candidates = [
        format!("cb_dive_roll_{tok}_stand_{d}_01"),
        format!("cb_dive_roll_{tok}_crouch_{d}_01"),
        format!("am_dive_roll_draw_{tok}_{d}_01"),
        // Single saber / unarmed share the humanoid dive-roll rig; fall back to
        // dual-saber or pistol dive-roll so Jedi/Sith still perform a real roll.
        format!("am_dive_roll_draw_2saber_{d}_01"),
        format!("cb_dive_roll_pistol_stand_{d}_01"),
        format!("am_dive_roll_draw_pistol_{d}_01"),
        format!("cb_dive_roll_{tok}_stand_forward_01"),
        format!("am_dive_roll_draw_{tok}_forward_01"),
        format!("cb_{tok}_roll_forward"),
        format!("mv_{tok}_roll_forward"),
        "mv_roll_forward".to_string(),
    ];
    for c in roll_candidates {
        if present.contains(&c) {
            return Some(c);
        }
    }
    let evade_candidates = [
        format!("ev_{tok}_dodge_1"),
        format!("ev_{tok}_dodge_right_1"),
        format!("ev_{tok}_dodge_left_1"),
        "ev_pistol_dodge_1".to_string(),
        "ev_bfg_dodge_right_1".to_string(),
        "ev_dodge_right_1".to_string(),
        "ev_dodge_left_1".to_string(),
        "ev_dodge_1".to_string(),
    ];
    for c in evade_candidates {
        if present.contains(&c) && clip_fits(&c, weapon) {
            return Some(c);
        }
    }
    present
        .iter()
        .find(|name| {
            let lower = name.to_ascii_lowercase();
            (lower.contains("dive_roll")
                || lower.starts_with("ev_")
                || lower.contains("_roll_")
                || lower.contains("_dodge_"))
                && clip_fits(name, weapon)
        })
        .cloned()
}

/// Picks a Heavy Attack wind-up clip for `weapon`.
pub fn find_heavy_charge_clip(
    _present: &BTreeSet<String>,
    sets: &Sets,
    weapon: Weapon,
) -> Option<String> {
    let stance = Stance::Combat(weapon);
    sets.clip(stance, Role::Special2)
        .or_else(|| sets.clip(stance, Role::Special1))
        .or_else(|| sets.clip(stance, Role::Attack))
        .map(str::to_string)
}

/// Picks a Heavy Attack release strike clip for `weapon`.
pub fn find_heavy_release_clip(
    _present: &BTreeSet<String>,
    sets: &Sets,
    weapon: Weapon,
    full: bool,
) -> Option<String> {
    let stance = Stance::Combat(weapon);
    if full {
        sets.clip(stance, Role::Special2)
            .or_else(|| sets.clip(stance, Role::Charge))
            .or_else(|| sets.clip(stance, Role::Special1))
            .or_else(|| sets.clip(stance, Role::Attack))
    } else {
        sets.clip(stance, Role::Special1)
            .or_else(|| sets.clip(stance, Role::Attack))
    }
    .map(str::to_string)
}

/// Picks a quick hilt-shove / melee-pommel / kick clip for `Intent::Bash`.
pub fn find_bash_clip(present: &BTreeSet<String>, sets: &Sets, weapon: Weapon) -> Option<String> {
    let tok = weapon.token();
    let candidates = [
        format!("cb_{tok}_hilt_strike"),
        format!("cb_{tok}_hilt_strike_1"),
        "cb_saber_hilt_strike".to_string(),
        format!("cb_{tok}_kick_attack_right_1"),
        "cb_unarmed_attack_right_1".to_string(),
    ];
    for c in candidates {
        if present.contains(&c) && clip_fits(&c, weapon) {
            return Some(c);
        }
    }
    let stance = Stance::Combat(weapon);
    sets.clip(stance, Role::Kick)
        .or_else(|| sets.clip(stance, Role::Attack))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hitstop_pauses_effective_dt_for_35ms_then_resumes() {
        let mut state = ActionAnimState::default();
        state.action_mode = true;
        state.trigger_hitstop(HITSTOP_DURATION_SECS);
        assert_eq!(state.step_hitstop(0.016), 0.0);
        assert_eq!(state.step_hitstop(0.016), 0.0);
        assert_eq!(state.step_hitstop(0.016), 0.0);
        assert!((state.step_hitstop(0.016) - 0.016).abs() < 1e-6);
    }

    #[test]
    fn classic_mode_reset_clears_all_action_anim_state() {
        let mut state = ActionAnimState {
            action_mode: true,
            blocking: true,
            guard_weight: 0.8,
            heavy_charging: true,
            charge_weight: 0.6,
            charge_elapsed: 0.5,
            hitstop_remaining: 0.035,
            override_clip: Some(ActionOverride {
                kind: ActionOverrideKind::RollDodge,
                clip: Some("ev_dodge_right_1".into()),
                elapsed: 0.1,
                duration: 0.5,
                full_body: true,
                clip_start_frac: 0.0,
            }),
        };
        state.step(0.016);
        assert!(state.is_active());

        state.action_mode = false;
        state.step(0.016);
        assert!(!state.is_active());
        assert_eq!(state.guard_weight, 0.0);
        assert_eq!(state.charge_weight, 0.0);
        assert!(state.override_clip.is_none());
    }

    #[test]
    fn dodge_clip_prefers_native_dive_roll_over_ev_dodge_and_falls_back_to_none() {
        let mut present = BTreeSet::new();
        present.insert("ev_dodge_right_1".to_string());
        present.insert("ev_pistol_dodge_1".to_string());
        present.insert("cb_dive_roll_pistol_stand_forward_01".to_string());
        present.insert("am_dive_roll_draw_2saber_back_01".to_string());
        assert_eq!(
            find_dodge_clip(&present, Weapon::Pistol, RollDir::Forward).as_deref(),
            Some("cb_dive_roll_pistol_stand_forward_01")
        );
        assert_eq!(
            find_dodge_clip(&present, Weapon::Saber, RollDir::Back).as_deref(),
            Some("am_dive_roll_draw_2saber_back_01")
        );
        let empty = BTreeSet::new();
        assert_eq!(
            find_dodge_clip(&empty, Weapon::Saber, RollDir::Forward),
            None
        );
    }

    /// A turned root over the pelvis, and a spine with a root of its own.
    fn roll_skeleton() -> fmt_swtor::gr2::Model {
        let bone = |name: &str, parent: Option<u32>| fmt_swtor::gr2::Bone {
            name: name.into(),
            parent,
            local: Mat4::IDENTITY.to_cols_array_2d(),
            inverse_bind: Mat4::IDENTITY.to_cols_array_2d(),
        };
        fmt_swtor::gr2::Model {
            kind: fmt_swtor::gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                bone("Bip01", None),
                bone("Pelvis", Some(0)),
                bone("RootSpine", None),
                bone("Chest", Some(2)),
            ],
            attachments: vec![],
        }
    }

    fn roll_pose(places: [Vec3; 4]) -> Vec<viewer::model::LocalBone> {
        let mut pose = places.map(|translation| viewer::model::LocalBone {
            rotation: Quat::IDENTITY,
            translation,
        });
        pose[0].rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        pose.to_vec()
    }

    #[test]
    fn a_roll_clip_that_travels_stays_over_the_body() {
        let skeleton = roll_skeleton();
        let compiled = viewer::model::CompiledSkeleton::new(&skeleton);
        let base = roll_pose([
            Vec3::ZERO,
            Vec3::new(0.0, 0.10, 0.0),
            Vec3::new(0.0, 0.11, 0.0),
            Vec3::new(0.0, 0.02, 0.0),
        ]);
        // Curled up low and far off to one side. The travel is in the
        // pelvis's own key, under a turned root.
        let mut roll = roll_pose([
            Vec3::ZERO,
            Vec3::new(0.3, 0.04, 0.2),
            Vec3::new(0.2, 0.05, -0.3),
            Vec3::new(0.0, 0.02, 0.0),
        ]);
        let places = |pose: &[viewer::model::LocalBone]| -> Vec<Vec3> {
            (0..4)
                .map(|i| bone_place(&skeleton, pose, i).unwrap())
                .collect()
        };
        let before = places(&roll);
        assert!(before[1].x.abs() > 0.1 && before[1].z.abs() > 0.1);

        keep_roll_over_body(&skeleton, &compiled, &base, &mut roll);
        let after = places(&roll);

        assert!(after[1].abs_diff_eq(Vec3::new(0.0, 0.04, 0.0), 1e-5));
        // The body keeps its shape: the spine slid with the pelvis.
        assert!((after[3] - after[1]).abs_diff_eq(before[3] - before[1], 1e-5));
    }

    #[test]
    fn a_roll_clip_that_stays_put_is_unchanged() {
        let skeleton = roll_skeleton();
        let compiled = viewer::model::CompiledSkeleton::new(&skeleton);
        let base = roll_pose([Vec3::ZERO, Vec3::Y * 0.10, Vec3::Y * 0.11, Vec3::ZERO]);
        let mut roll = roll_pose([Vec3::ZERO, Vec3::Y * 0.04, Vec3::Y * 0.05, Vec3::ZERO]);
        let before = roll.clone();
        keep_roll_over_body(&skeleton, &compiled, &base, &mut roll);
        assert_eq!(roll, before);
    }

    #[test]
    fn bash_clip_prefers_hilt_strike_then_kick_then_attack() {
        let mut present = BTreeSet::new();
        present.insert("cb_saber_hilt_strike".to_string());
        let sets = Sets::from_clips(&present, Weapon::Saber);
        assert_eq!(
            find_bash_clip(&present, &sets, Weapon::Saber).as_deref(),
            Some("cb_saber_hilt_strike")
        );

        let mut kick_present = BTreeSet::new();
        kick_present.insert("cb_saber_kick_attack_right_1".to_string());
        let kick_sets = Sets::from_clips(&kick_present, Weapon::Saber);
        assert_eq!(
            find_bash_clip(&kick_present, &kick_sets, Weapon::Saber).as_deref(),
            Some("cb_saber_kick_attack_right_1")
        );
    }

    #[test]
    fn guard_clip_picks_block_or_parry_when_present() {
        let mut present = BTreeSet::new();
        present.insert("cb_saber_block_high_right_1".to_string());
        let sets = Sets::from_clips(&present, Weapon::Saber);
        assert_eq!(
            find_guard_clip(&present, &sets, Weapon::Saber).as_deref(),
            Some("cb_saber_block_high_right_1")
        );
    }
}
