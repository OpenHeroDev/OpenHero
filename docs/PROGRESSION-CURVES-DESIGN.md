# Reconstructing Progression Curves (XP, Leveling, & Ability Training)

> **Status on 29 December 2026: built, except for learning from trainers.**
>
> - **Built:** experience and levels (`crates/sim/src/progression.rs`, `data/combat/progression.txt`, `crates/openhero/src/experience.rs`), the level each ability opens at (`data/combat/ability_levels.txt`), rested experience, and alignment.
> - **Partly built:** the Require Class Trainer option holds new abilities back, but talking to a trainer does not teach them yet. The experience rate has only a setting (`OPENHERO_XP_RATE` or `xp_rate.txt`), not an option in the game.
> - **Different from the plan:** mission experience comes from the game's own table (`crates/swtor_story/src/quest_rewards.rs`).

Design plan for reconstructing SWTOR's server-side XP curves, level-up stat scaling, ability unlock progression, and Light/Dark or Valor rank thresholds from local client tables and compact tuning files (Slices 8 & 9).

---

## 1. Local Client Data vs. Server-Side Data

### Available Locally in Client `.tor` / GOM Archives
- **Class & discipline ability packages (`class.*`, `dis.*`, `apc.*`, `crates/swtor_combat_data/src/classes.rs`):** All 8 base classes, 16 advanced classes, and 48 disciplines with their ability lists (`abl.*`), effect records, and English names (`str.abl`).
- **Per-level combat & rating tables (`crates/swtor_combat_data/src/combat.rs`, `swtor_prep/src/stats.rs`):** Standard health, `cbtStandardDamageInfo`, `cbtStandardHealingInfo`, and 17 rating-to-stat rules spanning levels 1–80.
- **Item & mission levels (`itm.*`, `qst.*`):** `ItemRecord::minimum_level` / `base_level` and `Mission::level` / flags.

### Server-Side Only (Absent from Client Files)
- XP required per level (`1..=80`) and XP awarded per kill, mission completion, and codex/map discovery
- Exact character level at which each base/discipline ability unlocks (or trainer credit costs)
- Light/Dark alignment tier thresholds (Light I–V, Dark I–V) and rested-XP / legacy-XP curves

---

## 2. Reconstruction Model & Code Attachment Points

### A. XP & Leveling Curves (`crates/sim/src/progression.rs` + `data/combat/progression.txt`)
- Define an editable, monotonic table in `data/combat/progression.txt` (levels `1..=80`):
  - `xp_to_next(level)`: SWTOR 7.x's own costs, from a table players published; levels 1–29 and 54–57 were checked against the live game (with an optional **XP Rate Multiplier** in Options — e.g. `1x Story`, `2x`, `12x Class Story Only` — so solo players can pace leveling however they prefer).
  - `kill_xp(player_level, npc_level, toughness)`: base XP × rank multiplier (`Weak 0.5×`, `Standard 1.0×`, `Strong 2.5×`, `Elite 5.0×`, `Champion 10×`) × level-delta taper (`0` when grey `>= 7` levels below player).
  - `quest_xp(mission_level, mission_kind)`: scales cleanly by mission level and kind (Class / Planetary / Heroic / Flashpoint).
- On level-up in `crates/sim`:
  - Recalculate `Unit::max_hp` and `Unit::stats` from the local per-level standard health & rating curves, restore HP/resource to 100%, emit a `LevelUp` event (triggering the level-up `.fxspec` burst + sound + Flash HUD XP bar update).

### B. Ability Unlocks & Training (`crates/swtor_combat_data/src/abilities.rs`, `crates/openhero/src/main.rs`)
- Read ability unlock levels from `apc.*` package entries wherever the client carries a level field; for abilities lacking a client level field, assign clean deterministic unlock tiers in `data/combat/ability_levels.txt` (basic attack + starter abilities at level 1, core rotation by level 15, defensives/interrupts by level 25, discipline capstones through level 75–80).
- **Opt-in Trainer Mode vs. Auto-Grant:** Default to modern SWTOR's automatic ability grant on level-up (with an optional classic **Require Trainer** toggle that unlocks them when talking to a class trainer NPC).

### C. Alignment, Influence, & Persistence (`OPENHERO_SETTINGS/character.txt`)
- Persist `level`, `xp`, `credits`, `light_points`, `dark_points`, and unlocked abilities in `OPENHERO_SETTINGS/character.txt` (alongside `character.look` and `quests.txt`).
- Automatically feed `player.level` into:
  - `WARDROBE-TRANSMOG-DESIGN.md` (`level` unlock mode)
  - `NPC-STATS-RECONSTRUCTION-DESIGN.md` (level-delta aggro radius)
  - `LOOT-TABLES-RECONSTRUCTION-DESIGN.md` (level-band world drops)
  - Flash HUD (`flash_feed` currently sends hardcoded `level: 1` per `docs/HARDCODED-GAMEPLAY-AUDIT.md:52`).

---

## 3. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`OPT-27` (`crates/swtor_prep/src/stats.rs`):** Cleaning out dead KJK-adapter code (`stats.rs:1-455`) clears the way for a clean 1–80 player stat/level calculator.
- **`OPT-07` & `OPT-08` (`crates/openhero/src/flash/mod.rs`):** Replacing hardcoded `level: 1` and updating unlocked quickbar abilities on level-up should hook into dirty-tracked `CharacterSheetInfo` and per-slot quickbar diffs (`OPT-07`, `OPT-08`) instead of rebuilding all 72 slots every frame.
- **`RW-05` (`PrototypeCatalog`):** Reading `apc.*` ability unlock metadata on class/discipline switch benefits from `PINF`/`PBCK` indexing and bounded `bucket_cache`.

---

## 4. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR):** Implement `ProgressionTable` (`data/combat/progression.txt`), `sim` XP/level-up events, and `character.txt` persistence alongside `OPT-27`.
2. **Phase B (HUD & ability unlocks):** Wire real `player.level` / XP bar into `flash_feed` (`OPT-07`/`OPT-08`), auto-grant newly unlocked abilities on level-up, and trigger level-up VFX/SFX.
3. **Phase C (optional classic rules):** Add Alignment I–V thresholds, configurable XP multiplier (`1x`–`12x`), and optional Trainer NPC unlock mode.
