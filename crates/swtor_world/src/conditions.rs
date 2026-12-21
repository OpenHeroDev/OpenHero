//! Live evaluator for decoded `cnd.*` condition trees (`ConditionRecord`).
//!
//! Evaluates class, advanced class, discipline, faction, level, area, summoned
//! companion, equipped/owned items, achievements, abilities, and nested
//! `cndNestedConditionalId` references against a [`PlayerContext`].

use std::path::Path;

use fmt_swtor::gom::known::{ConditionClause, ConditionRecord};
use tor_vfs::Install;

use crate::catalog::PrototypeCatalog;
use crate::save::{GalaxyCanon, SaveProfile, WorldEvent, WorldEventLog};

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

/// Scope of a story or dialogue world-state condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldEventScope {
    /// Class stories, personal mission completions, titles, and lines asserting
    /// that the current character personally performed an action.
    Personal,
    /// Shared multi-class arcs such as planetary stories and expansions.
    SharedArc,
    /// Ambiguous dialogue or condition line whose scope is unknown.
    Unknown,
}

/// Query describing a world-state outcome to look up in [`WorldStateView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldQuery<'a> {
    pub story_arc: &'a str,
    pub event_id: Option<&'a str>,
    pub step: Option<i64>,
    pub expected_outcome: Option<&'a str>,
    pub scope: WorldEventScope,
}

impl<'a> WorldQuery<'a> {
    /// Creates a query for `story_arc` with the given [`WorldEventScope`].
    pub fn new(story_arc: &'a str, scope: WorldEventScope) -> Self {
        Self {
            story_arc,
            event_id: None,
            step: None,
            expected_outcome: None,
            scope,
        }
    }

    fn matches(&self, ev: &WorldEvent) -> bool {
        ev.story_arc == self.story_arc
            && self.event_id.is_none_or(|id| ev.event_id == id)
            && self.step.is_none_or(|s| ev.step == s)
            && self.expected_outcome.is_none_or(|o| ev.outcome == o)
    }
}

/// Two-view world-state context separating a character's personal records from
/// the shared legacy event log and canonical arc overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorldStateView {
    pub host_char_id: String,
    pub shared_galaxy_opt_in: bool,
    pub personal_log: WorldEventLog,
    pub galaxy_events: WorldEventLog,
    pub galaxy_canon: GalaxyCanon,
}

impl WorldStateView {
    /// Loads a [`WorldStateView`] for `profile` from `settings_dir`.
    pub fn from_settings(settings_dir: &Path, profile: &SaveProfile) -> Self {
        let galaxy_events = WorldEventLog::load(settings_dir);
        let personal_events = galaxy_events
            .events
            .iter()
            .filter(|e| e.actor_char_id == profile.char_id)
            .cloned()
            .collect();
        Self {
            host_char_id: profile.char_id.clone(),
            shared_galaxy_opt_in: profile.shared_galaxy_opt_in,
            personal_log: WorldEventLog {
                schema_version: galaxy_events.schema_version,
                events: personal_events,
            },
            galaxy_events,
            galaxy_canon: GalaxyCanon::load(settings_dir),
        }
    }
}

/// Queries only events attributed to `view.host_char_id`.
pub fn query_personal<'a>(
    view: &'a WorldStateView,
    query: &WorldQuery<'_>,
) -> Option<&'a WorldEvent> {
    view.personal_log
        .events
        .iter()
        .chain(view.galaxy_events.events.iter())
        .filter(|ev| ev.actor_char_id == view.host_char_id && query.matches(ev))
        .max_by_key(|ev| ev.timestamp)
}

/// Queries shared world state when `view.shared_galaxy_opt_in` is true and
/// `query.scope` is [`WorldEventScope::SharedArc`], falling back to
/// [`query_personal`] otherwise (including for [`WorldEventScope::Unknown`]).
pub fn query_galaxy<'a>(
    view: &'a WorldStateView,
    query: &WorldQuery<'_>,
) -> Option<&'a WorldEvent> {
    if !view.shared_galaxy_opt_in || query.scope != WorldEventScope::SharedArc {
        return query_personal(view, query);
    }
    if let Some(canon_actor) = view.galaxy_canon.canon_for(query.story_arc) {
        return view
            .galaxy_events
            .events
            .iter()
            .filter(|ev| ev.actor_char_id == canon_actor && query.matches(ev))
            .max_by_key(|ev| ev.timestamp);
    }
    view.galaxy_events
        .events
        .iter()
        .filter(|ev| query.matches(ev))
        .max_by_key(|ev| ev.timestamp)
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

    #[test]
    fn personal_and_galaxy_queries_respect_isolation_opt_in_and_canon() {
        let mut galaxy_events = WorldEventLog::default();
        galaxy_events.record(WorldEvent {
            event_id: "class_ch1".into(),
            actor_char_id: "alt_a".into(),
            story_arc: "class.sith_warrior".into(),
            step: 4,
            outcome: "light".into(),
            timestamp: 100,
        });
        galaxy_events.record(WorldEvent {
            event_id: "planetary_arc".into(),
            actor_char_id: "alt_a".into(),
            story_arc: "planet.taris".into(),
            step: 2,
            outcome: "saved_colony".into(),
            timestamp: 150,
        });
        galaxy_events.record(WorldEvent {
            event_id: "planetary_arc".into(),
            actor_char_id: "alt_b".into(),
            story_arc: "planet.taris".into(),
            step: 2,
            outcome: "razed_colony".into(),
            timestamp: 200,
        });

        // Host alt_c has no events of their own and has Shared World State OFF.
        let mut view = WorldStateView {
            host_char_id: "alt_c".into(),
            shared_galaxy_opt_in: false,
            personal_log: WorldEventLog::default(),
            galaxy_events,
            galaxy_canon: GalaxyCanon::default(),
        };

        let class_q = WorldQuery::new("class.sith_warrior", WorldEventScope::Personal);
        let taris_q = WorldQuery::new("planet.taris", WorldEventScope::SharedArc);
        let unknown_q = WorldQuery::new("planet.taris", WorldEventScope::Unknown);

        assert!(query_personal(&view, &class_q).is_none());
        assert!(query_personal(&view, &taris_q).is_none());
        assert!(query_galaxy(&view, &taris_q).is_none());

        // Enable Shared World State for alt_c.
        view.shared_galaxy_opt_in = true;
        // Personal and Unknown scopes still stay isolated to alt_c.
        assert!(query_galaxy(&view, &class_q).is_none());
        assert!(query_galaxy(&view, &unknown_q).is_none());
        // SharedArc without canon override returns latest matching event (alt_b).
        assert_eq!(
            query_galaxy(&view, &taris_q).map(|e| e.outcome.as_str()),
            Some("razed_colony")
        );

        // Setting galaxy_canon switches the resolved outcome to alt_a without
        // modifying personal records.
        view.galaxy_canon.set_canon("planet.taris", "alt_a");
        assert_eq!(
            query_galaxy(&view, &taris_q).map(|e| e.outcome.as_str()),
            Some("saved_colony")
        );
        assert!(query_personal(&view, &taris_q).is_none());
    }
}
