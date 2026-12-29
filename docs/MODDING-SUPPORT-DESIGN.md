# Modding Support, Authoring, & Scripting Architecture Design

> **Status (29 December 2026): a plan, mostly not built.** [`MODS.md`](MODS.md) describes what works today.
>
> - **Built:** one profile that turns addons on and off (`crates/tor_vfs/src/profile.rs`), the addon list in Preferences and in the launcher, addon packages exported from the look tool, SWTOR Mod Manager `.zip` files read as addons, and textures, models and similar files that change without a restart. The manifest is now `addon.txt`; an old `mod.txt` is still read.
> - **Not built:** load-order classes and several profiles (§2A), overlays applied to records and new records (§2B), custom items (§3), map editing (§4), quest and dialogue editing (§5), and Lua, WASM and native plugins (§6).
> - The crates `viewer_mods`, `viewer_editor`, `mod_lua` and `mod_wasm` do not exist. They are proposals.

Design plan extending OpenHero's existing override and package foundation (`docs/MODS.md`, `crates/tor_vfs/src/{overrides,overlay,package}.rs`, `crates/looktool/src/{manager,modpkg}.rs`) into a complete, non-destructive modding platform covering **virtual profiles**, **custom items & gear**, **map editing**, **quest & dialogue editing**, **sandboxed Lua scripting**, and **custom Rust code extensibility** (`docs/DESIGN.md §6, §14, §17`).

---

## 1. What Already Exists vs. What This Adds

OpenHero already implements:
- **Loose overrides (`crates/tor_vfs/src/overrides.rs`):** Flat, nested, and 16-hex hash file replacement without modifying `.tor` archives.
- **Mod packages (`crates/tor_vfs/src/package.rs`):** `mod.txt` manifests, `affects sim` flagging (`carries_sim`), and co-op diffing (`package::differing`).
- **Declarative record & look overlays (`crates/tor_vfs/src/overlay.rs`):** Field-level `Layer` / `Plan::build` / `Plan::apply` and `LookFile` parsing.
- **Mod export (`crates/looktool/src/modpkg.rs`):** Exporting `.zip` mod packages from `looktool`.

This design builds six layers on top of that foundation (resolving `docs/MODS.md §8–§9`):
1. **Virtual Mod Profiles & Load-Order Classes** (`base` → `content` → `patch`)
2. **Cached Record Overlays & Virtual New Records** (`add <kind> <fqn>`)
3. **Custom Items (Armor, Weapons, Cosmetics, & Gear)**
4. **Map Editing** (non-destructive area/room/spawner/lighting/collision deltas)
5. **Quest & Dialogue Editing** (`qst.*`, `cnv.*`, `.stb` overlays)
6. **Code Extensibility** — **Sandboxed Lua scripting** (deterministic & co-op safe) and **Custom Rust code** (cross-platform WASM plugins + native Cargo plugin crates)

---

## 2. Virtual Profiles, Overlays, & Virtual Records

### A. Virtual Mod Profiles & Load-Order Classes (`crates/tor_vfs/src/package.rs`, `profile.rs`)
- Extend `Manifest` (`package.rs:41`) with:
  - `class = base | content | patch` (default `content`, resolving `MODS.md §9`).
  - Optional `scripts = [...]` / `wasm = "..."` declarations (automatically implying `affects sim = true` when sim hooks are requested).
- Sort active packages deterministically by `(class_rank, topological_after_order, package_id)`.
- Add `ModProfile` saved in `OPENHERO_SETTINGS/profiles/<name>.txt` (`Vanilla`, `Enhanced`, `Co-op`, custom) so players toggle and reorder mods without moving files in `override/`.
- Compute a unified **`profile_fingerprint: u64`** over enabled files, overlays, data patches, and scripts for co-op handshake (`package::differing`) and `crates/store` cache invalidation.

### B. Cached Record Overlays & Virtual New Records (`crates/swtor_world/src/catalog.rs`, `crates/tor_vfs/src/overlay.rs`)
- **Resolved `list remove` matching (`MODS.md §9`):** Compare resolved typed values so `ref fx.zap` and `fx.zap` match identically.
- **Cached overlay evaluation (`MODS.md §9`):** Apply `overlay::Plan` once when populating `PrototypeCatalog`'s decoded-record LRU cache (keyed by `(record_id, profile_fingerprint)`).
- **Virtual new records (`MODS.md §8`):** Support `add <kind> <fqn>` blocks in mod overlays, stored in a `VirtualRecords` table inside `PrototypeCatalog` using deterministic synthetic IDs in a reserved high-bit namespace (`0x8000_0000_0000_0000 | hash(fqn)`):
  - Lookup order: `disable` tombstone → `VirtualRecords` → base `PINF`/`PBCK` record + `overlay::Plan`.
  - Lets mods add new items, outfits, NPCs, abilities, spawners, and quests without repacking binary `.tor` buckets.

---

## 3. Custom Items (Armor, Weapons, Cosmetics, & Gear)

- **Virtual `itm.*` & `ipp.*` records (`crates/fmt_swtor/src/gom/known.rs:1805-1907`):**
  - Mods declare new items using the existing `ItemRecord` and `ItemAppearanceRecord` schema (`name_encoded`, `icon`, `slot_types`, `minimum_level`, `base_level`, `base_quality`, `itmEquipModStats`, `appearance_spec`, `appearance_by_class`, `weapon_spec`, `weapon_appearance_spec`, `sound_type`, `fx_spec`, `fx_default_color`).
- **Custom visual assets & slot registration:**
  - Loose `.gr2` meshes (plus optional future `.gltf`/`.glb` import pipeline), `.dds` textures (BC1/BC3 via `RW-01`, or PNG/TGA fallback), `.mat` shaders, and dye-mask maps live in the package's `files/` directory.
  - Declarative `appearance/*.patch` files append new slot/weapon entries directly into `AppearanceCache` (`RW-06`) instead of replacing multi-MB `art/dynamic/<slot>/index.xml` files wholesale.
- **Automatic system integration:**
  - Custom items automatically appear in `swtor_world::wardrobe` (`docs/WARDROBE-TRANSMOG-DESIGN.md`), can be appended to `npcVendorPackages` / `npcLootPackages` via record overlays, or granted via `sim`/console/Lua commands.

---

## 4. Map Editing (`crates/swtor_world`, `crates/viewer_editor`)

- **Non-destructive Area Delta files (`areas/<area_id>.patch`):**
  - Layered onto `ParsedArea` (`crates/swtor_world/src/areas.rs`) at load time without editing binary `area.dat` or `room.dat`:
    - `add_prop` / `move_prop` / `hide_prop` (model path, position, rotation, scale, room ID, `collides: bool`)
    - `add_placeable` / `add_spawner` (referencing stock or virtual `npc.*` / `plc.*` records, encounter groups, and optional `pth.*` patrol/looping paths)
    - `add_light` / `edit_room_profile` (`.lit` lamp placement and `area.dat` section 3 lighting/fog overrides)
    - `add_trigger` / `add_map_link` (trigger volumes for quests, Lua hooks, and minimap page switches)
- **Collision & Pathfinding sync (`crates/swtor_world/src/collision.rs`):**
  - Added, moved, or hidden collidable props feed directly into `Collision::from_placed_refs` (and `RW-04`'s top-level BVH) so edited rooms and custom obstacles block movement and `find_path` cleanly.
- **In-Engine Editor (`crates/viewer_editor`):**
  - Separate plugin crate (with incremental config in `scripts/viewer-quick.sh`) providing a fly-camera, transform gizmos (translate/rotate/scale), an asset browser backed by `tor_vfs` + `Library`, and one-click export to `areas/<area_id>.patch` inside a `mod.txt` package.

---

## 5. Quest & Dialogue Editing (`crates/swtor_world/src/{quests,cutscene,conditions}.rs`)

- **Virtual Missions (`quests/<name>.qst.txt`):**
  - Plain-text mission definitions declaring title, level, flags, ordered steps, tasks (`kill <npc>`, `talk <npc>`, `interact <plc>`, `enter_trigger <id>`), `cnd.*` prerequisites, and rewards.
  - Merged into `Missions` (`crates/swtor_story/src/quests.rs`) and indexed into `Missions::kills` / `Missions::talks` (automatically honored by `sim_pop` quest protection and the Flash/Bevy Mission Log).
- **Virtual Conversations (`cnv/<name>.cnv.txt`):**
  - Plain-text dialogue graphs specifying speaker actors, stage/camera marks (`CAM*` / `AUTO`), dialogue wheel reply choices, `cnd.*` branch conditions, quest step advances, Lua hook calls, and optional loose `.ogg`/`.wav` voice-over files (plus subtitle text).
- **Additive String Tables (`strings/<lang>.txt`):**
  - Key-value string overlays merged on top of `.stb` lookups so custom items, quests, and dialogue lines localize cleanly without replacing binary `.stb` files.

---

## 6. Scripting via Lua & Custom Rust Code

### A. Sandboxed Lua Scripting (`crates/mod_lua`)
- **Runtime:** Embedded Lua 5.4 or Luau VM (`mlua`, with `io`, `os`, `debug`, and native `package.loadlib` stripped).
- **Two strict hook domains:**
  1. **Simulation hooks (`affects sim = true` required in `mod.txt`):** `on_sim_tick`, `on_unit_spawn`, `on_ability_cast`, `on_damage`, `on_unit_death`, `on_trigger_enter`, `on_quest_step`.
     - Exposed API uses only deterministic `sim` primitives (`EntityId`, `AbilityId`, `Centi`, `Ms`, seeded `world.rng()` — never wall-clock time or unordered iteration) so co-op lockstep is preserved.
  2. **Client / UI hooks (cosmetic, safe when peers differ):** `on_area_load`, `on_hud_event`, `on_chat_command`, custom notifications, camera/VFX triggers.
- **Safety budgets:** Enforce per-callback instruction and memory limits (via VM interrupt/hook) so a broken script aborts with a logged `Notice` instead of hanging the 40 Hz sim loop.
- **Live reload:** When `OPENHERO_MOD_DEV=1` is set, reload modified `.lua` scripts on file save without restarting the viewer.

### B. Custom Rust Code Extensibility
Because Rust has no stable native `cdylib` ABI across compiler versions or Bevy ECS internals, support custom Rust in **two complementary tiers**:

1. **Distributed Binary Mods — Rust compiled to WebAssembly (`crates/mod_wasm`, `wasmtime` + WIT component model):**
   - Mod authors write Rust against a versioned `openhero-mod-sdk` crate and compile to `.wasm` (`wasm32-wasip2` / `wasm32-unknown-unknown`), shipped in a `mod.txt` package (`wasm = "plugin.wasm"`).
   - **Advantages:** One `.wasm` runs on Windows, Linux, macOS, and Android; ABI-stable across OpenHero releases; memory-sandboxed; and deterministic for `affects sim` co-op (using the same deterministic `sim` host API as Lua, at near-native speed).
2. **Deep Engine Extensions — Native Rust Workspace Plugin Crates (`crates/mod_*`):**
   - For total conversions, custom Bevy render passes, WGSL shaders, or physics overrides that need direct ECS/GPU access, define an `OpenHeroModule` trait (wrapping Bevy `Plugin` + `sim` hook registration).
   - Native crates are compiled into the workspace via Cargo feature flags (or a custom launcher binary), avoiding unsafe `cdylib` ABI mismatches while keeping full Rust/Bevy performance.

---

## 7. In-Engine Mod Manager & Authoring UX (`crates/viewer_mods`, `crates/looktool`)

- **Mod Manager panel (`crates/viewer_mods`):** Profile switcher, enable/disable toggles, load-order controls, `affects sim` badges, and `tor_vfs::package::Notice` conflict/error diagnostics.
- **NPC & Player Look Export (`DESIGN.md §17`, `MODS.md §9`):** Export restyled NPCs or saved player `character.look` faces directly as `mod.txt` packages via `looktool::modpkg::Mod` and `overlay::LookFile`.
- **Dev Hot-Reload (`OPENHERO_MOD_DEV=1`):** Reuse `crates/tuning`'s 2 Hz mtime polling for active mod `looks/`, `overlays/`, `areas/`, `quests/`, `scripts/`, and `data/` folders, invalidating only affected cache keys.

---

## 8. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`RW-10` & `OPT-22` (`crates/tor_vfs` — CRITICAL):** `overrides::scan` (`overrides.rs:196-200`) currently builds `by_base: HashMap<String, Vec<&str>>` over all 800,000 archive names *before* checking if `override_dir` has any flat files, and `read_prefix` reads entire override files via `fs::read`. Short-circuiting `overrides::scan`, prefix-only reads, and `DirEntry::metadata` (KJK `5ba8505`) are prerequisites for fast multi-profile scanning.
- **`RW-05` (`PrototypeCatalog` + Bounded Decoded-Record LRU — CRITICAL):** Provides the exact caching seam for `overlay::Plan` and `VirtualRecords` (items, quests, NPCs) without RAM bloat.
- **`RW-06` (`AppearanceCache` — HIGH):** Ensures declarative `appearance/*.patch` entries (custom armor/weapons/dyes) apply once per process instead of re-parsing multi-MB `index.xml` files.
- **`RW-04` (Two-Level BVH Collision — HIGH for Map Editing):** Fast top-level BVH rebuilds let map edits add/move collidable props and immediately update walking and `find_path` without frame spikes.
- **`OPT-12` (`Missions::by_id`) & `OPT-32` (`crates/sim` Indexing — HIGH for Quests & Scripting):** `O(1)` mission and unit/ability index maps keep virtual quest lookups and 40 Hz Lua/WASM callbacks fast with zero `Unit` cloning.
- **`RW-01` (DDS Pipeline) & `OPT-35` (`crates/store`):** Modded `.dds` textures flow through the same GPU-compressed upload path; `store::Store` keys caches by `(install_fingerprint, profile_fingerprint)` without per-hit mtime writes.
- **`OPT-36` (`crates/looktool`) & `RW-08` (`main.rs` Split):** Fixing `looktool`'s startup/UI stalls strengthens mod authoring, while keeping `viewer_mods`, `viewer_editor`, `mod_lua`, and `mod_wasm` in separate crates keeps `openhero/src/main.rs` lean.

---

## 9. Suggested Rollout Order

1. **Phase A (Profiles & Overlays — alongside `RW-10`/`OPT-22`):** Short-circuit `overrides::scan`, add `Manifest::class`, `ModProfile`, and `profile_fingerprint`.
2. **Phase B (Virtual Records, Custom Items, & Quests — after `RW-05` + `RW-06` + `OPT-12`):** Add cached `overlay::Plan`, `VirtualRecords` (`itm.*`, `ipp.*`, `qst.*`, `cnv.*`), `strings/*.txt`, and `appearance/*.patch`.
3. **Phase C (Map Deltas & Editor — after `RW-04`):** Add `areas/<area_id>.patch` loading onto `ParsedArea` + BVH collision rebuild, plus `crates/viewer_editor`.
4. **Phase D (Lua & Rust Extensibility — after `OPT-32`):** Add sandboxed `crates/mod_lua` with deterministic `sim` + client hooks, followed by `crates/mod_wasm` (`openhero-mod-sdk`) and the native `OpenHeroModule` workspace plugin trait.
