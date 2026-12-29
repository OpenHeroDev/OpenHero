# Optional Diegetic Phase Gates Design

> **Status on 29 December 2026: not started.** The `OPENHERO_DIEGETIC_PHASES` setting and the option do not exist. Story area entrances use SWTOR's own green and red walls (`crates/viewer_area/src/area_triggers/phase_walls.rs`), and the Hide Open Phase Walls option hides the green ones.

Design plan for an optional, opt-in immersion feature that replaces SWTOR's glowing red/green MMO phase barriers on **closed** story phases with contextually matched, in-world physical blockers (closed blast doors, cave-ins, sealed stone slabs, security barricades) drawn from each area's own `.gr2` tileset assets.

---

## 1. Opt-In Controls & Core Behavior

- **Toggle:** Off by default (`OPENHERO_DIEGETIC_PHASES=1` or Options → Immersion → **Diegetic Phase Gates**, parsed once in `Config`, `OPT-06`), preserving stock glowing phase walls for players who want classic MMO visibility or co-op clarity.
- **State mapping:**
  - **Closed / Ineligible (`phs.*` / `cnd.*` unmet):** Hide the glowing barrier mesh and activate the contextual diegetic blocker + collision.
  - **Eligible / Open:** Hide the diegetic blocker (or unlock/open the existing physical door) and allow entry into the phase cleanly, with an optional subtle shimmer or door-panel light to signal access.

---

## 2. Systemic Context Classification & Replacement Rules

Every phase wall in `room.dat` already provides its exact **center, facing normal, floor height, opening width, and opening height** via its placed transform and AABB. At area load, inspect the phase wall's room name and nearby static/placeable assets within ~4–6 m:

| Detected Context | Signals (Room Name / Nearby Prop Paths) | Diegetic Blocker Strategy |
| :--- | :--- | :--- |
| **1. Existing Physical Door** | A `dyn.*` door or doorframe already sits within ~1.5 m along the phase normal | **Zero new geometry:** hide the glowing plane and lock the existing door in its closed state. |
| **2. Interior Doorway / Corridor** | Nearby `*_door*`, `*_arch*`, `*_corridor*`, `*_imp_*`, `*_rep_*`, `*_ship_*`, `*_tech_*` | Spawn a matching tileset closed blast door / bulkhead `.gr2`, fitted within `0.85..=1.25×` aspect ratio (falling back to double-door/barricade if wider). |
| **3. Cave / Tunnel / Mine** | Room or nearby props matching `*_cave*`, `*_rock*`, `*_cliff*`, `*_mine*`, `*_grotto*` | Cluster **2–4 overlapping boulders/rubble** sampled from the current planet's own rock `.gr2` assets to fill the opening's `(width, height)` without mesh stretching. |
| **4. Ruins / Tombs / Temples** | Room or nearby props matching `*_ruin*`, `*_tomb*`, `*_temple*`, `*_ancient*` | Spawn a sealed stone slab or collapsed masonry cluster from the local tileset. |
| **5. Outdoor Street / Camp / Warzone** | Outdoor room (`is_outdoor`) with urban/camp props | Spawn a security barricade, stacked supply crates, or checkpoint barrier from the area's prop set. |

- **Overrides (`data/quests/phase_blockers.txt`):** Hand-authored per-`(area_id, phase_instance)` overrides for iconic story entrances or unusually shaped openings (~10–20% edge cases).

---

## 3. Attachment Points in Existing Code

- **Detection & Classification (`crates/swtor_story/src/phases.rs` or `placeables.rs`):**
  - Identify phase-barrier instances during `ParsedArea` assembly (`crates/swtor_world/src/areas.rs`) alongside `PhaseRecord` (`phs.*`, `crates/fmt_swtor/src/gom/known.rs:2277`) and `ConditionRecord` (`cnd.*`, `known.rs:1984`).
  - Snap blocker bases to terrain/floor via `Collision::floor_under` (`crates/swtor_world/src/collision.rs`) so cave-ins and barricades sit flush on uneven ground.
- **Collision Integration (`crates/swtor_world/src/collision.rs`):**
  - Register each diegetic blocker as a toggleable collider using the same **per-instance active bitmask** planned for `dyn.*` doors in `docs/QUEST-PHASES-PLACEABLES-DESIGN.md` — toggling a phase open/closed flips one bit with zero BVH rebuild.
- **Lighting & Materials (`crates/viewer_lighting`, `crates/viewer`):**
  - Because blockers reuse `.gr2` models and `.mat`/`.dds` materials already present in the current area, they automatically inherit the room's lighting profile (`viewer_lighting`) and share already-loaded meshes/textures (`Library`, `OutfitMeshCache`).
- **Diegetic Player Feedback (`crates/openhero`, `viewer_hud`):**
  - When a player approaches or interacts (`F`) with a closed diegetic blocker, show a subtle contextual prompt/toast (e.g. *"Sealed Blast Door — Mission Required"* or *"Collapsed Passage"*) so gated story content is never mistaken for a dead end.

---

## 4. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`RW-04` (Two-Level BVH Collision):** Per-instance active bitmasks on the top-level BVH make opening/closing diegetic blockers instant with zero collision rebuilds or frame spikes.
- **`RW-01` (GPU-Compressed DDS) & `OPT-14` (`Arc<gr2::Model>`):** Reusing local area `.gr2` models and materials adds near-zero extra VRAM or decode time; `Arc<gr2::Model>` lets blocker placement run cleanly alongside worker-threaded area builds.
- **`OPT-12` (`Missions::by_id`) & `RW-05` (`PrototypeCatalog`):** Fast `O(1)` mission-step checks let phase eligibility update immediately whenever a quest advances without stalling the frame.
- **`RW-08` (`main.rs` Split):** Keep phase-gate classification in `crates/swtor_world` and runtime toggling in the phase/placeable plugin rather than `crates/openhero/src/main.rs`.

---

## 5. Suggested Rollout Order

1. **Phase A (classification & existing doors — after `QUEST-PHASES-PLACEABLES-DESIGN.md` Phase A):** Detect phase-wall instances, hide glowing planes when a `dyn.*` door already sits at the opening, and lock the door until eligible.
2. **Phase B (systemic blocker spawning — after `RW-04`):** Add nearby-prop context classification, tileset door/boulder-cluster spawning with `Collision::floor_under` snapping, BVH active-bit collision toggling, and contextual interact prompts.
3. **Phase C (polish):** Add `data/quests/phase_blockers.txt` overrides for iconic planetary/flashpoint entrances and optional subtle unlock visual cues.
