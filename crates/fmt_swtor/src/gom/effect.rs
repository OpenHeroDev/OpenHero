//! An ability's effect records (`abl.<name>/<level>/<n>`), read whole: what
//! a buff or debuff is called and how the HUD shows it (its initializers:
//! name, icon, positive or negative, duration, stack limit, tick rate,
//! charges, hidden), and its program of sub-effects, each with the
//! conditions, triggers and target filters that gate its actions.
//!
//! Every number here is the position of a value in one of the schema's own
//! enums (`client.gom`): `effInitializer_*`, `effParam_*`, `effTrigger_*`,
//! `effCondition_*`, `effTargetOverride_*`, `cbtBuffType_*`, `cbtActor_*`.
//! `tor ability --effects` prints them; `examples/combat_census.rs` counts
//! them over the whole install.

use super::fields::{Field, Value};
use super::known::{self, Action};

/// The sub-effects of an effect record (`effEffects`): the same field as
/// [`known::EFFECTS`].
pub const SUB_EFFECTS: u64 = known::EFFECTS;
/// A sub-effect's initializers, and each one's name.
pub const INITIALIZERS: u64 = 0x4000_0004_e251_d1c6;
pub const INITIALIZER_NAME: u64 = 0x4000_0004_e251_d1d0;
/// Parameter maps by value kind, beside [`known::INT_PARAMS`] and the rest.
pub const BOOL_PARAMS: u64 = 0x4000_0004_e251_d1d3;
pub const TIME_PARAMS: u64 = known::TIME_PARAMS;
/// A sub-effect's conditions (a map of condition objects) and each one's
/// name.
pub const CONDITIONS: u64 = known::EFF_CONDITIONS;
pub const CONDITION_NAME: u64 = 0x4000_0004_e251_d1cd;
/// A sub-effect's postfix condition logic (`effPostfixElements`): each entry
/// pushes a condition key or combines the top two conditions with AND or OR.
pub const LOGIC: u64 = 0x4000_004c_8cbf_ea50;
pub const LOGIC_OPERATOR: u64 = 0x4000_0040_e71e_2f92;
pub const LOGIC_OPERAND: u64 = 0x4000_0040_e71f_8f23;
pub const LOGIC_AND: i64 = 2;
pub const LOGIC_OR: i64 = 3;

/// Effect record fields beside its initializers. `effStackLimit` repeats
/// the `SetStackLimit` initializer's count on most records; the other four
/// say whose applications share the stacks.
pub const EFF_IGNORE_ALACRITY: u64 = 0x4000_0027_a21f_1b4e;
/// `effIgnoresCover`: the effect strikes a target in cover as if it were
/// not (four records, all environment hazards).
pub const EFF_IGNORES_COVER: u64 = 0x4000_0006_f594_f157;
pub const EFF_STACK_LIMIT: u64 = 0x4000_0000_2f5d_7058;
pub const EFF_STACK_LIMIT_IS_BY_CASTER: u64 = 0x4000_0000_2f5d_705b;
pub const EFF_STACK_LIMIT_IS_BY_TAG: u64 = 0x4000_0000_2f5d_7059;
pub const EFF_STACK_LIMIT_RELEVANT_TAGS: u64 = 0x4000_0003_28de_a650;
pub const EFF_STACK_LIMIT_IS_MULTI_TARGET: u64 = 0x4000_0001_d1e4_984e;

/// `effHydra`: the Hydra script the record's `ExecuteHydraHook` actions run.
pub const EFF_HYDRA: u64 = 0x4000_000a_4fa1_4a20;

/// `effInitializer_*`.
pub const INIT_SET_TYPE: i64 = 2;
pub const INIT_SET_HIDDEN: i64 = 3;
pub const INIT_SET_PASSIVE: i64 = 4;
pub const INIT_SET_DURATION: i64 = 6;
pub const INIT_SET_STACK_LIMIT: i64 = 7;
pub const INIT_SET_TICK_RATE: i64 = 9;
pub const INIT_SET_DESCRIPTION: i64 = 10;
pub const INIT_SET_NAME: i64 = 11;
pub const INIT_SET_ICON: i64 = 12;
pub const INIT_SET_CHARGES: i64 = 17;
pub const INIT_SET_TAGS: i64 = 19;
pub const INIT_SET_EFFECT_PROCS: i64 = 31;
pub const INIT_SET_PERSIST_AT_ZERO: i64 = 32;
/// The low half of the field holding a trigger's lists (`Results`).
const RESULT_LISTS: u64 = 0x8c98_9d91;
/// `effResultCrit`, and the results of an attack its target avoided
/// (`effResultMiss`, `Parry`, `Evaded`, `Deflect`, `Dodge`).
const RESULT_CRIT: i64 = 32;
const RESULTS_AVOIDED: &[i64] = &[30, 31, 33, 53, 62];
/// The low half of the field holding `SetEffectProcs`' list of abilities
/// (a map whose value is the list of ability references).
const EFFECT_PROCS_LIST: u64 = 0xb4ed_1090;

/// `effParam_*` keys the initializers and actions use.
pub const P_IS_HIDDEN: i64 = 7;
pub const P_BUFF_TYPE: i64 = 10;
pub const P_IS_PASSIVE: i64 = 14;
pub const P_EFFECT_NUMBER: i64 = 15;
pub const P_DURATION: i64 = 18;
pub const P_MAX_STACK_COUNT: i64 = 24;
pub const P_INTERVAL: i64 = 29;
pub const P_KNOCKDOWN: i64 = 47;
pub const P_MOMENTUM: i64 = 48;
/// `effParam_Pitch`: a knockback's launch angle above the ground, degrees.
pub const P_PITCH: i64 = 49;
/// `effParam_MovementSpeedModificationIsAdditive`: a speed change that adds
/// to the others instead of competing with them.
pub const P_SPEED_IS_ADDITIVE: i64 = 656;
/// `effParam_Yaw`: a knockback's turn off its direction, degrees.
pub const P_YAW: i64 = 50;
/// `effParam_ImpulseCenter` (`cbtImpulseCenter_*`): where a knockback
/// throws from (1 the caster, 2 the target, 3 the primary target, 4 a
/// random point, 5 the ground target, 6 the caster's own ground target).
pub const P_IMPULSE_CENTER: i64 = 149;
pub const P_ICON: i64 = 65;
/// The event an `ExecuteHydraHook` action names (a string parameter): it
/// runs as `On Custom:<name>`.
pub const P_HOOK_EVENT: i64 = 68;
/// Whose script an `ExecuteHydraHook` action runs: [`HOOK_ON_SCRIPT`],
/// [`HOOK_ON_TARGET`], or 3 for the scripts of the effects on the target.
/// The meanings are the emulator's.
pub const P_HOOK_OWNER: i64 = 69;
pub const HOOK_ON_SCRIPT: i64 = 1;
pub const HOOK_ON_TARGET: i64 = 2;
pub const P_MAX_DAMAGE_ABSORBED: i64 = 88;
/// `effParam_HealingPowerCoefficient`: scales the caster's bonus healing in
/// an absorb's size.
pub const P_HEALING_POWER_COEFFICIENT: i64 = 132;
pub const P_INITIAL_CHARGES: i64 = 97;
pub const P_MAX_CHARGES: i64 = 98;
pub const P_FROM_ACTOR: i64 = 147;
pub const P_STRING_ID: i64 = 168;
pub const P_TO_ACTOR: i64 = 273;
pub const P_ABILITY_SPEC: i64 = 52;
pub const P_NEGATED: i64 = 146;
pub const P_ACTOR: i64 = 9;
pub const P_PROC_CHANCE: i64 = 16;
pub const P_COUNT: i64 = 33;
pub const P_TOUGHNESS: i64 = 35;
pub const P_COMPARISON: i64 = 53;
pub const P_RATE_LIMIT: i64 = 61;
pub const P_HEALTH_PERCENT: i64 = 87;
pub const P_PERCENT_CHANCE: i64 = 90;
pub const P_META_AMOUNT: i64 = 106;
pub const P_IS_PERCENTAGE: i64 = 172;
pub const P_TAG: i64 = 2;
pub const P_TAGS: i64 = 128;
pub const P_STAT_MOD_TYPE: i64 = 127;
pub const P_AMOUNT_MAX: i64 = 3;
pub const P_AMOUNT_MIN: i64 = 4;
pub const P_AMOUNT_PERCENT: i64 = 5;
pub const P_STANDARD_HEALTH_MAX: i64 = 20;
pub const P_TIMED_PROJECTILE: i64 = 39;
pub const P_TRAVEL_SPEED: i64 = 40;
pub const P_TRAVEL_TIME: i64 = 41;
pub const P_REDUCE_DAMAGE: i64 = 163;
pub const P_ABSORB_DAMAGE: i64 = 197;
pub const P_REFLECT_MELEE: i64 = 198;
pub const P_REFLECT_RANGED: i64 = 199;
pub const P_REFLECT_FORCE: i64 = 200;
pub const P_REFLECT_TECH: i64 = 201;
pub const P_CAP_DAMAGE: i64 = 202;
pub const P_CONDITIONAL: i64 = 285;
pub const P_INCLUDE_REFRESHES: i64 = 283;
pub const P_CONDITIONAL_TAG: i64 = 630;
pub const P_CONDITIONAL_OWN: i64 = 641;
/// `InRange`'s maximum and minimum distance, in tens of metres.
pub const P_MAX: i64 = 66;
pub const P_MIN: i64 = 67;
/// `effParam_TickNumber`: which of an aura's periodic ticks a trigger fires
/// on (`0`: every tick): `OnTick` with 2, 4 and 6 fires on those three.
pub const P_TICK_NUMBER: i64 = 25;
/// `InRange`'s `cbtRangeCheckType`: 1 center, 2 melee distance, 3 ground
/// target center.
pub const P_RANGE_TYPE: i64 = 187;
/// `effCondition_HasAbility`.
pub const COND_HAS_ABILITY: i64 = 48;

/// `cbtBuffType_*` (the `SetType` initializer's `BuffType`).
pub const BUFF_POSITIVE: i64 = 2;
pub const BUFF_NEGATIVE: i64 = 3;

/// `cbtActor_*` (a call's `FromActor` and `ToActor`).
pub const ACTOR_CASTER: i64 = 2;
pub const ACTOR_TARGET: i64 = 3;
pub const ACTOR_PRIMARY_TARGET: i64 = 4;

/// `effTrigger_*`.
pub const TRIGGER_ON_TICK: i64 = 2;
pub const TRIGGER_ON_DAMAGE_TAKEN: i64 = 4;
pub const TRIGGER_ON_PRE_REMOVE: i64 = 5;
pub const TRIGGER_ON_TIMER_EXPIRED: i64 = 6;
pub const TRIGGER_ON_APPLY: i64 = 7;
pub const TRIGGER_ON_REFRESH: i64 = 30;

/// `effTargetOverride_*` (a sub-effect's target filter).
pub const FILTER_CASTER: i64 = 2;

/// `effCondition_*`.
pub const COND_IF_CALLED_BY_EFFECT: i64 = 2;
pub const COND_IS_ALIVE: i64 = 3;
pub const COND_IS_ENEMY: i64 = 4;
pub const COND_IF_TOUGHNESS: i64 = 5;
pub const COND_HAS_EFFECT: i64 = 6;
pub const COND_NOT_HAS_EFFECT: i64 = 7;
pub const COND_IS_NOT_PLAYER: i64 = 9;
pub const COND_IS_NOT_IN_COMBAT: i64 = 10;
pub const COND_IS_PLAYER: i64 = 11;
pub const COND_IN_RANGE: i64 = 12;
pub const COND_IS_DUAL_WIELDING: i64 = 13;
pub const COND_IS_NOT_IN_COVER: i64 = 14;
pub const COND_ELSE: i64 = 18;
pub const COND_IS_IN_COMBAT: i64 = 21;
pub const COND_IS_FRIEND: i64 = 23;
pub const COND_IS_NOT_DUAL_WIELDING: i64 = 24;
pub const COND_IF_SPELL_HIT: i64 = 54;
pub const COND_IF_HEALTH: i64 = 20;
pub const COND_RANDOM_CHANCE: i64 = 22;
pub const COND_IF_CHARGES: i64 = 28;
pub const COND_IS_DISCIPLINE: i64 = 82;
pub const COND_IF_PRIMARY_TARGET: i64 = 53;
pub const COND_IS_IN_COVER: i64 = 17;
pub const COND_IS_NOT_STEALTHED: i64 = 32;
pub const COND_IS_STEALTHED: i64 = 33;
pub const COND_IS_DEAD: i64 = 34;

/// `effAction_*` this reader names beyond [`known`]'s.
pub const ACTION_BALLISTIC_IMPULSE: i64 = 9;
pub const ACTION_REMOVE_EFFECT: i64 = 13;
pub const ACTION_IMMOBILIZE: i64 = 28;
/// The unit takes cover (`effAction_TakeCover`).
pub const ACTION_TAKE_COVER: i64 = 35;
/// The wearer cannot use abilities, except those marked usable while
/// silenced (`effAction_Silence`).
pub const ACTION_SILENCE: i64 = 162;
pub const ACTION_GRANT_IMMUNITY: i64 = 18;
pub const ACTION_EXECUTE_HYDRA_HOOK: i64 = 19;
pub const ACTION_MODIFY_CHARGES: i64 = 41;
pub const ACTION_MODIFY_META_STAT: i64 = 88;
pub const ACTION_INVOKE_PROJECTILE: i64 = 7;
pub const ACTION_RESET_TIMER: i64 = 47;
pub const ACTION_ABILITY_CANCEL: i64 = 55;
pub const ACTION_REDIRECT_DAMAGE: i64 = 107;
pub const ACTION_REFLECT_DAMAGE: i64 = 125;
pub const ACTION_EXECUTE_ABILITY: i64 = 164;
pub const ACTION_MODIFY_ACTIVE_DURATION: i64 = 171;
pub const ACTION_MODIFY_ABILITY_CHARGES: i64 = 193;
pub const ACTION_MODIFY_RECHARGE_TIME: i64 = 197;
pub const ACTION_CONDITIONAL_META: i64 = 199;
pub const ACTION_CONDITIONAL_STAT: i64 = 200;

/// Target filters (`effTargetOverride_*`) naming a group.
pub const FILTER_MASTER: i64 = 7;
pub const FILTER_COMPANION: i64 = 8;
pub const FILTER_PARTY: i64 = 21;
pub const FILTER_RAID: i64 = 22;
/// `effCondition_PassesConditional`: a `cnd.*` record holds.
pub const COND_PASSES_CONDITIONAL: i64 = 85;

/// One entry of a sub-effect's postfix condition logic
/// (`effPostfixElements`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Logic {
    /// Pushes the condition with this key from the sub-effect's conditions
    /// map (`Value::Ref` key).
    Condition(u64),
    /// Joins the top two conditions with AND.
    And,
    /// Joins the top two conditions with OR.
    Or,
}

/// One sub-effect: when it runs (its triggers; none means when the effect
/// is applied or called), on whom (its target filters), under what
/// conditions, and what it does.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SubEffect {
    /// Each condition's kind (`effCondition_*`), in order.
    pub conditions: Vec<i64>,
    /// The same conditions with the parameters a reader can judge them by.
    pub checks: Vec<Condition>,
    /// The sub-effect's postfix condition logic (`effPostfixElements`).
    /// Empty means every condition is joined with AND.
    pub logic: Vec<Logic>,
    pub triggers: Vec<i64>,
    /// The same triggers with their parameters.
    pub trigger_info: Vec<Trigger>,
    pub filters: Vec<i64>,
    pub actions: Vec<Action>,
    /// The Hydra script its record names (`effHydra`), which its
    /// `ExecuteHydraHook` actions run.
    pub hydra: Option<u64>,
}

/// One condition with what it names: the ability `HasAbility` asks for
/// (`effParam_AbilitySpec`, a record id), and whether it is negated
/// (`effParam_Negated`), with the numbers the other kinds carry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Condition {
    /// Its key in the sub-effect's conditions map, which the postfix logic
    /// list refers to.
    pub key: u64,
    pub kind: i64,
    pub ability: Option<u64>,
    pub negated: bool,
    /// `effParam_Count` (`IfCharges`, `HasEffect`'s stacks).
    pub count: Option<i64>,
    /// `effParam_PercentChance` (`RandomChance`) or `effParam_HealthPercent`
    /// (`IfHealth`), per mille.
    pub per_mille: Option<i32>,
    /// `effParam_Actor` (`cbtActor_*`): whom it is about.
    pub actor: Option<i64>,
    /// `effParam_Comparison`.
    pub comparison: Option<i64>,
    /// `effParam_Toughness` (`IfToughness`).
    pub toughness: Option<i64>,
    /// The first tag of its tag set (`HasEffect` by tag).
    pub tag: Option<i64>,
    /// The `cnd.*` record `PassesConditional` names (`effParam_Conditional`).
    pub conditional: Option<u64>,
    /// `effParam_ResourceAmount` (`HasSpecifiedResourceAmount`).
    pub amount: Option<f32>,
    /// The disciplines `IsDiscipline` names (`effParam_Disciplines`: `dis.*`
    /// record ids).
    pub disciplines: Vec<u64>,
    /// `InRange`'s maximum and minimum distance, in tens of metres.
    pub max: Option<f32>,
    pub min: Option<f32>,
    /// `InRange`'s `cbtRangeCheckType` (`1` center, `2` melee distance,
    /// `3` ground target center).
    pub range_type: Option<i64>,
}

/// A trigger with what it narrows: its chance (`effParam_ProcChancePercent`,
/// per mille, 1000 when none), how often it may fire at most
/// (`effParam_RateLimitInterval`, ms), the ability it waits for
/// (`effParam_AbilitySpec`), a count (`effParam_Count`) and the attack kind
/// (`effParam_SpellType`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Trigger {
    pub kind: i64,
    pub chance: Option<i32>,
    pub rate_limit_ms: Option<i64>,
    pub ability: Option<u64>,
    pub count: Option<i64>,
    /// `effParam_TickNumber` (`OnTick`): the tick number it fires on, 1 for
    /// the first tick; 0 or absent for every tick.
    pub tick_number: Option<i64>,
    pub spell_type: Option<i64>,
    /// The first tag of its tag set: the ability tag it waits for.
    pub tag: Option<i64>,
    /// Its whole tag set (`OnEffectReceived`: the effects it waits for).
    pub tags: Vec<i64>,
    /// `effParam_Actor` (`cbtActor_*`): 2 when only the aura's caster's
    /// doings count.
    pub actor: Option<i64>,
    /// `OnEffectReceived` counts a refreshed effect too
    /// (`IncludeEffectRefreshes`).
    pub refreshes: bool,
    /// Its outcome list (`effParam_Results`) names only a critical
    /// (`effResultCrit`).
    pub on_critical: bool,
    /// Its outcome list names only avoided attacks: a miss, parry, deflect,
    /// dodge or resist.
    pub on_avoided: bool,
}

/// An effect record, as its initializers set it up.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EffectRecord {
    /// The record's name as the designers wrote it (`SetName`); the
    /// on-screen name is the string `name_id` names in `str.abl`.
    pub name: Option<String>,
    pub name_id: Option<i64>,
    pub description_id: Option<i64>,
    /// An icon file in `/resources/gfx/icons/`, without `.dds`.
    pub icon: Option<String>,
    /// `cbtBuffType_*`: [`BUFF_POSITIVE`], [`BUFF_NEGATIVE`] or other.
    pub buff_type: Option<i64>,
    pub hidden: bool,
    pub passive: bool,
    pub duration_ms: Option<i64>,
    pub tick_ms: Option<i64>,
    pub max_stacks: Option<i64>,
    /// Alacrity does not shorten its duration or ticks
    /// (`effIgnoreAlacrity`).
    pub ignore_alacrity: bool,
    /// `effIgnoresCover`.
    pub ignores_cover: bool,
    /// Each caster's applications stack apart from other casters'
    /// (`effStackLimitIsByCaster`). Without it, every caster's applications
    /// share one set of stacks on the target.
    pub stack_by_caster: bool,
    /// The stack limit counts every effect on the target that carries one
    /// of [`EffectRecord::stack_tags`], not only this record
    /// (`effStackLimitIsByTag`).
    pub stack_by_tag: bool,
    /// The tags a by-tag stack limit counts (`effStackLimitRelevantTags`:
    /// each tag's hash).
    pub stack_tags: Vec<i64>,
    /// The stack limit counts the effect across all its targets rather than
    /// per target (`effStackLimitIsMultiTarget`).
    pub stack_multi_target: bool,
    /// Initial and maximum charges (`SetCharges`).
    pub charges: Option<(i64, i64)>,
    /// It keeps at no charges left (`SetPersistAtZeroCharge`).
    pub persist_at_zero: bool,
    /// Its tags (`SetTags`: each tag's hash), which a `Dispel` or
    /// `GrantImmunity` names.
    pub tags: Vec<i64>,
    /// The abilities whose bar slots glow while it lasts
    /// (`SetEffectProcs`), by record id.
    pub procs: Vec<u64>,
    pub subs: Vec<SubEffect>,
}

impl EffectRecord {
    /// Whether the effect lasts (a buff, a debuff or an over-time effect)
    /// rather than acting once.
    pub fn lasts(&self) -> bool {
        self.duration_ms.is_some_and(|ms| ms > 0)
    }

    /// Every action, with the triggers of the sub-effect that holds it.
    pub fn actions(&self) -> impl Iterator<Item = (&SubEffect, &Action)> {
        self.subs
            .iter()
            .flat_map(|s| s.actions.iter().map(move |a| (s, a)))
    }
}

fn field(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn int_of(v: &Value) -> Option<i64> {
    match v {
        Value::Int(x) | Value::Enum(x) | Value::Time(x) => Some(*x),
        _ => None,
    }
}

fn param(fields: &[Field], map: u64, key: i64) -> Option<&Value> {
    match field(fields, map) {
        Some(Value::Map(entries)) => entries
            .iter()
            .find_map(|(k, v)| (int_of(k) == Some(key)).then_some(v)),
        _ => None,
    }
}

fn objects(v: Option<&Value>) -> Vec<&[Field]> {
    match v {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|x| match x {
                Value::Object(f) => Some(f.as_slice()),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

/// The enum values of every `name` field in `fields`, in order.
fn names_in(fields: &[Field], name: u64) -> Vec<i64> {
    fields
        .iter()
        .filter(|f| f.id == name)
        .filter_map(|f| int_of(&f.value))
        .collect()
}

/// The condition names in a sub-effect's conditions map, nested ones too.
fn condition_names(v: &Value, out: &mut Vec<Condition>) {
    condition_names_keyed(0, v, out);
}

fn condition_names_keyed(key: u64, v: &Value, out: &mut Vec<Condition>) {
    match v {
        Value::Object(f) => {
            for kind in names_in(f, CONDITION_NAME) {
                let int = |k| param(f, known::INT_PARAMS, k).and_then(int_of);
                out.push(Condition {
                    key,
                    kind,
                    ability: int(P_ABILITY_SPEC).map(|x| x as u64),
                    negated: matches!(param(f, BOOL_PARAMS, P_NEGATED), Some(Value::Bool(true))),
                    count: int(P_COUNT),
                    per_mille: float_param(f, P_PERCENT_CHANCE)
                        .or_else(|| float_param(f, P_HEALTH_PERCENT))
                        .map(|p| (p * 10.0).round() as i32),
                    actor: int(P_ACTOR),
                    comparison: int(P_COMPARISON),
                    toughness: int(P_TOUGHNESS),
                    tag: known::tag_set(f).first().copied(),
                    conditional: int(P_CONDITIONAL).map(|x| x as u64),
                    amount: float_param(f, 255),
                    disciplines: if kind == COND_IS_DISCIPLINE {
                        refs_in(f)
                    } else {
                        vec![]
                    },
                    max: float_param(f, P_MAX),
                    min: float_param(f, P_MIN),
                    range_type: int(P_RANGE_TYPE),
                });
            }
            for x in f {
                if x.id != CONDITION_NAME {
                    condition_names(&x.value, out);
                }
            }
        }
        Value::List(items) => items.iter().for_each(|x| condition_names(x, out)),
        Value::Map(entries) => entries.iter().for_each(|(k, x)| {
            let key = match k {
                Value::Ref(id) | Value::Ref2(id) => *id,
                _ => 0,
            };
            condition_names_keyed(key, x, out);
        }),
        _ => {}
    }
}

/// The record ids keyed in the maps among `f` (`IsDiscipline`'s
/// disciplines: a map of `dis.*` ids to true, under a parameter key).
fn refs_in(f: &[Field]) -> Vec<u64> {
    fn walk(v: &Value, out: &mut Vec<u64>) {
        match v {
            Value::Map(m) => {
                for (k, x) in m {
                    match k {
                        Value::Ref(id) | Value::Ref2(id) => out.push(*id),
                        _ => walk(x, out),
                    }
                }
            }
            Value::List(items) => items.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    for x in f {
        walk(&x.value, &mut out);
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn float_param(f: &[Field], key: i64) -> Option<f32> {
    match param(f, known::FLOAT_PARAMS, key) {
        Some(Value::Float(x)) => Some(*x),
        _ => None,
    }
}

/// The triggers in a sub-effect's trigger list, with their parameters.
fn triggers_in(v: &Value, out: &mut Vec<Trigger>) {
    match v {
        Value::Object(f) => {
            if let Some(kind) = field(f, known::EFF_TRIGGER_NAME).and_then(int_of) {
                let int = |k| param(f, known::INT_PARAMS, k).and_then(int_of);
                let results: Vec<i64> = f
                    .iter()
                    .filter(|x| x.id & 0xffff_ffff == RESULT_LISTS)
                    .flat_map(|x| match &x.value {
                        Value::Map(m) => m
                            .iter()
                            .flat_map(|(_, v)| match v {
                                Value::List(items) => items.iter().filter_map(int_of).collect(),
                                _ => vec![],
                            })
                            .collect::<Vec<_>>(),
                        _ => vec![],
                    })
                    .collect();
                out.push(Trigger {
                    kind,
                    chance: float_param(f, P_PROC_CHANCE)
                        .filter(|p| *p > 0.0)
                        .map(|p| (p * 10.0).round() as i32),
                    rate_limit_ms: param(f, TIME_PARAMS, P_RATE_LIMIT)
                        .and_then(int_of)
                        .filter(|ms| *ms > 0),
                    ability: int(P_ABILITY_SPEC).map(|x| x as u64),
                    count: int(P_COUNT),
                    tick_number: int(P_TICK_NUMBER),
                    spell_type: int(known::PARAM_SPELL_TYPE),
                    tag: known::tag_set(f).first().copied(),
                    tags: known::tag_set(f),
                    actor: int(P_ACTOR),
                    refreshes: matches!(
                        param(f, BOOL_PARAMS, P_INCLUDE_REFRESHES),
                        Some(Value::Bool(true))
                    ),
                    // Narrowed to criticals only: a list that also names
                    // plain hits (Rebuke's [1, 32, 63, ...]) takes any.
                    on_critical: !results.is_empty() && results.iter().all(|r| *r == RESULT_CRIT),
                    on_avoided: !results.is_empty()
                        && results.iter().all(|r| RESULTS_AVOIDED.contains(r)),
                });
            } else {
                for x in f {
                    triggers_in(&x.value, out);
                }
            }
        }
        Value::List(items) => items.iter().for_each(|x| triggers_in(x, out)),
        _ => {}
    }
}

fn sub_effect(f: &[Field]) -> SubEffect {
    let mut s = SubEffect::default();
    let mut conds = vec![];
    if let Some(v) = field(f, CONDITIONS) {
        condition_names(v, &mut conds);
    }
    s.conditions = conds.iter().map(|c| c.kind).collect();
    s.checks = conds;
    if let Some(Value::List(items)) = field(f, LOGIC) {
        for item in items {
            let Value::Object(e) = item else { continue };
            match field(e, LOGIC_OPERATOR).and_then(int_of) {
                Some(LOGIC_AND) => s.logic.push(Logic::And),
                Some(LOGIC_OR) => s.logic.push(Logic::Or),
                _ => match field(e, LOGIC_OPERAND) {
                    Some(Value::Ref(r)) | Some(Value::Ref2(r)) => {
                        s.logic.push(Logic::Condition(*r));
                    }
                    _ => {}
                },
            }
        }
    }
    s.triggers = list_names(f, known::EFF_TRIGGERS, known::EFF_TRIGGER_NAME);
    if let Some(v) = field(f, known::EFF_TRIGGERS) {
        triggers_in(v, &mut s.trigger_info);
    }
    s.filters = list_names(f, known::EFF_TARGET_FILTERS, known::EFF_TARGET_FILTER_NAME);
    if let Some(v) = field(f, known::ACTIONS) {
        let holder = [Field {
            id: 0,
            kind: 0,
            value: v.clone(),
        }];
        s.actions = known::actions(&holder);
    }
    s
}

/// The names in a list of named entries (triggers, filters), however the
/// decoder laid the list out.
fn list_names(f: &[Field], list: u64, name: u64) -> Vec<i64> {
    let mut out = vec![];
    if let Some(v) = field(f, list) {
        collect_names(v, name, &mut out);
    }
    out
}

fn collect_names(v: &Value, name: u64, out: &mut Vec<i64>) {
    match v {
        Value::Object(f) => {
            for x in f {
                if x.id == name {
                    out.extend(int_of(&x.value));
                } else {
                    collect_names(&x.value, name, out);
                }
            }
        }
        Value::List(items) => items.iter().for_each(|x| collect_names(x, name, out)),
        _ => {}
    }
}

/// Reads an effect record's initializers and sub-effects.
pub fn record(fields: &[Field]) -> EffectRecord {
    let mut r = EffectRecord {
        name_id: field(fields, 0x4000_000d_7af8_a259).and_then(int_of),
        description_id: field(fields, 0x4000_000d_7af8_a25a).and_then(int_of),
        max_stacks: field(fields, EFF_STACK_LIMIT).and_then(int_of),
        ignore_alacrity: matches!(field(fields, EFF_IGNORE_ALACRITY), Some(Value::Bool(true))),
        ignores_cover: matches!(field(fields, EFF_IGNORES_COVER), Some(Value::Bool(true))),
        stack_by_caster: matches!(
            field(fields, EFF_STACK_LIMIT_IS_BY_CASTER),
            Some(Value::Bool(true))
        ),
        stack_by_tag: matches!(
            field(fields, EFF_STACK_LIMIT_IS_BY_TAG),
            Some(Value::Bool(true))
        ),
        stack_tags: match field(fields, EFF_STACK_LIMIT_RELEVANT_TAGS) {
            Some(Value::Map(m)) => m
                .iter()
                .filter(|(_, v)| matches!(v, Value::Bool(true)))
                .filter_map(|(k, _)| int_of(k))
                .collect(),
            _ => vec![],
        },
        stack_multi_target: matches!(
            field(fields, EFF_STACK_LIMIT_IS_MULTI_TARGET),
            Some(Value::Bool(true))
        ),
        ..EffectRecord::default()
    };
    let hydra = match field(fields, EFF_HYDRA) {
        Some(Value::Ref(id) | Value::Ref2(id)) if *id != 0 => Some(*id),
        _ => None,
    };
    for sub in objects(field(fields, SUB_EFFECTS)) {
        for init in objects(field(sub, INITIALIZERS)) {
            let Some(kind) = field(init, INITIALIZER_NAME).and_then(int_of) else {
                continue;
            };
            let int = |key| param(init, known::INT_PARAMS, key).and_then(int_of);
            let time = |key| param(init, TIME_PARAMS, key).and_then(int_of);
            let flag = |key| matches!(param(init, BOOL_PARAMS, key), Some(Value::Bool(true)));
            let text = |key| match param(init, known::STRING_PARAMS, key) {
                Some(Value::Str(s)) => Some(s.clone()),
                _ => None,
            };
            match kind {
                INIT_SET_TYPE => r.buff_type = int(P_BUFF_TYPE).or(r.buff_type),
                INIT_SET_HIDDEN => r.hidden |= flag(P_IS_HIDDEN),
                INIT_SET_PASSIVE => r.passive |= flag(P_IS_PASSIVE),
                INIT_SET_DURATION => {
                    r.duration_ms = time(P_DURATION).or(r.duration_ms);
                    r.hidden |= flag(P_IS_HIDDEN);
                }
                INIT_SET_STACK_LIMIT => r.max_stacks = int(P_MAX_STACK_COUNT).or(r.max_stacks),
                INIT_SET_TICK_RATE => r.tick_ms = time(P_INTERVAL).or(r.tick_ms),
                INIT_SET_NAME => {
                    r.name = text(54).map(|s| strip_text(&s)).or(r.name);
                    r.name_id = r.name_id.or(int(P_STRING_ID));
                }
                INIT_SET_DESCRIPTION => {
                    r.description_id = r.description_id.or(int(P_STRING_ID));
                }
                INIT_SET_ICON => r.icon = text(P_ICON).or(r.icon.take()),
                INIT_SET_TAGS => r.tags.extend(known::tag_set(init)),
                INIT_SET_EFFECT_PROCS => {
                    for f in init {
                        if f.id & 0xffff_ffff == EFFECT_PROCS_LIST
                            && let Value::Map(m) = &f.value
                        {
                            for (_, v) in m {
                                if let Value::List(items) = v {
                                    r.procs.extend(items.iter().filter_map(|x| match x {
                                        Value::Ref(id) | Value::Ref2(id) => Some(*id),
                                        _ => None,
                                    }));
                                }
                            }
                        }
                    }
                }
                INIT_SET_PERSIST_AT_ZERO => r.persist_at_zero = true,
                INIT_SET_CHARGES => {
                    r.charges = Some((
                        int(P_INITIAL_CHARGES).unwrap_or(0),
                        int(P_MAX_CHARGES).unwrap_or(0),
                    ))
                }
                _ => {}
            }
        }
        let mut s = sub_effect(sub);
        s.hydra = hydra;
        r.subs.push(s);
    }
    r
}

/// The designers' `<text>…</text>` markup around a name, taken off.
fn strip_text(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix("<text>").unwrap_or(s);
    let s = s.split("</text>").next().unwrap_or(s);
    s.trim().to_string()
}

/// The effect number (`/<level>/<n>`) a record's name ends in.
pub fn number_of(name: &str) -> Option<i64> {
    name.rsplit('/').next()?.parse().ok()
}

/// An effect another effect calls (`effAction_CallEffect`): which effect
/// number of the same ability, and whether it goes to the caster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub effect: i64,
    pub to_caster: bool,
}

impl Call {
    pub fn of(sub: &SubEffect, action: &Action) -> Option<Call> {
        if action.kind != known::ACTION_CALL_EFFECT {
            return None;
        }
        let effect = action.int(P_EFFECT_NUMBER)?;
        let to_caster = action.int(P_TO_ACTOR) == Some(ACTOR_CASTER)
            || (action.int(P_TO_ACTOR).is_none() && sub.filters.contains(&FILTER_CASTER));
        Some(Call { effect, to_caster })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn map(entries: Vec<(i64, Value)>) -> Value {
        Value::Map(
            entries
                .into_iter()
                .map(|(k, v)| (Value::Enum(k), v))
                .collect(),
        )
    }

    /// One initializer, as the decoder lays it out: its fields flat in the
    /// initializer list.
    fn init(kind: i64, maps: Vec<(u64, Value)>) -> Vec<Value> {
        let mut fields = vec![f(INITIALIZER_NAME, Value::Enum(kind))];
        for (id, v) in maps {
            fields.push(f(id, v));
        }
        vec![Value::Object(fields)]
    }

    fn trauma() -> Vec<Field> {
        let mut inits = vec![];
        inits.extend(init(
            INIT_SET_NAME,
            vec![
                (
                    known::STRING_PARAMS,
                    map(vec![(54, Value::Str("<text>Trauma</text>".into()))]),
                ),
                (known::INT_PARAMS, map(vec![(P_STRING_ID, Value::Int(77))])),
            ],
        ));
        inits.extend(init(
            INIT_SET_ICON,
            vec![(
                known::STRING_PARAMS,
                map(vec![(P_ICON, Value::Str("trauma".into()))]),
            )],
        ));
        inits.extend(init(
            INIT_SET_DURATION,
            vec![(TIME_PARAMS, map(vec![(P_DURATION, Value::Time(6000))]))],
        ));
        inits.extend(init(
            INIT_SET_STACK_LIMIT,
            vec![(
                known::INT_PARAMS,
                map(vec![(P_MAX_STACK_COUNT, Value::Int(1))]),
            )],
        ));
        inits.extend(init(
            INIT_SET_TYPE,
            vec![(known::INT_PARAMS, map(vec![(P_BUFF_TYPE, Value::Int(3))]))],
        ));
        let stat = Value::Object(vec![
            f(known::ACTION_TYPE, Value::Enum(known::ACTION_STAT_MODIFIER)),
            f(
                known::INT_PARAMS,
                map(vec![(known::PARAM_STAT_ID, Value::Int(44))]),
            ),
            f(
                known::FLOAT_PARAMS,
                map(vec![(known::PARAM_AMOUNT, Value::Float(-0.2))]),
            ),
        ]);
        let subs = vec![
            // Sub-effect 0: the initializers.
            Value::Object(vec![
                f(known::ACTIONS, Value::List(vec![])),
                f(INITIALIZERS, Value::List(inits)),
            ]),
            // Sub-effect 1: the stat modifier, on apply.
            Value::Object(vec![
                f(known::ACTIONS, Value::List(vec![stat])),
                f(
                    known::EFF_TRIGGERS,
                    Value::List(vec![Value::Object(vec![f(
                        known::EFF_TRIGGER_NAME,
                        Value::Enum(TRIGGER_ON_APPLY),
                    )])]),
                ),
            ]),
        ];
        vec![f(SUB_EFFECTS, Value::List(subs))]
    }

    /// Every combat flag WP-1.5 decodes, on an ability record and on an
    /// effect record, laid out as the install holds them: top-level fields
    /// of each record (`combat_flags_probe` found every one at the top).
    #[test]
    fn gom_combat_flags_and_stack_limit_decode() {
        use crate::gom::fields::Fields;
        // Backstab's ability record: two timers, its own and one it shares
        // with Lethal Strike, Back Blast and Point Blank Shot.
        let own = 0xe000_0000_0000_0001;
        let shared = 0xe000_c914_d010_db85;
        let ability = Fields {
            header_ids: vec![],
            class: 64,
            fields: vec![
                f(0x4000_0027_a21e_57ff, Value::Bool(true)),
                f(0x4000_0041_c8b3_1e21, Value::Bool(true)),
                f(0x4000_0040_ec7a_b6c6, Value::Bool(true)),
                f(0x4000_004c_bb27_9988, Value::Bool(true)),
                f(0x4000_0041_f90f_5611, Value::Bool(true)),
                f(0x4000_0001_97d6_d791, Value::Bool(true)),
                f(0x4000_0044_bbf3_b15d, Value::Bool(true)),
                f(0x4000_0000_3d2e_4222, Value::Float(270.0)),
                f(0x4000_0003_a372_5986, Value::Float(-90.0)),
                f(0x4000_004e_41cd_db6c, Value::Float(8.0)),
                f(0x4000_0009_ae2f_555c, Value::Ref(own)),
                f(
                    0x4000_0009_ae2f_555d,
                    Value::List(vec![Value::Ref(own), Value::Ref(shared)]),
                ),
            ],
        };
        let a = known::Ability::from_fields(&ability);
        assert!(a.ignore_alacrity);
        assert!(a.can_cast_while_moving);
        assert!(a.requires_grounded_caster);
        assert!(a.useable_while_stunned);
        assert!(a.useable_while_silenced);
        assert!(a.breaks_stealth);
        assert!(a.has_shared_cooldown);
        assert_eq!(a.target_arc_degrees, Some(270.0));
        assert_eq!(a.target_arc_offset_degrees, Some(-90.0));
        assert_eq!(a.ground_reticule_radius_metres, Some(8.0));
        assert_eq!(a.self_id, Some(own));
        assert_eq!(a.cooldown_timer_specs, vec![own, shared]);
        // A record that sets none of them reads as all off.
        let bare = known::Ability::from_fields(&Fields {
            header_ids: vec![],
            class: 64,
            fields: vec![],
        });
        assert!(!bare.ignore_alacrity && !bare.breaks_stealth && !bare.useable_while_stunned);
        assert_eq!(bare.target_arc_degrees, None);

        // An effect record: the stack-limit fields beside its initializers.
        let mut fields = trauma();
        fields.extend([
            f(EFF_IGNORE_ALACRITY, Value::Bool(true)),
            f(EFF_STACK_LIMIT, Value::Int(5)),
            f(EFF_STACK_LIMIT_IS_BY_CASTER, Value::Bool(true)),
            f(EFF_STACK_LIMIT_IS_BY_TAG, Value::Bool(true)),
            f(
                EFF_STACK_LIMIT_RELEVANT_TAGS,
                Value::Map(vec![
                    (Value::Int(4_919_071_148_768_030_210), Value::Bool(true)),
                    (Value::Int(-8_464_778_859_468_429_058), Value::Bool(true)),
                ]),
            ),
            f(EFF_STACK_LIMIT_IS_MULTI_TARGET, Value::Bool(true)),
        ]);
        let r = record(&fields);
        assert!(r.ignore_alacrity);
        assert!(r.stack_by_caster && r.stack_by_tag && r.stack_multi_target);
        assert_eq!(
            r.stack_tags,
            vec![4_919_071_148_768_030_210, -8_464_778_859_468_429_058]
        );
        // The `SetStackLimit` initializer (1) wins over the field (5).
        assert_eq!(r.max_stacks, Some(1));
        // Without the initializer, the field gives the limit.
        let plain = record(&[f(EFF_STACK_LIMIT, Value::Int(5))]);
        assert_eq!(plain.max_stacks, Some(5));
        assert!(!plain.stack_by_caster && !plain.ignore_alacrity);

        // A knockback's knockdown, as the action holds it (int 47).
        let push = Action {
            kind: ACTION_BALLISTIC_IMPULSE,
            ints: vec![(P_KNOCKDOWN, 2)],
            floats: vec![(P_MOMENTUM, 1.5)],
            ..Action::default()
        };
        assert_eq!(push.int(P_KNOCKDOWN), Some(2));

        // Damage type, threat percent and a threat drop, from the actions.
        let action = |kind: i64, ints: Vec<(i64, Value)>, floats: Vec<(i64, Value)>| {
            Value::Object(vec![
                f(known::ACTION_TYPE, Value::Enum(kind)),
                f(known::INT_PARAMS, map(ints)),
                f(known::FLOAT_PARAMS, map(floats)),
            ])
        };
        let program = vec![f(
            known::EFFECTS,
            Value::List(vec![Value::Object(vec![f(
                known::ACTIONS,
                Value::List(vec![
                    action(
                        known::ACTION_THREAT,
                        vec![],
                        vec![(known::PARAM_MULTIPLIER, Value::Float(-0.99))],
                    ),
                    action(
                        known::ACTION_DAMAGE,
                        vec![(known::PARAM_DAMAGE_TYPE, Value::Int(known::DAMAGE_INTERNAL))],
                        vec![(known::PARAM_THREAT_PERCENT, Value::Float(0.5))],
                    ),
                ]),
            )])]),
        )];
        let meta = known::effect_meta(&program);
        assert_eq!(meta.damage_type, Some(known::DAMAGE_INTERNAL));
        assert_eq!(meta.threat_percent, Some(0.5));
        assert_eq!(meta.threat_change, Some((0.0, -0.99)));
    }

    #[test]
    fn reads_a_debuffs_initializers_and_its_stat_modifier() {
        let r = record(&trauma());
        assert_eq!(r.name.as_deref(), Some("Trauma"));
        assert_eq!(r.name_id, Some(77));
        assert_eq!(r.icon.as_deref(), Some("trauma"));
        assert_eq!(r.duration_ms, Some(6000));
        assert_eq!(r.max_stacks, Some(1));
        assert_eq!(r.buff_type, Some(BUFF_NEGATIVE));
        assert!(r.lasts());
        assert_eq!(r.subs.len(), 2);
        assert_eq!(r.subs[1].triggers, vec![TRIGGER_ON_APPLY]);
        let (_, stat) = r.actions().next().unwrap();
        assert_eq!(stat.int(known::PARAM_STAT_ID), Some(44));
        assert_eq!(stat.float(known::PARAM_AMOUNT), Some(-0.2));
    }

    #[test]
    fn postfix_logic_keys_and_range_bounds_decode() {
        let conditions = Value::Map(vec![
            (
                Value::Ref(11),
                Value::Object(vec![
                    f(CONDITION_NAME, Value::Enum(COND_HAS_ABILITY)),
                    f(
                        known::INT_PARAMS,
                        map(vec![(P_ABILITY_SPEC, Value::Int(7))]),
                    ),
                ]),
            ),
            (
                Value::Ref(12),
                Value::Object(vec![
                    f(CONDITION_NAME, Value::Enum(COND_IN_RANGE)),
                    f(
                        known::FLOAT_PARAMS,
                        map(vec![(P_MAX, Value::Float(2.0)), (P_MIN, Value::Float(1.0))]),
                    ),
                    f(known::INT_PARAMS, map(vec![(P_RANGE_TYPE, Value::Int(1))])),
                ]),
            ),
        ]);
        let logic = Value::List(vec![
            Value::Object(vec![f(LOGIC_OPERAND, Value::Ref(11))]),
            Value::Object(vec![f(LOGIC_OPERAND, Value::Ref(12))]),
            Value::Object(vec![f(LOGIC_OPERATOR, Value::Enum(LOGIC_OR))]),
        ]);
        let sub = Value::Object(vec![
            f(CONDITIONS, conditions),
            f(LOGIC, logic),
            f(known::ACTIONS, Value::List(vec![])),
        ]);
        let r = record(&[f(SUB_EFFECTS, Value::List(vec![sub]))]);
        assert_eq!(
            r.subs[0].logic,
            vec![Logic::Condition(11), Logic::Condition(12), Logic::Or]
        );
        let range = r.subs[0]
            .checks
            .iter()
            .find(|c| c.kind == COND_IN_RANGE)
            .unwrap();
        assert_eq!(range.key, 12);
        assert_eq!(range.max, Some(2.0));
        assert_eq!(range.min, Some(1.0));
        assert_eq!(range.range_type, Some(1));
    }

    #[test]
    fn a_call_names_its_effect_and_whom_it_goes_to() {
        let call = Action {
            kind: known::ACTION_CALL_EFFECT,
            ints: vec![(P_EFFECT_NUMBER, 2), (P_TO_ACTOR, ACTOR_TARGET)],
            ..Action::default()
        };
        let sub = SubEffect::default();
        assert_eq!(
            Call::of(&sub, &call),
            Some(Call {
                effect: 2,
                to_caster: false
            })
        );
        assert_eq!(number_of("abl.jedi_knight.slash/15/2"), Some(2));
    }

    /// A trigger narrowed to criticals names only `effResultCrit`; one
    /// whose outcome list also names hits (Rebuke's) takes any outcome.
    #[test]
    fn only_a_crit_only_outcome_list_is_critical() {
        let trigger = |results: Vec<i64>| {
            Value::Object(vec![
                f(
                    known::EFF_TRIGGER_NAME,
                    Value::Enum(TRIGGER_ON_DAMAGE_TAKEN),
                ),
                f(
                    0x4000_0000_0000_0000 | RESULT_LISTS,
                    map(vec![(
                        1,
                        Value::List(results.into_iter().map(Value::Int).collect()),
                    )]),
                ),
            ])
        };
        let mut out = vec![];
        triggers_in(&trigger(vec![RESULT_CRIT]), &mut out);
        triggers_in(&trigger(vec![1, 32, 63, 31, 53, 3]), &mut out);
        triggers_in(&trigger(vec![31, 53]), &mut out);
        assert!(out[0].on_critical);
        assert!(!out[1].on_critical && !out[1].on_avoided);
        assert!(out[2].on_avoided);
    }
}
