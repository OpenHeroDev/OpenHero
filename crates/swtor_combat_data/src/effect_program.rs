//! An ability's effects as the server runs them, reduced to what decides
//! which appearance scripts play.
//!
//! An ability lists its effects by id. Each effect is a list of
//! sub-effects. A sub-effect has the triggers it runs on, its conditions and
//! its actions. When an effect runs, its sub-effects run in order:
//!
//! - The sub-effect's conditions are checked. The sub-effect's logic list
//!   combines them, in postfix order, with AND and OR. A sub-effect with no
//!   logic list needs every condition to pass.
//! - If the conditions fail and the sub-effect has no actions, the effect
//!   stops there. These action-less sub-effects are the effect's guard, for
//!   example "only when another effect calls this one, and the target is
//!   alive".
//! - If the conditions pass, the actions run. A play-appearance action plays
//!   its script. A call-effect action runs another effect of the same
//!   ability, by its position in the ability's effect list, when the hit's
//!   result is one of the results it lists.
//! - An `Else` condition passes only when no sub-effect since the last one
//!   without `Else` passed. A chain of `Else` sub-effects is an if and
//!   else-if chain.
//!
//! Which effects run first is not in the records. OpenHero runs every
//! effect when the ability fires, and the ones meant to run only when
//! another effect calls them stop at their own `IfCalledByEffect` guard.
//!
//! The rules and the inferred parts are in `docs/FX-SCRIPT-RUNNER-PLAN.md`.

use fmt_swtor::gom::fields::{Field, Value};

use swtor_world::catalog::PrototypeSource;

const SUB_EFFECTS: u64 = 0x4000_0004_e251_d1b2;
const ACTIONS: u64 = 0x4000_0004_e251_d1bb;
const ACTION_KIND: u64 = 0x4000_0004_e251_d1cc;
const TRIGGERS: u64 = 0x4000_0004_e251_d1c3;
const TRIGGER_NAME: u64 = 0x4000_0004_e251_d1ce;
const CONDITIONS: u64 = 0x4000_0040_f104_0f75;
const CONDITION_KIND: u64 = 0x4000_0004_e251_d1cd;
const LOGIC: u64 = 0x4000_004c_8cbf_ea50;
const LOGIC_OPERATOR: u64 = 0x4000_0040_e71e_2f92;
const LOGIC_OPERAND: u64 = 0x4000_0040_e71f_8f23;
const BOOLS: u64 = 0x4000_0004_e251_d1d3;
const STRINGS: u64 = 0x4000_0004_e251_d1d4;
const INTS: u64 = 0x4000_0004_e251_d1d5;
const FLOATS: u64 = 0x4000_0004_e251_d1d6;
const LISTS: u64 = 0x4000_0007_8c98_9d91;
/// A condition's tag set: the effects it looks for.
const CONDITION_TAGS: u64 = 0x4000_0004_e251_d1d7;
/// An effect's own tag set.
const EFFECT_TAGS: u64 = 0x4000_0004_e7d5_47be;

/// `effAction` numbers.
const ACTION_PLAY_APPEARANCE: i64 = 3;
const ACTION_CALL_EFFECT: i64 = 5;
const ACTION_WEAPON_DAMAGE: i64 = 8;
const ACTION_SPELL_DAMAGE: i64 = 91;
/// `effParam_FlurryBlowsMin` and `effParam_FlurryBlowsMax`: how many blows
/// a damage action lands as a flurry.
const PARAM_FLURRY_BLOWS_MIN: i64 = 155;
const PARAM_FLURRY_BLOWS_MAX: i64 = 156;
/// `effParam` numbers.
const PARAM_SCRIPT: i64 = 8;
const PARAM_ACTOR: i64 = 9;
const PARAM_EFFECT_NUMBER: i64 = 15;
const PARAM_ABILITY_SPEC: i64 = 52;
const PARAM_COMPARISON: i64 = 53;
const PARAM_LABEL: i64 = 54;
const PARAM_MAX: i64 = 66;
const PARAM_SLOT: i64 = 75;
const PARAM_TYPE: i64 = 76;
const PARAM_MIN: i64 = 67;
const PARAM_PERCENT_CHANCE: i64 = 90;
const PARAM_RESULTS: i64 = 141;
const PARAM_NEGATED: i64 = 146;
const PARAM_RESOURCE_AMOUNT: i64 = 255;
/// `effLogicOperand` numbers.
const LOGIC_AND: i64 = 2;
const LOGIC_OR: i64 = 3;

/// `effCondition` numbers.
pub mod kind {
    pub const IF_CALLED_BY_EFFECT: i64 = 2;
    pub const IS_ALIVE: i64 = 3;
    pub const IS_ENEMY: i64 = 4;
    pub const IF_TOUGHNESS: i64 = 5;
    pub const HAS_EFFECT: i64 = 6;
    pub const NOT_HAS_EFFECT: i64 = 7;
    pub const IS_PARTY_MEMBER: i64 = 8;
    pub const IS_NOT_PLAYER: i64 = 9;
    pub const IS_NOT_IN_COMBAT: i64 = 10;
    pub const IS_PLAYER: i64 = 11;
    pub const IN_RANGE: i64 = 12;
    pub const IS_DUAL_WIELDING: i64 = 13;
    pub const IF_WEAPON_TYPE: i64 = 15;
    pub const HAS_MELEE_WEAPON: i64 = 19;
    pub const HAS_RANGED_WEAPON: i64 = 30;
    pub const IF_NOT_WEAPON_TYPE: i64 = 44;
    pub const IS_NOT_IN_COVER: i64 = 14;
    pub const IS_IN_COVER: i64 = 17;
    pub const ELSE: i64 = 18;
    pub const IS_IN_COMBAT: i64 = 21;
    pub const RANDOM_CHANCE: i64 = 22;
    pub const IS_FRIEND: i64 = 23;
    pub const IS_NOT_DUAL_WIELDING: i64 = 24;
    pub const IS_NOT_STEALTHED: i64 = 32;
    pub const IS_STEALTHED: i64 = 33;
    pub const IS_DEAD: i64 = 34;
    pub const IS_COMPANION: i64 = 35;
    pub const HAS_ABILITY: i64 = 48;
    pub const IS_OBJECT: i64 = 49;
    pub const IS_TARGET_CASTER: i64 = 74;
    pub const HAS_SPECIFIED_RESOURCE_AMOUNT: i64 = 78;
    pub const IMMUNE_BY_RESOLVE: i64 = 79;
}

/// `effTrigger` numbers.
pub mod trigger {
    pub const ON_TICK: i64 = 2;
    pub const ON_TRAVEL_COMPLETE: i64 = 3;
    pub const ON_PRE_REMOVE: i64 = 5;
    pub const ON_APPLY: i64 = 7;
    pub const ON_CHANNELING_ENDED: i64 = 9;
    pub const ON_REMOVE: i64 = 29;
    pub const ON_REFRESH: i64 = 30;
}

/// One condition of a sub-effect.
#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    /// Its key in the sub-effect's condition map, which the logic list
    /// refers to.
    pub key: u64,
    /// The `effCondition` number.
    pub kind: i64,
    /// The condition's result is inverted.
    pub negated: bool,
    /// Whom it checks (`cbtActor`: 2 the caster, 3 the target, 4 the
    /// primary target). Absent on the conditions that check no one.
    pub actor: Option<i64>,
    /// The designer's label, which may be empty.
    pub label: String,
    pub ints: Vec<(i64, i64)>,
    pub floats: Vec<(i64, f32)>,
    /// The tags of the effects a has-effect condition looks for.
    pub tags: Vec<i64>,
}

impl Condition {
    pub fn int(&self, key: i64) -> Option<i64> {
        self.ints.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    pub fn float(&self, key: i64) -> Option<f32> {
        self.floats.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }
}

/// One entry of a sub-effect's logic list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Logic {
    /// Pushes the condition with this key.
    Condition(u64),
    And,
    Or,
}

/// An action that matters to the appearance scripts.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Plays an appearance script.
    Play(String),
    /// Runs another effect of the ability, by its position in the ability's
    /// effect list, when the hit's result is one of `results` (`effResult`
    /// numbers). An empty list needs no result.
    Call { effect: usize, results: Vec<i64> },
    /// Deals weapon damage (`WeaponDamage`, 8) or spell damage
    /// (`SpellDamage`, 91). `blows` is how many flurry blows it lands
    /// (`effParam_FlurryBlowsMax`, int 156; 1 when unset).
    Damage { blows: u32 },
    /// Any other action.
    Other(i64),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SubEffect {
    /// The `effTrigger` numbers it runs on. Empty means it runs when its
    /// effect is applied.
    pub triggers: Vec<i64>,
    pub conditions: Vec<Condition>,
    pub logic: Vec<Logic>,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Effect {
    pub name: String,
    /// The effect's tags, which has-effect conditions look for.
    pub tags: Vec<i64>,
    pub subs: Vec<SubEffect>,
}

/// An ability's effects, in the order of its effect list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EffectProgram {
    pub effects: Vec<Effect>,
}

/// When a script a sub-effect plays starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    /// When the effect is applied, or on each of its ticks. In OpenHero both
    /// arrive as the ability's hits.
    Hit,
    /// When the effect is removed: the end of a channel or of a debuff.
    Remove,
}

impl Phase {
    /// The phase of a sub-effect with these triggers, or `None` for a
    /// sub-effect that only reacts to something else (damage taken, a kill,
    /// a timer and the rest), which OpenHero's fights do not raise.
    pub fn of(triggers: &[i64]) -> Option<Phase> {
        use trigger::*;
        if triggers.is_empty() {
            return Some(Phase::Hit);
        }
        if triggers
            .iter()
            .any(|t| matches!(*t, ON_APPLY | ON_TICK | ON_REFRESH | ON_TRAVEL_COMPLETE))
        {
            return Some(Phase::Hit);
        }
        if triggers
            .iter()
            .any(|t| matches!(*t, ON_PRE_REMOVE | ON_REMOVE | ON_CHANNELING_ENDED))
        {
            return Some(Phase::Remove);
        }
        None
    }
}

/// Where a script is played: its effect, sub-effect and action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Site {
    pub effect: usize,
    pub sub: usize,
    pub action: usize,
}

/// A script a run of the program plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub script: String,
    pub site: Site,
    pub phase: Phase,
    /// The results the hit needs, from the call that ran the effect. Empty
    /// means any result.
    pub results: Vec<i64>,
}

/// What the conditions can see. Unknown state takes the value a plain fight
/// has: no talents, no special effects, enough resource, not immune.
#[derive(Debug, Clone)]
pub struct State {
    pub target_exists: bool,
    pub target_is_caster: bool,
    pub target_alive: bool,
    pub target_is_enemy: bool,
    pub caster_is_player: bool,
    pub target_is_player: bool,
    pub caster_alive: bool,
    pub caster_in_combat: bool,
    pub caster_in_cover: bool,
    pub caster_stealthed: bool,
    pub caster_dual_wielding: bool,
    /// The weapon type (`cbtType`) in each of the caster's weapon slots
    /// (`cbtSlot`: 2 primary ranged, 3 secondary melee, 4 secondary ranged,
    /// 5 primary melee).
    pub caster_weapons: Vec<(i64, i64)>,
    /// The distance from the caster to the target, in metres.
    pub distance: Option<f32>,
    /// A number from 0 to 1 for random chances.
    pub random: f32,
    /// Record ids of abilities and talents known by the caster (`HasAbility`).
    pub caster_abilities: Vec<u64>,
    /// Whether the target currently has a full white Resolve bar
    /// (`ImmuneByResolve`).
    pub target_immune_by_resolve: bool,
    /// The caster's current resource amount (`HasSpecifiedResourceAmount`).
    /// `None` means unknown resource state (passes by default).
    pub caster_resource: Option<f32>,
    /// Whether the target is in the caster's party (`IsPartyMember`).
    pub target_is_party_member: bool,
}

impl Default for State {
    fn default() -> State {
        State {
            target_exists: true,
            target_is_caster: false,
            target_alive: true,
            target_is_enemy: true,
            caster_is_player: true,
            target_is_player: false,
            caster_alive: true,
            caster_in_combat: true,
            caster_in_cover: false,
            caster_stealthed: false,
            caster_dual_wielding: false,
            caster_weapons: Vec::new(),
            distance: None,
            random: 0.5,
            caster_abilities: Vec::new(),
            target_immune_by_resolve: false,
            caster_resource: None,
            target_is_party_member: false,
        }
    }
}

fn enum_key(v: &Value) -> Option<i64> {
    match v {
        Value::Int(x) | Value::Enum(x) => Some(*x),
        _ => None,
    }
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn params(fields: &[Field], id: u64) -> Vec<(i64, &Value)> {
    match get(fields, id) {
        Some(Value::Map(m)) => m
            .iter()
            .filter_map(|(k, v)| enum_key(k).map(|k| (k, v)))
            .collect(),
        _ => Vec::new(),
    }
}

fn param(fields: &[Field], id: u64, key: i64) -> Option<&Value> {
    params(fields, id)
        .into_iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}

fn read_condition(key: u64, c: &[Field]) -> Condition {
    Condition {
        key,
        kind: get(c, CONDITION_KIND).and_then(enum_key).unwrap_or(1),
        negated: matches!(param(c, BOOLS, PARAM_NEGATED), Some(Value::Bool(true))),
        actor: param(c, INTS, PARAM_ACTOR).and_then(enum_key),
        label: match param(c, STRINGS, PARAM_LABEL) {
            Some(Value::Str(s)) => s.trim().to_string(),
            _ => String::new(),
        },
        ints: params(c, INTS)
            .into_iter()
            .filter_map(|(k, v)| enum_key(v).map(|v| (k, v)))
            .collect(),
        floats: params(c, FLOATS)
            .into_iter()
            .filter_map(|(k, v)| match v {
                Value::Float(x) => Some((k, *x)),
                _ => None,
            })
            .collect(),
        tags: tag_set(c, CONDITION_TAGS),
    }
}

fn tag_set(fields: &[Field], id: u64) -> Vec<i64> {
    match get(fields, id) {
        Some(Value::Map(m)) => m
            .iter()
            .filter(|(_, v)| *v == Value::Bool(true))
            .filter_map(|(k, _)| enum_key(k))
            .collect(),
        _ => Vec::new(),
    }
}

fn read_action(a: &[Field]) -> Action {
    let kind = get(a, ACTION_KIND).and_then(enum_key).unwrap_or(1);
    match kind {
        ACTION_PLAY_APPEARANCE => match param(a, STRINGS, PARAM_SCRIPT) {
            Some(Value::Str(s)) if s.starts_with("epp.") => Action::Play(s.clone()),
            _ => Action::Other(kind),
        },
        ACTION_CALL_EFFECT => match param(a, INTS, PARAM_EFFECT_NUMBER).and_then(enum_key) {
            Some(n) if n >= 0 => Action::Call {
                effect: n as usize,
                results: match param(a, LISTS, PARAM_RESULTS) {
                    Some(Value::List(l)) => l.iter().filter_map(enum_key).collect(),
                    _ => Vec::new(),
                },
            },
            _ => Action::Other(kind),
        },
        ACTION_WEAPON_DAMAGE | ACTION_SPELL_DAMAGE => {
            let int = |key| param(a, INTS, key).and_then(enum_key);
            let min = int(PARAM_FLURRY_BLOWS_MIN).unwrap_or(1);
            let max = int(PARAM_FLURRY_BLOWS_MAX).unwrap_or(1);
            // The emulator reads the pair the same way: a pair out of
            // order or out of range counts as one blow.
            let blows = if (1..=255).contains(&min) && (min..=255).contains(&max) {
                max
            } else {
                1
            };
            Action::Damage {
                blows: blows as u32,
            }
        }
        _ => Action::Other(kind),
    }
}

fn read_sub_effect(s: &[Field]) -> SubEffect {
    let triggers = match get(s, TRIGGERS) {
        Some(Value::List(l)) => l
            .iter()
            .filter_map(|t| match t {
                Value::Object(o) => get(o, TRIGGER_NAME).and_then(enum_key),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let conditions = match get(s, CONDITIONS) {
        Some(Value::Map(m)) => m
            .iter()
            .filter_map(|(k, v)| match (k, v) {
                (Value::Ref(key), Value::Object(c)) => Some(read_condition(*key, c)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let logic = match get(s, LOGIC) {
        Some(Value::List(l)) => l
            .iter()
            .filter_map(|e| {
                let Value::Object(e) = e else { return None };
                match get(e, LOGIC_OPERATOR).and_then(enum_key) {
                    Some(LOGIC_AND) => Some(Logic::And),
                    Some(LOGIC_OR) => Some(Logic::Or),
                    _ => match get(e, LOGIC_OPERAND) {
                        Some(Value::Ref(r)) => Some(Logic::Condition(*r)),
                        _ => None,
                    },
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    let actions = match get(s, ACTIONS) {
        Some(Value::List(l)) => l
            .iter()
            .filter_map(|a| match a {
                Value::Object(a) => Some(read_action(a)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    SubEffect {
        triggers,
        conditions,
        logic,
        actions,
    }
}

impl Effect {
    pub fn from_fields(name: &str, fields: &[Field]) -> Effect {
        let subs = match get(fields, SUB_EFFECTS) {
            Some(Value::List(l)) => l
                .iter()
                .map(|s| match s {
                    Value::Object(s) => read_sub_effect(s),
                    _ => SubEffect::default(),
                })
                .collect(),
            _ => Vec::new(),
        };
        Effect {
            name: name.to_string(),
            tags: tag_set(fields, EFFECT_TAGS),
            subs,
        }
    }
}

/// The deepest chain of effect calls followed. The records seen so far go
/// three deep.
const CALL_DEPTH: usize = 8;

impl EffectProgram {
    /// The program of the effects with these ids, in this order. An effect
    /// that cannot be read stays in the list, empty, so the positions the
    /// calls name still line up.
    pub fn from_ids(effect_ids: &[u64], source: &dyn PrototypeSource) -> EffectProgram {
        let effects = effect_ids
            .iter()
            .map(|id| match source.fields_by_id(*id) {
                Ok(f) => Effect::from_fields(&format!("{id:#x}"), &f.fields),
                Err(_) => Effect::default(),
            })
            .collect();
        EffectProgram { effects }
    }

    /// Every script some run of the program could play, whatever the
    /// conditions say. Sub-effects that only react to other events are left
    /// out.
    pub fn every_play(&self) -> Vec<Play> {
        let mut out = Vec::new();
        let mut applied = Vec::new();
        for start in self.roots() {
            let mut check = |_: &SubEffect, _: bool, _: bool, _: &[i64]| true;
            self.walk(
                start,
                None,
                Vec::new(),
                &mut check,
                &mut out,
                &mut applied,
                &mut Vec::new(),
            );
        }
        dedup(out)
    }

    /// The scripts the program plays for this state.
    pub fn plays(&self, state: &State) -> Vec<Play> {
        let mut out = Vec::new();
        // The tags of the effects applied so far in this run.
        let mut applied = Vec::new();
        for start in self.roots() {
            let mut check = |sub: &SubEffect, called: bool, else_ok: bool, applied: &[i64]| {
                passes(sub, state, called, else_ok, applied)
            };
            self.walk(
                start,
                None,
                Vec::new(),
                &mut check,
                &mut out,
                &mut applied,
                &mut Vec::new(),
            );
        }
        dedup(out)
    }

    /// The effects that run when the ability fires: all of them. An effect
    /// meant to run only when another effect calls it stops at its own
    /// `IfCalledByEffect` guard. Effects can call each other in a loop, so
    /// "the effects no other effect calls" would leave real ones out.
    pub fn roots(&self) -> std::ops::Range<usize> {
        0..self.effects.len()
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        e: usize,
        caller_phase: Option<Phase>,
        results: Vec<i64>,
        check: &mut dyn FnMut(&SubEffect, bool, bool, &[i64]) -> bool,
        out: &mut Vec<Play>,
        applied: &mut Vec<i64>,
        path: &mut Vec<usize>,
    ) {
        let Some(effect) = self.effects.get(e) else {
            return;
        };
        if path.len() > CALL_DEPTH || path.contains(&e) {
            return;
        }
        path.push(e);
        let mut guarded_out = false;
        let called = caller_phase.is_some();
        // Whether a sub-effect passed since the last one without `Else`.
        let mut chain_passed = false;
        for (si, sub) in effect.subs.iter().enumerate() {
            let has_else = sub.conditions.iter().any(|c| c.kind == kind::ELSE);
            let else_ok = !chain_passed;
            let ok = check(sub, called, else_ok, applied);
            if has_else {
                chain_passed |= ok;
            } else {
                chain_passed = ok;
            }
            if !ok {
                if sub.actions.is_empty() {
                    guarded_out = true;
                    break;
                }
                continue;
            }
            let Some(own) = Phase::of(&sub.triggers) else {
                continue;
            };
            // A called effect's sub-effect that runs on apply runs when its
            // caller's sub-effect does.
            let phase = match (own, caller_phase) {
                (Phase::Hit, Some(p)) if sub.triggers.is_empty() => p,
                _ => own,
            };
            for (ai, action) in sub.actions.iter().enumerate() {
                match action {
                    Action::Play(script) => out.push(Play {
                        script: script.clone(),
                        site: Site {
                            effect: e,
                            sub: si,
                            action: ai,
                        },
                        phase,
                        results: results.clone(),
                    }),
                    Action::Call {
                        effect: callee,
                        results: need,
                    } => {
                        let need = if need.is_empty() {
                            results.clone()
                        } else {
                            need.clone()
                        };
                        self.walk(*callee, Some(phase), need, check, out, applied, path);
                    }
                    Action::Damage { .. } | Action::Other(_) => {}
                }
            }
        }
        // An effect that got past its guard is on its target from now on.
        if !guarded_out {
            applied.extend(effect.tags.iter().copied());
        }
        path.pop();
    }
}

impl EffectProgram {
    /// How many flurry blows the damage at a script's site lands: the
    /// largest blow count among the damage actions of its sub-effect, or 0
    /// when the sub-effect deals no damage.
    pub fn blows_at(&self, site: Site) -> u32 {
        self.effects
            .get(site.effect)
            .and_then(|e| e.subs.get(site.sub))
            .map_or(0, |sub| {
                sub.actions
                    .iter()
                    .filter_map(|a| match a {
                        Action::Damage { blows } => Some(*blows),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0)
            })
    }
}

/// How many blows one hit of an ability lands as a flurry, from the script
/// sites the hit opens: each one's place in the program and its script.
/// The count follows the emulator's reading of an attack:
///
/// - The main swing lands the blows its damage row names
///   (`effParam_FlurryBlowsMax`), the most of any open site.
/// - A single-weapon basic attack (Strike) opens with a one-blow damaging
///   reaction. That is a script whose name ends in `_reaction`, in the
///   sub-effect just before a two-blow swing of the same effect. It adds
///   one blow, three in all.
///
/// Separate damage sites of one hit (a damage-over-time tick, a channel
/// tick, an off-hand strike) are separate hits, not blows of one swing.
/// Fewer than two blows is no flurry, and the count stops at 10, the
/// largest value of the `ChainCounter` input.
pub fn flurry_blows(program: &EffectProgram, sites: &[(Site, &str)]) -> u32 {
    let Some(&(main, main_blows)) = sites
        .iter()
        .map(|(s, _)| (*s, program.blows_at(*s)))
        .collect::<Vec<_>>()
        .iter()
        .max_by_key(|(s, n)| (*n, std::cmp::Reverse(s.sub)))
    else {
        return 1;
    };
    let opening = main_blows == 2
        && main.sub > 0
        && sites.iter().any(|(s, script)| {
            s.effect == main.effect
                && s.sub + 1 == main.sub
                && script.to_ascii_lowercase().ends_with("_reaction")
                && program.blows_at(*s) == 1
        });
    let total = main_blows + u32::from(opening);
    if total >= 2 { total.min(10) } else { 1 }
}

/// How one hit of an ability's damage is split into flurry blows, read from
/// one effect record (see [`flurry_damage`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlurryDamage {
    /// The one-blow damaging reaction that opens the flurry (Strike's
    /// first blow), when there is one.
    pub opening: Option<fmt_swtor::gom::known::Damage>,
    /// The main swing's damage, shared among its blows.
    pub main: fmt_swtor::gom::known::Damage,
    /// The most blows the main swing lands. Each blow's share of the damage
    /// is worked out for this many.
    pub blows: u32,
    /// The fewest blows the main swing lands (`effParam_FlurryBlowsMin`). It
    /// equals `blows` for a swing whose number of blows never changes.
    pub fewest_blows: u32,
}

/// The flurry an effect record's damage lands as, the way the emulator
/// reads it:
///
/// - The main swing is the first sub-effect whose only damage action is a
///   weapon strike (`WeaponDamage`, 8) of two or more blows
///   (`effParam_FlurryBlowsMax`). Each blow deals an equal share of it.
/// - A single-weapon basic attack opens with a one-blow weapon strike in
///   the sub-effect just before. That sub-effect has no conditions, plays a
///   script whose name ends in `_reaction`, and its main swing lands
///   exactly two blows. Neither strike deals standard health.
///
/// `None` when no sub-effect lands more than one blow.
pub fn flurry_damage(fields: &[Field]) -> Option<FlurryDamage> {
    use fmt_swtor::gom::known;
    let Some(Value::List(subs)) = get(fields, SUB_EFFECTS) else {
        return None;
    };
    let subs: Vec<&[Field]> = subs
        .iter()
        .filter_map(|s| match s {
            Value::Object(o) => Some(o.as_slice()),
            _ => None,
        })
        .collect();
    let int = |a: &known::Action, key: i64| a.ints.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    // The fewest and the most blows a damage action lands.
    let blows_of = |a: &known::Action| {
        let min = int(a, PARAM_FLURRY_BLOWS_MIN).unwrap_or(1);
        let max = int(a, PARAM_FLURRY_BLOWS_MAX).unwrap_or(1);
        if (1..=255).contains(&min) && (min..=255).contains(&max) {
            (min as u32, max as u32)
        } else {
            (1, 1)
        }
    };
    // The only damage action of a sub-effect, when it is a weapon strike.
    let strike = |sub: &[Field]| {
        let damage: Vec<known::Action> = known::actions(sub)
            .into_iter()
            .filter(|a| a.kind == ACTION_WEAPON_DAMAGE || a.kind == ACTION_SPELL_DAMAGE)
            .collect();
        match damage.as_slice() {
            [a] if a.kind == ACTION_WEAPON_DAMAGE => Some(a.clone()),
            _ => None,
        }
    };
    let no_standard_health =
        |d: &known::Damage| d.standard_health_min == 0.0 && d.standard_health_max == 0.0;
    for (i, sub) in subs.iter().enumerate() {
        let Some(main) = strike(sub) else { continue };
        let (fewest, blows) = blows_of(&main);
        if blows < 2 {
            continue;
        }
        let opening = (blows == 2 && fewest == 2 && i > 0)
            .then(|| subs[i - 1])
            .filter(|prev| {
                let parsed = read_sub_effect(prev);
                parsed.conditions.is_empty()
                    && parsed.actions.iter().any(|a| {
                        matches!(a, Action::Play(s) if s.to_ascii_lowercase().ends_with("_reaction"))
                    })
            })
            .and_then(&strike)
            .filter(|o| blows_of(o) == (1, 1) && no_standard_health(&o.damage) && no_standard_health(&main.damage))
            .map(|o| o.damage);
        return Some(FlurryDamage {
            opening,
            main: main.damage,
            blows: blows.min(10),
            fewest_blows: fewest.min(10),
        });
    }
    None
}

/// The time between a flurry's blows, in milliseconds, for `blows` blows:
/// the emulator's spacing of a multi-hit attack's follow-up hits, 900 ms
/// shared among the blows after the first and held between 140 and 320 ms.
/// The client reads no such value; the game's own stat
/// (`cbtFlurryBlowDelay`) is not known (inferred).
pub fn flurry_spacing_ms(blows: u32) -> u32 {
    let follow_ups = blows.saturating_sub(1).max(1);
    (900 / follow_ups).clamp(140, 320)
}

fn dedup(plays: Vec<Play>) -> Vec<Play> {
    let mut out: Vec<Play> = Vec::new();
    for p in plays {
        if !out
            .iter()
            .any(|o| o.site == p.site && o.phase == p.phase && o.results == p.results)
        {
            out.push(p);
        }
    }
    out
}

/// Whether a sub-effect's conditions pass.
///
/// `applied` holds the tags of the effects of the same ability applied so
/// far, which a has-effect condition looks in.
pub fn passes(
    sub: &SubEffect,
    state: &State,
    called: bool,
    else_ok: bool,
    applied: &[i64],
) -> bool {
    let value = |c: &Condition| check(c, state, called, else_ok, applied) != c.negated;
    if sub.logic.is_empty() {
        return sub.conditions.iter().all(value);
    }
    let mut stack: Vec<bool> = Vec::new();
    for entry in &sub.logic {
        match entry {
            Logic::Condition(key) => {
                // A key the map does not hold counts as passing.
                let v = sub
                    .conditions
                    .iter()
                    .find(|c| c.key == *key)
                    .is_none_or(value);
                stack.push(v);
            }
            Logic::And | Logic::Or => {
                let (Some(b), Some(a)) = (stack.pop(), stack.pop()) else {
                    return sub.conditions.iter().all(value);
                };
                stack.push(if matches!(entry, Logic::And) {
                    a && b
                } else {
                    a || b
                });
            }
        }
    }
    // Operands left over are joined with AND.
    stack.into_iter().all(|v| v)
}

/// One condition, before its negation.
fn check(c: &Condition, s: &State, called: bool, else_ok: bool, applied: &[i64]) -> bool {
    use kind::*;
    let on_caster = c.actor == Some(2);
    let alive = if on_caster {
        s.caster_alive
    } else {
        s.target_alive && s.target_exists
    };
    let player = if on_caster {
        s.caster_is_player
    } else {
        s.target_is_player
    };
    match c.kind {
        IF_CALLED_BY_EFFECT => called,
        IS_ALIVE => alive,
        IS_DEAD => !alive,
        IS_ENEMY => s.target_exists && !s.target_is_caster && s.target_is_enemy,
        IS_FRIEND => s.target_is_caster || (s.target_exists && !s.target_is_enemy),
        IS_PLAYER => player,
        IS_NOT_PLAYER => !player,
        IS_IN_COMBAT => s.caster_in_combat,
        IS_NOT_IN_COMBAT => !s.caster_in_combat,
        IS_IN_COVER => s.caster_in_cover,
        IS_NOT_IN_COVER => !s.caster_in_cover,
        IS_STEALTHED => s.caster_stealthed,
        IS_NOT_STEALTHED => !s.caster_stealthed,
        IS_DUAL_WIELDING => s.caster_dual_wielding,
        IS_NOT_DUAL_WIELDING => !s.caster_dual_wielding,
        IS_TARGET_CASTER => s.target_is_caster,
        IF_WEAPON_TYPE | IF_NOT_WEAPON_TYPE => {
            // The weapon in the slot is of the type; type 1 is any weapon,
            // and an empty slot fails. Unknown weapons pass.
            if s.caster_weapons.is_empty() {
                return true;
            }
            let slot = c.int(PARAM_SLOT);
            let want = c.int(PARAM_TYPE).unwrap_or(1);
            let held = s
                .caster_weapons
                .iter()
                .any(|(sl, ty)| slot.is_none_or(|x| x == *sl) && (want == 1 || *ty == want));
            if c.kind == IF_WEAPON_TYPE {
                held
            } else {
                !held
            }
        }
        HAS_MELEE_WEAPON => {
            s.caster_weapons.is_empty()
                || s.caster_weapons.iter().any(|(sl, _)| matches!(sl, 3 | 5))
        }
        HAS_RANGED_WEAPON => {
            s.caster_weapons.is_empty()
                || s.caster_weapons.iter().any(|(sl, _)| matches!(sl, 2 | 4))
        }
        IN_RANGE => {
            // The bounds are in tens of metres, as every distance in the
            // ability records.
            let Some(d) = s.distance else { return true };
            let max = c.float(PARAM_MAX).map(|m| m * 10.0);
            let min = c.float(PARAM_MIN).map(|m| m * 10.0);
            max.is_none_or(|m| d <= m) && min.is_none_or(|m| d >= m)
        }
        RANDOM_CHANCE => {
            let chance = c.float(PARAM_PERCENT_CHANCE).unwrap_or(100.0);
            s.random * 100.0 < chance
        }
        ELSE => else_ok,
        // An effect of the same ability applied earlier in this run counts;
        // any other effect is taken to be absent.
        HAS_EFFECT => c.tags.iter().any(|t| applied.contains(t)),
        NOT_HAS_EFFECT => !c.tags.iter().any(|t| applied.contains(t)),
        HAS_ABILITY => c
            .int(PARAM_ABILITY_SPEC)
            .is_some_and(|id| s.caster_abilities.contains(&(id as u64))),
        HAS_SPECIFIED_RESOURCE_AMOUNT => {
            match (s.caster_resource, c.float(PARAM_RESOURCE_AMOUNT)) {
                (Some(cur), Some(req)) => match c.int(PARAM_COMPARISON) {
                    Some(2) => cur < req,
                    Some(3) => cur > req,
                    Some(4) => (cur - req).abs() < 1e-4,
                    Some(5) => cur <= req,
                    _ => cur >= req,
                },
                _ => true,
            }
        }
        IMMUNE_BY_RESOLVE => s.target_immune_by_resolve,
        IS_PARTY_MEMBER => s.target_is_party_member,
        IS_COMPANION | IS_OBJECT => false,
        IF_TOUGHNESS => true,
        // Every other kind passes.
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn damage(blows: u32) -> Action {
        Action::Damage { blows }
    }

    /// Strike's shape: a one-blow `_reaction` in sub-effect 1, then a
    /// two-blow swing in sub-effect 2 of the same effect.
    fn strike_program() -> EffectProgram {
        let sub = |actions| SubEffect {
            actions,
            ..SubEffect::default()
        };
        EffectProgram {
            effects: vec![Effect {
                subs: vec![
                    sub(vec![]),
                    sub(vec![damage(1), Action::Play("epp.strike_reaction".into())]),
                    sub(vec![damage(2), Action::Play("epp.strike_real".into())]),
                    sub(vec![damage(1), damage(1), Action::Play("epp.tick".into())]),
                ],
                ..Effect::default()
            }],
        }
    }

    fn site(sub: usize) -> Site {
        Site {
            effect: 0,
            sub,
            action: 1,
        }
    }

    #[test]
    fn a_basic_attack_lands_its_opening_and_its_two_blow_swing() {
        let p = strike_program();
        assert_eq!(p.blows_at(site(2)), 2);
        assert_eq!(p.blows_at(site(0)), 0);
        let both = [
            (site(1), "epp.strike_reaction"),
            (site(2), "epp.strike_real"),
        ];
        assert_eq!(flurry_blows(&p, &both), 3);
        // Without its reaction the swing is two blows.
        assert_eq!(flurry_blows(&p, &both[1..]), 2);
        // A script that is not a reaction does not open the flurry.
        assert_eq!(
            flurry_blows(&p, &[(site(1), "epp.strike_other"), both[1]]),
            2
        );
    }

    #[test]
    fn separate_damage_sites_are_separate_hits() {
        let p = strike_program();
        // Two one-blow damage actions in one sub-effect are not a flurry.
        assert_eq!(flurry_blows(&p, &[(site(3), "epp.tick")]), 1);
        assert_eq!(flurry_blows(&p, &[(site(1), "epp.strike_reaction")]), 1);
        assert_eq!(flurry_blows(&p, &[]), 1);
    }

    /// An effect record with one weapon strike of `min` to `max` blows.
    fn flurry_record(min: i64, max: i64) -> Vec<Field> {
        let f = |id, value| Field { id, kind: 0, value };
        let ints = Value::Map(vec![
            (Value::Enum(PARAM_FLURRY_BLOWS_MIN), Value::Int(min)),
            (Value::Enum(PARAM_FLURRY_BLOWS_MAX), Value::Int(max)),
        ]);
        let strike = Value::Object(vec![
            f(ACTION_KIND, Value::Enum(ACTION_WEAPON_DAMAGE)),
            f(INTS, ints),
        ]);
        let sub = Value::Object(vec![f(ACTIONS, Value::List(vec![strike]))]);
        vec![f(SUB_EFFECTS, Value::List(vec![sub]))]
    }

    #[test]
    fn a_flurry_keeps_its_fewest_and_its_most_blows() {
        let read =
            |min, max| flurry_damage(&flurry_record(min, max)).map(|f| (f.fewest_blows, f.blows));
        assert_eq!(read(3, 3), Some((3, 3)));
        assert_eq!(read(2, 5), Some((2, 5)));
        assert_eq!(read(1, 1), None);
        // A pair out of order counts as one blow.
        assert_eq!(read(5, 2), None);
    }

    #[test]
    fn the_blows_are_spaced_as_the_emulator_spaces_follow_up_hits() {
        assert_eq!(flurry_spacing_ms(3), 320);
        assert_eq!(flurry_spacing_ms(2), 320);
        assert_eq!(flurry_spacing_ms(7), 150);
        assert_eq!(flurry_spacing_ms(10), 140);
    }

    fn cond(key: u64, kind: i64, negated: bool) -> Condition {
        Condition {
            key,
            kind,
            negated,
            actor: Some(3),
            label: String::new(),
            ints: vec![],
            floats: vec![],
            tags: vec![],
        }
    }

    fn range(key: u64, max: f32, min: f32) -> Condition {
        Condition {
            floats: vec![(PARAM_MAX, max), (PARAM_MIN, min)],
            ..cond(key, kind::IN_RANGE, false)
        }
    }

    fn play(s: &str) -> Action {
        Action::Play(s.into())
    }

    fn sub(conditions: Vec<Condition>, actions: Vec<Action>) -> SubEffect {
        SubEffect {
            conditions,
            actions,
            ..Default::default()
        }
    }

    fn names(p: &[Play]) -> Vec<&str> {
        p.iter().map(|p| p.script.as_str()).collect()
    }

    /// The shape of Mortar Volley's tick effect: three distance bands joined
    /// by `Else`, behind a guard that needs a calling effect.
    fn mortar() -> EffectProgram {
        let caller = Effect {
            name: "caller".into(),
            tags: vec![],
            subs: vec![SubEffect {
                triggers: vec![trigger::ON_TICK],
                actions: vec![Action::Call {
                    effect: 1,
                    results: vec![],
                }],
                ..Default::default()
            }],
        };
        let tick = Effect {
            name: "tick".into(),
            tags: vec![],
            subs: vec![
                sub(vec![cond(1, kind::IF_CALLED_BY_EFFECT, false)], vec![]),
                sub(vec![range(2, 10.0, 2.0)], vec![play("long")]),
                sub(
                    vec![range(3, 2.0, 1.0), cond(4, kind::ELSE, false)],
                    vec![play("mid")],
                ),
                sub(
                    vec![range(5, 1.0, 0.0), cond(6, kind::ELSE, false)],
                    vec![play("short")],
                ),
            ],
        };
        EffectProgram {
            effects: vec![caller, tick],
        }
    }

    #[test]
    fn distance_bands_pick_one_variant() {
        let p = mortar();
        for (d, want) in [(50.0, "long"), (15.0, "mid"), (5.0, "short")] {
            let s = State {
                distance: Some(d),
                ..Default::default()
            };
            assert_eq!(names(&p.plays(&s)), vec![want], "at {d} m");
        }
        // Run uncalled, the tick effect stops at its guard; only the call
        // reaches it.
        let s = State {
            distance: Some(5.0),
            ..Default::default()
        };
        assert!(p.plays(&s).iter().all(|x| x.phase == Phase::Hit));
        assert_eq!(p.every_play().len(), 3);
    }

    #[test]
    fn postfix_logic_joins_with_or() {
        // "has 10 resource, or (has the talent and has 9 resource)": the
        // talent is missing, the first resource check passes.
        let s = SubEffect {
            conditions: vec![
                cond(1, kind::HAS_SPECIFIED_RESOURCE_AMOUNT, false),
                cond(2, kind::HAS_ABILITY, false),
                cond(3, kind::HAS_SPECIFIED_RESOURCE_AMOUNT, false),
            ],
            logic: vec![
                Logic::Condition(1),
                Logic::Condition(2),
                Logic::Condition(3),
                Logic::And,
                Logic::Or,
            ],
            actions: vec![play("x")],
            ..Default::default()
        };
        assert!(passes(&s, &State::default(), false, true, &[]));
        // Without the logic list the three are joined with AND and fail.
        let plain = SubEffect { logic: vec![], ..s };
        assert!(!passes(&plain, &State::default(), false, true, &[]));
    }

    #[test]
    fn negated_guard_and_called_results() {
        // Force Leap's shape: a hit calls the root effect (not immune) or
        // the slow effect (immune); both play the debuff script.
        let main = Effect {
            name: "main".into(),
            tags: vec![],
            subs: vec![
                sub(
                    vec![cond(1, kind::HAS_EFFECT, false)],
                    vec![play("instant")],
                ),
                sub(
                    vec![cond(2, kind::ELSE, false)],
                    vec![
                        play("leap"),
                        Action::Call {
                            effect: 1,
                            results: vec![63, 32, 1],
                        },
                        Action::Call {
                            effect: 2,
                            results: vec![63, 32, 1],
                        },
                    ],
                ),
            ],
        };
        let guard = |immune_negated: bool| {
            sub(
                vec![
                    cond(1, kind::IF_CALLED_BY_EFFECT, false),
                    cond(2, kind::IMMUNE_BY_RESOLVE, immune_negated),
                ],
                vec![],
            )
        };
        let root = Effect {
            name: "root".into(),
            tags: vec![],
            subs: vec![guard(true), sub(vec![], vec![play("debuff")])],
        };
        let slow = Effect {
            name: "slow".into(),
            tags: vec![],
            subs: vec![guard(false), sub(vec![], vec![play("debuff")])],
        };
        let p = EffectProgram {
            effects: vec![main, root, slow],
        };
        let got = p.plays(&State::default());
        assert_eq!(names(&got), vec!["leap", "debuff"]);
        assert_eq!(got[1].site.effect, 1);
        assert_eq!(got[1].results, vec![63, 32, 1]);
        assert!(got[0].results.is_empty());
    }

    #[test]
    fn remove_triggers_play_at_the_end_and_procs_never() {
        let e = Effect {
            name: "channel".into(),
            tags: vec![],
            subs: vec![
                SubEffect {
                    triggers: vec![trigger::ON_PRE_REMOVE],
                    actions: vec![play("end")],
                    ..Default::default()
                },
                SubEffect {
                    // On damage taken: a proc OpenHero's fights do not raise.
                    triggers: vec![4],
                    actions: vec![play("proc")],
                    ..Default::default()
                },
            ],
        };
        let p = EffectProgram { effects: vec![e] };
        let got = p.plays(&State::default());
        assert_eq!(names(&got), vec!["end"]);
        assert_eq!(got[0].phase, Phase::Remove);
    }

    #[test]
    fn runtime_has_ability_resolve_resource_and_party_evaluate_state() {
        let mut has_abl = cond(1, kind::HAS_ABILITY, false);
        has_abl.ints.push((PARAM_ABILITY_SPEC, 4242));
        let mut res_chk = cond(2, kind::HAS_SPECIFIED_RESOURCE_AMOUNT, false);
        res_chk.floats.push((PARAM_RESOURCE_AMOUNT, 50.0));
        res_chk.ints.push((PARAM_COMPARISON, 6)); // >=
        let immune = cond(3, kind::IMMUNE_BY_RESOLVE, false);
        let party = cond(4, kind::IS_PARTY_MEMBER, false);

        let s_abl = sub(vec![has_abl], vec![play("talent")]);
        let s_res = sub(vec![res_chk], vec![play("res")]);
        let s_imm = sub(vec![immune], vec![play("imm")]);
        let s_pty = sub(vec![party], vec![play("pty")]);

        let default_state = State::default();
        assert!(!passes(&s_abl, &default_state, false, true, &[]));
        assert!(passes(&s_res, &default_state, false, true, &[]));
        assert!(!passes(&s_imm, &default_state, false, true, &[]));
        assert!(!passes(&s_pty, &default_state, false, true, &[]));

        let active_state = State {
            caster_abilities: vec![4242],
            caster_resource: Some(60.0),
            target_immune_by_resolve: true,
            target_is_party_member: true,
            ..Default::default()
        };
        assert!(passes(&s_abl, &active_state, false, true, &[]));
        assert!(passes(&s_res, &active_state, false, true, &[]));
        assert!(passes(&s_imm, &active_state, false, true, &[]));
        assert!(passes(&s_pty, &active_state, false, true, &[]));

        let low_res = State {
            caster_resource: Some(25.0),
            ..active_state
        };
        assert!(!passes(&s_res, &low_res, false, true, &[]));
    }
}
