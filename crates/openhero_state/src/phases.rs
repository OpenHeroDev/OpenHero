//! Shared Bevy phasing resources (`PhaseState`, `PhasedPlaceables`, `DoorLock`)
//! wrapping the pure `swtor_story::phases` visibility model.

use std::collections::HashMap;

use bevy::prelude::*;
use swtor_story::phases::PhaseOverlay;
use swtor_story::placeables::PlaceableMeta;

/// Authoritative per-area phasing overlay resource shared across `viewer_area`,
/// `viewer_combat`, and `openhero`.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct PhaseState(pub PhaseOverlay);

impl PhaseState {
    /// Creates a new `PhaseState` with an empty [`PhaseOverlay`].
    pub fn new() -> Self {
        Self(PhaseOverlay::new())
    }

    /// Clears all per-area overrides for `new_area_id` while preserving
    /// session-wide `active_world_events`.
    pub fn clear_area(&mut self, new_area_id: impl Into<String>) {
        self.0.clear_area(new_area_id);
    }

    /// Delegates to [`PhaseOverlay::set_hydra_active`].
    pub fn set_hydra_active(
        &mut self,
        record: impl Into<String>,
        visible: bool,
        owner: Option<u64>,
    ) {
        self.0.set_hydra_active(record, visible, owner);
    }

    /// Delegates to [`PhaseOverlay::set_hydra_copy_active`].
    pub fn set_hydra_copy_active(
        &mut self,
        key: impl Into<String>,
        visible: bool,
        owner: Option<u64>,
        switched_by: Option<u64>,
    ) {
        self.0
            .set_hydra_copy_active(key, visible, owner, switched_by);
    }

    /// Delegates to [`PhaseOverlay::clear_hydra_for_records`].
    pub fn clear_hydra_for_records<'a>(&mut self, records: impl IntoIterator<Item = &'a str>) {
        self.0.clear_hydra_for_records(records);
    }

    /// Delegates to [`PhaseOverlay::set_hydra_dyn_piece`].
    pub fn set_hydra_dyn_piece(
        &mut self,
        placeable_key: impl Into<String>,
        piece_name: impl Into<String>,
        visible: bool,
    ) {
        self.0
            .set_hydra_dyn_piece(placeable_key, piece_name, visible);
    }

    /// Delegates to [`PhaseOverlay::set_placeable_state`].
    pub fn set_placeable_state(
        &mut self,
        placeable_key: impl Into<String>,
        state: impl Into<String>,
    ) {
        self.0.set_placeable_state(placeable_key, state);
    }

    /// Delegates to [`PhaseOverlay::reset_placeable`].
    pub fn reset_placeable(&mut self, placeable_key: &str) {
        self.0.reset_placeable(placeable_key);
    }

    /// Delegates to [`PhaseOverlay::set_companions_hidden`].
    pub fn set_companions_hidden(&mut self, hidden: bool) {
        self.0.set_companions_hidden(hidden);
    }

    /// Delegates to [`PhaseOverlay::set_dormant`].
    pub fn set_dormant(&mut self, dormant: std::collections::HashSet<String>) {
        self.0.set_dormant(dormant);
    }

    /// Delegates to [`PhaseOverlay::start_world_event`].
    pub fn start_world_event(&mut self, tag: impl Into<String>) {
        self.0.start_world_event(tag);
    }

    /// Delegates to [`PhaseOverlay::stop_world_event`].
    pub fn stop_world_event(&mut self, tag: &str) {
        self.0.stop_world_event(tag);
    }
}

/// Lock state attached to a dynamic door (`dyn.*`) in [`PhasedPlaceables`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DoorLock {
    #[default]
    Unlocked,
    LockedCondition(u64),
    LockedQuest {
        quest_id: u64,
        min_step: i64,
    },
    LockedHydra,
}

/// Bookkeeping entry for one spawned `plc.*` or `dyn.*` placeable in the active area.
#[derive(Debug, Clone)]
pub struct PhasedPlaceableEntry {
    pub record: String,
    pub interactable_id: Option<u64>,
    pub root_entity: Entity,
    pub child_pieces: HashMap<String, Vec<Entity>>,
    pub marker_entity: Option<Entity>,
    pub meta: PlaceableMeta,
    pub collision_instances: Vec<usize>,
    pub blocks_walking: bool,
    pub door_lock: DoorLock,
}

/// Index of all spawned placeables in the active area, keyed for O(1) lookup by
/// `Interactable::id` or record name.
#[derive(Resource, Default, Debug)]
pub struct PhasedPlaceables {
    pub entries: Vec<PhasedPlaceableEntry>,
    pub by_interactable_id: HashMap<u64, usize>,
    pub by_record: HashMap<String, Vec<usize>>,
    /// The names missions show and hide an entry by besides its own record, by
    /// the entry's index: one list for each spawner that places it.
    pub spawned_by: HashMap<usize, Vec<Vec<String>>>,
    /// The state each entry is in, by the entry's index, as the last phasing
    /// pass worked it out.
    pub states_now: HashMap<usize, String>,
}

impl PhasedPlaceables {
    /// Registers a placeable entry and indexes it by `interactable_id` and `record`.
    pub fn push(&mut self, entry: PhasedPlaceableEntry) -> usize {
        let idx = self.entries.len();
        if let Some(id) = entry.interactable_id {
            self.by_interactable_id.insert(id, idx);
        }
        self.by_record
            .entry(entry.record.clone())
            .or_default()
            .push(idx);
        self.entries.push(entry);
        idx
    }

    /// Notes a spawner that places the entry `idx`, by the names missions know
    /// it by. A name list already noted is not added again.
    pub fn note_spawner(&mut self, idx: usize, names: &[String]) {
        let known = self.spawned_by.entry(idx).or_default();
        if !names.is_empty() && !known.iter().any(|list| list == names) {
            known.push(names.to_vec());
        }
    }

    /// The name lists noted for the entry `idx`.
    pub fn spawners_of(&self, idx: usize) -> &[Vec<String>] {
        self.spawned_by.get(&idx).map_or(&[], Vec::as_slice)
    }

    /// Returns the entry associated with `interactable_id`, if any.
    pub fn get_by_interactable(&self, interactable_id: u64) -> Option<&PhasedPlaceableEntry> {
        self.by_interactable_id
            .get(&interactable_id)
            .and_then(|&idx| self.entries.get(idx))
    }

    /// Returns a mutable reference to the entry associated with `interactable_id`.
    pub fn get_by_interactable_mut(
        &mut self,
        interactable_id: u64,
    ) -> Option<&mut PhasedPlaceableEntry> {
        self.by_interactable_id
            .get(&interactable_id)
            .copied()
            .and_then(move |idx| self.entries.get_mut(idx))
    }

    /// The state the entry `idx` is in: the one the phasing pass gave it, or
    /// its record's own first state before that.
    pub fn state_of(&self, idx: usize) -> Option<&str> {
        self.states_now
            .get(&idx)
            .or_else(|| self.entries.get(idx)?.meta.start_state.as_ref())
            .map(String::as_str)
    }

    /// Clears all placeable entries and lookup indices on area unload.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.by_interactable_id.clear();
        self.by_record.clear();
        self.spawned_by.clear();
        self.states_now.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_story::phases::PlaceableTimer;

    #[test]
    fn phase_state_delegates_and_preserves_world_events_on_clear_area() {
        let mut state = PhaseState::new();
        state.start_world_event("Rakghoul_Alderaan");
        state.set_hydra_active("spn.test.npc", true, Some(7));
        state.set_hydra_dyn_piece("dyn.door", "door_leaf", false);
        state.set_placeable_state("dyn.door", "Closed");
        state.set_companions_hidden(true);
        state.0.despawned_placeables.insert(
            42,
            PlaceableTimer::Disable {
                reenable_at_ms: Some(9_000),
            },
        );
        let epoch_before = state.0.dirty_epoch;

        state.clear_area("korriban");

        assert_eq!(state.0.area_id, "korriban");
        assert!(state.0.hydra_active.is_empty());
        assert!(state.0.hydra_dyn_piece.is_empty());
        assert!(state.0.placeable_states.is_empty());
        assert!(state.0.despawned_placeables.is_empty());
        assert!(!state.0.companions_hidden);
        assert!(state.0.active_world_events.contains("Rakghoul_Alderaan"));
        assert!(state.0.dirty_epoch > epoch_before);
    }

    #[test]
    fn phased_placeables_indexes_and_clears_cleanly() {
        let mut world = World::new();
        let root = world.spawn_empty().id();
        let piece = world.spawn_empty().id();
        let mut placeables = PhasedPlaceables::default();

        let idx = placeables.push(PhasedPlaceableEntry {
            record: "dyn.door.01".into(),
            interactable_id: Some(1001),
            root_entity: root,
            child_pieces: HashMap::from([("door_closed".into(), vec![piece])]),
            marker_entity: None,
            meta: PlaceableMeta::default(),
            collision_instances: vec![3, 4],
            blocks_walking: true,
            door_lock: DoorLock::LockedHydra,
        });

        assert_eq!(idx, 0);
        assert_eq!(
            placeables.get_by_interactable(1001).map(|e| e.door_lock),
            Some(DoorLock::LockedHydra)
        );
        assert_eq!(placeables.by_record.get("dyn.door.01"), Some(&vec![0]));

        placeables.clear();
        assert!(placeables.entries.is_empty());
        assert!(placeables.by_interactable_id.is_empty());
        assert!(placeables.by_record.is_empty());
    }
}
