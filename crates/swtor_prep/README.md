# swtor_prep

Pieces of KJK's SWTOR layer written ahead of time, in a cloud session
without the SWTOR install or the local KJK tree. OpenHero now uses them too.
Its game crates take the camera maths, the combat pieces and the stat curves
from here. The dialogue wheel's layout and the KJK shapes (`sheet_fields`,
placed cameras) are still for KJK alone. Nearly all of them read no
SWTOR data: each takes plain numbers that the layer's own decoder supplies,
and returns numbers in the shapes KJK reads. The crate builds and tests on
its own (`cargo test`); its one dev-dependency, `tor_vfs`, is for the probes,
which read a stage straight from an install.

It was written against upstream `kjk-engine/kjk` at `8a7830f`. The local
tree has moved on from that, so check each "plugs into" line below against
it.

The readers for SWTOR's own file formats have moved to
[`fmt_swtor`](../fmt_swtor/src/lib.rs). `swtor_prep` still exports `facefx`,
`jba`, `mat`, `math` and `wwise` from there, so the old paths work. Those
modules are described below under their new home.

## Modules

### `camera`: conversation stages as KJK cameras

- `stage_origin(spawn, npc1_mark, conventions)`: the stage's origin in the
  area, from a body whose place is known (C2-N2's spawn) and its actor mark.
  The client archives don't ship the server spawn definitions, so the
  origin is worked out this way.
- `place_actor(origin, mark, ...)`: where an actor mark (PC1, ...) puts a
  body. Replaces the fixed 3 m offset.
- `placed_camera(id, origin, mark, ...)`: a camera mark as a GIT
  `CameraList` entry, in `asset_odyssey::module::Camera`'s fields (w, x, y,
  z orientation; pitch 0 straight down, 90 level; vertical field of view).
  It also returns the roll a placed camera drops.
- `camera_pose`, `move_clip`, `hold_clip`: keys for a generated camera
  model's `camerahook`, in `asset_odyssey::anim::NodeTrack`'s shape
  (positions as offsets, rotations x, y, z, w; the hook looks down its
  −Z with +Y up). One clip per "Move Camera To Mark", and a held clip for a
  still shot whose roll matters.
- `clip_numbers()`: the `CameraAnimation` values to use, 1200 up, named as
  `fmt_odyssey::dlg::cut_clip` names them. It skips 1228 and 1238, which
  both name `cut039w` there.

Plugs into: the SWTOR layer's conversation and area builders (the
synthesized DLG's `CameraAngle`/`CameraID`/`CameraAnimation`/
`CamFieldOfView`/`CameraModel`, the GIT's `CameraList`, and an in-memory
camera `ModelIr` with a root node and a `camerahook` at rest at the origin).

Conventions to set (`camera::Conventions`, all marked `[verify]`):

- `frame`: SWTOR axes and units to game space. Use the room loader's own
  mapping, so marks land in the same space as the rooms.
- `euler`: what a mark's (pitch, yaw, roll) do: the forward and up at zero
  angles, and each sign.
- `fov`: whether SWTOR's 12–25° is vertical or horizontal.
- `actor_forward`: the way a SWTOR body faces at yaw 0.

The quickest check: place CAM1 and compare a screenshot with the game's
shot. If C2-N2 is out of frame, flip signs in `euler` one at a time; the
tests show which way each turns a shot.

### `conventions`: finding SWTOR's mark conventions from a stage

The camera code's unknowns (forward and up at zero angles, each turn's
sign, the order of the turns, which stored float is which angle, the
field-of-view axis, the way bodies face at yaw 0) can be read off a
stage's own marks: each camera mark names the actors it frames.

`find(&stage)` tries all 6,912 readings and scores each. Under the right
one, every camera looks toward the actors it frames, stands above their
floor, holds near level and isn't steeply pitched. It ranks the readings,
counts ties (readings that give identical shots, any of which works), then
settles the field-of-view axis from the two-actor shots and the body
facing from actors who are each other's nearest. `Findings::report()`
writes it up in plain text.

What a stage can't tell: its handedness and units (take both from the
room loader) and a roll's sign (check one rolled shot in the game).

To use it, fill a `Stage` from the ship-intro stage: each `CAM` mark with
its stored angles and field of view, the actor names it frames, and every
actor mark. Run `find`, and copy the winner into `camera::Conventions`
(`euler`, the angle slots, `fov`, `actor_forward`). `Stage::from_stage` does
the filling from a decoded stage (`fmt_swtor::stg`).

### `stg` (in `fmt_swtor`): a stage's marks

The reader that feeds the two above. Some field ids are known now and are
constants in the file. It still finds a mark by its shape. An object has a place when it holds the format's own
three-float value, or three plain floats in a row; which shape matched is
reported in `Mark::place` (`Shape::Vector` or `Shape::Floats`). A second such
value is its rotation, unless it reads as a scale; a mark whose place is
plain floats takes a rotation only when six or more floats run together, so a
place, a field of view and a duration are not read as a turn. A float of
10–120° is a camera's field of view, and the key a mark sits under, or a
name-shaped string inside it (`CAM1`, `NPC1`, `AUTO3`), names it. A camera's
angle therefore arrives as stored, and `conventions` settles which float is
pitch, yaw and roll.

`Mark::numbers` keeps every other float on a mark, unread: the stage itself
holds no movement. `cargo run -p swtor_prep --example stage_check -- [name
part] [--move <s>]` reports a stage from the install: its marks and the shape
each matched, what they settle about the conventions, the shot each camera
gives, and with `--move` the pan keys between consecutive marks. When it finds
no mark it prints the stage's fields instead, so the shapes can be corrected.

### Conversation camera instructions (in `fmt_swtor::cnv`)

Movement comes from the conversation, not the stage: a line says which mark it
cuts to ("Set Camera CAMn") and which it pans to, over how many seconds ("Move
Camera To Mark CAMm"). Those field ids are not known either, so `cnv` finds
the instructions by shape: an embedded object holding a mark-shaped name, or
one pairing a mark number or a reference with a duration of 0.05–60 s. A
duration makes it a pan, its absence a cut. A conversation that names its
stage (`stg.…`) reports it as `Conversation::stage`. `tor cnv <name>` prints
the instructions on each node, and `tor cnv --check` counts them.

`cargo run -p swtor_prep --example cnv_cameras -- [conversation part] [--stage
<part>]` reads a conversation, finds the stage it films, resolves the marks
against that stage's cameras, and plays each move as the clip it makes, with
`camera::move_between`. A pan starts at the mark the conversation last cut to.
When no instruction is found it prints the conversation's fields, so the shape
rule can be corrected.

### `jba` (in `fmt_swtor`): skeletal animations

Reads SWTOR's `.jba` clips in the layout the SWTOR Slicers documented for
the 32-bit client: blocks of frames, each bone's keys decoded from packed
numbers (a 48-bit rotation and an optional 32-bit translation), the root's
own motion, and the bone names. `pose_at` blends between frames,
`MorphemeSpace` turns morpheme's Y-up space into KJK's Z-up space, and
`bake` writes KJK-shaped tracks (position offsets from the rest place,
rotations), leaving the facial bones' translations and, by choice, the
root's 180° turn out.

The 64-bit client's files (since game update 7.2.1) have another layout, with
the magic `JAWB`. `read` reads both and chooses on the magic. The 64-bit files
do not name their bones, so `name_bones` names them from the skeleton's
order. The module's notes give both layouts.

### `facefx` (in `fmt_swtor`): lip sync and facial animation

Reads FaceFX archives: `.fxe` anim sets (one per line, curves named after
face graph nodes) and `.fxa` actors (one per body type: the face bones and
their poses, the face graph, the phoneme map). The layout is FaceFX's
archive as the GPL Dragon Age library DAOLib read it (archive version
1710), described in our own words. SWTOR's files are version 1720, so the
reader checks each class version the archive lists and names any it does
not know.

`node_values` evaluates the face graph at a time, `bone_poses` turns node
values into face bone transforms, `bake` writes KJK-shaped tracks for a
head, and `material_values` gives the material target nodes (SWTOR's
animated wrinkles). `FaceSpace` (axis swap and scale) is a guess to check
on a SWTOR head.

### `mat` (in `fmt_swtor`): material files and the texture maps they give a mesh

Reads SWTOR's `.mat` material files (`resources/art/shaders/materials`).
They are XML, and the crate reads them with its own small XML reader. A
material has a shader name (`Derived`), an alpha mode, a cut-off, a
two-sided flag, and a list of inputs. Each input is a texture path or a
number.

- `Material::surface_maps()` gives the mesh's texture maps, field for
  field as KJK's `SurfaceMaps` on the `texture-maps` branch has them. The
  RotationMap (`_n`) is the normal map, in the packed layout with green
  down. The GlossMap (`_s`) is the gloss map.
- `Material::look()` gives the cut-off, blending, two-sidedness, whether
  the material glows whole (`EmissiveOnly`) and whether it is
  recolourable.
- `Material::wrinkles()` gives a head's animated wrinkle maps (`_w`, `_wm`)
  and their numbers.
- `Material::palette()` gives a recolourable material's palette map, mask
  map and default palettes.
- `texture_name` turns a texture path into the name KJK finds the texture
  by. `full_path` turns it into the file to read.

- `surface_maps()` also names the wrinkle map and its mask, and carries
  the recolouring (palette map, mask map, both palettes, and skin's rule
  for a `SkinB` material). These match the `wrinkle`, `wrinkle_mask` and
  `recolour` fields of KJK's `SurfaceMaps`.
- The wrinkle amounts do not come from the material. The viewer reads them
  from the three wrinkle bones of the posed head
  (`viewer::model::wrinkle_amounts`).

How vectors are written in a `value`, and the exact names of the palette
inputs, are guesses to check on a real file. So is the reading of the
`_w` map as four height layers, one a channel.

Plugs into: the SWTOR layer's model builder. For each mesh, it reads the
mesh's `.mat`, sets `MeshIr::texture` from `diffuse()`, copies
`surface_maps()` into `MeshIr::maps`, and serves each named texture.

### `stats`: SWTOR stats as KJK's combat sheet

`sheet_fields(stats, calibration)` gives the `Sheet` fields (abilities,
BAB, HP, FP, defence, attack), the main `Weapon`'s (threat range,
multiplier, damage bonus) and the `Guards` immunity, so that:

- the share of a blow that lands, `(21 + AB − defence) / 20`, equals
  SWTOR's accuracy − defense;
- Mastery changes damage only (melee through STR, which KOTOR adds to
  melee damage; ranged through the damage bonus), with the STR/DEX
  modifiers' effect on attack and defence taken back out;
- crits keep SWTOR's average extra damage (or its chance, by choice);
- armour reduces kinetic and energy only, so internal and elemental damage
  need a damage type the immunity leaves alone.

Also `diminishing` (rating to percent) and `armour_reduction`, both in the
shape of early community formulas, and `NpcRank` health multipliers. Every
coefficient is in `Calibration`, and all of them are placeholders: tune
them against an Esseles fight with a hits-to-kill and damage-per-hit test
like `kjk combat worked`.

### `wheel`: the dialogue wheel's layout and picking

- `layout(wanted_slots)`: six slots, three down each side. A reply takes
  the slot the data gives it, else the first free one in `FILL_ORDER`;
  a seventh reply overflows.
- `Picker::point` and `Picker::stick`: the reply the pointer or stick
  lights, with dead zones that hold a highlight (the power wheel's
  `DEAD_IN`/`DEAD_OUT`) and angle hysteresis.

It follows the power wheel's conventions (`ui::screens::wheel`): bearings
clockwise from up, lengths as fractions of the frame's height. Plugs into a
`ui::screens` wheel screen beside `dialog.rs`. The number keys keep taking
replies in the conversation's order. `BEARINGS` and `FILL_ORDER` are
guesses about how SWTOR numbers its slots: reorder them to match the data.

### `combat`: the mechanics SWTOR's abilities need

Deterministic, like KJK's sim: hit points in hundredths, milliseconds,
no randomness, no floating point. Each piece takes the time and the
facts the sim knows (who was hit, who is in range) and returns events for
the sim to apply through its own damage path.

- `OverTimes`: damage and healing over time, ticking on a fixed beat; a
  reapply from the same source refreshes the count without moving the
  next tick; a cleanse ends one kind.
- `Caster`: cast bars and channels (shortened by alacrity), cooldowns,
  and interrupts that break an interruptible activation and lock its
  ability for a while.
- `Guard`: a guard that moves a share of each blow to the guardian while in
  range. Threat tables and taunts are in `crates/sim` now.
- `can_execute`, `Pool` (Focus, Force, energy, heat; exact per-second
  regeneration), `Stacks` (Centering), `Buffs` (timed and group buffs,
  stacking up to a cap) and `GroundArea` (Salvation, Forcequake).

Some rule numbers, such as the guard's share, are still marked `[verify]`.

### `wwise` (in `fmt_swtor`): sound banks and sounds

- `read_bank`: a `.bnk`'s version and id, its embedded sounds (`DIDX` and
  `DATA`, each a whole `.wem`), its object hierarchy (`HIRC`: type, id and
  payload left whole) and its names (`STID`). Old banks may store an
  object's type in four bytes; the reader tries both layouts and keeps the
  one that accounts for the chunk exactly.
- `read_wem`: RIFF or RIFX `WAVE`, its codec (PCM, IMA ADPCM, Wwise Vorbis,
  Opus, XMA2), channels, sample rate, where the audio is, and its length
  where the file says (Wwise Vorbis's sample count, ww2ogg's reading).

It reads containers, and `to_ogg` rewrites a Wwise Vorbis `.wem` as an Ogg
Vorbis file that an ordinary decoder can play. A sound a
bank only points to is streamed from a loose `.wem` named by its id.

## Not here

Anything that needs the game files or the local tree: node decoding, the `.amx`
animation cue files, the `.fxspec` and `.prt` readers (all three are in
`fmt_swtor`), decoding the audio, merging armour meshes, and anything rendered.
