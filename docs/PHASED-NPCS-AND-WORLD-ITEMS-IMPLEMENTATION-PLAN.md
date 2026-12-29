---
schema_version: 1
id: phased-npcs-and-world-items-plan
title: Phased NPCs and world items implementation plan
created: 2026-12-22
status: pending
supersedes:
  - quest-phasing-content-plan#WP-1.1
  - quest-phasing-content-plan#WP-1.2
  - quest-phasing-content-plan#WP-2.1
extends:
  - quest-phasing-content-plan
  - companion-implementation-plan
  - hydra-parity-spec
rollout_order:
  - PNP-1
  - PNP-2
  - PNP-3
  - PNP-4
  - PNP-5
  - PNP-6
  - PNP-7
  - PNP-8
  - PNP-9
  - PNP-10
---

# Phased NPCs and world items implementation plan

> **Status on 29 December 2026: the main parts are built.** The `status: pending` lines below were never updated. Section 2 describes the state before the work.
>
> - **Built:** the visibility rules (`crates/swtor_story/src/phases.rs`, `data/quests/phases.txt`), the shared state and door locks (`crates/openhero_state/src/phases.rs`), the pass that shows and hides everything (`sync_phase_visibility` in `crates/openhero/src/mission_markers.rs`), object states and timers (`crates/viewer_area/src/area_stream/object_use.rs`), and `tor phase-trace`.
> - **Different from the plan:** phase entrances (PNP-8) are not a `PhaseGateway`. They are the game's own walls (`crates/viewer_area/src/area_triggers/phase_walls.rs`, `crates/swtor_story/src/phase_access.rs`).
> - **Not checked one by one:** every item in the lists of gaps and unknowns.

This document defines the unified, clean-room architecture and implementation plan for phased NPCs, encounters, companions, world items, placeables, doors, phase barriers, and world events in OpenHero. It replaces the current fragmented visibility writers with a single authoritative visibility resolver that governs every entity category from archive parsing through rendering, collision, targeting, interaction, nameplates, minimap markers, patrols, combat simulation, and audio.

---

## 1. Scope and relationship to existing documents

OpenHero currently tracks visibility and phasing across several separate design documents and partial runtime systems. This plan brings those pieces under one contract and updates all file paths to match the current workspace layout (`swtor_story`, `openhero_state`, `viewer_area`, `viewer_combat`, and `openhero`).

- **`docs/QUEST-PHASING-CONTENT-IMPLEMENTATION-PLAN.md`**: This plan supersedes `WP-1.1` (mission phasing, `PhaseRule`, and Hydra coordination), `WP-1.2` (`PhaseGateway` gating), and `WP-2.1` (`DoorLock` on dynamic doors) with a complete crate-accurate design that also covers initial spawn-time visibility, `spnClientVisibilityConditionalId`, dynamic placeable states, despawn/disable timers, world events, and all viewer subsystems. `WP-1.3` (optional diegetic phase gates), `WP-2.2` (moving platforms), `WP-2.3` (quest interactable channels), Workstream 3 (starting-planet story chains), Workstream 4 (flashpoints), and Workstream 5 (content pipeline) remain valid and build directly on top of this plan.
- **`docs/QUEST-PHASES-PLACEABLES-DESIGN.md` and `docs/DIEGETIC-PHASE-GATES-DESIGN.md`**: The core data-driven design from both documents is preserved. `PhaseRule` tables live in `data/quests/phases.txt`, collision toggling uses `Collision::set_instance_active`, and diegetic phase gates attach cleanly to the `PhaseGateway` eligibility state defined here.
- **`docs/HYDRA-PARITY-SPEC.md`**: Hydra visibility, state, event, and companion commands (`Set Active`, `Set Active and Owned`, `Set Visible`, `Set Dyn Piece Visible`, `Set Dyn Piece Invisible`, `Set Dynamic Placeable State`, `Transition to State`, `Reset Placeable`, `Reset Encounter`, `Deactivate Dispensed Encounter`, `Start/Stop Dynamic World Event`, `Set All Companions Status to Hidden`, and `Contact Transition`) all write into the unified `PhaseState` resource rather than mutating `Npc`, `Visibility`, or `Interactable` directly.
- **`docs/COMPANION-IMPLEMENTATION-PLAN.md`**: That plan covers the summoned active follower and companion roster save state. This plan governs placed world, hub, and class-ship companion NPCs so that locked or unrecruited companions remain hidden until their client condition, contact status, or `PhaseRule` unlocks them.
- **Existing partial systems**: `OPENHERO_EVENTS` filtering in `crates/swtor_world/src/spawners.rs`, `Missions::phase` in `crates/swtor_story/src/quests.rs`, `apply_phasing` in `crates/openhero/src/mission_markers.rs`, `mission_objects_usable` in `crates/viewer_combat/src/combat_input.rs`, and Hydra command queues in `crates/viewer_area/src/hydra/commands.rs` are consolidated into one pipeline with explicit precedence rules.

---

## 2. Complete current-state coverage matrix

The matrix below records the current state on `main` (audit baseline `6f75a6d`, verified at `7cab60c`) for every entity category across all twelve stages of the runtime chain. A stage counts as **Covered** only when the full runtime path works on real game data without races or competing overwrites.

### 2.1 Entity category by runtime stage matrix

| Entity category | 1. Archive parser | 2. World / sim state | 3. Spawner / streamer | 4. Phase / visibility evaluator | 5. Renderer / animations | 6. Collision | 7. Targeting / hover | 8. Interaction | 9. Nameplates | 10. Quest markers / minimap | 11. AI / patrols / combat | 12. Audio |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **World-event NPCs, placeables, lamps, triggers** | **Partial** (`is_event_content` filters 20 prefixes via `OPENHERO_EVENTS`) | **Gap** (no runtime event toggle; `WorldEventLog` in `save.rs` is unwired) | **Partial** (omitted at parse time when disabled; unconditional when enabled) | **Gap** (`Is Event Active` returns `None`; no `Start/Stop Dynamic World Event`) | **Partial** (inherits NPC/placeable pipeline when enabled) | **Partial** (inherits placeable pipeline when enabled) | **Partial** (inherits NPC/placeable pipeline when enabled) | **Partial** (inherits NPC/placeable pipeline when enabled) | **Partial** (inherits NPC pipeline when enabled) | **Partial** (inherits NPC/placeable pipeline when enabled) | **Partial** (inherits encounter pipeline when enabled) | **Gap** (no event-aware ambient audio gating) |
| **Regular and quest NPCs** | **Partial** (`.spn_c` parsed; `spnClientVisibilityConditionalId` and `nppIsInvisibleAppearance` ignored) | **Partial** (`show_area` sets `phased_out: false` unconditionally) | **Gap** (`show_area` and `stream_area_npcs` spawn with `Visibility::Inherited`, causing 1-frame pop-in) | **Partial** (`Missions::phase` runs in `apply_phasing`, but overwrites Hydra and skips during `g.talk.is_some()`) | **Covered** (`viewer_bodies` skips `Visibility::Hidden`) | **N/A** (NPCs have no world collision capsule) | **Covered** (`pick_under_cursor` skips `n.phased_out`) | **Covered** (`near_npc` skips `n.phased_out`) | **Covered** (`sync_nameplates` requires `InheritedVisibility::get()`) | **Covered** (`sync_mission_markers`, `map_givers`, `panels_sync` filter `!n.phased_out`) | **Gap** (`step_npc_patrols` moves hidden NPCs and includes them in patrol avoidance) | **Gap** (ambient speech/sound emitters do not check `phased_out`) |
| **Combat spawners and encounters** | **Partial** (`spnAutoStart` and `enc.*` slots parsed; `spnClientVisibilityConditionalId`, `spnSpawnChances`, `spnDifficultyLevelFlags` ignored) | **Partial** (`Game::phased_units` parks hidden units, but `Walk::foes` keeps parked entries) | **Gap** (`arm_area_enemies` inserts into `game.world.units` before `apply_phasing`, leaving a 1-frame window) | **Partial** (`Missions::phase` and Hydra `apply_active_state` both move units, but `apply_phasing` overwrites Hydra) | **Covered** (`viewer_bodies` skips `Visibility::Hidden`) | **N/A** (foes have no static world collider) | **Covered** (`pick_under_cursor` iterates `game.world.units` only) | **Covered** (parked foes are absent from `game.world.units`) | **Covered** (`sync_nameplates` iterates `game.world.units` and checks `InheritedVisibility`) | **Covered** (`panels_sync` checks `game.world.unit(*id).filter(\|u\| u.alive())`) | **Partial** (`sim` stops ticking parked units, but `Walk::foes` retains them and `Set Active and Owned` ownership is stubbed) | **Gap** (ambient creature audio does not check parked state) |
| **Companions (summoned active)** | **Covered** (`chrCompanionInfo_Prototype` and `chrCompanionTable_Prototype`) | **Covered** (`world.companions()` stores unlock, summon, influence, role) | **Covered** (`sync_summoned_companion` spawns and despawns on summon/dismiss) | **Gap** (`Set All Companions Status to Hidden` and `Contact Transition` unimplemented) | **Covered** (standard dressed unit pipeline) | **N/A** | **Covered** | **Covered** | **Covered** | **Covered** | **Covered** (active follower unit) | **Covered** |
| **Companions (placed in world, hub, ship)** | **Gap** (`spnClientVisibilityConditionalId` on ship/alliance companions not parsed or evaluated) | **Gap** (spawned as regular `Npc` with `phased_out: false`; no `PhaseRule` table) | **Gap** (unrecruited ship and hub companions spawn unconditionally visible) | **Gap** (no `Has Contact` or `PhaseRule` gating unless `Missions::phase` names the spawner) | **Partial** (uses NPC body pipeline once hidden) | **N/A** | **Partial** (follows `n.phased_out`) | **Partial** (follows `n.phased_out`) | **Partial** (follows `InheritedVisibility`) | **Partial** (follows `!n.phased_out`) | **Gap** (inherits `step_npc_patrols` hidden-movement bug) | **Gap** (inherits NPC ambient audio gap) |
| **Placeables and dynamic placeables (`plc.*`, `dyn.*`)** | **Partial** (`dyn.*` pieces and `VisualRole` parsed; `plcAlwaysVisible`, `plcDespawnOnUse`, `plcDisableOnUse`, `dynUsableStates`, `dynScannableStates` ignored) | **Partial** (`Interactable` has `restricted` and `closed`, but no `phased_out` or lifecycle timer) | **Gap** (`show_area` spawns all non-event placeables visible; no `PhasedPlaceables` index) | **Gap** (`apply_phasing` never evaluates `Missions::phase` or `PhaseRule` for placeables; `Set Visible` ignores `restricted` and collision) | **Partial** (`ClosedOnly`/`OpenOnly` toggle from `item.closed`; `Set Dyn Piece Visible` matches `Name`, but full `dynObjectStates` map is not driven per state) | **Gap** (only `DynamicDoorColliders` call `Collision::set_instance_active`; non-door phased placeables never toggle collision) | **Gap** (`pick_under_cursor` creates hover capsules for all `g.interactables`, ignoring `restricted` and `destroyed_objects`) | **Partial** (`mission_objects_usable` sets `restricted`, but `dynUsableStates` and `plcDisableOnUse` are ignored) | **N/A** (placeables use hover labels and `PlaceableMarker`) | **Gap** (`panels_sync` emits map markers for all non-destroyed `g.interactables`, ignoring `restricted` and phasing; `PlaceableMarker` hides only when `g.talk.is_some()`) | **N/A** (moving `PathMover` placeables do not pause when hidden) | **Gap** (placeable ambient loops/FX do not stop when hidden) |
| **Doors, phase gateways, and barriers** | **Partial** (`PhaseRecord` decoded; `dynStateToDoorEnum` partially mapped; `phsHydraLockPass` ignored) | **Gap** (no `DoorLock` enum; `PhaseGateway` lacks `PhaseRecord` and `ConditionRecord` fields) | **Partial** (`DynamicDoorColliders` built; `build_phase_gateways` draws all curtains green) | **Gap** (`step_phase_gateways` unconditionally allows entry; no `DoorLock` evaluation) | **Partial** (doors swap `ClosedOnly`/`OpenOnly`; phase curtains never turn red) | **Gap** (`walk_collision` unconditionally strips `phase`, `barrier`, `forcefield`, `blocker`, and `story_gate` meshes from collision) | **Gap** (`pick_under_cursor` ignores `restricted` on doors) | **Partial** (`initial_locked && door_has_unlock_script` failsafe exists; no condition/quest lock refusal) | **N/A** | **Partial** (phase links shown on map without eligibility state) | **N/A** | **Gap** (no locked-door refusal sound or barrier hum toggle) |
| **Static props (chunks and landmarks)** | **Covered** (`area_models_from`) | **N/A** (static world geometry) | **Covered** (`PropChunks` and landmarks) | **N/A** (SWTOR static props do not quest-phase; phased geometry uses `plc.*`/`dyn.*`) | **Covered** (distance and occlusion culling) | **Covered** (static BVH) | **N/A** | **N/A** | **N/A** | **N/A** | **N/A** | **N/A** |
| **Simulated population (`SimPopNpc`)** | **N/A** (generated in `viewer_area::pop`) | **Covered** (hub config and `sim_pop` toggle) | **Covered** (95 m active radius, 125 m despawn radius) | **N/A** (hub filler only; must stay disabled inside story phases) | **Covered** | **N/A** | **Covered** | **N/A** | **Covered** | **N/A** | **Covered** | **N/A** |

### 2.2 Exhaustive list of currently covered items

1. **Parse-time world-event FQN filtering**: `is_event_content`, `active_events_from_env`, and `event_content_active` in `crates/swtor_world/src/spawners.rs` match 20 event FQN prefixes and filter spawners (`spawners_in_room_with_assets_and_events`), placeables (`placeable_models_with_placements` and `placeable_lamps_from` in `crates/swtor_story/src/placeables.rs`), and Hydra trigger volumes (`area_triggers_with_events` in `crates/swtor_story/src/hydra.rs`).
2. **Quest-step NPC and encounter phasing**: `Missions::phase` and `Missions::set_phase_defaults` (`crates/swtor_story/src/quests.rs`) evaluate `qstSpawners` (`StepPhase::Current`, `StepPhase::HiddenEarlier`), `SPAWNER_AUTO_START`, `ENCOUNTER_SLOT_SPAWNERS`, and `phased_in` defaults.
3. **NPC visibility hiding and interaction gating**: `apply_phasing` (`crates/openhero/src/mission_markers.rs`) sets `npc.phased_out` and Bevy `Visibility::Hidden` on `SkinnedBody` entities. `pick_under_cursor`, `near_npc`, `sync_mission_markers`, `map_givers`, and `panels_sync` respect `npc.phased_out`.
4. **Combat unit parking**: `apply_phasing` and Hydra `apply_active_state` move hidden hostile units between `game.world.units` and `Game::phased_units`, clear targeting references to parked units, and add initial threat on `PLAYER` when newly shown kill-target units appear within `ENGAGE_ON_SHOW_CM` (`4000` cm).
5. **Hidden body animation and nameplate suppression**: `viewer_bodies` animation and pose systems skip `Visibility::Hidden` entities, and `sync_nameplates` checks `InheritedVisibility::get() == true`.
6. **Hydra active, visibility, and placeable-state commands**: `Set Active`, `Activate`, `Spawn`, `Deactivate`, `Despawn`, `Set Visible`, `Set Dyn Piece Visible`, `Set Dyn Piece Invisible`, `Set Dynamic Placeable State`, `Transition to State`, `Set State`, `Reset Placeable`, `Reset Encounter`, `Deactivate Dispensed Encounter`, `Set Attack Wave`, and `Set Faction` are dispatched through `crates/viewer_area/src/hydra_runner.rs`, `commands.rs`, `queues.rs`, `area_stream.rs`, and `combat_input.rs`.
7. **Zero-rebuild dynamic door collision toggling**: `Collision::set_instance_active` toggles `DynamicDoorColliders` entries without rebuilding the world BVH.
8. **Quest-task usability for `MissionObject` interactables**: `mission_objects_usable` (`crates/viewer_combat/src/combat_input.rs`) sets `item.restricted` from `destroyed_objects`, `current_use_target`, and `current_kill_target`.
9. **Summoned active companion lifecycle**: `sync_summoned_companion` (`crates/openhero/src/companions.rs`) spawns and despawns the player's summoned companion from `game.world.companions()`.

### 2.3 Exhaustive list of current coverage gaps

1. **Competing visibility writers**: `apply_phasing` unconditionally overwrites `npc.phased_out` and `Game::phased_units` on every quest log or entity-count change, clobbering prior Hydra `Set Active` and `Set Visible` commands. `Set Visible` writes `Visibility::Visible` while `apply_phasing` writes `Visibility::Inherited`.
2. **No `PhaseRule` or `data/quests/phases.txt` table**: `crates/swtor_story/src/phases.rs`, `PhaseRule`, `PhaseRuleTable`, `PhaseState`, `PhasedPlaceables`, `data/quests/phases.txt`, and `data/quests/phase_blockers.txt` do not exist.
3. **Zero quest or rule phasing for placeables**: `apply_phasing` never evaluates `Missions::phase` or `PhaseRule` for `plc.*` or `dyn.*` placeables, their visuals, their `Interactable` entries, their `PlaceableMarker` posts, or their colliders.
4. **Incomplete `Set Visible` command**: `VisibilityCommand::SetVisible` in `area_stream.rs` does not update `Collision::set_instance_active`, `Interactable::restricted`, `Interactable::phased_out`, or `Game::phased_units`.
5. **Unparsed client visibility and appearance fields**: `spnClientVisibilityConditionalId` (1,902 live uses), `nppIsInvisibleAppearance` (162 live uses), `plcAlwaysVisible` (423 live uses), `plcDespawnOnUse` / `plcDespawnTime` (3,996 / 4,127 live uses), `plcDisableOnUse` / `plcDisableForTime` / `plcDisableTime` (111 live uses), `dynUsableStates` (6,209 live uses), `dynScannableStates` (261 live uses), and full per-state `dynObjectStates` visibility maps are not wired into runtime visibility or usability.
6. **1-frame pop-in and streaming races**: `show_area` inserts every `Npc` with `phased_out: false` and `Visibility::Inherited`, `stream_area_npcs` spawns deferred NPCs visible, and `arm_area_enemies` inserts newly armed foes into `game.world.units` before `apply_phasing` runs.
7. **Cutscene-freeze phasing skip**: `apply_phasing` returns early when `g.talk.is_some()`, leaving newly streamed bodies or alias updates visible until the conversation ends.
8. **Hidden NPCs keep patrolling and blocking**: `step_npc_patrols` (`crates/viewer_area/src/area_stream.rs`) does not check `Visibility` or `phased_out`, so hidden NPCs continue walking and pushing patrol avoidance.
9. **`Walk::foes` retains parked enemies**: Moving a foe into `Game::phased_units` removes it from `game.world.units` but leaves its `FoeWalk` entry in `walk.foes`.
10. **Hover and minimap leak restricted and destroyed interactables**: `combat_input::pick_under_cursor` creates hover capsules for all `g.interactables` regardless of `restricted` or `destroyed_objects`. `flash::panels_sync` emits map markers for all non-destroyed `g.interactables` regardless of `restricted` or phasing. `PlaceableMarker` posts stay visible even when their placeable is restricted or phased out.
11. **Unconditional `PhaseGateway` entry and stripped barrier collision**: `build_phase_gateways` and `step_phase_gateways` ignore `PhaseRecord` (`phs.*`), `ConditionRecord` (`cnd.*`), and `phsHydraLockPass`. `walk_collision` unconditionally strips `phase`, `barrier`, `forcefield`, `blocker`, and `story_gate` meshes from collision.
12. **Missing `DoorLock` gating**: Dynamic doors lack `DoorLock` (`Unlocked`, `LockedCondition`, `LockedQuest`, `LockedHydra`) and refusal feedback.
13. **Unrecruited placed companions stay visible**: Placed companion NPCs on class ships, hubs, and starter planets are not gated by `spnClientVisibilityConditionalId`, `Has Contact`, or `PhaseRule`.
14. **Missing Hydra actions and conditions**: `Start Dynamic World Event`, `Stop Dynamic World Event`, `Set All Companions Status to Hidden`, `Contact Transition`, `Prime Contacts`, `Prime Quest State`, `Start/End Raid Event`, and `Apply Raid State` are unimplemented. Conditions `Is Event Active`, `Is Raid State Applied`, `Is Raid Event Active`, `Has Stronghold Key`, `Is Alien`, `Is Achievement Complete`, `Is Body Type`, `Is Attack Wave`, and `Is Waiting For Owner` return `None`. `hydCompiledConditionList` postfix evaluation is not executed.
15. **Stubbed `WorldCommand` handlers**: `StartPhaseTimedRun`, `SetActiveAndOwned` (ownership not stored), `GiveItems` / `TakeItems`, and `ContactUpdate` are incomplete in `combat_input.rs`.
16. **Legacy trigger evaluation context**: `evaluate_volume_event` (`area_triggers.rs`) and `run_script_on_use` (`object_scripts.rs`) still use `EvalContext::minimal` instead of `EvalContext::from_world`. `walk_into_triggers` does not re-evaluate `On Enter` when a quest variable mutates while the player stands inside a volume.
17. **No ambient audio gating**: Ambient sound emitters and creature/NPC barks are not silenced when their owner entity is phased out.
18. **No runtime world-event state**: World events cannot be toggled at runtime by Hydra scripts or player commands, and `WorldEventLog` in `crates/swtor_story/src/save.rs` is not connected to visibility evaluation.

---

## 3. SWTOR data model and visibility sources

Every field ID, record prefix, count, and live-data example below comes directly from observable `.tor`, GOM, and `.dat` archive records. No client binary internals appear in this specification.

### 3.1 Area and room instances (`area.dat` and `room.dat`)

`area.dat` section 1 maps 64-bit asset IDs to `.spn_c` (creature spawner), `.spn_p` (placeable spawner), `.trg` (trigger volume), `.rgn` (region or phase volume), and `.p` (portal) asset paths. Individual instances in `room.dat` carry transform data and instance properties:

| Property ID | Type | Observable role |
| :--- | :--- | :--- |
| `0xd84fb395` | UTF-16 string | Hydra script FQN attached to `.trg` trigger volumes (for example, `hyd.location.ship.trig_c2n2` and `hyd.alliance.date_night.trg_alert_volume`). |
| `0x8ea2a60b` | UTF-16 string | Instance-level idle pose override on `.spn_c` placements (for example, `_Stand_ArmsCrossed`). |
| `0xb04139fd` | UTF-16 string | Target room identifier on `\engine\portal.p` portals. |

**Key structural finding**: `.spn_c` and `.spn_p` placements in `room.dat` do not carry per-instance visibility conditions or `spnAutoStart` overrides in the client `.dat` files. All client-readable gating lives on the referenced `spn.*`, `enc.*`, `plc.*`, `dyn.*`, `phs.*`, `qst.*`, `cnd.*`, and `hyd.*` GOM records.

Trigger volume types in `client.gom` (`0x400000012575c626`, 1-based enum) distinguish `INSTANCE_REGION` (`3`), `INSTANCE_GATEWAY` (`4`), `QUEST_REGION` (`5`), `HYDRA` (`6`), `BARRIER` (`7`), `COMPANION_PRIVATE` (`11`), and `WORLD_QUEST_VOLUME` (`17..20`).

### 3.2 Spawners (`spn.*`) and encounters (`enc.*`)

| GOM field ID | Field name | Type | Live uses | Runtime meaning |
| :--- | :--- | :--- | :--- | :--- |
| `0x40000000293dbe27` | `spnAutoStart` | bool | widespread | When `true`, the spawner spawns automatically on area load. When absent or `false`, it stays dormant until activated by `qstSpawners` or Hydra `Set Active` / `Set Active and Owned`. |
| `0x400000429b5d2c09` | `spnClientVisibilityConditionalId` | ref (`cnd.*`) | 1,902 | Client-evaluated visibility predicate checked against the player's quest, class, faction, and contact state. |
| `0x40000000293dbe1d` | `spnActivateEvent` | string | — | Secondary activation trigger (`"death"` or `"aggro"`). |
| `0x40000000293dbe20` | `spnDispenseEvent` | string | 421 | Primary dispense trigger (`"timer"`). |
| `0x400000029eebcf39` | `spnSecondaryDispenseEvent` | string | 82,806 | Secondary dispense trigger (`"timer"` or `"spent"`). |
| `0x4000004bf242d0a7` | `spnSpawnChances` | list | — | Weighted or conditional candidate table for which creature spawns. |
| `0x4000004d7d04f6cb` | `spnChanceFaction` | enum | — | Faction filter on a spawn chance entry. |
| `0x4000004bf242d0a6` | `spnChanceQuestVariable` | ref/string | — | Quest-variable filter on a spawn chance entry. |
| `0x4000004bf242d0a4` / `a5` | `spnChanceMinGroupSize` / `MaxGroupSize` | int | — | Group-size filter on a spawn chance entry. |
| `0x40000042e9ca3a70` | `spnAreaInstanceFilter` | enum | — | Area-instance mode filter. |
| `0x400000110d71700e` | `spnDifficultyLevelFlags` | int bitmask | — | Difficulty bitmask (`1..31`) controlling Story, Veteran, and Master spawns. |
| `0x400000041dac06bc` | `spnIdleLifespan` | float (s) | — | Time before an idle spawned actor despawns. |
| `0x40000003aad97db4` | `spnDespawnTime` | float (s) | — | Delay before a deactivated or killed actor despawns. |
| `0x40000029d8fce7fc` | `spnDespawnAppearance` | ref | — | Optional appearance swap or FX on despawn. |
| `0x40000042d5378130` | `spnEncounterSpawnerIdsToFqnIds` | map | — | Encounter slot ID to spawner FQN mapping on `enc.*`. |
| `0x400000065f8874e4` | encounter slot ref | map | — | Encounter slot label to spawner record reference. |
| `0x40000003e56c4d97` | `spnEncounterSpawnerFqnToAggro` | map | — | Encounter slot aggro linkage. |
| — | `spnEncounterMaxAlive` | int | — | Maximum simultaneous living units in an encounter. |

### 3.3 NPCs (`npc.*` and `npp.*`)

| GOM field ID | Field name | Type | Live uses | Runtime meaning |
| :--- | :--- | :--- | :--- | :--- |
| `0x40000004dda27a71` | `npcAppearanceOverride` | enum | 54,437 | Appearance override mode on the NPC record. |
| `0x400000430be9e290` | `npcInteractionOverride` | enum | 1,992 | Interaction override mode on the NPC record. |
| `0x4000004e6243cad8` | `nppIsInvisibleAppearance` | bool | 162 | Marks invisible utility or proxy NPC appearances (such as voice emitters and invisible conversation anchors) that must never draw a visible body, nameplate, or hover capsule. |

`npc.*` records do not carry quest or phase visibility predicates directly. All quest and phase gating for NPCs lives on `spn.*`, `qst.*`, `phs.*`, `cnd.*`, and `hyd.*`.

### 3.4 Placeables (`plc.*`) and dynamic placeables (`dyn.*`)

| GOM field ID | Field name | Type | Live uses | Runtime meaning |
| :--- | :--- | :--- | :--- | :--- |
| `0x4000001ccb271b90` | `plcAlwaysVisible` | bool | 423 | Keeps the placeable visible regardless of normal distance or state hiding unless explicitly phased out. |
| `0x40000000dda7d057` | `plcDespawnOnUse` | bool | 3,996 | Despawns (hides and disables collision/interaction on) the placeable after a successful use. |
| `0x40000006b0e1a6e5` | `plcDespawnTime` | int (ms) | 4,127 | Delay in milliseconds before a used placeable despawns, or respawn duration for repeatable objects. |
| `0x400000039378fe72` | `plcDisableOnUse` | bool | 111 | Disables interaction on the placeable after use while keeping its visual mesh visible. |
| `0x40000003de4e6751` | `plcDisableForTime` | bool | — | Re-enables a disabled placeable after `plcDisableTime` expires. |
| `0x40000006b0e1a6e4` | `plcDisableTime` | int (ms) | — | Cooldown duration in milliseconds for `plcDisableForTime`. |
| `0x4000000896914d57` | `plcAreaReplicate` | bool | 4,934 | Marks placeables whose state replicates area-wide. |
| `0x4000000a4fa14a25` | `plcHydraScript` | ref (`hyd.*`) | — | Hydra script executed on placeable lifecycle and use events. |
| `0x40000004ac4218f0` | `plcdynStartState` | string | — | Initial `dyn.*` state name when the placeable spawns. |
| `0x4000000a72fe543f` | `plcdynDisturbedState` | string | — | State entered while a player channels or interacts with the placeable. |
| `0x40000004ac4218f1` | `plcdynEndState` | string | — | State entered after interaction completes. |
| `0x40000004d5a13910` | `plcdynLootState` | string | — | State entered when a chest or container is looted. |
| `0x400000087545c31f` | `plcdynUnlockedState` | string | — | State entered when a locked door or container is unlocked. |
| `0x40000002f3c7c56f` | `plcStatePackage` | ref | — | Shared state-package definition. |
| `0x4000000dbd7c6f8d` | `plcStateObject` | string/ref | — | State override applied by `qstSpawners` or placeable definition. |
| `0x400000088aaba5da` | `plcRandomLockState` | bool | — | Indicates randomized lock state on spawn. |
| `0x40000004950f607a` | `dynObjectList` | list | — | Child visual pieces (`.gr2` meshes, `.fxspec` effects, and lights) of a `dyn.*` record. |
| `0x40000043b5e2c372` | `dynObjectStates` | map | — | Per-piece map of `state_name -> visibility/part_state`. A missing state key means that child piece is hidden in that state. |
| `0x40000004950f607c` | `dynStateNames` | map | — | Valid state names and child piece indices for the `dyn.*` object. |
| `0x400000411e8c7680` | `dynUsableStates` | map | 6,209 | Maps `state_name -> bool` controlling whether the player can interact with the placeable in that state. |
| `0x400000411e8c7681` | `dynScannableStates` | map | 261 | Maps `state_name -> bool` controlling whether the placeable can be scanned in that state. |
| `0x4000000d15e1ff74` | `dynStateToDoorEnum` | map | 1,335 | Maps `state_name -> door_enum` controlling whether the door blocks movement and navigation in that state. |
| `0x40000004a5db4db3` | `dynTransitions` | list | — | Authored state transitions (`start -> end`) that emit `On Custom:<state>` and `On Custom:<prev>-><state>`. |
| `0x4000000a4fa14a22` | `dynTransitionScript` | ref (`hyd.*`) | 7,992 | Hydra script invoked whenever a `dyn.*` state transition executes. |

### 3.5 Phases (`phs.*`) and quests (`qst.*`)

Live archives contain 2,181 `phs.*` records with the following access and lifecycle fields:

| GOM field ID | Field name | Runtime meaning |
| :--- | :--- | :--- |
| `0x4000000c5fa20568` | `phsNameID` | Localized display name of the phase. |
| `0x4000000424ed04cc` | `phsExitAreaID` | Destination area ID when leaving the phase. |
| `0x400000037f9e4ac0` | `phsExitMapNoteID` | Map note anchor for the phase exit. |
| `0x4000000424ed04cd` | `phsImplicitlyPhasedAreaID` | Area ID that is implicitly instanced by this phase. |
| `0x400000089daa9fb9` | `phsAlwaysEnter` | Allows entry regardless of mission requirements when `true`. |
| `0x4000001036f1a235` | `phsClassRequirements` | List of origin classes permitted to own or enter the phase. |
| `0x4000004c165d5dc0` | `phsRequiredLevel` | Minimum character level required to enter the phase. |
| `0x4000004e158074a8` | `phsAccessQuestIDs` | Quest IDs that grant entry (alongside `Normal`, `Hard`, `Solo`, `Master`, and `OnlySolo` difficulty variants). |
| `0x4000000a4e63e81d` | `phsConditionalHydraScript` | Hydra script executed on `On Enter`, `On Spinup`, `On Phase Needs Continue`, and `On Failure`. |
| `0x40000013e6178e85` | `phsHydraLockPass` | Gate flag set by the phase's Hydra script to unlock or lock entry. |

Mission steps in `qst.*` records carry four phasing fields:

- `0x4000000a731cd8be` (`qstSpawners`): Per-step map from `spn.*`, `enc.*`, or `plc.*` reference to a struct containing `0x400000005b20eaaa` (`Bool(true)` for shown; absent or `0x400000003aef5105` for hidden), `0x4000000dbd7c6f8d` (`plcStateObject` state override), and `0x40000034d36ca501` (`qstSpawnerVariable`).
- `0x4000001ce7814186` (`qstClientOnlySpawnerStatesList`) and `0x40000034d42a9fc9` (`qstStepClientOnlySpawnerStateVariableId`): Client-evaluated spawner visibility state overrides bound to a step variable.
- `0x400000307bd62590` and `0x400000307bd62591` (`qstInstancesGiveOnCompletion` and `qstInstancesTakeOnCompletion`): Phase-instance access grants and revocations on mission completion.

### 3.6 Hydra (`hyd.*`), conditions (`cnd.*`), and world-event prefixes

Live archives contain 35,968 `hyd.*` records and 21,497 `cnd.*` records.

- **Key visibility and state actions**: `Set Active` (24,636 uses), `Set Active and Owned` (4,044), `Set Visible` (149), `Set Dynamic Placeable State` (26,858), `Transition to State` (17,159), `Set State` (39), `Set Dyn Piece Visible` (1,928), `Set Dyn Piece Invisible` (1,891), `Reset Placeable` (824), `Reset Encounter` (1,228), `Deactivate Dispensed Encounter` (926), `Start Dynamic World Event` (359), `Stop Dynamic World Event` (89), `Contact Transition` (115), and `Set All Companions Status to Hidden` (5).
- **Key visibility and unlock conditions**: `Passes Conditional` (`cnd.*`, 4,287 uses), `Is In State` (15,362), `Is Faction` (2,826), `Is Phase Owner` (2,134), `Is Active` (1,266), `Is Class` (666), `Is Achievement Complete` (532), `Has Contact` (135), `Has Active Companion Character` (79), `Is Event Active` (66, using event tags such as `"Rakghoul_Alderaan"` and `"Ziost_4"`), and quest state checks (`is_on_quest`, `has_completed_quest`, `is_eligible_for_quest`).
- **World-event FQN prefixes (20 total)**: `enc.event.`, `spn.event.`, `plc.event.`, `hyd.event.`, `enc.events.`, `spn.events.`, `plc.events.`, `hyd.events.`, `enc.dynamic_events.`, `spn.dynamic_events.`, `plc.dynamic_events.`, `hyd.dynamic_events.`, `enc.world_event.`, `spn.world_event.`, `plc.world_event.`, `hyd.world_event.`, `enc.world_events.`, `spn.world_events.`, `plc.world_events.`, and `hyd.world_events.`.

### 3.7 Concrete live-data examples

1. **World-event spawners and placeables**: `spn.dynamic_events.hutta.jiguuna_cleanup.droid_console` (`e000b0ee6b41f657`) omits `spnAutoStart`, so it remains dormant until event or Hydra logic activates it. `enc.event.bounty_hunting.investigation.hutta.enc_hutta_shady_characters` (`e000cc9b325d2b57`) defines encounter slots `A` through `H` (`spn.event.bounty_hunting.*`) gated by event state. `plc.event.rakghoul.tunnels.imperial.holoterminal` pairs with Hydra condition `Is Event Active("Rakghoul_Alderaan")`.
2. **Client-gated alliance and expansion companions**: On the Jedi Knight ship (`spc_ps_jedi_knight`, area `4611686051284476033`), both `spn.companion.alliance.kira_carsen_ship` (`e000b33645ebee02`) and `spn.companion.kotfe.lana_beniko_ship` (`e0006774907fe4ab`) carry `spnClientVisibilityConditionalId = e000e3fe39b66db5` (`cnd.seasons.01.ep_1.has_completed_quest`). In the Alliance camp, `hyd.alliance.camp.fen_zeil.inst_contact_control` (`e00029a6b2a291f8`) handles `On Custom:hidden`, `On Custom:known`, and `On Custom:summonable` alongside `Has Contact("nco.galactic_seasons.season_2.fen_zeil")`.
3. **Server-only ship companion gating**: On `spc_ps_jedi_knight`, `spn.location.ship.jedi_knight.kira_carsen` (`e00051a04dccef95`), `spn.location.ship.jedi_knight.lord_scourge` (`e000b28ffc426943`), `spn.location.ship.generic.hk_51_rep` (`e0008aebda862ce7`), and `spn.location.ship.generic.fen_zeil` (`e00039d23e9c7c84`) all have `spnAutoStart = true` and carry no `spnClientVisibilityConditionalId` in the client GOM or `room.dat`. Their initial hiding is server-side only and requires `PhaseRule` entries in `data/quests/phases.txt`.
4. **Quest-phased NPCs**: `qst.location.korriban.class.sith_warrior.arm_yourself` (`e000e15c7bb9c0fb`), branch 1 step 1, sets `spn.location.korriban.class.sith_warrior.multi.overseer_tremel_intro` (`e000170104681252`) to `Bool(true)` (shown) and leaves `spn.location.korriban.class.sith_warrior.arm_yourself.ancient_warblade` (`e000c6e30875e5e1`) absent/false (hidden) in `qstSpawners`.
5. **Phased and state-toggled placeables**: `plc.location.korriban.class.sith_warrior.arm_yourself.ancient_warblade` (`e00039c2f97537fe`) points to `dyn.location.korriban.class.sith_warrior.arm_yourself.warblade` (`e000d57e0cf52a03`). In state `"On"`, `wep_quest_warblade.gr2` is visible and `dynUsableStates` has `{"On": true}`. Transitioning from `"On"` to `"Off"` hides the blade, leaves `kor_tomb_item_warblade_rack_no_blades.gr2` visible, disables interaction, and invokes `On Custom:Off` on `dynTransitionScript` `e000c74fe1f2e6ef`. Nearby, `dyn.location.korriban.class.sith_warrior.arm_yourself.arrival_port_shield_door` (`e0002c6f71779141`) toggles `env_kor_forcefield_trapezoid.fxspec` between `"On"` and `"Off"`.

---

## 4. Unified phasing and visibility architecture

### 4.1 Single authoritative `PhaseState` and pure `resolve_visibility`

All visibility decisions move to one pure function and pure `PhaseOverlay` state struct in `crates/swtor_story/src/phases.rs`, wrapped by one shared Bevy resource `PhaseState` in `crates/openhero_state/src/phases.rs`. No Hydra command, quest hook, or streamer may directly flip `npc.phased_out`, `Visibility`, `Game::phased_units`, or `Interactable::restricted` without going through `PhaseState`.

```mermaid
flowchart TD
    A["Archive Metadata (spnAutoStart, spnClientVisibilityConditionalId, nppIsInvisibleAppearance, plc/dyn fields)"] --> E["swtor_story::phases::resolve_visibility"]
    B["Quest Log & Companion Roster (sim::World)"] --> E
    C["PhaseRuleTable (data/quests/phases.txt)"] --> E
    D["PhaseState (Hydra overrides, ActiveWorldEvents, PlaceableLifecycleTimers, DynStates)"] --> E
    E --> F["Authoritative VisibilityDecision (visible, usable, blocks_collision, dyn_state)"]
    F --> G["Spawn-time init (show_area, stream_area_npcs, arm_area_enemies)"]
    F --> H["Single sync pass (sync_phase_visibility in Update)"]
    H --> I["Renderer & Bodies (Visibility::Hidden / Inherited)"]
    H --> J["Collision (Collision::set_instance_active)"]
    H --> K["Sim Units & Walk::foes (Game::phased_units)"]
    H --> L["Hover, Interact, Nameplates, Minimap, Patrols, Audio"]
```

`PhaseState` stores the mutable per-area runtime overlays:

- `area_id: String` — active area identifier; changing areas clears all per-area maps.
- `hydra_active: HashMap<String, HydraOverride>` — per-record overrides written by `Set Active`, `Activate`, `Spawn`, `Deactivate`, `Despawn`, `Set Active and Owned`, `Deactivate Dispensed Encounter`, and `Set Visible`. Each entry records `visible: bool`, `owner: Option<EntityId>`, and `set_at_epoch: u64`.
- `hydra_dyn_piece: HashMap<(String, String), bool>` — per-`(placeable_key, piece_name)` visibility overrides written by `Set Dyn Piece Visible` and `Set Dyn Piece Invisible`.
- `placeable_states: HashMap<String, String>` — current `dyn.*` state name per placeable, replacing the global static `PLACEABLE_STATES` mutex.
- `despawned_placeables: HashMap<u64, PlaceableTimer>` — active `plcDespawnOnUse` and `plcDisableOnUse` timers keyed by `Interactable::id` (`u64`).
- `active_world_events: HashSet<String>` — active world-event tags initialized from `OPENHERO_EVENTS` and updated at runtime by Hydra `Start Dynamic World Event` and `Stop Dynamic World Event`.
- `companions_hidden: bool` — set by `Set All Companions Status to Hidden`.
- `dirty_epoch: u64` — incremented whenever any overlay changes, so `sync_phase_visibility` runs in O(1) when nothing changed.

### 4.2 Exact precedence rules and conflict resolution

For any entity record `R` (spawner, encounter, NPC, or placeable), `resolve_visibility` evaluates seven ordered layers from highest priority to lowest priority. The first layer that returns `Some(bool)` determines the visibility result, with two absolute hard gates at the top and one veto gate at Layer 2.

1. **Hard gate — Invisible utility appearance**: If `nppIsInvisibleAppearance == true` on the NPC record, visibility is always `false` for body rendering, hover capsules, and nameplates, even if the entity remains active as a voice or trigger anchor.
2. **Hard gate — World-event gate**: If `is_event_content(R)` is `true` and `active_world_events` does not match `R` (and does not contain `"all"`), visibility is `false`. World-event spawners are still parsed only when either `OPENHERO_EVENTS` enables them or an area Hydra script references `Start Dynamic World Event` for that tag, so runtime event toggling works without bloating normal area loads.
3. **Layer 1 — Hydra runtime override (`PhaseState::hydra_active` and `companions_hidden`)**: If `companions_hidden` is `true` and `R` is a placed companion spawner, this layer returns `Some(false)`. Otherwise, explicit `Set Active`, `Spawn`, `Despawn`, `Deactivate`, or `Set Visible` overrides in `hydra_active` return `Some(visible)` and take precedence over all declarative rules until invalidated.
4. **Layer 2 — Client visibility condition veto (`spnClientVisibilityConditionalId`)**: When a spawner carries a `cnd.*` reference, `swtor_combat_data::conditions::evaluate_by_id` runs against the extended `PlayerContext` (quest log, class, faction, contacts, companion status, alignment, and world events). This layer acts as a veto gate. A `Some(false)` result returns `Some(false)` to hide the entity immediately. A `Some(true)` or `None` result returns `None` so evaluation falls through to Layers 3 through 5.
5. **Layer 3 — Declarative `PhaseRule` (`data/quests/phases.txt`)**: Evaluates rules matching `(area_id, record_pattern, required_class, required_contact, quest_name, min_step, max_step)`. This layer owns server-side-only rules such as unrecruited ship companions.
6. **Layer 4 — Mission step phasing (`Missions::phase`)**: Evaluates `qstSpawners` (`Current`, `HiddenEarlier`), `qstClientOnlySpawnerStatesList`, `phase_defaults` (`spnAutoStart` and `enc.*` slots), and `phased_in` defaults. When a `qstSpawners` entry also carries a `plcStateObject` state name, `resolve_visibility` returns that initial `dyn.*` state unless overridden by `PhaseState::placeable_states`.
7. **Layer 5 — Spawner or placeable default**: Returns `spnAutoStart` for spawners (defaulting to `false` when omitted on spawners referenced by quests/Hydra, and `true` for ambient non-phased spawners), and `true` for placeables (respecting `plcAlwaysVisible`).

**Invalidation and clearing triggers**:

- **Area switch (`unload_area` in `crates/viewer_area/src/area_switch.rs` and `hydra_runner::clear_area_state`)**: `unload_area(world: &mut World)` clears `hydra_active`, `hydra_dyn_piece`, `placeable_states`, `despawned_placeables`, and `PhasedPlaceables`, resets `companions_hidden` to `false`, and calls `hydra_runner::clear_area_state()`. `active_world_events` persists across area switches within the session.
- **Quest step advance**: When a mission step transitions from `S1` to `S2`, only `hydra_active` entries whose record is explicitly named in `S2`'s `qstSpawners` are cleared. All other Hydra overrides (such as encounter wave spawns inside a flashpoint) remain intact across unrelated quest ticks.
- **Companion unlock or contact status change**: Increments `PhaseState::dirty_epoch` immediately so `spnClientVisibilityConditionalId` (`Has Contact`) and `PhaseRule` (`required_contact`) re-evaluate on the same frame.
- **Hydra `Reset Encounter` or `Reset Placeable`**: Clears `hydra_active` and `placeable_states` entries for that encounter or placeable and restores its default state.
- **Hydra `Start Dynamic World Event` / `Stop Dynamic World Event`**: Mutates `active_world_events` and increments `dirty_epoch`.

### 4.3 Eliminating 1-frame pop-in and streaming races

Every spawn path evaluates `resolve_visibility` **before** inserting visible Bevy components or active `sim::Unit` entries.

1. **`show_area` (NPCs)**: `show_area` computes `visible = resolve_visibility(...)` before constructing each `viewer::state::Npc` and sets `npc.phased_out = !visible`. When `show_area` dresses an NPC within `npc_stream_radius()`, it spawns the `SkinnedBody` with `Visibility::Hidden` if `!visible` and `Visibility::Inherited` if `visible`.
2. **`stream_area_npcs` (`PendingAreaNpcs`)**: `stream_area_npcs` reads `npc.phased_out` (re-evaluated against the current `PhaseState`) before spawning the deferred `SkinnedBody`, so the entity receives its resolved `Visibility` before its first rendered frame.
3. **`arm_area_enemies` (`PendingAreaEnemies`)**: `arm_area_enemies` evaluates `resolve_visibility` before pushing the constructed `sim::Unit`. If the enemy is hidden, `arm_area_enemies` inserts the unit directly into `game.phased_units` instead of `game.world.units`, spawns its `Body` with `Visibility::Hidden`, and marks its `FoeWalk` inactive. No newly armed phased-out foe ever spends a tick in `game.world.units`.
4. **`show_area` (Placeables and `PhasedPlaceables`)**: `show_area` computes the initial `VisibilityDecision` (visibility, usability, collision active, and initial `dyn.*` state) when spawning every `plc.*` and `dyn.*` placeable. It registers each placeable in `PhasedPlaceables` with its entity handles, child piece handles, `PlaceableMarker` handle, `Interactable::id`, and `Collision` instance indices, sets initial `Visibility`, and calls `Collision::set_instance_active(idx, visible && blocks_walking)` before the first frame.
5. **Cutscene-freeze handling**: During `g.talk.is_some()`, `sync_phase_visibility` derives the active conversation cast from `Talk::npc` and `Talk::speaker_fqns` (in `crates/viewer/src/state.rs`) and freezes visibility changes only for entities matching that cast. Newly streamed background NPCs, enemies, and placeables outside the conversation cast still synchronize immediately so they never pop in behind a cutscene.

### 4.4 Subsystem enforcement for hidden and phased-out entities

Every viewer and simulation subsystem obeys the single visibility state produced by `sync_phase_visibility`:

- **Rendering**: `sync_phase_visibility` is the sole writer of `Visibility` for phased NPCs, foes, placeables, and `dyn.*` child pieces. It uses `Visibility::Hidden` when hidden and `Visibility::Inherited` when shown, removing the `Visibility::Visible` mismatch from `area_stream.rs`.
- **Animations**: The `viewer_bodies` pose and skeleton systems already skip `Visibility::Hidden` entities.
- **Collision**: `PhasedPlaceables` stores `collision_instances: Vec<usize>` and `blocks_walking: bool` for every placeable, door, and phase barrier. `sync_phase_visibility` calls `Collision::set_instance_active(idx, decision.visible && decision.blocks_collision)` with zero BVH rebuilds. `walk_collision` stops stripping `phase`, `barrier`, `forcefield`, `blocker`, and `story_gate` meshes indiscriminately, and instead registers barrier meshes that belong to a `dyn.*` placeable or `PhaseGateway` as toggleable collider instances while still skipping non-solid `design_helper` and `fade_portal` volumes.
- **Targeting and hover (`pick_under_cursor`)**: `pick_under_cursor` skips NPCs with `n.phased_out`, skips foes not in `game.world.units`, and skips `g.interactables` where `item.phased_out || item.restricted || g.destroyed_objects.contains(&item.id)`.
- **Interaction (`near_npc` and placeable use)**: `near_npc` skips phased-out NPCs, and placeable interaction skips interactables where `item.phased_out || item.restricted || !decision.usable`.
- **Nameplates (`sync_nameplates`)**: `sync_nameplates` continues to require `InheritedVisibility::get() == true` and living status in `game.world.units`, and it also skips `nppIsInvisibleAppearance` NPCs.
- **Quest markers and minimap (`sync_mission_markers`, `map_givers`, `panels_sync`, `PlaceableMarker`)**: These systems filter out every NPC with `n.phased_out`, every parked foe, and every `Interactable` with `item.phased_out || item.restricted || destroyed`. `sync_phase_visibility` also hides `PlaceableMarker` entities whenever their parent placeable is phased out, restricted, or in a cutscene.
- **Patrols and avoidance (`step_npc_patrols`)**: `step_npc_patrols` queries `&Visibility` alongside `NpcPatrol` and skips movement updates and avoidance-position pushes for hidden NPCs so phased-out actors never block living patrols.
- **`Walk::foes` and AI/combat ticks**: Parking a foe in `Game::phased_units` already halts `sim` AI and combat ticks. `sync_phase_visibility` also marks its `Walk::foes` entry `active = false` (skipping walk interpolation and collision avoidance in `viewer_combat`) and restores `active = true` when unparked.
- **Ambient audio and VFX**: The `AudioCommand` consumer in `crates/viewer_combat/src/combat_input.rs` and `sync_phase_visibility` check `InheritedVisibility::get()`, `phased_out`, and `phased_units` before forwarding `PlayBark`, `PlayAmbient`, or `StartLoopingSound` to `viewer_music`, and they stop active loops and particle emitters attached to phased-out entities.

### 4.5 Dynamic placeable states, timers, doors, and phase gateways

> **Update of 2026-12-29:** The code behind this section was replaced. `crates/viewer_area/src/area_triggers/phase_walls.rs` now finds an entrance by the kind of its trigger volume. The player's class and level, the active mission step and the phase's script decide whether the entrance is open. SWTOR's own green and red wall effects fill it, and a closed wall is solid from outside. The Hide Open Phase Walls option hides the green ones. The names `PhaseGateway`, `build_phase_gateways` and `step_phase_gateways` below no longer exist.

1. **Dynamic placeable (`dyn.*`) piece visibility and usability**:
   - `placeable_models_with_placements` parses `dynObjectList`, `dynObjectStates`, `dynUsableStates`, `dynScannableStates`, `dynStateToDoorEnum`, `plcAlwaysVisible`, `plcDespawnOnUse`, `plcDespawnTime`, `plcDisableOnUse`, `plcDisableForTime`, and `plcDisableTime` into a `PlaceableMeta` struct stored in `PhasedPlaceables`.
   - When a placeable's active `dyn.*` state changes (from `plcdynStartState`, `qstSpawners` `plcStateObject`, player interaction, or Hydra `Set Dynamic Placeable State` / `Transition to State`), `sync_phase_visibility` sets each child piece's `Visibility` from `dynObjectStates.get(state)` combined with any `hydra_dyn_piece` override.
   - Usability is gated by `dynUsableStates`: if `dynUsableStates` is non-empty, the placeable is interactable only when `dynUsableStates.get(current_state) == Some(&true)`.
   - Collision for doors and shields uses `dynStateToDoorEnum`: states mapped to closed or blocking activate `Collision::set_instance_active(..., true)` while open or off states deactivate it.
2. **Despawn and disable timers (`plcDespawnOnUse` and `plcDisableOnUse`)**:
   - After a placeable interaction completes, if `plcDespawnOnUse` is `true`, `PhaseState::despawned_placeables` records a `PlaceableTimer::Despawn { hide_at, respawn_at }`. The placeable hides (visuals, marker, hover, interaction, and collision) after `plcDespawnTime` ms (immediately if 0) and optionally respawns when a repeatable timer expires.
   - If `plcDisableOnUse` is `true`, `PhaseState::despawned_placeables` records `PlaceableTimer::Disable { reenable_at }`, setting `item.restricted = true` while leaving its mesh visible, and re-enables it after `plcDisableTime` ms when `plcDisableForTime` is `true`.
3. **`DoorLock` on dynamic doors**:
   - Each dynamic door carries `DoorLock`: `Unlocked`, `LockedCondition(u64)`, `LockedQuest { quest_id: u64, min_step: i64 }`, or `LockedHydra`.
   - Interacting with a locked door plays the locked door sound, keeps collision active, and prints a concise HUD reason naming the missing requirement. Hydra `Unlock`, `Lock`, and `Set State` update `DoorLock` and `placeable_states` atomically.
4. **`PhaseGateway` gating**:
   - `build_phase_gateways` links each gateway to its `PhaseRecord` (`phs.*`) and stores `always_enter`, `required_level`, `class_requirements`, `access_quest_ids`, `condition_id`, `conditional_hydra_script`, and `curtain_entity`.
   - Gateway eligibility re-evaluates on area load, quest log change, level change, and `phsHydraLockPass` change.
   - Eligible gateways render green (`0.12, 0.90, 0.38`) and trigger `area_exits::ask_trip` on entry. Ineligible gateways render red (`0.90, 0.16, 0.16`), keep their barrier collider active (or lock an adjacent diegetic door when `OPENHERO_DIEGETIC_PHASES=1`), refuse entry, and display the missing requirement in the HUD.

### 4.6 Companion visibility across starter planets, hubs, and class ships

Placed companion NPCs use three complementary mechanisms in order of authority:

1. **Client GOM condition (`spnClientVisibilityConditionalId`)**: Covers alliance and expansion ship companions (such as `spn.companion.alliance.kira_carsen_ship` and `spn.companion.kotfe.lana_beniko_ship`, both gated by `cnd.seasons.01.ep_1.has_completed_quest`). Evaluating `spnClientVisibilityConditionalId` in Layer 2 hides them automatically for characters who have not completed that story chapter.
2. **Hydra contact controllers**: Covers contact-driven companions (such as `hyd.alliance.camp.fen_zeil.inst_contact_control` using `Has Contact` and `On Custom:hidden` / `known` / `summonable`). Implementing `Contact Transition` and `Set All Companions Status to Hidden` routes these directly through `PhaseState::hydra_active` and `PhaseState::companions_hidden`.
3. **Declarative `PhaseRule` table (`data/quests/phases.txt`)**: Covers class-story companions on the eight player ships and hubs whose spawners have `spnAutoStart = true` and no `spnClientVisibilityConditionalId` (such as `spn.location.ship.jedi_knight.kira_carsen`, `lord_scourge`, `hk_51_rep`, and `fen_zeil`). Each rule specifies the ship area ID, spawner pattern, required origin class (optional), and required companion contact or quest step, hiding the companion until unlocked in `game.world.companions()` or `game.world.quests`.

### 4.7 Persistence rules

| State | Persistence scope | Storage location |
| :--- | :--- | :--- |
| Active and completed quests, step variables, `qstSpawners` history | Persistent across saves and area reloads | `quests.txt` (`sim::quests::Log`) |
| Companion roster (unlocked, contact status, influence, role, summoned) | Persistent across saves and area reloads | `quests.txt` (`sim::World::companions`) |
| Character origin class, faction, level, alignment | Persistent across saves and area reloads | `character.txt` / `quests.txt` |
| Unlocked travel points and area history | Persistent across saves and area reloads | `travel.txt` |
| `OPENHERO_EVENTS` / active world-event tags | Session-wide across area switches (overridable by CLI/env and Hydra) | `PhaseState::active_world_events` (not written to per-character save unless tied to `WorldEventLog`) |
| `hydra_active`, `hydra_dyn_piece`, `placeable_states`, `despawned_placeables`, `DoorLock` Hydra locks, `phsHydraLockPass`, `companions_hidden`, `HydraWorldState`, timers, counters | Per-area instance; cleared completely on `unload_area` and `hydra_runner::clear_area_state()` | `PhaseState` and `viewer_area::hydra_runner` |

---

## 5. Ordered implementation work packages

Each work package below is ordered by dependency, leaves the workspace compiling and passing tests, and targets exact current crates and files.

### PNP-1 Pure visibility resolver, `PhaseOverlay`, `PhaseRuleTable`, and `PlayerContext` extensions

```yaml
id: PNP-1
title: Pure visibility resolver, PhaseOverlay, PhaseRuleTable, and PlayerContext extensions
status: pending
depends_on: []
files:
  - crates/swtor_story/src/phases.rs
  - crates/swtor_story/src/lib.rs
  - crates/swtor_combat_data/src/conditions.rs
  - data/quests/phases.txt
symbols:
  - PhaseRule
  - PhaseRuleTable
  - PhaseOverlay
  - HydraOverride
  - PlaceableTimer
  - VisibilityInput
  - VisibilityDecision
  - resolve_visibility
  - PlayerContext
data_files:
  - data/quests/phases.txt
verification:
  - cargo test -p swtor_story phases
  - cargo test -p swtor_combat_data conditions
```

1. Create `crates/swtor_story/src/phases.rs` and export it from `crates/swtor_story/src/lib.rs`.
2. Define the pure, Bevy-free `PhaseOverlay` struct (`area_id`, `hydra_active`, `hydra_dyn_piece`, `placeable_states`, `despawned_placeables: HashMap<u64, PlaceableTimer>`, `active_world_events`, `companions_hidden`, `dirty_epoch`), `PhaseRule`, and `PhaseRuleTable::parse` for `data/quests/phases.txt`.
3. Extend `swtor_combat_data::conditions::PlayerContext` (`crates/swtor_combat_data/src/conditions.rs`) with quest-log completion/progress lookups, unlocked companion/contact IDs, alignment, and active world-event tags so `evaluate_by_id` can evaluate `spnClientVisibilityConditionalId` predicates such as `cnd.seasons.01.ep_1.has_completed_quest`.
4. Implement `VisibilityInput`, `VisibilityDecision` (`visible`, `usable`, `blocks_collision`, `dyn_state`), and `resolve_visibility` enforcing the exact 7-layer precedence order from Section 4.2.
5. Populate `data/quests/phases.txt` with initial rules hiding unrecruited class-story and generic companions on all eight class ships (including `spc_ps_jedi_knight` rules for `kira_carsen`, `lord_scourge`, `hk_51_rep`, and `fen_zeil`).

### PNP-2 Archive parser extensions for spawner, NPC, and placeable visibility metadata

```yaml
id: PNP-2
title: Archive parser extensions for spawner, NPC, and placeable visibility metadata
status: pending
depends_on: []
files:
  - crates/swtor_world/src/catalog.rs
  - crates/swtor_world/src/spawners.rs
  - crates/swtor_story/src/placeables.rs
  - crates/swtor_story/src/quests.rs
symbols:
  - SpawnerVisibilityMeta
  - PrototypeCatalog::spawner_visibility_meta
  - PlaceableMeta
  - DynPieceState
  - Missions::phase_state_object
data_files: []
verification:
  - cargo test -p swtor_world catalog
  - cargo test -p swtor_story placeables
  - cargo test -p swtor_story quests
```

1. Because `crates/swtor_world/src/spawners.rs` reads only `area.dat` and `room.dat` without opening `client.gom`, add `SpawnerVisibilityMeta` and `PrototypeCatalog::spawner_visibility_meta` in `crates/swtor_world/src/catalog.rs` (and enrich `Spawner` when a catalog is supplied) to decode `spnClientVisibilityConditionalId` (`0x400000429b5d2c09`), `spnAutoStart` (`0x40000000293dbe27`), `spnDifficultyLevelFlags` (`0x400000110d71700e`), and `nppIsInvisibleAppearance` (`0x4000004e6243cad8`).
2. In `crates/swtor_story/src/placeables.rs`, decode `plcAlwaysVisible`, `plcDespawnOnUse`, `plcDespawnTime`, `plcDisableOnUse`, `plcDisableForTime`, `plcDisableTime`, `plcdynStartState`, `plcdynDisturbedState`, `plcdynEndState`, `dynObjectStates`, `dynUsableStates`, `dynScannableStates`, and `dynStateToDoorEnum` into `PlaceableMeta`.
3. In `crates/swtor_story/src/quests.rs`, preserve `plcStateObject` (`0x4000000dbd7c6f8d`) from `qstSpawners` entries and expose `Missions::phase_state_object(&self, record: &str, log: &Log) -> Option<&str>` alongside `Missions::records_named_on_step` for targeted Hydra override invalidation.

### PNP-3 Shared `PhaseState`, `PhasedPlaceables`, and `DoorLock` resources

```yaml
id: PNP-3
title: Shared PhaseState, PhasedPlaceables, and DoorLock resources
status: pending
depends_on:
  - PNP-1
  - PNP-2
files:
  - crates/openhero_state/src/phases.rs
  - crates/openhero_state/src/lib.rs
  - crates/viewer/src/state.rs
  - crates/viewer_area/src/area_switch.rs
symbols:
  - PhaseState
  - PhasedPlaceables
  - PhasedPlaceableEntry
  - DoorLock
  - FoeWalk::active
  - unload_area
data_files: []
verification:
  - cargo test -p openhero_state phases
```

1. Add `crates/openhero_state/src/phases.rs` defining `#[derive(Resource)] pub struct PhaseState(pub swtor_story::phases::PhaseOverlay)` alongside `PhasedPlaceables`, `PhasedPlaceableEntry` (record, `Interactable::id`, root entity, child piece entities by name, `PlaceableMarker` entity, `PlaceableMeta`, `collision_instances`, `blocks_walking`, `DoorLock`).
2. Add `phased_out: bool` to `play::interact::Interactable` (or mirror it on `PhasedPlaceableEntry` and `Interactable`) and `active: bool` to `FoeWalk` in `crates/viewer/src/state.rs`.
3. Clear all per-area fields of `PhaseState` and `PhasedPlaceables` inside `unload_area(world: &mut World)` in `crates/viewer_area/src/area_switch.rs` alongside its existing call to `hydra_runner::clear_area_state()`.

### PNP-4 Route Hydra commands and conditions through `PhaseState`

```yaml
id: PNP-4
title: Route Hydra commands and conditions through PhaseState
status: pending
depends_on:
  - PNP-3
files:
  - crates/viewer_area/src/hydra/commands.rs
  - crates/viewer_area/src/hydra/conditions.rs
  - crates/viewer_area/src/hydra_runner.rs
  - crates/viewer_area/src/area_stream.rs
  - crates/viewer_area/src/area_triggers.rs
  - crates/openhero/src/object_scripts.rs
symbols:
  - apply_active_state
  - apply_placeable_state
  - test_condition_with_ctx
  - EvalContext::from_world
data_files: []
verification:
  - cargo test -p viewer_area hydra
```

1. Update `apply_active_state`, `Set Visible`, `Set Dyn Piece Visible`, `Set Dyn Piece Invisible`, `Set Dynamic Placeable State`, `Transition to State`, `Reset Placeable`, `Reset Encounter`, `Deactivate Dispensed Encounter`, and `Set Active and Owned` to write exclusively into `PhaseState` instead of directly mutating `npc.phased_out`, `Visibility`, `Game::phased_units`, or `Interactable::restricted`.
2. Implement missing Hydra actions: `Start Dynamic World Event`, `Stop Dynamic World Event`, `Set All Companions Status to Hidden`, and `Contact Transition`.
3. Implement `Is Event Active` in `crates/viewer_area/src/hydra/conditions.rs` against `PhaseState::active_world_events`, and replace legacy `EvalContext::minimal` calls in `evaluate_volume_event` (`area_triggers.rs`) and `run_script_on_use` (`object_scripts.rs`) with `EvalContext::from_world`.
4. Store `Set Active and Owned` ownership on `HydraOverride::owner` instead of dropping it in the stubbed `WorldCommand::SetActiveAndOwned` branch.

### PNP-5 Unified `sync_phase_visibility` pass and zero-pop-in spawn initialization

```yaml
id: PNP-5
title: Unified sync_phase_visibility pass and zero-pop-in spawn initialization
status: pending
depends_on:
  - PNP-3
  - PNP-4
files:
  - crates/openhero/src/mission_markers.rs
  - crates/viewer_area/src/area_stream.rs
  - crates/viewer_combat/src/armory.rs
symbols:
  - sync_phase_visibility
  - show_area
  - stream_area_npcs
  - arm_area_enemies
data_files: []
verification:
  - cargo test -p openhero mission_markers
  - cargo test -p viewer_area area_stream
```

1. Replace `apply_phasing` in `crates/openhero/src/mission_markers.rs` with `sync_phase_visibility`, which evaluates `resolve_visibility` for every `Npc`, `foe_spawner`, and `PhasedPlaceableEntry` whenever `(log, companions, npcs.len(), foe_spawners.len(), aliases.len(), phase_state.dirty_epoch)` changes.
2. Clear `PhaseState::hydra_active` entries only for records explicitly named on a newly entered quest step (`Missions::records_named_on_step`), preserving all other Hydra overrides.
3. Evaluate `resolve_visibility` at spawn time in `show_area` (NPCs and placeables), `stream_area_npcs` (`PendingAreaNpcs`), and `arm_area_enemies` (`PendingAreaEnemies`) so hidden entities spawn directly with `Visibility::Hidden`, `phased_out = true`, inactive colliders, and parked units in `Game::phased_units`.
4. Narrow the cutscene visibility freeze so it derives the active conversation cast from `Talk::npc` and `Talk::speaker_fqns` and freezes only those entities rather than skipping the entire area.

### PNP-6 Subsystem enforcement for patrols, hover, minimap, `Walk::foes`, and audio

```yaml
id: PNP-6
title: Subsystem enforcement for patrols, hover, minimap, Walk::foes, and audio
status: pending
depends_on:
  - PNP-5
files:
  - crates/viewer_area/src/area_stream.rs
  - crates/viewer_combat/src/combat_input.rs
  - crates/openhero/src/flash/panels_sync.rs
  - crates/openhero/src/flash/sync.rs
  - crates/openhero/src/mission_markers.rs
symbols:
  - step_npc_patrols
  - pick_under_cursor
  - sync_nameplates
  - sync_panels
data_files: []
verification:
  - cargo test -p viewer_combat combat_input
  - cargo test -p openhero flash
```

1. In `step_npc_patrols` (`crates/viewer_area/src/area_stream.rs`), query `&Visibility` and skip patrol movement and avoidance registration when `*vis == Visibility::Hidden`.
2. In `pick_under_cursor` (`crates/viewer_combat/src/combat_input.rs`), skip `g.interactables` entries where `item.phased_out || item.restricted || g.destroyed_objects.contains(&item.id)`.
3. In `panels_sync` (`crates/openhero/src/flash/panels_sync.rs`), filter out `g.interactables` where `item.phased_out || item.restricted || destroyed`.
4. In `sync_nameplates` (`crates/openhero/src/flash/sync.rs`), skip NPCs flagged with `nppIsInvisibleAppearance`.
5. In `viewer_combat`, skip walk updates and avoidance for `FoeWalk` entries where `!foe.active`.
6. In `crates/viewer_combat/src/combat_input.rs` (where `AudioCommand` entries `PlayBark`, `PlayAmbient`, and `StartLoopingSound` are consumed) and `sync_phase_visibility`, suppress and stop entity-attached ambient audio and barks for hidden NPCs, parked foes, and phased-out placeables before forwarding commands to `viewer_music`.

### PNP-7 Dynamic placeable states, usability gating, and despawn/disable timers

```yaml
id: PNP-7
title: Dynamic placeable states, usability gating, and despawn/disable timers
status: pending
depends_on:
  - PNP-5
  - PNP-6
files:
  - crates/viewer_area/src/area_stream.rs
  - crates/viewer_combat/src/combat_input.rs
  - crates/openhero/src/mission_markers.rs
symbols:
  - tick_placeable_timers
  - sync_dyn_placeable_pieces
  - mission_objects_usable
data_files: []
verification:
  - cargo test -p viewer_combat combat_input
```

1. Drive every `dyn.*` child piece's `Visibility` from `dynObjectStates[current_state]` merged with `PhaseState::hydra_dyn_piece`, replacing the `ClosedOnly`/`OpenOnly` binary-only toggle for multi-state objects while keeping doors backward-compatible.
2. Merge `dynUsableStates` and `dynScannableStates` into usability gating alongside `mission_objects_usable`, and hide `PlaceableMarker` posts whenever the placeable is phased out, restricted, or unusable.
3. Add `tick_placeable_timers` to process `plcDespawnOnUse` / `plcDespawnTime` and `plcDisableOnUse` / `plcDisableForTime` / `plcDisableTime` after interaction completion, toggling visuals, usability, and `Collision::set_instance_active`.

### PNP-8 `DoorLock` and `PhaseGateway` eligibility gating with barrier collision

```yaml
id: PNP-8
title: DoorLock and PhaseGateway eligibility gating with barrier collision
status: pending
depends_on:
  - PNP-5
  - PNP-7
files:
  - crates/fmt_swtor/src/gom/known.rs
  - crates/viewer_area/src/area_triggers.rs
  - crates/viewer_area/src/area_stream.rs
  - crates/viewer_combat/src/combat_input.rs
  - crates/swtor_combat_data/src/conditions.rs
symbols:
  - PhaseRecord
  - PhaseGateway
  - build_phase_gateways
  - step_phase_gateways
  - DoorLock
  - walk_collision
data_files: []
verification:
  - cargo test -p fmt_swtor phase
  - cargo test -p viewer_area area_triggers
```

1. Extend `fmt_swtor::gom::known::PhaseRecord` (`crates/fmt_swtor/src/gom/known.rs`) to decode `phsConditionalHydraScript`, `phsHydraLockPass`, and difficulty-specific `*AccessQuestIDs` (`Normal`, `Hard`, `Solo`, `Master`, `OnlySolo`).
2. Link each `PhaseGateway` to its `PhaseRecord` (`phs.*`) in `build_phase_gateways` and store `always_enter`, `required_level`, `class_requirements`, `access_quest_ids`, `condition_id`, `phsHydraLockPass`, `curtain_entity`, and `collider_instances`.
3. Evaluate eligibility on area load and whenever `quests::Log`, player level, or `PhaseState::dirty_epoch` changes. Update curtain color (green when eligible, red when ineligible) and toggle barrier collision via `Collision::set_instance_active`.
4. Update `walk_collision` so `phase`, `barrier`, `forcefield`, `blocker`, and `story_gate` meshes that belong to a tracked `dyn.*` placeable or `PhaseGateway` remain toggleable collider instances instead of being stripped unconditionally.
5. Wire `DoorLock` evaluation on interact and Hydra `Lock` / `Unlock` / `Set State` commands with locked-door refusal sound and HUD message.

### PNP-9 Trigger volume re-evaluation and `hydCompiledConditionList` parity

```yaml
id: PNP-9
title: Trigger volume re-evaluation and hydCompiledConditionList parity
status: pending
depends_on:
  - PNP-4
  - PNP-8
files:
  - crates/viewer_area/src/area_triggers.rs
  - crates/viewer_area/src/hydra/conditions.rs
symbols:
  - walk_into_triggers
  - eval_compiled_condition_list
data_files: []
verification:
  - cargo test -p viewer_area area_triggers
  - cargo test -p viewer_area hydra
```

1. In `walk_into_triggers`, re-evaluate `On Enter` for any trigger volume the player is currently standing inside whenever `quests::Log` or `PhaseState::dirty_epoch` changes, respecting `hydTriggerDeactivateFor` and cooldown timers.
2. Implement postfix `hydCompiledConditionList` execution in `crates/viewer_area/src/hydra/conditions.rs` per `HYDRA-PARITY-SPEC.md` Section 2.2 so compiled condition trees take precedence over flat `hydConditions`.

### PNP-10 Live-archive CLI trace harness for phasing verification

```yaml
id: PNP-10
title: Live-archive CLI trace harness for phasing verification
status: pending
depends_on:
  - PNP-5
  - PNP-7
  - PNP-8
files:
  - crates/cli/src/phase_trace.rs
  - crates/cli/src/main.rs
symbols:
  - phase_trace::run
data_files: []
verification:
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- phase-trace --all
```

1. Add `tor phase-trace` in `crates/cli/src/phase_trace.rs` that loads real `.tor` archives through the compiled `swtor_world`, `swtor_story` (using the pure `PhaseOverlay` and `resolve_visibility`), and `swtor_combat_data` pipeline without pulling Bevy or `openhero_state` into `cli`. Print the exact resolved `VisibilityDecision`, `dyn.*` piece map, collider active state, usability, and `PhaseGateway` eligibility for each scripted lifecycle step in Section 6.2.

---

## 6. Verification plan

### 6.1 Unit and integration tests

- **`swtor_story::phases` unit tests**: Verify `PhaseRuleTable` parsing, wildcard matching, class/contact/step bounds, targeted Hydra invalidation, and all seven precedence layers (`nppIsInvisibleAppearance > world-event gate > Hydra override / companions_hidden > spnClientVisibilityConditionalId veto > PhaseRule > Missions::phase > default`).
- **`openhero_state::phases` unit tests**: Verify `PhaseState` wrapper delegation and full clearing on `unload_area`.
- **`viewer_area` and `viewer_combat` integration tests**:
  - Verify zero 1-frame pop-in: spawning a phased-out NPC, enemy, or placeable produces `Visibility::Hidden`, `phased_out = true`, parked unit in `Game::phased_units`, `FoeWalk::active = false`, and `Collision::set_instance_active(..., false)` before the first `Update` tick.
  - Verify hidden NPCs do not move in `step_npc_patrols` and do not push avoidance.
  - Verify restricted, phased-out, and destroyed `Interactable`s are excluded from `pick_under_cursor` and `panels_sync`.
  - Verify `plcDespawnOnUse` and `plcDisableOnUse` timers transition visuals, usability, and collision accurately.
  - Verify `PhaseGateway` red-to-green transitions and `DoorLock` refusal messages.

### 6.2 Five live `.tor` archive traces through the compiled engine pipeline

Run every trace under `systemd-run --user --scope -p MemoryMax=4G` through the compiled `tor phase-trace` command and verify the runtime values in the viewer.

#### Trace 1: World-event NPC and placeable (Hutta and Rakghoul event)

- **Records**: `spn.dynamic_events.hutta.jiguuna_cleanup.droid_console` (`e000b0ee6b41f657`), `enc.event.bounty_hunting.investigation.hutta.enc_hutta_shady_characters` (`e000cc9b325d2b57`), and `plc.event.rakghoul.tunnels.imperial.holoterminal`.
- **Phase A (default, `OPENHERO_EVENTS` unset)**:
  - `resolve_visibility` returns `visible = false`, `usable = false`, `blocks_collision = false` at Hard Gate 2 (world-event gate).
  - Zero `Npc`, `sim::Unit`, `Interactable`, collider, nameplate, or minimap marker entries are active.
  - Hydra `Is Event Active("Rakghoul_Alderaan")` evaluates to `false`.
- **Phase B (`OPENHERO_EVENTS=bounty_hunting,Rakghoul_Alderaan` or Hydra `Start Dynamic World Event`)**:
  - `enc_hutta_shady_characters` passes Hard Gate 2 and spawns its encounter slots (`A`–`H`) into `game.world.units` with `Visibility::Inherited`, active `FoeWalk`, hover capsules, and nameplates.
  - `droid_console` still omits `spnAutoStart`, so it stays dormant (`visible = false`) until a Hydra `Set Active(true)` command activates it.
  - `Is Event Active("Rakghoul_Alderaan")` evaluates to `true`.

#### Trace 2: Unlocked versus locked companion (Jedi Knight class ship `spc_ps_jedi_knight`)

- **Records**: `spn.companion.alliance.kira_carsen_ship` (`e000b33645ebee02`, gated by `spnClientVisibilityConditionalId = e000e3fe39b66db5`) and `spn.location.ship.jedi_knight.kira_carsen` (`e00051a04dccef95`, `spnAutoStart = true`, gated by `data/quests/phases.txt` `PhaseRule`).
- **Phase A (fresh Level 1 Jedi Knight, Kira not recruited, KOTFE Chapter 1 not completed)**:
  - `kira_carsen_ship` fails Layer 2 because `spnClientVisibilityConditionalId` returns `false`. It spawns with `phased_out = true` and `Visibility::Hidden`, and it is excluded from `pick_under_cursor`, `near_npc`, `sync_nameplates`, `panels_sync`, and `step_npc_patrols`.
  - `kira_carsen` fails Layer 3 because its `PhaseRule` requires Kira to be unlocked. It spawns on frame 0 with `phased_out = true` and `Visibility::Hidden` with zero pop-in, and it is excluded from all interaction, nameplate, and patrol systems.
- **Phase B (Kira unlocked in `game.world.companions()` via `Grant Companion` or quest completion)**:
  - `PhaseState::dirty_epoch` increments.
  - `kira_carsen` passes Layer 3 (`visible = true`), transitions to `phased_out = false` and `Visibility::Inherited`, and becomes hoverable, talkable, and visible on nameplates and minimap.
  - `kira_carsen_ship` remains `Visibility::Hidden` because KOTFE Chapter 1 is still incomplete.

#### Trace 3: Quest-phased NPC (Korriban Sith Warrior `arm_yourself`)

- **Records**: `qst.location.korriban.class.sith_warrior.arm_yourself` (`e000e15c7bb9c0fb`) and `spn.location.korriban.class.sith_warrior.multi.overseer_tremel_intro` (`e000170104681252`).
- **Phase A (Branch 1 Step 1 active)**:
  - `qstSpawners` maps `overseer_tremel_intro` to `Bool(true)`.
  - `resolve_visibility` returns `visible = true` at Layer 4.
  - Tremel's intro spawner spawns with `phased_out = false`, `Visibility::Inherited`, active `near_npc` talk prompt, quest marker, and nameplate.
- **Phase B (Step advances past Tremel's intro step; no current step names `overseer_tremel_intro`)**:
  - `resolve_visibility` returns `visible = false` at Layer 4 (`phased_in` default).
  - Tremel's intro body switches to `Visibility::Hidden` once the conversation closes (not mid-cutscene), `phased_out = true`, and drops from `pick_under_cursor`, `near_npc`, `sync_nameplates`, `sync_mission_markers`, and `step_npc_patrols`.

#### Trace 4: Phased and state-toggled world item (Korriban `ancient_warblade`)

- **Records**: `plc.location.korriban.class.sith_warrior.arm_yourself.ancient_warblade` (`e00039c2f97537fe`) -> `dyn.location.korriban.class.sith_warrior.arm_yourself.warblade` (`e000d57e0cf52a03`).
- **Phase A (Step 1, before reaching the tomb step)**:
  - `qstSpawners` hides `ancient_warblade`.
  - `PhasedPlaceables` spawns it with `Visibility::Hidden`, `Interactable::phased_out = true`, `Interactable::restricted = true`, `PlaceableMarker` hidden, hover capsule absent, minimap marker absent, and collider inactive.
- **Phase B (Step reaches the tomb pickup step, `dyn.*` state `"On"`)**:
  - `resolve_visibility` returns `visible = true`, `dyn_state = "On"`.
  - Child piece `wep_quest_warblade.gr2` is `Visibility::Inherited`; `dynUsableStates["On"] == true` enables interaction, hover capsule, and quest marker.
- **Phase C (Player uses the rack; transitions `"On" -> "Off"`)**:
  - `PhaseState::placeable_states` updates to `"Off"`.
  - `wep_quest_warblade.gr2` switches to `Visibility::Hidden`; `kor_tomb_item_warblade_rack_no_blades.gr2` remains `Visibility::Inherited`.
  - `dynUsableStates.get("Off")` is absent/false, so `Interactable::restricted` becomes `true`, hover capsule and minimap marker disappear, and `dynTransitionScript` `e000c74fe1f2e6ef` fires `On Custom:Off`.

#### Trace 5: Hydra-toggled shield door and survival across unrelated quest ticks

- **Records**: `dyn.location.korriban.class.sith_warrior.arm_yourself.arrival_port_shield_door` (`e0002c6f71779141`).
- **Phase A (Initial state `"On"`)**:
  - `env_kor_forcefield_trapezoid.fxspec` piece is `Visibility::Inherited`.
  - `dynStateToDoorEnum["On"]` maps to blocking, so `Collision::set_instance_active(idx, true)` blocks player movement through the doorway.
- **Phase B (Hydra executes `Set Dynamic Placeable State("Off")` or `Set Active(false)`)**:
  - `PhaseState::placeable_states` updates to `"Off"` (and `hydra_active` records the override).
  - `env_kor_forcefield_trapezoid.fxspec` switches to `Visibility::Hidden`.
  - `Collision::set_instance_active(idx, false)` clears the doorway collider with zero BVH rebuild.
- **Phase C (An unrelated side quest ticks or completes in `quests::Log`)**:
  - `sync_phase_visibility` runs because `quests::Log` changed.
  - Because the unrelated quest step does not name `arrival_port_shield_door`, `sync_phase_visibility` preserves its `PhaseState` override. The shield remains in state `"Off"`, stays `Visibility::Hidden`, and remains passable.

---

## 7. Explicit legacy code audit, inferences, and open unknowns

### 7.1 Legacy code paths touched, replaced, or left unaudited

| Symbol and file | Current behavior | Planned disposition |
| :--- | :--- | :--- |
| `apply_phasing` (`crates/openhero/src/mission_markers.rs:246`) | Recomputes `npc.phased_out` and `Game::phased_units` directly, overwriting Hydra and skipping during `g.talk.is_some()`. | **Replaced** by `sync_phase_visibility` in `PNP-5`. |
| `apply_active_state` (`crates/viewer_area/src/hydra/commands.rs:229`) | Directly mutates `npc.phased_out`, `phased_units`, and `interactables[i].restricted`. | **Replaced** by `PhaseState::set_hydra_active` in `PNP-4`. |
| `VisibilityCommand::SetVisible` / `SetDynPieceVisible` (`crates/viewer_area/src/area_stream.rs:780`) | Directly writes `Visibility::Visible` / `Visibility::Hidden` and `npc.phased_out`, ignoring collision and interactables. | **Replaced** by `PhaseState` updates consumed by `sync_phase_visibility` in `PNP-4` and `PNP-5`. |
| `PLACEABLE_STATES` global static (`crates/viewer_area/src/hydra_runner.rs`) | Process-global mutex synced by `sync_hydra_placeable_states` (`combat_input.rs:1088`). | **Replaced** by `PhaseState::placeable_states` in `PNP-4`. |
| `walk_collision` path-substring filter (`crates/viewer_area/src/area_stream.rs:3204`) | Unconditionally strips `phase`, `barrier`, `forcefield`, `blocker`, and `story_gate` meshes from collision. | **Replaced** for tracked `dyn.*` and `PhaseGateway` colliders in `PNP-8`; non-solid `design_helper` and `fade_portal` stripping remains. |
| `evaluate_volume_event` (`crates/viewer_area/src/area_triggers.rs:154`) and `run_script_on_use` (`crates/openhero/src/object_scripts.rs:134`) | Call legacy `select_group` with `EvalContext::minimal`. | **Replaced** with `EvalContext::from_world` in `PNP-4`. |
| `step_npc_patrols` (`crates/viewer_area/src/area_stream.rs:300`) | Moves hidden NPCs and pushes them into patrol avoidance. | **Fixed** in `PNP-6`. |
| `WorldEventLog` (`crates/swtor_story/src/save.rs`) | Persists story/galaxy outcomes in `legacy/world_events.txt`; not wired to spawner visibility. | **Left unaudited** in this plan; remains separate from seasonal/dynamic `OPENHERO_EVENTS` until legacy-wide galaxy phasing is designed. |
| `SimPopNpc` (`crates/viewer_area/src/pop.rs`) | Spawns ambient hub filler NPCs when `sim_pop` is enabled. | **Left unaudited** except confirming it remains disabled inside story phase areas. |
| `WorldCommand::GiveItems` / `TakeItems` (`crates/viewer_combat/src/combat_input.rs:6072`) | Log-only stubs without inventory bag mutation. | **Left unaudited** in this plan; tracked under economy and inventory workstreams. |
| `WorldCommand::StartPhaseTimedRun` and `WorldCommand::ContactUpdate` (`crates/viewer_combat/src/combat_input.rs:6072-6100`) | Log-only stubs (companion state mutations already run earlier via `apply_companion_command` in `commands.rs`). | **Left unaudited** in this plan; timed-run HUD countdowns belong to flashpoint/operation polish, and `ContactUpdate` logging stays as diagnostic output. |
| `Prime Contacts`, `Prime Quest State`, `Is Attack Wave`, `Is Waiting For Owner` | Unimplemented Hydra actions and conditions returning `None`. | **Left unaudited** in this plan; deferred to later Hydra parity passes (`Prime*` are server warm-up hooks; `Is Attack Wave` and `Is Waiting For Owner` pair with encounter wave/ownership extensions). |
| `Start/End Raid Event`, `Apply Raid State`, `Is Raid State Applied`, `Is Raid Event Active`, `Has Stronghold Key`, `Is Alien`, `Is Body Type`, `Is Achievement Complete` | Unimplemented Hydra actions and conditions returning `None`. | **Left unaudited** in this plan; deferred to operation, stronghold, and achievement slices. |

### 7.2 Explicit inferences and server-side unknowns

1. **Class-ship and hub companion initial visibility**: Client `.tor` archives do not encode why ship companions such as `spn.location.ship.jedi_knight.kira_carsen`, `lord_scourge`, `hk_51_rep`, and `fen_zeil` start hidden despite having `spnAutoStart = true` and no `spnClientVisibilityConditionalId`. OpenHero infers their visibility from `PhaseRule` entries in `data/quests/phases.txt` keyed to companion recruitment state and mission progress.
2. **Hydra override invalidation on quest step advance**: Clearing a `PhaseState::hydra_active` entry only when the newly entered quest step explicitly names that record in `qstSpawners` is an OpenHero design inference so flashpoint encounter waves are not clobbered by unrelated quest ticks while mission-driven replacements still take effect.
3. **`On Heartbeat` and `On GlobalHeartbeat` cadence**: The 1.0-second interval in `area_triggers.rs` is an inference because retail server heartbeat rates are absent from client archives.
4. **`On Perceive` detection cone and distance**: Approximated by `sim` aggro detection; retail server perception parameters are unverified.
5. **`hydCompiledConditionList` divergence**: Whether any live Hydra script's compiled postfix program diverges from its flat `hydConditions` plus `hydConditionOperator` representation is not yet verified across all 35,968 live scripts; `PNP-9` adopts the compiled list as authoritative per `HYDRA-PARITY-SPEC.md`.
6. **`Deactivate Dispensed Encounter` and `Set Attack Wave`**: Whether retail maintains a separate dispensed-spawner flag or server-only wave tables beyond `brain.active_wave` is unverified.
7. **Repeatable `plcDespawnTime` respawn behavior**: When `plcDespawnOnUse` is `true` and `plcDespawnTime` is non-zero, whether the value always represents a post-use delay before hiding or a respawn timer for gatherable/repeatable objects must be verified per object category during `PNP-7` live traces.
