# What the engine does with the install's data

This report says, for every file format and every kind of game object the
audit counted, whether a reader takes it and whether the engine then uses
what the reader returns. It also gives a percentage for each item and an
overall figure.

The figures are from surveys run on 2026-12-29 against commit `d5301e7`.
Earlier surveys were run on 2026-12-03 and 2026-12-21. Between those two, the
install grew from 812,754 files to 828,304. The surveys are `docs/census/fields-report.txt`
and `docs/census/xml-report.txt`, with the per-kind field lists in
`docs/census/fields-by-kind.txt`. The script and interface surveys of the same
commit are `docs/census/hydra-full-census.txt` and
`docs/census/flash-call-status.txt`. The whole-file census of 2026-12-02 is
`docs/DATA-UNKNOWNS.md`.

## The headline

| what was counted | 2026-12-03 | 2026-12-21 | 2026-12-29 | how it was counted |
|---|---|---|---|---|
| File formats | 95% | 97% | 97% | weighted by file count, 828,304 files |
| Game object kinds | 16% | 48% | 55% | mean of each kind's read fields, the 41 kinds below |
| Game object fields | 4% | 18% | 22% | 897 field ids read of 4,024 |
| XML items | 33% | 52% | 52% | 1,602 elements and attributes read of 3,088 |
| Overall | 37% | 54% | 57% | the mean of the four rows above |

The file formats were not surveyed again on 2026-12-29, so that row repeats
the earlier figure.

The format figure is high because textures, models, clips and string tables
hold most of the files, and the engine reads and draws all of them. The field
figure is the lowest because of the large numeric tables. They hold 2,393 of
the 4,024 fields, and OpenHero mentions 232 of those. Space combat, item
morphs and most of crafting are also unread.

The same four rows weighted by how much data each item carries give 75%.
That is the mean of 97% for formats, 55% for object kinds weighted by their
number of objects, 76% for fields weighted by their number of uses, and 73%
for XML weighted by its number of files. The 2026-12-03 report gave 42% for
this figure, and the same sum on its numbers gives 41%.

These percentages say what the code mentions, not what works in the game.
The next section gives the exact tests.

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
| 317,530 | textures (DDS) | `dds` | used by materials, UI art and lighting | 100 |
| 135,769 | models and skeletons (GR2) | `gr2` | used for geometry, skinning, collision | 100 |
| 116,077 | XML, UTF-8 | `mat::read_xml` | used for materials, indexes, colour tables | 100 |
| 91,125 | skeletal clips (JBA) | `jba` | used for animation and combat | 100 |
| 21,590 | voice containers (ACB) | `acb` | used for dialogue voice and lip sync | 100 |
| 18,671 | Morpheme networks (MPH) | `mph`, `mph_graph` | used for clip sets, names and network walks | 100 |
| 15,209 | animation cue lists (AMX) | `amx` | used for clip naming | 100 |
| 10,801 | game object prototypes | `gom::prototype` | used by the whole conversation system | 100 |
| 6,096 | string tables (STB) | `stb` | used for ability text and paraphrases | 100 |
| 4,507 | FaceFX | `facefx` | used for baked face animation | 100 |
| 2,277 | cloth (CLO) | `clo` | used for hair, skirts, capes and lekku | 100 |
| 997 | game object buckets | `gom::bucket` | used for every record outside conversations | 100 |
| 849 | Wwise banks | `wwise` | used for sound effects and music | 100 |
| 5 | GUI profiles | `flash_hud::parse_profile` | used by the Flash HUD | 100 |
| 44,301 | XML, UTF-16 | `appearance_xml`, `fxspec`, `envmat` | partly; the effect nodes and environment materials are used, but effect scripts arrive through GOM `epp` | 50 |
| 37,872 | particle specifications (`.prt`, `.fxspec`) | `fxspec` | used by combat visual effects, area FX lights (`\engine\fxplaceable.fxp`) and effect sounds | 100 |
| 363 | character specifications | `charspec` | used for each body type's animation folder | 100 |
| 23,158 | effect node definitions (`nodeWClasses`) | `fxspec` | used by combat and area visual effects; the older `fxnode` reader is spare | 100 |
| 5,930 | texture sampler state (`.tex`) | `tex` | used for each diffuse's sampler | 100 |
| 646 | palette definitions | `palette` | used for each garment dye's numbers | 100 |
| 2,409 | RIFF streams (Wwise Vorbis) | `swtor_world::music` | used for area playlists and cutscene music, converted to Ogg Vorbis | 100 |
| 363 | animation export settings | `animsettings` | not used | 50 |
| 274 | map notes | `mapnotes` | used for the map, taxis and area markers | 100 |
| 52 | interface controls | `ui_xml` | not used | 50 |
| 1,203 | SCPT | `scpt` | the whole file layout is read, but only `tor scpt` and tests use it | 50 |
| 461 | Scaleform interface movies (CFX) | `gfx`, `flash_hud::convert` | used by the Flash HUD, converted to plain SWF with their texture regions cut out | 100 |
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
`crates/swtor_world/src/extras.rs` therefore had no callers, and this
branch deletes it rather than leave it to imply one.

A format can also be used without its `fmt_swtor` reader. The Flash HUD
parses the real GUI profile with its own function, so the `ui_xml` reader
beside it is spare.

## Game object kinds

The install holds 758,347 objects in the kinds below. The read-field row is
the census's count of that kind's fields mentioned in OpenHero.

| kind | objects | fields | read | % | engine use |
|---|---|---|---|---|---|
| `abl` | 150,246 | 147 | 86 | 59 | used for abilities and their scripts |
| `itm` | 146,279 | 99 | 40 | 40 | used for equipment, bags, vendors, loot and consumables |
| `spn` | 82,806 | 50 | 14 | 28 | used for placement, idle and entry animations, encounters and patrols |
| `ipp` | 63,364 | 14 | 12 | 86 | used for the look of worn gear |
| `npc` | 55,230 | 72 | 34 | 47 | used for looks, abilities, levels, aggro and loot |
| `hyd` | 35,970 | 45 | 45 | 100 | used by the mission script runner |
| `plc` | 24,023 | 54 | 29 | 54 | used for placeables and their mission links |
| `npp` | 21,766 | 19 | 15 | 79 | used for NPC looks |
| `epp` | 21,032 | 24 | 22 | 92 | used for ability effect scripts |
| `cnd` | 21,497 | 115 | 53 | 46 | used for conversation, reward and ability conditions |
| `schem` | 17,764 | 35 | 7 | 20 | not used; crafting |
| `mpn` | 16,499 | 23 | 16 | 70 | used for the world map and minimap |
| `dyn` | 14,252 | 30 | 17 | 57 | used for placeable objects and their looks |
| `enc` | 12,472 | 25 | 10 | 40 | used for encounter groups, refills, aggro and music |
| `cnv` | 10,801 | 162 | 87 | 54 | used for the conversation system |
| `qst` | 9,751 | 229 | 82 | 36 | used for missions: title, level, steps, tasks and objectives |
| `stg` | 8,032 | 40 | 23 | 58 | used for cutscene stages |
| `ach` | 9,604 | 45 | 13 | 29 | not used for achievements; one mission script event names them |
| `cos` | 7,315 | 12 | 10 | 83 | read, not used; costume variants |
| `apn` | 4,969 | 14 | 10 | 71 | used for ability packages |
| `dec` | 4,840 | 27 | 8 | 30 | read, not used; stronghold decorations |
| `cdx` | 3,999 | 14 | 12 | 86 | used for the codex panel |
| `pth` | 2,539 | 8 | 7 | 88 | used for patrol paths |
| `phs` | 2,181 | 33 | 14 | 42 | partly; area phases |
| `class` | 2,120 | 28 | 21 | 75 | used for class kits |
| `apc` | 1,823 | 28 | 14 | 50 | used for ability packages and levels |
| `tal` | 1,210 | 25 | 15 | 60 | used for talents and passives |
| `dynamic` | 1,169 | 13 | 13 | 100 | used for appearance indexes |
| `table` | 848 | 2,393 | 232 | 10 | partly; large numeric tables |
| `tax` | 627 | 11 | 9 | 82 | used for taxi routes |
| `world` | 450 | 38 | 20 | 53 | partly |
| `emt` | 361 | 23 | 7 | 30 | read, not used by the engine crates; emotes |
| `lky` | 259 | 11 | 5 | 45 | not used; deep links |
| `pcs` | 214 | 21 | 17 | 81 | used by the character creator |
| `nco` | 187 | 24 | 19 | 79 | partly; companion contacts in mission scripts |
| `mrp` | 177 | 26 | 0 | 0 | not used; item morphs |
| `spvp` | 143 | 60 | 0 | 0 | not used; space PvP |
| `svy` | 78 | 18 | 5 | 28 | not used; survey nodes |
| `dth` | 68 | 4 | 0 | 0 | not used; space death effects |
| `dis` | 48 | 17 | 16 | 94 | used for disciplines |
| `cam` | 44 | 12 | 11 | 92 | used for the camera table |

Beyond these, the report lists 484 single-object space-combat tables and
nine kinds of five objects or fewer. Each space-combat table reads one
field of twelve to fifteen. None of them is worth work until space combat
is built.

The mean across the 41 kinds above is 55%, and weighting each kind by its
field count gives 26%.

## Fields inside game objects

The survey found 4,024 distinct field ids and read all 758,347 objects. Every
object decoded.

| fields | what they are | % |
|---|---|---|
| 897 | mentioned by OpenHero, 65,140,042 uses | 22 |
| 3,016 | named by the emu's field list, mentioned nowhere, 20,350,930 uses | 0 |
| 111 | no name at all, 104,629 uses | 0 |

The rows add up to the 4,024 distinct fields the survey found. The survey
reads the whole `crates` and `data` folders, so a field that only a survey
tool, a test or a comment names also counts as mentioned.

Weighted by how often a field is used, 76% of all uses are fields we mention.
The rest is the gap.

The 111 unnamed fields are small, and 90 of them sit in tables. Three matter:

- `4000004932daa370` is a five-entry map on every one of the 82,806
  spawners.
- `40000045908ae8d2` is a flag that is true on 9,633 missions.
- The 35 `chase` objects carry ten unnamed numbers that look like chase
  camera tuning.

The 2026-12-03 report listed 16 named fields that blocked planned work. OpenHero now mentions
14 of them. The other two, `npcLevelScalingMinLevel` and
`npcLevelScalingMaxLevel`, do not appear under those names in this survey.

## Fields inside XML

The XML survey read 160,129 files and counts every element and attribute as
an item.

| kind | files | items | read | % |
|---|---|---|---|---|
| `TextureObject` | 87,161 | 15 | 12 | 80 |
| `Material` | 27,480 | 17 | 12 | 71 |
| `nodeWClasses` | 23,158 | 439 | 356 | 81 |
| `Appearance` | 21,032 | 120 | 42 | 35 |
| `Palette` | 717 | 14 | 14 | 100 |
| map notes | 274 | 3 | 3 | 100 |
| `aam` | 76 | 95 | 74 | 78 |
| `SurveyInstance` | 59 | 62 | 14 | 23 |
| `createControlType` | 52 | 664 | 362 | 55 |
| `EnvironmentMaterial` | 52 | 14 | 12 | 86 |
| `Assets` | 18 | 53 | 47 | 89 |
| `GUIProfile` | 5 | 1,408 | 596 | 42 |
| `blocked` | 5 | 10 | 6 | 60 |
| `Root` | 3 | 134 | 35 | 26 |
| `DataTable` | 2 | 40 | 17 | 43 |
| all listed roots | 160,094 | 3,088 | 1,602 | 52 |

The `Appearance` family is the one that matters most. Its 21,032 files are
the ability effect scripts, one per `epp` object. Each action names the
caster's and target's animation, the part of the clip to play, the
animation network's inputs, the effect file and the bone it hangs on.
OpenHero reads the game-object form of these scripts and only some of the
items. The XML form is read by `appearance_xml` and used by nothing.

## Binary formats with holes

- Textures. A sample of 7,626 found DXT1, DXT5 and uncompressed 32-bit, and
  every sample decoded whole. No DX10, cube map or BC7 texture appeared.
- Models. In the 2026-12-03 census all 133,111 files read, and 20 report a problem in their own data.
- FaceFX. 21 actors and 4,458 animation sets read, and one file reads as
  neither.
- String tables. Three variants, 256, 258 and 260, are still unconfirmed.
- Game object indexes. The four bytes after each header's version word and
  the single byte at each file's end are not known, and nothing separates
  kind 2 from kind 3.
- SCPT. The layout is understood and read, but the engine does not run the
  compiled code inside.

## What to wire next

Items, conditions, environment materials, particles and terrain were on the
2026-12-03 list and are now wired. What is left:

1. **Achievements** (`ach`, 9,604 objects). The achievement window has no data.
2. **Crafting** (`schem`, 17,764 objects). Seven fields are read and nothing
   uses them.
3. **Area phases** (`phs`, 2,181 objects). 14 of the 33 fields are read.
4. **Conditions** (`cnd`, 21,497 objects). They are evaluated, and 53 of the
   115 fields are read.
5. **Numeric tables** (`table`, 848 objects). They hold more than half of all
   distinct fields, and 10% of those are read.
6. **Emotes, costumes, decorations and item morphs** (`emt`, `cos`, `dec` and
   `mrp`). The engine does not use these records.

## Repeating the survey

```
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example readers
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example fields -- \
    <swtor-dx12-emu GomFields.kt> <OpenHero checkout> <output folder>
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example xmlfields -- \
    <OpenHero checkout> <output folder>
```

`readers` prints a verdict for each format family in about seven minutes.
`fields` reads all 758,347 objects in about 25 seconds. `xmlfields`
reads all XML in about three minutes from an SSD. The CSV files the last two write are
not committed. They contain stray binary bytes, so search them with
`grep -a`.

The field, XML, script and interface call reports in `docs/census/` are from
the 2026-12-29 survey. `hyd_full_census` writes the script report. Rerun
them all after a game patch, because both the counts and the field ids move.
