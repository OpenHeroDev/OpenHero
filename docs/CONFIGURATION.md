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
view distance, ground clutter, grass and the colour-blind filter. Every
option applies at once except Texture Anisotropy, which applies to textures
loaded after the change. Smooth Shadow Edges blurs the edges of the sun's
shadows evenly and is on by default. SWTOR's own filter leaves grain there, and
turning the option off brings that look back. The distances and amounts behind each choice are
OpenHero's own, because the game's numbers are not known.

The first time character select opens, a window asks which look and which combat
style you want. **Retail** turns on Rounded Lightsaber Blades and Rounded Blaster
Bolts. It turns off Bending Grass, Cuttable Grass, Shoreline Foam, More Effect
Lights, Blaster Bolt Lights, Lightsaber Smear, the lightsaber marks, Blaster Marks,
Blaster Hit Jolts and Dismemberment. **Enhanced** turns on all twelve of these
options, and it can lower the frame rate. A player who already has a `gameplay.txt`
can also choose "Keep my current effects". The combat style is Classic, Tactical or
Action, and `style.txt` saves it. The window changes no other option. It comes back
at every start until you answer. `gameplay.txt` then saves the line `look_choice 1`.
If you delete that line while the game is closed, the window opens again at the next
start.

Each combat style can have an interface preset of its own. The choices are on the
Interface page of the Addons tab. `interface_preset_styles.txt` in the settings folder
saves them, and every line has the style, the word `preset` and the name of the preset,
such as `action preset My Interface 2`. A style without a line uses the shared preset,
whose name is in `interface_preset.txt`. Lines with the word `scale` keep the HUD scale
that you last had with the preset of a style, or with the shared preset. The name of a
preset that is missing stays in the file, and the style uses its default until the
preset is back.

OpenHero also has the options below, which SWTOR does not have. The lightsaber
options, the dismemberment options and Blaster Marks are on the Lightsabers &
Blasters page of the Addons tab, and so are Blaster Hit Jolts and Rounded Blaster
Bolts. The damage options are on its Combat page. Bending Grass, Cuttable Grass, Shoreline Foam, More
Effect Lights, Blaster Bolt Lights, Hide Open Phase Walls and Show Loot Beams are on its Visual
Effects page. The upscaling options and Dynamic Resolution are on the Graphics page:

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
- **Bending Grass** makes terrain grass lean away from characters near it. The
  grass straightens after they pass. It has no effect while Ground Clutter is off,
  because no grass is drawn then. It is off by default, and the quality presets do
  not change it. `gameplay.txt` saves it as `bending_grass`, which is 0 or 1.
  SWTOR does not have this option.
- **Cuttable Grass** lets lightsabers cut terrain grass. Every swing of a lit
  lightsaber within 40 m of the camera cuts the grass where the blade passes. The
  cut has the tilt of the swing, up to 45 degrees. A swing that goes almost
  straight down cuts the grass level. The edge is slightly ragged, and clippings
  fly off. The grass stays short for 45 seconds and then grows back over 20
  seconds, some of it sooner than the rest. Bushes, flowers and other
  plants that are separate models stay whole. A cut is forgotten when the camera
  is more than about 50 m away. The option has no effect while Ground Clutter is
  off. It is off by default, and the quality presets do not change it.
  `gameplay.txt` saves it as `cuttable_grass`, which is 0 or 1. SWTOR does not
  have this option.
- **Shoreline Foam** draws a thin, pale line of foam along the edge of the water,
  where it meets land, objects and characters. Lava and water that never moves
  have no foam. The foam needs the depth prepass, which the lowest shadow quality
  can leave out. The option turns it on there, which costs some frame time and also
  softens the edges of water and particles. `OPENHERO_DEPTH_PREPASS=0` can
  therefore hide the foam. The option is off by default, and the quality presets do not change it.
  `gameplay.txt` saves it as `shoreline_foam`, which is 0 or 1. SWTOR does not
  have this option.
- **More Effect Lights** lets up to 24 effect lights light their surroundings at
  once. Effect lights are the lights of effects such as lightsabers and
  explosions. While the option is off, the limit is 10. It is off by default, and
  the quality presets do not change it. `gameplay.txt` saves it as
  `more_effect_lights`, which is 0 or 1. SWTOR does not have this option.
- **Blaster Bolt Lights** gives each visible blaster bolt a small light in its own
  colour. Bolt lights count towards the effect light limit, which More Effect
  Lights raises. The lights of lightsabers and abilities go first when there are
  more lights than the limit allows. It is off by default, and the quality presets
  do not change it. `gameplay.txt` saves it as `bolt_lights`, which is 0 or 1.
  SWTOR does not have this option.
- **Lightsaber Marks** turns the marks on walls and floors and the cuts on
  characters on or off. It is on by default. Marks and cuts disappear after
  10 seconds. A blade makes a quiet sound while it burns a wall or the floor,
  and a sound when it cuts somebody it only passes through. They are OpenHero's own. SWTOR's slash marks are not drawn yet
  ([note](LIGHTSABER-SLASH-MARKS.md)).
- **Blaster Marks** burns a mark into whatever a blaster bolt hits: a character, a
  wall, the floor or an object. It is on by default. The mark is a small charred hole with a molten orange ring. The
  ring cools in 3 seconds, and the mark disappears after 10 seconds. A bolt that
  misses, or that the target blocks, deflects, dodges or resists, leaves no mark on the
  target. It marks the wall or the floor if it reaches one. One body holds at most 12
  marks, all bodies together hold at most 64, and walls, floors and objects together
  hold another 64. The quality
  presets do not change this option. `gameplay.txt` saves it as `blaster_marks`,
  which is 0 or 1. The marks are OpenHero's own
  ([note](LIGHTSABER-SLASH-MARKS.md#openheros-blaster-marks)).
- **Lightsaber Smear** draws a white fan of light with a rim in the blade's
  colour behind a lightsaber that is swung fast. It is off by default. The
  fan covers the last 1/48 of a second of the swing, which is how long a film
  camera's shutter is open for one frame. The coloured trails that SWTOR's
  basic lightsaber attacks leave are not drawn while it is on, because the two
  would overlap.
- **Rounded Lightsaber Blades** draws each lightsaber blade as a round beam. It
  is on by default. SWTOR draws a blade as several flat planes that cross, so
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

- **Blaster Hit Jolts** makes a blaster bolt jolt the part of the body it hits.
  It is off by default. One bolt turns that part by up to 8.4 degrees, and several
  bolts together turn it by up to 16.8 degrees. Each jolt is over after 0.3
  seconds. A bolt that the target dodges, deflects or blocks causes no jolt. The
  option changes only how the hit looks. `gameplay.txt` saves it as `bolt_jolts`,
  which is 0 or 1.

- **Show Loot Beams** shows a beam of light over each body and chest that holds
  loot. It is on by default, as in SWTOR. When it is off, you can still take the
  loot. The option is on the Visual Effects page of the Addons tab. `gameplay.txt`
  saves it as `loot_beams`, which is 0 or 1.

- **Enable Floating Combat Text** shows the numbers for damage and healing over
  characters. It is on by default. **Floating Combat Text Scale** sets their size
  from 0.5 to 2, and the default is 1. Both are on the User Interface page of the
  Game tab. `gameplay.txt` saves them as `flytext`, which is 0 or 1, and
  `flytext_scale`.

- **Highlight Reply Text** turns the words of the selected reply in a
  conversation gold. It is off by default. The lit piece of the reply wheel always
  shows which reply is selected, with and without this option. The option is on
  the User Interface page of the Game tab. `gameplay.txt` saves it as
  `reply_highlight`, which is 0 or 1.

- **Light and Dark Side Signs** shows the sign of the light or the dark side in
  front of each reply that gives points for that side. The middle of the reply
  wheel shows the sign of the selected reply. It is on by default. The option is
  on the User Interface page of the Game tab. `gameplay.txt` saves it as
  `reply_signs`, which is 0 or 1.

- **Rounded Blaster Bolts** draws each blaster bolt as a round beam. It is on by
  default. SWTOR's standard bolt is one flat strip that spins around its own
  length. OpenHero has a simple bolt of its own, which always faces the camera. It
  flies only when an attack shows none of SWTOR's shots, and it is neon pink for
  now, so that such attacks are easy to find.
  With the option on, SWTOR's strip faces the camera too, and OpenHero's bolt
  shows a round end when it flies toward the camera. `gameplay.txt` saves it as
  `round_bolts`, which is 0 or 1.
- **Your Weapon Damage** sets how much damage the player's weapon attacks deal,
  from 50% to 500% of the normal amount. The default is 100%. `gameplay.txt`
  saves it as `weapon_damage`.
- **Your Force and Tech Damage** does the same for the player's Force and tech
  attacks. `gameplay.txt` saves it as `power_damage`. Neither slider changes the
  damage of companions.
- **Damage From Enemies** does the same for every attack of an enemy on the
  player or the player's companions. `gameplay.txt` saves it as `enemy_damage`.
  It does not change damage from falls or harmful areas.

## Gamepad menu settings

The Gamepad page of the Addons tab sets how menus and windows work with a
gamepad. SWTOR does not have these options. `gameplay.txt` saves them under the
names in this table. A number outside the range is moved to the nearest end of the
range. A value that OpenHero cannot read is ignored, and the default is used.

| Option | Name in `gameplay.txt` | Values | Default |
|---|---|---|---|
| Use Windows With the Gamepad | `gamepad_menu_focus` | 0 or 1 | 1 |
| Swap A and B | `gamepad_menu_swap_a_b` | 0 or 1 | 0 |
| Repeat Delay | `gamepad_menu_repeat_delay` | 0.1 to 1 seconds | 0.3 |
| Repeat Speed | `gamepad_menu_repeat_speed` | 2 to 30 steps per second | 10 |
| Free Pointer Speed | `gamepad_menu_pointer_speed` | 0.2 to 2 screen heights per second | 0.8 |
| Button Symbols | `gamepad_menu_symbols` | `automatic`, `xbox`, `playstation`, `nintendo` or `steam_deck` | `automatic` |
| Show Hint Bar | `gamepad_menu_hints` | 0 or 1 | 1 |
| Window Ring | `gamepad_menu_ring` | `stay_open` or `hold_and_release` | `stay_open` |

While Use Windows With the Gamepad is off, the gamepad keeps controlling the
character when a window opens, and the ring of windows does not open. The Escape
menu, Preferences, the defeat window,
character select and the character creator still work with a gamepad. A player
without a mouse can therefore turn the option on again. Swap A and B takes effect
as soon as neither of the two buttons is down.

With `automatic`, the button symbols follow the gamepad that was used last. Steam
puts a gamepad of its own in place of the player's. It writes what the real one is
into a text file and names that file in the variable `SteamVirtualGamepadInfo`.
OpenHero reads the file again within three seconds of a change. Valve does not
document this file. Without it, OpenHero shows Steam Deck symbols on a Steam Deck
and Xbox symbols everywhere else.

Window Ring sets what the ring of windows does when the player lets go of the
button that opened it.

- With Stay Open, letting go opens the window that the player points at. If the
  player points at none, the ring stays on the screen, and A opens a window.
- With Hold and Release, letting go always closes the ring. It opens the window that
  the player points at. It opens nothing if the player went back to the middle.

With Hold and Release, a window stays chosen for 0.25 seconds after the player's
thumb leaves the stick and the stick springs back. The player can therefore let go
of the stick and the button together. If the thumb brings the stick back to the
middle, the choice ends at once. On the D-pad, the direction opposite to the chosen
window goes back to the middle.

## OpenHero's own options screen

With the game's interface turned off (`OPENHERO_FLASH_HUD=0`), Esc opens
OpenHero's own options screen instead of the game's Escape menu.

## Default settings

The settings every run starts with are in `data/defaults.txt`. They read
NPC records as a Jedi Knight sees them, put the quests a conversation
checks at step 1, show each line's text and speaker, and dress the player in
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
"Map Picker" in the Debug group of the game's menu bar, or from the Preferences
window. The program
also opens on it when character select is turned off:

```bash
OPENHERO_CHARSELECT=0 ./openhero
```

The cursor starts on the first row. The arrow keys, PageUp, PageDown, Home and
End move it, and Enter loads the map under the cursor. Esc quits. The map
loads in the same window. A loading screen with the area's name comes up
first, and it stays until the area has been built and drawn, so the window
never shows a half-built scene. Nothing from the install is read until a map
is picked, and the fight simulation does not run while the list is open.

Runtime area switching is now implemented through area doors, area exits,
elevator panels, the galaxy map and the front end, so players can travel between areas without
restarting the viewer.

Typing part of an area's name narrows the list to the areas whose name holds
it, ignoring case. Backspace erases a letter, and Esc clears the whole filter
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
  rebuild. `ACTION-CAMERA-DESIGN.md` lists them, and the names under which
  `gameplay.txt` saves their switches.
- `animation.txt` holds the timings of cutscene gestures and how far the
  player's chest turns to aim.
- `talk.txt` holds how long a line without voice-over stays up and how near
  the player must be to start a conversation.
- `music.txt` holds the music volume, how much quieter it plays during a
  conversation, and how long it takes to fade.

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

## Controlling the running program

`scripts/openhero-ctl.py` controls a game that was started with
`OPENHERO_CONTROL_SOCKET=<path>`. These commands use the menus as a gamepad does:

| Command | What it does |
|---|---|
| `pad-press <button> [--hold-ms <time>]` | Presses a button and lets it go, at once or after the given time. The longest time is 25,000 milliseconds. |
| `pad-down <button>` | Presses a button and keeps it down. |
| `pad-up <button>` | Lets a button go. |
| `pad-stick <left or right> <x> <y> [--hold-ms <time>]` | Tilts a stick. Both numbers go from -1 to 1, and a positive `y` is up. With a time, the stick goes back to the centre afterwards. Without one, it stays tilted until the next `pad-stick`. |
| `menu-focus` | Prints the state of the menus as JSON. |

The buttons are `a`, `b`, `x`, `y`, `lb`, `rb`, `lt`, `rt`, `select`, `start`, `ls`,
`rs`, `up`, `down`, `left` and `right`. The first of these commands adds a made-up
gamepad to the game, so no real one has to be connected. Each command answers
after the windows have reacted. The first press after the mouse was used only shows
the focus.

`menu-focus` gives these values. All places are in physical pixels.

- `device` is `gamepad` or `mouse`, whichever was used last.
- `has_pad` says whether the menus have the gamepad.
- `shown` says whether the focus marker shows.
- `waits_for_start` says whether combat took the gamepad from an open window. Start
  gives it back.
- `focus` holds the window and the target with the focus, and the target's `rect`.
- `windows` lists the open windows, the highest first.
- `top` names the highest window that takes the focus, and `targets` lists its parts.

`press <action>` also opens windows. Its names for them are `map`, `inventory`,
`character_sheet`, `abilities`, `mission_log`, `companions`, `mail`, `codex`,
`collections`, `crew_skills`, `preferences` and `window_ring`.

## Environment variables

Every run-time setting has an environment variable, so a check or a demo is
one command. The area, conversation, class, clips, names, appearance,
skeleton and occlusion settings also have a key in a demo preset
(`data/demo/*.txt`, above); a variable the environment already sets wins over
the preset, so a one-off change stays a prefix away.

**The install, and where OpenHero keeps things**

| Variable | What it sets |
|---|---|
| `OPENHERO_GAME_DIR` | The install to read. Without it, the usual Steam folder is used. |
| `OPENHERO_BUILDS` | The folder for builds that the [launcher](PLAYER-GUIDE.md#launcher) downloads. The default is `builds` beside the settings folder. |
| `OPENHERO_OVERRIDE` | The override folder ([Addons](PLAYER-GUIDE.md#addons)). |
| `OPENHERO_SETTINGS` | OpenHero's settings folder: control schemes, `quests.txt`, a `motions.txt`. |
| `OPENHERO_CACHE` | Where the archives' file tables are cached. Defaults to the platform's cache folder. |
| `OPENHERO_NO_CACHE` | Set it (to any value) to skip that cache: every table is parsed and nothing is written. |
| `OPENHERO_NAMES` | A hash dictionary (one path a line) for naming files the install's hashes do not name. |
| `OPENHERO_AREAS` | The area list the picker shows, instead of `data/areas.txt` ([Choosing a map](#choosing-a-map)). |
| `OPENHERO_PICKER_CHOOSE` | For test runs. On the picker's 30th frame, the program types this text into the filter and loads the first row it leaves. |
| `OPENHERO_STANDARD_KEYS` | The `[verify]` attacker-key setting `tor combat` reads, instead of `data/combat/standard_keys.txt`. |
| `OPENHERO_MOTIONS` | The motion vocabulary file, instead of `motions.txt` in the settings folder. |

**The viewer**

| Variable | What it sets |
|---|---|
| `OPENHERO_DEMO=1` | The same as `--demo`. |
| `OPENHERO_DEMO_SHIP=1` | The same as `--demo-ship`. |
| `OPENHERO_PRESET` | The preset file to read, instead of the named demo's own. `tor probe` reads it too. |
| `OPENHERO_AREA` | An area id to assemble from the install. Without it the viewer opens on character select. |
| `OPENHERO_CHARSELECT` | Set it to `0` to skip character select and open on the area picker ([Choosing a map](#choosing-a-map)). |
| `OPENHERO_FLASH_HUD` | Enabled by default. The game's own HUD program runs over the view in place of the viewer's combat panels, with its movies and texture sheets read from the install. Set `OPENHERO_FLASH_HUD=0` to disable it. |
| `OPENHERO_FLASH_GALAXY_MAP` | Off by default. Set it to `1` to show SWTOR's own galaxy map movie instead of OpenHero's window, for comparison. |
| `OPENHERO_CNV` | A conversation to start. `OPENHERO_CNV_TEXT=1` shows its lines' text and speakers, and `OPENHERO_QUEST_STEP=<n>` puts the saved quests at step n first. |
| `OPENHERO_CLASS` | The class an NPC's records are read for (a Jedi Knight by default). |
| `OPENHERO_APPEARANCE` | An `npc.…` or `npp.…` record whose look the stand-in beside the mannequin wears. |
| `OPENHERO_LOADOUT` | The loadout to start with, in place of the saved one: `jedi_knight`, `trooper`, `sith_warrior`, `bounty_hunter`, `jedi_consular`, `smuggler`, `sith_inquisitor` or `agent`. |
| `OPENHERO_PRACTICE_FOES` | Set it to `1` to bring back the old practice foes when an area loads. |
| `OPENHERO_SPAWN` | Words of an enemy record: a test run places the first enemy whose record holds them all, 120 frames after start. `OPENHERO_SPAWN_EVERY=<frames>` places another every so many frames. |
| `OPENHERO_FOES` | Set it to `0` to load an area without the practice foes. |
| `OPENHERO_FOES_AT_START` | Set it to `1` and the practice foes wait beside the player rather than in the middle of a warzone. |
| `OPENHERO_CLOTH_PHYSICS` | `0` turns hair and cloth physics off, and `1` turns them on, in place of the saved setting. |
| `OPENHERO_PLAYER` | An `npc.…` or `npp.…` record the player wears in an area, skinned to its body type and playing that body type's idle, walk, run and backward clips. The options screen's Player model row switches to Kira Carsen, Vette, Doc or Scourge after the area loads. |
| `OPENHERO_CLIP`, `OPENHERO_IDLE_CLIP`, `OPENHERO_WALK_CLIP` | A `.jba` clip, or a `find:` name to search for, to play on the mannequin and the placeholder player. Without the idle and walk ones, `OPENHERO_CLIP` is used for both. A dressed player uses its own body type's clips instead. |
| `OPENHERO_SKELETON` | The skeleton the clips are played on, instead of the built-in one. |
| `OPENHERO_OCCLUSION=0` | Draws objects that are behind the occluder walls which the game's level designers placed. By default (unset or `1`) those objects are not drawn. `boxes` uses the boxes of large props instead of the walls, for comparison, and decodes a prop's textures when it first comes into view. |
| `OPENHERO_LIGHT_PROFILE` | The room lighting profile to light the area with, instead of the one belonging to the room the arrival point stands in. `tor lights <area id>` prints the profiles an area carries. |
| `OPENHERO_LIGHT_SCALE` | A multiplier on the lights a room's profile makes, so two runs can be compared without a build. |
| `OPENHERO_LAMP_LIGHT` | A multiplier on the lights an area places in its rooms, so their share of the light can be tried without a build. |
| `OPENHERO_LAMP_SHADOWS` | How many of the lamps near the camera cast shadows. `0` turns lamp shadows off, and `all` gives every casting lamp one. Without it, the shadow quality decides. Low has no lamp shadows, and Medium and High have no limit. |
| `OPENHERO_ENV_LIGHT` | A multiplier on the area's environment map, which lights and reflects in the room it belongs to. |
| `OPENHERO_MODEL` | A `.gr2` model (a path or a 16-hex hash) to show on a stand, checker-textured. |
| `OPENHERO_SHOT` | A PNG path: run a short scripted fight, save a screenshot and exit. `OPENHERO_SHOT_ACTION=1` uses the action style, `OPENHERO_SHOT_MENU=1` leaves the options screen open at the end, `OPENHERO_SHOT_WALK=1` holds the player walking away from the camera, `OPENHERO_SHOT_RUN=1` does the same with the sprint toggle on, `OPENHERO_SHOT_BACK=1` holds the player moving toward the camera for the backward clip, `OPENHERO_SHOT_STRAFE=1` walks out of the doorway and then strafes right, and `OPENHERO_SHOT_DIAGONAL=1` walks out and then moves forward and right at once. `OPENHERO_SHOT_JUMP=<frame>` makes the player jump on that frame. `OPENHERO_SHOT_KEYS="<forward> <turn> <strafe>"` holds the classic camera's steering keys, each from -1 to 1, so `"-1 0 0"` backpedals and `"1 1 0"` runs in a circle to the right. `OPENHERO_STEER_LOG=1` logs the facing, the camera yaw, the movement and the position every frame. `OPENHERO_AIM=<degrees>` forces the player's chest turn, for seeing the aim layer without a hostile target. |
| `OPENHERO_DRIVER` | Set it to `0` to turn the animation driver off. Bodies then play only their idle, walk, run and backward clips, as before the driver existed. |
| `OPENHERO_DRIVER_LOG` | Set it to `1` and each body that runs the animation driver prints its stance and the clips on its layers whenever they change. |
| `OPENHERO_PROP_BUDGET`, `OPENHERO_TERRAIN_DISTANCE` | Override the visible prop budget and terrain draw distance. |
| `OPENHERO_GRASS_DENSITY`, `OPENHERO_GRASS_DISTANCE` | Override terrain billboard grass density and streaming radius. |
| `OPENHERO_GRASS_SHADOWS=1` | Lets the scattered stones and other small ground models cast shadows. Grass blades never cast them. |
| `OPENHERO_GRASS_PREPASS=0` | Leaves grass out of the depth prepass, to compare. Every layer of grass is then lit. |
| `OPENHERO_FOLIAGE_PREPASS=0` | Leaves trees and bushes out of the depth prepass, to compare. Every layer of leaves is then lit. |
| `OPENHERO_SHADOW_CASTER_CULL=0` | Draws every shadow caster that Bevy finds for a cascade, also those whose shadow cannot be seen. Objects that are marked to cast no shadow from the sun, or none from lamps, are still left out. |
| `OPENHERO_LAMP_SHADOW_CACHE=0` | Draws the shadow maps of all lamps in every frame, to compare. Without it, a map stays as it is while nothing in the lamp's light moves. `OPENHERO_FPS_LOG` prints how many maps were drawn and how many were kept. |
| `OPENHERO_SPAWN_AT`, `OPENHERO_SPAWN_TURN`, `OPENHERO_TAXI` | Start at `x,y,z[,yaw]` (metres), an initial heading in degrees, or an area's taxi point. |
| `OPENHERO_NPC_STREAM_ALL`, `OPENHERO_NPC_STREAM_RADIUS`, `OPENHERO_SYNC_MATERIALS` | Opt-in NPC look streaming controls and synchronous material decode fallback. |
| `OPENHERO_DRAW_DISTANCE` | How far away placed props are drawn, in metres, in place of the View Distance setting. |
| `OPENHERO_SHADOW_CASCADES` | The number of sun shadow cascades, from 1 to 4, in place of the saved setting. |
| `OPENHERO_COLLECTIONS_UNLOCKED` | Every Collections item counts as collected by default. Set it to `0` to turn that off. |
| `OPENHERO_CONTROL_SOCKET` | A socket path that lets `scripts/openhero-ctl.py` inspect and control the running program ([commands for menus](#controlling-the-running-program)). |
| `OPENHERO_STORY` | Starts the game at the beginning of a class's story. The value is a class, such as `jedi_knight`. |
| `OPENHERO_GOD_MODE` | `1` turns god mode on, in place of the saved setting. |
| `OPENHERO_XP_RATE` | The experience multiplier, in place of the saved setting: `1x`, `2x` or `12x`, where `12x` is for class story missions. |
| `OPENHERO_SUBSCRIBER_XP` | `1` gives 20% more experience from level 20, as SWTOR gives subscribers; `0` turns it off. To keep it on, put `1` in `subscriber_xp.txt` in the settings folder. It multiplies with `OPENHERO_XP_RATE`. |
| `OPENHERO_SIM_POP` | How many simulated players an area has: `low`, `medium` or `high`, or `0` for none. |
| `OPENHERO_PERF_OVERLAY` | `1` shows the performance overlay and `0` hides it. |
| `OPENHERO_HUD_TEXT_SHAPES` | `1` draws the small text of SWTOR's own windows from its outlines, to compare. Without it, small letters are drawn from pictures that are sharp at every quality. |
| `OPENHERO_MOD_DEV` | Set it to `1` and changed mod menus load again while the program runs. |
| `OPENHERO_HUD_REDRAW_CAUSE` | `1` has the log name what the interface is redrawn for, every 15 seconds. Without it, the log does so once a minute at most, while the redraws are costly. |
| `OPENHERO_DISCIPLINE`, `OPENHERO_HUD_SCALE`, `OPENHERO_LANG`, `OPENHERO_NO_VSYNC` | Override discipline, HUD scale, localization language, and vsync. |
| `OPENHERO_HITCHES`, `OPENHERO_RENDER_STATS`, `OPENHERO_FPS_LOG` | Log slow systems (`> 12 ms`), GPU pass/draw stats, and per-frame FPS timings. |
