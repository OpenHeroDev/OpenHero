use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use swtor_combat_data::fx::{
    AttachTarget, FxTimerType, FxTrigger, NodeRef, ResolvedArc, ResolvedFx, ResolvedModelFader,
    ResolvedTransformer,
};
use viewer::state::{Game, SharedInstall, Walk};

use super::*;
use crate::projectile_oracle::{
    FlightEnd, ProjectileTriggerEvent, ProjectileTriggerKind, first_wall,
};
pub use viewer_bodies::fx::{
    FxId, FxStopNow, actor_fx_id, spawn_actor_fx, spawn_actor_fx_at, spawn_room_fx,
    spawn_weapon_fx, spawn_world_fx, stop_world_fx,
};
use viewer_bodies::{Body, SkinnedBody};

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

/// The most rounds of starts one effect runs in a frame. Each round starts
/// the nodes that waited on the round before. What is left after the last
/// round starts in the next frame.
const MOST_START_PASSES: usize = 32;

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
    /// The node this action needs to be there already: the one its own node
    /// attaches to, or the one it moves.
    fn needs<'a>(&self, spec: &'a ResolvedFx) -> Option<&'a str> {
        let attach = match self {
            Self::StartDummy(i) => &spec.dummies[*i].place.attach,
            Self::StartModel(i) => &spec.models[*i].place.attach,
            Self::StartEmitter(i) => &spec.emitters[*i].place.attach,
            Self::StartProjector(i) => &spec.projectors[*i].place.attach,
            Self::StartLight(i) => &spec.lights[*i].place.attach,
            Self::StartTransformer(i) => return Some(&spec.transformers[*i].asset_name),
            Self::StartArc(i) => return Some(&spec.arcs[*i].asset_name),
            Self::StartAttacher(i) => return Some(&spec.attachers[*i].attach_this),
            Self::StartModelFader(i) => return Some(&spec.model_faders[*i].asset_name),
            _ => return None,
        };
        match attach {
            NodeRef::Node(n) => Some(n),
            _ => None,
        }
    }

    /// The start conditions of the node this action starts, if it starts one.
    pub(super) fn gate<'a>(
        &self,
        spec: &'a ResolvedFx,
    ) -> Option<&'a fmt_swtor::fxspec::StartGate> {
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

pub(super) fn build_group_names(spec: &ResolvedFx) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for g in &spec.groups {
        if !g.name.is_empty()
            && !out
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&g.name))
        {
            out.push(g.name.to_ascii_lowercase());
        }
    }
    out
}

/// Per-instance runtime overrides resolved from `ResolvedFx::implicit_bindings`
/// so `FxInstance::spec` (`Arc<ResolvedFx>`) remains strictly immutable.
#[derive(Default)]
pub(super) struct FxInstanceOverrides {
    /// The caster is a marker a room places the effect by, and its scale is
    /// the effect's: nodes on it keep it, where those on a body undo it.
    pub(super) takes_caster_scale: bool,
    pub(super) extra_conditions: Vec<(String, String)>,
    pub(super) start_delays: HashMap<(u8, usize), f32>,
    pub(super) stop_delays: HashMap<(u8, usize), f32>,
    pub(super) group_fire_rates: HashMap<usize, f32>,
    pub(super) group_timeouts: HashMap<usize, f32>,
    pub(super) emitter_lifespans: HashMap<usize, f32>,
    pub(super) emitter_tr: HashMap<usize, (Option<f32>, Option<f32>)>,
    pub(super) model_tr: HashMap<usize, (Option<f32>, Option<f32>)>,
    pub(super) projector_tr: HashMap<usize, (Option<f32>, Option<f32>)>,
    pub(super) transformer_tr: HashMap<usize, (Option<f32>, Option<f32>)>,
    pub(super) arc_tr: HashMap<usize, (Option<f32>, Option<f32>)>,
}

impl FxInstanceOverrides {
    #[inline]
    fn start_delay(&self, kind: u8, idx: usize, authored: f32) -> f32 {
        if self.start_delays.is_empty() {
            authored
        } else {
            self.start_delays
                .get(&(kind, idx))
                .copied()
                .unwrap_or(authored)
        }
    }

    #[inline]
    fn stop_delay(&self, kind: u8, idx: usize, authored: f32) -> f32 {
        if self.stop_delays.is_empty() {
            authored
        } else {
            self.stop_delays
                .get(&(kind, idx))
                .copied()
                .unwrap_or(authored)
        }
    }

    #[inline]
    fn group_fire_rate(&self, idx: usize, authored: f32) -> f32 {
        if self.group_fire_rates.is_empty() {
            authored
        } else {
            self.group_fire_rates.get(&idx).copied().unwrap_or(authored)
        }
    }

    #[inline]
    fn group_time_out(&self, idx: usize, authored: f32) -> f32 {
        if self.group_timeouts.is_empty() {
            authored
        } else {
            self.group_timeouts.get(&idx).copied().unwrap_or(authored)
        }
    }

    #[inline]
    fn emitter_lifespan(&self, idx: usize) -> Option<f32> {
        if self.emitter_lifespans.is_empty() {
            None
        } else {
            self.emitter_lifespans.get(&idx).copied()
        }
    }

    fn apply_implicit_bindings(
        &mut self,
        spec: &ResolvedFx,
        travel_time: Option<f32>,
        target_range_he: Option<f32>,
        weapon_color: Option<&str>,
    ) {
        use fmt_swtor::gom::epp::ImplicitVar;
        for (name, var) in &spec.implicit_bindings {
            let val: String = match var {
                ImplicitVar::EffectCharges => "1".to_string(),
                ImplicitVar::TargetRange => match target_range_he.filter(|&r| r > 0.01) {
                    Some(r) => format!("{r:.3}"),
                    None => continue,
                },
                ImplicitVar::WeaponSocketMelee => "rightweapon".to_string(),
                ImplicitVar::WeaponSocketRanged => "fx_muzzle".to_string(),
                ImplicitVar::ServerTravelTime => match travel_time.filter(|&t| t > 0.01) {
                    Some(t) => format!("{t:.3}"),
                    None => continue,
                },
                ImplicitVar::PrimaryMeleeData
                | ImplicitVar::SecondaryMeleeData
                | ImplicitVar::PrimaryRangedData
                | ImplicitVar::SecondaryRangedData => weapon_color
                    .map(str::to_ascii_uppercase)
                    .unwrap_or_default(),
                ImplicitVar::ResultNumber => "1".to_string(),
                ImplicitVar::TrooperAmmoType | ImplicitVar::SeekerDroidRangeScale => continue,
            };
            let key = name.trim();
            if key.is_empty() {
                continue;
            }
            let v = val.trim();
            if !key.starts_with('@') {
                if !spec.condition_values.iter().any(|(ck, _)| ck == key)
                    && !self.extra_conditions.iter().any(|(ck, _)| ck == key)
                {
                    self.extra_conditions.push((key.to_string(), v.to_string()));
                }
                continue;
            }
            let secs = fmt_swtor::fxspec::parse_duration(v).or_else(|| v.parse::<f32>().ok());
            let record_delays =
                |start_map: &mut HashMap<(u8, usize), f32>,
                 stop_map: &mut HashMap<(u8, usize), f32>,
                 kind: u8,
                 idx: usize,
                 gate: &fmt_swtor::fxspec::StartGate| {
                    match gate.bound_field(key) {
                        Some("_fxStartDelay") => {
                            if let Some(d) = secs {
                                start_map.insert((kind, idx), d);
                            }
                        }
                        Some("_fxStopDelay") => {
                            if let Some(d) = secs {
                                stop_map.insert((kind, idx), d);
                            }
                        }
                        _ => {}
                    }
                };
            let record_tr = |map: &mut HashMap<usize, (Option<f32>, Option<f32>)>,
                             idx: usize,
                             tr: &ResolvedTransformer| {
                match tr.gate.bound_field(key) {
                    Some("_trDuration") | Some("_fxDuration") => {
                        if let Some(d) = secs {
                            map.entry(idx).or_default().0 = Some(d.max(0.0));
                        }
                    }
                    Some("_fxStartDelay") => {
                        if let Some(d) = secs {
                            map.entry(idx).or_default().1 = Some(d);
                        }
                    }
                    _ => {}
                }
            };
            for (i, g) in spec.groups.iter().enumerate() {
                record_delays(
                    &mut self.start_delays,
                    &mut self.stop_delays,
                    FIRED_GRP,
                    i,
                    &g.gate,
                );
                match g.gate.bound_field(key) {
                    Some("_fxFireRate") => {
                        if let Some(d) = secs {
                            self.group_fire_rates.insert(i, d);
                        }
                    }
                    Some("_fxTimeOut") => {
                        if let Some(d) = secs {
                            self.group_timeouts.insert(i, d);
                        }
                    }
                    _ => {}
                }
            }
            for (i, e) in spec.emitters.iter().enumerate() {
                record_delays(
                    &mut self.start_delays,
                    &mut self.stop_delays,
                    FIRED_EMT,
                    i,
                    &e.gate,
                );
                if e.gate.bound_field(key) == Some("_fxParticleLifeSpanModifier")
                    && let Some(m) = v.parse::<f32>().ok().filter(|m| *m > 0.0)
                {
                    self.emitter_lifespans.insert(i, m);
                }
                if let Some(tr) = &e.transformer {
                    record_tr(&mut self.emitter_tr, i, tr);
                }
            }
            for (i, m) in spec.models.iter().enumerate() {
                record_delays(
                    &mut self.start_delays,
                    &mut self.stop_delays,
                    FIRED_MOD,
                    i,
                    &m.gate,
                );
                if let Some(tr) = &m.transformer {
                    record_tr(&mut self.model_tr, i, tr);
                }
            }
            for (i, p) in spec.projectors.iter().enumerate() {
                record_delays(
                    &mut self.start_delays,
                    &mut self.stop_delays,
                    FIRED_PRJ,
                    i,
                    &p.gate,
                );
                if let Some(tr) = &p.transformer {
                    record_tr(&mut self.projector_tr, i, tr);
                }
            }
            for (i, l) in spec.lights.iter().enumerate() {
                record_delays(
                    &mut self.start_delays,
                    &mut self.stop_delays,
                    FIRED_LGT,
                    i,
                    &l.gate,
                );
            }
            for (i, z) in spec.lightning.iter().enumerate() {
                record_delays(
                    &mut self.start_delays,
                    &mut self.stop_delays,
                    FIRED_ZAP,
                    i,
                    &z.gate,
                );
            }
            for (i, s) in spec.sounds.iter().enumerate() {
                record_delays(
                    &mut self.start_delays,
                    &mut self.stop_delays,
                    FIRED_SND,
                    i,
                    &s.gate,
                );
            }
            for (i, d) in spec.dummies.iter().enumerate() {
                record_delays(
                    &mut self.start_delays,
                    &mut self.stop_delays,
                    FIRED_DUM,
                    i,
                    &d.gate,
                );
            }
            for (i, a) in spec.attachers.iter().enumerate() {
                if a.gate.bound_field(key) == Some("_fxStartDelay")
                    && let Some(d) = secs
                {
                    self.start_delays.insert((FIRED_ATT, i), d);
                }
            }
            for (i, f) in spec.model_faders.iter().enumerate() {
                if f.gate.bound_field(key) == Some("_fxStartDelay")
                    && let Some(d) = secs
                {
                    self.start_delays.insert((FIRED_MF, i), d);
                }
            }
            for (i, tr) in spec.transformers.iter().enumerate() {
                record_tr(&mut self.transformer_tr, i, tr);
                if let Some(&(_, Some(sd))) = self.transformer_tr.get(&i) {
                    self.start_delays.insert((FIRED_TR, i), sd);
                }
            }
            for (i, arc) in spec.arcs.iter().enumerate() {
                match arc.gate.bound_field(key) {
                    Some("_fxDuration") | Some("_trDuration") => {
                        if let Some(d) = secs {
                            self.arc_tr.entry(i).or_default().0 = Some(d.max(0.0));
                        }
                    }
                    Some("_fxStartDelay") => {
                        if let Some(d) = secs {
                            self.arc_tr.entry(i).or_default().1 = Some(d);
                            self.start_delays.insert((FIRED_ARC, i), d);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn gate_passes(
    gate: &fmt_swtor::fxspec::StartGate,
    spec_vals: &[(String, String)],
    extra_vals: &[(String, String)],
) -> bool {
    if !gate.check_dyn_data {
        return true;
    }
    gate.conditions.iter().all(|(k, want)| {
        spec_vals
            .iter()
            .chain(extra_vals.iter())
            .find(|(vk, _)| vk == k)
            .is_some_and(|(_, v)| v == want)
    })
}

#[inline]
fn make_lower<'a>(buf: &'a mut String, s: &str) -> &'a str {
    buf.clear();
    buf.push_str(s);
    buf.make_ascii_lowercase();
    buf.as_str()
}

/// Reusable scratch buffers for [`step_fx_instances`] so steady-state ticks
/// avoid per-frame temporary `Vec` and lowercase key `String` allocations.
#[derive(Default)]
pub struct FxStepScratch {
    /// The ids of this frame's markers of skies and of effects that stand in a
    /// room, which the budget leaves alone.
    free_casters: HashSet<EntityId>,
    events: Vec<FxEvent>,
    due: Vec<ActionKind>,
    fired_groups: Vec<(String, Option<u32>)>,
    timed_out: Vec<String>,
    arrived: Vec<String>,
    tr_ended: Vec<String>,
    tr_events: Vec<FxEvent>,
    arcs_ended: Vec<(String, String)>,
    arc_apex_events: Vec<String>,
    fader_events: Vec<FxEvent>,
    key_buf: String,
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

impl ActiveTransformer {
    /// Remembers where the node is when the transformer first moves it.
    fn take_base(&mut self, node: &Transform) {
        if !self.initialized {
            self.base_pos = node.translation;
            self.base_rot = node.rotation;
            self.base_scale = node.scale;
            self.initialized = true;
        }
    }

    fn step(&self) -> crate::fx_eval::TransformerStepResult {
        let tr = &self.tr;
        crate::fx_eval::eval_transformer_step(
            self.age,
            self.last_cycle,
            tr.duration,
            tr.repeat_count,
            tr.reverse,
            tr.forward_curve,
            tr.reverse_curve,
            tr.pos_curves,
            tr.rev_pos_curves,
            tr.rot_curves,
            tr.rev_rot_curves,
            tr.scale_curves,
            tr.rev_scale_curves,
            self.base_pos,
            self.base_rot,
            self.base_scale,
            tr.ignore_position,
            tr.use_offset_position,
            tr.start_position,
            tr.target_position,
            tr.offset_position,
            tr.ignore_rotation,
            tr.use_offset_rotation,
            tr.start_rotation,
            tr.target_rotation,
            tr.offset_rotation,
            tr.ignore_scale,
            tr.use_offset_scale,
            tr.start_scale,
            tr.target_scale,
            tr.offset_scale,
        )
    }
}

/// Puts a node where its new transformer starts, in the frame the transformer
/// starts. A blade that slides back into its hilt would otherwise be seen in
/// the hilt for a moment before it comes out and slides.
fn start_transformer(world: &mut World, effect: Entity, node: Entity) {
    let Some(mut place) = world.get::<Transform>(node).copied() else {
        return;
    };
    let Some(mut inst) = world.get_mut::<FxInstance>(effect) else {
        return;
    };
    let Some(at) = inst
        .transformers
        .iter_mut()
        .find(|at| at.entity == node && !at.initialized)
    else {
        return;
    };
    at.take_base(&place);
    at.step().apply(&mut place);
    if let Some(mut tf) = world.get_mut::<Transform>(node) {
        *tf = place;
    }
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
    pub(super) material: Option<Handle<StandardMaterial>>,
    pub(super) root_entity: Option<Entity>,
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
    pub(super) extra_targets: Vec<EntityId>,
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
    pub(super) effect_scale: Vec3,
    pub(super) target_bone_override: Option<String>,
    /// Optional target entity override (used for weapon `.fxspec` anchors so
    /// `TARGET` binds to `fx_saber` while `CASTER` stays the character).
    pub(super) target_entity: Option<Entity>,
    /// The points of the weapon a weapon's effect plays on.
    pub(super) weapon_points: Option<viewer_bodies::fx::WeaponPoints>,
    /// The script's caster bone override (the client's caster block bone).
    pub(super) caster_bone_override: Option<String>,
    /// The flying projectile this effect rides on. When set, it is both the
    /// effect's `CASTER` and its `TARGET`, as in the client.
    pub(super) carrier: Option<Entity>,
    /// A projectile launch the script asked for, done on the effect's first
    /// step (see [`super::place::LaunchOrder`]).
    pub(super) launch: Option<super::place::LaunchOrder>,
    /// The carrier's flight in the projectile oracle, and what it flies
    /// toward.
    pub(super) carrier_flight: Option<super::place::CarrierFlight>,
    /// World transforms of nodes spawned this frame, whose
    /// `GlobalTransform` is not computed yet. Cleared every frame.
    pub(super) spawn_world: HashMap<Entity, GlobalTransform>,
    /// The continuous spawner of each emitter node, by node name.
    pub(super) node_emitters: HashMap<String, Entity>,
    pub(super) nodes: HashMap<String, Entity>,
    pub(super) node_materials: HashMap<String, Handle<StandardMaterial>>,
    pub(super) fired: HashSet<(u8, u16)>,
    pub(super) group_names: Vec<String>,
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
    /// The nodes that turn all the time, each with its turn in radians per
    /// second around its own axes.
    pub(super) spins: Vec<(Entity, Vec3)>,
    pub(super) transformers: Vec<ActiveTransformer>,
    pub(super) arcs: Vec<ActiveArc>,
    pub(super) faders: Vec<ActiveFader>,
    pub(super) owned: Vec<Entity>,
    /// Active `_fxModelList` node entities spawned by this instance (used by
    /// `ModelsInFxOnly` projectors symmetrically regardless of start order).
    pub(super) fx_model_nodes: Vec<Entity>,
    /// Active `ModelsInFxOnly` projector `(controller_entity, material)` pairs
    /// spawned by this instance.
    pub(super) fx_model_projectors: Vec<(Entity, Handle<ProjectorDecalMaterial>)>,
    pub(super) overrides: FxInstanceOverrides,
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
    /// Whether the effect is about to launch a shot along the player's
    /// crosshair.
    pub(crate) fn leaves_along_crosshair(&self) -> bool {
        self.launch.as_ref().is_some_and(|order| order.crosshair)
    }
    /// Who an impact effect is on. It is [`WORLD`] for one on a wall, the ground
    /// or an object.
    fn struck(&self) -> EntityId {
        use swtor_combat_data::fx::AttachTarget;
        if self.spec.on_world {
            return self.spec.on_body.map_or(WORLD, EntityId);
        }
        match (self.spec.caster_override, self.spec.target_override) {
            (Some(AttachTarget::Target), None) => self.caster,
            _ => self.target.unwrap_or(self.caster),
        }
    }
    /// Whether the effect's own projectile still flies.
    pub(super) fn flying(&self) -> bool {
        self.carrier_flight.is_some_and(|f| !f.over)
    }

    /// Whether the effect file gives a master timeout that the client obeys.
    pub(super) fn timed(&self) -> bool {
        self.spec.master_timeout_authored > 0.0
            && self.spec.master_timeout == self.spec.master_timeout_authored
    }

    /// What a projectile's event is to this effect, or `None` when the event
    /// is not for it. The effect that rides on the projectile hears it, and so
    /// do the other effects of the run that launched it. A plain bolt has no
    /// run, so every effect of its ability hears it. A projectile that stopped
    /// at a wall matters to its own effect only. A shot without a target that
    /// ends in the air touches nothing, so nobody hears it. A shot along the
    /// crosshair that is not drawn at its target matters to its own effect only,
    /// because the other effects of its run belong on that target.
    fn hears(&self, ev: &ProjectileTriggerEvent) -> Option<FxEvent> {
        if ev.free.is_some_and(|shot| !shot.surface)
            && !matches!(ev.end, FlightEnd::Wall | FlightEnd::Body)
        {
            return None;
        }
        let own = match self.carrier_flight {
            Some(flight) => {
                if flight.tx != ev.tx_id {
                    return None;
                }
                true
            }
            None => false,
        };
        let same_run = match ev.shot.run {
            Some(run) => self.appearance == Some(run),
            None => self.owner_caster == ev.caster && self.ability == ev.ability,
        };
        if !own && (!same_run || self.launch.is_some()) {
            return None;
        }
        let seen = ev.shot.elsewhere();
        if !own && seen.is_some_and(|s| ev.free.is_none() || s.on.is_some()) {
            return None;
        }
        let name = ev.projectile_name.clone();
        match (ev.kind, ev.end) {
            (ProjectileTriggerKind::Near, _) => Some(FxEvent::ProjectileNear(name)),
            // An end in the air is no arrival.
            (ProjectileTriggerKind::Timeout | ProjectileTriggerKind::Passed, _) => None,
            (ProjectileTriggerKind::Collide, FlightEnd::Wall) if !own && ev.free.is_none() => None,
            (ProjectileTriggerKind::Collide, _) => Some(FxEvent::TargetComplete(name)),
        }
    }

    /// The effect's own projectile has ended. The effect still hears about it
    /// in this frame. Then `step_scripts` removes it, before the next frame is
    /// drawn.
    fn flight_over(&mut self) {
        let Some(flight) = &mut self.carrier_flight else {
            return;
        };
        flight.over = true;
        // A timeout that passed during the flight must not remove the effect
        // before it has heard.
        self.master_timed_out = true;
    }

    /// The entity of one of its nodes, by the node's name in any case.
    pub fn node(&self, name: &str) -> Option<Entity> {
        self.nodes.get(&name.to_ascii_lowercase()).copied()
    }
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
    pub fn owned_entities(&self) -> &[Entity] {
        &self.owned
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
    group_names: &[String],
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
                    || !group_names
                        .iter()
                        .any(|g| g.eq_ignore_ascii_case(owner_name))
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

/// Starts the script runs of this frame's ability cues, and ends the caster
/// animation holds of a failed activation or a death (`FxStops`).
#[allow(clippy::too_many_arguments)]
pub fn spawn_fx(
    mut commands: Commands,
    mut cues: ResMut<FxCues>,
    mut stops: ResMut<FxStops>,
    mut look_stops: ResMut<FxLookStops>,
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
    for (caster, target, ability) in look_stops.0.drain(..) {
        appearances.end_look_hold(caster, target, ability);
    }
    for (cue, blows) in super::script::group_blows(cues.0.drain(..)) {
        // Every ability's effects play through the script runner.
        let plans = ability_scripts(cue.ability);
        if plans.is_empty() {
            continue;
        }
        scripts.cue(
            &mut commands,
            now_secs,
            &cue,
            &blows,
            &plans,
            &mut appearances,
            &mut shake,
            game.as_deref(),
            &mut instances,
        );
    }
    // This comes after the cues, so a hit cue plays its landing itself.
    scripts.land_free_shots(
        &mut commands,
        now_secs,
        &mut appearances,
        &mut shake,
        game.as_deref(),
        &mut instances,
    );
}

/// The caster of an effect that belongs to no body, such as an impact on a wall.
/// [`spawn_world_fx`] gives its effects the same one.
pub const WORLD: EntityId = EntityId(u32::MAX);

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
    let authored_timeout =
        spec.master_timeout_authored > 0.0 && spec.master_timeout == spec.master_timeout_authored;
    let remove_once_started = appearance.is_none() && !authored_timeout;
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
            extra_targets: Vec::new(),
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
            effect_scale: Vec3::ONE,
            target_bone_override,
            target_entity: None,
            weapon_points: None,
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
            spins: Vec::new(),
            transformers: Vec::new(),
            arcs: Vec::new(),
            faders: Vec::new(),
            owned: Vec::new(),
            fx_model_nodes: Vec::new(),
            fx_model_projectors: Vec::new(),
            overrides: FxInstanceOverrides::default(),
        })
        .id()
}

/// Converts deferred [`viewer_bodies::fx::PendingFxSpawn`] requests queued by
/// `viewer_bodies`, `viewer_talk`, or `openhero` into live [`FxInstance`]
/// components on the same entity before [`step_fx_instances`] runs.
///
/// An effect whose pictures and models are not read yet starts as soon as they
/// are. Reading them here would stop the game for that long. A weapon's effect
/// does not wait, because [`super::ready_blades`] makes it ready ahead of time.
/// A program without [`viewer_bodies::fx::EffectsOnTheirWay`] starts every
/// effect at once.
pub fn materialize_pending_fx_spawns(
    mut commands: Commands,
    install: Option<Res<SharedInstall>>,
    cache: Option<Res<FxTextureCache>>,
    on_their_way: Option<ResMut<viewer_bodies::fx::EffectsOnTheirWay>>,
    mut pending: Query<(
        Entity,
        &viewer_bodies::fx::PendingFxSpawn,
        Option<&viewer_bodies::fx::WeaponPoints>,
        Option<&mut super::waits::WaitsForFiles>,
        Has<FxStopNow>,
    )>,
) {
    let cache = cache
        .as_deref()
        .filter(|_| install.is_some() && on_their_way.is_some());
    let mut waiting = 0;
    for (entity, req, points, waits, stopped) in &mut pending {
        // Nobody saw it, so it has nothing to end.
        if stopped && waits.is_some() {
            commands.entity(entity).try_despawn();
            continue;
        }
        if let Some(cache) = cache
            && !req.is_weapon
            && super::waits::for_files(&mut commands, cache, entity, &req.spec, waits)
        {
            waiting += 1;
            continue;
        }
        let mut spec = req.spec.clone();
        if let Some(points) = points {
            let spec = Arc::make_mut(&mut spec);
            spec.keep_nodes_of_blade(|bones| points.takes(bones));
            if points.other_hilt {
                // The models of a blade's effect are glowing parts of its hilt.
                spec.models.clear();
            }
        }
        let group_names = build_group_names(&spec);
        let mut initial_events = vec![FxEvent::FxStart];
        if !spec.master_name.is_empty() {
            initial_events.push(FxEvent::Started(spec.master_name.clone()));
        }
        let mut overrides = FxInstanceOverrides::default();
        overrides.takes_caster_scale = req.takes_caster_scale;
        commands
            .entity(entity)
            .remove::<viewer_bodies::fx::PendingFxSpawn>()
            .insert(FxInstance {
                spec,
                owner_caster: req.caster,
                caster: req.caster,
                target: req.target,
                extra_targets: Vec::new(),
                ability: req.ability,
                appearance: None,
                saw_arrival: false,
                anchor_override: req.anchor_override,
                ground_pos: req.ground_pos,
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
                effect_scale: Vec3::ONE,
                target_bone_override: None,
                target_entity: req.target_entity,
                weapon_points: points.cloned(),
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
                spins: Vec::new(),
                transformers: Vec::new(),
                arcs: Vec::new(),
                faders: Vec::new(),
                owned: Vec::new(),
                fx_model_nodes: Vec::new(),
                fx_model_projectors: Vec::new(),
                overrides,
            });
    }
    if let Some(mut on_their_way) = on_their_way
        && on_their_way.0 != waiting
    {
        on_their_way.0 = waiting;
    }
}

/// Steps all active [`FxInstance`] node graphs (events, dummies, movers,
/// attachers, transformers, arcs, faders, models, projectors, emitters, lights,
/// and lightning).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn step_fx_instances(
    mut commands: Commands,
    time: Res<Time>,
    (install, lighting_tune, walk, game, sight): (
        Option<Res<SharedInstall>>,
        Option<Res<viewer::tune::Tuned<viewer::tune::Lighting>>>,
        Option<Res<Walk>>,
        Option<Res<Game>>,
        Option<Res<crate::skin_hit::CrosshairSight>>,
    ),
    (mut cache, mut budget, mut oracle): (
        ResMut<FxTextureCache>,
        ResMut<crate::fx_budget::FxRelevanceBudget>,
        ResMut<crate::projectile_oracle::ProjectileOracle>,
    ),
    (mut meshes, mut materials, mut images): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<StandardMaterial>>,
        ResMut<Assets<Image>>,
    ),
    (mut anim_vfx_mats, mut anim_uv_mats, mut anim_fb_mats): (
        Option<ResMut<Assets<viewer::animated_vfx::AnimatedVfxMaterial>>>,
        Option<ResMut<Assets<viewer::animated_uv::AnimatedUvMaterial>>>,
        Option<ResMut<Assets<viewer::animated_flipbook::AnimatedFlipbookMaterial>>>,
    ),
    (mut soft_materials, mut decal_materials, mut distortion_materials): (
        ResMut<Assets<SoftParticleMaterial>>,
        ResMut<Assets<ProjectorDecalMaterial>>,
        ResMut<Assets<crate::distortion::DistortionMaterial>>,
    ),
    mut sound_queue: ResMut<FxSoundQueue>,
    (cameras, bodies, places, children, skies, on_skin): (
        Query<
            (
                &GlobalTransform,
                Option<&Projection>,
                Has<viewer::MainCamera>,
            ),
            With<Camera3d>,
        >,
        Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
        Query<&GlobalTransform>,
        Query<&Children>,
        Query<&FxId, With<viewer::skydome::SkysceneFxRoot>>,
        Query<&super::contact::OnSkin>,
    ),
    mut node_transforms: Query<&mut Transform, With<FxNode>>,
    mesh_mats: Query<(
        Option<&MeshMaterial3d<StandardMaterial>>,
        Option<&MeshMaterial3d<viewer::animated_vfx::AnimatedVfxMaterial>>,
        Option<&MeshMaterial3d<viewer::animated_uv::AnimatedUvMaterial>>,
        Option<&MeshMaterial3d<viewer::animated_flipbook::AnimatedFlipbookMaterial>>,
    )>,
    mut instances: Query<(Entity, &mut FxInstance, Has<FxStopNow>)>,
    mut scratch: Local<FxStepScratch>,
) {
    let dt = time.delta_secs();
    let scratch = &mut *scratch;
    cache.drain_prewarm(install.as_deref(), &mut images, &mut meshes);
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
    // A sky's effects (its suns, moons, ships and clouds) always play. They
    // are thousands of metres away, so the budget would refuse them all, and
    // they must not use up what it allows a fight. The same goes for the
    // effects that stand in a room, which have a limit of their own. They are
    // the ones that take their caster's scale. The effects their particles
    // start have the same caster and are left out with them.
    scratch.free_casters.clear();
    scratch.free_casters.extend(skies.iter().map(|id| id.0));
    let in_rooms = instances
        .iter()
        .filter(|(_, inst, _)| inst.overrides.takes_caster_scale);
    scratch
        .free_casters
        .extend(in_rooms.map(|(_, inst, _)| inst.caster));
    let active_fx_count = instances
        .iter()
        .filter(|(_, inst, _)| !scratch.free_casters.contains(&inst.caster))
        .count();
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
    // Step the projectiles. One whose carrier is gone goes with it, so nothing
    // unseen lands.
    let carried: HashSet<_> = instances
        .iter()
        .filter(|(_, inst, _)| inst.age < inst.max_age)
        .filter_map(|(_, inst, _)| inst.carrier_flight.map(|f| f.tx))
        .collect();
    oracle.keep_carried(&carried);
    let wall = |from: Vec3, to: Vec3| {
        walk.as_deref()
            .and_then(|w| first_wall(&w.collision, from, to))
    };
    oracle.step(
        dt,
        |eid| {
            bodies
                .iter()
                .find(|(_, b, _, _)| b.0 == eid)
                .map(|(_, _, _, xf)| xf.translation() + Vec3::Y * 1.1)
        },
        wall,
    );
    let oracle_events = oracle.drain_events();
    if !oracle_events.is_empty() {
        for (_, mut inst, _) in &mut instances {
            for ev in &oracle_events {
                let heard = inst.hears(ev);
                inst.events.extend(heard);
                if ev.end != FlightEnd::Flying
                    && inst.carrier_flight.is_some_and(|f| f.tx == ev.tx_id)
                {
                    inst.flight_over();
                }
            }
        }
    }
    let volume = cache.volume_mesh(&mut meshes);

    for (inst_entity, mut inst, stop_now) in &mut instances {
        // An impact starts when the weapon arrives. It stays away when its run is
        // stopped before that.
        if !stop_now && on_skin.get(inst_entity).is_ok_and(|impact| impact.waits()) {
            continue;
        }
        let prev_age = inst.age;
        // Nodes spawned last frame have their `GlobalTransform` now.
        inst.spawn_world.clear();
        if let Some(order) = inst.launch.take() {
            let launched = super::place::launch_carrier(
                &mut commands,
                &mut inst,
                order,
                &bodies,
                &places,
                &mut oracle,
                sight.as_ref().and_then(|s| s.0),
                wall,
            );
            // Without its projectile the effect has no place to be.
            if !launched {
                inst.max_age = inst.age;
            }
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
                        // `stowed` says where the weapon hangs, so only the
                        // systems that move the weapon change it.
                        if draw {
                            sb.weapon_drawn = true;
                        } else if stow {
                            sb.weapon_drawn = false;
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
                    owner: None,
                });
                trim_fx_sound_queue(&mut sound_queue.0, FX_SOUND_QUEUE_CAP);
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
            let spec = Arc::clone(&inst.spec);
            inst.overrides
                .apply_implicit_bindings(&spec, live_travel, live_range_he, live_color);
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
        // An effect whose projectile still flies stays with it (inferred).
        let mut destroy_now = false;
        if inst.started
            && !inst.master_timed_out
            && !inst.flying()
            && inst.timed()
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
        // Its sounds play to their end, except the endless ones, which
        // nothing could stop later.
        if inst.remove_once_started
            && inst.carrier_flight.is_none()
            && was_started
            && prev_age > inst.start_delay
            && inst.pending.is_empty()
        {
            super::appearance::end_loops(inst_entity, &mut inst, &mut sound_queue);
            destroy_now = true;
        }
        // An effect bound to a target entity (such as a weapon anchor) has no
        // finite lifetime of its own, so tear it down once that entity is gone.
        if let Some(anchor) = inst.target_entity
            && prev_age > 0.0
            && places.get(anchor).is_err()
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
                let master = inst.spec.master_name.clone();
                if inst.spec.master_timer_type == FxTimerType::OneShot {
                    inst.oneshot_fired = true;
                    let at = inst.age;
                    inst.pending.push(PendingAction {
                        fire_at: at,
                        kind: ActionKind::StopGroup(master),
                    });
                } else {
                    inst.tick_count = inst.tick_count.saturating_add(1);
                    let tc = inst.tick_count;
                    inst.events.push(FxEvent::Tick(master, tc));
                }
            }
        }

        // Group fire-rate timers. A `ONESHOT` group stops itself when its
        // timer fires; a `TICKER` group raises a tick each time, at most once
        // a frame.
        let now_age = inst.age;
        scratch.fired_groups.clear();
        for (name, next, rate, kind, count) in inst.group_fire.iter_mut() {
            if now_age >= *next {
                match kind {
                    FxTimerType::Ticker => {
                        *count = count.saturating_add(1);
                        *next = next_fire(*next, now_age, *rate);
                        scratch.fired_groups.push((name.clone(), Some(*count)));
                    }
                    _ => scratch.fired_groups.push((name.clone(), None)),
                }
            }
        }
        for (name, tick) in scratch.fired_groups.drain(..) {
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
        scratch.timed_out.clear();
        inst.group_timeouts.retain(|(gname, end_t)| {
            if now >= *end_t {
                scratch.timed_out.push(gname.clone());
                false
            } else {
                true
            }
        });
        // The client: a group's timeout only raises its timeout event. It
        // does not stop the group.
        for g in scratch.timed_out.drain(..) {
            inst.events.push(FxEvent::TimedOut(g));
        }

        // Move the projectile carrier along its flight, with its +X along
        // the flight, as the client's projectile object.
        if let (Some(c), Some(flight)) = (inst.carrier, inst.carrier_flight) {
            if let Some(to) = flight.dest.and_then(|d| d.place(&places)) {
                oracle.set_destination(flight.tx, to);
            }
            if let Some((pos, to)) = oracle.flight(flight.tx)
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
        scratch.arrived.clear();
        let mut movers = std::mem::take(&mut inst.movers);
        movers.retain_mut(|m| {
            let Ok(pos) = places.get(m.node).map(GlobalTransform::translation) else {
                return false;
            };
            let dest_world = m.dest.and_then(|e| places.get(e).ok().copied());
            let parent_rot = if m.attached {
                m.parent
                    .and_then(|p| places.get(p).ok())
                    .map(|xf| xf.compute_transform().rotation)
            } else {
                None
            };
            if let Ok(mut tf) = node_transforms.get_mut(m.node)
                && super::place::step_mover(m, &mut tf, pos, parent_rot, dest_world, dt)
            {
                scratch.arrived.push(m.name.clone());
            }
            true
        });
        inst.movers = movers;
        inst.spins.retain(|&(node, rate)| {
            let Ok(mut tf) = node_transforms.get_mut(node) else {
                return false;
            };
            tf.rotation = super::place::spun(tf.rotation, rate, dt);
            true
        });
        // An arrival raises the target-complete event (inferred: the client
        // reads `_fxTolerance` into the mover, but its arrival event was not
        // traced).
        for name in scratch.arrived.drain(..) {
            if !name.is_empty() {
                inst.events.push(FxEvent::TargetComplete(name));
            }
        }

        // Advance active `_fxTransformerList` animations on live node entities.
        scratch.tr_ended.clear();
        scratch.tr_events.clear();
        inst.transformers.retain_mut(|at| {
            let Ok(mut tf) = node_transforms.get_mut(at.entity) else {
                return false;
            };
            at.take_base(&tf);
            at.age += dt;
            let res = at.step();
            if res.repeated {
                at.last_cycle = res.cycle_idx;
                if !at.tr.name.is_empty() {
                    scratch
                        .tr_events
                        .push(FxEvent::TransformRepeat(at.tr.name.clone()));
                    if res.reversed {
                        scratch
                            .tr_events
                            .push(FxEvent::TransformReverse(at.tr.name.clone()));
                    }
                }
            }
            res.apply(&mut tf);
            if res.finished && !at.tr.name.is_empty() {
                scratch.tr_ended.push(at.tr.name.clone());
            }
            !res.finished
        });
        inst.events.append(&mut scratch.tr_events);
        for name in scratch.tr_ended.drain(..) {
            inst.events.push(FxEvent::TransformStop(name.clone()));
            inst.events.push(FxEvent::TimedOut(name.clone()));
            inst.events.push(FxEvent::Stopped(name));
        }

        // Advance active `_fxTransformArcList` parabolic trajectories.
        scratch.arcs_ended.clear();
        scratch.arc_apex_events.clear();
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
                    scratch.arc_apex_events.push(aa.arc.name.clone());
                }
                if !aa.arc.asset_name.is_empty()
                    && !aa.arc.asset_name.eq_ignore_ascii_case(&aa.arc.name)
                {
                    scratch.arc_apex_events.push(aa.arc.asset_name.clone());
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
                scratch
                    .arcs_ended
                    .push((aa.arc.name.clone(), aa.arc.asset_name.clone()));
                false
            } else {
                true
            }
        });
        for name in scratch.arc_apex_events.drain(..) {
            inst.events.push(FxEvent::TransformArcApex(name));
        }
        for (arc_name, asset_name) in scratch.arcs_ended.drain(..) {
            if !asset_name.is_empty() {
                inst.events.push(FxEvent::TargetComplete(asset_name));
            }
            if !arc_name.is_empty() {
                inst.events.push(FxEvent::TransformStop(arc_name.clone()));
                inst.events.push(FxEvent::Stopped(arc_name));
            }
        }

        // Advance active `_fxModelFaderList` alpha fades.
        scratch.fader_events.clear();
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
                    scratch
                        .fader_events
                        .push(FxEvent::ModelFaderRepeat(af.fader.name.clone()));
                    if res.reversed {
                        scratch
                            .fader_events
                            .push(FxEvent::ModelFaderReverse(af.fader.name.clone()));
                    }
                }
            }
            let apply_fade_mat = |std_m: &mut StandardMaterial, alpha: f32| {
                std_m.base_color.set_alpha(alpha);
                if alpha < 0.999 && std_m.alpha_mode == AlphaMode::Opaque {
                    std_m.alpha_mode = AlphaMode::Blend;
                    viewer::materials::sync_double_sided_cull_mode(std_m);
                }
            };
            if let Some(ref handle) = af.material
                && let Some(mut mat) = materials.get_mut(handle)
            {
                apply_fade_mat(&mut mat, res.alpha);
            }
            if let Some(root) = af.root_entity {
                for ent in std::iter::once(root).chain(children.iter_descendants(root)) {
                    let Ok((m_std, m_vfx, m_uv, m_fb)) = mesh_mats.get(ent) else {
                        continue;
                    };
                    if let Some(h) = m_std
                        && let Some(mut mat) = materials.get_mut(&h.0)
                    {
                        apply_fade_mat(&mut mat, res.alpha);
                    }
                    if let Some(h) = m_vfx
                        && let Some(vfx_assets) = anim_vfx_mats.as_deref_mut()
                        && let Some(mut mat) = vfx_assets.get_mut(&h.0)
                    {
                        apply_fade_mat(&mut mat.base, res.alpha);
                    }
                    if let Some(h) = m_uv
                        && let Some(uv_assets) = anim_uv_mats.as_deref_mut()
                        && let Some(mut mat) = uv_assets.get_mut(&h.0)
                    {
                        apply_fade_mat(&mut mat.base, res.alpha);
                    }
                    if let Some(h) = m_fb
                        && let Some(fb_assets) = anim_fb_mats.as_deref_mut()
                        && let Some(mut mat) = fb_assets.get_mut(&h.0)
                    {
                        apply_fade_mat(&mut mat.base, res.alpha);
                    }
                }
            }
            !res.finished
        });
        inst.events.append(&mut scratch.fader_events);

        // Drain events and schedule matching actions (bounded passes to handle chained starts).
        for _pass in 0..MOST_START_PASSES {
            scratch.events.clear();
            std::mem::swap(&mut scratch.events, &mut inst.events);
            if scratch.events.is_empty() && inst.pending.iter().all(|p| p.fire_at > now) {
                break;
            }
            let spec = Arc::clone(&inst.spec);
            let master_name = spec.master_name.as_str();
            let inst_ref = &mut *inst;
            let group_names = &inst_ref.group_names;
            for ev in &scratch.events {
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
                        let sd = inst_ref.overrides.start_delay(FIRED_GRP, i, g.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.stop_delay(FIRED_GRP, i, g.stop_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.start_delay(FIRED_DUM, i, d.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.stop_delay(FIRED_DUM, i, d.stop_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
                            kind: ActionKind::StopNode(d.name.clone()),
                        });
                    }
                }
                for (i, m) in spec.models.iter().enumerate() {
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
                        let sd = inst_ref.overrides.start_delay(FIRED_MOD, i, m.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.stop_delay(FIRED_MOD, i, m.stop_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.start_delay(FIRED_EMT, i, e.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.stop_delay(FIRED_EMT, i, e.stop_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.start_delay(FIRED_PRJ, i, p.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.stop_delay(FIRED_PRJ, i, p.stop_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.start_delay(FIRED_LGT, i, l.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.stop_delay(FIRED_LGT, i, l.stop_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.start_delay(FIRED_ZAP, i, z.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.stop_delay(FIRED_ZAP, i, z.stop_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd =
                            inst_ref.overrides.start_delay(FIRED_TR, i, t.start_delay) + t.tr_delay;
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.start_delay(FIRED_ARC, i, a.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref
                            .overrides
                            .start_delay(FIRED_ATT, i, att.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.start_delay(FIRED_MF, i, mf.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.start_delay(FIRED_SND, i, s.start_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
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
                        let sd = inst_ref.overrides.stop_delay(FIRED_SND, i, s.stop_delay);
                        inst_ref.pending.push(PendingAction {
                            fire_at: now + sd,
                            kind: ActionKind::StopSound(i),
                        });
                    }
                }
            }

            // Execute due pending actions in dependency order (groups -> dummies -> visuals -> modifiers).
            scratch.due.clear();
            let mut keep = 0;
            for i in 0..inst.pending.len() {
                if inst.pending[i].fire_at <= now {
                    let p = std::mem::replace(
                        &mut inst.pending[i],
                        PendingAction {
                            fire_at: f32::INFINITY,
                            kind: ActionKind::StartGroup(usize::MAX),
                        },
                    );
                    scratch.due.push(p.kind);
                } else {
                    if keep != i {
                        inst.pending.swap(keep, i);
                    }
                    keep += 1;
                }
            }
            inst.pending.truncate(keep);
            scratch.due.sort_by_key(ActionKind::priority);
            // Whether an action due now needs no waiting: it may start the
            // node another one waits for.
            let starts_a_parent = scratch.due.iter().any(|a| {
                a.needs(&spec)
                    .is_none_or(|n| inst.nodes.contains_key(&n.to_ascii_lowercase()))
            });

            // The client raises a node's start event from inside its start, so
            // a whole chain of starts is done before the next node begins. A
            // node here is therefore held back while the node it attaches to
            // can still start this frame, and so is whatever moves a node.
            // Korriban's shuttle hangs from a chain of nodes, and one near
            // the end of it starts together with the first.
            let settled = scratch.events.is_empty() && !starts_a_parent;
            // Effects whose nodes start whatever the budget says.
            let exempt = inst.owner_caster == viewer::PLAYER
                || inst.caster == viewer::PLAYER
                || spec.master_critical
                // A refused blade would stay out until the weapon is drawn again.
                || inst.target_entity.is_some()
                || scratch.free_casters.contains(&inst.caster);
            for action in scratch.due.drain(..) {
                if !settled
                    && let Some(needed) = action.needs(&spec)
                    && !inst.nodes.contains_key(&needed.to_ascii_lowercase())
                {
                    inst.pending.push(PendingAction {
                        fire_at: now,
                        kind: action,
                    });
                    continue;
                }
                // A node whose `_fxStartIF` conditions fail does not start,
                // and the nodes waiting on its start event never hear it.
                if action.gate(&spec).is_some_and(|g| {
                    !gate_passes(g, &spec.condition_values, &inst.overrides.extra_conditions)
                }) {
                    continue;
                }
                match action {
                    ActionKind::StartGroup(i) => {
                        let g = &spec.groups[i];
                        if !g.name.is_empty() {
                            let time_out = inst.overrides.group_time_out(i, g.time_out);
                            let fire_rate = inst.overrides.group_fire_rate(i, g.fire_rate);
                            inst.events.push(FxEvent::Started(g.name.clone()));
                            if time_out > 0.0 {
                                inst.group_timeouts.push((g.name.clone(), now + time_out));
                            }
                            // `ONESHOT` and `TICKER` groups arm their
                            // fire-rate timer. The client never arms a timer
                            // whose period is 0, so such a group neither
                            // ticks nor stops itself.
                            if fire_rate > 0.0
                                && matches!(
                                    g.timer_type,
                                    FxTimerType::OneShot | FxTimerType::Ticker
                                )
                            {
                                inst.group_fire
                                    .retain(|f| !f.0.eq_ignore_ascii_case(&g.name));
                                inst.group_fire.push((
                                    g.name.clone(),
                                    now + fire_rate,
                                    fire_rate,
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
                        let model_pos =
                            super::place::rough_position(&inst, &m.place, &bodies, &places);
                        let est_radius = m.scale.iter().copied().fold(1.5f32, f32::max).max(1.5);
                        let drawn = exempt || m.critical || budget.passes(model_pos, est_radius);
                        let mut custom_shaders = super::spawn_nodes::FxCustomShaderMaterials {
                            vfx: anim_vfx_mats.as_deref_mut(),
                            uv: anim_uv_mats.as_deref_mut(),
                            flipbook: anim_fb_mats.as_deref_mut(),
                        };
                        spawn_model_node(
                            &mut commands,
                            &mut inst,
                            m,
                            drawn,
                            install.as_deref(),
                            &mut cache,
                            &mut meshes,
                            &mut materials,
                            &mut custom_shaders,
                            &mut distortion_materials,
                            &mut images,
                            &bodies,
                            &places,
                        );
                    }
                    ActionKind::StartEmitter(i) => {
                        let e = &spec.emitters[i];
                        let emitter_pos =
                            super::place::rough_position(&inst, &e.place, &bodies, &places);
                        let est_radius = e.scale.iter().copied().fold(1.5f32, f32::max).max(1.5);
                        let drawn = exempt || budget.passes(emitter_pos, est_radius);
                        let life_ovr = inst.overrides.emitter_lifespan(i);
                        spawn_emitter_node(
                            &mut commands,
                            &mut inst,
                            inst_entity,
                            e,
                            drawn,
                            life_ovr,
                            install.as_deref(),
                            &mut cache,
                            &mut meshes,
                            &mut materials,
                            &mut soft_materials,
                            &mut images,
                            &bodies,
                            &places,
                        );
                        // An effect that runs until it is stopped (an NPC's
                        // mission marker, a scene's) keeps its emitters
                        // emitting at their own interval while it lives. The
                        // particle simulation does this itself: an emitter
                        // emits until its node is stopped.
                    }
                    ActionKind::StartProjector(i) => {
                        let p = &spec.projectors[i];
                        let proj_pos =
                            super::place::rough_position(&inst, &p.place, &bodies, &places);
                        let est_radius = p.scale.iter().copied().fold(2.0f32, f32::max).max(2.0);
                        if exempt || budget.passes(proj_pos, est_radius) {
                            spawn_projector_node(
                                &mut commands,
                                &mut inst,
                                p,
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
                            );
                        }
                    }
                    ActionKind::StartLight(i) => {
                        let l = &spec.lights[i];
                        let light_pos =
                            super::place::rough_position(&inst, &l.place, &bodies, &places);
                        if exempt || budget.passes(light_pos, (l.range_he * 10.0).max(3.0)) {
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
                        if exempt || budget.passes(ln_pos, 6.0) {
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
                        let mut tr = spec.transformers[i].clone();
                        if let Some(&(dur, sd)) = inst.overrides.transformer_tr.get(&i) {
                            if let Some(d) = dur {
                                tr.duration = d;
                            }
                            if let Some(s) = sd {
                                tr.start_delay = s;
                            }
                        }
                        let key = make_lower(&mut scratch.key_buf, &tr.asset_name);
                        if let Some(&entity) = inst.nodes.get(key) {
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
                            commands.queue(move |world: &mut World| {
                                start_transformer(world, inst_entity, entity);
                            });
                        }
                    }
                    ActionKind::StartArc(i) => {
                        let mut arc = spec.arcs[i].clone();
                        if let Some(&(dur, sd)) = inst.overrides.arc_tr.get(&i) {
                            if let Some(d) = dur {
                                arc.duration = d;
                            }
                            if let Some(s) = sd {
                                arc.start_delay = s;
                            }
                        }
                        let key = make_lower(&mut scratch.key_buf, &arc.asset_name);
                        if let Some(&entity) = inst.nodes.get(key) {
                            // The arc ends at its target node, or at the
                            // caster's or target's bone. An empty bone uses
                            // the character default, `Bip01`.
                            let r = match arc.target_loc_node.as_deref() {
                                Some(n) => NodeRef::parse(n),
                                None if arc.target_loc == AttachTarget::Caster => NodeRef::Caster,
                                None => NodeRef::Target,
                            };
                            let bones = swtor_combat_data::fx::bone_list(&arc.target_loc_bone);
                            if let Some(w) =
                                super::place::ref_world(&inst, &r, &bones, &bodies, &places)
                            {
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
                        let child_key = make_lower(&mut scratch.key_buf, &att.attach_this);
                        if let Some(&child_ent) = inst.nodes.get(child_key) {
                            let child_world = super::place::world_of(&inst, child_ent, &places);
                            let r = NodeRef::parse(att.attach_to.trim());
                            let bones = swtor_combat_data::fx::bone_list(&att.attach_bone);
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
                                    let parent_scale = pw
                                        .to_scale_rotation_translation()
                                        .0
                                        .abs()
                                        .max(Vec3::splat(1e-4));
                                    let child_scale = child_world.to_scale_rotation_translation().0;
                                    let on_bip01 = matches!(r, NodeRef::Caster | NodeRef::Target)
                                        && matches!(
                                            super::place::resolve_ref(&inst, &r, &bodies),
                                            Some(super::place::End::Object(obj))
                                                if super::place::is_bip01_joint(obj, parent, &bodies)
                                        );
                                    let mut pos = Vec3::from_array(att.attach_position);
                                    let mut rot = rot_deg_yxz(att.attach_rotation);
                                    if on_bip01 {
                                        let half_turn = Quat::from_rotation_y(std::f32::consts::PI);
                                        pos = half_turn * pos;
                                        rot = half_turn * rot;
                                    }
                                    Transform::from_translation(pos)
                                        .with_rotation(rot)
                                        .with_scale(child_scale / parent_scale)
                                })
                            } else {
                                None
                            };
                            if let Some(t) = new_tf {
                                let attached_parent = if r == NodeRef::None {
                                    None
                                } else {
                                    super::place::ref_entity(&inst, &r, &bones, &bodies)
                                };
                                for m in &mut inst.movers {
                                    if m.node == child_ent {
                                        m.attached = r != NodeRef::None;
                                        m.parent = attached_parent;
                                    }
                                }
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
                        let root_entity = if mf.asset_name.eq_ignore_ascii_case("CASTER") {
                            bodies
                                .iter()
                                .find(|(_, b, _, _)| b.0 == inst.caster)
                                .map(|(e, _, _, _)| e)
                        } else if mf.asset_name.eq_ignore_ascii_case("TARGET") {
                            inst.target.and_then(|tid| {
                                bodies
                                    .iter()
                                    .find(|(_, b, _, _)| b.0 == tid)
                                    .map(|(e, _, _, _)| e)
                            })
                        } else {
                            let key = make_lower(&mut scratch.key_buf, &mf.asset_name);
                            inst.nodes.get(key).copied()
                        };
                        let key = make_lower(&mut scratch.key_buf, &mf.asset_name);
                        let material = inst.node_materials.get(key).cloned();
                        if material.is_some() || root_entity.is_some() {
                            inst.faders.push(ActiveFader {
                                material,
                                root_entity,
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
                            _ if swtor_world::sfx::is_bolt_impact(&snd.audio_start_event) => {
                                inst.struck()
                            }
                            NodeRef::Target => inst.target.unwrap_or(inst.caster),
                            _ => inst.caster,
                        };
                        let base_gain = snd.volume.clamp(0.0, 2.0);
                        let mut cull_gain = base_gain;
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
                                cull_gain = 0.0;
                            } else if dist > snd.min_distance {
                                let span = (cut - snd.min_distance).max(1.0);
                                cull_gain *=
                                    (1.0 - (dist - snd.min_distance) / span).clamp(0.0, 1.0);
                            }
                            // Apply `_fxVolumeOutsideCones` when the listener lies behind
                            // the emitter's forward cone.
                            if snd.volume_outside_cones < 0.999
                                && let Some(xf) = src_xf
                            {
                                let to_cam = (cp - sp).normalize_or_zero();
                                let fwd = xf.forward().as_vec3().normalize_or_zero();
                                let cone_t = ((fwd.dot(to_cam) + 0.25) / 0.75).clamp(0.0, 1.0);
                                cull_gain *= snd.volume_outside_cones
                                    + (1.0 - snd.volume_outside_cones) * cone_t;
                            }
                        }
                        if cull_gain > 0.01 {
                            let size_mult =
                                match snd.sound_size.trim().to_ascii_uppercase().as_str() {
                                    "TINY" => 0.65,
                                    "SMALL" => 0.85,
                                    "LARGE" => 1.15,
                                    "EXTRALARGE" | "MASSIVE" => 1.35,
                                    _ => 1.0,
                                };
                            let loop_mult = if snd.audio_stop_event.is_empty() {
                                1.0
                            } else {
                                0.55
                            };
                            sound_queue.0.push(AttenuatedSoundEvent {
                                start_event: snd.audio_start_event.clone(),
                                stop_event: snd.audio_stop_event.clone(),
                                gain: (base_gain * size_mult * loop_mult).clamp(0.0, 1.0),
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
                                owner: Some(inst_entity),
                            });
                            inst.sounds_started.insert(i as u16);
                        }
                        trim_fx_sound_queue(&mut sound_queue.0, FX_SOUND_QUEUE_CAP);
                    }
                    ActionKind::StopSound(i) => {
                        // Only a sound this instance started is stopped, and
                        // only once. One with no stop event plays to its end,
                        // or to the effect's end when it loops.
                        if let Some(snd) = spec.sounds.get(i)
                            && !snd.audio_stop_event.is_empty()
                            && inst.sounds_started.remove(&(i as u16))
                        {
                            let src_id = match snd.place.attach {
                                NodeRef::Target => inst.target.unwrap_or(inst.caster),
                                _ => inst.caster,
                            };
                            sound_queue.0.push(AttenuatedSoundEvent::stop_only_for(
                                snd.audio_stop_event.clone(),
                                snd.fade_out_length,
                                Some(src_id),
                            ));
                        }
                    }
                    ActionKind::StopGroup(name) => {
                        // A group stops once. Stopping cancels its fire-rate
                        // timer, but not its timeout, and does not stop its
                        // children.
                        let key = make_lower(&mut scratch.key_buf, &name);
                        if !name.is_empty() && !inst.groups_stopped.contains(key) {
                            inst.groups_stopped.insert(key.to_string());
                            inst.group_fire.retain(|f| !f.0.eq_ignore_ascii_case(&name));
                            if name.eq_ignore_ascii_case(&inst.spec.master_name)
                                && !inst.master_stopped
                            {
                                inst.master_stopped = true;
                                let timeout_pending = inst.spec.master_timeout_authored > 0.0
                                    && inst.spec.master_timeout
                                        == inst.spec.master_timeout_authored
                                    && !inst.master_timed_out;
                                if !timeout_pending {
                                    inst.master_destroy_at = Some(now + 5.0);
                                }
                                let owned_snapshot = inst.owned.clone();
                                commands.queue(move |world: &mut World| {
                                    let mut stack = owned_snapshot;
                                    while let Some(e) = stack.pop() {
                                        if let Ok(mut em) = world.get_entity_mut(e) {
                                            if let Some(mut tm) = em.get_mut::<FxTimedMesh>()
                                                && !tm.stopping
                                                && (tm.fade_out_on_fx_stop
                                                    || tm
                                                        .how_to_stop
                                                        .eq_ignore_ascii_case("FADEOUT"))
                                                && tm.fade_out_secs > 0.005
                                            {
                                                tm.stopping = true;
                                                tm.stop_age = 0.0;
                                            }
                                            if let Some(mut l) = em.get_mut::<FxPointLight>()
                                                && !l.stopping
                                                && l.how_to_stop.eq_ignore_ascii_case("FADEOUT")
                                                && l.fade_out_secs > 0.005
                                            {
                                                l.stopping = true;
                                                l.stop_age = 0.0;
                                            }
                                            if let Some(mut shell) = em.get_mut::<FxDecalShell>()
                                                && !shell.stopping
                                                && shell.how_to_stop.eq_ignore_ascii_case("FADEOUT")
                                                && shell.fade_out_secs > 0.005
                                            {
                                                shell.stopping = true;
                                                shell.stop_age = 0.0;
                                            }
                                            if let Some(ch) = em.get::<Children>() {
                                                stack.extend(ch.iter());
                                            }
                                        }
                                    }
                                });
                            }
                            inst.events.push(FxEvent::Stopped(name));
                        }
                    }
                    ActionKind::StopNode(name) => {
                        let key = make_lower(&mut scratch.key_buf, &name);
                        let hide_on_stop = inst
                            .spec
                            .emitters
                            .iter()
                            .find(|e| e.name.eq_ignore_ascii_case(&name))
                            .map(|e| e.hide_on_stop)
                            .unwrap_or(true);
                        let emitter = inst.node_emitters.remove(key);
                        if let Some(ent) = inst.nodes.remove(key) {
                            if hide_on_stop {
                                commands.queue(move |world: &mut World| {
                                    let mut any_fade = false;
                                    let mut stack = vec![ent];
                                    while let Some(e) = stack.pop() {
                                        if let Ok(mut em) = world.get_entity_mut(e) {
                                            let mut fades = false;
                                            if let Some(mut tm) = em.get_mut::<FxTimedMesh>()
                                                && (tm.fade_out_on_fx_stop
                                                    || tm
                                                        .how_to_stop
                                                        .eq_ignore_ascii_case("FADEOUT"))
                                                && tm.fade_out_secs > 0.005
                                            {
                                                tm.stopping = true;
                                                tm.stop_age = 0.0;
                                                fades = true;
                                            }
                                            if let Some(mut l) = em.get_mut::<FxPointLight>()
                                                && l.how_to_stop.eq_ignore_ascii_case("FADEOUT")
                                                && l.fade_out_secs > 0.005
                                            {
                                                l.stopping = true;
                                                l.stop_age = 0.0;
                                                fades = true;
                                            }
                                            if let Some(mut shell) = em.get_mut::<FxDecalShell>()
                                                && shell.how_to_stop.eq_ignore_ascii_case("FADEOUT")
                                                && shell.fade_out_secs > 0.005
                                            {
                                                shell.stopping = true;
                                                shell.stop_age = 0.0;
                                                fades = true;
                                            }
                                            any_fade |= fades;
                                            if let Some(ch) = em.get::<Children>() {
                                                stack.extend(ch.iter());
                                            }
                                        }
                                    }
                                    if !any_fade {
                                        if let Ok(em) = world.get_entity_mut(ent) {
                                            em.despawn();
                                        }
                                        if let Some(ce) = emitter
                                            && let Ok(ce_em) = world.get_entity_mut(ce)
                                        {
                                            ce_em.despawn();
                                        }
                                    }
                                });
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
                            inst.node_materials.remove(key);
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

/// Stops an effect instance's root group now. The client stops a nested
/// effect this way when the particle that started it dies.
pub(super) fn request_stop(inst: &mut FxInstance) {
    if inst.spec.master_name.is_empty() {
        inst.max_age = inst.age;
        return;
    }
    let name = inst.spec.master_name.clone();
    inst.pending.push(PendingAction {
        fire_at: inst.age,
        kind: ActionKind::StopGroup(name),
    });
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
            extra_targets: Vec::new(),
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
            effect_scale: Vec3::ONE,
            target_bone_override: None,
            target_entity: None,
            weapon_points: None,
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
            spins: Vec::new(),
            transformers: Vec::new(),
            arcs: Vec::new(),
            faders: Vec::new(),
            owned: Vec::new(),
            fx_model_nodes: Vec::new(),
            fx_model_projectors: Vec::new(),
            overrides: FxInstanceOverrides::default(),
        })
        .id()
}

/// Per-frame sound queue cap matching SWTOR's 100-call Wwise `PostEvent` cap.
const FX_SOUND_QUEUE_CAP: usize = 100;

/// Assigns a Wwise-style priority to a queued FX sound event so queue trimming
/// preserves stop events, player/always-play cues, and loud vocal/combat cues
/// ahead of distant low-gain foley.
fn fx_sound_event_priority(ev: &AttenuatedSoundEvent) -> u8 {
    if ev.start_event.is_empty() && !ev.stop_event.is_empty() {
        return 110;
    }
    if ev.always_play {
        return 100;
    }
    if fmt_swtor::acb::classify_bark_name(&ev.start_event).is_some() {
        return 90;
    }
    if !ev.is_3d {
        return 85;
    }
    let gain_bonus = (ev.gain.clamp(0.0, 2.0) * 20.0).round() as u8;
    40u8.saturating_add(gain_bonus).min(80)
}

/// Trims `queue` to at most `max_len` entries by evicting the lowest-priority
/// (and lowest-gain) events instead of FIFO-dropping the oldest events.
fn trim_fx_sound_queue(queue: &mut Vec<AttenuatedSoundEvent>, max_len: usize) {
    while queue.len() > max_len {
        let mut victim_idx = 0usize;
        let mut victim_key = (u8::MAX, f32::INFINITY.to_bits());
        for (i, ev) in queue.iter().enumerate() {
            let key = (fx_sound_event_priority(ev), ev.gain.to_bits());
            if key < victim_key {
                victim_key = key;
                victim_idx = i;
            }
        }
        queue.remove(victim_idx);
    }
}

/// Resolution result for a combat vocal cue against a character's live `.acb`
/// voice bundle before falling back to `.epp` Wwise event strings.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
enum VoiceCueResolution<'a> {
    AcbBark {
        kind: fmt_swtor::acb::CombatBarkKind,
        name: &'a str,
        bytes: &'a [u8],
    },
    WwiseEvent(String),
}

#[allow(dead_code)]
fn resolve_voice_cue_with_acb<'a>(
    acb_table: Option<&'a fmt_swtor::acb::AcbBarkTable<'a>>,
    vc_evt: &str,
    seed: usize,
) -> VoiceCueResolution<'a> {
    if let Some(table) = acb_table
        && let Some(kind) = fmt_swtor::acb::classify_bark_name(vc_evt)
        && let Some(sound) = table.pick(kind, seed)
    {
        return VoiceCueResolution::AcbBark {
            kind,
            name: sound.name,
            bytes: sound.bytes,
        };
    }
    VoiceCueResolution::WwiseEvent(vc_evt.to_string())
}

#[cfg(test)]
mod timer_tests {
    use super::*;

    #[test]
    fn a_repeating_timer_moves_to_the_next_whole_period() {
        // Fired on time: the next deadline is one period later.
        assert!((next_fire(1.0, 1.0, 0.5) - 1.5).abs() < 1e-5);
        // A frame that ran 0.2 s late keeps the timer on its grid.
        assert!((next_fire(1.0, 1.2, 0.5) - 1.5).abs() < 1e-5);
        // A frame that skipped two whole periods fires once and drops them.
        assert!((next_fire(1.0, 2.1, 0.5) - 2.5).abs() < 1e-5);
    }

    #[test]
    fn step_fx_instances_never_forks_shared_resolved_fx_arc() {
        use fmt_swtor::fxspec::StartGate;
        use fmt_swtor::gom::epp::ImplicitVar;
        use swtor_combat_data::fx::{Placement, ResolvedDummy, ResolvedGroup, ResolvedTransformer};

        let mut fx = ResolvedFx {
            name: "test_immutable_spec".into(),
            master_name: "master".into(),
            dynamic_travel_speed: Some(10.0),
            implicit_bindings: vec![
                ("@trDuration".into(), ImplicitVar::ServerTravelTime),
                ("WEAPONCOLOR".into(), ImplicitVar::PrimaryMeleeData),
            ],
            groups: vec![ResolvedGroup {
                name: "master".into(),
                gate: StartGate::default(),
                owner_name: String::new(),
                when_to_start: FxTrigger::OnFxStart,
                start_fx_name: String::new(),
                start_delay: 0.0,
                when_to_stop: FxTrigger::OnFxStop,
                stop_fx_name: String::new(),
                stop_delay: 0.0,
                start_tick: 0,
                stop_tick: 0,
                time_out: 0.0,
                fire_rate: 0.0,
                timer_type: FxTimerType::NeverFire,
                multi_target_mode: Default::default(),
            }],
            dummies: vec![ResolvedDummy {
                spin: None,
                place: Placement::default(),
                name: "dum1".into(),
                gate: StartGate {
                    check_dyn_data: true,
                    conditions: vec![("WEAPONCOLOR".into(), String::new())],
                    bindings: Vec::new(),
                },
                owner_name: "master".into(),
                attach_target: AttachTarget::Caster,
                attach_bone: String::new(),
                attach_to_node: None,
                start_loc: AttachTarget::Caster,
                start_loc_node: None,
                target_node: String::new(),
                target_bone: String::new(),
                speed: 0.0,
                tolerance: 0.0,
                move_speed: [0.0; 3],
                move_mode_none: [false; 3],
                move_modes: [swtor_combat_data::fx::FollowAxisMode::VelocityFollow; 3],
                max_drift_distance: [0.0; 3],
                drift_min: [0.0; 3],
                drift_max: [0.0; 3],
                rotation_mode_none: false,
                rot_modes: [swtor_combat_data::fx::FollowAxisMode::VelocityFollow; 3],
                velocity_curve: None,
                velocity_curves: [None; 3],
                velocity_curve_radius: 0.0,
                velocity_curve_radii: [0.0; 3],
                rotation_speed: 0.0,
                offset: [0.0; 3],
                rotation: [0.0; 3],
                scale: [1.0; 3],
                facing: false,
                when_to_start: FxTrigger::OnFxStart,
                start_fx_name: "master".into(),
                start_delay: 0.0,
                when_to_stop: FxTrigger::Never,
                stop_fx_name: String::new(),
                stop_delay: 0.0,
                start_tick: 0,
                stop_tick: 0,
            }],
            transformers: vec![ResolvedTransformer {
                name: "tr1".into(),
                gate: StartGate {
                    check_dyn_data: true,
                    conditions: Vec::new(),
                    bindings: vec![("@trDuration".into(), "_trDuration".into())],
                },
                owner_name: "master".into(),
                asset_name: "dum1".into(),
                when_to_start: FxTrigger::OnFxStart,
                start_fx_name: "dum1".into(),
                start_delay: 0.0,
                tr_delay: 0.0,
                duration: 99.0,
                repeat_count: 1,
                reverse: false,
                forward_curve: swtor_combat_data::fx::TransformCurve::Linear,
                reverse_curve: None,
                pos_curves: None,
                rot_curves: None,
                scale_curves: None,
                rev_pos_curves: None,
                rev_rot_curves: None,
                rev_scale_curves: None,
                ignore_position: true,
                use_offset_position: false,
                start_position: [0.0; 3],
                target_position: [0.0; 3],
                offset_position: [0.0; 3],
                ignore_rotation: true,
                use_offset_rotation: false,
                start_rotation: [0.0; 3],
                target_rotation: [0.0; 3],
                offset_rotation: [0.0; 3],
                ignore_scale: true,
                use_offset_scale: false,
                start_scale: [1.0; 3],
                target_scale: [1.0; 3],
                offset_scale: [1.0; 3],
                start_loc: String::new(),
                start_loc_bone: String::new(),
                target_loc: String::new(),
                target_loc_bone: String::new(),
            }],
            ..Default::default()
        };
        fx.master_timeout = 10.0;
        fx.master_timeout_authored = 10.0;

        let shared_spec = Arc::new(fx);
        let caller_ref = Arc::clone(&shared_spec);
        let orig_ptr = Arc::as_ptr(&shared_spec);

        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(bevy::transform::StaticTransformOptimizations::default());
        world.insert_resource(FxTextureCache::default());
        world.insert_resource(crate::fx_budget::FxRelevanceBudget::default());
        world.insert_resource(crate::projectile_oracle::ProjectileOracle::default());
        world.insert_resource(crate::blaster::BlasterBatchSystem::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.insert_resource(Assets::<SoftParticleMaterial>::default());
        world.insert_resource(Assets::<ProjectorDecalMaterial>::default());
        world.insert_resource(Assets::<crate::distortion::DistortionMaterial>::default());
        world.insert_resource(FxSoundQueue::default());
        world.insert_resource(Assets::<Image>::default());

        // Caster and target placed 10 m apart -> live_travel = 10 / 10 = 1.0 s.
        world.spawn((
            FxId(EntityId(1)),
            GlobalTransform::from_translation(Vec3::ZERO),
        ));
        world.spawn((
            FxId(EntityId(2)),
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, 10.0)),
        ));

        let inst_ent = world
            .spawn(FxInstance {
                spec: Arc::clone(&shared_spec),
                owner_caster: EntityId(1),
                caster: EntityId(1),
                target: Some(EntityId(2)),
                extra_targets: Vec::new(),
                ability: AbilityId(1),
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
                implicit_applied: false,
                lost_target_fired: false,
                max_age: f32::INFINITY,
                effect_scale: Vec3::ONE,
                target_bone_override: None,
                target_entity: None,
                weapon_points: None,
                caster_bone_override: None,
                carrier: None,
                carrier_flight: None,
                launch: None,
                spawn_world: HashMap::new(),
                node_emitters: HashMap::new(),
                nodes: HashMap::new(),
                node_materials: HashMap::new(),
                fired: HashSet::new(),
                group_names: build_group_names(&shared_spec),
                events: vec![FxEvent::FxStart, FxEvent::Started("master".into())],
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
                spins: Vec::new(),
                transformers: Vec::new(),
                arcs: Vec::new(),
                faders: Vec::new(),
                owned: Vec::new(),
                fx_model_nodes: Vec::new(),
                fx_model_projectors: Vec::new(),
                overrides: FxInstanceOverrides::default(),
            })
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(step_fx_instances);

        for _ in 0..4 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
            schedule.run(&mut world);

            let inst = world.get::<FxInstance>(inst_ent).expect("instance alive");
            assert_eq!(
                Arc::as_ptr(&inst.spec),
                orig_ptr,
                "inst.spec pointer forked away from original Arc"
            );
            assert_eq!(
                Arc::strong_count(&caller_ref),
                3,
                "Arc::strong_count changed across step_fx_instances"
            );
        }

        let inst = world.get::<FxInstance>(inst_ent).expect("instance alive");
        assert!(inst.implicit_applied);
        assert!(
            inst.nodes.contains_key("dum1"),
            "gated dummy did not start with runtime WEAPONCOLOR condition"
        );
        assert_eq!(
            inst.transformers.len(),
            1,
            "transformer tr1 did not start on dum1"
        );
        assert!(
            (inst.transformers[0].tr.duration - 1.0).abs() < 1e-4,
            "expected overridden transformer duration 1.0, got {}",
            inst.transformers[0].tr.duration
        );
        assert!(
            (shared_spec.transformers[0].duration - 99.0).abs() < 1e-4,
            "shared ResolvedFx was mutated!"
        );
    }

    #[test]
    fn a_node_is_where_its_transformer_starts_in_the_same_frame() {
        use fmt_swtor::fxspec::StartGate;
        use swtor_combat_data::fx::TransformCurve;

        let mut world = World::new();
        let effect = world
            .spawn(viewer_bodies::fx::PendingFxSpawn {
                spec: Arc::new(ResolvedFx::default()),
                caster: EntityId(1),
                target: None,
                ability: AbilityId(0),
                ground_pos: None,
                anchor_override: None,
                target_entity: None,
                takes_caster_scale: false,
                is_weapon: true,
            })
            .id();
        let mut schedule = Schedule::default();
        schedule.add_systems(materialize_pending_fx_spawns);
        schedule.run(&mut world);
        let node = world.spawn(Transform::from_xyz(0.0, 0.0, 0.29)).id();
        // A blade that is out and slides back into its hilt.
        let tr = ResolvedTransformer {
            name: "turn_off".into(),
            gate: StartGate::default(),
            owner_name: String::new(),
            asset_name: "blade".into(),
            when_to_start: FxTrigger::OnFxStart,
            start_fx_name: String::new(),
            start_delay: 0.0,
            tr_delay: 0.0,
            duration: 0.25,
            repeat_count: 1,
            reverse: false,
            forward_curve: TransformCurve::Linear,
            reverse_curve: None,
            pos_curves: None,
            rot_curves: None,
            scale_curves: None,
            rev_pos_curves: None,
            rev_rot_curves: None,
            rev_scale_curves: None,
            ignore_position: false,
            use_offset_position: false,
            start_position: [0.0, 0.0, -0.29],
            target_position: [0.0; 3],
            offset_position: [0.0; 3],
            ignore_rotation: true,
            use_offset_rotation: false,
            start_rotation: [0.0; 3],
            target_rotation: [0.0; 3],
            offset_rotation: [0.0; 3],
            ignore_scale: true,
            use_offset_scale: false,
            start_scale: [1.0; 3],
            target_scale: [1.0; 3],
            offset_scale: [1.0; 3],
            start_loc: String::new(),
            start_loc_bone: String::new(),
            target_loc: String::new(),
            target_loc_bone: String::new(),
        };
        let mut inst = world.get_mut::<FxInstance>(effect).unwrap();
        inst.transformers.push(ActiveTransformer {
            entity: node,
            tr,
            age: 0.0,
            last_cycle: 0,
            base_pos: Vec3::ZERO,
            base_rot: Quat::IDENTITY,
            base_scale: Vec3::ONE,
            initialized: false,
        });
        start_transformer(&mut world, effect, node);
        let at = world.get::<Transform>(node).unwrap().translation;
        assert!(at.length() < 1e-5, "{at}");
        // The place the node was put at is still what the slide adds to.
        let inst = world.get::<FxInstance>(effect).unwrap();
        assert_eq!(inst.transformers[0].base_pos, Vec3::new(0.0, 0.0, 0.29));
    }

    #[test]
    fn step_fx_instances_destroys_orphaned_target_entity_fx() {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(bevy::transform::StaticTransformOptimizations::default());
        world.insert_resource(FxTextureCache::default());
        world.insert_resource(crate::fx_budget::FxRelevanceBudget::default());
        world.insert_resource(crate::projectile_oracle::ProjectileOracle::default());
        world.insert_resource(crate::blaster::BlasterBatchSystem::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.insert_resource(Assets::<SoftParticleMaterial>::default());
        world.insert_resource(Assets::<ProjectorDecalMaterial>::default());
        world.insert_resource(Assets::<crate::distortion::DistortionMaterial>::default());
        world.insert_resource(FxSoundQueue::default());
        world.insert_resource(Assets::<Image>::default());

        let anchor = world.spawn(GlobalTransform::IDENTITY).id();
        let spec = Arc::new(ResolvedFx::default());
        let inst_ent = world
            .spawn(FxInstance {
                spec: Arc::clone(&spec),
                owner_caster: EntityId(1),
                caster: EntityId(1),
                target: Some(EntityId(1)),
                extra_targets: Vec::new(),
                ability: AbilityId(0),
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
                effect_scale: Vec3::ONE,
                target_bone_override: None,
                target_entity: Some(anchor),
                weapon_points: None,
                caster_bone_override: None,
                carrier: None,
                carrier_flight: None,
                launch: None,
                spawn_world: HashMap::new(),
                node_emitters: HashMap::new(),
                nodes: HashMap::new(),
                node_materials: HashMap::new(),
                fired: HashSet::new(),
                group_names: Vec::new(),
                events: Vec::new(),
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
                spins: Vec::new(),
                transformers: Vec::new(),
                arcs: Vec::new(),
                faders: Vec::new(),
                owned: Vec::new(),
                fx_model_nodes: Vec::new(),
                fx_model_projectors: Vec::new(),
                overrides: FxInstanceOverrides::default(),
            })
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(step_fx_instances);

        for _ in 0..2 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
            schedule.run(&mut world);
            assert!(
                world.get::<FxInstance>(inst_ent).is_some(),
                "instance must stay alive while anchor exists"
            );
        }

        world.entity_mut(anchor).despawn();
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
        schedule.run(&mut world);

        assert!(
            world.get::<FxInstance>(inst_ent).is_none(),
            "orphaned target_entity FxInstance must be despawned"
        );
    }

    #[test]
    fn models_in_fx_only_gathers_all_models_tracks_world_to_proj_and_samples_angles() {
        use fmt_swtor::fxspec::{Curve, CurveLoopMode, Interp, Keyframe, StartGate};
        use swtor_combat_data::fx::{Placement, ResolvedModel, ResolvedProjector};

        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(bevy::transform::StaticTransformOptimizations::default());
        world.insert_resource(FxTextureCache::default());
        world.insert_resource(crate::fx_budget::FxRelevanceBudget::default());
        world.insert_resource(crate::projectile_oracle::ProjectileOracle::default());
        world.insert_resource(crate::blaster::BlasterBatchSystem::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.insert_resource(Assets::<SoftParticleMaterial>::default());
        world.insert_resource(Assets::<ProjectorDecalMaterial>::default());
        world.insert_resource(Assets::<crate::distortion::DistortionMaterial>::default());
        world.insert_resource(FxSoundQueue::default());
        world.insert_resource(Assets::<Image>::default());

        // Populate texture & model caches with synthetic assets so no SWTOR install is required.
        let tex = world.resource_mut::<Assets<Image>>().add(Image::default());
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
        {
            let mut cache = world.resource_mut::<FxTextureCache>();
            cache.by_key.insert(
                ("/resources/art/fx/test_proj.dds".to_string(), 0),
                Some(tex),
            );
            cache.models.insert(
                "/resources/art/fx/test_sphere.gr2".to_string(),
                Some(vec![("mat0".to_string(), mesh)]),
            );
        }

        let caster_ent = world
            .spawn((
                FxId(EntityId(10)),
                Transform::from_translation(Vec3::new(1.0, 0.0, 0.0)),
                GlobalTransform::from_translation(Vec3::new(1.0, 0.0, 0.0)),
            ))
            .id();

        let make_model = |name: &str, delay: f32| ResolvedModel {
            place: Placement {
                attach: NodeRef::Caster,
                scale: [1.0; 3],
                ..Default::default()
            },
            gate: StartGate::default(),
            name: name.into(),
            owner_name: String::new(),
            resource: "/resources/art/fx/test_sphere.gr2".into(),
            diffuse_texture: Some("/resources/art/fx/fx_transparent_d.dds".into()),
            mask_texture: None,
            tint: [1.0; 4],
            uv_scroll: [0.0; 2],
            blend: swtor_combat_data::fx::ModelBlend::Additive,
            materials: Vec::new(),
            attach_target: AttachTarget::Caster,
            attach_bone: String::new(),
            attach_to_node: None,
            when_to_start: FxTrigger::OnFxStart,
            start_fx_name: String::new(),
            when_to_stop: FxTrigger::Never,
            stop_fx_name: String::new(),
            start_delay: delay,
            stop_delay: 0.0,
            start_tick: 0,
            stop_tick: 0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_out_on_fx_stop: false,
            how_to_start: String::new(),
            how_to_stop: String::new(),
            fade_in_curve: swtor_combat_data::fx::TransformCurve::Linear,
            fade_out_curve: swtor_combat_data::fx::TransformCurve::Linear,
            duration: f32::INFINITY,
            offset: [0.0; 3],
            local_offset: [0.0; 3],
            rotation: [0.0; 3],
            local_rotation: [0.0; 3],
            scale: [1.0; 3],
            offset_scale_influence: 1.0,
            uniform_offset_scale: false,
            use_body_type_scale: false,
            use_group_scale: false,
            use_hue: false,
            ignore_external_projectors: false,
            facing: false,
            cast_shadows: false,
            critical: true,
            color: None,
            transformer: None,
            arc: None,
        };

        let angle_curve = Curve {
            keys: vec![
                Keyframe {
                    t: 0.0,
                    value: 0.0,
                    interp: Interp::Linear,
                },
                Keyframe {
                    t: 1.0,
                    value: 90.0,
                    interp: Interp::Linear,
                },
            ],
            loop_mode: CurveLoopMode::Once,
            cycle_duration: Some(1.0),
        };

        let fx = Arc::new(ResolvedFx {
            name: "test_barrier".into(),
            master_name: "grp".into(),
            master_critical: true,
            // Model 0 starts at 0.0 (with projector), Model 1 starts at 0.05 (after projector),
            // Model 2 is an unattached sibling model node also starting at 0.0.
            models: vec![
                make_model("geo_sphere", 0.0),
                make_model("late_model", 0.05),
                make_model("other_model", 0.0),
            ],
            projectors: vec![ResolvedProjector {
                place: Placement {
                    attach: NodeRef::Node("geo_sphere".into()),
                    scale: [0.3; 3],
                    ..Default::default()
                },
                gate: StartGate::default(),
                name: "proj_barrier".into(),
                owner_name: "grp".into(),
                texture: Some("/resources/art/fx/test_proj.dds".into()),
                hue_ramp: None,
                hue_stops: None,
                use_hue: false,
                use_hueing: false,
                use_external_hue: false,
                fresnel_edge: None,
                fresnel_facing: None,
                falloff_angle_start: angle_curve,
                falloff_angle_stop: Curve::constant(180.0),
                project_on_models_in_fx_only: true,
                project_on_characters: false,
                project_on_caster: false,
                project_on_objects: false,
                project_on_heightmaps: false,
                attach_target: AttachTarget::Caster,
                attach_bone: String::new(),
                attach_to_node: Some("geo_sphere".into()),
                when_to_start: FxTrigger::OnFxStart,
                start_fx_name: String::new(),
                when_to_stop: FxTrigger::Never,
                stop_fx_name: String::new(),
                start_delay: 0.0,
                stop_delay: 0.0,
                start_tick: 0,
                stop_tick: 0,
                duration: 1.0,
                offset: [0.0; 3],
                local_offset: [0.0; 3],
                rotation: [0.0; 3],
                local_rotation: [0.0; 3],
                scale: [3.0; 3],
                animated_position: None,
                animated_scale: None,
                animated_rotation: None,
                animated_full_rotation_deg: None,
                fade_in: None,
                fade_out: Some(Curve::constant(0.5)),
                color: Curve::constant([1.0; 4]),
                color_intensity: Curve::constant(1.0),
                additive: true,
                projection_shape: "STATICCUBE_PLANAR".into(),
                projection_type: "ADD".into(),
                how_to_start: "NORMAL".into(),
                how_to_stop: "FADEOUT".into(),
                u_scroll: 0.0,
                v_scroll: 0.0,
                u_tile: 1.0,
                v_tile: 1.0,
                project_on_world: false,
                project_two_sided: true,
                project_on_speed_tree: false,
                project_on_water: false,
                transformer: None,
                layer1: None,
            }],
            ..Default::default()
        });

        let inst_ent = world
            .spawn(FxInstance {
                spec: Arc::clone(&fx),
                owner_caster: EntityId(10),
                caster: EntityId(10),
                target: Some(EntityId(10)),
                extra_targets: Vec::new(),
                ability: AbilityId(1),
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
                effect_scale: Vec3::ONE,
                target_bone_override: None,
                target_entity: None,
                weapon_points: None,
                caster_bone_override: None,
                carrier: None,
                carrier_flight: None,
                launch: None,
                spawn_world: HashMap::new(),
                node_emitters: HashMap::new(),
                nodes: HashMap::new(),
                node_materials: HashMap::new(),
                fired: HashSet::new(),
                group_names: Vec::new(),
                events: vec![FxEvent::FxStart],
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
                spins: Vec::new(),
                transformers: Vec::new(),
                arcs: Vec::new(),
                faders: Vec::new(),
                owned: Vec::new(),
                fx_model_nodes: Vec::new(),
                fx_model_projectors: Vec::new(),
                overrides: FxInstanceOverrides::default(),
            })
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                bevy::transform::systems::mark_dirty_trees,
                bevy::transform::systems::sync_simple_transforms,
                bevy::transform::systems::propagate_parent_transforms,
                step_fx_instances,
                step_decal_shells,
                step_projector_fresnel,
            )
                .chain(),
        );

        // Frame 0: geo_sphere + other_model + proj_barrier spawn; overlays created in same frame!
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.02));
        schedule.run(&mut world);

        let proj_ent = *world
            .get::<FxInstance>(inst_ent)
            .unwrap()
            .nodes
            .get("proj_barrier")
            .expect("proj_barrier registered in inst.nodes");
        assert!(
            world.get::<Transform>(proj_ent).is_some(),
            "projector controller node must have a Transform"
        );
        let shell_count_f0 = world.get::<FxDecalShell>(proj_ent).unwrap().overlays.len();
        assert_eq!(
            shell_count_f0, 2,
            "expected overlays on both geo_sphere and other_model on frame 0"
        );

        // Move caster to (10, 0, 0) and step past 0.05s so late_model spawns too.
        world.get_mut::<Transform>(caster_ent).unwrap().translation = Vec3::new(10.0, 0.0, 0.0);
        for _ in 0..5 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.02));
            schedule.run(&mut world);
        }

        let shell_count_later = world.get::<FxDecalShell>(proj_ent).unwrap().overlays.len();
        assert_eq!(
            shell_count_later, 3,
            "expected late_model spawned after StartProjector to receive an overlay too"
        );

        let mat_handle = world
            .get::<FxDecalShell>(proj_ent)
            .unwrap()
            .material
            .clone();
        let mat = world
            .resource::<Assets<ProjectorDecalMaterial>>()
            .get(&mat_handle)
            .unwrap();
        // Live world_to_proj maps caster's moved world position (10, 0, 0) to local (0, 0, 0).
        let local_at_caster = mat
            .extension
            .world_to_proj
            .transform_point3(Vec3::new(10.0, 0.0, 0.0));
        assert!(
            local_at_caster.length() < 1e-4,
            "world_to_proj did not track caster movement: local_at_caster={local_at_caster:?}"
        );
        // Curve sampled falloff_angle_start > 0 deg -> cos(start) < 1.0.
        assert!(
            mat.extension.angle0.y < 0.999,
            "angle0.y did not advance along curve: {:?}",
            mat.extension.angle0
        );

        // StopGroup("grp") sets FxDecalShell::stopping = true.
        world
            .get_mut::<FxInstance>(inst_ent)
            .unwrap()
            .pending
            .push(PendingAction {
                fire_at: 0.0,
                kind: ActionKind::StopGroup("grp".into()),
            });
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.02));
        schedule.run(&mut world);
        assert!(
            world.get::<FxDecalShell>(proj_ent).unwrap().stopping,
            "StopGroup must trigger FADEOUT on FxDecalShell"
        );
    }

    #[test]
    fn models_in_fx_only_tracks_parent_scale_animated_rotation_and_layer1_linear_color() {
        use fmt_swtor::fxspec::{Curve, CurveLoopMode, Interp, Keyframe, StartGate};
        use swtor_combat_data::fx::{
            Placement, ResolvedModel, ResolvedProjector, ResolvedProjectorLayer,
        };

        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(bevy::transform::StaticTransformOptimizations::default());
        world.insert_resource(FxTextureCache::default());
        world.insert_resource(crate::fx_budget::FxRelevanceBudget::default());
        world.insert_resource(crate::projectile_oracle::ProjectileOracle::default());
        world.insert_resource(crate::blaster::BlasterBatchSystem::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.insert_resource(Assets::<SoftParticleMaterial>::default());
        world.insert_resource(Assets::<ProjectorDecalMaterial>::default());
        world.insert_resource(Assets::<crate::distortion::DistortionMaterial>::default());
        world.insert_resource(FxSoundQueue::default());
        world.insert_resource(Assets::<Image>::default());

        let tex0 = world.resource_mut::<Assets<Image>>().add(Image::default());
        let tex1 = world.resource_mut::<Assets<Image>>().add(Image::default());
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
        {
            let mut cache = world.resource_mut::<FxTextureCache>();
            cache
                .by_key
                .insert(("/resources/art/fx/test_l0.dds".to_string(), 0), Some(tex0));
            cache
                .by_key
                .insert(("/resources/art/fx/test_l1.dds".to_string(), 0), Some(tex1));
            cache.models.insert(
                "/resources/art/fx/test_sphere.gr2".to_string(),
                Some(vec![("mat0".to_string(), mesh)]),
            );
        }

        world.spawn((
            FxId(EntityId(20)),
            Transform::IDENTITY,
            GlobalTransform::IDENTITY,
        ));

        let full_rot_curve = Curve {
            keys: vec![
                Keyframe {
                    t: 0.0,
                    value: [0.0, 0.0, 0.0],
                    interp: Interp::Linear,
                },
                Keyframe {
                    t: 1.0,
                    value: [0.0, 90.0, 0.0],
                    interp: Interp::Linear,
                },
            ],
            loop_mode: CurveLoopMode::Loop,
            cycle_duration: Some(1.0),
        };
        let layer1_srgb = [0.5, 0.25, 0.75, 0.8];

        let fx = Arc::new(ResolvedFx {
            name: "test_scaled_barrier".into(),
            master_name: "grp".into(),
            master_critical: true,
            models: vec![ResolvedModel {
                place: Placement {
                    attach: NodeRef::Caster,
                    scale: [1.3, 1.3, 1.3],
                    ..Default::default()
                },
                gate: StartGate::default(),
                name: "geo_sphere".into(),
                owner_name: String::new(),
                resource: "/resources/art/fx/test_sphere.gr2".into(),
                diffuse_texture: Some("/resources/art/fx/fx_transparent_d.dds".into()),
                mask_texture: None,
                tint: [1.0; 4],
                uv_scroll: [0.0; 2],
                blend: swtor_combat_data::fx::ModelBlend::Additive,
                materials: Vec::new(),
                attach_target: AttachTarget::Caster,
                attach_bone: String::new(),
                attach_to_node: None,
                when_to_start: FxTrigger::OnFxStart,
                start_fx_name: String::new(),
                when_to_stop: FxTrigger::Never,
                stop_fx_name: String::new(),
                start_delay: 0.0,
                stop_delay: 0.0,
                start_tick: 0,
                stop_tick: 0,
                fade_in: 0.0,
                fade_out: 0.0,
                fade_out_on_fx_stop: false,
                how_to_start: String::new(),
                how_to_stop: String::new(),
                fade_in_curve: swtor_combat_data::fx::TransformCurve::Linear,
                fade_out_curve: swtor_combat_data::fx::TransformCurve::Linear,
                duration: f32::INFINITY,
                offset: [0.0; 3],
                local_offset: [0.0; 3],
                rotation: [0.0; 3],
                local_rotation: [0.0; 3],
                scale: [1.3; 3],
                offset_scale_influence: 1.0,
                uniform_offset_scale: false,
                use_body_type_scale: false,
                use_group_scale: false,
                use_hue: false,
                ignore_external_projectors: false,
                facing: false,
                cast_shadows: false,
                critical: true,
                color: None,
                transformer: None,
                arc: None,
            }],
            projectors: vec![ResolvedProjector {
                place: Placement {
                    attach: NodeRef::Node("geo_sphere".into()),
                    scale: [0.3; 3],
                    ..Default::default()
                },
                gate: StartGate::default(),
                name: "proj_barrier".into(),
                owner_name: "grp".into(),
                texture: Some("/resources/art/fx/test_l0.dds".into()),
                hue_ramp: None,
                hue_stops: None,
                use_hue: false,
                use_hueing: false,
                use_external_hue: false,
                fresnel_edge: None,
                fresnel_facing: None,
                falloff_angle_start: Curve::constant(180.0),
                falloff_angle_stop: Curve::constant(180.0),
                project_on_models_in_fx_only: true,
                project_on_characters: false,
                project_on_caster: false,
                project_on_objects: false,
                project_on_heightmaps: false,
                attach_target: AttachTarget::Caster,
                attach_bone: String::new(),
                attach_to_node: Some("geo_sphere".into()),
                when_to_start: FxTrigger::OnFxStart,
                start_fx_name: String::new(),
                when_to_stop: FxTrigger::Never,
                stop_fx_name: String::new(),
                start_delay: 0.0,
                stop_delay: 0.0,
                start_tick: 0,
                stop_tick: 0,
                duration: f32::INFINITY,
                offset: [0.0; 3],
                local_offset: [0.0; 3],
                rotation: [0.0; 3],
                local_rotation: [0.0; 3],
                scale: [3.0; 3],
                animated_position: None,
                animated_scale: None,
                animated_rotation: None,
                animated_full_rotation_deg: Some(full_rot_curve),
                fade_in: None,
                fade_out: Some(Curve::constant(0.5)),
                color: Curve::constant(layer1_srgb),
                color_intensity: Curve::constant(1.0),
                additive: false,
                projection_shape: "STATICCUBE_PLANAR".into(),
                projection_type: "ALPHABLEND".into(),
                how_to_start: "NORMAL".into(),
                how_to_stop: "FADEOUT".into(),
                u_scroll: 0.0,
                v_scroll: 0.0,
                u_tile: 1.0,
                v_tile: 1.0,
                project_on_world: false,
                project_two_sided: true,
                project_on_speed_tree: false,
                project_on_water: false,
                transformer: None,
                layer1: Some(ResolvedProjectorLayer {
                    texture: Some("/resources/art/fx/test_l1.dds".into()),
                    hue_ramp: None,
                    hue_stops: None,
                    use_hueing: false,
                    use_external_hue: false,
                    fresnel_edge: None,
                    fresnel_facing: None,
                    falloff_angle_start: Curve::constant(180.0),
                    falloff_angle_stop: Curve::constant(180.0),
                    animated_position: None,
                    animated_scale: None,
                    animated_rotation: None,
                    animated_full_rotation_deg: None,
                    color: Curve::constant(layer1_srgb),
                    color_intensity: Curve::constant(1.0),
                    additive: false,
                    blend_mode: 1,
                    u_scroll: 0.0,
                    v_scroll: 0.0,
                    u_tile: 1.0,
                    v_tile: 1.0,
                }),
            }],
            ..Default::default()
        });

        let inst_ent = world
            .spawn(FxInstance {
                spec: Arc::clone(&fx),
                owner_caster: EntityId(20),
                caster: EntityId(20),
                target: Some(EntityId(20)),
                extra_targets: Vec::new(),
                ability: AbilityId(1),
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
                effect_scale: Vec3::ONE,
                target_bone_override: None,
                target_entity: None,
                weapon_points: None,
                caster_bone_override: None,
                carrier: None,
                carrier_flight: None,
                launch: None,
                spawn_world: HashMap::new(),
                node_emitters: HashMap::new(),
                nodes: HashMap::new(),
                node_materials: HashMap::new(),
                fired: HashSet::new(),
                group_names: Vec::new(),
                events: vec![FxEvent::FxStart],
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
                spins: Vec::new(),
                transformers: Vec::new(),
                arcs: Vec::new(),
                faders: Vec::new(),
                owned: Vec::new(),
                fx_model_nodes: Vec::new(),
                fx_model_projectors: Vec::new(),
                overrides: FxInstanceOverrides::default(),
            })
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                step_fx_instances,
                super::super::step::step_fx,
                bevy::transform::systems::mark_dirty_trees,
                bevy::transform::systems::sync_simple_transforms,
                bevy::transform::systems::propagate_parent_transforms,
                step_decal_shells,
                step_projector_fresnel,
            )
                .chain(),
        );

        // Advance past 0.5s (45 deg yaw) in two steps so world_to_proj tracks live scale & rot.
        for _ in 0..2 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.25));
            schedule.run(&mut world);
        }

        let proj_ent = *world
            .get::<FxInstance>(inst_ent)
            .unwrap()
            .nodes
            .get("proj_barrier")
            .unwrap();
        let mat_handle = world
            .get::<FxDecalShell>(proj_ent)
            .unwrap()
            .material
            .clone();
        let mat = world
            .resource::<Assets<ProjectorDecalMaterial>>()
            .get(&mat_handle)
            .unwrap();

        // Layer 0 (`StandardMaterial::base_color.to_linear()`) and Layer 1 (`layer1_color`) match in linear RGB.
        let l0_lin = mat.base.base_color.to_linear();
        let l0_vec = Vec4::new(l0_lin.red, l0_lin.green, l0_lin.blue, l0_lin.alpha);
        assert!(
            (mat.extension.layer1_color - l0_vec).length() < 1e-4,
            "layer1_color {:?} must match Layer 0 linear RGB {:?}",
            mat.extension.layer1_color,
            l0_vec
        );

        // Parent geo_sphere scale (1.3) * projector half-extent (1.5) = 1.95:
        // a world point at (1.95, 0, 0) rotated 45 deg around Y sits at distance 1.95 -> |local| = 1.0.
        let p_local = mat
            .extension
            .world_to_proj
            .transform_point3(Vec3::new(1.95, 0.0, 0.0));
        assert!(
            (p_local.x.abs() - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.03
                && (p_local.z.abs() - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.03,
            "expected rotated & scaled (1.3 * 1.5 = 1.95) local coords (~0.707, 0, ~0.707), got {p_local:?}"
        );
    }

    #[test]
    fn stop_group_fades_out_non_models_in_fx_only_projector_with_how_to_stop_fadeout() {
        use fmt_swtor::fxspec::{Curve, StartGate};
        use swtor_combat_data::fx::{Placement, ResolvedProjector};

        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(bevy::transform::StaticTransformOptimizations::default());
        world.insert_resource(FxTextureCache::default());
        world.insert_resource(crate::fx_budget::FxRelevanceBudget::default());
        world.insert_resource(crate::projectile_oracle::ProjectileOracle::default());
        world.insert_resource(crate::blaster::BlasterBatchSystem::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.insert_resource(Assets::<SoftParticleMaterial>::default());
        world.insert_resource(Assets::<ProjectorDecalMaterial>::default());
        world.insert_resource(Assets::<crate::distortion::DistortionMaterial>::default());
        world.insert_resource(FxSoundQueue::default());
        world.insert_resource(Assets::<Image>::default());

        let tex = world.resource_mut::<Assets<Image>>().add(Image::default());
        world.resource_mut::<FxTextureCache>().by_key.insert(
            ("/resources/art/fx/test_ground.dds".to_string(), 0),
            Some(tex),
        );
        world.spawn((
            FxId(EntityId(30)),
            Transform::IDENTITY,
            GlobalTransform::IDENTITY,
        ));

        let fx = Arc::new(ResolvedFx {
            name: "test_ground_fade".into(),
            master_name: "grp".into(),
            master_critical: true,
            projectors: vec![ResolvedProjector {
                place: Placement {
                    attach: NodeRef::Caster,
                    ..Default::default()
                },
                gate: StartGate::default(),
                name: "ground_proj".into(),
                owner_name: "grp".into(),
                texture: Some("/resources/art/fx/test_ground.dds".into()),
                hue_ramp: None,
                hue_stops: None,
                use_hue: false,
                use_hueing: false,
                use_external_hue: false,
                fresnel_edge: None,
                fresnel_facing: None,
                falloff_angle_start: Curve::constant(180.0),
                falloff_angle_stop: Curve::constant(180.0),
                project_on_models_in_fx_only: false,
                project_on_characters: false,
                project_on_caster: false,
                project_on_objects: true,
                project_on_heightmaps: true,
                attach_target: AttachTarget::Caster,
                attach_bone: String::new(),
                attach_to_node: None,
                when_to_start: FxTrigger::OnFxStart,
                start_fx_name: String::new(),
                when_to_stop: FxTrigger::Never,
                stop_fx_name: String::new(),
                start_delay: 0.0,
                stop_delay: 0.0,
                start_tick: 0,
                stop_tick: 0,
                duration: f32::INFINITY,
                offset: [0.0; 3],
                local_offset: [0.0; 3],
                rotation: [0.0; 3],
                local_rotation: [0.0; 3],
                scale: [2.0; 3],
                animated_position: None,
                animated_scale: None,
                animated_rotation: None,
                animated_full_rotation_deg: None,
                fade_in: None,
                fade_out: Some(Curve::constant(0.4)),
                color: Curve::constant([1.0; 4]),
                color_intensity: Curve::constant(1.0),
                additive: true,
                projection_shape: "PLANAR".into(),
                projection_type: "ADDITIVE".into(),
                how_to_start: "NORMAL".into(),
                how_to_stop: "FADEOUT".into(),
                u_scroll: 0.0,
                v_scroll: 0.0,
                u_tile: 1.0,
                v_tile: 1.0,
                project_on_world: true,
                project_two_sided: false,
                project_on_speed_tree: false,
                project_on_water: false,
                transformer: None,
                layer1: None,
            }],
            ..Default::default()
        });

        let inst_ent = world
            .spawn(FxInstance {
                spec: Arc::clone(&fx),
                owner_caster: EntityId(30),
                caster: EntityId(30),
                target: Some(EntityId(30)),
                extra_targets: Vec::new(),
                ability: AbilityId(1),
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
                effect_scale: Vec3::ONE,
                target_bone_override: None,
                target_entity: None,
                weapon_points: None,
                caster_bone_override: None,
                carrier: None,
                carrier_flight: None,
                launch: None,
                spawn_world: HashMap::new(),
                node_emitters: HashMap::new(),
                nodes: HashMap::new(),
                node_materials: HashMap::new(),
                fired: HashSet::new(),
                group_names: Vec::new(),
                events: vec![FxEvent::FxStart],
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
                spins: Vec::new(),
                transformers: Vec::new(),
                arcs: Vec::new(),
                faders: Vec::new(),
                owned: Vec::new(),
                fx_model_nodes: Vec::new(),
                fx_model_projectors: Vec::new(),
                overrides: FxInstanceOverrides::default(),
            })
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(step_fx_instances);

        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.02));
        schedule.run(&mut world);

        world
            .get_mut::<FxInstance>(inst_ent)
            .unwrap()
            .pending
            .push(PendingAction {
                fire_at: 0.0,
                kind: ActionKind::StopGroup("grp".into()),
            });
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.02));
        schedule.run(&mut world);

        let mut q = world.query::<&FxTimedMesh>();
        let tms: Vec<_> = q.iter(&world).collect();
        assert!(!tms.is_empty(), "expected ground projector FxTimedMesh");
        assert!(
            tms.iter().all(|tm| tm.stopping),
            "StopGroup must set stopping = true on FADEOUT FxTimedMesh projectors"
        );
    }

    #[test]
    fn fx_sound_queue_trims_by_priority_not_fifo() {
        let mut queue = Vec::new();
        // Push a high-priority always_play player cue first (oldest).
        queue.push(AttenuatedSoundEvent {
            start_event: "Play_ability_player_slash".into(),
            stop_event: String::new(),
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            is_3d: false,
            world_pos: None,
            source_entity: None,
            min_distance: 8.0,
            max_distance: 45.0,
            cutoff_distance: 55.0,
            volume_outside_cones: 1.0,
            delay: 0.0,
            always_play: true,
            owner: None,
        });
        // Push a stop-only cue second.
        queue.push(AttenuatedSoundEvent::stop_only("Stop_loop".into(), 0.2));
        // Flood with 120 low-gain 3D foley cues.
        for i in 0..120 {
            queue.push(AttenuatedSoundEvent {
                start_event: format!("Play_distant_foley_{i}"),
                stop_event: String::new(),
                gain: 0.15,
                fade_in: 0.0,
                fade_out: 0.0,
                is_3d: true,
                world_pos: Some(Vec3::new(30.0, 0.0, 0.0)),
                source_entity: None,
                min_distance: 4.0,
                max_distance: 35.0,
                cutoff_distance: 45.0,
                volume_outside_cones: 1.0,
                delay: 0.0,
                always_play: false,
                owner: None,
            });
        }
        trim_fx_sound_queue(&mut queue, FX_SOUND_QUEUE_CAP);
        assert_eq!(queue.len(), FX_SOUND_QUEUE_CAP);
        assert!(
            queue
                .iter()
                .any(|e| e.start_event == "Play_ability_player_slash"),
            "high-priority oldest player cue must survive priority trimming"
        );
        assert!(
            queue.iter().any(|e| e.stop_event == "Stop_loop"),
            "stop-only event must survive priority trimming"
        );
    }

    #[test]
    fn voice_cue_resolves_live_acb_bark_before_epp_fallback() {
        let acb_bytes = fmt_swtor::acb::build(&[
            ("voc_bh_aggro_01.wem", b"RIFFaggro"),
            ("voc_bh_defeat_01.wem", b"RIFFdefeat"),
        ]);
        let table = fmt_swtor::acb::AcbBarkTable::parse(&acb_bytes).unwrap();
        let res = resolve_voice_cue_with_acb(Some(&table), "Play_voc_grunt_attack_aggro", 0);
        assert_eq!(
            res,
            VoiceCueResolution::AcbBark {
                kind: fmt_swtor::acb::CombatBarkKind::Aggro,
                name: "voc_bh_aggro_01.wem",
                bytes: b"RIFFaggro",
            }
        );
        // Unknown cue falls back to the `.epp` Wwise event name.
        let fb = resolve_voice_cue_with_acb(Some(&table), "Play_ability_custom_boom", 0);
        assert_eq!(
            fb,
            VoiceCueResolution::WwiseEvent("Play_ability_custom_boom".into())
        );
    }

    /// A world whose 30 running effects have put the budget over its limit,
    /// the schedule that steps it, and those effects.
    fn busy_fight() -> (World, Schedule, Vec<Entity>) {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<Image>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.insert_resource(Assets::<SoftParticleMaterial>::default());
        world.insert_resource(Assets::<ProjectorDecalMaterial>::default());
        world.insert_resource(Assets::<crate::distortion::DistortionMaterial>::default());
        world.insert_resource(FxTextureCache::default());
        world.insert_resource(crate::fx_budget::FxRelevanceBudget::default());
        world.insert_resource(crate::projectile_oracle::ProjectileOracle::default());
        world.insert_resource(FxSoundQueue::default());
        world.insert_resource(crate::blaster::BlasterBatchSystem::default());
        world.spawn((
            Camera3d::default(),
            viewer::MainCamera,
            GlobalTransform::IDENTITY,
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        let mut empty_spec = ResolvedFx::default();
        empty_spec.name = "busy_ambient".into();
        let empty_fx = Arc::new(empty_spec);

        let npc_caster = play::EntityId(99);
        let far_pos = Vec3::new(150.0, 0.0, 0.0);
        let mut running = Vec::new();
        for _ in 0..30 {
            let e = spawn_fx_instance(
                &mut world.commands(),
                empty_fx.clone(),
                npc_caster,
                None,
                play::AbilityId(1),
                far_pos,
                1000.0,
            );
            running.push(e);
        }
        world.flush();

        let mut schedule = Schedule::default();
        schedule.add_systems(step_fx_instances);

        // Step until the PD controller raises threshold above 0.01 (limit is 10 vs 30 active).
        for _ in 0..40 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.05));
            schedule.run(&mut world);
        }

        (world, schedule, running)
    }

    /// An effect with one light, which starts with it.
    fn light_fx() -> Arc<ResolvedFx> {
        use fmt_swtor::fxspec::{Curve, StartGate};
        use swtor_combat_data::fx::{Placement, ResolvedLight};

        let mut light_spec = ResolvedFx::default();
        light_spec.name = "light_fx".into();
        light_spec.lights.push(ResolvedLight {
            place: Placement::default(),
            name: "l".into(),
            gate: StartGate::default(),
            owner_name: String::new(),
            attach_target: AttachTarget::Caster,
            attach_bone: String::new(),
            attach_to_node: None,
            when_to_start: FxTrigger::OnFxStart,
            start_fx_name: String::new(),
            when_to_stop: FxTrigger::Never,
            stop_fx_name: String::new(),
            how_to_start: String::new(),
            how_to_stop: String::new(),
            start_delay: 0.0,
            stop_delay: 0.0,
            start_tick: 0,
            stop_tick: 0,
            duration: 2.0,
            intensity: Curve::constant(1.0),
            range_he: 0.1,
            color: Curve::constant([1.0; 4]),
            is_spot: false,
            inner_angle: 0.0,
            outer_angle: 0.0,
            do_caster: false,
            do_target: false,
            do_characters: true,
            do_specular: false,
            do_bump: false,
            do_granny: true,
            do_heightmaps: true,
            do_water: false,
            do_speed_tree: false,
            reflect: false,
            falloff_map: None,
            illum_map: None,
            ramp_map: None,
            fade_in: None,
            fade_out: None,
            use_hue: false,
        });
        Arc::new(light_spec)
    }

    #[test]
    fn busy_fight_keeps_running_effects_and_always_plays_player_effects() {
        let (mut world, mut schedule, running) = busy_fight();
        let budget = world.resource::<crate::fx_budget::FxRelevanceBudget>();
        assert_eq!(
            budget.last_active_count, 30,
            "budget must count FxInstance effects only"
        );
        assert!(
            budget.threshold > 0.01,
            "expected budget threshold > 0.01 in busy fight, got {}",
            budget.threshold
        );
        for &e in &running {
            assert!(
                world.get::<FxInstance>(e).is_some(),
                "running effect must not be destroyed mid-play when over budget"
            );
        }

        // Now spawn a new distant NPC effect and a distant player effect with a light node.
        let light_fx = light_fx();
        let npc_caster = play::EntityId(99);
        let far_pos = Vec3::new(150.0, 0.0, 0.0);
        let npc_new = spawn_fx_instance(
            &mut world.commands(),
            light_fx.clone(),
            npc_caster,
            None,
            play::AbilityId(2),
            far_pos,
            2.0,
        );
        let player_new = spawn_fx_instance(
            &mut world.commands(),
            light_fx,
            viewer::PLAYER,
            None,
            play::AbilityId(3),
            far_pos,
            2.0,
        );
        world.flush();
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(&mut world);

        assert!(
            world.get::<FxInstance>(npc_new).unwrap().owned.is_empty(),
            "new distant non-player effect node must be refused when over budget"
        );
        assert!(
            !world
                .get::<FxInstance>(player_new)
                .unwrap()
                .owned
                .is_empty(),
            "player effect must always play even when over budget"
        );
    }

    #[test]
    fn busy_fight_leaves_sky_effects_out_of_the_budget() {
        let (mut world, mut schedule, _) = busy_fight();
        let sky_pos = Vec3::new(7000.0, 0.0, 0.0);
        let sky_caster = play::EntityId(500);
        world.spawn((
            viewer::skydome::SkysceneFxRoot::default(),
            FxId(sky_caster),
            GlobalTransform::from_translation(sky_pos),
        ));
        let light_fx = light_fx();
        let [sky, normal] = [sky_caster, play::EntityId(99)].map(|caster| {
            spawn_fx_instance(
                &mut world.commands(),
                light_fx.clone(),
                caster,
                None,
                play::AbilityId(2),
                sky_pos,
                2.0,
            )
        });
        world.flush();
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(&mut world);

        assert!(
            !world.get::<FxInstance>(sky).unwrap().owned.is_empty(),
            "a sky's effect must play even when over budget"
        );
        assert!(
            world.get::<FxInstance>(normal).unwrap().owned.is_empty(),
            "an effect as far away that is not a sky's must be refused"
        );
        let budget = world.resource::<crate::fx_budget::FxRelevanceBudget>();
        assert_eq!(
            budget.last_active_count, 31,
            "a sky's effect must not count against the budget"
        );
    }

    #[test]
    fn busy_fight_leaves_room_effects_and_what_they_start_out_of_the_budget() {
        let (mut world, mut schedule, _) = busy_fight();
        let far_pos = Vec3::new(4000.0, 0.0, 0.0);
        let room_caster = play::EntityId(600);
        let light_fx = light_fx();
        // The second one stands for an effect that a particle of the first
        // starts. It has the same caster, but not the mark of a room effect.
        let [room, nested] = [(); 2].map(|()| {
            spawn_fx_instance(
                &mut world.commands(),
                light_fx.clone(),
                room_caster,
                None,
                play::AbilityId(2),
                far_pos,
                2.0,
            )
        });
        world.flush();
        world
            .get_mut::<FxInstance>(room)
            .unwrap()
            .overrides
            .takes_caster_scale = true;
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(0.05));
        schedule.run(&mut world);

        for (effect, what) in [(room, "a room's effect"), (nested, "what it starts")] {
            assert!(
                !world.get::<FxInstance>(effect).unwrap().owned.is_empty(),
                "{what} must play even when over budget"
            );
        }
        let budget = world.resource::<crate::fx_budget::FxRelevanceBudget>();
        assert_eq!(
            budget.last_active_count, 30,
            "neither counts against the budget"
        );
    }

    /// The guns of the cruiser outside the Esseles fired from the middle of the
    /// area, because the budget had refused the node their bolts start at.
    #[test]
    fn a_refused_emitter_still_gives_other_nodes_their_place() {
        use swtor_combat_data::fx::Placement;

        let (mut world, mut schedule, _) = busy_fight();
        let gun_pos = Vec3::new(4000.0, 300.0, 0.0);
        let mut spec =
            swtor_combat_data::fx::resolve_projectile_fallback("unknown", "", "", 1.0, 0.0);
        let gun = &mut spec.emitters[0];
        gun.name = "gun".into();
        gun.place = Placement {
            attach: NodeRef::Caster,
            ..Placement::default()
        };
        gun.start_fx_name = spec.master_name.clone();
        gun.when_to_stop = FxTrigger::Never;
        let bolt = &mut spec.dummies[0];
        bolt.name = "bolt".into();
        bolt.place = Placement {
            start: NodeRef::Node("gun".into()),
            ..Placement::default()
        };
        bolt.start_fx_name = "gun".into();
        bolt.when_to_stop = FxTrigger::Never;
        let mut lost = bolt.clone();
        lost.name = "lost".into();
        lost.place.start = NodeRef::Node("absent".into());
        spec.dummies.push(lost);

        let effect = spawn_fx_instance(
            &mut world.commands(),
            Arc::new(spec),
            play::EntityId(99),
            None,
            play::AbilityId(2),
            gun_pos,
            5.0,
        );
        world.flush();
        for _ in 0..3 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(0.05));
            schedule.run(&mut world);
        }

        let culled = world
            .resource::<crate::fx_budget::FxRelevanceBudget>()
            .threshold;
        assert!(culled > 0.01, "the budget refuses what is so far away");
        for name in ["gun", "bolt", "lost"] {
            let node = world.get::<FxInstance>(effect).unwrap().nodes.get(name);
            let node = *node.unwrap_or_else(|| panic!("{name} has a node"));
            let at = world.get::<Transform>(node).unwrap().translation;
            assert!(at.distance(gun_pos) < 0.01, "{name} is at {at}");
        }
    }
}
