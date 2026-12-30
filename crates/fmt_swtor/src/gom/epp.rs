//! Effect scripts (`epp.…` records): what an ability does to the bodies
//! involved, step by step.
//!
//! Every constant, command kind, parameter key, actor role, implicit binding,
//! and condition ID in this module is verified against `client.gom` and all
//! 20,655 `epp.*` records in `swtor_main_global_1.tor`. See
//! `docs/COMBAT-VFX-REFERENCE.md` for the full specification.

use super::fields::{Field, Value};

/// The field holding a script's steps (`effAppearanceSubSchedules`).
pub const STEPS: u64 = 0x4000_0000_e9ae_6b7a;
/// Explicit step count (`stepCount`).
pub const STEP_COUNT: u64 = 0x4000_0000_8e8e_2ce6;
/// One-shot caster animation note trigger map (note id -> step numbers).
pub const TRIGGERS: u64 = 0x4000_0000_e9ae_6b74;
/// Steps guaranteed to fire if their trigger never arrives before end.
pub const TRIGGERS_GUARANTEED: u64 = 0x4000_0000_e9ae_6b75;
/// The steps that run on every trigger instead of once per run. It is a map
/// from step number to a yes, and only the presence of the key counts.
pub const REPEATABLE_STEPS: u64 = 0x4000_0001_abe5_0c32;
/// Target animation note trigger map (note id -> step numbers).
pub const TRIGGERS_TARGET_NOTE: u64 = 0x4000_0001_9934_ceb1;
/// Projectile-collision trigger map (projectile name -> step numbers).
pub const TRIGGERS_PROJECTILE_COLLIDE: u64 = 0x4000_0001_be54_e580;
/// Projectile-near trigger map (projectile name -> step numbers).
pub const TRIGGERS_PROJECTILE_NEAR: u64 = 0x4000_0001_be54_e581;
/// Projectile-timeout trigger map (projectile name -> step numbers).
pub const TRIGGERS_PROJECTILE_TIMEOUT: u64 = 0x4000_0009_1a77_79f7;
/// Steps that fire when the appearance script ends.
pub const TRIGGERS_ON_END: u64 = 0x4000_000e_617f_1d5f;

/// Step flag indicating whether the step waits for a trigger.
pub const STEP_HAS_TRIGGER: u64 = 0x4000_0000_fb87_82f4;
/// A step's command list (`effAppearanceActions`).
pub const COMMANDS: u64 = 0x4000_0006_efa6_aed2;
/// A step's condition list (`effAppearanceConditions`).
pub const CONDITIONS: u64 = 0x4000_0006_efa6_aed3;
/// A command's kind (`effAppAction_*`).
pub const COMMAND_KIND: u64 = 0x4000_0006_efa6_aecb;
/// A condition's kind (`effAppCondition_*`).
pub const CONDITION_KIND: u64 = 0x4000_0006_efa6_aed0;
/// Typed parameter maps on command and condition objects.
pub const COMMAND_FLOATS: u64 = 0x4000_0006_efa6_aed7;
pub const COMMAND_INTS: u64 = 0x4000_0006_efa6_aed8;
pub const COMMAND_TIMES: u64 = 0x4000_0006_efa6_aed9;
pub const COMMAND_STRINGS: u64 = 0x4000_0006_efa6_aeda;
pub const COMMAND_BOOLS: u64 = 0x4000_0006_efa6_aee2;
pub const COMMAND_STRING_LISTS: u64 = 0x4000_0006_efa6_aefc;
pub const COMMAND_INT_LISTS: u64 = 0x4000_0006_efa6_aefd;

// All 27 `effAppAction_*` command kinds (`client.gom` `0x40000006efa6aec6`, 1-based).
pub const CAMERA_SHAKE: i64 = 2;
pub const DRAW_WEAPON: i64 = 3;
pub const INCREMENT_SHARED_VAR: i64 = 4;
pub const PLAY_ACTION: i64 = 5;
pub const PLAY_FX: i64 = 6;
pub const LAUNCH_PROJECTILE: i64 = 7;
pub const PLAY_STUN_ANIM: i64 = 8;
pub const ROLL: i64 = 9;
pub const SET_HIT_NOTE: i64 = 10;
pub const STOP_FX: i64 = 11;
pub const STOW_WEAPON: i64 = 12;
pub const TURN_WEAPON_OFF: i64 = 13;
pub const TURN_WEAPON_ON: i64 = 14;
pub const POP_WEAPON_OUT: i64 = 15;
pub const POP_WEAPON_IN: i64 = 16;
pub const PLAY_GRUNT: i64 = 17;
pub const REPLAY_APPEARANCE: i64 = 18;
pub const SKIP_NEXT_RESULT: i64 = 19;
pub const GET_NEXT_RESULT: i64 = 20;
pub const SET_VAR: i64 = 21;
pub const PLAY_BARK: i64 = 22;
pub const PLAY_SOUND: i64 = 23;
pub const PLAY_FF_SHIP_FX: i64 = 24;
pub const PLAY_FF_SHIP_PROJECTILE: i64 = 25;
pub const SET_DYE_OVERRIDE: i64 = 26;
pub const PLAY_AOE_WARNING_FX: i64 = 27;

// Key parameter IDs from `effAppParam_*` (`client.gom` `0x40000006efa6aec8`, 1-based).
pub const KEY_MAGNITUDE: i64 = 2;
pub const KEY_DURATION: i64 = 3;
pub const KEY_ACTOR: i64 = 4;
pub const KEY_VAR_NAME: i64 = 5;
pub const KEY_STUN_ANIM: i64 = 8;
pub const KEY_PRIORITY: i64 = 9;
pub const KEY_HIT_NOTE: i64 = 10;
pub const KEY_ACTION: i64 = 11;
pub const KEY_OVERLAY: i64 = 12;
pub const KEY_WHO: i64 = 13; // effAppParam_IsCasterRanged (0, 1 or 2); not who plays an animation
pub const KEY_PRIORITY_CLASS: i64 = 17;
pub const KEY_INTERRUPTING: i64 = 20;
pub const KEY_FX: i64 = 21;
pub const KEY_FX_CASTER_BONE: i64 = 22;
pub const KEY_FX_TARGET_BONE: i64 = 23;
pub const KEY_FX_CASTER: i64 = 26;
pub const KEY_FX_TARGET: i64 = 27;
pub const KEY_IS_LOOPING: i64 = 30;
pub const KEY_FX_PARAMS: i64 = 31;
pub const KEY_FX_HANDLE: i64 = 32;
pub const KEY_VAR_VALUES: i64 = 33;
pub const KEY_FX_CASTER_BONE_VAR: i64 = 39;
pub const KEY_FX_TARGET_BONE_VAR: i64 = 40;
pub const KEY_FX_VAR_PARAMS: i64 = 43; // effAppParam_VarDynamicData
pub const KEY_PROJ_KIND: i64 = 44; // effAppParam_ModelSpec
pub const KEY_PROJ_TARGET_BONE: i64 = 46; // effAppParam_ToBone
pub const KEY_PROJ_TARGET_BONE_VAR: i64 = 47;
pub const KEY_PROJ_TRAJECTORY: i64 = 48; // effAppParam_ProjectileTrajectory
pub const KEY_PROJ_NEAR_DIST: i64 = 49; // effAppParam_NearDistance (previously misnamed KEY_PROJ_ARC)
pub const KEY_PROJ_ARC: i64 = 49; // kept for backward compatibility
pub const KEY_PROJ_SPEED: i64 = 50; // effAppParam_Speed
pub const KEY_PROJ_USE_SERVER_TIME: i64 = 51;
pub const KEY_PROJ_CONSTANT_TIME: i64 = 52;
pub const KEY_PROJ_NAME: i64 = 53;
pub const KEY_PROJ_CASTER: i64 = 54; // effAppParam_FromActor
pub const KEY_PROJ_TARGET: i64 = 55; // effAppParam_ToActor
pub const KEY_PROJ_SOURCE_BONE: i64 = 56; // effAppParam_FromBone
pub const KEY_PROJ_SOURCE_BONE_VAR: i64 = 57;
pub const KEY_WEAPON_SLOT: i64 = 60;
pub const KEY_FX_DYN_BIND: i64 = 64; // effAppParam_Implicit_DynamicData
pub const KEY_GRUNT_EVENT: i64 = 77;
pub const KEY_PROJ_START_OFFSET: i64 = 78;
pub const KEY_FX_PRIORITY: i64 = 85;
pub const KEY_FX_CHANNEL: i64 = 86;
pub const KEY_CASTER_CLIP_START: i64 = 87;
pub const KEY_CASTER_CLIP_END: i64 = 88;
pub const KEY_TARGET_CLIP_START: i64 = 89;
pub const KEY_TARGET_CLIP_END: i64 = 90;
pub const KEY_CASTER_CLIP_SPEED: i64 = 103;
pub const KEY_TARGET_CLIP_SPEED: i64 = 104;

/// The effect that only plays a sound.
pub const SOUND_FX: &str = "audio_ability_general_dummy";

/// An ability record's field that lists the effect scripts it runs.
pub const ABILITY_SCRIPTS: u64 = 0x4000_0002_f5e6_dc5c;
pub const SCRIPT_NAME: u64 = 0x4000_0002_f5e6_dc5a;

/// Who plays an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Caster,
    Target,
}

/// All 19 `effAppActor_*` actor roles (`client.gom` `0x40000006efa6aed5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorRole {
    Global,
    Caster,
    Target,
    World,
    GroundTarget,
    PreviousTarget,
    CasterPrimaryMelee,
    CasterSecondaryMelee,
    CasterPrimaryRanged,
    CasterSecondaryRanged,
    TargetPrimaryMelee,
    TargetSecondaryMelee,
    TargetPrimaryRanged,
    TargetSecondaryRanged,
    Projectile,
    CasterOffset,
    StraightShot,
    None,
}

impl ActorRole {
    pub fn from_enum_id(id: i64) -> Option<Self> {
        Some(match id {
            2 => Self::Global,
            3 => Self::Caster,
            4 => Self::Target,
            5 => Self::World,
            6 => Self::GroundTarget,
            7 => Self::PreviousTarget,
            8 => Self::CasterPrimaryMelee,
            9 => Self::CasterSecondaryMelee,
            10 => Self::CasterPrimaryRanged,
            11 => Self::CasterSecondaryRanged,
            12 => Self::TargetPrimaryMelee,
            13 => Self::TargetSecondaryMelee,
            14 => Self::TargetPrimaryRanged,
            15 => Self::TargetSecondaryRanged,
            16 => Self::Projectile,
            17 => Self::CasterOffset,
            18 => Self::StraightShot,
            19 => Self::None,
            _ => return None,
        })
    }

    /// Maps an actor role to the coarse `Caster` / `Target` side.
    pub fn to_who(self) -> Option<Who> {
        match self {
            Self::Caster
            | Self::CasterPrimaryMelee
            | Self::CasterSecondaryMelee
            | Self::CasterPrimaryRanged
            | Self::CasterSecondaryRanged
            | Self::CasterOffset => Some(Who::Caster),
            Self::Target
            | Self::GroundTarget
            | Self::PreviousTarget
            | Self::TargetPrimaryMelee
            | Self::TargetSecondaryMelee
            | Self::TargetPrimaryRanged
            | Self::TargetSecondaryRanged => Some(Who::Target),
            _ => None,
        }
    }
}

/// All 13 `effAppImplicitVar_*` dynamic bindings (`client.gom` `0x4000000753adff6c`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImplicitVar {
    EffectCharges,
    TargetRange,
    WeaponSocketMelee,
    WeaponSocketRanged,
    PrimaryMeleeData,
    SecondaryMeleeData,
    PrimaryRangedData,
    SecondaryRangedData,
    ServerTravelTime,
    ResultNumber,
    TrooperAmmoType,
    SeekerDroidRangeScale,
}

impl ImplicitVar {
    pub fn from_enum_id(id: i64) -> Option<Self> {
        Some(match id {
            2 => Self::EffectCharges,
            3 => Self::TargetRange,
            4 => Self::WeaponSocketMelee,
            5 => Self::WeaponSocketRanged,
            6 => Self::PrimaryMeleeData,
            7 => Self::SecondaryMeleeData,
            8 => Self::PrimaryRangedData,
            9 => Self::SecondaryRangedData,
            10 => Self::ServerTravelTime,
            11 => Self::ResultNumber,
            12 => Self::TrooperAmmoType,
            13 => Self::SeekerDroidRangeScale,
            _ => return None,
        })
    }
}

/// Projectile trajectory mode from `effAppProjectileTrajectory_*` (`key 48`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectileTrajectory {
    #[default]
    Default,
    Ground,
    Straight,
    Miss,
}

impl ProjectileTrajectory {
    pub fn from_enum_id(id: i64) -> Self {
        match id {
            3 => Self::Ground,
            4 => Self::Straight,
            5 => Self::Miss,
            _ => Self::Default,
        }
    }
}

/// A step condition from `effAppearanceConditions` (`0x40000006efa6aed3`).
#[derive(Debug, Clone, PartialEq)]
pub struct StepCondition {
    /// Condition enum ID from `effAppCondition_*` (`1..=43`).
    pub kind: i64,
    /// Optional variable name (`KEY_VAR_NAME = 5`).
    pub var_name: Option<String>,
    /// Optional string values (`KEY_VAR_VALUES = 33`).
    pub values: Vec<String>,
    /// Optional integer IDs (weapon types `62`, body types `63`, effect results `59`, etc.).
    pub int_values: Vec<i64>,
    /// Optional float parameters (e.g. `PercentChance` key `80`).
    pub float_values: Vec<(i64, f32)>,
    /// Integer parameters by key, such as the actor (key 4), the weapon
    /// slot (key 60) or a step number (key 58).
    pub ints: Vec<(i64, i64)>,
    /// Integer list parameters by key, such as the combat results (key 59),
    /// the weapon types (key 62) or the body types (key 63).
    pub int_lists: Vec<(i64, Vec<i64>)>,
    /// Bool parameters by key, such as "weapon drawn" (key 61).
    pub bools: Vec<(i64, bool)>,
}

impl StepCondition {
    /// The integer parameter `key`.
    pub fn int(&self, key: i64) -> Option<i64> {
        self.ints.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    /// The integer list parameter `key`, empty when absent.
    pub fn int_list(&self, key: i64) -> &[i64] {
        self.int_lists
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[])
    }

    /// The float parameter `key`.
    pub fn float(&self, key: i64) -> Option<f32> {
        self.float_values
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
    }

    /// The bool parameter `key`, false when absent.
    pub fn flag(&self, key: i64) -> bool {
        self.bools.iter().any(|(k, v)| *k == key && *v)
    }
}

/// A `SetVar` command (`COMMAND_KIND = 21`): sets a script variable.
#[derive(Debug, Clone, PartialEq)]
pub struct SetVarCmd {
    pub var_name: String,
    pub value: String,
    pub step: usize,
}

/// A camera shake command (`COMMAND_KIND = 2`).
#[derive(Debug, Clone, PartialEq)]
pub struct CameraShake {
    pub magnitude: f32,
    pub duration: f32,
    pub actor: Option<ActorRole>,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// A stop-FX command (`COMMAND_KIND = 11`).
#[derive(Debug, Clone, PartialEq)]
pub struct StopFx {
    pub handle: String,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// A hit-note trigger command (`COMMAND_KIND = 10`).
#[derive(Debug, Clone, PartialEq)]
pub struct HitNote {
    pub note: u32,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// One action a script asks a body to play (`COMMAND_KIND = 5` or `8`).
#[derive(Debug, Clone, PartialEq)]
pub struct PlayAction {
    /// The action's name in the action table.
    pub action: String,
    /// True for the target's animation (`effAppParam_TargetAnim`, string
    /// key 12), false for the caster's (`effAppParam_CasterAnim`, key 11).
    pub overlay: bool,
    pub who: Who,
    /// The step it sits in, counted from 1.
    pub step: usize,
    /// The trigger number that starts its step, or `None` for step 1.
    pub trigger: Option<u32>,
    /// Clip start time in seconds: the caster's (key 87) or the target's
    /// (key 89), by `who`.
    pub float_87: Option<f32>,
    /// Clip end time in seconds: key 88 or key 90.
    pub clip_end: Option<f32>,
    /// Clip playback speed multiplier: key 103 or key 104.
    pub clip_speed: Option<f32>,
}

/// One effect or sound a script starts (`COMMAND_KIND = 6`, `7`, `23`, `24`, `25`).
#[derive(Debug, Clone, PartialEq)]
pub struct PlayFx {
    /// The effect's name, such as `abilities/all/all_dynamic_sparks_thin`.
    pub fx: String,
    /// Static parameters as name and value pairs (`effAppParam_DynamicData`, key 31).
    /// A parameter that reads a rolled variable holds the roll's most likely
    /// value here. [`Script::rolled_params`] names the variable, and whoever
    /// runs the script puts the value of the roll in its place.
    pub params: Vec<(String, String)>,
    /// Implicit runtime bindings (`effAppParam_Implicit_DynamicData`, key 64).
    pub implicit_bindings: Vec<(String, ImplicitVar)>,
    /// Optional handle name (`effAppParam_VarName`, key 5) for `StopFX`.
    pub handle: Option<String>,
    /// True when `effAppParam_IsLooping` (key 30) is set.
    pub is_looping: bool,
    /// Effect priority (`effAppParam_FxPriority`, key 85: 1=Low, 2=Medium, 3=High, 4=Critical).
    pub fx_priority: i64,
    /// Effect channel (`effAppParam_FxChannel`, key 86: 1=None, 2=Electric, 3=Fire, 4=Kinetic, 5=Freeze, 6=Heal).
    pub fx_channel: i64,
    /// The step it sits in, counted from 1.
    pub step: usize,
    /// The trigger number that starts its step, or `None` for step 1.
    pub trigger: Option<u32>,
    /// Coarse override for the `.fxspec`'s `CASTER` slot.
    pub fx_caster: Option<Who>,
    /// Coarse override for the `.fxspec`'s `TARGET` slot.
    pub fx_target: Option<Who>,
    /// Exact actor role for the `.fxspec`'s `CASTER` slot (`effAppActor_*`).
    pub fx_caster_role: Option<ActorRole>,
    /// Exact actor role for the `.fxspec`'s `TARGET` slot (`effAppActor_*`).
    pub fx_target_role: Option<ActorRole>,
    /// Optional caster attach bone override from `COMMAND_STRINGS[22]` / `[56]`.
    pub caster_bone: Option<String>,
    /// Optional target attach bone override from `COMMAND_STRINGS[23]` / `[46]`.
    pub target_bone: Option<String>,
    /// The script variable that holds the caster bone, from
    /// `COMMAND_STRINGS[39]` / `[57]`. It wins over `caster_bone`.
    pub caster_bone_var: Option<String>,
    /// The script variable that holds the target bone, from
    /// `COMMAND_STRINGS[40]` / `[47]`. It wins over `target_bone`.
    pub target_bone_var: Option<String>,
    /// True when this step is triggered by projectile collision or proximity.
    pub on_projectile_hit: bool,
    /// True when this step is triggered when the appearance script ends.
    pub on_appearance_end: bool,
    /// Projectile speed in HeroEngine units/sec (`effAppParam_Speed`, key 50).
    pub projectile_speed: Option<f32>,
    /// Legacy parabolic arc field (`None` for standard `PlayProjectile` where key 49 is `NearDistance`).
    pub projectile_arc: Option<f32>,
    /// Projectile proximity trigger distance in HeroEngine units (`effAppParam_NearDistance`, key 49).
    pub projectile_near_distance: Option<f32>,
    /// Projectile trajectory mode (`effAppParam_ProjectileTrajectory`, key 48).
    pub projectile_trajectory: ProjectileTrajectory,
    /// Named projectile handle (`effAppParam_ProjectileName`, key 53) for collide/near triggers.
    pub projectile_name: Option<String>,
    /// Constant projectile flight duration in seconds (`effAppparam_ConstantTime`, key 52).
    pub projectile_constant_time: Option<f32>,
    /// Forward launch offset in HeroEngine units (`effAppParam_ProjectileStartOffset`, key 78).
    pub projectile_start_offset: f32,
    /// Whether the projectile takes its flight time from the server when the
    /// server gives one.
    pub projectile_server_time: bool,
}

impl PlayFx {
    /// Whether the command launches a projectile. It then has a speed or a
    /// constant flight time.
    pub fn is_projectile(&self) -> bool {
        self.projectile_speed.is_some() || self.projectile_constant_time.is_some()
    }

    /// The Wwise event the effect plays, when it names one.
    pub fn sound(&self) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("@audio"))
            .map(|(_, v)| v.as_str().trim_end_matches(',').trim())
            .filter(|v| !v.is_empty())
    }
}

/// A weapon draw/stow/toggle command from an `epp` script.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponEvent {
    pub kind: i64,
    pub actor: Option<ActorRole>,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// A combat grunt or conversation bark command (`PLAY_GRUNT` / `PLAY_BARK`).
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceCue {
    pub is_bark: bool,
    pub grunt_event: Option<i64>,
    pub always_play_sound: bool,
    pub bark_cnv: Option<String>,
    pub bark_line: Option<i64>,
    pub bark_broadcast_filter: Option<i64>,
    pub actor: Option<ActorRole>,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// A weighted random roll (`COMMAND_KIND = 9`, `ROLL`) assigning a script variable.
#[derive(Debug, Clone, PartialEq)]
pub struct RollCmd {
    pub var_name: String,
    pub choices: Vec<(String, i64)>,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// A parameter of an effect that takes its value from a rolled variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RolledParam {
    /// The effect's index in [`Script::effects`].
    pub effect: usize,
    /// The parameter's index in [`PlayFx::params`].
    pub param: usize,
    /// The variable that a [`RollCmd`] sets when its step runs.
    pub var_name: String,
}

/// A shared counter increment (`COMMAND_KIND = 4`, `INCREMENT_SHARED_VAR`).
#[derive(Debug, Clone, PartialEq)]
pub struct IncrementVarCmd {
    pub var_name: String,
    pub increment: i64,
    pub modulo: i64,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// A dye override command (`COMMAND_KIND = 26`, `SET_DYE_OVERRIDE`).
#[derive(Debug, Clone, PartialEq)]
pub struct DyeOverrideCmd {
    pub source: Option<ActorRole>,
    pub target: Option<ActorRole>,
    pub dye_id: i64,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// An area-effect warning FX command (`COMMAND_KIND = 27`, `PLAY_AOE_WARNING_FX`).
#[derive(Debug, Clone, PartialEq)]
pub struct AoeWarningCmd {
    pub fx: String,
    pub caster: Option<ActorRole>,
    pub target: Option<ActorRole>,
    pub dynamic_data: Vec<(String, String)>,
    pub duration_ms: Option<i64>,
    pub warning_duration_ms: Option<i64>,
    pub step: usize,
    pub trigger: Option<u32>,
}

/// What an effect script plays, in step order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Script {
    pub actions: Vec<PlayAction>,
    /// The effects, projectiles, and sounds it starts.
    pub effects: Vec<PlayFx>,
    /// Explicit `StopFX` commands referencing a handle name.
    pub stop_effects: Vec<StopFx>,
    /// Area-effect warning FX commands (`PLAY_AOE_WARNING_FX`, kind `27`).
    pub aoe_warnings: Vec<AoeWarningCmd>,
    /// Camera shake commands.
    pub camera_shakes: Vec<CameraShake>,
    /// Hit-note trigger commands (`SetHitNote`).
    pub hit_notes: Vec<HitNote>,
    /// Weapon draw/stow/ignite commands.
    pub weapon_events: Vec<WeaponEvent>,
    /// Combat grunt and bark voice cues.
    pub voice_cues: Vec<VoiceCue>,
    /// Weighted random variable rolls (`ROLL`).
    pub rolls: Vec<RollCmd>,
    /// The effect parameters that read a rolled variable.
    pub rolled_params: Vec<RolledParam>,
    /// Shared variable increments (`INCREMENT_SHARED_VAR`).
    pub increments: Vec<IncrementVarCmd>,
    /// Dye override commands (`SET_DYE_OVERRIDE`).
    pub dye_overrides: Vec<DyeOverrideCmd>,
    /// Whether the script contains `REPLAY_APPEARANCE` (`18`).
    pub replays_appearance: bool,
    /// The result commands, as the step and the command kind:
    /// `ReplayAppearance` (18), `SkipNextResult` (19) or `GetNextResult` (20).
    pub result_ops: Vec<(usize, i64)>,
    /// The `SetVar` commands.
    pub set_vars: Vec<SetVarCmd>,
    /// Number of `SKIP_NEXT_RESULT` (`19`) / `GET_NEXT_RESULT` (`20`) result-queue steps.
    pub result_queue_ops: u32,
    /// Step conditions indexed by 1-based step number.
    pub step_conditions: Vec<(usize, Vec<StepCondition>)>,
    /// Per-step `effAppearanceSubScheduleHasTrigger` flag (`1`-based step -> bool).
    pub step_has_trigger: Vec<(usize, bool)>,
    /// Combined trigger map (legacy convenience view across the caster and target maps).
    pub triggers: Vec<(u32, Vec<usize>)>,
    /// Caster animation note trigger map (`TRIGGERS`).
    pub triggers_oneshot: Vec<(u32, Vec<usize>)>,
    /// The steps that run on every trigger (`REPEATABLE_STEPS`), in step
    /// order. Every other note step runs once per run.
    pub repeatable_steps: Vec<usize>,
    /// Target animation note trigger map (`TRIGGERS_TARGET_NOTE`).
    pub triggers_target_note: Vec<(u32, Vec<usize>)>,
    /// Projectile collide trigger map keyed by `ProjectileName`. The steps
    /// under an empty name are for the projectiles no other entry names.
    pub projectile_collide_by_name: Vec<(String, Vec<usize>)>,
    /// Projectile near trigger map, keyed in the same way.
    pub projectile_near_by_name: Vec<(String, Vec<usize>)>,
    /// Projectile timeout trigger map, keyed in the same way.
    pub projectile_timeout_by_name: Vec<(String, Vec<usize>)>,
    /// Steps executed when the appearance script ends (`TRIGGERS_ON_END`).
    pub on_appearance_end_steps: Vec<usize>,
    /// Steps guaranteed to fire before script end.
    pub guaranteed_steps: Vec<usize>,
    /// How many steps the script has.
    pub steps: usize,
}

impl Script {
    /// The actions the caster plays.
    pub fn caster_actions(&self) -> impl Iterator<Item = &PlayAction> {
        self.actions.iter().filter(|a| a.who == Who::Caster)
    }

    /// The actions the target plays.
    pub fn target_actions(&self) -> impl Iterator<Item = &PlayAction> {
        self.actions.iter().filter(|a| a.who == Who::Target)
    }

    /// Whether some step launches a projectile.
    pub fn launches_projectile(&self) -> bool {
        self.effects.iter().any(PlayFx::is_projectile)
    }

    /// Whether `step` runs on every trigger instead of once per run.
    pub fn is_repeatable(&self, step: usize) -> bool {
        self.repeatable_steps.contains(&step)
    }

    /// The trigger that starts step `step`, if any.
    pub fn trigger_of(&self, step: usize) -> Option<u32> {
        self.triggers
            .iter()
            .find(|(_, steps)| steps.contains(&step))
            .map(|(event, _)| *event)
    }

    /// Returns the conditions attached to 1-based `step`, if any.
    pub fn conditions_of(&self, step: usize) -> &[StepCondition] {
        self.step_conditions
            .iter()
            .find(|(s, _)| *s == step)
            .map(|(_, conds)| conds.as_slice())
            .unwrap_or(&[])
    }
}

fn field(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn key(v: &Value) -> Option<i64> {
    match v {
        Value::Int(k) | Value::Enum(k) => Some(*k),
        _ => None,
    }
}

fn map_get(fields: &[Field], id: u64, k: i64) -> Option<&Value> {
    match field(fields, id) {
        Some(Value::Map(entries)) => entries
            .iter()
            .find(|(mk, _)| key(mk) == Some(k))
            .map(|(_, v)| v),
        _ => None,
    }
}

fn read_conditions(step_fields: &[Field]) -> Vec<StepCondition> {
    let Some(Value::List(conds)) = field(step_fields, CONDITIONS) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for cond in conds {
        let Value::Object(cf) = cond else {
            continue;
        };
        let Some(kind) = field(cf, CONDITION_KIND).and_then(key) else {
            continue;
        };
        let var_name = match map_get(cf, COMMAND_STRINGS, KEY_VAR_NAME) {
            Some(Value::Str(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
            _ => None,
        };
        let mut values = Vec::new();
        if let Some(Value::Str(s)) = map_get(cf, COMMAND_STRINGS, KEY_VAR_VALUES)
            && !s.trim().is_empty()
        {
            values.push(s.trim().to_string());
        }
        if let Some(Value::List(items)) = map_get(cf, COMMAND_STRING_LISTS, KEY_VAR_VALUES) {
            for item in items {
                if let Value::Str(s) = item
                    && !s.trim().is_empty()
                {
                    values.push(s.trim().to_string());
                }
            }
        }
        let mut int_values = Vec::new();
        let mut int_lists = Vec::new();
        if let Some(Value::Map(entries)) = field(cf, COMMAND_INT_LISTS) {
            for (k, v) in entries {
                if let Value::List(items) = v {
                    let list: Vec<i64> = items.iter().filter_map(key).collect();
                    int_values.extend(list.iter().copied());
                    if let Some(k) = key(k) {
                        int_lists.push((k, list));
                    }
                }
            }
        }
        let mut ints = Vec::new();
        if let Some(Value::Map(entries)) = field(cf, COMMAND_INTS) {
            for (k, v) in entries {
                if let Some(n) = key(v) {
                    int_values.push(n);
                    if let Some(k) = key(k) {
                        ints.push((k, n));
                    }
                }
            }
        }
        let mut bools = Vec::new();
        if let Some(Value::Map(entries)) = field(cf, COMMAND_BOOLS) {
            for (k, v) in entries {
                if let (Some(k), Value::Bool(b)) = (key(k), v) {
                    bools.push((k, *b));
                }
            }
        }
        let mut float_values = Vec::new();
        if let Some(Value::Map(entries)) = field(cf, COMMAND_FLOATS) {
            for (k, v) in entries {
                if let (Some(ki), Value::Float(fv)) = (key(k), v) {
                    float_values.push((ki, *fv));
                }
            }
        }
        out.push(StepCondition {
            kind,
            var_name,
            values,
            int_values,
            float_values,
            ints,
            int_lists,
            bools,
        });
    }
    out
}

/// Reads a script's fields.
pub fn read(fields: &[Field]) -> Script {
    let mut script = Script::default();
    for (trig_field, bucket) in [(TRIGGERS, 0u8), (TRIGGERS_TARGET_NOTE, 1u8)] {
        if let Some(Value::Map(entries)) = field(fields, trig_field) {
            for (k, v) in entries {
                let (Some(trigger), Value::List(steps)) = (key(k), v) else {
                    continue;
                };
                let steps: Vec<usize> = steps
                    .iter()
                    .filter_map(key)
                    .filter_map(|s| usize::try_from(s).ok())
                    .collect();
                if let Ok(trigger) = u32::try_from(trigger) {
                    match bucket {
                        0 => script.triggers_oneshot.push((trigger, steps.clone())),
                        _ => script.triggers_target_note.push((trigger, steps.clone())),
                    }
                    script.triggers.push((trigger, steps));
                }
            }
        }
    }
    if let Some(Value::Map(entries)) = field(fields, REPEATABLE_STEPS) {
        script.repeatable_steps = entries
            .iter()
            .filter_map(|(k, _)| key(k))
            .filter_map(|s| usize::try_from(s).ok())
            .collect();
        script.repeatable_steps.sort_unstable();
    }
    if let Some(Value::List(steps)) = field(fields, TRIGGERS_GUARANTEED) {
        for s in steps
            .iter()
            .filter_map(key)
            .filter_map(|s| usize::try_from(s).ok())
        {
            if !script.guaranteed_steps.contains(&s) {
                script.guaranteed_steps.push(s);
            }
        }
    }
    let mut proj_hit_steps: Vec<usize> = Vec::new();
    for (proj_field, bucket) in [
        (TRIGGERS_PROJECTILE_COLLIDE, 0u8),
        (TRIGGERS_PROJECTILE_NEAR, 1u8),
        (TRIGGERS_PROJECTILE_TIMEOUT, 2u8),
    ] {
        if let Some(Value::Map(entries)) = field(fields, proj_field) {
            for (k, v) in entries {
                let proj_name = match k {
                    Value::Str(s) => s.trim().to_string(),
                    _ => String::new(),
                };
                if let Value::List(steps) = v {
                    let parsed: Vec<usize> = steps
                        .iter()
                        .filter_map(key)
                        .filter_map(|s| usize::try_from(s).ok())
                        .collect();
                    for &s in &parsed {
                        if !proj_hit_steps.contains(&s) {
                            proj_hit_steps.push(s);
                        }
                    }
                    if !parsed.is_empty() {
                        match bucket {
                            0 => script.projectile_collide_by_name.push((proj_name, parsed)),
                            1 => script.projectile_near_by_name.push((proj_name, parsed)),
                            _ => script.projectile_timeout_by_name.push((proj_name, parsed)),
                        }
                    }
                }
            }
        }
    }
    let mut end_steps: Vec<usize> = Vec::new();
    if let Some(Value::List(steps)) = field(fields, TRIGGERS_ON_END) {
        for s in steps
            .iter()
            .filter_map(key)
            .filter_map(|s| usize::try_from(s).ok())
        {
            if !end_steps.contains(&s) {
                end_steps.push(s);
            }
        }
    }
    script.on_appearance_end_steps = end_steps.clone();
    let Some(Value::List(steps)) = field(fields, STEPS) else {
        return script;
    };
    script.steps = field(fields, STEP_COUNT)
        .and_then(key)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(steps.len());
    for (idx, step) in steps.iter().enumerate() {
        if let Value::Object(sf) = step {
            let has_trig = matches!(field(sf, STEP_HAS_TRIGGER), Some(Value::Bool(true)));
            script.step_has_trigger.push((idx + 1, has_trig));
        }
    }
    let mut script_vars: Vec<(String, String)> = Vec::new();
    let mut rolled_vars: Vec<String> = Vec::new();
    for step in steps {
        let Value::Object(step_fields) = step else {
            continue;
        };
        let Some(Value::List(commands)) = field(step_fields, COMMANDS) else {
            continue;
        };
        for command in commands {
            let Value::Object(c) = command else {
                continue;
            };
            let kind_pre = field(c, COMMAND_KIND).and_then(key);
            if kind_pre == Some(SET_VAR)
                && let Some(Value::Str(k)) = map_get(c, COMMAND_STRINGS, KEY_VAR_NAME)
                && let Some(Value::Str(v)) = map_get(c, COMMAND_STRINGS, KEY_VAR_VALUES)
                && !k.trim().is_empty()
                && !v.trim().is_empty()
            {
                script_vars.push((k.trim().to_string(), v.trim().to_string()));
            } else if kind_pre == Some(ROLL)
                && let Some(Value::Str(k)) = map_get(c, COMMAND_STRINGS, KEY_VAR_NAME)
                && !k.trim().is_empty()
            {
                // The roll happens when its step runs. Until then, a reader of
                // the script sees the most likely value.
                if let Some((likely, _)) = roll_choices(c).into_iter().max_by_key(|(_, w)| *w) {
                    script_vars.push((k.trim().to_string(), likely));
                    rolled_vars.push(k.trim().to_string());
                }
            } else if kind_pre == Some(INCREMENT_SHARED_VAR)
                && let Some(Value::Str(k)) = map_get(c, COMMAND_STRINGS, KEY_VAR_NAME)
                && !k.trim().is_empty()
            {
                let inc = map_get(c, COMMAND_INTS, 6).and_then(key).unwrap_or(1);
                let modulo = map_get(c, COMMAND_INTS, 7)
                    .and_then(key)
                    .unwrap_or(2)
                    .max(1);
                script_vars.push((k.trim().to_string(), (inc % modulo).to_string()));
            }
        }
    }
    for (at, step) in steps.iter().enumerate() {
        let number = at + 1;
        let Value::Object(step_fields) = step else {
            continue;
        };
        let conds = read_conditions(step_fields);
        if !conds.is_empty() {
            script.step_conditions.push((number, conds));
        }
        let Some(Value::List(commands)) = field(step_fields, COMMANDS) else {
            continue;
        };
        for command in commands {
            let Value::Object(c) = command else {
                continue;
            };
            let kind = field(c, COMMAND_KIND).and_then(key);
            let text = |k| match map_get(c, COMMAND_STRINGS, k) {
                Some(Value::Str(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
                _ => None,
            };
            let role = |k| {
                map_get(c, COMMAND_INTS, k)
                    .and_then(key)
                    .and_then(ActorRole::from_enum_id)
            };
            match kind {
                Some(PLAY_FX | PLAY_SOUND | PLAY_FF_SHIP_FX) => {
                    let fx = text(KEY_FX).or_else(|| {
                        if kind == Some(PLAY_SOUND) {
                            Some(SOUND_FX.to_string())
                        } else {
                            None
                        }
                    });
                    if let Some(fx) = fx {
                        let (params, implicit_bindings, from_vars) = fx_params(c, &script_vars);
                        note_rolled(&mut script, &rolled_vars, from_vars);
                        let caster_role = role(KEY_FX_CASTER);
                        let target_role = role(KEY_FX_TARGET);
                        let is_looping = matches!(
                            map_get(c, COMMAND_BOOLS, KEY_IS_LOOPING),
                            Some(Value::Bool(true))
                        );
                        let fx_priority = map_get(c, COMMAND_INTS, KEY_FX_PRIORITY)
                            .and_then(key)
                            .unwrap_or(2);
                        let fx_channel = map_get(c, COMMAND_INTS, KEY_FX_CHANNEL)
                            .and_then(key)
                            .unwrap_or(1);
                        script.effects.push(PlayFx {
                            fx,
                            params,
                            implicit_bindings,
                            handle: text(KEY_VAR_NAME),
                            is_looping,
                            fx_priority,
                            fx_channel,
                            step: number,
                            trigger: None,
                            fx_caster: caster_role.and_then(ActorRole::to_who),
                            fx_target: target_role.and_then(ActorRole::to_who),
                            fx_caster_role: caster_role,
                            fx_target_role: target_role,
                            caster_bone: text(KEY_FX_CASTER_BONE),
                            target_bone: text(KEY_FX_TARGET_BONE),
                            caster_bone_var: text(KEY_FX_CASTER_BONE_VAR),
                            target_bone_var: text(KEY_FX_TARGET_BONE_VAR),
                            on_projectile_hit: proj_hit_steps.contains(&number),
                            on_appearance_end: end_steps.contains(&number),
                            projectile_speed: None,
                            projectile_arc: None,
                            projectile_near_distance: None,
                            projectile_trajectory: ProjectileTrajectory::Default,
                            projectile_name: None,
                            projectile_constant_time: None,
                            projectile_start_offset: 0.0,
                            projectile_server_time: false,
                        });
                    }
                }
                Some(LAUNCH_PROJECTILE | PLAY_FF_SHIP_PROJECTILE) => {
                    let fx_name = text(KEY_FX).or_else(|| text(KEY_PROJ_KIND));
                    if let Some(fx) = fx_name {
                        let (params, implicit_bindings, from_vars) = fx_params(c, &script_vars);
                        note_rolled(&mut script, &rolled_vars, from_vars);
                        let caster_role = role(KEY_PROJ_CASTER);
                        let target_role = role(KEY_PROJ_TARGET);
                        let speed = match map_get(c, COMMAND_FLOATS, KEY_PROJ_SPEED) {
                            Some(Value::Float(x)) if *x > 0.0 => Some(*x),
                            _ => None,
                        };
                        let near_dist = match map_get(c, COMMAND_FLOATS, KEY_PROJ_NEAR_DIST) {
                            Some(Value::Float(x)) if *x > 0.0 => Some(*x),
                            _ => None,
                        };
                        let server_time = matches!(
                            map_get(c, COMMAND_BOOLS, KEY_PROJ_USE_SERVER_TIME),
                            Some(Value::Bool(true))
                        );
                        let start_offset = match map_get(c, COMMAND_FLOATS, KEY_PROJ_START_OFFSET) {
                            Some(Value::Float(x)) if *x > 0.0 => *x,
                            _ => 0.0,
                        };
                        let trajectory = map_get(c, COMMAND_INTS, KEY_PROJ_TRAJECTORY)
                            .and_then(key)
                            .map(ProjectileTrajectory::from_enum_id)
                            .unwrap_or_default();
                        let constant_time = match map_get(c, COMMAND_TIMES, KEY_PROJ_CONSTANT_TIME)
                        {
                            Some(Value::Time(ms)) if *ms > 0 => Some(*ms as f32 / 1000.0),
                            _ => None,
                        };
                        script.effects.push(PlayFx {
                            fx,
                            params,
                            implicit_bindings,
                            handle: text(KEY_PROJ_NAME),
                            is_looping: false,
                            fx_priority: 2,
                            fx_channel: 1,
                            step: number,
                            trigger: None,
                            fx_caster: caster_role.and_then(ActorRole::to_who),
                            fx_target: target_role.and_then(ActorRole::to_who),
                            fx_caster_role: caster_role,
                            fx_target_role: target_role,
                            caster_bone: text(KEY_PROJ_SOURCE_BONE),
                            target_bone: text(KEY_PROJ_TARGET_BONE),
                            caster_bone_var: text(KEY_PROJ_SOURCE_BONE_VAR),
                            target_bone_var: text(KEY_PROJ_TARGET_BONE_VAR),
                            on_projectile_hit: proj_hit_steps.contains(&number),
                            on_appearance_end: end_steps.contains(&number),
                            projectile_speed: speed,
                            projectile_arc: None,
                            projectile_near_distance: near_dist,
                            projectile_trajectory: trajectory,
                            projectile_name: text(KEY_PROJ_NAME),
                            projectile_constant_time: constant_time,
                            projectile_start_offset: start_offset,
                            projectile_server_time: server_time,
                        });
                    }
                }
                Some(STOP_FX) => {
                    if let Some(handle) = text(KEY_FX_HANDLE) {
                        script.stop_effects.push(StopFx {
                            handle,
                            step: number,
                            trigger: None,
                        });
                    }
                }
                Some(CAMERA_SHAKE) => {
                    let magnitude = match map_get(c, COMMAND_FLOATS, KEY_MAGNITUDE) {
                        Some(Value::Float(x)) => *x,
                        _ => 1.0,
                    };
                    let duration = match map_get(c, COMMAND_TIMES, KEY_DURATION) {
                        Some(Value::Time(ms)) if *ms > 0 => *ms as f32 / 1000.0,
                        _ => 0.5,
                    };
                    script.camera_shakes.push(CameraShake {
                        magnitude,
                        duration,
                        actor: role(KEY_ACTOR),
                        step: number,
                        trigger: None,
                    });
                }
                Some(SET_HIT_NOTE) => {
                    if let Some(note) = map_get(c, COMMAND_INTS, KEY_HIT_NOTE)
                        .and_then(key)
                        .and_then(|n| u32::try_from(n).ok())
                    {
                        script.hit_notes.push(HitNote {
                            note,
                            step: number,
                            trigger: None,
                        });
                    }
                }
                Some(
                    wkind @ (DRAW_WEAPON | STOW_WEAPON | TURN_WEAPON_OFF | TURN_WEAPON_ON
                    | POP_WEAPON_OUT | POP_WEAPON_IN),
                ) => {
                    script.weapon_events.push(WeaponEvent {
                        kind: wkind,
                        actor: role(KEY_ACTOR),
                        step: number,
                        trigger: None,
                    });
                }
                Some(PLAY_GRUNT) => {
                    let always_play_sound =
                        matches!(map_get(c, COMMAND_BOOLS, 82), Some(Value::Bool(true)));
                    script.voice_cues.push(VoiceCue {
                        is_bark: false,
                        grunt_event: map_get(c, COMMAND_INTS, KEY_GRUNT_EVENT).and_then(key),
                        always_play_sound,
                        bark_cnv: None,
                        bark_line: None,
                        bark_broadcast_filter: None,
                        actor: role(KEY_ACTOR),
                        step: number,
                        trigger: None,
                    });
                }
                Some(PLAY_BARK) => {
                    script.voice_cues.push(VoiceCue {
                        is_bark: true,
                        grunt_event: None,
                        always_play_sound: false,
                        bark_cnv: text(91),
                        bark_line: map_get(c, COMMAND_INTS, 92).and_then(key),
                        bark_broadcast_filter: map_get(c, COMMAND_INTS, 101).and_then(key),
                        actor: role(KEY_ACTOR),
                        step: number,
                        trigger: None,
                    });
                }
                Some(ROLL) => {
                    if let Some(var_name) = text(KEY_VAR_NAME) {
                        let choices = roll_choices(c);
                        if !choices.is_empty() {
                            script.rolls.push(RollCmd {
                                var_name,
                                choices,
                                step: number,
                                trigger: None,
                            });
                        }
                    }
                }
                Some(INCREMENT_SHARED_VAR) => {
                    if let Some(var_name) = text(KEY_VAR_NAME) {
                        script.increments.push(IncrementVarCmd {
                            var_name,
                            increment: map_get(c, COMMAND_INTS, 6).and_then(key).unwrap_or(1),
                            modulo: map_get(c, COMMAND_INTS, 7)
                                .and_then(key)
                                .unwrap_or(2)
                                .max(1),
                            step: number,
                            trigger: None,
                        });
                    }
                }
                Some(REPLAY_APPEARANCE) => {
                    script.replays_appearance = true;
                    script.result_ops.push((number, REPLAY_APPEARANCE));
                }
                Some(op @ (SKIP_NEXT_RESULT | GET_NEXT_RESULT)) => {
                    script.result_queue_ops = script.result_queue_ops.saturating_add(1);
                    script.result_ops.push((number, op));
                }
                Some(SET_VAR) => {
                    if let (Some(var_name), Some(value)) =
                        (text(KEY_VAR_NAME), text(KEY_VAR_VALUES))
                    {
                        script.set_vars.push(SetVarCmd {
                            var_name,
                            value,
                            step: number,
                        });
                    }
                }
                Some(SET_DYE_OVERRIDE) => {
                    script.dye_overrides.push(DyeOverrideCmd {
                        source: role(KEY_FX_CASTER),
                        target: role(KEY_FX_TARGET),
                        dye_id: map_get(c, COMMAND_INTS, 99).and_then(key).unwrap_or(0),
                        step: number,
                        trigger: None,
                    });
                }
                Some(PLAY_AOE_WARNING_FX) => {
                    let fx_name = text(KEY_FX).unwrap_or_else(|| "aoe_warning_default".to_string());
                    let mut dyn_pairs = Vec::new();
                    if let Some(Value::List(items)) = map_get(c, COMMAND_STRING_LISTS, 31) {
                        for [k_val, v_val] in items.as_chunks::<2>().0 {
                            if let (Value::Str(k), Value::Str(v)) = (k_val, v_val) {
                                dyn_pairs.push((k.trim().to_string(), v.trim().to_string()));
                            }
                        }
                    }
                    let duration_ms = map_get(c, COMMAND_TIMES, KEY_DURATION).and_then(key);
                    let warning_duration_ms = map_get(c, COMMAND_TIMES, 102).and_then(key);
                    script.aoe_warnings.push(AoeWarningCmd {
                        fx: fx_name,
                        caster: role(KEY_FX_CASTER),
                        target: role(KEY_FX_TARGET),
                        dynamic_data: dyn_pairs,
                        duration_ms,
                        warning_duration_ms,
                        step: number,
                        trigger: None,
                    });
                }
                Some(PLAY_ACTION) => {
                    // One command can animate both sides: the caster plays
                    // `effAppParam_CasterAnim` (key 11) with the caster clip
                    // times, and the target plays `effAppParam_TargetAnim`
                    // (key 12) with the target clip times. Key 13 is
                    // `effAppParam_IsCasterRanged` and does not say who.
                    let float = |k: i64, open_zero: bool| match map_get(c, COMMAND_FLOATS, k) {
                        Some(Value::Float(x)) if *x > 0.0 || (open_zero && *x >= 0.0) => Some(*x),
                        _ => None,
                    };
                    let speed = |k: i64| float(k, false).filter(|x| (x - 1.0).abs() > 1e-4);
                    let sides = [
                        (
                            KEY_ACTION,
                            Who::Caster,
                            KEY_CASTER_CLIP_START,
                            KEY_CASTER_CLIP_END,
                            KEY_CASTER_CLIP_SPEED,
                        ),
                        (
                            KEY_OVERLAY,
                            Who::Target,
                            KEY_TARGET_CLIP_START,
                            KEY_TARGET_CLIP_END,
                            KEY_TARGET_CLIP_SPEED,
                        ),
                    ];
                    for (anim, who, start, end, rate) in sides {
                        let Some(action) = text(anim) else {
                            continue;
                        };
                        script.actions.push(PlayAction {
                            action,
                            overlay: who == Who::Target,
                            who,
                            step: number,
                            trigger: None,
                            float_87: float(start, true),
                            clip_end: float(end, false),
                            clip_speed: speed(rate),
                        });
                    }
                }
                Some(PLAY_STUN_ANIM) => {
                    if let Some(anim) = text(KEY_STUN_ANIM) {
                        script.actions.push(PlayAction {
                            action: anim,
                            overlay: false,
                            who: Who::Target,
                            step: number,
                            trigger: None,
                            float_87: None,
                            clip_end: None,
                            clip_speed: None,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    let max_step = script
        .triggers
        .iter()
        .flat_map(|(_, steps)| steps.iter().copied())
        .max()
        .unwrap_or(0);
    let mut step_triggers: Vec<Option<u32>> = vec![None; max_step + 1];
    for &(trigger, ref steps) in &script.triggers {
        for &step in steps {
            if step_triggers[step].is_none() {
                step_triggers[step] = Some(trigger);
            }
        }
    }
    let find_trig = |step: usize| step_triggers.get(step).copied().flatten();
    for fx in &mut script.effects {
        fx.trigger = find_trig(fx.step);
    }
    for action in &mut script.actions {
        action.trigger = find_trig(action.step);
    }
    for stop in &mut script.stop_effects {
        stop.trigger = find_trig(stop.step);
    }
    for shake in &mut script.camera_shakes {
        shake.trigger = find_trig(shake.step);
    }
    for note in &mut script.hit_notes {
        note.trigger = find_trig(note.step);
    }
    for we in &mut script.weapon_events {
        we.trigger = find_trig(we.step);
    }
    for vc in &mut script.voice_cues {
        vc.trigger = find_trig(vc.step);
    }
    for r in &mut script.rolls {
        r.trigger = find_trig(r.step);
    }
    for inc in &mut script.increments {
        inc.trigger = find_trig(inc.step);
    }
    for dye in &mut script.dye_overrides {
        dye.trigger = find_trig(dye.step);
    }
    script
}

/// Notes which parameters of the next effect of `script` read a rolled
/// variable.
fn note_rolled(script: &mut Script, rolled_vars: &[String], from_vars: Vec<(usize, String)>) {
    let effect = script.effects.len();
    for (param, var_name) in from_vars {
        if rolled_vars
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&var_name))
        {
            script.rolled_params.push(RolledParam {
                effect,
                param,
                var_name,
            });
        }
    }
}

/// The values a `ROLL` command picks from, each with its weight.
fn roll_choices(c: &[Field]) -> Vec<(String, i64)> {
    let list = |id| match map_get(c, id, KEY_VAR_VALUES) {
        Some(Value::List(items)) => items.as_slice(),
        _ => &[],
    };
    let weights: Vec<i64> = list(COMMAND_INT_LISTS)
        .iter()
        .filter_map(key)
        .map(|w| w.max(1))
        .collect();
    list(COMMAND_STRING_LISTS)
        .iter()
        .filter_map(|v| match v {
            Value::Str(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            _ => None,
        })
        .enumerate()
        .map(|(i, v)| (v, weights.get(i).copied().unwrap_or(1)))
        .collect()
}

/// The static parameters, the implicit bindings, and the parameters that read
/// a script variable, each as its index in the first list and the variable.
type FxParamsResult = (
    Vec<(String, String)>,
    Vec<(String, ImplicitVar)>,
    Vec<(usize, String)>,
);

/// An effect command's static parameters (`KEY_FX_PARAMS = 31`) and implicit
/// runtime variable bindings (`KEY_FX_DYN_BIND = 64`, paired with
/// `effAppImplicitVar_*` IDs).
fn fx_params(c: &[Field], script_vars: &[(String, String)]) -> FxParamsResult {
    let mut out = Vec::new();
    let mut from_vars = Vec::new();
    let mut bind_names: Vec<&str> = Vec::new();
    let mut bind_ints: Vec<i64> = Vec::new();
    for f in c {
        let Value::Map(entries) = &f.value else {
            continue;
        };
        for (k, v) in entries {
            if key(k) == Some(KEY_FX_PARAMS)
                && let Value::List(items) = v
            {
                let mut words = items.iter().filter_map(|i| match i {
                    Value::Str(s) => Some(s.trim()),
                    _ => None,
                });
                while let (Some(a), Some(b)) = (words.next(), words.next()) {
                    out.push((a.to_string(), b.to_string()));
                }
            } else if key(k) == Some(KEY_FX_VAR_PARAMS)
                && let Value::List(items) = v
            {
                let mut words = items.iter().filter_map(|i| match i {
                    Value::Str(s) => Some(s.trim()),
                    _ => None,
                });
                while let (Some(a), Some(b)) = (words.next(), words.next()) {
                    if let Some((_, val)) = script_vars
                        .iter()
                        .find(|(vk, _)| vk.eq_ignore_ascii_case(b))
                    {
                        from_vars.push((out.len(), b.to_string()));
                        out.push((a.to_string(), val.clone()));
                    }
                }
            } else if key(k) == Some(KEY_FX_DYN_BIND)
                && let Value::List(items) = v
            {
                for item in items {
                    match item {
                        Value::Str(s) => {
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                bind_names.push(trimmed);
                            }
                        }
                        Value::Int(n) | Value::Enum(n) => bind_ints.push(*n),
                        _ => {}
                    }
                }
            }
        }
    }
    let mut bindings = Vec::new();
    for (name, val) in bind_names.into_iter().zip(bind_ints) {
        if let Some(var) = ImplicitVar::from_enum_id(val) {
            bindings.push((name.to_string(), var));
        }
    }
    (out, bindings, from_vars)
}

fn collect_epp_refs(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::Str(s) if s.starts_with("epp.") && !out.contains(s) => {
            out.push(s.clone());
        }
        Value::List(items) => {
            for i in items {
                collect_epp_refs(i, out);
            }
        }
        Value::Map(entries) => {
            for (k, v) in entries {
                collect_epp_refs(k, out);
                collect_epp_refs(v, out);
            }
        }
        Value::Object(fields) => {
            for f in fields {
                collect_epp_refs(&f.value, out);
            }
        }
        _ => {}
    }
}

/// The effect scripts an ability record names, in the order of their keys,
/// plus any channel/cast `epp.*` scripts stored in other ability fields.
pub fn ability_scripts(fields: &[Field]) -> Vec<String> {
    let mut out = Vec::new();
    let mut extra = Vec::new();
    for f in fields {
        if f.id != ABILITY_SCRIPTS {
            collect_epp_refs(&f.value, &mut extra);
        }
    }
    for name in extra {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    if let Some(Value::Map(entries)) = field(fields, ABILITY_SCRIPTS) {
        let mut entries: Vec<&(Value, Value)> = entries.iter().collect();
        entries.sort_by_key(|(k, _)| key(k).unwrap_or(i64::MAX));
        for (_, v) in entries {
            if let Value::Object(inner) = v
                && let Some(Value::Str(name)) = field(inner, SCRIPT_NAME)
                && !name.is_empty()
                && !out.contains(name)
            {
                out.push(name.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn command(kind: i64, strings: Vec<(i64, &str)>, who: Option<i64>, f87: Option<f32>) -> Value {
        let mut fields = vec![
            f(COMMAND_KIND, Value::Enum(kind)),
            f(
                COMMAND_STRINGS,
                Value::Map(
                    strings
                        .into_iter()
                        .map(|(k, s)| (Value::Enum(k), Value::Str(s.into())))
                        .collect(),
                ),
            ),
        ];
        if let Some(who) = who {
            fields.push(f(
                COMMAND_INTS,
                Value::Map(vec![(Value::Enum(KEY_WHO), Value::Int(who))]),
            ));
        }
        if let Some(x) = f87 {
            fields.push(f(
                COMMAND_FLOATS,
                Value::Map(vec![(Value::Enum(87), Value::Float(x))]),
            ));
        }
        Value::Object(fields)
    }

    fn step(commands: Vec<Value>) -> Value {
        Value::Object(vec![f(COMMANDS, Value::List(commands))])
    }

    #[test]
    fn reads_who_plays_what_and_on_which_trigger() {
        let fields = vec![
            f(
                TRIGGERS,
                Value::Map(vec![
                    (Value::Int(0), Value::List(vec![Value::Int(2)])),
                    (Value::Int(12), Value::List(vec![Value::Int(3)])),
                ]),
            ),
            f(
                STEPS,
                Value::List(vec![
                    step(vec![
                        command(10, vec![], None, None),
                        command(5, vec![(11, "swing_one"), (12, "")], Some(1), Some(0.5)),
                    ]),
                    step(vec![command(6, vec![(21, "a_sound")], None, None)]),
                    step(vec![command(5, vec![(12, "hurtOverlay")], Some(0), None)]),
                    step(vec![command(
                        5,
                        vec![(11, "Attack"), (12, "Flinch")],
                        Some(0),
                        None,
                    )]),
                ]),
            ),
        ];
        let s = read(&fields);
        assert_eq!(s.steps, 4);
        assert_eq!(s.actions.len(), 4);
        // A melee attack (`IsCasterRanged` 0) is still the caster's, and the
        // same command's target animation is the target's.
        let both: Vec<_> = s.actions.iter().filter(|a| a.step == 4).collect();
        assert_eq!(
            (both[0].action.as_str(), both[0].who),
            ("Attack", Who::Caster)
        );
        assert_eq!(
            (both[1].action.as_str(), both[1].who),
            ("Flinch", Who::Target)
        );
        let swing = &s.actions[0];
        assert_eq!(
            (swing.action.as_str(), swing.overlay, swing.who, swing.step),
            ("swing_one", false, Who::Caster, 1)
        );
        assert_eq!(swing.trigger, None);
        assert_eq!(swing.float_87, Some(0.5));
        let hurt = s.target_actions().next().unwrap();
        assert_eq!(hurt.action, "hurtOverlay");
        assert!(hurt.overlay);
        assert_eq!(hurt.trigger, Some(12));
        assert_eq!(s.trigger_of(2), Some(0));
    }

    #[test]
    fn reads_play_fx_sound_stop_shake_and_implicit_bindings() {
        let fx_cmd = Value::Object(vec![
            f(COMMAND_KIND, Value::Enum(PLAY_FX)),
            f(
                COMMAND_STRINGS,
                Value::Map(vec![
                    (Value::Enum(KEY_FX), Value::Str("401".into())),
                    (Value::Enum(KEY_VAR_NAME), Value::Str("Shock1".into())),
                ]),
            ),
            f(
                COMMAND_INTS,
                Value::Map(vec![
                    (Value::Enum(KEY_FX_CASTER), Value::Int(8)),
                    (Value::Enum(KEY_FX_TARGET), Value::Int(6)),
                ]),
            ),
            f(
                COMMAND_STRING_LISTS,
                Value::Map(vec![(
                    Value::Enum(KEY_FX_DYN_BIND),
                    Value::List(vec![
                        Value::Str("WEAPONCOLOR".into()),
                        Value::Str("@trDuration".into()),
                    ]),
                )]),
            ),
            f(
                COMMAND_INT_LISTS,
                Value::Map(vec![(
                    Value::Enum(KEY_FX_DYN_BIND),
                    Value::List(vec![Value::Int(6), Value::Int(10)]),
                )]),
            ),
        ]);
        let snd_cmd = Value::Object(vec![
            f(COMMAND_KIND, Value::Enum(PLAY_SOUND)),
            f(
                COMMAND_STRING_LISTS,
                Value::Map(vec![(
                    Value::Enum(KEY_FX_PARAMS),
                    Value::List(vec![
                        Value::Str("@audio".into()),
                        Value::Str("Play_weapon_swing,".into()),
                    ]),
                )]),
            ),
        ]);
        let stop_cmd = Value::Object(vec![
            f(COMMAND_KIND, Value::Enum(STOP_FX)),
            f(
                COMMAND_STRINGS,
                Value::Map(vec![(
                    Value::Enum(KEY_FX_HANDLE),
                    Value::Str("Shock1".into()),
                )]),
            ),
        ]);
        let shake_cmd = Value::Object(vec![
            f(COMMAND_KIND, Value::Enum(CAMERA_SHAKE)),
            f(
                COMMAND_FLOATS,
                Value::Map(vec![(Value::Enum(KEY_MAGNITUDE), Value::Float(2.5))]),
            ),
            f(
                COMMAND_TIMES,
                Value::Map(vec![(Value::Enum(KEY_DURATION), Value::Time(750))]),
            ),
        ]);
        let s = read(&[f(
            STEPS,
            Value::List(vec![step(vec![fx_cmd, snd_cmd, stop_cmd, shake_cmd])]),
        )]);
        assert_eq!(s.effects.len(), 2);
        assert_eq!(
            s.effects[0].fx_caster_role,
            Some(ActorRole::CasterPrimaryMelee)
        );
        assert_eq!(s.effects[0].fx_target_role, Some(ActorRole::GroundTarget));
        assert_eq!(s.effects[0].handle.as_deref(), Some("Shock1"));
        assert_eq!(
            s.effects[0].implicit_bindings,
            vec![
                ("WEAPONCOLOR".to_string(), ImplicitVar::PrimaryMeleeData),
                ("@trDuration".to_string(), ImplicitVar::ServerTravelTime),
            ]
        );
        assert_eq!(s.effects[1].sound(), Some("Play_weapon_swing"));
        assert_eq!(s.stop_effects.len(), 1);
        assert_eq!(s.stop_effects[0].handle, "Shock1");
        assert_eq!(s.camera_shakes.len(), 1);
        assert!((s.camera_shakes[0].duration - 0.75).abs() < 1e-6);
    }

    #[test]
    fn reads_the_repeatable_steps_and_the_unnamed_projectiles_steps() {
        let s = read(&[
            f(
                TRIGGERS,
                Value::Map(vec![(
                    Value::Int(7),
                    Value::List(vec![Value::Int(1), Value::Int(2)]),
                )]),
            ),
            f(
                REPEATABLE_STEPS,
                Value::Map(vec![
                    (Value::Int(2), Value::Bool(true)),
                    // Only the presence of the key counts.
                    (Value::Int(1), Value::Bool(false)),
                ]),
            ),
            f(
                TRIGGERS_PROJECTILE_COLLIDE,
                Value::Map(vec![(
                    Value::Str(String::new()),
                    Value::List(vec![Value::Int(3)]),
                )]),
            ),
            f(
                STEPS,
                Value::List(vec![step(vec![]), step(vec![]), step(vec![])]),
            ),
        ]);
        assert_eq!(s.repeatable_steps, vec![1, 2]);
        assert!(s.is_repeatable(2) && !s.is_repeatable(3));
        // The step numbers are not read as notes.
        assert_eq!(s.triggers, vec![(7, vec![1, 2])]);
        assert_eq!(s.projectile_collide_by_name, vec![(String::new(), vec![3])]);
    }

    #[test]
    fn reads_the_variables_that_hold_the_bones() {
        let bolt = Value::Object(vec![
            f(COMMAND_KIND, Value::Enum(LAUNCH_PROJECTILE)),
            f(
                COMMAND_STRINGS,
                Value::Map(vec![
                    (Value::Enum(KEY_FX), Value::Str("bolt".into())),
                    (
                        Value::Enum(KEY_PROJ_SOURCE_BONE),
                        Value::Str("fx_muzzle".into()),
                    ),
                    (
                        Value::Enum(KEY_PROJ_TARGET_BONE_VAR),
                        Value::Str("varTargetBone".into()),
                    ),
                ]),
            ),
            f(
                COMMAND_FLOATS,
                Value::Map(vec![(Value::Enum(KEY_PROJ_SPEED), Value::Float(4.0))]),
            ),
        ]);
        let flash = command(
            PLAY_FX,
            vec![
                (KEY_FX, "flash"),
                (KEY_FX_CASTER_BONE_VAR, "varFrom"),
                (KEY_FX_TARGET_BONE_VAR, "varTo"),
            ],
            None,
            None,
        );
        let s = read(&[f(STEPS, Value::List(vec![step(vec![bolt, flash])]))]);
        assert!(s.launches_projectile());
        let bolt = &s.effects[0];
        assert!(bolt.is_projectile());
        assert_eq!(bolt.caster_bone.as_deref(), Some("fx_muzzle"));
        assert_eq!(bolt.caster_bone_var, None);
        assert_eq!(bolt.target_bone, None);
        assert_eq!(bolt.target_bone_var.as_deref(), Some("varTargetBone"));
        let flash = &s.effects[1];
        assert!(!flash.is_projectile());
        assert_eq!(flash.caster_bone_var.as_deref(), Some("varFrom"));
        assert_eq!(flash.target_bone_var.as_deref(), Some("varTo"));
    }

    #[test]
    fn a_rolled_parameter_keeps_its_variable_and_every_choice() {
        let strs = |l: &[&str]| Value::List(l.iter().map(|s| Value::Str((*s).into())).collect());
        let with = |command: Value, more: Vec<Field>| match command {
            Value::Object(mut fields) => {
                fields.extend(more);
                Value::Object(fields)
            }
            other => other,
        };
        let lists = |k: i64, l: &[&str]| {
            f(
                COMMAND_STRING_LISTS,
                Value::Map(vec![(Value::Enum(k), strs(l))]),
            )
        };
        let size = command(
            SET_VAR,
            vec![(KEY_VAR_NAME, "varSize"), (KEY_VAR_VALUES, "4")],
            None,
            None,
        );
        let roll = with(
            command(ROLL, vec![(KEY_VAR_NAME, "varPower")], None, None),
            vec![
                lists(KEY_VAR_VALUES, &["1", "2", "3"]),
                f(
                    COMMAND_INT_LISTS,
                    Value::Map(vec![(
                        Value::Enum(KEY_VAR_VALUES),
                        Value::List(vec![Value::Int(3), Value::Int(6), Value::Int(1)]),
                    )]),
                ),
            ],
        );
        let plain = command(PLAY_FX, vec![(KEY_FX, "233")], None, None);
        let hit = with(
            command(PLAY_FX, vec![(KEY_FX, "368")], None, None),
            vec![lists(
                KEY_FX_VAR_PARAMS,
                &["SIZE", "varSize", "POWER", "varpower", "GONE", "varNone"],
            )],
        );
        let s = read(&[f(
            STEPS,
            Value::List(vec![step(vec![size]), step(vec![roll, plain, hit])]),
        )]);
        let choice = |v: &str, w| (v.to_string(), w);
        assert_eq!(s.rolls.len(), 1);
        assert_eq!(s.rolls[0].step, 2);
        assert_eq!(
            s.rolls[0].choices,
            [choice("1", 3), choice("2", 6), choice("3", 1)]
        );
        // The most likely value stands in the list for those who only read it.
        let param = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(
            s.effects[1].params,
            [param("SIZE", "4"), param("POWER", "2")]
        );
        // A variable that is only set is no roll.
        assert_eq!(
            s.rolled_params,
            [RolledParam {
                effect: 1,
                param: 1,
                var_name: "varpower".into(),
            }]
        );
    }

    #[test]
    fn lists_an_abilitys_scripts_once_in_key_order() {
        let script = |name: &str| Value::Object(vec![f(SCRIPT_NAME, Value::Str(name.into()))]);
        let fields = vec![f(
            ABILITY_SCRIPTS,
            Value::Map(vec![
                (Value::Int(2), script("epp.b")),
                (Value::Int(1), script("epp.a")),
                (Value::Int(3), script("epp.a")),
            ]),
        )];
        assert_eq!(ability_scripts(&fields), vec!["epp.a", "epp.b"]);
    }
}
