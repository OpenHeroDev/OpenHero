//! Stateful Outfit Designer session model wrapping [`DesignerQuery`].
//!
//! Tracks active edits, effective slot resolution (base preset plus per-slot
//! overrides, dyes, crystals, tunings, `hide`, and `unify`), bounded undo/redo
//! history, non-committing hover previews, original-vs-current comparison,
//! per-slider locks, and `.look` (`fmt_swtor::appearance::Record`) bridge
//! helpers.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use fmt_swtor::appearance::{Record, RecordError, Slot as LookSlot, body_type_name, parse};

pub use crate::url::{
    BrowseMode, CameraCoords, DesignerQuery, Gender, OriginSlug, OutfitBase, OutfitSlot,
    OutfitSpec, ScenePreset, SpeciesSlug, WeaponStance,
};

/// Maximum number of undo states retained in memory.
pub const MAX_UNDO_HISTORY: usize = 256;

/// Resolved gear, dye, crystal, tuning, and visibility state for one slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EffectiveSlot {
    /// Active item ID after applying base preset and overrides, or `None` when empty.
    pub item_id: Option<u64>,
    /// Active dye item ID for armor slots, including chest dye inherited via `unify`.
    pub dye_id: Option<u64>,
    /// True when this armor slot inherits its appearance colors from the chest slot.
    pub unified_to_chest: bool,
    /// Active color crystal item ID for weapon slots.
    pub crystal_id: Option<u64>,
    /// Active weapon tuning item ID for weapon slots.
    pub tuning_id: Option<u64>,
    /// True when `hide_head` suppresses visual display of this slot.
    pub hidden: bool,
}

/// Optional base preset contents resolved from an armor set (`s<id>`) or NPC (`n<id>`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BasePreset {
    pub items: BTreeMap<OutfitSlot, u64>,
    pub dyes: BTreeMap<OutfitSlot, u64>,
    pub crystals: BTreeMap<OutfitSlot, u64>,
    pub tunings: BTreeMap<OutfitSlot, u64>,
}

impl BasePreset {
    /// Constructs a base preset containing item IDs per slot.
    pub fn from_items(items: impl IntoIterator<Item = (OutfitSlot, u64)>) -> Self {
        Self {
            items: items.into_iter().filter(|&(_, id)| id != 0).collect(),
            ..Self::default()
        }
    }
}

/// Fully resolved outfit slots computed from an [`OutfitSpec`], an optional
/// [`BasePreset`], and an optional [`PreviewOverride`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EffectiveOutfit {
    pub base: Option<OutfitBase>,
    pub slots: BTreeMap<OutfitSlot, EffectiveSlot>,
    pub hide_head: bool,
    pub unify_colors: bool,
}

impl EffectiveOutfit {
    /// Resolves effective slot values by layering overrides and hover preview
    /// state over the base preset.
    pub fn resolve(
        spec: &OutfitSpec,
        base_preset: Option<&BasePreset>,
        preview: &PreviewOverride,
    ) -> Self {
        if let PreviewOverride::Outfit(preview_spec) = preview {
            return Self::resolve(preview_spec, base_preset, &PreviewOverride::None);
        }

        let mut items = BTreeMap::new();
        let mut explicit_dyes: BTreeMap<OutfitSlot, Option<u64>> = BTreeMap::new();
        let mut crystals = BTreeMap::new();
        let mut tunings = BTreeMap::new();

        for slot in OutfitSlot::ALL {
            let item_id = match preview {
                PreviewOverride::SlotItem {
                    slot: preview_slot,
                    item_id,
                } if *preview_slot == slot => (*item_id != 0).then_some(*item_id),
                _ => match spec.slots.get(&slot) {
                    Some(&0) => None,
                    Some(&id) => Some(id),
                    None => base_preset
                        .and_then(|preset| preset.items.get(&slot).copied())
                        .filter(|&id| id != 0),
                },
            };
            items.insert(slot, item_id);

            if slot.is_armor() {
                let explicit = match preview {
                    PreviewOverride::Dye {
                        slot: preview_slot,
                        dye_id,
                    } if *preview_slot == slot => Some((*dye_id != 0).then_some(*dye_id)),
                    _ => spec
                        .dyes
                        .get(&slot)
                        .map(|&id| (id != 0).then_some(id)),
                };
                if let Some(val) = explicit {
                    explicit_dyes.insert(slot, val);
                }
            }

            if slot.is_weapon() {
                let crystal_id = match preview {
                    PreviewOverride::Crystal {
                        slot: preview_slot,
                        crystal_id,
                    } if *preview_slot == slot => (*crystal_id != 0).then_some(*crystal_id),
                    _ => match spec.crystals.get(&slot) {
                        Some(&0) => None,
                        Some(&id) => Some(id),
                        None => base_preset
                            .and_then(|preset| preset.crystals.get(&slot).copied())
                            .filter(|&id| id != 0),
                    },
                };
                crystals.insert(slot, crystal_id);

                let tuning_id = match preview {
                    PreviewOverride::Tuning {
                        slot: preview_slot,
                        tuning_id,
                    } if *preview_slot == slot => (*tuning_id != 0).then_some(*tuning_id),
                    _ => match spec.tunings.get(&slot) {
                        Some(&0) => None,
                        Some(&id) => Some(id),
                        None => base_preset
                            .and_then(|preset| preset.tunings.get(&slot).copied())
                            .filter(|&id| id != 0),
                    },
                };
                tunings.insert(slot, tuning_id);
            }
        }

        let chest_item = items.get(&OutfitSlot::Chest).copied().flatten();
        let chest_dye = match explicit_dyes.get(&OutfitSlot::Chest) {
            Some(&explicit) => explicit,
            None => base_preset
                .and_then(|preset| preset.dyes.get(&OutfitSlot::Chest).copied())
                .filter(|&id| id != 0),
        };

        let mut resolved = BTreeMap::new();
        for slot in OutfitSlot::ALL {
            let item_id = items.get(&slot).copied().flatten();
            let (dye_id, unified_to_chest) = if slot.is_armor() {
                let has_explicit_non_zero =
                    matches!(explicit_dyes.get(&slot), Some(Some(_)));
                if slot != OutfitSlot::Chest
                    && spec.unify_colors
                    && item_id.is_some()
                    && chest_item.is_some()
                    && !has_explicit_non_zero
                {
                    (chest_dye, true)
                } else {
                    let dye = match explicit_dyes.get(&slot) {
                        Some(&explicit) => explicit,
                        None => base_preset
                            .and_then(|preset| preset.dyes.get(&slot).copied())
                            .filter(|&id| id != 0),
                    };
                    (dye, false)
                }
            } else {
                (None, false)
            };

            resolved.insert(
                slot,
                EffectiveSlot {
                    item_id,
                    dye_id,
                    unified_to_chest,
                    crystal_id: crystals.get(&slot).copied().flatten(),
                    tuning_id: tunings.get(&slot).copied().flatten(),
                    hidden: spec.hide_head && slot == OutfitSlot::Head,
                },
            );
        }

        Self {
            base: spec.base,
            slots: resolved,
            hide_head: spec.hide_head,
            unify_colors: spec.unify_colors,
        }
    }

    /// Returns the resolved state for a single equipment slot.
    pub fn slot(&self, slot: OutfitSlot) -> EffectiveSlot {
        self.slots.get(&slot).copied().unwrap_or_default()
    }
}

/// Non-committing hover preview override that renders live without touching undo history.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PreviewOverride {
    #[default]
    None,
    SlotItem {
        slot: OutfitSlot,
        item_id: u64,
    },
    Dye {
        slot: OutfitSlot,
        dye_id: u64,
    },
    Crystal {
        slot: OutfitSlot,
        crystal_id: u64,
    },
    Tuning {
        slot: OutfitSlot,
        tuning_id: u64,
    },
    Outfit(OutfitSpec),
}

#[derive(Debug, Clone, PartialEq, Default)]
struct StateSnapshot {
    query: DesignerQuery,
    base_preset: BasePreset,
}

/// Interactive Outfit Designer state with undo/redo history, compare-original
/// snapshot, slider locks, hover preview, and `.look` bridge helpers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DesignerState {
    current: DesignerQuery,
    base_preset: BasePreset,
    original: StateSnapshot,
    undo_stack: VecDeque<StateSnapshot>,
    redo_stack: VecDeque<StateSnapshot>,
    slider_locks: BTreeSet<usize>,
    hover_preview: PreviewOverride,
}

impl DesignerState {
    /// Creates a new designer state initialized to default parameters.
    pub fn new() -> Self {
        Self::from_query(DesignerQuery::default())
    }

    /// Creates a designer state from a parsed [`DesignerQuery`].
    pub fn from_query(query: DesignerQuery) -> Self {
        let original = StateSnapshot {
            query: query.clone(),
            base_preset: BasePreset::default(),
        };
        Self {
            current: query,
            base_preset: BasePreset::default(),
            original,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
            slider_locks: BTreeSet::new(),
            hover_preview: PreviewOverride::None,
        }
    }

    /// Creates a designer state by parsing a Jedipedia-format URL or query string.
    pub fn from_url(input: &str) -> Self {
        Self::from_query(DesignerQuery::parse(input))
    }

    /// Creates a designer state initialized from an OpenHero `.look` record.
    pub fn from_look_record(record: &Record) -> Self {
        let mut state = Self::new();
        state.apply_look_record_inner(record);
        state.original = StateSnapshot {
            query: state.current.clone(),
            base_preset: state.base_preset.clone(),
        };
        state.undo_stack.clear();
        state.redo_stack.clear();
        state
    }

    /// Returns the active designer query.
    pub fn query(&self) -> &DesignerQuery {
        &self.current
    }

    /// Returns the original comparison baseline query.
    pub fn original_query(&self) -> &DesignerQuery {
        &self.original.query
    }

    /// Returns the query currently displayed in the viewport, switching to the
    /// comparison baseline when `compare` mode is enabled.
    pub fn displayed_query(&self) -> &DesignerQuery {
        if self.current.compare {
            &self.original.query
        } else {
            &self.current
        }
    }

    /// Returns the active base preset resolved for `s<id>` or `n<id>`.
    pub fn base_preset(&self) -> &BasePreset {
        &self.base_preset
    }

    /// Updates the resolved base preset for the current query without pushing
    /// an undo entry.
    pub fn set_base_preset(&mut self, preset: BasePreset) {
        self.base_preset = preset.clone();
        if self.current.outfit.base == self.original.query.outfit.base
            && self.original.base_preset.items.is_empty()
        {
            self.original.base_preset = preset;
        }
    }

    /// Stores the current query and preset as the new Compare Original baseline.
    pub fn commit_as_original(&mut self) {
        self.original = StateSnapshot {
            query: self.current.clone(),
            base_preset: self.base_preset.clone(),
        };
    }

    /// Computes the effective slot states for the displayed outfit, including
    /// any active hover preview when not comparing against the original.
    pub fn effective_outfit(&self) -> EffectiveOutfit {
        if self.current.compare {
            EffectiveOutfit::resolve(
                &self.original.query.outfit,
                Some(&self.original.base_preset),
                &PreviewOverride::None,
            )
        } else {
            EffectiveOutfit::resolve(
                &self.current.outfit,
                Some(&self.base_preset),
                &self.hover_preview,
            )
        }
    }

    /// Sets a live hover preview override without modifying undo history.
    pub fn set_hover_preview(&mut self, preview: PreviewOverride) {
        self.hover_preview = preview;
    }

    /// Clears any active hover preview override without modifying undo history.
    pub fn clear_hover_preview(&mut self) {
        self.hover_preview = PreviewOverride::None;
    }

    /// Returns the active hover preview override.
    pub fn hover_preview(&self) -> &PreviewOverride {
        &self.hover_preview
    }

    /// Returns true if an undo step is available.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Returns true if a redo step is available.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Returns the number of available undo steps.
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Returns the number of available redo steps.
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Reverts to the previous state snapshot, preserving viewport compare mode.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop_back() else {
            return false;
        };
        let current_snapshot = StateSnapshot {
            query: self.current.clone(),
            base_preset: self.base_preset.clone(),
        };
        push_bounded(&mut self.redo_stack, current_snapshot);
        self.current = prev.query;
        self.base_preset = prev.base_preset;
        self.hover_preview = PreviewOverride::None;
        true
    }

    /// Re-applies a previously undone state snapshot.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop_back() else {
            return false;
        };
        let current_snapshot = StateSnapshot {
            query: self.current.clone(),
            base_preset: self.base_preset.clone(),
        };
        push_bounded(&mut self.undo_stack, current_snapshot);
        self.current = next.query;
        self.base_preset = next.base_preset;
        self.hover_preview = PreviewOverride::None;
        true
    }

    fn record_undo(&mut self) {
        let snapshot = StateSnapshot {
            query: self.current.clone(),
            base_preset: self.base_preset.clone(),
        };
        push_bounded(&mut self.undo_stack, snapshot);
        self.redo_stack.clear();
        self.hover_preview = PreviewOverride::None;
    }

    /// Changes the character origin and records an undo step if it changed.
    pub fn set_origin(&mut self, origin: OriginSlug) {
        if self.current.origin != origin {
            self.record_undo();
            self.current.origin = origin;
        }
    }

    /// Changes the character species and records an undo step if it changed.
    pub fn set_species(&mut self, species: SpeciesSlug) {
        if self.current.species != species {
            self.record_undo();
            self.current.species = species;
        }
    }

    /// Changes the character gender and records an undo step if it changed.
    pub fn set_gender(&mut self, gender: Gender) {
        if self.current.gender != gender {
            self.record_undo();
            self.current.gender = gender;
        }
    }

    /// Replaces the entire 1-based look slider vector, clamping values to `>= 1`.
    pub fn set_look(&mut self, look: Vec<u16>) {
        let normalized: Vec<u16> = look.into_iter().map(|v| v.max(1)).collect();
        if self.current.look != normalized {
            self.record_undo();
            self.current.look = normalized;
        }
    }

    /// Updates a single 1-based look slider, growing missing positions with `1`
    /// and clamping `value` into `1..=max_count.max(1)`.
    pub fn set_look_slider(&mut self, index: usize, value: u16, max_count: u16) {
        let clamped = value.clamp(1, max_count.max(1));
        let mut next = self.current.look.clone();
        if next.len() <= index {
            next.resize(index + 1, 1);
        }
        if next[index] != clamped || next.len() != self.current.look.len() {
            next[index] = clamped;
            self.record_undo();
            self.current.look = next;
        }
    }

    /// Randomizes unlocked look sliders within `1..=count` using a deterministic
    /// caller-supplied seed.
    pub fn randomize_look(&mut self, slider_counts: &[u16], seed: u64) {
        if slider_counts.is_empty() {
            return;
        }
        let mut next = self.current.look.clone();
        if next.len() < slider_counts.len() {
            next.resize(slider_counts.len(), 1);
        }
        let mut state = seed ^ 0x9E37_79B9_7F4A_7C15;
        if state == 0 {
            state = 0x517C_C1B7_2722_0A95;
        }
        for (idx, &raw_count) in slider_counts.iter().enumerate() {
            let count = raw_count.max(1);
            if self.slider_locks.contains(&idx) {
                next[idx] = next[idx].clamp(1, count);
                continue;
            }
            // SplitMix64 step for uniform deterministic slider picks.
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            next[idx] = ((z % u64::from(count)) as u16) + 1;
        }
        if next != self.current.look {
            self.record_undo();
            self.current.look = next;
        }
    }

    /// Returns true if the slider at `index` is locked against randomization.
    pub fn is_slider_locked(&self, index: usize) -> bool {
        self.slider_locks.contains(&index)
    }

    /// Sets the lock flag on a look slider index.
    pub fn set_slider_locked(&mut self, index: usize, locked: bool) {
        if locked {
            self.slider_locks.insert(index);
        } else {
            self.slider_locks.remove(&index);
        }
    }

    /// Toggles the lock flag on a look slider index and returns the new state.
    pub fn toggle_slider_lock(&mut self, index: usize) -> bool {
        if self.slider_locks.remove(&index) {
            false
        } else {
            self.slider_locks.insert(index);
            true
        }
    }

    /// Equips an item in `slot` (or clears it when `item_id == 0`).
    pub fn equip_slot(&mut self, slot: OutfitSlot, item_id: u64) {
        let mut next = self.current.outfit.clone();
        if item_id == 0 {
            if next.base.is_some() {
                next.slots.insert(slot, 0);
            } else {
                next.slots.remove(&slot);
            }
        } else {
            next.slots.insert(slot, item_id);
        }
        if next != self.current.outfit {
            self.record_undo();
            self.current.outfit = next;
        }
    }

    /// Clears `slot` to empty, recording an explicit `slot.0` override when a
    /// base set or NPC preset is active.
    pub fn clear_slot(&mut self, slot: OutfitSlot) {
        self.equip_slot(slot, 0);
    }

    /// Applies an armor set (`s<set_id>`) and optional resolved base preset,
    /// clearing conflicting slot overrides.
    pub fn apply_set(&mut self, set_id: u64, preset: Option<BasePreset>) {
        let next_preset = preset.unwrap_or_default();
        let mut next_outfit = self.current.outfit.clone();
        next_outfit.base = Some(OutfitBase::Set(set_id));
        for slot in OutfitSlot::ARMOR_SLOTS {
            next_outfit.slots.remove(&slot);
        }
        for slot in next_preset.items.keys() {
            next_outfit.slots.remove(slot);
        }
        if next_outfit != self.current.outfit || next_preset != self.base_preset {
            self.record_undo();
            self.current.outfit = next_outfit;
            self.base_preset = next_preset;
        }
    }

    /// Applies an NPC outfit preset (`n<npc_id>`) and optional resolved base
    /// preset, replacing slot and dye overrides.
    pub fn apply_npc(&mut self, npc_id: u64, preset: Option<BasePreset>) {
        let next_preset = preset.unwrap_or_default();
        let mut next_outfit = self.current.outfit.clone();
        next_outfit.base = Some(OutfitBase::Npc(npc_id));
        next_outfit.slots.clear();
        next_outfit.dyes.clear();
        next_outfit.crystals.clear();
        next_outfit.tunings.clear();
        if next_outfit != self.current.outfit || next_preset != self.base_preset {
            self.record_undo();
            self.current.outfit = next_outfit;
            self.base_preset = next_preset;
        }
    }

    /// Applies or clears (`dye_id == 0`) a dye pack on an armor slot.
    pub fn set_dye(&mut self, slot: OutfitSlot, dye_id: u64) {
        if !slot.is_armor() {
            return;
        }
        let mut next = self.current.outfit.clone();
        if dye_id == 0 {
            if next.base.is_some() && self.base_preset.dyes.contains_key(&slot) {
                next.dyes.insert(slot, 0);
            } else {
                next.dyes.remove(&slot);
            }
        } else {
            next.dyes.insert(slot, dye_id);
        }
        if next != self.current.outfit {
            self.record_undo();
            self.current.outfit = next;
        }
    }

    /// Clears any dye override on `slot`.
    pub fn clear_dye(&mut self, slot: OutfitSlot) {
        self.set_dye(slot, 0);
    }

    /// Applies or clears (`crystal_id == 0`) a color crystal on a weapon slot.
    pub fn set_crystal(&mut self, slot: OutfitSlot, crystal_id: u64) {
        if !slot.is_weapon() {
            return;
        }
        let mut next = self.current.outfit.clone();
        if crystal_id == 0 {
            if next.base.is_some() && self.base_preset.crystals.contains_key(&slot) {
                next.crystals.insert(slot, 0);
            } else {
                next.crystals.remove(&slot);
            }
        } else {
            next.crystals.insert(slot, crystal_id);
        }
        if next != self.current.outfit {
            self.record_undo();
            self.current.outfit = next;
        }
    }

    /// Applies or clears (`tuning_id == 0`) a weapon tuning on a weapon slot.
    pub fn set_tuning(&mut self, slot: OutfitSlot, tuning_id: u64) {
        if !slot.is_weapon() {
            return;
        }
        let mut next = self.current.outfit.clone();
        if tuning_id == 0 {
            if next.base.is_some() && self.base_preset.tunings.contains_key(&slot) {
                next.tunings.insert(slot, 0);
            } else {
                next.tunings.remove(&slot);
            }
        } else {
            next.tunings.insert(slot, tuning_id);
        }
        if next != self.current.outfit {
            self.record_undo();
            self.current.outfit = next;
        }
    }

    /// Sets the `hide` (Hide Head Slot) flag and records an undo step if changed.
    pub fn set_hide_head(&mut self, hide: bool) {
        if self.current.outfit.hide_head != hide {
            self.record_undo();
            self.current.outfit.hide_head = hide;
        }
    }

    /// Toggles the `hide` flag and returns its new value.
    pub fn toggle_hide_head(&mut self) -> bool {
        let next = !self.current.outfit.hide_head;
        self.set_hide_head(next);
        next
    }

    /// Sets the `unify` (Unify Colors) flag and records an undo step if changed.
    pub fn set_unify_colors(&mut self, unify: bool) {
        if self.current.outfit.unify_colors != unify {
            self.record_undo();
            self.current.outfit.unify_colors = unify;
        }
    }

    /// Toggles the `unify` flag and returns its new value.
    pub fn toggle_unify_colors(&mut self) -> bool {
        let next = !self.current.outfit.unify_colors;
        self.set_unify_colors(next);
        next
    }

    /// Updates the `wearer` flag (e.g. `Some("npc".into())`) with undo support.
    pub fn set_wearer(&mut self, wearer: Option<String>) {
        let normalized = wearer.filter(|s| !s.is_empty());
        if self.current.wearer != normalized {
            self.record_undo();
            self.current.wearer = normalized;
        }
    }

    /// Replaces the entire outfit specification with undo support.
    pub fn set_outfit(&mut self, outfit: OutfitSpec) {
        if self.current.outfit != outfit {
            self.record_undo();
            if self.current.outfit.base != outfit.base {
                self.base_preset = BasePreset::default();
            }
            self.current.outfit = outfit;
        }
    }

    /// Updates the camera coordinates, clamping to valid contract bounds.
    /// Camera movement does not push undo history.
    pub fn set_camera(&mut self, camera: CameraCoords) {
        let clamped = camera.clamped();
        self.current.camera = if clamped.is_zero() {
            None
        } else {
            Some(clamped)
        };
    }

    /// Resets the camera coordinates back to `(0, 0, 0, 0)`.
    pub fn reset_camera(&mut self) {
        self.current.camera = None;
    }

    /// Selects the active equipment slot in the editor.
    pub fn set_slot(&mut self, slot: OutfitSlot) {
        self.current.slot = slot;
    }

    /// Selects the active catalog browse tab.
    pub fn set_browse(&mut self, browse: BrowseMode) {
        self.current.browse = browse;
    }

    /// Updates the active scene lighting preset.
    pub fn set_scene(&mut self, scene: Option<ScenePreset>) {
        self.current.scene = scene;
    }

    /// Updates the active weapon stance (`Drawn` or `Stowed`).
    pub fn set_stance(&mut self, stance: Option<WeaponStance>) {
        self.current.stance = stance;
    }

    /// Sets viewport Focus mode (collapses sidebars).
    pub fn set_focus(&mut self, focus: bool) {
        self.current.focus = focus;
    }

    /// Sets Original-vs-Current compare mode.
    pub fn set_compare(&mut self, compare: bool) {
        self.current.compare = compare;
    }

    /// Updates the browser search filter text.
    pub fn set_filter(&mut self, filter: Option<String>) {
        self.current.filter = filter.filter(|s| !s.is_empty());
    }

    /// Imports a Jedipedia-format URL or query string onto the active state,
    /// pushing the previous state onto the undo stack.
    pub fn import_url(&mut self, input: &str) {
        let parsed = DesignerQuery::parse(input);
        if parsed != self.current {
            self.record_undo();
            if parsed.outfit.base != self.current.outfit.base {
                self.base_preset = BasePreset::default();
            }
            self.current = parsed;
        }
    }

    /// Returns a cloned [`DesignerQuery`] representing the current state.
    pub fn to_query(&self) -> DesignerQuery {
        self.current.clone()
    }

    /// Serializes the current state to a canonical query string.
    pub fn to_query_string(&self) -> String {
        self.current.to_query()
    }

    /// Serializes the current state to a canonical Jedipedia-format URL.
    pub fn to_url(&self) -> String {
        self.current.to_url()
    }

    /// Converts the effective outfit into an OpenHero `.look` [`Record`],
    /// mapping `item_id` values via `resolve_model` when available.
    pub fn to_look_record_with(
        &self,
        key: Option<&str>,
        body_type: Option<&str>,
        resolve_model: impl Fn(OutfitSlot, u64) -> Option<u32>,
    ) -> Record {
        let eff = self.effective_outfit();
        let active_query = self.displayed_query();
        let mut slots = Vec::new();
        let mut removals = Vec::new();

        for slot in OutfitSlot::ALL {
            let entry = eff.slot(slot);
            if entry.hidden {
                removals.push(slot.app_slot_name().to_string());
                continue;
            }
            if let Some(item_id) = entry.item_id {
                let model = resolve_model(slot, item_id).unwrap_or_else(|| {
                    u32::try_from(item_id).unwrap_or((item_id & 0xFFFF_FFFF) as u32)
                });
                let hues = entry
                    .dye_id
                    .map(|dye| {
                        vec![u32::try_from(dye).unwrap_or((dye & 0xFFFF_FFFF) as u32)]
                    })
                    .unwrap_or_default();
                slots.push(LookSlot {
                    slot: slot.app_slot_name().to_string(),
                    model,
                    material: None,
                    attachments: Vec::new(),
                    hues,
                });
            } else if active_query.outfit.slots.get(&slot) == Some(&0) {
                removals.push(slot.app_slot_name().to_string());
            }
        }

        Record {
            key: key.map(str::to_string),
            body: body_type.map(body_type_name),
            slots,
            removals,
        }
    }

    /// Converts the effective outfit into an OpenHero `.look` [`Record`].
    pub fn to_look_record(&self, key: Option<&str>, body_type: Option<&str>) -> Record {
        self.to_look_record_with(key, body_type, |_, _| None)
    }

    /// Formats the effective outfit as canonical `.look` text.
    pub fn to_look_text(&self, key: Option<&str>, body_type: Option<&str>) -> String {
        self.to_look_record(key, body_type).write()
    }

    /// Applies equipment slots, hues, and removals from an OpenHero `.look`
    /// [`Record`], pushing a single undo entry if the outfit changed.
    pub fn apply_look_record(&mut self, record: &Record) {
        let before = self.current.outfit.clone();
        self.record_undo();
        self.apply_look_record_inner(record);
        if self.current.outfit == before {
            self.undo_stack.pop_back();
        }
    }

    /// Parses `.look` text and applies its slots and removals onto the current state.
    pub fn apply_look_text(&mut self, text: &str) -> Result<(), RecordError> {
        let record = parse(text)?;
        self.apply_look_record(&record);
        Ok(())
    }

    fn apply_look_record_inner(&mut self, record: &Record) {
        if let Some(body) = record.body.as_deref() {
            let lower = body.to_ascii_lowercase();
            let gender_and_bt = match lower.as_str() {
                "bfs" => Some((Gender::Female, 1)),
                "bfn" => Some((Gender::Female, 2)),
                "bfa" => Some((Gender::Female, 3)),
                "bfb" => Some((Gender::Female, 4)),
                "bms" => Some((Gender::Male, 1)),
                "bmn" => Some((Gender::Male, 2)),
                "bma" => Some((Gender::Male, 3)),
                "bmf" => Some((Gender::Male, 4)),
                _ => None,
            };
            if let Some((gender, bt)) = gender_and_bt {
                self.current.gender = gender;
                if self.current.look.is_empty() {
                    self.current.look.push(bt);
                } else {
                    self.current.look[0] = bt;
                }
            }
        }
        for slot in &record.slots {
            if let Some(target) = OutfitSlot::from_app_slot(&slot.slot) {
                if slot.model == 0 {
                    if self.current.outfit.base.is_some() {
                        self.current.outfit.slots.insert(target, 0);
                    } else {
                        self.current.outfit.slots.remove(&target);
                    }
                } else {
                    self.current
                        .outfit
                        .slots
                        .insert(target, u64::from(slot.model));
                }
                if target.is_armor()
                    && let Some(&hue) = slot.hues.first()
                    && hue != 0
                {
                    self.current.outfit.dyes.insert(target, u64::from(hue));
                }
            }
        }
        for removal in &record.removals {
            if let Some(target) = OutfitSlot::from_app_slot(removal) {
                if target == OutfitSlot::Head && removal.eq_ignore_ascii_case("face") {
                    self.current.outfit.hide_head = true;
                }
                if self.current.outfit.base.is_some() {
                    self.current.outfit.slots.insert(target, 0);
                } else {
                    self.current.outfit.slots.remove(&target);
                }
            }
        }
    }
}

fn push_bounded(stack: &mut VecDeque<StateSnapshot>, item: StateSnapshot) {
    if stack.len() >= MAX_UNDO_HISTORY {
        stack.pop_front();
    }
    stack.push_back(item);
}
