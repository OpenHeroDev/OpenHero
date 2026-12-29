# Unified Save-Game, Character Roster, & Legacy State Design

> **Status on 29 December 2026: the save layout is built.** The code is `crates/swtor_story/src/save.rs`, and character select is `crates/openhero/src/charselect.rs`.
>
> - **Built:** a folder for each character, the roster, the move from the old layout, safe writes, and manual save slots.
> - **Only a library:** the world-event log, the galaxy canon with its personal and galaxy views, and loading another character as a companion. No game code uses them.
> - **Different from the plan:** the wardrobe collection is `wardrobe.txt` in the settings folder itself, and outfits are in the character's `gear.txt`.

Design plan consolidating OpenHero's scattered settings/save files (`character.look`, `quests.txt`, `gameplay.txt`, plus the new wardrobe, travel, companion, crafting, and mail files) into a clean, versioned, human-editable save layout that natively supports **§10 Shared World State** and **§12 Alt Characters as Companions** (`docs/DESIGN.md §10, §12`) without future save migrations.

---

## 1. Directory Layout (`OPENHERO_SETTINGS` / `input::settings_dir()`)

Keep saves plain-text, versioned (`schema_version = 1`), and atomically written (`write tmp` → `rename`) under `input::settings_dir()` (`crates/input/src/lib.rs:135`):

```text
OpenHero/settings/
├── gameplay.txt                 # Global options, keybinds, opt-in feature toggles
├── profiles/                    # Virtual mod profiles (MODDING-SUPPORT-DESIGN.md)
│   └── <profile>.txt
├── legacy/                      # Account-wide / cross-character state
│   ├── roster.txt               # Index of characters (id, name, class, level, area, shared_galaxy)
│   ├── wardrobe.txt             # Account-wide unlocked appearances & dyes
│   ├── world_events.txt         # Attributed world outcomes (recorded with actor char_id from day one)
│   └── galaxy_canon.txt         # Per-arc conflict choices when two alts chose differently
└── saves/
    └── <char_id>/               # One folder per character
        ├── character.txt        # Class, discipline, level, xp, credits, alignment, area/pos/yaw, opt-in flags
        ├── character.look       # Appearance, species, dialogue_alien, Tier 3 BodyMorphs
        ├── quests.txt           # Personal mission log (existing format from main.rs:8722)
        ├── gear.txt             # Equipped itm.* slots + inventory
        ├── saber.txt            # The lightsaber they built, if any (SABERS.md)
        ├── outfits.txt          # Named wardrobe presets
        ├── companions.txt       # Unlocked companions, active role, Influence 1..=50, summoned alt_id
        ├── travel.txt           # Unlocked Quick Travel / taxi nodes, ship docked planet
        ├── codex.txt            # Found cdx.* codex entries; `new` until read
        ├── crafting.txt         # Learned schem.* schematics & skill levels
        └── mail.txt             # Story mail inbox & claimed flags
```

- **Seamless migration:** If legacy root `character.look` or `quests.txt` exist in `OPENHERO_SETTINGS/` and `saves/` does not, copy them automatically into `saves/default/` on startup without deleting the originals.
- **Caches stay separate:** Binary caches (`ItemCatalog`, `VkPipelineCache`, VFS index) stay in `OPENHERO_CACHE` (`crates/store`), keeping `saves/` tiny, readable, and easy to back up.

---

## 2. §10 Shared World State (Attributed From Day One)

Follows the core rule in `docs/DESIGN.md §10`: **nothing is credited to a character that didn't do it.**

### A. Attributed Event Log (`legacy/world_events.txt`)
- Every significant story/world outcome is recorded as:
  `event_id | actor_char_id | story_arc | step | outcome | timestamp`
- Recorded this way **even when Shared World State is off** (default), so enabling it later requires zero save conversion.

### B. Two-View Query API (`crates/swtor_story/src/save.rs` + `conditions.rs`)
- **`query_personal(char_id, condition)`:** Reads *only* `saves/<char_id>/quests.txt` and `world_events` where `actor_char_id == char_id`. Always used for:
  - Class stories (never shared)
  - Quest log completion, titles, achievements, rewards, companion affection
  - Dialogue lines asserting `"you personally did X"`
- **`query_galaxy(char_id, condition)`:**
  - If `!char.shared_galaxy_opt_in` (per-character opt-in toggle, default `false`), delegates directly to `query_personal`.
  - If opted in and the arc is a shared multi-class arc (planetary story, expansion), checks `legacy/galaxy_canon.txt` for a user-chosen canonical character on that arc, else returns the earliest/latest matching outcome across `legacy/world_events.txt`.
  - **Safe ambiguity rule:** Any `cnv.*` line whose scope (personal vs. galaxy) is unknown defaults to `query_personal` and is logged for review rather than guessed.
- **Conflict resolution:** Changing `legacy/galaxy_canon.txt` switches which alt's choice the shared galaxy reflects without ever modifying any character's personal records.

---

## 3. §12 Alt Characters as Companions

Strictly optional and off by default (`OPENHERO_ALT_COMPANIONS=1` / Options):

- **Loading a summoned alt:** Reads `saves/<alt_char_id>/{character.txt, character.look, gear.txt, outfits.txt}` **read-only** and spawns the alt using the exact same `dress_unit` + `ActiveWardrobeOutfit` + `Armory::player_kit` pipeline as the player.
- **Level & stat scaling:** Syncs the summoned alt's effective combat level to the host character's level (or area level cap) via `PROGRESSION-CURVES-DESIGN.md` curves while preserving their real discipline ability kit and visual appearance.
- **AI & Party Switching:**
  - Driven by `CompanionBehavior` (`docs/COMPANION-COMBAT-ROLES-DESIGN.md`), inferring Tank / Healer / DPS priorities from their discipline.
  - Plugs directly into `PartyControl` (`docs/KOTOR-TACTICAL-MODE-DESIGN.md`) so the player can switch control between the host and summoned alt(s) mid-encounter.
- **Strict ownership boundary:** Switching hands over *control*, never *ownership* — all XP, credits, loot, quest ticks, and conversation outcomes write strictly to `saves/<host_char_id>/`.

---

## 4. Attachment Points in Existing Code

- **New save module (`crates/save` or `crates/swtor_story/src/save.rs`):** Replaces direct `std::fs::read_to_string(d.join("quests.txt"))` / `character.look` calls in `crates/openhero/src/main.rs:8722-8755` and `crates/openhero/src/creator.rs:11`.
- **Character Select flow:** Optional lightweight roster screen reading `legacy/roster.txt` before the area picker (bypassed automatically by `--demo`, `--demo-ship`, `--arena`, or `OPENHERO_AREA`).
- **Condition evaluation (`crates/swtor_combat_data/src/conditions.rs`):** Extend condition context with `WorldStateView { host_char_id, shared_galaxy_opt_in, personal_log, galaxy_events }`.

---

### Saving during conversations and cutscenes

- No writer of `saves/<char_id>/` writes during a conversation or cutscene. `Game::saves_held` decides it, and every writer asks it.
- The quest log, the place, the loadouts, the gear, the credits, the taxi terminals, the currencies and the codex are marked as unsaved. They are written once the scene is over.
- Bind points are not looked for, and mail cannot be taken or deleted, until the scene is over.
- A new writer has to ask `Game::saves_held` too. A part of the HUD that has no access to the game asks `flash::saves_held`.
- [`CUTSCENE-SPEC.md`](CUTSCENE-SPEC.md) describes what leaving a scene undoes.

## 5. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`RW-08` (`main.rs` Split):** Moving all save/load I/O out of `crates/openhero/src/main.rs` cleanly reduces `main.rs` coupling and prepares for in-session area transitions (`AREA-TRANSITIONS-TRAVEL-DESIGN.md`).
- **`RW-06` (`AppearanceCache`) & `OPT-31` (`OutfitMeshCache`):** Roster previewing and summoning alt companions reuse cached XMLs and shared armor meshes on worker threads (`PR #5`) without main-thread hitches.
- **`RW-07` (`CompiledSkeleton` & ECS Joint Reduction):** Summoning 1–3 alt characters as companions adds 140–180+ ECS joint entities per character today; `RW-07` cuts that overhead by `>= 40%`.
- **`OPT-12` (`Missions::by_id`) & `OPT-35` (`crates/store`):** Fast mission indexing for `query_galaxy` / `query_personal`, and keeping binary caches in `crates/store` separate from `saves/`.

---

## 6. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR):** Implement `saves/<char_id>/` + `legacy/` loader/writer, automatic migration from root `character.look`/`quests.txt`, and attributed `world_events.txt` logging.
2. **Phase B (§10 Shared World State):** Wire `query_personal` vs. `query_galaxy` into `swtor_world::conditions`, add per-character opt-in, and add `galaxy_canon.txt` conflict selection.
3. **Phase C (§12 Alt Companions — after `COMPANION-COMBAT-ROLES-DESIGN.md` & `RW-07`):** Allow summoning any saved character from `legacy/roster.txt` as a read-only scaled companion with optional `PartyControl` switching.
