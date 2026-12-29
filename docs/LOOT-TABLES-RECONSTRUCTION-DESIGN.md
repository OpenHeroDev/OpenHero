# Reconstructing Server-Side Loot Tables & Vendor Inventories from Client Data

> **Status on 29 December 2026: built.** The drop rates are estimates, not measured against the live game.
>
> - **Loot:** `crates/viewer_combat/src/loot.rs` and `loot_tables.rs` beside it, with the numbers in `data/combat/loot_tables.txt` and `data/combat/boss_loot.txt`.
> - **Item index:** `ItemCatalog` in `crates/swtor_story/src/item_catalog.rs`.
> - **Vendors:** specialty stock, buyback and repair in `crates/openhero/src/flash/vendor.rs`.

Design plan for reconstructing SWTOR's server-side loot drops and vendor stocks from local client `itm.*`, `npc.*`, and `qst.*` GOM records plus compact editable probability tables — sharing the same one-time `ItemCatalog` index as the Wardrobe system (`docs/WARDROBE-TRANSMOG-DESIGN.md`).

---

## 1. Local Client Data vs. Server-Side Data

### Available Locally in Client `.tor` / GOM Archives
- **Item prototypes (`itm.*`, `crates/fmt_swtor/src/gom/known.rs:1805-1873`):**
  - `base_level`, `minimum_level`, `effective_rating`, `base_quality` (Trash/Grey → Legendary/Gold), `binding_rule` (Unbound / BoE / BoP), `value` (credit price), `slot_types`, `armor_spec`, `weapon_spec`, `appearance_spec`, `appearance_by_class`, `icon`, `name_encoded`, and FQN tags (encoding category, planet, flashpoint, and tier).
- **NPC records (`npc.*`, `known.rs:1513-1515, 2649-2685`):**
  - `NPC_MIN_LEVEL` / `NPC_MAX_LEVEL`, `NPC_TOUGHNESS` (Weak → Champion/Boss), `NPC_FACTION`, `NPC_LOOT_PACKAGES` (present on **54,265** client `npc.*` objects in `docs/census/fields-report.txt`), `NPC_VENDOR_PACKAGES`, `NPC_VENDOR_REPAIR`, and NPC FQN (e.g., `npc.fp.esseles.boss.*`, `npc.location.tython.*`).
- **Mission records (`qst.*`, `crates/swtor_story/src/quests.rs`):**
  - Kill and collect task links between `npc.*` records and mission steps.

### Server-Side Only (Absent from Client Files)
- `pkg.loot.*` and `pkg.vendor.*` table bodies (exact item lists and drop weights)
- Exact credit roll formulas, world-drop probabilities, and operation/boss lockout rules

---

## 2. Five-Layer Loot & Vendor Reconstruction (`crates/swtor_world/src/loot.rs`, `crates/sim/src/loot.rs`)

### Layer 1 — Guaranteed Quest Drops
- On enemy defeat, check active `Missions` tasks (`crates/swtor_story/src/quests.rs`) for any collect/kill objective bound to that `npc.*` record and emit the required quest item deterministically while the player is on that step.

### Layer 2 — Credit Drops
- Compute credit drops deterministically from `(effective_level, toughness, zone_kind)` using `sim::World`'s seeded PRNG (keeping co-op peers in sync), tuned via `data/combat/loot_tables.txt`.

### Layer 3 — Auto-Indexed World-Drop Pool (Shared `ItemCatalog`)
- Scan local `itm.*` prototypes once (cached in `crates/store`) into compact buckets indexed by `(level_band, base_quality, category)`:
  - **Categories** inferred from `slot_types`, `armor_spec`/`weapon_spec`, and FQN prefixes: `trash_junk`, `medpac_stim`, `armor`, `weapon`, `mod_enhancement`, `companion_gift`, `crafting_mat`.
  - **Eligibility filter:** Exclude Cartel Market (`mtx.*` / `cm.*`), test/dev items, and BoP-only quest/raid items (`binding_rule`) from random world-drop buckets.
  - **Zone/Flashpoint matching:** Items whose FQN matches the current flashpoint/planet (e.g., `itm.fp.esseles.*`) go into a dedicated zone-boss pool for Champions/Bosses in that area.
  - **Optional Personal / Discipline Smart-Loot:** Configurable bias weighting armor and weapon drops toward the player's active class, `armor_spec`, and `weapon_spec` (matching modern SWTOR's personal loot behavior).

### Layer 4 — Rank & Quality Roll Matrix (`data/combat/loot_tables.txt` + `boss_loot.txt`)
Roll drop count and quality tier from `(NPC_TOUGHNESS, zone_kind)`:
- **Weak:** Credits + high Trash/Grey chance, low Premium/Green chance.
- **Standard:** Credits + Trash/Grey, moderate Premium/Green, rare Prototype/Blue.
- **Strong:** Guaranteed Credits + Premium/Green (or Medpac/Mod), solid Prototype/Blue chance.
- **Elite:** Guaranteed Premium/Green+, high Prototype/Blue, small Artifact/Purple chance.
- **Champion / Boss:** Guaranteed Prototype/Blue or Artifact/Purple (preferring zone/flashpoint-matched pools and optional curated overrides in `data/combat/boss_loot.txt`).

### Layer 5 — Vendor Inventory Reconstruction (`NPC_VENDOR_PACKAGES` & `NPC_VENDOR_REPAIR`)
- Infer vendor specialty from the NPC's FQN/title (`medpac`, `armor`, `weapon`, `mod`, `gift`, `stim`, `general`) + area level band.
- Populate vendor stock from matching `ItemCatalog` buckets priced from `ItemRecord::value` (with buyback and repair enabled whenever `npc.vendor_repair == true`).

---

## 3. Integration with Other OpenHero Systems

- **Wardrobe (`docs/WARDROBE-TRANSMOG-DESIGN.md`):** Looting or equipping a dropped `itm.*` automatically unlocks its `appearance_spec` in `collect` mode. Both systems share the exact same cached `ItemCatalog`.
- **Simulated Population (`docs/SIMULATED-POPULATION-DESIGN.md`):** Mobs killed without `mob.engaged_by_player` skip loot generation so wandering combat NPCs never litter the ground with unowned loot beams.
- **Modding (`docs/MODDING-SUPPORT-DESIGN.md`):** Virtual `itm.*` records automatically enter matching `(level_band, quality, category)` world-drop pools or can be pinned to specific bosses/vendors via `boss_loot.txt` / record overlays.
- **UI (`flash_hud` / `viewer_hud`):** Feeds directly into the Inventory and Loot panels already tracked in `docs/FLASH-HUD-CENSUS.md`.

---

## 4. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`RW-05` (`PINF`/`PBCK` Catalog & `FieldCursor<'a>` — CRITICAL):** Scanning all `itm.*` prototypes to build the shared `ItemCatalog` (for both Loot and Wardrobe) would otherwise bloat `PrototypeCatalog::bucket_cache`. Using `FieldCursor<'a>` (reading only ~10 item fields with zero AST allocations) + bounded `bucket_cache` keeps memory flat.
- **`OPT-35` (`crates/store`):** Persist the compiled `ItemCatalog` binary index in `store::Store` keyed by `(install_fingerprint, profile_fingerprint)` so startup loads it in milliseconds without re-scanning GOM buckets or writing mtime on every hit.
- **`OPT-12` (`Missions::by_id`) & `OPT-32` (`crates/sim` Indexing):** Keeps kill-time quest-drop lookups and loot triggers `O(1)` at 40 Hz.
- **`RW-08` (`main.rs` Split):** Keep loot generation in `crates/swtor_world/src/loot.rs` + `crates/sim/src/loot.rs` rather than adding to `crates/openhero/src/main.rs`.

---

## 5. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR):** Implement `ItemCatalog` bucketing, `data/combat/loot_tables.txt` rank/quality roll matrix, deterministic `sim` credit/item rolls, and `boss_loot.txt` overrides.
2. **Phase B (after `RW-05` + `OPT-35`):** Build and persist the unified `ItemCatalog` (shared with `WARDROBE-TRANSMOG-DESIGN.md`) using `FieldCursor<'a>` + `crates/store`, and wire vendor stock reconstruction from `NPC_VENDOR_PACKAGES` / `NPC_VENDOR_REPAIR`.
3. **Phase C (UX & live calibration):** Connect corpse loot interaction / area-loot pickup and vendor buy/sell/repair UI to `flash_hud` / `viewer_hud`, and calibrate credit/quality curves against live SWTOR playthroughs.
