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
| Free with | `0x400000435deebde2` | The perks that make the trip free. |

| Landing zone field | Id | Meaning |
| --- | --- | --- |
| Area | `0x400000431183c0e0` | The area the player lands in. |
| X, Y | `0x4000004ea869dc81`, `0x4000004ea869dc82` | Its position on the close view. |
| Label position | `0x4000004ea741891f` | As for a place. |
| Faction | `0x4000000aa998e7e3` | 1 neutral, 2 Republic, 3 Empire, 4 Zakuul, 5 contested. The names of 2 to 5 are 6090 to 6093 in `str.gui.misc`, and neutral has none. |
| Levels | `0x40000011434ece27`, `0x40000011434ece28` | The lowest and highest level. |
| Icon | `0x4000004eaba02848` | 1 or absent for a place, 2 for a space battle, 3 for a fleet. |
| Codex entry | `0x400000435deebde1` | The `cdx.*` record whose body text describes it. |
| Visible if | `0x4000004ea869dc84` | The `cnd.*` record that decides whether it is shown. |
| Travel if | `0x4000004eb4dbe578` | The `cnd.*` record that decides whether Travel Now works. |

### Names

`mapAreasDataProto` gives most areas a name in `str.sys.worldmap`. The newest places, such as Onderon, Mek-Sha, Ruhnuk, Ryloth and Enigma, have theirs in `str.gui.map`, where the whole id is the key. If neither table has the name, OpenHero uses the title of the area's top map page. If an area has no such title, OpenHero uses the area file's own name without the notes in brackets.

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
| `getsForGUIGalaxyMapTravelDistance` | Takes an area id and answers the whole line of text, such as "Distance: 1,652 Parsecs" (line 305). Between two landing zones of one place the line is in kilometres (line 326), at 10 for each unit of the close view. |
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

### What the live game does around the window

Opening the map does these things in this order:

1. The game stops drawing the 3D world.
2. The music changes to a cue for the character's class.
3. The sound of the opening map plays, and then the map's background sound starts.
4. The HUD enters the map state.

When the map closes, the world is drawn again, the music goes silent, the closing sound plays, the background sound stops, and the HUD leaves the map state, in this order.

| Sound | Event |
| --- | --- |
| The map opens | `Play_gui_galaxymap_mapopen` |
| The map closes | `Play_gui_galaxymap_mapclose` |
| Background sound | `Play_gui_galaxy_map_general_ambience`, `Stop_gui_galaxy_map_general_ambience` |
| A region is chosen | `Play_gui_galaxy_map_select_region` |
| A place is chosen | `Play_gui_galaxy_map_select_world` |
| The close view ends | `Play_gui_galaxy_map_exit_worldmap` |
| Travel from outside the ship | `Play_gui_galaxymap_travel_activate` |
| Travel aboard the ship | `play_gui_interface_buttonclick` |
| Music | `playmusic_eventtheme_class_<class>_tension_galaxymap`, and `playmusic_general_silence` at the end |

The music has six versions: `jedi` for the Jedi Knight and the Jedi Consular, `sith` for the Sith Warrior and the Sith Inquisitor, `trooper`, `smuggler`, `agent` and `bountyhunter`.

These rules also apply in the live game:

- The character cannot walk or turn while the map is open.
- The client does not close the map when combat starts, when the character dies or when a conversation starts.
- The first pair in the answer about group members is the player.
- Only tracked missions get a marker. A mission whose next task is in the current area gets none.
- The distance starts at the place that holds the current area. If the map does not have the area, the last visited area counts. If that area is the ship, the area where the ship is docked counts.
- Distances are cut to whole numbers and not rounded.
- A landing zone whose travel condition is missing is open.
- The close view reads 12 values for each landing zone but checks the list with 11. With 12 or more landing zones at one place it would leave out the last one. No place has that many.

---

## 3. What OpenHero does

- **Opening:** the ship's console and the menu bar both open the window.
- **What is shown:** a landing zone is left out if its visibility condition does not hold or the install lacks its area. A place with no landing zones left is not shown.
- **Travel aboard the ship:** the ship docks at the planet and the player stays aboard. The airlock then leads to that planet. The planet's `On Travel` event runs.
- **Travel from anywhere else:** the player lands at the planet's arrival point for their class. The planet's `Autocomplete` event runs on arrival.
- **The ship button:** the player boards their class's ship, which docks at the area they left.
- **Price:** the listed price is charged once. A trip is free between landing zones of one place, from a place that is not on the map, and with one of the place's perks. OpenHero has no perks yet.
- **Refusals:** the map opens only for a character who has a ship, is not in combat and is alive. If several of these fail, the last one in that order is the reason shown. A trip makes the same checks. It is also refused if the landing zone is closed or the credits do not cover the price, and a trip to the current place gives line 34.

---

## 4. Inferences

1. One unit of the map is 30 parsecs. One screenshot of the live game shows 1,652 parsecs from the Republic Fleet to Tython, and this scale gives exactly that.
2. The music cues of the map are named after the class, and a missing cue plays nothing.
3. A character has a ship once their class's ship variable is set or its mission is finished, or while they stand aboard it.
4. `requestSetGUIShipTravelAbility` is answered with the single value 0. The button works, and its tooltip has no name.
5. The `Autocomplete` event runs when the player lands without using the ship.
6. The ship button does not require the perk that the live game sells.
7. A mission counts as "neither held nor done" for variable 5.

## 5. Gaps

- Space combat missions, world events and group members' positions are not shown on the map.
- The planet outside the ship's windows is not checked. The ship's scripts draw it with placeables that change state.
- Whether a character is eligible for a mission (variable 4) is not worked out. It reads as no.
- Variables that are linked to another mission's variable are not followed.

---

## 6. The window rebuilt in Bevy

This section describes how SWTOR's window looks and behaves, and how the Rust version in `crates/openhero/src/flash/galaxy_map/` is put together. The art comes from the player's own installation. The program runs none of the window's class code. That behaviour is written again in Rust. How the game's movies work in general is explained in [`SCALEFORM-MOVIE-GUIDE.md`](SCALEFORM-MOVIE-GUIDE.md).

SWTOR's own movie of the map no longer runs in OpenHero. The HUD still enters its map state, which hides the other windows, and its own map window stays closed.

### Parts

| File | Work |
| --- | --- |
| `types.rs` | The plain data the parts hand to each other. |
| `movie.rs` | Reads the movies into shapes, pictures, sprites and frame scripts. |
| `stage.rs` | The clips on the screen, their timelines, their properties and the mouse test. Makes a draw list. |
| `render.rs`, `map.wgsl` | Draws a draw list into a texture, and shows the texture as one interface node. |
| `text.rs` | Lays out and draws the window's words. |
| `widgets.rs` | Buttons, tooltips and scroll bars. |
| `galaxy.rs` | The galaxy view. |
| `planet.rs` | The close view. |
| `mod.rs` | The plugin and the systems. |

### Time

The whole HUD runs at 30 frames a second. Clips from movies made for 24 frames a second also advance at 30. All the movement below happens once for each of these frames.

### Screen layout

`s = min(width / 1920, height / 1080)`. The window has the scale `s`, with no upper limit, and a virtual stage of `W = width / s` by `H = height / s`.

| Part | Place on the virtual stage |
| --- | --- |
| Background, scan lines | Stretched to W by H |
| Map | Centred: `((W - map width) / 2, (H - map height) / 2)`, measured at the map's 100% scale |
| Transition | 1.1 W by 1.1 H |
| Combat flash | W + 6 by H + 6 |
| Exit button | y = H - 50, x = W - half its width |
| World map button | (-25, H - 175) |
| Ship button | (105, H - 175) |
| Window title | x = W / 2 |
| Close view | Its centre at (W / 2, H / 2), its background stretched to W by H |

A change of the screen's size returns the map to 100%.

### Zoom

- The scale goes from 100% to 250% in steps of 50 for each wheel notch. A notch taken during a movement counts from the movement's target.
- Zooming in keeps the point under the pointer in place. Zooming out moves the map towards its centred place, by one step's share of the remaining offset. At 100% it returns to that place.
- A click on a region moves the map to the region's own place and scale. That scale has no limit.
- Each frame covers 10% of what remains. The position's step is cut to one decimal, towards zero. The scale jumps to its target when it is within 0.1. The movement ends when a frame changes nothing.
- Regions take the mouse only while the target scale is 100%.

### Panning

The map can be dragged with the left button above 100%. The first move after the press only marks the start. Later moves shift the target by 1.1 times the distance. While dragging, the target is kept within `W - map width` to 0 and `H - map height` to 0.

### Places

- A place keeps its size on the screen at every zoom.
- A place with a tracked mission, a fleet, a galaxy-wide event or a group member always shows its full icon and its name, and always takes the mouse.
- Any other place is a small dot up to 110% and takes no mouse there. Above 110% it plays its growing animation once, and at 110% or below its shrinking one.
- The names of these places fade by 7 points of 100 each frame, in while the target scale is above 100% and out while it is 100%.
- The icon follows the first rule that fits: a mission (class, repeatable, PvP, exploration, other), an event, a fleet, a space battle, a plain place. A place shows the highest icon of its landing zones.
- A press, not a release, opens the close view.

### Close view

- One landing zone is chosen at the start: the one asked for, else the player's own, else one with a space battle or group member, else the one with the place's own id, else the last.
- The Travel Now button is off, with a reason in its tooltip, at the current location, at a closed landing zone, and when the credits do not cover the price. The first reason that fits is shown. Combat and death do not turn it off.
- The levels line shows one number when both levels are equal, and "any level" when both are 0.
- The codex moves to another place when there are no events, and the events box is hidden.

### Escape and closing

Escape in the close view returns to the galaxy, with a sound. Escape in the galaxy view closes the map at any zoom. A click on the back button makes no extra sound of its own.

### The art

- The transition between the two views, the lights and the scan lines are clips of the map's movies. They play by themselves.
- The close view opens with an animation of 13 frames. Its last frame shows the place's picture at 70% of its 1024 by 1024 pixels, around the middle of the window.
- All places use the same movie for the close view.
- On a 4:3 screen a dark band shows above the map. It comes from the game's own rule for the size of the background.

### Combat

While the player is in combat, a red picture over the map fades in for 750 ms and out for 750 ms, again and again.

### Comparison with the live game

The window was drawn at 3840 by 2160 and compared with pictures of the live game. 255 is the largest possible difference of a colour.

| Area | Average difference |
| --- | --- |
| Planet in the close view | 0.64 |
| Exit button, mostly text | 6.00 |
| Fleet with its name, mostly text | 7.12 |

The live game draws planets slightly bluer and brighter than their picture files. The cause is unknown.

### Differences from the live game

- The dark edge around the names on the map is missing.
- Small letters can be a part of a pixel away from their place in the live game.
- The position of the mouse is less exact above 1080p than in the live game.
- The map closes when a conversation starts or the area changes.
- The last visited area is not kept after the program ends. If the current area is not on the map, the distance is then measured from the position (0, 0).
- A landing zone whose condition depends on an item or an effect does not change while the map is open.
