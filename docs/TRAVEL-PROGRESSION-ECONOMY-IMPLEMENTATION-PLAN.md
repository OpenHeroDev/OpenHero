---
schema_version: 1
id: travel-progression-economy-plan
title: Travel, progression, and RPG economy
created: 2026-12-21
status: pending
slices:
  - 8
  - 9
  - 10
  - 15
depends_on:
  - id: quest-phasing-content-plan
    description: Shared world-state, area transitions, and mission progression foundations
rollout_order:
  - WP-5.1
  - WP-3.1
  - WP-2.1
  - WP-2.2
  - WP-2.3
  - WP-1.1
  - WP-1.2
  - WP-1.3
  - WP-3.2
  - WP-3.3
  - WP-4.1
  - WP-4.2
  - WP-4.3
  - WP-5.2
  - WP-5.3
---

# Travel, progression, and RPG economy

> **Status on 29 December 2026: mostly built.** Most `status: pending` lines below were never updated.
>
> - **Built:** WP-1.1, WP-1.2, WP-1.3, WP-2.1, WP-2.3, WP-3.1, WP-3.2, WP-3.3, WP-4.2, WP-4.3 and WP-5.1.
> - **Partly built:** WP-2.2. Abilities open by level, and the Require Class Trainer option holds them back, but trainers do not teach yet.
> - **Only a library, not used by the game:** WP-4.1 (`crates/swtor_story/src/crafting.rs`), WP-5.2 (the world-event log in `crates/swtor_story/src/save.rs`) and WP-5.3 (`spawn_alt_companion` in `crates/openhero/src/spawner.rs`).

This plan covers the remaining travel mechanics, character leveling and ability progression, shared item indexing, loot and vendor economy, crafting and gathering, story mail, and unified per-character and legacy save state for OpenHero. Every work package uses consistent YAML metadata blocks so scripts and agents can track status, dependencies, files, symbols, and verification commands.

## Baseline on main

A substantial portion of the older December 6 travel, XP, loot, and vendor design documents is already implemented in the repository.

- Taxis already run end to end in `crates/swtor_story/src/taxi.rs` and `crates/openhero/src/taxi.rs`. They read `mpn.*.taxi.*` and `tax.*` routes, fares, and vehicles, open `UI.Window.TaxiWindow`, fly the speeder along the area path, track terminal discovery, and persist discovered terminals and credits per `.toon`.
- Area exits and ship boarding already run in `crates/viewer_area/src/area_exits.rs` and `crates/viewer_area/src/area_switch.rs`. They handle scripted travel actions, class ship boarding (`abl.placeables.ship.shipenter`), ship exit (`abl.placeables.ship.exitingship`), and in-session area switching behind the loading screen.
- Experience and leveling already run in `crates/openhero/src/experience.rs` using `qstExperiencePrototype` in `crates/swtor_story/src/quest_rewards.rs`. They cover kill XP, mission XP, group XP sharing, rested XP accumulation, and `.toon` level and XP storage.
- Corpse loot and loot tables already run in `crates/viewer_combat/src/loot.rs` and `crates/viewer_combat/src/loot_tables.rs`. They cover mission-item drops, loot beam effects, the Flash HUD loot window, corpse dissolve fades, and seeded credit, junk, and random gear rolls.
- Vendor UI and transactions already run in `crates/openhero/src/flash/vendor.rs` with buy, sell, sell-junk, and 12-slot buyback state.
- Character saves already store per-character `.toon` files in `crates/openhero/src/charselect.rs` alongside sibling `.credits` and taxi discovery files.

---

## Workstream 1 Travel completion

The goal of Workstream 1 is to finish the remaining travel mechanics from `docs/AREA-TRANSITIONS-TRAVEL-DESIGN.md` so the player can move freely across planets, shuttles, bind points, and their ship.

### WP-1.1 Quick Travel bind points and cooldowns

```yaml
id: WP-1.1
title: Quick Travel bind points and cooldowns
workstream: 1
status: pending
depends_on:
  - WP-5.1
files:
  - crates/swtor_story/src/travel.rs
  - crates/swtor_world/src/lib.rs
  - crates/openhero/src/taxi.rs
  - crates/openhero/src/travel.rs
  - crates/viewer_area/src/hydra/actors.rs
  - crates/openhero/src/flash/maps.rs
symbols:
  - is_quick_travel_forbidden
data_files:
  - travel.txt
verification:
  - cargo test -p swtor_world travel
  - cargo test -p openhero travel
```

1. Discover and store Quick Travel bind points (`mpn.*` bind terminals) in a new `crates/swtor_story/src/travel.rs` module and wire it into `crates/openhero/src/taxi.rs` or a dedicated `crates/openhero/src/travel.rs` module.
   - Discover nearby bind terminals automatically as the player approaches them, matching the existing taxi discovery pattern.
   - Persist discovered bind points and the Quick Travel cooldown timestamp in the character's save file (`travel.txt`).
2. Enforce Hydra travel restrictions using `is_quick_travel_forbidden()` in `crates/viewer_area/src/hydra/actors.rs`, which is already populated by Hydra scripts.
3. Trace the Quick Travel map and `getsMapNoteData` layout in `../OpenHero_Reference/hud_dump/`, then wire the Quick Travel map and cast bar into `flash_hud` so picking an unlocked bind point runs the Quick Travel channel and teleports the player to that terminal's coordinates.

Acceptance criteria:
- Unit tests verify bind-point discovery, cooldown gating, `is_quick_travel_forbidden`, and `travel.txt` persistence.
- Picking an unlocked bind point in the Quick Travel map runs the channel bar and moves the player to the bind point unless Quick Travel is forbidden or on cooldown.

---

### WP-1.2 Player ship Galaxy Map console

```yaml
id: WP-1.2
title: Player ship Galaxy Map console
workstream: 1
status: done
depends_on:
  - WP-5.1
files:
  - crates/viewer_area/src/area_exits.rs
  - crates/swtor_story/src/travel.rs
  - data/areas.txt
symbols:
  - LEAVE_SHIP
data_files:
  - data/areas.txt
  - travel.txt
verification:
  - cargo test -p openhero area_exits
```

This package is done. `GALAXY-MAP-SPEC.md` describes the result. One step below was not done: docking does not change the skybox. The ship has a single sky room, and its scripts draw the planet outside with placeables.

1. Detect the ship's Galaxy Map placeable (`plc.*galaxy_map*`) in `crates/viewer_area/src/area_exits.rs`.
2. Trace the Galaxy Map Scaleform movie in `../OpenHero_Reference/hud_dump/`, then build a planet destination selector backed by `mapAreasDataProto` and `data/areas.txt` filtered to reachable planetary spaceports and orbital stations.
3. Update the ship's docked planet when the player picks a destination.
   - Store `docked_area` and `docked_path` in `travel.txt` so using the ship exit door (`LEAVE_SHIP`) disembarks to the newly selected planet's spaceport instead of only returning to the last boarded spot.
   - Trigger the matching exterior planet skybox (`skyscene_room`) when the ship docks at a new planet.

Acceptance criteria:
- Selecting a planet on the ship's Galaxy Map updates `docked_area` and `docked_path` in `travel.txt` and switches the exterior skybox.
- Exiting the ship after changing destination arrives at the chosen planet's spaceport.

---

### WP-1.3 Multi-stop shuttle menus, class-specific arrivals, and pre-trip scripts

```yaml
id: WP-1.3
title: Multi-stop shuttle menus, class-specific arrivals, and pre-trip scripts
workstream: 1
status: pending
depends_on: []
files:
  - crates/viewer_area/src/area_exits.rs
  - crates/swtor_world/src/areas.rs
  - crates/swtor_combat_data/src/conditions.rs
  - data/travel/arrivals.txt
symbols:
  - Area::arrival
  - Collision::spawn_feet
data_files:
  - data/travel/arrivals.txt
verification:
  - cargo test -p swtor_world areas
  - cargo test -p openhero area_exits
```

1. Add a shuttle stop picker in `crates/viewer_area/src/area_exits.rs` when a shuttle script offers more than one valid destination outside the current area, instead of automatically taking the first usable stop.
2. Replace the first-path fallback in `Area::arrival()` in `crates/swtor_world/src/areas.rs` with a class- and faction-aware matcher (`arrival_<class>`, `arrival_republic`, `arrival_empire`), falling back to `data/travel/arrivals.txt` and `Collision::spawn_feet`.
3. Evaluate full conditions and pre-trip actions on exit scripts in `crates/viewer_area/src/area_exits.rs` so non-quest conditions (`Is Class`, `Is On Planet`, `Is Phase Owner`) are checked accurately and pre-trip fades, sounds, or hangar launch conversations run before the area switch.

Acceptance criteria:
- Unit tests verify class-aware `Area::arrival()` matching across all eight classes and multi-stop shuttle destination lists.
- Non-quest conditions on shuttle stops and exit doors gate travel accurately.

---

## Workstream 2 Progression, level-up effects, and ability training

The goal of Workstream 2 is to turn raw level and XP numbers in `crates/openhero/src/experience.rs` into a complete character progression loop.

### WP-2.1 Level-up stat recalculation, full restore, and presentation

```yaml
id: WP-2.1
title: Level-up stat recalculation, full restore, and presentation
workstream: 2
status: pending
depends_on:
  - WP-5.1
files:
  - crates/openhero/src/experience.rs
  - crates/sim/src/progression.rs
  - crates/sim/src/lib.rs
  - crates/swtor_prep/src/stats.rs
  - crates/openhero/src/flash/panels_sync.rs
symbols:
  - experience::grant
  - Curves::from_derived
data_files: []
verification:
  - cargo test -p sim progression
  - cargo test -p openhero experience
```

1. Emit a `LevelUp` event whenever `experience::grant` increments `g.player_level`.
2. Recalculate player stats on level-up using the per-level standard health and `Curves::from_derived` rating tables in `crates/swtor_prep/src/stats.rs` and `crates/sim`, then restore player HP and class resource to 100%.
3. Trigger level-up visual and audio feedback by playing the level-up `.fxspec` burst on the player entity, playing the level-up audio cue, and pushing updated level, max HP, and XP bar values into `flash_hud` through dirty-tracked panel updates.

Acceptance criteria:
- Unit tests verify stat recalculation and 100% HP and resource restoration on `LevelUp`.
- Gaining a level in game plays the level-up burst and audio cue and updates the HUD level and HP bars immediately.

---

### WP-2.2 Ability unlock progression and optional Class Trainer mode

```yaml
id: WP-2.2
title: Ability unlock progression and optional Class Trainer mode
workstream: 2
status: pending
depends_on:
  - WP-2.1
files:
  - crates/swtor_combat_data/src/abilities.rs
  - crates/openhero/src/experience.rs
  - crates/viewer_area/src/pop.rs
  - crates/openhero/src/flash/panels_sync.rs
  - data/combat/ability_levels.txt
symbols:
  - RewardTables
data_files:
  - data/combat/ability_levels.txt
verification:
  - cargo test -p swtor_world abilities
  - cargo test -p openhero experience
```

1. Read ability unlock levels from `apc.*` package entries in `crates/swtor_combat_data/src/abilities.rs`.
2. Add `data/combat/ability_levels.txt` for any ability missing a client level field so every class and discipline follows a deterministic unlock curve from level 1 through level 80.
3. Auto-grant newly unlocked abilities on level-up by default, adding them to the character's unlocked ability list and updating the Flash HUD Ability Book and quickbar diffs.
4. Add an opt-in Require Class Trainer toggle in Options that holds new abilities until the player interacts with a class trainer NPC (already recognized in `crates/viewer_area/src/pop.rs`) and pays the training fee.

Acceptance criteria:
- Unit tests verify unlock level resolution from `apc.*` and `data/combat/ability_levels.txt` across levels 1 through 80.
- In auto-grant mode, leveling up unlocks new abilities immediately; in trainer mode, new abilities require visiting a trainer NPC.

---

### WP-2.3 Tunable XP curves and Light/Dark alignment tiers

```yaml
id: WP-2.3
title: Tunable XP curves and Light/Dark alignment tiers
workstream: 2
status: pending
depends_on:
  - WP-2.1
files:
  - crates/sim/src/progression.rs
  - crates/openhero/src/experience.rs
  - crates/openhero/src/flash/alignment.rs
  - crates/openhero/src/config.rs
  - data/combat/progression.txt
symbols:
  - ProgressionTable
data_files:
  - data/combat/progression.txt
verification:
  - cargo test -p sim progression
  - cargo test -p openhero alignment
```

1. Externalize XP pacing to `data/combat/progression.txt` and add an Options XP Rate Multiplier (`1x`, `2x`, `12x Class Story`) so solo players can choose classic or fast leveling without recompiling.
2. Add Light I through V and Dark I through V rank thresholds in `crates/sim/src/progression.rs`, persist `light_points` and `dark_points` per character, and wire tier changes into `crates/openhero/src/flash/alignment.rs`.

Acceptance criteria:
- Unit tests verify `ProgressionTable` parsing, XP rate multipliers, and Light I–V / Dark I–V rank transitions.

---

## Workstream 3 Shared ItemCatalog, boss loot pools, and vendor repair

The goal of Workstream 3 is to unify item indexing across loot, vendors, crafting, and wardrobe while closing the remaining economy gaps from `docs/LOOT-TABLES-RECONSTRUCTION-DESIGN.md`.

### WP-3.1 Persistent shared ItemCatalog

```yaml
id: WP-3.1
title: Persistent shared ItemCatalog
workstream: 3
status: pending
depends_on: []
files:
  - crates/swtor_story/src/item_catalog.rs
  - crates/swtor_world/src/lib.rs
  - crates/store/src/lib.rs
symbols:
  - ItemCatalog
  - FieldCursor
data_files: []
verification:
  - cargo test -p swtor_world item_catalog
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- check
```

1. Build `crates/swtor_story/src/item_catalog.rs` to scan `itm.*` prototypes once using `FieldCursor<'a>` (reading only level, quality, binding rule, value, slot types, armor/weapon spec, appearance spec, icon, and FQN tags).
2. Bucket items by `(level_band, base_quality, category)` across `trash_junk`, `medpac_stim`, `armor`, `weapon`, `mod_enhancement`, `companion_gift`, and `crafting_mat`, excluding Cartel Market (`mtx.*` / `cm.*`), dev items, and BoP-only quest items from random world drops.
3. Cache the compiled index in `crates/store` keyed by `(install_fingerprint, profile_fingerprint)` so subsequent startups load the catalog in milliseconds without re-scanning GOM buckets.

Acceptance criteria:
- Unit tests verify bucket classification, Cartel Market / BoP exclusion, and `crates/store` cache round-trip.
- Live-archive build completes without unbounded memory growth and loads from cache on the second run in milliseconds.

---

### WP-3.2 Data-driven loot tables, boss pools, and area loot

```yaml
id: WP-3.2
title: Data-driven loot tables, boss pools, and area loot
workstream: 3
status: pending
depends_on:
  - WP-3.1
files:
  - crates/viewer_combat/src/loot_tables.rs
  - crates/viewer_combat/src/loot.rs
  - data/combat/loot_tables.txt
  - data/combat/boss_loot.txt
symbols:
  - LootTables
data_files:
  - data/combat/loot_tables.txt
  - data/combat/boss_loot.txt
verification:
  - cargo test -p openhero loot_tables
  - cargo test -p openhero loot
```

1. Move hardcoded constants out of `crates/viewer_combat/src/loot_tables.rs` into `data/combat/loot_tables.txt` and add `data/combat/boss_loot.txt` for curated Champion and Boss overrides.
2. Add zone and flashpoint boss pools using `ItemCatalog` (for example matching `itm.fp.esseles.*` on Esseles bosses) and add an optional Personal or Discipline Smart-Loot bias weighting armor and weapon drops toward the player's active discipline.
3. Add area-loot pickup in `crates/viewer_combat/src/loot.rs` so looting one corpse gathers nearby lootable corpses within range into one loot window.

Acceptance criteria:
- Unit tests verify `loot_tables.txt` and `boss_loot.txt` parsing, smart-loot weighting, and area-loot corpse aggregation.

---

### WP-3.3 Vendor specialty stock and equipment repair

```yaml
id: WP-3.3
title: Vendor specialty stock and equipment repair
workstream: 3
status: pending
depends_on:
  - WP-3.1
  - WP-5.1
files:
  - crates/openhero/src/flash/vendor.rs
  - crates/openhero/src/flash/inventory_ui.rs
  - crates/openhero/src/flash/commands.rs
symbols:
  - VendorOffer
  - BuybackEntry
data_files: []
verification:
  - cargo test -p openhero vendor
```

1. Back `crates/openhero/src/flash/vendor.rs` with `ItemCatalog` so vendors infer stock cleanly from NPC specialty (`medpac`, `armor`, `weapon`, `mod`, `gift`, `stim`, `general`) and area level band without per-open candidate decoding hitches.
2. Add equipment durability and repair (`NPC_VENDOR_REPAIR`): track equipped item durability (with an opt-out toggle in Options), deduct a small share on player defeat, and wire the Repair and Repair All buttons in `VendorWindow` to deduct credits and restore durability.

Acceptance criteria:
- Opening a vendor populates specialty stock instantly from `ItemCatalog`.
- Clicking Repair or Repair All restores damaged equipment durability and deducts credits from the character's balance.

---

## Workstream 4 Crafting, crew skills, gathering nodes, and story mail

The goal of Workstream 4 is to bring the economy loop from `docs/CRAFTING-CREW-SKILLS-DESIGN.md` online using the client's `schem.*`, `plc.*`, and `.stb` data.

### WP-4.1 Crafting schematics and crew-skill missions

```yaml
id: WP-4.1
title: Crafting schematics and crew-skill missions
workstream: 4
status: pending
depends_on:
  - WP-3.1
  - WP-5.1
files:
  - crates/swtor_story/src/crafting.rs
  - crates/swtor_world/src/lib.rs
  - crates/fmt_swtor/src/gom/known.rs
  - data/crafting/rules.txt
symbols:
  - SchematicCatalog
  - SchematicRecord
  - ItemCatalog
data_files:
  - data/crafting/rules.txt
  - crafting.txt
verification:
  - cargo test -p swtor_world crafting
```

1. Build `crates/swtor_story/src/crafting.rs` to index `schem.*` (`SchematicRecord` in `crates/fmt_swtor/src/gom/known.rs`) alongside `ItemCatalog` and store the compiled `SchematicCatalog` in `crates/store`.
2. Add `data/crafting/rules.txt` defining craft durations by tier, companion influence efficiency and crit bonuses, reverse-engineering upgrade chances (Green to Blue to Purple within the same output family) plus material refunds, and an optional Instant Craft toggle.
3. Generate Crew-Skill mission lists for all gathering and mission skills across grades 1 through 11 from `ItemCatalog` material and companion-gift buckets, and persist learned schematics, skill levels (`1..=700`), and active craft queues in `crafting.txt`.

Acceptance criteria:
- Unit tests verify `SchematicCatalog` construction, reverse-engineering upgrade matching, craft queue timing, and `crafting.txt` round-trip persistence.

---

### WP-4.2 World gathering nodes

```yaml
id: WP-4.2
title: World gathering nodes
workstream: 4
status: pending
depends_on:
  - WP-3.1
  - WP-4.1
files:
  - crates/swtor_story/src/placeables.rs
  - crates/viewer_area/src/area_stream.rs
  - crates/viewer_combat/src/combat_input.rs
symbols:
  - placeable_infos
data_files:
  - data/crafting/rules.txt
verification:
  - cargo test -p swtor_world placeables
```

1. Tag gathering placeables (`plc.gathering.*`, Scavenging, Archaeology, Bioanalysis, Slicing) during the existing `ParsedArea` pass in `crates/swtor_story/src/placeables.rs`.
2. Wire node harvesting and respawn in `crates/openhero`: interacting runs a harvest channel bar, awards 2 to 6 area-grade materials from `ItemCatalog`, increments the matching gathering skill level, hides the node, and respawns it after the configured timer (default 180 seconds).

Acceptance criteria:
- Interacting with a gathering node plays a harvest channel, grants grade-matched materials, hides the node, and respawns it after the timer expires.

---

### WP-4.3 Story mail and mailboxes

```yaml
id: WP-4.3
title: Story mail and mailboxes
workstream: 4
status: pending
depends_on:
  - WP-5.1
files:
  - crates/swtor_story/src/mail.rs
  - crates/openhero/src/flash/mail_ui.rs
  - crates/viewer_combat/src/combat_input.rs
symbols:
  - MailInbox
data_files:
  - mail.txt
verification:
  - cargo test -p swtor_story mail
```

1. Deliver a letter to the inbox in `crates/swtor_story/src/mail.rs` when a mission script runs its `Send Mail` command. The client files hold the letters' senders, titles and text, but not which of them belong to a letter name. OpenHero's own list in `data/quests/letters.txt` matches 1,123 letters to their text, and marks 163 of those matches as likely. A letter that is not in the list says that its text is missing. Attachments are not in the client files.
2. Persist inbox messages and claimed flags in `mail.txt`.
3. Trace the Mailbox Scaleform movie in `../OpenHero_Reference/hud_dump/`, then wire mailbox placeables (`plc.*mailbox*`) and the Flash HUD mail indicator so players can read story follow-up letters and claim attached credits or items.

Acceptance criteria:
- Unit tests verify that a script letter arrives once, and that `mail.txt` keeps letters, attachments and what was claimed.

---

## Workstream 5 Unified save layout, character roster, and legacy state

The goal of Workstream 5 is to consolidate scattered save files into the clean, versioned layout from `docs/SAVE-ROSTER-LEGACY-DESIGN.md` so multi-character play, Shared World State, and future alt companions work without breaking migrations.

### WP-5.1 Versioned per-character save directory and non-destructive migration

```yaml
id: WP-5.1
title: Versioned per-character save directory and non-destructive migration
workstream: 5
status: pending
depends_on: []
files:
  - crates/swtor_story/src/save.rs
  - crates/swtor_world/src/lib.rs
  - crates/openhero/src/charselect.rs
  - crates/openhero/src/story.rs
  - crates/openhero/src/taxi.rs
  - crates/openhero/src/main.rs
symbols:
  - SaveProfile
  - LegacyRoster
data_files:
  - legacy/roster.txt
  - legacy/wardrobe.txt
  - legacy/world_events.txt
  - legacy/galaxy_canon.txt
  - saves/<char_id>/character.txt
  - saves/<char_id>/character.look
  - saves/<char_id>/quests.txt
  - saves/<char_id>/gear.txt
  - saves/<char_id>/outfits.txt
  - saves/<char_id>/companions.txt
  - saves/<char_id>/travel.txt
  - saves/<char_id>/crafting.txt
  - saves/<char_id>/mail.txt
verification:
  - cargo test -p swtor_world save
  - cargo test -p openhero charselect
```

1. Create `crates/swtor_story/src/save.rs` implementing atomic writes (`write tmp` then `rename`) and `schema_version = 1` for `legacy/` and `saves/<char_id>/`.
2. Replace scattered file I/O in `crates/openhero/src/charselect.rs`, `crates/openhero/src/story.rs`, `crates/openhero/src/taxi.rs`, and `crates/openhero/src/main.rs` with the unified save API, including keeping one authoritative credit balance in `character.txt`.
3. Add automatic non-destructive migration on startup: if existing `.toon`, `.credits`, taxi discovery, or root `character.look` / `quests.txt` files exist and `saves/` does not, copy them into `saves/<char_id>/` and populate `legacy/roster.txt` without deleting the originals.

Acceptance criteria:
- Unit tests verify atomic write, `schema_version = 1` parsing, and non-destructive migration from legacy `.toon` and root files.
- All credits, quests, level, XP, and travel state read and write through one authoritative per-character folder.

---

### WP-5.2 Attributed world-event log and Shared World State

```yaml
id: WP-5.2
title: Attributed world-event log and Shared World State
workstream: 5
status: pending
depends_on:
  - WP-5.1
files:
  - crates/swtor_story/src/save.rs
  - crates/swtor_combat_data/src/conditions.rs
symbols:
  - WorldStateView
  - query_personal
  - query_galaxy
data_files:
  - legacy/world_events.txt
  - legacy/galaxy_canon.txt
verification:
  - cargo test -p swtor_world save
  - cargo test -p swtor_world conditions
```

1. Record major story outcomes into `legacy/world_events.txt` as `event_id | actor_char_id | story_arc | step | outcome | timestamp` even when Shared World State is off, so enabling it later requires no save conversion.
2. Add `query_personal` and `query_galaxy` to `crates/swtor_combat_data/src/conditions.rs` via a `WorldStateView` context.
   - Class stories, quest completions, rewards, and personal dialogue lines always use `query_personal`.
   - Opted-in characters (`shared_galaxy_opt_in = true`) evaluate shared multi-class arcs via `legacy/galaxy_canon.txt` or `legacy/world_events.txt`, defaulting any ambiguous line safely to `query_personal`.

Acceptance criteria:
- Unit tests verify `query_personal` isolation, `query_galaxy` opt-in resolution, and `galaxy_canon.txt` conflict switching.

---

### WP-5.3 Read-only Alt Characters as Companions

```yaml
id: WP-5.3
title: Read-only Alt Characters as Companions
workstream: 5
status: pending
depends_on:
  - WP-5.1
  - WP-2.1
files:
  - crates/openhero/src/config.rs
  - crates/swtor_story/src/save.rs
  - crates/openhero/src/spawner.rs
symbols:
  - SaveProfile
data_files:
  - legacy/roster.txt
verification:
  - cargo test -p swtor_world save
```

1. Gate the feature behind `OPENHERO_ALT_COMPANIONS=1` (off by default, sequenced after Companion AI from Slice 14).
2. Load a summoned alt read-only from `saves/<alt_char_id>/{character.txt, character.look, gear.txt, outfits.txt}`, scale combat stats to the host character's level, and route all XP, credits, loot, and quest updates strictly to `saves/<host_char_id>/`.

Acceptance criteria:
- Summoning an alt renders its saved look and discipline kit at the host's level while keeping the alt's own save files completely unmodified.

---

## Key risks and constraints

- **Save migration data loss:** Existing `.toon`, `.credits`, and taxi discovery files hold real player progress. Always copy rather than move during migration, write via temp-file plus atomic rename, and keep `schema_version = 1` on every file.
- **GOM bucket memory spikes during ItemCatalog and SchematicCatalog builds:** Scanning all 131,000+ `itm.*` records with full AST decoding will spike RAM. Use `FieldCursor<'a>` and a bounded bucket cache, and persist the compact compiled index in `crates/store`.
- **Single source of truth for credits:** Today credits live on `Taxis` in `crates/openhero/src/taxi.rs` with a `PENDING_CREDITS` queue. Moving credits into `character.txt` in `WP-5.1` ensures vendors, taxis, repairs, trainers, crafting, and mail all read and mutate one authoritative balance.
- **Scaleform movie contracts for new UI flows:** Before wiring Quick Travel (`getsMapNoteData`), Galaxy Map, Crew Skills, or Mailbox into `flash_hud`, trace the corresponding SWTOR Flash movies in `../OpenHero_Reference/hud_dump/` so invoke names and argument layouts match the game's movies.
- **Archive tooling memory limits:** Run all live-archive `tor` commands under `systemd-run --user --scope -p MemoryMax=4G` rather than `ulimit -v`, because address-space limits break memory-mapped `.tor` archives.
- **Build rules:** Build the viewer inside the `kjk-dev` container using `scripts/viewer-quick.sh` with `CARGO_TARGET_DIR=target-box`, and do not change Bevy features, `RUSTFLAGS`, or the linker.
