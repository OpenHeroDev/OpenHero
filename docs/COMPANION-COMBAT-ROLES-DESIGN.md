# Reconstructing Companion Combat Kits, Role AI, & Influence Scaling

Design plan for reconstructing SWTOR's server-side companion combat roles (Tank / Healer / Damage), stance AI, and Influence-rank stat scaling on top of OpenHero's existing `nco.*` companion roster and looks (Slice 14: *"Companions and groups"*).

> **Superseded in part (2026-12-10).** This plan assumed that no client record named a companion's combat kit. That is wrong. `chrCompanionInfo_Prototype` holds a tank kit, a damage kit and a heal kit for 180 companions, plus a stat package for each role. Section 1 and the six hand-written role kits in section 2 below are therefore out of date. `docs/COMPANIONS.md` records the real data, and `docs/COMPANION-IMPLEMENTATION-PLAN.md` replaces the rollout order.
>
> **Status on 29 December 2026: built through that other plan.** Companions follow, fight in the three roles and scale with level and influence. The brain is `crates/sim/src/companion_ai.rs`, and the scaling numbers are in `data/combat/companions.txt`. The files `companion_roles.txt` and `companion_overrides.txt` do not exist. The state is saved with the character's missions.

---

## 1. Local Client Data vs. Server-Side Data

### Available Locally in Client `.tor` / GOM Archives
- **Companion roster (`nco.*`, `crates/swtor_story/src/companions.rs`):** `Roster` (`companions.rs:33`) already reads companion records, display names, base class associations (`of_class`), and full dressed base looks + weapons.
- **Animations, voices, & conversations:** Companion body types, combat clips, voice barks, and ship/story `cnv.*` conversations are local.
- **Abilities (`abl.*`):** Standardized companion melee/ranged tank, healer, and DPS abilities (including leaps, taunts, kolto heals, cleanses, and AoE channels) exist in the client's `abl.*` records with full `.fxspec`/`.prt` VFX and sounds.

### Server-Side Only (Absent from Client Files)
- Which `abl.*` kit each companion equips in **Tank**, **Healer**, or **Damage** role
- Companion AI state machine (follow distance, assist-on-attack, passive recall, heal priority thresholds)
- Companion stat scaling with `player.level` and **Influence Rank (`1..=50`)**

---

## 2. Reconstruction Model & Code Attachment Points

### A. Six Standardized Role Kits (`data/combat/companion_roles.txt`)
Modern SWTOR standardizes companion combat into **6 role templates** (`Melee` or `Ranged` × `Tank`, `Healer`, or `Damage`), making reconstruction clean and universal across all companions:
- Infer `Melee` vs. `Ranged` from the companion's resolved weapon (`weapon_meshes_for_record`, `crates/swtor_world/src/appearance.rs:126` — lightsaber/vibrosword/techblade vs. blaster/rifle/cannon).
- Each template in `data/combat/companion_roles.txt` lists 5–6 local `abl.*` IDs with priorities and thresholds (e.g. Healer: single-target heal at `< 80% HP`, HoT/shield at `< 90% HP`, channel heal at `< 50% HP`, basic attack otherwise; Tank: leap + taunt/guard + defensive cooldown + AoE threat; DPS: gap closer/burst + DoT + execute + basic).
- Allow per-companion flavor overrides (e.g. T7-O1, C2-N2, Khem Val, HK-51) in `data/combat/companion_overrides.txt`.

### B. Companion AI & Party Integration (`crates/sim/src/ai.rs`, `crates/sim/src/lib.rs`)
- Extend `ai::Brain` with a `CompanionBehavior` mode:
  - **Follow:** Maintains a `2.5–3.5 m` trailing offset behind the player using `Collision::find_path` (teleporting to the player if stuck > `30 m` behind).
  - **Active (default):** Engages the player's target (or any enemy attacking the player); in **Healer** role, scans party HP first (`AbilityDef::healing` in `sim/src/lib.rs:215`) and heals before attacking.
  - **Passive toggle:** Disengages immediately and returns to the player's side (essential for avoiding AoE or skipping pulls).
  - **Direct commands:** `Attack Target`, `Follow / Passive`, and `Role Switch (Tank / Healer / DPS)` — also integrates seamlessly with **KOTOR Tactical Mode** (`docs/KOTOR-TACTICAL-MODE-DESIGN.md`) and **§12 Alt-Character Companions**.

### C. Influence & Presence Stat Scaling (`crates/swtor_prep/src/stats.rs`)
- Scale companion `max_hp`, bonus damage, and bonus healing from `(player.level, influence_rank 1..=50, player.presence)`:
  - `scale = 1.0 + 0.02 * (influence_rank - 1)` (roughly `1.0×` at Rank 1 up to `~2.0×` at Rank 50, tuned in `data/combat/companion_roles.txt`).
- Persist each companion's unlocked status, active role, and Influence rank in `OPENHERO_SETTINGS/companions.txt`.

---

## 3. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`OPT-16` (`crates/swtor_story/src/companions.rs:81-97`):** Currently re-parses binary `.stb` files on every single companion name lookup — parsing once into a `HashMap<u64, String>` should land alongside companion roster expansion.
- **`RW-04` (Two-Level BVH Collision & Pathfinding):** A companion following the player continuously calls `Collision::find_path` and `Collision::step`; `RW-04` eliminates main-thread pathing hitches and `Mutex`/allocation churn.
- **`OPT-32` (`crates/sim` Indexing & Zero-Clone AI):** Companion target/heal scans run at 40 Hz; `OPT-32`'s `EntityId -> usize` index map and zero-clone `ai::turn` keep party combat flat.
- **`RW-07` (`CompiledSkeleton` & ECS Joint Reduction):** Keeping an always-active companion beside the player adds 140–180+ ECS joint entities today; `RW-07` cuts that overhead by `>= 40%`.
- **`RW-02` (Instanced FX):** Companions casting real `abl.*` heals/beams/blasts alongside the player benefit directly from instanced FX batching.

---

## 4. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR — alongside `OPT-16` & `OPT-32`):** Fix `.stb` caching in `companions.rs`, add `data/combat/companion_roles.txt` (6 templates), and implement `CompanionBehavior` (Follow, Active, Passive, Healer/Tank/DPS) in `crates/sim`.
2. **Phase B (after `RW-04`):** Spawn the active companion in areas using worker-threaded dressing (`PR #5`), wire BVH follow-pathing, and add role-switch + Passive/Attack hotkeys.
3. **Phase C (progression & UI):** Persist Influence ranks (`companions.txt`), wire companion gift/dialogue approval gains, and connect the companion frame to `flash_hud` / `viewer_kotor`.
