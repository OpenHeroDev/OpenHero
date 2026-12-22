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
        self.contact_influence.get(&contact_id).copied().unwrap_or(0)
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

/// Evaluates a `cnd.*` condition object by its GOM id using `catalog` to
/// resolve the root record, any `cndNestedConditionalId` references, and any
/// referenced world-event or quest names.
pub fn evaluate_by_id(
    install: &Install,
    catalog: &PrototypeCatalog,
    condition_id: u64,
    ctx: &PlayerContext,
) -> Option<bool> {
    let (name, fields) = catalog.fields_and_name_by_id(install, condition_id).ok()?;
    Some(evaluate_fields(
        &fields,
        Some(&name),
        ctx,
        &mut |nested_id| {
            let (nn, nf) = catalog.fields_and_name_by_id(install, nested_id).ok()?;
            Some((Some(nn), nf))
        },
        &mut |ref_id| catalog.name_by_id(install, ref_id),
    ))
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
        matched &=
            cid.is_some_and(|id| compare_level(ctx.contact_influence(id), target_inf, influence_op));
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
            .all(|var_id| ctx.quest_variables.get(var_id).copied().unwrap_or(0) != 0);
    }
    if let Some(var_id) = global_var_id {
        let actual = ctx.quest_variables.get(&var_id).copied().unwrap_or(0);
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
            return target_step
                .is_none_or(|t| ctx.quest_step(qid).is_some_and(|s| compare_level(s, t, step_op)));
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
        let mut names = |id: u64| {
            (id == RAKGHOUL_WEV).then(|| "wev.rakghoul_alderaan".to_string())
        };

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
}
