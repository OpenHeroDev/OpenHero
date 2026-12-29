---
schema_version: 1
id: quest-phasing-content-plan
title: Quest phasing, starting-planet mission chains, flashpoints, and content pipeline
created: 2026-12-21
status: pending
slices:
  - 7
  - 10
  - 11
  - 12
  - 13
depends_on:
  - commit: 01eda11
    description: Hydra end-to-end decoding and runtime merged into main
rollout_order:
  - WP-5.1
  - WP-5.2
  - WP-1.1
  - WP-1.2
  - WP-2.1
  - WP-2.2
  - WP-2.3
  - WP-3.1
  - WP-3.2
  - WP-3.3
  - WP-4.1
  - WP-4.2
  - WP-1.3
  - WP-5.3
---

# Quest phasing, starting-planet mission chains, flashpoints, and content pipeline

> **Status on 29 December 2026: mostly built.** Most `status: pending` lines below were never updated.
>
> - **Built:** WP-1.1, WP-1.2 (as phase walls, see the note there), WP-2.1, WP-2.2, WP-2.3, WP-3.2, WP-4.1, WP-5.1 (`tor quest --check --json`), WP-5.2 (`tor planet`) and WP-5.3 (`tor diff`).
> - **Partly built:** WP-3.1 and WP-3.3. `tor story` lists a class story's missions, `tor quest --check` always covers the eight starting class stories, and `tor quest --walk` walks one mission. Nothing walks a whole chain.
> - **Not started:** WP-1.3 (diegetic phase gates) and WP-4.2 (the end-to-end audit of the Esseles and the Black Talon).

This plan covers the non-combat world-state, story progression, flashpoint, and content-verification work for OpenHero. Every work package uses consistent YAML metadata blocks so scripts and agents can track status, dependencies, files, symbols, and verification commands.

## Baseline on main

Several foundational pieces from earlier design documents already exist in the repository.

- NPC and foe phasing already runs in `crates/openhero/src/mission_markers.rs` using `Missions::phase` in `crates/swtor_story/src/quests.rs`. It sets `npc.phased_out` and parks hidden enemies in `Game::phased_units`.
- Hydra event execution and visibility queues already run in `crates/viewer_area/src/hydra_runner.rs`, `crates/viewer_area/src/hydra/commands.rs`, `crates/viewer_area/src/hydra/queues.rs`, and `crates/viewer_area/src/area_stream.rs`. They handle `On Enter`, `On Exit`, `On Spinup`, `On Heartbeat`, `On Phase Needs Continue`, `Set Active`, `Set Visible`, and `Set Dyn Piece Visible`.
- Zero-rebuild collision toggling already exists in `Collision::set_instance_active` in `crates/swtor_world/src/collision.rs`. Toggleable doors already call it in `crates/viewer_area/src/area_stream.rs` and `crates/viewer_combat/src/combat_input.rs`.
- Phase records and gateways already decode `PhaseRecord` (`phs.*`) in `crates/fmt_swtor/src/gom/known.rs`, build `PhaseGateway` curtains in `crates/viewer_area/src/area_triggers.rs`, and grant area-entry flashpoint missions via `grant_entered_area_quests`.
- Class story tracking and CLI checks already exist in `crates/swtor_story/src/story.rs`, `crates/openhero/src/story.rs`, `crates/cli/src/story.rs`, `tor quest --check`, and `tor coverage` in `crates/cli/src/main.rs`.

---

## Workstream 1 Unified phase visibility and phase gateways

The goal of Workstream 1 is to make every NPC, enemy spawner, placeable, and phase gateway respond accurately to quest steps, `phs.*` records, `cnd.*` conditions, Hydra commands, and declarative overrides without clobbering one another.

### WP-1.1 Coordinate mission phasing, PhaseRule overrides, and Hydra visibility

```yaml
id: WP-1.1
title: Coordinate mission phasing, PhaseRule overrides, and Hydra visibility
workstream: 1
status: pending
depends_on: []
files:
  - crates/swtor_story/src/phases.rs
  - crates/swtor_world/src/lib.rs
  - crates/openhero/src/mission_markers.rs
  - crates/viewer_area/src/hydra/commands.rs
  - crates/viewer_area/src/area_stream.rs
  - crates/openhero/src/main.rs
  - data/quests/phases.txt
symbols:
  - PhaseRule
  - PhaseRuleTable
  - PhaseState
  - PhasedPlaceables
  - Missions::phase
  - Collision::set_instance_active
  - Game::phased_units
data_files:
  - data/quests/phases.txt
verification:
  - cargo test -p swtor_world phases
  - cargo test -p openhero mission_markers
```

Currently, `crates/openhero/src/mission_markers.rs` recomputes `npc.phased_out = missions.phase(&npc.record, &log) == Some(false)` whenever the quest log or NPC count changes. That overwrites any `Set Active` or `Set Visible` change that a Hydra script applied earlier in the same area.

1. Add a layered visibility model in a new module `crates/swtor_story/src/phases.rs` and export it from `crates/swtor_world/src/lib.rs`.
   - Define `PhaseRule` with fields `area_id`, `record_pattern`, `required_class`, `quest_name`, `min_step`, `max_step`, and `visible_when_matched`.
   - Parse `data/quests/phases.txt` into a `PhaseRuleTable` that evaluates cleanly in pure Rust with unit tests.
   - Populate initial rules for known server-only phasing gaps, starting with hiding unrecruited companions on all eight class ships.
2. Track Hydra overrides separately from quest-step phasing on `Game` in `crates/openhero/src/main.rs` or in a dedicated `PhaseState` resource.
   - Store `hydra_visibility: HashMap<String, bool>` updated by `Set Active`, `Activate`, `Deactivate`, `Spawn`, `Despawn`, and `Set Visible` in `crates/viewer_area/src/hydra/commands.rs` and `crates/viewer_area/src/area_stream.rs`.
   - Clear `hydra_visibility` when changing areas, and clear per-record entries only when a quest step that explicitly mentions that record changes.
   - Compute final visibility as `hydra_override.or(phase_rule_override).or(missions.phase(...)).unwrap_or(true)`.
3. Extend phasing to placeables (`plc.*` and `dyn.*`) in `crates/openhero/src/mission_markers.rs` and `crates/viewer_area/src/area_stream.rs`.
   - Store each spawned placeable's record name, entity handle, and optional `Collision` instance index in a `PhasedPlaceables` index.
   - When `quests::Log` changes, evaluate the same visibility chain for placeables, toggle their Bevy `Visibility`, toggle their interactability, and call `Collision::set_instance_active` with `visible && blocks_walking` so phased barriers and terminals appear and disappear with accurate collision.

Acceptance criteria:
- Unit tests verify `PhaseRuleTable` parsing and the precedence order `Hydra override > PhaseRule > Missions::phase > default`.
- Hydra `Spawn` and `Despawn` changes persist when `quests::Log` ticks unrelated tasks.
- Unrecruited ship companions stay hidden until their recruitment step is reached.

---

### WP-1.2 Gate PhaseGateway entry on PhaseRecord and ConditionRecord

> **Update of 2026-12-29:** The code behind this section was replaced. `crates/viewer_area/src/area_triggers/phase_walls.rs` now finds an entrance by the kind of its trigger volume. The player's class and level, the active mission step and the phase's script decide whether the entrance is open. SWTOR's own green and red wall effects fill it, and a closed wall is solid from outside. The Hide Open Phase Walls option hides the green ones. The names `PhaseGateway`, `build_phase_gateways` and `step_phase_gateways` below no longer exist.

```yaml
id: WP-1.2
title: Gate PhaseGateway entry on PhaseRecord and ConditionRecord
workstream: 1
status: pending
depends_on:
  - WP-1.1
files:
  - crates/viewer_area/src/area_triggers.rs
  - crates/swtor_combat_data/src/conditions.rs
  - crates/fmt_swtor/src/gom/known.rs
symbols:
  - PhaseGateway
  - PhaseRecord
  - build_phase_gateways
  - step_phase_gateways
  - conditions::evaluate_by_id
data_files: []
verification:
  - cargo test -p openhero area_triggers
```

Currently, `build_phase_gateways` in `crates/viewer_area/src/area_triggers.rs` draws every phase doorway as a glowing green curtain and immediately fires `area_exits::ask_trip` when the player walks into it.

1. Link each `PhaseGateway` to its `PhaseRecord` (`phs.*`) during area load.
   - Match gateways to `phs.*` records by `exit_area_id`, destination area ID, or a `phs.*` name stem matching the map note or trigger.
   - Store `phase_record: Option<PhaseRecord>`, `condition_id: Option<u64>`, `required_level: Option<u32>`, `always_enter: bool`, and `curtain_entity: Option<Entity>` on `PhaseGateway`.
2. Evaluate gateway eligibility on area load and whenever `quests::Log` or player level changes.
   - A gateway is eligible when `always_enter` is true, or when the player meets `required_level`, holds an active mission pointing into `dest_area` or passes `conditions::evaluate_by_id`, and is not blocked by a `PhaseRule`.
   - Update the curtain material color dynamically so eligible gateways glow green (`0.12, 0.90, 0.38`) and ineligible gateways glow red (`0.90, 0.16, 0.16`).
   - In `step_phase_gateways`, refuse the trip when a gateway is ineligible and push a clear HUD message naming the requirement.

Acceptance criteria:
- Unit tests verify `PhaseGateway` eligibility evaluation and red-to-green state transitions.
- Walking into an ineligible red gateway does not trigger an area switch and displays the missing requirement in the HUD.

---

### WP-1.3 Optional diegetic phase gates

```yaml
id: WP-1.3
title: Optional diegetic phase gates
workstream: 1
status: pending
depends_on:
  - WP-1.2
  - WP-2.1
files:
  - crates/swtor_story/src/phases.rs
  - crates/viewer_area/src/area_triggers.rs
  - crates/viewer_area/src/area_stream.rs
  - crates/openhero/src/config.rs
  - data/quests/phase_blockers.txt
symbols:
  - Collision::floor_under
  - Collision::set_instance_active
data_files:
  - data/quests/phase_blockers.txt
verification:
  - cargo test -p swtor_world phases
  - cargo test -p openhero area_triggers
```

Implement the opt-in design from `docs/DIEGETIC-PHASE-GATES-DESIGN.md` behind the config flag `OPENHERO_DIEGETIC_PHASES=1` and an Options toggle, off by default.

1. Add context classification in `crates/swtor_story/src/phases.rs`.
   - Inspect each gateway's room name and nearby props within 5 metres to classify the opening into one of five contexts: existing `dyn.*` door within 1.5 metres, interior doorway or corridor, cave or mine, ruins or temple, or outdoor camp or street.
   - Support hand-authored overrides in `data/quests/phase_blockers.txt` keyed by `(area_id, gateway_name)`.
2. Spawn and toggle blockers in `crates/viewer_area/src/area_triggers.rs` and `crates/viewer_area/src/area_stream.rs`.
   - When the option is enabled and a gateway is ineligible, hide the glowing red curtain.
   - If a `dyn.*` door already sits within 1.5 metres, lock that door closed instead of spawning new geometry.
   - Otherwise, spawn a local tileset door, boulder cluster, stone slab, or barricade snapped to the ground with `Collision::floor_under`, and register its collider instance so flipping eligibility toggles both visibility and `Collision::set_instance_active` with zero BVH rebuild.
   - Show a contextual interact prompt when the player approaches or presses interact on a closed blocker.

Acceptance criteria:
- Unit tests cover all five room and prop context categories.
- When `OPENHERO_DIEGETIC_PHASES=1` is unset, stock glowing curtains render unchanged.

---

## Workstream 2 Interactive placeables, locked doors, and open-path platforms

The goal of Workstream 2 is to close the remaining interactive world mechanics that starting-planet quests and flashpoints depend on.

### WP-2.1 Condition-locked dynamic doors

```yaml
id: WP-2.1
title: Condition-locked dynamic doors
workstream: 2
status: pending
depends_on:
  - WP-1.1
files:
  - crates/viewer_area/src/area_stream.rs
  - crates/viewer_combat/src/combat_input.rs
  - crates/viewer_area/src/hydra/commands.rs
  - crates/swtor_story/src/placeables.rs
symbols:
  - DoorLock
  - placeable_visuals_for_state
  - Collision::set_instance_active
data_files: []
verification:
  - cargo test -p openhero area_stream
```

1. Add a `DoorLock` enum (`Unlocked`, `LockedCondition(u64)`, `LockedQuest { quest_id, step }`, `LockedHydra`) on dynamic door entries in `crates/viewer_area/src/area_stream.rs` and `crates/viewer_combat/src/combat_input.rs`.
2. Wire lock evaluation on player interact (`F` or right-click) and on Hydra `Set State`, `Unlock`, and `Lock` commands.
   - If the door is locked, refuse to open it, play the locked UI or door sound, and display a brief reason in the HUD.
   - If the door is unlocked, toggle its open state, update its visuals via `placeable_visuals_for_state`, and toggle `Collision::set_instance_active`.

Acceptance criteria:
- Locked doors remain impassable and show a refusal message until their condition, quest step, or Hydra unlock fires.

---

### WP-2.2 Open-path moving platforms and elevators

```yaml
id: WP-2.2
title: Open-path moving platforms and elevators
workstream: 2
status: pending
depends_on: []
files:
  - crates/swtor_story/src/placeables.rs
  - crates/swtor_world/src/collision.rs
  - crates/viewer_area/src/area_stream.rs
symbols:
  - placeable_loops
  - placeable_platforms
  - Collision
data_files: []
verification:
  - cargo test -p swtor_world placeables
  - cargo test -p swtor_world collision
```

Written, with library tests, and not yet tried in the game. The path timing is in `crates/swtor_world/src/platforms.rs`, the lifts are read by `placeable_platforms` in `crates/swtor_story/src/placeables.rs`, and `Collision` keeps them apart from its fixed geometry. `Walk::advance_platforms` carries the player, companions and enemies. The estimates it makes are in [section 8.1 of the emulator cross-reference](EMULATOR-CROSS-REFERENCE.md#81-lifts-and-moving-platforms-in-openhero).

Before this, `placeable_loops` drove only closed circular paths. Many SWTOR lifts travel back and forth along open two-point or multi-point `pth.*` paths.

1. Extend `placeable_loops` or add `placeable_platforms` in `crates/swtor_story/src/placeables.rs` to parse open `pth.*` paths with ping-pong timing and dwell pauses at each endpoint.
2. Drive platform motion and player carry in `crates/viewer_area/src/area_stream.rs` and `crates/swtor_world/src/collision.rs`.
   - Update the platform transform each frame and apply the horizontal and vertical delta to the player capsule whenever the player stands on that platform's collider instance.
   - Store moving-platform transforms in a lightweight side table or interior-mutable transform array so updating a platform each frame never triggers `Arc::make_mut` to clone the static world BVH.

Acceptance criteria:
- Unit tests verify ping-pong path interpolation, endpoint dwell pauses, and player-carry deltas without cloning the static world BVH.

---

### WP-2.3 Quest interactables with channel bars

```yaml
id: WP-2.3
title: Quest interactables with channel bars
workstream: 2
status: pending
depends_on:
  - WP-1.1
files:
  - crates/viewer_combat/src/combat_input.rs
  - crates/openhero/src/object_scripts.rs
  - crates/openhero/src/story.rs
symbols:
  - quests::Log
data_files: []
verification:
  - cargo test -p openhero object_scripts
```

1. Verify and unify `plc.*` quest terminal interactions in `crates/viewer_combat/src/combat_input.rs` and `crates/openhero/src/object_scripts.rs`.
   - When a placeable matches an active mission task, run its interact channel time, play the interact animation, tick `quests::Log`, fire its Hydra `On Use` or `On Interact` script, and save `quests.txt`.

Acceptance criteria:
- Interacting with a quest terminal runs a channel bar, advances the matching task, triggers its Hydra script, and persists to `quests.txt`.

---

## Workstream 3 Starting-planet class mission chains

The goal of Workstream 3 is to make all eight origin class stories playable from character start through departure from Tython, Ord Mantell, Korriban, and Hutta with no broken handoffs, missing triggers, or stuck steps.

### WP-3.1 Audit all eight class_start entry points and Story::chain graphs

```yaml
id: WP-3.1
title: Audit all eight class_start entry points and Story::chain graphs
workstream: 3
status: pending
depends_on:
  - WP-5.1
  - WP-5.2
files:
  - crates/swtor_story/src/story.rs
  - crates/openhero/src/story.rs
  - crates/viewer_area/src/hydra/commands.rs
  - data/quests/grants.txt
symbols:
  - class_start
  - Story::chain
  - StoryStart
data_files:
  - data/quests/grants.txt
verification:
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story jedi_knight --steps
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story jedi_wizard --steps
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story trooper --steps
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story smuggler --steps
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story sith_warrior --steps
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story sith_sorcerer --steps
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story bounty_hunter --steps
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story spy --steps
```

1. Run `tor story <class> --steps` across all eight classes (`jedi_knight`, `jedi_wizard`, `trooper`, `smuggler`, `sith_warrior`, `sith_sorcerer`, `bounty_hunter`, `spy`) against the retail install.
2. Fix every `class_start` failure in `crates/swtor_story/src/story.rs` and `crates/openhero/src/story.rs`.
   - Verify each class resolves its starting area, arrival spawn point, intro NPC, intro conversation, and starting mission step.
   - Ensure the intro ambush conversation fires reliably once the area and NPC finish streaming.
3. Close every gap marked as having no conversation handoff on the starting planets.
   - Inspect each gap to determine whether the grant happens through a Hydra `Grant Quest` script, an area-entry trigger, a terminal interaction, or a server-only hook.
   - Wire any unhandled Hydra `Grant Quest` and `Advance Quest` actions into `crates/viewer_area/src/hydra/commands.rs`.
   - Add a declarative fallback table `data/quests/grants.txt` loaded by `crates/swtor_story/src/story.rs` only for server-only grants that do not exist in `cnv.*` or `hyd.*`.

Acceptance criteria:
- All eight classes resolve `class_start` cleanly.
- Zero broken mission-to-mission links remain across Tython, Ord Mantell, Korriban, and Hutta.

---

### WP-3.2 Quest variables, branch transitions, and mission rewards

```yaml
id: WP-3.2
title: Quest variables, branch transitions, and mission rewards
workstream: 3
status: pending
depends_on:
  - WP-3.1
files:
  - crates/sim/src/quests.rs
  - crates/swtor_story/src/story.rs
  - crates/swtor_story/src/quest_rewards.rs
  - crates/viewer_area/src/area_triggers.rs
  - crates/openhero/src/story.rs
symbols:
  - sim::quests::Log
  - story::apply_node
data_files: []
verification:
  - cargo test -p sim quests
  - cargo test -p swtor_world story
```

1. Handle non-tracking `cnvActionQuest` variables in `crates/swtor_story/src/story.rs` and `crates/viewer_area/src/area_triggers.rs`.
   - Currently, variables that do not match `qstTaskTrackingItemId` are logged and ignored.
   - Store arbitrary quest variables per `(quest_id, var_name)` in `sim::quests::Log` and serialize them to `quests.txt` so downstream `cnd.*` checks, conversation node conditions, and Hydra scripts can read them.
2. Persist Light/Dark alignment and companion approval deltas from conversation nodes into save state (`quests.txt` or `character.txt`) so alignment-gated dialogue branches work across sessions.
3. Verify mission rewards and contacts in `crates/swtor_story/src/quest_rewards.rs`.
   - Confirm that completing every starting-planet mission grants its XP, credits, and selectable reward items cleanly through the Mission Reward UI without stalling or soft-locking the turn-in conversation.

Acceptance criteria:
- Unit tests verify arbitrary quest variable storage and `quests.txt` round-trip serialization in `sim::quests::Log`.
- Every starting-planet mission turn-in completes its reward flow without soft-locking.

---

### WP-3.3 Automated headless mission-chain walker

```yaml
id: WP-3.3
title: Automated headless mission-chain walker
workstream: 3
status: pending
depends_on:
  - WP-3.1
  - WP-3.2
files:
  - crates/cli/src/story.rs
  - crates/swtor_story/src/story.rs
symbols:
  - story::show
data_files:
  - data/quests/grants.txt
verification:
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story jedi_knight --simulate
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- story sith_warrior --simulate
```

1. Add a headless chain simulator (`tor story <class> --simulate`) in `crates/cli/src/story.rs`.
   - For each mission on the starting planet, walk every step and verify that every task has at least one reachable completion source in the install: a placed enemy spawner, a placed interactive object, a conversation node, a Hydra trigger volume, or a `data/quests/grants.txt` entry.
   - Report every unreachable task, missing spawner, or unlinked conversation so all eight starting planets can be audited in seconds without launching the viewer.

Acceptance criteria:
- `tor story <class> --simulate` runs across all eight classes and exits cleanly with zero unreachable starting-planet tasks.

---

## Workstream 4 First complete authored flashpoints

The goal of Workstream 4 is to deliver Slice 11 by making the Esseles and the Black Talon playable from Fleet boarding through final boss defeat and exit shuttle.

### WP-4.1 Flashpoint entry, area-entry mission grant, and exit transitions

```yaml
id: WP-4.1
title: Flashpoint entry, area-entry mission grant, and exit transitions
workstream: 4
status: pending
depends_on:
  - WP-1.2
  - WP-2.1
files:
  - crates/viewer_area/src/area_exits.rs
  - crates/viewer_area/src/area_triggers.rs
  - crates/swtor_story/src/quests.rs
symbols:
  - grant_entered_area_quests
  - area_exits::ask_trip
  - step_phase_gateways
data_files: []
verification:
  - cargo test -p openhero area_triggers
```

1. Verify boarding and departure transitions from Republic Fleet to the Esseles and from Imperial Fleet to the Black Talon via `crates/viewer_area/src/area_exits.rs` and `crates/viewer_area/src/area_triggers.rs`.
2. Confirm `grant_entered_area_quests` starts the flashpoint mission at the correct step and branch, and confirm that finishing the final conversation unlocks the exit shuttle to Coruscant or Fleet for the Esseles and Dromund Kaas or Fleet for the Black Talon.

Acceptance criteria:
- Entering either flashpoint grants the flashpoint mission at its initial step, and completing the final debrief unlocks the exit shuttle.

---

### WP-4.2 End-to-end step audit of the Esseles and the Black Talon

```yaml
id: WP-4.2
title: End-to-end step audit of the Esseles and the Black Talon
workstream: 4
status: pending
depends_on:
  - WP-1.1
  - WP-2.1
  - WP-2.2
  - WP-2.3
  - WP-3.2
  - WP-4.1
  - WP-5.2
files:
  - crates/viewer_area/src/hydra/commands.rs
  - crates/viewer_area/src/hydra_runner.rs
  - crates/openhero/src/mission_markers.rs
  - crates/viewer_area/src/area_stream.rs
  - data/quests/phases.txt
  - data/quests/grants.txt
symbols:
  - Missions::phase
  - DoorLock
data_files:
  - data/quests/phases.txt
  - data/quests/grants.txt
verification:
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- planet esseles
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- planet black_talon
```

1. Run `tor quest` and `tor coverage` (via `tor planet`) on the Esseles and Black Talon area IDs to list every mission step, branch, conversation, Hydra script, door, elevator, and boss spawner.
2. Trace and fix every scripted encounter beat across both flashpoints.
   - For the Esseles, verify the First Officer Haken briefing, the Ambassador Asara Light/Dark engineering branch split, Lieutenant Isric, Ironfist, the shuttle bay doors and lifts, the ISS-7 Guardian Droid, Vokk, and the bridge debrief.
   - For the Black Talon, verify the Captain Orzik briefing Light/Dark branch split, Boarding Party wave triggers, GXR-5 Sabotage Droid, Sergeant Melik, Yadira Ban, the General's chamber doors, and the final shuttle debrief.
3. Keep all fixes data-driven in general Hydra command handling, `Missions::phase`, door or platform mechanics, or small `data/quests/` tables rather than flashpoint-specific Rust branches.

Acceptance criteria:
- Both flashpoints complete from Fleet boarding through final shuttle exit in live viewer playtests without manual console skips.

---

## Workstream 5 Content pipeline for sweeps, planet reports, and patch diffing

The goal of Workstream 5 is to deliver Slice 13 by turning content coverage from manual spot checks into repeatable, diffable CLI reports across the entire game.

### WP-5.1 Upgrade tor quest --check with JSON output and deep verification

```yaml
id: WP-5.1
title: Upgrade tor quest --check with JSON output and deep verification
workstream: 5
status: pending
depends_on: []
files:
  - crates/cli/src/main.rs
  - crates/cli/src/json.rs
  - crates/swtor_story/src/quests.rs
symbols:
  - Missions::load
data_files: []
verification:
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- quest --check --json
```

Extend `tor quest --check` in `crates/cli/src/main.rs` with `--json` output and four deeper checks.

1. Task reachability: verify every kill, interact, and talk task resolves to at least one existing GOM record and placed spawner.
2. Conversation links: verify every quest's grant and end nodes exist in `cnv.*` and carry valid voice banks where expected.
3. Phase and Hydra references: verify every `phs.*` and `hyd.*` reference tied to the mission decodes cleanly without unknown critical actions.
4. Reward resolution: verify reward item IDs resolve in the item catalog and string IDs resolve in `str.qst`.

Acceptance criteria:
- `tor quest --check --json` emits valid structured JSON covering every mission in the install and flags unreachable tasks, missing voices, and unresolved rewards.

---

### WP-5.2 Add tor planet unified coverage report

```yaml
id: WP-5.2
title: Add tor planet unified coverage report
workstream: 5
status: pending
depends_on:
  - WP-5.1
files:
  - crates/cli/src/planet.rs
  - crates/cli/src/main.rs
  - crates/cli/src/content.rs
symbols:
  - content::Content
data_files: []
verification:
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- planet tython --json
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- planet ord_mantell --json
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- planet korriban --json
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- planet hutta --json
```

Add a new CLI module `crates/cli/src/planet.rs` that aggregates every area belonging to a planet (main zone, class phases, heroics, orbital station, and flashpoints) into one report.

- Summarize missions: total, fully resolved, and missions with missing titles, task lines, or unreachable tasks.
- Summarize conversations: total, voiced count, and missing `.acb` voice banks.
- Summarize spawners: total creatures and placeables, resolved head count, and unresolved spawners with reasons by reusing `crates/cli/src/content.rs`.
- Summarize Hydra and phases: active trigger volumes, phase gateways, `phs.*` records, and any unimplemented Hydra actions referenced on that planet.
- Print summary scores per planet so progress across Tython, Ord Mantell, Korriban, Hutta, Coruscant, and Dromund Kaas is measurable in one table.

Acceptance criteria:
- `tor planet <name> [--json]` produces a deterministic report covering all areas of the named planet.

---

### WP-5.3 Add tor diff for patch and regression comparison

```yaml
id: WP-5.3
title: Add tor diff for patch and regression comparison
workstream: 5
status: done
depends_on:
  - WP-5.1
  - WP-5.2
files:
  - crates/cli/src/report_diff.rs
  - crates/cli/src/main.rs
symbols:
  - diff::compare
data_files: []
verification:
  - cargo test -p cli diff
```

Add a new CLI module `crates/cli/src/report_diff.rs` that compares two JSON snapshots produced by `tor quest --check --json` or `tor planet --json` after a SWTOR game update or an OpenHero code change.

- Report regressions where previously resolved records, heads, voices, or tasks now fail.
- Report improvements where previously failing items now resolve.
- Report content changes including added or removed missions, areas, spawners, or changed archive versions and manifests.
- Exit with a non-zero status code when `--fail-on-regression` is passed so patch checks can run automatically.

Acceptance criteria:
- Unit tests verify regression detection, improvement reporting, and `--fail-on-regression` exit codes on synthetic JSON snapshots.

---

## Key risks and constraints

- **Hydra versus mission phasing overwrites:** If `mission_markers.rs` overwrites `npc.phased_out` on any `quests::Log` tick, Hydra `Spawn` and `Despawn` waves inside flashpoints will vanish mid-encounter. `WP-1.1` must land before flashpoint testing.
- **Unmapped server-side triggers:** Some starting-planet and flashpoint transitions live only in server `SCPT` scripts. Keep every workaround in small, human-readable `data/quests/*.txt` files and log whenever a fallback fires so real client-data solutions can replace them later.
- **Collision synchronization on dynamic doors and lifts:** `Collision` is held behind an `Arc<Collision>`. If a moving platform updates every frame while another system clones that `Arc`, `Arc::make_mut` will clone the entire world BVH every frame. Keep moving-platform transforms in a lightweight side table or interior-mutable transform array rather than mutating the static BVH `Arc` per frame.
- **Multi-area memory retention:** Playing through a starting planet into Fleet and into a flashpoint exercises multiple area switches in one session. Verify that `PhasedPlaceables`, `hydra_visibility`, and `Triggers` clear completely on every `AreaTransition`.
- **Archive tooling memory limits:** Run all live-archive `tor` commands under `systemd-run --user --scope -p MemoryMax=4G` rather than `ulimit -v`, because address-space limits break memory-mapped `.tor` archives.
- **Build rules:** Build the viewer inside the `kjk-dev` container using `scripts/viewer-quick.sh` with `CARGO_TARGET_DIR=target-box`, and do not change Bevy features, `RUSTFLAGS`, or the linker.
