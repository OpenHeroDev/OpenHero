# Galaxy Map

This document describes how SWTOR's galaxy map works, from the game data and the HUD's ActionScript interface, and how OpenHero fills it. The player opens the map from the holo console aboard their ship or from the menu bar. It shows the galaxy's regions and planets, and it takes the player to a planet for a price.

Everything here was read from the live `.tor` archives and the HUD movies. The last two sections list every inference and every gap.

---

## 1. The data

### The table

The record `gmGlobalDataPrototype` holds the whole map. It has two maps of objects: 6 regions and 80 places. A place is a planet, a fleet, a station or a ship.

| Region field | Id | Meaning |
| --- | --- | --- |
| Table | `0x4000004ea741891b` | Region id to region. Region ids can be negative. |
| Name | `0x4000000af35ba845` | The name's string id in `str.gui.galaxymap`. |
| X, Y | `0x4000004ea743d309`, `0x4000004ea743d30a` | Where the map moves to when the region is clicked. A value of 0 is left out. |
| Zoom | `0x4000004ea743d30b` | The map's scale in percent at that place. |
| Clip | `0x4000004ea743d30f` | The movie clip that draws the region, such as `mc_regionHuttSpace`. |

| Place field | Id | Meaning |
| --- | --- | --- |
| Table | `0x4000004eb22d6749` | Area id to place. |
| Region | `0x4000000aa998e7dc` | The id of its region. |
| Area | `0x4000004313c09180` | The area the place stands for. |
| Cost | `0x4000004c165d5dc1` | The price of travel in credits. |
| Label position | `0x4000004ea741891f` | Which of 8 positions the label sits in. |
| X, Y | `0x4000004ea869dc78`, `0x4000004ea869dc79` | Its position on the map. |
| Picture | `0x4000004ea869dc7b` | The name of a texture in `/resources/gfx/galaxymap/`. |
| Movie | `0x4000004ea869dc7c` | The movie that draws the close view. |
| Landing zones | `0x4000004eb22d6748` | Area id to landing zone. |
| Travel scripts | `0x4000004eb4dbe579` | Class record to Hydra script. |

| Landing zone field | Id | Meaning |
| --- | --- | --- |
| Area | `0x400000431183c0e0` | The area the player lands in. |
| X, Y | `0x4000004ea869dc81`, `0x4000004ea869dc82` | Its position on the close view. |
| Label position | `0x4000004ea741891f` | As for a place. |
| Faction | `0x4000000aa998e7e3` | 1 neutral, 2 Republic, 3 Empire, 4 Zakuul, 5 contested. |
| Levels | `0x40000011434ece27`, `0x40000011434ece28` | The lowest and highest level. |
| Icon | `0x4000004eaba02848` | 1 or absent for a place, 2 for a space battle, 3 for a fleet. |
| Codex entry | `0x400000435deebde1` | The `cdx.*` record whose body text describes it. |
| Visible if | `0x4000004ea869dc84` | The `cnd.*` record that decides whether it is shown. |
| Travel if | `0x4000004eb4dbe578` | The `cnd.*` record that decides whether Travel Now works. |

### Names

`mapAreasDataProto` gives most areas a name in `str.sys.worldmap`. Onderon, Mek-Sha, Ruhnuk, Ryloth and Enigma name a string that no known table holds. OpenHero takes their names from the title of the area's top map page instead. If an area has no such title, OpenHero uses the area file's own name without the notes in brackets.

### Unlock conditions

The conditions test mission variables, the character's faction and level, dates, and other conditions.

A condition names a mission by the mission's text id, not by its record. The map `0x40000034b21e56a2` in `qstSharedInformationPrototype` links each text id to the record. The low 16 bits of a variable's id are its number within the mission. Numbers 1, 2 and 5 are not stored variables. They ask whether the character is on the mission, has finished it, or has done neither.

The core planets are open for travel once the character has a ship. Each class has one mission on Coruscant or Dromund Kaas with a variable named `glb_has_ship`, and a conversation in that mission sets it.

### Travel scripts

The table names 183 travel scripts. Each has the event `On Custom:On Travel`, which advances missions that wait for the trip, darkens the screen and starts the ship's departure scene. 158 of them also have `On Custom:Autocomplete`, which tests that the player is on the planet and advances the same missions.

---

## 2. The window

The map is a state of the whole HUD, not a panel. It closes the other windows when it opens.

### What the host sends

| Call | Values | Purpose |
| --- | --- | --- |
| `setGalaxyMapModeEnabled` | boolean | Opens or closes the map. |
| `openGalaxyMapToLocation` | area id | Goes straight to a planet's close view. It works directly after the map opens. |
| `onHandleGUICancel` | none | The Escape key. It returns a value, so the host must call the HUD's own function rather than send a plain event. |

Escape in a close view returns to the galaxy. Escape in the galaxy view asks the host to close the map. A second Escape within 250 ms closes everything.

### What the window asks for

The window asks each time it opens. Area and region ids are sent as text, because a Flash number cannot hold every digit.

| Call | Answer |
| --- | --- |
| `getsForGUIGalaxyMapRegionData` | 6 values per region: id, name, clip, X, Y, zoom percent. |
| `getsForGUIGalaxyMapPOIData` | 11 values per place, then 12 per landing zone (below). |
| `getsForGUIGalaxyMapQuestData` | 5 values per mission marker: area id, mission id, title, kind bits, complete. |
| `getsForGUIGroupCurrentLocationAreaIDs` | 2 values per group member: area id, name. |
| `getsForGUIGalaxyMapTravelDistance` | Takes an area id and answers the whole line of text, such as "Distance: 1,652 Parsecs". |
| `getsForGUISpaceCombatData` | Space combat missions. |
| `getsGalaxyMapEventData` | World events. |
| `requestSetGUIShipTravelAbility` | The ability that takes the player to their ship. |

A place's 11 values are its area id, X, Y, picture, movie, name, label position, cost, region id, region name and number of landing zones.

A landing zone's 12 values are its area id, whether travel is allowed, name, X, Y, icon, label position, faction name, faction number, description, lowest level and highest level.

The kind bits are 16 for a class mission, 32 for a repeatable mission and 64 for an exploration mission.

### What the window sends

| Command | Values | Meaning |
| --- | --- | --- |
| `cmdGalaxyMapWindowClose` | none | Exit was pressed, or Escape in the galaxy view. |
| `cmdRequestGalaxyMapTravel` | area id | Travel Now was pressed. A closed landing zone sends nothing. |
| `cmdRequestTravelToPlayerShip` | none | The ship button was pressed. |
| `cmdToggleGalaxyMapWindow` | none | Opens or closes the map. |
| `cmdOpenGalaxyMapToLocation` | area id | Opens the map at a planet. |

---

## 3. What OpenHero does

- **Opening:** the ship's console and the menu bar both open the window.
- **What is shown:** a landing zone is left out if its visibility condition does not hold or the install lacks its area. A place with no landing zones left is not shown.
- **Travel aboard the ship:** the ship docks at the planet and the player stays aboard. The airlock then leads to that planet. The planet's `On Travel` event runs.
- **Travel from anywhere else:** the player lands at the planet's arrival point for their class. The planet's `Autocomplete` event runs on arrival.
- **The ship button:** the player boards their class's ship, which docks at the area they left.
- **Price:** the listed price is charged once. Travel is refused if the player is dead, in combat or short of credits, or if the landing zone is closed. Travel to the current place does nothing.

---

## 4. Inferences

1. One unit of the map is 30 parsecs. One screenshot of the live game shows 1,652 parsecs from the Republic Fleet to Tython, and this scale gives exactly that.
2. The faction words "Republic", "Empire", "Eternal Empire", "Contested" and "Neutral" are matched to the five faction numbers.
3. The names of the five newest planets come from their map titles.
4. `requestSetGUIShipTravelAbility` is answered with the single value 0. The button works, and its tooltip has no name.
5. The `Autocomplete` event runs when the player lands without using the ship.
6. The ship button does not require the perk that the live game sells.
7. A mission counts as "neither held nor done" for variable 5.

## 5. Gaps

- Space combat missions, world events and group members' positions are not shown on the map.
- The planet outside the ship's windows is not checked. The ship's scripts draw it with placeables that change state.
- Whether a character is eligible for a mission (variable 4) is not worked out. It reads as no.
- Variables that are linked to another mission's variable are not followed.
- The name index leaves out `cnd.*` records, so the Hydra test `Passes Conditional` cannot find a condition by name. No travel script uses that test.
- NPC visibility checks use the same conditions, but they are not given the character's stored mission variables or faction.
