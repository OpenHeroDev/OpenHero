# Configuration

Demos, area presets, tuning files and environment variables. The everyday
options are in the game's Preferences window ([player guide](PLAYER-GUIDE.md#settings)).

## Folders

The settings folder is `OPENHERO_SETTINGS` if set, and the override folder is
`OPENHERO_OVERRIDE` if set. Otherwise they are `settings` and `override` inside:

- Windows: `%APPDATA%\OpenHero`
- macOS: `~/Library/Application Support/OpenHero`
- Linux: `$XDG_DATA_HOME/OpenHero`, else `~/.local/share/OpenHero`

## Graphics settings

The Graphics page of the game's own Preferences window changes OpenHero's
graphics. It covers the quality preset, window mode, resolution, vertical
sync, frame rate, gamma, anti-aliasing, texture anisotropy, shadows, bloom,
view distance, ground clutter, grass, ambient occlusion, simplified shaders,
cloth physics, depth of field in conversations and the colour-blind filter.
The window mode, resolution, vertical sync and frame rate limit are saved in
`display.txt` in the settings folder, and the rest in `gameplay.txt`. Every
option applies at once except Texture Anisotropy, which applies to textures
loaded after the change. The distances and amounts behind each choice are
OpenHero's own, because the game's numbers are not known.

OpenHero also has the options below, which SWTOR does not have. The lightsaber
and dismemberment ones are on the Lightsaber Effects page of the Addons tab, and
the others are on the Graphics page:

- **Upscaler** is Off, FSR 1.0 or DLSS. FSR 1.0 runs on any graphics card.
  DLSS needs an NVIDIA RTX card and the Linux build. A computer that cannot
  run DLSS uses FSR 1.0 instead.
- **Upscaling Quality** sets the share of the window's width and height that
  the 3D world is drawn at. Native is 100%, Quality is 67%, Balanced is 59%,
  Performance is 50% and Ultra Performance is 33%. The interface is always
  drawn at full resolution.
- **Upscaling Sharpness** sets the sharpening after upscaling, from 0 to 1.
- **Dynamic Resolution** changes the resolution of the 3D world by itself to hold
  a target frame rate. The 3D world is drawn at 50% to 100% of the window's
  width and height. This option needs FSR 1.0 as the upscaler. Upscaling Quality
  is not used while it is on. It is off by default, and the quality presets do
  not change it. `gameplay.txt` saves it as `dynamic_resolution`, which is 0 or 1.
- **Target Frame Rate** sets the frame rate that Dynamic Resolution tries to hold.
  It goes from 20 to 240 frames per second in steps of 5. The default is Auto,
  which uses the frame rate limit. Auto uses the display's refresh rate instead
  when there is no limit or the limit is higher than the refresh rate. A target
  above the Frame Rate Limit counts as the limit. While Vertical Sync is set to
  On, a target above the display's refresh rate counts as the refresh rate. The
  Mailbox setting of Vertical Sync has no such cap for a target you choose.
  `gameplay.txt` saves the target as `dynamic_resolution_fps`, and 0 means Auto.
  OpenHero reads a value from 1 to 9 as 0 and a value from 10 to 19 as 20.
- **Lightsaber Marks** turns the marks on walls and floors and the cuts on
  characters on or off. It is on by default. Marks and cuts disappear after
  10 seconds. They are OpenHero's own. SWTOR's slash marks are not drawn yet
  ([note](LIGHTSABER-SLASH-MARKS.md)).
- **Lightsaber Smear** draws a white fan of light with a rim in the blade's
  colour behind a lightsaber that is swung fast. It is off by default. The
  fan covers the last 1/48 of a second of the swing, which is how long a film
  camera's shutter is open for one frame. The coloured trails that SWTOR's
  basic lightsaber attacks leave are not drawn while it is on, because the two
  would overlap.
- **Rounded Lightsaber Blades** draws each lightsaber blade as a round beam. It
  is off by default. SWTOR draws a blade as several flat planes that cross, so
  the blade looks like a star from its tip. The round blade keeps the
  weapon's own textures, colours and animation.
- **Hide Open Phase Walls** hides the green wall at the entrance of a story area
  that the player can enter. It is off by default. The entrance still works, and
  the red wall of a closed area always shows.
- **Dismemberment** lets a killing blow with a lightsaber cut an enemy apart.
  It is off by default. The blow cuts off the head, an arm, a leg or the upper
  body, and the wound glows for 3 seconds. Each cut plays one of four of the
  game's own lightsaber hit sounds. Only the swings of a lightsaber in the hand
  do this. A thrown lightsaber, a Force power and damage over time never do.
  Only hostile humanoids of weak, standard and strong rank are cut. Players,
  companions, droids, creatures, elites, champions and bosses stay whole.

  A character that the story needs again also stays whole. That is anyone who
  has a conversation, appears in a cutscene, shares a name with someone who
  does, survives combat by script, or has no name. Nobody is cut during a
  cutscene.

- **Dismemberment Rate** sets how many of a hundred killing blows cut, from 1
  to 100. The default is 33.
- **Decapitations** lets Dismemberment cut off heads. It is on by default. When
  it is off, the blow cuts another part instead.
- **Animated Deaths** lets an enemy that loses its head or an arm start its own
  death animation. The enemy goes limp when its hips begin to drop, or after
  0.9 seconds. It is on by default. When it is off, the enemy goes limp at
  once. An enemy that is cut through a leg or the waist always goes limp at
  once.

## OpenHero's own options screen

With the game's interface turned off (`OPENHERO_FLASH_HUD=0`), Esc opens
OpenHero's own options screen instead of the game's Escape menu.

## Default settings

The settings every run starts with are in `data/defaults.txt`. They read
NPC records as a Jedi Knight sees them, put the quests a conversation
checks at step 1, show each line's text and speaker, choose the idle and walk
clips and the skeleton of the stand-in, and dress the player in
the character saved by the character creator, or in Kira Carsen's look until
one is saved. An environment variable or a preset file wins over a line in
that file.

## Demos

```bash
./openhero --demo
```

`--demo` plays a captioned tour on its own, looping: SWTOR's own combat
with the one-button rotation, the opt-in action style with blocking and
staggering, and the options screen. With an install (`OPENHERO_GAME_DIR`) it
also animates the player, area NPCs and an original mannequin from real
clips in your files: `OPENHERO_IDLE_CLIP=<path or hash>` and
`OPENHERO_WALK_CLIP=<path or hash>`, or `OPENHERO_CLIP` for one clip used
for both. Leave out `--demo` to play yourself.

### The ship demo: milestones 1 and 2 in one command

`data/demo/ship.txt` keeps a demo's settings in one file, and

```bash
./openhero --demo-ship
```

plays the first two milestones: the Jedi Knight's Republic ship, the ship's
droid's conversation opened at the quest step where the droid has something
to say, and the Jedi Knight class. Each line is `<key> <value>`, and a
variable already set in the environment wins over the file, so
`OPENHERO_QUEST_STEP=1 ./openhero --demo-ship` steps back; `--preset <path>`
reads another file. The clips are named rather than hashed: a value that
starts with `find:` is searched for among the install's own file names from
a hash dictionary (the file `tor ls --names` takes), so
`idle_clip find:cb_unarmed_idle find:ps_stand_reference` plays whichever of
those the install has and a patch that renames one does not need a new
preset. Point the run at a dictionary with `names <path>` in the file or
`OPENHERO_NAMES`; `dict.txt` and `hashes.txt`, beside the viewer or in
`tor-artifacts/`, are tried when neither names one. The viewer prints which
clip it picked, and what to do if nothing matches. A path or 16-hex hash
still works as it did. To settle a guessed name without the viewer, `tor clip
<find:name|path|hash>` measures the clip: its length and rate, how many of
the humanoid skeleton's bones it drives by name, and whether its last frame
comes back to its first (within 3 degrees and 3 cm, both reported). `tor
probe` runs that on the demo's two clips and writes each to its own JSON.

## Choosing a map

The area picker is a list of the areas in your install. Open it with
"Map Picker" in the Debug group of the game's menu bar, or with "Select Map" on
the Testing page of the Preferences window. The program
also opens on it when character select is turned off:

```bash
OPENHERO_CHARSELECT=0 ./openhero
```

The cursor starts on the first row. The arrow keys, PageUp, PageDown, Home and
End move it, and Enter loads the map under the cursor. When the area has taxi
points, a second list opens first, to choose where to start. Esc quits. The map
loads in the same window. A loading screen with the area's name comes up
first, and it stays until the area has been built and drawn, so the window
never shows a half-built scene. Nothing from the install is read until a map
is picked, and the fight simulation does not run while the list is open.

Runtime area switching is now implemented through area doors, area exits,
elevator panels, the galaxy map and the front end, so players can travel between areas without
restarting the viewer.

Typing part of an area's name narrows the list to the areas whose name holds
every word typed, in any order, ignoring case. Backspace erases a letter, and Esc clears the whole filter
rather than quitting while one is set. The heading counts what the filter
leaves, so "3 of 267 maps match" says how far the list has been cut down.

The list is `data/areas.txt`, one `id<TAB>name` line per area. The archives
keep their file names hashed and the install ships no hash dictionary, so the
area folders cannot be listed by reading the install. `tor areas` prints the
same list without a window. `tor areas --all` also names the listed areas the
install does not have, which are the beta lobbies and the unfinished maps.
`tor areas --levels` prints the highest level a character fights at in each
area, and which areas have no limit.
Each id is checked by reading its `area.dat`, so an area the install does not
hold is left out rather than offered and then failed on. `OPENHERO_AREAS`
points a run at another list, and a hash dictionary (`OPENHERO_NAMES` or
`--names`) adds any area folder a patch brought in.

### Carrick Station

`data/demo/carrick.txt` loads the Republic Fleet's station, the area the game
calls `republic_fleet`:

```bash
./openhero --preset data/demo/carrick.txt
```

The station has 133 rooms and about 24,000 placements. With instanced two-level
collision, static prop bounding boxes, two-tier chunk streaming, and the
completed `RW-01` through `RW-10` runtime optimizations (including worker NPC
skinning, cached occlusion, GPU-compressed textures, and staged uploads), large
areas such as Carrick Station and Tython load in roughly 8 to 13 seconds and run
at 52 to 60 frames per second on an RTX 3060. Carrick Station also populates
ambient Fleet civilian crowds. Measured loading costs are recorded in
[`LOADING-OPTIMIZATION.md`](LOADING-OPTIMIZATION.md), and the full
22-crate performance and rewrite audit is in
[`OPTIMIZATION-AUDIT.md`](OPTIMIZATION-AUDIT.md).

## Tuning files

Some of the viewer's numbers live in text files in `data/tuning`, so they can
be changed while the viewer runs. There are six files:

- `lighting.txt` holds how bright the room lights, lamps, cubemaps, bloom and
  the practice arena are, and how fast lights ease between rooms.
- `movement.txt` holds classic/action movement rates, sprint/backpedal ratios,
  how the body turns while strafing, jump speed and gravity, camera
  zoom/follow tuning, and the ability queue and auto-target settings.
- `action.txt` holds the action style's camera, field of view,
  targeting cone, attack timing and hit pause settings. The numbers of its extra
  rules, such as cooldowns, are in `crates/sim/src/action.rs` and need a
  rebuild. [`ACTION-CAMERA-DESIGN.md`](ACTION-CAMERA-DESIGN.md) lists them, and the names under which
  `gameplay.txt` saves their switches.
- `animation.txt` holds the timings of cutscene gestures and how far the
  player's chest turns to aim.
- `talk.txt` holds how long a line without voice-over stays up, how near
  the player must be to start a conversation, and where automatic
  conversation cameras stand.
- `music.txt` holds the music volume, how much quieter it plays during a
  conversation, and how long it takes to fade. It also holds the volume of
  ability sounds, footsteps and the interface, and how far the first two carry.

Every line is a setting's name followed by its value, and a line that starts
with `#` is a comment. Each file explains each of its settings. The viewer
checks the files twice a second. When a file changes, the viewer applies the
new values to the scene that is already running and logs every value that
changed. A line it cannot read is logged with its line number and keeps its
built-in value. A missing file or line also keeps the built-in value.

The viewer finds the folder in the working folder first and beside the
program second, so a release folder needs its own `data/tuning`.
`OPENHERO_TUNING=<folder>` points the viewer at another folder, which is
useful for trying values without changing the checked-in files. The older
environment variables, such as `OPENHERO_LAMP_LIGHT` and
`OPENHERO_LIGHT_SCALE`, still multiply on top of the file's values.
`OPENHERO_MUSIC_VOLUME` and `OPENHERO_LAMP_SHADOWS` still win over the file
when they are set.

## Environment variables

Many run-time settings have an environment variable, so a check or a demo is
one command. The settings a player changes in Preferences mostly do not. They
are saved in the settings folder. These settings also have a key in a demo
preset (`data/demo/*.txt`, above): area, conversation, class, quest step,
conversation text, idle and walk clips, names, appearance, player, skeleton,
occlusion and the folder of 32-bit clips. A variable the environment already
sets wins over the preset, so a one-off change stays a prefix away.

The first two tables hold the variables that change what a run does. The tables
after them are for tests, logs and experiments.

**The install, and where OpenHero keeps things**

| Variable | What it sets |
|---|---|
| `OPENHERO_GAME_DIR` | The install to read. Without it, the program uses the folder chosen on its setup screen (`install.txt` in the settings folder), then the older `SWTOR_DIR` variable, then the usual Steam and EA folders. If none of them has an install, the setup screen opens. |
| `OPENHERO_BUILDS` | The folder for builds that the [launcher](PLAYER-GUIDE.md#launcher) downloads. The default is `builds` beside the settings folder. |
| `OPENHERO_OVERRIDE` | The override folder ([Addons](PLAYER-GUIDE.md#addons)). |
| `OPENHERO_SETTINGS` | OpenHero's settings folder: control schemes, `quests.txt`, a `motions.txt`. |
| `OPENHERO_CACHE` | Where files worked out from the install, such as the archives' file tables, are cached. Defaults to the platform's cache folder. |
| `OPENHERO_STORE` | The same folder. It wins over `OPENHERO_CACHE`. |
| `OPENHERO_NO_CACHE` | Set it (to any value) to skip the file tables' cache: every table is parsed and nothing is written. The look tool then keeps no thumbnails either. |
| `OPENHERO_NO_SWF_CACHE` | `1` converts the interface's movies again instead of reading the converted ones from the cache. |
| `OPENHERO_NAMES` | A hash dictionary (one path a line) for naming files the install's hashes do not name. |
| `OPENHERO_AREAS` | The area list the picker shows, instead of `data/areas.txt` ([Choosing a map](#choosing-a-map)). |
| `OPENHERO_PICKER_CHOOSE` | For test runs. On the picker's 30th frame, the program types this text into the filter and loads the first row it leaves. |
| `OPENHERO_STANDARD_KEYS` | The `[verify]` attacker-key setting `tor combat` reads, instead of `data/combat/standard_keys.txt`. |
| `OPENHERO_MOTIONS` | The motion vocabulary file for `tor`, instead of `motions.txt` in the settings folder. |

**The viewer**

| Variable | What it sets |
|---|---|
| `OPENHERO_DEMO=1` | The same as `--demo`. |
| `OPENHERO_DEMO_SHIP=1` | The same as `--demo-ship`. |
| `OPENHERO_PRESET` | The preset file `--demo-ship` reads, instead of its own. It does nothing in the game without `--demo-ship`; use `--preset <path>` instead. `tor probe` reads it too. |
| `OPENHERO_AREA` | An area id to assemble from the install. Without it the viewer opens on character select, unless another variable or flag chooses what to open, such as `OPENHERO_STORY`, `OPENHERO_CNV` or `--demo`. |
| `OPENHERO_CHARSELECT` | Set it to `0` to skip character select and open on the area picker ([Choosing a map](#choosing-a-map)). |
| `OPENHERO_FLASH_HUD` | Enabled by default. The game's own HUD program runs over the view in place of the viewer's combat panels, with its movies and texture sheets read from the install. Set `OPENHERO_FLASH_HUD=0` to disable it. |
| `OPENHERO_CNV` | A conversation to start. `OPENHERO_CNV_TEXT=1` shows its lines' text and speakers, and `OPENHERO_QUEST_STEP=<n>` puts the saved quests at step n first. |
| `OPENHERO_CLASS` | The class an NPC's records are read for (a Jedi Knight by default). |
| `OPENHERO_APPEARANCE` | An `npc.…` or `npp.…` record whose look the stand-in beside the mannequin wears. |
| `OPENHERO_LOADOUT` | The loadout to start with, in place of the saved one: `jedi_knight`, `trooper`, `sith_warrior`, `bounty_hunter`, `jedi_consular`, `smuggler`, `sith_inquisitor` or `agent`. |
| `OPENHERO_PRACTICE_FOES` | Set it to `1` to bring back the old practice foes when an area loads. They are off by default. |
| `OPENHERO_SPAWN` | Words of an enemy record: a test run places the first enemy whose record holds them all, 120 frames after start. `OPENHERO_SPAWN_EVERY=<frames>` places another every so many frames. |
| `OPENHERO_FOES` | Set it to `0` to load an area without hostile units: neither the practice foes nor the area's own enemies. |
| `OPENHERO_FOES_AT_START` | Set it (to any value) to bring back the practice foes and place them near the arrival point rather than in the middle of a warzone. |
| `OPENHERO_CLOTH_PHYSICS` | `0` turns hair and cloth physics off, and `1` turns them on, in place of the saved setting. |
| `OPENHERO_PLAYER` | An `npc.…` or `npp.…` record the player wears in an area, skinned to its body type and playing that body type's idle, walk, run and backward clips. The options screen's Player model row switches to Kira Carsen, Vette, Doc or Scourge after the area loads. |
| `OPENHERO_CLIP`, `OPENHERO_IDLE_CLIP`, `OPENHERO_WALK_CLIP` | A `.jba` clip, or a `find:` name to search for, to play on the mannequin and the placeholder player. Without the idle and walk ones, `OPENHERO_CLIP` is used for both. A dressed player uses its own body type's clips instead. |
| `OPENHERO_SKELETON` | The skeleton the clips are played on, instead of the built-in one. |
| `OPENHERO_OCCLUSION=0` | Draws objects that are behind the occluder walls which the game's level designers placed. By default (unset or `1`) those objects are not drawn. `boxes` uses the boxes of large props instead of the walls, for comparison, and decodes a prop's textures when it first comes into view. |
| `OPENHERO_LIGHT_PROFILE` | The room lighting profile to light the area with, instead of the one belonging to the room the arrival point stands in. `tor lights <area id>` prints the profiles an area carries. |
| `OPENHERO_LIGHT_SCALE` | A multiplier on the lights a room's profile makes, so two runs can be compared without a build. |
| `OPENHERO_LAMP_LIGHT` | A multiplier on the lights an area places in its rooms, so their share of the light can be tried without a build. |
| `OPENHERO_LAMP_SHADOWS` | How many of the lamps near the camera cast shadows. `0` turns lamp shadows off, and `all` gives every casting lamp one. Without it, the Low and Medium graphics presets have no lamp shadows. With any other preset the shadow quality decides: Low has none, and Medium and High have no limit. |
| `OPENHERO_ENV_LIGHT` | A multiplier on the area's environment map, which lights and reflects in the room it belongs to. |
| `OPENHERO_MODEL` | A `.gr2` model (a path or a 16-hex hash) to show on a stand, checker-textured. |
| `OPENHERO_SHOT` | A PNG path: run a short scripted fight, save a screenshot on frame 420 and exit. [Test runs](#test-runs-and-screenshots) has more variables for it. In the look tool it is the path of a `.ppm` picture. `OPENHERO_SHOT_ACTION=1` uses the action style, `OPENHERO_SHOT_MENU=1` leaves the options screen open at the end, `OPENHERO_SHOT_WALK=1` holds the player walking away from the camera, `OPENHERO_SHOT_RUN=1` does the same with the sprint toggle on, `OPENHERO_SHOT_BACK=1` holds the player moving toward the camera for the backward clip, `OPENHERO_SHOT_STRAFE=1` walks out of the doorway and then strafes right, and `OPENHERO_SHOT_DIAGONAL=1` walks out and then moves forward and right at once. `OPENHERO_SHOT_JUMP=<frame>` makes the player jump on that frame. `OPENHERO_SHOT_KEYS="<forward> <turn> <strafe>"` holds the classic camera's steering keys, each from -1 to 1, so `"-1 0 0"` backpedals and `"1 1 0"` runs in a circle to the right. `OPENHERO_STEER_LOG=1` logs the facing, the camera yaw, the movement and the position every frame. `OPENHERO_AIM=<degrees>` forces the player's chest turn, for seeing the aim layer without a hostile target. |
| `OPENHERO_DRIVER` | Set it to `0` to turn the animation driver off. Bodies then play only their idle, walk, run and backward clips, as before the driver existed. |
| `OPENHERO_DRIVER_LOG` | Set it to `1` and each body that runs the animation driver prints its stance and the clips on its layers whenever they change. |
| `OPENHERO_PROP_BUDGET`, `OPENHERO_TERRAIN_DISTANCE` | The most props drawn at once (default 10000) and how far terrain is drawn, in metres (default 900). `0` or `off` removes the limit. |
| `OPENHERO_GRASS_DENSITY`, `OPENHERO_GRASS_DISTANCE` | The grass density, from 0 to 4, and how far grass grows, from 10 to 300 metres, in place of the saved settings. |
| `OPENHERO_GRASS_SHADOWS=1` | Lets the scattered stones and other small ground models cast shadows. Grass blades never cast them. |
| `OPENHERO_GRASS_PREPASS=0` | Leaves grass out of the depth prepass, to compare. Every layer of grass is then lit. |
| `OPENHERO_FOLIAGE_PREPASS=0` | Leaves trees and bushes out of the depth prepass, to compare. Every layer of leaves is then lit. |
| `OPENHERO_SHADOW_CASTER_CULL=0` | Draws every shadow caster that Bevy finds for a cascade, also those whose shadow cannot be seen. Objects that are marked to cast no shadow from the sun, or none from lamps, are still left out. |
| `OPENHERO_SPAWN_AT` | Start at `x,y,z[,yaw]`, in metres. |
| `OPENHERO_TAXI`, `OPENHERO_SPAWN_TURN` | Start at the area's taxi point with this name, or part of a name. `OPENHERO_SPAWN_TURN` turns the player from that point's own heading by so many degrees, and does nothing without `OPENHERO_TAXI`. |
| `OPENHERO_NPC_STREAM_RADIUS` | How near an NPC must be, in metres, before its look is loaded (default 65). `0` or `off` loads every look at once. |
| `OPENHERO_NPC_STREAM_ALL=1` | In an area with many NPCs, loads every NPC's look after the loading screen has gone, also those near the arrival point. This makes the game stutter, and it is for comparison. |
| `OPENHERO_SYNC_MATERIALS=1` | Decodes materials on the main thread instead of on workers. |
| `OPENHERO_DRAW_DISTANCE` | How far away placed props are drawn, in metres, in place of the View Distance setting. `0` or `off` removes the limit. |
| `OPENHERO_SHADOW_CASCADES` | The number of sun shadow cascades, from 1 to 4, in place of the saved setting. |
| `OPENHERO_COLLECTIONS_UNLOCKED` | Every Collections item counts as collected by default. Set it to `0` to turn that off. |
| `OPENHERO_CONTROL_SOCKET` | A socket path that lets `scripts/openhero-ctl.py` inspect and control the running program. It works on Linux and macOS only. `--control-socket <path>` does the same. |
| `OPENHERO_STORY` | Starts the game at the beginning of a class's story. The value is a class, such as `jedi_knight`. |
| `OPENHERO_GOD_MODE` | `1` turns god mode on, in place of the saved setting. |
| `OPENHERO_XP_RATE` | The experience multiplier, in place of the saved setting: `1x`, `2x` or `12x`, where `12x` is for class story missions. |
| `OPENHERO_SUBSCRIBER_XP` | `1` gives 20% more experience from level 20, as SWTOR gives subscribers; `0` turns it off. To keep it on, put `1` in `subscriber_xp.txt` in the settings folder. It multiplies with `OPENHERO_XP_RATE`. |
| `OPENHERO_REQUIRE_TRAINER` | `1` makes the player learn abilities from a class trainer, in place of the Require Class Trainer setting in Preferences. By default the character learns them when they gain a level. Trainers do not teach anything yet, so new abilities stay locked while this is on. |
| `OPENHERO_SIM_POP` | How many simulated players an area has: `low`, `medium` or `high`, or `0` for none. |
| `OPENHERO_PERF_OVERLAY` | Meant to show (`1`) or hide (`0`) the performance overlay, but it has no effect on the running game now. Use Ctrl+Shift+F or the Performance Overlay option on the Graphics page. |
| `OPENHERO_MOD_DEV` | Set it to `1` and changed mod menus and interface movies load again while the program runs. |
| `OPENHERO_DISCIPLINE` | The discipline to start with: a discipline of the chosen loadout, by its key. |
| `OPENHERO_HUD_SCALE` | The interface's scale, from 0.5 to 1.5, in place of the saved setting. |
| `OPENHERO_LANG` | The language of the game's text, such as `en-us`, which is the default. |
| `OPENHERO_NO_VSYNC=1` | Turns vertical sync off. |
| `OPENHERO_HITCHES`, `OPENHERO_RENDER_STATS`, `OPENHERO_FPS_LOG` | `1` logs systems slower than 12 ms, `1` logs what the GPU passes draw every 5 seconds, and any value logs the frame rate. |

**Characters, items and play**

| Variable | What it sets |
|---|---|
| `OPENHERO_TOON` | The id of the saved character to play. Character select sets it. |
| `OPENHERO_CREATE=1` | Opens OpenHero's own character creator after the area loads. The same as `--create`. |
| `OPENHERO_CHARCREATE=1` | Opens the character creator that looks like SWTOR's at the start. |
| `OPENHERO_FEMALE` | `1` plays a female character and `0` a male one. Without it, the saved look decides. |
| `OPENHERO_LOOK` | A saved look file that the stand-in wears over `OPENHERO_APPEARANCE`. It is read again when it changes. |
| `OPENHERO_GIVE_ITEMS` | Item records or `0x` ids, with commas between. They go in the bag of a character that has nothing saved. |
| `OPENHERO_AUTOPLAY=1` | A simple AI plays the character, in place of the saved setting. |
| `OPENHERO_LOOT_TEST=1` | Every kill drops loot. |
| `OPENHERO_SMART_LOOT=0` | Loot no longer favours items the character can use. |
| `OPENHERO_DISABLE_DURABILITY=1` | Gear does not wear out. |
| `OPENHERO_EVENTS` | The world events to turn on: their tags with commas between, or `all`. None is on by default. |
| `OPENHERO_CLIPS_32BIT` | A folder of clips from the old 32-bit game, for clips that cannot be read from the install. |
| `OPENHERO_STOW=0` | Weapons stay in the hand outside combat. |
| `OPENHERO_WEAPON_TURN`, `OPENHERO_GUN_TURN` | Turns the weapon in the hand by `x y z` degrees, to check how it is held. |
| `OPENHERO_PROFILE` | A saved interface layout (a GUI profile `.xml`) to use. `tor ui --profile` reads it too. |
| `OPENHERO_MUSIC=0` | Turns the music off. |
| `OPENHERO_MUSIC_VOLUME` | The music's volume, in place of the one in `music.txt`. |

### Test runs and screenshots

| Variable | What it sets |
|---|---|
| `OPENHERO_CMDS` | Console commands to run, as text. The same as `--cmds <script>`. |
| `OPENHERO_RUN_DIR` | The folder those commands write screenshots and dumps in (default: the current folder). The same as `--run-dir <path>`. |
| `OPENHERO_SHOT_FRAME` | The frame `OPENHERO_SHOT` takes its picture on (default 420). |
| `OPENHERO_SHOT_SEQ`, `OPENHERO_SHOT_STEP` | Take this many pictures, and leave this many frames between them. |
| `OPENHERO_SHOT_CAMERA` | Puts the camera at `x y z` looking at `tx ty tz`: six numbers. |
| `OPENHERO_SHOT_FACE` | Films the player's face from `<metres>[,<height>]`. |
| `OPENHERO_SHOT_ORBIT` | Films the player from `<degrees>,<metres>,<height>`. |
| `OPENHERO_SHOT_COMBAT=1` | The player has the weapon drawn. |
| `OPENHERO_SHOT_SLOT` | Uses the ability in this quickbar slot instead of the rotation. |
| `OPENHERO_TALK_TO` | The spawner of an NPC to talk to. `OPENHERO_TALK_PICKS=1,2` chooses the replies, one step every 90 frames. With `OPENHERO_TALK_WAIT=1` the lines play at their own pace instead. |
| `OPENHERO_STORY_SHOTS` | A folder for pictures taken as a story starts. `OPENHERO_STORY_SHOT_TIMES` lists the times, in seconds, and `OPENHERO_STORY_CLOSE_AT` closes the program at a time. |
| `OPENHERO_CHARSELECT_SHOT` | A PNG path for a picture of character select. The program then quits. |
| `OPENHERO_CHARSELECT_SCRIPT` | Steps to play on character select, with `;` between, such as `ready;wait 60;shot a.png;quit`. |
| `OPENHERO_CHARSELECT_TOON` | The id of the character that is chosen on character select. |
| `OPENHERO_CHARSELECT_YAW`, `OPENHERO_CHARSELECT_STEP` | Turns the character on character select by degrees, or moves it by metres. |
| `OPENHERO_CCS_SCRIPT` | Steps to play in the character creator that looks like SWTOR's. |
| `OPENHERO_CCS_TURN_SIGN=-1` | Turns the character the other way when it is dragged there. |
| `OPENHERO_CREATOR_MOVES` | Moves to make in OpenHero's own creator, such as `2down,3right,select`. |
| `OPENHERO_LOGOUT_AFTER` | Goes back to character select after this many seconds. |
| `OPENHERO_AREA_CYCLE` | Area ids to travel through, as `<area>,<area>;<seconds>` (8 seconds each by default). `OPENHERO_AREA_CYCLE_TIMES` sets how many times. |
| `OPENHERO_FOE_ANCHOR` | Part of the name of a spawner. The practice foes stand by it. |
| `OPENHERO_FACE_LINE` | `<conversation> <node>`: a line whose face animation the stand-in plays. |
| `OPENHERO_GESTURE_PLAYBACK` | Settings for a gesture's playback, such as `speed=0.5;rotation=20;`. |
| `OPENHERO_SCRIPT_ROLL` | A number from 0 to 1 that scripts get in place of a random one. |
| `OPENHERO_PLAYER_RUN=1` | Treats a scripted run as a player's, so the crash checks and dialogs are on. |
| `OPENHERO_SOFTWARE_RENDERER=1` | Lets the program run on a graphics driver that draws on the CPU. |

### Logging and tracing

Where the table names no value, any value turns the log on.

| Variable | What it logs |
|---|---|
| `OPENHERO_COMBAT_LOG=1` | Combat, in SWTOR's log format, in a file in `CombatLogs` in the current folder. |
| `OPENHERO_FRAME_LOG` | A file path: how long every frame took, and a summary. |
| `OPENHERO_GPU_TIMES=1` | The GPU time of each pass, in the console's dumps. |
| `OPENHERO_CONSOLE_DIAGNOSTICS=1` | More measurements for the console. |
| `OPENHERO_AMBIGUITY=1` | Pairs of systems that have no order. |
| `OPENHERO_ANIM_STATS=1` | How many bodies are animated and how long it takes. |
| `OPENHERO_AREA_SWITCH_DEBUG=1` | What an area adds to the world, by kind. |
| `OPENHERO_CAST_DEBUG` | A spawner: where its body stands, once a second. |
| `OPENHERO_POSE_LOG=1` | The poses bodies take. |
| `OPENHERO_HEIGHT_LOG` | How high the heads of a conversation's actors are, four times a second. |
| `OPENHERO_WALK_LOG` | The player's walking. |
| `OPENHERO_PHASE_LOG` | Part of an NPC record: when it is shown and hidden. |
| `OPENHERO_NOTE_LOG=1` | The map notes of the missions the player has. |
| `OPENHERO_FX_LOG` | The effects that play. |
| `OPENHERO_LAMP_LOG`, `OPENHERO_LIGHT_LOG`, `OPENHERO_ROOM_LOG` | Lamps, lights, and the room the player is in. |
| `OPENHERO_LUT_TRACE` | The colour grading table in use. |
| `OPENHERO_MAT_DEBUG` | Part of a material's path: what is read from it. |
| `OPENHERO_LOOK_TIMING`, `OPENHERO_LOOK_TRACE` | How long looks take to build, and how. |
| `OPENHERO_PREVIEW_STATS` | How often the character sheet's preview is drawn, every 5 seconds. |
| `OPENHERO_UI_SOUND_LOG=1` | The interface sounds that are asked for. |
| `OPENHERO_FLASH_CALLS` | Text: the interface movies' calls whose name holds it. Empty means every call. |
| `OPENHERO_FLASH_TRACE` | What the interface movies' own `trace` prints. |
| `OPENHERO_HUD_PROBE` | ActionScript values to print each second, as `path\|name;path\|name`. |
| `OPENHERO_IMG_DEBUG` | The pictures the interface reads ahead. |
| `OPENHERO_CHARSELECT_DEBUG`, `OPENHERO_CCS_DEBUG` | What character select and the character creator do. |
| `OPENHERO_STALL_PROBE` | Windows only. A file path: what the threads did during a long frame. `OPENHERO_STALL_MS` sets how long a frame is long (default 60), and `OPENHERO_STALL_THREAD` names threads, with `;` between. |
| `OPENHERO_ALLOC_PROBE` | Windows only. A file path: the places in the code that hold the most memory, every 10 seconds. |

### Graphics and performance experiments

| Variable | What it sets |
|---|---|
| `OPENHERO_AMBIENT_LIGHT`, `OPENHERO_RAMP_LIGHT`, `OPENHERO_BLOOM`, `OPENHERO_LUT` | Multipliers on the ambient light, the light ramps, bloom and colour grading. The default is 1. |
| `OPENHERO_NO_GRADE` | Any value turns colour grading off. |
| `OPENHERO_LAMP_REACH` | How far from the camera lamps are lit, in metres (default 60). `0` or `off` removes the limit. |
| `OPENHERO_HIDE_MODELS` | Words with commas between: placed models whose path holds one are left out. |
| `OPENHERO_BINDLESS=0` | Turns bindless textures off. |
| `OPENHERO_DEPTH_PREPASS=0` | Turns the depth prepass off, unless DLSS or ambient occlusion needs it. |
| `OPENHERO_NO_MIPS=1` | Makes no smaller versions of textures. |
| `OPENHERO_NPC_ANIM_DISTANCE` | How far away NPCs are animated, in metres (default 80). `0` or `off` removes the limit. |
| `OPENHERO_NPC_CLOTH_SIM=0`, `OPENHERO_CONV_CLOTH_SIM=0` | Turn off cloth physics for NPCs, or during conversations. |
| `OPENHERO_NPC_LOOKS=0` | NPCs are not dressed. |
| `OPENHERO_LOOKS=0` | Looks are not read ahead of time. |
| `OPENHERO_ARRIVAL_DRESS_MS` | How long, in milliseconds a frame, NPCs are dressed as an area opens (default 15). |
| `OPENHERO_DECODE_BUDGET` | How many props' textures are decoded in a frame (default 32). `0` or `off` removes the limit. |
| `OPENHERO_UPLOAD_STAGING=0` | Sends everything to the graphics card at once instead of over several frames. |
| `OPENHERO_UPLOAD_MB`, `OPENHERO_UPLOAD_IMAGE_MB`, `OPENHERO_UPLOAD_MESHES` | The most sent in a frame: megabytes of meshes (24), megabytes of images (8) and number of meshes (300). |
| `OPENHERO_VRAM_BUDGET_MB` | How much graphics memory textures may use before the program starts to save memory, in megabytes (default 1024). |
| `OPENHERO_HUD_QUALITY` | How finely the interface's movies are drawn: `low`, `medium`, `high` or `best`. The default is `high`, which the program lowers by itself when it is slow. |
| `OPENHERO_FLASH_CPU_READBACK=1` | Copies the interface's picture through main memory instead of sharing it on the graphics card. |

### The look tool and `tor`

| Variable | What it sets |
|---|---|
| `OPENHERO_NPC` | The `npp.…` record the look tool starts with. |
| `OPENHERO_LOOK_WAYLAND=1` | The look tool uses Wayland instead of X11. |
| `OPENHERO_MODS_DIR` | The folder of SWTOR Mod Manager's mods, for the look tool. |
| `OPENHERO_PARTS` | Any value: the look tool prints the parts of what it draws. |
| `OPENHERO_GL_TRACE` | Any value: the look tool prints its OpenGL calls. |
| `OPENHERO_UI` | The table `tor ui --check` reads instead of `data/ui/pictures.txt`. |

## Command flags

These are the flags `openhero` itself reads:

| Flag | What it does |
|---|---|
| `--launcher` | Opens the [launcher](PLAYER-GUIDE.md#launcher). |
| `--setup` | Opens the setup screen, where the SWTOR folder is chosen. |
| `--reset-display` | Starts with the default window settings. |
| `--create` | Opens OpenHero's own character creator after the area loads. |
| `--demo`, `--demo-ship`, `--preset <path>` | [Demos](#demos). |
| `--control-socket <path>` | The same as `OPENHERO_CONTROL_SOCKET`. |
| `--cmds <script>`, `--run-dir <path>` | Run the console commands given as text, and choose the folder for their screenshots and dumps. |
