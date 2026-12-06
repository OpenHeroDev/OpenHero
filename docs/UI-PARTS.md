# The menu's parts, without Flash

**Status: design.** This is the route for every window we draw ourselves: the
interface's own pictures, composed by Bevy's UI, with no Scaleform player
involved. [`docs/UI-SETTINGS.md`](UI-SETTINGS.md) is the first window on it, the
settings and debug screen. [`docs/UI-MENUS.md`](UI-MENUS.md) is the movie
writer, and it is not this route: it is for adding a piece inside a window the
game already draws, where the game's movie is the only statement of where that
window's parts sit.

Why not a movie for our own windows? Because the hard part of the movie route
is not the art, it is authorship: a movie needs an AVM1 writer for anything
interactive, a placement for every element, and a coordinate system that only
agrees with the game while the stage is unscaled. Bevy UI has all three
already, and the art it needs is sitting in the archive as ordinary textures
that `uiart` already decodes and crops today.

- [1. What each route costs](#1-what-each-route-costs)
- [2. Where the art is](#2-where-the-art-is)
- [3. The kit](#3-the-kit)
- [4. Getting a rectangle out of a movie](#4-getting-a-rectangle-out-of-a-movie)
- [5. Slicing](#5-slicing)
- [6. Composing the window](#6-composing-the-window)
- [7. Mods](#7-mods)
- [8. What this route does not give](#8-what-this-route-does-not-give)
- [9. What is not verified](#9-what-is-not-verified)
- [10. Build order](#10-build-order)
- [11. Open questions](#11-open-questions)

## 1. What each route costs

| | a movie, for a game window (`UI-MENUS.md`) | this route, for ours |
|---|---|---|
| the art | cuts from the same pictures | the same pictures, the same cuts |
| layout | authored in the movie, in stage coordinates | Bevy nodes, in pixels |
| hover, clicks | AVM1 button records or `DoAction`, a bridge call per click | `Interaction`, for free |
| text | `DefineEditText`, or Bevy text over the movie | `Text`, in `SWTOREuro` |
| a change | rebuild the movie and re-render, or script it | re-run one update system |
| a player | one per window, 13 ms to start, 15–45 ms a frame | none |
| mods | replace the `.gfx` override by name | replace the picture, or the slice table row |
| works with no movie support | no | yes — DDS decode only |
| fails to | magenta checker where the writer is wrong | the flat panel the HUD draws today |

The two are not exclusive, they answer different questions. A movie is the way
to *reproduce* a game window we did not write, where the game's own movie is the
only statement of where things go and of how they move with the profile. This
route is the way to build a window of our own, and it is the one the other two
documents point at.

## 2. Where the art is

`main_gfx_1.tor` holds 130 DDS pictures — DXT5, 1024 or 2048 texels a side —
and 448 Scaleform movies. The pictures are the art; the movies are one
statement of how to cut it up.

- `data/ui/pictures.txt` names all 130 by eye (`window.frame`,
  `panel.tall.blue`, `bars.buttons`, `keys.round`, …), each with the path hash
  the archive stores it under. `tor ui --check` reads the table against the
  install.
- `data/ui/sprites.txt` holds cuts: `name hash x y width height`, a rectangle
  in the picture's own texels. `tor gfx <movie> --layout` gives the rectangles
  and `tor gfx --link` the picture they belong to, so every cut below is one
  the game itself draws. The table names a window body (629,254 27×27, which
  `bwaui_alliance_window` stretches across 519 by 708), a row cell and a row
  bar, a button plate and the three-slot button frame, a pulldown face and the
  pointed tab. `slot.frame` is still the rounded frame the ability slots draw.
- `data/ui/slices.txt` holds nine-slice insets: `name left right top bottom
  [tile]`, in the decoded picture's own texels. A name with a row there is
  drawn by `NodeImageMode::Sliced`, so a 27-texel window body or a 28-texel
  button keeps its corners at any size; a name without one is stretched, as
  before. The numbers were read from each picture's alpha channel, edge by
  edge, not guessed.
- `viewer_hud::uiart` decodes a named picture (`dds::read_capped`, at most 1024
  a side), crops a sprite's rectangle out of it (`crop`), and hands Bevy an
  `Image`. A missing name is not fatal: `art.get` answers none and the widget
  keeps its flat fill.
- `tor ui --sheet <file>.ppm --numbered --tile 160 --columns 6` draws contact
  sheets of the pictures, which is how the names were read off in the first
  place.

One movie name is linked to a picture with certainty, and it happens to be the
one that matters most: `bwa_uitexture_41.dds` (1024 by 512) is
`321332dba40eb4d8`, named `strip.rainbow` in the table although it holds the
`bwaui_lib_buttons` / `bwaui_lib_textboxes` / `bwaui_pull_down` widget art. Its
rectangles were cropped and looked at: three rounded frames, a close cross, a
back arrow, a warning triangle, a dropdown with its arrow, a blaster pistol.
That is a menu kit by itself.

The other 131 of the 135 names the movies ask for are not joined: no spelling
hashes to an archive path, and a size alone matches several pictures for 104 of
them. The parts route does not need them joined to start, because it can name
the art it wants out of `pictures.txt` and cut by a rectangle a person has
seen.

## 3. The kit

Every part below is a picture or a cut the HUD can already load, with the flat
fallback it should use when the name or the cut is missing. The rectangles come
from `tor gfx <movie> --layout` (§4).

| part | art | where it comes from | fallback |
|---|---|---|---|
| window | `window.frame` (2048×1024), nine-sliced | `PICTURES` already loads it | the panel's flat fill |
| wide window | `window.frame.wide` | a table row and one more name in `PICTURES` | `window.frame` |
| inner plate | `plate.grey`, `panel.tall.blue` | either decodes whole | `BackgroundColor` |
| row plate | a rounded frame cut from `321332dba40eb4d8` | `sprites.txt` row, from a `--layout` rect | `frame.rounded` whole |
| row highlight | the same plate, tinted | `ImageNode::color` | a brighter flat fill |
| tab on / off | `frame.pill`, `frame.rect.white` | whole pictures | plate with a border |
| button well | `bwaui_lib_buttons` regions | cuts from the widget atlas | `bars.buttons` whole |
| arrows | the `PullDown` character sheet region (25×25) and the back-arrow cut | cuts from the widget atlas | the text `<` and `>` |
| close, warning | the cross and the triangle cuts | cuts from the widget atlas | text `x`, `!` |
| key cap | `keys.round`, `keys.keypad` | whole pictures | the key's text |
| icon | `icons.controls`, `icons.classes`, `icons.abilities`, `icon.warning` | whole pictures, or cells once named | none |
| tick (checkbox) | no known art | — | a 10-pixel `frame.rect.white` square at 40% |
| scroll track, thumb | `bar.strip.thin`, `keys.round` | whole pictures, unverified | no scrolling (the page fits) |
| text | `SWTOREuro` | `flash_hud::load_game_ttf`, applied to every new `TextFont` by `apply_game_ui_font` | Bevy's default font |
| tint | the game's colour table | `flash_hud::game::GameData::new(install).colour_table()`, name/hex pairs, no player; read in `openhero` and handed to `viewer_hud` as a resource | the HUD's own palette |

Two entries in that table are worth calling out because they carry the route:

- The **colour table** is read from a bucket (`guiColorTablePrototype`), not
  from a movie: `GameData::new` takes an install and `colour_table` answers
  `name, hex, name, hex`. A Bevy-only menu can use the game's own names and
  values for text, highlights and fills.
- The **font** is already in Bevy. `openhero/src/flash.rs` extracts
  `SWTOREuro` from `swtor_fonts.gfx` at start-up and installs it on every new
  `TextFont`, so a menu's text is the game's font with no further work.

## 4. Getting a rectangle out of a movie

This is the one place the movies are still needed, and only as an index. A
movie says which rectangle of which picture a widget is, and the game has
already had someone place it:

```
./target/debug/tor gfx bwaui_pull_down --layout
049ad30d4a69b4e2  bwaui_pull_down                         550x400
  nothing placed here; 4 regions for whichever movie loads it
  bwa_uitexture_41.dds  1024x512
    region   714,254     25x25      fill id 2   symbol PullDownCharacterSheet
    region   213,34      41x31      fill id 13  symbol PullDown
```

`tor gfx --link` says which archive picture a movie's name is, where a size
settles it. Together they give a `sprites.txt` line exactly:

```
menu.pulldown 321332dba40eb4d8 213 34 41 31
```

Naming the cut after the widget rather than after the movie keeps the table
readable and lets a mod override by name, the way `slot.frame` already works.
Nothing else is needed: no stage rectangle, no `attachMovie` position, no
ActionScript. The layout is ours; only the art comes from the game.

Two small tools would make the table pleasant to grow, and neither exists yet:

- `tor ui --png <name> [--out <file>]` — write a picture, or a `sprites.txt`
  cut, as a PNG, so a person can look at the art without the game. Today
  `--sheet` writes a `.ppm` contact sheet and nothing writes a single picture.
- `tor ui --edges <name>` — print, for each side, the texel at which the alpha
  stops being the constant border, which is the slice inset of §5 without
  eyeballing a picture. `window.frame`'s corner is a number this way, not a
  guess.

## 5. Slicing

Bevy 0.19 has nine-sliced UI images:

```rust
ImageNode {
    image: art.get("window.frame").unwrap(),
    image_mode: NodeImageMode::Sliced(TextureSlicer {
        // `min_inset` is (left, top) and `max_inset` is (right, bottom).
        border: BorderRect {
            min_inset: Vec2::new(28.0, 24.0),
            max_inset: Vec2::new(28.0, 24.0),
        },
        center_scale_mode: SliceScaleMode::Stretch,
        sides_scale_mode: SliceScaleMode::Stretch,
        max_corner_scale: 1.0,
    }),
    ..default()
}
```

The insets are in **texels of the texture Bevy holds**, which is the decoded
picture, not the archive's: `read_capped` halves anything over 1024 a side, so
`window.frame` arrives 1024 by 512 and a 56-texel corner in the archive is 28
here. A 2048-wide window drawn at 660 pixels is drawn at half its texels
already, so the halving costs nothing visible; the insets just have to be
written in the decoded size.

The insets belong in a table, not in code, for the same reason the sprite
rectangles do: a person measures them, a patch can move them, and a mod may
want another picture behind the same widget.

```
# data/ui/slices.txt
# name left right top bottom [tile]
window.body   9 9 9 9
row.grid      4 4 4 4
row.strip     6 6 6 6
btn.frame     9 9 9 9
btn.icon.frame 9 9 9 9
```

Four numbers in that order, because a person measuring a frame reads the
sides, and the two `Vec2`s are a detail of Bevy's type: `left` and `top` are
`min_inset`, `right` and `bottom` are `max_inset`.

Those five rows are what the settings window draws today. `window.body` is the
27 by 27 cut the game stretches across a whole window; the two row plates are
the cell and the bar the game draws list lines with; the button plates are the
one the character-select button bar uses and the `btnWithIcon` frame. The
window's rows, the plate behind the cursor's row and the point beside it all
come from these tables, and a missing name falls back to the flat panel.

`tile` asks for `SliceScaleMode::Tile { stretch_value: 1.0 }` on the sides
instead of a stretch, for art whose edge is a repeating pattern (`bar.strip.*`,
`panels.machine`); the centre is always stretched. The reader mirrors
`read_sprites`: a comment starts at `#`, a name is letters, digits, `.`, `_` or
`-`, a bad line is reported with its number and never skipped. The loader
refuses a row whose insets meet inside the art it names, and one test per
namespace keeps the tables honest: every `slices.txt` name must be a picture
or a sprite the HUD loads.

The rest is Bevy's own layout. An entity with a `Node` and an `ImageNode` is an
image: give it `width`/`height` or let flex size it. Put `Text` children in it
and set the row's `justify_content` and `align_items` to place them. Nothing
about the scale of the window has to be coordinated with anything else.

## 6. Composing the window

The settings panel in `viewer_hud` is already a Bevy node tree — `menu_frame`
spawns a 660 by 620 `Node`, a backdrop image and the row texts. The parts route
is a change inside that function, not a new subsystem:

- `backdrop(f, art.get("window.frame"), tint)` becomes a nine-sliced
  `ImageNode` in the same place. That alone makes the window frame the game's.
- Each row becomes a `Node` with a plate image and a `Text` child, so the text
  and the plate share a rectangle and the plate can be tinted.
- A row's state is already in `viewer_hud::Menu { rows }`: the cursor is the marked
  line. Highlighting becomes "tint the plate of row `cursor`", which is one
  query over `Part(Kind::MenuRow(i))`.
- Mouse: a row is a `Button` with `Interaction`, and Bevy's picking answers
  hovered, pressed and clicked for the exact rectangle the layout gave it. The
  talk wheel already works this way (`Interaction` per choice,
  `RelativeCursorPosition` for the wheel), so this is the project's own idiom
  rather than a new dependency.
- Paging: `Display::None` on the pages that are not shown, and `Overflow::clip` on the window so a long page cannot paint outside it. That is what the settings window does now: `MENU_PAGE` rows at a time, the page chosen by the cursor's row, the header pinned above it, and a line under the last row saying which rows are showing. The window is content-sized up to 90% of the screen, so no list of bindings can run off the bottom edge. The flat panel's one-pixel border is gone from that window, because with the art behind it the only thing it added was a pale line round the art.
- A click calls the same `Menu::nav`/`Menu::capture` the keys call. The model
  does not know a mouse exists, and every debug and scripted path is unchanged.

That leaves nothing to keep in step by hand: no hit table beside the layout (the
node's rectangle is the click), no render per change (an update system rewrites
a `Text` and a tint), and no stage-scale question, because Bevy UI is already in
pixels.

## 7. Mods

Everything a window is made of is data in `data/ui`, so a mod restyles it
without code:

- **A picture.** `pictures.txt` maps a name to the hash of the archive entry;
  a mod package's own `pictures.txt` points the name at art it ships, the way
  a package replaces any other data.
- **A cut.** `sprites.txt` gives a name a rectangle of a picture, so a mod can
  re-cut an atlas without redrawing it.
- **A slice.** `slices.txt` gives a name its nine-slice insets, so the same
  picture can be a hard-cornered plate in one theme and a soft one in another.

The layout stays ours, which means a restyle cannot move a control out of
reach: worst case a mod picks art that reads badly against the text, and the
player sees that immediately. How packages are declared and loaded is
`docs/MODS.md`; nothing here is game content, so a menu's art can ship in a
package without breaking the project's rule.

## 8. What this route does not give

- **The game's geometry.** The movies also say where a widget sits; using the
  parts route for a window the game owns means measuring that yourself, and
  then the movie route is the better answer. For our own window there is no
  geometry to match.
- **The 104 unsettled picture names.** The kit in §3 is small on purpose: the
  verified atlas plus a handful of whole pictures. Reaching further into the
  art means naming more atlases, which is the handoff's unfinished work
  (`docs/UI-ART-HANDOFF.md`), not a UI decision.
- **Vector widgets.** A movie can draw a solid rectangle as a shape with no
  picture behind it. The parts route has no shapes, only pictures and flat
  fills; anything the game draws as a shape will want a cut or a colour.
- **Animated states.** A button that lights up on hover is a second cut and a
  colour change here, not a movie animation. That is enough for a menu and not
  enough for a game HUD.

## 9. What is not verified

The repository ships no game data, and this host has no install, so nothing on
this page was drawn. What is code-checked: `uiart`'s decode, crop and texture
path; `read_capped`'s halving; `art.get`'s silent fallback;
`apply_game_ui_font`; `GameData::colour_table`'s install-only construction;
`menu_frame`'s node tree; `Interaction`/`RelativeCursorPosition` in the talk
wheel. What is documentation-checked: Bevy 0.19.1's `NodeImageMode::Sliced`,
`TextureSlicer`, `BorderRect` and `SliceScaleMode`, from its own docs.

What would need a real install to check: which picture is which widget beyond
the four joined names and the widget atlas; whether the checkbox and the
scrollbar exist at all; what `window.frame`'s true corner inset is; and whether
the tinted plate reads as a highlight against the art's own glow. The last two
are `tor ui --edges` and one screenshot away.

## 10. Build order

1. **`data/ui/slices.txt` and its reader.** Done: `read_slices` sits beside
   `read_sprites`, the table ships with five rows measured from the art's
   alpha, and tests cover the line format and insets that leave nothing to
   stretch.
2. **One sliced image.** Done: `menu_frame`'s backdrop is now `window.body`,
   the plate the game itself stretches across a window, drawn nine-sliced.
   Check: a screenshot at two window sizes; the corners are the art's and the
   middle stretches. Not yet seen in a window.
3. **Row plates.** A plate behind each row, the cursor's tinted. Check: the
   same screenshot, plus one with the cursor moved.
4. **Tabs and pages.** `Display::None` per page, the tab strip drawn from two
   pictures, `Nav::Up`/`Down` still moving the cursor. Check: four screenshots,
   one per page.
5. **The mouse.** Rows as `Button`s, `Interaction` → `nav`, wheel scrolling
   from `RelativeCursorPosition`. Check: a click changes a value, a click on a
   binding row starts capture, and the key path still works afterwards.
6. **Cuts from the widget atlas.** Done for the settings window: seven rows,
   every one a rectangle `tor gfx --layout` prints for `bwa_uitexture_41.dds`.
   Each row of the window now has the game's cell behind it, the button plate
   behind the cursor's row, and the tab's point at its left, with the `>` the
   text panel adds trimmed off so the two do not both mark the same row.
   Check: the window, at one size, with the cursor moved. Not yet seen.
7. **The palette.** `GameData::colour_table` read once at start-up, by name, and
   the HUD's hardcoded `white`/`gold`/`dim` replaced where the game has a
   better answer. Check: the log names the entries it found, and the screen
   looks the same or closer.

Steps 1 to 5 touch `viewer_hud`, `data/ui` and nothing else, need no player and
no movie, and leave the flat panel as the fallback at every point.

## 11. Open questions

- Whether `window.frame`, a 2048 by 1024 picture with its own ornament, is the
  right window for a 660-pixel settings panel, or whether a plainer plate with
  a title bar reads better at that size.
- Whether the slice insets should be measured once by `tor ui --edges` and
  written down, or measured at run time from alpha (which cannot be done for
  every picture cheaply, and is wrong for art with soft edges).
- Whether a cut should be cropped at load (today's path, a copy per sprite) or
  drawn from the atlas with `ImageNode::rect` (no copy, but its interaction
  with slicing was not verified here).
- Whether the menu's art should live in a `data/ui/menu.txt` of its own — part,
  picture, cut, tint method — so a mod can restyle the window without touching
  the layout code.
