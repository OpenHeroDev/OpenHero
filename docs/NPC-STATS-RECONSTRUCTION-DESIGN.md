# Reconstructing Server-Side NPC Stats & Behavior from Client Data

> **Status on 29 December 2026: partly built, without the proposed tables.** The files `npc_ranks.txt`, `npc_archetypes.txt`, `aggro_presets.txt` and `boss_overrides.txt` do not exist.
>
> - **Built:** health by level and rank (`npc_health` in `crates/swtor_combat_data/src/arsenal.rs`, with the shares in `data/combat/practice.txt`), defence and armour by toughness (`Stats::for_npc` in `crates/sim/src/resolve.rs`), pull distances from the aggro package (`aggro_radius_metres` in `crates/fmt_swtor/src/gom/known.rs`), and pulls that depend on level and facing (`crates/sim/src/ai.rs`).
> - **Not started:** stats for each archetype, and a table of corrections for bosses. Enemy accuracy and critical chance are one fixed set.

Design plan for reconstructing SWTOR's server-side NPC combat stats, hit points, aggro behavior, and encounter pacing by combining local client GOM records, per-level combat tables, and small calibrated override tables — targeting **~85–90% retail fidelity** for solo story, planetary play, and standard flashpoints without requiring live server packets.

---

## 1. Local Client Data vs. Server-Side Data

### Available Locally in Client `.tor` / GOM Archives
- **Per-NPC records (`npc.*`, `crates/fmt_swtor/src/gom/known.rs:1498-1515`):**
  - Level & scaling: `NPC_MIN_LEVEL`, `NPC_MAX_LEVEL`, `NPC_LEVEL_OFFSET`, `NPC_LEVEL_SCALING_MIN`, `NPC_LEVEL_SCALING_MAX`
  - Rank & role: `NPC_TOUGHNESS` (Weak, Standard, Strong, Elite, Champion/Boss), `NPC_CLASS_PACKAGE`, `NPC_FACTION`, `NPC_AGGRESSIVE`
  - Behavior refs: `NPC_MOVEMENT_PACKAGE`, `NPC_WANDER_PACKAGE`, `NPC_AGGRO_PACKAGE` (reference/name only; `pkg.aggro.*` bodies are server-side), `NPC_LOOT_PACKAGES`, `NPC_VENDOR_PACKAGES`
  - Abilities: `apc.*` ability packages with exact priorities (`ablAbilityDataPriority`), probabilities (`ablAbilityDataAIChanceToUse`), health thresholds (`ablAbilityDataAIHealthThreshold`), cast times, cooldowns, and damage/healing coefficients (`abl.*`)
- **Global combat tables (`crates/swtor_combat_data/src/combat.rs`, `known.rs:784-801`):**
  - Per-level standard health, `cbtStandardDamageInfo`, and `cbtStandardHealingInfo`
  - Client rating-to-stat curves (17 rules over 80 levels) and base 5% melee/ranged/tech/Force avoidance & resistance
- **Area encounter layout (`room.dat`, `area.dat`):**
  - Spawner encounter groups (`aggro_group: Option<u32>` in `crates/sim/src/ai.rs:42`) and `pth.*` patrol paths

### Server-Side Only (Absent from Client Files)
- Exact per-NPC raw HP and official rank multiplier table
- Per-NPC Accuracy, Critical Chance, Armor/DR, and Defense overrides (no field exists on client `npc.*` records)
- `pkg.aggro.*` package bodies (verified absent from client GOM buckets in `docs/HARDCODED-GAMEPLAY-AUDIT.md:16`)
- Encrypted/server-only `SCPT` boss phase scripts, enrage timers, drop weights, and respawn timers

---

## 2. Reconstruction Model & Code Attachment Points

### A. Hit Points (`crates/swtor_combat_data/src/arsenal.rs`, `crates/swtor_prep/src/stats.rs`)
- **Formula:** `hp = standard_health(effective_level) * rank_multiplier(toughness, zone_kind) * archetype_hp_mod(class_package)`
  - Replaces the current hardcoded `Practice::default()` values (`level 75`, `40,000` base HP, static `[40, 100, 310, 600, 4000, 4000]` percentages in `swtor_prep/src/stats.rs:230-239` and `swtor_world/src/arsenal.rs:51-63`).
  - `zone_kind` differentiates Open World, Heroic, Flashpoint, and Operation scaling multipliers (stored in editable `data/combat/npc_ranks.txt`).
  - Named world/operation bosses with bespoke HP pools override cleanly via `data/combat/boss_overrides.txt` (keyed by `npc.*` FQN).
- **Toughness enum:** Read the GOM toughness enum dynamically instead of hardcoding `rank_of_toughness()` (`arsenal.rs:138-147`).

### B. Damage & Healing Output (`crates/swtor_combat_data/src/combat.rs`)
- **Standard-damage keys:** Keep `data/combat/standard_keys.txt` (`$OPENHERO_STANDARD_KEYS`) calibrated per toughness rank against live tooltips (`tor combat <ability>`).
- **Weapon base damage:** Replace the hardcoded `NPC_WEAPON_SHARE = 0.1` (`combat.rs:473`) by deriving weapon damage from the NPC's resolved equipped `itm.*` weapon (`effective_rating` / `base_level`) when present, falling back to `standard_damage(level)` when unarmed or unequipped.

### C. Secondary Combat Stats (`crates/swtor_combat_data/src/arsenal.rs`, `crates/sim/src/lib.rs`)
Retail SWTOR derives non-boss NPC secondary stats from **(rank, level, archetype)** rather than unique per-mob records:
- Define a compact archetype table in `data/combat/npc_archetypes.txt` keyed by `(Toughness, Archetype)` inferred from `NPC_CLASS_PACKAGE` and equipped weapon/armor (`melee_dps`, `ranged_dps`, `tank`, `healer`, `creature`):
  - **Accuracy:** e.g. Weak/Standard ~90%, Strong ~95%, Elite/Champion/Boss ~100%
  - **Crit chance:** e.g. Weak/Standard 5%, Strong 8%, Elite 10%, Champion/Boss 12–15%
  - **Defense / Resistance:** Client base 5% + archetype tank/boss bonus
  - **Armor DR:** Derived from archetype armor weight (light/medium/heavy) × level armor curve
- Feeds directly into `Unit::stats: Stats` (`crates/sim/src/lib.rs:254`).

### D. Aggro, Leash, & Encounter Behavior (`crates/swtor_world/src/spawners.rs`, `crates/sim/src/ai.rs`)
- Combine five local signals to reconstruct `Brain::swtor(...)`:
  1. `NPC_AGGRESSIVE`: passive/neutral (`aggro = 0`) vs. hostile on sight.
  2. **Level-delta aggro radius:** Base ~12 m (`1_200 cm`) scaled by `(npc_level - player_level)` (wider when higher level, shrinking to ~4–5 m for grey low-level mobs).
  3. **`NPC_AGGRO_PACKAGE` name heuristics:** Even without server bodies, package names (e.g. `passive`, `wide`, `boss`, `guard`) map cleanly to multiplier presets in `data/combat/aggro_presets.txt`.
  4. **Encounter link (`aggro_group`):** Already wired from `room.dat` spawners into `Brain::aggro_group` (`ai.rs:42`).
  5. **Leash & Patrol:** Standard 40 m leash (`SWTOR_LEASH_CM = 4_000`) + `pth.*` patrol paths from `area.dat`.

### E. Bespoke Boss Mechanics & Loot (`docs/MODDING-SUPPORT-DESIGN.md`)
- **Loot & Respawn:** Use `NPC_LOOT_PACKAGES` + `itm.*` (`base_quality`, `minimum_level`, `value`) with rank-based drop-tier tables and zone-based respawn timers in `data/combat/loot_rules.txt`.
- **Scripted Boss Encounters:** Encrypted/server-only `SCPT` phase scripts cannot be extracted automatically. However, client files contain every boss's `abl.*` abilities, `.fxspec` ground telegraphs, and `cnv.*` boss callout VO lines — providing direct blueprints for authoring encounter phase scripts via OpenHero's Lua/WASM mod hooks (`docs/MODDING-SUPPORT-DESIGN.md §6`).

---

## 3. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`RW-05` (`PINF`/`PBCK` Catalog & `FieldCursor<'a>`) & `OPT-19`:** Resolving `NPC_CLASS_PACKAGE`, `NPC_TOUGHNESS`, equipped `itm.*` weapon ratings, and `apc.*` packages across dense areas (hundreds of spawners) should avoid 812k sweeps (`OPT-19`) and use `FieldCursor<'a>` + bounded `bucket_cache` (`RW-05`) so area load times stay low.
- **`OPT-27` (`crates/swtor_prep/src/stats.rs`):** Prune dead KJK-adapter code (`stats.rs:1-455`) before expanding the NPC rank/archetype stat formulas there.
- **`OPT-32` (`crates/sim` Indexing & Zero-Clone AI):** Level-delta aggro checks, multi-member `aggro_group` pulls, and archetype-driven `Stats` resolution run at 40 Hz; `OPT-32` (`EntityId -> usize` index maps, zero-clone `ai::turn`, spatial aggro grid) keeps large planetary zones flat in frame time.
- **`OPT-14` (`crates/swtor_world/src/spawners.rs`):** Lazy-init `HashSet` in `spawners::world_transform` and parallelize spawner stat/loadout resolution across worker threads.

---

## 4. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR — alongside `OPT-27`):** Clean up `swtor_prep/src/stats.rs`, add `data/combat/{npc_ranks,npc_archetypes,aggro_presets,boss_overrides}.txt`, and wire dynamic `rank_of_toughness` + `(level, toughness, archetype)` HP/stat derivation.
2. **Phase B (with live-install calibration):** Verify `cbtStandardDamageInfo` rank keys (`tor combat`), replace `NPC_WEAPON_SHARE = 0.1` with `itm.*` weapon rating lookup, and calibrate level-delta aggro radii.
3. **Phase C (encounter polish — alongside `MODDING-SUPPORT-DESIGN.md`):** Add `NPC_AGGRO_PACKAGE` name-preset mappings, rank-based loot/respawn tables, and Lua/WASM encounter scripts for iconic Flashpoint/Operation bosses.
