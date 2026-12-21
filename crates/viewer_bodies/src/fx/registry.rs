use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;
use play::{AbilityId, EntityId};

/// Active area wind velocity in metres per second applied to particles with
/// `.WindMultiplier != 0.0`.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct FxAreaWind(pub Vec3);

pub(super) static CAST_COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// Pending stop requests for active channeled FX (on `CastBroken` or `Died`).
#[derive(Resource, Default)]
pub struct FxStops(pub Vec<(EntityId, Option<AbilityId>)>);

/// Pending releases of an ability's lasting looks for `(caster, target, ability)`
/// when range changes or the ward aura comes off.
#[derive(Resource, Default)]
pub struct FxLookStops(pub Vec<(EntityId, EntityId, AbilityId)>);

/// Active camera shake instances driven by the `0xd000f534bd0c832d` algorithm
/// (continuous 3D random-jitter decay and frequency-stepped 2D target lerp).
#[derive(Resource, Default)]
pub struct FxCameraShake {
    pub active: Vec<ActiveShake>,
    pub last_offset: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct ActiveShake {
    pub age: f32,
    pub duration: f32,
    /// Authored amplitude in HeroEngine 10 m units (`0.005` = `5 cm`).
    pub magnitude: f32,
    /// Current decaying magnitude in HeroEngine 10 m units.
    pub current_mag: f32,
    /// Linear magnitude decay rate (`magnitude / duration`).
    pub decay_rate: f32,
    /// Frequency in Hz (`0.0` = continuous 3D random-jitter decay mode;
    /// `> 0.0` = frequency-stepped 2D target-lerp mode).
    pub frequency: f32,
    /// Elapsed time within the current frequency step.
    pub step_elapsed: f32,
    /// Previous and current interpolated offset targets in metres.
    pub prev_target: Vec3,
    pub cur_target: Vec3,
    pub current_offset: Vec3,
    /// Actor scope (`2 = Global`, `3 = Caster`, `4 = Target`).
    pub actor: u8,
    /// Deterministic LCG state for per-frame random jitter draws.
    pub rng_state: u32,
}

impl ActiveShake {
    pub fn new(magnitude: f32, duration: f32, frequency: f32, actor: u8, seed: u32) -> Self {
        let dur = duration.clamp(0.05, 5.0);
        // HeroEngine `Magnitude` is in 10 m units (`0.005` = 5 cm); clamp
        // runaway values so camera offsets stay readable (`<= 0.5 m`).
        let mag = magnitude.clamp(0.0005, 0.05);
        Self {
            age: 0.0,
            duration: dur,
            magnitude: mag,
            current_mag: mag,
            decay_rate: mag / dur,
            frequency: frequency.max(0.0),
            step_elapsed: 0.0,
            prev_target: Vec3::ZERO,
            cur_target: Vec3::ZERO,
            current_offset: Vec3::ZERO,
            actor,
            rng_state: seed.wrapping_mul(1664525).wrapping_add(1013904223),
        }
    }

    #[inline]
    fn next_rand_unit(&mut self) -> f32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(0x0003_43fd)
            .wrapping_add(0x0026_9ec3);
        let bits = (self.rng_state >> 16) & 0x7fff;
        (bits as f32) / 32767.0
    }
}

/// Steps one [`ActiveShake`] instance by `dt` seconds using the exact
/// `0xd000f534bd0c832d` continuous 3D decay or frequency-stepped 2D mode.
pub fn step_shake_instance(s: &mut ActiveShake, dt: f32) -> Vec3 {
    const HE_TO_METRES: f32 = 10.0;
    s.age += dt;
    s.current_mag = (s.current_mag - s.decay_rate * dt).max(0.0);
    let amp_m = s.current_mag * HE_TO_METRES;
    if s.frequency <= 0.001 {
        // Continuous 3D decay mode: draw three centered random floats scaled by
        // decaying magnitude and linearly interpolate active offset toward it.
        let jitter = Vec3::new(
            (s.next_rand_unit() - 0.5) * amp_m,
            (s.next_rand_unit() - 0.5) * amp_m,
            (s.next_rand_unit() - 0.5) * amp_m,
        );
        let t = (dt * 24.0).clamp(0.0, 1.0);
        s.current_offset = s.current_offset.lerp(jitter, t);
    } else {
        // Frequency-stepped 2D shake mode: draw a new 2D target every `1 / freq`
        // seconds, lerp over `step_elapsed / period`, and ease to zero at the end.
        let period = (1.0 / s.frequency).max(0.005);
        s.step_elapsed += dt;
        if s.step_elapsed >= period || s.cur_target == Vec3::ZERO {
            s.step_elapsed %= period;
            s.prev_target = s.cur_target;
            if s.age + period >= s.duration {
                s.cur_target = Vec3::ZERO;
            } else {
                s.cur_target = Vec3::new(
                    (s.next_rand_unit() - 0.5) * amp_m,
                    (s.next_rand_unit() - 0.5) * amp_m,
                    0.0,
                );
            }
        }
        let frac = (s.step_elapsed / period).clamp(0.0, 1.0);
        s.current_offset = s.prev_target.lerp(s.cur_target, frac);
    }
    s.current_offset
}

/// 3D-attenuated sound cues emitted by `_fx3DSoundList`, `_fxSoundList`,
/// `PlaySound`, `PlayGrunt`, and `PlayBark`.
#[derive(Resource, Default)]
pub struct FxSoundQueue(pub Vec<AttenuatedSoundEvent>);

#[derive(Debug, Clone)]
pub struct AttenuatedSoundEvent {
    pub start_event: String,
    pub stop_event: String,
    pub gain: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub is_3d: bool,
    pub world_pos: Option<Vec3>,
    pub source_entity: Option<EntityId>,
    pub min_distance: f32,
    pub max_distance: f32,
    pub cutoff_distance: f32,
    pub volume_outside_cones: f32,
    pub delay: f32,
    pub always_play: bool,
}

impl AttenuatedSoundEvent {
    pub fn stop_only(stop_event: String, fade_out: f32) -> Self {
        Self::stop_only_for(stop_event, fade_out, None)
    }

    pub fn stop_only_for(
        stop_event: String,
        fade_out: f32,
        source_entity: Option<EntityId>,
    ) -> Self {
        Self {
            start_event: String::new(),
            stop_event,
            gain: 0.0,
            fade_in: 0.0,
            fade_out,
            is_3d: false,
            world_pos: None,
            source_entity,
            min_distance: 0.0,
            max_distance: 0.0,
            cutoff_distance: 0.0,
            volume_outside_cones: 1.0,
            delay: 0.0,
            always_play: false,
        }
    }
}

/// Applies active `epp::CAMERA_SHAKE` impulses on the active 3D camera.
pub fn apply_camera_shake(
    time: Res<Time>,
    mut shake: ResMut<FxCameraShake>,
    mut cams: Query<(&mut Transform, Has<viewer::MainCamera>), With<Camera3d>>,
) {
    let dt = time.delta_secs().min(0.05);
    let prev = shake.last_offset;
    let mut offset = Vec3::ZERO;
    shake.active.retain_mut(|s| {
        let delta = step_shake_instance(s, dt);
        offset += delta;
        s.age < s.duration
    });
    // The player's view; with portrait cameras about there is more than one.
    if let Some(mut cam_tf) = super::view_camera(cams.iter_mut()) {
        cam_tf.translation += offset - prev;
    }
    shake.last_offset = offset;
}

/// Pending visual-effect triggers queued from simulation events.
#[derive(Resource, Default)]
pub struct FxCues(pub Vec<FxCue>);

/// A single visual-effect cue from an ability use or hit.
#[derive(Clone, Copy)]
pub struct FxCue {
    pub caster: EntityId,
    pub target: Option<EntityId>,
    pub ability: AbilityId,
    pub on_hit: bool,
    pub ground_pos: Option<Vec3>,
    /// The combat result a hit cue shows, by the client's own numbers
    /// (`effResult`: 1 hit, 3 resisted, 31 parried, 32 critical hit and so
    /// on), or `None` for a use cue.
    pub result: Option<i64>,
    /// Which part of a hit the cue carries. A use cue carries
    /// [`HitPart::Whole`].
    pub part: HitPart,
}

/// The two parts of a hit cue. A hit carried by a projectile gives its
/// result to the scripts of its use at once, and starts its own hit scripts
/// only when the projectile lands (see [`crate::held_hits`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HitPart {
    /// The result and the hit scripts together.
    #[default]
    Whole,
    /// Only the result, for the scripts of the use.
    Result,
    /// Only the hit scripts.
    Effects,
    /// Only range-gated look scripts for an active aura range change.
    Looks,
}

static ABILITY_SCRIPTS: std::sync::Mutex<
    Option<HashMap<AbilityId, Vec<Arc<swtor_world::appearance_script::ScriptPlan>>>>,
> = std::sync::Mutex::new(None);

/// Records the appearance scripts an ability plays. An ability with scripts
/// plays its effects through the script runner, not through its use and hit
/// lists.
pub fn set_ability_scripts(id: AbilityId, plans: Vec<swtor_world::appearance_script::ScriptPlan>) {
    let plans: Vec<Arc<swtor_world::appearance_script::ScriptPlan>> =
        plans.into_iter().map(Arc::new).collect();
    if !plans.is_empty() {
        super::materials::enqueue_prewarm_plans(&plans);
    }
    let mut guard = ABILITY_SCRIPTS.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    if plans.is_empty() {
        map.remove(&id);
    } else {
        map.insert(id, plans);
    }
}

pub(super) fn ability_scripts(
    id: AbilityId,
) -> Vec<Arc<swtor_world::appearance_script::ScriptPlan>> {
    ABILITY_SCRIPTS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&id))
        .cloned()
        .unwrap_or_default()
}

/// Whether a use of `id` launches a projectile from its own appearance
/// scripts: a `PlayProjectile` step with a speed or a constant flight time.
pub fn ability_launches_projectile(id: AbilityId) -> bool {
    ability_scripts(id).iter().any(|p| {
        p.start == swtor_world::appearance_script::Start::Use
            && p.script
                .effects
                .iter()
                .any(|e| e.projectile_speed.is_some() || e.projectile_constant_time.is_some())
    })
}

/// Animation notes the bodies reached this frame, by body.
static BODY_NOTES: std::sync::Mutex<Vec<(EntityId, u32)>> = std::sync::Mutex::new(Vec::new());

/// The body `who` reached these animation notes this frame.
pub fn push_body_notes(who: EntityId, notes: &[u32]) {
    if notes.is_empty() {
        return;
    }
    let mut q = BODY_NOTES.lock().unwrap();
    // A bound, in case the script runner is not running.
    if q.len() > 4096 {
        q.clear();
    }
    q.extend(notes.iter().map(|&n| (who, n)));
}

pub(super) fn take_body_notes() -> Vec<(EntityId, u32)> {
    std::mem::take(&mut *BODY_NOTES.lock().unwrap())
}

/// Extracted `PlayProjectile` metadata for an ability script.
#[derive(Debug, Clone, Default)]
pub struct AbilityProjectileMeta {
    pub name: Option<String>,
    pub speed_m: Option<f32>,
    pub hue: Option<String>,
}

/// Returns projectile metadata (`projectile_name`, `projectile_speed * 10.0`,
/// and explicit hue override) from an ability's registered scripts, if any.
pub fn ability_projectile_meta(id: AbilityId) -> Option<AbilityProjectileMeta> {
    let guard = ABILITY_SCRIPTS.lock().unwrap();
    let plans = guard.as_ref()?.get(&id)?;
    for plan in plans {
        for cmd in &plan.script.effects {
            if cmd.projectile_speed.is_some() || cmd.projectile_name.is_some() {
                let hue = cmd
                    .params
                    .iter()
                    .find(|(k, _)| {
                        k.eq_ignore_ascii_case("fxHueOverride")
                            || k.eq_ignore_ascii_case("dynFxHueOverride")
                            || k.eq_ignore_ascii_case("fxHueColor")
                            || k.eq_ignore_ascii_case("HueColor")
                            || k.eq_ignore_ascii_case("WEAPONCOLOR")
                    })
                    .map(|(_, v)| v.trim().to_string())
                    .filter(|v| !v.is_empty() && !v.starts_with('$') && !v.starts_with('@'));
                return Some(AbilityProjectileMeta {
                    name: cmd.projectile_name.clone(),
                    speed_m: cmd
                        .projectile_speed
                        .map(|s| s * swtor_world::fx::FX_TO_METRES),
                    hue,
                });
            }
        }
    }
    None
}
