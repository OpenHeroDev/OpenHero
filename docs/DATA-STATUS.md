# What the engine does with the install's data

This report says, for every file format and every kind of game object the
audit counted, whether a reader takes it and whether the engine then uses
what the reader returns. It also gives a percentage for each item and an
overall figure.

It is an interpretation of two surveys made on 2026-12-03. The per-kind read
counts were rechecked on 2026-12-06 against `main` at `7981b30`, which
supersedes the branch checks earlier drafts named. The surveys are
`docs/census/fields-report.txt` and `docs/census/xml-report.txt`, with the
per-kind field lists in `docs/census/fields-by-kind.txt`. The whole-file
census is `docs/DATA-UNKNOWNS.md`.

## The headline

| what was counted | share implemented | how it was counted |
|---|---|---|
| File formats | 95% | weighted by file count, 812,754 files |
| Game object kinds | 36% | mean of each kind's read fields, the 41 kinds below |
| Game object fields | 10% | 409 field ids read of 3,904 |
| XML items | 33% | 1,028 elements and attributes read of 3,087 |
| Overall | 44% | the mean of the four rows above |

The format figure is high because four families hold most of the files.
Textures, models, clips and string tables are read and drawn, and they come
to 727,647 of the 812,754 entries. The object and field figures are still
low because most records describe systems the engine has not built yet.
Items, conditions, crafting, achievements and phases each read their
identifying fields but not the behaviour behind them.

The four rows count different units and are not averaged into one figure
here. Weighted by how often a field is actually read, 38% of all field reads
are fields OpenHero names. The engine handles most of the install by volume
and still fewer of the distinct things the install describes.

## How the percentages are defined

A format scores:

- 100 when a reader takes every file of the family and the engine uses what
  it returns.
- 50 when a reader takes the family and no part of the engine uses it, or
  when the engine reads the data through another path and the reader is
  spare.
- 25 when only part of the family is read, such as a header alone.
- 0 when nothing reads the family.

An object kind's percentage is the share of its fields that the field
census found mentioned in OpenHero's source or data. That is the census's
own measure, and it is loose in both directions. A mentioned field may be
read only in part, and a field that a reader takes by its position does not
count at all. Read the percentage beside the "engine use" column rather
than on its own.

A field percentage counts a field as implemented when its id or name
appears in the tree, which is the census's test. It is not a statement that
the field is interpreted correctly.

## File formats

The file counts are the census's own groups. A few families share a
container with another, so the rows are not meant to be added together.
The `nodeWClasses`, `Appearance` and `EnvironmentMaterial` files sit inside
the UTF-16 XML group.

| files | format | reader | engine use | % |
|---|---|---|---|---|
| 309,512 | textures (DDS) | `dds` | used by materials, UI art and lighting | 100 |
| 133,111 | models and skeletons (GR2) | `gr2` | used for geometry, skinning, collision | 100 |
| 113,422 | XML, UTF-8 | `mat::read_xml` | used for materials, indexes, colour tables | 100 |
| 91,109 | skeletal clips (JBA) | `jba` | used for animation and combat | 100 |
| 21,240 | voice containers (ACB) | `acb` | used for dialogue voice and lip sync | 100 |
| 18,664 | Morpheme networks (MPH) | `mph` | used for clip sets and names | 100 |
| 15,208 | animation cue lists (AMX) | `amx` | used for clip naming | 100 |
| 10,752 | game object prototypes | `gom::prototype` | used by the whole conversation system | 100 |
| 6,051 | string tables (STB) | `stb` | used for ability text and paraphrases | 100 |
| 4,480 | FaceFX | `facefx` | used for baked face animation | 100 |
| 2,252 | cloth (CLO) | `clo` | used for hair, skirts, capes and lekku | 100 |
| 997 | game object buckets | `gom::bucket` | used for every record outside conversations | 100 |
| 849 | Wwise banks | `wwise` | used for sound effects and music | 100 |
| 5 | GUI profiles | `flash_hud::parse_profile` | used by the Flash HUD | 100 |
| 43,360 | XML, UTF-16 | `appearance_xml`, `ui_xml`, `fxnode` | not used; effect scripts arrive through GOM `epp`, and `envmat` only through `tor` reports | 50 |
| 36,833 | particle specifications (`.prt`, `.fxspec`) | `fxspec` | used by combat visual effects, area FX lights (`\engine\fxplaceable.fxp`) and effect sounds | 100 |
| 357 | character specifications | `charspec` | used for each body type's animation folder | 100 |
| 22,595 | effect node definitions (`nodeWClasses`) | `fxnode` | not used | 50 |
| 5,930 | texture sampler state (`.tex`) | `tex` | used for each diffuse's sampler | 100 |
| 646 | palette definitions | `palette` | used for each garment dye's numbers | 100 |
| 2,404 | RIFF streams (Wwise Vorbis) | `swtor_world::music` | used for area playlists and cutscene music, converted to Ogg Vorbis | 100 |
| 359 | animation export settings | `animsettings` | not used | 50 |
| 269 | map notes | `mapnotes` | not used; there is no map | 50 |
| 52 | interface controls | `ui_xml` | not used | 50 |
| 1,196 | SCPT | `scpt` | header only; the payload is unidentified | 25 |
| 448 | Scaleform interface movies (CFX) | `gfx`, `flash_hud::convert` | used by the Flash HUD, converted to plain SWF with their texture regions cut out | 100 |
| ~50 | client indexes and one-offs | none | not used | 25 |

Terrain is not in the table because it is not a file family. A room
places each terrain tile as an instance of `\engine\heightmap.hms`, and the
tile's height grid is a compressed blob inside that instance. The `hms`
reader decodes the grid and its triangles, and `swtor_world::terrain` lays
out an area's tiles. In Tython 309 of 310 tiles decode. The viewer now renders
`.hms` terrain tiles with `viewer::terrain_hms` (blending up to three `.emt`
material layers and switching to coarser LOD meshes beyond 100 metres) and
walks on them with heightfield colliders (`f6b5c3f` and `4d88b3f`).

Each family the engine reads has its own path, and none of them needed a
shared loader: `Library::sampler` reads a texture's `.tex`,
`appearance::dye_palette` reads a garment dye's `<Palette>`, and
`library_clip` reads a body's clip library. The shared loader file
`crates/swtor_world/src/extras.rs` therefore had no callers, and it was
deleted in `7f5bfbc` rather than left to imply one.

A format can also be used without its `fmt_swtor` reader. The Flash HUD
parses the real GUI profile with its own function, and `sfx.rs` scans
`.fxspec` text for sound event names. Those two work, and the two readers
beside them do not.

## Game object kinds

The install holds 726,494 objects in the kinds below. The read-field row is
the census's count of that kind's fields mentioned in OpenHero.

| kind | objects | fields | read | % | engine use |
|---|---|---|---|---|---|
| `abl` | 144,065 | 147 | 45 | 31 | used for abilities and their scripts, including description tokens |
| `itm` | 131,396 | 97 | 25 | 26 | partly; appearance links, slot types, icons, quality and worn stats feed equipment and the character sheet; no loot, vendor or inventory model |
| `spn` | 81,329 | 50 | 6 | 12 | used for placement; idle and entry animation fields are read |
| `ipp` | 63,190 | 14 | 10 | 71 | partly; links items to appearances, colour schemes and sound overrides |
| `npc` | 54,464 | 75 | 30 | 40 | partly; appearance, equipment, level and loot package references |
| `hyd` | 34,823 | 45 | 17 | 38 | not used; client settings tree |
| `plc` | 23,309 | 54 | 9 | 17 | used for placeables, including the paths they loop on |
| `npp` | 21,581 | 19 | 11 | 58 | used for NPC looks, sound packages and soundset overrides |
| `epp` | 20,655 | 24 | 21 | 88 | used for ability effect scripts |
| `cnd` | 20,153 | 113 | 20 | 18 | used; condition trees decode and evaluate in `swtor_world::conditions` |
| `schem` | 17,764 | 35 | 7 | 20 | decoded; profession, item and material fields are read, nothing crafts yet |
| `mpn` | 15,953 | 23 | 10 | 43 | decoded; notes carry icons, links and visibility conditions; no map screen |
| `dyn` | 13,698 | 30 | 8 | 27 | decoded; dynamic object visual states are read, nothing consumes them |
| `enc` | 12,201 | 25 | 7 | 28 | partly; encounter aggro and music fields are read; encounter spawning is not |
| `cnv` | 10,752 | 162 | 51 | 31 | used for the conversation system |
| `qst` | 9,463 | 221 | 33 | 15 | used for missions: title, level, steps, tasks and objectives |
| `stg` | 7,991 | 40 | 16 | 40 | used for cutscene stages |
| `ach` | 7,539 | 45 | 9 | 20 | decoded; ids and discovery conditions are read; no achievements screen |
| `cos` | 7,146 | 12 | 10 | 83 | decoded; cosmetic variant records are read; no costume system |
| `apn` | 4,840 | 14 | 9 | 64 | one reference; package nodes |
| `dec` | 4,615 | 26 | 8 | 31 | decoded; name, item and model fields are read; no strongholds |
| `cdx` | 3,963 | 14 | 8 | 57 | decoded; codex entries are read; no codex screen |
| `pth` | 2,460 | 8 | 7 | 88 | used; placeables follow the closed paths their spawn rows name |
| `phs` | 2,172 | 33 | 8 | 24 | decoded; phase names, exit notes and class requirements are read; no phase switching |
| `class` | 2,120 | 27 | 14 | 52 | used for class kits |
| `apc` | 1,749 | 28 | 11 | 39 | used for ability packages and levels |
| `tal` | 1,210 | 25 | 9 | 36 | decoded; ranks and icons are read; no talents |
| `dynamic` | 1,152 | 13 | 0 | 0 | not used |
| `table` | 846 | 2,285 | 31 | 1 | partly; the combat and rating tables are read, the rest are not |
| `tax` | 625 | 11 | 8 | 73 | decoded; taxi routes are read; no taxi travel |
| `world` | 445 | 38 | 15 | 39 | partly; area ids, map names and page coordinates are read |
| `emt` | 361 | 23 | 7 | 30 | decoded; emote commands and appearances are read; emotes are not played |
| `lky` | 219 | 11 | 3 | 27 | not used; deep links |
| `pcs` | 214 | 21 | 7 | 33 | not used |
| `nco` | 187 | 24 | 9 | 38 | decoded; influence and contact fields are read; no companion system |
| `mrp` | 174 | 26 | 0 | 0 | not used; item morphs |
| `spvp` | 143 | 60 | 0 | 0 | not used; space PvP |
| `svy` | 78 | 18 | 3 | 17 | not used; survey nodes |
| `dth` | 68 | 4 | 0 | 0 | not used; space death effects |
| `dis` | 48 | 17 | 7 | 41 | partly; discipline icons, roles and package names are read |
| `cam` | 44 | 12 | 8 | 67 | used for the camera table |

Beyond these, the report lists 484 single-object space-combat tables and
nine kinds of five objects or fewer. Each space-combat table reads one
field of twelve to fifteen. None of them is worth work until space combat
is built.

The mean across the 41 kinds above is 36%, and weighting each kind by its
field count gives 13%.

## Fields inside game objects

The survey found 3,904 distinct field ids and read all 726,494 objects.

| fields | what they are | % |
|---|---|---|
| 409 | mentioned by OpenHero, 31,916,477 uses | 10 |
| 3,387 | named by the emu's field list, read by nothing, 51,446,150 uses | 0 |
| 108 | no name at all, 97,825 uses | 0 |

The rows add up to the 3,904 distinct fields the survey found. The recheck
counts a field as read when its id appears in the tree, which is narrower
than the survey's id-or-name test: 409 ids are read now, 254 more than the
survey saw, and the field figure is 10%.

Weighted by how often a field is read, 38% of all field reads are fields we
mention. The rest is the gap.

The 108 unnamed fields are small. Eighty-seven of them sit in single
tables. Three matter:

- `4000004932daa370` is a five-entry map on every one of the 81,329
  spawners.
- `40000045908ae8d2` is a flag that is true on 9,373 missions.
- The 35 `chase` objects carry ten unnamed numbers that look like chase
  camera tuning.

The named fields the 2026-12-03 report called blockers are now read: the NPC
and spawner animation fields, the soundset overrides, the NPC level and loot
fields, and the encounter aggro and music fields. One blocker is left: the
effect parameter maps on 86,552 effects and `effConditionName`.

## Fields inside XML

The XML survey read 156,852 files and counts every element and attribute as
an item.

| kind | files | items | read | % |
|---|---|---|---|---|
| `TextureObject` | 85,373 | 15 | 1 | 7 |
| `Material` | 26,958 | 17 | 8 | 47 |
| `nodeWClasses` | 22,595 | 439 | 22 | 5 |
| `Appearance` | 20,655 | 120 | 14 | 12 |
| `Palette` | 696 | 14 | 10 | 71 |
| map notes | 269 | 3 | 3 | 100 |
| `aam` | 76 | 95 | 70 | 74 |
| `SurveyInstance` | 59 | 62 | 8 | 13 |
| `createControlType` | 52 | 664 | 318 | 48 |
| `EnvironmentMaterial` | 51 | 14 | 12 | 86 |
| `Assets` | 18 | 52 | 40 | 77 |
| `GUIProfile` | 5 | 1,408 | 482 | 34 |
| `blocked` | 5 | 10 | 4 | 40 |
| `Root` | 3 | 134 | 27 | 20 |
| `DataTable` | 2 | 40 | 9 | 23 |
| all listed roots | 156,852 | 3,087 | 1,028 | 33 |

The `Appearance` family is the one that matters most. Its 20,655 files are
the ability effect scripts, one per `epp` object. Each action names the
caster's and target's animation, the part of the clip to play, the
animation network's inputs, the effect file and the bone it hangs on.
OpenHero reads the game-object form of these scripts and only some of the
items. The XML form is read by `appearance_xml` and used by nothing.

## Binary formats with holes

- Textures. A sample of 7,626 found DXT1, DXT5 and uncompressed 32-bit, and
  every sample decoded whole. No DX10, cube map or BC7 texture appeared.
- Models. All 133,111 files read, and 20 report a problem in their own data.
- FaceFX. 21 actors and 4,458 animation sets read, and one file reads as
  neither.
- String tables. Three variants, 256, 258 and 260, are still unconfirmed.
- Game object indexes. The four bytes after each header's version word and
  the single byte at each file's end are not known, and nothing separates
  kind 2 from kind 3.
- SCPT. Only the magic and the version pair are understood.

## What to wire next

Character specifications, sampler state, dye palettes and conditions are
wired. What is left:

1. **Items.** `itm` and `ipp` read appearance links, slot types, icons,
   quality and worn stats, but there is no loot, vendor or inventory model
   behind them.
2. **Environment materials as a drawn layer.** Fifty-one files describe the
   second layer over floors and walls. The `tor` command reads them and the
   viewer draws neither layer on a wall or a floor.
3. **Effect graphs.** `.fxspec` and `.prt` effects render in combat, but the
   22,595 `nodeWClasses` effect-graph files are still read by nothing.
4. **Phases, achievements and the codex.** Missions are read and advance:
   a conversation's start node follows the step, a kill or an interaction
   ticks a task, and `tor quest` prints and walks one. What a mission's own
   events run (its Hydra hooks), its rewards and its contacts are not read
   for use. Area phases (`phs`), achievements (`ach`) and the codex
   (`cdx`) decode, but nothing switches a phase or draws a journal screen.

Housekeeping: `crates/swtor_world/src/extras.rs` was deleted in `7f5bfbc`.
A second, unused path to the same XML makes a format look wired when it is
not.

## Repeating the survey

```
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example readers
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example fields -- \
    <swtor-dx12-emu GomFields.kt> <OpenHero checkout> <output folder>
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example xmlfields -- \
    <OpenHero checkout> <output folder>
```

`readers` prints a verdict for each format family in a few minutes.
`fields` reads all 726,494 objects in about twenty seconds. `xmlfields`
reads all XML in about nine minutes. The CSV files the last two write are
not committed. They contain stray binary bytes, so search them with
`grep -a`.

The reports in `docs/census/` are from the 2026-12-03 install. Rerun all
three after a game patch, because both the counts and the field ids move.
