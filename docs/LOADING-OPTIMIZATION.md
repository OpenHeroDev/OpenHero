# Startup and loading cost

> **Superseded and expanded:** See [`docs/OPTIMIZATION-AUDIT.md`](OPTIMIZATION-AUDIT.md)
> for the full 22-crate optimization audit on `main` (commit `75e3d07`), which
> cross-checks every remaining item below and adds full-rewrite candidates and
> targeted optimizations for runtime frame rate, VRAM, collision, combat VFX,
> Flash HUD transport, and compile times. The times here are from 3 and
> 4 December 2026, and "What is left" was not checked again after that audit.

This note records what a launch costs, what was cut on 3 December 2026, and
what is left to cut. The numbers are wall-clock times from the ship demo
(`./openhero --demo-ship`) on this machine, with the install on the external
SSD. They were taken from the `perf:` lines the program prints at the end of
each step.

## What a launch costs now

| step | time |
|---|---|
| `Install::open` | 140 ms |
| the camera, the interface pictures (`setup_base`) | 154 ms |
| `PrototypeCatalog::with_abilities` | 1,850 ms |
| `arm` (tables, the player's kit, the foes' kits, names, clips, sounds) | 1,720 ms |
| `show_area`, including reading and dressing every NPC | 6,540 ms |
| the first drawn frame | 1,680 ms |

The area is up 15.4 seconds after the program starts, against 22.3 seconds
before this work. The two long frames at the start of a run are still the
area load behind the loading screen.

Inside `show_area` the time goes like this: walking the spawners and
resolving their conversations 1.26 s, reading the 24 creature looks and
decoding their 107 materials on worker threads together 2.12 s, building
and spawning the looks 2.0 s, the player's own look 1.05 s.

## What was cut, and how it was found

Every cut below was chosen from a measurement, not from a guess. The
timings live in the code as `perf:` lines from the `Marks` helper at the top
of `crates/openhero/src/main.rs`, and the look and material splits are
printed when `OPENHERO_LOOK_TIMING=1` is set.

**The ability sounds of every class.** Reading each ability's sound files
took 5.0 s of the launch, because every class's and discipline's kit was
read at start-up and each one has dozens of abilities with several sound
files apiece. The files are Wwise Vorbis, and each one is converted to Ogg
before it is handed to Bevy. Now only the kit the player has and the foes'
kits are read (1.3 s), and a loadout the options screen switches to reads
its own sounds when it is armed.

**The player's kits of every class.** Reading all eight classes and their
disciplines took 1.8 s. `Armory::player_kit` now builds one kit the first
time it is asked for, and remembers it. The kit's ability names and the
clips its own effect scripts name are registered then, too.

**The install's missions.** Reading all 9,463 missions took 2.2 s and sat in
the middle of the launch. Nothing needs them until a mission ticks or a
conversation asks for its step, so `QuestIndex::start` reads them on a
worker thread and `QuestIndex::missions` waits for that read the first time
anything needs one. A conversation opened within two seconds of the area
appearing still finds them; it just waits for the rest of the read.

**The NPCs' materials.** Dressing the ship's 17 NPCs took 7.1 s, and 5.8 s
of that was decoding and recolouring their materials: 4.1 s in the shared
crate and 1.7 s building images and handles in the viewer. A look's geometry
was never the problem, at 1 to 27 ms a look.

`read_area_look` now reads each creature spawner's look once, and
`prefetch_look_materials` decodes the materials they wear on worker threads,
each thread with its own library, then hands the results to the library that
will draw them (`Library::absorb`). Dressing a look then finds them already
decoded.

The 107 materials decoded 1.8 times faster on the worker threads than on
one, not 8, because most of the cost is reading the install from the
external SSD rather than arithmetic.

## What is left

- **The record catalog, 1.85 s.** `PrototypeCatalog::build` reads the first
  four bytes of all 812,754 entries to see which are prototypes and which
  are buckets. The client's own index names both: `PINF` lists every object
  and `PBCK` lists the 997 buckets, and `fmt_swtor::gom::pack` already reads
  them for `tor gom`. Building the catalog from the index would skip the
  sweep. Nothing has tried it yet.
- **The viewer's half of a look, now about 2.0 s for the ship's NPCs.** The
  skin tint, the face's paint layers and the image upload happen on the main
  thread after the shared crate answers. Moving the painting into
  `swtor_world::materials` would let the worker threads do it too, and the
  viewer would only make handles.
- **The spawner walk, 1.26 s.** Every spawner is resolved through the
  catalog to the conversation it offers, one after another.
- **The ability sounds, 1.3 s.** The conversions are independent of each
  other and run on one thread.
- **The first drawn frame, 1.68 s.** Shader compilation and the first
  uploads.
- **The player's own look, 1.05 s.** It is dressed before the prefetch runs,
  so it could join that pass.
- **NPC meshes are not shared.** Two NPCs wearing the same armour parse the
  same `.gr2` and build the same skinned mesh twice.

## Large area optimization update (4 December 2026)

Commit `f6b5c3f` added large-area loading and frame-rate optimizations on top
of the startup cuts above, bringing large areas such as Carrick Station and
Tython from several minutes down to roughly 8 to 13 seconds at 52 to 60 frames
per second on an RTX 3060.

- **Instanced two-level collision** replaces upfront triangle expansion and adds
  heightfield colliders for `.hms` terrain tiles.
- **Terrain LOD switching** keeps coarse `.hms` meshes and switches distant
  tiles to coarse geometry beyond 100 metres.
- **Static bounding boxes** (`NoAutoAabb`) compute bounds once at load time for
  props, terrain tiles, and skybox parts instead of scanning tens of thousands
  of meshes each frame.
- **Two-tier prop and NPC streaming** streams static props in two XZ chunk tiers
  around the camera and streams distant NPCs lazily as the player approaches.
- **Portal-scoped room lighting** (`0767bbd`) scopes placed lamps and area FX
  lights by `\engine\portal.p` room adjacency, keeps simultaneous shadow casters
  at 4 with distance hysteresis, and tags clutter props smaller than 0.30 metres
  with `NotShadowCaster`.
