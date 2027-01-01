//! The character animation driver: which clips a body plays, frame by frame.
//!
//! The driver holds no clip data. It works with clip names and lengths, and
//! the viewer samples the clips it names. That keeps the whole state
//! machine testable without a window or an install.
//!
//! A body's pose is made of three parts:
//!
//! - The **stance** picks the clip set the legs move with: the plain set,
//!   a weapon's ready set, or a weapon's combat set
//!   ([`swtor_world::clipset::Stance`]). The viewer blends that set's idle, walk,
//!   run and back clips by direction and speed, as it already does.
//! - The **full-body layer** replaces the movement while it plays. Jumps,
//!   falls and landings, deaths, knockdowns and get-ups, and full-body
//!   abilities play here.
//! - The **upper-body layer** plays over the legs. Abilities that are not
//!   full body, drawing and sheathing on the move, and hit reactions play
//!   here.
//!
//! Each layer fades in and out over the times the action table gives, or
//! the table's defaults (0.2 s in, 0.4 s out). A dead body plays its death
//! clip once and then holds the death pose until it is revived.

pub use physics::ragdoll;
use swtor_world::clipset::{ClipSet, Role, Stance, Weapon};

/// Seconds a layer takes to fade in when nothing names a time.
pub const DEFAULT_BLEND_IN: f32 = 0.2;
/// Seconds a layer takes to fade out when nothing names a time.
pub const DEFAULT_BLEND_OUT: f32 = 0.4;
/// Falling faster than this (metres a second) makes a hard landing.
pub const HARD_LANDING_SPEED: f32 = 15.0;
/// How long a body stays in the combat stance after its last fight event,
/// in seconds, before it puts its weapon away.
pub const COMBAT_LINGER: f32 = 6.0;
/// How long a body must be in the air without having jumped before it plays
/// its fall, in seconds. A step down, or the capsule settling as an area
/// loads, plays nothing.
pub const FALL_GRACE: f32 = 0.2;
/// How long a new body ignores the ground, in seconds. The capsule settles
/// onto the floor while an area loads, and that drop is not a fall.
pub const SETTLE: f32 = 1.0;
/// The turn rate (radians a second) above which a standing body plays a
/// turn-in-place clip.
pub const TURN_IN_PLACE_RATE: f32 = 1.5;

/// What the body is doing this frame, from the movement code.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    /// Whether the body is moving along the ground under its own power.
    pub moving: bool,
    /// Whether it moves at a run (the sprint toggle) rather than a walk.
    pub running: bool,
    /// Whether its feet are on the ground.
    pub grounded: bool,
    /// Upward speed in metres a second (negative when falling).
    pub vertical_speed: f32,
    /// How fast the body turns, in radians a second, positive to the left.
    pub turn_rate: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Motion {
            moving: false,
            running: false,
            grounded: true,
            vertical_speed: 0.0,
            turn_rate: 0.0,
        }
    }
}

/// A clip to play on a layer, with the action table's flags.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionClip {
    pub clip: String,
    /// Its length in seconds.
    pub length: f32,
    pub full_body: bool,
    /// The body cannot move while it plays.
    pub locked: bool,
    /// It loops until replaced (a channel, or a cast's loop).
    pub looped: bool,
    pub blend_in: Option<f32>,
    pub blend_out: Option<f32>,
    /// Clips that play after this one on the same layer without a fade,
    /// with their lengths: the loop and end parts of an ability whose
    /// animation comes in parts, such as a saber throw.
    pub then: Vec<(String, f32)>,
    /// Where in the clip it starts, in seconds. A defence that starts late
    /// skips its opening so its moment of contact still meets the blow.
    pub start: f32,
}

impl ActionClip {
    /// A one-shot clip with the table's default flags.
    pub fn once(clip: &str, length: f32) -> Self {
        ActionClip {
            clip: clip.to_string(),
            length,
            full_body: false,
            locked: false,
            looped: false,
            blend_in: None,
            blend_out: None,
            then: Vec::new(),
            start: 0.0,
        }
    }
}

/// Something the fight asks the body to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Play an ability's clip.
    Action(ActionClip),
    /// Play an object use's clip (a placeable's interact ability): on the
    /// whole body, without entering the combat stance.
    Use(ActionClip),
    /// Stop a looping action (a cast or a channel ends).
    StopAction,
    /// The body died. `on_back` picks which death pose it ends in.
    Die { on_back: bool, clip: Option<String> },
    /// The body was knocked down.
    KnockDown { on_back: bool },
    /// The body comes back to life, standing.
    Revive,
    /// The body enters a fight, so it takes its weapon out.
    EnterCombat,
    /// The body puts its weapon away now.
    LeaveCombat,
    /// The player's own draw or put-away (SWTOR's Z): a weapon drawn this
    /// way stays out after a fight's calm until it is put away.
    ToggleWeapon,
    /// The body defends against a blow by playing `clip` after `after`
    /// seconds. The caller picks `after` so that the defence's own moment of
    /// contact meets the attacker's blow. Like a hit reaction, a defence
    /// never cuts off the body's own ability, and a knockdown, a death or a
    /// revival drops a defence that has not started yet.
    Defend { clip: ActionClip, after: f32 },
    /// The body is stunned or incapacitated for `duration` seconds, playing
    /// `start`, looping `loop_clip`, and finishing with `end`.
    Stun {
        start: String,
        loop_clip: String,
        end: String,
        duration: f32,
    },
    /// Ends an active stun or incapacitation early, playing its `end` clip.
    EndStun,
    /// The body is staggered or interrupted.
    Stagger,
    /// The body enters or leaves cover.
    SetCover(bool),
    /// The body enters or leaves stealth.
    SetStealth(bool),
}

/// One clip a layer plays this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub clip: String,
    /// Seconds into the clip.
    pub time: f32,
    pub looped: bool,
    /// The layer's weight, 0 to 1, after its fades.
    pub weight: f32,
}

/// Runtime combat parameters fed into `.mph` blend trees and combat IK.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CombatParameters {
    /// Normalized locomotion speed (`0.0` idle, `0.5` walk, `1.0` run, `>1.0` sprint).
    pub move_speed: f32,
    /// Lateral strafe factor in `[-1.0, 1.0]` (positive left).
    pub strafe: f32,
    /// Bearing to the active combat target in degrees (`-180..180`, positive left).
    pub target_bearing_deg: f32,
    /// Vertical pitch to the active combat target in degrees (`-45..45`, positive up).
    pub target_pitch_deg: f32,
    /// The pitch a gun is aimed at by hand, in degrees, positive up. It goes
    /// before the target's pitch, and needs no target.
    pub aim_pitch_deg: Option<f32>,
    /// Whether the actor currently has an active combat target.
    pub has_target: bool,
    /// Whether the actor is in a combat stance.
    pub in_combat: bool,
    /// Whether the actor is in cover.
    pub in_cover: bool,
    /// Whether the actor is stealthed.
    pub stealthed: bool,
    /// Whether the actor is stunned or incapacitated.
    pub stunned: bool,
    /// Direction of the last incoming hit in degrees (`-180..180`).
    pub impact_direction: f32,
    /// Active additive hit-flinch weight in `[0.0, 1.0]`.
    pub hit_flinch_weight: f32,
    /// Ground terrain pitch beneath the actor (radians, positive uphill).
    pub ground_slope_pitch: f32,
    /// Ground terrain roll beneath the actor (radians).
    pub ground_slope_roll: f32,
    /// Desired vertical ground offset for the left foot (metres).
    pub left_foot_offset_y: f32,
    /// Desired vertical ground offset for the right foot (metres).
    pub right_foot_offset_y: f32,
}

impl CombatParameters {
    /// Looks up a standard `.mph` control parameter by name.
    pub fn lookup(&self, cp: &str) -> Option<f32> {
        if cp.eq_ignore_ascii_case("MoveSpeed")
            || cp.eq_ignore_ascii_case("Speed")
            || cp.eq_ignore_ascii_case("LocomotionSpeed")
            || cp.eq_ignore_ascii_case("PlaybackSpeed")
        {
            return Some(self.move_speed);
        }
        if cp.eq_ignore_ascii_case("Strafe") {
            return Some(self.strafe);
        }
        if cp.eq_ignore_ascii_case("AimYaw") {
            return Some(self.target_bearing_deg);
        }
        if cp.eq_ignore_ascii_case("AimPitch") {
            return Some(self.target_pitch_deg);
        }
        if cp.eq_ignore_ascii_case("ImpactDirection") {
            return Some(self.impact_direction);
        }
        if cp.eq_ignore_ascii_case("HitFlinch") || cp.eq_ignore_ascii_case("AdditiveWeight") {
            return Some(self.hit_flinch_weight);
        }
        if cp.eq_ignore_ascii_case("InCombat") {
            return Some(if self.in_combat { 1.0 } else { 0.0 });
        }
        if cp.eq_ignore_ascii_case("InCover") {
            return Some(if self.in_cover { 1.0 } else { 0.0 });
        }
        if cp.eq_ignore_ascii_case("Stealth") {
            return Some(if self.stealthed { 1.0 } else { 0.0 });
        }
        if cp.eq_ignore_ascii_case("Stunned") {
            return Some(if self.stunned { 1.0 } else { 0.0 });
        }
        if cp.eq_ignore_ascii_case("input_EnemyQuadrant") {
            let b = self.target_bearing_deg;
            let q = if b.abs() < 45.0 {
                1.0 // N
            } else if b.abs() <= 135.0 {
                if b <= 0.0 { 2.0 } else { 4.0 } // E or W
            } else {
                3.0 // S
            };
            return Some(q);
        }
        None
    }
}

/// Procedural combat facial expression category driven outside dialogue scenes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CombatExpression {
    #[default]
    Neutral,
    Focused,
    Effort,
    Pain,
    Snarl,
}

/// Active combat facial expression and blend weight (`0.0..1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CombatFacialState {
    pub expression: CombatExpression,
    pub intensity: f32,
}

/// Per-frame combat IK targets computed by [`Driver::step`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CombatIkPose {
    /// Ranged torso aim-pitch angle in radians (negative pitches upward in Y-up).
    pub aim_pitch: f32,
    /// Combat target head/eye tracking yaw in radians.
    pub head_look_yaw: f32,
    /// Combat target head/eye tracking pitch in radians.
    pub head_look_pitch: f32,
    /// Left foot vertical grounding offset in metres.
    pub left_foot_y: f32,
    /// Right foot vertical grounding offset in metres.
    pub right_foot_y: f32,
    /// Ground slope pitch in radians for ankle alignment.
    pub foot_slope_pitch: f32,
    /// Ground slope roll in radians for ankle alignment.
    pub foot_slope_roll: f32,
}

/// Active defeat ragdoll state returned inside [`Pose`] while a body is dead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RagdollPose {
    /// Seconds elapsed since defeat began.
    pub elapsed: f32,
    /// Current muscle hold and joint tone schedule driving the ragdoll toward
    /// the death animation before going fully limp.
    pub muscles: ragdoll::Muscles,
    /// Fatal-strike impulse vector (body-local `[x, y, z]` in N·s, Bevy Y-up).
    pub impulse: [f32; 3],
    /// Whether the fatal blow knocks the body backward (`true`) or forward (`false`).
    pub on_back: bool,
}

/// What the viewer draws this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Pose {
    /// The clip set the legs move with.
    pub stance: Stance,
    /// The body plays a turn-in-place clip instead of the idle.
    pub turn: Option<Play>,
    /// The outgoing full-body clip held beneath `full` while `full` blends in,
    /// so clip-to-clip transitions crossfade directly instead of dipping to
    /// the ground locomotion pose.
    pub full_prev: Option<Play>,
    /// Replaces the movement while its weight is above zero.
    pub full: Option<Play>,
    /// The outgoing upper-body clip held beneath `upper` while `upper` blends
    /// in, so back-to-back upper-body shots crossfade directly instead of
    /// dipping back toward the locomotion pose.
    pub upper_prev: Option<Play>,
    /// Plays over the legs.
    pub upper: Option<Play>,
    /// The body may not move this frame.
    pub locked: bool,
    /// Active defeat ragdoll state when the body is dead.
    pub ragdoll: Option<RagdollPose>,
    /// Combat IK targets (foot grounding, combat head look-at, ranged aim-pitch).
    pub ik: CombatIkPose,
    /// Combat facial expression overlay (pain, snarl, effort, focused).
    pub facial: CombatFacialState,
    /// Parameterized locomotion blend speed multiplier (`0.5..2.0`).
    pub blend_speed: f32,
}

/// One layer's clip as it plays and fades.
#[derive(Debug, Clone, PartialEq)]
struct Layer {
    clip: String,
    length: f32,
    time: f32,
    looped: bool,
    locked: bool,
    blend_in: f32,
    blend_out: f32,
    /// Set when the layer starts its fade out; seconds into the fade.
    leaving: Option<f32>,
    /// A clip that holds its last frame instead of ending (a death pose).
    holds: bool,
    /// Clips that follow this one on the same layer without a fade (a
    /// get-up after a knockdown, or an ability's loop and end parts), with
    /// their lengths, in the order they play.
    then: std::collections::VecDeque<(String, f32)>,
    /// Whether a defence may cut it off: a hit reaction, a defence or the
    /// weapon's draw. The body's own abilities may not be cut off.
    yields: bool,
}

impl Layer {
    fn new(a: &ActionClip) -> Self {
        let short_upper = !a.full_body && !a.looped && a.length <= 0.75;
        let default_in = if short_upper { 0.08 } else { DEFAULT_BLEND_IN };
        let default_out = if short_upper { 0.15 } else { DEFAULT_BLEND_OUT };
        Layer {
            clip: a.clip.clone(),
            length: a.length.max(0.001),
            time: a.start.clamp(0.0, a.length.max(0.001)),
            looped: a.looped,
            locked: a.locked,
            blend_in: a.blend_in.unwrap_or(default_in),
            blend_out: a.blend_out.unwrap_or(default_out),
            leaving: None,
            holds: false,
            then: a.then.iter().cloned().collect(),
            yields: false,
        }
    }

    fn holding(clip: &str, length: f32) -> Self {
        let mut l = Layer::new(&ActionClip::once(clip, length));
        l.holds = true;
        l
    }

    fn fade_out(&self) -> f32 {
        match self.leaving {
            None => 1.0,
            Some(t) if self.blend_out <= 0.0 => {
                if t > 0.0 {
                    0.0
                } else {
                    1.0
                }
            }
            Some(t) => (1.0 - t / self.blend_out).max(0.0),
        }
    }

    fn weight(&self) -> f32 {
        let fade_in = if self.blend_in <= 0.0 {
            1.0
        } else {
            (self.time / self.blend_in).min(1.0)
        };
        smoothstep(fade_in.min(self.fade_out()))
    }

    /// Moves the layer on by `dt`. Returns false once it has faded out.
    fn step(&mut self, dt: f32) -> bool {
        self.time += dt;
        if self.time >= self.length
            && let Some((clip, length)) = self.then.pop_front()
        {
            self.time -= self.length;
            self.clip = clip;
            self.length = length.max(0.001);
            // The fade in has already happened on the first clip.
            self.blend_in = 0.0;
        }
        if let Some(t) = self.leaving.as_mut() {
            *t += dt;
            return *t < self.blend_out;
        }
        let ending = self.time >= self.length - self.blend_out.min(self.length);
        if !self.looped && !self.holds && self.then.is_empty() && ending {
            self.leaving = Some(0.0);
        }
        true
    }

    fn play(&self) -> Play {
        let time = if self.looped {
            self.time.rem_euclid(self.length)
        } else {
            self.time.min(self.length)
        };
        Play {
            clip: self.clip.clone(),
            time,
            looped: self.looped,
            weight: self.weight(),
        }
    }

    fn leave(&mut self) {
        if self.leaving.is_none() {
            self.leaving = Some(0.0);
        }
    }
}

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Where the body is in a jump.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Air {
    Grounded,
    /// Off the ground, with the fastest fall seen so far, the seconds spent
    /// off it, and whether a jump or fall clip has started.
    Airborne {
        fastest_fall: f32,
        time: f32,
        shown: bool,
    },
}

/// Clip lengths, by name. The viewer answers from the clips it loaded.
pub trait Lengths {
    fn length(&self, clip: &str) -> Option<f32>;
}

impl<F: Fn(&str) -> Option<f32>> Lengths for F {
    fn length(&self, clip: &str) -> Option<f32> {
        self(clip)
    }
}

/// One body's clip sets, one per stance it can take.
#[derive(Debug, Clone, Default)]
pub struct Sets {
    pub normal: ClipSet,
    pub ready: ClipSet,
    pub combat: ClipSet,
    pub deaths: Vec<String>,
    pub death_pose_back: Option<String>,
    pub death_pose_front: Option<String>,
    /// Whether the clips follow the creature and droid naming (see
    /// [`swtor_world::clipset::is_creature`]).
    pub creature: bool,
}

impl Sets {
    /// The sets for `weapon`, from one body type's clip names.
    pub fn from_clips(clips: &std::collections::BTreeSet<String>, weapon: Weapon) -> Self {
        use swtor_world::clipset::{clip_set, death_pose, deaths};
        Sets {
            normal: clip_set(clips, Stance::Normal),
            ready: clip_set(clips, Stance::Ready(weapon)),
            combat: clip_set(clips, Stance::Combat(weapon)),
            deaths: deaths(clips),
            death_pose_back: death_pose(clips, true),
            death_pose_front: death_pose(clips, false),
            creature: swtor_world::clipset::is_creature(clips),
        }
    }

    fn of(&self, stance: Stance) -> &ClipSet {
        match stance {
            Stance::Normal => &self.normal,
            Stance::Ready(_) => &self.ready,
            Stance::Combat(_) => &self.combat,
        }
    }

    /// The clip for `role` in `stance`, falling back to the plain set.
    pub fn clip(&self, stance: Stance, role: Role) -> Option<&str> {
        self.of(stance).get(role).or_else(|| self.normal.get(role))
    }
}

/// An outgoing layer clip kept beneath its replacement while the new clip
/// blends in.
#[derive(Debug, Clone, PartialEq)]
struct OutgoingLayer {
    layer: Layer,
    /// Weight of the outgoing clip at the moment it was replaced.
    weight: f32,
}

/// Active defeat ragdoll state tracked inside [`Driver`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct RagdollDefeat {
    elapsed: f32,
    impulse: [f32; 3],
    on_back: bool,
}

/// One body's animation state.
#[derive(Debug, Clone)]
pub struct Driver {
    pub weapon: Weapon,
    stance: Stance,
    air: Air,
    full: Option<Layer>,
    full_prev: Option<OutgoingLayer>,
    upper: Option<Layer>,
    upper_prev: Option<OutgoingLayer>,
    turn: Option<Layer>,
    dead: bool,
    /// Active ragdoll simulation state while defeated.
    ragdoll: Option<RagdollDefeat>,
    /// Optional impulse queued before the next [`Request::Die`].
    pending_fatal_impulse: Option<[f32; 3]>,
    /// Seconds since the last fight event, while in combat.
    calm: f32,
    /// A seed for picking among death clips, so each body need not die the
    /// same way.
    seed: u32,
    /// Seconds since the driver started.
    age: f32,
    /// A defence waiting to start, with the seconds it still waits.
    defence: Option<(f32, ActionClip)>,
    /// Each defence that came due since the caller last took this list:
    /// its clip, and whether it started (`false` when the body was busy with
    /// its own ability and let it go).
    pub defences: Vec<(String, bool)>,
    /// Remaining duration of an active stun loop and its exit clip, if stunned.
    stun: Option<(f32, String)>,
    /// Whether the body is currently taking cover.
    in_cover: bool,
    /// Whether the body keeps its weapon out however long the fight is calm,
    /// because it is in cover or aims.
    holds_weapon: bool,
    /// Whether the weapon is in hand outside a fight ([`Self::set_weapon_out`]).
    weapon_out: bool,
    /// Whether the body crouches in cover. Its feet stay put while it turns,
    /// and its spine does not follow a target's height.
    crouched: bool,
    /// Whether the body is currently stealthed.
    stealthed: bool,
    /// Whether the weapon was drawn by hand ([`Request::ToggleWeapon`]), so
    /// it stays out when a fight calms down.
    drawn_by_hand: bool,
    /// Live runtime parameters for `.mph` blend-tree evaluation and combat IK.
    combat_params: CombatParameters,
    /// Decaying additive hit-flinch intensity (`0.0..1.0`).
    hit_flinch: f32,
}

impl Driver {
    pub fn new(weapon: Weapon, seed: u32) -> Self {
        Driver {
            weapon,
            stance: Stance::Normal,
            air: Air::Grounded,
            full: None,
            full_prev: None,
            upper: None,
            upper_prev: None,
            turn: None,
            dead: false,
            ragdoll: None,
            pending_fatal_impulse: None,
            calm: 0.0,
            seed,
            age: 0.0,
            defence: None,
            defences: Vec::new(),
            stun: None,
            in_cover: false,
            holds_weapon: false,
            weapon_out: false,
            crouched: false,
            stealthed: false,
            drawn_by_hand: false,
            combat_params: CombatParameters::default(),
            hit_flinch: 0.0,
        }
    }

    pub fn stance(&self) -> Stance {
        self.stance
    }

    pub fn dead(&self) -> bool {
        self.dead
    }

    /// Whether the body is currently transitioning through an active defeat ragdoll.
    pub fn ragdoll_active(&self) -> bool {
        self.ragdoll.is_some()
    }

    /// Sets the fatal-strike impulse (Bevy Y-up `[x, y, z]`, N·s) to apply on
    /// the next [`Request::Die`] transition.
    pub fn set_fatal_impulse(&mut self, impulse: [f32; 3]) {
        self.pending_fatal_impulse = Some(impulse);
    }

    /// Updates live runtime combat parameters (locomotion speed, target bearing/pitch,
    /// ground slope, and foot offsets) for `.mph` blend-tree evaluation and combat IK.
    pub fn set_combat_params(&mut self, params: CombatParameters) {
        self.combat_params = params;
    }

    /// Returns the effective runtime combat parameters merged with the driver's
    /// live stance, cover, stealth, stun, and decaying hit-flinch state.
    pub fn combat_params(&self) -> CombatParameters {
        let mut p = self.combat_params;
        p.in_combat = matches!(self.stance, Stance::Combat(_));
        p.in_cover = self.in_cover;
        p.stealthed = self.stealthed;
        p.stunned = self.stun.is_some();
        p.hit_flinch_weight = self.hit_flinch.clamp(0.0, 1.0);
        p
    }

    /// Triggers an additive combat hit-flinch pulse (`0.0..1.0`) that decays
    /// smoothly over subsequent frames.
    pub fn trigger_hit_flinch(&mut self, intensity: f32) {
        self.hit_flinch = self.hit_flinch.max(intensity.clamp(0.0, 1.0));
    }

    /// Evaluates a runtime `.mph` animation blend-tree state using this driver's
    /// live [`CombatParameters`].
    pub fn evaluate_network_blend(
        &self,
        network: &fmt_swtor::mph::Network,
        state: &str,
        pick: &mut dyn FnMut(&[f32]) -> usize,
    ) -> Option<fmt_swtor::mph::BlendTreeEval> {
        let params = self.combat_params();
        network
            .evaluate_blend_tree(state, &|cp| params.lookup(cp), pick)
            .ok()
    }

    pub fn stunned(&self) -> bool {
        self.stun.is_some()
    }

    pub fn in_cover(&self) -> bool {
        self.in_cover
    }

    /// Keeps the weapon out for as long as `on` stays true. The usual calm
    /// time before the weapon goes away starts when it turns false.
    pub fn hold_weapon(&mut self, on: bool) {
        self.holds_weapon = on;
    }

    /// Tells the driver whether the body already has its weapon in hand, as an
    /// NPC can in its idle. It then enters a fight without the draw.
    pub fn set_weapon_out(&mut self, on: bool) {
        self.weapon_out = on;
    }

    /// Tells the driver whether the body's idle is the cover crouch.
    pub fn set_crouched(&mut self, on: bool) {
        self.crouched = on;
    }

    /// Whether the body plays an action of its own. The weapon's draw, a hit
    /// reaction, a defence and a clip that is already fading out do not count.
    pub fn attacking(&self) -> bool {
        [&self.full, &self.upper]
            .into_iter()
            .flatten()
            .any(|l| !l.yields && l.leaving.is_none())
    }

    pub fn stealthed(&self) -> bool {
        self.stealthed
    }

    /// True while a full-body or upper-body attack/action layer is playing.
    pub fn swinging(&self) -> bool {
        self.full.is_some() || self.upper.is_some()
    }

    /// Handles one request from the fight.
    pub fn request(&mut self, request: Request, sets: &Sets, lengths: &dyn Lengths) {
        let one_shot = |role: Role, stance: Stance| -> Option<ActionClip> {
            let clip = sets.clip(stance, role)?;
            Some(ActionClip::once(clip, lengths.length(clip)?))
        };
        if self.dead && !matches!(request, Request::Revive) {
            return;
        }
        match request {
            Request::Action(a) => {
                if self.stun.is_some() {
                    return;
                }
                self.enter_combat(sets, lengths);
                if a.full_body {
                    self.replace_full(Layer::new(&a));
                } else {
                    self.replace_upper(Layer::new(&a));
                }
            }
            Request::Use(mut a) => {
                if self.stun.is_some() {
                    return;
                }
                a.full_body = true;
                self.replace_full(Layer::new(&a));
            }
            Request::StopAction => {
                for layer in [self.full.as_mut(), self.upper.as_mut()]
                    .into_iter()
                    .flatten()
                {
                    if layer.looped {
                        layer.leave();
                    }
                }
            }
            Request::Defend { clip, after } => {
                self.enter_combat(sets, lengths);
                self.defence = Some((after.max(0.0), clip));
            }
            Request::Die { on_back, clip } => {
                self.defence = None;
                self.stun = None;
                self.in_cover = false;
                let clip = clip.or_else(|| self.pick_death(sets, on_back));
                self.full = None;
                self.full_prev = None;
                self.upper = None;
                self.upper_prev = None;
                self.dead = true;
                let impulse = self.pending_fatal_impulse.take().unwrap_or(if on_back {
                    [0.0, 25.0, -90.0]
                } else {
                    [0.0, 20.0, 75.0]
                });
                self.ragdoll = Some(RagdollDefeat {
                    elapsed: 0.0,
                    impulse,
                    on_back,
                });
                self.upper = None;
                self.turn = None;
                let pose = if on_back {
                    sets.death_pose_back.as_deref()
                } else {
                    sets.death_pose_front.as_deref()
                };
                let next = match (clip, pose) {
                    (Some(c), _) => lengths.length(&c).map(|len| Layer::holding(&c, len)),
                    (None, Some(p)) => lengths.length(p).map(|len| Layer::holding(p, len)),
                    (None, None) => None,
                };
                match next {
                    Some(layer) => self.replace_full(layer),
                    None => {
                        self.full = None;
                        self.full_prev = None;
                    }
                }
            }
            Request::KnockDown { on_back } => {
                self.defence = None;
                self.stun = None;
                self.in_cover = false;
                self.calm = 0.0;
                let role = if on_back {
                    Role::GetUpFromBack
                } else {
                    Role::GetUpFromFront
                };
                // The knockdown falls, then the get-up stands the body back up.
                if let Some(mut a) = one_shot(Role::Knockdown, self.stance) {
                    a.full_body = true;
                    a.locked = true;
                    let mut layer = Layer::new(&a);
                    layer.then = one_shot(role, self.stance)
                        .map(|up| (up.clip, up.length))
                        .into_iter()
                        .collect();
                    self.replace_full(layer);
                }
            }
            Request::Revive => {
                self.defence = None;
                self.stun = None;
                self.in_cover = false;
                self.dead = false;
                self.ragdoll = None;
                self.pending_fatal_impulse = None;
                self.full = None;
                self.full_prev = None;
                self.upper = None;
                self.upper_prev = None;
                self.stance = Stance::Normal;
            }
            Request::Stun {
                start,
                loop_clip,
                end,
                duration,
            } => {
                self.defence = None;
                self.in_cover = false;
                self.enter_combat(sets, lengths);
                let loop_len = lengths.length(&loop_clip).unwrap_or(1.0);
                let mut layer = if let Some(start_len) = lengths.length(&start) {
                    let mut a = ActionClip::once(&start, start_len);
                    a.full_body = true;
                    a.locked = true;
                    let mut l = Layer::new(&a);
                    l.then.push_back((loop_clip.clone(), loop_len));
                    l
                } else {
                    let mut a = ActionClip::once(&loop_clip, loop_len);
                    a.full_body = true;
                    a.locked = true;
                    a.looped = true;
                    Layer::new(&a)
                };
                layer.holds = true;
                self.replace_full(layer);
                self.upper = None;
                self.upper_prev = None;
                self.stun = Some((duration.max(0.25), end));
            }
            Request::EndStun => {
                if let Some((_, end_clip)) = self.stun.take() {
                    self.transition_full_to_end(&end_clip, lengths);
                }
            }
            Request::Stagger => {
                self.calm = 0.0;
                self.trigger_hit_flinch(1.0);
                if let Some(a) = one_shot(Role::HurtCrit, self.stance)
                    .or_else(|| one_shot(Role::Hurt, self.stance))
                {
                    let mut layer = Layer::new(&a);
                    layer.yields = true;
                    self.upper = Some(layer);
                    self.upper_prev = None;
                }
            }
            Request::SetCover(on) => {
                self.in_cover = on;
            }
            Request::SetStealth(on) => {
                self.stealthed = on;
            }
            Request::EnterCombat => self.enter_combat(sets, lengths),
            Request::LeaveCombat => self.leave_combat(sets, lengths),
            Request::ToggleWeapon => {
                if matches!(self.stance, Stance::Combat(_)) {
                    self.leave_combat(sets, lengths);
                } else {
                    self.enter_combat(sets, lengths);
                    self.drawn_by_hand = true;
                }
            }
        }
    }

    fn pick_death(&self, sets: &Sets, on_back: bool) -> Option<String> {
        let wanted = if on_back { "back" } else { "front" };
        let fitting: Vec<&String> = sets.deaths.iter().filter(|d| d.contains(wanted)).collect();
        let pool: Vec<&String> = if fitting.is_empty() {
            sets.deaths.iter().collect()
        } else {
            fitting
        };
        if pool.is_empty() {
            return None;
        }
        Some(pool[self.seed as usize % pool.len()].clone())
    }

    fn enter_combat(&mut self, sets: &Sets, lengths: &dyn Lengths) {
        self.calm = 0.0;
        if matches!(self.stance, Stance::Combat(_)) {
            return;
        }
        self.stance = Stance::Combat(self.weapon);
        if !self.weapon_out
            && let Some(clip) = sets.clip(self.stance, Role::Draw)
            && let Some(length) = lengths.length(clip)
            && self.upper.is_none()
        {
            let mut layer = Layer::new(&ActionClip::once(clip, length));
            layer.yields = true;
            self.upper = Some(layer);
        }
    }

    fn leave_combat(&mut self, sets: &Sets, lengths: &dyn Lengths) {
        self.drawn_by_hand = false;
        if !matches!(self.stance, Stance::Combat(_)) {
            return;
        }
        if let Some(clip) = sets.clip(self.stance, Role::Sheathe)
            && let Some(length) = lengths.length(clip)
        {
            self.upper = Some(Layer::new(&ActionClip::once(clip, length)));
            self.upper_prev = None;
        }
        self.stance = Stance::Normal;
    }

    /// Counts a waiting defence down and starts it when it is due. A body
    /// busy with its own ability, or with a full-body clip such as a
    /// knockdown, lets the defence go. A hit reaction, an earlier defence or
    /// the weapon's draw gives way to it.
    fn step_defence(&mut self, dt: f32) {
        let Some((left, _)) = self.defence.as_mut() else {
            return;
        };
        *left -= dt;
        if *left > 0.0 {
            return;
        }
        let (_, clip) = self.defence.take().unwrap();
        let busy = |l: &Option<Layer>| l.as_ref().is_some_and(|l| l.leaving.is_none() && !l.yields);
        let free = !busy(&self.upper) && !busy(&self.full);
        if free {
            self.calm = 0.0;
            let mut layer = Layer::new(&clip);
            layer.yields = true;
            self.upper = Some(layer);
            self.upper_prev = None;
        }
        self.defences.push((clip.clip.clone(), free));
    }

    /// Whether a defence is waiting to start.
    pub fn defence_waiting(&self) -> bool {
        self.defence.is_some()
    }

    /// Replaces the full-body layer while keeping the outgoing clip underneath
    /// for the duration of `next`'s blend-in so transitions crossfade directly
    /// instead of dipping to the ground locomotion pose.
    fn replace_full(&mut self, next: Layer) {
        if let Some(old) = self.full.take() {
            let w = old.weight();
            if next.blend_in > 0.0 && w > 0.0 {
                if w >= 0.5 || self.full_prev.is_none() {
                    self.full_prev = Some(OutgoingLayer {
                        layer: old,
                        weight: w,
                    });
                }
            } else {
                self.full_prev = None;
            }
        } else {
            self.full_prev = None;
        }
        self.full = Some(next);
    }

    /// Replaces the upper-body layer while keeping the outgoing clip underneath
    /// for the duration of `next`'s blend-in so consecutive upper-body shots
    /// crossfade cleanly instead of dipping back toward locomotion.
    fn replace_upper(&mut self, next: Layer) {
        if let Some(old) = self.upper.take() {
            let w = old.weight();
            if next.blend_in > 0.0 && w > 0.0 {
                if w >= 0.5 || self.upper_prev.is_none() {
                    self.upper_prev = Some(OutgoingLayer {
                        layer: old,
                        weight: w,
                    });
                }
            } else {
                self.upper_prev = None;
            }
        } else {
            self.upper_prev = None;
        }
        self.upper = Some(next);
    }

    fn transition_full_to_end(&mut self, end_clip: &str, lengths: &dyn Lengths) {
        if let Some(len) = lengths.length(end_clip) {
            let mut a = ActionClip::once(end_clip, len);
            a.full_body = true;
            a.locked = false;
            a.blend_in = Some(0.1);
            a.blend_out = Some(0.25);
            self.replace_full(Layer::new(&a));
        } else if let Some(l) = self.full.as_mut() {
            l.holds = false;
            l.looped = false;
            l.leave();
        }
    }

    fn step_timed_states(&mut self, dt: f32, lengths: &dyn Lengths) {
        if let Some((left, _)) = self.stun.as_mut() {
            *left -= dt;
            if let Some(layer) = self.full.as_mut()
                && layer.then.is_empty()
                && !layer.looped
            {
                layer.looped = true;
            }
            if *left <= 0.0 {
                let (_, end_clip) = self.stun.take().unwrap();
                self.transition_full_to_end(&end_clip, lengths);
            }
        }
    }

    /// Moves the driver on by `dt` seconds and returns the pose to draw.
    pub fn step(&mut self, dt: f32, motion: Motion, sets: &Sets, lengths: &dyn Lengths) -> Pose {
        let dt = dt.clamp(0.0, 0.25);
        self.age += dt;
        if !self.dead {
            self.step_timed_states(dt, lengths);
            self.step_defence(dt);
            self.step_air(dt, motion, sets, lengths);
            self.step_turn(motion, sets, lengths);
            if matches!(self.stance, Stance::Combat(_)) {
                self.calm = if self.holds_weapon {
                    0.0
                } else {
                    self.calm + dt
                };
                let busy = self.full.is_some() || self.upper.is_some();
                if self.calm >= COMBAT_LINGER && !busy && !self.drawn_by_hand {
                    self.leave_combat(sets, lengths);
                }
            }
        }
        for slot in [&mut self.full, &mut self.upper, &mut self.turn] {
            if let Some(layer) = slot
                && !layer.step(dt)
            {
                *slot = None;
            }
        }
        let full_prev = match (self.full.as_ref(), self.full_prev.as_mut()) {
            (Some(full), Some(prev)) if full.blend_in > 0.0 && full.time < full.blend_in => {
                prev.layer.time += dt;
                let mut play = prev.layer.play();
                play.weight = prev.weight * smoothstep(full.fade_out());
                Some(play)
            }
            _ => {
                self.full_prev = None;
                None
            }
        };
        let upper_prev = match (self.upper.as_ref(), self.upper_prev.as_mut()) {
            (Some(upper), Some(prev)) if upper.blend_in > 0.0 && upper.time < upper.blend_in => {
                prev.layer.time += dt;
                let mut play = prev.layer.play();
                play.weight = prev.weight * smoothstep(upper.fade_out());
                Some(play)
            }
            _ => {
                self.upper_prev = None;
                None
            }
        };
        let locked = self.dead
            || self
                .full
                .as_ref()
                .is_some_and(|l| l.locked && l.leaving.is_none())
            || self
                .upper
                .as_ref()
                .is_some_and(|l| l.locked && l.leaving.is_none());
        if let Some(rag) = self.ragdoll.as_mut() {
            rag.elapsed += dt;
        }
        self.hit_flinch = (self.hit_flinch - dt * 2.5).max(0.0);
        let params = self.combat_params();
        let ragdoll = self.ragdoll.map(|rag| RagdollPose {
            elapsed: rag.elapsed,
            muscles: ragdoll::Muscles::death_schedule(rag.elapsed),
            impulse: rag.impulse,
            on_back: rag.on_back,
        });
        let ik = self.compute_combat_ik(motion, &params);
        let facial = self.compute_combat_facial(&params);
        let blend_speed = if params.move_speed > 0.01 {
            params.move_speed.clamp(0.5, 2.0)
        } else {
            1.0
        };
        Pose {
            stance: self.stance,
            turn: self.turn.as_ref().map(Layer::play),
            full_prev,
            full: self.full.as_ref().map(Layer::play),
            upper_prev,
            upper: self.upper.as_ref().map(Layer::play),
            locked,
            ragdoll,
            ik,
            facial,
            blend_speed,
        }
    }

    fn compute_combat_ik(&self, motion: Motion, params: &CombatParameters) -> CombatIkPose {
        if self.dead {
            return CombatIkPose::default();
        }
        let mut ik = CombatIkPose::default();
        if params.has_target && params.target_bearing_deg.abs() <= 105.0 {
            let yaw = params
                .target_bearing_deg
                .to_radians()
                .clamp(-55f32.to_radians(), 55f32.to_radians());
            // Negative X rotation tilts +Z upward in right-handed Y-up space.
            let pitch = (-params.target_pitch_deg.to_radians())
                .clamp(-25f32.to_radians(), 25f32.to_radians());
            ik.head_look_yaw = yaw;
            ik.head_look_pitch = pitch;
            let ranged = matches!(
                self.weapon,
                Weapon::Pistol | Weapon::DualPistol | Weapon::Rifle | Weapon::Cannon
            );
            if params.in_combat && !self.crouched && (ranged || self.swinging()) {
                ik.aim_pitch = (-params.target_pitch_deg.to_radians())
                    .clamp(-28f32.to_radians(), 28f32.to_radians());
            }
        }
        if let Some(pitch) = params.aim_pitch_deg
            && params.in_combat
            && !self.crouched
        {
            ik.aim_pitch = (-pitch.to_radians()).clamp(-28f32.to_radians(), 28f32.to_radians());
        }
        if motion.grounded {
            ik.left_foot_y = params.left_foot_offset_y.clamp(-0.25, 0.25);
            ik.right_foot_y = params.right_foot_offset_y.clamp(-0.25, 0.25);
            ik.foot_slope_pitch = params
                .ground_slope_pitch
                .clamp(-25f32.to_radians(), 25f32.to_radians());
            ik.foot_slope_roll = params
                .ground_slope_roll
                .clamp(-20f32.to_radians(), 20f32.to_radians());
        }
        ik
    }

    fn compute_combat_facial(&self, params: &CombatParameters) -> CombatFacialState {
        if self.dead {
            return CombatFacialState::default();
        }
        if params.hit_flinch_weight > 0.15 || params.stunned {
            CombatFacialState {
                expression: CombatExpression::Pain,
                intensity: params
                    .hit_flinch_weight
                    .max(if params.stunned { 0.7 } else { 0.0 }),
            }
        } else if params.in_combat && self.swinging() {
            CombatFacialState {
                expression: CombatExpression::Snarl,
                intensity: 0.75,
            }
        } else if params.in_combat {
            CombatFacialState {
                expression: CombatExpression::Focused,
                intensity: 0.35,
            }
        } else {
            CombatFacialState::default()
        }
    }

    fn step_air(&mut self, dt: f32, motion: Motion, sets: &Sets, lengths: &dyn Lengths) {
        let clip = |role: Role| -> Option<ActionClip> {
            let name = sets.clip(self.stance, role)?;
            let mut a = ActionClip::once(name, lengths.length(name)?);
            a.full_body = true;
            a.blend_in = Some(0.1);
            a.blend_out = Some(0.2);
            Some(a)
        };
        if self.age < SETTLE {
            self.air = if motion.grounded {
                Air::Grounded
            } else {
                Air::Airborne {
                    fastest_fall: 0.0,
                    time: 0.0,
                    shown: false,
                }
            };
            return;
        }
        match (self.air, motion.grounded) {
            (Air::Grounded, false) => {
                let fall = (-motion.vertical_speed).max(0.0);
                // A jump starts going up and plays its take-off at once. A
                // walk off a ledge waits out the grace before it falls.
                let jumped = motion.vertical_speed > 0.5;
                self.air = Air::Airborne {
                    fastest_fall: fall,
                    time: 0.0,
                    shown: jumped,
                };
                if jumped && let Some(a) = clip(Role::JumpStart) {
                    // Hold the take-off pose until the airborne loop or landing
                    // takes over; otherwise `blend_out` (0.2 s) marks the 0.3 s
                    // `mv_jump_start` clip as leaving at 0.1 s.
                    let mut layer = Layer::new(&a);
                    layer.holds = true;
                    self.replace_full(layer);
                }
            }
            (
                Air::Airborne {
                    fastest_fall,
                    time,
                    shown,
                },
                false,
            ) => {
                let fall = fastest_fall.max(-motion.vertical_speed);
                let time = time + dt;
                let shown = shown || time >= FALL_GRACE;
                self.air = Air::Airborne {
                    fastest_fall: fall,
                    time,
                    shown,
                };
                if !shown {
                    return;
                }
                // After the take-off clip, hold the airborne loop.
                let taking_off = self
                    .full
                    .as_ref()
                    .is_some_and(|l| !l.looped && l.leaving.is_none() && l.time < l.length * 0.8);
                if !taking_off {
                    let role = if motion.vertical_speed > 0.0 {
                        Role::JumpAir
                    } else {
                        Role::Fall
                    };
                    let wanted = sets.clip(self.stance, role).map(str::to_string);
                    let playing = self.full.as_ref().map(|l| l.clip.clone());
                    if wanted.is_some()
                        && wanted != playing
                        && let Some(mut a) = clip(role)
                    {
                        a.looped = true;
                        self.replace_full(Layer::new(&a));
                    }
                }
            }
            (
                Air::Airborne {
                    fastest_fall,
                    shown,
                    ..
                },
                true,
            ) => {
                self.air = Air::Grounded;
                if !shown {
                    return;
                }
                let role = if fastest_fall >= HARD_LANDING_SPEED {
                    Role::HardLand
                } else if motion.moving {
                    Role::RunJumpLand
                } else {
                    Role::JumpLand
                };
                match clip(role) {
                    Some(mut a) => {
                        // A soft landing on the move keeps the legs going.
                        a.full_body = role != Role::RunJumpLand;
                        a.locked = role == Role::HardLand;
                        if a.full_body {
                            self.replace_full(Layer::new(&a));
                        } else {
                            if let Some(l) = self.full.as_mut() {
                                l.leave();
                            }
                            self.upper = Some(Layer::new(&a));
                        }
                    }
                    None => {
                        if let Some(l) = self.full.as_mut() {
                            l.leave();
                        }
                    }
                }
            }
            (Air::Grounded, true) => {}
        }
    }

    fn step_turn(&mut self, motion: Motion, sets: &Sets, lengths: &dyn Lengths) {
        let standing = motion.grounded && !motion.moving && !self.crouched && self.full.is_none();
        let turning = motion.turn_rate.abs() > TURN_IN_PLACE_RATE;
        if !(standing && turning) {
            if let Some(t) = self.turn.as_mut() {
                t.leave();
            }
            return;
        }
        let role = if motion.turn_rate > 0.0 {
            Role::TurnLeft
        } else {
            Role::TurnRight
        };
        let Some(name) = sets.clip(self.stance, role) else {
            return;
        };
        let same = self
            .turn
            .as_ref()
            .is_some_and(|t| t.clip == name && t.leaving.is_none());
        if !same && let Some(length) = lengths.length(name) {
            let mut a = ActionClip::once(name, length);
            a.looped = true;
            a.blend_in = Some(0.15);
            a.blend_out = Some(0.25);
            self.turn = Some(Layer::new(&a));
        }
    }
}

/// How long after the button press a blow lands, in seconds, when the
/// attacker's clip does not say. That is the case for an attacker with no
/// body that plays clips, such as a stand-in shape, and for a blow with no
/// swing, such as damage over time.
pub const HIT_DELAY: f32 = 0.3;

/// How long an ask waits before its body gets it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wait<K> {
    /// A number of seconds. Zero is this frame.
    Seconds(f32),
    /// Until the blow of the attacker's clip lands. The target's reaction,
    /// or its death, waits for the attack clip's `right_weapon_hit` event,
    /// so it plays when the swing reaches it rather than as the swing
    /// starts. When the attacker plays no clip with that event, the ask
    /// waits [`HIT_DELAY`] instead.
    Strike(K),
    /// Until this many seconds before the blow of the attacker's clip lands,
    /// for a movement of the target that has to meet the blow. A blow that
    /// lands sooner than that lets the ask go at once.
    Before(K, f32),
}

/// Asks waiting for their time, counted down a frame at a time.
///
/// An ask that waits for an attacker's blow is settled one frame after it
/// arrives. By then the attacker's body has taken its ability ask and
/// noted, through [`Pending::strike`], when its clip's blow lands.
pub struct Pending<K, A> {
    waiting: Vec<(K, A, Wait<K>, bool)>,
    /// When the blow lands for each body that started an ability clip in
    /// the last frame, in seconds from that clip's start.
    strikes: std::collections::HashMap<K, Option<f32>>,
}

impl<K: Copy + Eq + std::hash::Hash, A: Copy> Default for Pending<K, A> {
    fn default() -> Self {
        Pending {
            waiting: Vec::new(),
            strikes: Default::default(),
        }
    }
}

impl<K: Copy + Eq + std::hash::Hash, A: Copy> Pending<K, A> {
    /// Notes when the blow of the ability clip `who` just started lands.
    pub fn strike(&mut self, who: K, at: Option<f32>) {
        self.strikes.insert(who, at);
    }

    /// Takes in this frame's asks, counts every wait down by `frame`
    /// seconds, and returns the asks that are due.
    pub fn due(&mut self, new: Vec<(K, A, Wait<K>)>, frame: f32) -> Vec<(K, A)> {
        let mut asked = Vec::new();
        // A blow's wait is settled once the attacker has had a frame to
        // start its clip. The seconds count from the frame the clip started,
        // so this frame's time comes off them.
        let strikes = std::mem::take(&mut self.strikes);
        let lands = |by: &K| strikes.get(by).copied().flatten().unwrap_or(HIT_DELAY);
        self.waiting.retain_mut(|(_, _, wait, seen)| match *wait {
            Wait::Strike(by) if *seen => {
                *wait = Wait::Seconds(lands(&by));
                true
            }
            Wait::Before(by, lead) if *seen => {
                *wait = Wait::Seconds(lands(&by) - lead);
                true
            }
            _ => true,
        });
        self.waiting.extend(
            new.into_iter()
                .map(|(who, ask, wait)| (who, ask, wait, false)),
        );
        self.waiting
            .retain_mut(|(who, ask, wait, seen)| match wait {
                Wait::Strike(_) | Wait::Before(..) => {
                    *seen = true;
                    true
                }
                Wait::Seconds(left) => {
                    *left -= frame;
                    if *left <= 0.0 {
                        asked.push((*who, *ask));
                        false
                    } else {
                        true
                    }
                }
            });
        asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn clips() -> BTreeSet<String> {
        [
            "cc_stand_idle_1",
            "mv_walk_forward",
            "mv_run_forward",
            "mv_jump_start",
            "mv_jump_mid_idle",
            "mv_jump_end",
            "mv_run_jump_end",
            "mv_fall",
            "mv_hard_land",
            "mv_turn_left_90",
            "mv_turn_right_90",
            "cb_saber_normal_to_combat",
            "cb_saber_combat_to_normal",
            "cb_saber_idle_knight",
            "mv_cb_walk_forward",
            "dg_normal_1",
            "dg_saber_crit_damage_right_1",
            "dg_knockdown",
            "dg_getup_back_right_1",
            "dg_death_1",
            "dg_death_back",
            "dg_death_back_pose",
            "dg_death_front_pose",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    fn lengths(_: &str) -> Option<f32> {
        Some(1.0)
    }

    fn sets() -> Sets {
        Sets::from_clips(&clips(), Weapon::Saber)
    }

    /// A driver that has stood past its settling time.
    fn settled(weapon: Weapon, s: &Sets) -> Driver {
        let mut d = Driver::new(weapon, 0);
        run(&mut d, SETTLE + 0.1, Motion::default(), s);
        d
    }

    fn run(d: &mut Driver, seconds: f32, motion: Motion, s: &Sets) -> Pose {
        let mut pose = d.step(0.0, motion, s, &lengths);
        let mut t = 0.0;
        while t < seconds {
            pose = d.step(1.0 / 60.0, motion, s, &lengths);
            t += 1.0 / 60.0;
        }
        pose
    }

    #[test]
    fn a_held_weapon_stays_out_and_a_crouch_stays_still() {
        let s = sets();
        let mut d = settled(Weapon::Rifle, &s);
        d.request(Request::EnterCombat, &s, &lengths);
        d.hold_weapon(true);
        d.set_combat_params(CombatParameters {
            aim_pitch_deg: Some(10.0),
            ..Default::default()
        });
        let pose = run(&mut d, COMBAT_LINGER * 2.0, Motion::default(), &s);
        assert_eq!(pose.stance, Stance::Combat(Weapon::Rifle));
        // Aiming by hand bends the spine without any target.
        assert!((pose.ik.aim_pitch + 10f32.to_radians()).abs() < 1e-5);
        assert!(!d.attacking());

        d.set_crouched(true);
        let turning = Motion {
            turn_rate: 3.0,
            ..Motion::default()
        };
        let pose = run(&mut d, 0.5, turning, &s);
        assert!(pose.turn.is_none());
        assert_eq!(pose.ik.aim_pitch, 0.0);

        d.hold_weapon(false);
        let pose = run(&mut d, COMBAT_LINGER * 2.0, Motion::default(), &s);
        assert_eq!(pose.stance, Stance::Normal);
    }

    #[test]
    fn a_jump_plays_take_off_air_and_landing() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        let up = Motion {
            grounded: false,
            vertical_speed: 4.0,
            ..Motion::default()
        };
        let pose = run(&mut d, 0.1, up, &s);
        assert_eq!(pose.full.unwrap().clip, "mv_jump_start");
        let pose = run(&mut d, 1.0, up, &s);
        let air = pose.full.unwrap();
        assert_eq!(air.clip, "mv_jump_mid_idle");
        assert!(air.looped);
        let down = Motion {
            grounded: false,
            vertical_speed: -3.0,
            ..Motion::default()
        };
        let pose = run(&mut d, 0.3, down, &s);
        assert_eq!(pose.full.unwrap().clip, "mv_fall");
        let pose = run(&mut d, 0.05, Motion::default(), &s);
        let land = pose.full.unwrap();
        assert_eq!(land.clip, "mv_jump_end");
        assert!(!pose.locked, "a soft landing does not lock movement");
        let pose = run(&mut d, 2.0, Motion::default(), &s);
        assert!(
            pose.full.is_none(),
            "the landing ends and the legs take over"
        );
    }

    #[test]
    fn a_new_body_settling_onto_the_floor_plays_nothing() {
        let s = sets();
        let mut d = Driver::new(Weapon::Saber, 0);
        let dropping = Motion {
            grounded: false,
            vertical_speed: -12.0,
            ..Motion::default()
        };
        let pose = run(&mut d, SETTLE * 0.8, dropping, &s);
        assert!(pose.full.is_none());
        let pose = run(&mut d, 0.5, Motion::default(), &s);
        assert!(pose.full.is_none() && !pose.locked);
    }

    #[test]
    fn a_short_drop_plays_nothing() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        let settling = Motion {
            grounded: false,
            vertical_speed: -1.0,
            ..Motion::default()
        };
        let pose = run(&mut d, FALL_GRACE * 0.5, settling, &s);
        assert!(pose.full.is_none());
        let pose = run(&mut d, 0.5, Motion::default(), &s);
        assert!(pose.full.is_none() && pose.upper.is_none());
    }

    #[test]
    fn a_long_fall_lands_hard_and_locks_movement() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        let falling = Motion {
            grounded: false,
            vertical_speed: -16.0,
            ..Motion::default()
        };
        let pose = run(&mut d, 0.5, falling, &s);
        assert_eq!(pose.full.unwrap().clip, "mv_fall");
        let pose = run(&mut d, 0.05, Motion::default(), &s);
        assert_eq!(pose.full.unwrap().clip, "mv_hard_land");
        assert!(pose.locked);
    }

    #[test]
    fn landing_on_the_move_keeps_the_legs_running() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        run(
            &mut d,
            0.3,
            Motion {
                grounded: false,
                vertical_speed: -2.0,
                moving: true,
                ..Motion::default()
            },
            &s,
        );
        let pose = run(
            &mut d,
            0.05,
            Motion {
                moving: true,
                ..Motion::default()
            },
            &s,
        );
        assert_eq!(pose.upper.unwrap().clip, "mv_run_jump_end");
    }

    #[test]
    fn a_weapon_drawn_by_hand_stays_out_until_put_away() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.request(Request::ToggleWeapon, &s, &lengths);
        let pose = run(&mut d, 0.1, Motion::default(), &s);
        assert_eq!(pose.stance, Stance::Combat(Weapon::Saber));
        let pose = run(&mut d, COMBAT_LINGER + 2.0, Motion::default(), &s);
        assert_eq!(pose.stance, Stance::Combat(Weapon::Saber));
        d.request(Request::ToggleWeapon, &s, &lengths);
        let pose = run(&mut d, 0.1, Motion::default(), &s);
        assert_eq!(pose.stance, Stance::Normal);
    }

    #[test]
    fn an_ability_draws_the_weapon_and_the_body_sheathes_it_later() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.request(Request::EnterCombat, &s, &lengths);
        let pose = run(&mut d, 0.1, Motion::default(), &s);
        assert_eq!(pose.stance, Stance::Combat(Weapon::Saber));
        assert_eq!(pose.upper.unwrap().clip, "cb_saber_normal_to_combat");
        let mut swing = ActionClip::once("cb_test_swing", 1.0);
        swing.full_body = true;
        swing.locked = true;
        d.request(Request::Action(swing), &s, &lengths);
        let pose = run(&mut d, 0.3, Motion::default(), &s);
        assert_eq!(pose.full.as_ref().unwrap().clip, "cb_test_swing");
        assert!(pose.locked);
        let pose = run(&mut d, COMBAT_LINGER + 2.0, Motion::default(), &s);
        assert_eq!(pose.stance, Stance::Normal);
        let pose = run(&mut d, 0.0, Motion::default(), &s);
        assert!(
            pose.upper
                .is_none_or(|u| u.clip == "cb_saber_combat_to_normal")
        );
    }

    #[test]
    fn a_weapon_already_in_hand_is_not_drawn_again() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.set_weapon_out(true);
        d.request(Request::EnterCombat, &s, &lengths);
        let pose = run(&mut d, 0.1, Motion::default(), &s);
        assert_eq!(pose.stance, Stance::Combat(Weapon::Saber));
        assert!(pose.upper.is_none());
    }

    #[test]
    fn an_ability_in_parts_plays_them_in_order() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        let mut throw = ActionClip::once("cb_saber_throw_start", 0.5);
        throw.then = vec![
            ("cb_saber_throw_loop".into(), 0.5),
            ("cb_saber_throw_end".into(), 0.5),
        ];
        d.request(Request::Action(throw), &s, &lengths);
        let clip = |d: &mut Driver, dt: f32| {
            run(d, dt, Motion::default(), &s)
                .upper
                .map(|u| u.clip.clone())
        };
        assert_eq!(clip(&mut d, 0.2).as_deref(), Some("cb_saber_throw_start"));
        assert_eq!(clip(&mut d, 0.5).as_deref(), Some("cb_saber_throw_loop"));
        assert_eq!(clip(&mut d, 0.5).as_deref(), Some("cb_saber_throw_end"));
    }

    #[test]
    fn a_layer_fades_in_and_out() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        let mut a = ActionClip::once("cb_test", 2.0);
        a.blend_in = Some(0.5);
        a.blend_out = Some(0.5);
        d.request(Request::Action(a), &s, &lengths);
        let early = run(&mut d, 0.1, Motion::default(), &s).upper.unwrap();
        assert!(early.weight > 0.0 && early.weight < 0.5);
        let middle = run(&mut d, 0.6, Motion::default(), &s).upper.unwrap();
        assert_eq!(middle.weight, 1.0);
        let late = run(&mut d, 1.1, Motion::default(), &s).upper.unwrap();
        assert!(late.weight < 1.0);
        assert!(run(&mut d, 1.0, Motion::default(), &s).upper.is_none());
    }

    #[test]
    fn a_looping_cast_plays_until_it_is_stopped() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        let mut cast = ActionClip::once("cb_test_cast_loop", 1.0);
        cast.looped = true;
        d.request(Request::Action(cast), &s, &lengths);
        let pose = run(&mut d, 3.5, Motion::default(), &s);
        let upper = pose.upper.unwrap();
        assert_eq!(upper.weight, 1.0);
        assert!(upper.time < 1.0, "a loop wraps its time");
        d.request(Request::StopAction, &s, &lengths);
        assert!(run(&mut d, 1.0, Motion::default(), &s).upper.is_none());
    }

    #[test]
    fn a_reaction_never_cuts_off_an_ability() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.request(Request::EnterCombat, &s, &lengths);
        run(&mut d, 2.0, Motion::default(), &s);
        d.request(
            Request::Action(ActionClip::once("cb_test_swing", 1.0)),
            &s,
            &lengths,
        );
        d.request(
            Request::Defend {
                clip: ActionClip::once("cb_saber_parry_high_right_1", 1.0),
                after: 0.0,
            },
            &s,
            &lengths,
        );
        let pose = run(&mut d, 0.1, Motion::default(), &s);
        assert_eq!(pose.upper.unwrap().clip, "cb_test_swing");
        assert_eq!(
            d.defences,
            vec![("cb_saber_parry_high_right_1".to_string(), false)]
        );
    }

    #[test]
    fn a_death_plays_once_holds_and_ignores_the_rest() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.request(
            Request::Die {
                on_back: true,
                clip: None,
            },
            &s,
            &lengths,
        );
        let pose = run(&mut d, 5.0, Motion::default(), &s);
        let full = pose.full.unwrap();
        assert_eq!(full.clip, "dg_death_back");
        assert_eq!(full.weight, 1.0);
        assert_eq!(full.time, 1.0, "the death holds its last frame");
        assert!(pose.locked);
        d.request(Request::Stagger, &s, &lengths);
        d.request(Request::EnterCombat, &s, &lengths);
        let pose = run(&mut d, 0.1, Motion::default(), &s);
        assert!(pose.upper.is_none());
        d.request(Request::Revive, &s, &lengths);
        let pose = run(&mut d, 0.1, Motion::default(), &s);
        assert!(pose.full.is_none() && !pose.locked);
    }

    #[test]
    fn a_standing_turn_plays_the_turn_clip() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        let turning = Motion {
            turn_rate: 3.0,
            ..Motion::default()
        };
        let pose = run(&mut d, 0.3, turning, &s);
        assert_eq!(pose.turn.unwrap().clip, "mv_turn_left_90");
        let pose = run(&mut d, 1.0, Motion::default(), &s);
        assert!(pose.turn.is_none());
        let walking = Motion {
            turn_rate: 3.0,
            moving: true,
            ..Motion::default()
        };
        assert!(run(&mut d, 0.3, walking, &s).turn.is_none());
    }

    #[test]
    fn a_knockdown_gets_back_up() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.request(Request::KnockDown { on_back: true }, &s, &lengths);
        let pose = run(&mut d, 0.5, Motion::default(), &s);
        assert_eq!(pose.full.unwrap().clip, "dg_knockdown");
        assert!(pose.locked);
        let pose = run(&mut d, 0.7, Motion::default(), &s);
        let full = pose.full.unwrap();
        assert_eq!(full.clip, "dg_getup_back_right_1");
        assert_eq!(full.weight, 1.0, "the get-up follows without a fade");
        assert!(run(&mut d, 1.5, Motion::default(), &s).full.is_none());
    }

    #[test]
    fn a_reaction_waits_for_the_attackers_blow() {
        let mut pending: Pending<u32, &str> = Pending::default();
        // Frame 1: the hit arrives. The attacker, body 1, starts its swing
        // this frame, and the swing's blow lands 0.27 s in.
        assert!(
            pending
                .due(vec![(2, "hurt", Wait::Strike(1))], 0.016)
                .is_empty()
        );
        pending.strike(1, Some(0.27));
        // Frames 2 on: the reaction counts down from the frame the swing
        // started, and is due once 0.27 s have passed.
        let mut waited = 0.0;
        let mut due = Vec::new();
        while due.is_empty() && waited < 1.0 {
            waited += 0.016;
            due = pending.due(Vec::new(), 0.016);
        }
        assert_eq!(due, vec![(2, "hurt")]);
        assert!((waited - 0.272f32).abs() < 0.02, "{waited}");
    }

    #[test]
    fn a_block_starts_ahead_of_the_blow_it_meets() {
        // How long a block with a lead of 0.3 s waits for a blow at `lands`.
        let wait = |lands: f32| {
            let mut pending: Pending<u32, &str> = Pending::default();
            let new = vec![(2, "block", Wait::Before(1, 0.3))];
            assert!(pending.due(new, 0.016).is_empty());
            pending.strike(1, Some(lands));
            let mut frames = 0;
            while pending.due(Vec::new(), 0.016).is_empty() {
                frames += 1;
                assert!(frames < 100);
            }
            frames as f32 * 0.016
        };
        assert!((wait(0.7) - 0.4).abs() < 0.02);
        // A quick blow does not wait at all.
        assert_eq!(wait(0.3), 0.0);
        assert_eq!(wait(0.2), 0.0);
    }

    #[test]
    fn a_blow_with_no_swing_waits_the_plain_delay() {
        let mut pending: Pending<u32, &str> = Pending::default();
        assert!(
            pending
                .due(
                    vec![(2, "hurt", Wait::Strike(9)), (3, "now", Wait::Seconds(0.0))],
                    0.016
                )
                .contains(&(3, "now"))
        );
        let mut waited = 0.0;
        let mut due = Vec::new();
        while due.is_empty() && waited < 1.0 {
            waited += 0.016;
            due = pending.due(Vec::new(), 0.016);
        }
        assert_eq!(due, vec![(2, "hurt")]);
        assert!((waited - HIT_DELAY).abs() < 0.02, "{waited}");
        // A clip that lands no blow also leaves the plain delay.
        pending.due(vec![(4, "hurt", Wait::Strike(5))], 0.016);
        pending.strike(5, None);
        let mut waited = 0.0;
        let mut due = Vec::new();
        while due.is_empty() && waited < 1.0 {
            waited += 0.016;
            due = pending.due(Vec::new(), 0.016);
        }
        assert!((waited - HIT_DELAY).abs() < 0.02, "{waited}");
    }

    #[test]
    fn a_defence_starts_after_its_wait_and_never_cuts_an_ability() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.request(Request::EnterCombat, &s, &lengths);
        run(&mut d, 2.0, Motion::default(), &s);
        let parry = ActionClip::once("cb_saber_parry_high_right_1", 1.0);
        d.request(
            Request::Defend {
                clip: parry.clone(),
                after: 0.2,
            },
            &s,
            &lengths,
        );
        assert!(d.defence_waiting());
        let early = run(&mut d, 0.1, Motion::default(), &s);
        assert!(
            early
                .upper
                .is_none_or(|l| l.clip != "cb_saber_parry_high_right_1")
        );
        let later = run(&mut d, 0.2, Motion::default(), &s);
        assert_eq!(later.upper.unwrap().clip, "cb_saber_parry_high_right_1");
        // A body in the middle of its own swing lets the defence go.
        d.request(
            Request::Action(ActionClip::once("cb_test_swing", 1.0)),
            &s,
            &lengths,
        );
        d.request(
            Request::Defend {
                clip: parry,
                after: 0.0,
            },
            &s,
            &lengths,
        );
        let pose = run(&mut d, 0.1, Motion::default(), &s);
        assert_eq!(pose.upper.unwrap().clip, "cb_test_swing");
        assert!(!d.defence_waiting());
    }

    #[test]
    fn a_defence_cuts_off_a_stagger_and_reports_itself() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.request(Request::EnterCombat, &s, &lengths);
        run(&mut d, 2.0, Motion::default(), &s);
        d.request(Request::Stagger, &s, &lengths);
        let hurt = run(&mut d, 0.05, Motion::default(), &s)
            .upper
            .map(|l| l.clip);
        let parry = ActionClip::once("cb_saber_parry_high_right_1", 1.0);
        d.request(
            Request::Defend {
                clip: parry,
                after: 0.0,
            },
            &s,
            &lengths,
        );
        let pose = run(&mut d, 0.05, Motion::default(), &s);
        if hurt.is_some() {
            assert_eq!(pose.upper.unwrap().clip, "cb_saber_parry_high_right_1");
        }
        assert_eq!(
            d.defences,
            vec![("cb_saber_parry_high_right_1".to_string(), true)]
        );
    }

    #[test]
    fn stun_loops_and_finishes_with_end_clip() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        d.request(
            Request::Stun {
                start: "dg_incap_stun_start".into(),
                loop_clip: "dg_incap_stun_loop".into(),
                end: "dg_incap_stun_end".into(),
                duration: 2.0,
            },
            &s,
            &lengths,
        );
        assert!(d.stunned());
        let p1 = run(&mut d, 0.2, Motion::default(), &s);
        assert!(p1.locked);
        assert_eq!(p1.full.as_ref().unwrap().clip, "dg_incap_stun_start");
        let p2 = run(&mut d, 1.0, Motion::default(), &s);
        assert!(d.stunned());
        assert_eq!(p2.full.as_ref().unwrap().clip, "dg_incap_stun_loop");
        let p3 = run(&mut d, 1.0, Motion::default(), &s);
        assert!(!d.stunned());
        assert_eq!(p3.full.as_ref().unwrap().clip, "dg_incap_stun_end");
    }

    #[test]
    fn jump_transitions_crossfade_without_ground_pose_dip() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        // Real SWTOR humanoid archive clip lengths.
        let real_lengths = |name: &str| match name {
            "mv_jump_start" => Some(0.30),
            "mv_jump_mid_idle" => Some(2.13),
            "mv_fall" => Some(2.13),
            "mv_jump_end" => Some(0.60),
            "mv_run_jump_end" => Some(0.70),
            _ => Some(0.80),
        };
        let dt = 1.0 / 60.0;
        let mut y = 0.0_f32;
        let mut vy = 10.5_f32;
        let gravity = 25.0_f32;
        let mut t = 0.0_f32;
        let mut saw_air = false;
        let mut saw_fall = false;
        let mut saw_land = false;
        let mut max_start_time = 0.0_f32;
        let mut crossfade_pairs: Vec<(String, String)> = Vec::new();

        for _ in 0..90 {
            let grounded = if t > 0.0 && y <= 0.0 {
                y = 0.0;
                vy = 0.0;
                true
            } else {
                false
            };
            let motion = Motion {
                grounded,
                vertical_speed: vy,
                ..Motion::default()
            };
            let pose = d.step(dt, motion, &s, &real_lengths);
            if let Some(full) = &pose.full {
                if full.clip == "mv_jump_start" {
                    max_start_time = max_start_time.max(full.time);
                }
                if full.clip == "mv_jump_mid_idle" {
                    saw_air = true;
                }
                if full.clip == "mv_fall" {
                    saw_fall = true;
                }
                if full.clip == "mv_jump_end" {
                    saw_land = true;
                }
                if let Some(prev) = &pose.full_prev {
                    let pair = (prev.clip.clone(), full.clip.clone());
                    if crossfade_pairs.last() != Some(&pair) {
                        crossfade_pairs.push(pair);
                    }
                }
                // After the initial 0.1 s take-off blend-in and before the
                // landing clip begins its 0.2 s blend-out, the ground pose
                // must never bleed back in during any clip switch.
                let after_takeoff_fade = t >= 0.12;
                let before_land_fade_out = !(full.clip == "mv_jump_end" && full.time >= 0.38);
                if after_takeoff_fade && before_land_fade_out {
                    let prev_w = pose.full_prev.as_ref().map_or(0.0, |p| p.weight);
                    let ground_share = (1.0 - full.weight) * (1.0 - prev_w);
                    assert!(
                        ground_share <= 1e-5,
                        "ground pose leaked ({ground_share:.3}) at t={t:.3}s on {} (w={:.3}, prev={:?})",
                        full.clip,
                        full.weight,
                        pose.full_prev
                    );
                }
            }
            if !grounded {
                vy -= gravity * dt;
                y += vy * dt;
            }
            t += dt;
        }
        assert!(
            max_start_time >= 0.22,
            "mv_jump_start should play to ~80% of 0.30s, stopped at {max_start_time:.3}s"
        );
        assert!(saw_air && saw_fall && saw_land);
        assert_eq!(
            crossfade_pairs,
            vec![
                ("mv_jump_start".into(), "mv_jump_mid_idle".into()),
                ("mv_jump_mid_idle".into(), "mv_fall".into()),
                ("mv_fall".into(), "mv_jump_end".into()),
            ]
        );
    }

    #[test]
    fn running_landing_during_crossfade_fades_outgoing_full_clip() {
        let s = sets();
        let mut d = settled(Weapon::Saber, &s);
        let real_lengths = |name: &str| match name {
            "mv_jump_start" => Some(0.30),
            "mv_jump_mid_idle" => Some(2.13),
            "mv_fall" => Some(2.13),
            "mv_run_jump_end" => Some(0.70),
            _ => Some(0.80),
        };
        let dt = 1.0 / 60.0;
        // Reach mv_jump_mid_idle at full weight.
        for _ in 0..24 {
            d.step(
                dt,
                Motion {
                    grounded: false,
                    vertical_speed: 3.0,
                    moving: true,
                    running: true,
                    ..Motion::default()
                },
                &s,
                &real_lengths,
            );
        }
        // Trigger apex switch to mv_fall (starts a 0.1 s crossfade from mv_jump_mid_idle).
        let mid = d.step(
            dt,
            Motion {
                grounded: false,
                vertical_speed: -1.0,
                moving: true,
                running: true,
                ..Motion::default()
            },
            &s,
            &real_lengths,
        );
        assert_eq!(mid.full.as_ref().unwrap().clip, "mv_fall");
        assert_eq!(mid.full_prev.as_ref().unwrap().clip, "mv_jump_mid_idle");
        // Land on the move immediately while the crossfade is still active.
        let mut prev_w = 1.0_f32;
        for _ in 0..20 {
            let p = d.step(
                dt,
                Motion {
                    grounded: true,
                    moving: true,
                    running: true,
                    ..Motion::default()
                },
                &s,
                &real_lengths,
            );
            if let Some(prev) = &p.full_prev {
                assert!(
                    prev.weight <= prev_w + 1e-5,
                    "outgoing clip weight should decrease during fade-out"
                );
                prev_w = prev.weight;
            }
        }
        let end = d.step(
            dt,
            Motion {
                grounded: true,
                moving: true,
                running: true,
                ..Motion::default()
            },
            &s,
            &real_lengths,
        );
        assert!(end.full.is_none());
        assert!(end.full_prev.is_none());
    }

    #[test]
    fn mph_blend_tree_evaluates_combat_parameters() {
        // Build a synthetic chunk-0 Morpheme graph with MoveSpeed value blend
        // and an additive hit-flinch layer.
        let mut buf = vec![0u8; 0x100];
        let mut node_offsets = Vec::new();
        let push_words = |b: &mut Vec<u8>, words: &[u32]| -> usize {
            while !b.len().is_multiple_of(8) {
                b.push(0);
            }
            let at = b.len();
            for &w in words {
                b.extend_from_slice(&w.to_le_bytes());
            }
            at
        };
        node_offsets.push(push_words(&mut buf, &[0x14, 0, 0.0f32.to_bits()]));
        node_offsets.push(push_words(&mut buf, &[0x68, 1, 0]));
        node_offsets.push(push_words(&mut buf, &[0x68, 2, 1]));
        node_offsets.push(push_words(&mut buf, &[0x68, 3, 2]));
        node_offsets.push(push_words(
            &mut buf,
            &[
                0x6c,
                4,
                0,
                0,
                0,
                2,
                1,
                0.0f32.to_bits(),
                2,
                1.0f32.to_bits(),
            ],
        ));
        node_offsets.push(push_words(&mut buf, &[0x6b, 5, 3, 4]));
        while !buf.len().is_multiple_of(8) {
            buf.push(0);
        }
        let table_off = buf.len();
        for &off in &node_offsets {
            buf.extend_from_slice(&(off as u64).to_le_bytes());
        }
        let names_off = buf.len();
        let entries: [(u32, &str); 2] =
            [(0, "ControlParameters|MoveSpeed"), (5, "Combat|Locomotion")];
        buf.resize(names_off + 32, 0);
        buf[names_off..names_off + 4].copy_from_slice(&(entries.len() as u32).to_le_bytes());
        let ids_rel = 32usize;
        let offs_rel = ids_rel + 4 * entries.len();
        let strs_rel = offs_rel + 4 * entries.len();
        buf[names_off + 8..names_off + 16].copy_from_slice(&(ids_rel as u64).to_le_bytes());
        buf[names_off + 16..names_off + 24].copy_from_slice(&(offs_rel as u64).to_le_bytes());
        buf[names_off + 24..names_off + 32].copy_from_slice(&(strs_rel as u64).to_le_bytes());
        for (id, _) in &entries {
            buf.extend_from_slice(&id.to_le_bytes());
        }
        let mut cur = 0u32;
        for (_, name) in &entries {
            buf.extend_from_slice(&cur.to_le_bytes());
            cur += name.len() as u32 + 1;
        }
        for (_, name) in &entries {
            buf.extend_from_slice(name.as_bytes());
            buf.push(0);
        }
        buf[0x08..0x10].copy_from_slice(&(node_offsets.len() as u64).to_le_bytes());
        buf[0x10..0x18].copy_from_slice(&(table_off as u64).to_le_bytes());
        buf[0x58..0x60].copy_from_slice(&(names_off as u64).to_le_bytes());

        let graph = fmt_swtor::mph_graph::Graph::read(&buf).expect("graph reads");
        let net = fmt_swtor::mph::Network {
            graph: Some(graph),
            records: vec![
                "mv_cb_walk_forward".into(),
                "mv_cb_run_forward".into(),
                "ad_dg_saber_2h_north".into(),
            ],
            ..Default::default()
        };

        let s = sets();
        let mut d = settled(Weapon::Rifle, &s);
        d.request(Request::EnterCombat, &s, &lengths);
        d.trigger_hit_flinch(0.8);
        d.set_combat_params(CombatParameters {
            move_speed: 0.65,
            target_bearing_deg: 20.0,
            target_pitch_deg: 15.0,
            has_target: true,
            ground_slope_pitch: 0.12,
            left_foot_offset_y: 0.08,
            right_foot_offset_y: -0.04,
            ..Default::default()
        });

        let eval = d
            .evaluate_network_blend(&net, "Combat|Locomotion", &mut |_| 0)
            .expect("driver evaluates .mph blend tree");
        assert!((eval.speed_scale - 0.65).abs() < 1e-4);
        assert_eq!(eval.primary().unwrap().clip, "mv_cb_run_forward");
        assert!((eval.primary().unwrap().weight - 0.65).abs() < 1e-4);
        let flinch = eval.additives().next().expect("additive hit flinch active");
        assert_eq!(flinch.clip, "ad_dg_saber_2h_north");
        assert!((flinch.weight - 0.8).abs() < 1e-4);

        // Step verifies combat IK (ranged aim pitch, head look-at, foot grounding)
        // and Pain facial expression while flinching.
        let pose = d.step(1.0 / 60.0, Motion::default(), &s, &lengths);
        assert!(pose.ik.head_look_yaw > 0.1);
        assert!(pose.ik.head_look_pitch < -0.1);
        assert!(pose.ik.aim_pitch < -0.1);
        assert!((pose.ik.left_foot_y - 0.08).abs() < 1e-4);
        assert!((pose.ik.right_foot_y + 0.04).abs() < 1e-4);
        assert!((pose.ik.foot_slope_pitch - 0.12).abs() < 1e-4);
        assert_eq!(pose.facial.expression, CombatExpression::Pain);
        assert!(pose.facial.intensity > 0.5);
    }

    #[test]
    fn upper_body_shots_crossfade_without_dropping_weight() {
        let s = sets();
        let mut d = settled(Weapon::Pistol, &s);
        let mut shot1 = ActionClip::once("cb_pistol_fire_1", 0.5);
        shot1.full_body = false;
        d.request(Request::Action(shot1), &s, &lengths);
        let p1 = d.step(0.12, Motion::default(), &s, &lengths);
        assert_eq!(p1.upper.as_ref().unwrap().clip, "cb_pistol_fire_1");
        assert!(p1.upper.as_ref().unwrap().weight > 0.9);
        assert!(p1.upper_prev.is_none());

        let mut shot2 = ActionClip::once("cb_pistol_fire_2", 0.5);
        shot2.full_body = false;
        d.request(Request::Action(shot2), &s, &lengths);
        let p2 = d.step(0.02, Motion::default(), &s, &lengths);
        assert_eq!(p2.upper.as_ref().unwrap().clip, "cb_pistol_fire_2");
        assert_eq!(
            p2.upper_prev.as_ref().map(|p| p.clip.as_str()),
            Some("cb_pistol_fire_1")
        );
        assert!(p2.upper_prev.as_ref().unwrap().weight > 0.0);
    }
}
