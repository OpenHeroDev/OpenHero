# Optional Simulated Population System (`sim_pop`) Design

> **Status on 29 December 2026: the first type, the hub crowd, is built.** It is off by default. The option has Off, Low, Medium and High.
>
> - **Built:** civilian crowds on the Republic Fleet and the Imperial Fleet (`crates/viewer_area/src/pop.rs`, `crates/swtor_story/src/pop.rs`, `data/pop/areas.txt`, `data/pop/pools.txt`).
> - **Code and tests only:** combat squads, questing characters and PvP (`crates/sim/src/pop.rs`). No zone in the data uses them.
> - **Different from the plan:** there is no crate of its own for the system.

Design plan for an optional, opt-in system that populates hubs, combat zones, and PvP areas with wandering simulated "player" characters using SWTOR's own character creator options, localized outfit pools, and class ability kits.

---

## 1. Opt-In Controls & Module Layout

To avoid expanding `crates/openhero/src/main.rs` (currently 11,136 lines, tracked under `RW-08`), keep the system isolated:

- **Simulation rules (`crates/sim/src/pop.rs`):** Multi-faction alignment matrix, non-lethal damage floor, quest-protection checks, squad formation/assist logic, and PvP stand-in state machine (deterministic and unit-testable without a window or SWTOR install).
- **Pools & zone config (`data/pop/pools.txt`, `data/pop/areas.txt`, parsed in `crates/swtor_story/src/pop.rs`):** Localized outfit, species, class, and weapon pools keyed by area or faction tag (e.g., `republic_fleet`, `republic_military`, `korriban_academy`, `tython_gnarls`, `corellia_warzone`), plus zone types (`hub`, `combat`, `pvp`) and hub/exit anchors.
- **Viewer orchestration (`crates/viewer_pop/` or `crates/viewer_area/src/pop.rs`):** Spawn/despawn budgets, off-thread look generation, path queue, and off-screen despawn checks. *(Note: if added as a new viewer plugin crate, add `--config profile.release.package.viewer_pop.incremental=true` to `scripts/viewer-quick.sh`.)*
- **Toggle:** Opt-in via Options (`Off / Low / Medium / High`) and `OPENHERO_SIM_POP=0|low|med|high` parsed once in `Config` (`OPT-06`), with zero runtime cost when `Off`.

---

## 2. Attachment Points in Existing Code

### A. Character Creation, Outfits, and Dressing
- **Randomized heads & species (`crates/swtor_world/src/creator.rs`):** Reuse `Catalog::read`, `Creator::new`, `Creator::randomise`, `is_player_head`, `Species`, and `BodyType`.
- **Localized outfit pools (`crates/swtor_world/src/creator.rs`, `appearance.rs`):** Layer area-appropriate `Outfit::from_appearance` / `npp.*` armor sets onto randomized characters (e.g., Republic Troopers in military bases, Sith Apprentices on Korriban, mixed classes on Fleet/Coruscant/Dromund Kaas).
- **Class kits & combat VFX (`crates/openhero/src/main.rs`):** Reuse `Armory::player_kit` so combat-capable fake players fight with real class/discipline abilities, weapons, animations, and `.fxspec`/`.prt` VFX.
- **Worker-thread streaming & IDs (`crates/openhero/src/spawner.rs`, `main.rs`):** Allocate `EntityId`s via `spawner::free_id(&world)` (`spawner.rs:203`) and feed looks through the existing `LookPrefetch` / `materials::prepare_skin` / `materials::prebuild_images` / `stream_area_npcs` worker pipeline (`PR #5`), sharing `OutfitMeshCache` (`OPT-31`) across characters wearing the same pool armor.

### B. Multi-Faction Combat & Quest Safety (`crates/sim`)
Currently `crates/sim/src/lib.rs:233` only stores `Unit::hostile: bool`. Extend `Unit` and `Brain` with:

1. **`Alignment` enum on `Unit`:**
   - `Player`
   - `Crowd` (non-combatant; ignored by aggro)
   - `FriendlyPop` (Types 2 & 3: friendly to `Player`, hostile to `Mob` and `PvpStandin`)
   - `Mob` (standard area enemies)
   - `PvpStandin` (Type 4: hostile to `Player`, `FriendlyPop`, and `Mob`; optionally gated by a player PvP-flag setting)
2. **`engaged_by_player: bool` on `Unit`:** Set whenever the real player damages, debuffs, or pulls a `Mob`; cleared on leash/reset.
3. **`non_lethal_floor_pct: Option<u8>` on `Brain`:** Checked in `World` damage application — when a Type 2 unit hits a `Mob` with `!mob.engaged_by_player`, clamp `mob.hp >= max_hp * 50 / 100`. If the player engages the mob, the cap lifts immediately.
4. **`quest_protected: bool` on `Unit`:** Set at mob spawn via `Missions::kills(&record)` / `Missions::kills_by_id(id)` in `crates/swtor_story/src/quests.rs:197-205` (plus boss/champion rank), protecting any enemy that could affect a player quest.

---

## 3. The Four Simulated Player Archetypes

All four build on `crates/sim/src/ai.rs` (`Brain`) and `Collision::find_path` (`crates/swtor_world/src/collision.rs:715`) combined with area waypoints (`pth.` paths, taxi points, room centers, and hub anchors):

| Archetype | Zones | State Machine | Combat & Lifecycle Rules |
| :--- | :--- | :--- | :--- |
| **1. Crowd NPCs** | Public hubs (Fleet, Coruscant, Dromund Kaas, faction bases) | `Wander(waypoint)` ↔ `Pause(idle/emote 3–12 s)` | `Alignment::Crowd`; no aggro scans. Uses localized outfit pools. Recycled when outside active radius. |
| **2. Wandering Combat (+ Squads)** | Combat zones (Gnarls, Corellia, battlefronts) | `Patrol(zone_waypoints)` → `Engage(mob)` → `Patrol` | `Alignment::FriendlyPop`, `non_lethal_floor_pct: Some(50)`. **Squad variant:** 2–4 units sharing `Brain::aggro_group: Option<u32>` (`ai.rs:42`) + `leader: EntityId` + formation offsets, mixing melee/ranged/healer (`AbilityDef::healing` in `sim/src/lib.rs:215`). |
| **3. "Questing" NPCs** | Deep combat areas → nearest hub | `TrekOut` → `FightGeneric` / `AssistPlayer` → `ReturnToHub` → `DespawnOffscreen` | May kill `!quest_protected` generic mobs; avoids killing `quest_protected` mobs (skips or applies 50% floor unless assisting). Switches to `AssistPlayer` if the player enters combat within ~25 m (attacks player's target / heals player). Afterwards paths back to nearest public hub/taxi anchor and despawns once behind the camera and past `despawn_radius`. |
| **4. PvP Stand-ins** | PvP-enabled zones | `RoamPvpZone` → `Engage(Player \| Mob \| FriendlyPop)` | `Alignment::PvpStandin`, boss-tier `Unit` (`staggerable: false` per `sim/src/lib.rs:242`, boss HP/stats, full class kit from `Armory::player_kit`). Leashes back to roam route if pulled too far. |

---

## 4. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

Adding 20–80 extra animated, pathing, combat-capable characters directly intersects several open audit items:

### Hard Blockers Before High Population Counts
- **`RW-04` (Two-Level BVH Collision & Pathfinding):** Even with the `find_path` regression fixed (`8bd4900`), `Collision::find_path` still executes up to 64,000 allocation-heavy `step()` calls synchronously with a `Mutex` and a 1,024-entry `cache.clear()` cliff. Wandering NPCs require `RW-04` (and/or off-thread path requests + precomputed waypoint graphs) to avoid main-thread hitches.
- **`OPT-32` (`crates/sim` Indexing & Zero-Clone AI):** `ai::turn` currently clones `Unit` and `Brain` twice per tick at 40 Hz with `O(N^2)` aggro scans and linear `World::units` lookups. Land `OPT-32` (index maps, zero-clone `ai::turn`, spatial aggro) before spawning large combat populations.
- **`RW-07` (`CompiledSkeleton` & ECS Joint Reduction):** Each dressed character currently spawns 140–180+ ECS joint entities (`viewer_bodies/src/lib.rs:808-839`). 40 crowd NPCs add ~6,500 ECS entities. Pruning non-deforming helper bones, reusing pose scratch buffers, and adding distant animation LOD directly determine the safe crowd budget.

### High-Impact Multipliers
- **`RW-02` (Instanced Combat & Particle FX Engine):** Simultaneous Type 2/3/4 combat encounters using real class abilities will multiply billboard/trail/beam draw calls until FX are instanced.
- **`RW-06` (`AppearanceCache`) & `OPT-17` (`Creator::options` Cache):** Randomizing dozens of outfits/heads will repeatedly re-parse multi-MB `index.xml` and color tables until cached.
- **`RW-01` (GPU-Compressed DDS) & `OPT-31` (`OutfitMeshCache`):** Keeps VRAM bounded as crowd variety grows; localized outfit pools maximize mesh/material sharing.
- **`OPT-33` (Cloth Physics):** Disable cloth simulation on fake players beyond ~20–25 m (or on Type 1 crowd NPCs) so distant crowds do not run cloth sims.

### Suggested Rollout Order
1. **Phase A (pure Rust, unit-testable without SWTOR):** Implement `sim` `Alignment`, `engaged_by_player`, `non_lethal_floor_pct`, `quest_protected`, and `OPT-32`.
2. **Phase B (after `RW-04` + `RW-06`/`OPT-17`):** Add localized pools, Type 1 Crowd NPCs, and Type 2 Wandering Combat Squads using worker-threaded dressing and `OutfitMeshCache`.
3. **Phase C (after `RW-02` + `RW-07`):** Scale up hub density and add Type 3 Questing NPCs (with player-assist and off-screen hub despawn) and Type 4 PvP Stand-ins.
