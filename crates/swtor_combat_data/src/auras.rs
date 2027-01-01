//! What an ability leaves behind: its buffs and debuffs (`sim::aura`), from
//! its effect records (`fmt_swtor::gom::effect`).
//!
//! An ability's effect records call one another (`effAction_CallEffect`):
//! the ones nothing calls run when it lands, and they call the rest on the
//! caster or the target. A record that lasts (a duration) is an aura; one
//! that does not runs at once and may call further records.
//!
//! Each record and sub-effect is gated by conditions. A sub-effect's
//! conditions combine with its postfix logic list (`effPostfixElements`),
//! joined with AND when it has none. The ones that depend on the moment
//! (alive, in combat, in cover, in range, stealthed, dual wielding, the
//! primary target) become checks the sim runs when the aura goes on and
//! before each of its periodic ticks; the ones it has no state for
//! (resolve, the hit landing) are left to the sim, which applies an aura
//! only when the strike lands and checks resolve itself. The ones that
//! depend on the character's build (a skill-tree ability, a talent, the
//! discipline, a `cnd.*` conditional) are judged against the character's
//! `known` set, which holds its trained abilities and talents, its
//! discipline's `dis.*` id and the conditionals it passes. The target's
//! rank (`IfToughness`) is judged when the aura goes on (`AuraDef::requires`).
//! `Else` reads as the opposite of the sub-effect before it.

use std::collections::{BTreeMap, BTreeSet};

use fmt_swtor::gom::effect::{self, Call, EffectRecord, SubEffect};
use fmt_swtor::gom::known;
use sim::aura::{
    Absorb, AuraDef, AuraTick, AuraUse, Check, CondChange, Conditional, Deed, On, Reaction,
    Redirect, Reflect, Stat, Whom,
};
use sim::resolve::{Attack, DamageType};

use crate::abilities::Ability;
use crate::combat::{Caster, Keys, Kind, Tables};

/// Whether a condition holds for a character with only its trained
/// abilities, or is the sim's to judge when the aura lands (`true`).
pub fn holds(c: &effect::Condition, known: &BTreeSet<u64>) -> bool {
    use effect::*;
    if c.kind == COND_HAS_ABILITY {
        return c.ability.is_some_and(|id| known.contains(&id)) != c.negated;
    }
    // The character's discipline (`dis.*`), and the `cnd.*` conditionals it
    // passes, are in `known` (`arsenal::player_kit`).
    if c.kind == COND_IS_DISCIPLINE {
        return c.disciplines.iter().any(|d| known.contains(d)) != c.negated;
    }
    if c.kind == COND_PASSES_CONDITIONAL {
        return c.conditional.is_some_and(|id| known.contains(&id)) != c.negated;
    }
    match c.kind {
        COND_IF_CALLED_BY_EFFECT
        | COND_IS_ALIVE
        | COND_IS_ENEMY
        | COND_IS_FRIEND
        | COND_IN_RANGE
        | COND_IS_IN_COMBAT
        | COND_IS_NOT_IN_COMBAT
        | COND_IS_PLAYER
        | COND_IS_NOT_PLAYER
        | COND_IF_SPELL_HIT
        | COND_IF_PRIMARY_TARGET
        | COND_IS_IN_COVER
        | COND_IS_NOT_IN_COVER
        | COND_IS_STEALTHED
        | COND_IS_NOT_STEALTHED
        | COND_IS_DUAL_WIELDING
        | COND_IS_NOT_DUAL_WIELDING
        | COND_IS_DEAD
        | COND_NOT_HAS_EFFECT
        // The target's rank: judged when the aura goes on.
        | COND_IF_TOUGHNESS => true,
        // ImmuneByResolve: the sim checks resolve when the aura lands.
        COND_IMMUNE_BY_RESOLVE => true,
        _ => false,
    }
}

/// What a sub-effect's conditions say: it never runs, always runs, or runs
/// when a check holds in the sim (a condition that depends on the moment).
#[derive(Debug, Clone, PartialEq)]
pub enum Gate {
    Never,
    Always,
    When(Check),
}

/// A condition's value before the fight: a fixed truth value, or a check
/// the sim runs when the effect goes on or ticks.
#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Const(bool),
    Runtime(Check),
}

impl Expr {
    fn and(self, other: Expr) -> Expr {
        match (self, other) {
            (Expr::Const(false), _) | (_, Expr::Const(false)) => Expr::Const(false),
            (Expr::Const(true), x) | (x, Expr::Const(true)) => x,
            (Expr::Runtime(a), Expr::Runtime(b)) => {
                let mut list = match a {
                    Check::All(items) => items,
                    x => vec![x],
                };
                match b {
                    Check::All(items) => list.extend(items),
                    x => list.push(x),
                }
                Expr::Runtime(Check::All(list))
            }
        }
    }

    fn or(self, other: Expr) -> Expr {
        match (self, other) {
            (Expr::Const(true), _) | (_, Expr::Const(true)) => Expr::Const(true),
            (Expr::Const(false), x) | (x, Expr::Const(false)) => x,
            (Expr::Runtime(a), Expr::Runtime(b)) => {
                let mut list = match a {
                    Check::Any(items) => items,
                    x => vec![x],
                };
                match b {
                    Check::Any(items) => list.extend(items),
                    x => list.push(x),
                }
                Expr::Runtime(Check::Any(list))
            }
        }
    }

    fn not(self) -> Expr {
        match self {
            Expr::Const(b) => Expr::Const(!b),
            Expr::Runtime(check) => Expr::Runtime(Check::Not(Box::new(check))),
        }
    }

    fn into_gate(self) -> Gate {
        match self {
            Expr::Const(false) => Gate::Never,
            Expr::Const(true) => Gate::Always,
            Expr::Runtime(check) => Gate::When(check),
        }
    }
}

/// The condition's sim check when it depends on the moment (`IsInCombat`,
/// `InCover`, `InRange` and the rest), or `None` for one judged from the
/// build or left to the sim's own landing checks (`IfToughness`, resolve).
fn runtime_check(c: &effect::Condition) -> Option<Check> {
    use effect::*;
    let who = match c.actor {
        Some(ACTOR_CASTER) => Whom::Source,
        _ => Whom::Wearer,
    };
    let neg = c.negated;
    Some(match c.kind {
        COND_IS_ALIVE => Check::Alive { who, negated: neg },
        COND_IS_DEAD => Check::Alive { who, negated: !neg },
        COND_IS_ENEMY => Check::Enemy(!neg),
        COND_IS_FRIEND => Check::Enemy(neg),
        COND_IS_IN_COMBAT => Check::InCombat { who, negated: neg },
        COND_IS_NOT_IN_COMBAT => Check::InCombat { who, negated: !neg },
        COND_IS_IN_COVER => Check::InCover { who, negated: neg },
        COND_IS_NOT_IN_COVER => Check::InCover { who, negated: !neg },
        COND_IS_STEALTHED => Check::Stealthed { who, negated: neg },
        COND_IS_NOT_STEALTHED => Check::Stealthed { who, negated: !neg },
        COND_IS_DUAL_WIELDING => Check::DualWielding { who, negated: neg },
        COND_IS_NOT_DUAL_WIELDING => Check::DualWielding { who, negated: !neg },
        COND_IS_PLAYER => Check::Player { who, negated: neg },
        COND_IS_NOT_PLAYER => Check::Player { who, negated: !neg },
        // The bounds are in tens of metres, as the ability records' ranges
        // are: 1.6 is 16 m, or 1,600 cm.
        COND_IN_RANGE => Check::InRange {
            min_cm: c.min.map(|m| (m * 1_000.0).round() as i32),
            max_cm: c.max.map(|m| (m * 1_000.0).round() as i32),
            range_type: c.range_type.unwrap_or(1),
            negated: neg,
        },
        COND_IF_PRIMARY_TARGET => Check::PrimaryTarget { who, negated: neg },
        COND_IF_SPELL_HIT => Check::SpellHit { negated: neg },
        _ => return None,
    })
}

/// The sim's id for what an `AbilitySpec` names: one of the ability's
/// effect records, or an ability (its effects).
fn spec_of(a: &Ability, id: u64) -> Option<play::AbilityId> {
    a.effect_record_ids
        .iter()
        .find(|(r, _)| *r == id)
        .map(|(_, aura)| *aura)
        .or_else(|| a.ability_ids.get(&id).copied())
}

/// A condition's value: `Else` reads as the opposite of whether the
/// sub-effect before it ran; a runtime condition leaves a check for the
/// sim; the rest is judged from the build.
fn condition_expr(
    c: &effect::Condition,
    known: &BTreeSet<u64>,
    previous: &Expr,
    ability: Option<&Ability>,
) -> Expr {
    use effect::*;
    if c.kind == COND_ELSE {
        return previous.clone().not();
    }
    if c.kind == COND_HAS_EFFECT || c.kind == COND_NOT_HAS_EFFECT {
        let negated = c.negated != (c.kind == COND_NOT_HAS_EFFECT);
        let who = match c.actor {
            Some(ACTOR_CASTER) => Whom::Source,
            _ => Whom::Wearer,
        };
        if let Some(id) = c.ability.filter(|id| *id != 0) {
            return match ability.and_then(|a| spec_of(a, id)) {
                Some(aura) => Expr::Runtime(Check::Has { who, aura, negated }),
                None => Expr::Const(negated),
            };
        }
        if let Some(tag) = c.tag {
            return Expr::Runtime(Check::HasTag {
                who,
                tags: vec![tag],
                negated,
            });
        }
        return Expr::Const(negated);
    }
    if let Some(check) = runtime_check(c) {
        return Expr::Runtime(check);
    }
    Expr::Const(holds(c, known))
}

/// An `IfHealth` condition as the sim's check, about the caster or `target`.
fn health_check(c: &effect::Condition, target: Whom) -> Option<Check> {
    if c.kind != effect::COND_IF_HEALTH {
        return None;
    }
    Some(Check::Health {
        who: match c.actor {
            Some(effect::ACTOR_CASTER) => Whom::Source,
            _ => target,
        },
        cmp: c.comparison.unwrap_or(2).clamp(0, 255) as u8,
        per_mille: c.per_mille?,
        negated: c.negated,
    })
}

/// Evaluates a sub-effect's postfix logic over its conditions' values, as
/// `effect_program::passes` does: no logic list joins every condition with
/// AND; a key the map does not hold counts as passing; operands left over
/// are joined with AND.
fn evaluate_logic(s: &SubEffect, values: &[Expr]) -> Expr {
    let all = || {
        values
            .iter()
            .cloned()
            .fold(Expr::Const(true), |a, b| a.and(b))
    };
    if s.logic.is_empty() {
        return all();
    }
    let mut stack: Vec<Expr> = Vec::new();
    for entry in &s.logic {
        match entry {
            effect::Logic::Condition(key) => {
                let v = s
                    .checks
                    .iter()
                    .position(|c| c.key == *key)
                    .map(|i| values[i].clone())
                    .unwrap_or(Expr::Const(true));
                stack.push(v);
            }
            effect::Logic::And | effect::Logic::Or => {
                let (Some(b), Some(a)) = (stack.pop(), stack.pop()) else {
                    return all();
                };
                stack.push(if matches!(entry, effect::Logic::And) {
                    a.and(b)
                } else {
                    a.or(b)
                });
            }
        }
    }
    stack.into_iter().fold(Expr::Const(true), |a, b| a.and(b))
}

/// Each sub-effect's condition gate, in order: `Else` passes only when the
/// sub-effect before it did not. Conditions that depend on the moment read
/// as passing here and come back as `Gate::When` checks for the sim.
pub fn gates_with(
    subs: &[SubEffect],
    known: &BTreeSet<u64>,
    ability: Option<&Ability>,
) -> Vec<Gate> {
    let mut out = Vec::with_capacity(subs.len());
    let mut previous = Expr::Const(true);
    for s in subs {
        let values: Vec<Expr> = s
            .checks
            .iter()
            .map(|c| {
                // A record's own gate can ask for health (`IfHealth`), which
                // the sim judges as the record starts.
                match health_check(c, Whom::Wearer) {
                    Some(check) if s.actions.is_empty() => Expr::Runtime(check),
                    _ => condition_expr(c, known, &previous, ability),
                }
            })
            .collect();
        let gate = evaluate_logic(s, &values);
        previous = gate.clone();
        out.push(gate.into_gate());
    }
    out
}

/// Each sub-effect's gate, without an ability's effect records to resolve
/// `HasEffect` names against.
pub fn gates(subs: &[SubEffect], known: &BTreeSet<u64>) -> Vec<Gate> {
    gates_with(subs, known, None)
}

/// Which of a record's sub-effects can run, in order: each one's conditions
/// pass and `Else` takes the opposite of the sub-effect before it.
pub fn runs_with(
    subs: &[SubEffect],
    known: &BTreeSet<u64>,
    ability: Option<&Ability>,
) -> Vec<bool> {
    gates_with(subs, known, ability)
        .into_iter()
        .map(|g| !matches!(g, Gate::Never))
        .collect()
}

pub fn runs(subs: &[SubEffect], known: &BTreeSet<u64>) -> Vec<bool> {
    runs_with(subs, known, None)
}

/// Whether a gate can run at all (it has not been ruled out by the build).
pub fn can_run(gate: &Gate) -> bool {
    !matches!(gate, Gate::Never)
}

/// The rank checks (`IfToughness`) among a sub-effect's conditions, as the
/// sim judges them on `who`.
pub fn toughness_checks(s: &SubEffect, who: Whom) -> Vec<Check> {
    s.checks
        .iter()
        .filter(|c| c.kind == effect::COND_IF_TOUGHNESS)
        .filter_map(|c| {
            Some(Check::Toughness {
                who,
                cmp: c.comparison?.clamp(0, 255) as u8,
                value: c.toughness?.clamp(0, 255) as u8,
                negated: c.negated,
            })
        })
        .collect()
}

/// The runtime checks a record's own gate leaves for the sim, when the gate
/// depends on the moment; `None` when the build rules the record out.
fn record_gate_checks(
    r: &EffectRecord,
    known: &BTreeSet<u64>,
    ability: Option<&Ability>,
) -> Option<Vec<Check>> {
    match r.subs.first() {
        Some(s) if s.actions.is_empty() => {
            match gates_with(std::slice::from_ref(s), known, ability)
                .into_iter()
                .next()
            {
                Some(Gate::Never) => None,
                Some(Gate::When(check)) => Some(vec![check]),
                _ => Some(vec![]),
            }
        }
        _ => Some(vec![]),
    }
}

/// The record's gate (its first sub-effect when that holds no actions).
fn gate_sub(r: &EffectRecord) -> Option<&SubEffect> {
    r.subs.first().filter(|s| s.actions.is_empty())
}

/// Whom a sub-effect's target filters send its deeds to among a group: the
/// user's companion (`Companion`), its master (`Master`), or its party
/// (`PartyMembers`, `RaidMembers`).
pub fn group_of(filters: &[i64]) -> Option<Whom> {
    filters.iter().find_map(|f| match *f {
        effect::FILTER_COMPANION => Some(Whom::Companion),
        effect::FILTER_MASTER => Some(Whom::Master),
        effect::FILTER_PARTY | effect::FILTER_RAID => Some(Whom::Group),
        _ => None,
    })
}

/// Whether a record runs at all: its first sub-effect, when it holds no
/// actions, is the record's own gate.
fn gate_with(r: &EffectRecord, known: &BTreeSet<u64>, ability: Option<&Ability>) -> bool {
    match r.subs.first() {
        Some(s) if s.actions.is_empty() => {
            can_run(&gates_with(std::slice::from_ref(s), known, ability)[0])
        }
        _ => true,
    }
}

/// Whether a record's first sub-effect, when it holds no actions, passes.
pub fn gate(r: &EffectRecord, known: &BTreeSet<u64>) -> bool {
    gate_with(r, known, None)
}

/// Run when the effect is applied (no trigger, or on apply or refresh), or
/// when its projectile arrives, which in the sim is when it lands.
fn immediate(triggers: &[i64]) -> bool {
    triggers.iter().all(|t| {
        matches!(
            *t,
            effect::TRIGGER_ON_APPLY | effect::TRIGGER_ON_REFRESH | 3 | 19
        )
    })
}

/// What an ability's records leave, and do at once, when it lands.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// Index into `Ability::effect_records`, and whether it goes on the user.
    pub auras: Vec<(usize, bool)>,
    /// The auras among `auras` that go to the user's group, companion or
    /// master instead (their call's target filter).
    pub whoms: Vec<(usize, Whom)>,
    /// The target's cast is interrupted, locked for this long.
    pub interrupt_ms: Option<u64>,
    /// The tags of the record that interrupts, which an immunity names.
    pub interrupt_tags: Vec<i64>,
    /// Tags the records on the way to the interrupt refuse on the target
    /// (`NotHasEffect`): a target carrying one is not interrupted.
    pub interrupt_unless: Vec<i64>,
    /// Some record stuns, roots or slows: the auras carry it.
    pub controls: bool,
    /// Rank checks a lasting record takes from the sub-effects that call
    /// it (Force Wave's knockdown stun reaches only weak and standard
    /// enemies, because the sub-effect that calls it checks their rank).
    pub requires: Vec<(usize, Vec<Check>)>,
    /// The knockbacks of records that act at once (Force Wave, Overload):
    /// the record, the sub-effect holding the throw and the rank checks
    /// on the way to it.
    pub throws: Vec<(usize, usize, Vec<Check>)>,
}

/// Follows the calls from the records nothing calls.
pub fn plan(a: &Ability) -> Plan {
    let mut out = Plan::default();
    let records = &a.effect_records;
    let by_number: BTreeMap<i64, usize> = records
        .iter()
        .enumerate()
        .map(|(i, (n, _, _))| (*n, i))
        .collect();
    let mut called = BTreeSet::new();
    for (_, _, r) in records {
        for (s, action) in r.actions() {
            if let Some(c) = Call::of(s, action) {
                called.insert(c.effect);
            }
            if matches!(
                action.kind,
                known::ACTION_STUN
                    | effect::ACTION_IMMOBILIZE
                    | effect::ACTION_SILENCE
                    | known::ACTION_MOVEMENT_SPEED
            ) {
                out.controls = true;
            }
        }
    }
    let walk = Walk {
        ability: a,
        records,
        by_number: &by_number,
        known: &a.known_abilities,
        self_only: a.numbers.max_range_metres.unwrap_or(0.0) <= 0.0
            || matches!(a.numbers.target_rule, Some(0) | Some(11)),
        friendly: a.numbers.target_rule == Some(3),
    };
    let mut seen = BTreeSet::new();
    for (i, (n, _, _)) in records.iter().enumerate() {
        if *n >= 1 && !called.contains(n) {
            walk.visit(i, None, None, &[], 0, &mut seen, &mut out);
        }
    }
    // The root record (number 0) checks the target before the rest runs.
    // A target it refuses is not interrupted: Distraction refuses a target
    // that carries an uninterruptible effect.
    if out.interrupt_ms.is_some()
        && let Some(&root) = by_number.get(&0)
    {
        for t in walk.refused_tags(&records[root].2) {
            if !out.interrupt_unless.contains(&t) {
                out.interrupt_unless.push(t);
            }
        }
    }
    out
}

/// A record that holds on while its ability's effect is up rather than for
/// a time: a passive record (`SetPassive`, no duration, no tick) of an
/// ability that is used, which changes its wearer's stats or turns damage
/// aside. Guard's protection on its ally and its mark on the guardian
/// are such records; they hold until taken off.
pub fn holds_on(r: &EffectRecord) -> bool {
    // A tick rate is allowed when nothing it ticks harms or heals. Guard's
    // protection ticks every 3 seconds only to check its range and show
    // its look.
    let ticks_amounts = r.actions().any(|(s, x)| {
        s.triggers.contains(&effect::TRIGGER_ON_TICK)
            && matches!(
                x.kind,
                known::ACTION_DAMAGE | known::ACTION_WEAPON_DAMAGE | known::ACTION_HEAL
            )
    });
    r.passive
        && !r.lasts()
        && (r.tick_ms.is_none() || !ticks_amounts)
        && r.actions().any(|(s, x)| {
            s.triggers.is_empty()
                && matches!(
                    x.kind,
                    known::ACTION_STAT_MODIFIER | effect::ACTION_REDIRECT_DAMAGE
                )
        })
}

/// A channel's own state record: the passive, lasting-free record of an
/// ability that channels, when it puts its state on its user for the
/// channel's length (Force Barrier's root and damage immunity,
/// Telekinetic Throw's tags). Unlike `holds_on`, it ends with the channel.
pub fn channel_state(a: &Ability, r: &EffectRecord) -> bool {
    a.numbers.channeling_seconds.unwrap_or(0.0) > 0.0
        && r.passive
        && !r.lasts()
        && r.actions().any(|(s, x)| {
            s.triggers.is_empty()
                && matches!(
                    x.kind,
                    known::ACTION_STAT_MODIFIER
                        | effect::ACTION_GRANT_IMMUNITY
                        | effect::ACTION_IMMOBILIZE
                )
        })
}

/// How an ability's strike flies (`effAction_InvokeProjectile`): in a set
/// time (`TimedProjectile`, `TravelTime`) or at its speed (`TravelSpeed`,
/// in units of 10 m a second, as ranges are).
pub fn travel(a: &Ability) -> Option<sim::Travel> {
    let x = a
        .effect_records
        .iter()
        .flat_map(|(_, _, r)| r.actions())
        .map(|(_, x)| x)
        .find(|x| x.kind == effect::ACTION_INVOKE_PROJECTILE)?;
    if x.flag(effect::P_TIMED_PROJECTILE) {
        let ms = x.int(effect::P_TRAVEL_TIME).unwrap_or(0).max(0) as u64;
        return (ms > 0).then_some(sim::Travel { ms, cm_per_s: 0 });
    }
    let speed = x.float(effect::P_TRAVEL_SPEED).unwrap_or(0.0);
    (speed > 0.0).then(|| sim::Travel {
        ms: 0,
        cm_per_s: (speed * 1_000.0).round() as i64,
    })
}

struct Walk<'a> {
    ability: &'a Ability,
    records: &'a [(i64, String, EffectRecord)],
    by_number: &'a BTreeMap<i64, usize>,
    known: &'a BTreeSet<u64>,
    /// The ability goes on its user (no reach, or a self target rule).
    self_only: bool,
    /// It goes on a friend (a heal's target rule).
    friendly: bool,
}

impl Walk<'_> {
    /// Who a lasting record goes on: the caster when a call says so; a
    /// debuff on the target; a buff on the user of an attack or of a
    /// self-only ability, on the friend a friendly ability targets.
    fn on_self(&self, r: &EffectRecord, to_caster: Option<bool>) -> bool {
        if to_caster == Some(true) {
            return true;
        }
        match r.buff_type {
            Some(effect::BUFF_NEGATIVE) => false,
            Some(effect::BUFF_POSITIVE) => !self.friendly,
            _ => self.self_only,
        }
    }

    /// The tags a record refuses on its target: each sub-effect with no
    /// actions and no triggers whose condition is that the target carries
    /// no effect with one of them (`NotHasEffect` by tag).
    fn refused_tags(&self, r: &EffectRecord) -> Vec<i64> {
        let gates = gates_with(&r.subs, self.known, Some(self.ability));
        r.subs
            .iter()
            .zip(gates)
            .filter(|(s, _)| s.actions.is_empty() && s.triggers.is_empty())
            .filter_map(|(_, g)| match g {
                Gate::When(Check::HasTag {
                    who: Whom::Wearer,
                    tags,
                    negated: true,
                }) => Some(tags),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn visit(
        &self,
        i: usize,
        to_caster: Option<bool>,
        group: Option<Whom>,
        inherited: &[Check],
        depth: u32,
        seen: &mut BTreeSet<usize>,
        out: &mut Plan,
    ) {
        let r = &self.records[i].2;
        if depth > 4 || !gate_with(r, self.known, Some(self.ability)) {
            return;
        }
        // A protection that holds until taken off goes on the caster when
        // its record says so, otherwise on the friend it is used on.
        let caster_mark = holds_on(r)
            && r.subs
                .first()
                .is_some_and(|s| s.filters.contains(&effect::FILTER_CASTER));
        let channel = self.records[i].0 == 1 && channel_state(self.ability, r);
        if r.lasts() || holds_on(r) || channel {
            if seen.insert(i) {
                let on_self = caster_mark || self.on_self(r, to_caster);
                out.auras.push((i, on_self));
                if let Some(w) = group {
                    out.whoms.push((i, w));
                }
                if !inherited.is_empty() && !on_self {
                    out.requires.push((i, inherited.to_vec()));
                }
            }
            return;
        }
        for (k, (s, ok)) in r
            .subs
            .iter()
            .zip(runs_with(&r.subs, self.known, Some(self.ability)))
            .enumerate()
        {
            if !ok || !immediate(&s.triggers) {
                continue;
            }
            // The rank checks on the way here, and this sub-effect's own.
            let mut checks = inherited.to_vec();
            checks.extend(toughness_checks(s, Whom::Wearer));
            for action in &s.actions {
                if let Some(c) = Call::of(s, action)
                    && let Some(&j) = self.by_number.get(&c.effect)
                {
                    let group = group_of(&s.filters).or(group);
                    let passed: &[Check] = if c.to_caster { &[] } else { &checks };
                    self.visit(j, Some(c.to_caster), group, passed, depth + 1, seen, out);
                }
                if action.kind == effect::ACTION_BALLISTIC_IMPULSE
                    && to_caster != Some(true)
                    && !out.throws.iter().any(|(x, y, _)| (*x, *y) == (i, k))
                {
                    out.throws.push((i, k, checks.clone()));
                }
                if action.kind == known::ACTION_ABILITY_INTERRUPT {
                    out.interrupt_ms = Some(crate::arsenal::INTERRUPT_LOCK_MS);
                    for t in &r.tags {
                        if !out.interrupt_tags.contains(t) {
                            out.interrupt_tags.push(*t);
                        }
                    }
                    for t in self.refused_tags(r) {
                        if !out.interrupt_unless.contains(&t) {
                            out.interrupt_unless.push(t);
                        }
                    }
                }
            }
        }
    }
}

/// The launch speed one unit of a knockback's momentum (`effParam_Momentum`)
/// gives, in cm a second ([estimate]). The server works out the throw and
/// sends the client only its path, so the scale is not in the data. It is
/// set so that Force Push (momentum 3 at a pitch of 20 degrees) throws
/// about 12 m.
pub const KNOCKBACK_CM_S_PER_MOMENTUM: f32 = 720.0;

/// The client's gravity for a body in free fall, in cm a second squared
/// (25 m/s²).
pub const FALL_GRAVITY_CM_S2: f32 = 2_500.0;

/// A knockback's throw as a ballistic arc: launched at its momentum's
/// speed and its pitch (`effParam_Pitch`, degrees above the ground), under
/// the client's gravity. Gives the ground distance in cm and the time in
/// the air in ms. A steep pitch (Orbital Strike's 88 degrees) throws a
/// unit up more than back, and a flat one (Backstab's 1 degree) only
/// knocks it down where it stands.
pub fn ballistic_throw(momentum: f32, pitch_degrees: f32) -> (i32, u64) {
    if momentum <= 0.0 {
        return (0, 0);
    }
    let speed = momentum * KNOCKBACK_CM_S_PER_MOMENTUM;
    let pitch = pitch_degrees.clamp(0.0, 90.0).to_radians();
    let distance = speed * speed * (2.0 * pitch).sin() / FALL_GRAVITY_CM_S2;
    let flight = 2.0 * speed * pitch.sin() / FALL_GRAVITY_CM_S2;
    // At least 1 cm, so the throw still counts as one and knocks down.
    (
        (distance.round() as i32).max(1),
        (flight * 1_000.0).round() as u64,
    )
}

/// `effCondition_ImmuneByResolve`.
const COND_IMMUNE_BY_RESOLVE: i64 = 79;

/// `cbtSpellType_Tech` and `cbtSpellType_Force` on a trigger.
const SPELL_TYPE_TECH: i64 = 2;
const SPELL_TYPE_FORCE: i64 = 3;

/// The damage type of a ticking damage action: the record's own
/// `effParam_DamageType` (Kinetic, Energy, Elemental or Internal), else the
/// weapon's for a weapon strike, as a direct hit has it.
fn tick_damage_type(action: &known::Action, attack: Attack, caster: Caster) -> DamageType {
    match action.int(known::PARAM_DAMAGE_TYPE) {
        Some(known::DAMAGE_ENERGY) => DamageType::Energy,
        Some(known::DAMAGE_ELEMENTAL) => DamageType::Elemental,
        Some(known::DAMAGE_INTERNAL) => DamageType::Internal,
        Some(known::DAMAGE_KINETIC) => DamageType::Kinetic,
        _ if attack.is_weapon() && caster.weapon.is_some_and(|w| w.energy) => DamageType::Energy,
        _ if attack.is_weapon() => DamageType::Kinetic,
        // A Force or tech tick that names no type ([inferred]: internal).
        _ => DamageType::Internal,
    }
}

/// An ability's tags, as talents and procs name it: its first effect
/// record's (`/<level>/0`) `SetTags`, and its own record id, which some
/// tag sets list.
pub fn ability_tags(a: &Ability) -> Vec<i64> {
    let mut out: Vec<i64> = a
        .effect_records
        .iter()
        .filter(|(n, _, _)| *n == 0)
        .flat_map(|(_, _, r)| r.tags.iter().copied())
        .collect();
    out.extend(
        a.ability_ids
            .iter()
            .filter(|(_, id)| **id == a.id)
            .map(|(record, _)| *record as i64),
    );
    out.sort_unstable();
    out.dedup();
    out
}

/// A talent's or passive's change to abilities' numbers
/// (`effAction_ModifyMetaStat`): the stat (`STAT_*`, int 6), its amount
/// (`effParam_Amount`: percent for chances and shares, seconds for times,
/// points for costs) and the ability tags it applies to.
pub fn meta_of(action: &known::Action) -> Option<sim::aura::MetaMod> {
    use sim::aura::{MetaMod, MetaStat};
    let amount = action.float(effect::P_META_AMOUNT)?;
    if amount == 0.0 {
        return None;
    }
    let (stat, value) = match action.int(known::PARAM_STAT_ID)? {
        79 | 129 | 130 => (MetaStat::Damage, per_mille(amount / 100.0)),
        83 => (MetaStat::Healing, per_mille(amount / 100.0)),
        116 | 122 | 133 | 135 => (MetaStat::Critical, per_mille(amount / 100.0)),
        114 | 120 | 232 | 233 => (MetaStat::Accuracy, per_mille(amount / 100.0)),
        64 => (MetaStat::Cooldown, (amount * 1000.0).round() as i32),
        68..=70 => (MetaStat::CostFlat, (amount * 100.0).round() as i32),
        104 => (MetaStat::AoeRadius, (amount * 1000.0).round() as i32),
        220 => (MetaStat::DamageLowHealth, per_mille(amount / 100.0)),
        221 => (MetaStat::DamageVsBleeding, per_mille(amount / 100.0)),
        250 => (MetaStat::DamageVsBurning, per_mille(amount / 100.0)),
        389 => (MetaStat::DamageVsAccuracyReduced, per_mille(amount / 100.0)),
        391 => (MetaStat::LifestealFixed, per_mille(amount / 100.0)),
        392 => (MetaStat::LifestealPercent, per_mille(amount / 100.0)),
        _ => return None,
    };
    Some(MetaMod {
        abilities: vec![],
        tags: action.tags.clone(),
        stat,
        value,
    })
}

/// How far a guardian may be from its ally for Guard to take its share, cm.
/// Guard's description names 15 m.
pub const GUARD_RANGE_CM: i32 = 1_500;

/// A conditional stat change (`ApplyConditionalStatMod`,
/// `ApplyConditionalMetaStatMod`): the stat, its amount, the tag the other
/// side (`Actor` 3) or the wearer (2) must carry, and whether that tag must
/// be the wearer's own.
pub fn conditional_of(action: &known::Action) -> Option<Conditional> {
    let tag = action.int(effect::P_CONDITIONAL_TAG).filter(|t| *t != 0)?;
    let change = if action.kind == effect::ACTION_CONDITIONAL_META {
        CondChange::Meta(meta_of(action)?)
    } else {
        let amount = action
            .float(effect::P_AMOUNT_MAX)
            .filter(|v| *v != 0.0)
            .or(action.float(effect::P_AMOUNT_MIN))?;
        let stat = stat_of(action.int(known::PARAM_STAT_ID)?)?;
        CondChange::Stat(stat, per_mille(amount))
    };
    Some(Conditional {
        tag,
        own: action.flag(effect::P_CONDITIONAL_OWN),
        on_wearer: action.int(effect::P_ACTOR) == Some(effect::ACTOR_CASTER),
        change,
    })
}

/// The sim's stat for a `STAT_*` id, if it plays one.
pub fn stat_of(id: i64) -> Option<Stat> {
    Some(match id {
        8 => Stat::MaxHealth,
        21 => Stat::Reduction(DamageType::Elemental),
        22 => Stat::Reduction(DamageType::Internal),
        23 => Stat::Reduction(DamageType::Kinetic),
        24 => Stat::Reduction(DamageType::Energy),
        44 => Stat::HealingTaken,
        46 => Stat::DamageTaken,
        48 => Stat::Armour,
        49 => Stat::StealthLevel,
        50 => Stat::DetectionLevel,
        79 => Stat::DamageDone,
        81 => Stat::Threat,
        83 => Stat::HealingDone,
        114 => Stat::Accuracy(Attack::Melee),
        115 => Stat::Defence(Attack::Melee),
        116 => Stat::Critical(Attack::Melee),
        120 => Stat::Accuracy(Attack::Ranged),
        121 => Stat::Defence(Attack::Ranged),
        122 => Stat::Critical(Attack::Ranged),
        133 => Stat::Critical(Attack::Force),
        135 => Stat::Critical(Attack::Tech),
        232 => Stat::Accuracy(Attack::Force),
        233 => Stat::Accuracy(Attack::Tech),
        234 => Stat::Defence(Attack::Force),
        235 => Stat::Defence(Attack::Tech),
        249 => Stat::PushbackResist,
        _ => return None,
    })
}

fn per_mille(v: f32) -> i32 {
    (v * 1000.0).round() as i32
}

/// The attack an over-time action is resolved as, by its spell type.
fn attack_of(action: &known::Action) -> Attack {
    match action.int(known::PARAM_SPELL_TYPE) {
        Some(3) => Attack::Force,
        Some(2) => Attack::Tech,
        _ if action.kind == known::ACTION_DAMAGE => Attack::Tech,
        _ => Attack::Melee,
    }
}

/// The sim's aura for a record, with its over-time amounts and absorbs
/// worked at the caster's level from the install's tables.
pub fn aura_def(
    a: &Ability,
    name: &str,
    r: &EffectRecord,
    on_self: bool,
    tables: &Tables,
    keys: &Keys,
    caster: Caster,
) -> AuraDef {
    let cx = Build {
        a,
        tables,
        keys,
        caster,
        passive: false,
    };
    cx.aura(name, r, on_self, 0)
}

/// What building an ability's auras needs at every depth of its calls.
#[derive(Clone, Copy)]
struct Build<'a> {
    a: &'a Ability,
    tables: &'a Tables,
    keys: &'a Keys,
    caster: Caster,
    /// Building a passive's aura: its strikes are its own. An ability's
    /// hidden records that strike deliver the ability's own damage, which
    /// its definition already counts.
    passive: bool,
}

/// How deep one record's calls are followed into reactions.
const MAX_CALL_DEPTH: u32 = 4;

/// The sim's moment for a trigger (`effTrigger_*`) that is a reaction.
fn on_of(trigger: i64) -> Option<On> {
    Some(match trigger {
        2 => On::Tick,
        8 => On::EffectReceived,
        31 => On::PreDeath,
        23 => On::Moved,
        10 => On::DamageDealt,
        4 => On::DamageTaken,
        32 => On::HealingDealt,
        33 => On::HealingTaken,
        39 | 40 => On::AbilityUsed,
        5 => On::Removed,
        6 => On::Expired,
        41 => On::EnterCombat,
        42 => On::ExitCombat,
        25 => On::Kill,
        14 => On::ChargesUp,
        16 => On::ChargesDown,
        _ => return None,
    })
}

/// Whom a sub-effect's target filters point it at, in a reaction: the
/// other side of what happened (`TriggerTarget`, `TriggerCaster`,
/// `Attacker`), the aura's caster (`Caster`), or else its wearer.
fn whom_of(filters: &[i64], otherwise: Whom) -> Whom {
    if filters.iter().any(|f| matches!(*f, 10 | 19 | 20)) {
        Whom::Other
    } else if let Some(w) = group_of(filters) {
        w
    } else if filters.contains(&effect::FILTER_CASTER) {
        Whom::Source
    } else {
        otherwise
    }
}

impl Build<'_> {
    fn by_number(&self, n: i64) -> Option<usize> {
        self.a.effect_records.iter().position(|(m, _, _)| *m == n)
    }

    /// The sim's id for what an `AbilitySpec` names: one of this ability's
    /// effect records, or an ability (its effects).
    fn spec(&self, id: u64) -> Option<play::AbilityId> {
        spec_of(self.a, id)
    }

    /// A sub-effect's condition gate, with the build's answers folded into
    /// its postfix logic and the previous sub-effect's gate kept for `Else`.
    fn gate_expr(&self, s: &SubEffect, previous: &Expr) -> Expr {
        let values: Vec<Expr> = s
            .checks
            .iter()
            .map(|c| self.condition_expr(s, c, previous))
            .collect();
        evaluate_logic(s, &values)
    }

    fn condition_expr(&self, s: &SubEffect, c: &effect::Condition, previous: &Expr) -> Expr {
        use effect::*;
        if c.kind == COND_ELSE {
            return previous.clone().not();
        }
        if let Some(check) = runtime_check(c) {
            return Expr::Runtime(check);
        }
        let who = match c.actor {
            Some(ACTOR_CASTER) => Whom::Source,
            _ => whom_of(&s.filters, Whom::Wearer),
        };
        let check = match c.kind {
            COND_HAS_EFFECT | COND_NOT_HAS_EFFECT => {
                let negated = c.negated != (c.kind == COND_NOT_HAS_EFFECT);
                match (c.ability.filter(|id| *id != 0), c.tag) {
                    (Some(id), _) => match self.spec(id) {
                        Some(aura) => Check::Has { who, aura, negated },
                        None => return Expr::Const(false),
                    },
                    (None, Some(tag)) => Check::HasTag {
                        who,
                        tags: vec![tag],
                        negated,
                    },
                    _ => return Expr::Const(false),
                }
            }
            COND_RANDOM_CHANCE => match c.per_mille {
                Some(p) => Check::Chance(p.clamp(0, 1_000) as u32),
                None => return Expr::Const(false),
            },
            COND_IF_CHARGES if !c.negated => Check::Charges(c.count.unwrap_or(1).max(0) as u32),
            COND_IF_HEALTH => match health_check(c, who) {
                Some(check) => check,
                None => return Expr::Const(false),
            },
            // HasSpecifiedResourceAmount: Focus, Force or energy.
            78 => match c.amount {
                Some(amount) => Check::Resource {
                    who,
                    cmp: c.comparison.unwrap_or(6).clamp(0, 255) as u8,
                    amount: (amount * 100.0).round() as i64,
                },
                None => return Expr::Const(false),
            },
            // IsTargetCaster, IsPartyMember.
            74 => Check::IsSource {
                who: whom_of(&s.filters, Whom::Wearer),
                negated: c.negated,
            },
            8 => Check::InGroup {
                who: whom_of(&s.filters, Whom::Other),
                negated: c.negated,
            },
            COND_IF_TOUGHNESS => match (c.comparison, c.toughness) {
                (Some(comparison), Some(toughness)) => Check::Toughness {
                    who: match c.actor {
                        Some(ACTOR_CASTER) => Whom::Source,
                        _ => whom_of(&s.filters, Whom::Other),
                    },
                    cmp: comparison.clamp(0, 255) as u8,
                    value: toughness.clamp(0, 255) as u8,
                    negated: c.negated,
                },
                _ => return Expr::Const(false),
            },
            _ => return Expr::Const(holds(c, &self.a.known_abilities)),
        };
        Expr::Runtime(check)
    }

    /// What a sub-effect's actions do, each with whom it goes to.
    fn deeds(&self, s: &SubEffect, to: Whom, depth: u32, out: &mut Vec<(Whom, Deed)>) {
        let from = out.len();
        self.deeds_of(s, to, depth, out);
        // The records change an ability's cooldown and its recharge by the
        // same amount side by side (Threatening Focus); the sim keeps one
        // timer for both, so the pair moves it once.
        fn unwrapped(d: &Deed) -> &Deed {
            let mut d = d;
            while let Deed::When { then, .. } = d {
                d = then;
            }
            d
        }
        let moved: Vec<(play::AbilityId, i64)> = out[from..]
            .iter()
            .filter_map(|(_, d)| match unwrapped(d) {
                Deed::Cooldown(a, Some(ms)) => Some((*a, *ms)),
                _ => None,
            })
            .collect();
        let mut i = from;
        while i < out.len() {
            if let Deed::Recharge(a, ms) = unwrapped(&out[i].1)
                && moved.contains(&(*a, *ms))
            {
                out.remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// What the immediate sub-effects of `r` do as it lands on `whom`, each
    /// behind `record_checks` and the sub-effect's own gate.
    fn at_once(
        &self,
        r: &EffectRecord,
        record_checks: &[Check],
        whom: Whom,
        depth: u32,
        out: &mut Vec<(Whom, Deed)>,
    ) {
        let gates = gates_with(&r.subs, &self.a.known_abilities, Some(self.a));
        for (inner, gate) in r.subs.iter().zip(gates) {
            if matches!(gate, Gate::Never) || !immediate(&inner.triggers) {
                continue;
            }
            let mut checks = record_checks.to_vec();
            if let Gate::When(check) = gate {
                checks.push(check);
            }
            let mut produced = Vec::new();
            self.deeds(inner, whom_of(&inner.filters, whom), depth, &mut produced);
            if checks.is_empty() {
                out.extend(produced);
            } else {
                for (w, d) in produced {
                    out.push((
                        w,
                        Deed::When {
                            checks: checks.clone(),
                            then: Box::new(d),
                        },
                    ));
                }
            }
        }
    }

    fn deeds_of(&self, s: &SubEffect, to: Whom, depth: u32, out: &mut Vec<(Whom, Deed)>) {
        let (key, level) = (
            self.keys.key(self.caster.attacker),
            crate::combat::read_level(self.a, self.caster.level),
        );
        for action in &s.actions {
            match action.kind {
                known::ACTION_CALL_EFFECT => {
                    let Some(c) = Call::of(s, action) else {
                        continue;
                    };
                    let Some(j) = self.by_number(c.effect) else {
                        continue;
                    };
                    let (_, name, r) = &self.a.effect_records[j];
                    if depth >= MAX_CALL_DEPTH {
                        continue;
                    }
                    let Some(record_checks) =
                        record_gate_checks(r, &self.a.known_abilities, Some(self.a))
                    else {
                        continue;
                    };
                    let whom = if c.to_caster { Whom::Source } else { to };
                    if r.lasts() {
                        let on_self = whom != Whom::Other;
                        out.push((
                            whom,
                            Deed::Apply(Box::new(self.aura(name, r, on_self, depth + 1))),
                        ));
                        // The aura keeps only what the record does later on.
                        // A script event it runs as it starts goes off here.
                        let mut started = Vec::new();
                        self.at_once(r, &record_checks, whom, depth + 1, &mut started);
                        out.extend(started.into_iter().filter(|(_, d)| runs_script(d)));
                    } else {
                        // A record that does its work at once: its own
                        // immediate sub-effects, where it was sent.
                        self.at_once(r, &record_checks, whom, depth + 1, out);
                    }
                }
                effect::ACTION_REMOVE_EFFECT => out.push((to, Deed::RemoveSelf)),
                // Dispel of named effects (most often its own, as it ends).
                10 => {
                    if let Some(id) = action.int(effect::P_ABILITY_SPEC).filter(|id| *id != 0)
                        && let Some(aura) = self.spec(id as u64)
                    {
                        out.push((to, Deed::Remove(aura)));
                    } else if !action.tags.is_empty() {
                        out.push((to, Deed::RemoveTagged(action.tags.clone())));
                    } else {
                        out.push((to, Deed::Cleanse(Vec::new())));
                    }
                }
                effect::ACTION_MODIFY_CHARGES => {
                    let n = action
                        .float(effect::P_AMOUNT_MAX)
                        .filter(|v| *v != 0.0)
                        .or(action.float(effect::P_AMOUNT_MIN))
                        .unwrap_or(0.0)
                        .round() as i32;
                    if n != 0 {
                        out.push((
                            to,
                            Deed::Charges {
                                tags: action.tags.clone(),
                                n,
                            },
                        ));
                    }
                }
                // ModifyCooldown: seconds off (or on) a named ability's, or a
                // share of what is left (-1 finishes it).
                112 => {
                    let amount = action
                        .float(effect::P_META_AMOUNT)
                        .filter(|v| *v != 0.0)
                        .or(action.float(effect::P_AMOUNT_MIN))
                        .unwrap_or(0.0);
                    let percent = action.flag(effect::P_IS_PERCENTAGE);
                    if let Some(id) = action.int(effect::P_ABILITY_SPEC)
                        && let Some(ability) = self.spec(id as u64)
                        && amount != 0.0
                    {
                        out.push((
                            Whom::Source,
                            if percent && amount <= -1.0 {
                                Deed::Cooldown(ability, None)
                            } else if percent {
                                Deed::CooldownShare(ability, per_mille(amount))
                            } else {
                                Deed::Cooldown(ability, Some((amount * 1000.0).round() as i64))
                            },
                        ));
                    }
                }
                // ResetTimer: the aura starts its whole time again.
                effect::ACTION_RESET_TIMER => out.push((to, Deed::ResetTimer)),
                // AbilityCancel: the cast or channel stops.
                effect::ACTION_ABILITY_CANCEL => out.push((to, Deed::CancelCast)),
                // ExecuteAbility: the named ability goes off on the target.
                effect::ACTION_EXECUTE_ABILITY => {
                    if let Some(id) = action.int(effect::P_ABILITY_SPEC)
                        && let Some(ability) = self.a.ability_ids.get(&(id as u64)).copied()
                    {
                        let whom = match action.int(effect::P_TO_ACTOR) {
                            Some(effect::ACTOR_CASTER) => Whom::Source,
                            _ => to,
                        };
                        out.push((whom, Deed::Execute(ability)));
                    }
                }
                // ModifyAbilityCharges, ModifyRechargeTime: on the user's
                // named ability.
                effect::ACTION_MODIFY_ABILITY_CHARGES => {
                    let n = action
                        .float(effect::P_AMOUNT_MAX)
                        .or(action.float(effect::P_AMOUNT_MIN))
                        .unwrap_or(0.0)
                        .round() as i32;
                    if let Some(id) = action.int(effect::P_ABILITY_SPEC)
                        && let Some(ability) = self.spec(id as u64)
                        && n != 0
                    {
                        out.push((Whom::Source, Deed::AbilityCharges(ability, n)));
                    }
                }
                effect::ACTION_MODIFY_RECHARGE_TIME => {
                    let s = action.float(effect::P_META_AMOUNT).unwrap_or(0.0);
                    if let Some(id) = action.int(effect::P_ABILITY_SPEC)
                        && let Some(ability) = self.spec(id as u64)
                        && s != 0.0
                        && !action.flag(effect::P_IS_PERCENTAGE)
                    {
                        out.push((
                            Whom::Source,
                            Deed::Recharge(ability, (s * 1000.0).round() as i64),
                        ));
                    }
                }
                // ModifyActiveDuration: the tagged auras last longer.
                effect::ACTION_MODIFY_ACTIVE_DURATION => {
                    let ms = action.int(effect::P_DURATION).unwrap_or(0);
                    if ms != 0 && !action.tags.is_empty() {
                        let whom = match action.int(effect::P_ACTOR) {
                            Some(effect::ACTOR_CASTER) => Whom::Source,
                            _ => to,
                        };
                        out.push((
                            whom,
                            Deed::Extend {
                                tags: action.tags.clone(),
                                ms,
                            },
                        ));
                    }
                }
                known::ACTION_HEAL => {
                    if let Some(p) = action.float(known::PARAM_MULTIPLIER).filter(|p| *p > 0.0) {
                        out.push((to, Deed::Heal(per_mille(p))));
                    }
                }
                // ExecuteHydraHook: the scripts of the effects already on the
                // target (3) are not looked up.
                effect::ACTION_EXECUTE_HYDRA_HOOK => {
                    let owner = action
                        .int(effect::P_HOOK_OWNER)
                        .unwrap_or(effect::HOOK_ON_SCRIPT);
                    let event = action
                        .strings
                        .iter()
                        .find(|(k, _)| *k == effect::P_HOOK_EVENT)
                        .map(|(_, event)| event.trim())
                        .unwrap_or("");
                    let on_target = owner == effect::HOOK_ON_TARGET;
                    if !event.is_empty()
                        && (on_target || owner == effect::HOOK_ON_SCRIPT && s.hydra.is_some())
                    {
                        out.push((
                            to,
                            Deed::Hook {
                                script: s.hydra,
                                event: event.to_string(),
                                on_target,
                            },
                        ));
                    }
                }
                // Cooldown: a named ability's cooldown starts (`TimerSpec`,
                // `Duration`), on the user.
                37 => {
                    let ms = action.int(effect::P_DURATION).unwrap_or(0);
                    if let Some(id) = action.int(100)
                        && let Some(ability) = self.spec(id as u64)
                        && ms > 0
                    {
                        out.push((
                            Whom::Source,
                            Deed::StartCooldown {
                                ability,
                                ms: ms as u64,
                                paced: !action.flag(177),
                            },
                        ));
                    }
                }
                // SpendForce, SpendEnergy: resource taken (`Amount`).
                49 | 74 => {
                    let amount = action.float(effect::P_META_AMOUNT).unwrap_or(0.0);
                    if amount > 0.0 {
                        out.push((to, Deed::Resource(-(amount * 100.0).round() as i64)));
                    }
                }
                // SpendHealth: a share of current or maximum health.
                52 => {
                    let of_current = per_mille(action.float(107).unwrap_or(0.0));
                    let of_max = per_mille(action.float(108).unwrap_or(0.0));
                    if of_current > 0 || of_max > 0 {
                        out.push((to, Deed::SpendHealth { of_current, of_max }));
                    }
                }
                // RestoreActionPoints, RestoreForce, RestoreEnergy.
                14 | 22 | 70 => {
                    let amount = action
                        .float(known::PARAM_AMOUNT)
                        .filter(|v| *v != 0.0)
                        .or(action.float(effect::P_AMOUNT_MIN))
                        .unwrap_or(0.0);
                    if amount != 0.0 {
                        out.push((to, Deed::Resource((amount * 100.0).round() as i64)));
                    }
                }
                known::ACTION_DAMAGE | known::ACTION_WEAPON_DAMAGE => {
                    let share = match self.caster.attacker {
                        crate::combat::Attacker::Player => crate::combat::PLAYER_WEAPON_SHARE,
                        crate::combat::Attacker::Rank(_)
                        | crate::combat::Attacker::Toughness(_) => crate::combat::NPC_WEAPON_SHARE,
                    };
                    if let Ok(w) = crate::combat::worked_action(
                        self.a,
                        action.damage,
                        self.tables,
                        Kind::Damage,
                        key,
                        level,
                        self.caster.bonus_damage,
                        share,
                        self.caster.weapon,
                    ) && w.max > 0
                    {
                        let attack = attack_of(action);
                        out.push((
                            to,
                            Deed::Damage(AuraTick {
                                every: 1_000,
                                amount: (w.min + w.max) / 2,
                                heal: false,
                                attack,
                                damage_type: tick_damage_type(action, attack, self.caster),
                                can_crit: true,
                                lifesteal: per_mille(action.damage.health_steal),
                                max_health_share: 0,
                            }),
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    /// A lasting record's sub-effects that wait for a trigger, as the sim's
    /// reactions.
    fn reactions(&self, r: &EffectRecord, depth: u32) -> Vec<Reaction> {
        let mut out = vec![];
        let mut previous = Expr::Const(true);
        for s in &r.subs {
            let ons: Vec<(On, Option<&effect::Trigger>)> = s
                .triggers
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let on = on_of(*t)?;
                    // The two lists walk the same trigger list in order, so
                    // each trigger reads its own parameters (Force Barrier
                    // has three OnTick triggers with different TickNumbers).
                    let info = s
                        .trigger_info
                        .get(i)
                        .filter(|x| x.kind == *t)
                        .or_else(|| s.trigger_info.iter().find(|x| x.kind == *t));
                    Some((on, info))
                })
                .collect();
            let gate = self.gate_expr(s, &previous);
            previous = gate.clone();
            let checks = match gate.into_gate() {
                Gate::Never => None,
                Gate::Always => Some(vec![]),
                Gate::When(check) => Some(vec![check]),
            };
            if ons.is_empty() || s.actions.is_empty() {
                continue;
            }
            // The aura's own over-time tick (its damage or heal) is built
            // into its tick, so it is not a reaction as well.
            if ons.iter().all(|(on, _)| *on == On::Tick)
                && s.actions.iter().any(|x| {
                    matches!(
                        x.kind,
                        known::ACTION_DAMAGE | known::ACTION_WEAPON_DAMAGE | known::ACTION_HEAL
                    )
                })
            {
                continue;
            }
            // Damage taken breaking a crowd control is the aura's own flag.
            if ons.iter().all(|(on, _)| *on == On::DamageTaken)
                && s.actions
                    .iter()
                    .all(|x| x.kind == effect::ACTION_REMOVE_EFFECT)
            {
                continue;
            }
            let Some(checks) = checks else { continue };
            let to = whom_of(&s.filters, Whom::Wearer);
            let mut deeds = vec![];
            self.deeds(s, to, depth, &mut deeds);
            if deeds.is_empty() {
                continue;
            }
            for (on, info) in ons {
                let mut checks = checks.clone();
                let mut every = 0;
                // A trigger narrowed to outcomes: a critical, or attacks
                // the wearer avoided.
                let on = match info {
                    Some(t) if t.on_avoided && on == On::DamageTaken => On::Avoided,
                    _ => on,
                };
                if let Some(t) = info {
                    if on == On::EffectReceived {
                        if t.tags.is_empty() {
                            continue;
                        }
                        checks.push(Check::Received {
                            tags: t.tags.clone(),
                            from_source: t.actor == Some(effect::ACTOR_CASTER),
                            refreshes: t.refreshes,
                        });
                    }
                    if t.on_critical {
                        checks.push(Check::Critical);
                    }
                    if on == On::Tick
                        && let Some(n) = t.tick_number.filter(|n| *n > 0)
                    {
                        checks.push(Check::TickNumber(n as u32));
                    }
                    if let Some(p) = t.chance.filter(|p| *p < 1_000) {
                        checks.push(Check::Chance(p.max(0) as u32));
                    }
                    every = t.rate_limit_ms.unwrap_or(0).max(0) as u64;
                    if on == On::AbilityUsed {
                        match (t.ability.filter(|id| *id != 0), t.tag) {
                            (Some(id), _) => match self.spec(id) {
                                Some(ability) => checks.push(Check::Ability(vec![ability])),
                                // It waits for an ability the character lacks.
                                None => continue,
                            },
                            (None, Some(tag)) => checks.push(Check::AbilityTag(vec![tag])),
                            (None, None) => {}
                        }
                    }
                }
                // One reaction for each set of deeds going to one place.
                let mut whoms: Vec<Whom> = deeds.iter().map(|(w, _)| *w).collect();
                whoms.dedup();
                for whom in whoms {
                    out.push(Reaction {
                        on,
                        every,
                        checks: checks.clone(),
                        to: whom,
                        deeds: deeds
                            .iter()
                            .filter(|(w, _)| *w == whom)
                            .map(|(_, d)| d.clone())
                            .collect(),
                    });
                }
            }
        }
        out
    }

    fn aura(&self, name: &str, r: &EffectRecord, on_self: bool, depth: u32) -> AuraDef {
        let (a, tables, keys, caster) = (self.a, self.tables, self.keys, self.caster);
        let mut def = self.aura_body(a, name, r, on_self, tables, keys, caster);
        def.from = a.id;
        if let Some((initial, max)) = r.charges {
            def.charges = Some((initial.max(0) as u32, max.max(0) as u32));
        }
        def.persist_at_zero = r.persist_at_zero;
        def.tags = r.tags.clone();
        // A glow shows at once, or (a counter such as Centering) once the
        // aura holds as many charges as its record asks.
        let threshold = match r.charges {
            Some((_, max)) if max > 1 => max.max(0) as u32,
            _ => 0,
        };
        def.procs = r
            .procs
            .iter()
            .filter_map(|id| self.a.ability_ids.get(id).map(|a| (*a, threshold)))
            .collect();
        def.reactions = self.reactions(r, depth);
        // The record's gate on the wearer's rank, judged as it goes on.
        if let Some(g) = gate_sub(r) {
            def.requires = toughness_checks(g, Whom::Wearer);
        }
        if holds_on(r) && !self.passive {
            def.duration = sim::aura::PERMANENT;
        }
        if r.hidden && !self.passive {
            for reaction in &mut def.reactions {
                reaction.deeds.retain(|d| !matches!(d, Deed::Damage(_)));
            }
            def.reactions.retain(|r| !r.deeds.is_empty());
        }
        def
    }

    #[allow(clippy::too_many_arguments)]
    fn aura_body(
        &self,
        a: &Ability,
        name: &str,
        r: &EffectRecord,
        on_self: bool,
        tables: &Tables,
        keys: &Keys,
        caster: Caster,
    ) -> AuraDef {
        let mut def = AuraDef::new(
            play::rotation::ability(name),
            r.duration_ms.unwrap_or(0).max(0) as u64,
        );
        def.positive = match r.buff_type {
            Some(effect::BUFF_POSITIVE) => true,
            Some(effect::BUFF_NEGATIVE) => false,
            _ => on_self,
        };
        def.hidden = r.hidden;
        // The install's stack limits run from 1 to 30.
        def.max_stacks = r.max_stacks.unwrap_or(1).clamp(1, 99) as u32;
        def.ignore_alacrity = r.ignore_alacrity;
        def.stacking = sim::aura::Stacking {
            by_caster: r.stack_by_caster,
            by_tag: r.stack_by_tag,
            tags: r.stack_tags.clone(),
            multi_target: r.stack_multi_target,
        };
        def.resolve_gate = r
            .subs
            .first()
            .filter(|s| s.actions.is_empty())
            .and_then(|s| s.checks.iter().find(|c| c.kind == COND_IMMUNE_BY_RESOLVE))
            .map(|c| !c.negated);
        let key = keys.key(caster.attacker);
        let level = crate::combat::read_level(a, caster.level);
        let share = match caster.attacker {
            crate::combat::Attacker::Player => crate::combat::PLAYER_WEAPON_SHARE,
            crate::combat::Attacker::Rank(_) | crate::combat::Attacker::Toughness(_) => {
                crate::combat::NPC_WEAPON_SHARE
            }
        };
        let standard_healing = tables.at(Kind::Healing, key, level).unwrap_or(0) as f32;
        let sub_gates = gates_with(&r.subs, &a.known_abilities, Some(a));
        // Which damage types (1 Kinetic, 2 Energy, 3 Elemental, 4 Internal)
        // its `GrantImmunity` actions cover: all four make it immune to
        // all damage (Force Barrier).
        let mut immune_damage_types = [false; 4];
        for (s, gate) in r.subs.iter().zip(&sub_gates) {
            if matches!(gate, Gate::Never) {
                continue;
            }
            // A sub-effect gated on the target's rank: a stun or a throw
            // that only lesser enemies suffer gates the whole aura (it is
            // the aura); anything else under such a gate is left out.
            let tough = toughness_checks(s, Whom::Wearer);
            if !tough.is_empty() && !std::ptr::eq(s, &r.subs[0]) {
                let control = s.actions.iter().any(|x| {
                    matches!(
                        x.kind,
                        known::ACTION_STUN | effect::ACTION_BALLISTIC_IMPULSE
                    )
                });
                if !control {
                    continue;
                }
                def.requires.extend(tough);
            }
            // A sub-effect's gate holds back only its own actions. The aura
            // has one gate for its whole body, so a gate goes on the aura
            // when its sub-effect is the record's gate (it has no actions)
            // or when the sub-effect adds something to the aura's body. A
            // gated sub-effect that adds nothing, such as the class stealth's
            // `AbilityActivate` that runs only after a vanish, leaves the
            // rest of the aura alone. Its reactions carry their own gates.
            let before = def.clone();
            let on_tick = s.triggers.contains(&effect::TRIGGER_ON_TICK);
            let pre_damage = s.triggers.contains(&12);
            let on_damage = s.triggers.contains(&effect::TRIGGER_ON_DAMAGE_TAKEN);
            for action in &s.actions {
                let amount = action
                    .float(known::PARAM_AMOUNT)
                    .filter(|v| *v != 0.0)
                    .or(action.float(known::PARAM_MULTIPLIER))
                    .unwrap_or(0.0);
                match action.kind {
                    known::ACTION_STAT_MODIFIER if immediate(&s.triggers) => {
                        if let (Some(stat), Some(id)) = (
                            action.int(known::PARAM_STAT_ID).and_then(stat_of),
                            action.int(known::PARAM_STAT_ID),
                        ) && amount != 0.0
                        {
                            let _ = id;
                            def.stats.push((stat, per_mille(amount)));
                        }
                    }
                    known::ACTION_MOVEMENT_SPEED if immediate(&s.triggers) => {
                        if let Some(p) = action.float(known::PARAM_MULTIPLIER)
                            && p > 0.0
                        {
                            if p < 100.0 {
                                def.slow = Some(p.round() as u32);
                            } else if p > 100.0 && action.flag(effect::P_SPEED_IS_ADDITIVE) {
                                def.speed_add += (p - 100.0).round() as u32;
                            } else if p > 100.0 {
                                def.speed = Some(p.round() as u32);
                            }
                        }
                    }
                    known::ACTION_STUN if immediate(&s.triggers) => def.stun = true,
                    effect::ACTION_BALLISTIC_IMPULSE if immediate(&s.triggers) => {
                        let momentum = action.float(effect::P_MOMENTUM).unwrap_or(0.0);
                        let pitch = action.float(effect::P_PITCH).unwrap_or(0.0);
                        let (cm, ms) = ballistic_throw(momentum, pitch);
                        def.knockback = cm;
                        def.knockback_ms = ms;
                        def.knockdown = action
                            .int(effect::P_KNOCKDOWN)
                            .map_or(sim::aura::Knockdown::Never, sim::aura::Knockdown::from_gom);
                    }
                    effect::ACTION_IMMOBILIZE if immediate(&s.triggers) => def.root = true,
                    effect::ACTION_SILENCE if immediate(&s.triggers) => def.silence = true,
                    known::ACTION_BECOME_STEALTHED if immediate(&s.triggers) => def.stealth = true,
                    known::ACTION_HEAL if immediate(&s.triggers) => {
                        if let Some(p) = action.float(known::PARAM_MULTIPLIER)
                            && p > 0.0
                        {
                            def.heal_on_apply = per_mille(p);
                        }
                    }
                    // A hidden record that ticks damage is the delivery of a
                    // multi-hit strike the ability's own damage already counts.
                    known::ACTION_DAMAGE | known::ACTION_WEAPON_DAMAGE if on_tick && !r.hidden => {
                        let worked = crate::combat::worked_action(
                            a,
                            action.damage,
                            tables,
                            Kind::Damage,
                            key,
                            level,
                            caster.bonus_damage,
                            share,
                            caster.weapon,
                        );
                        if let Ok(w) = worked {
                            let attack = attack_of(action);
                            def.tick = Some(AuraTick {
                                every: r.tick_ms.unwrap_or(1_000).max(100) as u64,
                                amount: (w.min + w.max) / 2,
                                heal: false,
                                attack,
                                damage_type: tick_damage_type(action, attack, caster),
                                can_crit: true,
                                lifesteal: per_mille(action.damage.health_steal),
                                max_health_share: 0,
                            });
                        }
                    }
                    known::ACTION_HEAL if on_tick => {
                        let d = action.damage;
                        let share = (d.standard_health_min + d.standard_health_max) / 2.0;
                        let amount = (share * standard_healing * 100.0).round() as i64;
                        // `AmountPercent` heals a share of the wearer's
                        // maximum health (Force Barrier: 1% a tick).
                        let max_health_share =
                            per_mille(action.float(effect::P_HEALTH_PERCENT).unwrap_or(0.0));
                        if amount > 0 || max_health_share > 0 {
                            def.tick = Some(AuraTick {
                                every: r.tick_ms.unwrap_or(1_000).max(100) as u64,
                                amount,
                                heal: true,
                                attack: Attack::Force,
                                damage_type: DamageType::Internal,
                                can_crit: true,
                                lifesteal: 0,
                                max_health_share,
                            });
                        }
                    }
                    known::ACTION_ABSORB_DAMAGE if pre_damage || immediate(&s.triggers) => {
                        let percent = action.float(known::PARAM_MULTIPLIER).unwrap_or(0.0);
                        let d = action.damage;
                        let share = (d.standard_health_min + d.standard_health_max) / 2.0;
                        let fixed = action.float(known::PARAM_AMOUNT).unwrap_or(0.0);
                        // A bubble holds what a heal of the same numbers
                        // would: its healing-power coefficient times the
                        // caster's bonus healing, plus its share of the
                        // standard healing at the caster's level.
                        let coefficient = action
                            .float(effect::P_HEALING_POWER_COEFFICIENT)
                            .unwrap_or(0.0);
                        let pool =
                            (coefficient * caster.bonus_damage + share * standard_healing + fixed)
                                .max(0.0);
                        // It takes only Force and tech attacks when every
                        // trigger that wakes it names one of those spell
                        // types (Saber Ward, Diversion). Spell type 1 on a
                        // trigger takes any attack.
                        let spell_types: Vec<Option<i64>> = s
                            .trigger_info
                            .iter()
                            .filter(|t| t.kind == 12)
                            .map(|t| t.spell_type)
                            .collect();
                        let force_tech = !spell_types.is_empty()
                            && spell_types
                                .iter()
                                .all(|t| matches!(t, Some(SPELL_TYPE_TECH | SPELL_TYPE_FORCE)));
                        def.absorb = Some(Absorb {
                            amount: (pool * 100.0).round() as i64,
                            cut: if percent > 0.0 {
                                per_mille(percent)
                            } else {
                                1_000
                            },
                            force_tech,
                        });
                    }
                    effect::ACTION_REMOVE_EFFECT if on_damage => def.breaks_on_damage = true,
                    effect::ACTION_GRANT_IMMUNITY if immediate(&s.triggers) => {
                        def.immune_tags.extend(action.tags.iter().copied());
                        for kind in action.int_lists.iter().flat_map(|(_, list)| list.iter()) {
                            if (1..=4).contains(kind) {
                                immune_damage_types[*kind as usize - 1] = true;
                            }
                        }
                    }
                    effect::ACTION_MODIFY_META_STAT if immediate(&s.triggers) => {
                        if let Some(m) = meta_of(action) {
                            def.meta.push(m);
                        }
                    }
                    // Guard: half of what hits the ally goes to the guardian,
                    // of enemy players' attacks only, as its description
                    // says, while the guardian is within the 15 m the
                    // description names. (The record's own range check, on
                    // its look and its range icon, says 1.6 tens of metres.)
                    // Enemies' attacks are never redirected, so in PvE Guard
                    // gives only its 5% damage cut and 25% threat cut.
                    effect::ACTION_REDIRECT_DAMAGE if immediate(&s.triggers) => {
                        let share = action.float(effect::P_AMOUNT_PERCENT).unwrap_or(0.0);
                        if share > 0.0 {
                            def.redirect = Some(Redirect {
                                share: (share * 10.0).round() as i32,
                                players: true,
                                range: GUARD_RANGE_CM,
                            });
                            def.out_of_range = out_of_range_record(a, r, GUARD_RANGE_CM);
                            def.looks = look_records(a, r);
                        }
                    }
                    // Saber Reflect: attacks of the kinds it lists come back.
                    effect::ACTION_REFLECT_DAMAGE => {
                        let share = action.float(effect::P_AMOUNT_PERCENT).unwrap_or(0.0);
                        let cap_share = action.float(effect::P_STANDARD_HEALTH_MAX).unwrap_or(0.0);
                        let standard = tables.at(Kind::Damage, key, level).unwrap_or(0) as f32;
                        if share > 0.0 {
                            def.reflect = Some(Reflect {
                                share: per_mille(share),
                                absorb: action.flag(effect::P_ABSORB_DAMAGE),
                                melee: action.flag(effect::P_REFLECT_MELEE),
                                ranged: action.flag(effect::P_REFLECT_RANGED),
                                force: action.flag(effect::P_REFLECT_FORCE),
                                tech: action.flag(effect::P_REFLECT_TECH),
                                cap: if action.flag(effect::P_CAP_DAMAGE) {
                                    (cap_share * standard * 100.0).round() as i64
                                } else {
                                    0
                                },
                            });
                        }
                    }
                    effect::ACTION_CONDITIONAL_STAT | effect::ACTION_CONDITIONAL_META
                        if immediate(&s.triggers) =>
                    {
                        if let Some(c) = conditional_of(action) {
                            def.conditional.push(c);
                        }
                    }
                    _ => {}
                }
            }
            if let Gate::When(check) = gate
                && (s.actions.is_empty() || def != before)
            {
                def.runtime.push(check.clone());
            }
        }
        if immune_damage_types.iter().all(|d| *d) {
            def.immune.damage = true;
        }
        def
    }
}

/// The record an ability's aura calls to show it out of range (`Guard`'s
/// "Out of range." record): a lasting record with an icon whose gate asks
/// the aura's source to be farther than `range_cm` from the wearer. The
/// game marks such a record hidden (`IsHidden` on its duration), as it does
/// the look records, so a hidden record with an icon can be the one.
fn out_of_range_record(a: &Ability, r: &EffectRecord, range_cm: i32) -> Option<play::AbilityId> {
    for (s, action) in r.actions() {
        if action.kind != known::ACTION_CALL_EFFECT {
            continue;
        }
        let Some(c) = Call::of(s, action) else {
            continue;
        };
        let Some((_, name, cr)) = a.effect_records.iter().find(|(n, _, _)| *n == c.effect) else {
            continue;
        };
        if cr.icon.is_none() {
            continue;
        }
        let Some(checks) = record_gate_checks(cr, &a.known_abilities, Some(a)) else {
            continue;
        };
        let away = checks.iter().any(|c| {
            matches!(
                c,
                Check::InRange {
                    min_cm: Some(min),
                    negated: false,
                    ..
                } if *min > range_cm
            )
        });
        if away {
            return Some(play::rotation::ability(name));
        }
    }
    None
}

/// The hidden look records an ability's aura calls, each with the range
/// its gate checks (cm): Guard's tether on the ward (`guard_aura`) while
/// its guardian is within 16 m, and its mark on the guardian
/// (`guard_caster_aura`) from 16 m out.
fn look_records(a: &Ability, r: &EffectRecord) -> Vec<sim::aura::AuraLook> {
    let mut out = Vec::new();
    for (s, action) in r.actions() {
        if action.kind != known::ACTION_CALL_EFFECT {
            continue;
        }
        let Some(c) = Call::of(s, action) else {
            continue;
        };
        let Some((_, name, cr)) = a.effect_records.iter().find(|(n, _, _)| *n == c.effect) else {
            continue;
        };
        if !cr.hidden
            || !cr
                .actions()
                .any(|(_, x)| x.kind == known::ACTION_PLAY_APPEARANCE)
        {
            continue;
        }
        let Some(checks) = record_gate_checks(cr, &a.known_abilities, Some(a)) else {
            continue;
        };
        let range = checks.iter().find_map(|c| match c {
            Check::InRange {
                negated: false,
                min_cm,
                max_cm,
                ..
            } => Some((*min_cm, *max_cm)),
            _ => None,
        });
        if let Some((min_cm, max_cm)) = range {
            out.push(sim::aura::AuraLook {
                id: play::rotation::ability(name),
                min_cm,
                max_cm,
            });
        }
    }
    out
}

/// Every aura an ability leaves, ready for `sim::AbilityDef::auras`.
pub fn uses(a: &Ability, tables: &Tables, keys: &Keys, caster: Caster) -> Vec<AuraUse> {
    let p = plan(a);
    let mut out: Vec<AuraUse> = p
        .auras
        .iter()
        .map(|&(i, on_self)| {
            let (_, name, r) = &a.effect_records[i];
            let mut aura = aura_def(a, name, r, on_self, tables, keys, caster);
            if channel_state(a, r) {
                aura.channel_bound = true;
                if aura.duration == 0 {
                    aura.duration = (a.numbers.channeling_seconds.unwrap_or(0.0) * 1000.0)
                        .round()
                        .max(0.0) as u64;
                }
            }
            for (_, checks) in p.requires.iter().filter(|(j, _)| *j == i) {
                for c in checks {
                    if !aura.requires.contains(c) {
                        aura.requires.push(c.clone());
                    }
                }
            }
            AuraUse {
                aura,
                on_self,
                whom: p.whoms.iter().find(|(j, _)| *j == i).map(|(_, w)| *w),
            }
        })
        .collect();
    // Throws go first: the records throw before they call the stun that
    // holds the target down (Force Wave), and a stun first would fill the
    // target's Resolve and keep the throw off.
    let throws: Vec<AuraUse> = p
        .throws
        .iter()
        .filter_map(|(i, k, checks)| throw_def(a, *i, *k, checks))
        .map(|aura| AuraUse {
            aura,
            on_self: false,
            whom: None,
        })
        .collect();
    out.splice(0..0, throws);
    out
}

/// An instant knockback (a record with no duration, such as Force Wave's)
/// as a hidden aura that lasts one step on each target it reaches: it
/// throws the target, and knocks it down when its record says so, through
/// the same rank, Resolve, cover and immunity rules as a lasting one.
fn throw_def(a: &Ability, i: usize, k: usize, checks: &[Check]) -> Option<AuraDef> {
    let (_, name, r) = &a.effect_records[i];
    let s = r.subs.get(k)?;
    let action = s
        .actions
        .iter()
        .find(|x| x.kind == effect::ACTION_BALLISTIC_IMPULSE)?;
    let momentum = action.float(effect::P_MOMENTUM).unwrap_or(0.0);
    let pitch = action.float(effect::P_PITCH).unwrap_or(0.0);
    let (cm, ms) = ballistic_throw(momentum, pitch);
    if cm <= 0 {
        return None;
    }
    let mut def = AuraDef::new(play::rotation::ability(&format!("{name}#throw{k}")), 0);
    def.from = a.id;
    def.hidden = true;
    def.positive = false;
    def.knockback = cm;
    def.knockback_ms = ms;
    def.knockdown = action
        .int(effect::P_KNOCKDOWN)
        .map_or(sim::aura::Knockdown::Never, sim::aura::Knockdown::from_gom);
    def.requires = checks.to_vec();
    if let Some(g) = gate_sub(r) {
        for c in toughness_checks(g, Whom::Wearer) {
            if !def.requires.contains(&c) {
                def.requires.push(c);
            }
        }
    }
    Some(def)
}

/// Where an aura's on-screen text and icon are: its record's own name,
/// description and icon, or (a record with none, such as Saber Ward's) the
/// ability's.
#[derive(Debug, Clone, PartialEq)]
pub struct AuraText {
    pub id: play::AbilityId,
    pub name: Option<(String, u64)>,
    pub description: Option<(String, u64)>,
    pub icon: Option<String>,
    /// The record's own name as written, for when no string resolves.
    pub fallback: String,
}

/// The text of each aura an ability can leave: the ones it puts on when
/// it lands, and every other lasting record, which its reactions and
/// procs put on.
pub fn texts(a: &Ability) -> Vec<AuraText> {
    let mut order: Vec<usize> = plan(a).auras.into_iter().map(|(i, _)| i).collect();
    for (i, (_, _, r)) in a.effect_records.iter().enumerate() {
        if r.lasts() && !order.contains(&i) {
            order.push(i);
        }
    }
    order
        .into_iter()
        .map(|i| {
            let (_, name, r) = &a.effect_records[i];
            let own = r.name_id.map(|id| ("str.abl".to_string(), id as u64));
            AuraText {
                id: play::rotation::ability(name),
                name: own.clone().or_else(|| a.name_ref.clone()),
                description: r
                    .description_id
                    .map(|id| ("str.abl".to_string(), id as u64)),
                icon: r.icon.clone().or_else(|| a.numbers.animation.clone()),
                fallback: r
                    .name
                    .clone()
                    .unwrap_or_else(|| crate::arsenal::display_name(&a.name)),
            }
        })
        .collect()
}

/// Whether a deed runs an event of a script.
fn runs_script(d: &Deed) -> bool {
    match d {
        Deed::When { then, .. } => runs_script(then),
        Deed::Hook { .. } => true,
        _ => false,
    }
}

/// What an ability does at once when it lands besides striking and its
/// auras: the actions of its records that do not last (a cleanse, a
/// cooldown finished or moved, charges on an aura), followed
/// from the records nothing calls, gated as `plan` gates them. Strikes,
/// heals and lasting records are the definition's and `uses`'. Only a script
/// event that a lasting record runs as it starts is found here.
pub fn deeds_on_land(
    a: &Ability,
    tables: &Tables,
    keys: &Keys,
    caster: Caster,
) -> Vec<(Whom, Deed)> {
    let cx = Build {
        a,
        tables,
        keys,
        caster,
        passive: false,
    };
    let records = &a.effect_records;
    let mut called = BTreeSet::new();
    for (_, _, r) in records {
        for (s, action) in r.actions() {
            if let Some(c) = Call::of(s, action) {
                called.insert(c.effect);
            }
        }
    }
    let mut out = vec![];
    for (n, _, r) in records {
        if *n < 1 || called.contains(n) {
            continue;
        }
        let Some(record_checks) = record_gate_checks(r, &a.known_abilities, Some(a)) else {
            continue;
        };
        let mut landed = Vec::new();
        cx.at_once(r, &record_checks, Whom::Wearer, 0, &mut landed);
        if r.lasts() {
            landed.retain(|(_, d)| runs_script(d));
        }
        out.extend(landed);
    }
    // Lasting records are `uses`'; strikes, heals and resource built are
    // the definition's.
    fn kept(d: &Deed) -> bool {
        match d {
            Deed::When { then, .. } => kept(then),
            Deed::Remove(_)
            | Deed::RemoveTagged(_)
            | Deed::Cleanse(_)
            | Deed::BreakCrowdControl
            | Deed::Charges { .. }
            | Deed::Cooldown(..)
            | Deed::CooldownShare(..)
            | Deed::AbilityCharges(..)
            | Deed::Recharge(..)
            | Deed::Extend { .. }
            | Deed::Execute(_)
            | Deed::Hook { .. } => true,
            _ => false,
        }
    }
    out.retain(|(_, d)| kept(d));
    if a.numbers.useable_while_stunned
        && out.iter().any(|(_, d)| {
            matches!(
                d,
                Deed::RemoveSelf | Deed::RemoveTagged(_) | Deed::Cleanse(_)
            )
        })
    {
        out.push((Whom::Source, Deed::BreakCrowdControl));
    }
    out
}

/// What a passive ability (a skill, a discipline passive, a class trait)
/// keeps on its owner for good: each of its records nothing else calls,
/// and the lasting-for-good records those call at once, as one permanent,
/// hidden aura each with their stat changes, changes to abilities' numbers
/// and reactions. Records that hold none of those are left out.
pub fn passives(a: &Ability, tables: &Tables, keys: &Keys, caster: Caster) -> Vec<AuraDef> {
    let cx = Build {
        a,
        tables,
        keys,
        caster,
        passive: true,
    };
    let player = matches!(caster.attacker, crate::combat::Attacker::Player);
    let records = &a.effect_records;
    let mut called = BTreeSet::new();
    for (_, _, r) in records {
        for (s, action) in r.actions() {
            if let Some(c) = Call::of(s, action) {
                called.insert(c.effect);
            }
        }
    }
    let mut out = vec![];
    let mut seen = BTreeSet::new();
    let mut todo: Vec<usize> = records
        .iter()
        .enumerate()
        .filter(|(_, (n, _, _))| *n >= 1 && !called.contains(n))
        .map(|(i, _)| i)
        .collect();
    while let Some(i) = todo.pop() {
        if !seen.insert(i) || seen.len() > 32 {
            continue;
        }
        let (_, name, r) = &records[i];
        // A timed record is something the passive does now and then, not
        // what it keeps on.
        if r.lasts() || !gate_with(r, &a.known_abilities, Some(a)) {
            continue;
        }
        // A player's passives go on once, as the kit is built, which is no
        // time to judge their health. An enemy's are tried as it is struck.
        if player && gate_sub(r).is_some_and(|s| s.conditions.contains(&effect::COND_IF_HEALTH)) {
            continue;
        }
        for (s, ok) in r
            .subs
            .iter()
            .zip(runs_with(&r.subs, &a.known_abilities, Some(a)))
        {
            if !ok || !immediate(&s.triggers) {
                continue;
            }
            for action in &s.actions {
                if let Some(c) = Call::of(s, action)
                    && let Some(j) = cx.by_number(c.effect)
                {
                    todo.push(j);
                }
            }
        }
        let mut def = cx.aura(name, r, true, 0);
        def.duration = sim::aura::PERMANENT;
        def.hidden = true;
        def.positive = true;
        if !def.stats.is_empty()
            || !def.reactions.is_empty()
            || !def.meta.is_empty()
            || def.speed.is_some()
            || def.immune != sim::aura::Immunity::default()
            // An enemy's may only mark it for its other passives and its
            // attackers' effects, or keep some effects off.
            || !player
                && (!def.tags.is_empty()
                    || !def.immune_tags.is_empty()
                    || !def.conditional.is_empty())
        {
            out.push(def);
        }
    }
    out
}

/// What taking cover keeps on a player while they stay in cover: the
/// lasting record that `abl.state.take_cover` calls when its user is not
/// yet in cover, with only the sub-effects the player's own abilities and
/// talents switch on (`HasAbility`). The game gives +20% ranged defense
/// only with Hold Position (Agent and Smuggler), 5% less damage taken
/// with Deployed Shields or Riot Screen, and full pushback resistance
/// with a talent's effect. Sub-effects that depend on the moment
/// (`IsNotPlayer`, `HasEffect`) are left out, because they are an enemy's
/// or a talent proc's. `None` when the record cannot be found.
pub fn cover_aura(a: &Ability) -> Option<AuraDef> {
    let records = &a.effect_records;
    let take = records
        .iter()
        .flat_map(|(_, _, r)| r.subs.iter())
        .find(|s| {
            s.actions
                .iter()
                .any(|x| x.kind == effect::ACTION_TAKE_COVER)
                && s.conditions.contains(&effect::COND_IS_NOT_IN_COVER)
        })?;
    let called: Vec<i64> = take
        .actions
        .iter()
        .filter_map(|x| Call::of(take, x))
        .map(|c| c.effect)
        .collect();
    let (_, name, r) = records.iter().find(|(n, _, r)| {
        called.contains(n)
            && r.actions()
                .any(|(_, x)| x.kind == known::ACTION_STAT_MODIFIER)
    })?;
    let mut def = AuraDef::new(play::rotation::ability(name), sim::aura::PERMANENT);
    def.from = a.id;
    def.cover = true;
    def.positive = true;
    for (s, gate) in r
        .subs
        .iter()
        .zip(gates_with(&r.subs, &a.known_abilities, Some(a)))
    {
        if gate != Gate::Always {
            continue;
        }
        for x in &s.actions {
            if x.kind != known::ACTION_STAT_MODIFIER {
                continue;
            }
            let (Some(stat), Some(amount)) = (
                x.int(known::PARAM_STAT_ID).and_then(stat_of),
                x.float(known::PARAM_AMOUNT).filter(|v| *v != 0.0),
            ) else {
                continue;
            };
            def.stats.push((stat, per_mille(amount)));
        }
    }
    // The server puts two more things on a player in cover that no player
    // ability, talent or state record applies: the full pushback resistance
    // the cover record gives while the wearer carries the server's cover tag
    // (`986331398374585558`), and Unshakable (`take_cover/49/8`), the effect
    // the record's pushback sub-effect calls through that tag. Leaving cover
    // removes Unshakable by its tag (`6180055464194443893`), so both live on
    // the cover aura and come off with it.
    if !def
        .stats
        .iter()
        .any(|(s, _)| *s == sim::aura::Stat::PushbackResist)
    {
        def.stats.push((sim::aura::Stat::PushbackResist, 1_000));
    }
    if let Some((_, _, unshakable)) = records.iter().find(|(_, _, r)| {
        r.subs.iter().any(|s| {
            s.actions.iter().any(|x| {
                x.kind == effect::ACTION_GRANT_IMMUNITY && x.tags.contains(&INTERRUPT_LOCKOUT_TAG)
            })
        })
    }) {
        for t in &unshakable.tags {
            if !def.tags.contains(t) {
                def.tags.push(*t);
            }
        }
        for s in &unshakable.subs {
            for x in &s.actions {
                if x.kind != effect::ACTION_GRANT_IMMUNITY {
                    continue;
                }
                for t in &x.tags {
                    if !def.immune_tags.contains(t) {
                        def.immune_tags.push(*t);
                    }
                }
            }
        }
    }
    Some(def)
}

/// Builds the toggleable out-of-combat Sprint aura (`abl.player.sprint/30/3`)
/// by evaluating its `COND_ELSE` / `IfElseBlock` talent branches (base +35%,
/// or +50%/+65%/+80% with speed talents) against `a.known_abilities`.
pub fn sprint_aura(a: &Ability) -> Option<AuraDef> {
    let (_, name, r) = a.effect_records.iter().find(|(_, _, r)| {
        r.actions()
            .any(|(_, x)| x.kind == known::ACTION_MOVEMENT_SPEED)
    })?;
    let mut speed_pct: Option<u32> = None;
    for (s, gate) in r
        .subs
        .iter()
        .zip(gates_with(&r.subs, &a.known_abilities, Some(a)))
    {
        if gate == Gate::Never {
            continue;
        }
        for x in &s.actions {
            if x.kind != known::ACTION_MOVEMENT_SPEED {
                continue;
            }
            if let Some(v) = x.float(known::PARAM_AMOUNT) {
                let p = if v > 10.0 {
                    v.round() as u32
                } else {
                    (v * 100.0).round() as u32
                };
                if p > 100 {
                    speed_pct = Some(speed_pct.map_or(p, |cur| cur.max(p)));
                }
            }
        }
    }
    let mut def = AuraDef::new(play::rotation::ability(name), sim::aura::PERMANENT);
    def.from = a.id;
    def.positive = true;
    def.speed = Some(speed_pct.unwrap_or(135));
    def.out_of_combat_only = true;
    def.ignore_alacrity = true;
    Some(def)
}

/// The tag every class interrupt's lockout record carries (Distraction,
/// Quell, Force Kick, Mind Snap, Disruption in the install): an aura that
/// grants immunity to it stops those interrupts (Unshakable, Force Barrier).
const INTERRUPT_LOCKOUT_TAG: i64 = 1_958_973_194_241_254_685;

/// What a character's talents change in its abilities' numbers, as one
/// permanent hidden aura: costs (`STAT_abl_cost_*`) and cooldowns
/// (`STAT_abl_time_cooldown`). The changes the sim does not play yet are
/// returned as lines for the kit's problems.
pub fn talent_aura(
    talents: &[crate::loadout::Talent],
    ids: &BTreeMap<u64, play::AbilityId>,
) -> (Option<AuraDef>, Vec<String>) {
    use sim::aura::{MetaMod, MetaStat};
    let mut meta = vec![];
    let mut unplayed = vec![];
    for t in talents {
        for &(stat, amount, ability) in &t.modifiers {
            let Some(&id) = ids.get(&ability) else {
                continue;
            };
            let (stat, value) = match stat {
                // Action points, Force, energy: hundredths.
                68..=70 => (MetaStat::CostFlat, (amount * 100.0).round() as i32),
                // Seconds.
                64 => (MetaStat::Cooldown, (amount * 1000.0).round() as i32),
                // Shares: 0.3 is 30% more.
                79 | 129 | 130 => (MetaStat::Damage, per_mille(amount)),
                83 => (MetaStat::Healing, per_mille(amount)),
                116 | 122 | 133 | 135 => (MetaStat::Critical, per_mille(amount)),
                114 | 120 | 232 | 233 => (MetaStat::Accuracy, per_mille(amount)),
                // Seconds: its auras' duration, its cast, its global
                // cooldown, its procs' internal cooldown.
                65 => (MetaStat::Duration, (amount * 1000.0).round() as i32),
                62 => (MetaStat::CastTime, (amount * 1000.0).round() as i32),
                66 => (MetaStat::Gcd, (amount * 1000.0).round() as i32),
                229 => (MetaStat::ProcRest, (amount * 1000.0).round() as i32),
                // A proc's chance, in percent points.
                228 => (MetaStat::ProcChance, (amount * 10.0).round() as i32),
                // Reach, in units of 10 m as ranges are: cm.
                71 => (MetaStat::Range, (amount * 1000.0).round() as i32),
                // Seconds: its channel's length, its auras' tick interval.
                63 => (MetaStat::ChannelTime, (amount * 1000.0).round() as i32),
                67 => (MetaStat::TickTime, (amount * 1000.0).round() as i32),
                // Shares: extra critical damage, armour penetration,
                // pushback resistance, threat, absorb and knockback.
                117 | 123 | 134 | 136 => (MetaStat::CritDamage, per_mille(amount)),
                166 => (MetaStat::ArmorPen, per_mille(amount)),
                249 => (MetaStat::PushbackResist, per_mille(amount)),
                81 => (MetaStat::Threat, per_mille(amount)),
                77 => (MetaStat::AbsorbMax, per_mille(amount)),
                84 => (MetaStat::Knockback, per_mille(amount)),
                // A flag: nonzero lets the ability be used while moving.
                390 => (MetaStat::CastWhileMoving, i32::from(amount != 0.0)),
                // Counts: its auras' starting and maximum charges.
                60 => (MetaStat::AuraChargesInitial, amount.round() as i32),
                61 => (MetaStat::AuraChargesMax, amount.round() as i32),
                // Reach: its area-of-effect radius, in units of 10 m as
                // ranges are: cm.
                104 => (MetaStat::AoeRadius, (amount * 1000.0).round() as i32),
                // Shares: more damage against targets below 30% health, or
                // carrying the bleed, burn or accuracy-reduced debuff.
                220 => (MetaStat::DamageLowHealth, per_mille(amount)),
                221 => (MetaStat::DamageVsBleeding, per_mille(amount)),
                250 => (MetaStat::DamageVsBurning, per_mille(amount)),
                389 => (MetaStat::DamageVsAccuracyReduced, per_mille(amount)),
                // Shares: lifesteal added or multiplied.
                391 => (MetaStat::LifestealFixed, per_mille(amount)),
                392 => (MetaStat::LifestealPercent, per_mille(amount)),
                // Ability charges are changed on the definition by
                // [`talent_charges`].
                422 | 423 => continue,
                other => {
                    unplayed.push(format!("{}: STAT {other} {amount} not played", t.name));
                    continue;
                }
            };
            meta.push(MetaMod {
                abilities: vec![id],
                tags: vec![],
                stat,
                value,
            });
        }
    }
    if meta.is_empty() {
        return (None, unplayed);
    }
    let mut def = AuraDef::new(play::rotation::ability("tal.talents"), sim::aura::PERMANENT);
    def.hidden = true;
    def.meta = meta;
    (Some(def), unplayed)
}

/// The changes talents make to abilities' charges: for each ability,
/// `(max charges added, recharge time added in ms)`. `STAT_abl_charges_max`
/// (422) adds charges; `stat_abl_charges_recharge_time` (423) is in seconds
/// and negative shortens the recharge.
pub fn talent_charges(
    talents: &[crate::loadout::Talent],
    ids: &BTreeMap<u64, play::AbilityId>,
) -> BTreeMap<play::AbilityId, (i32, i32)> {
    let mut out: BTreeMap<play::AbilityId, (i32, i32)> = BTreeMap::new();
    for t in talents {
        for &(stat, amount, ability) in &t.modifiers {
            let Some(&id) = ids.get(&ability) else {
                continue;
            };
            match stat {
                422 => out.entry(id).or_default().0 += amount.round() as i32,
                423 => out.entry(id).or_default().1 += (amount * 1000.0).round() as i32,
                _ => {}
            }
        }
    }
    out
}

/// Every ability a proc in `kit` can light on the bar: the abilities its
/// auras (and the auras those put on in turn) name in `SetEffectProcs`.
pub fn proc_abilities(kit: &crate::arsenal::Kit) -> Vec<play::AbilityId> {
    fn walk(def: &AuraDef, out: &mut Vec<play::AbilityId>, depth: u32) {
        out.extend(def.procs.iter().map(|(a, _)| *a));
        if depth > 4 {
            return;
        }
        for r in &def.reactions {
            for d in &r.deeds {
                if let sim::aura::Deed::Apply(inner) = d {
                    walk(inner, out, depth + 1);
                }
            }
        }
    }
    let mut out = vec![];
    for (def, _) in &kit.abilities {
        for u in &def.auras {
            walk(&u.aura, &mut out, 0);
        }
    }
    for p in &kit.passives {
        walk(p, &mut out, 0);
    }
    out.sort_unstable_by_key(|a| a.0);
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::effect::Condition;
    use fmt_swtor::gom::fields::Fields;
    use fmt_swtor::gom::known::Action;

    fn action(kind: i64, ints: Vec<(i64, i64)>, floats: Vec<(i64, f32)>) -> Action {
        Action {
            kind,
            ints,
            floats,
            ..Action::default()
        }
    }

    fn call(n: i64, to: i64) -> Action {
        action(
            known::ACTION_CALL_EFFECT,
            vec![(effect::P_EFFECT_NUMBER, n), (effect::P_TO_ACTOR, to)],
            vec![],
        )
    }

    fn sub(checks: Vec<Condition>, actions: Vec<Action>) -> SubEffect {
        SubEffect {
            conditions: checks.iter().map(|c| c.kind).collect(),
            checks,
            actions,
            ..SubEffect::default()
        }
    }

    fn has(id: u64) -> Condition {
        Condition {
            kind: effect::COND_HAS_ABILITY,
            ability: Some(id),
            negated: false,
            ..Condition::default()
        }
    }

    fn lasting(buff: i64, gate: Vec<Condition>, actions: Vec<Action>) -> EffectRecord {
        EffectRecord {
            duration_ms: Some(6_000),
            buff_type: Some(buff),
            subs: vec![sub(gate, vec![]), sub(vec![], actions)],
            ..EffectRecord::default()
        }
    }

    /// A strike whose main record (1) calls a debuff (2) on its target, a
    /// talent-gated buff (3) on its user, and, unless the target has an
    /// effect, a root (4); `Else` then a slow (5).
    fn strike(known: &[u64]) -> Ability {
        let mut a = Ability::from_record(
            "abl.test.strike",
            &Fields {
                header_ids: vec![],
                class: 0,
                fields: vec![],
            },
        );
        a.numbers.max_range_metres = Some(0.4);
        a.numbers.target_rule = Some(2);
        let main = EffectRecord {
            subs: vec![
                sub(vec![], vec![]),
                sub(
                    vec![],
                    vec![call(2, effect::ACTOR_TARGET), call(3, effect::ACTOR_CASTER)],
                ),
                sub(
                    vec![Condition {
                        kind: effect::COND_HAS_EFFECT,
                        ..Condition::default()
                    }],
                    vec![call(4, effect::ACTOR_TARGET)],
                ),
                sub(
                    vec![Condition {
                        kind: effect::COND_ELSE,
                        ..Condition::default()
                    }],
                    vec![call(5, effect::ACTOR_TARGET)],
                ),
            ],
            ..EffectRecord::default()
        };
        let trauma = lasting(
            effect::BUFF_NEGATIVE,
            vec![],
            vec![action(
                known::ACTION_STAT_MODIFIER,
                vec![(known::PARAM_STAT_ID, 44)],
                vec![(known::PARAM_AMOUNT, -0.2)],
            )],
        );
        let talent = lasting(
            effect::BUFF_POSITIVE,
            vec![has(77)],
            vec![action(
                known::ACTION_STAT_MODIFIER,
                vec![(known::PARAM_STAT_ID, 79)],
                vec![(known::PARAM_AMOUNT, 0.05)],
            )],
        );
        let root = lasting(
            effect::BUFF_NEGATIVE,
            vec![],
            vec![action(effect::ACTION_IMMOBILIZE, vec![], vec![])],
        );
        let slow = lasting(
            effect::BUFF_NEGATIVE,
            vec![],
            vec![action(
                known::ACTION_MOVEMENT_SPEED,
                vec![],
                vec![(known::PARAM_MULTIPLIER, 50.0)],
            )],
        );
        a.effect_records = vec![
            (1, "abl.test.strike/1/1".into(), main),
            (2, "abl.test.strike/1/2".into(), trauma),
            (3, "abl.test.strike/1/3".into(), talent),
            (4, "abl.test.strike/1/4".into(), root),
            (5, "abl.test.strike/1/5".into(), slow),
        ];
        a.known_abilities = std::sync::Arc::new(known.iter().copied().collect());
        a
    }

    fn caster() -> Caster {
        Caster {
            off_hand: None,
            attacker: crate::combat::Attacker::Player,
            level: 1,
            bonus_damage: 0.0,
            weapon: None,
        }
    }

    #[test]
    fn a_records_own_gate_can_ask_for_health() {
        let gate = sub(
            vec![Condition {
                kind: effect::COND_IF_HEALTH,
                per_mille: Some(300),
                comparison: Some(5),
                ..Condition::default()
            }],
            vec![],
        );
        assert_eq!(
            gates(&[gate], &BTreeSet::new()),
            vec![Gate::When(Check::Health {
                who: Whom::Wearer,
                cmp: 5,
                per_mille: 300,
                negated: false,
            })]
        );
    }

    #[test]
    fn calls_are_followed_and_build_passives_gate_them() {
        let p = plan(&strike(&[]));
        // The debuff on the target, and the Else branch's slow: no talent,
        // and the target has no effect.
        assert_eq!(p.auras, vec![(1, false), (4, false)]);
        assert!(p.controls);
        let p = plan(&strike(&[77]));
        assert_eq!(p.auras, vec![(1, false), (2, true), (4, false)]);
    }

    #[test]
    fn records_become_the_sims_auras() {
        let a = strike(&[77]);
        let uses = uses(&a, &Tables::default(), &Keys::default(), caster());
        let trauma = &uses[0].aura;
        assert!(!trauma.positive && !uses[0].on_self);
        assert_eq!(trauma.duration, 6_000);
        assert_eq!(trauma.stats, vec![(Stat::HealingTaken, -200)]);
        assert_eq!(trauma.id, play::rotation::ability("abl.test.strike/1/2"));
        assert!(uses[1].aura.positive && uses[1].on_self);
        assert_eq!(uses[1].aura.stats, vec![(Stat::DamageDone, 50)]);
        assert_eq!(uses[2].aura.slow, Some(50));
        // The three it leaves, then the root its Else branch passed over.
        let texts = texts(&a);
        assert_eq!(texts.len(), 4);
        assert_eq!(texts[0].id, trauma.id);
    }

    #[test]
    fn rpn_or_condition_evaluates_in_auras() {
        let first = Condition {
            key: 1,
            kind: effect::COND_HAS_ABILITY,
            ability: Some(77),
            ..Condition::default()
        };
        let second = Condition {
            key: 2,
            kind: effect::COND_HAS_ABILITY,
            ability: Some(88),
            ..Condition::default()
        };
        let mut only_or = sub(vec![first, second], vec![]);
        only_or.logic = vec![
            effect::Logic::Condition(1),
            effect::Logic::Condition(2),
            effect::Logic::Or,
        ];
        let known: BTreeSet<u64> = [88].into_iter().collect();
        // 88 is trained and 77 is not: only the OR passes.
        assert_eq!(runs(std::slice::from_ref(&only_or), &known), vec![true]);
        // Without the logic list the two are joined with AND and fail.
        let plain = SubEffect {
            logic: vec![],
            ..only_or
        };
        assert_eq!(runs(std::slice::from_ref(&plain), &known), vec![false]);
    }

    /// The class stealth record: its first sub-effect gates it on players,
    /// one sub-effect hides the wearer and gives 15 stealth levels, and an
    /// on-apply sub-effect that runs only after a vanish does something the
    /// aura's body does not hold. Only the record's own gate stays on the
    /// aura, so the 15 levels apply without a vanish.
    #[test]
    fn a_sub_effect_gate_stays_with_its_own_actions() {
        // An action kind the aura's body does not model (the record's
        // `AbilityActivate`).
        const UNMODELLED: i64 = 9_999;
        let player = Condition {
            key: 1,
            kind: effect::COND_IS_PLAYER,
            ..Condition::default()
        };
        let after_vanish = Condition {
            key: 2,
            kind: effect::COND_HAS_EFFECT,
            actor: Some(effect::ACTOR_CASTER),
            tag: Some(-664_849_330_881_476_448),
            ..Condition::default()
        };
        let mut on_apply = sub(vec![after_vanish], vec![action(UNMODELLED, vec![], vec![])]);
        on_apply.triggers = vec![effect::TRIGGER_ON_APPLY];
        let mut a = bare("abl.test.stealth");
        a.numbers.max_range_metres = Some(0.0);
        a.effect_records = vec![(
            1,
            "abl.test.stealth/1/1".into(),
            EffectRecord {
                buff_type: Some(effect::BUFF_POSITIVE),
                passive: true,
                subs: vec![
                    sub(vec![player], vec![]),
                    sub(
                        vec![],
                        vec![
                            action(known::ACTION_BECOME_STEALTHED, vec![], vec![]),
                            action(
                                known::ACTION_STAT_MODIFIER,
                                vec![(known::PARAM_STAT_ID, 49)],
                                vec![(known::PARAM_AMOUNT, 15.0)],
                            ),
                        ],
                    ),
                    on_apply,
                ],
                ..EffectRecord::default()
            },
        )];
        let u = uses(&a, &Tables::default(), &Keys::default(), caster());
        assert_eq!(u.len(), 1);
        assert!(u[0].aura.stealth);
        assert_eq!(u[0].aura.stats, vec![(Stat::StealthLevel, 15_000)]);
        assert_eq!(
            u[0].aura.runtime,
            vec![Check::Player {
                who: Whom::Wearer,
                negated: false,
            }]
        );
    }

    #[test]
    fn dynamic_conditions_become_sim_checks_on_auras() {
        let mut a = bare("abl.test.range");
        let range = Condition {
            key: 2,
            kind: effect::COND_IN_RANGE,
            min: Some(0.0),
            max: Some(3.0),
            range_type: Some(1),
            ..Condition::default()
        };
        let buff = EffectRecord {
            duration_ms: Some(6_000),
            buff_type: Some(effect::BUFF_NEGATIVE),
            subs: vec![
                sub(vec![range.clone()], vec![]),
                sub(
                    vec![],
                    vec![action(
                        known::ACTION_STAT_MODIFIER,
                        vec![(known::PARAM_STAT_ID, 44)],
                        vec![(known::PARAM_AMOUNT, -0.2)],
                    )],
                ),
            ],
            ..EffectRecord::default()
        };
        a.effect_records = vec![(1, "abl.test.range/1/1".into(), buff)];
        let u = uses(&a, &Tables::default(), &Keys::default(), caster());
        assert_eq!(
            u[0].aura.runtime,
            vec![Check::InRange {
                min_cm: Some(0),
                max_cm: Some(3_000),
                range_type: 1,
                negated: false,
            }]
        );
        assert_eq!(u[0].aura.stats, vec![(Stat::HealingTaken, -200)]);

        // "Trained ability OR in range": the build's answer settles it when
        // the ability is trained, so no runtime check is kept.
        let trained = Condition {
            key: 1,
            kind: effect::COND_HAS_ABILITY,
            ability: Some(77),
            ..Condition::default()
        };
        let mut or_sub = sub(
            vec![trained, range],
            vec![action(
                known::ACTION_STAT_MODIFIER,
                vec![(known::PARAM_STAT_ID, 44)],
                vec![(known::PARAM_AMOUNT, -0.2)],
            )],
        );
        or_sub.logic = vec![
            effect::Logic::Condition(1),
            effect::Logic::Condition(2),
            effect::Logic::Or,
        ];
        let mut b = bare("abl.test.range_or");
        b.effect_records = vec![(
            1,
            "abl.test.range_or/1/1".into(),
            EffectRecord {
                duration_ms: Some(6_000),
                buff_type: Some(effect::BUFF_NEGATIVE),
                subs: vec![sub(vec![], vec![]), or_sub],
                ..EffectRecord::default()
            },
        )];
        let u = uses(&b, &Tables::default(), &Keys::default(), caster());
        assert_eq!(
            u[0].aura.runtime,
            vec![Check::InRange {
                min_cm: Some(0),
                max_cm: Some(3_000),
                range_type: 1,
                negated: false,
            }]
        );
        b.known_abilities = std::sync::Arc::new([77u64].into_iter().collect());
        let u = uses(&b, &Tables::default(), &Keys::default(), caster());
        assert!(u[0].aura.runtime.is_empty());
        assert_eq!(u[0].aura.stats, vec![(Stat::HealingTaken, -200)]);

        // NotHasEffect by tag is left for the sim to check on the wearer.
        let not_tag = Condition {
            key: 1,
            kind: effect::COND_NOT_HAS_EFFECT,
            tag: Some(55),
            ..Condition::default()
        };
        let mut c = bare("abl.test.tag");
        c.effect_records = vec![(
            1,
            "abl.test.tag/1/1".into(),
            EffectRecord {
                duration_ms: Some(6_000),
                buff_type: Some(effect::BUFF_NEGATIVE),
                subs: vec![
                    sub(vec![not_tag], vec![]),
                    sub(
                        vec![],
                        vec![action(
                            known::ACTION_STAT_MODIFIER,
                            vec![(known::PARAM_STAT_ID, 44)],
                            vec![(known::PARAM_AMOUNT, -0.2)],
                        )],
                    ),
                ],
                ..EffectRecord::default()
            },
        )];
        let u = uses(&c, &Tables::default(), &Keys::default(), caster());
        assert_eq!(
            u[0].aura.runtime,
            vec![Check::HasTag {
                who: Whom::Wearer,
                tags: vec![55],
                negated: true,
            }]
        );
    }

    /// A passive (no duration, `SetPassive`): a stat it keeps, a proc on
    /// using one ability that puts a buff on, and a clean-up by tag.
    fn passive_ability(known: &[u64]) -> Ability {
        let mut a = Ability::from_record(
            "abl.test.passive",
            &Fields {
                header_ids: vec![],
                class: 0,
                fields: vec![],
            },
        );
        a.numbers.passive = true;
        let mut proc_sub = sub(vec![], vec![call(2, effect::ACTOR_CASTER)]);
        proc_sub.triggers = vec![40];
        proc_sub.trigger_info = vec![effect::Trigger {
            kind: 40,
            ability: Some(900),
            rate_limit_ms: Some(3_000),
            ..effect::Trigger::default()
        }];
        let mut clean = sub(
            vec![],
            vec![Action {
                kind: 10,
                tags: vec![55],
                ..Action::default()
            }],
        );
        clean.triggers = vec![effect::TRIGGER_ON_PRE_REMOVE];
        let root = EffectRecord {
            passive: true,
            subs: vec![
                sub(vec![], vec![]),
                sub(
                    vec![],
                    vec![action(
                        known::ACTION_STAT_MODIFIER,
                        vec![(known::PARAM_STAT_ID, 79)],
                        vec![(known::PARAM_AMOUNT, 0.03)],
                    )],
                ),
                proc_sub,
                clean,
            ],
            ..EffectRecord::default()
        };
        let buff = lasting(
            effect::BUFF_POSITIVE,
            vec![],
            vec![action(
                known::ACTION_STAT_MODIFIER,
                vec![(known::PARAM_STAT_ID, 115)],
                vec![(known::PARAM_AMOUNT, 0.05)],
            )],
        );
        a.effect_records = vec![
            (1, "abl.test.passive/1/1".into(), root),
            (2, "abl.test.passive/1/2".into(), buff),
        ];
        a.known_abilities = std::sync::Arc::new(known.iter().copied().collect());
        a.ability_ids = std::sync::Arc::new(
            [(900u64, play::rotation::ability("abl.test.trigger"))]
                .into_iter()
                .collect(),
        );
        a
    }

    #[test]
    fn a_passive_keeps_its_stats_and_becomes_reactions() {
        let a = passive_ability(&[]);
        let p = passives(&a, &Tables::default(), &Keys::default(), caster());
        assert_eq!(p.len(), 1);
        let p = &p[0];
        assert!(p.permanent() && p.hidden);
        assert_eq!(p.stats, vec![(Stat::DamageDone, 30)]);
        assert_eq!(p.reactions.len(), 2);
        let used = &p.reactions[0];
        assert_eq!(used.on, On::AbilityUsed);
        assert_eq!(used.every, 3_000);
        assert_eq!(
            used.checks,
            vec![Check::Ability(vec![play::rotation::ability(
                "abl.test.trigger"
            )])]
        );
        assert_eq!(used.to, Whom::Source);
        match &used.deeds[..] {
            [Deed::Apply(buff)] => {
                assert_eq!(
                    buff.stats,
                    vec![(Stat::Defence(sim::resolve::Attack::Melee), 50)]
                )
            }
            other => panic!("{other:?}"),
        }
        let gone = &p.reactions[1];
        assert_eq!(gone.on, On::Removed);
        assert_eq!(gone.deeds, vec![Deed::RemoveTagged(vec![55])]);
    }

    #[test]
    fn talents_change_costs_cooldowns_and_damage_of_named_abilities() {
        let slash = play::rotation::ability("abl.test.slash");
        let ids: BTreeMap<u64, play::AbilityId> = [(7u64, slash)].into_iter().collect();
        let talents = vec![crate::loadout::Talent {
            id: 1,
            name: "tal.test".into(),
            level: 1,
            modifiers: vec![
                (70, -1.0, 7),
                (64, -3.0, 7),
                (79, 0.3, 7),
                (229, -3.0, 7),
                (117, 0.15, 7),
            ],
        }];
        let (aura, unplayed) = talent_aura(&talents, &ids);
        let aura = aura.unwrap();
        let stats: Vec<(sim::aura::MetaStat, i32)> =
            aura.meta.iter().map(|m| (m.stat, m.value)).collect();
        assert_eq!(
            stats,
            vec![
                (sim::aura::MetaStat::CostFlat, -100),
                (sim::aura::MetaStat::Cooldown, -3_000),
                (sim::aura::MetaStat::Damage, 300),
                (sim::aura::MetaStat::ProcRest, -3_000),
                (sim::aura::MetaStat::CritDamage, 150),
            ]
        );
        assert!(unplayed.is_empty());
        // Ability charges are changed on the definition, not by the aura.
        let charged = vec![crate::loadout::Talent {
            id: 2,
            name: "tal.charges".into(),
            level: 1,
            modifiers: vec![(422, 1.0, 7), (423, -10.0, 7)],
        }];
        let changes = talent_charges(&charged, &ids);
        assert_eq!(changes.get(&slash), Some(&(1, -10_000)));
        let (_, unplayed) = talent_aura(&charged, &ids);
        assert!(unplayed.is_empty());
        // Area radius, conditional damage and lifesteal are played too.
        let extra = vec![crate::loadout::Talent {
            id: 3,
            name: "tal.extra".into(),
            level: 1,
            modifiers: vec![
                (104, 0.1, 7),
                (220, 0.25, 7),
                (221, 0.25, 7),
                (250, 0.25, 7),
                (389, 0.15, 7),
                (391, 0.1, 7),
                (392, 1.0, 7),
            ],
        }];
        let (aura, unplayed) = talent_aura(&extra, &ids);
        let aura = aura.unwrap();
        assert_eq!(
            aura.meta
                .iter()
                .map(|m| (m.stat, m.value))
                .collect::<Vec<_>>(),
            vec![
                (sim::aura::MetaStat::AoeRadius, 100),
                (sim::aura::MetaStat::DamageLowHealth, 250),
                (sim::aura::MetaStat::DamageVsBleeding, 250),
                (sim::aura::MetaStat::DamageVsBurning, 250),
                (sim::aura::MetaStat::DamageVsAccuracyReduced, 150),
                (sim::aura::MetaStat::LifestealFixed, 100),
                (sim::aura::MetaStat::LifestealPercent, 1_000),
            ]
        );
        assert!(unplayed.is_empty());
    }

    fn bare(name: &str) -> Ability {
        let mut a = Ability::from_record(
            name,
            &Fields {
                header_ids: vec![],
                class: 0,
                fields: vec![],
            },
        );
        a.numbers.max_range_metres = Some(30.0);
        a.numbers.target_rule = Some(3);
        a
    }

    /// Guard: a passive record on the friend (redirect, less damage and
    /// threat) and one on the guardian, whose discipline line counts only
    /// in the disciplines it names.
    #[test]
    fn guard_holds_on_its_ally_and_marks_its_guardian() {
        let mut a = bare("abl.test.guard");
        let protect = EffectRecord {
            passive: true,
            // The install's Guard ticks every 3 seconds for its range check.
            tick_ms: Some(3_000),
            buff_type: Some(effect::BUFF_POSITIVE),
            subs: vec![
                sub(vec![], vec![]),
                sub(
                    vec![],
                    vec![
                        action(
                            effect::ACTION_REDIRECT_DAMAGE,
                            vec![],
                            vec![(effect::P_AMOUNT_PERCENT, 50.0)],
                        ),
                        action(
                            known::ACTION_STAT_MODIFIER,
                            vec![(known::PARAM_STAT_ID, 81)],
                            vec![(known::PARAM_AMOUNT, -0.25)],
                        ),
                    ],
                ),
            ],
            ..EffectRecord::default()
        };
        let mut mark_gate = sub(vec![], vec![]);
        mark_gate.filters = vec![effect::FILTER_CASTER];
        let mark = EffectRecord {
            passive: true,
            subs: vec![
                mark_gate,
                sub(
                    vec![Condition {
                        kind: effect::COND_IS_DISCIPLINE,
                        disciplines: vec![42],
                        ..Condition::default()
                    }],
                    vec![action(
                        known::ACTION_STAT_MODIFIER,
                        vec![(known::PARAM_STAT_ID, 79)],
                        vec![(known::PARAM_AMOUNT, -0.5)],
                    )],
                ),
            ],
            ..EffectRecord::default()
        };
        a.effect_records = vec![
            (1, "abl.test.guard/1/1".into(), protect),
            (2, "abl.test.guard/1/2".into(), mark),
        ];
        assert_eq!(plan(&a).auras, vec![(0, false), (1, true)]);
        let u = uses(&a, &Tables::default(), &Keys::default(), caster());
        let r = u[0].aura.redirect.unwrap();
        assert_eq!((r.share, r.players, r.range), (500, true, GUARD_RANGE_CM));
        assert!(u[0].aura.permanent());
        assert_eq!(u[0].aura.stats, vec![(Stat::Threat, -250)]);
        // Not in a damage discipline: no -50% damage.
        assert!(u[1].on_self && u[1].aura.stats.is_empty());
        a.known_abilities = std::sync::Arc::new([42u64].into_iter().collect());
        let u = uses(&a, &Tables::default(), &Keys::default(), caster());
        assert_eq!(u[1].aura.stats, vec![(Stat::DamageDone, -500)]);
    }

    /// Rebuke: refreshed when attacked; Saber Reflect: ranged and Force
    /// attacks come back; a stun only lesser ranks suffer; a bolt's speed.
    #[test]
    fn reset_reflect_rank_gates_and_travel_are_read() {
        let mut a = bare("abl.test.rebuke");
        let mut reset = sub(
            vec![],
            vec![action(effect::ACTION_RESET_TIMER, vec![], vec![])],
        );
        reset.triggers = vec![effect::TRIGGER_ON_DAMAGE_TAKEN];
        let mut reflect = sub(
            vec![],
            vec![Action {
                kind: effect::ACTION_REFLECT_DAMAGE,
                floats: vec![(effect::P_AMOUNT_PERCENT, 1.0)],
                flags: vec![
                    effect::P_ABSORB_DAMAGE,
                    effect::P_REFLECT_RANGED,
                    effect::P_REFLECT_FORCE,
                ],
                ..Action::default()
            }],
        );
        reflect.triggers = vec![12];
        reflect.filters = vec![20];
        let buff = EffectRecord {
            duration_ms: Some(6_000),
            buff_type: Some(effect::BUFF_POSITIVE),
            subs: vec![sub(vec![], vec![]), reset, reflect],
            ..EffectRecord::default()
        };
        let stun = EffectRecord {
            duration_ms: Some(4_000),
            buff_type: Some(effect::BUFF_NEGATIVE),
            subs: vec![
                sub(
                    vec![Condition {
                        kind: effect::COND_IF_TOUGHNESS,
                        comparison: Some(5),
                        toughness: Some(3),
                        ..Condition::default()
                    }],
                    vec![],
                ),
                sub(vec![], vec![action(known::ACTION_STUN, vec![], vec![])]),
            ],
            ..EffectRecord::default()
        };
        let bolt = EffectRecord {
            subs: vec![sub(
                vec![],
                vec![action(
                    effect::ACTION_INVOKE_PROJECTILE,
                    vec![],
                    vec![(effect::P_TRAVEL_SPEED, 6.0)],
                )],
            )],
            ..EffectRecord::default()
        };
        a.effect_records = vec![
            (1, "abl.test.rebuke/1/1".into(), buff),
            (2, "abl.test.rebuke/1/2".into(), stun),
            (3, "abl.test.rebuke/1/3".into(), bolt),
        ];
        let u = uses(&a, &Tables::default(), &Keys::default(), caster());
        let rebuke = &u[0].aura;
        assert!(
            rebuke
                .reactions
                .iter()
                .any(|r| r.on == On::DamageTaken && r.deeds == vec![Deed::ResetTimer])
        );
        let f = rebuke.reflect.unwrap();
        assert!(f.absorb && f.ranged && f.force && !f.melee && !f.tech);
        assert_eq!(f.share, 1_000);
        assert_eq!(
            u[1].aura.requires,
            vec![Check::Toughness {
                who: Whom::Wearer,
                cmp: 5,
                value: 3,
                negated: false
            }]
        );
        assert_eq!(
            travel(&a),
            Some(sim::Travel {
                ms: 0,
                cm_per_s: 6_000
            })
        );
    }

    /// A cooldown and a recharge change of the same amount side by side
    /// (Threatening Focus) move the sim's one timer once; a recharge change
    /// alone (Battlefield Command) still moves it.
    #[test]
    fn conditional_deeds_keep_runtime_checks() {
        let mut a = bare("abl.test.deed");
        let leap = play::rotation::ability("abl.test.leap");
        a.ability_ids = std::sync::Arc::new([(900u64, leap)].into_iter().collect());
        let cond = Condition {
            key: 1,
            kind: effect::COND_IS_DUAL_WIELDING,
            ..Condition::default()
        };
        let rec = EffectRecord {
            subs: vec![sub(
                vec![cond],
                vec![action(
                    112,
                    vec![(effect::P_ABILITY_SPEC, 900)],
                    vec![(effect::P_META_AMOUNT, -5.0)],
                )],
            )],
            ..EffectRecord::default()
        };
        a.effect_records = vec![(1, "abl.test.deed/1/1".into(), rec)];
        let d = deeds_on_land(&a, &Tables::default(), &Keys::default(), caster());
        assert_eq!(
            d,
            vec![(
                Whom::Source,
                Deed::When {
                    checks: vec![Check::DualWielding {
                        who: Whom::Wearer,
                        negated: false,
                    }],
                    then: Box::new(Deed::Cooldown(leap, Some(-5_000))),
                },
            )]
        );
    }

    #[test]
    fn a_paired_recharge_change_moves_the_timer_once() {
        let mut a = bare("abl.test.focus");
        let leap = play::rotation::ability("abl.test.leap");
        a.ability_ids = std::sync::Arc::new([(900u64, leap)].into_iter().collect());
        let both = EffectRecord {
            subs: vec![sub(
                vec![],
                vec![
                    action(
                        112,
                        vec![(effect::P_ABILITY_SPEC, 900)],
                        vec![(effect::P_META_AMOUNT, -5.0)],
                    ),
                    action(
                        effect::ACTION_MODIFY_RECHARGE_TIME,
                        vec![(effect::P_ABILITY_SPEC, 900)],
                        vec![(effect::P_META_AMOUNT, -5.0)],
                    ),
                ],
            )],
            ..EffectRecord::default()
        };
        let alone = EffectRecord {
            subs: vec![sub(
                vec![],
                vec![action(
                    effect::ACTION_MODIFY_RECHARGE_TIME,
                    vec![(effect::P_ABILITY_SPEC, 900)],
                    vec![(effect::P_META_AMOUNT, -1.0)],
                )],
            )],
            ..EffectRecord::default()
        };
        a.effect_records = vec![
            (1, "abl.test.focus/1/1".into(), both),
            (2, "abl.test.focus/1/2".into(), alone),
        ];
        let d = deeds_on_land(&a, &Tables::default(), &Keys::default(), caster());
        assert_eq!(
            d,
            vec![
                (Whom::Source, Deed::Cooldown(leap, Some(-5_000))),
                (Whom::Source, Deed::Recharge(leap, -1_000)),
            ]
        );
    }

    /// Lieutenant Ironfist's call for helpers: the ability's first record calls
    /// a second one that lasts a second and runs a script event as it starts.
    /// The event was lost, because the aura keeps only what it does later on.
    #[test]
    fn a_lasting_record_runs_its_script_event_as_it_starts() {
        let mut hook = action(
            effect::ACTION_EXECUTE_HYDRA_HOOK,
            vec![(effect::P_HOOK_OWNER, effect::HOOK_ON_SCRIPT)],
            vec![],
        );
        hook.strings = vec![(effect::P_HOOK_EVENT, "spawn_adds".into())];
        let mut runs = sub(vec![], vec![hook]);
        runs.hydra = Some(77);
        let lasting = EffectRecord {
            duration_ms: Some(1_000),
            hidden: true,
            subs: vec![runs],
            ..EffectRecord::default()
        };
        let calls = EffectRecord {
            subs: vec![sub(vec![], vec![call(2, 1)])],
            ..EffectRecord::default()
        };
        let event = Deed::Hook {
            script: Some(77),
            event: "spawn_adds".into(),
            on_target: false,
        };
        let on_land =
            |a: &Ability| deeds_on_land(a, &Tables::default(), &Keys::default(), caster());
        let mut a = bare("abl.test.spawn_adds");
        a.effect_records = vec![
            (1, "abl.test.spawn_adds/1/1".into(), calls),
            (2, "abl.test.spawn_adds/1/2".into(), lasting.clone()),
        ];
        assert_eq!(on_land(&a), vec![(Whom::Wearer, event.clone())]);
        // The same when nothing calls the lasting record.
        a.effect_records = vec![(1, "abl.test.spawn_adds/1/1".into(), lasting)];
        assert_eq!(on_land(&a), vec![(Whom::Wearer, event)]);
    }

    /// A knockback's throw follows its momentum and pitch: Force Push's 3
    /// at 20 degrees throws about 12 m, a steep throw goes up more than
    /// back, and a flat one barely moves its target.
    #[test]
    fn a_knockback_is_a_ballistic_throw() {
        let (push, push_ms) = ballistic_throw(3.0, 20.0);
        assert!((1_150..=1_250).contains(&push), "{push}");
        assert!((550..=650).contains(&push_ms), "{push_ms}");
        let (orbital, orbital_ms) = ballistic_throw(1.1, 88.0);
        assert!(orbital < 50, "{orbital}");
        assert!(orbital_ms > 500, "{orbital_ms}");
        let (backstab, _) = ballistic_throw(1.0, 1.0);
        assert!(backstab < 20, "{backstab}");
        assert_eq!(ballistic_throw(0.0, 20.0), (0, 0));
    }

    /// Distraction: the root record refuses a target carrying an
    /// uninterruptible effect, and the record it calls interrupts and is
    /// tagged as an interrupt. The plan keeps both tag sets.
    #[test]
    fn an_interrupt_keeps_its_tags_and_the_tags_its_root_refuses() {
        let mut a = bare("abl.test.kick");
        a.numbers.target_rule = Some(1);
        let refuse = Condition {
            kind: effect::COND_HAS_EFFECT,
            negated: true,
            actor: Some(3),
            tag: Some(9),
            ..Condition::default()
        };
        let root = EffectRecord {
            subs: vec![SubEffect::default(), sub(vec![refuse], vec![])],
            ..EffectRecord::default()
        };
        let hit = EffectRecord {
            subs: vec![
                SubEffect::default(),
                sub(vec![], vec![call(2, effect::ACTOR_TARGET)]),
            ],
            ..EffectRecord::default()
        };
        let lock = EffectRecord {
            tags: vec![7],
            subs: vec![
                SubEffect::default(),
                sub(
                    vec![],
                    vec![action(known::ACTION_ABILITY_INTERRUPT, vec![], vec![])],
                ),
            ],
            ..EffectRecord::default()
        };
        a.effect_records = vec![
            (0, "abl.test.kick/1/0".into(), root),
            (1, "abl.test.kick/1/1".into(), hit),
            (2, "abl.test.kick/1/2".into(), lock),
        ];
        let p = plan(&a);
        assert!(p.interrupt_ms.is_some());
        assert_eq!(p.interrupt_tags, vec![7]);
        assert_eq!(p.interrupt_unless, vec![9]);
    }

    /// A tick's damage type is the record's own, else the weapon's.
    #[test]
    fn over_time_damage_takes_its_records_damage_type() {
        let typed = |t| {
            action(
                known::ACTION_DAMAGE,
                vec![(known::PARAM_DAMAGE_TYPE, t)],
                vec![],
            )
        };
        let c = caster();
        for (t, want) in [
            (known::DAMAGE_KINETIC, DamageType::Kinetic),
            (known::DAMAGE_ENERGY, DamageType::Energy),
            (known::DAMAGE_ELEMENTAL, DamageType::Elemental),
            (known::DAMAGE_INTERNAL, DamageType::Internal),
        ] {
            assert_eq!(tick_damage_type(&typed(t), Attack::Tech, c), want);
        }
        let plain = action(known::ACTION_WEAPON_DAMAGE, vec![], vec![]);
        assert_eq!(
            tick_damage_type(&plain, Attack::Melee, c),
            DamageType::Kinetic
        );
        assert_eq!(
            tick_damage_type(&plain, Attack::Force, c),
            DamageType::Internal
        );
    }

    /// An absorb takes only Force and tech attacks when every trigger that
    /// wakes it names one of those spell types, as Saber Ward's does, and
    /// any attack when a trigger names spell type 1, as Force Armor's does.
    /// Its size counts the caster's bonus healing by its coefficient.
    #[test]
    fn an_absorb_reads_its_triggers_and_its_healing_coefficient() {
        let build = |spell_types: &[i64], coefficient: f32| {
            let mut a = bare("abl.test.ward");
            let mut s = sub(
                vec![],
                vec![action(
                    known::ACTION_ABSORB_DAMAGE,
                    vec![(known::PARAM_DAMAGE_TYPE, known::DAMAGE_NONE)],
                    vec![
                        (known::PARAM_MULTIPLIER, 1.0),
                        (effect::P_HEALING_POWER_COEFFICIENT, coefficient),
                    ],
                )],
            );
            s.triggers = spell_types.iter().map(|_| 12).collect();
            s.trigger_info = spell_types
                .iter()
                .map(|t| effect::Trigger {
                    kind: 12,
                    spell_type: Some(*t),
                    ..effect::Trigger::default()
                })
                .collect();
            let mut r = lasting(effect::BUFF_POSITIVE, vec![], vec![]);
            r.subs[1] = s;
            a.effect_records = vec![(1, "abl.test.ward/1/1".into(), r)];
            let mut c = caster();
            c.bonus_damage = 1_000.0;
            uses(&a, &Tables::default(), &Keys::default(), c)[0]
                .aura
                .absorb
                .unwrap()
        };
        let saber_ward = build(&[3, 2], 0.0);
        assert!(saber_ward.force_tech);
        let armor = build(&[1], 2.0);
        assert!(!armor.force_tech);
        assert_eq!(
            armor.amount, 200_000,
            "2 x 1,000 bonus healing, in hundredths"
        );
    }

    /// A channel's state record (Force Barrier): its record 1 is a passive
    /// with no duration. It becomes a channel-bound aura: root, immunity
    /// to all four damage types and the dispel it does at once.
    #[test]
    fn a_channels_state_record_is_bound_to_the_channel() {
        let mut a = bare("abl.test.barrier");
        a.numbers.target_rule = Some(0);
        a.numbers.max_range_metres = Some(0.0);
        a.numbers.channeling_seconds = Some(10.0);
        let immune = |list: Vec<i64>, tags: Vec<i64>| Action {
            kind: effect::ACTION_GRANT_IMMUNITY,
            tags,
            int_lists: vec![(1, list)],
            ..Action::default()
        };
        let mut state = EffectRecord {
            passive: true,
            hidden: false,
            buff_type: Some(effect::BUFF_POSITIVE),
            tick_ms: Some(1_000),
            subs: vec![
                sub(vec![], vec![]),
                sub(
                    vec![],
                    vec![
                        action(effect::ACTION_IMMOBILIZE, vec![], vec![]),
                        immune(vec![1], vec![]),
                        immune(vec![2], vec![]),
                        immune(vec![3], vec![]),
                        immune(vec![4], vec![]),
                        immune(vec![5], vec![77]),
                    ],
                ),
            ],
            ..EffectRecord::default()
        };
        state.charges = Some((1, 4));
        a.effect_records = vec![(1, "abl.test.barrier/1/1".into(), state)];
        assert!(channel_state(&a, &a.effect_records[0].2));
        let u = uses(&a, &Tables::default(), &Keys::default(), caster());
        assert_eq!(u.len(), 1);
        let aura = &u[0].aura;
        assert!(aura.channel_bound && u[0].on_self);
        assert_eq!(aura.duration, 10_000);
        assert!(aura.root);
        assert!(aura.immune.damage);
        assert_eq!(aura.immune_tags, vec![77]);
        assert_eq!(aura.charges, Some((1, 4)));
        // Not channeling: the same record is not picked up.
        a.numbers.channeling_seconds = None;
        assert!(plan(&a).auras.is_empty());
    }

    /// The server grants pushback immunity and Unshakable while a player is
    /// in cover, so the cover aura carries both.
    #[test]
    #[ignore = "reads the game install"]
    fn cover_aura_grants_unshakable_and_pushback_resistance() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        use swtor_world::catalog::PrototypeSource;
        let fields = source
            .fields_by_name("abl.state.take_cover")
            .expect("take_cover record");
        let mut cover = Ability::from_record("abl.state.take_cover", &fields).with_effects(&source);
        cover.known_abilities = std::sync::Arc::new(std::collections::BTreeSet::new());
        let aura = cover_aura(&cover).expect("cover aura");
        assert!(
            aura.stats
                .iter()
                .any(|(s, v)| *s == sim::aura::Stat::PushbackResist && *v == 1_000),
            "stats: {:?}",
            aura.stats
        );
        assert!(
            aura.immune_tags.contains(&1_958_973_194_241_254_685),
            "immune tags: {:?}",
            aura.immune_tags
        );
        assert!(
            aura.tags.contains(&6_782_094_336_916_327_973),
            "tags: {:?}",
            aura.tags
        );
        // The +20% ranged defense comes only with the abilities that the
        // record asks for, which are Hold Position and the basic attack.
        let defence = |aura: &AuraDef| {
            aura.stats
                .iter()
                .find(|(s, _)| *s == Stat::Defence(Attack::Ranged))
                .map(|(_, v)| *v)
        };
        assert_eq!(defence(&aura), None);
        let asked_for = cover
            .effect_records
            .iter()
            .flat_map(|(_, _, r)| r.subs.iter())
            .flat_map(|s| s.checks.iter())
            .filter_map(|c| c.ability)
            .collect();
        cover.known_abilities = std::sync::Arc::new(asked_for);
        assert_eq!(defence(&cover_aura(&cover).expect("cover aura")), Some(200));
    }

    /// Guard's out-of-range record: the ward aura holds its redirect and
    /// names the visible record its tick calls to show it out of range.
    #[test]
    fn guard_names_its_out_of_range_record() {
        let mut a = bare("abl.test.guard");
        let away = |min: f32| Condition {
            kind: effect::COND_IN_RANGE,
            min: Some(min),
            max: Some(75.0),
            range_type: Some(1),
            ..Condition::default()
        };
        // The game marks its duration hidden, as the dump of Guard shows.
        let out = EffectRecord {
            duration_ms: Some(3_000),
            hidden: true,
            buff_type: Some(effect::BUFF_POSITIVE),
            icon: Some("guard_desat".into()),
            subs: vec![sub(vec![away(1.61)], vec![])],
            ..EffectRecord::default()
        };
        let near = EffectRecord {
            duration_ms: Some(3_000),
            hidden: true,
            icon: Some("guard".into()),
            subs: vec![
                sub(vec![away(0.0)], vec![]),
                sub(
                    vec![],
                    vec![action(known::ACTION_PLAY_APPEARANCE, vec![], vec![])],
                ),
            ],
            ..EffectRecord::default()
        };
        let mut call_tick = sub(
            vec![],
            vec![call(5, effect::ACTOR_TARGET), call(6, effect::ACTOR_TARGET)],
        );
        call_tick.triggers = vec![effect::TRIGGER_ON_TICK, effect::TRIGGER_ON_APPLY];
        let protect = EffectRecord {
            passive: true,
            buff_type: Some(effect::BUFF_POSITIVE),
            tick_ms: Some(3_000),
            subs: vec![
                sub(vec![], vec![]),
                sub(
                    vec![],
                    vec![action(
                        effect::ACTION_REDIRECT_DAMAGE,
                        vec![],
                        vec![(effect::P_AMOUNT_PERCENT, 0.5)],
                    )],
                ),
                call_tick,
            ],
            ..EffectRecord::default()
        };
        a.effect_records = vec![
            (1, "abl.test.guard/1/1".into(), protect),
            (5, "abl.test.guard/1/5".into(), out),
            (6, "abl.test.guard/1/6".into(), near),
        ];
        let u = uses(&a, &Tables::default(), &Keys::default(), caster());
        assert_eq!(u.len(), 1);
        assert!(u[0].aura.redirect.is_some());
        assert_eq!(
            u[0].aura.out_of_range,
            Some(play::rotation::ability("abl.test.guard/1/5"))
        );
        assert_eq!(
            u[0].aura.looks,
            vec![sim::aura::AuraLook {
                id: play::rotation::ability("abl.test.guard/1/6"),
                min_cm: Some(0),
                max_cm: Some(75_000),
            }]
        );
    }

    /// Force Barrier: Enduring Bastion charges build on ticks 2, 4 and 6, and
    /// the charge count when the barrier comes off picks one level aura.
    #[test]
    fn enduring_bastion_ticks_build_charges_and_grant_a_level_aura() {
        let mut a = bare("abl.test.barrier");
        a.numbers.target_rule = Some(0);
        a.numbers.max_range_metres = Some(0.0);
        a.numbers.channeling_seconds = Some(8.0);
        let tag = 42i64;
        let mut bonus = action(
            effect::ACTION_MODIFY_CHARGES,
            vec![],
            vec![(effect::P_AMOUNT_MAX, 1.0)],
        );
        bonus.tags = vec![tag];
        let mut charge_sub = sub(vec![], vec![bonus]);
        charge_sub.triggers = vec![effect::TRIGGER_ON_TICK; 3];
        charge_sub.trigger_info = [2i64, 4, 6]
            .into_iter()
            .map(|n| effect::Trigger {
                kind: effect::TRIGGER_ON_TICK,
                tick_number: Some(n),
                ..effect::Trigger::default()
            })
            .collect();
        let charges = |n: i64| Condition {
            kind: effect::COND_IF_CHARGES,
            count: Some(n),
            ..Condition::default()
        };
        let on_remove = |n: i64, calls: Vec<Action>| {
            let mut s = sub(vec![charges(n)], calls);
            s.triggers = vec![effect::TRIGGER_ON_PRE_REMOVE];
            s
        };
        let mut state = EffectRecord {
            passive: true,
            buff_type: Some(effect::BUFF_POSITIVE),
            tick_ms: Some(1_000),
            tags: vec![tag],
            charges: Some((1, 4)),
            subs: vec![
                sub(vec![], vec![]),
                sub(
                    vec![],
                    vec![action(
                        known::ACTION_STAT_MODIFIER,
                        vec![(known::PARAM_STAT_ID, 234)],
                        vec![(known::PARAM_AMOUNT, 2.0)],
                    )],
                ),
                charge_sub,
                on_remove(1, vec![call(2, effect::ACTOR_TARGET)]),
                on_remove(2, vec![call(3, effect::ACTOR_TARGET)]),
            ],
            ..EffectRecord::default()
        };
        state.duration_ms = None;
        let level = || EffectRecord {
            duration_ms: Some(5_000),
            buff_type: Some(effect::BUFF_POSITIVE),
            ..EffectRecord::default()
        };
        a.effect_records = vec![
            (1, "abl.test.barrier/1/1".into(), state),
            (2, "abl.test.barrier/1/2".into(), level()),
            (3, "abl.test.barrier/1/3".into(), level()),
        ];
        let u = uses(&a, &Tables::default(), &Keys::default(), caster());
        let aura = &u[0].aura;
        assert_eq!(aura.charges, Some((1, 4)));
        let tick_checks: Vec<Vec<Check>> = aura
            .reactions
            .iter()
            .filter(|r| r.on == On::Tick)
            .map(|r| r.checks.clone())
            .collect();
        assert_eq!(
            tick_checks,
            vec![
                vec![Check::TickNumber(2)],
                vec![Check::TickNumber(4)],
                vec![Check::TickNumber(6)],
            ]
        );
        let removed: Vec<Vec<Check>> = aura
            .reactions
            .iter()
            .filter(|r| r.on == On::Removed)
            .map(|r| r.checks.clone())
            .collect();
        assert_eq!(
            removed,
            vec![vec![Check::Charges(1)], vec![Check::Charges(2)]]
        );
        let applied: Vec<play::AbilityId> = aura
            .reactions
            .iter()
            .filter(|r| r.on == On::Removed)
            .flat_map(|r| r.deeds.iter())
            .filter_map(|d| match d {
                Deed::Apply(b) => Some(b.id),
                _ => None,
            })
            .collect();
        assert_eq!(
            applied,
            vec![
                play::rotation::ability("abl.test.barrier/1/2"),
                play::rotation::ability("abl.test.barrier/1/3"),
            ]
        );
    }

    #[test]
    fn enemy_and_friend_conditions_defer_to_runtime_checks() {
        let enemy = effect::Condition {
            kind: effect::COND_IS_ENEMY,
            ..Default::default()
        };
        let not_enemy = effect::Condition {
            kind: effect::COND_IS_ENEMY,
            negated: true,
            ..Default::default()
        };
        let friend = effect::Condition {
            kind: effect::COND_IS_FRIEND,
            ..Default::default()
        };
        let not_friend = effect::Condition {
            kind: effect::COND_IS_FRIEND,
            negated: true,
            ..Default::default()
        };
        assert_eq!(runtime_check(&enemy), Some(Check::Enemy(true)));
        assert_eq!(runtime_check(&not_enemy), Some(Check::Enemy(false)));
        assert_eq!(runtime_check(&friend), Some(Check::Enemy(false)));
        assert_eq!(runtime_check(&not_friend), Some(Check::Enemy(true)));
    }

    #[test]
    fn sprint_aura_evaluates_if_else_talent_branches() {
        let mut a = bare("abl.player.sprint");
        let talent_id: u64 = 99_001;
        let rec = EffectRecord {
            subs: vec![
                // If HasAbility(talent_id) -> 165% speed
                SubEffect {
                    conditions: vec![effect::COND_HAS_ABILITY],
                    checks: vec![effect::Condition {
                        kind: effect::COND_HAS_ABILITY,
                        ability: Some(talent_id),
                        ..Default::default()
                    }],
                    actions: vec![action(
                        known::ACTION_MOVEMENT_SPEED,
                        vec![],
                        vec![(known::PARAM_AMOUNT, 1.65)],
                    )],
                    ..Default::default()
                },
                // Else -> 135% base Sprint speed
                SubEffect {
                    conditions: vec![effect::COND_ELSE],
                    checks: vec![effect::Condition {
                        kind: effect::COND_ELSE,
                        ..Default::default()
                    }],
                    actions: vec![action(
                        known::ACTION_MOVEMENT_SPEED,
                        vec![],
                        vec![(known::PARAM_AMOUNT, 1.35)],
                    )],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        a.effect_records = vec![(3, "abl.player.sprint/30/3".into(), rec)];

        let base = sprint_aura(&a).expect("base sprint aura");
        assert_eq!(base.speed, Some(135));
        assert!(base.out_of_combat_only);
        assert!(base.ignore_alacrity);

        std::sync::Arc::make_mut(&mut a.known_abilities).insert(talent_id);
        let upgraded = sprint_aura(&a).expect("upgraded sprint aura");
        assert_eq!(upgraded.speed, Some(165));
        assert!(upgraded.out_of_combat_only);
    }
}
