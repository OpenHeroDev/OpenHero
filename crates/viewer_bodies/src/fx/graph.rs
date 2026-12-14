use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use swtor_world::fx::{NodeRef, 
    AttachTarget, FxTimerType, FxTrigger, ResolvedArc, ResolvedFx, ResolvedModelFader,
    ResolvedTransformer,
};
use viewer::state::{Game, SharedInstall, Walk};

use super::*;
use crate::{Body, SkinnedBody};

pub(super) enum FxEvent {
    FxStart,
    Started(String),
    ProjectileNear(String),
    TargetComplete(String),
    Stopped(String),
    TimedOut(String),
    /// A node's `ONEXPIRE` trigger. Nothing raises it: the guessed node
    /// lifetimes that did were removed, and what raises it in the client
    /// was not found (audit item G4).
    #[allow(dead_code)]
    Expired(String),
    TransformStart(String),
    TransformStop(String),
    TransformReverse(String),
    TransformRepeat(String),
    TransformArcApex(String),
    ModelFaderRepeat(String),
    ModelFaderReverse(String),
    LostTarget(String),
    AnimationNote(String),
    /// A group's fire-rate tick: the group's name and its tick count.
    Tick(String, u32),
}

#[derive(Clone, Debug)]
pub(super) enum ActionKind {
    StartGroup(usize),
    StartDummy(usize),
    StartModel(usize),
    StartProjector(usize),
    StartEmitter(usize),
    StartLight(usize),
    StartLightning(usize),
    StartAttacher(usize),
    StartTransformer(usize),
    StartArc(usize),
    StartModelFader(usize),
    StartSound(usize),
    /// Posts a started sound's stop event when its own stop trigger fires.
    StopSound(usize),
    StopGroup(String),
    StopNode(String),
}

impl ActionKind {
    /// The start conditions of the node this action starts, if it starts one.
    pub(super) fn gate<'a>(&self, spec: &'a ResolvedFx) -> Option<&'a fmt_swtor::fxspec::StartGate> {
        Some(match *self {
            ActionKind::StartGroup(i) => &spec.groups.get(i)?.gate,
            ActionKind::StartDummy(i) => &spec.dummies.get(i)?.gate,
            ActionKind::StartModel(i) => &spec.models.get(i)?.gate,
            ActionKind::StartProjector(i) => &spec.projectors.get(i)?.gate,
            ActionKind::StartEmitter(i) => &spec.emitters.get(i)?.gate,
            ActionKind::StartLight(i) => &spec.lights.get(i)?.gate,
            ActionKind::StartLightning(i) => &spec.lightning.get(i)?.gate,
            ActionKind::StartAttacher(i) => &spec.attachers.get(i)?.gate,
            ActionKind::StartTransformer(i) => &spec.transformers.get(i)?.gate,
            ActionKind::StartArc(i) => &spec.arcs.get(i)?.gate,
            ActionKind::StartModelFader(i) => &spec.model_faders.get(i)?.gate,
            ActionKind::StartSound(i) => &spec.sounds.get(i)?.gate,
            ActionKind::StopSound(_) | ActionKind::StopGroup(_) | ActionKind::StopNode(_) => {
                return None;
            }
        })
    }

    pub(super) fn priority(&self) -> u8 {
        match self {
            ActionKind::StartGroup(_) => 0,
            ActionKind::StartDummy(_) => 1,
            ActionKind::StartModel(_) => 2,
            ActionKind::StartProjector(_) => 3,
            ActionKind::StartEmitter(_) => 4,
            ActionKind::StartLight(_) => 5,
            ActionKind::StartLightning(_) => 6,
            ActionKind::StartAttacher(_) => 7,
            ActionKind::StartTransformer(_) => 8,
            ActionKind::StartArc(_) => 9,
            ActionKind::StartModelFader(_) => 10,
            ActionKind::StartSound(_) => 4,
            ActionKind::StopGroup(_) => 11,
            ActionKind::StopNode(_) => 12,
            ActionKind::StopSound(_) => 13,
        }
    }
}

pub(super) struct PendingAction {
    pub(super) fire_at: f32,
    pub(super) kind: ActionKind,
}

pub(super) const FIRED_GRP: u8 = 0;
pub(super) const FIRED_STOP_GRP: u8 = 1;
pub(super) const FIRED_DUM: u8 = 2;
pub(super) const FIRED_MOD: u8 = 3;
pub(super) const FIRED_EMT: u8 = 4;
pub(super) const FIRED_PRJ: u8 = 6;
pub(super) const FIRED_LGT: u8 = 7;
pub(super) const FIRED_ZAP: u8 = 8;
pub(super) const FIRED_TR: u8 = 9;
pub(super) const FIRED_ARC: u8 = 10;
pub(super) const FIRED_ATT: u8 = 11;
pub(super) const FIRED_MF: u8 = 12;
pub(super) const FIRED_SND: u8 = 13;

/// The next deadline of a repeating fire-rate timer that has fired. The
/// client moves the deadline to the first whole period after the current
/// time, so a long frame drops the periods it skipped instead of firing
/// them all.
fn next_fire(deadline: f32, now: f32, period: f32) -> f32 {
    let late = now - deadline;
    deadline + late + (period - late % period)
}

pub(super) fn build_group_names(spec: &ResolvedFx) -> HashSet<String> {
    spec.groups
        .iter()
        .filter(|g| !g.name.is_empty())
        .map(|g| g.name.to_ascii_lowercase())
        .collect()
}


pub(super) struct ActiveTransformer {
    pub(super) entity: Entity,
    pub(super) tr: ResolvedTransformer,
    pub(super) age: f32,
    pub(super) last_cycle: u32,
    pub(super) base_pos: Vec3,
    pub(super) base_rot: Quat,
    pub(super) base_scale: Vec3,
    pub(super) initialized: bool,
}

pub(super) struct ActiveArc {
    pub(super) entity: Entity,
    pub(super) arc: ResolvedArc,
    pub(super) age: f32,
    pub(super) apex_fired: bool,
    pub(super) start_pos: Vec3,
    pub(super) end_pos: Vec3,
    pub(super) initialized: bool,
}

pub(super) struct ActiveFader {
    pub(super) material: Handle<StandardMaterial>,
    pub(super) fader: ResolvedModelFader,
    pub(super) age: f32,
    pub(super) last_cycle: u32,
}

/// Live runtime execution of a single `_FxSpec` node graph.
#[derive(Component)]
pub struct FxInstance {
    pub(super) spec: Arc<ResolvedFx>,
    /// The ability's caster, even when the effect sits on another body.
    pub(super) owner_caster: EntityId,
    pub(super) caster: EntityId,
    pub(super) target: Option<EntityId>,
    pub(super) ability: AbilityId,
    /// The appearance that played this effect, when its script is known.
    /// Its end decides when this effect ends.
    pub(super) appearance: Option<u64>,
    /// A projectile mover of this effect arrived this frame.
    pub(super) saw_arrival: bool,
    pub(super) anchor_override: Option<Vec3>,
    pub(super) ground_pos: Option<Vec3>,
    pub(super) age: f32,
    /// When the master's fire-rate timer fires next, in effect age. NaN
    /// until the master starts.
    pub(super) master_next_fire: f32,
    pub(super) tick_count: u32,
    pub(super) oneshot_fired: bool,
    /// Indices of the sounds this instance has actually started, so ending
    /// the effect stops those and only those.
    pub(super) sounds_started: HashSet<u16>,
    pub(super) start_delay: f32,
    pub(super) started: bool,
    pub(super) implicit_applied: bool,
    pub(super) lost_target_fired: bool,
    pub(super) max_age: f32,
    pub(super) target_bone_override: Option<String>,
    /// Optional target entity override (used for weapon `.fxspec` anchors so
    /// `TARGET` binds to `fx_saber` while `CASTER` stays the character).
    pub(super) target_entity: Option<Entity>,
    /// The script's caster bone override (the client's caster block bone).
    pub(super) caster_bone_override: Option<String>,
    /// The flying projectile this effect rides on. When set, it is both the
    /// effect's `CASTER` and its `TARGET`, as in the client.
    pub(super) carrier: Option<Entity>,
    /// The carrier's flight in the projectile oracle, and the destination
    /// bone (or body) it flies toward.
    /// A projectile launch the script asked for, done on the effect's first
    /// step (see [`super::place::LaunchOrder`]).
    pub(super) launch: Option<super::place::LaunchOrder>,
    pub(super) carrier_flight: Option<(crate::projectile_oracle::ProjectileTransactionId, Option<Entity>)>,
    /// World transforms of nodes spawned this frame, whose
    /// `GlobalTransform` is not computed yet. Cleared every frame.
    pub(super) spawn_world: HashMap<Entity, GlobalTransform>,
    /// The continuous spawner of each emitter node, by node name.
    pub(super) node_emitters: HashMap<String, Entity>,
    pub(super) nodes: HashMap<String, Entity>,
    pub(super) node_materials: HashMap<String, Handle<StandardMaterial>>,
    pub(super) fired: HashSet<(u8, u16)>,
    pub(super) group_names: HashSet<String>,
    pub(super) events: Vec<FxEvent>,
    pub(super) group_timeouts: Vec<(String, f32)>,
    /// Running group fire-rate timers: name, next fire age, rate, timer type
    /// and tick count. Stopping a group cancels its timer.
    pub(super) group_fire: Vec<(String, f32, f32, FxTimerType, u32)>,
    /// Groups that have stopped. A group stops once.
    pub(super) groups_stopped: HashSet<String>,
    /// The master's own stop trigger has fired.
    pub(super) master_stop_fired: bool,
    /// The master has stopped. Without a pending timeout, the effect is
    /// destroyed 5 seconds later (`master_destroy_at`).
    pub(super) master_stopped: bool,
    pub(super) master_destroy_at: Option<f32>,
    /// The authored master timeout has passed.
    pub(super) master_timed_out: bool,
    /// Set for an effect that no live appearance holds and that has no
    /// authored timeout. It is removed once it has started and has no
    /// start action still waiting.
    pub(super) remove_once_started: bool,
    pub(super) pending: Vec<PendingAction>,
    pub(super) movers: Vec<super::place::PlacedMover>,
    pub(super) transformers: Vec<ActiveTransformer>,
    pub(super) arcs: Vec<ActiveArc>,
    pub(super) faders: Vec<ActiveFader>,
    pub(super) owned: Vec<Entity>,
    pub(super) debris_picks: HashMap<(String, String), usize>,
}

impl FxInstance {
    /// Queues an `ONANIMATIONNOTE` event onto this live FX instance.
    pub fn push_animation_note(&mut self, note: impl Into<String>) {
        self.events.push(FxEvent::AnimationNote(note.into()));
    }

    pub fn spec_name(&self) -> &str {
        &self.spec.name
    }
    pub fn age(&self) -> f32 {
        self.age
    }
    pub fn max_age(&self) -> f32 {
        self.max_age
    }
    pub fn caster_id(&self) -> EntityId {
        self.caster
    }
    pub fn target_id(&self) -> Option<EntityId> {
        self.target
    }
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
    pub fn mover_count(&self) -> usize {
        self.movers.len()
    }
    pub fn stopping(&self) -> bool {
        self.master_stopped
    }
    pub fn owned_count(&self) -> usize {
        self.owned.len()
    }
}

pub(super) fn trigger_matches(
    trigger: FxTrigger,
    target_name: &str,
    owner_name: &str,
    event: &FxEvent,
    master_name: &str,
    group_names: &HashSet<String>,
    want_tick: u32,
) -> bool {
    match (trigger, event) {
        (FxTrigger::Never, _) => false,
        (FxTrigger::OnFxStart, FxEvent::FxStart) => {
            let t = target_name.trim();
            if t.is_empty() {
                owner_name.is_empty()
                    || owner_name.eq_ignore_ascii_case("root")
                    || owner_name.eq_ignore_ascii_case("main")
                    || (!master_name.is_empty() && owner_name.eq_ignore_ascii_case(master_name))
                    || !group_names.contains(&owner_name.to_ascii_lowercase())
            } else {
                (!master_name.is_empty() && t.eq_ignore_ascii_case(master_name))
                    || (master_name.is_empty()
                        && (t.eq_ignore_ascii_case("root")
                            || t.eq_ignore_ascii_case("main")
                            || t.eq_ignore_ascii_case("master")))
            }
        }
        (FxTrigger::OnFxStart, FxEvent::Started(src)) => {
            let t = target_name.trim();
            if t.is_empty() {
                !owner_name.is_empty() && src.eq_ignore_ascii_case(owner_name)
            } else {
                src.eq_ignore_ascii_case(t)
            }
        }
        (
            FxTrigger::OnTargetComplete,
            FxEvent::TargetComplete(src) | FxEvent::ProjectileNear(src),
        )
        | (FxTrigger::OnCollide, FxEvent::TargetComplete(src))
        | (FxTrigger::OnLostTarget, FxEvent::LostTarget(src)) => {
            let t = target_name.trim();
            if t.is_empty() {
                (!owner_name.is_empty() && src.eq_ignore_ascii_case(owner_name))
                    || (!master_name.is_empty() && src.eq_ignore_ascii_case(master_name))
            } else {
                src.eq_ignore_ascii_case(t)
            }
        }
        (FxTrigger::OnAnimationNote, FxEvent::AnimationNote(note)) => {
            let t = target_name.trim();
            t.is_empty() || note.eq_ignore_ascii_case(t)
        }
        (FxTrigger::OnAnimationNote, FxEvent::FxStart) => target_name.trim().is_empty(),
        (FxTrigger::OnFxStop, FxEvent::Stopped(src)) => {
            let t = target_name.trim();
            if t.is_empty() {
                (!owner_name.is_empty() && src.eq_ignore_ascii_case(owner_name))
                    || (!master_name.is_empty() && src.eq_ignore_ascii_case(master_name))
            } else {
                src.eq_ignore_ascii_case(t)
            }
        }
        (FxTrigger::OnFxTimeout, FxEvent::TimedOut(src))
        | (FxTrigger::OnExpire, FxEvent::Expired(src))
        | (FxTrigger::OnTransformStart, FxEvent::TransformStart(src))
        | (FxTrigger::OnTransformStop, FxEvent::TransformStop(src))
        | (FxTrigger::OnTransformReverse, FxEvent::TransformReverse(src))
        | (FxTrigger::OnTransformRepeat, FxEvent::TransformRepeat(src))
        | (FxTrigger::OnTransformArcApex, FxEvent::TransformArcApex(src))
        | (FxTrigger::OnModelFaderRepeat, FxEvent::ModelFaderRepeat(src))
        | (FxTrigger::OnModelFaderReverse, FxEvent::ModelFaderReverse(src)) => {
            let t = target_name.trim();
            if t.is_empty() {
                (!owner_name.is_empty() && src.eq_ignore_ascii_case(owner_name))
                    || (!master_name.is_empty() && src.eq_ignore_ascii_case(master_name))
            } else {
                src.eq_ignore_ascii_case(t)
            }
        }
        (FxTrigger::OnFxTick, FxEvent::Tick(src, n)) => {
            let t = target_name.trim();
            let name_ok = if t.is_empty() {
                (!owner_name.is_empty() && src.eq_ignore_ascii_case(owner_name))
                    || (!master_name.is_empty() && src.eq_ignore_ascii_case(master_name))
            } else {
                src.eq_ignore_ascii_case(t)
            };
            name_ok && (want_tick == 0 || *n == want_tick)
        }
        _ => false,
    }
}

/// Computes random-debris group picks so groups with >= 4 models stacked on the
/// same attach node (e.g. `g_DebrisChunk`) pick one model per cast instead of all.
pub(super) fn build_debris_picks(spec: &ResolvedFx, seed: u32) -> HashMap<(String, String), usize> {
    let mut buckets: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (idx, m) in spec.models.iter().enumerate() {
        let Some(attach_node) = m.attach_to_node.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        let key = (
            m.owner_name.to_ascii_lowercase(),
            attach_node.to_ascii_lowercase(),
        );
        buckets.entry(key).or_default().push(idx);
    }
    let mut picks = HashMap::new();
    for (key, indices) in buckets {
        if indices.len() >= 4 {
            let chosen = indices[(seed as usize) % indices.len()];
            picks.insert(key, chosen);
        }
    }
    picks
}

/// Starts the script runs of this frame's ability cues, and ends the caster
/// animation holds of a failed activation or a death (`FxStops`).
#[allow(clippy::too_many_arguments)]
pub fn spawn_fx(
    mut commands: Commands,
    mut cues: ResMut<FxCues>,
    mut stops: ResMut<FxStops>,
    (time, mut appearances, mut scripts): (
        Res<Time>,
        ResMut<super::FxAppearances>,
        ResMut<super::FxScripts>,
    ),
    mut shake: ResMut<FxCameraShake>,
    game: Option<Res<Game>>,
    mut instances: Query<(Entity, &mut FxInstance)>,
) {
    let now_secs = time.elapsed_secs();
    if !stops.0.is_empty() {
        for (caster, ability) in stops.0.drain(..) {
            // A failed activation or a death ends the caster's animation
            // holds at once, and the effects of those appearances with them.
            appearances.cut(caster, ability);
        }
    }
    if cues.0.is_empty() {
        return;
    }
    for cue in cues.0.drain(..) {
        // Every ability's effects play through the script runner.
        let plans = ability_scripts(cue.ability);
        if plans.is_empty() {
            continue;
        }
        scripts.cue(
            &mut commands,
            now_secs,
            &cue,
            &plans,
            &mut appearances,
            &mut shake,
            game.as_deref(),
            &mut instances,
        );
    }
}

/// Spawns one effect for a cue, under `appearance` when it has one.
pub(super) fn spawn_cue_effect(
    commands: &mut Commands,
    spec: Arc<ResolvedFx>,
    cue: &FxCue,
    appearance: Option<u64>,
    shake: &mut FxCameraShake,
    game: Option<&Game>,
) -> Entity {
    let seed = CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // If the epp script used `ROLL` on `varTargetBone`, pick a weighted
    // bone per cast so multi-hit/barrage abilities distribute impacts.
    let target_bone_override = if !spec.rolled_target_bones.is_empty() {
        let total_w: i64 = spec
            .rolled_target_bones
            .iter()
            .map(|(_, w)| (*w).max(1))
            .sum();
        let pick_w = (seed as i64) % total_w.max(1);
        let mut acc = 0i64;
        let mut chosen = spec.rolled_target_bones[0].0.as_str();
        for (bone, w) in &spec.rolled_target_bones {
            acc += (*w).max(1);
            if pick_w < acc {
                chosen = bone.as_str();
                break;
            }
        }
        Some(chosen.to_string())
    } else {
        None
    };
    let player_id = game.and_then(|g| g.world.units.first().map(|u| u.id));
    for &(mag, dur, actor) in &spec.camera_shakes {
        // Scope shake by `epp` `Actor`: `2 = Global` (always), `3 = Caster`, `4 = Target`.
        let allowed = match actor {
            3 => player_id.is_none_or(|p| p == cue.caster),
            4 => player_id.is_none_or(|p| cue.target == Some(p)),
            _ => true,
        };
        if allowed {
            shake
                .active
                .push(ActiveShake::new(mag, dur, 0.0, actor, seed));
        }
    }
    let start_delay = spec.instance_start_delay.max(0.0);
    // An effect that a live appearance holds ends with its appearance. One
    // with an authored master timeout ends by the client's master rule (see
    // the master timeout check in the step). Any other effect has nothing to
    // hold it, so it is removed as soon as it has started: its sounds keep
    // playing, and its visual nodes go with it. These are the voice and
    // weapon carriers and the effects of a run's end steps.
    let authored_timeout = spec.master_timeout_authored > 0.0
        && spec.master_timeout == spec.master_timeout_authored;
    let remove_once_started = appearance.is_none() && !authored_timeout;
    let debris_picks = build_debris_picks(&spec, seed);
    let mut initial_events = Vec::new();
    let started = start_delay <= 0.0;
    if started {
        initial_events.push(FxEvent::FxStart);
        if !spec.master_name.is_empty() {
            initial_events.push(FxEvent::Started(spec.master_name.clone()));
        }
    }
    let fx_caster = match spec.caster_override {
        Some(AttachTarget::Target) => cue.target.unwrap_or(cue.caster),
        _ => cue.caster,
    };
    let fx_target = match spec.target_override {
        Some(AttachTarget::Caster) => Some(cue.caster),
        Some(AttachTarget::Target) => cue.target,
        None => cue.target,
    };
    let group_names = build_group_names(&spec);
    commands
        .spawn(FxInstance {
        spec,
        owner_caster: cue.caster,
        caster: fx_caster,
        target: fx_target,
        ability: cue.ability,
        appearance,
        saw_arrival: false,
        anchor_override: None,
        ground_pos: cue.ground_pos,
        age: 0.0,
        master_next_fire: f32::NAN,
        tick_count: 0,
        oneshot_fired: false,
        sounds_started: HashSet::new(),
        start_delay,
        started,
        implicit_applied: false,
        lost_target_fired: false,
        max_age: f32::INFINITY,
        target_bone_override,
        target_entity: None,
        nodes: HashMap::new(),
        caster_bone_override: None,
        carrier: None,
        carrier_flight: None,
        launch: None,
        spawn_world: HashMap::new(),
        node_emitters: HashMap::new(),
        node_materials: HashMap::new(),
        fired: HashSet::new(),
        group_names,
        events: initial_events,
        group_timeouts: Vec::new(),
        group_fire: Vec::new(),
        groups_stopped: HashSet::new(),
        master_stop_fired: false,
        master_stopped: false,
        master_destroy_at: None,
        master_timed_out: false,
        remove_once_started,
        pending: Vec::new(),
        movers: Vec::new(),
        transformers: Vec::new(),
        arcs: Vec::new(),
        faders: Vec::new(),
        owned: Vec::new(),
        debris_picks,
    })
    .id()
}

/// Spawns a weapon's `.fxspec` (such as `all_lightsaber_dynamic`) on an anchor
/// entity (`fx_saber`), resolving its `fxhuecolors.tbl` gradient and passing
/// the weapon-script condition values (`ON`, `OFF`, `TRAILS`, `WEAPONHAND`).
pub fn spawn_weapon_fx(
    commands: &mut Commands,
    install: &tor_vfs::Install,
    hue_table: &swtor_world::fx_hue::FxHueTable,
    fx_spec: &str,
    hue_name: Option<&str>,
    params: &[(String, String)],
    caster: EntityId,
    anchor: Entity,
) -> Option<Entity> {
    let hue = hue_name.and_then(|name| hue_table.get(name));
    let spec = Arc::new(swtor_world::fx::resolve_with_hue(
        install, fx_spec, true, params, hue,
    )?);
    let group_names = build_group_names(&spec);
    let mut initial_events = vec![FxEvent::FxStart];
    if !spec.master_name.is_empty() {
        initial_events.push(FxEvent::Started(spec.master_name.clone()));
    }
    let id = commands
        .spawn(FxInstance {
            spec,
            owner_caster: caster,
            caster,
            target: Some(caster),
            ability: play::AbilityId(0),
            appearance: None,
            saw_arrival: false,
            anchor_override: None,
            ground_pos: None,
            age: 0.0,
            master_next_fire: f32::NAN,
            tick_count: 0,
            oneshot_fired: false,
            sounds_started: HashSet::new(),
            start_delay: 0.0,
            started: true,
            implicit_applied: true,
            lost_target_fired: false,
            max_age: f32::INFINITY,
            target_bone_override: None,
            target_entity: Some(anchor),
            nodes: HashMap::new(),
            caster_bone_override: None,
            carrier: None,
            carrier_flight: None,
            launch: None,
            spawn_world: HashMap::new(),
            node_emitters: HashMap::new(),
            node_materials: HashMap::new(),
            fired: HashSet::new(),
            group_names,
            events: initial_events,
            group_timeouts: Vec::new(),
            group_fire: Vec::new(),
            groups_stopped: HashSet::new(),
            master_stop_fired: false,
            master_stopped: false,
            master_destroy_at: None,
            master_timed_out: false,
            remove_once_started: false,
            pending: Vec::new(),
            movers: Vec::new(),
            transformers: Vec::new(),
            arcs: Vec::new(),
            faders: Vec::new(),
            owned: Vec::new(),
            debris_picks: HashMap::new(),
        })
        .id();
    Some(id)
}

/// Steps all active [`FxInstance`] node graphs (events, dummies, movers,
/// attachers, transformers, arcs, faders, models, projectors, emitters, lights,
/// and lightning).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn step_fx_instances(
    mut commands: Commands,
    time: Res<Time>,
    (install, lighting_tune, walk, game): (
        Option<Res<SharedInstall>>,
        Option<Res<viewer::tune::Tuned<viewer::tune::Lighting>>>,
        Option<Res<Walk>>,
        Option<Res<Game>>,
    ),
    (mut cache, mut budget, mut oracle, _blaster_sys): (
        ResMut<FxTextureCache>,
        ResMut<crate::fx_budget::FxRelevanceBudget>,
        ResMut<crate::projectile_oracle::ProjectileOracle>,
        ResMut<crate::blaster::BlasterBatchSystem>,
    ),
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    (mut soft_materials, mut decal_materials, mut distortion_materials): (
        ResMut<Assets<SoftParticleMaterial>>,
        ResMut<Assets<ProjectorDecalMaterial>>,
        ResMut<Assets<crate::distortion::DistortionMaterial>>,
    ),
    mut sound_queue: ResMut<FxSoundQueue>,
    mut images: ResMut<Assets<Image>>,
    cameras: Query<
        (
            &GlobalTransform,
            Option<&Projection>,
            Has<viewer::MainCamera>,
        ),
        With<Camera3d>,
    >,
    bodies: Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: Query<&GlobalTransform>,
    children: Query<&Children>,
    mut node_transforms: Query<&mut Transform, With<FxNode>>,
    mut instances: Query<(Entity, &mut FxInstance, Has<FxStopNow>)>,
) {
    let dt = time.delta_secs();
    let (cam_pos, cam_fov) =
        super::view_camera(cameras.iter().map(|(xf, proj, main)| ((xf, proj), main)))
            .map(|(xf, proj)| {
                let fov = match proj {
                    Some(Projection::Perspective(p)) => p.fov,
                    _ => std::f32::consts::FRAC_PI_3,
                };
                (Some(xf.translation()), fov)
            })
            .unwrap_or((None, std::f32::consts::FRAC_PI_3));
    let active_fx_count = instances.iter().len();
    if let Some(g) = game.as_ref()
        && g.is_changed()
    {
        budget.set_tier(g.menu.gameplay.fx_quality.min(4));
        budget.set_fx_limit(g.menu.gameplay.fx_limit);
    }
    if let Some(lt) = lighting_tune.as_ref()
        && lt.is_changed()
    {
        budget.set_tier(lt.fx_relevance_tier.round().clamp(0.0, 4.0) as usize);
        budget.set_fx_limit(lt.fx_limit.round() as i32);
    }
    budget.update(active_fx_count, dt, cam_pos.unwrap_or(Vec3::ZERO), cam_fov);
    // Step the transaction-keyed projectile oracle against live body positions.
    oracle.step(dt, |eid| {
        bodies
            .iter()
            .find(|(_, b, _, _)| b.0 == eid)
            .map(|(_, _, _, xf)| xf.translation() + Vec3::Y * 1.1)
    });
    let oracle_events = oracle.drain_events();
    if !oracle_events.is_empty() {
        for ev in &oracle_events {
            for (_, mut inst, _) in &mut instances {
                if inst.owner_caster == ev.caster && inst.ability == ev.ability {
                    match ev.kind {
                        crate::projectile_oracle::ProjectileTriggerKind::Collide => {
                            inst.events
                                .push(FxEvent::TargetComplete(ev.projectile_name.clone()));
                        }
                        crate::projectile_oracle::ProjectileTriggerKind::Timeout => {
                            inst.events
                                .push(FxEvent::TimedOut(ev.projectile_name.clone()));
                        }
                        crate::projectile_oracle::ProjectileTriggerKind::Near => {
                            inst.events
                                .push(FxEvent::ProjectileNear(ev.projectile_name.clone()));
                        }
                    }
                }
            }
        }
    }
    let quad = cache.quad_mesh(&mut meshes);
    let volume = cache.volume_mesh(&mut meshes);

    for (inst_entity, mut inst, stop_now) in &mut instances {
        let prev_age = inst.age;
        // Nodes spawned last frame have their `GlobalTransform` now.
        inst.spawn_world.clear();
        if let Some(order) = inst.launch.take() {
            super::place::launch_carrier(&mut commands, &mut inst, order, &bodies, &places, &mut oracle);
        }
        inst.age += dt;
        // `stop_world_fx` stops the effect's master group, as the client's
        // root stop does. The stop event starts the effect's stop nodes, and
        // the effect is destroyed 5 seconds later unless its timeout is
        // still pending.
        // An effect with no master group, such as a sound dummy built
        // without an effect file, has nothing to stop and is removed at once.
        if stop_now {
            commands.entity(inst_entity).remove::<FxStopNow>();
            let master = inst.spec.master_name.clone();
            if master.is_empty() {
                inst.max_age = inst.age;
            } else {
                let at = inst.age;
                inst.pending.push(PendingAction {
                    fire_at: at,
                    kind: ActionKind::StopGroup(master),
                });
            }
        }
        // Fire mid-ability `epp` weapon draw/stow/toggle events at their scheduled delay.
        for &(wkind, delay) in &inst.spec.weapon_events {
            if prev_age <= delay
                && inst.age > delay
                && let Some((caster_ent, _, _, _)) =
                    bodies.iter().find(|(_, b, _, _)| b.0 == inst.caster)
            {
                commands.queue(move |world: &mut World| {
                    use fmt_swtor::gom::epp::{
                        DRAW_WEAPON, POP_WEAPON_IN, POP_WEAPON_OUT, STOW_WEAPON, TURN_WEAPON_OFF,
                        TURN_WEAPON_ON,
                    };
                    let draw = matches!(wkind, DRAW_WEAPON | TURN_WEAPON_ON | POP_WEAPON_OUT);
                    let stow = matches!(wkind, STOW_WEAPON | TURN_WEAPON_OFF | POP_WEAPON_IN);
                    if let Some(mut sb) = world.get_mut::<SkinnedBody>(caster_ent) {
                        if draw {
                            sb.weapon_drawn = true;
                            sb.stowed = false;
                        } else if stow {
                            sb.weapon_drawn = false;
                            sb.stowed = true;
                        }
                    }
                });
            }
        }
        // Fire mid-ability combat grunt / bark voice cues into `FxSoundQueue`.
        for (vc_evt, delay, actor_id, always_play) in &inst.spec.voice_cues {
            if prev_age <= *delay && inst.age > *delay {
                let src_id = if *actor_id == 4 {
                    inst.target.unwrap_or(inst.caster)
                } else {
                    inst.caster
                };
                let src_pos = bodies
                    .iter()
                    .find(|(_, b, _, _)| b.0 == src_id)
                    .map(|(_, _, _, xf)| xf.translation());
                sound_queue.0.push(AttenuatedSoundEvent {
                    start_event: vc_evt.clone(),
                    stop_event: String::new(),
                    gain: 0.9,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    is_3d: !*always_play,
                    world_pos: src_pos,
                    source_entity: Some(src_id),
                    min_distance: 8.0,
                    max_distance: 45.0,
                    cutoff_distance: 55.0,
                    volume_outside_cones: 1.0,
                    delay: 0.0,
                    always_play: *always_play,
                });
            }
        }
        if !inst.implicit_applied && !inst.spec.implicit_bindings.is_empty() {
            inst.implicit_applied = true;
            let live_dist = {
                let c_pos = bodies
                    .iter()
                    .find(|(_, b, _, _)| b.0 == inst.caster)
                    .map(|(_, _, _, xf)| xf.translation());
                let t_pos = inst.target.and_then(|tid| {
                    bodies
                        .iter()
                        .find(|(_, b, _, _)| b.0 == tid)
                        .map(|(_, _, _, xf)| xf.translation())
                });
                match (c_pos, t_pos) {
                    (Some(a), Some(b)) => Some(a.distance(b)),
                    _ => None,
                }
            };
            let live_travel = inst
                .spec
                .dynamic_travel_speed
                .filter(|&spd| spd > 0.01)
                .and_then(|spd| live_dist.map(|d| d / spd))
                .or(inst.spec.fallback_travel_time);
            let live_range_he = live_dist.map(|d| d / 10.0);
            let live_color = bodies
                .iter()
                .find(|(_, b, _, _)| b.0 == inst.owner_caster)
                .and_then(|(_, _, skinned, _)| skinned.and_then(|s| s.weapon_color.as_deref()));
            let bindings = inst.spec.implicit_bindings.clone();
            Arc::make_mut(&mut inst.spec).apply_implicit_bindings(
                &bindings,
                live_travel,
                live_range_he,
                live_color,
            );
        }
        let was_started = inst.started;
        if !inst.started {
            if inst.age < inst.start_delay {
                continue;
            }
            inst.started = true;
            inst.events.push(FxEvent::FxStart);
            if !inst.spec.master_name.is_empty() {
                let master = inst.spec.master_name.clone();
                inst.events.push(FxEvent::Started(master));
            }
        }
        if !inst.lost_target_fired
            && let Some(tid) = inst.target
            && let Some(g) = game.as_deref()
            && !g.world.unit(tid).is_some_and(|u| u.alive())
        {
            inst.lost_target_fired = true;
            let master = inst.spec.master_name.clone();
            inst.events.push(FxEvent::LostTarget(master));
        }
        // The client's master rules. When the authored master timeout passes,
        // the effect raises its timeout event and is destroyed at once. A
        // stopped master without a pending timeout is destroyed 5 seconds
        // after it stopped.
        let mut destroy_now = false;
        if inst.started
            && !inst.master_timed_out
            && inst.spec.master_timeout_authored > 0.0
            && inst.spec.master_timeout == inst.spec.master_timeout_authored
            && inst.age >= inst.start_delay + inst.spec.master_timeout_authored
        {
            inst.master_timed_out = true;
            let master = inst.spec.master_name.clone();
            inst.events.push(FxEvent::TimedOut(master));
            destroy_now = true;
        }
        if inst.master_destroy_at.is_some_and(|at| inst.age >= at) {
            destroy_now = true;
        }
        // An effect nothing holds goes once its start events have had a
        // whole frame to run and no start action still waits on its delay.
        if inst.remove_once_started
            && was_started
            && prev_age > inst.start_delay
            && inst.pending.is_empty()
        {
            destroy_now = true;
        }
        if destroy_now || inst.age >= inst.max_age {
            super::appearance::remove_instance(
                &mut commands,
                inst_entity,
                &mut inst,
                &mut sound_queue,
            );
            continue;
        }

        // The master's fire-rate timer. It runs only for a `ONESHOT` or
        // `TICKER` master with a fire rate above 0, from the master's start
        // until it stops. A `ONESHOT` master stops itself when the timer
        // fires. A `TICKER` master raises a tick each time it fires. The
        // client ignores `_fxControlScript`, so it plays no part.
        let master = inst.spec.master_name.clone();
        let rate = inst.spec.master_fire_rate;
        let armed = rate > 0.0
            && matches!(
                inst.spec.master_timer_type,
                FxTimerType::OneShot | FxTimerType::Ticker
            )
            && inst.started
            && !inst.master_stopped
            && !inst.oneshot_fired;
        if armed {
            if inst.master_next_fire.is_nan() {
                inst.master_next_fire = inst.start_delay + rate;
            }
            if inst.age >= inst.master_next_fire {
                inst.master_next_fire = next_fire(inst.master_next_fire, inst.age, rate);
                if inst.spec.master_timer_type == FxTimerType::OneShot {
                    inst.oneshot_fired = true;
                    let at = inst.age;
                    inst.pending.push(PendingAction {
                        fire_at: at,
                        kind: ActionKind::StopGroup(master.clone()),
                    });
                } else {
                    inst.tick_count = inst.tick_count.saturating_add(1);
                    let tc = inst.tick_count;
                    inst.events.push(FxEvent::Tick(master.clone(), tc));
                }
            }
        }

        // Group fire-rate timers. A `ONESHOT` group stops itself when its
        // timer fires; a `TICKER` group raises a tick each time, at most once
        // a frame.
        let now_age = inst.age;
        let mut fired_groups = Vec::new();
        for (name, next, rate, kind, count) in inst.group_fire.iter_mut() {
            if now_age >= *next {
                match kind {
                    FxTimerType::Ticker => {
                        *count = count.saturating_add(1);
                        *next = next_fire(*next, now_age, *rate);
                        fired_groups.push((name.clone(), Some(*count)));
                    }
                    _ => fired_groups.push((name.clone(), None)),
                }
            }
        }
        for (name, tick) in fired_groups {
            match tick {
                Some(n) => inst.events.push(FxEvent::Tick(name, n)),
                None => {
                    inst.group_fire.retain(|g| !g.0.eq_ignore_ascii_case(&name));
                    inst.pending.push(PendingAction {
                        fire_at: now_age,
                        kind: ActionKind::StopGroup(name),
                    });
                }
            }
        }

        // Check group timeouts.
        let now = inst.age;
        let mut timed_out = Vec::new();
        inst.group_timeouts.retain(|(gname, end_t)| {
            if now >= *end_t {
                timed_out.push(gname.clone());
                false
            } else {
                true
            }
        });
        // The client: a group's timeout only raises its timeout event. It
        // does not stop the group.
        for g in timed_out {
            inst.events.push(FxEvent::TimedOut(g));
        }

        // Move the projectile carrier along its flight, with its +X along
        // the flight, as the client's projectile object.
        if let (Some(c), Some((tx, dest))) = (inst.carrier, inst.carrier_flight) {
            if let Some(d) = dest.and_then(|d| places.get(d).ok()) {
                oracle.set_destination(tx, d.translation());
            }
            if let Some((pos, to)) = oracle.flight(tx)
                && let Ok(mut tf) = node_transforms.get_mut(c)
            {
                let v = to - pos;
                tf.translation = pos;
                if v.length_squared() > 1e-8 {
                    tf.rotation = super::place::projectile_rotation(v);
                }
            }
        }

        // Step the movers: turn toward the destination and fly a free
        // node there (see `place::step_mover`).
        let mut arrived = Vec::new();
        let mut movers = std::mem::take(&mut inst.movers);
        movers.retain_mut(|m| {
            let Ok(pos) = places.get(m.node).map(GlobalTransform::translation) else {
                return false;
            };
            let dest_world = m.dest.and_then(|e| places.get(e).ok().copied());
            if let Ok(mut tf) = node_transforms.get_mut(m.node)
                && super::place::step_mover(m, &mut tf, pos, dest_world, dt)
            {
                arrived.push(m.name.clone());
            }
            true
        });
        inst.movers = movers;
        // An arrival raises the target-complete event (inferred: the client
        // reads `_fxTolerance` into the mover, but its arrival event was not
        // traced).
        for name in arrived {
            if !name.is_empty() {
                inst.events.push(FxEvent::TargetComplete(name));
            }
        }

        // Advance active `_fxTransformerList` animations on live node entities.
        let mut tr_ended: Vec<String> = Vec::new();
        let mut tr_events: Vec<FxEvent> = Vec::new();
        inst.transformers.retain_mut(|at| {
            let Ok(mut tf) = node_transforms.get_mut(at.entity) else {
                return false;
            };
            if !at.initialized {
                at.base_pos = tf.translation;
                at.base_rot = tf.rotation;
                at.base_scale = tf.scale;
                at.initialized = true;
            }
            at.age += dt;
            let res = crate::fx_eval::eval_transformer_step(
                at.age,
                at.last_cycle,
                at.tr.duration,
                at.tr.repeat_count,
                at.tr.reverse,
                at.tr.forward_curve,
                at.tr.reverse_curve,
                at.tr.pos_curves,
                at.tr.rev_pos_curves,
                at.tr.rot_curves,
                at.tr.rev_rot_curves,
                at.tr.scale_curves,
                at.tr.rev_scale_curves,
                at.base_pos,
                at.base_rot,
                at.base_scale,
                at.tr.ignore_position,
                at.tr.use_offset_position,
                at.tr.start_position,
                at.tr.target_position,
                at.tr.offset_position,
                at.tr.ignore_rotation,
                at.tr.use_offset_rotation,
                at.tr.start_rotation,
                at.tr.target_rotation,
                at.tr.offset_rotation,
                at.tr.ignore_scale,
                at.tr.use_offset_scale,
                at.tr.start_scale,
                at.tr.target_scale,
                at.tr.offset_scale,
            );
            if res.repeated {
                at.last_cycle = res.cycle_idx;
                if !at.tr.name.is_empty() {
                    tr_events.push(FxEvent::TransformRepeat(at.tr.name.clone()));
                    if res.reversed {
                        tr_events.push(FxEvent::TransformReverse(at.tr.name.clone()));
                    }
                }
            }
            if let Some(p) = res.pos {
                tf.translation = p;
            }
            if let Some(r) = res.rot {
                tf.rotation = r;
            }
            if let Some(s) = res.scale {
                tf.scale = s;
            }
            if res.finished && !at.tr.name.is_empty() {
                tr_ended.push(at.tr.name.clone());
            }
            !res.finished
        });
        inst.events.extend(tr_events);
        for name in tr_ended {
            inst.events.push(FxEvent::TransformStop(name.clone()));
            inst.events.push(FxEvent::TimedOut(name.clone()));
            inst.events.push(FxEvent::Stopped(name));
        }

        // Advance active `_fxTransformArcList` parabolic trajectories.
        let mut arcs_ended: Vec<(String, String)> = Vec::new();
        let mut arc_apex_events: Vec<String> = Vec::new();
        inst.arcs.retain_mut(|aa| {
            let Ok(mut tf) = node_transforms.get_mut(aa.entity) else {
                return false;
            };
            if !aa.initialized {
                aa.start_pos = tf.translation;
                aa.initialized = true;
            }
            aa.age += dt;
            let u = (aa.age / aa.arc.duration.max(0.01)).clamp(0.0, 1.0);
            if !aa.apex_fired && u >= 0.5 {
                aa.apex_fired = true;
                if !aa.arc.name.is_empty() {
                    arc_apex_events.push(aa.arc.name.clone());
                }
                if !aa.arc.asset_name.is_empty()
                    && !aa.arc.asset_name.eq_ignore_ascii_case(&aa.arc.name)
                {
                    arc_apex_events.push(aa.arc.asset_name.clone());
                }
            }
            let (arc_pos, tangent) =
                crate::fx_eval::eval_transform_arc(aa.start_pos, aa.end_pos, aa.arc.arc_size, u);
            tf.translation = arc_pos;
            if aa.arc.rotate_with_arc {
                let dir = tangent.normalize_or_zero();
                if dir.length_squared() > 1e-4 {
                    tf.look_to(-dir, Vec3::Y);
                }
            }
            if u >= 1.0 {
                arcs_ended.push((aa.arc.name.clone(), aa.arc.asset_name.clone()));
                false
            } else {
                true
            }
        });
        for name in arc_apex_events {
            inst.events.push(FxEvent::TransformArcApex(name));
        }
        for (arc_name, asset_name) in arcs_ended {
            if !asset_name.is_empty() {
                inst.events.push(FxEvent::TargetComplete(asset_name));
            }
            if !arc_name.is_empty() {
                inst.events.push(FxEvent::TransformStop(arc_name.clone()));
                inst.events.push(FxEvent::Stopped(arc_name));
            }
        }

        // Advance active `_fxModelFaderList` alpha fades.
        let mut fader_events: Vec<FxEvent> = Vec::new();
        inst.faders.retain_mut(|af| {
            af.age += dt;
            let res = crate::fx_eval::eval_model_fader_step(
                af.age,
                af.last_cycle,
                af.fader.duration,
                af.fader.repeat_count,
                af.fader.reverse,
                af.fader.curve,
                af.fader.reverse_curve,
                af.fader.start,
                af.fader.target,
            );
            if res.repeated {
                af.last_cycle = res.cycle_idx;
                if !af.fader.name.is_empty() {
                    fader_events.push(FxEvent::ModelFaderRepeat(af.fader.name.clone()));
                    if res.reversed {
                        fader_events.push(FxEvent::ModelFaderReverse(af.fader.name.clone()));
                    }
                }
            }
            if let Some(mut mat) = materials.get_mut(&af.material) {
                mat.base_color.set_alpha(res.alpha);
            }
            !res.finished
        });
        inst.events.extend(fader_events);

        // Drain events and schedule matching actions (bounded passes to handle chained starts).
        for _pass in 0..8 {
            let events: Vec<FxEvent> = std::mem::take(&mut inst.events);
            if events.is_empty() && inst.pending.iter().all(|p| p.fire_at > now) {
                break;
            }
            let spec = inst.spec.clone();
            let master_name = spec.master_name.as_str();
            let inst_ref = &mut *inst;
            let group_names = &inst_ref.group_names;
            for ev in &events {
                if matches!(ev, FxEvent::TargetComplete(_) | FxEvent::ProjectileNear(_)) {
                    inst_ref.saw_arrival = true;
                }
                if let Some(t) = spec.master_when_to_stop
                    && !inst_ref.master_stop_fired
                    && !master_name.is_empty()
                    && trigger_matches(
                        t,
                        &spec.master_stop_fx_name,
                        "",
                        ev,
                        master_name,
                        group_names,
                        spec.master_stop_tick,
                    )
                {
                    inst_ref.master_stop_fired = true;
                    inst_ref.pending.push(PendingAction {
                        fire_at: now + spec.master_stop_delay,
                        kind: ActionKind::StopGroup(spec.master_name.clone()),
                    });
                }
                for (i, g) in spec.groups.iter().enumerate() {
                    let key = (FIRED_GRP, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            g.when_to_start,
                            &g.start_fx_name,
                            &g.owner_name,
                            ev,
                            master_name,
                            group_names,
                            g.start_tick,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + g.start_delay,
                            kind: ActionKind::StartGroup(i),
                        });
                    }
                    let stop_key = (FIRED_STOP_GRP, i as u16);
                    if g.when_to_stop != FxTrigger::Never
                        && !inst_ref.fired.contains(&stop_key)
                        && trigger_matches(
                            g.when_to_stop,
                            &g.stop_fx_name,
                            &g.owner_name,
                            ev,
                            master_name,
                            group_names,
                            g.stop_tick,
                        )
                    {
                        inst_ref.fired.insert(stop_key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + g.stop_delay,
                            kind: ActionKind::StopGroup(g.name.clone()),
                        });
                    }
                }
                for (i, d) in spec.dummies.iter().enumerate() {
                    let key = (FIRED_DUM, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            d.when_to_start,
                            &d.start_fx_name,
                            &d.owner_name,
                            ev,
                            master_name,
                            group_names,
                            d.start_tick,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + d.start_delay,
                            kind: ActionKind::StartDummy(i),
                        });
                    }
                    if d.when_to_stop != FxTrigger::Never
                        && trigger_matches(
                            d.when_to_stop,
                            &d.stop_fx_name,
                            &d.owner_name,
                            ev,
                            master_name,
                            group_names,
                            d.stop_tick,
                        )
                    {
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + d.stop_delay,
                            kind: ActionKind::StopNode(d.name.clone()),
                        });
                    }
                }
                for (i, m) in spec.models.iter().enumerate() {
                    if !inst_ref.debris_picks.is_empty() {
                        let pick_key = (
                            m.owner_name.to_ascii_lowercase(),
                            m.attach_to_node
                                .as_deref()
                                .unwrap_or("")
                                .to_ascii_lowercase(),
                        );
                        if let Some(&chosen) = inst_ref.debris_picks.get(&pick_key)
                            && chosen != i
                        {
                            continue;
                        }
                    }
                    let key = (FIRED_MOD, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            m.when_to_start,
                            &m.start_fx_name,
                            &m.owner_name,
                            ev,
                            master_name,
                            group_names,
                            m.start_tick,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + m.start_delay,
                            kind: ActionKind::StartModel(i),
                        });
                    }
                    if m.when_to_stop != FxTrigger::Never
                        && trigger_matches(
                            m.when_to_stop,
                            &m.stop_fx_name,
                            &m.owner_name,
                            ev,
                            master_name,
                            group_names,
                            m.stop_tick,
                        )
                    {
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + m.stop_delay,
                            kind: ActionKind::StopNode(m.name.clone()),
                        });
                    }
                }
                for (i, e) in spec.emitters.iter().enumerate() {
                    let key = (FIRED_EMT, i as u16);
                    let repeatable = e.when_to_start == FxTrigger::OnFxTick && e.start_tick == 0;
                    if (repeatable || !inst_ref.fired.contains(&key))
                        && trigger_matches(
                            e.when_to_start,
                            &e.start_fx_name,
                            &e.owner_name,
                            ev,
                            master_name,
                            group_names,
                            e.start_tick,
                        )
                    {
                        if !repeatable {
                            inst_ref.fired.insert(key);
                        }
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + e.start_delay,
                            kind: ActionKind::StartEmitter(i),
                        });
                    }
                    if e.when_to_stop != FxTrigger::Never
                        && !e.name.is_empty()
                        && trigger_matches(
                            e.when_to_stop,
                            &e.stop_fx_name,
                            &e.owner_name,
                            ev,
                            master_name,
                            group_names,
                            e.stop_tick,
                        )
                    {
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + e.stop_delay,
                            kind: ActionKind::StopNode(e.name.clone()),
                        });
                    }
                }
                for (i, p) in spec.projectors.iter().enumerate() {
                    let key = (FIRED_PRJ, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            p.when_to_start,
                            &p.start_fx_name,
                            &p.owner_name,
                            ev,
                            master_name,
                            group_names,
                            p.start_tick,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + p.start_delay,
                            kind: ActionKind::StartProjector(i),
                        });
                    }
                    if p.when_to_stop != FxTrigger::Never
                        && !p.name.is_empty()
                        && trigger_matches(
                            p.when_to_stop,
                            &p.stop_fx_name,
                            &p.owner_name,
                            ev,
                            master_name,
                            group_names,
                            p.stop_tick,
                        )
                    {
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + p.stop_delay,
                            kind: ActionKind::StopNode(p.name.clone()),
                        });
                    }
                }
                for (i, l) in spec.lights.iter().enumerate() {
                    let key = (FIRED_LGT, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            l.when_to_start,
                            &l.start_fx_name,
                            &l.owner_name,
                            ev,
                            master_name,
                            group_names,
                            l.start_tick,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + l.start_delay,
                            kind: ActionKind::StartLight(i),
                        });
                    }
                    if l.when_to_stop != FxTrigger::Never
                        && !l.name.is_empty()
                        && trigger_matches(
                            l.when_to_stop,
                            &l.stop_fx_name,
                            &l.owner_name,
                            ev,
                            master_name,
                            group_names,
                            l.stop_tick,
                        )
                    {
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + l.stop_delay,
                            kind: ActionKind::StopNode(l.name.clone()),
                        });
                    }
                }
                for (i, z) in spec.lightning.iter().enumerate() {
                    let key = (FIRED_ZAP, i as u16);
                    let repeatable = z.when_to_start == FxTrigger::OnFxTick && z.start_tick == 0;
                    if (repeatable || !inst_ref.fired.contains(&key))
                        && trigger_matches(
                            z.when_to_start,
                            &z.start_fx_name,
                            &z.owner_name,
                            ev,
                            master_name,
                            group_names,
                            z.start_tick,
                        )
                    {
                        if !repeatable {
                            inst_ref.fired.insert(key);
                        }
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + z.start_delay,
                            kind: ActionKind::StartLightning(i),
                        });
                    }
                    if z.when_to_stop != FxTrigger::Never
                        && !z.name.is_empty()
                        && trigger_matches(
                            z.when_to_stop,
                            &z.stop_fx_name,
                            &z.owner_name,
                            ev,
                            master_name,
                            group_names,
                            z.stop_tick,
                        )
                    {
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + z.stop_delay,
                            kind: ActionKind::StopNode(z.name.clone()),
                        });
                    }
                }
                for (i, t) in spec.transformers.iter().enumerate() {
                    let key = (FIRED_TR, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            t.when_to_start,
                            &t.start_fx_name,
                            &t.owner_name,
                            ev,
                            master_name,
                            group_names,
                            0,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + t.start_delay_total(),
                            kind: ActionKind::StartTransformer(i),
                        });
                    }
                }
                for (i, a) in spec.arcs.iter().enumerate() {
                    let key = (FIRED_ARC, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            a.when_to_start,
                            &a.start_fx_name,
                            &a.owner_name,
                            ev,
                            master_name,
                            group_names,
                            0,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + a.start_delay,
                            kind: ActionKind::StartArc(i),
                        });
                    }
                }
                for (i, att) in spec.attachers.iter().enumerate() {
                    let key = (FIRED_ATT, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            att.when_to_start,
                            &att.start_fx_name,
                            &att.owner_name,
                            ev,
                            master_name,
                            group_names,
                            0,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + att.start_delay,
                            kind: ActionKind::StartAttacher(i),
                        });
                    }
                }
                for (i, mf) in spec.model_faders.iter().enumerate() {
                    let key = (FIRED_MF, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            mf.when_to_start,
                            &mf.start_fx_name,
                            &mf.owner_name,
                            ev,
                            master_name,
                            group_names,
                            0,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + mf.start_delay,
                            kind: ActionKind::StartModelFader(i),
                        });
                    }
                }
                // A sound starts on its own trigger and delay. `_fxStartFxName`
                // names the node whose start or stop it waits on.
                for (i, s) in spec.sounds.iter().enumerate() {
                    let key = (FIRED_SND, i as u16);
                    if !inst_ref.fired.contains(&key)
                        && trigger_matches(
                            s.when_to_start,
                            &s.start_fx_name,
                            &s.owner_name,
                            ev,
                            master_name,
                            group_names,
                            0,
                        )
                    {
                        inst_ref.fired.insert(key);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + s.start_delay,
                            kind: ActionKind::StartSound(i),
                        });
                    }
                    // A sound ends on its own stop trigger, the same check the
                    // client makes for every node. The stop is not marked as
                    // fired: one that arrives before the sound has started does
                    // nothing, and a later match can still end it.
                    if s.when_to_stop != FxTrigger::Never
                        && trigger_matches(
                            s.when_to_stop,
                            &s.stop_fx_name,
                            &s.owner_name,
                            ev,
                            master_name,
                            group_names,
                            0,
                        )
                    {
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + s.stop_delay,
                            kind: ActionKind::StopSound(i),
                        });
                    }
                }
            }

            // Execute due pending actions in dependency order (groups -> dummies -> visuals -> modifiers).
            let mut due = Vec::new();
            inst.pending.retain(|p| {
                if p.fire_at <= now {
                    due.push(p.kind.clone());
                    false
                } else {
                    true
                }
            });
            due.sort_by_key(ActionKind::priority);

            for action in due {
                // A node whose `_fxStartIF` conditions fail does not start,
                // and the nodes waiting on its start event never hear it.
                if action
                    .gate(&spec)
                    .is_some_and(|g| !g.passes(&spec.condition_values))
                {
                    continue;
                }
                match action {
                    ActionKind::StartGroup(i) => {
                        let g = &spec.groups[i];
                        if !g.name.is_empty() {
                            inst.events.push(FxEvent::Started(g.name.clone()));
                            if g.time_out > 0.0 {
                                inst.group_timeouts.push((g.name.clone(), now + g.time_out));
                            }
                            // `ONESHOT` and `TICKER` groups arm their
                            // fire-rate timer. The client never arms a timer
                            // whose period is 0, so such a group neither
                            // ticks nor stops itself.
                            if g.fire_rate > 0.0
                                && matches!(g.timer_type, FxTimerType::OneShot | FxTimerType::Ticker)
                            {
                                inst.group_fire.retain(|f| !f.0.eq_ignore_ascii_case(&g.name));
                                inst.group_fire.push((
                                    g.name.clone(),
                                    now + g.fire_rate,
                                    g.fire_rate,
                                    g.timer_type,
                                    0,
                                ));
                            }
                        }
                    }
                    ActionKind::StartDummy(i) => {
                        // A dummy with a speed is an emitter with a mover: it
                        // flies, but it is not a projectile. Projectiles come
                        // from the script (see `script::launch_projectile`).
                        let d = &spec.dummies[i];
                        spawn_dummy_node(&mut commands, &mut inst, d, &bodies, &places);
                    }
                    ActionKind::StartModel(i) => {
                        let m = &spec.models[i];
                        let model_pos = super::place::rough_position(&inst, &m.place, &bodies, &places);
                        let est_radius = m.scale.iter().copied().fold(1.5f32, f32::max).max(1.5);
                        if budget.passes(model_pos, est_radius) {
                            spawn_model_node(
                                &mut commands,
                                &mut inst,
                                m,
                                install.as_deref(),
                                &mut cache,
                                &mut meshes,
                                &mut materials,
                                &mut distortion_materials,
                                &mut images,
                                &bodies,
                                &places,
                            );
                        }
                    }
                    ActionKind::StartEmitter(i) => {
                        let e = &spec.emitters[i];
                        let emitter_pos = super::place::rough_position(&inst, &e.place, &bodies, &places);
                        let est_radius = e.scale.iter().copied().fold(1.5f32, f32::max).max(1.5);
                        if budget.passes(emitter_pos, est_radius) {
                            spawn_emitter_node(
                                &mut commands,
                                &mut inst,
                                e,
                                install.as_deref(),
                                &mut cache,
                                &mut meshes,
                                &mut materials,
                                &mut soft_materials,
                                &mut images,
                                &bodies,
                                &places,
                            );
                        }
                        // An effect that runs until it is stopped (an NPC's
                        // mission marker, a scene's) keeps its emitters
                        // emitting at their own interval while it lives. The
                        // particle simulation does this itself: an emitter
                        // emits until its node is stopped.
                    }
                    ActionKind::StartProjector(i) => {
                        let p = &spec.projectors[i];
                        let proj_pos = super::place::rough_position(&inst, &p.place, &bodies, &places);
                        let est_radius = p.scale.iter().copied().fold(2.0f32, f32::max).max(2.0);
                        if budget.passes(proj_pos, est_radius) {
                            spawn_projector_node(
                                &mut commands,
                                &mut inst,
                                p,
                                &quad,
                                &volume,
                                install.as_deref(),
                                walk.as_deref(),
                                &mut cache,
                                &mut meshes,
                                &mut materials,
                                &mut decal_materials,
                                &mut images,
                                &bodies,
                                &places,
                                &children,
                            );
                        }
                    }
                    ActionKind::StartLight(i) => {
                        let l = &spec.lights[i];
                        let light_pos = super::place::rough_position(&inst, &l.place, &bodies, &places);
                        if budget.passes(light_pos, l.range.max(3.0)) {
                            spawn_light_node(&mut commands, &mut inst, l, &bodies, &places);
                        }
                    }
                    ActionKind::StartLightning(i) => {
                        let ln = &spec.lightning[i];
                        let ln_pos = bodies
                            .iter()
                            .find(|(_, b, _, _)| b.0 == inst.caster)
                            .map(|(_, _, _, xf)| xf.translation())
                            .or(inst.ground_pos)
                            .unwrap_or(Vec3::ZERO);
                        if budget.passes(ln_pos, 6.0) {
                            spawn_lightning_node(
                                &mut commands,
                                &mut inst,
                                ln,
                                install.as_deref(),
                                &mut cache,
                                &mut meshes,
                                &mut soft_materials,
                                &mut images,
                                &bodies,
                                &places,
                            );
                        }
                    }
                    ActionKind::StartTransformer(i) => {
                        let tr = spec.transformers[i].clone();
                        if let Some(&entity) = inst.nodes.get(&tr.asset_name.to_ascii_lowercase()) {
                            if !tr.name.is_empty() {
                                inst.events.push(FxEvent::Started(tr.name.clone()));
                                inst.events.push(FxEvent::TransformStart(tr.name.clone()));
                            }
                            inst.transformers.push(ActiveTransformer {
                                entity,
                                tr,
                                age: 0.0,
                                last_cycle: 0,
                                base_pos: Vec3::ZERO,
                                base_rot: Quat::IDENTITY,
                                base_scale: Vec3::ONE,
                                initialized: false,
                            });
                        }
                    }
                    ActionKind::StartArc(i) => {
                        let arc = spec.arcs[i].clone();
                        if let Some(&entity) = inst.nodes.get(&arc.asset_name.to_ascii_lowercase())
                        {
                            // The arc ends at its target node, or at the
                            // caster's or target's bone. An empty bone uses
                            // the character default, `Bip01`.
                            let r = match arc.target_loc_node.as_deref() {
                                Some(n) => NodeRef::parse(n),
                                None if arc.target_loc == AttachTarget::Caster => NodeRef::Caster,
                                None => NodeRef::Target,
                            };
                            let bones = swtor_world::fx::bone_list(&arc.target_loc_bone);
                            if let Some(w) = super::place::ref_world(&inst, &r, &bones, &bodies, &places) {
                                if !arc.name.is_empty() {
                                    inst.events.push(FxEvent::Started(arc.name.clone()));
                                    inst.events.push(FxEvent::TransformStart(arc.name.clone()));
                                }
                                inst.arcs.push(ActiveArc {
                                    entity,
                                    end_pos: w.translation() + Vec3::from_array(arc.target_offset),
                                    arc,
                                    age: 0.0,
                                    apex_fired: false,
                                    start_pos: Vec3::ZERO,
                                    initialized: false,
                                });
                            }
                        }
                    }
                    ActionKind::StartAttacher(i) => {
                        // An attacher re-parents a node: to nothing (it keeps
                        // its world place), or to the caster's or target's
                        // bone, or to another node. Without AttachRelative
                        // the node takes the attach position and rotation in
                        // the parent's space; with it, it keeps its world
                        // transform.
                        let att = &spec.attachers[i];
                        let child_key = att.attach_this.to_ascii_lowercase();
                        if let Some(&child_ent) = inst.nodes.get(&child_key) {
                            let child_world = super::place::world_of(&inst, child_ent, &places);
                            let r = NodeRef::parse(att.attach_to.trim());
                            let bones = swtor_world::fx::bone_list(&att.attach_bone);
                            let new_tf = if r == NodeRef::None {
                                commands.entity(child_ent).remove_parent_in_place();
                                None
                            } else if let Some(parent) =
                                super::place::ref_entity(&inst, &r, &bones, &bodies)
                            {
                                try_add_child(&mut commands, parent, child_ent);
                                let pw = super::place::world_of(&inst, parent, &places);
                                Some(if att.attach_relative {
                                    child_world.reparented_to(&pw)
                                } else {
                                    Transform::from_translation(Vec3::from_array(att.attach_position))
                                        .with_rotation(rot_deg_yxz(att.attach_rotation))
                                        .with_scale(child_world.compute_transform().scale)
                                })
                            } else {
                                None
                            };
                            if let Some(t) = new_tf {
                                for at in &mut inst.transformers {
                                    if at.entity == child_ent {
                                        at.base_pos = t.translation;
                                        at.base_rot = t.rotation;
                                        at.base_scale = t.scale;
                                    }
                                }
                                if let Ok(mut tf) = node_transforms.get_mut(child_ent) {
                                    *tf = t;
                                } else {
                                    commands.queue(move |world: &mut World| {
                                        if let Ok(mut e) = world.get_entity_mut(child_ent)
                                            && let Some(mut tf) = e.get_mut::<Transform>()
                                        {
                                            *tf = t;
                                        }
                                    });
                                }
                            }
                        }
                    }
                    ActionKind::StartModelFader(i) => {
                        let mf = spec.model_faders[i].clone();
                        if let Some(mat) = inst
                            .node_materials
                            .get(&mf.asset_name.to_ascii_lowercase())
                            .cloned()
                        {
                            inst.faders.push(ActiveFader {
                                material: mat,
                                fader: mf,
                                age: 0.0,
                                last_cycle: 0,
                            });
                        }
                    }
                    ActionKind::StartSound(i) => {
                        let snd = &spec.sounds[i];
                        // A sound node is placed like any other node; the
                        // sound plays from it.
                        let placed = super::place::spawn_placed(
                            &mut commands,
                            &mut inst,
                            &snd.name,
                            &snd.place,
                            (),
                            &bodies,
                            &places,
                        );
                        let src_xf = Some(placed.world);
                        let src_pos = Some(placed.world.translation());
                        // The body the sound belongs to, for the mixer.
                        let src_id = match snd.place.attach {
                            NodeRef::Target => inst.target.unwrap_or(inst.caster),
                            _ => inst.caster,
                        };
                        let mut gain = snd.volume.clamp(0.0, 2.0);
                        if snd.is_3d
                            && !snd.listener.eq_ignore_ascii_case("CAMERA")
                            && let (Some(cp), Some(sp)) = (cam_pos, src_pos)
                        {
                            let dist = cp.distance(sp);
                            let cut = if snd.cutoff_distance > 0.1 {
                                snd.cutoff_distance
                            } else if snd.max_distance > 0.1 {
                                snd.max_distance
                            } else {
                                60.0
                            };
                            if dist >= cut {
                                gain = 0.0;
                            } else if dist > snd.min_distance {
                                let span = (cut - snd.min_distance).max(1.0);
                                gain *= (1.0 - (dist - snd.min_distance) / span).clamp(0.0, 1.0);
                            }
                            // Apply `_fxVolumeOutsideCones` when the listener lies behind
                            // the emitter's forward cone.
                            if snd.volume_outside_cones < 0.999
                                && let Some(xf) = src_xf
                            {
                                let to_cam = (cp - sp).normalize_or_zero();
                                let fwd = xf.forward().as_vec3().normalize_or_zero();
                                let cone_t = ((fwd.dot(to_cam) + 0.25) / 0.75).clamp(0.0, 1.0);
                                gain *= snd.volume_outside_cones
                                    + (1.0 - snd.volume_outside_cones) * cone_t;
                            }
                        }
                        if gain > 0.01 {
                            let size_mult =
                                match snd.sound_size.trim().to_ascii_uppercase().as_str() {
                                    "TINY" => 0.65,
                                    "SMALL" => 0.85,
                                    "LARGE" => 1.15,
                                    "EXTRALARGE" | "MASSIVE" => 1.35,
                                    _ => 1.0,
                                };
                            sound_queue.0.push(AttenuatedSoundEvent {
                                start_event: snd.audio_start_event.clone(),
                                stop_event: snd.audio_stop_event.clone(),
                                gain: (gain * size_mult).clamp(0.0, 2.0),
                                fade_in: snd.fade_in_length,
                                fade_out: snd.fade_out_length,
                                is_3d: snd.is_3d && !snd.listener.eq_ignore_ascii_case("CAMERA"),
                                world_pos: src_pos,
                                source_entity: Some(src_id),
                                min_distance: snd.min_distance,
                                max_distance: snd.max_distance,
                                cutoff_distance: snd.cutoff_distance,
                                volume_outside_cones: snd.volume_outside_cones,
                                // The start delay was already spent in `pending`.
                                delay: 0.0,
                                always_play: false,
                            });
                            inst.sounds_started.insert(i as u16);
                        }
                        if sound_queue.0.len() > 64 {
                            let drain_n = sound_queue.0.len() - 64;
                            sound_queue.0.drain(0..drain_n);
                        }
                    }
                    ActionKind::StopSound(i) => {
                        // Only a sound this instance started is stopped, and
                        // only once. One with no stop event plays to its end.
                        if inst.sounds_started.remove(&(i as u16))
                            && let Some(snd) = spec.sounds.get(i)
                            && !snd.audio_stop_event.is_empty()
                        {
                            sound_queue.0.push(AttenuatedSoundEvent::stop_only(
                                snd.audio_stop_event.clone(),
                                snd.fade_out_length,
                            ));
                        }
                    }
                    ActionKind::StopGroup(name) => {
                        // A group stops once. Stopping cancels its fire-rate
                        // timer, but not its timeout, and does not stop its
                        // children.
                        if !name.is_empty() && inst.groups_stopped.insert(name.to_ascii_lowercase()) {
                            inst.group_fire.retain(|f| !f.0.eq_ignore_ascii_case(&name));
                            if name.eq_ignore_ascii_case(&inst.spec.master_name) && !inst.master_stopped {
                                inst.master_stopped = true;
                                let timeout_pending = inst.spec.master_timeout_authored > 0.0
                                    && inst.spec.master_timeout == inst.spec.master_timeout_authored
                                    && !inst.master_timed_out;
                                if !timeout_pending {
                                    inst.master_destroy_at = Some(now + 5.0);
                                }
                            }
                            inst.events.push(FxEvent::Stopped(name));
                        }
                    }
                    ActionKind::StopNode(name) => {
                        let key = name.to_ascii_lowercase();
                        let hide_on_stop = inst
                            .spec
                            .emitters
                            .iter()
                            .find(|e| e.name.eq_ignore_ascii_case(&name))
                            .map(|e| e.hide_on_stop)
                            .unwrap_or(true);
                        let emitter = inst.node_emitters.remove(&key);
                        if let Some(ent) = inst.nodes.remove(&key) {
                            if hide_on_stop {
                                commands.entity(ent).try_despawn();
                                if let Some(ce) = emitter {
                                    commands.entity(ce).try_despawn();
                                }
                            } else if let Some(ce_ent) = emitter {
                                // A `NORMAL` emitter stop pauses spawning. Live
                                // particles finish their lifespan, and the node
                                // stays where it is.
                                commands.queue(move |world: &mut World| {
                                    if let Ok(mut e) = world.get_entity_mut(ce_ent) {
                                        if let Some(mut ps) =
                                            e.get_mut::<super::particle_sim::FxParticleSystem>()
                                        {
                                            ps.stopped = true;
                                        } else {
                                            // An emitter that makes no
                                            // particles is a bare node.
                                            e.despawn();
                                        }
                                    }
                                });
                            } else {
                                commands.entity(ent).try_despawn();
                            }
                            // A stopped emitter is paused, and a paused
                            // particle system's mover does not run.
                            inst.movers.retain(|m| m.node != ent);
                            inst.node_materials.remove(&key);
                            inst.events.push(FxEvent::Stopped(name));
                        }
                    }
                }
            }
        }
    }
}

/// Starts an effect at a place in the world, on no unit: a cutscene's
/// `Play VFX` on an actor the sim does not hold. Answers its entity, so the
/// scene's `Stop Character VFX` can end it.
///
/// An effect whose master group has no timeout runs until it is stopped
/// ([`stop_world_fx`]): the holocom's loop and a ship's engine wash play
/// for as long as the scene keeps them. One with a timeout is destroyed
/// when the timeout passes.
pub fn spawn_world_fx(commands: &mut Commands, fx: ResolvedFx, at: Vec3) -> Entity {
    let run_time = f32::INFINITY;
    spawn_fx_instance(
        commands,
        Arc::new(fx),
        EntityId(u32::MAX),
        None,
        AbilityId(0),
        at,
        run_time,
    )
}

/// The id an effect finds a body by: every [`Body`]'s sim id
/// ([`mirror_body_ids`]), and one a cutscene gives an actor the sim does not
/// hold, so its effects can sit on its bones and follow it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxId(pub EntityId);

/// Keeps each body's [`FxId`] the same as its [`Body`], as a body is dressed
/// or the player's moves to another model.
pub fn mirror_body_ids(
    mut commands: Commands,
    changed: Query<(Entity, &Body), Changed<Body>>,
    mut removed: RemovedComponents<Body>,
) {
    for entity in removed.read() {
        if let Ok(mut e) = commands.get_entity(entity) {
            e.remove::<FxId>();
        }
    }
    for (entity, body) in &changed {
        commands.entity(entity).insert(FxId(body.0));
    }
}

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

/// Starts an effect on an actor, as a cutscene's `Play VFX` does: its
/// nodes sit on the actor's bones and move with it. Runs as long as
/// [`spawn_world_fx`] says.
pub fn spawn_actor_fx(commands: &mut Commands, fx: ResolvedFx, actor: EntityId) -> Entity {
    spawn_on_actor(commands, fx, actor, None)
}

/// Starts an effect on an actor aimed at `target` (another [`FxId`]): what
/// the effect places on its target, such as the end of a lightning arc,
/// lands there. A character creator's style preview casts at a point in
/// front of the character this way.
pub fn spawn_actor_fx_at(
    commands: &mut Commands,
    fx: ResolvedFx,
    actor: EntityId,
    target: EntityId,
) -> Entity {
    spawn_on_actor(commands, fx, actor, Some(target))
}

fn spawn_on_actor(
    commands: &mut Commands,
    fx: ResolvedFx,
    actor: EntityId,
    target: Option<EntityId>,
) -> Entity {
    let run_time = f32::INFINITY;
    let entity = spawn_fx_instance(
        commands,
        Arc::new(fx),
        actor,
        target,
        AbilityId(0),
        Vec3::ZERO,
        run_time,
    );
    commands.entity(entity).queue(|mut e: EntityWorldMut| {
        if let Some(mut inst) = e.get_mut::<FxInstance>() {
            inst.anchor_override = None;
            inst.ground_pos = None;
        }
    });
    entity
}

/// Marks a running effect to end on its next step, as its timeout would:
/// a cutscene's `Stop Character VFX`, or the scene closing.
#[derive(Component)]
pub struct FxStopNow;

/// Ends an effect [`spawn_world_fx`] started (see [`FxStopNow`]). Unlike
/// despawning it, its pieces and looping sounds end with it.
pub fn stop_world_fx(commands: &mut Commands, effect: Entity) {
    commands.entity(effect).try_insert(FxStopNow);
}

/// Stops an effect instance's root group now. The client stops a nested
/// effect this way when the particle that started it dies.
pub(super) fn request_stop(inst: &mut FxInstance) {
    if inst.spec.master_name.is_empty() {
        inst.max_age = inst.age;
        return;
    }
    let name = inst.spec.master_name.clone();
    inst.pending.push(PendingAction { fire_at: inst.age, kind: ActionKind::StopGroup(name) });
}

pub(super) fn spawn_fx_instance(
    commands: &mut Commands,
    sub_fx: Arc<ResolvedFx>,
    caster: EntityId,
    target: Option<EntityId>,
    ability: AbilityId,
    anchor: Vec3,
    run_time: f32,
) -> Entity {
    let seed = CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let debris_picks = build_debris_picks(&sub_fx, seed);
    let mut initial_events = vec![FxEvent::FxStart];
    if !sub_fx.master_name.is_empty() {
        initial_events.push(FxEvent::Started(sub_fx.master_name.clone()));
    }
    let group_names = build_group_names(&sub_fx);
    commands
        .spawn(FxInstance {
            spec: sub_fx,
            owner_caster: caster,
            caster,
            target,
            ability,
            appearance: None,
            saw_arrival: false,
            anchor_override: Some(anchor),
            ground_pos: Some(anchor),
            age: 0.0,
            master_next_fire: f32::NAN,
            tick_count: 0,
            oneshot_fired: false,
            sounds_started: HashSet::new(),
            start_delay: 0.0,
            started: true,
            implicit_applied: true,
            lost_target_fired: false,
            max_age: run_time,
            target_bone_override: None,
            target_entity: None,
            nodes: HashMap::new(),
            caster_bone_override: None,
            carrier: None,
            carrier_flight: None,
            launch: None,
            spawn_world: HashMap::new(),
            node_emitters: HashMap::new(),
            node_materials: HashMap::new(),
            fired: HashSet::new(),
            group_names,
            events: initial_events,
            group_timeouts: Vec::new(),
            group_fire: Vec::new(),
            groups_stopped: HashSet::new(),
            master_stop_fired: false,
            master_stopped: false,
            master_destroy_at: None,
            master_timed_out: false,
            remove_once_started: false,
            pending: Vec::new(),
            movers: Vec::new(),
            transformers: Vec::new(),
            arcs: Vec::new(),
            faders: Vec::new(),
            owned: Vec::new(),
            debris_picks,
        })
        .id()
}

#[cfg(test)]
mod timer_tests {
    use super::next_fire;

    #[test]
    fn a_repeating_timer_moves_to_the_next_whole_period() {
        // Fired on time: the next deadline is one period later.
        assert!((next_fire(1.0, 1.0, 0.5) - 1.5).abs() < 1e-5);
        // A frame that ran 0.2 s late keeps the timer on its grid.
        assert!((next_fire(1.0, 1.2, 0.5) - 1.5).abs() < 1e-5);
        // A frame that skipped two whole periods fires once and drops them.
        assert!((next_fire(1.0, 2.1, 0.5) - 2.5).abs() < 1e-5);
    }
}
