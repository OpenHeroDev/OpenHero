//! Pure, Bevy-free phasing state, declarative `PhaseRule` tables, and the
//! seven-layer visibility resolver shared across spawning, quests, Hydra
//! scripts, and placeable lifecycles.

use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Per-record runtime visibility override written by Hydra commands (`Set Active`,
/// `Activate`, `Spawn`, `Deactivate`, `Despawn`, `Set Visible`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HydraOverride {
    pub visible: bool,
    pub owner: Option<u64>,
    pub set_at_epoch: u64,
    /// The object of the area (`Interactable::id`) whose script switched this
    /// one copy. `None` when a script switched the whole record.
    pub switched_by: Option<u64>,
}

/// The key of one placed copy of `record` in [`PhaseOverlay::hydra_active`].
/// `place` is where the area data puts the copy, in centimetres, so a copy that
/// walks away keeps its key. The key has the form of an object's own key, so
/// `is_object_of` knows it too.
pub fn copy_key(record: &str, place: [i32; 3]) -> String {
    let [x, y, z] = place;
    format!("{record}#{x},{y},{z}")
}

/// Active lifecycle timer for a placeable after interaction (`plcDespawnOnUse`
/// or `plcDisableOnUse`), keyed by `Interactable::id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceableTimer {
    /// Hide the placeable at `hide_at_ms` and optionally respawn it at `respawn_at_ms`.
    Despawn {
        hide_at_ms: u64,
        respawn_at_ms: Option<u64>,
    },
    /// Disable interaction while keeping the mesh visible until `reenable_at_ms`.
    Disable { reenable_at_ms: Option<u64> },
}

/// Pure, Bevy-free per-area phasing overlay state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhaseOverlay {
    pub area_id: String,
    pub hydra_active: HashMap<String, HydraOverride>,
    pub hydra_dyn_piece: HashMap<(String, String), bool>,
    pub placeable_states: HashMap<String, String>,
    pub despawned_placeables: HashMap<u64, PlaceableTimer>,
    pub active_world_events: HashSet<String>,
    pub companions_hidden: bool,
    /// The spawners and encounters of the area that are not there when it opens.
    /// They do not start by themselves, and only a script's "Set Active" brings
    /// them, if anything does. A mission that names one still decides about it
    /// first.
    pub dormant: HashSet<String>,
    pub dirty_epoch: u64,
}

impl PhaseOverlay {
    /// Creates an empty overlay with no active overrides or world events.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all per-area maps on area switch while preserving session-wide
    /// `active_world_events`.
    pub fn clear_area(&mut self, new_area_id: impl Into<String>) {
        self.area_id = new_area_id.into();
        self.hydra_active.clear();
        self.hydra_dyn_piece.clear();
        self.placeable_states.clear();
        self.despawned_placeables.clear();
        self.companions_hidden = false;
        self.dormant.clear();
        self.dirty_epoch += 1;
    }

    /// Replaces the area's dormant spawners.
    pub fn set_dormant(&mut self, dormant: HashSet<String>) {
        if self.dormant != dormant {
            self.dormant = dormant;
            self.dirty_epoch += 1;
        }
    }

    /// Records or updates a Hydra visibility override for `record`.
    pub fn set_hydra_active(
        &mut self,
        record: impl Into<String>,
        visible: bool,
        owner: Option<u64>,
    ) {
        self.dirty_epoch += 1;
        let epoch = self.dirty_epoch;
        let record = record.into();
        // An override of the whole record replaces those of its single copies.
        self.hydra_active
            .retain(|known, _| !crate::placeables::rules::is_object_of(known, &record));
        self.hydra_active.insert(
            record,
            HydraOverride {
                visible,
                owner,
                set_at_epoch: epoch,
                switched_by: None,
            },
        );
    }

    /// Records an override for one placed copy of a record. `key` comes from
    /// [`copy_key`] or from an object's own key. `switched_by` is the object
    /// whose script asked for it.
    pub fn set_hydra_copy_active(
        &mut self,
        key: impl Into<String>,
        visible: bool,
        owner: Option<u64>,
        switched_by: Option<u64>,
    ) {
        self.dirty_epoch += 1;
        self.hydra_active.insert(
            key.into(),
            HydraOverride {
                visible,
                owner,
                set_at_epoch: self.dirty_epoch,
                switched_by,
            },
        );
    }

    /// Removes the overrides of the single copies that the object `id`
    /// switched. An object that comes back unused brings them back with it.
    pub fn clear_copies_switched_by(&mut self, id: u64) {
        let before = self.hydra_active.len();
        self.hydra_active
            .retain(|_, known| known.switched_by != Some(id));
        if self.hydra_active.len() != before {
            self.dirty_epoch += 1;
        }
    }

    /// Removes `hydra_active` entries only for the named `records`, leaving
    /// unrelated Hydra overrides intact across quest step transitions.
    pub fn clear_hydra_for_records<'a>(&mut self, records: impl IntoIterator<Item = &'a str>) {
        let mut removed = false;
        for record in records {
            let before = self.hydra_active.len();
            self.hydra_active.retain(|known, _| {
                known != record && !crate::placeables::rules::is_object_of(known, record)
            });
            removed |= self.hydra_active.len() != before;
        }
        if removed {
            self.dirty_epoch += 1;
        }
    }

    /// Records a per-piece visibility override for a dynamic placeable.
    pub fn set_hydra_dyn_piece(
        &mut self,
        placeable_key: impl Into<String>,
        piece_name: impl Into<String>,
        visible: bool,
    ) {
        self.hydra_dyn_piece
            .insert((placeable_key.into(), piece_name.into()), visible);
        self.dirty_epoch += 1;
    }

    /// Updates the current `dyn.*` state name for `placeable_key`.
    pub fn set_placeable_state(
        &mut self,
        placeable_key: impl Into<String>,
        state: impl Into<String>,
    ) {
        let key = placeable_key.into();
        // A state given to a whole record replaces those of its single objects.
        self.placeable_states
            .retain(|known, _| !crate::placeables::rules::is_object_of(known, &key));
        self.placeable_states.insert(key, state.into());
        self.dirty_epoch += 1;
    }

    /// Resets Hydra overrides, `dyn.*` state, and piece overrides for `placeable_key`.
    pub fn reset_placeable(&mut self, placeable_key: &str) {
        self.hydra_active.retain(|known, _| {
            known != placeable_key && !crate::placeables::rules::is_object_of(known, placeable_key)
        });
        self.placeable_states.remove(placeable_key);
        self.placeable_states
            .retain(|known, _| !crate::placeables::rules::is_object_of(known, placeable_key));
        self.hydra_dyn_piece
            .retain(|(key, _), _| key != placeable_key);
        self.dirty_epoch += 1;
    }

    /// Sets the global companion-hiding flag from `Set All Companions Status to Hidden`.
    pub fn set_companions_hidden(&mut self, hidden: bool) {
        if self.companions_hidden != hidden {
            self.companions_hidden = hidden;
            self.dirty_epoch += 1;
        }
    }

    /// Activates a dynamic world-event tag and bumps `dirty_epoch`.
    pub fn start_world_event(&mut self, tag: impl Into<String>) {
        if self.active_world_events.insert(tag.into()) {
            self.dirty_epoch += 1;
        }
    }

    /// Deactivates a dynamic world-event tag and bumps `dirty_epoch`.
    pub fn stop_world_event(&mut self, tag: &str) {
        if self.active_world_events.remove(tag) {
            self.dirty_epoch += 1;
        }
    }

    /// Seeds `active_world_events` from a comma-separated string such as
    /// `OPENHERO_EVENTS`.
    pub fn seed_world_events(&mut self, raw: &str) {
        let mut changed = false;
        for part in raw.split(',') {
            let tag = part.trim();
            if !tag.is_empty() && self.active_world_events.insert(tag.to_string()) {
                changed = true;
            }
        }
        if changed {
            self.dirty_epoch += 1;
        }
    }
}

/// One declarative visibility rule loaded from `data/quests/phases.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseRule {
    pub area_id: String,
    pub record_pattern: String,
    pub required_class: Option<String>,
    pub required_contact: Option<String>,
    pub quest_name: Option<String>,
    pub min_step: Option<i64>,
    pub max_step: Option<i64>,
    pub visible_when_matched: bool,
}

impl PhaseRule {
    /// Returns `true` if `area_id` and `record` match this rule's target pattern.
    pub fn targets(&self, area_id: &str, record: &str) -> bool {
        wildcard_match(&self.area_id, area_id) && wildcard_match(&self.record_pattern, record)
    }

    /// Returns `true` if all specified class, contact, and quest-step
    /// requirements are satisfied.
    pub fn requirements_met(
        &self,
        player_class: Option<&str>,
        unlocked_contacts: &[String],
        quest_steps: &[(&str, i64)],
    ) -> bool {
        if let Some(req_class) = self.required_class.as_deref()
            && !player_class.is_some_and(|c| c.eq_ignore_ascii_case(req_class))
        {
            return false;
        }

        if let Some(req_contact) = self.required_contact.as_deref()
            && !unlocked_contacts
                .iter()
                .any(|c| contact_matches(c, req_contact))
        {
            return false;
        }

        if self.quest_name.is_some() || self.min_step.is_some() || self.max_step.is_some() {
            let matching_step = quest_steps.iter().find_map(|&(qname, step)| {
                let name_ok = self
                    .quest_name
                    .as_deref()
                    .is_none_or(|pat| wildcard_match(pat, qname));
                name_ok.then_some(step)
            });
            let Some(step) = matching_step else {
                return false;
            };
            if let Some(min) = self.min_step
                && step < min
            {
                return false;
            }
            if let Some(max) = self.max_step
                && step > max
            {
                return false;
            }
        }

        true
    }
}

/// One rule of `data/quests/phases.txt` that names the state a placeable is in
/// while the rule's conditions hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateRule {
    /// Which record, and when. Its `visible_when_matched` means nothing here.
    pub when: PhaseRule,
    /// The state of the record's `dyn.` model.
    pub state: String,
}

/// Collection of [`PhaseRule`] entries parsed from `data/quests/phases.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhaseRuleTable {
    pub rules: Vec<PhaseRule>,
    /// The rules that name a placeable's state. They never show or hide the
    /// placeable's spawner.
    pub states: Vec<StateRule>,
}

impl PhaseRuleTable {
    /// Loads rules from `path`, returning an empty table if the file is missing.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(_) => Self::default(),
        }
    }

    /// Parses pipe-delimited `PhaseRule` lines from `text`.
    ///
    /// Format:
    /// `area_id | record_pattern | required_class | required_contact | quest_name | min_step | max_step | visible_when_matched`
    ///
    /// The last column can also be `state:` and the name of a state, which
    /// makes the line a [`StateRule`].
    pub fn parse(text: &str) -> Self {
        let mut rules = Vec::new();
        let mut states = Vec::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split('|').map(str::trim).collect();
            if parts.len() < 8 {
                continue;
            }
            let state = parts[7]
                .split_once(':')
                .filter(|(kind, _)| kind.trim().eq_ignore_ascii_case("state"))
                .map(|(_, name)| name.trim());
            let visible_when_matched = match parts[7].to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "show" => true,
                "false" | "0" | "no" | "hide" => false,
                _ if state.is_some_and(|name| !name.is_empty()) => true,
                _ => continue,
            };
            let min_step = parse_opt_i64(parts[5]);
            let max_step = parse_opt_i64(parts[6]);
            if (parts[5] != "*" && parts[5] != "-" && !parts[5].is_empty() && min_step.is_none())
                || (parts[6] != "*"
                    && parts[6] != "-"
                    && !parts[6].is_empty()
                    && max_step.is_none())
            {
                continue;
            }
            let rule = PhaseRule {
                area_id: parts[0].to_string(),
                record_pattern: parts[1].to_string(),
                required_class: parse_opt_str(parts[2]),
                required_contact: parse_opt_str(parts[3]),
                quest_name: parse_opt_str(parts[4]),
                min_step,
                max_step,
                visible_when_matched,
            };
            match state {
                Some(state) => states.push(StateRule {
                    when: rule,
                    state: state.to_string(),
                }),
                None => rules.push(rule),
            }
        }
        Self { rules, states }
    }

    /// The state the first matching [`StateRule`] puts `record` in. `None` when
    /// no rule applies.
    pub fn state_of(
        &self,
        area_id: &str,
        record: &str,
        player_class: Option<&str>,
        unlocked_contacts: &[String],
        quest_steps: &[(&str, i64)],
    ) -> Option<&str> {
        self.states
            .iter()
            .find(|rule| {
                rule.when.targets(area_id, record)
                    && rule
                        .when
                        .requirements_met(player_class, unlocked_contacts, quest_steps)
            })
            .map(|rule| rule.state.as_str())
    }

    /// Evaluates Layer 3 rules for `(area_id, record)`.
    ///
    /// - Any matching `visible_when_matched == false` rule whose requirements are
    ///   met hides the record (`Some(false)`).
    /// - If one or more `visible_when_matched == true` rules target `(area_id, record)`,
    ///   the record is shown (`Some(true)`) if any of them has its requirements met,
    ///   and hidden (`Some(false)`) otherwise.
    /// - Returns `None` when no rule targets `(area_id, record)`.
    pub fn evaluate(
        &self,
        area_id: &str,
        record: &str,
        player_class: Option<&str>,
        unlocked_contacts: &[String],
        quest_steps: &[(&str, i64)],
    ) -> Option<bool> {
        let mut has_allow_rule = false;
        let mut allow_matched = false;

        for rule in &self.rules {
            if !rule.targets(area_id, record) {
                continue;
            }
            let met = rule.requirements_met(player_class, unlocked_contacts, quest_steps);
            if !rule.visible_when_matched {
                if met {
                    return Some(false);
                }
            } else {
                has_allow_rule = true;
                if met {
                    allow_matched = true;
                }
            }
        }

        if has_allow_rule {
            Some(allow_matched)
        } else {
            None
        }
    }
}

/// Inputs required by [`resolve_visibility`] to evaluate all seven visibility
/// precedence layers for a single spawner, NPC, or placeable.
#[derive(Debug, Clone, Default)]
pub struct VisibilityInput<'a> {
    pub area_id: &'a str,
    pub record: &'a str,
    pub is_companion_spawner: bool,
    pub is_invisible_appearance: bool,
    pub is_event_content: bool,
    pub event_tags: &'a [&'a str],
    pub client_condition_result: Option<bool>,
    pub player_class: Option<&'a str>,
    pub unlocked_contacts: &'a [String],
    pub quest_steps: &'a [(&'a str, i64)],
    pub missions_phase: Option<bool>,
    pub mission_dyn_state: Option<&'a str>,
    pub default_visible: bool,
    pub interactable_id: Option<u64>,
    /// Where the area data puts this copy of the record, in centimetres
    /// ([`copy_key`]). `None` when only the record is known.
    pub place: Option<[i32; 3]>,
    pub now_ms: u64,
    pub always_visible: bool,
    pub default_dyn_state: Option<&'a str>,
    pub dyn_usable: Option<bool>,
    pub blocks_collision: bool,
}

/// Authoritative visibility, interaction, collision, and `dyn.*` state output
/// produced by [`resolve_visibility`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibilityDecision {
    pub visible: bool,
    pub usable: bool,
    pub blocks_collision: bool,
    pub dyn_state: Option<String>,
}

/// What the missions say of one placeable. `own` is their answer for its own
/// record, and `phase` gives their answer for any other name. `spawned_by`
/// holds the names of each spawner that places it
/// ([`crate::placeables::spawner_names`]). Hidden wins between a spawner, its
/// encounter and the record. Several spawners can place the same record on one
/// spot, and then one that shows it is enough. `None` when no mission names it.
pub fn placeable_phase(
    own: Option<bool>,
    spawned_by: &[Vec<String>],
    phase: impl Fn(&str) -> Option<bool>,
) -> Option<bool> {
    let mut spawners: Option<bool> = None;
    let mut unnamed = false;
    for names in spawned_by {
        let answers: Vec<bool> = names.iter().filter_map(|name| phase(name)).collect();
        if answers.is_empty() {
            unnamed = true;
        } else {
            let shown = answers.iter().all(|shown| *shown);
            spawners = Some(spawners.unwrap_or(false) || shown);
        }
    }
    // A spawner no mission names goes on placing it.
    if unnamed && spawners == Some(false) {
        spawners = None;
    }
    match (own, spawners) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), _) | (_, Some(true)) => Some(true),
        _ => None,
    }
}

/// Resolves entity visibility and placeable state using the exact seven-layer
/// precedence order:
///
/// 1. Hard gate: `nppIsInvisibleAppearance`
/// 2. Hard gate: world-event gating (`active_world_events`)
/// 3. Layer 1: Hydra runtime overrides (`companions_hidden` and `hydra_active`)
/// 4. Layer 2: `spnClientVisibilityConditionalId` veto (`Some(false)` hides; `Some(true)`/`None` falls through)
/// 5. Layer 3: Declarative `PhaseRule` (`data/quests/phases.txt`)
/// 6. Layer 4: Mission step phasing (`Missions::phase`)
/// 7. Layer 5: Spawner/placeable default (`always_visible || default_visible`).
///    A dormant spawner ([`PhaseOverlay::dormant`]) is hidden by default.
///
/// A placeable's state comes from a script first, then from the missions, then
/// from a [`StateRule`], and last from the state its record starts in.
pub fn resolve_visibility(
    input: &VisibilityInput<'_>,
    overlay: &PhaseOverlay,
    rules: &PhaseRuleTable,
) -> VisibilityDecision {
    let dyn_state = crate::placeables::rules::object_state(
        &overlay.placeable_states,
        input.record,
        input.interactable_id,
    )
    .cloned()
    .or_else(|| input.mission_dyn_state.map(str::to_string))
    .or_else(|| {
        rules
            .state_of(
                input.area_id,
                input.record,
                input.player_class,
                input.unlocked_contacts,
                input.quest_steps,
            )
            .map(str::to_string)
    })
    .or_else(|| input.default_dyn_state.map(str::to_string));

    // Hard gate 0: invisible utility appearance.
    if input.is_invisible_appearance {
        return VisibilityDecision {
            visible: false,
            usable: false,
            blocks_collision: false,
            dyn_state,
        };
    }

    // Hard gate 1: world-event content requires a matching active event tag.
    if input.is_event_content && !world_event_matches(input, overlay) {
        return VisibilityDecision {
            visible: false,
            usable: false,
            blocks_collision: false,
            dyn_state,
        };
    }

    // Layer 1: Hydra runtime override and companions_hidden.
    let layer1 = if overlay.companions_hidden && input.is_companion_spawner {
        Some(false)
    } else {
        copy_override(input, overlay)
            .or_else(|| overlay.hydra_active.get(input.record))
            .map(|ov| ov.visible)
    };

    // Layer 2: spnClientVisibilityConditionalId veto gate.
    let layer2 = match input.client_condition_result {
        Some(false) => Some(false),
        Some(true) | None => None,
    };

    // Layer 3: Declarative PhaseRule table.
    let layer3 = lazy_layer3(layer1, layer2, || {
        rules.evaluate(
            input.area_id,
            input.record,
            input.player_class,
            input.unlocked_contacts,
            input.quest_steps,
        )
    });

    // Layer 4: Missions::phase.
    let layer4 = input.missions_phase;

    // Layer 5: Default.
    let layer5 =
        input.always_visible || (input.default_visible && !overlay.dormant.contains(input.record));

    let mut visible = layer1.or(layer2).or(layer3).or(layer4).unwrap_or(layer5);

    let mut usable = visible && input.dyn_usable.unwrap_or(true);

    // Apply PlaceableTimer lifecycle overrides if an interactable timer is active.
    if let Some(id) = input.interactable_id
        && let Some(timer) = overlay.despawned_placeables.get(&id)
    {
        match *timer {
            PlaceableTimer::Despawn {
                hide_at_ms,
                respawn_at_ms,
            } => {
                if input.now_ms >= hide_at_ms
                    && respawn_at_ms.is_none_or(|respawn| input.now_ms < respawn)
                {
                    visible = false;
                    usable = false;
                }
            }
            PlaceableTimer::Disable { reenable_at_ms } => {
                if reenable_at_ms.is_none_or(|reenable| input.now_ms < reenable) {
                    usable = false;
                }
            }
        }
    }

    VisibilityDecision {
        visible,
        usable,
        blocks_collision: visible && input.blocks_collision,
        dyn_state,
    }
}

/// The override a script gave this one copy of the record. It is always newer
/// than the record's own, which would have replaced it.
fn copy_override<'a>(
    input: &VisibilityInput<'_>,
    overlay: &'a PhaseOverlay,
) -> Option<&'a HydraOverride> {
    let by_place = input
        .place
        .and_then(|place| overlay.hydra_active.get(&copy_key(input.record, place)));
    by_place.or_else(|| {
        let key = crate::placeables::rules::object_key(input.record, input.interactable_id?);
        overlay.hydra_active.get(&key)
    })
}

fn lazy_layer3(
    layer1: Option<bool>,
    layer2: Option<bool>,
    eval: impl FnOnce() -> Option<bool>,
) -> Option<bool> {
    if layer1.is_some() || layer2.is_some() {
        None
    } else {
        eval()
    }
}

fn world_event_matches(input: &VisibilityInput<'_>, overlay: &PhaseOverlay) -> bool {
    if overlay
        .active_world_events
        .iter()
        .any(|t| t.eq_ignore_ascii_case("all"))
    {
        return true;
    }
    if !input.event_tags.is_empty() {
        return input.event_tags.iter().any(|tag| {
            overlay
                .active_world_events
                .iter()
                .any(|active| active.eq_ignore_ascii_case(tag))
        });
    }
    let rec_lower = input.record.to_ascii_lowercase();
    overlay.active_world_events.iter().any(|active| {
        let tag = active.to_ascii_lowercase();
        !tag.is_empty() && rec_lower.contains(&tag)
    })
}

fn contact_matches(unlocked: &str, required: &str) -> bool {
    if unlocked.eq_ignore_ascii_case(required) {
        return true;
    }
    let unlocked_lower = unlocked.to_ascii_lowercase();
    let req_lower = required.to_ascii_lowercase();
    unlocked_lower
        .rsplit('.')
        .next()
        .is_some_and(|stem| stem == req_lower)
}

fn parse_opt_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "*"
        || trimmed == "-"
        || trimmed.eq_ignore_ascii_case("none")
    {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parse_opt_i64(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "*" || trimmed == "-" {
        None
    } else {
        trimmed.parse::<i64>().ok()
    }
}

/// Glob-style wildcard matcher supporting `*` anywhere in `pattern`.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if !pattern.contains('*') {
        return pattern == text;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = text;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            let Some(stripped) = rest.strip_prefix(part) else {
                return false;
            };
            rest = stripped;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(pos) = rest.find(part) else {
                return false;
            };
            rest = &rest[pos + part.len()..];
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A boarding party waits until its script brings it, unless a mission
    /// already shows it.
    #[test]
    fn a_dormant_spawner_waits_for_its_script() {
        const PARTY: &str = "enc.test.boarders";
        let shown = |overlay: &PhaseOverlay, record, missions_phase| {
            let input = VisibilityInput {
                record,
                missions_phase,
                default_visible: true,
                ..Default::default()
            };
            resolve_visibility(&input, overlay, &PhaseRuleTable::default()).visible
        };
        let mut overlay = PhaseOverlay::new();
        assert!(shown(&overlay, PARTY, None));
        let epoch = overlay.dirty_epoch;
        overlay.set_dormant(HashSet::from([PARTY.to_string()]));
        assert!(overlay.dirty_epoch > epoch);
        assert!(!shown(&overlay, PARTY, None));
        assert!(shown(&overlay, "enc.test.crew", None));
        assert!(shown(&overlay, PARTY, Some(true)));
        overlay.set_hydra_active(PARTY, true, None);
        assert!(shown(&overlay, PARTY, None));
        // Without the script's order it waits again.
        overlay.clear_hydra_for_records([PARTY]);
        assert!(!shown(&overlay, PARTY, None));
        overlay.clear_area("elsewhere");
        assert!(shown(&overlay, PARTY, None));
    }

    /// The bridge's force field: a mission names its spawner, not its record.
    #[test]
    fn a_placeable_goes_by_its_spawner_and_its_encounter() {
        let phase = |name: &str| match name {
            "spn.gate" => Some(false),
            "enc.shown" => Some(true),
            _ => None,
        };
        let by = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let gate = by(&["spn.gate"]);
        let shown = by(&["enc.shown"]);
        let unnamed = by(&["spn.crate"]);
        let ask = |own, spawners: &[Vec<String>]| placeable_phase(own, spawners, phase);
        assert_eq!(ask(None, &[gate.clone()]), Some(false));
        assert_eq!(ask(None, &[shown.clone()]), Some(true));
        // Hidden wins between a spawner and its encounter, and over the record.
        assert_eq!(ask(None, &[by(&["spn.gate", "enc.shown"])]), Some(false));
        assert_eq!(ask(Some(true), &[gate.clone()]), Some(false));
        assert_eq!(ask(Some(false), &[shown.clone()]), Some(false));
        // Two spawners on one spot: one that shows it is enough.
        assert_eq!(ask(None, &[gate.clone(), shown]), Some(true));
        assert_eq!(ask(None, &[gate, unnamed.clone()]), None);
        // No mission names it, so nothing changes.
        assert_eq!(ask(None, &[unnamed]), None);
        assert_eq!(ask(Some(true), &[]), Some(true));
    }

    /// A cage's script switches off the one captive that stands in it.
    #[test]
    fn an_override_of_one_copy_leaves_the_others_shown() {
        const CAPTIVE: &str = "spn.test.captive";
        let shown = |overlay: &PhaseOverlay, place| {
            let input = VisibilityInput {
                record: CAPTIVE,
                place: Some(place),
                default_visible: true,
                ..Default::default()
            };
            resolve_visibility(&input, overlay, &PhaseRuleTable::default()).visible
        };
        let (first, second) = ([100, 0, -200], [900, 0, -200]);
        let mut overlay = PhaseOverlay::new();
        overlay.set_hydra_copy_active(copy_key(CAPTIVE, first), false, None, Some(7));
        assert!(!shown(&overlay, first));
        assert!(shown(&overlay, second));

        // The second cage's captive does not bring the first one back.
        overlay.set_hydra_copy_active(copy_key(CAPTIVE, second), false, None, Some(8));
        assert!(!shown(&overlay, first) && !shown(&overlay, second));

        // The first cage closes again, and its captive is back in it.
        overlay.clear_copies_switched_by(7);
        assert!(shown(&overlay, first) && !shown(&overlay, second));

        // A script that means the whole record reaches every copy.
        overlay.set_hydra_active(CAPTIVE, true, None);
        assert!(shown(&overlay, first) && shown(&overlay, second));
        overlay.set_hydra_active(CAPTIVE, false, None);
        assert!(!shown(&overlay, first) && !shown(&overlay, second));

        // A mission step that names the record clears its copies as well.
        overlay.set_hydra_copy_active(copy_key(CAPTIVE, first), false, None, Some(7));
        overlay.clear_hydra_for_records([CAPTIVE]);
        assert!(overlay.hydra_active.is_empty());
    }

    const SAMPLE_RULES: &str = "\
# Ship companion rules
spc_ps_jedi_knight | spn.location.ship.jedi_knight.kira_carsen | jedi_knight | kira_carsen | * | * | * | true
spc_ps_jedi_knight | spn.location.ship.jedi_knight.lord_scourge | jedi_knight | lord_scourge | * | * | * | true
spc_ps_jedi_knight | spn.location.ship.generic.hk_51_rep | * | hk_51_rep | * | * | * | true
spc_ps_jedi_knight | spn.location.ship.generic.fen_zeil | * | fen_zeil | * | * | * | true
tython | spn.location.tython.* | * | * | qst.location.tython.the_forge | 2 | 4 | false
";

    #[test]
    fn parses_phase_rule_table_and_evaluates_bounds() {
        let table = PhaseRuleTable::parse(SAMPLE_RULES);
        assert_eq!(table.rules.len(), 5);

        let empty_contacts: Vec<String> = Vec::new();
        let kira_contacts = vec!["nco.companion.kira_carsen".to_string()];

        // Unrecruited Kira is hidden on Jedi Knight ship.
        assert_eq!(
            table.evaluate(
                "spc_ps_jedi_knight",
                "spn.location.ship.jedi_knight.kira_carsen",
                Some("jedi_knight"),
                &empty_contacts,
                &[],
            ),
            Some(false)
        );

        // Unlocked Kira is visible for Jedi Knight, but hidden for Sith Warrior.
        assert_eq!(
            table.evaluate(
                "spc_ps_jedi_knight",
                "spn.location.ship.jedi_knight.kira_carsen",
                Some("jedi_knight"),
                &kira_contacts,
                &[],
            ),
            Some(true)
        );
        assert_eq!(
            table.evaluate(
                "spc_ps_jedi_knight",
                "spn.location.ship.jedi_knight.kira_carsen",
                Some("sith_warrior"),
                &kira_contacts,
                &[],
            ),
            Some(false)
        );

        // Step bounds on hide rule: hidden at steps 2..=4, unaffected at step 1 or 5.
        assert_eq!(
            table.evaluate(
                "tython",
                "spn.location.tython.orgus_din",
                None,
                &empty_contacts,
                &[("qst.location.tython.the_forge", 3)],
            ),
            Some(false)
        );
        assert_eq!(
            table.evaluate(
                "tython",
                "spn.location.tython.orgus_din",
                None,
                &empty_contacts,
                &[("qst.location.tython.the_forge", 5)],
            ),
            None
        );
    }

    #[test]
    fn wildcard_matching_handles_prefix_suffix_infix_and_star() {
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("spn.location.*", "spn.location.ship.kira"));
        assert!(wildcard_match(
            "*.kira_carsen",
            "spn.location.ship.kira_carsen"
        ));
        assert!(wildcard_match(
            "spn.*.kira_carsen",
            "spn.location.ship.jedi_knight.kira_carsen"
        ));
        assert!(!wildcard_match(
            "spn.*.kira_carsen",
            "spn.location.ship.jedi_knight.lord_scourge"
        ));
    }

    #[test]
    fn enforces_all_seven_precedence_layers() {
        let rules = PhaseRuleTable::parse(
            "spc_ps_jedi_knight | spn.location.ship.jedi_knight.kira_carsen | jedi_knight | kira_carsen | * | * | * | true",
        );
        let mut overlay = PhaseOverlay::new();

        // Layer 5: default_visible = true when no higher layer applies.
        let base_input = VisibilityInput {
            area_id: "tython",
            record: "spn.ambient.padawan",
            default_visible: true,
            blocks_collision: true,
            ..Default::default()
        };
        let d5 = resolve_visibility(&base_input, &overlay, &rules);
        assert!(d5.visible && d5.usable && d5.blocks_collision);

        // Layer 4: Missions::phase overrides default.
        let mut l4_input = base_input.clone();
        l4_input.missions_phase = Some(false);
        assert!(!resolve_visibility(&l4_input, &overlay, &rules).visible);

        // Layer 3: PhaseRule overrides Layer 4 (Kira unlocked -> Some(true)).
        let kira = vec!["kira_carsen".to_string()];
        let l3_input = VisibilityInput {
            area_id: "spc_ps_jedi_knight",
            record: "spn.location.ship.jedi_knight.kira_carsen",
            is_companion_spawner: true,
            player_class: Some("jedi_knight"),
            unlocked_contacts: &kira,
            missions_phase: Some(false),
            default_visible: true,
            ..Default::default()
        };
        assert!(resolve_visibility(&l3_input, &overlay, &rules).visible);

        // Layer 2: spnClientVisibilityConditionalId = Some(false) vetoes Layer 3,
        // while Some(true) falls through to Layer 3.
        let mut l2_veto = l3_input.clone();
        l2_veto.client_condition_result = Some(false);
        assert!(!resolve_visibility(&l2_veto, &overlay, &rules).visible);

        let mut l2_pass = l3_input.clone();
        l2_pass.unlocked_contacts = &[];
        l2_pass.client_condition_result = Some(true);
        // Falls through to Layer 3, where Kira is locked -> hidden.
        assert!(!resolve_visibility(&l2_pass, &overlay, &rules).visible);

        // Layer 1: Hydra override overrides Layer 2 veto and Layer 3, and
        // companions_hidden hides companion spawners.
        overlay.set_hydra_active("spn.location.ship.jedi_knight.kira_carsen", true, Some(42));
        assert!(resolve_visibility(&l2_veto, &overlay, &rules).visible);

        overlay.set_companions_hidden(true);
        assert!(!resolve_visibility(&l2_veto, &overlay, &rules).visible);
        overlay.set_companions_hidden(false);

        // Hard gate 1: World-event gate overrides Hydra override.
        let mut event_input = l2_veto.clone();
        event_input.is_event_content = true;
        event_input.event_tags = &["Rakghoul_Alderaan"];
        assert!(!resolve_visibility(&event_input, &overlay, &rules).visible);
        overlay.start_world_event("Rakghoul_Alderaan");
        assert!(resolve_visibility(&event_input, &overlay, &rules).visible);

        // Hard gate 0: nppIsInvisibleAppearance always forces hidden.
        let mut invis_input = event_input.clone();
        invis_input.is_invisible_appearance = true;
        assert!(!resolve_visibility(&invis_input, &overlay, &rules).visible);
    }

    #[test]
    fn targeted_hydra_invalidation_and_placeable_timers() {
        let rules = PhaseRuleTable::default();
        let mut overlay = PhaseOverlay::new();
        overlay.set_hydra_active("spn.wave_1", true, None);
        overlay.set_hydra_active("spn.quest_npc", false, None);
        overlay.start_world_event("Gree_Ilum");

        // Targeted clear removes only named records.
        overlay.clear_hydra_for_records(["spn.quest_npc"]);
        assert!(overlay.hydra_active.contains_key("spn.wave_1"));
        assert!(!overlay.hydra_active.contains_key("spn.quest_npc"));

        // Area switch clears per-area maps but preserves active_world_events.
        overlay.clear_area("korriban");
        assert!(overlay.hydra_active.is_empty());
        assert!(overlay.active_world_events.contains("Gree_Ilum"));

        // PlaceableTimer Despawn and Disable behavior.
        overlay.despawned_placeables.insert(
            100,
            PlaceableTimer::Despawn {
                hide_at_ms: 1000,
                respawn_at_ms: Some(5000),
            },
        );
        overlay.despawned_placeables.insert(
            200,
            PlaceableTimer::Disable {
                reenable_at_ms: Some(3000),
            },
        );

        let mut plc = VisibilityInput {
            area_id: "korriban",
            record: "plc.console",
            default_visible: true,
            blocks_collision: true,
            interactable_id: Some(100),
            now_ms: 1500,
            ..Default::default()
        };
        let d_despawned = resolve_visibility(&plc, &overlay, &rules);
        assert!(!d_despawned.visible && !d_despawned.usable && !d_despawned.blocks_collision);

        plc.now_ms = 5500;
        let d_respawned = resolve_visibility(&plc, &overlay, &rules);
        assert!(d_respawned.visible && d_respawned.usable && d_respawned.blocks_collision);

        plc.interactable_id = Some(200);
        plc.now_ms = 2000;
        let d_disabled = resolve_visibility(&plc, &overlay, &rules);
        assert!(d_disabled.visible && !d_disabled.usable && d_disabled.blocks_collision);
    }

    /// The cruiser outside the bridge of the Esseles is there until the player
    /// plots the ship's course, and its record starts it in `Departed`.
    #[test]
    fn the_cruiser_stands_outside_the_bridge_until_the_course_is_plotted() {
        const RECORD: &str =
            "plc.location.flashpoint.republic.act_one.capital.event.rep_bridge.emperors_glory";
        const MISSION: &str =
            "qst.location.flashpoint.republic.act_one.capital.republic_transition_arc";
        let table = PhaseRuleTable::parse(include_str!("../../../data/quests/phases.txt"));
        let state = |steps: &[(&str, i64)], overlay: &PhaseOverlay| {
            let input = VisibilityInput {
                area_id: "4611686033507370314",
                record: RECORD,
                quest_steps: steps,
                missions_phase: Some(true),
                default_visible: true,
                default_dyn_state: Some("Departed"),
                ..Default::default()
            };
            let decision = resolve_visibility(&input, overlay, &table);
            assert!(decision.visible, "a state rule leaves the spawner alone");
            decision.dyn_state.unwrap()
        };
        let mut overlay = PhaseOverlay::new();
        // On arrival, on the way through the ship, and on the last step before
        // the course is plotted.
        for step in [1003, 2003, 4014] {
            assert_eq!(state(&[(MISSION, step)], &overlay), "Arrived", "{step}");
        }
        // From the step whose script sends it away, and once all is done. A
        // save loaded there finds it gone without the script.
        for step in [4015, 5001, i64::MAX] {
            assert_eq!(state(&[(MISSION, step)], &overlay), "Departed", "{step}");
        }
        assert_eq!(state(&[], &overlay), "Departed", "without the mission");
        // A script's state counts before the rule.
        overlay.set_placeable_state(RECORD, "Departed");
        assert_eq!(state(&[(MISSION, 4014)], &overlay), "Departed");
    }

    /// The ship at the Black Talon's window goes on step 3 of either ending.
    #[test]
    fn the_ship_at_the_black_talon_s_window_goes_in_both_endings() {
        let table = PhaseRuleTable::parse(include_str!("../../../data/quests/phases.txt"));
        let state = |step: i64| {
            table.state_of(
                "4611686027378771320",
                "plc.location.flashpoint.imperial.act_one.capital.event.bridge.brentaal_star",
                None,
                &[],
                &[(
                    "qst.location.flashpoint.imperial.act_one.capital.imperial_transition_arc",
                    step,
                )],
            )
        };
        for step in [1003, 2002, 4008, 5002, 6002] {
            assert_eq!(state(step), Some("Arrived"), "{step}");
        }
        for step in [5003, 5004, 6003, 6004, i64::MAX] {
            assert_eq!(state(step), None, "{step}");
        }
        // These two ships are the only exceptions of their kind.
        assert_eq!(table.states.len(), 3);
    }

    #[test]
    fn a_state_rule_needs_a_state() {
        let line = |last: &str| format!("a | plc.x | * | * | * | * | * | {last}");
        let named = PhaseRuleTable::parse(&line("state: Arrived"));
        assert!(named.rules.is_empty());
        assert_eq!(
            named.state_of("a", "plc.x", None, &[], &[]),
            Some("Arrived")
        );
        assert_eq!(named.state_of("b", "plc.x", None, &[], &[]), None);
        assert_eq!(named.evaluate("a", "plc.x", None, &[], &[]), None);
        for empty in ["state:", "state", "Arrived"] {
            assert_eq!(PhaseRuleTable::parse(&line(empty)), Default::default());
        }
    }

    #[test]
    fn data_phases_txt_parses_all_eight_class_ships() {
        let raw = include_str!("../../../data/quests/phases.txt");
        let table = PhaseRuleTable::parse(raw);
        let ships = [
            "spc_ps_jedi_knight",
            "spc_ps_jedi_consular",
            "spc_ps_trooper",
            "spc_ps_smuggler",
            "spc_ps_sith_warrior",
            "spc_ps_sith_inquisitor",
            "spc_ps_bounty_hunter",
            "spc_ps_imperial_agent",
        ];
        for ship in ships {
            assert!(
                table.rules.iter().any(|r| r.area_id == ship),
                "missing rules for {ship}"
            );
        }
        for spawner in [
            "spn.location.ship.jedi_knight.kira_carsen",
            "spn.location.ship.jedi_knight.lord_scourge",
            "spn.location.ship.generic.hk_51_rep",
            "spn.location.ship.generic.fen_zeil",
        ] {
            assert_eq!(
                table.evaluate("spc_ps_jedi_knight", spawner, Some("jedi_knight"), &[], &[]),
                Some(false),
                "expected {spawner} to start hidden when unrecruited"
            );
        }
    }
}
