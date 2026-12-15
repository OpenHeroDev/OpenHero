//! Combat visual effect resolution from `_FxSpec` XML and `.prt` files.
//!
//! Resolves `/resources/art/fx/fxspec/<name>.fxspec` into billboard emitters,
//! 3D `.gr2` effect models, ground projectors, temporary point lights, and
//! lightning arcs, resolving internal `_fxAttachTo` chains and `_fxList`
//! group timeouts without guessing.

use std::collections::HashMap;

use fmt_swtor::fxlightning as fxspec_lightning;
use fmt_swtor::fxspec::{self, Curve, FxSpec, FxSpecXml, Interp, Keyframe, Range};

/// Billboard orientation mode from `.OrientationAxis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrientationAxis {
    #[default]
    Xyz,
    Y,
    X,
    Z,
    None,
}
/// An object a node names: the effect's caster, its target, another node
/// of the effect, or nothing.
///
/// The client compares these names by an exact-case hash, so `CASTER` and
/// `TARGET` are the only spellings that mean the caster and the target.
/// Empty, `DEFAULT`, `NOTHING` and `NOTARGET` name nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NodeRef {
    #[default]
    None,
    Caster,
    Target,
    Node(String),
}

impl NodeRef {
    /// Reads a name as the client does.
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "" | "DEFAULT" | "NOTHING" | "NOTARGET" => NodeRef::None,
            "CASTER" => NodeRef::Caster,
            "TARGET" => NodeRef::Target,
            other => NodeRef::Node(other.to_string()),
        }
    }

    /// The node name, when this names a node.
    pub fn node(&self) -> Option<&str> {
        match self {
            NodeRef::Node(n) => Some(n),
            _ => None,
        }
    }
}

/// An emitter's mover: it flies a free emitter toward a destination.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NodeMover {
    /// Metres per second.
    pub speed: f32,
    pub target: NodeRef,
    /// The destination bone list, in the order the client tries them.
    pub target_bones: Vec<String>,
    /// Metres, in the destination bone's own space.
    pub offset: [f32; 3],
    /// Turn the node's +Z toward the destination.
    pub facing: bool,
}

/// Where a node sits, converted to metres but otherwise exactly as the
/// effect file states it. `docs/FX-PLACEMENT-SPEC.md` describes how the
/// client uses each field.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub attach: NodeRef,
    /// The attach bone list, in the order the client tries them.
    pub attach_bones: Vec<String>,
    /// Metres, in the bone's (or parent's) own space.
    pub attach_position: [f32; 3],
    /// Degrees: x pitch, y yaw, z roll.
    pub attach_rotation: [f32; 3],
    pub start: NodeRef,
    pub start_bones: Vec<String>,
    /// Metres, in world space.
    pub start_offset: [f32; 3],
    /// `_fxRotation`, degrees. A free emitter starts with it.
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub use_group_scale: bool,
    /// The emitter's `_fxExpiredPosition` (metres) when
    /// `_fxUseExpiredPosition` is set.
    pub expired_position: Option<[f32; 3]>,
    /// Emitters only.
    pub mover: Option<NodeMover>,
    /// Lightning only: the bolt's far end.
    pub bolt_end: NodeRef,
}

impl Default for Placement {
    fn default() -> Self {
        Placement {
            attach: NodeRef::None,
            attach_bones: Vec::new(),
            attach_position: [0.0; 3],
            attach_rotation: [0.0; 3],
            start: NodeRef::None,
            start_bones: Vec::new(),
            start_offset: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
            use_group_scale: false,
            expired_position: None,
            mover: None,
            bolt_end: NodeRef::None,
        }
    }
}

/// Splits a bone list as the client does: by commas, keeping the order.
pub fn bone_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_string)
        .collect()
}

impl Placement {
    /// The placement of a scene node. `emitter` turns on the mover fields,
    /// which only the client's emitter class has.
    pub fn from_node(p: &fxspec::NodePlacement, emitter: bool) -> Self {
        let m = |v: [f32; 3]| mul_scale3(v, FX_TO_METRES);
        let target = NodeRef::parse(&p.target_name);
        // The client builds an emitter's mover when it has a speed and a
        // target. A facing emitter with a target but no speed only turns
        // toward the target when it starts.
        let mover = (emitter && (p.speed > 0.0 || p.facing) && target != NodeRef::None).then(|| NodeMover {
            speed: p.speed.max(0.0) * FX_TO_METRES,
            target: target.clone(),
            target_bones: bone_list(&p.target_bone_name),
            offset: m(p.offset),
            facing: p.facing,
        });
        Placement {
            attach: NodeRef::parse(&p.attach_to),
            attach_bones: bone_list(&p.attach_bone),
            attach_position: m(p.attach_position),
            attach_rotation: p.attach_rotation,
            start: NodeRef::parse(&p.start_loc),
            start_bones: bone_list(&p.start_loc_bone),
            start_offset: m(p.start_loc_offset),
            rotation: p.rotation,
            scale: p.scale,
            use_group_scale: p.use_group_scale,
            expired_position: (emitter && p.use_expired_position).then(|| m(p.expired_position)),
            mover,
            bolt_end: if emitter { NodeRef::None } else { target },
        }
    }
}

/// Which combatant an effect node attaches to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AttachTarget {
    #[default]
    Caster,
    Target,
}

/// Emitter spatial shape from `.EmitterShape`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EmitterShape {
    #[default]
    Point,
    Box,
    Cylinder,
    Ellipsoid,
    Spray,
    Capsule,
}

/// Ground/surface collision behaviour for billboard particles (`1..5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollisionResponse {
    #[default]
    None,
    Die,
    Stop,
    Bounce,
    BounceDie,
}

fn parse_collision_response(raw: Option<&str>, collidable: bool) -> CollisionResponse {
    if let Some(s) = raw.map(str::trim) {
        if s.eq_ignore_ascii_case("COLLIDE_BOUNCE_DIE")
            || s.eq_ignore_ascii_case("BOUNCE_DIE")
            || s == "5"
        {
            return CollisionResponse::BounceDie;
        }
        if s.eq_ignore_ascii_case("COLLIDE_BOUNCE") || s.eq_ignore_ascii_case("BOUNCE") || s == "4"
        {
            return CollisionResponse::Bounce;
        }
        if s.eq_ignore_ascii_case("COLLIDE_STOP") || s.eq_ignore_ascii_case("STOP") || s == "3" {
            return CollisionResponse::Stop;
        }
        if s.eq_ignore_ascii_case("COLLIDE_DIE") || s.eq_ignore_ascii_case("DIE") || s == "2" {
            return CollisionResponse::Die;
        }
        if s.eq_ignore_ascii_case("COLLIDE_IGNORE")
            || s.eq_ignore_ascii_case("IGNORE")
            || s.eq_ignore_ascii_case("NONE")
            || s == "1"
        {
            return CollisionResponse::None;
        }
    }
    if collidable {
        CollisionResponse::Bounce
    } else {
        CollisionResponse::None
    }
}

/// Blend mode for a 3D `.gr2` effect model derived from its `.mat` shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelBlend {
    #[default]
    Additive,
    AlphaBlend,
    Opaque,
}

/// Lifecycle trigger condition from `_fxWhenToStart` / `_fxWhenToStop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FxTrigger {
    #[default]
    OnFxStart,
    OnFxStop,
    OnFxTimeout,
    OnTargetComplete,
    OnFxTick,
    Never,
    OnExpire,
    OnCollide,
    OnLostTarget,
    OnAnimationNote,
    OnTransformStart,
    OnTransformStop,
    OnTransformReverse,
    OnTransformRepeat,
    OnTransformArcApex,
    OnModelFaderRepeat,
    OnModelFaderReverse,
}

/// A node's stop trigger. An empty field never fires: the client stores
/// trigger 0, which no event matches. ([`parse_trigger`] reads an empty start
/// trigger as `ONFXSTART`.)
fn parse_stop_trigger(raw: &str) -> FxTrigger {
    if raw.trim().is_empty() {
        FxTrigger::Never
    } else {
        parse_trigger(raw)
    }
}

/// A group's timer type. An empty field is `ONESHOT`, the client's default.
fn parse_timer_type(raw: &str) -> FxTimerType {
    match raw.trim().to_ascii_uppercase().as_str() {
        "" | "ONESHOT" => FxTimerType::OneShot,
        "TICKER" => FxTimerType::Ticker,
        _ => FxTimerType::NeverFire,
    }
}

fn parse_trigger(raw: &str) -> FxTrigger {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("ONFXSTART") {
        FxTrigger::OnFxStart
    } else if s.eq_ignore_ascii_case("ONFXSTOP") {
        FxTrigger::OnFxStop
    } else if s.eq_ignore_ascii_case("ONFXTIMEOUT") {
        FxTrigger::OnFxTimeout
    } else if s.eq_ignore_ascii_case("ONTARGETINGCOMPLETE")
        || s.eq_ignore_ascii_case("ONTARGETACHIEVED")
        || s.eq_ignore_ascii_case("ONTARGETCOMPLETE")
    {
        FxTrigger::OnTargetComplete
    } else if s.eq_ignore_ascii_case("ONFXTICK") {
        FxTrigger::OnFxTick
    } else if s.eq_ignore_ascii_case("NEVER") {
        FxTrigger::Never
    } else if s.eq_ignore_ascii_case("ONEXPIRE") {
        FxTrigger::OnExpire
    } else if s.eq_ignore_ascii_case("ONCOLLIDE") {
        FxTrigger::OnCollide
    } else if s.eq_ignore_ascii_case("ONLOSTTARGET") || s.eq_ignore_ascii_case("ONTARGETLOST") {
        FxTrigger::OnLostTarget
    } else if s.eq_ignore_ascii_case("ONANIMATIONNOTE") {
        FxTrigger::OnAnimationNote
    } else if s.eq_ignore_ascii_case("ONTRANSFORMSTART") {
        FxTrigger::OnTransformStart
    } else if s.eq_ignore_ascii_case("ONTRANSFORMSTOP") {
        FxTrigger::OnTransformStop
    } else if s.eq_ignore_ascii_case("ONTRANSFORMREVERSE") {
        FxTrigger::OnTransformReverse
    } else if s.eq_ignore_ascii_case("ONTRANSFORMREPEAT") {
        FxTrigger::OnTransformRepeat
    } else if s.eq_ignore_ascii_case("ONTRANSFORMARCAPEX") {
        FxTrigger::OnTransformArcApex
    } else if s.eq_ignore_ascii_case("ONMODELFADERREPEAT") {
        FxTrigger::OnModelFaderRepeat
    } else if s.eq_ignore_ascii_case("ONMODELFADERREVERSE") {
        FxTrigger::OnModelFaderReverse
    } else {
        FxTrigger::Never
    }
}

fn internal_attach_node(attach_to: &str) -> Option<String> {
    let t = attach_to.trim();
    if t.is_empty()
        || t.eq_ignore_ascii_case("CASTER")
        || t.eq_ignore_ascii_case("TARGET")
        || t.eq_ignore_ascii_case("DEFAULT")
        || t.eq_ignore_ascii_case("NOTHING")
    {
        None
    } else {
        Some(t.to_string())
    }
}

/// Easing curve shape for `_fxTransformerList` and `_fxModelFaderList`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransformCurve {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    Smooth,
    Square,
    InvSquare,
    Twist,
    Hold,
}

fn parse_transform_curve(raw: &str) -> TransformCurve {
    let u = raw.trim().to_ascii_uppercase();
    if u.contains("INV_SQUARE") || u.contains("INVSQUARE") {
        TransformCurve::InvSquare
    } else if u.contains("SQUARE") {
        TransformCurve::Square
    } else if u.contains("TWIST") {
        TransformCurve::Twist
    } else if u.contains("HOLD") {
        TransformCurve::Hold
    } else if u.contains("SMOOTH") || (u.contains("EASE_IN") && u.contains("EASE_OUT")) {
        TransformCurve::Smooth
    } else if u.contains("EASE_IN") {
        TransformCurve::EaseIn
    } else if u.contains("EASE_OUT") {
        TransformCurve::EaseOut
    } else {
        TransformCurve::Linear
    }
}

/// A resolved `_fxList` lifecycle group.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGroup {
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub when_to_stop: FxTrigger,
    pub stop_fx_name: String,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub time_out: f32,
    /// `_fxFireRate`, in seconds.
    pub fire_rate: f32,
    /// `_fxTimerType`: what the fire rate does. A `ONESHOT` group stops
    /// itself when its fire-rate timer fires, and a `TICKER` group ticks.
    pub timer_type: FxTimerType,
    /// `_fxMultiTargetBehavior`: how the group replicates across multiple targets.
    pub multi_target_mode: fxspec::MultiTargetBehavior,
}

/// Per-axis follow mode for `FxFollowerFaderWorker` (`0 = off`, `1 = snap/copy`,
/// `2 = velocity-limited follow`, `3 = offset/delta-relative follow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FollowAxisMode {
    Off = 0,
    Snap = 1,
    #[default]
    VelocityFollow = 2,
    OffsetFollow = 3,
}

fn parse_follow_axis_mode(raw: &str) -> FollowAxisMode {
    match raw.trim().to_ascii_uppercase().as_str() {
        "NONE" | "OFF" | "0" => FollowAxisMode::Off,
        "MATCH" | "SNAP" | "1" => FollowAxisMode::Snap,
        "OFFSET" | "DELTA" | "3" => FollowAxisMode::OffsetFollow,
        _ => FollowAxisMode::VelocityFollow,
    }
}

/// A resolved live dummy scene-graph node (`DUMMY_EMITTER` or `fxtemplate_dummy_*.prt`).
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedDummy {
    /// Where the node sits (see [`Placement`]).
    pub place: Placement,
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub attach_target: AttachTarget,
    pub attach_bone: String,
    pub attach_to_node: Option<String>,
    pub start_loc: AttachTarget,
    pub start_loc_node: Option<String>,
    pub target_node: String,
    pub target_bone: String,
    pub speed: f32,
    pub tolerance: f32,
    pub move_speed: [f32; 3],
    pub move_mode_none: [bool; 3],
    pub move_modes: [FollowAxisMode; 3],
    pub max_drift_distance: [f32; 3],
    pub drift_min: [f32; 3],
    pub drift_max: [f32; 3],
    pub rotation_mode_none: bool,
    pub rot_modes: [FollowAxisMode; 3],
    pub velocity_curve: Option<TransformCurve>,
    pub velocity_curves: [Option<TransformCurve>; 3],
    pub velocity_curve_radius: f32,
    pub velocity_curve_radii: [f32; 3],
    pub rotation_speed: f32,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub facing: bool,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub when_to_stop: FxTrigger,
    pub stop_fx_name: String,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
}

/// A resolved dynamic re-parenting action from `_fxAttacherList`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedAttacher {
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub attach_this: String,
    pub attach_to: String,
    pub attach_bone: String,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub attach_position: [f32; 3],
    pub attach_rotation: [f32; 3],
    pub attach_relative: bool,
}

/// A resolved model alpha-fader action from `_fxModelFaderList`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedModelFader {
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub asset_name: String,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub duration: f32,
    pub start: f32,
    pub target: f32,
    pub repeat_count: u32,
    pub reverse: bool,
    pub curve: TransformCurve,
    pub reverse_curve: Option<TransformCurve>,
}

/// A resolved billboard particle burst or emitter from `_fxEmitterList`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedEmitter {
    /// The emitter's particle file and the chain of particle files its
    /// `EmitSpec` names, read the way the client reads them.
    pub tree: Option<std::sync::Arc<ParticleTree>>,
    /// The effect a nested-effect particle starts, from its `EmitFXSpec`.
    pub particle_fx: Option<std::sync::Arc<ResolvedFx>>,
    /// The materials of a model particle's model.
    pub particle_model_materials: Vec<ResolvedModelMaterial>,
    /// The node's `_fxTintColor`, which multiplies every particle's colour.
    pub tint: [f32; 4],
    /// Where the node sits (see [`Placement`]).
    pub place: Placement,
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub attach_target: AttachTarget,
    pub attach_bone: String,
    pub attach_to_node: Option<String>,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub when_to_stop: FxTrigger,
    pub stop_fx_name: String,
    pub how_to_stop: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub on_fx_start: bool,
    pub speed: f32,
    pub target_node: String,
    pub target_bone: String,
    pub offset: [f32; 3],
    pub local_offset: [f32; 3],
    pub rotation: [f32; 3],
    pub local_rotation: [f32; 3],
    pub scale: [f32; 3],
    pub offset_scale_influence: f32,
    pub uniform_offset_scale: bool,
    pub use_body_type_scale: bool,
    pub use_group_scale: bool,
    pub facing: bool,
    pub link_children: bool,
    pub count: u32,
    pub count_range: Range,
    pub max_active_emissions: u32,
    pub emit_frequency: f32,
    pub lifespan: f32,
    pub lifespan_range: Range,
    /// The particle file's lifespan before `_fxParticleLifeSpanModifier`.
    pub lifespan_unmodified: f32,
    pub lifespan_range_unmodified: Range,
    /// The `_fxParticleLifeSpanModifier` the lifespan above was resolved with.
    pub lifespan_modifier: f32,
    /// The emitter's `_fxTrailDecayModifier`. The particle simulation
    /// multiplies each trail's `TrailDecay` by it.
    pub trail_decay_modifier: f32,
    pub texture: Option<String>,
    pub mask_texture: Option<String>,
    pub source_blend: u32,
    pub dest_blend: u32,
    pub additive: bool,
    pub src_one: bool,
    pub lie_flat: bool,
    pub orientation: OrientationAxis,
    pub align_to_trajectory: bool,
    pub initial_rot_2d: f32,
    pub initial_rot_2d_range: Range,
    pub delta_rot_2d: f32,
    pub delta_rot_2d_range: Range,
    pub size: Curve<f32>,
    pub base_scale: [f32; 2],
    pub x_scale: Curve<f32>,
    pub y_scale: Curve<f32>,
    pub has_x_scale: bool,
    pub has_y_scale: bool,
    pub color: Curve<[f32; 4]>,
    /// Emitter-level `_fxUseHue`: allows `fxhuecolors.tbl` overrides in `apply_hue`.
    pub emitter_use_hue: bool,
    /// Particle-level `.UseParticleHueing`: enables `.ParticleHueColors` / `.ParticleHue0..3`.
    pub use_particle_hueing: bool,
    pub hue_ramp: Option<Curve<[f32; 4]>>,
    pub particle_hues: [[f32; 4]; 4],
    pub bloom_mode: u8,
    pub bloom_boost: f32,
    /// Per-crystal-color texture overrides when `.SpecifyTexturePerWeaponColor=true`
    /// (pairs of lowercase color name `"red"`, `"blue"`, etc. and normalized `.dds` path).
    pub weapon_color_textures: Vec<(String, String)>,
    pub use_chase_target: bool,
    pub fast: bool,
    pub fast_grass: bool,
    pub run_up_cycles: u32,
    pub area_guid: String,
    pub folder: String,
    pub prt_name: String,
    pub trajectory: [f32; 3],
    pub trajectory_range: [Range; 3],
    pub trajectory_curve: Option<Curve<[f32; 3]>>,
    pub motion: Option<Curve<[f32; 3]>>,
    pub buoyancy: f32,
    pub buoyancy_curve: Curve<f32>,
    pub drag: f32,
    pub drag_curve: Curve<f32>,
    pub attractor_position: [f32; 3],
    pub attractor_strength: f32,
    pub collide_with_attractor: bool,
    pub texture2_anim_blend: bool,
    pub number_to_plant: u32,
    pub wind_color_variation: f32,
    pub color_influence: f32,
    pub min_emit_alpha: f32,
    pub max_emit_alpha: f32,
    pub suppression: f32,
    /// Full `.EmitAtDeathSpec` particle tree spawned when a particle dies.
    pub emit_at_death_tree: Option<std::sync::Arc<ParticleTree>>,
    /// `.DoChildEmitter`: attaches child emitter to each living particle until death.
    pub do_child_emitter: bool,
    pub shape: EmitterShape,
    pub emitter_radius: [f32; 3],
    pub within_radius: bool,
    pub capsule_pos_z_radius: f32,
    pub capsule_neg_z_radius: f32,
    pub capsule_dome_amount: f32,
    pub shell_thickness: f32,
    pub spray_angle: f32,
    pub initial_speed: f32,
    pub initial_speed_range: Range,
    pub lock_rotation: bool,
    pub link_to_camera: bool,
    pub align_to_normal: bool,
    pub run_up: bool,
    pub sub_frame_dist: bool,
    pub min_particles_per_meter: f32,
    pub children_inherit_momentum: bool,
    pub resize_each_update: bool,
    pub scale_each_update: bool,
    pub distance_scale_adj: f32,
    pub scale_clamp_distance: f32,
    pub distance_rate_adj: f32,
    pub update_rate_mult: f32,
    pub use_lighting: bool,
    pub light_multiplier: f32,
    pub normal_curvature: f32,
    pub fog_enabled: bool,
    pub sort: bool,
    pub slow_z_sort: bool,
    pub is_sortable: bool,
    pub blur_factor: f32,
    pub alpha_test_ref: Option<Curve<f32>>,
    pub alpha_threshold_range: f32,
    pub alpha_ref_uses_emitter_lifespan: bool,
    pub wind_multiplier: f32,
    pub reflect: bool,
    pub texture2_atlassed: bool,
    pub weapon_color_texture_nums: Vec<(String, u32)>,
    pub grid: [u32; 2],
    pub texture_number: u32,
    pub start_frame: f32,
    pub random_start_frame: bool,
    pub frame_move_dir: i8,
    pub anim_speed: f32,
    pub u_pivot_offset: f32,
    pub v_pivot_offset: f32,
    pub u_pivot_curve: Curve<f32>,
    pub v_pivot_curve: Curve<f32>,
    pub hide_on_stop: bool,
    pub animated_tint: Option<Curve<[f32; 4]>>,
    pub do_trail: bool,
    pub do_secondary_trail: bool,
    pub trail_texture: Option<String>,
    pub weapon_color_trail_textures: Vec<(String, String)>,
    pub trail_decay: f32,
    pub trail_add_rate: f32,
    pub trail_color: [f32; 4],
    pub trail_color_tail: [f32; 4],
    pub trail_width: f32,
    pub secondary_trail_width: f32,
    pub trail_vertex1: Option<[f32; 3]>,
    pub trail_vertex2: Option<[f32; 3]>,
    pub secondary_trail_vertex1: Option<[f32; 3]>,
    pub secondary_trail_vertex2: Option<[f32; 3]>,
    /// Soft-particle intersection fade distance in metres (from `.SoftParticle_MaxDepth`).
    pub soft_particle_depth: f32,
    /// Soft-particle contrast/sharpness exponent (from `.SoftParticle_Sharpness`).
    pub soft_particle_sharpness: f32,
    /// XML `_fxDrawOrder` priority bias.
    pub draw_order: i32,
    /// `.DepthBias` multiplier (1.0 = neutral).
    pub depth_bias: f32,
    /// `.BackFace` two-sided rendering flag (true = double-sided).
    pub back_face: bool,
    /// `.MinDistanceFromCamera` near cutoff distance in metres.
    pub min_camera_dist: f32,
    /// `.MaxDistanceFromCamera` far cutoff distance in metres (0 = unlimited).
    pub max_camera_dist: f32,
    /// `.AlphaFalloff` near-camera fade width in metres.
    pub alpha_falloff: f32,
    /// `.FarAlphaFalloff` far-camera fade width in metres (approaching `max_camera_dist`).
    pub far_alpha_falloff: f32,
    /// Ground collision response from `.CollisionResponse` / `_fxCollidable`.
    pub collision_response: CollisionResponse,
    pub group_timeout: f32,
    pub transformer: Option<ResolvedTransformer>,
}

impl ResolvedEmitter {
    /// Recomputes the particle lifespan from the file's own value and a new
    /// `_fxParticleLifeSpanModifier`, as the client does when a play-time
    /// binding sets that field.
    pub fn set_lifespan_modifier(&mut self, modifier: f32) {
        self.lifespan_modifier = modifier;
        self.lifespan_range = self
            .lifespan_range_unmodified
            .map(|v| (v * modifier).max(0.0));
        self.lifespan = (self.lifespan_unmodified * modifier).max(0.0);
    }
}

/// A resolved `_fxTransformerList` animation targeting a node (or its parent).
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTransformer {
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub asset_name: String,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub start_delay: f32,
    /// `_trDelay`, kept apart from `start_delay` so a play-time binding can
    /// replace the authored `_fxStartDelay` alone.
    pub tr_delay: f32,
    pub duration: f32,
    pub repeat_count: u32,
    pub reverse: bool,
    pub forward_curve: TransformCurve,
    pub reverse_curve: Option<TransformCurve>,
    pub pos_curves: Option<[TransformCurve; 3]>,
    pub rot_curves: Option<[TransformCurve; 3]>,
    pub scale_curves: Option<[TransformCurve; 3]>,
    pub rev_pos_curves: Option<[TransformCurve; 3]>,
    pub rev_rot_curves: Option<[TransformCurve; 3]>,
    pub rev_scale_curves: Option<[TransformCurve; 3]>,
    pub ignore_position: bool,
    pub use_offset_position: bool,
    pub start_position: [f32; 3],
    pub target_position: [f32; 3],
    pub offset_position: [f32; 3],
    pub ignore_rotation: bool,
    pub use_offset_rotation: bool,
    pub start_rotation: [f32; 3],
    pub target_rotation: [f32; 3],
    pub offset_rotation: [f32; 3],
    pub ignore_scale: bool,
    pub use_offset_scale: bool,
    pub start_scale: [f32; 3],
    pub target_scale: [f32; 3],
    pub offset_scale: [f32; 3],
    pub start_loc: String,
    pub start_loc_bone: String,
    pub target_loc: String,
    pub target_loc_bone: String,
}

impl ResolvedTransformer {
    /// The delay the graph waits before starting the animation: the authored
    /// `_fxStartDelay` plus `_trDelay`.
    pub fn start_delay_total(&self) -> f32 {
        self.start_delay + self.tr_delay
    }
}

/// A resolved `_fxTransformArcList` parabolic arc from caster to target.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedArc {
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub asset_name: String,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub duration: f32,
    pub target_loc: AttachTarget,
    pub target_loc_node: Option<String>,
    pub target_loc_bone: String,
    pub target_offset: [f32; 3],
    pub arc_size: f32,
    pub rotate_with_arc: bool,
}

/// Resolved material slot for a 3D `.gr2` effect model.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedModelMaterial {
    pub material_name: String,
    pub diffuse_texture: Option<String>,
    pub mask_texture: Option<String>,
    pub tint: [f32; 4],
    pub uv_scroll: [f32; 2],
    pub blend: ModelBlend,
    pub anim_vfx: Option<fmt_swtor::mat::AnimVfx>,
    pub anim_layers: Option<fmt_swtor::mat::AnimLayers>,
    pub anim_flipbook: Option<fmt_swtor::mat::AnimFlipbook>,
    pub hue_stops: Option<[[f32; 4]; 4]>,
}

impl Default for ResolvedModelMaterial {
    fn default() -> Self {
        Self {
            material_name: String::new(),
            diffuse_texture: None,
            mask_texture: None,
            tint: [1.0, 1.0, 1.0, 1.0],
            uv_scroll: [0.0, 0.0],
            blend: ModelBlend::Additive,
            anim_vfx: None,
            anim_layers: None,
            anim_flipbook: None,
            hue_stops: None,
        }
    }
}

/// A resolved 3D `.gr2` effect model from `_fxModelList` or a `GRANNY` `.prt`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedModel {
    /// Where the node sits (see [`Placement`]).
    pub place: Placement,
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub resource: String,
    pub diffuse_texture: Option<String>,
    pub mask_texture: Option<String>,
    pub tint: [f32; 4],
    pub uv_scroll: [f32; 2],
    pub blend: ModelBlend,
    /// Per-material-slot resolved materials matching `gr2::Model::materials`.
    pub materials: Vec<ResolvedModelMaterial>,
    pub attach_target: AttachTarget,
    pub attach_bone: String,
    pub attach_to_node: Option<String>,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub when_to_stop: FxTrigger,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub fade_out_on_fx_stop: bool,
    pub how_to_start: String,
    pub how_to_stop: String,
    pub fade_in_curve: TransformCurve,
    pub fade_out_curve: TransformCurve,
    pub duration: f32,
    pub offset: [f32; 3],
    pub local_offset: [f32; 3],
    pub rotation: [f32; 3],
    pub local_rotation: [f32; 3],
    pub scale: [f32; 3],
    pub offset_scale_influence: f32,
    pub uniform_offset_scale: bool,
    pub use_body_type_scale: bool,
    pub use_group_scale: bool,
    pub use_hue: bool,
    pub ignore_external_projectors: bool,
    pub facing: bool,
    pub cast_shadows: bool,
    pub critical: bool,
    pub color: Option<Curve<[f32; 4]>>,
    pub transformer: Option<ResolvedTransformer>,
    pub arc: Option<ResolvedArc>,
}

/// A resolved second decal layer (`_layer1`) on a projector.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedProjectorLayer {
    pub texture: Option<String>,
    pub hue_ramp: Option<Curve<[f32; 4]>>,
    pub hue_stops: Option<[[f32; 4]; 4]>,
    pub use_hueing: bool,
    pub use_external_hue: bool,
    /// `_fxFresnelEdge_layer1`, the value at grazing angles.
    pub fresnel_edge: Option<Curve<f32>>,
    /// `_fxFresnelFacing_layer1`, the value where the surface faces the projector.
    pub fresnel_facing: Option<Curve<f32>>,
    pub falloff_angle_start: f32,
    pub falloff_angle_stop: f32,
    pub animated_position: Option<Curve<[f32; 3]>>,
    pub animated_scale: Option<Curve<[f32; 3]>>,
    pub animated_rotation: Option<Curve<f32>>,
    pub animated_full_rotation_deg: Option<Curve<[f32; 3]>>,
    pub color: Curve<[f32; 4]>,
    pub color_intensity: Curve<f32>,
    pub additive: bool,
    /// Layer 1 blend mode (`0 = ADD`, `1 = ALPHABLEND`, `2 = MULT`).
    pub blend_mode: u32,
    pub u_scroll: f32,
    pub v_scroll: f32,
    pub u_tile: f32,
    pub v_tile: f32,
}

/// A resolved surface/ground decal projector from `_fxProjectorList`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedProjector {
    /// Where the node sits (see [`Placement`]).
    pub place: Placement,
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub texture: Option<String>,
    pub hue_ramp: Option<Curve<[f32; 4]>>,
    pub hue_stops: Option<[[f32; 4]; 4]>,
    pub use_hue: bool,
    pub use_hueing: bool,
    pub use_external_hue: bool,
    /// `_fxFresnelEdge`, the layer 0 value at grazing angles.
    pub fresnel_edge: Option<Curve<f32>>,
    /// `_fxFresnelFacing`, the layer 0 value where the surface faces the projector.
    pub fresnel_facing: Option<Curve<f32>>,
    pub falloff_angle_start: f32,
    pub falloff_angle_stop: f32,
    /// `_fxProjectOnModelsInFxOnly`: paint the effect's own models, not the world.
    pub project_on_models_in_fx_only: bool,
    /// `_fxProjectOnCharacters`.
    pub project_on_characters: bool,
    pub project_on_objects: bool,
    pub project_on_heightmaps: bool,
    pub attach_target: AttachTarget,
    pub attach_bone: String,
    pub attach_to_node: Option<String>,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub when_to_stop: FxTrigger,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub duration: f32,
    pub offset: [f32; 3],
    pub local_offset: [f32; 3],
    pub rotation: [f32; 3],
    pub local_rotation: [f32; 3],
    pub scale: [f32; 3],
    pub animated_position: Option<Curve<[f32; 3]>>,
    pub animated_scale: Option<Curve<[f32; 3]>>,
    pub animated_rotation: Option<Curve<f32>>,
    pub animated_full_rotation_deg: Option<Curve<[f32; 3]>>,
    pub fade_in: Option<Curve<f32>>,
    pub fade_out: Option<Curve<f32>>,
    pub color: Curve<[f32; 4]>,
    pub color_intensity: Curve<f32>,
    pub additive: bool,
    pub projection_shape: String,
    pub projection_type: String,
    pub how_to_start: String,
    pub how_to_stop: String,
    pub u_scroll: f32,
    pub v_scroll: f32,
    pub u_tile: f32,
    pub v_tile: f32,
    pub project_on_world: bool,
    pub project_two_sided: bool,
    pub project_on_speed_tree: bool,
    pub project_on_water: bool,
    pub transformer: Option<ResolvedTransformer>,
    pub layer1: Option<ResolvedProjectorLayer>,
}

/// A resolved temporary point light from `_fxLightList`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedLight {
    /// Where the node sits (see [`Placement`]).
    pub place: Placement,
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub attach_target: AttachTarget,
    pub attach_bone: String,
    pub attach_to_node: Option<String>,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub when_to_stop: FxTrigger,
    pub stop_fx_name: String,
    pub how_to_start: String,
    pub how_to_stop: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub duration: f32,
    pub intensity: Curve<f32>,
    /// Light attenuation range in HeroEngine units (`_fxRange`, converted in `fx_eval::eval_light_params`).
    pub range_he: f32,
    pub color: Curve<[f32; 4]>,
    pub is_spot: bool,
    pub inner_angle: f32,
    pub outer_angle: f32,
    pub do_caster: bool,
    pub do_target: bool,
    pub do_characters: bool,
    pub do_specular: bool,
    pub do_bump: bool,
    pub do_granny: bool,
    pub do_heightmaps: bool,
    pub do_water: bool,
    pub do_speed_tree: bool,
    pub reflect: bool,
    pub falloff_map: Option<String>,
    pub illum_map: Option<String>,
    pub ramp_map: Option<String>,
    pub fade_in: Option<Curve<f32>>,
    pub fade_out: Option<Curve<f32>>,
    pub use_hue: bool,
}

/// A resolved lightning arc from `_fxLightningList`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedLightning {
    /// Where the node sits (see [`Placement`]).
    pub place: Placement,
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub when_to_start: FxTrigger,
    pub start_fx_name: String,
    pub when_to_stop: FxTrigger,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    /// The texture's resource path, or `None` when the node names none. The
    /// client draws nothing for a lightning node without a texture.
    pub texture: Option<String>,
    /// The node's look and motion properties, in effect file units.
    pub spec: fxspec_lightning::LightningSpec,
    pub multi_target_mode: fxspec::MultiTargetBehavior,
    pub use_hue: bool,
    /// Caller `fxhuecolors.tbl` stops when `_fxUseHue = true`.
    pub hue_stops: Option<[[f32; 4]; 4]>,
}

/// What the appearance (one run of an ability's appearance script) that
/// played an effect waits on before it ends. The client removes an effect
/// without a master timeout when its appearance ends, and lets an effect with
/// one run until the timeout. See `docs/FX-PARITY-AUDIT.md`, unknown 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AppearanceHold {
    /// The script is known. When this is `false`, OpenHero's older guessed
    /// lifetime still applies to the effect.
    pub known: bool,
    /// The script plays a caster animation, and the appearance waits for it.
    pub animation: bool,
    /// The script launches a projectile, and the appearance waits until
    /// 1 second after it arrives.
    pub projectile: bool,
    /// The script is the `OnApply` appearance of a lasting effect, and the
    /// appearance is held until that effect is removed.
    pub buff: bool,
}

/// Master group timer mode from `_fxMasterGroup._fxTimerType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FxTimerType {
    #[default]
    NeverFire,
    OneShot,
    Ticker,
}

/// A resolved 3D sound cue from `_fx3DSoundList` or `_fxSoundList`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSound {
    /// Where the node sits (see [`Placement`]).
    pub place: Placement,
    pub name: String,
    /// The node's start conditions, checked when it starts.
    pub gate: fxspec::StartGate,
    pub owner_name: String,
    pub audio_start_event: String,
    pub audio_stop_event: String,
    pub attach_target: AttachTarget,
    pub attach_bone: String,
    pub when_to_start: FxTrigger,
    /// The node whose start or stop event this sound waits on (`_fxStartFxName`).
    pub start_fx_name: String,
    pub start_delay: f32,
    /// `_fxWhenToStop`: the event that ends the sound by posting its stop
    /// event. A sound with no stop event plays to its own end whatever this
    /// says.
    pub when_to_stop: FxTrigger,
    /// The node whose event `when_to_stop` waits on (`_fxStopFxName`).
    pub stop_fx_name: String,
    /// `_fxStopDelay`, in seconds after the stop trigger fires.
    pub stop_delay: f32,
    pub volume: f32,
    pub is_3d: bool,
    pub sound_size: String,
    pub listener: String,
    pub fade_in_length: f32,
    pub fade_out_length: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub cutoff_distance: f32,
    /// Attenuation multiplier outside the directional sound cone (`_fxVolumeOutsideCones`).
    pub volume_outside_cones: f32,
}

/// All visual components and scene-graph rules resolved from one `.fxspec` file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResolvedFx {
    pub name: String,
    /// Condition values passed when the effect plays: every dynamic-data
    /// pair whose key does not start with `@`. The first value given for a
    /// key is kept. Nodes check these through their [`fxspec::StartGate`].
    pub condition_values: Vec<(String, String)>,
    pub display_name: String,
    pub master_name: String,
    /// The appearance script that played this effect, and what it waits on.
    pub appearance_script: String,
    pub appearance_hold: AppearanceHold,
    pub master_timeout: f32,
    /// The master timeout the effect file gives, before OpenHero's projectile
    /// guesses change `master_timeout`. The client destroys the effect when
    /// it passes.
    pub master_timeout_authored: f32,
    /// The master's own stop trigger. When it fires, the master stops, and
    /// the effect is destroyed 5 seconds later unless its timeout is pending.
    /// `None` when it has none (an empty field never fires).
    pub master_when_to_stop: Option<FxTrigger>,
    pub master_stop_fx_name: String,
    pub master_stop_delay: f32,
    pub master_stop_tick: u32,
    pub master_timer_type: FxTimerType,
    pub master_fire_rate: f32,
    pub master_clone_start_delay: f32,
    pub master_clone_start_method: String,
    pub chained_multi_target: bool,
    pub master_critical: bool,
    pub multi_target_mode: fxspec::MultiTargetBehavior,
    pub is_looping: bool,
    /// Forward launch offset in metres (from `epp` `projectileStartOffset`).
    pub projectile_start_offset: f32,
    /// Proximity trigger radius in metres (from `epp` `NearDistance`, key 49).
    pub projectile_near_distance: f32,
    /// Optional named projectile handle (from `epp` `ProjectileName`, key 53).
    pub projectile_name: Option<String>,
    /// True when this effect represents a blaster bolt that can use the batched blaster fast path.
    pub is_blaster_bolt: bool,
    /// Extra delay before the whole effect starts (from `epp` `@fxStartDelay`
    /// or a clip's `anim_library.mph` event timestamp).
    pub instance_start_delay: f32,
    /// Projectile travel speed in metres/sec for cast-time `ServerTravelTime` resolution.
    pub dynamic_travel_speed: Option<f32>,
    /// Fallback travel time in seconds when cast-time distance is unavailable.
    pub fallback_travel_time: Option<f32>,
    /// Unresolved `epp` implicit bindings applied at cast time with live distance & saber color.
    pub implicit_bindings: Vec<(String, fmt_swtor::gom::epp::ImplicitVar)>,
    /// Optional `epp` role override for the `.fxspec`'s `CASTER` slot (`Enum(26)`).
    pub caster_override: Option<AttachTarget>,
    /// Optional `epp` role override for the `.fxspec`'s `TARGET` slot (`Enum(27)`).
    pub target_override: Option<AttachTarget>,
    pub groups: Vec<ResolvedGroup>,
    pub dummies: Vec<ResolvedDummy>,
    pub emitters: Vec<ResolvedEmitter>,
    pub models: Vec<ResolvedModel>,
    pub projectors: Vec<ResolvedProjector>,
    pub lights: Vec<ResolvedLight>,
    pub lightning: Vec<ResolvedLightning>,
    pub transformers: Vec<ResolvedTransformer>,
    pub arcs: Vec<ResolvedArc>,
    pub attachers: Vec<ResolvedAttacher>,
    pub model_faders: Vec<ResolvedModelFader>,
    pub sounds: Vec<ResolvedSound>,
    /// Camera shake cues `(magnitude, duration_sec, actor_role_id)` from `epp::CAMERA_SHAKE`.
    /// `actor_role_id`: `2 = Global`, `3 = Caster`, `4 = Target`.
    pub camera_shakes: Vec<(f32, f32, u8)>,
    /// Mid-ability weapon state cues `(epp_kind, delay_sec)` (`DRAW`/`STOW`/`TURN_ON`/`TURN_OFF`/`POP_OUT`/`POP_IN`).
    pub weapon_events: Vec<(i64, f32)>,
    /// Combat grunt / bark cues `(wwise_event_name, delay_sec, actor_role_id, always_play)` from `PLAY_GRUNT` / `PLAY_BARK`.
    pub voice_cues: Vec<(String, f32, u8, bool)>,
    /// Weighted random target-bone choices from `epp::ROLL` (`varTargetBone`).
    pub rolled_target_bones: Vec<(String, i64)>,
}

impl ResolvedFx {
    /// Applies the dynamic data an `epp.*` `PlayFx` command passes when it
    /// plays the effect. A `@` key is a binding: its value goes into the nodes
    /// whose `_fxStartIF` table names that key (see
    /// [`Self::apply_runtime_binding`]). Every other key is a condition value,
    /// stored once for the whole effect, and the first value given for a key
    /// is kept.
    pub fn apply_params(&mut self, params: &[(String, String)]) {
        for (k, v) in params {
            let key = k.trim();
            if key.is_empty() {
                continue;
            }
            if key.starts_with('@') {
                self.apply_runtime_binding(key, v.trim());
            } else if !self.condition_values.iter().any(|(ck, _)| ck == key) {
                self.condition_values
                    .push((key.to_string(), v.trim().to_string()));
            }
        }
    }

    /// Applies a `fxhuecolors.tbl` color gradient to every emitter, model,
    /// projector, light, and lightning node that requests hueing.
    pub fn apply_hue(&mut self, curve: &Curve<[f32; 4]>) {
        let stops = crate::fx_hue::gradient_to_particle_hues(curve);
        let light_rgb = crate::fx_hue::gradient_light_rgb(curve);
        for e in &mut self.emitters {
            if e.emitter_use_hue && e.hue_ramp.is_none() {
                e.hue_ramp = Some(curve.clone());
                e.particle_hues = stops;
            }
            for slot in &mut e.particle_model_materials {
                let hueable = slot.anim_vfx.as_ref().is_some_and(|v| v.is_hueable)
                    || slot.anim_layers.as_ref().is_some_and(|l| l.is_hueable)
                    || slot.anim_flipbook.as_ref().is_some_and(|f| f.is_hueable);
                if hueable {
                    slot.hue_stops = Some(stops);
                }
            }
        }
        for m in &mut self.models {
            if !m.use_hue {
                continue;
            }
            for slot in &mut m.materials {
                let hueable = slot.anim_vfx.as_ref().is_some_and(|v| v.is_hueable)
                    || slot.anim_layers.as_ref().is_some_and(|l| l.is_hueable)
                    || slot.anim_flipbook.as_ref().is_some_and(|f| f.is_hueable);
                if hueable {
                    slot.hue_stops = Some(stops);
                }
            }
        }
        for p in &mut self.projectors {
            if p.use_external_hue || p.use_hue {
                p.hue_ramp = Some(curve.clone());
                p.hue_stops = Some(stops);
            }
            if let Some(l1) = &mut p.layer1
                && (l1.use_external_hue || p.use_hue)
            {
                l1.hue_ramp = Some(curve.clone());
                l1.hue_stops = Some(stops);
            }
        }
        for l in &mut self.lights {
            if l.use_hue {
                if l.color.keys.is_empty() {
                    l.color = Curve::constant([light_rgb[0], light_rgb[1], light_rgb[2], 1.0]);
                } else {
                    for k in &mut l.color.keys {
                        k.value = [light_rgb[0], light_rgb[1], light_rgb[2], k.value[3]];
                    }
                }
            }
        }
        for z in &mut self.lightning {
            if z.use_hue && z.spec.hue_ramp.is_none() {
                z.hue_stops = Some(stops);
            }
        }
    }

    /// Applies one play-time `@` value at runtime, the way the client writes a
    /// binding into the field a node's `_fxStartIF` table names. A node takes
    /// the value only when its `_fxCheckDynData` flag is set and its table
    /// lists the key exactly.
    ///
    /// This covers the fields the resolver keeps in parts: a transformer's
    /// authored delay, and the particle lifespan that
    /// `_fxParticleLifeSpanModifier` multiplies. Other bound fields are
    /// written into the file text before parsing, by [`resolve_with_params`].
    /// Returns how many fields were set.
    pub fn apply_runtime_binding(&mut self, key: &str, value: &str) -> usize {
        let secs = fxspec::parse_duration(value).or_else(|| value.trim().parse::<f32>().ok());
        let mut set = 0usize;
        let mut group_timeouts: Vec<(String, f32)> = Vec::new();
        let delays = |gate: &fxspec::StartGate, start: &mut f32, stop: &mut f32| -> usize {
            match gate.bound_field(key) {
                Some("_fxStartDelay") => match secs {
                    Some(d) => {
                        *start = d;
                        1
                    }
                    None => 0,
                },
                Some("_fxStopDelay") => match secs {
                    Some(d) => {
                        *stop = d;
                        1
                    }
                    None => 0,
                },
                _ => 0,
            }
        };
        let start_only = |gate: &fxspec::StartGate, start: &mut f32| -> usize {
            match gate.bound_field(key) {
                Some("_fxStartDelay") => match secs {
                    Some(d) => {
                        *start = d;
                        1
                    }
                    None => 0,
                },
                _ => 0,
            }
        };

        for g in &mut self.groups {
            set += delays(&g.gate, &mut g.start_delay, &mut g.stop_delay);
            match g.gate.bound_field(key) {
                Some("_fxFireRate") => {
                    if let Some(d) = secs {
                        g.fire_rate = d;
                        set += 1;
                    }
                }
                Some("_fxTimeOut") => {
                    if let Some(d) = secs {
                        g.time_out = d;
                        group_timeouts.push((g.name.clone(), d));
                        set += 1;
                    }
                }
                // The client accepts this field on the master and ignores
                // it, so a parameter bound to it changes nothing.
                Some("_fxControlScript") => set += 1,
                _ => {}
            }
        }
        for e in &mut self.emitters {
            set += delays(&e.gate, &mut e.start_delay, &mut e.stop_delay);
            if e.gate.bound_field(key) == Some("_fxParticleLifeSpanModifier")
                && let Some(m) = value.trim().parse::<f32>().ok().filter(|m| *m > 0.0)
            {
                e.set_lifespan_modifier(m);
                set += 1;
            }
            if let Some(tr) = &mut e.transformer {
                set += bind_transformer_fields(tr, key, secs);
            }
        }
        for m in &mut self.models {
            set += delays(&m.gate, &mut m.start_delay, &mut m.stop_delay);
            if let Some(tr) = &mut m.transformer {
                set += bind_transformer_fields(tr, key, secs);
            }
            if let Some(arc) = &mut m.arc {
                set += bind_arc_fields(arc, key, secs);
            }
        }
        for p in &mut self.projectors {
            set += delays(&p.gate, &mut p.start_delay, &mut p.stop_delay);
            if let Some(tr) = &mut p.transformer {
                set += bind_transformer_fields(tr, key, secs);
            }
        }
        for l in &mut self.lights {
            set += delays(&l.gate, &mut l.start_delay, &mut l.stop_delay);
        }
        for z in &mut self.lightning {
            set += delays(&z.gate, &mut z.start_delay, &mut z.stop_delay);
        }
        for s in &mut self.sounds {
            set += delays(&s.gate, &mut s.start_delay, &mut s.stop_delay);
        }
        for d in &mut self.dummies {
            set += delays(&d.gate, &mut d.start_delay, &mut d.stop_delay);
        }
        for a in &mut self.attachers {
            set += start_only(&a.gate, &mut a.start_delay);
        }
        for f in &mut self.model_faders {
            set += start_only(&f.gate, &mut f.start_delay);
        }
        for tr in &mut self.transformers {
            set += bind_transformer_fields(tr, key, secs);
        }
        for arc in &mut self.arcs {
            set += bind_arc_fields(arc, key, secs);
        }
        // A node holds a copy of the timeout of the group that owns it.
        for (name, d) in group_timeouts {
            for e in &mut self.emitters {
                if e.owner_name == name {
                    e.group_timeout = d;
                }
            }
        }
        set
    }

    /// Resolves all 12 `epp` `effAppImplicitVar_*` dynamic bindings (`KEY_FX_DYN_BIND = 64`)
    /// using actual runtime travel time, target range (in HeroEngine units), weapon crystal color,
    /// and optional extended combat context (`effect_charges`, `melee_socket`, `ranged_socket`,
    /// `result_number`, `trooper_ammo_type`, `seeker_droid_range_scale`).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_implicit_bindings_full(
        &mut self,
        bindings: &[(String, fmt_swtor::gom::epp::ImplicitVar)],
        travel_time: Option<f32>,
        target_range_he: Option<f32>,
        weapon_color: Option<&str>,
        effect_charges: Option<u32>,
        melee_socket: Option<&str>,
        ranged_socket: Option<&str>,
        result_number: Option<u32>,
        trooper_ammo_type: Option<&str>,
        seeker_droid_range_scale: Option<f32>,
    ) {
        use fmt_swtor::gom::epp::ImplicitVar;
        let mut resolved_params = Vec::new();
        for (name, var) in bindings {
            match var {
                ImplicitVar::EffectCharges => {
                    if let Some(c) = effect_charges {
                        resolved_params.push((name.clone(), c.to_string()));
                    }
                }
                ImplicitVar::TargetRange => {
                    if let Some(r) = target_range_he.filter(|&r| r > 0.01) {
                        resolved_params.push((name.clone(), format!("{r:.3}")));
                    }
                }
                ImplicitVar::WeaponSocketMelee => {
                    resolved_params.push((
                        name.clone(),
                        melee_socket.unwrap_or("rightweapon").to_string(),
                    ));
                }
                ImplicitVar::WeaponSocketRanged => {
                    resolved_params.push((
                        name.clone(),
                        ranged_socket.unwrap_or("fx_muzzle").to_string(),
                    ));
                }
                ImplicitVar::ServerTravelTime => {
                    if let Some(t) = travel_time.filter(|&t| t > 0.01) {
                        resolved_params.push((name.clone(), format!("{t:.3}")));
                    }
                }
                // The weapon's color name, in the upper case the effects
                // test (`WEAPONCOLOR=RED`). Effects also hold a variant for a
                // weapon with no color, which tests for an empty value, so a
                // value is always passed.
                ImplicitVar::PrimaryMeleeData
                | ImplicitVar::SecondaryMeleeData
                | ImplicitVar::PrimaryRangedData
                | ImplicitVar::SecondaryRangedData => {
                    let col = weapon_color.map(str::to_ascii_uppercase).unwrap_or_default();
                    resolved_params.push((name.clone(), col));
                }
                ImplicitVar::ResultNumber => {
                    if let Some(rn) = result_number {
                        resolved_params.push((name.clone(), rn.to_string()));
                    }
                }
                ImplicitVar::TrooperAmmoType => {
                    if let Some(ammo) = trooper_ammo_type {
                        resolved_params.push((name.clone(), ammo.to_string()));
                    }
                }
                ImplicitVar::SeekerDroidRangeScale => {
                    if let Some(sc) = seeker_droid_range_scale {
                        resolved_params.push((name.clone(), format!("{sc:.3}")));
                    }
                }
            }
        }
        if !resolved_params.is_empty() {
            self.apply_params(&resolved_params);
        }
    }

    /// Resolves `epp` `effAppImplicitVar_*` dynamic bindings (`KEY_FX_DYN_BIND = 64`)
    /// using actual runtime travel time, target range (in HeroEngine units), and
    /// weapon crystal color.
    pub fn apply_implicit_bindings(
        &mut self,
        bindings: &[(String, fmt_swtor::gom::epp::ImplicitVar)],
        travel_time: Option<f32>,
        target_range_he: Option<f32>,
        weapon_color: Option<&str>,
    ) {
        self.apply_implicit_bindings_full(
            bindings,
            travel_time,
            target_range_he,
            weapon_color,
            Some(1),
            None,
            None,
            Some(1),
            None,
            None,
        );
    }

    /// Applies optional `epp` `casterBone` / `targetBone` overrides to nodes
    /// whose `.fxspec` left `_fxAttachBone` blank.
    pub fn apply_bone_overrides(&mut self, caster_bone: Option<&str>, target_bone: Option<&str>) {
        let pick = |target: AttachTarget| match target {
            AttachTarget::Caster => caster_bone,
            AttachTarget::Target => target_bone,
        };
        for d in &mut self.dummies {
            if d.attach_bone.is_empty()
                && let Some(b) = pick(d.attach_target)
            {
                d.attach_bone = b.to_string();
            }
        }
        for e in &mut self.emitters {
            if e.attach_bone.is_empty()
                && let Some(b) = pick(e.attach_target)
            {
                e.attach_bone = b.to_string();
            }
        }
        for m in &mut self.models {
            if m.attach_bone.is_empty()
                && let Some(b) = pick(m.attach_target)
            {
                m.attach_bone = b.to_string();
            }
        }
        for p in &mut self.projectors {
            if p.attach_bone.is_empty()
                && let Some(b) = pick(p.attach_target)
            {
                p.attach_bone = b.to_string();
            }
        }
        for l in &mut self.lights {
            if l.attach_bone.is_empty()
                && let Some(b) = pick(l.attach_target)
            {
                l.attach_bone = b.to_string();
            }
        }
    }
}

/// Writes one play-time binding into a transformer. The transformer carries
/// its own `_fxStartIF` table, so a copy embedded in an emitter, model or
/// projector is updated through the same gate.
fn bind_transformer_fields(tr: &mut ResolvedTransformer, key: &str, secs: Option<f32>) -> usize {
    match tr.gate.bound_field(key) {
        Some("_trDuration") | Some("_fxDuration") => match secs {
            Some(d) => {
                tr.duration = d.max(0.0);
                1
            }
            None => 0,
        },
        Some("_fxStartDelay") => match secs {
            Some(d) => {
                tr.start_delay = d;
                1
            }
            None => 0,
        },
        _ => 0,
    }
}

/// As [`bind_transformer_fields`], for a transform arc.
fn bind_arc_fields(arc: &mut ResolvedArc, key: &str, secs: Option<f32>) -> usize {
    match arc.gate.bound_field(key) {
        Some("_fxDuration") | Some("_trDuration") => match secs {
            Some(d) => {
                arc.duration = d.max(0.0);
                1
            }
            None => 0,
        },
        Some("_fxStartDelay") => match secs {
            Some(d) => {
                arc.start_delay = d;
                1
            }
            None => 0,
        },
        _ => 0,
    }
}

/// Resolves an `.fxspec` name using a `read_file` callback so tests can run
/// without a full SWTOR install.
pub fn resolve_with<F>(fx_name: &str, read_file: F) -> Option<ResolvedFx>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    resolve_with_default(fx_name, AttachTarget::Caster, read_file)
}

/// Resolves an `.fxspec` name with an explicit `default_target` for nodes
/// whose `_fxAttachTo` is `DEFAULT` or `NOTHING` (e.g. `Target` for on-hit FX).
pub fn resolve_with_default<F>(
    fx_name: &str,
    default_target: AttachTarget,
    read_file: F,
) -> Option<ResolvedFx>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    resolve_with_default_params(fx_name, default_target, &[], read_file)
}

/// As [`resolve_with_default`], with the dynamic data the effect is played
/// with (see [`resolve_with_params`]).
pub fn resolve_with_default_params<F>(
    fx_name: &str,
    default_target: AttachTarget,
    params: &[(String, String)],
    mut read_file: F,
) -> Option<ResolvedFx>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let mut out = resolve_recursive(fx_name, default_target, 0, params, &mut read_file)?;
    out.apply_params(params);
    Some(out)
}

fn resolve_recursive<F>(
    fx_name: &str,
    default_target: AttachTarget,
    depth: usize,
    params: &[(String, String)],
    read_file: &mut F,
) -> Option<ResolvedFx>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    if depth > 4 {
        return None;
    }
    let path = fxspec::normalize_fx_path(
        &format!("{}{}", fx_name.trim_end_matches(".fxspec"), ".fxspec"),
        "/resources/art/fx/fxspec",
    )?;
    let bytes = read_file(&path)?;
    let xml = fxspec::read_fxspec_xml_with(&bytes, params).ok()?;
    Some(resolve_xml(fx_name, default_target, depth, &xml, read_file))
}

/// Builds a lightweight moving projectile [`ResolvedFx`] for `epp`
/// `COMMAND_KIND = 7` (`LAUNCH_PROJECTILE`) entries whose projectile name
/// (such as `"blaster_bolt"`) has no standalone `.fxspec` file.
pub fn resolve_projectile_fallback(
    kind: &str,
    source_bone: &str,
    target_bone: &str,
    speed: f32,
    arc: f32,
) -> ResolvedFx {
    let lower = kind.to_ascii_lowercase();
    let tint = if lower.contains("ice") || lower.contains("cryo") || lower.contains("ion") {
        [0.35, 0.85, 1.0, 1.0]
    } else if lower.contains("acid") || lower.contains("poison") || lower.contains("corrosive") {
        [0.45, 1.0, 0.3, 1.0]
    } else if lower.contains("force") || lower.contains("lightning") {
        [0.65, 0.5, 1.0, 1.0]
    } else {
        [1.0, 0.65, 0.25, 1.0]
    };
    let speed_m = (speed * FX_TO_METRES).clamp(10.0, 60.0);
    let mut out = ResolvedFx {
        name: format!("proj:{kind}"),
        master_name: "epp_proj_master".to_string(),
        master_timeout: 1.5,
        projectile_name: Some(kind.to_string()),
        is_blaster_bolt: lower.contains("blaster"),
        ..Default::default()
    };
    out.dummies.push(ResolvedDummy {
        place: Placement { attach: NodeRef::Caster, attach_bones: bone_list(source_bone), ..Placement::default() },
        gate: fxspec::StartGate::default(),
        name: "epp_proj".to_string(),
        owner_name: "epp_proj_master".to_string(),
        attach_target: AttachTarget::Caster,
        attach_bone: source_bone.to_string(),
        attach_to_node: None,
        start_loc: AttachTarget::Caster,
        start_loc_node: None,
        target_node: "TARGET".to_string(),
        target_bone: target_bone.to_string(),
        speed: speed_m,
        tolerance: 0.15,
        move_speed: [0.0; 3],
        move_mode_none: [false; 3],
        move_modes: [FollowAxisMode::VelocityFollow; 3],
        max_drift_distance: [0.0; 3],
        drift_min: [0.0; 3],
        drift_max: [0.0; 3],
        rotation_mode_none: false,
        rot_modes: [FollowAxisMode::VelocityFollow; 3],
        velocity_curve: None,
        velocity_curves: [None; 3],
        velocity_curve_radius: 0.0,
        velocity_curve_radii: [0.0; 3],
        rotation_speed: 0.0,
        offset: [0.0; 3],
        rotation: [0.0; 3],
        scale: [1.0; 3],
        facing: true,
        when_to_start: FxTrigger::OnFxStart,
        start_fx_name: "epp_proj_master".to_string(),
        start_delay: 0.0,
        when_to_stop: FxTrigger::OnTargetComplete,
        stop_fx_name: "epp_proj".to_string(),
        stop_delay: 0.0,
        start_tick: 0,
        stop_tick: 0,
    });
    if arc > 0.01 {
        out.arcs.push(ResolvedArc {
            gate: fxspec::StartGate::default(),
            name: "epp_proj_arc".to_string(),
            owner_name: "epp_proj_master".to_string(),
            asset_name: "epp_proj".to_string(),
            when_to_start: FxTrigger::OnFxStart,
            start_fx_name: "epp_proj".to_string(),
            start_delay: 0.0,
            duration: (12.0 / speed_m).clamp(0.15, 1.2),
            target_loc: AttachTarget::Target,
            target_loc_node: None,
            target_loc_bone: target_bone.to_string(),
            target_offset: [0.0; 3],
            arc_size: (arc * FX_TO_METRES).clamp(0.3, 4.0),
            rotate_with_arc: true,
        });
    }
    out.emitters.push(ResolvedEmitter {
        tree: None,
        particle_fx: None,
        particle_model_materials: Vec::new(),
        tint: [1.0; 4],
        place: Placement { attach: NodeRef::Node("epp_proj".to_string()), ..Placement::default() },
        gate: fxspec::StartGate::default(),
        name: "epp_proj_glow".to_string(),
        owner_name: "epp_proj_master".to_string(),
        attach_target: AttachTarget::Caster,
        attach_bone: source_bone.to_string(),
        attach_to_node: Some("epp_proj".to_string()),
        when_to_start: FxTrigger::OnFxStart,
        start_fx_name: "epp_proj".to_string(),
        when_to_stop: FxTrigger::OnTargetComplete,
        stop_fx_name: "epp_proj".to_string(),
        how_to_stop: String::new(),
        start_delay: 0.0,
        stop_delay: 0.0,
        start_tick: 0,
        stop_tick: 0,
        on_fx_start: true,
        speed: 0.0,
        target_node: String::new(),
        target_bone: String::new(),
        offset: [0.0; 3],
        local_offset: [0.0; 3],
        rotation: [0.0; 3],
        local_rotation: [0.0; 3],
        scale: [1.0; 3],
        offset_scale_influence: 1.0,
        uniform_offset_scale: false,
        use_body_type_scale: false,
        use_group_scale: true,
        facing: false,
        link_children: true,
        count: 1,
        count_range: Range::fixed(1.0),
        max_active_emissions: 1000,
        emit_frequency: 0.04,
        lifespan: 0.14,
        lifespan_range: Range::fixed(0.14),
        lifespan_unmodified: 0.14,
        lifespan_range_unmodified: Range::fixed(0.14),
        lifespan_modifier: 1.0,
        trail_decay_modifier: 1.0,
        texture: Some("/resources/art/fx/texture/glow/bw_flare_gray.dds".to_string()),
        mask_texture: None,
        source_blend: 5,
        dest_blend: 2,
        additive: true,
        src_one: true,
        lie_flat: false,
        orientation: OrientationAxis::Xyz,
        align_to_trajectory: false,
        initial_rot_2d: 0.0,
        initial_rot_2d_range: Range::fixed(0.0),
        delta_rot_2d: 0.0,
        delta_rot_2d_range: Range::fixed(0.0),
        size: Curve {
            keys: vec![
                Keyframe {
                    t: 0.0,
                    value: 1.0,
                    interp: Interp::Linear,
                },
                Keyframe {
                    t: 1.0,
                    value: 0.2,
                    interp: Interp::Linear,
                },
            ],
            loop_mode: fxspec::CurveLoopMode::Once,
            cycle_duration: None,
        },
        base_scale: [1.0, 1.0],
        x_scale: Curve::constant(0.035),
        y_scale: Curve::constant(0.035),
        has_x_scale: true,
        has_y_scale: true,
        color: Curve::constant(tint),
        emitter_use_hue: false,
        use_particle_hueing: false,
        hue_ramp: None,
        particle_hues: [
            [0.0, 0.0, 0.0, 0.0],
            [0.25, 0.25, 0.25, 0.25],
            [0.5, 0.5, 0.5, 0.5],
            [0.75, 0.75, 0.75, 0.75],
        ],
        bloom_mode: 2,
        bloom_boost: 1.6,
        weapon_color_textures: Vec::new(),
        use_chase_target: false,
        fast: false,
        fast_grass: false,
        run_up_cycles: 0,
        area_guid: String::new(),
        folder: String::new(),
        prt_name: String::new(),
        trajectory: [0.0; 3],
        trajectory_range: [Range::fixed(0.0); 3],
        trajectory_curve: None,
        motion: None,
        buoyancy: 0.0,
        buoyancy_curve: Curve::constant(1.0),
        drag: 0.0,
        drag_curve: Curve::constant(0.0),
        attractor_position: [0.0; 3],
        attractor_strength: 0.0,
        collide_with_attractor: false,
        texture2_anim_blend: false,
        number_to_plant: 0,
        wind_color_variation: 80.0,
        color_influence: 1.0,
        min_emit_alpha: 0.0,
        max_emit_alpha: 1.0,
        suppression: 0.0,
        emit_at_death_tree: None,
        do_child_emitter: false,
        shape: EmitterShape::Point,
        emitter_radius: [0.0; 3],
        within_radius: false,
        capsule_pos_z_radius: 0.0,
        capsule_neg_z_radius: 0.0,
        capsule_dome_amount: 1.0,
        shell_thickness: 1.0,
        spray_angle: 30.0,
        initial_speed: 0.0,
        initial_speed_range: Range::fixed(0.0),
        lock_rotation: false,
        link_to_camera: false,
        align_to_normal: false,
        run_up: false,
        sub_frame_dist: false,
        min_particles_per_meter: 0.0,
        children_inherit_momentum: false,
        resize_each_update: true,
        scale_each_update: true,
        distance_scale_adj: 1.0,
        scale_clamp_distance: 0.0,
        distance_rate_adj: 1.0,
        update_rate_mult: 1.0,
        use_lighting: false,
        light_multiplier: 1.0,
        normal_curvature: 0.0,
        fog_enabled: true,
        sort: true,
        slow_z_sort: false,
        is_sortable: false,
        blur_factor: 0.0,
        alpha_test_ref: None,
        alpha_threshold_range: 0.1,
        alpha_ref_uses_emitter_lifespan: false,
        wind_multiplier: 1.0,
        reflect: false,
        texture2_atlassed: false,
        weapon_color_texture_nums: Vec::new(),
        grid: [1, 1],
        texture_number: 0,
        start_frame: 0.0,
        random_start_frame: false,
        frame_move_dir: 0,
        anim_speed: 0.0,
        u_pivot_offset: 0.0,
        v_pivot_offset: 0.0,
        u_pivot_curve: Curve::constant(0.0),
        v_pivot_curve: Curve::constant(0.0),
        hide_on_stop: false,
        animated_tint: None,
        do_trail: false,
        do_secondary_trail: false,
        trail_texture: None,
        weapon_color_trail_textures: Vec::new(),
        trail_decay: 0.2,
        trail_add_rate: 0.0,
        trail_color: tint,
        trail_color_tail: tint,
        trail_width: 0.12,
        secondary_trail_width: 0.0,
        trail_vertex1: None,
        trail_vertex2: None,
        secondary_trail_vertex1: None,
        secondary_trail_vertex2: None,
        soft_particle_depth: 0.0,
        soft_particle_sharpness: 0.5,
        draw_order: 0,
        depth_bias: 1.0,
        back_face: true,
        min_camera_dist: 0.0,
        max_camera_dist: 0.0,
        alpha_falloff: 0.0,
        far_alpha_falloff: 0.0,
        collision_response: CollisionResponse::None,
        group_timeout: 1.2,
        transformer: None,
    });
    out
}

/// Convenience wrapper over [`tor_vfs::Install`].
pub fn resolve(install: &tor_vfs::Install, fx_name: &str, on_hit: bool) -> Option<ResolvedFx> {
    resolve_with_params(install, fx_name, on_hit, &[])
}

/// As [`resolve`], with the dynamic data the effect is played with. `@`
/// bindings are written into the fields their nodes name before the file is
/// read, and the other pairs become the effect's condition values. Effects
/// that this one spawns are resolved without the data. (Inferred: the client
/// path that passes dynamic data to spawned effects has not been read.)
pub fn resolve_with_params(
    install: &tor_vfs::Install,
    fx_name: &str,
    on_hit: bool,
    params: &[(String, String)],
) -> Option<ResolvedFx> {
    resolve_with_hue(install, fx_name, on_hit, params, None)
}

/// As [`resolve_with_params`], applying an optional `fxhuecolors.tbl` gradient
/// to every emitter, light, and lightning node with `_fxUseHue = true`.
pub fn resolve_with_hue(
    install: &tor_vfs::Install,
    fx_name: &str,
    on_hit: bool,
    params: &[(String, String)],
    hue: Option<&Curve<[f32; 4]>>,
) -> Option<ResolvedFx> {
    let base = fx_name.rsplit('/').next().unwrap_or(fx_name);
    if base.starts_with("audio_") {
        return None;
    }
    let default_target = if on_hit {
        AttachTarget::Target
    } else {
        AttachTarget::Caster
    };
    let mut read_file = |path: &str| {
        install
            .read(path)
            .and_then(Result::ok)
            .map(|c| c.into_owned())
    };
    let mut out = resolve_recursive(fx_name, default_target, 0, params, &mut read_file)?;
    out.apply_params(params);
    if let Some(curve) = hue {
        out.apply_hue(curve);
    }
    Some(out)
}

/// A sound dummy (an effect named `audio_…`) resolved as an effect with
/// only its sound nodes. Its sounds start when it starts and stop when it
/// ends, like any effect's. The dummy's node binds `@audio` to its resource
/// (a start event, or a start and stop pair) and `@audiostartdelay` and
/// `@audiostopdelay` to its delays, so the bindings give the event. A dummy
/// whose node takes no binding still plays the `@audio` event, with plain
/// settings.
pub fn resolve_sound_dummy(
    install: &tor_vfs::Install,
    fx_name: &str,
    on_hit: bool,
    params: &[(String, String)],
) -> Option<ResolvedFx> {
    let default_target = if on_hit {
        AttachTarget::Target
    } else {
        AttachTarget::Caster
    };
    let mut read_file = |path: &str| {
        install
            .read(path)
            .and_then(Result::ok)
            .map(|c| c.into_owned())
    };
    let mut out = resolve_recursive(fx_name, default_target, 0, params, &mut read_file)
        .unwrap_or_else(|| ResolvedFx {
            name: fx_name.to_string(),
            ..Default::default()
        });
    let audio = params
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("@audio"))
        .map(|(_, v)| v.trim().trim_end_matches(',').trim().to_string())
        .filter(|v| !v.is_empty());
    let base = fx_name.rsplit('/').next().unwrap_or(fx_name);
    if audio.is_none() && base == fmt_swtor::gom::epp::SOUND_FX {
        // A plain sound command with no event names nothing; the dummy's own
        // list is not the sound it asked for.
        return None;
    }
    let bound = out.sounds.iter().any(|n| !n.audio_start_event.is_empty());
    if let Some(event) = audio.filter(|_| !bound) {
        let (start, stop) = match event.split_once(',') {
            Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
            None => (event.clone(), String::new()),
        };
        let mut node = out.sounds.first().cloned().unwrap_or(ResolvedSound {
            place: Placement::default(),
            name: "audio".into(),
            gate: Default::default(),
            owner_name: String::new(),
            audio_start_event: String::new(),
            audio_stop_event: String::new(),
            attach_target: default_target,
            attach_bone: String::new(),
            when_to_start: FxTrigger::OnFxStart,
            start_fx_name: String::new(),
            start_delay: 0.0,
            when_to_stop: FxTrigger::Never,
            stop_fx_name: String::new(),
            stop_delay: 0.0,
            volume: 1.0,
            is_3d: true,
            sound_size: String::new(),
            listener: String::new(),
            fade_in_length: 0.0,
            fade_out_length: 0.0,
            min_distance: 8.0,
            max_distance: 45.0,
            cutoff_distance: 55.0,
            volume_outside_cones: 1.0,
        });
        node.audio_start_event = start;
        node.audio_stop_event = stop;
        node.when_to_start = FxTrigger::OnFxStart;
        node.start_fx_name.clear();
        out.sounds = vec![node];
    }
    if out.sounds.is_empty() {
        return None;
    }
    Some(out)
}

pub const FX_TO_METRES: f32 = 10.0;

#[derive(Clone)]
struct Anchor<'a> {
    attach_to: &'a str,
    attach_bone: &'a str,
    pos: [f32; 3],
    rot: [f32; 3],
    facing: bool,
}

fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn mul_scale3(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn rotate_deg_yxz(v: [f32; 3], deg: [f32; 3]) -> [f32; 3] {
    let (rx, ry, rz) = (
        deg[0].to_radians(),
        deg[1].to_radians(),
        deg[2].to_radians(),
    );
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    // Apply Z, then X, then Y (yaw).
    let (x1, y1, z1) = (v[0] * cz - v[1] * sz, v[0] * sz + v[1] * cz, v[2]);
    let (x2, y2, z2) = (x1, y1 * cx - z1 * sx, y1 * sx + z1 * cx);
    [x2 * cy + z2 * sy, y2, -x2 * sy + z2 * cy]
}

fn resolve_chain<'a>(
    mut attach_to: &'a str,
    mut attach_bone: &'a str,
    mut pos: [f32; 3],
    mut rot: [f32; 3],
    mut facing: bool,
    anchors: &HashMap<&str, Anchor<'a>>,
    default_target: AttachTarget,
) -> (AttachTarget, String, [f32; 3], [f32; 3], bool) {
    pos = mul_scale3(pos, FX_TO_METRES);
    let mut visited = 0usize;
    while !attach_to.is_empty()
        && !attach_to.eq_ignore_ascii_case("CASTER")
        && !attach_to.eq_ignore_ascii_case("TARGET")
        && !attach_to.eq_ignore_ascii_case("DEFAULT")
        && !attach_to.eq_ignore_ascii_case("NOTHING")
        && visited < 8
    {
        if let Some(parent) = anchors.get(attach_to) {
            if attach_bone.is_empty() {
                attach_bone = parent.attach_bone;
            }
            pos = add3(
                mul_scale3(parent.pos, FX_TO_METRES),
                rotate_deg_yxz(pos, parent.rot),
            );
            rot = add3(parent.rot, rot);
            facing |= parent.facing;
            attach_to = parent.attach_to;
            visited += 1;
        } else {
            break;
        }
    }
    let target = if attach_to.eq_ignore_ascii_case("TARGET") {
        AttachTarget::Target
    } else if attach_to.eq_ignore_ascii_case("CASTER") {
        AttachTarget::Caster
    } else {
        default_target
    };
    (target, attach_bone.to_string(), pos, rot, facing)
}

fn prop<'a>(spec: &'a FxSpec, key: &str) -> Option<&'a str> {
    spec.properties
        .get(key)
        .map(String::as_str)
        .filter(|s| !s.is_empty())
}

fn parse_vec3_ranges(raw: &str) -> Option<[Range; 3]> {
    let s = raw.trim();
    let inner = s.strip_prefix('(').and_then(|v| v.strip_suffix(')'))?;
    let mut vals = [Range::fixed(0.0); 3];
    let mut idx = 0usize;
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, ch) in inner.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 && idx < 2 => {
                vals[idx] = fxspec::parse_range(&inner[start..i]).unwrap_or(Range::fixed(0.0));
                idx += 1;
                start = i + 1;
            }
            _ => {}
        }
    }
    if idx < 3 {
        vals[idx] = fxspec::parse_range(&inner[start..]).unwrap_or(Range::fixed(0.0));
    }
    Some(vals)
}

fn parse_trajectory_ranges(raw: &str) -> [Range; 3] {
    let raw_ranges = parse_vec3_ranges(raw).unwrap_or([Range::fixed(0.0); 3]);
    [
        raw_ranges[0].map(|v| (v * FX_TO_METRES).clamp(-25.0, 25.0)),
        raw_ranges[1].map(|v| (v * FX_TO_METRES).clamp(-25.0, 25.0)),
        raw_ranges[2].map(|v| (v * FX_TO_METRES).clamp(-25.0, 25.0)),
    ]
}

fn parse_trail_vertex_span(raw1: Option<&str>, raw2: Option<&str>, default_w: f32) -> f32 {
    fn parse_v(s: &str) -> Option<([f32; 3], [f32; 3])> {
        let inner = s.trim().strip_prefix('(')?.strip_suffix(')')?;
        let mut mids = [0.0f32; 3];
        let mut spans = [0.0f32; 3];
        let mut idx = 0usize;
        let mut depth = 0usize;
        let mut start = 0usize;
        for (i, ch) in inner.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => depth = depth.saturating_sub(1),
                ',' if depth == 0 && idx < 2 => {
                    if let Some(r) = fxspec::parse_range(&inner[start..i]) {
                        mids[idx] = r.midpoint();
                        spans[idx] = (r.max - r.min).abs();
                    }
                    idx += 1;
                    start = i + 1;
                }
                _ => {}
            }
        }
        if idx < 3
            && let Some(r) = fxspec::parse_range(&inner[start..])
        {
            mids[idx] = r.midpoint();
            spans[idx] = (r.max - r.min).abs();
        }
        Some((mids, spans))
    }
    match (raw1.and_then(parse_v), raw2.and_then(parse_v)) {
        (Some((m1, s1)), Some((m2, s2))) => {
            let dx = m2[0] - m1[0];
            let dy = m2[1] - m1[1];
            let dz = m2[2] - m1[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist > 1e-4 {
                (dist * FX_TO_METRES).clamp(0.04, 2.0)
            } else {
                let span = (s1[0].max(s2[0]).powi(2)
                    + s1[1].max(s2[1]).powi(2)
                    + s1[2].max(s2[2]).powi(2))
                .sqrt();
                if span > 1e-4 {
                    (span * FX_TO_METRES).clamp(0.04, 2.0)
                } else {
                    default_w
                }
            }
        }
        _ => default_w,
    }
}

fn parse_emitter_shape(raw: Option<&str>) -> EmitterShape {
    match raw.map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("Box") => EmitterShape::Box,
        Some(s) if s.eq_ignore_ascii_case("Cylinder") => EmitterShape::Cylinder,
        Some(s) if s.eq_ignore_ascii_case("Ellipsoid") => EmitterShape::Ellipsoid,
        Some(s) if s.eq_ignore_ascii_case("Spray") => EmitterShape::Spray,
        Some(s) if s.eq_ignore_ascii_case("Capsule") => EmitterShape::Capsule,
        _ => EmitterShape::Point,
    }
}

fn parse_orientation_axis(raw: Option<&str>) -> OrientationAxis {
    match raw.map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("X") || s == "2" => OrientationAxis::X,
        Some(s) if s.eq_ignore_ascii_case("Y") || s == "3" => OrientationAxis::Y,
        Some(s) if s.eq_ignore_ascii_case("Z") || s == "4" => OrientationAxis::Z,
        Some(s) if s.eq_ignore_ascii_case("NONE") || s == "5" => OrientationAxis::None,
        _ => OrientationAxis::Xyz,
    }
}

fn parse_d3d_blend(raw: Option<&str>, default: u32) -> u32 {
    let Some(s) = raw.map(str::trim) else {
        return default;
    };
    if let Ok(n) = s.parse::<u32>() {
        return n;
    }
    match s.to_ascii_uppercase().as_str() {
        "D3DBLEND_ZERO" | "ZERO" => 1,
        "D3DBLEND_ONE" | "ONE" => 2,
        "D3DBLEND_SRCCOLOR" | "SRCCOLOR" => 3,
        "D3DBLEND_INVSRCCOLOR" | "INVSRCCOLOR" => 4,
        "D3DBLEND_SRCALPHA" | "SRCALPHA" => 5,
        "D3DBLEND_INVSRCALPHA" | "INVSRCALPHA" => 6,
        "D3DBLEND_DESTALPHA" | "DESTALPHA" => 7,
        "D3DBLEND_INVDESTALPHA" | "INVDESTALPHA" => 8,
        "D3DBLEND_DESTCOLOR" | "DESTCOLOR" => 9,
        "D3DBLEND_INVDESTCOLOR" | "INVDESTCOLOR" => 10,
        "D3DBLEND_SRCALPHASAT" | "SRCALPHASAT" => 11,
        _ => default,
    }
}

fn resolve_transformer(tr: &fxspec::FxTransformer) -> ResolvedTransformer {
    let forward_curve = parse_transform_curve(&tr.curve_type);
    let reverse_curve = if tr.use_one_reverse_curve && !tr.reverse_curve_type.trim().is_empty() {
        Some(parse_transform_curve(&tr.reverse_curve_type))
    } else {
        None
    };
    let parse3 = |arr: &[String; 3]| -> [TransformCurve; 3] {
        [
            parse_transform_curve(&arr[0]),
            parse_transform_curve(&arr[1]),
            parse_transform_curve(&arr[2]),
        ]
    };
    let (pos_curves, rot_curves, scale_curves) = if !tr.use_one_curve_type {
        (
            Some(parse3(&tr.curve_pos)),
            Some(parse3(&tr.curve_rot)),
            Some(parse3(&tr.curve_scale)),
        )
    } else {
        (None, None, None)
    };
    let (rev_pos_curves, rev_rot_curves, rev_scale_curves) = if !tr.apply_reverse_curve_all {
        (
            Some(parse3(&tr.reverse_curve_pos)),
            Some(parse3(&tr.reverse_curve_rot)),
            Some(parse3(&tr.reverse_curve_scale)),
        )
    } else {
        (None, None, None)
    };
    ResolvedTransformer {
        gate: tr.gate.clone(),
        name: tr.name.clone(),
        owner_name: tr.owner_name.clone(),
        asset_name: tr.asset_name.clone(),
        when_to_start: parse_trigger(&tr.when_to_start),
        start_fx_name: tr.start_fx_name.clone(),
        start_delay: tr.start_delay,
        tr_delay: tr.tr_delay,
        duration: tr.duration.max(0.05),
        repeat_count: tr.repeat_count.max(1),
        reverse: tr.reverse,
        forward_curve,
        reverse_curve,
        pos_curves,
        rot_curves,
        scale_curves,
        rev_pos_curves,
        rev_rot_curves,
        rev_scale_curves,
        ignore_position: tr.ignore_position,
        use_offset_position: tr.use_offset_position,
        start_position: mul_scale3(tr.start_position, FX_TO_METRES),
        target_position: mul_scale3(tr.target_position, FX_TO_METRES),
        offset_position: mul_scale3(tr.offset_position, FX_TO_METRES),
        ignore_rotation: tr.ignore_rotation,
        use_offset_rotation: tr.use_offset_rotation,
        start_rotation: tr.start_rotation,
        target_rotation: tr.target_rotation,
        offset_rotation: tr.offset_rotation,
        ignore_scale: tr.ignore_scale,
        use_offset_scale: tr.use_offset_scale,
        start_scale: tr.start_scale,
        target_scale: tr.target_scale,
        offset_scale: tr.offset_scale,
        start_loc: tr.start_loc.clone(),
        start_loc_bone: tr.start_loc_bone.clone(),
        target_loc: tr.target_loc.clone(),
        target_loc_bone: tr.target_loc_bone.clone(),
    }
}

fn find_transformer<'a>(
    node_name: &str,
    mut attach_to: &'a str,
    anchors: &HashMap<&str, Anchor<'a>>,
    by_asset: &HashMap<&str, &fxspec::FxTransformer>,
) -> Option<ResolvedTransformer> {
    let mut tr = by_asset.get(node_name).copied();
    let mut visited = 0usize;
    while tr.is_none()
        && !attach_to.is_empty()
        && !attach_to.eq_ignore_ascii_case("CASTER")
        && !attach_to.eq_ignore_ascii_case("TARGET")
        && !attach_to.eq_ignore_ascii_case("DEFAULT")
        && !attach_to.eq_ignore_ascii_case("NOTHING")
        && visited < 8
    {
        if let Some(found) = by_asset.get(attach_to).copied() {
            tr = Some(found);
            break;
        }
        if let Some(parent) = anchors.get(attach_to) {
            attach_to = parent.attach_to;
            visited += 1;
        } else {
            break;
        }
    }
    let tr = tr?;
    if tr.when_to_start.eq_ignore_ascii_case("NEVER") {
        return None;
    }
    Some(resolve_transformer(tr))
}

fn mat_tex_path(raw: &str) -> String {
    let full = fmt_swtor::mat::full_path(raw);
    if full.starts_with('/') {
        full
    } else {
        format!("/{full}")
    }
}

fn model_materials_info<F>(gr2_path: &str, read_file: &mut F) -> Vec<ResolvedModelMaterial>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let Some(bytes) = read_file(gr2_path) else {
        return Vec::new();
    };
    let Ok(materials) = fmt_swtor::gr2::materials(&bytes) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(materials.len());
    for mat_name in &materials {
        let mat_path = fmt_swtor::mat::install_path(mat_name)
            .map(|p| format!("/{p}"))
            .unwrap_or_else(|| {
                format!(
                    "/resources/art/shaders/materials/{}.mat",
                    mat_name.trim().trim_end_matches(".mat")
                )
            });
        if let Some(mat_bytes) = read_file(&mat_path)
            && let Ok(text) = fmt_swtor::mat::decode_text(&mat_bytes)
            && let Ok(mat) = fmt_swtor::mat::Material::read(&text)
        {
            let anim_vfx = mat.anim_vfx();
            let anim_layers = mat.anim_layers();
            let anim_flipbook = mat.anim_flipbook();
            let is_fx_alpha_blend = anim_vfx.as_ref().is_some_and(|v| v.is_alpha_blend)
                || anim_layers.as_ref().is_some_and(|l| l.is_alpha_blend)
                || anim_flipbook.as_ref().is_some_and(|f| f.is_alpha_blend);
            let blend = if is_fx_alpha_blend {
                ModelBlend::AlphaBlend
            } else if mat.additive() {
                ModelBlend::Additive
            } else if matches!(mat.alpha_mode, fmt_swtor::mat::AlphaMode::Blend)
                || mat.is(&["EmissiveOnly"])
            {
                ModelBlend::AlphaBlend
            } else {
                ModelBlend::Opaque
            };
            let tex = mat
                .texture("DiffuseMap")
                .or_else(|| mat.texture("AnimatedTexture1"))
                .or_else(|| mat.emissive_map())
                .or_else(|| mat.textures().first().map(|(_, p)| *p))
                .map(mat_tex_path);
            let mask = mat
                .texture("AnimatedTexture2")
                .filter(|p| {
                    let lower = p.to_ascii_lowercase();
                    !lower.contains("defaultassets/white")
                        && !lower.contains("defaultassets\\white")
                        && !lower.contains("defaultassets/gray")
                        && !lower.contains("defaultassets\\gray")
                        && !lower.contains("defaultassets/black")
                        && !lower.contains("defaultassets\\black")
                })
                .map(mat_tex_path);
            let (tint, uv_scroll) = mat
                .anim_uv()
                .map(|a| (a.tint, a.scroll))
                .unwrap_or(([1.0, 1.0, 1.0, 1.0], [0.0, 0.0]));
            out.push(ResolvedModelMaterial {
                material_name: mat_name.trim().to_string(),
                diffuse_texture: tex,
                mask_texture: mask,
                tint,
                uv_scroll,
                blend,
                anim_vfx,
                anim_layers,
                anim_flipbook,
                hue_stops: None,
            });
        } else {
            out.push(ResolvedModelMaterial {
                material_name: mat_name.trim().to_string(),
                ..Default::default()
            });
        }
    }
    out
}

fn parse_radius_vec(spec: &FxSpec, shape: EmitterShape) -> [f32; 3] {
    if let Some(s) = prop(spec, ".EmitterRadius") {
        if let Some(v) = fxspec::parse_vec3(s) {
            return v;
        }
        if let Some(r) = fxspec::parse_range(s) {
            let v = r.midpoint().abs();
            return [v, v, v];
        }
    }
    if let Some(s) = prop(spec, ".CapsuleRadius")
        && let Some(r) = fxspec::parse_range(s)
    {
        let rad = r.midpoint().abs();
        let h = prop(spec, ".Height")
            .and_then(fxspec::parse_range)
            .map(|hr| hr.midpoint().abs())
            .unwrap_or(rad);
        let pz = prop(spec, ".PosZRadius")
            .and_then(fxspec::parse_range)
            .map(|pr| pr.midpoint().abs())
            .unwrap_or(0.0);
        let nz = prop(spec, ".NegZRadius")
            .and_then(fxspec::parse_range)
            .map(|nr| nr.midpoint().abs())
            .unwrap_or(0.0);
        let dome = prop(spec, ".DomeAmount")
            .and_then(fxspec::parse_range)
            .map(|dr| dr.midpoint().max(0.0))
            .unwrap_or(0.0);
        let z_rad = pz.max(nz).max(rad);
        return [rad, h + dome * rad, z_rad];
    }
    if let Some(v) = prop(spec, ".EllipsoidRadii").and_then(fxspec::parse_vec3) {
        return v;
    }
    if let Some(v) = prop(spec, ".BoxSize").and_then(fxspec::parse_vec3) {
        return v;
    }
    if let Some(r) = prop(spec, ".Height").and_then(fxspec::parse_range) {
        let h = r.midpoint().abs();
        return [0.0, h, 0.0];
    }
    match shape {
        EmitterShape::Box | EmitterShape::Ellipsoid => [1.0, 1.0, 1.0],
        _ => [0.0; 3],
    }
}

/// One particle file and the file its `EmitSpec` names.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleTree {
    pub path: String,
    pub spec: fmt_swtor::fxparticle::ParticleSpec,
    pub child: Option<std::sync::Arc<ParticleTree>>,
}

/// Reads a particle file and follows its `EmitSpec` chain. The chain stops at
/// a file that cannot be read, at a file already in the chain, or after 6
/// files.
pub fn read_particle_tree<F>(path: &str, read_file: &mut F) -> Option<std::sync::Arc<ParticleTree>>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    fn go<F: FnMut(&str) -> Option<Vec<u8>>>(
        path: &str,
        read_file: &mut F,
        seen: &mut Vec<String>,
    ) -> Option<std::sync::Arc<ParticleTree>> {
        let norm = fxspec::normalize_fx_path(path, "/resources/art/fx/particles")?;
        if seen.len() >= 6 || seen.contains(&norm) {
            return None;
        }
        seen.push(norm.clone());
        let bytes = read_file(&norm)?;
        let file = fxspec::read(&bytes).ok()?;
        let spec = fmt_swtor::fxparticle::ParticleSpec::from_properties(&file.properties);
        let child = match (&spec.particle_type, &spec.emit_spec) {
            (fmt_swtor::fxparticle::ParticleType::BasicEmitter, Some(next)) => go(next, read_file, seen),
            _ => None,
        };
        Some(std::sync::Arc::new(ParticleTree { path: norm, spec, child }))
    }
    go(path, read_file, &mut Vec::new())
}

fn read_prt<F>(path: &str, read_file: &mut F) -> Option<FxSpec>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let norm = fxspec::normalize_fx_path(path, "/resources/art/fx/particles")?;
    let bytes = read_file(&norm)?;
    fxspec::read(&bytes).ok()
}

fn resolve_xml<F>(
    fx_name: &str,
    default_target: AttachTarget,
    depth: usize,
    xml: &FxSpecXml,
    read_file: &mut F,
) -> ResolvedFx
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let mut anchors: HashMap<&str, Anchor<'_>> = HashMap::new();
    for e in &xml.emitters {
        if !e.name.is_empty() {
            anchors.insert(
                e.name.as_str(),
                Anchor {
                    attach_to: e.attach_to.as_str(),
                    attach_bone: e.attach_bone.as_str(),
                    pos: add3(add3(e.attach_position, e.offset), e.start_loc_offset),
                    rot: add3(e.attach_rotation, e.rotation),
                    facing: e.facing,
                },
            );
        }
    }
    for m in &xml.models {
        if !m.name.is_empty() {
            anchors.insert(
                m.name.as_str(),
                Anchor {
                    attach_to: m.attach_to.as_str(),
                    attach_bone: m.attach_bone.as_str(),
                    pos: add3(add3(m.attach_position, m.offset), m.start_loc_offset),
                    rot: add3(m.attach_rotation, m.rotation),
                    facing: false,
                },
            );
        }
    }

    let group_modes: HashMap<&str, fxspec::MultiTargetBehavior> = xml
        .groups
        .iter()
        .filter(|g| !g.name.is_empty())
        .map(|g| (g.name.as_str(), g.multi_target_mode()))
        .collect();
    let group_timeouts: HashMap<&str, f32> = xml
        .groups
        .iter()
        .filter(|g| !g.name.is_empty() && g.time_out > 0.0)
        .map(|g| (g.name.as_str(), g.time_out))
        .collect();
    let transformers_by_asset: HashMap<&str, &fxspec::FxTransformer> = xml
        .transformers
        .iter()
        .filter(|t| !t.asset_name.is_empty() && !t.when_to_start.eq_ignore_ascii_case("NEVER"))
        .map(|t| (t.asset_name.as_str(), t))
        .collect();
    let arcs_by_asset: HashMap<&str, &fxspec::FxTransformArc> = xml
        .arcs
        .iter()
        .filter(|a| !a.asset_name.is_empty() && !a.when_to_start.eq_ignore_ascii_case("NEVER"))
        .map(|a| (a.asset_name.as_str(), a))
        .collect();

    let master_timer_type = parse_timer_type(&xml.master_timer_type);
    let mut out = ResolvedFx {
        name: fx_name.to_string(),
        display_name: xml.display_name.clone(),
        master_name: xml.master_name.clone(),
        master_timeout: xml.master_timeout,
        master_timeout_authored: xml.master_timeout,
        master_when_to_stop: Some(parse_stop_trigger(&xml.master_when_to_stop))
            .filter(|t| *t != FxTrigger::Never),
        master_stop_fx_name: xml.master_stop_fx_name.clone(),
        master_stop_delay: xml.master_stop_delay.max(0.0),
        master_stop_tick: xml.master_stop_tick,
        master_timer_type,
        master_fire_rate: xml.master_fire_rate,
        master_clone_start_delay: xml.master_clone_start_delay,
        master_clone_start_method: xml.master_clone_start_method.clone(),
        chained_multi_target: xml.master_multi_target_chained,
        master_critical: xml.master_critical,
        multi_target_mode: xml.multi_target_mode(),
        ..Default::default()
    };

    for g in &xml.groups {
        out.groups.push(ResolvedGroup {
            gate: g.gate.clone(),
            name: g.name.clone(),
            owner_name: g.owner_name.clone(),
            when_to_start: parse_trigger(&g.when_to_start),
            start_fx_name: g.start_fx_name.clone(),
            start_delay: g.start_delay,
            when_to_stop: parse_stop_trigger(&g.when_to_stop),
            stop_fx_name: g.stop_fx_name.clone(),
            stop_delay: g.stop_delay,
            start_tick: g.start_tick,
            stop_tick: g.stop_tick,
            time_out: g.time_out,
            fire_rate: g.fire_rate,
            timer_type: parse_timer_type(&g.timer_type),
            multi_target_mode: g.multi_target_mode(),
        });
    }

    for t in &xml.transformers {
        let trig = parse_trigger(&t.when_to_start);
        if trig != FxTrigger::Never {
            out.transformers.push(resolve_transformer(t));
        }
    }

    let resolve_arc_entry = |a: &fxspec::FxTransformArc| -> ResolvedArc {
        let target_loc = if a.target_loc.eq_ignore_ascii_case("CASTER") {
            AttachTarget::Caster
        } else {
            AttachTarget::Target
        };
        ResolvedArc {
            gate: a.gate.clone(),
            name: a.name.clone(),
            owner_name: a.owner_name.clone(),
            asset_name: a.asset_name.clone(),
            when_to_start: parse_trigger(&a.when_to_start),
            start_fx_name: a.start_fx_name.clone(),
            start_delay: a.start_delay,
            duration: a.duration.max(0.05),
            target_loc,
            target_loc_node: internal_attach_node(&a.target_loc),
            target_loc_bone: a.target_loc_bone.clone(),
            target_offset: mul_scale3(a.target_offset, FX_TO_METRES),
            arc_size: a.arc_size * FX_TO_METRES,
            rotate_with_arc: a.rotate_with_arc,
        }
    };

    for a in &xml.arcs {
        let trig = parse_trigger(&a.when_to_start);
        if trig != FxTrigger::Never {
            out.arcs.push(resolve_arc_entry(a));
        }
    }

    for att in &xml.attachers {
        let trig = parse_trigger(&att.when_to_start);
        if trig != FxTrigger::Never && !att.attach_this.is_empty() {
            out.attachers.push(ResolvedAttacher {
                gate: att.gate.clone(),
                name: att.name.clone(),
                owner_name: att.owner_name.clone(),
                attach_this: att.attach_this.clone(),
                attach_to: att.attach_to.clone(),
                attach_bone: att.attach_bone.clone(),
                when_to_start: trig,
                start_fx_name: att.start_fx_name.clone(),
                start_delay: att.start_delay + att.attach_delay,
                attach_position: mul_scale3(att.attach_position, FX_TO_METRES),
                attach_rotation: att.attach_rotation,
                attach_relative: att.attach_relative,
            });
        }
    }

    for mf in &xml.model_faders {
        let trig = parse_trigger(&mf.when_to_start);
        if trig != FxTrigger::Never && !mf.asset_name.is_empty() {
            out.model_faders.push(ResolvedModelFader {
                gate: mf.gate.clone(),
                name: mf.name.clone(),
                owner_name: mf.owner_name.clone(),
                asset_name: mf.asset_name.clone(),
                when_to_start: trig,
                start_fx_name: mf.start_fx_name.clone(),
                start_delay: mf.start_delay + mf.mf_delay,
                duration: mf.duration.max(0.05),
                start: mf.start,
                target: mf.target,
                repeat_count: mf.repeat_count.max(1),
                reverse: mf.reverse,
                curve: parse_transform_curve(&mf.curve_type),
                reverse_curve: (!mf.reverse_curve_type.trim().is_empty())
                    .then(|| parse_transform_curve(&mf.reverse_curve_type)),
            });
        }
    }

    for e in &xml.emitters {
        let base_res = e.resource.rsplit(['/', '\\']).next().unwrap_or(&e.resource);
        let raw_local_pos = mul_scale3(
            add3(add3(e.attach_position, e.offset), e.start_loc_offset),
            FX_TO_METRES,
        );
        let raw_local_rot = add3(e.attach_rotation, e.rotation);
        let (attach_target, attach_bone, chained_offset, chained_rot, facing) = resolve_chain(
            &e.attach_to,
            &e.attach_bone,
            add3(add3(e.attach_position, e.offset), e.start_loc_offset),
            raw_local_rot,
            e.facing,
            &anchors,
            default_target,
        );
        let attach_to_node = internal_attach_node(&e.attach_to);
        let when_to_start = parse_trigger(&e.when_to_start);
        let when_to_stop = parse_stop_trigger(&e.when_to_stop);

        let emitter_prt = if base_res.is_empty()
            || base_res
                .to_ascii_lowercase()
                .starts_with("fxtemplate_dummy")
        {
            None
        } else {
            read_prt(&e.resource, read_file)
        };
        let is_empty_dummy_prt = emitter_prt.as_ref().is_some_and(|p| {
            let is_basic_emitter =
                prop(p, ".ParticleType").is_some_and(|t| t.eq_ignore_ascii_case("BASIC_EMITTER"));
            let has_emit = prop(p, ".EmitSpec").is_some_and(|s| !s.trim().is_empty());
            let has_fx = prop(p, ".EmitFXSpec").is_some_and(|s| !s.trim().is_empty());
            let has_tex = prop(p, ".TextureName").is_some_and(|s| !s.trim().is_empty());
            let has_mesh = prop(p, ".MeshName").is_some_and(|s| !s.trim().is_empty())
                || prop(p, ".GrannyFileName").is_some_and(|s| !s.trim().is_empty());
            let has_trail = prop(p, ".DoTrail").is_some_and(|s| s.eq_ignore_ascii_case("true"));
            let has_wtex = prop(p, ".SpecifyTexturePerWeaponColor")
                .is_some_and(|s| s.eq_ignore_ascii_case("true"));
            is_basic_emitter
                && !has_emit
                && !has_fx
                && !has_tex
                && !has_mesh
                && !has_trail
                && !has_wtex
        });
        let is_dummy = base_res
            .to_ascii_lowercase()
            .starts_with("fxtemplate_dummy")
            || is_empty_dummy_prt
            || emitter_prt
                .as_ref()
                .and_then(|p| prop(p, ".ParticleType"))
                .is_some_and(|t| t.eq_ignore_ascii_case("DUMMY_EMITTER"));
        if is_dummy {
            if !e.name.is_empty() {
                let start_loc_node = internal_attach_node(&e.start_loc);
                let start_loc = if e.start_loc.eq_ignore_ascii_case("TARGET") {
                    AttachTarget::Target
                } else if e.start_loc.eq_ignore_ascii_case("CASTER") {
                    AttachTarget::Caster
                } else {
                    attach_target
                };
                let dummy_offset =
                    if e.attach_to.eq_ignore_ascii_case("NOTHING") && start_loc_node.is_some() {
                        mul_scale3(e.start_loc_offset, FX_TO_METRES)
                    } else if attach_to_node.is_some() {
                        mul_scale3(add3(e.attach_position, e.offset), FX_TO_METRES)
                    } else {
                        raw_local_pos
                    };
                out.dummies.push(ResolvedDummy {
                    place: Placement::from_node(&e.placement, true),
                    gate: e.gate.clone(),
                    name: e.name.clone(),
                    owner_name: e.owner_name.clone(),
                    attach_target,
                    attach_bone,
                    attach_to_node,
                    start_loc,
                    start_loc_node,
                    target_node: e.target_name.clone(),
                    target_bone: e.target_bone_name.clone(),
                    speed: e.speed * FX_TO_METRES,
                    tolerance: (e.tolerance * FX_TO_METRES).max(0.15),
                    move_speed: [0.0; 3],
                    move_mode_none: [false; 3],
                    move_modes: [FollowAxisMode::VelocityFollow; 3],
                    max_drift_distance: [0.0; 3],
                    drift_min: [0.0; 3],
                    drift_max: [0.0; 3],
                    rotation_mode_none: false,
                    rot_modes: [FollowAxisMode::VelocityFollow; 3],
                    velocity_curve: None,
                    velocity_curves: [None; 3],
                    velocity_curve_radius: 0.0,
                    velocity_curve_radii: [0.0; 3],
                    rotation_speed: 0.0,
                    offset: dummy_offset,
                    rotation: raw_local_rot,
                    scale: e.scale,
                    facing: e.facing,
                    when_to_start,
                    start_fx_name: e.start_fx_name.clone(),
                    start_delay: e.start_delay,
                    when_to_stop,
                    stop_fx_name: e.stop_fx_name.clone(),
                    stop_delay: e.stop_delay,
                    start_tick: e.start_tick,
                    stop_tick: e.stop_tick,
                });
            }
            continue;
        }
        let Some(emitter_prt) = emitter_prt else {
            continue;
        };
        let tree = read_particle_tree(&e.resource, read_file);
        let mut particle_fx = None;
        let mut particle_model_materials = Vec::new();
        if let Some(t) = tree.as_ref().and_then(|t| t.child.as_ref()) {
            if let Some(sub) = t.spec.emit_fx_spec.as_deref()
                && t.spec.particle_type == fmt_swtor::fxparticle::ParticleType::FxSpec
            {
                particle_fx = resolve_recursive(sub, attach_target, depth + 1, &[], read_file).map(std::sync::Arc::new);
            }
            if let Some(g) = t.spec.granny_file.as_deref()
                && t.spec.particle_type == fmt_swtor::fxparticle::ParticleType::Granny
                && let Some(norm) = fxspec::normalize_fx_path(g, "/resources")
            {
                particle_model_materials = model_materials_info(&norm, read_file);
            }
        }

        let mut leaf_prt = emitter_prt.clone();
        for _ in 0..4 {
            let Some(next_path) = prop(&leaf_prt, ".EmitSpec") else {
                break;
            };
            let Some(next_prt) = read_prt(next_path, read_file) else {
                break;
            };
            leaf_prt = next_prt;
        }
        let particle = &leaf_prt;


        let count_range = prop(&emitter_prt, ".NumberToEmit")
            .and_then(fxspec::parse_range)
            .map(|r| r.map(|v| v.max(1.0)))
            .unwrap_or(Range::fixed(1.0));
        let count = count_range.midpoint().round().max(1.0) as u32;
        let max_active_emissions = prop(&emitter_prt, ".MaxActiveEmissions")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1000);
        let emit_frequency = prop(&emitter_prt, ".EmitFrequency")
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint().max(0.0))
            .unwrap_or(-1.0);
        let lifespan_range_raw = prop(particle, ".LifeSpan")
            .and_then(fxspec::parse_range)
            .map(|r| r.map(|v| v.max(0.0)))
            .unwrap_or(Range::fixed(0.0));
        let lifespan = lifespan_range_raw.midpoint();

        let specify_weapon_tex = prop(particle, ".SpecifyTexturePerWeaponColor")
            .or_else(|| prop(&emitter_prt, ".SpecifyTexturePerWeaponColor"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let mut weapon_color_textures = Vec::new();
        if specify_weapon_tex {
            for (color_name, key) in [
                ("red", ".Texture_Red"),
                ("orange", ".Texture_Orange"),
                ("yellow", ".Texture_Yellow"),
                ("green", ".Texture_Green"),
                ("blue", ".Texture_Blue"),
                ("purple", ".Texture_Purple"),
                ("white", ".Texture_White"),
            ] {
                if let Some(p) = prop(particle, key)
                    .and_then(|s| fxspec::normalize_fx_path(s, "/resources/art/fx/texture"))
                {
                    weapon_color_textures.push((color_name.to_string(), p));
                }
            }
        }
        let texture = prop(particle, ".TextureName")
            .and_then(|s| fxspec::normalize_fx_path(s, "/resources/art/fx/texture"))
            .or_else(|| {
                weapon_color_textures
                    .iter()
                    .find(|(k, _)| k == "white" || k == "blue")
                    .or_else(|| weapon_color_textures.first())
                    .map(|(_, p)| p.clone())
            });
        let mask_texture = prop(particle, ".TextureName2")
            .filter(|s| {
                let lower = s.to_ascii_lowercase();
                !lower.is_empty()
                    && !lower.contains("defaultassets/white")
                    && !lower.contains("defaultassets\\white")
                    && !lower.contains("defaultassets/gray")
                    && !lower.contains("defaultassets\\gray")
                    && !lower.contains("defaultassets/black")
                    && !lower.contains("defaultassets\\black")
            })
            .and_then(|s| fxspec::normalize_fx_path(s, "/resources/art/fx/texture"));
        let source_blend = parse_d3d_blend(prop(particle, ".SourceBlend"), 5);
        let dest_blend = parse_d3d_blend(prop(particle, ".DestBlend"), 2);
        let additive = dest_blend == 2;
        let src_one = source_blend == 2;
        let lie_flat = prop(particle, ".LieFlat").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let orientation = parse_orientation_axis(prop(particle, ".OrientationAxis"));
        let align_to_trajectory =
            prop(particle, ".AlignToTrajectory").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let link_children = prop(&emitter_prt, ".LinkChildren")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
            || e.attach_relative;
        let initial_rot_2d_range = prop(&emitter_prt, ".InitialRotation2D")
            .or_else(|| prop(particle, ".InitialRotation2D"))
            .and_then(fxspec::parse_range)
            .map(|r| r.map(f32::to_radians))
            .unwrap_or(Range::fixed(0.0));
        let initial_rot_2d = initial_rot_2d_range.midpoint();
        // `.DeltaRotation2D` is authored in radians/sec (e.g. `<-1,1,0.5,0>`, `<-2,2,0.5,0>`).
        let delta_rot_2d_range = prop(particle, ".DeltaRotation2D")
            .and_then(fxspec::parse_range)
            .unwrap_or(Range::fixed(0.0));
        let delta_rot_2d = delta_rot_2d_range.midpoint();

        let size = prop(particle, ".Size2D")
            .and_then(fxspec::parse_scalar_curve)
            .unwrap_or_else(|| Curve::constant(1.0));
        let x_scale_opt = prop(particle, ".XScale2D").and_then(fxspec::parse_scalar_curve);
        let y_scale_opt = prop(particle, ".YScale2D").and_then(fxspec::parse_scalar_curve);
        let has_x_scale = x_scale_opt.is_some();
        let has_y_scale = y_scale_opt.is_some();
        let (x_scale, y_scale) = match (x_scale_opt, y_scale_opt) {
            (Some(x), Some(y)) => (x, y),
            _ => (Curve::constant(1.0), Curve::constant(1.0)),
        };

        let emitter_use_hue = e.use_hue.unwrap_or(false);
        let use_particle_hueing =
            prop(particle, ".UseParticleHueing").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let hue_ramp = if use_particle_hueing {
            prop(particle, ".ParticleHueColors").and_then(fxspec::parse_color_curve)
        } else {
            None
        };
        let mut color = prop(particle, ".DiffuseColor")
            .and_then(fxspec::parse_color_curve)
            .unwrap_or_else(|| Curve::constant([1.0, 1.0, 1.0, 1.0]));
        if let Some(tint) = e.tint_color {
            for k in &mut color.keys {
                k.value = [
                    k.value[0] * tint[0],
                    k.value[1] * tint[1],
                    k.value[2] * tint[2],
                    k.value[3] * tint[3],
                ];
            }
        }
        let animated_tint =
            prop(particle, ".AnimatedTintColor").and_then(fxspec::parse_color_curve);

        let particle_hues = [
            prop(particle, ".ParticleHue0")
                .and_then(fxspec::parse_color)
                .unwrap_or([0.0, 0.0, 0.0, 0.0]),
            prop(particle, ".ParticleHue1")
                .and_then(fxspec::parse_color)
                .unwrap_or([0.25, 0.25, 0.25, 0.25]),
            prop(particle, ".ParticleHue2")
                .and_then(fxspec::parse_color)
                .unwrap_or([0.5, 0.5, 0.5, 0.5]),
            prop(particle, ".ParticleHue3")
                .and_then(fxspec::parse_color)
                .unwrap_or([0.75, 0.75, 0.75, 0.75]),
        ];
        let bloom_mode = match prop(particle, ".BloomMode")
            .map(str::trim)
            .map(str::to_ascii_uppercase)
            .as_deref()
        {
            Some("NONE" | "0") => 0,
            Some("LOW" | "1") => 1,
            Some("MEDIUM" | "2") | None => 2,
            Some("HIGH" | "3") => 3,
            Some("GLOWONLY" | "4") => 4,
            Some("FULLBASE_MEDIUM" | "5") => 5,
            Some(_) => 2,
        };
        let bloom_boost = match bloom_mode {
            4 => 2.0,
            3 => 1.75,
            5 => 1.45,
            2 => 1.25,
            1 => 1.1,
            _ => 1.0,
        };
        let use_chase_target = prop(particle, ".UseChaseTarget")
            .or_else(|| prop(&emitter_prt, ".UseChaseTarget"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let fast = prop(particle, ".Fast")
            .or_else(|| prop(&emitter_prt, ".Fast"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let fast_grass = prop(particle, ".FastGrass")
            .or_else(|| prop(&emitter_prt, ".FastGrass"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let run_up_cycles = prop(&emitter_prt, ".RunUpCycles")
            .or_else(|| prop(particle, ".RunUpCycles"))
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        let area_guid = prop(&emitter_prt, ".AreaGUID")
            .or_else(|| prop(particle, ".AreaGUID"))
            .unwrap_or("")
            .trim()
            .to_string();
        let folder = prop(&emitter_prt, ".Folder")
            .or_else(|| prop(particle, ".Folder"))
            .unwrap_or("")
            .trim()
            .to_string();
        let prt_name = prop(&emitter_prt, ".Name")
            .or_else(|| prop(particle, ".Name"))
            .unwrap_or("")
            .trim()
            .to_string();

        let trajectory_range = prop(particle, ".Trajectory")
            .map(parse_trajectory_ranges)
            .unwrap_or([Range::fixed(0.0); 3]);
        let trajectory = [
            trajectory_range[0].midpoint(),
            trajectory_range[1].midpoint(),
            trajectory_range[2].midpoint(),
        ];
        let trajectory_curve = prop(particle, ".Trajectory").and_then(fxspec::parse_vec3_curve);
        let motion = prop(particle, ".Motion").and_then(|s| {
            fxspec::parse_vec3_curve(s).or_else(|| fxspec::parse_vec3(s).map(Curve::constant))
        });
        // Buoyancy neutral is 1.0: vertical accel is (1.0 - buoyancy(age, lifespan)) * (-5.0 m/s²).
        let buoyancy_curve = prop(particle, ".Buoyancy")
            .and_then(|s| {
                fxspec::parse_scalar_curve(s)
                    .or_else(|| fxspec::parse_range(s).map(|r| Curve::constant(r.midpoint())))
            })
            .unwrap_or_else(|| Curve::constant(1.0));
        let buoyancy = ((buoyancy_curve.sample(0.0) - 1.0) * 5.0).clamp(-30.0, 30.0);
        let drag_curve = prop(particle, ".Drag")
            .and_then(|s| {
                fxspec::parse_scalar_curve(s)
                    .or_else(|| fxspec::parse_range(s).map(|r| Curve::constant(r.midpoint())))
            })
            .unwrap_or_else(|| Curve::constant(0.0));
        let drag = drag_curve.sample(0.0).clamp(0.0, 1.0);
        let texture2_anim_blend =
            prop(particle, ".Texture2AnimBlend").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let number_to_plant = prop(&emitter_prt, ".NumberToPlant")
            .or_else(|| prop(particle, ".NumberToPlant"))
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        let wind_color_variation = prop(particle, ".WindColorVariation")
            .and_then(|s| s.trim().parse::<f32>().ok())
            .unwrap_or(80.0);
        let color_influence = prop(particle, ".ColorInfluence")
            .and_then(|s| s.trim().parse::<f32>().ok())
            .unwrap_or(1.0);
        let min_emit_alpha = prop(&emitter_prt, ".MinEmitAlpha")
            .or_else(|| prop(particle, ".MinEmitAlpha"))
            .and_then(|s| s.trim().parse::<f32>().ok())
            .unwrap_or(0.0);
        let max_emit_alpha = prop(&emitter_prt, ".MaxEmitAlpha")
            .or_else(|| prop(particle, ".MaxEmitAlpha"))
            .and_then(|s| s.trim().parse::<f32>().ok())
            .unwrap_or(1.0);
        let suppression = prop(&emitter_prt, ".Suppression")
            .or_else(|| prop(particle, ".Suppression"))
            .and_then(|s| s.trim().parse::<f32>().ok())
            .unwrap_or(0.0);
        let attractor_position = prop(&emitter_prt, ".AttractorPosition")
            .or_else(|| prop(particle, ".AttractorPosition"))
            .and_then(fxspec::parse_vec3)
            .map(|v| mul_scale3(v, FX_TO_METRES))
            .unwrap_or([0.0; 3]);
        let attractor_strength = prop(&emitter_prt, ".AttractorStrength")
            .or_else(|| prop(particle, ".AttractorStrength"))
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint().clamp(-20.0, 20.0))
            .unwrap_or(0.0);
        let collide_with_attractor = prop(particle, ".CollideWithAttractor")
            .or_else(|| prop(&emitter_prt, ".CollideWithAttractor"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let emit_at_death_tree = prop(particle, ".EmitAtDeathSpec")
            .or_else(|| prop(&emitter_prt, ".EmitAtDeathSpec"))
            .and_then(|p| read_particle_tree(p, read_file));
        let do_child_emitter = prop(&emitter_prt, ".DoChildEmitter")
            .or_else(|| prop(particle, ".DoChildEmitter"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let shape = parse_emitter_shape(prop(&emitter_prt, ".EmitterShape"));
        let raw_radius = parse_radius_vec(&emitter_prt, shape);
        let within_radius = prop(&emitter_prt, ".WithinRadius")
            .or_else(|| prop(particle, ".WithinRadius"))
            .is_some_and(|s| {
                let t = s.trim();
                t.eq_ignore_ascii_case("true")
                    || fxspec::parse_range(t).is_some_and(|r| r.midpoint().abs() > 1e-4)
            });
        let capsule_pos_z_radius = prop(&emitter_prt, ".PosZRadius")
            .and_then(fxspec::parse_range)
            .map(|r| (r.midpoint().abs() * FX_TO_METRES).clamp(0.0, 12.0))
            .unwrap_or(0.0);
        let capsule_neg_z_radius = prop(&emitter_prt, ".NegZRadius")
            .and_then(fxspec::parse_range)
            .map(|r| (r.midpoint().abs() * FX_TO_METRES).clamp(0.0, 12.0))
            .unwrap_or(0.0);
        let capsule_dome_amount = prop(&emitter_prt, ".DomeAmount")
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint().clamp(0.0, 2.0))
            .unwrap_or(1.0);
        let emitter_radius = [
            (raw_radius[0] * FX_TO_METRES).clamp(0.0, 12.0),
            (raw_radius[1] * FX_TO_METRES).clamp(0.0, 12.0),
            (raw_radius[2] * FX_TO_METRES).clamp(0.0, 12.0),
        ];
        let shell_thickness = prop(&emitter_prt, ".ShellThickness")
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint().clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let lock_rotation = prop(&emitter_prt, ".LockRotation")
            .or_else(|| prop(particle, ".LockRotation"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let link_to_camera = prop(&emitter_prt, ".LinkToCamera")
            .or_else(|| prop(particle, ".LinkToCamera"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let align_to_normal = prop(&emitter_prt, ".AlignToNormal")
            .or_else(|| prop(particle, ".AlignToNormal"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let run_up = prop(&emitter_prt, ".RunUp")
            .or_else(|| prop(particle, ".RunUp"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let sub_frame_dist = prop(&emitter_prt, ".SubFrameParticleDistribution")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let min_particles_per_meter = prop(&emitter_prt, ".MinParticlesPerMeter")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(0.0);
        let children_inherit_momentum = prop(&emitter_prt, ".ChildrenInheritMomentum")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let resize_each_update =
            prop(particle, ".ResizeEachUpdate").is_none_or(|s| !s.eq_ignore_ascii_case("false"));
        let scale_each_update =
            prop(particle, ".ScaleEachUpdate").is_none_or(|s| !s.eq_ignore_ascii_case("false"));
        let distance_scale_adj = prop(particle, ".DistanceScaleAdjustment")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1.0);
        let scale_clamp_distance = prop(particle, ".ScaleClampDistance")
            .and_then(|s| s.parse::<f32>().ok())
            .map(|v| (v * FX_TO_METRES).max(0.0))
            .unwrap_or(0.0);
        let distance_rate_adj = prop(&emitter_prt, ".DistanceRateAdjustment")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1.0);
        let update_rate_mult = match prop(&emitter_prt, ".UpdateRate").map(str::trim) {
            Some(s) if s.parse::<f32>().is_ok() => {
                let sec = s.parse::<f32>().unwrap_or(0.04).max(0.005);
                sec / 0.04
            }
            Some(s) => match s.to_ascii_uppercase().as_str() {
                "HIGH" => 0.8,
                "LOWNORMAL" => 1.25,
                "LOW" => 1.6,
                _ => 1.0,
            },
            None => 1.0,
        };
        let use_lighting =
            prop(particle, ".UseLighting").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let ignore_fog =
            prop(particle, ".IgnoreFog").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let respect_fog =
            prop(particle, ".RespectFog").is_none_or(|s| !s.eq_ignore_ascii_case("false"));
        let fog_enabled = !ignore_fog && respect_fog;
        let sort = prop(particle, ".Sort").is_none_or(|s| !s.eq_ignore_ascii_case("false"));
        let blur_factor = prop(particle, ".BlurFactor")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(0.0);
        let alpha_test_ref =
            prop(particle, ".AlphaTestReference").and_then(fxspec::parse_scalar_curve);
        let alpha_threshold_range = prop(particle, ".AlphaThresholdRange")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|&v| v > 1e-4)
            .unwrap_or(0.1);
        let alpha_ref_uses_emitter_lifespan = prop(particle, ".AlphaRefUsesEmitterLifeSpan")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let wind_multiplier = prop(particle, ".WindMultiplier")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1.0);
        let reflect = prop(particle, ".Reflect").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let spray_angle = prop(&emitter_prt, ".SprayAngle")
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint().clamp(5.0, 180.0))
            .unwrap_or(30.0);
        let initial_speed_range = prop(&emitter_prt, ".InitialParticleVelocity")
            .and_then(fxspec::parse_range)
            .map(|r| r.map(|v| (v * FX_TO_METRES).clamp(-25.0, 25.0)))
            .unwrap_or(Range::fixed(0.0));
        let initial_speed = initial_speed_range.midpoint();

        let rows = prop(particle, ".RowSize")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1);
        let cols = prop(particle, ".ColumnSize")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1);
        let light_multiplier = prop(particle, ".LightMultiplier")
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint().clamp(0.1, 20.0))
            .unwrap_or(1.0);
        let normal_curvature = prop(particle, ".NormalCurvature")
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint().clamp(0.0, 4.0))
            .unwrap_or(0.0);
        let texture2_atlassed =
            prop(particle, ".Texture2Atlassed").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let mut weapon_color_texture_nums = Vec::new();
        for (color_name, key) in [
            ("red", ".TextureNum_Red"),
            ("orange", ".TextureNum_Orange"),
            ("yellow", ".TextureNum_Yellow"),
            ("green", ".TextureNum_Green"),
            ("blue", ".TextureNum_Blue"),
            ("purple", ".TextureNum_Purple"),
            ("white", ".TextureNum_White"),
        ] {
            if let Some(num) = prop(particle, key).and_then(|s| s.parse::<u32>().ok()) {
                weapon_color_texture_nums.push((color_name.to_string(), num));
            }
        }
        let texture_number = prop(particle, ".TextureNumber")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let raw_start_frame = prop(particle, ".StartFrame")
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint())
            .unwrap_or(0.0);
        let random_start_frame = raw_start_frame < 0.0;
        let start_frame = raw_start_frame.max(0.0);
        let frame_move_dir = prop(particle, ".FrameMoveDirection")
            .and_then(|s| s.parse::<i8>().ok())
            .map(|d| d.signum())
            .unwrap_or(0);
        let anim_speed = prop(particle, ".AnimationSpeed")
            .and_then(fxspec::parse_range)
            .map(|r| r.midpoint().max(0.0))
            .unwrap_or(0.0);
        let u_pivot_curve = prop(particle, ".UPivotOffset")
            .and_then(fxspec::parse_scalar_curve)
            .unwrap_or_else(|| Curve::constant(0.0));
        let v_pivot_curve = prop(particle, ".VPivotOffset")
            .and_then(fxspec::parse_scalar_curve)
            .unwrap_or_else(|| Curve::constant(0.0));
        let u_pivot_offset = u_pivot_curve.sample(0.0).clamp(-1.0, 1.0);
        let v_pivot_offset = v_pivot_curve.sample(0.0).clamp(-1.0, 1.0);

        let lifespan_range_unmodified = lifespan_range_raw;
        let lifespan_unmodified = lifespan;
        let lifespan_modifier = e.lifespan_modifier;
        let lifespan_range = lifespan_range_raw.map(|v| (v * e.lifespan_modifier).max(0.0));
        let lifespan = (lifespan * e.lifespan_modifier).max(0.0);

        let do_trail = prop(particle, ".DoTrail").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let do_secondary_trail = do_trail
            && prop(particle, ".DoSecondaryTrail").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let trail_texture = prop(particle, ".TrailTexture")
            .and_then(|s| fxspec::normalize_fx_path(s, "/resources/art/fx/texture"));
        let mut weapon_color_trail_textures = Vec::new();
        if prop(particle, ".SpecifyTrailTexturePerWeaponColor")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
        {
            for (color_name, key) in [
                ("red", ".TrailTexture_Red"),
                ("orange", ".TrailTexture_Orange"),
                ("yellow", ".TrailTexture_Yellow"),
                ("green", ".TrailTexture_Green"),
                ("blue", ".TrailTexture_Blue"),
                ("purple", ".TrailTexture_Purple"),
                ("white", ".TrailTexture_White"),
            ] {
                if let Some(p) = prop(particle, key)
                    .and_then(|s| fxspec::normalize_fx_path(s, "/resources/art/fx/texture"))
                {
                    weapon_color_trail_textures.push((color_name.to_string(), p));
                }
            }
        }
        let trail_len_mod = prop(particle, ".TrailLengthModifier")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|&v| v > 0.0)
            .unwrap_or(1.0);
        let trail_decay = prop(particle, ".TrailDecay")
            .and_then(|s| s.parse::<f32>().ok())
            .map(|v| (v * e.trail_decay_modifier * trail_len_mod).clamp(0.05, 1.5))
            .unwrap_or(0.25);
        let trail_add_rate = prop(particle, ".TrailAddRate")
            .and_then(|s| s.parse::<f32>().ok())
            .map(|v| v.clamp(0.0, 0.25))
            .unwrap_or(0.0);
        let trail_tint = animated_tint
            .as_ref()
            .map(|c| c.sample(0.25))
            .unwrap_or([1.0, 1.0, 1.0, 1.0]);
        let trail_head_base = [".TrailColor1", ".TrailColor2"]
            .into_iter()
            .filter_map(|k| prop(particle, k).and_then(fxspec::parse_color_curve))
            .map(|c| c.sample(0.25))
            .find(|c| c[3] > 0.01 || c[0] + c[1] + c[2] > 0.01);
        let trail_tail_base = [".TrailColor3", ".TrailColor4"]
            .into_iter()
            .filter_map(|k| prop(particle, k).and_then(fxspec::parse_color_curve))
            .map(|c| c.sample(0.25))
            .find(|c| c[3] > 0.01 || c[0] + c[1] + c[2] > 0.01);
        let fallback_trail = color.sample(0.25);
        // In `TrailNode`, TrailColor1/2 are the head colors and TrailColor3/4 are the tail colors.
        let head_src = trail_head_base
            .or(trail_tail_base)
            .unwrap_or(fallback_trail);
        let tail_src = trail_tail_base
            .or(trail_head_base)
            .unwrap_or(fallback_trail);
        let trail_color = [
            head_src[0] * trail_tint[0],
            head_src[1] * trail_tint[1],
            head_src[2] * trail_tint[2],
            (head_src[3] * trail_tint[3]).max(0.35),
        ];
        let trail_color_tail = [
            tail_src[0] * trail_tint[0],
            tail_src[1] * trail_tint[1],
            tail_src[2] * trail_tint[2],
            tail_src[3] * trail_tint[3],
        ];
        let trail_vertex1 = prop(particle, ".TrailVertex1")
            .and_then(parse_vec3_ranges)
            .map(|r| {
                mul_scale3(
                    [r[0].midpoint(), r[1].midpoint(), r[2].midpoint()],
                    FX_TO_METRES,
                )
            });
        let trail_vertex2 = prop(particle, ".TrailVertex2")
            .and_then(parse_vec3_ranges)
            .map(|r| {
                mul_scale3(
                    [r[0].midpoint(), r[1].midpoint(), r[2].midpoint()],
                    FX_TO_METRES,
                )
            });
        let secondary_trail_vertex1 = if do_secondary_trail {
            prop(particle, ".SecondaryTrailVertex1")
                .and_then(parse_vec3_ranges)
                .map(|r| {
                    mul_scale3(
                        [r[0].midpoint(), r[1].midpoint(), r[2].midpoint()],
                        FX_TO_METRES,
                    )
                })
        } else {
            None
        };
        let secondary_trail_vertex2 = if do_secondary_trail {
            prop(particle, ".SecondaryTrailVertex2")
                .and_then(parse_vec3_ranges)
                .map(|r| {
                    mul_scale3(
                        [r[0].midpoint(), r[1].midpoint(), r[2].midpoint()],
                        FX_TO_METRES,
                    )
                })
        } else {
            None
        };
        let trail_width = parse_trail_vertex_span(
            prop(particle, ".TrailVertex1"),
            prop(particle, ".TrailVertex2"),
            0.14,
        );
        let secondary_trail_width = if do_secondary_trail {
            parse_trail_vertex_span(
                prop(particle, ".SecondaryTrailVertex1"),
                prop(particle, ".SecondaryTrailVertex2"),
                trail_width,
            )
        } else {
            0.0
        };
        let use_soft_particles =
            prop(particle, ".UseSoftParticles").is_some_and(|s| s.eq_ignore_ascii_case("true"));
        let soft_particle_depth = if use_soft_particles {
            prop(particle, ".SoftParticle_MaxDepth")
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| *v > 0.0)
                .map(|v| (v * FX_TO_METRES).clamp(0.05, 2.0))
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let soft_particle_sharpness = prop(particle, ".SoftParticle_Sharpness")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| *v > 0.0)
            .map(|v| v.clamp(0.05, 4.0))
            .unwrap_or(0.5);
        let depth_bias = prop(particle, ".DepthBias")
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(1.0);
        let back_face =
            prop(particle, ".BackFace").is_none_or(|s| !s.eq_ignore_ascii_case("false"));
        let min_camera_dist = prop(particle, ".MinDistanceFromCamera")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| *v > 0.0)
            .map(|v| (v * FX_TO_METRES).clamp(0.0, 20.0))
            .unwrap_or(0.0);
        let max_camera_dist = prop(particle, ".MaxDistanceFromCamera")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| *v > 0.0)
            .map(|v| (v * FX_TO_METRES).clamp(10.0, 5000.0))
            .unwrap_or(0.0);
        let alpha_falloff = prop(particle, ".AlphaFalloff")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| *v > 0.0)
            .map(|v| (v * FX_TO_METRES).clamp(0.0, 100.0))
            .unwrap_or(0.0);
        let far_alpha_falloff = prop(particle, ".FarAlphaFalloff")
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| *v > 0.0)
            .map(|v| (v * FX_TO_METRES).clamp(0.0, 1000.0))
            .unwrap_or(0.0);
        let collision_response = parse_collision_response(
            prop(particle, ".CollisionResponse")
                .or_else(|| prop(&emitter_prt, ".CollisionResponse")),
            e.collidable,
        );

        let group_timeout = group_timeouts
            .get(e.owner_name.as_str())
            .copied()
            .unwrap_or(xml.master_timeout);
        let transformer = find_transformer(&e.name, &e.attach_to, &anchors, &transformers_by_asset);

        let eff_scale = if e.uniform_particle_scale {
            let avg = (e.scale[0] + e.scale[1] + e.scale[2]) / 3.0;
            let inf = e.particle_scale_influence.clamp(0.0, 4.0);
            let s = 1.0 + (avg - 1.0) * inf;
            [s, s, s]
        } else if (e.particle_scale_influence - 1.0).abs() > 1e-3 {
            let inf = e.particle_scale_influence.clamp(0.0, 4.0);
            [
                1.0 + (e.scale[0] - 1.0) * inf,
                1.0 + (e.scale[1] - 1.0) * inf,
                1.0 + (e.scale[2] - 1.0) * inf,
            ]
        } else {
            e.scale
        };
        out.emitters.push(ResolvedEmitter {
            tree,
            particle_fx,
            particle_model_materials,
            tint: e.tint_color.unwrap_or([1.0; 4]),
            place: Placement::from_node(&e.placement, true),
            gate: e.gate.clone(),
            name: e.name.clone(),
            owner_name: e.owner_name.clone(),
            attach_target,
            attach_bone,
            attach_to_node,
            when_to_start,
            start_fx_name: e.start_fx_name.clone(),
            when_to_stop,
            stop_fx_name: e.stop_fx_name.clone(),
            how_to_stop: e.how_to_stop.clone(),
            start_delay: e.start_delay,
            stop_delay: e.stop_delay,
            start_tick: e.start_tick,
            stop_tick: e.stop_tick,
            on_fx_start: when_to_start == FxTrigger::OnFxStart,
            speed: e.speed * FX_TO_METRES,
            target_node: e.target_name.clone(),
            target_bone: e.target_bone_name.clone(),
            offset: chained_offset,
            local_offset: raw_local_pos,
            rotation: chained_rot,
            local_rotation: raw_local_rot,
            scale: eff_scale,
            offset_scale_influence: e.offset_scale_influence,
            uniform_offset_scale: e.uniform_offset_scale,
            use_body_type_scale: e.use_body_type_scale,
            use_group_scale: e.use_group_scale,
            facing,
            link_children,
            count,
            count_range,
            max_active_emissions,
            emit_frequency,
            lifespan,
            lifespan_range,
            lifespan_unmodified,
            lifespan_range_unmodified,
            lifespan_modifier,
            trail_decay_modifier: e.trail_decay_modifier,
            texture,
            mask_texture,
            source_blend,
            dest_blend,
            additive,
            src_one,
            lie_flat,
            orientation,
            align_to_trajectory,
            initial_rot_2d,
            initial_rot_2d_range,
            delta_rot_2d,
            delta_rot_2d_range,
            size,
            base_scale: [1.0, 1.0],
            x_scale,
            y_scale,
            has_x_scale,
            has_y_scale,
            color,
            emitter_use_hue,
            use_particle_hueing,
            hue_ramp,
            particle_hues,
            bloom_mode,
            bloom_boost,
            weapon_color_textures,
            use_chase_target,
            fast,
            fast_grass,
            run_up_cycles,
            area_guid,
            folder,
            prt_name,
            trajectory,
            trajectory_range,
            trajectory_curve,
            motion,
            buoyancy,
            buoyancy_curve,
            drag,
            drag_curve,
            attractor_position,
            attractor_strength,
            collide_with_attractor,
            texture2_anim_blend,
            number_to_plant,
            wind_color_variation,
            color_influence,
            min_emit_alpha,
            max_emit_alpha,
            suppression,
            emit_at_death_tree,
            do_child_emitter,
            shape,
            emitter_radius,
            within_radius,
            capsule_pos_z_radius,
            capsule_neg_z_radius,
            capsule_dome_amount,
            shell_thickness,
            spray_angle,
            initial_speed,
            initial_speed_range,
            lock_rotation,
            link_to_camera,
            align_to_normal,
            run_up,
            sub_frame_dist,
            min_particles_per_meter,
            children_inherit_momentum,
            resize_each_update,
            scale_each_update,
            distance_scale_adj,
            scale_clamp_distance,
            distance_rate_adj,
            update_rate_mult,
            use_lighting,
            light_multiplier,
            normal_curvature,
            fog_enabled,
            sort: sort || e.slow_z_sort || e.is_sortable,
            slow_z_sort: e.slow_z_sort,
            is_sortable: e.is_sortable,
            blur_factor,
            alpha_test_ref,
            alpha_threshold_range,
            alpha_ref_uses_emitter_lifespan,
            wind_multiplier,
            reflect,
            texture2_atlassed,
            weapon_color_texture_nums,
            grid: [cols, rows],
            texture_number,
            start_frame,
            random_start_frame,
            frame_move_dir,
            anim_speed,
            u_pivot_offset,
            v_pivot_offset,
            u_pivot_curve,
            v_pivot_curve,
            hide_on_stop: e.hide_on_stop,
            animated_tint,
            do_trail,
            do_secondary_trail,
            trail_texture,
            weapon_color_trail_textures,
            trail_decay,
            trail_add_rate,
            trail_color,
            trail_color_tail,
            trail_width,
            secondary_trail_width,
            trail_vertex1,
            trail_vertex2,
            secondary_trail_vertex1,
            secondary_trail_vertex2,
            soft_particle_depth,
            soft_particle_sharpness,
            draw_order: e.draw_order,
            depth_bias,
            back_face,
            min_camera_dist,
            max_camera_dist,
            alpha_falloff,
            far_alpha_falloff,
            collision_response,
            group_timeout,
            transformer,
        });
    }

    for m in &xml.models {
        let when_to_start = parse_trigger(&m.when_to_start);
        if m.resource.is_empty() || when_to_start == FxTrigger::Never {
            continue;
        }
        let Some(resource) = fxspec::normalize_fx_path(&m.resource, "/resources") else {
            continue;
        };
        let raw_local_pos = mul_scale3(
            add3(add3(m.attach_position, m.offset), m.start_loc_offset),
            FX_TO_METRES,
        );
        let raw_local_rot = add3(m.attach_rotation, m.rotation);
        let model_attach_to = if !m.attach_to.is_empty()
            && !m.attach_to.eq_ignore_ascii_case("DEFAULT")
            && !m.attach_to.eq_ignore_ascii_case("NOTHING")
        {
            m.attach_to.as_str()
        } else if !m.start_loc.is_empty() {
            m.start_loc.as_str()
        } else {
            m.attach_to.as_str()
        };
        let model_attach_bone = if !m.attach_bone.is_empty() {
            m.attach_bone.as_str()
        } else {
            m.start_loc_bone.as_str()
        };
        let (attach_target, attach_bone, chained_offset, chained_rot, _) = resolve_chain(
            model_attach_to,
            model_attach_bone,
            add3(add3(m.attach_position, m.offset), m.start_loc_offset),
            raw_local_rot,
            m.facing,
            &anchors,
            default_target,
        );
        let duration = f32::INFINITY;
        let materials = model_materials_info(&resource, read_file);
        let mut primary = materials
            .iter()
            .find(|mm| mm.diffuse_texture.is_some())
            .cloned()
            .unwrap_or_default();
        let use_ambient_color = matches!(
            m.ambient_type.trim().to_ascii_uppercase().as_str(),
            "CUSTOM" | "COLOR" | "VALUE" | "SPECIFIED" | "STATIC" | "CONSTANT"
        );
        if use_ambient_color && let Some(amb) = m.ambient_color {
            primary.tint = [
                primary.tint[0] * amb[0],
                primary.tint[1] * amb[1],
                primary.tint[2] * amb[2],
                primary.tint[3] * amb[3],
            ];
        }
        let transformer = find_transformer(&m.name, &m.attach_to, &anchors, &transformers_by_asset);
        let arc = arcs_by_asset
            .get(m.name.as_str())
            .map(|a| resolve_arc_entry(a));
        out.models.push(ResolvedModel {
            place: Placement::from_node(&m.placement, false),
            gate: m.gate.clone(),
            name: m.name.clone(),
            owner_name: m.owner_name.clone(),
            resource,
            diffuse_texture: primary.diffuse_texture,
            mask_texture: primary.mask_texture,
            tint: primary.tint,
            uv_scroll: primary.uv_scroll,
            blend: primary.blend,
            materials,
            attach_target,
            attach_bone,
            attach_to_node: internal_attach_node(&m.attach_to),
            when_to_start,
            start_fx_name: m.start_fx_name.clone(),
            when_to_stop: parse_stop_trigger(&m.when_to_stop),
            stop_fx_name: m.stop_fx_name.clone(),
            start_delay: m.start_delay,
            stop_delay: m.stop_delay,
            start_tick: m.start_tick,
            stop_tick: m.stop_tick,
            fade_in: if m.how_to_start.is_empty()
                || m.how_to_start.to_ascii_uppercase().contains("FADE")
            {
                m.fade_in.max(0.0)
            } else {
                0.0
            },
            fade_out: if m.how_to_stop.is_empty()
                || m.how_to_stop.to_ascii_uppercase().contains("FADE")
            {
                m.fade_out.max(0.0)
            } else {
                0.0
            },
            fade_out_on_fx_stop: m.fade_out_on_fx_stop,
            how_to_start: m.how_to_start.clone(),
            how_to_stop: m.how_to_stop.clone(),
            fade_in_curve: parse_transform_curve(&m.fade_in_curve),
            fade_out_curve: parse_transform_curve(&m.fade_out_curve),
            duration,
            offset: chained_offset,
            local_offset: raw_local_pos,
            rotation: chained_rot,
            local_rotation: raw_local_rot,
            scale: m.scale,
            offset_scale_influence: m.offset_scale_influence,
            uniform_offset_scale: m.uniform_offset_scale,
            use_body_type_scale: m.use_body_type_scale,
            use_group_scale: m.use_group_scale,
            use_hue: m.use_hue.unwrap_or(false),
            ignore_external_projectors: m.ignore_external_projectors,
            facing: m.facing,
            cast_shadows: m.cast_shadows,
            critical: m.critical,
            color: m.color.clone(),
            transformer,
            arc,
        });
    }

    for p in &xml.projectors {
        let when_to_start = parse_trigger(&p.when_to_start);
        if when_to_start == FxTrigger::Never {
            continue;
        }
        let raw_local_pos = mul_scale3(add3(p.attach_position, p.offset), FX_TO_METRES);
        let raw_local_rot = add3(p.attach_rotation, p.rotation);
        let (attach_target, attach_bone, chained_offset, chained_rot, _) = resolve_chain(
            &p.attach_to,
            &p.attach_bone,
            add3(p.attach_position, p.offset),
            raw_local_rot,
            false,
            &anchors,
            default_target,
        );
        let duration = f32::INFINITY;
        let texture = fxspec::normalize_fx_path(&p.texture, "/resources/art/fx/texture");
        let color = p
            .color
            .clone()
            .unwrap_or_else(|| Curve::constant([1.0, 1.0, 1.0, 1.0]));
        let color_intensity = p
            .color_intensity
            .clone()
            .unwrap_or_else(|| Curve::constant(1.0));
        let hue_stops = p
            .hue_ramp
            .as_ref()
            .filter(|_| p.use_hueing)
            .map(crate::fx_hue::gradient_to_particle_hues);
        let transformer = find_transformer(&p.name, &p.attach_to, &anchors, &transformers_by_asset);
        out.projectors.push(ResolvedProjector {
            place: Placement::from_node(&p.placement, false),
            gate: p.gate.clone(),
            name: p.name.clone(),
            owner_name: p.owner_name.clone(),
            texture,
            hue_ramp: p.hue_ramp.clone(),
            hue_stops,
            use_hue: p.use_hue,
            use_hueing: p.use_hueing,
            use_external_hue: p.use_external_hue,
            fresnel_edge: p.fresnel_edge.clone(),
            fresnel_facing: p.fresnel_facing.clone(),
            falloff_angle_start: p.falloff_angle_start,
            falloff_angle_stop: p.falloff_angle_stop,
            project_on_models_in_fx_only: p.project_on_models_in_fx_only,
            project_on_characters: p.project_on_characters,
            project_on_objects: p.project_on_objects,
            project_on_heightmaps: p.project_on_heightmaps,
            attach_target,
            attach_bone,
            attach_to_node: internal_attach_node(&p.attach_to),
            when_to_start,
            start_fx_name: p.start_fx_name.clone(),
            when_to_stop: parse_stop_trigger(&p.when_to_stop),
            stop_fx_name: p.stop_fx_name.clone(),
            start_delay: p.start_delay,
            stop_delay: p.stop_delay,
            start_tick: p.start_tick,
            stop_tick: p.stop_tick,
            duration,
            offset: chained_offset,
            local_offset: raw_local_pos,
            rotation: chained_rot,
            local_rotation: raw_local_rot,
            scale: mul_scale3(p.scale, FX_TO_METRES),
            animated_position: p.animated_position.as_ref().map(|c| Curve {
                keys: c
                    .keys
                    .iter()
                    .map(|k| Keyframe {
                        t: k.t,
                        value: mul_scale3(k.value, FX_TO_METRES),
                        interp: k.interp,
                    })
                    .collect(),
                loop_mode: c.loop_mode,
                cycle_duration: c.cycle_duration,
            }),
            animated_scale: p.animated_scale.clone(),
            animated_rotation: p.animated_rotation.clone(),
            animated_full_rotation_deg: p.animated_full_rotation_deg.clone(),
            fade_in: p.fade_in.clone(),
            fade_out: p.fade_out.clone(),
            color,
            color_intensity,
            additive: p.additive,
            projection_shape: p.projection_shape.clone(),
            projection_type: p.projection_type.clone(),
            how_to_start: p.how_to_start.clone(),
            how_to_stop: p.how_to_stop.clone(),
            u_scroll: p.u_scroll_rate,
            v_scroll: p.v_scroll_rate,
            u_tile: p.u_tile_rate.max(0.01),
            v_tile: p.v_tile_rate.max(0.01),
            project_on_world: !p.project_on_models_in_fx_only
                && (p.project_on_heightmaps
                    || (p.project_on_objects
                        && !p.project_on_characters
                        && !p.project_on_caster
                        && !p.project_on_target
                        && !p.project_on_water
                        && !p.project_on_speed_tree)),
            project_two_sided: p.project_two_sided,
            project_on_speed_tree: p.project_on_speed_tree,
            project_on_water: p.project_on_water,
            transformer,
            layer1: p.layer1.as_ref().map(|l1| {
                let tex1 = fxspec::normalize_fx_path(&l1.texture, "/resources/art/fx/texture");
                let col1 = l1
                    .color
                    .clone()
                    .unwrap_or_else(|| Curve::constant([1.0, 1.0, 1.0, 1.0]));
                let int1 = l1
                    .color_intensity
                    .clone()
                    .unwrap_or_else(|| Curve::constant(1.0));
                let hue_stops1 = l1
                    .hue_ramp
                    .as_ref()
                    .filter(|_| l1.use_hueing)
                    .map(crate::fx_hue::gradient_to_particle_hues);
                ResolvedProjectorLayer {
                    texture: tex1,
                    hue_ramp: l1.hue_ramp.clone(),
                    hue_stops: hue_stops1,
                    use_hueing: l1.use_hueing,
                    use_external_hue: l1.use_external_hue,
                    fresnel_edge: l1.fresnel_edge.clone(),
                    fresnel_facing: l1.fresnel_facing.clone(),
                    falloff_angle_start: l1.falloff_angle_start,
                    falloff_angle_stop: l1.falloff_angle_stop,
                    animated_position: l1.animated_position.as_ref().map(|c| Curve {
                        keys: c
                            .keys
                            .iter()
                            .map(|k| Keyframe {
                                t: k.t,
                                value: mul_scale3(k.value, FX_TO_METRES),
                                interp: k.interp,
                            })
                            .collect(),
                        loop_mode: c.loop_mode,
                        cycle_duration: c.cycle_duration,
                    }),
                    animated_scale: l1.animated_scale.clone(),
                    animated_rotation: l1.animated_rotation.clone(),
                    animated_full_rotation_deg: l1.animated_full_rotation_deg.clone(),
                    color: col1,
                    color_intensity: int1,
                    additive: l1.additive,
                    blend_mode: match l1.blend_mode.trim().to_ascii_uppercase().as_str() {
                        "ADD" | "ADDITIVE" | "0" => 0,
                        "MULT" | "MULTIPLY" | "2" => 2,
                        "ALPHA" | "ALPHABLEND" | "BLEND" | "1" => 1,
                        _ => {
                            if l1.additive {
                                0
                            } else {
                                1
                            }
                        }
                    },
                    u_scroll: l1.u_scroll_rate,
                    v_scroll: l1.v_scroll_rate,
                    u_tile: l1.u_tile_rate.max(0.01),
                    v_tile: l1.v_tile_rate.max(0.01),
                }
            }),
        });
    }

    for l in &xml.lights {
        let when_to_start = parse_trigger(&l.when_to_start);
        if when_to_start == FxTrigger::Never {
            continue;
        }
        let any_surface = l.do_caster
            || l.do_target
            || l.do_characters
            || l.do_granny
            || l.do_heightmaps
            || l.do_water
            || l.do_speed_tree;
        if !any_surface {
            continue;
        }
        let (attach_target, attach_bone, _, _, _) = resolve_chain(
            &l.attach_to,
            &l.attach_bone,
            [0.0; 3],
            [0.0; 3],
            false,
            &anchors,
            default_target,
        );
        let intensity = l.intensity.clone().unwrap_or_else(|| Curve::constant(1.0));
        let ramp_map = (!l.ramp_map.trim().is_empty()).then(|| l.ramp_map.clone());
        let falloff_map = (!l.falloff_map.trim().is_empty()).then(|| l.falloff_map.clone());
        let illum_map = (!l.illum_map.trim().is_empty()).then(|| l.illum_map.clone());
        let range_he = l.range.max(0.0);
        let color = l
            .color
            .clone()
            .unwrap_or_else(|| Curve::constant([1.0, 0.85, 0.6, 1.0]));
        let when_to_stop = parse_stop_trigger(&l.when_to_stop);
        let duration = f32::INFINITY;
        out.lights.push(ResolvedLight {
            place: Placement::from_node(&l.placement, false),
            gate: l.gate.clone(),
            name: l.name.clone(),
            owner_name: l.owner_name.clone(),
            attach_target,
            attach_bone,
            attach_to_node: internal_attach_node(&l.attach_to),
            when_to_start,
            start_fx_name: l.start_fx_name.clone(),
            when_to_stop,
            stop_fx_name: l.stop_fx_name.clone(),
            how_to_start: l.how_to_start.clone(),
            how_to_stop: l.how_to_stop.clone(),
            start_delay: l.start_delay,
            stop_delay: l.stop_delay,
            start_tick: l.start_tick,
            stop_tick: l.stop_tick,
            duration,
            intensity,
            range_he,
            color,
            is_spot: l.light_type.eq_ignore_ascii_case("SPOT"),
            inner_angle: l.inner_angle,
            outer_angle: l.outer_angle,
            do_caster: l.do_caster,
            do_target: l.do_target,
            do_characters: l.do_characters,
            do_specular: l.do_specular,
            do_bump: l.do_bump,
            do_granny: l.do_granny,
            do_heightmaps: l.do_heightmaps,
            do_water: l.do_water,
            do_speed_tree: l.do_speed_tree,
            reflect: l.reflect,
            falloff_map,
            illum_map,
            ramp_map,
            fade_in: l.fade_in.clone(),
            fade_out: l.fade_out.clone(),
            use_hue: l.use_hue,
        });
    }

    for zap in &xml.lightning {
        let when_to_start = parse_trigger(&zap.when_to_start);
        if when_to_start == FxTrigger::Never {
            continue;
        }
        let multi_target_mode = group_modes
            .get(zap.owner_name.as_str())
            .copied()
            .unwrap_or_else(|| xml.multi_target_mode());
        out.lightning.push(ResolvedLightning {
            place: Placement::from_node(&zap.placement, false),
            gate: zap.gate.clone(),
            name: zap.name.clone(),
            owner_name: zap.owner_name.clone(),
            when_to_start,
            start_fx_name: zap.start_fx_name.clone(),
            when_to_stop: parse_stop_trigger(&zap.when_to_stop),
            stop_fx_name: zap.stop_fx_name.clone(),
            start_delay: zap.start_delay,
            stop_delay: zap.stop_delay,
            start_tick: zap.start_tick,
            stop_tick: zap.stop_tick,
            texture: fxspec::normalize_fx_path(&zap.spec.texture, "/resources/art/fx/texture"),
            spec: zap.spec.clone(),
            multi_target_mode,
            use_hue: zap.spec.use_hue,
            hue_stops: None,
        });
    }

    for f in &xml.followers {
        let when_to_start = parse_trigger(&f.when_to_start);
        if when_to_start == FxTrigger::Never {
            continue;
        }
        let bone = if !f.start_loc_bone.is_empty() {
            f.start_loc_bone.as_str()
        } else {
            f.attach_bone.as_str()
        };
        let (attach_target, attach_bone, chained_offset, chained_rot, _) = resolve_chain(
            &f.attach_to,
            bone,
            f.offset,
            f.rotation,
            f.facing,
            &anchors,
            default_target,
        );
        let start_loc = if f.start_loc.eq_ignore_ascii_case("TARGET") {
            AttachTarget::Target
        } else if f.start_loc.eq_ignore_ascii_case("CASTER") {
            AttachTarget::Caster
        } else {
            attach_target
        };
        let dummy_name = if !f.asset_name.is_empty() {
            f.asset_name.clone()
        } else {
            f.name.clone()
        };
        out.dummies.push(ResolvedDummy {
            place: Placement { attach: NodeRef::parse(&f.attach_to), attach_bones: bone_list(&f.attach_bone), start: NodeRef::parse(&f.start_loc), start_bones: bone_list(&f.start_loc_bone), ..Placement::default() },
            gate: f.gate.clone(),
            name: dummy_name,
            owner_name: f.owner_name.clone(),
            attach_target,
            attach_bone,
            attach_to_node: internal_attach_node(&f.attach_to),
            start_loc,
            start_loc_node: internal_attach_node(&f.start_loc),
            target_node: if f.target_name.is_empty() {
                "TARGET".to_string()
            } else {
                f.target_name.clone()
            },
            target_bone: f.target_bone_name.clone(),
            speed: if f.speed > 0.01 {
                f.speed * FX_TO_METRES
            } else {
                12.0
            },
            tolerance: 0.15,
            move_speed: mul_scale3(f.move_speed, FX_TO_METRES),
            move_mode_none: [
                f.move_mode[0].eq_ignore_ascii_case("NONE"),
                f.move_mode[1].eq_ignore_ascii_case("NONE"),
                f.move_mode[2].eq_ignore_ascii_case("NONE"),
            ],
            move_modes: [
                parse_follow_axis_mode(&f.move_mode[0]),
                parse_follow_axis_mode(&f.move_mode[1]),
                parse_follow_axis_mode(&f.move_mode[2]),
            ],
            max_drift_distance: [
                if f.limit_drift[0] {
                    f.max_drift_distance[0] * FX_TO_METRES
                } else {
                    0.0
                },
                if f.limit_drift[1] {
                    f.max_drift_distance[1] * FX_TO_METRES
                } else {
                    0.0
                },
                if f.limit_drift[2] {
                    f.max_drift_distance[2] * FX_TO_METRES
                } else {
                    0.0
                },
            ],
            drift_min: f.drift_min,
            drift_max: f.drift_max,
            rotation_mode_none: f
                .rotation_mode
                .iter()
                .all(|m| m.eq_ignore_ascii_case("NONE")),
            rot_modes: [
                parse_follow_axis_mode(&f.rotation_mode[0]),
                parse_follow_axis_mode(&f.rotation_mode[1]),
                parse_follow_axis_mode(&f.rotation_mode[2]),
            ],
            velocity_curve: f
                .use_velocity_curve
                .iter()
                .enumerate()
                .find(|&(_, &used)| used)
                .map(|(idx, _)| parse_transform_curve(&f.velocity_curve[idx])),
            velocity_curves: [
                f.use_velocity_curve[0].then(|| parse_transform_curve(&f.velocity_curve[0])),
                f.use_velocity_curve[1].then(|| parse_transform_curve(&f.velocity_curve[1])),
                f.use_velocity_curve[2].then(|| parse_transform_curve(&f.velocity_curve[2])),
            ],
            velocity_curve_radius: (f.velocity_curve_radius * FX_TO_METRES).max(0.0),
            velocity_curve_radii: [
                (f.velocity_curve_radii[0] * FX_TO_METRES).max(0.0),
                (f.velocity_curve_radii[1] * FX_TO_METRES).max(0.0),
                (f.velocity_curve_radii[2] * FX_TO_METRES).max(0.0),
            ],
            rotation_speed: f.rotation_speed,
            offset: chained_offset,
            rotation: chained_rot,
            scale: f.scale,
            facing: true,
            when_to_start,
            start_fx_name: f.start_fx_name.clone(),
            start_delay: f.start_delay,
            when_to_stop: parse_stop_trigger(&f.when_to_stop),
            stop_fx_name: f.stop_fx_name.clone(),
            stop_delay: f.stop_delay,
            start_tick: f.start_tick,
            stop_tick: f.stop_tick,
        });
    }

    for s in &xml.sounds {
        let when_to_start = parse_trigger(&s.when_to_start);
        if when_to_start == FxTrigger::Never {
            continue;
        }
        // `_fxResourceName` frequently packs `"Play_...,Stop_..."` into one comma-separated string.
        let (res_start, res_stop) = match s.resource.trim().split_once(',') {
            Some((a, b)) => (a.trim(), b.trim()),
            None => (s.resource.trim(), ""),
        };
        let start_event = if !s.audio_start_event.trim().is_empty() {
            s.audio_start_event.trim().to_string()
        } else {
            res_start.to_string()
        };
        let stop_event = if !s.audio_stop_event.trim().is_empty() {
            s.audio_stop_event.trim().to_string()
        } else {
            res_stop.to_string()
        };
        if start_event.is_empty() {
            continue;
        }
        out.sounds.push(ResolvedSound {
            place: Placement::from_node(&s.placement, false),
            gate: s.gate.clone(),
            name: s.name.clone(),
            owner_name: s.owner_name.clone(),
            audio_start_event: start_event,
            audio_stop_event: stop_event,
            attach_target: default_target,
            attach_bone: String::new(),
            when_to_start,
            start_fx_name: s.start_fx_name.clone(),
            start_delay: s.start_delay,
            // `parse_trigger` reads an empty value as `ONFXSTART`, which would
            // end the sound as it begins. Every sound in the game files names
            // its stop trigger, so an empty one is taken to mean none.
            when_to_stop: if s.when_to_stop.trim().is_empty() {
                FxTrigger::Never
            } else {
                parse_trigger(&s.when_to_stop)
            },
            stop_fx_name: s.stop_fx_name.clone(),
            stop_delay: s.stop_delay.max(0.0),
            volume: s.volume.clamp(0.0, 20.0),
            is_3d: s.is_3d,
            sound_size: s.sound_size.clone(),
            listener: s.listener.clone(),
            fade_in_length: if s.fade_sound_in || s.fade_in_length > 0.0 {
                s.fade_in_length.max(0.0)
            } else {
                0.0
            },
            fade_out_length: if s.fade_sound_out || s.fade_out_length > 0.0 {
                s.fade_out_length.max(0.0)
            } else {
                0.0
            },
            min_distance: s.min_distance.max(0.0) * FX_TO_METRES,
            max_distance: s.max_distance.max(0.0) * FX_TO_METRES,
            cutoff_distance: s.cutoff_distance.max(0.0) * FX_TO_METRES,
            volume_outside_cones: s.volume_outside_cones.clamp(0.0, 2.0),
        });
    }

    // Topologically sort dummies so any dummy referenced by another dummy's
    // `attach_to_node` or `start_loc_node` (e.g. Telekinetic Throw's `d_BaseOffset`
    // before `d_BaseLookAt`) always spawns first.
    if out.dummies.len() > 1 {
        let mut ordered: Vec<ResolvedDummy> = Vec::with_capacity(out.dummies.len());
        let mut remaining: Vec<ResolvedDummy> = std::mem::take(&mut out.dummies);
        let mut spawned: std::collections::HashSet<String> = std::collections::HashSet::new();
        for _ in 0..remaining.len() {
            let mut progressed = false;
            let mut next = Vec::new();
            for d in remaining {
                let dep_att = d.attach_to_node.as_deref().map(str::to_ascii_lowercase);
                let dep_src = d.start_loc_node.as_deref().map(str::to_ascii_lowercase);
                let att_ok = dep_att.as_deref().is_none_or(|n| spawned.contains(n));
                let src_ok = dep_src.as_deref().is_none_or(|n| spawned.contains(n));
                if att_ok && src_ok {
                    if !d.name.is_empty() {
                        spawned.insert(d.name.to_ascii_lowercase());
                    }
                    ordered.push(d);
                    progressed = true;
                } else {
                    next.push(d);
                }
            }
            remaining = next;
            if !progressed || remaining.is_empty() {
                break;
            }
        }
        ordered.extend(remaining);
        out.dummies = ordered;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_muzzle_flash_chain_and_light() {
        let fxspec_xml = br#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxEmitterList'>
                <e><f name='_fxName'>dummy</f><f name='_fxResourceName'>fxtemplate_dummy_point.prt</f><f name='_fxAttachTo'>TARGET</f><f name='_fxAttachBone'>fx_muzzle</f></e>
                <e><f name='_fxName'>rotator</f><f name='_fxResourceName'>fxtemplate_dummy_point.prt</f><f name='_fxAttachTo'>dummy</f></e>
                <e><f name='_fxName'>flash</f><f name='_fxResourceName'>\art\fx\particles\flash.prt</f><f name='_fxAttachTo'>rotator</f></e>
            </f>
            <f name='_fxLightList'>
                <e><f name='_fxName'>NewLight</f><f name='_fxAttachTo'>dummy</f><f name='_fxAttachBone'>rightweapon</f><f name='_fxStopDelay'>0:00:00.080</f><f name='_fxIntensity'>&lt;1.0,3.0,.5,-1.0&gt;</f><f name='_fxRange'>0.5</f></e>
            </f>
        </node></marshalData></nodeWClasses>"#;
        let emitter_prt = b"!\n! Particle Specification\n[SETTINGS]\n.EmitSpec=/art/fx/particles/flash_p.prt\n.NumberToEmit=2\n.EmitFrequency=10\n";
        let particle_prt = b"!\n! Particle Specification\n[SETTINGS]\n.LifeSpan=0.07\n.XScale2D=0.02\n.YScale2D=0.01\n.Size2D=[0:4:L][1:0:L]O\n.DestBlend=D3DBLEND_ONE\n.TextureName=\\art\\fx\\texture\\trail\\trail_misc_03.dds\n";

        let resolved = resolve_with("abilities/blasterfire/test_muzzle", |path| match path {
            "/resources/art/fx/fxspec/abilities/blasterfire/test_muzzle.fxspec" => {
                Some(fxspec_xml.to_vec())
            }
            "/resources/art/fx/particles/flash.prt" => Some(emitter_prt.to_vec()),
            "/resources/art/fx/particles/flash_p.prt" => Some(particle_prt.to_vec()),
            _ => None,
        })
        .unwrap();

        assert_eq!(resolved.emitters.len(), 1);
        let e = &resolved.emitters[0];
        assert_eq!(e.attach_target, AttachTarget::Target);
        assert_eq!(e.attach_bone, "fx_muzzle");
        assert_eq!(e.count, 2);
        assert!(e.additive);
        assert_eq!(
            e.texture.as_deref(),
            Some("/resources/art/fx/texture/trail/trail_misc_03.dds")
        );
        assert_eq!(resolved.lights.len(), 1);
        assert_eq!(resolved.lights[0].attach_target, AttachTarget::Target);
        assert!((resolved.lights[0].intensity.sample(0.5) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn runtime_bindings_reach_only_the_nodes_that_list_them() {
        let fxspec_xml = br#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxEmitterList'>
                <e><f name='_fxName'>gated</f><f name='_fxResourceName'>\art\fx\particles\flash.prt</f><f name='_fxCheckDynData'>true</f><f name='_fxStartIF'><k>@ParticleLifeSpanModifier</k><e>_fxParticleLifeSpanModifier</e></f></e>
                <e><f name='_fxName'>plain</f><f name='_fxResourceName'>\art\fx\particles\flash.prt</f></e>
            </f>
            <f name='_fxTransformerList'>
                <e><f name='_fxName'>t_Rise</f><f name='_fxAssetName'>gated</f><f name='_fxWhenToStart'>ONFXSTART</f><f name='_fxCheckDynData'>true</f><f name='_fxStartIF'><k>@trDuration</k><e>_trDuration</e><k>@fxStartDelay</k><e>_fxStartDelay</e></f></e>
            </f>
        </node></marshalData></nodeWClasses>"#;
        let emitter_prt = b"!\n! Particle Specification\n[SETTINGS]\n.EmitSpec=/art/fx/particles/flash_p.prt\n.NumberToEmit=2\n";
        let particle_prt = b"!\n! Particle Specification\n[SETTINGS]\n.LifeSpan=0.07\n.TextureName=\\art\\fx\\texture\\trail\\trail_misc_03.dds\n";

        let mut fx = resolve_with("abilities/test/bind", |path| match path {
            "/resources/art/fx/fxspec/abilities/test/bind.fxspec" => Some(fxspec_xml.to_vec()),
            "/resources/art/fx/particles/flash.prt" => Some(emitter_prt.to_vec()),
            "/resources/art/fx/particles/flash_p.prt" => Some(particle_prt.to_vec()),
            _ => None,
        })
        .unwrap();

        assert_eq!(fx.emitters.len(), 2);
        assert!((fx.emitters[0].lifespan - 0.07).abs() < 1e-4);
        // The gated emitter lists the key, so its lifespan is rebuilt from the
        // file's own value. The plain emitter keeps 0.07.
        assert_eq!(
            fx.apply_runtime_binding("@ParticleLifeSpanModifier", "2"),
            1
        );
        assert!((fx.emitters[0].lifespan - 0.14).abs() < 1e-4);
        assert!((fx.emitters[1].lifespan - 0.07).abs() < 1e-4);

        // The transformer table is carried by the top-level transformer and by
        // the copy the emitter attaches.
        assert_eq!(fx.apply_runtime_binding("@trDuration", "0:00:01.250"), 2);
        assert!((fx.transformers[0].duration - 1.25).abs() < 1e-4);
        assert!((fx.emitters[0].transformer.as_ref().unwrap().duration - 1.25).abs() < 1e-4);

        assert_eq!(fx.apply_runtime_binding("@fxStartDelay", "0:00:00.500"), 2);
        assert!((fx.transformers[0].start_delay_total() - 0.5).abs() < 1e-4);

        // A key no node lists writes nothing.
        assert_eq!(fx.apply_runtime_binding("@fxScale", "2"), 0);
    }

    #[test]
    fn sound_keeps_its_own_trigger_name_and_delay() {
        let fxspec_xml = br#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fx3DSoundList'>
                <e><f name='_fxName'>sfx_on</f><f name='_fxResourceName'>Play_a,Stop_a</f><f name='_fxWhenToStart'>ONFXSTART</f><f name='_fxStartFxName'>g_On</f><f name='_fxStartDelay'>0:00:00.250</f><f name='_fxWhenToStop'>ONFXSTART</f><f name='_fxStopFxName'>g_Off</f><f name='_fxStopDelay'>0:00:03.000</f></e>
                <e><f name='_fxName'>sfx_hit</f><f name='_fxResourceName'>Play_b</f><f name='_fxWhenToStart'>ONTARGETINGCOMPLETE</f><f name='_fxStartFxName'>d_Proj</f></e>
                <e><f name='_fxName'>sfx_never</f><f name='_fxResourceName'>Play_c</f><f name='_fxWhenToStart'>NEVER</f></e>
            </f>
        </node></marshalData></nodeWClasses>"#;
        let resolved = resolve_with("abilities/test/sound", |path| match path {
            "/resources/art/fx/fxspec/abilities/test/sound.fxspec" => Some(fxspec_xml.to_vec()),
            _ => None,
        })
        .unwrap();

        // A `NEVER` sound never starts, so it is dropped.
        assert_eq!(resolved.sounds.len(), 2);
        assert_eq!(resolved.sounds[0].when_to_start, FxTrigger::OnFxStart);
        assert_eq!(resolved.sounds[0].start_fx_name, "g_On");
        assert!((resolved.sounds[0].start_delay - 0.25).abs() < 1e-4);
        assert_eq!(resolved.sounds[0].audio_start_event, "Play_a");
        assert_eq!(resolved.sounds[0].audio_stop_event, "Stop_a");
        assert_eq!(resolved.sounds[0].when_to_stop, FxTrigger::OnFxStart);
        assert_eq!(resolved.sounds[0].stop_fx_name, "g_Off");
        assert!((resolved.sounds[0].stop_delay - 3.0).abs() < 1e-4);
        // A sound with no stop trigger is never stopped by one.
        assert_eq!(resolved.sounds[1].when_to_stop, FxTrigger::Never);
        assert_eq!(
            resolved.sounds[1].when_to_start,
            FxTrigger::OnTargetComplete
        );
        assert_eq!(resolved.sounds[1].start_fx_name, "d_Proj");
        assert!(resolved.sounds[1].start_delay.abs() < 1e-6);
    }

    #[test]
    fn resolves_multistage_projectile_attacher_and_offset_transformer() {
        let fxspec_xml = br#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxList'>
                <e><f name='_fxName'>g_Launch</f><f name='_fxWhenToStart'>ONFXSTART</f><f name='_fxTimeOut'>0:00:02.000</f></e>
                <e><f name='_fxName'>g_Impact</f><f name='_fxWhenToStart'>ONTARGETINGCOMPLETE</f><f name='_fxStartFxName'>d_Proj</f></e>
            </f>
            <f name='_fxEmitterList'>
                <e><f name='_fxName'>d_Base</f><f name='_fxOwnerName'>g_Launch</f><f name='_fxResourceName'>fxtemplate_dummy_point.prt</f><f name='_fxAttachTo'>CASTER</f><f name='_fxAttachBone'>vfx_groundbone</f></e>
                <e><f name='_fxName'>d_Proj</f><f name='_fxOwnerName'>g_Launch</f><f name='_fxResourceName'>fxtemplate_dummy_point.prt</f><f name='_fxStartLoc'>CASTER</f><f name='_fxTargetName'>TARGET</f><f name='_fxTargetBoneName'>vfx_aim01</f><f name='_fxSpeed'>2.0</f><f name='_fxStartDelay'>0:00:00.200</f></e>
            </f>
            <f name='_fxAttacherList'>
                <e><f name='_fxName'>a_Transfer</f><f name='_fxOwnerName'>g_Launch</f><f name='_fxAttachThis'>d_Base</f><f name='_fxAttachTo'>d_Proj</f><f name='_fxWhenToStart'>ONFXSTART</f><f name='_fxStartFxName'>d_Proj</f></e>
            </f>
            <f name='_fxTransformerList'>
                <e><f name='_fxName'>t_Rise</f><f name='_fxOwnerName'>g_Launch</f><f name='_fxAssetName'>d_Base</f><f name='_fxWhenToStart'>ONFXSTART</f><f name='_fxDuration'>0:00:00.200</f><f name='_trDuration'>0:00:00.200</f><f name='_trIgnorePosition'>false</f><f name='_fxCheckDynData'>true</f><f name='_fxStartIF'><k>@fxStartDelay</k><e>_fxStartDelay</e><k>@fxDuration</k><e>_trDuration</e></f><f name='_trUseOffsetPosition'>true</f><f name='_trOffsetPosition'>(0,0.2,0)</f></e>
            </f>
        </node></marshalData></nodeWClasses>"#;
        let resolved = resolve_with("abilities/test/project", |path| match path {
            "/resources/art/fx/fxspec/abilities/test/project.fxspec" => Some(fxspec_xml.to_vec()),
            _ => None,
        })
        .unwrap();

        assert_eq!(resolved.groups.len(), 2);
        assert_eq!(
            resolved.groups[1].when_to_start,
            FxTrigger::OnTargetComplete
        );
        assert_eq!(resolved.groups[1].start_fx_name, "d_Proj");
        assert_eq!(resolved.dummies.len(), 2);
        assert!((resolved.dummies[1].speed - 20.0).abs() < 1e-4);
        assert_eq!(resolved.dummies[1].target_bone, "vfx_aim01");
        assert_eq!(resolved.attachers.len(), 1);
        assert_eq!(resolved.attachers[0].attach_this, "d_Base");
        assert_eq!(resolved.attachers[0].attach_to, "d_Proj");
        assert_eq!(resolved.transformers.len(), 1);
        assert!(resolved.transformers[0].use_offset_position);
        assert!((resolved.transformers[0].offset_position[1] - 2.0).abs() < 1e-4);

        let mut with_params = resolved.clone();
        with_params.apply_params(&[
            ("@fxStartDelay".into(), "0:00:00.400".into()),
            ("@fxDuration".into(), "0:00:01.500".into()),
            ("@Stop_Delay".into(), "0:00:00.75".into()),
        ]);
        assert!((with_params.transformers[0].start_delay - 0.4).abs() < 1e-4);
        assert!((with_params.transformers[0].duration - 1.5).abs() < 1e-4);
        // No node lists `@Stop_Delay`, and the effect-wide start delay and
        // timeout are no longer guessed from these keys.
        assert_eq!(with_params.instance_start_delay, 0.0);
        assert_eq!(with_params.master_timeout, 0.0);
    }

    #[test]
    fn resolves_ranges_curves_gates_spotlights_and_rendering_flags() {
        let fxspec_xml =
            br#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxEmitterList'>
                <e>
                    <f name='_fxName'>spark</f>
                    <f name='_fxResourceName'>\art\fx\particles\spark.prt</f>
                    <f name='_fxUseHue'>true</f>
                    <f name='_fxStartTick'>2</f>
                    <f name='_fxStopTick'>5</f>
                    <f name='_fxDrawOrder'>3</f>
                    <f name='_fxCollidable'>true</f>
                </e>
            </f>
            <f name='_fxLightList'>
                <e>
                    <f name='_fxName'>spot1</f>
                    <f name='_fxLightType'>SPOT</f>
                    <f name='_fxInnerAngle'>15</f>
                    <f name='_fxOuterAngle'>45</f>
                </e>
            </f>
            <f name='_fxLightningList'>
                <e>
                    <f name='_fxName'>zap1</f>
                    <f name='_fxBloomMode'>HIGH</f>
                    <f name='_fxUVScrollRate'>&lt;1.0,3.0,2.0,0.0&gt;</f>
                </e>
            </f>
            <f name='_fxTransformerList'>
                <e>
                    <f name='_fxName'>tr1</f>
                    <f name='_fxAssetName'>spark</f>
                    <f name='_trCurveType'>SQUARE</f>
                    <f name='_trReverse'>true</f>
                    <f name='_trUseOneReverseCurve'>true</f>
                    <f name='_trReverseCurveType'>INV_SQUARE</f>
                </e>
            </f>
            <f name='_fxTransformArcList'>
                <e>
                    <f name='_fxName'>arc1</f>
                    <f name='_fxAssetName'>spark</f>
                    <f name='_fxTargetLoc'>CASTER</f>
                    <f name='_fxTargetLocBone'>vfx_hand_left</f>
                    <f name='_fxTargetOffset'>(0,0.2,0)</f>
                </e>
            </f>
        </node></marshalData></nodeWClasses>"#;
        let spark_prt = b"!\n! Particle Specification\n[SETTINGS]\n.NumberToEmit=<2,6,4,0>\n.LifeSpan=<0.4,1.2,0.8,0>\n.InitialRotation2D=<-180,180,360,0>\n.DeltaRotation2D=<-1,1,0.5,0>\n.XScale2D=[0:0.1:L][1:0.5:L]O\n.YScale2D=[0:0.2:L][1:0.8:L]O\n.ParticleHueColors=[0:#1,0,0,1:L][1:#0,0,1,1:L]O\n.UseSoftParticles=false\n.SoftParticle_MaxDepth=0.5\n.BackFace=false\n.DepthBias=2.0\n.AlphaFalloff=0.5\n.FarAlphaFalloff=4.0\n.CollisionResponse=COLLIDE_STOP\n";
        let resolved = resolve_with("abilities/test/flags", |path| match path {
            "/resources/art/fx/fxspec/abilities/test/flags.fxspec" => Some(fxspec_xml.to_vec()),
            "/resources/art/fx/particles/spark.prt" => Some(spark_prt.to_vec()),
            _ => None,
        })
        .unwrap();

        let e = &resolved.emitters[0];
        assert_eq!(e.start_tick, 2);
        assert_eq!(e.stop_tick, 5);
        assert_eq!(e.draw_order, 3);
        assert!(!e.back_face);
        assert!((e.depth_bias - 2.0).abs() < 1e-5);
        assert!((e.alpha_falloff - 5.0).abs() < 1e-4);
        assert!((e.far_alpha_falloff - 40.0).abs() < 1e-4);
        assert_eq!(e.collision_response, CollisionResponse::Stop);
        // `.UseSoftParticles=false` gates off `.SoftParticle_MaxDepth`.
        assert!((e.soft_particle_depth - 0.0).abs() < 1e-6);
        // `_fxUseHue=true` sets `emitter_use_hue` separately from `.UseParticleHueing`.
        assert!(e.emitter_use_hue);
        assert!(!e.use_particle_hueing);
        assert!(e.hue_ramp.is_none());
        // Ranges preserve full min/max instead of collapsing symmetric ranges to 0.
        assert!((e.initial_rot_2d_range.min - (-180.0f32).to_radians()).abs() < 1e-4);
        assert!((e.initial_rot_2d_range.max - 180.0f32.to_radians()).abs() < 1e-4);
        assert!((e.delta_rot_2d_range.sample(0.0) - (-1.0)).abs() < 1e-4);
        assert!((e.delta_rot_2d_range.sample(1.0) - 1.0).abs() < 1e-4);
        // Animated scale curves are preserved.
        assert!((e.x_scale.sample(0.0) - 0.1).abs() < 1e-5);
        assert!((e.x_scale.sample(1.0) - 0.5).abs() < 1e-5);
        assert!((e.y_scale.sample(1.0) - 0.8).abs() < 1e-5);

        let l = &resolved.lights[0];
        assert!(l.is_spot);
        assert!((l.inner_angle - 15.0).abs() < 1e-5);
        assert!((l.outer_angle - 45.0).abs() < 1e-5);

        let z = &resolved.lightning[0];
        assert!(matches!(
            z.spec.uv_scroll_rate,
            Some(fmt_swtor::fxparam::ScalarParam::Value(r)) if r.min == 1.0 && r.max == 3.0
        ));
        assert_eq!(z.spec.bloom_mode, 3);

        let tr = &resolved.transformers[0];
        assert_eq!(tr.forward_curve, TransformCurve::Square);
        assert_eq!(tr.reverse_curve, Some(TransformCurve::InvSquare));

        let arc = &resolved.arcs[0];
        assert_eq!(arc.target_loc, AttachTarget::Caster);
        assert_eq!(arc.target_loc_bone, "vfx_hand_left");
        assert!((arc.target_offset[1] - 2.0).abs() < 1e-4);
    }

    #[test]
    fn traces_five_live_abilities_end_to_end() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let catalog = crate::catalog::PrototypeCatalog::with_abilities(&install);
        let source = crate::catalog::InstallSource {
            install: &install,
            catalog: &catalog,
        };
        let table = crate::actions::table_for_body(&install, "bfnnew")
            .unwrap_or_else(|_| fmt_swtor::aam::ActionTable::default());

        // Five representative combat abilities spanning lightning, leap/melee,
        // AoE shockwave, ranged blaster channel, and multi-hit saber flurry.
        let abilities = [
            "abl.sith_inquisitor.force_lightning",
            "abl.jedi_knight.force_leap",
            "abl.jedi_consular.force_wave",
            "abl.trooper.full_auto",
            "abl.sith_warrior.ravage",
        ];

        let mut traced_abilities = 0usize;
        let mut total_fx = 0usize;
        for abl_name in abilities {
            let Ok(fields) = catalog.fields_by_name(&install, abl_name) else {
                continue;
            };
            let abl =
                crate::abilities::Ability::from_record(abl_name, &fields).with_effects(&source);
            let scripts = crate::actions::plays(&install, &catalog, &abl.scripts, &table, None);
            assert!(
                !scripts.is_empty(),
                "expected epp scripts for live ability {abl_name}"
            );
            let mut abl_fx_count = 0usize;
            let mut abl_emitters = 0usize;
            let mut abl_lightning = 0usize;
            let mut abl_projectors = 0usize;
            let mut abl_lights = 0usize;
            let mut abl_sounds = 0usize;
            for sc in &scripts {
                for cmd in &sc.effects {
                    if let Some(resolved) =
                        resolve_with_params(&install, &cmd.fx, false, &cmd.params)
                    {
                        abl_fx_count += 1;
                        abl_emitters += resolved.emitters.len();
                        abl_lightning += resolved.lightning.len();
                        abl_projectors += resolved.projectors.len();
                        abl_lights += resolved.lights.len();
                        abl_sounds += resolved.sounds.len();
                        for e in &resolved.emitters {
                            assert!(e.scale.iter().all(|v| v.is_finite()));
                            assert!(e.grid[0] >= 1 && e.grid[1] >= 1);
                            assert!(e.lifespan.is_finite() && e.lifespan >= 0.0);
                            let s0 = e.size.sample(0.0);
                            assert!(s0.is_finite(), "non-finite size on {abl_name}:{}", cmd.fx);
                        }
                        for z in &resolved.lightning {
                            assert!(z.spec.min_width.is_finite() && z.spec.max_width.is_finite());
                            assert!(z.spec.spacing.is_some());
                        }
                        for l in &resolved.lights {
                            assert!(l.range_he.is_finite() && l.intensity.sample(0.5).is_finite());
                        }
                        for s in &resolved.sounds {
                            assert!(!s.audio_start_event.is_empty());
                            assert!(s.volume.is_finite() && s.volume_outside_cones.is_finite());
                        }
                    }
                }
            }
            assert!(
                abl_fx_count > 0,
                "expected at least one resolved .fxspec for {abl_name}"
            );
            eprintln!(
                "trace {abl_name}: scripts={} fx={abl_fx_count} emitters={abl_emitters} lightning={abl_lightning} projectors={abl_projectors} lights={abl_lights} sounds={abl_sounds}",
                scripts.len()
            );
            traced_abilities += 1;
            total_fx += abl_fx_count;
        }
        assert!(
            traced_abilities >= 3 && total_fx >= 5,
            "expected at least 3 live abilities traced, got {traced_abilities} ({total_fx} fx)"
        );
    }

    #[test]
    fn every_live_compiled_script_parses_to_its_end() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let list = install
            .read("/resources/systemgenerated/scriptdef.list")
            .expect("scriptdef.list is in the install")
            .expect("read scriptdef.list");
        // The list stores each script id as 0xcf and eight big-endian bytes.
        let mut ids = std::collections::BTreeSet::new();
        for w in list.windows(9) {
            if w[0] == 0xcf && w[1] == 0xd0 {
                ids.insert(u64::from_be_bytes(w[1..9].try_into().unwrap()));
            }
        }
        assert!(ids.len() > 1000, "only {} script ids in the list", ids.len());
        let (mut parsed, mut missing, mut functions) = (0, 0, 0);
        for id in &ids {
            let path = format!("/resources/systemgenerated/compilednative/{id}");
            let Some(bytes) = install.read(&path) else {
                missing += 1;
                continue;
            };
            let bytes = bytes.unwrap_or_else(|e| panic!("{path}: {e}"));
            let m = fmt_swtor::scpt::parse(&bytes)
                .unwrap_or_else(|e| panic!("0x{id:016x} does not parse: {e}"));
            assert_eq!(m.script_id, *id);
            assert!(m.relocations.iter().all(|r| r.kind == 1));
            for &(name, sig) in &m.imports {
                assert!(m.name_hash(name).is_some() && (sig as usize) < m.signatures.len());
            }
            for f in &m.functions {
                assert!(m.name_hash(f.name).is_some(), "0x{id:016x} function name index");
                assert!((f.signature as usize) < m.signatures.len());
            }
            functions += m.functions.len();
            parsed += 1;
        }
        eprintln!("compiled scripts: {parsed} parsed, {missing} missing, {functions} functions");
        assert_eq!(missing, 0, "{missing} listed scripts have no file");
        assert!(parsed >= 1196 && functions > 0, "{parsed} parsed, {functions} functions");
    }

    #[test]
    fn decodes_live_scpt_vfx_and_camera_shake_scripts() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        for (id, expect_str) in [
            (0xd000_1a16_0801_4e08u64, "Missing return."),
            (0xd000_f534_bd0c_832du64, "Missing return."),
        ] {
            // Compiled scripts are stored under their id in decimal, with no extension.
            let path = format!("/resources/systemgenerated/compilednative/{id}");
            let bytes = install
                .read(&path)
                .unwrap_or_else(|| panic!("{path} is not in the install"))
                .unwrap_or_else(|e| panic!("{path}: {e}"));
            let dec = fmt_swtor::scpt::decode(&bytes).expect("decode live SCPT");
            assert_eq!(dec.script_id, id);
            assert!(
                dec.strings.iter().any(|s| s == expect_str),
                "expected string {expect_str:?} in 0x{id:016x}, got first 5: {:?}",
                &dec.strings[..dec.strings.len().min(5)]
            );
            assert!(
                dec.code_offset.is_some(),
                "expected AOT code in 0x{id:016x}"
            );
        }
    }

    #[test]
    fn resolves_all_lightsaber_dynamic_with_amethyst_hue() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let hue_table = crate::fx_hue::FxHueTable::load(&install);
        let amethyst = hue_table.get("AMETHYST").expect("AMETHYST in fxhuecolors.tbl");
        let params = vec![
            ("ON".to_string(), "TRUE".to_string()),
            ("TRAILS".to_string(), "TRUE".to_string()),
            ("WEAPONHAND".to_string(), "RIGHT".to_string()),
        ];
        let fx = resolve_with_hue(
            &install,
            "all_lightsaber_dynamic",
            true,
            &params,
            Some(amethyst),
        )
        .expect("all_lightsaber_dynamic resolves");

        assert!(fx.groups.iter().any(|g| g.name == "lightsaber_turn_on" && g.gate.passes(&fx.condition_values)));
        assert!(fx.groups.iter().any(|g| g.name == "lightsaber_loop" && g.gate.passes(&fx.condition_values)));
        assert!(!fx.groups.iter().any(|g| g.name == "lightsaber_turn_off" && g.gate.passes(&fx.condition_values)));

        let core_emitters: Vec<_> = fx
            .emitters
            .iter()
            .filter(|e| e.prt_name.contains("saber_core_alpha_blended"))
            .collect();
        assert!(!core_emitters.is_empty());
        for e in core_emitters {
            assert!(!e.facing, "saber blade planes must not camera-face");
            assert!(e.emitter_use_hue, "saber blade emitter uses hue");
            assert!(e.hue_ramp.is_some(), "hue_ramp populated from fxhuecolors.tbl");
            assert!((e.particle_hues[0][0] - 0.222).abs() < 1e-3);
        }

        let saber_light = fx
            .lights
            .iter()
            .find(|l| l.name == "lightsaber_light")
            .expect("lightsaber_light in all_lightsaber_dynamic");
        let peak_intensity = saber_light.fade_in.as_ref().map_or_else(
            || saber_light.intensity.sample(0.5),
            |fi| saber_light.intensity.sample(0.5).max(fi.sample(1.0)),
        );
        assert!(
            peak_intensity > 0.5,
            "lightsaber_light intensity or fade_in must exceed 0.5"
        );
        assert!(saber_light.duration.is_infinite(), "lightsaber_light must persist until stopped");
        let light_col = saber_light.color.sample(0.5);
        assert!(light_col[0] > 0.1 || light_col[2] > 0.1);
    }

    #[test]
    fn live_animated_vfx_alpha_blend_model_material_parses() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let Some(Ok(bytes)) = install.read_hash(0x0f25c050dbde463e) else {
            return;
        };
        let xml = fxspec::read_fxspec_xml(&bytes).expect("parse live AnimatedVFX fxspec");
        assert!(!xml.models.is_empty(), "expected models in AnimatedVFX fxspec");
        let mut found_anim_vfx = false;
        for m in &xml.models {
            let Some(gr2_path) = fxspec::normalize_fx_path(&m.resource, "/resources") else {
                continue;
            };
            let mats = model_materials_info(&gr2_path, &mut |p| {
                install.read(p).and_then(Result::ok).map(|b| b.into_owned())
            });
            for mat in mats {
                if let Some(vfx) = &mat.anim_vfx {
                    assert!(vfx.is_alpha_blend);
                    assert_eq!(mat.blend, ModelBlend::AlphaBlend);
                    found_anim_vfx = true;
                }
            }
        }
        assert!(found_anim_vfx, "expected at least one AnimatedVFXAlphaBlend material");
    }

    #[test]
    fn preserves_unclamped_lifetimes_curves_ambient_and_hue_across_all_nodes() {
        let fxspec_xml = br#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxMasterGroup'>
                <f name='_fxTimeOut'>0:00:02.0</f>
                <f name='_fxMultiTargetBehavior'>CHAINED</f>
            </f>
            <f name='_fxEmitterList'>
                <e>
                    <f name='_fxName'>e_zero</f>
                    <f name='_fxResourceName'>\art\fx\particles\zero.prt</f>
                    <f name='_fxUseHue'>false</f>
                    <f name='_fxHowToStop'>HIDE</f>
                </e>
                <e>
                    <f name='_fxName'>e_long</f>
                    <f name='_fxResourceName'>\art\fx\particles\long.prt</f>
                    <f name='_fxUseHue'>true</f>
                </e>
            </f>
            <f name='_fxModelList'>
                <e>
                    <f name='_fxName'>m_stage</f>
                    <f name='_fxResourceName'>\art\fx\models\orb.gr2</f>
                    <f name='_fxAmbientType'>STAGE</f>
                    <f name='_fxAmbientColor'>#0,0,0,1</f>
                    <f name='_fxFadeOutOnFxStop'>true</f>
                    <f name='_fxHowToStartModel'>FADE_IN</f>
                    <f name='_fxHowToStopModel'>FADE_OUT</f>
                    <f name='_fxUseHue'>true</f>
                </e>
                <e>
                    <f name='_fxName'>m_custom</f>
                    <f name='_fxResourceName'>\art\fx\models\orb.gr2</f>
                    <f name='_fxAmbientType'>CUSTOM</f>
                    <f name='_fxAmbientColor'>#0.25,0.5,0.75,1</f>
                </e>
            </f>
            <f name='_fxProjectorList'>
                <e>
                    <f name='_fxName'>p1</f>
                    <f name='_fxProjectionTexture'>\art\fx\texture\decal.dds</f>
                    <f name='_fxProjectionColorIntensity'>[0:0.5:L][1:3.5:L]O</f>
                    <f name='_fxUseExternalHue'>true</f>
                    <f name='_fxHowToStart'>FADE_IN</f>
                    <f name='_fxHowToStop'>FADE_OUT</f>
                    <f name='_fxProjectionType'>PLANAR</f>
                    <f name='_fxProjectionTexture_layer1'>\art\fx\texture\decal1.dds</f>
                    <f name='_fxProjectorUseHueing_layer1'>true</f>
                    <f name='_fxUseExternalHue_layer1'>true</f>
                    <f name='_fxProjectionColorIntensity_layer1'>[0:2.0:L][1:6.0:L]O</f>
                </e>
            </f>
            <f name='_fxLightList'>
                <e>
                    <f name='_fxName'>l_char</f>
                    <f name='_fxWhenToStop'>ONFXSTOP</f>
                    <f name='_fxHowToStart'>FADE_IN</f>
                    <f name='_fxHowToStop'>FADE_OUT</f>
                    <f name='_fxDoCharacters'>true</f>
                    <f name='_fxRange'>9.0</f>
                    <f name='_fxIntensity'>[0:0.2:L][1:5.0:L]O</f>
                    <f name='_fxColor'>[0:#0.1,0.2,0.3,1:L][1:#0.9,0.8,0.7,1:L]O</f>
                    <f name='_fxUseHue'>true</f>
                </e>
            </f>
            <f name='_fxLightningList'>
                <e>
                    <f name='_fxName'>z1</f>
                    <f name='_fxUseHue'>true</f>
                </e>
            </f>
        </node></marshalData></nodeWClasses>"#;
        let zero_prt = b"!\n! Particle Specification\n[SETTINGS]\n.LifeSpan=0\n.DoChildEmitter=true\n.EmitAtDeathSpec=\\art\\fx\\particles\\burst.prt\n.XScale2D=[0:4.0:L][1:8.0:L]O\n.UseParticleHueing=true\n.ParticleHueColors=[0:#1,0,0,1:L][1:#0,1,0,1:L]O\n.RowSize=1\n.ColumnSize=1\n.TextureName=\\art\\fx\\texture\\flare_4x4.dds\n";
        let long_prt = b"!\n! Particle Specification\n[SETTINGS]\n.LifeSpan=20.0\n";
        let burst_prt = b"!\n! Particle Specification\n[SETTINGS]\n.LifeSpan=0.6\n.NumberToEmit=8\n";

        let mut fx = resolve_with("abilities/test/m2_parity", |path| match path {
            "/resources/art/fx/fxspec/abilities/test/m2_parity.fxspec" => Some(fxspec_xml.to_vec()),
            "/resources/art/fx/particles/zero.prt" => Some(zero_prt.to_vec()),
            "/resources/art/fx/particles/long.prt" => Some(long_prt.to_vec()),
            "/resources/art/fx/particles/burst.prt" => Some(burst_prt.to_vec()),
            _ => None,
        })
        .expect("m2 parity resolves");

        // Emitters: unclamped lifespans, EmitAtDeath tree, DoChildEmitter, single-axis scale rule, grid 1x1, separated hueing.
        let e0 = &fx.emitters[0];
        assert_eq!(e0.lifespan, 0.0);
        assert!(e0.do_child_emitter);
        assert_eq!(e0.how_to_stop, "HIDE");
        assert!(e0.emit_at_death_tree.is_some());
        assert!(e0.has_x_scale && !e0.has_y_scale);
        assert!((e0.x_scale.sample(0.5) - 1.0).abs() < 1e-6);
        assert!((e0.y_scale.sample(0.5) - 1.0).abs() < 1e-6);
        assert_eq!(e0.grid, [1, 1]);
        assert!(!e0.emitter_use_hue && e0.use_particle_hueing);
        assert!(e0.hue_ramp.is_some());

        let e1 = &mut fx.emitters[1];
        assert!((e1.lifespan - 20.0).abs() < 1e-5);
        e1.set_lifespan_modifier(2.0);
        assert!((e1.lifespan - 40.0).abs() < 1e-5);

        // Models: infinite duration, fade_out_on_fx_stop, ambient_type gating.
        assert!(fx.models[0].duration.is_infinite());
        assert!(fx.models[0].fade_out_on_fx_stop);
        assert_eq!(fx.models[0].how_to_start, "FADE_IN");
        assert_eq!(fx.models[0].how_to_stop, "FADE_OUT");
        assert!((fx.models[0].tint[0] - 1.0).abs() < 1e-6, "STAGE must not multiply _fxAmbientColor");
        assert!((fx.models[1].tint[0] - 0.25).abs() < 1e-6, "CUSTOM must apply _fxAmbientColor");

        // Projectors: infinite duration, Curve color_intensity, hue_stops after apply_hue.
        assert!(fx.projectors[0].duration.is_infinite());
        assert!((fx.projectors[0].color_intensity.sample(0.0) - 0.5).abs() < 1e-5);
        assert!((fx.projectors[0].color_intensity.sample(1.0) - 3.5).abs() < 1e-5);
        assert_eq!(fx.projectors[0].projection_type, "PLANAR");
        assert_eq!(fx.projectors[0].how_to_start, "FADE_IN");
        assert_eq!(fx.projectors[0].how_to_stop, "FADE_OUT");
        let l1 = fx.projectors[0].layer1.as_ref().expect("layer1");
        assert!((l1.color_intensity.sample(1.0) - 6.0).abs() < 1e-5);

        // Lights: infinite duration even with empty stop_fx_name, raw range_he > 4.5, Curve intensity & color.
        assert!(fx.lights[0].duration.is_infinite());
        assert!((fx.lights[0].range_he - 9.0).abs() < 1e-5);
        assert!((fx.lights[0].intensity.sample(1.0) - 5.0).abs() < 1e-5);
        assert!((fx.lights[0].color.sample(0.0)[0] - 0.1).abs() < 1e-5);
        assert_eq!(fx.lights[0].how_to_start, "FADE_IN");
        assert_eq!(fx.lights[0].how_to_stop, "FADE_OUT");

        // Lightning: multi_target_mode preserved.
        assert_eq!(fx.lightning[0].multi_target_mode, fxspec::MultiTargetBehavior::Chained);

        // apply_hue updates projectors, lights, lightning, and hueable emitters.
        let hue_curve = fxspec::parse_color_curve(
            "[-1.0:#0.1,0.2,0.8,1.0:L][0.5:#0.3,0.4,0.9,1.0:L][1.0:#1.0,1.0,1.0,1.0:L]O",
        )
        .unwrap();
        fx.apply_hue(&hue_curve);
        let p0_stops = fx.projectors[0].hue_stops.expect("projector hue_stops");
        assert!((p0_stops[0][3] - (-0.999)).abs() < 1e-5);
        assert!(fx.projectors[0].layer1.as_ref().unwrap().hue_stops.is_some());
        assert!(fx.lightning[0].hue_stops.is_some());
        assert!((fx.lights[0].color.sample(0.5)[2] - 0.9).abs() < 0.05);

        // Ranged implicit bindings forward weapon_color.
        fx.apply_implicit_bindings(
            &[("WEAPONCOLOR".into(), fmt_swtor::gom::epp::ImplicitVar::PrimaryRangedData)],
            None,
            None,
            Some("purple"),
        );
        assert!(fx.condition_values.iter().any(|(k, v)| k == "WEAPONCOLOR" && v == "PURPLE"));
    }
}
