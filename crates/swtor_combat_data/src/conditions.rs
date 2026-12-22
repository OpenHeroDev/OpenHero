//! Live evaluator for decoded `cnd.*` condition trees (`ConditionRecord`).
//!
//! Evaluates class, advanced class, discipline, faction, level, area, summoned
//! companion, equipped/owned items, achievements, abilities, and nested
//! `cndNestedConditionalId` references against a [`PlayerContext`].

use fmt_swtor::gom::known::{ConditionClause, ConditionRecord};
use tor_vfs::Install;

use swtor_world::catalog::PrototypeCatalog;

/// Maximum nesting depth when following `cndNestedConditionalId` references.
const MAX_NESTING_DEPTH: usize = 16;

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
}

impl PlayerContext {
    fn has_item(&self, item_id: u64, equipped_only: bool) -> bool {
        self.equipped_items.contains(&item_id)
            || (!equipped_only && self.inventory_items.contains(&item_id))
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
/// resolve both the root record and any `cndNestedConditionalId` references.
pub fn evaluate_by_id(
    install: &Install,
    catalog: &PrototypeCatalog,
    condition_id: u64,
    ctx: &PlayerContext,
) -> Option<bool> {
    let (_, fields) = catalog.fields_and_name_by_id(install, condition_id).ok()?;
    let root = ConditionRecord::from_fields(&fields);
    Some(evaluate_record(&root, ctx, &mut |nested_id| {
        let (_, nf) = catalog.fields_and_name_by_id(install, nested_id).ok()?;
        Some(ConditionRecord::from_fields(&nf))
    }))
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

fn evaluate_depth(
    record: &ConditionRecord,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<ConditionRecord>,
    depth: usize,
) -> bool {
    // Verified against `client.gom` enum `cndLogicEnum` (`0x4000_0042_9e35_2b10`):
    // 1 (default/omitted) = And, 2 = Or, 3 = Xor.
    let result = if record.clauses.is_empty() {
        true
    } else {
        match record.logic {
            Some(2) => record
                .clauses
                .iter()
                .any(|c| evaluate_clause(c, ctx, resolve_nested, depth)),
            Some(3) => {
                record
                    .clauses
                    .iter()
                    .filter(|c| evaluate_clause(c, ctx, resolve_nested, depth))
                    .count()
                    == 1
            }
            _ => record
                .clauses
                .iter()
                .all(|c| evaluate_clause(c, ctx, resolve_nested, depth)),
        }
    };
    if record.negate { !result } else { result }
}

fn evaluate_clause(
    clause: &ConditionClause,
    ctx: &PlayerContext,
    resolve_nested: &mut impl FnMut(u64) -> Option<ConditionRecord>,
    depth: usize,
) -> bool {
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
    if let Some(nested_id) = clause.nested_conditional_id
        && depth < MAX_NESTING_DEPTH
        && let Some(nested) = resolve_nested(nested_id)
    {
        matched &= evaluate_depth(&nested, ctx, resolve_nested, depth + 1);
    }

    if clause.negate { !matched } else { matched }
}

/// Evaluates a `cndComparison` operator verified against `client.gom`
/// (`0x4000_004e_0c0f_288a`): 1 = NotEqualTo, 2 = LessThan,
/// 3 = LessThanOrEqualTo, 4 = EqualTo, 5 = GreaterThanOrEqualTo,
/// 6 = GreaterThan. Defaults to `>=` when omitted.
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
}
