//! Typed command queues and shared runtime structures for Hydra script execution.
//!
//! `hydra_runner` pushes presentation and world commands into these queues during
//! script execution, and viewer subsystems drain them each frame via `take_*`.

use std::sync::{Mutex, OnceLock};

use bevy::prelude::Entity;

/// Actor context propagated through Hydra events, `Execute Hydra Script` chains,
/// and delayed callback timers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActorContext {
    /// The script owner (`SELF` / `OBJECT SELF`).
    pub self_actor: Option<String>,
    /// The object/placeable/spawner that owns the script (`OBJECT SELF`).
    pub object_self: Option<String>,
    /// The actor that triggered the event (`INSTIGATOR`).
    pub instigator: Option<String>,
    /// The target of an effect/ability (`EFFECT TARGET`).
    pub effect_target: Option<String>,
    /// Current target selected by `Set Target` or propagated (`CURRENT`).
    pub current: Option<String>,
    /// The phase owner (`PHASE OWNER`); defaults to player in solo play.
    pub phase_owner: Option<String>,
    /// Optional Bevy entity for the script owner (for 3D VFX/audio positioning).
    pub source_entity: Option<Entity>,
    /// Optional world position in Bevy metres of the script owner.
    pub self_pos: Option<[f32; 3]>,
}

/// Active screen fade and overlay state driven by Hydra fade commands.
#[derive(Debug, Clone, PartialEq)]
pub struct FadeState {
    /// RGB tint color in `[0.0, 1.0]` (`[0.0, 0.0, 0.0]` for black fades).
    pub color: [f32; 3],
    /// Current opacity in `[0.0, 1.0]`.
    pub alpha: f32,
    /// Active full-screen overlay name, if `Fade to Overlay` is active.
    pub overlay: Option<String>,
    /// Optional fade timeout override set by `Override Fade Timeout` (seconds).
    pub timeout_override: Option<f32>,
}

impl Default for FadeState {
    fn default() -> Self {
        Self {
            color: [0.0, 0.0, 0.0],
            alpha: 0.0,
            overlay: None,
            timeout_override: None,
        }
    }
}

/// Presentation commands for visual effects (`viewer_bodies::fx`).
#[derive(Debug, Clone, PartialEq)]
pub enum VfxCommand {
    PlayVfx {
        vfx: String,
        target: Option<String>,
        pos: Option<[f32; 3]>,
    },
    PlayTargetedVfx {
        vfx: String,
        source: Option<String>,
        target: Option<String>,
    },
    StopCharacterVfx {
        vfx: String,
        target: Option<String>,
    },
}

/// Presentation commands for looping audio, music, barks, and ambient emitters.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioCommand {
    StartLoopingSound {
        event: String,
        target: Option<String>,
        pos: Option<[f32; 3]>,
    },
    StopLoopingSound {
        event: String,
        target: Option<String>,
    },
    PlayMusic {
        track: String,
    },
    PlayBark {
        bark: String,
        speaker: Option<String>,
    },
    PlayAmbient {
        ambient: String,
        target: Option<String>,
        is_cc: bool,
    },
    /// A line of a conversation that is heard over the comlink, while the
    /// player goes on playing. `line` is the conversation's name, a full stop
    /// and the line's own name.
    PlayTransmission {
        line: String,
        speaker: Option<String>,
    },
}

/// Presentation commands for character animations, weapon draws, and morphs.
#[derive(Debug, Clone, PartialEq)]
pub enum AnimCommand {
    PlayAnimation {
        anim: String,
        target: Option<String>,
    },
    PlayClassAnimation {
        anim: String,
        target: Option<String>,
    },
    PlayWeaponTypeAnimation {
        anim: String,
        target: Option<String>,
    },
    QueueAnimation {
        anim: String,
        target: Option<String>,
    },
    PlayAppearance {
        appearance: String,
        target: Option<String>,
    },
    PopWeaponOut {
        target: Option<String>,
    },
    PopWeaponIn {
        target: Option<String>,
    },
    MorphApply {
        morph: String,
        target: Option<String>,
    },
    MorphRemove {
        morph: String,
        target: Option<String>,
    },
}

/// Camera shake presentation command.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraShakeCommand {
    pub magnitude: f32,
    pub duration: f32,
    pub target: Option<String>,
}

/// Movement, facing, and walk-path commands for NPCs and actors.
#[derive(Debug, Clone, PartialEq)]
pub enum MovementCommand {
    WalkTo {
        target: Option<String>,
        dest: String,
    },
    RunTo {
        target: Option<String>,
        dest: String,
    },
    SetFacing {
        target: Option<String>,
        facing: String,
    },
    UseWalkPath {
        target: Option<String>,
        path: String,
    },
    PauseWalkPath {
        target: Option<String>,
    },
    ResumeWalkPath {
        target: Option<String>,
    },
    ClearWalkPath {
        target: Option<String>,
    },
    UseMovePoint {
        target: Option<String>,
        /// Only the copy of the target nearest to this place walks.
        near: Option<[f32; 3]>,
        point: String,
    },
}

/// Entity and dynamic placeable sub-piece visibility commands.
#[derive(Debug, Clone, PartialEq)]
pub enum VisibilityCommand {
    SetVisible {
        target: String,
        visible: bool,
    },
    SetDynPieceVisible {
        target: String,
        piece: String,
        visible: bool,
    },
}

/// HUD, dialog, tutorial, map, codex, and broadcast commands.
#[derive(Debug, Clone, PartialEq)]
pub enum GuiCommand {
    ShowTaxiUi {
        target: Option<String>,
        arg: String,
    },
    ShowGuiDialog {
        dialog: String,
        target: Option<String>,
    },
    OpenGui {
        gui: String,
    },
    ShowTutorial {
        tutorial: String,
    },
    ShowAbilityTutorialNotification {
        ability: String,
    },
    ShowCredits,
    ShowGuiInfoPopup {
        popup: String,
    },
    SetGameOption {
        option: String,
    },
    DebugBroadcastString {
        message: String,
    },
    BroadcastStringFromPlayer {
        message: String,
    },
    DiscoverBindpoint {
        bindpoint: String,
    },
    UnlockTaxiDestination {
        terminal: String,
    },
    SetAreaExplored {
        area: String,
        explored: bool,
    },
    ForbidQuickTravel {
        forbid: bool,
    },
    GrantCodex {
        codex: String,
    },
    GrantTitle {
        title: String,
    },
}

/// World/encounter/inventory/contact state commands that require viewer-side
/// subsystem handling beyond direct `World` updates.
#[derive(Debug, Clone, PartialEq)]
pub enum WorldCommand {
    ResetEncounter {
        encounter: String,
    },
    ResetPlaceable {
        placeable: String,
    },
    DeactivateDispensedEncounter {
        encounter: String,
    },
    SetAttackWave {
        encounter: String,
        wave: String,
    },
    SetFaction {
        target: Option<String>,
        faction: String,
    },
    StartPhaseTimedRun {
        arg: String,
    },
    SetActiveAndOwned {
        target: String,
        owner: Option<String>,
    },
    ContactUpdate {
        op: String,
        contact: String,
        arg: String,
    },
    /// The player gets what a loot package holds.
    RollLootPackage {
        package: String,
    },
    /// An enemy gives up its fight and walks home.
    ForceLeash {
        target: String,
    },
    /// A medical center, by its spawner, opens or closes.
    SetMedCenterEnable {
        spawner: String,
        enabled: bool,
    },
    /// The player goes to the nearest medical center.
    JumpToMedcenter,
    /// An exhaustion zone, by the ids its script gives for the placed volume,
    /// turns on or off.
    ToggleExhaustionVolume {
        volumes: Vec<u64>,
        on: bool,
    },
}

/// Space-combat presentation commands (explicitly typed for future space mode).
#[derive(Debug, Clone, PartialEq)]
pub enum SpaceCommand {
    VoLine { line: String },
    ChangeSpacedust { arg: String },
}

static FADE_STATE: OnceLock<Mutex<FadeState>> = OnceLock::new();
static VFX_QUEUE: OnceLock<Mutex<Vec<VfxCommand>>> = OnceLock::new();
static AUDIO_QUEUE: OnceLock<Mutex<Vec<AudioCommand>>> = OnceLock::new();
static ANIM_QUEUE: OnceLock<Mutex<Vec<AnimCommand>>> = OnceLock::new();
static SHAKE_QUEUE: OnceLock<Mutex<Vec<CameraShakeCommand>>> = OnceLock::new();
static MOVEMENT_QUEUE: OnceLock<Mutex<Vec<MovementCommand>>> = OnceLock::new();
static VISIBILITY_QUEUE: OnceLock<Mutex<Vec<VisibilityCommand>>> = OnceLock::new();
static GUI_QUEUE: OnceLock<Mutex<Vec<GuiCommand>>> = OnceLock::new();
static WORLD_QUEUE: OnceLock<Mutex<Vec<WorldCommand>>> = OnceLock::new();
static SPACE_QUEUE: OnceLock<Mutex<Vec<SpaceCommand>>> = OnceLock::new();

fn fade_state_lock() -> &'static Mutex<FadeState> {
    FADE_STATE.get_or_init(|| Mutex::new(FadeState::default()))
}

fn vfx_queue() -> &'static Mutex<Vec<VfxCommand>> {
    VFX_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn audio_queue() -> &'static Mutex<Vec<AudioCommand>> {
    AUDIO_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn anim_queue() -> &'static Mutex<Vec<AnimCommand>> {
    ANIM_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn shake_queue() -> &'static Mutex<Vec<CameraShakeCommand>> {
    SHAKE_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn movement_queue() -> &'static Mutex<Vec<MovementCommand>> {
    MOVEMENT_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn visibility_queue() -> &'static Mutex<Vec<VisibilityCommand>> {
    VISIBILITY_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn gui_queue() -> &'static Mutex<Vec<GuiCommand>> {
    GUI_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn world_queue() -> &'static Mutex<Vec<WorldCommand>> {
    WORLD_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn space_queue() -> &'static Mutex<Vec<SpaceCommand>> {
    SPACE_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn fade_state() -> FadeState {
    fade_state_lock()
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

pub fn set_fade_state(state: FadeState) {
    if let Ok(mut guard) = fade_state_lock().lock() {
        *guard = state;
    }
}

pub fn update_fade_state(f: impl FnOnce(&mut FadeState)) {
    if let Ok(mut guard) = fade_state_lock().lock() {
        f(&mut guard);
    }
}

pub fn push_vfx(cmd: VfxCommand) {
    if let Ok(mut q) = vfx_queue().lock() {
        q.push(cmd);
    }
}

pub fn push_audio(cmd: AudioCommand) {
    if let Ok(mut q) = audio_queue().lock() {
        q.push(cmd);
    }
}

pub fn push_anim(cmd: AnimCommand) {
    if let Ok(mut q) = anim_queue().lock() {
        q.push(cmd);
    }
}

pub fn push_camera_shake(cmd: CameraShakeCommand) {
    if let Ok(mut q) = shake_queue().lock() {
        q.push(cmd);
    }
}

pub fn push_movement(cmd: MovementCommand) {
    if let Ok(mut q) = movement_queue().lock() {
        q.push(cmd);
    }
}

pub fn push_visibility(cmd: VisibilityCommand) {
    if let Ok(mut q) = visibility_queue().lock() {
        q.push(cmd);
    }
}

pub fn push_gui(cmd: GuiCommand) {
    if let Ok(mut q) = gui_queue().lock() {
        q.push(cmd);
    }
}

pub fn push_world(cmd: WorldCommand) {
    if let Ok(mut q) = world_queue().lock() {
        q.push(cmd);
    }
}

pub fn push_space(cmd: SpaceCommand) {
    if let Ok(mut q) = space_queue().lock() {
        q.push(cmd);
    }
}

pub fn take_vfx_commands() -> Vec<VfxCommand> {
    vfx_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

pub fn take_audio_commands() -> Vec<AudioCommand> {
    audio_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

pub fn take_anim_commands() -> Vec<AnimCommand> {
    anim_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

pub fn take_camera_shakes() -> Vec<CameraShakeCommand> {
    shake_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

pub fn take_movement_commands() -> Vec<MovementCommand> {
    movement_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

pub fn take_visibility_commands() -> Vec<VisibilityCommand> {
    visibility_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

pub fn take_gui_commands() -> Vec<GuiCommand> {
    gui_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

pub fn take_world_commands() -> Vec<WorldCommand> {
    world_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

pub fn take_space_commands() -> Vec<SpaceCommand> {
    space_queue()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// Clears all queued presentation/world commands and resets fade state.
pub fn clear_all_queues() {
    set_fade_state(FadeState::default());
    let _ = take_vfx_commands();
    let _ = take_audio_commands();
    let _ = take_anim_commands();
    let _ = take_camera_shakes();
    let _ = take_movement_commands();
    let _ = take_visibility_commands();
    let _ = take_gui_commands();
    let _ = take_world_commands();
    let _ = take_space_commands();
    super::travel_requests::leave_area();
}
