# Handoff: joining the interface's art to its movies

Written on 2026-12-01 to hand this work to another agent. **The work has
since landed on `main`**: the movie reader and sprite table are in `f8213fa`,
the options window in `292e2de` and the player frame in `2a994eb`. The paths
below are the ones the work used on its own checkout; the code now lives in
`crates/viewer_hud`.

## Where the work is

- Landed on `main`. The separate `/path/to/OpenHero-ui` checkout and its
  `interface` branch are gone.
- The files are `crates/fmt_swtor/src/gfx.rs`, `crates/cli/src/main.rs`
  (`tor gfx`), `crates/viewer_hud/src/uiart.rs` and
  `crates/viewer_hud/src/lib.rs`, plus `data/ui/pictures.txt` and
  `data/ui/sprites.txt`.
- The game install used for every number here:
  `OPENHERO_GAME_DIR="/path/to/Star Wars - The Old Republic"`.
- The 2026-12-01 host could not build the viewer; it used the `kjk-dev`
  distrobox with `CARGO_INCREMENTAL=0`.

## What the interface files are

The game draws its windows with Scaleform. `main_gfx_1.tor` holds 130 DDS
pictures (2048 or 1024 texels a side, DXT5) and 448 `CFX` movies. A movie names
each picture it wants in tag 1009, as a file name such as `bwa_uitexture_41.dds`,
and names each rectangle it cuts from that picture in tag 1008. `fmt_swtor::gfx`
reads all of it, and `tor gfx --layout` prints the stage rectangle and the cut
rectangle of every picture a movie draws.

The archive stores no names, only a hash of each path, and no spelling of a
movie's picture name hashes to an archive entry. That was the wall. A probe of
about 100 spellings for 200 picture numbers (prefixes such as `gfx/`, `art/`,
`resources/art/ui/gfx/`, suffixes `.dds`, `.tga` and none) found zero matches,
so the movie names are the artist's names and the shipped atlases are different
files.

## What this session added

### 1. A join by picture size (`tor gfx --link`)

Tag 1009 declares the size the movie expects. When the interface archives hold
exactly one picture of that size, that picture is the one the movie means.
`tor gfx --link` prints those joins and counts the rest. On the 2026 install it
prints:

```
bwa_uitexture_41.dds          1024x512    321332dba40eb4d8  strip.rainbow
bwa_uitexture_85.dds           512x512    20abe2bb4ec770d3  bg.space.stars
bwa_uitexture_91.dds          128x2048   f1c0fc63c6cf2edd  fx.beam
bwa_uitexture_97.dds          2048x256   14a01b348fb1e2b5  strip.wide.icons
135 picture names asked for by 448 movies: 4 linked by a size only one picture has,
104 matching more than one picture, 27 with no picture of that size
```

The 104 names that match more than one picture are the 77 pictures of 1024 by
1024 texels plus the other repeated sizes. Those names still need a person or
the game to settle them.

`strip.rainbow` and the other names in the right-hand column are the names a
person gave the pictures by eye in `data/ui/pictures.txt`. They describe the
art, they are not official names.

The join was checked against the art, not only the size. Cropping the cut
rectangles `bwaui_lib_textboxes`, `bwaui_lib_buttons`, `bwaui_vendor_window` and
others draw from `bwa_uitexture_41.dds` out of `321332dba40eb4d8` gives whole
icons and frames every time: a blaster pistol, a close cross, a back arrow, a
red warning triangle and three rounded frames, each sitting inside its
rectangle with a margin. A wrong atlas would give fragments of unrelated art.
One crop is worth repeating, because it also checks the naming:
`bwaui_pull_down` names the region at 213,34 (41 by 31 texels) `PullDown`, and
that rectangle cropped from `321332dba40eb4d8` is a complete dropdown button
with its arrow.

### 2. Symbols from tag 56, and named library regions

Tag 56 is the movie's ExportAssets. Its layout is a count, then each symbol's
character id and a name ended by a zero byte. The movie tag names are counted
strings, so this tag is read differently, and `exports_tag` in `gfx.rs` does it.

`Movie::symbols` now holds every exported symbol that owns a region, with the
tag 1008 fill ids its shapes use. `Movie::symbol_of` answers which symbol paints
a region, and `tor gfx --layout` prints it, for example:

```
049ad30d4a69b4e2  bwaui_pull_down                         550x400
  nothing placed here; 4 regions for whichever movie loads it
  bwa_uitexture_41.dds  1024x512
    region   714,254     25x25      fill id 2   symbol PullDownCharacterSheet
    region   213,34      41x31      fill id 13  symbol PullDown
```

Ninety of the 448 movies place nothing on their own timeline. They define
regions and export symbols; the game loads and positions them in code. That is
why a library's regions have no stage rectangle in any file.

### 3. One widget drawn from a real cut

`data/ui/sprites.txt` is a table of cuts, one line per sprite:
`name hash x y width height`. `uiart` reads it, decodes the picture, crops the
rectangle and hands the crop to the HUD. The first line is:

```
slot.frame 321332dba40eb4d8 491 194 28 28
```

That rectangle is what `bwaui_lib_textboxes` cuts from `bwa_uitexture_41.dds` at
stage 34,27. The HUD's ability slots draw it, and fall back to the whole
`frame.rounded` picture when no cut was read.

The viewer prints its counts at start-up, so a screenshot can be told from a
fallback: `ui art: 3 whole picture(s) and 1 sprite cut(s) read`.

## What was checked

- `cargo fmt --all --check` clean.
- `fmt_swtor` 200 tests pass, `cli` 75 pass, `viewer` 26 and 21 pass, all in the
  `kjk-dev` distrobox with `CARGO_INCREMENTAL=0`.
- `tor gfx --link` and `tor gfx --layout` were run on the real install, and the
  cut rectangles were cropped with ImageMagick and looked at.
- A screenshot of the running viewer shows the seven ability slots drawn with
  the cut frame, and the log line above says the cut loaded. It is
  `target/slotcut2.png`, and `target/slotcheck.jpg` puts one slot beside the
  sprite and beside the old picture.

## What was not finished

- **The full-install check of tag 57.** In the 237 movies extracted to `/tmp/ui`
  there are only two tags of code 57, the standard ImportAssets tag, and neither
  parses as an import. The hosts therefore do not statically import a library's
  symbols. A re-extraction of all 448 movies was started and interrupted, so the
  claim is proved for 237 of 448 movies only.
- **Library stage rectangles.** Exported symbol names do appear in host movie
  bodies, inside their action data (`solidMetaFull`, exported by `bwaui_lib_bars`,
  appears in `bwaui_questtracker`), so a host attaches the symbol at run time
  and sets its position in ActionScript. Reading that would need an ActionScript
  evaluator, and no static rectangle exists. As a second check, only 261 of 1360
  library regions have an identical picture and rectangle cut by a movie that
  does place it, so the stage cannot be borrowed from a host that copies the art.
- **The other 104 picture names.** Only four are joined. The rest are atlases of
  one of the repeated sizes and need a comparison with the game, or a content
  test that works better than the ones tried: region-gutter opacity,
  perimeter-versus-interior alpha and outside-region spill all failed to
  separate candidates, because the atlases are packed edge to edge with art.
- Only the ability slots use a cut so far. The window frame, the bar troughs and
  the menu backdrop still draw whole pictures.

## How to run it again

```
distrobox enter kjk-dev -- bash -lc 'cd "/path/to/OpenHero-ui" && CARGO_INCREMENTAL=0 cargo test -p fmt_swtor -p cli -p viewer'

export OPENHERO_GAME_DIR="/path/to/Star Wars - The Old Republic"
./target/debug/tor gfx --link
./target/debug/tor gfx bwaui_pull_down --layout
```

The viewer screenshot needs a frame number and an area:

```
distrobox enter kjk-dev -- bash -lc 'cd "/path/to/OpenHero-ui" &&
  export OPENHERO_GAME_DIR="/path/to/Star Wars - The Old Republic" &&
  timeout 240 env OPENHERO_AREA=4611686041922470000 OPENHERO_SHOT="$PWD/target/ui.png" OPENHERO_SHOT_FRAME=120 ./target/debug/openhero'
```

The `timeout` is required. A viewer run without it can sit on the window for
ever.

## Suggested next steps

1. Settle one 1024 by 1024 name against the game. Take a movie whose cut is a
   recognisable whole widget from a 1024 by 1024 picture, crop that rectangle
   from the 77 candidates, and compare the crops with the widget on screen in
   the game. One confirmed name makes the rest of that atlas's cuts usable.
2. Draw the bar troughs and the menu backdrop from cuts once their atlas is
   known, then delete the whole-picture fallbacks that are no longer needed.
3. Finish the tag 57 count over all 448 movies before stating the library
   finding as a fact about the install rather than about 237 movies.
4. If a host's ActionScript must be read, start with the constant pool around
   `solidMetaFull` in `bwaui_questtracker` and find the `attachMovie` call and
   its init object. That is where a library symbol's position lives.

## Files

- `crates/fmt_swtor/src/gfx.rs`: movie reading. New in this session: `Symbol`,
  `exports_tag`, `region_characters`, `Movie::symbols`, `Movie::symbol_of`, and
  the two symbol tests.
- `crates/cli/src/main.rs`: `tor gfx --link` (`gfx_link`), the symbol column in
  `--layout`, and the usage line.
- `crates/viewer_hud/src/uiart.rs`: `SPRITES`, `read_sprites`, `crop`, the
  sprite load loop and the start-up count.
- `crates/viewer_hud/src/lib.rs`: the ability slot asks for `slot.frame` and
  falls back to `frame.rounded`.
- `data/ui/sprites.txt`: the cut table, with the source of its one line written
  in the comment.
- `/tmp/ui`: throwaway probes (`link.py`, `probe_shapes.py`, `hashprobe.py`),
  the extracted movies, the decoded pictures as raw RGBA, and the screenshots
  used for comparison. None of it is needed to build; `/tmp` will clear it.
