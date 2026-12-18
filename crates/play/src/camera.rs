//! Camera modes. The renderer reads `Rig` each frame; switching mode keeps
//! the camera where it is, so the toggle never jumps.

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

#[derive(Debug, Clone, Copy)]
pub struct Rig {
    pub mode: Mode,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// Over-the-shoulder offset in the action camera (metres right).
    pub shoulder: f32,
    /// The cursor is free (classic, or `ShowCursor` held in action mode).
    pub cursor_free: bool,
    /// The player freed the cursor in action mode with `FreeCursor`, and it
    /// stays free until they press it again or leave action mode.
    pub cursor_released: bool,
}

impl Default for Rig {
    fn default() -> Self {
        Rig {
            mode: Mode::Classic,
            yaw: 0.0,
            pitch: -0.38,
            distance: 6.5,
            shoulder: 0.0,
            cursor_free: true,
            cursor_released: false,
        }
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

impl Rig {
    pub fn toggle(&mut self) {
        self.mode = match self.mode {
            Mode::Classic => Mode::Action,
            Mode::Action => Mode::Classic,
        };
        self.cursor_free = self.mode == Mode::Classic;
        self.cursor_released = false;
        self.shoulder = if self.mode == Mode::Action { 0.6 } else { 0.0 };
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
    pub fn reset_behind(&mut self, character_yaw: f32) {
        self.yaw = character_yaw.rem_euclid(std::f32::consts::TAU);
        self.pitch = -0.38;
    }

    /// Whether the character should turn to face the camera's yaw now.
    pub fn character_follows(&self, moving: bool) -> bool {
        self.mode == Mode::Action || moving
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
/// height, are the focus; the camera sits `distance` behind it and
/// `shoulder` to its right. The renderer only has to turn this into its own
/// axes, so the camera's maths is tested without one.
pub fn orbit(rig: &Rig, feet: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let forward = rig.forward();
    let focus = [feet[0], feet[1], feet[2] + EYE_HEIGHT];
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
