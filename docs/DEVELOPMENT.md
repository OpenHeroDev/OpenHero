# Development

Building, the `tor` command, the crate layout and the design documents.

## Design documents

[How combat and movement work](GAMEPLAY.md) explains the rules behind the game. The action style, cover spots and the ability wheel are described in [`ACTION-CAMERA-DESIGN.md`](ACTION-CAMERA-DESIGN.md). [`LIGHTSABER-SLASH-MARKS.md`](LIGHTSABER-SLASH-MARKS.md) compares SWTOR's marks on characters who are hit with OpenHero's own.

The design rules are in [`DESIGN.md`](DESIGN.md). Sources and checks against real game files are in [`REFERENCES.md`](REFERENCES.md). Ability data sources are in [`ABILITIES.md`](ABILITIES.md). The lighting and shader findings are in [`LIGHTING-AUDIT.md`](LIGHTING-AUDIT.md) and [`SHADERS-COMPLETE-SPEC.md`](SHADERS-COMPLETE-SPEC.md). The combat visual effects reference and parity audit are in [`COMBAT-VFX-REFERENCE.md`](COMBAT-VFX-REFERENCE.md) and [`FX-PARITY-AUDIT.md`](FX-PARITY-AUDIT.md). The Scaleform and ActionScript host interface specification is in [`SCALEFORM-INTERFACE-SPEC.md`](SCALEFORM-INTERFACE-SPEC.md). How the game's interface movies are built, drawn and run is explained in [`SCALEFORM-MOVIE-GUIDE.md`](SCALEFORM-MOVIE-GUIDE.md). Elevator panel behavior is specified in [`ELEVATOR-PANELS-SPEC.md`](ELEVATOR-PANELS-SPEC.md), and companion data is documented in [`COMPANIONS.md`](COMPANIONS.md). The galaxy map is described in [`GALAXY-MAP-SPEC.md`](GALAXY-MAP-SPEC.md), and custom menus in the game's interface are described in [`FLASH-MENU-INJECTION-REFERENCE.md`](FLASH-MENU-INJECTION-REFERENCE.md). The 22-crate performance audit is in [`OPTIMIZATION-AUDIT.md`](OPTIMIZATION-AUDIT.md), and all ten major runtime rewrites (`RW-01` through `RW-10`) are now complete.

## Building

```bash
cargo test
OPENHERO_GAME_DIR="/path/to/the/game" cargo run -p cli -- check
OPENHERO_GAME_DIR="/path/to/the/game" cargo run -p cli -- ls .stb --names hashes.txt
```

The toolchain is pinned by `rust-toolchain.toml` (1.98.1 with rustfmt and
clippy); rustup installs it on the first build.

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

`scripts/test-changed.py` runs every test that a change can have broken. It
finds the crates that changed and the crates that use them, compiles their
tests once, and runs them side by side. When `viewer_fx` is among them it also
runs the effect traces, which need the SWTOR install. It prints failures only
and writes the rest to `target-box/test-logs`. `--list` only says what it would
test. Use `--all` before a merge or a push.

Before a push, `scripts/ci-local.sh` runs what CI runs — formatting, clippy
with warnings denied, and every test — and leaves out the viewer's tests where
the window and audio libraries are not installed, saying so. `scripts/windows-build.sh`
cross-compiles Windows builds locally, and `scripts/openhero-ctl.py` /
`scripts/ui-usability-test.py` drive automated control-socket and UI checks.

`scripts/convert-saber-part.py` turns a 3D-print lightsaber part into a light,
textured model whose colours can be chosen in the game. It needs Blender's
Python module (`pip install bpy`).

## The `tor` command

`check` reads every archive's file table and reports patches, unknown
versions and mod problems. `ls` lists files (with names from a hash
dictionary, if you have one). `extract` copies one file out, for looking at
by hand only. `tor --help` prints every command with the shape of its
arguments on stdout, `tor <command> --help` just that command's line (both
anywhere after the command, and `-h` for either), and `tor --version` the
version the binary was built from; a command line it does not understand
prints the same list on stderr and exits 2.

An area from your install can be assembled in the viewer by its id:
`OPENHERO_AREA=<area id>`: models placed and turned, the player starting at
the area's first arrival path, with the practice arena left out (untextured).
Spawner anchors, including encounter-slot spawners and conversational
placeables, are linked to their conversations through the area's own spawner,
encounter, NPC and placeable records; a linked placeable gets a gold marker
at its anchor, and the Interact action talks to a linked anchor when you are
close enough. The prototype-name index is built once per area, not once per
spawner. `OPENHERO_CNV=<conversation name or id>` reports
where a conversation starts for your saved quest progress (`quests.txt` in the settings folder;
`OPENHERO_QUEST_STEP=<n>` puts its quests at step n), then plays it.
Number keys pick a choice, Space continues, Esc closes, each line is
voiced from your install where its conversation has its own voice bank, and
the camera cuts and pans between the marks of the conversation's own stage. Lines show as
their number and length unless `OPENHERO_CNV_TEXT=1`, which shows the
text and the speakers' names from your install. A saved quest log has one line per mission: `<mission id in hex> <step>`, with `<task key>:<count>` for each task that ticked, or `done` for a finished mission. A foe that falls, and an NPC the player talks to, tick the tasks the install's own mission data names for that record, and the HUD log says which task finished, which step was reached and when a mission is complete. `tor cnv` shows a conversation's whole structure. `tor quest <qst.…|id>` prints a mission's title, level, flags and every step's tasks with their line, count, tick records and log key; `tor quest --list <text>` finds missions by name or title; `tor quest --tick <record>` shows the tasks a kill or an interaction with that record advances; `tor quest --check` counts what every mission resolved; and `tor quest <mission> --walk [--at n] [--kill <record>]…` takes a mission, applies kills in turn and prints each step it reaches with the saved log. `tor area <area id>` reads and checks an area's files; `tor lights <area id>`
prints what they carry for lighting — the per-room settings text in
`area.dat` (section 3, whose layout is not worked out), every property its
rooms use beyond position, scale, rotation and parent, the texture
coordinate sets its models carry, and the material inputs the reader does
not use — so a lighting model is chosen from what the install says rather
than guessed, and `tor lights --areas` sweeps every area the install names,
listing each setting string, unknown property id and unread material input
once with the areas it appears in (it needs a hash dictionary, `--names`,
because areas are found by name; it reads only each model's material names,
not its vertices, and reads each model and each `.mat` once for the whole
sweep however many areas place them); either takes `--json` for a report a
script can diff between two patches; and `tor materials <area id> [--json]
[--budget Mtexels]` walks the models it places, and the creature spawners
it places, to report the materials and the maps the viewer decodes
(diffuse, gloss, and the rotation map — the normal map, and a tested or
blended material's opacity), which are missing or unreadable, and what
those maps cost at the viewer's caps — props at 512 px, the NPCs' heads at
1024 px — all without opening a window or decoding a texture. `--budget`
projects what a run inside that many Mtexels would hold and how many maps
it would coarsen; `--json` prints the same numbers for a script or a diff
between two patches. A run decodes a prop's maps only as the frame comes to
see it: the props solid enough to hide what stands behind them are rastered
into a small depth grid each frame, and a prop the grid covers whole is
hidden, so it draws nothing and spends no texels — a room not yet walked
into costs nothing at all. The test is conservative, so where it cannot be
sure the prop draws, and a hologram or a pane of glass never hides
anything. The log counts what the pass hides and what it costs — its own
time each frame and each look that decoded a prop's maps (`occlusion: 12 of
412 placed props hidden …; pass 0.08 ms/frame smoothed; 118 maps decoded in
3 looks, 214.5 ms in all (last 41.2 ms)`) — and it is off unless
`OPENHERO_OCCLUSION=boxes` turns it on. While it is off, every prop draws and is
decoded as the area is built. `tor occlusion <area id> [--eye x,y,z] [--look
x,y,z] [--fov deg]` checks a frame without opening the viewer: from the eye
given, or the arrival path's own, it builds the same grid the pass builds,
and prints each part it would hide with the structures that covered it, plus
what the pass took in milliseconds. The frame's view, shape and eye height
are the player camera's own (`play::camera`), so a report judges the frame
the run draws; `--sweep` turns from that point all the way round, a heading
every `--step` degrees (15 by default), and looks level and up and down as
far as the camera can, saying what each way hides, the worst frames with the
structure hiding most in them, the props hidden from every way, and the
pairs that look wrong — a structure much smaller than the prop it hid, which
is the shape of a box standing in for something else (`--json` for a
script). `tor spawners
<area id>` prints every spawner an area
places with its record and anchor, `tor coverage <area id>` says which
spawners wear a head, link to a conversation and are voiced, `tor outfit
<npc.…|npp.…>` assembles a record's whole look — body, head, hair and
armour, each slot through its own `art/dynamic` index — and names every slot
that does not resolve, and `tor dds
<path>` names a texture's format and whether the reader decodes it. `tor face
<npc.… | head.gr2 | bundle.tor[:/path/inside.gr2]> [--actor body|.fxa|bundle.tor:/path]`
reads a head model's skeleton and prints its `fc_*` bones, how many of its
vertices are weighted to one, and which of the actor's own bones it lacks —
the fact that decides whether FaceFX can move a head drawn from the game's
files at all. A loose `.gr2` and `.fxa`, or a copied `.tor` (a whole bundle is
scanned for models, one entry is named by its path inside it), need no game
install, so a couple of handed-over files settle it. A body type (`tor face
bmaf`) names an actor rather than a head, and says so with the actor's own
`fc_*` bones and what to pass instead. An `.fxa` handed over on its own
prints that actor's own bones the same way. `tor walk
<area id> [--steps n] [--heading deg] [--stride m]` walks the capsule from the
area's arrival point and prints where it ends up — its floor, how far it
walked of what it planned and whether it fell — so collision is checked
without the viewer. The
last three take `--json` as well. `tor probe [<area id>] [--preset
data/demo/ship.txt] [--cnv <name>] [--out dir] [--names dict.txt]` runs a
session's headless checks in one go — the area, its lighting and materials,
an occlusion sweep, the walk, its spawners and coverage, its palette, the
preset's conversation, head and whole look, and the demo's two clips — and
writes each report to one folder
(`tor-artifacts/demo` by default, `*.json` where the check takes `--json`)
beside an `index.json` that names each file, its status, the clip each of the
demo's two clip names resolves to and the demo's own command, so a session at
the machine is short. `tor clip <find:name|path|hash> [--skeleton
<skeleton.gr2|hash>] [--json]` measures a clip against the humanoid skeleton —
its length and rate, how many of the skeleton's bones it drives by name, and
whether its last frame comes back to its first — so a guessed animation name
is settled without the viewer, and the probe runs it on the demo's two.
`tor combat [<ability>]` prints the
install's per-level standard damage and healing tables with every key, the
key each kind of attacker reads (a `[verify]` setting in
`data/combat/standard_keys.txt`, or `$OPENHERO_STANDARD_KEYS`) and where the
alacrity tiers fall; with an ability named it prints the range that
ability's own numbers come to at the level it is trained at, then every
table key's numbers at that level, one line each with the key the settings
choose starred, so a tooltip can say which key the game read. `tor ability
--actions` prints every effect action a rank holds with its type and
parameters, which is how a healing or over-time action is found on a real
install.

Creature spawners also get their own faces from your install, and one that
resolves to no head is named in the log rather than left as a stand-in: an NPC's
record names an `npp.` appearance, whose head slot resolves through
`resources/art/dynamic/head/index.xml` to the head's mesh and material, and
the real head goes on the body at the skeleton's head joint. Textures are
decoded from the install and never stored. `OPENHERO_APPEARANCE=<npc. or
npp. name>` dresses a stand-in beside the mannequin with any NPC's head, and
`cargo run -p viewer --example appearance_probe -- <name>` prints what one
resolves to: body type, every slot, and the head's files. `<name>` can be the
last part of a record's name (`jaesadark`), which the probe resolves to the
full name and lists the candidates when it names more than one.

## Layout

| crate | role |
|---|---|
| `tor_vfs` | finds the install, reads archives in place, the override folder, patch fingerprints |
| `fmt_swtor`, `swtor_prep` | file formats parsed from bytes (materials, animations, lip sync, audio, scene marks, compiled scripts, FX curves) |
| `input` | keyboard, mouse and gamepad to actions; gamepad bars by trigger chords; saved control schemes |
| `play` | intents, classic and action cameras, tab and reticle targeting, cover marking, weapon feel, ability wheel logic, hold-to-attack, one-button rotation |
| `sim` | the deterministic world: abilities, global cooldown, casts, cooldowns, resources, buffs, cover, the action style's switchable rules, loot, missions |
| `physics` | two-level collision acceleration, heightfield colliders, and material PolyType queries |
| `saber_parts` | player-built lightsaber hilts: the parts, saved designs, joining and materials ([SABERS.md](SABERS.md)) |
| `store` | persistent per-character saves, settings, control schemes, and character select data |
| `tuning` | hot-reloaded text tuning files in `data/tuning` |
| `console` | in-viewer developer console and command execution |
| `movie` | video and cinematic movie playback |
| `swtor_world` | the install's own world without a window: spawners, appearances, materials and palettes, areas, conversations, model math — shared by `tor` and the viewer |
| `swtor_combat_data` | combat data from the install: abilities, effects, classes, starting weapons, effect scripts and encounters |
| `swtor_story` | missions, conversations, cutscenes, companions, crafting, saves, travel, the galaxy map and world scripts |
| `swtor_physics` | cloth and the character animation driver, with ragdolls |
| `swtor_world_facade` | presents `swtor_world`, `swtor_combat_data` and `swtor_story` to the `openhero` program as one crate |
| `cli` | the `tor` command: `check`, `ls`, `hash`, `extract`, `gom`, `area`, `lights`, `materials`, `occlusion`, `spawners`, `arena`, `walk`, `terrain`, `coverage`, `outfit`, `palette`, `dds`, `ui`, `gfx`, `ability`, `loadout`, `plays`, `clips`, `combat`, `companions`, `companion`, `motions`, `clip`, `probe`, `cnv`, `quest`, `story`, `face`, `str`, `grep`, `scan` and more; `tor --help` lists them all |
| `looktool` | standalone character appearance and garment inspection tool |
| `flash_hud` | vendored Ruffle Scaleform host, SWF conversion, and GPU texture sharing |
| `viewer` | what the window is built from (Bevy): device names, sim space in Bevy's, models, materials, looks, the options screen, the tuning files |
| `viewer_lighting` | room lighting: a room's lighting profile as Bevy lights, eased between rooms, lamp shadows, the rim light and the sky scene |
| `viewer_music` | area music: zone playlists, the music of fights, cutscene music cues and the quieter music during a conversation |
| `viewer_bodies` | character bodies: dressing a unit from its appearance, idle and walking blends, aiming and head turns, cutscene gestures, lip sync, combat action clips, lightsaber blades, stowed weapons and dismemberment |
| `viewer_fx` | visual effects: effect graphs, particles, lightning, projectors, blaster bolts, and lightsaber marks, cuts and smears |
| `viewer_combat` | combat in the window: the player's and enemies' kits, loot, target rings and the enemy spawner |
| `viewer_area` | areas: streaming, doors and exits, triggers, elevators, NPC population, grass and mission scripts |
| `viewer_talk` | conversations and cutscenes: opening a conversation, its lines and choices, voice audio, the cutscene stage, actors and camera, and putting everything back when it closes |
| `viewer_hud` | the HUD: the panels, the conversation wheel and the menus, drawn from one model each frame, and the UI scale for the window size |
| `openhero_state` | the shared state that `viewer_area`, `viewer_combat` and `openhero` all use |
| `openhero` | the `openhero` program: puts `viewer` and its plugin crates together, reads input, runs the sim, moves the camera, builds areas and the HUD's model, and orders the systems of every crate |
