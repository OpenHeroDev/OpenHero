//! Live appearance scripts: each use or hit of an ability with scripts
//! starts one run of each script, and the run starts its effects as its
//! steps run.
//!
//! A run starts when its cue arrives: a script the ability names itself
//! starts on the use, and a script an effect names starts on the hit. The
//! run then hears the caster's and the target's animation notes, the
//! projectile events of its ability, and the end of its appearance (see
//! [`super::appearance`]). The step rules are in
//! `swtor_combat_data::appearance_script`.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use swtor_combat_data::appearance_script::{Context, EffResult, Output, Run, ScriptPlan, Start};
use swtor_combat_data::effect_program::{EffectProgram, Play, Site, State};
use viewer::state::{FreeShot, Game, SharedInstall};

use super::free_shot::{self, Landings};
use super::*;
use crate::projectile_oracle::{ProjectileOracle, ProjectileTriggerKind};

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

/// One live run of a script.
pub(super) struct LiveRun {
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
    /// The hits of its use the run has heard.
    hits: u32,
    /// When it heard the last one.
    last_hit: f32,
    /// Where the use's shots go when it is an attack without a target. The
    /// run then has no `target`, and `ground_pos` is the same place.
    free: Option<FreeShot>,
}

/// Every live script run.
#[derive(Resource, Default)]
pub struct FxScripts {
    runs: Vec<LiveRun>,
    /// Recent notes: the body, the ability animation it was playing, the
    /// note and the time.
    recent: Vec<(EntityId, Option<AbilityId>, u32, f32)>,
    /// When each caster's ability last started its end scripts.
    ends_started: Vec<(EntityId, AbilityId, f32)>,
    /// The casts and channels without a target that still run.
    landings: Landings,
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
            caster_weapons: self.runs[i].plan.caster_weapons.clone(),
            target_weapons: target
                .map(viewer_bodies::driven::body_weapon_slots)
                .unwrap_or_default(),
            random: self.random(),
            same_appearance_played: same,
            ..Default::default()
        };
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

    /// Starts the runs a cue begins, or feeds a hit to the runs of its use.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn cue(
        &mut self,
        commands: &mut Commands,
        now: f32,
        cue: &FxCue,
        plans: &[Arc<ScriptPlan>],
        appearances: &mut FxAppearances,
        shake: &mut FxCameraShake,
        game: Option<&Game>,
        instances: &mut Query<(Entity, &mut FxInstance)>,
    ) {
        let debuff = game
            .and_then(|g| g.world.ability(cue.ability))
            .and_then(|d| d.debuff)
            .map(|(id, _)| id);
        let free = game
            .filter(|_| !cue.on_hit && cue.target.is_none())
            .and_then(|g| viewer_bodies::driven::free_shot(g, cue.caster, cue.ability));
        if cue.on_hit && !matches!(cue.part, super::HitPart::Effects | super::HitPart::Looks) {
            // The hit plays the landing itself.
            self.landings.heard_hit(cue.caster, cue.ability);
            let result = EffResult(cue.result.unwrap_or(1));
            // The hit's result goes to the runs of the same use. A later hit
            // of a run that already has one, as each tick of a channel,
            // replays the run.
            for r in &mut self.runs {
                if r.caster == cue.caster
                    && r.ability == cue.ability
                    && r.plan.start == Start::Use
                    && !r.run.ended()
                {
                    r.run.add_result(result);
                    // Hits in the same frame are the targets of one area
                    // attack, not later ticks.
                    if r.hits > 0 && now - r.last_hit > 0.05 {
                        r.run.replay(&r.plan.script);
                    }
                    r.hits += 1;
                    r.last_hit = now;
                }
            }
        }
        if cue.part == super::HitPart::Result {
            return;
        }
        let start = if cue.on_hit { Start::Hit } else { Start::Use };
        let cue = &FxCue {
            ground_pos: free.map(|shot| shot.point).or(cue.ground_pos),
            ..*cue
        };
        self.start_plans(
            commands,
            now,
            cue,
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
                // As for hits: every tick after the first replays the run, so
                // each tick fires its own shot.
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
            part: super::HitPart::Whole,
        };
        let plans = ability_scripts(ability);
        self.start_plans(
            commands,
            now,
            &cue,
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
    #[allow(clippy::too_many_arguments)]
    fn start_plans(
        &mut self,
        commands: &mut Commands,
        now: f32,
        cue: &FxCue,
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
        // A script two sub-effects play starts once for a cue.
        let mut started: Vec<&str> = Vec::new();
        // The flurry blows the damage of each open script site lands.
        let mut hit_sites: Vec<(*const EffectProgram, Site, &str)> = Vec::new();
        for plan in plans.iter().filter(|p| p.start == start) {
            let look_plan = is_range_gated_look(plan);
            if cue.part == super::HitPart::Looks && !look_plan {
                continue;
            }
            if let Some(gate) = &plan.gate
                && start == Start::Hit
                && cue.part != super::HitPart::Looks
            {
                let key = Arc::as_ptr(&gate.program);
                if !runs.iter().any(|(k, _)| *k == key) {
                    let state = effect_state(
                        game,
                        cue.caster,
                        cue.target,
                        &plan.caster_weapons,
                        random,
                        true,
                        free,
                    );
                    runs.push((key, gate.program.plays(&state)));
                }
                let plays = &runs.iter().find(|(k, _)| *k == key).unwrap().1;
                if gate.open(plays, cue.result) {
                    hit_sites.push((key, gate.site, plan.name.as_str()));
                }
            }
            if started.iter().any(|n| n.eq_ignore_ascii_case(&plan.name)) {
                continue;
            }
            if let Some(gate) = &plan.gate {
                let key = Arc::as_ptr(&gate.program);
                if !runs.iter().any(|(k, _)| *k == key) {
                    let state = effect_state(
                        game,
                        cue.caster,
                        cue.target,
                        &plan.caster_weapons,
                        random,
                        start == Start::Hit,
                        free,
                    );
                    runs.push((key, gate.program.plays(&state)));
                }
                let plays = &runs.iter().find(|(k, _)| *k == key).unwrap().1;
                if !gate.open(plays, cue.result) {
                    if log_on() {
                        println!(
                            "script {} ({start:?}): its effect conditions do not pass",
                            plan.name
                        );
                    }
                    continue;
                }
            }
            if free.is_some() && start == Start::Hit && !free_shot::plays_landing(&plan.script) {
                continue;
            }
            started.push(&plan.name);
            let appearance = appearances.begin_script(now, cue, plan.effects_hold(), debuff);
            if look_plan {
                appearances.mark_look(appearance);
            }
            appearances.fresh.push(appearance);
            let mut run = Run::new(&plan.script);
            if let Some(r) = cue.result {
                run.add_result(EffResult(r));
            }
            if log_on() {
                let h = plan.effects_hold();
                println!(
                    "script {} ({start:?}): animation {}, projectile {}, buff {}",
                    plan.name, h.animation, h.projectile, h.buff
                );
            }
            self.runs.push(LiveRun {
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
                hits: u32::from(cue.on_hit),
                last_hit: now,
                free,
            });
            let i = self.runs.len() - 1;
            let ctx = self.context(game, i);
            let r = &mut self.runs[i];
            let out = r.run.start(&r.plan.script, &ctx);
            let mut fx = Effects {
                commands,
                shake,
                game,
            };
            apply(&mut fx, r, out, instances, "start");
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

/// Does what a run's steps asked for.
fn apply(
    fx: &mut Effects,
    r: &mut LiveRun,
    out: Vec<Output>,
    instances: &mut Query<(Entity, &mut FxInstance)>,
    why: &str,
) {
    if out.is_empty() {
        return;
    }
    let cue = FxCue {
        caster: r.caster,
        target: r.target,
        ability: r.ability,
        on_hit: r.plan.start != Start::Use,
        ground_pos: r.ground_pos,
        result: None,
        part: super::HitPart::Whole,
    };
    // Effects from the end of a run outlive its appearance (inferred).
    let appearance = (!r.run.ended()).then_some(r.appearance);
    let script = &r.plan.script;
    for o in out {
        match o {
            Output::Effect(i) => {
                let cmd = &script.effects[i];
                if log_on() {
                    println!(
                        "script {} {why}: step {} effect {}",
                        r.plan.name, cmd.step, cmd.fx
                    );
                }
                let Some(Some(spec)) = r.plan.effects.get(i) else {
                    continue;
                };
                if let Some(shot) = r.free
                    && !free_shot::plays(cmd, spec, r.plan.start, shot)
                {
                    continue;
                }
                // A looping effect started after its appearance ended would
                // never be stopped, so the end of a run starts none (inferred).
                if appearance.is_none() && spec.is_looping {
                    continue;
                }
                let ent = spawn_cue_effect(
                    fx.commands,
                    spec.clone(),
                    &cue,
                    appearance,
                    fx.shake,
                    fx.game,
                );
                // A projectile command launches a carrier that the effect
                // rides on. Any other command's bones go into the effect's
                // caster and target blocks, where they override the nodes'
                // own bones.
                let is_projectile =
                    cmd.projectile_speed.is_some() || cmd.projectile_constant_time.is_some();
                let to_m = swtor_combat_data::fx::FX_TO_METRES;
                let launch = is_projectile.then(|| super::place::LaunchOrder {
                    name: cmd.projectile_name.clone().unwrap_or_default(),
                    caster_bones: swtor_combat_data::fx::bone_list(
                        cmd.caster_bone
                            .as_deref()
                            .filter(|b| !b.trim().is_empty())
                            .or_else(|| weapon_bone(cmd.fx_caster_role))
                            .unwrap_or(""),
                    ),
                    target_bones: swtor_combat_data::fx::bone_list(
                        cmd.target_bone.as_deref().unwrap_or(""),
                    ),
                    speed: cmd.projectile_speed.unwrap_or(0.0) * to_m,
                    constant_time: cmd.projectile_constant_time,
                    start_offset: cmd.projectile_start_offset * to_m,
                    near_distance: cmd.projectile_near_distance.unwrap_or(0.0) * to_m,
                    free: r.free,
                });
                let (cb, tb) = if is_projectile {
                    (None, None)
                } else {
                    (cmd.caster_bone.clone(), cmd.target_bone.clone())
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
    mut instances: Query<(Entity, &mut FxInstance)>,
) {
    let now = time.elapsed_secs();
    let game = game.as_deref();
    let scripts = &mut *scripts;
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
        scripts
            .recent
            .push((who, super::appearance::caster_action(who), note, now));
    }
    scripts.recent.retain(|r| now - r.3 <= NOTE_REPLAY);
    let projectile_events = oracle.drain_script_events();
    for ev in &projectile_events {
        if ev.kind == ProjectileTriggerKind::Near {
            continue;
        }
        // The client's projectile ends its own effect when it hits something
        // or runs out of time. The effect does not wait for its appearance.
        for (ent, mut inst) in &mut instances {
            if inst.carrier_flight.is_some_and(|(tx, _)| tx == ev.tx_id) {
                remove_instance_quiet(&mut commands, ent, &mut inst);
            }
        }
        // The ends of the shots without a target.
        let Some(shot) = ev.free else {
            continue;
        };
        if ev.kind == ProjectileTriggerKind::Collide && shot.surface {
            let batched = ev.projectile_name == crate::blaster::BATCHED_BOLT;
            let gun = batched || free_shot::holds_gun(ev.caster);
            let install = install.as_deref().map(|i| &*i.0);
            let plans = ability_scripts(ev.ability);
            if let Some(fx) = free_shot::impact(&plans, &ev.projectile_name, gun, install) {
                let at = free_shot::in_front(ev.came_from, ev.position);
                if log_on() {
                    println!("shot without a target: impact {} at {at:?}", fx.name);
                }
                viewer_bodies::fx::spawn_world_fx(&mut commands, fx, at);
            }
            continue;
        }
        // It ended in the air.
        appearances.projectile_arrived(now, ev.caster, ev.ability);
    }
    let ended: HashMap<u64, bool> = appearances.just_ended.drain(..).collect();
    if scripts.runs.is_empty() {
        return;
    }
    let recent = scripts.recent.clone();
    let mut ending: Vec<(FxCue, Option<FreeShot>)> = Vec::new();
    for i in 0..scripts.runs.len() {
        let fresh = std::mem::take(&mut scripts.runs[i].fresh);
        let notes: Vec<(EntityId, Option<AbilityId>, u32)> = recent
            .iter()
            .filter(|n| fresh || n.3 >= now)
            .map(|n| (n.0, n.1, n.2))
            .collect();
        for (who, playing, note) in notes {
            let (caster, target, ability) = {
                let r = &scripts.runs[i];
                (r.caster, r.target, r.ability)
            };
            // A caster note counts only from the run's own ability animation.
            let as_caster = who == caster && playing == Some(ability);
            let as_target = Some(who) == target && who != caster;
            if !as_caster && !as_target {
                continue;
            }
            let ctx = scripts.context(game, i);
            let r = &mut scripts.runs[i];
            let out = if as_caster {
                r.run.caster_note(&r.plan.script, &ctx, note)
            } else {
                r.run.target_note(&r.plan.script, &ctx, note)
            };
            let mut fx = Effects {
                commands: &mut commands,
                shake: &mut shake,
                game,
            };
            apply(&mut fx, r, out, &mut instances, &format!("note {note}"));
        }
        for ev in &projectile_events {
            let (caster, ability) = (scripts.runs[i].caster, scripts.runs[i].ability);
            if ev.caster != caster || ev.ability != ability {
                continue;
            }
            let ctx = scripts.context(game, i);
            let r = &mut scripts.runs[i];
            let s = &r.plan.script;
            let out = match ev.kind {
                ProjectileTriggerKind::Collide => {
                    r.run.projectile_collide(s, &ctx, &ev.projectile_name)
                }
                ProjectileTriggerKind::Near => r.run.projectile_near(s, &ctx, &ev.projectile_name),
                ProjectileTriggerKind::Timeout => {
                    r.run.projectile_timeout(s, &ctx, &ev.projectile_name)
                }
            };
            let mut fx = Effects {
                commands: &mut commands,
                shake: &mut shake,
                game,
            };
            apply(&mut fx, r, out, &mut instances, "projectile");
        }
        let appearance = scripts.runs[i].appearance;
        let too_old = now - scripts.runs[i].born > RUN_LIMIT;
        if (ended.contains_key(&appearance) || too_old) && scripts.runs[i].plan.start != Start::End
        {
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
                    part: super::HitPart::Whole,
                };
                ending.push((cue, r.free));
            }
        }
        if ended.contains_key(&appearance) || too_old {
            let ctx = scripts.context(game, i);
            let r = &mut scripts.runs[i];
            let out = r.run.end(&r.plan.script, &ctx);
            let mut fx = Effects {
                commands: &mut commands,
                shake: &mut shake,
                game,
            };
            apply(&mut fx, r, out, &mut instances, "end");
        }
    }
    scripts.runs.retain(|r| !r.run.ended());
    // The end of a use removes its effects, which starts the scripts their
    // removal plays: the end of a channel or of a buff. A use is over when
    // the last of its runs has ended.
    scripts.ends_started.retain(|e| now - e.2 <= END_GROUP);
    for (cue, free) in ending {
        if scripts.runs.iter().any(|r| {
            r.caster == cue.caster && r.ability == cue.ability && r.plan.start != Start::End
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
            part: super::super::HitPart::Looks,
        };
        let mut state: SystemState<(Commands, Query<(Entity, &mut FxInstance)>)> =
            SystemState::new(&mut world);
        {
            let (mut commands, mut instances) = state.get_mut(&mut world).unwrap();
            scripts.cue(
                &mut commands,
                0.0,
                &cue,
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
}
