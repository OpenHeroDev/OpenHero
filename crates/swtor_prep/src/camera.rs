//! SWTOR's conversation stages as KJK's conversation cameras.
//!
//! A SWTOR stage (`stg.*`) holds camera marks and actor marks, each relative
//! to the stage's own origin. A line's "Set Camera CAMn" cuts to a mark;
//! "Move Camera To Mark CAMm" pans to another over some seconds.
//!
//! KJK films a conversation line in one of two ways that fit
//! (`docs/DIALOGUE.md`, "Camera"):
//!
//! - **A placed camera**: an entry of the area GIT's `CameraList`
//!   (`asset_odyssey::module::Camera`), named by a line of `CameraAngle` 6
//!   through its `CameraID`. KJK aims it as `play_view::placed_shot` does:
//!   forward is `orientation · (0, sin p, −cos p)` for pitch `p` (0 looks
//!   straight down, 90 level), from `position + height · Z`, its
//!   `FieldOfView` the vertical one. It cannot roll. [`placed_camera`]
//!   makes one from a mark.
//! - **An animated camera**: the DLG's `CameraModel`, whose `camerahook`
//!   plays the clip a line's `CameraAnimation` names (1200 up: `cut001w`
//!   up, `fmt_odyssey::dlg::cut_clip`). The model stands at the area's
//!   origin; the camera looks down the hook's −Z with +Y up, and keeps its
//!   roll. [`move_clip`] makes the keys of a pan between two marks;
//!   [`hold_clip`] a still shot that keeps a mark's roll.
//!
//! Both need the stage's origin in the area. The client archives do not
//! ship SWTOR's server spawn definitions, so [`stage_origin`] works it out:
//! the actor mark of a creature whose place in the area is known (C2-N2's
//! NPC1), undone from that creature's spawn.
//!
//! Spaces: "SWTOR space" is the stage's own axes and units as the decoder
//! reads them; "game space" is KJK's (metres, Z up, a KOTOR body facing
//! its +Y). [`Frame`] maps one to the other; [`Euler`] says how a mark's
//! three angles turn it. Use the same mapping the room loader already uses
//! for the ship's rooms, so marks land in the same space as the rooms.

use crate::math::{Quat, Transform, V3};

/// How SWTOR-space vectors appear in game space: the game-space image of
/// each SWTOR unit axis, and the metres per SWTOR unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: V3,
    pub y: V3,
    pub z: V3,
    /// Metres per SWTOR unit.
    pub scale: f32,
}

impl Frame {
    /// SWTOR space is game space.
    pub const IDENTITY: Frame = Frame {
        x: V3::X,
        y: V3::Y,
        z: V3::Z,
        scale: 1.0,
    };

    /// A right-handed Y-up space in metres: SWTOR (x, y, z) is game
    /// (x, −z, y). [verify] against the room loader's own mapping.
    pub const Y_UP: Frame = Frame {
        x: V3::X,
        y: V3::Z,
        z: V3::new(0.0, -1.0, 0.0),
        scale: 1.0,
    };

    /// A SWTOR-space point in game space.
    pub fn point(&self, p: V3) -> V3 {
        self.direction_raw(p) * self.scale
    }

    /// A SWTOR-space direction in game space, at length 1 (zero stays
    /// zero).
    pub fn direction(&self, d: V3) -> V3 {
        self.direction_raw(d).normalized().unwrap_or(V3::ZERO)
    }

    fn direction_raw(&self, d: V3) -> V3 {
        self.x * d.x + self.y * d.y + self.z * d.z
    }
}

/// How a mark's (pitch, yaw, roll) in degrees turn it, in SWTOR space.
///
/// At zero angles a mark looks along `forward` with `up` its top (both
/// SWTOR-space). The turns are yaw about `up`, pitch about the mark's
/// right (`forward × up`) and roll about its forward, in `order` (yaw,
/// pitch, roll by default). With every sign
/// `1.0`: a positive yaw turns forward toward −right (to the left, seen
/// from above with `up` towards the eye), a positive pitch tips forward
/// toward up (looking up), and a positive roll tips up toward right.
/// [verify] every field against a mark whose shot is known (a screenshot).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Euler {
    pub forward: V3,
    pub up: V3,
    pub yaw_sign: f32,
    pub pitch_sign: f32,
    pub roll_sign: f32,
    /// The order the three turns are made in (each about the axes the
    /// turns before it moved).
    pub order: Order,
}

/// The order of a mark's three turns, first to last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    YawPitchRoll,
    YawRollPitch,
    PitchYawRoll,
    PitchRollYaw,
    RollYawPitch,
    RollPitchYaw,
}

impl Order {
    pub const ALL: [Order; 6] = [
        Order::YawPitchRoll,
        Order::YawRollPitch,
        Order::PitchYawRoll,
        Order::PitchRollYaw,
        Order::RollYawPitch,
        Order::RollPitchYaw,
    ];
}

impl Euler {
    /// A Y-up guess: forward +Z, up +Y, every sign positive. [verify]
    pub const Y_UP_FORWARD_Z: Euler = Euler {
        forward: V3::Z,
        up: V3::Y,
        yaw_sign: 1.0,
        pitch_sign: 1.0,
        roll_sign: 1.0,
        order: Order::YawPitchRoll,
    };

    /// The rotation that takes a zero-angle mark to one turned by `angles`
    /// (pitch, yaw, roll in degrees), in SWTOR space.
    pub fn rotation(&self, [pitch, yaw, roll]: [f32; 3]) -> Quat {
        let forward = self.forward.normalized().unwrap_or(V3::Z);
        let up = self.up.normalized().unwrap_or(V3::Y);
        let right = forward.cross(up);
        let yawed = Quat::from_axis_degrees(up, yaw * self.yaw_sign);
        let pitched = Quat::from_axis_degrees(right, pitch * self.pitch_sign);
        let rolled = Quat::from_axis_degrees(forward, roll * self.roll_sign);
        // Intrinsic turns: each later turn is about the axes the earlier
        // ones moved, which in a product means it stands to the right.
        let (a, b, c) = match self.order {
            Order::YawPitchRoll => (yawed, pitched, rolled),
            Order::YawRollPitch => (yawed, rolled, pitched),
            Order::PitchYawRoll => (pitched, yawed, rolled),
            Order::PitchRollYaw => (pitched, rolled, yawed),
            Order::RollYawPitch => (rolled, yawed, pitched),
            Order::RollPitchYaw => (rolled, pitched, yawed),
        };
        (a * b * c).normalized()
    }

    /// Where a mark turned by `angles` looks, and its top, in SWTOR space.
    pub fn aim(&self, angles: [f32; 3]) -> (V3, V3) {
        let rotation = self.rotation(angles);
        let forward = self.forward.normalized().unwrap_or(V3::Z);
        let up = self.up.normalized().unwrap_or(V3::Y);
        (rotation.rotate(forward), rotation.rotate(up))
    }
}

/// Which way a mark's field of view is measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FovAxis {
    /// Top to bottom of the picture, as KJK's placed cameras take it.
    Vertical,
    /// Side to side, for a picture `aspect` (width ÷ height) wide.
    Horizontal { aspect: f32 },
}

impl FovAxis {
    /// `degrees` measured this way, as the vertical field of view KJK
    /// takes.
    pub fn vertical(self, degrees: f32) -> f32 {
        match self {
            FovAxis::Vertical => degrees,
            FovAxis::Horizontal { aspect } => {
                let half = (degrees.to_radians() * 0.5).tan() / aspect.max(1e-3);
                (half.atan() * 2.0).to_degrees()
            }
        }
    }
}

/// The conventions every conversion here takes, in one place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conventions {
    pub frame: Frame,
    pub euler: Euler,
    pub fov: FovAxis,
    /// The direction a SWTOR body faces at a yaw of 0, in SWTOR space
    /// (actor marks): usually the same as `euler.forward`. [verify]
    pub actor_forward: V3,
}

impl Conventions {
    /// Every guess together: Y-up metres, forward +Z, a vertical field of
    /// view. [verify] each; the tests show which way each one turns a shot.
    pub const GUESS: Conventions = Conventions {
        frame: Frame::Y_UP,
        euler: Euler::Y_UP_FORWARD_Z,
        fov: FovAxis::Vertical,
        actor_forward: V3::Z,
    };
}

/// A camera mark as the stage record holds it (`stg.*`, the camera map:
/// `CAM1`, `CAM2`, ...): stage-relative, in SWTOR space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraMark {
    pub position: V3,
    /// (pitch, yaw, roll) in degrees.
    pub angles: [f32; 3],
    /// Its field of view in degrees, measured as `Conventions::fov` says.
    pub field_of_view: f32,
}

/// An actor mark (`NPC1`, `PC1`, ...): stage-relative, in SWTOR space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActorMark {
    pub position: V3,
    /// (pitch, yaw, roll) in degrees; actors normally carry a yaw only.
    pub angles: [f32; 3],
}

/// A body's place in the area, in game space: where its soles stand and
/// the way it faces (any length but zero; only its level part counts).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub position: V3,
    pub facing: V3,
}

/// The turn about Z that takes a KOTOR body's +Y to `facing`'s level part
/// (none for a facing straight up or down).
pub fn heading(facing: V3) -> Quat {
    let level = V3::new(facing.x, facing.y, 0.0);
    match level.normalized() {
        Some(f) => Quat::from_axis_degrees(V3::Z, (-f.x).atan2(f.y).to_degrees()),
        None => Quat::IDENTITY,
    }
}

/// An actor mark as a transform in game axes, still relative to the stage:
/// its place, and the heading of the way it faces.
pub fn actor_mark_local(mark: &ActorMark, conventions: &Conventions) -> Transform {
    let rotation = conventions.euler.rotation(mark.angles);
    let facing = conventions
        .frame
        .direction(rotation.rotate(conventions.actor_forward));
    Transform::new(conventions.frame.point(mark.position), heading(facing))
}

/// The stage's origin in the area: the transform that takes stage-relative
/// game-axis points into the area. It is the known body's placement with
/// its actor mark undone, so that body's mark lands exactly on its
/// placement and every other mark keeps its offset from it. The origin is
/// level (a turn about Z only), as the marks' headings are.
pub fn stage_origin(known: &Placement, mark: &ActorMark, conventions: &Conventions) -> Transform {
    let placed = Transform::new(known.position, heading(known.facing));
    placed.then(actor_mark_local(mark, conventions).inverse())
}

/// Where an actor mark puts its body in the area: its soles' place and
/// the way it faces (game space).
pub fn place_actor(origin: &Transform, mark: &ActorMark, conventions: &Conventions) -> Placement {
    let world = origin.then(actor_mark_local(mark, conventions));
    Placement {
        position: world.translation,
        facing: world.rotation.rotate(V3::Y),
    }
}

/// A camera's eye and turn in game space, as an animated camera's hook
/// takes it: it looks down its own −Z, with +Y its top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraPose {
    pub eye: V3,
    pub rotation: Quat,
    /// Vertical field of view, degrees.
    pub field_of_view: f32,
}

impl CameraPose {
    pub fn forward(&self) -> V3 {
        self.rotation.rotate(-V3::Z)
    }

    pub fn up(&self) -> V3 {
        self.rotation.rotate(V3::Y)
    }
}

/// The hook turn that looks along `forward` with `up` its top (`up` is
/// squared to `forward`; a `up` along `forward` takes Z, else Y).
pub fn hook_rotation(forward: V3, up: V3) -> Quat {
    let forward = forward.normalized().unwrap_or(V3::Y);
    let square = |u: V3| (u - forward * u.dot(forward)).normalized();
    let up = square(up)
        .or_else(|| square(V3::Z))
        .or_else(|| square(V3::Y))
        .unwrap_or(V3::Z);
    // Columns: the hook's x is the right (forward × up), y is up, z is
    // backward (−forward), so that x × y = z.
    Quat::from_columns(forward.cross(up), up, -forward)
}

/// A camera mark in the area (game space), with its true roll.
pub fn camera_pose(origin: &Transform, mark: &CameraMark, conventions: &Conventions) -> CameraPose {
    let (forward, up) = conventions.euler.aim(mark.angles);
    let forward = origin.rotation.rotate(conventions.frame.direction(forward));
    let up = origin.rotation.rotate(conventions.frame.direction(up));
    CameraPose {
        eye: origin.apply(conventions.frame.point(mark.position)),
        rotation: hook_rotation(forward, up),
        field_of_view: conventions.fov.vertical(mark.field_of_view),
    }
}

/// How far `pose` is rolled, in degrees: the turn about its forward from
/// a level camera's top (the one with no roll) to its own. A placed camera
/// drops it; past a few degrees, film the mark with [`hold_clip`] instead.
/// Zero for a camera looking straight up or down.
pub fn roll_of(pose: &CameraPose) -> f32 {
    let forward = pose.forward();
    let Some(level_up) = (V3::Z - forward * V3::Z.dot(forward)).normalized() else {
        return 0.0;
    };
    let up = pose.up();
    level_up
        .cross(up)
        .dot(forward)
        .atan2(level_up.dot(up))
        .to_degrees()
}

/// A KOTOR placed camera: one entry of the area GIT's `CameraList`, in the
/// fields and order `asset_odyssey::module::Camera` reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedCamera {
    /// `CameraID`, which a line of `CameraAngle` 6 names.
    pub id: i32,
    pub position: [f32; 3],
    /// (w, x, y, z), as the GIT stores it: a turn about Z.
    pub orientation: [f32; 4],
    /// Degrees: 0 looks straight down, 90 level, past 90 up.
    pub pitch: f32,
    /// Vertical, degrees.
    pub field_of_view: f32,
    /// Added to `position`'s Z.
    pub height: f32,
}

/// The way KJK aims a placed camera (`play_view::placed_shot`).
pub fn kotor_forward(camera: &PlacedCamera) -> V3 {
    let [w, x, y, z] = camera.orientation;
    let pitch = camera.pitch.to_radians();
    Quat { x, y, z, w }
        .normalized()
        .rotate(V3::new(0.0, pitch.sin(), -pitch.cos()))
}

/// A camera in the area as a KOTOR placed camera, and the roll it drops
/// (degrees, [`roll_of`]).
pub fn placed_from_pose(id: i32, pose: &CameraPose) -> (PlacedCamera, f32) {
    let forward = pose.forward();
    let pitch = (-forward.z).clamp(-1.0, 1.0).acos().to_degrees();
    // The turn about Z: from the level part of where it looks, else (a
    // camera straight down or up) from where its top points.
    let turn = match V3::new(forward.x, forward.y, 0.0).normalized() {
        Some(_) => heading(forward),
        None => heading(pose.up() * forward.z.signum() * -1.0),
    };
    let camera = PlacedCamera {
        id,
        position: pose.eye.to_array(),
        orientation: turn.to_wxyz(),
        pitch,
        field_of_view: pose.field_of_view,
        height: 0.0,
    };
    (camera, roll_of(pose))
}

/// A camera mark as a KOTOR placed camera, and the roll it drops.
pub fn placed_camera(
    id: i32,
    origin: &Transform,
    mark: &CameraMark,
    conventions: &Conventions,
) -> (PlacedCamera, f32) {
    placed_from_pose(id, &camera_pose(origin, mark, conventions))
}

/// What a camera has in focus, in the stage's units of ten metres.
///
/// Everything at `depth` is sharp. The blur grows evenly in front of it and
/// beyond it, and it is strongest `near` in front and `far` beyond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Focus {
    /// How far in front of `depth` the blur reaches its strongest.
    pub near: f32,
    /// How far beyond `depth` the blur reaches its strongest.
    pub far: f32,
    /// The distance along the view that is sharp.
    pub depth: f32,
    /// The strongest blur, from [`Focus::BLUR_MIN`] to [`Focus::BLUR_MAX`].
    pub blur: f32,
}

impl Focus {
    pub const BLUR_MIN: f32 = 0.1;
    pub const BLUR_MAX: f32 = 0.935;

    /// The four values, kept within the limits the game keeps them in.
    pub fn new(near: f32, far: f32, depth: f32, blur: f32) -> Focus {
        Focus {
            near: near.max(0.0),
            far: far.max(0.0),
            depth: if depth.is_finite() { depth } else { 0.0 },
            blur: if blur.is_finite() {
                blur.clamp(Focus::BLUR_MIN, Focus::BLUR_MAX)
            } else {
                Focus::BLUR_MIN
            },
        }
    }

    /// The focus a stage's camera mark holds, and the seconds it takes to
    /// get there.
    pub fn of_mark(mark: &fmt_swtor::stg::DepthOfField) -> (Focus, f32) {
        let focus = Focus::new(mark.near, mark.far, mark.focus, mark.blur);
        (focus, mark.seconds.max(0.0))
    }

    /// How blurred something `distance` along the view is: 0 for sharp, up
    /// to `blur`. The renderer's shader does the same sum for each pixel.
    pub fn amount(&self, distance: f32) -> f32 {
        let past = distance - self.depth;
        let share = |by: f32, range: f32| (by / range.max(1e-5)).clamp(0.0, 1.0);
        (share(past, self.far) + share(-past, self.near)) * self.blur
    }

    fn toward(self, to: Focus, share: f32) -> Focus {
        let mix = |a: f32, b: f32| a + (b - a) * share;
        Focus {
            near: mix(self.near, to.near),
            far: mix(self.far, to.far),
            depth: mix(self.depth, to.depth),
            blur: mix(self.blur, to.blur),
        }
    }
}

/// A focus on its way to another one, at an even pace.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusPull {
    now: Focus,
    to: Focus,
    /// Seconds left until `now` is `to`.
    left: f32,
}

impl FocusPull {
    /// A focus that stands still.
    pub fn at(focus: Focus) -> FocusPull {
        FocusPull {
            now: focus,
            to: focus,
            left: 0.0,
        }
    }

    /// Moves on to `to` from wherever the focus is now, over `seconds`. With
    /// no time it is there at once.
    pub fn pull(&mut self, to: Focus, seconds: f32) {
        self.to = to;
        self.left = seconds.max(0.0);
        if self.left <= 0.0 {
            self.now = to;
        }
    }

    pub fn step(&mut self, dt: f32) {
        if self.left <= 0.0 || dt <= 0.0 {
            return;
        }
        if dt >= self.left {
            self.now = self.to;
            self.left = 0.0;
        } else {
            self.now = self.now.toward(self.to, dt / self.left);
            self.left -= dt;
        }
    }

    /// Puts the focus where it is going at once.
    pub fn finish(&mut self) {
        self.now = self.to;
        self.left = 0.0;
    }

    pub fn now(&self) -> Focus {
        self.now
    }
}

/// How a pan moves from one mark to the next over its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Easing {
    /// At an even pace.
    Linear,
    /// Starting and stopping gently (smoothstep). [verify] which SWTOR's
    /// moves do, against the game.
    Smooth,
}

impl Easing {
    fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::Smooth => t * t * (3.0 - 2.0 * t),
        }
    }
}

/// One clip of a generated camera model: what a line's `CameraAnimation`
/// names, and its keys on the model's `camerahook` in the shape of
/// `asset_odyssey::anim::NodeTrack` (position keys are offsets from the
/// hook's rest place; with the hook resting at the model's origin, which
/// stands at the area's, they are area positions).
#[derive(Debug, Clone, PartialEq)]
pub struct CameraClip {
    /// `cut%03dw`, as `fmt_odyssey::dlg::cut_clip` names `camera_animation`.
    pub name: String,
    /// The line's `CameraAnimation`.
    pub camera_animation: u16,
    /// Seconds.
    pub length: f32,
    /// (seconds, position).
    pub positions: Vec<(f32, [f32; 3])>,
    /// (seconds, rotation as x, y, z, w).
    pub orientations: Vec<(f32, [f32; 4])>,
    /// The line's `CamFieldOfView` (vertical degrees). A line has one, so a
    /// pan between marks of different fields of view keeps the first's.
    pub field_of_view: f32,
}

/// The `CameraAnimation` values a generated camera model may use, in order,
/// with the clip each names: 1200 up (`cut001w` up), leaving out the two
/// that `cut_clip` sends to the same clip (1228 and 1238 both name
/// `cut039w`, and no number names `cut029w`). 126 in all.
pub fn clip_numbers() -> impl Iterator<Item = (u16, String)> {
    (0u16..128)
        .filter(|n| *n != 28 && *n != 38)
        .map(|n| (1200 + n, format!("cut{:03}w", n + 1)))
}

/// The `index`th clip number and name of [`clip_numbers`] (from 0); `None`
/// past the 126th.
pub fn clip_number(index: usize) -> Option<(u16, String)> {
    clip_numbers().nth(index)
}

/// The keys of a pan from `from` to `to` over `seconds`, `keys_per_second`
/// keys a second (at least the two ends): positions blended in a straight
/// line, turns the short way round. `None` past the last clip number.
pub fn move_clip(
    index: usize,
    from: &CameraPose,
    to: &CameraPose,
    seconds: f32,
    easing: Easing,
    keys_per_second: f32,
) -> Option<CameraClip> {
    let (camera_animation, name) = clip_number(index)?;
    let seconds = seconds.max(0.0);
    let steps = ((seconds * keys_per_second.max(1.0)).ceil() as usize).max(1);
    let mut positions = Vec::with_capacity(steps + 1);
    let mut orientations = Vec::with_capacity(steps + 1);
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let eased = easing.at(t);
        let time = seconds * t;
        positions.push((time, from.eye.lerp(to.eye, eased).to_array()));
        orientations.push((time, from.rotation.slerp(to.rotation, eased).to_xyzw()));
    }
    Some(CameraClip {
        name,
        camera_animation,
        length: seconds,
        positions,
        orientations,
        field_of_view: from.field_of_view,
    })
}

/// A pan from one camera mark to the next, as a line's "Move Camera To
/// Mark CAMm" plays it: both marks filmed in the area ([`camera_pose`]),
/// then [`move_clip`]'s keys. `None` past the last clip number.
#[allow(clippy::too_many_arguments)]
pub fn move_between(
    index: usize,
    origin: &Transform,
    from: &CameraMark,
    to: &CameraMark,
    conventions: &Conventions,
    seconds: f32,
    easing: Easing,
    keys_per_second: f32,
) -> Option<CameraClip> {
    let a = camera_pose(origin, from, conventions);
    let b = camera_pose(origin, to, conventions);
    move_clip(index, &a, &b, seconds, easing, keys_per_second)
}

/// A still shot as a clip (one key, held), for a mark a placed camera
/// cannot film because of its roll.
pub fn hold_clip(index: usize, pose: &CameraPose) -> Option<CameraClip> {
    let (camera_animation, name) = clip_number(index)?;
    Some(CameraClip {
        name,
        camera_animation,
        length: 0.0,
        positions: vec![(0.0, pose.eye.to_array())],
        orientations: vec![(0.0, pose.rotation.to_xyzw())],
        field_of_view: pose.field_of_view,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{close, close_v3};

    const EPS: f32 = 1e-4;

    fn plain() -> Conventions {
        Conventions {
            frame: Frame::IDENTITY,
            euler: Euler {
                forward: V3::Y,
                up: V3::Z,
                yaw_sign: 1.0,
                pitch_sign: 1.0,
                roll_sign: 1.0,
                order: Order::YawPitchRoll,
            },
            fov: FovAxis::Vertical,
            actor_forward: V3::Y,
        }
    }

    #[test]
    fn the_blur_grows_on_both_sides_of_the_focus() {
        let f = Focus::new(0.1, 1.0, 0.5, 0.4);
        assert_eq!(f.amount(0.5), 0.0);
        assert!(close(f.amount(1.0), 0.2, EPS));
        assert!(close(f.amount(9.0), 0.4, EPS));
        assert!(close(f.amount(0.45), 0.2, 1e-3));
        assert!(close(f.amount(0.0), 0.4, EPS));
        // A range of nothing blurs that side fully at once.
        let hard = Focus::new(0.0, 1.0, 0.5, 0.4);
        assert!(close(hard.amount(0.49), 0.4, EPS));
        assert_eq!(hard.amount(0.5), 0.0);
        // The game's limits.
        let odd = Focus::new(-1.0, f32::NAN, f32::NAN, 1.0);
        assert_eq!((odd.near, odd.far, odd.depth), (0.0, 0.0, 0.0));
        assert_eq!(odd.blur, Focus::BLUR_MAX);
        assert_eq!(Focus::new(0.1, 1.0, 0.5, 0.0).blur, Focus::BLUR_MIN);
    }

    #[test]
    fn a_focus_pull_moves_evenly_and_starts_again_from_where_it_is() {
        let a = Focus::new(0.1, 1.0, 1.0, 0.5);
        let b = Focus::new(0.3, 3.0, 3.0, 0.5);
        let mut pull = FocusPull::at(a);
        pull.pull(b, 2.0);
        assert_eq!(pull.now(), a);
        pull.step(0.5);
        assert!(close(pull.now().depth, 1.5, EPS));
        pull.step(0.5);
        assert!(close(pull.now().depth, 2.0, EPS));
        assert!(close(pull.now().far, 2.0, EPS));
        pull.pull(a, 1.0);
        pull.step(0.5);
        assert!(close(pull.now().depth, 1.5, EPS));
        pull.step(5.0);
        assert_eq!(pull.now(), a);
        pull.pull(b, 0.0);
        assert_eq!(pull.now(), b);
        pull.pull(a, 2.0);
        pull.finish();
        assert_eq!(pull.now(), a);
        pull.step(1.0);
        assert_eq!(pull.now(), a);
    }

    #[test]
    fn y_up_frame_is_a_proper_rotation() {
        let f = Frame::Y_UP;
        assert!(close(f.x.cross(f.y).dot(f.z), 1.0, EPS));
        assert!(close_v3(
            f.point(V3::new(1.0, 2.0, 3.0)),
            V3::new(1.0, -3.0, 2.0),
            EPS
        ));
    }

    #[test]
    fn euler_signs_turn_as_documented() {
        let e = plain().euler;
        // Positive pitch looks up.
        let (forward, _) = e.aim([30.0, 0.0, 0.0]);
        assert!(forward.z > 0.4);
        // Positive yaw turns left: from +Y toward −X when Z is up.
        let (forward, _) = e.aim([0.0, 90.0, 0.0]);
        assert!(close_v3(forward, -V3::X, EPS));
        // Positive roll tips the top toward the right (+X when looking
        // along +Y with Z up).
        let (_, up) = e.aim([0.0, 0.0, 90.0]);
        assert!(close_v3(up, V3::X, EPS));
    }

    #[test]
    fn horizontal_fov_narrows_for_a_wide_picture() {
        let vertical = FovAxis::Horizontal { aspect: 16.0 / 9.0 }.vertical(25.0);
        assert!(close(vertical, 14.2, 0.1), "{vertical}");
        assert!(close(FovAxis::Vertical.vertical(25.0), 25.0, EPS));
    }

    #[test]
    fn known_body_lands_on_its_own_spawn() {
        let c = Conventions::GUESS;
        let spawn = Placement {
            position: V3::new(12.0, -4.0, 0.5),
            facing: V3::new(1.0, 1.0, 0.0),
        };
        let npc1 = ActorMark {
            position: V3::new(0.8, 0.0, -2.5),
            angles: [0.0, 40.0, 0.0],
        };
        let origin = stage_origin(&spawn, &npc1, &c);
        let placed = place_actor(&origin, &npc1, &c);
        assert!(close_v3(placed.position, spawn.position, EPS));
        assert!(heading(placed.facing).same_turn(heading(spawn.facing), 1e-5));
    }

    #[test]
    fn other_marks_keep_their_offset_from_the_known_one() {
        let c = plain();
        // The known body at the area's (10, 0, 0), facing −X (a quarter turn
        // left of +Y). Its mark is at the stage's origin facing +Y.
        let spawn = Placement {
            position: V3::new(10.0, 0.0, 0.0),
            facing: -V3::X,
        };
        let npc1 = ActorMark {
            position: V3::ZERO,
            angles: [0.0; 3],
        };
        let origin = stage_origin(&spawn, &npc1, &c);
        // A mark 3 m ahead of NPC1 in the stage lands 3 m ahead of the body.
        let pc1 = ActorMark {
            position: V3::new(0.0, 3.0, 0.0),
            angles: [0.0, 180.0, 0.0],
        };
        let placed = place_actor(&origin, &pc1, &c);
        assert!(close_v3(placed.position, V3::new(7.0, 0.0, 0.0), EPS));
        // Turned round, it faces the body: +X.
        assert!(close_v3(placed.facing, V3::X, EPS));
    }

    #[test]
    fn placed_camera_aims_where_kjk_will_film() {
        let c = plain();
        for angles in [
            [0.0, 0.0, 0.0],
            [-15.0, 30.0, 0.0],
            [10.0, -120.0, 0.0],
            [-80.0, 200.0, 0.0],
        ] {
            let mark = CameraMark {
                position: V3::new(1.0, 2.0, 1.6),
                angles,
                field_of_view: 20.0,
            };
            let pose = camera_pose(&Transform::IDENTITY, &mark, &c);
            let (camera, roll) = placed_camera(7, &Transform::IDENTITY, &mark, &c);
            assert!(
                close_v3(kotor_forward(&camera), pose.forward(), 1e-4),
                "{angles:?}"
            );
            assert!(close(roll, 0.0, 1e-3), "{angles:?}: {roll}");
            assert_eq!(camera.id, 7);
            assert_eq!(camera.position, [1.0, 2.0, 1.6]);
        }
    }

    #[test]
    fn level_camera_has_pitch_90() {
        let c = plain();
        let mark = CameraMark {
            position: V3::ZERO,
            angles: [0.0; 3],
            field_of_view: 20.0,
        };
        let (camera, _) = placed_camera(1, &Transform::IDENTITY, &mark, &c);
        assert!(close(camera.pitch, 90.0, 1e-3));
        // Looking along +Y needs no turn.
        assert!(close(camera.orientation[0].abs(), 1.0, 1e-5));
    }

    #[test]
    fn camera_straight_down_still_aims_down() {
        let c = plain();
        let mark = CameraMark {
            position: V3::ZERO,
            angles: [-90.0, 35.0, 0.0],
            field_of_view: 20.0,
        };
        let (camera, _) = placed_camera(1, &Transform::IDENTITY, &mark, &c);
        assert!(close(camera.pitch, 0.0, 1e-2));
        assert!(close_v3(kotor_forward(&camera), -V3::Z, 1e-3));
    }

    #[test]
    fn roll_is_reported() {
        let c = plain();
        let mark = CameraMark {
            position: V3::ZERO,
            angles: [5.0, 10.0, 12.0],
            field_of_view: 20.0,
        };
        let (_, roll) = placed_camera(1, &Transform::IDENTITY, &mark, &c);
        assert!(close(roll, 12.0, 1e-2), "{roll}");
    }

    #[test]
    fn hook_looks_down_its_minus_z() {
        let forward = V3::new(0.3, 0.9, -0.2).normalized().unwrap();
        let up = V3::new(0.1, 0.0, 1.0);
        let q = hook_rotation(forward, up);
        assert!(close_v3(q.rotate(-V3::Z), forward, EPS));
        assert!(q.rotate(V3::Y).dot(up) > 0.9);
        assert!(close(q.rotate(V3::Y).dot(forward), 0.0, EPS));
    }

    #[test]
    fn stage_origin_moves_cameras_with_the_actors() {
        let c = plain();
        let spawn = Placement {
            position: V3::new(5.0, 5.0, 0.0),
            facing: V3::X,
        };
        let npc1 = ActorMark {
            position: V3::ZERO,
            angles: [0.0; 3],
        };
        let origin = stage_origin(&spawn, &npc1, &c);
        // A camera 2 m in front of NPC1 in the stage, looking back at it.
        let mark = CameraMark {
            position: V3::new(0.0, 2.0, 1.6),
            angles: [0.0, 180.0, 0.0],
            field_of_view: 20.0,
        };
        let pose = camera_pose(&origin, &mark, &c);
        // The body faces +X, so its front is +X: the camera stands there,
        // looking back along −X.
        assert!(close_v3(pose.eye, V3::new(7.0, 5.0, 1.6), EPS));
        assert!(close_v3(pose.forward(), -V3::X, EPS));
    }

    #[test]
    fn clip_numbers_match_kjk_names_and_skip_the_clash() {
        let all: Vec<_> = clip_numbers().collect();
        assert_eq!(all.len(), 126);
        assert_eq!(all[0], (1200, "cut001w".to_string()));
        assert!(all.iter().all(|(n, _)| *n != 1228 && *n != 1238));
        let mut names: Vec<_> = all.iter().map(|(_, name)| name.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 126);
        // KJK's own rule (fmt_odyssey::dlg::cut_clip) for these numbers:
        // n + 1, but 29 becomes 39.
        for (number, name) in &all {
            let n = number - 1200 + 1;
            let kjk = if n == 29 { 39 } else { n };
            assert_eq!(*name, format!("cut{kjk:03}w"));
        }
    }

    #[test]
    fn move_clip_runs_from_mark_to_mark() {
        let a = CameraPose {
            eye: V3::new(0.0, 0.0, 1.6),
            rotation: hook_rotation(V3::Y, V3::Z),
            field_of_view: 20.0,
        };
        let b = CameraPose {
            eye: V3::new(2.0, 1.0, 1.8),
            rotation: hook_rotation(V3::X, V3::Z),
            field_of_view: 15.0,
        };
        let clip = move_clip(0, &a, &b, 3.0, Easing::Smooth, 30.0).unwrap();
        assert_eq!(clip.name, "cut001w");
        assert_eq!(clip.camera_animation, 1200);
        assert_eq!(clip.positions.len(), 91);
        assert_eq!(clip.positions.first().unwrap(), &(0.0, a.eye.to_array()));
        let (end_time, end) = *clip.positions.last().unwrap();
        assert!(close(end_time, 3.0, EPS));
        assert!(close_v3(V3::from_array(end), b.eye, EPS));
        let [x, y, z, w] = clip.orientations.last().unwrap().1;
        assert!(Quat { x, y, z, w }.same_turn(b.rotation, 1e-5));
        // Halfway through a smooth move is halfway along.
        let (_, mid) = clip.positions[45];
        assert!(close_v3(V3::from_array(mid), a.eye.lerp(b.eye, 0.5), EPS));
        assert!(close(clip.field_of_view, 20.0, EPS));
    }

    #[test]
    fn move_between_films_two_marks() {
        let c = plain();
        let from = CameraMark {
            position: V3::new(0.0, 0.0, 1.6),
            angles: [0.0; 3],
            field_of_view: 20.0,
        };
        let to = CameraMark {
            position: V3::new(0.0, 4.0, 1.8),
            angles: [0.0, 30.0, 0.0],
            field_of_view: 15.0,
        };
        let clip = move_between(
            2,
            &Transform::IDENTITY,
            &from,
            &to,
            &c,
            2.0,
            Easing::Linear,
            30.0,
        )
        .unwrap();
        assert_eq!(clip.name, "cut003w");
        assert_eq!(clip.camera_animation, 1202);
        assert!(close(clip.length, 2.0, EPS));
        assert_eq!(clip.positions.len(), 61);
        assert!(close_v3(
            V3::from_array(clip.positions[0].1),
            from.position,
            EPS
        ));
        assert!(close_v3(
            V3::from_array(clip.positions[60].1),
            to.position,
            EPS
        ));
        // A pan keeps the first mark's field of view.
        assert!(close(clip.field_of_view, 20.0, EPS));
    }

    #[test]
    fn hold_clip_keeps_the_roll() {
        let c = plain();
        let mark = CameraMark {
            position: V3::ZERO,
            angles: [0.0, 0.0, 20.0],
            field_of_view: 20.0,
        };
        let pose = camera_pose(&Transform::IDENTITY, &mark, &c);
        let clip = hold_clip(3, &pose).unwrap();
        let [x, y, z, w] = clip.orientations[0].1;
        let held = CameraPose {
            eye: pose.eye,
            rotation: Quat { x, y, z, w },
            field_of_view: 20.0,
        };
        assert!(close(roll_of(&held), 20.0, 1e-2));
        assert_eq!(clip.name, "cut004w");
    }
}
