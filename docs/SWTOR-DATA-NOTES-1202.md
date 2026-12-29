# SWTOR data work 12-02: client indexes and environment blends

> **Note:** these are notes from 2 December 2026, not the current state. The
> branch below was merged long ago. The viewer draws environment blends now, and
> `fmt_swtor::scpt` reads the compiled scripts without `SDEF`.
> [`DATA-STATUS.md`](DATA-STATUS.md) says what is read and used today.

Session by Freebuff on 2026-12-02. Everything below was measured against the
local install at
`/path/to/Star Wars - The Old Republic`
(62 GB, 101 `.tor` files, 812,754 entries, 111.99 GB unpacked, `OPENHERO_GAME_DIR`).

Worktree `/path/to/OpenHero-indexes`, branch
`client-indexes`, **not merged, not pushed**. Commits:

- `de6305b` reads the game object index instead of sweeping every entry.
- `d3f16a3` reads the environment blends and corrects how many there are.
- `99c6021` names the blends and counts them from zero.

The audit document `docs/DATA-UNKNOWNS.md` is on this branch and was also
committed to main as `ee5666c`, together with the two example programs that
produced it (`tor_vfs/examples/census.rs`, `cli/examples/readers.rs`).

## The audit, in short

Every archive entry was grouped by its first four bytes and each group
sampled. 723 groups, 771,107 entries read by some reader, 41,647 unread.
The unread families that matter are:

- 37,190 text files starting `!\r\n`: particle system specs and the
  `! Character Specification for <x>_skeleton` files.
- 43,360 UTF-16LE XML: 20,646 `<Appearance>`, 22,591 `<nodeWClasses>`,
  5,930 `<TextureObject>`, 646 `<Palette>`, 51 `<EnvironmentMaterial>`,
  269 map notes, 52 UI control types.
- 2,404 RIFF Wwise streams (2.78 GB, fmt tag 65535).
- 1,196 `SCPT` files of near-max entropy, plus `SDEF`, which pairs with them.
- 448 `CFX` (Flash CS5 art), 359 `Vers`, a few PNG/CWS/GFX.

Myths corrected on the way: the groups named after a number are all `.stb`
string tables; `MAWB` is a Morpheme network; area `.dat`, room `.dat` and
`.acb` bundles share the prefix `18 00 00 00`; a `.tex` is a 387-byte
`<TextureObject>` of sampler settings and the pixels are the `.dds` beside it.

## Client indexes (PINF and PBCK)

`tor gom` used to find the buckets and prototypes by reading the first four
bytes of all 812,754 entries. Two files in `swtor_main_global_1.tor` say
where everything is, so that sweep is gone from that path.

`PINF`, 7,264,953 bytes: a 12-byte header (`PINF`, u16 1, u16 5, u32 not
known), then 726,494 records of ten bytes, then one byte. A record is `0xcf`,
the id as eight bytes big endian, and a kind byte. Ids are strictly ascending,
all distinct, all above `0xe000000000000000`. Kinds: 1 has 10,752 records,
2 has 56,810, 3 has 658,932. That total is exactly the 725,564 objects gom
decodes plus the 930 it does not.

`PBCK`, 7,878 bytes: an 11-byte header then 997 entries of u8 length plus
name (`0.bkt` through `996.bkt`), then one byte `0xd3`.

Paths, found by brute-forcing hashes:

- buckets `/resources/systemgenerated/buckets/<name>`
- prototypes `/resources/systemgenerated/prototypes/<id in decimal>.node`

Kind 1 is the conversations (10,752, the `cnv.` count). The other 715,742
objects are records inside the 997 buckets. What separates kind 2 from kind 3
is still unknown.

Code: `crates/fmt_swtor/src/gom/pack.rs` (`objects`, `buckets`,
`bucket_path`, `prototype_path`, six tests) and `gom_sources` in
`crates/cli/src/main.rs`. The index files are found by reading the first bytes
of `swtor_main_global_1.tor`'s 12,951 entries only. Verified against the
install: the index route prints 997 buckets, 10,752 prototypes, 725,564
objects decoded, 930 not, 7,684,058 fields agreeing with the schema and none
disagreeing, which is identical to the old sweep, in 9 seconds. The sweep
remains as the fallback when an install has no index.

## Environment blends

The audit said 20,760 environment material files. That was the size of the
whole UTF-16LE group. Reading every file in it gives 20,646 `<Appearance>`
files, 51 `<EnvironmentMaterial>` files and a handful of others, so the blend
feature is 51 small files (388 to 167,652 bytes).

A blend is UTF-16LE XML, root `<EnvironmentMaterial enableCreviceMap="False">`,
with four children:

```
<BlendDiffuse refType="weak_relativePath[.tex]" type="texture">art\static\area\str_stronghold\env\str_env_dro_wet_envblend_d.tex</BlendDiffuse>
<BlendNormal  ...>..._n.tex</BlendNormal>
<EnvBlendParams1 type="vector4">12,0.699999988079071,0,0.170000001788139</EnvBlendParams1>
<EnvBlendParams2 type="vector4">4,3,0.100000001490116,1</EnvBlendParams2>
```

The `.tex` names are sampler objects and the pixels are the `.dds` of the same
stem beside them. Blends that share the same two textures still carry
different numbers, so the numbers tune one surface rather than describe the
picture. The meaning of the two four-number pairs is still unknown.

**Where a blend lives.** `/resources/art/shaders/environmentmaterials/<name>.emt`.
That folder is spelled out in the client's own string table inside
`swtor/retailclient/swtor.exe`, with `emt` immediately after it. Eight names
were hashed against eight blends found by sweeping and every one matched.

**How a surface picks one.** An area's `area.dat` carries the names of the
blends it may use, in order, as plain ASCII strings. A name is a blend when
the `.emt` exists in the install. Each settings block (section 3) then holds
`envmaterial_index`, which counts that list **from zero**.

The housing gallery (`4611686350479757000`) is the ground truth. Its list is
`0 str_strongholds_blank_envblend`, `1 str_dro_wet_env_blend`,
`2 str_yavin_moss_01_envblend`, `3 str_env_tat_sand_envblend`,
`4 str_env_nar_grime_envblend`. Its rooms read 1 for Dromund Kaas, 2 for
Yavin, 3 for Tatooine and 4 for Nar Shaddaa, and its interiors read 0, the
blank. Khar Shian (`4611690224900330001`) lists two, its own
`ter_khar_rock01_snow_blend_01` and a reused `elo_env_snow`, and its rooms
read 0 and 1.

Across the 282 named areas, 42 list at least one blend and the 51 names come
out exactly, so every blend is accounted for. Names are per area and are never
derived from the texture: Makeb lists eleven (`mak_blend_moss_med` through
`mak_mining_small_rocks`), Ossus four snow and dirt blends, Dantooine mixes
its own with Elom's and Zakuul's, Hutta and Karagga's Palace list `default`,
and Scum and Villainy reuses the `art/test/bcloward` blends.

Orderings checked and rejected: hash order, archive position, alphabetical by
name or by texture, the texture path's hash, file size, and the parameter
values.

Code: `crates/fmt_swtor/src/envmat.rs` (`Environment::read`, `parse`,
`texture_of`, `FOLDER`, `path`, `names`, nine tests). CLI: `tor envmats <area id>`
prints an area's blends in index order with their textures and numbers, and
`tor envmats --areas` does it for every named area.

## Build and run

```
cd "/path/to/OpenHero-indexes"
CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="/path/to/OpenHero/target" \
  cargo build --release -p cli
export OPENHERO_GAME_DIR="/path/to/Star Wars - The Old Republic"
"/path/to/OpenHero/target/release/tor" gom
"/path/to/OpenHero/target/release/tor" envmats 4611686350479757000
```

Run `tor envmats --areas` from the worktree, because it reads `data/areas.txt`
relatively. Tests: `cargo test --release -p fmt_swtor -p cli` (208 and 75 pass
at `99c6021`).

## Traps

- The `tor` and example paths contain spaces, so quote them. An unquoted `$T`
  silently fails with "No such file or directory".
- `tor extract` takes one path per call; extra arguments are ignored.
- A full sweep of all 812,754 entries costs about seven minutes. Do it once
  and save the result.
- `tor areas`, `tor materials` and friends need `data/areas.txt`, so run from
  a directory that has `data/`.
- The kinds cache in `~/.cache/OpenHero/kinds-*.bin` is about 499 MB. A saved
  id map from `PINF` could replace it; not done.
- The shared memory notes were rewritten around 09:01 on 12-02 by another
  writer, which dropped two edits from `swtor-local.md` and `MEMORY.md`. They
  were re-applied. If a note seems missing, check for a second writer or a
  memory sync run.

## What is left

1. Draw a blend. The viewer already draws room geometry and reads areas; a
   material now needs its area's index, its blend's two maps, and a second
   sample blended over the base colour. The parameters are the unknown in the
   shader.
2. Learn what the two four-number pairs do, and what `enableCreviceMap`
   reads when true. Compare blends that share textures but differ in numbers.
3. Read the 20,646 `<Appearance>` files, the real occupant of the UTF-16 group.
4. Decode `SDEF` (2,392 records of 16 bytes, two per `SCPT`) and use it on
   `SCPT`, the last unexplained client container.
5. Replace the kinds cache with a map built from `PINF`.
