# References

What OpenHero has learned from, how each source may be used, and what has
been checked against real game files. No game data is in this repository.

## Rules

- Game files are read from the player's own install at run time. Nothing
  extracted from the game is committed: not samples, not test fixtures.
  Tests build their own made-up files.
- GPL code is read to understand a format and described in our own words.
  It is never copied, since OpenHero is MIT.
- Code with no licence is all rights reserved: read for understanding only.
- Jedipedia is for manual lookups only; its terms forbid copying its content.
- Screenshots of game content are never committed; development checks use
  generic props and numbers.

## Sources

| Source | Licence | Used for |
|---|---|---|
| [SWTOR-Slicers wiki](https://github.com/SWTOR-Slicers/WikiPedia/wiki) | none stated | format notes: `.gr2`, `.jba`, `.clo`, `.mat` |
| [Slicers: Understanding In Game Head Slider Values (PCS Node Tree)](https://github.com/SWTOR-Slicers/WikiPedia/wiki/Understanding-In-Game-Head-Slider-Values-(PCS-Node-Tree)) | none stated | the appearance chain: a `pcs`/`npp` model id, `art/dynamic/<slot>/index.xml`, and the mesh and `.mat` it names |
| [XentaxWiki: SWTOR Game Object Model](https://wiki.xentax.spektr.name/index.php/SWTOR:_Game_Object_Model) | none stated | the ids and meanings of the appearance fields (`nppBodyType`, `nppAppearanceSlotList`, `appAppearanceSlot*`) |
| [Microsoft: DDS programming guide](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dx-graphics-dds-pguide) | n/a (documentation) | the DDS header, and the DXT1/DXT5 block layouts |
| [SWTOR-Slicers/Granny2-Plug-In-Blender-2.8x](https://github.com/SWTOR-Slicers/Granny2-Plug-In-Blender-2.8x) | GPL-3.0 | how `.gr2` models are laid out (described, never copied) |
| [joystick1898/SWTOR-Model-Viewer](https://github.com/joystick1898/SWTOR-Model-Viewer) | GPL-3.0 | how the 64-bit client's `JAWB` clips are laid out (its `tools/native-jba.mjs`), and that bone names come from `.mph` networks (described, never copied) |
| [UltimaKaosXIII/STE2](https://github.com/UltimaKaosXIII/STE2) | none | how areas, room `.dat` files and heightmaps fit together |
| [ValkovAzranaeth/UE4_SWTOR_SHADERS.MATERIALS.MF](https://github.com/ValkovAzranaeth/UE4_SWTOR_SHADERS.MATERIALS.MF) | none | how SWTOR's shaders combine their texture maps |
| [lgdolman/swtor-dx12-emu](https://gitlab.com/lgdolman/swtor-dx12-emu) | none stated | ability and mission field ids, taken as hypotheses and checked on our own install before any is used |

## Checked against real files

Against the 32-bit client's `swtor_en-us_qtr_1.tor`, fetched only in the
byte ranges needed:

- **Archive layout** (`tor_vfs::myp`): header (`MYP\0`, version 5,
  `0xFD23EC43`), the file table chain, entry fields in our order (the
  furthest entry ends exactly at the file's last byte), 36-byte entry
  headers, data where the layout says. `tor check` and `tor ls` read it.
- **Name hash** (`tor_vfs::hash`): lookup3 `hashlittle2` seeded with 0,
  second result high. An earlier guess (seed `0xDEADBEEF`, halves the other
  way) was wrong; the test `matches_the_game` holds the real key.
- **Entry checksum**: not a plain CRC-32 of the stored bytes. Used only as
  a sign that a file changed.
- **`.acb` voice containers** (`fmt_swtor::acb`): worked out from six
  files; every one fits. Their sounds read as Wwise Vorbis `.wem`
  (`fmt_swtor::wwise::read_wem`): mono, 48 kHz.

Against samples of `swtor_main_art_dynamic_mags_1.tor` and
`swtor_main_art_weapon_1.tor` (each table, plus 40 and 30 entries):

- **zlib entries** decode (art archives are almost all zlib, code 1).
- **`.gr2`** (`fmt_swtor::gr2`, written from the Slicers wiki's notes):
  26 skeletons and 13 weapon models read, and all pass `Model::problems`
  (indices in range, vertices inside the stated bounds, normals of unit
  length, pieces adding up). A real skeleton reads as `GrannyRootBone` ->
  `Master` -> `Bip01` -> `Root` -> `FK001`. `tor scan` runs these checks
  on any install.

Against `swtor_main_systemgenerated_gom_1.tor` (whole) and samples of
`swtor_main_global_1.tor` (its three largest buckets and 20 prototypes):

- **GOM** (`fmt_swtor::gom`): the schema `client.gom` reads as 12,670
  `DBLB` records (2,170 classes, 9,618 field definitions, 717 enums), and
  every enum's names decode. Buckets (`PBUK`) read as named objects with
  64-bit ids; in one bucket all 1,093 named records fit the layout and
  1,091 of their fields inflate. Three buckets hold 799 abilities, 736
  items, 463 spawns, 301 NPCs and more; prototypes (`PROT`) read as one
  object each. `tor gom <prefix>` lists them. Object names often end in a
  suffix such as `/24/1`, meaning not yet known.
- **Field values** (`fmt_swtor::gom::fields`): worked out from real
  buckets. In one bucket, 1,289 of 1,291 objects decode to exactly their
  last byte. Across three buckets, 3,868 objects decode (10 `pth` path
  objects don't yet), and every one of the 40,917 fields whose id the
  schema defines has exactly the type the schema gives it (none differ);
  13,708 more fields use ids the schema doesn't list.
- **The whole of `swtor_main_global_1.tor`** (500 buckets, 17,081
  prototypes): 656,518 objects decode (131,100 abilities, 123,839 items,
  51,634 NPCs, 10,407 conversations, 8,767 quests...); 845 don't (mostly
  `pth` paths). 6,956,534 fields agree with the schema's type; none differ.
- **The ability catalog** (`swtor_combat_data::abilities`): an ability is keyed by
  its own `abl.…` name and carries only what the fields above verify —
  cooldown, Force or action-point cost, range, animation and its
  direct-damage actions. Cast and channel times and the target rule were added
  later. Which class owns an ability comes from the ability packages
  ([`ABILITY-PACKAGES.md`](ABILITY-PACKAGES.md)), not from the ability's own
  record. `tor ability`
  prints one ability from a real install, and `tor motions` groups every
  ability by the `animation` field above, which is how a motion is bound once
  per animation rather than once per ability.
- **Field meanings** (`fmt_swtor::gom::known`): four Jedi abilities' ids
  equal their Global IDs on Jedipedia's database; their tooltip cooldown,
  Force or Focus cost and range (looked up by hand) are each exactly one
  decoded field, and those fields hold the same type and plausible values
  across all 131,061 abilities (cooldowns of 15, 30, 1.5, 12 s; ranges of
  30 m and 4 m). Range is stored in units of 10 m, the `.gr2` scale.
- **Damage** (`fmt_swtor::gom::known::damage_actions`): an ability's rank
  objects hold its effects as conditions and actions; a direct-damage
  action (type 91) carries the coefficient and standard-health share as
  float parameters. Blade Storm's two damage branches match the effect
  parameters Jedipedia lists for it exactly. Across all ranks: 7,609
  damage actions in 6,413 objects, with plausible values throughout.
- **Per-level tables** (`fmt_swtor::gom::known::StandardTable`):
  undotted objects such as `cbtStandardDamageInfo` and
  `cbtStandardHealingInfo` hold, per small key (2 to 11), an amount for
  each of 80 levels, rising with level; armour, shield, weapon and rating
  tables sit beside them. What the keys mean (perhaps NPC rank or tier) and
  which one abilities use are not yet known, so the key is a setting
  (`data/combat/standard_keys.txt`) rather than a constant.
- **Combat numbers** (`swtor_combat_data::combat`, `swtor_prep::stats`,
  `swtor_prep::combat`): the tables above are read at the level an ability
  is trainable at — the published formula list's note that its lookup
  table's level is the ability's, not the player's — and the damage,
  healing, bonus damage and bonus healing coefficients (0.2, 0.23, 0.14,
  0.17) are the ones it gives. The rating curves at caps 50 and 75
  reproduce the published numbers: the level-75 alacrity curve reaches
  7.15% at 1,214 rating and 15.38% at 3,206, the community's 1.4 s and
  1.3 s global-cooldown thresholds, which is also what makes the global
  cooldown's tenth-of-a-second step the likely rule. Healing is the same
  formula without a weapon or an amount modifier, and a healer's threat is
  half the healing over the fight. Nothing from these lists is copied:
  only which number matches which term.
- **Not yet known**: field and class names (not in the client files; the
  schema knows fields only by id and type), what each field means, the
  header ids, and `pth` objects. Jedipedia's File Reader shows objects'
  fields with names, so it is the reference for meanings, looked up by
  hand.

Against the Jedi Knight ship (area 4611686051284476033, in
`swtor_main_areadat_b_1.tor`), with STE2's reading of room files as a
guide:

- **Areas and rooms** (`fmt_swtor::area`): `area.dat` reads as 17 rooms,
  263 assets (id and path) and the area's name; each room's `.dat` reads as
  placed instances whose list ends exactly where the next section starts,
  and whose properties (eight value types, worked out from the files)
  fill exactly each instance's stated length: 529 of 529. Every instance's
  asset is in the area's list. `tor area <id>` reads and checks an area.
  Placements are in the models' own unit (10 m): each room's shell model
  sits at the origin and nearly all of the room's placements fall inside
  its bounds at that scale, none at ten times it.

- **Skeleton matrices** (`fmt_swtor::gr2`): a skeleton bone's 32 floats are
  two 4x4 matrices (row vectors, translation in the last row): the bone
  relative to its parent, and the inverse bind matrix, which equals the
  inverse of (world x a half turn about y) on every bone of 24 real
  skeletons (128 bones), to within 0.001.

Against 30 clips from `swtor_main_anim_humanoid_bmaf_1.tor`:

- **Animations** (`fmt_swtor::jba`, written from the Slicers' description):
  every clip reads, at 15 or 30 frames a second with frame counts matching
  their lengths, 102 named bones each (`Master`, `Bip01`, `Root`,
  `Pelvis`...), and unit-length rotations. Motion is smooth (median turn
  per frame 0.04 degrees); the few large per-frame turns are on arms, wrists
  and fingers in the middle of blocks, not at block edges, as fast gestures
  are, not as misread keys would be. `tor scan` tries the reader on an
  install's clips; `examples/jba_check` measures smoothness.
- **Clips on skeletons**: humanoid skeletons are
  `/resources/art/dynamic/spec/<body>new_skeleton.gr2` (`bfa`, `bfb`,
  `bfn`, `bfs`, `bma`, `bmf`, `bmn`, `bms`; 137 bones for `bma`). Every
  clip bone (102 of 102, in all 30 clips) has a skeleton bone of the same
  name, and clip translations are 1,000 times the skeleton's unit (three
  clips at exactly 1000.0), so about centimetres.
- **Clip space**: a clip point (x, y, z) is (x, z, -y) / 1000 on the
  skeleton, and clip turns are seen through the same quarter turn about
  X; this is the change the Slicers' Blender importer applies, described
  in our own words. Checked: with it, every bone's translation in the
  three rest-scale clips equals its rest offset, and in 27 of 30 clips
  32-44% of bones (face, fingers: the ones a clip leaves alone) turn
  within 2 degrees of rest, against about 6% with no change or the
  opposite one. The other three include the two clips whose translations
  don't fit this body. The root (`Bip01`) is a half turn off rest, as the
  importer notes: clips turn characters to face away from the camera.
  `examples/clip_fit` makes these comparisons.

Against four clips from the live 2026 install (`bfnnew`/`bmanew`, walk, run
and a six-block idle):

- **The 64-bit clips** (`fmt_swtor::jba::read_jawb`, the layout from the
  SWTOR-Model-Viewer source named above, written out in the module's own
  words): every one reads to its last byte. The header's rate and frame
  count, the block table, each block's 32-byte-a-bone counts, the keys and
  the root's motion section all agree with each other: after the last key
  of the root's motion there is nothing left, in all four, and the root
  section's own rate and frame counts equal the header's.
- **The keys decode to the same values as the old format's**: a 3×16-bit
  turn about the same base and step, and a 32-bit move, so the decoding
  table is the same 48 bytes a bone. 102 bones of the `bfnnew` idle give
  unit quaternions on every frame, and the turn per frame is smooth
  (median 0.01 degrees).
- **The space and the unit are the old ones.** A clip bone's first-frame
  offset, turned into the skeleton's space and divided by 1000, matches a
  bone of the 140-bone `bfnnew` skeleton within 1 mm for 101 of the clip's
  102 bones, so the quarter turn about X and the thousandth-of-a-metre unit
  carry over unchanged.
- **The bone order is not the skeleton's.** The bones that match sit in a
  different order from the skeleton's (`RightHip` at the clip's 4th bone,
  `RootSpine` at the skeleton's), and 38 skeleton bones are left out. The
  order comes from the folder's `anim_library.mph`, a `MAWB` version 2
  network described in the same repository's `tools/native-rig.mjs`
  (GPL-3.0).
- **The network names every clip beside it.** Its chunks hold rigs, track
  maps and clip records. The `bfnnew` file (`/resources/anim/humanoid/bfnnew/`)
  reads as 4023 chunks, 4 rigs of 106, 91, 62 and 34 bones, and 6891 named
  clips, with no byte left over. The walk's record names 102 tracks from a
  106-bone rig, and its fourth name is `RightHip`, which is where the clip's
  own offsets put that bone. Two ids at the head of the clip table are taken
  from the chunk's start, not from the table, and the group's own record
  pointer is taken from the group: reading both from the table lands on
  aligned zeros and names nothing.

- **String tables (`.stb`)**: a 7-byte header (`01 00 00`, u32 count),
  26-byte entries (u64 id, two bytes, a float, u32 length, u32 offset, the
  length again), then UTF-8 text. Read without error from 23 tables of the
  English text archive (437,433 strings, the item, ability and NPC tables
  among them). References `str.<table>#<id>` map to
  `/resources/<lang>/str/<table with dots as slashes>.stb`; an id's high
  32 bits name the string and its low 32 bits a variant: 0 a name, 1 a
  description (by length: ability names average 13 bytes, descriptions
  82; NPC names have only variant 0), so a reference may only have
  variant 1. The entry's first byte is always 65 and its float 1.0; the
  second byte mostly marks text versus empty, not reliably. `tor str` reads them; checks here
  report counts only, never the text.

- **Prototypes (`PROT`) and conversations**: after a prototype's name come
  33 bytes, then the same field stream as in buckets; all 17,081
  prototypes decode, adding 127,155 fields that agree with the schema and
  none that disagree. A conversation's fields hold a map of nodes, each
  with its number, the numbers of the nodes that follow, a speaker, a
  voice bank and sound, and its line as `str.cnv...` table plus string id
  (`fmt_swtor::cnv`). Over 10,196 conversations: 597,374 nodes, 656,043
  links. 14% of links name a link node instead, kept in a second map
  (field `...76683c66e`), whose only job is to jump to another node (field
  `...24cd478e`): how a conversation loops back to a hub. Through link
  nodes, all but 10 of the 656,043 links reach a node. Nine of those ten
  name special nodes in further node-shaped maps (number and follow-on
  list, plus fields of their own), seen in later expansions' cinematics;
  read as nodes of that kind, one link is left, in a developer test
  conversation (`CNV_MISSES=1 tor cnv --check` lists it). A node's speaker
  is a game object reference: 308,237 of 309,939 name an object in the
  global archives (the ship droid's is `npc.companion.jedi_knight.t7`).
  An NPC's on-screen name is a string reference in the same map a node's
  line uses (`...a787ee87`, table `str.npc`; `cnv::string_ref`): both
  speakers of the Republic ship droid's conversation resolve (checked by
  count).
  **Starting a conversation**: a root object (`...3550281a20`) lists the
  start nodes in order. A start node may carry quest conditions: quest ->
  a flag (`...34c45852d2`) and quest -> step ids (`...416428709a`); those
  step ids are the values of quests' own step id field (`...4164287098`,
  found by `tor gom --find`), shared across many quests. Other start nodes
  carry a flag (`...2e82b5106`) instead, likely "an ambient one-liner"
  (77% of flagged starts are a line with nothing after it, against 15% of
  quest-conditioned ones): of 34,233 start nodes, 12,452
  have only quest conditions, 9,410 only that flag, 137 both, 1,197 only a
  list of other conditions (`...31a4f51c8`, not decoded), and 11,037 none
  of these (1,629 of them their conversation's only start). The ship
  droid's conversation: one start conditioned on its quest step, three
  short flagged ones beside it. How the game picks among unconditioned
  starts (order, chance, or a condition elsewhere) is not known yet.
  `Conversation::start` picks the first start whose quest conditions hold,
  else the first unconditioned one; on the droid's conversation that is
  node 201 at its quest step and node 95 otherwise (`tor cnv --at`).
- **Quests**: a quest holds branches (`...05a2a6d3`), a branch numbered
  steps (`...05a2a6d1`, number `...308a9b02`), a step tasks
  (`...05a2a6d0`), and each task a state value (`...4164287098`) and its
  own id (the quest's id shifted 16 bits, plus an index). The value a
  conversation's quest condition names is a task's state value: the ship
  droid's main node needs its quest at step 11 of 17, the one step
  holding that value (`fmt_swtor::qst`). Over 8,735 quests (35,665 steps),
  19,852 of 20,700 condition values across all conversations name a state
  their quest has; 782 do not, and 66 name quests outside the archives
  read. The values are not particular to one quest: the same value stands
  in many quests, so they label step positions rather than name steps.
  Unmatched ones checked (`CNV_MISSES=1 tor cnv --check`) appear nowhere in
  their quest at all, so they are likely leftovers for steps since
  removed [verify]. Progress is kept per quest as a step number
  (`sim::quests::Log`, part of the world hash, saved as text); `tor cnv
  --step <n>` picks a conversation's start with its quests at step n. On the Jedi Knight ship
  droid's conversation every one of its 11 lines resolves in its string
  table (`/resources/en-us/str/cnv/...`, in the global text archive);
  checked by count and length only.

- **Voice**: Wwise Vorbis `.wem` becomes standard Ogg Vorbis through the
  `ww2ogg` crate (a Rust port of hcs's ww2ogg, BSD-3-Clause; notice in
  THIRD_PARTY_NOTICES.md), checked in memory on every sound of six voice
  banks (158 of 158 convert and validate; `examples/wem_check`, numbers
  only). A conversation's own voiced lines are in
  `/resources/<lang>/bnk2/<conversation name, dots as underscores>.acb`,
  each named `<that name>_<node>_<m|f>.wem`: in a flashpoint
  conversation's bank, all 15 sounds name nodes with lines. The player
  character's own lines are in the same bank, per class and gender:
  `<that name>_<node>_<class>_<m|f>.wem`.
  The Republic ship droid's conversation
  (`cnv.location.companion_characters.multi.republic.c2n2.c2n2`): all 38
  of the droid's lines have a sound, and 12 of the player's 13 lines have
  one per class and gender; all 102 sounds convert. In a Jedi Knight story
  conversation the player's 3 lines are `jedi_knight_m` and `_f`. Its two
  starts are silent entry nodes. Astromech companions (T7) use a shared bank and a sound id
  instead, which the viewer maps too (`cnv::shared_bank_path`). The viewer voices each node as it is reached.

## Field ids from a co-op server, still to check

[lgdolman/swtor-dx12-emu](https://gitlab.com/lgdolman/swtor-dx12-emu) is a
Kotlin server for co-op play, written against a patched client, and it states
no licence. So nothing from it is copied and none of its data is used: its
field ids are read as hypotheses, and stay hypotheses until `tor gom` has
shown each one on an install of our own. Its ability and effect ids are in
`core/cache/fields/PopulationFields.kt`, which declares
`package swtoremu.core.cache.prototype.fields`, so the directory and the
package disagree and the file is easy to miss.

The ids in the first table are in `fmt_swtor::gom::known` now, and the sim's
abilities use them. The commands at the end of this section are still the way
to check one.

The ids the `[verify]` work is short of:

| its name | id | what it does with it |
|---|---|---|
| `ablCastingTime` | `0x4000_0000_3d2e_4219` | a cast's length in seconds, times 1000 for milliseconds |
| `ablChannelingTime` | `0x4000_0000_3d2e_421a` | a channel's length; its channel rule ticks instead of casting |
| `ablGlobalCooldownTime` | `0x4000_0000_3d2e_41fe` | named, and never read by it |
| `effGCD` | `0x4000_0006_f87f_166a` | a per-effect GCD in milliseconds, 1500 when the effect names none |
| `ablTargetRule` | `0x4000_0000_3d2e_4226` | 2 single target, 16 self, 0/9/21 untargeted, ground-targeted, caster-placed area |

In the same two blocks it names `ablMinRange` (`…421f`), `ablCombatMode`
(`…4227`), `ablCooldownTimerSpecs` (`0x4000_0009_ae2f_555d`), `ablEffectIDs`
(`0x4000_000a_1d6b_4918`), `effDuration` (`0x4000_0000_2f5d_7053`),
`effTickInterval` (`…7055`), `effSlotType` (`0x4000_0000_395b_948e`) and
`effConditions` (`0x4000_0040_f104_0f75`), and two that would answer the
"which class owns this ability" gap in `swtor_combat_data::abilities`:
`chrAbilityPackage` (`0x4000_000a_1d72_ea3a`) and `ablPackageAbilitiesList`
(`0x4000_0009_f478_7f5b`). The second one answers it: on an `apc.*` package the
map is keyed by an ability's id and each entry names the level it is granted
at, which `examples/ability_map.rs` reads.

The field names themselves are in the same repository, in a generated file,
`src/main/kotlin/swtoremu/generated/cache/GomFields.kt`. It is built from the
client's own `gom.js` and holds 11,911 `put(<decimal id>, "<name>")` lines, so
an id can be checked against the client's name for it before any install work.
`docs/ABILITY-PACKAGES.md` §3 gives the command and the eleven names it settled
on the ability-package entries.

Where the two agree, which is most of what we had:

| its name | id | our name in `gom::known` |
|---|---|---|
| `ablCooldownTime` | `0x4000_0000_3d2e_41ff` | `cooldown` |
| `ablForceCost` | `0x4000_0000_3d2e_421c` | `force_cost` |
| (one of its inline ids) | `0x4000_0000_3d2e_421e` | `action_point_cost` |
| `ablMaxRange` | `0x4000_0000_3d2e_4220` | `max_range` |
| `effSubEffects` | `0x4000_0004_e251_d1b2` | `EFFECTS` |
| `effActions` | `0x4000_0004_e251_d1bb` | `ACTIONS` |
| `effActionName` | `0x4000_0004_e251_d1cc` | `ACTION_TYPE` |
| `effStringParams` | `0x4000_0004_e251_d1d4` | `STRING_PARAMS` |
| `effIntParams` | `0x4000_0004_e251_d1d5` | `INT_PARAMS` |
| `effFloatParams` | `0x4000_0004_e251_d1d6` | `FLOAT_PARAMS` |
| its damage action kind | `91` | `ACTION_DAMAGE` |
| its damage coefficient | `136` | `PARAM_COEFFICIENT` |

Two neighbours agree as well: our `animation` (`…41fd`) sits immediately
below its `ablGlobalCooldownTime`, and our `self` (`0x4000_0009_ae2f_555c`)
immediately below its `ablCooldownTimerSpecs`. Ten ids landing in the same two
runs, plus both neighbours, is the strongest sign the block really is the
ability record.

**One disagreement: `rank` or `effIndex`.** `0x4000_0000_2efd_c39f` is our
`rank`, which matched the second number of a variant's name suffix (`/22/7`).
It is its `effIndex`, an effect's position in its ability's effect list, the
index a `CallEffect` action names in int param 15. Both readings were worked
out on real files and only one can be right, unless the field means different
things on ability and effect records. Settling it: dump an ability record and
one of its effect records, and see which carries a small integer that matches
the name suffix and the effect's position in `ablEffectIDs`; then check the
int param of a `CallEffect` action against the effect it names.

Commands that settle the rest, with `tor` being `target/release/tor` after
`cargo build --release -p cli`. `tor ability <name> --fields` prints one
record's fields as stored, id, type and value, so an id is checked on the
ability that should hold it rather than on a `tor gom` walk of the whole GOM.
Types print as `type 0x04: Float(1.5)`, and an id we have named gets a
`(name)` beside it; the ones above print bare, which is the point.

The id can be any record's, not only an ability's: the catalog keeps every
named object by id, whatever its kind, so an effect record is read the same
way. `tor ability` says `not an ability record` for one rather than report
ability numbers it cannot have, and prints its fields all the same.

```bash
export OPENHERO_GAME_DIR="/path/to/Star Wars - The Old Republic"

# The known cast and the known channel, by short name:
#   abl.…/1/1 (id): cooldown …, 1 direct-damage action
tor ability crushing_darkness
tor ability force_lightning

# A record's own fields. Expect 400000003d2e4219 … Float(1.5) on the cast and
# 400000003d2e421a … Float(3.0) on the channel; 3d2e4219 absent or 0 there.
tor ability crushing_darkness --fields | grep -E '3d2e4219|3d2e421a|3d2e41fe|3d2e4226'
tor ability force_lightning --fields | grep -E '3d2e4219|3d2e421a|3d2e41fe|3d2e4226'

# The GCD is on the effect objects: take the refs under ablEffectIDs from
# those lines, then read one of them by that same 16-hex id. Expect
# 40000006f87f166a … Int(1500) or nothing, and a tick interval on the channel.
tor ability force_lightning --fields | grep 4000000a1d6b4918
tor ability <one of those refs> --fields | grep -E '06f87f166a|2f5d7055|2f5d7053'

# The target rule's values: an area ability against a single-target one.
# Expect 400000003d2e4226 … 2 on the single-target one, 0/9/21 on the area.
for n in lacerate mortar_volley; do
    tor ability "$n" --fields | grep 3d2e4226
done
```

`GOM_DEPTH` and `GOM_ITEMS` matter for both readers: effects are nested lists
of actions, and the defaults (3 deep, 8 items) cut them off. `tor gom --find
1500` finds every object holding that integer, which corroborates the GCD in
one pass but walks the whole install to do it; an effect read by id is the
cheap check, `gom` the cross-check.

## Appearance and textures: read, not yet checked on an install

> **Later note:** this section was written before the readers had seen a real
> install. They now dress every character in the game, and
> [`DATA-STATUS.md`](DATA-STATUS.md) counts what they read. An assembled look is
> skinned to the body's skeleton, not drawn in its rest pose. The text below
> records where the assumptions came from.

`fmt_swtor::appearance` reads an `npp.` appearance spec (a body type and
its slots) and an `art/dynamic/<slot>/index.xml` (model ids to a mesh and
materials); `fmt_swtor::dds` decodes a texture (DXT1, DXT5, with or without
a DX10 header, and uncompressed 32-bit). Both are written from the sources
above and tested on made-up files only. No real `npp.` record, index or
texture has been read yet, so four assumptions stay open. Each one fails
with its own message rather than silently. The whole look is assembled now,
not only the head: every slot is resolved through the index its own name
points at (`outfit_from`, `outfit_for_record`), with the slots that resolve
to nothing named rather than dropped, and `tor outfit <npc.…|npp.…>` prints
it all headlessly. Both probes need
only the install: `tor outfit` prints each slot's mesh and material, and
`cargo run -p viewer --example appearance_probe -- <npc.…|npp.…|short name>`
prints what one record's head resolves to.

- **The field ids.** `nppBodyType`, `nppAppearanceSlotList` and the four
  `appAppearanceSlot*` ids are taken from the GOM's field dump, not read
  off a real record. A wrong id shows as "appearance has no body type" or
  "appearance has no slot list". The slot's own name is a reference to an
  `appSlot…` object, resolved through the object database; an unnamed one
  keeps its id as `slot<id>`.
- **The `npc.` → `npp.` link.** An NPC's appearance is found by looking
  for a `npp.` name or a reference to one among its fields, not by a field
  id of its own. A miss shows as "record names no npp appearance".
- **Where a head sits.** A resolved head is attached to the skeleton's
  `Head` joint with no offset and no turn of its own. A head floating,
  scaled wrong or facing backwards is that placement, in
  `attach_animated_body`. An assembled look is drawn in its rest pose
  instead: body and armour around the body's origin, the face and hair on
  the rest head joint (`attach_outfit`), unskinned until item 2 of slice 3.
- **The index folder.** A slot's index is looked for at
  `resources/art/dynamic/<slot>/index.xml`, the slot's own name; only
  `head` has been checked against a real install.

Props are drawn with their materials too: `fmt_swtor::mat::install_path`
turns a `.gr2` material name into the file to read, and the viewer gives
that part its diffuse, its gloss (as roughness), the rotation map's red as
opacity for tested and blended materials, two-sided faces and unlit
`EmissiveOnly` glow. Two of those are [verify]: the shape of the names a
`.gr2` really keeps, and that a gloss map is single-channel grey. Both
fail as a named missing file in the run's log, never as a wrong texture.

Normal maps and palette hues are done in the viewer: the packed rotation
map is unpacked to tangent-space RGB (`dds::unpacked_normal`), and a
recolourable material's diffuse takes the colour its palette map's numbers
give under its palette, where its mask says (`swtor_world::palette`). The
packed rotation channels are still [verify], read from KJK's field names. A
palette map's channels are not: the community's HeroEngine shader graphs for
Blender (`OpenHero_Reference/blender shaders`, the `HuePixel` and
`ManipulateHSL` groups) and `SkinB` in `shaders.bin` give occlusion in red,
hue in green, saturation in blue and lightness in alpha, and the steps a
palette's hue, saturation, brightness and contrast move them by. The
saturation step (`S^sat * (1 - sat)` with gamma 2.1) was checked against 142
garment dye files under `resources/art/dynamic/garmenthue/*.xml`: its average
RMS error against `Representativecolor` was 29 out of 255, compared with 39
out of 255 for `S^(1 - sat)` and 44 to 54 out of 255 for additive, linear,
and constant saturation models (`OpenHero_Reference/blender shaders/node dumps/fit.py`).
Lightsaber blades use the three eased `ColorRamp` curves
from `Lightsaber Blades - Plasma Bolts.blend` (core 0 to 1, plasma peaking at
0.1955, and halo 1 to 0 over 0.3045) evaluated over `|N · V|` with additive
HDR emission strength 2.5. None of it has been looked at
against real art yet:
`tor palette <mat>` prints the numbers, the mask and the resulting hue so
they can be, and says so itself; `tor palette --area <id>` does it for every
recolourable material an area places, and `tor palette --areas` for every area
the install names, listing the ones that look wrong.
Index scanning is deliberately tolerant of element names and nesting
because no real `index.xml` has been seen.

Not yet checked: zstd entries (none seen yet; recognised by their first bytes),
the 64-bit client's archives, and every other format.

## A `tor qst` reader: what it would need

> **Built since.** `fmt_swtor::qst` reads a mission's branches, steps, tasks,
> prerequisites and hooks, and `swtor_story::quests` joins them to the world. The
> command is `tor quest`, with `--list`, `--tick`, `--walk` and `--check`, not
> `tor qst`. Rewards are read by `swtor_story::quest_rewards`. The list below is
> the plan as it was written.

This is what the sources above would let the reader be.

- **The reader itself is small.** `qst.` records are GOM prototypes like any
  other, and `tor gom qst.` already dumps them raw through the catalog, so a
  `qst` report is a typed view over records we decode today. The work is the
  interpretation, not the container.
- **The journal key is arithmetic.** A mission's journal key is its prototype
  id shifted 16 bits, and authored mission-state references use that same
  value, so an index from state id back to mission costs almost nothing and is
  the join the rest hangs off.
- **Prerequisites are a postfix expression** at `0x40000034bc126755` (the
  conversation side's is `0x40000034bc126754`). Evaluating one needs a name for
  each predicate; an unnamed predicate has to be reported, not guessed.
- **Branches, steps and objectives** are nested lists at
  `0x4000000505a2a6d3`, `…a6d1` and `…a6d0`, each keeping its authored id. A
  step lists the spawners it enables and disables at `0x4000000a731cd8be`,
  which joins to what `tor spawners` and phase visibility already read.
- **Hooks are hashed names.** The hook id at `0x4000004164287098` selects
  `0xf010b9232b059f92`, the FNV-1a 64 of `ON DEATH`; hashing candidate names
  the same way would let a report print `ON DEATH` rather than a number, and
  says how to name the rest.
- **A line's objective is the other half of the join.** A conversation line's
  `0x400000416428709a` maps mission ids to objective selectors, and the
  objective exposes the same selector at `0x4000004164287098`, so `tor cnv`
  could name the step a line completes. That is a `tor cnv` change as much as a
  `qst` one.
- **Output.** `tor qst <name|prefix> [--json]` printing the id, journal key,
  story order, prerequisite, and branches to steps to objectives with their
  selectors and spawner changes; `tor qst --check` walking every `qst.` record
  and reporting what did not resolve, the way `tor cnv --check` does. The
  reward records (`qstRewardsInfoPrototype`: items, quantities, class gates)
  can wait, since the engine has no inventory.
- **What it cannot do yet.** Step and objective text live in the string tables
  and need the key mapping the other readers use, and none of the ids above has
  been checked on our install, so the first version should print what it read
  and refuse to interpret a field it has not seen.
