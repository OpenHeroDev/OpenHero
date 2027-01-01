//! What an attack without a target shows.
//!
//! With free aim the player can shoot at the sky, the floor or a wall. The
//! fight then names no target, and [`viewer::state::Game::free_shot`] is the
//! place where the shot ends. The attack's scripts were written for a target,
//! so this module picks what still makes sense: the shot flies to that place,
//! and nothing that belongs on a body plays. A shot that ends on a surface
//! plays the impact on surroundings that its script names.

use std::sync::{Arc, OnceLock};

use bevy::prelude::*;
use fmt_swtor::gom::epp::{ActorRole, PlayFx, RollCmd, Script, Who};
use play::{AbilityId, EntityId};
use sim::World;
use swtor_combat_data::appearance_script::{Context, EffResult, Run, ScriptPlan, Start};
use swtor_combat_data::fx::{NodeRef, Placement, ResolvedFx};
use swtor_prep::combat::{Activating, Activation};
use viewer::state::FreeShot;

/// SWTOR's generic impact of a blaster shot on surroundings. It has two
/// flashes, two bursts of sparks and a sound. It has no smoke and no burn mark.
const BLASTER_IMPACT: &str = "233";

/// How far in front of the surface an impact plays, in metres, so that its
/// sprites are not cut in half by the wall.
const IN_FRONT: f32 = 0.03;

/// Whether `role` is the target or a weapon of the target.
pub(super) fn on_target(role: Option<ActorRole>) -> bool {
    matches!(
        role,
        Some(
            ActorRole::Target
                | ActorRole::PreviousTarget
                | ActorRole::TargetPrimaryMelee
                | ActorRole::TargetSecondaryMelee
                | ActorRole::TargetPrimaryRanged
                | ActorRole::TargetSecondaryRanged
        )
    )
}

/// Whether a script that plays when an attack lands still plays without a
/// target. It does when it launches the shot or moves the caster. Any other
/// such script only shows what happens to the target.
pub(super) fn plays_landing(script: &Script) -> bool {
    script.effects.iter().any(PlayFx::is_projectile)
        || script
            .actions
            .iter()
            .any(|a| a.who == Who::Caster && !a.overlay)
}

/// Whether the effect that `cmd` starts plays for a shot without a target.
pub(super) fn plays(cmd: &PlayFx, fx: &ResolvedFx, start: Start, shot: FreeShot) -> bool {
    let (from, to) = (cmd.fx_caster_role, cmd.fx_target_role);
    let either = |role: ActorRole| from == Some(role) || to == Some(role);
    // This effect plays on the target's body, or it is a shot that the target
    // sends back.
    if on_target(from) || cmd.fx_caster == Some(Who::Target) {
        return false;
    }
    if cmd.is_projectile() {
        return true;
    }
    let at_target = on_target(to) || cmd.fx_target == Some(Who::Target);
    // `step_scripts` plays the impact on surroundings itself, once for each
    // shot. The other effects of an arrival are hits on a body.
    if cmd.on_projectile_hit && (at_target || either(ActorRole::World)) {
        return false;
    }
    // An effect on the ground needs ground.
    if either(ActorRole::GroundTarget) && !shot.surface {
        return false;
    }
    if !at_target {
        return true;
    }
    if reaches_out(fx) {
        return true;
    }
    // What is left stands on the target. A landing script shows its hit that
    // way.
    start != Start::Hit && !stands_on_target(fx)
}

/// Whether a part of the effect sits on the caster or comes from there.
pub(super) fn uses_caster(fx: &ResolvedFx) -> bool {
    // A part that is attached does not use its start. Many impacts name the
    // caster as the start of a part that is attached to the target.
    let from = |p: &Placement| {
        p.attach == NodeRef::Caster || p.attach == NodeRef::None && p.start == NodeRef::Caster
    };
    reaches_out(fx)
        || fx.dummies.iter().any(|n| from(&n.place))
        || fx.emitters.iter().any(|n| from(&n.place))
        || fx.models.iter().any(|n| from(&n.place))
        || fx.projectors.iter().any(|n| from(&n.place))
        || fx.lights.iter().any(|n| from(&n.place))
        || fx.sounds.iter().any(|n| from(&n.place))
}

/// Whether an effect goes from the caster to the target, as lightning, a beam
/// and a thrown object do.
fn reaches_out(fx: &ResolvedFx) -> bool {
    !fx.lightning.is_empty() || fx.emitters.iter().any(|e| e.place.mover.is_some())
}

/// Whether a part of the effect sits on the target.
fn stands_on_target(fx: &ResolvedFx) -> bool {
    let sits = |p: &Placement| p.attach == NodeRef::Target || p.start == NodeRef::Target;
    fx.dummies.iter().any(|n| sits(&n.place))
        || fx.emitters.iter().any(|n| sits(&n.place))
        || fx.models.iter().any(|n| sits(&n.place))
        || fx.projectors.iter().any(|n| sits(&n.place))
        || fx.lights.iter().any(|n| sits(&n.place))
        || fx.sounds.iter().any(|n| sits(&n.place))
}

/// Whether `caster` holds a gun, in the main hand (slot 2) or in the off hand
/// (slot 4).
pub(crate) fn holds_gun(caster: EntityId) -> bool {
    viewer_bodies::driven::body_weapon_slots(caster)
        .iter()
        .any(|(slot, _)| matches!(slot, 2 | 4))
}

/// The point just in front of the surface that a shot from `from` struck at
/// `at`.
pub(super) fn in_front(from: Vec3, at: Vec3) -> Vec3 {
    at - (at - from).normalize_or_zero() * IN_FRONT
}

/// The effect of a shot that strikes a wall or the ground. The ability's own
/// scripts name it. A gun whose script names none plays SWTOR's generic one.
/// The effect never leaves a mark on the surface. Each shot rolls the variables
/// that the effect reads.
pub(super) fn impact(
    plans: &[Arc<ScriptPlan>],
    projectile: &str,
    gun: bool,
    install: Option<&tor_vfs::Install>,
) -> Option<ResolvedFx> {
    let mut fx = match named_impact(plans, projectile) {
        Some((plan, effect, fx)) => {
            let run = roll_for(&plan.script, effect);
            match super::script::rolled_params(&plan.script, effect, &run) {
                Some(params) => super::script::with_params(plan, effect, fx, &params, install),
                None => (**fx).clone(),
            }
        }
        None if gun => generic_impact(install?)?,
        None => return None,
    };
    fx.projectors.clear();
    Some(fx)
}

/// A run that only rolls the variables which the command `effect` reads. A shot
/// at the surroundings has no run of its script that hears it arrive. The rolls
/// of the command's own step come last, so their values stay.
fn roll_for(script: &Script, effect: usize) -> Run {
    let read = |name: &str| {
        script
            .rolled_params
            .iter()
            .any(|p| p.effect == effect && p.var_name.eq_ignore_ascii_case(name))
    };
    let mut rolls: Vec<&RollCmd> = script.rolls.iter().filter(|r| read(&r.var_name)).collect();
    rolls.sort_by_key(|r| r.step == script.effects[effect].step);
    let only_rolls = Script {
        steps: 1,
        rolls: rolls
            .into_iter()
            .map(|r| RollCmd {
                step: 1,
                trigger: None,
                ..r.clone()
            })
            .collect(),
        ..Default::default()
    };
    let mut run = Run::new(&only_rolls);
    run.start(&only_rolls, &Context::default());
    run
}

fn generic_impact(install: &tor_vfs::Install) -> Option<ResolvedFx> {
    static FX: OnceLock<Option<ResolvedFx>> = OnceLock::new();
    FX.get_or_init(|| swtor_combat_data::fx::resolve(install, BLASTER_IMPACT, true))
        .clone()
}

/// The impact on surroundings that `plans` name. It is an effect that a
/// projectile's arrival plays in the world. A step for this projectile comes
/// before a step for another one, and a step for a miss comes before a step
/// for a hit, because a shot that misses its target strikes the surroundings.
/// A step for a parry or a deflection does not count. The answer has the
/// script, the effect's place in it, and the effect.
fn named_impact<'a>(
    plans: &'a [Arc<ScriptPlan>],
    projectile: &str,
) -> Option<(&'a ScriptPlan, usize, &'a Arc<ResolvedFx>)> {
    let mut best: Option<(u8, (&ScriptPlan, usize, &Arc<ResolvedFx>))> = None;
    for plan in plans.iter().filter(|p| p.start != Start::End) {
        let plan: &ScriptPlan = plan;
        let script = &plan.script;
        for (i, (cmd, fx)) in script.effects.iter().zip(&plan.effects).enumerate() {
            let Some(fx) = fx else { continue };
            if !cmd.on_projectile_hit || cmd.fx_target_role != Some(ActorRole::World) {
                continue;
            }
            let result = if allows(script, cmd.step, EffResult::MISS) {
                1
            } else if allows(script, cmd.step, EffResult::OK) {
                0
            } else {
                continue;
            };
            let own = script
                .projectile_collide_by_name
                .iter()
                .any(|(name, steps)| {
                    name.eq_ignore_ascii_case(projectile) && steps.contains(&cmd.step)
                });
            let score = result + 2 * u8::from(own);
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, (plan, i, fx)));
            }
        }
    }
    best.map(|(_, found)| found)
}

/// Whether the conditions of `step` let it run for a hit with this result.
/// The kinds 17 and 18 ask for a result in a list and for one outside it, and
/// the parameter 59 is the list.
fn allows(script: &Script, step: usize, result: EffResult) -> bool {
    script.conditions_of(step).iter().all(|c| {
        let listed = c.int_list(59).iter().any(|&v| result.matches(v));
        match c.kind {
            17 => listed,
            18 => !listed,
            _ => true,
        }
    })
}

/// A cast or a channel without a target that still runs.
struct Landing {
    caster: EntityId,
    ability: AbilityId,
    shot: FreeShot,
    /// The activation as it was in the last frame.
    act: Activating,
    /// The ticks that have landed.
    fired: u32,
    /// A hit cue came for the use in this frame.
    heard: bool,
}

/// The casts and channels without a target that still run. An attack that
/// strikes nobody gets no hit cue, so its landings are read from the fight.
#[derive(Default)]
pub(super) struct Landings(Vec<Landing>);

fn running(w: &World, caster: EntityId, ability: AbilityId) -> Option<Activating> {
    let act = w.unit(caster)?.caster.activating?;
    (w.abilities.get(act.ability as usize)?.id == ability).then_some(act)
}

impl Landings {
    /// Waits for the landings of a use that just started. Returns false when
    /// the use has no cast and no channel, so that it has landed already.
    pub(super) fn wait_for(
        &mut self,
        world: Option<&World>,
        caster: EntityId,
        ability: AbilityId,
        shot: FreeShot,
    ) -> bool {
        let Some(act) = world.and_then(|w| running(w, caster, ability)) else {
            return false;
        };
        self.0.push(Landing {
            caster,
            ability,
            shot,
            act,
            fired: 0,
            heard: false,
        });
        true
    }

    /// A hit cue came for `caster`'s `ability` and plays the landing.
    pub(super) fn heard_hit(&mut self, caster: EntityId, ability: AbilityId) {
        for l in &mut self.0 {
            l.heard |= l.caster == caster && l.ability == ability;
        }
    }

    /// The uses that landed since the last call. A finished cast and each
    /// tick of a channel are landings. A cast that broke off is not one.
    pub(super) fn landed(&mut self, world: Option<&World>) -> Vec<(EntityId, AbilityId, FreeShot)> {
        let mut out = Vec::new();
        let Some(w) = world else {
            self.0.clear();
            return out;
        };
        self.0.retain_mut(|l| {
            let heard = std::mem::take(&mut l.heard);
            let now = running(w, l.caster, l.ability).filter(|a| a.started == l.act.started);
            let landed = match now {
                Some(act) => {
                    l.act = act;
                    act.fired > std::mem::replace(&mut l.fired, act.fired)
                }
                // It is over. When it ran its whole time, the cast fired, or
                // the last tick of the channel fell with its end.
                None => {
                    let whole = w.now >= l.act.ends && w.unit(l.caster).is_some_and(|u| u.alive());
                    whole
                        && match l.act.activation {
                            Activation::Cast { .. } => true,
                            Activation::Channel { ticks, .. } => l.fired < ticks,
                        }
                }
            };
            if landed && !heard {
                out.push((l.caster, l.ability, l.shot));
            }
            now.is_some()
        });
        out
    }
}

#[cfg(test)]
pub(in crate::fx) mod tests {
    use super::*;
    use fmt_swtor::gom::epp::{ProjectileTrajectory, StepCondition};
    use play::{Aim, Intent};

    const ME: EntityId = EntityId(1);
    const SHOT: AbilityId = AbilityId(7);
    const AIR: FreeShot = FreeShot {
        point: Vec3::new(0.0, 20.0, 0.0),
        surface: false,
    };
    const WALL: FreeShot = FreeShot {
        point: Vec3::new(0.0, 1.0, -9.0),
        surface: true,
    };

    pub(in crate::fx) fn effect(from: ActorRole, to: ActorRole, step: usize) -> PlayFx {
        let who = |r: ActorRole| match r {
            ActorRole::Target | ActorRole::TargetPrimaryMelee => Some(Who::Target),
            ActorRole::Caster | ActorRole::CasterPrimaryRanged => Some(Who::Caster),
            _ => None,
        };
        PlayFx {
            fx: "fx".into(),
            params: Vec::new(),
            implicit_bindings: Vec::new(),
            handle: None,
            is_looping: false,
            fx_priority: 2,
            fx_channel: 1,
            step,
            trigger: None,
            fx_caster: who(from),
            fx_target: who(to),
            fx_caster_role: Some(from),
            fx_target_role: Some(to),
            caster_bone: None,
            target_bone: None,
            caster_bone_var: None,
            target_bone_var: None,
            on_projectile_hit: false,
            on_appearance_end: false,
            projectile_speed: None,
            projectile_arc: None,
            projectile_near_distance: None,
            projectile_trajectory: ProjectileTrajectory::Default,
            projectile_name: None,
            projectile_constant_time: None,
            projectile_start_offset: 0.0,
            projectile_server_time: false,
        }
    }

    fn arrival(to: ActorRole, step: usize) -> PlayFx {
        PlayFx {
            on_projectile_hit: true,
            ..effect(to, to, step)
        }
    }

    /// An effect with one part that sits on the target.
    pub(in crate::fx) fn on_the_body() -> ResolvedFx {
        ResolvedFx {
            dummies: vec![swtor_combat_data::fx::ResolvedDummy {
                spin: None,
                place: Placement {
                    attach: NodeRef::Target,
                    ..Default::default()
                },
                name: Default::default(),
                gate: Default::default(),
                owner_name: Default::default(),
                attach_target: Default::default(),
                attach_bone: Default::default(),
                attach_to_node: Default::default(),
                start_loc: Default::default(),
                start_loc_node: Default::default(),
                target_node: Default::default(),
                target_bone: Default::default(),
                speed: Default::default(),
                tolerance: Default::default(),
                move_speed: Default::default(),
                move_mode_none: Default::default(),
                move_modes: Default::default(),
                max_drift_distance: Default::default(),
                drift_min: Default::default(),
                drift_max: Default::default(),
                rotation_mode_none: Default::default(),
                rot_modes: Default::default(),
                velocity_curve: Default::default(),
                velocity_curves: Default::default(),
                velocity_curve_radius: Default::default(),
                velocity_curve_radii: Default::default(),
                rotation_speed: Default::default(),
                offset: Default::default(),
                rotation: Default::default(),
                scale: Default::default(),
                facing: Default::default(),
                when_to_start: Default::default(),
                start_fx_name: Default::default(),
                start_delay: Default::default(),
                when_to_stop: Default::default(),
                stop_fx_name: Default::default(),
                stop_delay: Default::default(),
                start_tick: Default::default(),
                stop_tick: Default::default(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_part_on_the_target_does_not_use_the_caster() {
        let mut fx = on_the_body();
        fx.dummies[0].place.start = NodeRef::Caster;
        assert!(!uses_caster(&fx), "an attached part does not use its start");
        fx.dummies[0].place.attach = NodeRef::None;
        assert!(uses_caster(&fx), "a free part comes from its start");
    }

    #[test]
    fn nothing_that_belongs_on_a_body_plays() {
        use ActorRole::{Caster, CasterPrimaryRanged, GroundTarget, Target, TargetPrimaryMelee};
        let plain = ResolvedFx::default();
        let body = on_the_body();
        let mut bolt = effect(CasterPrimaryRanged, Target, 1);
        bolt.projectile_speed = Some(4.0);
        assert!(plays(&bolt, &plain, Start::Use, AIR));
        assert!(plays(&bolt, &plain, Start::Hit, AIR));
        let mut sent_back = effect(TargetPrimaryMelee, Caster, 1);
        sent_back.projectile_speed = Some(5.0);
        assert!(!plays(&sent_back, &plain, Start::Use, WALL));
        let muzzle_flash = effect(CasterPrimaryRanged, CasterPrimaryRanged, 1);
        assert!(plays(&muzzle_flash, &plain, Start::Hit, AIR));
        assert!(!plays(&effect(Target, Target, 1), &plain, Start::Use, WALL));
        let hit = PlayFx {
            on_projectile_hit: true,
            ..effect(Caster, Target, 1)
        };
        assert!(!plays(&hit, &plain, Start::Use, WALL));
        assert!(!plays(
            &arrival(ActorRole::World, 1),
            &plain,
            Start::Use,
            WALL
        ));
        assert!(!plays(&effect(Caster, Target, 1), &body, Start::Use, WALL));
        assert!(plays(&effect(Caster, Target, 1), &plain, Start::Use, AIR));
        assert!(!plays(&effect(Caster, Target, 1), &plain, Start::Hit, AIR));
        let on_ground = effect(GroundTarget, GroundTarget, 1);
        assert!(!plays(&on_ground, &plain, Start::Use, AIR));
        assert!(plays(&on_ground, &plain, Start::Use, WALL));
    }

    fn results(kind: i64, list: &[EffResult]) -> StepCondition {
        StepCondition {
            kind,
            var_name: None,
            values: Vec::new(),
            int_values: Vec::new(),
            float_values: Vec::new(),
            ints: Vec::new(),
            int_lists: vec![(59, list.iter().map(|r| r.0).collect())],
            bools: Vec::new(),
        }
    }

    #[test]
    fn a_shot_plays_the_impact_that_its_script_names() {
        let named = |name: &str| {
            Some(Arc::new(ResolvedFx {
                name: name.into(),
                ..Default::default()
            }))
        };
        let world = ActorRole::World;
        let plan = |conditions, effects: Vec<PlayFx>, names: &[&str]| {
            vec![Arc::new(ScriptPlan {
                name: "epp.shot".into(),
                start: Start::Hit,
                script: Script {
                    steps: 4,
                    effects,
                    step_conditions: conditions,
                    projectile_collide_by_name: vec![("missBolt".into(), vec![3])],
                    ..Default::default()
                },
                effects: names.iter().map(|n| named(n)).collect(),
                voices: Vec::new(),
                weapons: Vec::new(),
                caster_weapons: Vec::new(),
                gate: None,
                action_clips: Vec::new(),
            })]
        };
        let plans = plan(
            vec![
                (1, vec![results(17, &[EffResult::DEFLECT])]),
                (2, vec![results(17, &[EffResult::OK])]),
                (3, vec![results(17, &[EffResult::MISS])]),
            ],
            vec![
                arrival(world, 1),
                arrival(world, 2),
                arrival(world, 3),
                arrival(ActorRole::Target, 4),
            ],
            &["deflect", "hit", "miss", "body"],
        );
        let name = |projectile| impact(&plans, projectile, true, None).map(|fx| fx.name);
        assert_eq!(name("missbolt").as_deref(), Some("miss"));
        assert_eq!(name("attackBolt").as_deref(), Some("miss"));
        let only_body = plan(vec![], vec![arrival(ActorRole::Target, 4)], &["body"]);
        assert!(impact(&only_body, "attackBolt", false, None).is_none());
    }

    #[test]
    fn each_impact_rolls_the_variables_its_effect_reads() {
        use fmt_swtor::gom::epp::RolledParam;
        let roll = |step, choices: &[(&str, i64)]| RollCmd {
            var_name: "varPower".into(),
            choices: choices.iter().map(|(v, w)| ((*v).into(), *w)).collect(),
            step,
            trigger: None,
        };
        let hit = PlayFx {
            params: vec![("POWER".into(), "1".into())],
            ..arrival(ActorRole::World, 1)
        };
        let mut base = ResolvedFx::default();
        base.apply_params(&hit.params);
        let plans = [Arc::new(ScriptPlan {
            name: "epp.shot".into(),
            start: Start::Hit,
            script: Script {
                steps: 2,
                effects: vec![hit],
                rolls: vec![roll(1, &[("1", 1), ("2", 1)]), roll(2, &[("9", 1)])],
                rolled_params: vec![RolledParam {
                    effect: 0,
                    param: 0,
                    var_name: "varPower".into(),
                }],
                ..Default::default()
            },
            effects: vec![Some(Arc::new(base))],
            voices: Vec::new(),
            weapons: Vec::new(),
            caster_weapons: Vec::new(),
            gate: None,
            action_clips: Vec::new(),
        })];
        let mut seen = [0; 2];
        for _ in 0..200 {
            let fx = impact(&plans, "attackBolt", true, None).unwrap();
            assert_eq!(fx.condition_values.len(), 1);
            // The roll of another step never decides.
            let power: usize = fx.condition_values[0].1.parse().unwrap();
            seen[power - 1] += 1;
        }
        assert!(seen.iter().all(|n| *n > 60), "{seen:?}");
    }

    #[test]
    fn an_impact_plays_in_front_of_the_surface() {
        let at = in_front(Vec3::ZERO, Vec3::new(0.0, 0.0, -2.0));
        assert!((at.z + 2.0 - IN_FRONT).abs() < 1e-6);
        assert_eq!(in_front(Vec3::ONE, Vec3::ONE), Vec3::ONE);
    }

    /// The landings of one use without a target, by the time they came at.
    fn landings(activation: Activation, break_at: Option<u64>) -> Vec<u64> {
        let mut w = World::default();
        let mut def = sim::AbilityDef::instant(SHOT, 100, 3_000);
        def.activation = Some(activation);
        w.abilities = vec![def];
        w.rules.free_aim = true;
        w.units.push(sim::Unit::new(ME, 100_000, [0, 0, 0], false));
        w.step(&[(
            ME,
            Intent::Use {
                ability: SHOT,
                aim: Aim::Facing([0.0, 0.0, 1.0]),
            },
        )]);
        let mut waiting = Landings::default();
        assert!(waiting.wait_for(Some(&w), ME, SHOT, AIR), "it runs");
        let mut out = Vec::new();
        for _ in 0..200 {
            for (who, ability, shot) in waiting.landed(Some(&w)) {
                assert_eq!((who, ability, shot), (ME, SHOT, AIR));
                out.push(w.now);
            }
            if break_at.is_some_and(|t| w.now >= t) {
                w.units[0].caster.activating = None;
            }
            w.step(&[]);
        }
        assert!(waiting.0.is_empty());
        out
    }

    #[test]
    fn a_finished_cast_and_every_tick_of_a_channel_land() {
        assert_eq!(landings(Activation::Cast { ms: 1_000 }, None).len(), 1);
        assert!(landings(Activation::Cast { ms: 1_000 }, Some(500)).is_empty());
        for at_once in [false, true] {
            let ticks = landings(Activation::channel(3_000, 1_000, at_once), None);
            assert_eq!(ticks.len(), 3 + usize::from(at_once), "{ticks:?}");
        }
        let broken = landings(Activation::channel(3_000, 1_000, true), Some(1_500));
        assert_eq!(broken.len(), 2, "{broken:?}");
    }

    #[test]
    fn an_attack_without_a_cast_lands_at_once() {
        let mut w = World::default();
        w.abilities = vec![sim::AbilityDef::instant(SHOT, 100, 3_000)];
        w.units.push(sim::Unit::new(ME, 100_000, [0, 0, 0], false));
        assert!(!Landings::default().wait_for(Some(&w), ME, SHOT, AIR));
        assert!(!Landings::default().wait_for(None, ME, SHOT, AIR));
    }
}
