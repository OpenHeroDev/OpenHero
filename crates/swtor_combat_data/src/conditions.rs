//! Live evaluator for decoded `cnd.*` condition trees (`ConditionRecord`).
//!
//! Evaluates class, advanced class, discipline, faction, level, area, summoned
//! companion, equipped/owned items, achievements, abilities, quest completion and
//! step progress, unlocked contacts/companions, influence, Force alignment,
//! world events, and nested `cndNestedConditionalId` references against a
//! [`PlayerContext`].

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known::{self, ConditionClause, ConditionRecord};
use fmt_swtor::qst;
use tor_vfs::Install;

use swtor_world::catalog::PrototypeCatalog;

/// Maximum nesting depth when following `cndNestedConditionalId` references.
const MAX_NESTING_DEPTH: usize = 16;

const CND_HAS_CONTACT_ID: u64 = 0x4000_0042_b743_3340;
const CND_CONTACT_STATUS_CONTACT_ID: u64 = 0x4000_004e_2b65_777a;
const CND_CONTACT_STATUS_STATUSES: u64 = 0x4000_004e_2b65_777b;
const CND_INFLUENCE_CONTACT_ID: u64 = 0x4000_004e_0c0f_288d;
const CND_INFLUENCE_VALUE: u64 = 0x4000_004e_0c0f_288e;
const CND_INFLUENCE_COMPARISON: u64 = 0x4000_004e_0c0f_288f;
const CND_INFLUENCE_COMPARE_CONTACT_ID: u64 = 0x4000_0042_b75b_0101;
const CND_WEV_EVENT_ID: u64 = 0x4000_004f_07b0_e208;
const CND_FORCE_ALIGNMENT_COMPARISON: u64 = 0x4000_004e_04ee_5c1b;
const CND_FORCE_ALIGNMENT_VALUE: u64 = 0x4000_004e_04ee_5c1c;
const CND_SERVER_ALIGNMENT_RANK: u64 = 0x4000_0043_31eb_58c0;
const CND_SERVER_ALIGNMENT_OP: u64 = 0x4000_0043_31eb_58c1;
const CND_CONDITIONAL_ID: u64 = 0x4000_03d2_e9ae_7d13;
const CND_CONDITIONAL_ID_LIST: u64 = 0x4000_03d3_0569_07a0;
const CND_CONDITIONAL_INTEGER: u64 = 0x4000_03d2_f2be_2131;
const CND_CONDITIONAL_COMPARISON_OP: u64 = 0x4000_03d2_f2be_2130;
const CND_QUEST_VARIABLE_LIST: u64 = 0x4000_0042_9d29_1241;
const CND_GLOBAL_VARIABLE_ID: u64 = 0x4000_004e_0c0f_2895;
const CND_GLOBAL_VARIABLE_COMPARISON: u64 = 0x4000_004e_0c0f_2894;
const CND_GLOBAL_VARIABLE_BOOLEAN_VALUE: u64 = 0x4000_004e_0c0f_2892;
const CND_GLOBAL_VARIABLE_INTEGER_VALUE: u64 = 0x4000_004e_0c0f_2891;

/// A moment, in milliseconds since 1601, and how the current time must
/// compare with it.
const CND_TARGET_DATE_TIME: u64 = 0x4000_0043_86bf_3290;
const CND_IS_DATE_TIME_OP: u64 = 0x4000_0043_86bf_3291;
/// Milliseconds from 1601 to 1970.
const EPOCH_1601_MS: i64 = 11_644_473_600_000;

/// The faction ids `cnd.global.is_rep` and `cnd.global.is_imp` compare with.
const FACTION_REPUBLIC: i64 = 1_086_966_210_362_573_345;
const FACTION_EMPIRE: i64 = -1_855_280_666_668_608_219;

/// The id [`PlayerContext::faction`] holds for a Republic or Imperial
/// character.
pub fn faction_id(republic: bool) -> i64 {
    if republic {
        FACTION_REPUBLIC
    } else {
        FACTION_EMPIRE
    }
}

/// Now, as a `cnd.*` record writes a moment.
fn now_ms_since_1601() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| {
            i64::try_from(d.as_millis()).unwrap_or(i64::MAX - EPOCH_1601_MS)
        })
        + EPOCH_1601_MS
}

/// Character and world state tested by a `cnd.*` condition tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerContext {
    pub class_id: Option<u64>,
    pub advanced_class_id: Option<u64>,
    pub discipline_id: Option<u64>,
    pub faction: Option<i64>,
    pub level: u8,
    pub area_id: Option<u64>,
    pub summoned_companion_id: Option<u64>,
    pub equipped_items: Vec<u64>,
    pub inventory_items: Vec<u64>,
    pub achievements: Vec<u64>,
    pub abilities: Vec<u64>,
    /// Completed quest record IDs (`qst.*`).
    pub completed_quests: Vec<u64>,
    /// Active quest record IDs mapped to their current step number.
    pub active_quests: HashMap<u64, i64>,
    /// Active quest variable IDs mapped to their integer values.
    pub quest_variables: HashMap<u64, i64>,
    /// Unlocked companion or contact record IDs (`nco.*`, `npc.*`, or spec IDs).
    pub unlocked_contacts: Vec<u64>,
    /// Contact or companion influence totals keyed by record ID.
    pub contact_influence: HashMap<u64, i64>,
    /// Character Force alignment points (positive for Light, negative for Dark).
    pub alignment: i64,
    /// Active world-event tags (for example `"Rakghoul_Alderaan"` or `"all"`).
    pub active_world_events: Vec<String>,
    /// Active world-event record IDs (`wev.*`).
    pub active_world_event_ids: Vec<u64>,
}

impl PlayerContext {
    fn has_item(&self, item_id: u64, equipped_only: bool) -> bool {
        self.equipped_items.contains(&item_id)
            || (!equipped_only && self.inventory_items.contains(&item_id))
    }

    /// Returns `true` if `quest_id` is in the completed quest set.
    pub fn is_quest_completed(&self, quest_id: u64) -> bool {
        self.completed_quests.contains(&quest_id)
    }

    /// The value of a quest variable: what was stored for it, else what the
    /// character's missions say when it is one of the terms the game works
    /// out (on the mission, finished it, neither), else 0. Whether the
    /// character could be given a mission is not worked out.
    pub fn quest_variable(&self, id: u64) -> i64 {
        if let Some(value) = self.quest_variables.get(&id) {
            return *value;
        }
        let quest = 0xe000_0000_0000_0000 | (id >> 16);
        let (held, done) = (
            self.active_quests.contains_key(&quest),
            self.is_quest_completed(quest),
        );
        i64::from(match id & 0xffff {
            qst::QUEST_TERM_HELD => held,
            qst::QUEST_TERM_COMPLETED => done,
            qst::QUEST_TERM_NOT_STARTED => !held && !done,
            _ => false,
        })
    }

    /// Returns the current step number for an active quest, if any.
    pub fn quest_step(&self, quest_id: u64) -> Option<i64> {
        self.active_quests.get(&quest_id).copied()
    }

    /// Returns `true` if `quest_id` is currently active in the quest log.
    pub fn has_active_quest(&self, quest_id: u64) -> bool {
        self.active_quests.contains_key(&quest_id)
    }

    /// Returns `true` if `contact_id` is unlocked or currently summoned.
    pub fn has_contact(&self, contact_id: u64) -> bool {
        self.unlocked_contacts.contains(&contact_id)
            || self.summoned_companion_id == Some(contact_id)
    }

    /// Returns the recorded influence total for `contact_id`, defaulting to `0`.
    pub fn contact_influence(&self, contact_id: u64) -> i64 {
        self.contact_influence
            .get(&contact_id)
            .copied()
            .unwrap_or(0)
    }

    /// Maps Force alignment points to a SWTOR alignment rank in `-5..=5`.
    pub fn alignment_rank(&self) -> i64 {
        let abs = self.alignment.abs();
        let tier = if abs >= 10_000 {
            5
        } else if abs >= 7_500 {
            4
        } else if abs >= 5_000 {
            3
        } else if abs >= 2_500 {
            2
        } else if abs >= 1_000 {
            1
        } else {
            0
        };
        if self.alignment < 0 { -tier } else { tier }
    }

    /// Returns `true` when the given world event ID or record name matches an
    /// active world event or the `"all"` wildcard tag.
    pub fn has_world_event(&self, event_id: Option<u64>, event_name: Option<&str>) -> bool {
        if self
            .active_world_events
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case("all"))
        {
            return true;
        }
        if let Some(id) = event_id
            && self.active_world_event_ids.contains(&id)
        {
            return true;
        }
        if let Some(name) = event_name {
            let lower = name.to_ascii_lowercase();
            return self.active_world_events.iter().any(|tag| {
                let tag_lower = tag.to_ascii_lowercase();
                !tag_lower.is_empty() && (lower == tag_lower || lower.contains(&tag_lower))
            });
        }
        false
    }
}

/// The name of a discipline's `dis.*` record, from the install names of its
/// advanced class and of its package: the Powertech's Pyrotech is `firebug`.
pub fn discipline_record(advanced: &str, key: &str) -> String {
    let key = match (advanced, key) {
        ("powertech", "pyrotech") => "firebug",
        (_, key) => key,
    };
    format!("dis.{advanced}.{key}")
}

/// The record that links each quest's text id to its record, and the map in
/// it that does.
const QUEST_LINKS_RECORD: &str = "qstSharedInformationPrototype";
const QUEST_LINKS: u64 = 0x4000_0034_b21e_56a2;

/// Each quest's record id by the quest's text id (`fmt_swtor::qst::TITLE`),
/// read once.
fn quest_owners(install: &Install, catalog: &PrototypeCatalog) -> &'static HashMap<u64, u64> {
    static OWNERS: std::sync::OnceLock<HashMap<u64, u64>> = std::sync::OnceLock::new();
    OWNERS.get_or_init(|| {
        let fields = catalog.fields_by_name(install, QUEST_LINKS_RECORD).ok();
        let links = fields.as_ref().and_then(|f| {
            f.fields
                .iter()
                .find(|f| f.id == QUEST_LINKS)
                .map(|f| &f.value)
        });
        match links {
            Some(Value::Map(entries)) => entries
                .iter()
                .filter_map(|(text, quest)| Some((int_value(text)? as u64, ref_id(quest)?)))
                .collect(),
            _ => HashMap::new(),
        }
    })
}

/// A quest variable's id as the character's log holds it. A `cnd.*` record
/// names the quest by its text id, and the log by its record. Both keep the
/// variable's own number in the low 16 bits.
fn log_variable_id(id: u64, owners: &HashMap<u64, u64>) -> u64 {
    owners
        .get(&(id & !0xffff))
        .map_or(id, |quest| quest << 16 | (id & 0xffff))
}

/// Rewrites the quest variables a `cnd.*` record tests to the log's ids
/// ([`log_variable_id`]).
fn use_quest_records(fields: &mut [Field], owners: &HashMap<u64, u64>) {
    fn rewrite(value: &mut Value, owners: &HashMap<u64, u64>) {
        if let Value::Ref(id) | Value::Ref2(id) = value {
            *id = log_variable_id(*id, owners);
        }
    }
    for field in fields {
        match (field.id, &mut field.value) {
            (CND_GLOBAL_VARIABLE_ID, value) => rewrite(value, owners),
            (CND_QUEST_VARIABLE_LIST, Value::List(items)) => {
                items.iter_mut().for_each(|item| rewrite(item, owners));
            }
            (known::CND_CONDITIONS, Value::List(items)) => {
                for item in items {
                    if let Value::Object(clause) = item {
                        use_quest_records(clause, owners);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Evaluates a `cnd.*` condition object by its GOM id using `catalog` to
/// resolve the root record, any `cndNestedConditionalId` references, and any
/// referenced world-event or quest names.
pub fn evaluate_by_id(
    install: &Install,
    catalog: &PrototypeCatalog,
    condition_id: u64,
    ctx: &PlayerContext,
) -> Option<bool> {
    let owners = quest_owners(install, catalog);
    let (name, mut fields) = catalog.fields_and_name_by_id(install, condition_id).ok()?;
    use_quest_records(&mut fields.fields, owners);
    Some(evaluate_fields(
        &fields,
        Some(&name),
        ctx,
        &mut |nested_id| {
            let (nn, mut nf) = catalog.fields_and_name_by_id(install, nested_id).ok()?;
            use_quest_records(&mut nf.fields, owners);
            Some((Some(nn), nf))
        },
        &mut |ref_id| catalog.name_by_id(install, ref_id),
    ))
}

/// Fields a `cnd.*` record carries that test nothing: its own name and text,
/// how it is cached, and which kinds of test it holds.
const NOT_A_TEST: [u64; 9] = [
    0x4000_0000_28cf_666a, // utlTemplateId
    0x4000_0049_0b57_e470, // strLocalizedTextRetrieverExpectedVersionByVariant
    0x4000_0049_0b57_e471, // strLocalizedTextRetrieverDesignModeTextByVariant
    0x4000_0043_bd2c_c2c4, // cndTypeBitSet
    0x4000_0044_8d60_c770, // cndTypeBitList
    0x4000_0044_8d60_c771, // cndIsServerCacheable
    0x4000_0044_8f1a_ac70, // cndIsClientCacheable
    0x4000_0044_03a9_ce02, // cndIsTimeLimited
    0x4000_0046_2dbe_4982, // cndConditionalTargetCharacterType: one value in every record
];

/// [`evaluate_by_id`] for a caller that must not act on a guess: an error
/// says what could not be worked out ([`evaluate_known_fields`]).
pub fn evaluate_known_by_id(
    install: &Install,
    catalog: &PrototypeCatalog,
    condition_id: u64,
    ctx: &PlayerContext,
) -> Result<bool, String> {
    let owners = quest_owners(install, catalog);
    let mut read = |id: u64| {
        let (name, mut fields) = catalog.fields_and_name_by_id(install, id).ok()?;
        use_quest_records(&mut fields.fields, owners);
        Some((Some(name), fields))
    };
    let (name, fields) =
        read(condition_id).ok_or_else(|| format!("no record {condition_id:#018x}"))?;
    evaluate_known_fields(&fields, name.as_deref(), ctx, &mut read, &mut |id| {
        catalog.name_by_id(install, id)
    })
}

/// [`evaluate_fields`], but an error when any part of the condition cannot be
/// worked out. [`evaluate_fields`] passes over a test it does not know, which
/// then counts as met. Here such a test, a guessed one, and one about
/// something `ctx` does not hold all make the whole condition unknown.
pub fn evaluate_known_fields(
    fields: &Fields,
    record_name: Option<&str>,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<(Option<String>, Fields)>,
    resolve_name: &mut impl FnMut(u64) -> Option<String>,
) -> Result<bool, String> {
    check_known(fields, record_name, ctx, resolve_nested, resolve_name, 0)?;
    Ok(evaluate_fields(
        fields,
        record_name,
        ctx,
        resolve_nested,
        resolve_name,
    ))
}

fn check_known(
    fields: &Fields,
    record_name: Option<&str>,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<(Option<String>, Fields)>,
    resolve_name: &mut impl FnMut(u64) -> Option<String>,
    depth: usize,
) -> Result<(), String> {
    let mut clauses: Vec<&[Field]> = Vec::new();
    for field in &fields.fields {
        match (field.id, &field.value) {
            (known::CND_LOGIC, v) if !matches!(int_value(v), Some(1..=3)) => {
                return Err("an unknown way to combine its tests".to_string());
            }
            (known::CND_CONDITIONS, Value::List(items)) => {
                for item in items {
                    let Value::Object(clause) = item else {
                        return Err("a test that is not an object".to_string());
                    };
                    clauses.push(clause);
                }
            }
            _ => {}
        }
    }
    if clauses.is_empty() {
        clauses.push(&fields.fields);
    }
    for clause in clauses {
        check_known_clause(
            clause,
            record_name,
            ctx,
            resolve_nested,
            resolve_name,
            depth,
        )?;
    }
    Ok(())
}

fn check_known_clause(
    clause: &[Field],
    record_name: Option<&str>,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<(Option<String>, Fields)>,
    resolve_name: &mut impl FnMut(u64) -> Option<String>,
    depth: usize,
) -> Result<(), String> {
    // A record leaves out a value that is its field's default.
    let has = |id: u64| clause.iter().any(|f| f.id == id && !is_unset(&f.value));
    // A test's fields only mean something together.
    let whole = |ids: &[u64]| {
        if ids.iter().all(|id| has(*id)) {
            Ok(())
        } else {
            Err(format!("part of test {:#018x} is left out", ids[0]))
        }
    };
    let player = |held: bool, what: &str| {
        if held {
            Ok(())
        } else {
            Err(format!("the player's {what} is not known"))
        }
    };
    let mut tests = 0;
    for f in clause {
        if is_unset(&f.value) || NOT_A_TEST.contains(&f.id) {
            continue;
        }
        match (f.id, &f.value) {
            (known::CND_LOGIC | known::CND_NEGATE | known::CND_CONDITION_TYPE, _) => continue,
            (known::CND_OF_CLASS_CLASSES, Value::Map(_)) => {
                player(ctx.class_id.is_some(), "class")?;
            }
            (known::CND_OF_CLASS_ADV_CLASSES, Value::Map(_)) => {
                player(ctx.advanced_class_id.is_some(), "combat style")?;
            }
            (known::CND_DISCIPLINE_ID, Value::Ref(_) | Value::Ref2(_)) => {
                player(ctx.discipline_id.is_some(), "discipline")?;
            }
            (known::CND_OF_FACTION, Value::Int(_)) => {
                player(ctx.faction.is_some(), "faction")?;
            }
            (known::CND_AREA_ID, Value::Ref(_) | Value::Ref2(_)) => {
                player(ctx.area_id.is_some(), "area")?;
            }
            (known::CND_TARGET_LEVEL | known::CND_LEVEL_OP, _) => {
                whole(&[known::CND_TARGET_LEVEL, known::CND_LEVEL_OP])?;
            }
            (known::CND_ABILITY_ID, Value::Ref(_) | Value::Ref2(_)) => {
                player(!ctx.abilities.is_empty(), "abilities")?;
            }
            (known::CND_HAS_ITEMS, Value::Map(_)) => {}
            (known::CND_HAS_ITEMS_EQUIPPED, _) => whole(&[known::CND_HAS_ITEMS])?,
            (
                known::CND_SUMMONED_COMPANION_ID | CND_HAS_CONTACT_ID | CND_WEV_EVENT_ID,
                Value::Ref(_) | Value::Ref2(_),
            ) => {}
            (CND_INFLUENCE_CONTACT_ID | CND_INFLUENCE_VALUE | CND_INFLUENCE_COMPARISON, _) => {
                whole(&[
                    CND_INFLUENCE_CONTACT_ID,
                    CND_INFLUENCE_VALUE,
                    CND_INFLUENCE_COMPARISON,
                ])?;
            }
            (CND_TARGET_DATE_TIME | CND_IS_DATE_TIME_OP, _) => {
                whole(&[CND_TARGET_DATE_TIME, CND_IS_DATE_TIME_OP])?;
            }
            (CND_QUEST_VARIABLE_LIST, Value::List(items)) => {
                for item in items {
                    let id = ref_id(item).or_else(|| int_value(item).map(|n| n as u64));
                    check_known_variable(id)?;
                }
            }
            (CND_GLOBAL_VARIABLE_ID, v) => {
                check_known_variable(ref_id(v))?;
                whole(&[CND_GLOBAL_VARIABLE_ID, CND_GLOBAL_VARIABLE_COMPARISON])?;
                if !has(CND_GLOBAL_VARIABLE_BOOLEAN_VALUE)
                    && !has(CND_GLOBAL_VARIABLE_INTEGER_VALUE)
                {
                    return Err("the value a variable is compared with is left out".to_string());
                }
            }
            (
                CND_GLOBAL_VARIABLE_COMPARISON
                | CND_GLOBAL_VARIABLE_BOOLEAN_VALUE
                | CND_GLOBAL_VARIABLE_INTEGER_VALUE,
                _,
            ) => whole(&[CND_GLOBAL_VARIABLE_ID])?,
            (CND_CONDITIONAL_ID, v) => {
                check_known_quest(ref_id(v), record_name, resolve_name)?;
            }
            (CND_CONDITIONAL_ID_LIST, Value::List(items)) => {
                for item in items {
                    check_known_quest(ref_id(item), record_name, resolve_name)?;
                }
            }
            (CND_CONDITIONAL_INTEGER | CND_CONDITIONAL_COMPARISON_OP, _) => {
                whole(&[CND_CONDITIONAL_INTEGER, CND_CONDITIONAL_COMPARISON_OP])?;
                if !has(CND_CONDITIONAL_ID) && !has(CND_CONDITIONAL_ID_LIST) {
                    return Err("a number that is compared with no mission".to_string());
                }
                if !name_has(record_name, "is_on_quest") {
                    return Err("a number that may not be a mission step".to_string());
                }
            }
            (known::CND_NESTED_CONDITIONAL_ID, v) => {
                let id = ref_id(v).ok_or("a nested condition with no id")?;
                if depth >= MAX_NESTING_DEPTH {
                    return Err("its conditions are nested too deeply".to_string());
                }
                let (name, nested) =
                    resolve_nested(id).ok_or_else(|| format!("no nested record {id:#018x}"))?;
                check_known(
                    &nested,
                    name.as_deref(),
                    ctx,
                    resolve_nested,
                    resolve_name,
                    depth + 1,
                )?;
            }
            // Among these: achievements, which the game does not track, and
            // contact statuses and Force alignment, whose numbers are guesses.
            (id, _) => return Err(format!("test {id:#018x} is not worked out")),
        }
        tests += 1;
    }
    if tests == 0 {
        return Err("it holds no test".to_string());
    }
    Ok(())
}

/// Whether a value says nothing: records carry many of their fields empty.
fn is_unset(v: &Value) -> bool {
    match v {
        Value::List(items) => items.is_empty(),
        Value::Map(entries) => entries.is_empty(),
        Value::Bool(b) => !b,
        Value::Str(s) => s.is_empty(),
        Value::Ref(id) | Value::Ref2(id) => *id == 0,
        _ => false,
    }
}

/// Whether the character could be given a mission is not worked out
/// ([`PlayerContext::quest_variable`]).
fn check_known_variable(id: Option<u64>) -> Result<(), String> {
    match id {
        None => Err("a mission variable with no id".to_string()),
        Some(id) if id & 0xffff == qst::QUEST_TERM_ELIGIBLE => {
            Err("whether a mission could be given is not worked out".to_string())
        }
        Some(_) => Ok(()),
    }
}

/// What a record asks about a mission is only in the record's own name
/// ([`evaluate_quest_refs`]).
fn check_known_quest(
    id: Option<u64>,
    record_name: Option<&str>,
    resolve_name: &mut impl FnMut(u64) -> Option<String>,
) -> Result<(), String> {
    let id = id.ok_or("a mission with no id")?;
    if !resolve_name(id).is_some_and(|n| n.starts_with("qst.")) {
        return Err(format!("{id:#018x} is not a known mission"));
    }
    if name_has(record_name, "has_completed_quest") || name_has(record_name, "is_on_quest") {
        Ok(())
    } else {
        Err("what it asks about a mission is not known".to_string())
    }
}

fn name_has(record_name: Option<&str>, part: &str) -> bool {
    record_name.is_some_and(|n| n.to_ascii_lowercase().contains(part))
}

/// Evaluates a decoded [`ConditionRecord`] against `ctx`, using `resolve_nested`
/// to load any referenced `cndNestedConditionalId` records.
pub fn evaluate_record(
    record: &ConditionRecord,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<ConditionRecord>,
) -> bool {
    evaluate_depth(record, ctx, resolve_nested, 0)
}

/// Evaluates raw GOM [`Fields`] for a `cnd.*` record against `ctx`, handling
/// both [`ConditionClause`] predicates and extended quest, contact, alignment,
/// and world-event fields.
pub fn evaluate_fields(
    fields: &Fields,
    record_name: Option<&str>,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<(Option<String>, Fields)>,
    resolve_name: &mut impl FnMut(u64) -> Option<String>,
) -> bool {
    evaluate_fields_depth(fields, record_name, ctx, resolve_nested, resolve_name, 0)
}

fn evaluate_depth(
    record: &ConditionRecord,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<ConditionRecord>,
    depth: usize,
) -> bool {
    // Verified against `client.gom` enum `cndLogicEnum`:
    // 1 (default/omitted) = And, 2 = Or, 3 = Xor.
    let result = if record.clauses.is_empty() {
        true
    } else {
        combine_logic(record.logic, &record.clauses, |c| {
            evaluate_clause(c, ctx, resolve_nested, depth)
        })
    };
    if record.negate { !result } else { result }
}

fn evaluate_fields_depth(
    fields: &Fields,
    record_name: Option<&str>,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<(Option<String>, Fields)>,
    resolve_name: &mut impl FnMut(u64) -> Option<String>,
    depth: usize,
) -> bool {
    let mut logic: Option<i64> = None;
    let mut negate = false;
    let mut clauses: Vec<&[Field]> = Vec::new();
    for field in &fields.fields {
        match (field.id, &field.value) {
            (known::CND_LOGIC, v) => logic = int_value(v),
            (known::CND_NEGATE, Value::Bool(b)) => negate = *b,
            (known::CND_CONDITIONS, Value::List(items)) => {
                for item in items {
                    if let Value::Object(inner) = item {
                        clauses.push(inner.as_slice());
                    }
                }
            }
            _ => {}
        }
    }
    let is_root_fallback = clauses.is_empty();
    if is_root_fallback {
        clauses.push(&fields.fields);
    }

    let result = combine_logic(logic, &clauses, |slice| {
        evaluate_field_clause(
            slice,
            record_name,
            !is_root_fallback,
            ctx,
            resolve_nested,
            resolve_name,
            depth,
        )
    });
    if negate { !result } else { result }
}

fn combine_logic<T>(logic: Option<i64>, items: &[T], mut eval: impl FnMut(&T) -> bool) -> bool {
    match logic {
        Some(2) => items.iter().any(&mut eval),
        Some(3) => items.iter().filter(|item| eval(item)).count() == 1,
        _ => items.iter().all(&mut eval),
    }
}

fn evaluate_clause(
    clause: &ConditionClause,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<ConditionRecord>,
    depth: usize,
) -> bool {
    let mut matched = evaluate_core_clause(clause, ctx);
    if let Some(nested_id) = clause.nested_conditional_id
        && depth < MAX_NESTING_DEPTH
        && let Some(nested) = resolve_nested(nested_id)
    {
        matched &= evaluate_depth(&nested, ctx, resolve_nested, depth + 1);
    }
    if clause.negate { !matched } else { matched }
}

fn evaluate_field_clause(
    slice: &[Field],
    record_name: Option<&str>,
    apply_clause_negate: bool,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<(Option<String>, Fields)>,
    resolve_name: &mut impl FnMut(u64) -> Option<String>,
    depth: usize,
) -> bool {
    let mut core = ConditionClause::default();
    let mut has_contact_id: Option<u64> = None;
    let mut status_contact_id: Option<u64> = None;
    let mut status_list: Vec<i64> = Vec::new();
    let mut influence_contact_id: Option<u64> = None;
    let mut influence_compare_contact_id: Option<u64> = None;
    let mut influence_value: Option<i64> = None;
    let mut influence_op: Option<i64> = None;
    let mut world_event_id: Option<u64> = None;
    let mut force_alignment_value: Option<i64> = None;
    let mut force_alignment_op: Option<i64> = None;
    let mut server_alignment_rank: Option<i64> = None;
    let mut server_alignment_op: Option<i64> = None;
    let mut conditional_id: Option<u64> = None;
    let mut conditional_id_list: Vec<u64> = Vec::new();
    let mut conditional_int: Option<i64> = None;
    let mut conditional_op: Option<i64> = None;
    let mut quest_variables: Vec<u64> = Vec::new();
    let mut target_date: Option<i64> = None;
    let mut target_date_op: Option<i64> = None;
    let mut global_var_id: Option<u64> = None;
    let mut global_var_op: Option<i64> = None;
    let mut global_var_bool: Option<bool> = None;
    let mut global_var_int: Option<i64> = None;

    for f in slice {
        match (f.id, &f.value) {
            (known::CND_CONDITION_TYPE, v) => core.condition_type = int_value(v),
            (known::CND_NEGATE, Value::Bool(b)) => core.negate = *b,
            (known::CND_OF_CLASS_CLASSES, Value::Map(entries)) => {
                core.classes = entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
            }
            (known::CND_OF_CLASS_ADV_CLASSES, Value::Map(entries)) => {
                core.advanced_classes = entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
            }
            (known::CND_DISCIPLINE_ID, v) => core.discipline_id = ref_id(v),
            (known::CND_OF_FACTION, v) => core.faction = int_value(v),
            (known::CND_TARGET_LEVEL, v) => core.target_level = int_value(v),
            (known::CND_LEVEL_OP, v) => core.level_op = int_value(v),
            (known::CND_AREA_ID, v) => core.area_id = ref_id(v),
            (known::CND_SUMMONED_COMPANION_ID, v) => core.summoned_companion_id = ref_id(v),
            (known::CND_NESTED_CONDITIONAL_ID, v) => core.nested_conditional_id = ref_id(v),
            (known::CND_ACHIEVEMENT_ID, v) => core.achievement_id = ref_id(v),
            (known::CND_ABILITY_ID, v) => core.ability_id = ref_id(v),
            (known::CND_HAS_ITEMS, Value::Map(entries)) => {
                core.items = entries.iter().filter_map(|(k, _)| ref_id(k)).collect();
            }
            (known::CND_HAS_ITEMS_EQUIPPED, Value::Bool(b)) => core.items_equipped_only = *b,
            (CND_HAS_CONTACT_ID, v) => has_contact_id = ref_id(v),
            (CND_CONTACT_STATUS_CONTACT_ID, v) => status_contact_id = ref_id(v),
            (CND_CONTACT_STATUS_STATUSES, Value::List(items)) => {
                status_list.extend(items.iter().filter_map(int_value));
            }
            (CND_INFLUENCE_CONTACT_ID, v) => influence_contact_id = ref_id(v),
            (CND_INFLUENCE_COMPARE_CONTACT_ID, v) => influence_compare_contact_id = ref_id(v),
            (CND_INFLUENCE_VALUE, v) => influence_value = int_value(v),
            (CND_INFLUENCE_COMPARISON, v) => influence_op = int_value(v),
            (CND_WEV_EVENT_ID, v) => world_event_id = ref_id(v),
            (CND_FORCE_ALIGNMENT_VALUE, v) => force_alignment_value = int_value(v),
            (CND_FORCE_ALIGNMENT_COMPARISON, v) => force_alignment_op = int_value(v),
            (CND_SERVER_ALIGNMENT_RANK, v) => server_alignment_rank = int_value(v),
            (CND_SERVER_ALIGNMENT_OP, v) => server_alignment_op = int_value(v),
            (CND_CONDITIONAL_ID, v) => conditional_id = ref_id(v),
            (CND_CONDITIONAL_ID_LIST, Value::List(items)) => {
                conditional_id_list.extend(items.iter().filter_map(ref_id));
            }
            (CND_CONDITIONAL_INTEGER, v) => conditional_int = int_value(v),
            (CND_CONDITIONAL_COMPARISON_OP, v) => conditional_op = int_value(v),
            (CND_QUEST_VARIABLE_LIST, Value::List(items)) => {
                for item in items {
                    if let Some(id) = ref_id(item).or_else(|| int_value(item).map(|n| n as u64)) {
                        quest_variables.push(id);
                    }
                }
            }
            (CND_TARGET_DATE_TIME, v) => target_date = int_value(v),
            (CND_IS_DATE_TIME_OP, v) => target_date_op = int_value(v),
            (CND_GLOBAL_VARIABLE_ID, v) => global_var_id = ref_id(v),
            (CND_GLOBAL_VARIABLE_COMPARISON, v) => global_var_op = int_value(v),
            (CND_GLOBAL_VARIABLE_BOOLEAN_VALUE, Value::Bool(b)) => global_var_bool = Some(*b),
            (CND_GLOBAL_VARIABLE_INTEGER_VALUE, v) => global_var_int = int_value(v),
            _ => {}
        }
    }

    let mut matched = evaluate_core_clause(&core, ctx);

    if let Some(cid) = has_contact_id {
        matched &= ctx.has_contact(cid);
    }
    if !status_list.is_empty() {
        let cid = status_contact_id
            .or(has_contact_id)
            .or(influence_contact_id)
            .or(ctx.summoned_companion_id);
        matched &= cid.is_some_and(|id| {
            let unlocked = ctx.has_contact(id);
            status_list
                .iter()
                .any(|&code| if code == 0 { !unlocked } else { unlocked })
        });
    }
    if let Some(target_inf) = influence_value {
        let cid = influence_contact_id
            .or(influence_compare_contact_id)
            .or(has_contact_id)
            .or(ctx.summoned_companion_id);
        matched &= cid
            .is_some_and(|id| compare_level(ctx.contact_influence(id), target_inf, influence_op));
    }
    if let Some(ev_id) = world_event_id {
        let ev_name = resolve_name(ev_id);
        matched &= ctx.has_world_event(Some(ev_id), ev_name.as_deref());
    }
    if let Some(target_align) = force_alignment_value {
        matched &= compare_level(ctx.alignment, target_align, force_alignment_op);
    }
    if let Some(target_rank) = server_alignment_rank {
        matched &= compare_level(ctx.alignment_rank(), target_rank, server_alignment_op);
    }
    if !quest_variables.is_empty() {
        matched &= quest_variables
            .iter()
            .all(|var_id| ctx.quest_variable(*var_id) != 0);
    }
    if let Some(moment) = target_date {
        matched &= compare_level(now_ms_since_1601(), moment, target_date_op);
    }
    if let Some(var_id) = global_var_id {
        let actual = ctx.quest_variable(var_id);
        let target = global_var_int
            .or_else(|| global_var_bool.map(i64::from))
            .unwrap_or(1);
        matched &= compare_level(actual, target, global_var_op.or(Some(4)));
    }

    let mut quest_refs = Vec::new();
    if let Some(id) = conditional_id {
        quest_refs.push(id);
    }
    quest_refs.extend(conditional_id_list);
    if !quest_refs.is_empty() {
        matched &= evaluate_quest_refs(
            &quest_refs,
            record_name,
            conditional_int,
            conditional_op,
            ctx,
            resolve_name,
        );
    }

    if let Some(nested_id) = core.nested_conditional_id
        && depth < MAX_NESTING_DEPTH
        && let Some((nested_name, nested_fields)) = resolve_nested(nested_id)
    {
        matched &= evaluate_fields_depth(
            &nested_fields,
            nested_name.as_deref(),
            ctx,
            resolve_nested,
            resolve_name,
            depth + 1,
        );
    }

    if apply_clause_negate && core.negate {
        !matched
    } else {
        matched
    }
}

fn evaluate_quest_refs(
    quest_refs: &[u64],
    record_name: Option<&str>,
    target_step: Option<i64>,
    step_op: Option<i64>,
    ctx: &PlayerContext,
    resolve_name: &mut impl FnMut(u64) -> Option<String>,
) -> bool {
    let name_lower = record_name.unwrap_or("").to_ascii_lowercase();
    let requires_completed = name_lower.contains("has_completed_quest");
    let requires_active = name_lower.contains("is_on_quest");

    quest_refs.iter().all(|&qid| {
        let is_quest_ref = resolve_name(qid)
            .map(|n| n.starts_with("qst."))
            .unwrap_or(true);
        if !is_quest_ref {
            return true;
        }
        if requires_completed {
            return ctx.is_quest_completed(qid);
        }
        if requires_active {
            if !ctx.has_active_quest(qid) {
                return false;
            }
            return target_step.is_none_or(|t| {
                ctx.quest_step(qid)
                    .is_some_and(|s| compare_level(s, t, step_op))
            });
        }
        if let Some(t) = target_step {
            return ctx
                .quest_step(qid)
                .is_some_and(|s| compare_level(s, t, step_op));
        }
        ctx.is_quest_completed(qid) || ctx.has_active_quest(qid)
    })
}

fn evaluate_core_clause(clause: &ConditionClause, ctx: &PlayerContext) -> bool {
    let mut matched = true;

    if !clause.classes.is_empty() {
        matched &= ctx.class_id.is_some_and(|id| clause.classes.contains(&id));
    }
    if !clause.advanced_classes.is_empty() {
        matched &= ctx
            .advanced_class_id
            .is_some_and(|id| clause.advanced_classes.contains(&id));
    }
    if let Some(req_dis) = clause.discipline_id {
        matched &= ctx.discipline_id == Some(req_dis);
    }
    if let Some(req_faction) = clause.faction {
        matched &= ctx.faction == Some(req_faction);
    }
    if let Some(req_level) = clause.target_level {
        matched &= compare_level(i64::from(ctx.level), req_level, clause.level_op);
    }
    if let Some(req_area) = clause.area_id {
        matched &= ctx.area_id == Some(req_area);
    }
    if let Some(req_comp) = clause.summoned_companion_id {
        matched &= ctx.summoned_companion_id == Some(req_comp);
    }
    if let Some(req_ach) = clause.achievement_id {
        matched &= ctx.achievements.contains(&req_ach);
    }
    if let Some(req_abl) = clause.ability_id {
        matched &= ctx.abilities.contains(&req_abl);
    }
    if !clause.items.is_empty() {
        matched &= clause
            .items
            .iter()
            .any(|id| ctx.has_item(*id, clause.items_equipped_only));
    }
    matched
}

fn ref_id(v: &Value) -> Option<u64> {
    match v {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        _ => None,
    }
}

fn int_value(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) | Value::Enum(n) | Value::Time(n) => Some(*n),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// Evaluates a `cndComparison` operator verified against `client.gom`:
/// 1 = NotEqualTo, 2 = LessThan, 3 = LessThanOrEqualTo, 4 = EqualTo,
/// 5 = GreaterThanOrEqualTo, 6 = GreaterThan. Defaults to `>=` when omitted.
fn compare_level(actual: i64, target: i64, op: Option<i64>) -> bool {
    match op {
        Some(1) => actual != target,
        Some(2) => actual < target,
        Some(3) => actual <= target,
        Some(4) => actual == target,
        Some(5) => actual >= target,
        Some(6) => actual > target,
        _ => actual >= target,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn fields_from(items: Vec<(u64, Value)>) -> Fields {
        Fields {
            class: 0,
            header_ids: Vec::new(),
            fields: items.into_iter().map(|(id, v)| field(id, v)).collect(),
        }
    }

    #[test]
    fn evaluates_and_or_negate_and_nested_conditions() {
        let ctx = PlayerContext {
            class_id: Some(10),
            level: 50,
            area_id: Some(999),
            equipped_items: vec![500],
            ..Default::default()
        };
        let nested = ConditionRecord {
            logic: Some(1),
            negate: false,
            clauses: vec![ConditionClause {
                items: vec![500],
                items_equipped_only: true,
                ..Default::default()
            }],
        };
        let root = ConditionRecord {
            logic: Some(1),
            negate: false,
            clauses: vec![
                ConditionClause {
                    classes: vec![10, 11],
                    target_level: Some(50),
                    level_op: Some(5),
                    ..Default::default()
                },
                ConditionClause {
                    nested_conditional_id: Some(77),
                    ..Default::default()
                },
            ],
        };
        let mut resolver = |id: u64| (id == 77).then(|| nested.clone());
        assert!(evaluate_record(&root, &ctx, &mut resolver));

        let negated = ConditionRecord {
            negate: true,
            ..root
        };
        assert!(!evaluate_record(&negated, &ctx, &mut resolver));

        // Verify `cndComparison` enum operators from `client.gom`.
        assert!(compare_level(50, 49, Some(1)));
        assert!(compare_level(49, 50, Some(2)));
        assert!(compare_level(50, 50, Some(3)));
        assert!(compare_level(50, 50, Some(4)));
        assert!(compare_level(50, 50, Some(5)));
        assert!(compare_level(51, 50, Some(6)));
    }

    #[test]
    fn guards_against_cyclic_nested_conditions() {
        let ctx = PlayerContext::default();
        let cyclic = ConditionRecord {
            logic: Some(1),
            negate: false,
            clauses: vec![ConditionClause {
                nested_conditional_id: Some(1),
                ..Default::default()
            }],
        };
        let mut resolver = |_id: u64| Some(cyclic.clone());
        assert!(evaluate_record(&cyclic, &ctx, &mut resolver));
    }

    #[test]
    fn evaluates_quest_completion_and_active_step_fields() {
        const KOTFE_CH1: u64 = 0x1001;
        const ACTIVE_QST: u64 = 0x1002;
        const VAR_FLAG: u64 = 0x2001;

        let mut ctx = PlayerContext::default();
        ctx.completed_quests.push(KOTFE_CH1);
        ctx.active_quests.insert(ACTIVE_QST, 3);
        ctx.quest_variables.insert(VAR_FLAG, 1);

        let completed_fields = fields_from(vec![(CND_CONDITIONAL_ID, Value::Ref(KOTFE_CH1))]);
        let missing_fields = fields_from(vec![(CND_CONDITIONAL_ID, Value::Ref(0x9999))]);
        let active_step_fields = fields_from(vec![
            (CND_CONDITIONAL_ID, Value::Ref(ACTIVE_QST)),
            (CND_CONDITIONAL_INTEGER, Value::Int(3)),
            (CND_CONDITIONAL_COMPARISON_OP, Value::Enum(4)),
        ]);
        let var_fields = fields_from(vec![(
            CND_QUEST_VARIABLE_LIST,
            Value::List(vec![Value::Ref(VAR_FLAG)]),
        )]);

        let mut no_nested = |_id: u64| None;
        let mut quest_names = |id: u64| {
            Some(match id {
                KOTFE_CH1 => "qst.seasons.01.ep_1".to_string(),
                ACTIVE_QST => "qst.location.tython.class.jedi_knight.the_forge".to_string(),
                _ => "qst.unknown".to_string(),
            })
        };

        assert!(evaluate_fields(
            &completed_fields,
            Some("cnd.seasons.01.ep_1.has_completed_quest"),
            &ctx,
            &mut no_nested,
            &mut quest_names,
        ));
        assert!(!evaluate_fields(
            &missing_fields,
            Some("cnd.seasons.01.ep_1.has_completed_quest"),
            &ctx,
            &mut no_nested,
            &mut quest_names,
        ));
        assert!(evaluate_fields(
            &active_step_fields,
            Some("cnd.tython.is_on_quest"),
            &ctx,
            &mut no_nested,
            &mut quest_names,
        ));
        assert!(evaluate_fields(
            &var_fields,
            None,
            &ctx,
            &mut no_nested,
            &mut quest_names,
        ));
    }

    #[test]
    fn a_missions_text_id_becomes_its_record() {
        let text = 0x0011_cbeb_0000_0000;
        let quest = 0xe000_1234_5678_9abc_u64;
        let owners = HashMap::from([(text, quest)]);
        let mut fields = fields_from(vec![(
            known::CND_CONDITIONS,
            Value::List(vec![Value::Object(vec![field(
                CND_GLOBAL_VARIABLE_ID,
                Value::Ref(text | 2),
            )])]),
        )]);
        use_quest_records(&mut fields.fields, &owners);
        let mut ctx = PlayerContext::default();
        let holds =
            |ctx: &PlayerContext| evaluate_fields(&fields, None, ctx, &mut |_| None, &mut |_| None);
        assert!(!holds(&ctx));
        ctx.completed_quests.push(quest);
        assert!(holds(&ctx));
        assert_eq!(log_variable_id(0x99 << 32 | 7, &owners), 0x99 << 32 | 7);
    }

    #[test]
    fn works_out_whether_a_mission_is_held_or_done() {
        let quest = |n: u64| 0xe000_0000_0000_0000 | n;
        let mut ctx = PlayerContext::default();
        ctx.active_quests.insert(quest(0x10), 3);
        ctx.completed_quests.push(quest(0x20));
        let value = |ctx: &PlayerContext, n: u64, term: u64| ctx.quest_variable(n << 16 | term);
        assert_eq!([1, 2, 5].map(|t| value(&ctx, 0x10, t)), [1, 0, 0]);
        assert_eq!([1, 2, 5].map(|t| value(&ctx, 0x20, t)), [0, 1, 0]);
        assert_eq!([1, 2, 5].map(|t| value(&ctx, 0x30, t)), [0, 0, 1]);
        assert_eq!(value(&ctx, 0x20, 117), 0, "an unset variable is 0");
        ctx.quest_variables.insert(0x20 << 16 | 117, 1);
        assert_eq!(value(&ctx, 0x20, 117), 1);
    }

    #[test]
    fn compares_factions_by_id_and_dates_with_now() {
        let holds = |fields: &Fields, republic: bool| {
            let ctx = PlayerContext {
                faction: Some(faction_id(republic)),
                ..Default::default()
            };
            evaluate_fields(fields, None, &ctx, &mut |_| None, &mut |_| None)
        };
        // As `cnd.global.is_imp` stores it.
        let is_imp = fields_from(vec![(
            known::CND_OF_FACTION,
            Value::Int(-1_855_280_666_668_608_219),
        )]);
        assert!(holds(&is_imp, false));
        assert!(!holds(&is_imp, true));

        // The moment the record that opens Ossus holds; op 6 is "later than".
        let date = |op| {
            fields_from(vec![
                (CND_TARGET_DATE_TIME, Value::Time(12_991_809_775_000)),
                (CND_IS_DATE_TIME_OP, Value::Enum(op)),
            ])
        };
        assert!(holds(&date(6), true));
        assert!(!holds(&date(2), true));
    }

    #[test]
    fn evaluates_contacts_alignment_and_world_events() {
        const KIRA_NCO: u64 = 0x3001;
        const SCOURGE_NCO: u64 = 0x3002;
        const RAKGHOUL_WEV: u64 = 0x4001;

        let mut ctx = PlayerContext {
            alignment: 5500,
            unlocked_contacts: vec![KIRA_NCO],
            active_world_events: vec!["Rakghoul_Alderaan".to_string()],
            ..Default::default()
        };
        ctx.contact_influence.insert(KIRA_NCO, 12_500);

        let has_kira = fields_from(vec![(CND_HAS_CONTACT_ID, Value::Ref(KIRA_NCO))]);
        let has_scourge = fields_from(vec![(CND_HAS_CONTACT_ID, Value::Ref(SCOURGE_NCO))]);
        let inf_check = fields_from(vec![
            (CND_INFLUENCE_CONTACT_ID, Value::Ref(KIRA_NCO)),
            (CND_INFLUENCE_VALUE, Value::Int(10_000)),
            (CND_INFLUENCE_COMPARISON, Value::Enum(5)),
        ]);
        let align_check = fields_from(vec![
            (CND_FORCE_ALIGNMENT_VALUE, Value::Int(5000)),
            (CND_FORCE_ALIGNMENT_COMPARISON, Value::Enum(5)),
            (CND_SERVER_ALIGNMENT_RANK, Value::Int(3)),
            (CND_SERVER_ALIGNMENT_OP, Value::Enum(4)),
        ]);
        let wev_check = fields_from(vec![(CND_WEV_EVENT_ID, Value::Ref(RAKGHOUL_WEV))]);

        let mut no_nested = |_id: u64| None;
        let mut names = |id: u64| (id == RAKGHOUL_WEV).then(|| "wev.rakghoul_alderaan".to_string());

        assert!(evaluate_fields(
            &has_kira,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));
        assert!(!evaluate_fields(
            &has_scourge,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));
        assert!(evaluate_fields(
            &inf_check,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));
        assert!(evaluate_fields(
            &align_check,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));
        assert!(evaluate_fields(
            &wev_check,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));

        ctx.active_world_events.clear();
        assert!(!evaluate_fields(
            &wev_check,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));

        // Flat root record with CND_NEGATE = true must negate exactly once.
        let negated_flat = fields_from(vec![
            (known::CND_NEGATE, Value::Bool(true)),
            (CND_HAS_CONTACT_ID, Value::Ref(KIRA_NCO)),
        ]);
        assert!(!evaluate_fields(
            &negated_flat,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));

        // cndGlobalVariableId + cndGlobalVariableComparison + cndGlobalVariableBooleanValue.
        const KOTFE_VAR: u64 = 0x000c_9bfe_0000_0002;
        let global_var_check = fields_from(vec![
            (CND_GLOBAL_VARIABLE_ID, Value::Ref(KOTFE_VAR)),
            (CND_GLOBAL_VARIABLE_COMPARISON, Value::Enum(4)),
            (CND_GLOBAL_VARIABLE_BOOLEAN_VALUE, Value::Bool(true)),
        ]);
        assert!(!evaluate_fields(
            &global_var_check,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));
        ctx.quest_variables.insert(KOTFE_VAR, 1);
        assert!(evaluate_fields(
            &global_var_check,
            None,
            &ctx,
            &mut no_nested,
            &mut names
        ));
    }

    fn known(name: Option<&str>, items: Vec<(u64, Value)>, ctx: &PlayerContext) -> Option<bool> {
        let mut nested = |id: u64| {
            let class = |id| Value::Map(vec![(Value::Ref(id), Value::Bool(true))]);
            match id {
                1 => Some((
                    None,
                    fields_from(vec![(known::CND_NESTED_CONDITIONAL_ID, Value::Ref(1))]),
                )),
                2 => Some((
                    None,
                    fields_from(vec![(known::CND_OF_CLASS_CLASSES, class(10))]),
                )),
                _ => None,
            }
        };
        let mut names = |id: u64| (id == 0x1001).then(|| "qst.test".to_string());
        evaluate_known_fields(&fields_from(items), name, ctx, &mut nested, &mut names).ok()
    }

    #[test]
    fn a_known_condition_gets_a_plain_answer() {
        let mut ctx = PlayerContext {
            class_id: Some(10),
            completed_quests: vec![0x1001],
            ..Default::default()
        };
        let done = Some("cnd.test.has_completed_quest");
        let quest = || vec![(CND_CONDITIONAL_ID, Value::Ref(0x1001))];
        assert_eq!(known(done, quest(), &ctx), Some(true));
        let nested = || vec![(known::CND_NESTED_CONDITIONAL_ID, Value::Ref(2))];
        assert_eq!(known(None, nested(), &ctx), Some(true));
        // The fields every record carries do not get in the way.
        let mut dressed = quest();
        dressed.push((0x4000_0042_9f09_b929, Value::Map(Vec::new())));
        dressed.push((0x4000_0044_8d60_c770, Value::List(vec![Value::Bool(true)])));
        assert_eq!(known(done, dressed, &ctx), Some(true));

        ctx.completed_quests.clear();
        ctx.class_id = Some(11);
        assert_eq!(known(done, quest(), &ctx), Some(false));
        assert_eq!(known(None, nested(), &ctx), Some(false));
    }

    #[test]
    fn a_condition_that_cannot_be_worked_out_is_unknown() {
        let ctx = PlayerContext {
            completed_quests: vec![0x1001],
            ..Default::default()
        };
        let variable = Value::Ref(0x1001 << 16 | 0x53);
        let status = Value::List(vec![Value::Enum(3)]);
        for (why, fields) in [
            ("no test at all", vec![]),
            (
                "only a negation",
                vec![(known::CND_NEGATE, Value::Bool(true))],
            ),
            (
                "a test nothing reads (cndPerkSId)",
                vec![(0x4000_004f_5b0e_216e, Value::Int(5))],
            ),
            (
                "a known test beside one nothing reads",
                vec![
                    (CND_HAS_CONTACT_ID, Value::Ref(7)),
                    (0x4000_004f_5b0e_216e, Value::Int(5)),
                ],
            ),
            (
                "an achievement",
                vec![(known::CND_ACHIEVEMENT_ID, Value::Ref(5))],
            ),
            (
                "a contact status",
                vec![(CND_CONTACT_STATUS_STATUSES, status)],
            ),
            (
                "a player with no known class",
                vec![(known::CND_NESTED_CONDITIONAL_ID, Value::Ref(2))],
            ),
            (
                "a missing nested record",
                vec![(known::CND_NESTED_CONDITIONAL_ID, Value::Ref(9))],
            ),
            (
                "a record nested in itself",
                vec![(known::CND_NESTED_CONDITIONAL_ID, Value::Ref(1))],
            ),
            (
                "a mission, but not what about it",
                vec![(CND_CONDITIONAL_ID, Value::Ref(0x1001))],
            ),
            (
                "a variable compared with a value left out",
                vec![
                    (CND_GLOBAL_VARIABLE_ID, variable),
                    (CND_GLOBAL_VARIABLE_COMPARISON, Value::Enum(4)),
                ],
            ),
        ] {
            assert_eq!(known(None, fields, &ctx), None, "{why}");
        }
        let both = Value::List(vec![
            Value::Object(vec![field(CND_HAS_CONTACT_ID, Value::Ref(7))]),
            Value::Object(vec![field(known::CND_ACHIEVEMENT_ID, Value::Ref(5))]),
        ]);
        assert_eq!(known(None, vec![(known::CND_CONDITIONS, both)], &ctx), None);
    }
}
