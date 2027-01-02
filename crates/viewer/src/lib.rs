//! What the viewer needs that can be tested without a window: device names
//! into `input`'s, sim space into Bevy's, the camera's place, the demo arena.

pub mod animated_flipbook;
pub mod animated_uv;
pub mod animated_vfx;
pub mod appearance;
pub mod atlas_char;
pub mod bindless;
pub mod blend;
pub mod blit_warmup;
pub mod chooser;
pub mod colorcube;
pub mod crash;
pub mod creature;
pub mod dds;
pub mod display;
pub mod drawn;
pub mod eye;
pub mod flat;
pub mod force_ghost;
pub mod fsr;
pub mod garment;
pub mod garment_scrolling;
pub mod glass;
pub mod gpu_time;
pub mod grass;
pub mod hair;
pub mod hologram;
pub mod ice;
pub mod image_uploads;
pub mod lamp_buffer;
pub mod loaders;
pub mod look_swap;
pub mod materials;
#[cfg(test)]
mod mesh_packing_tests;
pub mod mips;
pub mod model;
pub mod opacity_fade;
pub mod options;
pub mod pace;
pub mod piece_ready;
pub mod piece_watch;
pub mod run_env;
#[cfg(test)]
mod schedule_tests;
pub mod setup;
pub mod shader_threads;
pub mod skin;
pub mod skydome;
pub mod stages;
pub mod state;
pub mod swtor_bloom;
pub mod swtor_dof;
pub mod swtor_lights;
pub mod swtor_ssao;
pub mod talk;
pub mod terrain;
pub mod terrain_hms;
pub mod terrain_splat;
pub mod touch;
pub mod tune;
pub mod uber;
pub mod uber_hueable;
pub mod ui_sound;
pub mod upgrades;
pub mod vegetation;
pub mod water;
pub mod waterfall;
pub mod wheel_places;
pub mod world_surface;

pub use stages::{Stage, StagesPlugin};
pub use state::*;
pub use swtor_world::collision;

/// The camera the game is seen through. Room lighting, the HUD and the
/// camera rig all look for it.
#[derive(bevy::prelude::Component)]
pub struct MainCamera;

use bevy::input::gamepad::GamepadButton;
use bevy::input::keyboard::KeyCode;
use bevy::math::{Quat, Vec3};
use fmt_swtor::math::V3;
use play::camera::Rig;
use swtor_prep::camera::CameraPose;

/// The camera's walk around the character, the area play report and the
/// practice arena are all in crates that need no window, so they are tested
/// there; these are the names the viewer and its log use.
pub use play::camera::{ASPECT, EYE_HEIGHT, FOV_Y, camera_relative};
pub use sim::demo::{
    BASIC_ATTACK, DEMO_ROTATION, DEMO_SLOTS, FOE_BOLT, FOE_HEAVY, FOE_SLASH, FOE_ZAP, PLAYER,
    demo_world,
};
pub use swtor_world::areas::{area_in_play, area_play_report};

/// A key as `input` names it: Bevy's own name (`KeyW`, `Digit1`, `Tab`).
pub fn key_name(k: KeyCode) -> String {
    format!("{k:?}")
}

/// Bevy's pad buttons as `input`'s. Bevy calls the bumpers `LeftTrigger`
/// and `RightTrigger` and the analog triggers `...Trigger2`; the analog
/// triggers come in as axes instead (`input::PadAxis`), so they map to none.
pub fn pad_button(b: GamepadButton) -> Option<input::PadButton> {
    use input::PadButton as P;
    Some(match b {
        GamepadButton::South => P::South,
        GamepadButton::East => P::East,
        GamepadButton::West => P::West,
        GamepadButton::North => P::North,
        GamepadButton::LeftTrigger => P::LeftBumper,
        GamepadButton::RightTrigger => P::RightBumper,
        GamepadButton::Select => P::Select,
        GamepadButton::Start => P::Start,
        GamepadButton::LeftThumb => P::LeftStick,
        GamepadButton::RightThumb => P::RightStick,
        GamepadButton::DPadUp => P::DPadUp,
        GamepadButton::DPadDown => P::DPadDown,
        GamepadButton::DPadLeft => P::DPadLeft,
        GamepadButton::DPadRight => P::DPadRight,
        _ => return None,
    })
}

/// Sim space (centimetres; x right, y forward, z up) to Bevy's (metres;
/// x right, y up, -z forward).
pub fn to_bevy(p: [i32; 3]) -> Vec3 {
    Vec3::new(p[0] as f32, p[2] as f32, -(p[1] as f32)) / 100.0
}

/// A direction in `play`'s space (z up, y forward) to Bevy's.
pub fn dir_to_bevy(d: [f32; 3]) -> Vec3 {
    Vec3::new(d[0], d[2], -d[1])
}

/// Back to `play`'s space, for the reticle's eye and look direction.
pub fn from_bevy(v: Vec3) -> [f32; 3] {
    [v.x * 100.0, -v.z * 100.0, v.y * 100.0]
}

/// Bevy metres to `play`'s space (metres, x right, y forward, z up).
fn metres_to_play(v: Vec3) -> [f32; 3] {
    [v.x, -v.z, v.y]
}

/// `play`'s space back to Bevy metres.
fn metres_to_bevy(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], p[2], -p[1])
}

/// Where the camera stands and what it looks at, in Bevy space. The maths is
/// `play::camera::orbit`'s; this turns its answer into Bevy's axes.
pub fn camera_pose(rig: &Rig, feet: Vec3) -> (Vec3, Vec3) {
    let (eye, look) = play::camera::orbit(rig, metres_to_play(feet));
    (metres_to_bevy(eye), metres_to_bevy(look))
}

/// How a rig that is on its way into the character's head, or there already,
/// moves its camera to the character's eyes ([`Rig::eyes`]).
fn to_the_eyes(rig: &Rig) -> Vec3 {
    first_person_frame(rig.yaw) * Vec3::from(rig.eyes)
}

/// Turns metres to the left, up and ahead of a camera with this yaw into Bevy's
/// space. A character's model has the same axes, as it faces +Z.
pub fn first_person_frame(yaw: f32) -> Quat {
    Quat::from_rotation_y(std::f32::consts::PI - yaw)
}

/// How much room the camera keeps from walls, in metres.
pub const CAMERA_RADIUS: f32 = 0.25;

/// Boom distance (metres) where collision-aware horizontal shoulder compression begins.
pub const SHOULDER_COMPRESS_START: f32 = 2.0;

/// Boom distance (metres) where horizontal shoulder offset reaches 0.0 m.
pub const SHOULDER_COMPRESS_END: f32 = 0.7;

/// Linearly scales `shoulder` down to `0.0` as `boom_dist` shrinks from `start`
/// (`2.0` m) down to `end` (`0.7` m). At or beyond `start`, returns `shoulder`
/// unchanged; at or below `end`, returns `0.0`.
pub fn compressed_shoulder(shoulder: f32, boom_dist: f32, start: f32, end: f32) -> f32 {
    if shoulder == 0.0 || start <= end || boom_dist >= start {
        return shoulder;
    }
    if boom_dist <= end {
        return 0.0;
    }
    let t = (boom_dist - end) / (start - end);
    shoulder * t.clamp(0.0, 1.0)
}

/// Where the camera stands and what it looks at, in Bevy space, and whether
/// it is in the character's head.
///
/// The frame is [`play::camera::orbit`]'s, not this function's: where the
/// boom starts and which way it looks are read back out of `camera_pose`'s
/// own answer, and only the boom is shortened (to the first wall behind the
/// character, by [`collision::Collision::camera`]). When wall collision shortens
/// the boom inside `2.0` m, the horizontal shoulder offset compresses linearly
/// down to `0.0` m at `0.7` m so tight corridors and first-person transitions
/// stay centered. With no room left it becomes a first-person view from the
/// head. Uncollided (at `distance >= 2.0` m), this is exactly `camera_pose`.
/// The player can also choose the first person view ([`Rig::go_into_head`]).
/// The camera stands at the character's eyes then ([`Rig::eyes`]).
pub fn camera_view(rig: &Rig, feet: Vec3, collision: &collision::Collision) -> (Vec3, Vec3, bool) {
    let rig = &rig.drawn();
    let feet = feet + to_the_eyes(rig);
    let (eye, look) = camera_pose(rig, feet);
    let forward = (look - eye).normalize_or_zero();
    // `orbit`'s own answer with the boom pulled all the way in is the line it
    // hangs from; with the shoulder gone too, it is the head a first-person
    // camera stands in.
    let pulled = |shoulder: f32| {
        camera_pose(
            &Rig {
                distance: 0.0,
                shoulder,
                ..*rig
            },
            feet,
        )
        .0
    };
    let (line, head) = (pulled(rig.shoulder), pulled(0.0));
    let to = |v: Vec3| V3::new(v.x, v.y, v.z);
    let shot = collision.camera(to(line), to(forward), rig.distance, CAMERA_RADIUS);
    if shot.first_person {
        (head, head + forward, true)
    } else {
        let at = |v: V3| Vec3::new(v.x, v.y, v.z);
        let eye_v = at(shot.eye);
        let avail = (eye_v - line).length();
        let eff_shoulder = compressed_shoulder(
            rig.shoulder,
            avail,
            SHOULDER_COMPRESS_START,
            SHOULDER_COMPRESS_END,
        );
        if (eff_shoulder - rig.shoulder).abs() > 1e-4 {
            let eff_line = pulled(eff_shoulder);
            let eff_shot = collision.camera(to(eff_line), to(forward), avail, CAMERA_RADIUS);
            if eff_shot.first_person {
                (head, head + forward, true)
            } else {
                (at(eff_shot.eye), at(eff_shot.look), false)
            }
        } else {
            (eye_v, at(shot.look), false)
        }
    }
}

/// Camera pose with SWTOR vertical focus height smoothing (`HeightSmoother`)
/// and immediate-pull-in / smooth-pull-out boom collision (`BoomState`).
pub fn camera_view_smoothed(
    rig: &Rig,
    feet: Vec3,
    collision: &collision::Collision,
    height: &mut play::camera::HeightSmoother,
    boom: &mut play::camera::BoomState,
    dt: f32,
) -> (Vec3, Vec3, bool) {
    let rig = &rig.drawn();
    let feet = feet + to_the_eyes(rig);
    let smooth_y = height.update(feet.y, dt);
    let smooth_feet = Vec3::new(feet.x, smooth_y, feet.z);
    let (eye, look) = camera_pose(rig, smooth_feet);
    let forward = (look - eye).normalize_or_zero();
    let pulled = |shoulder: f32| {
        camera_pose(
            &Rig {
                distance: 0.0,
                shoulder,
                ..*rig
            },
            smooth_feet,
        )
        .0
    };
    let (line, head) = (pulled(rig.shoulder), pulled(0.0));
    let to = |v: Vec3| V3::new(v.x, v.y, v.z);
    let shot = collision.camera(
        to(line),
        to(forward),
        rig.distance,
        collision::CAMERA_COLLISION_RADIUS,
    );
    let available = if shot.first_person {
        0.0
    } else {
        let eye_v = Vec3::new(shot.eye.x, shot.eye.y, shot.eye.z);
        (eye_v - line).length()
    };
    let dist = boom.update(rig.distance, available, dt);
    if dist < collision::FIRST_PERSON {
        (head, head + forward, true)
    } else {
        let eff_shoulder = compressed_shoulder(
            rig.shoulder,
            dist,
            SHOULDER_COMPRESS_START,
            SHOULDER_COMPRESS_END,
        );
        let eff_line = if (eff_shoulder - rig.shoulder).abs() > 1e-4 {
            pulled(eff_shoulder)
        } else {
            line
        };
        let pos = eff_line - forward * dist;
        (pos, pos + forward, false)
    }
}

/// A conversation camera's pose in Bevy space: the eye, the camera's turn,
/// and its vertical field of view in degrees (0 when the mark stored none).
///
/// The pose is in game space: metres, Z up, forward +Y, with the camera's
/// own frame the same as a camera's everywhere (looking down its local −Z
/// with +Y up). Game (x, y, z) is Bevy (x, z, −y), a quarter turn about X,
/// and the camera's own frame takes the same quarter turn.
pub fn talk_camera(pose: &CameraPose) -> (Vec3, Quat, f32) {
    let view = swtor_story::talk::view(pose);
    let turn = view.turn;
    (
        Vec3::from_array(view.eye),
        Quat::from_xyzw(turn.x, turn.y, turn.z, turn.w),
        view.field_of_view,
    )
}

/// Which occlusion pass runs, by `OPENHERO_OCCLUSION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcclusionMode {
    /// None. Portal and room culling still run.
    Off,
    /// The shapes that the game's level designers placed to hide what is
    /// behind them.
    Walls,
    /// The boxes of large solid props, in a coarse grid. They can hide props
    /// that stand behind an open doorway, so this mode is only for comparison.
    Boxes,
}

/// The mode an `OPENHERO_OCCLUSION` value names. Anything but an "off" word or
/// `boxes` means the designers' walls.
pub fn occlusion_mode_from(value: Option<&str>) -> OcclusionMode {
    let value = value.map(|v| v.trim().to_ascii_lowercase());
    match value.as_deref() {
        Some("0" | "off" | "false" | "no") => OcclusionMode::Off,
        Some("boxes") => OcclusionMode::Boxes,
        _ => OcclusionMode::Walls,
    }
}

/// The same, as the run's environment has it.
pub fn occlusion_mode() -> OcclusionMode {
    static VAL: std::sync::OnceLock<OcclusionMode> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| occlusion_mode_from(std::env::var("OPENHERO_OCCLUSION").ok().as_deref()))
}

/// Whether the pass over the props' own boxes runs.
pub fn occlusion_enabled() -> bool {
    occlusion_mode() == OcclusionMode::Boxes
}

/// Default maximum draw distance in metres for placed area props.
pub const DEFAULT_DRAW_DISTANCE: f32 = 200.0;
/// Default maximum number of placed props kept visible in one frame, the
/// options' High prop detail. At 1,000 Tython's Gnarls outpost dropped
/// walls, and at 3,000 the Jedi Temple (~6,300 props in draw distance)
/// dropped signs and lamps.
pub const DEFAULT_PROP_BUDGET: usize = 10000;
/// Default maximum number of deferred prop materials decoded per frame.
pub const DEFAULT_DECODE_BUDGET: usize = 32;

/// Parses `OPENHERO_DRAW_DISTANCE` (metres); `"0"`, `"off"`, or non-positive
/// values disable distance culling.
pub fn draw_distance_from(value: Option<&str>) -> f32 {
    match value.map(str::trim) {
        None | Some("") => DEFAULT_DRAW_DISTANCE,
        Some(v) if v.eq_ignore_ascii_case("off") => 0.0,
        Some(v) => v
            .parse::<f32>()
            .ok()
            .filter(|d| d.is_finite())
            .map(|d| d.max(0.0))
            .unwrap_or(DEFAULT_DRAW_DISTANCE),
    }
}

/// The Graphics page's View Distance in metres, stored as `f32` bits.
static DRAW_DISTANCE_SETTING: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(DEFAULT_DRAW_DISTANCE.to_bits());

/// Sets the prop draw distance the Graphics page chose, in metres.
pub fn set_draw_distance_setting(metres: f32) {
    if metres.is_finite() && metres > 0.0 {
        DRAW_DISTANCE_SETTING.store(metres.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
}

/// Draw distance in metres: `OPENHERO_DRAW_DISTANCE` when it is set,
/// otherwise the Graphics page's View Distance.
pub fn draw_distance() -> f32 {
    static ENV: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    if let Some(dist) = *ENV.get_or_init(|| {
        std::env::var("OPENHERO_DRAW_DISTANCE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(|v| draw_distance_from(Some(&v)))
    }) {
        return dist;
    }
    f32::from_bits(DRAW_DISTANCE_SETTING.load(std::sync::atomic::Ordering::Relaxed))
}

/// The Graphics page's Texture Anisotropy cap (1 to 16).
static ANISOTROPY_CAP: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(16);

/// Sets the largest anisotropy texture samplers built from now on may use.
pub fn set_anisotropy_cap(cap: u16) {
    ANISOTROPY_CAP.store(cap.clamp(1, 16), std::sync::atomic::Ordering::Relaxed);
}

/// `wanted` limited by the Graphics page's Texture Anisotropy setting.
pub fn capped_anisotropy(wanted: u16) -> u16 {
    wanted
        .min(ANISOTROPY_CAP.load(std::sync::atomic::Ordering::Relaxed))
        .max(1)
}

fn parse_budget(value: Option<&str>, default: usize) -> usize {
    match value.map(str::trim) {
        None | Some("") => default,
        Some(v) if v.eq_ignore_ascii_case("off") => 0,
        Some(v) => v.parse::<usize>().unwrap_or(default),
    }
}

/// Parses `OPENHERO_PROP_BUDGET`; `"0"` or `"off"` disables the cap.
pub fn prop_budget_from(value: Option<&str>) -> usize {
    parse_budget(value, DEFAULT_PROP_BUDGET)
}

/// `OPENHERO_PROP_BUDGET` when it is set, which overrides the options'
/// prop detail.
pub fn prop_budget_override() -> Option<usize> {
    static SET: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *SET.get_or_init(|| {
        std::env::var("OPENHERO_PROP_BUDGET")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(|v| prop_budget_from(Some(&v)))
    })
}

/// Maximum visible props per frame from `OPENHERO_PROP_BUDGET`.
pub fn prop_budget() -> usize {
    prop_budget_override().unwrap_or(DEFAULT_PROP_BUDGET)
}

/// Parses `OPENHERO_DECODE_BUDGET`; `"0"` or `"off"` disables the per-frame cap.
pub fn decode_budget_from(value: Option<&str>) -> usize {
    parse_budget(value, DEFAULT_DECODE_BUDGET)
}

/// Maximum deferred prop materials decoded per frame from `OPENHERO_DECODE_BUDGET`.
pub fn decode_budget() -> usize {
    static VAL: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| decode_budget_from(std::env::var("OPENHERO_DECODE_BUDGET").ok().as_deref()))
}

/// What the occlusion pass has cost this run, for its log line: what the
/// pass itself takes each frame, and what decoding a prop's maps takes when
/// the frame first comes to see it.
#[derive(Debug, Default)]
pub struct PassCost {
    per_frame_ms: f32,
    /// Maps decoded since the area was built, the looks that decoded them,
    /// what they took in all, and what the last look took.
    maps: usize,
    looks: usize,
    decoding_ms: f64,
    last_ms: f64,
}

impl PassCost {
    /// Takes one frame's cost, in milliseconds, into the smoothed figure: a
    /// tenth of the new sample, so the number reads rather than jitters.
    pub fn sample(&mut self, ms: f32) {
        self.per_frame_ms = if self.per_frame_ms == 0.0 {
            ms
        } else {
            self.per_frame_ms * 0.9 + ms * 0.1
        };
    }

    /// Records one look that decoded `maps` maps in `ms` milliseconds.
    pub fn decoded(&mut self, maps: usize, ms: f64) {
        self.maps += maps;
        self.looks += 1;
        self.decoding_ms += ms;
        self.last_ms = ms;
    }

    /// The pass's own cost each frame, smoothed, in milliseconds.
    pub fn per_frame_ms(&self) -> f32 {
        self.per_frame_ms
    }

    /// What the maps have cost, or that none has been decoded yet.
    pub fn decoded_text(&self) -> String {
        if self.maps == 0 {
            "0 maps decoded yet".into()
        } else {
            format!(
                "{} maps decoded in {} looks, {:.1} ms in all (last {:.1} ms)",
                self.maps, self.looks, self.decoding_ms, self.last_ms
            )
        }
    }

    /// The occlusion log line: what the frame makes of the area's props, and
    /// what that has cost.
    pub fn line(&self, hidden: usize, in_view: usize, away: usize, structures: usize) -> String {
        format!(
            "occlusion: {hidden} of {} placed props hidden ({in_view} in view, {away} off frame; {structures} structures in the grid); pass {:.2} ms/frame smoothed, {}; OPENHERO_OCCLUSION=0 or leaving it unset turns it off",
            hidden + in_view + away,
            self.per_frame_ms,
            self.decoded_text()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_agree() {
        assert_eq!(to_bevy([100, 200, 50]), Vec3::new(1.0, 0.5, -2.0));
        assert_eq!(from_bevy(Vec3::new(1.0, 0.5, -2.0)), [100.0, 200.0, 50.0]);
        // Facing forward, the stick's forward is the sim's +y.
        let (x, y) = camera_relative(0.0, 1.0, 0.0);
        assert!(x.abs() < 1e-6 && (y - 1.0).abs() < 1e-6);
        // Turned a quarter right, forward becomes +x.
        let (x, y) = camera_relative(0.0, 1.0, std::f32::consts::FRAC_PI_2);
        assert!((x - 1.0).abs() < 1e-6 && y.abs() < 1e-6);
    }

    #[test]
    fn the_uncollided_view_is_exactly_the_orbit_camera() {
        let mut rig = Rig {
            distance: 4.5,
            shoulder: 0.6,
            ..Rig::default()
        };
        // Off level, and to one side: the boom and its shoulder both matter.
        rig.look(40.0, -20.0, false, true);
        let feet = Vec3::new(3.0, 1.5, -7.0);
        let (eye, look) = camera_pose(&rig, feet);
        let (view_eye, view_look, head) = camera_view(&rig, feet, &collision::Collision::default());
        assert!(!head, "nothing in the way, so the boom is whole");
        assert!(
            (view_eye - eye).length() < 1e-4,
            "the eye is orbit's: {view_eye:?} vs {eye:?}"
        );
        assert!(
            (view_look - look).length() < 1e-4,
            "and it looks the same way: {view_look:?} vs {look:?}"
        );
    }

    #[test]
    fn the_camera_pulls_in_and_becomes_first_person_at_a_wall() {
        use collision::Triangle;
        let wall = |z: f32| {
            let v = |x: f32, y: f32| V3::new(x, y, z);
            [
                Triangle::new(v(-4.0, 0.0), v(4.0, 0.0), v(4.0, 3.0)),
                Triangle::new(v(-4.0, 0.0), v(4.0, 3.0), v(-4.0, 3.0)),
            ]
        };
        let rig = Rig::default();
        let open = collision::Collision::default();
        let (eye, _, head) = camera_view(&rig, Vec3::ZERO, &open);
        assert!(!head);
        assert!(eye.z > 3.0, "the whole boom behind: {eye:?}");
        // A wall two metres behind: the boom stops short of it.
        let near = collision::Collision::from_triangles(wall(2.0));
        let (eye, _, head) = camera_view(&rig, Vec3::ZERO, &near);
        assert!(!head);
        assert!(eye.z < 2.0, "held off the wall: {eye:?}");
        // Right behind: no room, so the camera is in the head.
        let tight = collision::Collision::from_triangles(wall(0.4));
        let (eye, _, head) = camera_view(&rig, Vec3::ZERO, &tight);
        assert!(head, "{eye:?}");
        assert!((eye.y - EYE_HEIGHT).abs() < 1e-5, "at the eyes: {eye:?}");
    }

    #[test]
    fn the_first_person_view_is_in_the_head_with_room_behind_it() {
        let open = collision::Collision::default();
        let mut rig = Rig {
            shoulder: 0.4,
            plain_vertical: 0.3,
            ..Rig::default()
        };
        rig.go_into_head(true, 1.0);
        let (eye, look, head) = camera_view(&rig, Vec3::X, &open);
        assert!(head);
        assert!((eye - Vec3::new(1.0, EYE_HEIGHT, 0.0)).length() < 1e-5);
        assert!((look - eye - dir_to_bevy(rig.forward())).length() < 1e-5);
        // The character's eyes are to the left of the feet, higher and ahead.
        rig.eyes = [0.05, 0.1, 0.15];
        let (eye, ..) = camera_view(&rig, Vec3::X, &open);
        assert!((eye - Vec3::new(0.95, EYE_HEIGHT + 0.1, -0.15)).length() < 1e-5);
        rig.yaw = std::f32::consts::FRAC_PI_2;
        let (eye, ..) = camera_view(&rig, Vec3::X, &open);
        assert!((eye - Vec3::new(1.15, EYE_HEIGHT + 0.1, -0.05)).length() < 1e-5);
        rig.yaw = 0.0;
        rig.go_into_head(false, 1.0);
        let (outside, _, head) = camera_view(&rig, Vec3::X, &open);
        rig.eyes = [0.0; 3];
        assert!(!head && outside == camera_view(&rig, Vec3::X, &open).0);
    }

    #[test]
    fn keys_and_buttons() {
        assert_eq!(key_name(KeyCode::KeyW), "KeyW");
        assert_eq!(key_name(KeyCode::Digit1), "Digit1");
        assert_eq!(
            pad_button(GamepadButton::LeftTrigger),
            Some(input::PadButton::LeftBumper)
        );
        assert_eq!(pad_button(GamepadButton::LeftTrigger2), None);
    }

    #[test]
    fn the_occlusion_switch_uses_the_walls_unless_told_otherwise() {
        for walls in [None, Some(""), Some("1"), Some("on"), Some(" yes ")] {
            assert_eq!(
                occlusion_mode_from(walls),
                OcclusionMode::Walls,
                "{walls:?}"
            );
        }
        for off in ["0", "off", "false", " No "] {
            assert_eq!(occlusion_mode_from(Some(off)), OcclusionMode::Off, "{off}");
        }
        assert_eq!(occlusion_mode_from(Some("Boxes")), OcclusionMode::Boxes);
    }

    #[test]
    fn the_pass_cost_averages_what_the_frames_took() {
        let mut cost = PassCost::default();
        cost.sample(1.0);
        assert_eq!(cost.per_frame_ms(), 1.0, "the first frame is the figure");
        cost.sample(2.0);
        assert!(
            (cost.per_frame_ms() - 1.1).abs() < 1e-6,
            "{}",
            cost.per_frame_ms()
        );
    }

    #[test]
    fn the_occlusion_line_counts_what_it_hid_and_what_it_cost() {
        let mut cost = PassCost::default();
        cost.sample(0.5);
        let line = cost.line(3, 9, 4, 24);
        assert!(
            line.contains(
                "3 of 16 placed props hidden (9 in view, 4 off frame; 24 structures in the grid)"
            ),
            "{line}"
        );
        assert!(line.contains("pass 0.50 ms/frame smoothed"), "{line}");
        assert!(line.contains("0 maps decoded yet"), "{line}");

        cost.decoded(12, 30.4);
        cost.decoded(3, 4.3);
        let line = cost.line(3, 9, 4, 24);
        assert!(
            line.contains("15 maps decoded in 2 looks, 34.7 ms in all (last 4.3 ms)"),
            "{line}"
        );
    }

    #[test]
    fn shoulder_compresses_linearly_between_2m_and_0_7m() {
        assert!((compressed_shoulder(0.55, 3.0, 2.0, 0.7) - 0.55).abs() < 1e-6);
        assert!((compressed_shoulder(0.55, 2.0, 2.0, 0.7) - 0.55).abs() < 1e-6);
        assert!((compressed_shoulder(0.55, 1.35, 2.0, 0.7) - 0.275).abs() < 1e-5);
        assert!((compressed_shoulder(-0.55, 1.35, 2.0, 0.7) + 0.275).abs() < 1e-5);
        assert_eq!(compressed_shoulder(0.55, 0.7, 2.0, 0.7), 0.0);
        assert_eq!(compressed_shoulder(0.55, 0.3, 2.0, 0.7), 0.0);
    }

    #[test]
    fn camera_view_compresses_shoulder_against_close_wall() {
        use collision::Triangle;
        let wall = |z: f32| {
            let v = |x: f32, y: f32| V3::new(x, y, z);
            [
                Triangle::new(v(-4.0, 0.0), v(4.0, 0.0), v(4.0, 3.0)),
                Triangle::new(v(-4.0, 0.0), v(4.0, 3.0), v(-4.0, 3.0)),
            ]
        };
        let rig = Rig {
            distance: 4.5,
            shoulder: 0.6,
            ..Rig::default()
        };
        // Open space: full shoulder offset (x == 0.6).
        let (eye_open, _, head_open) =
            camera_view(&rig, Vec3::ZERO, &collision::Collision::default());
        assert!(!head_open);
        assert!(
            (eye_open.x - 0.6).abs() < 1e-4,
            "open shoulder: {eye_open:?}"
        );
        // Wall at z = 1.5 m -> boom stops around 1.25 m (< 2.0 m), compressing shoulder.
        let close = collision::Collision::from_triangles(wall(1.5));
        let (eye_close, _, head_close) = camera_view(&rig, Vec3::ZERO, &close);
        assert!(!head_close);
        assert!(
            eye_close.x < 0.55 && eye_close.x > 0.0,
            "shoulder compressed between 0 and 0.6: {eye_close:?}"
        );
    }

    #[test]
    fn draw_distance_and_budgets_parse_defaults_and_off() {
        assert_eq!(draw_distance_from(None), DEFAULT_DRAW_DISTANCE);
        assert_eq!(draw_distance_from(Some("off")), 0.0);
        assert_eq!(draw_distance_from(Some("0")), 0.0);
        assert_eq!(draw_distance_from(Some("180")), 180.0);
        assert_eq!(prop_budget_from(None), DEFAULT_PROP_BUDGET);
        assert_eq!(prop_budget_from(Some("off")), 0);
        assert_eq!(prop_budget_from(Some("2500")), 2500);
        assert_eq!(decode_budget_from(None), DEFAULT_DECODE_BUDGET);
        assert_eq!(decode_budget_from(Some("0")), 0);
        assert_eq!(decode_budget_from(Some("16")), 16);
    }

    #[test]
    fn non_opaque_and_terrain_materials_disable_unused_prepass_and_shadows() {
        use bevy::pbr::Material;

        fn assert_flags<M: Material>(name: &str, prepass: bool, shadows: bool) {
            assert_eq!(M::enable_prepass(), prepass, "{name} enable_prepass()");
            assert_eq!(M::enable_shadows(), shadows, "{name} enable_shadows()");
        }

        assert_flags::<water::WaterMaterial>("WaterMaterial", false, false);
        assert_flags::<skydome::SkydomeMaterial>("SkydomeMaterial", false, false);
        assert_flags::<glass::GlassMaterial>("GlassMaterial", false, false);
        assert_flags::<opacity_fade::OpacityFadeMaterial>("OpacityFadeMaterial", false, false);
        assert_flags::<force_ghost::ForceGhostMaterial>("ForceGhostMaterial", false, false);
        assert_flags::<animated_uv::AnimatedUvMaterial>("AnimatedUvMaterial", false, false);
        assert_flags::<animated_vfx::AnimatedVfxMaterial>("AnimatedVfxMaterial", false, false);
        assert_flags::<animated_flipbook::AnimatedFlipbookMaterial>(
            "AnimatedFlipbookMaterial",
            false,
            false,
        );
        // These surfaces are opaque. The ambient occlusion pass reads their
        // depth from the prepass, so each of them has to draw it.
        fn assert_draws_depth<M: Material>(name: &str) {
            assert!(M::enable_prepass(), "{name} must draw the depth prepass");
        }
        assert_draws_depth::<uber::UberMaterial>("UberMaterial");
        assert_draws_depth::<flat::FlatMaterial>("FlatMaterial");
        assert_draws_depth::<atlas_char::AtlasCharMaterial>("AtlasCharMaterial");
        assert_draws_depth::<skin::SkinMaterial>("SkinMaterial");
        assert_draws_depth::<hair::HairMaterial>("HairMaterial");
        assert_draws_depth::<eye::EyeMaterial>("EyeMaterial");
        assert_draws_depth::<creature::CreatureMaterial>("CreatureMaterial");
        assert_draws_depth::<garment::GarmentMaterial>("GarmentMaterial");
        assert_draws_depth::<garment_scrolling::GarmentScrollingMaterial>(
            "GarmentScrollingMaterial",
        );
        assert_draws_depth::<uber_hueable::UberHueableMaterial>("UberHueableMaterial");
        assert_draws_depth::<ice::IceMaterial>("IceMaterial");
        // Leaves and blades lie many layers deep, so the prepass keeps the
        // hidden ones from being lit.
        assert_draws_depth::<vegetation::VegetationMaterial>("VegetationMaterial");
        assert_draws_depth::<grass::GrassMaterial>("GrassMaterial");

        assert_flags::<terrain_hms::HmsTerrainMaterial>("HmsTerrainMaterial", true, false);
        assert_flags::<terrain_splat::TerrainSplatMaterial>("TerrainSplatMaterial", true, false);
    }
}
