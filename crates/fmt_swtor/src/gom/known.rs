//! Field ids whose meaning has been worked out, with our own names.
//!
//! How each was found: an ability's tooltip facts (cooldown, cost, range)
//! looked up by hand on Jedipedia's database for four Jedi abilities, whose
//! Global IDs equal the object ids decoded here, then matched to the
//! decoded fields holding exactly those numbers, and checked across all
//! 131,061 abilities in the 32-bit client for consistent types and
//! plausible values. Nothing from Jedipedia is copied; only which field
//! holds which kind of number.

use std::collections::BTreeMap;

use super::fields::{Field, Fields, Value};

/// (field id, our name, what it holds)
pub const ABILITY_FIELDS: &[(u64, &str, &str)] = &[
    (
        0x4000_0000_3d2e_41fe,
        "global_cooldown",
        "seconds (float); negative falls back to effGCD",
    ),
    (0x4000_0000_3d2e_41ff, "cooldown", "seconds (float)"),
    (
        0x4000_0000_3d2e_41ef,
        "is_passive",
        "bool: a passive, never pressed (swtor-dx12-emu GomFields ablIsPassive)",
    ),
    (0x4000_0000_3d2e_4219, "casting_time", "seconds (float)"),
    (0x4000_0000_3d2e_421a, "channeling_time", "seconds (float)"),
    (0x4000_0000_3d2e_421c, "force_cost", "Force points (float)"),
    (
        0x4000_0000_3d2e_421d,
        "energy_cost",
        "energy, the Trooper's and the Smuggler's resource, out of 100 (float; `ablEnergyCost`)",
    ),
    (
        0x4000_0000_3d2e_421e,
        "action_point_cost",
        "Focus / Rage points (float)",
    ),
    (
        0x4000_0000_3d2e_421f,
        "min_range",
        "in units of 10 metres (float)",
    ),
    (
        0x4000_0000_3d2e_4220,
        "max_range",
        "in units of 10 metres (float): 0.4 is 4 m, 3.0 is 30 m",
    ),
    (
        0x4000_0000_3d2e_4226,
        "target_rule",
        "target rule enum (0 self/untargeted, 2 enemy, 3 friendly, 9 ground AoE, 11 self-movement, 16 special, 21 persistent AoE)",
    ),
    (
        0x4000_0000_3d2e_4227,
        "combat_mode",
        "weapon/combat mode enum",
    ),
    (
        0x4000_0000_3d2e_41fd,
        "animation",
        "its icon, a file name in /resources/gfx/icons/ (ablIconSpec); the motions file binds animations by it",
    ),
    (
        0x4000_0000_968a_dca4,
        "effect_visual",
        "its visual effect object, `epp.*` (string)",
    ),
    (
        0x4000_0009_ae2f_555c,
        "self",
        "the ability's own id (reference)",
    ),
    (
        0x4000_0009_ae2f_555d,
        "cooldown_timer_specs",
        "shared cooldown timer ids (list of refs)",
    ),
    (
        0x4000_000a_1d6b_4918,
        "effect_ids",
        "effect prototype ids (list of refs)",
    ),
    (
        0x4000_000c_ec9e_b588,
        "root_effect",
        "root effect prototype id (reference)",
    ),
    (
        0x4000_0000_2efd_c39f,
        "rank",
        "matches the second number of a variant's name suffix (`/22/7`)",
    ),
    (
        0x4000_0043_e625_f520,
        "charges_initial",
        "charges it starts with (int; Force Leap 1, Scamper 2; none: 0)",
    ),
    (
        0x4000_0043_e625_f521,
        "charges_max",
        "the most charges it holds (int; Scamper 2, Force Clarity 4)",
    ),
    (
        0x4000_0043_e625_f522,
        "charge_recharge",
        "seconds a charge takes to come back when not its cooldown (int; Shoulder Cannon 15)",
    ),
    (
        0x4000_0027_a21e_57ff,
        "ignore_alacrity",
        "bool: alacrity does not shorten its cast, channel, global cooldown or cooldown (ablIgnoreAlacrity)",
    ),
    (
        0x4000_0041_c8b3_1e21,
        "can_cast_while_moving",
        "bool: its cast or channel goes on while its user moves (ablCanCastWhileMoving)",
    ),
    (
        0x4000_0040_ec7a_b6c6,
        "requires_grounded_caster",
        "bool: its user must stand on the ground, not fall or leap (ablRequiresGroundedCaster)",
    ),
    (
        0x4000_004c_bb27_9988,
        "useable_while_stunned",
        "bool: it can be used while its user is stunned (ablUseableWhileStunned)",
    ),
    (
        0x4000_0041_f90f_5611,
        "useable_while_silenced",
        "bool: it can be used while its user is silenced (ablUseableWhileSilenced)",
    ),
    (
        0x4000_001c_c2be_3ef5,
        "modal_group",
        "int: abilities with the same value are toggles, and only one of them is on at a time (ablModalGroup; every Guard shares one, every mount another)",
    ),
    (
        0x4000_0001_97d6_d791,
        "breaks_stealth",
        "bool: using it ends its user's stealth (ablBreaksStealth)",
    ),
    (
        0x4000_0001_1d6e_804c,
        "line_of_sight_checked",
        "bool: its target must be in its user's line of sight (ablIsLineOfSightChecked)",
    ),
    (
        0x4000_000b_733b_dcf7,
        "uses_spell_pushback",
        "bool: damage taken while it is cast pushes the cast back (ablUsesSpellPushback)",
    ),
    (
        0x4000_0044_bbf3_b15d,
        "has_shared_cooldown",
        "bool: its cooldown timers include one other abilities also list (ablHasSharedCooldown)",
    ),
    (
        0x4000_0000_3d2e_4222,
        "target_arc",
        "degrees (float, 3 to 360): how wide an arc in front of its user the target must stand in (ablTargetArc)",
    ),
    (
        0x4000_0003_a372_5986,
        "target_arc_offset",
        "degrees (float, -180 to 180): how far the arc turns from its user's facing (ablTargetArcOffset)",
    ),
    (
        0x4000_004e_41cd_db6c,
        "ground_target_reticule_radius",
        "metres (float): the radius of the circle shown while aiming it at the ground (ablGroundTargetReticuleRadius)",
    ),
];

/// A field's name, if known.
pub fn name(id: u64) -> Option<&'static str> {
    ABILITY_FIELDS
        .iter()
        .find(|(i, _, _)| *i == id)
        .map(|(_, n, _)| *n)
}

/// An ability's combat numbers, from its decoded fields. Missing means the
/// ability doesn't have one (no cooldown, free, no range limit).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ability {
    pub cooldown_seconds: Option<f32>,
    pub global_cooldown_seconds: Option<f32>,
    pub casting_seconds: Option<f32>,
    pub channeling_seconds: Option<f32>,
    pub force_cost: Option<f32>,
    /// Energy, out of a pool of 100 (Stockstrike costs 15).
    pub energy_cost: Option<f32>,
    /// A passive: it is never pressed.
    pub passive: bool,
    pub action_point_cost: Option<f32>,
    pub min_range_metres: Option<f32>,
    pub max_range_metres: Option<f32>,
    pub target_rule: Option<i64>,
    pub combat_mode: Option<i64>,
    /// The field named `animation` here is the client's `ablIconSpec`: the
    /// ability's icon, `/resources/gfx/icons/<value>.dds`. Abilities that
    /// share an icon share a motion, so the motions file binds animations
    /// by this name too.
    pub animation: Option<String>,
    pub effect_ids: Vec<u64>,
    pub root_effect: Option<u64>,
    /// Its cooldown timers (`ablCooldownTimerSpecs`). Using it starts every
    /// one of them, and it is not ready while any of them runs. Most
    /// abilities list only their own id; an ability with
    /// [`Ability::has_shared_cooldown`] also lists a timer id that other
    /// abilities list too (Shiv and Veiled Strike share one).
    pub cooldown_timer_specs: Vec<u64>,
    /// Its own record id (the field named `self`).
    pub self_id: Option<u64>,
    /// Charges it starts with and holds at most, and the seconds one takes
    /// to come back when that is not its cooldown.
    pub charges_initial: Option<i64>,
    pub charges_max: Option<i64>,
    pub charge_recharge_seconds: Option<i64>,
    /// Alacrity does not shorten its cast, channel, global cooldown or
    /// cooldown (`ablIgnoreAlacrity`).
    pub ignore_alacrity: bool,
    /// Its cast or channel goes on while its user moves
    /// (`ablCanCastWhileMoving`).
    pub can_cast_while_moving: bool,
    /// Its user must stand on the ground (`ablRequiresGroundedCaster`).
    pub requires_grounded_caster: bool,
    /// It can be used while its user is stunned (`ablUseableWhileStunned`).
    pub useable_while_stunned: bool,
    /// It can be used while its user is silenced
    /// (`ablUseableWhileSilenced`).
    pub useable_while_silenced: bool,
    /// Using it ends its user's stealth (`ablBreaksStealth`).
    pub breaks_stealth: bool,
    /// Abilities with the same group are toggles, and only one of them is
    /// on at a time (`ablModalGroup`).
    pub modal_group: Option<i64>,
    /// Its target must be in its user's line of sight
    /// (`ablIsLineOfSightChecked`).
    pub line_of_sight_checked: bool,
    /// Damage its user takes while casting it pushes the cast back
    /// (`ablUsesSpellPushback`). The install sets it on 65 player casts,
    /// Disturbance and Snipe among them, and on no player channel.
    pub uses_spell_pushback: bool,
    /// One of its cooldown timers is shared with other abilities
    /// (`ablHasSharedCooldown`). The shared timers are the entries of
    /// [`Ability::cooldown_timer_specs`] other than the ability's own id.
    pub has_shared_cooldown: bool,
    /// How wide an arc in front of its user its target must stand in, in
    /// degrees (`ablTargetArc`). The install holds values from 3 to 360.
    pub target_arc_degrees: Option<f32>,
    /// How far that arc is turned from its user's facing, in degrees
    /// (`ablTargetArcOffset`). Only 12 abilities set it.
    pub target_arc_offset_degrees: Option<f32>,
    /// The radius of the ground circle shown while it is aimed, in metres
    /// (`ablGroundTargetReticuleRadius`).
    pub ground_reticule_radius_metres: Option<f32>,
}

fn ref_id(v: &Value) -> Option<u64> {
    match v {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        Value::Int(id) if *id > 0 => Some(*id as u64),
        _ => None,
    }
}

fn ref_list(v: &Value) -> Vec<u64> {
    match v {
        Value::List(items) => items.iter().filter_map(ref_id).collect(),
        _ => vec![],
    }
}

impl Ability {
    pub fn from_fields(f: &Fields) -> Self {
        let mut a = Ability::default();
        for field in &f.fields {
            match (name(field.id), &field.value) {
                (Some("cooldown"), Value::Float(v)) => a.cooldown_seconds = Some(*v),
                (Some("global_cooldown"), Value::Float(v)) => a.global_cooldown_seconds = Some(*v),
                (Some("casting_time"), Value::Float(v)) => a.casting_seconds = Some(*v),
                (Some("channeling_time"), Value::Float(v)) => a.channeling_seconds = Some(*v),
                (Some("force_cost"), Value::Float(v)) => a.force_cost = Some(*v),
                (Some("energy_cost"), Value::Float(v)) => a.energy_cost = Some(*v),
                (Some("is_passive"), Value::Bool(v)) => a.passive = *v,
                (Some("action_point_cost"), Value::Float(v)) => a.action_point_cost = Some(*v),
                (Some("min_range"), Value::Float(v)) => a.min_range_metres = Some(*v * 10.0),
                (Some("max_range"), Value::Float(v)) => a.max_range_metres = Some(*v * 10.0),
                (Some("target_rule"), Value::Enum(v) | Value::Int(v)) => a.target_rule = Some(*v),
                (Some("combat_mode"), Value::Enum(v) | Value::Int(v)) => a.combat_mode = Some(*v),
                (Some("animation"), Value::Str(s)) => a.animation = Some(s.clone()),
                (Some("effect_ids"), v) => a.effect_ids = ref_list(v),
                (Some("root_effect"), v) => a.root_effect = ref_id(v),
                (Some("cooldown_timer_specs"), v) => a.cooldown_timer_specs = ref_list(v),
                (Some("self"), v) => a.self_id = ref_id(v),
                (Some("charges_initial"), Value::Int(v)) => a.charges_initial = Some(*v),
                (Some("charges_max"), Value::Int(v)) => a.charges_max = Some(*v),
                (Some("charge_recharge"), Value::Int(v)) => a.charge_recharge_seconds = Some(*v),
                (Some("ignore_alacrity"), Value::Bool(v)) => a.ignore_alacrity = *v,
                (Some("can_cast_while_moving"), Value::Bool(v)) => a.can_cast_while_moving = *v,
                (Some("requires_grounded_caster"), Value::Bool(v)) => {
                    a.requires_grounded_caster = *v
                }
                (Some("useable_while_stunned"), Value::Bool(v)) => a.useable_while_stunned = *v,
                (Some("useable_while_silenced"), Value::Bool(v)) => a.useable_while_silenced = *v,
                (Some("breaks_stealth"), Value::Bool(v)) => a.breaks_stealth = *v,
                (Some("modal_group"), Value::Int(v) | Value::Enum(v)) if *v != 0 => {
                    a.modal_group = Some(*v)
                }
                (Some("line_of_sight_checked"), Value::Bool(v)) => a.line_of_sight_checked = *v,
                (Some("uses_spell_pushback"), Value::Bool(v)) => a.uses_spell_pushback = *v,
                (Some("has_shared_cooldown"), Value::Bool(v)) => a.has_shared_cooldown = *v,
                (Some("target_arc"), Value::Float(v)) => a.target_arc_degrees = Some(*v),
                (Some("target_arc_offset"), Value::Float(v)) => {
                    a.target_arc_offset_degrees = Some(*v)
                }
                (Some("ground_target_reticule_radius"), Value::Float(v)) => {
                    a.ground_reticule_radius_metres = Some(*v)
                }
                _ => {}
            }
        }
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gom::fields::Field;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 4, value }
    }

    #[test]
    fn reads_an_abilitys_numbers() {
        let fields = Fields {
            header_ids: vec![],
            class: 64,
            fields: vec![
                f(0x4000_0000_3d2e_41ff, Value::Float(12.0)),
                f(0x4000_0000_3d2e_421c, Value::Float(20.0)),
                f(0x4000_0000_3d2e_4220, Value::Float(0.5)),
                f(0x4000_0000_3d2e_41fd, Value::Str("swing".into())),
                f(0x4000_0001_1d6e_804c, Value::Bool(true)),
                f(0x4000_0000_0000_0001, Value::Int(9)),
            ],
        };
        let a = Ability::from_fields(&fields);
        assert_eq!(a.cooldown_seconds, Some(12.0));
        assert_eq!(a.force_cost, Some(20.0));
        assert_eq!(a.action_point_cost, None);
        assert_eq!(a.max_range_metres, Some(5.0));
        assert_eq!(a.animation.as_deref(), Some("swing"));
        assert!(a.line_of_sight_checked);
    }
}

// --- Effects: what an ability does -------------------------------------
//
// An ability's rank objects (`abl.<...>/<level>/<rank>`) hold its effects
// as a small program: a list of effects (`EFFECTS`), each with lists of
// actions (`ACTIONS`). An action has a type (`ACTION_TYPE`) and three
// parameter maps, keyed by small numbers: strings, integers and floats.
// Conditions (named, such as `InRange`) choose which actions run.
//
// Found on Blade Storm: Jedipedia's page lists its damage effect's
// parameters (two branches); each number is exactly one float parameter of
// one action of type 91 here, in both branches.

pub const EFFECTS: u64 = 0x4000_0004_e251_d1b2;
pub const ACTIONS: u64 = 0x4000_0004_e251_d1bb;
pub const ACTION_TYPE: u64 = 0x4000_0004_e251_d1cc;
pub const STRING_PARAMS: u64 = 0x4000_0004_e251_d1d4;
pub const INT_PARAMS: u64 = 0x4000_0004_e251_d1d5;
pub const FLOAT_PARAMS: u64 = 0x4000_0004_e251_d1d6;

/// Effect prototype fields.
pub const EFF_DURATION: u64 = 0x4000_0000_2f5d_7053;
pub const EFF_TICK_INTERVAL: u64 = 0x4000_0000_2f5d_7055;
pub const EFF_MAX_CHARGES: u64 = 0x4000_0000_2f5d_7057;
pub const EFF_SLOT_TYPE: u64 = 0x4000_0000_395b_948e;
pub const EFF_GCD: u64 = 0x4000_0006_f87f_166a;
pub const EFF_CONDITIONS: u64 = 0x4000_0040_f104_0f75;
pub const EFF_TARGET_FILTERS: u64 = 0x4000_0004_e251_d1c1;
pub const EFF_TARGET_FILTER_NAME: u64 = 0x4000_0004_e251_d1cf;
pub const EFF_TRIGGERS: u64 = 0x4000_0004_e251_d1c3;
pub const EFF_TRIGGER_NAME: u64 = 0x4000_0004_e251_d1ce;

/// Target filter kinds in `EFF_TARGET_FILTER_NAME`.
pub const FILTER_SPHERE: i64 = 3;
pub const FILTER_CONE: i64 = 5;

/// Action types.
pub const ACTION_STAT_MODIFIER: i64 = 2;
pub const ACTION_PLAY_APPEARANCE: i64 = 3;
pub const ACTION_CALL_EFFECT: i64 = 5;
/// Plays an effect script on a body: string parameter
/// [`PARAM_APPEARANCE_SCRIPT`] names the `epp.…` record. A script whose name
/// ends in `_reaction` is the target's flinch; the others are the caster's
/// own motion (as swtor-dx12-emu's `AttackRuleResolution.kt` reads them).
pub const ACTION_APPEARANCE: i64 = 3;
/// The string parameter of an appearance action that names its script.
pub const PARAM_APPEARANCE_SCRIPT: i64 = 8;
pub const ACTION_STUN: i64 = 6;
pub const ACTION_WEAPON_DAMAGE: i64 = 8;
pub const ACTION_THREAT: i64 = 11;
pub const ACTION_HEAL: i64 = 12;
pub const ACTION_ACTION_POINT_GAIN: i64 = 14;
pub const ACTION_MOVEMENT_SPEED: i64 = 16;
pub const ACTION_BECOME_STEALTHED: i64 = 29;
/// `effAction_AbsorbDamage`: a shield that soaks damage; float 5 holds
/// its amount (swtor-dx12-emu `SelfAbilityRules.kt`).
pub const ACTION_ABSORB_DAMAGE: i64 = 30;
/// `effAction_TeleportToTarget` and `effAction_BallisticToTarget`: the
/// caster goes to its target (swtor-dx12-emu GomEnums names).
pub const ACTION_TELEPORT_TO_TARGET: i64 = 20;
/// `effAction_RestoreForce` and `effAction_RestoreEnergy`: float 3 is the
/// amount (Recharge Cells restores 30 energy).
pub const ACTION_RESTORE_FORCE: i64 = 22;
pub const ACTION_RESTORE_ENERGY: i64 = 70;
/// `effAction_RegenHealth`: float 108 is the share of maximum health each
/// tick restores (Introspection: 0.07).
pub const ACTION_REGEN_HEALTH: i64 = 33;
pub const PARAM_REGEN_SHARE: i64 = 108;
/// `effAction_BallisticToCaster`: the target is pulled to the caster
/// (Harpoon).
pub const ACTION_BALLISTIC_TO_CASTER: i64 = 36;
/// Forces the target to attack the caster while its effect lasts: the
/// taunts (Jedi Knight and Sith Warrior Taunt carry it in a 6 s effect).
pub const ACTION_TAUNT: i64 = 106;
/// `effAction_AbilityInterrupt`: breaks the target's cast (an interrupt).
pub const ACTION_ABILITY_INTERRUPT: i64 = 25;
pub const ACTION_BALLISTIC_TO_TARGET: i64 = 51;
/// The stats a stat modifier (action 2, int 6) names, from swtor-dx12-emu's
/// `PlayerMitigation.kt`: kinetic, energy, elemental and internal damage
/// reduction, then melee and ranged defence.
pub const STAT_KINETIC_REDUCTION: i64 = 21;
pub const STAT_ENERGY_REDUCTION: i64 = 22;
pub const STAT_ELEMENTAL_REDUCTION: i64 = 23;
pub const STAT_INTERNAL_REDUCTION: i64 = 24;
pub const STAT_MELEE_DEFENCE: i64 = 115;
pub const STAT_RANGED_DEFENCE: i64 = 121;
pub const ACTION_DAMAGE: i64 = 91;

/// Action and target-filter parameter keys.
pub const PARAM_AMOUNT: i64 = 3;
pub const PARAM_MULTIPLIER: i64 = 5;
pub const PARAM_STAT_ID: i64 = 6;
pub const PARAM_APPEARANCE: i64 = 8;
pub const PARAM_CALL_EFFECT_INDEX: i64 = 15;
pub const PARAM_STANDARD_HEALTH_MAX: i64 = 20;
pub const PARAM_STANDARD_HEALTH_MIN: i64 = 21;
pub const PARAM_SPHERE_RADIUS: i64 = 32;
pub const PARAM_TARGET_CAP: i64 = 42;
pub const PARAM_AMOUNT_MODIFIER: i64 = 46;
pub const PARAM_CONE_RANGE: i64 = 63;
pub const PARAM_CONE_ARC: i64 = 70;
pub const PARAM_SPELL_TYPE: i64 = 129;
pub const PARAM_COEFFICIENT: i64 = 136;
/// The share of a damage action's damage that the attacker heals for
/// (`HealthStealPercentage`): 0.5 is half the damage dealt.
pub const PARAM_HEALTH_STEAL: i64 = 257;

/// Client damage class from `PARAM_SPELL_TYPE` (int 129) and the action kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpellType {
    #[default]
    None,
    Tech,
    Force,
}

/// Maps a damage action's `PARAM_SPELL_TYPE` (int 129) and action kind to its
/// client spell class. Action 91 (percent/standard-health damage) presents as
/// Tech unless it carries Force (3).
pub fn spell_type_of_damage(damage_type: i64, action_kind: i64) -> SpellType {
    if damage_type == 3 {
        SpellType::Force
    } else if action_kind == ACTION_DAMAGE || damage_type == 2 {
        SpellType::Tech
    } else {
        SpellType::None
    }
}

/// Area-of-effect shape decoded from a sub-effect's target filters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AreaShape {
    Sphere {
        radius_metres: f32,
        max_targets: u32,
    },
    Cone {
        range_metres: f32,
        arc_degrees: f32,
        max_targets: u32,
    },
}

/// One direct-damage action's numbers, as SWTOR's damage formula takes
/// them (see `sim::resolve::ability_damage`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Damage {
    /// Scales the attacker's bonus damage.
    pub coefficient: f32,
    /// The share of "standard health" (a per-level table) dealt, min and max.
    pub standard_health_min: f32,
    pub standard_health_max: f32,
    /// Added to 1 and multiplied in.
    pub amount_modifier: f32,
    /// The share of the damage dealt that its attacker heals for, as a
    /// fraction (`HealthStealPercentage`: 0.5 is half the damage dealt).
    pub health_steal: f32,
}

fn field(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

/// One action in an ability's effect program: the type it runs as, the four
/// numbers a damage or healing action carries, and every float parameter it
/// has, by key.
///
/// The four are the same for healing as for damage (a heal has no amount
/// modifier in the game's formula, so it is read and left unused). The rest
/// are kept so a probe can show what a tick interval or a duration is
/// called without the reader having to know yet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Action {
    pub kind: i64,
    pub damage: Damage,
    /// Every float parameter, by its key, in the order the record holds them.
    pub floats: Vec<(i64, f32)>,
    /// Every integer or enum parameter, by its key.
    pub ints: Vec<(i64, i64)>,
    /// Every string parameter, by its key.
    pub strings: Vec<(i64, String)>,
    /// Every true boolean parameter, by its key.
    pub flags: Vec<i64>,
    /// The effect tags it names (`effParam` tag sets: the keys of its
    /// tag map, each a tag's hash), as a `Dispel` or `GrantImmunity` does.
    pub tags: Vec<i64>,
    /// Every integer-list parameter, by its key (`effIntListParams`), such
    /// as the weapon slots a weapon strike uses ([`PARAM_WEAPON_SLOTS`]).
    pub int_lists: Vec<(i64, Vec<i64>)>,
}

/// The map of an action's integer-list parameters (`effIntListParams`).
pub const INT_LIST_PARAMS: u64 = 0x4000_0007_8c98_9d91;

/// The map of an action's boolean parameters.
pub const BOOL_PARAMS: u64 = 0x4000_0004_e251_d1d3;
/// The map of an action's time parameters (ms).
pub const TIME_PARAMS: u64 = 0x4000_0004_e27e_11d1;

impl Action {
    /// Whether a boolean parameter is set true.
    pub fn flag(&self, key: i64) -> bool {
        self.flags.contains(&key)
    }
}

/// An action's or initializer's tag set: a map from each tag's hash to
/// true (`SetTags`, `Dispel`, `GrantImmunity`).
pub const TAG_SET: u64 = 0x4000_0004_e251_d1d7;

/// The keys of a tag set (`TAG_SET`) among `fields`.
pub fn tag_set(fields: &[Field]) -> Vec<i64> {
    match field(fields, TAG_SET) {
        Some(Value::Map(m)) => m
            .iter()
            .filter(|(_, v)| matches!(v, Value::Bool(true)))
            .filter_map(|(k, _)| int_value(k))
            .collect(),
        _ => vec![],
    }
}

impl Action {
    pub fn float(&self, key: i64) -> Option<f32> {
        self.floats.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    pub fn int(&self, key: i64) -> Option<i64> {
        self.ints.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    pub fn string(&self, key: i64) -> Option<&str> {
        self.strings
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// Which action types do what. Direct damage covers both weapon damage (8)
/// and standard-health percentage damage (91), and healing is action 12.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionKinds {
    pub damage: &'static [i64],
    pub heal: &'static [i64],
}

impl Default for ActionKinds {
    fn default() -> Self {
        ActionKinds {
            damage: &[ACTION_WEAPON_DAMAGE, ACTION_DAMAGE],
            heal: &[ACTION_HEAL],
        }
    }
}

/// An ability rank's actions, split by what they do.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects {
    pub damage: Vec<Damage>,
    pub heal: Vec<Damage>,
}

/// Extra combat metadata decoded from an effect's fields and actions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EffectMeta {
    pub duration_ms: Option<i64>,
    pub tick_interval_ms: Option<i64>,
    pub gcd_ms: Option<i64>,
    pub slot_type: Option<i64>,
    pub max_charges: Option<i64>,
    pub action_point_gain: f32,
    pub has_stun: bool,
    pub has_stealth: bool,
    pub movement_speed_percent: Option<f32>,
    pub spell_type: SpellType,
    pub areas: Vec<AreaShape>,
    /// What its stat modifiers (action 2) add, by stat id (int 6), with
    /// the value float 3 holds.
    pub stat_mods: Vec<(i64, f32)>,
    /// The amount its damage absorb (action 30, float 5) holds.
    pub absorb: Option<f32>,
    /// Whether it sends the caster to its target (action 20 or 51).
    pub to_target: bool,
    /// Whether it interrupts its target's cast (action 25).
    pub interrupts: bool,
    /// The share of maximum health each tick restores (action 33).
    pub regen_share: Option<f32>,
    /// The resource it restores at once (action 22 or 70, the first one).
    pub restore: Option<f32>,
    /// Whether it pulls its target to the caster (action 36).
    pub pulls: bool,
    /// Whether it forces its target onto the caster (action 106).
    pub taunts: bool,
    /// The damage type of its first damage action (`effParam_DamageType`,
    /// int 13: a `cbtDamage` value, [`DAMAGE_KINETIC`] and the rest). A
    /// weapon strike (action 8) carries none: its weapon's type applies.
    pub damage_type: Option<i64>,
    /// The threat its first damage or heal action adds, as a share added
    /// to 1 (`effParam_ThreatPercent`, float 12): 0.5 is half again, and -1
    /// is no threat at all (Shield Probe's absorb).
    pub threat_percent: Option<f32>,
    /// A direct change to the target's threat table (action 11,
    /// `effAction_ModifyThreat`): its flat amount (float 3) and its share of
    /// the current threat (float 5; Cloaking Screen's is -0.99).
    pub threat_change: Option<(f32, f32)>,
}

/// `effParam_DamageType` (int 13) on a damage action.
pub const PARAM_DAMAGE_TYPE: i64 = 13;
/// `effParam_ThreatPercent` (float 12) on a damage or heal action.
pub const PARAM_THREAT_PERCENT: i64 = 12;
/// `cbtDamage_*`, the values of [`PARAM_DAMAGE_TYPE`] and of a weapon's
/// `cbtWpnDataDamageType` (`client.gom` order, from 1).
pub const DAMAGE_KINETIC: i64 = 1;
pub const DAMAGE_ENERGY: i64 = 2;
pub const DAMAGE_ELEMENTAL: i64 = 3;
pub const DAMAGE_INTERNAL: i64 = 4;
pub const DAMAGE_NONE: i64 = 5;

/// Every action in a decoded object (an ability's rank), in order, whichever
/// condition branch it is on.
pub fn actions(fields: &[Field]) -> Vec<Action> {
    let mut out = vec![];
    collect_actions(fields, &mut out);
    out
}

/// The actions of one ability's rank that deal damage or heal, by type.
pub fn effects(fields: &[Field], kinds: &ActionKinds) -> Effects {
    let mut out = Effects::default();
    for action in actions(fields) {
        if kinds.damage.contains(&action.kind) {
            out.damage.push(action.damage);
        } else if kinds.heal.contains(&action.kind) {
            out.heal.push(action.damage);
        }
    }
    out
}

/// Each action type a decoded object holds, with how many actions run as it,
/// in type order: the shape `tor ability --actions` prints, so a type whose
/// meaning is not known yet can be found by looking at an ability that does
/// that thing.
pub fn action_types(fields: &[Field]) -> Vec<(i64, usize)> {
    let mut out: Vec<(i64, usize)> = vec![];
    for action in actions(fields) {
        match out.iter_mut().find(|(kind, _)| *kind == action.kind) {
            Some((_, count)) => *count += 1,
            None => out.push((action.kind, 1)),
        }
    }
    out.sort_by_key(|(kind, _)| *kind);
    out
}

/// Every direct-damage action in a decoded object (an ability's rank), in
/// order, whichever condition branch it is on.
pub fn damage_actions(fields: &[Field]) -> Vec<Damage> {
    actions(fields)
        .into_iter()
        .filter(|action| action.kind == ACTION_DAMAGE || action.kind == ACTION_WEAPON_DAMAGE)
        .map(|action| action.damage)
        .collect()
}

/// An action that starts another branch of the same effect: the actions
/// after it are an alternative to the ones before it (Force Leap holds its
/// damage twice, one on each side of it, and strikes once) ([verify]).
pub const ACTION_BRANCH: i64 = 20;
/// A weapon strike's fewest and most strikes (`effParam` ints 155 and 156;
/// both 1 for one strike). The emulator reads them so.
pub const PARAM_STRIKES_MIN: i64 = 155;
pub const PARAM_STRIKES_MAX: i64 = 156;
/// A weapon strike's weapon slots (`effIntListParams` key 167): `cbtSlot`
/// values, [`SLOT_SECONDARY_MELEE`] and [`SLOT_SECONDARY_RANGED`] for an
/// off-hand strike.
pub const PARAM_WEAPON_SLOTS: i64 = 167;
/// `cbtSlot_*` (`client.gom` order, from 1).
pub const SLOT_PRIMARY_RANGED: i64 = 2;
pub const SLOT_SECONDARY_MELEE: i64 = 3;
pub const SLOT_SECONDARY_RANGED: i64 = 4;
pub const SLOT_PRIMARY_MELEE: i64 = 5;

impl Action {
    /// Whether it is a weapon strike with the off-hand weapon: its one
    /// weapon slot is a secondary one.
    pub fn off_hand(&self) -> bool {
        self.kind == ACTION_WEAPON_DAMAGE
            && self
                .int_lists
                .iter()
                .find(|(k, _)| *k == PARAM_WEAPON_SLOTS)
                .is_some_and(|(_, slots)| {
                    matches!(
                        slots.as_slice(),
                        [SLOT_SECONDARY_MELEE] | [SLOT_SECONDARY_RANGED]
                    )
                })
    }
}

/// The off-hand weapon strikes of an effect (weapon slot secondary), as
/// [`Damage`]: a dual-wielder strikes with these as well as the main hand.
/// Only the amount modifier matters to one: its damage is the off-hand
/// weapon's roll times (1 + amount modifier), less the off-hand penalty.
pub fn off_hand_actions(fields: &[Field]) -> Vec<Damage> {
    actions(fields)
        .into_iter()
        .take_while(|a| a.kind != ACTION_BRANCH)
        .filter(Action::off_hand)
        .map(|a| a.damage)
        .collect()
}

/// The weapon follow-ups an effect lands after a strike: a main-hand
/// weapon action with no coefficient and no share of its own (only an
/// amount modifier) that comes after another damage action of the same
/// branch, before any [`ACTION_BRANCH`]. Slash and Cyclone Slash carry one.
/// Off-hand strikes are left out here ([`off_hand_actions`] reads them).
/// Other repeated damage actions are taken for alternatives, not further
/// strikes, since the conditions that choose between them are not read
/// ([verify]).
pub fn follow_up_actions(fields: &[Field]) -> Vec<Damage> {
    let mut out = vec![];
    let mut struck = false;
    for action in actions(fields) {
        if action.kind == ACTION_BRANCH {
            break;
        }
        if action.kind != ACTION_DAMAGE && action.kind != ACTION_WEAPON_DAMAGE {
            continue;
        }
        if action.off_hand() {
            continue;
        }
        let d = action.damage;
        // The record's own coefficient: a weapon action's 0 reads as 1.
        let weapon_only = action.kind == ACTION_WEAPON_DAMAGE
            && action.float(PARAM_COEFFICIENT).unwrap_or(0.0) == 0.0
            && d.standard_health_min == 0.0
            && d.standard_health_max == 0.0
            && d.amount_modifier > -1.0;
        if struck && weapon_only {
            out.push(d);
        }
        struck = true;
    }
    out
}

fn int_value(v: &Value) -> Option<i64> {
    match v {
        Value::Int(x) | Value::Enum(x) | Value::Time(x) => Some(*x),
        _ => None,
    }
}

fn collect_actions(fields: &[Field], out: &mut Vec<Action>) {
    if let Some(Value::Enum(t) | Value::Int(t)) = field(fields, ACTION_TYPE) {
        let floats: Vec<(i64, f32)> = match field(fields, FLOAT_PARAMS) {
            Some(Value::Map(m)) => m
                .iter()
                .filter_map(|(k, v)| match (int_value(k), v) {
                    (Some(k), Value::Float(x)) => Some((k, *x)),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        };
        // Integer parameters, and times (`TravelTime`, `Duration`) in ms:
        // the parameter keys are one enum, so they never collide.
        let ints: Vec<(i64, i64)> = [INT_PARAMS, TIME_PARAMS]
            .into_iter()
            .flat_map(|map| match field(fields, map) {
                Some(Value::Map(m)) => m
                    .iter()
                    .filter_map(|(k, v)| match (int_value(k), int_value(v)) {
                        (Some(k), Some(x)) => Some((k, x)),
                        _ => None,
                    })
                    .collect(),
                _ => vec![],
            })
            .collect();
        let strings: Vec<(i64, String)> = match field(fields, STRING_PARAMS) {
            Some(Value::Map(m)) => m
                .iter()
                .filter_map(|(k, v)| match (int_value(k), v) {
                    (Some(k), Value::Str(s)) => Some((k, s.clone())),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        };
        let at = |key: i64| {
            floats
                .iter()
                .find(|(k, _)| *k == key)
                .map_or(0.0, |(_, x)| *x)
        };
        let mut coefficient = at(PARAM_COEFFICIENT);
        if coefficient == 0.0 && (*t == ACTION_WEAPON_DAMAGE || *t == ACTION_HEAL) {
            coefficient = 1.0;
        }
        out.push(Action {
            kind: *t,
            damage: Damage {
                coefficient,
                standard_health_min: at(PARAM_STANDARD_HEALTH_MIN),
                standard_health_max: at(PARAM_STANDARD_HEALTH_MAX),
                amount_modifier: at(PARAM_AMOUNT_MODIFIER),
                health_steal: at(PARAM_HEALTH_STEAL),
            },
            floats,
            ints,
            strings,
            flags: match field(fields, BOOL_PARAMS) {
                Some(Value::Map(m)) => m
                    .iter()
                    .filter(|(_, v)| matches!(v, Value::Bool(true)))
                    .filter_map(|(k, _)| int_value(k))
                    .collect(),
                _ => vec![],
            },
            tags: tag_set(fields),
            int_lists: match field(fields, INT_LIST_PARAMS) {
                Some(Value::Map(m)) => m
                    .iter()
                    .filter_map(|(k, v)| match (int_value(k), v) {
                        (Some(k), Value::List(items)) => {
                            Some((k, items.iter().filter_map(int_value).collect()))
                        }
                        _ => None,
                    })
                    .collect(),
                _ => vec![],
            },
        });
    }
    for f in fields {
        walk_actions(&f.value, out);
    }
}

fn walk_actions(v: &Value, out: &mut Vec<Action>) {
    match v {
        Value::Object(inner) => collect_actions(inner, out),
        Value::List(items) => items.iter().for_each(|x| walk_actions(x, out)),
        Value::Map(entries) => entries.iter().for_each(|(_, x)| walk_actions(x, out)),
        _ => {}
    }
}

/// Every sphere or cone target filter carried by a decoded effect object.
pub fn target_areas(fields: &[Field]) -> Vec<AreaShape> {
    let mut out = vec![];
    collect_areas(fields, &mut out);
    out
}

fn collect_areas(fields: &[Field], out: &mut Vec<AreaShape>) {
    if let Some(kind) = field(fields, EFF_TARGET_FILTER_NAME).and_then(int_value) {
        let float_at = |key: i64| -> f32 {
            match field(fields, FLOAT_PARAMS) {
                Some(Value::Map(m)) => m
                    .iter()
                    .find_map(|(k, v)| match (int_value(k), v) {
                        (Some(k), Value::Float(x)) if k == key => Some(*x),
                        _ => None,
                    })
                    .unwrap_or(0.0),
                _ => 0.0,
            }
        };
        let cap = match field(fields, INT_PARAMS) {
            Some(Value::Map(m)) => m
                .iter()
                .find_map(|(k, v)| match (int_value(k), int_value(v)) {
                    (Some(k), Some(x)) if k == PARAM_TARGET_CAP && x > 0 => Some(x as u32),
                    _ => None,
                })
                .unwrap_or(8),
            _ => 8,
        };
        match kind {
            FILTER_SPHERE => {
                let r = float_at(PARAM_SPHERE_RADIUS);
                if r > 0.0 {
                    out.push(AreaShape::Sphere {
                        radius_metres: r * 10.0,
                        max_targets: cap,
                    });
                }
            }
            FILTER_CONE => {
                let r = float_at(PARAM_CONE_RANGE);
                if r > 0.0 {
                    out.push(AreaShape::Cone {
                        range_metres: r * 10.0,
                        arc_degrees: float_at(PARAM_CONE_ARC),
                        max_targets: cap,
                    });
                }
            }
            _ => {}
        }
    }
    for f in fields {
        walk_areas(&f.value, out);
    }
}

fn walk_areas(v: &Value, out: &mut Vec<AreaShape>) {
    match v {
        Value::Object(inner) => collect_areas(inner, out),
        Value::List(items) => items.iter().for_each(|x| walk_areas(x, out)),
        Value::Map(entries) => entries.iter().for_each(|(_, x)| walk_areas(x, out)),
        _ => {}
    }
}

/// Decodes extra combat metadata (duration, tick interval, GCD, Focus/Rage
/// gain, stun, stealth, movement speed, spell type, and AoE shapes) from an
/// effect or ability record's fields.
pub fn effect_meta(fields: &[Field]) -> EffectMeta {
    let mut meta = EffectMeta {
        duration_ms: field(fields, EFF_DURATION).and_then(int_value),
        tick_interval_ms: field(fields, EFF_TICK_INTERVAL).and_then(int_value),
        gcd_ms: field(fields, EFF_GCD).and_then(int_value),
        slot_type: field(fields, EFF_SLOT_TYPE).and_then(int_value),
        max_charges: field(fields, EFF_MAX_CHARGES).and_then(int_value),
        areas: target_areas(fields),
        ..EffectMeta::default()
    };
    let mut min_speed: Option<f32> = None;
    for action in actions(fields) {
        match action.kind {
            ACTION_STUN => meta.has_stun = true,
            ACTION_BECOME_STEALTHED => meta.has_stealth = true,
            ACTION_TELEPORT_TO_TARGET | ACTION_BALLISTIC_TO_TARGET => meta.to_target = true,
            ACTION_ABILITY_INTERRUPT => meta.interrupts = true,
            ACTION_BALLISTIC_TO_CASTER => meta.pulls = true,
            ACTION_TAUNT => meta.taunts = true,
            ACTION_REGEN_HEALTH => {
                if let Some(share) = action.float(PARAM_REGEN_SHARE).filter(|s| *s > 0.0) {
                    meta.regen_share = Some(meta.regen_share.unwrap_or(0.0).max(share));
                }
            }
            ACTION_RESTORE_FORCE | ACTION_RESTORE_ENERGY => {
                if meta.restore.is_none() {
                    meta.restore = action.float(PARAM_AMOUNT).filter(|a| *a > 0.0);
                }
            }
            ACTION_STAT_MODIFIER => {
                if let (Some(stat), Some(value)) =
                    (action.int(PARAM_STAT_ID), action.float(PARAM_AMOUNT))
                {
                    meta.stat_mods.push((stat, value));
                }
            }
            ACTION_ABSORB_DAMAGE => {
                if let Some(amount) = action.float(PARAM_MULTIPLIER) {
                    meta.absorb = Some(meta.absorb.unwrap_or(0.0).max(amount));
                }
            }
            ACTION_ACTION_POINT_GAIN => {
                if let Some(gain) = action.float(PARAM_AMOUNT) {
                    meta.action_point_gain += gain;
                }
            }
            ACTION_MOVEMENT_SPEED => {
                if let Some(pct) = action.float(PARAM_MULTIPLIER)
                    && pct > 0.0
                {
                    min_speed = Some(min_speed.map_or(pct, |cur| cur.min(pct)));
                }
            }
            ACTION_WEAPON_DAMAGE | ACTION_DAMAGE => {
                if meta.spell_type == SpellType::None {
                    let dt = action.int(PARAM_SPELL_TYPE).unwrap_or(0);
                    meta.spell_type = spell_type_of_damage(dt, action.kind);
                }
                if meta.damage_type.is_none() && action.kind == ACTION_DAMAGE {
                    meta.damage_type = action.int(PARAM_DAMAGE_TYPE);
                }
                if meta.threat_percent.is_none() {
                    meta.threat_percent = action.float(PARAM_THREAT_PERCENT);
                }
            }
            ACTION_HEAL if meta.threat_percent.is_none() => {
                meta.threat_percent = action.float(PARAM_THREAT_PERCENT);
            }
            ACTION_THREAT if meta.threat_change.is_none() => {
                let flat = action.float(PARAM_AMOUNT).unwrap_or(0.0);
                let share = action.float(PARAM_MULTIPLIER).unwrap_or(0.0);
                if flat != 0.0 || share != 0.0 {
                    meta.threat_change = Some((flat, share));
                }
            }
            _ => {}
        }
    }
    meta.movement_speed_percent = min_speed;
    meta
}

#[cfg(test)]
mod effect_tests {
    use super::*;

    fn fl(id: u64, v: Value) -> Field {
        Field {
            id,
            kind: 0,
            value: v,
        }
    }

    #[test]
    fn finds_damage_actions_in_every_branch() {
        let action = |c: f32, min: f32, max: f32, m: f32| {
            Value::Object(vec![
                fl(ACTION_TYPE, Value::Enum(ACTION_DAMAGE)),
                fl(
                    FLOAT_PARAMS,
                    Value::Map(vec![
                        (Value::Int(PARAM_STANDARD_HEALTH_MAX), Value::Float(max)),
                        (Value::Int(PARAM_STANDARD_HEALTH_MIN), Value::Float(min)),
                        (Value::Int(PARAM_AMOUNT_MODIFIER), Value::Float(m)),
                        (Value::Int(PARAM_COEFFICIENT), Value::Float(c)),
                    ]),
                ),
            ])
        };
        let other = Value::Object(vec![fl(ACTION_TYPE, Value::Enum(5))]);
        let rank = vec![fl(
            EFFECTS,
            Value::List(vec![
                Value::Object(vec![fl(ACTIONS, Value::List(vec![other]))]),
                Value::Object(vec![fl(
                    ACTIONS,
                    Value::List(vec![action(1.5, 0.1, 0.2, 0.05)]),
                )]),
                Value::Object(vec![fl(
                    ACTIONS,
                    Value::List(vec![action(1.0, 0.08, 0.12, 0.0)]),
                )]),
            ]),
        )];
        let d = damage_actions(&rank);
        assert_eq!(d.len(), 2);
        // The actions are all there, whatever they do, with their types.
        let all = actions(&rank);
        assert_eq!(all.len(), 3);
        assert_eq!(action_types(&rank), vec![(5, 1), (ACTION_DAMAGE, 2)]);
        assert_eq!(all[1].floats.len(), 4);
        // A healing type is only claimed when one is named; nothing guesses.
        let none = effects(&rank, &ActionKinds::default());
        assert_eq!(none.damage.len(), 2);
        assert!(none.heal.is_empty());
        let named = ActionKinds {
            heal: &[5],
            ..ActionKinds::default()
        };
        let with_heal = effects(&rank, &named);
        assert_eq!(with_heal.heal.len(), 1);
        assert_eq!(with_heal.damage.len(), 2);
        assert_eq!(
            d[0],
            Damage {
                coefficient: 1.5,
                standard_health_min: 0.1,
                standard_health_max: 0.2,
                amount_modifier: 0.05,
                health_steal: 0.0
            }
        );
        assert_eq!(d[1].coefficient, 1.0);
    }
}

// --- Per-level tables --------------------------------------------------
//
// Undotted objects hold the game's tables. `cbtStandardDamageInfo` and
// `cbtStandardHealingInfo` each hold one field: a map from a small key (2
// to 11 in the 32-bit client; which is not known, perhaps an NPC rank or
// tier [verify]) to a map from level to a whole number, rising with level.
// These are the "standard" amounts an ability's standard-health share
// multiplies (`Damage`).
//
// The level is not the attacker's: the published formula list says the
// lookup table is read at the level the ability is trainable at, and that
// skill-tree abilities use the character's level. The trainable level is
// the second number of an ability's `/22/7` name suffix
// (`swtor_world::combat::ability_level`). Which key an attacker uses is
// still [verify] (`swtor_world::combat::Keys`).
//
// Other tables: `cbtArmorPerLevel`, `cbtShieldPerLevel`,
// `cbtWeaponPerLevelPrototype`, `cbtStandardRatingInfo`.

pub const STANDARD_DAMAGE: &str = "cbtStandardDamageInfo";
pub const STANDARD_HEALING: &str = "cbtStandardHealingInfo";

/// A standard table: per key, level -> amount.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StandardTable {
    pub by_key: Vec<(i64, Vec<(i64, i64)>)>,
}

impl StandardTable {
    pub fn from_fields(f: &Fields) -> Self {
        let mut by_key = vec![];
        for field in &f.fields {
            let Value::Map(outer) = &field.value else {
                continue;
            };
            for (k, v) in outer {
                let (Value::Int(k) | Value::Enum(k)) = k else {
                    continue;
                };
                let Value::Map(levels) = v else { continue };
                let mut rows: Vec<(i64, i64)> = levels
                    .iter()
                    .filter_map(|(l, x)| match (l, x) {
                        (Value::Int(l) | Value::Enum(l), Value::Int(x)) => Some((*l, *x)),
                        _ => None,
                    })
                    .collect();
                rows.sort();
                by_key.push((*k, rows));
            }
        }
        by_key.sort_by_key(|(k, _)| *k);
        StandardTable { by_key }
    }

    /// The amount for `key` at `level`, if the table has it.
    pub fn get(&self, key: i64, level: i64) -> Option<i64> {
        let rows = &self.by_key.iter().find(|(k, _)| *k == key)?.1;
        rows.iter().find(|(l, _)| *l == level).map(|(_, x)| *x)
    }

    /// The amount for `key` at `level`, or at the highest level the table
    /// holds below it: content sits between table levels (a rank trainable
    /// at 73 reads level 70's amount when the table ends at 70), and the
    /// game reads the step below rather than nothing. `None` only when the
    /// level comes before every row.
    pub fn at(&self, key: i64, level: i64) -> Option<i64> {
        let rows = &self.by_key.iter().find(|(k, _)| *k == key)?.1;
        rows.iter()
            .filter(|(l, _)| *l <= level)
            .max_by_key(|(l, _)| *l)
            .map(|(_, x)| *x)
    }

    /// The keys the table holds, in order.
    pub fn keys(&self) -> Vec<i64> {
        self.by_key.iter().map(|(k, _)| *k).collect()
    }

    /// The levels the table holds, from the lowest key's rows.
    pub fn levels(&self) -> Vec<i64> {
        self.by_key
            .first()
            .map(|(_, rows)| rows.iter().map(|(l, _)| *l).collect())
            .unwrap_or_default()
    }
}

/// The object holding the per-level shield table, and the field that carries
/// it. Its four stats (`focus`, `generator`, `shield` and `shield_force`, as
/// `cbtArmorTablePrototype` names them) each hold seven tiers, and each tier
/// maps a level to that level's numbers. Only the two shield stats carry a
/// chance and an absorb; the other two carry a rating and nothing else.
pub const SHIELD_TABLE: &str = "cbtShieldPerLevel";
pub const SHIELD_STAT_MAP: u64 = 0x4000_001c_f070_8c68;
pub const SHIELD_MELEE_CHANCE: u64 = 0x4000_001c_f070_8c63;
pub const SHIELD_RANGE_CHANCE: u64 = 0x4000_001c_f070_8c64;
pub const SHIELD_RANGE_ABSORB: u64 = 0x4000_001c_f070_8c65;
pub const SHIELD_MELEE_ABSORB: u64 = 0x4000_001c_f070_8c66;
/// The same row repeats the four chances and absorptions under older ids,
/// for a tech attack and a Force attack. They hold the same numbers.
pub const SHIELD_TECH_CHANCE: u64 = 0x4000_004c_9742_f490;
pub const SHIELD_TECH_ABSORB: u64 = 0x4000_004c_9742_f491;
pub const SHIELD_FORCE_CHANCE: u64 = 0x4000_004c_9742_f492;
pub const SHIELD_FORCE_ABSORB: u64 = 0x4000_004c_9742_f493;

/// What a shield of one tier does: how often an attack of each kind is
/// avoided, and how much of a shielded hit it absorbs. Every number is a
/// share of one, so 0.05 is 5%.
///
/// The install holds the same chances at every level and under every tier:
/// 5% against melee, ranged, tech and Force attacks. The tier sets the
/// absorb: 15% for the first, 18% for the second, 20% for the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ShieldTier {
    pub melee_chance: f32,
    pub range_chance: f32,
    pub tech_chance: f32,
    pub force_chance: f32,
    pub melee_absorb: f32,
    pub range_absorb: f32,
    pub tech_absorb: f32,
    pub force_absorb: f32,
}

/// The weapon table, `cbtWeaponPerLevelPrototype`: for each weapon kind
/// (the `ref` an item's `cbtWeaponSpec` names), each item quality (1 the
/// lowest) and each item level, the weapon's damage range and the rating it
/// adds. Stat 13 is `cbtDamageMin` and 12 `cbtDamageMax`, as `modStatData`
/// names them; 158 and 161 are its Force and tech power.
pub const WEAPON_TABLE: &str = "cbtWeaponPerLevelPrototype";
pub const WEAPON_TABLE_MAP: u64 = 0x4000_0027_8630_6132;
pub const STAT_DAMAGE_MAX: i64 = 12;
pub const STAT_DAMAGE_MIN: i64 = 13;
/// Force power and tech power (`modStatData` 158 and 161), as a weapon's
/// row or a shield's row carries them.
pub const STAT_FORCE_POWER: i64 = 158;
pub const STAT_TECH_POWER: i64 = 161;

/// An item's weapon kind (`cbtWeaponSpec`, the key of [`WEAPON_TABLE`]),
/// its quality (2 standard, 3 premium, 4 prototype, as the item paths name
/// them) and its item level.
pub const ITEM_WEAPON_SPEC: u64 = 0x4000_0027_8630_6130;
pub const ITEM_QUALITY: u64 = 0x4000_0002_c7c4_8e7d;
pub const ITEM_LEVEL: u64 = 0x4000_0002_c7c4_8e7c;

/// What a weapon item looks its damage up by in [`WeaponTable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponItem {
    pub spec: u64,
    pub quality: i64,
    pub item_level: i64,
}

impl WeaponItem {
    /// Reads an `itm.*` weapon record; `None` when it names no weapon kind.
    pub fn from_fields(f: &Fields) -> Option<WeaponItem> {
        Some(WeaponItem {
            spec: field(&f.fields, ITEM_WEAPON_SPEC).and_then(ref_id)?,
            quality: field(&f.fields, ITEM_QUALITY)
                .and_then(int_value)
                .unwrap_or(1),
            item_level: field(&f.fields, ITEM_LEVEL)
                .and_then(int_value)
                .unwrap_or(1),
        })
    }
}

/// An item's shield kind (`itmShieldSpec`): "shield", "shield_force",
/// "focus" or "generator", as [`ShieldTable::by_spec`] keys them.
pub const ITEM_SHIELD_SPEC: u64 = 0x4000_001c_f070_8c61;

/// An off-hand item's shield kind and quality, or `None` for an item with
/// no shield kind.
pub fn shield_item(f: &Fields) -> Option<(i64, i64)> {
    let spec = field(&f.fields, ITEM_SHIELD_SPEC).and_then(int_value)?;
    let quality = field(&f.fields, ITEM_QUALITY)
        .and_then(int_value)
        .unwrap_or(1);
    Some((spec, quality))
}

/// Every weapon kind's own settings, `cbtWeaponPrototype`: a map by the same
/// kinds [`WeaponTable`] has.
pub const WEAPON_KINDS: &str = "cbtWeaponPrototype";
const WEAPON_KINDS_MAP: u64 = 0x4000_0027_8630_6131;
/// What a weapon kind's hits are: absent for kinetic, the enum's default.
const WEAPON_KIND_DAMAGE: u64 = 0x4000_0006_80b8_8ce6;

/// The weapon kinds that deal energy damage (lightsabers, blasters); the rest
/// (vibroblades, electrostaffs, shotguns) deal kinetic.
pub fn energy_weapons(f: &Fields) -> Vec<u64> {
    let Some(Value::Map(kinds)) = f
        .fields
        .iter()
        .find(|field| field.id == WEAPON_KINDS_MAP)
        .map(|field| &field.value)
    else {
        return Vec::new();
    };
    kinds
        .iter()
        .filter(|(_, kind)| {
            matches!(kind, Value::Object(fields) if fields.iter().any(|field| {
                field.id == WEAPON_KIND_DAMAGE && int_value(&field.value) == Some(DAMAGE_ENERGY)
            }))
        })
        .filter_map(|(kind, _)| ref_id(kind))
        .collect()
}

/// The ability a weapon kind's user must have (`cbtWpnDataRequiredAbility`).
const WEAPON_KIND_ABILITY: u64 = 0x4000_000a_2d7b_8787;

/// Each weapon kind with the ability its user must have. A kind that asks
/// for none is left out.
pub fn weapon_proficiencies(f: &Fields) -> Vec<(u64, u64)> {
    let Some(Value::Map(kinds)) = field(&f.fields, WEAPON_KINDS_MAP) else {
        return Vec::new();
    };
    kinds
        .iter()
        .filter_map(|(kind, data)| {
            let Value::Object(fields) = data else {
                return None;
            };
            let ability = field(fields, WEAPON_KIND_ABILITY).and_then(ref_id)?;
            Some((ref_id(kind)?, ability))
        })
        .collect()
}

/// One weapon's damage at one item level: the range a hit with it rolls.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WeaponDamage {
    pub min: f32,
    pub max: f32,
    /// Its hits are energy damage (`cbtWpnDataDamageType` 2: lightsabers
    /// and blasters). Otherwise they are kinetic, the type's default.
    pub energy: bool,
    /// The Force power and tech power the weapon adds to its wielder
    /// (stats 158 and 161 in its row). A lightsaber carries Force power and
    /// a blaster tech power.
    pub force_power: f32,
    pub tech_power: f32,
}

/// The install's weapon damage by kind, quality and item level.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeaponTable {
    /// Weapon kind, then quality, then (level, damage) sorted by level.
    pub by_spec: Vec<(u64, Vec<(i64, Vec<(i64, WeaponDamage)>)>)>,
    /// The weapon kinds whose hits are energy damage ([`energy_weapons`]),
    /// from `cbtWeaponPrototype`. Empty until the caller fills it.
    pub energy: Vec<u64>,
}

impl WeaponTable {
    pub fn from_fields(f: &Fields) -> Self {
        let Some(field) = f.fields.iter().find(|field| field.id == WEAPON_TABLE_MAP) else {
            return WeaponTable::default();
        };
        let Value::Map(specs) = &field.value else {
            return WeaponTable::default();
        };
        let float = |v: &Value| match v {
            Value::Float(x) => Some(*x),
            Value::Int(x) => Some(*x as f32),
            _ => None,
        };
        let mut by_spec = Vec::new();
        for (spec, qualities) in specs {
            let (Some(spec), Value::Map(qualities)) = (ref_id(spec), qualities) else {
                continue;
            };
            let mut by_quality = Vec::new();
            for (quality, levels) in qualities {
                let (Some(quality), Value::Map(levels)) = (int_value(quality), levels) else {
                    continue;
                };
                let mut rows = Vec::new();
                for (level, stats) in levels {
                    let (Some(level), Value::Map(stats)) = (int_value(level), stats) else {
                        continue;
                    };
                    let stat = |id: i64| {
                        stats
                            .iter()
                            .find(|(k, _)| int_value(k) == Some(id))
                            .and_then(|(_, v)| float(v))
                    };
                    if let (Some(min), Some(max)) = (stat(STAT_DAMAGE_MIN), stat(STAT_DAMAGE_MAX)) {
                        rows.push((
                            level,
                            WeaponDamage {
                                min,
                                max,
                                energy: false,
                                force_power: stat(STAT_FORCE_POWER).unwrap_or(0.0),
                                tech_power: stat(STAT_TECH_POWER).unwrap_or(0.0),
                            },
                        ));
                    }
                }
                rows.sort_by_key(|(level, _)| *level);
                by_quality.push((quality, rows));
            }
            by_quality.sort_by_key(|(quality, _)| *quality);
            by_spec.push((spec, by_quality));
        }
        by_spec.sort_by_key(|(spec, _)| *spec);
        WeaponTable {
            by_spec,
            energy: vec![],
        }
    }

    /// A weapon's damage at `level`, or at the highest level below it the
    /// table holds; the nearest quality at or below `quality` when that one
    /// is missing.
    pub fn damage(&self, spec: u64, quality: i64, level: i64) -> Option<WeaponDamage> {
        let qualities = &self.by_spec.iter().find(|(s, _)| *s == spec)?.1;
        let rows = qualities
            .iter()
            .filter(|(q, _)| *q <= quality.max(1))
            .max_by_key(|(q, _)| *q)
            .or_else(|| qualities.first())
            .map(|(_, rows)| rows)?;
        rows.iter()
            .filter(|(l, _)| *l <= level.max(1))
            .max_by_key(|(l, _)| *l)
            .or_else(|| rows.first())
            .map(|(_, d)| WeaponDamage {
                energy: self.energy.contains(&spec),
                ..*d
            })
    }
}

/// The armour table, `cbtArmorPerLevel`: for each armour weight, each item
/// quality and each item level, the armour rating each slot's piece gives.
/// Its four weights rank light < medium < heavy, the heavy one twice (their
/// numbers agree); the slots are the item slot ids gear names in
/// `itmSlotTypes`.
pub const ARMOR_TABLE: &str = "cbtArmorPerLevel";
pub const ARMOR_TABLE_MAP: u64 = 0x4000_0048_a2f9_99a8;
pub const ARMOR_LIGHT: i64 = 5_763_611_092_890_301_551;
pub const ARMOR_MEDIUM: i64 = 589_686_270_506_543_030;
pub const ARMOR_HEAVY: i64 = 1_138_086_775_958_122_321;
pub const ARMOR_HEAVY_STANDARD: i64 = -8_622_546_409_652_942_944;
pub const ARMOR_ADAPTIVE: i64 = -335_583_520_315_957_829;
/// The seven armour slots, as an armour set's items name them: wrists,
/// waist, chest, head, feet, hands and legs.
pub const ARMOR_SLOTS: [i64; 7] = [5, 6, 7, 9, 10, 11, 13];

/// The install's armour ratings by weight, quality, level and slot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArmorTable {
    /// Weight, then quality, then (level, (slot, rating) pairs) by level.
    pub by_weight: Vec<(i64, Vec<(i64, Vec<(i64, Vec<(i64, i64)>)>)>)>,
}

impl ArmorTable {
    pub fn from_fields(f: &Fields) -> Self {
        let Some(field) = f.fields.iter().find(|field| field.id == ARMOR_TABLE_MAP) else {
            return ArmorTable::default();
        };
        let Value::Map(weights) = &field.value else {
            return ArmorTable::default();
        };
        let mut by_weight = Vec::new();
        for (weight, qualities) in weights {
            let (Some(weight), Value::Map(qualities)) = (int_value(weight), qualities) else {
                continue;
            };
            let mut by_quality = Vec::new();
            for (quality, levels) in qualities {
                let (Some(quality), Value::Map(levels)) = (int_value(quality), levels) else {
                    continue;
                };
                let mut rows = Vec::new();
                for (level, slots) in levels {
                    let (Some(level), Value::Map(slots)) = (int_value(level), slots) else {
                        continue;
                    };
                    let slots: Vec<(i64, i64)> = slots
                        .iter()
                        .filter_map(|(s, r)| Some((int_value(s)?, int_value(r)?)))
                        .collect();
                    rows.push((level, slots));
                }
                rows.sort_by_key(|(level, _)| *level);
                by_quality.push((quality, rows));
            }
            by_quality.sort_by_key(|(quality, _)| *quality);
            by_weight.push((weight, by_quality));
        }
        by_weight.sort_by_key(|(weight, _)| *weight);
        ArmorTable { by_weight }
    }

    /// A whole armour set's rating: the seven armour slots summed, at
    /// `level` or the highest level below it the table holds.
    pub fn set_rating(&self, weight: i64, quality: i64, level: i64) -> Option<i64> {
        let qualities = &self.by_weight.iter().find(|(w, _)| *w == weight)?.1;
        let rows = &qualities.iter().find(|(q, _)| *q == quality)?.1;
        let slots = &rows
            .iter()
            .filter(|(l, _)| *l <= level.max(1))
            .max_by_key(|(l, _)| *l)
            .or_else(|| rows.first())?
            .1;
        Some(
            slots
                .iter()
                .filter(|(slot, _)| ARMOR_SLOTS.contains(slot))
                .map(|(_, rating)| *rating)
                .sum(),
        )
    }

    /// One armour piece's rating for `weight`, `quality`, `level`, and `slot`.
    ///
    /// Treats `ARMOR_HEAVY` and `ARMOR_HEAVY_STANDARD` equivalently if one is
    /// requested and missing, falls back to quality `3` or the nearest
    /// available quality row if exact `quality` is absent, picks the highest
    /// level row at or below `level.max(1)` (falling back to the first row),
    /// and returns `None` for non-armour slots.
    pub fn piece_rating(&self, weight: i64, quality: i64, level: i64, slot: i64) -> Option<i64> {
        if !ARMOR_SLOTS.contains(&slot) {
            return None;
        }
        let qualities = &self
            .by_weight
            .iter()
            .find(|(w, _)| *w == weight)
            .or_else(|| {
                if weight == ARMOR_HEAVY {
                    self.by_weight
                        .iter()
                        .find(|(w, _)| *w == ARMOR_HEAVY_STANDARD)
                } else if weight == ARMOR_HEAVY_STANDARD {
                    self.by_weight.iter().find(|(w, _)| *w == ARMOR_HEAVY)
                } else {
                    None
                }
            })?
            .1;
        let rows = &qualities
            .iter()
            .find(|(q, _)| *q == quality)
            .or_else(|| qualities.iter().find(|(q, _)| *q == 3))
            .or_else(|| qualities.iter().min_by_key(|(q, _)| (q - quality).abs()))?
            .1;
        let target_level = level.max(1);
        let slots = &rows
            .iter()
            .filter(|(l, _)| *l <= target_level)
            .max_by_key(|(l, _)| *l)
            .or_else(|| rows.first())?
            .1;
        slots.iter().find(|(s, _)| *s == slot).map(|(_, r)| *r)
    }
}

/// The install's names for stats, from `modStatData`'s dotted map.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatNames {
    /// Stat id and the install's dotted name, sorted by id.
    pub by_id: Vec<(i64, String)>,
}

impl StatNames {
    pub fn from_fields(f: &Fields) -> Self {
        let mut by_id = Vec::new();
        for field in &f.fields {
            if field.id != STAT_FQN_MAP {
                continue;
            }
            let Value::Map(entries) = &field.value else {
                continue;
            };
            for (name, id) in entries {
                let (Value::Str(name), Value::Int(id) | Value::Enum(id)) = (name, id) else {
                    continue;
                };
                by_id.push((*id, (*name).to_string()));
            }
        }
        by_id.sort_by_key(|(id, _)| *id);
        StatNames { by_id }
    }

    pub fn get(&self, id: i64) -> Option<&str> {
        self.by_id
            .iter()
            .find(|(key, _)| *key == id)
            .map(|(_, name)| name.as_str())
    }

    /// The name without its `stat.` prefix, for reading in a line of text.
    pub fn short(&self, id: i64) -> Option<&str> {
        self.get(id)?.strip_prefix("stat.")
    }
}

/// The install's shields, by tier, lowest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShieldTable {
    pub tiers: Vec<(i64, ShieldTier)>,
    /// Every off-hand kind that blocks (`itmShieldSpec`), with its tiers:
    /// the `shield` and `shield_force` kinds. A `focus` or a `generator`
    /// off-hand is not listed, as it carries no shield chance.
    pub by_spec: Vec<(i64, Vec<(i64, ShieldTier)>)>,
}

impl ShieldTable {
    /// Reads the tiers out of `cbtShieldPerLevel`'s fields. A tier that
    /// carries no chance — the `focus` and `generator` stats — is skipped,
    /// and the two shield stats agree on a tier's numbers, so it is kept
    /// once.
    pub fn from_fields(f: &Fields) -> Self {
        let Some(field) = f.fields.iter().find(|field| field.id == SHIELD_STAT_MAP) else {
            return ShieldTable::default();
        };
        let Value::Map(stats) = &field.value else {
            return ShieldTable::default();
        };
        let mut tiers: Vec<(i64, ShieldTier)> = Vec::new();
        let mut by_spec: Vec<(i64, Vec<(i64, ShieldTier)>)> = Vec::new();
        for (spec, stat) in stats {
            let Value::Map(tier_maps) = stat else {
                continue;
            };
            let mut own: Vec<(i64, ShieldTier)> = Vec::new();
            for (tier, levels) in tier_maps {
                let (Value::Int(tier) | Value::Enum(tier)) = tier else {
                    continue;
                };
                let Value::Map(levels) = levels else {
                    continue;
                };
                // Every level of a tier holds the same numbers, so the first
                // row that carries them is the tier's.
                let row = levels.iter().find_map(|(_, row)| match row {
                    Value::Object(fields) => ShieldTier::from_fields(fields),
                    _ => None,
                });
                let Some(row) = row else { continue };
                if !tiers.iter().any(|(key, _)| key == tier) {
                    tiers.push((*tier, row));
                }
                own.push((*tier, row));
            }
            if let (Some(spec), false) = (int_value(spec), own.is_empty()) {
                own.sort_by_key(|(tier, _)| *tier);
                by_spec.push((spec, own));
            }
        }
        tiers.sort_by_key(|(tier, _)| *tier);
        by_spec.sort_by_key(|(spec, _)| *spec);
        ShieldTable { tiers, by_spec }
    }

    /// What an off-hand of kind `spec` (`itmShieldSpec`) and quality
    /// `quality` (1 to 7) shields, or `None` for an off-hand that does not
    /// block (a focus or a generator). A quality the table lacks reads as
    /// the highest one at or below it.
    pub fn for_off_hand(&self, spec: i64, quality: i64) -> Option<ShieldTier> {
        let (_, tiers) = self.by_spec.iter().find(|(s, _)| *s == spec)?;
        tiers
            .iter()
            .rev()
            .find(|(t, _)| *t <= quality)
            .or(tiers.first())
            .map(|(_, row)| *row)
    }

    /// The lowest tier's numbers, which is what a fighter whose record names
    /// no shield of its own is given.
    pub fn first(&self) -> Option<ShieldTier> {
        self.tiers.first().map(|(_, row)| *row)
    }

    /// One tier's numbers by the tier key the table uses (1 is lowest).
    pub fn tier(&self, tier: i64) -> Option<ShieldTier> {
        self.tiers
            .iter()
            .find(|(key, _)| *key == tier)
            .map(|(_, row)| *row)
    }
}

impl ShieldTier {
    fn from_fields(fields: &[Field]) -> Option<ShieldTier> {
        let get = |id: u64| {
            fields
                .iter()
                .find(|field| field.id == id)
                .and_then(|field| match field.value {
                    Value::Float(x) => Some(x),
                    _ => None,
                })
        };
        Some(ShieldTier {
            melee_chance: get(SHIELD_MELEE_CHANCE)?,
            range_chance: get(SHIELD_RANGE_CHANCE)?,
            tech_chance: get(SHIELD_TECH_CHANCE)?,
            force_chance: get(SHIELD_FORCE_CHANCE)?,
            melee_absorb: get(SHIELD_MELEE_ABSORB)?,
            range_absorb: get(SHIELD_RANGE_ABSORB)?,
            tech_absorb: get(SHIELD_TECH_ABSORB)?,
            force_absorb: get(SHIELD_FORCE_ABSORB)?,
        })
    }
}

/// The client's rating curves, `cbtStandardRatingInfo`. The object holds
/// three lists of 418 numbers, one for a rating spent on a stat, one for
/// bonus damage and one for bonus healing. Step one of the stat list is 1
/// and its last step is 2150; the damage list runs to 4945 and the healing
/// list to 7310. All three are the same shape, the damage list 2.3 times the
/// stat list and the healing list 3.4 times it at every step.
///
/// What a step is a step *of* is settled by the gear the install ships. Over
/// item ratings 50 to 340 the average stat on an armor piece of a given item
/// rating matches the stat list at that step to within about a quarter, and
/// from item rating 300 upwards the two agree to within 2%. So a step is an
/// item rating, and the number beside it is the value of one stat that a
/// piece of that rating carries.
pub const RATING_TABLE: &str = "cbtStandardRatingInfo";
/// An item's effective item rating, and the stat values it adds when worn.
pub const ITEM_RATING: u64 = 0x4000_004f_191f_29c8;
pub const ITEM_STATS: u64 = 0x4000_0004_a4fa_ffdd;
pub const RATING_STAT_VALUE: u64 = 0x4000_0044_dcbf_d721;
pub const RATING_DAMAGE_VALUE: u64 = 0x4000_0044_dcbf_d722;
pub const RATING_HEALING_VALUE: u64 = 0x4000_0044_dcbf_d723;

/// What one rating buys, in the three kinds the client prices.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RatingStep {
    /// The value of one stat.
    pub stat: f32,
    /// The bonus damage.
    pub damage: f32,
    /// The bonus healing.
    pub healing: f32,
}

/// Every step of the three rating curves, one rating first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RatingTable {
    pub steps: Vec<RatingStep>,
}

impl RatingTable {
    /// Reads the three lists out of `cbtStandardRatingInfo`'s fields. A list
    /// that is missing leaves that number at nought rather than shifting the
    /// other two.
    pub fn from_fields(f: &Fields) -> Self {
        let list = |id: u64| -> Vec<f32> {
            f.fields
                .iter()
                .find(|field| field.id == id)
                .map(|field| match &field.value {
                    Value::List(items) => items
                        .iter()
                        .filter_map(|item| match item {
                            Value::Float(x) => Some(*x),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                })
                .unwrap_or_default()
        };
        let (stat, damage, healing) = (
            list(RATING_STAT_VALUE),
            list(RATING_DAMAGE_VALUE),
            list(RATING_HEALING_VALUE),
        );
        let steps = stat
            .iter()
            .enumerate()
            .map(|(i, stat)| RatingStep {
                stat: *stat,
                damage: damage.get(i).copied().unwrap_or_default(),
                healing: healing.get(i).copied().unwrap_or_default(),
            })
            .collect();
        RatingTable { steps }
    }

    /// What a rating of that size buys. A rating past the last step takes the
    /// last step, because the client's own curve ends there.
    pub fn at(&self, rating: i64) -> Option<RatingStep> {
        if rating < 1 {
            return None;
        }
        let last = self.steps.len().checked_sub(1)?;
        self.steps.get((rating as usize - 1).min(last)).copied()
    }

    /// The largest rating the table prices.
    pub fn max(&self) -> Option<RatingStep> {
        self.steps.last().copied()
    }
}

/// The table that ties an item's level and quality to its item rating, and
/// back again.
pub const ITEM_RATING_TABLE: &str = "itmRatingTablePrototype";
/// `itmRatings`: item level, then quality, to item rating.
pub const ITEM_RATINGS: u64 = 0x4000_0013_3983_4246;
/// `itmRatingToItemLevel`: quality, then item rating, to item level.
pub const RATING_TO_ITEM_LEVEL: u64 = 0x4000_0041_14b0_5ace;
/// The premium (green) item quality.
pub const QUALITY_PREMIUM: i64 = 3;

/// What an item's numbers are looked up by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ItemGrade {
    pub quality: i64,
    pub item_level: i64,
    /// The rating its record names; `None` when it names none.
    pub rating: Option<i64>,
}

impl ItemGrade {
    pub fn from_fields(f: &Fields) -> Self {
        let int = |id| field(&f.fields, id).and_then(int_value);
        ItemGrade {
            quality: int(ITEM_QUALITY).unwrap_or(1),
            item_level: int(ITEM_LEVEL).unwrap_or(1),
            rating: int(ITEM_RATING),
        }
    }
}

/// The install's item ratings by level and quality, both ways round.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemRatings {
    /// (item level, quality) to rating.
    pub by_level: std::collections::BTreeMap<(i64, i64), i64>,
    /// (quality, rating) to item level.
    pub to_level: std::collections::BTreeMap<(i64, i64), i64>,
}

impl ItemRatings {
    pub fn from_fields(f: &Fields) -> Self {
        let read = |id: u64| {
            let mut out = std::collections::BTreeMap::new();
            if let Some(Value::Map(rows)) = field(&f.fields, id) {
                for (outer, row) in rows {
                    let (Some(outer), Value::Map(row)) = (int_value(outer), row) else {
                        continue;
                    };
                    for (inner, value) in row {
                        if let (Some(inner), Some(value)) = (int_value(inner), int_value(value)) {
                            out.insert((outer, inner), value);
                        }
                    }
                }
            }
            out
        };
        ItemRatings {
            by_level: read(ITEM_RATINGS),
            to_level: read(RATING_TO_ITEM_LEVEL),
        }
    }

    /// The item rating level sync holds gear to at a combat level: a premium
    /// item's rating at that level.
    pub fn sync_limit(&self, level: u8) -> Option<i64> {
        self.by_level
            .get(&(i64::from(level), QUALITY_PREMIUM))
            .copied()
            .filter(|rating| *rating > 0)
    }

    /// The rating of an item: its record's own, or the table's for its level
    /// and quality.
    pub fn rating_of(&self, grade: ItemGrade) -> Option<i64> {
        grade.rating.or_else(|| {
            self.by_level
                .get(&(grade.item_level, grade.quality))
                .copied()
        })
    }

    /// An item held to the rating `limit`: the same quality at the item level
    /// that has that rating. An item at or under the limit is unchanged, and
    /// so is one with no rating or a quality the table lacks.
    pub fn limited(&self, grade: ItemGrade, limit: i64) -> ItemGrade {
        if self.rating_of(grade).is_none_or(|rating| rating <= limit) {
            return grade;
        }
        // A rating the quality skips takes the item level of the step below.
        let level = self
            .to_level
            .range((grade.quality, i64::MIN)..=(grade.quality, limit))
            .next_back()
            .or_else(|| {
                self.to_level
                    .range((grade.quality, limit)..=(grade.quality, i64::MAX))
                    .next()
            })
            .map(|(_, level)| *level);
        match level {
            Some(item_level) => ItemGrade {
                item_level: item_level.min(grade.item_level),
                rating: Some(limit),
                ..grade
            },
            None => grade,
        }
    }
}

/// Every area's own settings, `sysAreaInfoTablePrototype`: a map from the
/// area's internal name to a row.
pub const AREA_INFO_TABLE: &str = "sysAreaInfoTablePrototype";
pub const AREA_INFO_LIST: u64 = 0x4000_000e_ef60_b264;
/// The id of the area's folder. Some rows have none.
pub const AREA_INFO_ID: u64 = 0x4000_004d_9d6e_ff98;
/// The highest level a character fights at in the area.
pub const AREA_INFO_LEVEL_SYNC: u64 = 0x4000_0042_7f38_1fb1;

/// One area's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaInfo {
    pub name: String,
    pub id: Option<u64>,
    /// `None` where the area sets no limit.
    pub level_sync: Option<u8>,
}

/// The install's area settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AreaInfos {
    pub areas: Vec<AreaInfo>,
}

impl AreaInfos {
    pub fn from_fields(f: &Fields) -> Self {
        let Some(Value::Map(rows)) = field(&f.fields, AREA_INFO_LIST) else {
            return AreaInfos::default();
        };
        let areas = rows
            .iter()
            .filter_map(|(name, row)| {
                let (Value::Str(name), Value::Object(row)) = (name, row) else {
                    return None;
                };
                Some(AreaInfo {
                    name: name.clone(),
                    id: field(row, AREA_INFO_ID).and_then(ref_id),
                    level_sync: field(row, AREA_INFO_LEVEL_SYNC)
                        .and_then(int_value)
                        .and_then(|level| u8::try_from(level).ok())
                        .filter(|level| *level > 0),
                })
            })
            .collect();
        AreaInfos { areas }
    }

    /// The highest level a character fights at in the area whose folder is
    /// `id`; `None` without a limit. Rows that share an id and disagree take
    /// the lowest.
    pub fn level_sync(&self, id: &str) -> Option<u8> {
        let id: u64 = id.trim().parse().ok()?;
        self.areas
            .iter()
            .filter(|area| area.id == Some(id))
            .filter_map(|area| area.level_sync)
            .min()
    }
}

/// The client's own rating-to-stat rules. Two objects make the pair.
///
/// `modDerivedStatMappingList` maps a rating stat to a class, and that class
/// to the stats the rating feeds, each with the id of a rule. Its 124 rows
/// cover 56 rating-to-stat pairs over 73 classes, every player class and
/// companion class in the install. `modDerivedStatModifiersList` holds each
/// rule as a row per level 1 to 80: either a plain factor, or a coefficient
/// and a cap for the percentage stats.
///
/// The five classes the install's own class records name are resolved by the
/// caller; this module keeps the ids it is given.
pub const DERIVED_MAPPING: &str = "modDerivedStatMappingList";
/// The install's own stat names: `modStatData` holds a map of dotted name to
/// stat id, 472 entries, such as `stat.rtg.accuracy` and
/// `stat.cbt.melee.critical_chance`. Nothing here is guessed.
pub const STAT_DATA: &str = "modStatData";
pub const STAT_FQN_MAP: u64 = 0x4000_0005_4359_9a10;
pub const DERIVED_MODIFIERS: &str = "modDerivedStatModifiersList";
pub const DERIVED_MAP_TABLE: u64 = 0x4000_001c_efa0_4415;
pub const DERIVED_MAP_TARGET: u64 = 0x4000_001c_efa0_4410;
pub const DERIVED_MAP_RULE: u64 = 0x4000_004c_15b0_a303;
pub const DERIVED_MOD_RULES: u64 = 0x4000_004c_15b0_a302;
pub const DERIVED_MOD_FACTOR: u64 = 0x4000_001c_efa0_4411;
pub const DERIVED_MOD_COEFFICIENT: u64 = 0x4000_001c_efa0_4412;
pub const DERIVED_MOD_CAP: u64 = 0x4000_001c_efa0_4413;

/// One rule's numbers at one level. A rule that holds a factor is a plain
/// multiplication, such as a point of Endurance giving fourteen health. A
/// rule that holds a coefficient and a cap is one of the percentage stats.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DerivedRow {
    pub factor: Option<f32>,
    pub coefficient: Option<f32>,
    pub cap: Option<f32>,
}

/// A rating stat, the stat it feeds, and the rule that does the feeding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DerivedLink {
    pub class: u64,
    pub source: i64,
    pub target: i64,
    pub rule: i64,
}

/// The lowest level a rating is divided by when it is turned into a
/// percentage (`dcvRTGMinScaleLevel` on `dcvCombatSystemsPrototype`, 20 in
/// this build). A level 5 character's rating buys what a level 20
/// character's would. `swtor_prep::stats::diminishing` uses the same floor.
pub const RATING_MIN_SCALE_LEVEL: i64 = 20;

/// The client's rating-to-stat rules: which rating feeds which stat for a
/// class, and how much each level of it gives.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DerivedStats {
    pub links: Vec<DerivedLink>,
    /// Every rule, one row per level, lowest level first.
    pub rules: Vec<(i64, Vec<(i64, DerivedRow)>)>,
}

impl DerivedStats {
    /// Reads both objects. Either one being empty leaves the other's numbers
    /// readable but no value can be worked out, which `value` reports.
    pub fn from_fields(mapping: &Fields, modifiers: &Fields) -> Self {
        let mut links = Vec::new();
        for field in &mapping.fields {
            let Value::Map(sources) = &field.value else {
                continue;
            };
            for (source, by_class) in sources {
                let (Value::Int(source) | Value::Enum(source)) = source else {
                    continue;
                };
                let Value::Map(by_class) = by_class else {
                    continue;
                };
                for (class, targets) in by_class {
                    let (Value::Ref(class) | Value::Ref2(class)) = class else {
                        continue;
                    };
                    let Value::List(targets) = targets else {
                        continue;
                    };
                    for target in targets {
                        let Value::Object(inner) = target else {
                            continue;
                        };
                        let get = |id: u64| {
                            inner.iter().find(|field| field.id == id).map(|field| {
                                match &field.value {
                                    Value::Int(x) | Value::Enum(x) => Some(*x),
                                    _ => None,
                                }
                            })
                        };
                        let (Some(Some(target)), Some(Some(rule))) =
                            (get(DERIVED_MAP_TARGET), get(DERIVED_MAP_RULE))
                        else {
                            continue;
                        };
                        links.push(DerivedLink {
                            class: *class,
                            source: *source,
                            target,
                            rule,
                        });
                    }
                }
            }
        }
        let mut rules: Vec<(i64, Vec<(i64, DerivedRow)>)> = Vec::new();
        for field in &modifiers.fields {
            if field.id != DERIVED_MOD_RULES {
                continue;
            }
            let Value::Map(by_rule) = &field.value else {
                continue;
            };
            for (rule, levels) in by_rule {
                let (Value::Int(rule) | Value::Enum(rule)) = rule else {
                    continue;
                };
                let Value::Map(levels) = levels else { continue };
                let mut rows = Vec::new();
                for (level, row) in levels {
                    let (Value::Int(level) | Value::Enum(level)) = level else {
                        continue;
                    };
                    let Value::Object(inner) = row else { continue };
                    let number = |id: u64| {
                        inner.iter().find(|field| field.id == id).and_then(|field| {
                            match field.value {
                                Value::Float(x) => Some(x),
                                _ => None,
                            }
                        })
                    };
                    rows.push((
                        *level,
                        DerivedRow {
                            factor: number(DERIVED_MOD_FACTOR),
                            coefficient: number(DERIVED_MOD_COEFFICIENT),
                            cap: number(DERIVED_MOD_CAP),
                        },
                    ));
                }
                rows.sort_by_key(|(level, _)| *level);
                rules.push((*rule, rows));
            }
        }
        rules.sort_by_key(|(rule, _)| *rule);
        DerivedStats { links, rules }
    }

    /// The stats a rating feeds for a class.
    pub fn targets(&self, class: u64, source: i64) -> impl Iterator<Item = DerivedLink> + '_ {
        self.links
            .iter()
            .filter(move |link| link.class == class && link.source == source)
            .copied()
    }

    /// A rule's row for a level: its own row, or the last one below it.
    pub fn row(&self, rule: i64, level: i64) -> Option<DerivedRow> {
        let rows = self
            .rules
            .iter()
            .find(|(id, _)| *id == rule)
            .map(|(_, r)| r)?;
        rows.iter()
            .rev()
            .find(|(at, _)| *at <= level)
            .map(|(_, row)| *row)
    }

    /// What a rating buys, by the rule's own numbers. A rule with a factor
    /// multiplies the rating. A rule with a coefficient and a cap is one of
    /// the percentage stats, and is worked out the way the emulator that
    /// read these same two objects works it out:
    /// `cap * (1 - (1 - 0.01/cap) ^ (rating / (level * coefficient)))`.
    /// That form is not checked against the live game, so a percentage
    /// worked out here is a reading of the client's own numbers under one
    /// formula, not a number seen in the game.
    pub fn value(&self, rule: i64, level: i64, rating: f32) -> Option<f32> {
        let row = self.row(rule, level)?;
        if let Some(factor) = row.factor {
            return Some(rating * factor);
        }
        let (Some(coefficient), Some(cap)) = (row.coefficient, row.cap) else {
            return None;
        };
        // A level below the game's floor reads as the floor.
        let level = level.max(RATING_MIN_SCALE_LEVEL) as f32;
        let base = 1.0 - 0.01 / cap;
        let yards = rating / (level * coefficient);
        Some(cap * (1.0 - base.powf(yards)))
    }

    /// The stat ids this build gives a name to, worked out from the
    /// emulator's notes and the caps on each rule. A stat not named here is
    /// still read; it just has no name yet.
    pub fn stat_name(id: i64) -> Option<&'static str> {
        Some(match id {
            5 => "endurance",
            6 => "presence",
            8 => "health",
            21 | 22 => "kinetic and energy reduction",
            23 | 24 => "elemental and internal reduction",
            25 | 26 => "bonus damage",
            48 => "armor rating",
            114 | 120 => "critical chance",
            115 | 121 => "defence chance",
            116 | 122 => "critical chance",
            118 | 124 => "shield chance",
            119 | 125 => "shield absorption",
            129 => "force bonus damage",
            130 => "tech bonus damage",
            133 | 135 => "critical chance",
            155 => "power",
            158 => "force power",
            161 => "tech power",
            218 | 219 => "bonus healing",
            414 => "mastery",
            _ => return None,
        })
    }
}

#[cfg(test)]
mod table_tests {
    use super::*;

    #[test]
    fn the_armor_table_sums_a_whole_set() {
        let slots = |base: i64| {
            Value::Map(
                (1..=40)
                    .filter(|s| [5, 6, 7, 9, 10, 11, 13, 14, 40].contains(s))
                    .map(|s| (Value::Enum(s), Value::Int(base + s)))
                    .collect(),
            )
        };
        let f = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: ARMOR_TABLE_MAP,
                kind: 8,
                value: Value::Map(vec![(
                    Value::Int(ARMOR_MEDIUM),
                    Value::Map(vec![(
                        Value::Enum(3),
                        Value::Map(vec![
                            (Value::Int(1), slots(0)),
                            (Value::Int(50), slots(100)),
                        ]),
                    )]),
                )]),
            }],
        };
        let t = ArmorTable::from_fields(&f);
        // 5 + 6 + 7 + 9 + 10 + 11 + 13: slots 14 and 40 are not armour.
        assert_eq!(t.set_rating(ARMOR_MEDIUM, 3, 1), Some(61));
        assert_eq!(t.set_rating(ARMOR_MEDIUM, 3, 60), Some(761));
        assert_eq!(t.set_rating(ARMOR_HEAVY, 3, 60), None);
    }

    #[test]
    fn the_armor_table_looks_up_piece_ratings_with_fallbacks() {
        let slots = |base: i64| {
            Value::Map(vec![
                (Value::Enum(7), Value::Int(base + 7)),
                (Value::Enum(9), Value::Int(base + 9)),
                (Value::Enum(14), Value::Int(999)),
            ])
        };
        let f = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: ARMOR_TABLE_MAP,
                kind: 8,
                value: Value::Map(vec![
                    (
                        Value::Int(ARMOR_LIGHT),
                        Value::Map(vec![(
                            Value::Enum(2),
                            Value::Map(vec![(Value::Int(5), slots(20))]),
                        )]),
                    ),
                    (
                        Value::Int(ARMOR_MEDIUM),
                        Value::Map(vec![(
                            Value::Enum(3),
                            Value::Map(vec![
                                (Value::Int(1), slots(10)),
                                (Value::Int(10), slots(100)),
                            ]),
                        )]),
                    ),
                    (
                        Value::Int(ARMOR_HEAVY_STANDARD),
                        Value::Map(vec![(
                            Value::Enum(3),
                            Value::Map(vec![(Value::Int(1), slots(200))]),
                        )]),
                    ),
                ]),
            }],
        };
        let t = ArmorTable::from_fields(&f);
        // Exact weight, quality, level, and slot.
        assert_eq!(t.piece_rating(ARMOR_MEDIUM, 3, 10, 7), Some(107));
        // Level between rows picks the highest row <= level.
        assert_eq!(t.piece_rating(ARMOR_MEDIUM, 3, 15, 9), Some(109));
        // Missing quality falls back to quality 3 when present.
        assert_eq!(t.piece_rating(ARMOR_MEDIUM, 4, 1, 7), Some(17));
        // Missing quality and missing quality 3 falls back to nearest quality.
        assert_eq!(t.piece_rating(ARMOR_LIGHT, 5, 10, 7), Some(27));
        // Level below the first row falls back to the first row.
        assert_eq!(t.piece_rating(ARMOR_LIGHT, 2, 0, 9), Some(29));
        // ARMOR_HEAVY and ARMOR_HEAVY_STANDARD are interchangeable when one is absent.
        assert_eq!(t.piece_rating(ARMOR_HEAVY_STANDARD, 3, 1, 7), Some(207));
        assert_eq!(t.piece_rating(ARMOR_HEAVY, 3, 1, 7), Some(207));
        // Non-armour slots and unknown weights return None.
        assert_eq!(t.piece_rating(ARMOR_MEDIUM, 3, 10, 14), None);
        assert_eq!(t.piece_rating(ARMOR_ADAPTIVE, 3, 10, 7), None);
    }

    #[test]
    fn an_area_names_the_level_it_holds_characters_to() {
        let fl = |id, value| Field { id, kind: 0, value };
        let row = |name: &str, fields: Vec<Field>| (Value::Str(name.into()), Value::Object(fields));
        let table = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![fl(
                AREA_INFO_LIST,
                Value::Map(vec![
                    row(
                        "start",
                        vec![
                            fl(AREA_INFO_ID, Value::Ref(4_611_686_022_825_732_973)),
                            fl(AREA_INFO_LEVEL_SYNC, Value::Int(12)),
                        ],
                    ),
                    row("fleet", vec![fl(AREA_INFO_ID, Value::Ref(7))]),
                    row(
                        "zero",
                        vec![
                            fl(AREA_INFO_ID, Value::Ref(8)),
                            fl(AREA_INFO_LEVEL_SYNC, Value::Int(0)),
                        ],
                    ),
                    row("no_id", vec![fl(AREA_INFO_LEVEL_SYNC, Value::Int(50))]),
                ]),
            )],
        };
        let areas = AreaInfos::from_fields(&table);
        assert_eq!(areas.areas.len(), 4);
        assert_eq!(areas.level_sync("4611686022825732973"), Some(12));
        for unlimited in ["7", "8", "9", "arena", ""] {
            assert_eq!(areas.level_sync(unlimited), None, "{unlimited}");
        }
    }

    #[test]
    fn an_item_over_the_limit_drops_to_that_ratings_item_level() {
        let fl = |id, value| Field { id, kind: 0, value };
        let map = |rows: &[(i64, &[(i64, i64)])]| {
            Value::Map(
                rows.iter()
                    .map(|(outer, row)| {
                        let row = row
                            .iter()
                            .map(|(k, v)| (Value::Int(*k), Value::Int(*v)))
                            .collect();
                        (Value::Int(*outer), Value::Map(row))
                    })
                    .collect(),
            )
        };
        let ratings = ItemRatings::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(
                    ITEM_RATINGS,
                    map(&[(10, &[(3, 40), (5, 48)]), (80, &[(3, 320), (5, 336)])]),
                ),
                fl(
                    RATING_TO_ITEM_LEVEL,
                    map(&[(3, &[(40, 10), (320, 80)]), (5, &[(38, 8), (48, 10)])]),
                ),
            ],
        });
        assert_eq!(ratings.sync_limit(10), Some(40));
        assert_eq!(ratings.sync_limit(11), None);
        let grade = |quality, item_level, rating| ItemGrade {
            quality,
            item_level,
            rating,
        };
        // Its rating comes from the table when its record names none.
        assert_eq!(
            ratings.limited(grade(3, 80, None), 40),
            grade(3, 10, Some(40))
        );
        // Artifact quality skips rating 40, so it takes the step below.
        assert_eq!(
            ratings.limited(grade(5, 80, Some(336)), 40),
            grade(5, 8, Some(40))
        );
        // At the limit, or of a quality the table lacks: unchanged.
        for same in [grade(3, 10, Some(40)), grade(9, 80, Some(336))] {
            assert_eq!(ratings.limited(same, 40), same);
        }
    }

    #[test]
    fn a_weapon_item_names_its_kind_quality_and_item_level() {
        let fl = |id: u64, value: Value| Field { id, kind: 0, value };
        let f = Fields {
            header_ids: vec![],
            class: 161,
            fields: vec![
                fl(ITEM_LEVEL, Value::Int(1)),
                fl(ITEM_QUALITY, Value::Enum(2)),
                fl(ITEM_WEAPON_SPEC, Value::Ref(0xe000_5423_10e1_2851)),
            ],
        };
        assert_eq!(
            WeaponItem::from_fields(&f),
            Some(WeaponItem {
                spec: 0xe000_5423_10e1_2851,
                quality: 2,
                item_level: 1
            })
        );
        let no_weapon = Fields {
            header_ids: vec![],
            class: 161,
            fields: vec![fl(ITEM_LEVEL, Value::Int(1))],
        };
        assert_eq!(WeaponItem::from_fields(&no_weapon), None);
    }

    #[test]
    fn the_weapon_table_reads_damage_by_kind_quality_and_level() {
        let row = |min: f32, max: f32| {
            Value::Map(vec![
                (Value::Enum(STAT_DAMAGE_MAX), Value::Float(max)),
                (Value::Enum(STAT_DAMAGE_MIN), Value::Float(min)),
                (Value::Enum(158), Value::Float(42.0)),
            ])
        };
        let f = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: WEAPON_TABLE_MAP,
                kind: 8,
                value: Value::Map(vec![(
                    Value::Ref(0xe000_34eb_16dd_a0f6),
                    Value::Map(vec![
                        (
                            Value::Enum(1),
                            Value::Map(vec![
                                (Value::Int(1), row(22.0, 34.0)),
                                (Value::Int(10), row(60.0, 90.0)),
                            ]),
                        ),
                        (
                            Value::Enum(3),
                            Value::Map(vec![(Value::Int(1), row(49.0, 60.0))]),
                        ),
                    ]),
                )]),
            }],
        };
        let t = WeaponTable::from_fields(&f);
        let saber = 0xe000_34eb_16dd_a0f6;
        assert_eq!(
            t.damage(saber, 1, 1),
            Some(WeaponDamage {
                min: 22.0,
                max: 34.0,
                // The row's Force power (stat 158) comes along.
                force_power: 42.0,
                ..Default::default()
            })
        );
        // Between levels the row below is read; a missing quality falls to
        // the nearest one under it.
        assert_eq!(t.damage(saber, 1, 15).map(|d| d.max), Some(90.0));
        assert_eq!(t.damage(saber, 2, 1).map(|d| d.min), Some(22.0));
        assert_eq!(t.damage(saber, 5, 1).map(|d| d.min), Some(49.0));
        assert_eq!(t.damage(1, 1, 1), None, "an unknown weapon kind");
    }

    #[test]
    fn the_shield_table_reads_its_tiers() {
        let row = |chance: f32, absorb: f32| {
            Value::Object(vec![
                Field {
                    id: SHIELD_MELEE_CHANCE,
                    kind: 4,
                    value: Value::Float(chance),
                },
                Field {
                    id: SHIELD_RANGE_CHANCE,
                    kind: 4,
                    value: Value::Float(chance),
                },
                Field {
                    id: SHIELD_MELEE_ABSORB,
                    kind: 4,
                    value: Value::Float(absorb),
                },
                Field {
                    id: SHIELD_RANGE_ABSORB,
                    kind: 4,
                    value: Value::Float(absorb),
                },
                Field {
                    id: SHIELD_TECH_CHANCE,
                    kind: 4,
                    value: Value::Float(chance),
                },
                Field {
                    id: SHIELD_FORCE_CHANCE,
                    kind: 4,
                    value: Value::Float(chance),
                },
                Field {
                    id: SHIELD_TECH_ABSORB,
                    kind: 4,
                    value: Value::Float(absorb),
                },
                Field {
                    id: SHIELD_FORCE_ABSORB,
                    kind: 4,
                    value: Value::Float(absorb),
                },
            ])
        };
        // A tier maps a level to that level's row; every level holds the
        // same numbers, as the install's own table does.
        let tier = |absorb: f32| {
            Value::Map(vec![
                (Value::Int(1), row(0.05, absorb)),
                (Value::Int(50), row(0.05, absorb)),
            ])
        };
        let f = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: SHIELD_STAT_MAP,
                kind: 8,
                value: Value::Map(vec![
                    (
                        Value::Int(-3325415850905959312),
                        Value::Map(vec![
                            (Value::Int(2), tier(0.18)),
                            (Value::Int(1), tier(0.15)),
                        ]),
                    ),
                    (
                        // `focus` carries a rating and no chance, so it adds
                        // no tier.
                        Value::Int(3927728356064183411),
                        Value::Map(vec![(
                            Value::Int(1),
                            Value::Object(vec![Field {
                                id: 1,
                                kind: 4,
                                value: Value::Float(42.0),
                            }]),
                        )]),
                    ),
                ]),
            }],
        };
        let t = ShieldTable::from_fields(&f);
        assert_eq!(t.tiers.len(), 2);
        assert_eq!(t.tier(2).unwrap().melee_absorb, 0.18);
        assert_eq!(t.tier(2).unwrap().range_absorb, 0.18);
        assert_eq!(
            t.first().unwrap().melee_absorb,
            0.15,
            "the lowest tier first"
        );
        assert_eq!(t.first().unwrap().melee_chance, 0.05);
        assert_eq!(t.first().unwrap().tech_chance, 0.05);
        assert_eq!(t.first().unwrap().force_chance, 0.05);
        assert_eq!(t.tier(3), None);
        // A `shield` off-hand blocks by its quality; a `focus` does not.
        const SHIELD: i64 = -3325415850905959312;
        assert_eq!(t.by_spec.len(), 1);
        assert_eq!(t.for_off_hand(SHIELD, 1).unwrap().melee_absorb, 0.15);
        assert_eq!(t.for_off_hand(SHIELD, 2).unwrap().melee_absorb, 0.18);
        assert_eq!(
            t.for_off_hand(SHIELD, 7).unwrap().melee_absorb,
            0.18,
            "a missing quality reads as the highest one below it"
        );
        assert_eq!(t.for_off_hand(3927728356064183411, 1), None);
        let empty = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![],
        };
        assert_eq!(ShieldTable::from_fields(&empty).tiers.len(), 0);
    }

    #[test]
    fn reads_a_standard_table() {
        let levels = |base: i64| {
            Value::Map(
                (1..=3)
                    .map(|l| (Value::Int(l), Value::Int(base * l)))
                    .collect(),
            )
        };
        let f = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: 1,
                kind: 8,
                value: Value::Map(vec![
                    (Value::Int(3), levels(100)),
                    (Value::Int(2), levels(10)),
                ]),
            }],
        };
        let t = StandardTable::from_fields(&f);
        assert_eq!(t.by_key.len(), 2);
        assert_eq!(t.get(2, 3), Some(30));
        assert_eq!(t.get(3, 1), Some(100));
        assert_eq!(t.get(9, 1), None);
        assert_eq!(t.keys(), vec![2, 3]);
        assert_eq!(t.levels(), vec![1, 2, 3]);
    }

    #[test]
    fn a_level_between_rows_reads_the_one_below() {
        let f = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: 1,
                kind: 8,
                value: Value::Map(vec![(
                    Value::Int(4),
                    Value::Map(vec![
                        (Value::Int(10), Value::Int(500)),
                        (Value::Int(20), Value::Int(900)),
                    ]),
                )]),
            }],
        };
        let t = StandardTable::from_fields(&f);
        assert_eq!(t.at(4, 20), Some(900));
        assert_eq!(t.at(4, 27), Some(900), "past the last row, the last row");
        assert_eq!(t.at(4, 15), Some(500));
        assert_eq!(t.at(4, 9), None, "before the first row is nothing");
        assert_eq!(t.at(5, 20), None, "an absent key is nothing");
    }
}

// --- NPC combat and movement fields ------------------------------------

pub const NPC_MIN_LEVEL: u64 = 0x4000_0000_27bd_a14b;
pub const NPC_MAX_LEVEL: u64 = 0x4000_0000_27bd_a14c;
pub const NPC_LEVEL_OFFSET: u64 = 0x4000_0003_b975_6bb5;
pub const NPC_LEVEL_SCALING_MIN: u64 = 0x4000_004e_ca7b_53c9;
pub const NPC_LEVEL_SCALING_MAX: u64 = 0x4000_004e_ca7b_53ca;
pub const NPC_TOUGHNESS: u64 = 0x4000_0005_618e_c27c;
pub const NPC_FACTION: u64 = 0x4000_0009_7e10_ebab;
pub const NPC_CLASS_PACKAGE: u64 = 0x4000_000a_731c_d8c0;
pub const NPC_MOVEMENT_PACKAGE: u64 = 0x4000_0007_ee70_d683;
pub const NPC_WANDER_PACKAGE: u64 = 0x4000_0007_f6b3_b43c;
pub const NPC_AGGRO_PACKAGE: u64 = 0x4000_0007_f6b3_b43d;
pub const NPC_AGGRESSIVE: u64 = 0x4000_0008_2cfb_e217;
pub const NPC_SCALE_ADJUSTMENT: u64 = 0x4000_0008_2de6_de5a;
pub const NPC_SPECIE_SCALE: u64 = 0x4000_000b_c1a9_60b7;
pub const NPC_IDLE_ANIMATION_CLASS: u64 = 0x4000_0005_14be_c135;
pub const NPC_IDLE_PACKAGE_SPEC: u64 = 0x4000_0008_7e55_1418;
pub const NPC_IDLE_PACKAGE_ANIM: u64 = 0x4000_0008_7e55_1419;
pub const NPC_IDLE_PACKAGE_EPP: u64 = 0x4000_0008_7e55_141a;
pub const NPC_IDLE_PACKAGE_WEAPON_MODE: u64 = 0x4000_0008_7e55_141b;
pub const NPC_IDLE_PACKAGE_MAP: u64 = 0x4000_0008_7e55_141d;
pub const NPC_LIST_SPAWNER_IDLE_ANIMATIONS: u64 = 0x4000_0040_727d_7742;
pub const NPC_VENDOR_PACKAGES: u64 = 0x4000_0003_7c4d_e713;
pub const NPC_VENDOR_REPAIR: u64 = 0x4000_0003_9e3b_34a7;
pub const NPC_LOOT_PACKAGES: u64 = 0x4000_0042_956d_8c70;

pub const CHR_SPECIES_SCALE_PROTOTYPE: &str = "chrSpeciesScalePrototype";
pub const CHR_SPECIES_SCALE_LOOKUP: u64 = 0x4000_000b_c1a9_60b8;
pub const CHR_SPECIES_NAME_LOOKUP: u64 = 0x4000_000b_c1a9_60b9;
pub const CHR_FACTION_PACKAGES_PROTOTYPE: &str = "chrFactionPackagesPrototype";
pub const CHR_FACTION_SPEC_TO_PACKAGE_MAP: u64 = 0x4000_0009_6d06_6cd8;
pub const CHR_FACTION_REPUBLIC_ATTITUDE: u64 = 0x4000_0008_d92e_86be;
pub const CHR_FACTION_EMPIRE_ATTITUDE: u64 = 0x4000_0008_d92e_86bf;
pub const CBT_FACTION_STRING: u64 = 0x4000_000a_f2f8_7997;
pub const CHR_FACTION_OPPOSING_FACTIONS: u64 = 0x4000_000b_93ae_bf77;
pub const CHR_FACTION_DEFENDED_FACTIONS: u64 = 0x4000_0009_6d06_6cda;
pub const CHR_FACTION_DEAL_REAL_DAMAGE_TO_NPCS: u64 = 0x4000_0009_930c_01b7;
/// The prototype that holds every body spec, and its fields: the map from a
/// spec's id to the spec, the spec's name, and how far its body reaches from
/// its centre in tens of metres.
pub const CHR_SPEC_PROTOTYPE: &str = "chrSpecPrototype";
pub const CHR_SPEC_LOOKUP: u64 = 0x4000_000f_c457_6e82;
pub const CHR_SPEC_NAME: u64 = 0x4000_000f_c457_6e83;
pub const CHR_SPEC_MELEE_DISTANCE: u64 = 0x4000_000a_1082_3b5c;
/// The packages an NPC record names for itself (`npcAbilityPackages`, a list
/// of `apn.*` ids), beside the one its class package names.
pub const NPC_ABILITY_PACKAGES: u64 = 0x4000_004e_c802_b2a8;
pub const CHR_ABILITY_PACKAGE: u64 = 0x4000_000a_1d72_ea3a;
pub const ABL_PACKAGE_ABILITIES_LIST: u64 = 0x4000_0009_f478_7f5b;
pub const SPN_ENCOUNTER_SPAWNER_IDS_TO_FQNS: u64 = 0x4000_0003_d9a5_2ab9;
pub const SPN_ENCOUNTER_AGGRO_DELAY_MIN: u64 = 0x4000_000b_1f26_4a1a;
pub const SPN_ENCOUNTER_AGGRO_DELAY_MAX: u64 = 0x4000_000b_1f26_4a1b;
pub const SPN_ENCOUNTER_MUSIC_COMBAT_MAIN: u64 = 0x4000_0007_00a1_ed6a;
pub const SPN_ENCOUNTER_MUSIC_COMBAT_SUCCESS: u64 = 0x4000_0007_00a1_ed6b;
pub const SPN_ENCOUNTER_MUSIC_COMBAT_INTRO: u64 = 0x4000_0007_00a1_ed68;
pub const SPN_ENCOUNTER_MAX_ALIVE: u64 = 0x4000_0004_382d_9b19;
/// `true` on the world's standing mob encounters; dynamic-event encounters
/// leave it out. Its name is not known: read as "this encounter respawns".
pub const SPN_ENCOUNTER_WORLD_MOB: u64 = 0x4000_0004_1b1b_e4f1;

// --- Player class and discipline fields --------------------------------

pub const CHR_CLASS_DATA_NAME: u64 = 0x4000_0006_a071_4724;
pub const CHR_CLASS_DATA_NAME_ID: u64 = 0x4000_000a_a98c_b2d7;
pub const CHR_CLASS_DATA_POOL_PKG_ID: u64 = 0x4000_0042_7551_a394;
pub const CHR_CLASS_DATA_MOVEMENT_PACKAGE: u64 = 0x4000_0007_ee70_d680;
pub const CHR_CLASS_DATA_PREFER_RANGED: u64 = 0x4000_0008_2d01_fc99;
pub const CHR_ADV_CLASS_DATA_NAME_ID: u64 = 0x4000_000a_a98c_b2db;
pub const CHR_ADV_CLASS_DEFAULT_STORY_CLASS_ID: u64 = 0x4000_0010_520a_4768;
pub const CHR_ADV_CLASS_DATA_WEAPON_LOCKBOX: u64 = 0x4000_0035_5793_5d10;
pub const CHR_ADV_CLASS_DATA_ICON: u64 = 0x4000_0041_aacd_2810;
pub const CHR_ADV_CLASS_DATA_PUBLIC_NAME: u64 = 0x4000_004e_2b4a_ea98;
pub const CHR_ADV_CLASS_DATA_HEALER: u64 = 0x4000_0108_3133_2741;
pub const CHR_ADV_CLASS_DATA_TANK: u64 = 0x4000_0108_3133_2742;
pub const CHR_ADV_CLASS_DATA_DPS: u64 = 0x4000_0108_3133_2743;
/// `chrAdvancedClassMirrorAdvancedClassId`. It names the advanced class with
/// the same kit on the other faction. Commando points at Mercenary, for one.
pub const CHR_ADV_CLASS_MIRROR_ADVANCED_CLASS_ID: u64 = 0x4000_03d2_5f81_b760;
/// `chrAdvancedClassDataClassImage`. It holds the path of the large picture
/// the character sheet shows for the advanced class.
pub const CHR_ADV_CLASS_DATA_CLASS_IMAGE: u64 = 0x4000_0041_fc3f_d580;
/// `chrAdvancedClassRequirements`. It is a map keyed by story class id. Each
/// value is an embedded object holding the requirement fields below.
pub const CHR_ADV_CLASS_REQUIREMENTS: u64 = 0x4000_0044_b45a_ce77;
/// `chrAdvancedClassRequirementStoryClassId`. It sits inside each
/// requirement object and names the story class allowed to take the style.
pub const CHR_ADV_CLASS_REQUIREMENT_STORY_CLASS_ID: u64 = 0x4000_0044_b45a_ce72;
/// `chrAdvancedClassRequirementLegacyUnlock`. It sits inside a requirement
/// object when that story class also needs a legacy unlock first.
pub const CHR_ADV_CLASS_REQUIREMENT_LEGACY_UNLOCK: u64 = 0x4000_0044_badb_ff8c;
/// A list of enum values inside each requirement object. Its name is not
/// known. The install leaves it empty for the advanced class's own story
/// class and puts a single 2 in it for every other story class.
pub const CHR_ADV_CLASS_REQUIREMENT_UNNAMED_FLAGS: u64 = 0x4000_0046_4733_02c3;

pub const DIS_DISCIPLINE_UI_ICON: u64 = 0x4000_0041_fc3c_7a20;
pub const DIS_DISCIPLINE_ROLE: u64 = 0x4000_004d_7226_ad1b;
pub const DIS_DISCIPLINE_PACKAGE_NAME: u64 = 0x4000_004f_86c3_668c;
pub const DIS_DISCIPLINE_TAB_NAME: u64 = 0x4000_004f_86c3_668d;
pub const DIS_DISCIPLINE_PACKAGE_IDS: u64 = 0x4000_004f_86c3_668e;
pub const DIS_DISCIPLINE_IS_RANGED: u64 = 0x4000_0044_f527_8d32;
pub const DIS_DISCIPLINE_USES_TECH: u64 = 0x4000_03d2_4eef_77c0;
/// `disDisciplineUtilityPackageId`. It names the `apc.*` package that holds
/// the discipline's utility abilities.
pub const DIS_DISCIPLINE_UTILITY_PACKAGE_ID: u64 = 0x4000_004f_86c3_668f;
/// `disDisciplineUnlockLevelToListOfUtilityChoices`. It maps each choice
/// level to the three utility bits offered at that level.
pub const DIS_DISCIPLINE_UNLOCK_LEVEL_TO_UTILITY_CHOICES: u64 = 0x4000_03d2_4eef_77c1;
/// `disDisciplineUtilityBitToUnlockedAsset`. It maps each utility bit to the
/// ability that the bit grants.
pub const DIS_DISCIPLINE_UTILITY_BIT_TO_UNLOCKED_ASSET: u64 = 0x4000_03d2_4eef_77c2;
/// `disDisciplineUnlockedAssetToUtilityBit`. It is the reverse of the map
/// above, from ability id to utility bit.
pub const DIS_DISCIPLINE_UNLOCKED_ASSET_TO_UTILITY_BIT: u64 = 0x4000_03d2_4eef_77c3;
/// `disDisciplineUtilityBitToUnlockLevel`. It maps each utility bit to the
/// level at which a player can choose it.
pub const DIS_DISCIPLINE_UTILITY_BIT_TO_UNLOCK_LEVEL: u64 = 0x4000_03d2_4fe9_6820;
/// `disDisciplineUnlockLevelToDefaultUtilityBit`. It maps each choice level
/// to the utility bit chosen when the player has not picked one.
pub const DIS_DISCIPLINE_UNLOCK_LEVEL_TO_DEFAULT_UTILITY_BIT: u64 = 0x4000_03d2_5f9e_1900;
/// `disDisciplineUpgradedAbilities`. It lists the abilities the discipline
/// upgrades.
pub const DIS_DISCIPLINE_UPGRADED_ABILITIES: u64 = 0x4000_03d2_5f9e_1901;
/// `disDisciplineOffRole`. It uses the same role enum as
/// `DIS_DISCIPLINE_ROLE`, where 2 is healer, 3 is tank and 4 is damage.
pub const DIS_DISCIPLINE_OFF_ROLE: u64 = 0x4000_0044_f527_8d30;
/// `disDisciplineRoleDetailsId`. It is stored as a reference, but its value
/// has the shape of a string table id rather than a game object id.
pub const DIS_DISCIPLINE_ROLE_DETAILS_ID: u64 = 0x4000_0044_b8f3_9070;

// --- World / area map container fields ---------------------------------

pub const MAP_DATA_CONTAINER_AREA_ID: u64 = 0x4000_0008_a797_3662;
pub const MAP_DATA_CONTAINER_MAP_DATA_LIST: u64 = 0x4000_0005_b5f9_c772;
pub const MAP_NAME: u64 = 0x4000_0000_6225_006b;
pub const MAP_PAGE_MIN_COORD: u64 = 0x4000_0000_6225_006f;
pub const MAP_PAGE_MAX_COORD: u64 = 0x4000_0000_6225_0070;
pub const MAP_PAGE_MINI_MAX_COORD: u64 = 0x4000_0004_0ccc_4256;
/// A page's own id: FNV-1a (64-bit) of its `mapName` in upper case.
pub const MAP_PAGE_ID: u64 = 0x4000_001c_bafd_9c83;
/// The id of the page this one sits in (an interior's parent is the
/// overworld); absent on the area's top page.
pub const MAP_PAGE_PARENT: u64 = 0x4000_001c_bafd_9c86;
/// The trigger boxes that show this page: a map from each box's name hash
/// (FNV-1a of the instance name in upper case) to `true`. A box's name need
/// not be the page's (`map_int_jedi_temple_fl01` shows
/// `map_int_jedi_temple_floor01`).
pub const MAP_PAGE_TRIGGERS: u64 = 0x4000_0030_679d_7330;
/// The map tags a page answers to: the tags an area's map notes name in
/// `mpnMapTags` to show on it (the Tython overworld page answers to
/// `map_tython_overworld`).
pub const MAP_PAGE_TAGS: u64 = 0x4000_0003_b970_d7b7;
/// The id of a page's display name in the `str.sys.worldmap` table (Tython's
/// overworld: "Tython"; `map_int_gnarls_retreat`: "Masters' Retreat").
pub const MAP_PAGE_NAME_STRING: u64 = 0x4000_0000_858f_c65e;

/// The hash `mapdata` files names under: FNV-1a (64-bit) of the name in upper
/// case.
pub fn map_name_hash(name: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h ^= u64::from(b.to_ascii_uppercase());
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}
pub const MAP_PAGE_MINI_MIN_COORD: u64 = 0x4000_0004_0ccc_4257;
/// `mapUseParentMinimaps`: the page draws its minimap from its parent page's
/// minimap tiles rather than its own.
pub const MAP_USE_PARENT_MINIMAPS: u64 = 0x4000_0012_7546_bf48;
pub const MAP_MOUNT_ALLOWED: u64 = 0x4000_0010_7abb_7447;
pub const MAP_IS_HEROIC: u64 = 0x4000_001c_eea5_de83;

/// One map page inside `mapDataContainerMapDataList`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapPage {
    pub map_name: String,
    pub min_coord: Option<[f32; 3]>,
    pub max_coord: Option<[f32; 3]>,
    pub mini_min_coord: Option<[f32; 3]>,
    pub mini_max_coord: Option<[f32; 3]>,
    /// [`MAP_USE_PARENT_MINIMAPS`].
    pub use_parent_minimaps: bool,
    /// [`MAP_PAGE_ID`].
    pub id: Option<u64>,
    /// [`MAP_PAGE_PARENT`].
    pub parent: Option<u64>,
    /// [`MAP_PAGE_TRIGGERS`]: the name hashes of the boxes that show it.
    pub triggers: Vec<u64>,
    /// [`MAP_PAGE_TAGS`].
    pub tags: Vec<String>,
    /// [`MAP_PAGE_NAME_STRING`].
    pub name_string: Option<u64>,
}

/// Extracts the 64-bit area id (`mapDataContainerAreaID`) from a `world.*`
/// GOM object's fields.
pub fn area_id_from_world_fields(f: &Fields) -> Option<u64> {
    f.fields
        .iter()
        .find(|field| field.id == MAP_DATA_CONTAINER_AREA_ID)
        .and_then(|field| ref_id(&field.value))
}

/// Area rules and coordinate bounds decoded from a `world.*` GOM object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldAreaMeta {
    pub area_id: Option<u64>,
    pub map_name: Option<String>,
    pub mount_allowed: bool,
    pub is_heroic: bool,
    pub min_coord: Option<[f32; 3]>,
    pub max_coord: Option<[f32; 3]>,
    pub pages: Vec<MapPage>,
}

impl WorldAreaMeta {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (MAP_DATA_CONTAINER_AREA_ID, v) => out.area_id = ref_id(v),
                (MAP_NAME, Value::Str(s)) => out.map_name = Some(s.clone()),
                (MAP_MOUNT_ALLOWED, Value::Bool(b)) => out.mount_allowed = *b,
                (MAP_IS_HEROIC, Value::Bool(b)) => out.is_heroic = *b,
                (MAP_PAGE_MIN_COORD, Value::Vec3(v)) => out.min_coord = Some(*v),
                (MAP_PAGE_MAX_COORD, Value::Vec3(v)) => out.max_coord = Some(*v),
                (MAP_DATA_CONTAINER_MAP_DATA_LIST, Value::List(items)) => {
                    for item in items {
                        let Value::Object(sub) = item else {
                            continue;
                        };
                        let mut page = MapPage::default();
                        for sf in sub {
                            match (sf.id, &sf.value) {
                                (MAP_NAME, Value::Str(s)) => page.map_name = s.clone(),
                                (MAP_PAGE_MIN_COORD, Value::Vec3(v)) => page.min_coord = Some(*v),
                                (MAP_PAGE_MAX_COORD, Value::Vec3(v)) => page.max_coord = Some(*v),
                                (MAP_PAGE_MINI_MIN_COORD, Value::Vec3(v)) => {
                                    page.mini_min_coord = Some(*v)
                                }
                                (MAP_PAGE_MINI_MAX_COORD, Value::Vec3(v)) => {
                                    page.mini_max_coord = Some(*v)
                                }
                                (MAP_USE_PARENT_MINIMAPS, Value::Bool(b)) => {
                                    page.use_parent_minimaps = *b
                                }
                                (MAP_PAGE_ID, Value::Int(v)) => page.id = Some(*v as u64),
                                (MAP_PAGE_PARENT, Value::Int(v)) => page.parent = Some(*v as u64),
                                (MAP_PAGE_NAME_STRING, Value::Int(v)) => {
                                    page.name_string = Some(*v as u64)
                                }
                                (MAP_PAGE_TAGS, Value::List(items)) => {
                                    page.tags = items
                                        .iter()
                                        .filter_map(|v| match v {
                                            Value::Str(s) => Some(s.to_ascii_lowercase()),
                                            _ => None,
                                        })
                                        .collect();
                                }
                                (MAP_PAGE_TRIGGERS, Value::Map(entries)) => {
                                    page.triggers = entries
                                        .iter()
                                        .filter_map(|(k, _)| match k {
                                            Value::Int(h) => Some(*h as u64),
                                            _ => None,
                                        })
                                        .collect();
                                }
                                _ => {}
                            }
                        }
                        if !page.map_name.is_empty() {
                            out.pages.push(page);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
}

// --- NPC appearance soundsets (`npp.*`) and spawner animations (`spn.*`) -

pub const NPP_SOUND_PACKAGE: u64 = 0x4000_0008_7545_c2fb;
pub const NPP_MOVEMENT_SOUNDSET_OVERRIDE: u64 = 0x4000_000c_d8c3_6ec8;
pub const NPP_ARMOR_SOUNDSET_OVERRIDE: u64 = 0x4000_000c_d8c3_6ec9;
pub const NPP_VOCAL_SOUNDSET_OVERRIDE: u64 = 0x4000_000c_d8c3_6ecc;
/// The effect the character's voice is played with. It is the 64-bit FNV-1a
/// hash of the effect's name in capitals.
pub const NPP_VOICE_EFFECT_OVERRIDE: u64 = 0x4000_000f_2479_eb37;
pub const SND_SOUNDSET_PACKAGE_SOUNDSETS: u64 = 0x4000_0008_7545_c2f3;
/// What a blow on the character sounds like: `flesh` or `metal`, in either case.
pub const SND_SOUNDSET_PACKAGE_IMPACT_CLASS: u64 = 0x4000_0008_7545_c2f4;
pub const SND_SOUNDSET_PACKAGE_RECORDS: u64 = 0x4000_0008_7545_c2f8;
pub const SND_SOUNDSET_PACKAGE_SPEC: u64 = 0x4000_0008_7545_c2f9;
pub const SPN_ENTRY_ANIMATION: u64 = 0x4000_0029_d8fc_e7f9;
pub const SPN_IDLE_ANIMATION_INDICES: u64 = 0x4000_0040_727d_7741;
pub const SPN_HAS_PATH: u64 = 0x4000_0002_aa61_0b6a;
pub const SPN_PATH_LIST: u64 = 0x4000_0002_aa61_0b70;
pub const SPN_NPC_PATH_SPEED: u64 = 0x4000_0005_da8c_9272;
pub const SPN_WANDER_PACKAGE: u64 = 0x4000_0009_b2f1_07c2;
pub const SPN_HYDRA_SCRIPT: u64 = 0x4000_000a_4fa1_4a23;

/// Voice, armor, and movement soundset overrides decoded from an `npp.*` record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NppSoundsets {
    pub sound_package: Option<String>,
    pub armor_soundset: Option<String>,
    pub movement_soundset: Option<String>,
    pub vocal_soundset_override: Option<String>,
    /// The voice's effect ([`NPP_VOICE_EFFECT_OVERRIDE`]), when the record
    /// names one.
    pub voice_effect: Option<i64>,
}

impl NppSoundsets {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (NPP_SOUND_PACKAGE, Value::Str(s)) => out.sound_package = Some(s.clone()),
                (NPP_ARMOR_SOUNDSET_OVERRIDE, Value::Str(s)) => {
                    out.armor_soundset = Some(s.clone())
                }
                (NPP_MOVEMENT_SOUNDSET_OVERRIDE, Value::Str(s)) => {
                    out.movement_soundset = Some(s.clone())
                }
                (NPP_VOICE_EFFECT_OVERRIDE, Value::Int(style)) if *style != 0 => {
                    out.voice_effect = Some(*style)
                }
                (NPP_VOCAL_SOUNDSET_OVERRIDE, Value::Map(entries)) => {
                    const EN_US_KEY: i64 = 7006995385239018265;
                    let en_us = entries.iter().find_map(|(k, v)| match (k, v) {
                        (Value::Int(EN_US_KEY), Value::Str(s)) if !s.trim().is_empty() => {
                            Some(s.trim().to_string())
                        }
                        _ => None,
                    });
                    out.vocal_soundset_override = en_us.or_else(|| {
                        entries.iter().find_map(|(_, v)| match v {
                            Value::Str(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                            _ => None,
                        })
                    });
                }
                _ => {}
            }
        }
        out
    }
}

/// Idle animation indices and entry animation reference decoded from a `spn.*` record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpawnerAnim {
    pub idle_indices: Vec<i64>,
    pub entry_animation: Option<u64>,
}

impl SpawnerAnim {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (SPN_ENTRY_ANIMATION, v) => out.entry_animation = ref_id(v),
                (SPN_IDLE_ANIMATION_INDICES, Value::List(items)) => {
                    out.idle_indices = items.iter().filter_map(int_value).collect();
                }
                _ => {}
            }
        }
        out
    }
}

// --- Weapon / appearance colour definitions (`itmAppColorsDefs`) --------

pub const ITM_APP_COLOR_BIT_INDEX: u64 = 0x4000_0041_2624_47b1;
pub const ITM_APP_COLOR_DEF_WEAPON_COLOR: u64 = 0x4000_004c_9e49_c4ab;
pub const ITM_APP_COLORS_DEFS: u64 = 0x4000_004c_c32f_6a98;

/// One weapon/crystal colour definition decoded from `itmAppColorsDefs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponColourDef {
    pub bit_index: i64,
    pub weapon_color: String,
}

/// Decodes weapon colour names indexed by `itmAppColorBitIndex` from a GOM
/// colour definition table holding `itmAppColorsDefs`.
pub fn weapon_colour_defs(f: &Fields) -> Vec<WeaponColourDef> {
    let mut out = Vec::new();
    for field in &f.fields {
        if field.id != ITM_APP_COLORS_DEFS {
            continue;
        }
        let Value::List(items) = &field.value else {
            continue;
        };
        for item in items {
            let Value::Object(inner) = item else {
                continue;
            };
            let bit_index = inner
                .iter()
                .find(|x| x.id == ITM_APP_COLOR_BIT_INDEX)
                .and_then(|x| int_value(&x.value));
            let weapon_color = inner.iter().find_map(|x| match (x.id, &x.value) {
                (ITM_APP_COLOR_DEF_WEAPON_COLOR, Value::Str(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            });
            if let (Some(bit_index), Some(weapon_color)) = (bit_index, weapon_color) {
                out.push(WeaponColourDef {
                    bit_index,
                    weapon_color,
                });
            }
        }
    }
    out
}

// --- Item appearance and weapon fields ---------------------------------

pub const ITM_SOUND_TYPE: u64 = 0x4000_0002_c7c4_8e75;
pub const ITM_ICON: u64 = 0x4000_0002_c7c4_8e76;
pub const ITM_SLOT_TYPES: u64 = 0x4000_0002_c7c4_8e7a;
pub const ITM_BASE_LEVEL: u64 = 0x4000_0002_c7c4_8e7c;
pub const ITM_BASE_QUALITY: u64 = 0x4000_0002_c7c4_8e7d;
pub const ITM_BINDING_RULE: u64 = 0x4000_0002_c7c4_8e7f;
pub const ITM_MINIMUM_LEVEL: u64 = 0x4000_0002_c7c4_8e80;
/// The classes an item is for, by their record's id.
pub const ITM_REQUIRED_CLASSES: u64 = 0x4000_0010_520a_476b;
pub const ITM_REQUIRED_ALIGNMENT_TIER: u64 = 0x4000_0004_ecb0_d94a;
pub const ITM_VALUE: u64 = 0x4000_0002_c7c4_8e8e;
pub const ITM_NAME_ENCODED: u64 = 0x4000_000a_b30b_6c77;
/// How many make a full stack: 20 for the first medpac; gear has none.
pub const ITM_STACK_SIZE: u64 = 0x4000_0002_ae77_3354;
pub const ITM_SHIELD_SPEC: u64 = 0x4000_001c_f070_8c61;
pub const ITM_ARMOR_SPEC: u64 = 0x4000_0048_a2f9_99a6;
pub const ITM_EFFECTIVE_RATING: u64 = 0x4000_004f_191f_29c8;
pub const CBT_WEAPON_APPEARANCE_SPEC: u64 = 0x4000_0003_82d7_cac6;
pub const ITM_FX_SPEC: u64 = 0x4000_0005_de89_74c1;
pub const ITM_BONE_NAME: u64 = 0x4000_0005_de89_74c2;
pub const ITM_APPEARANCE_SPEC_BY_CLASS: u64 = 0x4000_0010_36f1_a231;
pub const ITM_APPEARANCE_SPEC: u64 = 0x4000_0010_36f1_a232;
pub const CBT_WEAPON_SPEC: u64 = 0x4000_0027_8630_6130;
pub const ITM_MAINHAND_EQUIPPED_FX_BONE_NAME: u64 = 0x4000_0043_71d8_8d27;
pub const ITM_OFFHAND_EQUIPPED_FX_BONE_NAME: u64 = 0x4000_0043_71d8_8d28;
pub const ITM_USAGE_ABILITY: u64 = 0x4000_000a_2d7b_8779;
pub const ITM_EQUIP_ABILITY: u64 = 0x4000_000a_2d7b_8786;
pub const ITM_CONSUMABLE_TYPE: u64 = 0x4000_0043_f24f_aa81;
pub const ITM_GIFT_TYPE: u64 = 0x4000_0008_4901_0a75;
pub const ITM_GIFT_AFFECTION_RANK: u64 = 0x4000_0008_4901_0a7a;
pub const ITM_REMOVE_USAGE_EFFECTS_ON_UNEQUIP: u64 = 0x4000_0044_5dc5_9599;
pub const ITM_ENHANCEMENT_SLOTS: u64 = 0x4000_0016_4512_e6c1;
pub const ITM_ENHANCEMENT_DEFAULTS: u64 = 0x4000_002f_5580_9161;

/// Equipment appearance, gear metadata, and weapon fields decoded from an `itm.*` record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemRecord {
    pub name_encoded: Option<String>,
    pub icon: Option<String>,
    pub slot_types: Vec<i64>,
    pub base_level: Option<i64>,
    pub minimum_level: Option<i64>,
    /// The classes the item is for (`itmRequiredClasses`); empty for all.
    pub required_classes: Vec<u64>,
    /// The alignment tier it asks for: 1 to 5 light, -1 to -5 dark. Records
    /// also hold -100, whose meaning is not known.
    pub alignment_tier: Option<i64>,
    pub base_quality: Option<i64>,
    pub binding_rule: Option<i64>,
    pub value: Option<i64>,
    pub effective_rating: Option<i64>,
    pub armor_spec: Option<i64>,
    pub shield_spec: Option<i64>,
    pub appearance_spec: Option<u64>,
    /// Per-player-class `ipp.*` overrides (`itmAppearanceSpecByPlayerClass`),
    /// stored as `(class_ref_id, ipp_ref_id)` pairs.
    pub appearance_by_class: Vec<(u64, u64)>,
    pub weapon_spec: Option<u64>,
    pub weapon_appearance_spec: Option<String>,
    pub fx_spec: Option<String>,
    pub bone_name: Option<String>,
    pub mainhand_equipped_fx_bone: Option<String>,
    pub offhand_equipped_fx_bone: Option<String>,
    pub sound_type: Option<String>,
    /// How many make a full stack; none for an item that does not stack.
    pub stack_size: Option<i64>,
    /// On-use ability reference (`itmUsageAbility`), e.g. consumables and click relics.
    pub usage_ability: Option<u64>,
    /// Passive equip ability reference (`itmEquipAbility`), e.g. proc relics, tacticals, and legendary implants.
    pub equip_ability: Option<u64>,
    /// Consumable category enum (`itmConsumableType`).
    pub consumable_type: Option<i64>,
    /// What kind of companion gift it is (`itmGiftType`); none for other items.
    pub gift_type: Option<i64>,
    /// The gift's rank (`itmGiftAffectionRank`). Rank 1 is left out.
    pub gift_rank: Option<i64>,
    /// Whether usage effects are removed on unequip (`itmRemoveUsageEffectsOnUnequip`).
    pub remove_usage_effects_on_unequip: bool,
    /// Default modification item references (`itmEnhancementDefaults`: armoring,
    /// mod, enhancement, color crystal, hilt, barrel, augment).
    pub enhancement_defaults: Vec<u64>,
}

impl ItemRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (ITM_NAME_ENCODED, Value::Str(s)) => out.name_encoded = Some(s.clone()),
                (ITM_ICON, Value::Str(s)) => out.icon = Some(s.clone()),
                (ITM_SLOT_TYPES, Value::List(items)) => {
                    out.slot_types = items.iter().filter_map(int_value).collect();
                }
                (ITM_BASE_LEVEL, v) => out.base_level = int_value(v),
                (ITM_MINIMUM_LEVEL, v) => out.minimum_level = int_value(v),
                (ITM_REQUIRED_CLASSES, Value::Map(entries)) => {
                    out.required_classes = entries
                        .iter()
                        .filter(|(_, wanted)| !matches!(wanted, Value::Bool(false)))
                        .filter_map(|(class, _)| ref_id(class))
                        .collect();
                }
                (ITM_REQUIRED_ALIGNMENT_TIER, v) => out.alignment_tier = int_value(v),
                (ITM_BASE_QUALITY, v) => out.base_quality = int_value(v),
                (ITM_BINDING_RULE, v) => out.binding_rule = int_value(v),
                (ITM_VALUE, v) => out.value = int_value(v),
                (ITM_EFFECTIVE_RATING, v) => out.effective_rating = int_value(v),
                (ITM_ARMOR_SPEC, v) => out.armor_spec = int_value(v),
                (ITM_SHIELD_SPEC, v) => out.shield_spec = int_value(v),
                (ITM_APPEARANCE_SPEC, v) => out.appearance_spec = ref_id(v),
                (ITM_APPEARANCE_SPEC_BY_CLASS, Value::Map(entries)) => {
                    for (k, v) in entries {
                        if let (Some(cls), Some(ipp)) = (ref_id(k), ref_id(v)) {
                            out.appearance_by_class.push((cls, ipp));
                        }
                    }
                }
                (CBT_WEAPON_SPEC, v) => out.weapon_spec = ref_id(v),
                (CBT_WEAPON_APPEARANCE_SPEC, Value::Str(s)) => {
                    out.weapon_appearance_spec = Some(s.clone())
                }
                (ITM_FX_SPEC, Value::Str(s)) if !s.is_empty() => out.fx_spec = Some(s.clone()),
                (ITM_BONE_NAME, Value::Str(s)) if !s.is_empty() => out.bone_name = Some(s.clone()),
                (ITM_MAINHAND_EQUIPPED_FX_BONE_NAME, Value::Str(s)) if !s.is_empty() => {
                    out.mainhand_equipped_fx_bone = Some(s.clone())
                }
                (ITM_OFFHAND_EQUIPPED_FX_BONE_NAME, Value::Str(s)) if !s.is_empty() => {
                    out.offhand_equipped_fx_bone = Some(s.clone())
                }
                (ITM_SOUND_TYPE, Value::Str(s)) => out.sound_type = Some(s.clone()),
                (ITM_STACK_SIZE, v) => out.stack_size = int_value(v),
                (ITM_USAGE_ABILITY, v) => out.usage_ability = ref_id(v),
                (ITM_EQUIP_ABILITY, v) => out.equip_ability = ref_id(v),
                (ITM_CONSUMABLE_TYPE, v) => out.consumable_type = int_value(v),
                (ITM_GIFT_TYPE, v) => out.gift_type = int_value(v),
                (ITM_GIFT_AFFECTION_RANK, v) => out.gift_rank = int_value(v),
                (ITM_REMOVE_USAGE_EFFECTS_ON_UNEQUIP, Value::Bool(b)) => {
                    out.remove_usage_effects_on_unequip = *b;
                }
                (ITM_ENHANCEMENT_DEFAULTS, Value::List(items)) => {
                    out.enhancement_defaults = items.iter().filter_map(ref_id).collect();
                }
                _ => {}
            }
        }
        out
    }

    /// Returns the `ipp.*` reference for `class_id` when a class-specific
    /// override exists, otherwise the default `appearance_spec`.
    pub fn appearance_for_class(&self, class_id: Option<u64>) -> Option<u64> {
        if let Some(cls) = class_id
            && let Some((_, ipp)) = self.appearance_by_class.iter().find(|(c, _)| *c == cls)
        {
            return Some(*ipp);
        }
        self.appearance_spec
    }
}

// --- Item appearance records (`ipp.*`) ---------------------------------

pub const IPP_COLOR_SCHEME: u64 = 0x4000_0003_cf40_08a8;
pub const IPP_VO_SOUND_TYPE_OVERRIDE: u64 = 0x4000_0034_ed7f_2542;
pub const IPP_FX_SPEC: u64 = 0x4000_0044_5ce4_8461;
pub const IPP_FX_DEFAULT_COLOR: u64 = 0x4000_0044_5ce4_8462;

/// Metadata decoded from an `ipp.*` item appearance prototype.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemAppearanceRecord {
    pub color_scheme: Option<i64>,
    pub vo_sound_type_override: Option<String>,
    pub fx_spec: Option<String>,
    pub fx_default_color: Option<String>,
}

impl ItemAppearanceRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (IPP_COLOR_SCHEME, v) => out.color_scheme = int_value(v),
                (IPP_VO_SOUND_TYPE_OVERRIDE, Value::Str(s)) => {
                    out.vo_sound_type_override = Some(s.clone())
                }
                (IPP_FX_SPEC, Value::Str(s)) => out.fx_spec = Some(s.clone()),
                (IPP_FX_DEFAULT_COLOR, Value::Str(s)) => out.fx_default_color = Some(s.clone()),
                _ => {}
            }
        }
        out
    }
}

// --- Condition records (`cnd.*`) ---------------------------------------

pub const CND_LOGIC: u64 = 0x4000_0042_9e35_2b11;
pub const CND_NEGATE: u64 = 0x4000_0042_9d89_a8d0;
pub const CND_CONDITIONS: u64 = 0x4000_004e_04ee_5c1e;
pub const CND_CONDITION_TYPE: u64 = 0x4000_004e_04ee_5c20;
pub const CND_OF_CLASS_CLASSES: u64 = 0x4000_0042_9f09_b928;
pub const CND_OF_CLASS_ADV_CLASSES: u64 = 0x4000_0044_bee2_e1c1;
pub const CND_OF_FACTION: u64 = 0x4000_0042_9f09_b924;
pub const CND_DISCIPLINE_ID: u64 = 0x4000_0043_3a9c_8930;
pub const CND_NESTED_CONDITIONAL_ID: u64 = 0x4000_0042_a978_c630;
pub const CND_HAS_ITEMS: u64 = 0x4000_0042_b0d2_f220;
pub const CND_HAS_ITEMS_EQUIPPED: u64 = 0x4000_004e_0ea6_c359;
pub const CND_TARGET_LEVEL: u64 = 0x4000_004e_6364_5611;
pub const CND_LEVEL_OP: u64 = 0x4000_004e_6364_561a;
pub const CND_ACHIEVEMENT_ID: u64 = 0x4000_004e_6364_561e;
pub const CND_SUMMONED_COMPANION_ID: u64 = 0x4000_004e_2b65_7779;
pub const CND_AREA_ID: u64 = 0x4000_004f_2fb0_c04b;
pub const CND_ABILITY_ID: u64 = 0x4000_004f_63c9_8b09;

// --- Emotes (`emt.*`), Patrol paths (`pth.*`), Map notes (`mpn.*`),
//     Taxi routes (`tax.*`), and Codex (`cdx.*`) ------------------------

pub const CMD_EMOTE_COMMAND: u64 = 0x4000_0005_1d46_4a07;
pub const CMD_EMOTE_APPEARANCE: u64 = 0x4000_0005_1d46_4a0e;
pub const CMD_EMOTE_LOOP: u64 = 0x4000_0007_aab9_eef2;
pub const CMD_EMOTE_COMBAT_ACTIVE: u64 = 0x4000_0018_a392_6bb2;
pub const CMD_EMOTE_IS_MOOD: u64 = 0x4000_0040_55be_ea30;
pub const CMD_EMOTE_INDEX: u64 = 0x4000_0044_62aa_2da0;
pub const CMD_EMOTE_ABILITY: u64 = 0x4000_0048_a665_0028;

/// Decoded `emt.*` emote record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmoteRecord {
    pub command: Option<String>,
    pub appearance_epp: Option<String>,
    pub index: Option<i64>,
    pub loops: bool,
    pub combat_active: bool,
    pub is_mood: bool,
    pub ability_id: Option<u64>,
}

impl EmoteRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (CMD_EMOTE_COMMAND, Value::Str(s)) => out.command = Some(s.clone()),
                (CMD_EMOTE_APPEARANCE, Value::Str(s)) => out.appearance_epp = Some(s.clone()),
                (CMD_EMOTE_INDEX, v) => out.index = int_value(v),
                (CMD_EMOTE_LOOP, Value::Bool(b)) => out.loops = *b,
                (CMD_EMOTE_COMBAT_ACTIVE, Value::Bool(b)) => out.combat_active = *b,
                (CMD_EMOTE_IS_MOOD, Value::Bool(b)) => out.is_mood = *b,
                (CMD_EMOTE_ABILITY, v) => out.ability_id = ref_id(v),
                _ => {}
            }
        }
        out
    }
}

pub const PTH_TRAVERSAL_STYLE: u64 = 0x4000_0002_c8e2_4edf;
pub const PTH_POINTS_LIST: u64 = 0x4000_0002_c8e2_537b;
pub const PTH_POINT_ID: u64 = 0x4000_0002_c8e2_5607;
pub const PTH_POINT_WAIT_ENABLED: u64 = 0x4000_0002_d9d8_a1cf;
pub const PTH_POINT_WAIT_RADIUS: u64 = 0x4000_0002_d9d8_a238;
pub const PTH_POINT_WAIT_TIMEOUT: u64 = 0x4000_0002_d9d8_a250;
pub const PTH_POINT_HYDRA: u64 = 0x4000_000a_4fa1_4a21;

/// One waypoint inside a `pth.*` patrol path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatrolPoint {
    pub point_id: i64,
    pub wait_enabled: bool,
    pub wait_radius: Option<f32>,
    pub wait_timeout: Option<f32>,
    pub hydra_id: Option<u64>,
}

/// Traversal style of a `pth.*` patrol path (`pthPathTraversalStyle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathTraversalStyle {
    Forward,
    Backward,
    Patrol,
    Circuit,
    Random,
}

impl PathTraversalStyle {
    pub fn from_enum(v: i64) -> Self {
        match v {
            1 => Self::Forward,
            2 => Self::Backward,
            3 => Self::Patrol,
            4 => Self::Circuit,
            5 => Self::Random,
            _ => Self::Forward,
        }
    }
}

/// Movement speed of a spawner along a patrol path (`spnNpcPathSpeed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathSpeed {
    Slow,
    Normal,
    Fast,
}

impl PathSpeed {
    pub fn from_enum(v: i64) -> Self {
        match v {
            1 => Self::Slow,
            2 => Self::Normal,
            3 => Self::Fast,
            _ => Self::Slow,
        }
    }
}

/// Decoded `pth.*` NPC patrol path record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatrolPathRecord {
    pub traversal_style: Option<i64>,
    pub points: Vec<PatrolPoint>,
}

impl PatrolPathRecord {
    /// Returns the decoded [`PathTraversalStyle`], defaulting to `Forward`.
    pub fn traversal(&self) -> PathTraversalStyle {
        self.traversal_style
            .map_or(PathTraversalStyle::Forward, PathTraversalStyle::from_enum)
    }

    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (PTH_TRAVERSAL_STYLE, v) => out.traversal_style = int_value(v),
                (PTH_POINTS_LIST, Value::Map(entries)) => {
                    for (k, v) in entries {
                        let Value::Object(inner) = v else {
                            continue;
                        };
                        let mut pt = PatrolPoint {
                            point_id: int_value(k).unwrap_or(0),
                            ..Default::default()
                        };
                        for pf in inner {
                            match (pf.id, &pf.value) {
                                (PTH_POINT_ID, pv) => {
                                    if let Some(id) = int_value(pv) {
                                        pt.point_id = id;
                                    }
                                }
                                (PTH_POINT_WAIT_ENABLED, Value::Bool(b)) => pt.wait_enabled = *b,
                                (PTH_POINT_WAIT_RADIUS, Value::Float(r)) => {
                                    pt.wait_radius = Some(*r)
                                }
                                (PTH_POINT_WAIT_TIMEOUT, Value::Float(t)) => {
                                    pt.wait_timeout = Some(*t)
                                }
                                (PTH_POINT_HYDRA, pv) => pt.hydra_id = ref_id(pv),
                                _ => {}
                            }
                        }
                        out.points.push(pt);
                    }
                    out.points.sort_by_key(|p| p.point_id);
                }
                _ => {}
            }
        }
        out
    }
}

pub const MPN_ICON_ASSET: u64 = 0x4000_0005_7946_402a;
pub const MPN_DO_NOT_DISPLAY: u64 = 0x4000_0007_d852_e845;
pub const MPN_ASSET_ID: u64 = 0x4000_0009_5ec2_ff39;
pub const MPN_MAP_LINK: u64 = 0x4000_001c_e455_7d07;
pub const MAP_LINK_AREA_ID: u64 = 0x4000_001c_e455_7d03;
/// `mapLinkMapNameSId`: the id of the map page a map link opens.
pub const MAP_LINK_MAP_NAME: u64 = 0x4000_001c_e455_7d04;
pub const MPN_DO_NOT_DISPLAY_ON_MINIMAP: u64 = 0x4000_0034_e7e4_5c30;
pub const MPN_VISIBILITY_CONDITION: u64 = 0x4000_0043_9b7e_5300;

/// Decoded `mpn.*` world map note record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapNoteRecord {
    pub icon_asset: Option<String>,
    pub asset_id: Option<i64>,
    pub link_area_id: Option<u64>,
    /// The map page the link opens ([`MAP_LINK_MAP_NAME`]), a page id as
    /// a `world.*` record's map pages give it.
    pub link_map: Option<u64>,
    pub visibility_condition: Option<u64>,
    pub hidden: bool,
    pub hidden_on_minimap: bool,
}

impl MapNoteRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (MPN_ICON_ASSET, Value::Str(s)) => out.icon_asset = Some(s.clone()),
                (MPN_ASSET_ID, v) => out.asset_id = int_value(v),
                (MAP_LINK_AREA_ID, v) => out.link_area_id = ref_id(v),
                (MPN_MAP_LINK, Value::Object(inner)) => {
                    if let Some(id) = inner
                        .iter()
                        .find(|x| x.id == MAP_LINK_AREA_ID)
                        .and_then(|x| ref_id(&x.value))
                    {
                        out.link_area_id = Some(id);
                    }
                    if let Some(map) = inner
                        .iter()
                        .find(|x| x.id == MAP_LINK_MAP_NAME)
                        .and_then(|x| int_value(&x.value))
                    {
                        out.link_map = Some(map as u64);
                    }
                }
                (MPN_VISIBILITY_CONDITION, v) => out.visibility_condition = ref_id(v),
                (MPN_DO_NOT_DISPLAY, Value::Bool(b)) => out.hidden = *b,
                (MPN_DO_NOT_DISPLAY_ON_MINIMAP, Value::Bool(b)) => out.hidden_on_minimap = *b,
                _ => {}
            }
        }
        out
    }
}

pub const TAX_FACTION: u64 = 0x4000_0009_7ab2_caa6;
pub const TAX_NAME_ID: u64 = 0x4000_0029_f75a_a580;
pub const TAX_ROUTES: u64 = 0x4000_0003_b981_a0b3;
pub const TAX_ROUTE_COST: u64 = 0x4000_0003_b981_a0ad;
pub const TAX_ROUTE_DESTINATION: u64 = 0x4000_0003_b981_a0af;
pub const TAX_ROUTE_PATH_IS_REVERSED: u64 = 0x4000_0003_b981_a0b0;
pub const TAX_ROUTE_PATH: u64 = 0x4000_0003_b981_a0b1;
pub const TAX_ARRIVAL_POINT: u64 = 0x4000_001c_e68e_2ef0;

/// One flight leg from a `tax.*` taxi terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaxiRoute {
    pub destination_id: Option<u64>,
    pub path_fqn: Option<String>,
    pub cost: Option<i64>,
    pub reversed: bool,
}

/// Decoded `tax.*` taxi terminal record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaxiRecord {
    pub faction: Option<i64>,
    pub name_id: Option<i64>,
    pub arrival_point: Option<String>,
    pub routes: Vec<TaxiRoute>,
}

impl TaxiRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (TAX_FACTION, v) => out.faction = int_value(v),
                (TAX_NAME_ID, v) => out.name_id = int_value(v),
                (TAX_ARRIVAL_POINT, Value::Str(s)) => out.arrival_point = Some(s.clone()),
                (TAX_ROUTES, Value::List(items)) => {
                    for item in items {
                        let Value::Object(inner) = item else {
                            continue;
                        };
                        let mut route = TaxiRoute::default();
                        for rf in inner {
                            match (rf.id, &rf.value) {
                                (TAX_ROUTE_DESTINATION, v) => route.destination_id = ref_id(v),
                                (TAX_ROUTE_PATH, Value::Str(s)) => route.path_fqn = Some(s.clone()),
                                (TAX_ROUTE_COST, v) => route.cost = int_value(v),
                                (TAX_ROUTE_PATH_IS_REVERSED, Value::Bool(b)) => route.reversed = *b,
                                _ => {}
                            }
                        }
                        out.routes.push(route);
                    }
                }
                _ => {}
            }
        }
        out
    }
}

pub const CDX_LEVEL: u64 = 0x4000_0008_2576_39ea;
pub const CDX_IMAGE: u64 = 0x4000_0008_4901_0a9c;
pub const CDX_FACTION: u64 = 0x4000_0008_54bd_7ee1;
pub const CDX_IS_PLANET_CODEX: u64 = 0x4000_000b_5c50_dbda;
pub const CDX_BIT_INDEX: u64 = 0x4000_002a_1181_97c0;

/// Decoded `cdx.*` codex entry record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodexRecord {
    pub bit_index: Option<i64>,
    pub faction: Option<i64>,
    pub level: Option<i64>,
    pub image: Option<String>,
    pub is_planet_codex: bool,
}

impl CodexRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (CDX_BIT_INDEX, v) => out.bit_index = int_value(v),
                (CDX_FACTION, v) => out.faction = int_value(v),
                (CDX_LEVEL, v) => out.level = int_value(v),
                (CDX_IMAGE, Value::Str(s)) => out.image = Some(s.clone()),
                (CDX_IS_PLANET_CODEX, Value::Bool(b)) => out.is_planet_codex = *b,
                _ => {}
            }
        }
        out
    }
}

// --- Galaxy map (`gmGlobalDataPrototype`) -------------------------------

/// The one record that holds the whole galaxy map.
pub const GALAXY_MAP_RECORD: &str = "gmGlobalDataPrototype";
pub const GM_REGIONS: u64 = 0x4000_004e_a741_891b;
pub const GM_REGION_NAME_ID: u64 = 0x4000_000a_f35b_a845;
pub const GM_REGION_X: u64 = 0x4000_004e_a743_d309;
pub const GM_REGION_Y: u64 = 0x4000_004e_a743_d30a;
pub const GM_REGION_ZOOM: u64 = 0x4000_004e_a743_d30b;
pub const GM_REGION_CLIP: u64 = 0x4000_004e_a743_d30f;
pub const GM_POIS: u64 = 0x4000_004e_b22d_6749;
pub const GM_POI_REGION: u64 = 0x4000_000a_a998_e7dc;
pub const GM_POI_AREA_ID: u64 = 0x4000_0043_13c0_9180;
pub const GM_POI_TRAVEL_COST: u64 = 0x4000_004c_165d_5dc1;
pub const GM_CALLOUT: u64 = 0x4000_004e_a741_891f;
pub const GM_POI_X: u64 = 0x4000_004e_a869_dc78;
pub const GM_POI_Y: u64 = 0x4000_004e_a869_dc79;
pub const GM_POI_IMAGE: u64 = 0x4000_004e_a869_dc7b;
pub const GM_POI_MOVIE: u64 = 0x4000_004e_a869_dc7c;
pub const GM_POI_LANDING_ZONES: u64 = 0x4000_004e_b22d_6748;
pub const GM_POI_TRAVEL_SCRIPTS: u64 = 0x4000_004e_b4db_e579;
pub const GM_POI_FREE_PERKS: u64 = 0x4000_0043_5dee_bde2;
pub const GM_LZ_FACTION: u64 = 0x4000_000a_a998_e7e3;
pub const GM_LZ_MIN_LEVEL: u64 = 0x4000_0011_434e_ce27;
pub const GM_LZ_MAX_LEVEL: u64 = 0x4000_0011_434e_ce28;
pub const GM_LZ_AREA_ID: u64 = 0x4000_0043_1183_c0e0;
pub const GM_LZ_CODEX: u64 = 0x4000_0043_5dee_bde1;
pub const GM_LZ_X: u64 = 0x4000_004e_a869_dc81;
pub const GM_LZ_Y: u64 = 0x4000_004e_a869_dc82;
pub const GM_LZ_VISIBLE_IF: u64 = 0x4000_004e_a869_dc84;
pub const GM_LZ_ICON: u64 = 0x4000_004e_aba0_2848;
pub const GM_LZ_TRAVEL_IF: u64 = 0x4000_004e_b4db_e578;

/// One region of the galaxy map ("Hutt Space").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GalaxyRegionRecord {
    pub id: i64,
    /// Its name in `str.gui.galaxymap`.
    pub name_id: Option<u64>,
    /// Where the map moves to, and its scale in percent, when the region
    /// is clicked.
    pub zoom_to: [i64; 2],
    pub zoom_percent: i64,
    /// The clip that draws it in the movie (`mc_regionHuttSpace`).
    pub clip: String,
}

/// One place to land at a planet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GalaxyLandingZoneRecord {
    pub area_id: u64,
    pub at: [i64; 2],
    /// Where its label sits (1 to 8).
    pub callout: Option<i64>,
    /// 1 neutral, 2 Republic, 3 Empire, 4 Zakuul, 5 contested.
    pub faction: Option<i64>,
    pub min_level: i64,
    pub max_level: i64,
    /// 1 or none a place, 2 a space battle, 3 a fleet.
    pub icon: Option<i64>,
    /// Its codex entry (`cdx.*`).
    pub codex_id: Option<u64>,
    /// The `cnd.*` records that say whether it shows and can be travelled to.
    pub visible_if: Option<u64>,
    pub travel_if: Option<u64>,
}

/// One planet, fleet, station or ship on the galaxy map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GalaxyPoiRecord {
    pub area_id: u64,
    pub region: i64,
    pub at: [i64; 2],
    pub callout: Option<i64>,
    pub travel_cost: i64,
    /// Its picture's name under `gfx/galaxymap/`.
    pub image: String,
    /// The movie that draws its close view.
    pub movie: String,
    pub landing_zones: Vec<GalaxyLandingZoneRecord>,
    /// The script a trip runs, by class record (`class.pc.*` to `hyd.*`).
    pub travel_scripts: Vec<(u64, u64)>,
    /// The perks that make a trip here free. One of them is enough.
    pub free_perks: Vec<u64>,
}

/// Decoded [`GALAXY_MAP_RECORD`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GalaxyMapRecord {
    pub regions: Vec<GalaxyRegionRecord>,
    pub pois: Vec<GalaxyPoiRecord>,
}

/// The objects a map field holds, with their keys.
fn map_objects(v: Option<&Value>) -> impl Iterator<Item = (&Value, &[Field])> {
    let entries: &[(Value, Value)] = match v {
        Some(Value::Map(entries)) => entries,
        _ => &[],
    };
    entries.iter().filter_map(|(k, v)| match v {
        Value::Object(inner) => Some((k, inner.as_slice())),
        _ => None,
    })
}

impl GalaxyMapRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let int = |o: &[Field], id| field(o, id).and_then(int_value);
        let num = |o: &[Field], id| int(o, id).unwrap_or(0);
        let id = |o: &[Field], id| field(o, id).and_then(ref_id).filter(|x| *x != 0);
        let text = |o: &[Field], id| match field(o, id) {
            Some(Value::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let regions = map_objects(field(&f.fields, GM_REGIONS))
            .filter_map(|(key, o)| {
                Some(GalaxyRegionRecord {
                    id: int_value(key)?,
                    name_id: id(o, GM_REGION_NAME_ID),
                    zoom_to: [num(o, GM_REGION_X), num(o, GM_REGION_Y)],
                    zoom_percent: int(o, GM_REGION_ZOOM).unwrap_or(100),
                    clip: text(o, GM_REGION_CLIP),
                })
            })
            .collect();
        let zone = |(key, o): (&Value, &[Field])| {
            Some(GalaxyLandingZoneRecord {
                area_id: id(o, GM_LZ_AREA_ID).or_else(|| ref_id(key))?,
                at: [num(o, GM_LZ_X), num(o, GM_LZ_Y)],
                callout: int(o, GM_CALLOUT),
                faction: int(o, GM_LZ_FACTION),
                min_level: num(o, GM_LZ_MIN_LEVEL),
                max_level: num(o, GM_LZ_MAX_LEVEL),
                icon: int(o, GM_LZ_ICON),
                codex_id: id(o, GM_LZ_CODEX),
                visible_if: id(o, GM_LZ_VISIBLE_IF),
                travel_if: id(o, GM_LZ_TRAVEL_IF),
            })
        };
        let pois = map_objects(field(&f.fields, GM_POIS))
            .filter_map(|(key, o)| {
                Some(GalaxyPoiRecord {
                    area_id: id(o, GM_POI_AREA_ID).or_else(|| ref_id(key))?,
                    region: int(o, GM_POI_REGION)?,
                    at: [num(o, GM_POI_X), num(o, GM_POI_Y)],
                    callout: int(o, GM_CALLOUT),
                    travel_cost: num(o, GM_POI_TRAVEL_COST),
                    image: text(o, GM_POI_IMAGE),
                    movie: text(o, GM_POI_MOVIE),
                    landing_zones: map_objects(field(o, GM_POI_LANDING_ZONES))
                        .filter_map(zone)
                        .collect(),
                    travel_scripts: match field(o, GM_POI_TRAVEL_SCRIPTS) {
                        Some(Value::Map(m)) => m
                            .iter()
                            .filter_map(|(class, script)| Some((ref_id(class)?, ref_id(script)?)))
                            .collect(),
                        _ => Vec::new(),
                    },
                    free_perks: field(o, GM_POI_FREE_PERKS)
                        .map(ref_list)
                        .unwrap_or_default(),
                })
            })
            .collect();
        Self { regions, pois }
    }
}

// --- Phases (`phs.*`), Contacts (`nco.*`), Achievements (`ach.*`),
//     and Crafting Schematics (`schem.*`) -------------------------------

pub const PHS_NAME_ID: u64 = 0x4000_000c_5fa2_0568;
pub const PHS_EXIT_MAP_NOTE_ID: u64 = 0x4000_0003_7f9e_4ac0;
pub const PHS_EXIT_AREA_ID: u64 = 0x4000_0004_24ed_04cc;
pub const PHS_IMPLICITLY_PHASED_AREA_ID: u64 = 0x4000_0004_24ed_04cd;
pub const PHS_ALWAYS_ENTER: u64 = 0x4000_0008_9daa_9fb9;
pub const PHS_CLASS_REQUIREMENTS: u64 = 0x4000_0010_36f1_a235;
pub const PHS_REQUIRED_LEVEL: u64 = 0x4000_004c_165d_5dc0;
pub const PHS_ACCESS_QUEST_IDS: u64 = 0x4000_004e_1580_74a8;
pub const PHS_CONDITIONAL_HYDRA_SCRIPT: u64 = 0x4000_000a_4e63_e81d;
pub const PHS_HYDRA_LOCK_PASS: u64 = 0x4000_0013_e617_8e85;
pub const PHS_NORMAL_MODE_ACCESS_QUEST_IDS: u64 = 0x4000_0034_bed0_c400;
pub const PHS_HARD_MODE_ACCESS_QUEST_IDS: u64 = 0x4000_0035_476b_29e0;
pub const PHS_SOLO_MODE_ACCESS_QUEST_IDS: u64 = 0x4000_0041_cd4b_b910;
pub const PHS_MASTER_MODE_ACCESS_QUEST_IDS: u64 = 0x4000_0043_56f1_7f02;
pub const PHS_ONLY_SOLO_MODE_ACCESS_QUEST_IDS: u64 = 0x4000_0042_e92b_8970;

/// Decoded `phs.*` area phase record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhaseRecord {
    pub name_id: Option<i64>,
    pub exit_area_id: Option<u64>,
    pub exit_map_note_id: Option<u64>,
    pub implicitly_phased_area_id: Option<u64>,
    pub always_enter: bool,
    pub required_level: Option<i64>,
    pub required_classes: Vec<u64>,
    pub access_quests: Vec<u64>,
    pub normal_mode_access_quests: Vec<u64>,
    pub hard_mode_access_quests: Vec<u64>,
    pub solo_mode_access_quests: Vec<u64>,
    pub master_mode_access_quests: Vec<u64>,
    pub only_solo_mode_access_quests: Vec<u64>,
    pub conditional_hydra_script: Option<u64>,
    pub hydra_lock_pass: bool,
}

impl PhaseRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (PHS_NAME_ID, v) => out.name_id = int_value(v),
                (PHS_EXIT_AREA_ID, v) => out.exit_area_id = ref_id(v),
                (PHS_EXIT_MAP_NOTE_ID, v) => out.exit_map_note_id = ref_id(v),
                (PHS_IMPLICITLY_PHASED_AREA_ID, v) => out.implicitly_phased_area_id = ref_id(v),
                (PHS_ALWAYS_ENTER, Value::Bool(b)) => out.always_enter = *b,
                (PHS_REQUIRED_LEVEL, v) => out.required_level = int_value(v),
                (PHS_CLASS_REQUIREMENTS, Value::Map(entries)) => {
                    out.required_classes = entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
                }
                (PHS_ACCESS_QUEST_IDS, Value::Map(entries)) => {
                    out.access_quests = entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
                }
                (PHS_NORMAL_MODE_ACCESS_QUEST_IDS, Value::Map(entries)) => {
                    out.normal_mode_access_quests =
                        entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
                }
                (PHS_HARD_MODE_ACCESS_QUEST_IDS, Value::Map(entries)) => {
                    out.hard_mode_access_quests =
                        entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
                }
                (PHS_SOLO_MODE_ACCESS_QUEST_IDS, Value::Map(entries)) => {
                    out.solo_mode_access_quests =
                        entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
                }
                (PHS_MASTER_MODE_ACCESS_QUEST_IDS, Value::Map(entries)) => {
                    out.master_mode_access_quests =
                        entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
                }
                (PHS_ONLY_SOLO_MODE_ACCESS_QUEST_IDS, Value::Map(entries)) => {
                    out.only_solo_mode_access_quests =
                        entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
                }
                (PHS_CONDITIONAL_HYDRA_SCRIPT, v) => out.conditional_hydra_script = ref_id(v),
                (PHS_HYDRA_LOCK_PASS, Value::Bool(b)) => out.hydra_lock_pass = *b,
                _ => {}
            }
        }
        out
    }
}

pub const CNT_IMAGE: u64 = 0x4000_004e_0305_9ee9;
pub const CNT_NPC_SPEC: u64 = 0x4000_004e_0305_9eef;
pub const CNT_MAX_INFLUENCE: u64 = 0x4000_004e_0306_fe78;
pub const CNT_MAX_INFLUENCE_LEVEL: u64 = 0x4000_004e_287b_01b8;
pub const CNT_AREA_ID: u64 = 0x4000_0042_94dc_e532;
pub const CNT_CONDITION_ID: u64 = 0x4000_0042_94dc_e533;

/// Decoded `nco.*` companion / alliance contact influence record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContactRecord {
    pub npc_spec: Option<u64>,
    pub image: Option<String>,
    pub max_influence: Option<i64>,
    pub max_influence_level: Option<i64>,
    pub area_id: Option<u64>,
    pub condition_id: Option<u64>,
}

impl ContactRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (CNT_NPC_SPEC, v) => out.npc_spec = ref_id(v),
                (CNT_IMAGE, Value::Str(s)) => out.image = Some(s.clone()),
                (CNT_MAX_INFLUENCE, v) => out.max_influence = int_value(v),
                (CNT_MAX_INFLUENCE_LEVEL, v) => out.max_influence_level = int_value(v),
                (CNT_AREA_ID, v) => out.area_id = ref_id(v),
                (CNT_CONDITION_ID, v) => out.condition_id = ref_id(v),
                _ => {}
            }
        }
        out
    }
}

pub const ACH_SPEC_ID: u64 = 0x4000_0044_9a31_b950;
pub const ACH_IMAGE: u64 = 0x4000_004b_deaa_a362;
pub const ACH_MAX_COUNTER: u64 = 0x4000_004b_deaa_a366;
pub const ACH_PREREQ_CONDITIONAL: u64 = 0x4000_0043_c3d0_e520;
pub const ACH_DISCOVERY_CONDITIONAL: u64 = 0x4000_004f_2af8_8f68;
pub const ACH_BIT_INDEX: u64 = 0x4000_010e_6926_fa80;

/// Decoded `ach.*` achievement record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AchievementRecord {
    pub spec_id: Option<u64>,
    pub bit_index: Option<i64>,
    pub max_counter: Option<i64>,
    pub image: Option<String>,
    pub prerequisite_conditional: Option<u64>,
    pub discovery_conditional: Option<u64>,
}

impl AchievementRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (ACH_SPEC_ID, v) => out.spec_id = ref_id(v),
                (ACH_BIT_INDEX, v) => out.bit_index = int_value(v),
                (ACH_MAX_COUNTER, v) => out.max_counter = int_value(v),
                (ACH_IMAGE, Value::Str(s)) => out.image = Some(s.clone()),
                (ACH_PREREQ_CONDITIONAL, v) => out.prerequisite_conditional = ref_id(v),
                (ACH_DISCOVERY_CONDITIONAL, v) => out.discovery_conditional = ref_id(v),
                _ => {}
            }
        }
        out
    }
}

pub const PRF_PROFESSION_LEVEL_REQ: u64 = 0x4000_0005_dbb4_97c6;
pub const PRF_PROFESSION_REQ: u64 = 0x4000_0005_dbb4_97c7;
pub const PRF_SCHEMATIC_ITEM_NUMBER: u64 = 0x4000_0005_dfa8_409e;
pub const PRF_SCHEMATIC_MATERIALS: u64 = 0x4000_0009_9cef_75d5;
pub const PRF_SCHEMATIC_ITEM_SPEC: u64 = 0x4000_0009_9cef_75d7;
pub const PRF_TRAINING_COST: u64 = 0x4000_0008_54bd_7f2a;
pub const PRF_SCHEMATIC_DEPRECATED: u64 = 0x4000_0027_aed5_8d1d;

/// Decoded `schem.*` crafting schematic record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchematicRecord {
    pub profession: Option<i64>,
    pub level_required: Option<i64>,
    pub output_item: Option<u64>,
    pub output_count: Option<i64>,
    /// Required crafting materials as `(item_ref_id, quantity)` pairs.
    pub materials: Vec<(u64, i64)>,
    pub training_cost: Option<i64>,
    pub deprecated: bool,
}

impl SchematicRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (PRF_PROFESSION_REQ, v) => out.profession = int_value(v),
                (PRF_PROFESSION_LEVEL_REQ, v) => out.level_required = int_value(v),
                (PRF_SCHEMATIC_ITEM_SPEC, v) => out.output_item = ref_id(v),
                (PRF_SCHEMATIC_ITEM_NUMBER, v) => out.output_count = int_value(v),
                (PRF_SCHEMATIC_MATERIALS, Value::Map(entries)) => {
                    for (k, v) in entries {
                        if let (Some(item), Some(qty)) = (ref_id(k), int_value(v)) {
                            out.materials.push((item, qty));
                        }
                    }
                }
                (PRF_TRAINING_COST, v) => out.training_cost = int_value(v),
                (PRF_SCHEMATIC_DEPRECATED, Value::Bool(b)) => out.deprecated = *b,
                _ => {}
            }
        }
        out
    }
}

// --- Talents (`tal.*`), Decorations (`dec.*`), and Costumes (`cos.*`) --

pub const TAL_ICON: u64 = 0x4000_0040_d96e_c4a2;
pub const TAL_VISIBILITY: u64 = 0x4000_0040_d96e_c4a1;
pub const TAL_RANK_LIST: u64 = 0x4000_0040_d954_fb09;

/// Decoded `tal.*` talent record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TalentRecord {
    pub icon: Option<String>,
    pub visibility: Option<i64>,
    pub rank_count: usize,
}

impl TalentRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (TAL_ICON, Value::Str(s)) => out.icon = Some(s.clone()),
                (TAL_VISIBILITY, v) => out.visibility = int_value(v),
                (TAL_RANK_LIST, Value::List(items)) => out.rank_count = items.len(),
                _ => {}
            }
        }
        out
    }
}

pub const DEC_NAME_ID: u64 = 0x4000_004d_7671_2809;
pub const DEC_ITEM_ID: u64 = 0x4000_004d_7671_280b;
pub const DEC_MODEL_ID: u64 = 0x4000_004d_7671_280c;
pub const DEC_STARTING_STATE: u64 = 0x4000_004d_7671_280d;
pub const DEC_NPC_ANIMATION: u64 = 0x4000_004d_7671_280e;
pub const DEC_MAX_OWNED: u64 = 0x4000_004d_7671_2810;
pub const DEC_MAX_PER_ROOM: u64 = 0x4000_004d_7671_2811;
pub const DEC_FACTION: u64 = 0x4000_004d_7671_2813;

/// Decoded `dec.*` stronghold decoration record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecorationRecord {
    pub name_id: Option<i64>,
    pub item_id: Option<u64>,
    pub model_id: Option<u64>,
    pub starting_state: Option<String>,
    pub npc_animation: Option<String>,
    pub max_owned: Option<i64>,
    pub max_per_room: Option<i64>,
    pub faction: Option<i64>,
}

impl DecorationRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (DEC_NAME_ID, v) => out.name_id = int_value(v),
                (DEC_ITEM_ID, v) => out.item_id = ref_id(v),
                (DEC_MODEL_ID, v) => out.model_id = ref_id(v),
                (DEC_STARTING_STATE, Value::Str(s)) => out.starting_state = Some(s.clone()),
                (DEC_NPC_ANIMATION, Value::Str(s)) => out.npc_animation = Some(s.clone()),
                (DEC_MAX_OWNED, v) => out.max_owned = int_value(v),
                (DEC_MAX_PER_ROOM, v) => out.max_per_room = int_value(v),
                (DEC_FACTION, v) => out.faction = int_value(v),
                _ => {}
            }
        }
        out
    }
}

pub const COS_VISUAL_APPEARANCE: u64 = 0x4000_000a_731c_d8bf;
pub const COS_DEFAULT_ACTIVE: u64 = 0x4000_001a_d90f_6f74;
pub const COS_SCALE: u64 = 0x4000_001a_f570_c151;
pub const COS_VISIBILITY_CONDITIONAL: u64 = 0x4000_004e_5004_0248;

/// Decoded `cos.*` NPC/companion costume variant record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CostumeRecord {
    pub appearance_id: Option<u64>,
    pub scale: Option<f32>,
    pub default_active: bool,
    pub visibility_conditional: Option<u64>,
}

impl CostumeRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (COS_VISUAL_APPEARANCE, v) => out.appearance_id = ref_id(v),
                (COS_SCALE, Value::Float(s)) => out.scale = Some(*s),
                (COS_DEFAULT_ACTIVE, Value::Bool(b)) => out.default_active = *b,
                (COS_VISIBILITY_CONDITIONAL, v) => out.visibility_conditional = ref_id(v),
                _ => {}
            }
        }
        out
    }
}

/// Fields decoded from a `class.*` GOM object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClassRecord {
    pub name: Option<String>,
    pub name_id: Option<i64>,
    pub advanced_name_id: Option<i64>,
    pub public_name: Option<String>,
    pub default_story_class_id: Option<u64>,
    pub pool_package_id: Option<u64>,
    pub movement_package: Option<String>,
    pub prefer_ranged: bool,
    pub weapon_lockbox: Option<String>,
    pub icon: Option<String>,
    pub is_tank: bool,
    pub is_healer: bool,
    pub is_dps: bool,
    /// The advanced class with the same kit on the other faction, from
    /// [`CHR_ADV_CLASS_MIRROR_ADVANCED_CLASS_ID`].
    pub mirror_advanced_class_id: Option<u64>,
    /// The character sheet picture path, from [`CHR_ADV_CLASS_DATA_CLASS_IMAGE`].
    pub class_image: Option<String>,
    /// The story classes allowed to take this advanced class as a combat
    /// style, from [`CHR_ADV_CLASS_REQUIREMENTS`], in stored order.
    pub requirements: Vec<AdvancedClassRequirement>,
}

/// One entry of an advanced class's requirement map. It says which story
/// class may take the advanced class, and what that story class needs first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdvancedClassRequirement {
    /// The story class, from [`CHR_ADV_CLASS_REQUIREMENT_STORY_CLASS_ID`].
    /// When the object leaves it out, the map key is used.
    pub story_class_id: u64,
    /// The legacy unlock that story class needs first, from
    /// [`CHR_ADV_CLASS_REQUIREMENT_LEGACY_UNLOCK`].
    pub legacy_unlock_id: Option<u64>,
    /// The enum list from [`CHR_ADV_CLASS_REQUIREMENT_UNNAMED_FLAGS`]. Its
    /// meaning is not known.
    pub unnamed_flags: Vec<i64>,
}

impl AdvancedClassRequirement {
    fn from_entry(key: &Value, value: &Value) -> Option<Self> {
        let mut out = Self {
            story_class_id: ref_id(key)?,
            ..Self::default()
        };
        if let Value::Object(fields) = value {
            for field in fields {
                match (field.id, &field.value) {
                    (CHR_ADV_CLASS_REQUIREMENT_STORY_CLASS_ID, v) => {
                        if let Some(id) = ref_id(v) {
                            out.story_class_id = id;
                        }
                    }
                    (CHR_ADV_CLASS_REQUIREMENT_LEGACY_UNLOCK, v) => {
                        out.legacy_unlock_id = ref_id(v)
                    }
                    (CHR_ADV_CLASS_REQUIREMENT_UNNAMED_FLAGS, Value::List(items)) => {
                        out.unnamed_flags = items.iter().filter_map(int_value).collect();
                    }
                    _ => {}
                }
            }
        }
        Some(out)
    }
}

impl ClassRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (CHR_CLASS_DATA_NAME, Value::Str(s)) => out.name = Some(s.clone()),
                (CHR_CLASS_DATA_NAME_ID, v) => out.name_id = int_value(v),
                (CHR_ADV_CLASS_DATA_NAME_ID, v) => out.advanced_name_id = int_value(v),
                (CHR_ADV_CLASS_DATA_PUBLIC_NAME, Value::Str(s)) => {
                    out.public_name = Some(s.clone())
                }
                (CHR_ADV_CLASS_DEFAULT_STORY_CLASS_ID, v) => out.default_story_class_id = ref_id(v),
                (CHR_CLASS_DATA_POOL_PKG_ID, v) => out.pool_package_id = ref_id(v),
                (CHR_CLASS_DATA_MOVEMENT_PACKAGE, Value::Str(s)) => {
                    out.movement_package = Some(s.clone())
                }
                (CHR_CLASS_DATA_PREFER_RANGED, Value::Bool(b)) => out.prefer_ranged = *b,
                (CHR_ADV_CLASS_DATA_WEAPON_LOCKBOX, Value::Str(s)) => {
                    out.weapon_lockbox = Some(s.clone())
                }
                (CHR_ADV_CLASS_DATA_ICON, Value::Str(s)) => out.icon = Some(s.clone()),
                (CHR_ADV_CLASS_DATA_TANK, Value::Bool(b)) => out.is_tank = *b,
                (CHR_ADV_CLASS_DATA_HEALER, Value::Bool(b)) => out.is_healer = *b,
                (CHR_ADV_CLASS_DATA_DPS, Value::Bool(b)) => out.is_dps = *b,
                (CHR_ADV_CLASS_MIRROR_ADVANCED_CLASS_ID, v) => {
                    out.mirror_advanced_class_id = ref_id(v)
                }
                (CHR_ADV_CLASS_DATA_CLASS_IMAGE, Value::Str(s)) => {
                    out.class_image = Some(s.clone())
                }
                (CHR_ADV_CLASS_REQUIREMENTS, Value::Map(entries)) => {
                    out.requirements = entries
                        .iter()
                        .filter_map(|(k, v)| AdvancedClassRequirement::from_entry(k, v))
                        .collect();
                }
                _ => {}
            }
        }
        out
    }
}

/// Fields decoded from a `dis.*` GOM object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisciplineRecord {
    pub name_id: Option<i64>,
    pub tab_name_id: Option<i64>,
    pub ui_icon: Option<String>,
    pub role: Option<i64>,
    pub package_ids: Vec<u64>,
    pub is_ranged: bool,
    pub uses_tech: bool,
    /// The `apc.*` package of utility abilities, from
    /// [`DIS_DISCIPLINE_UTILITY_PACKAGE_ID`].
    pub utility_package_id: Option<u64>,
    /// The utility bits offered at each choice level, in stored order, from
    /// [`DIS_DISCIPLINE_UNLOCK_LEVEL_TO_UTILITY_CHOICES`].
    pub unlock_level_to_utility_choices: BTreeMap<i64, Vec<i64>>,
    /// The ability each utility bit grants, from
    /// [`DIS_DISCIPLINE_UTILITY_BIT_TO_UNLOCKED_ASSET`].
    pub utility_bit_to_unlocked_asset: BTreeMap<i64, u64>,
    /// The utility bit for each granted ability, from
    /// [`DIS_DISCIPLINE_UNLOCKED_ASSET_TO_UTILITY_BIT`].
    pub unlocked_asset_to_utility_bit: BTreeMap<u64, i64>,
    /// The level at which each utility bit can be chosen, from
    /// [`DIS_DISCIPLINE_UTILITY_BIT_TO_UNLOCK_LEVEL`].
    pub utility_bit_to_unlock_level: BTreeMap<i64, i64>,
    /// The utility bit used at each choice level when the player has not
    /// picked one, from [`DIS_DISCIPLINE_UNLOCK_LEVEL_TO_DEFAULT_UTILITY_BIT`].
    pub unlock_level_to_default_utility_bit: BTreeMap<i64, i64>,
    /// The abilities the discipline upgrades, from
    /// [`DIS_DISCIPLINE_UPGRADED_ABILITIES`].
    pub upgraded_ability_ids: Vec<u64>,
    /// The secondary role, from [`DIS_DISCIPLINE_OFF_ROLE`]. It uses the same
    /// values as `role`.
    pub off_role: Option<i64>,
    /// The role description id, from [`DIS_DISCIPLINE_ROLE_DETAILS_ID`].
    pub role_details_id: Option<u64>,
}

/// Reads a GOM map whose keys and values both convert, skipping entries
/// that do not.
fn map_entries<K: Ord, V>(
    entries: &[(Value, Value)],
    key: impl Fn(&Value) -> Option<K>,
    value: impl Fn(&Value) -> Option<V>,
) -> BTreeMap<K, V> {
    entries
        .iter()
        .filter_map(|(k, v)| Some((key(k)?, value(v)?)))
        .collect()
}

impl DisciplineRecord {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (DIS_DISCIPLINE_PACKAGE_NAME, v) => out.name_id = int_value(v),
                (DIS_DISCIPLINE_TAB_NAME, v) => out.tab_name_id = int_value(v),
                (DIS_DISCIPLINE_UI_ICON, Value::Str(s)) => out.ui_icon = Some(s.clone()),
                (DIS_DISCIPLINE_ROLE, v) => out.role = int_value(v),
                (DIS_DISCIPLINE_IS_RANGED, Value::Bool(b)) => out.is_ranged = *b,
                (DIS_DISCIPLINE_USES_TECH, Value::Bool(b)) => out.uses_tech = *b,
                (DIS_DISCIPLINE_PACKAGE_IDS, Value::List(items)) => {
                    out.package_ids = items.iter().filter_map(ref_id).collect();
                }
                (DIS_DISCIPLINE_UTILITY_PACKAGE_ID, v) => out.utility_package_id = ref_id(v),
                (DIS_DISCIPLINE_UNLOCK_LEVEL_TO_UTILITY_CHOICES, Value::Map(m)) => {
                    out.unlock_level_to_utility_choices = map_entries(m, int_value, |v| match v {
                        Value::List(items) => Some(items.iter().filter_map(int_value).collect()),
                        _ => None,
                    });
                }
                (DIS_DISCIPLINE_UTILITY_BIT_TO_UNLOCKED_ASSET, Value::Map(m)) => {
                    out.utility_bit_to_unlocked_asset = map_entries(m, int_value, ref_id);
                }
                (DIS_DISCIPLINE_UNLOCKED_ASSET_TO_UTILITY_BIT, Value::Map(m)) => {
                    out.unlocked_asset_to_utility_bit = map_entries(m, ref_id, int_value);
                }
                (DIS_DISCIPLINE_UTILITY_BIT_TO_UNLOCK_LEVEL, Value::Map(m)) => {
                    out.utility_bit_to_unlock_level = map_entries(m, int_value, int_value);
                }
                (DIS_DISCIPLINE_UNLOCK_LEVEL_TO_DEFAULT_UTILITY_BIT, Value::Map(m)) => {
                    out.unlock_level_to_default_utility_bit = map_entries(m, int_value, int_value);
                }
                (DIS_DISCIPLINE_UPGRADED_ABILITIES, Value::List(items)) => {
                    out.upgraded_ability_ids = items.iter().filter_map(ref_id).collect();
                }
                (DIS_DISCIPLINE_OFF_ROLE, v) => out.off_role = int_value(v),
                (DIS_DISCIPLINE_ROLE_DETAILS_ID, v) => out.role_details_id = ref_id(v),
                _ => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod class_record_tests {
    use super::*;

    fn fl(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn fields(fields: Vec<Field>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields,
        }
    }

    /// The values below follow the shapes of the live `class.pc.advanced.sorcerer`
    /// and `dis.commando.gunnery` records, cut down to a few entries.
    #[test]
    fn class_and_discipline_record_complete_decode() {
        let own_story = 0xe000_0a96_0d20_ecc9;
        let other_story = 0xe000_2331_f076_abca;
        let class = ClassRecord::from_fields(&fields(vec![
            fl(
                CHR_ADV_CLASS_MIRROR_ADVANCED_CLASS_ID,
                Value::Ref(0xe000_bf78_94ba_113c),
            ),
            fl(
                CHR_ADV_CLASS_DATA_CLASS_IMAGE,
                Value::Str("characterdetails/disc_sorc".into()),
            ),
            fl(
                CHR_ADV_CLASS_REQUIREMENTS,
                Value::Map(vec![
                    (
                        Value::Ref(own_story),
                        Value::Object(vec![
                            fl(
                                CHR_ADV_CLASS_REQUIREMENT_STORY_CLASS_ID,
                                Value::Ref(own_story),
                            ),
                            fl(CHR_ADV_CLASS_REQUIREMENT_UNNAMED_FLAGS, Value::List(vec![])),
                        ]),
                    ),
                    (
                        Value::Ref(other_story),
                        Value::Object(vec![
                            fl(
                                CHR_ADV_CLASS_REQUIREMENT_STORY_CLASS_ID,
                                Value::Ref(other_story),
                            ),
                            fl(
                                CHR_ADV_CLASS_REQUIREMENT_LEGACY_UNLOCK,
                                Value::Ref(0xe000_33de_33e7_1eb3),
                            ),
                            fl(
                                CHR_ADV_CLASS_REQUIREMENT_UNNAMED_FLAGS,
                                Value::List(vec![Value::Enum(2)]),
                            ),
                        ]),
                    ),
                ]),
            ),
        ]));
        assert_eq!(class.mirror_advanced_class_id, Some(0xe000_bf78_94ba_113c));
        assert_eq!(
            class.class_image.as_deref(),
            Some("characterdetails/disc_sorc")
        );
        assert_eq!(
            class.requirements,
            vec![
                AdvancedClassRequirement {
                    story_class_id: own_story,
                    legacy_unlock_id: None,
                    unnamed_flags: vec![],
                },
                AdvancedClassRequirement {
                    story_class_id: other_story,
                    legacy_unlock_id: Some(0xe000_33de_33e7_1eb3),
                    unnamed_flags: vec![2],
                },
            ]
        );

        let int = Value::Int;
        let dis = DisciplineRecord::from_fields(&fields(vec![
            fl(
                DIS_DISCIPLINE_UTILITY_PACKAGE_ID,
                Value::Ref(0xe000_2884_2970_4af4),
            ),
            fl(
                DIS_DISCIPLINE_UNLOCK_LEVEL_TO_UTILITY_CHOICES,
                Value::Map(vec![
                    (int(23), Value::List(vec![int(19), int(21), int(20)])),
                    (int(27), Value::List(vec![int(1), int(2), int(3)])),
                ]),
            ),
            fl(
                DIS_DISCIPLINE_UTILITY_BIT_TO_UNLOCKED_ASSET,
                Value::Map(vec![(int(1), Value::Ref(0xe000_4dbd_c91d_a510))]),
            ),
            fl(
                DIS_DISCIPLINE_UNLOCKED_ASSET_TO_UTILITY_BIT,
                Value::Map(vec![(Value::Ref(0xe000_4dbd_c91d_a510), int(1))]),
            ),
            fl(
                DIS_DISCIPLINE_UTILITY_BIT_TO_UNLOCK_LEVEL,
                Value::Map(vec![(int(1), int(27)), (int(19), int(23))]),
            ),
            fl(
                DIS_DISCIPLINE_UNLOCK_LEVEL_TO_DEFAULT_UTILITY_BIT,
                Value::Map(vec![(int(23), int(20)), (int(27), int(1))]),
            ),
            fl(
                DIS_DISCIPLINE_UPGRADED_ABILITIES,
                Value::List(vec![Value::Ref(0xe000_bb6c_7841_f4ca)]),
            ),
            fl(DIS_DISCIPLINE_OFF_ROLE, Value::Enum(2)),
            fl(
                DIS_DISCIPLINE_ROLE_DETAILS_ID,
                Value::Ref(0x000b_fc49_0000_0135),
            ),
        ]));
        assert_eq!(dis.utility_package_id, Some(0xe000_2884_2970_4af4));
        assert_eq!(
            dis.unlock_level_to_utility_choices,
            BTreeMap::from([(23, vec![19, 21, 20]), (27, vec![1, 2, 3])])
        );
        assert_eq!(
            dis.utility_bit_to_unlocked_asset,
            BTreeMap::from([(1, 0xe000_4dbd_c91d_a510)])
        );
        assert_eq!(
            dis.unlocked_asset_to_utility_bit,
            BTreeMap::from([(0xe000_4dbd_c91d_a510, 1)])
        );
        assert_eq!(
            dis.utility_bit_to_unlock_level,
            BTreeMap::from([(1, 27), (19, 23)])
        );
        assert_eq!(
            dis.unlock_level_to_default_utility_bit,
            BTreeMap::from([(23, 20), (27, 1)])
        );
        assert_eq!(dis.upgraded_ability_ids, vec![0xe000_bb6c_7841_f4ca]);
        assert_eq!(dis.off_role, Some(2));
        assert_eq!(dis.role_details_id, Some(0x000b_fc49_0000_0135));
    }
}

/// Standard proximity aggro radius in metres when a `pkg.aggro.*` name does
/// not spell out an explicit metre distance (0.8 world units = 8 m).
pub const STANDARD_AGGRO_RADIUS_METRES: f32 = 8.0;

/// Combat and movement fields read from an `npc.*` prototype record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Npc {
    pub min_level: Option<i64>,
    /// The highest level the record fights at. A record names it on almost
    /// every NPC in the install.
    pub max_level: Option<i64>,
    /// Level offset applied relative to area or player level (`npcLevelOffset`).
    pub level_offset: Option<i64>,
    /// Minimum level when dynamic level scaling is active (`npcLevelScalingMinLevel`).
    pub scaling_min_level: Option<i64>,
    /// Maximum level when dynamic level scaling is active (`npcLevelScalingMaxLevel`).
    pub scaling_max_level: Option<i64>,
    pub toughness: Option<i64>,
    pub faction: Option<i64>,
    pub class_package: Option<u64>,
    pub ability_package: Option<u64>,
    /// Its own ability packages (`npcAbilityPackages`).
    pub ability_packages: Vec<u64>,
    pub movement_package: Option<String>,
    pub wander_package: Option<String>,
    pub aggro_package: Option<String>,
    /// Whether this NPC initiates combat on sight (`npcAggressive`).
    pub aggressive: Option<bool>,
    /// Visual scale multiplier (`npcTemplateVisualDataScaleAdjustment`).
    pub scale_adjustment: Option<f32>,
    /// Species scale table key (`npcTemplateVisualDataSpecieScale`), looked up
    /// in [`SpeciesTable`] (`chrSpeciesScalePrototype`).
    pub species_scale_id: Option<i64>,
    /// Idle animation class name (`npcIdleAnimationClass`).
    pub idle_animation_class: Option<String>,
    /// Vendor package names (`npcVendorPackages`).
    pub vendor_packages: Vec<String>,
    /// Whether this NPC offers gear repair (`npcVendorRepair`).
    pub vendor_repair: bool,
    /// Loot package references (`npcLootPackages`).
    pub loot_packages: Vec<u64>,
}

impl Npc {
    pub fn from_fields(f: &Fields) -> Self {
        let mut npc = Npc::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (NPC_MIN_LEVEL, v) => npc.min_level = int_value(v),
                (NPC_MAX_LEVEL, v) => npc.max_level = int_value(v),
                (NPC_LEVEL_OFFSET, v) => npc.level_offset = int_value(v),
                (NPC_LEVEL_SCALING_MIN, v) => npc.scaling_min_level = int_value(v),
                (NPC_LEVEL_SCALING_MAX, v) => npc.scaling_max_level = int_value(v),
                (NPC_TOUGHNESS, v) => npc.toughness = int_value(v),
                (NPC_FACTION, v) => npc.faction = int_value(v),
                (NPC_CLASS_PACKAGE, v) => npc.class_package = ref_id(v),
                (CHR_ABILITY_PACKAGE, v) => npc.ability_package = ref_id(v),
                (NPC_ABILITY_PACKAGES, Value::List(items)) => {
                    npc.ability_packages = items.iter().filter_map(ref_id).collect();
                }
                (NPC_MOVEMENT_PACKAGE, Value::Str(s)) => npc.movement_package = Some(s.clone()),
                (NPC_WANDER_PACKAGE, Value::Str(s)) => npc.wander_package = Some(s.clone()),
                (NPC_AGGRO_PACKAGE, Value::Str(s)) => npc.aggro_package = Some(s.clone()),
                (NPC_AGGRESSIVE, Value::Bool(v)) => npc.aggressive = Some(*v),
                (NPC_SCALE_ADJUSTMENT, Value::Float(v)) => npc.scale_adjustment = Some(*v),
                (NPC_SPECIE_SCALE, v) => npc.species_scale_id = int_value(v),
                (NPC_IDLE_ANIMATION_CLASS, Value::Str(s)) => {
                    npc.idle_animation_class = Some(s.clone())
                }
                (NPC_VENDOR_PACKAGES, Value::List(items)) => {
                    npc.vendor_packages = items
                        .iter()
                        .filter_map(|v| match v {
                            Value::Str(s) => Some(s.clone()),
                            _ => None,
                        })
                        .collect();
                }
                (NPC_VENDOR_REPAIR, Value::Bool(b)) => npc.vendor_repair = *b,
                (NPC_LOOT_PACKAGES, Value::List(items)) => {
                    npc.loot_packages = items.iter().filter_map(ref_id).collect();
                }
                _ => {}
            }
        }
        npc
    }
}

/// One species entry from `chrSpeciesScalePrototype`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeciesEntry {
    pub id: i64,
    pub name: String,
    pub scale: f32,
}

/// All species names and visual scale multipliers read from
/// `chrSpeciesScalePrototype` (`chrSpeciesNameLookup` and `chrSpeciesScaleLookup`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpeciesTable {
    pub entries: Vec<SpeciesEntry>,
}

impl SpeciesTable {
    pub fn from_fields(f: &Fields) -> Self {
        let mut names: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
        let mut scales: std::collections::HashMap<i64, f32> = std::collections::HashMap::new();
        for field in &f.fields {
            match (field.id, &field.value) {
                (CHR_SPECIES_NAME_LOOKUP, Value::Map(items)) => {
                    for (k, v) in items {
                        if let (Some(id), Value::Str(name)) = (int_value(k), v) {
                            names.insert(id, name.clone());
                        }
                    }
                }
                (CHR_SPECIES_SCALE_LOOKUP, Value::Map(items)) => {
                    for (k, v) in items {
                        if let (Some(id), Value::Float(scale)) = (int_value(k), v) {
                            scales.insert(id, *scale);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut entries: Vec<SpeciesEntry> = names
            .into_iter()
            .map(|(id, name)| SpeciesEntry {
                id,
                name,
                scale: scales.get(&id).copied().unwrap_or(1.0),
            })
            .collect();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Self { entries }
    }

    pub fn by_id(&self, id: i64) -> Option<&SpeciesEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn by_name(&self, name: &str) -> Option<&SpeciesEntry> {
        self.entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }
}

/// One body spec from `chrSpecPrototype`.
#[derive(Debug, Clone, PartialEq)]
pub struct BodySpec {
    pub id: i64,
    /// The spec's short name, such as "bma" for a human body or "rancor".
    pub name: String,
    /// The body's radius in metres (`chrSpecMeleeDistance`). Every range is
    /// measured from the edge of the larger of two bodies. `None` when the
    /// spec gives none, or one that is not above zero.
    pub melee_distance_metres: Option<f32>,
}

impl BodySpec {
    /// The body's radius in centimetres on a character drawn at `scale`.
    /// `scale` is the NPC's scale adjustment times its species' scale. That
    /// the radius grows with the scale is inferred.
    pub fn radius_cm(&self, scale: f32) -> Option<i32> {
        self.melee_distance_metres
            .map(|m| (m * 100.0 * scale).round() as i32)
            .filter(|cm| *cm > 0)
    }
}

/// Every body spec, read from `chrSpecPrototype`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BodySpecTable {
    /// The specs in the order of their names.
    pub entries: Vec<BodySpec>,
}

impl BodySpecTable {
    pub fn from_fields(f: &Fields) -> Self {
        let mut entries = Vec::new();
        for field in &f.fields {
            let (CHR_SPEC_LOOKUP, Value::Map(items)) = (field.id, &field.value) else {
                continue;
            };
            for (k, v) in items {
                let (Some(id), Value::Object(spec)) = (int_value(k), v) else {
                    continue;
                };
                let mut entry = BodySpec {
                    id,
                    name: String::new(),
                    melee_distance_metres: None,
                };
                for field in spec {
                    match (field.id, &field.value) {
                        (CHR_SPEC_NAME, Value::Str(name)) => entry.name = name.clone(),
                        (CHR_SPEC_MELEE_DISTANCE, Value::Float(v)) if *v > 0.0 => {
                            entry.melee_distance_metres = Some(*v * 10.0);
                        }
                        _ => {}
                    }
                }
                entries.push(entry);
            }
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        Self { entries }
    }

    pub fn by_id(&self, id: i64) -> Option<&BodySpec> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn by_name(&self, name: &str) -> Option<&BodySpec> {
        self.entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }
}

/// A faction package's attitude toward Republic or Empire player characters,
/// read from `chrFactionPackagesPrototype` (`chrFactionPackageRepublicPCsAttitude`
/// and `chrFactionPackageEmpirePCsAttitude`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactionAttitude {
    /// Hostile to player characters (`Enum(2)`).
    Hostile,
    /// Friendly or non-hostile to player characters (`Enum(3)`).
    Friendly,
    /// Any other enum value.
    Other(i64),
}

impl FactionAttitude {
    fn from_enum(value: i64) -> Self {
        match value {
            2 => Self::Hostile,
            3 => Self::Friendly,
            other => Self::Other(other),
        }
    }
}

/// One faction package entry from `chrFactionPackagesPrototype`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactionPackage {
    pub id: i64,
    pub name: String,
    pub republic_attitude: Option<FactionAttitude>,
    pub empire_attitude: Option<FactionAttitude>,
    pub opposing_factions: std::collections::HashSet<i64>,
    pub defended_factions: std::collections::HashSet<i64>,
    pub deal_real_damage_to_npcs: bool,
}

/// Faction attitude lookup table read from `chrFactionPackagesPrototype`
/// (`chrFactionSpecToPackageMap`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactionTable {
    pub packages: std::collections::HashMap<i64, FactionPackage>,
}

impl FactionTable {
    pub fn from_fields(f: &Fields) -> Self {
        let mut packages = std::collections::HashMap::new();
        for field in &f.fields {
            if field.id != CHR_FACTION_SPEC_TO_PACKAGE_MAP {
                continue;
            }
            let Value::Map(entries) = &field.value else {
                continue;
            };
            for (k, v) in entries {
                let (Some(id), Value::Object(obj)) = (int_value(k), v) else {
                    continue;
                };
                let mut name = String::new();
                let mut republic_attitude = None;
                let mut empire_attitude = None;
                let mut opposing_factions = std::collections::HashSet::new();
                let mut defended_factions = std::collections::HashSet::new();
                let mut deal_real_damage_to_npcs = false;
                for sub in obj {
                    match (sub.id, &sub.value) {
                        (CBT_FACTION_STRING, Value::Str(s)) => name = s.clone(),
                        (CHR_FACTION_REPUBLIC_ATTITUDE, v) => {
                            republic_attitude = int_value(v).map(FactionAttitude::from_enum);
                        }
                        (CHR_FACTION_EMPIRE_ATTITUDE, v) => {
                            empire_attitude = int_value(v).map(FactionAttitude::from_enum);
                        }
                        (CHR_FACTION_OPPOSING_FACTIONS, Value::Map(map_entries)) => {
                            for (fk, fv) in map_entries {
                                if !matches!(fv, Value::Bool(false))
                                    && let Some(fid) = int_value(fk)
                                {
                                    opposing_factions.insert(fid);
                                }
                            }
                        }
                        (CHR_FACTION_DEFENDED_FACTIONS, Value::Map(map_entries)) => {
                            for (fk, fv) in map_entries {
                                if !matches!(fv, Value::Bool(false))
                                    && let Some(fid) = int_value(fk)
                                {
                                    defended_factions.insert(fid);
                                }
                            }
                        }
                        (CHR_FACTION_DEAL_REAL_DAMAGE_TO_NPCS, Value::Bool(b)) => {
                            deal_real_damage_to_npcs = *b;
                        }
                        _ => {}
                    }
                }
                packages.insert(
                    id,
                    FactionPackage {
                        id,
                        name,
                        republic_attitude,
                        empire_attitude,
                        opposing_factions,
                        defended_factions,
                        deal_real_damage_to_npcs,
                    },
                );
            }
        }
        Self { packages }
    }

    /// Looks up a faction package by its symbolic `cbtFactionString` name
    /// (case-insensitive).
    pub fn by_name(&self, token: &str) -> Option<&FactionPackage> {
        self.packages
            .values()
            .find(|pkg| pkg.name.eq_ignore_ascii_case(token))
    }

    /// Returns whether an NPC with `faction_id` is hostile to a player of the
    /// given alignment (`empire_player == false` for Republic, `true` for Empire).
    pub fn is_hostile_to(&self, faction_id: i64, empire_player: bool) -> bool {
        let Some(pkg) = self.packages.get(&faction_id) else {
            return false;
        };
        let attitude = if empire_player {
            pkg.empire_attitude
        } else {
            pkg.republic_attitude
        };
        attitude == Some(FactionAttitude::Hostile)
    }
}

/// Encounter timing, cap, and music cues read from an `enc.*` prototype record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Encounter {
    /// Minimum pull delay in seconds (`spnEncounterAggroDelayMin`).
    pub aggro_delay_min_secs: Option<f32>,
    /// Maximum pull delay in seconds (`spnEncounterAggroDelayMax`).
    pub aggro_delay_max_secs: Option<f32>,
    /// Maximum simultaneous living units in the encounter (`spnEncounterMaxAlive`).
    pub max_alive: Option<i64>,
    /// Combat intro music cue (`spnEncounterMusicCombatIntro`).
    pub music_combat_intro: Option<String>,
    /// Main combat music cue (`spnEncounterMusicCombatMain`).
    pub music_combat_main: Option<String>,
    /// Combat victory music cue (`spnEncounterMusicCombatSuccess`).
    pub music_combat_success: Option<String>,
    /// Whether this is one of the world's standing mob encounters, whose
    /// units come back after they are defeated ([`SPN_ENCOUNTER_WORLD_MOB`]).
    pub world_mob: bool,
}

impl Encounter {
    pub fn from_fields(f: &Fields) -> Self {
        let mut enc = Encounter::default();
        for field in &f.fields {
            match (field.id, &field.value) {
                (SPN_ENCOUNTER_AGGRO_DELAY_MIN, Value::Float(v)) => {
                    enc.aggro_delay_min_secs = Some(*v)
                }
                (SPN_ENCOUNTER_AGGRO_DELAY_MAX, Value::Float(v)) => {
                    enc.aggro_delay_max_secs = Some(*v)
                }
                (SPN_ENCOUNTER_MAX_ALIVE, v) => enc.max_alive = int_value(v),
                (SPN_ENCOUNTER_WORLD_MOB, Value::Bool(b)) => enc.world_mob = *b,
                (SPN_ENCOUNTER_MUSIC_COMBAT_INTRO, Value::Str(s)) => {
                    enc.music_combat_intro = Some(s.clone())
                }
                (SPN_ENCOUNTER_MUSIC_COMBAT_MAIN, Value::Str(s)) => {
                    enc.music_combat_main = Some(s.clone())
                }
                (SPN_ENCOUNTER_MUSIC_COMBAT_SUCCESS, Value::Str(s)) => {
                    enc.music_combat_success = Some(s.clone())
                }
                _ => {}
            }
        }
        enc
    }

    /// The encounter's midpoint pull delay in milliseconds when either bound is present.
    pub fn pull_delay_ms(&self) -> Option<u64> {
        let secs = match (self.aggro_delay_min_secs, self.aggro_delay_max_secs) {
            (Some(lo), Some(hi)) => (lo + hi) * 0.5,
            (Some(v), None) | (None, Some(v)) => v,
            (None, None) => return None,
        };
        if !secs.is_finite() || secs < 0.0 {
            return None;
        }
        Some((secs * 1000.0).round() as u64)
    }
}

/// Proximity pull radius and bring-a-friend distance in metres for a
/// `pkg.aggro.*` package.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AggroPackageSpec {
    pub radius_metres: f32,
    pub friend_radius_metres: Option<f32>,
}

/// Measured `pkg.aggro.npc.*` packages (`1` world unit = `10.0 m`).
///
/// None has a friend radius. The captures hold only the farthest NPC that
/// joined within three seconds (94 m for `exterior`), and do not tell
/// members of the same encounter from strangers, so that number is no call
/// radius. Enemies of one encounter pull together through their link instead.
pub fn aggro_package_spec(aggro_package: &str) -> Option<AggroPackageSpec> {
    let suffix = aggro_package.strip_prefix("pkg.aggro.")?;
    if suffix.contains("no_aggro") || suffix == "player" || suffix == "companion" {
        return None;
    }
    match suffix {
        "npc.exterior" => {
            return Some(AggroPackageSpec {
                radius_metres: 13.04,
                friend_radius_metres: None,
            });
        }
        "npc.exterior_high_baf" => {
            return Some(AggroPackageSpec {
                radius_metres: 13.55,
                friend_radius_metres: None,
            });
        }
        // The emulator measured 51.19 m here, from 19 pulls. That is four
        // times the plain exterior package and it pulled whole camps at once,
        // so this uses the plain package's radius instead (inferred).
        "npc.exterior_no_baf" => {
            return Some(AggroPackageSpec {
                radius_metres: 13.04,
                friend_radius_metres: None,
            });
        }
        "npc.interior" => {
            return Some(AggroPackageSpec {
                radius_metres: 4.97,
                friend_radius_metres: None,
            });
        }
        "npc.interior_no_baf" => {
            return Some(AggroPackageSpec {
                radius_metres: 8.88,
                friend_radius_metres: None,
            });
        }
        "npc.standard" => {
            return Some(AggroPackageSpec {
                radius_metres: 15.71,
                friend_radius_metres: None,
            });
        }
        _ => {}
    }
    let parts: Vec<&str> = suffix.split('_').collect();
    for i in 0..parts.len() {
        let token = parts[i];
        if let Some(num) = token
            .strip_suffix("meter")
            .or_else(|| token.strip_suffix('m'))
            && !num.is_empty()
            && num.chars().all(|c| c.is_ascii_digit())
            && let Ok(metres) = num.parse::<f32>()
        {
            return Some(AggroPackageSpec {
                radius_metres: metres,
                friend_radius_metres: None,
            });
        }
        if !token.is_empty()
            && token.chars().all(|c| c.is_ascii_digit())
            && matches!(parts.get(i + 1).copied(), Some("m" | "meter"))
            && let Ok(metres) = token.parse::<f32>()
        {
            return Some(AggroPackageSpec {
                radius_metres: metres,
                friend_radius_metres: None,
            });
        }
    }
    Some(AggroPackageSpec {
        radius_metres: STANDARD_AGGRO_RADIUS_METRES,
        friend_radius_metres: None,
    })
}

/// Proximity pull radius in metres from an NPC's `pkg.aggro.*` package name,
/// or `None` when the package never pulls (`no_aggro`, `player`, `companion`).
///
/// Verified against the client GOM buckets: `pkg.aggro.*` prototypes do not
/// ship in the client install (server-side only), so the package name string
/// on `npc.*` records is the only aggro-radius data available to the client.
/// Explicit metre suffixes such as `_35_meter` or `_70m` are read directly;
/// measured `pkg.aggro.npc.*` packages use captured retail radii, and other
/// named packages fall back to [`STANDARD_AGGRO_RADIUS_METRES`].
pub fn aggro_radius_metres(aggro_package: &str) -> Option<f32> {
    aggro_package_spec(aggro_package).map(|s| s.radius_metres)
}

#[cfg(test)]
mod combat_movement_tests {
    use super::*;

    fn fl(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    #[test]
    fn an_npc_reads_the_levels_its_record_names() {
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(NPC_MAX_LEVEL, Value::Int(43)),
                fl(NPC_MIN_LEVEL, Value::Int(40)),
            ],
        };
        let npc = Npc::from_fields(&fields);
        assert_eq!(npc.max_level, Some(43));
        assert_eq!(npc.min_level, Some(40));
    }

    #[test]
    fn a_body_spec_gives_its_radius_at_a_scale() {
        let spec = |name: &str, distance: Option<f32>| {
            let mut fields = vec![fl(CHR_SPEC_NAME, Value::Str(name.into()))];
            fields.extend(distance.map(|d| fl(CHR_SPEC_MELEE_DISTANCE, Value::Float(d))));
            Value::Object(fields)
        };
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![fl(
                CHR_SPEC_LOOKUP,
                Value::Map(vec![
                    (Value::Int(7), spec("rancor", Some(0.7))),
                    (Value::Int(3), spec("bma", Some(0.1))),
                    (Value::Int(9), spec("nothing", Some(0.0))),
                    (Value::Int(11), spec("unsaid", None)),
                ]),
            )],
        };
        let table = BodySpecTable::from_fields(&fields);
        assert_eq!(table.entries.len(), 4);
        assert_eq!(table.by_name("bma").unwrap().radius_cm(1.0), Some(100));
        assert_eq!(table.by_name("Rancor").unwrap().radius_cm(1.5), Some(1_050));
        assert_eq!(table.by_id(9).unwrap().radius_cm(1.0), None);
        assert_eq!(table.by_id(11).unwrap().radius_cm(1.0), None);
        assert_eq!(table.by_name("nobody"), None);
    }

    #[test]
    fn reads_ability_cast_channel_gcd_and_range_fields() {
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(0x4000_0000_3d2e_41fe, Value::Float(1.5)),
                fl(0x4000_0000_3d2e_4219, Value::Float(2.0)),
                fl(0x4000_0000_3d2e_421a, Value::Float(3.0)),
                fl(0x4000_0000_3d2e_421f, Value::Float(0.4)),
                fl(0x4000_0000_3d2e_4220, Value::Float(3.0)),
                fl(0x4000_0000_3d2e_4226, Value::Enum(2)),
                fl(0x4000_000a_1d6b_4918, Value::List(vec![Value::Ref(42)])),
            ],
        };
        let a = Ability::from_fields(&fields);
        assert_eq!(a.global_cooldown_seconds, Some(1.5));
        assert_eq!(a.casting_seconds, Some(2.0));
        assert_eq!(a.channeling_seconds, Some(3.0));
        assert_eq!(a.min_range_metres, Some(4.0));
        assert_eq!(a.max_range_metres, Some(30.0));
        assert_eq!(a.target_rule, Some(2));
        assert_eq!(a.effect_ids, vec![42]);
    }

    #[test]
    fn reads_effect_meta_and_aoe_shapes() {
        let rank = vec![
            fl(EFF_DURATION, Value::Time(6_000)),
            fl(EFF_TICK_INTERVAL, Value::Time(1_000)),
            fl(EFF_GCD, Value::Time(1_500)),
            fl(
                EFFECTS,
                Value::List(vec![Value::Object(vec![
                    fl(
                        EFF_TARGET_FILTERS,
                        Value::List(vec![Value::Object(vec![
                            fl(EFF_TARGET_FILTER_NAME, Value::Enum(FILTER_CONE)),
                            fl(
                                FLOAT_PARAMS,
                                Value::Map(vec![
                                    (Value::Int(PARAM_CONE_RANGE), Value::Float(1.0)),
                                    (Value::Int(PARAM_CONE_ARC), Value::Float(60.0)),
                                ]),
                            ),
                            fl(
                                INT_PARAMS,
                                Value::Map(vec![(Value::Int(PARAM_TARGET_CAP), Value::Int(5))]),
                            ),
                        ])]),
                    ),
                    fl(
                        ACTIONS,
                        Value::List(vec![
                            Value::Object(vec![
                                fl(ACTION_TYPE, Value::Enum(ACTION_ACTION_POINT_GAIN)),
                                fl(
                                    FLOAT_PARAMS,
                                    Value::Map(vec![(Value::Int(PARAM_AMOUNT), Value::Float(2.0))]),
                                ),
                            ]),
                            Value::Object(vec![
                                fl(ACTION_TYPE, Value::Enum(ACTION_WEAPON_DAMAGE)),
                                fl(
                                    INT_PARAMS,
                                    Value::Map(vec![(Value::Int(PARAM_SPELL_TYPE), Value::Int(3))]),
                                ),
                            ]),
                            Value::Object(vec![fl(ACTION_TYPE, Value::Enum(ACTION_STUN))]),
                            Value::Object(vec![fl(ACTION_TYPE, Value::Enum(ACTION_TAUNT))]),
                        ]),
                    ),
                ])]),
            ),
        ];
        let meta = effect_meta(&rank);
        assert_eq!(meta.duration_ms, Some(6_000));
        assert_eq!(meta.tick_interval_ms, Some(1_000));
        assert_eq!(meta.gcd_ms, Some(1_500));
        assert_eq!(meta.action_point_gain, 2.0);
        assert!(meta.has_stun);
        assert!(meta.taunts, "action 106 forces the target onto the caster");
        assert_eq!(meta.spell_type, SpellType::Force);
        assert_eq!(
            meta.areas,
            vec![AreaShape::Cone {
                range_metres: 10.0,
                arc_degrees: 60.0,
                max_targets: 5,
            }]
        );
    }

    #[test]
    fn parses_aggro_package_radii() {
        assert_eq!(aggro_radius_metres("pkg.aggro.no_aggro"), None);
        assert_eq!(aggro_radius_metres("pkg.aggro.player"), None);
        assert_eq!(aggro_radius_metres("pkg.aggro.rigid_35_meter"), Some(35.0));
        assert_eq!(aggro_radius_metres("pkg.aggro.raid_70m"), Some(70.0));
        assert_eq!(
            aggro_radius_metres("pkg.aggro.standard"),
            Some(STANDARD_AGGRO_RADIUS_METRES)
        );
        assert_eq!(
            aggro_package_spec("pkg.aggro.npc.exterior"),
            Some(AggroPackageSpec {
                radius_metres: 13.04,
                friend_radius_metres: None,
            })
        );
        assert_eq!(
            aggro_package_spec("pkg.aggro.npc.exterior_high_baf"),
            Some(AggroPackageSpec {
                radius_metres: 13.55,
                friend_radius_metres: None,
            })
        );
        assert_eq!(
            aggro_package_spec("pkg.aggro.npc.exterior_no_baf"),
            Some(AggroPackageSpec {
                radius_metres: 13.04,
                friend_radius_metres: None,
            })
        );
        assert_eq!(
            aggro_package_spec("pkg.aggro.npc.interior"),
            Some(AggroPackageSpec {
                radius_metres: 4.97,
                friend_radius_metres: None,
            })
        );
        assert_eq!(
            aggro_package_spec("pkg.aggro.npc.interior_no_baf"),
            Some(AggroPackageSpec {
                radius_metres: 8.88,
                friend_radius_metres: None,
            })
        );
        assert_eq!(
            aggro_package_spec("pkg.aggro.npc.standard"),
            Some(AggroPackageSpec {
                radius_metres: 15.71,
                friend_radius_metres: None,
            })
        );
    }

    #[test]
    fn reads_npc_extended_and_encounter_fields() {
        let npc_fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(NPC_AGGRESSIVE, Value::Bool(true)),
                fl(NPC_SCALE_ADJUSTMENT, Value::Float(1.3)),
                fl(
                    NPC_IDLE_ANIMATION_CLASS,
                    Value::Str("Droid - Assassin".into()),
                ),
            ],
        };
        let npc = Npc::from_fields(&npc_fields);
        assert_eq!(npc.aggressive, Some(true));
        assert_eq!(npc.scale_adjustment, Some(1.3));
        assert_eq!(
            npc.idle_animation_class.as_deref(),
            Some("Droid - Assassin")
        );

        let vendor_npc = Npc::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(
                    NPC_VENDOR_PACKAGES,
                    Value::List(vec![
                        Value::Str("pkg.vendor.tier01.armor.medium".into()),
                        Value::Str("pkg.vendor.tier01.armor.medium_tyt".into()),
                        Value::Int(42),
                    ]),
                ),
                fl(NPC_VENDOR_REPAIR, Value::Bool(true)),
            ],
        });
        assert_eq!(
            vendor_npc.vendor_packages,
            vec![
                "pkg.vendor.tier01.armor.medium".to_string(),
                "pkg.vendor.tier01.armor.medium_tyt".to_string(),
            ]
        );
        assert!(vendor_npc.vendor_repair);

        let non_vendor_npc = Npc::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![],
        });
        assert!(non_vendor_npc.vendor_packages.is_empty());
        assert!(!non_vendor_npc.vendor_repair);

        let enc_fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(SPN_ENCOUNTER_AGGRO_DELAY_MIN, Value::Float(0.2)),
                fl(SPN_ENCOUNTER_AGGRO_DELAY_MAX, Value::Float(0.8)),
                fl(SPN_ENCOUNTER_MAX_ALIVE, Value::Int(4)),
                fl(
                    SPN_ENCOUNTER_MUSIC_COMBAT_MAIN,
                    Value::Str("action.highintensity.imperial_07".into()),
                ),
            ],
        };
        let enc = Encounter::from_fields(&enc_fields);
        assert_eq!(enc.pull_delay_ms(), Some(500));
        assert_eq!(enc.max_alive, Some(4));
        assert_eq!(
            enc.music_combat_main.as_deref(),
            Some("action.highintensity.imperial_07")
        );

        let npp = NppSoundsets::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(
                    NPP_SOUND_PACKAGE,
                    Value::Str("human_republic_low_female_01".into()),
                ),
                fl(
                    NPP_ARMOR_SOUNDSET_OVERRIDE,
                    Value::Str("armor_metal".into()),
                ),
                fl(
                    NPP_MOVEMENT_SOUNDSET_OVERRIDE,
                    Value::Str("droid_probe".into()),
                ),
            ],
        });
        assert_eq!(
            npp.sound_package.as_deref(),
            Some("human_republic_low_female_01")
        );
        assert_eq!(npp.armor_soundset.as_deref(), Some("armor_metal"));
        assert_eq!(npp.movement_soundset.as_deref(), Some("droid_probe"));

        let spn = SpawnerAnim::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(SPN_ENTRY_ANIMATION, Value::Ref(0x1234)),
                fl(
                    SPN_IDLE_ANIMATION_INDICES,
                    Value::List(vec![Value::Int(2), Value::Int(5)]),
                ),
            ],
        });
        assert_eq!(spn.entry_animation, Some(0x1234));
        assert_eq!(spn.idle_indices, vec![2, 5]);

        let world = WorldAreaMeta::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(MAP_DATA_CONTAINER_AREA_ID, Value::Ref(42)),
                fl(MAP_NAME, Value::Str("tython".into())),
                fl(MAP_MOUNT_ALLOWED, Value::Bool(true)),
                fl(MAP_IS_HEROIC, Value::Bool(false)),
            ],
        });
        assert_eq!(world.area_id, Some(42));
        assert_eq!(world.map_name.as_deref(), Some("tython"));
        assert!(world.mount_allowed);
        assert!(!world.is_heroic);

        let item = ItemRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(ITM_APPEARANCE_SPEC, Value::Ref(100)),
                fl(
                    ITM_APPEARANCE_SPEC_BY_CLASS,
                    Value::Map(vec![(Value::Ref(7), Value::Ref(200))]),
                ),
            ],
        });
        assert_eq!(item.appearance_for_class(Some(7)), Some(200));
        assert_eq!(item.appearance_for_class(Some(8)), Some(100));

        let ipp = ItemAppearanceRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(IPP_COLOR_SCHEME, Value::Int(1378927)),
                fl(
                    IPP_VO_SOUND_TYPE_OVERRIDE,
                    Value::Str("helmet.standard03".into()),
                ),
                fl(IPP_FX_DEFAULT_COLOR, Value::Str("PURPLE".into())),
            ],
        });
        assert_eq!(ipp.color_scheme, Some(1378927));
        assert_eq!(
            ipp.vo_sound_type_override.as_deref(),
            Some("helmet.standard03")
        );
        assert_eq!(ipp.fx_default_color.as_deref(), Some("PURPLE"));

        let emt = EmoteRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(CMD_EMOTE_COMMAND, Value::Str("emt.farewell".into())),
                fl(
                    CMD_EMOTE_APPEARANCE,
                    Value::Str("epp.emote.farewell".into()),
                ),
                fl(CMD_EMOTE_LOOP, Value::Bool(true)),
            ],
        });
        assert_eq!(emt.command.as_deref(), Some("emt.farewell"));
        assert_eq!(emt.appearance_epp.as_deref(), Some("epp.emote.farewell"));
        assert!(emt.loops);

        let pth = PatrolPathRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(PTH_TRAVERSAL_STYLE, Value::Enum(3)),
                fl(
                    PTH_POINTS_LIST,
                    Value::Map(vec![(
                        Value::Int(2),
                        Value::Object(vec![
                            fl(PTH_POINT_ID, Value::Int(2)),
                            fl(PTH_POINT_WAIT_ENABLED, Value::Bool(true)),
                            fl(PTH_POINT_WAIT_TIMEOUT, Value::Float(5.0)),
                        ]),
                    )]),
                ),
            ],
        });
        assert_eq!(pth.traversal_style, Some(3));
        assert_eq!(pth.points.len(), 1);
        assert!(pth.points[0].wait_enabled);

        let mpn = MapNoteRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(MPN_ICON_ASSET, Value::Str("Wonkavator".into())),
                fl(
                    MPN_MAP_LINK,
                    Value::Object(vec![fl(MAP_LINK_AREA_ID, Value::Ref(77))]),
                ),
            ],
        });
        assert_eq!(mpn.icon_asset.as_deref(), Some("Wonkavator"));
        assert_eq!(mpn.link_area_id, Some(77));

        let tax = TaxiRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![fl(
                TAX_ROUTES,
                Value::List(vec![Value::Object(vec![
                    fl(TAX_ROUTE_DESTINATION, Value::Ref(88)),
                    fl(TAX_ROUTE_PATH, Value::Str("pth.taxi.test".into())),
                    fl(TAX_ROUTE_COST, Value::Int(300)),
                ])]),
            )],
        });
        assert_eq!(tax.routes.len(), 1);
        assert_eq!(tax.routes[0].cost, Some(300));

        let cdx = CodexRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(CDX_BIT_INDEX, Value::Int(392)),
                fl(CDX_LEVEL, Value::Int(16)),
                fl(CDX_IS_PLANET_CODEX, Value::Bool(true)),
            ],
        });
        assert_eq!(cdx.bit_index, Some(392));
        assert!(cdx.is_planet_codex);

        let galaxy = GalaxyMapRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(
                    GM_REGIONS,
                    Value::Map(vec![(
                        Value::Int(-32),
                        Value::Object(vec![
                            fl(GM_REGION_Y, Value::Int(-470)),
                            fl(GM_REGION_ZOOM, Value::Int(130)),
                            fl(
                                GM_REGION_CLIP,
                                Value::Str("mc_regionDistantOuterRim".into()),
                            ),
                        ]),
                    )]),
                ),
                fl(
                    GM_POIS,
                    Value::Map(vec![(
                        Value::Ref(20),
                        Value::Object(vec![
                            fl(GM_POI_REGION, Value::Int(-32)),
                            fl(GM_POI_AREA_ID, Value::Ref(20)),
                            fl(GM_POI_X, Value::Int(882)),
                            fl(
                                GM_POI_LANDING_ZONES,
                                Value::Map(vec![(
                                    Value::Ref(21),
                                    Value::Object(vec![
                                        fl(GM_LZ_AREA_ID, Value::Ref(21)),
                                        fl(GM_LZ_FACTION, Value::Enum(5)),
                                        fl(GM_LZ_TRAVEL_IF, Value::Ref(9)),
                                    ]),
                                )]),
                            ),
                            fl(
                                GM_POI_TRAVEL_SCRIPTS,
                                Value::Map(vec![(Value::Ref(1), Value::Ref(2))]),
                            ),
                            fl(
                                GM_POI_FREE_PERKS,
                                Value::List(vec![Value::Ref(7), Value::Ref(8)]),
                            ),
                        ]),
                    )]),
                ),
            ],
        });
        // A region at 0 leaves its field out, and ids can be negative.
        assert_eq!(galaxy.regions[0].id, -32);
        assert_eq!(galaxy.regions[0].zoom_to, [0, -470]);
        let poi = &galaxy.pois[0];
        assert_eq!((poi.area_id, poi.region, poi.travel_cost), (20, -32, 0));
        assert_eq!(poi.travel_scripts, vec![(1, 2)]);
        assert_eq!(poi.free_perks, vec![7, 8]);
        assert_eq!(poi.landing_zones[0].area_id, 21);
        assert_eq!(poi.landing_zones[0].travel_if, Some(9));
        assert_eq!(poi.landing_zones[0].visible_if, None);

        let phs = PhaseRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(PHS_EXIT_AREA_ID, Value::Ref(1234)),
                fl(PHS_REQUIRED_LEVEL, Value::Int(50)),
                fl(PHS_ALWAYS_ENTER, Value::Bool(true)),
                fl(PHS_CONDITIONAL_HYDRA_SCRIPT, Value::Ref(9901)),
                fl(PHS_HYDRA_LOCK_PASS, Value::Bool(true)),
                fl(
                    PHS_NORMAL_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(101), Value::Bool(true))]),
                ),
                fl(
                    PHS_HARD_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(102), Value::Bool(true))]),
                ),
                fl(
                    PHS_SOLO_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(103), Value::Bool(true))]),
                ),
                fl(
                    PHS_MASTER_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(104), Value::Bool(true))]),
                ),
                fl(
                    PHS_ONLY_SOLO_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(105), Value::Bool(true))]),
                ),
            ],
        });
        assert_eq!(phs.exit_area_id, Some(1234));
        assert_eq!(phs.required_level, Some(50));
        assert!(phs.always_enter);
        assert_eq!(phs.conditional_hydra_script, Some(9901));
        assert!(phs.hydra_lock_pass);
        assert_eq!(phs.normal_mode_access_quests, vec![101]);
        assert_eq!(phs.hard_mode_access_quests, vec![102]);
        assert_eq!(phs.solo_mode_access_quests, vec![103]);
        assert_eq!(phs.master_mode_access_quests, vec![104]);
        assert_eq!(phs.only_solo_mode_access_quests, vec![105]);

        let cnt = ContactRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(CNT_NPC_SPEC, Value::Ref(555)),
                fl(CNT_MAX_INFLUENCE, Value::Int(250_000)),
                fl(CNT_MAX_INFLUENCE_LEVEL, Value::Int(50)),
            ],
        });
        assert_eq!(cnt.npc_spec, Some(555));
        assert_eq!(cnt.max_influence_level, Some(50));

        let ach = AchievementRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(ACH_BIT_INDEX, Value::Int(4425)),
                fl(ACH_MAX_COUNTER, Value::Int(100)),
            ],
        });
        assert_eq!(ach.bit_index, Some(4425));
        assert_eq!(ach.max_counter, Some(100));

        let schem = SchematicRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(PRF_PROFESSION_LEVEL_REQ, Value::Int(440)),
                fl(PRF_SCHEMATIC_ITEM_SPEC, Value::Ref(777)),
                fl(
                    PRF_SCHEMATIC_MATERIALS,
                    Value::Map(vec![(Value::Ref(888), Value::Int(4))]),
                ),
            ],
        });
        assert_eq!(schem.level_required, Some(440));
        assert_eq!(schem.materials, vec![(888, 4)]);

        let tal = TalentRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(TAL_ICON, Value::Str("abl_sw_ma_relentless".into())),
                fl(
                    TAL_RANK_LIST,
                    Value::List(vec![Value::Int(1), Value::Int(2)]),
                ),
            ],
        });
        assert_eq!(tal.icon.as_deref(), Some("abl_sw_ma_relentless"));
        assert_eq!(tal.rank_count, 2);

        let dec = DecorationRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(DEC_MODEL_ID, Value::Ref(111)),
                fl(DEC_MAX_OWNED, Value::Int(10)),
                fl(DEC_STARTING_STATE, Value::Str("Placed".into())),
            ],
        });
        assert_eq!(dec.model_id, Some(111));
        assert_eq!(dec.max_owned, Some(10));

        let cos = CostumeRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(COS_VISUAL_APPEARANCE, Value::Ref(222)),
                fl(COS_SCALE, Value::Float(1.0)),
                fl(COS_DEFAULT_ACTIVE, Value::Bool(true)),
            ],
        });
        assert_eq!(cos.appearance_id, Some(222));
        assert!(cos.default_active);
    }

    #[test]
    fn reads_phase_record_difficulty_access_and_hydra_fields() {
        let phs = PhaseRecord::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                fl(PHS_EXIT_AREA_ID, Value::Ref(1234)),
                fl(PHS_REQUIRED_LEVEL, Value::Int(50)),
                fl(PHS_ALWAYS_ENTER, Value::Bool(true)),
                fl(PHS_CONDITIONAL_HYDRA_SCRIPT, Value::Ref(9901)),
                fl(PHS_HYDRA_LOCK_PASS, Value::Bool(true)),
                fl(
                    PHS_NORMAL_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(101), Value::Bool(true))]),
                ),
                fl(
                    PHS_HARD_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(102), Value::Bool(true))]),
                ),
                fl(
                    PHS_SOLO_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(103), Value::Bool(true))]),
                ),
                fl(
                    PHS_MASTER_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(104), Value::Bool(true))]),
                ),
                fl(
                    PHS_ONLY_SOLO_MODE_ACCESS_QUEST_IDS,
                    Value::Map(vec![(Value::Ref(105), Value::Bool(true))]),
                ),
            ],
        });
        assert_eq!(phs.exit_area_id, Some(1234));
        assert_eq!(phs.required_level, Some(50));
        assert!(phs.always_enter);
        assert_eq!(phs.conditional_hydra_script, Some(9901));
        assert!(phs.hydra_lock_pass);
        assert_eq!(phs.normal_mode_access_quests, vec![101]);
        assert_eq!(phs.hard_mode_access_quests, vec![102]);
        assert_eq!(phs.solo_mode_access_quests, vec![103]);
        assert_eq!(phs.master_mode_access_quests, vec![104]);
        assert_eq!(phs.only_solo_mode_access_quests, vec![105]);
    }

    #[test]
    fn reads_faction_table_and_negative_npc_faction_ids() {
        let rep_id: i64 = 1_086_966_210_362_573_345;
        let imp_id: i64 = -1_855_280_666_668_608_219;
        let hostile_all: i64 = 134_927_758_664_102_568;
        let table = FactionTable::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![fl(
                CHR_FACTION_SPEC_TO_PACKAGE_MAP,
                Value::Map(vec![
                    (
                        Value::Int(rep_id),
                        Value::Object(vec![
                            fl(CBT_FACTION_STRING, Value::Str("republic".into())),
                            fl(CHR_FACTION_REPUBLIC_ATTITUDE, Value::Enum(3)),
                            fl(CHR_FACTION_EMPIRE_ATTITUDE, Value::Enum(2)),
                            fl(
                                CHR_FACTION_OPPOSING_FACTIONS,
                                Value::Map(vec![
                                    (Value::Int(imp_id), Value::Bool(true)),
                                    (Value::Int(hostile_all), Value::Bool(false)),
                                ]),
                            ),
                            fl(
                                CHR_FACTION_DEFENDED_FACTIONS,
                                Value::Map(vec![(Value::Int(rep_id), Value::Bool(true))]),
                            ),
                            fl(CHR_FACTION_DEAL_REAL_DAMAGE_TO_NPCS, Value::Bool(true)),
                        ]),
                    ),
                    (
                        Value::Int(imp_id),
                        Value::Object(vec![
                            fl(CBT_FACTION_STRING, Value::Str("empire".into())),
                            fl(CHR_FACTION_REPUBLIC_ATTITUDE, Value::Enum(2)),
                            fl(CHR_FACTION_EMPIRE_ATTITUDE, Value::Enum(3)),
                        ]),
                    ),
                    (
                        Value::Int(hostile_all),
                        Value::Object(vec![
                            fl(CBT_FACTION_STRING, Value::Str("hostile2_noinsta".into())),
                            fl(CHR_FACTION_REPUBLIC_ATTITUDE, Value::Enum(2)),
                            fl(CHR_FACTION_EMPIRE_ATTITUDE, Value::Enum(2)),
                            fl(
                                CHR_FACTION_OPPOSING_FACTIONS,
                                Value::Map(vec![(Value::Int(rep_id), Value::Bool(true))]),
                            ),
                        ]),
                    ),
                ]),
            )],
        });
        assert!(!table.is_hostile_to(rep_id, false));
        assert!(table.is_hostile_to(rep_id, true));
        assert!(table.is_hostile_to(imp_id, false));
        assert!(!table.is_hostile_to(imp_id, true));
        assert!(table.is_hostile_to(hostile_all, false));
        assert!(table.is_hostile_to(hostile_all, true));
        assert!(!table.is_hostile_to(999, false));

        let rep_pkg = table.by_name("REPUBLIC").expect("republic package");
        assert_eq!(rep_pkg.id, rep_id);
        assert!(rep_pkg.opposing_factions.contains(&imp_id));
        assert!(!rep_pkg.opposing_factions.contains(&hostile_all));
        assert!(rep_pkg.defended_factions.contains(&rep_id));
        assert!(rep_pkg.deal_real_damage_to_npcs);
        assert!(table.by_name("missing_faction").is_none());

        let hostile_pkg = table
            .by_name("Hostile2_Noinsta")
            .expect("hostile2_noinsta package");
        assert!(!hostile_pkg.deal_real_damage_to_npcs);
        assert!(hostile_pkg.opposing_factions.contains(&rep_id));

        let npc = Npc::from_fields(&Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![fl(NPC_FACTION, Value::Int(imp_id))],
        });
        assert_eq!(npc.faction, Some(imp_id));
    }

    #[test]
    fn reads_dynamic_surface_palette_with_omitted_zero_fields() {
        let fields = Fields {
            header_ids: vec![],
            class: 13,
            fields: vec![
                fl(PALETTE_CONTRAST, Value::Float(0.4494)),
                fl(PALETTE_BRIGHTNESS, Value::Float(-0.0822)),
                fl(PALETTE_HUE, Value::Float(0.2802)),
                // Saturation omitted -> 0.0 (GOM omits zero-valued float fields).
                fl(
                    PALETTE_SPECULAR,
                    Value::Object(vec![
                        fl(RGBA_R, Value::Float(1.0)),
                        fl(RGBA_G, Value::Float(0.91)),
                        fl(RGBA_A, Value::Float(1.0)),
                    ]),
                ),
                fl(
                    PALETTE_ENV_MAP_ADJUST,
                    Value::List(vec![
                        Value::Float(0.0),
                        Value::Float(1.0),
                        Value::Float(0.0),
                        Value::Float(0.333),
                    ]),
                ),
            ],
        };
        let pal = surface_palette_from_fields(&fields).expect("palette");
        assert!((pal.saturation - 0.0).abs() < 1e-6);
        assert!((pal.contrast - 0.4494).abs() < 1e-6);
        assert!((pal.brightness - -0.0822).abs() < 1e-6);
        assert!((pal.hue - 0.2802).abs() < 1e-6);
        assert_eq!(pal.specular, [1.0, 0.91, 0.0]);
        assert_eq!(pal.metallic_specular, [1.0, 1.0, 1.0]);
        assert!((pal.env_map_adjust[3] - 0.333).abs() < 1e-6);

        let empty = Fields {
            header_ids: vec![],
            class: 13,
            fields: vec![],
        };
        assert!(surface_palette_from_fields(&empty).is_none());
    }
}

/// GOM field ids for dynamic palette prototypes (`dynamic.skincolor.*`,
/// `dynamic.haircolor.*`, `dynamic.eyecolor.*`, `dynamic.garmenthue.*`).
const PALETTE_SATURATION: u64 = 0x4000_0002_a88c_00c0;
const PALETTE_CONTRAST: u64 = 0x4000_0002_a88c_00c1;
const PALETTE_BRIGHTNESS: u64 = 0x4000_0002_a88c_00c2;
const PALETTE_HUE: u64 = 0x4000_0002_a88c_00c3;
const PALETTE_SPECULAR: u64 = 0x4000_0002_bf01_83b0;
const PALETTE_METALLIC_SPECULAR: u64 = 0x4000_0003_16c1_811e;
const PALETTE_CAR_PAINT_COLOR: u64 = 0x4000_0045_3c1a_3da0;
const PALETTE_ENV_MAP_ADJUST: u64 = 0x4000_0045_3c1a_3da7;
const PALETTE_METALLIC_ADJUST: u64 = 0x4000_0045_3c1a_3da9;

/// Subfield ids inside an embedded RGBA colour object.
const RGBA_R: u64 = 0x0000_0000_e101_edda;
const RGBA_G: u64 = 0x0000_0000_e101_eddb;
const RGBA_B: u64 = 0x0000_0000_e101_eddc;
const RGBA_A: u64 = 0x0000_0000_e101_eddd;

fn rgba_from_object(fields: &[Field]) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    for field in fields {
        if let Value::Float(v) = field.value {
            match field.id {
                RGBA_R => out[0] = v,
                RGBA_G => out[1] = v,
                RGBA_B => out[2] = v,
                RGBA_A => out[3] = v,
                _ => {}
            }
        }
    }
    out
}

fn vec4_from_list(items: &[Value], default: [f32; 4]) -> [f32; 4] {
    let mut out = default;
    for (slot, item) in out.iter_mut().zip(items) {
        if let Value::Float(v) = item {
            *slot = *v;
        }
    }
    out
}

/// Decodes an authored [`crate::mat::SurfacePalette`] from a `dynamic.skincolor.*`,
/// `dynamic.haircolor.*`, `dynamic.eyecolor.*`, or `dynamic.garmenthue.*` GOM
/// prototype record.
///
/// GOM omits float fields whose value is `0.0`, so omitted HSbc scalars and
/// omitted channels inside an embedded RGBA colour object default to `0.0`.
/// Returns `None` when the prototype carries no palette fields at all.
pub fn surface_palette_from_fields(fields: &Fields) -> Option<crate::mat::SurfacePalette> {
    let mut has_any = false;
    let mut out = crate::mat::SurfacePalette {
        hue: 0.0,
        saturation: 0.0,
        brightness: 0.0,
        contrast: 0.0,
        specular: [1.0, 1.0, 1.0],
        metallic_specular: [1.0, 1.0, 1.0],
        car_paint: [0.0; 4],
        metallic_adjust: [0.0, 1.0, 0.0, 1.0],
        env_map_adjust: [0.0, 1.0, 0.0, 1.0],
    };
    for field in &fields.fields {
        match (field.id, &field.value) {
            (PALETTE_SATURATION, Value::Float(v)) => {
                out.saturation = *v;
                has_any = true;
            }
            (PALETTE_CONTRAST, Value::Float(v)) => {
                out.contrast = *v;
                has_any = true;
            }
            (PALETTE_BRIGHTNESS, Value::Float(v)) => {
                out.brightness = *v;
                has_any = true;
            }
            (PALETTE_HUE, Value::Float(v)) => {
                out.hue = *v;
                has_any = true;
            }
            (PALETTE_SPECULAR, Value::Object(inner)) => {
                let c = rgba_from_object(inner);
                out.specular = [c[0], c[1], c[2]];
                has_any = true;
            }
            (PALETTE_METALLIC_SPECULAR, Value::Object(inner)) => {
                let c = rgba_from_object(inner);
                out.metallic_specular = [c[0], c[1], c[2]];
                has_any = true;
            }
            (PALETTE_CAR_PAINT_COLOR, Value::Object(inner)) => {
                out.car_paint = rgba_from_object(inner);
                has_any = true;
            }
            (PALETTE_ENV_MAP_ADJUST, Value::List(items)) => {
                out.env_map_adjust = vec4_from_list(items, out.env_map_adjust);
                has_any = true;
            }
            (PALETTE_METALLIC_ADJUST, Value::List(items)) => {
                out.metallic_adjust = vec4_from_list(items, out.metallic_adjust);
                has_any = true;
            }
            _ => {}
        }
    }
    has_any.then_some(out)
}
