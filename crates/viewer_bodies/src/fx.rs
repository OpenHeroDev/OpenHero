//! Lightweight shared FX interface types, queues, and spawn helpers.
//!
//! These definitions live in `viewer_bodies` so `viewer_bodies`, `viewer_talk`,
//! and UI modules can queue cues, sounds, camera shakes, and world/actor FX
//! spawns without depending on the full `viewer_fx` runtime crate.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use bevy::prelude::*;
use play::{AbilityId, EntityId};

use crate::Body;

/// Default blaster bolt configuration id used when no weapon crystal or
/// projectile name override is present.
pub const DEFAULT_BLASTER_CONFIG_ID: u64 = 1;

/// How high above a character's feet the viewer draws its nameplate, in
/// metres (the HUD's floating name and health bar).
pub const NAMEPLATE_HEIGHT: f32 = 2.15;

/// How far above the nameplate an effect on the `nameplate` bone hangs: SWTOR
/// draws its mission markers there, over the name.
pub const ABOVE_NAMEPLATE: f32 = 0.75;

/// Returns the cached `fxhuecolors.tbl` hue table loaded from `install`.
pub fn hue_table(install: &tor_vfs::Install) -> &'static swtor_combat_data::fx_hue::FxHueTable {
    static TABLE: std::sync::OnceLock<swtor_combat_data::fx_hue::FxHueTable> =
        std::sync::OnceLock::new();
    TABLE.get_or_init(|| swtor_combat_data::fx_hue::FxHueTable::load(install))
}

/// Marker for scene-graph node entities owned by an `FxInstance`.
#[derive(Component)]
pub struct FxNode;

/// The id an effect finds a body by: every [`Body`]'s sim id, and one a
/// cutscene gives an actor the sim does not hold, so its effects can sit on
/// its bones and follow it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxId(pub EntityId);

/// Marks a running effect to end on its next step, as its timeout would:
/// a cutscene's `Stop Character VFX`, or the scene closing.
#[derive(Component)]
pub struct FxStopNow;

/// Deferred FX spawn request materialized into an `FxInstance` by `viewer_fx`.
#[derive(Component)]
pub struct PendingFxSpawn {
    pub spec: Arc<swtor_combat_data::fx::ResolvedFx>,
    pub caster: EntityId,
    pub target: Option<EntityId>,
    pub ability: AbilityId,
    pub ground_pos: Option<Vec3>,
    pub anchor_override: Option<Vec3>,
    pub target_entity: Option<Entity>,
    pub takes_caster_scale: bool,
    pub is_weapon: bool,
}

/// How many effects wait for their pictures and models. `viewer_fx` counts them
/// in every frame, and the loading screen waits for them.
#[derive(Resource, Default)]
pub struct EffectsOnTheirWay(pub usize);

/// Ids for cutscene actors the sim does not hold, counted down from the
/// top so they never meet a sim unit's.
static NEXT_ACTOR_ID: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(u32::MAX - 1);

/// The [`FxId`] effects use for `actor`: its body's sim id when it has one,
/// else a fresh one given to it now.
pub fn actor_fx_id(commands: &mut Commands, actor: Entity, body: Option<&Body>) -> EntityId {
    match body {
        Some(body) => body.0,
        None => {
            let id = EntityId(NEXT_ACTOR_ID.fetch_sub(1, std::sync::atomic::Ordering::Relaxed));
            commands.entity(actor).insert(FxId(id));
            id
        }
    }
}

/// Starts a world-space effect at `at` that runs until stopped or timed out.
pub fn spawn_world_fx(
    commands: &mut Commands,
    fx: swtor_combat_data::fx::ResolvedFx,
    at: Vec3,
) -> Entity {
    commands
        .spawn(PendingFxSpawn {
            spec: Arc::new(fx),
            caster: EntityId(u32::MAX),
            target: None,
            ability: AbilityId(0),
            ground_pos: Some(at),
            anchor_override: Some(at),
            target_entity: None,
            takes_caster_scale: false,
            is_weapon: false,
        })
        .id()
}

/// Starts an effect on an actor, as a cutscene's `Play VFX` does: its nodes
/// sit on the actor's bones and move with it.
pub fn spawn_actor_fx(
    commands: &mut Commands,
    fx: swtor_combat_data::fx::ResolvedFx,
    actor: EntityId,
) -> Entity {
    spawn_actor_fx_at_inner(commands, Arc::new(fx), actor, None, false)
}

/// As [`spawn_actor_fx`], or [`spawn_actor_fx_at`] with a `target`, for an
/// effect that is started many times.
pub fn spawn_shared_actor_fx(
    commands: &mut Commands,
    fx: Arc<swtor_combat_data::fx::ResolvedFx>,
    actor: EntityId,
    target: Option<EntityId>,
) -> Entity {
    spawn_actor_fx_at_inner(commands, fx, actor, target, false)
}

/// Starts an effect a room places, on the marker that stands for it: turned
/// and scaled as the marker is.
pub fn spawn_room_fx(
    commands: &mut Commands,
    fx: impl Into<Arc<swtor_combat_data::fx::ResolvedFx>>,
    marker: EntityId,
) -> Entity {
    spawn_actor_fx_at_inner(commands, fx.into(), marker, None, true)
}

/// Starts an effect on an actor aimed at `target` (another [`FxId`]).
pub fn spawn_actor_fx_at(
    commands: &mut Commands,
    fx: swtor_combat_data::fx::ResolvedFx,
    actor: EntityId,
    target: EntityId,
) -> Entity {
    spawn_actor_fx_at_inner(commands, Arc::new(fx), actor, Some(target), false)
}

fn spawn_actor_fx_at_inner(
    commands: &mut Commands,
    fx: Arc<swtor_combat_data::fx::ResolvedFx>,
    actor: EntityId,
    target: Option<EntityId>,
    takes_caster_scale: bool,
) -> Entity {
    commands
        .spawn(PendingFxSpawn {
            spec: fx,
            caster: actor,
            target,
            ability: AbilityId(0),
            ground_pos: None,
            anchor_override: None,
            target_entity: None,
            takes_caster_scale,
            is_weapon: false,
        })
        .id()
}

/// The named points of a weapon, for the effect that plays on one of its
/// blades. A weapon with two blades has one effect file for both, and
/// OpenHero plays it once on each blade, so each blade takes its own share of
/// the nodes ([`WeaponPoints::takes`]). It sits on the effect's own entity.
#[derive(Component, Clone, Debug, Default)]
pub struct WeaponPoints {
    /// The point this blade is at. Empty when the points are not known.
    pub own: String,
    /// The points of all the weapon's blades and guards.
    pub blades: Arc<[String]>,
    /// Every named point. The weapon itself has an empty name.
    pub points: Arc<[(String, Entity)]>,
    /// Whether the effect was made for another hilt than this one. What it has
    /// on that hilt, and not on the blade, is left out.
    pub other_hilt: bool,
}

impl WeaponPoints {
    fn known(&self, name: &str) -> bool {
        self.blades.iter().any(|b| b.eq_ignore_ascii_case(name))
            || self
                .points
                .iter()
                .any(|(n, _)| !n.is_empty() && n.eq_ignore_ascii_case(name))
    }

    /// Whether this blade plays a node that is placed at the first of these
    /// points the weapon has. A blade plays what is at its own point. The
    /// weapon's first blade plays everything that belongs to no blade. An
    /// effect made for one blade (`fx_saber`) plays on both blades of a weapon
    /// that numbers them.
    pub fn takes(&self, bones: &[String]) -> bool {
        let on_blade = |b: &String| b.to_ascii_lowercase().starts_with("fx_saber");
        if self.other_hilt && !bones.is_empty() && !bones.iter().any(on_blade) {
            return false;
        }
        if self.own.is_empty() || self.blades.len() < 2 {
            return true;
        }
        let first = self.blades.iter().min() == Some(&self.own);
        match bones.iter().find(|b| self.known(b)) {
            Some(at) if self.blades.iter().any(|b| b.eq_ignore_ascii_case(at)) => {
                at.eq_ignore_ascii_case(&self.own)
            }
            Some(_) => first,
            None if bones.iter().any(|b| b.eq_ignore_ascii_case("fx_saber")) => {
                !self.own.contains("guard")
            }
            None => first,
        }
    }

    /// The entity of the first of these points the weapon has. `anchor` is
    /// the blade's own.
    pub fn entity(&self, bones: &[String], anchor: Entity) -> Entity {
        for bone in bones {
            if bone.eq_ignore_ascii_case(&self.own) {
                return anchor;
            }
            if let Some((_, at)) = self
                .points
                .iter()
                .find(|(n, _)| !n.is_empty() && n.eq_ignore_ascii_case(bone))
            {
                return *at;
            }
        }
        // A blade's node whose point the weapon lacks stays on the blade.
        if bones
            .iter()
            .any(|b| b.to_ascii_lowercase().starts_with("fx_saber"))
        {
            return anchor;
        }
        self.points
            .iter()
            .find(|(n, _)| n.is_empty())
            .map_or(anchor, |(_, whole)| *whole)
    }
}

/// The weapon effects that were read so far, by their file and the name of
/// their hue. They have no condition values yet. `None` stands for a file that
/// is missing or cannot be read.
type ReadWeaponFx =
    HashMap<(String, Option<String>), Option<Arc<swtor_combat_data::fx::ResolvedFx>>>;

static READ_WEAPON_FX: LazyLock<Mutex<ReadWeaponFx>> = LazyLock::new(Default::default);

/// The effect of a weapon in its `fxhuecolors.tbl` hue, with the condition
/// values it is played with.
///
/// The files of an effect are read only once. A Steam Deck needs 8 ms for
/// them on average, and a weapon plays its effect anew each time it is drawn
/// or put away.
pub fn weapon_fx(
    install: &tor_vfs::Install,
    hue_table: &swtor_combat_data::fx_hue::FxHueTable,
    fx_spec: &str,
    hue_name: Option<&str>,
    params: &[(String, String)],
) -> Option<swtor_combat_data::fx::ResolvedFx> {
    let read = |params: &[(String, String)]| {
        let hue = hue_name.and_then(|name| hue_table.get(name));
        swtor_combat_data::fx::resolve_with_hue(install, fx_spec, true, params, hue)
    };
    // A binding is written into the file's own fields before they are read.
    if params.iter().any(|(key, _)| key.trim().starts_with('@')) {
        return read(params);
    }
    let kept = READ_WEAPON_FX
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry((fx_spec.to_string(), hue_name.map(str::to_string)))
        .or_insert_with(|| read(&[]).map(Arc::new))
        .clone()?;
    let mut fx = (*kept).clone();
    fx.apply_params(params);
    Some(fx)
}

/// Forgets the weapon effects that [`weapon_fx`] has read. Call it when the
/// files of effects change, such as when an addon is turned on or off.
pub fn forget_weapon_fx() {
    READ_WEAPON_FX
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// Starts a weapon `.fxspec` (such as `all_lightsaber_dynamic`) anchored on
/// `anchor`, resolving its `fxhuecolors.tbl` gradient and passing the
/// weapon-script condition values (`ON`, `OFF`, `TRAILS`, `WEAPONHAND`).
#[allow(clippy::too_many_arguments)]
pub fn spawn_weapon_fx(
    commands: &mut Commands,
    install: &tor_vfs::Install,
    hue_table: &swtor_combat_data::fx_hue::FxHueTable,
    fx_spec: &str,
    hue_name: Option<&str>,
    params: &[(String, String)],
    caster: EntityId,
    anchor: Entity,
) -> Option<Entity> {
    let spec = Arc::new(weapon_fx(install, hue_table, fx_spec, hue_name, params)?);
    let id = commands
        .spawn(PendingFxSpawn {
            spec,
            caster,
            target: Some(caster),
            ability: AbilityId(0),
            ground_pos: None,
            anchor_override: None,
            target_entity: Some(anchor),
            takes_caster_scale: false,
            is_weapon: true,
        })
        .id();
    Some(id)
}

/// Ends an effect [`spawn_world_fx`] started (see [`FxStopNow`]). Unlike
/// despawning it, its pieces and looping sounds end with it.
pub fn stop_world_fx(commands: &mut Commands, effect: Entity) {
    commands.entity(effect).try_insert(FxStopNow);
}

/// Active area wind velocity in metres per second applied to particles with
/// `.WindMultiplier != 0.0`.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct FxAreaWind(pub Vec3);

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
        let jitter = Vec3::new(
            (s.next_rand_unit() - 0.5) * amp_m,
            (s.next_rand_unit() - 0.5) * amp_m,
            (s.next_rand_unit() - 0.5) * amp_m,
        );
        let t = (dt * 24.0).clamp(0.0, 1.0);
        s.current_offset = s.current_offset.lerp(jitter, t);
    } else {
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
    /// The effect that asked for the sound, if one did. A loop does not
    /// outlive it (see [`Self::end_loops_of`]).
    pub owner: Option<Entity>,
}

impl AttenuatedSoundEvent {
    /// Ends the endless sounds of an effect that is gone. A sound that ends
    /// by itself plays on.
    pub fn end_loops_of(owner: Entity, fade_out: f32) -> Self {
        Self {
            owner: Some(owner),
            ..Self::stop_only(String::new(), fade_out)
        }
    }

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
            owner: None,
        }
    }
}

/// Pending visual-effect triggers queued from simulation events.
#[derive(Resource, Default)]
pub struct FxCues(pub Vec<FxCue>);

/// Which blow of a ranged attack something belongs to. All the blows that one
/// caster lands on one target with one ability in one step of the sim are one
/// event, and so is each tick of a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Blow {
    /// The number of the event. No two events share one.
    pub event: u64,
    /// The place of the blow in its event, counted from 0 in the sim's order.
    pub index: u16,
    /// How many blows the event has.
    pub of: u16,
}

/// A single visual-effect cue from an ability use or hit.
#[derive(Clone, Copy)]
pub struct FxCue {
    pub caster: EntityId,
    pub target: Option<EntityId>,
    pub ability: AbilityId,
    pub on_hit: bool,
    pub ground_pos: Option<Vec3>,
    pub result: Option<i64>,
    pub part: HitPart,
    /// The blow that a landing of a ranged ability is. The landings of one
    /// event share one run of each script. `None` for a cue that stands alone.
    pub blow: Option<Blow>,
}

/// The two parts of a hit cue. A hit carried by a projectile gives its
/// result to the scripts of its use at once, and starts its own hit scripts
/// only when the projectile lands (see [`crate::held_hits`]). A hit script
/// that launches the projectile itself starts with the result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HitPart {
    #[default]
    Whole,
    Result,
    Effects,
    Looks,
}

/// Kind of character-attached spark telegraph in Action Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionTelegraphKind {
    YellowSparks,
    RedSparks,
}

/// A queued effect trigger of the fight, drained each frame by `viewer_fx`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ActionFxTrigger {
    BlockSparks {
        defender: EntityId,
        attacker: EntityId,
        perfect: bool,
        /// Where the weapons met. `None` is ahead of the defender's hand.
        at: Option<Vec3>,
    },
    StartTelegraph {
        who: EntityId,
        kind: ActionTelegraphKind,
        until_ms: u64,
    },
    StopTelegraph {
        who: EntityId,
    },
    BreakFreeBurst {
        who: EntityId,
    },
    /// SWTOR's own effect for taking cover: the slide's sound and its dust.
    TakeCover {
        who: EntityId,
    },
}

impl ActionFxTrigger {
    /// Whether the rules in force let this effect show. The block's sparks and
    /// the yellow warning of an attack to block follow the block rule. The red
    /// warning of a cast to interrupt follows the bash rule, and the burst
    /// follows the break free rule. Taking cover and ending a warning need no
    /// rule.
    pub fn allowed(&self, rules: sim::Rules) -> bool {
        match self {
            ActionFxTrigger::BlockSparks { .. } => rules.block,
            ActionFxTrigger::StartTelegraph { kind, .. } => kind.allowed(rules),
            ActionFxTrigger::BreakFreeBurst { .. } => rules.break_free,
            ActionFxTrigger::StopTelegraph { .. } | ActionFxTrigger::TakeCover { .. } => true,
        }
    }
}

impl ActionTelegraphKind {
    /// Whether the rules in force let this warning show.
    pub fn allowed(self, rules: sim::Rules) -> bool {
        match self {
            ActionTelegraphKind::YellowSparks => rules.block,
            ActionTelegraphKind::RedSparks => rules.bash,
        }
    }
}

/// Queue of the fight's effect triggers.
#[derive(Resource, Default)]
pub struct ActionFxQueue(pub Vec<ActionFxTrigger>);

/// Translates simulation events into effect triggers. An event whose rule is
/// off queues nothing. Taking cover needs no rule, because cover works in every
/// combat style.
pub fn push_action_fx_events(events: &[sim::Event], rules: sim::Rules, queue: &mut ActionFxQueue) {
    let mut push = |trigger: ActionFxTrigger| {
        if trigger.allowed(rules) {
            queue.0.push(trigger);
        }
    };
    for e in events {
        match *e {
            sim::Event::CoverChanged {
                who,
                in_cover: true,
            } => push(ActionFxTrigger::TakeCover { who }),
            sim::Event::Blocked {
                by, on, perfect, ..
            } => {
                push(ActionFxTrigger::BlockSparks {
                    defender: on,
                    attacker: by,
                    perfect,
                    at: None,
                });
            }
            sim::Event::Telegraph {
                by,
                kind: sim::TelegraphKind::YellowSparks,
                until,
                ..
            } => {
                push(ActionFxTrigger::StartTelegraph {
                    who: by,
                    kind: ActionTelegraphKind::YellowSparks,
                    until_ms: until,
                });
            }
            sim::Event::Telegraph {
                by,
                kind: sim::TelegraphKind::RedSparks,
                until,
                ..
            } => {
                push(ActionFxTrigger::StartTelegraph {
                    who: by,
                    kind: ActionTelegraphKind::RedSparks,
                    until_ms: until,
                });
            }
            sim::Event::Interrupted { who, .. }
            | sim::Event::CastBroken { by: who, .. }
            | sim::Event::Died { who }
            | sim::Event::Stunned { who, .. } => {
                push(ActionFxTrigger::StopTelegraph { who });
            }
            sim::Event::BrokeFree { who, .. } => {
                push(ActionFxTrigger::BreakFreeBurst { who });
            }
            _ => {}
        }
    }
}

static ABILITY_SCRIPTS: Mutex<
    Option<HashMap<AbilityId, Vec<Arc<swtor_combat_data::appearance_script::ScriptPlan>>>>,
> = Mutex::new(None);

static PENDING_PREWARM_PLANS: Mutex<
    Vec<Vec<Arc<swtor_combat_data::appearance_script::ScriptPlan>>>,
> = Mutex::new(Vec::new());

static ABILITY_SCRIPTS_REVISION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Counts the changes made through [`set_ability_scripts`], so a reader can
/// tell when what it took from the scripts is out of date.
pub fn ability_scripts_revision() -> u64 {
    ABILITY_SCRIPTS_REVISION.load(std::sync::atomic::Ordering::Acquire)
}

/// Records the appearance scripts an ability plays. An ability with scripts
/// plays its effects through the script runner, not through its use and hit
/// lists.
pub fn set_ability_scripts(
    id: AbilityId,
    plans: Vec<swtor_combat_data::appearance_script::ScriptPlan>,
) {
    let plans: Vec<Arc<swtor_combat_data::appearance_script::ScriptPlan>> =
        plans.into_iter().map(Arc::new).collect();
    if !plans.is_empty() {
        PENDING_PREWARM_PLANS.lock().unwrap().push(plans.clone());
    }
    let mut guard = ABILITY_SCRIPTS.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    if plans.is_empty() {
        map.remove(&id);
    } else {
        map.insert(id, plans);
    }
    ABILITY_SCRIPTS_REVISION.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// Loads the pictures and models of `effects` in the background, so that they
/// are there when the effects start.
pub fn load_ahead(effects: impl IntoIterator<Item = Arc<swtor_combat_data::fx::ResolvedFx>>) {
    use swtor_combat_data::appearance_script::{ScriptPlan, Start};
    let plan = ScriptPlan {
        name: String::new(),
        start: Start::Use,
        script: fmt_swtor::gom::epp::Script::default(),
        effects: effects.into_iter().map(Some).collect(),
        voices: Vec::new(),
        weapons: Vec::new(),
        caster_weapons: Vec::new(),
        gate: None,
        action_clips: Vec::new(),
    };
    if !plan.effects.is_empty() {
        PENDING_PREWARM_PLANS
            .lock()
            .unwrap()
            .push(vec![Arc::new(plan)]);
    }
}

/// Drains newly registered ability script plans queued for background FX
/// texture/model prewarming in `viewer_fx`.
pub fn take_prewarm_plans() -> Vec<Vec<Arc<swtor_combat_data::appearance_script::ScriptPlan>>> {
    std::mem::take(&mut *PENDING_PREWARM_PLANS.lock().unwrap())
}

pub fn ability_scripts(
    id: AbilityId,
) -> Vec<Arc<swtor_combat_data::appearance_script::ScriptPlan>> {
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
    launches_at(id, swtor_combat_data::appearance_script::Start::Use)
}

/// Whether the scripts that `id` plays when it lands launch a projectile.
/// Many casts keep the shot itself in such a script.
pub fn ability_launches_on_landing(id: AbilityId) -> bool {
    launches_at(id, swtor_combat_data::appearance_script::Start::Hit)
}

/// Whether a script of `id` launches its shots, on the use or when the blows
/// are decided. The body then draws no bolt of its own.
pub fn ability_shots_scripted(id: AbilityId) -> bool {
    ability_launches_projectile(id) || ability_launches_on_landing(id)
}

/// Whether a script of `id` shows the shot at the attacker without launching
/// a projectile, as a laser, a cone of fire or a muzzle flash does. SWTOR adds
/// no bolt to such an attack.
///
/// An effect that draws something at the attacker's gun counts. An effect that
/// draws something at the attacker's body counts only when it goes to somebody
/// or something else, because one from the body to the same body is a glow or a
/// shield. Effects at the target alone, such as impacts, do not count.
pub fn ability_shows_its_shot(id: AbilityId) -> bool {
    use swtor_combat_data::appearance_script::Start;
    ability_scripts(id).iter().any(|plan| {
        let mut effects = plan.script.effects.iter().zip(&plan.effects);
        plan.start != Start::End
            && effects.any(|(cmd, fx)| {
                !cmd.is_projectile()
                    && !cmd.on_appearance_end
                    && fx
                        .as_ref()
                        .is_some_and(|fx| drawn_at_attacker(cmd, fx, plan.start == Start::Use))
            })
    })
}

/// Whether an effect draws something at the attacker's gun, or at the
/// attacker's body on its way to another place. Either end of an effect can be
/// the gun. In a script of the use, an effect that names no actor starts at the
/// attacker.
fn drawn_at_attacker(
    cmd: &fmt_swtor::gom::epp::PlayFx,
    fx: &swtor_combat_data::fx::ResolvedFx,
    on_use: bool,
) -> bool {
    use fmt_swtor::gom::epp::ActorRole;
    use swtor_combat_data::fx::AttachTarget;
    let gun = |role: Option<ActorRole>| {
        matches!(
            role,
            Some(ActorRole::CasterPrimaryRanged | ActorRole::CasterSecondaryRanged)
        )
    };
    let from_body = match cmd.fx_caster_role {
        Some(role) => role == ActorRole::Caster,
        None => on_use,
    };
    let leaves = from_body && cmd.fx_target_role != Some(ActorRole::Caster);
    (gun(cmd.fx_caster_role) || leaves) && fx.draws_at(AttachTarget::Caster)
        || gun(cmd.fx_target_role) && fx.draws_at(AttachTarget::Target)
}

/// Whether the attacker's gun draws OpenHero's plain bolt for `id`. It does so
/// only when no script of the ability shows a shot, so that no gun fires with
/// nothing to see.
pub fn ability_needs_plain_bolt(id: AbilityId) -> bool {
    !ability_shots_scripted(id) && !ability_shows_its_shot(id)
}

fn launches_at(id: AbilityId, start: swtor_combat_data::appearance_script::Start) -> bool {
    ability_scripts(id)
        .iter()
        .any(|p| p.start == start && p.launches_projectile())
}

/// Whether a script of `id` plays SWTOR's own sound of a bolt that a lightsaber
/// turns aside.
pub fn ability_sounds_deflection(id: AbilityId) -> bool {
    ability_scripts(id).iter().any(|p| {
        p.script.effects.iter().any(|e| {
            e.sound().is_some_and(|s| {
                s.eq_ignore_ascii_case(swtor_combat_data::combat_audio::SABER_DEFLECT_1)
            })
        })
    })
}

/// Whether a use of `id` already plays a weapon-fire sound through its
/// `.epp` appearance scripts (excluding handling foley, powerup, hum, and impact).
pub fn ability_has_weapon_fire_sound(id: AbilityId) -> bool {
    ability_scripts(id).iter().any(|p| {
        // A burst's shots can come from the script of its landing.
        (p.start == swtor_combat_data::appearance_script::Start::Use || p.launches_projectile())
            && p.script.effects.iter().any(|e| {
                let fx = e.fx.to_ascii_lowercase();
                fx.starts_with("audio_weapon_ranged_fire")
                    || e.sound().is_some_and(|s| {
                        let low = s.to_ascii_lowercase();
                        low.contains("_fire")
                            && !low.contains("handling_foley")
                            && !low.contains("powerup")
                            && !low.contains("hum_loop")
                            && !low.contains("impact")
                    })
            })
    })
}

/// Animation notes the bodies reached this frame, by body.
static BODY_NOTES: Mutex<Vec<(EntityId, u32)>> = Mutex::new(Vec::new());

/// The body `who` reached these animation notes this frame.
pub fn push_body_notes(who: EntityId, notes: &[u32]) {
    if notes.is_empty() {
        return;
    }
    let mut q = BODY_NOTES.lock().unwrap();
    if q.len() > 4096 {
        q.clear();
    }
    q.extend(notes.iter().map(|&n| (who, n)));
}

pub fn take_body_notes() -> Vec<(EntityId, u32)> {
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
                        .map(|s| s * swtor_combat_data::fx::FX_TO_METRES),
                    hue,
                });
            }
        }
    }
    None
}

/// The ability animation each caster is playing.
static PLAYING: Mutex<Option<HashMap<EntityId, AbilityId>>> = Mutex::new(None);
/// Ability animations that ended: the caster, the ability, and whether the
/// effects end at once.
static ENDED: Mutex<Vec<(EntityId, AbilityId, bool)>> = Mutex::new(Vec::new());

/// The body of `caster` started the animation of `ability`.
pub fn caster_action_started(caster: EntityId, ability: AbilityId) {
    let mut playing = PLAYING.lock().unwrap();
    let map = playing.get_or_insert_with(HashMap::new);
    if let Some(prev) = map.insert(caster, ability)
        && prev != ability
    {
        ENDED.lock().unwrap().push((caster, prev, true));
    }
}

/// The ability animation of `caster` ended. `at_once` is set when something
/// cut it short (a death, a stun or a knockdown).
pub fn caster_action_finished(caster: EntityId, at_once: bool) {
    let mut playing = PLAYING.lock().unwrap();
    if let Some(prev) = playing.as_mut().and_then(|m| m.remove(&caster)) {
        ENDED.lock().unwrap().push((caster, prev, at_once));
    }
}

/// When the blow of the ability clip that each body started last lands, in
/// seconds from the clip's start.
static BLOWS_LAND: Mutex<Option<HashMap<EntityId, (AbilityId, f32)>>> = Mutex::new(None);

/// Notes when the blow lands of the clip that `caster` started for `ability`.
/// Some clips do not say it.
pub fn note_blow_lands(caster: EntityId, ability: AbilityId, at: Option<f32>) {
    let mut lands = BLOWS_LAND.lock().unwrap();
    let map = lands.get_or_insert_with(HashMap::new);
    match at {
        Some(at) => map.insert(caster, (ability, at)),
        None => map.remove(&caster),
    };
}

/// When the blow of the clip lands that `caster` started for `ability`, in
/// seconds from the clip's start, if the clip says it.
pub fn blow_lands(caster: EntityId, ability: AbilityId) -> Option<f32> {
    let lands = BLOWS_LAND.lock().unwrap();
    let (of, at) = lands.as_ref()?.get(&caster)?;
    (*of == ability).then_some(*at)
}

/// Whether `caster` is playing an ability animation.
pub fn caster_action_playing(caster: EntityId) -> bool {
    PLAYING
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|m| m.contains_key(&caster))
}

/// The ability animation `caster` is currently playing, if any.
pub fn caster_action(caster: EntityId) -> Option<AbilityId> {
    PLAYING
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&caster).copied())
}

/// Drains ended caster ability animations for `viewer_fx::fx::appearance`.
pub fn take_caster_action_ended() -> Vec<(EntityId, AbilityId, bool)> {
    std::mem::take(&mut *ENDED.lock().unwrap())
}

#[cfg(test)]
mod weapon_fx_tests {
    use super::*;
    use swtor_combat_data::fx_hue::FxHueTable;

    /// A game folder whose only file is the effect `name`, or is another file
    /// when there is no `name`.
    fn install(folder: &str, name: Option<&str>) -> (std::path::PathBuf, tor_vfs::Install) {
        let light = br#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='_fxLightList'>
                <e><f name='_fxName'>glow</f><f name='_fxWhenToStart'>ONFXSTART</f><f name='_fxUseHue'>true</f></e>
            </f>
            <f name='_fx3DSoundList'>
                <e><f name='_fxName'>ignite</f><f name='_fxResourceName'>Play_a</f><f name='_fxWhenToStart'>ONFXSTART</f></e>
            </f>
        </node></marshalData></nodeWClasses>"#;
        let path = name.map_or_else(
            || "/resources/other.txt".to_string(),
            |name| format!("/resources/art/fx/fxspec/{name}.fxspec"),
        );
        let root = std::env::temp_dir().join(format!("openhero-{folder}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Assets")).unwrap();
        std::fs::write(
            root.join("Assets/swtor_main_global_1.tor"),
            tor_vfs::myp::build(&[(tor_vfs::hash::file_hash(&path), light.as_slice(), true)]),
        )
        .unwrap();
        let install = tor_vfs::Install::open(&root).unwrap();
        (root, install)
    }

    /// The files are read for the first blade only. Every later one has the
    /// condition values of its own, and is the same as if it had been read.
    #[test]
    fn a_weapon_effect_is_read_from_the_files_once() {
        let name = "test/kept_blade";
        let (with, there) = install("weapon-fx-there", Some(name));
        let (without, gone) = install("weapon-fx-gone", None);
        let hues = FxHueTable::parse(
            b"<Row><HueName>RED</HueName><HueGradient>[0:#1,0,0,1:L][1:#1,0.5,0.5,1:L]O</HueGradient></Row>",
        );
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        let on = crate::weapon_on_params(false, "RIGHT");
        let off = vec![pair("OFF", "TRUE"), pair("WEAPONHAND", "LEFT")];
        let from_files = |params: &[(String, String)], hue: Option<&str>| {
            let hue = hue.and_then(|name| hues.get(name));
            swtor_combat_data::fx::resolve_with_hue(&there, name, true, params, hue)
                .expect("the effect's file")
        };

        for hue in [None, Some("RED")] {
            // Nothing is known about it, and its file is not there.
            forget_weapon_fx();
            assert!(weapon_fx(&gone, &hues, name, hue, &on).is_none());
            forget_weapon_fx();
            let first = weapon_fx(&there, &hues, name, hue, &on).expect("read");
            assert_eq!(first, from_files(&on, hue));
            assert_eq!(first.condition_values, on);
            // It does not need its file any more.
            let second = weapon_fx(&gone, &hues, name, hue, &off).expect("kept");
            assert_eq!(second, from_files(&off, hue));
            assert_eq!(second.condition_values, off);
            let third = weapon_fx(&gone, &hues, name, hue, &on).expect("kept");
            assert_eq!(third, first);
        }
        // Each hue is an effect of its own.
        assert_ne!(from_files(&on, None), from_files(&on, Some("RED")));
        // A binding changes the file's fields, so the files are read for it.
        let bound = vec![pair("@fxScale", "2")];
        assert!(weapon_fx(&gone, &hues, name, None, &bound).is_none());
        assert_eq!(
            weapon_fx(&there, &hues, name, None, &bound),
            Some(from_files(&bound, None))
        );

        for root in [with, without] {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

#[cfg(test)]
mod shot_tests {
    use super::*;
    use fmt_swtor::gom::epp::{ActorRole, PlayFx, Script};
    use swtor_combat_data::appearance_script::{ScriptPlan, Start};
    use swtor_combat_data::fx::{ResolvedFx, resolve_projectile_fallback};

    fn command(caster: Option<ActorRole>, target: Option<ActorRole>) -> PlayFx {
        PlayFx {
            fx: "test".into(),
            params: Vec::new(),
            implicit_bindings: Vec::new(),
            handle: None,
            is_looping: false,
            fx_priority: 2,
            fx_channel: 1,
            step: 1,
            trigger: None,
            fx_caster: None,
            fx_target: None,
            fx_caster_role: caster,
            fx_target_role: target,
            caster_bone: None,
            target_bone: None,
            caster_bone_var: None,
            target_bone_var: None,
            on_projectile_hit: false,
            on_appearance_end: false,
            projectile_speed: None,
            projectile_arc: None,
            projectile_near_distance: None,
            projectile_trajectory: Default::default(),
            projectile_name: None,
            projectile_constant_time: None,
            projectile_start_offset: 0.0,
            projectile_server_time: false,
        }
    }

    /// Gives the ability `id` one script that starts at `start` and plays one
    /// effect.
    fn play(id: u64, start: Start, command: PlayFx, fx: ResolvedFx) -> AbilityId {
        let id = AbilityId(id);
        let plan = ScriptPlan {
            name: "epp.test_shot".into(),
            start,
            script: Script {
                effects: vec![command],
                ..Default::default()
            },
            effects: vec![Some(Arc::new(fx))],
            voices: Vec::new(),
            weapons: Vec::new(),
            caster_weapons: Vec::new(),
            gate: None,
            action_clips: Vec::new(),
        };
        set_ability_scripts(id, vec![plan]);
        id
    }

    /// An effect that draws a glow at its caster's end.
    fn glow() -> ResolvedFx {
        resolve_projectile_fallback("missile", "fx_muzzle", "vfx_aim01", 4.0, 0.0)
    }

    #[test]
    fn a_shot_that_the_script_shows_needs_no_plain_bolt() {
        use ActorRole::{Caster, CasterPrimaryRanged, CasterSecondaryRanged, GroundTarget, Target};
        // The gun's laser, the second gun's flash, and a cone from the body.
        for (i, (from, to)) in [
            (Some(CasterPrimaryRanged), Some(Target)),
            (Some(CasterPrimaryRanged), Some(CasterPrimaryRanged)),
            (Some(CasterSecondaryRanged), Some(GroundTarget)),
            (Some(Caster), Some(Target)),
            (None, None),
        ]
        .into_iter()
        .enumerate()
        {
            let id = play(990_200 + i as u64, Start::Use, command(from, to), glow());
            assert!(ability_shows_its_shot(id), "{from:?} to {to:?}");
            assert!(!ability_needs_plain_bolt(id), "{from:?} to {to:?}");
        }
    }

    #[test]
    fn a_flash_at_the_gun_counts_at_either_end_of_its_effect() {
        use ActorRole::{Caster, CasterPrimaryRanged, Target};
        let mut at_target = glow();
        at_target.dummies[0].place.attach = swtor_combat_data::fx::NodeRef::Target;
        let to = |who| command(Some(Caster), Some(who));
        let flash = play(
            990_210,
            Start::Use,
            to(CasterPrimaryRanged),
            at_target.clone(),
        );
        assert!(ability_shows_its_shot(flash));
        let impact = play(990_211, Start::Use, to(Target), at_target);
        assert!(!ability_shows_its_shot(impact));
    }

    #[test]
    fn an_impact_a_glow_or_a_sound_is_no_shot() {
        use ActorRole::{Caster, CasterPrimaryRanged, Target};
        let gun = || command(Some(CasterPrimaryRanged), Some(Target));
        let mut late = gun();
        late.on_appearance_end = true;
        let impact = command(Some(Target), Some(Target));
        let shield = command(Some(Caster), Some(Caster));
        for (i, (start, cmd, fx)) in [
            (Start::Hit, impact, glow()),
            (Start::Use, shield, glow()),
            // On a landing, an effect without a place is at the target.
            (Start::Hit, command(None, None), glow()),
            (Start::End, gun(), glow()),
            (Start::Use, late, glow()),
            // This effect holds only a sound.
            (Start::Use, gun(), ResolvedFx::default()),
        ]
        .into_iter()
        .enumerate()
        {
            let id = play(990_220 + i as u64, start, cmd, fx);
            assert!(!ability_shows_its_shot(id), "case {i}");
            assert!(ability_needs_plain_bolt(id), "case {i}");
        }
        assert!(ability_needs_plain_bolt(AbilityId(990_239)));
    }

    #[test]
    fn a_launched_shot_needs_no_plain_bolt() {
        let mut launch = command(
            Some(ActorRole::CasterPrimaryRanged),
            Some(ActorRole::Target),
        );
        launch.projectile_speed = Some(4.0);
        // The carrier draws nothing, but the script has its own shot.
        let unseen =
            resolve_projectile_fallback("blaster_bolt", "fx_muzzle", "vfx_aim01", 4.0, 0.0);
        let id = play(990_240, Start::Use, launch, unseen);
        assert!(!ability_shows_its_shot(id));
        assert!(ability_shots_scripted(id));
        assert!(!ability_needs_plain_bolt(id));
    }
}
