//! Live appearance scripts: each use or hit of an ability with scripts
//! starts one run of each script, and the run starts its effects as its
//! steps run.
//!
//! A run starts when its cue arrives: a script the ability names itself
//! starts on the use, and a script an effect names starts on the hit. The
//! run then hears the caster's and the target's animation notes, the events of
//! the projectiles it launched, and the end of its appearance (see
//! [`super::appearance`]). The step rules are in
//! `swtor_combat_data::appearance_script`.
//!
//! All the blows of one ranged event share one run of each hit script. A
//! script that launches the shots starts as soon as the blows are decided and
//! holds every result in order. Any other hit script starts when the first
//! bolt brings its blow.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bevy::prelude::*;
use fmt_swtor::gom::epp::{PlayFx, Script};
use play::{AbilityId, EntityId};
use swtor_combat_data::appearance_script::{Context, EffResult, Output, Run, ScriptPlan, Start};
use swtor_combat_data::effect_program::{EffectProgram, Play, Site, State};
use swtor_combat_data::fx::ResolvedFx;
use viewer::state::{FreeShot, Game, SharedInstall};
use viewer_bodies::fx::Blow;
use viewer_bodies::held_hits::HeldHit;

use super::contact::{OnSkin, Touch, blow_on_trunk};
use super::free_shot::{self, Landings};
use super::*;
use crate::projectile_oracle::{
    FlightEnd, ProjectileOracle, ProjectileTransactionId, ProjectileTriggerEvent,
    ProjectileTriggerKind, Seen, Shot,
};
use crate::skin_hit::AimPoint;

/// How long a note stays available to a run that starts just after it, in
/// seconds. A body's animation and the effect cue come from the same fight
/// event but reach the body and the effects in separate systems.
const NOTE_REPLAY: f32 = 0.3;
/// A run older than this is dropped even if its appearance never ended.
/// OpenHero's own bound.
const RUN_LIMIT: f32 = 150.0;
/// The runs of one use whose appearances end within this many seconds of
/// each other start the ability's end scripts once. OpenHero's own bound.
const END_GROUP: f32 = 0.5;
/// How long the scripts that an event has started are remembered, in seconds.
/// It outlasts the longest flight. OpenHero's own bound.
const EVENT_KEPT: f32 = 20.0;

/// How long a shot along the crosshair is remembered after it brought its blow,
/// in seconds. It outlasts the longest flight and the wait of a blow that comes
/// after its shot. OpenHero's own bound.
const SHOT_REMEMBERED: f32 = 8.0;

/// The number of the next shot (see [`Shot::number`]).
static NEXT_SHOT: AtomicU64 = AtomicU64::new(1);

/// How long after the use of an ability the script that plays at its end can
/// still show the blow, in seconds. The longest swings take less. The effects over
/// time of most attacks last longer, and their end is no blow.
const SWING_OVER: f32 = 3.0;
/// How long after the use of an ability a hit is still the blow of that use, in
/// seconds.
const JUST_USED: f32 = 0.1;

/// One live run of a script.
pub(super) struct LiveRun {
    /// Whether it shows a hit that came with the use of its ability.
    swings: bool,
    plan: Arc<ScriptPlan>,
    run: Run,
    caster: EntityId,
    target: Option<EntityId>,
    ability: AbilityId,
    ground_pos: Option<Vec3>,
    /// The appearance the run's effects end with.
    appearance: u64,
    /// The effects started under each handle, for `StopFX`.
    handles: HashMap<String, Vec<Entity>>,
    born: f32,
    /// Set until the run has heard the notes from just before it started.
    fresh: bool,
    /// Whether it has heard one of its caster's clips begin.
    began: bool,
    /// The hits of its use the run has heard.
    hits: u32,
    /// When it heard the last one.
    last_hit: f32,
    /// Where the use's shots go when it is an attack without a target. The
    /// run then has no `target`, and `ground_pos` is the same place.
    free: Option<FreeShot>,
    /// The blow of each result the run holds, in the same order.
    blows: Vec<Option<Blow>>,
    /// Set when the run's appearance has ended while its last step launched a
    /// projectile, and since when. The run then only waits for the projectile.
    over: Option<f32>,
}

impl LiveRun {
    fn add(&mut self, (blow, result): Landing) {
        self.run.add_result(EffResult(result.unwrap_or(1)));
        self.blows.push(blow);
    }

    fn of_event(&self, event: u64) -> bool {
        self.blows.iter().flatten().any(|b| b.event == event)
    }
}

/// A blow of a cue, when it has a number, and its result.
type Landing = (Option<Blow>, Option<i64>);

/// A hit script that an event has started.
struct Started {
    event: u64,
    script: String,
    appearance: u64,
    at: f32,
}

/// A shot along the crosshair that has brought its blow. The hit scripts of that
/// blow play their impacts where the shot is drawn.
struct SeenShot {
    tx: ProjectileTransactionId,
    caster: EntityId,
    target: Option<EntityId>,
    ability: AbilityId,
    /// The blow it was launched for, when that was known.
    blow: Option<Blow>,
    /// The blows it brought.
    brought: Vec<Blow>,
    seen: Seen,
    at: f32,
    /// How it ended, or `None` while it still flies.
    end: Option<FlightEnd>,
    /// The impacts that wait for it to land on another body than its target.
    waiting: Vec<LateImpact>,
}

impl SeenShot {
    /// Whether it is drawn to reach another place than its target.
    fn elsewhere(&self) -> bool {
        self.seen.reaches.is_some()
    }
}

/// An impact that waits for its shot.
struct LateImpact {
    plan: Arc<ScriptPlan>,
    /// The effect's place in the plan.
    effect: usize,
    /// The effect, with the values its script had rolled when it asked for it.
    spec: Arc<ResolvedFx>,
    cue: FxCue,
    bones: Vec<String>,
}

/// Where an effect of a hit plays.
#[derive(Debug, PartialEq)]
enum Impact {
    /// Where the script says.
    Usual,
    /// Nowhere, because the shot did not land on its target.
    Nowhere,
    /// On this body, at this place when it is known.
    On(EntityId, Option<AimPoint>),
    /// On the body that the shot with this place in the list is still flying to.
    Later(usize),
}

/// Where the effect of `cmd` plays when a shot along the crosshair brought its
/// blow. `looping` says that the effect shows a state and no impact, and
/// `named` that the script names a bone for it. `flown` is the event that the
/// effect answers, and `blow` the blow that it belongs to.
fn impact_of(
    cmd: &fmt_swtor::gom::epp::PlayFx,
    (looping, named): (bool, bool),
    flown: Option<&ProjectileTriggerEvent>,
    blow: Option<Blow>,
    shots: &[SeenShot],
) -> Impact {
    use fmt_swtor::gom::epp::{ActorRole, Who};
    let at_target = free_shot::on_target(cmd.fx_caster_role)
        || free_shot::on_target(cmd.fx_target_role)
        || cmd.fx_caster == Some(Who::Target)
        || cmd.fx_target == Some(Who::Target);
    if let Some(ev) = flown {
        let elsewhere = ev.shot.elsewhere().is_some();
        if ev.kind == ProjectileTriggerKind::Passed {
            // The shot goes on, so nothing shows an impact on the target.
            let impact = at_target && !looping || cmd.fx_target_role == Some(ActorRole::World);
            return if impact {
                Impact::Nowhere
            } else {
                Impact::Usual
            };
        }
        // The run has played everything else when the shot passed its target.
        if elsewhere
            && ev.free.is_none()
            && !at_target
            && cmd.fx_target_role != Some(ActorRole::World)
        {
            return Impact::Nowhere;
        }
        let Some(seen) = ev.shot.seen.filter(|s| at_target && !s.scattered) else {
            return Impact::Usual;
        };
        return match (ev.end, seen.on) {
            (FlightEnd::Body, Some(on)) if !looping => Impact::On(on, seen.spot),
            _ if elsewhere && ev.free.is_none() => Impact::Nowhere,
            _ => Impact::Usual,
        };
    }
    let shot = blow
        .filter(|_| at_target && !looping)
        .and_then(|b| shots.iter().rposition(|s| s.brought.contains(&b)));
    let Some(i) = shot else {
        return Impact::Usual;
    };
    let shot = &shots[i];
    match (shot.elsewhere(), shot.end, shot.seen.on) {
        (true, None, Some(_)) => Impact::Later(i),
        (true, Some(FlightEnd::Body), Some(on)) => Impact::On(on, shot.seen.spot),
        (true, ..) => Impact::Nowhere,
        (false, Some(FlightEnd::Body), Some(on)) if named => Impact::On(on, shot.seen.spot),
        (false, ..) => Impact::Usual,
    }
}

/// Which hit scripts a cue starts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    All,
    /// Those that launch projectiles.
    Launching,
    /// Those that wait for a projectile.
    Waiting,
}

/// Puts the cues of one ranged event together. The answer has a cue for each
/// event with all of its blows, and any other cue by itself. The released blows
/// of an event stay apart, because each comes with its own bolt.
pub(super) fn group_blows(
    cues: impl IntoIterator<Item = FxCue>,
) -> Vec<(FxCue, Vec<(Option<Blow>, Option<i64>)>)> {
    let mut out: Vec<(FxCue, Vec<Landing>)> = Vec::new();
    for cue in cues {
        let landing = (cue.blow, cue.result);
        let whole = matches!(cue.part, HitPart::Whole | HitPart::Result);
        if let Some(blow) = cue.blow.filter(|_| cue.on_hit && whole)
            && let Some((_, landings)) = out.iter_mut().find(|(first, _)| {
                first.part == cue.part && first.blow.is_some_and(|b| b.event == blow.event)
            })
        {
            landings.push(landing);
            continue;
        }
        out.push((cue, vec![landing]));
    }
    out
}

/// A note, as a run hears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    Caster(u32),
    Target(u32),
}

/// A note that a body reached.
struct Note {
    who: EntityId,
    /// The ability animation the body was playing.
    playing: Option<AbilityId>,
    note: u32,
    at: f32,
    /// The runs that heard it, by script and by when they started.
    heard: Vec<(String, f32)>,
}

/// Every live script run.
#[derive(Resource, Default)]
pub struct FxScripts {
    runs: Vec<LiveRun>,
    /// The notes of the last moment (see [`NOTE_REPLAY`]).
    recent: Vec<Note>,
    /// The hit scripts that the latest ranged events have started.
    events: Vec<Started>,
    /// When each caster last used each ability.
    uses: HashMap<(EntityId, AbilityId), f32>,
    /// When each caster's ability last started its end scripts.
    ends_started: Vec<(EntityId, AbilityId, f32)>,
    /// The casts and channels without a target that still run.
    landings: Landings,
    /// The latest shots along the crosshair that brought a blow.
    shots: Vec<SeenShot>,
    rolled: RolledEffects,
    /// Whether the characters with each record are made of metal, and so give
    /// off sparks when a shot hits them.
    metal: HashMap<String, bool>,
    seed: u32,
}

/// What the effects' conditions see of the fight when a hit lands or an
/// effect ends. The target is the caster when the cue names none (a buff on
/// the caster). On a hit the target counts as alive: the hit's effects
/// check it before the hit's damage, and the cue arrives after it.
fn effect_state(
    game: Option<&Game>,
    caster: EntityId,
    target: Option<EntityId>,
    weapons: &[(i64, i64)],
    random: f32,
    on_hit: bool,
    free: Option<FreeShot>,
) -> State {
    let t = target.unwrap_or(caster);
    let mut s = State {
        target_is_caster: t == caster,
        caster_weapons: weapons.to_vec(),
        caster_dual_wielding: weapons.iter().any(|(slot, _)| matches!(slot, 3 | 4)),
        random,
        ..Default::default()
    };
    let Some(g) = game else { return s };
    s.caster_in_combat = g.world.in_combat(caster);
    let Some(c) = g.world.unit(caster) else {
        return s;
    };
    s.caster_alive = c.alive();
    s.caster_stealthed = c.stealthed;
    s.caster_in_cover = c.in_cover;
    s.caster_dual_wielding = c.dual_wielding;
    s.caster_is_player = c.brain.is_none();
    match g.world.unit(t) {
        Some(u) => {
            s.target_alive = on_hit || u.alive();
            s.target_is_enemy = c.opposes(u);
            s.target_is_player = u.brain.is_none();
            let d = |i: usize| (u.position[i] - c.position[i]) as f32;
            // Positions are in centimetres.
            s.distance = Some((d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt() / 100.0);
        }
        None => s.target_exists = false,
    }
    if let Some(shot) = free {
        // The shot's end stands for an enemy there, so the shot looks as it
        // does at an enemy (inferred).
        s.target_exists = true;
        s.target_is_caster = false;
        s.target_alive = true;
        s.target_is_enemy = true;
        s.target_is_player = false;
        s.distance = Some(viewer::to_bevy(c.position).distance(shot.point));
    }
    s
}

/// The effects a step asked for, waiting to be spawned or stopped.
struct Effects<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    shake: &'a mut FxCameraShake,
    game: Option<&'a Game>,
    /// See [`FxScripts::shots`].
    shots: &'a mut Vec<SeenShot>,
    rolled: &'a mut RolledEffects,
    /// See [`FxScripts::metal`].
    metal: &'a HashMap<String, bool>,
    /// The note of an animation that the steps answer, if any.
    heard: Option<Heard>,
}

impl Effects<'_, '_, '_> {
    /// Whether `who` is a droid or another thing of metal.
    fn is_metal(&self, who: EntityId) -> bool {
        self.game
            .and_then(|g| record_of(g, who))
            .and_then(|record| self.metal.get(record))
            .is_some_and(|metal| *metal)
    }
}

/// The game's record of the character `who`. A player has none.
fn record_of(game: &Game, who: EntityId) -> Option<&String> {
    game.foe_records
        .get(&who)
        .or_else(|| game.companion_records.get(&who))
}

/// How an effect differs from the one in the plan, besides its rolls.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Look {
    /// The hue of the gun, or the one that the script names.
    hue: Option<String>,
    /// The sparks are left out, because the shot hit something that is not
    /// metal.
    dull: bool,
}

/// How many effects [`RolledEffects`] keeps.
const ROLLED_KEPT: usize = 256;

/// The effects that a script's rolls have changed. A plan holds each effect
/// with the most likely value of every roll. An effect with another value is
/// made when it first plays, and is kept for the next time.
#[derive(Default)]
struct RolledEffects {
    install: Option<Arc<tor_vfs::Install>>,
    /// The plan's effect is kept too, so that its address stays its own.
    made: HashMap<MadeKey, [Arc<ResolvedFx>; 2]>,
}

/// The address of the plan's effect, the parameters when a roll has changed
/// them, and the look.
type MadeKey = (usize, Option<Vec<(String, String)>>, Look);

impl RolledEffects {
    /// The effect that the command `effect` of `plan` plays, with the value
    /// that each rolled variable of `run` has now, and with `look`. `base` is
    /// the plan's effect.
    fn effect(
        &mut self,
        plan: &ScriptPlan,
        effect: usize,
        base: &Arc<ResolvedFx>,
        run: &Run,
        look: Look,
    ) -> Arc<ResolvedFx> {
        let params = rolled_params(&plan.script, effect, run);
        let look = Look {
            dull: look.dull && base.has_sparks(),
            ..look
        };
        if params.is_none() && look == Look::default() {
            return base.clone();
        }
        if log_on() {
            println!("script {}: rolled {params:?}, {look:?}", plan.name);
        }
        if self.made.len() >= ROLLED_KEPT {
            self.made.clear();
        }
        let install = self.install.as_deref();
        let key = (Arc::as_ptr(base) as usize, params, look);
        if let Some([_, made]) = self.made.get(&key) {
            return made.clone();
        }
        let mut made = match &key.1 {
            Some(params) => with_params(plan, effect, base, params, install),
            None => (**base).clone(),
        };
        paint(&mut made, key.2.hue.as_deref(), install);
        if key.2.dull {
            made.remove_sparks();
        }
        let made = Arc::new(made);
        self.made.insert(key, [base.clone(), made.clone()]);
        made
    }
}

/// Gives an effect the colour `hue` of `fxhuecolors.tbl`. A name that is not in
/// the table changes nothing.
pub(super) fn paint(fx: &mut ResolvedFx, hue: Option<&str>, install: Option<&tor_vfs::Install>) {
    if let (Some(hue), Some(install)) = (hue, install)
        && let Some(curve) = viewer_bodies::fx::hue_table(install).get(hue)
    {
        fx.apply_hue(curve);
    }
}

/// The hue that the command `effect` has now, with the values that `run` has
/// rolled.
fn hue_of(script: &Script, effect: usize, run: &Run, ctx: &Context) -> Option<String> {
    let cmd = &script.effects[effect];
    match rolled_params(script, effect, run) {
        Some(params) => run.resolve_play_fx_hue(
            &PlayFx {
                params,
                ..cmd.clone()
            },
            ctx,
        ),
        None => run.resolve_play_fx_hue(cmd, ctx),
    }
}

/// The parameters of the command `effect`, with the value that each rolled
/// variable of `run` has now. `None` when they are those of the plan.
pub(super) fn rolled_params(
    script: &Script,
    effect: usize,
    run: &Run,
) -> Option<Vec<(String, String)>> {
    let own = &script.effects.get(effect)?.params;
    let mut params: Option<Vec<(String, String)>> = None;
    for p in script.rolled_params.iter().filter(|p| p.effect == effect) {
        let (Some(value), Some((_, likely))) = (run.var(&p.var_name), own.get(p.param)) else {
            continue;
        };
        if value != likely {
            params.get_or_insert_with(|| own.clone())[p.param].1 = value.to_string();
        }
    }
    params
}

/// The plan's effect `base` with other parameters. A condition value is
/// changed in place. A parameter whose name starts with `@` goes into the
/// fields of the effect's file, so the file is read again, and what the plan
/// adds to an effect is added again.
pub(super) fn with_params(
    plan: &ScriptPlan,
    effect: usize,
    base: &ResolvedFx,
    params: &[(String, String)],
    install: Option<&tor_vfs::Install>,
) -> ResolvedFx {
    use fmt_swtor::gom::epp::ProjectileTrajectory;
    let cmd = &plan.script.effects[effect];
    let changed: Vec<&str> = cmd
        .params
        .iter()
        .zip(params)
        .filter(|(old, new)| old != new)
        .map(|(_, (k, _))| k.trim())
        .collect();
    let read_again = changed.iter().any(|k| k.starts_with('@'));
    let fresh = install.filter(|_| read_again).and_then(|install| {
        let on_hit = plan.start != Start::Use;
        let resolve = if swtor_world::sfx::is_sound_dummy(&cmd.fx) {
            swtor_combat_data::fx::resolve_sound_dummy
        } else {
            swtor_combat_data::fx::resolve_with_params
        };
        resolve(install, &cmd.fx, on_hit, params)
    });
    let Some(mut fx) = fresh else {
        let mut fx = base.clone();
        fx.condition_values
            .retain(|(k, _)| !changed.contains(&k.as_str()));
        let values: Vec<(String, String)> = params
            .iter()
            .filter(|(k, _)| !k.trim().starts_with('@'))
            .cloned()
            .collect();
        fx.apply_params(&values);
        return fx;
    };
    fx.is_looping = base.is_looping;
    fx.appearance_script = base.appearance_script.clone();
    fx.appearance_hold = base.appearance_hold;
    fx.projectile_name = base.projectile_name.clone();
    fx.is_blaster_bolt = base.is_blaster_bolt;
    fx.dynamic_travel_speed = base.dynamic_travel_speed;
    fx.fallback_travel_time = base.fallback_travel_time;
    fx.implicit_bindings = base.implicit_bindings.clone();
    fx.caster_override = base.caster_override;
    fx.target_override = base.target_override;
    fx.on_world = base.on_world;
    fx.rolled_target_bones = base.rolled_target_bones.clone();
    if cmd.projectile_trajectory == ProjectileTrajectory::Straight {
        let own = fx.models.iter_mut().filter_map(|m| m.arc.as_mut());
        for arc in fx.arcs.iter_mut().chain(own) {
            arc.arc_size = 0.0;
        }
    }
    let (caster_bone, target_bone) = plan_bones(cmd);
    fx.apply_bone_overrides(caster_bone, target_bone);
    fx
}

/// The bones that a plan gives the parts of an effect that name none. They are
/// the command's own, or the usual ones of its two roles. The plans are made in
/// `viewer_combat::armory`, which uses the same bones.
fn plan_bones(cmd: &PlayFx) -> (Option<&str>, Option<&str>) {
    use fmt_swtor::gom::epp::{ActorRole, ProjectileTrajectory};
    let usual = |role: Option<ActorRole>| -> Option<&'static str> {
        match role? {
            ActorRole::CasterPrimaryMelee => Some("fx_saber"),
            ActorRole::CasterPrimaryRanged => Some("fx_muzzle"),
            ActorRole::CasterSecondaryMelee | ActorRole::CasterSecondaryRanged => {
                Some("leftweapon")
            }
            ActorRole::TargetPrimaryMelee => Some("fx_clash"),
            _ => None,
        }
    };
    let from = cmd.caster_bone.as_deref();
    let to = match cmd.projectile_trajectory {
        ProjectileTrajectory::Ground => Some("root"),
        _ => cmd
            .target_bone
            .as_deref()
            .or_else(|| usual(cmd.fx_target_role)),
    };
    (from.or_else(|| usual(cmd.fx_caster_role)), to)
}

/// The bone a weapon role launches from when the command names none
/// (inferred: the weapon's muzzle or blade).
fn weapon_bone(role: Option<fmt_swtor::gom::epp::ActorRole>) -> Option<&'static str> {
    use fmt_swtor::gom::epp::ActorRole;
    match role? {
        ActorRole::CasterPrimaryMelee => Some("fx_saber"),
        ActorRole::CasterSecondaryMelee => Some("fx_saber_offhand"),
        ActorRole::CasterPrimaryRanged => Some("fx_muzzle"),
        ActorRole::CasterSecondaryRanged => Some("fx_muzzle_offhand"),
        _ => None,
    }
}

/// The muzzle an effect on the caster's off-hand gun plays at when its command
/// names no bone, such as the muzzle flash. The effect's own nodes say
/// `fx_muzzle`, which is a point of the gun they play on. On a body that name is
/// the main gun's. A body with one gun uses that gun's muzzle.
fn off_hand_muzzle(role: Option<fmt_swtor::gom::epp::ActorRole>) -> Option<String> {
    (role == Some(fmt_swtor::gom::epp::ActorRole::CasterSecondaryRanged))
        .then(|| weapon_bone(role).map(str::to_string))
        .flatten()
}

fn is_range_gated_look(plan: &ScriptPlan) -> bool {
    let Some(gate) = &plan.gate else {
        return false;
    };
    gate.program
        .effects
        .get(gate.site.effect)
        .and_then(|eff| eff.subs.get(gate.site.sub))
        .is_some_and(|sub| {
            sub.conditions
                .iter()
                .any(|c| c.kind == swtor_combat_data::effect_program::kind::IN_RANGE)
        })
}

fn log_on() -> bool {
    std::env::var("OPENHERO_FX_LOG").is_ok()
}

impl FxScripts {
    /// A record of a character in the game that nobody has said the material of.
    pub fn unknown_record<'a>(&self, game: &'a Game) -> Option<&'a str> {
        game.foe_records
            .values()
            .chain(game.companion_records.values())
            .find(|record| !self.metal.contains_key(*record))
            .map(String::as_str)
    }

    /// Says whether the characters with this record are made of metal.
    pub fn set_metal(&mut self, record: &str, metal: bool) {
        self.metal.insert(record.to_string(), metal);
    }

    fn random(&mut self) -> f32 {
        // A small xorshift; the scripts' random chances need no more.
        let mut x = self.seed.wrapping_add(0x9e37_79b9);
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    fn context(&mut self, game: Option<&Game>, i: usize) -> Context {
        let r = &self.runs[i];
        let (caster, target, ability, born, name) =
            (r.caster, r.target, r.ability, r.born, r.plan.name.clone());
        let same = self.runs.iter().enumerate().any(|(j, o)| {
            j != i
                && o.caster == caster
                && o.ability == ability
                && (o.born - born).abs() < 0.05
                && o.plan.name == name
                && o.run.executed(1)
        });
        let mut ctx = Context {
            target_exists: target.is_some(),
            target_is_caster: target == Some(caster),
            caster_weapons: weapons_of(caster, &self.runs[i].plan),
            target_weapons: target
                .map(viewer_bodies::driven::body_weapon_slots)
                .unwrap_or_default(),
            random: self.random(),
            same_appearance_played: same,
            ..Default::default()
        };
        if free_shot::holds_gun(caster) {
            // A body has one colour for both of its guns.
            ctx.caster_primary_ranged_hue = viewer_bodies::driven::body_hue(caster);
            ctx.caster_secondary_ranged_hue = ctx.caster_primary_ranged_hue.clone();
        }
        if let Some(g) = game {
            ctx.caster_in_combat = g.world.in_combat(caster);
            if let Some(u) = g.world.unit(caster) {
                ctx.caster_stealthed = u.stealthed;
                ctx.caster_in_cover = u.in_cover;
            }
            if let Some(t) = target.and_then(|t| g.world.unit(t)) {
                ctx.death_blow = !t.alive();
            } else {
                ctx.target_exists = false;
            }
        }
        if self.runs[i].free.is_some() {
            // A step that launches a shot may ask for a target. The shot's
            // end stands for it (inferred).
            ctx.target_exists = true;
        }
        ctx
    }

    /// The notes that run `i` hears now. A run that has just started also hears
    /// the notes from just before it, except those that an earlier run of the
    /// same script has used. Otherwise the shots of one tick of a channel would
    /// be fired again by the next one.
    ///
    /// A new clip can cut off an old one of the same body. The end notes of the
    /// old clip then come in the same frame, and they are not for a run that
    /// waits for the new clip.
    fn notes_for(&mut self, i: usize, now: f32) -> Vec<Heard> {
        use viewer_bodies::driven::{NOTE_BEGIN, NOTE_BLEND_OUT, NOTE_END};
        let r = &mut self.runs[i];
        let fresh = std::mem::take(&mut r.fresh);
        if r.over.is_some() {
            return Vec::new();
        }
        // A caster note counts only from the run's own ability animation.
        let (caster, target, ability) = (r.caster, r.target, r.ability);
        let as_caster = |n: &Note| n.who == caster && n.playing == Some(ability);
        let recent = |n: &Note| n.at >= now || fresh;
        let begin = self
            .recent
            .iter()
            .rposition(|n| !r.began && recent(n) && as_caster(n) && n.note == NOTE_BEGIN)
            .map(|at| (at, self.recent[at].at));
        r.began |= begin.is_some();
        let mut out = Vec::new();
        for (at, n) in self.recent.iter_mut().enumerate() {
            if !recent(n) {
                continue;
            }
            if as_caster(n) {
                let old_clip = begin.is_some_and(|(first, when)| {
                    at < first || n.at == when && matches!(n.note, NOTE_END | NOTE_BLEND_OUT)
                });
                let used = n.at < now
                    && n.heard
                        .iter()
                        .any(|(name, born)| *name == r.plan.name && r.born - born > 0.05);
                if !old_clip && !used {
                    n.heard.push((r.plan.name.clone(), r.born));
                    out.push(Heard::Caster(n.note));
                }
            } else if Some(n.who) == target && n.who != caster {
                out.push(Heard::Target(n.note));
            }
        }
        out
    }

    /// Takes the caster's animation away from the runs of earlier uses that run
    /// `i` follows. Without this, each of them would fire once more, at its own
    /// old target, on every shot of the new use.
    fn supersede_older(&self, i: usize, appearances: &mut FxAppearances) {
        /// Runs that start closer together than this belong to one hit.
        const ONE_HIT: f32 = 0.05;
        /// The scripts of the two hands, or of a hit and a miss, have different
        /// names. Within this time they can belong to one use (estimate, less
        /// than the global cooldown).
        const ONE_USE: f32 = 1.0;
        let new = &self.runs[i];
        let event_of = |r: &LiveRun| r.blows.iter().flatten().next().map(|b| b.event);
        let event = event_of(new);
        // Each shot that the player asks for is a use of its own, and both hands
        // of a shot are one event.
        let one_shot = new.caster == viewer::PLAYER
            && viewer_bodies::driven::player_shot_of(new.ability).is_some();
        let one_use = if one_shot { ONE_HIT } else { ONE_USE };
        for old in &self.runs[..i] {
            if old.caster != new.caster
                || old.ability != new.ability
                || old.plan.start != new.plan.start
                || event.is_some() && event_of(old) == event
            {
                continue;
            }
            let age = new.born - old.born;
            let same = old.plan.name.eq_ignore_ascii_case(&new.plan.name);
            let both_shoot = old.plan.launches_projectile() && new.plan.launches_projectile();
            if same && age > ONE_HIT || both_shoot && age > one_use {
                appearances.supersede(old.appearance);
            }
        }
    }

    /// Whether a script has yet to launch a projectile that brings `hit`. The
    /// scripts of a numbered blow are those its event started, and those of the
    /// use, such as the loop of a channel.
    pub fn may_launch(&self, now: f32, appearances: &FxAppearances, hit: &HeldHit) -> bool {
        self.runs.iter().any(|r| {
            r.caster == hit.by
                && r.ability == hit.ability
                && r.free.is_none()
                && r.target.is_none_or(|t| hit.targets.contains(&t))
                && match (r.plan.start, hit.blow) {
                    (Start::Hit, Some(blow)) => r.of_event(blow.event),
                    (start, _) => start != Start::End,
                }
                && appearances.may_launch(now, r.appearance)
        })
    }

    /// Notes the shots along the crosshair among those that brought a blow in
    /// this frame.
    pub(crate) fn note_shots(&mut self, now: f32, landed: &[ProjectileTriggerEvent]) {
        self.shots.retain(|s| now - s.at <= SHOT_REMEMBERED);
        for ev in landed {
            // The scripts of a miss play as they always do.
            let Some(seen) = ev.shot.seen.filter(|s| !s.scattered) else {
                continue;
            };
            self.shots.push(SeenShot {
                tx: ev.tx_id,
                caster: ev.caster,
                target: ev.target,
                ability: ev.ability,
                blow: ev.shot.brings(),
                brought: Vec::new(),
                seen,
                at: now,
                end: (ev.end != FlightEnd::Flying).then_some(ev.end),
                waiting: Vec::new(),
            });
        }
    }

    /// Finds the shot along the crosshair that brought the blow of `hit`. A use
    /// can have more blows than shots, and the last shot counts for the rest.
    pub(crate) fn note_blow(&mut self, now: f32, hit: &HeldHit) {
        let Some(blow) = hit.blow else {
            return;
        };
        let fits = |s: &SeenShot| {
            now - s.at <= viewer_bodies::held_hits::ARRIVAL_KEEP
                && s.caster == hit.by
                && s.ability == hit.ability
                && s.target.is_none_or(|t| hit.targets.contains(&t))
                && s.blow.is_none_or(|b| b.event == blow.event)
        };
        let find =
            |test: &dyn Fn(&SeenShot) -> bool| self.shots.iter().position(|s| fits(s) && test(s));
        let shot = find(&|s| s.blow == Some(blow))
            .or_else(|| find(&|s| s.brought.is_empty()))
            .or_else(|| self.shots.iter().rposition(fits));
        if let Some(i) = shot {
            self.shots[i].brought.push(blow);
        }
    }

    /// Notes which of those shots have ended, and plays the impacts that waited
    /// for them.
    fn end_shots(
        &mut self,
        commands: &mut Commands,
        now: f32,
        events: &[ProjectileTriggerEvent],
        appearances: &mut FxAppearances,
        shake: &mut FxCameraShake,
        game: Option<&Game>,
    ) {
        for ev in events.iter().filter(|ev| ev.end != FlightEnd::Flying) {
            let Some(shot) = self.shots.iter_mut().find(|s| s.tx == ev.tx_id) else {
                continue;
            };
            shot.end = Some(ev.end);
            let waiting = std::mem::take(&mut shot.waiting);
            let Some(on) = shot.seen.on.filter(|_| ev.end == FlightEnd::Body) else {
                continue;
            };
            for late in waiting {
                let spec = &late.spec;
                let cue = FxCue {
                    target: Some(on),
                    ..late.cue
                };
                // The run that asked for it can be over, so it gets an
                // appearance of its own.
                let hold = late.plan.effects_hold();
                let key = appearances.begin_script(now, &cue, hold, None, false);
                appearances.fresh.push(key);
                let ent = spawn_cue_effect(commands, spec.clone(), &cue, Some(key), shake, game);
                override_target_bone(commands, ent, &late.bones);
                if let Some(spot) = shot.seen.spot {
                    let cmd = &late.plan.script.effects[late.effect];
                    move_to_spot(commands, ent, on, (cmd, spec), late.bones, spot);
                }
            }
        }
    }

    /// Starts the runs a cue begins, or feeds a hit to the runs of its use.
    /// `blows` are the blows the cue stands for (see [`group_blows`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn cue(
        &mut self,
        commands: &mut Commands,
        now: f32,
        cue: &FxCue,
        blows: &[(Option<Blow>, Option<i64>)],
        plans: &[Arc<ScriptPlan>],
        appearances: &mut FxAppearances,
        shake: &mut FxCameraShake,
        game: Option<&Game>,
        instances: &mut Query<(Entity, &mut FxInstance)>,
    ) {
        if !cue.on_hit {
            self.uses.retain(|_, used| now - *used <= SWING_OVER);
            self.uses.insert((cue.caster, cue.ability), now);
        }
        let debuff = game
            .and_then(|g| g.world.ability(cue.ability))
            .and_then(|d| d.debuff)
            .map(|(id, _)| id);
        let free = game
            .filter(|_| !cue.on_hit && cue.target.is_none())
            .and_then(|g| {
                viewer_bodies::driven::free_shot(g, cue.caster, cue.ability).or_else(|| {
                    // A staged scene shoots at a place where nobody stands. Its
                    // scripts are no abilities of the fight.
                    let point = cue.ground_pos?;
                    g.world.ability(cue.ability).is_none().then_some(FreeShot {
                        point,
                        surface: false,
                    })
                })
            });
        if cue.on_hit && !matches!(cue.part, HitPart::Effects | HitPart::Looks) {
            // The hit plays the landing itself.
            self.landings.heard_hit(cue.caster, cue.ability);
            // The hit's results go to the runs of the same use. A later hit of
            // a run that already has one, as each tick of a channel, lets the
            // steps that launch nothing play once more. It adds no bolt.
            for r in &mut self.runs {
                if r.caster == cue.caster
                    && r.ability == cue.ability
                    && r.plan.start == Start::Use
                    && r.over.is_none()
                    && !r.run.ended()
                    && !appearances.stopped(r.appearance)
                {
                    for landing in blows {
                        r.add(*landing);
                    }
                    // Hits in the same frame are the blows of one volley or the
                    // targets of one area attack, not later ticks.
                    if r.hits > 0 && now - r.last_hit > 0.05 {
                        r.run.replay(&r.plan.script);
                    }
                    r.hits += 1;
                    r.last_hit = now;
                }
            }
        }
        let which = match cue.part {
            HitPart::Result => Which::Launching,
            HitPart::Effects => Which::Waiting,
            _ => Which::All,
        };
        let start = if cue.on_hit { Start::Hit } else { Start::Use };
        let cue = &FxCue {
            ground_pos: free.map(|shot| shot.point).or(cue.ground_pos),
            ..*cue
        };
        self.start_plans(
            commands,
            now,
            cue,
            blows,
            which,
            start,
            plans,
            appearances,
            shake,
            game,
            instances,
            debuff,
            free,
        );
        // An attack without a target gets no hit cue, so its landing is found
        // here. An attack that has no cast or channel lands at once.
        if let Some(shot) = free
            && !self
                .landings
                .wait_for(game.map(|g| &g.world), cue.caster, cue.ability, shot)
        {
            self.land_free(
                commands,
                now,
                (cue.caster, cue.ability, shot),
                appearances,
                shake,
                game,
                instances,
            );
        }
    }

    /// Lands every cast that finished and every channel tick that fell since
    /// the last frame, of the attacks without a target.
    pub(super) fn land_free_shots(
        &mut self,
        commands: &mut Commands,
        now: f32,
        appearances: &mut FxAppearances,
        shake: &mut FxCameraShake,
        game: Option<&Game>,
        instances: &mut Query<(Entity, &mut FxInstance)>,
    ) {
        for landed in self.landings.landed(game.map(|g| &g.world)) {
            self.land_free(commands, now, landed, appearances, shake, game, instances);
        }
    }

    /// One landing of an attack without a target. It does what a plain hit
    /// does for the caster and for the shot, and nothing that shows on a body
    /// that is hit.
    #[allow(clippy::too_many_arguments)]
    fn land_free(
        &mut self,
        commands: &mut Commands,
        now: f32,
        (caster, ability, shot): (EntityId, AbilityId, FreeShot),
        appearances: &mut FxAppearances,
        shake: &mut FxCameraShake,
        game: Option<&Game>,
        instances: &mut Query<(Entity, &mut FxInstance)>,
    ) {
        for r in &mut self.runs {
            if r.caster == caster
                && r.ability == ability
                && r.free.is_some()
                && r.plan.start == Start::Use
                && !r.run.ended()
            {
                // As for hits, a tick adds no bolt. The body's own notes fire
                // the shots.
                if r.hits > 0 && now - r.last_hit > 0.05 {
                    r.run.replay(&r.plan.script);
                }
                r.hits += 1;
                r.last_hit = now;
            }
        }
        let cue = FxCue {
            caster,
            target: None,
            ability,
            on_hit: true,
            ground_pos: Some(shot.point),
            result: Some(EffResult::OK.0),
            part: HitPart::Whole,
            blow: None,
        };
        let plans = ability_scripts(ability);
        self.start_plans(
            commands,
            now,
            &cue,
            &[(None, cue.result)],
            Which::All,
            Start::Hit,
            &plans,
            appearances,
            shake,
            game,
            instances,
            None,
            Some(shot),
        );
    }

    /// Starts every plan of `plans` that begins at `start` and whose effect
    /// conditions let it play.
    ///
    /// The conditions of the effects are looked at once for all the blows of an
    /// event. Each plan then holds the results that its own effect asks for, in
    /// order, and starts when there is one. When a hit and a miss have a script
    /// each, the blows are shared out between them and none is shot twice.
    #[allow(clippy::too_many_arguments)]
    fn start_plans(
        &mut self,
        commands: &mut Commands,
        now: f32,
        cue: &FxCue,
        blows: &[(Option<Blow>, Option<i64>)],
        which: Which,
        start: Start,
        plans: &[Arc<ScriptPlan>],
        appearances: &mut FxAppearances,
        shake: &mut FxCameraShake,
        game: Option<&Game>,
        instances: &mut Query<(Entity, &mut FxInstance)>,
        debuff: Option<AbilityId>,
        free: Option<FreeShot>,
    ) {
        // One run of each effect program per cue, shared by its plans.
        let random = self.random();
        let mut runs: Vec<(*const EffectProgram, Vec<Play>)> = Vec::new();
        // The blows that each plan may play.
        let open: Vec<Vec<Landing>> = plans
            .iter()
            .map(|plan| {
                let takes = match which {
                    Which::All => true,
                    Which::Launching => plan.launches_projectile(),
                    Which::Waiting => !plan.launches_projectile(),
                };
                if plan.start != start
                    || !takes
                    || cue.part == HitPart::Looks && !is_range_gated_look(plan)
                {
                    return Vec::new();
                }
                let Some(gate) = &plan.gate else {
                    return blows.to_vec();
                };
                let key = Arc::as_ptr(&gate.program);
                if !runs.iter().any(|(k, _)| *k == key) {
                    let state = effect_state(
                        game,
                        cue.caster,
                        cue.target,
                        &weapons_of(cue.caster, plan),
                        random,
                        start == Start::Hit,
                        free,
                    );
                    runs.push((key, gate.program.plays(&state)));
                }
                let plays = &runs.iter().find(|(k, _)| *k == key).unwrap().1;
                let open: Vec<Landing> = blows
                    .iter()
                    .filter(|(_, result)| gate.open(plays, *result))
                    .copied()
                    .collect();
                if open.is_empty() && log_on() {
                    println!(
                        "script {} ({start:?}): its effect conditions do not pass",
                        plan.name
                    );
                }
                open
            })
            .collect();
        // The flurry blows the damage of each open script site lands.
        let hit_sites: Vec<(*const EffectProgram, Site, &str)> = plans
            .iter()
            .zip(&open)
            .filter(|(_, open)| {
                start == Start::Hit && cue.part != HitPart::Looks && !open.is_empty()
            })
            .filter_map(|(plan, _)| {
                let gate = plan.gate.as_ref()?;
                Some((Arc::as_ptr(&gate.program), gate.site, plan.name.as_str()))
            })
            .collect();
        // A script two sub-effects play starts once for a cue.
        let mut started: Vec<&str> = Vec::new();
        let event = cue.blow.map(|b| b.event).filter(|_| start == Start::Hit);
        for (plan, open_here) in plans.iter().zip(&open) {
            if open_here.is_empty() || started.iter().any(|n| n.eq_ignore_ascii_case(&plan.name)) {
                continue;
            }
            let look_plan = is_range_gated_look(plan);
            // Its blows are those that any of its sub-effects lets it play.
            let same = |other: &ScriptPlan| other.name.eq_ignore_ascii_case(&plan.name);
            let own: Vec<Landing> = blows
                .iter()
                .filter(|landing| {
                    plans
                        .iter()
                        .zip(&open)
                        .any(|(other, open)| same(other) && open.contains(landing))
                })
                .copied()
                .collect();
            // A later blow of an event goes to the run that the first one
            // started.
            if let Some(event) = event
                && let Some(before) = self
                    .events
                    .iter()
                    .find(|e| e.event == event && e.script.eq_ignore_ascii_case(&plan.name))
            {
                started.push(&plan.name);
                let key = before.appearance;
                if let Some(r) = self.runs.iter_mut().find(|r| r.appearance == key) {
                    for landing in own {
                        r.add(landing);
                    }
                    continue;
                }
                if plan.launches_projectile() {
                    continue;
                }
                // The run is over, so this blow gets its impact from a new one.
                self.events.retain(|e| e.appearance != key);
            }
            if free.is_some() && start == Start::Hit && !free_shot::plays_landing(&plan.script) {
                continue;
            }
            started.push(&plan.name);
            let launches = plan.launches_projectile();
            let appearance =
                appearances.begin_script(now, cue, plan.effects_hold(), debuff, launches);
            if let Some(event) = event {
                self.events.push(Started {
                    event,
                    script: plan.name.clone(),
                    appearance,
                    at: now,
                });
            }
            if look_plan {
                appearances.mark_look(appearance);
            }
            appearances.fresh.push(appearance);
            // A use has no result yet.
            let own: Vec<Landing> = own.into_iter().filter(|(_, r)| r.is_some()).collect();
            let mut run = Run::new(&plan.script);
            run.add_results(own.iter().filter_map(|(_, r)| r.map(EffResult)));
            if log_on() {
                let h = plan.effects_hold();
                println!(
                    "script {} ({start:?}): animation {}, projectile {}, buff {}",
                    plan.name, h.animation, h.projectile, h.buff
                );
            }
            let used = self.uses.get(&(cue.caster, cue.ability));
            let since = match start {
                Start::End => SWING_OVER,
                _ => JUST_USED,
            };
            let swings = start != Start::Use && used.is_some_and(|used| now - used <= since);
            self.runs.push(LiveRun {
                swings,
                plan: plan.clone(),
                run,
                caster: cue.caster,
                target: cue.target,
                ability: cue.ability,
                ground_pos: cue.ground_pos,
                appearance,
                handles: HashMap::new(),
                born: now,
                fresh: true,
                began: false,
                hits: u32::from(cue.on_hit),
                last_hit: now,
                free,
                blows: own.iter().map(|(blow, _)| *blow).collect(),
                over: None,
            });
            let i = self.runs.len() - 1;
            self.supersede_older(i, appearances);
            let ctx = self.context(game, i);
            let r = &mut self.runs[i];
            let out = r.run.start(&r.plan.script, &ctx);
            let played = !out.is_empty();
            let mut fx = Effects {
                commands,
                shake,
                game,
                shots: &mut self.shots,
                rolled: &mut self.rolled,
                metal: &self.metal,
                heard: None,
            };
            apply(&mut fx, r, &ctx, out, instances, "start", None);
            if played {
                keep_shooting(r, now, appearances);
            }
        }
        // The body repeats its clip for the blows of a flurry. A script that
        // launches the shots asks for each of its clips itself, so the body
        // must not add more.
        if (cue.blow.is_some() || free.is_some())
            && viewer_bodies::fx::ability_shots_scripted(cue.ability)
        {
            return;
        }
        // One count per effect program; the program with the most blows
        // decides.
        let blows = plans
            .iter()
            .filter_map(|p| p.gate.as_ref())
            .filter(|g| {
                hit_sites
                    .iter()
                    .any(|(k, _, _)| *k == Arc::as_ptr(&g.program))
            })
            .map(|g| {
                let key = Arc::as_ptr(&g.program);
                let sites: Vec<(Site, &str)> = hit_sites
                    .iter()
                    .filter(|(k, _, _)| *k == key)
                    .map(|(_, s, n)| (*s, *n))
                    .collect();
                swtor_combat_data::effect_program::flurry_blows(&g.program, &sites)
            })
            .max()
            .unwrap_or(1);
        if blows >= 2 {
            if log_on() {
                println!(
                    "hit of ability {} by #{} lands as {blows} flurry blows",
                    cue.ability.0, cue.caster.0
                );
            }
            viewer_bodies::driven::push_flurry_hit(viewer_bodies::driven::FlurryHit {
                who: cue.caster,
                ability: cue.ability,
                blows,
            });
        }
    }
}

/// Keeps the appearance of a run that shoots once for each result, for as long
/// as it has results left. An enemy's burst asks for its next clip when the one
/// before blends out.
fn keep_shooting(r: &LiveRun, now: f32, appearances: &mut FxAppearances) {
    if r.plan.script.replays_appearance && r.plan.launches_projectile() {
        let left = r.run.results_left() > 0 && !r.run.terminated();
        appearances.has_results(now, r.appearance, left);
    }
}

/// Whether a command sends a projectile from the target back to the shooter, as
/// a deflected bolt.
fn returns(cmd: &fmt_swtor::gom::epp::PlayFx) -> bool {
    use fmt_swtor::gom::epp::{ActorRole, Who};
    let from = free_shot::on_target(cmd.fx_caster_role) || cmd.fx_caster == Some(Who::Target);
    let to = cmd.fx_target_role == Some(ActorRole::Caster) || cmd.fx_target == Some(Who::Caster);
    cmd.is_projectile() && from && to
}

trait Hold {
    fn effects_hold(&self) -> swtor_combat_data::fx::AppearanceHold;
}

impl Hold for ScriptPlan {
    /// What holds the script's appearance. Every resolved effect of a plan
    /// carries the same hold.
    fn effects_hold(&self) -> swtor_combat_data::fx::AppearanceHold {
        self.effects
            .iter()
            .flatten()
            .map(|e| e.appearance_hold)
            .next()
            .unwrap_or(swtor_combat_data::fx::AppearanceHold {
                known: true,
                animation: self
                    .script
                    .actions
                    .iter()
                    .any(|a| a.who == fmt_swtor::gom::epp::Who::Caster && !a.overlay),
                projectile: false,
                buff: false,
            })
    }
}

/// Lets an effect use the first of `bones` that its target has.
fn override_target_bone(commands: &mut Commands, ent: Entity, bones: &[String]) {
    if bones.is_empty() {
        return;
    }
    let bones = bones.join(",");
    commands.queue(move |world: &mut World| {
        if let Some(mut inst) = world.get_mut::<FxInstance>(ent) {
            inst.target_bone_override = Some(bones);
        }
    });
}

/// Moves an impact to the place on the body `on` where its shot landed. An
/// effect that also has a part on the shooter stays at the bone it was meant
/// for.
fn move_to_spot(
    commands: &mut Commands,
    ent: Entity,
    on: EntityId,
    (cmd, spec): (
        &fmt_swtor::gom::epp::PlayFx,
        &swtor_combat_data::fx::ResolvedFx,
    ),
    bones: Vec<String>,
    spot: AimPoint,
) {
    let from_target = free_shot::on_target(cmd.fx_caster_role)
        || cmd.fx_caster == Some(fmt_swtor::gom::epp::Who::Target);
    if from_target || !free_shot::uses_caster(spec) {
        commands.queue(move |world: &mut World| {
            super::place::put_on_spot(world, ent, on, &bones, spot);
        });
    }
}

/// Does what a run's steps asked for. `flown` is the projectile's event that
/// the steps answer, if any. The answer says whether a projectile was launched
/// and whether the caster plays an animation.
fn apply(
    fx: &mut Effects,
    r: &mut LiveRun,
    ctx: &Context,
    out: Vec<Output>,
    instances: &mut Query<(Entity, &mut FxInstance)>,
    why: &str,
    flown: Option<&ProjectileTriggerEvent>,
) -> Applied {
    let mut applied = Applied::default();
    if out.is_empty() {
        return applied;
    }
    // The number of the shot for each blow that this event shoots.
    let mut numbers: Vec<(usize, u64)> = Vec::new();
    let cue = FxCue {
        caster: r.caster,
        target: r.target,
        ability: r.ability,
        on_hit: r.plan.start != Start::Use,
        ground_pos: r.ground_pos,
        result: None,
        part: HitPart::Whole,
        blow: None,
    };
    // Effects from the end of a run outlive its appearance (inferred). So do
    // those of a projectile that the end of the run launched.
    let over = r.run.ended() || r.over.is_some();
    let appearance = (!over).then_some(r.appearance);
    let script = &r.plan.script;
    for o in out {
        match o {
            Output::Effect(i) => {
                let cmd = &script.effects[i];
                // What was current when the step ran: the run may have moved
                // on to another result since.
                let Some(begun) = r.run.take_start(i) else {
                    continue;
                };
                if log_on() {
                    println!(
                        "script {} {why}: step {} effect {}",
                        r.plan.name, cmd.step, cmd.fx
                    );
                }
                let Some(Some(base)) = r.plan.effects.get(i) else {
                    continue;
                };
                let is_projectile = cmd.is_projectile();
                let impact = if is_projectile {
                    Impact::Usual
                } else {
                    let blow = r.blows.get(begun.blow).copied().flatten();
                    let kind = (base.is_looping, begun.target_bone.is_some());
                    impact_of(cmd, kind, flown, blow, fx.shots)
                };
                // A blaster shot strikes sparks from a body of metal only. A
                // lightsaber that turns the shot away always gives off sparks.
                let struck = (!is_projectile
                    && !matches!(begun.result, EffResult::PARRY | EffResult::DEFLECT)
                    && base.has_sparks()
                    && shot_struck(fx.game, r, flown))
                .then(|| match &impact {
                    Impact::On(on, _) => Some(*on),
                    Impact::Later(shot) => fx.shots[*shot].seen.on,
                    _ => flown.and_then(|ev| ev.shot.seen?.on).or(r.target),
                })
                .flatten();
                // The variables still hold what the step rolled. No script of
                // the game rolls a variable again in the same event after an
                // effect has read it.
                let look = Look {
                    hue: hue_of(script, i, &r.run, ctx),
                    dull: struck.is_some_and(|on| !fx.is_metal(on)),
                };
                let mut spec = fx.rolled.effect(&r.plan, i, base, &r.run, look);
                if struck.is_some() && spec.has_sparks() {
                    // The body has no surface to ask, so the sparks fly back
                    // towards the shooter.
                    let way = flown.map_or(Vec3::ZERO, |ev| ev.direction);
                    super::sparks::scatter(Arc::make_mut(&mut spec), -way, way);
                }
                let spec = &spec;
                // An impact plays where the weapon touched the target.
                let on_skin = (impact == Impact::Usual)
                    .then(|| {
                        let on = r.target.filter(|on| *on != r.caster)?;
                        let named = (begun.caster_bone.as_deref(), begun.target_bone.as_deref());
                        let bones = blow_on_trunk(cmd, spec, begun.result, named)?;
                        let touch = touch_of(fx.game, r, &begun, fx.heard, flown)?;
                        // The note of a clip says that its blow lands now.
                        let fresh = r.swings && fx.heard.is_none() && r.plan.start == Start::Hit;
                        Some(OnSkin {
                            on,
                            touch,
                            bones,
                            fresh,
                            waited: 0.0,
                        })
                    })
                    .flatten();
                // An effect on a body that a shot without a target reached plays
                // there, although the fight knows no target.
                if let Some(shot) = r.free
                    && !matches!(impact, Impact::On(..))
                    && !free_shot::plays(cmd, spec, r.plan.start, shot)
                {
                    continue;
                }
                // A looping effect started after its appearance ended would
                // never be stopped, so the end of a run starts none (inferred).
                if appearance.is_none() && spec.is_looping && !is_projectile {
                    continue;
                }
                // The answer to a returned bolt launches nothing, or two
                // fighters could send one bolt back and forth forever.
                if is_projectile && flown.is_some_and(|ev| ev.shot.returning) {
                    continue;
                }
                // A shot that is not drawn at its target flies on, so the target
                // sends nothing back.
                if returns(cmd) && flown.is_some_and(|ev| ev.shot.elsewhere().is_some()) {
                    continue;
                }
                // A shot that is drawn at another body than its target plays its
                // impact on the surroundings where it reached that body.
                if let Some(ev) = flown.filter(|ev| ev.end == FlightEnd::Body && ev.free.is_none())
                    && ev.shot.elsewhere().is_some()
                    && cmd.fx_target_role == Some(fmt_swtor::gom::epp::ActorRole::World)
                {
                    let mut there = (**spec).clone();
                    // The impact sounds like the body that it is on.
                    there.on_body = ev.shot.seen.and_then(|seen| seen.on).map(|on| on.0);
                    viewer_bodies::fx::spawn_world_fx(fx.commands, there, ev.position);
                    continue;
                }
                // Nothing on the target plays for a projectile that ended in
                // the air. What it plays in the world, it plays there.
                if let Some(ev) = flown.filter(|ev| ev.end == FlightEnd::Air) {
                    use fmt_swtor::gom::epp::ActorRole;
                    if free_shot::on_target(cmd.fx_target_role) {
                        continue;
                    }
                    if cmd.fx_target_role == Some(ActorRole::World) {
                        let fx_there = (**spec).clone();
                        viewer_bodies::fx::spawn_world_fx(fx.commands, fx_there, ev.position);
                        continue;
                    }
                }
                let bones = || {
                    let bone = begun.target_bone.as_deref().unwrap_or("");
                    swtor_combat_data::fx::bone_list(bone)
                };
                let (cue, spot) = match impact {
                    Impact::Usual => (cue, None),
                    Impact::Nowhere => continue,
                    Impact::On(on, spot) => {
                        let there = FxCue {
                            target: Some(on),
                            ..cue
                        };
                        (there, spot.map(|spot| (on, bones(), spot)))
                    }
                    Impact::Later(shot) => {
                        fx.shots[shot].waiting.push(LateImpact {
                            plan: r.plan.clone(),
                            effect: i,
                            spec: spec.clone(),
                            cue,
                            bones: bones(),
                        });
                        continue;
                    }
                };
                let ent = spawn_cue_effect(
                    fx.commands,
                    spec.clone(),
                    &cue,
                    appearance,
                    fx.shake,
                    fx.game,
                );
                if let Some(on_skin) = on_skin {
                    fx.commands.entity(ent).insert(on_skin);
                }
                // An effect without a bone of its own would roll one by itself.
                // It takes the bone that its script has rolled.
                let rolled_bone = r
                    .run
                    .var("varTargetBone")
                    .filter(|_| spot.is_none() && !spec.rolled_target_bones.is_empty())
                    .map(str::to_string);
                if let Some((on, bones, spot)) = spot {
                    move_to_spot(fx.commands, ent, on, (cmd, spec), bones, spot);
                }
                // A projectile command launches a carrier that the effect
                // rides on. Any other command's bones go into the effect's
                // caster and target blocks, where they override the nodes'
                // own bones.
                let launch = is_projectile.then(|| {
                    applied.launched = true;
                    let number = match numbers.iter().find(|(blow, _)| *blow == begun.blow) {
                        Some((_, number)) => *number,
                        None => {
                            let number = NEXT_SHOT.fetch_add(1, Ordering::Relaxed);
                            numbers.push((begun.blow, number));
                            number
                        }
                    };
                    launch_order(fx.game, r, ctx, cmd, &begun, number)
                });
                let (cb, tb) = if is_projectile {
                    (None, rolled_bone)
                } else {
                    (
                        begun
                            .caster_bone
                            .or_else(|| off_hand_muzzle(cmd.fx_caster_role)),
                        begun
                            .target_bone
                            .or(rolled_bone)
                            .or_else(|| off_hand_muzzle(cmd.fx_target_role)),
                    )
                };
                fx.commands.queue(move |world: &mut World| {
                    if let Some(mut inst) = world.get_mut::<FxInstance>(ent) {
                        inst.launch = launch;
                        if cb.as_deref().is_some_and(|b| !b.trim().is_empty()) {
                            inst.caster_bone_override = cb;
                        }
                        if tb.as_deref().is_some_and(|b| !b.trim().is_empty()) {
                            inst.target_bone_override = tb;
                        }
                    }
                });
                if let Some(h) = cmd.handle.as_deref().filter(|h| !h.is_empty()) {
                    r.handles
                        .entry(h.to_ascii_lowercase())
                        .or_default()
                        .push(ent);
                }
            }
            Output::Stop(handle) => {
                if log_on() {
                    println!("script {} {why}: stop {handle}", r.plan.name);
                }
                for ent in r
                    .handles
                    .remove(&handle.to_ascii_lowercase())
                    .unwrap_or_default()
                {
                    match instances.get_mut(ent) {
                        Ok((_, mut inst)) => {
                            remove_instance_quiet(fx.commands, ent, &mut inst);
                        }
                        Err(_) => {
                            fx.commands.entity(ent).try_despawn();
                        }
                    }
                }
            }
            Output::Shake(i) => {
                let sh = &script.camera_shakes[i];
                if sh.magnitude <= 0.0001 || sh.duration <= 0.01 {
                    continue;
                }
                let actor = match sh.actor {
                    Some(fmt_swtor::gom::epp::ActorRole::Caster) => 3u8,
                    Some(fmt_swtor::gom::epp::ActorRole::Target) => 4,
                    _ => 2,
                };
                let player = fx.game.and_then(|g| g.world.units.first().map(|u| u.id));
                let allowed = match actor {
                    3 => player.is_none_or(|p| p == r.caster),
                    4 => player.is_none_or(|p| r.target == Some(p)),
                    _ => true,
                };
                if allowed {
                    let seed = CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    fx.shake.active.push(ActiveShake::new(
                        sh.magnitude,
                        sh.duration,
                        0.0,
                        actor,
                        seed,
                    ));
                }
            }
            Output::Voice(i) | Output::Weapon(i) => {
                // Without a target there is nobody to cry out, and no other
                // weapon to draw or to put away.
                let actor = if matches!(o, Output::Voice(_)) {
                    script.voice_cues.get(i).and_then(|v| v.actor)
                } else {
                    script.weapon_events.get(i).and_then(|w| w.actor)
                };
                if r.free.is_some() && free_shot::on_target(actor) {
                    continue;
                }
                let list = if matches!(o, Output::Voice(_)) {
                    &r.plan.voices
                } else {
                    &r.plan.weapons
                };
                if let Some(Some(spec)) = list.get(i) {
                    spawn_cue_effect(fx.commands, spec.clone(), &cue, None, fx.shake, fx.game);
                }
            }
            Output::Action(i) => {
                // A caster animation goes to the caster's body, with the
                // clips the action table names for it. Any other action, an
                // overlay or one on the target, goes to that body, which
                // picks its clip from its own action table and networks.
                let a = &script.actions[i];
                let choices = r.plan.action_clips.get(i).cloned().unwrap_or_default();
                if log_on() {
                    println!(
                        "script {} {why}: step {} action {:?} {}{} ({} clip choices)",
                        r.plan.name,
                        a.step,
                        a.who,
                        a.action,
                        if a.overlay { " (overlay)" } else { "" },
                        choices.len()
                    );
                }
                use fmt_swtor::gom::epp::Who;
                if a.who == Who::Caster && !a.overlay {
                    applied.animates = true;
                    viewer_bodies::driven::push_script_action(
                        viewer_bodies::driven::ScriptAction {
                            who: r.caster,
                            ability: r.ability,
                            action: a.action.clone(),
                            choices,
                        },
                    );
                    continue;
                }
                match viewer_bodies::driven::target_action(
                    a,
                    r.caster,
                    r.target,
                    r.ability,
                    r.run.result().0,
                ) {
                    Ok(t) => viewer_bodies::driven::push_target_action(t),
                    Err(why_not) => {
                        if log_on() {
                            println!(
                                "script {} {why}: {} plays nothing: {why_not}",
                                r.plan.name, a.action
                            );
                        }
                    }
                }
            }
        }
    }
    applied
}

/// What [`apply`] did.
#[derive(Default)]
struct Applied {
    launched: bool,
    animates: bool,
}

/// The launch that the projectile command `cmd` of the run `r` asks for.
fn launch_order(
    game: Option<&Game>,
    r: &LiveRun,
    ctx: &Context,
    cmd: &fmt_swtor::gom::epp::PlayFx,
    begun: &swtor_combat_data::appearance_script::EffectStart,
    number: u64,
) -> super::place::LaunchOrder {
    use super::place::{Course, LaunchOrder, course};
    use fmt_swtor::gom::epp::{ActorRole, ProjectileTrajectory, Who};
    let to_m = swtor_combat_data::fx::FX_TO_METRES;
    let returning = returns(cmd);
    let to_shooter =
        cmd.fx_target_role == Some(ActorRole::Caster) || cmd.fx_target == Some(Who::Caster);
    let own_target = r.target == Some(r.caster) || to_shooter && !returning;
    let mut course = course(
        cmd.projectile_trajectory,
        begun.result,
        cmd.fx_target_role == Some(ActorRole::GroundTarget),
        to_shooter,
        own_target,
    );
    let units = game.and_then(|g| Some((g.world.unit(r.caster)?, g.world.unit(r.target?)?)));
    // A shot at someone the shooter does not see misses.
    let blind = course == Course::Homing
        && !returning
        && cmd.projectile_trajectory == ProjectileTrajectory::Default
        && game
            .zip(units)
            .is_some_and(|(g, (from, to))| g.world.sight_to(from, to));
    if blind {
        course = Course::Scatter;
    }
    // The fight's own flight time, where the command asks for it. A bolt that
    // comes back has none.
    let server_time = game
        .zip(units)
        .filter(|_| cmd.projectile_server_time && !returning)
        .and_then(|(g, (from, to))| {
            let travel = g.world.ability(r.ability)?.travel?;
            let cm = from.position.iter().zip(&to.position);
            let cm = cm.map(|(a, b)| i64::from(a - b).pow(2)).sum();
            Some(travel.flight(sim::isqrt(cm)) as f32 / 1000.0)
        });
    let bones = |bone: Option<&str>| swtor_combat_data::fx::bone_list(bone.unwrap_or(""));
    let caster_bones = bones(
        begun
            .caster_bone
            .as_deref()
            .or_else(|| weapon_bone(cmd.fx_caster_role)),
    );
    // The player's shots go where the crosshair points. A grenade leaves from the
    // hand, and is no shot.
    let from_gun = matches!(
        cmd.fx_caster_role,
        Some(ActorRole::CasterPrimaryRanged | ActorRole::CasterSecondaryRanged)
    ) || caster_bones
        .iter()
        .any(|b| b.to_ascii_lowercase().contains("muzzle"));
    let crosshair = from_gun
        && !returning
        && !to_shooter
        && !own_target
        && course != Course::Ground
        && cmd.fx_target_role != Some(ActorRole::GroundTarget)
        && game
            .is_some_and(|g| crate::bolt_hits::follows_crosshair(g, r.caster, r.target, r.ability));
    LaunchOrder {
        name: cmd.projectile_name.clone().unwrap_or_default(),
        caster_bones,
        target_bones: bones(begun.target_bone.as_deref()),
        crosshair,
        speed: cmd.projectile_speed.unwrap_or(0.0) * to_m,
        constant_time: cmd.projectile_constant_time,
        server_time,
        start_offset: cmd.projectile_start_offset * to_m,
        // The number is a time, although its name says distance.
        near_secs: cmd.projectile_near_distance.unwrap_or(0.0),
        course,
        in_cover: !returning && units.is_some_and(|(_, to)| to.in_cover),
        shot: Shot {
            run: Some(r.appearance),
            number,
            blow: r.blows.get(begun.blow).copied().flatten(),
            on_use: r.plan.start == Start::Use,
            // Until the fight has given a result, the script only assumes one.
            result: (!r.blows.is_empty()).then_some(begun.result),
            hue: hue_of(&r.plan.script, begun.effect, &r.run, ctx),
            returning,
            blind,
            seen: None,
        },
        free: r.free,
    }
}

/// Whether an effect of the run shows a blaster shot that struck a body.
fn shot_struck(game: Option<&Game>, r: &LiveRun, flown: Option<&ProjectileTriggerEvent>) -> bool {
    let landed = match flown {
        Some(ev) => ev.end == FlightEnd::Body,
        None => r.plan.start == Start::Hit,
    };
    let ability = game.and_then(|g| g.world.ability(r.ability));
    landed && free_shot::holds_gun(r.caster) && ability.is_none_or(crate::bolt_hits::fires_gun)
}

/// What touched the target when the effect `begun` shows a hit on it. `None` when
/// nothing did, as for a Force power, an area or damage over time.
fn touch_of(
    game: Option<&Game>,
    r: &LiveRun,
    begun: &swtor_combat_data::appearance_script::EffectStart,
    heard: Option<Heard>,
    flown: Option<&ProjectileTriggerEvent>,
) -> Option<Touch> {
    use sim::resolve::Attack;
    if let Some(ev) = flown {
        if ev.shot.returning || ev.direction == Vec3::ZERO {
            return None;
        }
        let step = ev.direction * crate::bolt_hits::LINE;
        return match (ev.kind, ev.end) {
            (ProjectileTriggerKind::Collide, FlightEnd::Body) => Some(Touch::Line {
                from: ev.position - step,
                to: ev.position,
            }),
            // It has still some way to go.
            (ProjectileTriggerKind::Near, FlightEnd::Flying) => Some(Touch::Line {
                from: ev.position,
                to: ev.position + step,
            }),
            _ => None,
        };
    }
    let def = game?.world.ability(r.ability)?;
    let by = r.caster;
    if crate::bolt_hits::fires_gun(def) && free_shot::holds_gun(by) {
        // A hit without a blow is a tick of damage over time.
        let blow = r.blows.get(begun.blow).copied().flatten();
        return (r.plan.start == Start::Hit && blow.is_some()).then_some(Touch::Shot { by });
    }
    // Some Force and tech attacks strike with the weapon. Their damage changes the
    // weapon's damage by a share.
    let swung = match def.attack {
        Attack::Melee => true,
        Attack::Ranged => false,
        Attack::Force | Attack::Tech => def
            .formula
            .is_some_and(|f| f.amount_modifier > -1.0 && f.amount_modifier != 0.0),
    };
    // A bleed goes on after the swing that caused it. A swing that starts in this
    // frame has no clip yet.
    let swings = r.swings || super::appearance::caster_action(by) == Some(r.ability);
    if !swung || !swings {
        return None;
    }
    let left = match heard {
        // The begin, the end and the blend out of a clip are no blows.
        Some(Heard::Caster(0..=2) | Heard::Target(_)) => return None,
        Some(Heard::Caster(note)) => super::contact::hand_of_note(note),
        // Some impacts belong to the script that plays as the ability ends. An
        // effect over time ends later, when the swing is over.
        None if matches!(r.plan.start, Start::Hit | Start::End) => None,
        None => return None,
    };
    Some(Touch::Blade { by, left })
}

/// The weapon slots of the caster. The body says what it holds. The plan's own
/// slots are those of whoever the plan was read for, and characters can share
/// an ability.
fn weapons_of(caster: EntityId, plan: &ScriptPlan) -> Vec<(i64, i64)> {
    let held = viewer_bodies::driven::body_weapon_slots(caster);
    if held.is_empty() {
        plan.caster_weapons.clone()
    } else {
        held
    }
}

/// Ends the effects whose own projectile has ended, at a body, a place, a wall
/// or in the air. SWTOR ends a projectile's effect with its flight, the way a
/// script's `StopFX` does. The near event ends nothing. The run that launched
/// it goes on, with its impact steps and its later shots.
fn end_flown(
    commands: &mut Commands,
    events: &[ProjectileTriggerEvent],
    instances: &mut Query<(Entity, &mut FxInstance)>,
) {
    let landed: HashSet<_> = events
        .iter()
        .filter(|ev| ev.end != FlightEnd::Flying)
        .map(|ev| ev.tx_id)
        .collect();
    if landed.is_empty() {
        return;
    }
    for (ent, mut inst) in instances {
        if inst.carrier_flight.is_some_and(|f| landed.contains(&f.tx)) {
            remove_instance_quiet(commands, ent, &mut inst);
        }
    }
}

/// Removes an effect at once. One that has started is left to the effect
/// step, which stops its sounds as it removes it.
fn remove_instance_quiet(commands: &mut Commands, ent: Entity, inst: &mut FxInstance) {
    if inst.started {
        inst.appearance = None;
        inst.max_age = inst.age;
        return;
    }
    for child in inst.owned.drain(..) {
        commands.entity(child).try_despawn();
    }
    inst.appearance = None;
    commands.entity(ent).try_despawn();
}

/// Feeds the notes, projectile events and appearance ends of this frame to
/// the live runs.
#[allow(clippy::too_many_arguments)]
pub fn step_scripts(
    mut commands: Commands,
    time: Res<Time>,
    mut scripts: ResMut<FxScripts>,
    mut appearances: ResMut<FxAppearances>,
    mut shake: ResMut<FxCameraShake>,
    game: Option<Res<Game>>,
    mut oracle: ResMut<ProjectileOracle>,
    install: Option<Res<SharedInstall>>,
    walk: Option<Res<viewer::Walk>>,
    mut instances: Query<(Entity, &mut FxInstance)>,
) {
    let now = time.elapsed_secs();
    let game = game.as_deref();
    let scripts = &mut *scripts;
    if scripts.rolled.install.is_none() {
        scripts.rolled.install = install.as_deref().map(|i| i.0.clone());
    }
    // Notes, stamped with the ability animation each body was playing, and
    // forwarded to live `.fxspec` instances on that body without consuming them.
    for (who, note) in take_body_notes() {
        let note_str = fmt_swtor::aam::event_name(note)
            .map(str::to_string)
            .unwrap_or_else(|| note.to_string());
        for (_, mut inst) in &mut instances {
            if inst.caster == who {
                inst.push_animation_note(note_str.clone());
            }
        }
        scripts.recent.push(Note {
            who,
            playing: super::appearance::caster_action(who),
            note,
            at: now,
            heard: Vec::new(),
        });
    }
    scripts.recent.retain(|n| now - n.at <= NOTE_REPLAY);
    scripts.events.retain(|e| now - e.at <= EVENT_KEPT);
    let projectile_events = oracle.drain_script_events();
    end_flown(&mut commands, &projectile_events, &mut instances);
    scripts.end_shots(
        &mut commands,
        now,
        &projectile_events,
        &mut appearances,
        &mut shake,
        game,
    );
    for ev in projectile_events
        .iter()
        .filter(|ev| ev.end != FlightEnd::Flying)
    {
        // A bolt and its trail strike the surroundings once.
        if ev.end == FlightEnd::Wall && ev.first {
            let batched = ev.projectile_name == crate::blaster::BATCHED_BOLT;
            let gun = batched || free_shot::holds_gun(ev.caster);
            let install = install.as_deref().map(|i| &*i.0);
            let plans = ability_scripts(ev.ability);
            if let Some(mut fx) = free_shot::impact(&plans, &ev.projectile_name, gun, install) {
                paint(&mut fx, ev.shot.hue.as_deref(), install);
                // Only a blaster shot needs metal for its sparks. The sparks of
                // a grenade are its own.
                let fires = |g: &Game| {
                    let def = g.world.ability(ev.ability);
                    def.is_none_or(crate::bolt_hits::fires_gun)
                };
                if (batched || gun && game.is_none_or(fires))
                    && let Some(walk) = &walk
                {
                    let met = super::sparks::surface(&walk.collision, ev.position, ev.direction);
                    match met {
                        Some(met) if met.sparks => {
                            super::sparks::scatter(&mut fx, met.normal, ev.direction);
                        }
                        _ => fx.remove_sparks(),
                    }
                }
                let at = free_shot::in_front(ev.came_from, ev.position);
                if log_on() {
                    println!("shot at the surroundings: impact {} at {at:?}", fx.name);
                }
                viewer_bodies::fx::spawn_world_fx(&mut commands, fx, at);
            }
        }
        if ev.shot.run.is_none() {
            appearances.projectile_arrived(now, ev.caster, ev.ability);
        }
    }
    let ended: HashMap<u64, bool> = appearances.just_ended.drain(..).collect();
    if scripts.runs.is_empty() {
        return;
    }
    let mut ending: Vec<(FxCue, Option<FreeShot>)> = Vec::new();
    for i in 0..scripts.runs.len() {
        let key = scripts.runs[i].appearance;
        // The steps that a dead or stunned shooter has not reached yet never
        // run. The same goes for a use that a newer one took over from.
        let notes = if appearances.stopped(key) {
            Vec::new()
        } else {
            scripts.notes_for(i, now)
        };
        for note in notes {
            if appearances.stopped(key) {
                break;
            }
            let ctx = scripts.context(game, i);
            let r = &mut scripts.runs[i];
            let out = match note {
                Heard::Caster(note) => r.run.caster_note(&r.plan.script, &ctx, note),
                Heard::Target(note) => r.run.target_note(&r.plan.script, &ctx, note),
            };
            let played = !out.is_empty();
            let mut fx = Effects {
                commands: &mut commands,
                shake: &mut shake,
                game,
                shots: &mut scripts.shots,
                rolled: &mut scripts.rolled,
                metal: &scripts.metal,
                heard: Some(note),
            };
            let why = format!("note {note:?}");
            let done = apply(&mut fx, r, &ctx, out, &mut instances, &why, None);
            if done.animates {
                appearances.animates_again(now, key);
            }
            if played {
                keep_shooting(r, now, &mut appearances);
            }
        }
        for ev in &projectile_events {
            // A projectile's events belong to the run that launched it. A plain
            // bolt has no run, so every run of its use hears it.
            let r = &scripts.runs[i];
            let own = match ev.shot.run {
                Some(run) => run == r.appearance,
                None => ev.caster == r.caster && ev.ability == r.ability,
            };
            // What a script plays for an arrival is a hit on a body. A shot at
            // a target that strikes a wall plays the impact above instead.
            if !own || ev.end == FlightEnd::Wall && ev.free.is_none() {
                continue;
            }
            // A shot without a target that ends in the air plays nothing.
            if ev.end == FlightEnd::Air && ev.free.is_some() {
                continue;
            }
            // A shot that is not drawn at its target brings its blow when it has
            // flown as far as the target stands. The run then hears it arrive,
            // and plays everything but the impact.
            let elsewhere = ev.free.is_none() && ev.shot.elsewhere().is_some();
            if elsewhere && ev.kind == ProjectileTriggerKind::Near {
                continue;
            }
            let mut ctx = scripts.context(game, i);
            // Only the last blow of a volley can be the one that killed.
            if ev.shot.brings().is_some_and(|b| b.index + 1 != b.of) {
                ctx.death_blow = false;
            }
            let r = &mut scripts.runs[i];
            // For a projectile that its shooter fired blindly, the script sees
            // a miss. The run's own result stays as it is.
            //
            // The run has already heard a shot that is not drawn at its target
            // arrive. A run beside it finds the impacts for the shot's real end.
            let impacts_only = elsewhere && ev.kind != ProjectileTriggerKind::Passed;
            let other = if ev.shot.blind {
                Some(EffResult::MISS)
            } else {
                impacts_only.then(|| ev.shot.result.unwrap_or(r.run.result()))
            };
            let real = other.map(|result| {
                let mut beside = Run::new(&r.plan.script);
                beside.add_result(result);
                beside.start(&r.plan.script, &ctx);
                std::mem::replace(&mut r.run, beside)
            });
            let (s, name) = (&r.plan.script, &ev.projectile_name);
            let mut out = match ev.kind {
                ProjectileTriggerKind::Collide => r.run.projectile_collide(s, &ctx, name),
                ProjectileTriggerKind::Near | ProjectileTriggerKind::Passed => {
                    r.run.projectile_near(s, &ctx, name)
                }
                ProjectileTriggerKind::Timeout => r.run.projectile_timeout(s, &ctx, name),
            };
            if impacts_only {
                let effects = &r.plan.script.effects;
                out.retain(|o| matches!(o, Output::Effect(i) if !effects[*i].is_projectile()));
            }
            let mut fx = Effects {
                commands: &mut commands,
                shake: &mut shake,
                game,
                shots: &mut scripts.shots,
                rolled: &mut scripts.rolled,
                metal: &scripts.metal,
                heard: None,
            };
            let why = "projectile";
            apply(&mut fx, r, &ctx, out, &mut instances, why, Some(ev));
            if ev.kind == ProjectileTriggerKind::Passed {
                let s = &r.plan.script;
                let out = r.run.projectile_collide(s, &ctx, &ev.projectile_name);
                apply(&mut fx, r, &ctx, out, &mut instances, why, Some(ev));
            }
            if let Some(real) = real {
                r.run = real;
            }
        }
        if scripts.runs[i].over.is_some() {
            continue;
        }
        let stopped = ended.get(&key) == Some(&true) || appearances.stopped(key);
        let too_old = now - scripts.runs[i].born > RUN_LIMIT;
        if (ended.contains_key(&key) || too_old) && scripts.runs[i].plan.start != Start::End {
            let r = &scripts.runs[i];
            if !ending
                .iter()
                .any(|(c, _)| c.caster == r.caster && c.ability == r.ability)
            {
                let cue = FxCue {
                    caster: r.caster,
                    target: r.target,
                    ability: r.ability,
                    on_hit: true,
                    ground_pos: r.ground_pos,
                    result: None,
                    part: HitPart::Whole,
                    blow: None,
                };
                ending.push((cue, r.free));
            }
        }
        if ended.contains_key(&key) || too_old {
            let ctx = scripts.context(game, i);
            let r = &mut scripts.runs[i];
            // The last steps can launch a projectile, when the animation that
            // should have launched it never played. The run as it was hears that
            // projectile land.
            let before = r.plan.launches_projectile().then(|| r.run.clone());
            let mut out = r.run.end(&r.plan.script, &ctx);
            if stopped {
                let effects = &r.plan.script.effects;
                out.retain(|o| !matches!(o, Output::Effect(i) if effects[*i].is_projectile()));
            }
            let mut fx = Effects {
                commands: &mut commands,
                shake: &mut shake,
                game,
                shots: &mut scripts.shots,
                rolled: &mut scripts.rolled,
                metal: &scripts.metal,
                heard: None,
            };
            let done = apply(&mut fx, r, &ctx, out, &mut instances, "end", None);
            if done.launched
                && let Some(before) = before
            {
                r.run = before;
                r.over = Some(now);
            }
        }
    }
    let flying = oracle.flying_runs();
    scripts.runs.retain(|r| match r.over {
        // The projectile leaves later in the frame that launches it.
        Some(since) => since == now || flying.contains(&r.appearance),
        None => !r.run.ended(),
    });
    // The end of a use removes its effects, which starts the scripts their
    // removal plays: the end of a channel or of a buff. A use is over when
    // the last of its runs has ended.
    scripts.ends_started.retain(|e| now - e.2 <= END_GROUP);
    for (cue, free) in ending {
        if scripts.runs.iter().any(|r| {
            r.caster == cue.caster
                && r.ability == cue.ability
                && r.plan.start != Start::End
                && r.over.is_none()
        }) {
            continue;
        }
        if scripts
            .ends_started
            .iter()
            .any(|e| e.0 == cue.caster && e.1 == cue.ability)
        {
            continue;
        }
        let plans = ability_scripts(cue.ability);
        if !plans.iter().any(|p| p.start == Start::End) {
            continue;
        }
        scripts.ends_started.push((cue.caster, cue.ability, now));
        let debuff = game
            .and_then(|g| g.world.ability(cue.ability))
            .and_then(|d| d.debuff)
            .map(|(id, _)| id);
        scripts.start_plans(
            &mut commands,
            now,
            &cue,
            &[(None, None)],
            Which::All,
            Start::End,
            &plans,
            &mut appearances,
            &mut shake,
            game,
            &mut instances,
            debuff,
            free,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_combat_data::appearance_script::Gate;
    use swtor_combat_data::effect_program::{
        Condition, Effect, EffectProgram, Site, SubEffect, kind,
    };

    fn dummy_plan(name: &str, start: Start, has_in_range: bool) -> Arc<ScriptPlan> {
        let mut sub0_conds = Vec::new();
        if has_in_range {
            sub0_conds.push(Condition {
                key: 1,
                kind: kind::IN_RANGE,
                negated: false,
                actor: None,
                label: String::new(),
                ints: Vec::new(),
                floats: Vec::new(),
                tags: Vec::new(),
            });
        }
        // Always include a sibling sub-effect carrying `IN_RANGE` at sub 1 so
        // `is_range_gated_look` is proven to inspect only `gate.site.sub` (0).
        let program = Arc::new(EffectProgram {
            effects: vec![Effect {
                name: "eff0".into(),
                tags: Vec::new(),
                subs: vec![
                    SubEffect {
                        triggers: Vec::new(),
                        conditions: sub0_conds,
                        logic: Vec::new(),
                        actions: vec![swtor_combat_data::effect_program::Action::Play(name.into())],
                    },
                    SubEffect {
                        triggers: Vec::new(),
                        conditions: vec![Condition {
                            key: 2,
                            kind: kind::IN_RANGE,
                            negated: false,
                            actor: None,
                            label: String::new(),
                            ints: Vec::new(),
                            floats: Vec::new(),
                            tags: Vec::new(),
                        }],
                        logic: Vec::new(),
                        actions: vec![swtor_combat_data::effect_program::Action::Play(
                            "epp.sibling_look".into(),
                        )],
                    },
                ],
            }],
        });
        Arc::new(ScriptPlan {
            name: name.into(),
            start,
            script: fmt_swtor::gom::epp::Script::default(),
            effects: Vec::new(),
            voices: Vec::new(),
            weapons: Vec::new(),
            caster_weapons: Vec::new(),
            gate: Some(Gate {
                program,
                site: Site {
                    effect: 0,
                    sub: 0,
                    action: 0,
                },
                results: Vec::new(),
            }),
            action_clips: Vec::new(),
        })
    }

    #[test]
    fn hit_part_looks_starts_only_range_gated_look_plans() {
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        let mut appearances = FxAppearances::default();
        let mut scripts = FxScripts::default();
        let mut shake = FxCameraShake::default();

        let non_look_hit = dummy_plan("epp.non_look_hit", Start::Hit, false);
        let look_hit = dummy_plan("epp.look_hit", Start::Hit, true);
        let plans = vec![non_look_hit, look_hit];

        let cue = FxCue {
            caster: EntityId(1),
            target: Some(EntityId(2)),
            ability: AbilityId(100),
            on_hit: true,
            ground_pos: None,
            result: None,
            part: HitPart::Looks,
            blow: None,
        };
        let mut state: SystemState<(Commands, Query<(Entity, &mut FxInstance)>)> =
            SystemState::new(&mut world);
        {
            let (mut commands, mut instances) = state.get_mut(&mut world).unwrap();
            scripts.cue(
                &mut commands,
                0.0,
                &cue,
                &[(None, None)],
                &plans,
                &mut appearances,
                &mut shake,
                None,
                &mut instances,
            );
        }
        state.apply(&mut world);

        assert_eq!(scripts.runs.len(), 1);
        assert_eq!(scripts.runs[0].plan.name, "epp.look_hit");
        let app_key = scripts.runs[0].appearance;
        appearances.end_look_hold(EntityId(1), EntityId(2), AbilityId(100));
        assert!(appearances.map.contains_key(&app_key));
    }

    /// One shot command of a script's `step`.
    fn bolt(step: usize) -> fmt_swtor::gom::epp::PlayFx {
        use fmt_swtor::gom::epp::PlayFx;
        PlayFx {
            fx: format!("bolt{step}"),
            params: Vec::new(),
            implicit_bindings: Vec::new(),
            handle: None,
            is_looping: false,
            fx_priority: 2,
            fx_channel: 1,
            step,
            trigger: None,
            fx_caster: None,
            fx_target: None,
            fx_caster_role: None,
            fx_target_role: None,
            caster_bone: None,
            target_bone: None,
            caster_bone_var: None,
            target_bone_var: None,
            on_projectile_hit: false,
            on_appearance_end: false,
            projectile_speed: Some(4.0),
            projectile_arc: None,
            projectile_near_distance: Some(0.05),
            projectile_trajectory: Default::default(),
            projectile_name: Some("bolt".into()),
            projectile_constant_time: None,
            projectile_start_offset: 0.0,
            projectile_server_time: false,
        }
    }

    /// A hit script that an effect plays for these results, or for any when
    /// there are none. With `shoots` it launches a bolt at each weapon note.
    fn hit_plan(name: &str, results: &[i64], shoots: bool) -> Arc<ScriptPlan> {
        use swtor_combat_data::effect_program::Action;
        let effect = |actions| Effect {
            name: String::new(),
            tags: Vec::new(),
            subs: vec![SubEffect {
                actions,
                ..Default::default()
            }],
        };
        let mut plan = (*dummy_plan(name, Start::Hit, false)).clone();
        plan.gate = Some(Gate {
            program: Arc::new(EffectProgram {
                effects: vec![
                    effect(vec![Action::Call {
                        effect: 1,
                        results: results.to_vec(),
                    }]),
                    effect(vec![Action::Play(name.into())]),
                ],
            }),
            site: Site {
                effect: 1,
                sub: 0,
                action: 0,
            },
            results: results.to_vec(),
        });
        if shoots {
            plan.script.steps = 1;
            plan.script.effects = vec![bolt(1)];
            plan.script.triggers_oneshot = vec![(7, vec![1])];
            plan.effects = vec![None];
        }
        Arc::new(plan)
    }

    /// A script that rolls `varPower` each time its step runs, and passes it to
    /// two effects.
    fn rolling_plan() -> Arc<ScriptPlan> {
        use fmt_swtor::gom::epp::{RollCmd, RolledParam};
        let mut plan = (*dummy_plan("epp.rolls", Start::Hit, false)).clone();
        let spark = PlayFx {
            params: vec![("COLOR".into(), "RED".into()), ("POWER".into(), "1".into())],
            ..bolt(1)
        };
        plan.script.steps = 1;
        plan.script.effects = vec![spark.clone(), spark, bolt(1)];
        plan.script.triggers_oneshot = vec![(7, vec![1])];
        plan.script.repeatable_steps = vec![1];
        plan.script.rolls = vec![RollCmd {
            var_name: "varPower".into(),
            choices: vec![("1".into(), 6), ("2".into(), 3), ("3".into(), 1)],
            step: 1,
            trigger: Some(7),
        }];
        plan.script.rolled_params = (0..2)
            .map(|effect| RolledParam {
                effect,
                param: 1,
                var_name: "varpower".into(),
            })
            .collect();
        let mut base = ResolvedFx::default();
        base.apply_params(&plan.script.effects[0].params);
        plan.effects = vec![Some(Arc::new(base)); 3];
        Arc::new(plan)
    }

    #[test]
    fn each_time_a_step_runs_its_effects_see_one_new_roll() {
        let plan = rolling_plan();
        let base = plan.effects[0].as_ref().unwrap();
        let (mut rolled, ctx) = (RolledEffects::default(), Context::default());
        let mut run = Run::new(&plan.script);
        run.start(&plan.script, &ctx);
        // Before the roll, the plan's own effect stands.
        assert!(Arc::ptr_eq(
            &rolled.effect(&plan, 0, base, &run, Look::default()),
            base
        ));
        let mut seen: HashMap<String, usize> = HashMap::new();
        for _ in 0..1000 {
            run.caster_note(&plan.script, &ctx, 7);
            let power = run.var("varPower").unwrap().to_string();
            let first = rolled.effect(&plan, 0, base, &run, Look::default());
            let color = ("COLOR".to_string(), "RED".to_string());
            assert_eq!(first.condition_values.len(), 2);
            assert!(first.condition_values.contains(&color));
            assert!(
                first
                    .condition_values
                    .contains(&("POWER".into(), power.clone()))
            );
            let second = rolled.effect(&plan, 1, base, &run, Look::default());
            assert_eq!(second.condition_values, first.condition_values);
            // An effect that reads no roll never changes.
            assert!(Arc::ptr_eq(
                &rolled.effect(&plan, 2, base, &run, Look::default()),
                base
            ));
            *seen.entry(power).or_default() += 1;
        }
        // The weights are 6, 3 and 1.
        assert!((500..700).contains(&seen["1"]), "{seen:?}");
        assert!((220..380).contains(&seen["2"]), "{seen:?}");
        assert!((50..160).contains(&seen["3"]), "{seen:?}");
        // Each changed effect is made once.
        assert_eq!(rolled.made.len(), 2);
    }

    fn landing(event: u64, index: u16, of: u16, result: i64, part: HitPart) -> FxCue {
        FxCue {
            caster: EntityId(1),
            target: Some(EntityId(2)),
            ability: AbilityId(100),
            on_hit: true,
            ground_pos: None,
            result: Some(result),
            part,
            blow: Some(Blow { event, index, of }),
        }
    }

    /// Feeds one frame's cues to `scripts`.
    fn feed(
        scripts: &mut FxScripts,
        appearances: &mut FxAppearances,
        plans: &[Arc<ScriptPlan>],
        now: f32,
        cues: Vec<FxCue>,
    ) {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        let mut shake = FxCameraShake::default();
        let mut state: SystemState<(Commands, Query<(Entity, &mut FxInstance)>)> =
            SystemState::new(&mut world);
        let (mut commands, mut instances) = state.get_mut(&mut world).unwrap();
        for (cue, blows) in group_blows(cues) {
            scripts.cue(
                &mut commands,
                now,
                &cue,
                &blows,
                plans,
                appearances,
                &mut shake,
                None,
                &mut instances,
            );
        }
    }

    fn indices(r: &LiveRun) -> Vec<u16> {
        r.blows.iter().map(|b| b.unwrap().index).collect()
    }

    #[test]
    fn a_new_use_takes_the_shots_from_the_use_before_it() {
        let stopped = |second: &str, gap: f32, event: u64| {
            let (mut scripts, mut appearances) = (FxScripts::default(), FxAppearances::default());
            let first = [hit_plan("epp.shots", &[], true)];
            let next = [hit_plan(second, &[], true)];
            let of = |event, index| vec![landing(event, index, 2, 1, HitPart::Result)];
            feed(&mut scripts, &mut appearances, &first, 0.0, of(1, 0));
            feed(&mut scripts, &mut appearances, &next, gap, of(event, 1));
            let newest = scripts.runs.last().unwrap().appearance;
            assert!(!appearances.stopped(newest));
            appearances.stopped(scripts.runs[0].appearance)
        };
        assert!(stopped("epp.shots", 1.5, 2));
        assert!(stopped("epp.shots.miss", 1.5, 2), "a hit, and then a miss");
        assert!(!stopped("epp.shots.offhand", 0.3, 2), "the other hand");
        assert!(!stopped("epp.shots", 0.0, 2), "an area attack");
        assert!(!stopped("epp.shots", 0.3, 1), "one volley");
    }

    #[test]
    fn the_flash_of_the_off_hand_gun_is_at_its_own_muzzle() {
        use fmt_swtor::gom::epp::ActorRole;
        let of = |role| off_hand_muzzle(Some(role));
        let left = Some("fx_muzzle_offhand".to_string());
        assert_eq!(of(ActorRole::CasterSecondaryRanged), left);
        assert_eq!(of(ActorRole::CasterPrimaryRanged), None);
        assert_eq!(of(ActorRole::Caster), None);
    }

    #[test]
    fn the_blows_of_one_event_are_one_group() {
        let part = HitPart::Result;
        let alone = || FxCue {
            blow: None,
            ..landing(0, 0, 1, 1, HitPart::Whole)
        };
        let cues = vec![
            landing(5, 0, 2, 1, part),
            alone(),
            landing(5, 1, 2, 30, part),
            landing(6, 0, 1, 1, part),
            alone(),
            landing(5, 0, 2, 1, HitPart::Effects),
            landing(5, 1, 2, 30, HitPart::Effects),
        ];
        let groups = group_blows(cues);
        let sizes: Vec<usize> = groups.iter().map(|(_, blows)| blows.len()).collect();
        assert_eq!(sizes, [2, 1, 1, 1, 1, 1]);
        let results: Vec<_> = groups[0].1.iter().map(|(_, r)| *r).collect();
        assert_eq!(results, [Some(1), Some(30)]);
    }

    #[test]
    fn a_volley_starts_its_shots_at_once_and_its_hits_with_the_first_bolt() {
        let (mut scripts, mut appearances) = (FxScripts::default(), FxAppearances::default());
        let plans = [
            hit_plan("epp.shots", &[], true),
            hit_plan("epp.blood", &[], false),
        ];
        let cues = |part| {
            (0..7)
                .map(|i| landing(9, i, 7, 1, part))
                .collect::<Vec<_>>()
        };
        let results = cues(HitPart::Result);
        feed(&mut scripts, &mut appearances, &plans, 0.0, results);
        assert_eq!(scripts.runs.len(), 1);
        assert_eq!(scripts.runs[0].plan.name, "epp.shots");
        assert_eq!(indices(&scripts.runs[0]), [0, 1, 2, 3, 4, 5, 6]);
        for (i, cue) in cues(HitPart::Effects).into_iter().enumerate() {
            let now = 0.2 + i as f32 * 0.1;
            feed(&mut scripts, &mut appearances, &plans, now, vec![cue]);
            assert_eq!(scripts.runs.len(), 2);
            assert_eq!(scripts.runs[1].plan.name, "epp.blood");
            assert_eq!(scripts.runs[1].blows.len(), i + 1);
        }
        // The next use has a run of its own.
        let next = vec![landing(10, 0, 1, 1, HitPart::Result)];
        feed(&mut scripts, &mut appearances, &plans, 2.0, next);
        assert_eq!(scripts.runs.len(), 3);
    }

    #[test]
    fn a_hit_script_and_a_miss_script_share_the_blows() {
        let (mut scripts, mut appearances) = (FxScripts::default(), FxAppearances::default());
        let plans = [
            hit_plan("epp.hit", &[1, 32], true),
            hit_plan("epp.miss", &[30], true),
        ];
        let cues = [1, 30, 32]
            .into_iter()
            .enumerate()
            .map(|(i, result)| landing(3, i as u16, 3, result, HitPart::Result))
            .collect();
        feed(&mut scripts, &mut appearances, &plans, 0.0, cues);
        let held: Vec<(&str, Vec<u16>)> = scripts
            .runs
            .iter()
            .map(|r| (r.plan.name.as_str(), indices(r)))
            .collect();
        assert_eq!(held, [("epp.hit", vec![0, 2]), ("epp.miss", vec![1])]);
    }

    fn note(note: u32, at: f32) -> Note {
        Note {
            who: EntityId(1),
            playing: Some(AbilityId(100)),
            note,
            at,
            heard: Vec::new(),
        }
    }

    #[test]
    fn a_note_that_one_run_used_is_not_heard_by_the_next_one() {
        let (mut scripts, mut appearances) = (FxScripts::default(), FxAppearances::default());
        let plans = [hit_plan("epp.shots", &[], true)];
        let tick = |event| vec![landing(event, 0, 1, 1, HitPart::Result)];
        feed(&mut scripts, &mut appearances, &plans, 0.0, tick(1));
        scripts.recent.push(note(7, 0.1));
        assert_eq!(scripts.notes_for(0, 0.1), [Heard::Caster(7)]);
        assert!(scripts.notes_for(0, 0.2).is_empty());
        feed(&mut scripts, &mut appearances, &plans, 0.3, tick(2));
        assert!(scripts.notes_for(1, 0.3).is_empty());
    }

    #[test]
    fn a_new_run_does_not_hear_the_end_of_the_clip_it_cuts_off() {
        let (mut scripts, mut appearances) = (FxScripts::default(), FxAppearances::default());
        let plans = [hit_plan("epp.shots", &[], true)];
        let use_of = |event| vec![landing(event, 0, 1, 1, HitPart::Result)];
        feed(&mut scripts, &mut appearances, &plans, 0.2, use_of(1));
        // The old clip's shot and its end come before the new clip's start.
        scripts.recent.push(note(7, 0.1));
        for n in [1, 2, 0] {
            scripts.recent.push(note(n, 0.2));
        }
        assert_eq!(scripts.notes_for(0, 0.2), [Heard::Caster(0)]);
        // The new clip's own end counts.
        scripts.recent.push(note(2, 0.6));
        assert_eq!(scripts.notes_for(0, 0.6), [Heard::Caster(2)]);
    }

    #[test]
    fn a_shot_carries_its_blow_its_result_and_its_course() {
        use super::super::place::Course;
        let (mut scripts, mut appearances) = (FxScripts::default(), FxAppearances::default());
        let plans = [hit_plan("epp.shots", &[], true)];
        let cues = vec![
            landing(4, 0, 2, 30, HitPart::Result),
            landing(4, 1, 2, 1, HitPart::Result),
        ];
        feed(&mut scripts, &mut appearances, &plans, 0.0, cues);
        let ctx = Context::default();
        let r = &mut scripts.runs[0];
        r.run.caster_note(&r.plan.script, &ctx, 7);
        let begun = r.run.take_start(0).unwrap();
        let order = launch_order(None, r, &ctx, &r.plan.script.effects[0], &begun, 12);
        assert!(order.course == Course::Scatter);
        assert_eq!(order.near_secs, 0.05);
        assert_eq!(order.shot.number, 12);
        assert_eq!(order.shot.run, Some(r.appearance));
        assert_eq!(order.shot.result, Some(EffResult::MISS));
        assert_eq!(
            order.shot.brings().map(|b| (b.event, b.index)),
            Some((4, 0))
        );
    }

    #[test]
    fn an_effect_ends_with_its_projectile_however_the_flight_ends() {
        use super::super::graph::spawn_fx_instance;
        use super::super::place::CarrierFlight;
        use crate::projectile_oracle::ProjectileTransactionId;
        use bevy::ecs::system::SystemState;

        let tx = ProjectileTransactionId(5);
        let event = |kind, end, tx_id| ProjectileTriggerEvent {
            tx_id,
            kind,
            end,
            caster: EntityId(1),
            target: Some(EntityId(2)),
            ability: AbilityId(100),
            projectile_name: "bolt".into(),
            position: Vec3::ZERO,
            came_from: Vec3::ZERO,
            direction: Vec3::Z,
            age: 0.2,
            shot: Shot::default(),
            first: true,
            free: None,
        };
        let ends_with = |ev: ProjectileTriggerEvent| {
            let mut world = World::new();
            let mut state: SystemState<Commands> = SystemState::new(&mut world);
            let ent = spawn_fx_instance(
                &mut state.get_mut(&mut world).unwrap(),
                Arc::default(),
                EntityId(1),
                Some(EntityId(2)),
                AbilityId(100),
                Vec3::ZERO,
                f32::INFINITY,
            );
            state.apply(&mut world);
            world.get_mut::<FxInstance>(ent).unwrap().carrier_flight = Some(CarrierFlight {
                tx,
                dest: None,
                over: false,
            });
            let mut state: SystemState<(Commands, Query<(Entity, &mut FxInstance)>)> =
                SystemState::new(&mut world);
            let (mut commands, mut instances) = state.get_mut(&mut world).unwrap();
            end_flown(&mut commands, &[ev], &mut instances);
            state.apply(&mut world);
            let inst = world.get::<FxInstance>(ent).unwrap();
            inst.age() >= inst.max_age()
        };
        use ProjectileTriggerKind::{Collide, Near, Timeout};
        // A body, a place on the ground, a wall, and the distance limit.
        assert!(ends_with(event(Collide, FlightEnd::Body, tx)));
        assert!(ends_with(event(Collide, FlightEnd::Place, tx)));
        assert!(ends_with(event(Collide, FlightEnd::Wall, tx)));
        assert!(ends_with(event(Timeout, FlightEnd::Air, tx)));
        // It flies on when it is near, and when another projectile ends.
        assert!(!ends_with(event(Near, FlightEnd::Flying, tx)));
        let other = ProjectileTransactionId(6);
        assert!(!ends_with(event(Collide, FlightEnd::Body, other)));
    }

    #[test]
    fn an_impact_plays_on_the_body_that_the_shot_reached() {
        use fmt_swtor::gom::epp::{ActorRole, PlayFx};
        let blow = Blow {
            event: 4,
            index: 0,
            of: 1,
        };
        let (target, other) = (EntityId(2), EntityId(3));
        let shot = |on: Option<EntityId>, end| SeenShot {
            tx: ProjectileTransactionId(5),
            caster: EntityId(1),
            target: Some(target),
            ability: AbilityId(100),
            blow: Some(blow),
            brought: vec![blow],
            seen: Seen {
                on,
                reaches: (on != Some(target)).then_some(10.0),
                ..Seen::default()
            },
            at: 0.0,
            end,
            waiting: Vec::new(),
        };
        let impact = PlayFx {
            fx_target_role: Some(ActorRole::Target),
            ..bolt(1)
        };
        let of = |cmd: &PlayFx, looping, shot| {
            impact_of(cmd, (looping, true), None, Some(blow), &[shot])
        };
        let landed = Some(FlightEnd::Body);
        assert_eq!(
            of(&impact, false, shot(Some(other), None)),
            Impact::Later(0)
        );
        assert_eq!(
            of(&impact, false, shot(Some(other), landed)),
            Impact::On(other, None)
        );
        assert_eq!(
            of(&impact, false, shot(Some(target), landed)),
            Impact::On(target, None)
        );
        assert_eq!(
            of(&impact, false, shot(None, Some(FlightEnd::Wall))),
            Impact::Nowhere
        );
        // A lasting effect shows what the fight did, so it stays on the target.
        assert_eq!(of(&impact, true, shot(Some(other), landed)), Impact::Usual);
        // What plays on the shooter stays there too.
        assert_eq!(
            of(&bolt(1), false, shot(Some(other), landed)),
            Impact::Usual
        );
        // Every other shot plays its impact where the script says.
        assert_eq!(
            impact_of(&impact, (false, true), None, Some(blow), &[]),
            Impact::Usual
        );
    }
}
