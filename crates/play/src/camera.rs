//! Camera modes. The renderer reads `Rig` each frame; switching mode keeps
//! the camera where it is, so the toggle never jumps.

use crate::weapon_feel::FeelValues;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// SWTOR-style: free cursor, orbit while a mouse button is held,
    /// character turns with the camera only while moving.
    #[default]
    Classic,
    /// ESO/WildStar-style: cursor locked, the character faces where the
    /// camera looks, a reticle in the middle picks targets.
    Action,
}

/// Default horizontal over-the-shoulder offset in Action Mode (metres right).
pub const DEFAULT_SHOULDER_OFFSET: f32 = 0.55;
/// Minimum configurable horizontal shoulder offset (metres).
pub const MIN_SHOULDER_OFFSET: f32 = -1.0;
/// Maximum configurable horizontal shoulder offset (metres).
pub const MAX_SHOULDER_OFFSET: f32 = 1.0;
/// Default vertical offset above `EYE_HEIGHT` in Action Mode (metres).
pub const DEFAULT_VERTICAL_OFFSET: f32 = 0.15;
/// Smooth easing rate (per second) when toggling modes or swapping shoulders.
pub const DEFAULT_SHOULDER_SWAP_RATE: f32 = 10.0;
/// Default FOV kick easing duration in seconds.
pub const DEFAULT_FOV_EASE_SECS: f32 = 0.25;
/// Vertical FOV kick in degrees during Action Sprint.
pub const SPRINT_FOV_KICK_DEG: f32 = 4.0;
/// Vertical FOV kick in degrees during Roll Dodge.
pub const DODGE_FOV_KICK_DEG: f32 = 5.0;
/// Easing rate (per second) of the aim zoom, in and out. It covers 95% of
/// the way in a quarter of a second.
pub const AIM_ZOOM_RATE: f32 = 12.0;
/// The aim zoom never brings the camera closer to the character than this, in
/// metres. Any closer, the camera goes behind the character's back and into
/// their head, and the crosshair would leave what it was on.
pub const AIM_BOOM_MIN: f32 = 2.0;
/// How far to the side of the character the camera is at least while the
/// player aims, in metres. The character does not cover the crosshair then.
pub const AIM_SHOULDER: f32 = DEFAULT_SHOULDER_OFFSET;

#[derive(Debug, Clone, Copy)]
pub struct Rig {
    pub mode: Mode,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// Current eased over-the-shoulder offset in metres right.
    pub shoulder: f32,
    /// Configured target horizontal shoulder offset in Action Mode (`-1.0..=1.0`).
    pub shoulder_offset: f32,
    /// Configured vertical offset above `EYE_HEIGHT` in Action Mode (metres).
    pub vertical_offset: f32,
    /// The same two offsets for the plain orbit camera, which the other
    /// styles use. SWTOR's own camera has none.
    pub plain_shoulder: f32,
    pub plain_vertical: f32,
    /// Easing rate (per second) for `shoulder` transitions.
    pub shoulder_swap_rate: f32,
    /// The cursor is free (classic, or `ShowCursor` held in action mode).
    pub cursor_free: bool,
    /// The player freed the cursor in action mode with `FreeCursor`, and it
    /// stays free until they press it again or leave action mode.
    pub cursor_released: bool,
    /// How much of the way into the character's head the camera has gone for
    /// the first person view, from 0.0 to 1.0 ([`Rig::go_into_head`]).
    pub into_head: f32,
    /// Where the first person view looks from: how many metres the character's
    /// eyes are to the left of the place [`EYE_HEIGHT`] above the feet, higher
    /// than it, and ahead of it. The camera's yaw says what is left and ahead.
    pub eyes: [f32; 3],
    /// The first person view waits, because the player gets into a taxi or out of
    /// it, or rides in one without a seat.
    pub stays_out: bool,
    /// The player sits in a taxi.
    pub sits: bool,
}

impl Default for Rig {
    fn default() -> Self {
        Rig {
            mode: Mode::Classic,
            yaw: 0.0,
            pitch: -0.38,
            distance: 6.5,
            shoulder: 0.0,
            shoulder_offset: DEFAULT_SHOULDER_OFFSET,
            vertical_offset: DEFAULT_VERTICAL_OFFSET,
            plain_shoulder: 0.0,
            plain_vertical: 0.0,
            shoulder_swap_rate: DEFAULT_SHOULDER_SWAP_RATE,
            cursor_free: true,
            cursor_released: false,
            into_head: 0.0,
            eyes: [0.0; 3],
            stays_out: false,
            sits: false,
        }
    }
}

/// How long the camera takes to get into the character's head, or out of it
/// again, in seconds.
pub const HEAD_SECS: f32 = 0.25;

/// How long the first person view takes to follow a change of the character's
/// pose, such as crouching, in seconds. The steps of a run are much faster, so
/// they hardly move it.
const EYES_CALM_SECS: f32 = 0.3;
/// How long it takes to follow the steps, in seconds. A jolt is softer then.
const EYES_BOB_SECS: f32 = 0.04;
/// The most that the character's steps move the camera to a side, up or down,
/// in metres.
const EYES_BOB_MAX: f32 = 0.08;
/// The camera stays at least this far above the character's feet, in metres.
const EYES_LOWEST: f32 = 0.9;
/// The camera goes no further ahead of the character's feet than this, in
/// metres, so that it cannot get into a wall.
const EYES_AHEAD_MAX: f32 = 0.15;
/// The same while the character looks down and leans ahead for it. A character's
/// feet stay 0.35 metres away from every wall.
const EYES_LEAN_MAX: f32 = 0.27;
/// How far a character who looks down puts the head ahead of the chest, in metres.
/// From right above the neck the camera would look into the clothes.
const LEAN: f32 = 0.2;
/// How far down the character looks when the lean begins, and when it is
/// complete, in radians from straight ahead.
const LEAN_FROM: f32 = 25.0 * std::f32::consts::PI / 180.0;
const LEAN_TO: f32 = 70.0 * std::f32::consts::PI / 180.0;

/// How far the head is ahead of the chest, in metres, while the character looks
/// `down` by so many radians.
pub fn lean_ahead(down: f32) -> f32 {
    let t = ((down - LEAN_FROM) / (LEAN_TO - LEAN_FROM)).clamp(0.0, 1.0);
    LEAN * t * t * (3.0 - 2.0 * t)
}

/// Turns the place of the character's eyes, which moves with every step, into a
/// place for the camera of the first person view.
#[derive(Debug, Clone, Copy, Default)]
pub struct EyeFollow {
    /// The eyes' place with the steps smoothed out, after one pass and after two.
    calm: Option<[[f32; 3]; 2]>,
    /// The eyes' place with the steps still in it.
    steps: [f32; 3],
}

/// What [`EyeFollow`] makes of the eyes' place.
#[derive(Debug, Clone, Copy)]
pub struct EyePlace {
    calm: [f32; 3],
    sway: [f32; 3],
}

impl EyePlace {
    /// The camera's place for a character who walks. It stays over the feet, and
    /// `lean` is how far the head is ahead of the chest ([`lean_ahead`]).
    pub fn on_foot(&self, lean: f32) -> [f32; 3] {
        let ahead = self.calm[2].clamp(0.0, EYES_AHEAD_MAX);
        [
            self.sway[0],
            self.calm[1].max(EYES_LOWEST) + self.sway[1],
            (ahead + lean).min(EYES_LEAN_MAX),
        ]
    }

    /// The camera's place for a character who sits.
    pub fn seated(&self) -> [f32; 3] {
        std::array::from_fn(|i| self.calm[i] + self.sway[i])
    }
}

impl EyeFollow {
    /// Follows the eyes. `eyes` is their place in metres to the left of the feet,
    /// above them and ahead of them. `bob` says how much of the steps' motion the
    /// camera takes: 0 is none of it, and 1 is as much as the character moves.
    pub fn step(&mut self, eyes: [f32; 3], bob: f32, dt: f32) -> EyePlace {
        let toward = |now: &mut [f32; 3], goal: [f32; 3], secs: f32| {
            let share = 1.0 - (-dt.max(0.0) / secs).exp();
            for (now, goal) in now.iter_mut().zip(goal) {
                *now += (goal - *now) * share;
            }
        };
        if self.calm.is_none() {
            self.steps = eyes;
        }
        let [once, twice] = self.calm.get_or_insert([eyes; 2]);
        toward(once, eyes, EYES_CALM_SECS);
        toward(twice, *once, EYES_CALM_SECS);
        toward(&mut self.steps, eyes, EYES_BOB_SECS);
        let calm = *twice;
        let sway = std::array::from_fn(|i| {
            EYES_BOB_MAX * ((self.steps[i] - calm[i]) / EYES_BOB_MAX).tanh() * bob
        });
        EyePlace { calm, sway }
    }
}

/// Orbit pitch limit in radians: SWTOR's camera clamps to `±1.4922565` (`±85.5°`).
pub const PITCH_LIMIT: f32 = 1.4922565;

/// Default maximum vertical camera height samples for focus smoothing.
pub const DEFAULT_MAX_CAMERA_HEIGHT_SAMPLES: usize = 20;
/// Maximum vertical height delta (metres) before focus height snaps.
pub const DEFAULT_MAX_CAMERA_HEIGHT_DIFFERENCE: f32 = 3.0;
/// Upward vertical focus smoothing responsiveness (per second).
pub const DEFAULT_UP_CAMERA_HEIGHT_MODIFIER: f32 = 20.0;
/// Downward vertical focus smoothing responsiveness (per second).
pub const DEFAULT_DOWN_CAMERA_HEIGHT_MODIFIER: f32 = 10.0;
/// Smooth recovery rate (per second) when camera boom extends after clearing a wall.
pub const DEFAULT_BOOM_RETURN_RATE: f32 = 8.0;

/// Smooths the camera focus height across stairs, ramps, and small steps using
/// a ring buffer and asymmetric upward/downward responsiveness.
#[derive(Debug, Clone)]
pub struct HeightSmoother {
    pub max_samples: usize,
    pub max_height_diff: f32,
    pub up_modifier: f32,
    pub down_modifier: f32,
    samples: Vec<f32>,
    cursor: usize,
    current: Option<f32>,
}

impl Default for HeightSmoother {
    fn default() -> Self {
        Self {
            max_samples: DEFAULT_MAX_CAMERA_HEIGHT_SAMPLES,
            max_height_diff: DEFAULT_MAX_CAMERA_HEIGHT_DIFFERENCE,
            up_modifier: DEFAULT_UP_CAMERA_HEIGHT_MODIFIER,
            down_modifier: DEFAULT_DOWN_CAMERA_HEIGHT_MODIFIER,
            samples: Vec::with_capacity(DEFAULT_MAX_CAMERA_HEIGHT_SAMPLES),
            cursor: 0,
            current: None,
        }
    }
}

impl HeightSmoother {
    /// Resets the smoother (e.g. on teleport or area load).
    pub fn reset(&mut self, height: f32) {
        self.samples.clear();
        self.cursor = 0;
        self.current = Some(height);
    }

    /// Advances the smoothed vertical focus height by `dt` seconds toward `target`.
    pub fn update(&mut self, target: f32, dt: f32) -> f32 {
        let Some(cur) = self.current else {
            self.reset(target);
            return target;
        };
        if (target - cur).abs() > self.max_height_diff || dt <= 0.0 {
            self.reset(target);
            return target;
        }
        let cap = self.max_samples.max(1);
        if self.samples.len() < cap {
            self.samples.push(target);
        } else {
            self.samples[self.cursor % cap] = target;
            self.cursor = (self.cursor + 1) % cap;
        }
        let avg = self.samples.iter().sum::<f32>() / self.samples.len() as f32;
        let rate = if avg >= cur {
            self.up_modifier
        } else {
            self.down_modifier
        };
        let k = 1.0 - (-rate.max(0.0) * dt).exp();
        let next = cur + (avg - cur) * k;
        self.current = Some(next);
        next
    }
}

/// Manages camera boom distance with immediate collision pull-in and smooth
/// pull-out recovery once geometry clears.
#[derive(Debug, Clone, Copy)]
pub struct BoomState {
    pub current_distance: f32,
    pub return_rate: f32,
}

impl Default for BoomState {
    fn default() -> Self {
        Self {
            current_distance: 6.5,
            return_rate: DEFAULT_BOOM_RETURN_RATE,
        }
    }
}

impl BoomState {
    /// Updates the rendered boom distance given the collision-clamped `available`
    /// distance and the player's `desired` zoom distance.
    pub fn update(&mut self, desired: f32, available: f32, dt: f32) -> f32 {
        let goal = desired.min(available).max(0.0);
        if goal <= self.current_distance || dt <= 0.0 || self.return_rate <= 0.0 {
            // Pull-in is immediate so the camera never clips geometry.
            self.current_distance = goal;
        } else {
            let k = 1.0 - (-self.return_rate * dt).exp();
            self.current_distance += (goal - self.current_distance) * k;
        }
        self.current_distance
    }
}

/// Smoothly eases temporary FOV kicks (sprint, roll dodge, hitstop) back to base FOV.
#[derive(Debug, Clone, Copy)]
pub struct FovKick {
    pub offset_deg: f32,
    pub ease_secs: f32,
}

impl Default for FovKick {
    fn default() -> Self {
        Self {
            offset_deg: 0.0,
            ease_secs: DEFAULT_FOV_EASE_SECS,
        }
    }
}

impl FovKick {
    /// Advances `offset_deg` toward `target_deg` over `dt` seconds.
    pub fn update(&mut self, target_deg: f32, dt: f32) -> f32 {
        if dt <= 0.0 || self.ease_secs <= 0.0 {
            self.offset_deg = target_deg;
            return self.offset_deg;
        }
        // Rate of 4.0 / ease_secs reaches ~98% of target within ease_secs.
        let rate = 4.0 / self.ease_secs;
        let k = 1.0 - (-rate * dt).exp();
        self.offset_deg += (target_deg - self.offset_deg) * k;
        if (target_deg - self.offset_deg).abs() < 1e-4 {
            self.offset_deg = target_deg;
        }
        self.offset_deg
    }

    /// Returns `base_fov + offset_deg` clamped to `[1.0, FOV_Y_MAX]`.
    pub fn current_fov(&self, base_fov: f32) -> f32 {
        (base_fov + self.offset_deg).clamp(1.0, FOV_Y_MAX)
    }
}

impl Rig {
    pub fn toggle(&mut self) {
        self.mode = match self.mode {
            Mode::Classic => Mode::Action,
            Mode::Action => Mode::Classic,
        };
        self.cursor_free = self.mode == Mode::Classic;
        self.cursor_released = false;
    }

    /// Sets the configured Action Mode horizontal shoulder offset, clamped to `[-1.0, 1.0]`.
    pub fn set_shoulder_offset(&mut self, offset: f32) {
        self.shoulder_offset = offset.clamp(MIN_SHOULDER_OFFSET, MAX_SHOULDER_OFFSET);
    }

    /// Mirrors the Action Mode shoulder offset between right and left shoulder.
    pub fn swap_shoulder(&mut self) {
        self.shoulder_offset = -self
            .shoulder_offset
            .clamp(MIN_SHOULDER_OFFSET, MAX_SHOULDER_OFFSET);
    }

    /// Target horizontal shoulder offset for the current mode.
    pub fn target_shoulder(&self) -> f32 {
        match self.mode {
            Mode::Action => self.shoulder_offset,
            Mode::Classic => self.plain_shoulder,
        }
        .clamp(MIN_SHOULDER_OFFSET, MAX_SHOULDER_OFFSET)
    }

    /// Smoothly eases `shoulder` toward `target_shoulder()` at `shoulder_swap_rate` per second.
    pub fn update_shoulder(&mut self, dt: f32) -> f32 {
        let target = self.target_shoulder();
        if dt <= 0.0 || self.shoulder_swap_rate <= 0.0 {
            self.shoulder = target;
            return self.shoulder;
        }
        let k = 1.0 - (-self.shoulder_swap_rate * dt).exp();
        self.shoulder += (target - self.shoulder) * k;
        if (target - self.shoulder).abs() < 1e-4 {
            self.shoulder = target;
        }
        self.shoulder
    }

    /// Moves the camera sideways to `to` metres and turns it so that the
    /// crosshair stays on the same place. That place is `ahead` metres past the
    /// character along the camera's direction. `share` is how much of the
    /// shoulder offset the camera really has, which is less than 1 with a wall
    /// close behind it.
    pub fn slide_shoulder(&mut self, to: f32, share: f32, ahead: f32) {
        // A place this close would turn the camera too far.
        const NEAREST: f32 = 1.0;
        let (was, now) = (self.shoulder * share, to * share);
        self.shoulder = to;
        if was == now || ahead < NEAREST {
            return;
        }
        let forward = self.forward();
        let (sy, cy) = self.yaw.sin_cos();
        // The place, seen from the point that the camera orbits.
        let place = [
            forward[0] * ahead + cy * was,
            forward[1] * ahead - sy * was,
            forward[2] * ahead,
        ];
        // The new direction, the new offset to its right and the line to the
        // place form a triangle with a right angle.
        let along = place.iter().map(|v| v * v).sum::<f32>() - now * now;
        let flat = along - place[2] * place[2];
        if flat <= 0.0 {
            return;
        }
        let pitch = (place[2] / along.sqrt()).clamp(-1.0, 1.0).asin();
        self.pitch = pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.yaw =
            (place[0].atan2(place[1]) - now.atan2(flat.sqrt())).rem_euclid(std::f32::consts::TAU);
    }

    /// Applies a frame's look. In classic mode the mouse only looks while
    /// `orbit_held`; a gamepad's stick always looks, in either mode.
    pub fn look(&mut self, dx: f32, dy: f32, orbit_held: bool, from_pad: bool) {
        let active = match self.mode {
            Mode::Action => !self.cursor_free,
            Mode::Classic => orbit_held,
        } || from_pad;
        if !active {
            return;
        }
        self.yaw = (self.yaw + dx).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch - dy).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// Where the camera looks, as a unit vector (Z up, yaw 0 along +Y).
    pub fn forward(&self) -> [f32; 3] {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [sy * cp, cy * cp, sp]
    }

    /// Snaps the camera yaw behind `character_yaw` and restores default pitch.
    /// In first person the character then looks straight ahead.
    pub fn reset_behind(&mut self, character_yaw: f32) {
        self.yaw = character_yaw.rem_euclid(std::f32::consts::TAU);
        self.pitch = if self.in_head() { 0.0 } else { -0.38 };
    }

    /// Moves the camera on toward the character's head while `first_person` is
    /// on, and back to its own place while it is off.
    pub fn go_into_head(&mut self, first_person: bool, dt: f32) {
        let step = dt / HEAD_SECS;
        self.into_head = if first_person && !self.stays_out {
            (self.into_head + step).min(1.0)
        } else {
            (self.into_head - step).max(0.0)
        };
    }

    /// Whether the player sees through the character's eyes, or will in a
    /// moment.
    pub fn in_head(&self) -> bool {
        self.into_head > 0.5
    }

    /// [`Self::into_head`] with a soft start and end.
    pub fn head_share(&self) -> f32 {
        let t = self.into_head;
        t * t * (3.0 - 2.0 * t)
    }

    /// The rig as the picture uses it. On the way into the character's head
    /// the distance and the offsets get smaller, and there they are gone. The
    /// rig itself keeps them for the way back. The camera moves to the
    /// character's eyes in the same time.
    pub fn drawn(&self) -> Rig {
        let share = self.head_share();
        let left = 1.0 - share;
        Rig {
            eyes: self.eyes.map(|v| v * share),
            distance: self.distance * left,
            shoulder: self.shoulder * left,
            vertical_offset: self.vertical_offset * left,
            plain_vertical: self.plain_vertical * left,
            ..*self
        }
    }

    /// Whether the character should turn to face the camera's yaw now.
    pub fn character_follows(&self, moving: bool) -> bool {
        self.mode == Mode::Action || moving
    }

    /// Whether the character should turn to face the camera's yaw now, with
    /// the action camera's free orbit out of combat.
    ///
    /// With `free_orbit_ooc` on, the camera orbits freely while the player is
    /// out of combat, has the weapon put away and presses no combat button.
    /// The character then turns only toward where it moves.
    pub fn character_follows_ex(&self, now: FollowState) -> bool {
        match self.mode {
            Mode::Classic => now.moving,
            Mode::Action => {
                !now.free_orbit_ooc || now.in_combat || now.weapon_drawn || now.combat_action
            }
        }
    }
}

/// What [`Rig::character_follows_ex`] looks at. The fields have names
/// because five bools in a row are easy to swap by mistake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FollowState {
    pub moving: bool,
    pub in_combat: bool,
    pub weapon_drawn: bool,
    /// The free orbit option (`Gameplay::action_free_orbit_ooc`).
    pub free_orbit_ooc: bool,
    /// The player blocks, aims or attacks.
    pub combat_action: bool,
}

/// The zoom while the player aims, eased in and out. How far it zooms is the
/// weapon's own ([`FeelValues`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AimZoom {
    /// How far the zoom is in, from 0 to 1.
    pub amount: f32,
    /// What the camera's distance is multiplied by now, if the zoom changed
    /// it. The weapon can change while the player aims, so the scale that was
    /// used is kept and not worked out again.
    pub applied: Option<f32>,
    /// How far the zoom has moved the camera sideways now, in metres right.
    pub side: f32,
}

impl AimZoom {
    /// Moves the zoom on by `dt` seconds. The result depends only on the time
    /// that passed, not on how many frames it took.
    pub fn step(&mut self, aiming: bool, dt: f32) {
        let goal = if aiming { 1.0 } else { 0.0 };
        let left = (self.amount - goal) * (-AIM_ZOOM_RATE * dt.max(0.0)).exp();
        self.amount = if left.abs() < 1e-3 {
            goal
        } else {
            (goal + left).clamp(0.0, 1.0)
        };
    }

    /// Degrees to add to the vertical field of view.
    pub fn fov_offset(&self, f: &FeelValues) -> f32 {
        self.amount * f.aim_fov_offset_deg
    }

    /// What to multiply the camera's distance by. `chosen` is the distance
    /// without the zoom, in metres.
    pub fn boom_scale(&self, f: &FeelValues, chosen: f32) -> f32 {
        let scale = 1.0 + (f.aim_boom_scale - 1.0) * self.amount;
        scale.max((AIM_BOOM_MIN / chosen.max(0.01)).min(1.0))
    }

    /// How far to move the camera sideways, in metres right, so that it is at
    /// least [`AIM_SHOULDER`] to the side at full zoom. `chosen` is the offset
    /// that the player set, and `shoulder` is where the camera is on its way
    /// there without the zoom. A camera in the middle goes to the right.
    pub fn side_for(&self, chosen: f32, shoulder: f32) -> f32 {
        let size = chosen.abs();
        let missing = (AIM_SHOULDER - size).max(0.0);
        // While the camera changes shoulders, this goes through the middle
        // with it.
        let way = if size > 0.01 {
            (shoulder / size).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        self.amount * missing * way
    }
}

/// Stick or keys (x right, y forward, relative to the camera) turned into
/// sim-space directions by the camera's yaw.
pub fn camera_relative(x: f32, y: f32, yaw: f32) -> (f32, f32) {
    let (s, c) = yaw.sin_cos();
    // yaw 0 looks along +y; positive yaw turns toward +x.
    (x * c + y * s, -x * s + y * c)
}

// The frame the viewer draws, in one place: what the occlusion pass judges
// props from, and what `tor occlusion` checks them from, so a report cannot
// describe a frame the run never draws.

/// Height of the point the camera orbits, above the character's feet (restored to `1.6`; SWTOR uses `1.7`).
pub const EYE_HEIGHT: f32 = 1.6;

/// The camera's default vertical field of view, in degrees: SWTOR's camera starts at `50.0`.
pub const FOV_Y: f32 = 50.0;
/// Maximum permitted vertical field of view, in degrees (`pi / 2` rad).
pub const FOV_Y_MAX: f32 = 90.0;

/// The vertical field of view for a horizontal one, both in degrees, in a
/// picture that is `aspect` times as wide as it is high.
pub fn vertical_fov(horizontal: f32, aspect: f32) -> f32 {
    let half = (horizontal.to_radians() / 2.0).tan() / aspect.max(0.1);
    2.0 * half.atan().to_degrees()
}

/// Width over height of the viewer's window when it opens: 16 by 9. The
/// window can be dragged to another shape, which the pass follows; the
/// report has no window, so it judges this one.
pub const ASPECT: f32 = 16.0 / 9.0;

/// The window the viewer opens, in pixels: this wide, and as tall as
/// `ASPECT` makes it, so the window's shape and the report's are one number.
pub const WINDOW_WIDTH: u32 = 1280;
pub const WINDOW_HEIGHT: u32 = (WINDOW_WIDTH as f32 / ASPECT) as u32;

/// Where the orbit camera stands and what it looks at, in `play`'s space
/// (metres, x right, y forward, z up): the character's feet, raised to eye
/// height (plus the mode's vertical offset), are the focus; the camera
/// sits `distance` behind it and `shoulder` to its right.
pub fn orbit(rig: &Rig, feet: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let forward = rig.forward();
    let extra_z = match rig.mode {
        Mode::Action => rig.vertical_offset,
        Mode::Classic => rig.plain_vertical,
    };
    let focus = [feet[0], feet[1], feet[2] + EYE_HEIGHT + extra_z];
    // right = forward × up, with up straight up, flattened: a camera looking
    // straight down still has a right.
    let mut right = [forward[1], -forward[0], 0.0];
    let length = (right[0] * right[0] + right[1] * right[1]).sqrt();
    if length > f32::EPSILON {
        right = [right[0] / length, right[1] / length, 0.0];
    } else {
        right = [0.0; 3];
    }
    let eye = [
        focus[0] - forward[0] * rig.distance + right[0] * rig.shoulder,
        focus[1] - forward[1] * rig.distance + right[1] * rig.shoulder,
        focus[2] - forward[2] * rig.distance,
    ];
    let look = [
        eye[0] + forward[0],
        eye[1] + forward[1],
        eye[2] + forward[2],
    ];
    (eye, look)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weapon_feel::WeaponFeel;

    #[test]
    fn the_camera_goes_into_the_head_and_back_to_its_place() {
        let mut rig = Rig {
            mode: Mode::Action,
            shoulder: 0.5,
            ..Rig::default()
        };
        let own = rig;
        let feet = [1.0, 2.0, 3.0];
        let mut last = own.distance;
        for _ in 0..30 {
            rig.go_into_head(true, 0.01);
            let now = rig.drawn().distance;
            assert!(now <= last);
            last = now;
        }
        assert!(rig.in_head() && last == 0.0);
        let (eye, look) = orbit(&rig.drawn(), feet);
        assert_eq!(eye, [1.0, 2.0, 3.0 + EYE_HEIGHT]);
        let forward = rig.forward();
        for axis in 0..3 {
            assert!((look[axis] - eye[axis] - forward[axis]).abs() < 1e-6);
        }
        // A reset of the camera looks straight ahead there.
        rig.reset_behind(1.0);
        assert_eq!((rig.yaw, rig.pitch), (1.0, 0.0));
        for _ in 0..30 {
            rig.go_into_head(false, 0.01);
        }
        assert_eq!(rig.into_head, 0.0);
        let (back, _) = orbit(&rig.drawn(), feet);
        assert_eq!(back, orbit(&rig, feet).0);
        assert_eq!((rig.distance, rig.shoulder), (own.distance, own.shoulder));
        rig.reset_behind(1.0);
        assert_eq!(rig.pitch, own.pitch);
        // On a taxi ride the camera stays outside.
        rig.stays_out = true;
        rig.go_into_head(true, 1.0);
        assert_eq!(rig.into_head, 0.0);
    }

    /// The camera's places in the first person view while the eyes go through
    /// `eyes`, a place for each moment, for three seconds.
    fn followed(eyes: impl Fn(f32) -> [f32; 3], bob: f32, fps: f32) -> Vec<[f32; 3]> {
        let mut follow = EyeFollow::default();
        (0..(3.0 * fps) as usize)
            .map(|frame| {
                let place = follow.step(eyes(frame as f32 / fps), bob, 1.0 / fps);
                place.on_foot(0.0)
            })
            .collect()
    }

    #[test]
    fn the_head_goes_ahead_only_while_the_character_looks_down() {
        assert_eq!(lean_ahead(-1.0), 0.0);
        assert_eq!(lean_ahead(0.4), 0.0);
        let halfway = lean_ahead((LEAN_FROM + LEAN_TO) / 2.0);
        assert!((halfway - LEAN / 2.0).abs() < 1e-4, "{halfway}");
        assert_eq!(lean_ahead(PITCH_LIMIT), LEAN);
        // Near a wall the camera stops before it.
        let mut follow = EyeFollow::default();
        let eyes = follow.step([0.0, 1.7, 0.14], 0.5, 0.0);
        assert!((eyes.on_foot(0.0)[2] - 0.14).abs() < 1e-5);
        assert_eq!(eyes.on_foot(LEAN)[2], EYES_LEAN_MAX);
    }

    #[test]
    fn a_seat_can_be_low_and_far_from_the_feet() {
        let mut follow = EyeFollow::default();
        for _ in 0..200 {
            follow.step([0.4, 0.6, 1.2], 1.0, 1.0 / 60.0);
        }
        let eyes = follow.step([0.4, 0.6, 1.2], 1.0, 1.0 / 60.0);
        for (at, want) in eyes.seated().into_iter().zip([0.4, 0.6, 1.2]) {
            assert!((at - want).abs() < 1e-3, "{at} {want}");
        }
        assert_eq!(eyes.on_foot(0.0)[1], EYES_LOWEST);
    }

    /// The lowest and the highest place of the last second.
    fn range(places: &[[f32; 3]], axis: usize) -> (f32, f32) {
        let last = places[places.len() * 2 / 3..].iter().map(|at| at[axis]);
        last.fold((f32::MAX, f32::MIN), |(low, high), v| {
            (low.min(v), high.max(v))
        })
    }

    #[test]
    fn the_steps_move_the_first_person_camera_as_much_as_the_player_wants() {
        // A run: three steps a second, and the head leans ahead of the feet.
        let run = |t: f32| {
            let step = t * 3.0 * std::f32::consts::TAU;
            [
                0.1 + 0.02 * (step * 0.5).sin(),
                1.7 + 0.04 * step.sin(),
                0.3,
            ]
        };
        let size = |bob: f32| {
            let (low, high) = range(&followed(run, bob, 60.0), 1);
            (high - low) / 2.0
        };
        assert!(size(0.0) < 0.002, "{}", size(0.0));
        assert!((0.012..0.02).contains(&size(0.5)), "{}", size(0.5));
        assert!((0.024..0.04).contains(&size(1.0)), "{}", size(1.0));
        assert!((size(2.0) - 2.0 * size(1.0)).abs() < 0.005);
        let places = followed(run, 0.5, 60.0);
        let ((left, right), (near, far)) = (range(&places, 0), range(&places, 2));
        assert!(
            left > -0.02 && right < 0.02,
            "over the feet: {left} {right}"
        );
        assert_eq!((near, far), (EYES_AHEAD_MAX, EYES_AHEAD_MAX));
        // It looks the same at every frame rate.
        let (slow, fast) = (followed(run, 1.0, 45.0), followed(run, 1.0, 90.0));
        for (slow, fast) in slow.iter().zip(fast.iter().step_by(2)) {
            assert!((slow[1] - fast[1]).abs() < 0.008, "{slow:?} {fast:?}");
        }
    }

    #[test]
    fn the_first_person_camera_follows_a_crouch_and_does_not_lie_down() {
        // A new pose fades in over a fifth of a second.
        let goes_down = |to: f32| {
            move |t: f32| {
                [
                    0.0,
                    1.7 + (to - 1.7) * ((t - 0.5) / 0.2).clamp(0.0, 1.0),
                    0.1,
                ]
            }
        };
        let low = followed(goes_down(1.1), 0.5, 60.0);
        assert!((low.last().unwrap()[1] - 1.1).abs() < 0.01);
        // No frame moves it by more than a few centimetres.
        let jump = low.windows(2).map(|w| (w[0][1] - w[1][1]).abs());
        assert!(jump.fold(0.0, f32::max) < 0.03);
        let lies = followed(goes_down(0.2), 0.0, 60.0);
        assert!((lies.last().unwrap()[1] - EYES_LOWEST).abs() < 0.01);
    }

    #[test]
    fn the_field_of_view_from_left_to_right_gives_the_one_from_top_to_bottom() {
        assert!((vertical_fov(90.0, 1.0) - 90.0).abs() < 1e-3);
        assert!((vertical_fov(90.0, 1.6) - 64.01).abs() < 0.01);
        assert!((vertical_fov(90.0, 16.0 / 9.0) - 58.72).abs() < 0.01);
    }

    #[test]
    fn modes_differ_in_who_looks() {
        let mut r = Rig::default();
        r.look(0.5, 0.0, false, false);
        assert_eq!(
            r.yaw, 0.0,
            "classic: mouse without a held button doesn't orbit"
        );
        r.look(0.5, 0.0, false, true);
        assert!(r.yaw > 0.0, "a stick always looks");
        r.toggle();
        assert!(!r.cursor_free);
        let before = r.yaw;
        r.look(0.5, 10.0, false, false);
        assert!(r.yaw > before && r.pitch == -PITCH_LIMIT);
    }

    #[test]
    fn shoulder_swap_and_smoothing() {
        let mut r = Rig::default();
        assert_eq!(r.shoulder_offset, DEFAULT_SHOULDER_OFFSET);
        assert_eq!(r.vertical_offset, DEFAULT_VERTICAL_OFFSET);
        assert_eq!(r.target_shoulder(), 0.0);

        r.toggle();
        assert_eq!(r.mode, Mode::Action);
        // Toggle does not snap shoulder immediately.
        assert_eq!(r.shoulder, 0.0);
        assert!((r.target_shoulder() - 0.55).abs() < 1e-6);

        let s1 = r.update_shoulder(0.05);
        assert!(s1 > 0.0 && s1 < 0.55, "eased shoulder: {s1}");

        for _ in 0..50 {
            r.update_shoulder(0.02);
        }
        assert!((r.shoulder - 0.55).abs() < 1e-3);

        r.swap_shoulder();
        assert!((r.target_shoulder() + 0.55).abs() < 1e-6);
        let s2 = r.update_shoulder(0.05);
        assert!(s2 < 0.55 && s2 > -0.55, "easing toward left shoulder: {s2}");
    }

    #[test]
    fn the_plain_camera_has_offsets_of_its_own() {
        let mut r = Rig {
            plain_shoulder: -0.4,
            plain_vertical: 0.3,
            shoulder_swap_rate: 0.0,
            ..Rig::default()
        };
        assert_eq!(r.update_shoulder(0.02), -0.4);
        let (raised, _) = orbit(&r, [0.0; 3]);
        r.plain_vertical = 0.0;
        assert!((raised[2] - orbit(&r, [0.0; 3]).0[2] - 0.3).abs() < 1e-5);
        r.toggle();
        assert_eq!(r.update_shoulder(0.02), DEFAULT_SHOULDER_OFFSET);
    }

    #[test]
    fn the_shoulder_setting_stays_within_a_metre() {
        let mut r = Rig::default();
        r.set_shoulder_offset(2.5);
        assert_eq!(r.shoulder_offset, MAX_SHOULDER_OFFSET);
        r.set_shoulder_offset(-2.5);
        assert_eq!(r.shoulder_offset, MIN_SHOULDER_OFFSET);
    }

    #[test]
    fn the_aim_zoom_is_the_same_at_every_frame_rate() {
        let after = |fps: u32| {
            let mut z = AimZoom::default();
            // A tenth of a second of aiming, then a twentieth without.
            for _ in 0..fps / 10 {
                z.step(true, 1.0 / fps as f32);
            }
            let most = z.amount;
            for _ in 0..fps / 20 {
                z.step(false, 1.0 / fps as f32);
            }
            (most, z.amount)
        };
        let (most, end) = after(20);
        assert!(most > 0.6 && most < 0.8, "{most}");
        assert!(end > 0.0 && end < most, "{end}");
        for fps in [60, 120, 240] {
            let (m, e) = after(fps);
            assert!((m - most).abs() < 1e-3 && (e - end).abs() < 1e-3, "{fps}");
        }
    }

    #[test]
    fn the_aim_zoom_ends_exactly_and_uses_the_weapon() {
        let f = WeaponFeel::Sniper.values();
        let mut z = AimZoom::default();
        assert_eq!((z.fov_offset(&f), z.boom_scale(&f, 6.5)), (0.0, 1.0));
        z.step(true, 0.0);
        assert_eq!(z.amount, 0.0, "no time, no zoom");
        z.step(true, 5.0);
        assert_eq!(z.amount, 1.0);
        assert_eq!(z.fov_offset(&f), f.aim_fov_offset_deg);
        assert!((z.boom_scale(&f, 6.5) - f.aim_boom_scale).abs() < 1e-6);
        z.step(false, 5.0);
        assert_eq!(z.amount, 0.0);
    }

    #[test]
    fn the_aim_zoom_stays_out_of_the_character() {
        let f = WeaponFeel::Sniper.values();
        let mut z = AimZoom::default();
        z.step(true, 5.0);
        for chosen in [2.0, 2.1, 3.0, 12.0] {
            let zoomed = chosen * z.boom_scale(&f, chosen);
            assert!(zoomed > AIM_BOOM_MIN - 1e-4, "{chosen}: {zoomed}");
        }
        // A camera that is closer already stays where it is.
        assert_eq!(z.boom_scale(&f, 1.5), 1.0);
    }

    #[test]
    fn the_aim_zoom_keeps_the_character_off_the_crosshair() {
        let mut z = AimZoom::default();
        assert_eq!(z.side_for(0.2, 0.2), 0.0);
        z.step(true, 5.0);
        for chosen in [0.2, -0.2, 0.55, -1.0] {
            let there = chosen + z.side_for(chosen, chosen);
            assert!(there.abs() > AIM_SHOULDER - 1e-5, "{chosen}: {there}");
            assert_eq!(there > 0.0, chosen > 0.0);
        }
        assert_eq!(z.side_for(0.0, 0.0), AIM_SHOULDER);
        // Changing shoulders starts where the camera is.
        assert_eq!(z.side_for(0.2, 0.2), z.side_for(-0.2, 0.2));
    }

    #[test]
    fn a_sideways_move_leaves_the_crosshair_where_it_was() {
        for (yaw, pitch, share, ahead) in [
            (0.0, 0.0, 1.0, 20.0),
            (2.5, -0.6, 1.0, 5.0),
            (6.2, 0.9, 0.4, 2.0),
        ] {
            let mut r = Rig {
                yaw,
                pitch,
                shoulder: 0.1,
                ..Rig::default()
            };
            r.toggle();
            // The line of sight of a camera that has `share` of its offset.
            let sight = |r: &Rig| {
                let shoulder = r.shoulder * share;
                orbit(&Rig { shoulder, ..*r }, [1.0, 2.0, 3.0]).0
            };
            let (eye, way) = (sight(&r), r.forward());
            let far = r.distance + ahead;
            let place = [0, 1, 2].map(|i| eye[i] + way[i] * far);
            r.slide_shoulder(0.55, share, ahead);
            assert_eq!(r.shoulder, 0.55);
            let (eye, way) = (sight(&r), r.forward());
            let to = [0, 1, 2].map(|i| place[i] - eye[i]);
            let along: f32 = (0..3).map(|i| to[i] * way[i]).sum();
            let off: f32 = (0..3).map(|i| (to[i] - way[i] * along).powi(2)).sum();
            assert!(along > 0.0 && off.sqrt() < 1e-3, "{yaw}: {off}");
        }
    }

    #[test]
    fn fov_kick_eases_and_clamps() {
        let mut fk = FovKick::default();
        assert_eq!(fk.current_fov(FOV_Y), FOV_Y);
        let k1 = fk.update(SPRINT_FOV_KICK_DEG, 0.05);
        assert!(k1 > 0.0 && k1 < SPRINT_FOV_KICK_DEG);
        for _ in 0..20 {
            fk.update(0.0, 0.025);
        }
        assert!(fk.offset_deg.abs() < 0.1);
        fk.offset_deg = 60.0;
        assert_eq!(fk.current_fov(FOV_Y), FOV_Y_MAX);
    }

    #[test]
    fn ooc_free_orbit_respects_combat_and_weapon_state() {
        let idle = FollowState {
            free_orbit_ooc: true,
            ..FollowState::default()
        };
        let mut r = Rig::default();
        assert!(!r.character_follows_ex(idle));
        assert!(r.character_follows_ex(FollowState {
            moving: true,
            ..idle
        }));

        r.toggle();
        assert!(!r.character_follows_ex(idle));
        for now in [
            FollowState {
                in_combat: true,
                ..idle
            },
            FollowState {
                weapon_drawn: true,
                ..idle
            },
            FollowState {
                combat_action: true,
                ..idle
            },
            // With the option off the character always follows.
            FollowState::default(),
        ] {
            assert!(r.character_follows_ex(now), "{now:?}");
        }
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn the_frame_the_viewer_draws_stands_where_the_report_reads_it() {
        // With nothing behind it, the orbit camera stands on the focus, so
        // the eye the report starts from is the viewer's own.
        let rig = Rig {
            distance: 0.0,
            shoulder: 0.0,
            ..Rig::default()
        };
        let (eye, _) = orbit(&rig, [1.0, 2.0, 3.0]);
        assert_eq!(eye, [1.0, 2.0, 3.0 + EYE_HEIGHT]);
    }

    #[test]
    fn action_mode_adds_vertical_offset_classic_does_not() {
        let mut rig = Rig {
            distance: 0.0,
            shoulder: 0.0,
            ..Rig::default()
        };
        let (classic_eye, _) = orbit(&rig, [0.0, 0.0, 0.0]);
        assert_eq!(classic_eye[2], EYE_HEIGHT);

        rig.toggle();
        let (action_eye, _) = orbit(&rig, [0.0, 0.0, 0.0]);
        assert!((action_eye[2] - (EYE_HEIGHT + DEFAULT_VERTICAL_OFFSET)).abs() < 1e-6);
    }
}

#[cfg(test)]
mod orbit_tests {
    use super::*;

    #[test]
    fn the_camera_sits_behind_and_above_the_character() {
        let rig = Rig {
            pitch: 0.0,
            distance: 5.0,
            ..Rig::default()
        };
        let (eye, look) = orbit(&rig, [0.0, 0.0, 0.0]);
        // Facing +y, so behind is -y, and higher than the feet.
        assert!(eye[1] < 0.0, "behind: {eye:?}");
        assert!((eye[2] - EYE_HEIGHT).abs() < 1e-5, "at eye height: {eye:?}");
        assert!(look[1] > eye[1], "looking forward: {look:?}");
        // The feet set the focus, so the camera follows the character.
        let (moved, _) = orbit(&rig, [10.0, 4.0, 0.0]);
        assert!((moved[0] - 10.0).abs() < 1e-5 && (moved[1] - eye[1] - 4.0).abs() < 1e-5);
    }

    #[test]
    fn the_shoulder_offset_is_to_the_camera_right() {
        let rig = Rig {
            pitch: 0.0,
            distance: 0.0,
            shoulder: 0.6,
            ..Rig::default()
        };
        // Facing +y, right is +x.
        let (eye, _) = orbit(&rig, [0.0, 0.0, 0.0]);
        assert!((eye[0] - 0.6).abs() < 1e-5, "{eye:?}");
        // Turned a quarter left (facing +x), right is -y.
        let turned = Rig {
            yaw: std::f32::consts::FRAC_PI_2,
            ..rig
        };
        let (eye, _) = orbit(&turned, [0.0, 0.0, 0.0]);
        assert!(eye[0].abs() < 1e-4, "no offset along x: {eye:?}");
        assert!((eye[1] + 0.6).abs() < 1e-5, "right is -y now: {eye:?}");
    }

    #[test]
    fn height_smoother_eases_small_steps_and_snaps_teleports() {
        let mut s = HeightSmoother::default();
        assert_eq!(s.update(1.0, 0.016), 1.0);
        // Climbing a 0.5 m step eases smoothly rather than snapping in one frame.
        let h1 = s.update(1.5, 0.016);
        assert!(h1 > 1.0 && h1 < 1.5, "eased climb: {h1}");
        // Teleporting > 3.0 m snaps immediately.
        let snapped = s.update(10.0, 0.016);
        assert_eq!(snapped, 10.0);
    }

    #[test]
    fn boom_pulls_in_immediately_and_eases_back_out() {
        let mut boom = BoomState::default();
        // Wall hits at 2.0 m: immediate pull-in.
        assert_eq!(boom.update(8.0, 2.0, 0.016), 2.0);
        // Wall clears to 8.0 m: eases smoothly back out.
        let d1 = boom.update(8.0, 8.0, 0.05);
        assert!(d1 > 2.0 && d1 < 8.0, "eased pull-out: {d1}");
    }
}
