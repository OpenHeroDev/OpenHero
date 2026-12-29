# Reconstructing Quest Hooks, Phase Visibility, & Interactive Placeables

> **Status on 29 December 2026: built, mostly from the game's own data instead of the proposed tables.** `data/quests/grants.txt` and `data/quests/choices.txt` do not exist. `data/quests/phases.txt` does.
>
> - **Mission hooks, grants and rewards:** `crates/swtor_story/src/quests.rs`, `quest_rewards.rs` beside it, and the Hydra runner (`crates/viewer_area/src/hydra`).
> - **Phases:** `crates/swtor_story/src/phases.rs`.
> - **Doors, objects and lifts:** `crates/openhero_state/src/phases.rs`, `crates/viewer_area/src/area_stream/object_use.rs`, `crates/swtor_world/src/platforms.rs` and `crates/viewer_area/src/elevators.rs`.
>
> The compiled scripts are no longer unreadable: `fmt_swtor::scpt` reads their layout. OpenHero does not run them.

Design plan for reconstructing SWTOR's server-side Hydra/quest hooks, `phs.*` phase visibility, and interactive `plc.*`/`dyn.*` placeables (doors, terminals, elevators) from local client GOM records, `cnd.*` condition trees, and compact declarative tables (Slices 7, 10, 11).

---

## 1. Local Client Data vs. Server-Side Data

### Available Locally in Client `.tor` / GOM Archives
- **Missions (`qst.*`, `crates/swtor_story/src/quests.rs`):** Titles, levels, flags, steps, task descriptions (`.stb`), and `kill`/`talk` task bindings (`Missions::kills`, `Missions::talks`).
- **Conversations (`cnv.*`, `crates/fmt_swtor/src/cnv.rs`):** Full dialogue trees, speaker actors, branch conditions (`ConditionRecord`, `known.rs:1984`), and link nodes.
- **Phases & Conditions (`phs.*`, `cnd.*`, `crates/fmt_swtor/src/gom/known.rs:1984, 2277`):** `PhaseRecord` and `ConditionRecord` definitions plus `crates/swtor_combat_data/src/conditions.rs` evaluation.
- **Placeables & Paths (`plc.*`, `dyn.*`, `pth.*`, `crates/swtor_story/src/placeables.rs`):** Placeable anchors, `blocks_walking` (`placeables.rs:129`), `PatrolPathRecord` (`known.rs:2079`), and `placeable_loops` (`placeables.rs:65`).

### Server-Side Only (Absent from Client Files)
- Encrypted `SCPT` bytecode and Hydra event hooks (`docs/DATA-UNKNOWNS.md:11`, `docs/DATA-STATUS.md:286`)
- Exact dialogue-node → mission-grant, Light/Dark alignment delta, companion approval delta, and quest reward payouts
- Server-side `dyn.*` door/elevator trigger-to-target links and phase-gating predicates on spawners

---

## 2. Reconstruction Model & Code Attachment Points

### A. Quest Grants, Rewards, & Alignment (`crates/swtor_story/src/quests.rs`, `crates/sim/src/quests.rs`)
- **Inferring grants & completions:** Pair `cnv.*` conversation FQNs with `qst.*` FQNs and `Missions::talks` targets so starting/finishing a conversation at a matching step automatically grants or advances the mission.
- **Quest rewards:** Derive default XP and credit payouts from `(mission.level, mission.flags)` (Class / Planetary / Heroic / Flashpoint) using `data/combat/progression.txt`, with item rewards pulled from `ItemCatalog` (`docs/LOOT-TABLES-RECONSTRUCTION-DESIGN.md`) or explicit overrides in `data/quests/grants.txt`.
- **Light/Dark & Companion Influence:** Parse dialogue wheel alignment/affection hints where present in `cnv.*`, supplemented by `data/quests/choices.txt` and Lua hooks (`docs/MODDING-SUPPORT-DESIGN.md §6`) for bespoke story branches.

### B. Phase Visibility & Dynamic Spawners (`crates/swtor_world/src/spawners.rs`, `conditions.rs`)
- Evaluate `PhaseRecord` (`phs.*`) and `ConditionRecord` (`cnd.*`) against the player's `quests::Log` (`quests.txt`) when spawning an area and whenever a mission step advances.
- Add a lightweight `PhaseRule` table (`data/quests/phases.txt`) mapping `(area_id, spawner_or_npc_fqn) -> (min_step, max_step, required_class)` so story companions on the player ship and phased story bosses appear/disappear at the exact right story steps.

### C. Interactive Placeables, Doors, & Elevators (`crates/swtor_story/src/placeables.rs`, `collision.rs`)
- **Doors (`dyn.*`):** Track a `DoorState { Open, Closed, Locked(Condition) }` per dynamic placeable; interacting (`F`) or approaching an unlocked door toggles its open animation/state and updates its `blocks_walking` collision flag (`placeables.rs:129`).
- **Elevators (open `pth.*` paths):** Extend `placeable_loops` (`placeables.rs:65`, which currently moves only closed circular paths like Tython's holocrons) to also drive open two-point/multi-point `pth.*` paths on a timer or button press, carrying the player capsule with the platform delta.
- **Quest Terminals (`plc.*`):** Clicking or pressing `F` on a placeable tied to an active `qst.*` task runs a short channel/interact bar, ticks the mission task in `quests::Log`, and fires any linked door/spawner trigger.

---

## 3. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`OPT-12` (`crates/swtor_story/src/quests.rs`):** Adding `by_id: HashMap<u64, usize>` and `Arc<str>` string sharing makes frequent mission-step and phase-visibility checks `O(1)` without ballooning `bucket_cache`.
- **`OPT-14` (`crates/swtor_story/src/placeables.rs`, `spawners.rs`):** Eliminating the duplicate `ParsedArea` read in `area_models_with_placeables` and lazy-initializing `HashSet` in `spawners::world_transform` keeps phased area loads fast.
- **`RW-04` (Two-Level BVH Collision):** Dynamic doors toggling collision on/off require a cheap per-instance active bitmask on the top-level BVH (zero BVH rebuild needed when a door opens or closes!).
- **`RW-05` (`PrototypeCatalog`):** Bounded LRU `bucket_cache` + `FieldCursor<'a>` prevents phase/spawner condition evaluation from pinning hundreds of buckets in RAM.

---

## 4. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR):** Add `DoorState` toggle, `PhaseRule` filtering against `quests::Log`, and `data/quests/grants.txt` reward/grant inference alongside `OPT-12`.
2. **Phase B (after `RW-04`):** Wire dynamic door BVH active-bit toggling and open-path `pth.*` elevator platforms in `placeables.rs` + `collision.rs`.
3. **Phase C (story polish):** Populate ship/starting-planet phase rules (`data/quests/phases.txt`) and expose Lua hooks (`MODDING-SUPPORT-DESIGN.md`) for bespoke flashpoint puzzles.
