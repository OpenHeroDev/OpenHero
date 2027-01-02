# Project status

What is built, what changed recently and what is left.

## Overview

In progress. The archive reader, character select for up to 50 characters (preserving each character's last-worn gear), character creator, input, cameras, targeting, rotation helper, and deterministic combat simulation are in place. All 8 base classes and 16 advanced classes are playable with talents, passives, procs, reactions, dispels, charges, Guard, reflect, resolve, floating combat text, per-character XP and levels, and loot drops. Combat plays rewritten `.fxspec` and `.prt` particle, lightning, projector, and lightsaber visual effects driven by a live appearance script runner. Players wear real equipped gear on their body with bare skin and garment cut-outs, manage a 50-slot inventory bag, claim items from Collections, configure Outfitter appearances, earn per-character credits, and loot enemies through SWTOR's loot window and destroy prompt.

Mission progression supports step hand-offs, spawner and object phasing, map and world markers, interact abilities, trigger volumes, hologram calls, and mission item drops. Conversations play on stage cameras with voice, lip sync, full-body holograms, cutscene overlays, and crossfading gestures, while area music plays from the install's own sound banks. Runtime area switching works through area doors, elevator panels, area exits, the galaxy map, and taxis with speeder rides. Outdoor areas such as Tython draw `.hms` terrain with `.emt` splat materials, billboard grass, water bodies, heightfield collision, up to 4 shadow cascades, shadow quality presets, NPC patrol paths, and Fleet civilian crowds, backed by completed `RW-01` through `RW-10` runtime optimizations (GPU-compressed DDS, worker NPC skinning, cached occlusion, and zero-copy Flash HUD rendering). The game's own Flash HUD runs over the view by default in Ruffle (`OPENHERO_FLASH_HUD=0` disables it), with GPU-rendered 3D portraits, ability bars, tooltips, the Character Sheet, Outfitter, Collections, Inventory, Loot Window, Mission Log, World Map, Interface Layout Editor, Taxi Window, Elevator Panels, and floating nameplates (`bwaui_nameplates.gfx`). A model, an area, or a clip from your install can still be shown on its own.

## Added on 29 December 2026

Automated tests cover these changes, and several of the tests read the real game files. Nobody has played through them in the game yet.

- **Mission items.** Mission scripts give items to the bag and take them out of it. An item that does not fit waits in the mailbox.
- **Letters.** Characters send the player letters when a mission script asks for it. 1,124 letters have their own text from the installed game. The game files do not say which text belongs to which letter, so OpenHero uses Jedipedia's list, with permission. The list also gives the time each letter takes to arrive, from no wait up to 3 days, and the credits and items inside it. 15 letters keep OpenHero's own text match, because Jedipedia's text contradicts what the player did. The credits of the 40 letters with the highest reward are an estimate.
- **Mission endings.** A mission can fail because of a time limit or a death. A failed class story mission starts over, so the story can go on. Bonus missions start and end with the tasks that name them.
- **Daily and weekly missions.** A repeatable mission can be taken again after its reset, at 12:00 UTC. The reset also works while the game is closed.
- **Currencies.** The Currency tab lists the currencies in the game data with the amounts the character or the legacy has earned. The made-up Tech Fragments and Conquest Commendations are gone. No vendor asks for a currency yet, because the game files hold no such price.
- **Spawners.** Spawners choose their enemies by the chances in the game data, and they follow its counts, limits and delays. Many records name a timer whose length is unknown. Those enemies still come back after 6 minutes.
- **Story area entrances.** The walls follow the player's mission choices. The scene at an entrance plays when the player goes in. A raid that asks for level 85 opens at level 80, the highest level in OpenHero.
- **Hazards.** Exhaustion zones, drowning, deadly cold and deadly falls hurt the player, with the timing and damage from the game data.
- **Flashpoint levels.** A flashpoint in story mode raises a character who is under its level and holds back one who is over it. The character gets their own level back on leaving.
- **Flashpoint enemies.** A flashpoint in story mode uses the enemies made for that mode, and not those of the harder modes. Each enemy fights at the player's level, but never above its own.
- **Objects and doors.** Objects can ask for a level or a faction, give codex entries, and play the changes in their records when they are used.
- **Enemies and NPCs.** Defeating some enemies and talking to some NPCs gives a codex entry. Enemies that are immune to knockback stay on their feet. NPCs at rest loop the idle animation the game's records give them, where their body type has the clip, with the effect and the drawn weapon that go with it. This has not been checked in the running game yet.
- **Conversation replies.** A reply without a voice of its own no longer opens a second menu with one entry. The voiced line now follows at once.
- **Hair detail.** Hair colours are drawn at full detail. Before, they were drawn at half detail, which made some hair look flat. Nearly black hair still looks flat.
- **Planet reports.** The `tor planet` command reports on one planet, and `tor diff` compares two saved reports. `tor quest --check` says for each mission task whether it can be finished.

### Action camera and cover

The automated tests pass, but the changes have had little testing in the game. [`ACTION-CAMERA-DESIGN.md`](ACTION-CAMERA-DESIGN.md) has the details.

- **Action camera.** The action style now follows the action camera of Guild Wars 2. The enemy at the crosshair is the target, and SWTOR's own rules decide whether an attack hits. The style is off by default ([#143](https://github.com/OpenHeroDev/OpenHero/issues/143)).
- **Blocking and aiming.** The right mouse button and Q block for melee characters and aim for ranged characters. The middle mouse button locks the target.
- **Extra rules.** Dodge rolls, blocking, light and heavy attacks, bash, break free, off balance, combat sprint, free aim, an aiming bonus and headshots each have their own switch. Blocking, dodge rolls and free aim are on by default.
- **Block costs.** A blocked hit costs the class's own resource. Focus and Rage users can borrow up to 3 points.
- **Dodge rolls.** A roll costs nothing and has a cooldown of 2 seconds. Pressing W, A, S or D twice also rolls. There is no endurance bar any more.
- **Attacks without a target.** With free aim, attacks go where the crosshair points, also at the sky and the ground. Leaps and pulls need a target.
- **Shots along the crosshair.** In the action style, the character points a gun at the crosshair and every shot flies there. SWTOR's rules still decide who takes the damage. Beams, cones and thrown grenades do not follow the crosshair yet.
- **Turning while shooting.** A character who turns while firing a gun keeps the gun on the target, in every combat style.
- **Crosshair.** The crosshair uses SWTOR's own art and shows only in combat.
- **Cover spots.** Snipers and Gunslingers roll to the cover spots that SWTOR's areas mark, in every combat style. They use SWTOR's own cover poses, dive rolls, slide sound and dust.
- **Low cover.** SWTOR's own sight rules apply to a character in cover. An enemy can attack the character when it sees either a high or a low point of their body, so a low wall hides them only when it blocks both.
- **Ability wheel.** A wheel holds the hotbar's abilities, the other abilities, the medpacs, stims and adrenals in the bag, and the toggles. It works in every combat style and is off by default. While it is on, the first two quickbars are hidden, and the quick keys use the wheel's places. The player can rearrange the wheel in its edit mode.
- **Dodging.** The Classic and Tactical styles no longer have a free 4 m dodge.

## Added on 26 December 2026

- **Touch screens on Linux (X11).** A tap now counts as a left click. Before, a tap moved the cursor but pressed nothing. It has not been tried on a Steam Deck or another touch screen yet ([#36](https://github.com/OpenHeroDev/OpenHero/issues/36)).

## Added on 22 December 2026

These changes are on `main`. Automated tests cover most of them, and many of the tests read the real game files. Most of them have not been checked by eye in the running game yet.

- **Galaxy map.** The holo console aboard the ship and the Galaxy Map entry in the menu bar open the game's own galaxy map. It shows the planets the character has unlocked, with their prices, level ranges and descriptions. Aboard the ship, Travel Now docks the ship at the planet. Anywhere else, it takes the player to the planet's surface. The map does not show space combat missions, world events or group members yet.
- **Starting weapons.** A new character holds the weapon and off-hand item that the game's data gives their combat style. Force users start with a training blade or an electrostaff, not with a lightsaber.
- **Lightsaber marks.** A lit lightsaber burns marks into walls and floors and leaves cuts on the characters it hits. The look is OpenHero's own. SWTOR has slash marks of its own, which it draws mostly on critical hits, and OpenHero does not draw those yet ([note](LIGHTSABER-SLASH-MARKS.md)). The Lightsaber Marks option on the Lightsabers & Blasters page of the Addons tab in Preferences turns it off.
- **Lightsaber smear.** A lightsaber that is swung fast leaves a white fan of light with a coloured rim, as in the films. SWTOR does not have this effect. The Lightsaber Smear option on the Lightsabers & Blasters page of the Addons tab in Preferences turns it on, and it is off by default.
- **Phase walls.** SWTOR's green wall fills the entrance of a story area the player may enter, and its red wall fills one the player may not enter yet. The red wall is solid from outside. The class, the level and the active mission step decide which one shows. The Hide Open Phase Walls option on the Visual Effects page of the Addons tab in Preferences hides the green walls, and it is off by default. The walls have not been seen in the game yet.
- **Rounded lightsaber blades.** A lightsaber's blade can be drawn as a round beam, so it does not look like a star from its tip. SWTOR draws the blade as several flat planes that cross. The Rounded Lightsaber Blades option on the Lightsabers & Blasters page of the Addons tab in Preferences turns it off, and it is on by default.
- **Blaster marks.** A blaster bolt burns a small mark with a glowing orange rim into the character, wall, floor or object it hits. Pistols burn small marks, rifles burn medium ones, and heavy shots burn large ones. A bare face is burned only by the blow that kills. The Blaster Marks option turns the marks off, and it is on by default.
- **Rounded blaster bolts.** A blaster bolt can be drawn as a round beam, so the flat strips it is made of do not show. The Rounded Blaster Bolts option on the Lightsabers & Blasters page of the Addons tab in Preferences turns it off, and it is on by default.
- **Special lightsabers.** A lightsaber with an effect of its own, such as the Unstable Arbiter's, shows that effect and not the standard blade. The effect of a double-bladed lightsaber or a crossguard is shared out among its blades, so none is drawn twice.
- **Dismemberment.** A killing blow with a lightsaber can cut off the head, an arm, a leg or the upper body of an ordinary humanoid enemy. By default 33% of those blows do, and two more options set that share and turn decapitations off. An enemy that loses its head or an arm starts its death animation and goes limp as it drops, and the Animated Deaths option turns that off. Each cut plays one of four of the game's own lightsaber hit sounds. SWTOR does not have this effect. The Dismemberment option on the Lightsabers & Blasters page of the Addons tab in Preferences turns it on, and it is off by default. Characters that the story uses again are never cut.
- **Pathfinding and line of sight.** Enemies and companions walk around obstacles. Characters in caves and tombs can see and fight each other. Before, the ground above them blocked their view.
- **Factions and hostility.** NPCs of opposing factions fight each other, and mission targets turn hostile when their mission needs it.
- **Phasing.** One set of rules now decides which NPCs, objects and doors a character can see and use at their mission step.
- **Maps.** The minimap and the world map show the entrances of interiors, and they highlight the entrances that lead to a tracked objective.
- **Escape menu and menu bar.** The Escape menu has Save Game, Load Game, Mod Manager and Exit to Main Menu, and its Cancel button is gone. Exit to Main Menu and Quit Game both ask first. Changes made in the Menubar Customizer now stay after a conversation or the galaxy map.
- **Custom menus for mods.** A mod can add its own windows to the game's interface through text files. The Wardrobe, the Save and Load windows, the map picker and the enemy spawner use the same windows.
- **Built lightsabers.** The Lightsaber Workbench in the Character menu builds a hilt from 83 parts, in twelve materials. SWTOR does not have this. It is meant to become an optional addon. The hilt takes the place of the equipped lightsaber's own. This has not been checked in a running game yet. See [SABERS.md](SABERS.md).
- **Ranged combat and weapon sounds.** Blaster bolts leave the muzzle of the weapon that fires them, and each shot of a volley has its own bolt. Each weapon plays its own sounds. A bolt sounds different on flesh than on droids, walls and objects. Lightsabers hum while they are lit.
- **Story scenes.** The Sith Inquisitor's opening shows all the apprentices, and its shuttle lands at the right angle. Benor Unaw and other characters who speak alien languages have their voices. Ajunta Pall's tomb is lit.
- **Input delay.** The frame rate limit now waits before it reads the player's input, so the picture answers sooner.
- **Crash and freeze reports.** OpenHero writes `crash.txt` after a crash or a graphics error, and `hang.txt` when it draws no frame for 15 seconds. Both go into the run's own folder under `runs` in the settings folder.

## Added between 18 and 21 December 2026

These changes are on `main`. The combat work follows the plan in [`combat-parity-plan/README.md`](combat-parity-plan/README.md). Of that plan's 40 work packages, 35 are implemented and 5 are blocked. Of its 229 findings, 191 are resolved, 1 is in progress and 37 are blocked. The blocked ones need a recording of combat in the live game or a second game install. No package has been compared with combat in the live game yet, and the Phase 5 work (the combat interface, ragdolls, animation blending and combat audio) has not been checked on screen.

- **Class resources.** Force, Rage, Focus, Energy, Heat and Energy Cells are now separate resources. Heat builds up and cools down, and the Trooper's pool shows as 12 cells.
- **Combat styles and loadouts.** A character can take a second combat style from either faction, as long as both styles use the Force or both use tech. The second style opens at level 50, for every character once one has reached it, until the mission that gives it works. A character can also save several loadouts. Each keeps its style, discipline, ability choices, action bar order, gear and outfit, and none can be changed during combat. Ability Tree utility choices are saved and change the player's abilities.
- **Consumables and special gear.** Stims, adrenals, medpacs, relics, tactical items and legendary implants work in combat.
- **Enemy behaviour.** Enemies notice players they can see, by distance, facing and level. Enemies of the same encounter join a fight together, and give up only when their target is far from all of their posts. They run at 7.2 m/s, faster than a player runs in combat. An ability with a chance to be used is rolled each time its turn comes, and a cast stops when a wall blocks its target. They switch targets at 110% threat in melee range and 130% beyond it. Enemy healers heal their allies, and an enemy that returns to its post cannot be damaged on the way. A script's attack wave changes which abilities a boss may use. New enemies arrive when a script activates their encounter.
- **Loot and experience.** Corpses disappear after a time, and looting one corpse also gathers the loot from corpses nearby. The rules for Need, Greed, Pass and Master Looter rolls, and shared group experience are built, but there is no multiplayer yet. Rested experience builds up on ships, in strongholds, on the fleets, in cantinas and while away.
- **Combat animation.** OpenHero now reads the game's animation networks to choose clips. Parries, deflections, dodges and glancing hits play when the attacker's script asks for them. Basic attacks land as several blows, and each blow has its own swing. Defeated characters play their death animations. Only an enemy that Dismemberment cuts falls as a ragdoll.
- **Combat interface.** The HUD shows Resolve bars, focus target and party frames, live cooldown and charge timers, combat log chat, and a red message that explains why an ability was refused.
- **Combat audio.** Fights have their own music, enemies call out during combat, and walls muffle sounds.
- **Graphics settings.** The game's Preferences window now changes OpenHero's graphics settings, and it offers FSR 1.0 and DLSS upscaling ([Graphics settings](PLAYER-GUIDE.md#graphics)).
- **Companions.** A companion follows the player, fights as a tank, a healer or a damage dealer, wears gear and gains influence.
- **Mission scripts.** The runner for the game's Hydra scripts now covers their triggers, conditions and commands. [`HYDRA-PARITY-SPEC.md`](HYDRA-PARITY-SPEC.md) lists each one, along with the ones that depend on game modes OpenHero does not have.
- **Performance.** Local lights are looked up through a grid, more texture formats stay compressed on the graphics card, and NPC textures are freed from system memory once the NPCs are dressed.

## Data coverage

The install holds 828,304 files, 758,343 game objects and 160,129 XML
files. The 2026-12-29 survey in [`DATA-STATUS.md`](DATA-STATUS.md)
counts how much of that data OpenHero's code reads.

| what was counted | 3 December | 21 December | 29 December |
|---|---|---|---|
| File formats, weighted by file count | 95% | 97% | 97% |
| Game object kinds, by the fields each kind reads | 16% | 48% | 55% |
| Game object fields, by field id | 4% | 18% | 22% |
| XML items, by element and attribute | 33% | 52% | 52% |
| Overall | 37% | 54% | 57% |

The file formats were not counted again on 29 December, so that figure is the
earlier one. The count was made before most of the changes of 29 December, so
it leaves them out.

A field counts as read when OpenHero's code mentions it. That does not prove
the feature behind it works in the game. The field figure is low because the
game's large numeric tables hold more than half of all the distinct fields,
and OpenHero reads 10% of those. Space combat, item morphs and most of crafting
are also unread. Weighted by how much data each item carries, the same four
rows give 75%.

Since the 2026-12-03 audit, readers and decoders have been added for texture sampler state (`.tex`), garment dye palettes (`<Palette>`), character specifications (`/resources/art/dynamic/spec/<body_type>.dat`), all 8 base classes, 16 advanced classes, and 48 disciplines (`class.*` and `dis.*`), playable areas (`world.*`), `appSlot`, species names and scales (`chrSpeciesScalePrototype`), items and appearances (`ipp.*`, `itm.*`, `npcVendorPackages`, `npcLootPackages`), `cnd.*` condition trees, `emt.*` emotes, `pth.*` patrol paths, `mpn.*` map notes, `tax.*` taxi routes, `cdx.*` codex entries, `phs.*` area phases, `nco.*` companion contacts, `ach.*` achievements, `schem.*` crafting schematics, `npp.*` soundset overrides, and `spn.*` idle and entry animations. Later work also added full compiled Hydra scripts (`fmt_swtor::scpt`), elevator panel definitions, taxi networks, Collections and Outfitter records, loot tables, companion roster tables, and client FX parameter curves (`fmt_swtor::fxparam`, `fmt_swtor::fxparticle`), alongside Morpheme `.mph` state paths, `.emt` environment blends, and `.hms` terrain tiles. See [`HARDCODED-GAMEPLAY-AUDIT.md`](HARDCODED-GAMEPLAY-AUDIT.md) for the full tracking audit.

## Milestones

The plan is fifteen vertical slices. Each one is a small piece of the real game
working end to end, and [`DESIGN.md`](DESIGN.md#vertical-slices)
gives the order they come in. That document keeps the detail behind each bar
([where each slice stands](DESIGN.md#where-each-slice-stands)).

The bar beside each milestone is a rough share of that slice's own scope. It
counts the parts the slice needs to be finished, not lines of code, and only
what is built and tested. It is a sign of how far along the slice is rather
than a measurement. The viewer needs a display, so anything that needs an
eye, such as a palette's colours or the direction a placement is turned,
carries a `[verify]` note and stays out of the count until someone has
looked at it.

The [README](../README.md#roadmap) shows a short version of this table, with the
main open issues for each slice. When a percentage changes here, change it there too.
The figures were revised on 25 December 2026 to count the open issues, which is why
most are lower than before.

Together the fifteen slices come to 61%.

`████████████░░░░░░░░`

| # | Milestone | Progress | Where it stands |
|---|---|---|---|
| 1 | **Walk the Republic ship** | `██████████████████░░` 90% | The ship loads from your install and you can walk it with every prop in its own material, skybox rooms, up to 4 shadow cascades, PolyType material collision, interior culling, and portal-scoped lamps without wall bleed. Area doors and mission-state spawner phasing are in place, and outdoor `.hms` terrain draws with `.emt` splats and heightfield collision. The ship's console opens the galaxy map. Still to do: dynamic `planet_vfx` effects and the planet outside the ship's windows. |
| 2 | **Meet the ship's droid** | `███████████████████░` 95% | C2-N2's introduction plays with the game's own stage cameras, dialogue wheel, full voice lines heard to their end, lip sync, full-body hologram callers, cutscene overlays, exact actor names, a single cutscene clock, late cast joining mid-animation, holocall wheel, and `--demo-ship`. Consecutive gestures crossfade, the head follows whoever speaks, camera pans ease across a room, letterbox framing works, and the player's lightsaber stays extinguished in conversations. |
| 3 | **The player character** | `███████████████████░` 95% | Character select supports up to 50 characters, preserves last-worn gear, and cleans up all files on deletion. The character creator supports NPC heads on every body type, skin, hair, and eye colours, Twi'lek lekku matching face hue, scars, cybernetics, and face attachments. Characters wear bare skin on garments and undergarments, hold equipped weapons everywhere, move with blended body-type clips and smooth jump crossfades, and simulate hair and skirt cloth. |
| 4 | **One fight on the Esseles** | `█████████████████░░░` 85% | A fight resolves with real abilities, rewritten `.fxspec` and `.prt` particle, lightning, projector, and lightsaber visual effects, and a live appearance script runner driving script sounds, animations, and lifetimes. Combat includes buffs, debuffs, auras, resolve, procs, reactions, dispels, charges, Guard, reflect, talents, passives, floating combat text, and projectile travel, with area enemies wired to `Brain::swtor` and `aggro_group` packs. Still to do: verify a live encounter inside the Esseles flashpoint itself. |
| 5 | **The interface** | `███████████████░░░░░` 75% | The game's own Flash HUD runs by default in Ruffle with zero-copy GPU rendering (`RW-03`), 9-slice Scaleform clips, GPU-rendered Character Sheet previews drawn only while open, ability bars with 72 quickbar slots, token-formatted tooltips, buff and debuff trays, cast bars, Target of Target, combat chat, Outfitter, Collections, Inventory with a 50-slot bag counter, SWTOR's loot window and Mission Items tab, destroy prompt, Mission Log, 1024px area maps, Interface Layout Editor, Taxi Window, Elevator Panels, focused text-field input capture, and floating nameplates (`bwaui_nameplates.gfx`). The game's own galaxy map, a menu bar the player can rearrange, and custom windows for mods also work. Still to do: remaining visual verification. |
| 6 | **One fight that ends** | `██████████████░░░░░░` 70% | Enemies fight with their own record's abilities, level, toughness rank, health tables, and 5% avoidance/resistance rolls, alongside full combat effect mechanics. Defeat plays the death panel countdown and returns the player to the area entrance with full health, and defeated enemies drop mission items, credits, junk, and gear from the install's items through single-item looting. Defeated enemies fall with their death animation, and the death window enforces its return timer and Medical Probe limits. Still to do: server-side enemy accuracy and critical chance, and settling the standard-damage key against a live tooltip. |
| 7 | **A mission that advances** | `███████████████░░░░░` 75% | Missions read titles, levels, flags, branches, steps, and tasks, advancing through step hand-offs with mission-state spawner and object phasing, map and world markers, go-to-location and taxi tasks, hologram talks crediting used statues, interact abilities with use times and animations, trigger volumes playing conversations, quest hooks and variables, live mission tracker updates, and mission items dropping into the Mission Items tab. Mission rewards are chosen in the game's own reward window, and the Hydra script runner covers the game's triggers, conditions and commands. Missions can fail by a time limit or a death, start bonus missions and reset daily or weekly. Scripts give and take items, currencies and credits, send letters with their own texts, start taxi rides and switch exhaustion zones. Objects have use rules, codex entries and state changes of their own. Most of this has not been played through in the game yet. Still to do: end-to-end verification across full planet story chains. |
| 8 | **Gear and the character sheet** | `██████████████░░░░░░` 70% | Players wear real equipped gear on their body with bare skin and cut-outs, equip items by dragging or right-clicking from the 50-slot bag, are held to what their combat style, level, class and alignment allow, unequip slots, configure Outfitter appearances, claim items from Collections into the bag, inspect item tooltips, confirm item destruction, and track per-character credits. The Character Sheet shows derived stat blocks and a GPU character preview, and character select remembers last-worn gear. Vendors buy and sell, items carry armour ratings, and stims, adrenals, medpacs, relics, tactical items and legendary implants work. Still to do: live tooltip stat verification. |
| 9 | **The class's own abilities** | `████████████████░░░░` 80% | All 8 classes and 16 advanced classes are playable with per-character XP and levels, talents and passives, procs with proc glow, dispels, charges, Guard, reflect, projectile travel, and whole effect records. A live appearance script runner drives ability animations, sounds, and lifetimes alongside rebuilt combat visual effects. Each class spends its own resource, and characters can use a second combat style, Ability Tree choices and saved loadouts. Still to do: ability trainers, the open parts of stealth, cover and class resources, and verification across all 16 advanced classes. |
| 10 | **Two areas and the way between them** | `███████████████░░░░░` 75% | Runtime area switching works through area doors, elevator panels, area exits, the galaxy map, and the front end, alongside mission-state spawner phasing and per-character persistent saves (look, gear, credits, XP, level, and quests). Elevator panels show their floor names. Still to do: full round-trip verification between areas. |
| 11 | **The whole Esseles, then the Black Talon** | `░░░░░░░░░░░░░░░░░░░░` 0% | Not started as an end-to-end flashpoint playthrough, though most underlying combat, mission, phasing, and transition systems are now built. |
| 12 | **The starting planet** | `███████████░░░░░░░░░` 55% | Outdoor areas such as Tython draw `.hms` terrain with 3-layer `.emt` splats, heightfield collision, up to 4 shadow cascades, shadow quality presets, and vegetation lighting. Taxis (taxi droids, taxi window, fares, discovery, and speeder rides with rider lean and pitch), NPC patrol paths, ambient wandering, Fleet civilian crowds, and all `RW-01`–`RW-10` runtime optimizations (GPU-compressed DDS, worker NPC skinning, cached occlusion, staged uploads) are in place. Still to do: full starting-planet class mission chain playthroughs and outdoor encounter/budget verification. |
| 13 | **The content pipeline** | `██░░░░░░░░░░░░░░░░░░` 10% | `tor check`, `tor probe`, `tor quest --check`, the full compiled-script reader (`fmt_swtor::scpt`), per-planet coverage reports (`tor planet`) and comparisons of two reports (`tor diff`) are built. Still to do: running the comparisons automatically after a game update. |
| 14 | **Companions and groups** | `███████░░░░░░░░░░░░░` 35% | Companions follow the player, walk around obstacles, fight as a tank, a healer or a damage dealer, wear gear and gain influence. They have a party frame, a quickbar and a contact list. Companion data is documented in [`COMPANIONS.md`](COMPANIONS.md). The rules for group loot and group experience are built. Still to do: checking companions in the running game across the class stories, and playing in a group with other people. |
| 15 | **The rest of the game** | `░░░░░░░░░░░░░░░░░░░░` 0% | Not started. |

The focus is moving from core engine systems into full end-to-end gameplay chains. All 8 base classes and 16 advanced classes are playable with talents, procs, Guard, reflect, per-character XP and levels, loot drops, and rewritten particle, lightning, projector, and lightsaber visual effects driven by a live appearance script runner. Players can create and manage up to 50 characters, equip real gear on their body, use Outfitter and Collections, advance multi-step missions with spawner phasing and interactable objects, and travel across areas using doors, elevator panels, area exits, taxis, and the galaxy map. In Slice 5, the Flash HUD runs with zero-copy GPU rendering (`RW-03`), GPU-rendered character sheet previews, 72 quickbar slots, Outfitter, Collections, the loot window, taxi and elevator interfaces, and floating nameplates. Across the engine, all ten major performance rewrites (`RW-01` through `RW-10`) are complete, adding GPU-compressed textures, worker NPC skinning, cached occlusion, and staged uploads for large zones such as Carrick Station and Tython.
