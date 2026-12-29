# Development

Building, testing, the `tor` command and the crate layout.

## Design documents

The [documentation index](README.md) lists every document and says which ones describe
the program as it is now, which are plans and which are dated records. Good places to start:

- [`DESIGN.md`](DESIGN.md): the design rules and the fifteen slices.
- [`GAMEPLAY.md`](GAMEPLAY.md): the rules behind combat and movement.
- [`REFERENCES.md`](REFERENCES.md): sources, and checks against real game files.
- [`DATA-STATUS.md`](DATA-STATUS.md): how much of the game's data OpenHero reads.

## Building

```bash
cargo run --release -p openhero
```

This builds and starts the game. The programs are:

| Package | Program | What it is |
|---|---|---|
| `openhero` | `openhero` | The game. |
| `openhero-launcher` | `openhero-launcher` | The [launcher](PLAYER-GUIDE.md#launcher). |
| `cli` | `tor` | [Tools](#the-tor-command) that read the install without a window. |
| `looktool` | `openhero-look` | Picks an NPC's look and saves it as a mod. |

`OPENHERO_GAME_DIR` names the install when it is not in the usual Steam folder:

```bash
OPENHERO_GAME_DIR="/path/to/the/game" cargo run -p cli -- check
```

The toolchain is pinned by `rust-toolchain.toml` (1.98.1 with rustfmt and
clippy); rustup installs it on the first build.

On Linux the build needs a few system libraries. On Debian and Ubuntu these are the
ones CI installs:

```bash
sudo apt-get install -y pkg-config libwayland-dev libxkbcommon-dev libudev-dev libasound2-dev clang libvulkan-dev
```

On Linux the viewer also needs NVIDIA's DLSS SDK 310.5.3 to build.
`scripts/fetch-dlss-sdk.sh` downloads it to `../SDKs/DLSS-310.5.3` beside the
checkout, where `.cargo/config.toml` looks for it, and copies the DLSS library
beside the built program. The Windows build leaves DLSS out.

While working on the viewer, `scripts/viewer-quick.sh` builds it in the
kjk-dev container with incremental compilation turned on for the program's
own crates only. A small change to the viewer then rebuilds in seconds instead
of about 20 to 24 seconds. Every other crate, Bevy included, is
compiled exactly as in a normal release build, so an existing `target-box`
folder is reused without recompiling anything else. The viewer it builds runs
a little slower than a normal release build, so the release folder is still
built with `cargo build --release`. Published builds use
`cargo build --profile dist`, which also optimises across crates, takes much
longer to link, and writes to `target/dist`. `scripts/test-quick.sh` runs tests
the same way, for example `scripts/test-quick.sh -p sim --lib`.

Before a push, run what CI runs. The tests build their own fixtures, so they need
no game files. Tests that need an install or a graphics card are marked ignored:

```bash
cargo fmt --check
```

```bash
cargo clippy --workspace --all-targets --locked -- -D warnings
```

```bash
cargo test --workspace --locked --no-fail-fast
```

`scripts/ci-local.sh` runs a shorter version for a machine without a window. It
never runs the tests of `openhero`, `viewer`, `viewer_lighting`, `viewer_music`,
`viewer_bodies`, `viewer_talk`, `viewer_hud`, `console` and `looktool`. Clippy
skips those crates too when the window and audio libraries are not installed,
and the script says so.

`scripts/windows-build.sh` cross-compiles Windows builds locally.
`scripts/openhero-ctl.py` and `scripts/ui-usability-test.py` drive a running game
through its control socket. `scripts/sweep-target-box.py` removes old build files
from `target-box/release`.

`scripts/convert-saber-part.py` turns a 3D-print lightsaber part into a light,
textured model whose colours can be chosen in the game. It needs Blender's
Python module (`pip install bpy`).

## The `tor` command

`tor` reads the install without opening a window. It never changes it, and it
prints what it finds. `tor --help` prints every command with its arguments,
`tor <command> --help` prints one command's line, and `tor --version` prints the
version. A command line it does not understand prints the list on stderr and
exits with 2. Many commands take `--json`, for a script or for comparing two
patches. `--names <dict.txt>` gives a hash dictionary where a command needs file
names, because the archives keep only hashes.

**The install and its files**

| Command | What it does |
|---|---|
| `tor check` | Reads every archive's file table. Reports patches, unknown versions, format changes and addon problems. |
| `tor ls`, `tor hash`, `tor extract` | Lists files, hashes a path, and copies one file out for looking at by hand. |
| `tor scan`, `tor grep` | Runs the format readers on every kind of file, and finds the files that hold a text. |
| `tor gom`, `tor scpt`, `tor str` | Prints game objects, compiled scripts and strings. |
| `tor addon` | Lists addons and turns them on or off ([Addons](MODS.md)). |

**Areas**

| Command | What it does |
|---|---|
| `tor areas` | Lists the areas the install holds. `--levels` prints each area's level limit. |
| `tor area`, `tor terrain`, `tor water`, `tor envmats` | Reads an area's rooms and placements, height tiles, water and environment blends. |
| `tor lights`, `tor lamps` | Prints an area's lighting settings and its placed lamps. `tor lights --areas` sweeps every named area. |
| `tor materials` | Lists the materials and maps an area needs, which are missing, and what they cost. `--budget` projects a run inside that many Mtexels. |
| `tor occlusion` | Shows what one view hides behind the boxes of large props, and which structure hides it. `--sweep` turns all the way round and marks pairs that look wrong. |
| `tor spawners`, `tor arena`, `tor coverage` | Lists spawners with their records, the enemies near the arrival point, and which spawners have a head, a conversation and a voice. |
| `tor walk` | Walks the player's capsule from the arrival point, to check collision. |

**Characters and animation**

| Command | What it does |
|---|---|
| `tor outfit` | Assembles a record's whole look and names every slot that does not resolve. |
| `tor creator` | Prints what the character creator offers each body type and species. |
| `tor face`, `tor skin`, `tor cloth` | Checks a head's face bones, how a head maps onto the body, and the hair or skirt bones. `tor face` also reads loose files without an install. |
| `tor clip`, `tor clips`, `tor motions` | Measures one clip, lists which clip plays each role, and lists the animations that abilities name. |
| `tor palette`, `tor dds` | Prints a recolourable material's palette, and a texture's format. |
| `tor companions`, `tor companion` | Lists companions, simulates one in a fight, and prints one's equipment. |
| `tor saber` | Lists lightsaber parts and gives a character a built hilt ([SABERS.md](SABERS.md)). |

**Combat**

| Command | What it does |
|---|---|
| `tor ability` | Prints an ability's cooldown, costs, range and damage. `--actions` prints every effect action. |
| `tor loadout` | Prints the abilities a class or an NPC fights with. |
| `tor combat` | Prints the standard damage and healing tables. With an ability, it prints the range at its level for every table key, so a tooltip can settle which key the game reads. |
| `tor plays` | Prints what an ability's effect scripts make the caster and the target play. |
| `tor faction-trace` | Runs the faction combat checks on the real archives. |

**Missions and conversations**

| Command | What it does |
|---|---|
| `tor quest <mission>` | Prints a mission's steps and tasks. `--walk` takes the mission and applies kills in turn. |
| `tor quest --list`, `tor quest --tick` | Finds missions by name, and lists the tasks that a record advances. |
| `tor quest --check` | Says for each mission task whether it can be finished, and why not. |
| `tor planet <name>` | Reports on one planet's missions, conversations, characters, objects and scripts. |
| `tor diff <old.json> <new.json>` | Compares two saved reports of `tor quest --check` or `tor planet`. |
| `tor cnv`, `tor story` | Prints a conversation's structure, and a class story's missions in order. |
| `tor phase-trace` | Runs the phasing checks on the real archives. |

**The interface**

| Command | What it does |
|---|---|
| `tor ui`, `tor gfx` | Reads the interface's pictures and its Scaleform movies. |

**Everything at once.** `tor probe [<area id>]` runs a session's headless checks:
the area, its lighting and materials, an occlusion sweep, the walk, its spawners
and palette, and the preset's conversation, head, look and clips. It writes each
report to one folder, `tor-artifacts/demo` by default, beside an `index.json`
that names every file and its status.

### Checking one thing in the viewer

The viewer can start on one area, conversation or look. Every variable is in
[Configuration](CONFIGURATION.md#environment-variables).

- `OPENHERO_AREA=<area id>` builds an area and starts the player at its first
  arrival path.
- `OPENHERO_CNV=<conversation name or id>` plays a conversation from where the
  saved quest progress puts it. `OPENHERO_QUEST_STEP=<n>` puts its quests at step n.
- `OPENHERO_APPEARANCE=<npc. or npp. name>` dresses a stand-in with an NPC's look.
  `cargo run -p viewer --example appearance_probe -- <name>` prints what the look
  resolves to. The name can be the last part of a record's name.

A saved quest log has one line per mission: `<mission id in hex> <step>`, with
`<task key>:<count>` for each task that ticked, or `done` for a finished mission.

By default the viewer hides what stands behind the occluder walls that the game's
level designers placed. `OPENHERO_OCCLUSION=boxes` uses the boxes of large props
instead, for comparison, and logs what it hides and what it costs.

## Layout

| crate | role |
|---|---|
| `tor_vfs` | finds the install, reads archives in place, the override folder, patch fingerprints |
| `fmt_swtor` | file formats parsed from bytes (materials, animations, lip sync, audio, scene marks, compiled scripts, FX curves) |
| `swtor_prep` | data-independent pieces: camera maths, a stats adapter and the dialogue wheel's layout |
| `input` | keyboard, mouse and gamepad to actions; gamepad bars by trigger chords; saved control schemes |
| `play` | intents, classic and action cameras, tab and reticle targeting, cover marking, weapon feel, ability wheel logic, hold-to-attack, one-button rotation |
| `sim` | the deterministic world: abilities, global cooldown, casts, cooldowns, resources, buffs, cover, the action style's switchable rules, companions, mission progress |
| `physics` | cloth and hair particles, and active ragdolls |
| `saber_parts` | player-built lightsaber hilts: the parts, saved designs, joining and materials ([SABERS.md](SABERS.md)) |
| `store` | the disk cache for derived files, such as converted movies |
| `tuning` | hot-reloaded text tuning files in `data/tuning` |
| `console` | the command queue that scripts drive the program with, GPU timing and video capture |
| `movie` | video and cinematic movie playback |
| `swtor_world` | the install's own world without a window: spawners, appearances, materials and palettes, areas, collision, terrain, occlusion and model math — shared by `tor` and the viewer |
| `swtor_combat_data` | combat data from the install: abilities, effects, classes, starting weapons, effect scripts and encounters |
| `swtor_story` | missions, conversations, cutscenes, companions, crafting, saves, travel, the galaxy map and world scripts |
| `swtor_physics` | cloth and the character animation driver, with ragdolls |
| `swtor_world_facade` | presents `swtor_world`, `swtor_combat_data` and `swtor_story` to the `openhero` program as one crate |
| `cli` | [the `tor` command](#the-tor-command) |
| `launcher` | the small `openhero-launcher` program, which opens the launcher window |
| `looktool` | standalone character appearance and garment inspection tool |
| `flash_hud` | runs the game's Scaleform interface movies in the vendored Ruffle: SWF conversion, GPU texture sharing, and floating nameplates |
| `viewer` | what the window is built from (Bevy): device names, sim space in Bevy's, models, materials, looks, the options screen, the tuning files |
| `viewer_lighting` | room lighting: a room's lighting profile as Bevy lights, eased between rooms, lamp shadows, the rim light and the sky scene |
| `viewer_music` | area music: zone playlists, cutscene music cues and the quieter music during a conversation |
| `viewer_bodies` | character bodies: dressing a unit from its appearance, idle and walking blends, aiming and head turns, cutscene gestures, lip sync, combat action clips, lightsaber blades, stowed weapons and dismemberment |
| `viewer_fx` | visual effects: effect graphs, particles, lightning, projectors, blaster bolts, and lightsaber marks, cuts and smears |
| `viewer_combat` | combat in the window: the player's and enemies' kits, loot, target rings and the enemy spawner |
| `viewer_area` | areas: streaming, doors and exits, triggers, elevators, NPC population, grass and mission scripts |
| `viewer_talk` | conversations and cutscenes: opening a conversation, its lines and choices, voice audio, the cutscene stage, actors and camera, and putting everything back when it closes |
| `viewer_hud` | the HUD: the panels, the conversation wheel and the menus, drawn from one model each frame, and the UI scale for the window size |
| `openhero_state` | the shared state that `viewer_area`, `viewer_combat` and `openhero` all use |
| `openhero` | the `openhero` program: puts `viewer` and its plugin crates together, reads input, runs the sim, moves the camera, builds areas and the HUD's model, and orders the systems of every crate |
