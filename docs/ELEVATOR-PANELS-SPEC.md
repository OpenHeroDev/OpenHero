# Elevator Panels

This document describes how SWTOR's elevator panels work, from the game data and the HUD's ActionScript interface. The game's own data calls these elevators "wonkavators", and many record names shorten that to `wonka` or `wnk`. An elevator panel is a placeable the player uses to pick a floor. Picking a floor fades the screen to black and moves the player to that floor, which is usually somewhere else in the same area. A few panels are shuttles that lead to another area instead.

Everything here was read from the live `.tor` archives and the HUD movies. The last section lists what is still unknown and every inference this document makes.

---

## 1. The data

### The panel placeable

An elevator panel is an ordinary `plc.*` placeable. The same record is placed once on every floor the elevator serves. For example, `plc.daily_area.iokath.wonka_raid_entrance` is placed three times in Iokath, once on each of its three floors.

Two fields of the placeable record matter:

| Field | Id | Type | Meaning |
| --- | --- | --- | --- |
| `plcHydraScript` | `0x4000000a4fa14a25` | reference | The hydra script (`hyd.*`) the panel runs. |
| `wnkPackageID` | `0x40000009effe9004` | integer | The elevator package the panel belongs to. |

A census of the GOM found 886 placeable records with a `wnkPackageID`.

### The package table

The record `wnkPackagesPrototype` holds one map, `wnkPackages` (`0x40000009effe9009`), with 823 packages. Each key is a package id and each value is an object with these fields:

| Field | Id | Type | Meaning |
| --- | --- | --- | --- |
| `wnkPackageID` | `0x40000009effe9004` | integer | The package's own id, the same as its key. |
| `wnkDisplayNameStringID` | `0x40000009effe9005` | integer | The string id of the elevator window's title. |
| `wnkDestinationNameStringIDs` | `0x40000009effe9006` | list of integers | One string id per floor, the floor's name. |
| `wnkDestinationDescriptionStringIDs` | `0x40000009effe9007` | list of integers | One string id per floor, the floor's description. |
| `wnkDestinationGUIDs` | `0x40000009f16cc5f7` | list of references | One id per floor, the floor's panel. |

The three lists have the same length, which is the number of floors. Floor 1 is the first entry of each list.

Each destination id is the instance id of that floor's panel in the area's room files. In Iokath, the raid entrance package lists three ids. The first is the panel placed in the operations control room, and the second and third are the two panels placed in the public boss room. A destination can also be a panel in another area, for a shuttle.

### The map notes beside a panel

Each floor's panel usually has a map note (`mpn.*`) placed beside it, with the icon `Wonkavator`. That note's record holds two fields that tie it to the elevator:

| Field | Id | Type | Meaning |
| --- | --- | --- | --- |
| `mpnMetadataInt` | `0x4000003067688082` | integer | The elevator's package id. |
| `mpnMetadataID` | `0x4000003067688083` | reference | The instance id of the floor panel this note stands beside. |

The note's own text (`str.mpn`) is the elevator's name, such as "Superweapon Compound Tram" for the Iokath raid entrance. Every floor's note of one elevator carries the same text, so the note names the elevator, not the floor.

### The script

The panel's hydra script has one event per floor, named `On Custom:Floor_1`, `On Custom:Floor_2` and so on. The number in the event name is the floor's place in the package's lists. A script may also have an `On Use` event.

A typical floor event has one group of actions with no conditions, or with only a "not polymorphed" condition. Its actions are:

1. `Execute Hydra Script` with the argument `hyd.generic.wonkavator.master_fade:Fade_Out`.
2. `Wait` with the argument `4`.
3. `Teleport To` with the name of the arrival marker, such as `wonka_raid_entrance_floor_2`.
4. `Execute Hydra Script` with the argument `hyd.generic.wonkavator.master_fade:Fade_In`.

The argument of `Execute Hydra Script` is a script's name, a colon, and the name of a custom event in that script. `Fade_Out` names the script's `On Custom:Fade_Out` event.

The shared script `hyd.generic.wonkavator.master_fade` holds the fades that elevators, airlocks, quick travel and shuttles share. Its `Fade_Out` event plays the panel's button-press appearance, waits 0.9 seconds, plays a beep, waits 1.35 seconds, fades to black over 0.25 seconds, plays a light camera shake and the lift's sound, and waits 1.75 seconds. Its `Fade_In` event waits 1.75 seconds and then fades back from black over 0.25 seconds. The script also has `Airlock_`, `Meditate_`, `QTravel_` and `Shuttle_` versions of both fades.

Some floor events do more. The Oricon speeder lifts fade on their own, play a speeder sound, and set a quest variable when a mission is waiting for that ride. Shuttle panels use `Travel To` or `Travel to via Path` in their floor events instead of `Teleport To`. Those actions take the player to another area, as `docs/AREA-TRANSITIONS-TRAVEL-DESIGN.md` describes.

The `On Use` event runs when the player uses the panel. It can run `Disable Wnkavator` with a floor number as its argument. That floor is then shown in the menu but cannot be picked. For example, the Oricon Imperial speeder's `On Use` disables both of its floors for a Republic character.

### Negated conditions

A condition in a hydra script can be negated. The condition object then holds the field `0x4000000290144511` with the text `not`. The Iokath docking ring's floor events carry the condition "Has Tag `…is_polymorphed_block_cc_summon`" with that field, so they run only for a player who is not polymorphed. The raid entrance's `On Use` carries the same test without the field, so it disables every floor for a polymorphed player.

### The arrival marker

The argument of `Teleport To` names where the player arrives, in one of three forms:

- **An instance name.** This is the instance name of an object placed in the area's rooms, stored in the room property `0x39801eba`. The object is usually a blue design flag (`dbo_utility_flag_blue.gr2`) placed beside the floor's panel, such as `wonka_raid_entrance_floor_2`.
- **An instance id.** The text `wb.` followed by an instance id in decimal names that instance directly, such as `wb.4611690222698110004`.
- **A map note.** An `mpn.*` record name, such as `mpn.housing.rishi.to_wnk_sky_deck`, names the map note the area places from that record.

The marker's position is where the player arrives. An instance's rotation is the way the player faces. A map note's rotation is not read, so the player keeps their facing.

`Teleport To` moves the player within the current area. A census of every hydra script found 4,734 `Teleport To` actions. Some placeables use `Teleport To` directly in their `On Use` event, with no package and no menu, such as the Iokath teleporters.

### Packages that are not lifts

Cantina jukeboxes also have packages. Their 5 floors are songs, and their floor events play music rather than move the player. Any package whose floor events never use `Teleport To`, `Travel To` or `Travel to via Path` is not a lift.

### Census

`crates/cli/examples/wnk_census.rs` walks every area the GOM lists. On the live install it found these numbers:

- 760 distinct panel records with a package, counted once per area.
- 101 of them are not lifts, because no floor event moves the player. These are mostly the cantina jukeboxes.
- 14 have no script.
- 597 lifts have exactly one floor event for each floor in their package.
- 48 lifts differ. In most of them, the floor the panel stands on has no event, such as a fleet shuttle whose package lists the fleet and the planet but whose script has only `Floor_2`. A few have more events than floors, such as the Dxun and Ilum shuttles, whose extra events are started from conversations.
- 1,267 `Teleport To` targets were found by instance name, 116 by instance id and 10 by map note.
- 33 `Teleport To` targets were not found in the panel's area. 16 of them belong to the Voss class-ship garage airlocks.
- 1,345 floor panels stand in the panel's own area and 104 stand elsewhere, which is the case for shuttle stops.

These actions appear in lift floor events, with the number of uses:

| Action | Uses | Action | Uses |
| --- | --- | --- | --- |
| `=` | 2 | `Play Music` | 5 |
| `Achievement Event` | 8 | `Play SFX` | 314 |
| `Broadcast String` | 79 | `Play VFX` | 62 |
| `Broadcast String From Player` | 4 | `Set Active` | 28 |
| `Discover Bindpoint` | 1 | `Set Dynamic Placeable State` | 6 |
| `Execute Ability` | 11 | `Set Quest Granted` | 32 |
| `Execute Hydra Script` | 2,690 | `Set Quest State` | 158 |
| `Fade from Black` | 206 | `Set Target` | 31 |
| `Fade to Black` | 228 | `Take Items` | 12 |
| `Move To Checkpoint` | 4 | `Take Taxi Route` | 3 |
| `Play Ambush Conversation` | 2 | `Teleport To` | 1,441 |
| `Play Animation` | 5 | `Transition to State` | 23 |
| `Play Appearance` | 48 | `Travel To` | 114 |
| `Play Camera Shake` | 14 | `Travel to via Path` | 70 |
| `Play Conversation` | 87 | `Unlock Taxi Destination` | 4 |
|  |  | `Use Ability` | 20 |
|  |  | `Wait` | 1,943 |

---

## 2. The HUD's elevator window

The main HUD movie holds the class `as.UI.Window.ElevatorBoardWindow.ElevatorBoard`. It draws its contents from the movie `bwaui_elevator_window`. The window sits in the middle of the screen and closes when the player presses cancel.

### What the host sends

- `onChangedElevatorBoardData(title, currentFloor, …floors)` fills the window. The first argument is the title and the second is the id of the floor the player stands on. Every floor then follows as five values in this order:
  1. The floor's id.
  2. The floor's name, shown on its button.
  3. The floor's description, shown as the button's tooltip.
  4. A mission note. When it is not empty, the button uses its mission style and the note is added to the tooltip on a new line.
  5. Whether the floor can be picked. A floor that cannot be picked is greyed out.
- `onChangedGuiElevatorBoardEnabled(isEnabled)` opens the window when `true` and closes it when `false`.

The window draws one button per floor, in the order sent. The floor whose id equals the current floor uses the "player" style. A floor with a mission note uses the "mission" style. Every other floor uses the default style. The window's prompt is the string `loc:1:elevator`, which is the only entry of `str.gui.elevator`.

### What the HUD sends back

- `cmdElevatorGoToFloor(floorId)` is sent when the player clicks a floor that is not the current one. The window then closes itself. Clicking the current floor does nothing.
- `cmdElevatorBoardWindowClosed()` is sent whenever the window closes.

---

## 3. The sequence

1. The player uses a panel. If its interact ability has a casting time, the player first fills the use bar.
2. The panel's `On Use` event runs its first group whose conditions hold. It may disable floors.
3. The host fills the window from the package and opens it. The current floor is the floor whose destination id is the panel the player used.
4. The player clicks a floor. The host runs that floor's `On Custom:Floor_N` event: its first group whose conditions hold.
5. The group's actions run in order. A `Wait` pauses the group. `Execute Hydra Script` starts the named event at once, and that event runs alongside the group.
6. `Teleport To` moves the player to the named marker while the screen is black, and the fade-in event brings the picture back.

---

## 4. How OpenHero implements it

- `swtor_world::elevators` reads the package table, a placeable's package id, the area's named markers, instance markers by id, and the positions of the floor panels. It also reads the three forms of a `Teleport To` target. It loads the floor name string table (`0x9256_9271_21c6_8bfb`) and the window title string table (`0xd2cc_99c2_1188_8025`) directly by archive hash, matching each id against the low 32 bits of each row id and rejecting empty or whitespace-only strings.
- `swtor_world::hydra` reads the `not` field of a condition, and `test_condition` applies it to every test it can tell.
- `swtor_world::map_notes` reads `mpnMetadataInt` and `mpnMetadataID` into each area note.
- `openhero::elevators` makes each panel into an elevator when its package has two or more floors and its floor events move the player. It opens the HUD's window when the player uses one, and runs the floor event the player picks. It resolves the window title from `wnkDisplayNameStringID` in `0xd2cc_99c2_1188_8025`, falling back to the map note text and then the panel's record name. It resolves each floor label from `wnkDestinationNameStringIDs` in `0x9256_9271_21c6_8bfb`, falling back to the map page display name, then the destination area name, and finally "Floor" with the floor number. Duplicate floor labels within one panel receive a number suffix, and floor descriptions stay empty until their string table is found.

A panel that is also an area exit becomes an elevator instead, so a shuttle with a package shows its stops in the window. A floor cannot be picked in these cases:

- Its event has no group whose conditions hold.
- Its `Teleport To` target is not in the area.
- Its travel action leads to an area the install lacks.
- The panel's `On Use` disabled it.

The runner supports these 10 actions: `Wait`, `Execute Hydra Script`, `Fade to Black`, `Fade from Black`, `Teleport To`, `Play SFX`, `Play SFX From Camera`, `Set Quest State`, `Travel To` and `Travel to via Path`. `Disable Wnkavator` is read from `On Use` when the window opens.

These 23 actions from the table above are logged and skipped: `=`, `Achievement Event`, `Broadcast String`, `Broadcast String From Player`, `Discover Bindpoint`, `Execute Ability`, `Move To Checkpoint`, `Play Ambush Conversation`, `Play Animation`, `Play Appearance`, `Play Camera Shake`, `Play Conversation`, `Play Music`, `Play VFX`, `Set Active`, `Set Dynamic Placeable State`, `Set Quest Granted`, `Set Target`, `Take Items`, `Take Taxi Route`, `Transition to State`, `Unlock Taxi Destination` and `Use Ability`.

---

## 5. Unknowns and inferences

### Unknown

- The human-readable `.stb` filenames for the floor name table (`0x9256_9271_21c6_8bfb`) and the window title table (`0xd2cc_99c2_1188_8025`). Archive entry `0x9256_9271_21c6_8bfb` in `swtor_en-us_global_1.tor` holds 880 rows whose high 32 bits are `0x2f638` and whose low 32 bits match `wnkDestinationNameStringIDs`. Archive entry `0xd2cc_99c2_1188_8025` in `swtor_en-us_global_1.tor` holds 64 rows whose high 32 bits are `0x361bd` and whose low 32 bits match `wnkDisplayNameStringID`. Both entries are read by archive hash instead of filename.
- The string table that holds floor descriptions (`wnkDestinationDescriptionStringIDs`). Its entries do not live in `0x9256_9271_21c6_8bfb`, where id `1` is `"Level 1"`, so OpenHero does not look up `wnkDestinationDescriptionStringIDs` in `0x9256_9271_21c6_8bfb` and leaves floor descriptions empty.
- What the server sends as a floor's id. OpenHero sends the floor's number, from 1.

### Inferences

- The order of the package's lists matches the numbers in the floor events' names. The census in section 1 shows 597 lifts where the counts agree, and the 48 that differ fit this rule as well. The floor names resolved from `0x9256_9271_21c6_8bfb` align with that order.
- The current floor is the floor whose destination panel is nearest the panel the player used. This is how OpenHero finds it, because its spawners do not keep their instance ids.
- `Execute Hydra Script` does not pause the event that calls it. The shared `Fade_Out` event's waits add up to exactly 4 seconds, and the floor events wait exactly 4 seconds after starting it. This matches only if the two run side by side.
- `Fade to Black` and `Fade from Black` do not pause the event. A `Wait` always follows them when the script needs the fade finished.
- The arrival marker faces the way a spawner faces: along its placement rotation's negative Z axis.
- The player cannot move from the moment a floor is picked until the floor event ends.
- When `wnkDisplayNameStringID` is absent from `0xd2cc_99c2_1188_8025`, OpenHero names the window after the elevator's map note, else after the panel's record. When `wnkDestinationNameStringIDs` is absent from `0x9256_9271_21c6_8bfb`, OpenHero names each floor after the map page its panel stands on, else, for a shuttle stop in another area, after that area. Two floors with the same name are numbered. A floor with no name gets "Floor" and its number.
- A map note named by `Teleport To` gives only a position, so the player keeps their facing.
- A "Has Tag" test is false for the player, who carries no tags in OpenHero. An "Is Faction" test compares the player's faction. Other named tests count as holding, as everywhere else in OpenHero.
- A floor's mission note is the title of a held mission that the floor's event would advance by setting a quest variable.
