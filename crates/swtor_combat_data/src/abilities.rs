//! The game's own abilities, read from the install: the `abl.*` objects and
//! the numbers their verified GOM fields hold.
//!
//! Nothing here is written from memory. An ability's identity is the id the
//! install gives it (its `abl.…` name, hashed as [`play::rotation::ability`]
//! hashes one), so a binding survives a patch and a renaming. Its numbers are
//! the fields checked against real abilities in `fmt_swtor::gom::known`:
//! cooldown, Force and action-point cost, maximum range, the animation it
//! plays, and its direct-damage actions.
//!
//! What this cannot say yet is an ability's tooltip text (`[verify]`, looked
//! up by hand the way the numbers were). The cast time, the channel time and
//! the global cooldown come from the record's own fields, and the class
//! package that gives an ability's training level is read in `crate::loadout`.
//! The catalog carries only what the install verifies rather than guessing the
//! rest, and the umbrella groups `docs/DESIGN.md` §16 wants are filled in by
//! our own classification of what the fields say.
//!
//! `tor ability <name>` reads one ability this way, so a real install can
//! check the whole chain before anything is built on it.

use fmt_swtor::gom::fields::Fields;
use fmt_swtor::gom::known::{self, Damage};
use play::AbilityId;
use std::collections::BTreeMap;
use swtor_world::catalog::{PrototypeCatalog, PrototypeSource};

/// One placeholder token from an ability's `ablDescriptionTokens` GOM list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DescriptionToken {
    /// `ablDescriptionTokenType` enum (2 = damage, 3 = healing, 4 = duration, etc.).
    pub kind: u32,
    /// `ablDescriptionTokenMultiplier` (defaults to `1.0`).
    pub multiplier: f32,
    /// `ablDescriptionTokenEffect` index (`-1` when unset).
    pub effect: i32,
    /// `ablDescriptionTokenSubEffect` index (`-1` when unset).
    pub sub_effect: i32,
}

const ABL_DESCRIPTION_TOKENS: u64 = 0x4000_000a_384b_793a;
const ABL_DESCRIPTION_TOKEN_TYPE: u64 = 0x4000_000a_384b_7939;
const ABL_DESCRIPTION_TOKEN_MULTIPLIER: u64 = 0x4000_000a_384b_793c;
const ABL_DESCRIPTION_TOKEN_EFFECT: u64 = 0x4000_000b_a38c_a337;
const ABL_DESCRIPTION_TOKEN_SUB_EFFECT: u64 = 0x4000_000b_a38c_a338;
const EFF_IS_INTERRUPTIBLE: u64 = 0x4000_000c_c675_361f;
const INIT_SET_INTERRUPTIBLE: i64 = 25;

/// True when a record or its sub-effect initializers explicitly mark a cast
/// uninterruptible (`effIsInterruptible = false` or `SetInterruptible(false)`).
fn has_uninterruptible_flag(fields: &[fmt_swtor::gom::fields::Field]) -> bool {
    use fmt_swtor::gom::effect::{INITIALIZER_NAME, INITIALIZERS, SUB_EFFECTS};
    use fmt_swtor::gom::fields::Value;
    if fields
        .iter()
        .any(|f| f.id == EFF_IS_INTERRUPTIBLE && f.value == Value::Bool(false))
    {
        return true;
    }
    let Some(Value::List(subs)) = fields
        .iter()
        .find(|f| f.id == SUB_EFFECTS)
        .map(|f| &f.value)
    else {
        return false;
    };
    subs.iter().any(|sub| {
        let Value::Object(sub_fields) = sub else {
            return false;
        };
        let Some(Value::List(inits)) = sub_fields
            .iter()
            .find(|f| f.id == INITIALIZERS)
            .map(|f| &f.value)
        else {
            return false;
        };
        inits.iter().any(|init| {
            let Value::Object(init_fields) = init else {
                return false;
            };
            let is_set_interruptible = init_fields.iter().any(|f| {
                f.id == INITIALIZER_NAME
                    && matches!(f.value, Value::Enum(INIT_SET_INTERRUPTIBLE) | Value::Int(INIT_SET_INTERRUPTIBLE))
            });
            if !is_set_interruptible {
                return false;
            }
            init_fields.iter().any(|f| {
                f.id == fmt_swtor::gom::effect::BOOL_PARAMS
                    && matches!(&f.value, Value::Map(entries) if entries.iter().any(|(_, v)| *v == Value::Bool(false)))
            })
        })
    })
}

fn parse_description_tokens(fields: &Fields) -> Vec<DescriptionToken> {
    use fmt_swtor::gom::fields::Value;
    let Some(field) = fields
        .fields
        .iter()
        .find(|f| f.id == ABL_DESCRIPTION_TOKENS)
    else {
        return Vec::new();
    };
    let Value::List(items) = &field.value else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(sub) = item else {
            continue;
        };
        let mut tok = DescriptionToken {
            kind: 0,
            multiplier: 1.0,
            effect: -1,
            sub_effect: -1,
        };
        for f in sub {
            match (f.id, &f.value) {
                (ABL_DESCRIPTION_TOKEN_TYPE, Value::Enum(v)) => tok.kind = *v as u32,
                (ABL_DESCRIPTION_TOKEN_MULTIPLIER, Value::Float(v)) => tok.multiplier = *v,
                (ABL_DESCRIPTION_TOKEN_EFFECT, Value::Int(v)) => tok.effect = *v as i32,
                (ABL_DESCRIPTION_TOKEN_SUB_EFFECT, Value::Int(v)) => tok.sub_effect = *v as i32,
                _ => {}
            }
        }
        out.push(tok);
    }
    out
}

/// Resolve `<<1>>` and `<<2[%d seconds/%d second/%d seconds]>>` tokens in an
/// ability's `str.abl` description template using its `ablDescriptionTokens`
/// metadata and live combat numbers.
pub fn format_description(
    template: &str,
    tokens: &[DescriptionToken],
    damage: Option<i64>,
    heal: Option<i64>,
    duration_s: Option<f64>,
    cooldown_s: Option<f64>,
) -> String {
    if !template.contains("<<") {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("<<") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find(">>") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = &after[..end];
        rest = &after[end + 2..];

        let (idx_str, plural_spec) = match inner.split_once('[') {
            Some((lhs, rhs)) => (lhs.trim(), rhs.strip_suffix(']')),
            None => (inner.trim(), None),
        };
        let idx = idx_str.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        let val: Option<f64> = idx.and_then(|i| {
            let tok = tokens.get(i);
            let mult = tok.map_or(1.0, |t| f64::from(t.multiplier));
            match tok.map(|t| t.kind) {
                Some(2) => damage.map(|d| (d as f64 * mult).round()),
                Some(3) => heal.map(|h| (h as f64 * mult).round()),
                Some(4) => duration_s.or(cooldown_s).map(|s| s * mult),
                Some(5) => Some((mult * 100.0).round()),
                _ => {
                    if plural_spec.is_some_and(|p| p.to_ascii_lowercase().contains("second")) {
                        duration_s.or(cooldown_s).map(|s| s * mult)
                    } else if i == 0 {
                        damage.or(heal).map(|v| (v as f64 * mult).round())
                    } else {
                        duration_s.or(cooldown_s).map(|s| s * mult)
                    }
                }
            }
        });

        let formatted = match (val, plural_spec) {
            (Some(v), Some(spec)) => {
                let parts: Vec<&str> = spec.split('/').collect();
                let picked = if parts.len() >= 3 {
                    if v.abs() < 0.001 {
                        parts[0]
                    } else if (v - 1.0).abs() < 0.001 {
                        parts[1]
                    } else {
                        parts[2]
                    }
                } else if parts.len() == 2 {
                    if (v - 1.0).abs() < 0.001 {
                        parts[0]
                    } else {
                        parts[1]
                    }
                } else {
                    spec
                };
                let num_str = if (v - v.round()).abs() < 0.05 {
                    format!("{}", v.round() as i64)
                } else {
                    format!("{v:.1}")
                };
                picked.replace("%d", &num_str).replace("%s", &num_str)
            }
            (Some(v), None) => {
                if (v - v.round()).abs() < 0.05 {
                    format!("{}", v.round() as i64)
                } else {
                    format!("{v:.1}")
                }
            }
            (None, Some(spec)) => {
                let parts: Vec<&str> = spec.split('/').collect();
                let picked = parts.last().copied().unwrap_or(spec);
                picked.replace("%d", "?").replace("%s", "?")
            }
            (None, None) => "?".to_string(),
        };
        out.push_str(&formatted);
    }
    out.push_str(rest);
    out
}

/// One ability, as the install gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Ability {
    /// The id the install gives it: its `abl.…` name, hashed.
    pub id: AbilityId,
    /// The install's own name for it (`abl.…`), for lookups and reports.
    pub name: String,
    /// Cooldown, costs, range, cast/channel times and animation, from the verified fields.
    pub numbers: known::Ability,
    /// Its direct-damage actions, in the order its rank holds them.
    pub damage: Vec<Damage>,
    /// The weapon follow-ups its strike carries, record then effects
    /// (`known::follow_up_actions`): each lands after the first hit.
    pub follow_ups: Vec<Damage>,
    /// Its off-hand weapon strikes, record then effects
    /// (`known::off_hand_actions`): a dual-wielder lands each after the
    /// main hand's.
    pub off_hand: Vec<Damage>,
    /// How its strike splits into flurry blows (Strike's three), from the
    /// first of its effects that lands more than one blow.
    pub flurry: Option<crate::effect_program::FlurryDamage>,
    /// Where its on-screen name is: a string table (`str.abl`) and an id
    /// whose variant 0 is the name. See [`english_name`].
    pub name_ref: Option<(String, u64)>,
    /// Its healing actions (action 12 by default), in the order its rank holds them.
    pub heal: Vec<Damage>,
    /// Extra combat metadata (duration, tick interval, GCD, resource gain,
    /// stun, stealth, speed modifier, spell type, and AoE shapes).
    pub meta: known::EffectMeta,
    /// The effect scripts (`epp.…`) it runs, in the order its record lists
    /// them. [`crate::actions`] reads what each one plays.
    pub scripts: Vec<String>,
    /// Where each appearance script comes from: the ability's activation, a
    /// sub-effect and its triggers, or an effect's appearance list. The
    /// client ends each kind of appearance differently (see
    /// `docs/FX-PARITY-AUDIT.md`, unknown 5). A script can appear more than
    /// once, from different places.
    pub appearances: Vec<AppearanceSource>,
    /// What it does to its target's ability to act and move.
    pub controls: Controls,
    /// Description placeholder token descriptors from `ablDescriptionTokens`.
    pub description_tokens: Vec<DescriptionToken>,
    /// True when the ability or one of its effects explicitly disables
    /// interrupting (`effIsInterruptible = false`).
    pub uninterruptible: bool,
    /// Its effect records read whole (`fmt_swtor::gom::effect`): each
    /// one's number (`/<level>/<n>`), name and record, in the order its
    /// record lists them. [`crate::auras`] reads its buffs and debuffs here.
    pub effect_records: Vec<(i64, String, fmt_swtor::gom::effect::EffectRecord)>,
    /// Each effect record's own record id, with the id the sim knows its
    /// aura by: a condition may name one effect record.
    pub effect_record_ids: Vec<(u64, AbilityId)>,
    /// The record ids of the abilities its user has (its class packages up
    /// to its level), for the records' `HasAbility` conditions: skill-tree
    /// and level passives switch effects on. Empty: none known.
    pub known_abilities: std::sync::Arc<std::collections::BTreeSet<u64>>,
    /// The highest level its numbers are read at, for a user level sync
    /// holds down.
    pub level_ceiling: Option<u8>,
    /// The record ids of the abilities read with it (its packages), with
    /// the id the sim knows each by: a `Dispel` or `HasEffect` naming
    /// another ability means that ability's effects.
    pub ability_ids: std::sync::Arc<std::collections::BTreeMap<u64, AbilityId>>,
}

/// What a self buff does while it lasts, from its effects' stat modifiers
/// and damage absorb, as swtor-dx12-emu reads them (`SelfAbilityRules.kt`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Guard {
    /// How long it lasts, in milliseconds.
    pub ms: u32,
    /// Melee and ranged defence added (the smaller of the two, as the
    /// emulator takes it), as a fraction.
    pub defence: f32,
    /// Weapon damage taken is cut by this fraction (kinetic and energy).
    pub weapon_reduction: f32,
    /// Force and tech damage taken is cut by this fraction (elemental and
    /// internal).
    pub force_reduction: f32,
    /// The absorb amount its record holds (not used by the sim yet).
    pub absorb: f32,
}

impl Guard {
    fn from_meta(meta: &known::EffectMeta, ms: u32) -> Option<Guard> {
        let stat = |id: i64| {
            meta.stat_mods
                .iter()
                .filter(|(s, _)| *s == id)
                .map(|(_, v)| *v)
                .fold(0.0f32, f32::max)
        };
        let guard = Guard {
            ms,
            defence: stat(known::STAT_MELEE_DEFENCE).min(stat(known::STAT_RANGED_DEFENCE)),
            weapon_reduction: stat(known::STAT_KINETIC_REDUCTION)
                .max(stat(known::STAT_ENERGY_REDUCTION)),
            force_reduction: stat(known::STAT_ELEMENTAL_REDUCTION)
                .max(stat(known::STAT_INTERNAL_REDUCTION)),
            absorb: meta.absorb.unwrap_or(0.0),
        };
        let any = guard.defence > 0.0
            || guard.weapon_reduction > 0.0
            || guard.force_reduction > 0.0
            || guard.absorb > 0.0;
        any.then_some(guard)
    }
}

/// The crowd control an ability's effects put on their target: a stun
/// (action 6) or a slow (action 16 below 100% speed), each lasting its
/// effect's duration, and a self buff's guard.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Controls {
    /// How long the target cannot act or move, in milliseconds.
    pub stun_ms: Option<u32>,
    /// The target's speed as a percentage of normal, and for how many
    /// milliseconds.
    pub slow: Option<(u32, u32)>,
    /// A self buff's defence and damage reduction, while it lasts.
    pub guard: Option<Guard>,
    /// The caster goes to its target (a leap or a charge).
    pub to_target: bool,
    /// How long a taunt forces its target onto the caster, in milliseconds.
    pub taunt_ms: Option<u32>,
}

/// The scripts an effect's appearance actions name (action 3, string 8), in
/// order, without repeats.
pub fn appearance_scripts(fields: &[fmt_swtor::gom::fields::Field]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for action in known::actions(fields) {
        if action.kind == known::ACTION_APPEARANCE
            && let Some(name) = action.string(known::PARAM_APPEARANCE_SCRIPT)
            && name.starts_with("epp.")
            && !out.iter().any(|n| n == name)
        {
            out.push(name.to_string());
        }
    }
    out
}

/// Where an appearance script (`epp.…`) is named, which decides what ends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppearanceOrigin {
    /// In the ability's own record: played when the ability activates.
    Activation,
    /// In an effect record, outside any sub-effect that lists triggers.
    Effect,
    /// In a sub-effect whose actions run on these triggers (`effTriggers`,
    /// the `effTrigger` numbers: 2 `OnTick`, 7 `OnApply`, 29 `OnRemove`,
    /// 30 `OnRefresh` and the rest).
    SubEffect(Vec<i64>),
    /// In an effect's appearance list (`effSubEffectEppDetails`), under this
    /// key. With `on_apply` set, the client plays it when the effect is
    /// applied and holds it until the effect is removed.
    AppearanceList { key: i64, on_apply: bool },
}

/// One appearance script and where it is named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppearanceSource {
    pub script: String,
    pub origin: AppearanceOrigin,
}

const EFF_TRIGGERS: u64 = 0x4000_0004_e251_d1c3;
const EFF_TRIGGER_NAME: u64 = 0x4000_0004_e251_d1ce;
const EFF_EPP_DETAILS: u64 = 0x4000_0002_f5e6_dc5c;
const EFF_EPP_SPEC: u64 = 0x4000_0002_f5e6_dc5a;
const EFF_EPP_ON_APPLY: u64 = 0x4000_0008_9daa_9ff6;

/// Every appearance script named in `fields`, with where it is named.
/// `top` is the origin of a script outside any sub-effect trigger list or
/// appearance list.
pub fn appearance_sources(
    fields: &[fmt_swtor::gom::fields::Field],
    top: AppearanceOrigin,
) -> Vec<AppearanceSource> {
    let mut out = Vec::new();
    walk_appearances(fields, &top, &mut out);
    out
}

fn walk_appearances(
    fields: &[fmt_swtor::gom::fields::Field],
    origin: &AppearanceOrigin,
    out: &mut Vec<AppearanceSource>,
) {
    use fmt_swtor::gom::fields::Value;
    let mut here = origin.clone();
    for f in fields {
        if f.id == EFF_TRIGGERS
            && let Value::List(list) = &f.value
        {
            let triggers: Vec<i64> = list
                .iter()
                .filter_map(|t| match t {
                    Value::Object(o) => o.iter().find_map(|g| match g.value {
                        Value::Enum(x) | Value::Int(x) if g.id == EFF_TRIGGER_NAME => Some(x),
                        _ => None,
                    }),
                    _ => None,
                })
                .collect();
            if !triggers.is_empty() {
                here = AppearanceOrigin::SubEffect(triggers);
            }
        }
    }
    fn push(out: &mut Vec<AppearanceSource>, script: &str, origin: AppearanceOrigin) {
        let src = AppearanceSource {
            script: script.to_string(),
            origin,
        };
        if !out.contains(&src) {
            out.push(src);
        }
    }
    fn value(v: &Value, origin: &AppearanceOrigin, out: &mut Vec<AppearanceSource>) {
        match v {
            Value::Str(s) if s.starts_with("epp.") => push(out, s, origin.clone()),
            Value::List(l) => l.iter().for_each(|x| value(x, origin, out)),
            Value::Map(m) => m.iter().for_each(|(k, x)| {
                value(k, origin, out);
                value(x, origin, out);
            }),
            Value::Object(o) => walk_appearances(o, origin, out),
            _ => {}
        }
    }
    for f in fields {
        if f.id == EFF_EPP_DETAILS
            && let Value::Map(entries) = &f.value
        {
            for (k, v) in entries {
                let key = match k {
                    Value::Int(x) | Value::Enum(x) => *x,
                    _ => 0,
                };
                if let Value::Object(o) = v {
                    let on_apply = o
                        .iter()
                        .any(|g| g.id == EFF_EPP_ON_APPLY && g.value == Value::Bool(true));
                    for g in o {
                        if g.id == EFF_EPP_SPEC
                            && let Value::Str(s) = &g.value
                            && s.starts_with("epp.")
                        {
                            push(out, s, AppearanceOrigin::AppearanceList { key, on_apply });
                        }
                    }
                }
            }
            continue;
        }
        value(&f.value, &here, out);
    }
}

impl Ability {
    /// An ability from its record's name and decoded fields.
    pub fn from_record(name: &str, fields: &Fields) -> Ability {
        Ability::from_record_with(name, fields, &known::ActionKinds::default())
    }

    /// As [`from_record`](Self::from_record), with custom action-kind lists.
    pub fn from_record_with(name: &str, fields: &Fields, kinds: &known::ActionKinds) -> Ability {
        let effects = known::effects(&fields.fields, kinds);
        Ability {
            id: play::rotation::ability(name),
            name: name.to_string(),
            numbers: known::Ability::from_fields(fields),
            name_ref: fmt_swtor::cnv::string_ref(&fields.fields),
            damage: effects.damage,
            follow_ups: known::follow_up_actions(&fields.fields),
            off_hand: known::off_hand_actions(&fields.fields),
            flurry: None,
            heal: effects.heal,
            meta: known::effect_meta(&fields.fields),
            scripts: {
                let mut scripts = fmt_swtor::gom::epp::ability_scripts(&fields.fields);
                for name in appearance_scripts(&fields.fields) {
                    if !scripts.contains(&name) {
                        scripts.push(name);
                    }
                }
                scripts
            },
            appearances: appearance_sources(&fields.fields, AppearanceOrigin::Activation),
            controls: Controls::default(),
            description_tokens: parse_description_tokens(fields),
            uninterruptible: has_uninterruptible_flag(&fields.fields),
            effect_records: vec![],
            known_abilities: Default::default(),
            level_ceiling: None,
            ability_ids: Default::default(),
            effect_record_ids: vec![],
        }
    }

    /// An ability with what its effect records add. An ability's record
    /// lists its effects by id (`ablEffectIDs`), and on most of the classes'
    /// abilities the damage, the heal, the duration and the target areas
    /// are on those effects rather than on the ability's own record. Each
    /// effect the source can read adds its damage and healing actions, and
    /// fills any part of the metadata the record left empty. An effect that
    /// cannot be read is skipped.
    pub fn with_effects(mut self, source: &dyn PrototypeSource) -> Ability {
        let kinds = known::ActionKinds::default();
        for id in self.numbers.effect_ids.clone() {
            let Ok((name, fields)) = source.fields_and_name_by_id(id) else {
                continue;
            };
            self.uninterruptible |= has_uninterruptible_flag(&fields.fields);
            if let Some(n) = fmt_swtor::gom::effect::number_of(&name) {
                let record = fmt_swtor::gom::effect::record(&fields.fields);
                self.effect_records.push((n, name.clone(), record));
                self.effect_record_ids
                    .push((id, play::rotation::ability(&name)));
            }
            let effects = known::effects(&fields.fields, &kinds);
            self.damage.extend(effects.damage);
            self.follow_ups
                .extend(known::follow_up_actions(&fields.fields));
            self.off_hand
                .extend(known::off_hand_actions(&fields.fields));
            if self.flurry.is_none() {
                self.flurry = crate::effect_program::flurry_damage(&fields.fields);
            }
            self.heal.extend(effects.heal);
            let meta = known::effect_meta(&fields.fields);
            self.controls.to_target |= meta.to_target;
            for name in appearance_scripts(&fields.fields) {
                if !self.scripts.contains(&name) {
                    self.scripts.push(name);
                }
            }
            for src in appearance_sources(&fields.fields, AppearanceOrigin::Effect) {
                if !self.appearances.contains(&src) {
                    self.appearances.push(src);
                }
            }
            // A stun or a slow lasts as long as the effect that carries it.
            if let Some(ms) = meta.duration_ms.filter(|ms| *ms > 0) {
                let ms = ms.min(i64::from(u32::MAX)) as u32;
                if meta.has_stun && self.controls.stun_ms.is_none() {
                    self.controls.stun_ms = Some(ms);
                }
                if meta.taunts && self.controls.taunt_ms.is_none() {
                    self.controls.taunt_ms = Some(ms);
                }
                if let Some(percent) = meta.movement_speed_percent
                    && percent > 0.0
                    && percent < 100.0
                    && self.controls.slow.is_none()
                {
                    self.controls.slow = Some((percent.round() as u32, ms));
                }
                if self.controls.guard.is_none() {
                    self.controls.guard = Guard::from_meta(&meta, ms);
                }
            }
            let own = &mut self.meta;
            own.duration_ms = own.duration_ms.or(meta.duration_ms);
            own.tick_interval_ms = own.tick_interval_ms.or(meta.tick_interval_ms);
            own.gcd_ms = own.gcd_ms.or(meta.gcd_ms);
            own.slot_type = own.slot_type.or(meta.slot_type);
            own.max_charges = own.max_charges.or(meta.max_charges);
            own.action_point_gain += meta.action_point_gain;
            own.has_stun |= meta.has_stun;
            own.interrupts |= meta.interrupts;
            own.pulls |= meta.pulls;
            own.regen_share = own.regen_share.or(meta.regen_share);
            own.restore = own.restore.or(meta.restore);
            own.to_target |= meta.to_target;
            own.has_stealth |= meta.has_stealth;
            own.movement_speed_percent = own.movement_speed_percent.or(meta.movement_speed_percent);
            if own.spell_type == known::SpellType::None {
                own.spell_type = meta.spell_type;
            }
            own.areas.extend(meta.areas);
            own.damage_type = own.damage_type.or(meta.damage_type);
            own.threat_percent = own.threat_percent.or(meta.threat_percent);
            own.threat_change = own.threat_change.or(meta.threat_change);
        }
        self
    }

    pub fn cooldown_ms(&self) -> Option<u32> {
        self.numbers
            .cooldown_seconds
            .map(|s| (s.max(0.0) * 1000.0).round() as u32)
    }

    /// Cast, channel, and global-cooldown shape derived directly from the
    /// record's `ablCastingTime`, `ablChannelingTime`, `ablGlobalCooldownTime`,
    /// `effGCD`, and `effTickInterval` fields.
    pub fn derived_shape(&self) -> crate::combat::Shape {
        use swtor_prep::combat::Activation;
        let activation = if let Some(secs) = self.numbers.channeling_seconds
            && secs > 0.0
        {
            let duration_ms = (secs * 1000.0).round() as u64;
            let (interval, at_once) = match self.channel_ticking() {
                Some((interval, at_once)) => (interval, at_once),
                None => (
                    self.meta
                        .tick_interval_ms
                        .filter(|&t| t > 0)
                        .map_or(1_000, |t| t as u64),
                    true,
                ),
            };
            Some(Activation::channel(duration_ms, interval, at_once))
        } else if let Some(secs) = self.numbers.casting_seconds
            && secs > 0.0
        {
            Some(Activation::Cast {
                ms: (secs * 1000.0).round() as u64,
            })
        } else {
            None
        };
        let on_gcd = match self.numbers.global_cooldown_seconds {
            Some(0.0) => false,
            Some(g) if g > 0.0 => true,
            _ => self.meta.gcd_ms.is_none_or(|ms| ms > 0),
        };
        crate::combat::Shape {
            on_gcd,
            activation,
            interruptible: activation.is_some() && !self.uninterruptible,
        }
    }

    /// How a channel's ticks fall, from the first of its effect records
    /// that ticks (`effTickInterval`) with sub-effects that fire on a tick:
    /// that record's interval, and whether those sub-effects also fire when
    /// the effect is applied, which is a tick at the channel's start.
    /// Telekinetic Throw's fire on apply and on each tick, so its 3 second
    /// channel hits 4 times; Forcequake's fire on ticks only, so it hits 3
    /// times. The abilities' tooltips multiply one tick's damage by the
    /// same counts. `None` when no effect record says.
    pub fn channel_ticking(&self) -> Option<(u64, bool)> {
        use fmt_swtor::gom::effect::{TRIGGER_ON_APPLY, TRIGGER_ON_TICK};
        self.effect_records.iter().find_map(|(_, _, r)| {
            let interval = r.tick_ms.filter(|&t| t > 0)?;
            let ticking: Vec<_> = r
                .subs
                .iter()
                .filter(|s| s.triggers.contains(&TRIGGER_ON_TICK))
                .collect();
            if ticking.is_empty() {
                return None;
            }
            let at_once = ticking
                .iter()
                .any(|s| s.triggers.contains(&TRIGGER_ON_APPLY));
            Some((interval as u64, at_once))
        })
    }

    /// True when this ability is an instant out-of-combat movement toggle such
    /// as Sprint (no cast or channel time and a speed multiplier above 100%).
    pub fn is_movement_toggle(&self) -> bool {
        self.numbers.casting_seconds.unwrap_or(0.0) <= 0.0
            && self.numbers.channeling_seconds.unwrap_or(0.0) <= 0.0
            && self.meta.movement_speed_percent.is_some_and(|p| p > 100.0)
    }

    /// What it spends, as the record names it: Force, or the class resource
    /// the game stores as action points (Focus for a Knight, Rage for a
    /// Warrior, and so on). `None` when it is free.
    pub fn cost(&self) -> Option<(&'static str, f32)> {
        match (
            self.numbers.force_cost,
            self.numbers.energy_cost,
            self.numbers.action_point_cost,
        ) {
            (Some(force), _, _) if force > 0.0 => Some(("Force", force)),
            (_, Some(energy), _) if energy > 0.0 => Some(("energy", energy)),
            (_, _, Some(points)) if points > 0.0 => Some(("action points", points)),
            _ => None,
        }
    }
}

/// Every ability read, in the order it was asked for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    pub abilities: Vec<Ability>,
}

impl Catalog {
    /// Reads each ability named, from whatever record source is given (the
    /// install or a test's own records). Names that could not be read are
    /// returned with what went wrong rather than skipped silently.
    pub fn read(
        source: &dyn PrototypeSource,
        names: &[String],
    ) -> (Catalog, Vec<(String, String)>) {
        let mut abilities = Vec::with_capacity(names.len());
        let mut unread = Vec::new();
        for name in names {
            match source.fields_by_name(name) {
                Ok(fields) => {
                    abilities.push(Ability::from_record(name, &fields).with_effects(source))
                }
                Err(error) => unread.push((name.clone(), error)),
            }
        }
        (Catalog { abilities }, unread)
    }

    /// The ability an id names, when it was read.
    pub fn get(&self, id: AbilityId) -> Option<&Ability> {
        self.abilities.iter().find(|a| a.id == id)
    }

    /// The ability the install names `name` (`abl.…`).
    pub fn by_name(&self, name: &str) -> Option<&Ability> {
        self.abilities
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
    }
}

/// The abilities the install gives one animation. A motion is bound once per
/// animation, and every ability that plays it follows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnimationGroup {
    /// The install's own name for the animation its ability records carry.
    pub animation: String,
    /// The id the install gives each ability, and its `abl.…` name, by name.
    pub abilities: Vec<(AbilityId, String)>,
}

/// The install's animations, each with the abilities that play it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Animations {
    /// By animation name, in name order.
    pub groups: Vec<AnimationGroup>,
    /// Abilities whose record names no animation.
    pub unanimated: Vec<String>,
}

impl Animations {
    /// Groups records already read (`(name, fields)`, from
    /// [`PrototypeCatalog::fields_starting_with`] in a run or made up in a
    /// test). Only the `animation` field is used, so a whole install's
    /// abilities can be grouped without decoding their effects.
    pub fn from_records(records: &[(String, Fields)]) -> Animations {
        let mut grouped: BTreeMap<String, Vec<(AbilityId, String)>> = BTreeMap::new();
        let mut unanimated = Vec::new();
        for (name, fields) in records {
            match known::Ability::from_fields(fields).animation {
                Some(animation) if !animation.is_empty() => grouped
                    .entry(animation)
                    .or_default()
                    .push((play::rotation::ability(name), name.clone())),
                _ => unanimated.push(name.clone()),
            }
        }
        let groups = grouped
            .into_iter()
            .map(|(animation, mut abilities)| {
                abilities.sort_by(|a, b| a.1.cmp(&b.1));
                abilities.dedup();
                AnimationGroup {
                    animation,
                    abilities,
                }
            })
            .collect();
        unanimated.sort();
        unanimated.dedup();
        Animations { groups, unanimated }
    }

    /// The group one animation names.
    pub fn get(&self, animation: &str) -> Option<&AnimationGroup> {
        self.groups.iter().find(|g| g.animation == animation)
    }

    /// Fills every motion bound to an animation with the abilities that play
    /// it, so one binding covers the whole group. Returns how many motions
    /// were filled.
    pub fn fill(&self, motions: &mut play::motion::Motions) -> usize {
        self.groups
            .iter()
            .map(|group| {
                let ids: Vec<AbilityId> = group.abilities.iter().map(|(id, _)| *id).collect();
                motions.assign(&group.animation, &ids)
            })
            .filter(|filled| *filled > 0)
            .count()
    }
}

/// One ability from the install: its full `abl.…` name, a short name that
/// names only one ability, or its 16-hex-digit object id.
///
/// The catalog must have been built with
/// [`PrototypeCatalog::with_abilities`]: ability names are indexed only for
/// the reader that asks for them, so a run that never reads an ability never
/// pays for the ~131,000 of them.
pub fn find(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    spec: &str,
) -> Result<Ability, String> {
    if spec.len() == 16
        && let Ok(id) = u64::from_str_radix(spec, 16)
    {
        let source = swtor_world::catalog::InstallSource { catalog, install };
        let (name, fields) = catalog.fields_and_name_by_id(install, id)?;
        return Ok(Ability::from_record(&name, &fields).with_effects(&source));
    }
    let source = swtor_world::catalog::InstallSource { catalog, install };
    if spec.contains('.') {
        let fields = catalog.fields_by_name(install, spec)?;
        return Ok(Ability::from_record(spec, &fields).with_effects(&source));
    }
    let found: Vec<String> = catalog
        .names_ending_with(spec)
        .into_iter()
        .filter(|name| name.starts_with("abl."))
        .collect();
    match found.as_slice() {
        [] => Err(format!("no ability named {spec}")),
        [one] => {
            let fields = catalog.fields_by_name(install, one)?;
            Ok(Ability::from_record(one, &fields).with_effects(&source))
        }
        many => Err(format!(
            "{spec} names {} abilities: {}",
            many.len(),
            many.join(", ")
        )),
    }
}

/// The English names of abilities from the install's string tables, by
/// their [`Ability::name_ref`]. Each table is read once. A name is the id's
/// variant 0 (variant 1 is the description, 257 a refusal message).
pub fn english_names(
    install: &tor_vfs::Install,
    refs: &[(play::AbilityId, (String, u64))],
) -> std::collections::HashMap<play::AbilityId, String> {
    localized_names(install, "en-us", refs)
}

/// Localized names of abilities from the install's string tables in `lang`
/// (for example `"en-us"`, `"fr-fr"`, `"de-de"`), by their [`Ability::name_ref`].
pub fn localized_names(
    install: &tor_vfs::Install,
    lang: &str,
    refs: &[(play::AbilityId, (String, u64))],
) -> std::collections::HashMap<play::AbilityId, String> {
    localized_variant(install, lang, refs, 0, true)
}

/// The English tooltip descriptions of abilities from the install's string
/// tables, by their [`Ability::name_ref`]. A description is variant 1 of the
/// ability's string id in `str.abl`.
pub fn english_descriptions(
    install: &tor_vfs::Install,
    refs: &[(play::AbilityId, (String, u64))],
) -> std::collections::HashMap<play::AbilityId, String> {
    localized_descriptions(install, "en-us", refs)
}

/// Localized tooltip descriptions of abilities from the install's string
/// tables in `lang` (for example `"en-us"`, `"fr-fr"`, `"de-de"`), by their
/// [`Ability::name_ref`]. A description is variant 1 of the ability's string
/// id in `str.abl`.
pub fn localized_descriptions(
    install: &tor_vfs::Install,
    lang: &str,
    refs: &[(play::AbilityId, (String, u64))],
) -> std::collections::HashMap<play::AbilityId, String> {
    localized_variant(install, lang, refs, 1, false)
}

fn localized_variant(
    install: &tor_vfs::Install,
    lang: &str,
    refs: &[(play::AbilityId, (String, u64))],
    variant: u64,
    fallback_first: bool,
) -> std::collections::HashMap<play::AbilityId, String> {
    use fmt_swtor::stb;
    let mut out = std::collections::HashMap::new();
    let mut tables: Vec<&str> = refs.iter().map(|(_, (t, _))| t.as_str()).collect();
    tables.sort();
    tables.dedup();
    for table in tables {
        let kept;
        // `str.abl` is the file `/resources/<lang>/str/abl.stb`.
        let short = table.strip_prefix("str.").unwrap_or(table);
        let path = stb::path(lang, short);
        // Names of items and of abilities are asked for a few at a time while
        // the game runs, such as for each item in a loot window and for each
        // kind of enemy. The items have a table with 227,000 lines, and the
        // abilities have one with the names and descriptions of all abilities.
        // So these two are not unpacked each time.
        let bytes: Option<std::borrow::Cow<'_, [u8]>> = if matches!(short, "itm" | "abl") {
            kept = install.read_kept(&path);
            kept.as_deref().map(Into::into)
        } else {
            install.read(&path).and_then(Result::ok)
        };
        let Some(bytes) = bytes else {
            continue;
        };
        // An id's variants share its high half.
        let mut wanted: Vec<u64> = refs
            .iter()
            .filter(|(_, (t, _))| t == table)
            .map(|(_, (_, string))| string >> 32)
            .collect();
        wanted.sort_unstable();
        let is_wanted = |id: u64| wanted.binary_search(&(id >> 32)).is_ok();
        let Ok(entries) = stb::read_where(&bytes, is_wanted) else {
            continue;
        };
        for (id, (t, string)) in refs.iter().filter(|(_, (t, _))| t == table) {
            let _ = t;
            let base_id = string & !0xffff_ffff;
            let want_id = base_id | variant;
            let found = stb::lookup(&entries, base_id);
            let picked = found
                .iter()
                .find(|e| e.id == want_id)
                .or_else(|| fallback_first.then(|| found.first()).flatten())
                .map(|e| e.text.to_string())
                .filter(|n| !n.is_empty());
            if let Some(text) = picked {
                out.insert(*id, text);
            }
        }
    }
    out
}

#[cfg(test)]
mod appearance_source_tests {
    use super::*;
    use fmt_swtor::gom::fields::{Field, Value};

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    #[test]
    fn sources_keep_triggers_and_the_on_apply_flag() {
        let trigger = |n| Value::Object(vec![f(EFF_TRIGGER_NAME, Value::Enum(n))]);
        let sub_effect = Value::Object(vec![
            f(
                0x4000_0004_e251_d1bb,
                Value::List(vec![Value::Str("epp.x.tick".into())]),
            ),
            f(EFF_TRIGGERS, Value::List(vec![trigger(2), trigger(30)])),
        ]);
        let record = vec![
            f(0x4000_0004_e251_d1b2, Value::List(vec![sub_effect])),
            f(
                EFF_EPP_DETAILS,
                Value::Map(vec![(
                    Value::Int(1),
                    Value::Object(vec![
                        f(EFF_EPP_SPEC, Value::Str("epp.x.loop".into())),
                        f(EFF_EPP_ON_APPLY, Value::Bool(true)),
                    ]),
                )]),
            ),
            f(1, Value::Str("epp.x.other".into())),
        ];
        let got = appearance_sources(&record, AppearanceOrigin::Effect);
        assert_eq!(
            got,
            vec![
                AppearanceSource {
                    script: "epp.x.tick".into(),
                    origin: AppearanceOrigin::SubEffect(vec![2, 30]),
                },
                AppearanceSource {
                    script: "epp.x.loop".into(),
                    origin: AppearanceOrigin::AppearanceList {
                        key: 1,
                        on_apply: true
                    },
                },
                AppearanceSource {
                    script: "epp.x.other".into(),
                    origin: AppearanceOrigin::Effect,
                },
            ]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::{Field, Value};
    use std::collections::HashMap;

    const COOLDOWN: u64 = 0x4000_0000_3d2e_41ff;
    const FORCE_COST: u64 = 0x4000_0000_3d2e_421c;
    const ACTION_COST: u64 = 0x4000_0000_3d2e_421e;
    const RANGE: u64 = 0x4000_0000_3d2e_4220;
    const ANIMATION: u64 = 0x4000_0000_3d2e_41fd;

    fn record(fields: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: fields
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        }
    }

    fn fixture() -> HashMap<String, Fields> {
        HashMap::from([
            (
                "abl.knight.force_sweep".to_string(),
                record(vec![
                    (COOLDOWN, Value::Float(15.0)),
                    (ACTION_COST, Value::Float(3.0)),
                    (RANGE, Value::Float(0.5)),
                    (ANIMATION, Value::Str("sweep_2h".into())),
                ]),
            ),
            (
                "abl.consular.project".to_string(),
                record(vec![
                    (FORCE_COST, Value::Float(20.0)),
                    (RANGE, Value::Float(3.0)),
                    (ANIMATION, Value::Str("cast".into())),
                ]),
            ),
        ])
    }

    struct FixtureSource(HashMap<String, Fields>);

    impl PrototypeSource for FixtureSource {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.0
                .get(name)
                .cloned()
                .ok_or_else(|| format!("no fixture {name}"))
        }

        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            Err(format!("no fixture id {id:#x}"))
        }
    }

    #[test]
    fn reads_an_abilitys_numbers() {
        let source = FixtureSource(fixture());
        let names = vec![
            "abl.knight.force_sweep".to_string(),
            "abl.consular.project".to_string(),
        ];
        let (catalog, unread) = Catalog::read(&source, &names);
        assert!(unread.is_empty());
        assert_eq!(catalog.abilities.len(), 2);

        let sweep = catalog.by_name("abl.knight.force_sweep").unwrap();
        assert_eq!(sweep.id, play::rotation::ability("abl.knight.force_sweep"));
        assert_eq!(sweep.cooldown_ms(), Some(15_000));
        assert_eq!(sweep.cost(), Some(("action points", 3.0)));
        assert_eq!(sweep.numbers.max_range_metres, Some(5.0));
        assert_eq!(sweep.numbers.animation.as_deref(), Some("sweep_2h"));
        assert!(sweep.damage.is_empty());

        let project = catalog
            .get(play::rotation::ability("abl.consular.project"))
            .unwrap();
        assert_eq!(project.cost(), Some(("Force", 20.0)));
        assert_eq!(project.cooldown_ms(), None);
    }

    #[test]
    fn an_unreadable_name_is_reported() {
        let source = FixtureSource(fixture());
        let (catalog, unread) = Catalog::read(&source, &["abl.missing".to_string()]);
        assert!(catalog.abilities.is_empty());
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0].0, "abl.missing");
        assert!(unread[0].1.contains("no fixture"));
    }

    #[test]
    fn abilities_group_by_their_animation() {
        let records = vec![
            (
                "abl.knight.sweep".to_string(),
                record(vec![(ANIMATION, Value::Str("sweep_2h".into()))]),
            ),
            (
                "abl.warrior.sweep".to_string(),
                record(vec![(ANIMATION, Value::Str("sweep_2h".into()))]),
            ),
            (
                "abl.knight.strike".to_string(),
                record(vec![(ANIMATION, Value::Str("chop_2h".into()))]),
            ),
            ("abl.knight.passive".to_string(), record(vec![])),
        ];
        let animations = Animations::from_records(&records);
        assert_eq!(animations.groups.len(), 2);
        assert_eq!(animations.groups[0].animation, "chop_2h");
        let sweep = animations.get("sweep_2h").unwrap();
        assert_eq!(sweep.abilities.len(), 2);
        assert_eq!(sweep.abilities[0].1, "abl.knight.sweep");
        assert_eq!(sweep.abilities[1].1, "abl.warrior.sweep");
        assert_eq!(
            sweep.abilities[1].0,
            play::rotation::ability("abl.warrior.sweep")
        );
        assert_eq!(animations.unanimated, vec!["abl.knight.passive"]);
    }

    #[test]
    fn one_binding_covers_an_animations_abilities() {
        let records = vec![
            (
                "abl.knight.sweep".to_string(),
                record(vec![(ANIMATION, Value::Str("sweep_2h".into()))]),
            ),
            (
                "abl.warrior.sweep".to_string(),
                record(vec![(ANIMATION, Value::Str("sweep_2h".into()))]),
            ),
            (
                "abl.knight.strike".to_string(),
                record(vec![(ANIMATION, Value::Str("chop_2h".into()))]),
            ),
        ];
        let animations = Animations::from_records(&records);
        let mut motions = play::motion::Motions::parse(
            "motion.melee.sweep | A wide horizontal arc | - | sweep_2h\n\
             motion.melee.chop | One heavy cut | - | -\n",
        )
        .unwrap();
        assert_eq!(animations.fill(&mut motions), 1);
        assert_eq!(
            motions.get("motion.melee.sweep").unwrap().abilities.len(),
            2
        );
        assert_eq!(
            motions
                .of_ability(play::rotation::ability("abl.warrior.sweep"))
                .unwrap()
                .id,
            "motion.melee.sweep"
        );
        assert!(
            motions
                .get("motion.melee.chop")
                .unwrap()
                .abilities
                .is_empty()
        );
        // Filling again adds no id twice; the chop motion stays unbound.
        assert_eq!(animations.fill(&mut motions), 1);
        assert_eq!(
            motions.get("motion.melee.sweep").unwrap().abilities.len(),
            2
        );
    }

    #[test]
    fn a_free_ability_costs_nothing() {
        let a = Ability::from_record("abl.knight.strike", &record(vec![]));
        assert_eq!(a.cost(), None);
        assert_eq!(a.cooldown_ms(), None);
        assert_eq!(a.damage.len(), 0);
        assert_eq!(a.heal.len(), 0);
    }

    #[test]
    fn a_healing_action_is_read_once_a_type_names_it() {
        let effects = |kind: i64| {
            let params = Value::Map(vec![
                (Value::Int(known::PARAM_COEFFICIENT), Value::Float(1.8)),
                (
                    Value::Int(known::PARAM_STANDARD_HEALTH_MIN),
                    Value::Float(0.12),
                ),
                (
                    Value::Int(known::PARAM_STANDARD_HEALTH_MAX),
                    Value::Float(0.14),
                ),
            ]);
            let action = Value::Object(vec![
                Field {
                    id: known::ACTION_TYPE,
                    kind: 0,
                    value: Value::Enum(kind),
                },
                Field {
                    id: known::FLOAT_PARAMS,
                    kind: 0,
                    value: params,
                },
            ]);
            let effect = Value::Object(vec![Field {
                id: known::ACTIONS,
                kind: 0,
                value: Value::List(vec![action]),
            }]);
            record(vec![(known::EFFECTS, Value::List(vec![effect]))])
        };
        let as_damage = Ability::from_record("abl.knight.hit", &effects(known::ACTION_DAMAGE));
        assert_eq!(as_damage.damage.len(), 1);
        assert!(as_damage.heal.is_empty());
        // A type nothing names yet is claimed by neither.
        let unnamed = Ability::from_record("abl.knight.odd", &effects(140));
        assert!(unnamed.damage.is_empty() && unnamed.heal.is_empty());
        // Named as the healing type, the same action reads as a heal.
        let kinds = known::ActionKinds {
            heal: &[140],
            ..known::ActionKinds::default()
        };
        let as_heal = Ability::from_record_with("abl.knight.heal", &effects(140), &kinds);
        assert_eq!(as_heal.heal.len(), 1);
        assert_eq!(as_heal.heal[0].coefficient, 1.8);
        assert!(as_heal.damage.is_empty());
    }

    /// A `.node` file: the prototype header `prototype::read` expects, then a
    /// field stream. Built here, so the test needs no game data.
    fn node_file(id: u64, name: &str, stream: &[u8]) -> Vec<u8> {
        let mut out = b"PROT\x02\x00\x05\x00".to_vec();
        out.extend_from_slice(&id.to_le_bytes());
        let name = format!("{name}\0");
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&[0u8; fmt_swtor::gom::prototype::FIELDS_AFTER_NAME]);
        out.extend_from_slice(stream);
        out
    }

    /// A stored number: the lead byte saying how many bytes follow, then the
    /// magnitude big-endian (`gom::fields`' own encoding).
    fn stored(value: u64) -> Vec<u8> {
        let bytes = value.to_be_bytes();
        let first = bytes.iter().position(|b| *b != 0).unwrap_or(7);
        let body = &bytes[first..];
        let mut out = vec![0xc8 + (body.len() as u8 - 1)];
        out.extend_from_slice(body);
        out
    }

    /// Class 64, then each `(id, type, value bytes)` field in id order, with
    /// the ids stored as the gaps between them.
    fn stream(fields: &[(u64, u8, Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0x40, fields.len() as u8];
        let mut last = 0u64;
        for (id, kind, value) in fields {
            out.extend(stored(id - last));
            out.push(*kind);
            out.extend(value.iter().copied());
            last = *id;
        }
        out
    }

    #[test]
    fn an_object_id_reads_the_record_it_names_whatever_its_kind() {
        // The GCD id, on a record that is not an ability: the shape
        // `tor ability <effect id> --fields` is pointed at.
        let gcd = 0x4000_0006_f87f_166a;
        let record = node_file(
            gcd,
            "eff.test.gcd",
            &stream(&[
                (COOLDOWN, 4, 12.0f32.to_le_bytes().to_vec()),
                (gcd, 2, stored(1500)),
            ]),
        );
        // Where `fields_and_name_by_id` looks when the id is not a bucket's.
        let path = format!("/resources/systemgenerated/prototypes/{gcd}.node");
        let dir = std::env::temp_dir().join(format!("openhero-by-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        std::fs::write(
            dir.join("Assets/main_test_1.tor"),
            tor_vfs::myp::build(&[(tor_vfs::hash::file_hash(&path), &record, false)]),
        )
        .unwrap();
        let install = tor_vfs::Install::open(&dir).unwrap();
        install.set_override_dir(None);
        let catalog = PrototypeCatalog::with_abilities(&install);

        // A 16-hex spec is an id, and any record the install names answers to
        // one: this is the path the reader takes for an effect id.
        let found = find(&install, &catalog, &format!("{gcd:016x}")).unwrap();
        assert_eq!(found.name, "eff.test.gcd");
        // Its fields were decoded, not just its name: the id we know reaches
        // the ability numbers, and the one we do not is there for `--fields`.
        assert_eq!(found.numbers.cooldown_seconds, Some(12.0));
        let (_, fields) = catalog.fields_and_name_by_id(&install, gcd).unwrap();
        assert!(
            fields
                .fields
                .iter()
                .any(|f| f.id == gcd && f.value == Value::Int(1500)),
            "{fields:?}"
        );
        // `--fields` then reads the record by the name the id gave it, which
        // the catalog's walk of the install indexed.
        let by_name = catalog.fields_by_name(&install, "eff.test.gcd").unwrap();
        assert!(
            by_name
                .fields
                .iter()
                .any(|f| f.id == gcd && f.value == Value::Int(1500)),
            "{by_name:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_come_from_the_table_of_each_reference() {
        let table = |texts: &[(u64, &str)]| {
            let mut table = vec![1, 0, 0];
            table.extend((texts.len() as u32).to_le_bytes());
            let mut offset = table.len() + texts.len() * 26;
            for (id, text) in texts {
                let len = (text.len() as u32).to_le_bytes();
                table.extend(id.to_le_bytes());
                table.extend([65, 1]);
                table.extend(1.0f32.to_le_bytes());
                table.extend(len);
                table.extend((offset as u32).to_le_bytes());
                table.extend(len);
                offset += text.len();
            }
            table.extend(texts.iter().flat_map(|(_, text)| text.bytes()));
            table
        };
        let items = table(&[
            (1 << 32, "Medpac"),
            (1 << 32 | 1, "Heals you."),
            (2 << 32 | 1, "Glows."),
            (3 << 32, ""),
            (4 << 32, "Training Saber"),
        ]);
        let abilities = table(&[(1 << 32, "Force Push"), (1 << 32 | 1, "Pushes.")]);
        let path = |table: &str| tor_vfs::hash::file_hash(&fmt_swtor::stb::path("en-us", table));
        let dir = std::env::temp_dir().join(format!("openhero-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let archive =
            tor_vfs::myp::build(&[(path("itm"), &items, true), (path("abl"), &abilities, true)]);
        std::fs::write(dir.join("Assets/main_test_1.tor"), archive).unwrap();
        let install = tor_vfs::Install::open(&dir).unwrap();
        install.set_override_dir(None);

        let of = |id: u64, table: &str, string: u64| {
            (play::AbilityId(id), (table.to_string(), string << 32))
        };
        let refs = [
            of(10, "str.itm", 4),
            of(11, "str.abl", 1),
            of(12, "str.itm", 1),
            of(13, "str.itm", 2),
            of(14, "str.itm", 3),
            of(15, "str.itm", 5),
            of(16, "str.missing", 1),
        ];
        let sorted = |found: std::collections::HashMap<play::AbilityId, String>| {
            let mut found: Vec<_> = found.into_iter().map(|(id, text)| (id.0, text)).collect();
            found.sort();
            found
        };
        let text = |id: u64, text: &str| (id, text.to_string());
        // The second time, both come from the tables that were kept.
        for _ in 0..2 {
            assert_eq!(
                sorted(english_names(&install, &refs)),
                [
                    text(10, "Training Saber"),
                    text(11, "Force Push"),
                    text(12, "Medpac"),
                    text(13, "Glows."),
                ]
            );
            assert_eq!(
                sorted(english_descriptions(&install, &refs)),
                [
                    text(11, "Pushes."),
                    text(12, "Heals you."),
                    text(13, "Glows."),
                ]
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn derived_shape_respects_eff_is_interruptible_flag() {
        use fmt_swtor::gom::fields::{Field, Value};
        const ABL_CASTING_TIME: u64 = 0x4000_0000_3d2e_4219;

        let cast_fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: ABL_CASTING_TIME,
                kind: 0,
                value: Value::Float(2.0),
            }],
        };
        let interruptible = Ability::from_record("abl.test.cast/1/0", &cast_fields);
        assert!(!interruptible.uninterruptible);
        assert!(interruptible.derived_shape().interruptible);

        let uninterruptible_fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![
                Field {
                    id: ABL_CASTING_TIME,
                    kind: 0,
                    value: Value::Float(2.0),
                },
                Field {
                    id: EFF_IS_INTERRUPTIBLE,
                    kind: 0,
                    value: Value::Bool(false),
                },
            ],
        };
        let uninterruptible =
            Ability::from_record("abl.test.boss_cast/1/0", &uninterruptible_fields);
        assert!(uninterruptible.uninterruptible);
        assert!(!uninterruptible.derived_shape().interruptible);

        let instant_fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: EFF_IS_INTERRUPTIBLE,
                kind: 0,
                value: Value::Bool(true),
            }],
        };
        let instant = Ability::from_record("abl.test.instant/1/0", &instant_fields);
        assert!(!instant.derived_shape().interruptible);
    }

    #[test]
    fn ability_unlock_levels_resolve_from_apc_and_fallback_table() {
        use crate::loadout::ENTRY_LEVEL;
        use fmt_swtor::gom::fields::{Field, Value};
        use fmt_swtor::gom::known::ABL_PACKAGE_ABILITIES_LIST;
        use std::collections::HashMap;

        struct MockSource(HashMap<u64, (String, Fields)>);
        impl PrototypeSource for MockSource {
            fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
                self.0
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| format!("missing {id}"))
            }
            fn fields_by_name(&self, _name: &str) -> Result<Fields, String> {
                Err("unused".into())
            }
        }

        let empty_fields = || Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![],
        };
        let mut source = MockSource(HashMap::new());
        source
            .0
            .insert(101, ("abl.jedi_knight.slash".into(), empty_fields()));
        source
            .0
            .insert(102, ("abl.jedi_knight.blade_storm".into(), empty_fields()));
        source
            .0
            .insert(103, ("abl.jedi_knight.dispatch".into(), empty_fields()));
        source
            .0
            .insert(104, ("abl.legacy.unity".into(), empty_fields()));

        let pkg = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: ABL_PACKAGE_ABILITIES_LIST,
                kind: 0,
                value: Value::Map(vec![
                    // Explicit apc.* level (15) overrides fallback table (10).
                    (
                        Value::Ref(102),
                        Value::Object(vec![Field {
                            id: ENTRY_LEVEL,
                            kind: 0,
                            value: Value::Int(15),
                        }]),
                    ),
                    // Missing ENTRY_LEVEL falls back to data/combat/ability_levels.txt.
                    (Value::Ref(101), Value::Object(vec![])),
                    (Value::Ref(103), Value::Object(vec![])),
                    (Value::Ref(104), Value::Object(vec![])),
                ]),
            }],
        };

        let table =
            AbilityLevelTable::parse(include_str!("../../../data/combat/ability_levels.txt"));
        let resolved = resolve_package_unlock_levels(&source, &[pkg], &table);
        assert_eq!(resolved.len(), 4);
        assert!(resolved.contains(&(101, "abl.jedi_knight.slash".into(), 1)));
        assert!(resolved.contains(&(102, "abl.jedi_knight.blade_storm".into(), 15)));
        assert!(resolved.contains(&(103, "abl.jedi_knight.dispatch".into(), 42)));
        assert!(resolved.contains(&(104, "abl.legacy.unity".into(), 80)));
    }
}

/// Fallback unlock levels (`1..=80`) read from `data/combat/ability_levels.txt`
/// for abilities whose `apc.*` package entry omits `ablAbilityDataRequiredLevel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbilityLevelTable {
    pub default_level: u8,
    pub exact: BTreeMap<String, u8>,
    pub prefixes: Vec<(String, u8)>,
}

impl Default for AbilityLevelTable {
    fn default() -> Self {
        Self {
            default_level: 1,
            exact: BTreeMap::new(),
            prefixes: Vec::new(),
        }
    }
}

impl AbilityLevelTable {
    /// Parses `data/combat/ability_levels.txt`.
    pub fn parse(text: &str) -> Self {
        let mut table = Self::default();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(kind) = parts.next() else {
                continue;
            };
            match kind {
                "default_level" => {
                    if let Some(lvl) = parts.next().and_then(|s| s.parse::<u8>().ok()) {
                        table.default_level = lvl.clamp(1, 80);
                    }
                }
                "ability" => {
                    if let (Some(name), Some(lvl)) = (
                        parts.next(),
                        parts.next().and_then(|s| s.parse::<u8>().ok()),
                    ) {
                        table.exact.insert(name.to_string(), lvl.clamp(1, 80));
                    }
                }
                "prefix" => {
                    if let (Some(prefix), Some(lvl)) = (
                        parts.next(),
                        parts.next().and_then(|s| s.parse::<u8>().ok()),
                    ) {
                        table.prefixes.push((prefix.to_string(), lvl.clamp(1, 80)));
                    }
                }
                _ => {}
            }
        }
        table
            .prefixes
            .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        table
    }

    /// Loads `data/combat/ability_levels.txt` from disk, falling back to
    /// [`Self::default`] if the file is absent.
    pub fn load_default() -> Self {
        std::fs::read_to_string("data/combat/ability_levels.txt")
            .map(|s| Self::parse(&s))
            .unwrap_or_default()
    }

    /// Resolves an ability's unlock level (`1..=80`), preferring `apc_level`
    /// from `apc.*` when present and falling back to this table.
    pub fn unlock_level(&self, ability_name: &str, apc_level: Option<i64>) -> u8 {
        if let Some(lvl) = apc_level.filter(|&l| (1..=80).contains(&l)) {
            return lvl as u8;
        }
        if let Some(&lvl) = self.exact.get(ability_name) {
            return lvl;
        }
        if let Some((_, lvl)) = self
            .prefixes
            .iter()
            .find(|(prefix, _)| ability_name.starts_with(prefix))
        {
            return *lvl;
        }
        self.default_level
    }
}

/// Resolves `(ability_id, ability_name, unlock_level)` for every entry in
/// `packages` (`apc.*`), preferring `ablAbilityDataRequiredLevel` and falling
/// back to `table`.
pub fn resolve_package_unlock_levels(
    source: &dyn PrototypeSource,
    packages: &[Fields],
    table: &AbilityLevelTable,
) -> Vec<(u64, String, u8)> {
    crate::loadout::merged(packages)
        .into_iter()
        .filter_map(|entry| {
            let (name, _) = source.fields_and_name_by_id(entry.id).ok()?;
            if !name.starts_with("abl.") {
                return None;
            }
            let level = table.unlock_level(&name, entry.level);
            Some((entry.id, name, level))
        })
        .collect()
}
