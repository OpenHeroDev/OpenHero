# Wardrobe & Transmog System

## What is built

The Wardrobe is a window of Bevy UI. The player opens it from "Wardrobe" in the menu bar's Character menu. It edits the same outfits as SWTOR's Outfitter tab, so both always show the same styles.

**Styles.** `swtor_world::wardrobe` reads every wearable item of the install and merges the items that look the same into one style. An armor style is one slot, model, material, set of attachments and color scheme. A weapon style is one weapon appearance. An item that looks different per class gives one style for each look. The result is kept in the store and is read again only after a game update.

**Collecting.** A style is collected when any character carries or wears an item with that look. The collection is shared by every character and is kept in `wardrobe.txt` in the settings folder. A style that is not collected can be previewed but not applied.

**Colors.** Each of the seven armor pieces has a primary and a secondary color. Each half is one of the game's garment hues, a color mixed with the hue, saturation and brightness sliders, or the item's own color. "Match Chest" puts the chest's two colors on the other pieces. A piece's own colors go over the matched ones. Weapons keep their own colors.

**Cost.** Each slot given a new style costs SWTOR's stamp price for the character's level. Colors and cleared slots are free.

**Testing option.** "Unlock All Appearances" on the Testing options page makes every armor and weapon style usable. It is off by default and is saved in `gameplay.txt`. It adds nothing to the collection. The stamp price still applies. Outfits already applied keep their styles when it is turned off.

**Item color schemes.** An item's own colors now come from the color scheme its appearance names. This also applies to ordinary equipped gear.

### Saved outfit colors

The character's gear file has two new kinds of line. Files without them still load.

| Line | Meaning |
| :--- | :--- |
| `dye <outfit> <slot> <primary> <secondary>` | The colors of one outfit slot (1 to 9). Each color is `-` for the item's own, `h<hue id>` for a garment hue, or `c<rrggbb>` for a mixed color. |
| `match_chest <outfit>` | The outfit's other pieces take the chest's colors. |

### Differences from the sketch below

- There is no `level` mode and no `OPENHERO_WARDROBE_MODE` setting. Styles are always collected, and the testing option replaces `unlocked`.
- Outfits stay in the character's gear file, so there is no `outfits.txt`.
- The window lives in the `openhero` crate beside the Outfitter, not in its own crate.
- Colors are never locked.
- The garment palette has 737 hues in the current install, not 142.

### Still open

- A new color is painted on the processor, so the game pauses for a moment the first time a color is used on a piece. Going back to a color already seen is quick.
- The whole body is rebuilt on each change, not only the changed piece.
- Shields, focuses, knives and scatterguns cannot be restyled, as in the Outfitter.

---

# Original design sketch

Design plan for an optional, opt-in appearance/transmog system combining **WoW-style Appearance Collections** (visual unlocks decoupled from stat gear, saved outfit presets, free/unified browsing) with **WildStar Holo-Wardrobe-style direct dyeing** (picking primary and secondary dye colors directly per slot from SWTOR's dye palette without consumable dye modules).

---

## 1. Opt-In Modes & Core Rules

Selectable in Options (`gameplay.txt`) or via `OPENHERO_WARDROBE_MODE=off|collect|level|unlocked` (parsed once in `Config`, `OPT-06`):

| Mode | Unlock Rule | Intended Playstyle |
| :--- | :--- | :--- |
| **`off`** | Disabled (standard equipped/preset look) | Zero overhead; preserves default behavior. |
| **`collect`** | Appearances unlock permanently when the player loots, buys, or equips an `itm.*` item referencing that appearance. | Classic WoW-style collection hunting without bag bloat or Cartel Collections unlocks. |
| **`level`** | Appearances unlock automatically as `player.level >= item.minimum_level` (or `base_level`). | Natural RPG visual progression curve without RNG grinding or store gates. |
| **`unlocked`** | All valid player-wearable armor and weapon appearances (plus all dyes) are unlocked by default from level 1. | Sandbox / RP / dress-up mode. |

### Direct Dyeing (Holo-Wardrobe Style)
- Every armor slot exposes **Primary** and **Secondary** dye pickers directly in the wardrobe UI, populated from SWTOR's `garmenthue` palette (`142` verified garment dyes).
- Includes per-outfit toggles for **Unify to Chest** (copies chest primary/secondary dye to linked slots), **Reset Slot Dye**, and **Hide Head Slot**.
- Dye unlocks can either be all-unlocked by default (recommended for `level` and `unlocked`) or tied to `collect` mode via a sub-setting (`wardrobe_unlock_all_dyes`).

---

## 2. Attachment Points in Existing Code

### A. Item, Appearance, & Dye Data (`crates/fmt_swtor`, `crates/swtor_world`)
Much of the underlying reader plumbing already exists:
- **Item metadata (`crates/fmt_swtor/src/gom/known.rs:1805-1873`):** `ItemRecord` already decodes `name_encoded`, `icon`, `slot_types`, `base_level`, `minimum_level`, `base_quality`, `appearance_spec`, `appearance_by_class` (`appearance_for_class`), `weapon_spec`, and `weapon_appearance_spec`.
- **Item appearance metadata (`known.rs:1884-1907`):** `ItemAppearanceRecord` already decodes `color_scheme`, `vo_sound_type_override`, `fx_spec`, and `fx_default_color`.
- **Slot indices & dyes (`crates/swtor_world/src/appearance.rs`):** `slot_index` (reads `art/dynamic/<slot>/index.xml`), `colour_table(install, "garmenthue")`, `dye_palette`, `garment_dyes`, `item_appearance_for_item`, and `weapon_mesh_from_item` are already implemented.
- **Palette recoloring (`crates/swtor_world/src/palette.rs`):** `Recolour`, `recolour`, and `hue_pixel` already drive primary/secondary dye application.

**New module (`crates/swtor_world/src/wardrobe.rs`):**
- Builds a deduplicated `WardrobeCatalog` keyed by visual identity `(slot, model_name, material_name)` rather than raw `itm.*` ID, so 15 stat-variant items sharing the same model collapse into one wardrobe entry carrying the lowest `minimum_level` / `base_level` and all source `itm.*` IDs.
- Exposes `is_unlocked(entry, mode, player_level, unlocked_set)` and `dyes()` (cached `garmenthue` swatches with preview RGB values).
- Persists the catalog index in `crates/store` keyed by install fingerprint so startup does not re-scan `itm.*` records.

### B. Persistence (`OPENHERO_SETTINGS`)
Plain-text files in OpenHero's existing settings directory (alongside `character.look`, `quests.txt`, `gameplay.txt`):
- `wardrobe.txt`: active unlock mode, unlocked appearance IDs (used in `collect` mode), and unlocked dye IDs.
- `outfits.txt`: named outfit presets (`active_preset`, per-slot appearance ID, primary/secondary dye IDs, `unify_to_chest`, `hide_head`, weapon overrides).

### C. Live Character Dressing & Preview UI (`crates/viewer_wardrobe/`)
To avoid expanding `crates/openhero/src/main.rs` (11,136 lines, `RW-08`), implement the UI and preview in a dedicated plugin crate `crates/viewer_wardrobe` (with a `--config profile.release.package.viewer_wardrobe.incremental=true` line in `scripts/viewer-quick.sh`):
- **Decouple look from stats:** `ActiveWardrobeOutfit` overrides the visual slots passed to `viewer_bodies::dress_unit` / `attach_outfit`, while `Loadout` / `itmEquipModStats` continues to drive combat stats independently.
- **Single-slot incremental updates:** Changing one slot or dye swatch rebuilds only that piece's mesh/material (rather than re-dressing the entire character).
- **Live 3D turntable preview:** Reuse the offscreen camera + `RenderLayers` pattern from `crates/openhero/src/portrait.rs` (`PORTRAIT_LAYER`) for a rotatable preview character inside the wardrobe window.
- **Native Bevy UI panel:** Slot tabs (`Head`, `Chest`, `Hands`, `Waist`, `Legs`, `Feet`, `Wrists`, `Mainhand`, `Offhand`), search + level/unlocked filters, virtualized appearance list, direct Primary/Secondary dye swatch grid, *"Unify to Chest"*, and named preset bar.

---

## 3. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

A live, browsable wardrobe with instant dye previewing touches several open audit items:

### Critical Dependencies
- **`RW-05` (`PINF`/`PBCK` Catalog & Zero-Copy `FieldCursor<'a>`):** Scanning all `itm.*` GOM records to build the `level` / `collect` wardrobe catalog would currently touch hundreds of buckets and balloon `PrototypeCatalog::bucket_cache` (the same unbounded-RAM issue noted in `OPT-12` for `Missions::reindex`). `RW-05` (bounded LRU `bucket_cache` + `FieldCursor<'a>` reading only 6 item fields) + caching the built index in `crates/store` keeps startup and RAM bounded.
- **`RW-06` (`AppearanceCache` & Streaming XML):** `swtor_world::appearance::slot_index` and `colour_table` currently have zero caching and re-parse multi-MB `index.xml` and `garmenthue/index.xml` files on every call (`OPT-36` notes the same stall in `looktool`). `RW-06` parses each slot XML once per process.
- **`RW-01` (GPU-Compressed DDS & Material Pipeline):** Currently every dye click runs CPU `palette::recolour` + `to_linear`/`to_srgb` (`powf`), formats `{:?}` cache keys in `Library::capped_maps_dyed`, keys `Library::recoloured` by `Arc::as_ptr` (breaking deduplication), and keeps uncompressed RGBA8 CPU copies forever. `RW-01` (sRGB LUTs or shader-side dye evaluation, typed cache keys, `RENDER_WORLD` uploads, and evicting temporary preview textures when the wardrobe closes) makes clicking through 142 dye swatches instantaneous without leaking VRAM.

### Supporting Optimizations
- **`RW-07` (`CompiledSkeleton` & `skinned_with` spatial grid):** Swapping a single armor piece currently runs `O(V_unweighted × V_weighted)` nearest-vertex search and MikkTSpace tangent generation per submesh. `RW-07` + worker-thread piece prep prevents frame hitches when scrolling through outfits.
- **`OPT-31` (`OutfitMeshCache`) & `OPT-36` (`looktool` patterns):** Share `OutfitMeshCache` between the live player, turntable preview, and any simulated population; use virtualized UI rows, cached filter indices, and async thumbnail generation from day one.
- **`RW-03` (Flash HUD Transport):** Keeping the Holo-Wardrobe in native Bevy UI avoids fighting SWTOR's Scaleform `Outfitter` SWF in Ruffle and aligns with `RW-03` Option B while coexisting cleanly with `flash_hud` (hiding/pausing Flash overlays while the wardrobe is open).

---

## 4. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR):** Implement `swtor_world::wardrobe` data structures, deduplication by visual identity, the three unlock modes (`collect`, `level`, `unlocked`), and `wardrobe.txt` / `outfits.txt` persistence.
2. **Phase B (after `RW-05` + `RW-06`):** Wire full `itm.*` / `ipp.*` + `art/dynamic` catalog building with `crates/store` caching and cached `garmenthue` dye swatches.
3. **Phase C (after `RW-01` fast/shader dyeing + `RW-07`):** Build `crates/viewer_wardrobe` with single-slot live swapping, direct Primary/Secondary dye swatches, rotatable 3D preview, and preview-texture eviction on close.
