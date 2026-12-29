# Reconstructing Area Transitions, Portals, Travel, & Class Arrivals

> **Status on 29 December 2026: mostly built.** Section 5 describes the exits as built.
>
> - **Built:** area doors and shuttles (`crates/viewer_area/src/area_exits.rs`), changing area without a restart (`crates/viewer_area/src/area_switch.rs`), taxis (`crates/swtor_story/src/taxi.rs`, `crates/openhero/src/taxi.rs`), Quick Travel (`crates/swtor_story/src/travel.rs`, `crates/openhero/src/travel.rs`), the galaxy map (`crates/openhero/src/flash/galaxy_map_ui.rs`) and arrival points for each class.
> - **Not started:** the Emergency Fleet Pass.
> - **Different from the plan:** there is no transition table and no `transitions.txt`, because the game's own scripts name where a door leads. `data/travel/arrivals.txt` exists for corrections, but it has no rows yet.

Design plan for reconstructing SWTOR's server-side area-to-area transitions, taxi/shuttle travel, ship galaxy-map links, and class-specific arrival points from local `world.*`, `tax.*`, `mpn.*`, and `area.dat` data (Slice 10: *"Two areas and the way between them"*).

---

## 1. Local Client Data vs. Server-Side Data

### Available Locally in Client `.tor` / GOM Archives
- **Area & world metadata (`crates/swtor_world/src/arealist.rs`, `areas.rs`):** `world.*` area IDs (`mapDataContainerAreaID`), `area.dat` arrival paths (`arrival_*`), room/portal geometry, and `MapNoteRecord` (`mpn.*`, `known.rs:2134`).
- **Taxi networks (`tax.*`, `crates/fmt_swtor/src/gom/known.rs:2181-2190`):** `TaxiRecord` and `TaxiRoute` definitions (nodes, connections, spline/waypoint paths).
- **Interactive anchors (`plc.*`, `spn.*`):** Ship airlock doors (`plc.location.ship.*.ship_door_interior`), planetary shuttles, flashpoint entrance phase walls, and taxi droids.

### Server-Side Only (Absent from Client Files)
- Where the ship's own door leads. The server sends the player back to the planet they boarded from; the client data holds no destination for it.
- Class-specific starting `arrival_*` selection (`Area::arrival()` currently picks the first `arrival_*` path regardless of class, `docs/HARDCODED-GAMEPLAY-AUDIT.md:86`)
- Taxi unlock state per character, Quick Travel bind points, and Emergency Fleet Pass cooldowns

---

## 2. Reconstruction Model & Code Attachment Points

### A. Area Transition Graph (`crates/swtor_story/src/travel.rs` + `data/travel/transitions.txt`)
- Define a compact transition table mapping `(source_area_id, anchor_or_trigger_id)` → `(dest_area_id, dest_arrival, condition)`:
  - **Auto-inferred links:** Match ship airlock doors (`ship_door_interior`) to the ship's currently docked planet (`galaxy_location`), and match flashpoint/phase-wall placeables by area FQN stem (e.g. `esseles`, `black_talon`).
  - **Explicit overrides:** `data/travel/transitions.txt` handles planetary orbital stations, elevators between distinct `area.dat` zones, and shuttle transfers.
- **In-session area unloading & reloading (`crates/openhero/src/main.rs`):**
  - Currently OpenHero requires restarting the binary to change areas (`README.md:506`). Add a clean `AreaTransition` state that tears down area entities, evicts `Upgraded*` material caches (`RW-01`), preserves player `Unit` / `quests::Log` / `wardrobe` / `ActiveParty`, shows the SWTOR loading screen (`c1dafeb`), and runs the existing worker-threaded load pipeline (`SpawnerWalk`, `LookPrefetch`, `ArmBuild`).

### B. Class-Specific Arrival Points (`crates/swtor_world/src/areas.rs`)
- Replace `Area::arrival()`'s first-path fallback with a matcher checking `arrival_*` path names against the player's base class/faction (e.g. `jedi_knight`, `republic`, `empire`, `sith_warrior`), falling back to `data/travel/arrivals.txt` and `Collision::spawn_feet` (`8a78272`).

### C. Taxi, Quick Travel, & Ship Galaxy Map (`crates/fmt_swtor/src/gom/known.rs:2190`)
- **Taxi pads (`tax.*`):** Interacting with a taxi droid opens the unlocked destination list from `TaxiRecord`; picking a route spawns a speeder mount and glides the player along the `TaxiRoute` spline (or instant-fades if no spline is present).
- **Quick Travel & Ship Galaxy Map:** Persist discovered bind points (`mpn.*` bind terminals) in `OPENHERO_SETTINGS/travel.txt`; the player ship's console and the menu bar open the game's own galaxy map, which `GALAXY-MAP-SPEC.md` describes. Travel from aboard the ship docks it at the planet. Travel from anywhere else lands the player there.

---

## 3. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`RW-01` (`Upgraded*` Cache Eviction & GPU DDS — CRITICAL for Multi-Area Sessions):** Currently `Upgraded*` material caches in `crates/viewer` never evict handles on area unload, and uncompressed RGBA8 textures hold permanent CPU copies. Clearing `Upgraded*` + dropping CPU buffers on area teardown is essential so transitioning between 3–4 areas does not leak GBs of RAM/VRAM.
- **`RW-08` (`main.rs` Split & Streaming):** Decomposing `show_area` (currently 1,043 lines inside `main.rs`) into a clean `AreaSession` lifecycle makes area-to-area unloading/reloading safe and maintainable.
- **`OPT-21` (`arealist::resolve_ids`):** Parallelizing `area.dat` validation speeds up dynamic discovery from `mapAreasDataProto`.
- **`RW-05` & `RW-06` (`PrototypeCatalog` & `AppearanceCache`):** Keeping `SharedInstall`, `SharedCatalog`, `AppearanceCache`, and `prepare_clips` alive across area transitions makes the second area load dramatically faster than the first.

---

## 4. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR):** Implement `TransitionGraph`, `data/travel/{transitions,arrivals}.txt`, class-aware `Area::arrival()`, and `travel.txt` bind-point persistence.
2. **Phase B (after `RW-01` cache eviction + `RW-08` `show_area` cleanup):** Enable in-session `AreaTransition` teardown/reload behind the loading screen without restarting OpenHero.
3. **Phase C (travel UX):** Wire `tax.*` speeder rides, Quick Travel bind points, and the player ship's Galaxy Map console.

---

## 5. Area Exits as Built

This section describes how OpenHero finds and uses the doors between areas now. It replaces the transition table planned in section 2A: the client data already says where most doors lead.

### What the client data holds

- **Hydra scripts with travel actions.** A placeable's record names a hydra script (`plcHydraScript`). The script's events hold actions, and two of those actions move the player to another area. "Travel To" takes an area id. "Travel to via Path" takes an area id and the name of a path in that area, separated by a semicolon (`4611686198204660000;arrival_shuttle_coruscant`). The player arrives at the first point of that path. A few actions name the area by its internal name (`republic_fleet`) instead of its id.
- **Shuttle stops.** A shuttle's script has one event per stop, named "On Custom:Floor_1", "On Custom:Floor_2" and so on. One stop is the shuttle's own area. For example, the Republic fleet's shuttle to Coruscant has one stop on the fleet and one on Coruscant, and the same placeable stands in both areas.
- **Conditions.** Each event holds groups of actions, and each group has conditions on quest variables. The game runs the first group whose conditions hold. The Coruscant shuttle's planet stop has twelve mission groups before its plain one.
- **Ship abilities.** A spaceport's hangar door to the player's ship uses the interact ability `abl.placeables.ship.shipenter`. The door inside the ship uses `abl.placeables.ship.exitingship`. Each class has its own hangar, and the door's record names the class (`plc.location.ship.jedi_knight.ship_door_exterior`, or `plc.location.coruscant.class.smuggler.….ship_hangar_visible` for a class mission's door).
- **Map links are not exits.** An `mpn.*` map note with a map link (`mpnMapLink`) holds an area id (`mapLinkAreaId`), a map page id (`mapLinkMapNameSId`) and sometimes a sub-map page id (`mapLinkSubmapNameSId`). It is an arrow on the map window that opens another map page, such as a building's interior. Copies of a planet keep the original planet's area id in these links, so the id is not a travel destination.

### Census

A census of every `hyd.*` record in the install found these actions:

- 191 "Travel To" actions.
- 365 "Travel to via Path" actions.
- 4,734 "Teleport To" actions. These move the player within the same area, as a lift does, and are not area exits.

A census of every placeable in the 245 areas the GOM lists found:

- 281 placeables with the ship boarding ability. 141 of them have no script and 140 have one. 92 of the scripted ones run the Sith Warrior's boarding script, whatever class the door belongs to; these are the spaceports' hidden hangar doors.
- One ship exit door per class ship, 8 in all.
- Shuttle doors between the fleets and Coruscant, Dromund Kaas, Korriban, Tython and Ord Mantell, and the planets' wonkavator shuttles to the fleets.

### How OpenHero decides what a placeable does

When an area loads, each placeable is checked in this order:

1. A placeable with the ship boarding ability boards the player's class ship. A door whose record names another class leads nowhere for this player and stays an ordinary placeable. A boarding placeable inside the player's own ship (the ship model in its garage view) also leads nowhere.
2. A placeable with the ship exit ability leaves the ship.
3. A placeable whose script has a travel action, in its "On Use" event or a "On Custom:Floor" event, to an area other than its own that the install holds, is an area exit. Other events run from conversations and missions, not from the door, and are left out.

The ship abilities decide before the script, because the hidden hangar doors' shared script names the Sith Warrior's ship for every class.

A placeable with an elevator package of two or more floors is an elevator instead of an exit, when its floor events move the player. Using it opens the HUD's elevator window, and each of its stops is a floor. `docs/ELEVATOR-PANELS-SPEC.md` describes elevators.

### What using an exit does

The player uses an exit with the interact key or a right-click, the same way as any other placeable. Using it takes no time.

- **A scripted exit.** "On Use" is tried first, then the shuttle stops in order. Each event runs its first group whose conditions hold. The first travel action in that group that leads to another area in the install is the trip. A stop in the player's current area, and a stop the install lacks, are passed over. The Esseles lobby is not in the install, so a flashpoint door that leads there goes to the Esseles itself, and any other shuttle passes over that stop. When more than one stop is left, the player picks one from a menu. The script's other actions, such as fades, sounds and conversations, run before the trip.
- **Boarding the ship.** The player goes to their class's ship and arrives at its arrival path. OpenHero remembers the area and the spot the player boarded from.
- **Leaving the ship.** The player returns to the spot they boarded from. If the ship is docked at a planet through the galaxy map, they go to that planet instead. A character with neither goes to their faction's fleet.

The destination area then loads behind the loading screen, the same way as changing area from the testing menu.

### Inferences and gaps

- Conditions such as "Is Phase Owner", "Is Class" and "Is On Planet" are tested. When a test has no known answer, the first such group is used only if no other group holds.
- Where the ship's door leads is server data. Returning to the boarding spot, and the fleet as a fallback, are OpenHero's own choices.
- Trigger volumes whose "On Enter" travels to another area are mission scenes rather than doors. The Hydra runner (`crates/viewer_area/src/hydra_runner.rs`) handles their travel actions, not the code described here.
- The menu of shuttle stops is OpenHero's own, not the game's.

