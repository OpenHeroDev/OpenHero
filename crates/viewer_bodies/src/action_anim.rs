//! Timed poses the fight lays over a body: the guard, the roll dodge, a heavy
//! attack's wind-up and release, the bash, the dive roll into cover, the drop
//! into cover, a gun raised to aim, and the short hitstop.
//!
//! The guard, the dodge, the heavy attack and the bash each follow their own
//! switch in [`sim::Rules`]. A switch that turns off fades its pose out at
//! once, so nothing stays stuck. The cover poses and the raised gun follow the
//! simulation in every combat style and need no switch.

use std::collections::BTreeSet;

use bevy::prelude::*;
use swtor_physics::driver::Sets;
use swtor_world::clipset::{
    Role, Stance, Weapon, aim_idle_clip, cover_enter_clip, cover_roll_clip,
};

use crate::AnimationSet;
use crate::driven::{ClipBank, clip_fits};

/// Fixed duration of an Action Mode Roll Dodge in seconds (500 ms).
pub const ROLL_DODGE_DURATION_SECS: f32 = 0.5;

/// Fixed duration of Action Mode impact hitstop in seconds (35 ms).
pub const HITSTOP_DURATION_SECS: f32 = 0.035;

/// Duration of the Bash hilt-shove / pommel-strike clip in seconds.
pub const BASH_DURATION_SECS: f32 = 0.35;

/// How long a timed pose that is broken off takes to fade out, in seconds.
pub const CUT_FADE_SECS: f32 = 0.12;

/// How far into a deflection the blade meets the bolt, in seconds. The scripts of
/// SWTOR's enemies start the deflection when their bolt is this far from the
/// blade.
pub const DEFLECT_CONTACT_SECS: f32 = 0.25;

/// How far into a parry or a block the weapons meet, in seconds. SWTOR's parry
/// clips mark their contact here, and the ordinary swings land their blow at the
/// same time. The block clips mark none, so they use this time (inferred).
pub const BLOCK_CONTACT_SECS: f32 = 0.3;

/// How strongly an ordinary block of a blow from the side shows. SWTOR plays the
/// same clip for a block and a parry there, so the smaller movement tells it from
/// a Perfect Block (OpenHero's own).
pub const SIDE_BLOCK_STRENGTH: f32 = 0.6;

/// How long after its contact a reaction still covers another blow, in seconds
/// (OpenHero's own).
const REACTION_COVERS_SECS: f32 = 0.25;

/// How long a reaction takes to blend in over the guard or over the reaction
/// before it, and to blend out (OpenHero's own).
const REACTION_BLEND_SECS: f32 = 0.1;

/// How far, in seconds, a cover roll may run ahead of the simulation's leap.
/// The simulation moves in steps of 25 ms, and the clip runs on between them.
const COVER_ROLL_AHEAD_SECS: f32 = 0.05;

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
    HeavyRelease {
        full: bool,
    },
    Bash,
    /// The dive roll to a cover spot. It follows the simulation's leap.
    CoverRoll,
    /// The drop into cover on the spot.
    CoverEnter,
}

impl ActionOverrideKind {
    /// Whether the rules in force let this pose play.
    fn allowed(self, rules: sim::Rules) -> bool {
        match self {
            ActionOverrideKind::RollDodge => rules.dodge,
            ActionOverrideKind::HeavyRelease { .. } => rules.light_heavy,
            ActionOverrideKind::Bash => rules.bash,
            ActionOverrideKind::CoverRoll | ActionOverrideKind::CoverEnter => true,
        }
    }

    /// Whether the pose rolls the body over the ground, so that the clip's own
    /// travel has to come out and a crouched dash can stand in for it.
    fn rolls(self) -> bool {
        matches!(
            self,
            ActionOverrideKind::RollDodge | ActionOverrideKind::CoverRoll
        )
    }

    /// Whether the pose belongs to cover.
    pub fn is_cover(self) -> bool {
        matches!(
            self,
            ActionOverrideKind::CoverRoll | ActionOverrideKind::CoverEnter
        )
    }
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
    /// Set when the pose is broken off before its end: the seconds since.
    pub cut: Option<f32>,
}

impl ActionOverride {
    pub fn progress(&self) -> f32 {
        (self.elapsed / self.duration.max(0.001)).clamp(0.0, 1.0)
    }

    pub fn blend_weight(&self) -> f32 {
        let p = self.progress();
        let fade_in = (p / 0.12).min(1.0);
        let fade_out = ((1.0 - p) / 0.18).min(1.0);
        let left = self
            .cut
            .map_or(1.0, |t| 1.0 - (t / CUT_FADE_SECS).clamp(0.0, 1.0));
        fade_in.min(fade_out).clamp(0.0, 1.0) * left
    }
}

/// One reaction to a blocked blow: its clip, how far into it the body is, when the
/// weapon meets the blow and how long the clip is, in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct ReactionClip {
    pub clip: String,
    pub time: f32,
    pub contact: f32,
    pub length: f32,
    /// How strongly the clip shows over the guard at its most, from 0 to 1.
    pub strength: f32,
}

/// The reaction that a body which holds its guard plays over that guard: a
/// deflected bolt, a block or a parry. A later blow blends from it into the next
/// one.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardReaction {
    pub now: ReactionClip,
    /// Seconds since `now` started to blend in.
    since: f32,
    /// The reaction before it and how strongly it showed, until `now` shows
    /// fully.
    before: Option<(ReactionClip, f32)>,
}

impl GuardReaction {
    /// How strongly the present clip shows over what lies below it, from 0 to 1.
    pub fn weight(&self) -> f32 {
        let left = (self.now.length - self.now.time) / REACTION_BLEND_SECS;
        (self.since / REACTION_BLEND_SECS).min(left).clamp(0.0, 1.0) * self.now.strength
    }
}

/// One body's timed poses, held inside [`crate::driven::Driven`].
#[derive(Debug, Default, Clone)]
pub struct ActionAnimState {
    /// The rules in force. Change them with [`Self::set_rules`].
    rules: sim::Rules,
    pub blocking: bool,
    pub guard_weight: f32,
    pub heavy_charging: bool,
    pub charge_weight: f32,
    pub charge_elapsed: f32,
    pub hitstop_remaining: f32,
    /// Whether the body aims a gun by hand.
    pub aiming: bool,
    /// How far the gun is raised, from 0 to 1.
    pub aim_weight: f32,
    /// Seconds into the raised pose's idle clip.
    aim_time: f32,
    pub override_clip: Option<ActionOverride>,
    /// The reaction to a blocked blow that plays over the guard.
    pub reaction: Option<GuardReaction>,
}

impl ActionAnimState {
    /// Whether the body holds its guard up now.
    pub fn guards(&self) -> bool {
        self.rules.block && self.blocking && self.override_clip.is_none()
    }

    /// Whether the reaction that plays also answers a blow that arrives in
    /// `arrives` seconds. Blows that follow each other closely then share one
    /// movement, and a clip never starts while the one before it still blends in.
    pub fn reaction_covers(&self, arrives: f32) -> bool {
        self.reaction.as_ref().is_some_and(|d| {
            let contact = d.now.contact - d.now.time;
            d.since < REACTION_BLEND_SECS || arrives <= contact + REACTION_COVERS_SECS
        })
    }

    /// Starts a reaction over the guard.
    pub fn start_reaction(&mut self, clip: ReactionClip) {
        let before = self.reaction.take().map(|d| {
            let weight = d.weight();
            (d.now, weight)
        });
        self.reaction = Some(GuardReaction {
            now: clip,
            since: 0.0,
            before,
        });
    }

    /// Advances the reaction. It ends with its clip, or when the guard is down.
    fn step_reaction(&mut self, dt: f32) {
        let guard_up = self.guards() || self.guard_weight > 1e-3;
        let Some(d) = self.reaction.as_mut() else {
            return;
        };
        d.now.time += dt;
        d.since += dt;
        if let Some((before, _)) = d.before.as_mut() {
            before.time += dt;
        }
        if d.since >= REACTION_BLEND_SECS {
            d.before = None;
        }
        if !guard_up || d.now.time >= d.now.length {
            self.reaction = None;
        }
    }

    /// The rules in force.
    pub fn rules(&self) -> sim::Rules {
        self.rules
    }

    /// Takes the rules in force. A pose whose rule just turned off starts to
    /// fade out, and a hitstop ends when no rule that causes one is left.
    pub fn set_rules(&mut self, rules: sim::Rules) {
        if self.rules == rules {
            return;
        }
        self.rules = rules;
        if !Self::hitstops(rules) {
            self.hitstop_remaining = 0.0;
        }
        if self
            .override_clip
            .as_ref()
            .is_some_and(|ov| !ov.kind.allowed(rules))
        {
            self.cut_override();
        }
    }

    /// Whether a rule that causes hitstop is on: a perfect block, a bash that
    /// interrupts, and a full heavy attack each cause one.
    fn hitstops(rules: sim::Rules) -> bool {
        rules.block || rules.bash || rules.light_heavy
    }

    /// Breaks off the timed pose, which fades out over [`CUT_FADE_SECS`].
    pub fn cut_override(&mut self) {
        if let Some(ov) = self.override_clip.as_mut() {
            ov.cut.get_or_insert(0.0);
        }
    }

    /// Breaks off a dive roll into cover or a drop into cover. Other timed
    /// poses play on.
    pub fn cut_cover(&mut self) {
        if self
            .override_clip
            .as_ref()
            .is_some_and(|ov| ov.kind.is_cover())
        {
            self.cut_override();
        }
    }

    /// Triggers a hitstop pause of `secs` seconds (keeping the longest active pause).
    pub fn trigger_hitstop(&mut self, secs: f32) {
        if Self::hitstops(self.rules) && secs > self.hitstop_remaining {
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

    /// Whether any of these poses is on the skeleton now.
    pub fn is_active(&self) -> bool {
        self.guard_weight > 1e-3
            || self.charge_weight > 1e-3
            || self.aim_weight > 1e-3
            || self.override_clip.is_some()
    }

    /// Advances guard, heavy-charge, and override timers by `eff_dt`.
    pub fn step(&mut self, eff_dt: f32) {
        let guard_target = if self.rules.block && self.blocking && self.override_clip.is_none() {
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

        self.step_reaction(eff_dt);

        let charging = self.rules.light_heavy && self.heavy_charging;
        let charge_target = if charging && self.override_clip.is_none() {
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
        if charging {
            self.charge_elapsed += eff_dt;
        } else {
            self.charge_elapsed = 0.0;
        }

        let aim_target = if self.aiming { 1.0 } else { 0.0 };
        let aim_rate = 6.0 * eff_dt;
        if self.aim_weight < aim_target {
            self.aim_weight = (self.aim_weight + aim_rate).min(aim_target);
        } else {
            self.aim_weight = (self.aim_weight - aim_rate).max(aim_target);
        }
        self.aim_time = if self.aim_weight > 0.0 {
            self.aim_time + eff_dt
        } else {
            0.0
        };

        if let Some(ov) = self.override_clip.as_mut() {
            ov.elapsed += eff_dt;
            if let Some(cut) = ov.cut.as_mut() {
                *cut += eff_dt;
            }
            if ov.elapsed >= ov.duration || ov.cut.is_some_and(|t| t >= CUT_FADE_SECS) {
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
        if !self.rules.dodge {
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
            cut: None,
        });
    }

    /// Starts a Bash hilt-shove / pommel-strike override.
    pub fn start_bash(&mut self, present: &BTreeSet<String>, sets: &Sets, weapon: Weapon) {
        if !self.rules.bash {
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
            cut: None,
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
        if !self.rules.light_heavy {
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
            cut: None,
        });
    }

    /// Starts the dive roll to a cover spot. The roll lasts as long as the
    /// simulation's leap, and starts `elapsed` seconds into it.
    pub fn start_cover_roll(
        &mut self,
        present: &BTreeSet<String>,
        weapon: Weapon,
        dir: RollDir,
        elapsed: f32,
        duration: f32,
    ) {
        self.heavy_charging = false;
        self.charge_weight = 0.0;
        self.override_clip = Some(ActionOverride {
            kind: ActionOverrideKind::CoverRoll,
            clip: find_cover_roll_clip(present, weapon, dir),
            elapsed: elapsed.max(0.0),
            duration: duration.max(0.05),
            full_body: true,
            clip_start_frac: 0.0,
            cut: None,
        });
    }

    /// Keeps a running cover roll in time with the simulation's leap, which
    /// is `elapsed` seconds old. The roll waits while the simulation runs
    /// slowly, and catches up when it is behind.
    pub fn follow_cover_roll(&mut self, elapsed: f32) {
        if let Some(ov) = self.override_clip.as_mut()
            && ov.kind == ActionOverrideKind::CoverRoll
            && ov.cut.is_none()
        {
            let elapsed = elapsed.max(0.0);
            ov.elapsed = ov.elapsed.clamp(elapsed, elapsed + COVER_ROLL_AHEAD_SECS);
        }
    }

    /// Starts the drop into cover on the spot, with the clip's own length. A
    /// body without the clip only blends into the crouch.
    pub fn start_cover_enter(&mut self, clip: String, length: f32) {
        self.override_clip = Some(ActionOverride {
            kind: ActionOverrideKind::CoverEnter,
            clip: Some(clip),
            elapsed: 0.0,
            duration: length.max(0.05),
            full_body: true,
            clip_start_frac: 0.0,
            cut: None,
        });
    }

    /// Pre-resolves any clips [`Self::apply_cached`] will sample for this frame.
    pub fn prewarm_clips(
        &self,
        sets: &Sets,
        weapon: Weapon,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        if !self.is_active() {
            return;
        }
        let present = bank.folder_clips(install, &set.folder);
        if self.aim_weight > 1e-3
            && let Some(clip_name) = find_aim_clip(&present, weapon)
        {
            let _ = bank.clip(install, &set.folder, &set.skeleton, clip_name);
        }
        if self.guard_weight > 1e-3
            && let Some(clip_name) = find_guard_clip(&present, sets, weapon)
        {
            let _ = bank.clip(install, &set.folder, &set.skeleton, &clip_name);
        }
        // A reaction starts about a quarter of a second before its blow arrives,
        // so the clips load while the guard goes up.
        if self.guard_weight > 1e-3 && self.guard_weight < 1.0 {
            for clip_name in reaction_clips(&present, weapon) {
                let _ = bank.clip(install, &set.folder, &set.skeleton, clip_name);
            }
        }
        if let Some(d) = &self.reaction {
            for play in std::iter::once(&d.now).chain(d.before.as_ref().map(|(b, _)| b)) {
                let _ = bank.clip(install, &set.folder, &set.skeleton, &play.clip);
            }
        }
        if self.charge_weight > 1e-3
            && let Some(clip_name) = find_heavy_charge_clip(&present, sets, weapon)
        {
            let _ = bank.clip(install, &set.folder, &set.skeleton, &clip_name);
        }
        if let Some(ov) = &self.override_clip {
            if let Some(clip_name) = ov.clip.as_deref() {
                let _ = bank.clip(install, &set.folder, &set.skeleton, clip_name);
            } else if ov.kind.rolls()
                && let Some(run_name) = sets
                    .clip(Stance::Combat(weapon), Role::RunForward)
                    .or_else(|| sets.clip(Stance::Normal, Role::RunForward))
            {
                let _ = bank.clip(install, &set.folder, &set.skeleton, run_name);
            }
        }
    }

    /// Raises the gun over the movement pose, on the upper body only. It goes
    /// under the body's own actions, so a shot plays over it.
    pub fn apply_aim(
        &self,
        local: &mut [viewer::model::LocalBone],
        upper_mask: Option<&[bool]>,
        weapon: Weapon,
        bank: &ClipBank,
        set: &AnimationSet,
        scratch: &mut Vec<viewer::model::LocalBone>,
    ) {
        // Without a mask the pose would take the legs as well.
        if self.aim_weight <= 1e-3 || upper_mask.is_none() {
            return;
        }
        if let Some(present) = bank.folder_clips_cached(&set.folder)
            && let Some(clip_name) = find_aim_clip(present, weapon)
            && let Some(loaded) = bank.clip_cached(&set.folder, &set.skeleton, clip_name)
        {
            let t = self.aim_time % loaded.clip.length.max(0.001);
            viewer::model::sample_local_into(
                &set.compiled,
                &loaded.clip,
                &loaded.bones,
                t,
                scratch,
            );
            let w = viewer::blend::smoothstep(self.aim_weight);
            viewer::blend::blend_local_masked(local, scratch, w, upper_mask);
        }
    }

    /// Lays the guard, the wind-up and the timed pose over `local`, using
    /// read-only [`ClipBank`] lookups.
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
        if !self.is_active() {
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

        // The guard holds its pose at full weight, so a reaction has to lie
        // over it. It goes down together with the guard.
        if let Some(d) = &self.reaction {
            let mut lay = |play: &ReactionClip, weight: f32| {
                let Some(loaded) = bank.clip_cached(&set.folder, &set.skeleton, &play.clip) else {
                    return;
                };
                viewer::model::sample_local_into(
                    &set.compiled,
                    &loaded.clip,
                    &loaded.bones,
                    play.time.min(loaded.clip.length.max(0.0)),
                    scratch,
                );
                let weight = weight * self.guard_weight;
                viewer::blend::blend_local_masked(local, scratch, weight, upper_mask);
            };
            if let Some((before, weight)) = &d.before {
                let left = (before.length - before.time) / REACTION_BLEND_SECS;
                lay(before, weight.min(left.clamp(0.0, 1.0)));
            }
            lay(&d.now, d.weight());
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
                if ov.kind.rolls() || ov.kind.is_cover() {
                    keep_roll_over_body(&set.skeleton, &set.compiled, local, scratch);
                }
                viewer::blend::blend_local_masked(local, scratch, w, mask);
            } else if ov.kind.rolls() {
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

/// The clips that `present` holds for `weapon` to deflect, block and parry with.
fn reaction_clips(present: &BTreeSet<String>, weapon: Weapon) -> impl Iterator<Item = &str> {
    ["deflect", "block", "parry"]
        .into_iter()
        .flat_map(move |kind| {
            let start = format!("cb_{}_{kind}_", weapon.token());
            present
                .range(start.clone()..)
                .take_while(move |name| name.starts_with(&start))
                .map(String::as_str)
        })
}

/// The clip of `action` (`Block` or `Parry`) for a weapon that SWTOR's action
/// table has no such action for, which is a body without a weapon. Its folder
/// still holds parries for bare hands. A body without a block clip blocks with the
/// plain forward parry, so a Perfect Block still looks different (inferred).
/// `quadrant` is the attacker's side, see [`crate::driven::enemy_quadrant`].
pub fn find_block_clip(
    present: &BTreeSet<String>,
    weapon: Weapon,
    action: &str,
    quadrant: &str,
) -> Option<String> {
    let front: &[&str] = if action.eq_ignore_ascii_case("Parry") {
        &["parry_high_right_1", "parry_north_right_1"]
    } else {
        &["block_high_right_1", "parry_north_right_1"]
    };
    let names: &[&str] = match quadrant {
        "E" => &["parry_east_right"],
        "W" => &["parry_west_right"],
        "S" => &["parry_south_right"],
        _ => front,
    };
    names
        .iter()
        .map(|name| format!("cb_{}_{name}", weapon.token()))
        .find(|name| present.contains(name))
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

/// Picks the dive roll that ends in the cover crouch. A body without the roll
/// for `dir` rolls forward, and one without any rolls as a dodge does.
pub fn find_cover_roll_clip(
    present: &BTreeSet<String>,
    weapon: Weapon,
    dir: RollDir,
) -> Option<String> {
    [dir, RollDir::Forward]
        .into_iter()
        .filter_map(|d| cover_roll_clip(weapon, d.as_str()))
        .find(|c| present.contains(c))
        .or_else(|| find_dodge_clip(present, weapon, dir))
}

/// Picks the clip that drops a standing body into cover.
pub fn find_cover_enter_clip(present: &BTreeSet<String>, weapon: Weapon) -> Option<String> {
    cover_enter_clip(weapon).filter(|c| present.contains(c))
}

/// Picks the two-handed aiming idle, when the body has it.
pub fn find_aim_clip(present: &BTreeSet<String>, weapon: Weapon) -> Option<&'static str> {
    aim_idle_clip(weapon).filter(|c| present.contains(*c))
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

    fn all_on() -> ActionAnimState {
        let mut state = ActionAnimState::default();
        state.set_rules(sim::Rules::all_extras());
        state
    }

    #[test]
    fn hitstop_pauses_effective_dt_for_35ms_then_resumes() {
        let mut state = all_on();
        state.trigger_hitstop(HITSTOP_DURATION_SECS);
        assert_eq!(state.step_hitstop(0.016), 0.0);
        assert_eq!(state.step_hitstop(0.016), 0.0);
        assert_eq!(state.step_hitstop(0.016), 0.0);
        assert!((state.step_hitstop(0.016) - 0.016).abs() < 1e-6);
    }

    #[test]
    fn hitstop_needs_a_rule_that_causes_one_and_ends_with_the_last() {
        let mut state = ActionAnimState::default();
        state.set_rules(sim::Rules {
            dodge: true,
            ..Default::default()
        });
        state.trigger_hitstop(HITSTOP_DURATION_SECS);
        assert_eq!(state.hitstop_remaining, 0.0);
        for rules in [
            sim::Rules {
                block: true,
                ..Default::default()
            },
            sim::Rules {
                bash: true,
                ..Default::default()
            },
            sim::Rules {
                light_heavy: true,
                ..Default::default()
            },
        ] {
            state.set_rules(rules);
            state.trigger_hitstop(HITSTOP_DURATION_SECS);
            assert!(state.hitstop_remaining > 0.0);
            state.set_rules(sim::Rules::default());
            assert_eq!(state.hitstop_remaining, 0.0);
        }
    }

    #[test]
    fn each_timed_pose_follows_its_own_rule() {
        let present = BTreeSet::new();
        let sets = Sets::from_clips(&present, Weapon::Saber);
        let started = |rules: sim::Rules| -> [bool; 3] {
            let mut dodge = ActionAnimState::default();
            dodge.set_rules(rules);
            let (mut bash, mut heavy) = (dodge.clone(), dodge.clone());
            dodge.start_roll_dodge(&present, Weapon::Saber, RollDir::Back, 0.5);
            bash.start_bash(&present, &sets, Weapon::Saber);
            heavy.start_heavy_release(&present, &sets, Weapon::Saber, true);
            [dodge, bash, heavy].map(|s| s.override_clip.is_some())
        };
        let none = sim::Rules::default();
        assert_eq!(started(none), [false; 3]);
        assert_eq!(
            started(sim::Rules {
                dodge: true,
                ..none
            }),
            [true, false, false]
        );
        assert_eq!(
            started(sim::Rules { bash: true, ..none }),
            [false, true, false]
        );
        assert_eq!(
            started(sim::Rules {
                light_heavy: true,
                ..none
            }),
            [false, false, true]
        );
    }

    #[test]
    fn a_rule_that_turns_off_leaves_no_pose_behind() {
        let present = BTreeSet::new();
        let mut state = all_on();
        state.blocking = true;
        state.heavy_charging = true;
        for _ in 0..30 {
            state.step(0.016);
        }
        assert_eq!((state.guard_weight, state.charge_weight), (1.0, 1.0));
        // Block alone turns off. The wind-up stays.
        state.set_rules(sim::Rules {
            block: false,
            ..sim::Rules::all_extras()
        });
        for _ in 0..30 {
            state.step(0.016);
        }
        assert_eq!((state.guard_weight, state.charge_weight), (0.0, 1.0));

        state.start_roll_dodge(&present, Weapon::Saber, RollDir::Back, 5.0);
        state.step(1.0);
        assert_eq!(state.override_clip.as_ref().unwrap().blend_weight(), 1.0);
        state.set_rules(sim::Rules::default());
        state.step(0.06);
        let fading = state.override_clip.as_ref().unwrap().blend_weight();
        assert!(fading > 0.0 && fading < 1.0);
        for _ in 0..30 {
            state.step(0.016);
        }
        assert!(!state.is_active());
        assert_eq!(state.charge_elapsed, 0.0);
    }

    #[test]
    fn a_cover_roll_needs_no_rule_and_keeps_time_with_the_leap() {
        let present = BTreeSet::from(["cb_dive_roll_rifle_crouch_left_01".to_string()]);
        let mut state = ActionAnimState::default();
        state.start_cover_roll(&present, Weapon::Rifle, RollDir::Left, 0.0, 0.5);
        state.set_rules(sim::Rules::all_extras());
        state.set_rules(sim::Rules::default());
        let ov = state.override_clip.as_ref().unwrap();
        assert_eq!(
            ov.clip.as_deref(),
            Some("cb_dive_roll_rifle_crouch_left_01")
        );
        assert!(ov.cut.is_none());
        // The simulation is still at the start, so the roll waits for it.
        state.step(0.3);
        state.follow_cover_roll(0.0);
        assert_eq!(
            state.override_clip.as_ref().unwrap().elapsed,
            COVER_ROLL_AHEAD_SECS
        );
        // The roll catches up when it is behind.
        state.follow_cover_roll(0.4);
        assert_eq!(state.override_clip.as_ref().unwrap().elapsed, 0.4);
        state.cut_cover();
        state.step(CUT_FADE_SECS);
        assert!(state.override_clip.is_none());
    }

    fn reaction(clip: &str, strength: f32) -> ReactionClip {
        ReactionClip {
            clip: clip.into(),
            time: 0.0,
            contact: DEFLECT_CONTACT_SECS,
            length: 0.93,
            strength,
        }
    }

    fn guarding() -> ActionAnimState {
        let mut state = all_on();
        state.blocking = true;
        for _ in 0..12 {
            state.step(0.016);
        }
        assert_eq!(state.guard_weight, 1.0);
        state
    }

    #[test]
    fn a_deflection_blends_in_over_the_guard_and_ends_with_its_clip() {
        let mut state = guarding();
        state.start_reaction(reaction("a", 1.0));
        assert_eq!(state.reaction.as_ref().unwrap().weight(), 0.0);
        state.step(0.05);
        let half = state.reaction.as_ref().unwrap().weight();
        assert!((half - 0.5).abs() < 1e-3, "{half}");
        state.step(0.3);
        assert_eq!(state.reaction.as_ref().unwrap().weight(), 1.0);
        state.step(0.55);
        assert!(state.reaction.as_ref().unwrap().weight() < 0.5);
        state.step(0.1);
        assert!(state.reaction.is_none());
        assert_eq!(state.guard_weight, 1.0, "the guard stays up");
    }

    #[test]
    fn close_bolts_share_a_deflection_and_later_ones_blend_into_the_next() {
        let mut state = guarding();
        assert!(!state.reaction_covers(DEFLECT_CONTACT_SECS));
        state.start_reaction(reaction("a", 1.0));
        // The bolt itself lands a quarter of a second later, and another one that
        // is announced until then is covered too.
        state.step(0.2);
        assert!(state.reaction_covers(DEFLECT_CONTACT_SECS));
        assert!(state.reaction_covers(0.0));
        state.step(0.15);
        assert!(!state.reaction_covers(DEFLECT_CONTACT_SECS));
        assert!(state.reaction_covers(0.0));
        // The next clip starts at no weight over the whole of the one before, so
        // the pose does not jump.
        state.start_reaction(reaction("b", 1.0));
        let d = state.reaction.clone().unwrap();
        assert_eq!((d.now.clip.as_str(), d.weight()), ("b", 0.0));
        let (before, weight) = d.before.unwrap();
        assert_eq!((before.clip.as_str(), weight), ("a", 1.0));
        assert!((before.time - 0.35).abs() < 1e-3);
        // A third one waits until the blend is over.
        state.step(0.05);
        assert!(state.reaction_covers(DEFLECT_CONTACT_SECS));
        state.step(0.06);
        assert!(state.reaction.as_ref().unwrap().before.is_none());
    }

    #[test]
    fn a_block_and_a_deflection_share_and_a_weak_one_hands_over_without_a_jump() {
        // A block from the side shows at part of its strength.
        let mut state = guarding();
        state.start_reaction(ReactionClip {
            contact: BLOCK_CONTACT_SECS,
            length: 1.07,
            ..reaction("block", SIDE_BLOCK_STRENGTH)
        });
        state.step(0.2);
        let weight = state.reaction.as_ref().unwrap().weight();
        assert!((weight - SIDE_BLOCK_STRENGTH).abs() < 1e-3);
        // The weapons meet 0.1 s from now. A bolt that a script announces 0.25 s
        // ahead fits that movement, and so does its landing.
        assert!(state.reaction_covers(DEFLECT_CONTACT_SECS));
        state.step(DEFLECT_CONTACT_SECS);
        assert!(state.reaction_covers(0.0));
        assert!(!state.reaction_covers(DEFLECT_CONTACT_SECS));
        state.start_reaction(reaction("deflect", 1.0));
        let d = state.reaction.as_ref().unwrap();
        assert_eq!(d.weight(), 0.0);
        assert!((d.before.as_ref().unwrap().1 - SIDE_BLOCK_STRENGTH).abs() < 1e-3);
    }

    #[test]
    fn a_deflection_goes_down_with_the_guard() {
        // The button goes up, the guard breaks or the body is stunned.
        let mut state = guarding();
        state.start_reaction(reaction("a", 1.0));
        state.step(0.2);
        state.blocking = false;
        state.step(0.05);
        assert!(state.reaction.is_some() && state.guard_weight < 1.0);
        for _ in 0..4 {
            state.step(0.05);
        }
        assert!(state.reaction.is_none() && !state.is_active());
        // A bash takes the guard's place.
        let present = BTreeSet::new();
        let mut state = guarding();
        state.start_reaction(reaction("a", 1.0));
        state.start_bash(
            &present,
            &Sets::from_clips(&present, Weapon::Saber),
            Weapon::Saber,
        );
        assert!(!state.guards());
        for _ in 0..5 {
            state.step(0.03);
        }
        assert!(state.reaction.is_none());
    }

    #[test]
    fn each_weapon_loads_its_own_reactions() {
        let present: BTreeSet<String> = [
            "cb_2saber_deflect_east_right",
            "cb_2saber_parry_high_right_1",
            "cb_pole_deflect_high_right_1",
            "cb_saber_attack_right_1",
            "cb_saber_block_high_right_1",
            "cb_saber_deflect_high_right_1",
            "cb_saber_parry_high_right_1",
        ]
        .map(str::to_string)
        .into();
        let count = |weapon| reaction_clips(&present, weapon).count();
        assert_eq!(count(Weapon::Saber), 3);
        assert_eq!(count(Weapon::DualSaber), 2);
        assert_eq!(count(Weapon::Staff), 1);
        assert_eq!(count(Weapon::Rifle), 0);
    }

    #[test]
    fn bare_hands_block_and_parry_with_different_clips() {
        let present: BTreeSet<String> = [
            "cb_unarmed_parry_east_right",
            "cb_unarmed_parry_high_right_1",
            "cb_unarmed_parry_north_right_1",
        ]
        .map(str::to_string)
        .into();
        let find = |action, side| find_block_clip(&present, Weapon::Unarmed, action, side);
        let clip = |name: &str| Some(format!("cb_unarmed_{name}"));
        assert_eq!(find("Parry", "N"), clip("parry_high_right_1"));
        assert_eq!(find("Block", "N"), clip("parry_north_right_1"));
        assert_eq!(find("Block", "E"), clip("parry_east_right"));
        assert_eq!(find("Block", "W"), None);
    }

    #[test]
    fn cutting_cover_leaves_a_dodge_alone() {
        let mut state = all_on();
        state.start_roll_dodge(&BTreeSet::new(), Weapon::Pistol, RollDir::Back, 0.5);
        state.cut_cover();
        assert!(state.override_clip.as_ref().unwrap().cut.is_none());
    }

    #[test]
    fn a_cover_roll_falls_back_to_what_the_body_has() {
        let clips =
            |names: &[&str]| -> BTreeSet<String> { names.iter().map(|n| n.to_string()).collect() };
        let some = clips(&[
            "cb_dive_roll_2pistol_crouch_forward_01",
            "cb_dive_roll_bfg_stand_forward_01",
        ]);
        assert_eq!(
            find_cover_roll_clip(&some, Weapon::DualPistol, RollDir::Back).as_deref(),
            Some("cb_dive_roll_2pistol_crouch_forward_01")
        );
        assert_eq!(
            find_cover_roll_clip(&some, Weapon::Cannon, RollDir::Forward).as_deref(),
            Some("cb_dive_roll_bfg_stand_forward_01")
        );
        let none = BTreeSet::new();
        assert_eq!(
            find_cover_roll_clip(&none, Weapon::Rifle, RollDir::Left),
            None
        );
        assert_eq!(find_cover_enter_clip(&none, Weapon::Rifle), None);
        assert_eq!(find_aim_clip(&none, Weapon::Rifle), None);
    }

    #[test]
    fn aiming_raises_the_gun_and_lowers_it_again() {
        let mut state = ActionAnimState::default();
        state.aiming = true;
        for _ in 0..30 {
            state.step(0.016);
        }
        assert_eq!(state.aim_weight, 1.0);
        assert!(state.is_active());
        state.aiming = false;
        for _ in 0..30 {
            state.step(0.016);
        }
        assert!(!state.is_active());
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
