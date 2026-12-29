# The movie writer: movies and elements the game does not have

**Status: the tag writer and the splicer are built and tested; nothing else in
the workspace calls them.** `crates/fmt_swtor/src/swf.rs` writes the game's own container
(`Movie`, `picture`, `piece`, `solid`, `text`, `sprite`, `place`, `export`,
`show_frame`, `nine_slice`, `build`) and splices a block into one of the game's
movies (`insert`, `highest_character`); its ten tests read every byte back
through `swf` — the crate Ruffle itself parses with — and through `gfx`.
Nothing splices at load. `flash_hud` adds windows another way: a small
movie of its own loads the game's widget libraries
(`crates/flash_hud/src/manifest_swf.rs`), and Rust code builds the window inside
the running player. [FLASH-MENU-INJECTION-REFERENCE.md](FLASH-MENU-INJECTION-REFERENCE.md)
describes that.

A window we write ourselves is not drawn this way. It is Bevy UI over the
interface's pictures, which is [`docs/UI-PARTS.md`](UI-PARTS.md): no player, no
ActionScript, no layout in stage coordinates. What a movie is still the right
tool for is **an element inside one of the game's windows**, where the game's
own movie is the only statement of where that window's parts sit.

- [1. What the interface gives us](#1-what-the-interface-gives-us)
- [2. The elements, and the one join that works](#2-the-elements-and-the-one-join-that-works)
- [3. What the writer expresses](#3-what-the-writer-expresses)
- [4. Injecting into a movie that already exists](#4-injecting-into-a-movie-that-already-exists)
- [5. What is proved, and what needs a screen](#5-what-is-proved-and-what-needs-a-screen)
- [6. What the writer does not do](#6-what-the-writer-does-not-do)
- [7. Open questions](#7-open-questions)

## 1. What the interface gives us

| what | where it is | read by |
|---|---|---|
| 130 texture sheets, 2048 or 1024 a side, DXT5 | `main_gfx_1.tor` | `swtor_world::ui::textures` |
| 448 movies (`CFX` 10) | the same archive, `/resources/gfx/gfx_production/<name>.gfx` | `fmt_swtor::gfx`, `tor gfx` |
| the rectangle each movie cuts from which sheet, and the symbol that paints it | tag 1008, tag 56 | `Movie::regions`, `Movie::symbols`, `tor gfx --layout` |
| the picture each widget asks for, by the artist's name | tag 1009 | `Movie::images` |
| 16 vector fonts in one library | `/resources/gfx/fonts/swtor_fonts.gfx` | `flash_hud::load_game_ttf`, `flash_hud::register_font_library` |
| interface colours, by name and hex | the `guiColorTablePrototype` record | `GameData::colour_table` |
| every window's anchor, offsets, scale and switches | `/resources/gfx/profiles/default.xml` | `GameData::profile`, replayed by `FlashHud::apply_profile` |
| the interface's own words | `/resources/<lang>/str/gui/*.stb` | `GameData::string`, `loc:` keys through `TEXT_TRANSLATOR` |
| a running Scaleform player | `third_party/ruffle` | `FlashHud` |

Every movie the HUD plays is fetched through **one function**, `GameData::movie`
(`crates/flash_hud/src/game/mod.rs`): Ruffle asks for a file name, the hook in
`flash_hud/src/lib.rs` hands the name to it, and it converts the install's movie
on the way. Anything that adds to a movie has exactly that one place to do it.

The game's windows are placed by **data**, not by code: the profile's
`handleGUIOptionChange` calls move each component, which is how the same
`ui_hud` fits 1080 and 1440 and how a dragged window keeps its place. That is
why a piece added to a window belongs inside that window's movie rather than
pasted over the frame.

## 2. The elements, and the one join that works

An "element" is a rectangle of one of the sheets: the well behind a button, the
nine parts of a frame, a scroll arrow, a tab. The movies already carry those
rectangles, and the name of the sheet each one is cut from
(`bwa_uitexture_41.dds`). The code reads a sheet by that name, from
`/resources/gfx/gfx_production/` (`GameData::picture`, `viewer_hud::uiart`).

The route in use is **the movie and the piece**. `data/ui/sprites.txt` holds
`name movie part`, where the part is a symbol the movie exports or the size of a
cut it places. `viewer_hud::uiart` reads the movie, finds the piece, and crops
it from its sheet. One of its lines is the frame the ability slots draw:

```
slot.frame bwaui_lib_textboxes 28x28
```

The table holds no rectangle, because a game update packs the sheets anew and
the movie always says where the art now sits.

The rectangles are read, not guessed:

```
tor gfx bwaui_pull_down --layout
049ad30d4a69b4e2  bwaui_pull_down                         550x400
  nothing placed here; 4 regions for whichever movie loads it
  bwa_uitexture_41.dds  1024x512
    region   714,254     25x25      fill id 2   symbol PullDownCharacterSheet
    region   213,34      41x31      fill id 13  symbol PullDown
```

`PullDown` at 213,34 is a complete dropdown button with its arrow, and the
rectangle is the game's own. `docs/UI-PARTS.md` §4 turns such a region
into a sprite-table line and uses it in a Bevy window; this document uses the
same piece inside a movie.

## 3. What the writer expresses

A movie is built from pieces in memory and goes through the same converter as
the game's (`convert` writes each cut as a `DefineBitsLossless2` and drops the
three Scaleform tags). The writer speaks the game's container so that this
holds, and so that what it writes can be spliced into a game movie.

```rust
use fmt_swtor::gfx::Rect;
use fmt_swtor::swf::{label, nine_slice, Inset, Movie, Place};

let mut bar = Movie::new(320.0, 40.0, 30.0).named("openhero_bar");
let sheet = bar.picture("bwa_uitexture_41.dds", 1024, 512);

// A frame that stretches without stretching its corners.
let corner = Rect { x: 491.0, y: 194.0, width: 28.0, height: 28.0 };
let area = Rect { x: 0.0, y: 0.0, width: 320.0, height: 40.0 };
for place in nine_slice(&mut bar, sheet, corner, area, Inset::all(9.0), 1) {
    bar.place(&place);
}

// A dark backing and a label in the game's own font.
let back = bar.solid(320.0, 40.0, [10, 12, 16, 235]);
bar.place(&Place::new(20, back, 0.0, 0.0));
let title = bar.text((300.0, 20.0), &label(15.0, "loc:5:targetbar"));
bar.place(&Place::new(21, title, 10.0, 6.0));
bar.export("openhero_bar", back);
bar.show_frame();

let gfx: Vec<u8> = bar.build();      // a CFX, like the install's own
```

What each call becomes:

| call | tag | what it is |
|---|---|---|
| `picture` | 1009 | the sheet asked for, by the name the game's movies use |
| `piece` | 1008 + 22 | one cut, and a shape that draws it one texel to a pixel |
| `solid` | 32 | a `DefineShape3` of one colour |
| `text` | 37 | a `DefineEditText` naming `SWTOREuro` as a device font class |
| `sprite` | 39 | elements held together, one frame |
| `place` | 26 | where and at what scale, with a depth, a name and a clip depth |
| `export` | 56 | the name ActionScript gets it by |
| `show_frame` | 1 | the end of a frame |
| `named` | 1000 | the movie's own name, never written into an injected block |

Two properties of the game's own shapes make this practical, and both are
copied rather than invented. A cut's fill is **clipped** (`0x41`), so scaling it
samples only inside the cut — a nine-sliced edge cannot bleed in the atlas's
neighbouring art. And the fill's matrix scales texels to twips at 20, so a piece
drawn at its own size is exactly the art's size, and a stretched edge is a
placement matrix, not a resampled picture.

**Text and colour come from the game, not from the definition.** A field names
`SWTOREuro` (or `Trajan Pro 3`, `Fraktur`, any of the sixteen) as a *font class*,
and Ruffle resolves it through the device fonts `flash_hud` registers from
`swtor_fonts.gfx`; nothing is embedded, so a movie does not carry the game's
fonts and does not go stale when a patch updates them. A field's initial text
can be a `loc:<id>:<table>` key, which `TEXT_TRANSLATOR` replaces from the
install's own `str/gui` tables, and a field with a variable name can be written
later from Rust:

```rust
hud.set("_root.openhero_bar.title", "text", Value::String("Roster".into()));
```

Colours are read from `GameData::colour_table` rather than written as hex, so a
movie follows the game's palette and a patch that recolours the interface
recolours it too.

A movie built this way is visible to the reader the tools already use: `gfx::read`
reports its pictures, regions, cuts and exported symbols exactly as it does for
the install's own movies. That is how the writer is tested, and how a new movie
is checked without opening a window.

## 4. Injecting into a movie that already exists

The override folder can replace a `.gfx`, but that is the wrong tool for an
addition: a rebuilt movie would ship the game's own art, and would stop matching
the moment a patch changes the window. Injection is the other way round — the
game's bytes stay, ours are added, and the movie is still the install's.

`insert(movie, block, frame)` does it at the tag level: it inflates the movie,
copies its tags unchanged and in order, and splices the block in before the
show-frame that ends the chosen frame (frame 1 by default). If the movie has
fewer frames than asked for, the block goes before the end tag with as many
frames added as it needs, and the header's frame count is raised.

```rust
use fmt_swtor::gfx::Rect;
use fmt_swtor::swf::{highest_character, insert, Movie, Place};

let host = install.read("/resources/gfx/gfx_production/bwaui_menubar.gfx")?;
let base = highest_character(&host)? + 1;

let mut block = Movie::new(320.0, 240.0, 30.0).first_character(base);
let sheet = block.picture("bwa_uitexture_41.dds", 1024, 512);
let button = block.piece(sheet, Rect { x: 213.0, y: 34.0, width: 41.0, height: 31.0 });
block.place(&Place::new(90, button, 240.0, 2.0).named("openhero_button"));
block.export("openhero.button", button);

let patched = insert(&host, &block.tags(), 1)?;   // the game's movie, plus ours
let swf = convert::convert(&patched, |name| picture(name))?;
```

The pieces that make it safe, each of which has a test:

- **Character ids do not collide.** A movie's dictionary is keyed by the id a
  shape, sprite or picture claims. `highest_character` reads every defining tag
  (including the game's 1008 and 1009), and `first_character` numbers the block
  above it.
- **Frame 1 is the place to add to a window.** A window that already exists is
  on screen; a block added to a later frame is only seen if the movie loops
  there. The tests check the block lands before the host's first show-frame and
  that the host's own cut still draws.
- **Depths and clip depths are ours.** A placement names its depth; a clip depth
  masks everything under it, which is how a scrolling list's rows are cut at the
  frame's edge without a new shape.
- **Splice before conversion, not after.** A block spliced into the `CFX`
  carries tag 1008 and 1009 for its cuts, which is what `convert` wants; a block
  spliced into an already-converted SWF must not, and must place
  `DefineBitsLossless2` itself. The two are not interchangeable, and the order
  is what keeps a block's art on the one path tested against the install. The
  block never carries a name tag either: a name inside a spliced movie would
  rename the host.

This part is a proposal. The splice belongs in the same seam as everything else, `GameData::movie`, on
the install's movie before it is converted — so a block's cuts come out as
bitmaps through the same path as the host's own:

```rust
let converted = self.read(&format!("{GFX}/{stem}.gfx")).and_then(|bytes| {
    let bytes = patch(&stem, bytes);                 // new: the block, if any
    match convert::convert(&bytes, |p| self.picture(p)) { /* as today */ }
});
```

`patch` is a small table of `stem -> block`, read once from a data folder and
from mods. Nothing else in the HUD changes: every `loadMovie` in the game's own
ActionScript passes through it, including the components `ui_hud` loads.

## 5. What is proved, and what needs a screen

`cargo test -p fmt_swtor` runs ten tests over the writer, and each checks a
different property:

| test | what it proves |
|---|---|
| a movie reads back as the pictures, cuts and symbols | `gfx` (an independent reader) finds our picture, region, cut and exported symbol |
| a placed piece stretches by its placement | the cut stays the source rectangle; the stage rectangle follows the matrix |
| a nine-slice draws nine pieces | nine placements, corners at their own size, middle stretched, no repeated cut |
| a text field is the game's own font | Ruffle's reader returns `SWTOREuro`, the size, colour, align, variable and text |
| a solid shape is four straight edges | Ruffle's reader sees one colour fill and four edges that close |
| a piece's shape fills its region | the bitmap fill names the region and scales texels at 20 |
| an injection keeps the host's tags | the host's cut still draws; the block is before frame 1's show-frame |
| an injection past the last frame | the frame count is raised and the movie still reads |
| a block above the host's ids | character numbering starts where the host ends |
| a movie with no frame | it still has one, and reads |

What is **not** proved here: that Ruffle draws it. This host has no GPU, no
install and no `ruffle_core` build, so nothing in this session saw a pixel. The
first person at a machine should run the viewer with a
temporary block injected into `bwaui_menubar`, and look at three things in
order: the frame's cut lands in the window's corner, the label is in `SWTOREuro`
and reads a real `str/gui` string, and the element moves with the window when
the profile is applied. If the text shows but the art is magenta, the picture
lookup in `GameData::picture` is the reason, not the writer.

## 6. What the writer does not do

- **ActionScript.** Tag 12 and button records (tag 34) are not written, so a
  movie made with this draws and does not respond. A click is answered by the
  host, which knows the rectangles it authored, or not at all. Writing
  `constantPool`/`push`/`callMethod` is the one piece of the interface's own
  machinery this design has not built, and nothing needs it while the windows
  we own are Bevy.
- **A bitmap splice into a converted SWF.** It is the same splice at the
  plain-SWF level, with the block writing `DefineBitsLossless2` instead of a
  1008/1009 pair, and it is deliberately not built: the `CFX` route covers
  everything the writer is for and keeps one authoring model.
- **Our menus.** The settings screen is Bevy UI over the same
  pictures ([`docs/UI-PARTS.md`](UI-PARTS.md),
  [`docs/UI-SETTINGS.md`](UI-SETTINGS.md)): it needs a plate per row, a tint per
  state and a click per rectangle, and Bevy has all three with no player.

## 7. Open questions

- Whether any of the writer is needed at all. Every window we own is Bevy; the
  remaining use is a piece inside a game window, and that is worth building only
  when there is a piece worth adding.
- Whether `data/ui/sprites.txt` is the right home for the element catalogue once
  it is a few hundred lines, or whether elements want their own file with the
  movie and symbol each came from (a symbol name is how a library region is
  asked for by name).
- Whether a nine-sliced frame should be nine shapes (as now, one per piece) or
  one shape with nine fills. The second is fewer characters and the same pixels;
  nothing needs it yet.
