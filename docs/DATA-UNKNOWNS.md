# The SWTOR data files OpenHero does not read yet

A census of every file in the Steam install, measured on 2026-12-02 against
the readers in `fmt_swtor`. The install is 101 archives under `Assets/`,
holding 812,754 files. Unpacked, they come to 111.99 GB.

> **Update (2026-12-03, branch `data-readers`):** All 930 GOM object decode
> failures are now resolved (0 failures across all 726,494 objects), and
> `fmt_swtor` plus `swtor_world::extras` now include readers for `charspec`,
> `fxspec`, `animsettings`, `tex`, `palette`, `fxnode`, `appearance_xml`,
> `mapnotes`, `ui_xml`, `SDEF`, and `SCPT` headers (encrypted `SCPT` bytecode
> payloads remain unread).
>
> **Update (2026-12-09, `main`):** The `SCPT` payload is now understood. It
> is encrypted with a simple byte cipher and holds compiled x86-64 code with
> its strings, types, imports, symbols and relocations. The full layout is in
> `EMULATOR-CROSS-REFERENCE.md`, section 2. `fmt_swtor::scpt` reads the
> header, the strings and the name hashes, and has read the later tables too
> since then.
>
> **Update (2026-12-06, `main`):** `data-readers` has been merged into `main`, and subsequent `main` commits (`PR #1`, `PR #4`, `PR #5`) also read `.hms` heightfields/weights/detail grass, `basewater.wtr` water meshes, `AlphaMode::Full`/`Multiply`, and `pth.` looping placeable paths. The file-count tables below reflect the `2026-12-02` census.

> **Update (2026-12-29):** Most of this document describes the state of 2 and
> 3 December. [`DATA-STATUS.md`](DATA-STATUS.md) says what is read and used now.
> `swtor_world::extras` is gone, and the game uses most of these readers
> directly: `charspec` (body types), `tex` (sampler state), `fxspec` and
> `fxparticle` (effects, which are drawn), `mapnotes` and `envmat` (blends on
> floors and walls, which are drawn). `fmt_swtor::scpt::parse` reads
> every section of a compiled script. `fxnode`, `appearance_xml`,
> `animsettings` and the control types in `ui_xml` are read, but nothing in the
> game uses them.

The census answers one question. Which of those 812,754 files can one of our
readers take, and which cannot? Everything a reader cannot take is listed
below with what it holds, so the next session starts from facts rather than
a guess.

## How the numbers were made

Every file was opened and its first four bytes read. Files that share those
bytes were grouped. There are 723 such groups. Six files were then drawn
from each group and every reader was run against them. The counts below are
each group's size, and the verdict is what the sample showed, so a group of
many files whose six samples disagree is called out as mixed.

Two runs are enough to repeat it, from a checkout of this branch:

```
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example readers
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example readers -- dds
```

The first prints a verdict for each family. Extra modes cover one family in
detail. `dds` samples the textures, `spec` reads character specifications,
`scpt` prints SCPT headers, and `riff` prints the RIFF streams' format
chunks.

## What the readers take today

| files | what they are | reader |
|---|---|---|
| 309,512 | textures (DDS) | `dds` |
| 133,111 | models, skeletons, animations (Granny) | `gr2` |
| 113,422 | XML, UTF-8 | `mat::read_xml` |
| 91,109 | skeletal clips | `jba` |
| 43,360 | XML, UTF-16 | none; readable as text |
| 41,647 | see "No reader at all" | none |
| 21,240 | voice-over containers | `acb` |
| 18,664 | Morpheme networks | `mph` |
| 15,208 | animation cue lists | `amx` |
| 10,752 | game object prototypes | `gom::prototype` |
| 6,051 | string tables | `stb` |
| 4,480 | lip sync and face graphs | `facefx` |
| 2,252 | cloth | `clo` |
| 997 | game object buckets | `gom::bucket` |
| 849 | Wwise banks | `wwise` |
| 22 | small groups the sample could not read or did not reach | none |

Three things that looked like unknown formats are not, and it is worth
writing down so no one chases them again.

- A group can look like a new format when its first four bytes are a
  count. The `.stb` tables have no magic, so they fall into about fifty
  groups named after their entry count (`01000002` holds two entries,
  `01000014` twenty). All 6,051 of them are string tables the `stb` reader
  takes.
- The `.acb` voice containers and the areas' own `.dat` files both begin
  with the number 0x18 followed by a signature. One group of 17,008 files
  holds both. `area::read_area`, `area::read_room` and `acb::read` each take
  their share.
- `MAWB` is not an unreadable clip container. It is a Morpheme network,
  which `mph::read` takes, and the 18,664 of them carry named clips such as
  `Rifle|ex_rifle_talk_1`. `tor clip` refuses them correctly, because they
  are networks and not clips.

## No reader at all

These files are what no reader touched in the first census. The 448
Scaleform movies below are now read, which leaves 41,199.

### Particle and character specifications (37,190 files, 52 MB)

These are text files that begin `!` and then a second comment line. Two
kinds share the style.

A particle system specification lists effect settings in dotted names, such
as `.EmitterRadius`, `.EmitFrequency`, `.BloomMode`, `.Drag` and
`.EmitAtDeathSpec`. It also names nested specifications through
`EmitSpec` and `EmitFXSpec`, so effects compose. The install holds the
particle system's rules and its presets, and OpenHero draws no particles at
all, so none of this is used.

A character specification starts `! Character Specification for
<name>_skeleton`, and it is the most useful unread file in the install. One
example, for the acklay, carries:

```
Version=2
[PARTS]
    Model=acklay.dyc
    Behavior=PlayerCharacterBWA
    Gender=Unisex
    AnimNetworkFolder=anim\creature\acklay\
    AnimMetadataFqn=anim\creature\am_creature.xml,anim\creature\am_acklay.xml
    AnimBodyType=Acklay
    AnimNetworkPrefix=creature
    AnimNetworkType=CreatureCombatant
    AnimInputs=LocomotionStrafes:Yes
    AnimMoveSpeedFast=0.84
    AnimLibraryFqn=anim\creature\acklay\anim_library.mph
    AnimShareMetadataFqn=anim\creature\acklay\anim_sharing.mph.amx
```

That answers several questions the engine currently guesses at. It names
the body's model, the animation folder, the animation library and the cue
list, and it gives the four movement speeds that `docs/DESIGN.md` records
as "in units not yet known". The model is named with a `.dyc` extension,
a file type no reader knows.

`crates/swtor_prep/README.md` already lists the `.fxspec` and `.prt`
readers as not done. This census shows the size of the gap, which is
37,190 files.

### Music and sound effect streams (2,404 files, 2.78 GB)

These are RIFF/WAVE files in the four `swtor_main_bnk_streamed_*` archives.
The format chunk gives tag 65535, which is Wwise Vorbis, and a 66-byte
format chunk. The sampled files are 2 channels at 44100 Hz, or 6 channels
at 48000 Hz with a cue chunk. Their sound data is the `data` chunk and
nothing before it.

`fmt_swtor::wwise::read_wem` reads exactly these containers, and gives the
codec, the channel count, the sample rate and the length. A sound a bank
points to is streamed from a loose `.wem`, and these RIFF files are that
streaming side. The viewer plays them as Ogg Vorbis (`viewer_music`).

### SCPT (1,196 files, 18 MB)

Every one sits in `swtor_main_global_1.tor`, the archive that also holds the
game object indexes. The header is fixed:

```
SCPT | u16 6 | u16 5 | u32 1 | u32 0 | u32 varies | u32 0xd000XXXX
     | u32 0x00000201 | u32 0 | u32 varies | then the payload
```

**Superseded on 2026-12-09.** The rest of this section describes the first
census. The payload is now decoded, and its layout is in
`EMULATOR-CROSS-REFERENCE.md`, section 2. Each file is stored at
`/resources/systemgenerated/compilednative/<script id in decimal>`.

The payload from about offset 0x28 has near-maximum byte entropy. It is not
zlib, gzip, zstd or lzma, since no signature for those appears. Nothing in
the header is understood beyond the magic and the version pair. A file runs
from 67 bytes to 411 KB.

The version pair says what family the file belongs to. `PINF`, `PBCK` and
`SDEF` carry the same `05 00` version word, so SCPT is one of the client's
data containers rather than a stray. Guessing further than that is not
useful until its coding is identified.

### Scaleform interface movies (448 files, 12 MB)

This section was wrong in the first census, and these files are read. Each
is `CFX` followed by a version byte, a 32-bit length, and a zlib stream.
Four versions exist, which are 8, 9, 10 and 11. All 448 sit in
`swtor_main_gfx_1.tor`, at `/resources/gfx/gfx_production/<name>.gfx`.
They are Scaleform movies, which are SWF with ActionScript 2 and a few
tags of Scaleform's own. Tag 1008 cuts a picture out of one of the 130
texture sheets `bwa_uitexture_<n>.dds`.

`fmt_swtor::gfx` reads a movie's pictures, regions and exported symbols.
`flash_hud::convert` turns tag 1008 into plain bitmaps and drops the
Scaleform-only tags, and Ruffle then plays the result as the Flash HUD.

The same archive holds four plain `CWS` files, which are zlib-compressed
SWF, and one `GFX` file.

### Animation export settings (359 files, 101 KB)

Text in `swtor_main_anim_1.tor`, beginning `Version=2`, then `[SETTINGS]`,
then a skeleton name, then `[PARTSMACROS]`. These are the settings the
export tool wrote beside a clip set. They are readable but unused.

### The client data indexes

`swtor_main_global_1.tor` holds the game object database's own indexes.
Two of them are read now, and the rest are not.

- `PINF` is read. It holds 726,494 records of ten bytes: the byte `0xcf`,
  the object's 8-byte id, and a byte saying how it is stored. Kind 1 is a
  file of its own at `/resources/systemgenerated/prototypes/<id>.node`,
  where the id is in decimal. Kinds 2 and 3 are records inside a bucket.
  The 10,752 of kind 1 are the conversations, and the other 715,742 fill
  the 997 buckets.
- `PBCK` is read. It lists the 997 bucket files, `0.bkt` through
  `996.bkt`, each at `/resources/systemgenerated/buckets/<name>`.
- `SDEF` is 38 KB and holds 2,392 records of 16 bytes, which is two for
  each of the 1,196 `SCPT` files, differing only in the last byte.
- `DBLB` is 922 KB and begins with the words `NONE`, `TOP`, `BOTTOM`,
  `LEFT`, `RIGHT` and `FILL`.

`tor gom` reads the objects through `PINF` and `PBCK`, so it no longer
probes every entry. Still not known: the four bytes after each header's
version word, the single byte at each file's end, and what separates kind 2
from kind 3.

### One-offs (about a dozen files)

One PNG, four `CWS`, one `GFX`, and a handful of text files that begin mid
document, such as `[]\r\nVersion=1` and `! Particle`. None is worth a
reader on its own.

## Read as text, but not understood as data

These files are text, and a person can read them. The engine uses nothing
from them. Some are UTF-8 and go through the XML reader. The rest are
UTF-16 and no reader takes them at all, though the text comes back with a
single conversion.

### Environment materials (51 files, 57 KB)

A correction to the first pass: the 20,760 files of the UTF-16LE group are
mostly something else. Reading every one of them gives 20,646 `<Appearance>`
files, 51 `<EnvironmentMaterial>` files and a handful of other roots. So the
blend feature is 51 small files, and `fmt_swtor::envmat` reads them now.

Each one names a blend diffuse and a blend normal
texture and two `vector4` blend parameters, and one switch,
`enableCreviceMap`:

```
<EnvironmentMaterial enableCreviceMap="False">
  <BlendDiffuse ...>art\static\area\all_all\env\texture\all_env_underwater_barnacles_01_d.tex
  <EnvBlendParams1 type="vector4">0.54,4,0.5,-0.1
```

This is how the game blends a second surface, such as barnacles, moss or
sand, over a wall or the ground. OpenHero draws one texture a surface and
nothing over it.

The 51 are per area: 6 for Makeb's moss and rock, 3 for Odessen's grass and
light moss, 5 for the strongholds' wet, grime, sand, moss and blank, and 2
for the shared underwater barnacles. Blends that share the same two textures
still carry different numbers, so the numbers tune one surface rather than
describe the picture.

They are named, and the client's own string table gives the folder:
`/art/shaders/environmentmaterials/`, with `emt` right after it. So a blend
sits at `/resources/art/shaders/environmentmaterials/<name>.emt`. Eight
names were hashed against eight blends found by sweeping, and every one
landed: `str_dro_wet_env_blend`, `str_yavin_moss_01_envblend`,
`str_env_tat_sand_envblend`, `str_env_nar_grime_envblend`,
`str_strongholds_blank_envblend`, `ter_khar_rock01_snow_blend_01`,
`elo_env_snow` and `all_env_underwater_coral_blend`.

The names come from the areas themselves. An area's `area.dat` lists the
blends it can use, and `tor envmats --areas` over the 282 named areas names
all 51, with 42 areas listing at least one. The names are picked per area
for its own surfaces: Makeb lists `mak_blend_moss_med` through
`mak_mining_small_rocks`, Ossus lists four snow and dirt blends, and several
areas reuse another area's, such as Dantooine listing `elo_env_snow`.

What attaches one is a zero-based index into that list. Each settings block
in `area.dat` carries `envmaterial_index`, and the number counts the area's
blends from zero. The housing gallery settles it: it lists the blank, then
Dromund Kaas wet, Yavin moss, Tatooine sand and Nar Shaddaa grime, and its
four exterior rooms read 1, 2, 3 and 4 in exactly that order, while its
interiors read 0, which is the blank. Khar Shian lists two, its snow and
Elom's, and its rooms read 0 and 1.

Still not known: what the two four-number pairs do and how the blend is
weighted, what `enableCreviceMap` reads when it is true, and whether the
numbers of a surface's own material change them.

The paths name a `.tex` file, and that file is not the picture. It is a
387-byte `<TextureObject>` of sampler settings, and the pixels sit beside
it as an `.dds` with the same name. Checked on
`all_env_underwater_barnacles_01_d`: the `.tex` is 387 bytes and the `.dds`
is 349,680. `mat::full_path` already turns one into the other.

### Effect node definitions (22,591 files, 1.79 GB)

UTF-16LE XML from `swtor_main_art_fx_1.tor`, root `<nodeWClasses>`. Each
file holds a class list and marshalled node data, with fields such as
`_FxSpec`, `_fxEmitterList`, `_fxLightList`, `_fxAttachBone` and
`_fxCritical`. Together with the particle specifications above, this is the
game's effect system, and none of it is read.

### Texture sampler state (5,930 files, 2 MB)

These are the `.tex` files a material names, all 5,930 of them:
`<TextureObject>` with `MagFilter`, `MinFilter`, `MipMapFilter`, `UAddress`,
`VAddress`, `WAddress`, `LODBias`, `MaxMipMap`, `Compression` and `Type`.
The engine samples every texture the same way today. These files say which
textures need clamping, a bias or no mipmaps. The palette maps are one
obvious case, as they must not wrap.

`Compression` is the other half. It reads `Color` or `ColorWithAlpha`, so
the file also says whether the picture it names carries an alpha channel.
OpenHero decides opacity from the material's alpha mode alone.

### Palette definitions (646 files, 440 KB)

`<Palette>` with `Brightness`, `Contrast`, `Hue`, `Saturation`, `Specular`,
`Metallicspecular`, `CarPaintColor`, `MetallicAdjust`, `EnvMapAdjust`,
`Precedence`, `ColorSortOrder`, `Representativecolor` and a name such as
`garmenthue_bh_h01_p`. The dye code in `swtor_world` derives its palette
numbers from the palette map's own colour, and these files carry the
numbers the shader actually wants.

### Map notes (269 files, 22 MB)

`<v><k>mapNotes</k>` with area ids and escaped note records, in the area
archives. These are the notes and markers a player sees on the map.

### Interface controls (52 files, 298 KB)

`<createControlType class=... inheritFrom=...>`, the interface's control
definitions, in `swtor_main_gamedata_1.tor`.

## Fields inside the files

The sections above sort whole files. This section goes one level down, to
the fields inside the data files, and was measured on 2026-12-03. Two survey
programs did the reading, and their reports are in `docs/census/`:

```
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example fields -- \
    <swtor-dx12-emu GomFields.kt> <OpenHero checkout> <output folder>
OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example xmlfields -- \
    <OpenHero checkout> <output folder>
```

The first reads every game object in about 20 seconds. The second reads
every XML file in about 9 minutes. Each one also writes a CSV file with every
field, and those files are not committed.

A field counts as "mentioned" when its id (for game objects) or its name (for
XML) appears in OpenHero's source or data. This is a loose test. A mentioned
field may still be read only in part, and a field that a reader takes by its
position would not count.

### Game objects

The survey read all 726,494 game objects. It found 3,904 different field ids,
counting the fields nested inside lists, maps and embedded objects.

| fields | uses | what we know |
|---|---|---|
| 155 | 29,117,322 | mentioned by OpenHero |
| 3,641 | 54,245,305 | named in the swtor-dx12-emu field list, but not mentioned by OpenHero |
| 108 | 97,825 | no name and not mentioned |

So almost nothing is truly unknown. The emu's list of 11,911 field names
covers 97% of the fields the install uses. The real gap is the 3,641 named
fields that OpenHero does not read yet. `docs/census/fields-by-kind.txt`
lists them for each kind of object, most used first, with sample values.

The 108 fields with no name are small. 87 of them sit in single tables, used
once each. The ones that matter are these:

- `4000004932daa370` is on every one of the 81,329 spawners. It is a map, and
  it always holds 5 entries.
- `40000045908ae8d2` is a flag that is true on 9,373 missions.
- `4000004bb8dc9941` is an empty map on 3,243 achievements.
- `40000044b704dfd0` is an empty list on all 1,210 `tal` objects.
- The 35 `chase` objects carry 10 unnamed numbers. They look like tuning for
  a chase camera or a chase sequence.

930 objects did not decode in the initial 2026-12-03 pass (817 `pth`, 54 `abl`,
19 `cnd`, 19 `dynamic`, 15 `qst`, 6 `table`). On branch `data-readers`,
handling empty field streams, the `0xd0` number lead, field type `0x15`, and
field type `0x18` resolved all 930 failures, leaving 0 decode failures across
all 726,494 game objects.

Some fields of the integer type hold numbers near the 64-bit limit. Examples
are `spnSpawnDelay`, `spnAggroRespawnDelay` and `npcItemsPackage`. They are
probably ids or hashes stored as integers, not counts or times. This is not
checked yet.

Named fields that OpenHero does not read, and which the next pieces of work
need:

- Body and animation. `npcIdleAnimationClass` is on 31,422 NPCs and has 24
  values, such as "Creature - Default", "Droid - Assassin" and "Humanoid -
  ...". `npcTemplateVisualDataScaleAdjustment` scales 54,463 NPCs, from 0.01
  to 40. `npcTemplateVisualDataSpecieScale` and `chrNonPlayerCharacterSpec`
  are on every NPC. `npcCombatCreatureType` has three values. The spawners'
  `spnIdleAnimationIndices` and `spnEntryAnimation` pick idles and entrances.
- Sound. `nppMovementSoundsetOverride` names a movement sound set, such as
  "humanoid", "droid_probe" or "droid_huge". `nppSoundPackage` names a voice
  set, and `nppArmorSoundsetOverride` an armour sound.
- A fight that ends. `npcMaxLevel`, `npcLevelOffset`,
  `npcLevelScalingMinLevel`, `npcLevelScalingMaxLevel` and
  `npcLevelScalingByDifficulty` set an NPC's level. `npcAggressive` says
  whether it attacks first. Encounters carry `spnEncounterAggroDelayMin` and
  `...Max`, and the music they play (`spnEncounterMusicCombatMain` and
  `...Success`).
- Abilities. The effect records' parameter maps (`effBoolParams`,
  `effTimeIntervalParams`, `effFunctionTags` and the rest) and their
  conditions (`effConditionName`) are on 86,552 effects and are not read.

### XML files

The survey read 156,852 XML files, in 24 kinds by their root element. One file
over 4 MB was skipped.

| kind | files | items | mentioned |
|---|---|---|---|
| `TextureObject` (sampler settings) | 85,373 | 15 | 1 |
| `Material` | 26,958 | 17 | 8 |
| `nodeWClasses` (effect specifications) | 22,595 | 439 | 22 |
| `Appearance` (ability effect scripts) | 20,655 | 120 | 14 |
| `Palette` | 696 | 14 | 10 |
| map notes (root `v`) | 269 | 3 | 3 |
| `aam` (animation action maps) | 76 | 95 | 70 |
| `createControlType` (interface controls) | 52 | 664 | 318 |
| `GUIProfile` | 5 | 1,408 | 482 |

An item is an element, written with its parent as `Parent/Element`, or an
attribute, written as `Element@attribute`.

Two kinds matter most.

- The 20,655 `Appearance` files are the ability effect scripts in XML form.
  There are exactly as many of them as there are `epp` game objects. Each
  action names the caster's and the target's animation (`casterAnim`,
  `targetAnim`), the part of the clip to play (`casterClipStart`,
  `casterClipEnd`), the animation network's inputs (`casterInputs`, such as
  "SniperMode=on"), the effect to play (`fxSpecString`) and the bone it
  hangs on (`casterBone`). OpenHero reads the game-object form of these
  scripts, and only some of these items.
- The 22,595 effect specifications store each field as `<f name='...'>`
  inside one `marshalData` element. Every specification holds the same
  component lists: emitters, lights, sounds, 3D sounds, models, model
  faders, attachers, transformers, transform arcs, zaps and projectors, and
  in a few files lightning, followers, flares, mirrors and animation
  commands. An emitter's `_fxResourceName` names its particle file (`.prt`).
  This is the effect system, and OpenHero reads none of it.

`docs/census/xml-report.txt` lists the most common unmentioned items of every
kind with two sample values each.

### Binary formats with holes

This pass did not add a field-level survey of the binary formats. Their
known holes are listed in "Read, with holes" above and in each reader's own
notes. Examples are the `PINF` and `PBCK` header bytes, the three unknown
string table variants, and the cloth file's flag word.

## Read, with holes

- Textures. A sample of 7,626, every fortieth entry, found DXT1 (2,322),
  DXT5 (4,760) and uncompressed 32-bit (544). Every sampled file decodes
  whole. No DX10 header, cube map or BC7 texture appeared in the sample,
  so the three formats the reader takes may well be all of them.
- Models. `tor scan` reads all 133,111 Granny files, and 20 of them report
  a problem in their own data.
- FaceFX. 21 actors and 4,458 animation sets read, and one file reads as
  neither.
- String tables. Three further variants exist, 256, 258 and 260, whose
  meaning is still unconfirmed. They hold more tooltip text for abilities.

## What is worth reading next

This was the list on 3 December. Points 1, 2, 3, 5, 6 and 7 are done, and so is
`PINF` and `PBCK` in point 4. The current list is in
[`DATA-STATUS.md`](DATA-STATUS.md#what-to-wire-next).

Ordered by what each unlocks.

1. The character specifications. They name the model, the animation
   library, the cue list and the movement speeds for every body type. The
   open problem this would close is the creature and droid bodies, where
   T7, HK-51 and the astromech body types still find no model set.
2. The palette XML and the texture object XML. These give the dye
   shader's parameters and each texture's sampler state, which is the
   ground truth for the palette work and for the shading complaints.
3. The environment materials. They are the missing second layer over
   floors and walls.
4. The client indexes. `PINF` and `PBCK` are read and `tor gom` uses
   them, so the sweep of all 812,754 entries is gone from that path. What
   is left is `SDEF`, which pairs with `SCPT` and may be the missing key
   to it.
5. The particle specifications and effect node definitions. They are the
   whole effect system, and nothing draws a blaster bolt or an explosion
   today.
6. The RIFF streams. `swtor_prep` already reads the containers, so this is
   playback work and not format work. The viewer has no music.
7. SCPT. The layout is now known (see `EMULATOR-CROSS-REFERENCE.md`), and
   `fmt_swtor::scpt::parse` reads all of it.
