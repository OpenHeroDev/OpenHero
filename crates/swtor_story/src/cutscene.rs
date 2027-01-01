//! Cutscene staging, timeline playback, and gesture resolution without a window.
//!
//! Every coordinate here is in Bevy world metres (Y up, matching `areas.rs`
//! and `spawners.rs`). Stage records (`fmt_swtor::stg`) store positions in the
//! same 10-metre HeroEngine units and `[pitch, yaw, roll]` degree rotations as
//! room placements, so a placed `.stg` instance from an area's room `.dat`
//! lands on the exact floor spot the game authored for it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fmt_swtor::cnv::{
    ACTOR_CC_1, ACTOR_CC_2, ACTOR_CC_3, ACTOR_CC_4, ACTOR_LISTENER, ACTOR_PLAYER, ACTOR_PLAYER_2,
    ACTOR_PLAYER_3, ACTOR_PLAYER_4, ACTOR_SPEAKER, Conversation, Node, TimelineAction,
};
use fmt_swtor::math::{Quat, V3};
use fmt_swtor::stg;

pub use swtor_prep::camera::{Focus, FocusPull};
use swtor_world::catalog::{PrototypeCatalog, PrototypeSource, as_text, field, object_field, rows};
use swtor_world::spawners::{GR2_TO_METRES, placement_turn, turn_product, world_transform};

/// One `.stg` instance placed in an area's room `.dat`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedStage {
    /// Stage prototype name (`stg.location.all...`).
    pub fqn: String,
    pub room: String,
    /// Stage origin in Bevy world metres (Y up).
    pub position: [f32; 3],
    /// Stage orientation in Bevy space (`placement_turn` composed with parents).
    pub rotation: Quat,
}

/// Converts a room `.dat` stage asset path such as
/// `\gamedata\stg\location\...\ship_droid_intro.stg` into its GOM FQN
/// `stg.location....ship_droid_intro`.
/// Whether an animation action's clip plays on a loop: its name says so
/// (`as_stand_typing_loop`, `po_kneel_idle`, `mv_landed_idle`). Every other
/// clip plays once and holds or eases back as its kind does.
pub fn clip_loops(action: &str) -> bool {
    let leaf = action
        .rsplit('.')
        .next()
        .unwrap_or(action)
        .to_ascii_lowercase();
    leaf.contains("loop") || leaf.contains("idle")
}

pub fn stage_asset_fqn(path: &str) -> Option<String> {
    let normalized = path
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase();
    if !normalized.ends_with(".stg") {
        return None;
    }
    let without_ext = normalized.strip_suffix(".stg")?;
    let trimmed = without_ext
        .strip_prefix("gamedata/")
        .or_else(|| without_ext.strip_prefix("resources/gamedata/"))
        .unwrap_or(without_ext);
    if !trimmed.starts_with("stg/") {
        return None;
    }
    Some(trimmed.replace('/', "."))
}

/// Reads every placed `.stg` instance from an already-parsed area.
pub fn area_stages_from(
    parsed: &swtor_world::areas::ParsedArea,
) -> Result<Vec<PlacedStage>, String> {
    let assets = parsed.area.asset_map();
    let mut out = Vec::new();
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let objects: HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for inst in instances {
            let Some(&path) = assets.get(&inst.asset) else {
                continue;
            };
            let Some(fqn) = stage_asset_fqn(path) else {
                continue;
            };
            let Some((at, turn)) = world_transform(&objects, inst.id) else {
                continue;
            };
            out.push(PlacedStage {
                fqn,
                room: room.clone(),
                position: (at * GR2_TO_METRES).to_array(),
                rotation: turn,
            });
        }
    }
    Ok(out)
}

/// Reads every placed `.stg` instance in an area's rooms.
pub fn area_stages(install: &tor_vfs::Install, area_id: &str) -> Result<Vec<PlacedStage>, String> {
    let parsed = swtor_world::areas::ParsedArea::read(install, area_id)?;
    area_stages_from(&parsed)
}

/// Finds the placed instance of `fqn` closest to `near`, when the area places
/// one (a shared stage like `pc_npccc_i_frame` is placed once per companion).
pub fn nearest_placed<'a>(
    placed: &'a [PlacedStage],
    fqn: &str,
    near: [f32; 3],
) -> Option<&'a PlacedStage> {
    let dist2 = |p: [f32; 3]| {
        let dx = p[0] - near[0];
        let dy = p[1] - near[1];
        let dz = p[2] - near[2];
        dx * dx + dy * dy + dz * dz
    };
    placed
        .iter()
        .filter(|s| s.fqn.eq_ignore_ascii_case(fqn))
        .min_by(|a, b| dist2(a.position).total_cmp(&dist2(b.position)))
}

/// The room property that holds the name a designer gave to a placed object.
const INSTANCE_NAME: u32 = 0x3980_1eba;

/// Where a named object of an area stands, in Bevy world metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NamedPlace {
    pub position: [f32; 3],
    pub rotation: Quat,
}

/// Finds the object an area's rooms place under the name `name`. A scene's
/// cast lists such objects by that name alone (`vfx_node_hyperspace`), and
/// plays effects on them. Two rooms can use the same name, so the object
/// closest to `near` is the one returned.
pub fn named_place(
    parsed: &swtor_world::areas::ParsedArea,
    name: &str,
    near: [f32; 3],
) -> Option<NamedPlace> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let mut best: Option<(f32, NamedPlace)> = None;
    for (_, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let named = |inst: &fmt_swtor::area::Instance| {
            inst.props.iter().any(|(id, value)| {
                *id == INSTANCE_NAME
                    && matches!(value, fmt_swtor::area::Prop::Str(text)
                        if text.trim().eq_ignore_ascii_case(name))
            })
        };
        if !instances.iter().any(named) {
            continue;
        }
        let objects: HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for inst in instances.iter().filter(|i| named(i)) {
            let Some((at, rotation)) = world_transform(&objects, inst.id) else {
                continue;
            };
            let position = (at * GR2_TO_METRES).to_array();
            let distance: f32 = position
                .iter()
                .zip(near)
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, NamedPlace { position, rotation }));
            }
        }
    }
    best.map(|(_, place)| place)
}

/// The field of a `plc.` record that names its `dyn.` record.
const PLC_MODEL: u64 = 0x4000_0000_28cf_6280;
/// The list of pieces in a `dyn.` record, and the file each piece draws.
const DYN_PIECES: u64 = 0x4000_0004_950f_607a;
const DYN_PIECE_FILE: u64 = 0x4000_0004_961d_7511;

/// Which piece of a cast placeable is the rig its body is built from, counted
/// from 1 in the record's own order. The body is the first piece that is a
/// character spec. A scene shows and hides a placeable's pieces by this
/// number. `None` when the record has no such piece.
pub fn rig_piece(source: &dyn PrototypeSource, record: &str) -> Option<usize> {
    let plc = source.fields_by_name(record).ok()?;
    let model = field(&plc, PLC_MODEL)
        .and_then(as_text)
        .filter(|m| m.starts_with("dyn."))?;
    let dynamic = source.fields_by_name(model).ok()?;
    rows(field(&dynamic, DYN_PIECES)?)
        .into_iter()
        .position(|piece| {
            object_field(piece, DYN_PIECE_FILE)
                .and_then(as_text)
                .is_some_and(|path| path.to_ascii_lowercase().ends_with(".mag"))
        })
        .map(|at| at + 1)
}

/// An actor's world-space standing pose in Bevy metres (Y up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActorPose {
    pub position: [f32; 3],
    /// Unit horizontal facing direction in Bevy XZ (`[dx, 0, dz]`).
    pub facing: [f32; 3],
}

impl ActorPose {
    /// Rotation about Bevy `+Y` (radians) that turns a `+Z`-facing character
    /// model to face `self.facing`.
    pub fn model_yaw(&self) -> f32 {
        self.facing[0].atan2(self.facing[2])
    }

    /// Sim-convention facing angle (`facing = sin, cos` against `-Z`? In the
    /// viewer `Quat::from_rotation_y(-g.facing + PI)` faces `(-sin g, -cos g)`
    /// or `(sin g, cos g)`: matching `model_yaw = -g.facing + PI`).
    pub fn sim_facing(&self) -> f32 {
        std::f32::consts::PI - self.model_yaw()
    }
}

/// A cutscene camera pose in Bevy space: eye in metres, camera rotation
/// looking down local `-Z` with `+Y` up, and vertical field of view in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraShot {
    pub eye: [f32; 3],
    pub rotation: Quat,
    pub fov_degrees: f32,
}

/// A shot that a scene is still to take.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotAhead {
    /// When the camera is there, in seconds from the start of its node.
    pub at: f32,
    pub shot: CameraShot,
}

impl CameraShot {
    /// Smoothly interpolates from `self` (`t = 0`) to `to` (`t = 1`) with
    /// cubic smoothstep easing.
    pub fn lerp(self, to: CameraShot, t: f32) -> CameraShot {
        let t = t.clamp(0.0, 1.0);
        let u = t * t * (3.0 - 2.0 * t);
        CameraShot {
            eye: [
                self.eye[0] + (to.eye[0] - self.eye[0]) * u,
                self.eye[1] + (to.eye[1] - self.eye[1]) * u,
                self.eye[2] + (to.eye[2] - self.eye[2]) * u,
            ],
            rotation: self.rotation.slerp(to.rotation, u),
            fov_degrees: self.fov_degrees + (to.fov_degrees - self.fov_degrees) * u,
        }
    }
}

/// Easing curve for a camera pan channel (`movetype`, `rotatetype`, `fovtype`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Easing {
    fn from_param(s: Option<&str>) -> Self {
        let Some(s) = s else {
            return Self::EaseInOut;
        };
        match s.trim().to_ascii_lowercase().as_str() {
            "linear" => Self::Linear,
            "easein" | "ease_in" | "ease in" => Self::EaseIn,
            "easeout" | "ease_out" | "ease out" => Self::EaseOut,
            _ => Self::EaseInOut,
        }
    }

    fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            // Cubic, as the engine's EASE_IN and EASE_OUT camera curves are
            // (docs/CUTSCENE-SPEC.md).
            Self::EaseIn => t * t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t),
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),
        }
    }
}

/// Active smooth camera pan between two shots inside a node.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CameraPan {
    from: CameraShot,
    to: CameraShot,
    elapsed: f32,
    move_duration: f32,
    move_easing: Easing,
    rotate_duration: f32,
    rotate_easing: Easing,
    fov_duration: f32,
    fov_easing: Easing,
}

impl CameraPan {
    fn max_duration(&self) -> f32 {
        self.move_duration
            .max(self.rotate_duration)
            .max(self.fov_duration)
    }

    fn sample(&self) -> CameraShot {
        let channel_t = |dur: f32, easing: Easing| -> f32 {
            if dur <= 0.01 {
                1.0
            } else {
                easing.apply(self.elapsed / dur)
            }
        };
        let um = channel_t(self.move_duration, self.move_easing);
        let ur = channel_t(self.rotate_duration, self.rotate_easing);
        let uf = channel_t(self.fov_duration, self.fov_easing);
        CameraShot {
            eye: [
                self.from.eye[0] + (self.to.eye[0] - self.from.eye[0]) * um,
                self.from.eye[1] + (self.to.eye[1] - self.from.eye[1]) * um,
                self.from.eye[2] + (self.to.eye[2] - self.from.eye[2]) * um,
            ],
            rotation: self.from.rotation.slerp(self.to.rotation, ur),
            fov_degrees: self.from.fov_degrees + (self.to.fov_degrees - self.from.fov_degrees) * uf,
        }
    }
}

/// A decoded stage anchored in Bevy world space.
#[derive(Debug, Clone)]
pub struct WorldStage {
    pub fqn: String,
    pub origin: [f32; 3],
    pub rotation: Quat,
    pub stage: stg::Stage,
}

impl WorldStage {
    /// Creates a world stage from an area's placed `.stg` instance.
    pub fn from_placed(placed: &PlacedStage, stage: stg::Stage) -> Self {
        Self {
            fqn: placed.fqn.clone(),
            origin: placed.position,
            rotation: placed.rotation,
            stage,
        }
    }

    /// Anchors an unplaced stage dynamically so its `NPC1` mark (or `PC1` if
    /// it has no `NPC1`) lands on `anchor_pose`.
    pub fn anchored_at(fqn: String, stage: stg::Stage, anchor_pose: ActorPose) -> Self {
        let anchor = stage
            .actor("NPC1")
            .or_else(|| stage.actor("PC1"))
            .or_else(|| stage.actors().next())
            .map(|m| m.name.clone());
        Self::anchored_on(fqn, stage, anchor.as_deref(), anchor_pose)
    }

    /// Anchors an unplaced stage so its actor mark `mark_name` lands on
    /// `anchor_pose`: a personal holocom stage stood on the player's `PC1`.
    pub fn anchored_on(
        fqn: String,
        stage: stg::Stage,
        mark_name: Option<&str>,
        anchor_pose: ActorPose,
    ) -> Self {
        let anchor_mark = mark_name.and_then(|name| stage.actor(name));
        let Some(mark) = anchor_mark else {
            return Self {
                fqn,
                origin: anchor_pose.position,
                rotation: Quat::IDENTITY,
                stage,
            };
        };
        let mark_yaw = mark.angles.map_or(0.0, |a| a[1]);
        // In stage space an actor mark faces +X turned by +Y yaw.
        let local_facing = Quat::from_axis_degrees(V3::Y, mark_yaw).rotate(V3::X);
        let local_angle = local_facing.x.atan2(local_facing.z);
        let target_angle = anchor_pose.facing[0].atan2(anchor_pose.facing[2]);
        let stage_rot = Quat::from_axis_degrees(V3::Y, (target_angle - local_angle).to_degrees());
        let local_pos = V3::from_array(mark.position) * GR2_TO_METRES;
        let offset = stage_rot.rotate(local_pos);
        let origin = [
            anchor_pose.position[0] - offset.x,
            anchor_pose.position[1] - offset.y,
            anchor_pose.position[2] - offset.z,
        ];
        Self {
            fqn,
            origin,
            rotation: stage_rot,
            stage,
        }
    }

    /// World-space pose for an actor mark (`PC1`, `PC2`, `NPC1`, ...).
    pub fn actor_pose(&self, mark_name: &str) -> Option<ActorPose> {
        let mark = self.stage.actor(mark_name)?;
        let local_pos = V3::from_array(mark.position) * GR2_TO_METRES;
        let world_offset = self.rotation.rotate(local_pos);
        let position = [
            self.origin[0] + world_offset.x,
            self.origin[1] + world_offset.y,
            self.origin[2] + world_offset.z,
        ];
        let yaw = mark.angles.map_or(0.0, |a| a[1]);
        let local_facing = Quat::from_axis_degrees(V3::Y, yaw).rotate(V3::X);
        let f = self.rotation.rotate(local_facing);
        let len = (f.x * f.x + f.z * f.z).sqrt();
        let facing = if len > 1e-5 {
            [f.x / len, 0.0, f.z / len]
        } else {
            [0.0, 0.0, 1.0]
        };
        Some(ActorPose { position, facing })
    }

    /// Whether an actor at `pose` stands on the actor mark `mark_name`.
    fn stands_on(&self, mark_name: &str, pose: ActorPose) -> bool {
        self.actor_pose(mark_name).is_some_and(|m| {
            (m.position[0] - pose.position[0]).hypot(m.position[2] - pose.position[2])
                < ON_MARK_METRES
        })
    }

    /// World-space camera shot for a named camera mark (`CAM1`, `CAM3`, ...).
    ///
    /// Verified against `pc_npccc_i_frame` and `ship_droid_intro`: stage
    /// positions are in 10 m units, cameras look along local `-Z` with `+Y`
    /// up, and `angles` are `[pitch, yaw, roll]` in degrees applied in the
    /// same yaw-pitch-roll order as `placement_turn`.
    pub fn camera_shot(&self, mark_name: &str) -> Option<CameraShot> {
        let mark = self.stage.camera(mark_name)?;
        let local_pos = V3::from_array(mark.position) * GR2_TO_METRES;
        let world_offset = self.rotation.rotate(local_pos);
        let eye = [
            self.origin[0] + world_offset.x,
            self.origin[1] + world_offset.y,
            self.origin[2] + world_offset.z,
        ];
        let angles = mark.angles.unwrap_or([0.0; 3]);
        let local_rot = placement_turn(angles);
        let rotation = turn_product(self.rotation, local_rot).normalized();
        // Stage camera marks store full vertical FOV in degrees (verified
        // frame-by-frame against C2-N2's live cutscene: CAM2=17.6, CAM3=19.2,
        // CAM6=14.8, galaxy_map:CAM3=16.4, captains_locker:CAM2=25.0).
        let fov_degrees = mark.field_of_view.unwrap_or(25.0).clamp(12.0, 75.0);
        Some(CameraShot {
            eye,
            rotation,
            fov_degrees,
        })
    }

    /// What a camera mark has in focus, and the seconds it takes to get there.
    /// A mark that stores no depth of field stands for five zeros, as in the
    /// game. The weakest blur then covers the whole picture, and the camera
    /// does not keep the focus of the one before it.
    pub fn camera_focus(&self, mark_name: &str) -> Option<(Focus, f32)> {
        let mark = self.stage.camera(mark_name)?;
        Some(Focus::of_mark(&mark.depth_of_field.unwrap_or_default()))
    }
}

/// Builds a Bevy camera rotation looking from `eye` toward `target` with `+Y` up.
pub fn look_rotation(eye: [f32; 3], target: [f32; 3]) -> Quat {
    let dir = V3::new(target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]);
    let Some(forward) = dir.normalized() else {
        return Quat::IDENTITY;
    };
    let up = V3::Y;
    let right = forward.cross(up).normalized().unwrap_or(V3::X);
    let true_up = right.cross(forward).normalized().unwrap_or(V3::Y);
    Quat::from_columns(right, true_up, -forward)
}

/// Frames an `auto.<TYPE>` cutscene camera (`OVER_THE_SHOULDER`, `MEDIUM`,
/// `CLOSE_UP`, `MEDIUM_WIDE`, `TWO_SHOT`, `WIDE`) around `subject` and
/// `partner` in Bevy world metres.
pub fn auto_camera_shot(
    preset: &str,
    subject: ActorPose,
    partner: ActorPose,
    reverse_side: bool,
) -> CameraShot {
    let preset = shot_type(preset).to_ascii_uppercase();
    let dx = partner.position[0] - subject.position[0];
    let dz = partner.position[2] - subject.position[2];
    let dist = (dx * dx + dz * dz).sqrt();
    // Unit vector from subject toward partner (or subject's facing if coincident).
    let (fx, fz) = if dist > 0.25 {
        (dx / dist, dz / dist)
    } else {
        (subject.facing[0], subject.facing[2])
    };
    // Side vector perpendicular to subject->partner in Y-up right-handed space:
    // `(fx, 0, fz) x Y = (-fz, 0, fx)`.
    // Verified against BioWare's `cam.auto.2-0.over_the_shoulder` template
    // (position `[+3.07, +1.935, -0.634]`, pitch `-5.5`, yaw `107.96`, FOV `21.0`)
    // and C2-N2's live video: when `reverse_side` is false (NPC speaking), the
    // camera sits to the `-side` of the axis so the player's shoulder frames the
    // left foreground and the NPC sits on the right third; when `reverse_side`
    // is true (player speaking, `AUTO2` mirrored), the side flips so the NPC's
    // shoulder frames the right foreground and the player sits on the left third.
    let side = if reverse_side { 1.0 } else { -1.0 };
    let (sx, sz) = (-fz * side, fx * side);
    let mid = [
        (subject.position[0] + partner.position[0]) * 0.5,
        (subject.position[1] + partner.position[1]) * 0.5,
        (subject.position[2] + partner.position[2]) * 0.5,
    ];
    let sub = subject.position;

    let (eye, target, fov) = match preset.as_str() {
        "CLOSE_UP" | "EXTREME_CLOSE_UP" => {
            let eye = [
                sub[0] + fx * 1.35 + sx * 0.24,
                sub[1] + 1.66,
                sub[2] + fz * 1.35 + sz * 0.24,
            ];
            let target = [sub[0], sub[1] + 1.60, sub[2]];
            (eye, target, 22.0)
        }
        "OVER_THE_SHOULDER" => {
            let d = dist.clamp(1.2, 3.0) + 1.07;
            let eye = [
                sub[0] + fx * d + sx * 0.63,
                sub[1] + 1.93,
                sub[2] + fz * d + sz * 0.63,
            ];
            // Offset the aim point slightly across the axis toward the partner
            // side (`-sx`) so the subject sits cleanly on the opposite rule-of-
            // thirds line while the partner's shoulder frames the foreground.
            let target = [sub[0] - sx * 0.34, sub[1] + 1.62, sub[2] - sz * 0.34];
            (eye, target, 21.0)
        }
        "TWO_SHOT" | "WIDE" => {
            let eye = [mid[0] + sx * 2.8, mid[1] + 1.64, mid[2] + sz * 2.8];
            let target = [mid[0], mid[1] + 1.50, mid[2]];
            (eye, target, 30.0)
        }
        "MEDIUM_WIDE" => {
            let eye = [
                mid[0] + fx * 1.5 + sx * 2.2,
                mid[1] + 1.66,
                mid[2] + fz * 1.5 + sz * 2.2,
            ];
            let target = [
                sub[0] * 0.65 + mid[0] * 0.35,
                sub[1] + 1.54,
                sub[2] * 0.65 + mid[2] * 0.35,
            ];
            (eye, target, 28.0)
        }
        // `MEDIUM` and any unknown auto preset.
        _ => {
            let eye = [
                sub[0] + fx * 1.95 + sx * 0.34,
                sub[1] + 1.66,
                sub[2] + fz * 1.95 + sz * 0.34,
            ];
            let target = [sub[0], sub[1] + 1.56, sub[2]];
            (eye, target, 24.0)
        }
    };
    CameraShot {
        eye,
        rotation: look_rotation(eye, target),
        fov_degrees: fov,
    }
}

/// The ranges and the strongest blur (`near`, `far`, `blur`) of the game's
/// `cam.auto.` templates, by the metres between the two actors in the
/// template's name. Each row holds the medium wide, over-the-shoulder and
/// two-shot templates. These are the game's own values. They serve where a
/// stage names no template for the shot. [`auto_focus`] works the focus
/// distance out, so the templates' own distances are left out here.
const AUTO_RANGES: [(f32, [[f32; 3]; 3]); 14] = [
    (1.0, [[0.05, 7.5, 0.35], [0.1, 0.5, 0.35], [0.0, 0.3, 0.0]]),
    (1.5, [[0.3, 7.5, 0.35], [0.3, 7.5, 0.35], [0.5, 15.0, 0.0]]),
    (2.0, [[0.3, 7.5, 0.35], [0.2, 7.5, 0.35], [0.1, 10.0, 0.25]]),
    (2.5, [[0.2, 7.5, 0.35], [0.2, 7.5, 0.35], [0.0, 15.0, 0.0]]),
    (
        3.0,
        [[0.25, 7.5, 0.35], [0.25, 7.5, 0.35], [0.2, 0.55, 0.0]],
    ),
    (3.5, [[0.3, 10.0, 0.5], [0.3, 10.0, 0.5], [0.3, 10.0, 0.5]]),
    (
        4.0,
        [[0.0, 0.918, 0.0], [0.3, 10.0, 0.5], [0.0, 0.918, 0.0]],
    ),
    (
        4.5,
        [[0.7, 15.0, 0.35], [0.7, 15.0, 0.35], [0.2, 0.65, 0.0]],
    ),
    (5.0, [[0.2, 10.0, 0.5], [0.4, 10.0, 0.5], [0.2, 10.0, 0.0]]),
    (6.0, [[0.3, 10.0, 0.5], [0.4, 10.0, 0.5], [0.3, 10.0, 0.0]]),
    (7.0, [[0.3, 10.0, 0.5], [0.55, 10.0, 0.5], [0.3, 10.0, 0.0]]),
    (
        8.0,
        [[0.4, 10.0, 0.51], [0.6, 10.0, 0.51], [0.4, 10.0, 0.0]],
    ),
    (10.0, [[0.4, 10.0, 0.5], [0.7, 10.0, 0.5], [0.4, 10.0, 0.0]]),
    (
        12.0,
        [[0.5, 10.0, 0.5], [0.75, 10.1, 0.5], [0.5, 10.0, 0.0]],
    ),
];
/// The same for the two templates that hold for every distance.
const AUTO_CLOSE_UP: [f32; 3] = [0.2, 0.5, 0.8];
const AUTO_MEDIUM: [f32; 3] = [0.1, 1.0, 0.4];

/// How far a face lies in front of its head bone, in metres. An automatic
/// shot focuses there, because the templates' ranges in front of the focus
/// can be short and those beyond it are long.
const FACE_DEPTH: f32 = 0.1;

/// The kind of `cam.auto.` template an `auto.<TYPE>` preset stands for: the
/// last part of the template's name.
fn auto_template_kind(preset: &str) -> &'static str {
    match shot_type(preset).to_ascii_uppercase().as_str() {
        "CLOSE_UP" | "EXTREME_CLOSE_UP" => "close_up",
        "OVER_THE_SHOULDER" => "over_the_shoulder",
        "MEDIUM_WIDE" => "medium_wide",
        "TWO_SHOT" | "WIDE" => "two_shot",
        // `auto_camera_shot` films every other preset as a medium shot.
        _ => "medium",
    }
}

/// The template values for a kind of shot of two actors `apart` metres from
/// each other, from the template made for the nearest distance.
fn auto_template_ranges(kind: &str, apart: f32) -> [f32; 3] {
    let column = match kind {
        "close_up" => return AUTO_CLOSE_UP,
        "medium_wide" => 0,
        "over_the_shoulder" => 1,
        "two_shot" => 2,
        _ => return AUTO_MEDIUM,
    };
    let mut nearest = &AUTO_RANGES[0];
    for row in &AUTO_RANGES[1..] {
        if (row.0 - apart).abs() < (nearest.0 - apart).abs() {
            nearest = row;
        }
    }
    nearest.1[column]
}

/// What an automatic shot has in focus: `head`, the head bone of the actor it
/// is of, with a template's ranges and blur.
///
/// The focus distance is an inference. The templates name the distance their
/// own cameras stand at, but the shots here come from the camera table, which
/// stands up to 5 metres away where a template stands 3.5. A template's
/// distance would leave the speaker blurred, so the focus goes to where the
/// face is in this shot.
///
/// A template without a range in front of its focus also has its focus at the
/// camera, so nothing lies in front of it. With the focus on the face, that
/// range of 0 would blur the tip of the nose, so it reaches to the camera
/// instead.
fn auto_focus([near, far, blur]: [f32; 3], shot: &CameraShot, head: V3) -> Focus {
    let forward = shot.rotation.rotate(-V3::Z);
    let away = (head - V3::from_array(shot.eye)).dot(forward) - FACE_DEPTH;
    let depth = (away / GR2_TO_METRES).max(0.01);
    let near = if near > 0.0 { near } else { depth };
    Focus::new(near, far, depth, blur)
}

/// The height of a humanoid's head bone above its feet, in metres, for an
/// actor whose live head is not known. Kira Carsen's and a human player's
/// measure 1.73 m.
pub const DEFAULT_HEAD_HEIGHT: f32 = 1.73;

/// Frames an `auto.<TYPE>` shot the way the game's camera table
/// (`cnvcameratable`) does: from the actors' head bones, with the table's
/// field of view for the distance between them. `subject_head` and
/// `partner_head` are each head's height above its actor's feet. Returns
/// `None` when the table has no rule for the preset, or when a rule's offset
/// is longer than 10 m, which only a typo in the table gives.
#[allow(clippy::too_many_arguments)]
pub fn table_camera_shot(
    table: &crate::camera_table::CameraTable,
    preset: &str,
    subject: ActorPose,
    subject_head: f32,
    partner: ActorPose,
    partner_head: f32,
    reverse_side: bool,
    ots_side_scale: f32,
) -> Option<CameraShot> {
    use crate::camera_table::UNIT_METRES;
    let preset = shot_type(preset).to_ascii_uppercase();
    let rule = table.rule_for_preset(&preset)?;
    let dx = partner.position[0] - subject.position[0];
    let dz = partner.position[2] - subject.position[2];
    let dist = (dx * dx + dz * dz).sqrt();
    let (fx, fz) = if dist > 0.25 {
        (dx / dist, dz / dist)
    } else {
        (subject.facing[0], subject.facing[2])
    };
    // The same side as `auto_camera_shot`, which was matched to the game.
    let side = if reverse_side { 1.0 } else { -1.0 };
    let (sx, sz) = (-fz * side, fx * side);
    let mut position = rule.position_at(dist)?;
    if preset == "OVER_THE_SHOULDER" {
        position[0] *= ots_side_scale;
    }
    let target = rule.target_at(dist)?;
    if position.iter().chain(&target).any(|v| v.abs() > 1.0) {
        return None;
    }
    // An over-the-shoulder shot takes the table's base field of view, 21.2
    // degrees, rather than the 13.8 to 15.2 degrees its distance points give.
    // Four over-the-shoulder shots of the recorded ship droid conversation,
    // in two rooms and from both sides, match the base value. [verify] the
    // other shot types' distance points against a recording.
    let fov = if preset == "OVER_THE_SHOULDER" {
        rule.fov.or_else(|| rule.fov_at(dist))?
    } else {
        rule.fov_at(dist)?
    }
    .clamp(10.0, 75.0);
    let head = |pose: ActorPose, height: f32| {
        [
            pose.position[0],
            pose.position[1] + height,
            pose.position[2],
        ]
    };
    // An offset from `anchor`: across (`v[0]`), down (`v[1]`) and toward the
    // other actor (`v[2]`), along `forward` and `across`.
    let place = |anchor: [f32; 3], forward: (f32, f32), across: (f32, f32), v: [f32; 3]| {
        [
            anchor[0] + (across.0 * v[0] + forward.0 * v[2]) * UNIT_METRES,
            anchor[1] - v[1] * UNIT_METRES,
            anchor[2] + (across.1 * v[0] + forward.1 * v[2]) * UNIT_METRES,
        ]
    };
    let speaker = head(subject, subject_head);
    let eye = if preset == "OVER_THE_SHOULDER" {
        // Placed from the listener's head, facing the speaker.
        place(
            head(partner, partner_head),
            (-fx, -fz),
            (-sx, -sz),
            position,
        )
    } else {
        place(speaker, (fx, fz), (sx, sz), position)
    };
    let look = place(speaker, (fx, fz), (sx, sz), target);
    Some(CameraShot {
        eye,
        rotation: look_rotation(eye, look),
        fov_degrees: fov,
    })
}

/// Marks a gesture that is a placeable's state change (`Set State
/// Idle_Landed`): the rest names the state, and the viewer plays the clip its
/// rig's folder holds for it ([`placeable_state_clips`]).
pub const PLACEABLE_STATE: &str = "placeable state:";

/// The clips a rig's folder may hold for a state, best first. A state names
/// a resting pose (`Idle_Landed` is `mv_landed_idle`, `Idle_Hover` is
/// `mv_hover`, `Idle_Hidden` is `mv_hidden_idle`, `Idle_Hover_Backward` is
/// `mv_hover_back`); a state with no clip of its own falls back to the one
/// its first words name.
pub fn placeable_state_clips(state: &str) -> Vec<String> {
    let lower = state.trim().to_ascii_lowercase();
    let bare = lower.strip_prefix("idle_").unwrap_or(&lower);
    let words: Vec<String> = bare
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            if w == "backward" {
                "back".into()
            } else {
                w.to_string()
            }
        })
        .collect();
    let mut out = Vec::new();
    for n in (1..=words.len()).rev() {
        let name = words[..n].join("_");
        out.push(format!("mv_{name}_idle"));
        out.push(format!("mv_{name}"));
        if n > 1 && name.ends_with("_back") {
            out.push(format!("mv_{}_idle_spun", words[..n - 1].join("_")));
        }
    }
    out
}

impl Director {
    /// What a placeable's state change does on top of recording it: the
    /// placeable is shown or hidden as its rig is drawn in that state (its
    /// `dyn.` record's own per-state list, in [`Self::prop_states`]), and goes
    /// to the state's resting clip. A change queued after the current state
    /// waits for an animation to end; with none yet played on the placeable
    /// it is the same as a change at once, and otherwise it is left to the
    /// clips the scene plays.
    fn placeable_state_effects(&mut self, event: &CutsceneEvent) -> Vec<CutsceneEvent> {
        let CutsceneEvent::PlaceableState {
            target: target @ ActorTarget::CastNpc(fqn),
            state,
            queued,
        } = event
        else {
            return Vec::new();
        };
        if !fqn.starts_with("plc.") {
            return Vec::new();
        }
        let first = !self.props_placed.contains(fqn) && !self.props_stated.contains(fqn);
        if *queued && !first {
            return Vec::new();
        }
        self.props_stated.insert(fqn.clone());
        let mut out = Vec::new();
        let lower = state.trim().to_ascii_lowercase();
        let shown = self.prop_states.get(fqn).and_then(|states| {
            states
                .get(&lower)
                .or_else(|| states.get(&format!("idle_{lower}")))
                .copied()
        });
        if let Some(shown) = shown {
            out.push(CutsceneEvent::HideActor {
                target: target.clone(),
                hidden: !shown,
            });
        }
        out.push(CutsceneEvent::PlayGesture {
            target: target.clone(),
            action: format!("{PLACEABLE_STATE}{}", state.trim()),
            play: Playback::default(),
            looping: true,
            queued: false,
        });
        out
    }
}

/// Marks a gesture whose clip depends on the actor's weapon
/// (`Play WeaponType Animation`): the rest of the action names the role.
pub const WEAPON_ROLE: &str = "weapon role:";

/// The clip a `Play WeaponType Animation` role plays for a weapon kind, as
/// the humanoid clip names lay them out: `Kill (…)` is the weapon's finishing
/// strike (`cb_saber_kill_attack_right_1`), `Walk Enter (Ready)` and its kin
/// the weapon's stance walk or run in (`mv_rifle_ready_walk_enter`). The
/// role's stance in brackets picks `ready` or `threaten`; `Test` roles are
/// the editor's own.
pub fn weapon_role_clip(role: &str, weapon: swtor_world::clipset::Weapon) -> Option<String> {
    use swtor_world::clipset::Weapon;
    let role = role.trim().to_ascii_lowercase();
    let token = weapon.token();
    let stance = if role.contains("threaten") {
        "threaten"
    } else {
        "ready"
    };
    // A staff's stance clips name it `pole_saber`; its strikes, `pole`.
    let walker = if weapon == Weapon::Staff {
        "pole_saber"
    } else {
        token
    };
    if role.starts_with("kill") {
        Some(format!("cb_{token}_kill_attack_right_1"))
    } else if role.starts_with("walk enter") {
        Some(format!("mv_{walker}_{stance}_walk_enter"))
    } else if role.starts_with("run enter") {
        Some(format!("mv_{walker}_{stance}_run_enter"))
    } else if role.starts_with("threaten") {
        Some(format!("mv_{walker}_threaten_walk_enter"))
    } else {
        None
    }
}

/// Turns a cutscene `Play Animation` action argument such as
/// `_conversation._standing.hand.dl_2hand_10`, `robodirector.dl_righthand_16`,
/// or `creature.ProtocolDroid.ConversationRightHandUp` into ordered `.jba`
/// clip stem candidates to search under a body type's animation folder.
pub fn gesture_clip_candidates(action: &str) -> Vec<String> {
    let stem = action.trim().rsplit('.').next().unwrap_or("").trim();
    if stem.is_empty() {
        return vec![];
    }
    let mut out = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    let lower = stem.to_ascii_lowercase();
    // `holocall.talk_loop`, which a holocom stage's PC1 plays, is the
    // humanoid folders' `as_holocom_talk_loop` (the holocom action state).
    let group = action
        .trim()
        .rsplit('.')
        .nth(1)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if group == "holocall" || group == "holocom" {
        push(format!("as_holocom_{lower}"));
    }
    // Bare posture names such as `po_meditate`, `po_sit_ground_1`, and
    // `po_arms_crossed` are stored in animation libraries under `_idle` or
    // `_loop` clips. Try those before the bare stem so substring matching
    // cannot pick a shorter transition clip like `po_meditate_end`.
    if lower.starts_with("po_")
        && !lower.ends_with("_idle")
        && !lower.ends_with("_loop")
        && !lower.ends_with("_start")
        && !lower.ends_with("_end")
        && !lower.contains("_to_")
    {
        push(format!("{lower}_idle"));
        push(format!("{lower}_loop"));
        push(format!("{lower}_idle_01"));
        push(format!("{lower}_loop_01"));
    }
    push(lower.clone());
    // `_conversation._standing.movement.enters.enter` and `….exits.exit`
    // name the network's plain walk in and out, which every humanoid folder
    // holds as `mv_walk_normal_enter` and `mv_walk_normal_exit`.
    if lower == "enter" || lower == "exit" {
        push(format!("mv_walk_normal_{lower}"));
    }
    if let Some(rest) = stem.strip_prefix("Conversation") {
        let snake = camel_to_dl_snake(rest);
        push(format!("dl_{snake}"));
    }
    if !lower.starts_with("dl_") && !lower.starts_with("mv_") {
        push(format!("dl_{lower}"));
    }
    out
}

/// Converts SWTOR's `Conversation*` gesture suffixes (`RightHandUp`,
/// `TwoHandStop`, `LookRight`, `Agree`, `Shrug`) to their `.jba` stems
/// (`righthand_up`, `2hand_stop`, `look_right`, `agree`, `shrug`).
fn camel_to_dl_snake(s: &str) -> String {
    let replaced = s
        .replace("TwoHand", "2hand_")
        .replace("RightHand", "righthand_")
        .replace("LeftHand", "lefthand_");
    let mut out = String::new();
    let mut prev_sep = true;
    for ch in replaced.chars() {
        if ch == '_' {
            if !prev_sep {
                out.push('_');
                prev_sep = true;
            }
            continue;
        }
        if ch.is_ascii_uppercase() && !prev_sep {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
        prev_sep = false;
    }
    out.trim_matches('_').to_string()
}

/// Which actor in the scene a timeline action targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActorTarget {
    Player,
    PrimaryNpc,
    CastNpc(String),
    /// Another member of the player's group (`PLAYER 2` to `PLAYER 4`), which
    /// the viewer does not draw yet.
    Party(u8),
    /// A companion slot (`CC 1` to `CC 4`), resolved to the active companion
    /// or the nth unlocked non-excluded companion.
    Companion(u8),
}

/// The name an actor goes by, from its record (`npc.….overseer_harkun`) or
/// its spawner (`Overseer_Harkun`): the last part, letters and digits only.
pub fn actor_name(record: &str) -> String {
    record
        .rsplit('.')
        .next()
        .unwrap_or(record)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Runs `f` with the normalized [`actor_name`] of `record` without heap
/// allocation for names up to 128 ASCII alphanumeric bytes.
fn with_actor_name<R>(record: &str, f: impl FnOnce(&str) -> R) -> R {
    let tail = record.rsplit('.').next().unwrap_or(record);
    let mut buf = [0u8; 128];
    let mut len = 0;
    let mut iter = tail
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| b.to_ascii_lowercase());
    for b in iter.by_ref() {
        if len < buf.len() {
            buf[len] = b;
            len += 1;
        } else {
            let mut owned = String::with_capacity(len + 32);
            owned.push_str(std::str::from_utf8(&buf[..len]).unwrap());
            owned.push(b as char);
            owned.extend(iter.map(|c| c as char));
            return f(&owned);
        }
    }
    let s = std::str::from_utf8(&buf[..len]).unwrap();
    f(s)
}

/// Whether a body called `body` may stand in for the actor `wanted` though
/// its name says more (a stage's own variant, `overseer_harkun_intro` for
/// `overseer_harkun`). One that is itself in the `cast` under its whole name
/// is someone else (`guard_captain` is not `guard`). All are [`actor_name`]s.
pub fn is_variant(body: &str, wanted: &str, cast: &HashSet<String>) -> bool {
    !wanted.is_empty() && body != wanted && body.contains(wanted) && !cast.contains(body)
}

/// The body that plays the record `wanted`: the first of exactly its name,
/// else the first variant of it.
pub fn body_of<'a, T>(
    wanted: &str,
    cast: &HashSet<String>,
    bodies: impl IntoIterator<Item = (&'a str, T)>,
) -> Option<T> {
    let wanted = actor_name(wanted);
    if wanted.is_empty() {
        return None;
    }
    let mut variant = None;
    for (name, body) in bodies {
        enum Match {
            Exact,
            Variant,
            None,
        }
        let matched = with_actor_name(name, |norm| {
            if norm == wanted {
                Match::Exact
            } else if variant.is_none() && is_variant(norm, &wanted, cast) {
                Match::Variant
            } else {
                Match::None
            }
        });
        match matched {
            Match::Exact => return Some(body),
            Match::Variant => variant = Some(body),
            Match::None => {}
        }
    }
    variant
}

/// Starts the name of an actor or speaker the install has no record of. The
/// rest is its id. Nobody plays such an actor.
const UNKNOWN_ACTOR: &str = "unknown:";

/// The area's own NPCs as the player's missions have them just now. A story
/// character often stands in an area several times over, a copy for each part
/// of the story (`ranna_taoven`, `ranna_taoven_alt`, …), with all but one out
/// of sight.
#[derive(Debug, Clone, Default)]
pub struct AreaCast {
    /// The spawners whose NPC is out of sight.
    pub away: HashSet<String>,
    /// The [`actor_name`]s of those in sight near the player, whether or not
    /// their bodies have loaded.
    pub here: Vec<String>,
    /// The records of those out of sight who share their spawner's name with
    /// one in sight: only by record is a body told to be theirs.
    pub twins: HashSet<String>,
}

impl AreaCast {
    /// `npcs`: each NPC's spawner and its record, whether it is out of sight,
    /// and whether it is near the player. Of two spawners of one name, the
    /// one in sight speaks for both.
    pub fn new<'a>(npcs: impl IntoIterator<Item = (&'a str, &'a str, bool, bool)>) -> AreaCast {
        let mut out = AreaCast::default();
        let mut shown = HashSet::new();
        let mut shown_records = HashSet::new();
        let mut away_records = Vec::new();
        for (name, record, away, near) in npcs {
            if away {
                out.away.insert(name.to_string());
                away_records.push((name, record));
            } else {
                shown.insert(name.to_string());
                shown_records.insert(record);
                if near {
                    out.here.push(actor_name(name));
                }
            }
        }
        out.away.retain(|name| !shown.contains(name));
        out.twins = away_records
            .into_iter()
            .filter(|(name, record)| shown.contains(*name) && !shown_records.contains(record))
            .map(|(_, record)| record.to_string())
            .collect();
        out
    }

    /// [`body_of`], choosing someone in sight over a copy that is not. None
    /// while the one in sight has yet to load: taking another meanwhile drew
    /// both once it had.
    pub fn body_of<'a, T>(
        &self,
        wanted: &str,
        cast: &HashSet<String>,
        bodies: impl IntoIterator<Item = (&'a str, T)>,
    ) -> Option<T> {
        let short = actor_name(wanted);
        if short.is_empty() {
            return None;
        }
        let mut present_variant = None;
        let mut away_exact = None;
        let mut away_variant = None;
        for (name, body) in bodies {
            let is_away = self.away.contains(name);
            enum Match {
                Exact,
                Variant,
                None,
            }
            let check_variant = if is_away {
                away_exact.is_none() && away_variant.is_none()
            } else {
                present_variant.is_none()
            };
            let matched = with_actor_name(name, |norm| {
                if norm == short {
                    Match::Exact
                } else if check_variant && is_variant(norm, &short, cast) {
                    Match::Variant
                } else {
                    Match::None
                }
            });
            if is_away {
                match matched {
                    Match::Exact if away_exact.is_none() => away_exact = Some(body),
                    Match::Variant if away_variant.is_none() => away_variant = Some(body),
                    _ => {}
                }
            } else {
                match matched {
                    Match::Exact => return Some(body),
                    Match::Variant => present_variant = Some(body),
                    Match::None => {}
                }
            }
        }
        if present_variant.is_some() {
            return present_variant;
        }
        let coming = self
            .here
            .iter()
            .any(|name| *name == short || is_variant(name, &short, cast));
        if coming {
            return None;
        }
        away_exact.or(away_variant)
    }

    /// The body that plays the record `wanted` in a scene. The face, the
    /// gestures, the camera and the effects all ask here, so they agree.
    ///
    /// `area` holds the area's bodies, each with its spawner's name and
    /// record. A twin's body is left out. `spawned` holds the bodies the
    /// scene dressed for itself, by record. They come first in a holocom
    /// call (`call`), where the caller is the projection and not the person
    /// standing elsewhere.
    pub fn scene_body<'a, T>(
        &self,
        wanted: &str,
        cast: &HashSet<String>,
        call: bool,
        area: impl IntoIterator<Item = (&'a str, Option<&'a str>, T)>,
        spawned: impl IntoIterator<Item = (&'a str, T)> + Clone,
    ) -> Option<T> {
        if wanted.starts_with(UNKNOWN_ACTOR) {
            return None;
        }
        if call && let Some(body) = body_of(wanted, cast, spawned.clone()) {
            return Some(body);
        }
        let area = area
            .into_iter()
            .filter(|(_, record, _)| !record.is_some_and(|r| self.twins.contains(r)))
            .map(|(name, _, body)| (name, body));
        self.body_of(wanted, cast, area.chain(spawned))
    }
}

/// Every actor name a conversation knows, from its cast list and speakers.
pub fn cast_names<'a>(records: impl IntoIterator<Item = &'a String>) -> HashSet<String> {
    records
        .into_iter()
        .map(|r| actor_name(r))
        .filter(|n| !n.is_empty())
        .collect()
}

/// The id the game gives the record `name`, made from the name alone: the
/// 64-bit FNV-1a hash of the upper-case name, with its top 16 bits folded
/// into the rest. All 79,253 `npc.` and `plc.` records of the install fit.
pub fn record_id(name: &str) -> u64 {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte.to_ascii_uppercase())).wrapping_mul(0x0100_0000_01b3)
    });
    (0xe000 << 48) | ((hash & 0xffff_ffff_ffff) ^ (hash >> 48))
}

/// Names the speakers, listeners and stage actors the install has no record
/// of after the conversation's cast list, which still has the record's name.
pub fn name_from_cast(conversation: &Conversation, records: &mut HashMap<u64, String>) {
    let cast: HashMap<u64, &String> = conversation
        .cast
        .iter()
        .filter(|(_, name)| !name.is_empty())
        .map(|(_, name)| (record_id(name), name))
        .collect();
    let said = conversation
        .nodes
        .iter()
        .flat_map(|node| [node.speaker, node.listener])
        .flatten();
    let staged = conversation
        .stage_groups
        .iter()
        .flat_map(|group| group.npcs.iter().map(|(npc, _)| *npc));
    for id in said.chain(staged) {
        if let Some(name) = cast.get(&id) {
            records.entry(id).or_insert_with(|| (*name).clone());
        }
    }
}

/// The speaker without a name who is the main NPC, whose record is `main`.
/// That is the only one without a name to say a line in the whole
/// conversation, when the main NPC says none under its own name.
pub fn unnamed_lead(
    conversation: &Conversation,
    records: &HashMap<u64, String>,
    main: Option<&str>,
) -> Option<u64> {
    let main = main?;
    let mut unnamed = None;
    for node in conversation.nodes.iter().filter(|n| n.line.is_some()) {
        let Some(id) = node.speaker else { continue };
        match records.get(&id) {
            Some(record) if same_actor(record, main) => return None,
            Some(_) => {}
            None if *unnamed.get_or_insert(id) != id => return None,
            None => {}
        }
    }
    unnamed
}

/// Whether two records are the same character: the same record, or two that
/// end in the same name.
fn same_actor(a: &str, b: &str) -> bool {
    let last = |s: &str| s.rsplit('.').next().unwrap_or(s).replace('_', "");
    a.eq_ignore_ascii_case(b) || last(a).eq_ignore_ascii_case(&last(b))
}

/// The records of those who speak in the scene that starts at node `at`,
/// the nearest first. A conversation can hold a story's every scene, so its
/// first speaker need not be in this one. Every speaker, in the file's
/// order, when nobody is named from `at` on.
pub fn scene_speakers(
    conversation: &Conversation,
    at: Option<i64>,
    records: &HashMap<u64, String>,
) -> Vec<String> {
    let mut ids: Vec<u64> = Vec::new();
    let mut seen = HashSet::new();
    let mut queue: std::collections::VecDeque<i64> = at.into_iter().collect();
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(node) = conversation.resolve(id) {
            ids.extend(node.speaker);
            queue.extend(node.next.iter().copied());
        }
    }
    if !ids.iter().any(|id| records.contains_key(id)) {
        ids = conversation
            .nodes
            .iter()
            .filter_map(|n| n.speaker)
            .collect();
    }
    let mut out: Vec<String> = Vec::new();
    for record in ids.iter().filter_map(|id| records.get(id)) {
        if !out.contains(record) {
            out.push(record.clone());
        }
    }
    out
}

/// The record the scene's main NPC plays, so its lines are the ones that
/// record speaks and no one else's. `names` are what its body goes by (its
/// spawner's name or record), the surest first. A body no speaker or cast
/// member is named after is taken for the first of `speakers` who has no body
/// of their own (`has_body`).
pub fn main_record(
    names: &[&str],
    speakers: &[String],
    cast: &[String],
    has_body: impl Fn(&str) -> bool,
) -> Option<String> {
    let names: Vec<String> = names
        .iter()
        .map(|n| actor_name(n))
        .filter(|n| !n.is_empty())
        .collect();
    if names.is_empty() {
        return None;
    }
    let records = || speakers.iter().chain(cast).map(|r| (actor_name(r), r));
    names
        .iter()
        .find_map(|name| records().find(|(r, _)| r == name))
        .or_else(|| {
            names.iter().find_map(|name| {
                records()
                    .filter(|(r, _)| !r.is_empty() && (name.contains(r) || r.contains(name)))
                    // The one that says the most of the name, the first of equals.
                    .min_by_key(|(r, _)| r.len().abs_diff(name.len()))
            })
        })
        .map(|(_, record)| record)
        .or_else(|| speakers.iter().find(|r| !has_body(r)))
        .cloned()
}

const INFO_ROWS_FIELD: u64 = 0x4000_000a_4e63_e822;
const EXCLUDE_FROM_CINEMATICS_FIELD: u64 = 0x4000_0042_a56b_f083;

/// Reads `ExcludeFromCinematics` flags from `chrCompanionInfo_Prototype`
/// fields, returning the set of companion spec IDs that stay out of cutscenes.
pub fn companion_cinematic_exclusions_from_fields(
    fields: &fmt_swtor::gom::fields::Fields,
) -> std::collections::HashSet<u64> {
    use fmt_swtor::gom::fields::Value;
    let mut excluded = std::collections::HashSet::new();
    let Some(Value::Map(rows)) = fields
        .fields
        .iter()
        .find(|f| f.id == INFO_ROWS_FIELD)
        .map(|f| &f.value)
    else {
        return excluded;
    };
    for (key, value) in rows {
        let Value::Ref(spec_id) = key else { continue };
        let Value::Object(row) = value else { continue };
        if row
            .iter()
            .any(|f| f.id == EXCLUDE_FROM_CINEMATICS_FIELD && matches!(f.value, Value::Bool(true)))
        {
            excluded.insert(*spec_id);
        }
    }
    excluded
}

/// Loads `ExcludeFromCinematics` companion spec IDs from the install's
/// `chrCompanionInfo_Prototype`.
pub fn companion_cinematic_exclusions(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
) -> std::collections::HashSet<u64> {
    catalog
        .fields_by_name(install, crate::companions::INFO_TABLE)
        .map(|fields| companion_cinematic_exclusions_from_fields(&fields))
        .unwrap_or_default()
}

/// Resolves `ActorTarget::Companion(slot)` (`1..=4`) to a companion `spec_id`.
///
/// Slot 1 maps to the currently summoned companion when one is unlocked and
/// not excluded by `ExcludeFromCinematics`. Otherwise, and for slots `2..=4`,
/// slots are filled in deterministic roster order from the remaining unlocked,
/// non-excluded companions. Returns `None` when `slot == 0` or fewer than
/// `slot` eligible companions are unlocked.
pub fn resolve_companion_slot(
    slot: u8,
    roster: &sim::companions::CompanionRoster,
    excluded_from_cinematics: &std::collections::HashSet<u64>,
) -> Option<u64> {
    if slot == 0 {
        return None;
    }
    let active = roster
        .summoned_id()
        .filter(|id| !excluded_from_cinematics.contains(id));
    let mut ordered = Vec::new();
    if let Some(id) = active {
        ordered.push(id);
    }
    for c in roster.iter() {
        if c.unlocked && !excluded_from_cinematics.contains(&c.spec_id) && Some(c.spec_id) != active
        {
            ordered.push(c.spec_id);
        }
    }
    ordered.get(usize::from(slot - 1)).copied()
}

/// Where a cutscene actor should turn its head and neck.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookAtTarget {
    /// Disable head tracking and return to neutral.
    Off,
    /// Look at another actor in the scene.
    Actor(ActorTarget),
}

/// A posture named by a `Set Posture` or `Snap To Posture` action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Posture {
    /// Stand the actor up into its body's own pose, which `Normal` names.
    Normal,
    /// Hold the named `.jba` clip, such as `po_arms_crossed`.
    Clip(String),
}

/// Reads a `Set Posture` argument. `Normal` has no clip of its own, so it asks
/// for a reset instead of a clip lookup that would fail and leave the actor in
/// the previous posture.
pub fn posture_action(action: &str) -> Posture {
    let name = action.trim();
    if name.is_empty() || name.eq_ignore_ascii_case("normal") {
        Posture::Normal
    } else {
        Posture::Clip(name.to_string())
    }
}

/// How an animation or posture action plays its clip, from the action's
/// parameters (`start=0.40;end=100.00;speed=0.8500;blendTime=0.00;`).
///
/// Across every conversation in the install, the parameters on these actions
/// are `start` (80,000 actions), `blendTime` (54,000), `speed` (41,000),
/// `end` (9,400), `rotation` (5,100), `freeze` (3,400) and `playBackwards`
/// (880). `Snap To Posture` also has `overridePositionX`,
/// `overridePositionZ` and `overrideRotationY` on 3 actions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    /// Seconds into the clip where it starts.
    pub start: f32,
    /// Seconds into the clip where it stops, when the action gives one. The
    /// value is often past the clip's end (`end=100.00`), which means the
    /// clip's own end.
    pub end: Option<f32>,
    /// How fast the clip plays: 1 is its own speed. Most actions slow their
    /// gestures down, to 0.7 or 0.8.
    pub speed: f32,
    /// Seconds the clip takes to blend in, when the action gives more than
    /// 0. Of the 54,000 actions with a `blendTime`, 48,000 give 0, so 0 is
    /// taken to mean the usual blend.
    pub blend: Option<f32>,
    /// The action gives `blendTime=0` outright. A movement clip that says so
    /// cuts in: a walk-in (`mv_walk_observing_enter_02b`) starts metres
    /// from the mark it ends on, and blending into it slid the body back
    /// to its start before it walked forward again.
    pub cut: bool,
    /// The actor holds the single frame at `start` and does not play on
    /// (`freeze=true`). Death poses and a held Force push use it.
    pub freeze: bool,
    /// The clip plays backwards from `start` (`playBackwards=true`).
    pub backwards: bool,
    /// Degrees the actor turns from its mark while the action plays
    /// (`rotation`, from -27 to 18 in practice). Positive turns to the
    /// actor's left, as a positive yaw does.
    pub rotation: f32,
    /// Metres the actor moves from its mark, along its own right and its own
    /// facing (`overridePositionX`, `overridePositionZ`).
    pub offset: [f32; 2],
}

impl Default for Playback {
    fn default() -> Self {
        Playback {
            start: 0.0,
            end: None,
            speed: 1.0,
            blend: None,
            cut: false,
            freeze: false,
            backwards: false,
            rotation: 0.0,
            offset: [0.0, 0.0],
        }
    }
}

impl Playback {
    /// The playback an action's parameters ask for.
    pub fn of(action: &fmt_swtor::cnv::TimelineAction) -> Self {
        let speed = action
            .param_f32("speed")
            .filter(|s| *s > 0.0)
            .unwrap_or(1.0);
        Playback {
            start: action.param_f32("start").unwrap_or(0.0).max(0.0),
            end: action.param_f32("end").filter(|e| *e > 0.0),
            speed,
            blend: action.param_f32("blendTime").filter(|b| *b > 0.0),
            cut: action.param_f32("blendTime").is_some_and(|b| b <= 0.0),
            freeze: action.param_bool("freeze").unwrap_or(false),
            backwards: action.param_bool("playBackwards").unwrap_or(false),
            rotation: action.param_f32("rotation").unwrap_or(0.0)
                + action.param_f32("overrideRotationY").unwrap_or(0.0),
            offset: [
                action.param_f32("overridePositionX").unwrap_or(0.0),
                action.param_f32("overridePositionZ").unwrap_or(0.0),
            ],
        }
    }
}

/// A weapon a `Equip Weapon` action asks the actor to hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Weapon {
    /// Empty hands (`NONE`, `false`): the actor's weapon goes away.
    None,
    /// The actor draws the weapon it already carries. The action names the
    /// slot (`PRIMARY MELEE`, `SECONDARY RANGED`, `RIGHT HAND`) or the weapon
    /// kind (`cbtType_lightsaber`) when it carries a name, and `None` when it
    /// only says `true`.
    Drawn(Option<String>),
}

/// Reads an `Equip Weapon` argument. The install's actions name a slot, a
/// `cbtType_*` kind, `NONE`, or a plain `true`/`false` flag. Anything that is
/// not a way to empty the hands draws a weapon.
pub fn equip_weapon_action(action: &str) -> Weapon {
    let name = action.trim();
    if name.is_empty()
        || name.eq_ignore_ascii_case("none")
        || name.eq_ignore_ascii_case("false")
        || name == "0"
    {
        Weapon::None
    } else if name.eq_ignore_ascii_case("true") || name == "1" {
        Weapon::Drawn(None)
    } else {
        Weapon::Drawn(Some(name.to_string()))
    }
}

/// Reads a `true`/`false` action argument, falling back to `default` when the
/// game leaves it out or stores something else.
fn action_bool(arg: &str, default: bool) -> bool {
    match arg.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => true,
        "false" | "0" => false,
        _ => default,
    }
}

/// How a scene draws its holograms while they are Force ghosts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GhostLook {
    /// The colour of the glow around the body, from 0 to 1.
    pub hue: [f32; 3],
    /// How much of the body's own colour shows.
    pub blend: f32,
    /// The highest opacity of the body.
    pub transparency: f32,
    /// The width of the glow's blur.
    pub blur: f32,
    /// How many samples the blur takes.
    pub samples: u32,
}

impl GhostLook {
    /// The look a `Change Hologram Mode` action asks for. `None` is the
    /// projector's look, which every other argument brings back. `previous` is
    /// the ghost look the scene asked for last.
    fn of(action: &TimelineAction, previous: Option<Self>) -> Option<Self> {
        let light = Self {
            hue: [0.3294, 0.5, 1.0],
            blend: 0.35,
            transparency: 0.8,
            blur: 7.0,
            samples: 31,
        };
        match action.arg.trim().to_ascii_uppercase().as_str() {
            "FORCE GHOST(LIGHT)" => Some(light),
            "FORCE GHOST(NEUTRAL)" => Some(Self {
                hue: [0.4706; 3],
                blend: 0.5,
                transparency: 0.5,
                ..light
            }),
            "FORCE GHOST(DARK)" => Some(Self {
                hue: [0.4706, 0.1098, 0.0471],
                blend: 0.3,
                transparency: 0.75,
                ..light
            }),
            "FORCE GHOST(MANUAL)" => {
                let number = |key: &str, default: f32| action.param_f32(key).unwrap_or(default);
                let colour =
                    |key: &str, default: f32| action.param_f32(key).map_or(default, |v| v / 255.0);
                Some(Self {
                    hue: [
                        colour("Red", light.hue[0]),
                        colour("Green", light.hue[1]),
                        colour("Blue", light.hue[2]),
                    ],
                    blend: number("ForceGhostBlend", light.blend),
                    transparency: number("Transparency", light.transparency),
                    blur: number("GaussianSigma", light.blur),
                    samples: number("KernelSample", light.samples as f32).clamp(1.0, 31.0) as u32,
                })
            }
            "FORCE GHOST(PREVIOUS)" => Some(previous.unwrap_or(light)),
            _ => None,
        }
    }
}

/// One event produced by [`Director`] as a cutscene timeline runs.
#[derive(Debug, Clone, PartialEq)]
pub enum CutsceneEvent {
    Camera {
        shot: CameraShot,
        label: String,
    },
    PlaceActor {
        target: ActorTarget,
        pose: ActorPose,
    },
    PlayGesture {
        target: ActorTarget,
        action: String,
        /// How the clip plays: where it starts and stops, how fast, and so on.
        play: Playback,
        looping: bool,
        queued: bool,
    },
    SetPosture {
        target: ActorTarget,
        posture: Posture,
        /// `Snap To Posture` applies the pose without a crossfade.
        snap: bool,
        /// How the posture's clip plays.
        play: Playback,
    },
    EquipWeapon {
        target: ActorTarget,
        weapon: Weapon,
    },
    HideHelmet {
        target: ActorTarget,
        hidden: bool,
    },
    LookAt {
        target: ActorTarget,
        look_at: LookAtTarget,
    },
    HideActor {
        target: ActorTarget,
        hidden: bool,
    },
    Fade {
        to_black: bool,
        seconds: f32,
    },
    /// A full-screen interface overlay fading in or out (`Fade to Overlay`,
    /// `Fade from Overlay`): `screen` is the name the conversation gives
    /// (`Security_Cam_Cinematic`), `overlay` what the install's tables make
    /// of it, `None` when they name no such screen.
    Overlay {
        screen: String,
        overlay: Option<crate::overlays::OverlayScreen>,
        on: bool,
        seconds: f32,
    },
    PlayMusic {
        cue: String,
    },
    CameraShake {
        preset: String,
        intensity: f32,
        duration: f32,
    },
    HologramMode {
        target: ActorTarget,
        enabled: bool,
        /// Drawn as a Force ghost rather than a projector hologram.
        ghost: bool,
    },
    /// The scene's holograms, which are `actors` now, change their look
    /// (`Change Hologram Mode`). It makes nobody a hologram.
    HologramLook {
        ghost: Option<GhostLook>,
        actors: Vec<ActorTarget>,
    },
    /// A Wwise sound event to start (`Play SFX`, `Play SFX From Camera`,
    /// `Start Looping Sound`) or, with `stop`, to stop (`Stop Looping Sound`).
    Sound {
        event: String,
        stop: bool,
    },
    /// An effect spec (`fxtest/fxtest_jfoote_agentship_takeoff_effects`) to
    /// start on an actor (`Play VFX`, `Play Targeted VFX`) or, with `stop`,
    /// to stop there (`Stop Character VFX`).
    Effect {
        target: ActorTarget,
        fx: String,
        stop: bool,
    },
    /// An effect script (`epp.cine.blasters.blaster_rifle_straight_shot`)
    /// run on an actor (`Play Appearance`): its effects, sounds and shakes.
    Appearance {
        target: ActorTarget,
        script: String,
    },
    /// An actor drawn at a scale (`Scale Actor`; 0 makes it vanish).
    ScaleActor {
        target: ActorTarget,
        scale: f32,
    },
    /// The scene's character lighting changes (`Set CSS Enabled`, `Adjust
    /// Auto Lighting`, `Enable Auto Lighting`).
    Lighting(LightingChange),
    /// Cloth simulation on or off for every character in the scene (`Set
    /// Global Cloth Simulation`).
    ClothSimulation {
        enabled: bool,
    },
    /// A placeable goes to one of its animation states (`Set Dynamic
    /// Placeable State`, `Set Cinematic Dynamic Placeable State`, `Queue Dyn
    /// State Change`, `Set State`, `Transition to State`): `Destroyed`,
    /// `Intact_Open_Empty`, `Idle_Hangar`.
    PlaceableState {
        target: ActorTarget,
        state: String,
        /// Queued after the current state rather than at once.
        queued: bool,
    },
    /// One piece of a cast placeable shown or hidden (`Set Dyn Piece Visible`,
    /// `Set Dyn Piece Invisible`). This is for pieces that are effects, such as
    /// smoke in a hallway. The placeable's body is shown and hidden by
    /// [`CutsceneEvent::HideActor`], which the same action can also give.
    PlaceablePiece {
        /// The placeable's `plc.` record.
        record: String,
        /// The piece's place in the record's list, from 1.
        piece: usize,
        shown: bool,
    },
    /// A group of placeables shown or hidden (`Set Dyn Group Visible`, `Set
    /// Dyn Group Invisible`, `Set Visible`): the arg names the group, or is
    /// `1` for the actor's own group.
    DynGroupVisible {
        target: ActorTarget,
        group: String,
        visible: bool,
    },
    /// A character's movement foley (footsteps, cloth rustle) turned on or
    /// off (`Start Character Foley`, `Stop Character Foley`).
    Foley {
        target: ActorTarget,
        on: bool,
    },
}

/// A change to the character lighting a scene asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum LightingChange {
    /// `Set CSS Enabled`: the cinematic character light rig on or off, with
    /// any of its key and ambient lights the action overrides. Directions
    /// are (horizontal, vertical) degrees relative to the camera; colours are
    /// display RGB.
    Css {
        enabled: bool,
        key_direction: Option<[f32; 2]>,
        key_color: Option<[f32; 3]>,
        ambient_direction: Option<[f32; 2]>,
        ambient_color: Option<[f32; 3]>,
        environment_intensity: Option<f32>,
    },
    /// `Enable Auto Lighting`: the camera-relative auto light on or off.
    Auto { enabled: bool },
    /// `Adjust Auto Lighting`: where the camera-relative auto light comes
    /// from (degrees) and how strong it is.
    AutoAdjust {
        horizontal_deg: f32,
        vertical_deg: f32,
        intensity: f32,
    },
}

/// Tracks the current fullscreen fade-to-black / fade-from-black opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FadeState {
    pub alpha: f32,
    pub target: f32,
    pub speed: f32,
    /// How long a fade to black may hold before it lifts by itself
    /// (`Override Fade Timeout`), and how long it has held.
    pub timeout: Option<f32>,
    pub held: f32,
}

impl Default for FadeState {
    fn default() -> Self {
        Self {
            alpha: 0.0,
            target: 0.0,
            speed: 0.0,
            timeout: None,
            held: 0.0,
        }
    }
}

/// How long a black screen that outlasts its timeout takes to lift.
const FADE_TIMEOUT_LIFT_SECONDS: f32 = 0.5;

/// How near a hologram's new mark must be to where it stands for a `Set
/// Mark` to count as re-seating it on its projector (facing kept).
const HOLOGRAM_RESEAT_METRES: f32 = 0.25;

/// How near a stage mark an actor stands to count as standing on it.
const ON_MARK_METRES: f32 = 0.25;

impl FadeState {
    pub fn start(&mut self, to_black: bool, seconds: f32) {
        self.target = if to_black { 1.0 } else { 0.0 };
        self.held = 0.0;
        if seconds <= 0.01 {
            self.alpha = self.target;
            self.speed = 0.0;
        } else {
            self.speed = 1.0 / seconds;
        }
    }

    pub fn step(&mut self, dt: f32) {
        if (self.alpha - self.target).abs() < 1e-4 {
            self.alpha = self.target;
            // A black screen held past its timeout lifts by itself.
            if self.target >= 1.0
                && let Some(limit) = self.timeout
            {
                self.held += dt.max(0.0);
                if self.held >= limit {
                    self.timeout = None;
                    self.start(false, FADE_TIMEOUT_LIFT_SECONDS);
                }
            }
            return;
        }
        let delta = self.speed * dt.max(0.0);
        if self.alpha < self.target {
            self.alpha = (self.alpha + delta).min(self.target);
        } else {
            self.alpha = (self.alpha - delta).max(self.target);
        }
    }
}

/// The personal holocom stage of an answered call (`stg.location.all.holo.
/// personal_holo*`, picked by the player's body type from the holocom stage
/// table): the player stands on `PC1` holding their holocom, and the caller is
/// projected on `NPC1` at the mark's scale, a small hologram over the
/// player's hand.
#[derive(Debug, Clone)]
pub struct PersonalHolocall {
    /// The stage's name, as `stage()` finds it.
    pub stage: String,
    /// Who the call projects: the conversation's caller.
    pub caller: ActorTarget,
    /// Whether the player and caller have been stood on their marks.
    pub placed: bool,
    /// Where the caller is projected (the stage's `NPC1`) and at what size
    /// (the mark's stand-in scale), held for the whole call.
    pub caller_pose: Option<ActorPose>,
    pub caller_scale: f32,
}

/// A personal holocom stage's camera for a line.
struct HolocallShot {
    shot: CameraShot,
    /// Its depth of field, and the seconds it takes to get there.
    focus: Option<(Focus, f32)>,
    label: String,
}

/// The effect conversations play on someone holding a lit holocom (Derrin
/// Weller taking Benor Unaw's call in the Knight intro).
pub const HOLOCOM_IN_HAND: &str = "abilities/all/all_holocom_loop_small";

/// The personal holocom stage the client uses for a player of body type
/// `body` (`bms`, `bfa`, ...): `cnvHolocomStageTablePrototype` maps each
/// body type to `stg.location.all.holo.personal_holo_<body>`, and the plain
/// `personal_holo` serves the rest (`bmn`).
pub fn personal_holo_stage(body: &str) -> String {
    match body.trim().to_ascii_lowercase().as_str() {
        b @ ("bfa" | "bfb" | "bfn" | "bfs" | "bma" | "bms") => {
            format!("stg.location.all.holo.personal_holo_{b}")
        }
        _ => "stg.location.all.holo.personal_holo".to_string(),
    }
}

/// Starts the name of a camera shot of the one who listens, such as
/// `reaction.CLOSE_UP`.
const REACTION_SHOT: &str = "reaction.";

/// The shot type a camera action's `auto.<TYPE>` or `reaction.<TYPE>` names.
fn shot_type(preset: &str) -> &str {
    let preset = preset.trim();
    preset
        .strip_prefix("auto.")
        .or_else(|| preset.strip_prefix(REACTION_SHOT))
        .unwrap_or(preset)
}

/// The two actors of an automatic shot, each with where they stand and the
/// height of their head bone above their feet.
#[derive(Debug, Clone, Copy)]
struct AutoPair {
    /// Who the shot is of.
    subject: (ActorPose, f32),
    /// Who they talk to.
    partner: (ActorPose, f32),
    /// Whether the camera stands on the other side of the two.
    reverse: bool,
}

/// Runs a conversation's timed cutscene script: stages, actor placements,
/// camera cuts, auto cameras, gestures, and fades.
#[derive(Debug, Clone)]
pub struct Director {
    /// A personal holocom call's own stage: the player holds their holocom on
    /// its `PC1` and the caller is projected, small, on its `NPC1`, whatever
    /// marks the conversation's stage groups name.
    pub holocall: Option<PersonalHolocall>,
    /// The actors shown as holograms now: one set on a mark whose stand-in
    /// is scaled (`bfa,0.1,...`, the small figure over a holocom) takes
    /// the mark's size.
    pub holograms: Vec<ActorTarget>,
    /// Those of [`Self::holograms`] whose holocall role is a Force ghost's.
    /// Their voices sound as they are.
    pub force_ghosts: Vec<ActorTarget>,
    /// How the scene draws its holograms now. `None` is the projector's look.
    pub ghost_look: Option<GhostLook>,
    /// The last ghost look of the scene, which `Force Ghost(Previous)` takes
    /// up again.
    last_ghost_look: Option<GhostLook>,
    /// The record each stage group's NPC ids name (`npc.…`), so a group's
    /// default marks reach every actor it lists, not only the speaker.
    pub group_npcs: HashMap<u64, String>,
    /// The record each node's speaker and listener ids name, so a line said
    /// by one of several NPCs is framed, animated and voiced on that NPC.
    pub speaker_names: HashMap<u64, String>,
    /// The speaker without a name who is the main NPC ([`unnamed_lead`]).
    pub unnamed_lead: Option<u64>,
    /// Who says the active node's line and who it is said to, when the
    /// conversation names them: the `speaker` and `listener` actor slots.
    pub speaker_target: Option<ActorTarget>,
    pub listener_target: Option<ActorTarget>,
    /// Where each cast NPC other than the primary was last stood, so a shot
    /// of its line frames it.
    pub cast_poses: HashMap<String, ActorPose>,
    /// Where the area's own body of each named speaker stands, by record. It
    /// serves for a speaker the scene has not set on a mark.
    pub standing: HashMap<String, ActorPose>,
    /// The area's NPCs as the player's missions have them now, for
    /// [`AreaCast::scene_body`].
    pub area: Arc<AreaCast>,
    /// Where each companion slot (`1..=4`) was last stood, so a shot of its
    /// line frames it.
    pub companion_poses: HashMap<u8, ActorPose>,
    /// Optional NPC record FQNs mapped to companion slots `CC 1..=4`, so a
    /// companion speaker line resolves to its slot when not the primary NPC.
    pub companion_fqns: [Option<String>; 4],
    /// Cast placeables (`plc.…`) already stood at their stage's origin.
    pub props_placed: std::collections::HashSet<String>,
    /// Cast placeables a state change already went to.
    pub props_stated: std::collections::HashSet<String>,
    /// Where each cast placeable may stand when the area places spawners of
    /// its name, by record: its clips move it from there. The one nearest
    /// the stage of the node that first plays it is used.
    pub prop_anchors: HashMap<String, Vec<ActorPose>>,
    /// Whether each cast placeable's rig is drawn in each of the states its
    /// `dyn.` record names (lower case, as `Idle_Hover` is `idle_hover`), by
    /// record: a scene's state change shows or hides the placeable by it.
    pub prop_states: HashMap<String, HashMap<String, bool>>,
    /// Which piece of each cast placeable its body draws ([`rig_piece`]), by
    /// record. A placeable that is not listed here is taken to be its first
    /// piece.
    pub prop_rigs: HashMap<String, usize>,
    /// Placements to make on the first step: cast placeables no action ever
    /// moves, standing at their spawner ([`Self::park_idle_props`]).
    pub parked: Vec<CutsceneEvent>,

    /// The first stage the active node's cameras and marks name: where a
    /// cast placeable with no mark of its own stands.
    pub node_stage: Option<String>,
    /// Shared with the copies that look ahead ([`Self::shots_ahead`]).
    pub stages: Arc<HashMap<String, WorldStage>>,
    pub active_stage: Option<String>,
    pub active_stage_group: Option<i64>,
    pub player_pose: ActorPose,
    pub npc_pose: ActorPose,
    pub shot: Option<CameraShot>,
    camera_pan: Option<CameraPan>,
    /// The depth of field. The first camera turns it on, and every later one
    /// changes it, whether it is a stage's camera or an `auto.` shot. It ends
    /// with the conversation.
    pub focus: Option<FocusPull>,
    /// The depth of field of each `cam.auto.` template the stages name, by
    /// the template's name.
    auto_templates: HashMap<String, stg::DepthOfField>,
    pub fade: FadeState,
    /// `Enable Continuous Cameras`: a camera move carries on across a node
    /// change instead of snapping to its end.
    pub continuous_cameras: bool,
    pub node_time: f32,
    pub node_duration: f32,
    active_node: Option<i64>,
    mark_overridden: bool,
    next_keyframe: usize,
    active_keyframes: Vec<fmt_swtor::cnv::Keyframe>,
    /// A copy that only finds out what comes ([`Self::shots_ahead`]). It has
    /// nothing to say in the log.
    looks_ahead: bool,
    speaker_is_player: bool,
    cast: Vec<(i64, String)>,
    /// The names in the conversation's cast ([`cast_names`]).
    pub cast_names: Arc<HashSet<String>>,
    primary_npc_fqn: Option<String>,
    /// The game's conversation camera table, which frames `auto.<TYPE>`
    /// shots. Without it the hand-tuned `auto_camera_shot` frames them.
    pub camera_table: Option<crate::camera_table::CameraTable>,
    /// The install's full-screen overlays (`Fade to Overlay`), by screen name.
    pub overlays: crate::overlays::OverlayTable,
    /// The player's and the primary NPC's head heights above their feet, as
    /// the viewer measures them on the live bodies.
    pub player_head_height: Option<f32>,
    pub npc_head_height: Option<f32>,
    /// The same of the other cast members, by record. The speakers of a scene
    /// differ in size and body type, and one may sit while another stands.
    pub cast_head_heights: HashMap<String, f32>,
    /// How far below each head bone an over-the-shoulder shot's offsets are
    /// measured from, in metres. The table says its offsets start at the
    /// head bone, but with the measured head bones that camera stood at head
    /// height and looked about 0.3 m higher than the game's own recording of
    /// the ship droid's conversation. The viewer sets this from `talk.txt`.
    /// [verify] which point the game measures from.
    pub camera_anchor_drop: f32,
    /// How much the table's sideways offset of an over-the-shoulder camera
    /// is scaled by. With 2, four over-the-shoulder shots of the recorded
    /// ship droid conversation match the game. The viewer sets this from
    /// `talk.txt`. [verify] why the game's camera stands further to the side
    /// than the table's number says.
    pub ots_side_scale: f32,
}

impl Director {
    /// Builds a cutscene director for `conversation`, loading every stage the
    /// conversation references and anchoring each one from `placed` (falling
    /// back to `npc_pose` when a stage is not placed in the area).
    pub fn load(
        catalog: &PrototypeCatalog,
        install: &tor_vfs::Install,
        conversation: &Conversation,
        placed: &[PlacedStage],
        player_pose: ActorPose,
        npc_pose: ActorPose,
        primary_npc_fqn: Option<String>,
    ) -> Self {
        let mut wanted: Vec<String> = conversation.stages.clone();
        if let Some(s) = &conversation.stage
            && !wanted.iter().any(|x| x.eq_ignore_ascii_case(s))
        {
            wanted.push(s.clone());
        }
        // A camera instruction can name a stage the conversation's own lists
        // leave out (1,370 instructions in the install), so those loads too.
        let named: Vec<String> = conversation
            .nodes
            .iter()
            .flat_map(|node| node.timelines.iter())
            .flat_map(|track| track.keyframes.iter())
            .flat_map(|keyframe| keyframe.actions.iter())
            .filter_map(|action| action.arg.split_once(':'))
            .map(|(stage, _)| stage.trim().to_string())
            .filter(|stage| stage.to_ascii_lowercase().starts_with("stg."))
            .collect();
        for stage in named {
            if !wanted.iter().any(|x| x.eq_ignore_ascii_case(&stage)) {
                wanted.push(stage);
            }
        }
        for sg in &conversation.stage_groups {
            if let Some(p) = &sg.player
                && !wanted.iter().any(|x| x.eq_ignore_ascii_case(&p.stage))
            {
                wanted.push(p.stage.clone());
            }
            for (_, m) in &sg.npcs {
                if !wanted.iter().any(|x| x.eq_ignore_ascii_case(&m.stage)) {
                    wanted.push(m.stage.clone());
                }
            }
        }
        let mut stages = HashMap::new();
        let mut auto_templates = HashMap::new();
        for name in wanted {
            let Some((full_name, decoded)) = catalog.stage(install, &name) else {
                continue;
            };
            // Only the templates the stages name are read, a handful in one
            // conversation. `AUTO_RANGES` serves for the others.
            for auto in &decoded.auto_cameras {
                if !auto_templates.contains_key(&auto.template)
                    && let Ok(fields) =
                        catalog.find_fields_by_name(install, &auto.template, &stg::CAM_FOCUS_FIELDS)
                {
                    let values = stg::depth_of_field(&fields).unwrap_or_default();
                    auto_templates.insert(auto.template.clone(), values);
                }
            }
            let world = match nearest_placed(placed, &full_name, npc_pose.position) {
                Some(p) => WorldStage::from_placed(p, decoded),
                None => WorldStage::anchored_at(full_name.clone(), decoded, npc_pose),
            };
            stages.insert(full_name.to_ascii_lowercase(), world);
        }
        let camera_table = catalog
            .fields_by_name(install, "cnvcameratable")
            .ok()
            .and_then(|f| crate::camera_table::CameraTable::from_fields(&f.fields));
        let mut director = Self::new(
            stages,
            conversation.cast.clone(),
            player_pose,
            npc_pose,
            primary_npc_fqn,
        );
        director.camera_table = camera_table;
        director.auto_templates = auto_templates;
        director.overlays = crate::overlays::OverlayTable::load(catalog, install);
        for sg in &conversation.stage_groups {
            for (npc, _) in &sg.npcs {
                if let Some(name) = catalog.name_by_id(install, *npc) {
                    director.group_npcs.insert(*npc, name);
                }
            }
        }
        let ids: std::collections::HashSet<u64> = conversation
            .nodes
            .iter()
            .flat_map(|n| [n.speaker, n.listener])
            .flatten()
            .collect();
        for id in ids {
            if let Some(name) = director
                .group_npcs
                .get(&id)
                .cloned()
                .or_else(|| catalog.name_by_id(install, id))
            {
                director.speaker_names.insert(id, name);
            }
        }
        director.name_the_unnamed(conversation);
        let named = cast_names(
            director
                .speaker_names
                .values()
                .chain(director.group_npcs.values()),
        );
        Arc::make_mut(&mut director.cast_names).extend(named);
        director
    }

    /// Names those the install has no record of, from the cast list where it
    /// has them, and finds out whether the one left over is the main NPC.
    fn name_the_unnamed(&mut self, conversation: &Conversation) {
        name_from_cast(conversation, &mut self.speaker_names);
        for (npc, _) in conversation.stage_groups.iter().flat_map(|g| &g.npcs) {
            if let Some(name) = self.speaker_names.get(npc) {
                self.group_npcs.entry(*npc).or_insert_with(|| name.clone());
            }
        }
        self.unnamed_lead = unnamed_lead(
            conversation,
            &self.speaker_names,
            self.primary_npc_fqn.as_deref(),
        );
    }

    /// The actor a speaker or listener record stands for in this scene:
    /// the primary NPC when it is the conversation's own, else that cast
    /// member.
    pub fn named_target(&self, id: u64) -> Option<ActorTarget> {
        if self.unnamed_lead == Some(id) {
            return Some(ActorTarget::PrimaryNpc);
        }
        let name = self.speaker_names.get(&id)?;
        let is_primary = self
            .primary_npc_fqn
            .as_deref()
            .is_some_and(|primary| same_actor(name, primary));
        if is_primary {
            return Some(ActorTarget::PrimaryNpc);
        }
        if let Some(slot) = self
            .companion_fqns
            .iter()
            .position(|fqn| fqn.as_deref().is_some_and(|c| same_actor(name, c)))
        {
            return Some(ActorTarget::Companion((slot + 1) as u8));
        }
        Some(ActorTarget::CastNpc(name.clone()))
    }

    /// Who says a line spoken by the record `id`. An id nothing names is
    /// someone unknown, and nobody speaks for them, unless it can only be the
    /// main NPC ([`unnamed_lead`]).
    pub fn speaker_of(&self, id: u64) -> Option<ActorTarget> {
        self.named_target(id)
            .or_else(|| Some(ActorTarget::CastNpc(format!("{UNKNOWN_ACTOR}{id}"))))
    }

    /// Whether `node` is the one whose timeline is running.
    pub fn has_entered(&self, node: i64) -> bool {
        self.active_node == Some(node)
    }

    /// How the log names an actor.
    pub fn log_name(&self, target: &ActorTarget) -> String {
        match target {
            ActorTarget::Player => "the player".into(),
            ActorTarget::PrimaryNpc => self
                .primary_npc_fqn
                .clone()
                .unwrap_or_else(|| "the main NPC".into()),
            ActorTarget::CastNpc(record) => match record.strip_prefix(UNKNOWN_ACTOR) {
                Some(id) => format!("someone the game files do not name (id {id})"),
                None => record.clone(),
            },
            ActorTarget::Companion(slot) => match self.record_of(target) {
                Some(record) => record.to_string(),
                None => format!("the companion in slot {slot}, which is empty"),
            },
            ActorTarget::Party(slot) => format!("player {slot}"),
        }
    }

    /// The record of a cast member or companion, to find its body by.
    pub fn record_of<'a>(&'a self, target: &'a ActorTarget) -> Option<&'a str> {
        match target {
            ActorTarget::CastNpc(record) => Some(record),
            ActorTarget::Companion(slot) => self
                .companion_fqns
                .get(usize::from(slot.checked_sub(1)?))?
                .as_deref(),
            _ => None,
        }
    }

    /// Records the NPC record FQNs assigned to companion slots `CC 1..=4`.
    pub fn set_companion_fqns(&mut self, fqns: [Option<String>; 4]) {
        self.companion_fqns = fqns;
    }

    /// Where an actor stands: where the scene has set it, else where its body
    /// stands in the area. `None` when neither is known.
    fn pose_of(&self, target: &ActorTarget) -> Option<ActorPose> {
        let by_record = |record: &str| {
            self.cast_poses
                .get(record)
                .or_else(|| self.standing.get(record))
                .copied()
        };
        match target {
            ActorTarget::Player => Some(self.player_pose),
            ActorTarget::PrimaryNpc => Some(self.npc_pose),
            // A mark an unknown actor was set on has nobody on it.
            ActorTarget::CastNpc(name) if name.starts_with(UNKNOWN_ACTOR) => None,
            ActorTarget::CastNpc(name) => by_record(name),
            // A stage group or cast list places a companion by its record.
            ActorTarget::Companion(slot) => self
                .companion_poses
                .get(slot)
                .copied()
                .or_else(|| by_record(self.record_of(target)?)),
            ActorTarget::Party(_) => None,
        }
    }

    /// The actor a stage group's NPC entry stands for: the primary NPC when
    /// its record is the primary's, else that cast member. `None` when the
    /// record is not known; the first such entry is taken as the primary, as
    /// before the records were read.
    fn group_target(&self, npc: u64) -> Option<ActorTarget> {
        let name = self.group_npcs.get(&npc)?;
        let is_primary = self.primary_npc_fqn.as_deref().is_some_and(|primary| {
            let last = |s: &str| s.rsplit('.').next().unwrap_or(s).replace('_', "");
            name.eq_ignore_ascii_case(primary) || last(name).eq_ignore_ascii_case(&last(primary))
        });
        Some(if is_primary {
            ActorTarget::PrimaryNpc
        } else {
            ActorTarget::CastNpc(name.clone())
        })
    }

    /// The two actors of an automatic shot that names `actor`, and who the
    /// shot is of. That is the one speaking, or `actor` when it is someone
    /// else, and then the one speaking is their partner. `None` when nobody
    /// knows where the one the shot is of stands.
    ///
    /// A `reaction.<TYPE>` shot is of the one who listens. The game only
    /// turns the two around while it looks for one of the stage's own
    /// cameras. A stage without a fitting camera leaves the shot to the
    /// camera table, and that shot is of the one speaking.
    fn auto_pair(&self, actor: &ActorTarget, preset: &str) -> Option<(ActorTarget, AutoPair)> {
        let speaker = self.resolve_target(ACTOR_SPEAKER);
        let (mut subject, mut partner) = if *actor == speaker || self.pose_of(actor).is_none() {
            (speaker, self.resolve_target(ACTOR_LISTENER))
        } else {
            (actor.clone(), speaker)
        };
        let mut reacts = false;
        if let Some(kind) = preset.strip_prefix(REACTION_SHOT)
            && let (Some(speaks), Some(listens)) = (self.pose_of(&subject), self.pose_of(&partner))
            && self.stage_films(kind, listens, speaks)
        {
            std::mem::swap(&mut subject, &mut partner);
            reacts = true;
        }
        let of_player = subject == ActorTarget::Player;
        let subject_pose = self.pose_of(&subject)?;
        let partner_pose = self.pose_of(&partner).unwrap_or(if of_player {
            self.npc_pose
        } else {
            self.player_pose
        });
        let pair = AutoPair {
            subject: (subject_pose, self.head_height(&subject)),
            partner: (partner_pose, self.head_height(&partner)),
            // The camera stays on one side of the two when it turns from one
            // NPC to another who listens.
            reverse: of_player || (reacts && partner != ActorTarget::Player),
        };
        Some((subject, pair))
    }

    /// Whether the active stage has a camera of its own for this kind of shot
    /// of `subject` talking to `partner`: one placed by hand, or one of its
    /// `cam.auto.` templates.
    fn stage_films(&self, kind: &str, subject: ActorPose, partner: ActorPose) -> bool {
        let Some(stage) = self.active_stage.as_deref().and_then(|s| self.stage(s)) else {
            return false;
        };
        let template = auto_template_kind(kind);
        let by_hand = stage.stage.cameras().any(|c| {
            c.shot_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(kind))
                && matches!(&c.frames[..], [of, with, ..]
                    if stage.stands_on(of, subject) && stage.stands_on(with, partner))
        });
        by_hand
            || stage.stage.auto_cameras.iter().any(|a| {
                a.template
                    .rsplit('.')
                    .next()
                    .is_some_and(|k| k.eq_ignore_ascii_case(template))
                    && stage.stands_on(&a.subject, subject)
                    && stage.stands_on(&a.other, partner)
            })
    }

    /// The height of an actor's head bone above its feet.
    fn head_height(&self, target: &ActorTarget) -> f32 {
        match target {
            ActorTarget::Player => self.player_head_height,
            ActorTarget::CastNpc(name) => self
                .cast_head_heights
                .get(name)
                .copied()
                .or(self.npc_head_height),
            _ => self.npc_head_height,
        }
        .unwrap_or(DEFAULT_HEAD_HEIGHT)
    }

    /// The depth of field values the game holds for an automatic shot of
    /// `subject` talking to `partner`.
    ///
    /// How the game picks a template for an `auto.<TYPE>` shot is not known.
    /// This takes the one the active stage names for this kind of shot and for
    /// the two marks the actors stand on. Without one it takes the template
    /// made for the distance between the actors.
    fn auto_ranges(&self, preset: &str, subject: ActorPose, partner: ActorPose) -> [f32; 3] {
        let kind = auto_template_kind(preset);
        let apart = |a: ActorPose, b: ActorPose| {
            (a.position[0] - b.position[0]).hypot(a.position[2] - b.position[2])
        };
        let named = self
            .active_stage
            .as_deref()
            .and_then(|name| self.stage(name))
            .and_then(|stage| {
                stage
                    .stage
                    .auto_cameras
                    .iter()
                    .filter(|a| {
                        a.template
                            .rsplit('.')
                            .next()
                            .is_some_and(|k| k.eq_ignore_ascii_case(kind))
                    })
                    .find(|a| {
                        stage.stands_on(&a.subject, subject) && stage.stands_on(&a.other, partner)
                    })
            })
            .and_then(|auto| self.auto_templates.get(&auto.template));
        match named {
            Some(t) => [t.near, t.far, t.blur],
            None => auto_template_ranges(kind, apart(subject, partner)),
        }
    }

    /// What `shot`, an automatic shot, has in focus: the face of its subject.
    fn auto_shot_focus(&self, preset: &str, pair: &AutoPair, shot: &CameraShot) -> Focus {
        let ((subject, head), (partner, _)) = (pair.subject, pair.partner);
        let head = V3::from_array(subject.position) + V3::Y * head;
        auto_focus(self.auto_ranges(preset, subject, partner), shot, head)
    }

    /// Frames an `auto.<TYPE>` shot on its subject, from the camera table when
    /// it has a rule for the shot, else with `auto_camera_shot`.
    fn auto_shot(&self, preset: &str, pair: &AutoPair) -> CameraShot {
        let (subject, subject_head) = pair.subject;
        let (partner, partner_head) = pair.partner;
        let rev = pair.reverse;
        // Only an over-the-shoulder shot is measured from below the heads.
        // The close-up and medium shots, placed from the speaker's own head,
        // already framed the face the way the recording does.
        let drop = if preset.to_ascii_uppercase().contains("OVER_THE_SHOULDER") {
            self.camera_anchor_drop
        } else {
            0.0
        };
        self.camera_table
            .as_ref()
            .and_then(|t| {
                table_camera_shot(
                    t,
                    preset,
                    subject,
                    subject_head - drop,
                    partner,
                    partner_head - drop,
                    rev,
                    self.ots_side_scale,
                )
            })
            .unwrap_or_else(|| auto_camera_shot(preset, subject, partner, rev))
    }

    pub fn new(
        stages: HashMap<String, WorldStage>,
        cast: Vec<(i64, String)>,
        player_pose: ActorPose,
        npc_pose: ActorPose,
        primary_npc_fqn: Option<String>,
    ) -> Self {
        Self {
            cast_names: Arc::new(cast_names(cast.iter().map(|(_, record)| record))),
            holocall: None,
            holograms: Vec::new(),
            force_ghosts: Vec::new(),
            ghost_look: None,
            last_ghost_look: None,
            group_npcs: HashMap::new(),
            speaker_names: HashMap::new(),
            unnamed_lead: None,
            speaker_target: None,
            listener_target: None,
            cast_poses: HashMap::new(),
            standing: HashMap::new(),
            area: Default::default(),
            companion_poses: HashMap::new(),
            companion_fqns: Default::default(),
            props_placed: Default::default(),
            props_stated: Default::default(),
            prop_anchors: HashMap::new(),
            prop_states: HashMap::new(),
            prop_rigs: HashMap::new(),
            parked: Vec::new(),

            node_stage: None,
            stages: Arc::new(stages),
            active_stage: None,
            active_stage_group: None,
            player_pose,
            npc_pose,
            shot: None,
            camera_pan: None,
            focus: None,
            auto_templates: HashMap::new(),
            fade: FadeState::default(),
            continuous_cameras: false,
            node_time: 0.0,
            node_duration: 0.0,
            active_node: None,
            mark_overridden: false,
            next_keyframe: 0,
            active_keyframes: Vec::new(),
            looks_ahead: false,
            speaker_is_player: false,
            cast,
            primary_npc_fqn,
            camera_table: None,
            overlays: crate::overlays::OverlayTable::default(),
            player_head_height: None,
            npc_head_height: None,
            cast_head_heights: HashMap::new(),
            camera_anchor_drop: 0.0,
            ots_side_scale: 1.0,
        }
    }

    /// Every overlay `conversation`'s timelines can fade to (`Fade to
    /// Overlay`), once each, in the order they first appear: what the HUD's
    /// overlay window loads as the conversation begins.
    pub fn overlays_used(
        &self,
        conversation: &Conversation,
    ) -> Vec<crate::overlays::OverlayScreen> {
        let mut out: Vec<crate::overlays::OverlayScreen> = Vec::new();
        let actions = conversation
            .nodes
            .iter()
            .flat_map(|n| &n.timelines)
            .flat_map(|t| &t.keyframes)
            .flat_map(|k| &k.actions);
        for action in actions.filter(|a| a.kind == "Fade to Overlay" && !a.ignored()) {
            if let Some(screen) = self.overlays.screen(&overlay_screen_name(&action.params))
                && !out.iter().any(|o| o.kind == screen.kind)
            {
                out.push(screen.clone());
            }
        }
        out
    }

    pub fn stage(&self, fqn: &str) -> Option<&WorldStage> {
        self.stages.get(&fqn.trim().to_ascii_lowercase())
    }

    /// The scale an actor stands at on `stage`'s mark `mark`, from the
    /// mark's stand-in spec, when it names one.
    fn mark_scale(&self, stage: &str, mark: &str) -> Option<f32> {
        self.stage(stage)?.stage.actor(mark)?.actor_scale
    }

    /// Records whether `target` is drawn as a hologram now.
    fn set_hologram(&mut self, target: &ActorTarget, on: bool) {
        self.holograms.retain(|t| t != target);
        if on {
            self.holograms.push(target.clone());
        }
    }

    /// A hologram set on a mark whose stand-in is scaled takes the mark's
    /// size: `Set Mark ...holocall.1_npc_bmn_holocall:NPC2` puts the caller,
    /// a tenth of life size, over the holocom in the listener's hand.
    fn hologram_mark_size(
        &self,
        action: &TimelineAction,
        event: &CutsceneEvent,
    ) -> Option<CutsceneEvent> {
        if action.kind != "Set Mark" {
            return None;
        }
        let CutsceneEvent::PlaceActor { target, .. } = event else {
            return None;
        };
        if !self.holograms.contains(target) {
            return None;
        }
        let (stage, mark) = action.arg.split_once(':')?;
        let scale = self.mark_scale(stage, mark)?;
        ((scale - 1.0).abs() > 1e-3).then(|| CutsceneEvent::ScaleActor {
            target: target.clone(),
            scale,
        })
    }

    /// Plays an answered holocom call on the player's personal holocom stage:
    /// the stage stands on the player (its `PC1` on their feet, facing as they
    /// face) and the caller is projected on its `NPC1`, as SWTOR stages every
    /// personal call whatever its conversation's own stage groups say.
    pub fn stage_personal_holocall(&mut self, fqn: &str, stage: stg::Stage, caller: ActorTarget) {
        let world = WorldStage::anchored_on(fqn.to_string(), stage, Some("PC1"), self.player_pose);
        let caller_pose = world.actor_pose("NPC1");
        if let Some(pose) = caller_pose {
            self.npc_pose = pose;
        }
        let caller_scale = world
            .stage
            .actor("NPC1")
            .and_then(|m| m.actor_scale)
            .unwrap_or(1.0);
        Arc::make_mut(&mut self.stages).insert(fqn.trim().to_ascii_lowercase(), world);
        self.holocall = Some(PersonalHolocall {
            stage: fqn.to_string(),
            caller,
            placed: false,
            caller_pose,
            caller_scale,
        });
    }

    /// The personal holocom stage's shot for the active line: over the
    /// player's shoulder at the caller's hologram (`CAM1`) while the caller
    /// speaks, over the hologram at the player (`CAM2`) while they answer.
    fn holocall_shot(&self, player: bool) -> Option<HolocallShot> {
        let h = self.holocall.as_ref()?;
        let stage = self.stage(&h.stage)?;
        // The stage's camera whose subject (the first mark it frames) is the
        // one speaking: `CAM1` frames PC1 over the caller's shoulder for the
        // player's lines, `CAM10` frames the caller on NPC1 for theirs.
        let subject = if player { "PC1" } else { "NPC1" };
        let frames_subject = |m: &&stg::Mark| {
            m.frames
                .first()
                .is_some_and(|f| f.eq_ignore_ascii_case(subject))
        };
        let cam = stage
            .stage
            .cameras()
            .filter(frames_subject)
            .min_by_key(|m| {
                // The plainest shot first: over the shoulder, then by number.
                let ots = m.shot_type.as_deref() == Some("OVER_THE_SHOULDER");
                let n: u32 = m
                    .name
                    .trim_start_matches(|c: char| !c.is_ascii_digit())
                    .parse()
                    .unwrap_or(u32::MAX);
                (!ots, n)
            })
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "CAM1".to_string());
        Some(HolocallShot {
            shot: stage.camera_shot(&cam)?,
            focus: stage.camera_focus(&cam),
            label: format!("{}:{cam}", h.stage),
        })
    }

    /// Takes over a camera's depth of field. The first one of the conversation
    /// is there at once.
    fn focus_on(&mut self, wanted: Option<(Focus, f32)>) {
        let Some((to, seconds)) = wanted else {
            return;
        };
        match self.focus.as_mut() {
            Some(focus) => focus.pull(to, seconds),
            None => self.focus = Some(FocusPull::at(to)),
        }
    }

    /// Starts a conversation node's timeline, applies its stage-group actor
    /// placements if changed, and immediately fires keyframes at `t = 0.0`.
    pub fn enter_node(
        &mut self,
        conversation: &Conversation,
        node: &Node,
        class: &str,
        female: bool,
    ) -> Vec<CutsceneEvent> {
        if self.active_node == Some(node.id) {
            return Vec::new();
        }
        let mut events = self.flush_remaining_state();
        self.active_node = Some(node.id);
        self.speaker_is_player = node.speaker.is_none();
        self.speaker_target = node.speaker.and_then(|id| self.speaker_of(id));
        self.listener_target = node.listener.and_then(|id| self.named_target(id));
        self.node_time = 0.0;
        self.next_keyframe = 0;

        // Apply stage-group default actor marks when entering a new stage group
        // or returning to the group's defaults after an earlier node overrode
        // a mark (for example Node 239 placing the player on PC1 before Node
        // 142 returns to the group's default PC2).
        if let Some(h) = self.holocall.clone() {
            // A personal holocom call: the player and the projected caller
            // stand on the personal stage's marks for the whole call. The
            // caller's mark, projection and size go out with every line, so
            // a caller dressed after the call opened still takes them.
            if let Some(stage) = self.stage(&h.stage) {
                let pc = stage.actor_pose("PC1");
                let npc = stage.actor_pose("NPC1");
                // The player holds their holocom up while the call lasts.
                let pc_action = stage
                    .stage
                    .actor("PC1")
                    .and_then(|m| m.actor_action.clone());
                let scale = stage
                    .stage
                    .actor("NPC1")
                    .and_then(|m| m.actor_scale)
                    .unwrap_or(1.0);
                self.active_stage = Some(h.stage.clone());
                if let Some(pose) = pc
                    && !h.placed
                {
                    self.player_pose = pose;
                    events.push(CutsceneEvent::PlaceActor {
                        target: ActorTarget::Player,
                        pose,
                    });
                }
                // The hand-held holocom itself, the effect the conversations
                // put on whoever holds one (`all_holocom_loop_small`).
                if !h.placed {
                    events.push(CutsceneEvent::Effect {
                        target: ActorTarget::Player,
                        fx: HOLOCOM_IN_HAND.to_string(),
                        stop: false,
                    });
                }
                if let Some(action) = pc_action.filter(|_| !h.placed) {
                    events.push(CutsceneEvent::PlayGesture {
                        target: ActorTarget::Player,
                        looping: clip_loops(&action),
                        action,
                        play: Playback::default(),
                        queued: false,
                    });
                }
                if let Some(pose) = npc {
                    self.npc_pose = pose;
                    if let ActorTarget::CastNpc(name) = &h.caller {
                        self.cast_poses.insert(name.clone(), pose);
                    }
                    // Placed first: a placement sets the whole transform, so
                    // the size goes on after it.
                    events.push(CutsceneEvent::PlaceActor {
                        target: h.caller.clone(),
                        pose,
                    });
                    events.push(CutsceneEvent::HologramMode {
                        target: h.caller.clone(),
                        enabled: true,
                        ghost: self.ghost_look.is_some(),
                    });
                    if (scale - 1.0).abs() > 1e-3 {
                        events.push(CutsceneEvent::ScaleActor {
                            target: h.caller.clone(),
                            scale,
                        });
                    }
                }
                if let Some(h) = self.holocall.as_mut() {
                    h.placed = true;
                }
            }
        } else if let Some(group_id) = node.stage_group
            && (self.active_stage_group != Some(group_id) || self.mark_overridden)
        {
            self.active_stage_group = Some(group_id);
            self.mark_overridden = false;
            if let Some(group) = conversation.stage_group(group_id) {
                if let Some(pm) = &group.player
                    && let Some((player_pose, companion_marks)) =
                        self.stage(&pm.stage).map(|stage| {
                            let player_pose = stage.actor_pose(&pm.mark);
                            let companion_marks: Vec<(u8, ActorPose)> = (1..=4u8)
                                .filter_map(|slot| {
                                    stage
                                        .actor_pose(&format!("CC{slot}"))
                                        .map(|pose| (slot, pose))
                                })
                                .collect();
                            (player_pose, companion_marks)
                        })
                {
                    if let Some(pose) = player_pose {
                        self.active_stage = Some(pm.stage.clone());
                        self.player_pose = pose;
                        events.push(CutsceneEvent::PlaceActor {
                            target: ActorTarget::Player,
                            pose,
                        });
                    }
                    // Shared stages such as `pc_npccc_i_frame` carry `CC1`..`CC4`
                    // companion marks alongside `PC1` and `NPC1`.
                    for (slot, pose) in companion_marks {
                        self.companion_poses.insert(slot, pose);
                        events.push(CutsceneEvent::PlaceActor {
                            target: ActorTarget::Companion(slot),
                            pose,
                        });
                    }
                }
                // Every NPC the group lists goes to its mark: the Knight's
                // arrival puts three padawans and Derrin Weller on four.
                let mut primary_placed = false;
                for (npc, nm) in &group.npcs {
                    let Some(pose) = self.stage(&nm.stage).and_then(|s| s.actor_pose(&nm.mark))
                    else {
                        continue;
                    };
                    if self.active_stage.is_none() {
                        self.active_stage = Some(nm.stage.clone());
                    }
                    let target = match self.group_target(*npc) {
                        Some(target) => target,
                        None if !primary_placed && self.group_npcs.is_empty() => {
                            ActorTarget::PrimaryNpc
                        }
                        None => continue,
                    };
                    if target == ActorTarget::PrimaryNpc {
                        if primary_placed {
                            continue;
                        }
                        primary_placed = true;
                        self.npc_pose = pose;
                    }
                    // Its holocall role says whether it is seen in person or
                    // as a hologram at the role's size. Whether the scene's
                    // holograms look like Force ghosts is up to its
                    // `Change Hologram Mode` actions, also for that role.
                    let role = group.holocall_role(*npc);
                    let hologram = role.is_some_and(fmt_swtor::cnv::is_hologram_role);
                    events.push(CutsceneEvent::HologramMode {
                        target: target.clone(),
                        enabled: hologram,
                        ghost: self.ghost_look.is_some(),
                    });
                    self.set_hologram(&target, hologram);
                    self.force_ghosts.retain(|t| *t != target);
                    if role.is_some_and(fmt_swtor::cnv::is_force_ghost_role) {
                        self.force_ghosts.push(target.clone());
                    }
                    if let ActorTarget::CastNpc(name) = &target {
                        self.cast_poses.insert(name.clone(), pose);
                    }
                    events.push(CutsceneEvent::PlaceActor {
                        target: target.clone(),
                        pose,
                    });
                    // Sized after the placement, which sets the whole
                    // transform: the mark's own stand-in scale when it has
                    // one (a caller on a holocom stage's `NPC2` is a tenth
                    // of life size), else the role's.
                    if hologram {
                        let scale = self.mark_scale(&nm.stage, &nm.mark).unwrap_or_else(|| {
                            role.map_or(1.0, fmt_swtor::cnv::hologram_role_scale)
                        });
                        if (scale - 1.0).abs() > 1e-3 {
                            events.push(CutsceneEvent::ScaleActor {
                                target: target.clone(),
                                scale,
                            });
                        }
                    }
                    if let Some(posture_name) = group.posture(*npc) {
                        events.push(CutsceneEvent::SetPosture {
                            target,
                            posture: posture_action(posture_name),
                            snap: true,
                            play: Playback::default(),
                        });
                    }
                }
            }
        }

        if let Some(tl) = node.timeline_for(class, female) {
            self.node_duration = tl.duration();
            // Actions the game leaves out (`hydIgnore`) never play; the
            // track keeps its length.
            self.active_keyframes = tl
                .keyframes
                .iter()
                .map(|k| fmt_swtor::cnv::Keyframe {
                    time: k.time,
                    actions: k.actions.iter().filter(|a| !a.ignored()).cloned().collect(),
                })
                .collect();
            self.node_stage = self
                .active_keyframes
                .iter()
                .flat_map(|k| &k.actions)
                .filter(|a| {
                    matches!(
                        a.kind.as_str(),
                        "Set Camera" | "Set Mark" | "Move Camera To Mark"
                    )
                })
                .find_map(|a| {
                    a.arg
                        .split_once(':')
                        .map(|(stage, _)| stage.trim().to_string())
                })
                .filter(|stage| self.stage(stage).is_some());
        } else {
            self.node_duration = 0.0;
            self.active_keyframes.clear();
        }

        events.extend(self.fire_due_keyframes());

        // A personal holocom call is filmed with its own stage's cameras.
        if node.line.is_some()
            && let Some(HolocallShot { shot, focus, label }) =
                self.holocall_shot(self.speaker_is_player)
        {
            self.shot = Some(shot);
            self.focus_on(focus);
            events.push(CutsceneEvent::Camera { shot, label });
        }
        // A call that opens on the player's reply (Orgus Din's Enemy Force
        // call: a silent first node, then "I'm here, Master") waits on the
        // wheel before any line; the stage's shot of the player films it,
        // not the game camera. The caller is shown by the reply's own line.
        if self.shot.is_none()
            && node.line.is_none()
            && let Some(HolocallShot { shot, focus, label }) = self.holocall_shot(true)
        {
            self.shot = Some(shot);
            self.focus_on(focus);
            events.push(CutsceneEvent::Camera { shot, label });
        }

        // If a spoken line has no camera cut yet, frame the speaker
        // automatically. When the speaker is not here, the player is filmed.
        if self.shot.is_none()
            && node.line.is_some()
            && let Some((_, pair)) = self
                .auto_pair(&self.resolve_target(ACTOR_SPEAKER), "OVER_THE_SHOULDER")
                .or_else(|| self.auto_pair(&ActorTarget::Player, "OVER_THE_SHOULDER"))
        {
            let preset = "OVER_THE_SHOULDER";
            let shot = self.auto_shot(preset, &pair);
            let focus = self.auto_shot_focus(preset, &pair, &shot);
            self.shot = Some(shot);
            self.focus_on(Some((focus, 0.0)));
            events.push(CutsceneEvent::Camera {
                shot,
                label: "auto.OVER_THE_SHOULDER (default)".into(),
            });
        }

        events
    }

    /// Advances the active node's timeline by `dt` seconds and returns any
    /// actions whose keyframe timestamp was reached.
    pub fn advance(&mut self, dt: f32) -> Vec<CutsceneEvent> {
        let mut events = std::mem::take(&mut self.parked);
        events.extend(self.advance_timeline(dt));
        events
    }

    /// Stands every cast placeable at its spawner in the area, as the area
    /// places it, when the scene opens. A placeable whose first action comes
    /// later (a landed dropship the scene only films until it lifts off) was
    /// left where the cast is dressed, out of sight below the scene, and
    /// never showed; one whose first action comes at once is moved by it
    /// ([`Self::place_prop`]) as before.
    pub fn park_idle_props(&mut self) {
        let mut names: Vec<&String> = self.prop_anchors.keys().collect();
        names.sort();
        for fqn in names {
            if let Some(pose) = self.prop_anchors[fqn].first().copied() {
                self.parked.push(CutsceneEvent::PlaceActor {
                    target: ActorTarget::CastNpc(fqn.clone()),
                    pose,
                });
            }
        }
    }

    fn advance_timeline(&mut self, dt: f32) -> Vec<CutsceneEvent> {
        let dt = dt.max(0.0);
        self.node_time += dt;
        self.fade.step(dt);
        if let Some(focus) = self.focus.as_mut() {
            focus.step(dt);
        }
        if let Some(mut pan) = self.camera_pan {
            pan.elapsed += dt;
            if pan.elapsed >= pan.max_duration() {
                self.shot = Some(pan.to);
                self.camera_pan = None;
            } else {
                self.shot = Some(pan.sample());
                self.camera_pan = Some(pan);
            }
        }
        self.fire_due_keyframes()
    }

    /// Whether the active node's timeline has reached its final timestamp.
    pub fn node_finished(&self) -> bool {
        self.node_duration > 0.0 && self.node_time >= self.node_duration
    }

    /// Whether a choice node's dialogue wheel should now be shown: SWTOR keeps
    /// the wheel hidden while the NPC delivers their line and reveals it during
    /// the final ~0.85 s (or immediately when a node has no timeline).
    pub fn wheel_ready(&self) -> bool {
        self.node_duration <= 0.0 || self.node_time >= (self.node_duration - 0.85).max(0.0)
    }

    /// Jumps to the end of the active node's timeline and fires any remaining
    /// due keyframes (such as the reaction-shot camera cut before a wheel),
    /// used when the player presses Space during a choice node to skip ahead
    /// to the dialogue wheel.
    pub fn skip_to_end(&mut self) -> Vec<CutsceneEvent> {
        if self.node_duration > self.node_time {
            if let Some(focus) = self.focus.as_mut() {
                focus.step(self.node_duration - self.node_time);
            }
            self.node_time = self.node_duration;
        }
        self.end_camera_move();
        let events = self.fire_due_keyframes();
        // The callers have no use for the events. A piece stays as the scene
        // left it, so its change is also given by the next `advance`.
        self.parked.extend(
            events
                .iter()
                .filter(|event| matches!(event, CutsceneEvent::PlaceablePiece { .. }))
                .cloned(),
        );
        self.end_camera_move();
        self.fade.alpha = self.fade.target;
        events
    }

    /// Puts a camera that is still moving where it is going, and its focus
    /// with it.
    fn end_camera_move(&mut self) {
        let Some(pan) = self.camera_pan.take() else {
            return;
        };
        self.shot = Some(pan.to);
        if let Some(focus) = self.focus.as_mut() {
            focus.finish();
        }
    }

    /// Applies state-changing actions (`Fade to Black`, `Fade from Black`,
    /// `Set Mark`, `Hide Actor`) from any remaining keyframes when a node is
    /// skipped early, snapping fade opacity so skipping past a `Fade from Black`
    /// never leaves the screen stuck black.
    fn flush_remaining_state(&mut self) -> Vec<CutsceneEvent> {
        // With continuous cameras a move still under way keeps going into
        // the next node; otherwise it ends where it was headed.
        if !self.continuous_cameras {
            self.end_camera_move();
        }
        let mut events = Vec::new();
        while self.next_keyframe < self.active_keyframes.len() {
            let actions = self.active_keyframes[self.next_keyframe].actions.clone();
            self.next_keyframe += 1;
            for action in &actions {
                match action.kind.as_str() {
                    "Fade to Black" | "Fade from Black" => {
                        let to_black = action.kind == "Fade to Black";
                        self.fade.start(to_black, 0.0);
                        events.push(CutsceneEvent::Fade {
                            to_black,
                            seconds: 0.0,
                        });
                    }
                    "Fade to Overlay" | "Fade from Overlay" => {
                        let screen = overlay_screen_name(&action.params);
                        events.push(CutsceneEvent::Overlay {
                            overlay: self.overlays.screen(&screen).cloned(),
                            screen,
                            on: action.kind == "Fade to Overlay",
                            seconds: 0.0,
                        });
                    }
                    "Set Mark"
                    | "Hide Actor"
                    | "Set Look At"
                    | "Set Target"
                    | "Set Posture"
                    | "Snap To Posture"
                    | "Equip Weapon"
                    | "Hide Helmet"
                    | "Change Hologram Mode"
                    | "Set CSS Enabled"
                    | "Enable Auto Lighting"
                    | "Adjust Auto Lighting"
                    | "Set Global Cloth Simulation"
                    | "Enable Continuous Cameras"
                    | "Override Fade Timeout"
                    | "Set Dynamic Placeable State"
                    | "Set Cinematic Dynamic Placeable State"
                    | "Queue Dyn State Change"
                    | "Set State"
                    | "Transition to State"
                    | "Set Dyn Group Visible"
                    | "Set Dyn Group Invisible"
                    | "Set Dyn Piece Visible"
                    | "Set Dyn Piece Invisible"
                    | "Set Visible"
                    | "Start Character Foley"
                    | "Stop Character Foley" => {
                        // A placeable that a skipped action shows for the
                        // first time still needs its place.
                        events.extend(self.place_prop(action));
                        events.extend(self.piece_change(action));
                        if let Some(ev) = self.apply_action(action) {
                            let state = self.placeable_state_effects(&ev);
                            events.push(ev);
                            events.extend(state);
                        }
                    }
                    _ => {}
                }
            }
        }
        events
    }

    fn fire_due_keyframes(&mut self) -> Vec<CutsceneEvent> {
        let mut events = Vec::new();
        while self.next_keyframe < self.active_keyframes.len()
            && self.active_keyframes[self.next_keyframe].time <= self.node_time + 1e-4
        {
            let actions = self.active_keyframes[self.next_keyframe].actions.clone();
            self.next_keyframe += 1;
            for action in &actions {
                if let ActorTarget::CastNpc(fqn) = self.resolve_target(action.actor)
                    && fqn.starts_with("plc.")
                    && !self.looks_ahead
                {
                    println!(
                        "cutscene prop action: t={:.2} {fqn}: {} '{}' {}",
                        self.node_time, action.kind, action.arg, action.params
                    );
                }
                if let Some(ev) = self.place_prop(action) {
                    events.push(ev);
                }
                events.extend(self.piece_change(action));
                if let Some(ev) = self.apply_action(action) {
                    let sized = self.hologram_mark_size(action, &ev);
                    let state = self.placeable_state_effects(&ev);
                    events.push(ev);
                    events.extend(sized);
                    events.extend(state);
                }
            }
        }
        events
    }

    /// The shots that the active node has yet to take, and those of each of the
    /// `next` nodes. A copy of the scene plays all of it at once, so every shot
    /// finds the actors where they will stand by then.
    pub fn shots_ahead(
        &self,
        conversation: &Conversation,
        next: &[&Node],
        class: &str,
        female: bool,
    ) -> (Vec<ShotAhead>, Vec<Vec<ShotAhead>>) {
        let mut shots = self
            .play_ahead(conversation, next, class, female)
            .into_iter()
            .map(|(shots, _)| shots);
        (shots.next().unwrap_or_default(), shots.collect())
    }

    /// What the rest of the active node and then each of the `next` nodes will
    /// have the scene do, in this order.
    pub fn events_ahead(
        &self,
        conversation: &Conversation,
        next: &[&Node],
        class: &str,
        female: bool,
    ) -> Vec<CutsceneEvent> {
        self.play_ahead(conversation, next, class, female)
            .into_iter()
            .flat_map(|(_, events)| events)
            .collect()
    }

    /// Has a copy of the scene play the rest of the active node at once, and
    /// then each of the `next` nodes. Answers the shots and the events of each.
    fn play_ahead(
        &self,
        conversation: &Conversation,
        next: &[&Node],
        class: &str,
        female: bool,
    ) -> Vec<(Vec<ShotAhead>, Vec<CutsceneEvent>)> {
        let mut rest = self.clone();
        rest.looks_ahead = true;
        let mut nodes = vec![rest.play_out(vec![])];
        nodes.extend(next.iter().map(|node| {
            let mut then = rest.clone();
            let opening = then.enter_node(conversation, node, class, female);
            then.play_out(opening)
        }));
        nodes
    }

    /// Plays the rest of the node at once. Answers its shots and its events, and
    /// those in `events`, which the node began with.
    fn play_out(&mut self, mut events: Vec<CutsceneEvent>) -> (Vec<ShotAhead>, Vec<CutsceneEvent>) {
        let mut shots = vec![];
        let mut played = vec![];
        loop {
            // Of two at the same time only the last one stays on the screen.
            let shot = events.iter().rev().find_map(|event| match event {
                CutsceneEvent::Camera { shot, .. } => Some(*shot),
                _ => None,
            });
            if let Some(shot) = shot {
                // A camera that moves gets there later, unless this cut it short.
                if let Some(before) = shots.last_mut() {
                    let before: &mut ShotAhead = before;
                    before.at = before.at.min(self.node_time);
                }
                let moves = self.camera_pan.map_or(0.0, |pan| pan.max_duration());
                let at = self.node_time + moves;
                shots.push(ShotAhead { at, shot });
            }
            played.append(&mut events);
            let Some(next) = self.active_keyframes.get(self.next_keyframe) else {
                return (shots, played);
            };
            self.node_time = self.node_time.max(next.time);
            events = self.fire_due_keyframes();
        }
    }

    /// The piece of a cast placeable that `action` shows or hides.
    fn piece_change(&self, action: &TimelineAction) -> Option<CutsceneEvent> {
        // An action the game leaves out changes nothing (see `apply_action`).
        if action.flag == Some(true) {
            return None;
        }
        let shown = match action.kind.as_str() {
            "Set Dyn Piece Visible" => true,
            "Set Dyn Piece Invisible" => false,
            _ => return None,
        };
        let piece = action.arg.trim().parse().ok()?;
        match self.resolve_target(action.actor) {
            ActorTarget::CastNpc(record) if record.starts_with("plc.") => {
                Some(CutsceneEvent::PlaceablePiece {
                    record,
                    piece,
                    shown,
                })
            }
            _ => None,
        }
    }

    /// The pieces that the rest of the active node would still show or hide.
    /// A scene that the player skips to its end enters no further node, so
    /// nothing else gives these.
    pub fn piece_changes_left(&self) -> Vec<CutsceneEvent> {
        self.active_keyframes
            .iter()
            .skip(self.next_keyframe)
            .flat_map(|keyframe| &keyframe.actions)
            .filter_map(|action| self.piece_change(action))
            .collect()
    }

    /// A cast placeable has no mark: the first time an action shows or
    /// animates it, it stands at the origin of the node's stage, turned as the
    /// stage is, and its clips move it from there (the Knight's dropship flies
    /// in on `custom_cinematic_01` from the `opening_ship_cinematic` origin).
    fn place_prop(&mut self, action: &TimelineAction) -> Option<CutsceneEvent> {
        if !matches!(
            action.kind.as_str(),
            "Play Animation" | "Queue Animation" | "Set Dyn Piece Visible"
        ) {
            return None;
        }
        let ActorTarget::CastNpc(fqn) = self.resolve_target(action.actor) else {
            return None;
        };
        if !fqn.starts_with("plc.") || self.props_placed.contains(&fqn) {
            return None;
        }
        let stage = self.node_stage.as_deref().and_then(|s| self.stage(s));
        let near = |p: &ActorPose| {
            stage.map_or(0.0, |s| {
                let (a, b) = (p.position, s.origin);
                (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
            })
        };
        let anchor = self
            .prop_anchors
            .get(&fqn)
            .and_then(|all| all.iter().min_by(|a, b| near(a).total_cmp(&near(b))))
            .copied();
        if let (Some(a), Some(s)) = (anchor, stage)
            && !self.looks_ahead
        {
            println!(
                "cutscene prop {fqn}: anchor {:?}, {:.0} m from stage {} at {:?}",
                a.position,
                near(&a).sqrt(),
                s.fqn,
                s.origin
            );
        }
        let pose = match anchor {
            Some(anchor) => anchor,
            None => {
                let stage = stage?;
                let f = stage.rotation.rotate(V3::Z);
                let len = (f.x * f.x + f.z * f.z).sqrt().max(1e-5);
                ActorPose {
                    position: stage.origin,
                    facing: [f.x / len, 0.0, f.z / len],
                }
            }
        };
        self.props_placed.insert(fqn.clone());
        Some(CutsceneEvent::PlaceActor {
            target: ActorTarget::CastNpc(fqn),
            pose,
        })
    }

    fn resolve_target(&self, actor_id: i64) -> ActorTarget {
        if actor_id == ACTOR_PLAYER {
            return ActorTarget::Player;
        }
        if actor_id == ACTOR_PLAYER_2 {
            return ActorTarget::Party(2);
        }
        if actor_id == ACTOR_PLAYER_3 {
            return ActorTarget::Party(3);
        }
        if actor_id == ACTOR_PLAYER_4 {
            return ActorTarget::Party(4);
        }
        if actor_id == ACTOR_CC_1 {
            return ActorTarget::Companion(1);
        }
        if actor_id == ACTOR_CC_2 {
            return ActorTarget::Companion(2);
        }
        if actor_id == ACTOR_CC_3 {
            return ActorTarget::Companion(3);
        }
        if actor_id == ACTOR_CC_4 {
            return ActorTarget::Companion(4);
        }
        // The speaker and listener slots stand for whoever says and hears
        // this node's line: with several NPCs in a scene, not always the
        // conversation's own NPC.
        if actor_id == ACTOR_SPEAKER {
            return if self.speaker_is_player {
                ActorTarget::Player
            } else {
                self.speaker_target
                    .clone()
                    .unwrap_or(ActorTarget::PrimaryNpc)
            };
        }
        if actor_id == ACTOR_LISTENER {
            return if self.speaker_is_player {
                self.listener_target
                    .clone()
                    .unwrap_or(ActorTarget::PrimaryNpc)
            } else {
                // One NPC speaking to another, whichever is the primary.
                match &self.listener_target {
                    Some(t @ ActorTarget::CastNpc(_)) => t.clone(),
                    Some(ActorTarget::PrimaryNpc)
                        if self
                            .speaker_target
                            .as_ref()
                            .is_some_and(|s| *s != ActorTarget::PrimaryNpc) =>
                    {
                        ActorTarget::PrimaryNpc
                    }
                    _ => ActorTarget::Player,
                }
            };
        }
        if let Some((_, fqn)) = self.cast.iter().find(|(id, _)| *id == actor_id) {
            if let Some(primary) = &self.primary_npc_fqn {
                let fqn_last = fqn.rsplit('.').next().unwrap_or(fqn);
                let pri_last = primary.rsplit('.').next().unwrap_or(primary);
                if fqn.eq_ignore_ascii_case(primary)
                    || fqn_last
                        .replace('_', "")
                        .eq_ignore_ascii_case(&pri_last.replace('_', ""))
                {
                    return ActorTarget::PrimaryNpc;
                }
            }
            return ActorTarget::CastNpc(fqn.clone());
        }
        ActorTarget::CastNpc(format!("{UNKNOWN_ACTOR}{actor_id}"))
    }

    fn apply_camera_pan(&mut self, shot: CameraShot, pan: CameraPan) {
        if pan.max_duration() > 0.01 && self.shot.is_some() {
            self.camera_pan = Some(pan);
        } else {
            self.camera_pan = None;
            self.shot = Some(shot);
        }
    }

    fn resolve_look_at(&self, arg: &str) -> LookAtTarget {
        let arg = arg.trim();
        if arg.is_empty()
            || arg.eq_ignore_ascii_case("OFF")
            || arg.eq_ignore_ascii_case("NONE")
            || arg.eq_ignore_ascii_case("DEFAULT")
        {
            LookAtTarget::Off
        } else if arg.eq_ignore_ascii_case("PLAYER")
            || arg.eq_ignore_ascii_case("PLAYER 1")
            || arg.eq_ignore_ascii_case("PC")
            || arg.eq_ignore_ascii_case("PC1")
        {
            LookAtTarget::Actor(ActorTarget::Player)
        } else if arg.eq_ignore_ascii_case("CC 1") || arg.eq_ignore_ascii_case("COMPANION 1") {
            LookAtTarget::Actor(ActorTarget::Companion(1))
        } else if arg.eq_ignore_ascii_case("CC 2") || arg.eq_ignore_ascii_case("COMPANION 2") {
            LookAtTarget::Actor(ActorTarget::Companion(2))
        } else if arg.eq_ignore_ascii_case("CC 3") || arg.eq_ignore_ascii_case("COMPANION 3") {
            LookAtTarget::Actor(ActorTarget::Companion(3))
        } else if arg.eq_ignore_ascii_case("CC 4") || arg.eq_ignore_ascii_case("COMPANION 4") {
            LookAtTarget::Actor(ActorTarget::Companion(4))
        } else if arg.eq_ignore_ascii_case("SPEAKER") {
            LookAtTarget::Actor(self.resolve_target(ACTOR_SPEAKER))
        } else if arg.eq_ignore_ascii_case("LISTENER") {
            LookAtTarget::Actor(self.resolve_target(ACTOR_LISTENER))
        } else if let Some(primary) = &self.primary_npc_fqn
            && (arg.eq_ignore_ascii_case(primary)
                || arg
                    .rsplit('.')
                    .next()
                    .unwrap_or(arg)
                    .replace('_', "")
                    .eq_ignore_ascii_case(
                        &primary
                            .rsplit('.')
                            .next()
                            .unwrap_or(primary)
                            .replace('_', ""),
                    ))
        {
            LookAtTarget::Actor(ActorTarget::PrimaryNpc)
        } else {
            LookAtTarget::Actor(ActorTarget::CastNpc(arg.to_string()))
        }
    }

    fn apply_action(&mut self, action: &TimelineAction) -> Option<CutsceneEvent> {
        // Field 0x4000_0003_b970_d7ce (`hydIgnore`) marks a timeline action as
        // disabled/muted in the cutscene editor (such as the old
        // `opening_drop_ship` animations replaced by the VFX shuttle in the
        // Sith Inquisitor intro).
        if action.flag == Some(true) {
            return None;
        }
        // A personal holocom call keeps its own stage's cameras and marks: the
        // conversation's camera cuts and marks belong to its in-person scenes.
        if self.holocall.is_some()
            && matches!(
                action.kind.as_str(),
                "Set Camera"
                    | "Move Camera"
                    | "Pan Camera"
                    | "Blend Camera"
                    | "Move Camera To Mark"
                    | "Set Mark"
            )
        {
            return None;
        }
        match action.kind.as_str() {
            "Set Camera"
            | "Move Camera"
            | "Pan Camera"
            | "Blend Camera"
            | "Move Camera To Mark" => {
                // The install has no `Move Camera` action; its pans are named
                // `Move Camera To Mark`, and a `Set Camera` can carry a move
                // of its own (`move=True;cameramoveduration=5.0;`).
                let explicit = action
                    .param_f32("duration")
                    .or_else(|| action.param_f32("pan"))
                    .or_else(|| action.param_f32("blend"))
                    .or_else(|| action.param_f32("time"));
                let (move_dur, move_ease, rot_dur, rot_ease, fov_dur, fov_ease) =
                    if let Some(d) = explicit {
                        (
                            d,
                            Easing::EaseInOut,
                            d,
                            Easing::EaseInOut,
                            d,
                            Easing::EaseInOut,
                        )
                    } else {
                        let is_set = action.kind == "Set Camera";
                        let move_on = if is_set {
                            action.param_bool("move").unwrap_or(false)
                        } else {
                            true
                        };
                        let rotate_on = if is_set {
                            action.param_bool("rotate").unwrap_or(move_on)
                        } else {
                            true
                        };
                        let fov_on = action.param_bool("fovchange").unwrap_or(false);
                        let m_dur = if move_on {
                            action
                                .param_f32("cameramoveduration")
                                .or_else(|| action.param_f32("camerarotateduration"))
                                .unwrap_or(1.5)
                        } else {
                            0.0
                        };
                        let r_dur = if rotate_on {
                            action
                                .param_f32("camerarotateduration")
                                .or_else(|| action.param_f32("cameramoveduration"))
                                .unwrap_or(1.5)
                        } else {
                            0.0
                        };
                        let f_dur = if fov_on {
                            action
                                .param_f32("camerafovduration")
                                .unwrap_or_else(|| m_dur.max(r_dur).max(1.5))
                        } else {
                            0.0
                        };
                        (
                            m_dur,
                            Easing::from_param(action.param_str("movetype")),
                            r_dur,
                            Easing::from_param(action.param_str("rotatetype")),
                            f_dur,
                            Easing::from_param(action.param_str("fovtype")),
                        )
                    };

                // `axes` is the turn of the camera's stage. A position
                // override is a step along the stage's own axes, in its units
                // of ten metres.
                let apply_overrides = |mut shot: CameraShot, axes: Option<Quat>| -> CameraShot {
                    let step = ["X", "Y", "Z"].map(|axis| {
                        action
                            .param_f32(&format!("overridePosition{axis}"))
                            .unwrap_or(0.0)
                    });
                    if let Some(axes) = axes
                        && step != [0.0; 3]
                    {
                        let step = axes.rotate(V3::from_array(step) * GR2_TO_METRES);
                        shot.eye[0] += step.x;
                        shot.eye[1] += step.y;
                        shot.eye[2] += step.z;
                    }
                    if let Some(dfov) = action.param_f32("overrideFOV") {
                        shot.fov_degrees = (shot.fov_degrees + dfov).clamp(12.0, 75.0);
                    }
                    let rx = action.param_f32("overrideRotationX").unwrap_or(0.0);
                    let ry = action.param_f32("overrideRotationY").unwrap_or(0.0);
                    let rz = action.param_f32("overrideRotationZ").unwrap_or(0.0);
                    if rx != 0.0 || ry != 0.0 || rz != 0.0 {
                        let delta = placement_turn([rx, ry, rz]);
                        shot.rotation = turn_product(shot.rotation, delta).normalized();
                    }
                    shot
                };

                let make_pan = |from: CameraShot, to: CameraShot| CameraPan {
                    from,
                    to,
                    elapsed: 0.0,
                    move_duration: move_dur,
                    move_easing: move_ease,
                    rotate_duration: rot_dur,
                    rotate_easing: rot_ease,
                    fov_duration: fov_dur,
                    fov_easing: fov_ease,
                };

                if action.arg.starts_with("auto.") || action.arg.starts_with(REACTION_SHOT) {
                    // A shot of someone who is not here keeps the shot before
                    // it. No one else is filmed in their place.
                    let (target, pair) =
                        self.auto_pair(&self.resolve_target(action.actor), &action.arg)?;
                    let axes = self
                        .active_stage
                        .as_deref()
                        .and_then(|s| self.stage(s))
                        .map(|s| s.rotation);
                    let shot = apply_overrides(self.auto_shot(&action.arg, &pair), axes);
                    let from = self.shot.unwrap_or(shot);
                    self.apply_camera_pan(shot, make_pan(from, shot));
                    // The templates change the focus at once, as a cut does.
                    // When the camera travels to the shot instead, the focus
                    // travels with it.
                    let focus = self.auto_shot_focus(&action.arg, &pair, &shot);
                    let seconds = self
                        .camera_pan
                        .map_or(0.0, |p| p.move_duration.max(p.rotate_duration));
                    self.focus_on(Some((focus, seconds)));
                    let who = if matches!(target, ActorTarget::Player) {
                        "player"
                    } else {
                        "npc"
                    };
                    return Some(CutsceneEvent::Camera {
                        shot,
                        label: format!("{} ({who})", action.arg),
                    });
                }
                if let Some((stage_name, mark_name)) = action.arg.split_once(':')
                    && let Some((raw_shot, focus)) = self
                        .stage(stage_name)
                        .and_then(|s| Some((s.camera_shot(mark_name)?, s.camera_focus(mark_name))))
                {
                    let axes = self.stage(stage_name).map(|s| s.rotation);
                    let shot = apply_overrides(raw_shot, axes);
                    self.active_stage = Some(stage_name.to_string());
                    let from = self.shot.unwrap_or(shot);
                    self.apply_camera_pan(shot, make_pan(from, shot));
                    self.focus_on(focus);
                    let short = stage_name.rsplit('.').next().unwrap_or(stage_name);
                    return Some(CutsceneEvent::Camera {
                        shot,
                        label: format!("{short}:{mark_name}"),
                    });
                }
                None
            }
            "Set Mark" => {
                let (stage_name, mark_name) = action.arg.split_once(':')?;
                let mut pose = self.stage(stage_name)?.actor_pose(mark_name)?;
                let target = self.resolve_target(action.actor);
                // A hologram set on the projector it already stands on keeps
                // facing whom it addresses: the mark is the projector's (the
                // Poison Pit console's `NPC2` faces the console's way, away
                // from the agent kneeling at it), while Keeper's own mark
                // (`keeper_start:NPC1`) faces the agent.
                if self.holograms.contains(&target)
                    && matches!(target, ActorTarget::PrimaryNpc | ActorTarget::CastNpc(_))
                    && let Some(before) = self.pose_of(&target)
                {
                    let dx = before.position[0] - pose.position[0];
                    let dz = before.position[2] - pose.position[2];
                    if dx * dx + dz * dz < HOLOGRAM_RESEAT_METRES * HOLOGRAM_RESEAT_METRES {
                        pose.facing = before.facing;
                    }
                }
                match target {
                    ActorTarget::Player => {
                        self.player_pose = pose;
                        self.mark_overridden = true;
                    }
                    ActorTarget::PrimaryNpc => {
                        self.npc_pose = pose;
                        self.mark_overridden = true;
                    }
                    ActorTarget::CastNpc(ref name) => {
                        self.cast_poses.insert(name.clone(), pose);
                    }
                    ActorTarget::Companion(slot) => {
                        self.companion_poses.insert(slot, pose);
                    }
                    ActorTarget::Party(_) => {}
                }
                self.active_stage = Some(stage_name.to_string());
                Some(CutsceneEvent::PlaceActor { target, pose })
            }
            "Play WeaponType Animation" => Some(CutsceneEvent::PlayGesture {
                target: self.resolve_target(action.actor),
                action: format!("{WEAPON_ROLE}{}", action.arg.trim()),
                play: Playback::of(action),
                looping: false,
                queued: false,
            }),
            "Play Animation" | "Queue Animation" => {
                let target = self.resolve_target(action.actor);
                // The action's flag is no loop: it is set on about one in ten
                // of every kind of clip alike (gestures, walks, idles, a
                // shuttle's landing), and read as one the Inquisitor's shuttle
                // landed over and over. A clip loops when it is one by name.
                let looping = clip_loops(&action.arg);
                let queued = action.kind == "Queue Animation";
                Some(CutsceneEvent::PlayGesture {
                    target,
                    action: action.arg.clone(),
                    play: Playback::of(action),
                    looping,
                    queued,
                })
            }
            "Set Posture" | "Snap To Posture" => {
                let target = self.resolve_target(action.actor);
                Some(CutsceneEvent::SetPosture {
                    target,
                    posture: posture_action(&action.arg),
                    snap: action.kind == "Snap To Posture",
                    play: Playback::of(action),
                })
            }
            "Equip Weapon" => {
                let target = self.resolve_target(action.actor);
                Some(CutsceneEvent::EquipWeapon {
                    target,
                    weapon: equip_weapon_action(&action.arg),
                })
            }
            "Hide Helmet" => {
                let target = self.resolve_target(action.actor);
                Some(CutsceneEvent::HideHelmet {
                    target,
                    hidden: action_bool(&action.arg, true),
                })
            }
            "Set Look At" | "Set Target" => {
                let target = self.resolve_target(action.actor);
                let look_at = self.resolve_look_at(&action.arg);
                Some(CutsceneEvent::LookAt { target, look_at })
            }
            "Hide Actor" => {
                let target = self.resolve_target(action.actor);
                let trimmed = action.arg.trim();
                let hidden = if trimmed.eq_ignore_ascii_case("true") {
                    true
                } else if trimmed.eq_ignore_ascii_case("false") {
                    false
                } else {
                    action.flag.unwrap_or(false)
                };
                Some(CutsceneEvent::HideActor { target, hidden })
            }
            "Fade to Black" | "Fade from Black" => {
                let to_black = action.kind == "Fade to Black";
                let seconds = parse_fade_seconds(&action.arg);
                self.fade.start(to_black, seconds);
                if let Some(start) = action.param_f32("start")
                    && start > 0.0
                {
                    self.fade.step(start);
                }
                Some(CutsceneEvent::Fade { to_black, seconds })
            }
            "Play Music" => {
                let cue = action.arg.trim();
                if cue.is_empty() {
                    None
                } else {
                    Some(CutsceneEvent::PlayMusic {
                        cue: cue.to_string(),
                    })
                }
            }
            "Play SFX" | "Play SFX From Camera" | "Start Looping Sound" => {
                Some(CutsceneEvent::Sound {
                    event: action.arg.trim().to_string(),
                    stop: false,
                })
            }
            "Stop Looping Sound" => Some(CutsceneEvent::Sound {
                event: action.arg.trim().to_string(),
                stop: true,
            }),
            "Play Appearance" => Some(CutsceneEvent::Appearance {
                target: self.resolve_target(action.actor),
                script: action.arg.trim().to_string(),
            }),
            // A cast placeable's body is one piece of its record. Only that
            // piece's number shows or hides the body. `piece_change` gives the
            // pieces that are effects.
            "Set Dyn Piece Visible" | "Set Dyn Piece Invisible" => {
                let target = self.resolve_target(action.actor);
                let rig = match &target {
                    ActorTarget::CastNpc(record) => self.prop_rigs.get(record).copied(),
                    _ => None,
                };
                let piece = action.arg.trim().parse::<usize>().ok()?;
                (piece == rig.unwrap_or(1)).then(|| CutsceneEvent::HideActor {
                    target,
                    hidden: action.kind == "Set Dyn Piece Invisible",
                })
            }
            // Draw or holster at once.
            "Pop Weapon In" => Some(CutsceneEvent::EquipWeapon {
                target: self.resolve_target(action.actor),
                weapon: match action.arg.trim() {
                    "ALL" | "" => Weapon::Drawn(None),
                    slot => Weapon::Drawn(Some(slot.to_string())),
                },
            }),
            "Pop Weapon Out" => Some(CutsceneEvent::EquipWeapon {
                target: self.resolve_target(action.actor),
                weapon: Weapon::None,
            }),
            "Scale Actor" => {
                action
                    .arg
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .map(|scale| CutsceneEvent::ScaleActor {
                        target: self.resolve_target(action.actor),
                        scale: scale.max(0.0),
                    })
            }
            "Start Custom Camera Shake" => Some(CutsceneEvent::CameraShake {
                preset: "custom".into(),
                intensity: action.param_f32("magnitude").unwrap_or(0.3).max(0.0),
                duration: 30.0,
            }),
            "Stop Custom Camera Shake" => Some(CutsceneEvent::CameraShake {
                preset: "custom".into(),
                intensity: 0.0,
                duration: 0.0,
            }),
            "Fade to Overlay" | "Fade from Overlay" => {
                let screen = overlay_screen_name(&action.params);
                Some(CutsceneEvent::Overlay {
                    overlay: self.overlays.screen(&screen).cloned(),
                    screen,
                    on: action.kind == "Fade to Overlay",
                    seconds: parse_fade_seconds(&action.arg),
                })
            }
            "Fade to Color" | "Fade from Color" => {
                let to_black = action.kind == "Fade to Color";
                let seconds = parse_fade_seconds(&action.arg);
                self.fade.start(to_black, seconds);
                Some(CutsceneEvent::Fade { to_black, seconds })
            }
            "Play VFX" | "Play Targeted VFX" | "Stop Character VFX" => {
                Some(CutsceneEvent::Effect {
                    target: self.resolve_target(action.actor),
                    fx: action.arg.trim().to_string(),
                    stop: action.kind == "Stop Character VFX",
                })
            }
            "Play Camera Shake" => {
                let preset = action.arg.trim().to_string();
                let intensity = action.param_f32("intensity").unwrap_or(0.15).max(0.0);
                let duration = action
                    .param_f32("duration")
                    .or_else(|| action.param_f32("time"))
                    .unwrap_or(0.5)
                    .max(0.0);
                Some(CutsceneEvent::CameraShake {
                    preset,
                    intensity,
                    duration,
                })
            }
            "Change Hologram Mode" => {
                // The action names an actor, but the game ignores it.
                self.ghost_look = GhostLook::of(action, self.last_ghost_look);
                self.last_ghost_look = self.ghost_look.or(self.last_ghost_look);
                Some(CutsceneEvent::HologramLook {
                    ghost: self.ghost_look,
                    actors: self.holograms.clone(),
                })
            }
            "Set CSS Enabled" => {
                let enabled = action
                    .flag
                    .unwrap_or_else(|| action_bool(&action.arg, true));
                Some(CutsceneEvent::Lighting(LightingChange::Css {
                    enabled,
                    key_direction: css_pair(action, "KeyLightDirection"),
                    key_color: css_triple(action, "KeyLightColor"),
                    ambient_direction: css_pair(action, "AmbientLightDirection"),
                    ambient_color: css_triple(action, "AmbientLightColor"),
                    environment_intensity: css_values(action, "EnvironmentSchemeLightIntensity")
                        .and_then(|v| v.first().copied()),
                }))
            }
            "Enable Auto Lighting" => Some(CutsceneEvent::Lighting(LightingChange::Auto {
                enabled: action
                    .flag
                    .unwrap_or_else(|| action_bool(&action.arg, true)),
            })),
            "Adjust Auto Lighting" => Some(CutsceneEvent::Lighting(LightingChange::AutoAdjust {
                horizontal_deg: action.param_f32("xRotation").unwrap_or(-30.0),
                vertical_deg: action.param_f32("yRotation").unwrap_or(40.0),
                intensity: action.param_f32("intensity").unwrap_or(1.0).max(0.0),
            })),
            "Set Global Cloth Simulation" => Some(CutsceneEvent::ClothSimulation {
                enabled: !action.arg.trim().eq_ignore_ascii_case("off")
                    && action_bool(&action.arg, true),
            }),
            "Enable Continuous Cameras" => {
                let arg = action.arg.trim();
                self.continuous_cameras =
                    arg.eq_ignore_ascii_case("enable") || action_bool(arg, false);
                None
            }
            "Override Fade Timeout" => {
                self.fade.timeout = action.arg.trim().parse::<f32>().ok().filter(|s| *s > 0.0);
                self.fade.held = 0.0;
                None
            }
            "Set Dynamic Placeable State"
            | "Set Cinematic Dynamic Placeable State"
            | "Queue Dyn State Change"
            | "Set State"
            | "Transition to State" => {
                let state = action.arg.trim();
                if state.is_empty() {
                    None
                } else {
                    Some(CutsceneEvent::PlaceableState {
                        target: self.resolve_target(action.actor),
                        state: state.to_string(),
                        queued: action.kind == "Queue Dyn State Change"
                            || action.kind == "Transition to State",
                    })
                }
            }
            "Set Dyn Group Visible" | "Set Dyn Group Invisible" | "Set Visible" => {
                let visible = if action.kind == "Set Visible" {
                    action
                        .flag
                        .unwrap_or_else(|| action_bool(&action.arg, true))
                } else {
                    action.kind == "Set Dyn Group Visible"
                };
                let arg = action.arg.trim();
                Some(CutsceneEvent::DynGroupVisible {
                    target: self.resolve_target(action.actor),
                    group: if arg == "1" || arg.eq_ignore_ascii_case("true") {
                        String::new()
                    } else {
                        arg.to_string()
                    },
                    visible,
                })
            }
            "Start Character Foley" | "Stop Character Foley" => Some(CutsceneEvent::Foley {
                target: self.resolve_target(action.actor),
                on: action.kind == "Start Character Foley",
            }),
            _ => None,
        }
    }
}

/// The comma-separated numbers of a `Set CSS Enabled` parameter
/// (`KeyLightColor=0.67,0.67,0.60,True;`), when its trailing flag turns the
/// override on. A `False` flag leaves that light at the scene's default.
fn css_values(action: &TimelineAction, key: &str) -> Option<Vec<f32>> {
    let raw = action.param_str(key)?;
    let mut parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if let Some(last) = parts.last()
        && last.parse::<f32>().is_err()
    {
        if !action_bool(last, true) {
            return None;
        }
        parts.pop();
    }
    let values: Vec<f32> = parts.iter().filter_map(|p| p.parse().ok()).collect();
    (!values.is_empty()).then_some(values)
}

fn css_pair(action: &TimelineAction, key: &str) -> Option<[f32; 2]> {
    let v = css_values(action, key)?;
    (v.len() >= 2).then(|| [v[0], v[1]])
}

fn css_triple(action: &TimelineAction, key: &str) -> Option<[f32; 3]> {
    let v = css_values(action, key)?;
    (v.len() >= 3).then(|| [v[0], v[1], v[2]])
}

/// The overlay screen a `Fade to Overlay` names: its parameters hold the
/// bare name (`Valkorion_Cinematic`), with or without a trailing `;`.
fn overlay_screen_name(params: &str) -> String {
    params
        .split(';')
        .map(str::trim)
        .find(|p| !p.is_empty())
        .map(|p| p.rsplit('=').next().unwrap_or(p).trim().to_string())
        .unwrap_or_default()
}

fn parse_fade_seconds(arg: &str) -> f32 {
    let trimmed = arg.trim();
    if trimmed.eq_ignore_ascii_case("instant") {
        0.0
    } else if trimmed.eq_ignore_ascii_case("in") || trimmed.eq_ignore_ascii_case("out") {
        0.5
    } else {
        trimmed.parse::<f32>().unwrap_or(0.5).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::cnv::{Keyframe, StageGroup, StageMarkRef, Timeline};
    use fmt_swtor::stg::{Kind, Mark, Shape, Stage};

    #[test]
    fn a_state_names_its_resting_clips_best_first() {
        assert_eq!(
            placeable_state_clips("Idle_Landed"),
            ["mv_landed_idle", "mv_landed"]
        );
        let back = placeable_state_clips("Idle_Hover_Backward");
        assert_eq!(back[..2], ["mv_hover_back_idle", "mv_hover_back"]);
        assert!(back.contains(&"mv_hover_idle_spun".to_string()));
        assert!(back.contains(&"mv_hover_idle".to_string()));
        assert_eq!(placeable_state_clips("Hidden")[0], "mv_hidden_idle");
    }

    #[test]
    fn a_state_change_shows_or_hides_the_placeable_by_its_rig() {
        let mut dir = Director::new(
            HashMap::new(),
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        let fqn = "plc.x.ship".to_string();
        dir.prop_states.insert(
            fqn.clone(),
            [
                ("idle_hidden".to_string(), false),
                ("idle_landed".to_string(), true),
            ]
            .into(),
        );
        let change = |state: &str, queued| CutsceneEvent::PlaceableState {
            target: ActorTarget::CastNpc(fqn.clone()),
            state: state.into(),
            queued,
        };
        let out = dir.placeable_state_effects(&change("Idle_Landed", false));
        assert!(matches!(
            out[0],
            CutsceneEvent::HideActor { hidden: false, .. }
        ));
        assert!(
            matches!(&out[1], CutsceneEvent::PlayGesture { action, looping: true, .. }
            if action == "placeable state:Idle_Landed")
        );
        // Queued after a state it has gone to already: left to the clips.
        assert!(
            dir.placeable_state_effects(&change("Idle_Hidden", true))
                .is_empty()
        );
        let out = dir.placeable_state_effects(&change("Idle_Hidden", false));
        assert!(matches!(
            out[0],
            CutsceneEvent::HideActor { hidden: true, .. }
        ));
        // A placeable no state change has reached takes a queued one at once.
        let mut fresh = Director::new(
            HashMap::new(),
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        assert!(
            !fresh
                .placeable_state_effects(&change("Idle_Landed", true))
                .is_empty()
        );
    }

    /// A `plc.` record whose `dyn.` record lists the given files in order.
    struct Pieces(&'static [&'static str]);

    impl PrototypeSource for Pieces {
        fn fields_by_name(&self, name: &str) -> Result<fmt_swtor::gom::fields::Fields, String> {
            use fmt_swtor::gom::fields::{Field, Fields, Value};
            let one = |id, value| Field { id, kind: 0, value };
            let fields = match name {
                "plc.x.ship" => vec![one(PLC_MODEL, Value::Str("dyn.x.ship".into()))],
                "dyn.x.ship" => vec![one(
                    DYN_PIECES,
                    Value::List(
                        self.0
                            .iter()
                            .map(|file| {
                                Value::Object(vec![one(
                                    DYN_PIECE_FILE,
                                    Value::Str(file.to_string()),
                                )])
                            })
                            .collect(),
                    ),
                )],
                _ => return Err(name.into()),
            };
            Ok(Fields {
                header_ids: vec![],
                class: 0,
                fields,
            })
        }
        fn fields_and_name_by_id(
            &self,
            id: u64,
        ) -> Result<(String, fmt_swtor::gom::fields::Fields), String> {
            Err(format!("{id:#x}"))
        }
    }

    #[test]
    fn a_placeables_body_is_its_first_character_spec() {
        let ship = Pieces(&["fx/bolt.fxspec", "fx/bolt.fxspec", "ships/mag_ship.MAG"]);
        assert_eq!(rig_piece(&ship, "plc.x.ship"), Some(3));
        assert_eq!(
            rig_piece(&Pieces(&["ships/mag_ship.mag"]), "plc.x.ship"),
            Some(1)
        );
        assert_eq!(rig_piece(&Pieces(&["door.gr2"]), "plc.x.ship"), None);
        assert_eq!(rig_piece(&ship, "plc.x.other"), None);
    }

    /// A director whose cast has a ship as actor 7, built from piece `rig`.
    fn with_ship(rig: Option<usize>) -> Director {
        let pose = ActorPose {
            position: [0.0; 3],
            facing: [0.0, 0.0, 1.0],
        };
        let mut dir = Director::new(
            HashMap::new(),
            vec![(7, "plc.x.ship".into())],
            pose,
            pose,
            None,
        );
        if let Some(rig) = rig {
            dir.prop_rigs.insert("plc.x.ship".into(), rig);
        }
        dir
    }

    fn piece_action(show: bool, piece: &str) -> TimelineAction {
        TimelineAction {
            kind: if show {
                "Set Dyn Piece Visible".into()
            } else {
                "Set Dyn Piece Invisible".into()
            },
            arg: piece.into(),
            actor: 7,
            params: String::new(),
            flag: None,
        }
    }

    #[test]
    fn only_the_rigs_own_piece_shows_or_hides_a_placeable() {
        let hidden =
            |dir: &mut Director, show, piece| match dir.apply_action(&piece_action(show, piece)) {
                Some(CutsceneEvent::HideActor { hidden, .. }) => Some(hidden),
                _ => None,
            };
        // The Destroyer's hull is piece 17. Pieces 1 to 16 are its blaster
        // bolts.
        let mut dir = with_ship(Some(17));
        assert_eq!(hidden(&mut dir, false, "1"), None);
        assert_eq!(hidden(&mut dir, false, "16"), None);
        assert_eq!(hidden(&mut dir, false, "17"), Some(true));
        assert_eq!(hidden(&mut dir, true, "17"), Some(false));
        // A placeable whose body is piece 1 answers to piece 1, and so does
        // one whose record was not read.
        for rig in [Some(1), None] {
            let mut dir = with_ship(rig);
            assert_eq!(hidden(&mut dir, false, "1"), Some(true));
            assert_eq!(hidden(&mut dir, false, "2"), None);
        }
    }

    #[test]
    fn skipping_a_node_still_hides_the_piece_it_would_have_hidden() {
        let mut dir = with_ship(Some(17));
        dir.active_keyframes = vec![Keyframe {
            time: 5.0,
            actions: vec![piece_action(false, "17")],
        }];
        assert!(
            dir.flush_remaining_state()
                .iter()
                .any(|e| matches!(e, CutsceneEvent::HideActor { hidden: true, .. }))
        );
    }

    /// The pieces that `events` show or hide.
    fn piece_changes(events: &[CutsceneEvent]) -> Vec<(&str, usize, bool)> {
        events
            .iter()
            .filter_map(|event| match event {
                CutsceneEvent::PlaceablePiece {
                    record,
                    piece,
                    shown,
                } => Some((record.as_str(), *piece, *shown)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_piece_a_scene_shows_or_hides_is_told_once() {
        let mut ignored = piece_action(true, "4");
        ignored.flag = Some(true);
        let mut on_a_person = piece_action(true, "5");
        on_a_person.actor = ACTOR_SPEAKER;
        let actions = vec![
            piece_action(true, "1"),
            piece_action(false, "2"),
            piece_action(true, "door"),
            ignored,
            on_a_person,
        ];
        let want = [("plc.x.ship", 1, true), ("plc.x.ship", 2, false)];
        let waiting = |time| {
            let mut dir = with_ship(None);
            dir.node_duration = 6.0;
            dir.active_keyframes = vec![Keyframe {
                time,
                actions: actions.clone(),
            }];
            dir
        };
        assert_eq!(piece_changes(&waiting(0.0).fire_due_keyframes()), want);

        // Skipping to the next node gives them early.
        let mut dir = waiting(5.0);
        assert!(piece_changes(&dir.fire_due_keyframes()).is_empty());
        assert_eq!(piece_changes(&dir.piece_changes_left()), want);
        assert_eq!(piece_changes(&dir.flush_remaining_state()), want);
        assert!(dir.piece_changes_left().is_empty());

        // Skipping to the end of a line gives them with the next step, even
        // when the caller drops what the skip itself answered.
        let mut dir = waiting(5.0);
        dir.skip_to_end();
        assert_eq!(piece_changes(&dir.advance(0.0)), want);
        assert!(piece_changes(&dir.advance(0.0)).is_empty());
    }

    #[test]
    fn a_named_place_is_the_nearest_object_of_that_name() {
        use fmt_swtor::area::{Area, Instance, PARENT, POSITION, Prop};
        let object = |id, name: &str, at: [f32; 3], parent: Option<u64>| {
            let mut props = vec![
                (POSITION, Prop::Vec3(at)),
                (INSTANCE_NAME, Prop::Str(name.into())),
            ];
            if let Some(parent) = parent {
                props.push((PARENT, Prop::Long(parent)));
            }
            Instance {
                id,
                asset: 1,
                props,
            }
        };
        let area = swtor_world::areas::ParsedArea {
            area_id: String::new(),
            area_bytes: vec![],
            area: Area {
                rooms: vec!["bridge".into(), "hall".into()],
                assets: vec![],
                paths: vec![],
                name: String::new(),
                id: 0,
            },
            rooms: vec![
                (
                    "bridge".into(),
                    Some(Ok(vec![
                        object(1, "frame", [1.0, 0.0, 0.0], None),
                        object(2, "vfx_node_hyperspace", [0.0, 0.0, 2.0], Some(1)),
                    ])),
                ),
                (
                    "hall".into(),
                    Some(Ok(vec![object(3, "VFX_node_hyperspace", [50.0; 3], None)])),
                ),
            ],
            room_schemes: vec![None, None],
        };
        // Positions are in metres, ten to a game unit, and follow the parent.
        let near = named_place(&area, "vfx_node_hyperspace", [0.0; 3]).unwrap();
        for (a, b) in near.position.iter().zip([10.0, 0.0, 20.0]) {
            assert!((a - b).abs() < 1e-3, "{near:?}");
        }
        let far = named_place(&area, "vfx_node_hyperspace", [490.0; 3]).unwrap();
        assert!((far.position[0] - 500.0).abs() < 1e-3);
        assert_eq!(named_place(&area, "fx_target_hyperspace", [0.0; 3]), None);
        assert_eq!(named_place(&area, "", [0.0; 3]), None);
    }

    fn mark(
        name: &str,
        kind: Kind,
        pos: [f32; 3],
        angles: Option<[f32; 3]>,
        fov: Option<f32>,
    ) -> Mark {
        Mark {
            name: name.into(),
            kind,
            place: Shape::Vector,
            position: pos,
            angles,
            angle_shape: angles.map(|_| Shape::Vector),
            field_of_view: fov,
            depth_of_field: None,
            shot_type: None,
            frames: vec![],
            frames_refs: vec![],
            actor_scale: None,
            actor_action: None,
            numbers: vec![],
        }
    }

    /// A stage at `x` with two cameras and two places for the player.
    fn stage_at(x: f32) -> WorldStage {
        let camera = |name: &str, z: f32| {
            mark(
                name,
                Kind::Camera,
                [0.0, 0.2, z],
                Some([0.0; 3]),
                Some(30.0),
            )
        };
        WorldStage {
            fqn: String::new(),
            origin: [x, 0.0, 0.0],
            rotation: Quat::IDENTITY,
            stage: Stage {
                marks: vec![
                    camera("CAM1", 1.0),
                    camera("CAM2", 2.0),
                    mark("PC1", Kind::Actor, [0.0; 3], None, None),
                    mark("PC2", Kind::Actor, [5.0, 0.0, 0.0], None, None),
                ],
                auto_cameras: vec![],
                numbers: vec![],
            },
        }
    }

    fn scene_node(id: i64, actions: &[(f32, &str, &str, &str)]) -> Node {
        let keyframe = |&(time, kind, arg, params): &(f32, &str, &str, &str)| Keyframe {
            time,
            actions: vec![TimelineAction {
                kind: kind.into(),
                arg: arg.into(),
                actor: ACTOR_PLAYER,
                params: params.into(),
                flag: None,
            }],
        };
        Node {
            id,
            timelines: vec![Timeline {
                keyframes: actions.iter().map(keyframe).collect(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_scene_tells_the_shots_that_it_will_take() {
        let pose = ActorPose {
            position: [0.0; 3],
            facing: [0.0, 0.0, 1.0],
        };
        let stages = [("stg.near", 0.0), ("stg.far", 500.0)];
        let stages = stages.map(|(name, x)| (name.to_string(), stage_at(x)));
        let mut scene = Director::new(stages.into_iter().collect(), vec![], pose, pose, None);
        let cnv = Conversation::default();
        let node = scene_node(
            1,
            &[
                (0.0, "Set Camera", "stg.near:CAM1", ""),
                (2.0, "Set Camera", "stg.near:CAM2", ""),
                (3.0, "Set Mark", "stg.far:PC2", ""),
                (3.0, "Set Camera", "auto.CLOSE_UP", ""),
                (
                    4.0,
                    "Set Camera",
                    "stg.far:CAM1",
                    "move=True;cameramoveduration=3.0;",
                ),
                (9.0, "Fade to Black", "1.0", ""),
            ],
        );
        let after = scene_node(
            2,
            &[
                (0.0, "Set Camera", "stg.far:CAM2", ""),
                (1.0, "Set Camera", "auto.CLOSE_UP", ""),
            ],
        );
        let silent = scene_node(3, &[(1.5, "Set Camera", "stg.near:CAM1", "")]);
        scene.enter_node(&cnv, &node, "jedi_knight", false);
        scene.advance(1.0);

        let before = format!("{scene:?}");
        let (here, next) = scene.shots_ahead(&cnv, &[&after, &silent], "jedi_knight", false);
        assert_eq!(
            format!("{scene:?}"),
            before,
            "the scene itself does not move"
        );

        let camera = |stage: &str, name: &str| scene.stage(stage).unwrap().camera_shot(name);
        let times: Vec<f32> = here.iter().map(|ahead| ahead.at).collect();
        // The camera needs three seconds to get to the last one.
        assert_eq!(times, [2.0, 3.0, 7.0]);
        assert_eq!(Some(here[0].shot), camera("stg.near", "CAM2"));
        assert_eq!(Some(here[2].shot), camera("stg.far", "CAM1"));
        // A close-up films the player where they stand by then, also in the
        // next node.
        for close_up in [here[1], next[0][1]] {
            assert!((close_up.shot.eye[0] - 550.0).abs() < 5.0, "{close_up:?}");
        }
        assert_eq!(next.len(), 2);
        assert_eq!((next[0][0].at, next[1][0].at), (0.0, 1.5));
        assert_eq!(Some(next[0][0].shot), camera("stg.far", "CAM2"));
        assert_eq!(Some(next[1][0].shot), camera("stg.near", "CAM1"));

        // What the scene really does.
        let mut taken = vec![];
        for _ in 0..80 {
            scene.advance(0.1);
            if taken.last() != Some(&scene.shot.unwrap()) {
                taken.push(scene.shot.unwrap());
            }
        }
        for ahead in &here {
            assert!(taken.contains(&ahead.shot), "{ahead:?}");
        }
    }

    #[test]
    fn a_scene_tells_what_it_will_play() {
        let pose = ActorPose {
            position: [0.0; 3],
            facing: [0.0, 0.0, 1.0],
        };
        let mut scene = Director::new(Default::default(), vec![], pose, pose, None);
        let cnv = Conversation::default();
        let node = scene_node(
            1,
            &[
                (0.0, "Play Animation", "already.over", ""),
                (2.0, "Set Posture", "sits.down", ""),
                (2.0, "Play VFX", "smoke", ""),
                (5.0, "Play Animation", "gets.up", ""),
            ],
        );
        let after = scene_node(
            2,
            &[
                (0.0, "Play Appearance", "epp.sparks", ""),
                (1.0, "Queue Animation", "waves", ""),
            ],
        );
        scene.enter_node(&cnv, &node, "jedi_knight", false);
        scene.advance(1.0);
        let before = format!("{scene:?}");
        let ahead = scene.events_ahead(&cnv, &[&after], "jedi_knight", false);
        assert_eq!(
            format!("{scene:?}"),
            before,
            "the scene itself does not move"
        );

        // What the scene really does.
        let mut played = vec![];
        for _ in 0..50 {
            played.extend(scene.advance(0.1));
        }
        played.extend(scene.enter_node(&cnv, &after, "jedi_knight", false));
        for _ in 0..20 {
            played.extend(scene.advance(0.1));
        }
        let plays = |events: &[CutsceneEvent]| -> Vec<String> {
            let plays = events.iter().filter(|event| {
                matches!(
                    event,
                    CutsceneEvent::PlayGesture { .. }
                        | CutsceneEvent::SetPosture { .. }
                        | CutsceneEvent::Effect { .. }
                        | CutsceneEvent::Appearance { .. }
                )
            });
            plays.map(|event| format!("{event:?}")).collect()
        };
        assert_eq!(plays(&ahead), plays(&played));
        let names = ["sits.down", "smoke", "gets.up", "epp.sparks", "waves"];
        assert_eq!(plays(&ahead).len(), names.len(), "{ahead:?}");
        for (event, name) in plays(&ahead).iter().zip(names) {
            assert!(event.contains(name), "{event} is not {name}");
        }
    }

    #[test]
    fn a_camera_move_that_is_cut_short_ends_with_the_cut() {
        let pose = ActorPose {
            position: [0.0; 3],
            facing: [0.0, 0.0, 1.0],
        };
        let stages = [("stg.near".to_string(), stage_at(0.0))];
        let mut scene = Director::new(stages.into_iter().collect(), vec![], pose, pose, None);
        let node = scene_node(
            1,
            &[
                (0.0, "Set Camera", "stg.near:CAM1", ""),
                (
                    1.0,
                    "Move Camera To Mark",
                    "stg.near:CAM2",
                    "cameramoveduration=9.0;",
                ),
                (4.0, "Set Camera", "stg.near:CAM1", ""),
            ],
        );
        scene.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        let (here, _) = scene.shots_ahead(&Conversation::default(), &[], "jedi_knight", false);
        let times: Vec<f32> = here.iter().map(|ahead| ahead.at).collect();
        assert_eq!(times, [4.0, 4.0]);
    }

    #[test]
    fn stage_asset_paths_become_gom_fqns() {
        assert_eq!(
            stage_asset_fqn(
                r"\gamedata\stg\location\all\single_player\player_ships\ship_tour\republic\ship_droid_intro.stg"
            )
            .as_deref(),
            Some("stg.location.all.single_player.player_ships.ship_tour.republic.ship_droid_intro")
        );
        assert_eq!(stage_asset_fqn(r"\art\prop\box.gr2"), None);
    }

    #[test]
    fn stage_camera_and_actor_marks_scale_to_metres_and_aim_at_actors() {
        // Real numbers from pc_npccc_i_frame: CAM1 at (-0.03, 0.18, 0.28),
        // angles (-7.1, 0, 0), framing NPC1 (+0.051, 0, 0) and PC1 (-0.099, 0, 0).
        let stage = Stage {
            marks: vec![
                mark(
                    "CAM1",
                    Kind::Camera,
                    [-0.03, 0.18, 0.28],
                    Some([-7.1, 0.0, 0.0]),
                    Some(40.0),
                ),
                mark(
                    "NPC1",
                    Kind::Actor,
                    [0.051, 0.0, 0.0],
                    Some([0.0, 180.0, 0.0]),
                    None,
                ),
                mark("PC1", Kind::Actor, [-0.099, 0.0, 0.0], None, None),
            ],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let ws = WorldStage {
            fqn: "stg.test".into(),
            origin: [0.0, 0.0, 0.0],
            rotation: Quat::IDENTITY,
            stage,
        };
        let npc = ws.actor_pose("NPC1").unwrap();
        let pc = ws.actor_pose("PC1").unwrap();
        assert!((npc.position[0] - 0.51).abs() < 1e-4);
        assert!((pc.position[0] - (-0.99)).abs() < 1e-4);
        // PC1 faces +X toward NPC1; NPC1 faces -X toward PC1.
        assert!(pc.facing[0] > 0.99);
        assert!(npc.facing[0] < -0.99);

        let cam = ws.camera_shot("CAM1").unwrap();
        assert!((cam.eye[1] - 1.8).abs() < 1e-4);
        assert!((cam.eye[2] - 2.8).abs() < 1e-4);
        let fwd = cam.rotation.rotate(-V3::Z);
        // Looks along -Z and slightly downward (-7.1 deg -> y ≈ -0.1236).
        assert!(fwd.z < -0.98, "{fwd:?}");
        assert!(
            (fwd.y - (-7.1f32).to_radians().sin()).abs() < 1e-3,
            "{fwd:?}"
        );
        // Zero roll: camera's local +X stays level in Y.
        let right = cam.rotation.rotate(V3::X);
        assert!(right.y.abs() < 1e-4, "{right:?}");
    }

    #[test]
    fn gesture_candidates_map_humanoid_and_protocol_droid_names() {
        assert_eq!(
            gesture_clip_candidates("_conversation._standing.hand.dl_2hand_10"),
            vec!["dl_2hand_10"]
        );
        assert!(
            gesture_clip_candidates("creature.ProtocolDroid.ConversationRightHandUp")
                .contains(&"dl_righthand_up".to_string())
        );
        assert!(
            gesture_clip_candidates("creature.ProtocolDroid.ConversationTwoHandStop")
                .contains(&"dl_2hand_stop".to_string())
        );
        assert!(
            gesture_clip_candidates("creature.ProtocolDroid.ConversationAgree")
                .contains(&"dl_agree".to_string())
        );
        assert!(
            gesture_clip_candidates("_conversation._standing.head.look_right")
                .contains(&"dl_look_right".to_string())
        );
        assert_eq!(
            gesture_clip_candidates("holocall.talk_loop")
                .first()
                .map(String::as_str),
            Some("as_holocom_talk_loop")
        );
        let meditate = gesture_clip_candidates("po_meditate");
        assert_eq!(
            &meditate[..4],
            [
                "po_meditate_idle",
                "po_meditate_loop",
                "po_meditate_idle_01",
                "po_meditate_loop_01",
            ]
        );
        assert_eq!(
            gesture_clip_candidates("2_conversation.postures.transitions.po_meditate_end"),
            vec!["po_meditate_end", "dl_po_meditate_end"]
        );
    }

    #[test]
    fn director_fires_timed_keyframes_fades_and_auto_cameras() {
        let stage = Stage {
            marks: vec![
                mark(
                    "CAM3",
                    Kind::Camera,
                    [-0.02, 0.19, 0.11],
                    Some([-4.5, 278.0, 0.0]),
                    Some(20.0),
                ),
                mark(
                    "NPC1",
                    Kind::Actor,
                    [0.1, 0.0, 0.0],
                    Some([0.0, 180.0, 0.0]),
                    None,
                ),
                mark(
                    "PC2",
                    Kind::Actor,
                    [-0.1, 0.0, 0.0],
                    Some([0.0, 0.0, 0.0]),
                    None,
                ),
            ],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut stages = HashMap::new();
        stages.insert(
            "stg.ship.intro".into(),
            WorldStage {
                fqn: "stg.ship.intro".into(),
                origin: [0.0, 13.5, -9.2],
                rotation: Quat::IDENTITY,
                stage,
            },
        );
        let cnv = Conversation {
            stage_groups: vec![StageGroup {
                id: 1,
                player: Some(StageMarkRef {
                    stage: "stg.ship.intro".into(),
                    mark: "PC2".into(),
                }),
                npcs: vec![(
                    10,
                    StageMarkRef {
                        stage: "stg.ship.intro".into(),
                        mark: "NPC1".into(),
                    },
                )],
                holocalls: vec![],
                postures: vec![],
            }],
            ..Default::default()
        };
        let node = Node {
            id: 142,
            speaker: Some(10),
            stage_group: Some(1),
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![
                    Keyframe {
                        time: 0.0,
                        actions: vec![
                            TimelineAction {
                                kind: "Set Camera".into(),
                                arg: "stg.ship.intro:CAM3".into(),
                                actor: ACTOR_SPEAKER,
                                params: String::new(),
                                flag: None,
                            },
                            TimelineAction {
                                kind: "Fade to Black".into(),
                                arg: "Instant".into(),
                                actor: ACTOR_PLAYER,
                                params: String::new(),
                                flag: None,
                            },
                        ],
                    },
                    Keyframe {
                        time: 1.5,
                        actions: vec![
                            TimelineAction {
                                kind: "Fade from Black".into(),
                                arg: "1.00".into(),
                                actor: ACTOR_PLAYER,
                                params: String::new(),
                                flag: None,
                            },
                            TimelineAction {
                                kind: "Play Animation".into(),
                                arg: "creature.ProtocolDroid.ConversationRightHandUp".into(),
                                actor: ACTOR_SPEAKER,
                                params: String::new(),
                                flag: None,
                            },
                        ],
                    },
                    Keyframe {
                        time: 3.0,
                        actions: vec![TimelineAction {
                            kind: "Set Camera".into(),
                            arg: "auto.OVER_THE_SHOULDER".into(),
                            actor: ACTOR_LISTENER,
                            params: String::new(),
                            flag: None,
                        }],
                    },
                    Keyframe {
                        time: 4.0,
                        actions: vec![],
                    },
                ],
            }],
            ..Default::default()
        };
        let mut dir = Director::new(
            stages,
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        leads(&mut dir, 10);
        let init = dir.enter_node(&cnv, &node, "jedi_knight", false);
        assert!(init.iter().any(|e| matches!(
            e,
            CutsceneEvent::PlaceActor {
                target: ActorTarget::Player,
                ..
            }
        )));
        assert!(
            init.iter()
                .any(|e| matches!(e, CutsceneEvent::Camera { .. }))
        );
        assert!((dir.fade.alpha - 1.0).abs() < 1e-4);
        assert!(!dir.node_finished());

        let mid = dir.advance(1.6);
        assert!(mid.iter().any(|e| matches!(
            e,
            CutsceneEvent::PlayGesture {
                target: ActorTarget::PrimaryNpc,
                ..
            }
        )));
        assert!(dir.fade.target == 0.0);

        let late = dir.advance(1.5);
        assert!(
            late.iter().any(
                |e| matches!(e, CutsceneEvent::Camera { label, .. } if label.contains("player"))
            )
        );
        assert!(!dir.node_finished());

        dir.advance(1.0);
        assert!(dir.node_finished());

        // Skipping a node early flushes pending Fade from Black keyframes so
        // the screen is never left stuck black.
        let mut dir2 = Director::new(
            HashMap::new(),
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        dir2.enter_node(&cnv, &node, "jedi_knight", false);
        assert!((dir2.fade.alpha - 1.0).abs() < 1e-4);
        let next = Node {
            id: 143,
            ..Default::default()
        };
        dir2.enter_node(&cnv, &next, "jedi_knight", false);
        assert!(
            dir2.fade.alpha < 1e-4,
            "skipping past Fade from Black must clear the screen"
        );
    }

    #[test]
    fn director_handles_camera_pans_look_at_posture_and_queued_gestures() {
        let stage = Stage {
            marks: vec![
                mark(
                    "CAM1",
                    Kind::Camera,
                    [0.0, 0.2, 0.0],
                    Some([0.0, 0.0, 0.0]),
                    Some(20.0),
                ),
                mark(
                    "CAM2",
                    Kind::Camera,
                    [1.0, 0.2, 0.0],
                    Some([0.0, 90.0, 0.0]),
                    Some(40.0),
                ),
            ],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut stages = HashMap::new();
        stages.insert(
            "stg.pan".into(),
            WorldStage {
                fqn: "stg.pan".into(),
                origin: [0.0; 3],
                rotation: Quat::IDENTITY,
                stage,
            },
        );
        let cnv = Conversation::default();
        let node = Node {
            id: 1,
            speaker: Some(10),
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![
                    Keyframe {
                        time: 0.0,
                        actions: vec![
                            TimelineAction {
                                kind: "Set Camera".into(),
                                arg: "stg.pan:CAM1".into(),
                                actor: ACTOR_SPEAKER,
                                params: String::new(),
                                flag: None,
                            },
                            TimelineAction {
                                kind: "Set Posture".into(),
                                arg: "_conversation._sitting.idle".into(),
                                actor: ACTOR_SPEAKER,
                                params: String::new(),
                                flag: None,
                            },
                            TimelineAction {
                                kind: "Queue Animation".into(),
                                arg: "creature.ProtocolDroid.ConversationAgree".into(),
                                actor: ACTOR_SPEAKER,
                                params: String::new(),
                                flag: None,
                            },
                            TimelineAction {
                                kind: "Set Look At".into(),
                                arg: "OFF".into(),
                                actor: ACTOR_PLAYER,
                                params: String::new(),
                                flag: None,
                            },
                        ],
                    },
                    Keyframe {
                        time: 0.5,
                        actions: vec![
                            TimelineAction {
                                kind: "Set Camera".into(),
                                arg: "stg.pan:CAM2".into(),
                                actor: ACTOR_SPEAKER,
                                params: "duration=2.0;".into(),
                                flag: None,
                            },
                            TimelineAction {
                                kind: "Set Look At".into(),
                                arg: "PLAYER".into(),
                                actor: ACTOR_SPEAKER,
                                params: String::new(),
                                flag: None,
                            },
                            TimelineAction {
                                kind: "Play Music".into(),
                                arg: "event.regalmoment_22".into(),
                                actor: ACTOR_PLAYER,
                                params: String::new(),
                                flag: None,
                            },
                        ],
                    },
                    Keyframe {
                        time: 3.0,
                        actions: vec![],
                    },
                ],
            }],
            ..Default::default()
        };
        let mut dir = Director::new(
            stages,
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        leads(&mut dir, 10);
        let init = dir.enter_node(&cnv, &node, "jedi_knight", false);
        assert!(init.iter().any(|e| matches!(
            e,
            CutsceneEvent::SetPosture {
                target: ActorTarget::PrimaryNpc,
                ..
            }
        )));
        assert!(init.iter().any(|e| matches!(
            e,
            CutsceneEvent::PlayGesture {
                target: ActorTarget::PrimaryNpc,
                queued: true,
                ..
            }
        )));
        assert!(init.iter().any(|e| matches!(
            e,
            CutsceneEvent::LookAt {
                target: ActorTarget::Player,
                look_at: LookAtTarget::Off,
            }
        )));
        assert!((dir.shot.unwrap().eye[0] - 0.0).abs() < 1e-4);

        // Trigger the 2.0 s pan to CAM2 (x = 10.0, fov = 40.0).
        let mid_events = dir.advance(0.5);
        assert!(mid_events.iter().any(|e| matches!(
            e,
            CutsceneEvent::LookAt {
                target: ActorTarget::PrimaryNpc,
                look_at: LookAtTarget::Actor(ActorTarget::Player),
            }
        )));
        assert!(mid_events.iter().any(|e| matches!(
            e,
            CutsceneEvent::PlayMusic { cue } if cue == "event.regalmoment_22"
        )));
        // Halfway through the pan (t = 1.0 of 2.0): smoothstep(0.5) == 0.5.
        dir.advance(1.0);
        let half = dir.shot.unwrap();
        assert!((half.eye[0] - 5.0).abs() < 1e-3, "got {}", half.eye[0]);
        assert!((half.fov_degrees - 30.0).abs() < 1e-3);

        // Skipping snaps the pan to CAM2 cleanly.
        dir.skip_to_end();
        let end = dir.shot.unwrap();
        assert!((end.eye[0] - 10.0).abs() < 1e-3);
        assert!((end.fov_degrees - 40.0).abs() < 1e-3);
    }

    /// `Equip Weapon` names the weapon to draw, or empties the hands, and
    /// `Hide Helmet` carries a flag the viewer applies to the actor.
    #[test]
    fn equip_weapon_and_hide_helmet_reach_the_viewer() {
        assert_eq!(equip_weapon_action("NONE"), Weapon::None);
        assert_eq!(equip_weapon_action("false"), Weapon::None);
        assert_eq!(equip_weapon_action(" "), Weapon::None);
        assert_eq!(
            equip_weapon_action("PRIMARY MELEE"),
            Weapon::Drawn(Some("PRIMARY MELEE".into()))
        );
        assert_eq!(
            equip_weapon_action("cbtType_lightsaber"),
            Weapon::Drawn(Some("cbtType_lightsaber".into()))
        );
        assert_eq!(equip_weapon_action("true"), Weapon::Drawn(None));

        let node = Node {
            id: 1,
            speaker: Some(10),
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![Keyframe {
                    time: 0.0,
                    actions: vec![
                        TimelineAction {
                            kind: "Equip Weapon".into(),
                            arg: "PRIMARY RANGED".into(),
                            actor: ACTOR_SPEAKER,
                            params: String::new(),
                            flag: None,
                        },
                        TimelineAction {
                            kind: "Hide Helmet".into(),
                            arg: "true".into(),
                            actor: ACTOR_PLAYER,
                            params: String::new(),
                            flag: None,
                        },
                    ],
                }],
            }],
            ..Default::default()
        };
        let mut dir = Director::new(
            HashMap::new(),
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        leads(&mut dir, 10);
        let events = dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::EquipWeapon {
                target: ActorTarget::PrimaryNpc,
                weapon: Weapon::Drawn(Some(name)),
            } if name == "PRIMARY RANGED"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::HideHelmet {
                target: ActorTarget::Player,
                hidden: true,
            }
        )));
    }

    /// `Normal` is the most common posture and has no clip, and `Snap To
    /// Posture` names the same kind of pose as `Set Posture`.
    #[test]
    fn normal_posture_asks_for_a_reset_and_snap_to_posture_reaches_the_viewer() {
        let node = Node {
            id: 1,
            speaker: Some(10),
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![Keyframe {
                    time: 0.0,
                    actions: vec![
                        TimelineAction {
                            kind: "Set Posture".into(),
                            arg: "Normal".into(),
                            actor: ACTOR_SPEAKER,
                            params: String::new(),
                            flag: None,
                        },
                        TimelineAction {
                            kind: "Snap To Posture".into(),
                            arg: "po_kneel".into(),
                            actor: ACTOR_PLAYER,
                            params: "blendTime=0.2;".into(),
                            flag: None,
                        },
                    ],
                }],
            }],
            ..Default::default()
        };
        let mut dir = Director::new(
            HashMap::new(),
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        leads(&mut dir, 10);
        let events = dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::SetPosture {
                target: ActorTarget::PrimaryNpc,
                posture: Posture::Normal,
                snap: false,
                ..
            }
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::SetPosture {
                target: ActorTarget::Player,
                posture: Posture::Clip(name),
                snap: true,
                ..
            } if name.as_str() == "po_kneel"
        )));
    }

    #[test]
    fn stage_group_postures_emit_snapped_set_posture_on_group_entry() {
        let stage = Stage {
            marks: vec![
                mark("NPC1", Kind::Actor, [0.0, 0.0, 2.0], None, None),
                mark("PC1", Kind::Actor, [0.0, 0.0, 0.0], None, None),
            ],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut stages = HashMap::new();
        stages.insert(
            "stg.satele".into(),
            WorldStage {
                fqn: "stg.satele".into(),
                origin: [0.0; 3],
                rotation: Quat::IDENTITY,
                stage,
            },
        );
        let cnv = Conversation {
            stage_groups: vec![
                fmt_swtor::cnv::StageGroup {
                    id: 1,
                    player: None,
                    npcs: vec![(
                        10,
                        fmt_swtor::cnv::StageMarkRef {
                            stage: "stg.satele".into(),
                            mark: "NPC1".into(),
                        },
                    )],
                    holocalls: vec![],
                    postures: vec![(10, "po_meditate".into())],
                },
                fmt_swtor::cnv::StageGroup {
                    id: 2,
                    player: None,
                    npcs: vec![(
                        10,
                        fmt_swtor::cnv::StageMarkRef {
                            stage: "stg.satele".into(),
                            mark: "NPC1".into(),
                        },
                    )],
                    holocalls: vec![],
                    postures: vec![(10, "Normal".into())],
                },
            ],
            ..Default::default()
        };
        let mut dir = Director::new(
            stages,
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        let n1 = Node {
            id: 1,
            speaker: Some(10),
            stage_group: Some(1),
            ..Default::default()
        };
        let e1 = dir.enter_node(&cnv, &n1, "jedi_knight", false);
        assert!(e1.iter().any(|e| matches!(
            e,
            CutsceneEvent::SetPosture {
                target: ActorTarget::PrimaryNpc,
                posture: Posture::Clip(name),
                snap: true,
                ..
            } if name.as_str() == "po_meditate"
        )));

        let n2 = Node {
            id: 2,
            speaker: Some(10),
            stage_group: Some(2),
            ..Default::default()
        };
        let e2 = dir.enter_node(&cnv, &n2, "jedi_knight", false);
        assert!(e2.iter().any(|e| matches!(
            e,
            CutsceneEvent::SetPosture {
                target: ActorTarget::PrimaryNpc,
                posture: Posture::Normal,
                snap: true,
                ..
            }
        )));
    }

    #[test]
    fn an_animation_action_reads_every_playback_parameter() {
        let action = |params: &str| fmt_swtor::cnv::TimelineAction {
            kind: "Play Animation".into(),
            arg: "_conversation._standing.body.dl_mourn_2".into(),
            actor: 0,
            params: params.into(),
            flag: None,
        };
        let p = Playback::of(&action(
            "start=3.75;end=100.00;speed=1.1000;blendTime=0.50;rotation=-15.00;playBackwards=true;freeze=true;",
        ));
        assert_eq!(p.start, 3.75);
        assert_eq!(p.end, Some(100.0));
        assert!((p.speed - 1.1).abs() < 1e-5);
        assert_eq!(p.blend, Some(0.5));
        assert_eq!(p.rotation, -15.0);
        assert!(p.backwards && p.freeze);
        // A zero blend means the usual blend, and no parameters mean the
        // clip plays once from its start at its own speed.
        assert_eq!(Playback::of(&action("blendTime=0.00;")).blend, None);
        assert_eq!(Playback::of(&action("")), Playback::default());
        let snap = Playback::of(&action(
            "overridePositionX=0.015;overridePositionZ=0.02;overrideRotationY=-2;",
        ));
        assert_eq!(snap.offset, [0.015, 0.02]);
        assert_eq!(snap.rotation, -2.0);
    }

    /// The install names its pans `Move Camera To Mark` and gives them a
    /// `cameramoveduration`, not a `duration`.
    #[test]
    fn move_camera_to_mark_pans_over_its_move_duration() {
        let stage = Stage {
            marks: vec![
                mark(
                    "CAM1",
                    Kind::Camera,
                    [0.0, 0.0, 0.0],
                    Some([0.0, 0.0, 0.0]),
                    Some(25.0),
                ),
                mark(
                    "CAM2",
                    Kind::Camera,
                    [1.0, 0.0, 0.0],
                    Some([0.0, 0.0, 0.0]),
                    Some(25.0),
                ),
            ],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut stages = HashMap::new();
        stages.insert(
            "stg.pan".into(),
            WorldStage {
                fqn: "stg.pan".into(),
                origin: [0.0; 3],
                rotation: Quat::IDENTITY,
                stage,
            },
        );
        let node = Node {
            id: 1,
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![
                    Keyframe {
                        time: 0.0,
                        actions: vec![TimelineAction {
                            kind: "Set Camera".into(),
                            arg: "stg.pan:CAM1".into(),
                            actor: ACTOR_SPEAKER,
                            params: String::new(),
                            flag: None,
                        }],
                    },
                    Keyframe {
                        time: 1.0,
                        actions: vec![TimelineAction {
                            kind: "Move Camera To Mark".into(),
                            arg: "stg.pan:CAM2".into(),
                            actor: ACTOR_PLAYER,
                            params: "cameramoveduration=2.0;".into(),
                            flag: None,
                        }],
                    },
                ],
            }],
            ..Default::default()
        };
        let mut dir = Director::new(
            stages,
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        let conversation = Conversation::default();
        dir.enter_node(&conversation, &node, "jedi_knight", false);
        assert!((dir.shot.unwrap().eye[0]).abs() < 1e-4, "the cut to CAM1");

        let start = dir.advance(1.0);
        assert!(
            start
                .iter()
                .any(|e| matches!(e, CutsceneEvent::Camera { .. })),
            "the pan starts at its keyframe"
        );
        dir.advance(1.0);
        let half = dir.shot.unwrap();
        assert!((half.eye[0] - 5.0).abs() < 1e-2, "got {}", half.eye[0]);
    }

    /// A node that sets one camera at each of the given times.
    fn filmed(id: i64, cameras: &[(f32, &str)]) -> Node {
        Node {
            id,
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: cameras
                    .iter()
                    .map(|(time, arg)| Keyframe {
                        time: *time,
                        actions: vec![TimelineAction {
                            kind: "Set Camera".into(),
                            arg: (*arg).into(),
                            actor: ACTOR_SPEAKER,
                            params: String::new(),
                            flag: None,
                        }],
                    })
                    .collect(),
            }],
            ..Default::default()
        }
    }

    /// Names the speaker `id` as the scene's main NPC.
    fn leads(dir: &mut Director, id: u64) {
        dir.primary_npc_fqn = Some("npc.a.lead".into());
        dir.speaker_names.insert(id, "npc.a.lead".into());
    }

    fn director_on(fqn: &str, stage: Stage) -> Director {
        let mut dir = Director::new(
            HashMap::from([(
                fqn.to_string(),
                WorldStage {
                    fqn: fqn.into(),
                    origin: [0.0; 3],
                    rotation: Quat::IDENTITY,
                    stage,
                },
            )]),
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        leads(&mut dir, 9);
        dir
    }

    #[test]
    fn a_stage_camera_brings_its_depth_of_field_over_its_own_time() {
        let camera = |name: &str, focus: f32, seconds: f32| {
            let mut m = mark(name, Kind::Camera, [0.0; 3], Some([0.0; 3]), Some(25.0));
            m.depth_of_field = Some(stg::DepthOfField {
                near: 0.1,
                far: 1.0,
                focus,
                blur: 0.5,
                seconds,
            });
            m
        };
        let stage = Stage {
            // The first camera is in focus at once, whatever time it has.
            marks: vec![camera("CAM1", 0.2, 3.0), camera("CAM2", 0.6, 2.0)],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut dir = director_on("stg.focus", stage);
        assert!(dir.focus.is_none(), "no camera, no depth of field");
        let node = filmed(1, &[(0.0, "stg.focus:CAM1"), (2.0, "stg.focus:CAM2")]);
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        let depth = |dir: &Director| dir.focus.expect("a focus").now().depth;
        assert_eq!(depth(&dir), 0.2);
        dir.advance(2.0);
        assert_eq!(depth(&dir), 0.2, "the change starts here");
        dir.advance(1.0);
        assert!((depth(&dir) - 0.4).abs() < 1e-5);
        dir.advance(1.0);
        assert_eq!(depth(&dir), 0.6);
    }

    /// How blurred the face of the NPC `director_on` stands at (0, 0, 2) is.
    /// Its height only matters through the camera's pitch.
    fn npc_face_blur(dir: &Director) -> f32 {
        let shot = dir.shot.expect("a shot");
        let face = V3::new(0.0, DEFAULT_HEAD_HEIGHT, 2.0) - V3::from_array(shot.eye);
        let away = face.dot(shot.rotation.rotate(-V3::Z)) - FACE_DEPTH;
        dir.focus.expect("a focus").now().amount(away / 10.0)
    }

    /// A stage with one camera focused far away and one with no depth of
    /// field fields, and the actors on their marks.
    fn far_stage(template: &str) -> Stage {
        let camera = |name: &str| mark(name, Kind::Camera, [0.0; 3], Some([0.0; 3]), Some(25.0));
        let mut far = camera("CAM1");
        far.depth_of_field = Some(stg::DepthOfField {
            near: 0.1,
            far: 1.0,
            focus: 5.0,
            blur: 0.9,
            seconds: 0.0,
        });
        Stage {
            marks: vec![
                far,
                camera("CAM2"),
                mark("PC1", Kind::Actor, [0.0; 3], None, None),
                mark("NPC1", Kind::Actor, [0.0, 0.0, 0.2], None, None),
            ],
            auto_cameras: vec![stg::AutoCamera {
                name: "AUTO1".into(),
                subject: "NPC1".into(),
                other: "PC1".into(),
                mirrored: false,
                template: template.into(),
            }],
            numbers: vec![],
        }
    }

    #[test]
    fn every_automatic_shot_has_its_subjects_face_in_focus() {
        // With the camera table's numbers for a close-up and an
        // over-the-shoulder shot, and with the shots that serve without it.
        let table = crate::camera_table::CameraTable {
            shots: HashMap::from([
                (
                    "CU".to_string(),
                    crate::camera_table::ShotRule {
                        fov: Some(23.5),
                        position: Some([0.025, -0.001, 0.1]),
                        target: Some([-0.006, 0.001, 0.0]),
                        ..Default::default()
                    },
                ),
                (
                    "OTS".to_string(),
                    crate::camera_table::ShotRule {
                        fov: Some(21.2),
                        position: Some([-0.058, -0.001, -0.15]),
                        target: Some([-0.032, 0.001, 0.0]),
                        ..Default::default()
                    },
                ),
            ]),
        };
        for table in [None, Some(table)] {
            for preset in [
                "auto.CLOSE_UP",
                "auto.EXTREME_CLOSE_UP",
                "auto.MEDIUM",
                "auto.MEDIUM_WIDE",
                "auto.OVER_THE_SHOULDER",
                "auto.TWO_SHOT",
                "auto.WIDE",
                "auto.SOMETHING_NEW",
            ] {
                for apart in [1.0, 2.0, 4.0, 7.0, 20.0] {
                    let mut dir = director_on("stg.none", Stage::default());
                    dir.camera_table = table.clone();
                    dir.player_pose.position[2] = 2.0 - apart;
                    let cut = act("Set Camera", preset, ACTOR_SPEAKER, "");
                    let node = one_node(1, Some(9), vec![cut]);
                    dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
                    let blur = npc_face_blur(&dir);
                    assert!(blur < 0.01, "{preset} at {apart} m: {blur}");
                    // The front and the back of the head stay clear as well.
                    let focus = dir.focus.expect("a focus").now();
                    for by in [-0.003, 0.02] {
                        let blur = focus.amount(focus.depth + by);
                        assert!(blur < 0.05, "{preset} at {apart} m, {by}: {blur}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_cut_from_a_far_stage_camera_to_a_close_shot_drops_the_far_focus() {
        let mut dir = director_on("stg.far", far_stage("cam.auto.close_up.close_up"));
        let node = one_node(
            1,
            Some(9),
            vec![act("Set Camera", "stg.far:CAM1", ACTOR_SPEAKER, "")],
        );
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        assert_eq!(dir.focus.expect("a focus").now().depth, 5.0);
        let node = one_node(
            2,
            Some(9),
            vec![act("Set Camera", "auto.CLOSE_UP", ACTOR_SPEAKER, "")],
        );
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        let focus = dir.focus.expect("a focus").now();
        assert!(focus.depth < 0.2, "got {}", focus.depth);
        assert_eq!((focus.near, focus.far, focus.blur), (0.2, 0.5, 0.8));
        assert!(npc_face_blur(&dir) < 0.01);
    }

    #[test]
    fn the_default_first_shot_has_a_focus() {
        let mut dir = director_on("stg.none", Stage::default());
        dir.enter_node(
            &Conversation::default(),
            &one_node(1, Some(9), vec![]),
            "jedi_knight",
            false,
        );
        assert!(dir.shot.is_some());
        let focus = dir.focus.expect("a focus").now();
        // The actors stand 2 metres apart.
        assert_eq!((focus.near, focus.far, focus.blur), (0.2, 7.5, 0.35));
        assert!(npc_face_blur(&dir) < 0.01);
    }

    #[test]
    fn a_stage_camera_without_depth_of_field_takes_the_flat_minimum() {
        let mut dir = director_on("stg.far", far_stage("cam.auto.close_up.close_up"));
        let node = filmed(1, &[(0.0, "stg.far:CAM1"), (1.0, "stg.far:CAM2")]);
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        dir.advance(1.0);
        let focus = dir.focus.expect("a focus").now();
        assert_eq!(focus, Focus::new(0.0, 0.0, 0.0, Focus::BLUR_MIN));
        for distance in [0.1, 1.0, 50.0] {
            assert_eq!(focus.amount(distance), Focus::BLUR_MIN);
        }
    }

    #[test]
    fn an_automatic_shot_uses_the_template_its_stage_names_for_the_marks() {
        let template = "cam.auto.9-9.over_the_shoulder";
        let mut dir = director_on("stg.far", far_stage(template));
        dir.active_stage = Some("stg.far".into());
        let ranges = |dir: &Director| {
            dir.auto_ranges("auto.OVER_THE_SHOULDER", dir.npc_pose, dir.player_pose)
        };
        // The template was not read, so the distance decides.
        assert_eq!(ranges(&dir), [0.2, 7.5, 0.35]);
        dir.auto_templates.insert(
            template.into(),
            stg::DepthOfField {
                near: 0.4,
                far: 3.0,
                focus: 9.0,
                blur: 0.6,
                seconds: 0.0,
            },
        );
        assert_eq!(ranges(&dir), [0.4, 3.0, 0.6]);
        // Off the marks, the entry is not about these two actors.
        dir.npc_pose.position = [0.0, 0.0, 4.0];
        assert_eq!(ranges(&dir), [0.3, 10.0, 0.5]);
    }

    /// The values built in are the ones the install's templates hold.
    #[test]
    fn the_built_in_template_values_match_the_install() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = PrototypeCatalog::new(&install);
        let same = |name: String, built_in: [f32; 3]| {
            let fields = catalog
                .find_fields_by_name(&install, &name, &stg::CAM_FOCUS_FIELDS)
                .expect(&name);
            let t = stg::depth_of_field(&fields).unwrap_or_default();
            for (held, ours) in [t.near, t.far, t.blur].into_iter().zip(built_in) {
                assert!((held - ours).abs() < 1e-3, "{name}: {held} and {ours}");
            }
        };
        same("cam.auto.close_up.close_up".into(), AUTO_CLOSE_UP);
        same("cam.auto.medium.medium".into(), AUTO_MEDIUM);
        for (metres, row) in AUTO_RANGES {
            let half = if metres.fract() > 0.0 { 5 } else { 0 };
            for (kind, built_in) in ["medium_wide", "over_the_shoulder", "two_shot"]
                .into_iter()
                .zip(row)
            {
                same(
                    format!("cam.auto.{}-{half}.{kind}", metres.trunc()),
                    built_in,
                );
            }
        }
    }

    #[test]
    fn a_camera_that_travels_to_an_automatic_shot_takes_the_focus_along() {
        let mut dir = director_on("stg.far", far_stage("cam.auto.close_up.close_up"));
        let node = one_node(
            1,
            Some(9),
            vec![act("Set Camera", "stg.far:CAM1", ACTOR_SPEAKER, "")],
        );
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        let node = one_node(
            2,
            Some(9),
            vec![act(
                "Set Camera",
                "auto.CLOSE_UP",
                ACTOR_SPEAKER,
                "move=True;cameramoveduration=2.0;",
            )],
        );
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        assert_eq!(dir.focus.expect("a focus").now().depth, 5.0);
        dir.advance(1.0);
        assert!(dir.focus.expect("a focus").now().depth < 3.0);
        // Skipping the line ends the move, and the face is in focus.
        dir.skip_to_end();
        assert!(npc_face_blur(&dir) < 0.01);
    }

    /// Two real stages: a conversation's cameras reach the director, and the
    /// character creator's cameras have their character in focus.
    #[test]
    fn real_stage_cameras_focus_on_their_actors() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        let catalog = PrototypeCatalog::new(&install);
        let intro =
            "stg.location.all.single_player.player_ships.ship_tour.republic.ship_droid_intro";
        let (_, stage) = catalog
            .stage(&install, intro)
            .expect("the ship droid's stage");
        let mut dir = director_on(intro, stage);
        let (close, far) = (format!("{intro}:CAM3"), format!("{intro}:CAM10"));
        let node = filmed(1, &[(0.0, close.as_str()), (1.0, far.as_str())]);
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        assert_eq!(
            dir.focus.expect("a focus").now(),
            Focus::new(0.5, 0.5, 0.11, 0.75)
        );
        dir.advance(1.0);
        assert_eq!(
            dir.focus.expect("a focus").now(),
            Focus::new(2.6, 5.0, 2.25, 0.5)
        );

        let (_, creator) = catalog
            .stage(&install, "stg.charselect.create_grey_backdrop_republic")
            .expect("the character creator's stage");
        let creator = director_on("stg.creator", creator);
        let creator = creator.stage("stg.creator").expect("the stage");
        let stand = creator.actor_pose("NPC3").expect("the character's mark");
        for camera in ["CAM1", "CAM2", "CAM3", "CAM4", "CAM5"] {
            let eye = creator.camera_shot(camera).expect(camera).eye;
            let (focus, _) = creator.camera_focus(camera).expect(camera);
            let level = (eye[0] - stand.position[0]).hypot(eye[2] - stand.position[2]) / 10.0;
            assert!(
                (focus.depth - level).abs() < 0.06,
                "{camera} focuses at {} with the character at {level}",
                focus.depth
            );
            // The character stays clear and the room behind them does not.
            assert!(focus.amount(level) < 0.1, "{camera}");
            assert!(focus.amount(2.0) >= focus.blur, "{camera}");
        }
    }

    #[test]
    fn camera_pan_respects_linear_easing_fov_and_overrides() {
        let stage = Stage {
            marks: vec![
                mark(
                    "CAM1",
                    Kind::Camera,
                    [0.0, 0.0, 0.0],
                    Some([0.0, 0.0, 0.0]),
                    Some(20.0),
                ),
                mark(
                    "CAM2",
                    Kind::Camera,
                    [1.0, 0.0, 0.0],
                    Some([0.0, 0.0, 0.0]),
                    Some(30.0),
                ),
            ],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut stages = HashMap::new();
        stages.insert(
            "stg.pan".into(),
            WorldStage {
                fqn: "stg.pan".into(),
                origin: [0.0; 3],
                rotation: Quat::IDENTITY,
                stage,
            },
        );
        let node = Node {
            id: 2,
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![
                    Keyframe {
                        time: 0.0,
                        actions: vec![TimelineAction {
                            kind: "Set Camera".into(),
                            arg: "stg.pan:CAM1".into(),
                            actor: ACTOR_SPEAKER,
                            params: String::new(),
                            flag: None,
                        }],
                    },
                    Keyframe {
                        time: 0.5,
                        actions: vec![TimelineAction {
                            kind: "Set Camera".into(),
                            arg: "stg.pan:CAM2".into(),
                            actor: ACTOR_SPEAKER,
                            params: "move=True;cameramoveduration=4.0;movetype=Linear;rotate=False;fovchange=True;camerafovduration=2.0;fovtype=Linear;overrideFOV=2.0;".into(),
                            flag: None,
                        }],
                    },
                ],
            }],
            ..Default::default()
        };
        let mut dir = Director::new(
            stages,
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        let conversation = Conversation::default();
        dir.enter_node(&conversation, &node, "jedi_knight", false);
        dir.advance(0.5);
        // After 1.0s of pan: linear move is 1/4 = 2.5m; linear fov is 1/2 from 20 -> 32 = 26.0 deg.
        dir.advance(1.0);
        let mid = dir.shot.unwrap();
        assert!((mid.eye[0] - 2.5).abs() < 1e-2, "got {}", mid.eye[0]);
        assert!(
            (mid.fov_degrees - 26.0).abs() < 1e-2,
            "got {}",
            mid.fov_degrees
        );
    }

    #[test]
    fn set_target_cc1_hide_flag_and_fade_in_out_work() {
        let node = Node {
            id: 3,
            speaker: Some(1),
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![Keyframe {
                    time: 0.0,
                    actions: vec![
                        TimelineAction {
                            kind: "Set Target".into(),
                            arg: "CC 1".into(),
                            actor: ACTOR_SPEAKER,
                            params: String::new(),
                            flag: None,
                        },
                        TimelineAction {
                            kind: "Hide Actor".into(),
                            arg: "true".into(),
                            actor: ACTOR_SPEAKER,
                            params: String::new(),
                            flag: None,
                        },
                        TimelineAction {
                            kind: "Fade to Black".into(),
                            arg: "IN".into(),
                            actor: 0,
                            params: "start=0.25;".into(),
                            flag: None,
                        },
                        TimelineAction {
                            kind: "Play Camera Shake".into(),
                            arg: "shake_light_50".into(),
                            actor: 0,
                            params: String::new(),
                            flag: None,
                        },
                        TimelineAction {
                            kind: "Change Hologram Mode".into(),
                            arg: "Force Ghost(Manual)".into(),
                            actor: ACTOR_SPEAKER,
                            params: "Red=0;Green=255;ForceGhostBlend=0.18;Transparency=0.60;\
                                     GaussianSigma=7.00;KernelSample=1.00;"
                                .into(),
                            flag: None,
                        },
                    ],
                }],
            }],
            ..Default::default()
        };
        let mut dir = Director::new(
            HashMap::new(),
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        leads(&mut dir, 1);
        let caller = ActorTarget::CastNpc("npc.test.caller".into());
        dir.set_hologram(&caller, true);
        let events = dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::LookAt {
                target: ActorTarget::PrimaryNpc,
                look_at: LookAtTarget::Actor(ActorTarget::Companion(1)),
            }
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::HideActor {
                target: ActorTarget::PrimaryNpc,
                hidden: true,
            }
        )));
        assert!(
            (dir.fade.alpha - 0.5).abs() < 1e-4,
            "got {}",
            dir.fade.alpha
        );
        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::CameraShake { preset, .. } if preset == "shake_light_50"
        )));
        // The action changes the look of those who are holograms, and the
        // actor it names stays as it is.
        let look = GhostLook {
            hue: [0.0, 1.0, 1.0],
            blend: 0.18,
            transparency: 0.6,
            blur: 7.0,
            samples: 1,
        };
        assert!(events.contains(&CutsceneEvent::HologramLook {
            ghost: Some(look),
            actors: vec![caller.clone()],
        }));
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, CutsceneEvent::HologramMode { .. }))
        );
        assert_eq!(dir.holograms, [caller]);
    }

    #[test]
    fn a_hologram_mode_without_a_ghost_brings_the_projector_look_back() {
        let look = |arg: &str| GhostLook::of(&act("Change Hologram Mode", arg, 0, "Red=0;"), None);
        assert_eq!(look("Force Ghost(Dark)").unwrap().transparency, 0.75);
        // Only the manual look reads the parameters.
        assert_eq!(look("Force Ghost(Light)").unwrap().hue[0], 0.3294);
        assert_eq!(look("Force Ghost(Manual)").unwrap().hue[0], 0.0);
        assert_eq!(look("Hologram"), None);
        assert_eq!(look(""), None);
        // This one takes up the look from before, or the light one.
        let again = act("Change Hologram Mode", "Force Ghost(Previous)", 0, "");
        let dark = look("Force Ghost(Dark)");
        assert_eq!(GhostLook::of(&again, dark), dark);
        assert_eq!(GhostLook::of(&again, None), look("Force Ghost(Light)"));
    }

    fn act(kind: &str, arg: &str, actor: i64, params: &str) -> TimelineAction {
        TimelineAction {
            kind: kind.into(),
            arg: arg.into(),
            actor,
            params: params.into(),
            flag: None,
        }
    }

    fn one_node(id: i64, speaker: Option<u64>, actions: Vec<TimelineAction>) -> Node {
        Node {
            id,
            speaker,
            line: Some(("str.cnv.test".into(), 1)),
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![Keyframe { time: 0.0, actions }],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_personal_holocall_projects_the_caller_small_on_the_players_holocom() {
        // `stg.location.all.holo.personal_holo`: PC1 at the origin facing
        // 90 degrees, NPC1 1.5 m up at a tenth of life size, CAM1 over the
        // player's shoulder at NPC1.
        let mut npc1 = mark(
            "NPC1",
            Kind::Actor,
            [0.011, 0.15, -0.0205],
            Some([0.0, -102.283, 0.0]),
            None,
        );
        npc1.actor_scale = Some(0.1);
        let mut pc1 = mark(
            "PC1",
            Kind::Actor,
            [-0.0018, 0.0, 0.0084],
            Some([0.0, 90.098, 0.0]),
            None,
        );
        pc1.actor_action = Some("holocall.talk_loop".into());
        // CAM1 frames the player over the caller's shoulder; CAM10 frames
        // the caller.
        let mut cam1 = mark(
            "CAM1",
            Kind::Camera,
            [-0.0455, 0.1596, -0.0737],
            Some([1.0, 214.251, 0.0]),
            Some(35.0),
        );
        cam1.frames = vec!["PC1".into(), "NPC1".into()];
        cam1.shot_type = Some("OVER_THE_SHOULDER".into());
        let mut cam10 = mark(
            "CAM10",
            Kind::Camera,
            [-0.0179, 0.1577, -0.037],
            Some([7.0, 232.0, 0.0]),
            Some(30.0),
        );
        cam10.frames = vec!["NPC1".into(), "CC1".into()];
        let stage = Stage {
            marks: vec![cam1, cam10, npc1, pc1],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut dir = Director::new(
            HashMap::new(),
            vec![],
            ActorPose {
                position: [5.0, 0.0, 7.0],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [5.0, 0.0, 9.0],
                facing: [0.0, 0.0, -1.0],
            },
            None,
        );
        let caller = ActorTarget::CastNpc("npc.tython.derrin_weller".into());
        dir.stage_personal_holocall("stg.location.all.holo.personal_holo", stage, caller.clone());
        // The conversation's own group and camera name another stage: a
        // personal call keeps its own.
        let cnv = Conversation {
            stage_groups: vec![StageGroup {
                id: 1,
                player: Some(StageMarkRef {
                    stage: "stg.elsewhere".into(),
                    mark: "PC1".into(),
                }),
                npcs: vec![],
                holocalls: vec![],
                postures: vec![],
            }],
            ..Default::default()
        };
        let node = Node {
            id: 3,
            speaker: Some(10),
            stage_group: Some(1),
            line: Some(("str.cnv.test".into(), 1)),
            timelines: vec![Timeline {
                logic: "and".into(),
                conditions: vec![],
                keyframes: vec![Keyframe {
                    time: 0.0,
                    actions: vec![TimelineAction {
                        kind: "Set Camera".into(),
                        arg: "stg.elsewhere:CAM3".into(),
                        actor: ACTOR_SPEAKER,
                        params: String::new(),
                        flag: None,
                    }],
                }],
            }],
            ..Default::default()
        };
        // A call opening on a silent node (the player's reply comes next on
        // the wheel) is filmed by the stage's shot of the player.
        let silent = Node {
            id: 2,
            speaker: Some(10),
            ..Default::default()
        };
        let opening = dir.clone().enter_node(&cnv, &silent, "jedi_knight", false);
        let opening_label = opening.iter().find_map(|e| match e {
            CutsceneEvent::Camera { label, .. } => Some(label.clone()),
            _ => None,
        });
        assert_eq!(
            opening_label.as_deref(),
            Some("stg.location.all.holo.personal_holo:CAM1")
        );
        let events = dir.enter_node(&cnv, &node, "jedi_knight", false);
        let placed = events.iter().find_map(|e| match e {
            CutsceneEvent::PlaceActor { target, pose } if *target == caller => Some(*pose),
            _ => None,
        });
        let pose = placed.expect("the caller stands on NPC1");
        assert!(
            (pose.position[1] - 1.5).abs() < 1e-3,
            "NPC1 is 1.5 m up: {pose:?}"
        );
        assert!(events.iter().any(|e| matches!(e,
            CutsceneEvent::HologramMode { target, enabled: true, .. } if *target == caller)));
        assert!(events.iter().any(|e| matches!(e,
            CutsceneEvent::ScaleActor { target, scale } if *target == caller && (*scale - 0.1).abs() < 1e-4)));
        assert!(events.iter().any(|e| matches!(e,
            CutsceneEvent::PlayGesture { target: ActorTarget::Player, action, .. } if action == "holocall.talk_loop")));
        let label = events.iter().rev().find_map(|e| match e {
            CutsceneEvent::Camera { label, .. } => Some(label.clone()),
            _ => None,
        });
        assert_eq!(
            label.as_deref(),
            Some("stg.location.all.holo.personal_holo:CAM10")
        );
        assert_eq!(
            personal_holo_stage("bfa"),
            "stg.location.all.holo.personal_holo_bfa"
        );
        assert_eq!(
            personal_holo_stage("bmn"),
            "stg.location.all.holo.personal_holo"
        );
    }

    #[test]
    fn a_cell_caller_takes_its_holocall_marks_tenth_size() {
        // `1_npc_bmn_holocall`: the listener holds a holocom on NPC1 and the
        // caller's `Cell (Personal Holocall)` hologram stands on NPC2, whose
        // stand-in is `bfa,0.1,...`.
        let mut npc2 = mark(
            "NPC2",
            Kind::Actor,
            [0.066, 0.152, -0.021],
            Some([0.0, 0.0, 0.0]),
            None,
        );
        npc2.actor_scale = Some(0.1);
        let npc1 = mark("NPC1", Kind::Actor, [0.1, 0.0, 0.0], Some([0.0; 3]), None);
        let stage = Stage {
            marks: vec![npc1, npc2],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let pose = ActorPose {
            position: [0.0; 3],
            facing: [0.0, 0.0, 1.0],
        };
        let name = "stg.location.all.single_player.holocall.1_npc_bmn_holocall";
        let mut stages = HashMap::new();
        stages.insert(
            name.to_string(),
            WorldStage::anchored_at(name.to_string(), stage, pose),
        );
        let mut dir = Director::new(stages, vec![], pose, pose, Some("npc.derrin_weller".into()));
        dir.group_npcs.insert(1, "npc.derrin_weller".into());
        dir.group_npcs.insert(2, "npc.benor_unaw".into());
        let at = |m: &str| StageMarkRef {
            stage: name.into(),
            mark: m.into(),
        };
        let cnv = Conversation {
            stage_groups: vec![StageGroup {
                id: 7,
                player: None,
                npcs: vec![(1, at("NPC1")), (2, at("NPC2"))],
                holocalls: vec![
                    (1, "Non-Holocom".into()),
                    (2, "Cell (Personal Holocall)".into()),
                ],
                postures: vec![],
            }],
            ..Default::default()
        };
        let node = Node {
            id: 3,
            stage_group: Some(7),
            ..Default::default()
        };
        let events = dir.enter_node(&cnv, &node, "jedi_knight", false);
        let caller = ActorTarget::CastNpc("npc.benor_unaw".into());
        let place = events.iter().position(
            |e| matches!(e, CutsceneEvent::PlaceActor { target, .. } if *target == caller),
        );
        let size = events.iter().position(|e| {
            matches!(e, CutsceneEvent::ScaleActor { target, scale }
                if *target == caller && (*scale - 0.1).abs() < 1e-4)
        });
        assert!(
            place.is_some() && size > place,
            "placed, then a tenth size: {events:?}"
        );
        assert!(
            !events.iter().any(|e| matches!(
                e,
                CutsceneEvent::ScaleActor {
                    target: ActorTarget::PrimaryNpc,
                    ..
                }
            )),
            "the one holding the holocom stays life size"
        );
        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::HologramMode {
                target: ActorTarget::PrimaryNpc,
                enabled: false,
                ..
            }
        )));
    }

    fn plain_director(primary: Option<&str>) -> Director {
        Director::new(
            HashMap::new(),
            vec![],
            ActorPose {
                position: [0.0; 3],
                facing: [0.0, 0.0, 1.0],
            },
            ActorPose {
                position: [0.0, 0.0, 2.0],
                facing: [0.0, 0.0, -1.0],
            },
            primary.map(str::to_string),
        )
    }

    #[test]
    fn a_second_npcs_line_goes_to_that_npc_not_the_conversations_own() {
        let mut dir = plain_director(Some("npc.location.tython.multi.master_yuon_par"));
        dir.speaker_names
            .insert(10, "npc.location.tython.multi.master_yuon_par".into());
        dir.speaker_names
            .insert(20, "npc.location.tython.multi.hunter_qyzen_fess".into());
        let gesture = |id, speaker| {
            one_node(
                id,
                Some(speaker),
                vec![act(
                    "Play Animation",
                    "_conversation.dl_talk_1",
                    ACTOR_SPEAKER,
                    "",
                )],
            )
        };
        let target_of = |events: &[CutsceneEvent]| {
            events.iter().find_map(|e| match e {
                CutsceneEvent::PlayGesture { target, .. } => Some(target.clone()),
                _ => None,
            })
        };
        let c = Conversation::default();
        let yuon = dir.enter_node(&c, &gesture(1, 10), "jedi_wizard", false);
        assert_eq!(target_of(&yuon), Some(ActorTarget::PrimaryNpc));
        let qyzen = dir.enter_node(&c, &gesture(2, 20), "jedi_wizard", false);
        assert_eq!(
            target_of(&qyzen),
            Some(ActorTarget::CastNpc(
                "npc.location.tython.multi.hunter_qyzen_fess".into()
            )),
            "the speaker slot is the node's own speaker"
        );
    }

    const ORGUS: &str = "npc.location.tython.class.jedi_knight.master_orgus_din";
    const SATELE: &str = "npc.location.tython.multi.satele_shan";
    const KIWIIKS: &str = "npc.location.tython.multi.master_kiwiiks";

    fn says(id: i64, speaker: Option<u64>, next: Vec<i64>) -> Node {
        Node {
            next,
            ..one_node(id, speaker, vec![])
        }
    }

    /// Orgus's conversation holds all his scenes. The Council's starts at a
    /// door, where he is not the one who leads.
    #[test]
    fn a_later_scene_of_a_conversation_is_led_by_its_own_speakers() {
        let records: HashMap<u64, String> =
            [(1, ORGUS.into()), (2, SATELE.into()), (3, KIWIIKS.into())].into();
        let c = Conversation {
            nodes: vec![
                says(10, Some(1), vec![]),
                says(20, None, vec![21]),
                says(21, Some(2), vec![22, 20]),
                says(22, Some(3), vec![23]),
                says(23, Some(2), vec![]),
            ],
            ..Default::default()
        };
        let speakers = scene_speakers(&c, Some(20), &records);
        assert_eq!(speakers, [SATELE, KIWIIKS]);
        assert_eq!(
            scene_speakers(&c, None, &records),
            [ORGUS, SATELE, KIWIIKS],
            "every speaker when the start is not known"
        );

        // The body that leads speaks its own lines only.
        let main = main_record(&["Satele_Shan"], &speakers, &[], |_| false);
        assert_eq!(main.as_deref(), Some(SATELE));
        let mut dir = plain_director(main.as_deref());
        dir.speaker_names = records;
        assert_eq!(dir.speaker_of(2), Some(ActorTarget::PrimaryNpc));
        for (id, who) in [(1, ORGUS), (3, KIWIIKS)] {
            assert_eq!(dir.speaker_of(id), Some(ActorTarget::CastNpc(who.into())));
        }
    }

    #[test]
    fn the_main_npc_is_found_by_the_name_of_its_body() {
        let speakers = [KIWIIKS.to_string(), SATELE.to_string()];
        let main =
            |names: &[&str], cast: &[String]| main_record(names, &speakers, cast, |r| r == KIWIIKS);
        // Its spawner's record says who it is when its name does not.
        assert_eq!(
            main(&["council_1", "spn.tython.satele_shan"], &[]).as_deref(),
            Some(SATELE)
        );
        // What the spawner stands there comes before what it is called.
        assert_eq!(
            main(&[SATELE, "master_kiwiiks"], &[]).as_deref(),
            Some(SATELE)
        );
        assert_eq!(
            main(&["satele_shan_council"], &[]).as_deref(),
            Some(SATELE),
            "a stage's own variant"
        );
        assert_eq!(
            main(&["Master_Orgus_Din"], &[ORGUS.into()]).as_deref(),
            Some(ORGUS),
            "one who is in the scene but says nothing"
        );
        assert_eq!(
            main(&["spawner_07"], &[]).as_deref(),
            Some(SATELE),
            "the first speaker with no body of their own"
        );
        assert_eq!(main(&[], &[]), None);
    }

    /// The Matriarch's building holds a Ranna for each part of the story.
    #[test]
    fn a_scene_takes_the_copy_in_sight() {
        let cast: HashSet<String> = ["rannataoven", "masterorgusdin"].map(String::from).into();
        let area = AreaCast::new([
            ("ranna_taoven", "spn.ranna_taoven", true, true),
            ("ranna_taoven_alt", "spn.ranna_taoven_alt", false, true),
            ("ranna_taoven_alt2", "spn.ranna_taoven_alt2", true, true),
            ("saylew", "enc.saylew", true, true),
            ("saylew", "spn.saylew", false, true),
        ]);
        // Two of one name: the record says which is out of sight.
        assert!(!area.away.contains("saylew"));
        assert_eq!(area.twins, HashSet::from(["enc.saylew".to_string()]));
        let find = |bodies: &[&'static str]| {
            area.body_of("npc.x.ranna_taoven", &cast, bodies.iter().map(|b| (*b, *b)))
        };
        // The exact name is a copy out of sight, whichever loaded first.
        let all = ["ranna_taoven", "ranna_taoven_alt2", "ranna_taoven_alt"];
        assert_eq!(find(&all), Some("ranna_taoven_alt"));
        // The one in sight is still loading: wait for her.
        assert_eq!(find(&["ranna_taoven", "ranna_taoven_alt2"]), None);
        // Nobody of the name is in sight: a hidden body plays the part.
        let gone = AreaCast::new([("master_orgus_din_kneel", "spn.kneel", true, true)]);
        assert_eq!(
            gone.body_of(
                "npc.x.master_orgus_din",
                &cast,
                [("master_orgus_din_kneel", 1)]
            ),
            Some(1)
        );
    }

    #[test]
    fn a_name_that_only_contains_another_is_not_that_character() {
        let cast = cast_names(&["npc.a.guard".to_string(), "npc.a.guard_captain".to_string()]);
        let of = |wanted: &str, bodies: &[&str]| {
            body_of(wanted, &cast, bodies.iter().map(|b| (*b, b.to_string())))
        };
        assert_eq!(of("npc.a.guard", &["Guard_Captain"]), None);
        assert_eq!(
            of(
                "npc.a.guard",
                &["guard_intro", "Guard_Captain", "npc.b.guard"]
            )
            .as_deref(),
            Some("npc.b.guard"),
            "the exact name wins over a variant met first"
        );
        assert_eq!(
            of("npc.a.guard", &["guard_captain", "guard_intro"]).as_deref(),
            Some("guard_intro")
        );
        assert_eq!(of("npc.a.", &["guard"]), None, "no name matches nobody");
    }

    #[test]
    fn companions_and_unnamed_speakers_do_not_speak_through_the_main_npc() {
        let kira = "npc.companion.jedi_knight.kira_carsen";
        let mut dir = plain_director(Some(SATELE));
        dir.set_companion_fqns([None, Some(kira.into()), None, None]);
        dir.speaker_names.insert(5, kira.into());
        let who = dir.speaker_of(5).unwrap();
        assert_eq!(who, ActorTarget::Companion(2));
        assert_eq!(dir.record_of(&who), Some(kira));
        assert_eq!(dir.record_of(&ActorTarget::PrimaryNpc), None);

        // Nothing says that the unnamed one is the main NPC.
        let unknown = Some(ActorTarget::CastNpc("unknown:9".into()));
        assert_eq!(dir.speaker_of(9), unknown);
        dir.speaker_names.insert(2, SATELE.into());
        assert_eq!(dir.speaker_of(9), unknown);
        let named = dir.log_name(&unknown.unwrap());
        assert!(named.contains("(id 9)"), "{named}");
        // An empty companion slot has no record, and the log says so.
        let empty = ActorTarget::Companion(3);
        assert_eq!(dir.record_of(&empty), None);
        assert!(dir.log_name(&empty).contains("slot 3"));
        assert_eq!(dir.log_name(&who), kira);
    }

    /// A director led by Satele whose conversation has these lines, each by
    /// the speaker given, and the names the install has for them.
    fn unnamed_scene(speakers: &[u64], names: &[(u64, &str)], cast: &[&str]) -> Director {
        let lines = speakers.iter().zip(1..);
        let c = Conversation {
            nodes: lines.map(|(s, id)| says(id, Some(*s), vec![])).collect(),
            cast: cast
                .iter()
                .zip(1..)
                .map(|(n, i)| (i, n.to_string()))
                .collect(),
            ..Default::default()
        };
        let mut dir = plain_director(Some(SATELE));
        dir.speaker_names = names.iter().map(|(id, n)| (*id, n.to_string())).collect();
        dir.name_the_unnamed(&c);
        dir
    }

    #[test]
    fn the_only_unnamed_speaker_is_the_main_npc() {
        // Alone, or beside someone else who has a name.
        for names in [vec![], vec![(3, KIWIIKS)]] {
            let mut dir = unnamed_scene(&[9, 3, 9][..1 + names.len() * 2], &names, &[]);
            assert_eq!(dir.speaker_of(9), Some(ActorTarget::PrimaryNpc));
            let node = says(1, Some(9), vec![]);
            dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
            assert_eq!(dir.resolve_target(ACTOR_SPEAKER), ActorTarget::PrimaryNpc);
            assert!(in_frame(&dir.shot.unwrap(), dir.npc_pose));
        }
        // With no main NPC there is nobody to say it.
        let c = Conversation {
            nodes: vec![says(1, Some(9), vec![])],
            ..Default::default()
        };
        assert_eq!(unnamed_lead(&c, &HashMap::new(), None), None);
    }

    #[test]
    fn two_unnamed_speakers_stay_unknown() {
        let dir = unnamed_scene(&[9, 8, 9], &[], &[]);
        for id in [8, 9] {
            let unknown = ActorTarget::CastNpc(format!("unknown:{id}"));
            assert_eq!(dir.speaker_of(id), Some(unknown));
        }
    }

    #[test]
    fn an_unnamed_speaker_beside_the_main_npcs_own_lines_stays_unknown() {
        let dir = unnamed_scene(&[2, 9], &[(2, SATELE)], &[]);
        assert_eq!(dir.speaker_of(2), Some(ActorTarget::PrimaryNpc));
        let unknown = ActorTarget::CastNpc("unknown:9".into());
        assert_eq!(dir.speaker_of(9), Some(unknown));
    }

    #[test]
    fn the_cast_list_names_a_speaker_the_install_has_no_record_of() {
        let lana = "npc.exp.season.01.ep_02_zakuul.lana_beniko";
        let id = 0xe000_b9ae_548d_d9bb;
        assert_eq!(record_id(lana), id);
        // She is herself, though she is the only one without a record.
        let dir = unnamed_scene(&[id, id], &[], &["npc.a.other", lana]);
        assert_eq!(dir.unnamed_lead, None);
        assert_eq!(dir.speaker_of(id), Some(ActorTarget::CastNpc(lana.into())));
        // The one speaker left without a name is then the main NPC.
        let dir = unnamed_scene(&[id, 9], &[], &[lana]);
        assert_eq!(dir.speaker_of(9), Some(ActorTarget::PrimaryNpc));
    }

    #[test]
    fn an_npc_speaking_to_the_main_npc_turns_to_them() {
        let mut dir = plain_director(Some(SATELE));
        dir.speaker_names = [(2, SATELE.into()), (3, KIWIIKS.into())].into();
        let mut node = says(1, Some(3), vec![]);
        node.listener = Some(2);
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        assert_eq!(dir.resolve_target(ACTOR_LISTENER), ActorTarget::PrimaryNpc);
        let mut node = says(4, Some(2), vec![]);
        node.listener = Some(2);
        dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
        assert_eq!(dir.resolve_target(ACTOR_LISTENER), ActorTarget::Player);
    }

    #[test]
    fn the_auto_shot_frames_the_npc_saying_the_line() {
        let mut dir = plain_director(Some("npc.a.primary"));
        dir.speaker_names.insert(20, "npc.a.second".into());
        dir.cast_poses.insert(
            "npc.a.second".into(),
            ActorPose {
                position: [5.0, 0.0, 5.0],
                facing: [0.0, 0.0, -1.0],
            },
        );
        let node = one_node(4, Some(20), vec![]);
        dir.enter_node(&Conversation::default(), &node, "jedi_wizard", false);
        let shot = dir.shot.expect("a line with no camera gets an auto shot");
        let (_, pair) = dir
            .auto_pair(&ActorTarget::PrimaryNpc, "auto.OVER_THE_SHOULDER")
            .unwrap();
        let primary = dir.auto_shot("OVER_THE_SHOULDER", &pair);
        assert_ne!(shot.eye, primary.eye, "the shot is of the second NPC");
    }

    /// Keeper's reveal in the Agent intro: `Set Mark poison_pit_interior:NPC2`
    /// re-seats him on the console he already stands on; the console's mark
    /// faces away from the agent, so the hologram keeps its own facing.
    #[test]
    fn a_hologram_re_seated_on_its_projector_keeps_its_facing() {
        let stage = Stage {
            marks: vec![
                // On the primary NPC's spot ([0, 0, 2] m), turned the other way.
                mark(
                    "PAD",
                    Kind::Actor,
                    [0.0, 0.0, 0.205],
                    Some([0.0, 270.0, 0.0]),
                    None,
                ),
                mark(
                    "FAR",
                    Kind::Actor,
                    [0.5, 0.0, 0.0],
                    Some([0.0, 270.0, 0.0]),
                    None,
                ),
            ],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut dir = plain_director(Some("npc.a.primary"));
        Arc::make_mut(&mut dir.stages).insert(
            "stg.pp".into(),
            WorldStage {
                fqn: "stg.pp".into(),
                origin: [0.0; 3],
                rotation: Quat::IDENTITY,
                stage,
            },
        );
        let facing_after = |dir: &mut Director, arg: &str| match dir.apply_action(&act(
            "Set Mark",
            arg,
            ACTOR_SPEAKER,
            "",
        )) {
            Some(CutsceneEvent::PlaceActor { pose, .. }) => pose.facing,
            other => panic!("expected a placement, got {other:?}"),
        };
        let mark_facing = dir
            .stage("stg.pp")
            .unwrap()
            .actor_pose("PAD")
            .unwrap()
            .facing;
        assert!(
            mark_facing[2] > 0.9,
            "the pad's mark faces +Z: {mark_facing:?}"
        );

        // Not a hologram: the mark's facing.
        let solid = facing_after(&mut dir, "stg.pp:PAD");
        assert!(solid[2] > 0.9);

        dir.npc_pose.facing = [0.0, 0.0, -1.0];
        dir.set_hologram(&ActorTarget::PrimaryNpc, true);
        let kept = facing_after(&mut dir, "stg.pp:PAD");
        assert!(
            kept[2] < -0.9,
            "re-seated hologram keeps facing -Z: {kept:?}"
        );

        // Moved elsewhere, it takes the mark's facing.
        let moved = facing_after(&mut dir, "stg.pp:FAR");
        assert!(moved[2] > 0.9);
    }

    #[test]
    fn css_lighting_reads_each_override_and_skips_one_turned_off() {
        let mut dir = plain_director(None);
        let a = act(
            "Set CSS Enabled",
            "true",
            0,
            "AmbientLightDirection=-15,60,True;AmbientLightColor=0.19,0.19,0.3,True;             KeyLightDirection=0,-90,True;KeyLightColor=0.3,0.3,0.4,False;             EnvironmentSchemeLightIntensity=0.5,True;",
        );
        assert_eq!(
            dir.apply_action(&a),
            Some(CutsceneEvent::Lighting(LightingChange::Css {
                enabled: true,
                key_direction: Some([0.0, -90.0]),
                key_color: None,
                ambient_direction: Some([-15.0, 60.0]),
                ambient_color: Some([0.19, 0.19, 0.3]),
                environment_intensity: Some(0.5),
            }))
        );
        let adjust = act(
            "Adjust Auto Lighting",
            "Custom",
            0,
            "xRotation=-30;yRotation=40;intensity=0.500;preferLightDirection=True;",
        );
        assert_eq!(
            dir.apply_action(&adjust),
            Some(CutsceneEvent::Lighting(LightingChange::AutoAdjust {
                horizontal_deg: -30.0,
                vertical_deg: 40.0,
                intensity: 0.5,
            }))
        );
        assert_eq!(
            dir.apply_action(&act("Set Global Cloth Simulation", "OFF", 0, "")),
            Some(CutsceneEvent::ClothSimulation { enabled: false })
        );
    }

    #[test]
    fn weapon_type_roles_play_the_carried_weapons_clip() {
        use swtor_world::clipset::Weapon;
        assert_eq!(
            weapon_role_clip("Kill (Normal)", Weapon::Saber).as_deref(),
            Some("cb_saber_kill_attack_right_1")
        );
        assert_eq!(
            weapon_role_clip("Walk Enter (Ready)", Weapon::Rifle).as_deref(),
            Some("mv_rifle_ready_walk_enter")
        );
        assert_eq!(
            weapon_role_clip("Run Enter (Ready)", Weapon::Staff).as_deref(),
            Some("mv_pole_saber_ready_run_enter")
        );
        assert_eq!(
            weapon_role_clip("Walk Enter (Threaten)", Weapon::Pistol).as_deref(),
            Some("mv_pistol_threaten_walk_enter")
        );
        assert_eq!(weapon_role_clip("Test", Weapon::Saber), None);
    }

    #[test]
    fn a_conversation_preloads_each_overlay_it_fades_to_once() {
        let mut dir = plain_director(None);
        let screen = |kind, swf: &str| crate::overlays::OverlayScreen {
            kind,
            swf: swf.into(),
            cinematic: true,
            priority: 0,
        };
        dir.overlays = crate::overlays::OverlayTable::from_screens([
            (
                "Valkorion_Cinematic".to_string(),
                screen(14, "valkorian_cinematic_weak"),
            ),
            (
                "Security_Cam_Cinematic".to_string(),
                screen(7, "securitycam"),
            ),
        ]);
        let cnv = Conversation {
            nodes: vec![
                one_node(
                    1,
                    None,
                    vec![act("Fade to Overlay", "3.00", 0, "Valkorion_Cinematic")],
                ),
                one_node(
                    2,
                    None,
                    vec![act(
                        "Fade from Overlay",
                        "Instant",
                        0,
                        "Valkorion_Cinematic;",
                    )],
                ),
                one_node(
                    3,
                    None,
                    vec![
                        act("Fade to Overlay", "1.50", 0, "Valkorion_Cinematic"),
                        act("Fade to Overlay", "1.00", 0, "Security_Cam_Cinematic;"),
                        act("Fade to Overlay", "1.00", 0, "No_Such_Screen"),
                    ],
                ),
            ],
            ..Default::default()
        };
        let kinds: Vec<i64> = dir.overlays_used(&cnv).iter().map(|o| o.kind).collect();
        assert_eq!(kinds, vec![14, 7]);
    }

    #[test]
    fn fade_to_overlay_names_its_screen_and_fade_time() {
        let mut dir = plain_director(None);
        let on = dir.apply_action(&act("Fade to Overlay", "3.00", 0, "Valkorion_Cinematic"));
        assert_eq!(
            on,
            Some(CutsceneEvent::Overlay {
                screen: "Valkorion_Cinematic".into(),
                overlay: None,
                on: true,
                seconds: 3.0,
            })
        );
        let off = dir.apply_action(&act(
            "Fade from Overlay",
            "Instant",
            0,
            "Valkorion_Cinematic;",
        ));
        assert!(matches!(
            off,
            Some(CutsceneEvent::Overlay { on: false, seconds, ref screen, .. })
                if seconds == 0.0 && screen == "Valkorion_Cinematic"
        ));
    }

    /// The Smuggler intro's node 173: an ignored `Fade to Black` and an
    /// ignored camera cut beside the one that plays. Neither fires, played
    /// through or skipped, so the screen never goes black.
    #[test]
    fn actions_the_game_ignores_never_play() {
        let ignored = |mut a: TimelineAction| {
            a.flag = Some(true);
            a
        };
        let mut node = one_node(
            173,
            None,
            vec![
                ignored(act("Set Camera", "auto.CLOSE_UP", ACTOR_SPEAKER, "")),
                ignored(act("Fade to Black", "Instant", ACTOR_PLAYER, "")),
                act("Set Camera", "auto.OVER_THE_SHOULDER", ACTOR_SPEAKER, ""),
            ],
        );
        node.timelines[0].keyframes.push(Keyframe {
            time: 2.0,
            actions: vec![ignored(act("Fade to Black", "Instant", ACTOR_PLAYER, ""))],
        });
        let mut dir = plain_director(None);
        let events = dir.enter_node(&Conversation::default(), &node, "smuggler", false);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, CutsceneEvent::Fade { .. }))
        );
        let cameras: Vec<&String> = events
            .iter()
            .filter_map(|e| match e {
                CutsceneEvent::Camera { label, .. } => Some(label),
                _ => None,
            })
            .collect();
        assert_eq!(cameras.len(), 1, "{cameras:?}");
        assert!(cameras[0].contains("OVER_THE_SHOULDER"), "{cameras:?}");
        assert_eq!(dir.node_duration, 2.0, "the track keeps its length");
        dir.skip_to_end();
        let next = one_node(170, None, vec![]);
        dir.enter_node(&Conversation::default(), &next, "smuggler", false);
        assert_eq!(dir.fade.alpha, 0.0);
    }

    #[test]
    fn a_fade_held_past_its_timeout_lifts_by_itself() {
        let mut dir = plain_director(None);
        dir.apply_action(&act("Override Fade Timeout", "3.00", 0, ""));
        dir.apply_action(&act("Fade to Black", "Instant", 0, ""));
        assert_eq!(dir.fade.alpha, 1.0);
        dir.fade.step(2.0);
        assert_eq!(dir.fade.alpha, 1.0, "still within the timeout");
        dir.fade.step(1.5);
        dir.fade.step(1.0);
        assert_eq!(dir.fade.alpha, 0.0, "lifted after the timeout");
    }

    #[test]
    fn continuous_cameras_keep_a_move_going_into_the_next_node() {
        let mut dir = plain_director(None);
        dir.apply_action(&act("Enable Continuous Cameras", "Enable", 0, ""));
        assert!(dir.continuous_cameras);
    }

    #[test]
    fn muted_actions_with_hyd_ignore_flag_are_skipped() {
        let mut dir = plain_director(None);
        let mut muted = act(
            "Play Animation",
            "vehicle.rep.repdropship.mv_fly_in_high_center",
            0,
            "",
        );
        muted.flag = Some(true);
        assert!(dir.apply_action(&muted).is_none());
    }

    #[test]
    fn companion_slot_resolution_prefers_active_then_unlocked_and_skips_excluded() {
        let mut roster = sim::companions::CompanionRoster::default();
        let c2n2 = 0x1001;
        let t7 = 0x2002;
        let kira = 0x3003;
        let doc = 0x4004;
        roster.grant(c2n2);
        roster.grant(t7);
        roster.grant(kira);
        roster.grant(doc);
        // Locked companion must not be placed.
        let locked = 0x5005;
        roster.set_unlocked(locked, false);

        let excluded: std::collections::HashSet<u64> = [c2n2].into_iter().collect();

        // No active companion: slots fill in roster order skipping excluded/locked.
        assert_eq!(resolve_companion_slot(0, &roster, &excluded), None);
        assert_eq!(resolve_companion_slot(1, &roster, &excluded), Some(t7));
        assert_eq!(resolve_companion_slot(2, &roster, &excluded), Some(kira));
        assert_eq!(resolve_companion_slot(3, &roster, &excluded), Some(doc));
        assert_eq!(resolve_companion_slot(4, &roster, &excluded), None);

        // Summoning Kira puts her in slot 1 and shifts T7 and Doc to 2 and 3.
        assert!(roster.summon(kira));
        assert_eq!(resolve_companion_slot(1, &roster, &excluded), Some(kira));
        assert_eq!(resolve_companion_slot(2, &roster, &excluded), Some(t7));
        assert_eq!(resolve_companion_slot(3, &roster, &excluded), Some(doc));
        assert_eq!(resolve_companion_slot(4, &roster, &excluded), None);

        // Summoning an excluded ship droid still keeps it out of CC 1..=4.
        assert!(roster.summon(c2n2));
        assert_eq!(resolve_companion_slot(1, &roster, &excluded), Some(t7));
    }

    #[test]
    fn exclude_from_cinematics_reads_companion_info_prototype_field() {
        use fmt_swtor::gom::fields::{Field, Fields, Value};
        let fields = Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: vec![Field {
                id: INFO_ROWS_FIELD,
                kind: 0,
                value: Value::Map(vec![
                    (
                        Value::Ref(101),
                        Value::Object(vec![Field {
                            id: EXCLUDE_FROM_CINEMATICS_FIELD,
                            kind: 0,
                            value: Value::Bool(true),
                        }]),
                    ),
                    (
                        Value::Ref(202),
                        Value::Object(vec![Field {
                            id: EXCLUDE_FROM_CINEMATICS_FIELD,
                            kind: 0,
                            value: Value::Bool(false),
                        }]),
                    ),
                    (Value::Ref(303), Value::Object(vec![])),
                ]),
            }],
        };
        let excluded = companion_cinematic_exclusions_from_fields(&fields);
        assert!(excluded.contains(&101));
        assert!(!excluded.contains(&202));
        assert!(!excluded.contains(&303));
    }

    #[test]
    fn stage_group_places_companion_marks_and_resolves_companion_speaker() {
        let stage = Stage {
            marks: vec![
                mark("PC1", Kind::Actor, [-0.1, 0.0, 0.0], None, None),
                mark(
                    "NPC1",
                    Kind::Actor,
                    [0.1, 0.0, 0.0],
                    Some([0.0, 180.0, 0.0]),
                    None,
                ),
                mark(
                    "CC1",
                    Kind::Actor,
                    [-0.15, 0.0, 0.1],
                    Some([0.0, 90.0, 0.0]),
                    None,
                ),
            ],
            auto_cameras: vec![],
            numbers: vec![],
        };
        let mut stages = HashMap::new();
        stages.insert(
            "stg.pc_npccc_i_frame".into(),
            WorldStage {
                fqn: "stg.pc_npccc_i_frame".into(),
                origin: [0.0, 0.0, 0.0],
                rotation: Quat::IDENTITY,
                stage,
            },
        );
        let mut dir = Director::new(
            stages,
            vec![],
            ActorPose {
                position: [0.0, 0.0, 0.0],
                facing: [1.0, 0.0, 0.0],
            },
            ActorPose {
                position: [1.0, 0.0, 0.0],
                facing: [-1.0, 0.0, 0.0],
            },
            Some("npc.quest.tython.master_yuon".into()),
        );
        let kira_id = 999_u64;
        dir.speaker_names
            .insert(kira_id, "npc.companion.jedi_knight.kira_carsen".into());
        dir.set_companion_fqns([
            Some("npc.companion.jedi_knight.kira_carsen".into()),
            None,
            None,
            None,
        ]);

        let conv = Conversation {
            stage_groups: vec![fmt_swtor::cnv::StageGroup {
                id: 7,
                player: Some(fmt_swtor::cnv::StageMarkRef {
                    stage: "stg.pc_npccc_i_frame".into(),
                    mark: "PC1".into(),
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut node = one_node(42, Some(kira_id), vec![]);
        node.stage_group = Some(7);
        let events = dir.enter_node(&conv, &node, "jedi_knight", false);

        assert!(events.iter().any(|e| matches!(
            e,
            CutsceneEvent::PlaceActor {
                target: ActorTarget::Companion(1),
                ..
            }
        )));
        assert_eq!(dir.named_target(kira_id), Some(ActorTarget::Companion(1)));
        assert!((dir.companion_poses[&1].position[0] - (-1.5)).abs() < 1e-4);
    }

    /// Whether `shot` has the head of someone who stands at `pose` in frame.
    fn in_frame(shot: &CameraShot, pose: ActorPose) -> bool {
        let head = V3::from_array(pose.position) + V3::Y * DEFAULT_HEAD_HEIGHT;
        let to_head = (head - V3::from_array(shot.eye)).normalized().unwrap();
        let ahead = shot.rotation.rotate(-V3::Z).dot(to_head);
        ahead > (shot.fov_degrees.to_radians() / 2.0).cos()
    }

    fn camera_labels(events: &[CutsceneEvent]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                CutsceneEvent::Camera { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_unknown_speaker_moves_and_films_no_one_else() {
        let mut dir = director_on("stg.none", Stage::default());
        let talk = |id, speaker| {
            one_node(
                id,
                speaker,
                vec![
                    act("Play Animation", "dl_talk_1", ACTOR_SPEAKER, ""),
                    act("Set Camera", "auto.CLOSE_UP", ACTOR_SPEAKER, ""),
                ],
            )
        };
        let c = Conversation::default();
        dir.enter_node(&c, &talk(1, Some(9)), "jedi_knight", false);
        let before = dir.shot.unwrap();
        assert!(in_frame(&before, dir.npc_pose));

        let events = dir.enter_node(&c, &talk(2, Some(77)), "jedi_knight", false);
        let unknown = ActorTarget::CastNpc("unknown:77".into());
        assert!(events.iter().any(|e| matches!(e,
            CutsceneEvent::PlayGesture { target, .. } if *target == unknown)));
        assert_eq!(camera_labels(&events), Vec::<String>::new());
        assert_eq!(dir.shot.unwrap().eye, before.eye, "the shot stays");
        let body = dir.area.scene_body(
            dir.record_of(&unknown).unwrap(),
            &dir.cast_names,
            false,
            [("lead", None, 1)],
            [("npc.a.lead", 2)],
        );
        assert_eq!(body, None, "nobody plays them");

        // With no shot to keep, the one who listens is filmed.
        let mut dir = director_on("stg.none", Stage::default());
        dir.enter_node(&c, &one_node(1, Some(77), vec![]), "jedi_knight", false);
        assert!(in_frame(&dir.shot.unwrap(), dir.player_pose));
    }

    #[test]
    fn a_speaker_without_a_mark_is_filmed_where_their_body_stands() {
        let mut dir = director_on("stg.none", Stage::default());
        dir.speaker_names.insert(20, "npc.a.guard".into());
        dir.speaker_names.insert(21, "npc.a.guard_captain".into());
        let at = |x| ActorPose {
            position: [x, 0.0, 3.0],
            facing: [0.0, 0.0, -1.0],
        };
        dir.standing.insert("npc.a.guard".into(), at(6.0));
        dir.standing.insert("npc.a.guard_captain".into(), at(-6.0));
        let cut = |id, speaker| {
            let close = act("Set Camera", "auto.CLOSE_UP", ACTOR_SPEAKER, "");
            one_node(id, Some(speaker), vec![close])
        };
        let c = Conversation::default();
        for (id, x) in [(20, 6.0), (21, -6.0)] {
            dir.enter_node(&c, &cut(id as i64, id), "jedi_knight", false);
            assert!(in_frame(&dir.shot.unwrap(), at(x)), "speaker {id}");
            assert!(!in_frame(&dir.shot.unwrap(), at(-x)), "speaker {id}");
        }
    }

    #[test]
    fn an_automatic_shot_is_as_high_as_its_own_subjects_head() {
        let mut dir = director_on("stg.none", Stage::default());
        dir.npc_head_height = Some(1.8);
        // The camera table's numbers for a close-up.
        dir.camera_table = Some(crate::camera_table::CameraTable {
            shots: HashMap::from([(
                "CU".to_string(),
                crate::camera_table::ShotRule {
                    fov: Some(23.5),
                    position: Some([0.025, -0.001, 0.1]),
                    target: Some([-0.006, 0.001, 0.0]),
                    ..Default::default()
                },
            )]),
        });
        let at = |x| ActorPose {
            position: [x, 0.0, 3.0],
            facing: [0.0, 0.0, -1.0],
        };
        for (id, name, head) in [
            (20, "npc.a.short", Some(1.2)),
            (21, "npc.a.tall", Some(2.3)),
            (22, "npc.a.unseen", None),
        ] {
            dir.speaker_names.insert(id, name.into());
            dir.standing.insert(name.into(), at(6.0));
            if let Some(head) = head {
                dir.cast_head_heights.insert(name.into(), head);
            }
        }
        let c = Conversation::default();
        let mut eye = |id: u64| {
            let close = act("Set Camera", "auto.CLOSE_UP", ACTOR_SPEAKER, "");
            let node = one_node(id as i64, Some(id), vec![close]);
            dir.enter_node(&c, &node, "jedi_knight", false);
            dir.shot.unwrap().eye[1]
        };
        let (short, tall, unseen) = (eye(20), eye(21), eye(22));
        // Nobody has measured the third one, who gets the main NPC's height.
        assert!(short < unseen && unseen < tall, "{short} {unseen} {tall}");
    }

    #[test]
    fn a_scene_body_is_never_a_hidden_twin_or_a_namesake() {
        let area = AreaCast::new([
            ("guard", "enc.guard", true, true),
            ("guard", "spn.guard", false, true),
            ("guard_captain", "spn.guard_captain", false, true),
        ]);
        let cast = cast_names(&["npc.a.guard".to_string(), "npc.a.guard_captain".to_string()]);
        let bodies = [
            ("guard", Some("enc.guard"), "hidden"),
            ("guard_captain", Some("spn.guard_captain"), "captain"),
            ("guard", Some("spn.guard"), "in sight"),
        ];
        let find = |who: &str, call| {
            let spawned = [("npc.a.guard", "projection")];
            area.scene_body(who, &cast, call, bodies, spawned)
        };
        assert_eq!(find("npc.a.guard", false), Some("in sight"));
        assert_eq!(find("npc.a.guard_captain", false), Some("captain"));
        assert_eq!(find("npc.a.guard", true), Some("projection"));
        assert_eq!(find("unknown:4", true), None);
    }

    /// A stage with the player on `PC1` and the main NPC on `NPC1`, two
    /// metres apart, that films the player and the NPC by itself.
    fn stage_for_two(cameras: bool) -> Stage {
        let auto = |subject: &str, other: &str, kind: &str| stg::AutoCamera {
            name: "AUTO1".into(),
            subject: subject.into(),
            other: other.into(),
            mirrored: false,
            template: format!("cam.auto.{kind}.{kind}"),
        };
        Stage {
            marks: vec![
                mark("PC1", Kind::Actor, [0.0; 3], Some([0.0, 270.0, 0.0]), None),
                mark(
                    "NPC1",
                    Kind::Actor,
                    [0.0, 0.0, 0.2],
                    Some([0.0, 90.0, 0.0]),
                    None,
                ),
            ],
            auto_cameras: if cameras {
                vec![
                    auto("NPC1", "PC1", "close_up"),
                    auto("PC1", "NPC1", "close_up"),
                ]
            } else {
                vec![]
            },
            numbers: vec![],
        }
    }

    #[test]
    fn a_reaction_shot_is_of_the_one_who_listens() {
        let reaction = |id, speaker| {
            let shot = act("Set Camera", "reaction.CLOSE_UP", ACTOR_SPEAKER, "");
            one_node(id, speaker, vec![shot])
        };
        let c = Conversation::default();
        let mut dir = director_on("stg.two", stage_for_two(true));
        dir.active_stage = Some("stg.two".into());
        let events = dir.enter_node(&c, &reaction(1, None), "jedi_knight", false);
        assert_eq!(camera_labels(&events), ["reaction.CLOSE_UP (npc)"]);
        assert!(in_frame(&dir.shot.unwrap(), dir.npc_pose));
        let events = dir.enter_node(&c, &reaction(2, Some(9)), "jedi_knight", false);
        assert_eq!(camera_labels(&events), ["reaction.CLOSE_UP (player)"]);
        assert!(in_frame(&dir.shot.unwrap(), dir.player_pose));

        // The camera table does not turn the two around, so a stage without
        // a fitting camera shows the one speaking.
        let mut dir = director_on("stg.two", stage_for_two(false));
        dir.active_stage = Some("stg.two".into());
        dir.enter_node(&c, &reaction(1, None), "jedi_knight", false);
        assert!(in_frame(&dir.shot.unwrap(), dir.player_pose));
    }

    #[test]
    fn a_position_override_steps_along_the_stages_own_axes() {
        let shot_with = |params: &str| {
            let mut dir = director_on("stg.far", far_stage("cam.auto.close_up.close_up"));
            // The stage is turned a quarter to the left, so its X is the
            // world's -Z.
            let stages = Arc::make_mut(&mut dir.stages);
            let stage = stages.get_mut("stg.far").unwrap();
            stage.rotation = Quat::from_axis_degrees(V3::Y, 90.0);
            let cut = act("Set Camera", "stg.far:CAM1", ACTOR_SPEAKER, params);
            let node = one_node(1, Some(9), vec![cut]);
            dir.enter_node(&Conversation::default(), &node, "jedi_knight", false);
            dir.shot.unwrap()
        };
        let plain = shot_with("");
        let moved = shot_with("overridePositionX=0.1;overridePositionY=-0.02;");
        let step: Vec<f32> = (0..3).map(|i| moved.eye[i] - plain.eye[i]).collect();
        for (got, want) in step.iter().zip([0.0, -0.2, -1.0]) {
            assert!((got - want).abs() < 1e-3, "{step:?}");
        }
        assert_eq!(moved.fov_degrees, plain.fov_degrees);
    }

    fn live_director(name: &str, lead: &str) -> Option<(Conversation, Director)> {
        let install = tor_vfs::Install::open(&tor_vfs::Install::find()?).ok()?;
        let catalog = PrototypeCatalog::new(&install);
        let (_, c) = catalog.find_conversation(&install, name).expect(name);
        let ground = plain_director(None);
        let dir = Director::load(
            &catalog,
            &install,
            &c,
            &[],
            ground.player_pose,
            ground.npc_pose,
            Some(lead.to_string()),
        );
        Some((c, dir))
    }

    /// The first scenes of the Esseles: the effects they turn on and off, and
    /// the shot of the ship from outside.
    #[test]
    fn live_esseles_scenes_change_their_effect_pieces_and_film_the_ship() {
        let talk = |who: &str| {
            let name = format!("cnv.location.republic_transition.world_arc.republic.{who}");
            live_director(&name, "npc.none")
        };
        let Some((c, mut dir)) = talk("ambassador_asara_disguise") else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let class = "jedi_knight";
        // One change as the last part of the record, the piece and whether it
        // is shown.
        let told = |events: &[CutsceneEvent]| {
            let mut told: Vec<(String, usize, bool)> = piece_changes(events)
                .into_iter()
                .map(|(r, p, s)| (r.rsplit('.').next().unwrap().to_string(), p, s))
                .collect();
            told.sort();
            told.dedup();
            told
        };
        let node = c.nodes.iter().find(|n| n.id == 253).unwrap();
        let events = dir.enter_node(&c, node, class, false);
        let told_now = told(&events);
        for (record, piece, shown) in [
            ("ship_background_battle_off", 1, true),
            ("vfx_damaged_hallway", 1, true),
            ("vfx_damaged_hallway", 5, true),
            ("vfx_damaged_hallway", 6, true),
            ("rep_speaker_on", 2, false),
        ] {
            let change = (record.to_string(), piece, shown);
            assert!(told_now.contains(&change), "{change:?} in {told_now:?}");
        }

        // The battle's sound ends late in this node, also when it is skipped.
        let battle_off = [("ship_background_battle_off".to_string(), 1, false)];
        let (c, mut dir) = talk("first_officer_haken").unwrap();
        let node = c.nodes.iter().find(|n| n.id == 377).unwrap();
        let events = dir.enter_node(&c, node, class, false);
        assert!(!told(&events).contains(&battle_off[0]));
        assert!(told(&dir.piece_changes_left()).contains(&battle_off[0]));
        let events = dir.advance(7.5);
        assert!(told(&events).contains(&battle_off[0]));

        // The game leaves out the effect aimed at `fx_target_hyperspace`.
        let (c, mut dir) = talk("transport_droid").unwrap();
        for id in [5, 7] {
            let node = c.nodes.iter().find(|n| n.id == id).unwrap();
            let mut events = dir.enter_node(&c, node, class, false);
            events.extend(dir.advance(20.0));
            let aimed: Vec<_> = events
                .iter()
                .filter_map(|event| match event {
                    CutsceneEvent::Effect { target, fx, .. } => Some((target, fx)),
                    _ => None,
                })
                .collect();
            assert!(!aimed.is_empty());
            for (target, fx) in aimed {
                assert!(
                    !matches!(target, ActorTarget::CastNpc(n) if n == "fx_target_hyperspace"),
                    "{fx}"
                );
            }
        }

        // The shot from outside stands on the stage that the area places
        // there, and not at the ambassador in the lounge.
        let install = tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap();
        let catalog = PrototypeCatalog::new(&install);
        let name = "cnv.location.republic_transition.world_arc.republic.ambassador_asara_disguise";
        let (_, c) = catalog.find_conversation(&install, name).unwrap();
        let stages = area_stages(&install, "4611686033507370314").unwrap();
        let lounge = ActorPose {
            position: [-84.6, -49.9, 120.5],
            facing: [0.0, 0.0, 1.0],
        };
        let mut dir = Director::load(&catalog, &install, &c, &stages, lounge, lounge, None);
        let node = c.nodes.iter().find(|n| n.id == 249).unwrap();
        let near = |got: [f32; 3], want: [f32; 3]| {
            for (a, b) in got.iter().zip(want) {
                assert!((a - b).abs() < 0.1, "{got:?}, not {want:?}");
            }
        };
        let events = dir.enter_node(&c, node, class, false);
        let first = events.iter().find_map(|event| match event {
            CutsceneEvent::Camera { shot, .. } => Some(shot.eye),
            _ => None,
        });
        near(first.unwrap(), [-222.86, -325.63, 41.32]);
        assert!(events.iter().any(|event| matches!(
            event,
            CutsceneEvent::Effect { target: ActorTarget::CastNpc(on), stop: false, .. }
                if on.ends_with("cinematic_utility_03")
        )));
        // The camera goes to its last mark 2.9 s into the shot.
        dir.advance(3.0);
        dir.advance(2.0);
        near(dir.shot.unwrap().eye, [-224.80, -326.63, 41.20]);
    }

    /// The install has no record of anyone in this Oricon conversation. Its
    /// cast list names all eight speakers.
    #[test]
    fn live_oricon_speakers_are_named_by_the_cast_list() {
        let lead = "npc.qtr.oricon.story.republic.sergeant_trila";
        let name = "cnv.qtr.oricon.republic.sergeant_trila";
        let Some((c, dir)) = live_director(name, lead) else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let ids: HashSet<u64> = c.nodes.iter().filter_map(|n| n.speaker).collect();
        assert_eq!(ids.len(), 8);
        for id in &ids {
            let who = dir.speaker_of(*id).unwrap();
            let is_lead = *id == record_id(lead);
            assert_eq!(who == ActorTarget::PrimaryNpc, is_lead, "{who:?}");
            assert!(
                dir.record_of(&who)
                    .is_none_or(|r| r.starts_with("npc.qtr."))
            );
        }
        assert!(ids.contains(&record_id(lead)));
    }

    /// The three council scenes of the Jedi Knight's story, which doors
    /// start. Each line's face, gestures, camera and subtitle must be of the
    /// one who says it.
    #[test]
    fn live_council_lines_go_to_their_own_speakers() {
        let name = "cnv.location.tython.class.jedi_knight_new.master_orgus_din";
        let multi = "npc.location.tython.class.jedi_knight.multi_new";
        for start in [564, 745, 738] {
            // The one who leads is the first to speak from here, as the
            // viewer picks them when a door starts the scene.
            let Some((c, named)) = live_director(name, "npc.none") else {
                eprintln!("skipping: no SWTOR install found");
                return;
            };
            let speakers = scene_speakers(&c, Some(start), &named.speaker_names);
            let lead = main_record(&[&speakers[0]], &speakers, &[], |_| false).unwrap();
            let (c, mut dir) = live_director(name, &lead).unwrap();
            let t7 = "npc.companion.jedi_knight.t7".to_string();
            dir.set_companion_fqns([Some(t7), None, None, None]);

            // The area holds every one of them, and a hidden copy of each.
            let records: Vec<String> = dir.speaker_names.values().cloned().collect();
            let names: Vec<(String, String)> = records
                .iter()
                .map(|r| (r.rsplit('.').next().unwrap().to_string(), r.clone()))
                .collect();
            let hidden: Vec<String> = records.iter().map(|r| format!("hidden.{r}")).collect();
            dir.area = Arc::new(AreaCast::new(
                names
                    .iter()
                    .zip(&hidden)
                    .map(|((name, _), hidden)| (name.as_str(), hidden.as_str(), true, true))
                    .chain(
                        names
                            .iter()
                            .map(|(n, r)| (n.as_str(), r.as_str(), false, true)),
                    ),
            ));
            for (i, record) in records.iter().enumerate() {
                let pose = ActorPose {
                    position: [4.0 * i as f32 + 4.0, 0.0, 4.0],
                    facing: [0.0, 0.0, -1.0],
                };
                dir.standing.insert(record.clone(), pose);
            }

            let mut seen = HashSet::new();
            let mut queue = std::collections::VecDeque::from([start]);
            let mut said: std::collections::BTreeMap<String, usize> = Default::default();
            while let Some(id) = queue.pop_front() {
                let Some(node) = c.resolve(id).filter(|n| seen.insert(n.id)) else {
                    continue;
                };
                queue.extend(node.next.iter().copied());
                dir.enter_node(&c, node, "jedi_knight", false);
                let Some(speaker) = node.speaker.filter(|_| node.line.is_some()) else {
                    continue;
                };
                let record = dir.speaker_names.get(&speaker).cloned();
                let record = record.unwrap_or_else(|| panic!("node {}: no name", node.id));
                let who = dir.speaker_of(speaker).unwrap();
                let short = |r: &str| actor_name(r);
                // Only the one who leads speaks as the main NPC.
                assert_eq!(
                    who == ActorTarget::PrimaryNpc,
                    short(&record) == short(&lead),
                    "node {}",
                    node.id
                );
                // Gestures and effects take the same actor.
                assert_eq!(dir.resolve_target(ACTOR_SPEAKER), who, "node {}", node.id);
                // The camera films the same actor.
                let (of, _) = dir.auto_pair(&who, "auto.CLOSE_UP").expect("a place");
                assert_eq!(of, who, "node {}", node.id);
                // The log names who the subtitle does.
                assert_eq!(short(&dir.log_name(&who)), short(&record));
                // The face and the gestures find that one's own body.
                if let Some(wanted) = dir.record_of(&who) {
                    let bodies = names
                        .iter()
                        .zip(&hidden)
                        .map(|((name, _), hidden)| (name.as_str(), Some(hidden.as_str()), "hidden"))
                        .chain(
                            names
                                .iter()
                                .map(|(n, r)| (n.as_str(), Some(r.as_str()), n.as_str())),
                        );
                    let body = dir
                        .area
                        .scene_body(wanted, &dir.cast_names, false, bodies, []);
                    assert_eq!(body.map(short), Some(short(&record)), "node {}", node.id);
                }
                *said.entry(short(&record)).or_default() += 1;
            }
            println!("scene {start}, led by {lead}: {said:?}");
            assert!(lead.starts_with(multi), "{lead}");
            assert!(said.len() >= 3, "{start} has several speakers: {said:?}");
        }
    }

    /// Lines of Overseer Harkun's trials on which the player speaks and the
    /// game shows who listens.
    #[test]
    fn live_harkun_reaction_shots_show_who_listens() {
        let name = "cnv.location.korriban.class.sith_sorcerer.overseer_harkun";
        let harkun = "npc.location.korriban.class.sith_sorcerer.multi.overseer_harkun";
        let Some((c, dir)) = live_director(name, harkun) else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        for id in [496, 498, 675] {
            let node = c.resolve(id).expect("the line");
            assert_eq!(node.speaker, None, "the player says {id}");
            let mut reactions = 0;
            for female in [false, true] {
                let mut dir = dir.clone();
                let mut events = dir.enter_node(&c, node, "sith_sorcerer", female);
                loop {
                    for event in events.drain(..) {
                        let CutsceneEvent::Camera { shot, label } = event else {
                            continue;
                        };
                        let [player, listener] =
                            [dir.player_pose, dir.npc_pose].map(|p| in_frame(&shot, p));
                        println!(
                            "{id} (female {female}) at {:.2} s: {label}, player in frame \
                             {player}, listener in frame {listener}",
                            dir.node_time
                        );
                        if label.starts_with(REACTION_SHOT) {
                            reactions += 1;
                            assert!(label.ends_with("(npc)"), "{id}: {label}");
                            assert!(listener, "{id}: {label}");
                        }
                    }
                    if dir.node_duration <= 0.0 || dir.node_finished() {
                        break;
                    }
                    events = dir.advance(0.1);
                }
            }
            assert!(reactions > 0, "{id} has a reaction shot");
        }
    }
}
